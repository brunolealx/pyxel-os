// Placas Intel de 1 Gb/s: a PRO/1000 (8254x), de 2000 em diante, que o VirtualBox e o VMware imitam; as que vem
// dentro dos computadores Intel de 2006 para ca (ate a I219); e as de varias filas (82576, I210, I350).
// Todas entendem as filas da primeira, menos as ultimas, que tem um formato proprio.
use alloc::boxed::Box;
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::{copia_para, memoria_baixa, Motor, RESERVADO};
use crate::kernel::interrupcoes::{agora, espera};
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
const SEM_MEMORIA: u32 = 1 << 2; // para de usar a memoria do computador
const USA_MEMORIA: u32 = 1 << 19;
const JEITO_R: u64 = 0x5008;
const CABO: u64 = 0x20;
const LIGA_FILA: u64 = 0x28;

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

struct Intel { r: Registros, filas_novas: bool, recebidos: *mut Recebido, enviados: *mut Enviado, pacotes: u64, prox_r: usize, prox_e: usize, mac: [u8; 6], devolvi: bool }

#[derive(Clone, Copy, PartialEq)]
enum Familia { Primeira, PciExpress, VariasFilas }

// So as de cabo de par trancado: as de fibra combinam a ligacao de outro jeito
fn familia(p: &Placa) -> Option<Familia> {
    if p.marca != 0x8086 { return None; }
    Some(match p.modelo {
        0x1000..=0x1004 | 0x1008..=0x101E | 0x1026..=0x1028 | 0x1075..=0x107C => Familia::Primeira,
        // Placas soltas e de servidor
        0x105E | 0x10A4 | 0x10BC | 0x10D5 | 0x107D | 0x10B9 | 0x108B | 0x108C | 0x109A | 0x10D3 | 0x10F6 | 0x150C | 0x1096 | 0x10BA
        // Dentro do computador, de 2006 a 2009
        | 0x1501 | 0x1049..=0x104D | 0x10C4 | 0x10C5 | 0x10BD | 0x10E5 | 0x10F5 | 0x10BF | 0x10CB | 0x294C | 0x10C0 | 0x10C2 | 0x10C3 | 0x10CC..=0x10CE | 0x10DE | 0x10DF | 0x1525
        // 82577 a I218, de 2010 a 2015
        | 0x10EA | 0x10EB | 0x10EF | 0x10F0 | 0x1502 | 0x1503 | 0x153A | 0x153B | 0x155A | 0x1559 | 0x15A0..=0x15A3 => Familia::PciExpress,
        m if e_i219(m) => Familia::PciExpress,
        0x10C9 | 0x10E8 | 0x1526 | 0x150A | 0x10A7 | 0x10D6 | 0x150E | 0x1516 | 0x1521 | 0x1533 | 0x157B | 0x1539 => Familia::VariasFilas,
        _ => return None,
    })
}

fn e_i219(m: u16) -> bool {
    matches!(m, 0x156F | 0x1570 | 0x15B7..=0x15B9 | 0x15BB..=0x15BE | 0x15D6..=0x15D8 | 0x15DF..=0x15E3 | 0x0D4C..=0x0D4F | 0x0D53 | 0x0D55 | 0x0DC5..=0x0DC8
        | 0x15F4 | 0x15F5 | 0x15F9..=0x15FC | 0x1A1C..=0x1A1F | 0x550A..=0x5511 | 0x57A0 | 0x57A1)
}

pub fn serve(p: &Placa) -> bool { familia(p).is_some() }

