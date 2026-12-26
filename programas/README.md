# Programas do Pyxel OS

Rodam fora do kernel, em modo usuário: só enxergam a própria memória, e pedem o resto ao kernel pela biblioteca `pyxel` (`src/lib.rs`). Se um programa errar, só ele para.

Cada arquivo em `src/bin/` é um programa. O `ola`, o `adivinha` e o `conta` vão dentro do sistema; no kernel, digite `programas` e depois `rodar ola Bruno`. O `testa` erra de propósito, para os testes.

Para compilar:

    rustup target add x86_64-unknown-none
    cargo build --release --target x86_64-unknown-none

Para rodar um programa seu, copie o arquivo de `target/x86_64-unknown-none/release/` para a pasta `programas` do disco do Pyxel (`pendrive\programas`, no Windows) e digite `rodar NOME`. Ctrl+C para um programa que não termina.

Ou dê uma pasta ao programa: `programas/NOME/programa`, com a `programas/NOME/ficha.txt` ao lado. Um programa de Linux precisa da ficha, com a linha `para = linux`. As regras das pastas estão em [docs/CASA.md](../docs/CASA.md).

## Vários ao mesmo tempo

`rodar conta 30 &` roda o programa atrás, e o terminal continua livre. `abertos` mostra os números dos que estão rodando, `frente N` traz um deles para a frente e `parar N` para. Ctrl+Z manda para trás o que está na frente.

São até 15. O kernel troca de um para outro a cada 5 ms, em um núcleo só do processador. Só o da frente recebe letras; o que os de trás escrevem aparece acima da linha que você está digitando, uma linha inteira por vez.

Cada um tem a própria memória, os próprios registradores e as próprias contas x87 e SSE. AVX fica desligado.

## Chamadas

`int 48`, com o número em `rax` e os valores em `rdi`, `rsi`, `rdx` e `rcx`. A resposta volta em `rax`.

| Número | Chamada | Resposta |
|---|---|---|
| 0 | termina, com um código | não volta |
| 1 | escreve um texto UTF-8: endereço e tamanho | quantos bytes, ou -1 |
| 2 | espera uma letra; se estiver atrás, até vir para a frente | a letra |
| 3 | pega uma letra, sem esperar | a letra, ou -1; atrás, sempre -1 |
| 4 | tempo | milissegundos desde que o kernel assumiu |
| 5 | dorme, em milissegundos | 0 |
| 6 | pede memória, em bytes | o endereço, zerada, ou -1 |
| 7 | muda a cor do texto: 0 normal, 1 verde, 2 ciano, 3 amarelo | 0 |
| 8 | lê um arquivo: endereço e tamanho do nome, e onde pôr e quanto cabe | o tamanho dele inteiro, ou -1 |
| 9 | grava um arquivo, novo ou no lugar do que havia: o nome, e o conteúdo | 0, ou -1 |
| 10 | apaga um arquivo: o nome | 0, ou -1 |
| 11 | os nomes dos arquivos, um por linha: onde pôr e quanto cabe | o tamanho da lista inteira |

Os arquivos ficam na pasta `dados/NOME DO PROGRAMA` do disco, e um programa só vê os dele. O nome é simples, sem pastas, com até 100 letras sem acento, números, espaços, `.`, `_` e `-`. Cada arquivo tem até 16 MB, e é lido e gravado inteiro. Só grava onde o próprio Pyxel grava: pendrives e discos virtio, com FAT.

As teclas que não são letras chegam com estes números: setas 128 (cima), 129 (baixo), 130 (esquerda) e 131 (direita), Home 132, End 133, Delete 134, Page Up 135 e Page Down 136.

O kernel aceita ELF de 64 bits estático e realocável (static PIE), que é o padrão desse alvo do Rust. Na entrada, `rdi` e `rsi` são o endereço e o tamanho do texto que veio depois do nome.
