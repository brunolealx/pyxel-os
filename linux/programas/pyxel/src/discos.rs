//! Os discos internos do computador entram so para leitura (`60-pyxel-protege.rules`).
//! Quando o Pyxel mora no mesmo disco do Windows, isso vale para cada particao que nao e dele.
//! Liberar um deles e escolha da pessoa, no teclado: um programa nao consegue por aqui.
use crate::{saida, Resultado, AMARELO, NORMAL, VERDE};
use std::io::{self, IsTerminal, Write};
use std::process::Command;

struct Disco { nome: String, tamanho: String, protegido: bool, modelo: String }

fn todos() -> Vec<Disco> {
    let s = saida(&["lsblk", "-nr", "-o", "NAME,SIZE,RO,TYPE,PARTTYPENAME,MODEL"]).unwrap_or_default();
    lista(&s)
}

/// Todos os discos, e as particoes protegidas dentro de um disco liberado.
fn lista(lsblk: &str) -> Vec<Disco> {
    let mut disco_protegido = false;
    lsblk.lines().filter_map(le).filter(|(d, particao)| {
        if !particao { disco_protegido = d.protegido }
        !particao || (d.protegido && !disco_protegido)
    }).map(|(d, _)| d).collect()
}

fn le(linha: &str) -> Option<(Disco, bool)> {
    let mut p = linha.split(' ');
    let (nome, tamanho, ro, tipo) = (p.next()?, p.next()?, p.next()?, p.next()?);
    let (tipo_particao, modelo) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
    let particao = tipo == "part";
    (tipo == "disk" || particao).then(|| (Disco {
        nome: nome.into(), tamanho: tamanho.into(), protegido: ro == "1",
        // O lsblk escreve espacos como \x20
        modelo: if particao { tipo_particao } else { modelo }.replace("\\x20", " "),
    }, particao))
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
        let nomes = |s| lista(s).into_iter().map(|d| (d.nome, d.protegido, d.modelo)).collect::<Vec<_>>();
        let d = |n: &str, p, m: &str| (n.to_string(), p, m.to_string());
        // Pelo pendrive: o disco do Windows inteiro protegido
        let s = "sda 14.9G 0 disk  USB\nsda3 14G 0 part Linux\\x20filesystem \nnvme0n1 476.9G 1 disk  Um\\x20Modelo\nnvme0n1p1 100M 1 part EFI\\x20System \nsr0 1024M 0 rom  X";
        assert_eq!(nomes(s), [d("sda", false, "USB"), d("nvme0n1", true, "Um Modelo")]);
        // Pelo SSD: so as particoes do Windows
        let s = "nvme0n1 476.9G 0 disk  M\nnvme0n1p3 400G 1 part Microsoft\\x20basic\\x20data \nnvme0n1p5 50G 0 part Linux\\x20root ";
        assert_eq!(nomes(s), [d("nvme0n1", false, "M"), d("nvme0n1p3", true, "Microsoft basic data")]);
    }
}
