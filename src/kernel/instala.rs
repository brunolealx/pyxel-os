// Instala o Claude Code: baixa do lugar oficial, confere, abre o pacote, e guarda em `programas/claude-code`, com a
// biblioteca e o shell de que ele precisa. Nada disso vem com o Pyxel. Quem chama e so o terminal.
use alloc::{format, string::String, vec::Vec};

use super::cripto::sha512::sha512;
use super::http::Endereco;
use super::{casa, disco, internet, memoria, pacote};
use crate::diz;

type Feito<T = ()> = Result<T, &'static str>;
pub const NOME: &str = "claude-code";
const DO_CLAUDE: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64-musl/latest";
const DAS_PECAS: &str = "https://dl-cdn.alpinelinux.org/alpine/latest-stable/main/x86_64/";
const MB_LIVRES: usize = 700;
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

fn pasta(c: &str) -> Feito { if disco::acha(c).is_some_and(|a| a.pasta) { Ok(()) } else { disco::cria_pasta(c) } }

fn guarda(c: &str, dados: &[u8]) -> Feito {
    match disco::para_escrever(c)? { Some(l) => l.troca(c, dados), None => disco::cria(c, dados) }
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
    if memoria::livres() / 256 < MB_LIVRES { return Err("O Claude Code precisa de um computador com pelo menos 2 GB de memoria."); }
    let raiz = format!("{}/{NOME}", casa::PROGRAMAS);
    for c in [casa::PROGRAMAS, &raiz, &format!("{raiz}/lib"), &format!("{raiz}/bin"), &format!("{raiz}/usr"), &format!("{raiz}/usr/lib")] { pasta(c)?; }

    diz!("  1 de 3: as pecas que ele usa");
    let lista = baixa(DAS_PECAS)?;
    let lista = String::from_utf8_lossy(&lista);
    for (nome, arquivos) in PECAS {
        let p = baixa(&format!("{DAS_PECAS}{}", versao(&lista, nome).ok_or("Nao achei uma das pecas no site do Alpine.")?))?;
        let tar = pacote::abre(&p, 64 << 20)?;
        for (dentro, fora) in arquivos { guarda(&format!("{raiz}/{fora}"), pacote::acha(&tar, dentro).ok_or("Uma das pecas veio sem o que eu esperava.")?)?; }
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

    diz!("  3 de 3: guardando no disco. Nao desligue");
    guarda(&format!("{raiz}/{}", casa::PROGRAMA), pacote::acha(&tar, "package/claude").ok_or("O pacote veio sem o programa.")?)?;
    // A ficha por ultimo: sem ela, uma instalacao pela metade nao aparece como programa
    guarda(&format!("{raiz}/{}", casa::FICHA), b"para = linux\n")?;
    diz!("  Pronto! Claude Code {versao} instalado.");
    Ok(())
}
