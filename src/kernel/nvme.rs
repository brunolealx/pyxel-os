// SSD NVMe, o dos computadores de hoje. Sem interrupcoes, um pedido por vez. So le: as unicas ordens
// que saem daqui sao perguntar o que ele e, abrir uma fila e ler.
use alloc::vec::Vec;
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::disco::setor_serve;
use super::interrupcoes::ate;
use super::memoria::{self, QUADRO};
use super::pci::{self, Placa};
use super::paginas;

// Registradores
const PODE: u64 = 0x00;
const SEM_AVISOS: u64 = 0x0C;
const JEITO: u64 = 0x14;
const ESTADO: u64 = 0x1C;
const FILAS_TAM: u64 = 0x24;
const FILA_PEDIDOS: u64 = 0x28;
const FILA_RESPOSTAS: u64 = 0x30;
const CAMPAINHAS: u64 = 0x1000;

const LIGA: u32 = 1;
// Pedidos de 64 bytes e respostas de 16
const TAMANHOS: u32 = 6 << 16 | 4 << 20;
const DESPEDE: u32 = 1 << 14;
const PRONTO: u32 = 1;
const COM_DEFEITO: u32 = 2;

// Ordens de gerencia
const ABRE_PEDIDOS: u32 = 1;
const ABRE_RESPOSTAS: u32 = 5;
const DESCREVE: u32 = 6;
const COMBINA: u32 = 9;
const QUANTAS_FILAS: u32 = 7;
// Ordem da fila de leitura
const LE: u32 = 2;

const FILA_MAX: u32 = QUADRO as u32 / 64; // pedidos em um quadro
const MAX: usize = 64 * 1024; // bytes por leitura
const PRAZO: u64 = 10_000;

struct Fila { pedidos: u64, respostas: u64, numero: u64, tam: u32, posto: u32, visto: u32, fase: u32 }

struct Controle {
    base: u64,
    passo: u64, // entre uma campainha e outra
    gerencia: Fila,
    leitura: Fila,
    dados: u64,
    lista: u64, // enderecos dos quadros de `dados`, a partir do segundo
    max: usize,
    /// Parou de responder: ainda pode escrever em `dados`, entao nao se usa mais
    morto: bool,
}

/// Um disco: um controlador pode ter varios
#[derive(Clone, Copy)]
pub struct Nvme { controle: usize, parte: u32, pub setor: usize, pub setores: u64 }

// So o terminal usa. None ate a primeira vez.
static mut ACHADOS: Option<(Vec<Controle>, Vec<Nvme>)> = None;

unsafe fn le32(a: u64) -> u32 { (a as *const u32).read_volatile() }
unsafe fn poe32(a: u64, v: u32) { (a as *mut u32).write_volatile(v) }
unsafe fn poe64(a: u64, v: u64) {
    poe32(a, v as u32);
    poe32(a + 4, (v >> 32) as u32);
}

fn quadros(n: usize) -> Option<u64> {
    let q = memoria::pega(n)?;
    unsafe { (q as *mut u8).write_bytes(0, n * QUADRO as usize); }
    Some(q)
}

impl Fila {
    fn nova(numero: u64, tam: u32) -> Option<Fila> {
        Some(Fila { pedidos: quadros(1)?, respostas: quadros(1)?, numero, tam, posto: 0, visto: 0, fase: 1 })
    }
}

