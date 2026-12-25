#!/bin/bash
# Atualiza o Pyxel que esta ligado agora. Vai dentro do pacote de atualizacao, junto com
# instalar.sh, grub.sh, raiz, modulos, bin e versao. O login e os arquivos ficam como estao.
set -euo pipefail
aqui=$(cd "$(dirname "$0")" && pwd)
[ "$(id -u)" = 0 ] || { echo "Precisa de root."; exit 1; }
[ -d /usr/lib/pyxel ] || { echo "Isto não é um Pyxel com base Linux."; exit 1; }
[ "$(df --output=avail -m / | tail -1)" -gt 400 ] || { echo "Falta espaço: preciso de 400 MB livres."; exit 1; }
mountpoint -q /boot/efi || mount /boot/efi

# O initrd que acabou de ligar este computador vira a reserva no menu de boot
atual=$(readlink -f /boot/initrd.img)
cp "$atual" /boot/reserva.novo && mv /boot/reserva.novo /boot/initrd.img-reserva

echo "Instalando..."
"$aqui/instalar.sh" / "$aqui/bin" "$(cat "$aqui/versao")" 2>/dev/null
systemctl daemon-reload
echo "Preparando a inicialização (pode levar um minuto)..."
update-initramfs -u >/dev/null
sync

for menu in /boot/grub/grub.cfg /boot/efi/EFI/ubuntu/grub.cfg; do
  "$aqui/grub.sh" "$(findmnt -no UUID /)" initrd.img-reserva "$(cat /etc/pyxel/windows 2>/dev/null)" > "$menu.novo"
  sync "$menu.novo"
  mv "$menu.novo" "$menu"
done
sync
