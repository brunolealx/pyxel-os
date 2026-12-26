// Tabelas de pagina proprias. Cada endereco aponta para ele mesmo, mas so existe o que e memoria
// ou tela: o resto, o endereco zero e a guarda da pilha dao falha de pagina.
use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::ptr::addr_of;

use super::interrupcoes;
use super::memoria::{self, Mapa, QUADRO};
use crate::tela;

const EXISTE: u64 = 1;
const ESCREVE: u64 = 2;
const DE_USUARIO: u64 = 4;
// Bit de cache: `instala` faz ele querer dizer "junta as escritas", bom para video
const VIDEO: u64 = 0x08;
// Bit que desliga o cache, para falar com as placas
const PLACA: u64 = 0x10;
const GRANDE: u64 = 0x80;
const NAO_EXECUTA: u64 = 1 << 63;
const ENDERECO: u64 = 0x000F_FFFF_FFFF_F000;
const DOIS_MB: u64 = 0x20_0000;

/// Faixa dos programas: 512 GB, uma entrada inteira da tabela de cima, longe de toda memoria de verdade
pub const USUARIO: u64 = 0x4000_0000_0000;
const USUARIO_ENTRADA: usize = (USUARIO >> 39) as usize;
// Para `da_ao_usuario`
pub const CODIGO: u64 = 0;
pub const DADOS: u64 = NAO_EXECUTA;
pub const ESCRITA: u64 = ESCREVE;

extern "C" { static __ImageBase: u8; }

// A tabela de cima (de 4 niveis) e o que ja vai em toda pagina de dados
static mut EM_USO: (u64, u64) = (0, 0);
// Quadros do programa que esta na faixa dos programas, contando as tabelas dele
static mut DO_USUARIO: usize = 0;

/// A memoria de um programa que nao esta na faixa dos programas agora
#[derive(Default)]
pub struct Espaco { entrada: u64, pub quadros: usize }
impl Espaco { pub const VAZIO: Self = Espaco { entrada: 0, quadros: 0 }; }

fn nova() -> u64 {
    let t = memoria::pega(1).expect("sem memoria para as tabelas de pagina");
    unsafe { core::ptr::write_bytes(t as *mut u8, 0, QUADRO as usize); }
    t
}

// Tabela para onde a entrada aponta; cria se faltar e reparte se for uma pagina de 2 MB
unsafe fn desce(e: *mut u64) -> *mut u64 {
    if *e & EXISTE == 0 {
        *e = nova() | EXISTE | ESCREVE;
    } else if *e & GRANDE != 0 {
        let (base, jeito) = (*e & ENDERECO, *e & !ENDERECO & !GRANDE);
        let t = nova();
        for i in 0..512 { *(t as *mut u64).add(i as usize) = (base + i * QUADRO) | jeito; }
        *e = t | EXISTE | ESCREVE;
    }
    (*e & ENDERECO) as *mut u64
}

// `jeito` zero tira o trecho do mapa
unsafe fn mapeia(raiz: u64, inicio: u64, fim: u64, jeito: u64) {
    let entrada = |a: u64| if jeito == 0 { 0 } else { a | jeito };
    let mut a = inicio & !(QUADRO - 1);
    let fim = fim.next_multiple_of(QUADRO);
    while a < fim {
        let indice = |nivel: u32| (a >> (12 + 9 * nivel) & 511) as usize;
        let n2 = desce((raiz as *mut u64).add(indice(3)));
        let e = desce(n2.add(indice(2))).add(indice(1));
        if a % DOIS_MB == 0 && fim - a >= DOIS_MB && (*e & EXISTE == 0 || *e & GRANDE != 0) {
            *e = if jeito == 0 { 0 } else { a | jeito | GRANDE };
            a += DOIS_MB;
        } else {
            *desce(e).add(indice(0)) = entrada(a);
            a += QUADRO;
        }
    }
}

// Codigo so executa, constantes so se leem, dados nunca executam: segue as secoes do proprio .EFI
unsafe fn mapeia_programa(raiz: u64, nx: u64) {
    let base = addr_of!(__ImageBase);
    let u16_em = |d: usize| (base.add(d) as *const u16).read_unaligned() as usize;
    let u32_em = |d: usize| (base.add(d) as *const u32).read_unaligned();
    let pe = u32_em(0x3C) as usize;
    assert!(u16_em(0) == 0x5A4D && u32_em(pe) == 0x4550, "cabecalho do .EFI sumiu da memoria");
    let secoes = pe + 24 + u16_em(pe + 20);
    for s in (0..u16_em(pe + 6)).map(|i| secoes + i * 40) {
        let (tam, inicio, tipo) = (u32_em(s + 8) as u64, u32_em(s + 12) as u64, u32_em(s + 36));
        let mut jeito = EXISTE;
        if tipo & 0x8000_0000 != 0 { jeito |= ESCREVE; }
        if tipo & 0x2000_0000 == 0 { jeito |= nx; }
        let inicio = base as u64 + inicio;
        mapeia(raiz, inicio, inicio + tam, jeito);
    }
}

