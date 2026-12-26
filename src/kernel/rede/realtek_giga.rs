// Realtek 8168, 8169 e 810x: a placa de rede dentro de quase toda placa-mae de 2004 para ca. A 8139C+ usa as mesmas filas.
use alloc::boxed::Box;
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{fence, AtomicBool, Ordering::{Relaxed, SeqCst}};

use super::{copia_para, memoria_baixa, Motor, RESERVADO};
use crate::kernel::ate;
use crate::kernel::interrupcoes::{agora, espera};
use crate::kernel::pci::Placa;
use crate::kernel::portas::{manda, manda16, manda32, pega, pega16, pega32};

const ENDERECO: u16 = 0x00;
const FILA_E: u16 = 0x20;
const ORDEM: u16 = 0x37;
const ENVIA: u16 = 0x38;
const AVISOS: u16 = 0x3C;
const JEITO_E: u16 = 0x40;
const JEITO_R: u16 = 0x44;
const TRANCA: u16 = 0x50;
const CABO: u16 = 0x60;
const ESTADO_DO_CABO: u16 = 0x6C;
const ENERGIA: u16 = 0x6F;
const ENVIA_8139: u16 = 0xD9;
const MAIOR: u16 = 0xDA;
const JEITO: u16 = 0xE0;
const FILA_R: u16 = 0xE4;
const CEDO: u16 = 0xEC;
const PORTAO: u16 = 0xF0;

const REINICIA: u8 = 0x10;
const LIGADO: u8 = 0x0C;

const DELA: u32 = 1 << 31;
const ULTIMO: u32 = 1 << 30;
const INTEIRO: u32 = 3 << 28;

const DE_RECEBER: usize = 32;
const DE_ENVIAR: usize = 8;

type Descritor = [u32; 4]; // estado e tamanho, extra, e o endereco em dois

struct Giga { p: u16, e_8139: bool, enviados: *mut Descritor, recebidos: *mut Descritor, pacotes: u32, prox_r: usize, prox_e: usize, mac: [u8; 6] }

/// Para os testes: o QEMU so tem a 8139, que normalmente fica com o driver dela
pub static COM_8139: AtomicBool = AtomicBool::new(false);

fn e_8139(p: &Placa) -> bool { (p.marca, p.modelo) == (0x10EC, 0x8139) && p.le(8) as u8 >= 0x20 }

pub fn serve(p: &Placa) -> bool {
    matches!((p.marca, p.modelo), (0x10EC, 0x8136 | 0x8161 | 0x8167 | 0x8168 | 0x8169) | (0x1186, 0x4300 | 0x4302) | (0x1259, 0xC107) | (0x16EC, 0x0116)) || (COM_8139.load(Relaxed) && e_8139(p))
}

pub unsafe fn liga(placa: &Placa) -> Option<Box<dyn Motor>> {
    placa.acorda();
    let p = placa.portas(0)?;
    let e_8139 = e_8139(placa);
    // Cada geracao tem um numero, e umas poucas diferencas
    let geracao = pega32(p + JEITO_E) >> 20 & 0x7CF;
    let de_2011 = !e_8139 && matches!(geracao, 0x4C0..=0x5FF);
    let de_2008 = !e_8139 && matches!(geracao, 0x280..=0x2CF | 0x400..=0x4BF);

    let endereco = [pega32(p + ENDERECO), pega32(p + ENDERECO + 4)];
    let (a, b) = (endereco[0].to_le_bytes(), endereco[1].to_le_bytes());
    let mac = [a[0], a[1], a[2], a[3], b[0], b[1]];
    if mac == [0; 6] || mac == [0xFF; 6] { return None; }
    if !e_8139 { manda16(p + AVISOS, 0); }
    // Para de receber antes de reiniciar
    manda32(p + JEITO_R, pega32(p + JEITO_R) & !0x3F);
    if de_2008 || de_2011 { manda(p + ENERGIA, pega(p + ENERGIA) | 0xC0); }
    manda(p + ORDEM, REINICIA);
    if !ate(1000, || pega(p + ORDEM) & REINICIA == 0) { return None; }

    let base = memoria_baixa(4096 + (DE_RECEBER + DE_ENVIAR) * RESERVADO)?;
    let mut g = Giga { p, e_8139, enviados: base as *mut Descritor, recebidos: (base + 1024) as *mut Descritor, pacotes: base + 4096, prox_r: 0, prox_e: 0, mac };
    for i in 0..DE_RECEBER { g.solta(i); }
    fence(SeqCst);

    manda(p + TRANCA, 0xC0);
    // O reinicio pode ter apagado o endereco
    manda32(p + ENDERECO + 4, endereco[1] & 0xFFFF);
    manda32(p + ENDERECO, endereco[0]);
    if e_8139 {
        manda16(p + JEITO, 3); // com as filas novas
        manda16(p + AVISOS, 0);
    } else {
        // So o jeito de contar da placa: sem mexer nos pacotes
        manda16(p + JEITO, pega16(p + JEITO) & 0x2000 | if geracao < 0x200 { 8 } else { 0 });
        manda(p + CEDO, 0x3F);
        manda16(p + MAIOR, RESERVADO as u16);
    }
    for (fila, onde) in [(FILA_E, base), (FILA_R, base + 1024)] {
        manda32(p + fila + 4, 0);
        manda32(p + fila, onde);
    }
    manda(p + TRANCA, 0);
    if de_2011 { manda32(p + PORTAO, pega32(p + PORTAO) & !(1 << 19)); }
    manda(p + ORDEM, LIGADO);
    let recepcao = match geracao {
        _ if e_8139 => 7 << 13,
        _ if de_2011 => 1 << 15 | 1 << 14 | 1 << 11,
        0x2C8..=0x2CF | 0x3C0..=0x3CF | 0x480..=0x48F => 1 << 15 | 1 << 14,
        _ if de_2008 => 1 << 15,
        _ => 7 << 13,
    };
    // Para mim, ou para todos
    manda32(p + JEITO_R, recepcao | 7 << 8 | 2 | 8);
    manda32(p + JEITO_E, 3 << 24 | 7 << 8 | if de_2011 || matches!(geracao, 0x2C8..=0x2CF | 0x480..=0x48F) && !e_8139 { 1 << 7 } else { 0 });
    if !e_8139 { g.espera_cabo(!de_2011 && !matches!(geracao, 0x28A | 0x28B)); }
    Some(Box::new(g))
}

