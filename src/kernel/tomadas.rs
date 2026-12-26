// IPv4 do kernel. Um nucleo so: ninguem cede com a pilha emprestada.
// O numero da tomada e do kernel. O dono vem de tarefas::programa().numero.
use alloc::{collections::VecDeque, vec::Vec};
use core::mem::take;
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use super::interrupcoes::{agora, ligadas};
use super::{rede, sorte, tarefas};
use crate::{sha::hmac, soma16, soma_com_enderecos, tcp::Rede, Sistema};

pub mod prova;

pub type Ip = [u8; 4];
pub type Endereco = (Ip, u16);
type Mac = [u8; 6];
type Resultado<T = ()> = Result<T, i64>;
const QUALQUER: Ip = [0; 4];
const AQUI: Ip = [127, 0, 0, 1];
const MAX: usize = 128;
const POR_DONO: usize = 32;
const ENVIO: usize = 64 << 10;
const RECEPCAO: usize = 256 << 10;
const DATAGRAMAS: usize = 32;
const MSS: usize = 1460;
const ESCALA: u8 = 3;
const TCP: u8 = 6;
const UDP: u8 = 17;
const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;

const EBADF: i64 = 9;
const EAGAIN: i64 = 11;
const ENOMEM: i64 = 12;
const EACCES: i64 = 13;
const EINVAL: i64 = 22;
const ENFILE: i64 = 23;
const EMFILE: i64 = 24;
const EPIPE: i64 = 32;
const EDESTADDRREQ: i64 = 89;
const EMSGSIZE: i64 = 90;
const EOPNOTSUPP: i64 = 95;
const EADDRINUSE: i64 = 98;
const EADDRNOTAVAIL: i64 = 99;
const ENETUNREACH: i64 = 101;
const ECONNRESET: i64 = 104;
const EISCONN: i64 = 106;
const ENOTCONN: i64 = 107;
const ETIMEDOUT: i64 = 110;
const ECONNREFUSED: i64 = 111;
const EHOSTUNREACH: i64 = 113;
const EALREADY: i64 = 114;

// Mesmos bits do poll.
pub const LER: u16 = 1;
pub const ESCREVER: u16 = 4;
pub const ERRO: u16 = 8;
pub const DESLIGOU: u16 = 16;
/// So o outro lado parou de mandar
pub const FECHOU: u16 = 0x2000;

#[derive(PartialEq, Clone, Copy)]
enum Fase { Livre, Escuta(usize), Abrindo, Respondendo, Aberta, Tempo, Fim, Falhou(i64) }

struct Datagrama { endereco: Endereco, dados: Vec<u8> }

#[derive(Default)]
struct Entrada {
    // Anel. Os intervalos depois de uma falta contam a partir de inicio.
    bytes: Vec<u8>, inicio: usize, prontos: usize, fora: Vec<(usize, usize)>, fim: Option<usize>,
}

#[derive(Default)]
struct Tcp {
    // O primeiro ainda sem ACK e quantos sairam a partir dele. SYN e FIN vao sozinhos.
    base: u32, voo: usize, saida: VecDeque<u8>, mandou_fin: bool,
    janela: usize, atualizada: u32, escala: Option<u8>, mss: usize,
    limite: usize, limiar: usize, repetidos: u8, rapida: bool,
    vence: u64, tentativas: u8, amostra: Option<(u32, u64)>, media: u64, desvio: u64,
    // O proximo que falta, mesmo que haja outros depois dele na fila.
    esperado: u32, entrada: Entrada, recebeu_fin: bool, avisa: bool,
}

struct Tomada {
    numero: u64, dono: u64, daqui: Endereco, de_la: Endereco, fase: Fase,
    // So o aceita tira da fila do pai. Depois do fecha, so a pilha ainda a ve.
    pai: u64, orfa_ate: u64, erro: i64, sem_ler: bool, sem_escrever: bool,
    tcp: Tcp, udp: bool, chegam: VecDeque<Datagrama>, saem: VecDeque<Datagrama>,
    // Quantos datagramas ja vieram, e os prazos de leitura e escrita que o dono pediu, em ms
    vieram: u64, prazos: [u64; 2],
}

#[derive(Clone, Copy, Default)]
struct Vizinho { ip: Ip, mac: Mac, ate: u64, perguntas: u8 }

struct Pilha {
    todas: Vec<Tomada>, numero: u64, sorte: Option<[u8; 32]>, rede: Option<Rede>,
    vizinhos: [Vizinho; 16], proxima: usize,
}

static mut PILHA: Pilha = Pilha {
    todas: Vec::new(), numero: 0, sorte: None, rede: None, proxima: 0,
    vizinhos: [Vizinho { ip: QUALQUER, mac: [0; 6], ate: 0, perguntas: 0 }; 16],
};
fn pilha() -> &'static mut Pilha { unsafe { &mut *addr_of_mut!(PILHA) } }

static PEDIDO: AtomicBool = AtomicBool::new(false);
static QUER: AtomicBool = AtomicBool::new(false);
static CUIDANDO: AtomicBool = AtomicBool::new(false);
static PROXIMA: AtomicU64 = AtomicU64::new(u64::MAX);

// So o terminal colhe a sorte dos relogios. Como no getrandom dos programas,
// dela vem uma sequencia particular, sem esperar o relogio em cada liga.
pub fn prepara() {
    if pilha().sorte.is_none() { pilha().sorte = Some(sorte::sorteia()); }
}

pub fn rede() -> Option<Rede> { pilha().rede }
pub fn dns() -> Option<Ip> { rede().map(|r| r.dns).filter(|&ip| ip != QUALQUER) }
pub fn ha_pedido() -> bool { PEDIDO.load(Relaxed) && !rede::em_uso() }
/// Liga a rede mesmo sem nenhuma tomada. Acaba quando ela ligar ou desistir.
pub fn quer_rede() { QUER.store(true, Relaxed); PEDIDO.store(true, Relaxed); }
pub fn querendo() -> bool { QUER.load(Relaxed) }
pub fn na_hora() -> bool {
    let proxima = PROXIMA.load(Relaxed);
    proxima != u64::MAX && !rede::ligando() && !CUIDANDO.load(Relaxed) && agora() >= proxima
}

pub fn atende() {
    if ha_pedido() {
        if QUER.load(Relaxed) || pilha().todas.iter().any(Tomada::usa_rede) { crate::liga_rede(&Sistema::Kernel, false); }
        else { PEDIDO.store(false, Relaxed); }
    }
    cuida();
}

