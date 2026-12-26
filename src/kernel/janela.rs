// A tela do Pyxel sem a UEFI: o `nucleo` desenha em um buffer comum, e daqui so vai para a
// memoria de video o pedaco que mudou.
use alloc::{format, string::String, vec, vec::Vec};
use core::fmt;
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use pyxel_nucleo::{Area, Fonte, Glifo, Medidas, Tela, CLARO, FUNDO_JANELA};

use super::{mouse, relogio};
use crate::fonte::{FONTE, PRIMEIRO, ULTIMO};
use crate::tela::Quadro;

mod ansi;
mod letras;
pub mod qr;

pub const VERDE: u32 = 0x4ADE80;
pub const AMARELO: u32 = 0xFACC15;
pub const CIANO: u32 = 0x67E8F9;
pub const NORMAL: u32 = CLARO;

// # = contorno, o = dentro
const SETA: [&[u8; 11]; 16] = [
    b"#          ", b"##         ", b"#o#        ", b"#oo#       ", b"#ooo#      ", b"#oooo#     ", b"#ooooo#    ", b"#oooooo#   ",
    b"#ooooooo#  ", b"#oooooooo# ", b"#ooooo#####", b"#oo#oo#    ", b"#o# #oo#   ", b"##  #oo#   ", b"#    #oo#  ", b"      ##   ",
];

