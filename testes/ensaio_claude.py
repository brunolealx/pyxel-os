#!/usr/bin/env python3
"""Instala o Claude Code de dentro do Pyxel, pela internet, e conversa com um servidor de mentira.

Uso: ensaio_claude.py VEZES_LIGADO CONVERSAS_POR_VEZ [PENDRIVE.img]. Nao usa conta, chave, nem o servico do Claude.
Sem o pendrive, usa um disco virtio vazio. Com ele, instala e grava nele.
Com NA_MEMORIA=1 o pendrive tem de ser pequeno: o programa vai para a memoria, e e instalado a cada vez que liga.
"""
import os, queue, re, shutil, socket, struct, subprocess, sys, threading, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import kernel as k

AQUI = Path("ensaio").absolute()
PENDRIVE = sys.argv[3] if len(sys.argv) > 3 else None
NA_MEMORIA = "NA_MEMORIA" in os.environ
LENTO = "LENTO" in os.environ  # sem a ajuda do processador, como em um computador devagar
COMANDOS = r'''{"name":"Write","input":{"file_path":"/projeto/conta.sh","content":"#!/bin/sh\necho soma $((2+3))\n"}}
sh /projeto/conta.sh; chmod +x /projeto/conta.sh; /projeto/conta.sh
{"name":"Read","input":{"file_path":"/projeto/conta.sh"}}
{"name":"Edit","input":{"file_path":"/projeto/conta.sh","old_string":"2+3","new_string":"20+3"}}
/projeto/conta.sh; grep -rn soma /projeto; find /projeto -type f; sleep 1; date; (sleep 1; echo atras) & wait
nao_existe_isto; exit 3
'''
CERTOS = ["created successfully", r"soma 5\\nsoma 5", r"echo soma \$\(\(2\+3\)\)", "updated successfully", r"soma 23\\n.*atras", "Exit code 3"]


