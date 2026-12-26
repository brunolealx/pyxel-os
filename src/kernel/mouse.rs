// O mouse: PS/2, USB, e os que dizem a posicao em vez do movimento, como o das maquinas virtuais.
// As interrupcoes so guardam onde ele esta. Quem desenha a seta e a `janela`, e quem entende o clique e o terminal.
use alloc::{vec, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};

use super::interrupcoes::{agora, poe};
use super::{janela, tarefas};
use super::teclado::{CLIQUE, RODA_BAIXO, RODA_CIMA};

static X: AtomicI32 = AtomicI32::new(0);
static Y: AtomicI32 = AtomicI32::new(0);
static LARG: AtomicI32 = AtomicI32::new(0);
static ALT: AtomicI32 = AtomicI32::new(0);
static ESCALA: AtomicI32 = AtomicI32::new(1);
static CLICOU: AtomicU64 = AtomicU64::new(0);
// A seta so aparece depois que alguem mexe no mouse
static APARECE: AtomicBool = AtomicBool::new(false);

/// A tela abriu, com este tamanho em pontos
pub fn tela(larg: usize, alt: usize, escala: usize) {
    X.store(larg as i32 / 2, Relaxed);
    Y.store(alt as i32 / 2, Relaxed);
    ESCALA.store(escala as i32, Relaxed);
    ALT.store(alt as i32, Relaxed);
    LARG.store(larg as i32, Relaxed);
}

pub fn onde() -> Option<(usize, usize)> { APARECE.load(Relaxed).then(|| (X.load(Relaxed) as usize, Y.load(Relaxed) as usize)) }

/// Onde estava no ultimo clique
pub fn clique() -> (usize, usize) {
    let c = CLICOU.load(Relaxed);
    ((c >> 32) as usize, c as u32 as usize)
}

fn vai(x: i32, y: i32) {
    X.store(x.clamp(0, (LARG.load(Relaxed) - 1).max(0)), Relaxed);
    Y.store(y.clamp(0, (ALT.load(Relaxed) - 1).max(0)), Relaxed);
    APARECE.store(LARG.load(Relaxed) > 0, Relaxed);
}

fn anda(dx: i32, dy: i32) {
    let e = ESCALA.load(Relaxed);
    vai(X.load(Relaxed) + dx.clamp(-4096, 4096) * e, Y.load(Relaxed) + dy.clamp(-4096, 4096) * e);
}

fn aperta(antes: &mut bool, agora: bool) {
    // Para um programa na frente, um clique ainda nao quer dizer nada
    if agora && !*antes && onde().is_some() && tarefas::terminal_na_frente() {
        CLICOU.store((X.load(Relaxed) as u64) << 32 | Y.load(Relaxed) as u64, Relaxed);
        poe(CLIQUE);
    }
    *antes = agora;
}

fn roda(quanto: i32) {
    if !tarefas::terminal_na_frente() || !janela::aberta() { return; }
    for _ in 0..quanto.unsigned_abs().min(8) { poe(if quanto > 0 { RODA_CIMA } else { RODA_BAIXO }); }
}

/// O PS/2 manda de 3 em 3 bytes, ou de 4 em 4 se tiver rodinha
pub struct Ps2 { bytes: [u8; 4], n: usize, tam: usize, quando: u64, botao: bool }

impl Ps2 {
    pub const fn novo(com_roda: bool) -> Ps2 { Ps2 { bytes: [0; 4], n: 0, tam: if com_roda { 4 } else { 3 }, quando: 0, botao: false } }

    pub fn chegou(&mut self, b: u8) {
        // Um byte perdido: depois de uma pausa, ou sem a marca do primeiro, comeca de novo
        if agora() > self.quando + 100 { self.n = 0; }
        self.quando = agora();
        if self.n == 0 && b & 8 == 0 { return; }
        self.bytes[self.n] = b;
        self.n += 1;
        if self.n < self.tam { return; }
        self.n = 0;
        let [jeito, x, y, z] = self.bytes;
        // Os bits 6 e 7 dizem que o movimento nao coube
        if jeito & 0xC0 == 0 && (x | y) != 0 {
            // O nono bit de cada um, que e o sinal, vem junto dos botoes. Para ele, y cresce para cima.
            anda(x as i32 - ((jeito as i32) << 4 & 256), ((jeito as i32) << 3 & 256) - y as i32);
        }
        aperta(&mut self.botao, jeito & 1 != 0);
        if self.tam == 4 { roda(-(z as i8 as i32)); }
    }
}

/// Onde fica um numero no relato de um mouse USB
#[derive(Clone, Copy)]
struct Campo { bit: u32, tam: u32, min: i32, max: i32, lugar: bool }

impl Campo {
    fn le(&self, d: &[u8]) -> Option<i32> {
        if (self.bit + self.tam) as usize > d.len() * 8 { return None; }
        let v = (0..self.tam).fold(0u32, |v, i| { let b = self.bit + i; v | (d[b as usize / 8] as u32 >> (b % 8) & 1) << i });
        // O ultimo bit e o sinal
        Some(if self.min < 0 { (v << (32 - self.tam)) as i32 >> (32 - self.tam) } else { v.min(i32::MAX as u32) as i32 })
    }

    fn na_tela(&self, v: i32, tam: i32) -> i32 {
        let (min, max) = (self.min as i64, self.max as i64);
        if max <= min { return 0; }
        (((v as i64).clamp(min, max) - min) * (tam as i64 - 1) / (max - min)) as i32
    }
}

