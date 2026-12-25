# Ponte do Pyxel OS

O `Ponte.exe` não faz parte do Pyxel OS. É um programa do Windows que liga o comando `claude` do sistema ao [Claude Code](https://code.claude.com) instalado no PC.

O Pyxel OS ainda não tem HTTPS nem login. Ele manda a pergunta para a ponte, a ponte chama o Claude Code e devolve a resposta aos poucos. O uso sai do limite do plano do Claude da conta conectada. A ponte não lê nem guarda o login e ignora `ANTHROPIC_API_KEY`, que é cobrada por uso.

## Usar

1. Instale o Claude Code no Windows (`winget install Anthropic.ClaudeCode`), rode `claude` uma vez e entre na sua conta.
2. Deixe o `Ponte.exe` na mesma pasta do `Pyxel.exe`. O `Pyxel.exe` abre e fecha a ponte sozinho.
3. No Pyxel OS, digite `claude`.

## Segurança

- Só aceita conexões do próprio PC (`127.0.0.1`).
- Cria uma senha nova a cada abertura e só responde a quem prova que a conhece.
- O Claude roda sem nenhuma ferramenta: conversa, mas não lê arquivos nem executa comandos.

## Protocolo

A ponte grava `EFI/BOOT/ponte.txt` no disco do sistema, com `ip:porta` na primeira linha e a senha (64 letras) na segunda. Cada pergunta usa uma conexão TCP:

1. Ponte: `PYXEL1 <32 letras sorteadas>\n`
2. Sistema: `<N ou C> <tamanho, 4 dígitos> <prova, 64 letras>\n` e a pergunta. `N` começa outra conversa, `C` continua. A prova é HMAC-SHA256(senha, letras sorteadas + modo + pergunta).
3. Ponte: a resposta em ASCII, terminada pelo byte `0x04`. Depois de um byte `0x15`, o texto é um aviso de erro.

Fechar a conexão antes do fim cancela a resposta.

## Compilar

No Linux, com o `gcc-mingw-w64-x86-64`:

    rustup target add x86_64-pc-windows-gnu
    cargo build --release --target x86_64-pc-windows-gnu
