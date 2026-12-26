// GDT, TSS e IDT proprias: erros do processador e interrupcoes dos aparelhos caem em `trata`.
use core::arch::{asm, global_asm};
use core::mem::size_of;
use core::ptr::{addr_of, addr_of_mut};

use super::{paginas, interrupcoes, janela, linux, programa, tarefas};
use crate::diz;

pub const CODIGO: u16 = 0x08;
const DADOS: u16 = 0x10;
const TSS_SEL: u16 = 0x18;
// O 3 no fim e o modo usuario
pub const DADOS_USUARIO: u16 = 0x28 | 3;
pub const CODIGO_USUARIO: u16 = 0x30 | 3;
// NMI, falha dupla e defeito do computador. O `syscall` entra no kernel ainda com a pilha do programa, e o NMI e o
// defeito podem chegar nesse instante, mesmo com as interrupcoes desligadas.
const COM_PILHA: [usize; 3] = [2, 8, 18];
// A unica interrupcao que um programa pode chamar
const CHAMADA: usize = interrupcoes::VETOR as usize + interrupcoes::QUANTAS;

// Uma pilha so para cada uma delas, para quando a pilha normal for o problema
const PILHA_TAM: usize = 16 * 1024;
#[repr(C, align(16))]
struct Pilha([u8; PILHA_TAM]);
static mut PILHAS: [Pilha; COM_PILHA.len()] = [const { Pilha([0; PILHA_TAM]) }; COM_PILHA.len()];

#[repr(C, packed(4))]
struct Tss { r0: u32, rsp: [u64; 3], r1: u64, ist: [u64; 7], r2: u64, r3: u16, portas: u16 }
static mut TSS: Tss = Tss { r0: 0, rsp: [0; 3], r1: 0, ist: [0; 7], r2: 0, r3: 0, portas: size_of::<Tss>() as u16 };

static mut GDT: [u64; 7] = [0, 0x00AF_9B00_0000_FFFF, 0x00CF_9300_0000_FFFF, 0, 0, 0x00CF_F300_0000_FFFF, 0x00AF_FB00_0000_FFFF];

// A pilha que o processador usa quando uma interrupcao tira ele do modo usuario
pub fn pilha_das_interrupcoes() -> *mut u64 { unsafe { addr_of_mut!(TSS.rsp) as *mut u64 } }

#[repr(C)]
#[derive(Clone, Copy)]
struct Porta { baixo: u16, seletor: u16, ist: u8, tipo: u8, meio: u16, alto: u32, zero: u32 }
static mut IDT: [Porta; 256] = [Porta { baixo: 0, seletor: 0, ist: 0, tipo: 0, meio: 0, alto: 0, zero: 0 }; 256];

#[repr(C, packed)]
struct Ponteiro { limite: u16, base: u64 }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Quadro {
    pub r15: u64, pub r14: u64, pub r13: u64, pub r12: u64, pub r11: u64, pub r10: u64, pub r9: u64, pub r8: u64,
    pub rbp: u64, pub rdi: u64, pub rsi: u64, pub rdx: u64, pub rcx: u64, pub rbx: u64, pub rax: u64,
    pub vetor: u64, erro: u64,
    pub rip: u64, cs: u64, pub rflags: u64, pub rsp: u64, ss: u64,
}

impl Quadro {
    /// O comeco de um programa. Nada do kernel sobra nos registradores.
    pub fn comeco(rip: u64, rsp: u64, rdi: u64, rsi: u64) -> Self {
        Quadro { r15: 0, r14: 0, r13: 0, r12: 0, r11: 0, r10: 0, r9: 0, r8: 0, rbp: 0, rdi, rsi, rdx: 0, rcx: 0, rbx: 0, rax: 0, vetor: 0, erro: 0,
            rip, cs: CODIGO_USUARIO as u64, rflags: 0x202, rsp, ss: DADOS_USUARIO as u64 }
    }
}

