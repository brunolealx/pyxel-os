// Discos NVMe, os dos computadores novos.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::copy_nonoverlapping;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::{Leitor, SETOR};
use crate::kernel::memoria::{self, QUADRO};
use crate::kernel::pci::{self, Placa};
use crate::kernel::{ate, Registros};

const PODE: u64 = 0;
const SEM_AVISOS: u64 = 0x0C;
const JEITO: u64 = 0x14;
const ESTADO: u64 = 0x1C;
const FILAS_TAM: u64 = 0x24;
const FILA_PEDE: u64 = 0x28;
const FILA_RESPONDE: u64 = 0x30;
const CAMPAINHAS: u64 = 0x1000;

const NOVA_RESPONDE: u32 = 5;
const NOVA_PEDE: u32 = 1;
const QUEM_E: u32 = 6;
const LE: u32 = 2;

const N: u32 = 16; // lugares em cada fila
const DADOS: usize = 16; // quadros

struct Fila { pede: u64, responde: u64, fim: u32, li: u32, volta: u32, campainha: u64, passo: u64 }
struct Nvme { r: Registros, geral: Fila, leitura: Fila, dados: u64, lista: u64, setores: u64, max: usize }

pub fn acha(todos: &mut Vec<Box<dyn Leitor>>) {
    for p in pci::placas().filter(|p| p.classe == 1 && p.tipo == 8) {
        if let Some(d) = unsafe { liga(&p) } { todos.push(Box::new(d)); }
    }
}

unsafe fn liga(placa: &Placa) -> Option<Nvme> {
    placa.acorda();
    let r = Registros::novos(placa.area(0)?, 0x2000);
    let (pode, pode_2) = (r.le(PODE), r.le(PODE + 4));
    // So aceito quem trabalha com paginas de 4 KB
    if pode_2 >> 16 & 15 != 0 { return None; }
    let prazo = ((pode >> 24) as u64 * 500).clamp(500, 10_000);
    let passo = 4u64 << (pode_2 & 15);
    if passo > 256 || (pode & 0xFFFF) + 1 < N { return None; }
    r.poe(JEITO, 0);
    if !ate(prazo, || r.le(ESTADO) & 1 == 0) { return None; }

    // Quatro filas, a lista de paginas e os dados
    let base = memoria::pega(5 + DADOS)?;
    (base as *mut u8).write_bytes(0, 5 * QUADRO as usize);
    let fila = |n: u64| Fila { pede: base + n * 2 * QUADRO, responde: base + (n * 2 + 1) * QUADRO, fim: 0, li: 0, volta: 1, campainha: CAMPAINHAS + n * 2 * passo, passo };
    let mut d = Nvme { r, geral: fila(0), leitura: fila(1), dados: base + 5 * QUADRO, lista: base + 4 * QUADRO, setores: 0, max: DADOS * QUADRO as usize / SETOR };
    for i in 0..DADOS as u64 - 1 { (d.lista as *mut u64).add(i as usize).write_volatile(d.dados + (i + 1) * QUADRO); }
    r.poe(SEM_AVISOS, u32::MAX);
    r.poe(FILAS_TAM, (N - 1) << 16 | (N - 1));
    for (onde, v) in [(FILA_PEDE, d.geral.pede), (FILA_RESPONDE, d.geral.responde)] {
        r.poe(onde, v as u32);
        r.poe(onde + 4, (v >> 32) as u32);
    }
    // Pedidos de 64 bytes, respostas de 16
    r.poe(JEITO, 1 | 6 << 16 | 4 << 20);
    // Se ele nao obedecer, a memoria fica com ele: melhor perder uns quadros
    if !ate(prazo, || r.le(ESTADO) & 3 != 0) || r.le(ESTADO) & 2 != 0 { return None; }

    let mut v = [0u8; QUADRO as usize];
    d.pergunta(QUEM_E, 0, 1, 0, &mut v)?;
    if v[77] != 0 { d.max = d.max.min(8usize.checked_shl(v[77] as u32).unwrap_or(usize::MAX)); }
    d.pergunta(QUEM_E, 1, 0, 0, &mut v)?;
    let formato = 128 + (v[26] & 15) as usize * 4;
    // Setores de outro tamanho ainda nao
    if v[formato + 2] as u32 != SETOR.ilog2() { return None; }
    let setores = u64::from_le_bytes(v[..8].try_into().ok()?);
    let (pede, responde) = (d.leitura.pede, d.leitura.responde);
    d.geral.manda(&r, NOVA_RESPONDE, 0, [responde, 0], [1 | (N - 1) << 16, 1, 0])?;
    d.geral.manda(&r, NOVA_PEDE, 0, [pede, 0], [1 | (N - 1) << 16, 1 | 1 << 16, 0])?;
    d.setores = setores;
    Some(d)
}

impl Fila {
    /// Um pedido por vez, e espera a resposta
    unsafe fn manda(&mut self, r: &Registros, ordem: u32, disco: u32, onde: [u64; 2], resto: [u32; 3]) -> Option<()> {
        let mut p = [0u32; 16];
        (p[0], p[1]) = (ordem | self.fim << 16, disco);
        (p[6], p[7], p[8], p[9]) = (onde[0] as u32, (onde[0] >> 32) as u32, onde[1] as u32, (onde[1] >> 32) as u32);
        p[10..13].copy_from_slice(&resto);
        (self.pede as *mut [u32; 16]).add(self.fim as usize).write_volatile(p);
        fence(SeqCst);
        self.fim = (self.fim + 1) % N;
        r.poe(self.campainha, self.fim);
        let resposta = (self.responde as *const [u32; 4]).add(self.li as usize);
        if !ate(10_000, || resposta.read_volatile()[3] >> 16 & 1 == self.volta) { return None; }
        let estado = resposta.read_volatile()[3] >> 17;
        fence(SeqCst);
        self.li = (self.li + 1) % N;
        if self.li == 0 { self.volta ^= 1; }
        r.poe(self.campainha + self.passo, self.li);
        (estado == 0).then_some(())
    }
}

impl Nvme {
    unsafe fn pergunta(&mut self, ordem: u32, disco: u32, qual: u32, extra: u32, v: &mut [u8]) -> Option<()> {
        self.geral.manda(&self.r, ordem, disco, [self.dados, 0], [qual, extra, 0])?;
        copy_nonoverlapping(self.dados as *const u8, v.as_mut_ptr(), v.len().min(QUADRO as usize));
        Some(())
    }
}

impl Leitor for Nvme {
    fn tipo(&self) -> &'static str { "NVMe" }
    fn setores(&self) -> u64 { self.setores }

    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> {
        for (i, parte) in para.chunks_mut(self.max * SETOR).enumerate() {
            let s = setor + (i * self.max) as u64;
            // Ate duas paginas, a segunda vai direto; acima disso, vai uma lista delas
            let segunda = match parte.len() as u64 { t if t <= QUADRO => 0, t if t <= 2 * QUADRO => self.dados + QUADRO, _ => self.lista };
            unsafe {
                self.leitura.manda(&self.r, LE, 1, [self.dados, segunda], [s as u32, (s >> 32) as u32, (parte.len() / SETOR) as u32 - 1])?;
                copy_nonoverlapping(self.dados as *const u8, parte.as_mut_ptr(), parte.len());
            }
        }
        Some(())
    }
}
