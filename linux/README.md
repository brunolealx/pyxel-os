# Pyxel OS com base Linux

Uma versão do Pyxel que liga sozinha pelo pendrive e roda o Claude Code dentro dela, com a sua conta. É separada do Pyxel feito do zero, que fica na raiz do repositório e continua sendo o objetivo: o Linux entra aqui como uma etapa, para ser trocado aos poucos pelo kernel próprio.

## Como é dividido

| Pasta | O que é | Depende do Linux? |
| --- | --- | --- |
| `programas/nucleo` | A cara do Pyxel: fundo, janela, robozinho, relógio | Não (`no_std`, desenha em um buffer de pixels) |
| `programas/tela` | O terminal dentro da janela | Só em `linux.rs` |
| `programas/pyxel` | Os comandos: `claude`, `entrar`, `rede`, `modulos`... | Sim |
| `modulos` | As partes que se encaixam no sistema | Cada uma por si |
| `raiz` | Arquivos de configuração copiados para o sistema | Sim |
| `abrir-no-windows` | Programa para testar no QEMU, no Windows | Não faz parte do sistema |
| `gravar-pendrive` | Programa do Windows que instala o Pyxel em um pendrive | Não faz parte do sistema |

Para levar a tela para outro kernel, reaproveite o `nucleo` e escreva o equivalente do `linux.rs`.

## Módulos

Um módulo é uma pasta em `modulos/` com:

- `modulo.conf`: a linha `descricao=...`
- `instalar` (opcional): script que prepara tudo; sem ele, o módulo já vem pronto
- `abrir` (opcional): script que abre o módulo

No Pyxel: `modulos` lista, `modulo instalar NOME` instala e `modulo abrir NOME` abre.

Hoje existem `linux` (a base), `kernel-pyxel` (Rust, QEMU e o código do Pyxel feito do zero, para desenvolver o kernel próprio daqui de dentro) e `github` (login pelo celular, para enviar o código). Programas do Windows, apps Android e outros kernels em máquina virtual entram do mesmo jeito.

## Login no Claude

O Claude Code não vem na imagem, porque a licença dele não permite redistribuir. O comando `claude` baixa o pacote oficial na primeira vez, confere a soma e pede o login.

Como não há navegador no sistema, o Pyxel mostra um endereço (e um QR code) para abrir no celular ou em outro computador da mesma rede. A página tem o link oficial de login e um campo para colar o código. Ela só existe durante o login.

O login fica em `~/.claude`, no próprio disco ou pendrive, e continua lá depois de desligar. **Quem pegar o pendrive entra no sistema sem senha e usa a sua conta.** Se perder o pendrive, encerre a sessão nas configurações da conta Claude.

## Instalar em um pendrive

No Windows, deixe o `PyxelPendrive.exe` na mesma pasta dos arquivos `PyxelPendrive-VERSAO.001`, `.002`... e abra. Ele:

1. confere os arquivos inteiros antes de tocar em qualquer disco;
2. procura um pendrive, e para se achar nenhum ou mais de um. Só aceita disco removível ligado por USB, e nunca o disco do Windows;
3. mostra modelo, tamanho e conteúdo, e só segue com o seu "Sim";
4. copia a pasta `EFI\boot` do pendrive para `C:\pyxel\copia-do-pendrive`;
5. **apaga o pendrive inteiro**, grava, lê tudo de volta e compara.

Na primeira vez que liga, o Pyxel cresce até ocupar o pendrive todo.

O `testar.ps1` testa o gravador com discos virtuais. Ele roda no GitHub Actions a cada mudança.

## Kernel próprio no menu de boot

Em UEFI, a primeira opção continua abrindo o Pyxel Linux. Escolha `Pyxel (kernel proprio)` para abrir o Pyxel OS feito do zero. **Com o Secure Boot ligado, o kernel próprio não abre por esse menu porque não é assinado.**

A imagem já traz o kernel próprio. Ao ligar com internet, o Pyxel Linux baixa a versão do GitHub e guarda a anterior no menu se o arquivo mudou. O comando `atualizar` também faz isso. Para o próprio Pyxel Linux, `ajuda` e `sobre` avisam quando há uma versão nova. Só `atualizar` instala essa versão.

