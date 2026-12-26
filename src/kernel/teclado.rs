// Teclado PS/2 (o dos notebooks quase sempre e), no padrao brasileiro ABNT2.
// So letras ASCII, como a fonte da tela: acentos saem soltos, e o c cedilha nao sai.
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

use super::portas::{manda, pega};

const DADO: u16 = 0x60;
const ESTADO: u16 = 0x64;
const CHEGOU: u8 = 1;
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
    // Teclado: com interrupcao, relogio ligado e codigos traduzidos. Mouse: sem interrupcao.
    let jeito = pega(DADO) & !0x12 | 0x41;
    ordem(ESTADO, 0x60);
    ordem(DADO, jeito);
    ordem(ESTADO, 0xAE);
    // Conjunto de codigos 2 (o controlador traduz para o 1), e comeca a mandar teclas
    for v in [0xF0, 0x02, 0xF4] {
        ordem(DADO, v);
        if espera(CHEGOU, CHEGOU) { pega(DADO); }
    }
    esvazia();
}

// Chamada na interrupcao
pub fn le() -> Option<u8> {
    if unsafe { pega(ESTADO) } & CHEGOU == 0 { return None; }
    let codigo = unsafe { pega(DADO) };
    if codigo == 0xE0 { ESPECIAL.store(true, Relaxed); return None; }
    let especial = ESPECIAL.swap(false, Relaxed);
    tecla(codigo & 0x7F, especial, codigo & 0x80 == 0)
}

/// A letra de uma tecla que desceu, pelo codigo do PS/2. None para tecla solta, de modo ou sem letra.
pub fn tecla(tecla: u8, especial: bool, desceu: bool) -> Option<u8> {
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
