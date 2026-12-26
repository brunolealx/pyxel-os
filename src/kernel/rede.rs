// A rede: escolhe o driver certo para a placa do computador. Cada driver fica em `rede/`.
use alloc::boxed::Box;
use core::ptr::addr_of_mut;

use super::pci::{self, Placa};
use super::{memoria, virtio};

mod amd;
mod intel;
mod ne2000;
mod pro100;
mod realtek;
mod realtek_giga;

/// O que todo driver de rede sabe fazer. Os pacotes ja vem com o cabecalho Ethernet.
pub trait Motor {
    fn mac(&self) -> [u8; 6];
    fn manda(&mut self, pacote: &[u8]) -> bool;
    fn recebe(&mut self, para: &mut [u8]) -> Option<usize>;
}

pub const PACOTE: usize = 1514;
// Menor que isto, um pacote nao pode sair no cabo
const MENOR: usize = 60;
// Lugar de um pacote na memoria
const RESERVADO: usize = 2048;

struct Driver { nome: &'static str, serve: fn(&Placa) -> bool, liga: unsafe fn(&Placa) -> Option<Box<dyn Motor>> }
const DRIVERS: [Driver; 7] = [
    Driver { nome: "virtio", serve: virtio::de_rede, liga: virtio::liga_rede },
    Driver { nome: "Intel de 1 Gb/s", serve: intel::serve, liga: intel::liga },
    Driver { nome: "Intel PRO/100", serve: pro100::serve, liga: pro100::liga },
    Driver { nome: "Realtek de 1 Gb/s", serve: realtek_giga::serve, liga: realtek_giga::liga },
    Driver { nome: "Realtek 8139", serve: realtek::serve, liga: realtek::liga },
    Driver { nome: "NE2000", serve: ne2000::serve, liga: ne2000::liga },
    Driver { nome: "AMD PCnet", serve: amd::serve, liga: amd::liga },
];

static mut PLACA: Option<Box<dyn Motor>> = None;
fn placa() -> Option<&'static mut Box<dyn Motor>> { unsafe { (*addr_of_mut!(PLACA)).as_mut() } }

/// O driver do Pyxel para essa placa, se houver
pub fn driver(p: &Placa) -> Option<&'static str> { DRIVERS.iter().find(|d| (d.serve)(p)).map(|d| d.nome) }
/// Usa em uma 8139 o driver das de 1 Gb/s, que o QEMU nao imita
pub fn testa_realtek() { realtek_giga::COM_8139.store(true, core::sync::atomic::Ordering::Relaxed); }
pub fn existe() -> bool { pci::placas().any(|p| driver(&p).is_some()) }

/// Liga a placa na primeira vez, e devolve o endereco dela
pub fn acorda() -> Option<[u8; 6]> {
    if placa().is_none() {
        let achada = pci::placas().find_map(|p| DRIVERS.iter().find(|d| (d.serve)(&p)).and_then(|d| unsafe { (d.liga)(&p) }));
        unsafe { *addr_of_mut!(PLACA) = achada; }
    }
    placa().map(|p| p.mac())
}

pub fn manda(pacote: &[u8]) -> bool { pacote.len() <= PACOTE && placa().is_some_and(|p| p.manda(pacote)) }
pub fn recebe(para: &mut [u8]) -> Option<usize> { placa()?.recebe(para) }

/// Memoria seguida e zerada que uma placa antiga, de 32 bits, alcanca
unsafe fn memoria_baixa(bytes: usize) -> Option<u32> {
    let quadros = bytes.div_ceil(memoria::QUADRO as usize);
    let a = memoria::pega(quadros)?;
    if a + quadros as u64 * memoria::QUADRO > 1 << 32 {
        memoria::devolve(a, quadros);
        return None;
    }
    (a as *mut u8).write_bytes(0, quadros * memoria::QUADRO as usize);
    Some(a as u32)
}

/// Copia um pacote para a memoria da placa, completando o tamanho minimo. Devolve o tamanho final.
unsafe fn copia_para(onde: *mut u8, pacote: &[u8]) -> usize {
    onde.copy_from_nonoverlapping(pacote.as_ptr(), pacote.len());
    if pacote.len() < MENOR { onde.add(pacote.len()).write_bytes(0, MENOR - pacote.len()); }
    pacote.len().max(MENOR)
}
