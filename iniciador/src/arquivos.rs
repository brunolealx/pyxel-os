//! O disco em que ficam os arquivos criados dentro do Pyxel: uma imagem de 64 MB, ja formatada em FAT16.
//! A pasta `pendrive` nao serve para isso: o QEMU so a empresta, e gravar nela e arriscado.
use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

const SETOR: usize = 512;
const SETORES: u32 = 64 * 2048;
const POR_BLOCO: u8 = 4;
const RESERVADOS: u16 = 4;
const TABELA: u16 = 128;
const NA_RAIZ: u16 = 512;

/// Cria a imagem, se ainda nao houver uma. Nunca mexe em uma que ja existe.
pub fn prepara(caminho: &Path) -> io::Result<()> {
    if caminho.exists() {
        return Ok(());
    }
    // Com outro nome ate ficar pronta, para uma falha no meio nao deixar um disco pela metade
    let novo = caminho.with_extension("novo");
    let mut f = File::create(&novo)?;
    f.set_len(SETORES as u64 * SETOR as u64)?;
    f.write_all(&comeco())?;
    for copia in 0..2u64 {
        f.seek(SeekFrom::Start((RESERVADOS as u64 + copia * TABELA as u64) * SETOR as u64))?;
        f.write_all(&[0xF8, 0xFF, 0xFF, 0xFF])?;
    }
    f.seek(SeekFrom::Start((RESERVADOS as u64 + 2 * TABELA as u64) * SETOR as u64))?;
    f.write_all(b"PYXEL      \x08")?;
    f.sync_all()?;
    drop(f);
    fs::rename(novo, caminho)
}

fn comeco() -> [u8; SETOR] {
    let mut b = [0; SETOR];
    let mut poe = |onde: usize, v: &[u8]| b[onde..onde + v.len()].copy_from_slice(v);
    poe(0, &[0xEB, 0x3C, 0x90]);
    poe(3, b"PYXEL OS");
    poe(11, &(SETOR as u16).to_le_bytes());
    poe(13, &[POR_BLOCO]);
    poe(14, &RESERVADOS.to_le_bytes());
    poe(16, &[2]);
    poe(17, &NA_RAIZ.to_le_bytes());
    poe(21, &[0xF8]);
    poe(22, &TABELA.to_le_bytes());
    poe(24, &63u16.to_le_bytes());
    poe(26, &16u16.to_le_bytes());
    poe(32, &SETORES.to_le_bytes());
    poe(36, &[0x80, 0, 0x29]);
    poe(39, b"PYXL");
    poe(43, b"PYXEL      FAT16   ");
    poe(510, &[0x55, 0xAA]);
    b
}
