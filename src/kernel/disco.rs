// Discos, e os arquivos das particoes FAT16 e FAT32 deles. O driver dos discos IDE fica aqui. Tudo
// so para leitura: nao existe aqui, nem em `bloco`, `nvme` ou `pendrive`, nenhuma ordem que escreva no disco.
use alloc::{string::String, vec, vec::Vec};

use super::bloco;
use super::interrupcoes::agora;
use super::nvme::{self, Nvme};
use super::pendrive::{self, Pendrive};
use super::portas::{manda, pega, pega16};

pub const SETOR: usize = 512;
const LE: u8 = 0x20;
const LE_48: u8 = 0x24;
const QUEM_E: u8 = 0xEC;
const OCUPADO: u8 = 0x80;
const DADOS: u8 = 0x08;
const DEFEITO: u8 = 0x21;

#[derive(Clone, Copy)]
pub struct Ide { porta: u16, segundo: u8, setores: u64, usa_48: bool }

impl Ide {
    fn acha(porta: u16, segundo: u8) -> Option<Ide> {
        let mut d = Ide { porta, segundo, setores: 0, usa_48: false };
        let mut v = [0u8; SETOR];
        unsafe {
            if pega(porta + 7) == 0xFF { return None; } // nada ligado nessas portas
            manda(porta + 0x206, 2); // sem interrupcoes
            d.escolhe(0xA0)?;
            for r in 2..6 { manda(porta + r, 0); }
            manda(porta + 7, QUEM_E);
            // Um leitor de CD recusa, e um lugar vazio responde zero
            if pega(porta + 7) == 0 { return None; }
            d.recebe(&mut v)?;
        }
        let palavra = |i: usize| u16::from_le_bytes([v[i * 2], v[i * 2 + 1]]) as u64;
        d.usa_48 = palavra(83) & 1 << 10 != 0;
        d.setores = if d.usa_48 { (0..4).map(|i| palavra(100 + i) << (16 * i)).sum() } else { palavra(60) | palavra(61) << 16 };
        (d.setores != 0).then_some(d)
    }

    unsafe fn espera(&self) -> Option<u8> {
        let fim = agora() + 5000;
        loop {
            let e = pega(self.porta + 7);
            if e & OCUPADO == 0 { return Some(e); }
            if agora() > fim { return None; }
        }
    }

    unsafe fn escolhe(&self, v: u8) -> Option<()> {
        self.espera()?;
        manda(self.porta + 6, v | self.segundo << 4);
        // A troca de disco leva 400 ns, o tempo de umas leituras
        for _ in 0..15 { pega(self.porta + 0x206); }
        self.espera().map(|_| ())
    }

    unsafe fn recebe(&self, para: &mut [u8]) -> Option<()> {
        let fim = agora() + 5000;
        loop {
            let e = self.espera()?;
            if e & DEFEITO != 0 { return None; }
            if e & DADOS != 0 { break; }
            if agora() > fim { return None; }
        }
        for par in para.chunks_exact_mut(2) { par.copy_from_slice(&pega16(self.porta).to_le_bytes()); }
        Some(())
    }

    fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        for (i, parte) in para.chunks_mut(128 * SETOR).enumerate() {
            let s = setor + i as u64 * 128;
            let n = parte.len() / SETOR;
            unsafe {
                let r = self.porta;
                if self.usa_48 {
                    self.escolhe(0x40)?;
                    for (k, v) in [(2, 0), (3, s >> 24), (4, s >> 32), (5, s >> 40)] { manda(r + k, v as u8); }
                } else {
                    if s + n as u64 > 1 << 28 { return None; }
                    self.escolhe(0xE0 | (s >> 24) as u8)?;
                }
                for (k, v) in [(2, n as u64), (3, s), (4, s >> 8), (5, s >> 16)] { manda(r + k, v as u8); }
                manda(r + 7, if self.usa_48 { LE_48 } else { LE });
                for um in parte.chunks_exact_mut(SETOR) {
                    pega(r + 0x206);
                    self.recebe(um)?;
                }
            }
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
pub enum Disco { Virtio, Ide(Ide), Nvme(Nvme), Pendrive(Pendrive) }

impl Disco {
    pub fn nome(&self) -> &'static str { match self { Disco::Virtio => "disco virtio", Disco::Ide(_) => "disco IDE", Disco::Nvme(_) => "SSD NVMe", Disco::Pendrive(_) => "pendrive" } }

    pub fn setores(&self) -> u64 { match self { Disco::Virtio => bloco::setores().unwrap_or(0), Disco::Ide(d) => d.setores, Disco::Nvme(d) => d.setores, Disco::Pendrive(d) => d.setores } }

    fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        if setor.checked_add((para.len() / SETOR) as u64)? > self.setores() { return None; }
        match self {
            Disco::Virtio => para.chunks_mut(bloco::MAX * SETOR).enumerate().try_for_each(|(i, p)| bloco::le(setor + (i * bloco::MAX) as u64, p)),
            Disco::Ide(d) => d.le(setor, para),
            Disco::Nvme(d) => d.le(setor, para),
            Disco::Pendrive(d) => d.le(setor, para),
        }
    }
}

fn n16(b: &[u8], i: usize) -> u32 { u16::from_le_bytes([b[i], b[i + 1]]) as u32 }
fn n32(b: &[u8], i: usize) -> u32 { n16(b, i) | n16(b, i + 2) << 16 }

pub struct Arquivo { pub nome: String, curto: String, pub pasta: bool, pub tam: usize, inicio: u32 }

/// Uma particao FAT
struct Fat { d: Disco, tabela: u64, raiz: u64, raiz_tam: usize, raiz_bloco: u32, dados: u64, por_bloco: usize, blocos: u32, de_32: bool }

impl Fat {
    fn abre(d: Disco, inicio: u64) -> Option<Fat> {
        let mut b = [0; SETOR];
        d.le(inicio, &mut b)?;
        let (por_bloco, tabelas) = (b[13] as usize, b[16] as u32);
        if n16(&b, 510) != 0xAA55 || n16(&b, 11) != SETOR as u32 || !por_bloco.is_power_of_two() || tabelas == 0 { return None; }
        let de_32 = n16(&b, 22) == 0;
        let tabela_tam = if de_32 { n32(&b, 36) } else { n16(&b, 22) };
        let total = if n16(&b, 19) != 0 { n16(&b, 19) } else { n32(&b, 32) };
        let raiz_tam = (n16(&b, 17) as usize * 32).div_ceil(SETOR);
        let raiz = n16(&b, 14) as u64 + tabelas as u64 * tabela_tam as u64;
        let dados = raiz + raiz_tam as u64;
        let blocos = ((total as u64).checked_sub(dados)? / por_bloco as u64) as u32;
        // Com menos blocos seria FAT12, a dos disquetes
        if !de_32 && !(4085..65525).contains(&blocos) { return None; }
        Some(Fat { d, tabela: inicio + n16(&b, 14) as u64, raiz: inicio + raiz, raiz_tam, raiz_bloco: n32(&b, 44), dados: inicio + dados, por_bloco, blocos, de_32 })
    }

    /// Le uma corrente de blocos, ate `max` bytes
    fn corrente(&self, inicio: u32, max: usize) -> Option<Vec<u8>> {
        let (mut tudo, mut bloco, mut pagina, mut qual) = (Vec::new(), inicio, [0; SETOR], u64::MAX);
        let um = self.por_bloco * SETOR;
        // De uma vez: crescer aos poucos gastaria o dobro da memoria
        tudo.try_reserve_exact(max.checked_next_multiple_of(um)?).ok()?;
        while tudo.len() < max {
            // Fora da faixa e o fim. O `max` tambem para uma corrente em circulo.
            if bloco < 2 || bloco - 2 >= self.blocos { break; }
            let antes = tudo.len();
            tudo.resize(antes + um, 0);
            self.d.le(self.dados + (bloco - 2) as u64 * self.por_bloco as u64, &mut tudo[antes..])?;
            let onde = bloco as usize * if self.de_32 { 4 } else { 2 };
            let setor = self.tabela + (onde / SETOR) as u64;
            if setor != qual { self.d.le(setor, &mut pagina)?; qual = setor; }
            bloco = if self.de_32 { n32(&pagina, onde % SETOR) & 0x0FFF_FFFF } else { n16(&pagina, onde % SETOR) };
        }
        tudo.truncate(max);
        Some(tudo)
    }

    /// `inicio` zero e a pasta de cima
    fn pasta(&self, inicio: u32) -> Option<Vec<Arquivo>> {
        const MAX: usize = 2 << 20; // o limite do proprio FAT
        let bruto = if inicio != 0 {
            self.corrente(inicio, MAX)?
        } else if self.de_32 {
            self.corrente(self.raiz_bloco, MAX)?
        } else {
            let mut v = vec![0; self.raiz_tam * SETOR];
            self.d.le(self.raiz, &mut v)?;
            v
        };
        let mut lista = Vec::new();
        let mut longo: Vec<u16> = Vec::new();
        for e in bruto.chunks_exact(32) {
            match (e[0], e[11]) {
                (0, _) => break,
                (0xE5, _) => longo.clear(),
                // Nome longo: vem antes do arquivo, em pedacos de 13 letras, do ultimo para o primeiro
                (n, 0x0F) => {
                    if n & 0x40 != 0 { longo.clear(); }
                    let pedaco = (1..11).step_by(2).chain((14..26).step_by(2)).chain([28, 30]).map(|i| n16(e, i) as u16);
                    longo.splice(0..0, pedaco);
                }
                (_, jeito) if jeito & 8 != 0 => longo.clear(), // nome do disco
                _ => {
                    let parte = |p: &[u8]| -> String { p.iter().map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { '?' }).collect() };
                    let (nome, fim) = (parte(&e[..8]), parte(&e[8..11]));
                    let mut curto = String::from(nome.trim_end());
                    if !fim.trim_end().is_empty() { curto.push('.'); curto.push_str(fim.trim_end()); }
                    let nome = if longo.is_empty() { curto.clone() } else {
                        char::decode_utf16(longo.iter().copied().take_while(|&c| c != 0)).map(|c| c.unwrap_or('?')).collect()
                    };
                    longo.clear();
                    let inicio = n16(e, 26) | if self.de_32 { n16(e, 20) << 16 } else { 0 };
                    if curto != "." && curto != ".." { lista.push(Arquivo { nome, curto, pasta: e[11] & 0x10 != 0, tam: n32(e, 28) as usize, inicio }); }
                }
            }
        }
        Some(lista)
    }

