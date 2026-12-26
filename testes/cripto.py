#!/usr/bin/env python3
"""Confere o HTTPS do kernel fora do QEMU: a criptografia contra a biblioteca `cryptography` do Python, os certificados
certos e errados, e o TLS inteiro contra o OpenSSL. Precisa do rustc, do openssl e de: pip install cryptography certifi
"""
import ipaddress, os, random, socket, ssl, subprocess, sys, tempfile, threading
from datetime import datetime, timedelta, timezone
from pathlib import Path

import certifi
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, padding, rsa, x25519
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature, encode_dss_signature
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.x509.oid import ExtendedKeyUsageOID as Uso, NameOID

RAIZ = Path(__file__).resolve().parent.parent
sorte = random.Random(int(os.environ.get("SORTE", "7")))
SHA = {"256": hashes.SHA256(), "384": hashes.SHA384(), "512": hashes.SHA512()}
AGORA = datetime.now(timezone.utc)
falhas, feitos = [], 0


def corpo(b):
    return b[2:] if b[1] < 0x80 else b[2 + (b[1] & 0x7F):]


def spki(k):
    return corpo(k.public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo))


class Pyxel:
    def __init__(self, programa):
        self.p = subprocess.Popen([programa], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def __call__(self, *partes):
        self.p.stdin.write(" ".join(p.hex() if isinstance(p, bytes) else str(p) for p in partes) + "\n")
        self.p.stdin.flush()
        r = self.p.stdout.readline()
        if not r:
            sys.exit(f"FALHOU: entrou em panico com {partes[0]} {str(partes[1:])[:300]}")
        return r.strip()


def espera(o_que, veio, certo):
    global feitos
    feitos += 1
    if veio != certo:
        falhas.append(f"{o_que}: veio {str(veio)[:200]!r}, devia ser {str(certo)[:200]!r}")


def contas(pyxel):
    for n in [*range(0, 260), 1000, 5000]:
        d = sorte.randbytes(n)
        for nome, h in SHA.items():
            r = hashes.Hash(h)
            r.update(d)
            espera(f"sha{nome} de {n}", pyxel("sha", nome, d), r.finalize().hex())
    # Os do RFC 7748, e os que ficam na beira do modulo
    espera("x25519 do RFC", pyxel("x25519", "a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4", "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c"),
           "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552")
    for p in [0, 1, 2**255 - 19, 2**255 - 20, 2**255 - 18, 2**255 - 1, 2**256 - 1, 9] + [None] * 200:
        k, ponto = sorte.randbytes(32), sorte.randbytes(32) if p is None else p.to_bytes(32, "little")
        try:
            certo = x25519.X25519PrivateKey.from_private_bytes(k).exchange(x25519.X25519PublicKey.from_public_bytes(ponto)).hex()
        except ValueError:
            certo = "00" * 32
        espera(f"x25519 {p}", pyxel("x25519", k, ponto), certo)
    for nome, tam, f in (("chacha", 32, ChaCha20Poly1305), ("aes", 16, AESGCM)):
        for n in [*range(0, 200), 1000, 16384]:
            # Tudo em 1 chega no fim do modulo do Poly1305
            enche = (lambda t: b"\xff" * t) if n % 7 == 0 else sorte.randbytes
            k, nonce, junto, d = enche(tam), sorte.randbytes(12), sorte.randbytes(n % 40), enche(n)
            fechado = f(k).encrypt(nonce, d, junto)
            espera(f"{nome} fecha {n}", pyxel("fecha", nome, k, nonce, junto, d), fechado.hex())
            espera(f"{nome} abre {n}", pyxel("abre", nome, k, nonce, junto, fechado[:-16], fechado[-16:]), d.hex())
            ruim = bytearray(fechado)
            ruim[sorte.randrange(len(ruim))] ^= 1 << sorte.randrange(8)
            espera(f"{nome} alterado {n}", pyxel("abre", nome, k, nonce, junto, bytes(ruim[:-16]), bytes(ruim[-16:])), "nao")
    for a, m, d in [(2000, 2, 29), (2026, 12, 26), (2100, 3, 1), (1999, 12, 31), (2024, 2, 29), (2049, 1, 1)]:
        dias = (datetime(a, m, d) - datetime(1970, 1, 1)).days
        espera(f"data {a}", int(pyxel("minutos", a, m, d, 1, 2)) - int(pyxel("minutos", 1970, 1, 1, 0, 0)), dias * 1440 + 62)


def assinaturas(pyxel, chaves):
    for nome, k in chaves.items():
        publica = spki(k.public_key())
        for r, h in SHA.items():
            for vez in range(6):
                d = sorte.randbytes(sorte.randrange(200))
                if nome.startswith("P"):
                    formas = {"curva": k.sign(d, ec.ECDSA(h))}
                else:
                    formas = {"rsa": k.sign(d, padding.PKCS1v15(), h), "pss": k.sign(d, padding.PSS(padding.MGF1(h), h.digest_size), h)}
                for jeito, a in formas.items():
                    def confere(o_que, certo, chave=publica, dados=d, assinatura=a, jeito=jeito, resumo=r):
                        espera(f"{nome} {jeito} {r}: {o_que}", pyxel("confere", chave, jeito, resumo, dados, assinatura), certo)
                    confere("certa", "sim")
                    confere("outro texto", "nao", dados=d + b"x")
                    confere("outro resumo", "nao", resumo="256" if r != "256" else "384")
                    ruim = bytearray(a)
                    ruim[sorte.randrange(8, len(ruim))] ^= 1 << sorte.randrange(8)
                    confere("alterada", "nao", assinatura=bytes(ruim))
                    confere("vazia", "nao", assinatura=b"")
                    if jeito == "curva":
                        n = k.curve.group_order if hasattr(k.curve, "group_order") else {"P256": 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551, "P384": 0xffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973}[nome]
                        x, s = decode_dss_signature(a)
                        for o_que, x2, s2 in (("r zero", 0, s), ("s zero", x, 0), ("zeros", 0, 0), ("s igual a n", x, n), ("r mais n", x + n, s), ("s mais n", x, s + n), ("um", 1, 1)):
                            confere(o_que, "nao", assinatura=encode_dss_signature(x2, s2))
                        fora = bytearray(publica)
                        fora[-1] ^= 1
                        confere("ponto fora da curva", "nao", chave=bytes(fora))
                    else:
                        confere("outro jeito", "nao", jeito={"rsa": "pss", "pss": "rsa"}[jeito])
                        confere("mais comprida", "nao", assinatura=b"\0" + a)


def nome(n):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, n)])


