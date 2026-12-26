//! O que um programa pode pedir ao kernel do Pyxel. A lista das chamadas esta no README.md.
#![no_std]

use core::arch::asm;
use core::fmt;

fn chama(numero: u64, a: u64, b: u64) -> i64 {
    let r;
    unsafe { asm!("int 48", inlateout("rax") numero => r, in("rdi") a, in("rsi") b, options(nostack)); }
    r
}

#[derive(Clone, Copy)]
pub enum Cor { Normal, Verde, Ciano, Amarelo }

pub fn termina(codigo: u8) -> ! {
    chama(0, codigo as u64, 0);
    loop {}
}
/// Falso se o kernel recusar o endereco
pub fn escreve(texto: &[u8]) -> bool {
    texto.chunks(4096).all(|t| chama(1, t.as_ptr() as u64, t.len() as u64) >= 0)
}
/// Se o programa estiver atras, espera ele vir para a frente
pub fn letra() -> u8 { chama(2, 0, 0) as u8 }
pub fn letra_pronta() -> Option<u8> { u8::try_from(chama(3, 0, 0)).ok() }
pub fn tempo() -> u64 { chama(4, 0, 0) as u64 }
pub fn dorme(ms: u64) { chama(5, ms, 0); }
pub fn cor(c: Cor) { chama(7, c as u64, 0); }

/// Memoria nova, zerada, que fica com o programa ate ele terminar
pub fn memoria(bytes: usize) -> Option<&'static mut [u8]> {
    let p = chama(6, bytes as u64, 0);
    (p > 0).then(|| unsafe { core::slice::from_raw_parts_mut(p as *mut u8, bytes) })
}

/// Le uma linha do teclado, mostrando o que a pessoa digita
pub fn linha(para: &mut [u8]) -> &str {
    let mut n = 0;
    loop {
        match letra() {
            b'\r' | b'\n' => { escreve(b"\n"); break; }
            8 | 127 => if n > 0 { n -= 1; escreve(b"\x08 \x08"); },
            l @ 32..=126 if n < para.len() => { para[n] = l; n += 1; escreve(&[l]); }
            _ => {}
        }
    }
    core::str::from_utf8(&para[..n]).unwrap_or("")
}

pub struct Saida;
impl fmt::Write for Saida {
    fn write_str(&mut self, s: &str) -> fmt::Result { if escreve(s.as_bytes()) { Ok(()) } else { Err(fmt::Error) } }
}

/// Escreve e pula linha
#[macro_export]
macro_rules! diz { ($($a:tt)*) => {{ use core::fmt::Write; let _ = writeln!($crate::Saida, $($a)*); }}; }

/// Diz qual funcao abre o programa. Ela recebe o texto que veio depois do nome.
#[macro_export]
macro_rules! programa {
    ($f:path) => {
        #[no_mangle]
        extern "C" fn _start(texto: *const u8, tam: usize) -> ! {
            let f: fn(&'static str) = $f;
            f(core::str::from_utf8(unsafe { core::slice::from_raw_parts(texto, tam) }).unwrap_or(""));
            $crate::termina(0)
        }
    };
}

#[panic_handler]
fn panico(info: &core::panic::PanicInfo) -> ! {
    diz!("{info}");
    termina(101)
}
