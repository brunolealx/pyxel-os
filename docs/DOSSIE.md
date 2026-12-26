# Dossiê do Pyxel OS

A história, o estado e o rumo do projeto, para o Bruno e para qualquer Claude que comece sem ter visto as conversas. As regras de trabalho estão no [`CLAUDE.md`](../CLAUDE.md), e o que cada comando faz, no [`README.md`](../README.md).

Retrato de 26/12/2026, com o Pyxel OS na v1.41 e o Pyxel Linux na 0.1.9. Se o `git log` mostrar versões mais novas, ele vale mais que este texto.

## Em resumo

- Há **dois sistemas**: o **Pyxel OS**, feito do zero em Rust, e o **Pyxel Linux**, que usa o Ubuntu por baixo.
- O **Pyxel Linux já funciona em um computador de verdade**, pelo pendrive, com o Claude Code dentro. É o que se usa hoje.
- O **Pyxel OS já tem kernel próprio** e roda no QEMU. O kernel ainda não foi testado em um computador de verdade.
- O destino é o Claude Code rodando no kernel próprio, sem Linux. Falta a parte maior: fazer o kernel entender programas de Linux.

## História

Tudo começou em 25/12/2026. As horas são as de Brasília.

| Quando | O que aconteceu |
|---|---|
| 25/12, até 15h20 | Da v0.1, em C, à v1.3: refeito em Rust, com terminal e driver de rede próprio |
| 25/12, 15h30 a 16h | O DHCP funciona (v1.5). O `Pyxel.exe` entra no lugar do `.bat`. O sistema abre na tela gráfica (v1.6) |
| 25/12, 16h23 | Comando `claude`, pela ponte com o Claude Code do Windows (v1.7) |
| 25/12, 17h09 | Nasce o Pyxel Linux, com o Claude Code dentro. O login funciona no QEMU |
| 25/12, 18h | O Pyxel Linux liga em um computador de verdade, pelo pendrive, e logo depois o Claude responde nele |
| 25/12, 18h40 a 19h40 | Primeiros passos do kernel próprio: sai da UEFI, com memória, timer, teclado e tela |
| 25/12, 20h24 | Pyxel Linux 0.1.3: muda com ele ligado, sem reiniciar |
| 25/12, 20h30 | A instalação no SSD é pausada |
| 25/12, 21h | O kernel assume na abertura (v1.8) e roda programas (v1.9) |
| 26/12, 0h a 1h35 | Vários programas ao mesmo tempo, USB, SSD NVMe e a primeira revisão geral (v1.10 a v1.15) |
| 26/12, 2h a 9h | Terminal em português e inglês, gravação de arquivos, NTFS e exFAT, mouse, todos os tipos de USB, e rede com cabo das placas comuns (v1.16 a v1.28) |
| 26/12, 9h | O Bruno abre a v1.28 pelo `Pyxel.exe`: o kernel assume sozinho e `placas` funciona, no QEMU |
| 26/12, 9h06 a 9h50 | v1.29: internet segura (HTTPS), o comando `baixar` e arquivos para os programas |
| 26/12, 10h | v1.30: comando comprido não perde letras, e testes de gravação ao acaso, com disco cheio e queda de luz |
| 26/12, 14h | v1.36: programas de Linux com arquivos em `dados/NOME`, fios (threads) e sinais |
| 26/12, 15h | v1.37: programas de Linux que abrem outros programas, e rede com várias conexões |
| 26/12, 15h | v1.38: programas de Linux na internet |
| 26/12, 18h | v1.39: o Claude Code abre no kernel próprio, até a tela de login |
| 26/12, 20h | v1.40: o Pyxel instala o Claude Code sozinho, e mostra o login em QR code |
| 26/12, 21h | v1.41: em um pendrive dividido, o Pyxel guarda na partição de dados, e não na de ligar |
| 26/12, 12h30 | v1.35: o atendimento passo a passo, por opções numeradas, como o Bruno pediu |
| 26/12, 12h | v1.34: a casa do Pyxel, com quatro pastas e o arquivo primeiro (`docs/CASA.md`) |
| 26/12, 11h30 | v1.33: o primeiro programa de Linux roda no kernel próprio |
| 26/12, 11h | v1.32: o Pyxel não apaga nem escreve no pendrive errado, e não diz "Guardado" sem estar |
| 26/12, 10h30 | O kernel passa a ser testado no GitHub a cada PR. A v1.31 conserta os defeitos de rede que isso mostrou |
| 26/12, 10h | Pyxel Linux 0.1.9: o kernel próprio entra no menu do pendrive e se atualiza sozinho |

