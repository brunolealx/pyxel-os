//! Quanto do kernel proprio esta pronto. O planeta do fundo se junta conforme estes numeros.
//!
//! Quem terminar um passo do kernel muda aqui o quanto aquela etapa esta pronta.

/// Nome, peso no total e quanto ja esta pronto, os dois em porcentagem.
pub const ETAPAS: [(&str, u32, u32); 12] = [
    ("ligar", 1, 100),
    ("memoria", 2, 100),
    ("relogio", 1, 100),
    ("teclado", 1, 100),
    ("tela", 2, 100),
    ("rodar programas", 5, 100),
    // Em um nucleo so do processador, e um programa ainda nao abre outro
    ("varios programas ao mesmo tempo", 10, 80),
    // So le, e so em FAT, de disco IDE ou pendrive
    ("disco e arquivos", 12, 20),
    // Teclado, hub e pendrive so para ler. Faltam mouse, escrever, e a prova em um PC de verdade
    ("USB", 13, 70),
    // So a placa virtual do QEMU
    ("rede", 13, 10),
    ("internet segura", 10, 0),
    ("imitar o Linux para o Claude Code abrir", 30, 0),
];

/// De 0 a 100, arredondado para baixo: so chega a 100 com tudo pronto.
pub const fn kernel_pronto() -> u32 {
    let (mut soma, mut i) = (0, 0);
    while i < ETAPAS.len() {
        soma += ETAPAS[i].1 * ETAPAS[i].2;
        i += 1;
    }
    soma / 100
}
