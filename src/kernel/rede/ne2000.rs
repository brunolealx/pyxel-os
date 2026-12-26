// NE2000 em PCI, a placa mais copiada dos anos 90. Ela tem a propria memoria, e tudo passa por uma porta.
use alloc::boxed::Box;

use super::{Motor, MENOR};
use crate::kernel::ate;
use crate::kernel::interrupcoes::agora;
use crate::kernel::pci::Placa;
use crate::kernel::portas::{manda, manda_varios16, pega, pega_varios16};

// Registradores da pagina 0
const ORDEM: u16 = 0;
const INICIO: u16 = 1;
const FIM: u16 = 2;
const LI_ATE: u16 = 3;
const ENVIA: u16 = 4;
const ENVIA_TAM: u16 = 5;
const AVISOS: u16 = 7;
const ENDERECO: u16 = 8;
const QUANTOS: u16 = 10;
const JEITO_R: u16 = 12;
const JEITO_E: u16 = 13;
const JEITO: u16 = 14;
const QUAIS_AVISOS: u16 = 15;
const DADOS: u16 = 0x10;
const REINICIO: u16 = 0x1F;
// Da pagina 1
const CHEGOU_ATE: u16 = 7;

const PARADA: u8 = 0x21;
const ANDANDO: u8 = 0x22;
const COPIOU: u8 = 0x40;
const ENCHEU: u8 = 0x10;

// A memoria da placa, em paginas de 256 bytes: um pacote para enviar, e a volta dos recebidos
const DE_ENVIAR: u8 = 0x40;
const PRIMEIRA: u8 = 0x46;
const ULTIMA: u8 = 0x80;
// Quantos pares de bytes vao de uma vez
const PARES: usize = 256;

// `proxima`: a pagina do proximo pacote. `chegou`: ate onde a placa disse que ja encheu.
struct Ne { p: u16, mac: [u8; 6], proxima: u8, chegou: u8 }

pub fn serve(p: &Placa) -> bool {
    matches!((p.marca, p.modelo), (0x10EC, 0x8029) | (0x1050, 0x0940 | 0x5A5A) | (0x8E2E, 0x3000) | (0x4A14, 0x5000) | (0x1106, 0x0926) | (0x10BD, 0x0E34))
}

pub unsafe fn liga(placa: &Placa) -> Option<Box<dyn Motor>> {
    placa.acorda();
    let mut n = Ne { p: placa.portas(0)?, mac: [0; 6], proxima: 0, chegou: 0 };
    n.comeca()?;
    if n.mac == [0; 6] || n.mac == [0xFF; 6] { return None; }
    Some(Box::new(n))
}

impl Ne {
    unsafe fn comeca(&mut self) -> Option<()> {
        let p = self.p;
        let v = pega(p + REINICIO);
        manda(p + REINICIO, v);
        // Tambem reinicia no meio de recebe, onde nao se pode ceder.
        let fim = agora() + 2;
        while agora() < fim { core::hint::spin_loop(); }
        if !ate(100, || pega(p + AVISOS) & 0x80 != 0) { return None; }
        // De 16 em 16 bits, sem receber nem enviar, para ler o endereco
        for (r, v) in [(ORDEM, PARADA), (JEITO, 0x49), (QUANTOS, 0), (QUANTOS + 1, 0), (QUAIS_AVISOS, 0), (AVISOS, 0xFF), (JEITO_R, 0x20), (JEITO_E, 2)] { manda(p + r, v); }
        let mut rom = [0; 12];
        self.busca(0, &mut rom);
        for i in 0..6 { self.mac[i] = rom[i * 2]; }
        for (r, v) in [(ORDEM, PARADA), (ENVIA, DE_ENVIAR), (INICIO, PRIMEIRA), (FIM, ULTIMA), (LI_ATE, PRIMEIRA)] { manda(p + r, v); }
        manda(p + ORDEM, 0x61);
        for i in 0..6 { manda(p + 1 + i, self.mac[i as usize]); }
        for i in 8..16 { manda(p + i, 0); }
        manda(p + CHEGOU_ATE, PRIMEIRA + 1);
        (self.proxima, self.chegou) = (PRIMEIRA + 1, PRIMEIRA + 1);
        for (r, v) in [(ORDEM, PARADA), (AVISOS, 0xFF), (ORDEM, ANDANDO), (JEITO_E, 0), (JEITO_R, 4)] { manda(p + r, v); }
        Some(())
    }

