// Portas de entrada e saida do processador, por onde respondem os aparelhos mais antigos.
use core::arch::asm;

macro_rules! porta {
    ($manda:ident, $pega:ident, $t:ty, $r:tt) => {
        pub unsafe fn $manda(porta: u16, v: $t) { asm!(concat!("out dx, ", $r), in("dx") porta, in($r) v, options(nomem, nostack, preserves_flags)); }
        pub unsafe fn $pega(porta: u16) -> $t {
            let v: $t;
            asm!(concat!("in ", $r, ", dx"), in("dx") porta, out($r) v, options(nomem, nostack, preserves_flags));
            v
        }
    };
}
porta!(manda, pega, u8, "al");
porta!(manda16, pega16, u16, "ax");
porta!(manda32, pega32, u32, "eax");

/// Le varias vezes da mesma porta, em uma instrucao so: em uma maquina virtual, cada instrucao de porta para tudo
pub unsafe fn pega_varios16(porta: u16, para: &mut [u16]) {
    asm!("rep insw", in("dx") porta, inout("rdi") para.as_mut_ptr() => _, inout("rcx") para.len() => _, options(nostack, preserves_flags));
}
/// O mesmo, para escrever
pub unsafe fn manda_varios16(porta: u16, de: &[u16]) {
    asm!("rep outsw", in("dx") porta, inout("rsi") de.as_ptr() => _, inout("rcx") de.len() => _, options(readonly, nostack, preserves_flags));
}