struct Spleen;
impl Fonte for Spleen {
    fn glifo(&self, letra: char) -> Glifo {
        Glifo { linhas: letras::desenho(letra).map(|b| (b as u16) << 8), largo: false }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Celula { letra: char, cor: u32, fundo: u32, cursor: bool, marca: u32 }
const PASSADO: usize = 1000; // linhas
const VAZIA: Celula = Celula { letra: ' ', cor: CLARO, fundo: FUNDO_JANELA, cursor: false, marca: 0 };

struct Janela {
    video: *mut u32, por_linha: usize, vermelho_primeiro: bool,
    pixels: Vec<u32>, m: Medidas,
    // O texto que deve aparecer e o que ja esta na tela
    quer: Vec<Celula>, mostra: Vec<Celula>,
    x: usize, y: usize, cor: u32,
    // As linhas que ja subiram, em uma volta que nunca cresce: escrever nao pode precisar de memoria
    passado: Vec<Celula>, subiram: usize, recuo: usize,
    piscando: bool, segundo: u64,
    /// O que um clique no texto escrito agora quer dizer, e onde a seta do mouse foi desenhada
    marca: u32, seta: Option<(usize, usize)>,
    ansi: ansi::Ansi,
    /// O canto de baixo onde ha um QR code, da coluna e da linha que ele diz ate o fim
    qr: Option<(usize, usize)>, do_qr: u32,
}

static mut JANELA: Option<Janela> = None;
// Um erro no meio de um desenho tambem quer escrever: nesse caso ele sai so pela serial
static OCUPADA: AtomicBool = AtomicBool::new(false);

fn usa(f: impl FnOnce(&mut Janela)) {
    if OCUPADA.swap(true, Relaxed) { return; }
    if let Some(j) = unsafe { (*addr_of_mut!(JANELA)).as_mut() } { f(j); }
    OCUPADA.store(false, Relaxed);
}

/// Um erro sem volta: a mensagem tem que aparecer, mesmo que ele tenha sido no meio de um desenho.
/// So na primeira vez: se a mensagem tambem errar, a proxima sai so pela serial.
pub fn liberta() {
    static JA: AtomicBool = AtomicBool::new(false);
    if !JA.swap(true, Relaxed) { OCUPADA.store(false, Relaxed); }
}

/// Mostra a janela. Devolve false se a tela nao servir; ai fica so a serial.
///
/// # Safety
/// Com a memoria de video de `q` nas tabelas de pagina, e uma vez so.
pub unsafe fn abre(q: &Quadro) -> bool {
    let (larg, alt, por_linha) = (q.largura as usize, q.altura as usize, q.por_linha as usize);
    if !serve(q) { return false; }
    let Some(m) = Medidas::novas(larg, alt, Medidas::escala_natural(larg)) else { return false };
    let mut j = Janela {
        video: q.base as *mut u32, por_linha, vermelho_primeiro: q.formato == 0,
        pixels: vec![0; larg * alt], m,
        quer: vec![VAZIA; m.colunas * m.linhas], mostra: vec![VAZIA; m.colunas * m.linhas],
        x: 0, y: 0, cor: NORMAL,
        passado: vec![VAZIA; m.colunas * PASSADO], subiram: 0, recuo: 0,
        piscando: false, segundo: u64::MAX, marca: 0, seta: None, ansi: ansi::Ansi::NOVO, qr: None, do_qr: 0,
    };
    j.tela().moldura(&Spleen, "Terminal");
    j.desenha_relogio();
    j.copia(Area { x: 0, y: 0, l: larg, a: alt });
    j.mostra_texto();
    mouse::tela(larg, alt, m.escala);
    *addr_of_mut!(JANELA) = Some(j);
    true
}

pub fn escreve(texto: fmt::Arguments) {
    usa(|j| {
        j.recuo = 0;
        let _ = fmt::write(j, texto);
        j.mostra_texto();
    });
}

static USOU: AtomicBool = AtomicBool::new(false);

/// O que um programa de Linux manda para a tela. Devolve o que o terminal responde a ele, se ele perguntou algo.
pub fn programa(bytes: &[u8], desce: bool) -> Vec<u8> {
    if bytes.contains(&27) { USOU.store(true, Relaxed); }
    let mut r = Vec::new();
    usa(|j| {
        j.recuo = 0;
        j.programa(bytes, desce);
        r = core::mem::take(&mut j.ansi.resposta);
        if !j.ansi.segura { j.mostra_texto(); }
    });
    r
}

/// O programa saiu da frente. Devolve se ele mexeu no jeito do terminal, que a serial tambem tem de esquecer.
pub fn larga_programa() -> bool {
    usa(|j| { j.larga_programa(); j.mostra_texto(); });
    USOU.swap(false, Relaxed)
}

/// Quem usou o QR code ja nao precisa dele
pub fn larga_qr() { usa(|j| if j.larga_qr() { j.mostra_texto(); }); }

/// Se as setas devem ir ao programa do outro jeito que os terminais tem
pub fn setas_de_programa() -> bool { let mut s = false; usa(|j| s = j.ansi.setas); s }

/// (colunas, linhas) de texto; so com a serial, o de um terminal comum
pub fn tamanho() -> (usize, usize) {
    let mut t = (80, 25);
    usa(|j| t = (j.m.colunas, j.m.linhas));
    t
}

/// Se o kernel sabe desenhar nessa tela
pub fn serve(q: &Quadro) -> bool {
    // 0 = vermelho primeiro, 1 = azul primeiro; os outros formatos sao raros
    q.formato <= 1 && q.por_linha >= q.largura && q.tamanho >= q.por_linha as usize * q.altura as usize * 4
        && Medidas::novas(q.largura as usize, q.altura as usize, Medidas::escala_natural(q.largura as usize)).is_some()
}

pub fn cor(c: u32) { usa(|j| j.cor = c); }

pub fn cor_atual() -> u32 {
    let mut c = NORMAL;
    usa(|j| c = j.cor);
    c
}

pub fn limpa() {
    usa(|j| {
        j.larga_qr();
        j.quer.fill(VAZIA);
        (j.x, j.y, j.recuo) = (0, 0, 0);
        j.mostra_texto();
    });
}

/// Mostra o que ja subiu, ou volta, quase uma tela por vez. Qualquer texto novo volta para o fim.
pub fn rola(para_cima: bool) {
    usa(|j| {
        let passo = j.m.linhas - 2;
        j.recuo = if para_cima { (j.recuo + passo).min(j.subiram.min(PASSADO)) } else { j.recuo.saturating_sub(passo) };
        j.mostra_texto();
    });
}

/// O mesmo, com a rodinha do mouse: poucas linhas por vez
pub fn rola_pouco(para_cima: bool) {
    const LINHAS: usize = 3;
    usa(|j| {
        j.recuo = if para_cima { (j.recuo + LINHAS).min(j.subiram.min(PASSADO)) } else { j.recuo.saturating_sub(LINHAS) };
        j.mostra_texto();
    });
}

pub fn aberta() -> bool { unsafe { (*addr_of_mut!(JANELA)).is_some() } }

/// O texto que vier agora leva esta marca, que `em` devolve. Zero e nenhuma.
pub fn marca(m: u32) { usa(|j| j.marca = m); }

/// O que ha em um ponto da tela: a marca do texto, e quantas letras ele esta depois do cursor
pub fn em(x: usize, y: usize) -> Option<(u32, isize)> {
    let mut r = None;
    usa(|j| {
        let a = j.tela().area_celula(0, 0, false);
        let (Some(x), Some(y)) = (x.checked_sub(a.x), y.checked_sub(a.y)) else { return };
        let (coluna, linha) = (x / a.l, y / a.a);
        if coluna >= j.m.colunas || linha >= j.m.linhas { return; }
        let i = linha * j.m.colunas + coluna;
        r = Some((j.mostra[i].marca, i as isize - ((j.y + j.recuo) * j.m.colunas + j.x) as isize));
    });
    r
}

/// Volta para o fim do texto
pub fn no_fim() { usa(|j| if j.recuo != 0 { j.recuo = 0; j.mostra_texto(); }); }

/// Chamada enquanto o kernel espera: move o relogio e o robozinho
pub fn anima(ms: u64) {
    usa(|j| {
        j.move_seta(mouse::onde());
        if ms / 1000 != j.segundo {
            j.segundo = ms / 1000;
            let area = j.desenha_relogio();
            j.copia(area);
        }
        let piscando = ms % 4000 >= 3800;
        if piscando != j.piscando {
            j.piscando = piscando;
            let area = j.tela().olhos(piscando);
            j.copia(area);
        }
    });
}

impl fmt::Write for Janela {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            match c {
                '\x08' => {
                    if self.x > 0 { self.x -= 1; } else if self.y > 0 { self.y -= 1; self.x = self.m.colunas - 1; }
                }
                '\r' => self.x = 0,
                '\n' => { self.x = 0; self.pula_linha(); }
                c => {
                    if self.x == self.m.colunas { self.x = 0; self.pula_linha(); }
                    let i = self.y * self.m.colunas + self.x;
                    self.quer[i] = Celula { letra: c, cor: self.cor, fundo: FUNDO_JANELA, cursor: false, marca: self.marca };
                    self.x += 1;
                }
            }
        }
        Ok(())
    }
}

