// Os controladores USB que cuidam de qualquer aparelho, com os mesmos pedidos para todos: o USB 3 (`xhci`)
// e os de antes dele (`filas`), que tem os numeros depois de `ANTIGOS`.
use alloc::vec::Vec;

pub use super::xhci::{dorme, Canal, Erro, Hub, Lugar, GRANDE, LENTA, LIGADO, MUDOU, PEDIDO, RAPIDA, SUPER, TROCOU};
use super::{filas, pci::Placa, usb::Entrada, xhci};

const ANTIGOS: usize = 1000;
/// Se o controlador sabe guardar uma fila de pacotes, para um adaptador de rede
pub fn com_pacotes(c: usize) -> bool { c < ANTIGOS }

macro_rules! passa {
    ($($nome:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => { $(
        pub fn $nome(c: usize, $($a: $t),*) -> $r { if c < ANTIGOS { xhci::$nome(c, $($a),*) } else { filas::$nome(c - ANTIGOS, $($a),*) } }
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
    if l.controle < ANTIGOS { xhci::abre(l, velocidade, tradutor) } else { filas::abre(&Lugar { controle: l.controle - ANTIGOS, ..*l }, velocidade, tradutor) }
}

pub fn atende() {
    xhci::atende();
    filas::atende();
}

pub fn instala() -> Vec<(Placa, bool)> { [xhci::instala(), filas::instala()].concat() }

/// Quantas portas tem cada controlador que ainda responde
pub fn portas() -> Vec<(usize, u8)> {
    xhci::portas().into_iter().chain(filas::portas().into_iter().map(|(c, p)| (c + ANTIGOS, p))).collect()
}
