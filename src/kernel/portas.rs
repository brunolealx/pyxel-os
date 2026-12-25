// Portas de entrada e saida do processador, por onde respondem os aparelhos mais antigos.
use core::arch::asm;

pub unsafe fn manda(porta: u16, v: u8) { asm!("out dx, al", in("dx") porta, in("al") v, options(nomem, nostack, preserves_flags)); }
pub unsafe fn pega(porta: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", in("dx") porta, out("al") v, options(nomem, nostack, preserves_flags));
    v
}
