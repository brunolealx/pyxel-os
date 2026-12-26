# Pyxel OS

Sistema operacional do Bruno, feito do zero em Rust (no_std, direto na UEFI).

- v0.1 - primeiro boot em C puro
- v0.2 - refeito em Rust
- v0.3 - shell com comandos: ajuda, sobre, limpar, eco, sair
- v1.6 - abre direto na tela gráfica, com o terminal na janela e relógio na barra
- v1.7 - comando `claude`: conversa com o Claude pela rede, com TCP próprio
- v1.8 - o kernel próprio assume na abertura, com rede, disco e desligamento sem a UEFI
- v1.9 - o kernel roda programas, isolados dele: `programas` e `rodar`
- v1.10 - vários programas ao mesmo tempo: `rodar X &`, `abertos`, `frente` e `parar`
- v1.11 - abre em menos da metade do tempo, com disco virtio (precisa do `Pyxel.exe` novo)
- v1.12 - USB: teclado, pendrive e hubs, que podem entrar e sair com o Pyxel ligado
- v1.13 - sem o planeta no fundo
- v1.14 - lê o SSD NVMe
- v1.15 - revisão do kernel: funciona em computadores sem o timer antigo, e abre programas grandes
- v1.16 - terminal que entende português e inglês, mais hardware, novo e antigo (rede, discos, CD, USB 1), e drivers de Linux, Windows e Mac reconhecidos
- v1.17 - cria, muda, copia e apaga arquivos, e lê os discos do Windows (NTFS). Para guardar arquivos no QEMU, precisa do `Pyxel.exe` novo
- v1.18 - mouse, PS/2 e USB
- v1.19 - lê pendrives e cartões grandes (exFAT)
- v1.20 - copia, muda de lugar e apaga pastas inteiras
- v1.21 - USB 2 (EHCI), o dos computadores de 2002 a 2012, com pendrives
- v1.22 - o outro USB 1 (OHCI), o dos computadores AMD antigos, com pendrives
- v1.23 - o USB 1 dos Intel e VIA (UHCI) completo, com pendrives, hubs e aparelhos que entram e saem
- v1.24 - se nenhuma tecla chegar em 20 segundos, mostra sozinho o computador e as peças, para uma foto
- v1.25 - rede com cabo nas placas que os computadores de verdade têm: Intel de 2006 para cá, Realtek de 1 Gb/s e Intel PRO/100
- v1.26 - a rede aguenta redes movimentadas e pacotes estragados: prazos pelo relógio, soma de verificação no DHCP, e a Realtek 8139 não fica mais muda quando a fila enche
- v1.27 - desliga e reinicia também pela UEFI, para os computadores novos sem as portas antigas do ACPI, e aceita mapas de memória com trechos sobrepostos; digitar durante uma busca não perde mais letras
- v1.28 - lê SSDs NVMe e HDs USB com setores de até 4096 bytes, e com mais de uma placa de rede fica com a que tem cabo
- v1.29 - `baixar`: pega arquivos da internet por HTTPS, com DNS, TLS 1.3 e certificados próprios, e grava no disco; e os programas podem guardar arquivos
- v1.30 - um comando comprido, digitado ou mandado de uma vez, não perde mais letras; discos SATA com setores de 4096 bytes (ainda sem teste)
- v1.31 - a placa Intel não para mais de receber em máquinas virtuais com rede cheia, a NE2000 baixa arquivos grandes sem perder pacotes, e o relógio e os programas não esperam uma rede cheia
- v1.32 - apagar, escrever e mover conferem se o pendrive ainda é o mesmo, um número entre aspas é sempre um nome, e o Pyxel avisa se o pendrive não guardou de verdade
- v1.33 - roda os primeiros programas feitos para Linux, sem mudar nada neles: os que usam só tela, teclado, memória e relógio
- v1.34 - a casa do Pyxel: quatro pastas, cada uma com um dono, e o arquivo primeiro: `open notas.txt` acha onde ele está
- v1.35 - o Pyxel atende passo a passo: tudo por opções numeradas, uma pergunta por tela. `0` volta, `menu` vai para o começo, e os comandos digitados continuam valendo
- v1.36 - programas de Linux ganham arquivos, threads e sinais: cada um guarda as coisas dele em `dados/NOME`, faz várias tarefas ao mesmo tempo, e pode tratar o Ctrl+C
- v1.37 - um programa de Linux abre outros programas e conversa com eles, e pode ler o teclado letra por letra; a rede do kernel cuida de várias conexões ao mesmo tempo
- v1.38 - programas de Linux entram na internet: acham sites pelo nome e abrem várias conexões ao mesmo tempo
- v1.39 - programas grandes de Linux, com bibliotecas e tela completa (cores, cursor, acentos e molduras). O Claude Code já abre no kernel próprio, até a tela de login
- v1.40 - `instalar claude`: o Pyxel baixa e instala o Claude Code sozinho, com um shell e os comandos comuns de Linux. O endereço do login aparece também como QR code, para abrir no celular
- v1.41 - em um pendrive dividido em partes, guarda as coisas na de dados, e não na pequena que liga o computador

