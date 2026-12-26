#![no_std]
#![no_main]
use pyxel::{cor, diz, escreve, linha, tempo, Cor};

pyxel::programa!(principal);

fn principal(_: &str) {
    let segredo = 1 + (tempo().wrapping_mul(6364136223846793005) >> 33) % 100;
    diz!("  Pensei em um numero de 1 a 100. Qual e?");
    let mut guarda = [0; 20];
    for tentativa in 1.. {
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
                return;
            }
        }
    }
}