pub unsafe fn liga(p: &Placa) -> Option<Box<dyn Motor>> {
    p.acorda();
    let r = Registros::novos(p.area(0)?, 0x6000);
    let familia = familia(p)?;
    let endereco = [r.le(ENDERECO), r.le(ENDERECO + 4)];
    r.poe(SEM_AVISOS, u32::MAX);
    // Para o que o firmware deixou andando
    r.poe(RECEPCAO, 0);
    r.poe(ENVIO, 1 << 3);
    espera(10);
    if familia != Familia::Primeira {
        r.poe(CONTROLE, r.le(CONTROLE) | SEM_MEMORIA);
        ate(100, || r.le(ESTADO) & USA_MEMORIA == 0);
    }
    // A I219 trava se for reiniciada com pacotes na fila, e avisa quando e o caso: ai so troca as filas
    if !(e_i219(p.modelo) && p.le(0xE4) & 1 << 8 != 0) {
        r.poe(CONTROLE, r.le(CONTROLE) | REINICIA);
        espera(20);
        if !ate(1000, || r.le(CONTROLE) & REINICIA == 0) { return None; }
        if familia != Familia::Primeira { espera(20); }
    }
    r.poe(CONTROLE, r.le(CONTROLE) & !SEM_MEMORIA);
    r.poe(SEM_AVISOS, u32::MAX);
    if r.le(ENDERECO) == 0 || r.le(ENDERECO) == u32::MAX { r.poe(ENDERECO, endereco[0]); r.poe(ENDERECO + 4, endereco[1]); }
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
    match familia {
        Familia::Primeira => r.poe(INTERVALO, 0x0060_200A),
        Familia::PciExpress => {
            r.poe(INTERVALO, 0x0060_2008);
            r.poe(JEITO_R, r.le(JEITO_R) & !(1 << 15)); // recebe na fila do jeito antigo
            r.poe(FILA_E + LIGA_FILA, r.le(FILA_E + LIGA_FILA) | 1 << 22);
        }
        Familia::VariasFilas => {
            r.poe(FILA_R + 0x0C, 1 << 25 | RESERVADO as u32 >> 10); // o formato novo, com lugares de 2 KB
            for f in [FILA_R, FILA_E] { r.poe(f + LIGA_FILA, r.le(f + LIGA_FILA) | 1 << 25); }
            if !ate(100, || r.le(FILA_R + LIGA_FILA) & 1 << 25 != 0) { return None; }
        }
    }
    // Envia completando pacotes curtos, com os tempos de colisao do manual
    r.poe(ENVIO, 1 << 1 | 1 << 3 | 0x0F << 4 | 0x40 << 12);
    // Recebe o que for para esta placa ou para todos, sem a soma final do pacote
    r.poe(RECEPCAO, 1 << 1 | 1 << 15 | 1 << 26);
    r.poe(FILA_R + 0x18, DE_RECEBER as u32 - 1);
    // O cabo leva um instante para ser combinado. Sem cabo, segue mesmo assim.
    let ligado = |ms| {
        let fim = agora() + ms;
        while agora() < fim { if r.le(ESTADO) & TEM_CABO != 0 { return true; } espera(10); }
        false
    };
    if !ligado(1500) {
        // O sistema anterior pode ter desligado essa parte: manda combinar de novo
        if familia == Familia::VariasFilas { r.poe(CABO, 1 << 26 | 1 << 21 | 0x1200); }
        ligado(4000);
    }
    Some(Box::new(Intel { r, filas_novas: familia == Familia::VariasFilas, recebidos, enviados, pacotes, prox_r: 0, prox_e: 0, mac, devolvi: false }))
}

impl Motor for Intel {
    fn tem_cabo(&self) -> bool { unsafe { self.r.le(ESTADO) & TEM_CABO != 0 } }
    fn mac(&self) -> [u8; 6] { self.mac }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        unsafe {
            let e = self.enviados.add(self.prox_e);
            // Na primeira volta o lugar nunca foi usado
            if !ate(100, || { let v = e.read_volatile(); v.ordem == 0 || v.estado & FEITO != 0 }) { return false; }
            let onde = self.pacotes + ((DE_RECEBER + self.prox_e) * RESERVADO) as u64;
            let tam = copia_para(onde as *mut u8, pacote);
            // Pacote inteiro, com a soma final, e avisa quando sair
            if self.filas_novas {
                (e as *mut [u64; 2]).write_volatile([onde, (tam as u64) << 46 | 1 << 29 | 3 << 20 | (1 | 2 | 8) << 24 | tam as u64]);
            } else {
                e.write_volatile(Enviado { endereco: onde, tam: tam as u16, soma: 0, ordem: 1 | 2 | 8, estado: 0, inicio: 0, extra: 0 });
            }
            fence(SeqCst);
            self.prox_e = (self.prox_e + 1) % DE_ENVIAR;
            self.r.poe(FILA_E + 0x18, self.prox_e as u32);
        }
        true
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        // Uma fila inteira de erros nao pode prender o kernel aqui.
        for _ in 0..DE_RECEBER {
            let i = self.prox_r;
            unsafe {
                let d = self.recebidos.add(i);
                // No formato novo, o estado vem antes do tamanho
                let (estado, com_erro, tam) = if self.filas_novas {
                    let v = (d as *const u64).add(1).read_volatile();
                    (v as u8, v >> 31 & 1 != 0, (v >> 32) as u16)
                } else {
                    let v = d.read_volatile();
                    (v.estado, v.erros != 0, v.tam)
                };
                if estado & FEITO == 0 {
                    // As escritas podem ficar paradas no caminho ate alguem ler algo da placa. No KVM ficam mesmo: sem isto,
                    // ela nunca sabe dos lugares devolvidos, e para de receber.
                    if core::mem::take(&mut self.devolvi) { self.r.le(ESTADO); }
                    return None;
                }
                fence(SeqCst);
                let bom = estado & INTEIRO != 0 && !com_erro;
                let tam = (tam as usize).min(RESERVADO).min(para.len());
                let onde = self.pacotes + (i * RESERVADO) as u64;
                if bom { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), tam); }
                d.write_volatile(Recebido { endereco: onde, tam: 0, soma: 0, estado: 0, erros: 0, extra: 0 });
                fence(SeqCst);
                self.r.poe(FILA_R + 0x18, i as u32);
                self.devolvi = true;
                self.prox_r = (i + 1) % DE_RECEBER;
                if bom { return Some(tam); }
            }
        }
        None
    }
}
