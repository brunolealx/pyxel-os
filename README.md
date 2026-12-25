# Pyxel OS

Sistema operacional do Bruno, feito do zero em Rust (no_std, direto na UEFI).

- v0.1 - primeiro boot em C puro
- v0.2 - refeito em Rust
- v0.3 - shell com comandos: ajuda, sobre, limpar, eco, sair

Nasceu em 25/12/2026. Arquitetura: interface, serviços, kernel e drivers em Rust; Assembly só no baixo nível.

`BOOTX64.EFI.b64` é o sistema pronto (base64). O iniciador baixa e decodifica a cada abertura.

## Iniciador

`iniciador/` é o `Pyxel.exe`, também em Rust: atualiza o sistema pelo GitHub e abre no QEMU, sem janela de console. Sem internet, abre a última versão salva.

Para compilar no Linux (precisa do `gcc-mingw-w64-x86-64`):

    rustup target add x86_64-pc-windows-gnu
    cd iniciador && cargo build --release --target x86_64-pc-windows-gnu