impl Controle {
    /// Manda uma ordem e espera a resposta. `resto` sao as palavras 10 a 12 dela.
    fn ordem(&mut self, leitura: bool, codigo: u32, parte: u32, dados: [u64; 2], resto: [u32; 3]) -> Option<()> {
        if self.morto { return None; }
        let f = if leitura { &mut self.leitura } else { &mut self.gerencia };
        let campainha = self.base + CAMPAINHAS + f.numero * 2 * self.passo;
        let numero = f.posto;
        unsafe {
            let p = f.pedidos + f.posto as u64 * 64;
            (p as *mut u8).write_bytes(0, 64);
            poe32(p, codigo | numero << 16);
            poe32(p + 4, parte);
            poe64(p + 24, dados[0]);
            poe64(p + 32, dados[1]);
            for (i, v) in resto.into_iter().enumerate() { poe32(p + 40 + i as u64 * 4, v); }
            fence(SeqCst);
            f.posto = (f.posto + 1) % f.tam;
            poe32(campainha, f.posto);
        }
        let r = f.respostas + f.visto as u64 * 16;
        let Some(v) = ate(PRAZO, || unsafe { Some(le32(r + 12)).filter(|v| v >> 16 & 1 == f.fase) }) else {
            self.morto = true;
            return None;
        };
        fence(SeqCst);
        f.visto += 1;
        if f.visto == f.tam { (f.visto, f.fase) = (0, f.fase ^ 1); }
        unsafe { poe32(campainha + self.passo, f.visto); }
        if v & 0xFFFF != numero {
            self.morto = true;
            return None;
        }
        (v >> 17 == 0).then_some(())
    }

    fn descreve(&mut self, o_que: u32, parte: u32) -> Option<&[u8; QUADRO as usize]> {
        self.ordem(false, DESCREVE, parte, [self.dados, 0], [o_que, 0, 0])?;
        Some(unsafe { &*(self.dados as *const [u8; QUADRO as usize]) })
    }

    // Os discos de dentro dele que o kernel sabe ler
    fn partes(&mut self) -> Option<Vec<(u32, usize, u64)>> {
        const DISCO: u32 = 0;
        const CONTROLADOR: u32 = 1;
        const QUAIS: u32 = 2;
        let n32 = |v: &[u8], i: usize| u32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]);
        let v = self.descreve(CONTROLADOR, 0)?;
        let (maior, quantas) = (v[77], n32(v, 516));
        if (1..4).contains(&maior) { self.max = (QUADRO as usize) << maior; }
        // Os antigos nao tem a lista: ai sao todos, do 1 em diante
        let quais: Vec<u32> = match self.descreve(QUAIS, 0) {
            Some(v) => v.chunks_exact(4).map(|e| n32(e, 0)).take_while(|&e| e != 0).take(16).collect(),
            None => (1..=quantas.min(16)).collect(),
        };
        Some(quais.into_iter().filter_map(|parte| {
            let v = self.descreve(DISCO, parte)?;
            let setores = n32(v, 0) as u64 | (n32(v, 4) as u64) << 32;
            let formato = n32(v, 128 + (v[26] & 15) as usize * 4);
            let setor = 1usize.checked_shl(formato >> 16 & 0xFF)?;
            // Sem nada a mais junto de cada setor
            (setores != 0 && formato & 0xFFFF == 0 && setor_serve(setor)).then_some((parte, setor, setores))
        }).collect())
    }

    fn le(&mut self, parte: u32, tam: usize, setor: u64, para: &mut [u8]) -> Option<()> {
        let segundo = match para.len().div_ceil(QUADRO as usize) { 0 | 1 => 0, 2 => self.dados + QUADRO, _ => self.lista };
        let quantos = (para.len() / tam) as u32 - 1;
        // Uma leitura pode falhar e dar certo depois
        (0..3).find_map(|_| self.ordem(true, LE, parte, [self.dados, segundo], [setor as u32, (setor >> 32) as u32, quantos]))?;
        unsafe { copy_nonoverlapping(self.dados as *const u8, para.as_mut_ptr(), para.len()); }
        Some(())
    }
}

