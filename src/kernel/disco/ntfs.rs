// O formato dos discos do Windows, so para leitura. Arquivos comprimidos ou com senha do Windows ficam de fora.
use alloc::{string::String, vec, vec::Vec};

use super::{n16, n32, Arquivo, Disco, SETOR};

const LISTA: u32 = 0x20;
const DADOS: u32 = 0x80;
const PASTA: u32 = 0x90;
const PASTA_RESTO: u32 = 0xA0;
const MAPA: u32 = 0xB0;
const ATALHO: u32 = 0xC0;
const RAIZ: u32 = 5;
const DO_SISTEMA: u32 = 16; // os primeiros registros sao do proprio NTFS
const PASTA_MAX: usize = 16 << 20;
const DO_INDICE: &[u8] = &[b'$', 0, b'I', 0, b'3', 0, b'0', 0];

fn n64(b: &[u8], i: usize) -> u64 { n32(b, i) as u64 | (n32(b, i + 4) as u64) << 32 }
fn pega(b: &[u8], de: usize, tam: usize) -> Option<&[u8]> { b.get(de..de.checked_add(tam)?) }

/// Pedacos seguidos no disco: quantos blocos, e onde (None e um buraco, que vale zero)
type Trechos = Vec<(u64, Option<u64>)>;

enum Conteudo { Aqui(Vec<u8>), Fora { trechos: Trechos, tam: u64, escrito: u64 } }
impl Conteudo {
    fn tam(&self) -> u64 { match self { Conteudo::Aqui(v) => v.len() as u64, Conteudo::Fora { tam, .. } => *tam } }
}

pub struct Ntfs { d: Disco, inicio: u64, por_bloco: u64, registro: usize, indice: usize, tabela: Conteudo }

impl Ntfs {
    pub fn abre(d: Disco, inicio: u64) -> Option<Ntfs> {
        let mut b = [0; SETOR];
        d.le(inicio, &mut b)?;
        if &b[3..11] != b"NTFS    " || !super::setor_serve(n16(&b, 11) as usize) { return None; }
        // Acima de 128, o numero e uma potencia de dois ao contrario
        let por_bloco = match b[13] { 0 => return None, n @ ..=128 => n as u64, n => 1 << (256 - n as u32).min(12) } * (n16(&b, 11) as u64 / SETOR as u64);
        if !por_bloco.is_power_of_two() { return None; }
        let tamanho = |v: u8| match v as i8 { n @ 1.. => n as usize * por_bloco as usize * SETOR, n => 1usize << (n.unsigned_abs() as u32).min(31) };
        let (registro, indice) = (tamanho(b[64]), tamanho(b[68]));
        if ![registro, indice].iter().all(|t| (SETOR..=64 * 1024).contains(t) && t.is_power_of_two()) { return None; }
        let onde = n64(&b, 48);
        // O primeiro registro da tabela diz onde esta a propria tabela
        let mut n = Ntfs { d, inicio, por_bloco, registro, indice, tabela: Conteudo::Fora { trechos: vec![(u64::MAX >> 32, Some(onde))], tam: 4 * registro as u64, escrito: 4 * registro as u64 } };
        let r = n.le_registro(0)?;
        n.tabela = n.junta(&r, DADOS, &[], 0, false)?;
        // E, se ela for muito partida, o resto dos pedacos
        if let Some(t) = n.junta(&r, DADOS, &[], 0, true) { n.tabela = t; }
        n.le_registro(RAIZ)?;
        Some(n)
    }

    /// Le de um conteudo; o que passar do fim fica zero
    fn le_de(&self, c: &Conteudo, de: u64, para: &mut [u8]) -> Option<()> {
        para.fill(0);
        let (trechos, escrito) = match c {
            Conteudo::Aqui(v) => {
                let v = v.get(de as usize..).unwrap_or(&[]);
                let n = v.len().min(para.len());
                para[..n].copy_from_slice(&v[..n]);
                return Some(());
            }
            Conteudo::Fora { trechos, tam, escrito } => (trechos, (*tam).min(*escrito)),
        };
        let um = self.por_bloco * SETOR as u64;
        let (mut comeco, fim) = (0u64, de.checked_add(para.len() as u64)?.min(escrito));
        for &(n, onde) in trechos {
            let depois = comeco.saturating_add(n.saturating_mul(um));
            let (a, b) = (de.max(comeco), fim.min(depois));
            if let (true, Some(onde)) = (a < b, onde) {
                let setor = self.inicio.checked_add(onde.checked_mul(self.por_bloco)?)?.checked_add((a - comeco) / SETOR as u64)?;
                let (sobra, tam) = ((a - comeco) as usize % SETOR, (b - a) as usize);
                let alvo = &mut para[(a - de) as usize..(b - de) as usize];
                if sobra == 0 && tam % SETOR == 0 { self.d.le(setor, alvo)?; } else {
                    let mut v = vec![0; (sobra + tam).next_multiple_of(SETOR)];
                    self.d.le(setor, &mut v)?;
                    alvo.copy_from_slice(&v[sobra..sobra + tam]);
                }
            }
            if depois >= fim { break; }
            comeco = depois;
        }
        Some(())
    }

