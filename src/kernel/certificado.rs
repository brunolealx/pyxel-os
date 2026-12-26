// Certificados X.509: se o site e mesmo quem diz ser. Segue a corrente de quem assinou quem, do site ate uma das
// autoridades de `raizes`. Na duvida, recusa. Nao pergunta se um certificado foi cancelado antes da hora.
use alloc::vec::Vec;

use super::cripto::assinatura::{Chave, Jeito, Resumo::*};
use super::der::{Der, BITS, BYTES, INTEIRO, LISTA, NOME};
use super::raizes::RAIZES;

/// Em quem confiar: o nome e a chave publica (SPKI), como estao no certificado dela
pub type Raiz<'a> = (&'a [u8], &'a [u8]);

pub const NAO_LI: &str = "Nao entendi o certificado do site.";
const LOGICO: u8 = 1;
const ASSINATURAS: usize = 10; // assinaturas conferidas, no maximo, para nao ficar rodando em uma corrente feita de proposito
// O relogio do computador guarda a hora do lugar, e nao se sabe qual: a diferenca vai ate 14 horas
const FOLGA: i64 = 14 * 60;

pub struct Certificado<'a> {
    assinado: &'a [u8],
    jeito: Option<Jeito>,
    assinatura: &'a [u8],
    dono: &'a [u8],
    quem_assinou: &'a [u8],
    de: i64,
    ate: i64,
    chave: &'a [u8],
    autoridade: bool,
    abaixo: Option<usize>,
    assina_outros: bool,
    para_sites: bool,
    nomes: Option<&'a [u8]>,
    estranho: bool, // tem algo obrigatorio que o Pyxel nao conhece
}

fn jeito(alg: &[u8]) -> Option<Jeito> {
    let mut d = Der(alg);
    let nome = d.pega(NOME)?;
    const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 1];
    const ECDSA: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 4, 3];
    let (&ultimo, comeco) = nome.split_last()?;
    let r = match (comeco, ultimo) { (RSA, 11) | (ECDSA, 2) => Sha256, (RSA, 12) | (ECDSA, 3) => Sha384, (RSA, 13) | (ECDSA, 4) => Sha512, _ => return None };
    Some(if comeco == RSA { Jeito::Rsa(r) } else { Jeito::Curva(r) })
}

/// A chave publica de um SPKI
pub fn chave(spki: &[u8]) -> Option<Chave<'_>> {
    let mut d = Der(spki);
    let mut alg = Der(d.pega(LISTA)?);
    let bits = d.pega(BITS)?.strip_prefix(&[0])?;
    match alg.pega(NOME)? {
        [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 1, 1] => {
            let mut k = Der(Der(bits).pega(LISTA)?);
            Some(Chave::Rsa { n: k.pega(INTEIRO)?, e: k.pega(INTEIRO)? })
        }
        [0x2A, 0x86, 0x48, 0xCE, 0x3D, 2, 1] => match alg.pega(NOME)? {
            [0x2A, 0x86, 0x48, 0xCE, 0x3D, 3, 1, 7] => Some(Chave::P256(bits)),
            [0x2B, 0x81, 4, 0, 34] => Some(Chave::P384(bits)),
            _ => None,
        },
        _ => None,
    }
}

/// Minutos desde o ano zero do calendario de hoje
pub fn minutos(ano: i64, mes: i64, dia: i64, hora: i64, minuto: i64) -> i64 {
    // O ano comeca em marco: o dia a mais fica no fim
    let (a, m) = if mes > 2 { (ano, mes - 3) } else { (ano - 1, mes + 9) };
    let dias = a * 365 + a.div_euclid(4) - a.div_euclid(100) + a.div_euclid(400) + (m * 153 + 2) / 5 + dia;
    (dias * 24 + hora) * 60 + minuto
}

fn data((tipo, t, _): (u8, &[u8], &[u8])) -> Option<i64> {
    let (ano, resto) = t.split_at_checked(match tipo { 0x17 => 2, 0x18 => 4, _ => return None })?;
    if resto.len() != 11 || resto[10] != b'Z' || !ano.iter().chain(&resto[..10]).all(u8::is_ascii_digit) { return None; }
    let n = |b: &[u8]| b.iter().fold(0, |n, b| n * 10 + (b - b'0') as i64);
    let ano = match (tipo, n(ano)) { (0x17, a) => a + if a < 50 { 2000 } else { 1900 }, (_, a) => a };
    Some(minutos(ano, n(&resto[..2]), n(&resto[2..4]), n(&resto[4..6]), n(&resto[6..8])))
}