// Um erro da ponte nao derruba conexoes dos programas.
pub fn esquece() {
    let p = pilha();
    if !p.todas.iter().any(|t| t.usa_rede() || t.udp && t.daqui.1 != 0 && !local(t.daqui.0)) { p.rede = None; }
}

pub fn configura(r: Option<Rede>) {
    let p = pilha();
    PEDIDO.store(false, Relaxed);
    QUER.store(false, Relaxed);
    tarefas::mudou();
    p.rede = r.filter(|r| externo(r.ip));
    p.vizinhos.fill(Vizinho::default());
    for t in &mut p.todas {
        if !t.usa_rede() { continue; }
        match p.rede {
            Some(r) if t.daqui.0 == QUALQUER || t.daqui.0 == r.ip => {
                if t.de_la.1 != 0 { t.daqui.0 = r.ip; }
                if t.udp && t.fase == Fase::Abrindo { t.fase = Fase::Aberta; }
            }
            _ => t.falha(ENETUNREACH),
        }
    }
}

fn externo(ip: Ip) -> bool { !matches!(ip[0], 0 | 127 | 224..=255) }
fn local(ip: Ip) -> bool { ip[0] == 127 }

impl Pilha {
    fn sorteia(&mut self) -> Resultado<u32> {
        let chave = self.sorte.as_mut().ok_or(EAGAIN)?;
        let [a, b, c, d, ..] = hmac(chave, &[b"sai"]);
        *chave = hmac(chave, &[b"depois"]);
        Ok(u32::from_le_bytes([a, b, c, d]))
    }

    fn abre(&mut self, dono: u64, udp: bool) -> Resultado<usize> {
        if self.todas.iter().filter(|t| t.dono == dono).count() >= POR_DONO { return Err(EMFILE); }
        let i = self.todas.len();
        if i >= MAX { return Err(ENFILE); }
        self.todas.try_reserve(1).map_err(|_| ENOMEM)?;
        self.numero = self.numero.checked_add(1).ok_or(ENFILE)?;
        self.todas.push(Tomada {
            numero: self.numero, dono, daqui: (QUALQUER, 0), de_la: (QUALQUER, 0), fase: Fase::Livre,
            pai: 0, orfa_ate: 0, erro: 0, sem_ler: false, sem_escrever: false,
            tcp: Tcp::default(), udp, chegam: VecDeque::new(), saem: VecDeque::new(), vieram: 0, prazos: [0; 2],
        });
        if i == 0 { PROXIMA.store(0, Relaxed); }
        Ok(i)
    }

    fn indice(&self, dono: u64, n: u64) -> Resultado<usize> {
        self.todas.iter().position(|t| t.numero == n && t.dono == dono && t.orfa_ate == 0 && t.pai == 0).ok_or(EBADF)
    }

    fn porta(&mut self, udp: bool, ip: Ip, porta: u16) -> Resultado<u16> {
        if porta != 0 && porta < 1024 { return Err(EACCES); }
        // O DNS e o TCP antigos sorteiam de 49152 para cima.
        let inicio = if porta == 0 { self.sorteia()? as u16 % 16384 } else { 0 };
        for i in 0..=MAX as u16 {
            let p = if porta == 0 { 32768 + (inicio + i) % 16384 } else { porta };
            if !self.todas.iter().any(|t| t.udp == udp && t.daqui.1 == p &&
                (ip == QUALQUER || t.daqui.0 == QUALQUER || t.daqui.0 == ip)) { return Ok(p); }
            if porta != 0 { break; }
        }
        Err(EADDRINUSE)
    }

    fn origem(&mut self, i: usize, ip: Ip, liga: bool) -> Resultado<Endereco> {
        if !local(ip) && !externo(ip) { return Err(ENETUNREACH); }
        let (aqui, porta) = self.todas[i].daqui;
        let origem = if aqui != QUALQUER {
            if local(aqui) != local(ip) { return Err(EADDRNOTAVAIL); }
            if externo(aqui) && self.rede.is_some_and(|r| r.ip != aqui) { return Err(EADDRNOTAVAIL); }
            aqui
        } else if local(ip) { AQUI } else { self.rede.map_or(QUALQUER, |r| r.ip) };
        let p = if porta == 0 { self.porta(self.todas[i].udp, if liga { origem } else { aqui }, 0)? } else { porta };
        if !local(ip) && self.rede.is_none() { PEDIDO.store(true, Relaxed); }
        Ok((if liga { origem } else { aqui }, p))
    }
}

fn acha(dono: u64, n: u64) -> Resultado<&'static mut Tomada> {
    let p = pilha();
    let i = p.indice(dono, n)?;
    Ok(&mut p.todas[i])
}

pub fn abre_tcp(dono: u64) -> Resultado<u64> { let p = pilha(); p.abre(dono, false)?; Ok(p.numero) }
pub fn abre_udp(dono: u64) -> Resultado<u64> { let p = pilha(); p.abre(dono, true)?; Ok(p.numero) }

pub fn prende(dono: u64, n: u64, ip: Ip, porta: u16) -> Resultado {
    let p = pilha();
    let i = p.indice(dono, n)?;
    if p.todas[i].daqui.1 != 0 { return Err(EINVAL); }
    if ip != QUALQUER && !local(ip) && !p.rede.is_some_and(|r| r.ip == ip) { return Err(EADDRNOTAVAIL); }
    let porta = p.porta(p.todas[i].udp, ip, porta)?;
    p.todas[i].daqui = (ip, porta);
    Ok(())
}

pub fn escuta(dono: u64, n: u64, fila: usize) -> Resultado {
    let t = acha(dono, n)?;
    if t.udp { return Err(EOPNOTSUPP); }
    if !matches!(t.fase, Fase::Livre | Fase::Escuta(_)) { return Err(EINVAL); }
    if t.daqui.1 == 0 || t.daqui.0 != QUALQUER && !local(t.daqui.0) { return Err(EADDRNOTAVAIL); }
    t.fase = Fase::Escuta(fila.clamp(1, 16));
    Ok(())
}

fn pronta(t: &Tomada, pai: u64) -> bool { t.pai == pai && t.fase == Fase::Aberta }

pub fn aceita(dono: u64, n: u64) -> Resultado<Option<u64>> {
    if !matches!(acha(dono, n)?.fase, Fase::Escuta(_)) { return Err(EINVAL); }
    Ok(pilha().todas.iter_mut().find(|t| pronta(t, n)).map(|t| { t.pai = 0; t.numero }))
}

