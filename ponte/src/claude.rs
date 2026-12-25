//! Chama o Claude Code instalado neste PC, com a conta em que ele ja esta conectado.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::{env, fs, thread};

use serde_json::Value;

const INSTRUCOES: &str = "Voce conversa com o Bruno pelo terminal do Pyxel OS, o sistema operacional \
que ele criou em Rust. Responda em portugues do Brasil, de forma direta e curta. O terminal mostra so \
texto puro e nao rola para tras: nao use markdown, tabelas, emojis nem blocos de codigo com crases. \
Aqui voce so conversa, sem acesso a arquivos, comandos ou internet.";

const FALTA_CLAUDE: &str = "O Claude Code não está instalado neste PC. No Windows, abra o PowerShell e rode:\n\
winget install Anthropic.ClaudeCode\nDepois rode claude uma vez, entre na sua conta e tente de novo.";
const FALTA_CONTA: &str = "O Claude Code deste PC não está conectado na sua conta. No Windows, abra o \
PowerShell, rode claude, entre na sua conta e tente de novo.";

/// Procura o Claude Code no PATH e nas pastas onde os instaladores o colocam.
fn programa() -> Option<PathBuf> {
    let nomes: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let mut pastas: Vec<PathBuf> = env::var_os("PATH").map(|p| env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(casa) = env::home_dir() {
        pastas.push(casa.join(".local").join("bin"));
    }
    if let Some(p) = env::var_os("APPDATA") {
        pastas.push(PathBuf::from(p).join("npm"));
    }
    if let Some(p) = env::var_os("LOCALAPPDATA") {
        pastas.push(PathBuf::from(p).join("Microsoft").join("WinGet").join("Links"));
    }
    pastas.iter().flat_map(|p| nomes.iter().map(move |n| p.join(n))).find(|p| p.is_file())
}

fn iniciar(conversa: Option<&str>) -> Result<Child, String> {
    let programa = programa().ok_or(FALTA_CLAUDE)?;
    // Pasta vazia so da ponte, para o Claude nao ler nada dos projetos do PC.
    let pasta = env::temp_dir().join("pyxel-ponte");
    fs::create_dir_all(&pasta).map_err(|e| format!("Não consegui criar a pasta da ponte: {e}"))?;
    let mut c = Command::new(programa);
    c.current_dir(pasta)
        .args(["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        // So conversa: nenhuma ferramenta, nem as configuracoes, comandos e MCP do PC.
        .args(["--tools", "", "--safe-mode", "--strict-mcp-config", "--disable-slash-commands"])
        .args(["--permission-mode", "dontAsk", "--system-prompt", INSTRUCOES])
        // Usa sempre a conta conectada, nunca uma chave de API cobrada por uso.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(id) = conversa {
        c.args(["--resume", id]);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.spawn().map_err(|e| format!("Não consegui abrir o Claude Code: {e}"))
}

/// Faz uma pergunta e entrega a resposta aos pedacos. Se o Pyxel OS desligar
/// a conexao (`cliente`), para o Claude no meio.
pub fn perguntar(
    texto: &str,
    conversa: &mut Option<String>,
    cliente: &TcpStream,
    mostrar: &mut impl FnMut(&str) -> io::Result<()>,
) -> Result<(), String> {
    let continuando = conversa.is_some();
    let mut filho = iniciar(conversa.as_deref())?;
    let mut entrada = filho.stdin.take().expect("stdin foi pedido");
    let saida = filho.stdout.take().expect("stdout foi pedido");
    let mut erros = filho.stderr.take().expect("stderr foi pedido");
    let filho = Arc::new(Mutex::new(filho));

    // Le o stderr em paralelo, senao o Claude pode travar com ele cheio.
    let erros = thread::spawn(move || {
        let mut s = String::new();
        let _ = erros.read_to_string(&mut s);
        s
    });
    // O Pyxel OS nao manda mais nada: qualquer retorno aqui e a conexao fechando.
    let cancelou = Arc::new(AtomicBool::new(false));
    let (vigiado, avisa) = (filho.clone(), cancelou.clone());
    let mut conexao = cliente.try_clone().map_err(|e| e.to_string())?;
    thread::spawn(move || {
        let _ = conexao.read(&mut [0u8; 1]);
        avisa.store(true, Ordering::SeqCst);
        let _ = vigiado.lock().unwrap_or_else(|e| e.into_inner()).kill();
    });

    // Para o Claude Code, "/" no comeco e comando dele e "@pasta" le arquivos do PC.
    // O espaco e o arroba largo fazem os dois chegarem como texto comum.
    let _ = entrada.write_all(format!(" {}", texto.replace('@', "\u{FF20}")).as_bytes());
    drop(entrada);

    let mut mostrou = false;
    let mut sem_conta = false;
    let mut fim: Option<Result<(), String>> = None;
    for linha in BufReader::new(saida).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&linha) else { continue };
        if let Some(id) = v["session_id"].as_str() {
            *conversa = Some(id.to_string());
        }
        match v["type"].as_str() {
            Some("stream_event") => {
                let e = &v["event"];
                if e["type"] == "content_block_start" && e["content_block"]["type"] == "text" && mostrou {
                    let _ = mostrar("\n");
                }
                if let Some(t) = e["delta"]["text"].as_str() {
                    mostrou = true;
                    if mostrar(t).is_err() {
                        break;
                    }
                }
            }
            Some("assistant") if v["error"] == "authentication_failed" => sem_conta = true,
            // Nem comecou, por exemplo porque a conversa anterior sumiu: tratado la embaixo.
            Some("result") if v["subtype"] == "error_during_execution" && !mostrou => {}
            Some("result") => {
                let texto = v["result"].as_str().unwrap_or_default();
                fim = Some(if v["is_error"] == true {
                    Err(if texto.is_empty() { "O Claude Code parou com um erro.".into() } else { texto.to_string() })
                } else {
                    // Respostas que nao passam pelo modelo chegam so aqui.
                    if !mostrou {
                        let _ = mostrar(texto);
                    }
                    Ok(())
                });
            }
            _ => {}
        }
    }
    {
        let mut f = filho.lock().unwrap_or_else(|e| e.into_inner());
        let _ = f.kill();
        let _ = f.wait();
    }
    if sem_conta {
        *conversa = None;
        return Err(FALTA_CONTA.into());
    }
    if let Some(fim) = fim {
        return fim;
    }
    // Cancelada no meio, a conversa continua valendo para a proxima pergunta.
    if cancelou.load(Ordering::SeqCst) {
        return Ok(());
    }
    *conversa = None;
    // A conversa anterior pode nao existir mais: tenta de novo com uma nova.
    if continuando && !mostrou {
        return perguntar(texto, conversa, cliente, mostrar);
    }
    let e = erros.join().unwrap_or_default();
    Err(if e.contains("unknown option") {
        "O Claude Code deste PC está desatualizado. No Windows, rode: claude update".into()
    } else {
        format!("O Claude Code parou sem responder. {}", e.trim())
    })
}