impl<'a> Certificado<'a> {
    pub fn le(b: &'a [u8]) -> Option<Self> {
        let mut fora = Der(b);
        let mut d = Der(fora.pega(LISTA)?);
        let (tipo, dentro, assinado) = d.item()?;
        let (alg, assinatura) = (d.pega(LISTA)?, d.pega(BITS)?.strip_prefix(&[0])?);
        if tipo != LISTA || !fora.0.is_empty() || !d.0.is_empty() { return None; }
        let mut d = Der(dentro);
        // So a versao 3, que tem as extensoes
        if d.pega(0xA0)? != [INTEIRO, 1, 2] { return None; }
        d.pega(INTEIRO)?;
        if d.pega(LISTA)? != alg { return None; }
        let quem_assinou = d.pega(LISTA)?;
        let mut validade = Der(d.pega(LISTA)?);
        let (de, ate) = (data(validade.item()?)?, data(validade.item()?)?);
        let (dono, chave) = (d.pega(LISTA)?, d.pega(LISTA)?);
        let mut c = Certificado { assinado, jeito: jeito(alg), assinatura, dono, quem_assinou, de, ate, chave, autoridade: false, abaixo: None, assina_outros: true, para_sites: true, nomes: None, estranho: false };
        d.talvez(0x81);
        d.talvez(0x82);
        let mut extensoes = Der(Der(d.talvez(0xA3).unwrap_or(&[LISTA, 0])).pega(LISTA)?);
        if !d.0.is_empty() { return None; }
        let mut vistas = Vec::new();
        while !extensoes.0.is_empty() {
            let mut e = Der(extensoes.pega(LISTA)?);
            let nome = e.pega(NOME)?;
            let obrigatoria = e.talvez(LOGICO).is_some_and(|b| b != [0]);
            let mut v = Der(e.pega(BYTES)?);
            if vistas.contains(&nome) { return None; }
            vistas.push(nome);
            match nome {
                [0x55, 0x1D, 19] => {
                    let mut l = Der(v.pega(LISTA)?);
                    c.autoridade = l.talvez(LOGICO).is_some_and(|b| b != [0]);
                    c.abaixo = match l.talvez(INTEIRO) { None => None, Some(&[n]) if n < 0x80 => Some(n as usize), Some(_) => return None };
                }
                // Os bits vem do mais alto para o mais baixo: o 5 e assinar certificados
                [0x55, 0x1D, 15] => c.assina_outros = v.pega(BITS)?.get(1).is_some_and(|b| b & 4 != 0),
                [0x55, 0x1D, 37] => {
                    let mut usos = Der(v.pega(LISTA)?);
                    c.para_sites = false;
                    while !usos.0.is_empty() { c.para_sites |= matches!(usos.pega(NOME)?, [0x2B, 6, 1, 5, 5, 7, 3, 1] | [0x55, 0x1D, 37, 0]); }
                }
                [0x55, 0x1D, 17] => c.nomes = Some(v.pega(LISTA)?),
                // As regras de quem emitiu nao mudam nada aqui
                [0x55, 0x1D, 32] => {}
                _ => c.estranho |= obrigatoria,
            }
        }
        Some(c)
    }

    pub fn chave(&self) -> Option<Chave<'a>> { chave(self.chave) }

    fn vale_em(&self, agora: i64) -> bool { self.de - FOLGA <= agora && agora <= self.ate + FOLGA }

    /// Se e deste site. `nome` ja vem em minusculas.
    fn e_de(&self, nome: &str, ip: Option<[u8; 4]>) -> bool {
        let mut nomes = Der(self.nomes.unwrap_or(&[]));
        while let Some((tipo, n, _)) = nomes.item() {
            let serve = match (tipo, ip) { (0x82, None) => combina(n, nome.as_bytes()), (0x87, Some(ip)) => n == ip, _ => false };
            if serve { return true; }
        }
        false
    }

    fn assinado_por(&self, spki: &[u8], restam: &mut usize) -> bool {
        if *restam == 0 { return false; }
        *restam -= 1;
        let (Some(k), Some(j)) = (chave(spki), self.jeito) else { return false };
        k.confere(j, self.assinado, self.assinatura)
    }

    /// `nivel` e quantas autoridades ja ficaram para baixo
    fn chega(&self, outros: &[Certificado], raizes: &[Raiz], agora: i64, nivel: usize, restam: &mut usize) -> bool {
        if raizes.iter().any(|r| r.0 == self.quem_assinou && self.assinado_por(r.1, restam)) { return true; }
        nivel < 6 && outros.iter().any(|o| {
            o.dono == self.quem_assinou && o.autoridade && o.assina_outros && o.para_sites && !o.estranho && o.abaixo.is_none_or(|n| nivel <= n) && o.vale_em(agora)
                && self.assinado_por(o.chave, restam) && o.chega(outros, raizes, agora, nivel + 1, restam)
        })
    }
}

// `*.site.com` vale para um nome so no lugar do asterisco, e nunca para um pais inteiro
fn combina(certo: &[u8], nome: &[u8]) -> bool {
    if certo.eq_ignore_ascii_case(nome) { return true; }
    let (Some(fim), Some(i)) = (certo.strip_prefix(b"*"), nome.iter().position(|&b| b == b'.')) else { return false };
    i > 0 && fim.first() == Some(&b'.') && fim[1..].contains(&b'.') && fim.eq_ignore_ascii_case(&nome[i..])
}

/// Confere a corrente que o site mandou, com o certificado dele primeiro. `mais` sao autoridades que a pessoa pos.
pub fn confere(corrente: &[Certificado], site: &str, ip: Option<[u8; 4]>, mais: &[Raiz], agora: i64) -> Result<(), &'static str> {
    let (c, outros) = corrente.split_first().ok_or("O site nao mandou um certificado.")?;
    if !c.e_de(site, ip) { return Err("O certificado e de outro site. Alguem pode estar no meio do caminho."); }
    if !c.vale_em(agora) { return Err(if agora < c.de { "O certificado do site ainda nao vale. Veja se o relogio do computador esta certo, com: date" } else { "O certificado do site venceu. Veja se o relogio do computador esta certo, com: date" }); }
    if !c.para_sites || c.estranho { return Err("O certificado do site nao serve para isso."); }
    let raizes: Vec<Raiz> = RAIZES.iter().map(|r| (r.0, r.1)).chain(mais.iter().copied()).collect();
    if c.chega(outros, &raizes, agora, 0, &mut { ASSINATURAS }) { Ok(()) } else { Err("Nao conheco quem garante o certificado do site. Alguem pode estar no meio do caminho.") }
}

/// Uma autoridade a mais, do certificado dela em DER
pub fn raiz(b: &[u8]) -> Option<Raiz<'_>> {
    let c = Certificado::le(b)?;
    (c.autoridade && c.assina_outros && chave(c.chave).is_some()).then_some((c.dono, c.chave))
}
