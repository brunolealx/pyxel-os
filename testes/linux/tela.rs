// Um programa que manda na tela: cores, cursor, a outra tela, acentos. Ele pergunta onde o cursor parou, e confere.
use std::io::{Read, Write};

extern "C" { fn tcgetattr(fd: i32, p: *mut u32) -> i32; fn tcsetattr(fd: i32, o: i32, p: *const u32) -> i32; }

fn manda(s: &str) { let mut o = std::io::stdout(); o.write_all(s.as_bytes()).unwrap(); o.flush().unwrap(); }

fn resposta(fim: u8) -> String {
    let mut v = Vec::new();
    while v.last() != Some(&fim) {
        let mut b = [0];
        std::io::stdin().read_exact(&mut b).unwrap();
        v.push(b[0]);
    }
    String::from_utf8(v).unwrap()
}

fn onde(depois_de: &str, linha: usize, coluna: usize) {
    manda(depois_de);
    manda("\x1b[6n");
    assert_eq!(resposta(b'R'), format!("\x1b[{linha};{coluna}R"), "depois de {depois_de:?}");
}

fn main() {
    let mut antes = [0u32; 16];
    assert_eq!(unsafe { tcgetattr(0, antes.as_mut_ptr()) }, 0);
    let mut cru = antes;
    cru[3] &= !(1 | 2 | 8); // sem ISIG, ICANON e ECHO
    unsafe { tcsetattr(0, 0, cru.as_ptr()) };

    manda("\x1b[?1049h");
    onde("\x1b[2J\x1b[H", 1, 1);
    onde("abc", 1, 4);
    onde("ação ✓", 1, 10);
    onde("\u{301}", 1, 10); // um acento solto nao ocupa lugar
    onde("日本", 1, 14); // estas ocupam dois
    onde("\r\n", 2, 1);
    onde("\t\t", 2, 17);
    onde("\x1b[5;10H", 5, 10);
    onde("\x1b[2A\x1b[3C\x1b[1D", 3, 12);
    onde("\x1b[999;999H", 40, 122);
    onde("x", 40, 122); // so pula de linha com a proxima letra
    onde("y", 40, 2);
    onde("\x1b7\x1b[H\x1b8", 40, 2);
    onde("\x1b[3;6r", 1, 1);
    onde("\x1b[6;1H\n\n", 6, 1);
    onde("\x1b[r\x1b[10d\x1b[7G", 10, 7);
    // Uma letra partida ao meio, e lixo
    std::io::stdout().write_all(b"\xC3").unwrap();
    std::io::stdout().flush().unwrap();
    std::io::stdout().write_all(b"\xA7\xFF\x1b[999999999999;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;1z").unwrap();
    onde("", 10, 9);
    onde("\x1b]0;um titulo\x07\x1b]8;;http://a\x1b\\", 10, 9);
    manda("\x1b[c");
    assert!(resposta(b'c').starts_with("\x1b[?62"));

    manda("\x1b[2J\x1b[H\x1b[1mForte\x1b[0m \x1b[2mfraca\x1b[0m \x1b[7m ao contrário \x1b[0m\r\n");
    for i in 0..16 { manda(&format!("\x1b[48;5;{i}m  ")); }
    for i in 0..60 { manda(&format!("\x1b[48;2;{};{};200m ", i * 4, 255 - i * 4)); }
    manda("\x1b[0m\r\n\x1b[38;5;208m╭──────────────────────────╮\x1b[0m\r\n\x1b[38;5;208m│\x1b[0m ✻ Olá, Bruno! Tudo certo \x1b[38;5;208m│\x1b[0m\r\n\x1b[38;5;208m╰──────────────────────────╯\x1b[0m\r\n");
    manda("áéíóú âêô ãõ ç ÁÉÍÓÚ ÂÊÔ ÃÕ Ç º ª ° “aspas” … — ❯ ● ○ ✓ ✗ → ← ↑ ↓ ⎿ ▐▛███▜▌ ▝▜█████▛▘ ░▒▓ ⠋⠙⠹⠸\r\n┌─┬─┐ ╔═╦═╗\r\n├─┼─┤ ╠═╬═╣\r\n└─┴─┘ ╚═╩═╝\r\n");
    // Um endereco comprido demais para digitar no celular aparece tambem como QR code
    manda("\x1b]8;id=a;https://exemplo.teste/entrar?codigo=0123456789abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ\x1b\\https://exemplo.teste/entrar\x1b]8;;\x07\r\n");
    manda("\x1b[?25laperte enter");
    std::io::stdin().read_exact(&mut [0]).unwrap();
    manda("\x1b[?25h\x1b[?1049l");
    unsafe { tcsetattr(0, 0, antes.as_ptr()) };
    println!("tela do Linux certa");
}