pub fn liga(dono: u64, n: u64, ip: Ip, porta: u16) -> Resultado {
    let p = pilha();
    let i = p.indice(dono, n)?;
    if porta == 0 { return Err(EINVAL); }
    let t = &p.todas[i];
    if !t.udp && t.fase != Fase::Livre {
        return Err(if t.fase == Fase::Abrindo { EALREADY } else { EISCONN });
    }
    // Um UDP solto pode ter mandado tanto pelo cabo como pela volta.
    // Nao trocar a origem dos datagramas que ainda vao sair.
    if t.udp && t.saem.iter().any(|d| local(d.endereco.0) != local(ip)) { return Err(EAGAIN); }
    let daqui = p.origem(i, ip, true)?;
    if !p.todas[i].udp && daqui == (ip, porta) { return Err(EADDRINUSE); }
    let base = if p.todas[i].udp { 0 } else { p.sorteia()? };
    let t = &mut p.todas[i];
    t.daqui = daqui;
    t.de_la = (ip, porta);
    t.fase = Fase::Abrindo;
    t.erro = 0;
    if t.udp {
        t.chegam.retain(|d| d.endereco == t.de_la);
        if daqui.0 != QUALQUER { t.fase = Fase::Aberta; }
    } else { t.tcp.base = base; }
    Ok(())
}

pub fn resultado(dono: u64, n: u64) -> Option<Resultado> {
    Some(match acha(dono, n) {
        Err(e) => Err(e),
        Ok(t) => match t.fase {
            Fase::Abrindo => return None,
            Fase::Falhou(e) => Err(e),
            Fase::Aberta | Fase::Tempo | Fase::Fim => Ok(()),
            _ => Err(ENOTCONN),
        },
    })
}

pub fn daqui(dono: u64, n: u64) -> Resultado<Endereco> { Ok(acha(dono, n)?.daqui) }
pub fn de_la(dono: u64, n: u64) -> Resultado<Endereco> {
    let t = acha(dono, n)?;
    if t.de_la.1 == 0 { return Err(ENOTCONN); }
    Ok(t.de_la)
}
pub fn erro(dono: u64, n: u64) -> Resultado<i64> { Ok(take(&mut acha(dono, n)?.erro)) }

pub fn estado(dono: u64, n: u64) -> Resultado<u16> {
    let p = pilha();
    let t = &p.todas[p.indice(dono, n)?];
    let mut bits = if t.erro != 0 { ERRO } else { 0 };
    match t.fase {
        Fase::Escuta(_) => if p.todas.iter().any(|f| pronta(f, n)) { bits |= LER; },
        Fase::Falhou(_) => bits |= DESLIGOU | LER | ESCREVER,
        Fase::Abrindo | Fase::Respondendo => {}
        _ => {
            if t.sem_ler || t.tcp.recebeu_fin || t.tcp.entrada.prontos != 0 || !t.chegam.is_empty() { bits |= LER; }
            let cabe = if t.udp { t.saem.len() < DATAGRAMAS } else { t.fase == Fase::Aberta && t.tcp.saida.len() < ENVIO };
            if cabe && !t.sem_escrever { bits |= ESCREVER; }
            if t.tcp.recebeu_fin { bits |= FECHOU; }
            if (t.tcp.recebeu_fin || t.sem_ler) && t.sem_escrever { bits |= DESLIGOU; }
        }
    }
    Ok(bits)
}

/// Numeros que mudam quando chega algo novo para ler, ou quando abre espaco para escrever
pub fn marca(dono: u64, n: u64) -> Resultado<(u64, u64)> {
    let p = pilha();
    let t = &p.todas[p.indice(dono, n)?];
    let fase = match t.fase {
        Fase::Escuta(_) => return Ok((p.todas.iter().filter(|f| pronta(f, n)).fold(1 << 63, |s, f| s + f.numero), 1)),
        Fase::Livre => 0, Fase::Abrindo => 1, Fase::Aberta | Fase::Respondendo => 2, Fase::Tempo | Fase::Fim => 3, Fase::Falhou(_) => 4,
    };
    let ponto = 1 << 63 | fase << 40 | (t.sem_ler as u64) << 44 | (t.sem_escrever as u64) << 45 | (t.tcp.recebeu_fin as u64) << 46;
    if t.udp { return Ok((ponto + t.vieram, ponto + t.saem.len() as u64)); }
    Ok((ponto + t.tcp.esperado as u64, ponto + t.tcp.base as u64))
}

pub fn prazos(dono: u64, n: u64) -> Resultado<&'static mut [u64; 2]> { Ok(&mut acha(dono, n)?.prazos) }
pub fn escutando(dono: u64, n: u64) -> Resultado<bool> { Ok(matches!(acha(dono, n)?.fase, Fase::Escuta(_))) }

/// O ultimo descritor dela fechou. Quem chama e o kernel, que ja sabe que o numero e certo.
pub fn larga(n: u64) {
    let dono = pilha().todas.iter().find(|t| t.numero == n).map(|t| t.dono);
    if let Some(d) = dono { let _ = fecha(d, n); }
}

fn datagrama(endereco: Endereco, dados: &[u8]) -> Resultado<Datagrama> {
    let mut v = Vec::new();
    v.try_reserve_exact(dados.len()).map_err(|_| ENOMEM)?;
    v.extend_from_slice(dados);
    Ok(Datagrama { endereco, dados: v })
}

pub fn manda_para(dono: u64, n: u64, dados: &[u8], ip: Ip, porta: u16) -> Resultado<usize> {
    let p = pilha();
    let i = p.indice(dono, n)?;
    let t = &p.todas[i];
    if !t.udp { return Err(EOPNOTSUPP); }
    if t.sem_escrever { return Err(EPIPE); }
    if let Fase::Falhou(e) = t.fase { return Err(e); }
    if dados.len() > rede::PACOTE - 42 { return Err(EMSGSIZE); }
    if porta == 0 { return Err(EDESTADDRREQ); }
    if t.de_la.1 != 0 && local(t.de_la.0) != local(ip) { return Err(EADDRNOTAVAIL); }
    if t.saem.len() >= DATAGRAMAS { return Err(EAGAIN); }
    let daqui = p.origem(i, ip, false)?;
    let t = &mut p.todas[i];
    t.saem.try_reserve(1).map_err(|_| ENOMEM)?;
    t.saem.push_back(datagrama((ip, porta), dados)?);
    t.daqui = daqui;
    Ok(dados.len())
}

