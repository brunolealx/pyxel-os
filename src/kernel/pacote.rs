// Abre os pacotes em que os programas de Linux chegam: gzip (RFC 1951 e 1952) com um tar dentro.
// O pacote vem de fora: toda leitura confere o tamanho, e nada passa do limite que quem chamou deu.
use alloc::{boxed::Box, vec, vec::Vec};

mod prova;
use prova::PACOTE;

type Feito<T = ()> = Result<T, &'static str>;
const RUIM: &str = "O pacote veio estragado.";
const GRANDE: &str = "Nao ha memoria para abrir o pacote.";
const BITS: usize = 15;

/// Le os bits do menor para o maior
struct Bits<'a> { de: &'a [u8], i: usize, tem: u64, n: u32 }
impl Bits<'_> {
    fn enche(&mut self) {
        while self.n <= 56 {
            let Some(&b) = self.de.get(self.i) else { return };
            self.tem |= (b as u64) << self.n;
            self.n += 8;
            self.i += 1;
        }
    }
    fn tira(&mut self, n: u32) -> Feito<usize> {
        if self.n < n { self.enche(); }
        if self.n < n { return Err(RUIM); }
        let v = self.tem & ((1 << n) - 1);
        self.tem >>= n;
        self.n -= n;
        Ok(v as usize)
    }
    fn letra(&mut self, t: &Tabela) -> Feito<usize> {
        if self.n < BITS as u32 { self.enche(); }
        let e = t.0[self.tem as usize & ((1 << BITS) - 1)];
        if e == 0 { return Err(RUIM); }
        self.tira((e & 15) as u32)?;
        Ok((e >> 4) as usize)
    }
    /// Volta para o comeco de um byte
    fn alinha(&mut self) {
        self.i -= (self.n / 8) as usize;
        (self.tem, self.n) = (0, 0);
    }
}

/// Cada combinacao de 15 bits leva direto a letra, e a quantos bits ela tem
struct Tabela(Vec<u16>);
impl Tabela {
    fn nova() -> Self { Tabela(vec![0; 1 << BITS]) }
    fn monta(&mut self, tamanhos: &[u8]) -> Feito {
        self.0.fill(0);
        let mut quantos = [0u32; BITS + 1];
        for &t in tamanhos { quantos[t as usize] += 1; }
        quantos[0] = 0;
        let (mut codigo, mut proximo) = (0u32, [0u32; BITS + 2]);
        for t in 1..=BITS { codigo = (codigo + quantos[t - 1]) << 1; proximo[t] = codigo; if codigo + quantos[t] > 1 << t { return Err(RUIM); } }
        for (letra, &t) in tamanhos.iter().enumerate().filter(|l| *l.1 != 0) {
            let c = proximo[t as usize];
            proximo[t as usize] += 1;
            let primeiro = (c.reverse_bits() >> (32 - t as u32)) as usize;
            for i in (primeiro..1 << BITS).step_by(1 << t) { self.0[i] = (letra as u16) << 4 | t as u16; }
        }
        Ok(())
    }
}

const TAMANHOS: [(u16, u8); 29] = [(3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2),
    (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0)];
