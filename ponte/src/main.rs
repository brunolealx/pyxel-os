//! Ponte do Pyxel OS: recebe a pergunta do sistema, passa para o Claude Code
//! deste PC e devolve a resposta. O protocolo esta no README.md desta pasta.

mod claude;

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{env, fs, process, thread};

use hmac::{Hmac, Mac};
use sha2::Sha256;

const FIM: u8 = 0x04;
const ERRO: u8 = 0x15;
const PERGUNTA_MAX: usize = 4096;
/// Endereco do PC visto de dentro do QEMU; so o proprio PC chega por ele.
const PC_NO_QEMU: &str = "10.0.2.2";

fn main() {
    let Some(pasta) = env::args().nth(1) else {
        eprintln!("Uso: ponte <pasta que o QEMU abre como pendrive>\nO Pyxel.exe abre a ponte sozinho.");
        process::exit(2);
    };
    if let Err(e) = servir(Path::new(&pasta)) {
        eprintln!("A ponte parou: {e}");
        process::exit(1);
    }
}

fn servir(pasta: &Path) -> io::Result<()> {
    // So neste PC: nada na rede da casa consegue entrar.
    let porta = TcpListener::bind("127.0.0.1:0")?;
    let senha = sorteia(32)?;
    let destino = pasta.join("EFI").join("BOOT");
    fs::create_dir_all(&destino)?;
    let endereco = format!("{PC_NO_QEMU}:{}", porta.local_addr()?.port());
    fs::write(destino.join("ponte.txt"), format!("{endereco}\n{senha}\n"))?;

    // Quem abriu a ponte segura a entrada dela; quando fecha, a ponte sai junto.
    thread::spawn(|| {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        process::exit(0);
    });

    let conversa = Arc::new(Mutex::new(None));
    for cliente in porta.incoming().flatten() {
        let (senha, conversa) = (senha.clone(), conversa.clone());
        thread::spawn(move || {
            let _ = atender(cliente, &senha, &conversa);
        });
    }
    Ok(())
}

fn sorteia(bytes: usize) -> io::Result<String> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

struct Pedido {
    nova: bool,
    texto: String,
}

/// Le o pedido; `None` se ele nao veio do nosso Pyxel OS.
fn ler_pedido(cliente: &mut TcpStream, senha: &str) -> io::Result<Option<Pedido>> {
    let sorteado = sorteia(16)?;
    write!(cliente, "PYXEL1 {sorteado}\n")?;
    // "N 0012 <64 letras>\n": modo, tamanho da pergunta e prova da senha
    let mut cab = [0u8; 72];
    cliente.read_exact(&mut cab)?;
    let Ok(cab) = std::str::from_utf8(&cab) else { return Ok(None) };
    let partes: Vec<&str> = cab.trim_end().split(' ').collect();
    let [modo @ ("N" | "C"), tamanho, prova] = partes[..] else { return Ok(None) };
    let tamanho = match tamanho.parse::<usize>() {
        Ok(n) if n <= PERGUNTA_MAX => n,
        _ => return Ok(None),
    };
    let mut texto = vec![0u8; tamanho];
    cliente.read_exact(&mut texto)?;

    let mut conta = Hmac::<Sha256>::new_from_slice(senha.as_bytes()).expect("qualquer tamanho serve");
    conta.update(sorteado.as_bytes());
    conta.update(modo.as_bytes());
    conta.update(&texto);
    let prova: Option<Vec<u8>> = (0..prova.len())
        .step_by(2)
        .map(|i| prova.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect();
    if !prova.is_some_and(|p| conta.verify_slice(&p).is_ok()) {
        return Ok(None);
    }
    Ok(Some(Pedido { nova: modo == "N", texto: String::from_utf8_lossy(&texto).into_owned() }))
}

fn atender(mut cliente: TcpStream, senha: &str, conversa: &Mutex<Option<String>>) -> io::Result<()> {
    cliente.set_nodelay(true)?;
    cliente.set_read_timeout(Some(Duration::from_secs(20)))?;
    let Some(pedido) = ler_pedido(&mut cliente, senha)? else { return Ok(()) };
    cliente.set_read_timeout(None)?;

    // Uma pergunta por vez, porque a conversa e uma so.
    let mut conversa = conversa.lock().unwrap_or_else(|e| e.into_inner());
    if pedido.nova {
        *conversa = None;
    }
    let mut saida = cliente.try_clone()?;
    let resultado = claude::perguntar(&pedido.texto, &mut conversa, &cliente, &mut |trecho: &str| {
        saida.write_all(para_tela(trecho).as_bytes())
    });
    if let Err(aviso) = resultado {
        saida.write_all(&[ERRO])?;
        saida.write_all(para_tela(&aviso).as_bytes())?;
    }
    saida.write_all(&[FIM])?;
    // Fecha de vez, inclusive para quem ainda vigia a conexao em claude.rs.
    saida.shutdown(Shutdown::Both)
}

/// A fonte do Pyxel OS so tem ASCII: troca acentos e tira o que nao da para mostrar.
fn para_tela(texto: &str) -> String {
    let mut s = String::with_capacity(texto.len());
    for c in texto.chars() {
        match c {
            '\n' | ' '..='~' => s.push(c),
            '\t' => s.push_str("    "),
            c if c.is_ascii() => {}
            c => s.push_str(deunicode::deunicode_char(c).unwrap_or("?")),
        }
    }
    s
}

#[cfg(test)]
mod testes {
    use super::para_tela;

    #[test]
    fn texto_vira_ascii_sem_perder_as_linhas() {
        assert_eq!(para_tela("Ação “já”\n\tfim\r\n\u{4}\u{15}"), "Acao \"ja\"\n    fim\n");
    }
}
