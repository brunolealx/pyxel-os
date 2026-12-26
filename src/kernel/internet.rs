// Baixa um endereco `https://`: liga a rede, acha o site, confere quem ele e, e segue para onde ele mandar.
use alloc::{format, string::String, vec, vec::Vec};

use super::certificado::{self, minutos, Raiz};
use super::http::{self, Endereco, Resposta};
use super::interrupcoes::agora;
use super::tls::{Cano, Feito, Tls};
use super::{casa, disco, dns, relogio, sorte};
use crate::tcp::{Conexao, Estado, Falha, Rede};
use crate::{diz, escreve, Sistema, ESC};

const DESISTIU: &str = "Cancelado.";
const PACIENCIA: u64 = 30_000; // sem chegar nada
const VOLTAS: usize = 8;
const CTRL_C: u16 = 3;
/// Autoridades que a pessoa quer aceitar alem das que vem com o Pyxel, como a de uma empresa

struct Fio(Conexao);
impl Cano for Fio {
    fn manda(&mut self, dados: &[u8]) -> Feito { if self.0.manda(&Sistema::Kernel, dados) { Ok(()) } else { Err("A conexao com o site caiu.") } }

    fn le(&mut self, para: &mut [u8]) -> Feito<usize> {
        let (st, fim) = (&Sistema::Kernel, agora() + PACIENCIA);
        loop {
            let n = self.0.le_varios(st, para);
            if n > 0 { return Ok(n); }
            match self.0.estado { Estado::Aberta => {} Estado::Terminou => return Ok(0), _ => return Err("A conexao com o site caiu.") }
            if matches!(crate::le_tecla(st), Some(ESC | CTRL_C)) { return Err(DESISTIU); }
            if agora() > fim { return Err("O site parou de responder."); }
            if !self.0.escuta(st) { crate::espera(st, 1); }
        }
    }
}

fn ip_escrito(ip: [u8; 4]) -> String { format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]) }

fn conecta(rede: &mut Option<Rede>, e: &Endereco) -> Feito<Conexao> {
    let st = &Sistema::Kernel;
    if rede.is_none() {
        diz!("  Ligando a rede...");
        *rede = crate::liga_rede(st, false);
    }
    let r = rede.ok_or("Sem rede. Confira o cabo, e teste com: net")?;
    let ips = match e.ip() {
        Some(ip) => vec![ip],
        None => match dns::acha(&r, &e.site) {
            Ok(v) => v,
            Err(dns::Falha::NaoExiste) => return Err("Nao existe um site com esse nome."),
            // A rede pode ter mudado: pede outro IP na proxima vez
            Err(_) => { *rede = None; return Err("Quem sabe os nomes dos sites (DNS) nao respondeu. Tente de novo."); }
        },
    };
    let mut falha = Falha::SemResposta;
    for ip in ips.into_iter().take(3) {
        diz!("  {} fica em {}", e.site, ip_escrito(ip));
        match Conexao::abre(st, &r, ip, e.porta) { Ok(c) => return Ok(c), Err(f) => falha = f }
    }
    if falha == Falha::SemMaquina { *rede = None; }
    Err(match falha { Falha::SemMaquina => "A rede nao respondeu. Confira o cabo.", Falha::SemResposta => "O site nao respondeu.", Falha::Recusou => "O site recusou a conexao." })
}

/// Um PEM, que e texto, ou um DER
fn abre_pem(b: Vec<u8>) -> Option<Vec<u8>> {
    const COMECO: &str = "-----BEGIN CERTIFICATE-----";
    let Some(texto) = core::str::from_utf8(&b).ok().and_then(|t| t.split_once(COMECO)) else { return Some(b) };
    let (mut v, mut n, mut bits) = (Vec::new(), 0u32, 0);
    for c in texto.1.bytes().take_while(|&c| c != b'-' && c != b'=') {
        let seis = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ if c.is_ascii_whitespace() => continue, _ => return None };
        n = n << 6 | seis as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; v.push((n >> bits) as u8); }
    }
    Some(v)
}

fn autoridades_da_pessoa() -> Vec<Vec<u8>> {
    casa::CERTIFICADOS.iter().flat_map(|p| disco::lista(p).unwrap_or_default().into_iter().map(move |a| (p, a)))
        .filter(|(_, a)| !a.pasta && a.tam <= 64 << 10).take(20).filter_map(|(p, a)| abre_pem(disco::le(&format!("{p}/{}", a.nome), 64 << 10)?.0)).filter(|c| certificado::raiz(c).is_some()).collect()
}

/// O conteudo de um endereco. So o terminal chama.
pub fn baixa(rede: &mut Option<Rede>, onde: &Endereco) -> Feito<Vec<u8>> {
    let h = relogio::le().ok_or("O relogio do computador nao respondeu, e sem ele nao da para conferir o site.")?;
    let hoje = minutos(h.ano as i64, h.mes as i64, h.dia as i64, h.hora as i64, h.minuto as i64);
    let da_pessoa = autoridades_da_pessoa();
    let mais: Vec<Raiz> = da_pessoa.iter().filter_map(|c| certificado::raiz(c)).collect();
    if !mais.is_empty() { diz!("  Aceitando tambem {} da pasta certificados", mais.len()); }
    let mut e = onde.clone();
    for _ in 0..VOLTAS {
        let fio = Fio(conecta(rede, &e)?);
        // Se nao der certo, a conexao e esquecida, e o outro lado percebe sozinho
        let mut t = Tls::abre(fio, &e.site, e.ip(), &mais, hoje, &sorte::sorteia())?;
        diz!("  Conexao segura, e o certificado e mesmo de {}", e.site);
        let mut avisei = agora();
        let r = http::pede(&mut t, &e, &mut |n| if agora() >= avisei + 500 { avisei = agora(); escreve!("\r  {} KB", n >> 10); });
        t.fecha().0.fecha(&Sistema::Kernel);
        escreve!("\r");
        match r? { Resposta::Conteudo(v) => return Ok(v), Resposta::Vai(outro) => { diz!("  O site mandou ir para {}", outro.site); e = outro; } }
    }
    Err("O site fica mandando ir de um lugar para outro.")
}