    unsafe fn prepara(&self, onde: u16, tam: usize, ordem: u8) {
        let p = self.p;
        for (r, v) in [(ORDEM, ANDANDO), (AVISOS, COPIOU), (QUANTOS, tam as u8), (QUANTOS + 1, (tam >> 8) as u8),
                       (ENDERECO, onde as u8), (ENDERECO + 1, (onde >> 8) as u8), (ORDEM, ordem)] { manda(p + r, v); }
    }

    // Na volta dos recebidos, a placa mesma pula do fim para o comeco
    unsafe fn busca(&self, onde: u16, para: &mut [u8]) {
        // Cada porta custa caro em uma maquina virtual: aqui so vao as que fazem falta
        let (p, tam) = (self.p, para.len().next_multiple_of(2));
        for (r, v) in [(ORDEM, ANDANDO), (QUANTOS, tam as u8), (QUANTOS + 1, (tam >> 8) as u8), (ENDERECO, onde as u8), (ENDERECO + 1, (onde >> 8) as u8), (ORDEM, 0x0A)] { manda(p + r, v); }
        let mut pares = [0u16; PARES];
        for parte in para.chunks_mut(PARES * 2) {
            let v = &mut pares[..parte.len().div_ceil(2)];
            pega_varios16(self.p + DADOS, v);
            for (par, v) in parte.chunks_mut(2).zip(v) { par.copy_from_slice(&v.to_le_bytes()[..par.len()]); }
        }
    }
}

impl Motor for Ne {
    fn mac(&self) -> [u8; 6] { self.mac }
    // A memoria dela guarda uns 14 KB
    fn cabem(&self) -> usize { 8192 }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        let tam = pacote.len().max(MENOR);
        unsafe {
            if !ate(100, || pega(self.p + ORDEM) & 4 == 0) { return false; }
            self.prepara((DE_ENVIAR as u16) << 8, tam.next_multiple_of(2), 0x12);
            let byte = |i: usize| pacote.get(i).copied().unwrap_or(0);
            let mut pares = [0u16; PARES];
            for i in (0..tam).step_by(PARES * 2) {
                let v = &mut pares[..(tam - i).div_ceil(2).min(PARES)];
                for (n, v) in v.iter_mut().enumerate() { *v = u16::from_le_bytes([byte(i + n * 2), byte(i + n * 2 + 1)]); }
                manda_varios16(self.p + DADOS, v);
            }
            if !ate(100, || pega(self.p + AVISOS) & COPIOU != 0) { return false; }
            for (r, v) in [(ENVIA, DE_ENVIAR), (ENVIA_TAM, tam as u8), (ENVIA_TAM + 1, (tam >> 8) as u8), (ORDEM, 0x26)] { manda(self.p + r, v); }
        }
        true
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        unsafe {
            let p = self.p;
            if pega(p + AVISOS) & ENCHEU != 0 { self.comeca()?; return None; }
            let aqui = self.proxima;
            // So pergunta quando acabam os que ja se sabia
            if aqui == self.chegou {
                manda(p + ORDEM, 0x62);
                self.chegou = pega(p + CHEGOU_ATE);
                manda(p + ORDEM, ANDANDO);
                if aqui == self.chegou { return None; }
            }
            // Antes de cada pacote: estado, pagina do proximo e tamanho, que conta estes 4 bytes
            // O comeco vem junto, e um pacote pequeno cabe todo nele
            let mut c = [0; 4 + MENOR];
            self.busca((aqui as u16) << 8, &mut c);
            let tam = u16::from_le_bytes([c[2], c[3]]) as usize;
            if !(PRIMEIRA..ULTIMA).contains(&c[1]) || !(4..=1526).contains(&tam) { self.comeca()?; return None; }
            let util = (tam - 4).min(para.len());
            let ja = util.min(MENOR);
            para[..ja].copy_from_slice(&c[4..4 + ja]);
            if util > ja { self.busca(((aqui as u16) << 8) + 4 + ja as u16, &mut para[ja..util]); }
            manda(p + LI_ATE, if c[1] == PRIMEIRA { ULTIMA - 1 } else { c[1] - 1 });
            self.proxima = c[1];
            Some(util)
        }
    }
}
