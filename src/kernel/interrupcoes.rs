// Interrupcoes dos aparelhos, pelo PIC 8259: timer, teclado e serial. O USB vai de carona no timer.
// O que chega dos teclados e da serial cai na mesma fila de letras.
use core::arch::asm;
use core::arch::x86_64::_rdtsc;
use core::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

use super::portas::{manda, pega};
use super::tarefas::{self, Espera};
use super::{apic, guardados, serial, teclado, usb};
use crate::BootServices;

// Primeiro vetor depois das excecoes do processador
pub const VETOR: u64 = 32;
pub const QUANTAS: usize = 16;

const PIC1: u16 = 0x20;
const PIC2: u16 = 0xA0;
const FIM: u8 = 0x20;
const TIMER: u8 = 0;
const TECLADO: u8 = 1;
const SEGUNDO_PIC: u8 = 2;
const SERIAL: u8 = 4;
const MOUSE: u8 = 12;

const CTRL_C: u8 = 3;
const CTRL_Z: u8 = 26;

// Tambem e o tempo mais curto que o kernel dorme: a rede espera de milissegundo em milissegundo
const POR_SEGUNDO: u64 = 1000;
const PIT_HZ: u64 = 1_193_182;
static TIQUES: AtomicU64 = AtomicU64::new(0);

// A hora sai do contador de ciclos do processador, que nao perde batidas como o timer
static INICIO: AtomicU64 = AtomicU64::new(0);
static CICLOS_POR_MS: AtomicU64 = AtomicU64::new(1_000_000);

/// Mede o contador com o relogio da UEFI, que conhece o computador. So antes de sair dela.
pub fn mede_ciclos(bs: &BootServices) {
    const MS: u64 = 20;
    let inicio = unsafe { _rdtsc() };
    (bs.stall)(MS as usize * 1000);
    let fim = unsafe { _rdtsc() };
    // Nenhum processador de 64 bits tem menos de 100 MHz
    CICLOS_POR_MS.store(((fim - inicio) / MS).max(100_000), Relaxed);
    INICIO.store(fim, Relaxed);
}

// Quem poe e uma interrupcao, ou o kernel com elas desligadas; quem tira e o kernel
// Bem mais que uma linha inteira: colar um texto, ou digitar durante um trabalho demorado, nao pode perder letras
const FILA_TAM: usize = 2048;
static FILA: [AtomicU8; FILA_TAM] = [const { AtomicU8::new(0) }; FILA_TAM];
static POSTAS: AtomicUsize = AtomicUsize::new(0);
static TIRADAS: AtomicUsize = AtomicUsize::new(0);

// Com a fila cheia, a letra se perde
pub fn poe(letra: u8) {
    if matches!(letra, CTRL_C | CTRL_Z) && tarefas::pede(letra == CTRL_Z) { return; }
    let p = POSTAS.load(Relaxed);
    if p.wrapping_sub(TIRADAS.load(Acquire)) == FILA_TAM { return; }
    FILA[p % FILA_TAM].store(letra, Relaxed);
    POSTAS.store(p.wrapping_add(1), Release);
    tarefas::chegou_letra();
}

fn tira() -> Option<u8> {
    let t = TIRADAS.load(Relaxed);
    if t == POSTAS.load(Acquire) { return None; }
    let letra = FILA[t % FILA_TAM].load(Relaxed);
    TIRADAS.store(t.wrapping_add(1), Release);
    Some(letra)
}

/// Liga os aparelhos e as interrupcoes. Devolve se o timer esta batendo.
///
/// # Safety
/// Com a IDT instalada, uma vez so.
pub unsafe fn instala() -> bool {
    apic::instala();
    // Os vetores que o PIC usa ao ligar sao os das excecoes: muda para depois delas
    for (porta, v) in [
        (PIC1, 0x11), (PIC2, 0x11),
        (PIC1 + 1, VETOR as u8), (PIC2 + 1, VETOR as u8 + 8),
        (PIC1 + 1, 4), (PIC2 + 1, 2),
        (PIC1 + 1, 1), (PIC2 + 1, 1),
        (PIC1 + 1, !(1 << TIMER | 1 << TECLADO | 1 << SEGUNDO_PIC | 1 << SERIAL)), (PIC2 + 1, !(1 << (MOUSE - 8))),
    ] {
        manda(porta, v);
        manda(0x80, 0); // da tempo ao PIC
    }
    let divisor = (PIT_HZ / POR_SEGUNDO) as u16;
    manda(0x43, 0x34);
    manda(0x40, divisor as u8);
    manda(0x40, (divisor >> 8) as u8);
    teclado::liga();
    serial::escuta();
    asm!("sti", options(nomem, nostack));

    let bate = || {
        let (antes, fim) = (TIQUES.load(Relaxed), agora() + 50);
        while agora() < fim {
            if TIQUES.load(Relaxed) >= antes + 2 { return true; }
            core::hint::spin_loop();
        }
        false
    };
    if bate() { return true; }
    // Muitos computadores novos desligam o timer antigo
    manda(PIC1 + 1, pega(PIC1 + 1) | 1 << TIMER);
    apic::bate(VETOR + TIMER as u64) && bate()
}

