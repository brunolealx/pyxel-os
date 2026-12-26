// Intel PRO/100 (8255x), a placa de rede da Intel de 1995 a 2008, muitas vezes dentro da propria placa-mae.
use alloc::boxed::Box;
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::{copia_para, memoria_baixa, Motor, RESERVADO};
use crate::kernel::interrupcoes::espera;
use crate::kernel::pci::Placa;
use crate::kernel::{ate, Registros};

const ESTADO: u64 = 0;
const ORDEM: u64 = 2;
const SEM_AVISOS: u64 = 3;
const ONDE: u64 = 4;
const REINICIO: u64 = 8;
const EEPROM: u64 = 0x0E;

// Ordens para as duas metades da placa: a que envia e a que recebe
const ENVIO_COMECA: u8 = 0x10;
const ENVIO_BASE: u8 = 0x60;
const RECEPCAO_COMECA: u8 = 1;
const RECEPCAO_BASE: u8 = 6;

// O que pedir em um bloco
const E_ENDERECO: u16 = 1;
const E_JEITO: u16 = 2;
const E_PACOTE: u16 = 4;
const ULTIMO: u16 = 1 << 15;
const FEITO: u16 = 1 << 15;
const BOM: u16 = 1 << 13;

const DE_RECEBER: usize = 16;
const NADA: u32 = u32::MAX;
const PACOTE_MAX: u32 = 1520;

// O jeito de trabalhar, na ordem do manual: tudo no comum, com cabo de par trancado, completando pacotes curtos,
// so com o que for para esta placa ou para todos
const JEITO: [u8; 22] = [22, 8, 0, 1, 0, 0, 0x32, 7, 1, 0, 0x2E, 0, 0x60, 0, 0xF2, 0x48, 0, 0x40, 0xF2, 0x80, 0x3F, 5];

// No comeco de `base`, os blocos de ordem; depois de um quadro, os lugares de receber
struct Pro100 { r: Registros, base: u32, prox: usize, mac: [u8; 6] }

pub fn serve(p: &Placa) -> bool {
    p.marca == 0x8086 && matches!(p.modelo, 0x1029..=0x1034 | 0x1038..=0x103E | 0x1050..=0x1057 | 0x1059 | 0x1064..=0x106B | 0x1091..=0x1095 | 0x10FE | 0x1209 | 0x1229 | 0x2449 | 0x2459 | 0x245D | 0x27DC)
}

unsafe fn le16(r: &Registros, onde: u64) -> u16 { ((r.0 + onde) as *const u16).read_volatile() }
unsafe fn poe16(r: &Registros, onde: u64, v: u16) { ((r.0 + onde) as *mut u16).write_volatile(v) }
unsafe fn poe8(r: &Registros, onde: u64, v: u8) { ((r.0 + onde) as *mut u8).write_volatile(v) }

/// Uma palavra da memoria da placa, que conversa um bit por vez
struct Eeprom<'a>(&'a Registros);
impl Eeprom<'_> {
    const RELOGIO: u16 = 1;
    const ESCOLHIDA: u16 = 2;

    unsafe fn poe(&self, v: u16) {
        poe16(self.0, EEPROM, v);
        // Ela e lenta: alguns microssegundos por passo
        for _ in 0..8 { le16(self.0, EEPROM); }
    }

    unsafe fn bit(&self, v: bool) -> bool {
        let v = Self::ESCOLHIDA | (v as u16) << 2;
        self.poe(v);
        self.poe(v | Self::RELOGIO);
        let veio = le16(self.0, EEPROM) & 8 != 0;
        self.poe(v);
        veio
    }

    unsafe fn comeca(&self) {
        self.poe(0);
        self.poe(Self::ESCOLHIDA);
        for b in [true, true, false] { self.bit(b); } // ler
    }

    /// Quantos bits tem um endereco: ela responde zero assim que recebe o ultimo
    unsafe fn largura(&self) -> Option<u32> {
        self.comeca();
        let n = (1..=8).find(|_| !self.bit(false));
        self.poe(0);
        n
    }

    unsafe fn le(&self, largura: u32, qual: u16) -> u16 {
        self.comeca();
        for i in (0..largura).rev() { self.bit(qual >> i & 1 != 0); }
        let v = (0..16).fold(0, |v, _| v << 1 | self.bit(false) as u16);
        self.poe(0);
        v
    }
}

