// AMD PCnet, dos anos 90. O VirtualBox e o VMware antigos imitam esta.
use alloc::boxed::Box;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::{copia_para, memoria_baixa, Motor, RESERVADO};
use crate::kernel::ate;
use crate::kernel::interrupcoes::espera;
use crate::kernel::pci::Placa;
use crate::kernel::portas::{manda32, pega16, pega32};

const VALOR: u16 = 0x10;
const QUAL: u16 = 0x14;
const REINICIO: u16 = 0x18;
const VALOR_DO_BARRAMENTO: u16 = 0x1C;

const COMECA: u32 = 1;
const ANDA: u32 = 2;
const PARA: u32 = 4;
const ENVIA: u32 = 8;
const COMECOU: u32 = 0x100;

const DELA: u32 = 1 << 31;
const ERRO: u32 = 1 << 30;
const INTEIRO: u32 = 3 << 24; // comeca e termina no mesmo lugar

const DE_RECEBER: usize = 16;
const DE_ENVIAR: usize = 8;

type Descritor = [u32; 4]; // endereco, estado e tamanho, tamanho recebido, livre

struct Amd { p: u16, recebidos: *mut Descritor, enviados: *mut Descritor, pacotes: u32, prox_r: usize, prox_e: usize, mac: [u8; 6] }

pub fn serve(p: &Placa) -> bool { p.marca == 0x1022 && matches!(p.modelo, 0x2000 | 0x2001) }

unsafe fn poe(p: u16, qual: u32, v: u32) { manda32(p + QUAL, qual); manda32(p + VALOR, v); }
unsafe fn le(p: u16, qual: u32) -> u32 { manda32(p + QUAL, qual); pega32(p + VALOR) }

// O tamanho vai negativo, em 12 bits, e os 4 bits acima sempre ligados
fn negativo(tam: usize) -> u32 { (tam as u32).wrapping_neg() & 0xFFF | 0xF000 }

pub unsafe fn liga(placa: &Placa) -> Option<Box<dyn Motor>> {
    placa.acorda();
    let p = placa.portas(0)?;
    // Reinicia nos dois jeitos de falar com ela, e passa para o de 32 bits
    pega32(p + REINICIO);
    pega16(p + 0x14);
    espera(2);
    manda32(p + VALOR, 0);
    if le(p, 0) & 0xFF != PARA { return None; }
    let (a, b) = (pega32(p).to_le_bytes(), pega32(p + 4).to_le_bytes());
    let mac = [a[0], a[1], a[2], a[3], b[0], b[1]];
    manda32(p + QUAL, 20);
    manda32(p + VALOR_DO_BARRAMENTO, 2); // descritores de 32 bits

    let base = memoria_baixa(4096 + (DE_RECEBER + DE_ENVIAR) * RESERVADO)?;
    let (recebidos, enviados, pacotes) = ((base + 1024) as *mut Descritor, (base + 2048) as *mut Descritor, base + 4096);
    for i in 0..DE_RECEBER { recebidos.add(i).write_volatile([pacotes + (i * RESERVADO) as u32, DELA | negativo(RESERVADO), 0, 0]); }
    // Quantos lugares ha em cada fila (16 = 2^4, 8 = 2^3), o endereco da placa e onde estao as filas
    (base as *mut [u32; 7]).write_volatile([4 << 20 | 3 << 28, u32::from_le_bytes(a), u16::from_le_bytes([b[0], b[1]]) as u32, 0, 0, base + 1024, base + 2048]);
    fence(SeqCst);
    poe(p, 3, 0x5F00); // sem interrupcoes
    poe(p, 4, 0x0915); // completa pacotes curtos
    poe(p, 1, base & 0xFFFF);
    poe(p, 2, base >> 16);
    poe(p, 0, COMECA);
    if !ate(1000, || le(p, 0) & COMECOU != 0) { return None; }
    poe(p, 0, ANDA | COMECOU);
    Some(Box::new(Amd { p, recebidos, enviados, pacotes, prox_r: 0, prox_e: 0, mac }))
}

impl Motor for Amd {
    fn mac(&self) -> [u8; 6] { self.mac }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        unsafe {
            let e = self.enviados.add(self.prox_e);
            if !ate(100, || e.read_volatile()[1] & DELA == 0) { return false; }
            let onde = self.pacotes + ((DE_RECEBER + self.prox_e) * RESERVADO) as u32;
            let tam = copia_para(onde as *mut u8, pacote);
            (e as *mut u32).write_volatile(onde);
            (e as *mut u32).add(2).write_volatile(0);
            fence(SeqCst);
            (e as *mut u32).add(1).write_volatile(DELA | INTEIRO | negativo(tam));
            fence(SeqCst);
            poe(self.p, 0, ENVIA);
        }
        self.prox_e = (self.prox_e + 1) % DE_ENVIAR;
        true
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        // Uma fila inteira de erros nao pode prender o kernel aqui.
        for _ in 0..DE_RECEBER {
            unsafe {
                let d = self.recebidos.add(self.prox_r);
                let v = d.read_volatile();
                if v[1] & DELA != 0 { return None; }
                fence(SeqCst);
                let onde = self.pacotes + (self.prox_r * RESERVADO) as u32;
                let bom = v[1] & (ERRO | INTEIRO) == INTEIRO;
                // O tamanho conta os 4 bytes da soma final
                let tam = ((v[2] & 0xFFF) as usize).saturating_sub(4).min(RESERVADO).min(para.len());
                if bom { core::ptr::copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), tam); }
                (d as *mut u32).add(2).write_volatile(0);
                fence(SeqCst);
                (d as *mut u32).add(1).write_volatile(DELA | negativo(RESERVADO));
                self.prox_r = (self.prox_r + 1) % DE_RECEBER;
                if bom { return Some(tam); }
            }
        }
        None
    }
}