impl Janela {
    fn tela(&mut self) -> Tela<'_> { Tela { pixels: &mut self.pixels, m: self.m } }

    fn copia(&self, a: Area) {
        for y in a.y..a.y + a.a {
            let de = &self.pixels[y * self.m.larg + a.x..][..a.l];
            // `abre` conferiu que a tela inteira cabe na memoria de video
            let para = unsafe { self.video.add(y * self.por_linha + a.x) };
            if self.vermelho_primeiro {
                for (i, p) in de.iter().enumerate() { unsafe { para.add(i).write_volatile(p.swap_bytes() >> 8); } }
            } else {
                unsafe { core::ptr::copy_nonoverlapping(de.as_ptr(), para, de.len()); }
            }
        }
        // A seta fica por cima de tudo
        if let Some((x, y)) = self.seta { if x < a.x + a.l && a.x < x + self.lado_da_seta().0 && y < a.y + a.a && a.y < y + self.lado_da_seta().1 { self.desenha_seta(x, y); } }
    }

    fn lado_da_seta(&self) -> (usize, usize) { (SETA[0].len() * self.m.escala, SETA.len() * self.m.escala) }

    // Direto na memoria de video: em `pixels` ela nunca entra, e apagar e so copiar de novo
    fn desenha_seta(&self, x: usize, y: usize) {
        let (l, a) = self.lado_da_seta();
        for py in y..(y + a).min(self.m.alt) {
            for px in x..(x + l).min(self.m.larg) {
                let cor: u32 = match SETA[(py - y) / self.m.escala][(px - x) / self.m.escala] { b'#' => 0, b'o' => 0xFF_FFFF, _ => continue };
                unsafe { self.video.add(py * self.por_linha + px).write_volatile(cor); }
            }
        }
    }

    fn move_seta(&mut self, para: Option<(usize, usize)>) {
        if para == self.seta { return; }
        if let Some((x, y)) = self.seta.take() {
            let (l, a) = self.lado_da_seta();
            self.copia(Area { x, y, l: l.min(self.m.larg - x), a: a.min(self.m.alt - y) });
        }
        self.seta = para;
        if let Some((x, y)) = para { self.desenha_seta(x, y); }
    }