pub fn manda(dono: u64, n: u64, dados: &[u8]) -> Resultado<usize> {
    let t = acha(dono, n)?;
    if t.udp {
        let (ip, porta) = t.de_la;
        return manda_para(dono, n, dados, ip, porta);
    }
    if t.sem_escrever { return Err(EPIPE); }
    match t.fase {
        Fase::Abrindo => return Err(EAGAIN),
        Fase::Falhou(e) => return Err(e),
        Fase::Aberta => {}
        _ => return Err(ENOTCONN),
    }
    let q = &mut t.tcp.saida;
    let cabe = dados.len().min(ENVIO - q.len());
    if cabe == 0 && !dados.is_empty() { return Err(EAGAIN); }
    q.try_reserve(cabe).map_err(|_| ENOMEM)?;
    q.extend(&dados[..cabe]);
    Ok(cabe)
}

pub fn le_de(dono: u64, n: u64, para: &mut [u8]) -> Resultado<(usize, Ip, u16)> {
    let t = acha(dono, n)?;
    if !t.udp { return Err(EOPNOTSUPP); }
    if let Fase::Falhou(e) = t.fase { return Err(e); }
    if t.sem_ler { return Ok((0, QUALQUER, 0)); }
    let d = t.chegam.front().ok_or(EAGAIN)?;
    let tam = d.dados.len();
    if tam > para.len() { return Err(EMSGSIZE); }
    para[..tam].copy_from_slice(&d.dados);
    let (ip, porta) = d.endereco;
    t.chegam.pop_front();
    Ok((tam, ip, porta))
}

/// Para o recv: o que cabe, e quanto era. `espia` deixa tudo como estava.
pub fn recebe_de(dono: u64, n: u64, para: &mut [u8], espia: bool) -> Resultado<(usize, Endereco)> {
    let t = acha(dono, n)?;
    if !espia { return if t.udp { le_de(dono, n, para).map(|(k, ip, porta)| (k, (ip, porta))) } else { le(dono, n, para).map(|k| (k, (QUALQUER, 0))) }; }
    if t.udp {
        if let (Some(d), false) = (t.chegam.front(), t.sem_ler) {
            let k = d.dados.len().min(para.len());
            para[..k].copy_from_slice(&d.dados[..k]);
            return Ok((k, d.endereco));
        }
    } else if t.tcp.entrada.prontos != 0 && !t.sem_ler {
        let e = &t.tcp.entrada;
        let k = e.prontos.min(para.len());
        for (i, b) in para[..k].iter_mut().enumerate() { *b = e.bytes[(e.inicio + i) % RECEPCAO]; }
        return Ok((k, (QUALQUER, 0)));
    }
    // Nada guardado: a resposta e a mesma de uma leitura
    if t.udp { le_de(dono, n, para).map(|(k, ip, porta)| (k, (ip, porta))) } else { le(dono, n, para).map(|k| (k, (QUALQUER, 0))) }
}

pub fn le(dono: u64, n: u64, para: &mut [u8]) -> Resultado<usize> {
    let t = acha(dono, n)?;
    if t.udp { return le_de(dono, n, para).map(|r| r.0); }
    let c = &mut t.tcp;
    if t.sem_ler || para.is_empty() { return Ok(0); }
    if c.entrada.prontos == 0 {
        return match t.fase {
            Fase::Falhou(e) => Err(e),
            Fase::Livre | Fase::Escuta(_) => Err(ENOTCONN),
            _ if c.recebeu_fin => Ok(0),
            _ => Err(EAGAIN),
        };
    }
    let antes = c.janela_aqui();
    let tam = c.entrada.le(para);
    if antes < MSS && c.janela_aqui() > antes { c.avisa = true; }
    Ok(tam)
}

impl Tomada {
    fn usa_rede(&self) -> bool {
        (matches!(self.fase, Fase::Abrindo | Fase::Aberta | Fase::Tempo) && externo(self.de_la.0))
            || self.saem.iter().any(|d| externo(d.endereco.0))
    }

    fn falha(&mut self, e: i64) {
        self.fase = Fase::Falhou(e);
        self.erro = e;
        tarefas::mudou();
        self.tcp.saida = VecDeque::new();
        self.saem = VecDeque::new();
    }

    fn desliga(&mut self, leitura: bool, escrita: bool) {
        self.sem_escrever |= escrita;
        if leitura {
            self.sem_ler = true;
            self.chegam = VecDeque::new();
            self.tcp.entrada = Entrada::default();
            self.tcp.avisa = true;
        }
    }

    fn fecha(&mut self, agora: u64) {
        self.desliga(true, true);
        self.pai = 0;
        self.orfa_ate = agora + 15_000;
    }

    fn descarta(&self, agora: u64) -> bool {
        if self.pai != 0 && matches!(self.fase, Fase::Falhou(_)) { return true; }
        self.orfa_ate != 0 && (agora >= self.orfa_ate || if self.udp { self.saem.is_empty() }
            else { !matches!(self.fase, Fase::Aberta | Fase::Tempo) })
    }
}

pub fn desliga(dono: u64, n: u64, leitura: bool, escrita: bool) -> Resultado {
    let t = acha(dono, n)?;
    if !matches!(t.fase, Fase::Aberta | Fase::Tempo | Fase::Fim) { return Err(ENOTCONN); }
    t.desliga(leitura, escrita);
    Ok(())
}

pub fn fecha(dono: u64, n: u64) -> Resultado {
    let p = pilha();
    p.indice(dono, n)?;
    let agora = agora();
    p.todas.retain_mut(|t| {
        if t.numero != n && t.pai != n { return true; }
        t.fecha(agora);
        !t.descarta(agora)
    });
    Ok(())
}

pub fn fecha_do(dono: u64) {
    let agora = agora();
    pilha().todas.retain_mut(|t| {
        if t.dono != dono { return true; }
        if t.orfa_ate == 0 { t.fecha(agora); }
        !t.descarta(agora)
    });
}

impl Entrada {
    fn le(&mut self, para: &mut [u8]) -> usize {
        let n = self.prontos.min(para.len());
        let a = n.min(RECEPCAO - self.inicio);
        para[..a].copy_from_slice(&self.bytes[self.inicio..self.inicio + a]);
        para[a..n].copy_from_slice(&self.bytes[..n - a]);
        self.inicio = (self.inicio + n) % RECEPCAO;
        self.prontos -= n;
        for (i, f) in &mut self.fora { *i -= n; *f -= n; }
        if let Some(f) = &mut self.fim { *f -= n; }
        n
    }

