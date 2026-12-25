//! Abre o Pyxel com base Linux no QEMU, para testar sem mexer em nenhum disco do PC.
#![windows_subsystem = "windows"]

// A janela de abertura e a mesma do Pyxel.exe.
#[path = "../../../iniciador/src/janela.rs"]
mod janela;

use std::os::windows::process::CommandExt;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{env, fs, thread};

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
    let _ = trabalho.join();
}

fn iniciar() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let pasta = exe.parent().ok_or("Pasta do programa não encontrada.")?;
    let disco = match acha(pasta, ".qcow2") {
        Some(d) => d,
        None => junta_partes(pasta)?,
    };
    let qemu = PathBuf::from(env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into())).join("qemu");
    let programa = ["qemu-system-x86_64w.exe", "qemu-system-x86_64.exe"]
        .map(|nome| qemu.join(nome))
        .into_iter()
        .find(|p| p.exists())
        .ok_or("O QEMU não está instalado.\n\nInstale por qemu.org/download e abra de novo.")?;

    // Com a aceleracao do Windows fica bem mais rapido, mas nem todo PC tem ela ligada.
    janela::status("Abrindo o Pyxel Linux...");
    if abrir(&programa, &disco, "whpx,kernel-irqchip=off").is_ok() {
        return Ok(());
    }
    abrir(&programa, &disco, "tcg,thread=multi")
        .map_err(|e| format!("O QEMU parou com um erro:\n\n{e}"))
}

/// O arquivo do Pyxel Linux mais novo com esse final.
fn acha(pasta: &Path, fim: &str) -> Option<PathBuf> {
    fs::read_dir(pasta).ok()?.flatten()
        .filter(|e| {
            let nome = e.file_name().to_string_lossy().to_lowercase();
            nome.starts_with("pyxellinux") && nome.ends_with(fim)
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// O disco chega em duas partes. No fim da segunda ha uma marca e o tamanho total,
/// que mostram se algum download veio pela metade.
fn junta_partes(pasta: &Path) -> Result<PathBuf, String> {
    const MARCA: &[u8; 8] = b"PYXELFIM";
    let falta = "Faltam os arquivos do Pyxel Linux.\n\nDeixe a parte1 e a parte2 na mesma pasta deste programa.";
    let parte1 = acha(pasta, ".parte1").ok_or(falta)?;
    let parte2 = parte1.with_extension("parte2");
    if !parte2.exists() {
        return Err(falta.into());
    }
    janela::status("Preparando pela primeira vez...");
    let destino = parte1.with_extension("qcow2");
    let temp = parte1.with_extension("montando");
    let junta = || -> io::Result<bool> {
        let mut segunda = fs::File::open(&parte2)?;
        let util = segunda.metadata()?.len().saturating_sub(16);
        let mut fim = [0; 16];
        segunda.seek(SeekFrom::Start(util))?;
        segunda.read_exact(&mut fim)?;
        segunda.rewind()?;
        let mut saida = fs::File::create(&temp)?;
        let copiado = io::copy(&mut fs::File::open(&parte1)?, &mut saida)?
            + io::copy(&mut segunda.take(util), &mut saida)?;
        saida.flush()?;
        saida.sync_all()?;
        Ok(fim[..8] == MARCA[..] && fim[8..] == copiado.to_le_bytes())
    };
    let resultado = junta();
    if !matches!(resultado, Ok(true)) {
        let _ = fs::remove_file(&temp);
    }
    match resultado {
        Ok(true) => {}
        Ok(false) => return Err("Um dos arquivos veio incompleto.\n\nBaixe a parte1 e a parte2 de novo.".into()),
        Err(e) => return Err(format!("Não consegui preparar o disco do Pyxel. Ele precisa de 2 GB livres.\n\n{e}")),
    }
    fs::rename(&temp, &destino).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&parte1);
    let _ = fs::remove_file(&parte2);
    Ok(destino)
}

fn abrir(programa: &Path, disco: &Path, aceleracao: &str) -> Result<(), String> {
    // Virgula separa opcoes no QEMU; duas seguidas valem por uma no nome do arquivo.
    let disco = disco.display().to_string().replace(',', ",,");
    let mut processo = Command::new(programa)
        .args(["-name", "Pyxel Linux", "-accel", aceleracao, "-cpu", "max", "-smp", "4", "-m", "4096"])
        .args(["-drive", &format!("if=virtio,format=qcow2,file={disco}")])
        // A pagina de login so abre neste PC: a porta fica presa ao 127.0.0.1.
        .args(["-netdev", "user,id=rede,hostfwd=tcp:127.0.0.1:8123-:8123", "-device", "virtio-net-pci,netdev=rede"])
        // O Pyxel espera a hora local no relogio do PC, como o Windows.
        .args(["-rtc", "base=localtime"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(SEM_CONSOLE)
        .spawn()
        .map_err(|e| e.to_string())?;
    // Mantem a abertura na tela ate a janela do QEMU aparecer.
    for _ in 0..20 {
        if !matches!(processo.try_wait(), Ok(None)) {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let abriu = matches!(processo.try_wait(), Ok(None));
    if abriu {
        janela::fechar();
    }
    let saida = processo.wait_with_output().map_err(|e| e.to_string())?;
    if saida.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&saida.stderr).trim().to_string())
}
