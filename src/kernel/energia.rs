// Desligar e reiniciar. Para desligar, as tabelas ACPI dizem em que porta escrever e o que.
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use super::portas::{manda, manda16, pega, pega16};
use super::memoria::Mapa;
use super::{interrupcoes, nvme, paginas, teclado};
use crate::{Guid, SystemTable};

static RAIZ: AtomicU64 = AtomicU64::new(0);
// Os servicos da UEFI que continuam depois dela
static SERVICOS: AtomicU64 = AtomicU64::new(0);
const REINICIA: u64 = 104;
/// Para os testes: so pela UEFI
pub static SO_UEFI: AtomicBool = AtomicBool::new(false);
const CABECALHO: u64 = 36;
const LIGADA: u16 = 1; // a placa-mae esta em modo ACPI
const DORME: u16 = 1 << 13;

/// Guarda onde estao as tabelas. So a UEFI sabe, entao antes de sair dela.
pub fn anota(st: &SystemTable) {
    SERVICOS.store(st.runtime_services as u64, Relaxed);
    // ACPI 2.0 em diante, e depois a 1.0
    let achou = [
        (0x8868E871, 0xE4F1, 0x11D3, [0xBC, 0x22, 0x00, 0x80, 0xC7, 0x3C, 0x88, 0x81]),
        (0xEB9D2D30, 0x2D88, 0x11D3, [0x9A, 0x16, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D]),
    ].into_iter().find_map(|nome| da_uefi(st, nome));
    if let Some(onde) = achou { RAIZ.store(onde, Relaxed); }
}

/// Onde a UEFI deixou uma das tabelas da placa-mae
pub fn da_uefi(st: &SystemTable, nome: (u32, u16, u16, [u8; 8])) -> Option<u64> {
    #[repr(C)]
    struct Tabela { guid: Guid, onde: u64 }
    (0..st.number_of_table_entries).map(|i| unsafe { &*(st.configuration_table as *const Tabela).add(i) })
        .find(|t| (t.guid.a, t.guid.b, t.guid.c, t.guid.d) == nome).map(|t| t.onde)
}

unsafe fn le<T>(onde: u64) -> T { (onde as *const T).read_unaligned() }

/// Uma tabela inteira, ja no mapa de memoria
unsafe fn tabela(onde: u64, nome: Option<&[u8; 4]>) -> Option<&'static [u8]> {
    // Zero, ou um endereco que nenhum computador tem
    if onde == 0 || onde >= 1 << 46 { return None; }
    paginas::garante(onde, CABECALHO);
    if nome.is_some_and(|n| le::<[u8; 4]>(onde) != *n) { return None; }
    let tam = le::<u32>(onde + 4) as u64;
    if !(CABECALHO..=16 << 20).contains(&tam) { return None; }
    paginas::garante(onde, tam);
    Some(core::slice::from_raw_parts(onde as *const u8, tam as usize))
}

// O valor do estado 5 (desligado) esta em \_S5_, um pacote AML: 0x12, tamanho, quantos, e os numeros
fn valores_s5(dsdt: &[u8]) -> Option<[u8; 2]> {
    let i = dsdt.windows(5).position(|j| j == b"_S5_\x12")? + 5;
    let mut p = i + 1 + (dsdt.get(i)? >> 6) as usize + 1;
    let mut v = [0; 2];
    for x in v.iter_mut() {
        *x = match *dsdt.get(p)? {
            0x0A => { p += 1; *dsdt.get(p)? }
            n @ (0 | 1) => n,
            _ => return None,
        };
        p += 1;
    }
    Some(v)
}

unsafe fn desliga_por_acpi() -> Option<()> {
    let raiz = RAIZ.load(Relaxed);
    if raiz == 0 { return None; }
    paginas::garante(raiz, CABECALHO);
    let nova = le::<u8>(raiz + 15) >= 2 && le::<u64>(raiz + 24) != 0;
    let lista = if nova { le::<u64>(raiz + 24) } else { le::<u32>(raiz + 16) as u64 };
    let passo = if nova { 8 } else { 4 };
    let fadt = tabela(lista, None)?[CABECALHO as usize..].chunks_exact(passo).find_map(|e| {
        let mut b = [0; 8];
        b[..passo].copy_from_slice(e);
        tabela(u64::from_le_bytes(b), Some(b"FACP"))
    })?;
    let n32 = |i: usize| fadt.get(i..i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    // Os notebooks e tablets mais novos nao tem estas portas
    if n32(112) & 1 << 20 != 0 { return None; }
    let dsdt = match n32(140) as u64 | (n32(144) as u64) << 32 { 0 => n32(40) as u64, x => x };
    let [a, b] = valores_s5(tabela(dsdt, Some(b"DSDT"))?)?;
    let (porta_a, porta_b) = (n32(64) as u16, n32(68) as u16);
    if porta_a == 0 { return None; }
    if pega16(porta_a) & LIGADA == 0 && n32(48) != 0 {
        manda(n32(48) as u16, *fadt.get(52)?);
        let fim = interrupcoes::agora() + 3000;
        while pega16(porta_a) & LIGADA == 0 && interrupcoes::agora() < fim {}
    }
    for (porta, tipo) in [(porta_a, a), (porta_b, b)] {
        if porta != 0 { manda16(porta, pega16(porta) & !0x3C00 | (tipo as u16 & 7) << 10 | DORME); }
    }
    Some(())
}

/// Pede a UEFI, que conhece o computador. Fica por ultimo porque e codigo do fabricante, e pode nao voltar.
unsafe fn pela_uefi(mapa: &Mapa, desliga: bool) {
    let servicos = SERVICOS.load(Relaxed);
    if servicos == 0 { return; }
    paginas::como_a_uefi(mapa, || {
        let pede: extern "efiapi" fn(u32, usize, usize, usize) = core::mem::transmute(le::<u64>(servicos + REINICIA));
        pede(if desliga { 2 } else { 0 }, 0, 0, 0);
    });
}

/// Volta se o computador nao obedecer
pub fn desliga(mapa: &Mapa) {
    nvme::despede();
    if !SO_UEFI.load(Relaxed) {
        unsafe { desliga_por_acpi(); }
        interrupcoes::espera(1000);
    }
    unsafe { pela_uefi(mapa, true); }
    interrupcoes::espera(1000);
}

/// Quatro jeitos, do mais comum ao que nenhum processador recusa
pub fn reinicia(mapa: &Mapa) -> ! {
    nvme::despede();
    if SO_UEFI.load(Relaxed) { unsafe { pela_uefi(mapa, false); } super::para(); }
    teclado::reinicia();
    interrupcoes::espera(500);
    unsafe {
        let v = pega(0xCF9) & !6;
        manda(0xCF9, v | 2);
        manda(0xCF9, v | 6);
        interrupcoes::espera(500);
        pela_uefi(mapa, false);
        // Sem tabela de interrupcoes, qualquer erro reinicia o processador
        asm!("lidt [{}]", "int3", in(reg) &[0u8; 10], options(noreturn));
    }
}