const DISTANCIAS: [(u16, u8); 30] = [(1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (7, 1), (9, 2), (13, 2), (17, 3), (25, 3), (33, 4), (49, 4), (65, 5), (97, 5), (129, 6), (193, 6),
    (257, 7), (385, 7), (513, 8), (769, 8), (1025, 9), (1537, 9), (2049, 10), (3073, 10), (4097, 11), (6145, 11), (8193, 12), (12289, 12), (16385, 13), (24577, 13)];

fn cabe(v: &mut Vec<u8>, n: usize, max: usize) -> Feito {
    if v.len() + n > max { return Err(GRANDE); }
    v.try_reserve(n).map_err(|_| GRANDE)
}

fn infla(b: &mut Bits, v: &mut Vec<u8>, max: usize, t: &mut [Tabela; 2]) -> Feito {
    let comeco = v.len();
    loop {
        let ultimo = b.tira(1)? == 1;
        match b.tira(2)? {
            0 => {
                b.alinha();
                let c = b.de.get(b.i..b.i + 4).ok_or(RUIM)?;
                let n = u16::from_le_bytes([c[0], c[1]]);
                if n != !u16::from_le_bytes([c[2], c[3]]) { return Err(RUIM); }
                let d = b.de.get(b.i + 4..b.i + 4 + n as usize).ok_or(RUIM)?;
                cabe(v, d.len(), max)?;
                v.extend_from_slice(d);
                b.i += 4 + n as usize;
                if ultimo { return Ok(()); }
                continue;
            }
            1 => {
                let fixos: [u8; 288] = core::array::from_fn(|i| match i { 0..=143 => 8, 144..=255 => 9, 256..=279 => 7, _ => 8 });
                t[0].monta(&fixos)?;
                t[1].monta(&[5; 30])?;
            }
            2 => {
                let (letras, distancias, dos_tamanhos) = (b.tira(5)? + 257, b.tira(5)? + 1, b.tira(4)? + 4);
                if letras > 286 || distancias > 30 { return Err(RUIM); }
                let mut curtos = [0; 19];
                for i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].into_iter().take(dos_tamanhos) { curtos[i] = b.tira(3)? as u8; }
                t[0].monta(&curtos)?;
                let (mut todos, mut i) = ([0u8; 320], 0);
                while i < letras + distancias {
                    let (valor, vezes) = match b.letra(&t[0])? {
                        n @ 0..=15 => (n as u8, 1),
                        16 => (*i.checked_sub(1).and_then(|i: usize| todos.get(i)).ok_or(RUIM)?, 3 + b.tira(2)?),
                        17 => (0, 3 + b.tira(3)?),
                        _ => (0, 11 + b.tira(7)?),
                    };
                    if i + vezes > letras + distancias { return Err(RUIM); }
                    todos[i..i + vezes].fill(valor);
                    i += vezes;
                }
                t[0].monta(&todos[..letras])?;
                t[1].monta(&todos[letras..letras + distancias])?;
            }
            _ => return Err(RUIM),
        }
        loop {
            match b.letra(&t[0])? {
                c @ 0..=255 => { if v.len() == v.capacity() || v.len() >= max { cabe(v, 1, max)?; } v.push(c as u8); }
                256 => break,
                n => {
                    let (n, mais) = *TAMANHOS.get(n - 257).ok_or(RUIM)?;
                    let n = n as usize + b.tira(mais as u32)?;
                    let (d, mais) = *DISTANCIAS.get(b.letra(&t[1])?).ok_or(RUIM)?;
                    let d = d as usize + b.tira(mais as u32)?;
                    if d > v.len() - comeco { return Err(RUIM); }
                    cabe(v, n, max)?;
                    let de = v.len() - d;
                    if d >= n { v.extend_from_within(de..de + n); } else { for i in 0..n { v.push(v[de + i]); } }
                }
            }
        }
        if ultimo { return Ok(()); }
    }
}

pub fn soma(v: &[u8]) -> u32 {
    let mut t = [0u32; 256];
    for (i, e) in t.iter_mut().enumerate() { *e = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ c >> 1 } else { c >> 1 }); }
    !v.iter().fold(!0, |c, &b| t[(c as u8 ^ b) as usize] ^ c >> 8)
}