    // A janela ja cortou o que estava antes e depois do anel. Um buraco
    // custa um intervalo, nunca uma copia a mais dos dados.
    fn poe(&mut self, pula: usize, dados: &[u8], fin: bool, descarta: bool) -> Resultado<(usize, bool)> {
        let antes = self.prontos;
        let inicio = antes + pula;
        let fim = inicio + dados.len();
        if fin && self.fim.is_none() && self.fora.last().is_none_or(|&(_, f)| f <= fim) { self.fim = Some(fim); }
        let fim = fim.min(self.fim.unwrap_or(RECEPCAO));
        if inicio < fim {
            if !descarta && self.bytes.is_empty() {
                self.bytes.try_reserve_exact(RECEPCAO).map_err(|_| ENOMEM)?;
                self.bytes.resize(RECEPCAO, 0);
            }
            if pula == 0 { self.prontos = fim; }
            else {
                let i = self.fora.partition_point(|&(_, f)| f < inicio);
                if self.fora.get(i).is_some_and(|&(a, _)| a <= fim) {
                    let (a, b) = self.fora[i];
                    self.fora[i] = (inicio.min(a), fim.max(b));
                } else {
                    if self.fora.len() >= 32 { return Ok((0, false)); }
                    self.fora.try_reserve(1).map_err(|_| ENOMEM)?;
                    self.fora.insert(i, (inicio, fim));
                }
                while i + 1 < self.fora.len() && self.fora[i + 1].0 <= self.fora[i].1 {
                    let (_, f) = self.fora.remove(i + 1);
                    self.fora[i].1 = self.fora[i].1.max(f);
                }
            }
            if !descarta {
                let onde = (self.inicio + inicio) % RECEPCAO;
                let n = fim - inicio;
                let a = n.min(RECEPCAO - onde);
                self.bytes[onde..onde + a].copy_from_slice(&dados[..a]);
                self.bytes[..n - a].copy_from_slice(&dados[a..n]);
            }
            while self.fora.first().is_some_and(|&(a, _)| a <= self.prontos) {
                self.prontos = self.prontos.max(self.fora.remove(0).1);
            }
        }
        let r = (self.prontos - antes, self.fim == Some(self.prontos));
        if descarta {
            for (i, f) in &mut self.fora { *i -= self.prontos; *f -= self.prontos; }
            if let Some(f) = &mut self.fim { *f -= self.prontos; }
            self.prontos = 0;
        }
        Ok(r)
    }
}

fn curto(p: &[u8], i: usize) -> u16 { u16::from_be_bytes([p[i], p[i + 1]]) }
fn longo(p: &[u8], i: usize) -> u32 { u32::from_be_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]) }
fn distancia(a: u32, b: u32) -> i64 { a.wrapping_sub(b) as i32 as i64 }

struct Segmento<'a> {
    seq: u32, ack: u32, marcas: u8, janela: usize, mss: usize, escala: Option<u8>, dados: &'a [u8],
}

fn segmento(t: &[u8]) -> Option<Segmento<'_>> {
    if t.len() < 20 { return None; }
    let cab = (t[12] >> 4) as usize * 4;
    let mut op = t.get(20..cab)?;
    let (mut mss, mut escala) = (536, None);
    while !op.is_empty() {
        match op[0] {
            0 => break,
            1 => { op = &op[1..]; continue; }
            _ => {}
        }
        let n = *op.get(1)? as usize;
        if n < 2 || n > op.len() { return None; }
        match op[0] {
            2 if n == 4 && curto(op, 2) != 0 => mss = MSS.min(curto(op, 2) as usize),
            3 if n == 3 => escala = Some(op[2].min(14)),
            2 | 3 => return None,
            _ => {}
        }
        op = &op[n..];
    }
    let marcas = t[13];
    if marcas & SYN != 0 && marcas & (FIN | RST) != 0 || marcas & RST != 0 && marcas & FIN != 0 { return None; }
    Some(Segmento { seq: longo(t, 4), ack: longo(t, 8), janela: curto(t, 14) as usize, marcas, mss, escala, dados: &t[cab..] })
}

impl Tcp {
    fn escala_aqui(&self) -> u8 { if self.escala.is_some() { ESCALA } else { 0 } }
    fn janela_aqui(&self) -> usize {
        let s = self.escala_aqui();
        (((RECEPCAO - self.entrada.prontos) >> s).min(65535)) << s
    }

    fn combina(&mut self, s: &Segmento) {
        self.esperado = s.seq.wrapping_add(1);
        self.atualizada = s.seq;
        self.mss = s.mss;
        self.escala = s.escala;
        self.janela = s.janela; // a do SYN nunca leva escala
        self.limite = 4 * self.mss;
        self.limiar = ENVIO;
    }

    fn prazo(&self) -> u64 {
        let rto = if self.media == 0 { 1000 } else { (self.media + 4 * self.desvio).clamp(200, 8000) };
        (rto << self.tentativas.min(6)).min(16_000)
    }

    fn confirmou(&mut self, n: usize, agora: u64) {
        self.base = self.base.wrapping_add(n as u32);
        self.voo -= n;
        self.saida.drain(..n.min(self.saida.len()));
        self.repetidos = 0;
        self.rapida = false;
        self.tentativas = 0;
        if let Some((ate, desde)) = self.amostra {
            if distancia(self.base, ate) >= 0 {
                self.amostra = None;
                let rtt = agora.saturating_sub(desde).clamp(1, 60_000);
                if self.media == 0 { self.media = rtt; self.desvio = rtt / 2; }
                else {
                    self.desvio = (3 * self.desvio + self.media.abs_diff(rtt)) / 4;
                    self.media = (7 * self.media + rtt) / 8;
                }
            }
        }
        self.vence = agora + self.prazo();
        let cresce = if self.limite < self.limiar { n.min(self.mss) } else { (n * self.mss / self.limite.max(1)).max(1) };
        self.limite = ENVIO.min(self.limite + cresce);
    }

    // So ACK valido, e de dentro da janela, pode mexer em voo e saida.
    fn confirma(&mut self, s: &Segmento, agora: u64) -> bool {
        let n = distancia(s.ack, self.base);
        if n > self.voo as i64 { self.avisa = true; return false; }
        if n < 0 { return true; }
        let antes = self.janela;
        if distancia(s.seq, self.atualizada) >= 0 {
            self.atualizada = s.seq;
            self.janela = s.janela << self.escala.unwrap_or(0);
        }
        if n > 0 { self.confirmou(n as usize, agora); }
        else if antes != self.janela {
            self.repetidos = 0;
            if antes == 0 && self.voo != 0 {
                // Sondas de janela fechada nao contam como perdas.
                self.tentativas = 0;
                self.vence = agora;
            }
        } else if self.voo != 0 && self.janela != 0 && s.dados.is_empty() && s.marcas == ACK {
            self.repetidos = self.repetidos.saturating_add(1);
            if self.repetidos == 3 { self.rapida = true; }
        }
        true
    }
}

