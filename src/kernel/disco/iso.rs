// O formato dos CDs e DVDs, o ISO 9660. Com os nomes compridos do Joliet, quando o disco tem.
use alloc::{string::String, vec, vec::Vec};

use super::{n16, n32, Arquivo, Disco, SETOR};

const BLOCO: usize = 2048;
const PASTA_MAX: usize = 2 << 20;

pub struct Iso { d: Disco, inicio: u64, pub raiz: (u32, usize), joliet: bool }

impl Iso {
    pub fn abre(d: Disco, inicio: u64) -> Option<Iso> {
        let mut achado = None;
        for n in 16..32 {
            let mut b = [0; BLOCO];
            d.le(inicio + n * 4, &mut b)?;
            if &b[1..6] != b"CD001" { break; }
            let joliet = b[0] == 2 && b[88] == b'%' && b[89] == b'/' && matches!(b[90], b'@' | b'C' | b'E');
            if (b[0] == 1 && achado.is_none()) || joliet {
                if n16(&b, 128) as usize != BLOCO { return None; }
                achado = Some(Iso { d, inicio, raiz: (n32(&b, 158), n32(&b, 166) as usize), joliet });
            }
            if b[0] == 255 || joliet { break; }
        }
        achado
    }

    pub fn le(&self, bloco: u32, tam: usize) -> Option<Vec<u8>> {
        let mut v = Vec::new();
        let inteiro = tam.next_multiple_of(SETOR);
        v.try_reserve_exact(inteiro).ok()?;
        v.resize(inteiro, 0);
        self.d.le(self.inicio + bloco as u64 * 4, &mut v)?;
        v.truncate(tam);
        Some(v)
    }

    pub fn pasta(&self, bloco: u32, tam: usize) -> Option<Vec<Arquivo>> {
        let bruto = self.le(bloco, tam.min(PASTA_MAX))?;
        let mut lista = vec![];
        for pagina in bruto.chunks(BLOCO) {
            let mut resto = pagina;
            // O que nao cabe no fim de um bloco vai para o seguinte
            while let Some(&t) = resto.first() {
                let t = t as usize;
                if t < 34 || t > resto.len() { break; }
                let (e, depois) = resto.split_at(t);
                resto = depois;
                let nome = e.get(33..33 + e[32] as usize)?;
                if matches!(nome, [0] | [1]) { continue; } // esta pasta e a de cima
                let nome: String = if self.joliet {
                    char::decode_utf16(nome.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]]))).map(|c| c.unwrap_or('?')).collect()
                } else {
                    nome.iter().map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { '?' }).collect()
                };
                // `NOME.TXT;1`: o fim e a versao
                let nome = String::from(nome.split(';').next().unwrap_or("").trim_end_matches('.'));
                lista.push(Arquivo { curto: nome.clone(), nome, pasta: e[25] & 2 != 0, tam: n32(e, 10) as usize, data: 0, inicio: n32(e, 2), lugar: (0, 0), protegido: true });
            }
        }
        Some(lista)
    }
}
