// Discos, e os arquivos deles. O driver de cada tipo de disco fica em `disco/`, e todos so leem:
// nao existe nenhuma ordem que escreva em um disco.
use alloc::{boxed::Box, string::String, vec, vec::Vec};
use core::ptr::addr_of_mut;

use super::nvme::{self, Nvme};
use super::pendrive::{self, Pendrive};

mod cd;
mod ide;
mod iso;
mod sata;
mod virtio;

pub const SETOR: usize = 512;

/// O que todo driver de disco sabe fazer
trait Leitor {
    fn tipo(&self) -> &'static str;
    fn setores(&self) -> u64;
    /// So setores inteiros, e que existam: quem confere e `Disco::le`
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()>;
}

static mut DISCOS: Option<Vec<Box<dyn Leitor>>> = None;
pub const PENDRIVE: &str = "pendrive";
pub const SSD: &str = "NVMe";
// Quantos sao virtio, os primeiros, e quantos nao saem do lugar
static mut VIRTIO: usize = 0;
static mut FIXOS: usize = 0;

// Procura os discos uma vez so. Apenas o terminal chega aqui.
fn todos() -> &'static mut Vec<Box<dyn Leitor>> {
    unsafe { &mut *addr_of_mut!(DISCOS) }.get_or_insert_with(|| {
        let mut v = Vec::new();
        virtio::acha(&mut v);
        unsafe { VIRTIO = v.len(); }
        for acha in [ide::acha, sata::acha] { acha(&mut v); }
        v.extend(nvme::todos().map(|d| Box::new(d) as Box<dyn Leitor>));
        unsafe { FIXOS = v.len(); }
        v
    })
}

impl Leitor for Pendrive {
    fn tipo(&self) -> &'static str { PENDRIVE }
    fn setores(&self) -> u64 { self.setores }
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> { Pendrive::le(self, setor, para) }
}

impl Leitor for Nvme {
    fn tipo(&self) -> &'static str { SSD }
    fn setores(&self) -> u64 { self.setores }
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> { Nvme::le(self, setor, para) }
}

/// Todos os discos de agora: os pendrives entram e saem
fn discos() -> impl Iterator<Item = Disco> {
    let v = todos();
    v.truncate(unsafe { FIXOS });
    v.extend(pendrive::todos().map(|p| Box::new(p) as Box<dyn Leitor>));
    (0..v.len()).map(Disco)
}

// A ordem de procurar um arquivo: em um computador de verdade o Pyxel abre pelo pendrive, entao ele vem
// antes dos discos de dentro. A dos numeros nao pode ser essa, porque mudaria com um pendrive.
fn preferidos() -> impl Iterator<Item = Disco> {
    let (virtio, fixos) = unsafe { (VIRTIO, FIXOS) };
    let n = discos().count();
    (0..virtio).chain(fixos..n).chain(virtio..fixos).map(Disco)
}

/// Se ha um driver para esse tipo de placa
pub fn driver(p: &super::pci::Placa) -> Option<&'static str> {
    match (p.classe, p.tipo) {
        _ if p.marca == 0x1AF4 && matches!(p.modelo, 0x1001 | 0x1042) => Some("disco virtio"),
        (1, 1) => Some("IDE"),
        (1, 6) => Some("SATA AHCI"),
        (1, 8) if p.e_nvme() => Some("NVMe"),
        _ => None,
    }
}

/// O tamanho de um disco IDE ou SATA, na resposta de quem ele e
struct Tamanho { setores: u64, usa_48: bool }
impl Tamanho {
    fn le(v: &[u8; SETOR]) -> Option<Self> {
        let palavra = |i: usize| n16(v, i * 2) as u64;
        // Setor logico de outro tamanho ainda nao
        if palavra(106) & 0xD000 == 0x5000 && palavra(117) | palavra(118) << 16 != 256 { return None; }
        let usa_48 = palavra(83) & 1 << 10 != 0;
        let setores = if usa_48 { (0..4).map(|i| palavra(100 + i) << (16 * i)).sum() } else { palavra(60) | palavra(61) << 16 };
        (setores != 0).then_some(Tamanho { setores, usa_48 })
    }
}