def certifica(dono, k, quem, kq, *, ca=None, de=-1, ate=90, nomes=(), ips=(), uso=Uso.SERVER_AUTH, abaixo=None, assina=None, mais=(), h=hashes.SHA256()):
    c = (x509.CertificateBuilder().subject_name(nome(dono)).issuer_name(nome(quem)).public_key(k.public_key()).serial_number(x509.random_serial_number())
         .not_valid_before(AGORA + timedelta(days=de)).not_valid_after(AGORA + timedelta(days=ate)))
    if ca is not None:
        c = c.add_extension(x509.BasicConstraints(ca, abaixo), True)
    if nomes or ips:
        c = c.add_extension(x509.SubjectAlternativeName([x509.DNSName(n) for n in nomes] + [x509.IPAddress(ipaddress.ip_address(i)) for i in ips]), False)
    if uso and not ca:
        c = c.add_extension(x509.ExtendedKeyUsage([uso]), False)
    if assina is not None:
        c = c.add_extension(x509.KeyUsage(not assina, False, False, False, False, assina, assina, False, False), True)
    for e, critica in mais:
        c = c.add_extension(e, critica)
    return c.sign(kq, h)


def der(c):
    return c.public_bytes(serialization.Encoding.DER)


def certificados(pyxel, k):
    raiz = certifica("Raiz", k["P384"], "Raiz", k["P384"], ca=True, assina=True, h=hashes.SHA384())
    # Um nome para cada chave
    meio = lambda **o: certifica("Meio", k["P256"], "Raiz", k["P384"], **{"ca": True, "assina": True, "abaixo": 0, "h": hashes.SHA384(), **o})
    folha = lambda **o: certifica("site", k["R2048"], "Meio", k["P256"], **{"nomes": ["pyxel.com", "*.pyxel.com"], "ips": ["10.0.2.2"], "ca": False, **o})
    minutos = lambda t: pyxel("minutos", t.year, t.month, t.day, t.hour, t.minute)

    def corrente(o_que, certo, certs, site="pyxel.com", quando=AGORA, garante=raiz):
        r = pyxel("corrente", site, "-", minutos(quando), der(garante), *map(der, certs))
        espera(f"corrente, {o_que}", certo in r, True)
        if certo not in r:
            falhas[-1] += f" ({r})"
    bom, ruim, outro, venceu, cedo = "certo", "Nao conheco quem", "outro site", "venceu", "ainda nao vale"
    corrente("certa", bom, [folha(), meio()])
    corrente("fora de ordem, com sobras", bom, [folha(), raiz, folha(), meio()])
    corrente("asterisco", bom, [folha(), meio()], "www.pyxel.com")
    corrente("ip", bom, [folha(), meio()], "10.0.2.2")
    corrente("outro ip", outro, [folha(), meio()], "10.0.2.3")
    for s in ("a.b.pyxel.com", "pyxel.com.br", "xpyxel.com", "outro.com"):
        corrente(s, outro, [folha(), meio()], s)
    corrente("asterisco de pais", outro, [folha(nomes=["*.com"]), meio()])
    corrente("asterisco no meio", outro, [folha(nomes=["w*.pyxel.com"]), meio()], "www.pyxel.com")
    corrente("so o nome comum", outro, [certifica("pyxel.com", k["R2048"], "Meio", k["P256"], ca=False), meio()])
    corrente("faltando a do meio", ruim, [folha()])
    corrente("vencida", venceu, [folha(de=-90, ate=-2), meio()])
    corrente("de amanha", cedo, [folha(de=2), meio()])
    corrente("vencida ha 3 horas, pelo fuso", bom, [folha(ate=30), meio()], quando=AGORA + timedelta(days=30, hours=3))
    corrente("meio vencido", ruim, [folha(), meio(de=-90, ate=-2)])
    corrente("meio que nao e autoridade", ruim, [folha(), meio(ca=False, abaixo=None)])
    corrente("meio sem dizer se e autoridade", ruim, [folha(), meio(ca=None)])
    corrente("meio que nao assina", ruim, [folha(), meio(assina=False)])
    corrente("site para outro uso", "nao serve", [folha(uso=Uso.CODE_SIGNING), meio()])
    corrente("extensao obrigatoria estranha", "nao serve", [folha(mais=[(x509.UnrecognizedExtension(x509.ObjectIdentifier("1.2.3.4"), b"\5\0"), True)]), meio()])
    corrente("extensao estranha qualquer", bom, [folha(mais=[(x509.UnrecognizedExtension(x509.ObjectIdentifier("1.2.3.4"), b"\5\0"), False)]), meio()])
    corrente("meio limitado a alguns nomes", ruim, [folha(), meio(mais=[(x509.NameConstraints([x509.DNSName("outro.com")], None), True)])])
    corrente("site que se assina sozinho", ruim, [certifica("site", k["R2048"], "site", k["R2048"], nomes=["pyxel.com"], ca=False)])
    corrente("raiz falsa com o mesmo nome", ruim, [folha(), meio()], garante=certifica("Raiz", k["R2048"], "Raiz", k["R2048"], ca=True, assina=True))
    corrente("meio assinado por outro", ruim, [folha(), certifica("Meio", k["P256"], "Raiz", k["P256"], ca=True, assina=True)])
    # Um certificado comum de site nao pode garantir outro
    dono = certifica("Dono", k["R3072"], "Meio", k["P256"], nomes=["dono.com"], ca=False)
    corrente("site garantindo outro", ruim, [certifica("falso", k["R2048"], "Dono", k["R3072"], nomes=["pyxel.com"], ca=False), dono, meio()])
    # `abaixo` zero: a do meio nao pode ter outra autoridade debaixo dela
    neta = certifica("Neta", k["R3072"], "Meio", k["P256"], ca=True, assina=True)
    da_neta = certifica("site", k["R2048"], "Neta", k["R3072"], nomes=["pyxel.com"], ca=False)
    corrente("autoridade a mais", ruim, [da_neta, neta, meio()])
    corrente("autoridade a mais permitida", bom, [da_neta, neta, meio(abaixo=1)])
    corrente("nenhum", "nao mandou", [])
    # As autoridades de verdade se assinam: a conta tem que dar certo em todas
    for c in x509.load_pem_x509_certificates(Path(certifi.where()).read_bytes()):
        resumo, k2 = c.signature_hash_algorithm.name[3:], c.public_key()
        # As muito antigas usam SHA-1 na propria assinatura, que nao serve para nada
        if resumo in SHA and (isinstance(k2, rsa.RSAPublicKey) and k2.key_size <= 4096 or isinstance(k2, ec.EllipticCurvePublicKey) and k2.key_size != 521):
            espera(f"autoridade {c.subject.rfc4514_string()}", pyxel("confere", spki(k2), "rsa" if isinstance(k2, rsa.RSAPublicKey) else "curva", resumo, c.tbs_certificate_bytes, c.signature), "sim")
    return raiz, meio(), folha()


