//! A cara do Pyxel: fundo, janela, robozinho e barra.
//!
//! Nada aqui conhece Linux: `no_std`, sem alocar, desenhando num buffer de pixels
//! 0xRRGGBB que quem chama fornece. E a parte que pode ir para o kernel proprio.
#![cfg_attr(not(test), no_std)]

mod planeta;
pub mod progresso;

pub const LETRA_L: usize = 8;
pub const LETRA_A: usize = 16;
pub const ESCALA_MAX: usize = 4;
const BARRA: usize = 48;
const TITULO: usize = 32;
const MARGEM: usize = 8;
const BORDA: usize = 32;
/// Colunas que o terminal guarda para ele antes de dar espaco ao planeta.
const COLUNAS_BOAS: usize = 122;

pub const FUNDO_JANELA: u32 = 0x0F172A;
pub const CLARO: u32 = 0xF5F7FA;
const AZUL: u32 = 0x2563EB;
const ESCURO: u32 = 0x1E293B;
const FUNDO_BARRA: u32 = 0x111827;
const CINZA: u32 = 0x94A3B8;
const OLHO: u32 = 0x00E5FF;

/// Desenho de uma letra: 16 linhas, com o pixel da esquerda no bit mais alto.
#[derive(Clone, Copy)]
pub struct Glifo {
    pub linhas: [u16; LETRA_A],
    /// Ocupa duas colunas, como os ideogramas.
    pub largo: bool,
}

pub trait Fonte {
    fn glifo(&self, letra: char) -> Glifo;
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Area { pub x: usize, pub y: usize, pub l: usize, pub a: usize }

/// Onde fica cada coisa, em pixels, para uma resolucao e uma escala.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Medidas {
    pub larg: usize,
    pub alt: usize,
    pub escala: usize,
    pub colunas: usize,
    pub linhas: usize,
    tx: usize,
    ty: usize,
    rx: usize,
    ry: usize,
    rtam: usize,
    // Centro do planeta e o tamanho de cada ponto dele; 0 se nao couber
    px: usize,
    py: usize,
    ponto: usize,
}

impl Medidas {
    /// `None` se a tela for pequena demais.
    pub fn novas(larg: usize, alt: usize, escala: usize) -> Option<Self> {
        let e = escala.clamp(1, ESCALA_MAX);
        if larg / e < 640 || alt / e < 400 {
            return None;
        }
        // O robozinho so aparece quando sobra espaco ao lado da janela.
        let rtam = if larg / e >= 1000 { 140 * e } else { 0 };
        // Em telas largas, o que sobra do terminal vira espaco para o planeta
        let sobra = (larg / e).saturating_sub(2 * BORDA + 2 * MARGEM + COLUNAS_BOAS * LETRA_L);
        let lado = if rtam > 0 { sobra.min(larg / e * 35 / 100).max(220) * e } else { 0 };
        let borda = BORDA * e;
        let colunas = (larg - lado - 2 * borda - 2 * MARGEM * e) / (LETRA_L * e);
        let linhas = (alt - (BARRA + TITULO + 2 * MARGEM) * e - 2 * borda) / (LETRA_A * e);
        let tx = borda + MARGEM * e;
        let fim_janela = tx + colunas * LETRA_L * e + MARGEM * e;
        let ry = alt - BARRA * e - 2 * borda - 100 * e;
        // O planeta fica entre o topo e a antena do robozinho, com uma linha de texto embaixo
        let chao = ry.saturating_sub((50 + 40) * e);
        let livre = (larg - fim_janela).saturating_sub(MARGEM * e).min(chao.saturating_sub(MARGEM * e));
        let ponto = if rtam > 0 { livre / (2 * planeta::ALCANCE as usize) } else { 0 };
        Some(Medidas {
            larg, alt, escala: e, colunas, linhas, tx,
            ty: borda + (TITULO + MARGEM) * e,
            rx: fim_janela + (larg - fim_janela).saturating_sub(rtam) / 2,
            ry,
            rtam,
            px: fim_janela + (larg - fim_janela + MARGEM * e) / 2,
            py: (chao + MARGEM * e) / 2,
            ponto,
        })
    }

