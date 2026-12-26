// O que e um arquivo: programa do Pyxel, texto, ou um driver ou programa de outro sistema.
// Os drivers de Linux, Windows e Mac sao reconhecidos, com as placas que atendem. Nao rodam: cada um
// chama milhares de funcoes de dentro do kernel dele. Nada aqui confia no arquivo, que pode estar estragado.
use alloc::{format, string::String, vec::Vec};

use super::pci::Placa;

/// Uma placa que o driver atende. None = qualquer uma.
#[derive(Clone, Copy, PartialEq)]
pub struct Atende { marca: Option<u16>, modelo: Option<u16>, classe: Option<u8>, tipo: Option<u8> }

#[derive(Default)]
pub struct Driver { pub sistema: &'static str, pub nome: String, pub descricao: String, pub detalhes: Vec<String>, pub atende: Vec<Atende>, pub usb: usize }

pub enum Tipo { Pyxel, Texto, Driver(Driver), Outro(&'static str), Desconhecido }

impl Atende {
    fn exato(marca: u16, modelo: u16) -> Self { Atende { marca: Some(marca), modelo: Some(modelo), classe: None, tipo: None } }
    pub fn serve(&self, p: &Placa) -> bool {
        self.marca.is_none_or(|v| v == p.marca) && self.modelo.is_none_or(|v| v == p.modelo) && self.classe.is_none_or(|v| v == p.classe) && self.tipo.is_none_or(|v| v == p.tipo)
            && *self != Atende { marca: None, modelo: None, classe: None, tipo: None }
    }
}

const TEXTO_MAX: usize = 100;
const ATENDE_MAX: usize = 4096;

// So o que a fonte da tela tem, e curto
fn limpa(s: &str) -> String { s.trim().chars().map(|c| if (' '..='~').contains(&c) { c } else { '?' }).take(TEXTO_MAX).collect() }

fn n16(b: &[u8], i: usize) -> Option<usize> { Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?) as usize) }
fn n32(b: &[u8], i: usize) -> Option<usize> { Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize) }
fn n64(b: &[u8], i: usize) -> Option<usize> { Some(u64::from_le_bytes(b.get(i..i.checked_add(8)?)?.try_into().ok()?) as usize) }
fn hexa(s: &str, n: usize) -> Option<u32> { s.get(..n).and_then(|s| u32::from_str_radix(s, 16).ok()) }
fn onde(b: &[u8], o_que: &[u8]) -> Option<usize> { b.windows(o_que.len()).position(|j| j == o_que) }

fn termina(nome: &str, fim: &str) -> bool { nome.len() >= fim.len() && nome.as_bytes()[nome.len() - fim.len()..].eq_ignore_ascii_case(fim.as_bytes()) }

pub fn identifica(nome: &str, b: &[u8]) -> Tipo {
    if b.starts_with(b"\x7fELF") { return elf(nome, b); }
    if b.starts_with(b"MZ") { return windows(nome, b).unwrap_or(Tipo::Outro("um programa do DOS")); }
    if let Some(t) = mac(nome, b, 0) { return t; }
    if [".ko.zst", ".ko.xz", ".ko.gz"].iter().any(|f| termina(nome, f)) {
        let mut d = Driver { sistema: "Linux", nome: limpa(&nome[..nome.rfind(".ko").unwrap_or(0)]), ..Driver::default() };
        d.detalhes.push(String::from("Esta comprimido. Descomprima no Linux para eu ver que placas ele atende."));
        return Tipo::Driver(d);
    }
    if termina(nome, ".sys") && b.starts_with(&[0xFF; 4]) { return Tipo::Driver(Driver { sistema: "DOS", nome: limpa(nome), ..Driver::default() }); }
    if termina(nome, ".inf") || termina(nome, ".plist") {
        let t = texto(b);
        if let Some(d) = if termina(nome, ".inf") { inf(nome, &t) } else { plist(&t) } { return Tipo::Driver(d); }
    }
    const MARCAS: [(&[u8], &str); 22] = [
        (b"PK\x03\x04", "um pacote ZIP (os apps do Android, os .jar e os documentos do Office tambem sao)"), (b"%PDF", "um documento PDF"),
        (b"\x89PNG", "uma imagem PNG"), (b"\xFF\xD8\xFF", "uma foto JPEG"), (b"GIF8", "uma imagem GIF"), (b"BM", "uma imagem BMP"),
        (b"!<arch>\ndebian", "um pacote do Debian ou Ubuntu"), (b"!<arch>", "uma biblioteca de programacao"), (b"\xED\xAB\xEE\xDB", "um pacote do Fedora"),
        (b"\x1F\x8B", "um arquivo comprimido, gzip"), (b"\xFD7zXZ", "um arquivo comprimido, xz"), (b"\x28\xB5\x2F\xFD", "um arquivo comprimido, zstd"),
        (b"BZh", "um arquivo comprimido, bzip2"), (b"7z\xBC\xAF", "um pacote 7-Zip"), (b"Rar!", "um pacote RAR"), (b"MSCF", "um pacote CAB, do Windows"),
        (b"\xD0\xCF\x11\xE0", "um instalador MSI ou documento antigo do Office"), (b"ID3", "uma musica MP3"), (b"OggS", "um audio Ogg"),
        (b"RIFF", "um audio WAV ou video AVI"), (b"\xCA\xFE\xBA\xBE", "um programa Java"), (b"fLaC", "uma musica FLAC"),
    ];
    // Um texto pode comecar com BM ou ID3
    let e_texto = !b.contains(&0) && b.iter().filter(|&&c| c < 32 && !matches!(c, 9 | 10 | 12 | 13 | 27)).count() * 50 <= b.len();
    if let Some(m) = MARCAS.iter().find(|m| b.starts_with(m.0) && !(e_texto && m.0.len() < 4)) { return Tipo::Outro(m.1); }
    if b.get(4..8) == Some(b"ftyp") { return Tipo::Outro("um video MP4"); }
    if e_texto || b.starts_with(&[0xFF, 0xFE]) { Tipo::Texto } else { Tipo::Desconhecido }
}

