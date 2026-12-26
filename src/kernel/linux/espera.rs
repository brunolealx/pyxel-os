// O que nao e arquivo e tem um descritor: canos, contadores (eventfd), relogios (timerfd) e listas de espera (epoll).
// E as chamadas que esperam por varios descritores: poll, select e epoll_wait.
use super::*;
use crate::kernel::tomadas;
use super::arquivos::{aberto, com_vez, inclui, numero_de, Tipo, CLOEXEC, NAO_ESPERA};
use core::ptr::addr_of_mut;

const EAGAIN: i64 = 11;
const EEXIST: i64 = 17;
const ENOENT: i64 = 2;
const EPIPE: i64 = 32;
const CANO: usize = 64 << 10;
const INTEIRO: u64 = 4096; // ate aqui, uma escrita no cano nao se mistura com outras
const COISAS_MAX: usize = 512;
const VIGIADOS_MAX: usize = 256;

pub const LER: u16 = 1;
pub const ESCREVER: u16 = 4;
pub const ERRO: u16 = 8;
pub const DESLIGOU: u16 = 16;

/// Uma coisa da lista. A serie nunca se repete: quem dormiu percebe se a vaga ja e de outra.
#[derive(Clone, Copy, PartialEq)]
pub struct Ponta { i: usize, pub serie: u64 }
impl Ponta { pub const NENHUMA: Self = Self { i: usize::MAX, serie: 0 }; }

struct Vigiado { fd: u64, serie: u64, indice: usize, eventos: u32, dado: u64, visto: (u64, u64), calado: bool }

enum Coisa {
    // Um anel. `lidos` e `escritos` contam as mudancas, para quem so quer saber das novas.
    Cano { dados: Vec<u8>, inicio: usize, tem: usize, leitores: usize, escritores: usize, lidos: u64, escritos: u64, desligado: bool },
    Conta { valor: u64, um: bool, mudou: u64 },
    Relogio { vence: u64, cada: u64, id: u64, mudou: u64 },
    Lista(Vec<Vigiado>),
    Texto(Vec<u8>),
    Junto(Rc<Imagem>),
}

static mut COISAS: Vec<Option<(u64, Coisa)>> = Vec::new();
static mut SERIE: u64 = 0;
fn coisas() -> &'static mut Vec<Option<(u64, Coisa)>> { unsafe { &mut *addr_of_mut!(COISAS) } }
pub fn serie() -> u64 { unsafe { SERIE += 1; SERIE } }

fn coisa(p: Ponta) -> Resultado<&'static mut Coisa> {
    coisas().get_mut(p.i).and_then(Option::as_mut).filter(|c| c.0 == p.serie).map(|c| &mut c.1).ok_or(EBADF)
}

fn nova(c: Coisa) -> Resultado<Ponta> {
    let v = coisas();
    let i = v.iter().position(Option::is_none).unwrap_or(v.len());
    if i >= COISAS_MAX { return Err(23); } // ENFILE
    if i == v.len() { v.try_reserve(1).map_err(|_| ENOMEM)?; v.push(None); }
    let serie = serie();
    v[i] = Some((serie, c));
    Ok(Ponta { i, serie })
}

fn tira(p: Ponta) {
    if coisa(p).is_err() { return; }
    coisas()[p.i] = None;
    if coisas().iter().all(Option::is_none) { *coisas() = Vec::new(); }
}

fn cano() -> Resultado<Ponta> {
    let mut dados = Vec::new();
    dados.try_reserve_exact(CANO).map_err(|_| ENOMEM)?;
    dados.resize(CANO, 0);
    nova(Coisa::Cano { dados, inicio: 0, tem: 0, leitores: 1, escritores: 1, lidos: 0, escritos: 0, desligado: false })
}

/// A ultima abertura desta ponta foi fechada
pub fn larga(t: Tipo) {
    match t {
        Tipo::Cano(le, escreve) => {
            for (p, e_leitor) in [(le, true), (escreve, false)] {
                let Some(p) = p else { continue };
                let Ok(Coisa::Cano { leitores, escritores, lidos, escritos, .. }) = coisa(p) else { continue };
                if e_leitor { *leitores -= 1; *lidos += 1; } else { *escritores -= 1; *escritos += 1; }
                if *leitores + *escritores == 0 { tira(p); }
            }
        }
        Tipo::Conta(p) | Tipo::Relogio(p) | Tipo::Lista(p) | Tipo::Texto(p) | Tipo::Junto(p) => tira(p),
        Tipo::Rede(n, _) => super::rede::larga(n),
        _ => return,
    }
    tarefas::mudou();
}

