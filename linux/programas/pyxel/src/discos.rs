//! Os discos internos do computador entram so para leitura (`60-pyxel-protege.rules`).
//! Liberar um deles e escolha da pessoa, no teclado: um programa nao consegue por aqui.
use crate::{saida, Resultado, AMARELO, NORMAL, VERDE};
use std::io::{self, IsTerminal, Write};
use std::process::Command;

struct Disco { nome: String, tamanho: String, protegido: bool, modelo: String }

fn todos() -> Vec<Disco> {
    let s = saida(&["lsblk", "-dnr", "-o", "NAME,SIZE,RO,TYPE,MODEL"]).unwrap_or_default();
    s.lines().filter_map(le).collect()
}

fn le(linha: &str) -> Option<Disco> {
    let mut p = linha.split(' ');
    let (nome, tamanho, ro, tipo) = (p.next()?, p.next()?, p.next()?, p.next()?);
    (tipo == "disk").then(|| Disco {
        nome: nome.into(), tamanho: tamanho.into(), protegido: ro == "1",
        // O lsblk escreve espacos do modelo como \x20
        modelo: p.next().unwrap_or("").replace("\\x20", " "),
    })
}

pub fn comando(args: &[String]) -> Resultado {
    match args {
        [] => {
            for d in todos() {
                let estado = if d.protegido { format!("{VERDE}protegido{NORMAL}") } else { format!("{AMARELO}liberado{NORMAL} ") };
                println!("  {:<10} {:>8}  {estado}  {}", d.nome, d.tamanho, d.modelo);
            }
            println!("\nProtegido é só para leitura. Para liberar um até desligar: discos liberar NOME");
            Ok(())
        }
        [acao, nome] if acao == "liberar" => libera(nome),
        _ => Err("Use: discos ou discos liberar NOME".into()),
    }
}

fn libera(nome: &str) -> Resultado {
    let d = todos().into_iter().find(|d| d.nome == nome).ok_or(format!("Não existe o disco {nome}. Veja a lista com: discos"))?;
    if !d.protegido {
        println!("O disco {nome} já está liberado.");
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        return Err("Só dá para liberar um disco pelo teclado.".into());
    }
    println!("{AMARELO}{} {} pode ser o disco do Windows. Liberado, um erro pode apagar tudo nele.{NORMAL}", d.modelo, d.tamanho);
    print!("Para liberar até desligar, digite o nome do disco ({nome}): ");
    let mut resposta = String::new();
    io::stdout().flush().and_then(|_| io::stdin().read_line(&mut resposta)).map_err(|e| e.to_string())?;
    if resposta.trim() != nome {
        println!("Continua protegido.");
        return Ok(());
    }
    let feito = Command::new("sudo").args(["blockdev", "--setrw", &format!("/dev/{nome}")]).status().is_ok_and(|s| s.success());
    if feito { println!("Disco {nome} liberado até desligar."); Ok(()) } else { Err("Não consegui liberar o disco.".into()) }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_a_lista() {
        let d = le(r"nvme0n1 476.9G 1 disk Um\x20Modelo").unwrap();
        assert_eq!((d.nome.as_str(), d.protegido, d.modelo.as_str()), ("nvme0n1", true, "Um Modelo"));
        assert!(!le("sda 14.9G 0 disk").unwrap().protegido);
        assert!(le("sr0 1024M 0 rom X").is_none());
    }
}