// Uma entrada por vetor, de 16 bytes. Onde o processador nao empilha um codigo de erro, vai um zero.
// O alvo UEFI nao usa SSE, entao bastam os registradores comuns.
global_asm!(
    ".p2align 4",
    "pyxel_entradas:",
    ".set n, 0",
    ".rept {quantas}",
    ".p2align 4",
    ".if (n == 8) || ((n >= 10) && (n <= 14)) || (n == 17) || (n == 21) || (n == 29) || (n == 30)",
    ".else",
    "pushq $0",
    ".endif",
    "pushq $n",
    "jmp pyxel_comum",
    ".set n, n + 1",
    ".endr",
    // SYSCALL nao muda rsp. Com as interrupcoes mascaradas, monta o mesmo
    // quadro de uma interrupcao, usando o numero 256 so aqui.
    ".globl pyxel_syscall",
    "pyxel_syscall:",
    "movq %rsp, {usuario}(%rip)",
    "movq {pilha}(%rip), %rsp",
    "pushq ${ss}", "pushq {usuario}(%rip)", "pushq %r11", "pushq ${cs}", "pushq %rcx",
    "pushq $0", "pushq $256",
    "pyxel_comum:",
    "pushq %rax", "pushq %rbx", "pushq %rcx", "pushq %rdx", "pushq %rsi", "pushq %rdi", "pushq %rbp",
    "pushq %r8", "pushq %r9", "pushq %r10", "pushq %r11", "pushq %r12", "pushq %r13", "pushq %r14", "pushq %r15",
    "cld",
    // Quem roda na faixa de baixo tem outra tabela, e entra aqui pelo endereco alto. Volta tudo para o do kernel.
    "movq {kernel}(%rip), %rcx",
    "testq %rcx, %rcx", "jz 1f",
    "movq %cr3, %rax", "cmpq %rcx, %rax", "je 1f",
    "movq %rcx, %cr3",
    "1:",
    "btrq $45, %rsp",
    "leaq 2f(%rip), %rax", "btrq $45, %rax", "jmpq *%rax",
    "2:",
    "movq %rsp, %rdi",
    "call {trata}",
    ".globl pyxel_retoma",
    "pyxel_retoma:", // um programa ou fio novo comeca por aqui
    "testb $3, 144(%rsp)", "jz 4f", // o cs: so a volta para um programa troca a tabela
    "movq {volta}(%rip), %rax",
    "testq %rax, %rax", "jz 4f",
    "btsq $45, %rsp",
    "leaq 3f(%rip), %rcx", "btsq $45, %rcx", "jmpq *%rcx",
    "3:",
    "movq %rax, %cr3",
    "4:",
    "popq %r15", "popq %r14", "popq %r13", "popq %r12", "popq %r11", "popq %r10", "popq %r9", "popq %r8",
    "popq %rbp", "popq %rdi", "popq %rsi", "popq %rdx", "popq %rcx", "popq %rbx", "popq %rax",
    "addq $16, %rsp",
    "pyxel_volta:",
    "iretq",
    usuario = sym linux::RSP_USUARIO, pilha = sym linux::PILHA,
    ss = const DADOS_USUARIO, cs = const CODIGO_USUARIO,
    trata = sym trata, kernel = sym paginas::CR3_KERNEL, volta = sym paginas::CR3_NA_VOLTA,
    quantas = const 256,
    options(att_syntax)
);
extern "C" { static pyxel_entradas: u8; static pyxel_volta: u8; pub fn pyxel_syscall(); pub fn pyxel_retoma(); }

fn nome(vetor: u64) -> &'static str {
    match vetor {
        0 => "divisao por zero",
        3 => "ponto de parada",
        6 => "instrucao invalida",
        8 => "falha dupla",
        12 => "falha de pilha",
        13 => "protecao geral",
        14 => "falha de pagina",
        _ => "excecao",
    }
}

