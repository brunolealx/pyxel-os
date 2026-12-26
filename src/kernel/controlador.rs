// Os controladores USB que cuidam de qualquer aparelho, com os mesmos pedidos para todos: o USB 3 (`xhci`),
// o USB 2 (`ehci`) e um dos USB 1 (`ohci`). O numero de cada um diz de que tipo ele e: veja `POR_TIPO`.
use alloc::vec::Vec;

pub use super::xhci::{dorme, Canal, Erro, Hub, Lugar, GRANDE, LENTA, LIGADO, MUDOU, PEDIDO, RAPIDA, SUPER, TROCOU};
use super::{ehci, ohci, pci::Placa, usb::Entrada, xhci};

const POR_TIPO: usize = 1000;

macro_rules! passa {
    ($($nome:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => { $(
        pub fn $nome(c: usize, $($a: $t),*) -> $r { match c / POR_TIPO { 0 => xhci::$nome(c, $($a),*), 1 => ehci::$nome(c % POR_TIPO, $($a),*), _ => ohci::$nome(c % POR_TIPO, $($a),*) } }
    )* };
}
passa! {
    ve_porta(p: u8) -> u32;
    acorda_porta(p: u8, de_novo: bool) -> Option<u8>;
    fecha(v: u8) -> ();
    muda_pacote(v: u8, tam: u16) -> Result<(), Erro>;
    configura(v: u8, velocidade: u8, canais: &[Canal], hub: Option<Hub>) -> Result<(), Erro>;
    escuta(v: u8, indice: u8, leva: Option<Entrada>) -> Result<(), Erro>;
    parou(v: u8) -> bool;
    retoma(v: u8) -> Result<(), Erro>;
    pede(v: u8, tipo: u8, qual: u8, valor: u16, indice: u16, para: &mut [u8]) -> Result<(), Erro>;
    destrava(v: u8, indice: u8) -> Result<(), Erro>;
    manda(v: u8, indice: u8, dados: &[u8]) -> Result<(), Erro>;
    manda_muito(v: u8, indice: u8, dados: &[u8], ms: u64) -> Result<usize, Erro>;
    recebe(v: u8, indice: u8, para: &mut [u8], ms: u64) -> Result<usize, Erro>;
}

pub fn abre(l: &Lugar, velocidade: u8, tradutor: Option<(u8, u8)>) -> Result<u8, Erro> {
    let dele = Lugar { controle: l.controle % POR_TIPO, ..*l };
    match l.controle / POR_TIPO { 0 => xhci::abre(&dele, velocidade, tradutor), 1 => ehci::abre(&dele, velocidade, tradutor), _ => ohci::abre(&dele, velocidade, tradutor) }
}

pub fn atende() {
    xhci::atende();
    ehci::atende();
    ohci::atende();
}

// O USB 2 vem antes do USB 1, porque lhe entrega os aparelhos dele
pub fn instala() -> Vec<(Placa, bool)> { [xhci::instala(), ehci::instala(), ohci::instala()].concat() }

/// Quantas portas tem cada controlador que ainda responde
pub fn portas() -> Vec<(usize, u8)> {
    [xhci::portas(), ehci::portas(), ohci::portas()].into_iter().enumerate().flat_map(|(t, todas)| todas.into_iter().map(move |(c, p)| (c + t * POR_TIPO, p))).collect()
}