#[derive(Clone, Copy)]
struct Disco(usize);
impl Disco {
    fn setores(&self) -> u64 { todos()[self.0].setores() }
    fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        if para.len() % SETOR != 0 || setor.checked_add((para.len() / SETOR) as u64)? > self.setores() { return None; }
        todos()[self.0].le(setor, para)
    }
}

fn n16(b: &[u8], i: usize) -> u32 { u16::from_le_bytes([b[i], b[i + 1]]) as u32 }
fn n32(b: &[u8], i: usize) -> u32 { n16(b, i) | n16(b, i + 2) << 16 }

#[derive(Clone)]
pub struct Arquivo { pub nome: String, curto: String, pub pasta: bool, pub tam: usize, inicio: u32 }

/// Uma particao FAT: a dos disquetes (12), dos discos antigos (16) e dos pendrives (32)
struct Fat { d: Disco, tabela: u64, raiz: u64, raiz_tam: usize, raiz_bloco: u32, dados: u64, por_bloco: usize, blocos: u32, bits: usize }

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
        let bits = match blocos { _ if de_32 => 32, ..4085 => 12, 4085..65525 => 16, _ => return None };
        Some(Fat { d, tabela: inicio + n16(&b, 14) as u64, raiz: inicio + raiz, raiz_tam, raiz_bloco: n32(&b, 44), dados: inicio + dados, por_bloco, blocos, bits })
    }

    /// Le uma corrente de blocos, ate `max` bytes
    fn corrente(&self, inicio: u32, max: usize) -> Option<Vec<u8>> {
        let (mut tudo, mut bloco, mut pagina, mut qual) = (Vec::new(), inicio, [0; SETOR], u64::MAX);
        let um = self.por_bloco * SETOR;
        // De uma vez so: crescer aos poucos deixaria a memoria cheia de buracos
        tudo.try_reserve_exact(max.min(um * self.blocos as usize).next_multiple_of(um)).ok()?;
        while tudo.len() < max {
            // Fora da faixa e o fim. O `max` tambem para uma corrente em circulo.
            if bloco < 2 || bloco - 2 >= self.blocos { break; }
            let antes = tudo.len();
            tudo.try_reserve(um).ok()?;
            tudo.resize(antes + um, 0);
            self.d.le(self.dados + (bloco - 2) as u64 * self.por_bloco as u64, &mut tudo[antes..])?;
            // No FAT12, cada numero tem um byte e meio e pode ficar em dois setores
            let onde = bloco as usize * self.bits / 8;
            let mut n = 0;
            for i in 0..self.bits.div_ceil(8) {
                let setor = self.tabela + ((onde + i) / SETOR) as u64;
                if setor != qual { self.d.le(setor, &mut pagina)?; qual = setor; }
                n |= (pagina[(onde + i) % SETOR] as u32) << (8 * i);
            }
            bloco = match self.bits { 32 => n & 0x0FFF_FFFF, 12 => n >> (bloco % 2 * 4) & 0xFFF, _ => n };
        }
        tudo.truncate(max);
        Some(tudo)
    }

    /// `inicio` zero e a pasta de cima
    fn pasta(&self, inicio: u32) -> Option<Vec<Arquivo>> {
        const MAX: usize = 2 << 20; // o limite do proprio FAT
        let bruto = if inicio != 0 {
            self.corrente(inicio, MAX)?
        } else if self.bits == 32 {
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
                    let inicio = n16(e, 26) | if self.bits == 32 { n16(e, 20) << 16 } else { 0 };
                    if curto != "." && curto != ".." { lista.push(Arquivo { nome, curto, pasta: e[11] & 0x10 != 0, tam: n32(e, 28) as usize, inicio }); }
                }
            }
        }
        Some(lista)
    }
}

enum Volume { Fat(Fat), Iso(iso::Iso) }

impl Volume {
    fn abre(d: Disco, inicio: u64) -> Option<Volume> {
        Fat::abre(d, inicio).map(Volume::Fat).or_else(|| iso::Iso::abre(d, inicio).map(Volume::Iso))
    }

