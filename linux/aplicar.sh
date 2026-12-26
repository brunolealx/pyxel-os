#!/bin/bash
# Troca as partes do Pyxel no sistema que esta ligado, sem fechar o que esta aberto.
# Vai dentro do pacote de atualizacao, junto com instalar.sh, grub.sh, raiz, modulos, bin e versao.
# O login e os arquivos ficam como estao. O comando desfazer volta ao que era antes.
#   --agora   nao refaz o comeco do boot, a nao ser que ele tenha mudado (o comando aplicar usa)
set -euo pipefail
aqui=$(cd "$(dirname "$0")" && pwd)
agora=${1:-}
[ "$(id -u)" = 0 ] || { echo "Precisa de root."; exit 1; }
[ -d /usr/lib/pyxel ] || { echo "Isto não é um Pyxel com base Linux."; exit 1; }
[ "$(df --output=avail -m / | tail -1)" -gt 400 ] || { echo "Falta espaço: preciso de 400 MB livres."; exit 1; }

# Um erro nestes arquivos impediria o conserto, entao confere antes de trocar qualquer coisa
echo "Conferindo..."
visudo -cqf "$aqui/raiz/etc/sudoers.d/pyxel" || { echo "O arquivo do sudo está errado. Nada foi mudado."; exit 1; }
while read -r f; do
  bash -n "$f" || { echo "Há um erro em $f. Nada foi mudado."; exit 1; }
done < <(grep -rlI '^#!/bin/\(ba\)\?sh' "$aqui")
"$aqui/bin/pyxel-tela" testa >/dev/null || { echo "A tela nova não funciona. Nada foi mudado."; exit 1; }
"$aqui/bin/pyxel" ajuda >/dev/null || { echo "Os comandos novos não funcionam. Nada foi mudado."; exit 1; }
"$aqui/bin/pyxel-guarda" versao >/dev/null || { echo "O guarda da tela não funciona. Nada foi mudado."; exit 1; }

mountpoint -q /boot/efi || mount /boot/efi
uuid=$(findmnt -no UUID / || true)
[ -n "$uuid" ] || { echo "Não achei o UUID do sistema. Mantive o menu de boot."; exit 1; }
boot=$(findmnt -no UUID -t vfat /boot/efi || true)
windows=$(cat /etc/pyxel/windows 2>/dev/null || true)
soma() { (cd / && find "$@" -type f -exec sha256sum {} + 2>/dev/null | sort -k2) || true; }
tela_antes=$(soma usr/lib/pyxel/pyxel-tela usr/share/pyxel/fontes)
servico_antes=$(soma etc/systemd/system/pyxel-tela.service)
boot_antes=$(soma etc/initramfs-tools)
menu_antes=$(soma boot/grub/grub.cfg)

# Guarda o que vai ser trocado, para o desfazer
novo=/var/lib/pyxel/desfazer.novo
rm -rf /var/lib/pyxel/desfazer.novo
mkdir -p $novo
{
  (cd "$aqui/raiz" && find . -type f -o -type l | cut -c3-)
  (cd "$aqui/modulos" && find . -type f | sed 's|^\.|usr/share/pyxel/modulos|')
  printf 'usr/lib/pyxel/%s\n' pyxel-tela pyxel-tela.anterior pyxel-guarda grub.sh versao
  printf 'usr/local/bin/%s\n' $("$aqui/instalar.sh" comandos) pyxel
  echo usr/lib/os-release
  echo etc/systemd/system/multi-user.target.wants/pyxel-kernel.service
  echo boot/grub/grub.cfg
  echo boot/efi/EFI/ubuntu/grub.cfg
} | sort -u | while read -r f; do
  if [ -e "/$f" ] || [ -L "/$f" ]; then echo "$f" >&3; else echo "$f"; fi
done 3> $novo/havia > $novo/novos
tar -C / -cf $novo/arquivos.tar -T $novo/havia
rm -rf /var/lib/pyxel/desfazer
mv $novo /var/lib/pyxel/desfazer

echo "Instalando..."
# A tela em uso vira a reserva. A 0.1.2 e as anteriores nao tinham o guarda, e nao servem de reserva.
[ ! -e /usr/lib/pyxel/pyxel-guarda ] || cp -p --remove-destination /usr/lib/pyxel/pyxel-tela /usr/lib/pyxel/pyxel-tela.anterior
"$aqui/instalar.sh" / "$aqui/bin" "$(cat "$aqui/versao")" 2>/dev/null
systemctl daemon-reload
udevadm control --reload
[ "$(systemctl show -P LoadState pyxel-tela)" = loaded ] || {
  echo "O serviço da tela ficou com erro. Voltando ao que era..."
  /usr/lib/pyxel/desfazer
  exit 1
}

boot_mudou=
[ "$(soma etc/initramfs-tools)" = "$boot_antes" ] || boot_mudou=1
if [ "$agora" != --agora ] || [ -n "$boot_mudou" ]; then
  echo "Preparando a inicialização (pode levar um minuto)..."
  # O initrd que acabou de ligar este computador vira a reserva no menu de boot
  cp "$(readlink -f /boot/initrd.img)" /boot/reserva.novo && mv /boot/reserva.novo /boot/initrd.img-reserva
  update-initramfs -u >/dev/null
  sync
fi
reserva=
[ ! -e /boot/initrd.img-reserva ] || reserva=initrd.img-reserva
for menu in /boot/grub/grub.cfg /boot/efi/EFI/ubuntu/grub.cfg; do
  "$aqui/grub.sh" "$uuid" "$reserva" "$windows" "$boot" > "$menu.novo"
  sync "$menu.novo"
  mv "$menu.novo" "$menu"
done
sync

# O que ja pode valer agora, e o que so vale depois de ligar de novo
motivos=()
pid=$(systemctl show -P MainPID pyxel-tela)
if [ "$(basename "$(readlink "/proc/$pid/exe")" ' (deleted)')" != pyxel-guarda ]; then
  motivos+=("a tela: esta versão ainda não sabia trocar sem reiniciar")
else
  [ "$("/proc/$pid/exe" versao)" = "$(/usr/lib/pyxel/pyxel-guarda versao)" ] || motivos+=("o guarda da tela")
  if [ "$(soma usr/lib/pyxel/pyxel-tela usr/share/pyxel/fontes)" != "$tela_antes" ]; then
    echo "Trocando a tela..."
    /usr/lib/pyxel/troca-tela || {
      echo "A tela nova falhou, e a anterior voltou sozinha. Desfazendo o resto..."
      /usr/lib/pyxel/desfazer
      exit 1
    }
  fi
fi
[ "$(soma etc/systemd/system/pyxel-tela.service)" = "$servico_antes" ] || [ ${#motivos[@]} -gt 0 ] || motivos+=("o serviço da tela")
[ -z "$boot_mudou" ] || motivos+=("o começo do boot")
[ "$agora" != --agora ] || [ "$(soma boot/grub/grub.cfg)" = "$menu_antes" ] || motivos+=("o menu de boot")

if [ ${#motivos[@]} = 0 ]; then
  echo "Pronto, já está valendo. Não precisa reiniciar."
else
  echo "Pronto. Só falta reiniciar para valer:"
  printf '  - %s\n' "${motivos[@]}"
fi
