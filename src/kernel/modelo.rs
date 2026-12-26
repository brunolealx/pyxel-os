// Que computador e este: a marca, o modelo e o processador, como o fabricante escreveu nas tabelas SMBIOS.
use core::ptr::addr_of_mut;

use super::energia::da_uefi;
use crate::SystemTable;

const MAX: usize = 160;
static mut NOME: ([u8; MAX], usize) = ([0; MAX], 0);
const TABELA_MAX: usize = 64 * 1024;

/// O que as tabelas dizem, ou nada
pub fn nome() -> &'static str { unsafe { let n = &*addr_of_mut!(NOME); core::str::from_utf8(&n.0[..n.1]).unwrap_or("") } }

/// Le tudo logo, porque so a UEFI sabe onde estao, e depois dela a memoria pode mudar de dono.
pub fn anota(st: &SystemTable) {
    unsafe {
        let nova = da_uefi(st, (0xF2FD1544, 0x9794, 0x4A2C, [0x99, 0x2E, 0xE5, 0xBB, 0xCF, 0x20, 0xE3, 0x94]));
        let velha = da_uefi(st, (0xEB9D2D31, 0x2D88, 0x11D3, [0x9A, 0x16, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D]));
        let le = |a: u64| (a as *const u32).read_unaligned();
        let (onde, tam) = if let Some(a) = nova.filter(|&a| (a as *const [u8; 5]).read_unaligned() == *b"_SM3_") {
            (le(a + 16) as u64 | (le(a + 20) as u64) << 32, le(a + 12) as usize)
        } else if let Some(a) = velha.filter(|&a| (a as *const [u8; 4]).read_unaligned() == *b"_SM_") {
            (le(a + 0x18) as u64, le(a + 0x16) as usize & 0xFFFF)
        } else { return };
        if onde == 0 { return; }
        junta(core::slice::from_raw_parts(onde as *const u8, tam.min(TABELA_MAX)), &mut *addr_of_mut!(NOME));
    }
}

fn junta(mut t: &[u8], (para, n): &mut ([u8; MAX], usize)) {
    while let [tipo, tam, ..] = *t {
        let tam = tam as usize;
        if tam < 4 || tam > t.len() || tipo == 127 { return; }
        // Os textos vem depois da parte fixa, um atras do outro, e terminam com um vazio
        let textos = &t[tam..];
        let Some(fim) = textos.windows(2).position(|d| d == [0, 0]) else { return };
        // Alguns fabricantes poem o nome que se ve na loja no lugar da versao
        let campos: &[usize] = match tipo { 1 => &[4, 5, 6], 4 => &[0x10], _ => &[] };
        for &c in campos.iter().filter(|&&c| c < tam) {
            let Some(texto) = (t[c] as usize).checked_sub(1).and_then(|i| textos[..fim].split(|&b| b == 0).nth(i)) else { continue };
            let texto = texto.trim_ascii();
            if texto.is_empty() || *n + texto.len() + 2 > MAX { continue; }
            if *n > 0 {
                let entre: &[u8] = if tipo == 4 { b", " } else { b" " };
                para[*n..*n + entre.len()].copy_from_slice(entre);
                *n += entre.len();
            }
            for &b in texto { para[*n] = if (b' '..=b'~').contains(&b) { b } else { b'?' }; *n += 1; }
        }
        // Um processador so
        if tipo == 4 { return; }
        t = &textos[fim + 2..];
    }
}