/// Um gzip, ou varios seguidos, que viram uma coisa so
pub fn abre(de: &[u8], max: usize) -> Feito<Vec<u8>> {
    let mut v = Vec::new();
    let mut t = Box::new([Tabela::nova(), Tabela::nova()]);
    let mut i = 0;
    // O fim diz o tamanho: reservar de uma vez evita ter duas copias enquanto cresce
    let dito = de.last_chunk::<4>().map_or(0, |c| u32::from_le_bytes(*c) as usize);
    if dito <= max && dito / 1100 <= de.len() { v.try_reserve_exact(dito).map_err(|_| GRANDE)?; }
    while i < de.len() {
        let c = de.get(i..i + 10).ok_or(RUIM)?;
        if c[..3] != [0x1F, 0x8B, 8] || c[3] & 0xE0 != 0 { return Err(RUIM); }
        let marcas = c[3];
        i += 10;
        if marcas & 4 != 0 { let n = de.get(i..i + 2).ok_or(RUIM)?; i += 2 + u16::from_le_bytes([n[0], n[1]]) as usize; }
        for m in [8, 16] { if marcas & m != 0 { i += de.get(i..).ok_or(RUIM)?.iter().position(|&b| b == 0).ok_or(RUIM)? + 1; } }
        if marcas & 2 != 0 { i += 2; }
        let comeco = v.len();
        let mut b = Bits { de, i, tem: 0, n: 0 };
        infla(&mut b, &mut v, max, &mut t)?;
        b.alinha();
        let fim = de.get(b.i..b.i + 8).ok_or(RUIM)?;
        let novo = &v[comeco..];
        if fim[..4] != soma(novo).to_le_bytes() || fim[4..] != (novo.len() as u32).to_le_bytes() { return Err(RUIM); }
        i = b.i + 8;
    }
    Ok(v)
}

fn frase(b: &[u8]) -> &str { core::str::from_utf8(b.split(|&c| c == 0).next().unwrap_or(b"")).unwrap_or("") }

/// Um arquivo de dentro do tar. Se for uma ligacao para outro da mesma pasta, o outro.
pub fn acha<'a>(tar: &'a [u8], nome: &str) -> Option<&'a [u8]> {
    let mut procura = nome;
    let mut outro;
    for _ in 0..4 {
        let mut i = 0;
        let mut achado = None;
        while let Some(c) = tar.get(i..i + 512) {
            i += 512;
            // Um pacote do Alpine sao tres tar seguidos, e entre eles pode haver blocos vazios
            if c.iter().all(|&b| b == 0) { continue; }
            let tam = usize::from_str_radix(frase(&c[124..136]).trim(), 8).ok()?;
            let dados = tar.get(i..i.checked_add(tam)?)?;
            i += tam.checked_next_multiple_of(512)?;
            if frase(&c[..100]).trim_start_matches("./") == procura { achado = Some((c[156], frase(&c[157..257]), dados)); break; }
        }
        match achado? {
            (b'0' | 0, _, dados) => return Some(dados),
            (b'2', para, _) if !para.contains('/') => {
                outro = alloc::format!("{}{para}", &procura[..procura.rfind('/').map_or(0, |i| i + 1)]);
                procura = &outro;
            }
            _ => return None,
        }
    }
    None
}

/// Pacotes conhecidos abrem, e os estragados sao recusados sem derrubar nada
pub fn prova() -> Result<usize, &'static str> {
    let tar = abre(PACOTE, 1 << 20)?;
    let certo = |c: &[u8]| c.len() == 9000 && c.iter().enumerate().all(|(i, &b)| b == b"pyxel os "[i % 9] ^ (i / 900) as u8);
    if !acha(&tar, "usr/lib/coisa.so").is_some_and(certo) || acha(&tar, "solto.txt") != Some(b"so isto\n") || acha(&tar, "nada").is_some() { return Err("abriu errado"); }
    if abre(PACOTE, 5000).is_ok() { return Err("passou do limite"); }
    let mut b = PACOTE.to_vec();
    for i in 0..b.len() {
        for m in [1, 0x80, 0xFF] {
            b[i] ^= m;
            if let Ok(t) = abre(&b, 1 << 20) { if t != tar { return Err("aceitou um estragado"); } }
            b[i] ^= m;
        }
        if abre(&b[..i], 1 << 20).is_ok_and(|t| t == tar) { return Err("aceitou um cortado"); }
    }
    let mut t = tar.clone();
    for i in 0..t.len().min(3000) { t[i] ^= 0xFF; let _ = acha(&t, "usr/lib/coisa.so"); t[i] ^= 0xFF; }
    Ok(PACOTE.len() * 4)
}
