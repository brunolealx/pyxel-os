#![no_std]
#![no_main]
use pyxel::{cor, diz, escreve, grava_arquivo, le_arquivo, linha, tempo, Cor};

pyxel::programa!(principal);

const RECORDE: &str = "recorde.txt";

/// Em quantas tentativas foi a melhor vez
fn recorde() -> Option<u64> {
    let mut b = [0; 20];
    let n = le_arquivo(RECORDE, &mut b)?.min(b.len());
    core::str::from_utf8(&b[..n]).ok()?.trim().parse().ok()
}

fn principal(_: &str) {
    let segredo = 1 + (tempo().wrapping_mul(6364136223846793005) >> 33) % 100;
    diz!("  Pensei em um numero de 1 a 100. Qual e?");
    let antes = recorde();
    if let Some(r) = antes { diz!("  O seu recorde e acertar em {r}."); }
    let mut guarda = [0; 20];
    for tentativa in 1u64.. {
        cor(Cor::Verde);
        escreve(b"  numero> ");
        cor(Cor::Normal);
        match linha(&mut guarda).trim().parse::<u64>() {
            Err(_) => diz!("  Isso nao e um numero. Para desistir, Ctrl+C."),
            Ok(n) if n < segredo => diz!("  E maior que {n}."),
            Ok(n) if n > segredo => diz!("  E menor que {n}."),
            Ok(_) => {
                cor(Cor::Amarelo);
                diz!("  Acertou em {tentativa}!");
                if antes.is_none_or(|r| tentativa < r) {
                    // O numero, em letras, do fim para o comeco
                    let (mut b, mut i, mut n) = ([0; 20], 20, tentativa);
                    while n > 0 { i -= 1; b[i] = b'0' + (n % 10) as u8; n /= 10; }
                    if grava_arquivo(RECORDE, &b[i..]) { diz!("  E o novo recorde."); }
                }
                return;
            }
        }
    }
}
