// TLS 1.3 (RFC 8446), o cadeado do HTTPS, do lado de quem visita. So a versao 1.3: as antigas tem jeitos fracos que
// nao vale a pena ter aqui. Combina a chave com X25519, e fecha os pacotes com ChaCha20-Poly1305 ou AES-128-GCM.
use alloc::{vec, vec::Vec};

use super::certificado::{self, Certificado, Raiz};
use super::cripto::assinatura::{Jeito, Resumo::*};
use super::cripto::{aes::Aes, iguais, x25519, Cofre, SELO};
use crate::sha::{hmac, Sha};

pub type Feito<T = ()> = Result<T, &'static str>;

/// Por onde os bytes passam: uma conexao TCP
pub trait Cano {
    fn manda(&mut self, dados: &[u8]) -> Feito;
    /// Espera chegar algo. Zero e o fim.
    fn le(&mut self, para: &mut [u8]) -> Feito<usize>;
}

const ESTRANHO: &str = "O site respondeu algo que nao e o HTTPS que eu conheco.";
const ACABOU: &str = "A conexao caiu no meio.";
const MEXIDO: &str = "Um pacote chegou alterado. Parei por seguranca.";

const TROCA: u8 = 20; // sobra das versoes antigas, sem uso
const ALERTA: u8 = 21;
const COMBINA: u8 = 22;
const DADOS: u8 = 23;
const PACOTE: usize = 1 << 14;
const COMBINADO_MAX: usize = 128 << 10; // de uma mensagem, contando os certificados

const OLA: u8 = 1;
const OLA_DELE: u8 = 2;
const BILHETE: u8 = 4;
const EXTENSOES: u8 = 8;
const CERTIFICADO: u8 = 11;
const PEDE_CERTIFICADO: u8 = 13;
const PROVA: u8 = 15;
const PRONTO: u8 = 20;
const CHAVE_NOVA: u8 = 24;

const CHACHA: u16 = 0x1303;
const AES: u16 = 0x1301;

/// Os numeros sorteados de uma conexao: o segredo, e o que vai no primeiro pacote
pub type Sorte = [u8; 96];

fn deriva(segredo: &[u8; 32], para_que: &[u8], junto: &[u8], tam: usize) -> [u8; 32] {
    let nome = [b"tls13 ", para_que].concat();
    // Um bloco so: nada aqui passa de 32 bytes
    let mut r = hmac(segredo, &[&(tam as u16).to_be_bytes(), &[nome.len() as u8], &nome, &[junto.len() as u8], junto, &[1]]);
    r[tam..].fill(0);
    r
}

/// Um dos dois sentidos da conversa
struct Sentido { segredo: [u8; 32], cofre: Cofre, iv: [u8; 12], conta: u64 }
impl Sentido {
    fn novo(qual: u16, segredo: [u8; 32]) -> Self {
        let cofre = match qual { AES => Cofre::Aes(Aes::novo(deriva(&segredo, b"key", &[], 16)[..16].try_into().unwrap())), _ => Cofre::ChaCha(deriva(&segredo, b"key", &[], 32)) };
        Sentido { segredo, cofre, iv: deriva(&segredo, b"iv", &[], 12)[..12].try_into().unwrap(), conta: 0 }
    }
    fn nonce(&mut self) -> [u8; 12] {
        let mut n = self.iv;
        for (n, c) in n[4..].iter_mut().zip(self.conta.to_be_bytes()) { *n ^= c; }
        self.conta += 1;
        n
    }
    fn troca(&mut self, qual: u16) { *self = Sentido::novo(qual, deriva(&self.segredo, b"traffic upd", &[], 32)); }
}

pub struct Tls<C: Cano> {
    cano: C,
    qual: u16,
    vai: Option<Sentido>,
    vem: Option<Sentido>,
    bruto: Vec<u8>,    // chegou da rede
    mensagens: Vec<u8>, // do combinado, que podem vir em pedacos
    acabou: bool,
}

