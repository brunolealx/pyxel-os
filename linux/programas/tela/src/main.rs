//! Tela do Pyxel na base Linux: a cara vem do `pyxel-nucleo`, e aqui ela ganha
//! um terminal de verdade dentro da janela.
//!
//! - `janela`: a tela de verdade, aberta pelo `pyxel-guarda`, que e o dono do terminal;
//! - `abertura`: a animacao do boot;
//! - `testa`: desenha tudo na memoria e sai, para o `aplicar` conferir uma versao nova.
mod estado;
mod fonte;
mod linux;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use fonte::Letras;
use linux::{Console, Pty, Video};
use pyxel_nucleo::{Area, Fonte, Medidas, Tela, CLARO, FUNDO_JANELA};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const PASTA_FONTES: &str = "/usr/share/pyxel/fontes";
const F11: &[u8] = b"\x1b[23~";
const CORES: [u32; 16] = [
    0x1E293B, 0xF87171, 0x4ADE80, 0xFACC15, 0x60A5FA, 0xC084FC, 0x67E8F9, 0xCBD5E1,
    0x64748B, 0xFCA5A5, 0x86EFAC, 0xFDE047, 0x93C5FD, 0xD8B4FE, 0xA5F3FC, CLARO,
];

struct Avisos(Sender<Event>);
impl EventListener for Avisos {
    fn send_event(&self, e: Event) { let _ = self.0.send(e); }
}

struct Tamanho(usize, usize);
impl Dimensions for Tamanho {
    fn total_lines(&self) -> usize { self.1 }
    fn screen_lines(&self) -> usize { self.1 }
    fn columns(&self) -> usize { self.0 }
}

#[derive(Clone, Copy, PartialEq)]
struct Celula { letra: char, frente: u32, fundo: u32, risco: u8, largo: bool }
const APAGADA: Celula = Celula { letra: '\0', frente: 0, fundo: 0, risco: 0, largo: false };

/// O `pyxel-guarda` abre outro shell quando a tela sai com este codigo.
const SHELL_ACABOU: i32 = 10;

fn main() {
    let r = match std::env::args().nth(1).as_deref() {
        Some("abertura") => { abertura(); Ok(()) }
        Some("janela") => roda(),
        Some("testa") => testa(),
        _ => Err(std::io::Error::other("use janela, abertura ou testa")),
    };
    if let Err(e) = r {
        eprintln!("Tela do Pyxel: {e}");
        std::process::exit(1);
    }
}

fn testa() -> std::io::Result<()> {
    for (larg, alt) in [(1024, 768), (1920, 1080), (3840, 2160)] {
        let mut video = Video::de_teste(larg, alt);
        let (pty, _outro_lado) = Pty::de_teste()?;
        let mut app = App::novo(&video, Letras::carrega(PASTA_FONTES), pty)?;
        app.leitor.advance(&mut app.term, "pyxel> \x1b[1;32mação\x1b[m 漢字 ─│ \x1b[7mfim".as_bytes());
        app.desenha_tudo(&mut video);
        app.tecla(F11);
        app.desenha_tudo(&mut video);
        let texto = estado::guarda(&mut app.term);
        if !texto.contains("ação") { return Err(std::io::Error::other("o terminal perdeu o texto")); }
    }
    println!("ok");
    Ok(())
}

