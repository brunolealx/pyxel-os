// AES-128 no modo GCM (FIPS 197 e SP 800-38D), para os sites que nao tem o ChaCha20. A conta e feita com 64 bytes de
// uma vez, um bit de cada em cada numero: assim a caixa de substituicao e uma conta, e nao uma tabela, que contaria a
// chave pelo tempo do cache.

// Bit `i` de cada um dos 64 bytes. O byte `n` mora no bit `n` de todos.
type Fatias = [u64; 8];

fn fatia(b: &[u8; 64]) -> Fatias {
    let mut f = [0; 8];
    for (n, &b) in b.iter().enumerate() { for (i, f) in f.iter_mut().enumerate() { *f |= (b as u64 >> i & 1) << n; } }
    f
}
fn junta(f: &Fatias) -> [u8; 64] { core::array::from_fn(|n| (0..8).fold(0, |b, i| b | ((f[i] >> n & 1) as u8) << i)) }

/// Multiplica no corpo do AES, modulo x^8 + x^4 + x^3 + x + 1
fn vezes(a: &Fatias, b: &Fatias) -> Fatias {
    let mut t = [0; 15];
    for i in 0..8 { for j in 0..8 { t[i + j] ^= a[i] & b[j]; } }
    for i in (8..15).rev() { for d in [8, 7, 5, 4] { t[i - d] ^= t[i]; } }
    t[..8].try_into().unwrap()
}

fn quadrado(a: &Fatias) -> Fatias {
    let mut t = [0; 15];
    for i in 0..8 { t[2 * i] = a[i]; }
    for i in (8..15).rev() { for d in [8, 7, 5, 4] { t[i - d] ^= t[i]; } }
    t[..8].try_into().unwrap()
}

/// A caixa de substituicao: o inverso (a elevado a 254), e uma mistura de bits
fn troca(a: &Fatias) -> Fatias {
    let ate = |x: &Fatias, n: usize| (0..n).fold(*x, |x, _| quadrado(&x));
    let a3 = vezes(&quadrado(a), a);
    let a15 = vezes(&ate(&a3, 2), &a3);
    let a14 = vezes(&ate(&a3, 2), &quadrado(a));
    let v = vezes(&ate(&a15, 4), &a14); // 15 * 16 + 14 = 254
    core::array::from_fn(|i| {
        let x = v[i] ^ v[(i + 4) % 8] ^ v[(i + 5) % 8] ^ v[(i + 6) % 8] ^ v[(i + 7) % 8];
        if 0x63 >> i & 1 != 0 { !x } else { x }
    })
}

// Dentro de cada bloco de 16 bytes, em colunas de 4
const COLUNA: u64 = 0x1111_1111_1111_1111;
/// Cada linha anda para a esquerda tantas colunas quanto o numero dela
fn anda_linhas(x: u64) -> u64 {
    (0..4).fold(0, |r, l| {
        let mut linha = x & COLUNA << l;
        // Roda `4 * l` bits dentro de cada 16
        for _ in 0..l { linha = linha >> 4 & 0x0FFF_0FFF_0FFF_0FFF | (linha & 0x000F_000F_000F_000F) << 12; }
        r | linha
    })
}
/// O byte que esta `n` linhas abaixo, na mesma coluna
fn abaixo(x: u64, n: u32) -> u64 { (0..n).fold(x, |x, _| x >> 1 & 0x7777_7777_7777_7777 | (x & COLUNA) << 3) }

fn mistura_colunas(f: &Fatias) -> Fatias {
    let d: Fatias = core::array::from_fn(|i| f[i] ^ abaixo(f[i], 1));
    core::array::from_fn(|i| {
        // O dobro de d, mais os outros tres
        let dobro = (if i > 0 { d[i - 1] } else { 0 }) ^ if matches!(i, 0 | 1 | 3 | 4) { d[7] } else { 0 };
        dobro ^ abaixo(f[i], 1) ^ abaixo(f[i], 2) ^ abaixo(f[i], 3)
    })
}

pub struct Aes { chaves: [Fatias; 11], h: u128 }

impl Aes {
    pub fn novo(chave: &[u8; 16]) -> Aes {
        let mut k = [[0u8; 16]; 11];
        k[0] = *chave;
        let mut r = 1u8;
        for i in 1..11 {
            let antes = k[i - 1];
            let mut b = [0; 64];
            b[..4].copy_from_slice(&[antes[13], antes[14], antes[15], antes[12]]);
            let s = junta(&troca(&fatia(&b)));
            for j in 0..16 { k[i][j] = antes[j] ^ if j < 4 { s[j] ^ if j == 0 { r } else { 0 } } else { k[i][j - 4] }; }
            r = r << 1 ^ if r & 0x80 != 0 { 0x1B } else { 0 };
        }
        let mut a = Aes { chaves: k.map(|k| fatia(&core::array::from_fn(|i| k[i % 16]))), h: 0 };
        a.h = u128::from_be_bytes(a.blocos(&[0; 64])[..16].try_into().unwrap());
        a
    }

    fn blocos(&self, b: &[u8; 64]) -> [u8; 64] {
        let mut f = fatia(b);
        let soma = |f: &mut Fatias, k: &Fatias| f.iter_mut().zip(k).for_each(|(f, k)| *f ^= k);
        soma(&mut f, &self.chaves[0]);
        for (i, k) in self.chaves.iter().enumerate().skip(1) {
            f = troca(&f).map(anda_linhas);
            if i < 10 { f = mistura_colunas(&f); }
            soma(&mut f, k);
        }
        junta(&f)
    }

    fn fluxo(&self, nonce: &[u8; 12], conta: u32) -> [u8; 64] {
        let mut b = [0; 64];
        for (i, b) in b.chunks_exact_mut(16).enumerate() {
            b[..12].copy_from_slice(nonce);
            b[12..].copy_from_slice(&conta.wrapping_add(i as u32).to_be_bytes());
        }
        self.blocos(&b)
    }

    pub fn mistura(&self, nonce: &[u8; 12], dados: &mut [u8]) {
        for (i, p) in dados.chunks_mut(64).enumerate() {
            for (d, k) in p.iter_mut().zip(self.fluxo(nonce, 2 + 4 * i as u32)) { *d ^= k; }
        }
    }

    pub fn selo(&self, nonce: &[u8; 12], junto: &[u8], fechado: &[u8]) -> [u8; 16] {
        // Os multiplos de h por cada potencia de x, uma vez so por pacote
        let mut potencias = [self.h; 128];
        for i in 1..128 { let v = potencias[i - 1]; potencias[i] = v >> 1 ^ (v & 1).wrapping_neg() & 0xE1 << 120; }
        let tamanhos = ((junto.len() as u128 * 8) << 64 | fechado.len() as u128 * 8).to_be_bytes();
        let mut y = 0u128;
        for p in junto.chunks(16).chain(fechado.chunks(16)).chain([&tamanhos[..]]) {
            let mut b = [0; 16];
            b[..p.len()].copy_from_slice(p);
            let x = y ^ u128::from_be_bytes(b);
            y = potencias.iter().enumerate().fold(0, |z, (i, v)| z ^ (x >> (127 - i) & 1).wrapping_neg() & v);
        }
        let k = u128::from_be_bytes(self.fluxo(nonce, 1)[..16].try_into().unwrap());
        (y ^ k).to_be_bytes()
    }
}
