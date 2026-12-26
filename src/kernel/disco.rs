// Discos, e os arquivos deles. O driver de cada tipo de disco fica em `disco/`. So o virtio e o pendrive tem
// uma ordem que escreve: os discos de dentro do computador, com o Windows da pessoa, sao so para leitura.
use alloc::{boxed::Box, collections::BTreeSet, string::String, vec, vec::Vec};
use core::ptr::addr_of_mut;

pub use grava::{nome_serve, Feito};

use super::nvme::{self, Nvme};
use super::pendrive::{self, Pendrive};

mod cd;
mod exfat;
mod grava;
mod ide;
mod iso;
mod ntfs;
mod sata;
mod virtio;

/// O setor que o resto do kernel conhece. O do disco pode ser maior: quem converte e `Disco::le`.
pub const SETOR: usize = 512;
pub const SETOR_MAX: usize = 4096;
/// Os tamanhos de setor que um disco pode ter
pub fn setor_serve(tam: usize) -> bool { (SETOR..=SETOR_MAX).contains(&tam) && tam.is_power_of_two() }

/// O que todo driver de disco sabe fazer
trait Leitor {
    fn tipo(&self) -> &'static str;
    /// O tamanho do setor dele. `setores` e `le` contam nestes, e nos maiores que o do kernel nao se escreve.
    fn setor(&self) -> usize { SETOR }
    fn setores(&self) -> u64;
    /// So setores inteiros, e que existam: quem confere e `Disco::le`
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()>;
    fn grava(&self) -> bool { false }
    fn escreve(&mut self, _setor: u64, _de: &[u8]) -> Option<()> { None }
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
    fn setor(&self) -> usize { self.setor }
    fn setores(&self) -> u64 { self.setores }
    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> { Pendrive::le(self, setor, para) }
    fn grava(&self) -> bool { self.setor == SETOR }
    fn escreve(&mut self, setor: u64, de: &[u8]) -> Option<()> { Pendrive::escreve(self, setor, de) }
}

impl Leitor for Nvme {
    fn tipo(&self) -> &'static str { SSD }
    fn setor(&self) -> usize { self.setor }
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
struct Tamanho { setor: usize, setores: u64, usa_48: bool }
impl Tamanho {
    fn le(v: &[u8; SETOR]) -> Option<Self> {
        let palavra = |i: usize| n16(v, i * 2) as u64;
        // So os de setor maior que o comum dizem o tamanho dele, em palavras
        let setor = if palavra(106) & 0xD000 == 0x5000 { (palavra(117) | palavra(118) << 16) as usize * 2 } else { SETOR };
        let usa_48 = palavra(83) & 1 << 10 != 0;
        let setores = if usa_48 { (0..4).map(|i| palavra(100 + i) << (16 * i)).sum() } else { palavra(60) | palavra(61) << 16 };
        (setores != 0 && setor_serve(setor)).then_some(Tamanho { setor, setores, usa_48 })
    }
}

#[derive(Clone, Copy)]
struct Disco(usize);
impl Disco {
    fn setores(&self) -> u64 { todos()[self.0].setores().saturating_mul(self.vezes()) }
    /// Quantos setores do kernel cabem em um do disco
    fn vezes(&self) -> u64 { (todos()[self.0].setor() / SETOR) as u64 }
    fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        if para.len() % SETOR != 0 || setor.checked_add((para.len() / SETOR) as u64)? > self.setores() { return None; }
        let (d, v) = (&mut todos()[self.0], self.vezes());
        if v == 1 { return d.le(setor, para); }
        // As pontas podem ser so um pedaco de um setor dele; o meio vai direto
        let um = d.setor();
        let (mut s, mut resto, mut junto) = (setor, para, [0; SETOR_MAX]);
        while !resto.is_empty() {
            let dentro = (s % v) as usize * SETOR;
            let n = if dentro == 0 && resto.len() >= um { resto.len() / um * um } else { resto.len().min(um - dentro) };
            let (agora, depois) = resto.split_at_mut(n);
            if dentro == 0 && n >= um { d.le(s / v, agora)?; } else {
                d.le(s / v, &mut junto[..um])?;
                agora.copy_from_slice(&junto[dentro..dentro + n]);
            }
            s += (n / SETOR) as u64;
            resto = depois;
        }
        Some(())
    }
    fn grava(&self) -> bool { todos()[self.0].grava() }
    fn escreve(&self, setor: u64, de: &[u8]) -> Option<()> {
        if de.len() % SETOR != 0 || setor.checked_add((de.len() / SETOR) as u64)? > self.setores() { return None; }
        if self.vezes() != 1 { return None; }
        todos()[self.0].escreve(setor, de)
    }
}

