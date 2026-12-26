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

## Ainda não existe

- A ficha dizer o que o programa pode usar (internet, um arquivo de `eu`), com a pessoa aceitando.
- Programas de Linux com arquivos. Eles vão ver uma pasta raiz de mentira, dentro de `dados/NOME`, e não a casa.
- Uma lixeira, para apagar ter volta.
