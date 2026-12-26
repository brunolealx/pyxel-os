#!/usr/bin/env python3
"""Testa o kernel no QEMU: abre uma maquina por caso, digita e le a serial. So usa discos temporarios.

Compile antes: cargo build --release --target x86_64-unknown-uefi
O caso do disco GPT precisa do gdisk, do dosfstools e do mtools.
Com FOTOS=pasta, guarda la as fotos das telas. Com -v, mostra tudo. Outras palavras escolhem os casos.
"""
import hashlib, hmac, os, random, re, select, shutil, socket, subprocess, sys, tempfile, threading, time
from datetime import datetime, timezone
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
EFI = Path(os.environ.get("CARGO_TARGET_DIR", RAIZ / "target")) / "x86_64-unknown-uefi/release/meu-so.efi"
TESTA = RAIZ / "programas/target/x86_64-unknown-none/release/testa"
OVMF = Path("/usr/share/OVMF")
SAIU = ["fora da UEFI", "GDT, TSS e IDT proprias", "pilha propria", "tabelas de pagina proprias",
        r"[1-9]\d* MB livres, [1-9]\d* MB deles recuperados", "ponto de parada capturado", "timer e teclado proprios", "Pyxel no comando"]

# Teclas pelo codigo fisico, como o QEMU chama: no ABNT2, `semicolon` e o c cedilha e `ro` e a barra
TECLADO = "e c o spc shift-o i shift-minus 7 shift-7 ro shift-ro slash less x backspace kp_5 caps_lock a caps_lock b ret".split()

# Um arquivo de varios blocos, com nome longo e acento, para seguir a corrente do FAT ate o fim
LIVRO = "".join(f"linha {n} do livro\n" for n in range(3000)) + "fim do livr\N{LATIN SMALL LETTER O WITH TILDE}\n"
RESPOSTA = "Oi, Bruno! " + "Uma resposta comprida, para quebrar linhas. " * 9 + "\nPronto."
LER = [("arquivos", r"pasta  EFI\r+\n(.*\n)* +\d+  Um livro comprido.txt"), ("arquivos efi/boot", r"\d{5}  BOOTX64.EFI"), ("arquivos nada", "Nao achei essa pasta"),
       ("mostra curto.txt", r"\nso isto\r"), ("mostra um livro comprido.txt", r"linha 2999 do livro\r\nfim do livr\?\r"), ("mostra efi", "Nao achei esse arquivo"),
       ("mostra efi\\boot\\bootx64.efi", "nao e de texto")]

# O programa `testa` erra de proposito: o que ele tenta, e o que o kernel diz
ERROS = {"kernel": "falha de pagina: mexeu em 0x100000,", "nulo": "falha de pagina: mexeu em 0x0,", "longe": r"(protecao geral|mexeu em 0x8000000000000000)",  # sem KVM, o QEMU da a segunda
         "codigo": "0x4000[0-9a-f]+ e dele, mas",
         "executa": "0x40[0-9a-f]+ e dele, mas", "porta": "protecao geral", "cli": "protecao geral", "syscall": "instrucao invalida", "passo": r"vetor 1\)",
         "falsa": "protecao geral", "divide": "divisao por zero", "pilha": "a pilha dele estourou"}
RODA = lambda qual, resposta: (f"rodar testa {qual}", resposta + r"(.*\n)*pyxel> ")
LIXOS = 24


class Monitor(str):
    """Um passo que e uma ordem para o QEMU, como ligar e desligar um aparelho."""


XHCI = ["-device", "qemu-xhci,id=x"]
PENDRIVE = ["-drive", "if=none,id=pen,format=raw,readonly=on,file={t}/pendrive.img"]
NO_USB = ["-device", "usb-storage,bus=x.0,drive=pen,id=p"]
TECLADO_USB = ["-device", "usb-kbd,bus=x.0,id=k"]
SEM_PS2 = ["-machine", "pc,i8042=off"]
SSD = ["-drive", "if=none,id=ssd,format=raw,file={t}/pendrive.img"]
LER_PENDRIVE = [("arquivos pendrive", r"pasta  programas\r+\n(.*\n)* +\d+  Um livro comprido.txt"), ("mostra pendrive/curto.txt", r"\nso isto\r"),
                ("mostra pendrive/um livro comprido.txt", r"linha 2999 do livro\r\nfim do livr\?\r"), ("rodar pendrive/programas/testa codigo7", "codigo 7"), ("arquivos pendrive2", "Nao achei essa pasta")]
