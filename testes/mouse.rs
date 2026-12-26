// Prova o leitor de mouses fora do kernel: descricoes de verdade, estragadas e ao acaso. `testes/kernel.py` compila e roda.
extern crate alloc;
#[allow(dead_code)]
#[path = "../src/kernel/mouse.rs"]
mod mouse;
mod interrupcoes {
    pub fn agora() -> u64 { 0 }
    pub fn poe(l: u8) { FILA.lock().unwrap().push(l); }
    pub static FILA: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
}
mod janela { pub fn aberta() -> bool { true } }
mod tarefas { pub fn terminal_na_frente() -> bool { true } }
mod teclado { pub const CLIQUE: u8 = 139; pub const RODA_BAIXO: u8 = 138; pub const RODA_CIMA: u8 = 137; }
use mouse::{onde, tela, Formato, Ps2, Usb};

// Um receptor sem fio: relato 2, 16 botoes, x e y de 12 bits, rodinha de 8
const RECEPTOR: &[u8] = &[5, 1, 9, 2, 0xA1, 1, 0x85, 2, 9, 1, 0xA1, 0, 5, 9, 0x19, 1, 0x29, 0x10, 0x15, 0, 0x25, 1, 0x95, 0x10, 0x75, 1, 0x81, 2,
    5, 1, 0x16, 1, 0xF8, 0x26, 0xFF, 7, 0x75, 12, 0x95, 2, 9, 0x30, 9, 0x31, 0x81, 6, 0x15, 0x81, 0x25, 0x7F, 0x75, 8, 0x95, 1, 9, 0x38, 0x81, 6, 5, 12, 10, 0x38, 2, 0x95, 1, 0x81, 6, 0xC0, 0xC0];
// O comum, de 4 bytes, com os 5 bits que sobram depois dos botoes
const COMUM: &[u8] = &[5, 1, 9, 2, 0xA1, 1, 9, 1, 0xA1, 0, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x95, 3, 0x75, 1, 0x81, 2, 0x95, 1, 0x75, 5, 0x81, 3,
    5, 1, 9, 0x30, 9, 0x31, 9, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 8, 0x95, 3, 0x81, 6, 0xC0, 0xC0];
// Teclas de som, e um controle de jogo com x, y e botoes: nenhum e mouse
const SOM: &[u8] = &[5, 12, 9, 1, 0xA1, 1, 0x15, 0, 0x26, 0xFF, 3, 0x19, 0, 0x2A, 0xFF, 3, 0x75, 16, 0x95, 1, 0x81, 0, 0xC0];
const JOGO: &[u8] = &[5, 1, 9, 5, 0xA1, 1, 9, 0x30, 9, 0x31, 0x15, 0, 0x26, 0xFF, 0, 0x75, 8, 0x95, 2, 0x81, 2, 5, 9, 0x19, 1, 0x29, 8, 0x25, 1, 0x75, 1, 0x95, 8, 0x81, 2, 0xC0];

fn letras() -> Vec<u8> { std::mem::take(&mut interrupcoes::FILA.lock().unwrap()) }

fn main() {
    tela(1000, 800, 1);
    let mut m = Usb::novo(Formato::novo(RECEPTOR).unwrap());
    // x = -5, y = 300, aperta, rodinha para baixo
    m.chegou(&[2, 1, 0, 0xFB, 0xCF, 0x12, 0xFF, 0]);
    assert_eq!(onde(), Some((495, 700)));
    assert_eq!(letras(), [139, 138]);
    m.chegou(&[2, 1, 0, 0, 0, 0, 0, 0]); // continua apertado
    m.chegou(&[3, 0, 0, 9, 9, 9, 9, 9]); // de outra parte
    m.chegou(&[2, 0]); // curto demais
    assert_eq!((onde(), letras()), (Some((495, 700)), vec![]));
    let mut m = Usb::novo(Formato::novo(COMUM).unwrap());
    m.chegou(&[1, 5, 0x9C, 1]);
    assert_eq!((onde(), letras()), (Some((500, 600)), vec![139, 137]));
    let mut m = Usb::novo(Formato::SIMPLES);
    m.chegou(&[0, 0, 0]);
    m.chegou(&[1, 0xF6, 0]);
    assert_eq!((onde(), letras()), (Some((490, 600)), vec![139]));
    assert!(Formato::novo(SOM).is_none() && Formato::novo(JOGO).is_none() && Formato::novo(&[]).is_none());
    // PS/2: lixo antes, depois x = -10 e y = 20 para cima, e a rodinha
    let mut p = Ps2::novo(true);
    for b in [0, 0, 0x18, 0xF6, 20, 0xFF] { p.chegou(b); }
    assert_eq!((onde(), letras()), (Some((480, 580)), vec![137]));

    let mut n = 88172645463325252u64;
    let mut acaso = move || { n ^= n << 13; n ^= n >> 7; n ^= n << 17; n };
    let mut serviram = 0;
    for i in 0..400_000 {
        let mut d = [RECEPTOR, COMUM, JOGO][i % 3].to_vec();
        if i % 5 == 0 { d = (0..acaso() % 200).map(|_| acaso() as u8).collect(); }
        for _ in 0..acaso() % 6 { if !d.is_empty() { let k = acaso() as usize % d.len(); d[k] = acaso() as u8; } }
        d.truncate(acaso() as usize % 400);
        let Some(f) = Formato::novo(&d) else { continue };
        serviram += 1;
        let mut m = Usb::novo(f);
        for _ in 0..4 { m.chegou(&(0..acaso() % 65).map(|_| acaso() as u8).collect::<Vec<_>>()); }
        assert!(onde().is_some_and(|(x, y)| x < 1000 && y < 800));
        letras();
    }
    println!("mouse certo, {serviram} formatos ao acaso");
}