A lista de versões está no `README.md`, e o que cada uma mudou e testou, nos [PRs](https://github.com/brunolealx/pyxel-os/pulls?q=is%3Apr+is%3Amerged).

## As partes

### Kernel próprio (`src/kernel/`)

**Estado:** funciona no QEMU. Na v1.41, os 193 casos do `testes/kernel.py` e as 8.067 conferências do `testes/cripto.py` passaram.

**Já faz:** memória, timer, teclado, mouse, janela, até 15 programas isolados, quatro tipos de USB, rede com cabo, download por HTTPS, leitura dos discos mais comuns, gravação em pendrive e disco virtio com FAT, e arquivos para os programas. A lista completa está no `README.md`.

**Limites conhecidos:**

- `instalar claude` (`src/kernel/instala.rs`) busca a versão mais nova no registro do npm e confere o SHA-512 que ele informa. Do Alpine vêm o `musl`, o `busybox`, o `bash` e as bibliotecas dele; desses, só o HTTPS garante a origem, porque a assinatura do Alpine não é conferida. A instalação inteira foi testada à mão no QEMU, e não roda no GitHub, que só testa as peças.
- Conversar com o Claude Code depois do login ainda não foi testado: o login é do Bruno.
- Usa um núcleo só do processador, e só os programas de Linux abrem outros.
- Não tem Wi-Fi.
- O HTTPS é só TLS 1.3, sem AES-256 e sem conteúdo comprimido, com até 512 MB por arquivo. Não verifica se um certificado foi cancelado, e a validade tem 14 horas de folga, porque o relógio pode estar em qualquer fuso.
- A criptografia foi escrita aqui e ninguém de fora a revisou. Pense nisso antes de passar um login por ela.
- Falta uma conexão direta com um site só com as autoridades embutidas. No ambiente de testes, um intermediário troca os certificados. As correntes reais da Amazon e do Let's Encrypt foram conferidas fora da rede.
- Não abre partições ext4 ou APFS, nem BitLocker. Não lê SSD atrás de Intel RST/VMD. SATA com setor de 4096 bytes foi escrito na v1.30 sem teste, porque o QEMU não imita.
- O QEMU não imita as Realtek de 1 Gb/s, as Intel de dentro dos computadores, hubs USB 2 e 3, nem controladores xHCI com contextos de 64 bytes. Essas partes seguem só a especificação.
- Falta testar o x2APIC.
- Trocar o cartão de um leitor USB que continua ligado pode passar despercebido, se os dois cartões forem iguais na estrutura.
- NE2000: a v1.33 deixou o driver dela bem mais rápido, mas com o cabo de 10 Mb/s cheio até o limite, em uma máquina virtual lenta, a ponte ainda não abria (2 falhas em 12 rodadas). O teste `rede movimentada em NE2000` passou a usar um terço desse volume.

**Queda de luz no meio de um `move`:** o nome novo entra no disco antes de o velho sair, porque a ordem inversa poderia sumir com o arquivo. Nesse instante os dois nomes levam ao mesmo conteúdo. Nada se perde, mas apagar um deles estraga o outro: o certo é copiar um para fora e apagar os dois.

**Testes no GitHub (`testar-kernel`):** usam KVM, e mostram defeitos que o QEMU sem ele esconde. No KVM, as escritas nos registradores da Intel 82540 ficam paradas até alguém ler algo da placa. O relógio da máquina virtual já nasce de 1 a 2 segundos atrás do computador de fora, então o teste compara a tela com ele, e não com a hora de fora: os "relógio errado" de 3,0 a 3,3 s até a v1.35 eram isso, e não a tela parada. Um caso que falha roda de novo sozinho e precisa passar duas vezes seguidas. O sistema testado fica guardado como `sistema`: use esse arquivo para o `BOOTX64.EFI.b64`.

**Falta ver em um computador de verdade:** abrir o Pyxel OS, digitar `kernel` e depois `placas`. A tela mostra a placa de rede e o que foi reconhecido. A tecla `u` na abertura deixa o sistema na UEFI.

### Comando `claude` e a ponte (`src/claude.rs`, `ponte/`)

**Estado:** pronto e testado com respostas simuladas. Falta confirmar uma conversa com o Claude de verdade.

O sistema feito do zero não roda o Claude Code. Ele manda a pergunta por TCP ao `Ponte.exe`, no Windows, que chama o Claude Code dali. Só conversa: o Claude roda sem ferramentas. A ponte neutraliza `@arquivo` e `/comando` na pergunta, porque o Claude Code leria o arquivo mesmo sem ferramentas. Mantenha isso.

Com boot direto a ponte não existe, porque o Windows está desligado.

### Iniciador (`iniciador/`)

**Estado:** funciona no Windows do Bruno.

Baixa o sistema do `main` e abre no QEMU. Ele não atualiza a si mesmo: um `Pyxel.exe` novo precisa ser copiado à mão. Os discos virtio (v1.11) e o `arquivos.img`, onde os arquivos ficam guardados (v1.17), precisam do novo. A hora vem certa porque ele passa `-rtc base=localtime` ao QEMU. Não corrija fuso no sistema.

### Pyxel Linux (`linux/`)

**Estado:** em uso no computador do Bruno, pelo pendrive, com cabo de rede. O login no Claude é feito pelo celular.

- `aplicar` muda o sistema ligado, `desfazer` volta, `atualizar` baixa a versão nova, e `discos` mostra a proteção dos discos internos, que ficam só para leitura.
- O Claude Code é baixado na primeira vez, porque a licença não deixa pôr na imagem.
- Desde a 0.1.9, cada vez que liga com internet ele baixa o `BOOTX64.EFI.b64` do `main` para `EFI/pyxel/`, na partição de boot, e guarda o anterior. **O que entra no `main` chega sozinho ao pendrive.** Com Secure Boot ligado, essas opções do menu não devem abrir, porque o kernel não é assinado.
- O workflow `linux-menu` monta a imagem e a liga no QEMU: uma nova, e uma 0.1.8 atualizada, com o `desfazer`.
- O `/etc/claude-code/CLAUDE.md` da imagem (`linux/raiz/etc/claude-code/CLAUDE.md`) explica o sistema ao Claude de dentro.
- **Falta testar:** Wi-Fi em um computador de verdade, e trocar a tela com uma conversa do Claude aberta.

Armadilhas que já custaram tempo:

- `ExecReload` no `pyxel-tela.service` reabre o tty1 e derruba a tela. A troca é por SIGHUP direto (`troca-tela`).
- `sgdisk -q` falha calado.
- Com UEFI e boot silencioso, o vídeo só ativa com `FBIOPUT_VSCREENINFO`.
- O `console-setup` recarrega o teclado americano. O do Bruno é ABNT2.
- O `.qcow2` passa de 4 GB com o uso: não cabe em FAT32.
- Tirar o pendrive antes de o computador apagar pode estragar o sistema. Use `desligar`.

### Pendrive (`linux/gravar-pendrive/`)

**Estado:** pronto e usado de verdade.

O `PyxelPendrive.exe` apaga o pendrive e instala o Pyxel Linux. O pendrive do Bruno tem o Pyxel Linux. Da 0.1.9 em diante, o menu dele abre também o kernel próprio. O Windows não lê o formato e oferece formatar: é normal, e a resposta é cancelar.

A única parte dele que o kernel próprio grava tem 64 MB, e o Claude Code precisa de uns 330 MB. O `linux/abrir-espaco.sh` encolhe o Linux e abre 4 GB em FAT32 no fim, sem apagar nada. Ele deve rodar em uma cópia do pendrive, que só volta para o pendrive depois de testada. O workflow `espaco-no-pendrive` treina isso, liga os dois sistemas e instala o Claude Code lá.

Existe um rascunho não testado, para abrir esse pendrive no QEMU do Windows, no branch `claude/project-thread-wfn1hm`.

### Instalar no SSD, ao lado do Windows (`linux/preparar-ssd/`, comando `instalar`)

**Estado: pausado pelo Bruno.** Nada foi dividido. Não retome sem ele pedir.

- O plano tem dois passos: separar 50 GB pelo Windows, e depois `instalar`, no Pyxel do pendrive.
- A divisão passou nos testes com discos virtuais, e a cópia, no QEMU. O teste do caminho inteiro (`testar-dual.py`) nunca terminou, porque a instalação automática do Windows no teste trava.
- A tentativa à mão parou no Windows: o Diminuir Volume ofereceu 0 MB, por causa de um pedaço do `$MFT` no fim do C:, e o `defrag C: /X` caiu.
- Regras: nunca tocar na partição de boot do Windows, o Windows é o padrão até o Pyxel ligar pelo SSD, e BitLocker ligado é motivo para parar.

## Decisões do Bruno

| Data | Decisão |
|---|---|
| 25/12 | O objetivo é ligar o computador no Pyxel e usar o Claude ali, sem Windows |
| 25/12 | Sem chave de API, que é cobrada à parte. O Claude entra pela conta do Claude Code |
| 26/12 | Tudo o que der para fazer no kernel tem que estar também no passo a passo (`terminal/atendimento.rs`), como um atendimento de WhatsApp: uma pergunta por tela, opções numeradas |
| 25/12 | Nada de `.bat`. O `Pyxel.exe` fica, porque facilita abrir, mas "não misture as coisas" |
| 25/12 | O Pyxel precisa ter kernel próprio, construído com o Claude Code, tirando as partes dos outros kernels que não servirem mais |
| 25/12 | Quer o Pyxel em módulos: Linux, Windows e outros kernels no futuro. O iOS, que ele também pediu, não dá: a Apple só o libera nos aparelhos dela |
| 25/12 | O que ele pedir ao Claude de dentro do Pyxel deve mudar o sistema em uso, sem reiniciar |
| 25/12 | O robozinho fica como está, por enquanto |
| 25/12 | PR testado pode ir para o `main` sem perguntar |
| 25/12 | Instalação no SSD pausada |
| 26/12 | O planeta do fundo saiu, porque ele não gostou. Não ponha de volta, nem mostre porcentagem no fundo |
| 26/12 | Os comandos ficam em português |
| 26/12 | O kernel próprio entra já no menu do pendrive, para testar em um computador de verdade, e se atualiza ao ligar. Antes, ele esperaria o Claude rodar nele |

## Próximos passos

O caminho até o Claude Code rodar no kernel próprio:

1. **Rede:** DHCP, DNS e TCP já funcionam no QEMU. A nova pilha IPv4 em `src/kernel/tomadas.rs` compartilha a placa com `claude` e `baixar`. Aceita 32 tomadas por programa e 128 ao todo, com TCP e UDP. Só abre servidores TCP locais.
   - `test tomadas` confere a volta local, os limites e pacotes inválidos. O caso `tomadas na rede movimentada` de `testes/kernel.py` acrescenta quatro conexões simultâneas com o computador de fora. Falta rodar essa prova no QEMU e ligar as tomadas às chamadas do Linux.
2. **Internet segura e arquivos dos programas:** feitos na v1.29 e testados no QEMU, com TLS 1.3, o comando `baixar`, e programas que guardam arquivos em `dados/NOME`.
3. **Imitar o Linux** até rodar o Claude Code. A v1.33 abriu programas estáticos e realocáveis (static-pie), com tela, teclado, memória e relógio. Eles ficam em `programas/NOME`, com uma ficha que diz `para = linux`. A segunda etapa acrescenta arquivos e pastas em `src/kernel/linux/arquivos.rs`. Cada programa vê `dados/NOME` como sua raiz, com os limites descritos em [CASA.md](CASA.md). Só o terminal usa o disco, inclusive para gravar o que ficou aberto quando o programa parou. O mapeamento de arquivo copia os dados e só aceita `MAP_SHARED` para leitura. Os testes com musl estão em `testes/linux/arquivos.rs` e `testes/kernel.py`. Os fios (threads) ficam em `src/kernel/linux/fios.rs`: cada um é uma tarefa do mesmo grupo, com `clone` e `futex`. Os sinais chegam ao programa (`src/kernel/linux/sinais.rs`): ele pode tratar o Ctrl+C, e um segundo Ctrl+C em até 3 segundos o fecha de qualquer jeito. Os processos ficam em `processos.rs` (`fork`, `vfork`, `wait4`) e `abre.rs` (`execve`, com `#!`); os canos, `poll`, `select`, `epoll`, `eventfd` e `timerfd`, em `espera.rs`; e o terminal, por linha ou letra por letra, em `teclas.rs`. O `fork` copia a memória inteira. Um programa e os que ele abriu são uma família: aparecem como um só em `abertos`, usam a mesma pasta de dados e acabam junto com o primeiro. No modo letra por letra o Ctrl+C é do programa, e quatro em dois segundos o fecham de qualquer jeito. A rede com várias conexões está em `src/kernel/tomadas.rs`, e `src/kernel/linux/rede.rs` a entrega aos programas (`socket`, `connect`, `sendmsg`...). Só há IPv4, e ninguém de fora consegue abrir conexão com o Pyxel: um programa só atende os da própria máquina. `/etc/resolv.conf`, `/proc/meminfo` e outros poucos são inventados em `textos.rs`; abrir o primeiro liga a rede. A memória só existe quando é tocada: `paginas.rs` guarda regiões, e a falta de página dá o quadro, com zeros ou com o pedaço do arquivo. O carregador (`src/kernel/linux/elf.rs`) aceita endereço fixo e um programa que carrega o outro (`ld-musl`), procurado na pasta do próprio programa. Um programa de endereço fixo mora onde o kernel vê a memória de verdade: enquanto ele roda, o processador usa uma segunda tabela, e o kernel entra e sai por um endereço alto (`paginas::ALTO`, trocado em `falhas.rs`). A tela entende as ordens comuns de terminal (`src/kernel/janela/ansi.rs`) e desenha acentos, molduras e sinais (`letras.rs`). **O Claude Code 2.1.358 (musl) foi testado à mão no QEMU:** `--version`, `-p` sem login e a tela até o link do login; conversar com ele ainda não foi testado. Ele não vem na imagem. Faltam `clone3`, `inotify`, sockets de arquivo, um shell para ele rodar comandos, e acentos no teclado. O FAT não guarda permissões nem links.
4. **O kernel próprio no menu do pendrive:** feito no Pyxel Linux 0.1.9 e testado no QEMU. Falta ver em um computador de verdade. Ele ainda não se atualiza sem passar pelo Pyxel Linux.

Em qualquer ordem:

- Testar o kernel em um computador de verdade (`kernel` e `placas`).
- Confirmar o comando `claude` com o `Ponte.exe` e o Claude de verdade.
- Medir o tempo de boot do Pyxel Linux no computador do Bruno. Na 0.1.0 eram uns 2 minutos.

Ideias conversadas, sem data: driver USB genérico para controle de videogame, drivers do Linux reescritos em Rust com a ajuda do Claude, um Linux pequeno em máquina virtual só para cuidar dos aparelhos, Wine para programas do Windows, Android pelo Waydroid, e uma área do Pyxel para ver versões e enviar ao GitHub.