/// Texto de qualquer sistema: o Bloco de Notas ainda grava em UTF-16
pub fn texto(b: &[u8]) -> String {
    match b {
        [0xFF, 0xFE, resto @ ..] => char::decode_utf16(resto.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]))).map(|c| c.unwrap_or('?')).collect(),
        _ => String::from_utf8_lossy(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)).into_owned(),
    }
}

// ===== Linux =====
fn elf(nome: &str, b: &[u8]) -> Tipo {
    const REALOCAVEL: usize = 1;
    const PROGRAMA: usize = 2;
    const DE_64: u8 = 2;
    let de_64 = b.get(4) == Some(&DE_64);
    if b.get(5) != Some(&1) { return Tipo::Outro("um programa para outro tipo de processador"); }
    match n16(b, 16) {
        Some(REALOCAVEL) => modulo(nome, b, de_64).map_or(Tipo::Outro("um pedaco de programa, de quem programa"), Tipo::Driver),
        // Os do Pyxel sao os unicos que nao precisam de um interprete nem de um lugar certo
        Some(PROGRAMA) => Tipo::Outro("um programa do Linux"),
        _ if !de_64 || tem_interprete(b).unwrap_or(false) => Tipo::Outro("um programa do Linux"),
        _ => Tipo::Pyxel,
    }
}

fn tem_interprete(b: &[u8]) -> Option<bool> {
    let (inicio, tam, n) = (n64(b, 32)?, n16(b, 54)?, n16(b, 56)?);
    Some((0..n).any(|i| inicio.checked_add(i * tam).and_then(|p| n32(b, p)) == Some(3)))
}

fn modulo(nome: &str, b: &[u8], de_64: bool) -> Option<Driver> {
    let (secoes, tam, n, nomes) = if de_64 { (n64(b, 40)?, n16(b, 58)?, n16(b, 60)?, n16(b, 62)?) } else { (n32(b, 32)?, n16(b, 46)?, n16(b, 48)?, n16(b, 50)?) };
    let secao = |i: usize| -> Option<(usize, &[u8])> {
        let s = secoes.checked_add(i.checked_mul(tam)?)?;
        let (onde, quanto) = if de_64 { (n64(b, s.checked_add(24)?)?, n64(b, s.checked_add(32)?)?) } else { (n32(b, s.checked_add(16)?)?, n32(b, s.checked_add(20)?)?) };
        Some((n32(b, s)?, b.get(onde..onde.checked_add(quanto)?)?))
    };
    let lista = secao(nomes)?.1;
    let info = (0..n).filter_map(&secao).find(|(n, _)| lista.get(*n..).is_some_and(|l| l.starts_with(b".modinfo\0")))?.1;
    let mut d = Driver { sistema: "Linux", nome: limpa(nome.split(".ko").next().unwrap_or(nome)), ..Driver::default() };
    for linha in info.split(|&c| c == 0) {
        let Some((chave, valor)) = core::str::from_utf8(linha).ok().and_then(|l| l.split_once('=')) else { continue };
        match chave {
            "name" => d.nome = limpa(valor),
            "description" => d.descricao = limpa(valor),
            "vermagic" => d.detalhes.push(format!("Feito para o Linux {}", limpa(valor.split(' ').next().unwrap_or("")))),
            "license" => d.detalhes.push(format!("Licenca: {}", limpa(valor))),
            "alias" if valor.starts_with("usb:") => d.usb += 1,
            "alias" => if let Some(a) = valor.strip_prefix("pci:").and_then(apelido) { if d.atende.len() < ATENDE_MAX { d.atende.push(a); } },
            _ => {}
        }
    }
    Some(d)
}

