// Discos e leitores de CD IDE, pelas portas de sempre. Funciona ate com os discos mais antigos que aceitam LBA.
use alloc::{boxed::Box, vec::Vec};

use super::cd::{Cd, Pacote, ORDEM_TAM};
use super::{Leitor, Tamanho, SETOR};
use crate::kernel::interrupcoes::agora;
use crate::kernel::portas::{manda, manda16, pega, pega16};

const LE: u8 = 0x20;
const LE_48: u8 = 0x24;
const QUEM_E: u8 = 0xEC;
const QUEM_E_CD: u8 = 0xA1;
const PACOTE: u8 = 0xA0;
const OCUPADO: u8 = 0x80;
const DADOS: u8 = 0x08;
const DEFEITO: u8 = 0x21;

#[derive(Clone, Copy)]
struct Canal { porta: u16, segundo: u8 }
struct Ide { c: Canal, t: Tamanho }

pub fn acha(todos: &mut Vec<Box<dyn Leitor>>) {
    for (porta, segundo) in [(0x1F0, 0), (0x1F0, 1), (0x170, 0), (0x170, 1)] {
        let c = Canal { porta, segundo };
        let mut v = [0u8; SETOR];
        unsafe {
            if pega(porta + 7) == 0xFF { continue; } // nada ligado nessas portas
            manda(porta + 0x206, 2); // sem interrupcoes
            if c.pergunta(QUEM_E, &mut v).is_some() {
                if let Some(t) = Tamanho::le(&v).filter(|t| t.setor == SETOR) { todos.push(Box::new(Ide { c, t })); }
            // Um leitor de CD recusa a primeira pergunta, e deixa a marca dele nestas portas
            } else if pega(porta + 4) == 0x14 && pega(porta + 5) == 0xEB && c.pergunta(QUEM_E_CD, &mut v).is_some() {
                todos.push(Box::new(Cd::novo(c)));
            }
        }
    }
}

impl Canal {
    unsafe fn pergunta(&self, ordem: u8, v: &mut [u8]) -> Option<()> {
        self.escolhe(0xA0)?;
        for r in 2..6 { manda(self.porta + r, 0); }
        manda(self.porta + 7, ordem);
        // Um lugar vazio responde zero
        if pega(self.porta + 7) == 0 { return None; }
        self.recebe(v)
    }

    unsafe fn espera(&self) -> Option<u8> {
        let fim = agora() + 5000;
        loop {
            let e = pega(self.porta + 7);
            if e & OCUPADO == 0 { return Some(e); }
            if agora() > fim { return None; }
        }
    }

    unsafe fn escolhe(&self, v: u8) -> Option<()> {
        self.espera()?;
        manda(self.porta + 6, v | self.segundo << 4);
        // A troca de disco leva 400 ns, o tempo de umas leituras
        for _ in 0..15 { pega(self.porta + 0x206); }
        self.espera().map(|_| ())
    }

    unsafe fn espera_dados(&self) -> Option<()> {
        let fim = agora() + 5000;
        loop {
            let e = self.espera()?;
            if e & DEFEITO != 0 { return None; }
            if e & DADOS != 0 { return Some(()); }
            if agora() > fim { return None; }
        }
    }

    unsafe fn recebe(&self, para: &mut [u8]) -> Option<()> {
        self.espera_dados()?;
        for par in para.chunks_exact_mut(2) { par.copy_from_slice(&pega16(self.porta).to_le_bytes()); }
        Some(())
    }
}

impl Leitor for Ide {
    fn tipo(&self) -> &'static str { "IDE" }
    fn setores(&self) -> u64 { self.t.setores }

    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> {
        for (i, parte) in para.chunks_mut(128 * SETOR).enumerate() {
            let s = setor + i as u64 * 128;
            let n = parte.len() / SETOR;
            unsafe {
                let r = self.c.porta;
                if self.t.usa_48 {
                    self.c.escolhe(0x40)?;
                    for (k, v) in [(2, 0), (3, s >> 24), (4, s >> 32), (5, s >> 40)] { manda(r + k, v as u8); }
                } else {
                    if s + n as u64 > 1 << 28 { return None; }
                    self.c.escolhe(0xE0 | (s >> 24) as u8)?;
                }
                for (k, v) in [(2, n as u64), (3, s), (4, s >> 8), (5, s >> 16)] { manda(r + k, v as u8); }
                manda(r + 7, if self.t.usa_48 { LE_48 } else { LE });
                for um in parte.chunks_exact_mut(SETOR) {
                    pega(r + 0x206);
                    self.c.recebe(um)?;
                }
            }
        }
        Some(())
    }
}

impl Pacote for Canal {
    fn tipo(&self) -> &'static str { "CD IDE" }

    fn pede(&mut self, ordem: [u8; ORDEM_TAM], para: &mut [u8]) -> Option<()> {
        unsafe {
            let r = self.porta;
            self.escolhe(0xA0)?;
            // Pelas portas, e ate 2048 bytes por vez
            for (k, v) in [(1, 0), (4, 0), (5, 8)] { manda(r + k, v); }
            manda(r + 7, PACOTE);
            self.espera_dados()?;
            for par in ordem.chunks_exact(2) { manda16(r, u16::from_le_bytes([par[0], par[1]])); }
            let mut feito = 0;
            while feito < para.len() {
                for _ in 0..4 { pega(r + 0x206); }
                self.espera_dados()?;
                let vem = u16::from_le_bytes([pega(r + 4), pega(r + 5)]) as usize;
                if vem == 0 || vem % 2 != 0 { return None; }
                for _ in 0..vem / 2 {
                    let v = pega16(r).to_le_bytes();
                    // O que passar do pedido vai fora
                    if let Some(p) = para.get_mut(feito..feito + 2) { p.copy_from_slice(&v); }
                    feito += 2;
                }
            }
            for _ in 0..4 { pega(r + 0x206); }
            (self.espera()? & DEFEITO == 0).then_some(())
        }
    }
}
