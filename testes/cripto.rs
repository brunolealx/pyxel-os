// Roda fora do kernel, com os mesmos arquivos dele: a criptografia, os certificados, o TLS e o HTTP. Quem manda as
// perguntas e testes/cripto.py, uma por linha, com os valores em hexadecimal.
#![allow(dead_code)]
extern crate alloc;

#[path = "../src/sha.rs"]
mod sha;
#[path = "../src/kernel"]
mod kernel {
    #[path = "certificado.rs"]
    pub mod certificado;
    #[path = "cripto/mod.rs"]
    pub mod cripto;
    #[path = "der.rs"]
    pub mod der;
    #[path = "http.rs"]
    pub mod http;
    #[path = "raizes.rs"]
    pub mod raizes;
    #[path = "tls.rs"]
    pub mod tls;
}

use kernel::certificado::{self, minutos, Certificado};
use kernel::cripto::assinatura::{Chave, Jeito, Resumo};
use kernel::cripto::{aes::Aes, sha512, x25519, Cofre};
use kernel::http::{self, Endereco, Resposta};
use kernel::tls::{Cano, Feito, Tls};
use std::io::{BufRead, Read, Write};

fn bytes(h: &str) -> Vec<u8> { (0..h.len() / 2).map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap()).collect() }
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }

struct Rede(std::net::TcpStream);
impl Cano for Rede {
    fn manda(&mut self, d: &[u8]) -> Feito { self.0.write_all(d).map_err(|_| "caiu") }
    fn le(&mut self, p: &mut [u8]) -> Feito<usize> { self.0.read(p).map_err(|_| "caiu") }
}

// O que chega ja esta escrito: para mandar lixo
struct Fita(Vec<u8>);
impl Cano for Fita {
    fn manda(&mut self, _: &[u8]) -> Feito { Ok(()) }
    fn le(&mut self, p: &mut [u8]) -> Feito<usize> { let n = p.len().min(self.0.len()); p[..n].copy_from_slice(&self.0[..n]); self.0.drain(..n); Ok(n) }
}

fn baixa(porta: &str, e: &str, raiz: &[u8], agora: i64) -> Feito<Vec<u8>> {
    let e = Endereco::le(e)?;
    let mais: Vec<_> = certificado::raiz(raiz).into_iter().collect();
    let mut sorte = [0; 96];
    std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut sorte).unwrap();
    let c = std::net::TcpStream::connect(porta).unwrap();
    // Um tamanho alterado deixa os dois lados esperando
    c.set_read_timeout(Some(std::time::Duration::from_secs(1))).unwrap();
    let mut t = Tls::abre(Rede(c), &e.site, e.ip(), &mais, agora, &sorte)?;
    let r = http::pede(&mut t, &e, &mut |_| ())?;
    t.fecha();
    match r { Resposta::Conteudo(v) => Ok(v), Resposta::Vai(e) => Ok(format!("vai {e:?}").into_bytes()) }
}

fn responde(p: &[&str]) -> String {
    let b = |i: usize| bytes(p[i]);
    let sim = |s: bool| String::from(if s { "sim" } else { "nao" });
    let resumo = |n: &str| match n { "256" => Resumo::Sha256, "384" => Resumo::Sha384, _ => Resumo::Sha512 };
    match p[0] {
        "sha" => hex(&resumo(p[1]).de(&b(2))),
        "sha512" => hex(&sha512::sha512(&b(1))),
        "x25519" => hex(&x25519::combina(&b(1).try_into().unwrap(), &b(2).try_into().unwrap())),
        "fecha" | "abre" => {
            let k = b(2);
            let c = if p[1] == "aes" { Cofre::Aes(Aes::novo(k[..].try_into().unwrap())) } else { Cofre::ChaCha(k[..].try_into().unwrap()) };
            let (n, mut d) = (b(3).try_into().unwrap(), b(5));
            if p[0] == "fecha" { let s = c.fecha(&n, &b(4), &mut d); return hex(&d) + &hex(&s); }
            c.abre(&n, &b(4), &mut d, &b(6)).map_or("nao".into(), |_| hex(&d))
        }
        // chave (SPKI sem o cabecalho), jeito, resumo, dados, assinatura
        "confere" => {
            let spki = b(1);
            let j = match p[2] { "rsa" => Jeito::Rsa(resumo(p[3])), "pss" => Jeito::Pss(resumo(p[3])), _ => Jeito::Curva(resumo(p[3])) };
            let k: Option<Chave> = certificado::chave(&spki);
            sim(k.is_some_and(|k| k.confere(j, &b(4), &b(5))))
        }
        // site, ip ou -, minutos, raiz, corrente...
        "corrente" => {
            let (raiz, certs) = (b(4), p[5..].iter().map(|c| bytes(c)).collect::<Vec<_>>());
            let mais: Vec<_> = certificado::raiz(&raiz).into_iter().collect();
            let c: Option<Vec<_>> = certs.iter().map(|c| Certificado::le(c)).collect();
            let ip = Endereco::le(p[1]).ok().and_then(|e| e.ip());
            c.map_or("nao li".into(), |c| certificado::confere(&c, p[1], ip, &mais, p[3].parse().unwrap()).map_or_else(|e| e.into(), |_| "certo".into()))
        }
        "minutos" => { let n: Vec<i64> = p[1..].iter().map(|n| n.parse().unwrap()).collect(); minutos(n[0], n[1], n[2], n[3], n[4]).to_string() }
        "baixa" => baixa(p[1], p[2], &b(3), p[4].parse().unwrap()).map_or_else(|e| format!("erro {e}"), |v| hex(&v)),
        "endereco" => format!("{:?}", Endereco::le(p.get(1).unwrap_or(&""))),
        // So nao pode entrar em panico
        "lixo" => {
            let d = b(1);
            let _ = certificado::raiz(&d);
            let _ = certificado::chave(&d);
            let _ = Tls::abre(Fita(d), "a.com", None, &[], 0, &[7; 96]);
            "vivo".into()
        }
        _ => "que?".into(),
    }
}

fn main() {
    for l in std::io::stdin().lock().lines() {
        let l = l.unwrap();
        println!("{}", responde(&l.split(' ').collect::<Vec<_>>()));
    }
}
