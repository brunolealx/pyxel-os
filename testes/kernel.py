#!/usr/bin/env python3
"""Testa o kernel no QEMU, sem tocar em disco nenhum: abre uma maquina por caso, digita e le a serial.

Compile antes: cargo build --release --target x86_64-unknown-uefi
Com FOTOS=pasta, guarda la as fotos das telas. Com -v, mostra tudo.
"""
import os, re, select, shutil, socket, subprocess, sys, tempfile, time
from datetime import datetime, timezone
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
EFI = Path(os.environ.get("CARGO_TARGET_DIR", RAIZ / "target")) / "x86_64-unknown-uefi/release/meu-so.efi"
OVMF = Path("/usr/share/OVMF")
SAIU = ["fora da UEFI", "GDT, TSS e IDT proprias", "pilha propria", "tabelas de pagina proprias",
        r"[1-9]\d* MB livres, [1-9]\d* MB deles recuperados", "ponto de parada capturado", "timer e teclado proprios", "Pyxel no comando"]

# Teclas pelo codigo fisico, como o QEMU chama: no ABNT2, `semicolon` e o c cedilha e `ro` e a barra
TECLADO = "e c o spc shift-o i shift-minus 7 shift-7 ro shift-ro slash less x backspace kp_5 caps_lock a caps_lock b ret".split()

