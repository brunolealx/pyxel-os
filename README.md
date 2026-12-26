# Pyxel OS

Sistema operacional do Bruno, feito do zero em Rust (no_std, direto na UEFI).

- v0.1 - primeiro boot em C puro
- v0.2 - refeito em Rust
- v0.3 - shell com comandos: ajuda, sobre, limpar, eco, sair
- v1.6 - abre direto na tela gráfica, com o terminal na janela e relógio na barra
- v1.7 - comando `claude`: conversa com o Claude pela rede, com TCP próprio
- v1.8 - o kernel próprio assume na abertura, com rede, disco e desligamento sem a UEFI
- v1.9 - o kernel roda programas, isolados dele: `programas` e `rodar`
- v1.10 - vários programas ao mesmo tempo: `rodar X &`, `abertos`, `frente` e `parar`
- v1.11 - abre em menos da metade do tempo, com disco virtio (precisa do `Pyxel.exe` novo)

Nasceu em 25/12/2026. Arquitetura: interface, serviços, kernel e drivers em Rust; Assembly só no baixo nível.

`BOOTX64.EFI.b64` é o sistema pronto (base64). O iniciador baixa e decodifica a cada abertura.

O kernel próprio fica em `src/kernel/`. Na abertura ele sai da UEFI e fica com o computador: memória, interrupções, timer, teclado, tela, rede, disco e energia. A janela é desenhada pelo mesmo `linux/programas/nucleo` da versão Linux.

- Ele assume sozinho quando sabe usar a tela e a placa de rede (virtio, a do QEMU). Em outros computadores o Pyxel fica na UEFI, como antes, e o comando `kernel` passa para ele. Para ficar na UEFI no QEMU, segure `u` na abertura.
- Aparelhos que ele conhece: teclado PS/2, rede virtio 1.0 e discos virtio e IDE com FAT16 ou FAT32, só para leitura. Ainda não conhece USB, SATA, NVMe nem placas de rede de verdade.
- Roda até 15 programas ao mesmo tempo, dos que vêm com o sistema ou da pasta `programas` do disco. Um programa só mexe na própria memória: se errar, só ele para. Como fazer um está em [`programas/`](programas/).

Para compilar: `cargo build --release --target x86_64-unknown-uefi`. `python3 testes/kernel.py` testa tudo no QEMU, com uma ponte de mentira no lugar do Claude.

O iniciador para Windows é um programa separado, em [`iniciador/`](iniciador/); não faz parte do sistema.

O comando `claude` precisa da ponte, outro programa separado para Windows, em [`ponte/`](ponte/). Sem ela, por exemplo com boot direto pelo pendrive, o resto do sistema funciona normalmente.

Uma versão separada, com base no kernel Linux e com o Claude Code rodando dentro, fica em [`linux/`](linux/). Ela é uma etapa até o kernel próprio dar conta de tudo.

A fonte da tela é a [Spleen](https://github.com/fcambus/spleen), de Frederic Cambus (licença BSD de 2 cláusulas, em `src/fonte.rs`).
