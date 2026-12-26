// Confere assinaturas: RSA (PKCS #1 v1.5 e PSS) e ECDSA nas curvas P-256 e P-384. Assinar, o Pyxel nao assina.
use alloc::{vec, vec::Vec};

use super::grande::{bit, byte, de_bytes, menor, zero, Modulo, Num};
use super::sha512::{sha384, sha512};
use crate::sha::Sha;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Resumo { Sha256, Sha384, Sha512 }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Jeito { Rsa(Resumo), Pss(Resumo), Curva(Resumo) }

impl Resumo {
    pub fn de(self, dados: &[u8]) -> Vec<u8> {
        match self {
            Resumo::Sha256 => { let mut s = Sha::novo(); s.poe(dados); s.fim().to_vec() }
            Resumo::Sha384 => sha384(dados).to_vec(),
            Resumo::Sha512 => sha512(dados).to_vec(),
        }
    }
    fn tam(self) -> usize { match self { Resumo::Sha256 => 32, Resumo::Sha384 => 48, Resumo::Sha512 => 64 } }
}

/// A chave publica de alguem. As coordenadas e os numeros vem como estao no certificado.
#[derive(Clone, Copy)]
pub enum Chave<'a> { Rsa { n: &'a [u8], e: &'a [u8] }, P256(&'a [u8]), P384(&'a [u8]) }

impl Chave<'_> {
    pub fn confere(&self, jeito: Jeito, dados: &[u8], assinatura: &[u8]) -> bool {
        match (*self, jeito) {
            (Chave::Rsa { n, e }, Jeito::Rsa(r) | Jeito::Pss(r)) => {
                let Some(m) = abre_rsa(n, e, assinatura) else { return false };
                if let Jeito::Pss(_) = jeito { pss(&m, bits(n), r, dados) } else { m == pkcs1(m.len(), r, dados) }
            }
            (Chave::P256(q), Jeito::Curva(r)) => P256.confere(q, &r.de(dados), assinatura).is_some(),
            (Chave::P384(q), Jeito::Curva(r)) => P384.confere(q, &r.de(dados), assinatura).is_some(),
            _ => false,
        }
    }
}

fn sem_zeros(b: &[u8]) -> &[u8] { &b[b.iter().position(|&b| b != 0).unwrap_or(b.len())..] }
fn bits(n: &[u8]) -> usize { let n = sem_zeros(n); n.first().map_or(0, |b| n.len() * 8 - b.leading_zeros() as usize) }

// Abaixo de 2048 bits ja nao e seguro, e acima de 4096 ninguem usa
fn abre_rsa(n: &[u8], e: &[u8], assinatura: &[u8]) -> Option<Vec<u8>> {
    match bits(n) { 2048 => rsa::<32>(n, e, assinatura), 2049..=3072 => rsa::<48>(n, e, assinatura), 3073..=4096 => rsa::<64>(n, e, assinatura), _ => None }
}

fn rsa<const N: usize>(n: &[u8], e: &[u8], assinatura: &[u8]) -> Option<Vec<u8>> {
    let tam = sem_zeros(n).len();
    let m = Modulo::<N>::novo(de_bytes(n)?)?;
    let (e, s): (Num<1>, Num<N>) = (de_bytes(e)?, de_bytes(assinatura)?);
    if assinatura.len() != tam || e[0] < 3 || e[0] & 1 == 0 || !menor(&s, &m.n) { return None; }
    let r = m.sai(&m.eleva(&m.entra(&s), &e));
    Some((0..tam).rev().map(|i| byte(&r, i)).collect())
}

/// Como a mensagem tem que estar, byte por byte: procurar o resumo no meio deixaria falsificar
fn pkcs1(tam: usize, r: Resumo, dados: &[u8]) -> Vec<u8> {
    let qual = match r { Resumo::Sha256 => 1, Resumo::Sha384 => 2, Resumo::Sha512 => 3 };
    let h = r.tam() as u8;
    let fim = [&[0, 0x30, 17 + h, 0x30, 13, 6, 9, 0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, qual, 5, 0, 4, h][..], &r.de(dados)].concat();
    let mut v = vec![0xFF; tam - fim.len()];
    (v[0], v[1]) = (0, 1);
    v.extend(fim);
    v
}

