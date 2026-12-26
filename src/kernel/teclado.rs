// Teclados PS/2 (o dos notebooks quase sempre e) e USB, no padrao brasileiro ABNT2.
// So letras ASCII, como a fonte da tela: acentos saem soltos, e o c cedilha nao sai.
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};

use super::interrupcoes::{agora, poe};
use super::mouse::Ps2;
use super::portas::{manda, pega};

const DADO: u16 = 0x60;
const ESTADO: u16 = 0x64;
const CHEGOU: u8 = 1;
const DO_MOUSE: u8 = 0x20;
const OCUPADO: u8 = 2;

const SHIFT_E: u8 = 1;
const SHIFT_D: u8 = 2;
const ALTGR: u8 = 4;
const CTRL_E: u8 = 8;
const CTRL_D: u8 = 16;
static SEGURAS: AtomicU8 = AtomicU8::new(0);
static MAIUSCULAS: AtomicBool = AtomicBool::new(false);
static ESPECIAL: AtomicBool = AtomicBool::new(false);

// As teclas que nao sao letras chegam ao terminal com estes numeros
pub const CIMA: u8 = 128;
pub const BAIXO: u8 = 129;
pub const ESQUERDA: u8 = 130;
pub const DIREITA: u8 = 131;
pub const COMECO: u8 = 132;
pub const FIM: u8 = 133;
pub const APAGA: u8 = 134;
pub const PAGINA_CIMA: u8 = 135;
pub const PAGINA_BAIXO: u8 = 136;
// O mouse usa a mesma fila
pub const RODA_CIMA: u8 = 137;
pub const RODA_BAIXO: u8 = 138;
pub const CLIQUE: u8 = 139;

// Posicao = codigo da tecla; zero = nada
const NORMAL: &[u8; 0x3A] = b"\0\x1b1234567890-=\x08\tqwertyuiop'[\r\0asdfghjkl\0~'\0]zxcvbnm,.;\0*\0 ";
const COM_SHIFT: &[u8; 0x3A] = b"\0\x1b!@#$%\0&*()_+\x08\tQWERTYUIOP`{\r\0ASDFGHJKL\0^\"\0}ZXCVBNM<>:\0*\0 ";
const NUMERICO: &[u8; 13] = b"789-456+1230,";

fn espera(bit: u8, valor: u8) -> bool {
    (0..100_000).any(|_| unsafe { pega(ESTADO) } & bit == valor)
}

unsafe fn ordem(porta: u16, v: u8) {
    espera(OCUPADO, 0);
    manda(porta, v);
}

unsafe fn esvazia() {
    for _ in 0..32 {
        if pega(ESTADO) & CHEGOU == 0 { break; }
        pega(DADO);
    }
}

/// # Safety
/// Com as interrupcoes desligadas.
pub unsafe fn liga() {
    if pega(ESTADO) == 0xFF { return; } // sem controlador PS/2
    ordem(ESTADO, 0xAD);
    ordem(ESTADO, 0xA7);
    esvazia();
    ordem(ESTADO, 0x20);
    if !espera(CHEGOU, CHEGOU) { return; }
    // Teclado: com interrupcao, relogio ligado e codigos traduzidos. Mouse: por enquanto sem interrupcao.
    let jeito = pega(DADO) & !0x12 | 0x41;
    ordem(ESTADO, 0x60);
    ordem(DADO, jeito);
    ordem(ESTADO, 0xAE);
    // Conjunto de codigos 2 (o controlador traduz para o 1), e comeca a mandar teclas
    for v in [0xF0, 0x02, 0xF4] {
        ordem(DADO, v);
        if espera(CHEGOU, CHEGOU) { pega(DADO); }
    }
    // O teclado fica quieto enquanto se conversa com o mouse
    ordem(ESTADO, 0xAD);
    ordem(ESTADO, 0xA8);
    esvazia();
    let mouse = liga_mouse();
    if let Some(m) = mouse { *addr_of_mut!(MOUSE) = Some(m); } else { ordem(ESTADO, 0xA7); }
    ordem(ESTADO, 0x60);
    ordem(DADO, if (*addr_of_mut!(MOUSE)).is_some() { jeito & !0x20 | 2 } else { jeito | 0x20 });
    ordem(ESTADO, 0xAE);
    esvazia();
}

static mut MOUSE: Option<Ps2> = None;

