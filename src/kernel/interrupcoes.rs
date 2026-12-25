// Interrupcoes dos aparelhos, pelo PIC 8259: timer, teclado e serial.
// O que chega do teclado e da serial cai na mesma fila de letras.
use core::arch::asm;
use core::arch::x86_64::_rdtsc;
use core::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

use super::portas::{manda, pega};
use super::{janela, serial, teclado};

// Primeiro vetor depois das excecoes do processador
pub const VETOR: u64 = 32;
pub const QUANTAS: usize = 16;

const PIC1: u16 = 0x20;
const PIC2: u16 = 0xA0;
const FIM: u8 = 0x20;
const TIMER: u8 = 0;
const TECLADO: u8 = 1;
const SERIAL: u8 = 4;

const POR_SEGUNDO: u64 = 100;
const PIT_HZ: u64 = 1_193_182;
static TIQUES: AtomicU64 = AtomicU64::new(0);

// Quem poe e sempre uma interrupcao, e elas nao se interrompem; quem tira e o kernel
const FILA_TAM: usize = 256;
static FILA: [AtomicU8; FILA_TAM] = [const { AtomicU8::new(0) }; FILA_TAM];
static POSTAS: AtomicUsize = AtomicUsize::new(0);
static TIRADAS: AtomicUsize = AtomicUsize::new(0);

// Com a fila cheia, a letra se perde
fn poe(letra: u8) {
    let p = POSTAS.load(Relaxed);
    if p.wrapping_sub(TIRADAS.load(Acquire)) == FILA_TAM { return; }
    FILA[p % FILA_TAM].store(letra, Relaxed);
    POSTAS.store(p.wrapping_add(1), Release);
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
        TIMER => { TIQUES.fetch_add(1, Relaxed); }
        TECLADO => if let Some(l) = teclado::le() { poe(l); },
        SERIAL => while let Some(l) = serial::le() { poe(l); },
        _ => {}
    }
    if irq >= 8 { unsafe { manda(PIC2, FIM); } }
    unsafe { manda(PIC1, FIM); }
}

/// Milissegundos desde que o kernel assumiu
pub fn agora() -> u64 { TIQUES.load(Relaxed) * 1000 / POR_SEGUNDO }

pub fn espera(ms: u64) {
    let fim = agora() + ms;
    while agora() < fim {
        unsafe { asm!("hlt", options(nomem, nostack)); }
        janela::anima(agora());
    }
}

/// Dorme ate chegar uma letra, do teclado ou da serial
pub fn letra() -> u8 {
    loop {
        // Entre olhar a fila e dormir nao pode chegar nada: o `sti` so vale depois da instrucao seguinte, o `hlt`
        unsafe { asm!("cli", options(nomem, nostack)); }
        if let Some(l) = tira() {
            unsafe { asm!("sti", options(nomem, nostack)); }
            return l;
        }
        unsafe { asm!("sti", "hlt", options(nomem, nostack)); }
        janela::anima(agora());
    }
}
