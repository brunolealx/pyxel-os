//! O planeta do fundo: 100 pedacos, um para cada 1% do kernel proprio. Os que ja estao no
//! lugar crescem a partir do centro; os outros flutuam em volta, mais perto a cada passo.
//!
//! So contas com inteiros, para servir tambem ao kernel. A unidade e o ponto do desenho,
//! que vira um bloco de varios pixels em telas grandes.

const PEDACOS: usize = 100;
const RAIO: i32 = 72;
/// Metade do lado do quadrado onde tudo cabe, com os pedacos soltos.
pub const ALCANCE: i32 = 108;
/// Nenhum pedaco passa desta distancia do proprio centro.
const RAIO_PEDACO: i32 = 20;

const MAR: [u32; 5] = [0x0B1B4D, 0x12368C, 0x1D5FD1, 0x2B93EA, 0x5CC8F7];
const TERRA: [u32; 5] = [0x0D3B3A, 0x14695A, 0x23A06F, 0x5BCB7B, 0xB4EB94];
const NUVEM: [u32; 5] = [0x33427A, 0x6478B4, 0x9DB2DE, 0xD3E0F7, 0xFFFFFF];
const ROCHA: [u32; 5] = [0x4A1530, 0x7A2433, 0xB8432F, 0xEE7A35, 0xFFC24D];

pub fn mistura(a: u32, b: u32, quanto_b: u32) -> u32 {
    [16, 8, 0].iter().fold(0, |n, d| {
        n | (((a >> d & 0xFF) * (256 - quanto_b) + (b >> d & 0xFF) * quanto_b) >> 8) << d
    })
}

/// Um numero embaralhado, sempre o mesmo para a mesma entrada.
pub fn sorteio(n: u32) -> u32 {
    let n = (n ^ (n >> 16)).wrapping_mul(0x45D9F3B);
    let n = (n ^ (n >> 16)).wrapping_mul(0x45D9F3B);
    n ^ (n >> 16)
}

fn quadrado(x: i32, y: i32) -> i32 { x * x + y * y }

/// Os centros dos pedacos, bem espalhados, do meio do planeta para a borda.
fn centros() -> [(i32, i32); PEDACOS] {
    let mut c = [(0, 0); PEDACOS];
    let mut n = 7;
    for i in 1..PEDACOS {
        let mut melhor = -1;
        for _ in 0..40 {
            let s = sorteio(n);
            n += 1;
            let p = ((s & 0xFFFF) as i32 % (2 * RAIO + 1) - RAIO, (s >> 16) as i32 % (2 * RAIO + 1) - RAIO);
            if quadrado(p.0, p.1) > (RAIO - 4) * (RAIO - 4) {
                continue;
            }
            let perto = c[..i].iter().map(|q| quadrado(p.0 - q.0, p.1 - q.1)).min().unwrap_or(0);
            if perto > melhor {
                (melhor, c[i]) = (perto, p);
            }
        }
    }
    c.sort_unstable_by_key(|p| quadrado(p.0, p.1));
    c
}

/// Ruido suave de 0 a 255, com um valor sorteado a cada 256 unidades.
fn ruido(p: [i32; 3], semente: u32) -> i32 {
    let suave = |v: i32| { let f = v & 255; f * f * (768 - 2 * f) >> 16 };
    let canto = |x: i32, y: i32, z: i32| {
        let n = (x as u32).wrapping_mul(0x9E3779B1) ^ (y as u32).wrapping_mul(0x85EBCA77) ^ (z as u32).wrapping_mul(0xC2B2AE3D);
        (sorteio(n.wrapping_add(semente)) & 255) as i32
    };
    let entre = |a: i32, b: i32, f: i32| a + ((b - a) * f >> 8);
    let [x, y, z] = p.map(|v| v >> 8);
    let [fx, fy, fz] = p.map(suave);
    let plano = |z| {
        entre(entre(canto(x, y, z), canto(x + 1, y, z), fx), entre(canto(x, y + 1, z), canto(x + 1, y + 1, z), fx), fy)
    };
    entre(plano(z), plano(z + 1), fz)
}

/// Quanta luz bate neste ponto da esfera, de 0 a 4, com um pontilhado entre um tom e outro.
fn luz(x: i32, y: i32) -> usize {
    let z = (RAIO * RAIO - quadrado(x, y)).max(0).isqrt();
    let l = ((-5 * x - 5 * y + 6 * z) * 100 / (RAIO * 9)).max(0);
    let ponto = [[0, 10], [15, 5]][(y & 1) as usize][(x & 1) as usize];
    ((l + ponto) / 23).min(4) as usize
}

fn superficie(x: i32, y: i32) -> u32 {
    let z = (RAIO * RAIO - quadrado(x, y)).max(0).isqrt();
    let l = luz(x, y);
    let p = [x + 300, y + 300, z + 300];
    let altura = (ruido(p.map(|v| v * 7), 1) * 4 + ruido(p.map(|v| v * 15), 2) * 2 + ruido(p.map(|v| v * 31), 3)) / 7;
    // As nuvens sao faixas deitadas
    let nuvem = (ruido([p[0] * 5, p[1] * 17, p[2] * 5], 4) * 2 + ruido([p[0] * 14, p[1] * 40, p[2] * 14], 5)) / 3;
    if nuvem > 182 { NUVEM[l] } else if altura > 126 { TERRA[l] } else { MAR[l] }
}

