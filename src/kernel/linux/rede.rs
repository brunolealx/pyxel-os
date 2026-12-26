// As chamadas de rede, por cima das `tomadas`. Uma tomada e da familia toda, e fecha quando o ultimo descritor dela
// fecha. As conversas do socketpair sao canos, e passam por aqui tambem: a libc usa send e recv nelas.
use super::*;
use super::arquivos::{aberto, com_vez, vetores, Tipo, CLOEXEC, NAO_ESPERA};
use super::espera::{prazo, so_um_fd};
use crate::kernel::tomadas::{self, Endereco};

const EAGAIN: i64 = 11;
const EMSGSIZE: i64 = 90;
const ENOTSOCK: i64 = 88;
const ENOPROTOOPT: i64 = 92;
const EOPNOTSUPP: i64 = 95;
const EAFNOSUPPORT: i64 = 97;
const EINPROGRESS: i64 = 115;
const PEDACO: usize = 1500;
// MSG_
const ESPIA: u64 = 2;
const CORTOU: u64 = 0x20;
const NAO_DEMORA: u64 = 0x40;
const TUDO: u64 = 0x100;
const SEM_SINAL: u64 = 0x4000;
const ACEITAS: u64 = ESPIA | CORTOU | NAO_DEMORA | TUDO | SEM_SINAL | 0x8000 | 0x4000_0000;

pub fn dono() -> u64 { tarefas::tarefa(tarefas::familia()).numero }

fn tomada(fd: u64) -> Resultado<(u64, bool, u64)> {
    let a = aberto(fd)?;
    match a.tipo { Tipo::Rede(n, udp) => Ok((n, udp, a.marcas)), Tipo::Cano(Some(_), Some(_)) => Err(EOPNOTSUPP), _ => Err(ENOTSOCK) }
}

fn endereco(p: u64, tam: u64) -> Resultado<Endereco> {
    if tam < 2 || tam > 128 { return Err(EINVAL); }
    if le::<2>(p)? != [2, 0] { return Err(EAFNOSUPPORT); }
    if tam < 16 { return Err(EINVAL); }
    let b = le::<8>(p)?;
    Ok(([b[4], b[5], b[6], b[7]], u16::from_be_bytes([b[2], b[3]])))
}

// O programa diz quanto cabe, e o kernel diz quanto era
fn poe_endereco(p: u64, onde_tam: u64, (ip, porta): Endereco) -> Resultado {
    if p == 0 { return Ok(0); }
    let cabe = u32::from_le_bytes(le(onde_tam)?);
    if cabe > i32::MAX as u32 { return Err(EINVAL); }
    let mut b = [0; 16];
    b[0] = 2;
    b[2..4].copy_from_slice(&porta.to_be_bytes());
    b[4..8].copy_from_slice(&ip);
    poe(p, &b[..16.min(cabe as usize)])?;
    poe(onde_tam, &16u32.to_le_bytes())
}

/// Espera algo mudar. `ate` e o prazo da tomada, se ela tiver um.
fn dorme(versao: u64, marcas: u64, ate: u64) -> Resultado<()> {
    if marcas & NAO_ESPERA != 0 || interrupcoes::agora() >= ate { return Err(EAGAIN); }
    if sinais::chegou_para_mim() { return Err(EINTR); }
    tarefas::espera_mudanca(versao, ate, false);
    Ok(())
}
fn limite(n: u64, grava: bool) -> Resultado {
    let ms = tomadas::prazos(dono(), n)?[grava as usize];
    Ok(if ms == 0 { u64::MAX } else { interrupcoes::agora().saturating_add(ms) })
}

pub fn socket(familia: u64, tipo: u64, protocolo: u64) -> Resultado {
    if familia != 2 { return Err(EAFNOSUPPORT); }
    let udp = match (tipo & !(CLOEXEC | NAO_ESPERA), protocolo) {
        (1, 0 | 6) => false, (2, 0 | 17) => true, (1 | 2, _) => return Err(93), _ => return Err(94),
    };
    com_vez(|| {
        let n = if udp { tomadas::abre_udp(dono()) } else { tomadas::abre_tcp(dono()) }?;
        so_um_fd(Tipo::Rede(n, udp), tipo & (CLOEXEC | NAO_ESPERA))
    })
}