    fn nome(&self) -> &'static str {
        match self { Volume::Fat(f) => match f.bits { 12 => "FAT12", 16 => "FAT16", _ => "FAT32" }, Volume::Iso(_) => "CD" }
    }

    fn raiz(&self) -> Arquivo {
        let (inicio, tam) = match self { Volume::Fat(_) => (0, 0), Volume::Iso(i) => i.raiz };
        Arquivo { nome: String::new(), curto: String::new(), pasta: true, tam, inicio }
    }

    fn pasta(&self, a: &Arquivo) -> Option<Vec<Arquivo>> { match self { Volume::Fat(f) => f.pasta(a.inicio), Volume::Iso(i) => i.pasta(a.inicio, a.tam) } }

    fn conteudo(&self, a: &Arquivo, max: usize) -> Option<Vec<u8>> {
        let tam = a.tam.min(max);
        match self { Volume::Fat(f) => f.corrente(a.inicio, tam), Volume::Iso(i) => i.le(a.inicio, tam) }
    }

    /// None se o caminho nao existir. A pasta de cima e o caminho vazio.
    fn acha(&self, caminho: &str) -> Option<Arquivo> {
        let mut aqui = self.raiz();
        for parte in caminho.split(['/', '\\']).filter(|p| !p.is_empty()) {
            if !aqui.pasta { return None; }
            aqui = self.pasta(&aqui)?.into_iter().find(|a| a.nome.eq_ignore_ascii_case(parte) || a.curto.eq_ignore_ascii_case(parte))?;
        }
        Some(aqui)
    }
}

/// Onde comecam as particoes: do GPT, do MBR, ou o disco inteiro
fn particoes(d: &Disco) -> Vec<u64> {
    let mut lista = vec![0];
    let mut b = [0; SETOR];
    if d.le(0, &mut b).is_none() || n16(&b, 510) != 0xAA55 { return lista; }
    let entradas = |b: &[u8]| -> [(u8, u64); 4] { core::array::from_fn(|i| (b[450 + i * 16], n32(b, 454 + i * 16) as u64)) };
    let mbr = entradas(&b);
    if mbr.iter().any(|p| p.0 == 0xEE) {
        if d.le(1, &mut b).is_none() || &b[..8] != b"EFI PART" { return lista; }
        let (onde, tam) = (n32(&b, 72) as u64, n32(&b, 84) as usize);
        let mut t = vec![0; 32 * SETOR];
        if tam < 128 || d.le(onde, &mut t).is_none() { return lista; }
        lista.extend(t.chunks_exact(tam).filter(|e| e[..16] != [0; 16]).map(|e| n32(e, 32) as u64 | (n32(e, 36) as u64) << 32));
        return lista;
    }
    for (tipo, inicio) in mbr.into_iter().filter(|p| p.0 != 0 && p.1 != 0) {
        if !matches!(tipo, 0x05 | 0x0F | 0x85) { lista.push(inicio); continue; }
        // Uma estendida guarda outras, cada uma dizendo onde esta a seguinte. O limite e para uma corrente em circulo.
        let mut aqui = inicio;
        for _ in 0..32 {
            if d.le(aqui, &mut b).is_none() || n16(&b, 510) != 0xAA55 { break; }
            let e = entradas(&b);
            if e[0].0 != 0 && e[0].1 != 0 { lista.push(aqui + e[0].1); }
            if e[1].1 == 0 { break; }
            aqui = inicio + e[1].1;
        }
    }
    lista
}

/// O formato de uma particao que o Pyxel ainda nao le, para poder dizer a pessoa o que e
fn estranho(d: &Disco, inicio: u64) -> Option<&'static str> {
    let mut b = [0; 8 * SETOR];
    d.le(inicio, &mut b).or_else(|| d.le(inicio, &mut b[..SETOR]))?;
    let tem = |onde: usize, o_que: &[u8]| b[onde..].starts_with(o_que);
    Some(match () {
        _ if tem(3, b"NTFS    ") => "NTFS, do Windows",
        _ if tem(3, b"EXFAT   ") => "exFAT, de pendrives grandes",
        _ if tem(3, b"-FVE-FS-") => "BitLocker, do Windows, com senha",
        _ if tem(1080, &[0x53, 0xEF]) => "ext, do Linux",
        _ if tem(0, b"XFSB") => "XFS, do Linux",
        _ if tem(0, b"hsqs") => "SquashFS, do Linux",
        _ if tem(4086, b"SWAPSPACE2") => "troca de memoria, do Linux",
        _ if tem(0, b"LUKS") => "LUKS, do Linux, com senha",
        _ if tem(32, b"NXSB") => "APFS, do Mac",
        _ if tem(1024, b"H+") || tem(1024, b"HX") => "HFS+, do Mac",
        _ if tem(1024, b"BD") => "HFS, dos Macs antigos",
        _ => {
            // O Btrfs se apresenta mais longe
            d.le(inicio + 128, &mut b[..SETOR])?;
            if &b[64..72] == b"_BHRfS_M" { "Btrfs, do Linux" } else { return None; }
        }
    })
}

