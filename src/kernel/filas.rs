// O que os controladores de antes do USB 3 tem em comum: `ehci`, `ohci` e `uhci`. Eles so sabem passar dados;
// quem da um numero a cada aparelho, e lembra de quem e a vez em cada canal, e o kernel, aqui.
// Faz para `usb` o mesmo que o `xhci`.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::Ordering::Relaxed;

use super::interrupcoes::sem_interrupcoes;
use super::memoria;
use super::pci::{self, Placa};
use super::usb::Entrada;
use super::xhci::{dorme, quadros, quadros_grandes, Canal, Erro, Hub, Lugar, GRANDE, LENTA, MUDOU, PEDIDO, RAPIDA};
use super::{ehci, ohci, uhci};

/// A velocidade dos USB 1 que nao sao lentos, como o `xhci` a conta
pub const CHEIA: u8 = 1;
/// Um controlador percorre a lista de avisos inteira a cada milissegundo, ou pergunta a um aparelho a cada tantos
pub const AVISOS: u64 = 8;

/// Com quem falar
#[derive(Clone, Copy)]
pub struct Quem { pub numero: u8, pub canal: u8, pub pacote: u16, pub velocidade: u8, pub tradutor: Option<(u8, u8)> }

impl Quem { pub fn lento(&self) -> bool { self.velocidade == LENTA } }

#[derive(Clone, Copy, PartialEq)]
pub enum Tipo { Prepara, Vai, Vem }

pub struct Pedaco { pub tipo: Tipo, pub dados: u64, pub tam: usize }

pub enum Saude { Bem, PortaMudou, Quebrou }

/// O que cada controlador faz do jeito dele. As funcoes com `q` cuidam de um canal de avisos, em um quadro so dele:
/// o que o aparelho escreve fica em `DADOS`, e o comeco e do controlador. Nelas, `vez` e so para devolver depois.
pub trait Motor: Sync {
    fn portas(&self) -> u8;
    /// Quanto cabe em um pedaco
    fn por_pedaco(&self) -> usize;
    /// Chamada pelo timer
    fn saude(&self) -> Saude;
    /// Como esta a porta, com as marcas do `xhci`, e apaga os avisos dela
    fn ve_porta(&self, p: u8) -> u32;
    fn acorda_porta(&self, p: u8) -> Option<u8>;
    /// Uma conversa inteira: quantos bytes passaram, e de quem e a proxima vez. No canal zero e um pedido, e o ultimo
    /// pedaco acontece mesmo se vierem menos dados. None se o controlador nao obedecer mais.
    fn conversa(&self, quem: &Quem, vez: u32, pedacos: &[Pedaco], ms: u64) -> Option<Result<(usize, u32), Erro>>;
    unsafe fn apresenta(&self, q: u64, quem: &Quem);
    unsafe fn pergunta(&self, q: u64, quem: &Quem, tam: u32, vez: u32);
    /// None se ainda nao respondeu; Some(None) se parou por erro
    unsafe fn respondeu(&self, q: u64, tam: u32) -> Option<Option<(usize, u32)>>;
    unsafe fn poe_aviso(&self, v: u8, q: u64);
    unsafe fn tira_aviso(&self, v: u8, q: u64);
}

/// Memoria zerada que os controladores de 32 bits alcancam
pub fn baixos(n: usize) -> Option<u64> { quadros(n).filter(|a| (a + n as u64 * memoria::QUADRO) >> 32 == 0) }

const VAGAS: usize = 128;
pub const DADOS: u64 = 0x800;

pub unsafe fn le32(a: u64) -> u32 { (a as *const u32).read_volatile() }
pub unsafe fn poe32(a: u64, v: u32) { (a as *mut u32).write_volatile(v) }

// `avisos`: o quadro do canal, e quanto o aparelho escreve
struct Ponta { indice: u8, endereco: u8, pacote: u16, vez: u32, avisos: Option<(u64, u32)>, leva: Option<Entrada>, ouve: bool, parada: bool }

struct Vaga { velocidade: u8, tradutor: Option<(u8, u8)>, pacote: u16, pontas: Vec<Ponta>, parado: bool }

impl Vaga {
    fn quem(&self, numero: u8, canal: u8, pacote: u16) -> Quem { Quem { numero, canal, pacote, velocidade: self.velocidade, tradutor: self.tradutor } }
}

struct Controle {
    motor: &'static dyn Motor,
    /// O lugar dos pedidos, e o das transferencias grandes
    pedidos: u64,
    grande: u64,
    vagas: Vec<Option<Box<Vaga>>>,
    morto: bool,
}

// Usada pelo terminal e pela interrupcao do timer: so por `com`, que desliga as interrupcoes
static mut CONTROLES: Vec<Controle> = Vec::new();

