// Discos e leitores de CD SATA, pelo controlador AHCI: quase todo computador de 2006 em diante.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::cd::{Cd, Pacote, ORDEM_TAM};
use super::{Leitor, Tamanho, SETOR};
use crate::kernel::memoria::{self, QUADRO};
use crate::kernel::pci::{self, Placa};
use crate::kernel::{ate, Registros};

// Do controlador
const PODE: u64 = 0;
const GERAL: u64 = 4;
const PORTAS: u64 = 0x0C;
const PODE_2: u64 = 0x24;
const DE_QUEM: u64 = 0x28;
const ALCANCA_TUDO: u32 = 1 << 31;
const E_AHCI: u32 = 1 << 31;
// De cada porta
const LISTA: u64 = 0;
const RESPOSTAS: u64 = 8;
const AVISOS: u64 = 0x10;
const ORDEM: u64 = 0x18;
const ESTADO: u64 = 0x20;
const TIPO: u64 = 0x24;
const CABO: u64 = 0x28;
const ERROS: u64 = 0x30;
const PEDIDOS: u64 = 0x38;

const ANDA: u32 = 1;
const RECEBE: u32 = 1 << 4;
const RECEBENDO: u32 = 1 << 14;
const ANDANDO: u32 = 1 << 15;
const DEFEITO: u32 = 1 << 30;
const OCUPADO: u32 = 0x88;
const E_CD: u32 = 0xEB14_0101;

const QUEM_E: u8 = 0xEC;
const LE: u8 = 0xC8;
const LE_48: u8 = 0x25;
const PACOTE: u8 = 0xA0;

const MAX: usize = 128; // setores do kernel por pedido
// Em um quadro: a lista de pedidos, as respostas e a tabela do unico pedido. Os dados vem depois.
const ONDE_RESPOSTAS: u64 = 1024;
const ONDE_TABELA: u64 = 2048;

struct Porta { r: Registros, lugar: u64 }
struct Sata { p: Porta, t: Tamanho }

pub fn acha(todos: &mut Vec<Box<dyn Leitor>>) {
    for p in pci::placas().filter(|p| p.classe == 1 && p.tipo == 6) { unsafe { liga(&p, todos); } }
}

unsafe fn liga(placa: &Placa, todos: &mut Vec<Box<dyn Leitor>>) -> Option<()> {
    placa.acorda();
    let r = Registros::novos(placa.area(5)?, 0x1100);
    // O firmware pode ainda se achar dono dele
    if r.le(PODE_2) & 1 != 0 {
        r.poe(DE_QUEM, r.le(DE_QUEM) | 2);
        ate(1000, || r.le(DE_QUEM) & 1 == 0);
    }
    r.poe(GERAL, r.le(GERAL) & !2 | E_AHCI);
    let portas = r.le(PORTAS);
    for i in (0..32).filter(|i| portas & 1 << i != 0) {
        let Some(mut p) = Porta::liga(Registros(r.0 + 0x100 + i * 0x80), r.le(PODE) & ALCANCA_TUDO != 0) else { continue };
        if p.r.le(TIPO) == E_CD {
            todos.push(Box::new(Cd::novo(p)));
        } else {
            let mut v = [0; SETOR];
            if p.pede(QUEM_E, 0, 0, None, &mut v).is_none() { continue; }
            if let Some(t) = Tamanho::le(&v) { todos.push(Box::new(Sata { p, t })); }
        }
    }
    Some(())
}

impl Porta {
    unsafe fn liga(r: Registros, alcanca_tudo: bool) -> Option<Porta> {
        if r.le(CABO) & 15 != 3 { return None; } // nada ligado nela
        r.poe(ORDEM, r.le(ORDEM) & !ANDA);
        if !ate(500, || r.le(ORDEM) & ANDANDO == 0) { return None; }
        r.poe(ORDEM, r.le(ORDEM) & !RECEBE);
        if !ate(500, || r.le(ORDEM) & RECEBENDO == 0) { return None; }

        let quadros = 1 + (MAX * SETOR).div_ceil(QUADRO as usize);
        let lugar = memoria::pega(quadros)?;
        let p = Porta { r, lugar };
        if !alcanca_tudo && lugar + quadros as u64 * QUADRO > 1 << 32 { memoria::devolve(lugar, quadros); return None; }
        (lugar as *mut u8).write_bytes(0, QUADRO as usize);
        for (onde, v) in [(LISTA, lugar), (RESPOSTAS, lugar + ONDE_RESPOSTAS)] {
            r.poe(onde, v as u32);
            r.poe(onde + 4, (v >> 32) as u32);
        }
        // Sem interrupcoes
        r.poe(AVISOS + 4, 0);
        p.anda();
        if !ate(5000, || r.le(ESTADO) & OCUPADO == 0) { p.para(); memoria::devolve(lugar, quadros); return None; }
        Some(p)
    }

