#!/usr/bin/env python3
"""Testa o kernel no QEMU: abre uma maquina por caso, digita e le a serial. So usa discos temporarios.

Compile antes: cargo build --release --target x86_64-unknown-uefi
Os casos de disco precisam do gdisk, do fdisk, do dosfstools, do mtools, do e2fsprogs, do ntfs-3g, do exfatprogs, do exfat-fuse e do xorriso.
Os de baixar precisam do openssl. A criptografia tem um teste so dela: testes/cripto.py
Com FOTOS=pasta, guarda la as fotos das telas. Com -v, mostra tudo. Outras palavras escolhem os casos,
e =NOME escolhe so o que tem esse nome inteiro. Com --de-novo, o que falhar roda outra vez, sozinho.
"""
import copy, hashlib, hmac, json, os, random, re, select, shutil, socket, ssl, struct, subprocess, sys, tempfile, threading, time
from datetime import datetime, timezone
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
EFI = Path(os.environ.get("CARGO_TARGET_DIR", RAIZ / "target")) / "x86_64-unknown-uefi/release/meu-so.efi"
TESTA = RAIZ / "programas/target/x86_64-unknown-none/release/testa"
LINUX = EFI.parents[2] / "testes-linux"
BUSYBOX = next((p for p in (Path("/usr/bin/busybox"), Path("/bin/busybox")) if p.exists()), None)  # o do pacote busybox-static
OVMF = Path("/usr/share/OVMF")
SAIU = ["fora da UEFI", "GDT, TSS e IDT proprias", "pilha propria", "tabelas de pagina proprias",
        r"[1-9]\d* MB livres, [1-9]\d* MB deles recuperados", "ponto de parada capturado", "timer e teclado proprios", "Pyxel no comando"]

# Teclas pelo codigo fisico, como o QEMU chama: no ABNT2, `semicolon` e o c cedilha e `ro` e a barra
TECLADO = "e c o spc shift-o i shift-minus 7 shift-7 ro shift-ro slash less x backspace kp_5 caps_lock a caps_lock b ret".split()

# Um arquivo de varios blocos, com nome longo e acento, para seguir a corrente do FAT ate o fim
LIVRO = "".join(f"linha {n} do livro\n" for n in range(3000)) + "fim do livr\N{LATIN SMALL LETTER O WITH TILDE}\n"
RESPOSTA = "Oi, Bruno! " + "Uma resposta comprida, para quebrar linhas. " * 9 + "\nPronto."
LER = [("arquivos", r"pasta  EFI\r+\n(.*\n)*.* \d+  Um livro comprido.txt"), ("arquivos efi/boot", r"\d{5}  BOOTX64.EFI"), ("arquivos nada", "Nao achei essa pasta"),
       ("mostra curto.txt", r"\nso isto\r"), ("mostra um livro comprido.txt", r"linha 2999 do livro\r\nfim do livr\?\r"), ("mostra nada", "Nao achei .nada"), ("mostra efi", r"pasta  BOOT\r(.*\n)*pyxel /efi> "), ("voltar", r"pasta  EFI\r(.*\n)*pyxel> "),
       ("mostra efi\\boot\\bootx64.efi", "da UEFI")]

# O programa `testa` erra de proposito: o que ele tenta, e o que o kernel diz
ERROS = {"kernel": "falha de pagina: mexeu em 0x100000,", "nulo": "falha de pagina: mexeu em 0x0,", "longe": r"(protecao geral|mexeu em 0x8000000000000000)",  # sem KVM, o QEMU da a segunda
         "codigo": "0x4000[0-9a-f]+ e dele, mas",
         "executa": "0x40[0-9a-f]+ e dele, mas", "porta": "protecao geral", "cli": "protecao geral", "syscall": "instrucao invalida", "passo": r"vetor 1\)",
         "falsa": "protecao geral", "divide": "divisao por zero", "pilha": "a pilha dele estourou"}
RODA = lambda qual, resposta: (f"rodar testa {qual}", resposta + r"(.*\n)*pyxel> ")
LIXOS = 24
RUINS = 12
ESTRAGADOS = 12
ANTIGOS = [("discos", r"Disco CD (IDE|SATA)(.*\n)*.*  CD\r"), ("discos", r"Disco IDE de 8 MB, so para leitura\r\n +\d  FAT12\r\n +ext, do Linux \(ainda nao sei ler\)"), ("open so no cd.txt", r"\ndo cd\r"), ("open Uma Pasta Comprida/Dentro Dela.txt", r"linha 2999 do livro\r"),
           ("open velho/antigo.txt", r"linha 2999 do livro\r"), ("open 2:", r"pyxel /2:> "), ("list", "pasta|antigo|cd"), ("back", "pyxel> ")]

# Placas de rede diferentes da comum, pelo nome do caso
PLACAS = {"sem placa conhecida": "tulip", "cabo na outra placa": "e1000e", "Intel de 2008": "e1000e", "Intel PRO/100 da placa-mae": "i82801", "Intel PRO/100": "i82557b", "Intel de varias filas": "igb", "Intel": "e1000", "Realtek de 1 Gb": "rtl8139", "Realtek": "rtl8139", "NE2000": "ne2k_pci", "AMD": "pcnet"}

class Monitor(str):
    """Um passo que e uma ordem para o QEMU, como ligar e desligar um aparelho."""


class Depressa(str):
    """Um passo digitado de uma vez, enquanto o comando anterior ainda trabalha."""


class Mouse(tuple):
    """Um passo do mouse: o que fazer ao chegar no ponto (x, y) da tela. `tela` leva direto, sem empurrar aos poucos."""


MOUSES = {"PS2": [], "USB": ["-device", "usb-mouse,bus=x.0"], "de 1996": ["-device", "piix3-usb-uhci,id=x", "-device", "usb-mouse,bus=x.0"], "que diz o lugar": ["-device", "usb-tablet,bus=x.0"], "atras de um hub": ["-device", "usb-hub,bus=x.0,port=1", "-device", "usb-mouse,bus=x.0,port=1.2"]}


XHCI = ["-device", "qemu-xhci,id=x"]
USB2 = ["-device", "usb-ehci,id=x"]
UHCI = ["-device", "piix3-usb-uhci,id=x"]
OHCI = ["-device", "pci-ohci,id=x,num-ports=6"]
AMD_2009 = ["-device", "ich9-usb-ehci1,id=x", "-device", "pci-ohci,masterbus=x.0,firstport=0,num-ports=3", "-device", "pci-ohci,masterbus=x.0,firstport=3,num-ports=3"]
DE_2008 = ["-device", "ich9-usb-ehci1,id=x,multifunction=on,addr=0x9.0x7", "-device", "ich9-usb-uhci1,masterbus=x.0,firstport=0,multifunction=on,addr=0x9.0x0", "-device", "ich9-usb-uhci2,masterbus=x.0,firstport=2,multifunction=on,addr=0x9.0x1"]
PENDRIVE = ["-drive", "if=none,id=pen,format=raw,readonly=on,file={t}/pendrive.img"]
NO_USB = ["-device", "usb-storage,bus=x.0,drive=pen,id=p"]
TECLADO_USB = ["-device", "usb-kbd,bus=x.0,id=k"]
SEM_PS2 = ["-machine", "pc,i8042=off"]
SSD = ["-drive", "if=none,id=ssd,format=raw,file={t}/pendrive.img"]
LER_PENDRIVE = [("arquivos pendrive", r"pasta  programas\r+\n(.*\n)*.* \d+  Um livro comprido.txt"), ("mostra pendrive/curto.txt", r"\nso isto\r"),
                ("mostra pendrive/um livro comprido.txt", r"linha 2999 do livro\r\nfim do livr\?\r"), ("rodar pendrive/programas/testa codigo7", "codigo 7"), ("arquivos pendrive2", "Nao achei essa pasta"),
                ("open programas", r"pyxel /programas> "), ("open pendrive", r"pyxel /pendrive> "), ("open curto.txt", r"\nso isto\r"), ("back", r"pyxel /programas> "), ("back", "pyxel> ")]
LENTO = ["-drive", "if=none,id=pen,format=raw,readonly=on,file={t}/pendrive.img,throttling.bps-read=20000"]
LER_SSD = [(c.replace("pendrive", "ssd"), r.replace("pendrive", "ssd")) for c, r in LER_PENDRIVE]
TROCAS = 24
ESTRAGOS = 16
TIRA_E_POE = [p for n in range(2, TROCAS + 1) for p in [(Monitor("device_del p"), r"\[usb: saiu pendrive"), (Monitor(f"device_add usb-storage,bus=x.0,drive=pen{n},id=p"), r"\[usb: pendrive"),
                                                       ("mostra pendrive/curto.txt", r"\nso isto\r")]]
# Os controladores USB, novos e antigos. O ultimo divide as portas entre um rapido e um antigo.
CONTROLADORES = {"novo": ["qemu-xhci,id=x", "usb-kbd,bus=x.0"], "da NEC": ["nec-usb-xhci,id=x", "usb-kbd,bus=x.0,usb_version=1"], "de 1996": ["piix3-usb-uhci,id=x", "usb-kbd,bus=x.0"],
                 "de 2008": ["ich9-usb-ehci1,id=x,multifunction=on,addr=0x9.0x7", "ich9-usb-uhci1,masterbus=x.0,firstport=0,multifunction=on,addr=0x9.0x0", "usb-kbd,bus=x.0,usb_version=1"]}
# Os aparelhos a mais de cada caso
APARELHOS = {
    **{f"teclado USB {k}": SEM_PS2 + [a for d in v for a in ("-device", d)] for k, v in CONTROLADORES.items()},
    **{f"mouse {k}": (SEM_PS2 if v else []) + (XHCI if v and "uhci" not in v[1] else []) + v for k, v in MOUSES.items()},
    "teclado USB": SEM_PS2 + XHCI + TECLADO_USB,
    "teclado USB com tela": SEM_PS2 + XHCI + TECLADO_USB,
    "teclado USB para um programa": SEM_PS2 + XHCI + TECLADO_USB,
    "pendrive": XHCI + PENDRIVE + NO_USB,
    "pendrive no USB 2": ["-device", "nec-usb-xhci,id=x,p3=0"] + PENDRIVE + NO_USB,
    # Um computador de 2008: so USB 2, e o USB 1 ao lado
    "computador de 2008 com pendrive": SEM_PS2 + DE_2008 + PENDRIVE + ["-device", "usb-storage,bus=x.0,port=1,drive=pen", "-device", "usb-kbd,bus=x.0,port=2,usb_version=1", "-device", "usb-mouse,bus=x.0,port=3,usb_version=2"],
    "computador de 2011 com pendrive": SEM_PS2 + USB2 + PENDRIVE + ["-device", "usb-storage,bus=x.0,drive=pen", "-device", "usb-kbd,bus=x.0"],
    "abre pelo pendrive de 2011, sem mais nada": SEM_PS2 + USB2 + TECLADO_USB + ["-device", "usb-storage,bus=x.0,drive=boot,bootindex=0"],
    # Com processador AMD: o USB 1 e de outro tipo (OHCI), sozinho ou ao lado do USB 2
    "computador AMD de 2003 com pendrive": SEM_PS2 + OHCI + PENDRIVE + ["-device", "usb-hub,bus=x.0,port=1,id=h1", "-device", "usb-kbd,bus=x.0,port=1.1", "-device", "usb-mouse,bus=x.0,port=1.2", "-device", "usb-storage,bus=x.0,port=2,drive=pen"],
    "computador AMD de 2009 com pendrive": SEM_PS2 + AMD_2009 + PENDRIVE + ["-device", "usb-storage,bus=x.0,port=1,drive=pen", "-device", "usb-kbd,bus=x.0,port=2,usb_version=1", "-device", "usb-mouse,bus=x.0,port=4,usb_version=1"],
    # O teclado parou quando o kernel assumiu: a tela para a foto tem que aparecer sozinha
    "nenhuma tecla, sem placa conhecida": SEM_PS2 + USB2 + ["-smbios", "type=1,manufacturer=LENOVO,product=4236B91,version=ThinkPad T420"],
    "computador de 1999 com pendrive": SEM_PS2 + UHCI + PENDRIVE + ["-device", "usb-hub,bus=x.0,port=1,id=h1", "-device", "usb-kbd,bus=x.0,port=1.1", "-device", "usb-mouse,bus=x.0,port=1.2", "-device", "usb-storage,bus=x.0,port=2,drive=pen"],
    "por e tirar no USB 1 da Intel": SEM_PS2 + UHCI,
    "por e tirar no computador de 2008": SEM_PS2 + DE_2008,
    "tirar no meio da leitura no USB 1 da Intel": UHCI + LENTO + NO_USB + TECLADO_USB,
    "por e tirar no USB 1 da AMD": SEM_PS2 + OHCI,
    "por e tirar no AMD de 2009": SEM_PS2 + AMD_2009,
    "tirar no meio da leitura no USB 1 da AMD": OHCI + LENTO + NO_USB + TECLADO_USB,
    "por e tirar no USB 2": SEM_PS2 + USB2,
    "tirar no meio da leitura no USB 2": USB2 + LENTO + NO_USB + TECLADO_USB,
    "abre pelo pendrive, sem mais nada": SEM_PS2 + XHCI + TECLADO_USB + ["-device", "usb-storage,bus=x.0,drive=boot,bootindex=0"],
    "atras de hubs": SEM_PS2 + XHCI + ["-device", "usb-hub,bus=x.0,port=1,id=h1", "-device", "usb-hub,bus=x.0,port=1.3,id=h2", "-device", "usb-kbd,bus=x.0,port=1.3.2,id=k"] + PENDRIVE + ["-device", "usb-storage,bus=x.0,port=1.1,drive=pen,id=p"],
    "por e tirar": SEM_PS2 + XHCI,
    "tirar no meio da leitura": XHCI + LENTO + NO_USB + TECLADO_USB,
    "por e tirar com um programa na frente": SEM_PS2 + XHCI,
    "sem o timer antigo": ["-machine", "pc,pit=off"],
    "SSD NVMe": SSD + ["-device", "nvme,serial=1,drive=ssd"],
    "SSD NVMe que le pouco por vez": SSD + ["-device", "nvme,serial=1,drive=ssd,mdts=1"],
    "SSD NVMe com pendrive": XHCI + PENDRIVE + NO_USB + ["-drive", "if=none,id=grande,format=raw,file={t}/grande.img", "-drive", "if=none,id=ssd,format=raw,file={t}/ssd.img",
        "-device", "nvme,serial=1,id=n", "-device", "nvme-ns,bus=n,drive=grande,nsid=1,logical_block_size=4096,physical_block_size=4096", "-device", "nvme-ns,bus=n,drive=ssd,nsid=3"],
    "discos estragados": ["-device", "nvme,serial=1,id=n"] + [a for n in range(1, ESTRAGOS + 1) for a in ("-drive", f"if=none,id=ruim{n},format=raw,file={{t}}/ruim{n}.img", "-device", f"nvme-ns,bus=n,drive=ruim{n},nsid={n}")],
    "abre pelo SSD, sem mais nada": ["-device", "nvme,serial=1,drive=boot,bootindex=0"],
    "dois controladores e aparelhos estranhos": XHCI + ["-device", "nec-usb-xhci,id=y", "-device", "usb-ehci", "-device", "pci-ohci", "-device", "usb-tablet,bus=x.0", "-device", "usb-kbd,bus=y.0"] + PENDRIVE
        + ["-device", "usb-bot,bus=y.0,id=b", "-device", "scsi-cd,bus=b.0,lun=0", "-device", "scsi-hd,bus=b.0,lun=1,drive=pen"],
}

# Criar, mudar e apagar, em cada tipo de FAT. Depois o computador de fora confere o disco: veja `confere_gravado`.
GRAVA = {"FAT12": ["-F", "12", "-s", "4", 4], "FAT16": ["-F", "16", "-s", "4", 64], "FAT32": ["-F", "32", "-s", "1", 80], "do iniciador": None, "pendrive": ["-F", "32", "-s", "8", 300], "pendrive no USB 2": ["-F", "32", "-s", "8", 300], "pendrive no USB 1 da AMD": ["-F", "32", "-s", "8", 300], "pendrive no USB 1 da Intel": ["-F", "32", "-s", "8", 300]}
MUITOS = 40
DOIS_PENDRIVES = [("kernel", "pyxel> "), ("write pendrive/nota.txt lado A", "Guardado em"), ("write pendrive2/nota.txt lado B", "Guardado em"),
                  ("open pendrive/nota.txt", r"\nlado A\r"), ("open pendrive2/nota.txt", r"\nlado B\r")]
TIROU = (Monitor("device_del p1"), r"\[usb: saiu pendrive")


def gravar(p):
    """Os passos. `p` e o comeco dos caminhos: nada, ou o pendrive."""
    return [("disks", r"(.*\n)*pyxel> $"), (f"create folder {p}fotos", "Pasta criada em"), (f"criar um arquivo {p}notas.txt", "Arquivo criado em"), (f"write {p}notas.txt comprar pao", "Guardado em"),
            (f"write {p}notas.txt", r"\n  \| $"), ("ligar para a Ana", r"Ana\r\n  \| $"), ("\r", "Guardado em"), (f"open {p}notas.txt", r"\ncomprar pao\r\nligar para a Ana\r\n"),
            (f"copy um livro comprido.txt to {p}fotos", "Copiado para: .*/fotos/Um livro comprido.txt"), (f"open {p}fotos/um livro comprido.txt", r"linha 2999 do livro\r"),
            (f'rename {p}notas.txt to "{p}minhas ideias da semana.txt"', "Agora esta em"), (f"open {p}notas.txt", "Nao achei"), (f'copy "{p}minhas ideias da semana.txt" to {p}copia.txt', "Copiado"),
            (f"delete {p}fotos", "com 1 coisa dentro.*Escreva sim"), ("nao", "Nao apaguei"), (f"move {p}copia.txt to {p}fotos", "Agora esta em"), (f"delete {p}fotos/um livro comprido.txt", "Escreva sim"), ("nao", "Nao apaguei"),
            (f"delete {p}fotos/um livro comprido.txt", "Escreva sim"), ("sim", r"Apagado\."), (f"create folder {p}vazia", "criada"), (f"apagar a pasta {p}vazia", "Escreva sim"), ("sim", r"Apagado\."),
            (f"create {p}copia.txt", "Arquivo criado"), (f"create {p}copia.txt", "Ja existe"), (f"create {p}a:b?.txt", "Nao|nao"), (f"create {p}con.txt", "O Windows nao abre"), (f"create {p}nada/x.txt", "Nao achei a pasta"),
            (f"create folder {p}cheia", "criada")] + [(f"write {p}cheia/arquivo de numero {n}.txt texto {n}", "Guardado em") for n in range(MUITOS)] + [
            (f"list {p}cheia", rf"\n +{MUITOS} .*arquivo de numero"), (f"rename {p}cheia to {p}muitos", "Agora esta em"), (f"open {p}muitos/arquivo de numero 7.txt", r"\ntexto 7\r"),
            # Pastas inteiras: copiar, por uma dentro da outra, mudar de lugar e apagar
            (f"create folder {p}a", "criada"), (f"create folder {p}a/b", "criada"), (f"copy {p}muitos to {p}a/b", "Copiado para: .*/a/b/muitos"), (f"write {p}a/solto.txt oi", "Guardado"), (f"copy {p}a to {p}guardado", "Copiado"),
            (f"move {p}a/b to {p}a/b", "dentro dela mesma"), (f"copy {p}a to {p}a/b/a2", "dentro dela mesma"), (f"move {p}a/b to {p}fotos", "Agora esta em: .*/fotos/b"), (f"open {p}fotos/b/muitos/arquivo de numero 9.txt", r"\ntexto 9\r"),
            (f"list {p}a", r"\n +1 +4  solto.txt\r\n  Para"), (f"delete {p}a", "com 1 coisa dentro"), ("sim", r"Apagado\."), (f"delete {p}fotos/b/muitos", f"com {MUITOS} coisas dentro"), ("sim", r"Apagado\."), (f"open {p}a", "Nao achei")]