pub fn connect(fd: u64, p: u64, tam: u64) -> Resultado {
    let (n, udp, marcas) = tomada(fd)?;
    if tam >= 2 && le::<2>(p)? == [0, 0] { return if udp { Ok(0) } else { Err(EOPNOTSUPP) }; }
    let (ip, porta) = endereco(p, tam)?;
    // 0.0.0.0 quer dizer este computador
    let ip = if ip == [0; 4] { [127, 0, 0, 1] } else { ip };
    tomadas::liga(dono(), n, ip, porta)?;
    if !udp && marcas & NAO_ESPERA != 0 { return Err(EINPROGRESS); }
    let ate = limite(n, true)?;
    loop {
        let versao = tarefas::versao();
        if let Some(r) = tomadas::resultado(dono(), n) { let _ = tomadas::erro(dono(), n); return r.map(|_| 0); }
        dorme(versao, 0, ate).map_err(|e| if e == EAGAIN { EINPROGRESS } else { e })?;
    }
}

pub fn bind(fd: u64, p: u64, tam: u64) -> Resultado {
    let (n, ..) = tomada(fd)?;
    let (ip, porta) = endereco(p, tam)?;
    tomadas::prende(dono(), n, ip, porta).map(|_| 0)
}

pub fn listen(fd: u64, fila: u64) -> Resultado { let (n, ..) = tomada(fd)?; tomadas::escuta(dono(), n, fila as u32 as usize).map(|_| 0) }

pub fn accept(fd: u64, p: u64, onde_tam: u64, novas: u64) -> Resultado {
    if novas & !(CLOEXEC | NAO_ESPERA) != 0 { return Err(EINVAL); }
    let (n, udp, marcas) = tomada(fd)?;
    if udp { return Err(EOPNOTSUPP); }
    if p != 0 { confere(onde_tam, 4, true).ok_or(EFAULT)?; }
    let ate = limite(n, false)?;
    loop {
        let versao = tarefas::versao();
        if let Some(f) = tomadas::aceita(dono(), n)? {
            let de = tomadas::de_la(dono(), f);
            let r = com_vez(|| so_um_fd(Tipo::Rede(f, false), novas))?;
            if let Ok(de) = de { poe_endereco(p, onde_tam, de).inspect_err(|_| { let _ = com_vez(|| arquivos::fecha(r)); })?; }
            return Ok(r);
        }
        dorme(versao, marcas, ate)?;
    }
}

pub fn nome(fd: u64, p: u64, onde_tam: u64, de_la: bool) -> Resultado {
    if let Tipo::Cano(Some(_), Some(_)) = aberto(fd)?.tipo {
        let cabe = u32::from_le_bytes(le(onde_tam)?);
        poe(p, &[1, 0][..2.min(cabe as usize)])?;
        return poe(onde_tam, &2u32.to_le_bytes());
    }
    let (n, ..) = tomada(fd)?;
    poe_endereco(p, onde_tam, if de_la { tomadas::de_la(dono(), n)? } else { tomadas::daqui(dono(), n)? })
}

pub fn shutdown(fd: u64, como: u64) -> Resultado {
    if como > 2 { return Err(EINVAL); }
    let (leitura, escrita) = (como != 1, como != 0);
    if let t @ Tipo::Cano(Some(_), Some(_)) = aberto(fd)?.tipo { return espera::desliga(t, leitura, escrita); }
    let (n, ..) = tomada(fd)?;
    tomadas::desliga(dono(), n, leitura, escrita)?;
    tarefas::mudou();
    Ok(0)
}

pub fn opcao(fd: u64, nivel: u64, qual: u64, p: u64, tam: u64) -> Resultado {
    let t = aberto(fd)?.tipo;
    if !matches!(t, Tipo::Rede(..) | Tipo::Cano(Some(_), Some(_))) { return Err(ENOTSOCK); }
    match (nivel, qual) {
        (1, 20 | 21) => {
            if tam < 16 { return Err(EINVAL); }
            let [s, us] = numeros(p)?;
            if us >= 1_000_000 || s as i64 <= -1 { return Err(33); } // EDOM
            let ms = s.saturating_mul(1000).saturating_add(us.div_ceil(1000));
            if let Tipo::Rede(n, _) = t { tomadas::prazos(dono(), n)?[(qual == 21) as usize] = ms; }
            Ok(0)
        }
        // Tamanhos, reuso, keepalive, pressa: a pilha ja escolhe sozinha
        (1, 2 | 5 | 6 | 7 | 8 | 9 | 10 | 12 | 13 | 15 | 29) | (6, 1..=6 | 8 | 12 | 13 | 18 | 23) | (0, 1 | 2 | 10 | 11) => {
            if tam < 4 { return Err(EINVAL); }
            le::<4>(p)?;
            Ok(0)
        }
        _ => Err(ENOPROTOOPT),
    }
}