// Dois descritores de uma vez, ou nenhum
fn par(a: Tipo, b: Tipo, ma: u64, mb: u64, fecha: bool, onde: u64) -> Resultado {
    let um = inclui(a, ma, fecha).inspect_err(|_| { larga(a); larga(b); })?;
    let x = match numero_de(um) { Ok(x) => x, Err(e) => { larga(b); return Err(e); } };
    let r = inclui(b, mb, fecha).inspect_err(|_| larga(b)).and_then(numero_de);
    let y = match r { Ok(y) => y, Err(e) => { let _ = arquivos::fecha(x); return Err(e); } };
    poe(onde, &(x as u32 as u64 | y << 32).to_le_bytes()).inspect_err(|_| { let _ = arquivos::fecha(x); let _ = arquivos::fecha(y); })?;
    Ok(0)
}

pub fn pipe(onde: u64, marcas: u64) -> Resultado {
    if marcas & !(CLOEXEC | NAO_ESPERA) != 0 { return Err(EINVAL); }
    confere(onde, 8, true).ok_or(EFAULT)?;
    let (m, fecha) = (marcas & NAO_ESPERA, marcas & CLOEXEC != 0);
    com_vez(|| { let p = cano()?; par(Tipo::Cano(Some(p), None), Tipo::Cano(None, Some(p)), m, m | 1, fecha, onde) })
}

pub fn socketpair(familia: u64, tipo: u64, protocolo: u64, onde: u64) -> Resultado {
    // Conversa entre processos: dois canos, um em cada sentido
    if familia != 1 { return Err(97); } // EAFNOSUPPORT
    if tipo & !(CLOEXEC | NAO_ESPERA) != 1 || protocolo > 1 { return Err(94); } // so SOCK_STREAM
    confere(onde, 8, true).ok_or(EFAULT)?;
    let m = tipo & NAO_ESPERA | 2;
    com_vez(|| {
        let a = cano()?;
        let b = cano().inspect_err(|_| tira(a))?;
        par(Tipo::Cano(Some(a), Some(b)), Tipo::Cano(Some(b), Some(a)), m, m, tipo & CLOEXEC != 0, onde)
    })
}

/// O shutdown de uma conversa: o que ja foi mandado ainda chega
pub fn desliga(t: Tipo, leitura: bool, escrita: bool) -> Resultado {
    let Tipo::Cano(Some(le), Some(manda)) = t else { return Err(EINVAL) };
    for (p, sim) in [(le, leitura), (manda, escrita)] {
        if let (true, Coisa::Cano { desligado, lidos, escritos, .. }) = (sim, coisa(p)?) { *desligado = true; *lidos += 1; *escritos += 1; }
    }
    tarefas::mudou();
    Ok(0)
}

/// Um arquivo que so existe na memoria
pub fn texto(s: String) -> Resultado<Tipo> { Ok(Tipo::Texto(nova(Coisa::Texto(s.into_bytes()))?)) }
pub fn tamanho(p: Ponta) -> u64 { match coisa(p) { Ok(Coisa::Texto(v)) => v.len() as u64, Ok(Coisa::Junto(i)) => i.dados.len() as u64, _ => 0 } }
pub fn junto(i: Rc<Imagem>) -> Resultado<Tipo> { Ok(Tipo::Junto(nova(Coisa::Junto(i))?)) }
pub fn imagem(p: Ponta) -> Option<Rc<Imagem>> { match coisa(p) { Ok(Coisa::Junto(i)) => Some(i.clone()), _ => None } }
pub fn le_texto(p: Ponta, pos: u64, total: u64) -> Resultado {
    let v = match coisa(p)? { Coisa::Texto(v) => &v[..], Coisa::Junto(i) => &i.dados[..], _ => return Err(EIO) };
    let v = v.get(pos.min(v.len() as u64) as usize..).unwrap_or(&[]);
    espalha(&v[..v.len().min(total as usize)])
}