extern "sysv64" fn trata(q: &mut Quadro) {
    let do_programa = q.cs & 3 == 3;
    if q.vetor == 256 || q.vetor as usize == CHAMADA {
        let linux = tarefas::programa().linux.is_some();
        if linux != (q.vetor == 256) {
            q.vetor = 6;
            programa::errou(q, nome(6), None);
        }
        return if linux { linux::chamada(q) } else { programa::chamada(q) };
    }
    // Um rsp nao canonico pode falhar no proprio iretq, ainda na pilha segura.
    if matches!(q.vetor, 12 | 13) && q.rip & !paginas::ALTO == addr_of!(pyxel_volta) as u64 && !tarefas::no_terminal() {
        programa::errou(q, nome(q.vetor), None);
    }
    if q.vetor >= interrupcoes::VETOR {
        interrupcoes::trata(q.vetor);
        if do_programa {
            tarefas::confere_vez();
            if tarefas::programa().linux.is_some() { linux::sinais::entrega(q, None); }
        }
        return;
    }
    let endereco = || {
        let cr2: u64;
        unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)); }
        cr2
    };
    // Estes tres sao do proprio computador, mesmo que cheguem durante um programa
    if do_programa && !matches!(q.vetor, 2 | 8 | 18) {
        let onde = (q.vetor == 14).then(endereco);
        match onde.and_then(|a| paginas::tocou(a, q.erro)) {
            Some(true) => return,
            Some(false) => programa::sem_memoria(),
            None => {}
        }
        if linux::sinais::erro(q, onde) { return; }
        programa::errou(q, nome(q.vetor), onde);
    }
    if q.vetor == 3 {
        diz!("[falha] ponto de parada capturado em {:#x}; seguindo", q.rip);
        return;
    }
    janela::liberta();
    janela::cor(janela::AMARELO);
    diz!("\n[falha] {} (vetor {}, erro {:#x})", nome(q.vetor), q.vetor, q.erro);
    // Na falha dupla, o endereco e o da falha de pagina que nao coube na pilha
    if q.vetor == 14 || q.vetor == 8 {
        let cr2 = endereco();
        diz!("  endereco {cr2:#x}");
        if super::guardas().any(|g| cr2.wrapping_sub(g) < 4096) { diz!("  a pilha do kernel estourou"); }
    }
    diz!("  rip {:#018x}  cs {:#x}  rflags {:#x}", q.rip, q.cs, q.rflags);
    diz!("  rsp {:#018x}  ss {:#x}", q.rsp, q.ss);
    diz!("  rax {:#018x}  rbx {:#018x}  rcx {:#018x}", q.rax, q.rbx, q.rcx);
    diz!("  rdx {:#018x}  rsi {:#018x}  rdi {:#018x}", q.rdx, q.rsi, q.rdi);
    diz!("  rbp {:#018x}  r8  {:#018x}  r9  {:#018x}", q.rbp, q.r8, q.r9);
    diz!("  r10 {:#018x}  r11 {:#018x}  r12 {:#018x}", q.r10, q.r11, q.r12);
    diz!("  r13 {:#018x}  r14 {:#018x}  r15 {:#018x}", q.r13, q.r14, q.r15);
    diz!("Pyxel parado.");
    super::para()
}

/// # Safety
/// So depois de sair da UEFI, com as interrupcoes desligadas. `alto` e zero na primeira vez, e `paginas::ALTO` depois
/// que as tabelas do kernel estao em uso: o processador tem de achar tudo isto em qualquer das duas tabelas.
pub unsafe fn instala(alto: u64) {
    let tss = addr_of!(TSS) as u64 | alto;
    for i in 0..COM_PILHA.len() { (*addr_of_mut!(TSS)).ist[i] = (addr_of!(PILHAS) as u64 + ((i + 1) * PILHA_TAM) as u64) | alto; }
    let limite = size_of::<Tss>() as u64 - 1;
    let gdt = &mut *addr_of_mut!(GDT);
    gdt[3] = limite | (tss & 0xFF_FFFF) << 16 | 0x89 << 40 | (tss >> 24 & 0xFF) << 56;
    gdt[4] = tss >> 32;
    let p = Ponteiro { limite: size_of::<[u64; 7]>() as u16 - 1, base: addr_of!(GDT) as u64 | alto };
    asm!(
        "lgdt [{p}]",
        "push {cs}",
        "lea {t}, [rip + 2f]",
        "push {t}",
        "retfq",
        "2:",
        "mov ds, {ds:x}", "mov es, {ds:x}", "mov ss, {ds:x}", "mov fs, {ds:x}", "mov gs, {ds:x}",
        "ltr {tss:x}",
        p = in(reg) &p, cs = in(reg) CODIGO as u64, t = out(reg) _,
        ds = in(reg) DADOS as u32, tss = in(reg) TSS_SEL as u32,
    );

    let entradas = addr_of!(pyxel_entradas) as u64 | alto;
    let idt = &mut *addr_of_mut!(IDT);
    for (i, porta) in idt.iter_mut().enumerate() {
        let e = entradas + i as u64 * 16;
        *porta = Porta {
            baixo: e as u16, seletor: CODIGO, ist: COM_PILHA.iter().position(|&v| v == i).map_or(0, |k| k as u8 + 1), tipo: if i == CHAMADA { 0xEE } else { 0x8E },
            meio: (e >> 16) as u16, alto: (e >> 32) as u32, zero: 0,
        };
    }
    let p = Ponteiro { limite: size_of::<[Porta; 256]>() as u16 - 1, base: addr_of!(IDT) as u64 | alto };
    asm!("lidt [{}]", in(reg) &p, options(readonly, nostack, preserves_flags));
}