pub fn ve_opcao(fd: u64, nivel: u64, qual: u64, p: u64, onde_tam: u64) -> Resultado {
    let (n, udp) = match aberto(fd)?.tipo { Tipo::Rede(n, udp) => (Some(n), udp), Tipo::Cano(Some(_), Some(_)) => (None, false), _ => return Err(ENOTSOCK) };
    let cabe = u32::from_le_bytes(le(onde_tam)?) as usize;
    if cabe > i32::MAX as usize { return Err(EINVAL); }
    let mut b = [0; 16];
    let mut quanto = 4;
    let v = match (nivel, qual) {
        (1, 20 | 21) => {
            let ms = match n { Some(n) => tomadas::prazos(dono(), n)?[(qual == 21) as usize], None => 0 };
            b[..8].copy_from_slice(&(ms / 1000).to_le_bytes());
            b[8..].copy_from_slice(&(ms % 1000 * 1000).to_le_bytes());
            quanto = 16;
            None
        }
        (1, 13) => { quanto = 8; None }
        (1, 4) => Some(match n { Some(n) => tomadas::erro(dono(), n)? as u32, None => 0 }),
        (1, 3) => Some(1 + udp as u32),
        (1, 7) => Some(64 << 10),
        (1, 8) => Some(256 << 10),
        (1, 30) => Some(match n { Some(n) => tomadas::escutando(dono(), n)? as u32, None => 0 }),
        (1, 38) => Some(match n { Some(_) if udp => 17, Some(_) => 6, None => 0 }),
        (1, 39) => Some(if n.is_some() { 2 } else { 1 }),
        (1, 2 | 5 | 6 | 9 | 15) | (0, 1) => Some(0),
        (0, 2) => Some(64),
        (6, 1) => Some(1),
        (6, 2) => Some(1460),
        _ => return Err(ENOPROTOOPT),
    };
    if let Some(v) = v { b[..4].copy_from_slice(&v.to_le_bytes()); }
    let quanto = quanto.min(cabe);
    poe(p, &b[..quanto])?;
    poe(onde_tam, &(quanto as u32).to_le_bytes())
}

/// Manda o que esta em `fio().vetores`
pub fn manda(n: u64, udp: bool, marcas: u64, total: u64, para: Option<Endereco>, sem_sinal: bool) -> Resultado {
    let ate = limite(n, true)?;
    let mut b = [0; PEDACO];
    if udp && total > PEDACO as u64 { return Err(EMSGSIZE); }
    let mut feito = 0;
    loop {
        let versao = tarefas::versao();
        let k = espera::junta_de(feito, &mut b[..(total - feito).min(PEDACO as u64) as usize])? as usize;
        let r = match para {
            Some((ip, porta)) if udp => tomadas::manda_para(dono(), n, &b[..k], if ip == [0; 4] { [127, 0, 0, 1] } else { ip }, porta),
            _ => tomadas::manda(dono(), n, &b[..k]),
        };
        match r {
            Ok(k) => {
                feito += k as u64;
                if udp || feito == total { return Ok(feito); }
                pausa();
            }
            Err(EAGAIN) => match dorme(versao, marcas, ate) { Err(_) if feito != 0 => return Ok(feito), r => r? },
            Err(_) if feito != 0 => return Ok(feito),
            Err(e) => {
                if e == 32 && !udp && !sem_sinal { sinais::para_mim(13); }
                return Err(e);
            }
        }
    }
}

/// Recebe em `fio().vetores`: quanto veio, o tamanho que tinha, e de quem
pub fn recebe(n: u64, udp: bool, marcas: u64, total: u64, espia: bool, tudo: bool) -> Resultado<(u64, u64, Endereco)> {
    let ate = limite(n, false)?;
    let mut b = [0; PEDACO];
    let mut feito = 0;
    let nada = ([0; 4], 0);
    loop {
        let versao = tarefas::versao();
        let cabe = (total - feito).min(PEDACO as u64) as usize;
        match tomadas::recebe_de(dono(), n, &mut b[..if udp { PEDACO } else { cabe }], espia) {
            Ok((k, de)) => {
                let vale = k.min(cabe);
                espera::espalha_de(feito, &b[..vale])?;
                feito += vale as u64;
                if udp { return Ok((feito, k as u64, de)); }
                if k == 0 || feito == total || espia { return Ok((feito, feito, nada)); }
                pausa();
            }
            Err(EAGAIN) if feito != 0 && !tudo => return Ok((feito, feito, nada)),
            Err(EAGAIN) => match dorme(versao, marcas, ate) { Err(_) if feito != 0 => return Ok((feito, feito, nada)), r => r? },
            Err(_) if feito != 0 => return Ok((feito, feito, nada)),
            Err(e) => { let _ = tomadas::erro(dono(), n); return Err(e); }
        }
    }
}

fn com(marcas: u64, m: u64) -> u64 { marcas | if m & NAO_DEMORA != 0 { NAO_ESPERA } else { 0 } }

