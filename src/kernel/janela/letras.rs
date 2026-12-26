// As letras que a Spleen nao tem, feitas na hora: acentos por cima das letras dela, molduras, blocos e alguns sinais.
use super::*;

fn da_fonte(c: char) -> [u8; 16] { FONTE[c as usize - PRIMEIRO as usize] }

// Cada letra de cima e a de baixo mais o acento
const ACENTOS: [(&str, &str, [u8; 2]); 6] = [
    ("áéíóúýÁÉÍÓÚÝńŃśŚźŹćĆ", "aeiouyAEIOUYnNsSzZcC", [0x0C, 0x18]),
    ("àèìòùÀÈÌÒÙ", "aeiouAEIOU", [0x30, 0x18]),
    ("âêîôûÂÊÎÔÛ", "aeiouAEIOU", [0x18, 0x66]),
    ("ãõñÃÕÑ", "aonAON", [0x76, 0xDC]),
    ("äëïöüÿÄËÏÖÜ", "aeiouyAEIOU", [0x66, 0x00]),
    ("åÅ", "aA", [0x18, 0x18]),
];

// As que ja existem com outro nome
const PARECIDAS: [(&str, char); 14] = [
    ("\u{A0}\u{2002}\u{2003}\u{2009}", ' '), ("‘’‚′´", '\''), ("“”„″", '"'), ("–‐‑−", '-'), ("❯›▸", '>'), ("❮‹", '<'), ("✻✽✶✳✢✱∗", '*'), ("∣❘", '|'),
    ("×✕✖", 'x'), ("∼", '~'), ("⁄∕", '/'), ("∙", '.'), ("¡", '!'), ("ı", 'i'),
];

// Oito linhas de oito pontos, no meio da letra
const SINAIS: [(&str, u64); 27] = [
    ("●⏺⬤", 0x3C7E_FFFF_FFFF_7E3C), ("○◯", 0x3C66_C381_81C3_663C), ("◉◎⊙", 0x3C66_C399_99C3_663C), ("•", 0x0018_3C3C_1800_0000), ("·⋅", 0x0000_0018_1800_0000),
    ("✓✔", 0x0103_060C_D870_2000), ("✗✘❌", 0xC366_3C18_183C_66C3), ("→➜", 0x0008_0CFE_FE0C_0800), ("←", 0x0010_307F_7F30_1000), ("↑", 0x183C_7E18_1818_1818), ("↓", 0x1818_1818_187E_3C18),
    ("▶►⏵", 0x40_70_7C_7F_7F_7C_70_40), ("◀◄", 0x02_0E_3E_FE_FE_3E_0E_02), ("▲△", 0x0018_183C_3C7E_7EFF), ("▼▽", 0xFF7E_7E3C_3C18_1800), ("■◼⏹", 0x007E_7E7E_7E7E_7E00), ("□☐◻", 0x007E_4242_4242_7E00),
    ("☑☒", 0x007E_665A_5A66_7E00), ("◆", 0x183C_7EFF_FF7E_3C18), ("◇", 0x1824_4281_8142_2418), ("…", 0x0000_0000_0000_DBDB), ("«", 0x0033_66CC_6633_0000), ("»", 0x00CC_6633_66CC_0000),
    ("⚠", 0x1818_3C24_667E_E7FF), ("⏸", 0x6666_6666_6666_6666), ("★☆✨⭐", 0x1818_FF7E_3C7E_66C3), ("↵⏎↩", 0x0303_2363_FFFE_6020),
];

fn lados(c: char) -> Option<[bool; 4]> {
    // Esquerda, direita, cima, baixo
    const S: bool = true;
    const N: bool = false;
    Some(match c {
        '─' | '━' | '═' | '┄' | '┅' | '┈' | '┉' | '╌' | '╍' | '—' | '―' => [S, S, N, N],
        '│' | '┃' | '║' | '┆' | '┇' | '┊' | '┋' | '╎' | '╏' => [N, N, S, S],
        '┌' | '┏' | '╔' | '╭' | '┍' | '┎' => [N, S, N, S],
        '┐' | '┓' | '╗' | '╮' | '┑' | '┒' => [S, N, N, S],
        '└' | '┗' | '╚' | '╰' | '┕' | '┖' | '⎿' => [N, S, S, N],
        '┘' | '┛' | '╝' | '╯' | '┙' | '┚' | '⏌' => [S, N, S, N],
        '├'..='┣' | '╞'..='╠' => [N, S, S, S],
        '┤'..='┫' | '╡'..='╣' => [S, N, S, S],
        '┬'..='┳' | '╤'..='╦' => [S, S, N, S],
        '┴'..='┻' | '╧'..='╩' => [S, S, S, N],
        '┼'..='╋' | '╪'..='╬' => [S; 4],
        '╴' | '╸' => [S, N, N, N], '╵' | '╹' => [N, N, S, N], '╶' | '╺' => [N, S, N, N], '╷' | '╻' => [N, N, N, S],
        _ => return None,
    })
}