    unsafe fn anda(&self) {
        let r = &self.r;
        r.poe(ERROS, u32::MAX);
        r.poe(AVISOS, u32::MAX);
        r.poe(ORDEM, r.le(ORDEM) | RECEBE);
        r.poe(ORDEM, r.le(ORDEM) | ANDA);
    }

    // Depois disto a porta nao mexe mais na memoria
    unsafe fn para(&self) -> bool {
        let r = &self.r;
        r.poe(ORDEM, r.le(ORDEM) & !ANDA);
        let a = ate(500, || r.le(ORDEM) & ANDANDO == 0);
        r.poe(ORDEM, r.le(ORDEM) & !RECEBE);
        a && ate(500, || r.le(ORDEM) & RECEBENDO == 0)
    }

    fn pede(&mut self, ordem: u8, setor: u64, n: usize, pacote: Option<[u8; ORDEM_TAM]>, para: &mut [u8]) -> Option<()> {
        if para.len() > MAX * SETOR { return None; }
        let (r, tabela, dados) = (self.r, self.lugar + ONDE_TABELA, self.lugar + QUADRO);
        unsafe {
            // Um pedido antigo sem resposta ainda poderia escrever aqui
            if r.le(PEDIDOS) & 1 != 0 { return None; }
            let s = setor.to_le_bytes();
            let mut fis = [0x27, 0x80, ordem, pacote.is_some() as u8, s[0], s[1], s[2], 0x40, s[3], s[4], s[5], 0, n as u8, (n >> 8) as u8, 0, 0, 0, 0, 0, 0];
            if pacote.is_some() { (fis[5], fis[6], fis[7]) = (0, 8, 0); }
            if ordem == LE { fis[7] |= s[3] & 15; }
            (tabela as *mut [u8; 20]).write_volatile(fis);
            if let Some(p) = pacote { ((tabela + 0x40) as *mut [u8; ORDEM_TAM]).write_volatile(p); }
            ((tabela + 0x80) as *mut [u32; 4]).write_volatile([dados as u32, (dados >> 32) as u32, 0, (para.len() as u32).wrapping_sub(1)]);
            // 5 palavras no pedido, um trecho de dados se houver
            let cabeca = 5 | (pacote.is_some() as u32) << 5 | (!para.is_empty() as u32) << 16;
            (self.lugar as *mut [u32; 4]).write_volatile([cabeca, 0, tabela as u32, (tabela >> 32) as u32]);
            fence(SeqCst);
            r.poe(AVISOS, u32::MAX);
            r.poe(PEDIDOS, 1);
            let terminou = ate(10_000, || r.le(PEDIDOS) & 1 == 0 || r.le(AVISOS) & DEFEITO != 0);
            if !terminou || r.le(AVISOS) & DEFEITO != 0 || r.le(ESTADO) & 1 != 0 {
                // Depois de um erro a porta para, e precisa comecar de novo
                if self.para() { self.anda(); }
                return None;
            }
            fence(SeqCst);
            copy_nonoverlapping(dados as *const u8, para.as_mut_ptr(), para.len());
        }
        Some(())
    }
}

impl Leitor for Sata {
    fn tipo(&self) -> &'static str { "SATA" }
    fn setor(&self) -> usize { self.t.setor }
    fn setores(&self) -> u64 { self.t.setores }

    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> {
        let um = self.t.setor;
        for (i, parte) in para.chunks_mut(MAX * SETOR).enumerate() {
            self.p.pede(if self.t.usa_48 { LE_48 } else { LE }, setor + (i * MAX * SETOR / um) as u64, parte.len() / um, None, parte)?;
        }
        Some(())
    }
}

impl Pacote for Porta {
    fn tipo(&self) -> &'static str { "CD SATA" }
    fn pede(&mut self, ordem: [u8; ORDEM_TAM], para: &mut [u8]) -> Option<()> { self.pede(PACOTE, 0, 0, Some(ordem), para) }
}