fn envia(fd: u64, total: u64, m: u64, para: Option<Endereco>) -> Resultado {
    if m & !ACEITAS != 0 { return Err(EOPNOTSUPP); }
    let a = *aberto(fd)?;
    match a.tipo {
        Tipo::Rede(n, udp) => if total == 0 && !udp { Ok(0) } else { manda(n, udp, com(a.marcas, m), total, para, m & SEM_SINAL != 0) },
        t @ Tipo::Cano(Some(_), Some(_)) => if total == 0 { Ok(0) } else { espera::transfere_quieto(t, com(a.marcas, m), total, true, m & SEM_SINAL != 0) },
        _ => Err(ENOTSOCK),
    }
}

fn colhe(fd: u64, total: u64, m: u64) -> Resultado<(u64, u64, Option<Endereco>)> {
    if m & !ACEITAS != 0 { return Err(EOPNOTSUPP); }
    let a = *aberto(fd)?;
    match a.tipo {
        Tipo::Rede(n, udp) => {
            if total == 0 && !udp { return Ok((0, 0, None)); }
            let (foi, era, de) = recebe(n, udp, com(a.marcas, m), total, m & ESPIA != 0, m & TUDO != 0)?;
            Ok((foi, era, udp.then_some(de)))
        }
        Tipo::Cano(Some(_), Some(_)) if m & ESPIA != 0 => Err(EOPNOTSUPP),
        t @ Tipo::Cano(Some(_), Some(_)) => { let n = if total == 0 { 0 } else { espera::transfere(t, com(a.marcas, m), total, false)? }; Ok((n, n, None)) }
        _ => Err(ENOTSOCK),
    }
}

pub fn sendto(q: &Quadro) -> Resultado {
    let total = vetores(q.rsi, q.rdx, false, true, LIMITE)?;
    let para = if q.r8 != 0 { Some(endereco(q.r8, q.r9)?) } else { None };
    envia(q.rdi, total, q.r10, para)
}

pub fn recvfrom(q: &Quadro) -> Resultado {
    let total = vetores(q.rsi, q.rdx, false, false, LIMITE)?;
    let (foi, era, de) = colhe(q.rdi, total, q.r10)?;
    if q.r8 != 0 { match de { Some(de) => { poe_endereco(q.r8, q.r9, de)?; } None => { poe(q.r9, &[0; 4])?; } } }
    Ok(if q.r10 & CORTOU != 0 { era } else { foi })
}

// msghdr: nome, tamanho dele, pedacos, quantos, controle, tamanho dele, marcas
pub fn sendmsg(fd: u64, p: u64, m: u64) -> Resultado {
    let [nome, tam, v, n, _, controle, _] = numeros(p)?;
    if controle != 0 { return Err(EOPNOTSUPP); } // passar descritores
    let total = vetores(v, n, true, true, LIMITE)?;
    let para = if nome != 0 && tam as u32 != 0 { Some(endereco(nome, tam as u32 as u64)?) } else { None };
    envia(fd, total, m, para)
}

pub fn sendmmsg(fd: u64, p: u64, n: u64, m: u64) -> Resultado {
    let n = n.min(1024);
    for i in 0..n {
        let aqui = p.checked_add(i * 64).ok_or(EFAULT)?;
        match sendmsg(fd, aqui, m) {
            Ok(k) => { poe(aqui + 56, &(k as u32).to_le_bytes())?; }
            Err(e) => return if i != 0 { Ok(i) } else { Err(e) },
        }
    }
    Ok(n)
}

pub fn recvmsg(fd: u64, p: u64, m: u64) -> Resultado {
    let [nome, _, v, n, ..] = numeros::<7>(p)?;
    confere(p, 56, true).ok_or(EFAULT)?;
    let total = vetores(v, n, true, false, LIMITE)?;
    let (foi, era, de) = colhe(fd, total, m & !(CLOEXEC | 0x4000_0000))?;
    match de {
        Some(de) if nome != 0 => { poe_endereco(nome, p + 8, de)?; }
        _ => { poe(p + 8, &[0; 4])?; }
    }
    poe(p + 40, &[0; 8])?;
    poe(p + 48, &(if era > foi { CORTOU as u32 } else { 0 }).to_le_bytes())?;
    Ok(if m & CORTOU != 0 { era } else { foi })
}

/// Para quem le o resolv.conf: liga a rede, se ela ainda nao estiver ligada
pub fn espera_rede() {
    if tomadas::rede().is_some() { return; }
    let ate = prazo(20_000);
    tomadas::quer_rede();
    while tomadas::querendo() && interrupcoes::agora() < ate && !sinais::chegou_para_mim() {
        tarefas::espera_mudanca(tarefas::versao(), ate, false);
    }
}

pub use tomadas::larga;