fn pss(m: &[u8], bits: usize, r: Resumo, dados: &[u8]) -> bool {
    let h = r.tam();
    // Um bit a menos que o modulo
    let sobra = (bits - 1) % 8;
    let m = if sobra == 0 { if m[0] != 0 { return false; } &m[1..] } else { m };
    if m.len() < 2 * h + 2 || m[m.len() - 1] != 0xBC { return false; }
    let (mascarado, resto) = m.split_at(m.len() - h - 1);
    let resumo = &resto[..h];
    let limpa = if sobra == 0 { 0xFF } else { 0xFF >> (8 - sobra) };
    if mascarado[0] & !limpa != 0 { return false; }
    let mascara = (0u32..).flat_map(|i| r.de(&[resumo, &i.to_be_bytes()].concat()));
    let mut db: Vec<u8> = mascarado.iter().zip(mascara).map(|(a, b)| a ^ b).collect();
    db[0] &= limpa;
    // Zeros, um 1, e o sal, que no TLS tem o tamanho do resumo
    let (zeros, sal) = db.split_at(db.len() - h);
    let (um, zeros) = zeros.split_last().unwrap();
    *um == 1 && zeros.iter().all(|&b| b == 0) && r.de(&[&[0; 8][..], &r.de(dados), sal].concat()) == resumo
}

/// y^2 = x^3 - 3x + b, modulo p. `n` e quantos pontos ha.
struct Curva<const N: usize> { p: Num<N>, n: Num<N>, b: Num<N>, gx: Num<N>, gy: Num<N> }
const P256: Curva<4> = Curva {
    p: [0xffffffffffffffff, 0x00000000ffffffff, 0x0000000000000000, 0xffffffff00000001],
    n: [0xf3b9cac2fc632551, 0xbce6faada7179e84, 0xffffffffffffffff, 0xffffffff00000000],
    b: [0x3bce3c3e27d2604b, 0x651d06b0cc53b0f6, 0xb3ebbd55769886bc, 0x5ac635d8aa3a93e7],
    gx: [0xf4a13945d898c296, 0x77037d812deb33a0, 0xf8bce6e563a440f2, 0x6b17d1f2e12c4247],
    gy: [0xcbb6406837bf51f5, 0x2bce33576b315ece, 0x8ee7eb4a7c0f9e16, 0x4fe342e2fe1a7f9b],
};
const P384: Curva<6> = Curva {
    p: [0x00000000ffffffff, 0xffffffff00000000, 0xfffffffffffffffe, 0xffffffffffffffff, 0xffffffffffffffff, 0xffffffffffffffff],
    n: [0xecec196accc52973, 0x581a0db248b0a77a, 0xc7634d81f4372ddf, 0xffffffffffffffff, 0xffffffffffffffff, 0xffffffffffffffff],
    b: [0x2a85c8edd3ec2aef, 0xc656398d8a2ed19d, 0x0314088f5013875a, 0x181d9c6efe814112, 0x988e056be3f82d19, 0xb3312fa7e23ee7e4],
    gx: [0x3a545e3872760ab7, 0x5502f25dbf55296c, 0x59f741e082542a38, 0x6e1d3b628ba79b98, 0x8eb1c71ef320ad74, 0xaa87ca22be8b0537],
    gy: [0x7a431d7c90ea0e5f, 0x0a60b1ce1d7e819d, 0xe9da3113b5f0b8c0, 0xf8f41dbd289a147c, 0x5d9e98bf9292dc29, 0x3617de4a96262c6f],
};

/// x/z^2 e y/z^3; z zero e o ponto no infinito
#[derive(Clone, Copy)]
struct Ponto<const N: usize> { x: Num<N>, y: Num<N>, z: Num<N> }

impl<const N: usize> Curva<N> {
    /// A assinatura e um DER com `r` e `s`; o ponto, 4 e as duas coordenadas
    fn confere(&self, q: &[u8], resumo: &[u8], assinatura: &[u8]) -> Option<()> {
        let (r, s) = le_assinatura(assinatura)?;
        let (r, s): (Num<N>, Num<N>) = (de_bytes(r)?, de_bytes(s)?);
        if zero(&r) || zero(&s) || !menor(&r, &self.n) || !menor(&s, &self.n) { return None; }
        let (p, n) = (Modulo::novo(self.p)?, Modulo::novo(self.n)?);
        let q = self.ponto(&p, q)?;
        let g = Ponto { x: p.entra(&self.gx), y: p.entra(&self.gy), z: p.um };
        // So os primeiros bits do resumo, se ele for maior que a curva
        let mut e: Num<N> = de_bytes(&resumo[..resumo.len().min(N * 8)])?;
        if !menor(&e, &self.n) { e = n.menos(&e, &self.n); }
        let w = n.inverte(&n.entra(&s));
        let (u1, u2) = (n.vezes(&e, &w), n.vezes(&r, &w));
        let ambos = junta(&p, &g, &q);
        let mut a = Ponto { x: p.um, y: p.um, z: [0; N] };
        for i in (0..64 * N).rev() {
            a = dobra(&p, &a);
            match (bit(&u1, i), bit(&u2, i)) {
                (true, true) => a = junta(&p, &a, &ambos),
                (true, false) => a = junta(&p, &a, &g),
                (false, true) => a = junta(&p, &a, &q),
                _ => {}
            }
        }
        if zero(&a.z) { return None; }
        let z = p.inverte(&a.z);
        let x = p.sai(&p.vezes(&a.x, &p.vezes(&z, &z)));
        // p e maior que n, mas menor que 2n
        let x = if menor(&x, &self.n) { x } else { n.menos(&x, &self.n) };
        (x == r).then_some(())
    }

