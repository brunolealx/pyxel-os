// Programas: um por vez, em modo usuario. Eles moram em uma faixa de enderecos so deles, e as
// paginas do kernel nao respondem nesse modo. O que pedem ao kernel esta em programas/README.md.
use alloc::{format, string::String, vec::Vec};
use core::arch::{asm, global_asm};
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::falhas::{self, Quadro};
use super::memoria::{self, QUADRO};
use super::paginas::{self, CODIGO, DADOS, ESCRITA};
use super::{disco, interrupcoes, janela};
use crate::diz;

pub const DE_DENTRO: [(&str, &[u8]); 2] = [
    ("ola", include_bytes!(concat!(env!("PROGRAMAS"), "/ola"))),
    ("adivinha", include_bytes!(concat!(env!("PROGRAMAS"), "/adivinha"))),
];

const BASE: u64 = paginas::USUARIO;
const TAM_MAX: u64 = 256 << 20; // do programa carregado, e do arquivo
const MONTE: u64 = BASE + (64 << 30);
const PILHA_FIM: u64 = BASE + (128 << 30);
const PILHA_TAM: u64 = 256 << 10;
const TEXTO_MAX: usize = 1024; // o que veio depois do nome mora no fim da pilha
const RESERVA: usize = 8192; // quadros que sempre ficam para o kernel: 32 MB
const NAO: u64 = u64::MAX;

// De onde o terminal saiu para abrir o programa. Zero = nenhum programa aberto.
static mut VOLTA: u64 = 0;
static mut MONTE_FIM: u64 = MONTE;
static PARAR: AtomicBool = AtomicBool::new(false);

enum Fim { Saiu(u8), Parado, Errou }
static mut FIM: Fim = Fim::Parado;

// `entra` guarda o terminal na pilha e cai no modo usuario. As interrupcoes do programa usam a
// mesma pilha, logo abaixo. `volta` retoma o terminal, largando o que houver no meio.
global_asm!(
    "pyxel_entra:", // rdi = onde comeca, rsi = pilha, rdx = texto, rcx = tamanho do texto, r8 e r9 = onde guardar a pilha do kernel
    "push rbx", "push rbp", "push r12", "push r13", "push r14", "push r15",
    "mov [r8], rsp", "mov [r9], rsp",
    "cli",
    "push {dados}", "push rsi", "push 0x202", "push {codigo}", "push rdi",
    "mov rdi, rdx", "mov rsi, rcx",
    // Nada do kernel sobra nos registradores
    "xor eax, eax", "xor ebx, ebx", "xor ecx, ecx", "xor edx, edx", "xor ebp, ebp",
    "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d", "xor r11d, r11d",
    "xor r12d, r12d", "xor r13d, r13d", "xor r14d, r14d", "xor r15d, r15d",
    "iretq",
    "pyxel_volta:", // rdi = a pilha guardada
    "mov rsp, rdi",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop rbp", "pop rbx",
    "sti",
    "ret",
    dados = const falhas::DADOS_USUARIO as i32,
    codigo = const falhas::CODIGO_USUARIO as i32,
);
extern "sysv64" {
    fn pyxel_entra(inicio: u64, pilha: u64, texto: u64, tam: u64, guarda: *mut u64, das_interrupcoes: *mut u64);
    fn pyxel_volta(pilha: u64) -> !;
}

pub fn aberto() -> bool { unsafe { VOLTA != 0 } }

/// Ctrl+C
pub fn pede_para_parar() { PARAR.store(true, Relaxed); }

fn termina(fim: Fim) -> ! {
    unsafe {
        FIM = fim;
        pyxel_volta(VOLTA)
    }
}

/// Uma interrupcao de aparelho chegou enquanto o programa rodava
pub fn interrompido() {
    if PARAR.load(Relaxed) { termina(Fim::Parado); }
    janela::anima(interrupcoes::agora());
}

/// O programa fez algo proibido
pub fn errou(q: &Quadro, nome: &str, endereco: Option<u64>) -> ! {
    janela::cor(janela::AMARELO);
    match endereco {
        Some(a) if (PILHA_FIM - PILHA_TAM - QUADRO..PILHA_FIM - PILHA_TAM).contains(&a) => diz!("\n[programa] a pilha dele estourou"),
        Some(a) if paginas::do_usuario(a).is_some() => diz!("\n[programa] {nome}: {a:#x} e dele, mas nao pode ser usado assim"),
        Some(a) => diz!("\n[programa] {nome}: mexeu em {a:#x}, que nao e dele"),
        None => diz!("\n[programa] {nome} (vetor {})", q.vetor),
    }
    if (BASE..BASE + TAM_MAX).contains(&q.rip) { diz!("  na posicao {:#x} do programa", q.rip - BASE); }
    termina(Fim::Errou)
}

