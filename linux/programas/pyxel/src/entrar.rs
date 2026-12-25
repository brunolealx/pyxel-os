//! Login na conta Claude sem navegador dentro do Pyxel.
//!
//! O `claude auth login` mostra um link e espera um codigo. Uma pagina pequena, so na
//! rede local e so durante o login, leva o link ao celular e traz o codigo de volta.
//! O codigo sozinho nao serve para mais ninguem: so o Claude Code que gerou o link
//! consegue troca-lo pelo login. A senha da conta nunca passa por aqui.
use crate::{ip, Resultado, CIANO, NORMAL, VERDE};
use qrcode::{Color, EcLevel, QrCode};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;
use std::{fs, thread};

const PORTA: u16 = 8123;
const ERROS_MAX: usize = 30;

pub fn entra(programa: &Path) -> Resultado {
    let mut login = Command::new(programa).args(["auth", "login", "--claudeai"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit())
        .spawn().map_err(|e| format!("Não consegui iniciar o login: {e}"))?;
    let mut leitor = BufReader::new(login.stdout.take().unwrap());
    let link = loop {
        let mut linha = String::new();
        if leitor.read_line(&mut linha).unwrap_or(0) == 0 {
            let _ = login.wait();
            return Err("O Claude Code não mostrou o link de login. Tente: entrar".into());
        }
        if linha.trim().starts_with("https://") {
            break linha.trim().to_string();
        }
    };

    let (envia, recebe) = channel();
    let senha = senha()?;
    println!("\n{CIANO}Vamos entrar na sua conta Claude.{NORMAL}\n");
    match TcpListener::bind(("0.0.0.0", PORTA)) {
        Ok(porta) => {
            // No QEMU o iniciador liga esta porta so ao proprio PC.
            let no_qemu = fs::read_to_string("/sys/class/dmi/id/sys_vendor").is_ok_and(|v| v.trim() == "QEMU");
            let host = if no_qemu { "localhost".into() } else { ip().unwrap_or("localhost".into()) };
            let endereco = format!("http://{host}:{PORTA}/{senha}");
            if no_qemu {
                println!("No navegador deste PC, abra:\n\n    {VERDE}{endereco}{NORMAL}\n");
            } else {
                println!("No celular, na mesma rede, aponte a câmera para o quadrado:\n");
                print!("{}", desenha_qr(&endereco));
                println!("\nOu abra em um navegador: {VERDE}{endereco}{NORMAL}\n");
            }
            let (envia, link) = (envia.clone(), link.clone());
            thread::spawn(move || atende(porta, senha, link, envia));
        }
        Err(_) => println!("Abra este link em qualquer navegador:\n\n{link}\n"),
    }
    println!("A página mostra o que fazer. Se preferir, digite o código aqui e aperte Enter:");
    thread::spawn(move || {
        for linha in std::io::stdin().lines().map_while(Result::ok) {
            match codigo_valido(linha.trim()) {
                true => { let _ = envia.send(linha.trim().to_string()); }
                false => println!("Esse código não parece completo. Tente de novo:"),
            }
        }
    });

    let codigo = recebe.recv().map_err(|e| e.to_string())?;
    println!("\nConferindo com o Claude...");
    let mut entrada = login.stdin.take().unwrap();
    writeln!(entrada, "{codigo}").map_err(|e| e.to_string())?;
    drop(entrada);
    let mut resto = String::new();
    let _ = leitor.read_to_string(&mut resto);
    if login.wait().is_ok_and(|s| s.success()) && crate::claude::entrou() {
        println!("{VERDE}Pronto, você entrou. O login fica guardado neste disco.{NORMAL}");
        return Ok(());
    }
    Err("O Claude não aceitou o código. Digite entrar para tentar com um código novo.".into())
}

/// Curta para poder digitar; quem erra demais derruba a pagina.
fn senha() -> Result<String, String> {
    const LETRAS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut b = [0u8; 6];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|v| LETRAS[(v % 32) as usize] as char).collect())
}

fn codigo_valido(c: &str) -> bool {
    (10..=1000).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.~#".contains(&b))
}