// Tem alguma coisa nesse endereco?
unsafe fn tem(raiz: u64, a: u64) -> bool {
    let mut t = raiz;
    for nivel in (0..4).rev() {
        let e = *(t as *const u64).add((a >> (12 + 9 * nivel) & 511) as usize);
        if e & EXISTE == 0 { return false; }
        if e & GRANDE != 0 { return true; }
        t = e & ENDERECO;
    }
    true
}

/// Poe no mapa, sem cache, o que ainda nao estiver nele: areas das placas e tabelas da placa-mae.
///
/// # Safety
/// Tem que ser um lugar onde algo responde, e que ninguem mais use.
pub unsafe fn garante(inicio: u64, tam: u64) {
    let (raiz, dados) = EM_USO;
    let mut a = inicio & !(QUADRO - 1);
    while a < inicio + tam {
        // O que nao existia nao fica guardado no processador: nao ha o que limpar
        if !tem(raiz, a) { mapeia(raiz, a, a + QUADRO, dados | PLACA); }
        a += QUADRO;
    }
}

// A entrada da pagina de um programa, se existir
fn entrada_do_usuario(a: u64) -> Option<u64> {
    if a >> 39 != USUARIO >> 39 { return None; }
    unsafe {
        let mut t = EM_USO.0;
        for nivel in (0..4).rev() {
            let e = *(t as *const u64).add((a >> (12 + 9 * nivel) & 511) as usize);
            if e & EXISTE == 0 { return None; }
            if nivel == 0 { return Some(e); }
            t = e & ENDERECO;
        }
    }
    None
}

/// Onde o endereco `a` do programa fica na memoria de verdade
pub fn do_usuario(a: u64) -> Option<u64> { entrada_do_usuario(a).map(|e| e & ENDERECO | a % QUADRO) }

pub fn jeito_do_usuario(a: u64) -> Option<u64> { entrada_do_usuario(a).map(|e| e & (ESCREVE | NAO_EXECUTA)) }

/// # Safety
/// `a` na faixa dos programas e ainda sem nada; `quadro` passa a ser do programa.
pub unsafe fn da_ao_usuario(a: u64, quadro: u64, jeito: u64) {
    let (mut t, dados) = EM_USO;
    for nivel in (1..4).rev() {
        let e = (t as *mut u64).add((a >> (12 + 9 * nivel) & 511) as usize);
        if *e & EXISTE == 0 { *e = nova() | EXISTE | ESCREVE | DE_USUARIO; DO_USUARIO += 1; }
        t = *e & ENDERECO;
    }
    // Sem suporte no processador, o bit de nao executar seria invalido
    let jeito = jeito & (ESCREVE | dados & NAO_EXECUTA);
    *(t as *mut u64).add((a >> 12 & 511) as usize) = quadro | EXISTE | DE_USUARIO | jeito;
    DO_USUARIO += 1;
}

/// Poe a memoria de outro programa na faixa dos programas, e devolve a que estava.
///
/// # Safety
/// Com as interrupcoes desligadas, ou sem nenhum programa na faixa.
pub unsafe fn troca_espaco(novo: Espaco) -> Espaco {
    let e = (EM_USO.0 as *mut u64).add(USUARIO_ENTRADA);
    let antigo = Espaco { entrada: e.read(), quadros: DO_USUARIO };
    e.write(novo.entrada);
    DO_USUARIO = novo.quadros;
    esquece();
    antigo
}

// O processador guarda traducoes: carregar as tabelas de novo faz ele esquecer
unsafe fn esquece() { asm!("mov {t}, cr3", "mov cr3, {t}", t = out(reg) _, options(nostack)); }

