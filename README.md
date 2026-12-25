# Pyxel OS

Sistema operacional do Bruno, feito do zero em Rust (no_std, direto na UEFI).

- v0.1 - primeiro boot em C puro
- v0.2 - refeito em Rust
- v0.3 - shell com comandos: ajuda, sobre, limpar, eco, sair
- v1.6 - abre direto na tela gráfica, com o terminal na janela e relógio na barra
- v1.7 - comando `claude`: conversa com o Claude pela rede, com TCP próprio

Nasceu em 25/12/2026. Arquitetura: interface, serviços, kernel e drivers em Rust; Assembly só no baixo nível.

`BOOTX64.EFI.b64` é o sistema pronto (base64). O iniciador baixa e decodifica a cada abertura.

O kernel próprio fica em `src/kernel/`. O comando `kernel` sai da UEFI e passa o computador para ele: por enquanto só no QEMU, com memória, timer, teclado e tela próprios. A janela é desenhada pelo mesmo `linux/programas/nucleo` da versão Linux. `python3 testes/kernel.py` testa tudo.

O iniciador para Windows é um programa separado, em [`iniciador/`](iniciador/); não faz parte do sistema.

O comando `claude` precisa da ponte, outro programa separado para Windows, em [`ponte/`](ponte/). Sem ela, por exemplo com boot direto pelo pendrive, o resto do sistema funciona normalmente.

Uma versão separada, com base no kernel Linux e com o Claude Code rodando dentro, fica em [`linux/`](linux/). Ela é uma etapa até o kernel próprio dar conta de tudo.

A fonte da tela é a [Spleen](https://github.com/fcambus/spleen), de Frederic Cambus (licença BSD de 2 cláusulas, em `src/fonte.rs`).