pub fn so_um_fd(t: Tipo, marcas: u64) -> Resultado {
    let d = inclui(t, marcas & NAO_ESPERA | 2, marcas & CLOEXEC != 0).inspect_err(|_| larga(t))?;
    numero_de(d)
}

pub fn eventfd(valor: u64, marcas: u64) -> Resultado {
    if marcas & !(CLOEXEC | NAO_ESPERA | 1) != 0 { return Err(EINVAL); }
    com_vez(|| so_um_fd(Tipo::Conta(nova(Coisa::Conta { valor: valor as u32 as u64, um: marcas & 1 != 0, mudou: 0 })?), marcas))
}

pub fn timerfd(id: u64, marcas: u64) -> Resultado {
    if !matches!(id, 0 | 1 | 7) || marcas & !(CLOEXEC | NAO_ESPERA) != 0 { return Err(EINVAL); }
    com_vez(|| so_um_fd(Tipo::Relogio(nova(Coisa::Relogio { vence: u64::MAX, cada: 0, id, mudou: 0 })?), marcas))
}

fn em_ms(s: u64, ns: u64) -> Resultado {
    if (s as i64) < 0 || ns >= 1_000_000_000 { return Err(EINVAL); }
    Ok(s.saturating_mul(1000).saturating_add(ns.div_ceil(1_000_000)))
}
fn partes(ms: u64) -> [u64; 2] { [ms / 1000, ms % 1000 * 1_000_000] }

fn relogio_agora(vence: u64, cada: u64) -> [u64; 4] {
    let [a, b] = partes(cada);
    let falta = if vence == u64::MAX { 0 } else { vence.saturating_sub(interrupcoes::agora()).max(1) };
    let [c, d] = partes(falta);
    [a, b, c, d]
}

pub fn timerfd_acerta(fd: u64, marcas: u64, novo: u64, velho: u64) -> Resultado {
    if marcas & !3 != 0 { return Err(EINVAL); }
    let [cs, cn, s, ns] = numeros(novo)?;
    let (ms, repete) = (em_ms(s, ns)?, em_ms(cs, cn)?);
    let Tipo::Relogio(p) = aberto(fd)?.tipo else { return Err(EINVAL) };
    let Coisa::Relogio { vence, cada, id, mudou } = coisa(p)? else { return Err(EINVAL) };
    let falta = if marcas & 1 != 0 { ms.saturating_sub(relogio_ms(*id)?) } else { ms };
    if velho != 0 { devolve(velho, &relogio_agora(*vence, *cada))?; }
    *vence = if ms == 0 { u64::MAX } else { interrupcoes::agora().saturating_add(falta) };
    (*cada, *mudou) = (repete, *mudou + 1);
    tarefas::mudou();
    Ok(0)
}

pub fn timerfd_ve(fd: u64, p: u64) -> Resultado {
    let Tipo::Relogio(r) = aberto(fd)?.tipo else { return Err(EINVAL) };
    let Coisa::Relogio { vence, cada, .. } = coisa(r)? else { return Err(EINVAL) };
    devolve(p, &relogio_agora(*vence, *cada))
}

/// Ler ou escrever em uma dessas coisas. Os pedacos ja estao conferidos em `fio().vetores`.
pub fn transfere(tipo: Tipo, marcas: u64, total: u64, grava: bool) -> Resultado { transfere_como(tipo, marcas, total, grava, false, false) }

