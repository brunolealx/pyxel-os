// X25519 (RFC 7748): os dois lados combinam uma chave sem que ela passe pela rede.

// Numeros modulo 2^255 - 19, em pedacos de 51 bits
type Campo = [u64; 5];
const M: u64 = (1 << 51) - 1;

fn soma(a: &Campo, b: &Campo) -> Campo { core::array::from_fn(|i| a[i] + b[i]) }
// Antes de tirar, poe 16 vezes o modulo: nenhum pedaco fica negativo
fn tira(a: &Campo, b: &Campo) -> Campo { arruma(core::array::from_fn(|i| a[i] + ((if i == 0 { M - 18 } else { M }) << 4) - b[i])) }

fn arruma(mut a: Campo) -> Campo {
    let mut vai = 0;
    for a in a.iter_mut() { *a += vai; vai = *a >> 51; *a &= M; }
    a[0] += vai * 19;
    a
}

fn vezes(a: &Campo, b: &Campo) -> Campo {
    let t: [u128; 5] = core::array::from_fn(|i| (0..5).map(|j| a[j] as u128 * if j <= i { b[i - j] as u128 } else { 19 * b[5 + i - j] as u128 }).sum());
    let (mut r, mut vai) = ([0; 5], 0u128);
    for (r, t) in r.iter_mut().zip(t) { let t = t + vai; *r = t as u64 & M; vai = t >> 51; }
    // O que sobrou volta multiplicado por 19
    let t = r[0] as u128 + vai * 19;
    r[0] = t as u64 & M;
    r[1] += (t >> 51) as u64;
    r
}

fn inverso(a: &Campo) -> Campo {
    // a elevado a p - 2 = 2^255 - 21: todos os bits, menos o 2 e o 4
    (0..255).rev().fold([1, 0, 0, 0, 0], |r, i| {
        let r = vezes(&r, &r);
        if matches!(i, 2 | 4) { r } else { vezes(&r, a) }
    })
}

fn de_bytes(b: &[u8; 32]) -> Campo {
    let n = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    [n(0) & M, n(6) >> 3 & M, n(12) >> 6 & M, n(19) >> 1 & M, n(24) >> 12 & M]
}

fn para_bytes(a: Campo) -> [u8; 32] {
    let mut a = arruma(arruma(a));
    // Se passou do modulo, somar 19 faz sair um bit no fim
    let vai = a.iter().fold(19, |v, a| (a + v) >> 51);
    a[0] += 19 * vai;
    let mut v = 0;
    for a in a.iter_mut() { *a += v; v = *a >> 51; *a &= M; }
    let p = [a[0] | a[1] << 51, a[1] >> 13 | a[2] << 38, a[2] >> 26 | a[3] << 25, a[3] >> 39 | a[4] << 12];
    core::array::from_fn(|i| (p[i / 8] >> (8 * (i % 8))) as u8)
}

fn troca_se(se: u64, a: &mut Campo, b: &mut Campo) {
    let m = core::hint::black_box(se.wrapping_neg());
    for (a, b) in a.iter_mut().zip(b) { let t = m & (*a ^ *b); *a ^= t; *b ^= t; }
}

pub fn combina(segredo: &[u8; 32], ponto: &[u8; 32]) -> [u8; 32] {
    let mut k = *segredo;
    k[0] &= 248;
    k[31] = k[31] & 127 | 64;
    let x1 = de_bytes(ponto);
    let (mut x2, mut z2, mut x3, mut z3) = ([1, 0, 0, 0, 0], [0; 5], x1, [1, 0, 0, 0, 0]);
    let mut antes = 0;
    for i in (0..255).rev() {
        let bit = (k[i / 8] >> (i % 8) & 1) as u64;
        troca_se(antes ^ bit, &mut x2, &mut x3);
        troca_se(antes ^ bit, &mut z2, &mut z3);
        antes = bit;
        let (a, b, c, d) = (soma(&x2, &z2), tira(&x2, &z2), soma(&x3, &z3), tira(&x3, &z3));
        let (aa, bb, da, cb) = (vezes(&a, &a), vezes(&b, &b), vezes(&d, &a), vezes(&c, &b));
        let e = tira(&aa, &bb);
        let (s, t) = (soma(&da, &cb), tira(&da, &cb));
        x3 = vezes(&s, &s);
        z3 = vezes(&x1, &vezes(&t, &t));
        x2 = vezes(&aa, &bb);
        z2 = vezes(&e, &soma(&aa, &vezes(&e, &[121665, 0, 0, 0, 0])));
    }
    troca_se(antes, &mut x2, &mut x3);
    troca_se(antes, &mut z2, &mut z3);
    para_bytes(vezes(&x2, &inverso(&z2)))
}

/// A parte que pode ser mostrada
pub fn publica(segredo: &[u8; 32]) -> [u8; 32] {
    let mut nove = [0; 32];
    nove[0] = 9;
    combina(segredo, &nove)
}
