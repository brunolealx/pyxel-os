// O `pyxel>` de dentro do kernel, na janela e na serial ao mesmo tempo.
use alloc::string::String;

use super::memoria::{self, Mapa};
use super::provas::{self, Prova};
use super::{interrupcoes, janela, mb, teclado};
use crate::{diz, escreve};

const LINHA_MAX: usize = 512;

fn le_linha() -> String {
    let mut linha = String::new();
    loop {
        match interrupcoes::letra() {
            b'\r' | b'\n' => { diz!(""); return linha; }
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
    diz!("Digite 'ajuda' para ver os comandos.\n");
    loop {
        janela::cor(janela::VERDE);
        escreve!("pyxel> ");
        janela::cor(janela::NORMAL);
        let linha = le_linha();
        let (comando, resto) = linha.trim().split_once(' ').unwrap_or((linha.trim(), ""));
        match comando {
            "" => {}
            "ajuda" => {
                diz!("  ajuda      mostra esta lista");
                diz!("  sobre      sobre este kernel");
                diz!("  tempo      ha quanto tempo o kernel esta no comando");
                diz!("  memoria    quanto ha livre");
                diz!("  limpar     limpa a janela");
                diz!("  eco X      repete o texto X");
                diz!("  prova X    testa o kernel: {}", provas::NOMES);
                diz!("  reiniciar  reinicia o computador");
            }
            "sobre" => diz!("  Kernel do Pyxel OS, feito do zero em Rust, sem a UEFI e sem o Linux."),
            "tempo" => {
                let ms = interrupcoes::agora();
                diz!("  {}h {:02}min {:02},{:02}s", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000 / 10);
            }
            "memoria" => diz!("  {} MB livres", mb(memoria::livres())),
            "limpar" => janela::limpa(),
            "eco" => diz!("  {resto}"),
            "prova" => match Prova::le(resto.trim().as_bytes()) {
                Some(p) if p != Prova::Nenhuma => p.roda(mapa),
                _ => diz!("  Use: prova {}", provas::NOMES),
            },
            "reiniciar" => {
                diz!("  Reiniciando...");
                teclado::reinicia();
                interrupcoes::espera(500);
                diz!("  O computador nao aceitou. Desligue no botao.");
            }
            _ => diz!("  Comando nao reconhecido. Digite 'ajuda'."),
        }
    }
}