// O endereco pode ser qualquer coisa: so le por onde o proprio programa poderia ler
fn le_do_programa(de: u64, tam: u64) -> Option<Vec<u8>> {
    if tam > 1 << 20 { return None; }
    let fim = de.checked_add(tam)?;
    let (mut v, mut a) = (Vec::with_capacity(tam as usize), de);
    while a < fim {
        let n = (QUADRO - a % QUADRO).min(fim - a);
        let p = paginas::do_usuario(a)?;
        v.extend_from_slice(unsafe { core::slice::from_raw_parts(p as *const u8, n as usize) });
        a += n;
    }
    Some(v)
}

/// Poe memoria zerada na faixa do programa, sem gastar a reserva do kernel
fn da_memoria(inicio: u64, fim: u64, jeito: u64) -> Option<()> {
    if ((fim - inicio) / QUADRO) as usize + RESERVA > memoria::livres() { return None; }
    for a in (inicio..fim).step_by(QUADRO as usize) {
        let q = memoria::pega(1)?;
        unsafe {
            (q as *mut u8).write_bytes(0, QUADRO as usize);
            paginas::da_ao_usuario(a, q, jeito);
        }
    }
    Some(())
}

/// O programa chamou o kernel
pub fn chamada(q: &mut Quadro) {
    // Pode demorar: o timer e o teclado continuam
    unsafe { asm!("sti", options(nomem, nostack)); }
    let (a, b) = (q.rdi, q.rsi);
    q.rax = match q.rax {
        0 => termina(Fim::Saiu(a as u8)),
        1 => match le_do_programa(a, b) {
            Some(v) => {
                let limpo: String = String::from_utf8_lossy(&v).chars().filter(|&c| !c.is_control() || matches!(c, '\n' | '\r' | '\x08')).collect();
                crate::escreve!("{limpo}");
                b
            }
            None => NAO,
        },
        2 => loop {
            if let Some(l) = interrupcoes::letra_pronta() { break l as u64; }
            dorme(1);
        },
        3 => interrupcoes::letra_pronta().map_or(NAO, |l| l as u64),
        4 => interrupcoes::agora(),
        5 => {
            let fim = interrupcoes::agora().saturating_add(a);
            while interrupcoes::agora() < fim { dorme((fim - interrupcoes::agora()).min(50)); }
            0
        }
        6 => mais_memoria(a).unwrap_or(NAO),
        7 => {
            janela::cor([janela::NORMAL, janela::VERDE, janela::CIANO, janela::AMARELO][a as usize % 4]);
            0
        }
        _ => NAO,
    };
    if PARAR.load(Relaxed) { termina(Fim::Parado); }
    unsafe { asm!("cli", options(nomem, nostack)); }
}

fn dorme(ms: u64) {
    if PARAR.load(Relaxed) { termina(Fim::Parado); }
    interrupcoes::espera(ms);
}

fn mais_memoria(bytes: u64) -> Option<u64> {
    let inicio = unsafe { MONTE_FIM };
    let fim = inicio.checked_add(bytes)?.checked_next_multiple_of(QUADRO)?;
    // Longe da pilha, com sobra
    if bytes == 0 || fim > PILHA_FIM - (1 << 30) { return None; }
    da_memoria(inicio, fim, DADOS | ESCRITA)?;
    unsafe { MONTE_FIM = fim; }
    Some(inicio)
}

struct Elf<'a>(&'a [u8]);