/// Mostra que o sistema esta ligando, ate alguem mandar parar. A placa de video pode
/// trocar de driver no meio do caminho.
fn abertura() {
    linux::prepara_sinais();
    let letras = Letras::basica(PASTA_FONTES);
    let mut video: Option<Video> = None;
    let mut pixels = Vec::new();
    // Se a tela do Pyxel nunca vier, nao fica para sempre por cima de uma mensagem de erro.
    for volta in 0..1200 {
        if linux::deve_sair() {
            break;
        }
        let novo = video.as_ref().is_none_or(Video::trocou);
        if novo {
            video = Video::abre().ok();
        }
        if let Some(v) = video.as_mut().filter(|_| novo || volta % 4 == 0) {
            if let Some(m) = medidas(v, false) {
                pixels.resize(m.larg * m.alt, 0);
                Tela { pixels: &mut pixels, m }.abrindo(&letras, volta / 4);
                v.mostra(&pixels, Area { x: 0, y: 0, l: m.larg, a: m.alt });
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn roda() -> std::io::Result<()> {
    linux::prepara_sinais();
    let pty = Pty { mestre: linux::recebido("PYXEL_TERMINAL")? };
    let mut passagem = File::from(linux::recebido("PYXEL_ESTADO")?);
    let vida = linux::recebido("PYXEL_VIDA")?;
    let mut video = abre_video()?;
    let letras = Letras::carrega(PASTA_FONTES);
    let console = Console::assume()?;
    let mut app = App::novo(&video, letras, pty)?;
    app.continua(&mut passagem)?;
    if std::env::var_os("PYXEL_REFAZ").is_some() {
        // A tela de antes caiu: mudar o tamanho faz os programas se desenharem de novo
        app.pty.redimensiona(app.m.colunas - 1, app.m.linhas);
        std::thread::sleep(Duration::from_millis(100));
        app.pty.redimensiona(app.m.colunas, app.m.linhas);
    }
    app.desenha_tudo(&mut video);

    let mut visivel = true;
    let mut segundo = Instant::now();
    let mut entrada = [0u8; 4096];
    let mut saida = vec![0u8; 65536];
    while !linux::deve_sair() {
        let (teclado, le, _) = linux::espera(app.pty.mestre.as_raw_fd(), !app.pendente.is_empty(), 100);
        if teclado {
            match linux::le(0, &mut entrada) {
                Ok(0) => break,
                Ok(n) => if app.tecla(&entrada[..n]) { app.desenha_tudo(&mut video) },
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
        }
        if le && !app.le_terminal(&mut saida) {
            std::process::exit(SHELL_ACABOU);
        }
        app.responde();
        app.envia();

        let agora = Instant::now();
        let passou = agora - segundo >= Duration::from_millis(500);
        if passou {
            segundo = agora;
            let _ = linux::escreve(vida.as_raw_fd(), b".");
            if video.trocou() {
                if let Ok(novo) = Video::abre() {
                    video = novo;
                    app.mede(&video);
                    app.desenha_tudo(&mut video);
                }
            }
        }
        let antes = std::mem::replace(&mut visivel, console.visivel());
        if !visivel {
            continue;
        }
        if !antes {
            app.desenha_tudo(&mut video);
        }
        app.desenha_texto(&mut video);
        if passou {
            app.desenha_barra(&mut video);
        }
    }
    app.guarda(&mut passagem)
}

/// O driver da placa pode levar alguns segundos para aparecer.
fn abre_video() -> std::io::Result<Video> {
    let mut resultado = Video::abre();
    for _ in 0..50 {
        if resultado.is_ok() { break; }
        std::thread::sleep(Duration::from_millis(200));
        resultado = Video::abre();
    }
    resultado
}

struct App {
    letras: Letras,
    pixels: Vec<u32>,
    m: Medidas,
    ampliada: bool,
    term: Term<Avisos>,
    leitor: Processor,
    avisos: Receiver<Event>,
    pty: Pty,
    pendente: Vec<u8>,
    mostra: Vec<Celula>,
    inicio: Instant,
    piscando: bool,
}

fn medidas(v: &Video, ampliada: bool) -> Option<Medidas> {
    let e = Medidas::escala_natural(v.larg);
    ampliada.then(|| Medidas::novas(v.larg, v.alt, e + 1)).flatten().or_else(|| Medidas::novas(v.larg, v.alt, e))
}

impl App {
    fn novo(v: &Video, letras: Letras, pty: Pty) -> std::io::Result<Self> {
        let m = medidas(v, false).ok_or_else(|| std::io::Error::other("tela pequena demais"))?;
        let (envia, avisos) = channel();
        let term = Term::new(Config::default(), &Tamanho(m.colunas, m.linhas), Avisos(envia));
        pty.redimensiona(m.colunas, m.linhas);
        Ok(App {
            letras, pixels: vec![0; v.larg * v.alt], m, ampliada: false, term,
            leitor: Processor::new(), avisos, pty,
            pendente: Vec::new(), mostra: Vec::new(), inicio: Instant::now(), piscando: false,
        })
    }

    /// Deixa para a proxima tela a letra (normal ou ampliada) e o que o terminal mostra.
    fn guarda(&mut self, f: &mut File) -> std::io::Result<()> {
        f.set_len(0)?;
        f.rewind()?;
        f.write_all(if self.ampliada { b"A" } else { b"N" })?;
        f.write_all(estado::guarda(&mut self.term).as_bytes())
    }

    /// Continua de onde a tela anterior parou.
    fn continua(&mut self, f: &mut File) -> std::io::Result<()> {
        let mut dados = Vec::new();
        f.rewind()?;
        f.read_to_end(&mut dados)?;
        if let Some((letra, texto)) = dados.split_first() {
            if *letra == b'A' { self.tecla(F11); }
            self.leitor.advance(&mut self.term, texto);
        }
        Ok(())
    }

    fn mede(&mut self, v: &Video) {
        if let Some(m) = medidas(v, self.ampliada) {
            self.m = m;
            self.pixels = vec![0; v.larg * v.alt];
            self.term.resize(Tamanho(m.colunas, m.linhas));
            self.pty.redimensiona(m.colunas, m.linhas);
        }
    }

    /// Devolve true quando a tela inteira precisa ser refeita.
    fn tecla(&mut self, dados: &[u8]) -> bool {
        if dados == F11 {
            self.ampliada = !self.ampliada;
            let e = Medidas::escala_natural(self.m.larg) + self.ampliada as usize;
            if let Some(m) = Medidas::novas(self.m.larg, self.m.alt, e) {
                self.m = m;
                self.term.resize(Tamanho(m.colunas, m.linhas));
                self.pty.redimensiona(m.colunas, m.linhas);
                return true;
            }
            self.ampliada = false;
            return false;
        }
        let modo = *self.term.mode();
        if !modo.contains(TermMode::ALT_SCREEN) {
            match dados {
                b"\x1b[5~" => { self.term.scroll_display(Scroll::PageUp); return false; }
                b"\x1b[6~" => { self.term.scroll_display(Scroll::PageDown); return false; }
                _ => self.term.scroll_display(Scroll::Bottom),
            }
        }
        self.pendente.extend(traduz(dados, modo.contains(TermMode::APP_CURSOR)));
        false
    }

    /// Devolve false quando o shell terminou.
    fn le_terminal(&mut self, buf: &mut [u8]) -> bool {
        // Limite por volta, para o teclado e o relogio nao esperarem uma saida enorme.
        for _ in 0..16 {
            match linux::le(self.pty.mestre.as_raw_fd(), buf) {
                Ok(n) if n > 0 => self.leitor.advance(&mut self.term, &buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => break,
                _ => return false,
            }
        }
        true
    }

    /// Respostas que os programas pedem ao terminal, como posicao do cursor e cores.
    fn responde(&mut self) {
        while let Ok(e) = self.avisos.try_recv() {
            let texto = match e {
                Event::PtyWrite(t) => t,
                Event::ColorRequest(i, formata) => {
                    let c = cor_indice(i);
                    formata(Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 })
                }
                Event::TextAreaSizeRequest(formata) => formata(WindowSize {
                    num_lines: self.m.linhas as u16, num_cols: self.m.colunas as u16,
                    cell_width: 8 * self.m.escala as u16, cell_height: 16 * self.m.escala as u16,
                }),
                _ => continue,
            };
            self.pendente.extend(texto.into_bytes());
        }
    }

    fn envia(&mut self) {
        if !self.pendente.is_empty() {
            if let Ok(n) = linux::escreve(self.pty.mestre.as_raw_fd(), &self.pendente) {
                self.pendente.drain(..n);
            }
        }
    }

    fn desenha_tudo(&mut self, v: &mut Video) {
        Tela { pixels: &mut self.pixels, m: self.m }.moldura(&self.letras, "Terminal");
        self.mostra = vec![APAGADA; self.m.colunas * self.m.linhas];
        self.piscando = false;
        v.mostra(&self.pixels, Area { x: 0, y: 0, l: self.m.larg, a: self.m.alt });
        self.desenha_texto(v);
        self.desenha_barra(v);
    }

    fn desenha_barra(&mut self, v: &mut Video) {
        let mut t = Tela { pixels: &mut self.pixels, m: self.m };
        let (data, hora) = linux::agora();
        let a = t.relogio(&self.letras, &data, &hora);
        // Uma piscada a cada 4 segundos
        let piscando = self.inicio.elapsed().as_millis() % 4000 >= 3500;
        let olhos = if piscando != self.piscando { t.olhos(piscando) } else { Area::default() };
        self.piscando = piscando;
        v.mostra(&self.pixels, a);
        v.mostra(&self.pixels, olhos);
    }

    /// Desenha so as posicoes que mudaram.
    fn desenha_texto(&mut self, v: &mut Video) {
        let (colunas, linhas) = (self.m.colunas, self.m.linhas);
        let mut quer = vec![Celula { letra: ' ', frente: CLARO, fundo: FUNDO_JANELA, risco: 0, largo: false }; colunas * linhas];
        let conteudo = self.term.renderable_content();
        let rolado = conteudo.display_offset as i32;
        let cursor = (conteudo.cursor.shape != CursorShape::Hidden)
            .then_some((conteudo.cursor.point.line.0 + rolado, conteudo.cursor.point.column.0));
        for c in conteudo.display_iter {
            let (l, col) = (c.point.line.0 + rolado, c.point.column.0);
            if l < 0 || l as usize >= linhas || col >= colunas {
                continue;
            }
            let i = l as usize * colunas + col;
            if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                quer[i] = APAGADA;
                continue;
            }
            let (mut frente, mut fundo) = (cor(c.fg), cor(c.bg));
            if c.flags.contains(Flags::BOLD) {
                if let Color::Named(n) = c.fg { frente = cor(Color::Named(n.to_bright())); }
            }
            if c.flags.contains(Flags::DIM) { frente = mistura(frente, fundo); }
            if c.flags.contains(Flags::INVERSE) { std::mem::swap(&mut frente, &mut fundo); }
            if c.flags.contains(Flags::HIDDEN) { frente = fundo; }
            if cursor == Some((l, col)) { (frente, fundo) = (FUNDO_JANELA, CLARO); }
            quer[i] = Celula {
                letra: if c.c == '\t' { ' ' } else { c.c }, frente, fundo,
                risco: c.flags.intersects(Flags::ALL_UNDERLINES) as u8 | (c.flags.contains(Flags::STRIKEOUT) as u8) << 1,
                largo: c.flags.contains(Flags::WIDE_CHAR) && col + 1 < colunas,
            };
        }
        let mut t = Tela { pixels: &mut self.pixels, m: self.m };
        let e = self.m.escala;
        for l in 0..linhas {
            for c in 0..colunas {
                let i = l * colunas + c;
                let cel = quer[i];
                if cel == self.mostra[i] {
                    continue;
                }
                self.mostra[i] = cel;
                if cel == APAGADA {
                    continue; // metade direita de uma letra larga
                }
                let a = t.area_celula(c, l, cel.largo);
                // A letra larga pinta as duas metades, entao a direita precisa ser refeita se mudar.
                if cel.largo { self.mostra[i + 1] = APAGADA; }
                t.caixa(a.x, a.y, a.l, a.a, cel.fundo);
                let mut g = self.letras.glifo(cel.letra);
                if g.largo && !cel.largo {
                    g = estreita(g);
                }
                t.glifo(a.x, a.y, &g, cel.frente, cel.fundo);
                if cel.risco & 1 != 0 { t.caixa(a.x, a.y + 14 * e, a.l, e, cel.frente); }
                if cel.risco & 2 != 0 { t.caixa(a.x, a.y + 8 * e, a.l, e, cel.frente); }
                v.mostra(t.pixels, a);
            }
        }
    }
}

/// O Unifont desenha alguns simbolos com o dobro da largura que o terminal reserva.
fn estreita(mut g: pyxel_nucleo::Glifo) -> pyxel_nucleo::Glifo {
    for l in g.linhas.iter_mut() {
        *l = (0..8).fold(0, |n, i| n | (((*l >> (14 - 2 * i)) & 3 != 0) as u16) << (15 - i));
    }
    g.largo = false;
    g
}

/// Do teclado do console do Linux para o que um terminal xterm manda.
fn traduz(dados: &[u8], setas_de_app: bool) -> Vec<u8> {
    match dados {
        [0x1b, b'[', b'[', f @ b'A'..=b'D'] => vec![0x1b, b'O', f - b'A' + b'P'],
        b"\x1b[[E" => b"\x1b[15~".to_vec(),
        b"\x1b\t" => b"\x1b[Z".to_vec(), // Shift+Tab
        [0x1b, b'[', s @ b'A'..=b'D'] if setas_de_app => vec![0x1b, b'O', *s],
        _ => dados.to_vec(),
    }
}

fn mistura(a: u32, b: u32) -> u32 {
    [16, 8, 0].iter().fold(0, |n, d| n | ((a >> d & 0xFF) * 2 + (b >> d & 0xFF)) / 3 << d)
}

fn cor(c: Color) -> u32 {
    match c {
        Color::Spec(r) => (r.r as u32) << 16 | (r.g as u32) << 8 | r.b as u32,
        Color::Indexed(i) => cor_indice(i as usize),
        Color::Named(n) => cor_indice(n as usize),
    }
}

fn cor_indice(i: usize) -> u32 {
    const NIVEIS: [u32; 6] = [0, 95, 135, 175, 215, 255];
    match i {
        0..=15 => CORES[i],
        16..=231 => {
            let i = i - 16;
            NIVEIS[i / 36] << 16 | NIVEIS[i / 6 % 6] << 8 | NIVEIS[i % 6]
        }
        232..=255 => (8 + 10 * (i as u32 - 232)) * 0x010101,
        i if i == NamedColor::Background as usize => FUNDO_JANELA,
        i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) =>
            mistura(CORES[i - NamedColor::DimBlack as usize], FUNDO_JANELA),
        i if i == NamedColor::DimForeground as usize => mistura(CLARO, FUNDO_JANELA),
        _ => CLARO,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn teclas() {
        assert_eq!(traduz(b"\x1b\t", false), b"\x1b[Z");
        assert_eq!(traduz(b"\x1b[[B", false), b"\x1bOQ");
        assert_eq!(traduz(b"\x1b[A", true), b"\x1bOA");
        assert_eq!(traduz("ç".as_bytes(), true), "ç".as_bytes());
    }

    #[test]
    fn cores() {
        assert_eq!(cor_indice(16), 0);
        assert_eq!(cor_indice(231), 0xFFFFFF);
        assert_eq!(cor(Color::Named(NamedColor::Background)), FUNDO_JANELA);
        assert_eq!(mistura(0x303030, 0), 0x202020);
    }
}
