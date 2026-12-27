// Um disco feito de memoria, para quando o programa nao cabe no pendrive: some ao desligar. So existe depois que
// alguem pede. E um FAT32 como os outros, e gasta memoria so com o que for escrito.
use alloc::{vec, vec::Vec};
use core::ptr::{copy_nonoverlapping, write_bytes};

use super::{Leitor, SETOR};
use crate::kernel::memoria::{self, QUADRO};

const PEDACO: usize = 256 * QUADRO as usize;
const SETORES: u32 = 1 << 21; // 1 GB
const POR_BLOCO: u32 = 8;
const RESERVADOS: u32 = 32;

pub struct Ram { pedacos: Vec<u64> }

impl Ram {
    pub fn novo() -> Option<Ram> {
        let mut r = Ram { pedacos: vec![0; (SETORES as usize * SETOR).div_ceil(PEDACO)] };
        let tabela = (SETORES / POR_BLOCO * 4).div_ceil(SETOR as u32) + 1;
        let mut b = [0; SETOR];
        let mut poe = |onde: usize, v: &[u8]| b[onde..onde + v.len()].copy_from_slice(v);
        poe(0, b"\xEB\x58\x90PYXEL OS");
        poe(11, &(SETOR as u16).to_le_bytes());
        poe(13, &[POR_BLOCO as u8, RESERVADOS as u8, 0, 2]);
        poe(21, &[0xF8]);
        poe(32, &SETORES.to_le_bytes());
        poe(36, &tabela.to_le_bytes());
        poe(44, &2u32.to_le_bytes());
        poe(66, &[0x29]);
        poe(71, b"NA MEMORIA FAT32   ");
        poe(510, &[0x55, 0xAA]);
        r.escreve(0, &b)?;
        // O comeco de cada tabela: dois itens que o FAT reserva, e a pasta de cima, em um bloco so
        let mut t = [0; SETOR];
        for (i, v) in [0x0FFF_FFF8u32, 0x0FFF_FFFF, 0x0FFF_FFFF].iter().enumerate() { t[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()); }
        for copia in 0..2 { r.escreve((RESERVADOS + copia * tabela) as u64, &t)?; }
        Some(r)
    }
}

// Cada setor, com o pedaco de memoria em que ele mora e a posicao la dentro
fn lugar(setor: u64) -> (usize, usize) { let b = setor as usize * SETOR; (b / PEDACO, b % PEDACO) }

impl Leitor for Ram {
    fn tipo(&self) -> &'static str { "na memoria" }
    fn setores(&self) -> u64 { SETORES as u64 }
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> {
        for (i, p) in para.chunks_mut(SETOR).enumerate() {
            let (qual, dentro) = lugar(setor + i as u64);
            match *self.pedacos.get(qual)? { 0 => p.fill(0), m => unsafe { copy_nonoverlapping((m as usize + dentro) as *const u8, p.as_mut_ptr(), p.len()) } }
        }
        Some(())
    }
    fn grava(&self) -> bool { true }
    fn escreve(&mut self, setor: u64, de: &[u8]) -> Option<()> {
        for (i, p) in de.chunks(SETOR).enumerate() {
            let (qual, dentro) = lugar(setor + i as u64);
            let m = self.pedacos.get_mut(qual)?;
            if *m == 0 {
                *m = memoria::pega(PEDACO / QUADRO as usize)?;
                unsafe { write_bytes(*m as *mut u8, 0, PEDACO); }
            }
            unsafe { copy_nonoverlapping(p.as_ptr(), (*m as usize + dentro) as *mut u8, p.len()); }
        }
        Some(())
    }
}