    /// None se o caminho nao existir. A pasta de cima e o caminho vazio.
    fn acha(&self, caminho: &str) -> Option<Arquivo> {
        let mut aqui = Arquivo { nome: String::new(), curto: String::new(), pasta: true, tam: 0, inicio: 0 };
        for parte in caminho.split(['/', '\\']).filter(|p| !p.is_empty()) {
            if !aqui.pasta { return None; }
            aqui = self.pasta(aqui.inicio)?.into_iter().find(|a| a.nome.eq_ignore_ascii_case(parte) || a.curto.eq_ignore_ascii_case(parte))?;
        }
        Some(aqui)
    }
}

/// Onde comecam as particoes: do GPT, do MBR, ou o disco inteiro
fn particoes(d: &Disco) -> Vec<u64> {
    let mut b = [0; SETOR];
    if d.le(0, &mut b).is_none() || n16(&b, 510) != 0xAA55 { return Vec::new(); }
    let mbr: Vec<(u8, u64)> = (0..4).map(|i| 446 + i * 16).map(|e| (b[e + 4], n32(&b, e + 8) as u64)).collect();
    let mut lista = vec![0];
    if mbr.iter().any(|p| p.0 == 0xEE) {
        if d.le(1, &mut b).is_none() || &b[..8] != b"EFI PART" { return lista; }
        let (onde, tam) = (n32(&b, 72) as u64, n32(&b, 84) as usize);
        let mut t = vec![0; 32 * SETOR];
        if tam < 128 || d.le(onde, &mut t).is_none() { return lista; }
        lista.extend(t.chunks_exact(tam).filter(|e| e[..16] != [0; 16]).map(|e| n32(e, 32) as u64 | (n32(e, 36) as u64) << 32));
    } else {
        lista.extend(mbr.iter().filter(|p| p.0 != 0 && p.1 != 0).map(|p| p.1));
    }
    lista
}

fn pendrives() -> impl Iterator<Item = Disco> { pendrive::todos().map(Disco::Pendrive) }
fn ssds() -> impl Iterator<Item = Disco> { nvme::todos().map(Disco::Nvme) }

// O SSD por ultimo: em um computador de verdade, o Pyxel abre pelo pendrive
pub fn discos() -> impl Iterator<Item = Disco> {
    let ides = [(0x1F0, 0), (0x1F0, 1), (0x170, 0), (0x170, 1)].into_iter().filter_map(|(p, s)| Ide::acha(p, s));
    bloco::setores().map(|_| Disco::Virtio).into_iter().chain(ides.map(Disco::Ide)).chain(pendrives()).chain(ssds())
}

// `pendrive/pasta`, ou `pendrive2/pasta` para o segundo: qual deles, e o resto do caminho
fn so_do<'a>(tipo: &str, caminho: &'a str) -> Option<(usize, &'a str)> {
    let caminho = caminho.trim_start_matches(['/', '\\']);
    let (nome, resto) = caminho.split_once(['/', '\\']).unwrap_or((caminho, ""));
    let (comeco, numero) = nome.split_at_checked(tipo.len())?;
    if !comeco.eq_ignore_ascii_case(tipo) { return None; }
    let qual = if numero.is_empty() { 1 } else { numero.parse().ok().filter(|&n| n > 0)? };
    Some((qual - 1, resto))
}

// Procura em todas as particoes; vale a primeira que tiver o caminho
fn procura(caminho: &str) -> Option<(Fat, Arquivo)> {
    if let Some((qual, resto)) = so_do("pendrive", caminho) { return procura_em(pendrives().skip(qual).take(1), resto); }
    if let Some((qual, resto)) = so_do("ssd", caminho) { return procura_em(ssds().skip(qual).take(1), resto); }
    procura_em(discos(), caminho)
}

fn procura_em(mut discos: impl Iterator<Item = Disco>, caminho: &str) -> Option<(Fat, Arquivo)> {
    discos.find_map(|d| particoes(&d).into_iter().find_map(|p| {
        let f = Fat::abre(d, p)?;
        let a = f.acha(caminho)?;
        Some((f, a))
    }))
}

pub fn lista(caminho: &str) -> Option<Vec<Arquivo>> {
    let (f, a) = procura(caminho)?;
    if a.pasta { f.pasta(a.inicio) } else { Some(vec![a]) }
}

/// Os primeiros `max` bytes de um arquivo, e o tamanho dele inteiro
pub fn le(caminho: &str, max: usize) -> Option<(Vec<u8>, usize)> {
    let (f, a) = procura(caminho)?;
    if a.pasta { return None; }
    f.corrente(a.inicio, a.tam.min(max)).map(|v| (v, a.tam))
}