A história, o estado de cada parte, as decisões e os próximos passos estão no [dossiê](docs/DOSSIE.md). O [`CLAUDE.md`](CLAUDE.md) é a memória que o Claude Code lê ao abrir o projeto.

Nasceu em 25/12/2026. Arquitetura: interface, serviços, kernel e drivers em Rust; Assembly só no baixo nível.

`BOOTX64.EFI.b64` é o sistema pronto (base64). O iniciador baixa e decodifica a cada abertura.

O kernel próprio fica em `src/kernel/` e é 100% Rust: nada de C, nem bibliotecas de fora. O pouco de Assembly que o processador exige fica dentro do próprio Rust, e os testes conferem essa regra. Na abertura ele sai da UEFI e fica com o computador: memória, interrupções, timer, teclado, tela, rede, disco e energia. A janela é desenhada pelo mesmo `linux/programas/nucleo` da versão Linux.

- Em uma máquina virtual (QEMU, VirtualBox, VMware), ele assume sozinho quando sabe usar a tela e a placa de rede. Em um computador de verdade o Pyxel fica na UEFI, e o comando `kernel` passa para ele. Para ficar na UEFI na máquina virtual, segure `u` na abertura.
- Aparelhos que ele conhece:
  - teclados e mouses, PS/2 e USB. A rodinha rola o texto, um clique em um item de uma lista abre ele, e um clique em um comando da ajuda escreve o nome dele
  - USB 3 (xHCI), USB 2 (EHCI) e USB 1 (UHCI e OHCI), ou seja, os quatro tipos de controlador USB dos PCs, de 1996 para cá. Com pendrives, teclados, mouses e hubs, que podem entrar e sair com o Pyxel ligado
  - rede com cabo: virtio, Intel (PRO/100, PRO/1000 e as de 1 Gb/s de 2006 para cá, até a I219, a I210 e a I350), Realtek (8139 e as de 1 Gb/s, 8168 e 8169), NE2000 e AMD PCnet. As Realtek de 1 Gb/s e as Intel de dentro dos computadores (82566 a I219) ainda não foram testadas em uma placa de verdade, e o QEMU não imita nenhuma delas. Ainda não o Wi-Fi
  - discos virtio, SATA (AHCI), NVMe e IDE, pendrives e leitores de CD, com FAT12, FAT16, FAT32, NTFS (o do Windows), exFAT (o dos pendrives grandes) e ISO 9660. ext4, APFS e outros ele só reconhece pelo nome.
  - ele só grava em pendrives e em discos virtio, com FAT, e nunca na pasta `EFI`, que liga o computador. Os discos de dentro (SATA, NVMe e IDE) são só para leitura: os drivers deles não têm ordem de escrever. Do NTFS ficam de fora os arquivos comprimidos ou com senha do Windows, e as partições com BitLocker.