def servidor(contexto, trata):
    s = socket.create_server(("127.0.0.1", 0))

    def atende():
        while True:
            c, _ = s.accept()
            try:
                with contexto.wrap_socket(c, server_side=True) as t:
                    trata(t)
            except (OSError, ssl.SSLError):
                pass
    threading.Thread(target=atende, daemon=True).start()
    return f"127.0.0.1:{s.getsockname()[1]}"


def tls(pyxel, k, t):
    raiz, meio, _ = certificados(pyxel, k)
    quando = pyxel("minutos", AGORA.year, AGORA.month, AGORA.day, 0, 0)
    pem = lambda c: c.public_bytes(serialization.Encoding.PEM)
    grande = sorte.randbytes(300_000)

    def guarda(chave, certs):
        a = Path(t, f"{len(list(Path(t).iterdir()))}.pem")
        a.write_bytes(k[chave].private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()) + b"".join(map(pem, certs)))
        return a

    def http(resposta, despede=True):
        def trata(s):
            pedido = b""
            while b"\r\n\r\n" not in pedido:
                pedido += s.recv(4096)
            s.sendall(resposta)
            s.unwrap() if despede else s.close()
        return trata
    ok = b"HTTP/1.1 200 OK\r\n"
    partes = b"".join(f"{len(p):x};x=1\r\n".encode() + p + b"\r\n" for p in (grande[i:i + 7777] for i in range(0, len(grande), 7777))) + b"0\r\n\r\n"
    respostas = {
        "tamanho certo": (ok + b"content-LENGTH: 300000\r\n\r\n" + grande, True, grande), "em partes": (ok + b"Transfer-Encoding: chunked\r\n\r\n" + partes, True, grande),
        "ate a despedida": (ok + b"\r\n" + grande, True, grande), "cortado, sem despedida": (ok + b"\r\n" + grande, False, "erro"),
        "cortado, com tamanho": (ok + b"Content-Length: 300001\r\n\r\n" + grande, True, "erro"), "vazio": (ok + b"Content-Length: 0\r\n\r\n", True, b""),
        "vai para outro": (b"HTTP/1.1 302 x\r\nLocation: /b?c\r\n\r\n", True, "vai"), "vai sem o s": (b"HTTP/1.1 302 x\r\nLocation: http://a.com/\r\n\r\n", True, "sem o s"),
        "nao existe": (b"HTTP/1.1 404 x\r\n\r\n", True, "nao existe"), "dois tamanhos": (ok + b"Content-Length: 1\r\nContent-Length: 2\r\n\r\nab", True, "erro"),
        "aviso antes": (b"HTTP/1.1 103 x\r\nLink: a\r\n\r\n" + ok + b"Content-Length: 1\r\n\r\na", True, b"a"), "enorme": (ok + b"Content-Length: 99999999999\r\n\r\n", True, "grande demais"),
        "lixo": (b"oi\r\n\r\n", True, "Nao entendi"),
    }

    def baixa(o_que, porta, certo, site="pyxel.com"):
        r = pyxel("baixa", porta, f"https://{site}/a", der(raiz), quando)
        espera(f"baixa {o_que}", r == certo.hex() if isinstance(certo, bytes) else certo in (bytes.fromhex(r).decode() if r and not r.startswith("erro") else r), True)
        if falhas and falhas[-1].startswith(f"baixa {o_que}:"):
            falhas[-1] += f" ({r[:200]})"
    # Cada tipo de chave do site
    for tipo in k:
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(guarda(tipo, [certifica("site", k[tipo], "Meio", k["P256"], nomes=["pyxel.com"], ca=False), meio]))
        ctx.set_alpn_protocols(["http/1.1"])
        for nome_r, (r, despede, certo) in (respostas if tipo == "P256" else {"tamanho certo": respostas["tamanho certo"]}).items():
            baixa(f"{nome_r}, com {tipo}", servidor(ctx, http(r, despede)), certo)
    boa = guarda("P256", [certifica("site", k["P256"], "Meio", k["P256"], nomes=["pyxel.com"], ca=False), meio])

    def openssl(o_que, certo, *opcoes, site="pyxel.com", arquivo=boa):
        with socket.create_server(("127.0.0.1", 0)) as s:
            porta = s.getsockname()[1]
        p = subprocess.Popen(["openssl", "s_server", "-accept", str(porta), "-cert", arquivo, "-cert_chain", arquivo, "-key", arquivo, "-WWW", "-quiet", *opcoes], cwd=t, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                with socket.socket() as s:
                    if s.connect_ex(("127.0.0.1", porta)) == 0:
                        break
                threading.Event().wait(0.05)
            baixa(o_que, f"127.0.0.1:{porta}", certo, site)
        finally:
            p.kill()
            p.wait()
    # O s_server entrega os arquivos da pasta dele
    Path(t, "a").write_bytes(grande)
    openssl("so AES", grande, "-ciphersuites", "TLS_AES_128_GCM_SHA256")
    openssl("so ChaCha20", grande, "-ciphersuites", "TLS_CHACHA20_POLY1305_SHA256")
    openssl("pedindo certificado", grande, "-verify", "1")
    openssl("pacotes pequenos", grande, "-split_send_frag", "600", "-max_send_frag", "600")
    openssl("com enchimento", grande, "-record_padding", "512")
    openssl("so AES-256", "erro", "-ciphersuites", "TLS_AES_256_GCM_SHA384")
    openssl("TLS antigo", "antigo", "-tls1_2")
    openssl("so outra curva", "erro", "-groups", "P-256")
    openssl("outro site", "outro site", site="outro.com")
    openssl("sem o do meio", "Nao conheco quem", arquivo=guarda("P256", [certifica("site", k["P256"], "Meio", k["P256"], nomes=["pyxel.com"], ca=False)]))
    return raiz, meio


def no_meio(pyxel, k, t, raiz, meio):
    """Alguem entre os dois mexe em um byte qualquer: nunca pode passar."""
    arquivo = Path(t, "meio.pem")
    arquivo.write_bytes(k["P256"].private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption())
                        + b"".join(c.public_bytes(serialization.Encoding.PEM) for c in (certifica("site", k["P256"], "Meio", k["P256"], nomes=["pyxel.com"], ca=False), meio)))
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(arquivo)

    def trata(s):
        s.recv(4096)
        s.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2000\r\n\r\n" + b"z" * 2000)
        s.unwrap()
    dentro = servidor(ctx, trata)
    alvo = [None, 0]
    s = socket.create_server(("127.0.0.1", 0))

    def passa(de, para, mexe):
        onde = 0
        try:
            while d := de.recv(65536):
                if mexe and alvo[0] is not None and onde <= alvo[0] < onde + len(d):
                    d = bytearray(d)
                    d[alvo[0] - onde] ^= 1 << sorte.randrange(8)
                onde += len(d)
                para.sendall(d)
        except OSError:
            pass
        if mexe:
            alvo[1] = onde
        for x in (de, para):
            try:
                x.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def atende():
        while True:
            c, _ = s.accept()
            f = socket.create_connection(dentro.split(":"))
            threading.Thread(target=passa, args=(c, f, False), daemon=True).start()
            threading.Thread(target=passa, args=(f, c, True), daemon=True).start()
    threading.Thread(target=atende, daemon=True).start()
    quando = pyxel("minutos", AGORA.year, AGORA.month, AGORA.day, 0, 0)
    pede = lambda: pyxel("baixa", f"127.0.0.1:{s.getsockname()[1]}", "https://pyxel.com/a", der(raiz), quando)
    espera("no meio, sem mexer", pede(), (b"z" * 2000).hex())
    while not alvo[1]:
        threading.Event().wait(0.01)
    total = alvo[1]
    for _ in range(300):
        # O fim e a despedida: depois do tamanho certo, ela nao faz falta
        alvo[0] = sorte.randrange(total - 60)
        r = pede()
        # Os bytes de versao de um pacote aberto e a TROCA podem nem ser olhados, mas o que chega tem que ser o certo
        espera(f"no meio, mexendo no byte {alvo[0]}", r.startswith("erro") or r == (b"z" * 2000).hex() and alvo[0] < 200, True)