// v00008086d0000100Esv*sd*bc*sc*i*
fn apelido(s: &str) -> Option<Atende> {
    let campo = |s: &str, nome: &str, n: usize| -> Option<Option<u32>> {
        let r = s.strip_prefix(nome)?;
        if r.starts_with('*') { Some(None) } else { hexa(r, n).map(Some) }
    };
    let d = s.find('d')?;
    let bc = s.rfind("bc")?;
    let sc = s.rfind("sc")?;
    Some(Atende {
        marca: campo(s, "v", 8)?.map(|v| v as u16), modelo: campo(s.get(d..)?, "d", 8)?.map(|v| v as u16),
        classe: campo(s.get(bc..)?, "bc", 2)?.map(|v| v as u8), tipo: campo(s.get(sc..)?, "sc", 2)?.map(|v| v as u8),
    })
}

// ===== Windows =====
fn windows(nome: &str, b: &[u8]) -> Option<Tipo> {
    const NATIVO: usize = 1;
    let pe = n32(b, 0x3C)?;
    let marca = b.get(pe..pe.checked_add(4)?)?;
    let sem_fim = || limpa(nome.rsplit_once('.').map_or(nome, |n| n.0));
    if marca.starts_with(b"LE") || marca.starts_with(b"LX") {
        let mut d = Driver { sistema: "Windows 95 e 98", nome: sem_fim(), ..Driver::default() };
        d.detalhes.push(String::from("Do tipo VxD"));
        return Some(Tipo::Driver(d));
    }
    if marca.starts_with(b"NE") {
        if termina(nome, ".drv") { return Some(Tipo::Driver(Driver { sistema: "Windows 3.x", nome: sem_fim(), ..Driver::default() })); }
        return Some(Tipo::Outro("um programa do Windows 3.x"));
    }
    if marca != b"PE\0\0" { return None; }
    let (maquina, jeito, para) = (n16(b, pe + 4)?, n16(b, pe + 22)?, n16(b, pe + 92)?);
    match para {
        NATIVO => {}
        10..=13 => return Some(Tipo::Outro("um programa da UEFI, que roda antes do sistema")),
        _ if jeito & 0x2000 != 0 => return Some(Tipo::Outro("uma biblioteca do Windows (DLL)")),
        _ => return Some(Tipo::Outro("um programa do Windows")),
    }
    let mut d = Driver { sistema: "Windows", nome: sem_fim(), ..Driver::default() };
    d.descricao = versao(b, "FileDescription").unwrap_or_default();
    if let Some(v) = versao(b, "CompanyName") { d.detalhes.push(format!("Feito por: {v}")); }
    d.detalhes.push(format!("Para processadores de {} bits", match maquina { 0x8664 => "64", 0x14C => "32", 0xAA64 => "64 (ARM)", _ => "outros" }));
    d.detalhes.push(String::from("As placas que ele atende ficam no arquivo .inf que vem junto"));
    Some(Tipo::Driver(d))
}

// As informacoes de versao guardam nome e valor em UTF-16, separados por zeros
fn versao(b: &[u8], chave: &str) -> Option<String> {
    let procurada: Vec<u8> = chave.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let valor = b.get(onde(b, &procurada)? + procurada.len()..)?;
    let letras = valor.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).enumerate().skip_while(|&(i, c)| c == 0 && i < 4).map(|c| c.1).take_while(|&c| c != 0).take(TEXTO_MAX);
    let s = limpa(&char::decode_utf16(letras).map(|c| c.unwrap_or('?')).collect::<String>());
    (!s.is_empty()).then_some(s)
}

