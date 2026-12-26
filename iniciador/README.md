# Iniciador do Pyxel OS para Windows

O `Pyxel.exe` não faz parte do Pyxel OS. É só um atalho para Windows: atualiza o sistema pelo GitHub e abre no QEMU, sem janela de console. Sem internet, abre a última versão salva.

Os arquivos criados dentro do Pyxel ficam em `arquivos.img`, um disco de 64 MB que o `Pyxel.exe` cria ao lado dele na primeira vez e nunca apaga.

Se o [`Ponte.exe`](../ponte/) estiver na mesma pasta, ele também abre e fecha a ponte que liga o sistema ao Claude Code.

O GitHub monta o `Pyxel.exe` a cada PR que mexe nele, e confere se ele abre: baixe em Actions, `iniciador`, no fim da página da execução. Montado no Linux, com o MinGW, ele já saiu caindo ao abrir.

Para compilar no Windows (precisa do Visual Studio Build Tools):

    cargo build --release
