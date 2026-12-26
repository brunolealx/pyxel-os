// ChaCha20 e Poly1305 (RFC 8439).

fn bloco(chave: &[u8; 32], conta: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut s = [0u32; 16];
    s[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
    for (s, b) in s[4..12].iter_mut().zip(chave.chunks_exact(4)) { *s = u32::from_le_bytes(b.try_into().unwrap()); }
    s[12] = conta;
    for (s, b) in s[13..].iter_mut().zip(nonce.chunks_exact(4)) { *s = u32::from_le_bytes(b.try_into().unwrap()); }
    let mut x = s;
    let mut quarto = |a: usize, b: usize, c: usize, d: usize| {
        x[a] = x[a].wrapping_add(x[b]); x[d] = (x[d] ^ x[a]).rotate_left(16);
        x[c] = x[c].wrapping_add(x[d]); x[b] = (x[b] ^ x[c]).rotate_left(12);
        x[a] = x[a].wrapping_add(x[b]); x[d] = (x[d] ^ x[a]).rotate_left(8);
        x[c] = x[c].wrapping_add(x[d]); x[b] = (x[b] ^ x[c]).rotate_left(7);
    };
    for _ in 0..10 {
        for i in 0..4 { quarto(i, i + 4, i + 8, i + 12); }
        for i in 0..4 { quarto(i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4); }
    }
    let mut r = [0; 64];
    for (r, (x, s)) in r.chunks_exact_mut(4).zip(x.into_iter().zip(s)) { r.copy_from_slice(&x.wrapping_add(s).to_le_bytes()); }
    r
}

pub fn mistura(chave: &[u8; 32], conta: u32, nonce: &[u8; 12], dados: &mut [u8]) {
    for (i, p) in dados.chunks_mut(64).enumerate() {
        for (d, k) in p.iter_mut().zip(bloco(chave, conta.wrapping_add(i as u32), nonce)) { *d ^= k; }
    }
}

// Contas modulo 2^130 - 5, em pedacos de 26 bits
const M: u64 = (1 << 26) - 1;
struct Poly { r: [u64; 5], h: [u64; 5], s: u128 }

impl Poly {
    fn novo(chave: &[u8]) -> Poly {
        let n = u128::from_le_bytes(chave[..16].try_into().unwrap()) & 0x0fff_fffc_0fff_fffc_0fff_fffc_0fff_ffff;
        Poly { r: core::array::from_fn(|i| (n >> (26 * i)) as u64 & M), h: [0; 5], s: u128::from_le_bytes(chave[16..32].try_into().unwrap()) }
    }

    /// Completa o ultimo bloco com zeros, como o TLS pede
    fn poe(&mut self, dados: &[u8]) {
        for p in dados.chunks(16) {
            let mut b = [0; 16];
            b[..p.len()].copy_from_slice(p);
            let n = u128::from_le_bytes(b);
            for (i, h) in self.h.iter_mut().enumerate() { *h += (n >> (26 * i)) as u64 & M; }
            self.h[4] += 1 << 24;
            let (h, r) = (self.h, self.r);
            // O que passa de 2^130 volta multiplicado por 5
            let mut d: [u64; 5] = core::array::from_fn(|i| (0..5).map(|j| h[j] * if j <= i { r[i - j] } else { 5 * r[5 + i - j] }).sum());
            let mut vai = 0;
            for d in d.iter_mut() { *d += vai; vai = *d >> 26; *d &= M; }
            d[0] += vai * 5;
            d[1] += d[0] >> 26;
            d[0] &= M;
            self.h = d;
        }
    }

    fn fim(self) -> [u8; 16] {
        let mut h = self.h;
        for _ in 0..2 {
            let mut vai = 0;
            for h in h.iter_mut() { *h += vai; vai = *h >> 26; *h &= M; }
            h[0] += vai * 5;
        }
        // Se passou do modulo, fica com h - p; a escolha nao e um desvio
        let (mut g, mut vai) = ([0; 5], 5);
        for (g, h) in g.iter_mut().zip(h) { *g = h + vai; vai = *g >> 26; *g &= M; }
        let usa_g = vai.wrapping_neg();
        let n = (0..5).fold(0u128, |n, i| n.wrapping_add(((h[i] & !usa_g | g[i] & usa_g) as u128) << (26 * i)));
        n.wrapping_add(self.s).to_le_bytes()
    }
}

pub fn selo(chave: &[u8; 32], nonce: &[u8; 12], junto: &[u8], fechado: &[u8]) -> [u8; 16] {
    let mut p = Poly::novo(&bloco(chave, 0, nonce));
    p.poe(junto);
    p.poe(fechado);
    p.poe(&(junto.len() as u128 | (fechado.len() as u128) << 64).to_le_bytes());
    p.fim()
}