/// Cada disco, e o que ha em cada particao dele. As que da para ler tem um numero, e o caminho `N:` leva a elas.
pub struct Mostra { pub tipo: &'static str, pub mb: u64, pub partes: Vec<(Option<usize>, &'static str)> }
pub fn mostra() -> Vec<Mostra> {
    let mut n = 0;
    discos().map(|d| Mostra {
        tipo: todos()[d.0].tipo(),
        mb: d.setores() >> 11,
        partes: particoes(&d).into_iter().filter_map(|p| match Volume::abre(d, p) {
            Some(v) => { n += 1; Some((Some(n), v.nome())) }
            None => estranho(&d, p).map(|e| (None, e)),
        }).collect(),
    }).collect()
}

fn volumes(discos: impl Iterator<Item = Disco>) -> impl Iterator<Item = Volume> {
    discos.flat_map(|d| particoes(&d).into_iter().filter_map(move |p| Volume::abre(d, p)))
}

const COM_NOME: [(&str, &str); 2] = [("pendrive", PENDRIVE), ("ssd", SSD)];

/// Se o caminho comeca pelo nome de um disco, e nao por uma pasta: `2:`, `pendrive`, `ssd2`
pub fn comeca_no_disco(caminho: &str) -> bool {
    caminho.split(['/', '\\']).next().is_some_and(|p| p.contains(':')) || COM_NOME.iter().any(|n| so_do(n.0, caminho).is_some())
}

// `pendrive/pasta`, ou `pendrive2/pasta` para o segundo, e o mesmo com `ssd`: qual deles, e o resto do caminho
fn so_do<'a>(tipo: &str, caminho: &'a str) -> Option<(usize, &'a str)> {
    let caminho = caminho.trim_start_matches(['/', '\\']);
    let (nome, resto) = caminho.split_once(['/', '\\']).unwrap_or((caminho, ""));
    let (comeco, numero) = nome.split_at_checked(tipo.len())?;
    if !comeco.eq_ignore_ascii_case(tipo) { return None; }
    let qual = if numero.is_empty() { 1 } else { numero.parse().ok().filter(|&n| n > 0)? };
    Some((qual - 1, resto))
}

// Procura em todas as particoes; vale a primeira que tiver o caminho. `2:pasta` procura so na segunda.
fn procura(caminho: &str) -> Option<(Volume, Arquivo)> {
    for (nome, tipo) in COM_NOME {
        let Some((qual, resto)) = so_do(nome, caminho) else { continue };
        let d = discos().filter(|d| todos()[d.0].tipo() == tipo).nth(qual)?;
        return volumes(core::iter::once(d)).find_map(|v| { let a = v.acha(resto)?; Some((v, a)) });
    }
    let (so, caminho) = match caminho.trim_start_matches('/').split_once(':') {
        Some((n, resto)) => (Some(n.parse::<usize>().ok()?.checked_sub(1)?), resto),
        None => (None, caminho),
    };
    if let Some(n) = so {
        let v = volumes(discos()).nth(n)?;
        let a = v.acha(caminho)?;
        return Some((v, a));
    }
    volumes(preferidos()).find_map(|v| { let a = v.acha(caminho)?; Some((v, a)) })
}

/// O arquivo ou a pasta, com o nome do jeito que esta no disco
pub fn acha(caminho: &str) -> Option<Arquivo> { procura(caminho).map(|a| a.1) }

/// O que ha em uma pasta
pub fn lista(caminho: &str) -> Option<Vec<Arquivo>> {
    let (v, a) = procura(caminho)?;
    if a.pasta { v.pasta(&a) } else { None }
}

/// Os primeiros `max` bytes de um arquivo, e o tamanho dele inteiro
pub fn le(caminho: &str, max: usize) -> Option<(Vec<u8>, usize)> {
    let (v, a) = procura(caminho)?;
    if a.pasta { return None; }
    v.conteudo(&a, max).map(|b| (b, a.tam))
}
