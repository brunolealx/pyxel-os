#!/usr/bin/env python3
"""Liga a imagem do Pyxel Linux no QEMU e confere o kernel proprio no menu de boot. So usa copias da imagem.

Uso, como root: testar-menu.py PASTA IMAGEM.qcow2 [PACOTE.tar.gz]
Com o pacote, a imagem e de uma versao antiga, e ele e instalado nela antes, como o comando atualizar faria.
Precisa de internet, do qemu, do ovmf, do mtools e do gdisk, e do historico do git.
"""
import re, shutil, subprocess, sys, time
from base64 import b64decode
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
pasta, imagem = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
pacote = Path(sys.argv[3]).resolve() if len(sys.argv) > 3 else None
MB = 1 << 20
ESP = 2 * MB
ANTIGO = "840e6df"  # o main na v1.28
DO_MAIN = "https://raw.githubusercontent.com/brunolealx/pyxel-os/main/BOOTX64.EFI.b64"
falhas = []

# Roda dentro do Pyxel, um passo por boot
PASSOS = r"""#!/bin/bash
exec > /dev/ttyS0 2>&1
n=$(cat /teste/passo)
echo "TESTE passo $n"
estado() {
  while [ "$(systemctl show -P ActiveState pyxel-kernel)" = activating ]; do sleep 1; done
  systemctl status --no-pager -l pyxel-kernel
  systemctl is-active pyxel-tela | sed 's/^/TESTE tela /'
  systemctl --failed --no-legend | sed 's/^/TESTE falhou /'
  echo "TESTE versao $(cat /usr/lib/pyxel/versao)"
  pyxel ajuda | grep -i 'kernel' | sed 's/^/TESTE ajuda /'
}
case $n in
  atualiza)
    echo menu > /teste/passo
    mkdir /teste/p && tar -xzf /teste/pacote.tar.gz -C /teste/p --no-same-owner
    /teste/p/pyxel-atualizacao/aplicar.sh && echo "TESTE aplicou"
    sync; systemctl reboot ;;
  menu)
    # O servico comeca sozinho, depois do resto
    for i in $(seq 60); do [ "$(systemctl show -P ActiveState pyxel-kernel)$(systemctl show -P ConditionTimestampMonotonic pyxel-kernel)" != inactive0 ] && break; sleep 1; done
    estado
    echo desfaz > /teste/passo
    sync; systemctl poweroff ;;
  desfaz)
    echo fim > /teste/passo
    /usr/lib/pyxel/desfazer && echo "TESTE desfez"
    sync; systemctl reboot ;;
  fim)
    systemctl is-active pyxel-tela | sed 's/^/TESTE tela /'
    echo "TESTE versao $(cat /usr/lib/pyxel/versao)"
    sync; systemctl poweroff ;;
esac
"""
SERVICO = """[Unit]
After=pyxel-tela.service
[Service]
ExecStartPre=/bin/sleep 8
ExecStart=/bin/bash /teste/passos
[Install]
WantedBy=multi-user.target
"""


def faz(*a, **k):
    return subprocess.run([str(x) for x in a], check=True, **k)


def confere(certo, o_que):
    print("ok    " if certo else "FALHOU", o_que, flush=True)
    if not certo:
        falhas.append(o_que)


def da_esp(img, arquivo):
    r = subprocess.run(["mtype", "-i", f"{img}@@{ESP}", f"::/{arquivo}"], capture_output=True)
    return r.stdout if r.returncode == 0 else None


def poe_na_esp(img, arquivo, dados):
    (pasta / "arq").write_bytes(dados)
    faz("mcopy", "-o", "-i", f"{img}@@{ESP}", pasta / "arq", f"::/{arquivo}")


