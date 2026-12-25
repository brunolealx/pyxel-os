#!/bin/bash
# Constroi o Pyxel OS com base Linux. Uso, como root em Ubuntu 24.04:
#   ./construir.sh PASTA_DE_SAIDA
# Precisa de: cargo mmdebstrap qemu-utils mtools dosfstools e2fsprogs gdisk zstd
#             grub-efi-amd64-signed grub-pc-bin shim-signed console-setup-linux
set -euo pipefail
aqui=$(cd "$(dirname "$0")" && pwd)
saida=$(mkdir -p "$1" && cd "$1" && pwd)
versao=$(sed -n 's/^version = "\(.*\)"/\1/p' "$aqui/programas/pyxel/Cargo.toml")
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT

KERNEL=7.0.0-56-generic
UBUNTU=http://archive.ubuntu.com/ubuntu
SPLEEN=https://raw.githubusercontent.com/fcambus/spleen/master
SPLEEN_SHA=f74bbf03d508791629f3b0ba37926851a7c5cd78f4fc069e7a270447d82c48dd
# So os firmwares de video, Wi-Fi e placas de rede de PCs comuns
FIRMWARE="amd-graphics amd-misc broadcom-wireless intel-graphics intel-misc intel-wireless
  mediatek misc nvidia-graphics qualcomm-wireless realtek"
PACOTES="linux-image-$KERNEL $(printf 'linux-firmware-%s ' $FIRMWARE) intel-microcode amd64-microcode
  wireless-regdb systemd-sysv systemd-resolved systemd-timesyncd udev dbus libpam-systemd initramfs-tools zstd
  network-manager wpasupplicant iproute2 iputils-ping curl ca-certificates openssh-client
  sudo git nano less procps jq file unzip pciutils bash-completion python3-minimal
  kbd locales tzdata
  fdisk cloud-guest-utils e2fsprogs dosfstools"

echo "== Programas do Pyxel"
(cd "$aqui/programas" && cargo build --release --locked)

echo "== Base Linux"
r=$temp/raiz
mmdebstrap --variant=apt --components=main,restricted,universe \
  --aptopt='APT::Install-Recommends "false"' --include="$(echo $PACOTES | tr ' ' ,)" \
  noble "$r" \
  "deb $UBUNTU noble main restricted universe" \
  "deb $UBUNTU noble-updates main restricted universe" \
  "deb http://security.ubuntu.com/ubuntu noble-security main restricted universe"

echo "== A parte do Pyxel"
cp -r "$aqui/raiz/." "$r/"
chmod 440 "$r/etc/sudoers.d/pyxel"
install -m755 "$aqui/programas/target/release/pyxel-tela" "$r/usr/lib/pyxel/"
install -m755 "$aqui/programas/target/release/pyxel" "$r/usr/local/bin/"
for c in ajuda sobre rede wifi teclado claude entrar atualizar modulo modulos desligar reiniciar; do
  ln -s pyxel "$r/usr/local/bin/$c"
done
mkdir -p "$r"/usr/share/pyxel/{fontes,teclados}
cp -r "$aqui/modulos" "$r/usr/share/pyxel/"
curl -fsSL "$SPLEEN/spleen-8x16.bdf" -o "$r/usr/share/pyxel/fontes/spleen-8x16.bdf"
echo "$SPLEEN_SHA  $r/usr/share/pyxel/fontes/spleen-8x16.bdf" | sha256sum -c --quiet
(cd "$temp" && apt-get download unifont >/dev/null && dpkg-deb -x unifont_*.deb unifont)
cp "$temp/unifont/usr/share/unifont/unifont.hex" "$temp/unifont/usr/share/doc/unifont/copyright" "$r/usr/share/pyxel/fontes/"
ckbcomp -layout br -model abnt2 > "$r/usr/share/pyxel/teclados/br.kmap"
ckbcomp -layout us > "$r/usr/share/pyxel/teclados/us.kmap"
ckbcomp -layout us -variant intl > "$r/usr/share/pyxel/teclados/us-intl.kmap"
ln -s /usr/share/pyxel/teclados/br.kmap "$r/etc/pyxel/teclado.kmap"

