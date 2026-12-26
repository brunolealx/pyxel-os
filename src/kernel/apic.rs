// O controlador de interrupcoes de dentro do processador. As dos aparelhos vem do PIC e so passam por
// ele; aqui o kernel garante que passem, cala o que a UEFI deixou ligado, e usa o timer dele nos
// computadores em que o antigo nao bate.
use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::interrupcoes::ate;
use super::{memoria::QUADRO, paginas};

const BASE: u32 = 0x1B;
const LIGADO: u64 = 1 << 11;
const POR_MSR: u64 = 1 << 10;
const MSRS: u32 = 0x800;

const PRIORIDADE: u32 = 0x80;
const FIM: u32 = 0xB0;
const JEITO: u32 = 0xF0;
const EM_SERVICO: u32 = 0x100;
const TIMER: u32 = 0x320;
const DO_PIC: u32 = 0x350;
const NMI: u32 = 0x360;
const COMECA_EM: u32 = 0x380;
const ESTA_EM: u32 = 0x390;
const DIVISOR: u32 = 0x3E0;

const CALADO: u32 = 1 << 16;
const REPETE: u32 = 1 << 17;
const FALSO: u32 = 0x2F; // o alarme falso cai no da ultima linha do PIC, que tambem os ignora

// Zero = sem ele; um = por MSR; senao, o endereco
static ONDE: AtomicU64 = AtomicU64::new(0);

unsafe fn le_msr(n: u32) -> u64 {
    let (a, d): (u32, u32);
    asm!("rdmsr", in("ecx") n, out("eax") a, out("edx") d, options(nomem, nostack, preserves_flags));
    (d as u64) << 32 | a as u64
}

unsafe fn le(r: u32) -> u32 {
    match ONDE.load(Relaxed) {
        1 => le_msr(MSRS + (r >> 4)) as u32,
        base => ((base + r as u64) as *const u32).read_volatile(),
    }
}

unsafe fn poe(r: u32, v: u32) {
    match ONDE.load(Relaxed) {
        1 => asm!("wrmsr", in("ecx") MSRS + (r >> 4), in("eax") v, in("edx") 0, options(nostack, preserves_flags)),
        base => ((base + r as u64) as *mut u32).write_volatile(v),
    }
}

/// # Safety
/// Com as interrupcoes desligadas e as tabelas de pagina proprias.
pub unsafe fn instala() {
    if __cpuid(1).edx & 1 << 9 == 0 { return; }
    let base = le_msr(BASE);
    // Desligado, o PIC fala direto com o processador
    if base & LIGADO == 0 { return; }
    if base & POR_MSR != 0 {
        ONDE.store(1, Relaxed);
    } else {
        let a = base & 0x000F_FFFF_FFFF_F000;
        paginas::garante(a, QUADRO);
        ONDE.store(a, Relaxed);
    }
    poe(TIMER, CALADO);
    poe(COMECA_EM, 0);
    poe(JEITO, 1 << 8 | FALSO);
    poe(DO_PIC, 7 << 8);
    poe(NMI, 4 << 8);
    poe(PRIORIDADE, 0);
    // O que ficou pela metade na UEFI prenderia as outras
    for _ in 0..256 {
        if (0..8).all(|i| le(EM_SERVICO + i * 16) == 0) { break; }
        poe(FIM, 0);
    }
}

/// Avisa que a interrupcao foi atendida, se ela veio por aqui e nao do PIC
pub fn fim(vetor: u64) {
    if ONDE.load(Relaxed) == 0 { return; }
    unsafe { if le(EM_SERVICO + vetor as u32 / 32 * 16) >> (vetor % 32) & 1 != 0 { poe(FIM, 0); } }
}

/// Bate a cada milissegundo no `vetor`. Devolve false se nao houver esse timer.
pub fn bate(vetor: u64) -> bool {
    if ONDE.load(Relaxed) == 0 { return false; }
    const MS: u64 = 10;
    unsafe {
        poe(DIVISOR, 0b1011); // sem dividir
        poe(COMECA_EM, u32::MAX);
        ate::<()>(MS, || None);
        let por_ms = (u32::MAX - le(ESTA_EM)) / MS as u32;
        if por_ms == 0 { return false; }
        poe(TIMER, REPETE | vetor as u32);
        poe(COMECA_EM, por_ms);
    }
    true
}
