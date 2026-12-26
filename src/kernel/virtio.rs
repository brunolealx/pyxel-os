// Placas virtio 1.0, as do QEMU: o que e igual em todas, e a de rede. O disco esta em `bloco`.
// Sem interrupcoes: o kernel pergunta se chegou algo.
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::memoria::{self, QUADRO};
use super::pci::{self, Placa};
use super::{interrupcoes, paginas};

const RESERVADO: usize = 2048; // por pacote
const PACOTE: usize = 1514;
const CABECALHO: usize = 12; // da virtio, antes de cada pacote
const FILA_MAX: u16 = 64;
const RECEBE: u16 = 0;
const MANDA: u16 = 1;

// Estados que o kernel conta para a placa
const VI: u8 = 1;
const SEI_USAR: u8 = 2;
const PRONTO: u8 = 4;
const COMBINADO: u8 = 8;

// Posicoes na area de configuracao comum
const QUAIS_ELA_TEM: usize = 0;
const ELA_TEM: usize = 4;
const QUAIS_QUERO: usize = 8;
const QUERO: usize = 12;
const ESTADO: usize = 20;
const FILA: usize = 22;
const FILA_TAM: usize = 24;
const FILA_LIGA: usize = 28;
const FILA_AVISO: usize = 30;
const FILA_PARTES: usize = 32;

#[repr(C)]
pub struct Descritor { pub endereco: u64, pub tam: u32, pub marcas: u16, pub prox: u16 }
pub const ELA_ESCREVE: u16 = 2;

// As tres partes da fila ficam no mesmo quadro: descritores, postos (por nos) e usados (por ela)
const POSTOS: u64 = 1024;
const USADOS: u64 = 2048;

pub struct Fila { base: u64, pacotes: u64, pub n: u16, pub posto: u16, pub visto: u16, numero: u16, aviso: *mut u16 }

pub struct Rede { recebe: Fila, manda: Fila, mac: [u8; 6] }
static mut REDE: Option<Rede> = None;

/// Cada tipo de placa tem dois codigos, o de antes e o da versao 1.0
pub fn acha(modelos: [u16; 2]) -> Option<Placa> { pci::placas().find(|p| p.marca == 0x1AF4 && modelos.contains(&p.modelo)) }

const DE_REDE: [u16; 2] = [0x1000, 0x1041];
pub fn existe() -> bool { acha(DE_REDE).is_some() }

impl Fila {
    /// Avisa que o descritor `i` esta pronto para a placa usar
    pub fn poe(&mut self, i: u16) {
        let p = (self.base + POSTOS) as *mut u16;
        unsafe {
            p.add(2 + (self.posto % self.n) as usize).write_volatile(i);
            self.posto = self.posto.wrapping_add(1);
            fence(SeqCst);
            p.add(1).write_volatile(self.posto);
            fence(SeqCst);
        }
    }

    pub fn avisa(&self) { unsafe { self.aviso.write_volatile(self.numero); } }

    /// Proximo descritor que a placa terminou de usar, e quantos bytes ela escreveu
    pub fn tira(&mut self) -> Option<(u16, usize)> {
        let u = (self.base + USADOS) as *const u16;
        unsafe {
            if u.add(1).read_volatile() == self.visto { return None; }
            fence(SeqCst);
            let e = (u.add(2) as *const [u32; 2]).add((self.visto % self.n) as usize).read_volatile();
            self.visto = self.visto.wrapping_add(1);
            Some((e[0] as u16 % self.n, e[1] as usize))
        }
    }

    fn pacote(&self, i: u16) -> *mut u8 { (self.pacotes + i as u64 * RESERVADO as u64) as *mut u8 }
    pub fn descritor(&self, i: u16) -> *mut Descritor { (self.base as *mut Descritor).wrapping_add(i as usize) }
}

struct Comum(u64);
impl Comum {
    unsafe fn poe<T>(&self, onde: usize, v: T) { ((self.0 + onde as u64) as *mut T).write_volatile(v); }
    unsafe fn le<T>(&self, onde: usize) -> T { ((self.0 + onde as u64) as *const T).read_volatile() }

}

/// Uma placa ligada, ainda sem as filas
pub struct Ligada { comum: Comum, avisos: u64, passo: u32, estado: u8, pub propria: u64 }

impl Ligada {
    /// `reservado` = bytes de memoria para cada descritor
    pub unsafe fn fila(&self, numero: u16, reservado: usize) -> Option<Fila> {
        let c = &self.comum;
        c.poe(FILA, numero);
        let n = c.le::<u16>(FILA_TAM).min(FILA_MAX);
        if n == 0 { return None; }
        let quadros = 1 + (n as usize * reservado).div_ceil(QUADRO as usize);
        let base = memoria::pega(quadros)?;
        (base as *mut u8).write_bytes(0, quadros * QUADRO as usize);
        // Marca 1 na parte postos: a placa nao precisa interromper
        ((base + POSTOS) as *mut u16).write_volatile(1);
        c.poe(FILA_TAM, n);
        for (i, parte) in [base, base + POSTOS, base + USADOS].into_iter().enumerate() {
            c.poe(FILA_PARTES + i * 8, parte as u32);
            c.poe(FILA_PARTES + i * 8 + 4, (parte >> 32) as u32);
        }
        let aviso = (self.avisos + c.le::<u16>(FILA_AVISO) as u64 * self.passo as u64) as *mut u16;
        c.poe(FILA_LIGA, 1u16);
        Some(Fila { base, pacotes: base + QUADRO, n, posto: 0, visto: 0, numero, aviso })
    }