fn desenha_qr(texto: &str) -> String {
    let Ok(qr) = QrCode::with_error_correction_level(texto, EcLevel::L) else { return String::new() };
    let (n, cores) = (qr.width() as i32, qr.to_colors());
    let claro = |x: i32, y: i32| x < 0 || y < 0 || x >= n || y >= n || cores[(y * n + x) as usize] == Color::Light;
    let mut s = String::new();
    // Meio bloco: cada linha de texto leva duas linhas do QR.
    for y in (-2..n + 2).step_by(2) {
        s.push_str("    \x1b[38;2;255;255;255;48;2;0;0;0m");
        for x in -2..n + 2 {
            s.push(match (claro(x, y), claro(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        s.push_str("\x1b[0m\n");
    }
    s
}

fn atende(porta: TcpListener, senha: String, link: String, envia: Sender<String>) {
    let erros = Arc::new(AtomicUsize::new(0));
    let abertas = Arc::new(AtomicUsize::new(0));
    let dados = Arc::new((senha, link));
    for conexao in porta.incoming().flatten() {
        if erros.load(Ordering::Relaxed) >= ERROS_MAX {
            println!("Muitas tentativas erradas na página; ela foi fechada. Digite o código aqui.");
            return;
        }
        if abertas.load(Ordering::Relaxed) >= 16 {
            continue;
        }
        abertas.fetch_add(1, Ordering::Relaxed);
        let (erros, abertas, dados, envia) = (erros.clone(), abertas.clone(), dados.clone(), envia.clone());
        thread::spawn(move || {
            let _ = responde(conexao, &dados.0, &dados.1, &erros, &envia);
            abertas.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn responde(mut c: TcpStream, senha: &str, link: &str, erros: &AtomicUsize, envia: &Sender<String>) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(10)))?;
    c.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut leitor = BufReader::new(c.try_clone()?.take(16 * 1024));
    let mut pedido = String::new();
    leitor.read_line(&mut pedido)?;
    let mut tamanho = 0;
    loop {
        let mut l = String::new();
        if leitor.read_line(&mut l)? == 0 || l.trim().is_empty() { break; }
        if let Some((nome, v)) = l.split_once(':') {
            if nome.eq_ignore_ascii_case("content-length") { tamanho = v.trim().parse().unwrap_or(0); }
        }
    }
    let mut partes = pedido.split_whitespace();
    let (metodo, caminho) = (partes.next().unwrap_or(""), partes.next().unwrap_or(""));
    if caminho.strip_prefix('/') != Some(senha) {
        // O navegador pede o icone sozinho; isso nao e tentativa errada.
        if !caminho.is_empty() && caminho != "/favicon.ico" { erros.fetch_add(1, Ordering::Relaxed); }
        return manda(&mut c, "404 Not Found", "<p>Confira o endereço que está na tela do Pyxel.</p>");
    }
    if metodo != "POST" {
        return manda(&mut c, "200 OK", &formulario(link, ""));
    }
    let mut corpo = vec![0; tamanho.min(8 * 1024)];
    leitor.read_exact(&mut corpo)?;
    let codigo = String::from_utf8_lossy(&corpo).split('&').find_map(|p| p.strip_prefix("codigo=").map(decodifica)).unwrap_or_default();
    if !codigo_valido(codigo.trim()) {
        return manda(&mut c, "200 OK", &formulario(link, "<p class=erro>Esse código não parece completo. Copie de novo.</p>"));
    }
    manda(&mut c, "200 OK", "<p>Código enviado. Volte para a tela do Pyxel.</p>")?;
    let _ = envia.send(codigo.trim().to_string());
    Ok(())
}

fn decodifica(t: &str) -> String {
    let b = t.as_bytes();
    let (mut s, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| t.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        s.push(hex.unwrap_or(if b[i] == b'+' { b' ' } else { b[i] }));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&s).into_owned()
}

fn formulario(link: &str, aviso: &str) -> String {
    let link = link.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    format!("<p>1. Entre na sua conta e copie o código que aparecer.</p>\
        <a href=\"{link}\" target=_blank rel=\"noopener noreferrer\">Entrar no Claude</a>\
        <p>2. Volte aqui e cole o código.</p>{aviso}\
        <form method=post><input name=codigo aria-label=Código autocomplete=off autocapitalize=off spellcheck=false required>\
        <button>Enviar para o Pyxel</button></form>")
}

fn manda(c: &mut TcpStream, estado: &str, corpo: &str) -> std::io::Result<()> {
    let pagina = format!("<!doctype html><html lang=pt-BR><meta charset=utf-8>\
        <meta name=viewport content=\"width=device-width,initial-scale=1\"><title>Pyxel OS</title><style>\
        body{{margin:0;min-height:100vh;background:linear-gradient(#280a5a,#7d34d9);color:#f5f7fa;font:18px/1.5 system-ui,sans-serif}}\
        main{{max-width:26rem;margin:auto;padding:2rem 1.25rem}}\
        a,button,input{{display:block;box-sizing:border-box;width:100%;padding:.9rem;border:0;font:inherit;text-align:center}}\
        a,button{{background:#2563eb;color:#fff;text-decoration:none;font-weight:600}}\
        input{{background:#0f172a;color:#f5f7fa;margin-bottom:.75rem}}.erro{{color:#facc15}}\
        </style><main><h1>Pyxel OS</h1>{corpo}</main></html>");
    write!(c, "HTTP/1.1 {estado}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
        Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n{pagina}", pagina.len())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn codigos() {
        assert_eq!(decodifica("abc%23def+x%zz"), "abc#def x%zz");
        assert!(codigo_valido("abcDEF-_123#xyz"));
        assert!(!codigo_valido("curto") && !codigo_valido("abc def ghi jkl") && !codigo_valido("aaaaaaaaaa\nb"));
    }

    #[test]
    fn pagina_recebe_o_codigo() {
        let porta = TcpListener::bind("127.0.0.1:0").unwrap();
        let onde = porta.local_addr().unwrap();
        let (envia, recebe) = channel();
        thread::spawn(move || atende(porta, "senha1".into(), "https://exemplo/?a=1&b=\"2".into(), envia));
        let pede = |t: String| {
            let mut c = TcpStream::connect(onde).unwrap();
            c.write_all(t.as_bytes()).unwrap();
            let mut s = String::new();
            c.read_to_string(&mut s).unwrap();
            s
        };
        assert!(pede("GET /outra HTTP/1.1\r\n\r\n".into()).starts_with("HTTP/1.1 404"));
        let p = pede("GET /senha1 HTTP/1.1\r\n\r\n".into());
        assert!(p.contains("https://exemplo/?a=1&amp;b=&quot;2"));
        let posta = |corpo: &str| pede(format!("POST /senha1 HTTP/1.1\r\nContent-Length: {}\r\n\r\n{corpo}", corpo.len()));
        assert!(posta("codigo=ruim").contains("completo"));
        assert!(posta("codigo=abcdefghij%23klm").contains("enviado"));
        assert_eq!(recebe.recv().unwrap(), "abcdefghij#klm");
    }
}