fn bloco(c: char) -> Option<[u8; 16]> {
    let metades = |cima: u8, baixo: u8| core::array::from_fn(|i| if i < 8 { cima } else { baixo });
    let n = c as u32;
    Some(match c {
        '▀' => metades(0xFF, 0),
        '▁'..='█' => { let altura = (n as usize - 0x2580) * 2; core::array::from_fn(|i| if i >= 16 - altura { 0xFF } else { 0 }) }
        '▉'..='▏' => [!(0xFFu32 >> (0x2590 - n)) as u8; 16],
        '▐' => [0x0F; 16],
        '░' => core::array::from_fn(|i| [0x88, 0x22][i % 2]),
        '▒' => core::array::from_fn(|i| [0xAA, 0x55][i % 2]),
        '▓' => core::array::from_fn(|i| [0x77, 0xDD][i % 2]),
        '▔' => core::array::from_fn(|i| if i < 2 { 0xFF } else { 0 }),
        '▕' => [1; 16],
        '▖' => metades(0, 0xF0), '▗' => metades(0, 0x0F), '▘' => metades(0xF0, 0), '▙' => metades(0xF0, 0xFF), '▚' => metades(0xF0, 0x0F),
        '▛' => metades(0xFF, 0xF0), '▜' => metades(0xFF, 0x0F), '▝' => metades(0x0F, 0), '▞' => metades(0x0F, 0xF0), '▟' => metades(0x0F, 0xFF),
        // Braille: cada bit e um de oito pontos
        '\u{2800}'..='\u{28FF}' => {
            let mut g = [0; 16];
            for (bit, (coluna, linha)) in [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)].into_iter().enumerate() {
                if n >> bit & 1 != 0 { for i in 0..2 { g[linha * 4 + 1 + i] |= if coluna == 0 { 0x60 } else { 0x06 }; } }
            }
            g
        }
        _ => return None,
    })
}

pub fn desenho(c: char) -> [u8; 16] {
    if (PRIMEIRO as char..=ULTIMO as char).contains(&c) { return da_fonte(c); }
    if let Some([esquerda, direita, cima, baixo]) = lados(c) {
        return core::array::from_fn(|i| {
            let traco = if i == 7 { (if esquerda { 0xF8 } else { 0 }) | if direita { 0x1F } else { 0 } } else { 0 };
            traco | if cima && i <= 7 || baixo && i >= 7 { 0x18 } else { 0 }
        });
    }
    if let Some(g) = bloco(c) { return g; }
    for (com, sem, acento) in ACENTOS {
        let Some(base) = com.chars().position(|x| x == c).and_then(|i| sem.chars().nth(i)) else { continue };
        let mut g = da_fonte(base);
        // O pingo do i sai, e o acento de uma maiuscula fica mais no alto
        if base == 'i' { g[..4].fill(0); }
        let onde = if base.is_uppercase() { 0 } else { 1 };
        g[onde] |= acento[0];
        g[onde + 1] |= acento[1];
        return g;
    }
    if let 'ç' | 'Ç' = c {
        let mut g = da_fonte(if c == 'ç' { 'c' } else { 'C' });
        (g[12], g[13]) = (0x18, 0x30);
        return g;
    }
    if let Some((_, p)) = PARECIDAS.iter().find(|(s, _)| s.contains(c)) { return da_fonte(*p); }
    if let Some((_, p)) = SINAIS.iter().find(|(s, _)| s.contains(c)) {
        let mut g = [0; 16];
        g[3..11].copy_from_slice(&p.to_be_bytes());
        return g;
    }
    match c {
        'º' | '°' => { let mut g = [0; 16]; g[1..6].copy_from_slice(&[0x3C, 0x66, 0x66, 0x3C, 0]); if c == 'º' { g[6] = 0x7E; } g }
        'ª' => { let mut g = [0; 16]; g[1..8].copy_from_slice(&[0x3C, 0x06, 0x3E, 0x66, 0x3E, 0, 0x7E]); g }
        // Nenhuma das conhecidas: um quadradinho vazio
        _ => core::array::from_fn(|i| match i { 2 | 11 => 0x7E, 3..=10 => 0x42, _ => 0 }),
    }
}

/// Quantas colunas a letra ocupa
pub fn largura(c: char) -> usize {
    match c as u32 {
        0..=0x2FF => 1,
        0x300..=0x36F | 0x200B..=0x200F | 0x2060 | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFEFF | 0x1F3FB..=0x1F3FF | 0xE0000..=0xE0FFF => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD
        | 0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x26A1 | 0x2705 | 0x270A | 0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x2B50 | 0x2B55 => 2,
        _ => 1,
    }
}
