//! Comandos do Pyxel na base Linux. Cada comando e um atalho para este programa.
mod claude;
mod discos;
mod entrar;
mod modulos;

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::{env, fs};

pub type Resultado = Result<(), String>;

pub const VERDE: &str = "\x1b[92m";
pub const CIANO: &str = "\x1b[96m";
pub const AMARELO: &str = "\x1b[93m";
pub const NORMAL: &str = "\x1b[0m";

const ATUALIZADOR: &str = "https://raw.githubusercontent.com/brunolealx/pyxel-os/main/linux/atualizar";

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().collect();
    let mut comando = args.remove(0).rsplit('/').next().unwrap_or_default().to_string();
    if comando == "pyxel" {
        comando = if args.is_empty() { "ajuda".into() } else { args.remove(0) };
    }
    let r = match comando.as_str() {
        "abertura" => { abertura(); Ok(()) }
        "ajuda" => { ajuda(); Ok(()) }
        "sobre" => { sobre(); Ok(()) }
        "oi" => { println!("{CIANO}Oi, Bruno! Agora eu tenho o Claude Code aqui dentro.\nDigite claude para conversar com ele.{NORMAL}"); Ok(()) }
        "rede" => rede(),
        "wifi" => troca_por(&["sudo", "nmtui", "connect"]),
        "teclado" => teclado(args.first().map(String::as_str)),
        "claude" => claude::abre(&args),
        "entrar" => claude::entra(),
        "atualizar" => atualiza(&args),
        "aplicar" => troca_com("/usr/lib/pyxel/aplicar", &args),
        "desfazer" => troca_por(&["sudo", "/usr/lib/pyxel/desfazer"]),
        "adianta" => { claude::adianta(); Ok(()) }
        "discos" => discos::comando(&args),
        "modulo" | "modulos" => modulos::comando(&args),
        "instalar" => troca_por(&["sudo", "/usr/lib/pyxel/instalar-ssd"]),
        "desligar" => troca_por(&["sudo", "systemctl", "poweroff"]),
        "reiniciar" => troca_por(&["sudo", "systemctl", "reboot"]),
        outro => Err(format!("Não conheço o comando {outro}. Digite ajuda.")),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{AMARELO}{e}{NORMAL}");
            ExitCode::FAILURE
        }
    }
}

pub fn casa() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or("/home/pyxel".into()))
}

fn atualiza(args: &[String]) -> Resultado {
    claude::espera_rede()?;
    let script = saida(&["curl", "-fsSL", "--proto", "=https", "--retry", "3", "--max-time", "60", ATUALIZADOR])
        .ok_or("Não consegui falar com o GitHub. Confira a internet com: rede")?;
    if !Command::new("bash").args(["-c", &script, "atualizar"]).args(args).status().is_ok_and(|s| s.success()) {
        return Err("A atualização do Pyxel parou com um erro.".into());
    }
    let resultado = claude::atualiza();
    if !Command::new("sudo").arg("/usr/lib/pyxel/baixa-kernel").status().is_ok_and(|s| s.success()) {
        eprintln!("{AMARELO}Não consegui atualizar o kernel próprio. Tente de novo mais tarde.{NORMAL}");
    }
    resultado
}

/// Substitui este programa por outro.
fn troca_por(c: &[&str]) -> Resultado {
    Err(format!("Não consegui abrir {}: {}", c[0], Command::new(c[0]).args(&c[1..]).exec()))
}

fn troca_com(programa: &str, args: &[String]) -> Resultado {
    let c: Vec<&str> = std::iter::once(programa).chain(args.iter().map(String::as_str)).collect();
    troca_por(&c)
}