def confere_gravado(imagem):
    """O disco tem que estar perfeito para outro sistema, e com o que foi escrito nele."""
    r = subprocess.run(["fsck.vfat", "-n", imagem], capture_output=True, text=True)
    # O kernel esquece a contagem de blocos livres, e isso o fsck so refaz
    erros = [] if r.returncode == 0 and "differ" not in r.stdout and "eclaim" not in r.stdout else [f"fsck: {r.stdout}"]
    le = lambda nome: subprocess.run(["mtype", "-i", imagem, f"::/{nome}"], capture_output=True).stdout.replace(b"\r", b"").decode("latin-1")
    for nome, texto in [("minhas ideias da semana.txt", "comprar pao\nligar para a Ana\n"), ("fotos/copia.txt", "comprar pao\nligar para a Ana\n"), ("copia.txt", "")] + [(f"muitos/arquivo de numero {n}.txt", f"texto {n}\n") for n in range(MUITOS)] + [("guardado/solto.txt", "oi\n")] + [(f"guardado/b/muitos/arquivo de numero {n}.txt", f"texto {n}\n") for n in range(MUITOS)]:
        if le(nome) != texto:
            erros.append(f"{nome}: {le(nome)!r}")
    tudo = subprocess.run(["mdir", "-/", "-b", "-i", imagem, "::"], capture_output=True, text=True).stdout.split("\n")
    if len([a for a in tudo if a]) != 2 * MUITOS + 10:
        erros.append(f"sobrou ou faltou: {tudo}")
    return erros


def confere_inteiro(imagem, texto):
    """Nada estragado. Blocos perdidos e as copias da tabela diferentes sao o que uma queda de luz pode deixar.

    No meio de um `move` os dois nomes levam ao mesmo conteudo: o velho so sai depois que o novo esta no disco."""
    r = subprocess.run(["fsck.vfat", "-n", imagem], capture_output=True, text=True).stdout
    if os.environ.get("FSCK"):
        print(r)
    pode = r"fsck\.fat |Free cluster summary|FATs differ|\s*Reclaimed \d+ unused clusters? |Leaving filesystem|.*: \d+ files, |  Using first FAT|  Auto-setting|\s*$"
    ruim = [l for l in r.split("\n") if not re.match(pode, l)]
    meio = re.search(r'> move "([^"\r\n]+)" to "([^"\r\n]+)"\s*$', texto)
    if ruim and meio and len(par := {l.removesuffix(" and").strip() for l in ruim if l.startswith("/")}) == 2:
        de, para = ("/" + n for n in meio.groups())
        outro = next(iter(par - {de}))
        # Se o destino era uma pasta, ele entrou nela com o nome que tinha
        if de in par and outro.lower() in (para.lower(), f"{para}/{de.rsplit('/', 1)[1]}".lower()):
            resto = r"/|  share clusters\.|  Truncating (second|file) to 0 bytes\.|  File size is \d+ bytes, cluster chain length is 0 bytes\."
            a, b = (subprocess.run(["mtype", "-i", imagem, f"::{n}"], capture_output=True) for n in (de, outro))
            if a.returncode == b.returncode == 0 and a.stdout and a.stdout == b.stdout:
                ruim = [l for l in ruim if not re.match(resto, l)]
    return [f"fsck: {ruim[:20]}"] if ruim else []


class Gemeo:
    """Mexe em arquivos ao acaso e guarda como tudo deveria ficar: pastas sao dicionarios, e arquivos sao bytes."""
    NOMES = ["a", "B.txt", "b2.TXT", "notas da semana.txt", "Notas da Semana 2.txt", "notas da semana.bak", "um.dois.tres", "SEM FIM", "fotos", "Fotos de 2026", "x" * 60 + ".txt", "ab.c", "longo demais para caber em um pedaco so.md", "a to b.txt", ".oculto", "[c]+(1).txt"]

    def __init__(self, sorte, quantos, limite=1 << 20):
        self.limite, self.sorte, self.raiz, self.passos = limite, sorte, {}, [(Depressa("create folder caixa"), "Pasta criada em")]
        for _ in range(quantos):
            self.um()

    def pastas(self, d=None, caminho=()):
        d = self.raiz if d is None else d
        return [(caminho, d)] + [p for n, v in d.items() if isinstance(v, dict) for p in self.pastas(v, caminho + (n,))]

    def tudo(self):
        return [(c, d, n) for c, d in self.pastas() for n in d]

    @staticmethod
    def igual(d, nome):
        return next((n for n in d if n.lower() == nome.lower()), None)

    def pede(self, comando, certo, foi):
        self.passos.append((Depressa(comando), certo if foi else r"\n  .*(Ja existe|dentro dela mesma|Isso e uma pasta)"))
        return foi

    def tamanho(self, v):
        return sum(4096 + self.tamanho(i) for i in v.values()) if isinstance(v, dict) else len(v) + 2048

    def um(self):
        s = self.sorte
        diz = lambda *partes: '"' + "/".join(("caixa",) + sum(partes, ())) + '"'
        caminho, pasta = s.choice(self.pastas())
        nome = s.choice(self.NOMES)
        ja = self.igual(pasta, nome)
        cheio = self.tamanho(self.raiz) > self.limite
        faz_o_que = s.choice(["pasta", "escreve", "escreve", "livro", "copia", "copia", "muda", "muda", "muda", "apaga"] + ["livro", "copia"] * (4 if self.limite > 1 << 20 else 0))
        existe = self.tudo()
        if cheio and faz_o_que in ("livro", "copia"):
            faz_o_que = "apaga"
        if faz_o_que == "pasta" and len(caminho) < 5:
            if self.pede(f"create folder {diz(caminho, (nome,))}", "Pasta criada em", ja is None):
                pasta[nome] = {}
        elif faz_o_que == "escreve":
            texto = f"linha {s.randrange(10 ** 6)} " + "z" * s.choice([0, 3, 90])
            if self.pede(f"write {diz(caminho, (nome,))} {texto}", "Guardado em", not isinstance(pasta.get(ja), dict)):
                antes = pasta.get(ja, b"")
                pasta[ja or nome] = antes + b"\r\n" * bool(antes and not antes.endswith(b"\n")) + texto.strip().encode() + b"\r\n"
        elif faz_o_que == "livro":
            destino = pasta.get(ja)
            dentro = isinstance(destino, dict)
            onde, n = (destino, "Um livro comprido.txt") if dentro else (pasta, nome)
            if self.pede(f'copy "um livro comprido.txt" to {diz(caminho, (nome,))}', "Copiado para", self.igual(onde, n) is None):
                onde[n] = LIVRO.encode("latin-1")
        elif faz_o_que in ("copia", "muda") and existe:
            de, d, n = s.choice(existe)
            v = d[n]
            onde, final, novo = pasta, caminho, nome
            if isinstance(pasta.get(ja), dict):
                onde, final, novo = pasta[ja], caminho + (ja,), n
            mesma = isinstance(v, dict) and final[:len(de) + 1] == de + (n,)
            outro = self.igual(onde, novo)
            muda = faz_o_que == "muda"
            foi = not mesma and (outro is None or muda and onde is d and outro == n)
            if self.pede(f"{'move' if muda else 'copy'} {diz(de, (n,))} to {diz(caminho, (nome,))}", "Agora esta em" if muda else "Copiado para", foi):
                if muda:
                    del d[n]
                onde[novo] = v if muda else copy.deepcopy(v)
        elif faz_o_que == "apaga" and existe:
            de, d, n = s.choice(existe)
            self.passos += [(Depressa(f"delete {diz(de, (n,))}"), "Escreva sim"), (Depressa("sim"), r"Apagado\.")]
            del d[n]

    def confere(self, imagem, t):
        r = subprocess.run(["fsck.vfat", "-n", imagem], capture_output=True, text=True)
        erros = [] if r.returncode == 0 and "differ" not in r.stdout and "eclaim" not in r.stdout else [f"fsck: {r.stdout}"]
        faz("mcopy", "-s", "-n", "-i", imagem, "::/caixa", f"{t}/volta")
        def le(p):
            return {a.name: le(a) if a.is_dir() else a.read_bytes() for a in p.iterdir()}
        veio = le(Path(t, "volta"))
        def compara(a, b, onde):
            for n in sorted(a.keys() | b.keys()):
                if isinstance(a.get(n), dict) and isinstance(b.get(n), dict):
                    compara(a[n], b[n], f"{onde}/{n}")
                elif a.get(n) != b.get(n):
                    erros.append(f"{onde}/{n}: devia ser {str(a.get(n))[:80]}, e {str(b.get(n))[:80]}")
        compara(self.raiz, veio, "caixa")
        return erros


def disco_exfat(t, setor=512):
    """Um exFAT com o mesmo que o do Windows: pastas grandes, um arquivo em muitos pedacos e um com pedaco nunca escrito."""
    imagem, pasta = f"{t}/exfat.img", Path(t, "exfat")
    pasta.mkdir()
    with open(imagem, "wb") as f:
        f.truncate(96 << 20)
    # Este programa so aceita um disco, e nao um arquivo
    disco = subprocess.run(["losetup", "-b", str(setor), "-f", "--show", imagem], check=True, capture_output=True, text=True).stdout.strip()
    try:
        faz("mkfs.exfat", "-c", "4K", disco)
        faz("mount.exfat-fuse", disco, str(pasta))
        try:
            enche(pasta)
        finally:
            faz("umount", str(pasta))
    finally:
        faz("losetup", "-d", disco)
    faz("fsck.exfat", "-n", imagem)
    return imagem


def disco_de_4096(t, imagem):
    """Uma lista GPT e um FAT em que cada setor tem 4096 bytes."""
    parte = f"{t}/parte.img"
    with open(parte, "wb") as f:
        f.truncate(100 << 20)
    faz("mkfs.vfat", "-S", "4096", "-s", "1", parte)
    Path(t, "livro.txt").write_text(LIVRO, "latin-1")
    faz("mmd", "-i", parte, "::/pasta")
    faz("mcopy", "-i", parte, f"{t}/livro.txt", "::/livro.txt")
    faz("mcopy", "-i", parte, f"{t}/livro.txt", "::/pasta/Um nome bem comprido.txt")
    with open(imagem, "wb") as f:
        f.truncate(128 << 20)
    disco = subprocess.run(["losetup", "-b", "4096", "-f", "--show", imagem], check=True, capture_output=True, text=True).stdout.strip()
    try:
        faz("sgdisk", "-n", "1:256:+100M", "-t", "1:0700", disco)
    finally:
        faz("losetup", "-d", disco)
    with open(imagem, "r+b") as f:
        f.seek(256 * 4096)
        f.write(Path(parte).read_bytes())


def enche(pasta):
    (pasta / "Users/Bruno").mkdir(parents=True)
    (pasta / "Users/Bruno/Um Documento Comprido.txt").write_text(LIVRO, "latin-1")
    (pasta / "Users/Bruno/Lição de São João.txt").write_text("com acentos no nome\n")
    (pasta / "pequeno.txt").write_text("cabe no registro\n")
    (pasta / "muitos").mkdir()
    for n in range(400):
        (pasta / f"muitos/arquivo numero {n}.txt").write_text(f"sou o {n}\n")
    for n in range(0, 400, 3):
        (pasta / f"muitos/arquivo numero {n}.txt").unlink()
    # Dois que crescem juntos ficam em pedacos alternados
    with open(pasta / "partido.txt", "ab", 0) as a, open(pasta / "outro.txt", "ab", 0) as b:
        for n in range(600):
            a.write(f"pedaco {n} ".encode().ljust(4095, b".") + b"\n")
            b.write(b"x" * 4096)
            if n % 20 == 0:
                os.fsync(a.fileno())
                os.fsync(b.fileno())
    with open(pasta / "buracos.txt", "wb") as f:
        f.write(b"comeco\n")
        f.seek(3 << 20)
        f.write(b"fim depois do buraco\n")


def disco_do_windows(t, setor=512):
    """Um NTFS com pastas grandes, um arquivo em muitos pedacos, um com buracos e um comprimido."""
    imagem, pasta = f"{t}/windows.img", Path(t, "windows")
    pasta.mkdir()
    with open(imagem, "wb") as f:
        f.truncate(64 << 20)
    faz("mkntfs", "-s", str(setor), "-c", "4096", "-F", "-Q", "-p", "0", "-L", "Windows", imagem)
    faz("ntfs-3g", "-o", "compression", imagem, str(pasta))
    try:
        enche(pasta)
        (pasta / "apertada").mkdir()
        os.setxattr(pasta / "apertada", "system.ntfs_attrib_be", struct.pack(">I", 0x810))
        (pasta / "apertada/comprimido.txt").write_text("muito igual " * 20000)
    finally:
        faz("umount", str(pasta))
    return imagem


def compila_linux():
    LINUX.mkdir(parents=True, exist_ok=True)
    def compila(fonte, nome, *opcoes):
        subprocess.run(["rustc", "--edition", "2021", "-O", "--target", "x86_64-unknown-linux-musl", "-C", "linker=rust-lld", "-C", "strip=symbols",
                        *opcoes, RAIZ / f"testes/linux/{fonte}.rs", "-o", LINUX / nome], check=True)
    for fonte in (RAIZ / "testes/linux").glob("*.rs"):
        compila(fonte.stem, f"{fonte.stem}-linux", *(["-C", "panic=abort", "-C", "link-self-contained=no"] if fonte.stem in ("testa", "peca") else []))
    # Os mesmos programas, feitos para morar em um endereco fixo, onde o kernel ve a memoria de verdade
    for fonte in ("fios", "memoria", "sinais", "ola"):
        compila(fonte, f"{fonte}-fixo", "-C", "relocation-model=static")
    # Um que pede outro para o carregar, como os que usam bibliotecas: a parte que so fala da pilha vira esse pedido
    b = bytearray((LINUX / "ola-fixo").read_bytes())
    tabela, quantas = int.from_bytes(b[32:40], "little"), int.from_bytes(b[56:58], "little")
    onde = next(p for p in range(tabela, tabela + quantas * 56, 56) if b[p:p + 4] == bytes.fromhex("51e57464"))
    pedido = b"/lib/peca.so\0"
    b[onde:onde + 56] = struct.pack("<IIQQQQQQ", 3, 4, len(b), 0, 0, len(pedido), len(pedido), 1)
    (LINUX / "ola-pecas").write_bytes(b + pedido)
    (LINUX / "ola-sem-peca").write_bytes(b + pedido)


QUADROS = ("memoria quadros", r"\n  \d+ quadros livres\r\npyxel> ")
OLA_LINUX = r"Ola do Linux, soma 15\r\narg ola-linux\r\n"


def confere_linux(nome, texto):
    erros = []
    livres = re.findall(r"\n  (\d+) quadros livres", texto)
    if len(livres) != 2 or livres[0] != livres[1]:
        erros.append(f"quadros livres: {livres}")
    if "chamadas" in nome and texto.count("[Linux] chamada 9999 ") != 1:
        erros.append("aviso da chamada 9999")
    if re.search(r"\[Linux\] chamada (2|40|257|326) ", texto):
        erros.append("aviso de chamada de arquivos")
    # Estes saem com um codigo de proposito
    if "terminou com o codigo" in texto and not re.search("fios|sinais|processos|memoria", nome) or "Pyxel parado" in texto:
        erros.append("erro ao executar o programa")
    return erros


