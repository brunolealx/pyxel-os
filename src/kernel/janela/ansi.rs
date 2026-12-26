// O que os programas de Linux mandam para a tela: UTF-8 e as ordens de um terminal comum (ANSI e xterm). O que ele nao
// conhece, ignora. Nada aqui confia no programa: toda posicao e cortada no tamanho da janela.
use super::*;
use super::letras::largura;

const NUMEROS: usize = 24;
const FRASE: usize = 2048;
// Um endereco maior que isto ninguem digita no celular: vira QR code
const COMPRIDO: usize = 60;

#[derive(Clone, Copy, PartialEq)]
enum Onde { Texto, Escape, Ordem, Frase, FraseEscape, Pula }

#[derive(Clone, Copy)]
struct Jeito { cor: u32, fundo: u32, inverso: bool, forte: bool, fraco: bool }
impl Jeito {
    const COMUM: Self = Jeito { cor: CLARO, fundo: FUNDO_JANELA, inverso: false, forte: false, fraco: false };
    fn celula(&self, letra: char) -> Celula {
        let meio = |a: u32, b: u32| (a >> 1 & 0x7F_7F7F) + (b >> 1 & 0x7F_7F7F);
        let cor = if self.fraco { meio(self.cor, self.fundo) } else if self.forte { meio(self.cor, 0xFF_FFFF) } else { self.cor };
        let (cor, fundo) = if self.inverso { (self.fundo, cor) } else { (cor, self.fundo) };
        Celula { letra, cor, fundo, ..VAZIA }
    }
}

pub(super) struct Ansi {
    onde: Onde, jeito: Jeito,
    numeros: [u32; NUMEROS], quantos: usize, marca: u8, meio: u8,
    // Uma letra UTF-8 que ainda nao chegou inteira
    letra: u32, faltam: u8,
    ultima: char,
    frase: Vec<u8>,
    /// A parte da tela que rola
    topo: usize, base: usize,
    guardado: (usize, usize, Jeito),
    // A tela de antes, enquanto o programa usa a outra
    outra: Option<(Vec<Celula>, usize, usize)>,
    pub escondido: bool, pub segura: bool, pub setas: bool,
    pub resposta: Vec<u8>,
}
impl Ansi {
    pub const NOVO: Self = Ansi {
        onde: Onde::Texto, jeito: Jeito::COMUM, numeros: [0; NUMEROS], quantos: 0, marca: 0, meio: 0, letra: 0, faltam: 0, ultima: ' ', frase: Vec::new(),
        topo: 0, base: 0, guardado: (0, 0, Jeito::COMUM), outra: None, escondido: false, segura: false, setas: false, resposta: Vec::new(),
    };
}

// As 16 primeiras no tom do Pyxel; depois um cubo de 6x6x6, e cinzas
fn da_tabela(n: u32) -> u32 {
    const PRIMEIRAS: [u32; 16] = [
        0x1E293B, 0xF87171, 0x4ADE80, 0xFACC15, 0x60A5FA, 0xE879F9, 0x67E8F9, 0xCBD5E1, 0x64748B, 0xFCA5A5, 0x86EFAC, 0xFDE047, 0x93C5FD, 0xF0ABFC, 0xA5F3FC, 0xFFFFFF,
    ];
    let grau = |n: u32| if n == 0 { 0 } else { 55 + n * 40 };
    match n {
        0..=15 => PRIMEIRAS[n as usize],
        16..=231 => { let n = n - 16; grau(n / 36) << 16 | grau(n / 6 % 6) << 8 | grau(n % 6) }
        _ => (8 + (n.min(255) - 232) * 10) * 0x01_0101,
    }
}

impl Janela {
    /// `desce`: um pulo de linha tambem volta para a coluna zero
    pub(super) fn programa(&mut self, bytes: &[u8], desce: bool) {
        for &b in bytes {
            match self.ansi.onde {
                Onde::Texto => self.texto(b, desce),
                Onde::Escape => self.escape(b),
                Onde::Ordem => self.junta(b),
                // Titulos e outras frases: vao ate um BEL ou ESC \
                Onde::Frase => match b {
                    7 => self.fim_da_frase(),
                    27 => self.ansi.onde = Onde::FraseEscape,
                    _ => { let f = &mut self.ansi.frase; if f.len() < FRASE && f.try_reserve(1).is_ok() { f.push(b); } }
                },
                Onde::FraseEscape => if b == b'\\' { self.fim_da_frase(); } else { self.ansi.onde = Onde::Frase; },
                Onde::Pula => self.ansi.onde = Onde::Texto,
            }
        }
    }

