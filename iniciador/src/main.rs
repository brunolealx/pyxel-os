//! Iniciador do Pyxel OS: atualiza o sistema pelo GitHub e abre no QEMU.
#![windows_subsystem = "windows"]

mod arquivos;
mod janela;

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;
use std::{env, fs, thread};

const REPO: &str = "https://github.com/brunolealx/pyxel-os.git";
const API: &str = "https://api.github.com/repos/brunolealx/pyxel-os/contents/BOOTX64.EFI.b64?ref=main";
const PASTA_REPO: &str = "pyxel-os-repo";
const PENDRIVE: &str = "pendrive";
const PONTE: &str = "Ponte.exe"; // programa separado, opcional
const SEM_CONSOLE: u32 = 0x0800_0000; // CREATE_NO_WINDOW

fn main() {
    janela::abrir();
    let trabalho = thread::spawn(|| {
        let resultado = iniciar();
        janela::fechar();
        if let Err(e) = resultado {
            janela::erro(&e);
        }
    });
    janela::rodar();
    // O QEMU roda na outra thread; so termina quando o Pyxel OS fechar.
    let _ = trabalho.join();
}

fn iniciar() -> Result<(), String> {
    // Trabalha na pasta do proprio Pyxel.exe, de onde quer que ele seja aberto.
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let pasta = exe.parent().ok_or("Pasta do iniciador não encontrada.")?;
    env::set_current_dir(pasta).map_err(|e| e.to_string())?;

    janela::status("Procurando atualização...");
    match baixar() {
        Some(efi) => {
            gravar("BOOTX64.EFI", &efi)?;
            janela::status("Atualizado. Abrindo...");
        }
        None if Path::new("BOOTX64.EFI").exists() => {
            janela::status("Sem atualização. Abrindo a versão salva...");
        }
        None => {
            return Err("Não consegui baixar o Pyxel OS e ainda não há uma versão salva.\n\
                        Confira a internet e abra de novo.".into());
        }
    }

    let efi = fs::read("BOOTX64.EFI").map_err(|e| format!("Não consegui ler BOOTX64.EFI: {e}"))?;
    fs::create_dir_all("pendrive/EFI/BOOT").map_err(|e| e.to_string())?;
    gravar("pendrive/EFI/BOOT/BOOTX64.EFI", &efi)?;
    // A ponte sai sozinha quando `_ponte` e solto, depois que o QEMU fecha.
    let _ponte = abrir_ponte();
    abrir_qemu()
}