    fn pula_linha(&mut self) {
        if self.y + 1 < self.m.linhas { self.y += 1; return; }
        let c = self.m.colunas;
        let onde = self.subiram % PASSADO * c;
        self.passado[onde..onde + c].copy_from_slice(&self.quer[..c]);
        self.subiram += 1;
        self.quer.copy_within(c.., 0);
        let ultima = self.quer.len() - c;
        self.quer[ultima..].fill(VAZIA);
    }

    // Desenha so as letras que mudaram
    fn mostra_texto(&mut self) {
        let colunas = self.m.colunas;
        for i in 0..self.quer.len() {
            let (linha, coluna) = (i / colunas, i % colunas);
            if self.qr.is_some_and(|(c, l)| coluna >= c && linha >= l) { continue; }
            let cel = if linha < self.recuo {
                self.passado[(self.subiram + linha - self.recuo) % PASSADO * colunas + coluna]
            } else {
                let linha = linha - self.recuo;
                Celula { cursor: !self.ansi.escondido && linha == self.y && coluna == self.x, ..self.quer[linha * colunas + coluna] }
            };
            if cel == self.mostra[i] { continue; }
            self.mostra[i] = cel;
            let (frente, fundo) = if cel.cursor { (FUNDO_JANELA, CLARO) } else { (cel.cor, cel.fundo) };
            let mut t = self.tela();
            let area = t.area_celula(coluna, linha, false);
            t.glifo(area.x, area.y, &Spleen.glifo(cel.letra), frente, fundo);
            self.copia(area);
        }
    }

    /// Mostra o endereco como QR code, no canto de baixo, sem mexer no texto que ha ali
    fn mostra_qr(&mut self, endereco: &[u8]) {
        const DIZ: &str = "Celular: aponte a camera";
        // O programa manda o mesmo endereco uma vez por linha, e de novo cada vez que se redesenha
        let soma = super::pacote::soma(endereco);
        if soma == self.do_qr { return; }
        let Some(q) = qr::Qr::faz(endereco) else { return };
        let letra = self.tela().area_celula(0, 0, false);
        let Some((ponto, colunas, linhas)) = (2..=6 * self.m.escala).rev().find_map(|p| {
            let lado = (q.lado + 8) * p;
            let (c, l) = (lado.div_ceil(letra.l).max(DIZ.len() + 2), lado.div_ceil(letra.a) + 1);
            (c <= self.m.colunas / 2 && l <= self.m.linhas * 2 / 3).then_some((p, c, l))
        }) else { return };
        self.larga_qr();
        let (coluna, linha) = (self.m.colunas - colunas, self.m.linhas - linhas);
        let mut t = self.tela();
        let a = t.area_celula(coluna, linha, false);
        let (l, alt) = (colunas * a.l, linhas * a.a);
        t.caixa(a.x, a.y, l, alt, 0xFF_FFFF);
        t.texto(&Spleen, a.x + (colunas - DIZ.len()) / 2 * a.l, a.y, DIZ, 0, 0xFF_FFFF);
        let (x0, y0) = (a.x + (l - q.lado * ponto) / 2, a.y + a.a + (alt - a.a - q.lado * ponto) / 2);
        for y in 0..q.lado { for x in 0..q.lado { if q.escuro(x, y) { t.caixa(x0 + x * ponto, y0 + y * ponto, ponto, ponto, 0); } } }
        self.copia(Area { x: a.x, y: a.y, l, a: alt });
        (self.qr, self.do_qr) = (Some((coluna, linha)), soma);
    }

    fn larga_qr(&mut self) -> bool {
        let Some((coluna, linha)) = self.qr.take() else { return false };
        self.do_qr = 0;
        for l in linha..self.m.linhas { self.mostra[l * self.m.colunas + coluna..(l + 1) * self.m.colunas].fill(Celula { letra: '\0', ..VAZIA }); }
        true
    }

    fn desenha_relogio(&mut self) -> Area {
        let (data, hora) = match relogio::le() {
            Some(h) => (format!("{:02}/{:02}/{}", h.dia, h.mes, h.ano), format!("{:02}:{:02}:{:02}", h.hora, h.minuto, h.segundo)),
            None => (String::from("--/--/----"), String::from("--:--:--")),
        };
        self.tela().relogio(&Spleen, &data, &hora)
    }
}
