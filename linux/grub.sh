#!/bin/bash
# Mostra o menu de boot. Uso: grub.sh UUID_DA_RAIZ [initrd reserva] [UUID do boot do Windows]
# O reserva e o initrd de antes de uma atualizacao, para o caso de o novo nao ligar.
uuid=$1
reserva=${2:-}
windows=${3:-}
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
set timeout=$([ -z "$windows" ] && echo 2 || echo 8)
set default=0
search --no-floppy --fs-uuid --set=root $uuid
F
entrada "Pyxel OS" "$normal" initrd.img
[ -z "$windows" ] || cat <<F
menuentry "Windows" {
  search --no-floppy --fs-uuid --set=root $windows
  chainloader /EFI/Microsoft/Boot/bootmgfw.efi
}
F
entrada "Pyxel OS (video basico, se a tela ficar preta)" nomodeset initrd.img
[ -z "$reserva" ] || entrada "Pyxel OS (inicializacao anterior, se a nova nao ligar)" "$normal" "$reserva"