fn inf(nome: &str, t: &str) -> Option<Driver> {
    let maiusculo = t.to_ascii_uppercase();
    if !maiusculo.contains("[VERSION]") { return None; }
    let mut d = Driver { sistema: "Windows", nome: limpa(nome), ..Driver::default() };
    // `Provider = %Nome%`: o nome de verdade esta mais abaixo
    let valor = |chave: &str| t.lines().filter_map(|l| l.split_once('=')).find(|l| l.0.trim().eq_ignore_ascii_case(chave)).map(|l| l.1.split(';').next().unwrap_or("").trim().trim_matches('"'));
    let resolve = |v: &str| limpa(v.strip_prefix('%').and_then(|v| v.strip_suffix('%')).and_then(valor).unwrap_or(v));
    if let Some(v) = valor("Provider") { d.detalhes.push(format!("Feito por: {}", resolve(v))); }
    if let Some(v) = valor("Class") { d.detalhes.push(format!("Tipo: {}", resolve(v))); }
    if let Some(v) = valor("DriverVer") { d.detalhes.push(format!("Versao: {}", limpa(v))); }
    for (i, _) in maiusculo.match_indices("PCI\\VEN_").take(ATENDE_MAX) {
        let s = &maiusculo[i + 8..];
        let modelo = s.get(4..9).filter(|m| *m == "&DEV_").and_then(|_| s.get(9..)).and_then(|m| hexa(m, 4));
        if let (Some(v), Some(m)) = (hexa(s, 4), modelo) {
            let a = Atende::exato(v as u16, m as u16);
            if !d.atende.contains(&a) { d.atende.push(a); }
        }
    }
    d.usb = maiusculo.matches("USB\\VID_").count();
    Some(d)
}

// ===== Mac =====
fn mac(nome: &str, b: &[u8], nivel: u8) -> Option<Tipo> {
    const EXTENSAO: usize = 11;
    match b.get(..4)? {
        // Um pacote com o mesmo programa para varios processadores. Um programa Java comeca igual, mas com um numero grande.
        [0xCA, 0xFE, 0xBA, 0xBE] if nivel == 0 && u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) < 20 => {
            let inicio = u32::from_be_bytes(b.get(16..20)?.try_into().ok()?) as usize;
            mac(nome, b.get(inicio..)?, 1)
        }
        [0xCF | 0xCE, 0xFA, 0xED, 0xFE] => Some(if n32(b, 12)? == EXTENSAO {
            let mut d = Driver { sistema: "Mac", nome: limpa(nome), ..Driver::default() };
            d.detalhes.push(String::from("As placas que ele atende ficam no Info.plist que vem junto"));
            Tipo::Driver(d)
        } else { Tipo::Outro("um programa do Mac") }),
        [0xFE, 0xED, 0xFA, 0xCE | 0xCF] => Some(Tipo::Outro("um programa dos Macs antigos, PowerPC")),
        _ => None,
    }
}

/// O Info.plist de uma pasta .kext
fn plist(t: &str) -> Option<Driver> {
    let depois = |chave: &str| -> Option<&str> {
        let i = t.find(&format!("<key>{chave}</key>"))?;
        let r = &t[i..];
        let a = r.find("<string>")? + 8;
        Some(&r[a..a + r[a..].find("</string>")?])
    };
    if depois("CFBundlePackageType") != Some("KEXT") && !t.contains("<key>IOKitPersonalities</key>") { return None; }
    let mut d = Driver { sistema: "Mac", nome: limpa(depois("CFBundleIdentifier").or(depois("CFBundleName")).unwrap_or("sem nome")), ..Driver::default() };
    d.descricao = depois("CFBundleGetInfoString").map(limpa).unwrap_or_default();
    if let Some(v) = depois("CFBundleVersion") { d.detalhes.push(format!("Versao: {}", limpa(v))); }
    for chave in ["IOPCIMatch", "IOPCIPrimaryMatch"] {
        for (i, _) in t.match_indices(&format!("<key>{chave}</key>")) {
            let r = &t[i..];
            let Some(v) = r.find("<string>").and_then(|a| Some(&r[a + 8..a + 8 + r[a + 8..].find("</string>")?])) else { continue };
            // 0x100e8086: o modelo e depois a marca. Pode ter uma mascara, `&0xffff0000`.
            for um in v.split_whitespace() {
                let mut partes = um.split('&').map(|n| hexa(n.trim_start_matches("0x").trim_start_matches("0X"), 8));
                let (Some(Some(n)), mascara) = (partes.next(), partes.next().flatten().unwrap_or(u32::MAX)) else { continue };
                if d.atende.len() < ATENDE_MAX {
                    d.atende.push(Atende { marca: (mascara as u16 == 0xFFFF).then_some(n as u16), modelo: (mascara >> 16 == 0xFFFF).then_some((n >> 16) as u16), classe: None, tipo: None });
                }
            }
        }
    }
    d.usb = t.matches("<key>idProduct</key>").count();
    Some(d)
}