// Uma lista com o tamanho na frente
fn com_tamanho(n: usize, dados: &[u8]) -> Vec<u8> { [&(dados.len() as u32).to_be_bytes()[4 - n..], dados].concat() }

struct Leitor<'a>(&'a [u8]);
impl<'a> Leitor<'a> {
    fn pega(&mut self, n: usize) -> Feito<&'a [u8]> { let (a, b) = self.0.split_at_checked(n).ok_or(ESTRANHO)?; self.0 = b; Ok(a) }
    fn n(&mut self, bytes: usize) -> Feito<usize> { Ok(self.pega(bytes)?.iter().fold(0, |n, &b| n << 8 | b as usize)) }
    fn lista(&mut self, bytes: usize) -> Feito<&'a [u8]> { let n = self.n(bytes)?; self.pega(n) }
}

fn ola(site: &str, com_nome: bool, sorte: &Sorte) -> Vec<u8> {
    let extensao = |qual: u16, dados: &[u8]| [&qual.to_be_bytes()[..], &com_tamanho(2, dados)].concat();
    let mut e = Vec::new();
    // Um endereco de numeros nao vai como nome
    if com_nome { e.extend(extensao(0, &com_tamanho(2, &[&[0][..], &com_tamanho(2, site.as_bytes())].concat()))); }
    e.extend(extensao(10, &[0, 2, 0, 29])); // X25519
    e.extend(extensao(13, &[0, 16, 4, 3, 8, 4, 4, 1, 5, 3, 8, 5, 5, 1, 8, 6, 6, 1])); // as assinaturas que sei conferir
    e.extend(extensao(16, b"\x00\x09\x08http/1.1"));
    e.extend(extensao(43, &[2, 3, 4])); // TLS 1.3
    e.extend(extensao(51, &com_tamanho(2, &[&[0, 29, 0, 32][..], &x25519::publica(sorte[..32].try_into().unwrap())].concat())));
    let corpo = [&[3, 3][..], &sorte[32..64], &com_tamanho(1, &sorte[64..]), &[0, 4], &CHACHA.to_be_bytes(), &AES.to_be_bytes(), &[1, 0], &com_tamanho(2, &e)].concat();
    [&[OLA][..], &com_tamanho(3, &corpo)].concat()
}

/// A chave dele e o cofre que escolheu
fn le_ola(m: &[u8], sorte: &Sorte) -> Feito<(u16, [u8; 32])> {
    // Este numero sorteado quer dizer "tente de outro jeito"
    const DE_NOVO: [u8; 4] = [0xCF, 0x21, 0xAD, 0x74];
    const VELHO: &str = "Esse site usa um HTTPS antigo, que o Pyxel nao aceita. So conheco o TLS 1.3.";
    let mut l = Leitor(m);
    let versao = l.n(2)?;
    let sorteado = l.pega(32)?;
    let sessao = l.lista(1)?;
    let qual = l.n(2)? as u16;
    if versao != 0x0303 || l.n(1)? != 0 { return Err(ESTRANHO); }
    if sorteado[..4] == DE_NOVO { return Err("Esse site combina a chave de um jeito que ainda nao conheco."); }
    let mut e = Leitor(if l.0.is_empty() { &[] } else { l.lista(2)? });
    let (mut chave, mut nova) = (None, false);
    while !e.0.is_empty() {
        let (tipo, dados) = (e.n(2)?, e.lista(2)?);
        match tipo {
            43 => nova = dados == [3, 4],
            51 => chave = dados.strip_prefix(&[0, 29, 0, 32]).and_then(|k| k.try_into().ok()),
            _ => return Err(if nova { ESTRANHO } else { VELHO }),
        }
    }
    if !nova { return Err(VELHO); }
    if sessao != &sorte[64..] || !matches!(qual, CHACHA | AES) || !l.0.is_empty() { return Err(ESTRANHO); }
    Ok((qual, chave.ok_or(ESTRANHO)?))
}

