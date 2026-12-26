# Pyxel OS

O sistema operacional do Bruno. Este arquivo é a memória geral do projeto: todo Claude Code o lê sozinho ao abrir o repositório. A história, o estado de cada parte, as decisões e os próximos passos estão em [`docs/DOSSIE.md`](docs/DOSSIE.md). Leia o dossiê antes de começar um trabalho novo.

## Objetivo

Ligar o computador direto no Pyxel e usar o Claude Code ali dentro, em cima de um **kernel próprio em Rust**. O Linux é uma etapa: sai quando o kernel próprio der conta.

## As partes, que não se misturam

| Pasta | O que é | Leia antes de mexer |
|---|---|---|
| raiz, `src/` | O Pyxel OS feito do zero. O kernel próprio fica em `src/kernel/` | `README.md` |
| `programas/` | Programas que rodam no kernel próprio, em modo usuário | `programas/README.md` |
| `linux/` | O Pyxel Linux: base Ubuntu 24.04, com o Claude Code dentro | `linux/README.md` |
| `iniciador/` | `Pyxel.exe`: no Windows, baixa o sistema e abre no QEMU | `iniciador/README.md` |
| `ponte/` | `Ponte.exe`: liga o comando `claude` do sistema ao Claude Code do Windows | `ponte/README.md` |

- O que é do Windows fica só em `iniciador/`, `ponte/` e nas pastas `abrir-no-windows`, `gravar-pendrive` e `preparar-ssd` de `linux/`. Código, versão e PR separados dos do sistema.
- `linux/programas/nucleo` (o desenho da tela) é usado pelos dois sistemas. Uma mudança nele pede teste nos dois.

## Como trabalhar com o Bruno

- Responda em português do Brasil, simples e direto. Diga o que foi testado e o que não foi.
- Comandos, nomes, comentários e textos do sistema são em português. O terminal do kernel também aceita inglês.
- Os textos do código do sistema feito do zero ficam sem acento, porque a fonte da tela é só ASCII.
- Trabalhe em um branch e abra um PR. O Bruno autorizou fazer o merge sem perguntar quando o PR deste repositório está testado.
- Antes de começar, e de novo antes do merge, rode `git fetch` e veja os PRs abertos: costuma haver mais de uma sessão do Claude mexendo no kernel.

## Compilar, testar e entregar o sistema da raiz

    cargo build --release --target x86_64-unknown-uefi
    python3 testes/kernel.py            # tudo, no QEMU; palavras escolhem os casos, -v mostra tudo
    python3 testes/cripto.py            # criptografia e TLS, contra o OpenSSL
    base64 -w 76 target/x86_64-unknown-uefi/release/meu-so.efi > BOOTX64.EFI.b64

- O `rust-toolchain.toml` baixa os alvos que faltarem. Os pacotes que o teste pede estão no começo do `testes/kernel.py`. `FOTOS=pasta` guarda fotos das telas.
- **O `Pyxel.exe` baixa o `BOOTX64.EFI.b64` do `main`.** Sem refazer esse arquivo, a mudança não chega ao Bruno. Refaça com o mesmo binário que passou nos testes.
- Ao mudar a versão, mude em `Cargo.toml`, `Cargo.lock`, `src/main.rs` (3 lugares) e na lista do `README.md`.
- Se o `BOOTX64.EFI.b64` der conflito, não junte à mão: junte o código, compile e gere outro.
- O Pyxel Linux tem outra versão, em `linux/programas/pyxel/Cargo.toml`. Mudar esse número no `main` publica uma atualização para quem usa.

## Regras do kernel

- 100% Rust, sem C e sem bibliotecas de fora. O Assembly inevitável fica dentro do Rust. O teste confere.
- A troca de tarefa só acontece em `tarefas::cede` e no que a chama (`interrupcoes::espera` e `ate`, `tarefas::letra`, `xhci::dorme`). Não chame no meio de uma mudança, nem com algo do heap vivo do lado de um programa: ele pode ser parado ali.
- Só a tarefa do terminal chama `usb::cuida` e mexe na lista do USB. Os programas pedem arquivos, e o terminal atende (`guardados::atende`), só na pasta `dados/NOME` de cada um. A interrupção do timer só recolhe respostas e não usa o heap.
- Os drivers de SATA, NVMe e IDE não têm ordem de escrever, e devem continuar assim. O kernel grava só em pendrive e disco virtio, em FAT, e nunca na pasta `EFI`.
- Em computador de verdade o Pyxel fica na UEFI, e o comando `kernel` passa para o kernel próprio. Só em máquina virtual ele assume sozinho.
- Passar no QEMU não prova que funciona em um computador de verdade. Diga isso ao entregar.

## Segurança

- Nunca escreva, formate ou particione um disco interno, nem mude a ordem de boot, sem o Bruno pedir e confirmar. É onde está o Windows. Teste em discos virtuais.
- **Este repositório é público.** Nada de senha, chave, login do Claude (`~/.claude`), nem dado pessoal do Bruno ou do computador dele, em código, documento, foto ou PR.
- O Claude dentro do Pyxel usa o login do próprio Claude Code. Não use chave de API, que é cobrada à parte, nem copie o login para a imagem.

## Manter esta memória

Ao terminar um passo, atualize o `docs/DOSSIE.md` no mesmo PR: o estado da parte, a decisão nova do Bruno e o próximo passo. Regra que vale sempre vem para cá, em uma linha. O que o código ou o `README.md` já dizem não precisa ser repetido.