    /// So interessa uma: `8;id;endereco`, que diz para onde leva o texto que vem depois
    fn fim_da_frase(&mut self) {
        self.ansi.onde = Onde::Texto;
        let f = core::mem::take(&mut self.ansi.frase);
        let mut p = f.splitn(3, |&b| b == b';');
        if p.next() != Some(b"8") || p.next().is_none() { return; }
        if let Some(e) = p.next().filter(|e| e.len() > COMPRIDO && e.len() < FRASE - 100 && e.starts_with(b"https://") && e.iter().all(|b| b.is_ascii_graphic())) { self.mostra_qr(e); }
    }

    fn texto(&mut self, b: u8, desce: bool) {
        if self.ansi.faltam > 0 {
            if b & 0xC0 == 0x80 {
                self.ansi.letra = self.ansi.letra << 6 | (b & 0x3F) as u32;
                self.ansi.faltam -= 1;
                if self.ansi.faltam == 0 { let c = char::from_u32(self.ansi.letra).unwrap_or('\u{FFFD}'); self.poe_letra(c); }
                return;
            }
            self.ansi.faltam = 0;
        }
        match b {
            7 => {}
            8 => self.x = self.x.min(self.m.colunas - 1).saturating_sub(1),
            9 => self.x = (self.x / 8 * 8 + 8).min(self.m.colunas - 1),
            10..=12 => { if desce { self.x = 0; } self.desce_linha(); }
            13 => self.x = 0,
            27 => self.ansi.onde = Onde::Escape,
            0..=31 | 127 => {}
            32..=126 => self.poe_letra(b as char),
            0xC2..=0xDF => (self.ansi.letra, self.ansi.faltam) = ((b & 0x1F) as u32, 1),
            0xE0..=0xEF => (self.ansi.letra, self.ansi.faltam) = ((b & 0x0F) as u32, 2),
            0xF0..=0xF4 => (self.ansi.letra, self.ansi.faltam) = ((b & 7) as u32, 3),
            _ => self.poe_letra('\u{FFFD}'),
        }
    }

    fn poe_letra(&mut self, c: char) {
        let l = largura(c);
        if l == 0 { return; }
        if self.x + l > self.m.colunas { self.x = 0; self.desce_linha(); }
        let i = self.y * self.m.colunas + self.x;
        self.quer[i] = self.ansi.jeito.celula(c);
        if l == 2 { self.quer[i + 1] = self.ansi.jeito.celula(' '); }
        self.x += l;
        self.ansi.ultima = c;
    }

    fn limites(&self) -> (usize, usize) { (self.ansi.topo, if self.ansi.base == 0 { self.m.linhas } else { self.ansi.base }) }
    fn em_branco(&self) -> Celula { Jeito { inverso: false, ..self.ansi.jeito }.celula(' ') }

    fn desce_linha(&mut self) {
        let (topo, base) = self.limites();
        if self.y + 1 != base { self.y = (self.y + 1).min(self.m.linhas - 1); return; }
        // So o que sobe da tela inteira vai para o passado
        if topo == 0 && base == self.m.linhas && self.ansi.outra.is_none() { self.pula_linha(); } else { self.sobe(topo, base, 1); }
    }

    fn sobe(&mut self, topo: usize, base: usize, n: usize) {
        let (c, n) = (self.m.colunas, n.min(base - topo));
        self.quer.copy_within((topo + n) * c..base * c, topo * c);
        let branco = self.em_branco();
        self.quer[(base - n) * c..base * c].fill(branco);
    }
    fn desce(&mut self, topo: usize, base: usize, n: usize) {
        let (c, n) = (self.m.colunas, n.min(base - topo));
        self.quer.copy_within(topo * c..(base - n) * c, (topo + n) * c);
        let branco = self.em_branco();
        self.quer[topo * c..(topo + n) * c].fill(branco);
    }

