//! Instala, atualiza e abre o Claude Code.
//!
//! O programa e da Anthropic e nao pode ser redistribuido, entao ele nao vem na
//! imagem: e baixado do pacote oficial no npm na primeira vez que alguem usa.
use crate::{casa, entrar, ip, saida, Resultado, CIANO, NORMAL};
use serde_json::Value;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::io::{IsTerminal, Read};
use std::{env, fs, thread, time::{Duration, Instant}};

const PACOTE: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/latest";
const ORIGEM: &str = "https://registry.npmjs.org/";

fn pasta() -> PathBuf { casa().join(".local/share/pyxel/claude") }
pub fn programa() -> PathBuf { pasta().join("atual/claude") }

pub fn abre(args: &[String]) -> Resultado {
    if !programa().exists() {
        println!("{CIANO}Primeira vez: vou baixar o Claude Code (uns 160 MB).{NORMAL}");
        instala()?;
    }
    carrega(true);
    // Com argumentos e uso avancado, como `claude --version`: vai direto.
    if args.is_empty() && !entrou() {
        entra()?;
    }
    if args.is_empty() && env::current_dir().ok() == Some(casa()) {
        let projetos = casa().join("projetos");
        fs::create_dir_all(&projetos).map_err(|e| e.to_string())?;
        env::set_current_dir(projetos).map_err(|e| e.to_string())?;
    }
    // Quem atualiza e o comando `atualizar`.
    let e = Command::new(programa()).args(args).env("DISABLE_AUTOUPDATER", "1").exec();
    Err(format!("Não consegui abrir o Claude Code: {e}"))
}

/// O programa tem uns 320 MB. Lido em ordem ele vem mais rapido do pendrive do que aos
/// pedacos, e da para mostrar o quanto falta. Se ja estiver na memoria, nem aparece.
fn carrega(mostra: bool) {
    let Ok(mut f) = fs::File::open(programa()) else { return };
    let total = f.metadata().map_or(0, |m| m.len());
    let livre = fs::read_to_string("/proc/meminfo").unwrap_or_default().lines()
        .find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    if total == 0 || livre < total * 3 {
        return;
    }
    let mostra = mostra && std::io::stderr().is_terminal();
    let inicio = Instant::now();
    let (mut lido, mut mostrado) = (0, None);
    let mut buf = vec![0; 1 << 20];
    while let Ok(n) = f.read(&mut buf) {
        if n == 0 { break; }
        lido += n as u64;
        let parte = lido * 100 / total;
        if mostra && inicio.elapsed() > Duration::from_millis(400) && mostrado != Some(parte) {
            eprint!("\r{CIANO}Abrindo o Claude... {parte}%{NORMAL}");
            mostrado = Some(parte);
        }
    }
    if mostrado.is_some() { eprint!("\r\x1b[K"); }
}

/// Logo depois do boot, para o primeiro `claude` abrir rapido.
pub fn adianta() { carrega(false); }

pub fn entrou() -> bool {
    let p = programa();
    let Ok(s) = Command::new(p).args(["auth", "status"]).output() else { return false };
    serde_json::from_slice::<Value>(&s.stdout).is_ok_and(|v| v["loggedIn"] == true)
}

pub fn entra() -> Resultado {
    if !programa().exists() {
        instala()?;
    }
    espera_rede()?;
    entrar::entra(&programa())
}

pub fn atualiza() -> Resultado {
    println!("Procurando versão nova do Claude Code...");
    instala()
}

pub fn espera_rede() -> Resultado {
    for i in 0..20 {
        if ip().is_some() { return Ok(()); }
        if i == 0 { println!("Esperando a rede..."); }
        thread::sleep(Duration::from_secs(1));
    }
    Err("Sem rede. Ligue o cabo ou digite wifi, e tente de novo.".into())
}