/// Abre o Ponte.exe, se ele estiver na pasta, para o comando `claude` do sistema.
fn abrir_ponte() -> Option<Child> {
    let dados = Path::new(PENDRIVE).join("EFI/BOOT/ponte.txt");
    let _ = fs::remove_file(&dados);
    let ponte = env::current_dir().ok()?.join(PONTE);
    if !ponte.exists() {
        return None;
    }
    let processo = Command::new(ponte)
        .arg(PENDRIVE)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(SEM_CONSOLE)
        .spawn()
        .ok()?;
    // O QEMU le a pasta ao abrir, entao o arquivo da ponte tem que existir antes.
    for _ in 0..30 {
        if dados.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    Some(processo)
}

/// Grava num arquivo temporario e troca, para nunca deixar o sistema pela metade.
fn gravar(destino: &str, dados: &[u8]) -> Result<(), String> {
    let temp = format!("{destino}.novo");
    fs::write(&temp, dados)
        .and_then(|_| fs::rename(&temp, destino))
        .map_err(|e| format!("Não consegui gravar {destino}: {e}"))
}

fn executar(programa: &str, args: &[&str]) -> Option<Output> {
    let saida = Command::new(programa)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .creation_flags(SEM_CONSOLE)
        .output()
        .ok()?;
    saida.status.success().then_some(saida)
}

fn git(args: &[&str]) -> Option<Output> {
    // O pendrive e FAT, que nao guarda dono: sem safe.directory o git recusa a pasta.
    let mut todos = vec![
        "-c", "safe.directory=*",
        "-c", "http.lowSpeedLimit=1",
        "-c", "http.lowSpeedTime=15",
    ];
    todos.extend(args);
    executar("git", &todos)
}

/// Busca a ultima versao do sistema: pelo git ou, sem ele, pela API do GitHub.
fn baixar() -> Option<Vec<u8>> {
    pelo_git().or_else(pela_api)
}

fn pelo_git() -> Option<Vec<u8>> {
    if Path::new(PASTA_REPO).exists() {
        git(&["-C", PASTA_REPO, "fetch", "origin", "main"])?;
        // Atualiza os arquivos da pasta so se nao houver mudanca local no caminho.
        git(&["-C", PASTA_REPO, "merge", "--ff-only", "origin/main"]);
    } else {
        git(&["clone", REPO, PASTA_REPO])?;
    }
    // Le direto do que veio do GitHub, sem depender dos arquivos da pasta.
    efi_de_base64(&git(&["-C", PASTA_REPO, "show", "origin/main:BOOTX64.EFI.b64"])?.stdout)
}

fn pela_api() -> Option<Vec<u8>> {
    let saida = executar("curl.exe", &[
        "-fsSL", "--connect-timeout", "10", "--max-time", "60",
        "-H", "Accept: application/vnd.github.raw", API,
    ])?;
    efi_de_base64(&saida.stdout)
}

/// Decodifica o base64 e confere se o resultado e mesmo um executavel.
fn efi_de_base64(texto: &[u8]) -> Option<Vec<u8>> {
    let mut dados = Vec::with_capacity(texto.len() * 3 / 4);
    let (mut acumulado, mut bits) = (0u32, 0);
    for &c in texto {
        let valor = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        acumulado = acumulado << 6 | valor as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            dados.push((acumulado >> bits) as u8);
        }
    }
    dados.starts_with(b"MZ").then_some(dados)
}

fn abrir_qemu() -> Result<(), String> {
    let qemu = PathBuf::from(env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into())).join("qemu");
    // A versao com "w" no nome nao abre console.
    let programa = ["qemu-system-x86_64w.exe", "qemu-system-x86_64.exe"]
        .map(|nome| qemu.join(nome))
        .into_iter()
        .find(|p| p.exists())
        .ok_or("O QEMU não está instalado.\n\nInstale por qemu.org/download e abra o Pyxel de novo.")?;
    let firmware = qemu.join(r"share\edk2-x86_64-code.fd");

    // Sem esse disco o Pyxel abre do mesmo jeito, so nao guarda arquivos.
    let arquivos: &[&str] = match arquivos::prepara(Path::new("arquivos.img")) {
        Ok(()) => &["-drive", "if=none,id=arquivos,format=raw,file=arquivos.img", "-device", "virtio-blk-pci,drive=arquivos"],
        Err(_) => &[],
    };

    let mut processo = Command::new(programa)
        .args(["-name", "Pyxel OS", "-m", "512", "-drive"])
        .arg(format!("if=pflash,format=raw,readonly=on,file={}", firmware.display()))
        // Com um disco IDE, o firmware demora quase 3 segundos a mais para abrir.
        .args(["-drive", &format!("if=none,id=disco,format=raw,file=fat:rw:{PENDRIVE}")])
        .args(["-device", "virtio-blk-pci,drive=disco,bootindex=0", "-cpu", "max"])
        .args(arquivos)
        .args(["-netdev", "user,id=net0", "-device", "virtio-net-pci,netdev=net0"])
        // Sem isto o QEMU entrega a hora em UTC, e nao a do PC.
        .args(["-rtc", "base=localtime"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(SEM_CONSOLE)
        .spawn()
        .map_err(|e| format!("Não consegui abrir o QEMU: {e}"))?;

    // Mantem a abertura na tela ate a janela do QEMU aparecer.
    for _ in 0..15 {
        if !matches!(processo.try_wait(), Ok(None)) {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    janela::fechar();

    let saida = processo.wait_with_output().map_err(|e| e.to_string())?;
    if saida.status.success() {
        return Ok(());
    }
    Err(format!("O QEMU parou com um erro:\n\n{}", String::from_utf8_lossy(&saida.stderr).trim()))
}