/// Devolve tudo que era do programa.
///
/// # Safety
/// Com o programa ja terminado.
pub unsafe fn limpa_usuario() {
    unsafe fn solta(quadro: u64, nivel: u32) {
        if nivel > 0 {
            for i in 0..512 {
                let e = *(quadro as *const u64).add(i);
                if e & EXISTE != 0 { solta(e & ENDERECO, nivel - 1); }
            }
        }
        memoria::devolve(quadro, 1);
        DO_USUARIO -= 1;
    }
    let e = (EM_USO.0 as *mut u64).add(USUARIO_ENTRADA);
    let antiga = core::mem::replace(&mut *e, 0);
    esquece();
    if antiga & EXISTE != 0 { solta(antiga & ENDERECO, 3); }
    assert!(DO_USUARIO == 0, "o programa ficou com memoria");
}

/// Faz algo com um mapa como o que a UEFI deixou: toda a memoria no lugar, e o codigo dela podendo executar.
///
/// # Safety
/// So para chamar o que e da UEFI. Enquanto isso, nada fica protegido.
pub unsafe fn como_a_uefi(mapa: &Mapa, faz: impl FnOnce()) {
    let raiz = nova();
    for t in mapa.trechos() { mapeia(raiz, t.inicio, t.fim, EXISTE | ESCREVE); }
    for (t, e_placa) in mapa.da_uefi_viva() { mapeia(raiz, t.inicio, t.fim, EXISTE | ESCREVE | if e_placa { PLACA } else { 0 }); }
    interrupcoes::sem_interrupcoes(|| {
        let (antes, cr4): (u64, u64);
        asm!("mov {}, cr3", "mov {}, cr4", out(reg) antes, out(reg) cr4, options(nostack));
        let mut topo = raiz;
        if cr4 & 1 << 12 != 0 {
            topo = nova();
            *(topo as *mut u64) = raiz | EXISTE | ESCREVE;
        }
        asm!("mov cr3, {}", in(reg) topo, options(nostack));
        faz();
        asm!("mov cr3, {}", in(reg) antes, options(nostack));
    });
}

/// Monta as tabelas e passa a usa-las.
///
/// # Safety
/// Com a pilha ja trocada, as interrupcoes desligadas e `memoria` instalada.
pub unsafe fn instala(mapa: &Mapa, quadro: Option<&tela::Quadro>, guardas: impl Iterator<Item = u64>) {
    let nx = if __cpuid(0x8000_0001).edx & 1 << 20 != 0 { NAO_EXECUTA } else { 0 };
    let dados = EXISTE | ESCREVE | nx;
    let raiz = nova();
    for t in mapa.trechos() { mapeia(raiz, t.inicio, t.fim, dados); }
    if let Some(q) = quadro { mapeia(raiz, q.base, q.base + q.tamanho as u64, dados | VIDEO); }
    mapeia_programa(raiz, nx);
    mapeia(raiz, 0, QUADRO, 0);
    for g in guardas { mapeia(raiz, g, g + QUADRO, 0); }

    // EFER.NXE: sem ele, o bit de nao executar seria invalido. E sem EFER.SCE e SYSENTER_CS os
    // programas nao tem `syscall` nem `sysenter`, que entrariam no kernel por onde a UEFI deixou.
    asm!("rdmsr", "and eax, 0xFFFFFFFE", "or eax, {nxe:e}", "wrmsr", nxe = in(reg) if nx != 0 { 0x800 } else { 0 },
        in("ecx") 0xC000_0080u32, out("eax") _, out("edx") _, options(nostack));
    asm!("wrmsr", in("ecx") 0x174u32, in("eax") 0, in("edx") 0, options(nostack));
    // CR0.WP: o kernel tambem respeita o que e so leitura
    asm!("mov {t}, cr0", "or {t}, 0x10000", "mov cr0, {t}", t = out(reg) _, options(nostack));
    let cr4: u64;
    asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack));
    // Alguns computadores ligam com 5 niveis de tabela: ai entra mais um por cima
    let mut topo = raiz;
    if cr4 & 1 << 12 != 0 {
        topo = nova();
        *(topo as *mut u64) = raiz | EXISTE | ESCREVE | DE_USUARIO; // quem protege o kernel sao os niveis de baixo
    }
    // PAT: o tipo 1, escolhido pelo bit VIDEO, passa a ser write-combining
    asm!("rdmsr", "and eax, 0xFFFF00FF", "or eax, 0x100", "wrmsr", in("ecx") 0x277u32, out("eax") _, out("edx") _, options(nostack));
    // Sem paginas globais: as da UEFI continuariam valendo depois da troca
    asm!("mov cr4, {}", in(reg) cr4 & !(1 << 7), options(nostack));
    asm!("mov cr3, {}", in(reg) topo, options(nostack));
    EM_USO = (raiz, dados);
}