/// `quieto`: escrever para quem ja foi so devolve o erro, sem o SIGPIPE. `espia`: ler sem tirar de la, so em um cano.
pub fn transfere_como(tipo: Tipo, marcas: u64, total: u64, grava: bool, quieto: bool, espia: bool) -> Resultado {
    let espera = marcas & NAO_ESPERA == 0;
    let cede = |v| {
        if !espera { return Err(EAGAIN); }
        if sinais::chegou_para_mim() { return Err(EINTR); }
        tarefas::espera_mudanca(v, u64::MAX, false);
        Ok(())
    };
    match tipo {
        Tipo::Rede(n, udp) if grava => super::rede::manda(n, udp, marcas, total, None, quieto),
        Tipo::Rede(n, udp) => super::rede::recebe(n, udp, marcas, total, false, false).map(|r| r.0),
        Tipo::Cano(le, escreve) => {
            let p = if grava { escreve } else { le }.ok_or(EBADF)?;
            let mut feito = 0;
            loop {
                let v = tarefas::versao();
                let Coisa::Cano { dados, inicio, tem, leitores, escritores, lidos, escritos, desligado } = coisa(p)? else { return Err(EIO) };
                if grava && (*leitores == 0 || *desligado) {
                    if feito != 0 { return Ok(feito); }
                    if !quieto { sinais::para_mim(13); }
                    return Err(EPIPE);
                }
                let livre = (CANO - *tem) as u64;
                let n = if !grava { *tem as u64 } else if total <= INTEIRO && livre < total { 0 } else { livre }.min(total - feito);
                if n == 0 {
                    if !grava && (*escritores == 0 || *desligado) { return Ok(feito); }
                    match cede(v) { Err(_) if feito != 0 => return Ok(feito), r => r? }
                    continue;
                }
                let de = if grava { (*inicio + *tem) % CANO } else { *inicio };
                let foi = nos_pedacos(feito, n, |a, i, k| {
                    let i = (de + i) % CANO;
                    let k = k.min(CANO - i);
                    if grava { le_em(a, &mut dados[i..i + k]).ok_or(EFAULT)?; } else { poe(a, &dados[i..i + k])?; }
                    Ok(k)
                });
                let n = match foi { Ok(n) => n, Err(_) if feito != 0 => return Ok(feito), Err(e) => return Err(e) };
                if espia { return Ok(n); }
                if grava { *tem += n as usize; *escritos += 1; } else { (*inicio, *tem) = ((*inicio + n as usize) % CANO, *tem - n as usize); *lidos += 1; }
                tarefas::mudou();
                feito += n;
                if !grava || feito == total { return Ok(feito); }
                pausa();
            }
        }
        Tipo::Conta(p) => {
            if total < 8 { return Err(EINVAL); }
            let soma = if grava { let mut b = [0; 8]; junta(&mut b)?; u64::from_le_bytes(b) } else { 0 };
            if soma == u64::MAX { return Err(EINVAL); }
            loop {
                let v = tarefas::versao();
                let Coisa::Conta { valor, um, mudou } = coisa(p)? else { return Err(EIO) };
                if grava {
                    if let Some(n) = valor.checked_add(soma).filter(|&n| n != u64::MAX) { *valor = n; *mudou += 1; tarefas::mudou(); return Ok(8); }
                } else if *valor != 0 {
                    let n = if *um { 1 } else { *valor };
                    espalha(&n.to_le_bytes())?;
                    *valor -= n;
                    *mudou += 1;
                    tarefas::mudou();
                    return Ok(8);
                }
                cede(v)?;
            }
        }
        Tipo::Relogio(p) => {
            if grava { return Err(EINVAL); }
            if total < 8 { return Err(EINVAL); }
            loop {
                let v = tarefas::versao();
                let Coisa::Relogio { vence, cada, mudou, .. } = coisa(p)? else { return Err(EIO) };
                let agora = interrupcoes::agora();
                if agora >= *vence {
                    let vezes = if *cada == 0 { 1 } else { 1 + (agora - *vence) / *cada };
                    espalha(&vezes.to_le_bytes())?;
                    *vence = if *cada == 0 { u64::MAX } else { vence.saturating_add(vezes.saturating_mul(*cada)) };
                    *mudou += 1;
                    return Ok(8);
                }
                if !espera { return Err(EAGAIN); }
                if sinais::chegou_para_mim() { return Err(EINTR); }
                tarefas::espera_mudanca(v, *vence, false);
            }
        }
        _ => Err(EINVAL),
    }
}

