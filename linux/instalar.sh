#!/bin/bash
# Poe a parte do Pyxel em um sistema Linux. Uso: instalar.sh RAIZ PASTA_DOS_PROGRAMAS VERSAO
# Serve para a imagem nova (construir.sh) e para um Pyxel ja em uso (aplicar.sh), entao
# nao pode mexer no que e da pessoa, como o teclado escolhido.
set -euo pipefail
comandos="ajuda sobre rede wifi teclado claude entrar atualizar aplicar desfazer modulo modulos discos instalar desligar reiniciar"
[ "$1" != comandos ] || { echo $comandos; exit; }
umask 022
aqui=$(cd "$(dirname "$0")" && pwd)
r=${1%/} programas=$2 versao=$3

cp -r "$aqui/raiz/." "$r/"
mkdir -p "$r/etc/pyxel"
chmod 440 "$r/etc/sudoers.d/pyxel"
chmod 755 "$r/usr/lib/pyxel/baixa-kernel"
install -m755 "$programas"/{pyxel-tela,pyxel-guarda} "$r/usr/lib/pyxel/"
# A reserva, se uma troca der errado
[ -e "$r/usr/lib/pyxel/pyxel-tela.anterior" ] || install -m755 "$programas/pyxel-tela" "$r/usr/lib/pyxel/pyxel-tela.anterior"
install -m755 "$aqui/grub.sh" "$r/usr/lib/pyxel/"
install -m755 "$programas/pyxel" "$r/usr/local/bin/"
for c in $comandos; do
  ln -sfn pyxel "$r/usr/local/bin/$c"
done
mkdir -p "$r/usr/share/pyxel/modulos"
cp -r "$aqui/modulos/." "$r/usr/share/pyxel/modulos/"

systemctl --root="$r/" enable pyxel-abertura pyxel-tela pyxel-cresce pyxel-ssd pyxel-adianta pyxel-kernel NetworkManager systemd-resolved systemd-timesyncd
systemctl --root="$r/" disable getty@tty1 NetworkManager-wait-online e2scrub_reap
# O console-setup (dependencia do kbd) recarregaria o teclado americano por cima do nosso
systemctl --root="$r/" mask apt-daily.timer apt-daily-upgrade.timer keyboard-setup console-setup
ln -sfn /dev/null "$r/etc/udev/rules.d/90-console-setup.rules"
sed -i "s/^PRETTY_NAME=.*/PRETTY_NAME=\"Pyxel OS $versao (base Ubuntu 24.04)\"/" "$r/usr/lib/os-release"
echo "$versao" > "$r/usr/lib/pyxel/versao"
