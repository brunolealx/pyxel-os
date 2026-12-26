# A casa do Pyxel

O jeito do Pyxel de organizar arquivos. Não é o do Linux (`/etc`, `/usr`, `/var`) nem o do Windows (`Windows`, `Program Files`, registro).

**A ideia:** cada pasta tem um dono, e o dono decide quem mexe. São quatro, e só.

| Pasta | O que guarda | Quem mexe |
|---|---|---|
| `eu` | o que é da pessoa | só a pessoa |
| `programas` | os programas, cada um inteiro em uma pasta | só a pessoa |
| `dados` | o que cada programa guarda, em `dados/NOME` | o próprio programa, só na dele, e a pessoa |
| `pyxel` | o que é do sistema: `certificados` e `drivers` | só a pessoa |

`EFI` não é da casa: é a pasta que o computador exige para ligar, e o Pyxel não mexe nela.

O comando `casa` mostra as quatro e cria as que faltam, depois de perguntar. O que já existe no disco fica como está.

## O arquivo primeiro

A pessoa diz o arquivo. A pasta só entra se fizer falta:

- `open notas.txt`, `open notas` ou só `notas.txt` acham o arquivo em `eu`, em qualquer pasta de dentro.
- Se houver mais de um, aparece uma lista com números. Ou então: `open notas.txt em trabalho`.
- Um arquivo da pasta em que a pessoa está vem antes.
- Para apagar, copiar ou mudar o nome, o Pyxel não adivinha: é preciso estar na pasta, dizer `em PASTA`, ou usar o número de uma lista.

## Um programa, uma pasta

    programas/NOME/programa      o ELF
    programas/NOME/ficha.txt     o que o Pyxel precisa saber dele

Na ficha, uma linha por coisa, `nome = valor`. Hoje só `para` vale: `para = linux` ou `para = pyxel`. Para tirar um programa, apague a pasta dele: nada fica espalhado. Um arquivo solto em `programas/NOME` continua valendo, como programa do Pyxel.

## Regras que o kernel faz valer

1. Um programa só vê `dados/NOME DELE`, e nunca as outras pastas.
2. Só tem dados quem mora em `programas`, no disco do Pyxel. Um arquivo de outro lugar com o nome de um programa não lê o que ele guardou.
3. O que vem da internet não entra direto em `programas`, `dados` nem `pyxel`: a pessoa baixa em outro lugar e leva.
4. As quatro pastas não se apagam nem mudam de nome, em um disco que tenha a pasta `pyxel`.

O FAT não tem donos nem permissões: quem guarda essas regras é o kernel. Em outro computador, o Windows mexe no pendrive como quiser.

## O que um programa de Linux vê

Um programa de Linux começa em `/`. Para um programa chamado `notas`, essa raiz é `dados/notas`. Se ele criar `/.config/cor`, a pessoa pode abrir o arquivo no terminal com `open dados/notas/.config/cor`.

O `..` para na raiz. Mesmo `../../eu` só procura uma pasta chamada `eu` dentro de `dados/notas`. O programa não escolhe outro disco. O kernel confere os nomes ao receber o caminho e o terminal confere de novo antes de usar o FAT. Se o programa vier de fora de `programas`, a raiz fica vazia e só para leitura.

O programa pode abrir até 64 descritores, contando teclado e saídas. Cada arquivo aberto cabe inteiro na memória, até 16 MB por arquivo e 32 MB no total por programa. Duas cópias do mesmo programa veem o mesmo conteúdo. Se uma apagar o arquivo, quem já o abriu ainda pode usá-lo até fechar.

O terminal grava quando a última abertura é fechada ou quando o programa pede para sincronizar. Se o programa sair, falhar ou for parado com Ctrl+C, o terminal grava o que ficou pendente antes do próximo comando. Se o disco recusar, aparece um aviso.

Os programas de Linux instalados aparecem em `/bin`, só para abrir: `/bin/notas` abre `programas/notas`. O programa aberto assim usa a pasta de dados de quem o abriu.

Os nomes `/dev/null`, `/dev/zero`, `/dev/tty`, `/dev/random` e `/dev/urandom` funcionam sem criar arquivos no disco. Os nomes no FAT seguem as regras do disco, inclusive para maiúsculas e minúsculas. Ainda não há links nem permissões de Linux.

## Ainda não existe

- A ficha dizer o que o programa pode usar (internet, um arquivo de `eu`), com a pessoa aceitando.
- Uma lixeira, para apagar ter volta.