fn instala() -> Resultado {
    espera_rede()?;
    let dados = saida(&["curl", "-fsSL", "--proto", "=https", "--retry", "3", "--max-time", "60", PACOTE])
        .ok_or("Não consegui falar com o site do Claude Code. Confira a internet com: rede")?;
    let v: Value = serde_json::from_str(&dados).map_err(|e| e.to_string())?;
    let texto = |v: &Value| v.as_str().map(str::to_string).ok_or("Resposta inesperada do site do Claude Code.");
    let (versao, url, soma) = (texto(&v["version"])?, texto(&v["dist"]["tarball"])?, texto(&v["dist"]["integrity"])?);
    if !versao_valida(&versao) || !url.starts_with(ORIGEM) {
        return Err("Resposta inesperada do site do Claude Code.".into());
    }
    let destino = pasta().join(&versao);
    let atual = pasta().join("atual");
    if fs::read_link(&atual).is_ok_and(|a| a == Path::new(&versao)) && destino.join("claude").exists() {
        println!("O Claude Code já está na última versão ({versao}).");
        return Ok(());
    }

    let temp = pasta().join("baixando");
    let _ = fs::remove_dir_all(&temp);
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let pacote = temp.join("pacote.tgz");
    let resultado = baixa(&url, &pacote, &soma, &temp).and_then(|_| {
        let _ = fs::remove_file(&pacote);
        let _ = fs::remove_dir_all(&destino);
        fs::rename(&temp, &destino).map_err(|e| e.to_string())?;
        // Troca o atalho de uma vez, para nunca ficar sem versao nenhuma.
        let novo = pasta().join("atual.novo");
        let _ = fs::remove_file(&novo);
        std::os::unix::fs::symlink(&versao, &novo).map_err(|e| e.to_string())?;
        fs::rename(&novo, &atual).map_err(|e| e.to_string())
    });
    if let Err(e) = resultado {
        let _ = fs::remove_dir_all(&temp);
        return Err(e);
    }
    limpa_antigas(&versao);
    println!("Claude Code {versao} instalado.");
    Ok(())
}

fn baixa(url: &str, pacote: &Path, soma: &str, temp: &Path) -> Resultado {
    let p = pacote.to_str().ok_or("Pasta inválida.")?;
    let ok = Command::new("curl").args(["-fL", "--proto", "=https", "--retry", "3", "--progress-bar", "-o", p, url])
        .status().is_ok_and(|s| s.success());
    if !ok {
        return Err("O download parou no meio. Tente de novo.".into());
    }
    let esperado = soma.strip_prefix("sha512-").and_then(base64).ok_or("O site não informou como conferir o download.")?;
    let hex: String = esperado.iter().map(|b| format!("{b:02x}")).collect();
    if saida(&["sha512sum", p]).is_none_or(|s| s.split(' ').next() != Some(&hex)) {
        return Err("O download veio diferente do original e foi descartado. Tente de novo.".into());
    }
    let ok = Command::new("tar").args(["-xzf", p, "--strip-components=1", "--no-same-owner", "-C"]).arg(temp)
        .status().is_ok_and(|s| s.success());
    if !ok || !temp.join("claude").exists() {
        return Err("Não consegui abrir o pacote. Veja se há espaço no disco com: sobre".into());
    }
    Ok(())
}

fn versao_valida(v: &str) -> bool {
    v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

/// Uma janela aberta ainda pode estar usando a versao anterior; no Linux apagar e seguro.
fn limpa_antigas(versao: &str) {
    for e in fs::read_dir(pasta()).into_iter().flatten().flatten() {
        let nome = e.file_name();
        if nome != versao && versao_valida(&nome.to_string_lossy()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn base64(t: &str) -> Option<Vec<u8>> {
    let (mut saida, mut acumulado, mut bits) = (Vec::new(), 0u32, 0);
    for c in t.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acumulado = acumulado << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            saida.push((acumulado >> bits) as u8);
        }
    }
    Some(saida)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn confere_entradas() {
        assert_eq!(base64("UHl4ZWw=").unwrap(), b"Pyxel");
        assert!(base64("a b").is_none());
        assert!(versao_valida("2.1.358"));
        assert!(!versao_valida("../x") && !versao_valida("atual") && !versao_valida("1/2"));
    }
}