fn com<R>(c: usize, f: impl FnOnce(&mut Controle) -> R) -> R { sem_interrupcoes(|| unsafe { f(&mut (&mut *addr_of_mut!(CONTROLES))[c]) }) }

fn vaga<R>(c: usize, v: u8, f: impl FnOnce(&mut Controle, &mut Vaga) -> R) -> Result<R, Erro> {
    com(c, |x| {
        if x.morto { return Err(Erro::Sumiu); }
        let mut dela = x.vagas.get_mut(v as usize).and_then(Option::take).ok_or(Erro::Sumiu)?;
        let r = f(x, &mut dela);
        x.vagas[v as usize] = Some(dela);
        Ok(r)
    })
}

/// Olha o que chegou. Nao usa o monte: e chamada pelo timer.
pub fn atende() {
    sem_interrupcoes(|| for x in unsafe { (*addr_of_mut!(CONTROLES)).iter_mut() } { unsafe { x.atende(); } });
}

impl Controle {
    unsafe fn atende(&mut self) {
        if self.morto { return; }
        match self.motor.saude() {
            Saude::Bem => {}
            Saude::PortaMudou => MUDOU.store(true, Relaxed),
            Saude::Quebrou => {
                self.morto = true;
                MUDOU.store(true, Relaxed);
                return;
            }
        }
        for (v, dela) in self.vagas.iter_mut().enumerate() {
            let Some(dela) = dela else { continue };
            for i in 0..dela.pontas.len() {
                let quem = dela.quem(v as u8, dela.pontas[i].endereco & 15, dela.pontas[i].pacote);
                let p = &mut dela.pontas[i];
                let (Some((q, tam)), true, false) = (p.avisos, p.ouve, p.parada) else { continue };
                match self.motor.respondeu(q, tam) {
                    None => {}
                    Some(None) => {
                        (dela.parado, p.parada) = (true, true);
                        MUDOU.store(true, Relaxed);
                    }
                    Some(Some((n, vez))) => {
                        match &mut p.leva {
                            Some(e) => e.chegou(core::slice::from_raw_parts((q + DADOS) as *const u8, n)),
                            // Foi um hub
                            None => MUDOU.store(true, Relaxed),
                        }
                        self.motor.pergunta(q, &quem, tam, vez);
                    }
                }
            }
        }
    }
}