// O arquivo pode estar estragado: toda leitura confere o tamanho
impl Elf<'_> {
    fn n<const N: usize>(&self, i: u64) -> Option<u64> {
        let b = self.0.get(usize::try_from(i).ok()?..)?.get(..N)?;
        Some(b.iter().rev().fold(0, |n, &b| n << 8 | b as u64))
    }

    /// Poe o programa na memoria dele e devolve onde ele comeca
    fn carrega(&self) -> Option<u64> {
        const PARTE: u64 = 1;
        const LIGACAO: u64 = 2;
        // ELF, 64 bits, little endian, realocavel, x86-64
        if self.n::<6>(0)? != 0x0102_464C_457F || self.n::<2>(16)? != 3 || self.n::<2>(18)? != 62 { return None; }
        let (onde, passo, quantas) = (self.n::<8>(32)?, self.n::<2>(54)?, self.n::<2>(56)?);
        let mut ligacao = None;
        for i in 0..quantas {
            let p = onde.checked_add(i * passo)?;
            let (tipo, marcas) = (self.n::<4>(p)?, self.n::<4>(p.checked_add(4)?)?);
            let campo = |k: u64| self.n::<8>(p.checked_add(k)?);
            let (no_arquivo, inicio, tam_arquivo, tam) = (campo(8)?, campo(16)?, campo(32)?, campo(40)?);
            if tipo == LIGACAO { ligacao = Some((no_arquivo, tam_arquivo)); }
            if tipo != PARTE || tam == 0 { continue; }
            let fim = inicio.checked_add(tam)?;
            if fim > TAM_MAX || tam_arquivo > tam { return None; }
            let dados = self.0.get(usize::try_from(no_arquivo).ok()?..)?.get(..tam_arquivo as usize)?;
            let jeito = match marcas & 3 { 1 => CODIGO, 0 => DADOS, 2 => DADOS | ESCRITA, _ => return None };
            for a in (inicio & !(QUADRO - 1)..fim).step_by(QUADRO as usize) {
                // Duas partes podem dividir uma pagina, se o jeito for o mesmo
                match paginas::jeito_do_usuario(BASE + a) {
                    None => da_memoria(BASE + a, BASE + a + QUADRO, jeito)?,
                    Some(j) if j == jeito => {}
                    Some(_) => return None,
                }
            }
            copia(BASE + inicio, dados)?;
        }
        if let Some((onde, tam)) = ligacao { self.realoca(onde, tam)?; }
        let inicio = self.n::<8>(24)?;
        (inicio < TAM_MAX).then_some(BASE + inicio)
    }

    // O programa foi feito para o endereco zero: soma BASE nos ponteiros que estao nos dados dele
    fn realoca(&self, onde: u64, tam: u64) -> Option<()> {
        const RELATIVA: u64 = 8;
        let (mut lista, mut bytes) = (0, 0);
        for i in 0..(tam / 16).min(256) {
            let e = onde.checked_add(i * 16)?;
            match (self.n::<8>(e)?, self.n::<8>(e.checked_add(8)?)?) {
                (0, _) => break,
                (7, v) => lista = v,
                (8, v) => bytes = v,
                _ => {}
            }
        }
        if bytes > TAM_MAX || lista > TAM_MAX { return None; }
        for i in 0..bytes / 24 {
            let e = le_do_programa(BASE + lista + i * 24, 24)?;
            let n = |k: usize| u64::from_le_bytes(e[k..k + 8].try_into().unwrap());
            if n(8) != RELATIVA || n(0) > TAM_MAX || n(16) > TAM_MAX { return None; }
            copia(BASE + n(0), &(BASE + n(16)).to_le_bytes())?;
        }
        Some(())
    }
}

// So na carga, por cima de paginas que ja sao do programa, mesmo as que ele nao pode escrever
fn copia(para: u64, dados: &[u8]) -> Option<()> {
    let mut feito = 0;
    while feito < dados.len() {
        let a = para + feito as u64;
        let n = ((QUADRO - a % QUADRO) as usize).min(dados.len() - feito);
        let p = paginas::do_usuario(a)?;
        unsafe { core::ptr::copy_nonoverlapping(dados[feito..].as_ptr(), p as *mut u8, n); }
        feito += n;
    }
    Some(())
}

/// Os que vem com o sistema tem preferencia; depois, a pasta `programas` do disco
fn acha(nome: &str) -> Option<Vec<u8>> {
    if let Some((_, b)) = DE_DENTRO.iter().find(|p| p.0 == nome) { return Some(b.to_vec()); }
    [format!("programas/{nome}"), String::from(nome)].iter().find_map(|c| disco::le(c, TAM_MAX as usize)).map(|a| a.0)
}

pub fn roda(nome: &str, texto: &str) {
    let Some(arquivo) = acha(nome) else {
        diz!("  Nao achei esse programa. Veja a lista com: programas");
        return;
    };
    unsafe { MONTE_FIM = MONTE; }
    let texto = &texto.as_bytes()[..texto.len().min(TEXTO_MAX)];
    let onde = PILHA_FIM - TEXTO_MAX as u64;
    let inicio = Elf(&arquivo).carrega();
    let pronto = inicio.is_some()
        && da_memoria(PILHA_FIM - PILHA_TAM, PILHA_FIM, DADOS | ESCRITA).is_some()
        && copia(onde, texto).is_some();
    drop(arquivo);
    if let (Some(inicio), true) = (inicio, pronto) {
        PARAR.store(false, Relaxed);
        unsafe {
            // Como se alguem tivesse chamado a funcao: sobra um endereco de volta, que e zero
            pyxel_entra(inicio, onde - 8, onde, texto.len() as u64, addr_of_mut!(VOLTA), falhas::pilha_das_interrupcoes());
            VOLTA = 0;
        }
        janela::cor(janela::AMARELO);
        match unsafe { addr_of_mut!(FIM).read() } {
            Fim::Saiu(0) => {}
            Fim::Saiu(n) => diz!("  [{nome} terminou com o codigo {n}]"),
            Fim::Parado => diz!("\n  [{nome} parado]"),
            Fim::Errou => diz!("  [{nome} parado; o kernel continua]"),
        }
        janela::cor(janela::NORMAL);
    } else {
        diz!("  Esse arquivo nao e um programa do Pyxel, ou nao coube na memoria.");
    }
    unsafe { paginas::limpa_usuario(); }
}
