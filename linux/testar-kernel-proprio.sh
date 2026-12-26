#!/bin/bash
# So arquivos locais. Nao precisa de root, internet nem particao de boot.
set -euo pipefail
aqui=$(cd "$(dirname "$0")" && pwd)
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
cd "$temp"
export PYXEL_KERNEL_DESTINO="$temp/menu"
export PYXEL_KERNEL_URL="file://$temp/download"
baixa() { bash "$aqui/raiz/usr/lib/pyxel/baixa-kernel"; }

# O Git do Windows pode ter posto CR no fim das linhas do repositorio.
tr -d '\r' < "$aqui/../BOOTX64.EFI.b64" > bom
base64 -d bom > original
cp bom download
baixa
cmp original menu/pyxel.efi
[ ! -e menu/pyxel-anterior.efi ]
touch -t 200001010000 menu/pyxel.efi
antes=$(stat -c '%i %y' menu/pyxel.efi)
baixa
[ "$antes" = "$(stat -c '%i %y' menu/pyxel.efi)" ]
[ ! -e menu/pyxel-anterior.efi ]

python3 - <<'P'
import struct
b = open("original", "rb").read()
marca = b"PYXEL OS - v"
i = b.index(marca) + len(marca)
fim = b.index(b"\r", i)
open("novo", "wb").write(b[:i] + b"9.99".ljust(fim - i) + b[fim:])
open("cortado", "wb").write(b[:-1])
open("sem-marca", "wb").write(b.replace(marca, b"X" * len(marca)))
pe, = struct.unpack_from("<I", b, 60)
for nome, pos, valor in [("maquina", pe+4, 0x14c), ("pe32", pe+24, 0x10b), ("subsistema", pe+92, 3)]:
    dados = bytearray(b)
    struct.pack_into("<H", dados, pos, valor)
    open(nome, "wb").write(dados)
P
base64 novo > download
baixa | grep -Fx 'Kernel próprio v9.99 pronto no menu.'
cmp novo menu/pyxel.efi
cmp original menu/pyxel-anterior.efi
cp -r menu antes

recusa() {
  if baixa > erro 2>&1; then echo "Aceitou $1."; exit 1; fi
  [ -s erro ]
  diff -r antes menu
  echo "Recusou $1."
}
head -c -2 bom > download
recusa "base64 cortado"
cp bom download
echo '!' >> download
recusa "base64 com caractere inválido"
: > download
recusa "arquivo vazio"
echo '<html>Erro</html>' > download
recusa HTML
invalido() { base64 "$1" > download; recusa "$2"; }
invalido cortado "PE cortado"
invalido maquina "máquina de 32 bits"
invalido pe32 "PE de 32 bits"
invalido subsistema "subsistema errado"
invalido sem-marca "arquivo sem a marca do Pyxel"

cp bom download
baixa
cmp original menu/pyxel.efi
cmp novo menu/pyxel-anterior.efi

conferir=$(command -v grub-script-check || true)
[ -n "$conferir" ] || echo "Sem grub-script-check, vou conferir só o conteúdo do menu."
menu() {
  bash "$aqui/grub.sh" raiz "$@" > grub.cfg
  [ -z "$conferir" ] || "$conferir" grub.cfg
  grep -qx 'set default=0' grub.cfg
  [ "$(grep -m1 menuentry grub.cfg)" = 'menuentry "Pyxel OS" {' ]
  tempo=2
  if [ -n "${3:-}" ]; then
    tempo=5
    grep -Fq 'if [ "$grub_platform" = efi ]; then' grub.cfg
    grep -Fq 'search --no-floppy --fs-uuid --set=esp ABCD-1234' grub.cfg
    grep -Fq 'menuentry "Pyxel (kernel proprio)"' grub.cfg
    grep -Fq 'menuentry "Pyxel (kernel proprio, versao anterior)"' grub.cfg
    [ "$(grep -Fc 'set root=$esp' grub.cfg)" = 2 ]
    for f in pyxel pyxel-anterior; do
      grep -Fq "if [ -f (\$esp)/EFI/pyxel/$f.efi ]" grub.cfg
      grep -Fq "chainloader /EFI/pyxel/$f.efi" grub.cfg
    done
  else
    if grep -q 'kernel proprio' grub.cfg; then exit 1; fi
  fi
  [ -z "${2:-}" ] || tempo=8
  grep -qx "set timeout=$tempo" grub.cfg
}
menu
for reserva in "" initrd.img-reserva; do
  menu "$reserva"
  for windows in "" 1234-ABCD; do
    menu "$reserva" "$windows"
    menu "$reserva" "$windows" ""
    menu "$reserva" "$windows" ABCD-1234
  done
done
echo "Kernel próprio e menu conferidos."
