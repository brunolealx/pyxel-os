// Pendrives e leitores de cartao: ordens SCSI, embrulhadas do jeito que o USB pede. A que escreve
// so sai de `disco::grava`.
use super::disco::{setor_serve, SETOR};
use super::interrupcoes::agora;
use super::usb::{self, Guardador};
use super::controlador::{self, Erro, GRANDE};

const ESTA_PRONTO: u8 = 0x00;
const O_QUE_HOUVE: u8 = 0x03;
const QUEM_E: u8 = 0x12;
const TAMANHO: u8 = 0x25;
const LE: u8 = 0x28;
const LE_16: u8 = 0x88;
const TAMANHO_16: u8 = 0x9E;
const GRAVA: u8 = 0x2A;
const GRAVA_16: u8 = 0x8A;
const TERMINA: u8 = 0x35; // tira da memoria do pendrive e poe no disco dele

const PARA: u8 = 0x1B;
const TIRA: u8 = 2;
const DEIXA_TIRAR: u8 = 0x1E;
const CD: u8 = 5;

const PEDIDO: [u8; 4] = *b"USBC";
const RESPOSTA: [u8; 4] = *b"USBS";
const PRAZO: u64 = 20_000; // um HD externo pode ter que comecar a girar

#[derive(Clone, Copy, PartialEq)]
pub struct Pendrive { de: Guardador, parte: u8, pub setor: usize, pub setores: u64 }

impl Pendrive {
    // None se o cartao nao estiver no leitor, ou se nao for um disco
    fn acha(de: Guardador, parte: u8) -> Option<Pendrive> {
        let mut d = Pendrive { de, parte, setor: SETOR, setores: 0 };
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
        d.setor = setor as usize;
        setor_serve(d.setor).then_some(d)
    }