/// O jeito do relato de um mouse USB. Cada um tem o seu, e conta qual e.
#[derive(Clone, Copy)]
pub struct Formato { numero: u8, x: Campo, y: Campo, roda: Option<Campo>, botao: Option<Campo> }

const fn simples(bit: u32, tam: u32) -> Campo { Campo { bit, tam, min: -127, max: 127, lugar: false } }

impl Formato {
    /// O que todo mouse sabe falar; o quarto byte, se vier, e a rodinha
    pub const SIMPLES: Formato = Formato { numero: 0, x: simples(8, 8), y: simples(16, 8), roda: Some(simples(24, 8)), botao: Some(simples(0, 1)) };

    /// Le a descricao que o aparelho faz do relato dele. None se ele nao for um mouse.
    pub fn novo(d: &[u8]) -> Option<Formato> {
        const MOUSE: [u32; 2] = [0x1_0001, 0x1_0002];
        #[derive(Clone, Copy, Default)]
        struct Geral { pagina: u32, min: i32, max: i32, max_cru: u32, tam: u32, quantos: u32, numero: u8 }
        let (mut g, mut guardados) = (Geral::default(), Vec::new());
        let (mut usos, mut de, mut nivel, mut dentro) = (Vec::new(), 0, 0u32, None);
        let mut bits = vec![0u32; 256];
        // Para cada numero de relato: x, y, rodinha e botao
        let mut achados: Vec<(u8, [Option<Campo>; 4])> = Vec::new();
        let mut resto = d;
        while let Some((&c, depois)) = resto.split_first() {
            let n = [0, 1, 2, 4][c as usize & 3];
            if c == 0xFE || depois.len() < n { break; }
            let (dados, depois) = depois.split_at(n);
            resto = depois;
            let v = dados.iter().rev().fold(0u32, |s, &b| s << 8 | b as u32);
            let com_sinal = match n { 1 => v as u8 as i8 as i32, 2 => v as u16 as i16 as i32, _ => v as i32 };
            let uso = if n == 4 { v } else { g.pagina << 16 | v };
            match c & 0xFC {
                0x04 => g.pagina = v & 0xFFFF,
                0x14 => g.min = com_sinal,
                0x24 => (g.max, g.max_cru) = (com_sinal, v),
                0x74 => g.tam = v,
                0x84 => g.numero = v as u8,
                0x94 => g.quantos = v,
                0xA4 => if guardados.len() < 16 { guardados.push(g); },
                0xB4 => g = guardados.pop()?,
                0x08 => if usos.len() < 64 { usos.push(uso); },
                0x18 => de = uso,
                0x28 => for u in (de..=uso).take(64) { if usos.len() < 64 { usos.push(u); } },
                0xA0 => {
                    nivel += 1;
                    if v == 1 && dentro.is_none() && usos.last().is_some_and(|u| MOUSE.contains(u)) { dentro = Some(nivel); }
                }
                0xC0 => {
                    if dentro == Some(nivel) { dentro = None; }
                    nivel = nivel.saturating_sub(1);
                }
                0x80 => {
                    let total = g.tam.checked_mul(g.quantos).filter(|t| *t <= 1 << 16)?;
                    let bit = bits[g.numero as usize] + if g.numero != 0 { 8 } else { 0 };
                    bits[g.numero as usize] = bits[g.numero as usize].checked_add(total).filter(|t| *t <= 1 << 16)?;
                    // Nem um pedaco vazio, nem uma lista: um numero para cada uso
                    if dentro.is_some() && v & 3 == 2 && (1..=32).contains(&g.tam) {
                        for i in 0..g.quantos.min(64) {
                            let qual = match usos.get(i as usize).or(usos.last()) { Some(0x1_0030) => 0, Some(0x1_0031) => 1, Some(0x1_0038) => 2, Some(0x9_0001) => 3, _ => continue };
                            let k = achados.iter().position(|a| a.0 == g.numero).unwrap_or_else(|| { achados.push((g.numero, [None; 4])); achados.len() - 1 });
                            let max = if g.min >= 0 { g.max_cru.min(i32::MAX as u32) as i32 } else { g.max };
                            achados[k].1[qual].get_or_insert(Campo { bit: bit + i * g.tam, tam: g.tam, min: g.min, max, lugar: v & 4 == 0 });
                        }
                    }
                }
                _ => {}
            }
            // Os usos valem so ate o proximo pedaco
            if matches!(c & 0xFC, 0x80 | 0x90 | 0xB0 | 0xA0 | 0xC0) { usos.clear(); de = 0; }
        }
        achados.into_iter().find_map(|(numero, [x, y, roda, botao])| Some(Formato { numero, x: x?, y: y?, roda: roda.filter(|r| !r.lugar), botao }))
    }
}

pub struct Usb { f: Formato, botao: bool }

impl Usb {
    pub fn novo(f: Formato) -> Usb { Usb { f, botao: false } }

    pub fn chegou(&mut self, d: &[u8]) {
        let f = self.f;
        if f.numero != 0 && d.first() != Some(&f.numero) { return; }
        let (Some(x), Some(y)) = (f.x.le(d), f.y.le(d)) else { return };
        if f.x.lugar && f.y.lugar {
            vai(f.x.na_tela(x, LARG.load(Relaxed)), f.y.na_tela(y, ALT.load(Relaxed)));
        } else if x != 0 || y != 0 { anda(x, y); }
        if let Some(b) = f.botao.and_then(|b| b.le(d)) { aperta(&mut self.botao, b != 0); }
        if let Some(r) = f.roda.and_then(|r| r.le(d)) { roda(r); }
    }
}
