#!/usr/bin/env python3
"""Compacta uma imagem de disco para o gravador: empacotar.py IMAGEM SAIDA NIVEL

Saem SAIDA.001, SAIDA.002... No fim da ultima parte vao a marca PYXELPEN, o tamanho
da imagem e o SHA-256 dela. As partes sao pequenas para caber em qualquer envio.
"""
import hashlib, struct, subprocess, sys

PARTE = 24_000_000
imagem, saida, nivel = sys.argv[1:4]
soma = hashlib.sha256()
tamanho = 0
with open(imagem, "rb") as f:
    while bloco := f.read(1 << 22):
        soma.update(bloco)
        tamanho += len(bloco)
assert tamanho % (1 << 20) == 0, "a imagem precisa ter um numero inteiro de MB"

pronto = subprocess.run(["zstd", "-T0", f"-{nivel}", "-c", imagem], check=True, stdout=subprocess.PIPE).stdout
pronto += b"PYXELPEN" + struct.pack("<Q", tamanho) + soma.digest()
# Uma sobra menor que o rodape o deixaria dividido entre duas partes
if 0 < len(pronto) % PARTE < 48:
    PARTE -= 1_000_000
for i in range(0, len(pronto), PARTE):
    with open(f"{saida}.{i // PARTE + 1:03}", "wb") as f:
        f.write(pronto[i:i + PARTE])