/// Desenha pelo `ponto(x, y, cor, forca)`, com o centro do planeta em 0,0 e a forca ate 256.
pub fn desenha(pronto: u32, mut ponto: impl FnMut(i32, i32, u32, u32)) {
    let prontos = (pronto as usize).min(PEDACOS);
    let faltam = (PEDACOS - prontos) as i32;
    let centros = centros();

    // Um brilho em volta, e a sombra de onde o planeta vai ficar
    for y in -ALCANCE..ALCANCE {
        for x in -ALCANCE..ALCANCE {
            let d = quadrado(x, y).isqrt();
            if d < RAIO {
                ponto(x, y, 0x0B0620, 110);
            } else if d < RAIO + 14 {
                ponto(x, y, 0x5CC8F7, ((RAIO + 14 - d) * (12 + prontos as i32 / 10)) as u32 / 3);
            }
        }
    }

    // Os soltos primeiro, para os que estao no lugar ficarem na frente
    for i in (0..PEDACOS).rev() {
        let (cx, cy) = centros[i];
        let solto = i >= prontos;
        let s = sorteio(i as u32 + 900);
        // Distancia extra em 1/256 e giro com seno e cosseno em 1/64
        let (longe, (cos, sen)) = if solto {
            let giros = [(61, 18), (61, -18), (55, 32), (55, -32), (45, 45), (45, -45)];
            (30 + faltam * 45 / 100 + (s % 24) as i32 * faltam / 100, giros[(s >> 8) as usize % giros.len()])
        } else {
            (0, (64, 0))
        };
        let (dx, dy) = (cx + cx * longe / 256, cy + cy * longe / 256);
        for y in -RAIO_PEDACO..=RAIO_PEDACO {
            for x in -RAIO_PEDACO..=RAIO_PEDACO {
                let (ox, oy) = (cx + (x * cos + y * sen) / 64, cy + (y * cos - x * sen) / 64);
                if quadrado(ox, oy) >= RAIO * RAIO {
                    continue;
                }
                let meu = quadrado(ox - cx, oy - cy);
                // Distancia ate a emenda mais proxima; negativa fora do pedaco
                let mut emenda = i32::MAX;
                for (j, o) in centros.iter().enumerate() {
                    // Entre dois pedacos no lugar nao sobra emenda
                    let dele = quadrado(ox - o.0, oy - o.1);
                    if j != i && dele - meu < 200 {
                        if dele < meu || (dele == meu && j < i) {
                            emenda = -1;
                            break;
                        }
                        if solto || j >= prontos {
                            let entre = quadrado(o.0 - cx, o.1 - cy).isqrt().max(1);
                            emenda = emenda.min((dele - meu) / (2 * entre));
                        }
                    }
                }
                match emenda {
                    ..0 => {}
                    // O lado de dentro da rocha, ainda quente
                    0 => ponto(dx + x, dy + y, ROCHA[luz(ox, oy).max(1)], 256),
                    _ => ponto(dx + x, dy + y, superficie(ox, oy), 256),
                }
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn pinta(pronto: u32) -> Vec<u32> {
        let lado = 2 * ALCANCE;
        let mut v = vec![0; (lado * lado) as usize];
        desenha(pronto, |x, y, cor, forca| {
            assert!((-ALCANCE..ALCANCE).contains(&x) && (-ALCANCE..ALCANCE).contains(&y), "{pronto}%: {x},{y}");
            if forca == 256 { v[((y + ALCANCE) * lado + x + ALCANCE) as usize] = cor; }
        });
        v
    }

    #[test]
    fn cabe_no_quadro_e_muda_a_cada_passo() {
        let mut antes = Vec::new();
        for pronto in 0..=100 {
            let agora = pinta(pronto);
            assert!(agora != antes, "{pronto}% igual ao anterior");
            antes = agora;
        }
    }

    #[test]
    fn inteiro_com_tudo_pronto() {
        let v = pinta(100);
        for y in -ALCANCE..ALCANCE {
            for x in -ALCANCE..ALCANCE {
                let cor = v[((y + ALCANCE) * 2 * ALCANCE + x + ALCANCE) as usize];
                assert_eq!(cor != 0, quadrado(x, y) < RAIO * RAIO, "{x},{y}");
                assert!(!ROCHA.contains(&cor), "emenda aberta em {x},{y}");
            }
        }
    }

    #[test]
    fn etapas_somam_cem() {
        use crate::progresso::{kernel_pronto, ETAPAS};
        assert_eq!(ETAPAS.iter().map(|e| e.1).sum::<u32>(), 100);
        assert!(ETAPAS.iter().all(|e| e.2 <= 100));
        assert!(kernel_pronto() <= 100);
    }
}