- Baixa arquivos da internet por HTTPS, com tudo escrito aqui: DNS, TCP, TLS 1.3 (X25519, com ChaCha20-Poly1305 ou AES-128-GCM), a conferência dos certificados (RSA e ECDSA, P-256 e P-384) e HTTP/1.1.
  - Confia em 58 autoridades, as maiores da lista da Mozilla (`testes/raizes.py` refaz a lista). Para aceitar outra, como a de uma empresa, ponha o certificado dela na pasta `pyxel/certificados` do disco.
  - Recusa sites sem HTTPS, os que só têm o TLS 1.2 ou mais antigo, e qualquer certificado que não confira. O relógio do computador precisa estar certo.
  - Ainda não sabe se um certificado foi cancelado antes de vencer, não abre conteúdo comprimido, e guarda até 128 MB por arquivo.
  - Esta criptografia passou nos testes contra o OpenSSL, mas ninguém de fora a revisou.
- Reconhece drivers de outros sistemas postos na pasta `pyxel/drivers` do disco: `.ko` do Linux, `.sys` e `.inf` do Windows, `.kext` do Mac. O comando `drivers` diz de quem é, que placas atende e se alguma está neste computador. Ele não roda esses drivers: cada um só funciona dentro do kernel para o qual foi feito.
- Roda até 15 programas ao mesmo tempo, dos que vêm com o sistema ou da pasta `programas` do disco. Um programa só mexe na própria memória: se errar, só ele para. Pode guardar arquivos, mas só na pasta `dados/NOME DELE` do disco. Como fazer um está em [`programas/`](programas/).

### O terminal

Escreva o que você quer, em português ou inglês. `help` mostra tudo, e `help open` explica um comando.

| Comando | O que faz |
|---|---|
| `open X`, `abrir X` | abre uma pasta, um arquivo ou um programa |
| `home`, `casa` | mostra as quatro pastas do Pyxel, e cria as que faltam: veja [docs/CASA.md](docs/CASA.md) |
| `back`, `voltar` | volta para a pasta de antes |
| `start "X"`, `iniciar X` | começa o programa X; com `&` no fim, ele roda atrás |
| `create X`, `criar X` | cria um arquivo; `create folder X` cria uma pasta |
| `write X texto`, `escrever X texto` | escreve no fim de um texto |
| `copy X to Y`, `copiar X para Y` | copia um arquivo, ou uma pasta com tudo dentro |
| `rename X to Y`, `renomear X para Y` | muda o nome ou a pasta |
| `delete X`, `apagar X` | apaga, depois de perguntar |
| `download X`, `baixar X` | baixa o endereço `https://` X para esta pasta; `download X to Y` dá outro nome |
| `install claude`, `instalar claude` | baixa e instala o Claude Code. Precisa de 2 GB de memória e uns 330 MB no pendrive |
| `close X`, `fechar X` | fecha o programa X; `close all` fecha todos |

- Toda lista tem números: digite `2` para abrir o segundo item.
- Frases simples valem: `quero abrir o programa ola`.
- Errou uma letra? Ele deixa a frase certa pronta, e Enter confirma.
- `open pendrive` abre o pendrive; o segundo é `pendrive2`, e o SSD é `ssd`. `disks` mostra todos os discos.
- Tab completa, as setas repetem e corrigem, e Page Up mostra o que já passou.

### Compilar e testar

Para compilar: `cargo build --release --target x86_64-unknown-uefi`. `python3 testes/kernel.py` testa tudo no QEMU, com uma ponte de mentira no lugar do Claude. O GitHub Actions faz o mesmo a cada PR que mexe no kernel. `python3 testes/cripto.py` confere a criptografia e o HTTPS contra o OpenSSL, sem o QEMU.

O iniciador para Windows é um programa separado, em [`iniciador/`](iniciador/); não faz parte do sistema.

O comando `claude` precisa da ponte, outro programa separado para Windows, em [`ponte/`](ponte/). Sem ela, por exemplo com boot direto pelo pendrive, o resto do sistema funciona normalmente.

Uma versão separada, com base no kernel Linux e com o Claude Code rodando dentro, fica em [`linux/`](linux/). Ela é uma etapa até o kernel próprio dar conta de tudo.

A fonte da tela é a [Spleen](https://github.com/fcambus/spleen), de Frederic Cambus (licença BSD de 2 cláusulas, em `src/fonte.rs`).
