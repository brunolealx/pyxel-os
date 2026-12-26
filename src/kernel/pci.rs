// As placas do computador, pelo barramento PCI. Funciona com ou sem a UEFI.
use super::portas::{manda32, pega32};

#[derive(Clone, Copy)]
pub struct Placa { bdf: u32, pub marca: u16, pub modelo: u16, pub classe: u8, pub tipo: u8 }

const PORTAS: u32 = 1;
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

    pub fn poe(&self, r: u8, v: u32) {
        unsafe {
            manda32(0xCF8, 1 << 31 | self.bdf << 8 | (r & 0xFC) as u32);
            manda32(0xCFC, v);
        }
    }

    /// Entre as placas do mesmo tipo, qual delas: no USB, o modelo do controlador
    pub fn jeito(&self) -> u8 { (self.le(8) >> 8) as u8 }

    /// Deixa a placa responder e usar a memoria, sem interrupcoes
    pub fn acorda(&self) {
        self.poe(4, self.le(4) & 0xFFFF | PORTAS | MEMORIA | DMA | SEM_INTERRUPCAO);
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

    /// Primeira porta da area `n`, nas placas que falam por portas
    pub fn portas(&self, n: u8) -> Option<u16> {
        let v = self.le(0x10 + n * 4);
        (v & 1 != 0 && v & 0xFFFC != 0).then_some(v as u16 & 0xFFFC)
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

    /// Quem fez a placa, dos fabricantes mais comuns
    pub fn fabricante(&self) -> &'static str {
        match self.marca {
            0x8086 | 0x8087 => "Intel", 0x1022 | 0x1002 => "AMD", 0x10DE => "NVIDIA", 0x10EC => "Realtek", 0x14E4 => "Broadcom",
            0x168C => "Atheros", 0x1969 => "Attansic", 0x11AB => "Marvell", 0x1106 => "VIA", 0x1039 => "SiS", 0x10B9 => "ALi",
            0x1AF4 | 0x1B36 => "Red Hat, do QEMU", 0x1234 => "QEMU", 0x15AD => "VMware", 0x80EE => "VirtualBox", 0x1414 => "Microsoft",
            0x106B => "Apple", 0x144D => "Samsung", 0x15B7 => "SanDisk", 0x1C5C => "SK hynix", 0x1344 => "Micron", 0x1987 => "Phison", 0x2646 => "Kingston",
            0x10B7 => "3Com", 0x1011 => "Digital", 0x5333 => "S3", 0x102B => "Matrox", 0x121A => "3dfx", 0x1274 => "Ensoniq", 0x1102 => "Creative",
            0x1000 => "LSI", 0x9004 | 0x9005 => "Adaptec", 0x1814 => "Ralink", 0x14C3 => "MediaTek", 0x1B21 => "ASMedia", 0x1033 => "NEC", 0x104C => "Texas Instruments",
            _ => "",
        }
    }
    /// Controlador USB 3, o tipo que `xhci` sabe usar
    pub fn e_xhci(&self) -> bool { self.e_usb(0x30) }

    pub fn e_usb(&self, jeito: u8) -> bool { (self.classe, self.tipo, self.jeito()) == (0x0C, 3, jeito) }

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
            (0x0C, 3) => if self.e_xhci() || self.e_usb(super::ehci::JEITO) || self.e_usb(super::uhci::JEITO) { "USB" } else { "USB antigo, que ainda nao sei usar" },
            _ => "outra",
        }
    }
}