fn n16(b: &[u8], i: usize) -> u32 { u16::from_le_bytes([b[i], b[i + 1]]) as u32 }
fn n32(b: &[u8], i: usize) -> u32 { n16(b, i) | n16(b, i + 2) << 16 }

#[derive(Clone)]
pub struct Arquivo { pub nome: String, curto: String, pub pasta: bool, pub tam: usize, inicio: u32, /** No FAT, os itens dele na pasta, do primeiro ao depois do ultimo. No exFAT, se os blocos estao em fila, e quanto foi escrito. */ lugar: (usize, usize), protegido: bool }

/// Uma particao FAT: a dos disquetes (12), dos discos antigos (16) e dos pendrives (32)
struct Fat { d: Disco, tabela: u64, raiz: u64, raiz_tam: usize, raiz_bloco: u32, dados: u64, por_bloco: usize, blocos: u32, bits: usize,
    // O que so a gravacao usa
    inicio: u64, total: u64, tabelas: u32, tabela_tam: u32, anota: Option<u64>, certo: bool, do_qemu: bool }

impl Fat {
    fn abre(d: Disco, inicio: u64) -> Option<Fat> {
        let mut b = [0; SETOR];
        d.le(inicio, &mut b)?;
        // Os numeros dele contam em setores do proprio FAT, que podem ser maiores que os do kernel
        if n16(&b, 510) != 0xAA55 || !setor_serve(n16(&b, 11) as usize) { return None; }
        let v = n16(&b, 11) / SETOR as u32;
        let (por_bloco, tabelas) = (b[13] as usize * v as usize, b[16] as u32);
        if !por_bloco.is_power_of_two() || tabelas == 0 { return None; }
        let de_32 = n16(&b, 22) == 0;
        let tabela_tam = if de_32 { n32(&b, 36) } else { n16(&b, 22) }.checked_mul(v)?;
        let total = if n16(&b, 19) != 0 { n16(&b, 19) } else { n32(&b, 32) } as u64 * v as u64;
        let raiz_tam = (n16(&b, 17) as usize * 32).div_ceil(SETOR * v as usize) * v as usize;
        let reservados = (n16(&b, 14) * v) as u64;
        let raiz = reservados + tabelas as u64 * tabela_tam as u64;
        let dados = raiz + raiz_tam as u64;
        let blocos = (total.checked_sub(dados)? / por_bloco as u64) as u32;
        let bits = match blocos { _ if de_32 => 32, ..4085 => 12, 4085..65525 => 16, _ => return None };
        Some(Fat { d, tabela: inicio + reservados, raiz: inicio + raiz, raiz_tam, raiz_bloco: n32(&b, 44), dados: inicio + dados, por_bloco, blocos, bits,
            inicio, total, tabelas, tabela_tam, anota: Some(n16(&b, 48)).filter(|&s| de_32 && (1..n16(&b, 14)).contains(&s)).map(|s| inicio + s as u64),
            certo: v == 1 && grava::combina(&b, blocos, bits, tabela_tam), do_qemu: b[if de_32 { 71 } else { 43 }..].starts_with(b"QEMU VVFAT") })
    }

    /// O que a tabela diz de um bloco: o seguinte, o fim, ou zero se estiver livre. `pagina` guarda o setor `qual`.
    fn proximo(&self, bloco: u32, pagina: &mut [u8; SETOR], qual: &mut u64) -> Option<u32> {
        // No FAT12, cada numero tem um byte e meio e pode ficar em dois setores
        let onde = bloco as usize * self.bits / 8;
        let mut n = 0;
        for i in 0..self.bits.div_ceil(8) {
            let setor = self.tabela + ((onde + i) / SETOR) as u64;
            if setor != *qual { self.d.le(setor, pagina)?; *qual = setor; }
            n |= (pagina[(onde + i) % SETOR] as u32) << (8 * i);
        }
        Some(match self.bits { 32 => n & 0x0FFF_FFFF, 12 => n >> (bloco % 2 * 4) & 0xFFF, _ => n })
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
            bloco = self.proximo(bloco, &mut pagina, &mut qual)?;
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
        let mut comeco = 0; // do nome longo
        for (i, e) in bruto.chunks_exact(32).enumerate() {
            if longo.is_empty() { comeco = i; }
            match (e[0], e[11]) {
                (0, _) => break,
                (0xE5, _) => longo.clear(),
                // Nome longo: vem antes do arquivo, em pedacos de 13 letras, do ultimo para o primeiro
                (n, 0x0F) => {
                    if n & 0x40 != 0 { longo.clear(); comeco = i; }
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
                    if curto != "." && curto != ".." { lista.push(Arquivo { nome, curto, pasta: e[11] & 0x10 != 0, tam: n32(e, 28) as usize, inicio, lugar: (comeco, i + 1), protegido: e[11] & 5 != 0 }); }
                }
            }
        }
        Some(lista)
    }
}