unsafe fn ao_mouse(v: u8) -> Option<()> {
    ordem(ESTADO, 0xD4);
    ordem(DADO, v);
    // 0xFA = entendi
    (espera(CHEGOU, CHEGOU) && pega(DADO) == 0xFA).then_some(())
}

unsafe fn liga_mouse() -> Option<Ps2> {
    ao_mouse(0xF6)?;
    // Estas tres velocidades seguidas, combinadas pela Microsoft, acordam a rodinha
    for v in [200, 100, 80] { ao_mouse(0xF3)?; ao_mouse(v)?; }
    ao_mouse(0xF2)?;
    let com_roda = espera(CHEGOU, CHEGOU) && pega(DADO) == 3;
    ao_mouse(0xF3)?;
    ao_mouse(100)?;
    ao_mouse(0xF4)?;
    Some(Ps2::novo(com_roda))
}

// Chamada nas interrupcoes do teclado e do mouse: os dois chegam pela mesma porta
pub fn le() -> Option<u8> {
    let estado = unsafe { pega(ESTADO) };
    if estado & CHEGOU == 0 { return None; }
    let codigo = unsafe { pega(DADO) };
    if estado & DO_MOUSE != 0 {
        if let Some(m) = unsafe { (*addr_of_mut!(MOUSE)).as_mut() } { m.chegou(codigo); }
        return None;
    }
    if codigo == 0xE0 { ESPECIAL.store(true, Relaxed); return None; }
    let especial = ESPECIAL.swap(false, Relaxed);
    evento(especial, codigo & 0x7F, codigo & 0x80 == 0)
}

// A letra de uma tecla, pelo codigo do PS/2, se ela tiver uma
fn evento(especial: bool, tecla: u8, desceu: bool) -> Option<u8> {
    let modo = match (especial, tecla) {
        (false, 0x2A) => SHIFT_E,
        (false, 0x36) => SHIFT_D,
        (true, 0x38) => ALTGR,
        (false, 0x1D) => CTRL_E,
        (true, 0x1D) => CTRL_D,
        _ => 0,
    };
    if modo != 0 {
        if desceu { SEGURAS.fetch_or(modo, Relaxed); } else { SEGURAS.fetch_and(!modo, Relaxed); }
        return None;
    }
    if !desceu { return None; }
    if especial {
        return match tecla { 0x1C => Some(b'\r'), 0x35 => Some(b'/'),
            0x48 => Some(CIMA), 0x50 => Some(BAIXO), 0x4B => Some(ESQUERDA), 0x4D => Some(DIREITA),
            0x47 => Some(COMECO), 0x4F => Some(FIM), 0x53 => Some(APAGA), 0x49 => Some(PAGINA_CIMA), 0x51 => Some(PAGINA_BAIXO),
            _ => None,
        };
    }
    if tecla == 0x3A { MAIUSCULAS.fetch_xor(true, Relaxed); return None; }
    let seguras = SEGURAS.load(Relaxed);
    if seguras & (CTRL_E | CTRL_D) != 0 {
        // Ctrl com uma letra: 1 para A, 2 para B...
        let l = *NORMAL.get(tecla as usize)?;
        return l.is_ascii_lowercase().then_some(l & 0x1F);
    }
    let shift = seguras & (SHIFT_E | SHIFT_D) != 0;
    let letra = match tecla {
        // Notebooks sem a tecla da barra usam AltGr com Q e W
        0x10 if seguras & ALTGR != 0 => b'/',
        0x11 if seguras & ALTGR != 0 => b'?',
        0x47..=0x53 => NUMERICO[tecla as usize - 0x47],
        0x56 => if shift { b'|' } else { b'\\' },
        0x73 => if shift { b'?' } else { b'/' },
        0x7E => b'.',
        t if (t as usize) < NORMAL.len() => if shift { COM_SHIFT[t as usize] } else { NORMAL[t as usize] },
        _ => 0,
    };
    let letra = if MAIUSCULAS.load(Relaxed) && letra.is_ascii_alphabetic() { letra ^ 0x20 } else { letra };
    (letra != 0).then_some(letra)
}

/// Pede ao controlador do teclado para reiniciar o computador
pub fn reinicia() { unsafe { ordem(ESTADO, 0xFE); } }

