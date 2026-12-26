// O formato dos pendrives e cartoes de mais de 32 GB, so para leitura.
use alloc::{string::String, vec::Vec};

use super::{n16, n32, Arquivo, Disco, SETOR};

const PASTA_MAX: usize = 16 << 20;
const POR_VEZ: usize = 256 * 1024;

const ARQUIVO: u8 = 0x85;
const LUGAR: u8 = 0xC0;
const NOME: u8 = 0xC1;

pub struct Exfat { d: Disco, tabela: u64, tabela_tam: u64, dados: u64, por_bloco: usize, blocos: u32, raiz: u32 }

/// Os blocos do arquivo estao em fila, sem passar pela tabela
const EM_FILA: usize = 1;

impl Exfat {
    pub fn abre(d: Disco, inicio: u64) -> Option<Exfat> {
        let mut b = [0; SETOR];
        d.le(inicio, &mut b)?;
        if &b[3..11] != b"EXFAT   " || n16(&b, 510) != 0xAA55 { return None; }
        // Os tamanhos sao potencias de dois, e o setor dele pode ser maior que o do kernel
        let (setor, bloco) = (b[108] as u32, b[109] as u32);
        if !(9..=12).contains(&setor) || setor + bloco > 25 { return None; }
        let onde = |i: usize| (n32(&b, i) as u64) << (setor - 9);
        let e = Exfat { d, tabela: inicio + onde(80), tabela_tam: onde(84), dados: inicio + onde(88), por_bloco: 1 << (setor + bloco - 9), blocos: n32(&b, 92), raiz: n32(&b, 96) };
        (e.blocos > 0 && e.existe(e.raiz)).then_some(e)
    }

    pub fn raiz(&self) -> u32 { self.raiz }
    fn existe(&self, bloco: u32) -> bool { bloco >= 2 && bloco - 2 < self.blocos }

    fn corrente(&self, inicio: u32, em_fila: bool, max: usize) -> Option<Vec<u8>> {
        let um = self.por_bloco * SETOR;
        let mut tudo = Vec::new();
        let cabe = (self.blocos as u64).saturating_mul(um as u64).min(max as u64) as usize;
        // A pasta de cima nao diz o tamanho: cresce conforme vem
        tudo.try_reserve_exact(if cabe == PASTA_MAX { um } else { cabe }).ok()?;
        let (mut bloco, mut pagina, mut qual) = (inicio, [0; SETOR], u64::MAX);
        while tudo.len() < max && self.existe(bloco) {
            // Os que sao vizinhos vem juntos. O ultimo pode nao ser preciso inteiro.
            let mut n = 1usize;
            let falta = max - tudo.len();
            let proximo = loop {
                let ultimo = bloco + n as u32 - 1;
                let p = if em_fila { ultimo + 1 } else {
                    let setor = ultimo as u64 / 128;
                    if setor >= self.tabela_tam { return None; }
                    if setor != qual { self.d.le(self.tabela + setor, &mut pagina)?; qual = setor; }
                    n32(&pagina, ultimo as usize % 128 * 4)
                };
                if p != ultimo + 1 || !self.existe(p) || n * um >= falta || (n + 1) * um > POR_VEZ { break p; }
                n += 1;
            };
            let (antes, tam) = (tudo.len(), (n * um).min(falta.next_multiple_of(SETOR)));
            tudo.try_reserve(tam).ok()?;
            tudo.resize(antes + tam, 0);
            self.d.le(self.dados + (bloco - 2) as u64 * self.por_bloco as u64, &mut tudo[antes..])?;
            bloco = proximo;
        }
        tudo.truncate(max);
        Some(tudo)
    }

    /// Os primeiros `max` bytes. O que foi reservado e nunca escrito vale zero.
    pub fn le(&self, a: &Arquivo, max: usize) -> Option<Vec<u8>> {
        let mut v = self.corrente(a.inicio, a.lugar.0 & EM_FILA != 0, a.tam.min(max))?;
        if let Some(sobra) = v.get_mut(a.lugar.1..) { sobra.fill(0); }
        Some(v)
    }

    pub fn pasta(&self, a: &Arquivo) -> Option<Vec<Arquivo>> {
        let tam = if a.inicio == self.raiz { PASTA_MAX } else { a.tam.min(PASTA_MAX) };
        let bruto = self.corrente(a.inicio, a.lugar.0 & EM_FILA != 0, tam)?;
        let mut lista = Vec::new();
        let mut itens = bruto.chunks_exact(32);
        while let Some(e) = itens.next() {
            if e[0] == 0 { break; }
            if e[0] != ARQUIVO { continue; }
            // Logo depois: um que diz onde ele esta, e o nome, em pedacos de 15 letras
            let depois = e[1] as usize;
            let mut resto = itens.clone();
            let Some(l) = resto.next().filter(|l| depois >= 2 && l[0] == LUGAR) else { continue };
            let letras = l[3] as usize;
            let nome: Vec<u16> = resto.take(depois - 1).take_while(|n| n[0] == NOME).flat_map(|n| (2..32).step_by(2).map(|i| n16(n, i) as u16)).take(letras).collect();
            if letras == 0 || nome.len() != letras { continue; }
            let nome: String = char::decode_utf16(nome).map(|c| c.unwrap_or('?')).collect();
            let grande = |i: usize| n32(l, i) as usize | (n32(l, i + 4) as usize) << 32;
            lista.push(Arquivo { curto: nome.clone(), nome, pasta: n16(e, 4) & 0x10 != 0, tam: grande(24), data: 0, inicio: n32(l, 20), lugar: (if l[1] & 2 != 0 { EM_FILA } else { 0 }, grande(8)), protegido: true });
            for _ in 0..depois { itens.next(); }
        }
        Some(lista)
    }
}