// Percorre os pedacos do programa, do byte `pula` em diante. `faz` diz quantos tratou.
fn nos_pedacos(pula: u64, total: u64, mut faz: impl FnMut(u64, usize, usize) -> Resultado<usize>) -> Resultado {
    let (mut pula, mut feito) = (pula, 0);
    for k in 0..fio().vetores.len() {
        let [a, tam] = fio().vetores[k];
        if pula >= tam { pula -= tam; continue; }
        let mut i = core::mem::take(&mut pula);
        while i < tam && feito < total {
            let n = faz(a + i, feito as usize, (tam - i).min(total - feito) as usize)? as u64;
            i += n;
            feito += n;
        }
    }
    Ok(feito)
}
fn junta(b: &mut [u8]) -> Resultado { junta_de(0, b) }
fn espalha(b: &[u8]) -> Resultado { espalha_de(0, b) }
/// Do programa para `b`, e o contrario, a partir do byte `pula` dos pedacos
pub fn junta_de(pula: u64, b: &mut [u8]) -> Resultado { let n = b.len() as u64; nos_pedacos(pula, n, |a, i, k| { le_em(a, &mut b[i..i + k]).ok_or(EFAULT)?; Ok(k) }) }
pub fn espalha_de(pula: u64, b: &[u8]) -> Resultado { nos_pedacos(pula, b.len() as u64, |a, i, k| { poe(a, &b[i..i + k])?; Ok(k) }) }

/// Como esta uma abertura: os bits do poll, a conta de mudancas de cada lado, e quando ela muda sozinha.
/// E o unico lugar que sabe isso, para poll, select e epoll.
fn pronto(t: Tipo, marcas: u64) -> (u16, (u64, u64), u64) {
    let modo = match marcas & 3 { 0 => LER, 1 => ESCREVER, _ => LER | ESCREVER };
    let nunca = u64::MAX;
    match t {
        Tipo::Terminal => {
            let tem = modo & LER != 0 && tem_entrada();
            (if tem { modo } else { modo & ESCREVER }, (if tem { tarefas::versao() } else { 0 }, 1), nunca)
        }
        Tipo::Cano(le, escreve) => {
            let (mut b, mut l, mut e) = (0, 0, 0);
            if let Some(Ok(Coisa::Cano { tem, escritores, escritos, desligado, .. })) = le.map(coisa) {
                if *tem != 0 { b |= LER; }
                if *desligado { b |= LER | FECHOU as u16; }
                if *escritores == 0 { b |= DESLIGOU; if escreve.is_some() { b |= LER; } }
                l = *escritos + 1;
            }
            if let Some(Ok(Coisa::Cano { tem, leitores, lidos, desligado, .. })) = escreve.map(coisa) {
                if CANO - *tem >= INTEIRO as usize || *desligado { b |= ESCREVER; }
                if *leitores == 0 { b |= if le.is_some() { DESLIGOU } else { ERRO }; }
                e = *lidos + 1;
            }
            (b, (l, e), nunca)
        }
        Tipo::Rede(n, _) => {
            let d = super::rede::dono();
            match (tomadas::estado(d, n), tomadas::marca(d, n)) { (Ok(b), Ok(m)) => (b, m, nunca), _ => (ERRO, (0, 0), nunca) }
        }
        Tipo::Conta(p) => match coisa(p) {
            Ok(Coisa::Conta { valor, mudou, .. }) => (if *valor != 0 { LER } else { 0 } | if *valor < u64::MAX - 1 { ESCREVER } else { 0 }, (*mudou + 1, *mudou + 1), nunca),
            _ => (ERRO, (0, 0), nunca),
        },
        Tipo::Relogio(p) => match coisa(p) {
            Ok(Coisa::Relogio { vence, mudou, .. }) => if interrupcoes::agora() >= *vence { (LER, (*vence ^ *mudou << 48, 0), nunca) } else { (0, (0, 0), *vence) },
            _ => (ERRO, (0, 0), nunca),
        },
        Tipo::Lista(p) => match coisa(p) {
            Ok(Coisa::Lista(v)) => {
                let (mut algum, mut quando) = (false, nunca);
                for x in v.iter() { let (b, _, q) = do_vigiado(x); algum |= b != 0; quando = quando.min(q); }
                (if algum { LER } else { 0 }, (tarefas::versao(), 0), quando)
            }
            _ => (ERRO, (0, 0), nunca),
        },
        _ => (modo, (1, 1), nunca),
    }
}

const NOVIDADE: u32 = 1 << 31; // EPOLLET
const UMA_VEZ: u32 = 1 << 30;
const FECHOU: u32 = 0x2000; // EPOLLRDHUP