enum Volume { Fat(Fat), Iso(iso::Iso), Ntfs(ntfs::Ntfs), Exfat(exfat::Exfat) }

impl Volume {
    fn abre(d: Disco, inicio: u64) -> Option<Volume> {
        Fat::abre(d, inicio).map(Volume::Fat).or_else(|| iso::Iso::abre(d, inicio).map(Volume::Iso)).or_else(|| ntfs::Ntfs::abre(d, inicio).map(Volume::Ntfs)).or_else(|| exfat::Exfat::abre(d, inicio).map(Volume::Exfat))
    }

    fn nome(&self) -> &'static str {
        match self { Volume::Fat(f) => match f.bits { 12 => "FAT12", 16 => "FAT16", _ => "FAT32" }, Volume::Iso(_) => "CD", Volume::Ntfs(_) => "NTFS, do Windows", Volume::Exfat(_) => "exFAT, so para leitura" }
    }

    fn raiz(&self) -> Arquivo {
        let (inicio, tam) = match self { Volume::Fat(_) => (0, 0), Volume::Iso(i) => i.raiz, Volume::Ntfs(n) => (n.raiz(), 0), Volume::Exfat(e) => (e.raiz(), 0) };
        Arquivo { nome: String::new(), curto: String::new(), pasta: true, tam, inicio, lugar: (0, 0), protegido: true }
    }

    fn pasta(&self, a: &Arquivo) -> Option<Vec<Arquivo>> { match self { Volume::Fat(f) => f.pasta(a.inicio), Volume::Iso(i) => i.pasta(a.inicio, a.tam), Volume::Ntfs(n) => n.pasta(a.inicio), Volume::Exfat(e) => e.pasta(a) } }

    fn conteudo(&self, a: &Arquivo, max: usize) -> Option<Vec<u8>> {
        let tam = a.tam.min(max);
        match self { Volume::Fat(f) => f.corrente(a.inicio, tam), Volume::Iso(i) => i.le(a.inicio, tam), Volume::Ntfs(n) => n.le(a.inicio, max), Volume::Exfat(e) => e.le(a, max) }
    }

    /// None se o caminho nao existir. A pasta de cima e o caminho vazio.
    fn acha(&self, caminho: &str) -> Option<Arquivo> {
        let mut aqui = self.raiz();
        for parte in caminho.split(['/', '\\']).filter(|p| !p.is_empty()) {
            if !aqui.pasta { return None; }
            aqui = self.pasta(&aqui)?.into_iter().find(|a| a.nome.eq_ignore_ascii_case(parte) || a.curto.eq_ignore_ascii_case(parte))?;
        }
        // O tamanho que a pasta do NTFS guarda pode ser antigo
        if let Volume::Ntfs(n) = self { if !aqui.pasta { if let Some(t) = n.tamanho(aqui.inicio) { aqui.tam = t; } } }
        Some(aqui)
    }
}

