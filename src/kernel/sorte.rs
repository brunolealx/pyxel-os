// Numeros que ninguem adivinha, para as chaves do HTTPS. Junta o gerador do processador, quando ha, com o instante exato
// de cada batida do timer: o relogio do processador e o da placa-mae nunca andam juntos ate o ultimo digito.
use alloc::vec::Vec;
use core::arch::{asm, x86_64};

use super::{interrupcoes, relogio};
use crate::sha::{hmac, Sha};

const BATIDAS: usize = 16;
const SEM_GERADOR: usize = 512; // cada batida vale pouco: sem o gerador, precisa de muitas

// Muda a cada uso, e o que ja saiu nao se descobre por ele
static mut ESTADO: [u8; 32] = [0; 32];

/// Do RDRAND. None se o processador nao tiver, ou se ele repetir sempre o mesmo, como alguns fazem com defeito.
fn do_processador() -> Option<[u64; 8]> {
    if x86_64::__cpuid(1).ecx & 1 << 30 == 0 { return None; }
    let um = || (0..20).find_map(|_| {
        let (n, certo): (u64, u8);
        unsafe { asm!("rdrand {}", "setc {}", out(reg) n, out(reg_byte) certo, options(nomem, nostack)); }
        (certo != 0).then_some(n)
    });
    let mut r = [0; 8];
    for r in r.iter_mut() { *r = um()?; }
    r.windows(2).all(|p| p[0] != p[1]).then_some(r)
}

fn ciclos() -> u64 { unsafe { x86_64::_rdtsc() } }

/// So o terminal chama
pub fn sorteia<const N: usize>() -> [u8; N] {
    let gerador = do_processador();
    let mut junto: Vec<u8> = gerador.iter().flatten().flat_map(|n| n.to_le_bytes()).collect();
    for _ in 0..if gerador.is_some() { BATIDAS } else { SEM_GERADOR } {
        let antes = interrupcoes::agora();
        // O limite e para um computador sem timer
        for _ in 0..10_000_000 { if interrupcoes::agora() != antes { break; } core::hint::spin_loop(); }
        junto.extend(ciclos().to_le_bytes());
    }
    if let Some(h) = relogio::le() { junto.extend([h.ano as u8, h.mes, h.dia, h.hora, h.minuto, h.segundo]); }
    let estado = unsafe { &mut *core::ptr::addr_of_mut!(ESTADO) };
    let mut s = Sha::novo();
    s.poe(estado);
    s.poe(&junto);
    let agora = s.fim();
    *estado = hmac(&agora, &[b"depois"]);
    let mut r = [0; N];
    for (i, p) in r.chunks_mut(32).enumerate() { p.copy_from_slice(&hmac(&agora, &[b"sai", &[i as u8]])[..p.len()]); }
    r
}