    fn le_registro(&self, n: u32) -> Option<Vec<u8>> {
        let mut v = vec![0; self.registro];
        let de = n as u64 * self.registro as u64;
        if de + self.registro as u64 > self.tabela.tam() { return None; }
        self.le_de(&self.tabela, de, &mut v)?;
        confere(&mut v, b"FILE")?;
        (n16(&v, 22) & 1 != 0).then_some(v)
    }

    /// Um atributo inteiro de um registro. Se `com_lista`, junta tambem os pedacos que ficam em outros registros.
    fn junta(&self, r: &[u8], tipo: u32, nome: &[u8], numero: u32, com_lista: bool) -> Option<Conteudo> {
        let mut outros = Vec::new();
        if com_lista {
            if let Some(a) = atributos(r).find(|a| a.tipo == LISTA) {
                let lista = self.conteudo_de(core::iter::once(a))?;
                let mut v = vec![0; lista.tam().min(256 * 1024) as usize];
                self.le_de(&lista, 0, &mut v)?;
                let mut resto = &v[..];
                while resto.len() >= 26 {
                    let t = n16(resto, 4) as usize;
                    if t < 26 || t > resto.len() { break; }
                    let onde = n32(resto, 16);
                    let dele = pega(resto, resto[7] as usize, resto[6] as usize * 2).unwrap_or(&[]);
                    if n32(resto, 0) == tipo && dele == nome && onde != numero && !outros.iter().any(|o: &(u32, Vec<u8>)| o.0 == onde) && outros.len() < 512 { outros.push((onde, self.le_registro(onde)?)); }
                    resto = &resto[t..];
                }
            }
        }
        let todos = core::iter::once(r).chain(outros.iter().map(|o| &o.1[..])).flat_map(atributos).filter(|a| a.tipo == tipo && a.nome == nome);
        self.conteudo_de(todos)
    }

    fn conteudo_de<'a>(&self, pedacos: impl Iterator<Item = Atributo<'a>>) -> Option<Conteudo> {
        let mut partes: Vec<(u64, Trechos)> = Vec::new();
        let mut tamanhos = None;
        for a in pedacos {
            let b = a.bytes;
            if b[8] == 0 { return pega(b, n16(b, 20) as usize, n32(b, 16) as usize).map(|v| Conteudo::Aqui(v.to_vec())); }
            // Comprimido ou com senha. Em uma pasta, isso so vale para os arquivos que entrarem nela.
            if b.len() < 64 || a.tipo == DADOS && n16(b, 12) & 0x40FF != 0 { return None; }
            let primeiro = n64(b, 16);
            if primeiro == 0 { tamanhos = Some((n64(b, 48), n64(b, 56))); }
            partes.push((primeiro, trechos(b.get(n16(b, 32) as usize..)?)?));
        }
        partes.sort_by_key(|p| p.0);
        let (tam, escrito) = tamanhos?;
        let (mut todos, mut aqui) = (Vec::new(), 0u64);
        for (primeiro, t) in partes {
            if primeiro != aqui { return None; } // falta um pedaco
            for (n, onde) in t { aqui = aqui.checked_add(n)?; todos.push((n, onde)); }
        }
        Some(Conteudo::Fora { trechos: todos, tam, escrito })
    }

    fn dados(&self, numero: u32) -> Option<Conteudo> {
        let r = self.le_registro(numero)?;
        // Um atalho, ou um arquivo guardado de um jeito que so o Windows sabe abrir
        if atributos(&r).any(|a| a.tipo == ATALHO) { return None; }
        self.junta(&r, DADOS, &[], numero, true)
    }

    pub fn raiz(&self) -> u32 { RAIZ }
    pub fn tamanho(&self, numero: u32) -> Option<usize> { self.dados(numero).map(|c| c.tam() as usize) }

    pub fn le(&self, numero: u32, max: usize) -> Option<Vec<u8>> {
        let c = self.dados(numero)?;
        let tam = c.tam().min(max as u64) as usize;
        let mut v = Vec::new();
        v.try_reserve_exact(tam).ok()?;
        v.resize(tam, 0);
        self.le_de(&c, 0, &mut v)?;
        Some(v)
    }

    pub fn pasta(&self, numero: u32) -> Option<Vec<Arquivo>> {
        let r = self.le_registro(numero)?;
        let mut lista = Vec::new();
        let Conteudo::Aqui(v) = self.junta(&r, PASTA, DO_INDICE, numero, true)? else { return None };
        itens(v.get(16..)?, &mut lista);
        if let Some(resto) = self.junta(&r, PASTA_RESTO, DO_INDICE, numero, true) {
            // O mapa diz quais blocos valem: um apagado guarda nomes velhos
            let mapa = self.junta(&r, MAPA, DO_INDICE, numero, true)?;
            let mut usados = vec![0; mapa.tam().min(PASTA_MAX as u64) as usize];
            self.le_de(&mapa, 0, &mut usados)?;
            let mut b = vec![0; self.indice];
            for i in 0..(resto.tam().min(PASTA_MAX as u64) / self.indice as u64) as usize {
                if usados.get(i / 8).is_none_or(|u| u >> (i % 8) & 1 == 0) { continue; }
                self.le_de(&resto, (i * self.indice) as u64, &mut b)?;
                if confere(&mut b, b"INDX").is_some() { itens(&b[24..], &mut lista); }
            }
        }
        Some(lista)
    }
}

