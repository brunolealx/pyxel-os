// Disco virtio 1.0, o que o Pyxel.exe usa no QEMU: o firmware abre bem mais rapido com ele do
// que com um IDE. So le: a unica ordem que sai daqui e a de leitura.
use core::ptr::{addr_of_mut, copy_nonoverlapping};

use super::memoria::{self, QUADRO};
use super::virtio::{self, Descritor, Fila, ELA_ESCREVE};
use super::interrupcoes;

pub const SETOR: usize = 512;
pub const MAX: usize = 128; // setores por pedido
const TEM_MAIS: u16 = 1;
const LEITURA: u32 = 0;

#[repr(C)]
struct Pedido { ordem: u32, zero: u32, setor: u64 }

// `lugar` guarda o pedido e a resposta em um quadro, e os setores nos seguintes
struct Disco { fila: Fila, lugar: u64, setores: u64 }
static mut DISCO: Option<Disco> = None;
const RESPOSTA: u64 = 64;

fn disco() -> Option<&'static mut Disco> { unsafe { (*addr_of_mut!(DISCO)).as_mut() } }

unsafe fn liga() -> Option<Disco> {
    let p = virtio::acha([0x1001, 0x1042])?;
    let l = virtio::liga(&p, 0)?;
    let fila = l.fila(0, 0)?;
    if fila.n < 3 { return None; }
    let lugar = memoria::pega(1 + (MAX * SETOR).div_ceil(QUADRO as usize))?;
    l.pronto();
    Some(Disco { fila, lugar, setores: (l.propria as *const u64).read_volatile() })
}

/// Tamanho do disco em setores, se houver um. Liga ele na primeira vez.
pub fn setores() -> Option<u64> {
    if disco().is_none() { unsafe { *addr_of_mut!(DISCO) = liga(); } }
    disco().map(|d| d.setores)
}

/// Le ate MAX setores inteiros
pub fn le(setor: u64, para: &mut [u8]) -> Option<()> {
    let d = disco()?;
    // Se um pedido antigo ficou sem resposta, a placa ainda pode escrever no lugar dele
    if para.len() > MAX * SETOR || d.fila.visto != d.fila.posto { return None; }
    let (resposta, dados) = (d.lugar + RESPOSTA, d.lugar + QUADRO);
    unsafe {
        (d.lugar as *mut Pedido).write_volatile(Pedido { ordem: LEITURA, zero: 0, setor });
        (resposta as *mut u8).write_volatile(0xFF);
        d.fila.descritor(0).write(Descritor { endereco: d.lugar, tam: 16, marcas: TEM_MAIS, prox: 1 });
        d.fila.descritor(1).write(Descritor { endereco: dados, tam: para.len() as u32, marcas: TEM_MAIS | ELA_ESCREVE, prox: 2 });
        d.fila.descritor(2).write(Descritor { endereco: resposta, tam: 1, marcas: ELA_ESCREVE, prox: 0 });
    }
    d.fila.poe(0);
    d.fila.avisa();
    let fim = interrupcoes::agora() + 5000;
    while d.fila.tira().is_none() { if interrupcoes::agora() > fim { return None; } }
    unsafe {
        if (resposta as *const u8).read_volatile() != 0 { return None; }
        copy_nonoverlapping(dados as *const u8, para.as_mut_ptr(), para.len());
    }
    Some(())
}
