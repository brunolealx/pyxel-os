#!/bin/bash
# Junta o pacote que o comando atualizar baixa. Uso: empacotar-atualizacao.sh PASTA_DE_SAIDA
set -euo pipefail
aqui=$(cd "$(dirname "$0")" && pwd)
saida=$(mkdir -p "$1" && cd "$1" && pwd)
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
(cd "$aqui/programas" && cargo build --release --locked)
p=$temp/pyxel-atualizacao
mkdir -p "$p/bin"
cp -r "$aqui"/{instalar.sh,aplicar.sh,grub.sh,raiz,modulos} "$p/"
cp "$aqui"/programas/target/release/{pyxel,pyxel-tela} "$p/bin/"
sed -n 's/^version = "\(.*\)"/\1/p' "$aqui/programas/pyxel/Cargo.toml" > "$p/versao"
tar -czf "$saida/pyxel-atualizacao.tar.gz" --owner=0 --group=0 -C "$temp" pyxel-atualizacao
