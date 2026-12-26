// QR code: um endereco comprido vira um desenho que a camera do celular le. So o que e preciso para isso: letras
// de um byte, correcao de erros do tipo L, e ate 858 letras.
use alloc::{vec, vec::Vec};

// Por versao: letras de correcao em cada bloco, e quantos blocos
const CORRECAO: [(usize, usize); 20] = [(7, 1), (10, 1), (15, 1), (20, 1), (26, 1), (18, 2), (20, 2), (24, 2), (30, 2), (18, 4),
    (20, 4), (24, 4), (26, 4), (30, 4), (22, 6), (24, 6), (28, 6), (30, 6), (28, 7), (28, 8)];

pub struct Qr { pub lado: usize, pontos: Vec<bool>, fixo: Vec<bool> }

fn vezes(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0u8, |r, i| (r << 1) ^ if r & 0x80 != 0 { 0x1D } else { 0 } ^ if b >> i & 1 != 0 { a } else { 0 })
}

fn correcao(dados: &[u8], n: usize) -> Vec<u8> {
    let mut divisor = vec![0u8; n];
    divisor[n - 1] = 1;
    let mut raiz = 1;
    for _ in 0..n {
        for j in 0..n { divisor[j] = vezes(divisor[j], raiz) ^ if j + 1 < n { divisor[j + 1] } else { 0 }; }
        raiz = vezes(raiz, 2);
    }
    let mut r = vec![0u8; n];
    for b in dados {
        let f = b ^ r.remove(0);
        r.push(0);
        for (x, d) in r.iter_mut().zip(&divisor) { *x ^= vezes(*d, f); }
    }
    r
}

/// Quantos pontos sobram para os dados
fn cabem(v: usize) -> usize {
    let mut n = (16 * v + 128) * v + 64;
    if v >= 2 { let a = v / 7 + 2; n -= (25 * a - 10) * a - 55; if v >= 7 { n -= 36; } }
    n
}

impl Qr {
    pub fn faz(texto: &[u8]) -> Option<Self> {
        let v = (1..=20).find(|&v| {
            let (c, b) = CORRECAO[v - 1];
            texto.len() + if v < 10 { 2 } else { 3 } <= cabem(v) / 8 - c * b
        })?;
        let (c, blocos) = CORRECAO[v - 1];
        let total = cabem(v) / 8;
        // Tudo anda meio byte, por causa dos quatro bits do comeco
        let mut metades = vec![4u8];
        if v >= 10 { metades.extend([(texto.len() >> 12) as u8, (texto.len() >> 8) as u8 & 15]); }
        metades.extend([(texto.len() >> 4) as u8 & 15, texto.len() as u8 & 15]);
        for b in texto { metades.extend([b >> 4, b & 15]); }
        metades.push(0);
        let mut dados: Vec<u8> = metades.chunks(2).map(|m| m[0] << 4 | m[1]).collect();
        let quer = total - c * blocos;
        for enche in [0xEC, 0x11].into_iter().cycle() { if dados.len() >= quer { break; } dados.push(enche); }
        // Os ultimos blocos tem um byte a mais
        let (curtos, curto) = (blocos - total % blocos, total / blocos - c);
        let mut partes = Vec::new();
        let mut i = 0;
        for b in 0..blocos {
            let n = curto + (b >= curtos) as usize;
            let d = &dados[i..i + n];
            partes.push((d, correcao(d, c)));
            i += n;
        }
        let mut fila = Vec::new();
        for i in 0..=curto { fila.extend(partes.iter().filter_map(|p| p.0.get(i))); }
        for i in 0..c { fila.extend(partes.iter().map(|p| p.1[i])); }

        let lado = v * 4 + 17;
        let mut q = Qr { lado, pontos: vec![false; lado * lado], fixo: vec![false; lado * lado] };
        q.moldes(v);
        q.poe_dados(&fila);
        let melhor = (0..8).min_by_key(|&m| { q.mascara(m); q.formato(m); let p = q.feiura(); q.mascara(m); p })?;
        q.mascara(melhor);
        q.formato(melhor);
        Some(q)
    }

    pub fn escuro(&self, x: usize, y: usize) -> bool { self.pontos[y * self.lado + x] }
    fn poe(&mut self, x: usize, y: usize, sim: bool) { let i = y * self.lado + x; self.pontos[i] = sim; self.fixo[i] = true; }