LENTO = ["-drive", "if=none,id=pen,format=raw,readonly=on,file={t}/pendrive.img,throttling.bps-read=20000"]
LER_SSD = [(c.replace("pendrive", "ssd"), r) for c, r in LER_PENDRIVE]
TROCAS = 24
ESTRAGOS = 16
TIRA_E_POE = [p for n in range(2, TROCAS + 1) for p in [(Monitor("device_del p"), r"\[usb: saiu pendrive"), (Monitor(f"device_add usb-storage,bus=x.0,drive=pen{n},id=p"), r"\[usb: pendrive"),
                                                       ("mostra pendrive/curto.txt", r"\nso isto\r")]]
# Os aparelhos a mais de cada caso
APARELHOS = {
    "sem o timer antigo": ["-machine", "pc,pit=off"],
    "teclado USB": SEM_PS2 + XHCI + TECLADO_USB,
    "teclado USB com tela": SEM_PS2 + XHCI + TECLADO_USB,
    "teclado USB para um programa": SEM_PS2 + XHCI + TECLADO_USB,
    "pendrive": XHCI + PENDRIVE + NO_USB,
    "pendrive no USB 2": ["-device", "nec-usb-xhci,id=x,p3=0"] + PENDRIVE + NO_USB,
    "abre pelo pendrive, sem mais nada": SEM_PS2 + XHCI + TECLADO_USB + ["-device", "usb-storage,bus=x.0,drive=boot,bootindex=0"],
    "atras de hubs": SEM_PS2 + XHCI + ["-device", "usb-hub,bus=x.0,port=1,id=h1", "-device", "usb-hub,bus=x.0,port=1.3,id=h2", "-device", "usb-kbd,bus=x.0,port=1.3.2,id=k"] + PENDRIVE + ["-device", "usb-storage,bus=x.0,port=1.1,drive=pen,id=p"],
    "por e tirar": SEM_PS2 + XHCI,
    "tirar no meio da leitura": XHCI + LENTO + NO_USB + TECLADO_USB,
    "por e tirar com um programa na frente": SEM_PS2 + XHCI,
    "SSD NVMe": SSD + ["-device", "nvme,serial=1,drive=ssd"],
    "SSD NVMe que le pouco por vez": SSD + ["-device", "nvme,serial=1,drive=ssd,mdts=1"],
    "SSD NVMe com pendrive": XHCI + PENDRIVE + NO_USB + ["-drive", "if=none,id=grande,format=raw,file={t}/grande.img", "-drive", "if=none,id=ssd,format=raw,file={t}/ssd.img",
        "-device", "nvme,serial=1,id=n", "-device", "nvme-ns,bus=n,drive=grande,nsid=1,logical_block_size=4096,physical_block_size=4096", "-device", "nvme-ns,bus=n,drive=ssd,nsid=3"],
    "discos estragados": ["-device", "nvme,serial=1,id=n"] + [a for n in range(1, ESTRAGOS + 1) for a in ("-drive", f"if=none,id=ruim{n},format=raw,file={{t}}/ruim{n}.img", "-device", f"nvme-ns,bus=n,drive=ruim{n},nsid={n}")],
    "abre pelo SSD, sem mais nada": ["-device", "nvme,serial=1,drive=boot,bootindex=0"],
    "dois controladores e aparelhos estranhos": XHCI + ["-device", "nec-usb-xhci,id=y", "-device", "usb-ehci", "-device", "usb-tablet,bus=x.0", "-device", "usb-kbd,bus=y.0"] + PENDRIVE
        + ["-device", "usb-bot,bus=y.0,id=b", "-device", "scsi-cd,bus=b.0,lun=0", "-device", "scsi-hd,bus=b.0,lun=1,drive=pen"],
}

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
    "abre em 5 segundos": ("std", [(None, "pyxel> ")], SAIU),
    "abre sozinho": ("std", [(None, "pyxel> "), ("sobre", "No comando: o kernel"), ("oi", "Oi, Bruno"), ("kernel", "ja esta no kernel")], SAIU + ["PYXEL OS - v"]),
    "rede": ("none", [("kernel", "pyxel> "), ("rede", "Estamos na rede"), ("rede", r"IP recebido: 10\.0\.2\.15\r"), ("memoria", "MB livres")], SAIU + [r"Placa 52:54:00:12:34:56"]),
    "claude": ("std", [(None, "pyxel> "), ("claude oi", r"Pronto\.\r"), ("claude", "voce> "), ("tudo bem?", r"Pronto\.\r"), ("novo", "Conversa nova"), ("demora", "pensando"), ("\x1b", "Cancelado"),
                       ("erro", "aviso da ponte"), ("sair", "pyxel> "), ("eco fim", r"\n  fim")], SAIU),
    "sem ponte": ("none", [("kernel", "pyxel> "), ("claude oi", "A ponte com o Claude nao esta aberta")], SAIU),
    "arquivos em IDE": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "arquivos em GPT, FAT32 e IDE": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "segurar u fica na UEFI": ("std", [(None, "")], []),
    "arquivos": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "arquivos em GPT e FAT32": ("none", [("kernel", "pyxel> ")] + LER, SAIU),
    "programas": ("std", [(None, "pyxel> "), ("programas", r"testa  \(do disco\)"), ("rodar ola", "Ola, Bruno!(.*\\n)*pyxel> "), ("rodar ola Fulano de Tal", "Ola, Fulano de Tal!"),
                          ("rodar", "Diga qual"), ("rodar nada", "Nao achei esse programa"), ("rodar adivinha", "numero> "), ("abc", "nao e um numero(.*\\n)*.*numero> "), ("0", "E maior que 0"),
                          ("101", "E menor que 101"), ("\x03", r"adivinha parado\](.*\n)*pyxel> "), ("eco fim", r"\n  fim")], SAIU),
    "programa certo": ("none", [("kernel", "pyxel> ")] + [RODA("certo", "acentua\u00c3\u00a7\u00c3\u00a3o\\[2J\r+\n  tudo certo")] * 3 + [("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa", "tudo certo"]),
    "programa errado": ("none", [("kernel", "pyxel> ")] + [RODA(q, e) for q, e in ERROS.items()] + [RODA("panico", "de proposito(.*\\n)*.*codigo 101"), RODA("codigo7", "codigo 7"), RODA("certo", "tudo certo")], SAIU),
    "programa que nao para": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), ("\x03", r"testa parado\]"), ("rodar testa dorme", "dormindo"), ("\x03", r"testa parado\]"),
                                       ("rodar testa chama", "chamando"), ("\x03", r"testa parado\]"), ("rodar testa letra", "esperando"), ("k", "veio k"), ("\x03", r"testa parado\]"), ("rodar testa laco", "rodando"), (["ctrl-c"], r"testa parado\]"), ("eco fim", r"\n  fim")], SAIU),
    # A letra chega no meio do que os programas escrevem, e a foto confere que a linha digitada continuou inteira
    "varios programas": ("std", [(None, "pyxel> "), ("abertos", "Nenhum programa"), ("rodar conta 4 &", r"conta rodando atras, com o numero 1\]"), ("rodar conta 60 &", "com o numero 2"),
                                 (["e", "c", "o", "spc", "a", "b"], r"\[1 conta\] 4"), (["backspace", "c", "ret"], r"\n  ac\r"), ("abertos", r"\n   2  conta +\d+ KB  dormindo"),
                                 ("rodar ola", r"Ola, Bruno!(.*\n)*pyxel> "), ("rodar adivinha", r"numero> (.*\n)*.*\[2 conta\] \d+\r\n  numero> "), ("0", "E maior que 0"),
                                 (["ctrl-z"], "adivinha foi para tras, com o numero 1"), ("eco livre", r"\n  livre"), ("frente 1", r"\n  numero> $"), ("101", "E menor que 101"), ("\x03", r"adivinha parado\]"),
                                 ("parar", r"\[2 conta parado\]"), ("abertos", "Nenhum programa"), ("parar 2", "Diga o numero"), ("frente", "Diga o numero"), ("eco fim", r"\n  fim")], SAIU + [r"\[1 conta terminou\]"]),
    "programas que disputam": ("none", [("kernel", "pyxel> ")] + [("rodar testa laco &", "rodando atras")] * 2 + [(f"rodar testa mistura {n} &", "rodando atras") for n in (1, 2, 3)]
                               + [("eco livre", r"\n  livre", (0, 1)), ("", r"(mistura \d certa[\s\S]*){3}"), ("rodar testa certo", "tudo certo"), ("rodar testa chama &", "chamando"),
                                  ("eco livre", r"\n  livre", (0, 1)), ("abertos", r"1  testa .*rodando\r\n(.*\n)*.* 3  testa")]
                               + [(f"parar {n}", rf"\[{n} testa parado\]") for n in (1, 2, 3)] + [("abertos", "Nenhum programa"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "programa errado atras": ("none", [("kernel", "pyxel> "), ("rodar testa laco &", "com o numero 1")] + [(f"rodar testa {q} &", r"\[2 testa\] \[programa\] (.*\n)*.*" + e + r"(.*\n)*.*\[2 testa parado; o kernel continua") for q, e in ERROS.items()]
                              + [("rodar testa codigo7 &", "2 testa terminou com o codigo 7"), ("rodar testa letra &", "espera voce digitar. Use: frente 2"), ("frente 2", ""), ("k", "veio k"),
                                 ("\x03", r"testa parado\]"), ("abertos", r"1  testa .*rodando"), ("eco fim", r"\n  fim")], SAIU),
    "programas demais": ("none", [("kernel", "pyxel> ")] + [("rodar testa laco &", f"com o numero {n}\\]") for n in range(1, 16)] + [("rodar ola", "programas demais"), ("eco livre", r"\n  livre")]
                         + [(f"parar {n}", rf"\[{n} testa parado\]") for n in range(1, 16)] + [("rodar ola", "Ola, Bruno"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "programa estragado": ("none", [("kernel", "pyxel> "), ("rodar curto.txt", "nao e um programa")] + [(f"rodar lixo{n}", r"\n(.*\n)*pyxel> ") for n in range(LIXOS)]
                           + [RODA("certo", "tudo certo"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "sem o timer antigo": ("none", [("kernel", "pyxel> "), ("prova tempo", "passaram 3 segundos", (2.8, 4)), ("rodar testa laco &", "rodando atras"), ("eco livre", r"\n  livre", (0, 1)), ("parar", "testa parado"),
                                    (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "teclado USB": ("none", [("kernel", "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU + [r"controlador 1b36:000d ligado", r"\[usb: teclado"]),
    "teclado USB com tela": ("std", [(None, "pyxel> "), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), (Monitor("sendkey x 1500"), "x{20,60}$"), (["ret"], "nao reconhecido")], SAIU),
    "teclado USB para um programa": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), (["ctrl-c"], r"testa parado\]"), ("rodar adivinha", "numero> "), (["ctrl-z"], "foi para tras"), ("eco fim", r"\n  fim")], SAIU),
    "pendrive": ("std", [(None, "pyxel> "), ("placas", r"no USB: pendrive QEMU USB HARDDRIVE \(USB 3.*\n(.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE + [("arquivos", "pasta  EFI")], SAIU),
    "pendrive no USB 2": ("none", [("kernel", "pyxel> "), ("placas", r"no USB: pendrive .*USB 2.*\n(.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE, SAIU),
    "abre pelo pendrive, sem mais nada": ("std", [(None, "pyxel> "), ("arquivos", "pasta  EFI"), (TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), ("mostra curto.txt", r"\nso isto\r"), ("rodar testa codigo7", "codigo 7")], SAIU),
    "atras de hubs": ("none", [("kernel", "pyxel> "), ("placas", r"no USB: hub.*\n(.*\n)*.*no USB: hub")] + LER_PENDRIVE + [(TECLADO, r"\n  Oi_7&/\?;\\5Ab\r"), (Monitor("device_del h2"), r"saiu hub"), (Monitor("device_del h1"), r"saiu hub"),
                      ("placas", r"virtio|rede"), ("arquivos pendrive", "Nao achei essa pasta")], SAIU),
    "por e tirar": ("std", [(None, "pyxel> "), ("memoria", r"\d+ MB livres"), (["a"], ""), (Monitor("device_add usb-kbd,bus=x.0,id=k"), r"\[usb: teclado"), (["e", "c", "o", "spc", "d"], "eco d"),
                            (Monitor("device_add usb-storage,bus=x.0,drive=pen1,id=p"), r"\[usb: pendrive"), (["e", "ret"], r"\n  de\r")] + TIRA_E_POE + [("memoria", r"\d+ MB livres"),
                            (Monitor("device_del k"), "saiu teclado"), ("prova memoria", "memoria certa|Pyxel parado"), ("eco fim", r"\n  fim")], SAIU + ["memoria certa"]),
    "tirar no meio da leitura": ("none", [("kernel", "pyxel> "), ("mostra pendrive/um livro comprido.txt", ""), (Monitor("info status"), ""), (Monitor("device_del p"), "Nao achei esse arquivo"), ("eco fim", r"\n  fim"),
                                 (["a", "ret"], "nao reconhecido"), ("arquivos pendrive", "Nao achei essa pasta")], SAIU + ["saiu pendrive"]),
    "por e tirar com um programa na frente": ("none", [("kernel", "pyxel> "), ("rodar testa laco", "rodando"), (Monitor("device_add usb-kbd,bus=x.0,id=k"), r"\[usb: teclado"), (["ctrl-c"], r"testa parado\]"),
                                              ("eco fim", r"\n  fim")], SAIU),
    "dois controladores e aparelhos estranhos": ("none", [("kernel", "pyxel> "), ("placas", r"USB antigo(.*\n)*.*ainda nao sei usar, (.*\n)*  pendrive de 80 MB")] + LER_PENDRIVE + [(TECLADO, r"\n  Oi_7&/\?;\\5Ab\r")], SAIU),
    "SSD NVMe": ("std", [(None, "pyxel> "), ("placas", r"disco NVMe(.*\n)*  SSD NVMe de 80 MB")] + LER_SSD * 8 + [("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "SSD NVMe que le pouco por vez": ("none", [("kernel", "pyxel> ")] + LER_SSD, SAIU),
    "SSD NVMe com pendrive": ("none", [("kernel", "pyxel> "), ("placas", r"  pendrive de 80 MB\r\n  SSD NVMe de 80 MB\r\npyxel")] + LER_SSD + LER_PENDRIVE, SAIU),
    "abre pelo SSD, sem mais nada": ("std", [(None, "pyxel> "), ("arquivos", "pasta  EFI"), ("mostra curto.txt", r"\nso isto\r"), ("rodar testa codigo7", "codigo 7"), ("reiniciar", "Reiniciando")], SAIU),
    "discos estragados": ("none", [("kernel", "pyxel> ")] + [(f"{c} ssd{n}/{a}", r"\n(.*\n)*pyxel> $") for n in range(1, ESTRAGOS + 1) for c, a in (("arquivos", ""), ("mostra", "um livro comprido.txt"), ("arquivos", "efi/boot"))]
                          + [("mostra curto.txt", r"\nso isto\r"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    # Quatro vezes, porque a memoria do arquivo tem que voltar
    "programa enorme": ("none", [("kernel", "pyxel> "), ("memoria", r"\d+ MB livres")] + [("rodar enorme codigo7", "codigo 7")] * 4 + [("memoria", r"\d+ MB livres"), ("prova memoria", "memoria certa|Pyxel parado")], SAIU + ["memoria certa"]),
    "placas": ("none", [("kernel", "pyxel> "), ("placas", r"disco virtio de \d+ MB")], SAIU + ["1af4:1000  rede", "1af4:1001  disco"]),
    "desligar": ("std", [(None, "pyxel> "), ("sair", "desligando")], SAIU),
    "sem placa virtio": ("std", [(None, "")], []),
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
        # O QEMU entrega o relogio em UTC
        atraso = (momento - datetime.strptime(relogio, "%d/%m/%Y %H:%M:%S")).total_seconds()
        if not -1 <= atraso <= 3:
            faltou.append(f"relogio errado: {relogio}, {atraso:.1f}s de atraso")
    except ValueError:
        faltou.append(f"relogio ilegivel: {relogio!r}")
    return faltou


def ponte(pasta, problemas):
    """Faz o papel do Ponte.exe, com o protocolo de ponte/README.md."""
    senha = os.urandom(32).hex()
    porta = socket.create_server(("127.0.0.1", 0))
    Path(pasta, "ponte.txt").write_text(f"10.0.2.2:{porta.getsockname()[1]}\n{senha}\n")
    # Como cada pergunta tem que chegar: C continua a conversa, N comeca outra
    certos = [("N", b"oi"), ("C", b"tudo bem?"), ("N", b"demora"), ("C", b"erro")]

    def atende():
        for modo, texto in certos:
            c, _ = porta.accept()
            with c, c.makefile("rb") as f:
                sorteado = os.urandom(16).hex()
                c.sendall(f"PYXEL1 {sorteado}\n".encode())
                cabeca = f.read(72).decode().split()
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


def disco_gpt(pasta, imagem):
    """Um disco como o de um pendrive de verdade: GPT, com uma particao FAT32."""
    def faz(*args):
        subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    with open(imagem, "wb") as f:
        f.truncate(80 << 20)
    faz("sgdisk", "-n", "1:2048:+70M", "-t", "1:ef00", imagem)
    faz("mkfs.vfat", "-F", "32", "-n", "PYXEL", "--offset", "2048", imagem, str(70 << 10))
    faz("mcopy", "-s", "-i", f"{imagem}@@1M", *map(str, Path(pasta).iterdir()), "::/")
    return f"format=raw,file={imagem}"


DESLIGA = {"reiniciar", "desligar", "abre pelo SSD, sem mais nada"}
COM_ARQUIVOS = ("SSD", "arquivos", "pendrive", "hubs", "tirar", "controladores")


def roda(nome):
    video, passos, precisa = CASOS[nome]
    # Sozinho, o Pyxel entra direto no kernel; os outros casos pedem para ficar na UEFI
    sozinho = bool(passos) and passos[0][0] is None
    with tempfile.TemporaryDirectory() as t:
        boot = Path(t, "disco/EFI/BOOT")
        boot.mkdir(parents=True)
        shutil.copy(EFI, boot / "BOOTX64.EFI")
        faltou = []
        extra = APARELHOS.get(nome, [])
        if "programa" in nome or extra:
            pasta = Path(t, "disco/programas")
            pasta.mkdir()
            shutil.copy(TESTA, pasta / "testa")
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
        if nome == "claude":
            ponte(boot, faltou)
        disco = disco_gpt(f"{t}/disco", f"{t}/disco.img") if "GPT" in nome else f"format=raw,file=fat:rw:{t}/disco"
        if extra:
            pendrive = disco_gpt(f"{t}/disco", f"{t}/pendrive.img")
            extra = [a.replace("{t}", t) for a in extra]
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
            disco = f"if=none,id=boot,{pendrive}"
        # O QEMU esquece um disco quando o aparelho dele sai: um para cada vez
        pendrives = [a for n in range(TROCAS + 1) for a in ("-drive", f"if=none,id=pen{n},readonly=on,{pendrive}")] if nome == "por e tirar" else []
        shutil.copy(OVMF / "OVMF_VARS_4M.fd", f"{t}/vars.fd")
        ligou, abriu = time.monotonic(), 0
        q = subprocess.Popen(
            ["qemu-system-x86_64", "-accel", "kvm", "-accel", "tcg", "-m", "5G" if "4 GB" in nome else "512", *(["-vga", video] if "x" not in video else ["-vga", "none", "-device", "VGA,edid=on,xres={},yres={}".format(*video.split("x"))]), "-display", "none",
             "-serial", "stdio", "-monitor", f"unix:{t}/monitor,server,nowait", "-no-reboot",
             "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}/OVMF_CODE_4M.fd",
             "-drive", f"if=pflash,format=raw,file={t}/vars.fd",
             *(["-drive", disco] if "sem mais nada" in nome else ["-drive", "if=none,id=disco," + disco, "-device", ("ide-hd" if "IDE" in nome else "virtio-blk-pci") + ",drive=disco"]),
             *([] if "IDE" in nome else ["-cpu", "max"]),
             "-netdev", "user,id=rede", "-device", ("e1000" if nome == "sem placa virtio" else "virtio-net-pci") + ",netdev=rede", *extra, *pendrives],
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

        try:
            # Com video, o Pyxel escreve na tela, e a serial so mostra a UEFI
            if not espera("pyxel> " if video == "none" else "BdsDxe: loading", 0, 40):
                faltou.append("nao ligou")
            else:
                if video != "none" and not sozinho:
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
                    desde = len(texto())
                    if isinstance(comando, Monitor):
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")
                            m.sendall(f"{comando}\n".encode())
                            time.sleep(0.2)
                    elif isinstance(comando, list):
                        with socket.socket(socket.AF_UNIX) as m:
                            m.connect(f"{t}/monitor")
                            for tecla in comando:
                                m.sendall(f"sendkey {tecla} 40\n".encode())
                                time.sleep(0.12)
                    elif comando:
                        for letra in comando + "\r" * (len(comando) > 1 or comando.isdigit()):
                            q.stdin.write(letra.encode())
                            q.stdin.flush()
                            time.sleep(0.03)
                    inicio = time.monotonic()
                    if not espera(resposta, desde, 20):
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
                if nome in ("por e tirar", "programa enorme") and max(livres, default=0) - min(livres, default=9) > 0:
                    faltou.append(f"memoria perdida: {livres} MB livres")
                if extra and "sem mais nada" not in nome and any(Path(f"{t}/{i}.img").read_bytes() != antes for i in ("pendrive", "ssd", "grande")):
                    faltou.append("o Pyxel escreveu em um disco")
                parada = "Pyxel parado" in texto()
                if video != "none" and precisa and q.poll() is None:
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
                if nome == "abre em 5 segundos" and abriu > 5:
                    faltou.append(f"abriu em {abriu:.1f}s")
                if not precisa and sozinho:
                    espera(r"(?!)", 0, 5)
                    if "fora da UEFI" in texto():
                        faltou.append("devia ter ficado na UEFI")
                faltou += [p for p in precisa if not re.search(p, texto())]
                if precisa and (q.poll() is not None) != (nome in DESLIGA):
                    faltou.append("desligou sozinha, ou nao desligou quando devia")
        finally:
            q.kill()
            q.wait()
        return nome, faltou, texto()


def main():
    if not EFI.exists():
        sys.exit(__doc__)
    ambiente = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
    subprocess.run(["cargo", "build", "-q", "--release", "--locked", "--target", "x86_64-unknown-none"], cwd=RAIZ / "programas", env=ambiente, check=True)
    falhou = False
    casos = [c for c in CASOS if any(a in c for a in sys.argv[1:] if a != "-v")] or list(CASOS)
    with ThreadPoolExecutor(min(8, (os.cpu_count() or 2) // 2)) as p:
        for nome, faltou, texto in p.map(roda, casos):
            print(f"{'FALHOU' if faltou else 'ok    '} {nome}")
            if faltou or "-v" in sys.argv:
                print("   faltou:", faltou)
                print("   | " + texto[-2500:].replace("\r", "").replace("\n", "\n   | "))
            falhou |= bool(faltou)
    sys.exit(falhou)


if __name__ == "__main__":
    main()