unsafe fn liga(p: &Placa) -> Option<Controle> {
    let base = p.area(0)?;
    p.acorda();
    paginas::garante(base, CAMPAINHAS);
    let (baixo, alto) = (le32(base + PODE), le32(base + PODE + 4));
    // Tem que aceitar paginas de 4 KB, e as ordens comuns
    if baixo == u32::MAX || alto >> 16 & 15 != 0 || alto >> 5 & 1 == 0 { return None; }
    let prazo = (baixo >> 24).max(1) as u64 * 500;
    let tam = ((baixo & 0xFFFF) + 1).min(FILA_MAX);
    let passo = 4 << (alto & 15);
    paginas::garante(base + CAMPAINHAS, 4 * passo);

    // Desligar no meio de uma ligacao nao vale: espera ela acabar
    if le32(base + JEITO) & LIGA != 0 {
        ate(prazo, || (le32(base + ESTADO) & (PRONTO | COM_DEFEITO) != 0).then_some(()));
        poe32(base + JEITO, le32(base + JEITO) & !(LIGA | 3 << 14));
    }
    ate(prazo, || (le32(base + ESTADO) & PRONTO == 0).then_some(()))?;
    let (gerencia, leitura) = (Fila::nova(0, tam)?, Fila::nova(1, tam)?);
    let (dados, lista) = (quadros(MAX / QUADRO as usize)?, quadros(1)?);
    for i in 1..(MAX as u64 / QUADRO) { ((lista + (i - 1) * 8) as *mut u64).write_volatile(dados + i * QUADRO); }
    poe32(base + SEM_AVISOS, u32::MAX);
    poe32(base + FILAS_TAM, (tam - 1) << 16 | (tam - 1));
    poe64(base + FILA_PEDIDOS, gerencia.pedidos);
    poe64(base + FILA_RESPOSTAS, gerencia.respostas);
    fence(SeqCst);
    poe32(base + JEITO, TAMANHOS | LIGA);
    let estado = ate(prazo, || Some(le32(base + ESTADO)).filter(|v| v & (PRONTO | COM_DEFEITO) != 0))?;
    if estado & COM_DEFEITO != 0 { return None; }

    let mut c = Controle { base, passo, gerencia, leitura, dados, lista, max: MAX, morto: false };
    // Uma fila de cada tipo. Alguns recusam a pergunta, mas tem pelo menos uma.
    let _ = c.ordem(false, COMBINA, 0, [0, 0], [QUANTAS_FILAS, 0, 0]);
    let fila = 1 | (tam - 1) << 16;
    c.ordem(false, ABRE_RESPOSTAS, 0, [c.leitura.respostas, 0], [fila, 1, 0])?;
    c.ordem(false, ABRE_PEDIDOS, 0, [c.leitura.pedidos, 0], [fila, 1 | 1 << 16, 0])?;
    Some(c)
}

fn achados() -> &'static mut (Vec<Controle>, Vec<Nvme>) {
    let todos = unsafe { &mut *addr_of_mut!(ACHADOS) };
    todos.get_or_insert_with(|| {
        let (mut controles, mut discos) = (Vec::new(), Vec::new());
        for p in pci::placas().filter(Placa::e_nvme) {
            let Some(mut c) = (unsafe { liga(&p) }) else { continue };
            let partes = c.partes().unwrap_or_default();
            discos.extend(partes.into_iter().map(|(parte, setor, setores)| Nvme { controle: controles.len(), parte, setor, setores }));
            controles.push(c);
        }
        (controles, discos)
    })
}

/// Todos os discos. Liga os controladores na primeira vez.
pub fn todos() -> impl Iterator<Item = Nvme> { achados().1.iter().copied() }

impl Nvme {
    pub fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        let c = &mut achados().0[self.controle];
        let max = c.max;
        para.chunks_mut(max).enumerate().try_for_each(|(i, p)| c.le(self.parte, self.setor, setor + (i * (max / self.setor)) as u64, p))
    }
}

/// Avisa os SSDs que o computador vai desligar, para eles guardarem o que tiverem na memoria
pub fn despede() {
    let Some((controles, _)) = (unsafe { (*addr_of_mut!(ACHADOS)).as_mut() }) else { return };
    for c in controles.iter_mut() {
        c.morto = true;
        unsafe {
            poe32(c.base + JEITO, le32(c.base + JEITO) & !(3 << 14) | DESPEDE);
            ate(5000, || (le32(c.base + ESTADO) >> 2 & 3 == 2).then_some(()));
        }
    }
}