    /// Daqui em diante a placa pode usar as filas
    pub unsafe fn pronto(&self) { self.comum.poe(ESTADO, self.estado | PRONTO); }
}

/// Combina com a placa o que usar: a versao 1.0 e, dos primeiros 32 recursos, os de `quero`
pub unsafe fn liga(p: &Placa, quero: u32) -> Option<Ligada> {
    p.acorda();
    // Cada parte da placa tem seu lugar: 1 = configuracao comum, 2 = avisos, 4 = propria desse tipo de placa
    let (mut comum, mut avisos, mut propria, mut passo) = (0, 0, 0, 0);
    for c in p.capacidades(9) {
        let lugar = || {
            let a = p.area((p.le(c + 4)) as u8)? + p.le(c + 8) as u64;
            paginas::garante(a, p.le(c + 12) as u64);
            Some(a)
        };
        match (p.le(c) >> 24) as u8 {
            1 if comum == 0 => comum = lugar()?,
            2 if avisos == 0 => { avisos = lugar()?; passo = p.le(c + 16); }
            4 if propria == 0 => propria = lugar()?,
            _ => {}
        }
    }
    if comum == 0 || avisos == 0 || propria == 0 { return None; }
    let comum = Comum(comum);

    comum.poe(ESTADO, 0u8);
    let fim = interrupcoes::agora() + 1000;
    while comum.le::<u8>(ESTADO) != 0 { if interrupcoes::agora() > fim { return None; } }
    let mut estado = VI | SEI_USAR;
    comum.poe(ESTADO, estado);
    for (parte, quero) in [(0u32, quero), (1, 1)] {
        comum.poe(QUAIS_ELA_TEM, parte);
        if comum.le::<u32>(ELA_TEM) & quero != quero { return None; }
        comum.poe(QUAIS_QUERO, parte);
        comum.poe(QUERO, quero);
    }
    estado |= COMBINADO;
    comum.poe(ESTADO, estado);
    if comum.le::<u8>(ESTADO) & COMBINADO == 0 { return None; }

    Some(Ligada { comum, avisos, passo, estado, propria })
}

unsafe fn liga_rede() -> Option<Rede> {
    const TEM_ENDERECO: u32 = 1 << 5;
    let l = liga(&acha(DE_REDE)?, TEM_ENDERECO)?;
    let mut recebe = l.fila(RECEBE, RESERVADO)?;
    let manda = l.fila(MANDA, RESERVADO)?;
    for i in 0..recebe.n {
        recebe.descritor(i).write(Descritor { endereco: recebe.pacote(i) as u64, tam: RESERVADO as u32, marcas: ELA_ESCREVE, prox: 0 });
        recebe.poe(i);
    }
    l.pronto();
    recebe.avisa();
    let mut mac = [0; 6];
    for (i, b) in mac.iter_mut().enumerate() { *b = ((l.propria + i as u64) as *const u8).read_volatile(); }
    Some(Rede { recebe, manda, mac })
}

fn rede() -> Option<&'static mut Rede> { unsafe { (*addr_of_mut!(REDE)).as_mut() } }

/// Liga a placa na primeira vez, e devolve o endereco dela
pub fn acorda() -> Option<[u8; 6]> {
    if rede().is_none() { unsafe { *addr_of_mut!(REDE) = liga_rede(); } }
    rede().map(|r| r.mac)
}

pub fn manda(pacote: &[u8]) -> bool {
    let Some(r) = rede() else { return false };
    if pacote.len() > PACOTE { return false; }
    let f = &mut r.manda;
    // Um pacote por vez, sempre no mesmo lugar: antes de mexer nele, a placa tem que ter acabado
    let fim = interrupcoes::agora() + 100;
    while f.visto != f.posto {
        if f.tira().is_none() && interrupcoes::agora() > fim { return false; }
    }
    unsafe {
        copy_nonoverlapping(pacote.as_ptr(), f.pacote(0).add(CABECALHO), pacote.len());
        f.descritor(0).write(Descritor { endereco: f.pacote(0) as u64, tam: (CABECALHO + pacote.len()) as u32, marcas: 0, prox: 0 });
    }
    f.poe(0);
    f.avisa();
    true
}

pub fn recebe(para: &mut [u8]) -> Option<usize> {
    let f = &mut rede()?.recebe;
    let (i, tam) = f.tira()?;
    let tam = tam.min(RESERVADO).saturating_sub(CABECALHO).min(para.len());
    unsafe { copy_nonoverlapping(f.pacote(i).add(CABECALHO), para.as_mut_ptr(), tam); }
    f.poe(i);
    f.avisa();
    Some(tam)
}