echo pyxel > "$r/etc/hostname"
printf '127.0.0.1 localhost\n127.0.1.1 pyxel\n::1 localhost\n' > "$r/etc/hosts"
sed -i "s/^PRETTY_NAME=.*/PRETTY_NAME=\"Pyxel OS $versao (base Ubuntu 24.04)\"/" "$r/usr/lib/os-release"
ln -sf /usr/share/zoneinfo/America/Sao_Paulo "$r/etc/localtime"
echo America/Sao_Paulo > "$r/etc/timezone"
# O Windows guarda a hora local no relogio do PC; em UTC, um bagunçaria a hora do outro
printf '0.0 0 0.0\n0\nLOCAL\n' > "$r/etc/adjtime"
echo LANG=pt_BR.UTF-8 > "$r/etc/default/locale"
echo 'pt_BR.UTF-8 UTF-8' > "$r/etc/locale.gen"
chroot "$r" locale-gen
chroot "$r" useradd -m -s /bin/bash -G sudo,video,render,kvm pyxel
chroot "$r" systemctl enable pyxel-tela pyxel-cresce NetworkManager systemd-resolved systemd-timesyncd
chroot "$r" systemctl disable getty@tty1 NetworkManager-wait-online
# O console-setup (dependencia do kbd) recarregaria o teclado americano por cima do nosso
chroot "$r" systemctl mask apt-daily.timer apt-daily-upgrade.timer keyboard-setup console-setup
ln -s /dev/null "$r/etc/udev/rules.d/90-console-setup.rules"
ln -sf ../run/systemd/resolve/stub-resolv.conf "$r/etc/resolv.conf"
: > "$r/etc/machine-id"
rm -rf "$r"/var/lib/apt/lists/* "$r"/var/cache/apt/*.bin "$r"/var/log/*.log "$r"/var/lib/dbus/machine-id

echo "== Imagem de disco"
uuid=$(cat /proc/sys/kernel/random/uuid)
esp=$(od -An -N4 -tx4 /dev/urandom | tr -d ' ' | tr a-f A-F)
mkdir -p "$r/boot/efi"
cat > "$r/etc/fstab" <<F
UUID=$uuid / ext4 noatime,errors=remount-ro 0 1
UUID=${esp:0:4}-${esp:4} /boot/efi vfat umask=0077,nofail 0 2
F
cat > "$temp/grub.cfg" <<F
set timeout=2
set default=0
search --no-floppy --fs-uuid --set=root $uuid
menuentry "Pyxel OS" {
  linux /boot/vmlinuz root=UUID=$uuid ro quiet loglevel=3 fsck.repair=yes vt.global_cursor_default=0 fbcon=nodefer
  initrd /boot/initrd.img
}
menuentry "Pyxel OS (video basico, se a tela ficar preta)" {
  linux /boot/vmlinuz root=UUID=$uuid ro nomodeset fsck.repair=yes
  initrd /boot/initrd.img
}
F
mkdir -p "$r/boot/grub" && cp "$temp/grub.cfg" "$r/boot/grub/"

# GPT: 1 = boot de PCs antigos (BIOS), 2 = boot UEFI, 3 = sistema
MB=2048
raiz_mb=$(( $(du -sm "$r" | cut -f1) * 108 / 100 + 400 ))
img=$temp/pyxel.img
truncate -s $(( raiz_mb + 67 ))M "$img"
sgdisk -a 2048 -n 1:$MB:+1M -t 1:ef02 -n 2:$((2 * MB)):+64M -t 2:ef00 -n 3:$((66 * MB)):0 -t 3:8300 -c 3:pyxel "$img" >/dev/null

mke2fs -q -t ext4 -L pyxel -U "$uuid" -m 1 -d "$r" -E offset=$((66 * MB * 512)) "$img" "${raiz_mb}M"

truncate -s 64M "$temp/esp.img"
mkfs.vfat -F 32 -n PYXEL -i "$esp" "$temp/esp.img" >/dev/null
mmd -i "$temp/esp.img" ::/EFI ::/EFI/BOOT ::/EFI/ubuntu
# Assinados pela Canonical, para funcionar tambem com o Secure Boot ligado
mcopy -i "$temp/esp.img" "$(readlink -f /usr/lib/shim/shimx64.efi.signed)" ::/EFI/BOOT/BOOTX64.EFI
mcopy -i "$temp/esp.img" /usr/lib/grub/x86_64-efi-signed/grubx64.efi.signed ::/EFI/BOOT/grubx64.efi
mcopy -i "$temp/esp.img" "$temp/grub.cfg" ::/EFI/ubuntu/grub.cfg
dd if="$temp/esp.img" of="$img" bs=512 seek=$((2 * MB)) conv=notrunc,sparse status=none

pc=/usr/lib/grub/i386-pc
echo "search --no-floppy --fs-uuid --set=root $uuid
set prefix=(\$root)/boot/grub
configfile \$prefix/grub.cfg" > "$temp/inicio.cfg"
grub-mkimage -O i386-pc -d $pc -c "$temp/inicio.cfg" -p /boot/grub -o "$temp/core.img" \
  biosdisk part_gpt ext2 search search_fs_uuid configfile normal linux echo test vbe vga all_video
# O mesmo que o grub-bios-setup faz, sem precisar de um disco de verdade
python3 - "$img" $pc/boot.img "$temp/core.img" $MB <<'P'
import struct, sys
img, boot, core, setor = sys.argv[1], *(bytearray(open(a, "rb").read()) for a in sys.argv[2:4]), int(sys.argv[4])
assert len(core) <= 1024 * 1024
struct.pack_into("<Q", boot, 0x5C, setor)       # onde comeca o core.img
struct.pack_into("<H", boot, 0x66, 0x9090)      # sem o teste de disquete
struct.pack_into("<Q", core, 0x1F4, setor + 1)  # onde continua
with open(img, "r+b") as f:
    f.write(boot[:440])
    f.seek(setor * 512)
    f.write(core)
P

sgdisk -i 3 "$img" | grep -q "Partition name: 'pyxel'"

echo "== Compactando"
# Para o gravar-pendrive: a imagem crua, em partes
"$aqui/gravar-pendrive/empacotar.py" "$img" "$saida/PyxelPendrive-$versao" 12
destino=$saida/PyxelLinux-$versao.qcow2
qemu-img convert -O qcow2 -c -o compression_type=zstd "$img" "$destino"
# Espaco para crescer no QEMU; o arquivo so ocupa o que for usado
qemu-img resize -q "$destino" 32G

# Duas partes, para caber nos limites de download; o abrir-no-windows junta de novo
python3 - "$destino" <<'P'
import os, struct, sys
origem = sys.argv[1]
total = os.path.getsize(origem)
base = origem.removesuffix(".qcow2")
with open(origem, "rb") as f:
    open(base + ".parte1", "wb").write(f.read((total + 1) // 2))
    open(base + ".parte2", "wb").write(f.read() + b"PYXELFIM" + struct.pack("<Q", total))
P
ls -la "$saida"