impl Tomada {
    fn recebe_tcp(&mut self, s: &Segmento, agora: u64) {
        let c = &mut self.tcp;
        let (syn, ack, rst, fin) = (s.marcas & SYN != 0, s.marcas & ACK != 0, s.marcas & RST != 0, s.marcas & FIN != 0);
        if self.fase == Fase::Abrindo {
            if !ack || c.voo != 1 || s.ack != c.base.wrapping_add(1) { return; }
            if rst { self.falha(ECONNREFUSED); return; }
            if !syn { return; }
            c.combina(s);
            c.confirmou(1, agora);
            c.avisa = true;
            self.fase = Fase::Aberta;
            return;
        }
        let pos = distancia(s.seq, c.esperado);
        let tam = s.dados.len() as i64;
        let janela = c.janela_aqui() as i64;
        if self.fase == Fase::Tempo {
            if fin && !rst && pos + tam == -1 { c.avisa = true; }
            return;
        }
        if rst {
            // Um RST no meio da janela precisa provar que sabe o proximo byte.
            if pos == 0 { self.falha(ECONNRESET); }
            else if pos > 0 && pos < janela { c.avisa = true; }
            return;
        }
        if syn {
            if self.fase == Fase::Respondendo && pos == -1 { c.vence = agora; }
            else { c.avisa = true; }
            return;
        }
        if !ack { return; }
        let fim = pos + tam;
        let cabe = if tam == 0 && !fin { pos >= 0 && pos < janela.max(1) }
            else { janela != 0 && pos < janela && fim + fin as i64 > 0 };
        if !cabe { c.avisa = true; return; }
        if self.fase == Fase::Respondendo {
            if pos != 0 || c.voo != 1 || s.ack != c.base.wrapping_add(1) { return; }
            self.fase = Fase::Aberta;
        }
        if !c.confirma(s, agora) { return; }
        if tam != 0 || fin {
            c.avisa = true;
            if !c.recebeu_fin {
                // pos pode ser negativo, inclusive quando so o FIN e novo.
                let a = (-pos).max(0) as usize;
                let b = tam.min(janela - pos) as usize;
                let Some(dados) = s.dados.get(a..b) else { return };
                let r = c.entrada.poe(pos.max(0) as usize, dados, fin && fim < janela, self.sem_ler);
                match r {
                    Err(e) => { self.falha(e); return; }
                    Ok((n, acabou)) => {
                        c.esperado = c.esperado.wrapping_add(n as u32 + acabou as u32);
                        c.recebeu_fin = acabou;
                    }
                }
            }
        }
        if c.mandou_fin && c.voo == 0 && c.recebeu_fin {
            c.vence = agora + 2000;
            c.saida = VecDeque::new(); // tudo ja foi confirmado
            self.fase = Fase::Tempo;
        }
    }
}

struct Envio { seq: u32, marcas: u8, de: usize, tam: usize }

impl Tomada {
    fn proximo(&mut self, agora: u64) -> Option<Envio> {
        let c = &mut self.tcp;
        let syn = matches!(self.fase, Fase::Abrindo | Fase::Respondendo);
        let repete = c.voo != 0 && (agora >= c.vence || c.rapida);
        let mut marcas = if self.fase == Fase::Abrindo { 0 } else { ACK };
        let mut de = if repete { 0 } else { c.voo };
        let mut tam = 0;
        let mut seq = c.base.wrapping_add(de as u32);
        if repete {
            if c.janela != 0 || syn {
                if c.tentativas >= 7 { self.falha(ETIMEDOUT); return None; }
                c.limiar = (c.voo / 2).max(2 * c.mss);
                c.limite = if c.rapida { c.limiar } else { c.mss };
            }
            c.amostra = None; // nao ha como saber qual das duas copias vai ser confirmada
            if !c.rapida { c.tentativas = c.tentativas.saturating_add(1); }
            c.rapida = false;
            c.vence = agora + c.prazo();
        }
        if syn {
            if c.voo != 0 && !repete { return None; }
            marcas |= SYN;
        } else if self.fase == Fase::Aberta {
            if repete && c.mandou_fin { marcas |= FIN; }
            else if de < c.saida.len() {
                // Janela zero: tenta um unico byte, ate vir a noticia de que voltou a caber.
                let limite = if repete { c.voo.min(c.janela.max(1)) } else { c.limite.min(c.janela.max(1)) };
                tam = (c.saida.len() - de).min(c.mss).min(limite.saturating_sub(de));
                if tam != 0 { marcas |= PSH; }
            } else if self.sem_escrever && !c.mandou_fin && c.voo == 0 {
                if c.janela != 0 {
                    marcas |= FIN;
                    c.mandou_fin = true;
                } else if agora >= c.vence {
                    seq = seq.wrapping_sub(1);
                    c.vence = agora + c.prazo();
                    c.avisa = true;
                }
            }
        }
        if tam == 0 && marcas & (SYN | FIN) == 0 {
            if !c.avisa { return None; }
            de = 0;
        } else if !repete {
            if c.voo == 0 { c.vence = agora + c.prazo(); }
            c.voo += tam + (marcas & (SYN | FIN) != 0) as usize;
            if c.amostra.is_none() && c.tentativas == 0 { c.amostra = Some((c.base.wrapping_add(c.voo as u32), agora)); }
        }
        c.avisa = false;
        Some(Envio { seq, marcas, de, tam })
    }
}

type Pacote = [u8; rede::PACOTE];

fn monta_ip(p: &mut Pacote, de: Endereco, para: Endereco, protocolo: u8, tam: usize) {
    p[12..34].fill(0);
    p[12] = 8;
    p[14] = 0x45;
    p[16..18].copy_from_slice(&((20 + tam) as u16).to_be_bytes());
    p[20] = 0x40;
    p[22] = 64;
    p[23] = protocolo;
    p[26..30].copy_from_slice(&de.0);
    p[30..34].copy_from_slice(&para.0);
    let soma = soma16(&p[14..34]);
    p[24..26].copy_from_slice(&soma.to_be_bytes());
    p[34..36].copy_from_slice(&de.1.to_be_bytes());
    p[36..38].copy_from_slice(&para.1.to_be_bytes());
}