    fn moldes(&mut self, v: usize) {
        let n = self.lado;
        for i in 0..n { self.poe(6, i, i % 2 == 0); self.poe(i, 6, i % 2 == 0); }
        for (cx, cy) in [(3, 3), (n - 4, 3), (3, n - 4)] {
            for y in (cy as isize - 4).max(0) as usize..(cy + 5).min(n) {
                for x in (cx as isize - 4).max(0) as usize..(cx + 5).min(n) {
                    let d = x.abs_diff(cx).max(y.abs_diff(cy));
                    self.poe(x, y, d != 2 && d != 4);
                }
            }
        }
        if v >= 2 {
            let quantos = v / 7 + 2;
            let passo = (v * 4 + 4).div_ceil(quantos * 2 - 2) * 2;
            let onde = |i: usize| if i == 0 { 6 } else { n - 7 - (quantos - 1 - i) * passo };
            for a in 0..quantos {
                for b in 0..quantos {
                    if (a, b) == (0, 0) || (a, b) == (0, quantos - 1) || (a, b) == (quantos - 1, 0) { continue; }
                    let (cx, cy) = (onde(a), onde(b));
                    for y in cy - 2..=cy + 2 { for x in cx - 2..=cx + 2 { self.poe(x, y, x.abs_diff(cx).max(y.abs_diff(cy)) != 1); } }
                }
            }
        }
        self.formato(0);
        if v >= 7 {
            let resto = (0..12).fold(v, |r, _| r << 1 ^ (r >> 11) * 0x1F25);
            let bits = v << 12 | resto;
            for i in 0..18 { let (a, b) = (n - 11 + i % 3, i / 3); self.poe(a, b, bits >> i & 1 != 0); self.poe(b, a, bits >> i & 1 != 0); }
        }
    }

    fn formato(&mut self, mascara: usize) {
        let n = self.lado;
        let d = 1 << 3 | mascara; // 1 = correcao L
        let resto = (0..10).fold(d, |r, _| r << 1 ^ (r >> 9) * 0x537);
        let bits = (d << 10 | resto) ^ 0x5412;
        let b = |i: usize| bits >> i & 1 != 0;
        for i in 0..6 { self.poe(8, i, b(i)); }
        self.poe(8, 7, b(6));
        self.poe(8, 8, b(7));
        self.poe(7, 8, b(8));
        for i in 9..15 { self.poe(14 - i, 8, b(i)); }
        for i in 0..8 { self.poe(n - 1 - i, 8, b(i)); }
        for i in 8..15 { self.poe(8, n - 15 + i, b(i)); }
        self.poe(8, n - 8, true);
    }

    // De duas em duas colunas, da direita para a esquerda, subindo e descendo
    fn poe_dados(&mut self, dados: &[u8]) {
        let n = self.lado;
        let mut i = 0;
        for par in 0..(n - 1) / 2 {
            let direita = n - 1 - par * 2;
            let direita = if direita <= 6 { direita - 1 } else { direita };
            for k in 0..n {
                for x in [direita, direita - 1] {
                    let y = if par % 2 == 0 { n - 1 - k } else { k };
                    if !self.fixo[y * n + x] && i < dados.len() * 8 {
                        self.pontos[y * n + x] = dados[i / 8] >> (7 - i % 8) & 1 != 0;
                        i += 1;
                    }
                }
            }
        }
    }

    fn mascara(&mut self, m: usize) {
        for y in 0..self.lado {
            for x in 0..self.lado {
                let troca = match m {
                    0 => (x + y) % 2, 1 => y % 2, 2 => x % 3, 3 => (x + y) % 3, 4 => (x / 3 + y / 2) % 2,
                    5 => x * y % 2 + x * y % 3, 6 => (x * y % 2 + x * y % 3) % 2, _ => ((x + y) % 2 + x * y % 3) % 2,
                } == 0;
                let i = y * self.lado + x;
                self.pontos[i] ^= troca && !self.fixo[i];
            }
        }
    }

    // Quanto pior para a camera, maior: riscos compridos, quadrados cheios, e muito mais de uma cor
    fn feiura(&self) -> usize {
        let n = self.lado;
        let mut p = 0;
        for deitado in [true, false] {
            for a in 0..n {
                let (mut cor, mut seguidos) = (false, 0);
                for b in 0..n {
                    let c = if deitado { self.escuro(b, a) } else { self.escuro(a, b) };
                    if c == cor { seguidos += 1; } else { (cor, seguidos) = (c, 1); }
                    p += match seguidos { 5 => 3, 6.. => 1, _ => 0 };
                }
            }
        }
        for y in 1..n { for x in 1..n { let c = self.escuro(x, y); if c == self.escuro(x - 1, y) && c == self.escuro(x, y - 1) && c == self.escuro(x - 1, y - 1) { p += 3; } } }
        let escuros = self.pontos.iter().filter(|p| **p).count();
        p + (escuros * 100 / (n * n)).abs_diff(50) / 5 * 10
    }
}

/// Todos os tamanhos dao o desenho que um leitor de verdade ja leu
pub fn prova() -> u32 {
    let mut todos = Vec::new();
    for n in (1..=858).step_by(23) {
        let texto: Vec<u8> = (0..n).map(|i| b'!' + (i * 7 % 90) as u8).collect();
        let Some(q) = Qr::faz(&texto) else { return 0 };
        todos.extend(q.pontos.chunks(8).map(|c| c.iter().fold(0u8, |b, p| b << 1 | *p as u8)));
    }
    if Qr::faz(&[b'a'; 859]).is_some() { return 0; }
    crate::kernel::pacote::soma(&todos)
}