fn alerta(n: u8) -> &'static str {
    match n {
        40 | 47 | 71 => "O site nao aceitou nenhum dos jeitos que conheco de combinar a chave.",
        70 => "Esse site usa um HTTPS antigo, que o Pyxel nao aceita. So conheco o TLS 1.3.",
        112 => "O servidor nao conhece esse site.",
        116 => "Esse site pede um certificado de quem visita.",
        _ => "O site recusou a conexao segura.",
    }
}

impl<C: Cano> Tls<C> {
    /// Combina as chaves e confere quem e o site. So devolve a conexao se tudo estiver certo.
    pub fn abre(cano: C, site: &str, ip: Option<[u8; 4]>, mais: &[Raiz], agora: i64, sorte: &Sorte) -> Feito<Self> {
        let mut t = Tls { cano, qual: 0, vai: None, vem: None, bruto: Vec::new(), mensagens: Vec::new(), acabou: false };
        t.combina(site, ip, mais, agora, sorte).map(|_| t)
    }

    fn combina(&mut self, site: &str, ip: Option<[u8; 4]>, mais: &[Raiz], agora: i64, sorte: &Sorte) -> Feito {
        // O resumo de tudo que foi dito ate agora
        let mut dito = Sha::novo();
        let m = ola(site, ip.is_none(), sorte);
        dito.poe(&m);
        self.manda(COMBINA, &m)?;

        let m = self.mensagem(OLA_DELE)?;
        let (qual, chave_dele) = le_ola(&m[4..], sorte)?;
        dito.poe(&m);
        self.qual = qual;
        let junto = x25519::combina(sorte[..32].try_into().unwrap(), &chave_dele);
        // Um ponto fraco daria sempre zero
        if iguais(&junto, &[0; 32]) { return Err(ESTRANHO); }
        let vazio = Sha::novo().fim();
        let comeco = hmac(&[0; 32], &[&[0; 32]]);
        let combinado = hmac(&deriva(&comeco, b"derived", &vazio, 32), &[&junto]);
        let ate_aqui = dito.clone().fim();
        let (meu, dele) = (deriva(&combinado, b"c hs traffic", &ate_aqui, 32), deriva(&combinado, b"s hs traffic", &ate_aqui, 32));
        self.muda_vem(dele)?;
        self.vai = Some(Sentido::novo(qual, meu));

        let m = self.mensagem(EXTENSOES)?;
        dito.poe(&m);
        let mut m = self.proxima()?;
        let pediu = m[0] == PEDE_CERTIFICADO;
        if pediu { dito.poe(&m); m = self.proxima()?; }
        if m[0] != CERTIFICADO { return Err(ESTRANHO); }
        dito.poe(&m);
        let mut l = Leitor(&m[4..]);
        if !l.lista(1)?.is_empty() { return Err(ESTRANHO); }
        let (mut lista, mut corrente) = (Leitor(l.lista(3)?), Vec::new());
        while !lista.0.is_empty() {
            let c = Certificado::le(lista.lista(3)?);
            lista.lista(2)?;
            // Um dos outros que eu nao entenda pode nem fazer falta
            match c { Some(c) => corrente.push(c), None if corrente.is_empty() => return Err(certificado::NAO_LI), None => {} }
            if corrente.len() > 10 { return Err(ESTRANHO); }
        }
        certificado::confere(&corrente, site, ip, mais, agora)?;

        // Que o certificado e dele: assina o que foi dito
        let p = self.mensagem(PROVA)?;
        let mut l = Leitor(&p[4..]);
        let (jeito, assinatura) = (l.n(2)?, l.lista(2)?);
        let jeito = match jeito { 0x0403 => Jeito::Curva(Sha256), 0x0503 => Jeito::Curva(Sha384), 0x0804 => Jeito::Pss(Sha256), 0x0805 => Jeito::Pss(Sha384), 0x0806 => Jeito::Pss(Sha512), _ => return Err(ESTRANHO) };
        let texto = [&[b' '; 64][..], b"TLS 1.3, server CertificateVerify\0", &dito.clone().fim()].concat();
        if !corrente[0].chave().is_some_and(|k| k.confere(jeito, &texto, assinatura)) { return Err("O site nao provou que o certificado e dele. Alguem pode estar no meio do caminho."); }
        dito.poe(&p);

        let m = self.mensagem(PRONTO)?;
        if !iguais(&m[4..], &hmac(&deriva(&dele, b"finished", &[], 32), &[&dito.clone().fim()])) { return Err(MEXIDO); }
        dito.poe(&m);

        let principal = hmac(&deriva(&combinado, b"derived", &vazio, 32), &[&[0; 32]]);
        let ate_aqui = dito.clone().fim();
        // Nao tenho certificado para mostrar: uma lista vazia
        let mut minhas = if pediu { vec![CERTIFICADO, 0, 0, 4, 0, 0, 0, 0] } else { Vec::new() };
        dito.poe(&minhas);
        minhas.extend([PRONTO, 0, 0, 32]);
        minhas.extend(hmac(&deriva(&meu, b"finished", &[], 32), &[&dito.fim()]));
        self.manda(TROCA, &[1])?;
        self.manda(COMBINA, &minhas)?;
        self.vai = Some(Sentido::novo(qual, deriva(&principal, b"c ap traffic", &ate_aqui, 32)));
        self.muda_vem(deriva(&principal, b"s ap traffic", &ate_aqui, 32))
    }

