// Placas Intel PRO/1000: a familia 8254x, de 2000 em diante, e a 82574L. O VirtualBox e o VMware imitam a primeira.
use alloc::boxed::Box;
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::{copia_para, memoria_baixa, Motor, RESERVADO};
use crate::kernel::interrupcoes::espera;
use crate::kernel::pci::Placa;
use crate::kernel::{ate, Registros};

const CONTROLE: u64 = 0;
const ESTADO: u64 = 8;
const SEM_AVISOS: u64 = 0xD8;
const RECEPCAO: u64 = 0x100;
const ENVIO: u64 = 0x400;
const INTERVALO: u64 = 0x410;
const FILA_R: u64 = 0x2800;
const FILA_E: u64 = 0x3800;
const GRUPOS: u64 = 0x5200;
const ENDERECO: u64 = 0x5400;
const REINICIA: u32 = 1 << 26;
const LIGA_CABO: u32 = 1 << 6;
const TEM_CABO: u32 = 2;

const DE_RECEBER: usize = 32;
const DE_ENVIAR: usize = 8;
const FEITO: u8 = 1;
const INTEIRO: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Recebido { endereco: u64, tam: u16, soma: u16, estado: u8, erros: u8, extra: u16 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Enviado { endereco: u64, tam: u16, soma: u8, ordem: u8, estado: u8, inicio: u8, extra: u16 }

struct Intel { r: Registros, recebidos: *mut Recebido, enviados: *mut Enviado, pacotes: u64, prox_r: usize, prox_e: usize, mac: [u8; 6] }

pub fn serve(p: &Placa) -> bool {
    p.marca == 0x8086 && matches!(p.modelo, 0x1000..=0x1004 | 0x1008..=0x101E | 0x1026..=0x1028 | 0x1075..=0x107C | 0x10D3)
}

pub unsafe fn liga(p: &Placa) -> Option<Box<dyn Motor>> {
    p.acorda();
    let r = Registros::novos(p.area(0)?, 0x6000);
    r.poe(SEM_AVISOS, u32::MAX);
    r.poe(CONTROLE, r.le(CONTROLE) | REINICIA);
    espera(10);
    if !ate(1000, || r.le(CONTROLE) & REINICIA == 0) { return None; }
    r.poe(SEM_AVISOS, u32::MAX);
    r.poe(CONTROLE, r.le(CONTROLE) | LIGA_CABO);

    // Ao reiniciar, a placa carrega o endereco da memoria dela
    let (a, b) = (r.le(ENDERECO).to_le_bytes(), r.le(ENDERECO + 4).to_le_bytes());
    let mac = [a[0], a[1], a[2], a[3], b[0], b[1]];
    if mac == [0; 6] || mac == [0xFF; 6] { return None; }
    for i in 0..128 { r.poe(GRUPOS + i * 4, 0); }

    // Um quadro para as filas, e os pacotes depois dele
    let filas = memoria_baixa(4096 + (DE_RECEBER + DE_ENVIAR) * RESERVADO)? as u64;
    let (recebidos, enviados, pacotes) = (filas as *mut Recebido, (filas + 2048) as *mut Enviado, filas + 4096);
    for i in 0..DE_RECEBER {
        recebidos.add(i).write_volatile(Recebido { endereco: pacotes + (i * RESERVADO) as u64, tam: 0, soma: 0, estado: 0, erros: 0, extra: 0 });
    }
    fence(SeqCst);
    for (fila, onde, tam) in [(FILA_R, filas, DE_RECEBER * 16), (FILA_E, filas + 2048, DE_ENVIAR * 16)] {
        for (i, v) in [onde as u32, 0, tam as u32, 0, 0, 0, 0].into_iter().enumerate() { if i != 3 && i != 5 { r.poe(fila + i as u64 * 4, v); } }
    }
    r.poe(INTERVALO, 0x0060_200A);
    // Envia completando pacotes curtos, com os tempos de colisao do manual
    r.poe(ENVIO, 1 << 1 | 1 << 3 | 0x0F << 4 | 0x40 << 12);
    // Recebe o que for para esta placa ou para todos, sem a soma final do pacote
    r.poe(RECEPCAO, 1 << 1 | 1 << 15 | 1 << 26);
    r.poe(FILA_R + 0x18, DE_RECEBER as u32 - 1);
    // O cabo leva um instante para ser combinado. Sem cabo, segue mesmo assim.
    let fim = crate::kernel::interrupcoes::agora() + 3000;
    while r.le(ESTADO) & TEM_CABO == 0 && crate::kernel::interrupcoes::agora() < fim { espera(10); }
    Some(Box::new(Intel { r, recebidos, enviados, pacotes, prox_r: 0, prox_e: 0, mac }))
}

impl Motor for Intel {
    fn mac(&self) -> [u8; 6] { self.mac }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        unsafe {
            let e = self.enviados.add(self.prox_e);
            // Na primeira volta o lugar nunca foi usado
            if !ate(100, || { let v = e.read_volatile(); v.ordem == 0 || v.estado & FEITO != 0 }) { return false; }
            let onde = self.pacotes + ((DE_RECEBER + self.prox_e) * RESERVADO) as u64;
            let tam = copia_para(onde as *mut u8, pacote);
            // Pacote inteiro, com a soma final, e avisa quando sair
            e.write_volatile(Enviado { endereco: onde, tam: tam as u16, soma: 0, ordem: 1 | 2 | 8, estado: 0, inicio: 0, extra: 0 });
            fence(SeqCst);
            self.prox_e = (self.prox_e + 1) % DE_ENVIAR;
            self.r.poe(FILA_E + 0x18, self.prox_e as u32);
        }
        true
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        loop {
            let i = self.prox_r;
            unsafe {
                let d = self.recebidos.add(i);
                let v = d.read_volatile();
                if v.estado & FEITO == 0 { return None; }
                fence(SeqCst);
                let bom = v.estado & INTEIRO != 0 && v.erros == 0;
                let tam = (v.tam as usize).min(RESERVADO).min(para.len());
                let onde = self.pacotes + (i * RESERVADO) as u64;
                if bom { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), tam); }
                d.write_volatile(Recebido { endereco: onde, tam: 0, soma: 0, estado: 0, erros: 0, extra: 0 });
                fence(SeqCst);
                self.r.poe(FILA_R + 0x18, i as u32);
                self.prox_r = (i + 1) % DE_RECEBER;
                if bom { return Some(tam); }
            }
        }
    }
}