def disco(nome, mb):
    """Um FAT32 vazio, com tabela de particoes."""
    ini, spc, res = 2048, 8, 32
    tot = mb * 2048 - ini
    fat = (tot // spc * 4 + 511) // 512 + 1
    bs = bytearray(512); bs[:11] = b"\xeb\x58\x90MSWIN4.1"
    struct.pack_into("<HBHBHHBHHHII", bs, 11, 512, spc, res, 2, 0, 0, 0xF8, 0, 63, 255, ini, tot)
    struct.pack_into("<IHHIHH", bs, 36, fat, 0, 0, 2, 1, 6)
    bs[64:71] = b"\x80\0\x29PYXL"; bs[71:90] = b"PYXEL      FAT32   "; bs[510:] = b"\x55\xaa"
    fi = bytearray(512); fi[:4] = b"RRaA"; fi[484:488] = b"rrAa"; fi[488:496] = b"\xff" * 8; fi[510:] = b"\x55\xaa"
    m = bytearray(512); struct.pack_into("<BBBBBBBBII", m, 446, 0, 0, 2, 0, 0x0C, 0xFE, 0xFF, 0xFF, ini, tot); m[510:] = b"\x55\xaa"
    with open(nome, "wb") as f:
        f.truncate(mb << 20); f.write(m)
        for b in (0, 6): f.seek((ini + b) * 512); f.write(bs + fi)
        for c in (0, 1): f.seek((ini + res + c * fat) * 512); f.write(struct.pack("<III", 0x0FFFFFF8, 0x0FFFFFFF, 0x0FFFFFFF))


class Pyxel:
    def __init__(self):
        shutil.copy(k.OVMF / "OVMF_VARS_4M.fd", AQUI / "vars.fd")
        self.p = subprocess.Popen(["qemu-system-x86_64", *(["-accel", "tcg"] if LENTO else ["-accel", "kvm", "-accel", "tcg"]), "-m", "3072" if NA_MEMORIA else "1200", "-cpu", "max", "-vga", "none", "-display", "none", "-serial", "stdio", "-no-reboot",
            "-drive", f"if=pflash,format=raw,readonly=on,file={k.OVMF}/OVMF_CODE_4M.fd", "-drive", f"if=pflash,format=raw,file={AQUI}/vars.fd",
            "-drive", f"if=none,id=a,format=raw,file=fat:rw:{AQUI}/boot", "-device", "virtio-blk-pci,drive=a,bootindex=0",
            "-drive", f"if=none,id=b,format=raw,file={PENDRIVE or AQUI / 'dados.img'}", *(["-device", "qemu-xhci,id=x", "-device", "usb-storage,bus=x.0,drive=b"] if PENDRIVE else ["-device", "virtio-blk-pci,drive=b"]),
            "-netdev", "user,id=r", "-device", "virtio-net-pci,netdev=r"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.fila, self.txt = queue.Queue(), ""
        threading.Thread(target=self._le, daemon=True).start()

    def _le(self):
        while b := self.p.stdout.read1(65536): self.fila.put(b)

    def faz(self, comando, espera, seg):
        i, fim = len(self.txt), time.monotonic() + seg
        if comando is not None:
            for c in (comando + "\r").encode(): self.p.stdin.write(bytes([c])); self.p.stdin.flush(); time.sleep(.004)
        while not re.search(espera, self.txt[i:]):
            try: self.txt += self.fila.get(timeout=max(.01, fim - time.monotonic())).decode("latin1").replace("\r\r\n", "\r\n")
            except queue.Empty: return None
        return self.txt[i:]

    def entra(self):
        """Do comeco ate o prompt do kernel proprio. Uma tecla na abertura deixa o Pyxel na UEFI."""
        self.faz("", r"pyxel> [^\n]*$", 240)
        if "Pyxel no comando" not in self.txt: self.faz("kernel", r"Pyxel no comando(.*\n)*[^\n]*pyxel> $", 240)
        if "Pyxel no comando" not in self.txt: sys.exit("nao entrou no kernel:\n" + self.txt)

    def fecha(self): self.p.kill(); self.p.wait()


def main():
    ligadas, conversas = int(sys.argv[1]), int(sys.argv[2])
    (AQUI / "boot/EFI/BOOT").mkdir(parents=True)
    shutil.copy(k.EFI, AQUI / "boot/EFI/BOOT/BOOTX64.EFI")
    if not PENDRIVE: disco(AQUI / "dados.img", 1024)
    (AQUI / "cmd.txt").write_text(COMANDOS)
    pronto = r"\r\n[^\n]*pyxel> $"
    def instala(p):
        t = time.monotonic()
        # Pelo mesmo caminho da pessoa: ele pergunta, instala e ja abre
        if NA_MEMORIA: p.faz("claude", r"sim ou nao\? $", 30); r = p.faz("sim", r"instalado\.|pyxel> $", 2400) or ""
        else: r = p.faz("install claude", r"\r\n(.*\n)*[^\n]*pyxel> $", 2400) or ""
        print(p.txt[-1500:]); print(f"instalou: {"instalado." in r}, em {time.monotonic() - t:.0f} s", flush=True)
        if "instalado." not in r or NA_MEMORIA != ("so na memoria" in r): p.fecha(); sys.exit(1)
        if NA_MEMORIA:
            # Sem login, a primeira tela e a de escolher as cores
            if not p.faz(None, r"(?i)theme|text style|Welcome", 180): print(p.txt[-3000:]); sys.exit("o Claude Code nao abriu")
            for _ in range(4): p.p.stdin.write(b"\x03"); p.p.stdin.flush(); time.sleep(.2)
            if not p.faz("", pronto, 60): print(p.txt[-3000:]); sys.exit("o Claude Code nao fechou")
            if not p.faz("open dados", r"claude-code(.*\n)*.*> $", 30): sys.exit("os dados nao ficaram no pendrive")
            p.faz("back", pronto, 30)
    if not NA_MEMORIA: p = Pyxel(); p.entra(); instala(p); p.fecha()
    # So agora: se `programas` ja estivesse no disco de abrir, que aqui nao aceita gravar, a instalacao iria para la
    b = AQUI / "boot/programas/busybox"; (b / "bin").mkdir(parents=True)
    shutil.copy(k.BUSYBOX, b / "programa"); shutil.copy(k.BUSYBOX, b / "bin/busybox"); (b / "ficha.txt").write_text("para = linux\n")
    ruins = 0
    for v in range(ligadas):
        p = Pyxel(); p.entra()
        if NA_MEMORIA: instala(p)
        livres = []
        for c in range(conversas):
            with socket.socket() as s: s.bind(("127.0.0.1", 0)); porta = s.getsockname()[1]
            log = AQUI / "api.log"
            api = subprocess.Popen([sys.executable, str(Path(__file__).parent / "api_de_mentira.py"), str(porta), str(log), str(AQUI / "cmd.txt")], stderr=subprocess.DEVNULL)
            time.sleep(.5); t = time.monotonic()
            r = p.faz(f"start busybox sh -c 'rm -rf /projeto; ANTHROPIC_BASE_URL=http://10.0.2.2:{porta} ANTHROPIC_API_KEY=teste-sem-valor /bin/claude-code -p oi --allowedTools Bash,Write,Edit,Read'", pronto, 900 if LENTO else 150)
            api.kill(); api.wait()
            res = [x for x in log.read_text("utf-8").split("\n") if x.startswith("RESULTADO")]
            bom = r is not None and "Resposta de mentira" in r and len(res) == len(CERTOS) and all(re.search(q, x) for q, x in zip(CERTOS, res))
            print(f"ligada {v + 1}, conversa {c + 1}: {'ok' if bom else 'FALHOU'} em {time.monotonic() - t:.0f} s", flush=True)
            if not bom:
                ruins += 1; print("\n".join(x[:400] for x in res)); print(p.txt[-3000:], flush=True); break
            m = p.faz("memoria quadros", r"(\d+) quadros livres\r\n[^\n]*pyxel> $", 240)
            if m: livres.append(int(re.search(r"(\d+) quadros", m)[1]))
        print("  quadros livres:", livres, flush=True)
        p.fecha()
    print(f"RUINS: {ruins}")
    sys.exit(ruins != 0)


main()