pub fn trata(vetor: u64) {
    apic::fim(vetor);
    // De ninguem: algo que a UEFI deixou ligado
    if vetor >= VETOR + QUANTAS as u64 { return; }
    let irq = (vetor - VETOR) as u8;
    // 7 e 15 podem ser alarme falso: ai o PIC nao marca nada em servico e nao espera o fim
    if irq == 7 || irq == 15 {
        let pic = if irq == 7 { PIC1 } else { PIC2 };
        unsafe { manda(pic, 0x0B); }
        if unsafe { pega(pic) } & 0x80 == 0 {
            if irq == 15 { unsafe { manda(PIC1, FIM); } }
            return;
        }
    }
    match irq {
        TIMER => { TIQUES.fetch_add(1, Relaxed); usb::tique(); tarefas::tique(); }
        TECLADO | MOUSE => if let Some(l) = teclado::le() { poe(l); },
        SERIAL => while let Some(l) = serial::le() { poe(l); },
        _ => {}
    }
    if irq >= 8 { unsafe { manda(PIC2, FIM); } }
    unsafe { manda(PIC1, FIM); }
}

/// Milissegundos desde que o kernel assumiu
pub fn agora() -> u64 { (unsafe { _rdtsc() } - INICIO.load(Relaxed)) / CICLOS_POR_MS.load(Relaxed) }

pub fn batendo() -> bool { TIQUES.load(Relaxed) != 0 }

// Desligadas, pode ser no meio de uma delas
pub fn ligadas() -> bool {
    let marcas: u64;
    unsafe { asm!("pushfq", "pop {}", out(reg) marcas); }
    marcas & 1 << 9 != 0
}

/// Faz algo sem que nenhuma interrupcao aconteca no meio
pub fn sem_interrupcoes<R>(f: impl FnOnce() -> R) -> R {
    let marcas: u64;
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) marcas); }
    let r = f();
    if marcas & 1 << 9 != 0 { unsafe { asm!("sti", options(nomem, nostack)); } }
    r
}

/// Dorme, e deixa os programas rodarem enquanto isso
pub fn espera(ms: u64) {
    if tarefas::no_terminal() { usb::cuida(); guardados::atende(); super::tomadas::atende(); }
    tarefas::cede(Espera::Ate(agora().saturating_add(ms)));
}

/// Pergunta a `f` ate ela ter uma resposta, por no maximo `ms`. Se demorar, os programas rodam enquanto isso.
pub fn ate<T>(ms: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let inicio = agora();
    // Um disco que responde sempre na hora nunca chega ao `cede` la embaixo, e o relogio da tela ficava parado
    if ligadas() { sem_interrupcoes(|| super::janela::anima(inicio)); }
    loop {
        // O tempo antes da pergunta: quem ficou parado ainda pergunta uma ultima vez
        let passou = agora() - inicio;
        if let Some(v) = f() { return Some(v); }
        if passou > ms { return None; }
        if passou > 2 { tarefas::cede(Espera::Ate(agora() + 1)); } else { core::hint::spin_loop(); }
    }
}

pub fn tem_letra() -> bool { TIRADAS.load(Relaxed) != POSTAS.load(Acquire) }

/// A proxima letra, se ja chegou alguma
pub fn letra_pronta() -> Option<u8> { tira() }

/// Se ha um Ctrl+C na fila. Ele sai dela, com o que veio antes; sem ele, o que a pessoa ja digitou continua la.
pub fn pediu_para_parar() -> bool {
    let (t, p) = (TIRADAS.load(Relaxed), POSTAS.load(Acquire));
    let Some(i) = (0..p.wrapping_sub(t)).find(|i| FILA[t.wrapping_add(*i) % FILA_TAM].load(Relaxed) == CTRL_C) else { return false };
    TIRADAS.store(t.wrapping_add(i + 1), Release);
    true
}

/// Uma letra que ja deve estar chegando, como o resto do codigo de uma seta
pub fn letra_em(ms: u64) -> Option<u8> {
    let fim = agora() + ms;
    loop {
        if let Some(l) = tira() { return Some(l); }
        if agora() >= fim { return None; }
        espera(1);
    }
}

/// Se chega alguma letra nesse tempo. Ela continua na fila. Sem o timer, nao ha como contar.
pub fn vem_letra(ms: u64) -> bool {
    let fim = agora() + ms;
    while !tem_letra() && agora() > 0 && agora() < fim { espera(1); }
    tem_letra() || agora() < fim
}

/// Dorme ate chegar uma letra, do teclado ou da serial. So o terminal chama.
pub fn letra() -> u8 {
    loop {
        usb::cuida();
        guardados::atende();
        super::tomadas::atende();
        if let Some(l) = tira() { return l; }
        tarefas::cede(Espera::Letra);
    }
}
