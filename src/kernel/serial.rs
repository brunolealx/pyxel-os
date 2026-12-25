// Porta serial COM1, falando direto com o hardware: funciona com ou sem a UEFI.
use core::arch::asm;
use core::fmt;

const COM1: u16 = 0x3F8;
const PRONTA: u8 = 0x20;

unsafe fn manda(porta: u16, v: u8) { asm!("out dx, al", in("dx") porta, in("al") v, options(nomem, nostack, preserves_flags)); }
unsafe fn pega(porta: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", in("dx") porta, out("al") v, options(nomem, nostack, preserves_flags));
    v
}

// 115200 bauds, 8 bits, sem paridade, sem interrupcoes
pub fn liga() {
    for (r, v) in [(1, 0x00), (3, 0x80), (0, 0x01), (1, 0x00), (3, 0x03), (2, 0xC7), (4, 0x03)] {
        unsafe { manda(COM1 + r, v); }
    }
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