fn monta_tcp(p: &mut Pacote, de: Endereco, para: Endereco, c: &Tcp, e: Envio) -> usize {
    let syn = e.marcas & SYN != 0;
    let escala = syn && (e.marcas & ACK == 0 || c.escala.is_some());
    let cab = if escala { 28 } else if syn { 24 } else { 20 };
    let fim = 34 + cab + e.tam;
    monta_ip(p, de, para, TCP, cab + e.tam);
    p[38..42].copy_from_slice(&e.seq.to_be_bytes());
    p[42..46].copy_from_slice(&c.esperado.to_be_bytes());
    p[46] = (cab * 4) as u8;
    p[47] = e.marcas;
    let janela = if syn { 65535 } else { (c.janela_aqui() >> c.escala_aqui()) as u16 };
    p[48..50].copy_from_slice(&janela.to_be_bytes());
    p[50..54].fill(0);
    if syn { p[54..58].copy_from_slice(&[2, 4, 5, 180]); }
    if escala { p[58..62].copy_from_slice(&[1, 3, 3, ESCALA]); }
    if e.tam != 0 {
        let (a, b) = c.saida.as_slices();
        let n = e.tam.min(a.len().saturating_sub(e.de));
        let i = e.de.saturating_sub(a.len());
        if n != 0 { p[34 + cab..34 + cab + n].copy_from_slice(&a[e.de..e.de + n]); }
        p[34 + cab + n..fim].copy_from_slice(&b[i..i + e.tam - n]);
    }
    let soma = soma_com_enderecos(TCP, &de.0, &para.0, &p[34..fim]);
    p[50..52].copy_from_slice(&soma.to_be_bytes());
    fim
}

fn monta_udp(p: &mut Pacote, de: Endereco, d: &Datagrama) -> usize {
    let tam = 8 + d.dados.len();
    monta_ip(p, de, d.endereco, UDP, tam);
    p[38..40].copy_from_slice(&(tam as u16).to_be_bytes());
    p[40..42].fill(0);
    p[42..34 + tam].copy_from_slice(&d.dados);
    let soma = soma_com_enderecos(UDP, &de.0, &d.endereco.0, &p[34..34 + tam]);
    p[40..42].copy_from_slice(&if soma == 0 { 65535 } else { soma }.to_be_bytes());
    34 + tam
}

fn manda_arp(r: &Rede, ip: Ip, resposta: Option<Mac>) {
    let mut p = [0; 60];
    p[..6].copy_from_slice(&resposta.unwrap_or([255; 6]));
    p[6..12].copy_from_slice(&r.mac);
    p[12..20].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4]);
    p[21] = if resposta.is_some() { 2 } else { 1 };
    p[22..28].copy_from_slice(&r.mac);
    p[28..32].copy_from_slice(&r.ip);
    if let Some(mac) = resposta { p[32..38].copy_from_slice(&mac); }
    p[38..42].copy_from_slice(&ip);
    rede::manda(&p);
}

impl Pilha {
    fn arp(&mut self, q: &[u8], agora: u64) -> bool {
        let Some(r) = self.rede else { return false };
        if q.len() < 42 || q[14..21] != [0, 1, 8, 0, 6, 4, 0] || q[38..42] != r.ip { return false; }
        let (mut mac, mut ip) = ([0; 6], [0; 4]);
        mac.copy_from_slice(&q[22..28]);
        ip.copy_from_slice(&q[28..32]);
        if mac != q[6..12] || mac == [0; 6] || mac[0] & 1 != 0 || mac == r.mac || !externo(ip) { return false; }
        match q[21] {
            1 if q[..6] == r.mac || q[..6] == [255; 6] => { manda_arp(&r, ip, Some(mac)); return true; }
            2 if q[..6] == r.mac && q[32..38] == r.mac => {
                let Some(v) = self.vizinhos.iter_mut().find(|v| v.ip == ip && (1..=4).contains(&v.perguntas) && agora < v.ate) else { return false };
                *v = Vizinho { ip, mac, ate: agora + 60_000, perguntas: 0 };
            }
            _ => return false,
        }
        // O TCP antigo tambem pode estar esperando a mesma resposta.
        !rede::em_uso()
    }

    fn caminho(&mut self, destino: Ip, agora: u64) -> Resultado<Option<Mac>> {
        let Some(r) = self.rede else { return Ok(None) };
        let perto = (0..4).all(|i| (r.ip[i] ^ destino[i]) & r.mascara[i] == 0);
        let ip = if perto { destino } else { r.gateway };
        if !externo(ip) { return Err(ENETUNREACH); }
        let v = if let Some(i) = self.vizinhos.iter().position(|v| v.ip == ip) {
            &mut self.vizinhos[i]
        } else {
            let Some(v) = self.vizinhos.iter_mut().filter(|v| v.perguntas == 0 || v.perguntas > 4 || agora >= v.ate + 4000).min_by_key(|v| v.ate)
                else { return Err(EHOSTUNREACH) };
            *v = Vizinho { ip, ..Vizinho::default() };
            v
        };
        if agora < v.ate {
            return if v.perguntas == 0 { Ok(Some(v.mac)) } else if v.perguntas > 4 { Err(EHOSTUNREACH) } else { Ok(None) };
        }
        if v.perguntas == 4 {
            v.perguntas = 5;
            v.ate = agora + 1000;
            return Err(EHOSTUNREACH);
        }
        if v.perguntas > 4 { v.perguntas = 0; }
        v.perguntas += 1;
        v.ate = agora + 1000;
        manda_arp(&r, ip, None);
        Ok(None)
    }

