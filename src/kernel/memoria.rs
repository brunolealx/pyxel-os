// Memoria fisica: le o mapa que a UEFI entrega na saida e distribui quadros de 4 KB.
use core::ptr::{addr_of_mut, null_mut};

pub const TAM: usize = 64 * 1024;
pub const QUADRO: u64 = 4096;
// O primeiro MB tem restos do BIOS e serve para acordar outros nucleos: fica de fora
const PRIMEIRO: u64 = 0x10_0000;

#[repr(C, align(8))]
struct Guarda([u8; TAM]);
static mut GUARDA: Guarda = Guarda([0; TAM]);

pub fn guarda() -> *mut u8 { addr_of_mut!(GUARDA) as *mut u8 }

#[repr(C)]
#[derive(Clone, Copy)]
struct Descritor { tipo: u32, sobra: u32, inicio: u64, virtual_: u64, paginas: u64, atributos: u64 }

#[derive(Clone, Copy, PartialEq)]
pub enum Uso { Livre, DaUefi, Outra }

pub struct Trecho { pub inicio: u64, pub fim: u64, pub uso: Uso }

pub struct Mapa { pub tam: usize, pub passo: usize }

impl Mapa {
    // So o que e memoria de verdade: reservado, defeituoso e enderecos de placas ficam de fora.
    // A UEFI pode usar um passo maior que a nossa estrutura: anda sempre pelo passo dela.
    pub fn trechos(&self) -> impl Iterator<Item = Trecho> + '_ {
        assert!(self.passo >= core::mem::size_of::<Descritor>(), "mapa de memoria estranho");
        (0..self.tam / self.passo).filter_map(|i| {
            let d = unsafe { (guarda().add(i * self.passo) as *const Descritor).read_unaligned() };
            let uso = match d.tipo {
                7 => Uso::Livre,
                3 | 4 => Uso::DaUefi,
                1 | 2 | 5 | 6 | 9 | 10 => Uso::Outra,
                _ => return None,
            };
            Some(Trecho { inicio: d.inicio, fim: d.inicio + d.paginas * QUADRO, uso })
        })
    }
}

// Um bit por quadro: 1 = ocupado
struct Quadros { bits: *mut u64, total: usize, livres: usize }
static mut QUADROS: Quadros = Quadros { bits: null_mut(), total: 0, livres: 0 };

// Um nucleo so, e nenhuma interrupcao usa a memoria: rever as duas coisas quando mudarem
fn quadros() -> &'static mut Quadros { unsafe { &mut *addr_of_mut!(QUADROS) } }

impl Quadros {
    fn ocupado(&self, i: usize) -> bool { unsafe { *self.bits.add(i / 64) >> (i % 64) & 1 != 0 } }

    fn marca(&mut self, i: usize, n: usize, ocupa: bool) {
        assert!(i + n <= self.total, "quadro fora da memoria");
        for k in i..i + n {
            assert!(self.ocupado(k) != ocupa, "quadro {k:#x} pego ou devolvido duas vezes");
            unsafe { *self.bits.add(k / 64) ^= 1 << (k % 64); }
        }
        if ocupa { self.livres -= n } else { self.livres += n }
    }
}

/// Prepara a distribuicao, so com a memoria que ja estava livre.
///
/// # Safety
/// Depois de sair da UEFI, uma vez so.
pub unsafe fn instala(mapa: &Mapa) {
    let fim = mapa.trechos().filter(|t| t.uso != Uso::Outra).map(|t| t.fim).max().unwrap_or(0);
    let total = (fim / QUADRO) as usize;
    let palavras = total.div_ceil(64);
    let tam = (palavras as u64 * 8).next_multiple_of(QUADRO);
    let lugar = mapa.trechos()
        .filter(|t| t.uso == Uso::Livre)
        .map(|t| (t.inicio.max(PRIMEIRO), t.fim))
        .find(|(i, f)| i + tam <= *f)
        .expect("sem memoria para o controle dos quadros").0;
    let q = quadros();
    *q = Quadros { bits: lugar as *mut u64, total, livres: 0 };
    core::slice::from_raw_parts_mut(q.bits, palavras).fill(u64::MAX);
    solta(mapa, Uso::Livre);
    q.marca((lugar / QUADRO) as usize, (tam / QUADRO) as usize, true);
}

/// Devolve o que era da UEFI.
///
/// # Safety
/// So depois de trocar a pilha e as tabelas de pagina, que moravam nessa memoria.
pub unsafe fn recupera(mapa: &Mapa) { solta(mapa, Uso::DaUefi); }

fn solta(mapa: &Mapa, uso: Uso) {
    for t in mapa.trechos().filter(|t| t.uso == uso) {
        let i = t.inicio.max(PRIMEIRO);
        if i < t.fim { devolve(i, ((t.fim - i) / QUADRO) as usize); }
    }
}

// `n` quadros seguidos, com o conteudo que estiver la
pub fn pega(n: usize) -> Option<u64> {
    let q = quadros();
    if n == 0 || n > q.livres { return None; }
    let (mut i, mut seguidos) = (0, 0);
    while i < q.total {
        if i % 64 == 0 && unsafe { *q.bits.add(i / 64) } == u64::MAX {
            seguidos = 0;
            i += 64;
            continue;
        }
        seguidos = if q.ocupado(i) { 0 } else { seguidos + 1 };
        i += 1;
        if seguidos == n {
            q.marca(i - n, n, true);
            return Some((i - n) as u64 * QUADRO);
        }
    }
    None
}

pub fn devolve(inicio: u64, n: usize) { quadros().marca((inicio / QUADRO) as usize, n, false); }

pub fn livres() -> usize { quadros().livres }
