//! Instala o Pyxel com base Linux em um pendrive.
#![cfg_attr(not(feature = "teste-vhd"), windows_subsystem = "windows")]

// A janela de abertura e a mesma do Pyxel.exe.
#[path = "../../../iniciador/src/janela.rs"]
#[allow(dead_code)]
mod janela;
mod disco;
mod imagem;

use disco::{tamanho, Disco};
use imagem::Imagem;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io, thread};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TITULO: &str = "Pyxel no pendrive";

fn main() {
    janela::abrir();
    let trabalho = thread::spawn(|| {
        let resultado = instalar();
        janela::fechar();
        resultado
    });
    janela::rodar();
    let resultado = trabalho.join().unwrap();
    if cfg!(feature = "teste-vhd") {
        match resultado {
            Ok(_) => println!("PRONTO"),
            Err(e) => {
                println!("ERRO: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    match resultado {
        Ok(false) => {}
        Ok(true) => {
            let texto = "Pronto! O Pyxel está no pendrive.\n\n\
                Se o Windows pedir para formatar o pendrive, escolha Cancelar.\n\n\
                Para ligar por ele: no menu que aparece depois de reiniciar, escolha \"Usar um dispositivo\" \
                e depois o pendrive (pode aparecer como USB ou UEFI).\n\n\
                Reiniciar agora nesse menu? Salve antes o que estiver aberto.";
            if caixa(texto, MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION) == IDYES {
                let _ = Command::new("shutdown").args(["/r", "/o", "/t", "0"]).status();
            }
        }
        Err(e) => {
            caixa(&e, MB_OK | MB_ICONERROR);
        }
    }
}

fn caixa(texto: &str, tipo: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let utf16 = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), utf16(texto).as_ptr(), utf16(TITULO).as_ptr(),
            tipo | MB_SETFOREGROUND | MB_TOPMOST)
    }
}

/// `Ok(false)` quando a pessoa desiste.
fn instalar() -> Result<bool, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let pasta = exe.parent().ok_or("Pasta do programa não encontrada.")?;
    let ruim = |e: io::Error| format!(
        "Os arquivos do Pyxel estão incompletos: {e}.\n\nO pendrive não foi tocado. Baixe os arquivos de novo.");
    let imagem = Imagem::abrir(pasta).map_err(ruim)?;
    let pendrive = disco::achar(imagem.tamanho + 1_000_000_000)?;
    imagem.conferir(|p| janela::status(&format!("Conferindo os arquivos do Pyxel... {p}%"))).map_err(ruim)?;

    let copia = pasta_da_copia();
    janela::status("Esperando a sua resposta...");
    if !confirmar(&pendrive, &copia) {
        return Ok(false);
    }

    janela::status("Copiando o Pyxel do zero para o C:...");
    copiar_antes(&pendrive, &copia).map_err(|e| format!(
        "Não consegui copiar a pasta EFI\\boot para {}, então não apaguei nada.\n\n{e}", copia.display()))?;

    janela::status("Preparando o pendrive...");
    let mut aberto = pendrive.abrir().map_err(|e| format!("{e}\n\nNada foi apagado."))?;
    let mut antes = String::new();
    imagem.gravar(&mut aberto.arquivo, pendrive.tamanho, |etapa, p| {
        let agora = format!("{etapa} o pendrive... {p}%");
        if agora != antes {
            janela::status(&agora);
            antes = agora;
        }
    }).map_err(|e| format!(
        "A gravação parou no meio, e o pendrive ainda não liga: {e}.\n\n\
        Se o antivírus avisou de algo, permita este programa. Depois abra ele de novo."))?;
    aberto.terminar();
    Ok(true)
}

fn confirmar(p: &Disco, copia: &Path) -> bool {
    let letras: Vec<_> = p.letras.iter().map(|l| l.display().to_string()).collect();
    let mut nomes: Vec<String> = p.letras.iter().filter_map(|l| fs::read_dir(l).ok()).flatten().flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    nomes.sort();
    let resto = nomes.len().saturating_sub(12);
    nomes.truncate(12);
    let mut conteudo = if nomes.is_empty() { "nada que o Windows consiga ler".into() } else { nomes.join(", ") };
    if resto > 0 {
        conteudo += &format!(" e mais {resto}");
    }
    let mut texto = format!(
        "Vou apagar TUDO deste pendrive e instalar o Pyxel nele:\n\n\
        Modelo: {}\nTamanho: {} (no Windows, {:.1} GB)\nLetra: {}\nO que há nele: {conteudo}\n\n",
        p.modelo, tamanho(p.tamanho), p.tamanho as f64 / (1u64 << 30) as f64,
        if letras.is_empty() { "nenhuma".into() } else { letras.join(" ") });
    if pastas_de_boot(p).next().is_some() {
        texto += &format!("Antes de apagar, copio a pasta EFI\\boot dele para {}. Só ela é guardada.\n\n", copia.display());
    }
    texto += "É este o pendrive? Posso apagar?";
    if cfg!(feature = "teste-vhd") {
        println!("{texto}");
        return true;
    }
    caixa(&texto, MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) == IDYES
}

fn pastas_de_boot(p: &Disco) -> impl Iterator<Item = PathBuf> + '_ {
    p.letras.iter().map(|l| l.join("EFI").join("boot")).filter(|c| c.is_dir())
}

/// Uma pasta nova no disco do Windows, para nunca gravar por cima de uma copia antiga.
fn pasta_da_copia() -> PathBuf {
    let base = PathBuf::from(env::var("SystemDrive").unwrap_or("C:".into()) + "\\").join("pyxel");
    (1..).map(|n| base.join(if n == 1 { "copia-do-pendrive".into() } else { format!("copia-do-pendrive-{n}") }))
        .find(|p| !p.exists()).unwrap()
}

/// Guarda a EFI\boot, onde mora o Pyxel feito do zero, e confere cada arquivo.
fn copiar_antes(p: &Disco, copia: &Path) -> io::Result<()> {
    for (i, origem) in pastas_de_boot(p).enumerate() {
        copiar(&origem, &if i == 0 { copia.to_path_buf() } else { copia.join(format!("particao-{}", i + 1)) })?;
    }
    Ok(())
}

fn copiar(de: &Path, para: &Path) -> io::Result<()> {
    fs::create_dir_all(para)?;
    for item in fs::read_dir(de)? {
        let item = item?;
        let destino = para.join(item.file_name());
        if item.file_type()?.is_dir() {
            copiar(&item.path(), &destino)?;
        } else {
            fs::copy(item.path(), &destino)?;
            if fs::read(item.path())? != fs::read(&destino)? {
                return Err(io::Error::other(format!("{} saiu diferente na cópia", destino.display())));
            }
        }
    }
    Ok(())
}
