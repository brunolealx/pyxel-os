// As placas do computador, pelo barramento PCI. Funciona com ou sem a UEFI.
use super::portas::{manda32, pega32};

#[derive(Clone, Copy)]
pub struct Placa { bdf: u32, pub marca: u16, pub modelo: u16, pub classe: u8, pub tipo: u8 }

const MEMORIA: u32 = 1 << 1;
const DMA: u32 = 1 << 2;
const SEM_INTERRUPCAO: u32 = 1 << 10;
const TEM_LISTA: u32 = 1 << 20;

fn le_em(bdf: u32, r: u8) -> u32 {
    unsafe {
        manda32(0xCF8, 1 << 31 | bdf << 8 | (r & 0xFC) as u32);
        pega32(0xCFC)
    }
}

pub fn placas() -> impl Iterator<Item = Placa> {
    // Sem a placa, ou sem PCI, tudo volta ligado. So a funcao 0 diz se existem outras.
    (0..1u32 << 16).step_by(8).flat_map(|b| {
        let funcoes = if le_em(b, 0) as u16 == 0xFFFF { 0 } else if le_em(b, 0x0C) & 0x80_0000 == 0 { 1 } else { 8 };
        b..b + funcoes
    }).filter_map(|bdf| {
        let id = le_em(bdf, 0);
        if id as u16 == 0xFFFF { return None; }
        let c = le_em(bdf, 8);
        Some(Placa { bdf, marca: id as u16, modelo: (id >> 16) as u16, classe: (c >> 24) as u8, tipo: (c >> 16) as u8 })
    })
}

impl Placa {
    pub fn le(&self, r: u8) -> u32 { le_em(self.bdf, r) }

    /// Deixa a placa usar a memoria, sem interrupcoes
    pub fn acorda(&self) {
        let v = self.le(4) & 0xFFFF | MEMORIA | DMA | SEM_INTERRUPCAO;
        unsafe {
            manda32(0xCF8, 1 << 31 | self.bdf << 8 | 4);
            manda32(0xCFC, v);
        }
    }

    /// Endereco da area de memoria `n`; None se for de portas ou se ninguem deu um endereco a ela
    pub fn area(&self, n: u8) -> Option<u64> {
        if n > 5 { return None; }
        let v = self.le(0x10 + n * 4);
        if v & 1 != 0 { return None; }
        let alto = if v & 6 == 4 && n < 5 { self.le(0x14 + n * 4) as u64 } else { 0 };
        let a = alto << 32 | (v & !15) as u64;
        (a != 0).then_some(a)
    }

    /// Onde comecam, na configuracao, as capacidades com o codigo `id`
    pub fn capacidades(&self, id: u8) -> impl Iterator<Item = u8> + '_ {
        let mut r = if self.le(4) & TEM_LISTA != 0 { self.le(0x34) as u8 & 0xFC } else { 0 };
        // Com limite, para uma lista em circulo nao prender o kernel
        (0..48).map_while(move |_| {
            if r == 0 { return None; }
            let (aqui, v) = (r, self.le(r));
            r = (v >> 8) as u8 & 0xFC;
            Some((aqui, v as u8))
        }).filter(move |c| c.1 == id).map(|c| c.0)
    }

    /// Controlador USB 3, o unico tipo que `xhci` sabe usar
    pub fn e_xhci(&self) -> bool { self.le(8) >> 8 == 0x0C_0330 }

    /// SSD NVMe, com o jeito de conversar que todos eles usam
    pub fn e_nvme(&self) -> bool { self.le(8) >> 8 == 0x01_0802 }

    pub fn nome(&self) -> &'static str {
        match (self.classe, self.tipo) {
            (1, 1) => "disco IDE",
            (1, 6) => "disco SATA",
            (1, 8) => "disco NVMe",
            (1, _) => "disco",
            (2, _) => "rede",
            (3, _) => "video",
            (4, _) => "som",
            (6, 0) => "processador",
            (6, _) => "ponte",
            (0x0C, 3) => if self.e_xhci() { "USB" } else { "USB antigo, que ainda nao sei usar" },
            _ => "outra",
        }
    }
}