/// Liga todos os controladores. Devolve, de cada um, a placa e se deu certo.
pub fn instala() -> Vec<(Placa, bool)> {
    let tipos: [(u8, unsafe fn(&Placa) -> Option<&'static dyn Motor>); 3] = [(ehci::JEITO, ehci::liga), (ohci::JEITO, ohci::liga), (uhci::JEITO, uhci::liga)];
    let mut feitos = Vec::new();
    // O USB 2 vem antes, porque entrega aos vizinhos os aparelhos USB 1
    for (jeito, liga) in tipos {
        let placas: Vec<Placa> = pci::placas().filter(|p| p.e_usb(jeito)).collect();
        for p in placas {
            let x = (|| {
                let (pedidos, grande) = (baixos(1)?, quadros_grandes().filter(|a| a >> 32 == 0)?);
                let mut vagas = Vec::new();
                vagas.resize_with(VAGAS, || None);
                Some(Controle { motor: unsafe { liga(&p) }?, pedidos, grande, vagas, morto: false })
            })();
            feitos.push((p, x.is_some()));
            let Some(x) = x else { continue };
            let mut todos = sem_interrupcoes(|| core::mem::take(unsafe { &mut *addr_of_mut!(CONTROLES) }));
            todos.push(x);
            sem_interrupcoes(|| unsafe { *addr_of_mut!(CONTROLES) = todos });
        }
    }
    feitos
}

/// Quantas portas tem cada controlador que ainda responde
pub fn portas() -> Vec<(usize, u8)> {
    let n = unsafe { (*addr_of_mut!(CONTROLES)).len() };
    (0..n).filter_map(|c| com(c, |x| (!x.morto).then_some((c, x.motor.portas())))).collect()
}

fn motor(c: usize) -> &'static dyn Motor { com(c, |x| x.motor) }

pub fn ve_porta(c: usize, p: u8) -> u32 { com(c, |x| x.motor.ve_porta(p)) }

pub fn acorda_porta(c: usize, p: u8, _de_novo: bool) -> Option<u8> {
    let velocidade = motor(c).acorda_porta(p);
    // Acordar tambem conta como mudanca
    ve_porta(c, p);
    velocidade
}

fn conversa(c: usize, quem: &Quem, vez: u32, pedacos: &[Pedaco], ms: u64) -> Result<(usize, u32), Erro> {
    if com(c, |x| x.morto) { return Err(Erro::Sumiu); }
    motor(c).conversa(quem, vez, pedacos, ms).unwrap_or_else(|| {
        com(c, |x| x.morto = true);
        MUDOU.store(true, Relaxed);
        Err(Erro::Sumiu)
    })
}

pub fn abre(l: &Lugar, velocidade: u8, tradutor: Option<(u8, u8)>) -> Result<u8, Erro> {
    let c = l.controle;
    let nova = Box::new(Vaga { velocidade, tradutor, pacote: if velocidade == RAPIDA { 64 } else { 8 }, parado: false, pontas: Vec::new() });
    let v = com(c, |x| (1..VAGAS).find(|&i| x.vagas[i].is_none())).ok_or(Erro::Falhou)? as u8;
    // Ate ganhar um numero, ele atende pelo zero
    let quem = nova.quem(0, 0, nova.pacote);
    com(c, |x| x.vagas[v as usize] = Some(nova));
    if let Err(e) = pede_a(c, &quem, 0, 5, v as u16, 0, &mut []) { fecha(c, v); return Err(e); }
    dorme(10);
    Ok(v)
}

pub fn fecha(c: usize, v: u8) {
    let Some(mut dela) = com(c, |x| x.vagas[v as usize].take()) else { return };
    let mut algum = false;
    com(c, |x| for p in &mut dela.pontas {
        if let Some(e) = &mut p.leva { e.solta_tudo(); }
        if let (true, Some((q, _))) = (p.ouve, p.avisos) { unsafe { x.motor.tira_aviso(v, q); } algum = true; }
    });
    // Ate ele passar para o proximo milissegundo
    if algum { dorme(5); }
    for (q, _) in dela.pontas.iter().filter_map(|p| p.avisos) { memoria::devolve(q, 1); }
}

pub fn muda_pacote(c: usize, v: u8, tam: u16) -> Result<(), Erro> { vaga(c, v, |_, dela| dela.pacote = tam) }

pub fn configura(c: usize, v: u8, _velocidade: u8, canais: &[Canal], _hub: Option<Hub>) -> Result<(), Erro> {
    let mut novas = Vec::new();
    for k in canais {
        let pacote = k.pacote.min(1024);
        let avisos = if k.tipo == 3 { Some((baixos(1).ok_or(Erro::Falhou)?, pacote as u32)) } else { None };
        novas.push(Ponta { indice: k.indice(), endereco: k.endereco, pacote, vez: 0, avisos, leva: None, ouve: false, parada: false });
    }
    vaga(c, v, |_, dela| core::mem::swap(&mut dela.pontas, &mut novas))
}

pub fn escuta(c: usize, v: u8, indice: u8, leva: Option<Entrada>) -> Result<(), Erro> {
    vaga(c, v, |x, dela| {
        let Some(i) = dela.pontas.iter().position(|p| p.indice == indice) else { return };
        let quem = dela.quem(v, dela.pontas[i].endereco & 15, dela.pontas[i].pacote);
        let p = &mut dela.pontas[i];
        let Some((q, tam)) = p.avisos else { return };
        let ja = core::mem::replace(&mut p.ouve, true);
        (p.leva, p.parada) = (leva, false);
        unsafe {
            if !ja { x.motor.apresenta(q, &quem); }
            x.motor.pergunta(q, &quem, tam, 0);
            if !ja { x.motor.poe_aviso(v, q); }
        }
        dela.parado = dela.pontas.iter().any(|p| p.parada);
    })
}

/// Se o aparelho parou por erro
pub fn parou(c: usize, v: u8) -> bool { vaga(c, v, |_, dela| dela.parado).unwrap_or(false) }

/// Poe de volta os canais de avisos que pararam
pub fn retoma(c: usize, v: u8) -> Result<(), Erro> {
    let mut algum = false;
    while let Some((indice, leva)) = vaga(c, v, |_, dela| {
        let p = dela.pontas.iter_mut().find(|p| p.ouve && p.parada)?;
        if let Some(e) = &mut p.leva { e.solta_tudo(); }
        Some((p.indice, p.leva.take()))
    })? {
        destrava(c, v, indice)?;
        escuta(c, v, indice, leva)?;
        algum = true;
    }
    // Nenhum canal parou: foi o aparelho que deixou de responder
    if algum { Ok(()) } else { Err(Erro::Falhou) }
}

fn pede_a(c: usize, quem: &Quem, tipo: u8, qual: u8, valor: u16, indice: u16, para: &mut [u8]) -> Result<(), Erro> {
    let n = para.len().min(PEDIDO);
    let onde = com(c, |x| x.pedidos);
    let pedido = tipo as u64 | (qual as u64) << 8 | (valor as u64) << 16 | (indice as u64) << 32 | (n as u64) << 48;
    // O pedido fica depois dos dados
    let cabeca = onde + PEDIDO as u64;
    unsafe {
        (onde as *mut u8).write_bytes(0, n);
        (cabeca as *mut u64).write_volatile(pedido);
    }
    let comeco = Pedaco { tipo: Tipo::Prepara, dados: cabeca, tam: 8 };
    // Todos os pedidos com dados sao de receber; quem fecha vai no outro sentido
    if n > 0 {
        conversa(c, quem, 0, &[comeco, Pedaco { tipo: Tipo::Vem, dados: onde, tam: n }, Pedaco { tipo: Tipo::Vai, dados: 0, tam: 0 }], 2000)?;
        unsafe { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), n); }
    } else {
        conversa(c, quem, 0, &[comeco, Pedaco { tipo: Tipo::Vem, dados: 0, tam: 0 }], 2000)?;
    }
    Ok(())
}