    // Nada pode ter ficado de antes da troca, senao valeria com a chave errada
    fn muda_vem(&mut self, segredo: [u8; 32]) -> Feito {
        if !self.mensagens.is_empty() { return Err(ESTRANHO); }
        self.vem = Some(Sentido::novo(self.qual, segredo));
        Ok(())
    }

    fn manda(&mut self, tipo: u8, dados: &[u8]) -> Feito {
        let mut tudo = Vec::new();
        for p in dados.chunks(PACOTE) {
            match self.vai.as_mut().filter(|_| tipo != TROCA) {
                None => { tudo.extend([tipo, 3, 3]); tudo.extend(com_tamanho(2, p)); }
                Some(s) => {
                    let mut d = [p, &[tipo]].concat();
                    let mut cabeca = [DADOS, 3, 3, 0, 0];
                    cabeca[3..].copy_from_slice(&((d.len() + SELO) as u16).to_be_bytes());
                    let nonce = s.nonce();
                    let selo = s.cofre.fecha(&nonce, &cabeca, &mut d);
                    for x in [&cabeca[..], &d, &selo] { tudo.extend_from_slice(x); }
                }
            }
        }
        self.cano.manda(&tudo)
    }

    /// Espera ter `n` bytes da rede. Falso se acabou antes do primeiro.
    fn enche(&mut self, n: usize) -> Feito<bool> {
        let mut b = [0; 4096];
        while self.bruto.len() < n {
            let k = self.cano.le(&mut b)?;
            if k == 0 { return if self.bruto.is_empty() { Ok(false) } else { Err(ACABOU) }; }
            self.bruto.extend_from_slice(&b[..k]);
        }
        Ok(true)
    }