## Mudar o Pyxel com ele ligado

`aplicar`, dentro do Pyxel, compila o código desta pasta e troca no sistema em uso o que mudou. `desfazer` volta ao que era antes do último `aplicar` ou `atualizar`. Nada do que está aberto fecha:

- o `pyxel-guarda` é o dono do terminal, e abre o `pyxel-tela` só para desenhar;
- na troca, a tela antiga entrega à nova o que estava escrito, e o shell e o Claude nem percebem;
- se a tela nova cair ou não responder logo depois de abrir, entra a anterior (`pyxel-tela.anterior`), e o `aplicar` desfaz o resto;
- se nenhuma das duas funcionar, sobra o console em texto.

Ainda pedem reinício: o começo do boot (`raiz/etc/initramfs-tools`), o menu de boot, o serviço da tela, o próprio guarda (quando a `VERSAO` dele muda) e o kernel do Linux. O `aplicar` diz quando é o caso.

## Instalar ao lado do Windows

São dois passos, e nenhum formata ou redimensiona algo por conta própria:

1. No Windows, o `PyxelEspaco.exe` (pasta `preparar-ssd/`) examina o disco, mostra o que vai mudar e só continua com um Sim. O próprio Windows encolhe o C: e cria duas partições: um boot só do Pyxel (300 MB) e o espaço do sistema. Ele para se houver BitLocker, disco com erro, atualização pendente ou pouco espaço, e desfaz tudo se algo falhar no meio.
2. No Pyxel do pendrive, `instalar` copia o sistema, com o login e os projetos, para essas duas partições. O boot do Windows não é tocado, e ele continua sendo o padrão até o Pyxel ligar uma vez pelo SSD. Depois disso, um menu abre com os dois.

O `testar.ps1` dessa pasta testa o primeiro passo com discos virtuais, e o `testar-dual.py` testa o caminho inteiro em um PC virtual com o Windows de avaliação. Os dois rodam no GitHub Actions.

## Atualizar

`atualizar`, dentro do Pyxel, baixa a versão nova do GitHub e instala por cima, sem apagar o login nem os arquivos. A inicialização anterior continua no menu de boot, caso a nova não ligue. Na versão 0.1.0, que ainda não sabia fazer isso, digite uma vez:

    curl -L https://github.com/brunolealx/pyxel-os/raw/main/linux/atualizar | bash

Para publicar uma versão, mude o número em `programas/pyxel/Cargo.toml`: ao chegar no `main`, o GitHub Actions cria a release. O que muda no sistema instalado fica em `instalar.sh`, usado tanto pela imagem nova quanto pela atualização. Pacotes novos do Ubuntu na lista do `construir.sh` só entram na imagem.

## Discos do computador

Os discos internos entram só para leitura, para um erro aqui dentro não alcançar o Windows. `discos` mostra o estado de cada um, e `discos liberar NOME` libera até desligar. Com o Pyxel instalado no mesmo disco do Windows, a proteção vale para cada partição do Windows. É uma proteção contra acidentes, não contra quem tem `sudo` e quer passar por ela.

O arquivo `/etc/claude-code/CLAUDE.md` explica o Pyxel e essas regras ao Claude Code de dentro.
Ao lado dele, `managed-settings.json` deixa o português do Brasil como a língua das respostas.

## Construir

Em Ubuntu 24.04, como root, com os pacotes listados no começo do script:

    ./construir.sh saida

Saem um arquivo `.qcow2`, o mesmo arquivo em duas partes, para download, e os arquivos do pendrive (`PyxelPendrive-...`). O `.qcow2` abre direto no QEMU e liga em UEFI (com ou sem Secure Boot) e em BIOS antigo.

Os programas para Windows, com o `gcc-mingw-w64-x86-64`, saem deste comando em `abrir-no-windows` e em `gravar-pendrive`:

    cargo build --release --target x86_64-pc-windows-gnu

## Licenças

O sistema usa pacotes do Ubuntu 24.04, cada um com a sua licença (em `/usr/share/doc`). As letras são da [Spleen](https://github.com/fcambus/spleen) (BSD de 2 cláusulas) e da [GNU Unifont](https://unifoundry.com/unifont/) (GPL 2 com exceção para fontes).
