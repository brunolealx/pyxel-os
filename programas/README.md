# Programas do Pyxel OS

Rodam fora do kernel, em modo usuário: só enxergam a própria memória, e pedem o resto ao kernel pela biblioteca `pyxel` (`src/lib.rs`). Se um programa errar, só ele para.

Cada arquivo em `src/bin/` é um programa. O `ola` e o `adivinha` vão dentro do sistema; no kernel, digite `programas` e depois `rodar ola Bruno`. O `testa` erra de propósito, para os testes.

Para compilar:

    rustup target add x86_64-unknown-none
    cargo build --release --target x86_64-unknown-none

Para rodar um programa seu, copie o arquivo de `target/x86_64-unknown-none/release/` para a pasta `programas` do disco do Pyxel (`pendrive\programas`, no Windows) e digite `rodar NOME`. Ctrl+C para um programa que não termina.

## Chamadas

`int 48`, com o número em `rax` e os valores em `rdi` e `rsi`. A resposta volta em `rax`.

| Número | Chamada | Resposta |
|---|---|---|
| 0 | termina, com um código | não volta |
| 1 | escreve um texto UTF-8: endereço e tamanho | quantos bytes, ou -1 |
| 2 | espera uma letra | a letra |
| 3 | pega uma letra, sem esperar | a letra, ou -1 |
| 4 | tempo | milissegundos desde que o kernel assumiu |
| 5 | dorme, em milissegundos | 0 |
| 6 | pede memória, em bytes | o endereço, zerada, ou -1 |
| 7 | muda a cor do texto: 0 normal, 1 verde, 2 ciano, 3 amarelo | 0 |

O kernel aceita ELF de 64 bits estático e realocável (static PIE), que é o padrão desse alvo do Rust. Na entrada, `rdi` e `rsi` são o endereço e o tamanho do texto que veio depois do nome.
