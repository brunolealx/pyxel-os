#!/usr/bin/env python3
"""Testa o kernel no QEMU, sem tocar em disco nenhum: abre uma maquina por caso, digita e le a serial.

Compile antes: cargo build --release --target x86_64-unknown-uefi
"""
import os, re, select, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
EFI = Path(os.environ.get("CARGO_TARGET_DIR", RAIZ / "target")) / "x86_64-unknown-uefi/release/meu-so.efi"
OVMF = Path("/usr/share/OVMF")
SAIU = ["fora da UEFI", "GDT, TSS e IDT proprias", "pilha propria", "tabelas de pagina proprias",
        r"[1-9]\d* MB livres, [1-9]\d* MB deles recuperados", "ponto de parada capturado", "Pyxel no comando"]

# nome: (video, [(comando, resposta que encerra a espera)], tudo que precisa aparecer)
CASOS = {
    "kernel": ("none", [("kernel", "Pyxel no comando")], SAIU + ["nenhuma; so a serial"]),
    "com tela": ("std", [("kernel", "Pyxel no comando")], SAIU + [r"\[tela\] \d+x\d+"]),
    "depois da rede": ("none", [("rede", "Estamos na rede"), ("kernel", "Pyxel no comando")], SAIU),
    "pagina": ("none", [("kernel pagina", "Pyxel parado")], SAIU + [r"falha de pagina \(vetor 14", "endereco 0x7fff00000000"]),
    "pilha": ("none", [("kernel pilha", "Pyxel parado")], SAIU + [r"falha dupla \(vetor 8", "a pilha do kernel estourou"]),
    "nulo": ("none", [("kernel nulo", "Pyxel parado")], SAIU + [r"vetor 14, erro 0x0", r"endereco 0x0\s"]),
    "escrita no codigo": ("none", [("kernel escrita", "Pyxel parado")], SAIU + [r"vetor 14, erro 0x3\)"]),
    "executar dados": ("none", [("kernel executa", "Pyxel parado")], SAIU + [r"vetor 14, erro 0x11\)"]),
    "memoria": ("none", [("kernel memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "memoria acima de 4 GB": ("std", [("kernel memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa", r" [45]\d{3} MB livres"]),
    "panico": ("none", [("kernel panico", "Pyxel parado")], SAIU + [r"\[panico\].*src/kernel/provas.rs", "panico de teste"]),
    "comandos antigos": ("none", [("sobre", "Nasceu em"), ("eco abc", "  abc"), ("kernel xyz", "pilha ou panico"), ("sair", "desligando")], []),
}


def roda(nome):
    video, passos, precisa = CASOS[nome]
    with tempfile.TemporaryDirectory() as t:
        boot = Path(t, "disco/EFI/BOOT")
        boot.mkdir(parents=True)
        shutil.copy(EFI, boot / "BOOTX64.EFI")
        shutil.copy(OVMF / "OVMF_VARS_4M.fd", f"{t}/vars.fd")
        q = subprocess.Popen(
            ["qemu-system-x86_64", "-accel", "kvm", "-accel", "tcg", "-m", "5G" if "4 GB" in nome else "512", "-vga", video, "-display", "none",
             "-serial", "stdio", "-monitor", "none", "-no-reboot",
             "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}/OVMF_CODE_4M.fd",
             "-drive", f"if=pflash,format=raw,file={t}/vars.fd",
             "-drive", f"format=raw,file=fat:rw:{t}/disco",
             "-netdev", "user,id=rede", "-device", "virtio-net-pci,netdev=rede"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        saida = b""

        def texto():
            return re.sub(r"\x1b\[[0-9;?=]*[A-Za-z]", "", saida.decode("latin-1"))

        def espera(padrao, desde, segundos):
            nonlocal saida
            fim = time.monotonic() + segundos
            while time.monotonic() < fim:
                if re.search(padrao, texto()[desde:]):
                    return True
                if select.select([q.stdout], [], [], 0.2)[0]:
                    b = os.read(q.stdout.fileno(), 65536)
                    if not b:
                        return bool(re.search(padrao, texto()[desde:]))
                    saida += b
            return False

        faltou = []
        try:
            # Com video, o Pyxel escreve na tela, e a serial so mostra a UEFI
            if not espera("pyxel> " if video == "none" else "BdsDxe: starting", 0, 40):
                faltou.append("nao ligou")
            else:
                if video != "none":
                    time.sleep(3)
                for comando, resposta in passos:
                    desde = len(texto())
                    for letra in comando + "\r":
                        q.stdin.write(letra.encode())
                        q.stdin.flush()
                        time.sleep(0.03)
                    if not espera(resposta, desde, 20):
                        faltou.append(f"'{comando}' sem resposta: {resposta}")
                        break
                espera(r"(?!)", 0, 1)
                faltou += [p for p in precisa if not re.search(p, texto())]
                if precisa and q.poll() is not None:
                    faltou.append("a maquina reiniciou sozinha")
        finally:
            q.kill()
            q.wait()
        return nome, faltou, texto()


def main():
    if not EFI.exists():
        sys.exit(__doc__)
    falhou = False
    with ThreadPoolExecutor(6) as p:
        for nome, faltou, texto in p.map(roda, CASOS):
            print(f"{'FALHOU' if faltou else 'ok    '} {nome}")
            if faltou or "-v" in sys.argv:
                print("   faltou:", faltou)
                print("   | " + texto[-2500:].replace("\r", "").replace("\n", "\n   | "))
            falhou |= bool(faltou)
    sys.exit(falhou)


if __name__ == "__main__":
    main()
