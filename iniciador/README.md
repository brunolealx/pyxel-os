# Iniciador do Pyxel OS para Windows

O `Pyxel.exe` não faz parte do Pyxel OS. É só um atalho para Windows: atualiza o sistema pelo GitHub e abre no QEMU, sem janela de console. Sem internet, abre a última versão salva.

Se o [`Ponte.exe`](../ponte/) estiver na mesma pasta, ele também abre e fecha a ponte que liga o sistema ao Claude Code.

Para compilar no Linux (precisa do `gcc-mingw-w64-x86-64`):

    rustup target add x86_64-pc-windows-gnu
    cargo build --release --target x86_64-pc-windows-gnu