    fn recebe(&mut self, q: &[u8], volta: bool, agora: u64) -> bool {
        if q.len() < 14 || q.len() > rede::PACOTE { return false; }
        if !volta && q[12..14] == [8, 6] { return self.arp(q, agora); }
        if q.len() < 34 || q[12..14] != [8, 0] || q[14] >> 4 != 4 || !matches!(q[23], UDP | TCP) { return false; }
        let (mut de, mut para) = ([0; 4], [0; 4]);
        de.copy_from_slice(&q[26..30]);
        para.copy_from_slice(&q[30..34]);
        // Nunca acreditar em um endereco de volta que veio pelo cabo.
        if volta {
            if !local(de) || !local(para) { return false; }
        } else if !externo(de) || !self.rede.is_some_and(|r| r.ip == para && q[..6] == r.mac) { return false; }
        let inicio = 14 + (q[14] & 15) as usize * 4;
        let Some(t) = q.get(inicio..14 + curto(q, 16) as usize) else { return false };
        if inicio < 34 || t.len() < 8 || q[22] == 0 || curto(q, 20) & !0x4000 != 0 || soma16(&q[14..inicio]) != 0 { return false; }
        let (de, para) = ((de, curto(t, 0)), (para, curto(t, 2)));
        // No UDP, a soma zero quer dizer que quem mandou nao somou
        let sem_soma = q[23] == UDP && curto(t, 6) == 0;
        if de.1 == 0 || para.1 < 1024 || !sem_soma && soma_com_enderecos(q[23], &de.0, &para.0, t) != 0 { return false; }
        let destino = |a: &Tomada| a.daqui.1 == para.1 && (a.daqui.0 == QUALQUER || a.daqui.0 == para.0);
        if q[23] == UDP {
            if curto(t, 4) as usize != t.len() { return false; }
            let Some(a) = self.todas.iter_mut().find(|a| a.udp && destino(a) && (a.de_la.1 == 0 || a.de_la == de)) else { return false };
            if !a.sem_ler && a.chegam.len() < DATAGRAMAS && !matches!(a.fase, Fase::Falhou(_)) {
                if let Some(d) = a.chegam.try_reserve(1).ok().and_then(|_| datagrama(de, &t[8..]).ok()) { a.chegam.push_back(d); a.vieram += 1; }
                else { a.erro = ENOMEM; }
            }
            return true;
        }
        let Some(s) = segmento(t) else { return false };
        if let Some(a) = self.todas.iter_mut().find(|a| !a.udp && a.daqui == para && a.de_la == de &&
            matches!(a.fase, Fase::Abrindo | Fase::Respondendo | Fase::Aberta | Fase::Tempo)) {
            a.recebe_tcp(&s, agora);
            return true;
        }
        if !volta || de.0 != AQUI || s.marcas & (SYN | ACK) != SYN { return false; }
        let Some((pai, dono, fila)) = self.todas.iter().find_map(|a| match a.fase {
            Fase::Escuta(fila) if destino(a) => Some((a.numero, a.dono, fila)),
            _ => None,
        }) else { return false };
        if self.todas.iter().filter(|a| a.pai == pai).count() >= fila { return false; }
        let Ok(base) = self.sorteia() else { return false };
        let Ok(i) = self.abre(dono, false) else { return false };
        let a = &mut self.todas[i];
        (a.pai, a.daqui, a.de_la, a.fase) = (pai, para, de, Fase::Respondendo);
        a.tcp.base = base;
        a.tcp.combina(&s);
        true
    }

    fn sai(&mut self, i: usize, p: &mut Pacote, agora: u64) -> bool {
        let t = &self.todas[i];
        let destino = if t.udp {
            let Some(d) = t.saem.front() else { return false };
            d.endereco.0
        } else {
            if !matches!(t.fase, Fase::Aberta | Fase::Abrindo | Fase::Respondendo | Fase::Tempo) { return false; }
            let c = &t.tcp;
            if !c.avisa && !c.rapida && (c.voo == 0 || agora < c.vence) && c.saida.len() <= c.voo
                && !matches!(t.fase, Fase::Abrindo | Fase::Respondendo) && (!t.sem_escrever || c.mandou_fin) { return false; }
            t.de_la.0
        };
        let volta = local(destino);
        let origem = if volta { AQUI } else {
            let Some(r) = self.rede else { return false };
            match self.caminho(destino, agora) {
                Err(e) => { self.todas[i].falha(e); return false; }
                Ok(None) => return false,
                Ok(Some(mac)) => { p[..6].copy_from_slice(&mac); p[6..12].copy_from_slice(&r.mac); }
            }
            r.ip
        };
        let t = &mut self.todas[i];
        let fim = if t.udp {
            let Some(d) = t.saem.pop_front() else { return false };
            let de = if volta && local(t.daqui.0) { t.daqui } else { (origem, t.daqui.1) };
            monta_udp(p, de, &d)
        } else {
            let Some(e) = t.proximo(agora) else { return false };
            monta_tcp(p, t.daqui, t.de_la, &t.tcp, e)
        };
        if volta {
            if !self.recebe(&p[..fim], true, agora) && p[23] == TCP {
                // Recusa local. A outra ponta pode ter sumido com o programa.
                let t = &mut self.todas[i];
                if t.fase == Fase::Abrindo { t.falha(ECONNREFUSED); }
                else if t.fase == Fase::Aberta { t.falha(ECONNRESET); }
            }
        } else {
            if fim < 60 { p[fim..60].fill(0); }
            if !rede::manda(&p[..fim.max(60)]) && t.udp { t.erro = ENETUNREACH; }
        }
        true
    }

    fn anda(&mut self, agora: u64) {
        self.todas.retain_mut(|t| {
            if t.fase == Fase::Tempo && agora >= t.tcp.vence { t.fase = Fase::Fim; }
            !t.descarta(agora)
        });
        if self.todas.is_empty() {
            self.todas = Vec::new();
            PROXIMA.store(u64::MAX, Relaxed);
            return;
        }
        let mut p = [0; rede::PACOTE];
        if self.rede.is_some() && !rede::em_uso() {
            for _ in 0..96 {
                let Some(n) = rede::tira(&mut p) else { break };
                if self.recebe(&p[..n], false, agora) { tarefas::mudou(); }
            }
        }
        // Uma vez para cada uma. Nem um cabo cheio nem um MSS de um byte
        // podem monopolizar o processador.
        let (mut paradas, mut no_cabo) = (0, 0);
        for _ in 0..192 {
            let i = self.proxima % self.todas.len();
            self.proxima = i + 1;
            if self.sai(i, &mut p, agora) {
                tarefas::mudou();
                paradas = 0;
                // A maioria das placas so guarda oito envios por vez.
                if p[30] != 127 { no_cabo += 1; if no_cabo == 8 { break; } }
            } else {
                paradas += 1;
                if paradas >= self.todas.len() { break; }
            }
        }
    }
}

pub fn recebeu(pacote: &[u8]) -> bool {
    let p = pilha();
    let foi = !p.todas.is_empty() && p.recebe(pacote, false, agora());
    if foi { tarefas::mudou(); }
    foi
}

pub fn cuida() {
    if !na_hora() || !ligadas() || CUIDANDO.swap(true, Relaxed) { return; }
    let agora = agora();
    PROXIMA.store(agora + 1, Relaxed);
    pilha().anda(agora);
    CUIDANDO.store(false, Relaxed);
}
