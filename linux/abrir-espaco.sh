#!/bin/bash
# Abre, no fim do pendrive do Pyxel Linux, uma particao FAT32 para o kernel proprio guardar as coisas. O Linux encolhe e
# fica com tudo o que tinha. So trabalha em um pendrive que nao esteja em uso, ou em uma copia dele em um arquivo.
#
# Uso, como root: abrir-espaco.sh ARQUIVO_OU_DISCO [MB]
set -euo pipefail
alvo=$1 mb=${2:-4096}
diz() { echo "== $*"; }
sai() { echo "Nada foi mudado: $*" >&2; exit 1; }

if [ -b "$alvo" ]; then disco=$alvo; else
  [ -f "$alvo" ] || sai "nao achei $alvo"
  disco=$(losetup -Pf --show "$alvo")
  trap 'losetup -d "$disco"' EXIT
fi
udevadm settle 2>/dev/null || sleep 1
p=$disco; [[ $disco =~ [0-9]$ ]] && p=${disco}p

diz "Conferindo se e mesmo o pendrive do Pyxel Linux"
lista=$(sfdisk -d "$disco")
[ "$(grep -c '^/dev/.*start=' <<< "$lista")" = 3 ] || sai "esperava 3 particoes"
grep -q '^label: gpt' <<< "$lista" || sai "a lista de particoes nao e GPT"
valor() { sfdisk -d "$disco" | grep "^${p}$1 " | sed -n "s/.*[ ,]$2= *\([^,]*\).*/\1/p"; }
[ "$(valor 2 type)" = C12A7328-F81F-11D2-BA4B-00A0C93EC93B ] || sai "a segunda particao nao e a de ligar"
[ "$(valor 3 name)" = '"pyxel"' ] || sai "a terceira particao nao e a do Pyxel"
[ "$(blkid -po value -s TYPE "${p}3")" = ext4 ] || sai "o sistema nao e ext4"
! findmnt -n "${p}3" >/dev/null || sai "o pendrive esta em uso"
inicio=$(valor 3 start) tam=$(valor 3 size)
[ $((inicio % 2048)) = 0 ] || sai "comeco fora do lugar"

diz "Conferindo os arquivos do Linux"
r=0; e2fsck -fp "${p}3" || r=$?
[ $r -le 1 ] || sai "o sistema de arquivos tem erros que so uma pessoa pode resolver ($r)"

# Tudo de 1 em 1 MB
novo=$(( (tam / 2048 - mb) * 2048 ))
bloco=$(dumpe2fs -h "${p}3" 2>/dev/null | sed -n 's/^Block size: *//p')
minimo=$(( $(resize2fs -P "${p}3" 2>/dev/null | sed 's/.*: *//') * (bloco / 512) ))
# Uma folga de 1 GB, para o Linux continuar podendo trabalhar
[ $novo -gt $((minimo + 2097152)) ] || sai "os arquivos do Linux ocupam demais para caber no que sobraria"

diz "Encolhendo o Linux para $((novo / 2048)) MB"
resize2fs "${p}3" "${novo}s"
diz "Abrindo $mb MB no fim"
sfdisk -d "$disco" | sed "s#^\(${p}3 .*size= *\)$tam,#\1$novo,#" | {
  cat; echo "${p}4 : start=$((inicio + novo)), size=$((mb * 2048)), type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name=\"pyxel-dados\""
} | sfdisk -q --wipe never --wipe-partitions never "$disco"
udevadm settle 2>/dev/null || sleep 1
partprobe "$disco" 2>/dev/null || true
[ "$(valor 3 start) $(valor 3 size)" = "$inicio $novo" ]
mkfs.vfat -F 32 -s 8 -n PYXELDADOS "${p}4" > /dev/null

diz "Conferindo de novo"
e2fsck -fn "${p}3"
fsck.vfat -n "${p}4"
sync
diz "Pronto"