    /// O proximo pacote, aberto: o tipo e o conteudo
    fn pacote(&mut self) -> Feito<(u8, Vec<u8>)> {
        loop {
            if !self.enche(5)? { return Err(ACABOU); }
            let tam = u16::from_be_bytes([self.bruto[3], self.bruto[4]]) as usize;
            if self.bruto[1] != 3 || tam > PACOTE + 256 { return Err(ESTRANHO); }
            self.enche(5 + tam)?;
            let cabeca: [u8; 5] = self.bruto[..5].try_into().unwrap();
            let mut d = self.bruto[5..5 + tam].to_vec();
            self.bruto.drain(..5 + tam);
            let tipo = match (cabeca[0], &mut self.vem) {
                (TROCA, _) if d == [1] => continue,
                (DADOS, Some(s)) => {
                    let n = tam.checked_sub(SELO).ok_or(ESTRANHO)?;
                    let selo: [u8; SELO] = d[n..].try_into().unwrap();
                    d.truncate(n);
                    let nonce = s.nonce();
                    s.cofre.abre(&nonce, &cabeca, &mut d, &selo).ok_or(MEXIDO)?;
                    // O tipo de verdade vem no fim, e depois dele so zeros
                    let fim = d.iter().rposition(|&b| b != 0).ok_or(ESTRANHO)?;
                    let tipo = d[fim];
                    d.truncate(fim);
                    tipo
                }
                (t @ (COMBINA | ALERTA), None) => t,
                // Depois das chaves, um pacote aberto so pode ser de quem esta no meio do caminho
                _ => return Err(MEXIDO),
            };
            if d.len() > PACOTE { return Err(ESTRANHO); }
            if tipo == ALERTA {
                // Zero e a despedida
                return match d[..] { [_, 0] => { self.acabou = true; Ok((ALERTA, d)) } [_, n] => Err(alerta(n)), _ => Err(ESTRANHO) };
            }
            return Ok((tipo, d));
        }
    }

    /// Se ja chegou uma mensagem inteira do combinado, tira ela da fila
    fn inteira(&mut self) -> Feito<Option<Vec<u8>>> {
        let m = &mut self.mensagens;
        if m.len() < 4 { return Ok(None); }
        let tam = 4 + u32::from_be_bytes([0, m[1], m[2], m[3]]) as usize;
        if tam > COMBINADO_MAX { return Err(ESTRANHO); }
        Ok((m.len() >= tam).then(|| m.drain(..tam).collect()))
    }

    fn proxima(&mut self) -> Feito<Vec<u8>> {
        loop {
            if let Some(m) = self.inteira()? { return Ok(m); }
            match self.pacote()? { (COMBINA, d) if !d.is_empty() => self.mensagens.extend(d), (ALERTA, _) => return Err(ACABOU), _ => return Err(ESTRANHO) }
        }
    }
    fn mensagem(&mut self, tipo: u8) -> Feito<Vec<u8>> { self.proxima().and_then(|m| if m[0] == tipo { Ok(m) } else { Err(ESTRANHO) }) }

    pub fn escreve(&mut self, dados: &[u8]) -> Feito { self.manda(DADOS, dados) }

    /// O que o site mandou, conforme chega. None quando ele se despede; se a conexao so cair, e um erro.
    pub fn le(&mut self) -> Feito<Option<Vec<u8>>> {
        while !self.acabou {
            match self.pacote()? {
                (DADOS, _) if !self.mensagens.is_empty() => return Err(ESTRANHO),
                (DADOS, d) if d.is_empty() => {}
                (DADOS, d) => return Ok(Some(d)),
                (COMBINA, d) if !d.is_empty() => {
                    self.mensagens.extend(d);
                    while let Some(m) = self.inteira()? {
                        match (m[0], &m[4..]) {
                            (BILHETE, _) => {} // para voltar mais depressa: nao guardo
                            (CHAVE_NOVA, &[pede @ (0 | 1)]) if self.mensagens.is_empty() => {
                                let qual = self.qual;
                                self.vem.as_mut().ok_or(ESTRANHO)?.troca(qual);
                                if pede == 1 {
                                    self.manda(COMBINA, &[CHAVE_NOVA, 0, 0, 1, 0])?;
                                    self.vai.as_mut().ok_or(ESTRANHO)?.troca(qual);
                                }
                            }
                            _ => return Err(ESTRANHO),
                        }
                    }
                }
                (ALERTA, _) => {}
                _ => return Err(ESTRANHO),
            }
        }
        Ok(None)
    }

    /// Despede-se, e devolve a conexao para fechar
    pub fn fecha(mut self) -> C {
        let _ = self.manda(ALERTA, &[1, 0]);
        self.cano
    }
}
