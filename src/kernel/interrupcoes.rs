// Interrupcoes dos aparelhos, pelo PIC 8259: timer, teclado e serial. O USB vai de carona no timer.
// O que chega dos teclados e da serial cai na mesma fila de letras.
use core::arch::asm;
use core::arch::x86_64::_rdtsc;
use core::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

use super::portas::{manda, pega};
use super::tarefas::{self, Espera};
use super::{serial, teclado, usb};

// Primeiro vetor depois das excecoes do processador
pub const VETOR: u64 = 32;
pub const QUANTAS: usize = 16;

const PIC1: u16 = 0x20;
const PIC2: u16 = 0xA0;
const FIM: u8 = 0x20;
const TIMER: u8 = 0;
const TECLADO: u8 = 1;
const SERIAL: u8 = 4;

const CTRL_C: u8 = 3;
const CTRL_Z: u8 = 26;

// Tambem e o tempo mais curto que o kernel dorme: a rede espera de milissegundo em milissegundo
const POR_SEGUNDO: u64 = 1000;
const PIT_HZ: u64 = 1_193_182;
static TIQUES: AtomicU64 = AtomicU64::new(0);

// A hora sai do contador de ciclos do processador, que nao perde batidas como o timer
static INICIO: AtomicU64 = AtomicU64::new(0);
static CICLOS_POR_MS: AtomicU64 = AtomicU64::new(1_000_000);

// Mede o contador com o canal 2 do timer, o do alto-falante, por 50 ms
unsafe fn mede_ciclos() {
    const MS: u64 = 50;
    let n = (PIT_HZ * MS / 1000) as u16;
    let antes = pega(0x61);
    manda(0x61, antes & !3 | 1);
    manda(0x43, 0xB0);
    manda(0x42, n as u8);
    manda(0x42, (n >> 8) as u8);
    let inicio = _rdtsc();
    // Com limite: sem esse timer, fica o valor de um processador de 1 GHz
    while pega(0x61) & 0x20 == 0 {
        if _rdtsc() - inicio > 2_000_000_000 { INICIO.store(_rdtsc(), Relaxed); return; }
    }
    let fim = _rdtsc();
    CICLOS_POR_MS.store(((fim - inicio) / MS).max(1), Relaxed);
    INICIO.store(fim, Relaxed);
    manda(0x61, antes);
}

// Quem poe e uma interrupcao, ou o kernel com elas desligadas; quem tira e o kernel
const FILA_TAM: usize = 256;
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
    // Os vetores que o PIC usa ao ligar sao os das excecoes: muda para depois delas
    for (porta, v) in [
        (PIC1, 0x11), (PIC2, 0x11),
        (PIC1 + 1, VETOR as u8), (PIC2 + 1, VETOR as u8 + 8),
        (PIC1 + 1, 4), (PIC2 + 1, 2),
        (PIC1 + 1, 1), (PIC2 + 1, 1),
        (PIC1 + 1, !(1 << TIMER | 1 << TECLADO | 1 << SERIAL)), (PIC2 + 1, 0xFF),
    ] {
        manda(porta, v);
        manda(0x80, 0); // da tempo ao PIC
    }
    let divisor = (PIT_HZ / POR_SEGUNDO) as u16;
    manda(0x43, 0x34);
    manda(0x40, divisor as u8);
    manda(0x40, (divisor >> 8) as u8);
    mede_ciclos();
    teclado::liga();
    serial::escuta();
    asm!("sti", options(nomem, nostack));

    // Sem timer nao da para medir tempo: conta ciclos, mais de um decimo de segundo em qualquer PC
    let inicio = _rdtsc();
    while TIQUES.load(Relaxed) < 2 {
        if _rdtsc() - inicio > 1_000_000_000 { return false; }
        core::hint::spin_loop();
    }
    true
}

pub fn trata(vetor: u64) {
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
        TECLADO => if let Some(l) = teclado::le() { poe(l); },
        SERIAL => while let Some(l) = serial::le() { poe(l); },
        _ => {}
    }
    if irq >= 8 { unsafe { manda(PIC2, FIM); } }
    unsafe { manda(PIC1, FIM); }
}

/// Milissegundos desde que o kernel assumiu
pub fn agora() -> u64 { (unsafe { _rdtsc() } - INICIO.load(Relaxed)) / CICLOS_POR_MS.load(Relaxed) }

pub fn batendo() -> bool { TIQUES.load(Relaxed) != 0 }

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
    if tarefas::no_terminal() { usb::cuida(); }
    tarefas::cede(Espera::Ate(agora().saturating_add(ms)));
}

/// Pergunta a `f` ate ela ter uma resposta, por no maximo `ms`. Se demorar, os programas rodam enquanto isso.
pub fn ate<T>(ms: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let inicio = agora();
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

/// Dorme ate chegar uma letra, do teclado ou da serial. So o terminal chama.
pub fn letra() -> u8 {
    loop {
        usb::cuida();
        if let Some(l) = tira() { return l; }
        tarefas::cede(Espera::Letra);
    }
}
