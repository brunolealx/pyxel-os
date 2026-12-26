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
pub enum Uso { Livre, DaUefi, Outra, Reservada }

#[derive(Clone, Copy)]
pub struct Trecho { pub inicio: u64, pub fim: u64, pub uso: Uso }

pub struct Mapa { pub tam: usize, pub passo: usize }

impl Mapa {
    // So o que e memoria de verdade: reservado, defeituoso e enderecos de placas ficam de fora.
    // A UEFI pode usar um passo maior que a nossa estrutura: anda sempre pelo passo dela.
    pub fn trechos(&self) -> impl Iterator<Item = Trecho> + '_ { self.todos().filter(|t| t.uso != Uso::Reservada) }

    /// O que a UEFI ainda usa quando o kernel pede algo a ela, e se e uma placa em vez de memoria
    pub fn da_uefi_viva(&self) -> impl Iterator<Item = (Trecho, bool)> + '_ {
        self.descritores().filter(|d| d.atributos >> 63 != 0).map(|d| (d.trecho(), matches!(d.tipo, 11 | 12)))
    }

    fn todos(&self) -> impl Iterator<Item = Trecho> + '_ { self.descritores().map(|d| d.trecho()) }

    fn descritores(&self) -> impl Iterator<Item = Descritor> + '_ {
        assert!(self.passo >= core::mem::size_of::<Descritor>(), "mapa de memoria estranho");
        (0..self.tam / self.passo).map(|i| unsafe { (guarda().add(i * self.passo) as *const Descritor).read_unaligned() })
    }
}

impl Descritor {
    fn trecho(&self) -> Trecho {
        let uso = match self.tipo {
            7 => Uso::Livre,
            3 | 4 => Uso::DaUefi,
            1 | 2 | 5 | 6 | 9 | 10 => Uso::Outra,
            _ => Uso::Reservada,
        };
        Trecho { inicio: self.inicio, fim: self.inicio.saturating_add(self.paginas.saturating_mul(QUADRO)), uso }
    }
}

/// Os pedacos que so servem para `uso`, uma vez cada. Alguns fabricantes entregam trechos repetidos ou um por cima
/// do outro: ai vale o mais cuidadoso, e o que ja estava livre nao se devolve de novo com o que era da UEFI.
pub fn reparte<I: Iterator<Item = Trecho>>(todos: impl Fn() -> I, uso: Uso, mut faz: impl FnMut(u64, u64)) {
    for (k, t) in todos().enumerate().filter(|(_, t)| t.uso == uso) {
        let de_outro = || todos().enumerate().filter(move |(i, o)| match o.uso {
            _ if o.inicio >= o.fim => false,
            u if u == uso => *i < k,
            Uso::DaUefi => false,
            Uso::Livre | Uso::Outra | Uso::Reservada => true,
        }).map(|(_, o)| o);
        let mut a = t.inicio;
        while a < t.fim {
            if let Some(o) = de_outro().find(|o| o.inicio <= a && a < o.fim) { a = o.fim; continue; }
            let fim = de_outro().map(|o| o.inicio).filter(|&i| i > a).fold(t.fim, u64::min);
            faz(a, fim);
            a = fim;
        }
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
    let mut lugar = None;
    reparte(|| mapa.todos(), Uso::Livre, |i, f| {
        let i = i.max(PRIMEIRO);
        if lugar.is_none() && i.saturating_add(tam) <= f { lugar = Some(i); }
    });
    let lugar = lugar.expect("sem memoria para o controle dos quadros");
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
    reparte(|| mapa.todos(), uso, |i, f| {
        let i = i.max(PRIMEIRO);
        if i < f { devolve(i, ((f - i) / QUADRO) as usize); }
    });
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

/// Todos os quadros que o mapa da memoria alcanca
pub fn total() -> usize { quadros().total }
pub fn livres() -> usize { quadros().livres }
