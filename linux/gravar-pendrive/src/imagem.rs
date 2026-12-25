//! A imagem do Pyxel (compactada e em partes) e a gravacao dela em um disco.

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const MB: usize = 1 << 20;
const BLOCO: usize = 4 * MB;
/// No fim da ultima parte: marca, tamanho da imagem aberta e SHA-256 dela.
const MARCA: &[u8; 8] = b"PYXELPEN";
const FIM: u64 = 48;

pub struct Imagem {
    partes: Vec<PathBuf>,
    compactado: u64,
    pub tamanho: u64,
    soma: [u8; 32],
}

/// Memoria alinhada, que o Windows exige para ler e gravar direto no disco.
struct Bloco {
    dados: Vec<u8>,
    inicio: usize,
}

impl Bloco {
    fn novo() -> Self {
        let dados = vec![0; BLOCO + 4096];
        let inicio = dados.as_ptr().align_offset(4096);
        Bloco { dados, inicio }
    }
    fn get(&mut self) -> &mut [u8] {
        &mut self.dados[self.inicio..self.inicio + BLOCO]
    }
}

fn invalido(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

impl Imagem {
    /// Procura `PyxelPendrive-VERSAO.001`, `.002`... na pasta.
    pub fn abrir(pasta: &Path) -> io::Result<Imagem> {
        let primeira = fs::read_dir(pasta)?.flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "001"))
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("PyxelPendrive"))
            .max()
            .ok_or_else(|| invalido("não achei os arquivos PyxelPendrive"))?;
        let mut partes = Vec::new();
        for n in 1.. {
            let parte = primeira.with_extension(format!("{n:03}"));
            if !parte.exists() {
                break;
            }
            partes.push(parte);
        }
        let mut total = 0;
        for p in &partes {
            total += fs::metadata(p)?.len();
        }
        let mut ultima = File::open(partes.last().unwrap())?;
        let mut fim = [0; FIM as usize];
        ultima.seek(SeekFrom::End(-(FIM as i64)))?;
        ultima.read_exact(&mut fim)?;
        if &fim[..8] != MARCA {
            return Err(invalido("falta a última parte"));
        }
        let tamanho = u64::from_le_bytes(fim[8..16].try_into().unwrap());
        if tamanho < BLOCO as u64 || tamanho % MB as u64 != 0 {
            return Err(invalido("tamanho estranho"));
        }
        Ok(Imagem { partes, compactado: total - FIM, tamanho, soma: fim[16..].try_into().unwrap() })
    }

    fn leitor(&self) -> io::Result<impl Read> {
        let mut tudo: Box<dyn Read> = Box::new(io::empty());
        for p in &self.partes {
            tudo = Box::new(tudo.chain(File::open(p)?));
        }
        zstd::Decoder::new(tudo.take(self.compactado))
    }

    /// Abre a imagem inteira, sem gravar nada, e confere a soma.
    pub fn conferir(&self, mut progresso: impl FnMut(u64)) -> io::Result<()> {
        let mut leitor = self.leitor()?;
        let mut bloco = Bloco::novo();
        let mut soma = Sha256::new();
        let mut feito = 0;
        while feito < self.tamanho {
            let n = BLOCO.min((self.tamanho - feito) as usize);
            leitor.read_exact(&mut bloco.get()[..n])?;
            soma.update(&bloco.get()[..n]);
            feito += n as u64;
            progresso(feito * 100 / self.tamanho);
        }
        if soma.finalize()[..] != self.soma {
            return Err(invalido("a soma não bate"));
        }
        Ok(())
    }

    /// Grava, le tudo de volta e confere. O primeiro MB, que faz o disco ligar, vai
    /// por ultimo: uma gravacao interrompida nunca parece um pendrive pronto.
    pub fn gravar<D: Read + Write + Seek>(&self, disco: &mut D, tamanho_disco: u64,
        mut progresso: impl FnMut(&str, u64)) -> io::Result<()> {
        if tamanho_disco < self.tamanho {
            return Err(invalido("o disco é menor que a imagem"));
        }
        let mut bloco = Bloco::novo();
        // Tira a tabela de particoes antiga, que no GPT tem uma copia no fim do disco.
        let fim = tamanho_disco / 4096 * 4096;
        for pos in [0, fim - MB as u64] {
            disco.seek(SeekFrom::Start(pos))?;
            disco.write_all(&bloco.get()[..MB])?;
        }

        let mut leitor = self.leitor()?;
        let mut inicio = Bloco::novo();
        let mut feito = 0;
        disco.seek(SeekFrom::Start(0))?;
        while feito < self.tamanho {
            let n = BLOCO.min((self.tamanho - feito) as usize);
            let dados = &mut bloco.get()[..n];
            leitor.read_exact(dados)?;
            if feito == 0 {
                inicio.get()[..MB].copy_from_slice(&dados[..MB]);
                dados[..MB].fill(0);
            }
            disco.write_all(dados)?;
            feito += n as u64;
            progresso("Gravando", feito * 100 / self.tamanho);
        }
        disco.flush()?;

        let mut soma = Sha256::new();
        let mut feito = 0;
        disco.seek(SeekFrom::Start(0))?;
        while feito < self.tamanho {
            let n = BLOCO.min((self.tamanho - feito) as usize);
            let dados = &mut bloco.get()[..n];
            disco.read_exact(dados)?;
            if feito == 0 {
                dados[..MB].copy_from_slice(&inicio.get()[..MB]);
            }
            soma.update(dados);
            feito += n as u64;
            progresso("Conferindo", feito * 100 / self.tamanho);
        }
        if soma.finalize()[..] != self.soma {
            return Err(invalido("o que foi lido do pendrive não é o que foi gravado; ele pode estar com defeito"));
        }

        disco.seek(SeekFrom::Start(0))?;
        disco.write_all(&inicio.get()[..MB])?;
        disco.flush()?;
        disco.seek(SeekFrom::Start(0))?;
        disco.read_exact(&mut bloco.get()[..MB])?;
        if bloco.get()[..MB] != inicio.get()[..MB] {
            return Err(invalido("o começo do pendrive não foi gravado direito"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::io::Cursor;

    /// Uma imagem de 9 MB em partes pequenas, em uma pasta so do teste.
    fn exemplo(nome: &str) -> (PathBuf, Vec<u8>) {
        let pasta = std::env::temp_dir().join(format!("pyxel-pendrive-{nome}-{}", std::process::id()));
        fs::create_dir_all(&pasta).unwrap();
        let mut x = 1u32;
        let bruta: Vec<u8> = (0..9 * MB).map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 28) as u8
        }).collect();
        let mut pronto = zstd::encode_all(&bruta[..], 1).unwrap();
        pronto.extend(MARCA);
        pronto.extend((bruta.len() as u64).to_le_bytes());
        pronto.extend(Sha256::digest(&bruta));
        for (i, parte) in pronto.chunks(1_000_000).enumerate() {
            fs::write(pasta.join(format!("PyxelPendrive-9.001.{:03}", i + 1)), parte).unwrap();
        }
        (pasta, bruta)
    }

    #[test]
    fn grava_e_limpa_o_resto() {
        let (pasta, bruta) = exemplo("grava");
        let imagem = Imagem::abrir(&pasta).unwrap();
        imagem.conferir(|_| {}).unwrap();
        let mut disco = Cursor::new(vec![0xAAu8; 16 * MB]);
        imagem.gravar(&mut disco, 16 * MB as u64, |_, _| {}).unwrap();
        let disco = disco.into_inner();
        assert!(disco[..bruta.len()] == bruta[..]);
        assert!(disco[15 * MB..].iter().all(|b| *b == 0));
    }

    #[test]
    fn recusa_parte_faltando_ou_estragada() {
        let (pasta, _) = exemplo("falta");
        let ultima = Imagem::abrir(&pasta).unwrap().partes.pop().unwrap();
        let segunda = pasta.join("PyxelPendrive-9.001.002");
        let mut dados = fs::read(&segunda).unwrap();
        dados[5000] ^= 1;
        fs::write(&segunda, dados).unwrap();
        assert!(Imagem::abrir(&pasta).unwrap().conferir(|_| {}).is_err());
        fs::remove_file(ultima).unwrap();
        assert!(Imagem::abrir(&pasta).is_err());
    }

    /// Um disco que aceita tudo e devolve um byte trocado, como um pendrive com defeito.
    struct Ruim(Cursor<Vec<u8>>);
    impl Read for Ruim {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { self.0.read(b) }
    }
    impl Seek for Ruim {
        fn seek(&mut self, p: SeekFrom) -> io::Result<u64> { self.0.seek(p) }
    }
    impl Write for Ruim {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let n = self.0.write(b)?;
            self.0.get_mut()[6 * MB] = 0xFF;
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }

    #[test]
    fn pendrive_com_defeito_nao_fica_com_cara_de_pronto() {
        let (pasta, _) = exemplo("ruim");
        let mut disco = Ruim(Cursor::new(vec![0xAAu8; 16 * MB]));
        assert!(Imagem::abrir(&pasta).unwrap().gravar(&mut disco, 16 * MB as u64, |_, _| {}).is_err());
        assert!(disco.0.get_ref()[..MB].iter().all(|b| *b == 0));
    }

    #[test]
    fn recusa_disco_pequeno() {
        let (pasta, _) = exemplo("pequeno");
        let mut disco = Cursor::new(vec![0xAAu8; 8 * MB]);
        assert!(Imagem::abrir(&pasta).unwrap().gravar(&mut disco, 8 * MB as u64, |_, _| {}).is_err());
        assert!(disco.get_ref().iter().all(|b| *b == 0xAA));
    }
}
