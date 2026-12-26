// Pendrives e leitores de cartao: ordens SCSI, embrulhadas do jeito que o USB pede. So as ordens
// que perguntam e leem: nenhuma escreve.
use super::disco::SETOR;
use super::interrupcoes::agora;
use super::usb::{self, Guardador};
use super::xhci::{self, Erro, GRANDE};

const ESTA_PRONTO: u8 = 0x00;
const O_QUE_HOUVE: u8 = 0x03;
const QUEM_E: u8 = 0x12;
const TAMANHO: u8 = 0x25;
const LE: u8 = 0x28;
const LE_16: u8 = 0x88;
const TAMANHO_16: u8 = 0x9E;

const PEDIDO: [u8; 4] = *b"USBC";
const RESPOSTA: [u8; 4] = *b"USBS";
const PRAZO: u64 = 20_000; // um HD externo pode ter que comecar a girar

#[derive(Clone, Copy)]
pub struct Pendrive { de: Guardador, parte: u8, pub setores: u64 }

impl Pendrive {
    // None se o cartao nao estiver no leitor, ou se nao for um disco
    fn acha(de: Guardador, parte: u8) -> Option<Pendrive> {
        let mut d = Pendrive { de, parte, setores: 0 };
        let mut v = [0; 36];
        let n = d.tenta(&[QUEM_E, 0, 0, 0, 36, 0], &mut v)?;
        if n == 0 || v[0] != 0 { return None; }
        d.fica_pronto()?;
        let mut v = [0; 8];
        d.tenta(&[TAMANHO, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut v).filter(|&n| n == 8)?;
        let n32 = |v: &[u8]| u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as u64;
        let (mut ultimo, mut setor) = (n32(&v), n32(&v[4..]));
        if ultimo == u32::MAX as u64 {
            // Mais de 2 TB
            let mut v = [0; 32];
            d.tenta(&[TAMANHO_16, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0], &mut v).filter(|&n| n >= 12)?;
            (ultimo, setor) = (n32(&v) << 32 | n32(&v[4..]), n32(&v[8..]));
        }
        d.setores = ultimo.checked_add(1)?;
        (setor == SETOR as u64).then_some(d)
    }

    fn fica_pronto(&self) -> Option<()> {
        let fim = agora() + PRAZO;
        loop {
            match self.ordem(&[ESTA_PRONTO, 0, 0, 0, 0, 0], &mut []) {
                Ok(_) => return Some(()),
                Err(Erro::Recusou) => {}
                Err(_) => return None,
            }
            let mut v = [0; 18];
            self.ordem(&[O_QUE_HOUVE, 0, 0, 0, 18, 0], &mut v).ok()?;
            // 2 = nao esta pronto (0x3A: vazio), 6 = acabou de ligar
            let espera = match (v[2] & 15, v[12]) { (2, 0x3A) => false, (0 | 2 | 6, _) => true, _ => false };
            if !espera || agora() > fim { return None; }
            xhci::dorme(50);
        }
    }

    /// Uma ordem, com novas tentativas se o aparelho reclamar
    fn tenta(&self, ordem: &[u8], para: &mut [u8]) -> Option<usize> {
        for _ in 0..3 {
            match self.ordem(ordem, para) {
                Ok(n) => return Some(n),
                Err(Erro::Sumiu) => return None,
                // Perguntar o que houve tambem limpa a reclamacao
                Err(_) => { let _ = self.ordem(&[O_QUE_HOUVE, 0, 0, 0, 18, 0], &mut [0; 18]); }
            }
        }
        None
    }

    /// Manda a ordem, recebe os dados e confere a resposta. Devolve quantos bytes vieram.
    fn ordem(&self, ordem: &[u8], para: &mut [u8]) -> Result<usize, Erro> {
        let Guardador { controle: c, vaga: v, dentro, fora, .. } = self.de;
        // O aparelho pode ter saido, e outro ter ficado com a vaga
        if !usb::ainda_esta(&self.de) { return Err(Erro::Sumiu); }
        let numero = agora() as u32;
        let mut m = [0; 31];
        m[..4].copy_from_slice(&PEDIDO);
        m[4..8].copy_from_slice(&numero.to_le_bytes());
        m[8..12].copy_from_slice(&(para.len() as u32).to_le_bytes());
        (m[12], m[13], m[14]) = (0x80, self.parte, ordem.len() as u8);
        m[15..15 + ordem.len()].copy_from_slice(ordem);
        let r = (|| {
            xhci::manda(c, v, fora, &m)?;
            let mut veio = 0;
            if !para.is_empty() {
                match xhci::recebe(c, v, dentro, para, PRAZO) {
                    Ok(n) => veio = n,
                    // Sem dados para dar, ele trava o canal, mas ainda responde
                    Err(Erro::Recusou) => xhci::destrava(c, v, dentro)?,
                    Err(e) => return Err(e),
                }
            }
            let mut r = [0; 13];
            let n = match xhci::recebe(c, v, dentro, &mut r, PRAZO) {
                Err(Erro::Recusou) => { xhci::destrava(c, v, dentro)?; xhci::recebe(c, v, dentro, &mut r, PRAZO)? }
                n => n?,
            };
            if n != 13 || r[..4] != RESPOSTA || r[4..8] != numero.to_le_bytes() || r[12] > 1 { return Err(Erro::Falhou); }
            Ok(if r[12] == 0 { Ok(veio) } else { Err(Erro::Recusou) })
        })();
        match r {
            Ok(r) => r,
            // Perdeu o passo: recomeca a conversa do zero
            Err(Erro::Falhou | Erro::Recusou) => {
                xhci::pede(c, v, 0x21, 0xFF, 0, self.de.parte as u16, &mut []).and_then(|_| xhci::destrava(c, v, dentro)).and_then(|_| xhci::destrava(c, v, fora))
                    .map_or(Err(Erro::Sumiu), |_| Err(Erro::Falhou))
            }
            Err(e) => Err(e),
        }
    }

    pub fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        for (i, parte) in para.chunks_mut(GRANDE).enumerate() {
            let s = setor + (i * (GRANDE / SETOR)) as u64;
            let n = (parte.len() / SETOR) as u32;
            if s.checked_add(n as u64)? > self.setores { return None; }
            let (s8, n4) = (s.to_be_bytes(), n.to_be_bytes());
            let veio = if s >> 32 == 0 {
                self.tenta(&[LE, 0, s8[4], s8[5], s8[6], s8[7], 0, n4[2], n4[3], 0], parte)?
            } else {
                let mut o = [0; 16];
                o[0] = LE_16;
                o[2..10].copy_from_slice(&s8);
                o[10..14].copy_from_slice(&n4);
                self.tenta(&o, parte)?
            };
            if veio != parte.len() { return None; }
        }
        Some(())
    }
}

/// Os que tem um disco dentro agora
pub fn todos() -> impl Iterator<Item = Pendrive> {
    usb::guardadores().into_iter().flat_map(|g| (0..g.partes).filter_map(move |p| Pendrive::acha(g, p)))
}