pub fn saida(c: &[&str]) -> Option<String> {
    let s = Command::new(c[0]).args(&c[1..]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    s.status.success().then(|| String::from_utf8_lossy(&s.stdout).trim().to_string())
}

fn abertura() {
    println!("{VERDE}================================");
    println!("{NORMAL}      PYXEL OS - Linux {}", env!("CARGO_PKG_VERSION"));
    println!("{CIANO} o sistema operacional do Bruno");
    println!("{VERDE}================================{NORMAL}\n");
    println!("Digite {VERDE}claude{NORMAL} para abrir o Claude Code, ou {VERDE}ajuda{NORMAL} para ver o resto.\n");
}

fn avisa_versao() {
    if let Ok(nova) = fs::read_to_string("/run/pyxel-versao-nova") {
        let nova = nova.trim();
        if !nova.is_empty() && nova != env!("CARGO_PKG_VERSION") {
            println!("Há uma versão nova do Pyxel Linux: {nova}. Para instalar: atualizar");
        }
    }
}

fn ajuda() {
    for (c, o) in [
        ("claude", "abre o Claude Code (instala e faz o login na primeira vez)"),
        ("entrar", "faz o login na sua conta Claude de novo"),
        ("atualizar", "atualiza o Pyxel, o Claude Code e o kernel próprio"),
        ("aplicar", "compila o código do Pyxel e troca o que mudou, sem reiniciar"),
        ("desfazer", "volta ao que era antes do último aplicar ou atualizar"),
        ("rede", "mostra se estamos na internet"),
        ("wifi", "escolhe uma rede Wi-Fi"),
        ("teclado", "troca o teclado: br, us ou us-intl"),
        ("modulos", "mostra e instala as partes do Pyxel"),
        ("discos", "mostra os discos e libera os protegidos"),
        ("instalar", "copia o Pyxel do pendrive para o SSD, ao lado do Windows"),
        ("sobre", "mostra a versão e o computador"),
        ("desligar", "desliga o computador"),
        ("reiniciar", "reinicia o computador"),
    ] {
        println!("  {VERDE}{c:<10}{NORMAL} {o}");
    }
    println!("\nF11 aumenta a letra. PgUp e PgDn rolam a tela.");
    println!("Os comandos do Linux também funcionam aqui.");
    avisa_versao();
}

fn sobre() {
    let le = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let cpu = le("/proc/cpuinfo").lines().find_map(|l| l.strip_prefix("model name")
        .map(|v| v.trim_start_matches(['\t', ' ', ':']).to_string())).unwrap_or_default();
    let mem = le("/proc/meminfo").split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
    println!("{CIANO}Pyxel OS, versão com base Linux {}{NORMAL}", le("/usr/lib/pyxel/versao").trim());
    println!("Kernel:       Linux {}", le("/proc/sys/kernel/osrelease").trim());
    println!("Processador:  {cpu}");
    println!("Memória:      {:.1} GB", mem as f64 / 1_048_576.0);
    if let Some(d) = saida(&["df", "-h", "--output=avail", "/"]) {
        println!("Disco livre:  {}", d.lines().last().unwrap_or("").trim());
    }
    avisa_versao();
}

/// Endereco deste computador na rede local.
pub fn ip() -> Option<String> {
    let s = saida(&["ip", "-4", "route", "get", "1.1.1.1"])?;
    s.split_whitespace().skip_while(|p| *p != "src").nth(1).map(str::to_string)
}

fn rede() -> Resultado {
    let ip = ip().ok_or("Sem rede. Ligue o cabo ou digite wifi.")?;
    println!("Endereço:  {ip}");
    let fala = saida(&["curl", "-sS", "-o", "/dev/null", "--max-time", "10", "https://registry.npmjs.org/"]).is_some();
    println!("Internet:  {}", if fala { "funcionando" } else { "sem resposta" });
    Ok(())
}

fn teclado(qual: Option<&str>) -> Resultado {
    let q = qual.ok_or("Escolha: teclado br, teclado us ou teclado us-intl")?;
    if !["br", "us", "us-intl"].contains(&q) {
        return Err("Só conheço br, us e us-intl.".into());
    }
    let mapa = format!("/usr/share/pyxel/teclados/{q}.kmap");
    // O servico da tela carrega este arquivo ao ligar.
    let ok = Command::new("sudo").args(["loadkeys", "-u", "-q", "-C", "/dev/tty1", &mapa]).status().is_ok_and(|s| s.success())
        && Command::new("sudo").args(["ln", "-sfn", &mapa, "/etc/pyxel/teclado.kmap"]).status().is_ok_and(|s| s.success());
    if !ok {
        return Err("Não consegui trocar o teclado.".into());
    }
    println!("Teclado {q} ligado.");
    Ok(())
}
