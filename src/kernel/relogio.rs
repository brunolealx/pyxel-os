// Data e hora do relogio da placa-mae (CMOS), do jeito que ele estiver ajustado, sem fuso.
use super::{certificado::minutos, portas::{manda, pega}};

#[derive(Clone, Copy, PartialEq)]
pub struct Hora { pub ano: u16, pub mes: u8, pub dia: u8, pub hora: u8, pub minuto: u8, pub segundo: u8 }

fn registro(n: u8) -> u8 {
    unsafe {
        manda(0x70, n);
        pega(0x71)
    }
}

fn bruto() -> [u8; 6] {
    // Enquanto ele se atualiza, os numeros nao valem
    for _ in 0..100_000 {
        if registro(0x0A) & 0x80 == 0 { break; }
    }
    [9, 8, 7, 4, 2, 0].map(registro)
}

pub fn le() -> Option<Hora> {
    // Duas leituras iguais: nenhuma pegou o relogio no meio de uma virada
    let mut v = bruto();
    for _ in 0..5 {
        let outra = bruto();
        if outra == v { return converte(v, registro(0x0B)); }
        v = outra;
    }
    None
}

fn converte(v: [u8; 6], jeito: u8) -> Option<Hora> {
    let binario = jeito & 4 != 0;
    let n = |b: u8| if binario { b } else { (b >> 4) * 10 + (b & 15) };
    let mut hora = n(v[3] & 0x7F);
    // Relogio de 12 horas: o bit mais alto diz que e de tarde
    if jeito & 2 == 0 { hora = hora % 12 + if v[3] & 0x80 != 0 { 12 } else { 0 }; }
    let h = Hora { ano: 2000 + n(v[0]) as u16, mes: n(v[1]), dia: n(v[2]), hora, minuto: n(v[4]), segundo: n(v[5]) };
    ((1..=12).contains(&h.mes) && (1..=31).contains(&h.dia) && h.hora < 24 && h.minuto < 60 && h.segundo < 60).then_some(h)
}

const DE_1970: i64 = 719_469 * 24 * 60; // o que `minutos` da para 1/1/1970

/// A data de um item do FAT, em milissegundos desde 1970. Zero: ele nao tem uma que preste.
pub fn do_fat(dia: u32, hora: u32) -> u64 {
    let (ano, mes, d) = (1980 + (dia >> 9), dia >> 5 & 15, dia & 31);
    let (h, m, s) = (hora >> 11, hora >> 5 & 63, (hora & 31) * 2);
    if !(1..=12).contains(&mes) || d == 0 || h > 23 || m > 59 || s > 59 { return 0; }
    ((minutos(ano.into(), mes.into(), d.into(), h.into(), m.into()) - DE_1970) as u64 * 60 + s as u64) * 1000
}

/// O contrario. O FAT vai de 1980 a 2107, de dois em dois segundos.
pub fn para_fat(ms: u64) -> (u16, u16) {
    let s = ms / 1000;
    let dias = (s / 86_400) as i64;
    let Some(ano) = (1980..2108).rev().find(|&a| minutos(a, 1, 1, 0, 0) - DE_1970 <= dias * 1440) else { return (0x21, 0) };
    if dias * 1440 >= minutos(2108, 1, 1, 0, 0) - DE_1970 { return (0xFF9F, 0xBF7D); }
    let comeco = |m| (minutos(ano, m, 1, 0, 0) - DE_1970) / 1440;
    let mes = (1..13).rev().find(|&m| comeco(m) <= dias).unwrap_or(1);
    let (dia, s) = (dias - comeco(mes) + 1, s % 86_400);
    (((ano - 1980) << 9 | mes << 5 | dia) as u16, ((s / 3600) << 11 | (s / 60 % 60) << 5 | s % 60 / 2) as u16)
}
