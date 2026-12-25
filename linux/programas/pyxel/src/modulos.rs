//! Modulos: cada pasta em /usr/share/pyxel/modulos e uma parte que se encaixa no Pyxel.
use crate::{casa, Resultado, AMARELO, NORMAL, VERDE};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const PASTA: &str = "/usr/share/pyxel/modulos";

struct Modulo { nome: String, descricao: String, pasta: PathBuf }

impl Modulo {
    fn le(pasta: &Path) -> Option<Self> {
        let conf = fs::read_to_string(pasta.join("modulo.conf")).ok()?;
        let descricao = conf.lines().find_map(|l| l.strip_prefix("descricao=")).unwrap_or("").to_string();
        Some(Modulo { nome: pasta.file_name()?.to_string_lossy().into_owned(), descricao, pasta: pasta.into() })
    }
    fn marca(&self) -> PathBuf { casa().join(".local/share/pyxel/modulos").join(&self.nome) }
    /// Sem `instalar`, o modulo ja vem pronto.
    fn pronto(&self) -> bool { !self.pasta.join("instalar").exists() || self.marca().exists() }

    fn roda(&self, arquivo: &str) -> Command {
        let mut c = Command::new("bash");
        c.arg(self.pasta.join(arquivo)).env("MODULO", &self.pasta);
        c
    }
}

pub fn comando(args: &[String]) -> Resultado {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] => { lista(); Ok(()) }
        ["instalar", nome] => {
            let m = acha(nome)?;
            if m.pronto() {
                println!("O módulo {nome} já está pronto.");
                return Ok(());
            }
            if !m.roda("instalar").status().is_ok_and(|s| s.success()) {
                return Err(format!("A instalação do módulo {nome} parou com um erro."));
            }
            let marca = m.marca();
            fs::create_dir_all(marca.parent().unwrap()).and_then(|_| fs::write(&marca, "")).map_err(|e| e.to_string())?;
            println!("{VERDE}Módulo {nome} instalado.{NORMAL}");
            Ok(())
        }
        ["abrir", nome] => {
            let m = acha(nome)?;
            if !m.pronto() {
                return Err(format!("Instale primeiro: modulo instalar {nome}"));
            }
            if !m.pasta.join("abrir").exists() {
                return Err(format!("O módulo {nome} não tem o que abrir."));
            }
            Err(m.roda("abrir").exec().to_string())
        }
        _ => Err("Use: modulos, modulo instalar NOME ou modulo abrir NOME".into()),
    }
}

fn acha(nome: &str) -> Result<Modulo, String> {
    let simples = !nome.is_empty() && nome.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    simples.then(|| Modulo::le(&Path::new(PASTA).join(nome))).flatten()
        .ok_or(format!("Não existe o módulo {nome}. Veja a lista com: modulos"))
}

fn lista() {
    let mut todos: Vec<Modulo> = fs::read_dir(PASTA).into_iter().flatten().flatten()
        .filter_map(|e| Modulo::le(&e.path())).collect();
    todos.sort_by(|a, b| a.nome.cmp(&b.nome));
    for m in todos {
        let estado = if m.pronto() { format!("{VERDE}pronto{NORMAL}      ") } else { format!("{AMARELO}não instalado{NORMAL}") };
        println!("  {:<14} {estado}  {}", m.nome, m.descricao);
    }
}