# nome: (video, [(comando ou lista de teclas, resposta[, (minimo, maximo) de segundos])], tudo que precisa aparecer)
CASOS = {
    "kernel": ("none", [("kernel", "Pyxel no comando")], SAIU + ["nenhuma; so a serial"]),
    "com tela": ("std", [("kernel", "Pyxel no comando")], SAIU + [r"\[tela\] janela aberta, 1280x800", r"[1-9]\d MB deles recuperados"]),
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
                          ("nada", "Nao conheco .nada."), ("prova memoria", "memoria certa|Pyxel parado"), ("prova memoria", "memoria certa|Pyxel parado"), ("eco fim", r"\n  fim")], SAIU),
    "teclado": ("none", [("kernel", "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    # As linhas da tela depois de limpar: o nome do sistema, o comando, e um item da lista em cada uma
    **{f"mouse {k}": ("std", [(None, "pyxel> "), ("limpar", "pyxel> $"), ("list", r"1 +pasta  EFI\r\n(.*\n)*pyxel> $"), (Mouse((60, 72 + 16 * 9 + 8, "clique")), r"^1\r\n(.*\n)*pyxel /EFI> $"), (Mouse((60, 72 + 16 * 9 + 8, "clique")), "$"), ("back", "pyxel> $"),
        ("limpar", "pyxel> $"), ("list", r"pyxel> $"), (Mouse((1000, 72 + 16 * 9 + 8, "clique")), "$"), ("eco a", r"\n  a\r"), ("limpar", "pyxel> $"), ("help", r"pyxel> $"), (Mouse((60, 72 + 16 * 11 + 8, "clique")), r"^\w+ $"), ("\r", r"\r\n(.*\n)*pyxel> $"),
        (Mouse((400, 400, "roda")), "$"), (Mouse((1270, 790, "")), "$"), ("eco fim", r"\n  fim\r")], SAIU) for k in MOUSES},
    "teclado com tela": ("std", [("kernel", "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "tempo": ("none", [("kernel", "pyxel> "), ("prova tempo", "passaram 3 segundos", (2.8, 4)), ("tempo", r"0h 00min 0[3-9],")], SAIU),
    "reiniciar": ("none", [("kernel", "pyxel> "), ("reiniciar", "Reiniciando")], SAIU),
    "janela": ("std", [("kernel", "pyxel> "), ("eco Oi {}[]|~ 0123", "Oi {}")], SAIU + ["janela aberta"]),
    "janela rolando": ("std", [("kernel", "pyxel> ")] + [("ajuda", r"Ctrl\+Z deixa .*\n")] * 6 + [("eco " + "comprida " * 20, "  comprida"), ("eco ab\x7fc", r"\n  ac")], SAIU),
    "janela limpa": ("std", [("kernel", "pyxel> "), ("limpar", "pyxel> "), ("eco nova", r"\n  nova")], SAIU),
    "janela full hd": ("1920x1080", [("kernel", "pyxel> "), ("ajuda", r"Ctrl\+Z deixa .*\n"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["1920x1080", "memoria certa"]),
    "erro na janela": ("std", [("kernel pagina", "Pyxel parado")], SAIU + ["vetor 14"]),
    "panico na janela": ("std", [("kernel panico", "Pyxel parado")], SAIU + ["panico de teste"]),
    "abre em 5 segundos": ("std", [(None, "pyxel> ")], SAIU),
    "abre sozinho": ("std", [(None, "pyxel> "), ("sobre", "No comando: o kernel"), ("oi", "Oi, Bruno"), ("kernel", "ja esta no kernel")], SAIU + ["PYXEL OS - v"]),
    "rede": ("none", [("kernel", "pyxel> "), ("rede", "Estamos na rede"), ("rede", r"IP recebido: 10\.0\.2\.15\r"), ("memoria", "MB livres")], SAIU + [r"Placa 52:54:00:12:34:56"]),
    "claude": ("std", [(None, "pyxel> "), ("claude oi", r"Pronto\.\r"), ("claude", "voce> "), ("tudo bem?", r"Pronto\.\r"), ("novo", "Conversa nova"), ("demora", "pensando"), ("\x1b", "Cancelado"),
                       ("erro", "aviso da ponte"), ("sair", "pyxel> "), ("eco fim", r"\n  fim")], SAIU),
    "sem ponte": ("none", [("kernel", "pyxel> "), ("claude oi", "Instalar agora"), ("nao", "Nao instalei(.*\n)*.*pyxel> ")], SAIU),
    "arquivos em IDE": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "arquivos em GPT, FAT32 e IDE": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "arquivos em SATA": ("none", [("kernel", "pyxel> ")] + LER + [("discos", r"Disco SATA de \d+ MB")], SAIU),
    "arquivos em GPT, FAT32 e NVMe": ("none", [("kernel", "pyxel> ")] + LER + [("discos", r"SSD NVMe de 80 MB, so para leitura\r\n +1  FAT32")], SAIU),
    "CD e particao antiga em IDE": ("none", [("kernel", "pyxel> ")] + ANTIGOS, SAIU),
    "CD e particao antiga em SATA": ("none", [("kernel", "pyxel> ")] + ANTIGOS, SAIU),
    **{f"teclado USB {k}": ("std", [(None, "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), (["e", "c", "o", "spc", "a", "c", "left", "b", "end", "d", "ret"], r"\n  abcd\r"), (["up", "ret"], r"\n  abcd\r"),
                               ("start conta 90", r"\n  1\r"), (["ctrl-c"], r"conta parado"), ("SEGURA", r"x{8}")], SAIU + [r"\[usb: teclado"]) for k in CONTROLADORES},
    "sem o timer antigo": ("none", [("kernel", "pyxel> "), ("prova tempo", "passaram 3 segundos", (2.8, 4)), ("rodar testa laco &", "rodando atras"), ("eco livre", r"\n  livre", (0, 1)), ("parar", "testa parado"),
                                    (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "teclado USB": ("none", [("kernel", "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU + [r"controlador 1b36:000d ligado", r"\[usb: teclado"]),
    "teclado USB com tela": ("std", [(None, "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), (Monitor("sendkey x 1500"), "x{20,60}$"), (["ret"], "Nao conheco")], SAIU),
    "teclado USB para um programa": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), (["ctrl-c"], r"testa parado\]"), ("rodar adivinha", "numero> "), (["ctrl-z"], "foi para tras"), ("eco fim", r"\n  fim")], SAIU),
    "pendrive": ("std", [(None, "pyxel> "), ("placas", r"no USB: pendrive QEMU USB HARDDRIVE \(USB 3.*\n(.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE + [("arquivos", "pasta  EFI")], SAIU),
    "pendrive no USB 2": ("none", [("kernel", "pyxel> "), ("placas", r"no USB: pendrive .*USB 2.*\n(.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE, SAIU),
    "abre pelo pendrive, sem mais nada": ("std", [(None, "pyxel> "), ("arquivos", "pasta  EFI"), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), ("mostra curto.txt", r"\nso isto\r"), ("rodar testa codigo7", "codigo 7")], SAIU),
    "atras de hubs": ("none", [("kernel", "pyxel> "), ("placas", r"no USB: hub.*\n(.*\n)*.*no USB: hub")] + LER_PENDRIVE + [(TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), (Monitor("device_del h2"), r"saiu hub"), (Monitor("device_del h1"), r"saiu hub"),
                      ("placas", r"virtio|rede"), ("arquivos pendrive", "Nao achei essa pasta")], SAIU),
    "por e tirar": ("std", [(None, "pyxel> "), (["a"], ""), (Monitor("device_add usb-kbd,bus=x.0,id=k"), r"\[usb: teclado"), (["e", "c", "o", "spc", "d"], "eco d"),
                            (Monitor("device_add usb-storage,bus=x.0,drive=pen1,id=p"), r"\[usb: pendrive"), (["e", "ret"], r"\n  de\r"),
                            # A primeira leitura separa memoria que fica com o kernel; dali em diante, nada pode sumir
                            ("mostra pendrive/curto.txt", r"\nso isto\r"), ("memoria", r"\d+ MB livres")] + TIRA_E_POE + [("memoria", r"\d+ MB livres"),
                            (Monitor("device_del k"), "saiu teclado"), ("prova memoria", "memoria certa|Pyxel parado"), ("eco fim", r"\n  fim")], SAIU + ["memoria certa"]),
    "tirar no meio da leitura": ("none", [("kernel", "pyxel> "), ("mostra pendrive/um livro comprido.txt", ""), (Monitor("info status"), ""), (Monitor("device_del p"), "Nao (achei|consegui)"), ("eco fim", r"\n  fim"),
                                 (["a", "ret"], "Nao conheco"), ("arquivos pendrive", "Nao achei essa pasta")], SAIU + ["saiu pendrive"]),
    "por e tirar com um programa na frente": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), (Monitor("device_add usb-kbd,bus=x.0,id=k"), r"\[usb: teclado"), (["ctrl-c"], r"testa parado\]"),
                                              ("eco fim", r"\n  fim")], SAIU),
    "dois controladores e aparelhos estranhos": ("none", [("kernel", "pyxel> "), ("placas", r"driver do Pyxel: USB 1\](.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE + [(TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "SSD NVMe": ("std", [(None, "pyxel> "), ("placas", r"disco NVMe(.*\n)*  SSD NVMe de 80 MB")] + LER_SSD * 8 + [("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "SSD NVMe que le pouco por vez": ("none", [("kernel", "pyxel> ")] + LER_SSD, SAIU),
    "SSD NVMe com pendrive": ("none", [("kernel", "pyxel> "), ("placas", r"  SSD NVMe de 80 MB\r\n  SSD NVMe de 80 MB\r\n  pendrive de 80 MB\r\npyxel")] + LER_SSD + LER_PENDRIVE, SAIU),
    "abre pelo SSD, sem mais nada": ("std", [(None, "pyxel> "), ("arquivos", "pasta  EFI"), ("mostra curto.txt", r"\nso isto\r"), ("rodar testa codigo7", "codigo 7"), ("reiniciar", "Reiniciando")], SAIU),
    "discos estragados": ("none", [("kernel", "pyxel> ")] + [(f"{c} ssd{n}/{a}", r"\n(.*\n)*pyxel> $") for n in range(1, ESTRAGOS + 1) for c, a in (("arquivos", ""), ("mostra", "um livro comprido.txt"), ("arquivos", "efi/boot"))]
                          + [("mostra curto.txt", r"\nso isto\r"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    # Quatro vezes, porque a memoria do arquivo tem que voltar
    "programa enorme": ("none", [("kernel", "pyxel> "), ("memoria", r"\d+ MB livres")] + [("rodar enorme codigo7", "codigo 7")] * 4 + [("memoria", r"\d+ MB livres"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    **{f"gravar em {k}": ("none", [("kernel", "pyxel> ")] + gravar("pendrive/" if "pendrive" in k else "") + [("create EFI/x.txt", "Nela eu nao mexo"), ("delete curto.txt", "so leio|protegido"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]) for k in GRAVA},
    **{f"gravar ao acaso em {k}": ("none", [("kernel", "pyxel> ")], SAIU + ["memoria certa"]) for k in ("FAT12", "FAT16", "FAT32", "pendrive")},
    # Sem parar quando enche: o que foi guardado tem que continuar perfeito
    "gravar ate encher em FAT12": ("none", [("kernel", "pyxel> ")], SAIU + ["memoria certa", "espaco|cheio"]),
    # O computador some no meio de uma gravacao. Pode sobrar espaco perdido, e nunca um arquivo estragado.
    **{f"gravar e acabar a luz em {k}": ("none", [("kernel", "pyxel> ")], SAIU) for k in ("FAT12", "FAT32")},
    "gravar sem lugar": ("none", [("kernel", "pyxel> "), ("create nada.txt", "Nao ha onde gravar"), ("create folder nada", "Nao ha onde gravar"), ("delete EFI", "Nela eu nao mexo"), ("write curto.txt mais", "so leio|emprestada")], SAIU),
    "tirar o pendrive ao apagar": ("none", DOIS_PENDRIVES + [("delete pendrive/nota.txt", r"sim ou nao\? "), TIROU, ("sim", "O disco ou o arquivo mudou"), ("open pendrive/nota.txt", r"\nlado B\r")], SAIU),
    "tirar o pendrive ao escrever": ("none", DOIS_PENDRIVES + [("write pendrive/nota.txt", r"\n  \| $"), TIROU, ("mais uma", r"\n  \| $"), ("\r", "O disco ou o arquivo mudou"), ("open pendrive/nota.txt", r"\nlado B\r")], SAIU),
    "numero entre aspas": ("none", [("kernel", "pyxel> "), ("create folder caixa", "Pasta criada"), ("open caixa", "Pasta vazia"), ("write 0.txt outro", "Guardado"), ('write "1" nome', "Guardado"),
        ("list", r"\n +1 +\d+  0.txt\r\n +2 +\d+  1\r"), ('write "1" literal', "Guardado em /caixa/1"), ("write 1 numero", "Guardado em /caixa/0.txt"),
        ('open "1"', r"\nnome\r\nliteral\r\npyxel"), ("open 1", r"\noutro\r\nnumero\r\npyxel"), ('copy "1" to copia.txt', "Copiado"), ("open copia.txt", r"\nnome\r\nliteral\r"),
        ("rename '1' to novo.txt", "Agora esta em"), ("open novo.txt", r"\nnome\r\nliteral\r"), ('rename novo.txt to "1"', "Agora esta em"), ('delete "1"', r"Apagar o arquivo /caixa/1 para sempre"), ("sim", "Apagado"),
        ('open "1"', "Nao achei"), ('write "1 coisa.txt" comeco', "Guardado"), ("list", r"\n +1 +\d+  0.txt\r"), ("write 1 coisa.txt fim", "Guardado em /caixa/1 coisa.txt"),
        ('open "1 coisa.txt"', r"\ncomeco\r\nfim\r\npyxel"), ("open 0.txt", r"\noutro\r\nnumero\r\npyxel")], SAIU),
    # Um clique em uma opcao responde: a 1 do comeco, e a 0, que volta
    "mouse nas opcoes": ("std", [(None, "pyxel> $"), (Mouse((100, 72 + 16 * 10 + 8, "clique")), r"MEUS ARQUIVOS(.*\n)*.*numero> $"), (Mouse((100, 72 + 16 * 9 + 8, "clique")), r"^0\r\n(.*\n)*.*O que voce quer(.*\n)*pyxel> $"),
        # A seta sai de cima do texto antes da foto
        (Mouse((1200, 300, "")), "")], SAIU),
    # Tudo por numeros, como uma pessoa que nao sabe nenhum comando
    "casa passo a passo": ("std", [(None, r"O que voce quer fazer(.*\n)*.* 7  Desligar(.*\n)*pyxel> $"), ("1", r"MEUS ARQUIVOS(.*\n)*.* 0  Voltar(.*\n)*.*numero> $"),
        ("2", r"PRIMEIRA VEZ(.*\n)*.*numero> $"), ("1", r"Pronto!(.*\n)*.*continuar> $"), ("\r", "Nome> $"), ("a/b", "nao serve(.*\n)*.*Nome> $"), ("compras", r"Em qual pasta guardo compras.txt(.*\n)*.*numero> $"),
        ("2", "Nome> $"), ("trabalho", r"  \| $"), ("pao", r"  \| $"), ("0 leite", r"  \| $"), ("\r", r"Guardado em /eu/trabalho/compras.txt(.*\n)*.*continuar> $"), ("\r", r"MEUS ARQUIVOS(.*\n)*.*numero> $"),
        ("77", "Nao entendi(.*\n)*.*numero> $"), ("ver meus", r" 1  compras.txt +em /eu/trabalho(.*\n)*.*numero> $"), ("1", r"Esta em /eu/trabalho(.*\n)*.*numero> $"), ("1", r"\npao\r\n0 leite\r\n(.*\n)*.*continuar> $"), ("\r", "numero> $"),
        ("5", "Nome> $"), ("lista", r"Agora esta em: /eu/trabalho/lista.txt(.*\n)*.*continuar> $"), ("\r", r"  lista.txt\r(.*\n)*.*numero> $"), ("3", r"Para onde(.*\n)*.*numero> $"), ("1", r"Copiado para: /eu/lista.txt(.*\n)*.*continuar> $"), ("\r", "numero> $"),
        ("4", r"Para onde(.*\n)*.*numero> $"), ("1", r"Ja existe(.*\n)*.*continuar> $"), ("\r", "numero> $"), ("6", r"sim ou nao\? $"), ("nao", r"Nao apaguei(.*\n)*.*continuar> $"), ("\r", "numero> $"), ("6", r"sim ou nao\? $"), ("sim", r"Apagado(.*\n)*.*continuar> $"),
        ("\r", r" 1  lista.txt +em /eu\r\n(.*\n)*.*numero> $"), ("0", "numero> $"), ("0", r"O que voce quer(.*\n)*pyxel> $"),
        ("5", r"ESTE COMPUTADOR(.*\n)*.*numero> $"), ("3", r"MB livres(.*\n)*.*continuar> $"), ("menu", r"O que voce quer(.*\n)*pyxel> $"),
        ("2", r"PROGRAMAS(.*\n)*.*numero> $"), ("1", r" 1  ola(.*\n)*.*numero> $"), ("1", "numero> $"), ("2", r"a ele\?> $"), ("Ana", r"Ola(.*\n)*.*continuar> $"), ("\r", "numero> $"), ("conta", "numero> $"), ("3", r"continuar> $"), ("\r", "numero> $"), ("0", r"abertos \(1\)(.*\n)*.*numero> $"),
        ("3", r"conta parado(.*\n)*.*continuar> $"), ("\r", r"abertos \(0\)(.*\n)*.*numero> $"), ("\x03", r"O que voce quer(.*\n)*pyxel> $"),
        # Desistir no meio de uma nota nao guarda nada, e um comando direto continua valendo
        ("1", "numero> $"), ("2", "Nome> $"), ("outra", "numero> $"), ("1", r"  \| $"), ("rascunho", r"  \| $"), ("\x03", r"Nada foi guardado(.*\n)*pyxel> $"), ("open eu/outra.txt", "Nao achei"), ("eco 5", r"\n  5\r"), ("5", "Nao conheco"), ("\r", r"O que voce quer(.*\n)*pyxel> $"),
        ("3", r"FALAR COM O CLAUDE(.*\n)*.* 2  Instalar o Claude Code\r(.*\n)*.*numero> $"), ("2", r"uns 160 MB(.*\n)*.*pelo menos 2 GB(.*\n)*.*continuar> $"), ("\r", r"FALAR COM O CLAUDE(.*\n)*.*numero> $"), ("1", "Voce> $"), ("0", "numero> $"), ("0", r"O que voce quer(.*\n)*pyxel> $"),
        ("7", "numero> $"), ("0", r"O que voce quer(.*\n)*pyxel> $")], SAIU),
    "casa e programas": ("none", [("kernel", "pyxel> "), ("casa", r"eu +o que e seu.*falta\)(.*\n)*.*sim ou nao\? $"), ("nao", "Nao criei"), ("casa", r"sim ou nao\? $"), ("sim", "Casa pronta"),
        ("casa", r"\n +1  eu  (.*\n) +2  programas (.*\n) +3  dados (.*\n) +4  pyxel .*\r\npyxel> $"), ("delete eu", "fica onde esta"), ("rename dados to outra", "fica onde esta"), ("delete pyxel", "fica onde esta"),
        # O arquivo primeiro, e a pasta so se fizer falta
        ("create folder eu/trabalho", "Pasta criada"), ("create folder eu/escola", "Pasta criada"), ("write eu/trabalho/notas.txt do trabalho", "Guardado"), ("write eu/trabalho/ideia.txt so uma", "Guardado"),
        ("open ideia.txt", r"Esta em /eu/trabalho\r\n(.*\n)*.*so uma"), ("open ideia", "so uma"), ("ideia.txt", "so uma"), ("write eu/escola/notas.txt da escola", "Guardado"),
        ("open notas.txt", r"Ha mais de um(.*\n)*.* 2  notas.txt  em  /eu/"), ("open notas.txt em trabalho", r"\ndo trabalho\r"), ("open notas.txt em escola", r"\nda escola\r"),
        ("delete notas.txt", "Nao achei esse arquivo"), ("delete notas.txt em escola", r"/eu/escola/notas.txt para sempre(.*\n)*.*sim ou nao\? $"), ("sim", "Apagado"), ("open notas.txt", r"\ndo trabalho\r"),
        # Quem mora fora de `programas` nao tem dados, nem com o nome de outro
        ("rodar testa arquivos", "arquivos certos"), ("open dados/testa/um.txt", r"\noutro\r"), ("copy programas/testa to eu/testa", "Copiado"), ("start eu/testa sem disco", r"\n  sem disco\r"),
        # Um programa em pasta, com a ficha
        ("create folder programas/meu", "Pasta criada"), ("copy programas/testa to programas/meu/programa", "Copiado"), ("write programas/meu/ficha.txt para = pyxel", "Guardado"),
        ("programs", r"meu  \(do disco\)"), ("start meu arquivos", "arquivos certos"), ("open dados/meu/um.txt", r"\noutro\r"), ("start programas/meu codigo7", "codigo 7"),
        ("download https://10.0.2.2/x to programas", "nao entra direto")], SAIU),
    "falha ao sincronizar o pendrive": ("none", [("kernel", "pyxel> "), ("write origem.txt salvo", "Guardado em"), ("write pendrive/novo.txt teste", "O disco nao aceitou a gravacao"),
        ("move origem.txt to pendrive", "O disco nao aceitou a gravacao"), ("open origem.txt", r"\nsalvo\r")], SAIU),
    **{f"exFAT em {k}": ("none", [("kernel", "pyxel> "), ("disks", r"\d  exFAT"), ("open pequeno.txt", r"\ncabe no registro\r"), ("open Users/Bruno/um documento comprido.txt", r"linha 2999 do livro\r\nfim do livr\?\r"),
        ("list muitos", r"\n +266 .*arquivo numero"), ("open muitos/arquivo numero 398.txt", r"\nsou o 398\r"), ("open muitos/arquivo numero 399.txt", "Nao achei"), ("info partido.txt", r"2457600 bytes(.*\n)*.*com 600 linhas"), ("info buracos.txt", "3145749 bytes"), ("disks", r"\n +(\d)  FAT16"), ("copy partido.txt to @:partido.txt", "Copiado"), ("copy buracos.txt to @:buracos.txt", "Copiado"), ("copy Users to @:Users", "Copiado"), ("move muitos to @:mudou", "so leio"), ("copy muitos to @:muitos", "Copiado"), ("delete pequeno.txt", "so leio"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]) for k in ("pendrive", "NVMe", "pendrive de setor 4096")},
    "discos exFAT estragados": ("none", [("kernel", "pyxel> "), ("disks", r"(.*\n)*pyxel> $")] + [(c.format(n), r"\n(.*\n)*pyxel> $") for n in range(2, ESTRAGADOS + 2) for c in ("list {}:", "list {}:/muitos", "info {}:/partido.txt", "info {}:/Users/Bruno/um documento comprido.txt")]
        + [("list 1:", "pasta  EFI"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    **{f"disco do Windows em {k}": ("none", [("kernel", "pyxel> "), ("disks", r"NTFS, do Windows"), ("open pequeno.txt", r"\ncabe no registro\r"), ("open Users/Bruno/um documento comprido.txt", r"linha 2999 do livro\r\nfim do livr\?\r"),
        ("list muitos", r"\n +266 .*arquivo numero"), ("open muitos/arquivo numero 398.txt", r"\nsou o 398\r"), ("open muitos/arquivo numero 399.txt", "Nao achei"), ("info partido.txt", r"2457600 bytes(.*\n)*.*com 600 linhas"), ("info buracos.txt", "3145749 bytes"), ("disks", r"\n +(\d)  FAT16"), ("copy partido.txt to @:partido.txt", "Copiado"), ("copy buracos.txt to @:buracos.txt", "Copiado"), ("copy Users to @:Users", "Copiado"), ("move muitos to @:mudou", "so leio"), ("copy muitos to @:muitos", "Copiado"),
        ("open apertada/comprimido.txt", "Nao consegui"), ("delete pequeno.txt", "so leio"), *[(Depressa("find documento\reco letra por letra"), r"\n  letra por letra\r")] * 4, ("find documento", r"Um Documento(.*\n)*.*pyxel> $"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]) for k in ("NVMe", "SATA", "NVMe de setor 4096")},
    "discos do Windows estragados": ("none", [("kernel", "pyxel> "), ("disks", r"(.*\n)*pyxel> $")] + [(c.format(n), r"\n(.*\n)*pyxel> $") for n in range(2, ESTRAGADOS + 2) for c in ("list {}:", "list {}:/muitos", "info {}:/partido.txt", "info {}:/Users/Bruno/um documento comprido.txt")]
        + [("list 1:", "pasta  EFI"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "terminal simples": ("std", [(None, "pyxel> "),
        ("open programas", r"testa\r(.*\n)*pyxel /programas> "), ("1", "nao e um programa|Diga|tudo|Uso|pyxel /programas> "), ("back", r"pasta  programas(.*\n)*pyxel> "), ("back", "Voce ja esta no comeco"),
        ('start "ola" Fulano', "Ola, Fulano!"), ("START ola", "Ola, Bruno!"), ("quero abrir o programa ola", "Ola, Bruno!"), ("ola", "Ola, Bruno!"), ("por favor mostra o arquivo curto.txt", "so isto"),
        ("programs", r"\n +1  ola\r"), ("1", "Ola, Bruno!"), ("strat ola", r"Voce quis dizer isto(.*\n)*pyxel> start ola$"), ("", ""), ("\r", "Ola, Bruno!"), ("start olla", r"pyxel> start ola$"), ("\x1b", ""), ("eco limpo", r"\n  limpo\r"),
        ("start conta 90 &", "com o numero 1"), ("start conta 90 &", "com o numero 2"), ("start adivinha", "numero> "), (["ctrl-z"], "foi para tras, com o numero 3"),
        ("close conta", "Ha mais de um"), ("close 2", r"\[2 conta parado\]"), ("close conta", r"\[1 conta parado\]"), ("running", r"\n +3  adivinha"), ("3", "numero> "), ("\x03", r"adivinha parado"), ("close", "Nenhum programa aberto"),
        ("start conta 90 &", "com o numero 1"), ("close all", r"\[1 conta parado\]"),
        ("find CURTO", r"1  curto.txt"), ("1", "so isto"), ("info curto.txt", "Tamanho:  8 bytes"), ("start curto.txt", "nao e um programa"), ("help open", "Tambem atende por: open, abrir"),
        ("date", r"\d\d/\d\d/20\d\d, "), ("history", r"  open programas"), ("oi", "Oi, Bruno"), ("hardware", "Red Hat, do QEMU"), ("open claude", "voce> "), ("sair", "pyxel> "), ("eco fim", r"\n  fim")], SAIU),
    "teclas do terminal": ("std", [(None, "pyxel> "), (["e", "c", "o", "spc", "a", "c", "left", "b", "end", "d", "home", "delete", "e", "ret"], r"\n  abcd\r"), (["up", "backspace", "x", "ret"], r"\n  abcx\r"),
        (["up", "up", "down", "ret"], r"\n  abcx\r"), ("eco dois\x1b[D\x1b[D\x1b[3~", r"\n  dos\r"), (["s", "t", "a", "r", "tab", "a", "d", "i", "tab", "ret"], "numero> "), ("\x03", "adivinha parado"),
        (["o", "p", "e", "n", "spc", "c", "u", "tab", "ret"], "so isto"), (["r", "e", "tab"], r"rede.*restart(.*\n)*pyxel> re$"), (["esc"], ""), ("ajuda", r"Ctrl\+Z deixa .*\n"), ("ajuda", r"Ctrl\+Z deixa .*\n"), (["pgup", "pgup", "pgdn"], ""), ("eco fim", r"\n  fim")], SAIU),
    "drivers de outros sistemas": ("none", [("kernel", "pyxel> "), ("drivers", r"virtio, para 1af4:1000(.*\n)*  Drivers de outros sistemas(.*\n)*.*drivers/rede.ko"),
        ("drivers drivers/rede.ko", r"Driver do Linux: rede_boa\r\n  Placa de rede de teste(.*\n)*.*Linux 6.17.0(.*\n)*.*1 aparelhos USB(.*\n)*.*2 modelos(.*\n)*.*1af4:1000 rede\r\n  Nao precisa dele"),
        ("open drivers/classe.ko", r"3 modelos(.*\n)*.*1af4:1000 rede"),
        ("open drivers/disco.sys", r"Driver do Windows: disco\r\n  Driver de disco de teste(.*\n)*.*64 bits"), ("info drivers/rede.inf", r"Driver do Windows: rede.inf(.*\n)*.*Feito por: Fabrica de Teste(.*\n)*.*Atende 2 modelos(.*\n)*.*Uma delas"),
        ("open drivers/velho.vxd", "Windows 95 e 98: velho"), ("open drivers/Placa.kext", r"Driver do Mac: com.teste.placa(.*\n)*.*Atende 2 modelos(.*\n)*.*Nenhuma delas"), ("info drivers/binario", "Driver do Mac"),
        ("open drivers/x.ko.zst", "Esta comprimido"), ("open drivers/programa.exe", "um programa do Windows"), ("start drivers/programa.exe", "nao e um programa do Pyxel"), ("open drivers/foto.png", "imagem PNG")]
        + [(f"info drivers/ruim{n}.{f}", r"Tamanho(.*\n)+pyxel> ") for n in range(RUINS) for f in ("ko", "sys", "inf", "bin")] + [("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "discos antigos estragados": ("none", [("kernel", "pyxel> "), ("disks", r"(.*\n)+pyxel> $")] + [(f"{c} {n}:", r"\n(.*\n)*pyxel> $") for n in range(2, ESTRAGADOS + 2) for c in ("list", "find a")]
                          + [(f"info {n}:/velho/antigo.txt", r"\n(.*\n)*pyxel> $") for n in range(2, ESTRAGADOS + 2)]
                          + [(f"{c}", r"\n(.*\n)*pyxel> $") for n in range(2, ESTRAGADOS + 2) for c in (f"write {n}:/novo.txt oi", f"create folder {n}:/velho/pasta", f"write {n}:/velho/antigo.txt mais", f"rename {n}:/novo.txt to {n}:/velho/outro.txt")]
                          + [("list 1:", "pasta  EFI"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "teclas ao acaso": ("std", [(None, "pyxel> "), ("ACASO", ""), ("\x1b", ""), ("close all", r"parado|Nenhum"), ("open /", r"pyxel> $"), ("prova memoria", "memoria certa|Pyxel parado"), ("eco fim", r"\n  fim\r")], SAIU + ["memoria certa"]),
    "teclas e mouse ao acaso": ("std", [(None, "pyxel> "), ("ACASO", ""), ("\x1b", ""), ("close all", r"parado|Nenhum"), ("open /", r"pyxel> $"), (Mouse((1270, 790, "")), "$"), ("prova memoria", "memoria certa|Pyxel parado"), ("eco fim", r"\n  fim\r")], SAIU + ["memoria certa"]),
    "segurar u fica na UEFI": ("std", [(None, "")], []),
    "arquivos": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "arquivos em GPT e FAT32": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    # A particao de ligar vem antes no disco, mas o que a pessoa cria vai para a outra
    "arquivos em GPT separados": ("none", [("kernel", "pyxel> "), ("create folder nova", "Pasta criada"), ("write nova/nota.txt comprar pao", "Guardado"), ("open nova/nota.txt", r"\ncomprar pao\r"),
        ("arquivos 1:", r"pasta  nova(.*\n)*.*pyxel> $"), ("open 1:nova/nota.txt", r"\ncomprar pao\r"), ("open 2:nova/nota.txt", "Nao achei"), ("arquivos 2:", "pasta  EFI"), ("delete EFI", "Nela eu nao mexo")], SAIU),
    "programas": ("std", [(None, "pyxel> "), ("programas", r"testa  \(do disco\)"), ("rodar ola", "Ola, Bruno!(.*\\n)*pyxel> "), ("rodar ola Fulano de Tal", "Ola, Fulano de Tal!"),
                          ("rodar", "Diga qual"), ("rodar nada", "Nao achei .nada"), ("rodar adivinha", "numero> "), ("abc", "nao e um numero(.*\\n)*.*numero> "), ("0", "E maior que 0"),
                          ("101", "E menor que 101"), ("\x03", r"adivinha parado\](.*\n)*pyxel> "), ("eco fim", r"\n  fim")], SAIU),
    "programa Linux com tela": ("std", [(None, "pyxel> "), ("programas", r"ola-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start ola-linux", r"^start ola-linux\r\n" + OLA_LINUX + "pyxel> $"),
        ('start ola-linux um "dois tres" 4', r'^start ola-linux um "dois tres" 4\r\n' + OLA_LINUX + r"arg um\r\narg dois tres\r\narg 4\r\npyxel> $"),
        QUADROS], SAIU),
    "programas Linux juntos": ("none", [("kernel", "pyxel> "), ("programas", r"ola-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start testa laco &", "com o numero 1"),
        (Depressa("start ola-linux um &\rstart ola-linux dois &"), r"(\[\d ola-linux terminou\][\s\S]*){2}"),
        ("start testa-linux a &", "com o numero 2"), ("start testa-linux b &", "com o numero 3"),
        ("", r"(\[\d testa-linux terminou\][\s\S]*){2}"), ("parar 1", "testa parado"), ("abertos", "Nenhum programa"), QUADROS],
        SAIU + [r"\[2 ola-linux\] arg um", r"\[3 ola-linux\] arg dois", r"\[2 testa-linux\] FS A certo", r"\[3 testa-linux\] FS B certo"]),
    "programa Linux arquivos": ("none", [("kernel", "pyxel> "), ("casa", r"sim ou nao\? $"), ("sim", "Casa pronta"),
        ("write eu/segredo.txt reservado", "Guardado"), ("programas", r"arquivos-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start arquivos-linux", r"arquivos do Linux certos\r\npyxel> "),
        ("start arquivos-linux data", r"\ndata guardada\r\npyxel> "), ("start arquivos-linux lembra", r"\ndata lembrada\r\npyxel> "),
        ("open eu/segredo.txt", r"\nreservado\r\npyxel> "), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "programa Linux guarda ao sair": ("none", [("kernel", "pyxel> "), ("casa", r"sim ou nao\? $"), ("sim", "Casa pronta"),
        ("copy programas/arquivos-linux to eu", "Copiado"), ("programas", r"arquivos-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start arquivos-linux guarda primeiro", "pyxel> "), ("open dados/arquivos-linux/recado.txt", r"\nprimeiro\r"),
        ("start arquivos-linux le", r"\nprimeiro\r\npyxel> "), ("start eu/arquivos-linux vazio", r"\nraiz vazia\r\npyxel> "),
        ("start arquivos-linux espera", "esperando Ctrl"), ("\x03", r"arquivos-linux parado\]\r\npyxel> "),
        ("open dados/arquivos-linux/recado.txt", r"\nespera\r"), ("start arquivos-linux le", r"\nespera\r\npyxel> "),
        ("start arquivos-linux falha", r"instrucao invalida(.*\n)*.*parado; o kernel continua"),
        ("open dados/arquivos-linux/recado.txt", r"\nfalha\r"), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "programa Linux duas aberturas": ("none", [("kernel", "pyxel> "), ("programas", r"arquivos-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start arquivos-linux espera &", "esperando Ctrl"), ("start arquivos-linux le", r"\nespera\r\npyxel> "),
        ("start arquivos-linux guarda segundo", "pyxel> "), ("parar 1", "arquivos-linux parado"),
        ("open dados/arquivos-linux/recado.txt", r"\nsegundo\r"), QUADROS], SAIU),
    "programa Linux chamadas": ("none", [("kernel", "pyxel> "), ("programas", r"ola-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start testa-linux", r"Linux conferido\r\npyxel> "),
        *[(f"start testa-linux {modo}", r"falha de pagina: .*e dele, mas(.*\n)*.*parado; o kernel continua") for modo in ("nenhum", "ro")],
        ("start testa-linux int", "instrucao invalida"), RODA("syscall", "instrucao invalida"), ("start ola", "Ola, Bruno!"),
        QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "programa Linux fios": ("none", [("kernel", "pyxel> "), ("programas", r"fios-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start fios-linux", r"conta certa\r\nconversa certa\r\nmemoria certa\r\nfios do Linux certos\r\npyxel> $"),
        ("start fios-linux sai", r"terminou com o codigo 7\](.*\n)*pyxel> $"), ("start fios-linux erra", r"mexeu em 0x8, que nao e dele(.*\n)*.*o kernel continua\]\r\npyxel> $"),
        ("start fios-linux aborta", r"terminou com o codigo 134\](.*\n)*pyxel> $"), ("start fios-linux espera", "fios trabalhando"), ("\x03", r"fios-linux parado\]\r\npyxel> $"),
        ("start fios-linux um &", "fios trabalhando"), ("start fios-linux dois &", "2 fios-linux. fios trabalhando"), ("abertos", r" 1  fios-linux .*\r\n +2  fios-linux .*\r\npyxel> $"),
        ("start ola", "Ola, Bruno!"), ("close all", r"2 fios-linux parado"), ("abertos", "Nenhum programa"), QUADROS], SAIU),
    "programa Linux sinais": ("none", [("kernel", "pyxel> "), ("programas", r"sinais-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start sinais-linux", r"mascara certa\r\nsono interrompido certo\r\nsinais do Linux certos\r\npyxel> $"),
        ("start sinais-linux fios", r"sono dos outros fios certo\r\npyxel> $"),
        ("start sinais-linux educado", "aperte Ctrl.C"), ("\x03", r"recebi o Ctrl.C e guardei tudo\r\npyxel> $"),
        ("start sinais-linux teimoso", "nao saio"), ("\x03", "nem assim"), ("\x03", r"sinais-linux parado\]\r\npyxel> $"),
        ("start sinais-linux estoura", r"has overflowed its stack(.*\n)*.*codigo 134\](.*\n)*pyxel> $"), ("start sinais-linux termina", r"codigo 143\](.*\n)*pyxel> $"),
        ("start sinais-linux lixo", r"sinais-linux (parado; o kernel continua|terminou com o codigo 139)\]\r\npyxel> $"), ("start ola", "Ola, Bruno!"), QUADROS], SAIU),
    # O kernel guarda para reusar a memoria que ja pegou: uma rodada antes de medir
    "programa Linux processos": ("none", [("kernel", "pyxel> "), ("programas", r"processos-linux  \(Linux\)(.*\n)*pyxel> "), ("start processos-linux", r"processos do Linux certos\r\npyxel> $"), QUADROS,
        ("start processos-linux", r"outros programas certos\r\nrecusas e roteiro certos\r\nconversa certa\r\ncopia certa\r\ncrescer certo\r\nesperas certas\r\nprocessos do Linux certos\r\npyxel> $"),
        ("start processos-linux espera", "esperando o filho"), ("\x03", r"processos-linux parado\]\r\npyxel> $"), ("abertos", "Nenhum programa"),
        ("start processos-linux larga", r"saio antes do filho\r\npyxel> $"), ("abertos", "Nenhum programa"),
        ("start processos-linux cru", "letra por letra"), (Depressa("a\x03\x1bq"), r"vieram \[97, 3, 27, 113\]\r\npyxel> $"),
        ("start ola", "Ola, Bruno!"), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    # Um shell de verdade, com os comandos dele. `ls` e os outros sao o mesmo arquivo, com outro nome.
    "programa Linux shell": ("none", [("kernel", "pyxel> "), ("start busybox sh -c 'for i in 3 1 2; do echo n$i; done | sort | tr n x'", r"\nx1\r\nx2\r\nx3\r\npyxel> $"), QUADROS,
        ("start busybox sh -c 'echo oi > /tmp/a; cat /tmp/a; wc -c < /tmp/a; rm /tmp/a; ls /tmp; echo fim $?'", r"\noi\r\n3\r\nfim 0\r\npyxel> $"),
        ("start busybox sh -c 'f=$(mktemp); seq 40 > $f; tail -n 1 $f; grep -c 1 $f; rm $f; id -un; nada; echo $?'", r"\n40\r\n13\r\npessoa\r\n.*nada: not found\r\n127\r\npyxel> $"),
        ("start busybox sh -c 'seq 3 > /tmp/a; seq 4 | diff /tmp/a /dev/stdin; echo certo > /dev/stderr; cat /dev/fd/0 < /tmp/a'", r"\n\+4\r\ncerto\r\n1\r\n2\r\n3\r\npyxel> $"),
        # Um programa com pecas, aberto por outro que nao tem as pecas dele
        ("start busybox sh -c '/bin/ola-pecas um'", r"\na peca abre\r\nOla do Linux, soma 15\r\narg /bin/ola-pecas\r\narg um\r\npyxel> $"),
        ("start busybox sh", r"\$ .*$"), ("cd /tmp", r"/tmp \$ .*$"), ("echo vai && sleep 60", r"\nvai\r"), ("\x03", r"/tmp \$ .*$"), ("exit 0", r"pyxel> $"),
        ("start ola", "Ola, Bruno!"), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "prova do pacote e do QR": ("none", [("kernel", "pyxel> "), QUADROS, ("test pacote", "pacote certo, com 1968 estragos"), ("test qr", "QR code certo"), QUADROS,
        ("instalar", "so sei instalar o Claude Code"), ("install claude", "pelo menos 2 GB"), QUADROS, ("test ram", "disco na memoria certo"), ("disks", "na memoria")], SAIU),
    "programa Linux rede": ("none", [("kernel", "pyxel> "), ("start rede-linux", r"rede do Linux certa\r\npyxel> $"), QUADROS,
        ("start rede-linux", r"^start rede-linux\r\nquatro conversas certas\r\nprazos e avisos certos\r\ncartas e vizinhos certos\r\nrede do Linux certa\r\npyxel> $"), QUADROS,
        (Depressa("start rede-linux &\rstart rede-linux\r"), r"(rede do Linux certa[\s\S]*){2}"), ("eco os dois", r"\n  os dois\r"), ("abertos", "Nenhum programa"), ("start ola", "Ola, Bruno!"), ("prova memoria", "memoria certa")], SAIU),
    "programa Linux na internet": ("none", [("kernel", "pyxel> "), ("start rede-linux fora @ECO", r"nameserver 10\.0\.2\.3\r\ntres conversas la fora certas\r\npyxel> $", (0, 60)), QUADROS,
        ("start rede-linux nome pyxel.teste", r"pyxel.teste fica em \[10\.0\.2\.2\]\r\npyxel> $"), ("start rede-linux nome nada.teste", r"nao achei: .*\r\npyxel> $"),
        ("start rede-linux fora @ECO", r"tres conversas la fora certas\r\npyxel> $", (0, 60)), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "programa Linux memoria": ("none", [("kernel", "pyxel> "), ("start memoria-linux", r"memoria do Linux certa\r\npyxel> $"), QUADROS,
        ("start memoria-linux", r"reserva enorme certa\r\nreserva aos poucos certa\r\ncodigo na hora certo\r\nmudanca certa\r\nfios e filho certos\r\nmemoria do Linux certa\r\npyxel> $"),
        ("start memoria-linux pilha", r"desceu 6000\r\npyxel> $"), ("start memoria-linux gasta", r"gastando\r\n(.*\n)*.*a memoria do computador acabou(.*\n)*.*pyxel> $"),
        ("start ola", "Ola, Bruno!"), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "programa Linux endereco fixo": ("none", [("kernel", "pyxel> "), ("start fios-fixo", r"fios do Linux certos\r\npyxel> $"), QUADROS,
        ("start memoria-fixo", r"memoria do Linux certa\r\npyxel> $"), ("start sinais-fixo", r"sinais do Linux certos\r\npyxel> $"), ("start memoria-fixo pilha", r"desceu 6000\r\npyxel> $"),
        ("start ola-pecas um", r"\na peca abre\r\nOla do Linux, soma 15\r\narg ola-pecas\r\narg um\r\npyxel> $"), ("start ola-sem-peca", "Falta uma peca deste programa.*programas/ola-sem-peca/lib/peca.so"),
        ("start fios-fixo &", r"numero 1\](.*\n)*.*1 fios-fixo terminou"), ("start ola", "Ola, Bruno!"), QUADROS, ("prova memoria", "memoria certa")], SAIU),
    "programa Linux desenha na tela": ("std", [(None, "pyxel> "), ("start tela-linux", "aperte enter"), ("x", r"tela do Linux certa\r\n.*pyxel> $"), QUADROS,
        ("start tela-linux", "aperte enter"), ("x", r"tela do Linux certa\r\n.*pyxel> $"), ("start ola", "Ola, Bruno!"), QUADROS, ("limpar", "pyxel> ")], SAIU),
    "programa Linux Ctrl+C": ("none", [("kernel", "pyxel> "), ("programas", r"ola-linux  \(Linux\)(.*\n)*pyxel> "), QUADROS,
        ("start testa-linux laco", "no laco"), ("\x03", r"testa-linux parado\]\r\npyxel> "),
        ("start testa-linux teclado", "teclado> "), ("\x03", r"testa-linux parado\]\r\npyxel> "),
        ("start testa-linux teclado", "teclado> "), ("abx\x7fc", r"abx\x08 \x08c\r\nabc\r\npyxel> "), QUADROS], SAIU),
    # O NMI tem pilha propria: ele pode chegar com a do programa ainda no lugar
    "aviso urgente em um programa": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), (Monitor("nmi"), r"\(vetor 2, (.*\n)*Pyxel parado")], SAIU),
    "programa certo": ("none", [("kernel", "pyxel> ")] + [RODA("certo", "acentua\u00c3\u00a7\u00c3\u00a3o\\[2J\r+\n  tudo certo")] * 3 + [("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa", "tudo certo"]),
    "programa errado": ("none", [("kernel", "pyxel> ")] + [RODA(q, e) for q, e in ERROS.items()] + [RODA("panico", "de proposito(.*\\n)*.*codigo 101"), RODA("codigo7", "codigo 7"), RODA("certo", "tudo certo")], SAIU),
    "programa que nao para": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), ("\x03", r"testa parado\]"), ("rodar testa dorme", "dormindo"), ("\x03", r"testa parado\]"),
                                       ("rodar testa chama", "chamando"), ("\x03", r"testa parado\]"), ("rodar testa letra", "esperando"), ("k", "veio k"), ("\x03", r"testa parado\]"), ("rodar testa laco", "rodando"), (["ctrl-c"], r"testa parado\]"), ("eco fim", r"\n  fim")], SAIU),
    # A letra chega no meio do que os programas escrevem, e a foto confere que a linha digitada continuou inteira
    "varios programas": ("std", [(None, "pyxel> "), ("abertos", "Nenhum programa"), ("rodar conta 4 &", r"conta rodando atras, com o numero 1\]"), ("rodar conta 60 &", "com o numero 2"),
                                 (["e", "c", "o", "spc", "a", "b"], r"\[1 conta\] 4"), (["backspace", "c", "ret"], r"\n  ac\r"), ("abertos", r"\n +2  conta +\d+ KB  dormindo"),
                                 ("rodar ola", r"Ola, Bruno!(.*\n)*pyxel> "), ("rodar adivinha", r"numero> (.*\n)*.*\[2 conta\] \d+\r\n  numero> "), ("0", "E maior que 0"),
                                 (["ctrl-z"], "adivinha foi para tras, com o numero 1"), ("eco livre", r"\n  livre"), ("frente 1", r"\n  numero> $"), ("101", "E menor que 101"), ("\x03", r"adivinha parado\]"),
                                 ("parar", r"\[2 conta parado\]"), ("abertos", "Nenhum programa"), ("parar 2", "Nenhum programa"), ("frente", "Nenhum programa"), ("eco fim", r"\n  fim")], SAIU + [r"\[1 conta terminou\]"]),
    "programas que disputam": ("none", [("kernel", "pyxel> ")] + [("rodar testa laco &", "rodando atras")] * 2 + [(f"rodar testa mistura {n} &", "rodando atras") for n in (1, 2, 3)]
                               + [("eco livre", r"\n  livre", (0, 1)), ("", r"(mistura \d certa[\s\S]*){3}"), ("rodar testa certo", "tudo certo"), ("rodar testa chama &", "chamando"),
                                  ("eco livre", r"\n  livre", (0, 1)), ("abertos", r"1  testa .*rodando\r\n(.*\n)*.* 3  testa")]
                               + [(f"parar {n}", rf"\[{n} testa parado\]") for n in (1, 2, 3)] + [("abertos", "Nenhum programa"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "programa errado atras": ("none", [("kernel", "pyxel> "), ("rodar testa laco &", "com o numero 1")] + [(f"rodar testa {q} &", r"\[2 testa\] \[programa\] (.*\n)*.*" + e + r"(.*\n)*.*\[2 testa parado; o kernel continua") for q, e in ERROS.items()]
                              + [("rodar testa codigo7 &", "2 testa terminou com o codigo 7"), ("rodar testa letra &", "espera voce digitar. Use: frente 2"), ("frente 2", ""), ("k", "veio k"),
                                 ("\x03", r"testa parado\]"), ("abertos", r"1  testa .*rodando"), ("eco fim", r"\n  fim")], SAIU),
    "programas demais": ("none", [("kernel", "pyxel> ")] + [("rodar testa laco &", f"com o numero {n}\\]") for n in range(1, 16)] + [("rodar ola", "programas demais"), ("eco livre", r"\n  livre")]
                         + [(f"parar {n}", rf"\[{n} testa parado\]") for n in range(1, 16)] + [("rodar ola", "Ola, Bruno"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "programa com arquivos": ("none", [("kernel", "pyxel> "), ("memoria", r"\d+ MB livres"), RODA("arquivos", "arquivos certos"), RODA("arquivos", "arquivos certos"), ("rodar testa arquivos &", r"\[1 testa\] arquivos certos(.*\n)*.*terminou\]"),
                               ("open dados/testa/um.txt", r"\noutro\r"), ("rodar testa grava", "gravando"), ("\x03", r"testa parado\]")] + [("rodar testa grava &", "rodando atras")] * 3
                               + [("list dados/testa", "sempre.txt"), ("rodar testa certo", "tudo certo")] + [(f"parar {n}", rf"\[{n} testa parado\]") for n in (1, 2, 3)]
                               + [("rodar adivinha", r"numero> $")] + [(str(n), r"(numero|pyxel)> $") for n in range(1, 101)] + [("start adivinha", r"O seu recorde e acertar em \d+\.(.*\n)*.*numero> "), ("\x03", r"adivinha parado\]"),
                               ("memoria", r"\d+ MB livres"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa", "E o novo recorde"]),
    "programa sem disco": ("none", [("kernel", "pyxel> "), RODA("sem disco", r"\n  sem disco\r")], SAIU),
    "programa estragado": ("none", [("kernel", "pyxel> "), ("rodar curto.txt", "nao e um programa")] + [(f"rodar lixo{n}", r"\n(.*\n)*pyxel> ") for n in range(LIXOS)]
                           + [RODA("certo", "tudo certo"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "placas": ("none", [("kernel", "pyxel> "), ("placas", r"disco virtio de \d+ MB")], SAIU + ["1af4:1000  rede", "1af4:1001  disco"]),
    "desligar": ("std", [(None, "pyxel> "), ("sair", "desligando")], SAIU),
    "desligar pela UEFI": ("std", [(None, "pyxel> "), ("prova uefi", "so pela UEFI"), ("sair", "desligando")], SAIU),
    "reiniciar pela UEFI": ("std", [(None, "pyxel> "), ("prova uefi", "so pela UEFI"), ("reiniciar", "Reiniciando")], SAIU),
    "sem placa conhecida": ("std", [(None, "")], []),
    "tomadas na rede movimentada": ("none", [("kernel", "pyxel> "), ("test tomadas", "tomadas certas"),
        ("test tomadas @TOMADAS", "4 conexoes certas, 8000006 bytes em cada sentido", (0, 100)),
        ("claude oi", r"Pronto\.\r"), ("CALA", ""), ("prova memoria", "memoria certa")], SAIU),
    **{f"rede em {k}": ("std", [(None, "pyxel> ")] + ([("prova realtek", "driver das Realtek de 1 Gb"), ("prova memoria", "memoria certa")] if "1 Gb" in k else []) + [("rede", "Estamos na rede"), ("claude oi", r"Pronto\.\r"), ("claude", "voce> "), ("tudo bem?", r"Pronto\.\r"), ("sair", "pyxel> "), ("rede", "Estamos na rede")], SAIU)
       for k in PLACAS if "placa conhecida" not in k and "outra" not in k},
    **{f"rede movimentada em {k}": ("std", [(None, "pyxel> "), ("rede", "Estamos na rede"), ("claude oi", r"Pronto\.\r"), ("claude", "voce> "), ("tudo bem?", r"Pronto\.\r"), ("novo", "Conversa nova(.*\n)*.*voce> "), ("demora", "pensando"), ("\x1b", "Cancelado"), ("sair", "pyxel> ")], SAIU)
       for k in ("virtio", *PLACAS) if "placa conhecida" not in k and "outra" not in k and "Realtek de" not in k},
    **{f"pacotes estragados em {k}": ("std", [(None, "pyxel> ")] + [(c, r"pyxel> $", (0, 60)) for c in ("rede", "claude oi") * 5] + [("CALA", ""), ("rede", "Estamos na rede"), ("claude oi", r"Pronto\.\r"), ("prova memoria", "memoria certa")], SAIU)
       for k in ("virtio", *PLACAS) if "placa conhecida" not in k and "outra" not in k and "Realtek de" not in k},
    "FAT de setor 4096": ("none", [("kernel", "pyxel> "), ("disks", r"NVMe de 128 MB, so para leitura\r\n +\d  FAT(.*\n)*.*Pendrive de 128 MB, so para leitura\r\n +\d  FAT"), *[p for d in ("ssd", "pendrive") for p in ((f"open {d}/livro.txt", r"linha 2999 do livro\r\nfim do livr\?\r"), (f"list {d}/pasta", "Um nome bem comprido.txt"), (f"open {d}/pasta/Um nome bem comprido.txt", r"linha 2999 do livro\r"), (f"create {d}/novo.txt", "Nao ha onde gravar"), (f"delete {d}/livro.txt", "so leio"))]], SAIU),
    "cabo na outra placa": ("none", [("kernel", "pyxel> "), (Monitor("set_link fora off"), ""), ("rede", "56(.*\n)*.*Estamos na rede"), (Monitor("set_link fora on"), ""), (Monitor("set_link rede off"), ""), ("rede", "57(.*\n)*.*Estamos na rede"), (Monitor("set_link rede on"), ""), ("rede", "Estamos na rede")], SAIU),
    "baixar da internet": ("std", [(None, "pyxel> "), ("baixar https://10.0.2.2:@BOM/livro.txt", "Guardado em /livro.txt, com"), ("open livro.txt", r"linha 2999 do livro\r"),
        ("download https://10.0.2.2:@BOM/livro.txt", "Ja existe"), ("https://pyxel.teste:@BOM/grande.bin", r"pyxel.teste fica em 10\.0\.2\.2\r(.*\n)*.*certificado e mesmo de pyxel.teste(.*\n)*.*com 3000000 bytes"),
        ("create folder baixados", "criada"), ("baixar https://pyxel.teste:@BOM/livro.txt para baixados", "Guardado em /baixados/livro.txt"), ('download "https://pyxel.teste:@BOM/livro.txt" to "outro nome.txt"', "Guardado em"),
        ("download https://pyxel.teste:@BOM/pula to partes.txt", r"mandou ir para pyxel.teste(.*\n)*.*Guardado em /partes.txt"),
        ("download https://pyxel.teste:@BOM/cortado", "caiu antes do fim"), ("download https://pyxel.teste:@BOM/nada.txt", "nao existe"), ("download https://pyxel.teste:@OUTRO/livro.txt to x", "e de outro site"),
        ("download https://pyxel.teste:@FALSO/livro.txt to x", "Nao conheco quem garante"), ("download https://nada.teste/x", "Nao existe um site"), ("download https://mudo.teste/x", "nao respondeu"),
        ("download http://pyxel.teste/x", "sem o s"), ("download https://pyxel.teste:1/x", "O site recusou"), ("download https://pyxel.teste:@BOM/devagar", "certificado e mesmo"), ("\x1b", "Cancelado"), ("baixar", "Diga o endereco"),
        ("reiniciar", "Reiniciando")], SAIU + ["Aceitando tambem 1 da pasta"]),
    **{f"baixar em {k}": ("none", [("kernel", "pyxel> ")] + ([("prova realtek", "driver das Realtek de 1 Gb")] if "1 Gb" in k else []) + [("download https://10.0.2.2:@BOM/grande.bin", "com 3000000 bytes", (0, 60)), ("prova memoria", "memoria certa")], SAIU)
       for k in ("virtio", *PLACAS) if "placa conhecida" not in k and "outra" not in k},
    # Este processador do QEMU nao tem o RDRAND: os numeros sorteados vem so dos relogios
    "baixar em IDE, sem gerador de sorte": ("none", [("kernel", "pyxel> "), ("download https://10.0.2.2:@BOM/grande.bin", "com 3000000 bytes", (0, 60))], SAIU),
    "comandos antigos": ("none", [("sobre", "Nasceu em"), ("eco abc", "  abc"), ("kernel xyz", "pilha ou panico"), ("sair", "desligando")], []),
}
# Os mesmos passos, em um computador que so tem USB 2
for antigo, igual in {"abre pelo pendrive de 2011, sem mais nada": "abre pelo pendrive, sem mais nada", "por e tirar no USB 2": "por e tirar", "por e tirar no USB 1 da AMD": "por e tirar", "por e tirar no USB 1 da Intel": "por e tirar", "por e tirar no computador de 2008": "por e tirar", "tirar no meio da leitura no USB 1 da Intel": "tirar no meio da leitura", "por e tirar no AMD de 2009": "por e tirar", "tirar no meio da leitura no USB 1 da AMD": "tirar no meio da leitura", "tirar no meio da leitura no USB 2": "tirar no meio da leitura"}.items():
    CASOS[antigo] = CASOS[igual]
for antigo in ("2008", "2011"):
    CASOS[f"computador de {antigo} com pendrive"] = ("std", [(None, "pyxel> "), ("placas", r"USB[^\n]*\[driver do Pyxel: USB 2\](.*\n)*.*no USB: pendrive .*USB 2(.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE + [(TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"])


CASOS["nenhuma tecla, sem placa conhecida"] = ("std", [("kernel", r"Este computador: LENOVO 4236B91 ThinkPad T420, \S[^\n]*\n(.*\n)*.*driver do Pyxel: USB 2\](.*\n)*  Nenhuma tecla em 20 segundos.*\n.*\n(\r|.)*pyxel> $", (18, 45)), ("hardware", "ponte"), ("eco fim", r"\n  fim\r")], SAIU)
for antigo, pen in (("de 1999", "USB 1"), ("AMD de 2003", "USB 1"), ("AMD de 2009", "USB 2")):
    CASOS[f"computador {antigo} com pendrive"] = ("std", [(None, "pyxel> "), ("placas", rf"USB[^\n]*\[driver do Pyxel: USB 1\](.*\n)*.*no USB: pendrive .*{pen}(.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE + [(TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"])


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


def hora_da_maquina(monitor):
    """A hora do relogio que o Pyxel le. O da maquina virtual ja nasce ate uns 2 segundos atras do computador de fora."""
    monitor.settimeout(5)
    monitor.sendall(b"qom-get /machine rtc-time\n")
    lido = b""
    while b"}" not in lido:
        lido += monitor.recv(4096)
    v = {k: int(n) for k, n in re.findall(r'"tm_(\w+)": (\d+)', lido.decode("latin-1"))}
    return datetime(1900 + v["year"], v["mon"] + 1, v["mday"], v["hour"], v["min"], v["sec"])


def confere_tela(foto, momento, serial, limpou):
    """A janela tem que mostrar exatamente o fim do que saiu na serial."""
    faltou = []
    colunas, linhas = (foto.l - 220 - 64 - 16) // 8, (foto.a - 48 - 32 - 16 - 64) // 16
    tela = [foto.texto(40, 72 + n * 16, colunas, JANELA).rstrip() for n in range(linhas)]
    certo = []
    trecho = serial[serial.rindex("limpar\r\n") + 8:] if limpou else serial[serial.index("[memoria]"):]
    trecho = trecho[trecho.rfind("\f") + 1:]
    x = 0
    certo.append([])
    for c in trecho.replace("\r\n", "\n"):
        if c == "\n":
            certo.append([])
            x = 0
        elif c == "\r":
            x = 0
        elif c == "\x08":
            if x == 0:
                certo.pop()
                x = colunas
            x -= 1
        else:
            if x == colunas:
                certo.append([])
                x = 0
            certo[-1][x:x + 1] = c
            x += 1
    certo = ["".join(l).rstrip() for l in certo]
    certo = certo[-linhas:]
    certo += [""] * (linhas - len(certo))
    faltou += [f"linha {n} da tela: {t!r}, devia ser {c!r}" for n, (t, c) in enumerate(zip(tela, certo)) if t != c][:3]
    if foto.ponto(34, 34) != AZUL:
        faltou.append(f"titulo com a cor {foto.ponto(34, 34).hex()}")
    relogio = foto.texto(foto.l - 176, foto.a - 32, 10, BARRA) + " " + foto.texto(foto.l - 80, foto.a - 32, 8, BARRA)
    try:
        atraso = (momento - datetime.strptime(relogio, "%d/%m/%Y %H:%M:%S")).total_seconds()
        if not -1 <= atraso <= 2:
            faltou.append(f"relogio errado: {relogio}, {atraso:.1f}s de atraso")
    except ValueError:
        faltou.append(f"relogio ilegivel: {relogio!r}")
    return faltou


def ponte(pasta, problemas, nome):
    """Faz o papel do Ponte.exe, com o protocolo de ponte/README.md."""
    senha = os.urandom(32).hex()
    porta = socket.create_server(("127.0.0.1", 0))
    Path(pasta, "ponte.txt").write_text(f"10.0.2.2:{porta.getsockname()[1]}\n{senha}\n")
    # Como cada pergunta tem que chegar: C continua a conversa, N comeca outra
    certos = [("N", b"oi"), ("C", b"tudo bem?"), ("N", b"demora"), ("C", b"erro")]

    def responde_sempre(c):
        # Com a rede estragada, o que importa e nao travar
        try:
            with c, c.makefile("rb") as f:
                c.sendall(f"PYXEL1 {'0' * 32}\n".encode())
                f.read(int(f.read(72).split()[1]))
                for i in range(0, len(RESPOSTA), 40):
                    c.sendall(RESPOSTA[i:i + 40].encode())
                    time.sleep(0.02)
                c.sendall(b"\x04")
                f.read()
        except (OSError, ValueError, IndexError):
            pass

    def atende():
        while "pacotes" in nome:
            threading.Thread(target=responde_sempre, args=(porta.accept()[0],), daemon=True).start()
        for modo, texto in certos:
            c, _ = porta.accept()
            with c, c.makefile("rb") as f:
                sorteado = os.urandom(16).hex()
                c.sendall(f"PYXEL1 {sorteado}\n".encode())
                cabeca = f.read(72).decode().split()
                if len(cabeca) < 3:
                    continue  # desistiu com Esc antes de perguntar
                pergunta = f.read(int(cabeca[1]))
                prova = hmac.new(senha.encode(), (sorteado + cabeca[0]).encode() + pergunta, hashlib.sha256).hexdigest()
                if (cabeca[0], pergunta, cabeca[2]) != (modo, texto, prova):
                    problemas.append(f"a ponte recebeu {cabeca} {pergunta}")
                if texto == b"demora":
                    try:
                        f.read(1)  # ate o Pyxel desistir
                    except ConnectionError:
                        pass
                elif texto == b"erro":
                    c.sendall(b"\x15aviso da ponte\x04")
                else:
                    # Muitos pacotes pequenos, para dar a volta nas filas da placa
                    for i in range(0, len(RESPOSTA), 4):
                        c.sendall(RESPOSTA[i:i + 4].encode())
                        time.sleep(0.01)
                    c.sendall(b"\x04")
                    f.read()

    threading.Thread(target=atende, daemon=True).start()



GRANDE = random.Random(9).randbytes(3_000_000)


def tomadas(problemas):
    """As quatro precisam estar abertas antes da primeira resposta. Inverte cada byte, e espera o FIN para mandar o ultimo."""
    porta = socket.create_server(("127.0.0.1", 0))
    porta.settimeout(100)
    numero = porta.getsockname()[1]
    juntos = threading.Barrier(4, timeout=90)
    tamanhos = []
    inverte = bytes(range(255, -1, -1))

    def conversa(c):
        with c:
            c.settimeout(90)
            juntos.wait()
            n = 0
            while b := c.recv(32768):
                n += len(b)
                c.sendall(b.translate(inverte))
            tamanhos.append(n)
            c.sendall(b"!")

    def atende():
        try:
            with porta, ThreadPoolExecutor(4) as fios:
                trabalhos = [fios.submit(conversa, porta.accept()[0]) for _ in range(4)]
                for trabalho in trabalhos:
                    trabalho.result()
            if sorted(tamanhos) != list(range(2_000_000, 2_000_004)):
                problemas.append(f"tamanhos recebidos nas tomadas: {tamanhos}")
        except (OSError, threading.BrokenBarrierError) as e:
            problemas.append(f"servidor das tomadas: {e}")

    threading.Thread(target=atende, daemon=True).start()
    return numero


def eco_la_fora(problemas):
    """Devolve tudo o que recebe, e fecha quando o Pyxel termina de mandar."""
    porta = socket.create_server(("127.0.0.1", 0))

    def conversa(c):
        try:
            with c:
                while b := c.recv(65536):
                    c.sendall(b)
        except OSError as e:
            problemas.append(f"eco la fora: {e}")

    def atende():
        while True:
            threading.Thread(target=conversa, args=(porta.accept()[0],), daemon=True).start()

    threading.Thread(target=atende, daemon=True).start()
    return porta.getsockname()[1]


def site_seguro(t):
    """Um site https de mentira, garantido por uma autoridade que so o disco de teste conhece. Devolve as portas: a do
    certo, a de um com o certificado de outro site, e a de um que ninguem garante."""
    pasta = Path(t, "disco/certificados")
    pasta.mkdir()

    def autoridade(nome, onde):
        faz("openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-384", "-nodes", "-keyout", f"{t}/{nome}.key", "-out", str(onde), "-days", "30", "-subj", f"/CN={nome}", "-addext", "keyUsage=critical,keyCertSign")

    def site(quem, onde, nomes, chave):
        Path(t, "ext").write_text(f"subjectAltName={nomes}\nbasicConstraints=CA:FALSE\n")
        faz("openssl", "req", "-newkey", *chave, "-nodes", "-keyout", f"{t}/site.key", "-out", f"{t}/site.csr", "-subj", "/CN=site")
        faz("openssl", "x509", "-req", "-in", f"{t}/site.csr", "-CA", str(onde), "-CAkey", f"{t}/{quem}.key", "-CAcreateserial", "-days", "20", "-extfile", f"{t}/ext", "-out", f"{t}/site.crt")
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(f"{t}/site.crt", f"{t}/site.key")
        porta = socket.create_server(("127.0.0.1", 0))

        def responde(c):
            try:
                with ctx.wrap_socket(c, server_side=True) as s:
                    pedido = b""
                    while b"\r\n\r\n" not in pedido:
                        pedido += s.recv(4096) or b"\r\n\r\n"
                    caminho = pedido.split()[1].decode()
                    ok = lambda b: b"HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n" % len(b) + b
                    livro = LIVRO.encode("latin-1")
                    if caminho == "/devagar":
                        s.sendall(b"HTTP/1.1 200 OK\r\n\r\nola")
                        s.recv(1)  # ate o Pyxel desistir
                    s.sendall({"/livro.txt": ok(livro), "/grande.bin": ok(GRANDE), "/cortado": ok(livro)[:-9],
                               "/pula": f"HTTP/1.1 302 x\r\nLocation: https://pyxel.teste:{porta.getsockname()[1]}/partes\r\n\r\n".encode(),
                               "/partes": b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n" + b"".join(b"%x\r\n%s\r\n" % (len(p), p) for p in (livro[i:i + 999] for i in range(0, len(livro), 999))) + b"0\r\n\r\n",
                               }.get(caminho, b"HTTP/1.1 404 x\r\n\r\n"))
                    s.unwrap()
            except (OSError, ssl.SSLError):
                pass

        def atende():
            while True:
                threading.Thread(target=responde, args=(porta.accept()[0],), daemon=True).start()
        threading.Thread(target=atende, daemon=True).start()
        return porta.getsockname()[1]
    autoridade("Teste", pasta / "teste.pem")
    autoridade("Falsa", f"{t}/falsa.pem")
    (pasta / "lixo.pem").write_text("-----BEGIN CERTIFICATE-----\nMIIB\n")
    ec = ["ec", "-pkeyopt", "ec_paramgen_curve:P-256"]
    return {"@BOM": site("Teste", pasta / "teste.pem", "DNS:pyxel.teste,IP:10.0.2.2", ["rsa:2048"]), "@OUTRO": site("Teste", pasta / "teste.pem", "DNS:outro.teste", ec), "@FALSO": site("Falsa", f"{t}/falsa.pem", "DNS:pyxel.teste", ec)}


class Cabo:
    """Fica no meio do cabo, entre a rede e a placa: passa tudo adiante, e poe junto o que uma rede de verdade tem (ou lixo)."""

    def __init__(self, t, nome):
        self.nome = nome
        self.t, self.lixo, self.anda = t, "estragados" in nome, True
        self.sorte = random.Random(nome + os.environ.get('SORTE', ''))
        self.mac = bytes(6)
        self.vistos = []
        self.lados = {}
        for lado in ("rede", "placa"):
            self.lados[lado] = s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
            s.bind(f"{t}/{lado}.nosso")
        threading.Thread(target=self.passa, daemon=True).start()
        threading.Thread(target=self.enche, daemon=True).start()

    def opcoes(self):
        uma = lambda id, lado: f"dgram,id={id},local.type=unix,local.path={self.t}/{lado}.dele,remote.type=unix,remote.path={self.t}/{lado}.nosso"
        return ["-netdev", "user,id=fora", "-netdev", uma("meio", "rede"), "-netdev", uma("rede", "placa"),
                "-netdev", "hubport,id=p1,hubid=1,netdev=fora", "-netdev", "hubport,id=p2,hubid=1,netdev=meio"]

    def manda(self, lado, b):
        try:
            self.lados[lado].sendto(b, socket.MSG_DONTWAIT, f"{self.t}/{lado}.dele")
        except OSError:
            pass  # a fila encheu, como na vida real

    def passa(self):
        while True:
            for s in select.select(list(self.lados.values()), [], [])[0]:
                b = s.recv(65536)
                if s is self.lados["placa"]:
                    self.mac = b[6:12]
                    if b[12:14] == b"\x08\0" and b[23] == 17 and b[36:38] == b"\0\x35":
                        for r in self.nomes(b):
                            self.manda("placa", r)
                        continue
                    self.manda("rede", b)
                    continue
                if self.lixo and self.anda:
                    self.vistos = [*self.vistos[-20:], b]
                    for _ in range(3):
                        self.manda("placa", self.estraga(b))
                if not self.lixo and b[23:24] == b"\x11" and b[34:36] == b"\0\x43":
                    # Quem da os enderecos costuma demorar, porque antes confere se alguem ja usa aquele
                    threading.Timer(1.6, self.manda, ("placa", b)).start()
                    continue
                self.manda("placa", b)

    def nomes(self, b):
        """Faz o papel de quem sabe os nomes dos sites: antes da resposta certa, uma de quem nao viu a pergunta."""
        p = b[42:]
        site = p[12:p.index(b"\0", 12)]
        apelido = b"\xc0\x0c\0\5\0\1\0\0\0\x3c\0\4\1x\xc0\x12"
        numero = lambda ip: b"\xc0\x0c\0\1\0\1\0\0\0\x3c\0\4" + ip

        def pacote(p, marcas, respostas):
            d = p[:2] + marcas + b"\0\1" + len(respostas).to_bytes(2, "big") + bytes(4) + p[12:] + b"".join(respostas)
            u = b[36:38] + b[34:36] + (8 + len(d)).to_bytes(2, "big") + bytes(2) + d
            ip = lambda soma: b"\x45\0" + (20 + len(u)).to_bytes(2, "big") + bytes(4) + b"\x40\x11" + soma + b[30:34] + b[26:30]
            n = sum(struct.unpack(">10H", ip(bytes(2))))
            n = (n & 0xFFFF) + (n >> 16)
            return b[6:12] + b[:6] + b"\x08\0" + ip((0xFFFF - (n & 0xFFFF) - (n >> 16)).to_bytes(2, "big")) + u
        if b"mudo" in site:
            return []
        if b"pyxel" not in site:
            return [pacote(p, b"\x81\x83", [])]
        if p[p.index(b"\0", 12) + 1:][:2] == b"\0\x1c":  # um endereco IPv6, que ele nao tem
            return [pacote(p, b"\x81\x80", [])]
        return [pacote(bytes([p[0] ^ 1]) + p[1:], b"\x81\x80", [numero(b"\6\6\6\6")]), pacote(p, b"\x81\x80", [apelido, numero(b"\x0a\0\2\2")])]

    def estraga(self, b):
        s, b = self.sorte, bytearray(b)
        for _ in range(s.choice([1, 1, 2, 5, 40])):
            # Mais nos cabecalhos do que nos dados
            onde = s.choice([s.randrange(12, min(60, len(b))), s.randrange(len(b)), min(282 + s.randrange(40), len(b) - 1)])
            b[onde] = s.choice([0, 1, 4, 0x10, 0x45, 0x4F, 0x7F, 0x80, 0xF0, 0xFF, s.randrange(256)])
        if s.random() < 0.3:
            b = b[:s.randrange(1, len(b) + 1)]
        if s.random() < 0.6 and len(b) > 54 and b[14] >> 4 == 4 and b[12:14] == b"\x08\0" and b[23] == 6:
            # Com a soma certa, para passar da porta e chegar la dentro
            t = 14 + (b[14] & 15) * 4
            fim = min(14 + int.from_bytes(b[16:18], "big"), len(b))
            if fim >= t + 20:
                b[t + 16:t + 18] = b"\0\0"
                d = bytes(b[26:34]) + b"\0\6" + (fim - t).to_bytes(2, "big") + bytes(b[t:fim])
                n = sum(struct.unpack(f">{len(d + d[:0]) // 2}H", d[:len(d) // 2 * 2])) + (d[-1] << 8 if len(d) % 2 else 0)
                while n >> 16:
                    n = (n & 0xFFFF) + (n >> 16)
                b[t + 16:t + 18] = (n ^ 0xFFFF).to_bytes(2, "big")
        return bytes(b)

    def alheio(self):
        """O que passa em uma rede cheia, e nao e com o Pyxel."""
        s = self.sorte
        outro, ip = bytes([2, *s.randbytes(5)]), bytes([10, 0, 2, s.randrange(20, 250)])
        def udp(de, para, dados, mac=b"\xff" * 6):
            u = struct.pack(">4H", de, para, 8 + len(dados), 0) + dados
            return mac + outro + b"\x08\0" + struct.pack(">BBHHHBBH", 0x45, 0, 20 + len(u), 0, 0, 64, 17, 0) + ip + b"\xff" * 4 + u
        return s.choice([
            lambda: b"\xff" * 6 + outro + b"\x08\6\0\1\x08\0\6\4\0\1" + outro + ip + bytes(6) + bytes([10, 0, 2, s.randrange(20, 250)]) + bytes(18),
            lambda: udp(137, 137, s.randbytes(50)),
            lambda: udp(67, 68, bytes([2, 1, 6, 0]) + s.randbytes(4) + bytes(20) + outro + bytes(202) + b"\x63\x82\x53\x63\x35\1\2\xff"),  # DHCP de outro computador
            lambda: udp(1900, 1900, s.randbytes(400)),
            lambda: self.mac + outro + b"\x86\xdd" + s.randbytes(80),
        ])()

    def enche(self):
        s = self.sorte
        while "baixar" not in self.nome:
            time.sleep(0.002)
            # 12 por vez enchem os 10 Mb/s da NE2000 ate o limite, e ela atende porta por porta: uma maquina virtual lenta nao acompanha
            lote = 2 if "tomadas" in self.nome else 4 if self.lixo or "NE2000" in self.nome else 12
            for _ in range(lote if self.anda and any(self.mac) else 0):
                if not self.lixo:
                    b = self.alheio()
                elif self.vistos and s.random() < 0.7:
                    b = self.estraga(s.choice(self.vistos))
                else:
                    b = s.choice([self.mac, b"\xff" * 6]) + s.randbytes(s.choice([0, 1, 7, 8, 20, 46, 60, 500, 1508, 1600, 4000]))
                self.manda("placa", b)


def disco_gpt(pasta, imagem, separado=False):
    """Um disco como o de um pendrive de verdade: GPT, com uma particao FAT32. Ou duas, e a primeira so liga o computador."""
    if separado:
        with open(imagem, "wb") as f:
            f.truncate(130 << 20)
        faz("sgdisk", "-n", "1:2048:+45M", "-t", "1:ef00", "-n", "2:0:+70M", "-t", "2:0700", imagem)
        faz("mkfs.vfat", "-F", "32", "-s", "1", "-n", "LIGA", "--offset", "2048", imagem, str(45 << 10))
        faz("mkfs.vfat", "-F", "32", "-n", "DADOS", "--offset", str(2048 + (45 << 11)), imagem, str(70 << 10))
        for p in Path(pasta).iterdir():
            faz("mcopy", "-s", "-i", f"{imagem}@@{1 if p.name == 'EFI' else 46}M", str(p), "::/")
        return f"format=raw,file={imagem}"
    with open(imagem, "wb") as f:
        f.truncate(80 << 20)
    faz("sgdisk", "-n", "1:2048:+70M", "-t", "1:ef00", imagem)
    faz("mkfs.vfat", "-F", "32", "-n", "PYXEL", "--offset", "2048", imagem, str(70 << 10))
    faz("mcopy", "-s", "-i", f"{imagem}@@1M", *map(str, Path(pasta).iterdir()), "::/")
    return f"format=raw,file={imagem}"


def qmp(t, eventos):
    with socket.socket(socket.AF_UNIX) as m, m.makefile("rw") as f:
        m.connect(f"{t}/qmp")
        f.readline()
        for o in ({"execute": "qmp_capabilities"}, {"execute": "input-send-event", "arguments": {"events": eventos}}):
            f.write(json.dumps(o) + "\n")
            f.flush()
            if "error" in (r := f.readline()):
                raise RuntimeError(r)


def iniciador(t, imagem):
    """O disco que o Pyxel.exe cria, feito pelo mesmo codigo."""
    fonte = Path(t, "faz.rs")
    fonte.write_text(f'#[path = "{RAIZ}/iniciador/src/arquivos.rs"] mod arquivos;\nfn main() {{ arquivos::prepara(std::path::Path::new("{imagem}")).unwrap(); }}\n')
    faz("rustc", "-o", f"{t}/faz", str(fonte))
    faz(f"{t}/faz")


def faz(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def discos_antigos(t):
    """Um CD com nomes compridos, e um disco com particoes dentro de uma estendida: uma FAT12 e uma do Linux."""
    cd, velho = Path(t, "cd"), Path(t, "velho")
    (cd / "Uma Pasta Comprida").mkdir(parents=True)
    velho.mkdir()
    (cd / "so no cd.txt").write_text("do cd\n")
    (cd / "Uma Pasta Comprida/Dentro Dela.txt").write_text(LIVRO, "latin-1")
    # Pastas com muitos arquivos passam de um bloco
    for n in range(150):
        (cd / f"arquivo numero {n}.txt").write_text(str(n))
    (velho / "antigo.txt").write_text(LIVRO, "latin-1")
    faz("xorriso", "-as", "mkisofs", "-J", "-o", f"{t}/cd.iso", str(cd))
    imagem = f"{t}/velho.img"
    with open(imagem, "wb") as f:
        f.truncate(8 << 20)
    subprocess.run(["sfdisk", imagem], input=b"label: dos\nstart=2048, type=5\nstart=4096, size=4096, type=1\nstart=10240, size=4096, type=83\n", check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    faz("mkfs.vfat", "-F", "12", "-s", "1", "--offset", "4096", imagem, "2048")
    faz("mcopy", "-s", "-i", f"{imagem}@@2M", str(velho), "::/")
    faz("mkfs.ext4", "-q", "-E", f"offset={10240 * 512}", imagem, "2048k")


def drivers_falsos(pasta):
    """Arquivos com a forma dos drivers de cada sistema, e copias estragadas deles."""
    pasta.mkdir()

    def ko(linhas):
        info, nomes = b"\0".join(l.encode() for l in linhas) + b"\0", b"\0.modinfo\0.shstrtab\0"
        corpo = b"\x7fELF\x02\x01\x01".ljust(16, b"\0") + struct.pack("<HHIQQQIHHHHHH", 1, 62, 1, 0, 0, 64 + len(info) + len(nomes), 0, 64, 0, 0, 64, 3, 2) + info + nomes
        secao = lambda nome, onde, tam: struct.pack("<IIQQQQIIQQ", nome, 1, 0, 0, onde, tam, 0, 0, 1, 0)
        return corpo + bytes(64) + secao(1, 64, len(info)) + secao(10, 64 + len(info), len(nomes))

    def pe(para, extra=b""):
        return b"MZ".ljust(60, b"\0") + struct.pack("<I", 64) + b"PE\0\0" + struct.pack("<HHIIIHH", 0x8664, 0, 0, 0, 0, 240, 2) + bytes(68) + struct.pack("<H", para) + bytes(170) + extra
    u16 = lambda s: s.encode("utf-16-le")
    certos = {
        "rede.ko": ko(["name=rede_boa", "description=Placa de rede de teste", "license=GPL", "vermagic=6.17.0 SMP", "alias=pci:v00001AF4d00001000sv*sd*bc*sc*i*", "alias=pci:v00008086d0000100Esv*sd*bc*sc*i*", "alias=usb:v0BDAp8152d*dc*dsc*dp*ic*isc*ip*in*"]),
        "classe.ko": ko(["alias=pci:v*d*sv*sd*bc02sc00i*", "alias=pci:v*d*sv*sd*bc01sc08i02*", "alias=pci:v0000FFFFd*sv*sd*bc*sc*i*"]),
        "disco.sys": pe(1, u16("FileDescription") + bytes(4) + u16("Driver de disco de teste\0")),
        "programa.exe": pe(3),
        "rede.inf": b"\xff\xfe" + u16('[Version]\r\nClass=Net\r\nProvider=%F%\r\nDriverVer=01/02/2003,1.0\r\n[M]\r\n%N%=I, PCI\\VEN_1AF4&DEV_1000&SUBSYS_1\r\n%N%=I, pci\\ven_8086&dev_100e\r\n%N%=I, PCI\\VEN_1AF4&DEV_1000\r\n[Strings]\r\nF="Fabrica de Teste"\r\n'),
        "velho.vxd": b"MZ".ljust(60, b"\0") + struct.pack("<I", 64) + b"LE" + bytes(200),
        "x.ko.zst": b"\x28\xb5\x2f\xfd" + bytes(50),
        "foto.png": b"\x89PNG\r\n\x1a\n" + bytes(50),
        # Um pacote com dois processadores, e a extensao dentro
        "binario": struct.pack(">II", 0xCAFEBABE, 2) + struct.pack(">5I", 7, 3, 64, 64, 0) * 2 + bytes(16) + struct.pack("<IIII", 0xFEEDFACF, 7, 3, 11) + bytes(48),
    }
    for nome, dados in certos.items():
        (pasta / nome).write_bytes(dados)
    kext = pasta / "Placa.kext/Contents"
    kext.mkdir(parents=True)
    kext.joinpath("Info.plist").write_text("<plist><dict><key>CFBundleIdentifier</key><string>com.teste.placa</string><key>CFBundlePackageType</key><string>KEXT</string>"
                                           "<key>IOKitPersonalities</key><dict><key>IOPCIMatch</key><string>0x100e8086 0x43a014e4&amp;0xffffffff</string></dict></dict></plist>")
    sorte = random.Random(2)
    for n in range(RUINS):
        for fim, bom in (("ko", certos["rede.ko"]), ("sys", certos["disco.sys"]), ("inf", certos["rede.inf"]), ("bin", certos["binario"])):
            ruim = bytearray(bom[:sorte.randrange(5, len(bom))] if n % 3 == 0 else bom)
            for _ in range(6):
                ruim[sorte.randrange(4, len(ruim))] = sorte.choice([0, 1, 0x7F, 0x80, 0xFF, sorte.randrange(256)])
            (pasta / f"ruim{n}.{fim}").write_bytes(ruim)


DESLIGA = {"desligar pela UEFI", "reiniciar pela UEFI", "reiniciar", "desligar", "abre pelo SSD, sem mais nada", "baixar da internet"}
COM_ARQUIVOS = ("gravar", "SSD", "arquivos", "pendrive", "hubs", "tirar", "controladores")


def roda(nome):
    video, passos, precisa = CASOS[nome]
    gemeo, DEPOIS = None, ""
    if "ate encher" in nome or "acabar a luz" in nome:
        # Com o disco cheio, o que o gemeo espera ja nao vale: so importa cada comando terminar
        feitos = Gemeo(random.Random(nome + os.environ.get("SORTE", "")), int(os.environ.get("QUANTOS", 250)), 20 << 20 if "encher" in nome else 1 << 20).passos
        if "encher" in nome:
            passos = passos + [(c, r"(pyxel> |nao\? )$") for c, _ in feitos] + [("nao", "pyxel> $"), ("prova memoria", "memoria certa|Pyxel parado")]
        else:
            corte = len(feitos) * 3 // 5
            passos = passos + feitos[:corte] + [("LUZ", "")]
            DEPOIS = "".join(c + "\r" for c, _ in feitos[corte:corte + 25])
    if "gravar ao acaso" in nome:
        gemeo = Gemeo(random.Random(nome + os.environ.get("SORTE", "")), int(os.environ.get("QUANTOS", 250)))
        passos = passos + gemeo.passos + [("prova memoria", "memoria certa|Pyxel parado")]
    # Sozinho, o Pyxel entra direto no kernel; os outros casos pedem para ficar na UEFI
    sozinho = bool(passos) and passos[0][0] is None
    with tempfile.TemporaryDirectory() as t:
        boot = Path(t, "disco/EFI/BOOT")
        boot.mkdir(parents=True)
        shutil.copy(EFI, boot / "BOOTX64.EFI")
        faltou = []
        aparelhos = APARELHOS.get(nome, [])
        if "programa" in nome or "terminal" in nome or aparelhos:
            pasta = Path(t, "disco/programas")
            pasta.mkdir()
            shutil.copy(TESTA, pasta / "testa")
            if "Linux" in nome:
                for f in LINUX.iterdir():
                    (pasta / f.name).mkdir()
                    shutil.copy(f, pasta / f.name / "programa")
                    (pasta / f.name / "ficha.txt").write_text("para = linux\n")
                if "shell" in nome:
                    if not BUSYBOX: sys.exit("Falta o pacote busybox-static")
                    (pasta / "busybox/bin").mkdir(parents=True)
                    shutil.copy(BUSYBOX, pasta / "busybox/programa")
                    shutil.copy(BUSYBOX, pasta / "busybox/bin/busybox")
                    (pasta / "busybox/ficha.txt").write_text("para = linux\n")
                (pasta / "ola-pecas/lib").mkdir()
                shutil.copy(LINUX / "peca-linux", pasta / "ola-pecas/lib/peca.so")
            Path(t, "disco/curto.txt").write_text("so isto\n")
            if "enorme" in nome:
                with open(pasta / "enorme", "wb") as f:
                    f.write(TESTA.read_bytes())
                    f.truncate(200 << 20)
            # Sempre os mesmos estragos, quase todos nos cabecalhos, onde o kernel mais confia
            sorte, bom = random.Random(1), TESTA.read_bytes()
            for n in range(LIXOS if "estragado" in nome else 0):
                ruim = bytearray(bom[:sorte.randrange(len(bom))] if n % 4 == 0 else bom)
                for _ in range(4):
                    ruim[sorte.randrange(16, min(0x400, len(ruim)))] = sorte.choice([0, 1, 0x7F, 0x80, 0xFF, sorte.randrange(256)])
                (pasta / f"lixo{n}").write_bytes(ruim)
        if any(p in nome for p in COM_ARQUIVOS):
            Path(t, "disco/Um livro comprido.txt").write_text(LIVRO, "latin-1")
            Path(t, "disco/curto.txt").write_text("so isto\n")
        if "drivers" in nome:
            drivers_falsos(Path(t, "disco/drivers"))
        extras = []
        if "antiga" in nome:
            discos_antigos(t)
            leitor = ["ich9-ahci,id=sata", "-device", "ide-cd,bus=sata.1,drive=cd"] if "SATA" in nome else ["ide-cd,bus=ide.1,drive=cd"]
            extras = ["-drive", f"if=none,id=cd,media=cdrom,format=raw,file={t}/cd.iso", "-device", *leitor,
                      "-drive", f"if=none,id=velho,format=raw,file={t}/velho.img", "-device", "ide-hd,bus=ide.0,drive=velho"]
        if "antigos estragados" in nome:
            discos_antigos(t)
            sorte = random.Random(3)
            velho = Path(t, "velho.img").read_bytes()[4096 * 512:8192 * 512]
            for n in range(ESTRAGADOS):
                ruim = bytearray(Path(t, "cd.iso").read_bytes() if n % 3 == 0 else velho)
                # Nos lugares em que o kernel mais confia: a descricao, a tabela e as pastas
                lugares = [(0x8000, 0x8100), (0x8800, 0x8900), (0xC000, 0x14000)] if n % 3 == 0 else [(11, 62), (512, 2048), (0x1800, 0x3800)]
                for a, b in lugares:
                    for _ in range(1 + n * 4):
                        ruim[sorte.randrange(a, b)] = sorte.choice([0, 1, 0x7F, 0x80, 0xFF, sorte.randrange(256)])
                Path(t, f"ruim{n}.img").write_bytes(ruim)
                extras += ["-drive", f"if=none,id=ruim{n},format=raw,file={t}/ruim{n}.img", "-device", f"virtio-blk-pci,drive=ruim{n}"]
        if nome.startswith("tirar o pendrive ao "):
            extras += XHCI
            iniciador(t, f"{t}/p1.img")
            shutil.copy(f"{t}/p1.img", f"{t}/p2.img")
            for n in (1, 2):
                extras += ["-drive", f"if=none,id=pen{n},format=raw,file={t}/p{n}.img", "-device", f"usb-storage,bus=x.0,port={n},drive=pen{n},id=p{n}"]
        if nome in ("casa e programas", "casa passo a passo", "programa Linux arquivos", "programa Linux guarda ao sair", "programa Linux duas aberturas", "programa Linux processos", "programa Linux shell", "numero entre aspas", "falha ao sincronizar o pendrive"):
            iniciador(t, f"{t}/fixo.img")
            extras += ["-drive", f"if=none,id=fixo,format=raw,file={t}/fixo.img", "-device", "virtio-blk-pci,drive=fixo"]
        if nome == "falha ao sincronizar o pendrive":
            # A escrita passa. So a ordem de guardar de vez recebe erro, em todas as tentativas.
            shutil.copy(f"{t}/fixo.img", f"{t}/pen.img")
            Path(t, "falha.conf").write_text('[inject-error]\nevent = "none"\niotype = "flush"\nerrno = "5"\n')
            extras += XHCI + ["-drive", f"if=none,id=pen,format=raw,cache=writeback,werror=report,file=blkdebug:{t}/falha.conf:{t}/pen.img", "-device", "usb-storage,bus=x.0,drive=pen"]
        gravado = None
        if re.search("gravar (.* )?em ", nome):
            tipo, gravado = GRAVA[nome.split("em ")[1]] if "do iniciador" not in nome else None, f"{t}/gravado.img"
            if tipo:
                with open(gravado, "wb") as f:
                    f.truncate(tipo[-1] << 20)
                faz("mkfs.vfat", *tipo[:-1], gravado)
                if "encher" in nome:
                    Path(t, "peso").write_bytes(b"p" * (3600 << 10))
                    faz("mcopy", "-i", gravado, f"{t}/peso", "::/peso")
            else:
                iniciador(t, gravado)
            extras += ["-drive", f"if=none,id=gravado,format=raw,file={gravado}", "-device"] + ([("usb-ehci" if "USB 2" in nome else "pci-ohci" if "AMD" in nome else "piix3-usb-uhci" if "Intel" in nome else "qemu-xhci") + ",id=x", "-device", "usb-storage,bus=x.0,drive=gravado"] if "pendrive" in nome else ["virtio-blk-pci,drive=gravado"])
        portas, baixado = {}, None
        if "baixar" in nome or "com arquivos" in nome:
            portas, baixado = site_seguro(t) if "baixar" in nome else {}, f"{t}/baixado.img"
            iniciador(t, baixado)
            extras += ["-drive", f"if=none,id=baixado,format=raw,file={baixado}", "-device", "virtio-blk-pci,drive=baixado"]
        copiado = f"{t}/copiado.img" if re.search("(Windows|exFAT) em", nome) else None
        if copiado:
            iniciador(t, copiado)
            extras += ["-drive", f"if=none,id=copiado,format=raw,file={copiado}", "-device", "virtio-blk-pci,drive=copiado"]
        g = ",logical_block_size=4096,physical_block_size=4096" if "4096" in nome else ""
        if nome == "FAT de setor 4096":
            disco_de_4096(t, f"{t}/a.img")
            shutil.copy(f"{t}/a.img", f"{t}/b.img")
            extras += ["-drive", f"if=none,id=a,format=raw,file={t}/a.img", "-device", "nvme,serial=4,drive=a" + g, "-device", "qemu-xhci,id=x", "-drive", f"if=none,id=b,format=raw,file={t}/b.img", "-device", "usb-bot,id=bot,bus=x.0", "-device", "scsi-hd,bus=bot.0,drive=b" + g]
        if nome == "cabo na outra placa":
            extras += ["-netdev", "user,id=fora", "-device", "e1000,netdev=fora,mac=52:54:00:12:34:57"]
        if "exFAT" in nome:
            grande = disco_exfat(t, 4096 if "4096" in nome else 512)
            if "estragados" in nome:
                sorte, bom = random.Random(6), Path(grande).read_bytes()
                dados = int.from_bytes(bom[88:92], "little") * 512
                tabela = int.from_bytes(bom[80:84], "little") * 512
                pastas = [dados + (int.from_bytes(bom[96:100], "little") - 2) * 4096] + sorted({m.start() // 4096 * 4096 for m in re.finditer(b"\x85[\x02-\x12]..[\x10\x20]\0", bom, re.S) if m.start() % 32 == 0})[:12]
                for n in range(ESTRAGADOS):
                    ruim = bytearray(bom)
                    for _ in range(1 + n * 8):
                        a, b = sorte.choice([(80, 112)] * (n % 4 == 0) + [(tabela, tabela + 4096)] + [(p, p + 1024) for p in pastas])
                        ruim[sorte.randrange(a, b)] = sorte.choice([0, 1, 0x7F, 0x85, 0xFF, sorte.randrange(256)])
                    Path(t, f"ex{n}.img").write_bytes(ruim)
                    extras += ["-drive", f"if=none,id=ex{n},format=raw,file={t}/ex{n}.img", "-device", f"virtio-blk-pci,drive=ex{n}"]
            else:
                extras += ["-drive", f"if=none,id=grande,format=raw,file={grande}", "-device"] + (["nvme,serial=3,drive=grande"] if "NVMe" in nome else ["qemu-xhci,id=x", "-device", *(["usb-bot,id=bot,bus=x.0", "-device", "scsi-hd,bus=bot.0,drive=grande" + g] if g else ["usb-storage,bus=x.0,drive=grande"])])
        if "do Windows" in nome:
            windows = disco_do_windows(t, 4096 if "4096" in nome else 512)
            if "estragados" in nome:
                sorte, bom = random.Random(5), Path(windows).read_bytes()
                tabela = int.from_bytes(bom[48:56], "little") * 4096
                for n in range(ESTRAGADOS):
                    ruim = bytearray(bom)
                    # O comeco, os registros do sistema, os dos arquivos e os indices das pastas
                    indices = [m.start() for m in re.finditer(b"INDX", bom)]
                    for _ in range(1 + n * 8):
                        a, b = sorte.choice([(11, 80)] * (n % 4 == 0) + [(tabela, tabela + 6 * 1024), (tabela + 64 * 1024, tabela + 80 * 1024)] + [(i, i + 4096) for i in indices[:8]])
                        ruim[sorte.randrange(a, b)] = sorte.choice([0, 1, 0x7F, 0x80, 0xFF, sorte.randrange(256)])
                    Path(t, f"win{n}.img").write_bytes(ruim)
                    extras += ["-drive", f"if=none,id=win{n},format=raw,file={t}/win{n}.img", "-device", f"virtio-blk-pci,drive=win{n}"]
            else:
                extras += ["-drive", f"if=none,id=windows,format=raw,file={windows}", "-device"] + (["nvme,serial=2,drive=windows" + g] if "NVMe" in nome else ["ich9-ahci,id=win", "-device", "ide-hd,bus=win.0,drive=windows"])
        # Como o disco principal esta ligado
        tipo = "virtio" if "antiga" in nome else next((k for k in ("IDE", "SATA", "NVMe") if k in nome and not any(p in nome for p in ("SSD", "Windows", "exFAT"))), "virtio")
        ligado = {"IDE": ["ide-hd,drive=disco"], "SATA": ["ich9-ahci,id=sata", "-device", "ide-hd,bus=sata.0,drive=disco"], "NVMe": ["nvme,serial=1,drive=disco"], "virtio": ["virtio-blk-pci,drive=disco"]}[tipo]
        if "Linux na internet" in nome:
            portas["@ECO"] = eco_la_fora(faltou)
        if "tomadas" in nome:
            portas["@TOMADAS"] = tomadas(faltou)
        if nome == "claude" or "rede em" in nome or "movimentada" in nome or "pacotes" in nome:
            ponte(boot, faltou, nome)
        disco = disco_gpt(f"{t}/disco", f"{t}/disco.img", "separados" in nome) if "GPT" in nome else f"format=raw,file=fat:rw:{t}/disco"
        if aparelhos:
            pendrive = disco_gpt(f"{t}/disco", f"{t}/pendrive.img")
            extras += [a.replace("{t}", t) for a in aparelhos]
            shutil.copy(f"{t}/pendrive.img", f"{t}/ssd.img")
            shutil.copy(f"{t}/pendrive.img", f"{t}/grande.img")
            antes = Path(f"{t}/pendrive.img").read_bytes()
        if "discos estragados" in nome:
            sorte = random.Random(2)
            comeco = 1 << 20  # da particao
            for n in range(1, ESTRAGOS + 1):
                subprocess.run(["cp", "--sparse=always", f"{t}/pendrive.img", f"{t}/ruim{n}.img"], check=True)
                with open(f"{t}/ruim{n}.img", "r+b") as f:
                    f.seek(comeco)
                    b = f.read(90)
                    tabela = int.from_bytes(b[14:16], "little") * 512
                    raiz = tabela + b[16] * int.from_bytes(b[36:40], "little") * 512
                    # O cabecalho da particao, a tabela de blocos, as pastas, ou a lista de particoes
                    onde, tam = [(comeco + 11, 40), (comeco + tabela, 600), (comeco + raiz, 256), (512, 700)][n % 4]
                    for _ in range(3 if n % 4 == 0 else 40):
                        f.seek(onde + sorte.randrange(tam))
                        f.write(bytes([sorte.choice([0, 1, 0x7F, 0x80, 0xFF, sorte.randrange(256)])]))
        if "sem mais nada" in nome:
            disco, ligado = pendrive, []
            extras += ["-drive", f"if=none,id=boot,{pendrive}"]
        # O QEMU esquece um disco quando o aparelho dele sai: um para cada vez
        if nome.startswith("por e tirar"):
            extras += [a for n in range(TROCAS + 1) for a in ("-drive", f"if=none,id=pen{n},readonly=on,{pendrive}")]
        shutil.copy(OVMF / "OVMF_VARS_4M.fd", f"{t}/vars.fd")
        cabo = Cabo(t, nome) if "movimentada" in nome or "pacotes" in nome or nome in ("baixar da internet", "programa Linux na internet") else None
        ligou, abriu = time.monotonic(), 0
        q = subprocess.Popen(
            ["qemu-system-x86_64", "-accel", "kvm", "-accel", "tcg", "-m", "5G" if "4 GB" in nome else "512", *(["-vga", video] if "x" not in video else ["-vga", "none", "-device", "VGA,edid=on,xres={},yres={}".format(*video.split("x"))]), "-display", "none",
             "-serial", "stdio", "-monitor", f"unix:{t}/monitor,server,nowait", "-qmp", f"unix:{t}/qmp,server,nowait", "-no-reboot",
             "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}/OVMF_CODE_4M.fd",
             "-drive", f"if=pflash,format=raw,file={t}/vars.fd",
             *(["-drive", "if=none,id=disco," + disco, "-device", *ligado] if ligado else []), *extras, *([] if tipo == "IDE" else ["-cpu", "max"]),
             *(cabo.opcoes() if cabo else ["-netdev", "user,id=rede"]), "-device", next((v for k, v in PLACAS.items() if k in nome), "virtio-net-pci") + ",netdev=rede"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        saida = b""

        def texto():
            # \f: a tela foi limpa
            return re.sub(r"\x1b\[[0-9;?=]*[A-Za-z]", "", saida.decode("latin-1").replace("\x1b[2J", "\f"))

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

        try:
            # Com video, o Pyxel escreve na tela, e a serial so mostra a UEFI
            if not espera("pyxel> " if video == "none" else "BdsDxe: loading", 0, 40):
                faltou.append("nao ligou")
            else:
                if video != "none" and not sozinho and "sem placa" in nome:
                    time.sleep(6)
                elif video != "none" and not sozinho:
                    q.stdin.write(b"uuu")
                    q.stdin.flush()
                    time.sleep(3)
                if "segurar u" in nome:
                    # O QEMU nao repete a tecla sozinho; quem repete e o Windows
                    with socket.socket(socket.AF_UNIX) as m:
                        m.connect(f"{t}/monitor")
                        for _ in range(40):
                            m.sendall(b"sendkey u 10\n")
                            time.sleep(0.03)
                for comando, resposta, *prazo in passos:
                    # O numero do disco em que se pode gravar
                    if isinstance(comando, str) and "@:" in comando:
                        comando = comando.replace("@", re.findall(r"\n +(\d)  FAT16", texto())[-1])
                    for k, v in portas.items():
                        if isinstance(comando, str):
                            comando = comando.replace(k, str(v))
                    desde = len(texto())
                    if isinstance(comando, Monitor):
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")
                            m.sendall(f"{comando}\n".encode())
                            time.sleep(0.2)
                    elif isinstance(comando, Mouse):
                        x, y, faz_la = comando
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")

                            def pede(o, pausa=0.03):
                                m.sendall(f"{o}\n".encode())
                                time.sleep(pausa)
                            if "lugar" in nome:
                                # O monitor nao sabe mandar a posicao: so o QMP
                                qmp(t, [{"type": "abs", "data": {"axis": e, "value": -(-v * 32767 // (tam - 1))}} for e, v, tam in (("x", x, 1280), ("y", y, 800))])
                            else:
                                # Ate o canto, e dali ate o lugar
                                for _ in range(14):
                                    pede("mouse_move -100 -100")
                                while x or y:
                                    pede(f"mouse_move {min(x, 100)} {min(y, 100)}")
                                    x, y = max(x - 100, 0), max(y - 100, 0)
                            time.sleep(0.2)
                            if os.environ.get("FOTOS"):
                                pede(f"screendump {Path(os.environ['FOTOS']).resolve()}/{na_foto(nome)}-{comando[0]}-{faz_la}.ppm", 0.7)
                            if faz_la == "clique":
                                pede("mouse_button 1", 0.1)
                                pede("mouse_button 0", 0.1)
                            elif faz_la:
                                for v in (1, 1, 1, -1):
                                    pede(f"mouse_move 0 0 {v}", 0.1)
                                if os.environ.get("FOTOS"):
                                    pede(f"screendump {Path(os.environ['FOTOS']).resolve()}/{na_foto(nome)}-rolou.ppm", 0.7)
                    elif isinstance(comando, list):
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")
                            for tecla in comando:
                                m.sendall(f"sendkey {tecla} 40\n".encode())
                                time.sleep(0.12)
                    elif comando == "ACASO":
                        sorte = random.Random(4)
                        pedacos = [b"open ", b"start ", b"back", b"close ", b"list ", b"find ", b"info ", b"ola", b"adivinha", b"conta 3 &", b"EFI", b"\t", b"\t", b"\r", b"\r", b"\r", b"\x1b[A", b"\x1b[B", b"\x1b[C", b"\x1b[D",
                                   b"\x1b[H", b"\x1b[F", b"\x1b[3~", b"\x1b[5~", b"\x1b[6~", b"\x7f", b"\x1b", b"\x03", b"\x1a", b'"', b"..", b"/", b"1", b"2", b"9999999999999999999999", b"&", b" ", b"help ", b"history", b"drivers", b"running", b"a" * 90, bytes([200]), b"\0"]
                        com_mouse = None
                        if "mouse" in nome:
                            com_mouse = socket.socket(socket.AF_UNIX)
                            com_mouse.connect(f"{t}/monitor")
                        for _ in range(500):
                            q.stdin.write(sorte.choice(pedacos))
                            q.stdin.flush()
                            espera(r"(?!)", 0, 0.05)
                            if com_mouse and sorte.random() < 0.4:
                                com_mouse.sendall(sorte.choice([f"mouse_move {sorte.randint(-300, 300)} {sorte.randint(-200, 200)}", "mouse_button 1", "mouse_button 0", "mouse_move 0 0 1", "mouse_move 0 0 -1"]).encode() + b"\n")
                        if com_mouse:
                            com_mouse.close()
                        # O primeiro fecha um programa na frente; o segundo sai do passo a passo
                        for _ in range(2):
                            q.stdin.write(b"\x03")
                            q.stdin.flush()
                            espera(r"(?!)", 0, 1)
                    elif isinstance(comando, Depressa):
                        q.stdin.write(f"{comando}\r".encode())
                        q.stdin.flush()
                    elif comando == "LUZ":
                        q.stdin.write(DEPOIS[:1900].encode())
                        q.stdin.flush()
                        time.sleep(random.Random(nome + os.environ.get("SORTE", "")).uniform(0, 1.2))
                        q.kill()
                        q.wait()
                    elif comando == "CALA":
                        cabo.anda = False
                        time.sleep(1)
                    elif comando == "SEGURA":
                        # O kernel repete sozinho uma tecla segura no USB
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")
                            m.sendall(b"sendkey x 1500\n")
                            time.sleep(1.6)
                    elif comando:
                        for letra in comando + "\r" * (len(comando) > 1 or comando.isdigit()):
                            q.stdin.write(letra.encode())
                            q.stdin.flush()
                            time.sleep(0.03)
                    inicio = time.monotonic()
                    # O fim da resposta pode ter sido estragado: a pessoa desiste com Esc, e tem que funcionar
                    if "pacotes" in nome and comando == "claude oi" and not espera(resposta, desde, 25):
                        q.stdin.write(b"\x1b")
                        q.stdin.flush()
                    if not espera(resposta, desde, max(20, prazo[0][1] if prazo else 0)):
                        faltou.append(f"'{comando}' sem resposta: {resposta}")
                        break
                    levou = time.monotonic() - inicio
                    abriu = abriu or time.monotonic() - ligou
                    if prazo and not prazo[0][0] <= levou <= prazo[0][1]:
                        faltou.append(f"'{comando}' levou {levou:.1f}s")
                espera(r"(?!)", 0, 1)
                if nome in DESLIGA:
                    # O QEMU fecha a serial um instante antes de terminar
                    try:
                        q.wait(3)
                    except subprocess.TimeoutExpired:
                        pass
                livres = [int(n) for n in re.findall(r"\n  (\d+) MB livres", texto())]
                if "Linux" in nome:
                    faltou += confere_linux(nome, texto())
                if (nome.startswith("por e tirar") and "programa" not in nome or nome == "programa enorme") and max(livres, default=0) - min(livres, default=9) > 0:
                    faltou.append(f"memoria perdida: {livres} MB livres")
                if aparelhos and "sem mais nada" not in nome and any(Path(f"{t}/{i}.img").read_bytes() != antes for i in ("pendrive", "ssd", "grande")):
                    faltou.append("o Pyxel escreveu em um disco")
                parada = "Pyxel parado" in texto()
                if video != "none" and precisa and q.poll() is None:
                    with socket.socket(socket.AF_UNIX) as m:
                        m.connect(f"{t}/monitor")
                        # Antes de ler a foto, que demora
                        momento = hora_da_maquina(m)
                        m.sendall(f"screendump {t}/foto.ppm\n".encode())
                        time.sleep(0.7)
                    foto = Foto(f"{t}/foto.ppm")
                    if os.environ.get("FOTOS"):
                        shutil.copy(f"{t}/foto.ppm", Path(os.environ["FOTOS"], na_foto(nome) + ".ppm"))
                    problemas = confere_tela(foto, momento, texto(), "limpar" in [p[0] for p in passos if isinstance(p[0], str)])
                    # Parado por um erro, o relogio tambem para
                    faltou += [p for p in problemas if not (parada and "relogio errado" in p)]
                if nome == "abre em 5 segundos" and abriu > 5:
                    faltou.append(f"abriu em {abriu:.1f}s")
                if not precisa and sozinho:
                    espera(r"(?!)", 0, 5)
                    if "fora da UEFI" in texto():
                        faltou.append("devia ter ficado na UEFI")
                faltou += [p for p in precisa if not re.search(p, texto())]
                if precisa and "a luz" not in nome and (q.poll() is not None) != (nome in DESLIGA):
                    faltou.append("desligou sozinha, ou nao desligou quando devia")
        finally:
            q.kill()
            q.wait()
        if nome.startswith("tirar o pendrive ao "):
            for n, esperado in [(1, b"lado A\r\n"), (2, b"lado B\r\n")]:
                if subprocess.run(["mtype", "-i", f"{t}/p{n}.img", "::/nota.txt"], capture_output=True).stdout != esperado:
                    faltou.append(f"nota.txt do pendrive {n} sumiu ou mudou")
        if nome == "falha ao sincronizar o pendrive":
            if subprocess.run(["mtype", "-i", f"{t}/fixo.img", "::/origem.txt"], capture_output=True).stdout != b"salvo\r\n":
                faltou.append("o original sumiu ou mudou")
        if copiado and not faltou:
            faz("fsck.vfat", "-n", copiado)
            certo = {"partido.txt": b"".join(f"pedaco {n} ".encode().ljust(4095, b".") + b"\n" for n in range(600)), "buracos.txt": b"comeco\n".ljust(3 << 20, b"\0") + b"fim depois do buraco\n",
                     "Users/Bruno/Um Documento Comprido.txt": LIVRO.encode("latin-1"), "Users/Bruno/Lição de São João.txt": b"com acentos no nome\n", **{f"muitos/arquivo numero {n}.txt": f"sou o {n}\n".encode() for n in range(400) if n % 3}}
            faltou += [f"{n} copiado com erro" for n, c in certo.items() if subprocess.run(["mtype", "-i", copiado, f"::/{n}"], capture_output=True).stdout != c]
        if baixado and not faltou:
            livro = LIVRO.encode("latin-1")
            certo = {"dados/testa/um.txt": b"outro", "dados/testa/sempre.txt": b"s" * 5000, "dados/testa/grande.bin": bytes((i * i >> 7) & 255 for i in range(1_500_000))} if "arquivos" in nome else {"grande.bin": GRANDE} if "em " in nome else {"livro.txt": livro, "grande.bin": GRANDE, "baixados/livro.txt": livro, "outro nome.txt": livro, "partes.txt": livro}
            if (r := subprocess.run(["fsck.vfat", "-n", baixado], capture_output=True, text=True)).returncode or "eclaim" in r.stdout:
                faltou.append(f"fsck: {r.stdout}")
            ha = lambda n: subprocess.run(["mtype", "-i", baixado, f"::/{n}"], capture_output=True).stdout
            faltou += [f"{n} baixado com erro" for n, c in certo.items() if ha(n) != c]
            faltou += [f"sobrou {n}" for n in ("cortado", "nada.txt", "devagar") if ha(n)]
        if gravado and not faltou:
            faltou += gemeo.confere(gravado, t) if gemeo else confere_inteiro(gravado, texto()) if "encher" in nome or "a luz" in nome else confere_gravado(gravado)
        return nome, faltou, texto()


def so_rust():
    """O kernel e 100% Rust: sem outra linguagem e sem biblioteca de fora."""
    outros = [str(a.relative_to(RAIZ)) for p in ("src", "programas/src", "linux/programas/nucleo/src") for a in (RAIZ / p).rglob("*") if a.is_file() and a.suffix != ".rs"]
    pacotes = re.findall(r'^name = "(.+)"', (RAIZ / "Cargo.lock").read_text(), re.M)
    return outros + [p for p in pacotes if p not in ("meu-so", "pyxel-nucleo")]


def na_foto(nome):
    """O nome do caso, como nome de arquivo."""
    return nome.replace(" ", "-").replace("/", "-")


def main():
    if not EFI.exists():
        sys.exit(__doc__)
    if fora := so_rust():
        sys.exit(f"FALHOU o kernel tem que ser 100% Rust, e achei: {fora}")
    ambiente = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
    subprocess.run(["cargo", "build", "-q", "--release", "--locked", "--target", "x86_64-unknown-none"], cwd=RAIZ / "programas", env=ambiente, check=True)
    falhou = False
    # O leitor de mouses roda tambem fora do kernel, para provar muitos formatos depressa
    with tempfile.TemporaryDirectory() as t:
        faz("rustc", "--edition", "2021", "-o", f"{t}/mouse", str(RAIZ / "testes/mouse.rs"))
        faz(f"{t}/mouse")
    casos = [c for c in CASOS if any(a == f"={c}" or a in c for a in sys.argv[1:] if a[:1] != "-")] or list(CASOS)
    if any("Linux" in c for c in casos):
        compila_linux()
    de_novo = []
    with ThreadPoolExecutor(min(8, (os.cpu_count() or 2) // 2)) as p:
        for nome, faltou, texto in p.map(roda, casos):
            print(f"{'FALHOU' if faltou else 'ok    '} {nome}")
            if faltou or "-v" in sys.argv:
                print("   faltou:", faltou)
                print("   | " + texto[-2500:].replace("\r", "").replace("\n", "\n   | "))
            if faltou and "--de-novo" in sys.argv:
                de_novo.append(nome)
            else:
                falhou |= bool(faltou)
    # Em um computador lento e ocupado, a rede de mentira perde pacotes demais. Sozinho, o caso tem que passar duas vezes seguidas.
    for nome in de_novo:
        faltou = roda(nome)[1] or roda(nome)[1]
        print(f"{'FALHOU DE NOVO' if faltou else '::warning::falhou, e sozinho passou duas vezes:'} {nome} {faltou or ''}")
        falhou |= bool(faltou)
    sys.exit(falhou)


if __name__ == "__main__":
    main()
