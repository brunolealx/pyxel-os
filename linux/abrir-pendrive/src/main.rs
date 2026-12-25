//! Abre no QEMU o Pyxel que esta gravado no pendrive, sem reiniciar o PC.
//! O que muda la dentro fica gravado no proprio pendrive.
#![cfg_attr(not(feature = "teste-vhd"), windows_subsystem = "windows")]

// A janela de abertura e a mesma do Pyxel.exe.
#[path = "../../../iniciador/src/janela.rs"]
#[allow(dead_code)]
mod janela;
// A busca do pendrive e a mesma do gravador: so USB removivel, nunca o disco do Windows.
#[path = "../../gravar-pendrive/src/disco.rs"]
#[allow(dead_code)]
mod disco;

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, thread};

const SEM_CONSOLE: u32 = 0x0800_0000; // CREATE_NO_WINDOW
/// Tipo "dados do Linux" no GPT, como o construir.sh grava a particao do sistema.
const LINUX: [u8; 16] = [0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47,
    0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4];

fn main() {
    janela::abrir();
    let trabalho = thread::spawn(|| {
        let resultado = iniciar();
        janela::fechar();
        resultado
    });
    janela::rodar();
    let resultado = trabalho.join().unwrap();
    if cfg!(feature = "teste-vhd") {
        match resultado {
            Ok(()) => println!("PRONTO"),
            Err(e) => {
                println!("ERRO: {e}");
                std::process::exit(1);
            }
        }
    } else if let Err(e) = resultado {
        janela::erro(&e);
    }
}

fn iniciar() -> Result<(), String> {
    let programa = qemu()?;
    janela::status("Procurando o pendrive do Pyxel...");
    let pendrive = disco::achar(1_000_000_000)?;
    let numero = pendrive.numero;
    e_do_pyxel(numero)?;

    // Tira o pendrive do Windows enquanto o Pyxel estiver aberto: os dois juntos estragam os arquivos.
    janela::status("Abrindo o Pyxel do pendrive...");
    let travas = pendrive.abrir()
        .map_err(|e| format!("{e}\n\nO Pyxel não foi aberto."))?
        .so_travas();
    let resultado = rodar(&programa, numero);
    drop(travas);
    disco::reler(numero);
    resultado
}

fn qemu() -> Result<PathBuf, String> {
    if cfg!(feature = "teste-vhd") {
        if let Some(p) = env::var_os("PYXEL_QEMU") {
            return Ok(p.into());
        }
    }
    let pasta = PathBuf::from(env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into())).join("qemu");
    ["qemu-system-x86_64w.exe", "qemu-system-x86_64.exe"]
        .map(|nome| pasta.join(nome))
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| "O QEMU não está instalado.\n\nInstale por qemu.org/download e abra de novo.".into())
}

/// Confere a tabela de particoes: a 3a tem que ser a do sistema do Pyxel, com o nome "pyxel".
fn e_do_pyxel(numero: u32) -> Result<(), String> {
    let nao = "Este pendrive não tem o Pyxel com base Linux, então não abri nada.\n\n\
        Para gravar o Pyxel nele, use o PyxelPendrive.exe.";
    let d = disco::ler_comeco(numero, 34 * 512).map_err(|e| format!("Não consegui ler o pendrive.\n\n{e}"))?;
    let num = |pos: usize, n: usize| d[pos..pos + n].iter().rev().fold(0u64, |a, b| a << 8 | *b as u64);
    if &d[512..520] != b"EFI PART" || num(512 + 72, 8) != 2 || num(512 + 84, 4) < 128 {
        return Err(nao.into());
    }
    let tam = num(512 + 84, 4) as usize;
    let p3 = &d[1024 + 2 * tam..1024 + 2 * tam + 128];
    let nome: String = char::decode_utf16(p3[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])))
        .map(|c| c.unwrap_or('?')).take_while(|c| *c != '\0').collect();
    if p3[..16] != LINUX || nome != "pyxel" {
        return Err(nao.into());
    }
    Ok(())
}

fn rodar(programa: &Path, numero: u32) -> Result<(), String> {
    // Com a aceleracao do Windows fica bem mais rapido, mas nem todo PC tem ela ligada.
    // So troca se o QEMU parou logo de cara, antes de o Pyxel comecar a ligar.
    let inicio = Instant::now();
    match abrir(programa, numero, "whpx,kernel-irqchip=off") {
        Ok(()) => Ok(()),
        Err(_) if inicio.elapsed() < Duration::from_secs(5) => abrir(programa, numero, "tcg,thread=multi")
            .map_err(|e| format!("O QEMU parou com um erro:\n\n{e}")),
        Err(e) => Err(format!("O QEMU parou com um erro:\n\n{e}")),
    }
}

fn abrir(programa: &Path, numero: u32, aceleracao: &str) -> Result<(), String> {
    let mut processo = Command::new(programa)
        .args(["-name", "Pyxel do pendrive", "-accel", aceleracao, "-cpu", "max", "-smp", "4", "-m", "4096"])
        .args(["-drive", &format!(r"if=virtio,format=raw,file=\\.\PhysicalDrive{numero}")])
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
    if matches!(processo.try_wait(), Ok(None)) {
        janela::fechar();
    }
    let saida = processo.wait_with_output().map_err(|e| e.to_string())?;
    if saida.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&saida.stderr).trim().to_string())
}