    /// Se e um CD, tira ele, como o Windows faz ao ejetar
    fn ejeta_cd(de: Guardador, parte: u8) -> bool {
        let d = Pendrive { de, parte, setor: SETOR, setores: 0 };
        let mut v = [0; 36];
        if d.tenta(&[QUEM_E, 0, 0, 0, 36, 0], &mut v).is_none_or(|n| n == 0) || v[0] & 0x1F != CD { return false; }
        let _ = d.ordem(&[DEIXA_TIRAR, 0, 0, 0, 0, 0], &mut []);
        // O aparelho pode sair antes de responder
        let _ = d.ordem(&[PARA, 0, 0, 0, TIRA, 0], &mut []);
        true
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
            controlador::dorme(50);
        }
    }

    // Perguntar o que houve tambem limpa o aviso. Ha dois formatos de resposta.
    fn motivo(&self) -> Result<u8, Erro> {
        let mut v = [0; 18];
        let n = self.ordem(&[O_QUE_HOUVE, 0, 0, 0, 18, 0], &mut v)?;
        match v[0] & 0x7F {
            0x70 | 0x71 if n >= 3 => Ok(v[2] & 15),
            0x72 | 0x73 if n >= 2 => Ok(v[1] & 15),
            _ => Err(Erro::Falhou),
        }
    }

    /// Uma ordem, com novas tentativas se o aparelho reclamar
    fn tenta(&self, ordem: &[u8], para: &mut [u8]) -> Option<usize> {
        for _ in 0..3 {
            match self.ordem(ordem, para) {
                Ok(n) => return Some(n),
                Err(Erro::Sumiu) => return None,
                Err(e) => match self.motivo() {
                    Err(Erro::Sumiu) => return None,
                    // Alguns gravam na hora e nao conhecem TERMINA. Um aviso passageiro (6) pede nova tentativa.
                    Ok(5) if ordem[0] == TERMINA && matches!(e, Erro::Recusou) => return Some(0),
                    _ => {}
                }
            }
        }
        None
    }

    /// Manda a ordem, recebe os dados e confere a resposta. Devolve quantos bytes vieram.
    fn ordem(&self, ordem: &[u8], para: &mut [u8]) -> Result<usize, Erro> { self.ordem_com(ordem, &[], para) }

    // O mesmo, mas `de` vai junto. So um dos dois tem dados.
    fn ordem_com(&self, ordem: &[u8], de: &[u8], para: &mut [u8]) -> Result<usize, Erro> {
        let Guardador { controle: c, vaga: v, dentro, fora, .. } = self.de;
        // O aparelho pode ter saido, e outro ter ficado com a vaga
        if !usb::ainda_esta(&self.de) { return Err(Erro::Sumiu); }
        let numero = agora() as u32;
        let mut m = [0; 31];
        m[..4].copy_from_slice(&PEDIDO);
        m[4..8].copy_from_slice(&numero.to_le_bytes());
        m[8..12].copy_from_slice(&((para.len() + de.len()) as u32).to_le_bytes());
        (m[12], m[13], m[14]) = (if de.is_empty() { 0x80 } else { 0 }, self.parte, ordem.len() as u8);
        m[15..15 + ordem.len()].copy_from_slice(ordem);
        let r = (|| {
            controlador::manda(c, v, fora, &m)?;
            let mut veio = 0;
            if !de.is_empty() {
                match controlador::manda_muito(c, v, fora, de, PRAZO) {
                    Ok(n) => veio = n,
                    Err(Erro::Recusou) => controlador::destrava(c, v, fora)?,
                    Err(e) => return Err(e),
                }
            }
            if !para.is_empty() {
                match controlador::recebe(c, v, dentro, para, PRAZO) {
                    Ok(n) => veio = n,
                    // Sem dados para dar, ele trava o canal, mas ainda responde
                    Err(Erro::Recusou) => controlador::destrava(c, v, dentro)?,
                    Err(e) => return Err(e),
                }
            }
            let mut r = [0; 13];
            let n = match controlador::recebe(c, v, dentro, &mut r, PRAZO) {
                Err(Erro::Recusou) => { controlador::destrava(c, v, dentro)?; controlador::recebe(c, v, dentro, &mut r, PRAZO)? }
                n => n?,
            };
            if n != 13 || r[..4] != RESPOSTA || r[4..8] != numero.to_le_bytes() || r[12] > 1 { return Err(Erro::Falhou); }
            Ok(if r[12] == 0 { Ok(veio) } else { Err(Erro::Recusou) })
        })();
        match r {
            Ok(r) => r,
            // Perdeu o passo: recomeca a conversa do zero
            Err(Erro::Falhou | Erro::Recusou) => {
                controlador::pede(c, v, 0x21, 0xFF, 0, self.de.parte as u16, &mut []).and_then(|_| controlador::destrava(c, v, dentro)).and_then(|_| controlador::destrava(c, v, fora))
                    .map_or(Err(Erro::Sumiu), |_| Err(Erro::Falhou))
            }
            Err(e) => Err(e),
        }
    }

    pub fn le(&self, setor: u64, para: &mut [u8]) -> Option<()> {
        for (i, parte) in para.chunks_mut(GRANDE).enumerate() {
            let s = setor + (i * (GRANDE / self.setor)) as u64;
            let n = (parte.len() / self.setor) as u32;
            let (o, tam) = pedido(LE, LE_16, s, n);
            if self.tenta(&o[..tam], parte)? != parte.len() { return None; }
        }
        Some(())
    }

    pub fn escreve(&self, setor: u64, de: &[u8]) -> Option<()> {
        for (i, parte) in de.chunks(GRANDE).enumerate() {
            let (o, tam) = pedido(GRAVA, GRAVA_16, setor + (i * (GRANDE / SETOR)) as u64, (parte.len() / SETOR) as u32);
            let mut foi = false;
            for _ in 0..3 {
                match self.ordem_com(&o[..tam], parte, &mut []) {
                    Ok(n) if n == parte.len() => { foi = true; break; }
                    Err(Erro::Sumiu) => return None,
                    _ => {
                        // 7 = protegido contra gravacao: insistir nao adianta
                        if matches!(self.motivo(), Ok(7) | Err(Erro::Sumiu)) { return None; }
                    }
                }
            }
            if !foi { return None; }
        }
        self.tenta(&[TERMINA, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut [])?;
        Some(())
    }
}

/// Uma ordem de ler ou gravar; a de 16 bytes e para os lugares depois de 2 TB
fn pedido(curta: u8, longa: u8, setor: u64, n: u32) -> ([u8; 16], usize) {
    let (mut o, s, n) = ([0; 16], setor.to_be_bytes(), n.to_be_bytes());
    if setor >> 32 == 0 {
        o[0] = curta;
        o[2..6].copy_from_slice(&s[4..]);
        o[7..9].copy_from_slice(&n[2..]);
        return (o, 10);
    }
    o[0] = longa;
    o[2..10].copy_from_slice(&s);
    o[10..14].copy_from_slice(&n);
    (o, 16)
}

/// Alguns adaptadores de rede chegam como um CD com o driver do Windows, e so viram rede depois que o CD sai
pub fn tira_cd(g: Guardador) -> bool { (0..g.partes).any(|p| Pendrive::ejeta_cd(g, p)) }

/// Os que tem um disco dentro agora
pub fn todos() -> impl Iterator<Item = Pendrive> {
    usb::guardadores().into_iter().flat_map(|g| (0..g.partes).filter_map(move |p| Pendrive::acha(g, p)))
}
