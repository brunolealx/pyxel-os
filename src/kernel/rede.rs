// A rede: escolhe o driver certo para a placa do computador. Cada driver fica em `rede/`.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

use super::interrupcoes::{agora, espera};
use super::pci::{self, Placa};
use super::{memoria, tomadas, virtio};

mod amd;
mod intel;
mod ne2000;
mod pro100;
mod realtek;
mod realtek_giga;
mod usb;

/// O que todo driver de rede sabe fazer. Os pacotes ja vem com o cabecalho Ethernet.
pub trait Motor {
    fn mac(&self) -> [u8; 6];
    fn manda(&mut self, pacote: &[u8]) -> bool;
    fn recebe(&mut self, para: &mut [u8]) -> Option<usize>;
    /// Se ha um cabo ligado nela. As que nao sabem dizer respondem que sim.
    fn tem_cabo(&self) -> bool { true }
    /// Quantos bytes o outro lado pode mandar de uma vez, sem esperar resposta
    fn cabem(&self) -> usize { 32768 }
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

// As placas que ja foram ligadas (None: nao respondeu), na ordem em que o computador as mostra, e qual esta em uso
static mut PLACAS: (Vec<Option<Box<dyn Motor>>>, usize) = (Vec::new(), 0);
// O adaptador USB pode chegar e sair a qualquer hora, entao fica fora da lista. `NO_USB` diz que e ele o que esta em uso.
static mut DO_USB: Option<Box<dyn Motor>> = None;
const NO_USB: usize = usize::MAX;
fn placa() -> Option<&'static mut Box<dyn Motor>> {
    let (todas, qual) = unsafe { &mut *addr_of_mut!(PLACAS) };
    if *qual == NO_USB { return unsafe { &mut *addr_of_mut!(DO_USB) }.as_mut(); }
    todas.get_mut(*qual)?.as_mut()
}

/// O driver do Pyxel para essa placa, se houver
pub fn driver(p: &Placa) -> Option<&'static str> { DRIVERS.iter().find(|d| (d.serve)(p)).map(|d| d.nome) }
/// Usa em uma 8139 o driver das de 1 Gb/s, que o QEMU nao imita
pub fn testa_realtek() { realtek_giga::COM_8139.store(true, core::sync::atomic::Ordering::Relaxed); }
pub fn existe() -> bool { super::usb::rede().is_some() || pci::placas().any(|p| driver(&p).is_some()) }

// Enquanto DHCP, DNS ou TCP antigo esperam, so eles tiram pacotes da placa.
// Um download pode chamar o DHCP, por isso o contador.
static USOS: AtomicUsize = AtomicUsize::new(0);
pub struct Uso;
impl Drop for Uso { fn drop(&mut self) { USOS.fetch_sub(1, Relaxed); } }
pub fn uso_antigo() -> Uso { USOS.fetch_add(1, Relaxed); Uso }
pub fn em_uso() -> bool { USOS.load(Relaxed) != 0 }

// A partida de um driver pode ceder a vez com PLACAS emprestada.
static LIGANDO: AtomicBool = AtomicBool::new(false);
pub fn ligando() -> bool { LIGANDO.load(Relaxed) }

/// Fica com uma placa que tenha cabo, ligando as outras so se precisar, e devolve o endereco dela. Sem nenhum cabo,
/// fica com a primeira que funcionar.
pub fn acorda() -> Option<[u8; 6]> {
    LIGANDO.store(true, Relaxed);
    if !placa().is_some_and(|p| p.tem_cabo()) {
        let (todas, qual) = unsafe { &mut *addr_of_mut!(PLACAS) };
        let com_driver = pci::placas().filter_map(|p| DRIVERS.iter().find(|d| (d.serve)(&p)).map(|d| (p, d)));
        let mut com_cabo = todas.iter().position(|p| p.as_ref().is_some_and(|p| p.tem_cabo()));
        for (p, d) in com_driver.skip(todas.len()) {
            if com_cabo.is_some() || todas.try_reserve(1).is_err() { break; }
            let nova = unsafe { (d.liga)(&p) };
            if nova.as_ref().is_some_and(|p| p.tem_cabo()) { com_cabo = Some(todas.len()); }
            todas.push(nova);
        }
        if com_cabo.is_none() {
            let do_usb = unsafe { &mut *addr_of_mut!(DO_USB) };
            *do_usb = usb::liga();
            if do_usb.is_some() { com_cabo = Some(NO_USB); }
        }
        *qual = com_cabo.or_else(|| todas.iter().position(Option::is_some)).unwrap_or(0);
    }
    LIGANDO.store(false, Relaxed);
    placa().map(|p| p.mac())
}

pub fn manda(pacote: &[u8]) -> bool { pacote.len() <= PACOTE && placa().is_some_and(|p| p.manda(pacote)) }
pub fn cabem() -> usize { placa().map_or(8192, |p| p.cabem()) }

// Sem ceder. Nem aqui nem em manda o driver pode trocar de tarefa.
pub fn tira(para: &mut [u8]) -> Option<usize> { placa()?.recebe(para) }

/// O proximo pacote, se houver. Quem chama so espera quando nao ha nenhum, e em uma rede cheia sempre ha: de vez em
/// quando a vez passa aqui mesmo, para o relogio e os programas nao pararem.
pub fn recebe(para: &mut [u8]) -> Option<usize> {
    static DESDE: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let Some(n) = tira(para) else { DESDE.store(agora(), Relaxed); return None };
        let delas = tomadas::recebeu(&para[..n]);
        if agora() > DESDE.load(Relaxed) + 50 {
            espera(1);
            DESDE.store(agora(), Relaxed);
        } else { tomadas::cuida(); }
        if !delas { return Some(n); }
    }
    None
}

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