    pub fn escala_natural(larg: usize) -> usize {
        (larg / 1280).clamp(1, ESCALA_MAX)
    }
}

fn degrade(y: usize, alt: usize) -> u32 {
    let g = (y * 255 / alt) as u32;
    ((40 + g / 3) << 16) | ((10 + g / 6) << 8) | (90 + g / 2)
}

pub struct Tela<'a> {
    pub pixels: &'a mut [u32],
    pub m: Medidas,
}

impl Tela<'_> {
    pub fn caixa(&mut self, x: usize, y: usize, l: usize, a: usize, cor: u32) {
        let (fim_x, fim_y) = ((x + l).min(self.m.larg), (y + a).min(self.m.alt));
        if x >= fim_x {
            return;
        }
        for py in y..fim_y {
            self.pixels[py * self.m.larg + x..py * self.m.larg + fim_x].fill(cor);
        }
    }

    pub fn glifo(&mut self, x: usize, y: usize, g: &Glifo, frente: u32, fundo: u32) {
        let e = self.m.escala;
        let l = if g.largo { 2 * LETRA_L } else { LETRA_L };
        if x + l * e > self.m.larg || y + LETRA_A * e > self.m.alt {
            return;
        }
        for (linha, bits) in g.linhas.iter().enumerate() {
            for py in 0..e {
                let inicio = (y + linha * e + py) * self.m.larg + x;
                for (px, ponto) in self.pixels[inicio..inicio + l * e].iter_mut().enumerate() {
                    *ponto = if bits & (0x8000 >> (px / e)) != 0 { frente } else { fundo };
                }
            }
        }
    }

    pub fn texto(&mut self, fonte: &impl Fonte, x: usize, y: usize, s: &str, frente: u32, fundo: u32) {
        for (i, c) in s.chars().enumerate() {
            self.glifo(x + i * LETRA_L * self.m.escala, y, &fonte.glifo(c), frente, fundo);
        }
    }

    /// Area em pixels de uma posicao do terminal.
    pub fn area_celula(&self, coluna: usize, linha: usize, largo: bool) -> Area {
        let e = self.m.escala;
        Area {
            x: self.m.tx + coluna * LETRA_L * e,
            y: self.m.ty + linha * LETRA_A * e,
            l: LETRA_L * e * if largo { 2 } else { 1 },
            a: LETRA_A * e,
        }
    }

    // `tam` e a largura da cabeca
    fn robo(&mut self, x: usize, y: usize, tam: usize, cabeca: u32) {
        let m = |v: usize| (v * tam / 140).max(1);
        self.caixa(x + m(60), y - m(50), m(20), m(15), 0xFFCC00);
        self.caixa(x + m(67), y - m(35), m(6), m(35), cabeca);
        self.caixa(x, y, tam, m(100), cabeca);
        self.caixa(x + m(25), y + m(35), m(30), m(30), OLHO);
        self.caixa(x + m(85), y + m(35), m(30), m(30), OLHO);
    }

    /// Abre ou fecha os olhos do robozinho grande.
    pub fn olhos(&mut self, fechados: bool) -> Area {
        let (rx, ry, tam) = (self.m.rx, self.m.ry, self.m.rtam);
        if tam == 0 {
            return Area::default();
        }
        let m = |v: usize| v * tam / 140;
        for olho in [25, 85] {
            self.caixa(rx + m(olho), ry + m(35), m(30), m(30), if fechados { ESCURO } else { OLHO });
            if fechados {
                self.caixa(rx + m(olho), ry + m(48), m(30), m(4), OLHO);
            }
        }
        Area { x: rx, y: ry, l: tam, a: m(100) }
    }

    /// Tela mostrada enquanto o sistema liga. `passo` conta as voltas da animacao.
    pub fn abrindo(&mut self, fonte: &impl Fonte, passo: usize) {
        let m = self.m;
        let e = m.escala;
        self.fundo();
        let tam = 210 * e;
        let (x, y) = ((m.larg - tam) / 2, m.alt / 2 - 80 * e);
        self.robo(x, y, tam, ESCURO);
        let texto = "Abrindo o Pyxel";
        let ty = y + 190 * e;
        // Sem fundo proprio, a letra mostraria um retangulo por cima do degrade
        let fundo = degrade(ty, m.alt);
        self.texto(fonte, (m.larg - texto.len() * LETRA_L * e) / 2, ty, texto, CLARO, fundo);
        for i in 0..3 {
            let cor = if i == passo % 3 { OLHO } else { ESCURO };
            self.caixa(m.larg / 2 + i * 24 * e - 30 * e, ty + 32 * e, 12 * e, 12 * e, cor);
        }
    }

    fn fundo(&mut self) {
        for y in 0..self.m.alt {
            self.caixa(0, y, self.m.larg, 1, degrade(y, self.m.alt));
        }
    }

    fn estrelas(&mut self) {
        let e = self.m.escala;
        let passo = 40 * e;
        for i in 0..(self.m.larg / passo + 1) * (self.m.alt / passo + 1) {
            let s = planeta::sorteio(i as u32 + 1) as usize;
            let colunas = self.m.larg / passo + 1;
            let (x, y) = (i % colunas * passo + s % passo, i / colunas * passo + (s >> 8) % passo);
            let tam = if s >> 16 & 7 == 0 { 2 * e } else { e };
            let cor = planeta::mistura(degrade(y.min(self.m.alt), self.m.alt), CLARO, 60 + (s >> 20 & 127) as u32);
            self.caixa(x, y, tam, tam, cor);
        }
    }

    /// O planeta, com `pronto` por cento dos pedacos no lugar.
    fn planeta(&mut self, fonte: &impl Fonte, pronto: u32) {
        let m = self.m;
        let (p, e) = (m.ponto, m.escala);
        if p == 0 {
            return;
        }
        let centro = planeta::ALCANCE as usize * p;
        let (x0, y0) = (m.px - centro, m.py - centro);
        planeta::desenha(pronto, |x, y, cor, forca| {
            let (x, y) = (x0 + (x + planeta::ALCANCE) as usize * p, y0 + (y + planeta::ALCANCE) as usize * p);
            let atras = self.pixels[y * m.larg + x];
            self.caixa(x, y, p, p, planeta::mistura(atras, cor, forca));
        });
        let digitos = [pronto / 100 % 10, pronto / 10 % 10, pronto % 10].map(|d| (b'0' + d as u8) as char);
        let pula = if pronto >= 100 { 0 } else if pronto >= 10 { 1 } else { 2 };
        let letras = "Kernel ".chars().chain(digitos.into_iter().skip(pula)).chain(['%']);
        let tx = m.px - (11 - pula) * LETRA_L * e / 2;
        for (i, c) in letras.enumerate() {
            // So os pontos da letra, para o degrade continuar por tras
            for (linha, bits) in fonte.glifo(c).linhas.iter().enumerate() {
                for coluna in (0..LETRA_L).filter(|c| bits & (0x8000 >> c) != 0) {
                    self.caixa(tx + (i * LETRA_L + coluna) * e, y0 + 2 * centro + (8 + linha) * e, e, e, CLARO);
                }
            }
        }
    }

    /// `data` com 10 letras e `hora` com 8.
    pub fn relogio(&mut self, fonte: &impl Fonte, data: &str, hora: &str) -> Area {
        let e = self.m.escala;
        let y = self.m.alt - 32 * e;
        let x = self.m.larg - (32 + 18 * LETRA_L) * e;
        self.texto(fonte, x, y, data, CINZA, FUNDO_BARRA);
        self.texto(fonte, self.m.larg - (16 + 8 * LETRA_L) * e, y, hora, CLARO, FUNDO_BARRA);
        Area { x, y, l: self.m.larg - x, a: LETRA_A * e }
    }

    /// Fundo com o planeta, robozinho, janela vazia e barra.
    pub fn moldura(&mut self, fonte: &impl Fonte, titulo: &str) {
        let m = self.m;
        let e = m.escala;
        self.fundo();
        self.estrelas();
        self.planeta(fonte, progresso::kernel_pronto());
        if m.rtam > 0 {
            self.robo(m.rx, m.ry, m.rtam, ESCURO);
        }
        let (jx, jy) = (m.tx - MARGEM * e, m.ty - (MARGEM + TITULO) * e);
        let jl = (m.colunas * LETRA_L + 2 * MARGEM) * e;
        let ja = (m.linhas * LETRA_A + 2 * MARGEM + TITULO) * e;
        self.caixa(jx + 6 * e, jy + 6 * e, jl, ja, 0x140A2E);
        self.caixa(jx, jy, jl, ja, FUNDO_JANELA);
        self.caixa(jx, jy, jl, TITULO * e, AZUL);
        self.texto(fonte, jx + 12 * e, jy + 8 * e, titulo, CLARO, AZUL);
        let by = m.alt - BARRA * e;
        self.caixa(0, by, m.larg, BARRA * e, FUNDO_BARRA);
        self.robo(16 * e, by + 18 * e, 28 * e, AZUL);
        self.texto(fonte, 56 * e, by + 16 * e, "Pyxel OS", CLARO, FUNDO_BARRA);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    struct Cheia;
    impl Fonte for Cheia {
        fn glifo(&self, _: char) -> Glifo { Glifo { linhas: [0xFFFF; 16], largo: false } }
    }

    #[test]
    fn cabe_em_varias_resolucoes() {
        for (l, a) in [(640, 480), (800, 600), (1024, 768), (1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)] {
            for e in 1..=4 {
                let Some(m) = Medidas::novas(l, a, e) else { continue };
                assert!(m.colunas >= 60 && m.linhas >= 14, "{l}x{a} x{e}: {m:?}");
                let mut pixels = vec![0; l * a];
                let mut t = Tela { pixels: &mut pixels, m };
                t.moldura(&Cheia, "Terminal");
                t.relogio(&Cheia, "25/12/2026", "12:00:00");
                t.olhos(true);
                t.abrindo(&Cheia, 2);
                let fim = t.area_celula(m.colunas - 1, m.linhas - 1, false);
                assert!(fim.x + fim.l <= l && fim.y + fim.a <= a);
            }
        }
    }

    #[test]
    fn mesma_janela_do_pyxel_do_zero() {
        // 1280x800: janela em 32,32 com 992 de largura, como na v1.6
        let m = Medidas::novas(1280, 800, 1).unwrap();
        assert_eq!((m.colunas, m.linhas), (122, 40));
    }

    #[test]
    fn planeta_nao_encosta_na_janela_nem_no_robo() {
        for (l, a, ponto) in [(1280, 800, 1), (1366, 768, 1), (1600, 900, 2), (1920, 1080, 3), (2560, 1440, 2), (3840, 2160, 3)] {
            let m = Medidas::novas(l, a, Medidas::escala_natural(l)).unwrap();
            let raio = planeta::ALCANCE as usize * m.ponto;
            assert_eq!(m.ponto, ponto, "{l}x{a}: {m:?}");
            assert!(m.px - raio >= m.tx + (m.colunas * LETRA_L + MARGEM) * m.escala && m.px + raio <= l);
            assert!(m.py >= raio && m.py + raio + 24 * m.escala <= m.ry - 50 * m.escala);
        }
    }
}