impl Giga {
    // Se o cabo nao aparecer logo, o sistema anterior pode ter desligado essa parte: manda combinar de novo
    unsafe fn espera_cabo(&self, da_para_mandar: bool) {
        let ligado = |ms| {
            let fim = agora() + ms;
            while agora() < fim { if pega(self.p + ESTADO_DO_CABO) & 2 != 0 { return true; } espera(10); }
            false
        };
        if ligado(1500) { return; }
        if da_para_mandar { manda32(self.p + CABO, 1 << 31 | 0x1200); }
        ligado(4000);
    }

    unsafe fn solta(&mut self, i: usize) {
        let d = self.recebidos.add(i) as *mut u32;
        d.add(1).write_volatile(0);
        d.add(2).write_volatile(self.pacotes + (i * RESERVADO) as u32);
        d.add(3).write_volatile(0);
        fence(SeqCst);
        // O tamanho e em multiplos de 8
        d.write_volatile(DELA | if i == DE_RECEBER - 1 { ULTIMO } else { 0 } | (RESERVADO - 8) as u32);
    }
}

impl Motor for Giga {
    fn tem_cabo(&self) -> bool { self.e_8139 || unsafe { pega(self.p + ESTADO_DO_CABO) & 2 != 0 } }
    fn mac(&self) -> [u8; 6] { self.mac }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        unsafe {
            let d = self.enviados.add(self.prox_e) as *mut u32;
            if !ate(100, || d.read_volatile() & DELA == 0) { return false; }
            let onde = self.pacotes + ((DE_RECEBER + self.prox_e) * RESERVADO) as u32;
            let tam = copia_para(onde as *mut u8, pacote);
            d.add(1).write_volatile(0);
            d.add(2).write_volatile(onde);
            d.add(3).write_volatile(0);
            fence(SeqCst);
            d.write_volatile(DELA | INTEIRO | if self.prox_e == DE_ENVIAR - 1 { ULTIMO } else { 0 } | tam as u32);
            fence(SeqCst);
            manda(self.p + if self.e_8139 { ENVIA_8139 } else { ENVIA }, 0x40);
        }
        self.prox_e = (self.prox_e + 1) % DE_ENVIAR;
        true
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        // Uma fila inteira de erros nao pode prender o kernel aqui.
        for _ in 0..DE_RECEBER {
            unsafe {
                let i = self.prox_r;
                let v = (self.recebidos.add(i) as *const u32).read_volatile();
                if v & DELA != 0 { return None; }
                fence(SeqCst);
                let bom = v & INTEIRO == INTEIRO && v & if self.e_8139 { 1 << 20 } else { 1 << 21 } == 0;
                // O tamanho conta os 4 bytes da soma final
                let tam = ((v & 0x1FFF) as usize).saturating_sub(4).min(RESERVADO).min(para.len());
                if bom { copy_nonoverlapping((self.pacotes + (i * RESERVADO) as u32) as *const u8, para.as_mut_ptr(), tam); }
                self.solta(i);
                self.prox_r = (i + 1) % DE_RECEBER;
                if bom { return Some(tam); }
            }
        }
        None
    }
}
