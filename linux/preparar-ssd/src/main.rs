//! Separa espaco no SSD, ao lado do Windows, para instalar o Pyxel depois.
//! O trabalho no disco esta em `preparar.ps1`; aqui ficam a janela e a confirmacao.
#![cfg_attr(not(feature = "teste"), windows_subsystem = "windows")]

// A janela de abertura e a mesma do Pyxel.exe.
#[path = "../../../iniciador/src/janela.rs"]
#[allow(dead_code)]
mod janela;

use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::{env, thread};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TITULO: &str = "Espaço para o Pyxel";
const SEM_CONSOLE: u32 = 0x0800_0000; // CREATE_NO_WINDOW

fn main() {
    janela::abrir();
    let trabalho = thread::spawn(|| {
        let resultado = preparar();
        janela::fechar();
        resultado
    });
    janela::rodar();
    let resultado = trabalho.join().unwrap();
    if cfg!(feature = "teste") {
        match resultado {
            Ok(t) => println!("PRONTO\n{}", t.unwrap_or_default()),
            Err(e) => {
                println!("PAROU: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    match resultado {
        Ok(None) => {}
        Ok(Some(texto)) => { caixa(&texto, MB_OK | MB_ICONINFORMATION); }
        Err(e) => { caixa(&e, MB_OK | MB_ICONERROR); }
    }
}

fn caixa(texto: &str, tipo: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let utf16 = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), utf16(texto).as_ptr(), utf16(TITULO).as_ptr(),
            tipo | MB_SETFOREGROUND | MB_TOPMOST)
    }
}

/// `Ok(None)` quando a pessoa desiste.
fn preparar() -> Result<Option<String>, String> {
    janela::status("Examinando o disco, sem mudar nada...");
    let r = etapa("conferir").map_err(|e| format!("{e}\n\nNada foi mudado."))?;
    let n = |v: &Value, campo: &str| v[campo].as_i64().unwrap_or(0);
    if cfg!(feature = "so-confere") {
        return Ok(Some(format!(
            "Tudo certo com o disco. Nada foi mudado.\n\n\
            Disco: {} ({} GB)\n\
            Windows (C:): {} GB\n\
            Dá para separar {} GB para o Pyxel, e o Windows ainda fica com {} GB livres.",
            r["modelo"].as_str().unwrap_or("?"), n(&r, "disco"), n(&r, "antes"), n(&r, "tirar"), n(&r, "livre"))));
    }
    let texto = format!(
        "O disco está saudável. Vou separar espaço para o Pyxel:\n\n\
        Disco: {} ({} GB)\n\
        Windows (C:): de {} GB para {} GB, com {} GB livres\n\
        Pyxel: {} GB\n\n\
        Seus arquivos e programas continuam no lugar. Sem backup, ainda existe um risco pequeno: \
        se o SSD falhar ou a energia acabar no meio, arquivos podem se perder. \
        Feche os outros programas e não desligue o computador.\n\n\
        Posso separar o espaço agora?",
        r["modelo"].as_str().unwrap_or("?"), n(&r, "disco"), n(&r, "antes"), n(&r, "depois"), n(&r, "livre"), n(&r, "tirar"));
    janela::status("Esperando a sua resposta...");
    if cfg!(feature = "teste") {
        println!("{texto}");
    } else if caixa(&texto, MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) != IDYES {
        return Ok(None);
    }
    janela::status("Separando o espaço. Não desligue...");
    let r = etapa("fazer")?;
    let aviso = if r["saudavel"] == true { "" } else { "\n\nAtenção: o Windows pede para verificar o C:. Reinicie e deixe ele terminar." };
    Ok(Some(format!(
        "Pronto! Há {} GB separados para o Pyxel, e o Windows continua como estava.{aviso}\n\n\
        Agora ligue o computador pelo pendrive do Pyxel e digite: instalar\n\n\
        Se o Windows oferecer para formatar algo, escolha Cancelar.", n(&r, "separado"))))
}

/// Roda o `preparar.ps1` e devolve o JSON dele.
fn etapa(nome: &str) -> Result<Value, String> {
    let windows = PathBuf::from(env::var("SystemRoot").unwrap_or(r"C:\Windows".into()));
    let script = windows.join("Temp").join(format!("pyxel-espaco-{}-{nome}.ps1", std::process::id()));
    let falha = |e: &dyn std::fmt::Display| format!("Não consegui abrir as ferramentas de disco do Windows: {e}");
    // O PowerShell do Windows so entende acentos em UTF-8 com a marca no comeco
    OpenOptions::new().write(true).create_new(true).open(&script)
        .and_then(|mut f| f.write_all(b"\xEF\xBB\xBF").and_then(|_| f.write_all(include_bytes!("preparar.ps1"))))
        .map_err(|e| falha(&e))?;
    let saida = Command::new(windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script)
        .args(["-Etapa", nome])
        .stdin(Stdio::null())
        .creation_flags(SEM_CONSOLE)
        .output();
    let _ = fs::remove_file(&script);
    let saida = saida.map_err(|e| falha(&e))?;
    let texto = String::from_utf8_lossy(&saida.stdout);
    let r: Value = texto.lines().rev().find_map(|l| l.strip_prefix("RESULTADO "))
        .and_then(|j| serde_json::from_str(j).ok())
        .ok_or_else(|| falha(&format!("{} {}", texto.trim(), String::from_utf8_lossy(&saida.stderr).trim())))?;
    if r["ok"] == true { Ok(r) } else { Err(r["motivo"].as_str().unwrap_or("Erro desconhecido.").to_string()) }
}
