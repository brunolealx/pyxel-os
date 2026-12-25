// O `pyxel>` de dentro do kernel, ainda so em texto pela serial.
use alloc::string::String;

use super::memoria::{self, Mapa};
use super::provas::{self, Prova};
use super::{interrupcoes, mb, teclado};
use crate::{escreve, serial};

const LINHA_MAX: usize = 512;

fn le_linha() -> String {
    let mut linha = String::new();
    loop {
        match interrupcoes::letra() {
            b'\r' | b'\n' => { serial!(""); return linha; }
            8 | 127 => if linha.pop().is_some() { escreve!("\x08 \x08"); },
            l @ 32..=126 if linha.len() < LINHA_MAX => {
                linha.push(l as char);
                escreve!("{}", l as char);
            }
            _ => {}
        }
    }
}

pub fn abre(mapa: &Mapa) -> ! {
    serial!("Digite 'ajuda' para ver os comandos.\n");
    loop {
        escreve!("pyxel> ");
        let linha = le_linha();
        let (comando, resto) = linha.trim().split_once(' ').unwrap_or((linha.trim(), ""));
        match comando {
            "" => {}
            "ajuda" => {
                serial!("  ajuda      mostra esta lista");
                serial!("  sobre      sobre este kernel");
                serial!("  tempo      ha quanto tempo o kernel esta no comando");
                serial!("  memoria    quanto ha livre");
                serial!("  eco X      repete o texto X");
                serial!("  prova X    testa o kernel: {}", provas::NOMES);
                serial!("  reiniciar  reinicia o computador");
            }
            "sobre" => serial!("  Kernel do Pyxel OS, feito do zero em Rust, sem a UEFI e sem o Linux."),
            "tempo" => {
                let ms = interrupcoes::agora();
                serial!("  {}h {:02}min {:02},{:02}s", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000 / 10);
            }
            "memoria" => serial!("  {} MB livres", mb(memoria::livres())),
            "eco" => serial!("  {resto}"),
            "prova" => match Prova::le(resto.trim().as_bytes()) {
                Some(p) if p != Prova::Nenhuma => p.roda(mapa),
                _ => serial!("  Use: prova {}", provas::NOMES),
            },
            "reiniciar" => {
                serial!("  Reiniciando...");
                teclado::reinicia();
                interrupcoes::espera(500);
                serial!("  O computador nao aceitou. Desligue no botao.");
            }
            _ => serial!("  Comando nao reconhecido. Digite 'ajuda'."),
        }
    }
}
