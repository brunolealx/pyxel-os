#!/usr/bin/env python3
"""Refaz src/kernel/raizes.rs: as autoridades em que o Pyxel confia para o HTTPS.

Sao as maiores da lista da Mozilla, que vem no pacote `certifi` do Python. Para atualizar:
pip install --upgrade certifi cryptography, e python3 testes/raizes.py
"""
import re, sys
from datetime import datetime, timezone
from pathlib import Path

import certifi
from cryptography import x509
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec, rsa

QUEM = r"ISRG|Internet Security Research|Let's Encrypt|Google Trust|GlobalSign|DigiCert|Baltimore|Amazon|Starfield|GoDaddy|Go Daddy|USERTRUST|Sectigo|COMODO|Microsoft|SSL Corp|Certum|Unizeto|IdenTrust|QuoVadis|Buypass|SwissSign|T-Systems|Telekom|Actalis|Certainly|HARICA|Hellenic"


def main():
    linhas, nomes = [], []
    for c in x509.load_pem_x509_certificates(Path(certifi.where()).read_bytes()):
        nome, k = c.subject.rfc4514_string(), c.public_key()
        serve = isinstance(k, rsa.RSAPublicKey) and 2048 <= k.key_size <= 4096 or isinstance(k, ec.EllipticCurvePublicKey) and k.curve.name in ("secp256r1", "secp384r1")
        if not re.search(QUEM, nome) or not serve or c.not_valid_after_utc < datetime.now(timezone.utc):
            continue
        # Sem o cabecalho da lista, que o leitor de certificados tambem tira
        corpo = lambda b: b[2:] if b[1] < 0x80 else b[2 + (b[1] & 0x7F):]
        spki = k.public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)
        texto = lambda b: 'b"' + "".join(chr(x) if 32 <= x < 127 and x not in b'"\\' else f"\\x{x:02x}" for x in b) + '"'
        titulo = next((a.value for a in c.subject if a.oid == x509.NameOID.COMMON_NAME), None) or nome
        linhas.append(f"    // {titulo.encode('ascii', 'replace').decode()}\n    ({texto(corpo(c.subject.public_bytes()))},\n     {texto(corpo(spki))}),\n")
        nomes.append(titulo)
    saida = Path(__file__).resolve().parent.parent / "src/kernel/raizes.rs"
    saida.write_text("// As autoridades que garantem os sites, com o nome e a chave publica de cada uma. Sao as maiores da lista da Mozilla.\n"
                     f"// Feito por testes/raizes.py, com o certifi {certifi.__version__}: nao mude na mao.\n"
                     f"pub const RAIZES: [(&[u8], &[u8]); {len(linhas)}] = [\n" + "".join(linhas) + "];\n")
    print(*nomes, sep="\n")


if __name__ == "__main__":
    main()
