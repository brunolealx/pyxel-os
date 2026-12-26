// Contas com numeros grandes, modulo um numero impar (Montgomery). So para conferir assinaturas, em que tudo e publico.
use core::cmp::Ordering;

/// Um numero de `N` pedacos de 64 bits, do menor para o maior
pub type Num<const N: usize> = [u64; N];

/// Dos bytes, do maior para o menor. None se nao couber.
pub fn de_bytes<const N: usize>(b: &[u8]) -> Option<Num<N>> {
    let b = &b[b.iter().position(|&b| b != 0).unwrap_or(b.len())..];
    if b.len() > N * 8 { return None; }
    let mut n = [0; N];
    for (i, &b) in b.iter().rev().enumerate() { n[i / 8] |= (b as u64) << (8 * (i % 8)); }
    Some(n)
}

/// O byte `i`, contando do menor
pub fn byte<const N: usize>(n: &Num<N>, i: usize) -> u8 { (n[i / 8] >> (8 * (i % 8))) as u8 }
pub fn bit<const N: usize>(n: &Num<N>, i: usize) -> bool { n[i / 64] >> (i % 64) & 1 != 0 }
pub fn zero<const N: usize>(n: &Num<N>) -> bool { n.iter().all(|&n| n == 0) }
pub fn menor<const N: usize>(a: &Num<N>, b: &Num<N>) -> bool { a.iter().rev().cmp(b.iter().rev()) == Ordering::Less }

fn soma<const N: usize>(a: &Num<N>, b: &Num<N>) -> (Num<N>, bool) {
    let (mut r, mut vai) = ([0; N], 0);
    for i in 0..N { let t = a[i] as u128 + b[i] as u128 + vai; r[i] = t as u64; vai = t >> 64; }
    (r, vai != 0)
}

fn tira<const N: usize>(a: &Num<N>, b: &Num<N>) -> Num<N> {
    let (mut r, mut falta) = ([0; N], false);
    for i in 0..N {
        let (t, x) = a[i].overflowing_sub(b[i]);
        let (t, y) = t.overflowing_sub(falta as u64);
        (r[i], falta) = (t, x | y);
    }
    r
}

/// O modulo, e o que as contas precisam saber dele. Os numeros la dentro andam multiplicados por 2^(64 N).
pub struct Modulo<const N: usize> { pub n: Num<N>, inverso: u64, r2: Num<N>, pub um: Num<N> }

impl<const N: usize> Modulo<N> {
    pub fn novo(n: Num<N>) -> Option<Self> {
        if n[0] & 1 == 0 || n[0] == 1 && n[1..].iter().all(|&n| n == 0) { return None; }
        // Cada volta dobra os bits certos do inverso
        let inverso = (0..6).fold(1u64, |i, _| i.wrapping_mul(2u64.wrapping_sub(n[0].wrapping_mul(i)))).wrapping_neg();
        let mut m = Modulo { n, inverso, r2: [0; N], um: [0; N] };
        let mut r = [0; N];
        r[0] = 1;
        for i in 0..128 * N {
            if i == 64 * N { m.um = r; }
            r = m.mais(&r, &r);
        }
        m.r2 = r;
        Some(m)
    }

    pub fn mais(&self, a: &Num<N>, b: &Num<N>) -> Num<N> {
        let (r, passou) = soma(a, b);
        if passou || !menor(&r, &self.n) { tira(&r, &self.n) } else { r }
    }
    pub fn menos(&self, a: &Num<N>, b: &Num<N>) -> Num<N> { if menor(a, b) { tira(&soma(a, &self.n).0, b) } else { tira(a, b) } }

    pub fn vezes(&self, a: &Num<N>, b: &Num<N>) -> Num<N> {
        let (mut t, mut alto) = ([0; N], 0u64);
        for &a in a {
            let mut vai = 0u128;
            for j in 0..N { let x = t[j] as u128 + a as u128 * b[j] as u128 + vai; t[j] = x as u64; vai = x >> 64; }
            let (a1, p1) = alto.overflowing_add(vai as u64);
            let m = t[0].wrapping_mul(self.inverso);
            let mut vai = (t[0] as u128 + m as u128 * self.n[0] as u128) >> 64;
            for j in 1..N { let x = t[j] as u128 + m as u128 * self.n[j] as u128 + vai; t[j - 1] = x as u64; vai = x >> 64; }
            let (a2, p2) = a1.overflowing_add(vai as u64);
            t[N - 1] = a2;
            alto = p1 as u64 + p2 as u64;
        }
        if alto != 0 || !menor(&t, &self.n) { tira(&t, &self.n) } else { t }
    }

    /// Leva um numero menor que o modulo para a forma das contas, e traz de volta
    pub fn entra(&self, a: &Num<N>) -> Num<N> { self.vezes(a, &self.r2) }
    pub fn sai(&self, a: &Num<N>) -> Num<N> { let mut um = [0; N]; um[0] = 1; self.vezes(a, &um) }

    pub fn eleva<const K: usize>(&self, a: &Num<N>, e: &Num<K>) -> Num<N> {
        (0..64 * K).rev().skip_while(|&i| !bit(e, i)).fold(self.um, |r, i| {
            let r = self.vezes(&r, &r);
            if bit(e, i) { self.vezes(&r, a) } else { r }
        })
    }

    /// So para um modulo primo
    pub fn inverte(&self, a: &Num<N>) -> Num<N> { let mut dois = [0; N]; dois[0] = 2; self.eleva(a, &tira(&self.n, &dois)) }
}
