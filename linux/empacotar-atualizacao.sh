#!/bin/bash
# Junta o pacote que o comando atualizar baixa. Uso: empacotar-atualizacao.sh PASTA_DE_SAIDA
# Com --pasta antes da saida, compila rapido e deixa so a pasta, para o comando aplicar.
set -euo pipefail
aqui=$(cd "$(dirname "$0")" && pwd)
perfil=release opcoes=--locked
[ "$1" != --pasta ] || { perfil=rapido opcoes=; shift; }
saida=$(mkdir -p "$1" && cd "$1" && pwd)
(cd "$aqui/programas" && cargo build --profile $perfil $opcoes)
temp=$saida
[ $perfil = rapido ] || { temp=$(mktemp -d); trap 'rm -rf "$temp"' EXIT; }
p=$temp/pyxel-atualizacao
mkdir -p "$p/bin"
cp -r "$aqui"/{instalar.sh,aplicar.sh,grub.sh,raiz,modulos} "$p/"
cp "${CARGO_TARGET_DIR:-$aqui/programas/target}/$perfil"/{pyxel,pyxel-tela,pyxel-guarda} "$p/bin/"
sed -n 's/^version = "\(.*\)"/\1/p' "$aqui/programas/pyxel/Cargo.toml" > "$p/versao"
[ $perfil = rapido ] || tar -czf "$saida/pyxel-atualizacao.tar.gz" --owner=0 --group=0 -C "$temp" pyxel-atualizacao
