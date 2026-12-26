// Memoria para Box, Vec e String: lista de buracos em ordem de endereco, que cresce com os quadros.
// Os pedidos grandes sao quadros so deles, que voltam para todos quando acabam.
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::{addr_of_mut, null_mut};

use super::memoria::{self, QUADRO};

const GRAO: usize = 16;
const CRESCE: usize = 64; // quadros por vez, no minimo
const GRANDE: usize = CRESCE * QUADRO as usize;
const RESERVA: usize = 1024; // quadros que um pedido grande nao pode gastar

fn e_grande(l: &Layout) -> bool { l.size() >= GRANDE && l.align() <= QUADRO as usize }
fn quadros_de(l: &Layout) -> usize { l.size().div_ceil(QUADRO as usize) }

struct Buraco { tam: usize, prox: *mut Buraco }
static mut BURACOS: *mut Buraco = null_mut();
static mut TOTAL: usize = 0;

pub struct Monte;
#[global_allocator]
static MONTE: Monte = Monte;

fn arredonda(tam: usize) -> Option<usize> { tam.max(GRAO).checked_next_multiple_of(GRAO) }

// Tudo e multiplo de GRAO, entao uma sobra sempre tem lugar para o proprio Buraco
unsafe fn tira(tam: usize, alinha: usize) -> *mut u8 {
    let mut elo = addr_of_mut!(BURACOS);
    while !(*elo).is_null() {
        let b = *elo;
        let (inicio, fim, prox) = (b as usize, b as usize + (*b).tam, (*b).prox);
        let a = inicio.next_multiple_of(alinha);
        if a.checked_add(tam).is_some_and(|f| f <= fim) {
            let mut resto = prox;
            if a + tam < fim {
                resto = (a + tam) as *mut Buraco;
                resto.write(Buraco { tam: fim - a - tam, prox });
            }
            if a > inicio {
                b.write(Buraco { tam: a - inicio, prox: resto });
            } else {
                *elo = resto;
            }
            return a as *mut u8;
        }
        elo = addr_of_mut!((*b).prox);
    }
    null_mut()
}

unsafe fn poe(inicio: usize, tam: usize) {
    let mut antes: *mut Buraco = null_mut();
    let mut depois = BURACOS;
    while !depois.is_null() && (depois as usize) < inicio {
        antes = depois;
        depois = (*depois).prox;
    }
    let mut novo = Buraco { tam, prox: depois };
    if inicio + tam == depois as usize {
        novo = Buraco { tam: tam + (*depois).tam, prox: (*depois).prox };
    }
    if !antes.is_null() && antes as usize + (*antes).tam == inicio {
        antes.write(Buraco { tam: (*antes).tam + novo.tam, prox: novo.prox });
        return;
    }
    let b = inicio as *mut Buraco;
    b.write(novo);
    if antes.is_null() { BURACOS = b } else { (*antes).prox = b }
}

// Um nucleo so, e nenhuma interrupcao aloca. Sem memoria (ou ainda na UEFI), devolve nulo.
unsafe impl GlobalAlloc for Monte {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if e_grande(&l) {
            let n = quadros_de(&l);
            if n + RESERVA > memoria::livres() { return null_mut(); }
            let Some(q) = memoria::pega(n) else { return null_mut() };
            TOTAL += n * QUADRO as usize;
            return q as *mut u8;
        }
        let Some(tam) = arredonda(l.size()) else { return null_mut() };
        let p = tira(tam, l.align());
        if !p.is_null() { return p; }
        // Folga para o alinhamento, que pode ser maior que um quadro
        let Some(precisa) = tam.checked_add(l.align()) else { return null_mut() };
        let minimo = precisa.div_ceil(QUADRO as usize);
        let n = minimo.max(CRESCE);
        let Some((q, n)) = memoria::pega(n).map(|q| (q, n)).or_else(|| memoria::pega(minimo).map(|q| (q, minimo))) else { return null_mut() };
        TOTAL += n * QUADRO as usize;
        poe(q as usize, n * QUADRO as usize);
        tira(tam, l.align())
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if e_grande(&l) {
            memoria::devolve(p as u64, quadros_de(&l));
            TOTAL -= quadros_de(&l) * QUADRO as usize;
            return;
        }
        if let Some(tam) = arredonda(l.size()) { poe(p as usize, tam); }
    }
}

// (buracos, bytes em uso), para os testes
pub fn estado() -> (usize, usize) {
    let (mut n, mut bytes) = (0, 0);
    let mut b = unsafe { BURACOS };
    while !b.is_null() {
        n += 1;
        bytes += unsafe { (*b).tam };
        b = unsafe { (*b).prox };
    }
    (n, unsafe { TOTAL } - bytes)
}
