// DNS (RFC 1035): pergunta a rede qual e o endereco de um site. Quem garante que o site e o certo nao e o DNS, e o HTTPS.
use alloc::vec::Vec;

use super::interrupcoes::{agora, espera};
use super::sorte;
use crate::tcp::{caminho_ate, Rede};
use crate::{envia, recebe, soma16, soma_com_enderecos, Sistema};

const PORTA: u16 = 53;
const UDP: u8 = 17;

pub enum Falha { SemServidor, SemResposta, NaoExiste }

fn pergunta(site: &str, numero: [u8; 2]) -> Vec<u8> {
    let mut p = [&numero[..], &[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]].concat();
    for parte in site.split('.') { p.push(parte.len() as u8); p.extend(parte.bytes()); }
    p.extend([0, 0, 1, 0, 1]); // um endereco IPv4
    p
}

fn pacote(rede: &Rede, para: &[u8; 6], porta: u16, dados: &[u8]) -> Vec<u8> {
    let tam = |n: usize| (n as u16).to_be_bytes();
    let mut udp = [&porta.to_be_bytes()[..], &PORTA.to_be_bytes(), &tam(8 + dados.len()), &[0, 0], dados].concat();
    // Zero quer dizer que nao ha soma
    let c = match soma_com_enderecos(UDP, &rede.ip, &rede.dns, &udp) { 0 => 0xFFFF, c => c };
    udp[6..8].copy_from_slice(&c.to_be_bytes());
    let mut ip = [&[0x45, 0][..], &tam(20 + udp.len()), &[0, 0, 0, 0, 64, UDP, 0, 0], &rede.ip, &rede.dns].concat();
    let c = soma16(&ip);
    ip[10..12].copy_from_slice(&c.to_be_bytes());
    [&para[..], &rede.mac, &[8, 0], &ip, &udp].concat()
}

/// O que ha dentro de um pacote do servidor de nomes para esta porta
fn abre<'a>(q: &'a [u8], rede: &Rede, porta: u16) -> Option<&'a [u8]> {
    if q.len() < 42 || q[12..14] != [8, 0] || q[14] >> 4 != 4 || q[23] != UDP || q[20] & 0x3F != 0 || q[21] != 0 { return None; }
    let inicio = 14 + (q[14] & 15) as usize * 4;
    let udp = q.get(inicio.max(34)..14 + u16::from_be_bytes([q[16], q[17]]) as usize)?;
    let udp = udp.get(..u16::from_be_bytes([*udp.get(4)?, *udp.get(5)?]) as usize)?;
    if udp.len() < 8 || q[26..30] != rede.dns || q[30..34] != rede.ip || udp[..2] != PORTA.to_be_bytes() || udp[2..4] != porta.to_be_bytes() { return None; }
    if udp[6..8] != [0, 0] && soma_com_enderecos(UDP, &q[26..30], &q[30..34], udp) != 0 { return None; }
    Some(&udp[8..])
}

/// Pula um nome, que acaba em zero ou em um atalho para outro
fn pula_nome(r: &[u8], mut i: usize) -> Option<usize> {
    loop {
        match *r.get(i)? { 0 => return Some(i + 1), n if n >= 0xC0 => return Some(i + 2), n if n < 64 => i += 1 + n as usize, _ => return None }
    }
}

/// Os enderecos que vieram na resposta. None se ela nao for desta pergunta.
fn le(r: &[u8], pergunta: &[u8]) -> Option<Result<Vec<[u8; 4]>, Falha>> {
    if r.len() < pergunta.len() || r[..2] != pergunta[..2] || r[2] & 0xF8 != 0x80 || r[4..6] != [0, 1] || !r[12..pergunta.len()].eq_ignore_ascii_case(&pergunta[12..]) { return None; }
    match r[3] & 15 { 0 => {} 3 => return Some(Err(Falha::NaoExiste)), _ => return Some(Err(Falha::SemResposta)) }
    let (mut i, mut v) = (pergunta.len(), Vec::new());
    for _ in 0..u16::from_be_bytes([r[6], r[7]]) {
        // Cortada no meio: vale o que ja veio
        let Some(c) = pula_nome(r, i).filter(|c| c + 10 <= r.len()) else { break };
        let tam = u16::from_be_bytes([r[c + 8], r[c + 9]]) as usize;
        let Some(dados) = r.get(c + 10..c + 10 + tam) else { break };
        if r[c..c + 4] == [0, 1, 0, 1] { if let Ok(ip) = dados.try_into() { v.push(ip); } }
        i = c + 10 + tam;
    }
    Some(if v.is_empty() { Err(Falha::NaoExiste) } else { Ok(v) })
}

pub fn acha(rede: &Rede, site: &str) -> Result<Vec<[u8; 4]>, Falha> {
    let st = &Sistema::Kernel;
    if rede.dns == [0; 4] { return Err(Falha::SemServidor); }
    let mac = caminho_ate(st, rede, rede.dns).ok_or(Falha::SemServidor)?;
    // O numero e a porta sorteados: quem nao viu a pergunta nao consegue inventar uma resposta
    let s: [u8; 4] = sorte::sorteia();
    let porta = 49152 + u16::from_be_bytes([s[2], s[3]]) % 16384;
    let p = pergunta(site, [s[0], s[1]]);
    let q = pacote(rede, &mac, porta, &p);
    let mut buf = [0; 1514];
    for vez in 0..4 {
        envia(st, rede.placa, &q);
        let fim = agora() + 1000 * (vez + 1);
        while agora() < fim {
            let Some(n) = recebe(rede.placa, &mut buf) else { espera(1); continue };
            if let Some(r) = abre(&buf[..n], rede, porta).and_then(|r| le(r, &p)) { return r; }
        }
    }
    Err(Falha::SemResposta)
}