    fn escape(&mut self, b: u8) {
        self.ansi.onde = Onde::Texto;
        match b {
            b'[' => { let a = &mut self.ansi; (a.onde, a.numeros, a.quantos, a.marca, a.meio) = (Onde::Ordem, [0; NUMEROS], 0, 0, 0); }
            b']' => { self.ansi.frase.clear(); self.ansi.onde = Onde::Frase; }
            b'P' | b'_' | b'^' | b'X' => { self.ansi.frase.clear(); self.ansi.frase.push(b); self.ansi.onde = Onde::Frase; }
            b'(' | b')' | b'*' | b'+' | b'#' | b'%' | b' ' => self.ansi.onde = Onde::Pula,
            27 => self.ansi.onde = Onde::Escape,
            b'7' => self.guarda(),
            b'8' => self.recorda(),
            b'D' => self.desce_linha(),
            b'E' => { self.x = 0; self.desce_linha(); }
            b'M' => { let (topo, base) = self.limites(); if self.y == topo { self.desce(topo, base, 1); } else { self.y = self.y.saturating_sub(1); } }
            b'c' => { self.larga_programa(); self.quer.fill(VAZIA); (self.x, self.y) = (0, 0); }
            _ => {}
        }
    }

    fn junta(&mut self, b: u8) {
        let a = &mut self.ansi;
        match b {
            b'0'..=b'9' => { if a.quantos < NUMEROS { a.numeros[a.quantos] = (a.numeros[a.quantos] * 10 + (b - b'0') as u32).min(65535); } }
            b';' | b':' => a.quantos = (a.quantos + 1).min(NUMEROS),
            b'<'..=b'?' => a.marca = b,
            b' '..=b'/' => a.meio = b,
            b'@'..=b'~' => { a.onde = Onde::Texto; a.quantos = (a.quantos + 1).min(NUMEROS); self.ordem(b); }
            27 => a.onde = Onde::Escape,
            _ => {}
        }
    }

    fn guarda(&mut self) { self.ansi.guardado = (self.x, self.y, self.ansi.jeito); }
    fn recorda(&mut self) { (self.x, self.y, self.ansi.jeito) = self.ansi.guardado; }

    fn ordem(&mut self, qual: u8) {
        let (colunas, linhas) = (self.m.colunas, self.m.linhas);
        let (p, marca) = (self.ansi.numeros, self.ansi.marca);
        let n = (p[0] as usize).max(1);
        if self.ansi.meio != 0 { return; }
        if marca != 0 {
            match (marca, qual) {
                (b'?', b'h' | b'l') => for m in &p[..self.ansi.quantos] { self.modo(*m, qual == b'h'); },
                (b'>', b'c') => self.ansi.resposta.extend(b"\x1b[>0;0;0c"),
                _ => {}
            }
            return;
        }
        let (topo, base) = self.limites();
        let aqui = self.x.min(colunas - 1);
        let i = self.y * colunas + aqui;
        let fim_da_linha = (self.y + 1) * colunas;
        let branco = self.em_branco();
        match qual {
            b'A' => self.y = self.y.saturating_sub(n).max(if self.y >= topo { topo } else { 0 }),
            b'B' | b'e' => self.y = (self.y + n).min(if self.y < base { base } else { linhas } - 1),
            b'C' | b'a' => self.x = (aqui + n).min(colunas - 1),
            b'D' => self.x = aqui.saturating_sub(n),
            b'E' => (self.x, self.y) = (0, (self.y + n).min(linhas - 1)),
            b'F' => (self.x, self.y) = (0, self.y.saturating_sub(n)),
            b'G' | b'`' => self.x = n.min(colunas) - 1,
            b'd' => self.y = n.min(linhas) - 1,
            b'H' | b'f' => (self.y, self.x) = (n.min(linhas) - 1, (p[1] as usize).clamp(1, colunas) - 1),
            b'J' => match p[0] {
                0 => self.quer[i..].fill(branco),
                1 => self.quer[..=i].fill(branco),
                2 => self.quer.fill(branco),
                3 => (self.subiram, self.recuo) = (0, 0),
                _ => {}
            },
            b'K' => match p[0] {
                0 => self.quer[i..fim_da_linha].fill(branco),
                1 => self.quer[fim_da_linha - colunas..=i].fill(branco),
                2 => self.quer[fim_da_linha - colunas..fim_da_linha].fill(branco),
                _ => {}
            },
            b'L' if (topo..base).contains(&self.y) => { self.desce(self.y, base, n); self.x = 0; }
            b'M' if (topo..base).contains(&self.y) => { self.sobe(self.y, base, n); self.x = 0; }
            b'S' => self.sobe(topo, base, n),
            b'T' => self.desce(topo, base, n),
            b'P' => { let n = n.min(fim_da_linha - i); self.quer.copy_within(i + n..fim_da_linha, i); self.quer[fim_da_linha - n..fim_da_linha].fill(branco); }
            b'@' => { let n = n.min(fim_da_linha - i); self.quer.copy_within(i..fim_da_linha - n, i + n); self.quer[i..i + n].fill(branco); }
            b'X' => self.quer[i..(i + n).min(fim_da_linha)].fill(branco),
            b'b' => for _ in 0..n.min(colunas * linhas) { self.poe_letra(self.ansi.ultima); },
            b'r' => {
                let (a, b) = (n - 1, if p[1] == 0 { linhas } else { (p[1] as usize).min(linhas) });
                if a + 1 < b { (self.ansi.topo, self.ansi.base, self.x, self.y) = (a, b, 0, 0); }
            }
            b's' => self.guarda(),
            b'u' => self.recorda(),
            b'm' => self.enfeite(),
            b'n' if p[0] == 5 => self.ansi.resposta.extend(b"\x1b[0n"),
            b'n' if p[0] == 6 => { let r = format!("\x1b[{};{}R", self.y + 1, aqui + 1); self.ansi.resposta.extend(r.as_bytes()); }
            b'c' => self.ansi.resposta.extend(b"\x1b[?62;22c"),
            _ => {}
        }
    }