fn do_vigiado(x: &Vigiado) -> (u32, (u64, u64), u64) {
    let nada = (0, x.visto, u64::MAX);
    if x.calado { return nada; }
    let Ok(a) = arquivos::abertura(x.indice) else { return nada };
    if a.serie != x.serie || matches!(a.tipo, Tipo::Lista(_)) { return nada; }
    let (b, novo, quando) = pronto(a.tipo, a.marcas);
    let mut b = b as u32 & (x.eventos | (ERRO | DESLIGOU) as u32);
    if x.eventos & FECHOU != 0 && b & DESLIGOU as u32 != 0 { b |= FECHOU; }
    if x.eventos & NOVIDADE != 0 {
        // So o que mudou desde a ultima vez que foi contado
        if novo.0 == x.visto.0 { b &= !(LER as u32); }
        if novo.1 == x.visto.1 { b &= !(ESCREVER as u32); }
        if novo == x.visto { b = 0; }
    }
    (b, novo, quando)
}

pub fn epoll(marcas: u64) -> Resultado {
    if marcas & !CLOEXEC != 0 { return Err(EINVAL); }
    com_vez(|| so_um_fd(Tipo::Lista(nova(Coisa::Lista(Vec::new()))?), marcas))
}

pub fn epoll_muda(e: u64, ordem: u64, fd: u64, evento: u64) -> Resultado {
    let Tipo::Lista(p) = aberto(e)?.tipo else { return Err(EINVAL) };
    let (indice, a) = arquivos::com_indice(fd)?;
    // Uma lista dentro de outra poderia dar voltas; arquivos e pastas nunca fazem esperar
    if matches!(a.tipo, Tipo::Lista(_)) { return Err(EINVAL); }
    if matches!(a.tipo, Tipo::Arquivo(_) | Tipo::Pasta(_)) { return Err(EPERM); }
    let novo = if ordem == 2 { [0; 12] } else { le::<12>(evento)? };
    let eventos = u32::from_le_bytes([novo[0], novo[1], novo[2], novo[3]]);
    let dado = u64::from_le_bytes(core::array::from_fn(|i| novo[4 + i]));
    let Coisa::Lista(v) = coisa(p)? else { return Err(EINVAL) };
    // Os que foram fechados saem sozinhos
    v.retain(|x| arquivos::abertura(x.indice).is_ok_and(|a| a.serie == x.serie));
    let onde = v.iter().position(|x| x.fd == fd && x.serie == a.serie);
    match (ordem, onde) {
        (1, Some(_)) => return Err(EEXIST),
        (1, None) => {
            if v.len() >= VIGIADOS_MAX { return Err(28); } // ENOSPC
            v.try_reserve(1).map_err(|_| ENOMEM)?;
            v.push(Vigiado { fd, serie: a.serie, indice, eventos, dado, visto: (0, 0), calado: false });
        }
        (2 | 3, None) => return Err(ENOENT),
        (2, Some(i)) => { v.remove(i); }
        (3, Some(i)) => (v[i].eventos, v[i].dado, v[i].visto, v[i].calado) = (eventos, dado, (0, 0), false),
        _ => return Err(EINVAL),
    }
    tarefas::mudou();
    Ok(0)
}

pub fn epoll_espera(e: u64, onde: u64, max: u64, fim: u64) -> Resultado {
    if max == 0 || max > 1 << 20 { return Err(EINVAL); }
    let max = max.min(VIGIADOS_MAX as u64);
    confere(onde, max * 12, true).ok_or(EFAULT)?;
    let Tipo::Lista(p) = aberto(e)?.tipo else { return Err(EINVAL) };
    loop {
        let versao = tarefas::versao();
        let Coisa::Lista(v) = coisa(p)? else { return Err(EINVAL) };
        let (mut n, mut quando, mut teclado) = (0, u64::MAX, false);
        for x in v.iter_mut() {
            let (b, novo, q) = do_vigiado(x);
            quando = quando.min(q);
            teclado |= arquivos::abertura(x.indice).is_ok_and(|a| a.tipo == Tipo::Terminal) && !x.calado && x.eventos & LER as u32 != 0;
            if b == 0 { continue; }
            if n == max { break; }
            let mut r = [0; 12];
            r[..4].copy_from_slice(&b.to_le_bytes());
            r[4..].copy_from_slice(&x.dado.to_le_bytes());
            poe(onde + n * 12, &r)?;
            x.visto = novo;
            x.calado = x.eventos & UMA_VEZ != 0;
            n += 1;
        }
        // Reveza, para os do comeco nao esconderem os do fim
        let quantos = v.len();
        if n == max && quantos > 1 { v.rotate_left(n as usize % quantos); }
        if n != 0 { return Ok(n); }
        if interrupcoes::agora() >= fim { return Ok(0); }
        if sinais::chegou_para_mim() { return Err(EINTR); }
        tarefas::espera_mudanca(versao, fim.min(quando), teclado);
    }
}