def liga(img, nome, minutos, ate=None):
    """Liga ate desligar sozinho, ou ate `ate` aparecer na serial. Devolve o que saiu nela."""
    serial = pasta / f"{nome}.txt"
    serial.unlink(missing_ok=True)
    shutil.copy("/usr/share/OVMF/OVMF_VARS_4M.fd", pasta / "vars.fd")
    q = subprocess.Popen(["qemu-system-x86_64", "-accel", "kvm", "-accel", "tcg", "-m", "2G", "-smp", "2", "-display", "none",
        "-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd", "-drive", f"if=pflash,format=raw,file={pasta}/vars.fd",
        "-drive", f"format=raw,file={img}", "-netdev", "user,id=r", "-device", "virtio-net-pci,netdev=r",
        "-serial", f"file:{serial}", "-monitor", "stdio"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, text=True)
    le = lambda: serial.read_text(errors="replace") if serial.exists() else ""
    fim = time.time() + minutos * 60
    while q.poll() is None and time.time() < fim and not (ate and re.search(ate, le())):
        time.sleep(1)
    if q.poll() is None:
        if not ate:
            confere(False, f"{nome}: nao desligou em {minutos} minutos")
        try:
            q.stdin.write(f"screendump {pasta}/{nome}.png -f png\n"); q.stdin.flush(); time.sleep(2)
        finally:
            q.kill(); q.wait()
    print(f"---- {nome}\n" + "\n".join(l for l in le().splitlines() if l.strip())[-5000:] + "\n----", flush=True)
    return le()


def abre_pelo_menu(img, numero, versao):
    """So muda qual entrada o menu escolhe. O resto e o menu que o Pyxel fez."""
    copia = pasta / "copia.img"
    faz("cp", "--sparse=always", img, copia)
    menu = da_esp(copia, "EFI/ubuntu/grub.cfg")
    poe_na_esp(copia, "EFI/ubuntu/grub.cfg", menu.replace(b"set default=0", b"set default=%d" % numero))
    texto = liga(copia, f"entrada-{numero}", 3, ate=r"pyxel> ")
    confere("Pyxel no comando" in texto and f"PYXEL OS - v{versao}" in texto, f"a entrada {numero} do menu abre o kernel proprio v{versao}")
    copia.unlink()


def versao_de(efi):
    return re.search(rb"PYXEL OS - v([0-9.]+)", efi)[1].decode()


pasta.mkdir(parents=True, exist_ok=True)
img = pasta / "pendrive.img"
faz("qemu-img", "convert", "-O", "raw", imagem, img)
antigo = b64decode(faz("git", "-C", RAIZ, "show", f"{ANTIGO}:BOOTX64.EFI.b64", capture_output=True).stdout)

if pacote:
    confere(da_esp(img, "EFI/pyxel/pyxel.efi") is None, "a versao antiga nao tem o kernel proprio")
else:
    aqui = b64decode((RAIZ / "BOOTX64.EFI.b64").read_bytes())
    confere(da_esp(img, "EFI/pyxel/pyxel.efi") == aqui, "a imagem nova ja vem com o kernel proprio")
    poe_na_esp(img, "EFI/pyxel/pyxel.efi", antigo)

disco = faz("losetup", "-Pf", "--show", img, capture_output=True, text=True).stdout.strip()
try:
    faz("udevadm", "settle")
    m = pasta / "m"
    m.mkdir(exist_ok=True)
    faz("mount", f"{disco}p3", m)
    try:
        (m / "teste").mkdir()
        (m / "teste/passos").write_text(PASSOS)
        (m / "teste/passo").write_text("atualiza\n" if pacote else "menu\n")
        if pacote:
            shutil.copy(pacote, m / "teste/pacote.tar.gz")
        (m / "etc/systemd/system/teste.service").write_text(SERVICO)
        (m / "etc/systemd/system/multi-user.target.wants/teste.service").symlink_to("/etc/systemd/system/teste.service")
        velha = (m / "usr/lib/pyxel/versao").read_text().strip()
    finally:
        faz("umount", m)
finally:
    faz("losetup", "-d", disco)

nova = re.search(r'^version = "(.+)"', (RAIZ / "linux/programas/pyxel/Cargo.toml").read_text(), re.M)[1]
texto = liga(img, "linux", 12)
do_main = b64decode(faz("curl", "-fsSL", "--retry", "8", "--max-time", "60", DO_MAIN, capture_output=True).stdout)
if pacote:
    confere("TESTE aplicou" in texto, "a atualizacao instala")
confere("TESTE tela active" in texto, "o Pyxel Linux continua sendo a primeira opcao, e a tela abre")
confere(f"TESTE versao {nova}" in texto, f"esta na versao {nova}")
confere("TESTE falhou" not in texto, "nenhum servico falhou")
confere("TESTE ajuda" in texto, "a ajuda fala do kernel proprio")
confere(da_esp(img, "EFI/pyxel/pyxel.efi") == do_main, "baixou sozinho o kernel proprio do main")
if not pacote:
    confere(da_esp(img, "EFI/pyxel/pyxel-anterior.efi") == antigo, "guardou o anterior")
abre_pelo_menu(img, 1, versao_de(do_main))
if pacote:
    texto = liga(img, "desfazer", 10)
    confere("TESTE desfez" in texto and f"TESTE versao {velha}" in texto.split("TESTE desfez")[-1], f"o desfazer volta para a {velha}")
    confere("TESTE tela active" in texto.split("TESTE desfez")[-1], "e o Pyxel Linux liga depois de desfazer")
else:
    abre_pelo_menu(img, 2, versao_de(antigo))
img.unlink()
sys.exit(f"FALHOU: {falhas}" if falhas else 0)
