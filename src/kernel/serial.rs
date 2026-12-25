// Porta serial COM1, falando direto com o hardware: funciona com ou sem a UEFI.
use core::fmt;

use super::portas::{manda, pega};

const COM1: u16 = 0x3F8;
const PRONTA: u8 = 0x20;
const CHEGOU: u8 = 1;

// 115200 bauds, 8 bits, sem paridade, sem interrupcoes
pub fn liga() {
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
        // Com limite: uma porta com defeito nao pode travar o kernel
        for _ in 0..100_000 {
            if unsafe { pega(COM1 + 5) } & PRONTA != 0 { break; }
        }
        unsafe { manda(COM1, b); }
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' { Self::byte(b'\r'); }
            Self::byte(b);
        }
        Ok(())
    }
}

#[macro_export]
macro_rules! serial {
    ($($a:tt)*) => {{
        use core::fmt::Write;
        let _ = writeln!($crate::kernel::serial::Serial, $($a)*);
    }};
}

// O mesmo, sem pular linha
#[macro_export]
macro_rules! escreve {
    ($($a:tt)*) => {{
        use core::fmt::Write;
        let _ = write!($crate::kernel::serial::Serial, $($a)*);
    }};
}
