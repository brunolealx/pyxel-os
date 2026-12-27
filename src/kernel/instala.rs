// Instala o Claude Code: baixa do lugar oficial, confere, abre o pacote, e guarda em `programas/claude-code`, com a
// biblioteca e o shell de que ele precisa. Nada disso vem com o Pyxel. Quem chama e so o terminal.
use alloc::{format, string::String, vec::Vec};

use super::cripto::sha512::sha512;
use super::http::Endereco;
use super::disco::Dados;
use super::{casa, internet, memoria, pacote};
use crate::diz;

type Feito<T = ()> = Result<T, &'static str>;
pub const NOME: &str = "claude-code";
const DO_CLAUDE: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64-musl/latest";
const DAS_PECAS: &str = "https://dl-cdn.alpinelinux.org/alpine/latest-stable/main/x86_64/";
const MB_LIVRES: usize = 700;
// Se o programa tambem for morar na memoria, ela guarda mais uma copia dele
const MB_NA_MEMORIA: usize = 1200;
const NO_DISCO: usize = 400 << 20;
const TAM_MAX: usize = 900 << 20;

// O pacote, e o que sai dele: o nome la dentro e o nome aqui
const PECAS: [(&str, &[(&str, &str)]); 5] = [
    ("musl", &[("lib/ld-musl-x86_64.so.1", "lib/ld-musl-x86_64.so.1"), ("lib/ld-musl-x86_64.so.1", "lib/libc.musl-x86_64.so.1")]),
    ("busybox", &[("bin/busybox", "bin/busybox")]),
    ("bash", &[("bin/bash", "bin/bash")]),
    ("readline", &[("usr/lib/libreadline.so.8", "usr/lib/libreadline.so.8")]),
    ("libncursesw", &[("usr/lib/libncursesw.so.6", "usr/lib/libncursesw.so.6")]),
];

pub fn instalado() -> bool { super::programa::em_pasta(&format!("programas/{NOME}")) }

fn baixa(onde: &str) -> Feito<Vec<u8>> { internet::baixa(&Endereco::le(onde)?) }

fn livre(mb: usize) -> bool { memoria::livres() / 256 >= mb }

/// Onde ele vai morar: em um disco com lugar ou, sem nenhum, na memoria
fn lugar(raiz: &str) -> Feito<Dados> {
    match Dados::com_lugar(NO_DISCO, &format!("{raiz}/{}", casa::PROGRAMA)) {
        Ok(Some(d)) => Ok(d),
        Err(()) => Err("Nao ha lugar para a versao nova ao lado da que ja esta no disco. Apague a antiga: delete programas/claude-code"),
        Ok(None) if !livre(MB_NA_MEMORIA) => Err("O Claude Code precisa de uns 400 MB livres em um pendrive ou, sem isso, de mais memoria."),
        Ok(None) => Dados::da_memoria().ok_or("Nao ha memoria para isso."),
    }
}

/// Sempre na mesma particao, mesmo que a pessoa ligue outro pendrive no meio
fn guarda(d: &Dados, c: &str, dados: &[u8]) -> Feito {
    let tenta = || { d.confere(true)?; if d.ve(c, true) == Err(2) { d.cria(c, false)?; } d.grava(c, dados) };
    tenta().map_err(|e: i64| match e { 28 => "Nao ha espaco no disco.", 12 => "Nao ha memoria para isso.", _ => "O disco nao aceitou a gravacao." })
}

/// O valor de um campo de texto do JSON. Os que interessam nao tem barras invertidas.
fn campo<'a>(json: &'a str, nome: &str) -> Option<&'a str> {
    let (_, resto) = json.split_once(&format!("\"{nome}\":\""))?;
    resto.split('"').next().filter(|v| !v.contains('\\'))
}

fn em_base64(b: &[u8]) -> String {
    const LETRAS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { s.push(if i <= c.len() { LETRAS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    s
}

/// `musl` leva a `musl-1.2.5-r9.apk`, que muda de nome a cada versao
fn versao<'a>(lista: &'a str, nome: &str) -> Option<&'a str> {
    lista.split("href=\"").skip(1).filter_map(|l| l.split('"').next())
        .find(|a| a.ends_with(".apk") && a.strip_prefix(nome).and_then(|r| r.strip_prefix('-')).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
}

pub fn claude() -> Feito {
    if !livre(MB_LIVRES) { return Err("O Claude Code precisa de um computador com pelo menos 2 GB de memoria."); }
    let raiz = format!("{}/{NOME}", casa::PROGRAMAS);
    let d = lugar(&raiz)?;
    if d.e_da_memoria() {
        diz!("  Ele nao cabe no seu disco, entao vai ficar so na memoria: ao desligar, ele some,");
        diz!("  e e preciso instalar de novo. O login e as conversas ficam no pendrive, se houver um.");
    }
    for p in ["lib", "bin", "usr/lib"] { d.prepara(&format!("{raiz}/{p}")).map_err(|_| "Nao consegui criar as pastas dele no disco.")?; }

    diz!("  1 de 3: as pecas que ele usa");
    let lista = baixa(DAS_PECAS)?;
    let lista = String::from_utf8_lossy(&lista);
    for (nome, arquivos) in PECAS {
        let p = baixa(&format!("{DAS_PECAS}{}", versao(&lista, nome).ok_or("Nao achei uma das pecas no site do Alpine.")?))?;
        let tar = pacote::abre(&p, 64 << 20)?;
        for (dentro, fora) in arquivos { guarda(&d, &format!("{raiz}/{fora}"), pacote::acha(&tar, dentro).ok_or("Uma das pecas veio sem o que eu esperava.")?)?; }
        diz!("  Guardei: {nome}");
    }

    diz!("  2 de 3: o Claude Code. Sao uns 160 MB, e pode demorar");
    let sobre = baixa(DO_CLAUDE)?;
    let sobre = core::str::from_utf8(&sobre).map_err(|_| "Nao entendi a resposta do site.")?;
    let (Some(onde), Some(certo), Some(versao)) = (campo(sobre, "tarball"), campo(sobre, "integrity").and_then(|i| i.strip_prefix("sha512-")), campo(sobre, "version")) else { return Err("Nao entendi a resposta do site."); };
    let p = baixa(onde)?;
    diz!("  Conferindo se chegou igual ao original...");
    if em_base64(&sha512(&p)) != certo { return Err("O Claude Code chegou diferente do original. Nao instalei."); }
    let tar = pacote::abre(&p, TAM_MAX)?;
    drop(p);

    diz!("  3 de 3: guardando. Nao desligue");
    guarda(&d, &format!("{raiz}/{}", casa::PROGRAMA), pacote::acha(&tar, "package/claude").ok_or("O pacote veio sem o programa.")?)?;
    // A ficha por ultimo: sem ela, uma instalacao pela metade nao aparece como programa
    guarda(&d, &format!("{raiz}/{}", casa::FICHA), b"para = linux\n")?;
    diz!("  Pronto! Claude Code {versao} instalado.");
    Ok(())
}
