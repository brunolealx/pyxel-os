#![no_std]
#![no_main]
use pyxel::{cor, diz, dorme, Cor};

pyxel::programa!(principal);

fn principal(ate: &str) {
    cor(Cor::Ciano);
    for n in 1..=ate.parse::<u64>().unwrap_or(10) {
        dorme(1000);
        diz!("  {n}");
    }
}
