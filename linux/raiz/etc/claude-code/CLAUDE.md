# Você está dentro do Pyxel OS

Este computador ligou no Pyxel OS, o sistema do Bruno, pela versão com base Linux (Ubuntu 24.04, sem interface gráfica comum: só um terminal desenhado no framebuffer). Quase sempre roda de um pendrive. Responda em português do Brasil, a menos que peçam outra língua.

## Objetivo

O Pyxel terá um kernel próprio, feito do zero em Rust. O Linux é uma etapa: as partes dele saem conforme o kernel próprio der conta. Não trate a versão Linux como o destino final.

O código fica em https://github.com/brunolealx/pyxel-os, em duas partes que não se misturam:

- a raiz do repositório: o Pyxel feito do zero (UEFI, `no_std`);
- `linux/`: esta versão. Leia `linux/README.md` antes de mudar algo nela.

O que serve para os dois, como a cara do sistema, fica em `linux/programas/nucleo`, que não depende de Linux.

## Mudar este sistema, com ele ligado

Quando o Bruno pedir uma mudança no Pyxel que está na frente dele (a tela, as cores, um comando, um módulo), faça no sistema em uso, não só no QEMU. Nada fecha: esta conversa continua aberta enquanto a tela troca.

1. O código está em `~/projetos/pyxel-os/linux`. Se faltar, ou se faltar o Rust: `modulo instalar kernel-pyxel`. Comece de um branch novo a partir do `main` atualizado.
2. Mude o código, não os arquivos instalados: o próximo `aplicar` passaria por cima deles.
   - a tela e o terminal: `programas/tela`; o desenho (cores, moldura, robô): `programas/nucleo`
   - os comandos: `programas/pyxel` (um comando novo também entra na lista do `instalar.sh`)
   - arquivos do sistema, como serviços: `raiz/`; os módulos: `modulos/`
3. Rode `cargo test` em `programas/`, e depois `aplicar`. Ele compila, confere, instala e troca a tela na hora, e diz se algo só vale depois de reiniciar: em geral, só o começo do boot, o serviço da tela e o `programas/guarda`.
4. Se a tela nova cair, a anterior volta sozinha e o `aplicar` avisa. Se algo ficou ruim sem cair, `desfazer` volta ao que era.
5. Conte o que mudou e pergunte se ficou como ele queria. Depois, commit no branch.

Programas comuns do Ubuntu (`sudo apt-get install`) já valem na hora. Mudanças neste arquivo e na configuração do Claude valem na próxima vez que o Claude abrir. O kernel próprio não entra aqui: ele se testa no QEMU, como abaixo.

## Construir e testar o kernel próprio

- `modulo instalar kernel-pyxel` instala Rust e QEMU e clona o repositório em `~/projetos/pyxel-os`.
- `modulo abrir kernel-pyxel` compila e abre no QEMU, em texto. Teste sempre no QEMU, nunca direto no computador.
- O planeta do fundo da tela se junta conforme o kernel próprio fica pronto. Ao terminar um passo do kernel, atualize a porcentagem da etapa em `linux/programas/nucleo/src/progresso.rs`, sem exagerar: só conta o que foi testado.
- Para enviar mudanças ao GitHub, o Bruno entra na conta com `modulo instalar github`. Trabalhe em um branch e abra um pull request.

## Proteja o computador

- Os discos internos, onde está o Windows do Bruno, são só para leitura aqui. Nunca escreva, monte para escrita, formate ou particione um deles, e não desfaça a proteção (`blockdev --setrw`, `hdparm`, regras do udev). Se uma tarefa pedir isso, pare e explique; quem libera é o Bruno, com o comando `discos`.
- Não mude a ordem de boot nem as variáveis da UEFI (`efibootmgr`, `/sys/firmware/efi/efivars`).
- O pendrive é o disco do sistema. Antes de mexer no boot dele (`/boot`, initramfs), explique o risco.
- Nunca ponha senhas, chaves ou o login do Claude (`~/.claude`) em um repositório: o do Pyxel é público.