    fn modo(&mut self, m: u32, liga: bool) {
        match m {
            1 => self.ansi.setas = liga,
            25 => self.ansi.escondido = !liga,
            2026 => self.ansi.segura = liga,
            47 | 1047 | 1049 => {
                if liga && self.ansi.outra.is_none() {
                    let mut v = Vec::new();
                    if v.try_reserve_exact(self.quer.len()).is_err() { return; }
                    v.extend_from_slice(&self.quer);
                    self.ansi.outra = Some((v, self.x, self.y));
                    self.quer.fill(VAZIA);
                } else if !liga {
                    if let Some((v, x, y)) = self.ansi.outra.take() { self.quer.copy_from_slice(&v); (self.x, self.y) = (x, y); }
                }
            }
            _ => {}
        }
    }

    fn enfeite(&mut self) {
        let a = &mut self.ansi;
        let p = &a.numeros[..a.quantos];
        let mut i = 0;
        // 38;5;N ou 38;2;R;G;B. Quem separa com dois pontos pode por um campo a mais antes do R.
        let cor = |i: &mut usize| {
            let r = match *p.get(*i + 1)? {
                5 => { let r = da_tabela(*p.get(*i + 2)?); *i += 2; r }
                2 => { let c = p.get(*i + 2..*i + 5)?; *i += 4; c.iter().fold(0, |t, v| t << 8 | (*v).min(255)) }
                _ => return None,
            };
            Some(r)
        };
        let j = &mut a.jeito;
        while i < p.len() {
            match p[i] {
                0 => *j = Jeito::COMUM,
                1 => j.forte = true,
                2 => j.fraco = true,
                7 => j.inverso = true,
                22 => (j.forte, j.fraco) = (false, false),
                27 => j.inverso = false,
                n @ 30..=37 => j.cor = da_tabela(n - 30),
                n @ 90..=97 => j.cor = da_tabela(n - 82),
                n @ 40..=47 => j.fundo = da_tabela(n - 40),
                n @ 100..=107 => j.fundo = da_tabela(n - 92),
                38 => if let Some(c) = cor(&mut i) { j.cor = c },
                48 => if let Some(c) = cor(&mut i) { j.fundo = c },
                58 => { cor(&mut i); }
                39 => j.cor = CLARO,
                49 => j.fundo = FUNDO_JANELA,
                _ => {}
            }
            i += 1;
        }
    }

    /// O programa saiu da frente: a janela volta a ser do Pyxel
    pub(super) fn larga_programa(&mut self) {
        self.modo(1049, false);
        self.larga_qr();
        self.ansi = Ansi::NOVO;
        self.x = self.x.min(self.m.colunas);
    }
}
