// Data e hora do relogio da placa-mae (CMOS), do jeito que ele estiver ajustado, sem fuso.
use super::portas::{manda, pega};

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