// O pedido ficou sem resposta: este aparelho nao serve mais
fn anota<T>(c: usize, v: u8, r: Result<T, Erro>) -> Result<T, Erro> {
    if let Err(Erro::Sumiu) = r {
        let _ = vaga(c, v, |_, dela| dela.parado = true);
        MUDOU.store(true, Relaxed);
    }
    r
}

/// Um pedido ao aparelho, no formato do USB. A resposta, se houver, vai para `para`.
pub fn pede(c: usize, v: u8, tipo: u8, qual: u8, valor: u16, indice: u16, para: &mut [u8]) -> Result<(), Erro> {
    let quem = vaga(c, v, |_, dela| dela.quem(v, 0, dela.pacote))?;
    anota(c, v, pede_a(c, &quem, tipo, qual, valor, indice, para))
}

/// Tira um canal do estado de erro, dos dois lados
pub fn destrava(c: usize, v: u8, indice: u8) -> Result<(), Erro> {
    if indice <= 1 { return Ok(()); }
    let endereco = vaga(c, v, |_, dela| dela.pontas.iter_mut().find(|p| p.indice == indice).map(|p| { p.vez = 0; p.endereco }))?.ok_or(Erro::Falhou)?;
    pede(c, v, 2, 1, 0, endereco as u16, &mut [])
}

/// Manda ou recebe `n` bytes por um canal, e devolve quantos passaram
fn passa(c: usize, v: u8, indice: u8, onde: u64, n: usize, ms: u64) -> Result<usize, Erro> {
    let (quem, vez, entra) = vaga(c, v, |_, dela| {
        let p = dela.pontas.iter().find(|p| p.indice == indice)?;
        Some((dela.quem(v, p.endereco & 15, p.pacote), p.vez, p.endereco & 0x80 != 0))
    })?.ok_or(Erro::Falhou)?;
    let mut pedacos = Vec::new();
    let cabe = motor(c).por_pedaco();
    for i in 0..n.div_ceil(cabe).max(1) {
        let feito = i * cabe;
        // Uma leitura curta para a fila ali mesmo, e o resto nao e pedido
        pedacos.push(Pedaco { tipo: if entra { Tipo::Vem } else { Tipo::Vai }, dados: onde + feito as u64, tam: (n - feito).min(cabe) });
    }
    let (passou, vez) = anota(c, v, conversa(c, &quem, vez, &pedacos, ms))?;
    vaga(c, v, |_, dela| if let Some(p) = dela.pontas.iter_mut().find(|p| p.indice == indice) { p.vez = vez; })?;
    Ok(passou)
}

/// Manda uma mensagem curta
pub fn manda(c: usize, v: u8, indice: u8, dados: &[u8]) -> Result<(), Erro> {
    let n = dados.len().min(PEDIDO);
    if manda_muito(c, v, indice, &dados[..n], 5000)? == n { Ok(()) } else { Err(Erro::Falhou) }
}

/// Manda ate `GRANDE` bytes, e devolve quantos foram
pub fn manda_muito(c: usize, v: u8, indice: u8, dados: &[u8], ms: u64) -> Result<usize, Erro> {
    let (onde, n) = (com(c, |x| x.grande), dados.len().min(GRANDE));
    unsafe { copy_nonoverlapping(dados.as_ptr(), onde as *mut u8, n); }
    passa(c, v, indice, onde, n, ms)
}

/// Recebe ate `GRANDE` bytes
pub fn recebe(c: usize, v: u8, indice: u8, para: &mut [u8], ms: u64) -> Result<usize, Erro> {
    let onde = com(c, |x| x.grande);
    let n = passa(c, v, indice, onde, para.len().min(GRANDE), ms)?;
    unsafe { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), n); }
    Ok(n)
}