// Teclado USB: em vez de avisar cada tecla, ele manda a lista das que estao apertadas. Vira os
// mesmos codigos do PS/2. Quem repete a tecla segurada tambem e o kernel.
const SEM_LETRA: u8 = 0;
const E_ESPECIAL: u8 = 0x80;
const PRIMEIRA: u8 = 4;
const DO_USB: [u8; 0x61] = [
    0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, // A a M
    0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C, // N a Z
    0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, // 1 a 0
    0x1C, 0x01, 0x0E, 0x0F, 0x39, 0x0C, 0x0D, 0x1A, 0x1B, 0x2B, 0x2B, 0x27, 0x28, 0x29, 0x33, 0x34, 0x35, 0x3A,
    0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x57, 0x58, 0, 0x46, 0, // F1 a F12, e as tres do lado
    E_ESPECIAL | 0x52, E_ESPECIAL | 0x47, E_ESPECIAL | 0x49, E_ESPECIAL | 0x53, E_ESPECIAL | 0x4F, E_ESPECIAL | 0x51, // Insert, Home, Page Up, Delete, End, Page Down
    E_ESPECIAL | 0x4D, E_ESPECIAL | 0x4B, E_ESPECIAL | 0x50, E_ESPECIAL | 0x48, 0x45, // setas e Num Lock
    E_ESPECIAL | 0x35, 0x37, 0x4A, 0x4E, E_ESPECIAL | 0x1C, 0x4F, 0x50, 0x51, 0x4B, 0x4C, 0x4D, 0x47, 0x48, 0x49, 0x52, 0x53, 0x56,
];
// Ctrl, Shift, Alt e Windows da esquerda, e depois os da direita
const DE_MODO: [u8; 8] = [0x1D, 0x2A, 0, 0, E_ESPECIAL | 0x1D, 0x36, E_ESPECIAL | 0x38, 0];

const ATE_REPETIR: u64 = 500;
const ENTRE_REPETIDAS: u64 = 33;
static SEGURADA: AtomicU8 = AtomicU8::new(0);
static LETRA: AtomicU8 = AtomicU8::new(0);
static QUANDO: AtomicU64 = AtomicU64::new(0);

fn do_usb(tecla: u8) -> u8 {
    match tecla {
        0x85 => 0x7E, // o ponto do numerico
        0x87 => 0x73, // a barra do ABNT2
        t => t.checked_sub(PRIMEIRA).and_then(|i| DO_USB.get(i as usize)).copied().unwrap_or(SEM_LETRA),
    }
}

fn evento_usb(codigo: u8, desceu: bool) -> Option<u8> {
    if codigo == SEM_LETRA { return None; }
    evento(codigo & E_ESPECIAL != 0, codigo & !E_ESPECIAL, desceu)
}

/// O que um teclado USB disse por ultimo
#[derive(Default)]
pub struct Usb { modos: u8, teclas: [u8; 6] }

impl Usb {
    /// Chegou uma lista nova. Com as interrupcoes desligadas.
    pub fn chegou(&mut self, dados: &[u8]) {
        let Some(&[modos, _, ref teclas @ ..]) = dados.first_chunk::<8>() else { return };
        // Teclas demais juntas: ele nao sabe dizer quais
        if teclas.contains(&1) { return; }
        for (i, &c) in DE_MODO.iter().enumerate() {
            if (modos ^ self.modos) >> i & 1 != 0 { evento_usb(c, modos >> i & 1 != 0); }
        }
        for &t in self.teclas.iter().filter(|t| !teclas.contains(t)) {
            evento_usb(do_usb(t), false);
            if SEGURADA.load(Relaxed) == t { SEGURADA.store(0, Relaxed); }
        }
        for &t in teclas.iter().filter(|t| !self.teclas.contains(t)) {
            let Some(l) = evento_usb(do_usb(t), true) else { continue };
            poe(l);
            LETRA.store(l, Relaxed);
            QUANDO.store(agora() + ATE_REPETIR, Relaxed);
            SEGURADA.store(t, Relaxed);
        }
        (self.modos, self.teclas) = (modos, *teclas);
    }

    /// O teclado saiu: nada pode ficar apertado
    pub fn solta_tudo(&self) { Usb { modos: self.modos, teclas: self.teclas }.chegou(&[0; 8]); }
}

/// Repete a tecla USB segurada. Chamada pelo timer.
pub fn repete() {
    if SEGURADA.load(Relaxed) == 0 { return; }
    let agora = agora();
    if agora >= QUANDO.load(Relaxed) {
        poe(LETRA.load(Relaxed));
        QUANDO.store(agora + ENTRE_REPETIDAS, Relaxed);
    }
}