pub unsafe fn liga(p: &Placa) -> Option<Box<dyn Motor>> {
    p.acorda();
    let r = Registros::novos(p.area(0)?, 0x1000);
    // Primeiro para o que estiver no meio, e depois reinicia tudo
    r.poe(REINICIO, 2);
    espera(2);
    r.poe(REINICIO, 0);
    espera(2);
    poe8(&r, SEM_AVISOS, 1);
    let e = Eeprom(&r);
    let largura = e.largura()?;
    let [a, b, c] = [0, 1, 2].map(|i| e.le(largura, i).to_le_bytes());
    let mac = [a[0], a[1], b[0], b[1], c[0], c[1]];
    if mac == [0; 6] || mac == [0xFF; 6] { return None; }

    let base = memoria_baixa(4096 + DE_RECEBER * RESERVADO)?;
    let x = Pro100 { r, base, prox: 0, mac };
    for i in 0..DE_RECEBER { x.solta(i, i == DE_RECEBER - 1); }
    fence(SeqCst);
    // Os enderecos sao contados do zero
    if !(x.ordem(ENVIO_BASE, 0) && x.ordem(RECEPCAO_BASE, 0)) { return None; }
    if !(x.bloco(E_JEITO, &JEITO) && x.bloco(E_ENDERECO, &mac)) { return None; }
    if !x.ordem(RECEPCAO_COMECA, x.lugar(0)) { return None; }
    // O cabo leva um instante para ser combinado
    espera(500);
    Some(Box::new(x))
}

impl Pro100 {
    unsafe fn ordem(&self, qual: u8, onde: u32) -> bool {
        // Ela apaga a ordem quando a aceita
        let livre = || ate(100, || le16(&self.r, ORDEM) & 0xFF == 0);
        if !livre() { return false; }
        self.r.poe(ONDE, onde);
        poe8(&self.r, ORDEM, qual);
        livre()
    }

    // Espera o bloco anterior sair, porque ha um so. No de pacote, os dados ja estao no lugar.
    unsafe fn livre(&self) -> bool { ate(200, || le16(&self.r, ESTADO) & 0xC0 == 0) }

    unsafe fn bloco(&self, o_que: u16, dados: &[u8]) -> bool {
        if !self.livre() { return false; }
        copy_nonoverlapping(dados.as_ptr(), (self.base + 8) as *mut u8, dados.len());
        self.manda_bloco(o_que) && ate(200, || (self.base as *const u16).read_volatile() & FEITO != 0)
    }

    unsafe fn manda_bloco(&self, o_que: u16) -> bool {
        ((self.base + 4) as *mut u32).write_volatile(NADA);
        (self.base as *mut u32).write_volatile(((o_que | ULTIMO) as u32) << 16);
        fence(SeqCst);
        self.ordem(ENVIO_COMECA, self.base)
    }

    fn lugar(&self, i: usize) -> u32 { self.base + 4096 + (i * RESERVADO) as u32 }

    /// Deixa a placa usar o lugar `i`. No ultimo ela para.
    unsafe fn solta(&self, i: usize, ultimo: bool) {
        let d = self.lugar(i) as *mut u32;
        d.add(1).write_volatile(self.lugar((i + 1) % DE_RECEBER));
        d.add(2).write_volatile(NADA);
        d.add(3).write_volatile(PACOTE_MAX << 16);
        fence(SeqCst);
        d.write_volatile(if ultimo { (ULTIMO as u32) << 16 } else { 0 });
    }
}

impl Motor for Pro100 {
    fn mac(&self) -> [u8; 6] { self.mac }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        unsafe {
            if !self.livre() { return false; }
            let tam = copia_para((self.base + 16) as *mut u8, pacote);
            // Os dados vem logo depois, neste mesmo bloco, e a placa so comeca com tudo dentro dela
            ((self.base + 8) as *mut u32).write_volatile(NADA);
            ((self.base + 12) as *mut u32).write_volatile(tam as u32 | 1 << 15 | 0xE0 << 16);
            self.manda_bloco(E_PACOTE)
        }
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        // Uma fila inteira de erros nao pode prender o kernel aqui.
        for _ in 0..DE_RECEBER {
            unsafe {
                let onde = self.lugar(self.prox);
                let estado = || (onde as *const u16).read_volatile();
                if estado() & FEITO == 0 {
                    // Encheu tudo, e ela parou: continua daqui
                    if le16(&self.r, ESTADO) >> 2 & 15 == 4 { return None; }
                    if estado() & FEITO == 0 { self.ordem(RECEPCAO_COMECA, onde); return None; }
                }
                fence(SeqCst);
                let bom = estado() & BOM != 0;
                let tam = (((onde + 12) as *const u16).read_volatile() as usize & 0x3FFF).min(PACOTE_MAX as usize).min(para.len());
                if bom { copy_nonoverlapping((onde + 16) as *const u8, para.as_mut_ptr(), tam); }
                // Este passa a ser o ultimo, e o anterior deixa de ser
                self.solta(self.prox, true);
                let antes = self.lugar((self.prox + DE_RECEBER - 1) % DE_RECEBER);
                ((antes + 2) as *mut u16).write_volatile(0);
                self.prox = (self.prox + 1) % DE_RECEBER;
                if bom { return Some(tam); }
            }
        }
        None
    }
}