def lixo(pyxel, k):
    base = [der(c) for c in certificados(pyxel, k)] + [b"\x16\3\3\0\x7a\2\0\0\x76\3\3" + bytes(32) + b"\x20" + b"\7" * 32 + b"\x13\3\0\0\x2e\0\x2b\0\2\3\4\0\x33\0\x24\0\x1d\0\x20" + b"\x09" + bytes(31)]
    for n in range(4000):
        d = bytearray(sorte.choice(base))
        for _ in range(sorte.choice([1, 1, 2, 5, 30])):
            d[sorte.randrange(len(d))] = sorte.choice([0, 1, 0x7F, 0x80, 0x81, 0x82, 0x84, 0xFF, sorte.randrange(256)])
        espera("lixo", pyxel("lixo", bytes(d[:sorte.randrange(1, len(d) + 1)] if n % 3 == 0 else d)), "vivo")


def enderecos(pyxel):
    e = lambda site, porta, caminho: f'Ok(Endereco {{ site: "{site}", porta: {porta}, caminho: "{caminho}" }})'
    for dito, certo in {"https://a.com": e("a.com", 443, "/"), "A.com:8443/x?y=1#z": e("a.com", 8443, "/x?y=1"), "HTTPS://a.com?q": e("a.com", 443, "/?q"), "https://a.com./x": e("a.com", 443, "/x")}.items():
        espera(dito, pyxel("endereco", dito), certo)
    for dito in ("http://a.com", "ftp://a.com", "https://", "a", "https://a..com", "https://a.com:0/", "https://a.com:99999/", "https://u@a.com/", "https://a.com/\x01x", "https://a.com/\u00e7"):
        espera(dito, pyxel("endereco", dito).startswith("Err"), True)


def main():
    with tempfile.TemporaryDirectory() as t:
        subprocess.run(["rustc", "--edition", "2021", "-O", "-C", "debug-assertions=on", "-o", f"{t}/cripto", str(RAIZ / "testes/cripto.rs")], check=True)
        pyxel = Pyxel(f"{t}/cripto")
        k = {"P256": ec.generate_private_key(ec.SECP256R1()), "P384": ec.generate_private_key(ec.SECP384R1()), **{f"R{n}": rsa.generate_private_key(65537, n) for n in (2048, 3072, 4096)}}
        contas(pyxel)
        assinaturas(pyxel, k)
        enderecos(pyxel)
        raiz, meio = tls(pyxel, k, t)
        no_meio(pyxel, k, t, raiz, meio)
        lixo(pyxel, k)
    print(*falhas[:40], sep="\n")
    print(f"{'FALHOU' if falhas else 'ok'}: {feitos} contas conferidas, {len(falhas)} erradas")
    sys.exit(bool(falhas))


if __name__ == "__main__":
    main()