# nome: (video, [(comando ou lista de teclas, resposta[, (minimo, maximo) de segundos])], tudo que precisa aparecer)
CASOS = {
    "kernel": ("none", [("kernel", "Pyxel no comando")], SAIU + ["nenhuma; so a serial"]),
    "com tela": ("std", [("kernel", "Pyxel no comando")], SAIU + [r"\[tela\] janela aberta, 1280x800", "42 MB deles recuperados"]),
    "depois da rede": ("none", [("rede", "Estamos na rede"), ("kernel", "Pyxel no comando")], SAIU),
    "pagina": ("none", [("kernel pagina", "Pyxel parado")], SAIU + [r"falha de pagina \(vetor 14", "endereco 0x7fff00000000"]),
    "pilha": ("none", [("kernel pilha", "Pyxel parado")], SAIU + [r"falha dupla \(vetor 8", "a pilha do kernel estourou"]),
    "nulo": ("none", [("kernel nulo", "Pyxel parado")], SAIU + [r"vetor 14, erro 0x0", r"endereco 0x0\s"]),
    "escrita no codigo": ("none", [("kernel escrita", "Pyxel parado")], SAIU + [r"vetor 14, erro 0x3\)"]),
    "executar dados": ("none", [("kernel executa", "Pyxel parado")], SAIU + [r"vetor 14, erro 0x11\)"]),
    "memoria": ("none", [("kernel memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "memoria acima de 4 GB": ("std", [("kernel memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa", r" [45]\d{3} MB livres"]),
    "panico": ("none", [("kernel panico", "Pyxel parado")], SAIU + [r"\[panico\].*src/kernel/provas.rs", "panico de teste"]),
    "terminal": ("none", [("kernel", "pyxel> "), ("eco abd\x7fc", r"\n  abc\r"), ("memoria", r"\d+ MB livres"), ("tempo", r"0h 00min \d\d,\d\ds"),
                          ("nada", "nao reconhecido"), ("prova memoria", "memoria certa|Pyxel parado"), ("prova memoria", "memoria certa|Pyxel parado"), ("eco fim", r"\n  fim")], SAIU),
    "teclado": ("none", [("kernel", "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "teclado com tela": ("std", [("kernel", "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "tempo": ("none", [("kernel", "pyxel> "), ("prova tempo", "passaram 3 segundos", (2.8, 4)), ("tempo", r"0h 00min 0[3-9],")], SAIU),
    "reiniciar": ("none", [("kernel", "pyxel> "), ("reiniciar", "Reiniciando")], SAIU),
    "janela": ("std", [("kernel", "pyxel> "), ("eco Oi {}[]|~ 0123", "Oi {}")], SAIU + ["janela aberta"]),
    "janela rolando": ("std", [("kernel", "pyxel> ")] + [("ajuda", r"reiniciar .*\n")] * 6 + [("eco " + "comprida " * 20, "  comprida"), ("eco ab\x7fc", r"\n  ac")], SAIU),
    "janela limpa": ("std", [("kernel", "pyxel> "), ("limpar", "pyxel> "), ("eco nova", r"\n  nova")], SAIU),
    "janela full hd": ("1920x1080", [("kernel", "pyxel> "), ("ajuda", "reiniciar .*\n"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["1920x1080", "memoria certa"]),
    "erro na janela": ("std", [("kernel pagina", "Pyxel parado")], SAIU + ["vetor 14"]),
    "panico na janela": ("std", [("kernel panico", "Pyxel parado")], SAIU + ["panico de teste"]),
    "comandos antigos": ("none", [("sobre", "Nasceu em"), ("eco abc", "  abc"), ("kernel xyz", "pilha ou panico"), ("sair", "desligando")], []),
}


# --- leitura da tela: compara cada letra da foto com a fonte ---
LETRAS = {}
for i, linha in enumerate(re.findall(r"^\s*\[((?:0x[0-9A-Fa-f]{2},?\s*){16})\]", (RAIZ / "src/fonte.rs").read_text(), re.M)):
    LETRAS[tuple(int(b, 16) for b in re.findall(r"0x(..)", linha))] = chr(32 + i)
JANELA, CLARO, AZUL, BARRA = (bytes.fromhex(c) for c in ("0F172A", "F5F7FA", "2563EB", "111827"))


class Foto:
    def __init__(self, arquivo):
        dados = Path(arquivo).read_bytes()
        cabeca = re.match(rb"P6\n(\d+) (\d+)\n255\n", dados)
        self.l, self.a, self.p = int(cabeca[1]), int(cabeca[2]), dados[cabeca.end():]

    def ponto(self, x, y):
        i = (y * self.l + x) * 3
        return self.p[i:i + 3]

    def letra(self, x, y, fundo):
        bits = tuple(sum((self.ponto(x + i, y + j) != fundo) << (7 - i) for i in range(8)) for j in range(16))
        # O cursor e um bloco claro
        return " " if bits == (255,) * 16 else LETRAS.get(bits, "\N{REPLACEMENT CHARACTER}")

    def texto(self, x, y, colunas, fundo):
        return "".join(self.letra(x + c * 8, y, fundo) for c in range(colunas))


def confere_tela(foto, momento, serial, limpou):
    """A janela tem que mostrar exatamente o fim do que saiu na serial."""
    faltou = []
    colunas, linhas = (foto.l - 220 - 64 - 16) // 8, (foto.a - 48 - 32 - 16 - 64) // 16
    tela = [foto.texto(40, 72 + n * 16, colunas, JANELA).rstrip() for n in range(linhas)]
    certo = []
    trecho = serial[serial.rindex("limpar\r\n") + 8:] if limpou else serial[serial.index("[memoria]"):]
    for linha in trecho.replace("\r", "").split("\n"):
        while "\x08 \x08" in linha:
            linha = re.sub(r".\x08 \x08", "", linha, count=1)
        certo += [linha[i:i + colunas].rstrip() for i in range(0, max(len(linha), 1), colunas)]
    certo = certo[-linhas:]
    certo += [""] * (linhas - len(certo))
    faltou += [f"linha {n} da tela: {t!r}, devia ser {c!r}" for n, (t, c) in enumerate(zip(tela, certo)) if t != c][:3]
    if foto.ponto(34, 34) != AZUL:
        faltou.append(f"titulo com a cor {foto.ponto(34, 34).hex()}")
    relogio = foto.texto(foto.l - 176, foto.a - 32, 10, BARRA) + " " + foto.texto(foto.l - 80, foto.a - 32, 8, BARRA)
    try:
        # O QEMU entrega o relogio em UTC
        atraso = (momento - datetime.strptime(relogio, "%d/%m/%Y %H:%M:%S")).total_seconds()
        if not -1 <= atraso <= 3:
            faltou.append(f"relogio errado: {relogio}, {atraso:.1f}s de atraso")
    except ValueError:
        faltou.append(f"relogio ilegivel: {relogio!r}")
    return faltou


def roda(nome):
    video, passos, precisa = CASOS[nome]
    with tempfile.TemporaryDirectory() as t:
        boot = Path(t, "disco/EFI/BOOT")
        boot.mkdir(parents=True)
        shutil.copy(EFI, boot / "BOOTX64.EFI")
        shutil.copy(OVMF / "OVMF_VARS_4M.fd", f"{t}/vars.fd")
        q = subprocess.Popen(
            ["qemu-system-x86_64", "-accel", "kvm", "-accel", "tcg", "-m", "5G" if "4 GB" in nome else "512", *(["-vga", video] if "x" not in video else ["-vga", "none", "-device", "VGA,edid=on,xres={},yres={}".format(*video.split("x"))]), "-display", "none",
             "-serial", "stdio", "-monitor", f"unix:{t}/monitor,server,nowait", "-no-reboot",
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
                for comando, resposta, *prazo in passos:
                    desde = len(texto())
                    if isinstance(comando, list):
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")
                            for tecla in comando:
                                m.sendall(f"sendkey {tecla} 40\n".encode())
                                time.sleep(0.12)
                    else:
                        for letra in comando + "\r":
                            q.stdin.write(letra.encode())
                            q.stdin.flush()
                            time.sleep(0.03)
                    inicio = time.monotonic()
                    if not espera(resposta, desde, 20):
                        faltou.append(f"'{comando}' sem resposta: {resposta}")
                        break
                    levou = time.monotonic() - inicio
                    if prazo and not prazo[0][0] <= levou <= prazo[0][1]:
                        faltou.append(f"'{comando}' levou {levou:.1f}s")
                espera(r"(?!)", 0, 1)
                if nome == "reiniciar":
                    # O QEMU fecha a serial um instante antes de terminar
                    try:
                        q.wait(3)
                    except subprocess.TimeoutExpired:
                        pass
                parada = "Pyxel parado" in texto()
                if video != "none" and q.poll() is None:
                    with socket.socket(socket.AF_UNIX) as m:
                        m.connect(f"{t}/monitor")
                        # Antes de ler a foto, que demora
                        momento = datetime.now(timezone.utc).replace(tzinfo=None)
                        m.sendall(f"screendump {t}/foto.ppm\n".encode())
                        time.sleep(0.7)
                    foto = Foto(f"{t}/foto.ppm")
                    if os.environ.get("FOTOS"):
                        shutil.copy(f"{t}/foto.ppm", Path(os.environ["FOTOS"], nome.replace(" ", "-") + ".ppm"))
                    problemas = confere_tela(foto, momento, texto(), "limpar" in [p[0] for p in passos if isinstance(p[0], str)])
                    # Parado por um erro, o relogio tambem para
                    faltou += [p for p in problemas if not (parada and "relogio errado" in p)]
                faltou += [p for p in precisa if not re.search(p, texto())]
                if precisa and (q.poll() is not None) != (nome == "reiniciar"):
                    faltou.append("reiniciou sozinha, ou nao reiniciou quando devia")
        finally:
            q.kill()
            q.wait()
        return nome, faltou, texto()


def main():
    if not EFI.exists():
        sys.exit(__doc__)
    falhou = False
    with ThreadPoolExecutor(min(8, (os.cpu_count() or 2) // 2)) as p:
        for nome, faltou, texto in p.map(roda, CASOS):
            print(f"{'FALHOU' if faltou else 'ok    '} {nome}")
            if faltou or "-v" in sys.argv:
                print("   faltou:", faltou)
                print("   | " + texto[-2500:].replace("\r", "").replace("\n", "\n   | "))
            falhou |= bool(faltou)
    sys.exit(falhou)


if __name__ == "__main__":
    main()