/// O NTFS troca o fim de cada setor por um numero, para perceber uma gravacao pela metade. Aqui volta o que era.
fn confere(b: &mut [u8], nome: &[u8; 4]) -> Option<()> {
    if &b[..4] != nome { return None; }
    let (onde, n) = (n16(b, 4) as usize, n16(b, 6) as usize);
    if n != b.len() / SETOR + 1 || onde + n * 2 > SETOR - 2 { return None; }
    for i in 1..n {
        let fim = i * SETOR - 2;
        if b[fim..fim + 2] != b[onde..onde + 2] { return None; }
        b.copy_within(onde + i * 2..onde + i * 2 + 2, fim);
    }
    Some(())
}

struct Atributo<'a> { tipo: u32, nome: &'a [u8], bytes: &'a [u8] }

fn atributos(r: &[u8]) -> impl Iterator<Item = Atributo<'_>> {
    let mut resto = r.get(n16(r, 20) as usize..).unwrap_or(&[]);
    core::iter::from_fn(move || {
        if resto.len() < 24 { return None; }
        let (tipo, tam) = (n32(resto, 0), n32(resto, 4) as usize);
        if tipo == u32::MAX || tam < 24 || tam > resto.len() { return None; }
        let (bytes, depois) = resto.split_at(tam);
        resto = depois;
        Some(Atributo { tipo, nome: pega(bytes, n16(bytes, 10) as usize, bytes[9] as usize * 2).unwrap_or(&[]), bytes })
    })
}

/// Cada trecho diz quantos blocos tem, e a distancia do anterior, em numeros de tamanho variado
fn trechos(mut b: &[u8]) -> Option<Trechos> {
    let numero = |v: &[u8]| v.iter().rev().fold(if v.last().is_some_and(|u| u & 0x80 != 0) { -1i64 } else { 0 }, |s, &u| s << 8 | u as i64);
    let (mut lista, mut aqui) = (Vec::new(), 0i64);
    while let Some(&c) = b.first().filter(|&&c| c != 0) {
        let (tam, onde) = ((c & 15) as usize, (c >> 4) as usize);
        if tam == 0 || tam > 8 || onde > 8 { return None; }
        let n = numero(pega(b, 1, tam)?);
        if n <= 0 { return None; }
        let lugar = if onde == 0 { None } else {
            aqui = aqui.checked_add(numero(pega(b, 1 + tam, onde)?))?;
            Some(u64::try_from(aqui).ok()?)
        };
        lista.push((n as u64, lugar));
        b = &b[1 + tam + onde..];
    }
    Some(lista)
}

/// Os nomes de um pedaco de pasta
fn itens(b: &[u8], lista: &mut Vec<Arquivo>) {
    if b.len() < 16 { return; }
    let fim = (n32(b, 4) as usize).min(b.len());
    let mut resto = b.get(n32(b, 0) as usize..fim).unwrap_or(&[]);
    while resto.len() >= 16 {
        let (tam, nome_tam, ultimo) = (n16(resto, 8) as usize, n16(resto, 10) as usize, n16(resto, 12) & 2 != 0);
        if ultimo || tam < 16 || tam > resto.len() { break; }
        let numero = n64(resto, 0) & 0xFFFF_FFFF_FFFF;
        if let Some(a) = pega(resto, 16, nome_tam).and_then(|k| item(numero, k)) { lista.push(a); }
        resto = &resto[tam..];
    }
}

fn item(numero: u64, k: &[u8]) -> Option<Arquivo> {
    const SO_DOS: u8 = 2;
    let numero = u32::try_from(numero).ok().filter(|&n| n >= DO_SISTEMA)?;
    if k.len() < 66 || k[65] == SO_DOS { return None; }
    let nome: String = char::decode_utf16(pega(k, 66, k[64] as usize * 2)?.chunks_exact(2).map(|p| n16(p, 0) as u16)).map(|c| c.unwrap_or('?')).collect();
    Some(Arquivo { curto: nome.clone(), nome, pasta: n32(k, 56) & 0x1000_0000 != 0, tam: n64(k, 48) as usize, data: 0, inicio: numero, lugar: (0, 0), protegido: true })
}