/// Ate quando esperar: `ms` do poll e do epoll, em que negativo e para sempre
pub fn prazo(ms: i32) -> u64 { if ms < 0 { u64::MAX } else { interrupcoes::agora().saturating_add(ms as u64) } }
pub fn prazo_em(s: u64, ns: u64) -> Resultado { Ok(interrupcoes::agora().saturating_add(em_ms(s, ns)?)) }
/// O mesmo, de um timespec. Zero e para sempre.
pub fn prazo_de(p: u64) -> Resultado {
    if p == 0 { return Ok(u64::MAX); }
    let [s, ns] = numeros(p)?;
    prazo_em(s, ns)
}

pub fn poll(p: u64, n: u64, fim: u64) -> Resultado {
    if n > 1024 { return Err(EINVAL); }
    confere(p, n * 8, true).ok_or(EFAULT)?;
    loop {
        let versao = tarefas::versao();
        let (mut prontos, mut quando, mut teclado) = (0, u64::MAX, false);
        for i in 0..n {
            let v = u64::from_le_bytes(le(p + i * 8)?);
            let (fd, eventos) = (v as i32, (v >> 32) as u16);
            let r = if fd < 0 { 0 } else if let Ok(a) = aberto(fd as u64) {
                let (b, _, q) = pronto(a.tipo, a.marcas);
                quando = quando.min(q);
                teclado |= a.tipo == Tipo::Terminal && eventos & LER != 0;
                b & (eventos | ERRO | DESLIGOU)
            } else { 32 }; // POLLNVAL
            poe(p + i * 8 + 6, &r.to_le_bytes())?;
            prontos += (r != 0) as u64;
        }
        if prontos > 0 || interrupcoes::agora() >= fim { return Ok(prontos); }
        if sinais::chegou_para_mim() { return Err(EINTR); }
        tarefas::espera_mudanca(versao, fim.min(quando), teclado);
    }
}

pub fn select(n: u64, conjuntos: [u64; 3], fim: u64) -> Resultado {
    if n > 1024 { return Err(EINVAL); }
    let bytes = n.div_ceil(64) as usize * 8;
    let mut quer = [[0u8; 128]; 3];
    for (q, &p) in quer.iter_mut().zip(&conjuntos) {
        if p != 0 { confere(p, bytes as u64, true).ok_or(EFAULT)?; le_em(p, &mut q[..bytes]).ok_or(EFAULT)?; }
    }
    loop {
        let versao = tarefas::versao();
        let mut da = [[0u8; 128]; 3];
        let (mut prontos, mut quando, mut teclado) = (0, u64::MAX, false);
        for fd in 0..n as usize {
            let (i, m) = (fd / 8, 1 << (fd % 8));
            if quer.iter().all(|q| q[i] & m == 0) { continue; }
            let a = aberto(fd as u64)?;
            let (b, _, q) = pronto(a.tipo, a.marcas);
            quando = quando.min(q);
            teclado |= a.tipo == Tipo::Terminal && quer[0][i] & m != 0;
            for (k, bits) in [LER | DESLIGOU | ERRO, ESCREVER | ERRO, 0].into_iter().enumerate() {
                if quer[k][i] & m != 0 && b & bits != 0 { da[k][i] |= m; prontos += 1; }
            }
        }
        if prontos > 0 || interrupcoes::agora() >= fim {
            for (d, &p) in da.iter().zip(&conjuntos) { if p != 0 { poe(p, &d[..bytes])?; } }
            return Ok(prontos);
        }
        if sinais::chegou_para_mim() { return Err(EINTR); }
        tarefas::espera_mudanca(versao, fim.min(quando), teclado);
    }
}

/// O que ha para ler em um cano, para o FIONREAD
pub fn guardado(t: Tipo) -> u64 {
    match t { Tipo::Cano(Some(p), _) => match coisa(p) { Ok(Coisa::Cano { tem, .. }) => *tem as u64, _ => 0 }, _ => 0 }
}
