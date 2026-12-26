#![no_std]
#![no_main]
use pyxel::{cor, diz, Cor};

pyxel::programa!(principal);

fn principal(nome: &str) {
    cor(Cor::Ciano);
    diz!("  Ola, {}! Eu sou um programa de verdade:", if nome.is_empty() { "Bruno" } else { nome });
    diz!("  rodo fora do kernel, e so mexo na minha memoria.");
}
