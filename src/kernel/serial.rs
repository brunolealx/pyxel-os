// Porta serial COM1, falando direto com o hardware: funciona com ou sem a UEFI.
use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::portas::{manda, pega};

const COM1: u16 = 0x3F8;
const PRONTA: u8 = 0x20;
const CHEGOU: u8 = 1;
// Se nunca fica pronta, nao ha ninguem ali: esperar a cada letra deixaria o kernel parado por minutos
static MUDA: AtomicBool = AtomicBool::new(false);

// 115200 bauds, 8 bits, sem paridade, sem interrupcoes
pub fn liga() {
    MUDA.store(false, Relaxed);
    for (r, v) in [(1, 0x00), (3, 0x80), (0, 0x01), (1, 0x00), (3, 0x03), (2, 0xC7), (4, 0x03)] {
        unsafe { manda(COM1 + r, v); }
    }
}

// Passa a avisar por interrupcao quando chega uma letra
pub fn escuta() {
    unsafe {
        manda(COM1 + 4, 0x0B);
        manda(COM1 + 1, 0x01);
    }
}

pub fn le() -> Option<u8> {
    let estado = unsafe { pega(COM1 + 5) };
    // Tudo ligado = nao ha porta nenhuma ali
    if estado == 0xFF || estado & CHEGOU == 0 { return None; }
    Some(unsafe { pega(COM1) })
}

pub struct Serial;

impl Serial {
    fn byte(b: u8) {
        if MUDA.load(Relaxed) { return; }
        for _ in 0..100_000 {
            if unsafe { pega(COM1 + 5) } & PRONTA != 0 {
                unsafe { manda(COM1, b); }
                return;
            }
        }
        MUDA.store(true, Relaxed);
    }
}

pub fn bytes(b: &[u8]) {
    for &b in b {
        if b == b'\n' { Serial::byte(b'\r'); }
        Serial::byte(b);
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        bytes(s.as_bytes());
        Ok(())
    }
}
