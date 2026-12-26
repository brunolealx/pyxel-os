// Realtek 8139, a placa de rede barata dos anos 2000.
use alloc::boxed::Box;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::{copia_para, memoria_baixa, Motor, RESERVADO};
use crate::kernel::ate;
use crate::kernel::pci::Placa;
use crate::kernel::portas::{manda, manda16, manda32, pega, pega16, pega32};

const ESTADO_E: u16 = 0x10; // quatro, um por lugar de envio
const ONDE_E: u16 = 0x20;
const ONDE_R: u16 = 0x30;
const ORDEM: u16 = 0x37;
const LI_ATE: u16 = 0x38;
const AVISOS: u16 = 0x3C;
const JEITO_E: u16 = 0x40;
const JEITO_R: u16 = 0x44;
const ENERGIA: u16 = 0x52;
const SEM_CABO: u16 = 0x58;
const VAZIO: u8 = 1;
const ENCHEU: u16 = 1 << 4 | 1 << 6; // a fila, ou a memoria de dentro da placa
const LIGADO: u8 = 0x0C;
const REINICIA: u8 = 0x10;
const ESTA_COMIGO: u32 = 1 << 13;

const VOLTA: usize = 8192;
// O ultimo pacote pode passar do fim da volta
const DE_RECEBER: usize = VOLTA + 16 + RESERVADO;

struct Realtek { p: u16, recebidos: u32, enviados: u32, li: usize, prox: u16, mac: [u8; 6] }

pub fn serve(p: &Placa) -> bool { matches!((p.marca, p.modelo), (0x10EC, 0x8138 | 0x8139) | (0x1186, 0x1300) | (0x1113, 0x1211) | (0x1259, 0xA117)) }

pub unsafe fn liga(placa: &Placa) -> Option<Box<dyn Motor>> {
    placa.acorda();
    let p = placa.portas(0)?;
    manda(p + ENERGIA, 0);
    manda(p + ORDEM, REINICIA);
    if !ate(1000, || pega(p + ORDEM) & REINICIA == 0) { return None; }
    let mac = core::array::from_fn(|i| pega(p + i as u16));
    let recebidos = memoria_baixa(DE_RECEBER.next_multiple_of(4096) + 4 * RESERVADO)?;
    let mut r = Realtek { p, recebidos, enviados: recebidos + DE_RECEBER.next_multiple_of(4096) as u32, li: 0, prox: 0, mac };
    r.comeca();
    Some(Box::new(r))
}

impl Realtek {
    unsafe fn comeca(&mut self) {
        let p = self.p;
        manda(p + ORDEM, 0);
        manda32(p + ONDE_R, self.recebidos);
        manda16(p + AVISOS, 0);
        manda(p + ORDEM, LIGADO);
        // Para mim, para grupos ou para todos; volta de 8 KB, sem partir pacotes
        manda32(p + JEITO_R, 2 | 4 | 8 | 1 << 7 | 7 << 8 | 7 << 13);
        manda32(p + JEITO_E, 6 << 8 | 3 << 24);
        self.li = 0;
        self.leu();
    }

    /// Diz ate onde foi lido. Se a fila encheu, a placa so volta a receber depois disto, com o aviso confirmado.
    unsafe fn leu(&self) {
        manda16(self.p + LI_ATE, (self.li as u16).wrapping_sub(16));
        manda16(self.p + AVISOS, pega16(self.p + AVISOS));
    }
}

impl Motor for Realtek {
    fn tem_cabo(&self) -> bool { unsafe { pega(self.p + SEM_CABO) & 4 == 0 } }
    fn mac(&self) -> [u8; 6] { self.mac }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        let (estado, onde) = (self.p + ESTADO_E + self.prox * 4, self.enviados + self.prox as u32 * RESERVADO as u32);
        unsafe {
            if !ate(100, || pega32(estado) & ESTA_COMIGO != 0) { return false; }
            let tam = copia_para(onde as *mut u8, pacote);
            fence(SeqCst);
            manda32(self.p + ONDE_E + self.prox * 4, onde);
            manda32(estado, tam as u32);
        }
        self.prox = (self.prox + 1) % 4;
        true
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        unsafe {
            if pega(self.p + ORDEM) & VAZIO != 0 {
                if pega16(self.p + AVISOS) & ENCHEU != 0 { self.leu(); }
                return None;
            }
            fence(SeqCst);
            let onde = (self.recebidos as usize + self.li) as *const u8;
            let (estado, tam) = ((onde as *const u16).read_volatile(), (onde as *const u16).add(1).read_volatile() as usize);
            // O tamanho conta os 4 bytes da soma final
            if estado & 1 == 0 || !(8..=1522).contains(&tam) { self.comeca(); return None; }
            let util = (tam - 4).min(para.len());
            core::ptr::copy_nonoverlapping(onde.add(4), para.as_mut_ptr(), util);
            self.li = (self.li + tam + 4).next_multiple_of(4) % VOLTA;
            self.leu();
            Some(util)
        }
    }
}
