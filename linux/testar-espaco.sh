#!/bin/bash
# Treina o abrir-espaco.sh em um pendrive de mentira, do tamanho de um de verdade e com arquivos dentro.
# Uso, como root: testar-espaco.sh IMAGEM.qcow2 PENDRIVE.img
set -euo pipefail
aqui=$(dirname "$(readlink -f "$0")") img=$2 m=$(mktemp -d)
certo() { echo "ok     $*"; }
com() { d=$(losetup -Pf --show "$img"); udevadm settle; "$@"; sync; losetup -d "$d"; }
monta() { mount "${d}p3" "$m"; "$@"; umount "$m"; }

qemu-img convert -O raw "$1" "$img"
truncate -s 31042043904 "$img" # um pendrive vendido como de 32 GB
cresce() { sgdisk -e "$d" >/dev/null; growpart "$d" 3; udevadm settle; e2fsck -fp "${d}p3" || [ $? = 1 ]; resize2fs "${d}p3"; }
com cresce

# Muitos arquivos pequenos, alguns grandes, e um buraco no meio, para haver o que mudar de lugar
enche() {
  mkdir -p "$m/home/pyxel/treino/muitos"
  for n in $(seq 5); do head -c 700M /dev/urandom > "$m/home/pyxel/treino/grande$n"; done
  head -c 60M /dev/urandom | split -b 9000 -a 5 - "$m/home/pyxel/treino/muitos/a"
  rm "$m/home/pyxel/treino/grande2"
  # Os ultimos arquivos ficam onde vai ser o espaco novo: o que sobra livre depois do tapa e so o fim
  fallocate -l $(($(df --output=avail -BM "$m" | tail -1 | tr -d ' M') - 3000))M "$m/tapa"
  for n in $(seq 900); do head -c 1M /dev/urandom > "$m/home/pyxel/treino/longe$n"; done
  sync; no_fim; rm "$m/tapa"
  mkdir -p "$m/var/lib/pyxel"; touch "$m/var/lib/pyxel/cresceu"
}
# Quantos dos arquivos tem pedacos nos ultimos 4 GB do Linux
no_fim() {
  local limite=$(( ($(blockdev --getsize64 "${d}p3") >> 12) - (4096 << 8) ))
  filefrag -v "$m"/home/pyxel/treino/longe* | awk -v l=$limite '/^ *[0-9]+:/ { split($0, c, ":"); split(c[3], f, "\\.\\."); if (f[2] + 0 >= l) n++ } END { print n + 0 }' > /tmp/no-fim
}
com monta enche
[ "$(cat /tmp/no-fim)" -gt 100 ]; certo "$(cat /tmp/no-fim) pedacos de arquivos estao onde vai ser o espaco novo"
# Conteudo, donos, permissoes e datas de tudo o que o Linux tem
retrato() { (cd "$m"; find . -xdev -type f -print0 | sort -z | xargs -0 sha256sum; find . -xdev -printf '%p %y %m %U %G %s %T@ %l\n' | grep -v '^./lost+found ' | sort) > "$1"; }
com monta retrato /tmp/antes
particoes() { sfdisk -d "$d" | sed "s#$d##" > "$1"; head -c 446 "$d" > "$1.mbr"; dd if="${d}p1" bs=1M status=none | cat - "${d}p2" | sha256sum > "$1.ligar"; tune2fs -l "${d}p3" | grep UUID > "$1.uuid"; }
com particoes /tmp/p-antes

"$aqui/abrir-espaco.sh" "$img"

com monta retrato /tmp/depois
com particoes /tmp/p-depois
cmp /tmp/antes /tmp/depois; certo "os $(wc -l < /tmp/antes) registros do Linux continuam iguais"
for f in mbr ligar uuid; do cmp /tmp/p-antes.$f /tmp/p-depois.$f; done; certo "o que liga o computador continua igual"
diff /tmp/p-antes /tmp/p-depois || true
ids() { grep -o 'uuid=[^,]*' "$1" | head -3; }
[ "$(ids /tmp/p-antes)" = "$(ids /tmp/p-depois)" ]; certo "as particoes de antes sao as mesmas"
! "$aqui/abrir-espaco.sh" "$img" 2>/tmp/erro; grep "Nada foi mudado" /tmp/erro; certo "da segunda vez ele nao mexe em nada"
limpa() { rm -rf "$m/home/pyxel/treino"; }
com monta limpa
