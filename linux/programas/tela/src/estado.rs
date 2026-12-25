//! Passa o conteudo do terminal de uma tela para a proxima, quando a tela e trocada com o
//! Pyxel ligado. O formato e o proprio texto com codigos de terminal, que qualquer versao entende.
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Color;
use std::fmt::Write;

const MODOS: [(TermMode, &str); 10] = [
    (TermMode::APP_CURSOR, "?1"), (TermMode::ORIGIN, "?6"), (TermMode::MOUSE_REPORT_CLICK, "?1000"),
    (TermMode::MOUSE_DRAG, "?1002"), (TermMode::MOUSE_MOTION, "?1003"), (TermMode::FOCUS_IN_OUT, "?1004"),
    (TermMode::SGR_MOUSE, "?1006"), (TermMode::BRACKETED_PASTE, "?2004"), (TermMode::INSERT, "4"),
    (TermMode::LINE_FEED_NEW_LINE, "20"),
];

pub fn guarda<T: EventListener>(term: &mut Term<T>) -> String {
    let modo = *term.mode();
    let mut s = String::new();
    if modo.contains(TermMode::ALT_SCREEN) {
        let programa = conteudo(term);
        term.swap_alt();
        s = conteudo(term) + "\x1b[?1049h\x1b[H" + &programa;
    } else {
        s += &conteudo(term);
    }
    for (m, codigo) in MODOS {
        if modo.contains(m) { let _ = write!(s, "\x1b[{codigo}h"); }
    }
    if modo.contains(TermMode::APP_KEYPAD) { s += "\x1b="; }
    if !modo.contains(TermMode::SHOW_CURSOR) { s += "\x1b[?25l"; }
    if !modo.contains(TermMode::LINE_WRAP) { s += "\x1b[?7l"; }
    s
}

fn conteudo<T: EventListener>(term: &Term<T>) -> String {
    let g = term.grid();
    let mut s = String::new();
    let vazia = Cell::default();
    let mut estilo = estilo_de(&vazia);
    let (primeira, ultima) = (g.topmost_line().0, g.bottommost_line().0);
    for l in primeira..=ultima {
        let linha = &g[Line(l)];
        let continua = linha[Column(g.columns() - 1)].flags.contains(Flags::WRAPLINE);
        let fim = if continua { g.columns() } else {
            (0..g.columns()).rev().find(|c| linha[Column(*c)] != vazia).map_or(0, |c| c + 1)
        };
        for c in 0..fim {
            let cel = &linha[Column(c)];
            if cel.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
            let novo = estilo_de(cel);
            if novo != estilo { s += &novo; estilo = novo; }
            s.push(if cel.c.is_control() { ' ' } else { cel.c });
            s.extend(cel.zerowidth().into_iter().flatten());
        }
        // O fim da linha nao pode herdar um fundo colorido
        if !continua && l != ultima { s += "\x1b[m\r\n"; estilo = estilo_de(&vazia); }
    }
    let p = g.cursor.point;
    let _ = write!(s, "\x1b[{};{}H{}", p.line.0 + 1, p.column.0 + 1, estilo_de(&g.cursor.template));
    s
}

fn estilo_de(c: &Cell) -> String {
    let mut s = String::from("\x1b[0");
    for (f, n) in [(Flags::BOLD, 1), (Flags::DIM, 2), (Flags::ITALIC, 3), (Flags::UNDERLINE, 4),
                   (Flags::INVERSE, 7), (Flags::HIDDEN, 8), (Flags::STRIKEOUT, 9)] {
        if c.flags.contains(f) { let _ = write!(s, ";{n}"); }
    }
    s += &cor(c.fg, 30);
    s += &cor(c.bg, 40);
    s + "m"
}

fn cor(c: Color, base: usize) -> String {
    match c {
        Color::Named(n) if (n as usize) < 8 => format!(";{}", base + n as usize),
        Color::Named(n) if (n as usize) < 16 => format!(";{}", base + 60 + n as usize - 8),
        Color::Named(_) => String::new(), // a cor normal
        Color::Indexed(i) => format!(";{};5;{i}", base + 8),
        Color::Spec(r) => format!(";{};2;{};{};{}", base + 8, r.r, r.g, r.b),
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    struct T;
    impl Dimensions for T {
        fn total_lines(&self) -> usize { 5 }
        fn screen_lines(&self) -> usize { 5 }
        fn columns(&self) -> usize { 12 }
    }

    fn novo(texto: &str) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &T, VoidListener);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut t, texto.as_bytes());
        t
    }

    fn igual(texto: &str) {
        let mut a = novo(texto);
        let modo = *a.mode();
        let mut b = novo(&guarda(&mut novo(texto)));
        assert_eq!(*b.mode(), modo);
        for volta in 0..2 {
            assert_eq!(a.grid().cursor.point, b.grid().cursor.point, "{texto:?}");
            assert_eq!(a.grid().topmost_line(), b.grid().topmost_line());
            for l in a.grid().topmost_line().0..5 {
                for c in 0..12 {
                    assert_eq!(a.grid()[Line(l)][Column(c)], b.grid()[Line(l)][Column(c)], "{texto:?} volta {volta} em {l},{c}");
                }
            }
            if !modo.contains(TermMode::ALT_SCREEN) { break; }
            a.swap_alt();
            b.swap_alt();
        }
    }

    #[test]
    fn a_proxima_tela_mostra_o_mesmo() {
        igual("oi\r\npyxel> ");
        igual("1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n\x1b[2;3H");
        igual("uma linha maior do que a tela\r\nfim");
        igual("\x1b[1;31mvermelho\x1b[0m \x1b[48;5;24mfundo\x1b[K\x1b[m\r\n\x1b[38;2;1;2;3;4mc\x1b[m\x1b[95mo");
        igual("ação 漢字 e\u{301} 12345漢");
        igual("shell\r\n\x1b[?1049h\x1b[?25l\x1b[?2004h\x1b[?1hprograma\x1b[4;4H");
    }
}
