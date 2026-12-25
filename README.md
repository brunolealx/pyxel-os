# Pyxel OS

Sistema operacional do Bruno, feito do zero em Rust (no_std, direto na UEFI).

- v0.1 - primeiro boot em C puro
- v0.2 - refeito em Rust
- v0.3 - shell com comandos: ajuda, sobre, limpar, eco, sair
- v1.6 - abre direto na tela grafica, com o terminal na janela e relogio na barra

Nasceu em 25/12/2026. Arquitetura: interface, serviços, kernel e drivers em Rust; Assembly só no baixo nível.

`BOOTX64.EFI.b64` é o sistema pronto (base64). O iniciador do Bruno baixa e decodifica a cada abertura.

A fonte da tela e a [Spleen](https://github.com/fcambus/spleen), de Frederic Cambus (licença BSD de 2 cláusulas, em `src/fonte.rs`).
