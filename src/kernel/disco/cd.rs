// O que e igual em todo leitor de CD e DVD, IDE ou SATA. Um bloco do CD tem 2048 bytes, ou 4 setores.
use super::{Leitor, SETOR};

pub const ORDEM_TAM: usize = 12;
const BLOCO: usize = 2048;
const POR_VEZ: usize = 16; // blocos
const TEM_DISCO: u8 = 0;
const QUE_ERRO: u8 = 0x03;
const TAMANHO: u8 = 0x25;
const LE: u8 = 0x28;

pub trait Pacote {
    fn tipo(&self) -> &'static str;
    fn pede(&mut self, ordem: [u8; ORDEM_TAM], para: &mut [u8]) -> Option<()>;
}

pub struct Cd<P> { p: P, blocos: u64 }

impl<P: Pacote> Cd<P> {
    pub fn novo(p: P) -> Self {
        let mut cd = Cd { p, blocos: 0 };
        // Com um disco recem posto, as primeiras respostas sao so o aviso de que ele mudou
        for _ in 0..4 {
            if cd.p.pede([TEM_DISCO; ORDEM_TAM], &mut []).is_some() { break; }
            let mut o = [0; ORDEM_TAM];
            (o[0], o[4]) = (QUE_ERRO, 18);
            let _ = cd.p.pede(o, &mut [0; 18]);
        }
        let (mut o, mut v) = ([0; ORDEM_TAM], [0; 8]);
        o[0] = TAMANHO;
        if cd.p.pede(o, &mut v).is_some() && u32::from_be_bytes([v[4], v[5], v[6], v[7]]) as usize == BLOCO {
            cd.blocos = u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as u64 + 1;
        }
        cd
    }
}

impl<P: Pacote> Leitor for Cd<P> {
    fn tipo(&self) -> &'static str { self.p.tipo() }
    fn setores(&self) -> u64 { self.blocos * 4 }

    fn le(&mut self, setor: u64, para: &mut [u8]) -> Option<()> {
        let mut junto = [0; BLOCO];
        let (mut s, mut feito) = (setor, 0);
        while feito < para.len() {
            let falta = para.len() - feito;
            let mut o = [0; ORDEM_TAM];
            o[0] = LE;
            o[2..6].copy_from_slice(&((s / 4) as u32).to_be_bytes());
            let dentro = (s % 4) as usize * SETOR;
            if dentro == 0 && falta >= BLOCO {
                let n = (falta / BLOCO).min(POR_VEZ);
                o[8] = n as u8;
                self.p.pede(o, &mut para[feito..feito + n * BLOCO])?;
                feito += n * BLOCO;
                s += n as u64 * 4;
            } else {
                o[8] = 1;
                self.p.pede(o, &mut junto)?;
                let n = falta.min(BLOCO - dentro);
                para[feito..feito + n].copy_from_slice(&junto[dentro..dentro + n]);
                feito += n;
                s += (n / SETOR) as u64;
            }
        }
        Some(())
    }
}
