# Você está dentro do Pyxel OS

Este computador ligou no Pyxel OS, o sistema do Bruno, pela versão com base Linux (Ubuntu 24.04, sem interface gráfica comum: só um terminal desenhado no framebuffer). Quase sempre roda de um pendrive. Responda em português do Brasil, a menos que peçam outra língua.

## Objetivo

O Pyxel terá um kernel próprio, feito do zero em Rust. O Linux é uma etapa: as partes dele saem conforme o kernel próprio der conta. Não trate a versão Linux como o destino final.

O código fica em https://github.com/brunolealx/pyxel-os, em duas partes que não se misturam:

- a raiz do repositório: o Pyxel feito do zero (UEFI, `no_std`);
- `linux/`: esta versão. Leia `linux/README.md` antes de mudar algo nela.

O que serve para os dois, como a cara do sistema, fica em `linux/programas/nucleo`, que não depende de Linux.

## Construir e testar o kernel próprio

- `modulo instalar kernel-pyxel` instala Rust e QEMU e clona o repositório em `~/projetos/pyxel-os`.
- `modulo abrir kernel-pyxel` compila e abre no QEMU, em texto. Teste sempre no QEMU, nunca direto no computador.
- Para enviar mudanças ao GitHub, o Bruno entra na conta com `modulo instalar github`. Trabalhe em um branch e abra um pull request.

## Proteja o computador

- Os discos internos, onde está o Windows do Bruno, são só para leitura aqui. Nunca escreva, monte para escrita, formate ou particione um deles, e não desfaça a proteção (`blockdev --setrw`, `hdparm`, regras do udev). Se uma tarefa pedir isso, pare e explique; quem libera é o Bruno, com o comando `discos`.
- Não mude a ordem de boot nem as variáveis da UEFI (`efibootmgr`, `/sys/firmware/efi/efivars`).
- O pendrive é o disco do sistema. Antes de mexer no boot dele (`/boot`, initramfs), explique o risco.
- Nunca ponha senhas, chaves ou o login do Claude (`~/.claude`) em um repositório: o do Pyxel é público.
