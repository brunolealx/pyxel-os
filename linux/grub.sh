#!/bin/bash
# Uso: grub.sh UUID_DA_RAIZ [initrd reserva] [UUID do boot do Windows] [UUID do boot do Pyxel]
# O reserva e o initrd de antes de uma atualizacao, para o caso de o novo nao ligar.
uuid=$1
reserva=${2:-}
windows=${3:-}
boot=${4:-}
tempo=2
[ -z "$boot" ] || tempo=5
[ -z "$windows" ] || tempo=8
entrada() { # titulo, opcoes do kernel, initrd
  cat <<F
menuentry "$1" {
  echo "Abrindo o Pyxel OS..."
  linux /boot/vmlinuz root=UUID=$uuid ro $2 fsck.repair=yes
  initrd /boot/$3
}
F
}
normal="quiet loglevel=3 vt.global_cursor_default=0 fbcon=nodefer"
cat <<F
set timeout=$tempo
set default=0
search --no-floppy --fs-uuid --set=root $uuid
F
entrada "Pyxel OS" "$normal" initrd.img
# O GRUB olha a particao a cada boot, mesmo se o download veio depois deste menu.
[ -z "$boot" ] || cat <<F
if [ "\$grub_platform" = efi ]; then
  if search --no-floppy --fs-uuid --set=esp $boot; then
    if [ -f (\$esp)/EFI/pyxel/pyxel.efi ]; then
      menuentry "Pyxel (kernel proprio)" {
        set root=\$esp
        chainloader /EFI/pyxel/pyxel.efi
      }
    fi
    if [ -f (\$esp)/EFI/pyxel/pyxel-anterior.efi ]; then
      menuentry "Pyxel (kernel proprio, versao anterior)" {
        set root=\$esp
        chainloader /EFI/pyxel/pyxel-anterior.efi
      }
    fi
  fi
fi
F
[ -z "$windows" ] || cat <<F
menuentry "Windows" {
  search --no-floppy --fs-uuid --set=root $windows
  chainloader /EFI/Microsoft/Boot/bootmgfw.efi
}
F
entrada "Pyxel OS (video basico, se a tela ficar preta)" nomodeset initrd.img
[ -z "$reserva" ] || entrada "Pyxel OS (inicializacao anterior, se a nova nao ligar)" "$normal" "$reserva"
