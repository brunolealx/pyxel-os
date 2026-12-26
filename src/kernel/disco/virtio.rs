// Disco virtio 1.0, o que o Pyxel.exe usa no QEMU: o firmware abre bem mais rapido com ele do
// que com um IDE. E nele que ficam os arquivos que a pessoa cria.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::copy_nonoverlapping;

use super::{Leitor, SETOR};
use crate::kernel::memoria::{self, QUADRO};
use crate::kernel::pci::{self, Placa};
use crate::kernel::virtio::{self, Descritor, Fila, ELA_ESCREVE};
use crate::kernel::ate;

const MAX: usize = 128; // setores por pedido
const TEM_MAIS: u16 = 1;
const LEITURA: u32 = 0;
const GRAVACAO: u32 = 1;

#[repr(C)]
struct Pedido { ordem: u32, zero: u32, setor: u64 }

// `lugar` guarda o pedido e a resposta em um quadro, e os setores nos seguintes
struct Virtio { fila: Fila, lugar: u64, setores: u64 }
const RESPOSTA: u64 = 64;

pub fn acha(todos: &mut Vec<Box<dyn Leitor>>) {
    for p in pci::placas().filter(|p| p.marca == 0x1AF4 && matches!(p.modelo, 0x1001 | 0x1042)) {
        if let Some(d) = unsafe { liga(&p) } { todos.push(Box::new(d)); }
    }
}

unsafe fn liga(p: &Placa) -> Option<Virtio> {
    let l = virtio::liga(p, 0)?;
    let fila = l.fila(0, 0)?;
    if fila.n < 3 { return None; }
    let lugar = memoria::pega(1 + (MAX * SETOR).div_ceil(QUADRO as usize))?;
    l.pronto();
    Some(Virtio { fila, lugar, setores: (l.propria as *const u64).read_volatile() })
}

impl Leitor for Virtio {
    fn tipo(&self) -> &'static str { "virtio" }
    fn setores(&self) -> u64 { self.setores }
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> {
        para.chunks_mut(MAX * SETOR).enumerate().try_for_each(|(i, p)| self.pede(LEITURA, setor + (i * MAX) as u64, p.len(), |d| p.copy_from_slice(d)))
    }
    fn grava(&self) -> bool { true }
    fn escreve(&mut self, setor: u64, de: &[u8]) -> Option<()> {
        de.chunks(MAX * SETOR).enumerate().try_for_each(|(i, p)| {
            self.livre()?;
            unsafe { copy_nonoverlapping(p.as_ptr(), (self.lugar + QUADRO) as *mut u8, p.len()); }
            self.pede(GRAVACAO, setor + (i * MAX) as u64, p.len(), |_| ())
        })
    }
}

impl Virtio {
    // Se um pedido antigo ficou sem resposta, a placa ainda pode mexer no lugar dele
    fn livre(&self) -> Option<()> { (self.fila.visto == self.fila.posto).then_some(()) }

    fn pede(&mut self, ordem: u32, setor: u64, tam: usize, usa: impl FnOnce(&[u8])) -> Option<()> {
        self.livre()?;
        let (resposta, dados) = (self.lugar + RESPOSTA, self.lugar + QUADRO);
        unsafe {
            (self.lugar as *mut Pedido).write_volatile(Pedido { ordem, zero: 0, setor });
            (resposta as *mut u8).write_volatile(0xFF);
            self.fila.descritor(0).write(Descritor { endereco: self.lugar, tam: 16, marcas: TEM_MAIS, prox: 1 });
            self.fila.descritor(1).write(Descritor { endereco: dados, tam: tam as u32, marcas: TEM_MAIS | if ordem == LEITURA { ELA_ESCREVE } else { 0 }, prox: 2 });
            self.fila.descritor(2).write(Descritor { endereco: resposta, tam: 1, marcas: ELA_ESCREVE, prox: 0 });
        }
        self.fila.poe(0);
        self.fila.avisa();
        if !ate(5000, || self.fila.tira().is_some()) { return None; }
        unsafe {
            if (resposta as *const u8).read_volatile() != 0 { return None; }
            usa(core::slice::from_raw_parts(dados as *const u8, tam));
        }
        Some(())
    }
}