    fn ponto(&self, p: &Modulo<N>, q: &[u8]) -> Option<Ponto<N>> {
        if q.len() != 1 + 16 * N || q[0] != 4 { return None; }
        let (x, y): (Num<N>, Num<N>) = (de_bytes(&q[1..1 + 8 * N])?, de_bytes(&q[1 + 8 * N..])?);
        if !menor(&x, &self.p) || !menor(&y, &self.p) { return None; }
        let (x, y) = (p.entra(&x), p.entra(&y));
        // Tem que estar na curva
        let tres = p.mais(&p.um, &p.mais(&p.um, &p.um));
        let direita = p.mais(&p.vezes(&x, &p.menos(&p.vezes(&x, &x), &tres)), &p.entra(&self.b));
        (p.vezes(&y, &y) == direita).then_some(Ponto { x, y, z: p.um })
    }
}

fn dobra<const N: usize>(m: &Modulo<N>, a: &Ponto<N>) -> Ponto<N> {
    let (delta, gama) = (m.vezes(&a.z, &a.z), m.vezes(&a.y, &a.y));
    let beta = m.vezes(&a.x, &gama);
    let t = m.vezes(&m.menos(&a.x, &delta), &m.mais(&a.x, &delta));
    let alfa = m.mais(&t, &m.mais(&t, &t));
    let dobro = |v: &Num<N>| m.mais(v, v);
    let beta4 = dobro(&dobro(&beta));
    let x = m.menos(&m.vezes(&alfa, &alfa), &dobro(&beta4));
    let yz = m.mais(&a.y, &a.z);
    let z = m.menos(&m.menos(&m.vezes(&yz, &yz), &gama), &delta);
    let y = m.menos(&m.vezes(&alfa, &m.menos(&beta4, &x)), &dobro(&dobro(&dobro(&m.vezes(&gama, &gama)))));
    Ponto { x, y, z }
}

fn junta<const N: usize>(m: &Modulo<N>, a: &Ponto<N>, b: &Ponto<N>) -> Ponto<N> {
    if zero(&a.z) { return *b; }
    if zero(&b.z) { return *a; }
    let (za, zb) = (m.vezes(&a.z, &a.z), m.vezes(&b.z, &b.z));
    let (ua, ub) = (m.vezes(&a.x, &zb), m.vezes(&b.x, &za));
    let (sa, sb) = (m.vezes(&a.y, &m.vezes(&zb, &b.z)), m.vezes(&b.y, &m.vezes(&za, &a.z)));
    let (h, r) = (m.menos(&ub, &ua), m.menos(&sb, &sa));
    if zero(&h) { return if zero(&r) { dobra(m, a) } else { Ponto { x: m.um, y: m.um, z: [0; N] } }; }
    let h2 = m.vezes(&h, &h);
    let (h3, v) = (m.vezes(&h2, &h), m.vezes(&ua, &h2));
    let x = m.menos(&m.menos(&m.vezes(&r, &r), &h3), &m.mais(&v, &v));
    let y = m.menos(&m.vezes(&r, &m.menos(&v, &x)), &m.vezes(&sa, &h3));
    Ponto { x, y, z: m.vezes(&h, &m.vezes(&a.z, &b.z)) }
}

fn le_assinatura(a: &[u8]) -> Option<(&[u8], &[u8])> {
    use crate::kernel::der::{Der, INTEIRO, LISTA};
    let mut fora = Der(a);
    let mut d = Der(fora.pega(LISTA)?);
    let (r, s) = (d.pega(INTEIRO)?, d.pega(INTEIRO)?);
    // Negativo nao pode
    (fora.0.is_empty() && d.0.is_empty() && [r, s].iter().all(|n| n.first().is_some_and(|b| b & 0x80 == 0))).then_some((r, s))
}