/// Onde comecam as particoes: do GPT, do MBR, ou o disco inteiro
fn particoes(d: &Disco) -> Vec<u64> {
    let mut lista = vec![0];
    // As listas contam em setores do disco
    let (mut b, v) = ([0; SETOR], d.vezes());
    if d.le(0, &mut b).is_none() || n16(&b, 510) != 0xAA55 { return lista; }
    let entradas = |b: &[u8]| -> [(u8, u64); 4] { core::array::from_fn(|i| (b[450 + i * 16], n32(b, 454 + i * 16) as u64 * v)) };
    let mbr = entradas(&b);
    if mbr.iter().any(|p| p.0 == 0xEE) {
        if d.le(v, &mut b).is_none() || &b[..8] != b"EFI PART" { return lista; }
        let (onde, tam) = (n32(&b, 72) as u64 * v, n32(&b, 84) as usize);
        let mut t = vec![0; 32 * SETOR];
        if tam < 128 || d.le(onde, &mut t).is_none() { return lista; }
        lista.extend(t.chunks_exact(tam).filter(|e| e[..16] != [0; 16]).map(|e| (n32(e, 32) as u64 | (n32(e, 36) as u64) << 32).saturating_mul(v)));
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
pub struct Mostra { pub tipo: &'static str, pub mb: u64, pub partes: Vec<(Option<usize>, &'static str)>, pub grava: bool }
pub fn mostra() -> Vec<Mostra> {
    let mut n = 0;
    discos().map(|d| Mostra {
        tipo: todos()[d.0].tipo(),
        mb: d.setores() >> 11,
        grava: d.grava(),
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

/// As particoes em que um caminho pode estar, na ordem de procurar, e o resto dele. `2:pasta` e so a segunda.
fn onde(caminho: &str) -> Option<(Vec<Volume>, &str)> {
    for (nome, tipo) in COM_NOME {
        let Some((qual, resto)) = so_do(nome, caminho) else { continue };
        // So contam os que tem algo que o Pyxel leia
        let v = discos().filter(|d| todos()[d.0].tipo() == tipo).map(|d| volumes(core::iter::once(d)).collect::<Vec<_>>()).filter(|v| !v.is_empty()).nth(qual)?;
        return Some((v, resto));
    }
    match caminho.trim_start_matches('/').split_once(':') {
        Some((n, resto)) => Some((vec![volumes(discos()).nth(n.parse::<usize>().ok()?.checked_sub(1)?)?], resto)),
        None => Some((volumes(preferidos()).collect(), caminho)),
    }
}

// Vale a primeira particao que tiver o caminho
fn procura(caminho: &str) -> Option<(Volume, Arquivo)> {
    let (volumes, caminho) = onde(caminho)?;
    volumes.into_iter().find_map(|v| { let a = v.acha(caminho)?; Some((v, a)) })
}

/// O arquivo ou a pasta, com o nome do jeito que esta no disco
pub fn acha(caminho: &str) -> Option<Arquivo> { procura(caminho).map(|a| a.1) }

/// O que ha em uma pasta, em todos os discos que tem ela. Com o mesmo nome, vale o que `acha` acharia.
pub fn lista(caminho: &str) -> Option<Vec<Arquivo>> {
    let (volumes, caminho) = onde(caminho)?;
    let mut tudo: Option<Vec<Arquivo>> = None;
    for v in volumes {
        let Some(l) = v.acha(caminho).filter(|a| a.pasta).and_then(|a| v.pasta(&a)) else { continue };
        let Some(ja) = &mut tudo else { tudo = Some(l); continue };
        let nomes: BTreeSet<String> = ja.iter().map(|a| a.nome.to_ascii_lowercase()).collect();
        ja.extend(l.into_iter().filter(|a| !nomes.contains(&a.nome.to_ascii_lowercase())));
    }
    tudo
}

/// Os primeiros `max` bytes de um arquivo, e o tamanho dele inteiro
pub fn le(caminho: &str, max: usize) -> Option<(Vec<u8>, usize)> {
    let (v, a) = procura(caminho)?;
    if a.pasta { return None; }
    v.conteudo(&a, max).map(|b| (b, a.tam))
}

fn limpo(caminho: &str) -> &str { caminho.trim_matches(['/', '\\']) }
fn separa(caminho: &str) -> (&str, &str) { let c = limpo(caminho); c.rfind(['/', '\\']).map_or(("", c), |i| (&c[..i], &c[i + 1..])) }

// As pastas de que o computador precisa para ligar
fn do_boot(caminho: &str) -> Feito {
    if limpo(caminho).split(['/', '\\']).next().is_some_and(|p| p.eq_ignore_ascii_case("efi")) { Err("A pasta EFI e a que liga o computador. Nela eu nao mexo.") } else { Ok(()) }
}

/// Uma particao em que da para gravar e que tenha a pasta do caminho: ela, a pasta, e o nome que falta
fn para_gravar(caminho: &str) -> Feito<(Fat, Arquivo, String)> {
    let (volumes, resto) = onde(caminho).ok_or("Nao achei esse disco.")?;
    do_boot(resto)?;
    let (pasta, nome) = separa(resto);
    let mut erro = "Nao achei a pasta em que isso vai ficar.";
    for v in volumes {
        let Some(p) = v.acha(pasta).filter(|p| p.pasta) else { continue };
        match v {
            Volume::Fat(f) if f.d.grava() && !f.do_qemu => return Ok((f, p, String::from(nome))),
            _ => erro = "Nao ha onde gravar: eu gravo em pendrives e em discos virtio com FAT. Veja com: disks",
        }
    }
    Err(erro)
}

/// Algo que ja existe, em um disco em que da para mexer: a particao, a pasta e ele
fn para_mexer(caminho: &str) -> Feito<(Fat, Arquivo, Arquivo)> {
    let (volumes, resto) = onde(caminho).ok_or("Nao achei esse disco.")?;
    do_boot(resto)?;
    let (v, a) = volumes.into_iter().find_map(|v| { let a = v.acha(resto)?; Some((v, a)) }).ok_or("Nao achei esse arquivo.")?;
    let p = v.acha(separa(resto).0).ok_or("Nao achei essa pasta.")?;
    let Volume::Fat(f) = v else { return Err("Nesse disco eu so leio.") };
    f.aceita()?;
    if a.lugar == (0, 0) { return Err("Isso e um disco inteiro."); }
    if a.protegido { return Err("Esse arquivo esta protegido contra mudancas."); }
    Ok((f, p, a))
}

/// Se da para criar isso, antes de ter o conteudo
pub fn pode_criar(caminho: &str) -> Feito {
    let (f, p, nome) = para_gravar(caminho)?;
    f.aceita()?;
    nome_serve(&nome)?;
    nao_repete(&f, &p, &nome, None)
}

/// Cria um arquivo novo
pub fn cria(caminho: &str, dados: &[u8]) -> Feito {
    let (f, p, nome) = para_gravar(caminho)?;
    nao_repete(&f, &p, &nome, None)?;
    f.grava_arquivo(p.inicio, &nome, None, dados)
}

pub fn cria_pasta(caminho: &str) -> Feito {
    let (f, p, nome) = para_gravar(caminho)?;
    nao_repete(&f, &p, &nome, None)?;
    f.cria_pasta(p.inicio, &nome).map(|_| ())
}

fn nao_repete(f: &Fat, p: &Arquivo, nome: &str, menos: Option<&Arquivo>) -> Feito {
    let ja = f.pasta(p.inicio).ok_or("Nao consegui ler essa pasta.")?;
    let igual = |a: &&Arquivo| (a.nome.eq_ignore_ascii_case(nome) || a.curto.eq_ignore_ascii_case(nome)) && menos.is_none_or(|m| m.lugar != a.lugar);
    if ja.iter().find(igual).is_some() { Err("Ja existe algo com esse nome ali.") } else { Ok(()) }
}

/// Troca o conteudo de um arquivo que ja existe
pub fn troca(caminho: &str, dados: &[u8]) -> Feito {
    let (f, p, a) = para_mexer(caminho)?;
    if a.pasta { return Err("Isso e uma pasta."); }
    f.grava_arquivo(p.inicio, "", Some(&a), dados)
}

const NIVEIS_MAX: usize = 32;
const COISAS_MAX: usize = 20_000;

/// Quantas coisas ha dentro de uma pasta, em todos os niveis. `serve` pode recusar qualquer uma, antes de se mexer em algo.
fn conta(v: &Volume, a: &Arquivo, nivel: usize, n: &mut usize, serve: &dyn Fn(&Arquivo) -> Feito) -> Feito {
    if nivel > NIVEIS_MAX { return Err("Ha pastas demais, uma dentro da outra."); }
    for f in v.pasta(a).ok_or("Nao consegui ler essa pasta.")? {
        serve(&f)?;
        *n += 1;
        if *n > COISAS_MAX { return Err("Ha coisas demais nessa pasta."); }
        if f.pasta { conta(v, &f, nivel + 1, n, serve)?; }
    }
    Ok(())
}

/// Se da para apagar, e quantas coisas vao junto
pub fn quantas_dentro(caminho: &str) -> Feito<usize> {
    let (f, _, a) = para_mexer(caminho)?;
    let mut n = 0;
    if a.pasta { conta(&Volume::Fat(f), &a, 0, &mut n, &|a| if a.protegido { Err("Ha um arquivo protegido nessa pasta.") } else { Ok(()) })?; }
    Ok(n)
}

/// Apaga, com tudo que houver dentro. Quem chama ja perguntou a pessoa.
pub fn apaga(caminho: &str) -> Feito {
    quantas_dentro(caminho)?;
    let (f, p, a) = para_mexer(caminho)?;
    fn tudo(f: &Fat, pasta: u32, a: &Arquivo, nivel: usize) -> Feito {
        if nivel > NIVEIS_MAX { return Err("Ha pastas demais, uma dentro da outra."); }
        if a.pasta { for d in f.pasta(a.inicio).ok_or("Nao consegui ler essa pasta.")? { tudo(f, a.inicio, &d, nivel + 1)?; } }
        f.apaga(pasta, a)
    }
    tudo(&f, p.inicio, &a, 0)
}

/// Se a pasta `a`, de `f`, esta no caminho `resto`: por uma pasta dentro dela mesma nunca acabaria
fn dentro_dela(f: &Volume, a: &Arquivo, resto: &str) -> Feito {
    let (pasta, _) = separa(resto);
    let fins = pasta.match_indices(['/', '\\']).map(|m| m.0).chain([pasta.len()]);
    if a.pasta && fins.into_iter().any(|i| f.acha(&pasta[..i]).is_some_and(|p| p.inicio == a.inicio)) { Err("Uma pasta nao pode ir para dentro dela mesma.") } else { Ok(()) }
}

/// Muda o nome ou a pasta. Entre discos diferentes, copia e depois apaga.
pub fn muda(de: &str, para: &str) -> Feito {
    let (f, p, a) = para_mexer(de)?;
    // Sem um disco dito no destino, fica no mesmo
    let resto = onde(para).ok_or("Nao achei esse disco.")?.1;
    do_boot(resto)?;
    let (pasta, nome) = separa(resto);
    let destino = Volume::Fat(f);
    let aqui = !comeca_no_disco(para) || para.split('/').next() == de.split('/').next();
    if let (true, Some(q), Volume::Fat(f)) = (aqui, destino.acha(pasta).filter(|q| q.pasta), &destino) {
        dentro_dela(&destino, &a, resto)?;
        nao_repete(f, &q, nome, Some(&a).filter(|_| q.inicio == p.inicio))?;
        return f.muda(p.inicio, &a, q.inicio, nome);
    }
    // Se algo nao puder ser apagado, melhor saber antes de copiar
    quantas_dentro(de)?;
    copia(de, para)?;
    apaga(de)
}

const COPIA_MAX: usize = 128 << 20;

fn cabe(a: &Arquivo) -> Feito { if !a.pasta && a.tam > COPIA_MAX { Err("Ha um arquivo de mais de 128 MB, e tao grandes eu ainda nao copio.") } else { Ok(()) } }

/// Copia um arquivo, ou uma pasta com tudo que houver dentro
pub fn copia(de: &str, para: &str) -> Feito {
    let (v, a) = procura(de).ok_or("Nao achei esse arquivo.")?;
    let (f, p, nome) = para_gravar(para)?;
    nao_repete(&f, &p, &nome, None)?;
    cabe(&a)?;
    if a.pasta { conta(&v, &a, 0, &mut 0, &cabe)?; }
    let mesmo = matches!(&v, Volume::Fat(o) if o.d.0 == f.d.0 && o.inicio == f.inicio);
    if mesmo { dentro_dela(&v, &a, onde(para).ok_or("Nao achei esse disco.")?.1)?; }
    fn tudo(v: &Volume, a: &Arquivo, f: &Fat, pasta: u32, nome: &str, nivel: usize) -> Feito {
        if nivel > NIVEIS_MAX { return Err("Ha pastas demais, uma dentro da outra."); }
        if !a.pasta {
            // O tamanho que a pasta do NTFS guarda pode ser antigo
            let tam = match v { Volume::Ntfs(n) => n.tamanho(a.inicio), _ => Some(a.tam) };
            let b = v.conteudo(a, COPIA_MAX).filter(|b| Some(b.len()) == tam).ok_or("Nao consegui ler um arquivo inteiro.")?;
            return f.grava_arquivo(pasta, nome, None, &b);
        }
        let nova = f.cria_pasta(pasta, nome)?;
        for d in v.pasta(a).ok_or("Nao consegui ler uma pasta.")? { tudo(v, &d, f, nova, &d.nome, nivel + 1)?; }
        Ok(())
    }
    tudo(&v, &a, &f, p.inicio, &nome, 0)
}
