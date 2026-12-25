//! Spleen para o alfabeto e os desenhos de caixa; Unifont para todo o resto.
use pyxel_nucleo::{Fonte, Glifo};
use std::collections::HashMap;

pub struct Letras(HashMap<char, Glifo>);

const FALTA: Glifo = Glifo {
    linhas: [0, 0, 0x7E00, 0x4200, 0x4200, 0x4200, 0x4200, 0x4200, 0x4200, 0x4200, 0x4200, 0x7E00, 0, 0, 0, 0],
    largo: false,
};

impl Fonte for Letras {
    fn glifo(&self, letra: char) -> Glifo {
        *self.0.get(&letra).unwrap_or(&FALTA)
    }
}

impl Letras {
    pub fn carrega(pasta: &str) -> Self {
        let le = |nome: &str| std::fs::read_to_string(format!("{pasta}/{nome}")).unwrap_or_default();
        let mut mapa = HashMap::new();
        for linha in le("unifont.hex").lines() {
            if let Some((c, g)) = de_hex(linha) {
                mapa.insert(c, g);
            }
        }
        de_bdf(&le("spleen-8x16.bdf"), &mut mapa);
        Letras(mapa)
    }

    /// So o alfabeto, que carrega na hora.
    pub fn basica(pasta: &str) -> Self {
        let mut mapa = HashMap::new();
        de_bdf(&std::fs::read_to_string(format!("{pasta}/spleen-8x16.bdf")).unwrap_or_default(), &mut mapa);
        Letras(mapa)
    }
}

/// Linha do Unifont: `0041:` e 32 digitos (8x16) ou 64 digitos (16x16).
fn de_hex(linha: &str) -> Option<(char, Glifo)> {
    let (codigo, desenho) = linha.split_once(':')?;
    let letra = char::from_u32(u32::from_str_radix(codigo, 16).ok()?)?;
    let digitos = desenho.len() / 16;
    if desenho.len() % 16 != 0 || !matches!(digitos, 2 | 4) || !desenho.is_ascii() {
        return None;
    }
    let mut linhas = [0; 16];
    for (i, l) in linhas.iter_mut().enumerate() {
        let v = u16::from_str_radix(&desenho[i * digitos..(i + 1) * digitos], 16).ok()?;
        *l = if digitos == 2 { v << 8 } else { v };
    }
    Some((letra, Glifo { linhas, largo: digitos == 4 }))
}

fn de_bdf(texto: &str, mapa: &mut HashMap<char, Glifo>) {
    let mut letra = None;
    let mut linhas = [0; 16];
    let mut n = usize::MAX;
    for linha in texto.lines() {
        if let Some(v) = linha.strip_prefix("ENCODING ") {
            letra = v.trim().parse().ok().and_then(char::from_u32);
        } else if linha == "BITMAP" {
            (linhas, n) = ([0; 16], 0);
        } else if linha == "ENDCHAR" {
            if let Some(c) = letra.take() {
                mapa.insert(c, Glifo { linhas, largo: false });
            }
            n = usize::MAX;
        } else if n < 16 {
            linhas[n] = u16::from_str_radix(linha.trim(), 16).unwrap_or(0) << 8;
            n += 1;
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_os_dois_formatos() {
        let (c, g) = de_hex("0041:0000000018242442427E424242420000").unwrap();
        assert_eq!((c, g.linhas[4], g.largo), ('A', 0x1800, false));
        assert!(de_hex(&format!("4E00:{}", "7FFE".repeat(16))).unwrap().1.largo);
        assert!(de_hex("0041:12").is_none());
        let mut m = HashMap::new();
        de_bdf("STARTCHAR a\nENCODING 97\nBITMAP\n00\nFF\nENDCHAR\n", &mut m);
        assert_eq!(m[&'a'].linhas[1], 0xFF00);
    }
}
