// Controlador USB 3 (xHCI), o de todo computador de 2013 para ca, que tambem cuida dos aparelhos
// USB 1 e 2. Sem interrupcoes: a cada batida do timer o kernel olha se ele respondeu algo.
// Aqui e so a conversa com o controlador; quem sabe o que sao os aparelhos e `usb`.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::{fence, AtomicBool, Ordering::{Relaxed, SeqCst}};

use super::interrupcoes::{agora, ate, sem_interrupcoes};
use super::memoria::{self, QUADRO};
use super::pci::{self, Placa};
use super::tarefas::{self, Espera};
use super::paginas;
use super::usb::Entrada;

/// Quanto cabe em uma transferencia grande
pub const GRANDE: usize = 64 * 1024;
/// Quanto cabe em um pedido ao aparelho
pub const PEDIDO: usize = 2048;
const RECADOS: u64 = PEDIDO as u64; // no mesmo quadro dos pedidos, para as ordens do pendrive

// Registradores de operacao
const ORDEM: u64 = 0x00;
const ESTADO: u64 = 0x04;
const ANEL_DE_ORDENS: u64 = 0x18;
const CONTEXTOS: u64 = 0x30;
const VAGAS: u64 = 0x38;
const PORTAS: u64 = 0x400;

const ANDA: u32 = 1;
const RECOMECA: u32 = 2;
const PARADO: u32 = 1;
const AINDA_NAO: u32 = 1 << 11;

// Registrador de cada porta
pub const LIGADO: u32 = 1;
const HABILITADA: u32 = 1 << 1;
const REINICIA: u32 = 1 << 4;
const COM_FORCA: u32 = 1 << 9;
pub const TROCOU: u32 = 1 << 17;
const REINICIA_QUENTE: u32 = 1 << 31;
// Avisos de mudanca: escrever 1 apaga
const MUDANCAS: u32 = 0x7F << 17;
// O que da para escrever de volta sem mudar nada
const MANTEM: u32 = 0x0E00_C200;

// Tipos de mensagem
const NORMAL: u32 = 1;
const PREPARA: u32 = 2;
const DADOS: u32 = 3;
const FECHA: u32 = 4;
const VOLTA: u32 = 6;
const ABRE_VAGA: u32 = 9;
const FECHA_VAGA: u32 = 10;
const DA_ENDERECO: u32 = 11;
const CONFIGURA: u32 = 12;
const AVALIA: u32 = 13;
const DESTRAVA: u32 = 14;
const REPOE: u32 = 16;
const TRANSFERIU: u32 = 32;
const OBEDECEU: u32 = 33;
const PORTA_MUDOU: u32 = 34;

const AVISA: u32 = 1 << 5;
const JUNTO: u32 = 1 << 6;
const ENTRA: u32 = 1 << 16;

// Respostas
const CERTO: u8 = 1;
const TRAVOU: u8 = 6;
const CURTO: u8 = 13;

const POR_ANEL: usize = QUADRO as usize / 16;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Erro {
    /// O aparelho recusou
    Recusou,
    Falhou,
    /// Nao respondeu: nao da mais para usar
    Sumiu,
}

/// Algo mudou em uma porta ou em um hub, e o terminal tem que olhar
pub static MUDOU: AtomicBool = AtomicBool::new(false);

unsafe fn le32(a: u64) -> u32 { (a as *const u32).read_volatile() }
unsafe fn poe32(a: u64, v: u32) { (a as *mut u32).write_volatile(v) }
// Em duas metades: nem todo controlador aceita 64 bits de uma vez
unsafe fn poe64(a: u64, v: u64) {
    poe32(a, v as u32);
    poe32(a + 4, (v >> 32) as u32);
}

/// Memoria que o controlador usa, zerada
pub fn quadros(n: usize) -> Option<u64> {
    let q = memoria::pega(n)?;
    unsafe { (q as *mut u8).write_bytes(0, n * QUADRO as usize); }
    Some(q)
}

/// 64 KB que nao cruzam um multiplo de 64 KB, como o controlador exige
pub fn quadros_grandes() -> Option<u64> {
    const N: usize = GRANDE / QUADRO as usize;
    let q = memoria::pega(2 * N - 1)?;
    let a = q.next_multiple_of(GRANDE as u64);
    let antes = ((a - q) / QUADRO) as usize;
    if antes > 0 { memoria::devolve(q, antes); }
    if antes < N - 1 { memoria::devolve(a + GRANDE as u64, N - 1 - antes); }
    Some(a)
}

// Fila em circulo de mensagens para o controlador. O bit de ciclo diz ate onde ele pode ler.
struct Anel { base: u64, i: usize, ciclo: u32 }

impl Anel {
    fn novo() -> Option<Anel> { Some(Anel { base: quadros(1)?, i: 0, ciclo: 1 }) }

    unsafe fn escreve(&self, a: u64, b: u32, c: u32) {
        let m = self.base + self.i as u64 * 16;
        poe64(m, a);
        poe32(m + 8, b);
        fence(SeqCst);
        poe32(m + 12, c | self.ciclo);
        fence(SeqCst);
    }

    unsafe fn poe(&mut self, a: u64, b: u32, c: u32) -> u64 {
        let aqui = self.base + self.i as u64 * 16;
        self.escreve(a, b, c);
        self.i += 1;
        if self.i == POR_ANEL - 1 {
            // Volta ao comeco, e troca o ciclo
            self.escreve(self.base, 0, VOLTA << 10 | 2);
            (self.i, self.ciclo) = (0, self.ciclo ^ 1);
        }
        aqui
    }

    fn proxima(&self) -> u64 { self.base + self.i as u64 * 16 | self.ciclo as u64 }
}

/// Um canal de um aparelho
#[derive(Clone, Copy)]
pub struct Canal {
    /// Como o aparelho chama: numero, e bit 7 se for de entrada
    pub endereco: u8,
    /// 2 = dados grandes, 3 = avisos
    pub tipo: u8,
    pub pacote: u16,
    pub intervalo: u8,
    pub rajada: u8,
}
impl Canal {
    fn entra(&self) -> bool { self.endereco & 0x80 != 0 }
    pub fn indice(&self) -> u8 { (self.endereco & 15) * 2 + self.entra() as u8 }
}

// `avisos`: onde o aparelho escreve quando tem algo a dizer, e o tamanho
struct Ponta { indice: u8, endereco: u8, anel: Anel, resposta: Option<(u8, u32)>, avisos: Option<(u64, u32)>,
    /// Quem entende os avisos: ninguem, em um hub
    leva: Option<Entrada>, ouve: bool, parada: bool,
    /// So nos canais de um adaptador de rede
    pacotes: Option<Pacotes> }

/// Quantos pacotes podem esperar em cada canal de rede, e o lugar de cada um. Um lugar nao cruza 64 KB.
const LUGARES: usize = 64;
pub const LUGAR: usize = 2048;

// Os lugares andam em circulo. Na entrada, `prontos` sao os que chegaram e ninguem leu; na saida, os que ainda vao sair.
struct Pacotes { onde: u64, entra: bool, proximo: usize, prontos: usize, tam: [u16; LUGARES] }

impl Pacotes {
    fn novo(entra: bool) -> Option<Self> { Some(Pacotes { onde: quadros(LUGARES * LUGAR / QUADRO as usize)?, entra, proximo: 0, prontos: 0, tam: [0; LUGARES] }) }
    fn lugar(&self, i: usize) -> u64 { self.onde + (i * LUGAR) as u64 }
}

struct Vaga {
    contexto: u64,
    pedidos: u64,
    grande: u64,
    pontas: Vec<Ponta>,
    /// Um canal de avisos parou por erro, ou o aparelho deixou de responder
    parado: bool,
}

struct Controle {
    operacao: u64,
    avisos: u64, // os registradores da fila de respostas
    campainhas: u64,
    portas: u8,
    ctx: u64, // tamanho de cada contexto
    contextos: u64,
    entrada: u64, // contexto que o kernel preenche para pedir mudancas
    ordens: Anel,
    esperada: u64,
    resposta: Option<(u8, u8)>,
    eventos: Anel,
    vagas: Vec<Option<Box<Vaga>>>,
    morto: bool,
}

// Usada pelo terminal e pela interrupcao do timer: so por `com`, que desliga as interrupcoes
static mut CONTROLES: Vec<Controle> = Vec::new();

fn com<R>(c: usize, f: impl FnOnce(&mut Controle) -> R) -> R {
    sem_interrupcoes(|| unsafe { f(&mut (&mut *addr_of_mut!(CONTROLES))[c]) })
}

fn vaga<R>(c: usize, v: u8, f: impl FnOnce(&mut Controle, &mut Vaga) -> R) -> Result<R, Erro> {
    com(c, |x| {
        let mut dela = x.vagas.get_mut(v as usize).and_then(Option::take).ok_or(Erro::Sumiu)?;
        let r = f(x, &mut dela);
        x.vagas[v as usize] = Some(dela);
        Ok(r)
    })
}

/// Olha o que os controladores responderam. Nao usa o monte: e chamada pelo timer.
pub fn atende() {
    sem_interrupcoes(|| for x in unsafe { (*addr_of_mut!(CONTROLES)).iter_mut() } { x.atende(); });
}

/// Espera algo que depende das respostas dos controladores
fn espera<T>(ms: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    ate(ms, || { atende(); f() })
}

pub fn dorme(ms: u64) { tarefas::cede(Espera::Ate(agora() + ms)); }

impl Controle {
    fn toca(&self, vaga: u8, indice: u8) { unsafe { poe32(self.campainhas + vaga as u64 * 4, indice as u32); } }

    fn porta(&self, p: u8) -> u64 { self.operacao + PORTAS + (p as u64 - 1) * 16 }

    fn atende(&mut self) {
        if self.morto { return; }
        let mut veio = false;
        // Com limite, para um controlador com defeito nao prender o kernel
        for _ in 0..POR_ANEL {
            let m = self.eventos.base + self.eventos.i as u64 * 16;
            let c = unsafe { le32(m + 12) };
            if c & 1 != self.eventos.ciclo { break; }
            fence(SeqCst);
            let (a, b) = unsafe { ((m as *const u64).read_volatile(), le32(m + 8)) };
            let (codigo, v) = ((b >> 24) as u8, (c >> 24) as u8);
            match c >> 10 & 63 {
                TRANSFERIU => self.transferiu(v, (c >> 16 & 31) as u8, codigo, b & 0xFF_FFFF),
                OBEDECEU => if a == self.esperada { self.resposta = Some((codigo, v)); },
                PORTA_MUDOU => MUDOU.store(true, Relaxed),
                _ => {}
            }
            veio = true;
            self.eventos.i += 1;
            if self.eventos.i == POR_ANEL { (self.eventos.i, self.eventos.ciclo) = (0, self.eventos.ciclo ^ 1); }
        }
        // Ate onde ja lemos; o bit 3 apaga o aviso
        if veio { unsafe { poe64(self.avisos + 0x18, self.eventos.base + self.eventos.i as u64 * 16 | 8); } }
    }

    fn transferiu(&mut self, v: u8, indice: u8, codigo: u8, sobrou: u32) {
        let campainha = self.campainhas + v as u64 * 4;
        let Some(dela) = self.vagas.get_mut(v as usize).and_then(Option::as_mut) else { return };
        let Some(p) = dela.pontas.iter_mut().find(|p| p.indice == indice) else { return };
        if let Some(q) = &mut p.pacotes {
            if !matches!(codigo, CERTO | CURTO) {
                (dela.parado, p.parada) = (true, true);
                MUDOU.store(true, Relaxed);
            } else if q.entra {
                q.tam[(q.proximo + q.prontos) % LUGARES] = (LUGAR as u32).saturating_sub(sobrou) as u16;
                q.prontos = (q.prontos + 1).min(LUGARES);
            } else { q.prontos = q.prontos.saturating_sub(1); }
            return;
        }
        let Some((onde, tam)) = p.avisos else { p.resposta = Some((codigo, sobrou)); return };
        if !matches!(codigo, CERTO | CURTO) {
            (dela.parado, p.parada) = (true, true);
            MUDOU.store(true, Relaxed);
            return;
        }
        let n = tam.saturating_sub(sobrou) as usize;
        let dados = unsafe { core::slice::from_raw_parts(onde as *const u8, n) };
        match &mut p.leva {
            Some(e) => e.chegou(dados),
            // Foi um hub
            None => MUDOU.store(true, Relaxed),
        }
        unsafe {
            p.anel.poe(onde, tam, NORMAL << 10 | AVISA);
            poe32(campainha, indice as u32);
        }
    }
}

// O controlador parou de responder
fn perde(c: usize) {
    com(c, |x| x.morto = true);
    MUDOU.store(true, Relaxed);
}

/// Uma ordem ao controlador. Devolve a vaga de que ele falou.
fn ordem(c: usize, a: u64, resto: u32) -> Result<u8, Erro> {
    let vivo = com(c, |x| {
        if x.morto { return false; }
        x.resposta = None;
        x.esperada = unsafe { x.ordens.poe(a, 0, resto) };
        x.toca(0, 0);
        true
    });
    if !vivo { return Err(Erro::Sumiu); }
    match espera(5000, || com(c, |x| x.resposta.take())) {
        Some((CERTO, v)) => Ok(v),
        Some(_) => Err(Erro::Falhou),
        None => {
            perde(c);
            Err(Erro::Sumiu)
        }
    }
}

fn para_a_vaga(v: u8, tipo: u32) -> u32 { (v as u32) << 24 | tipo << 10 }

unsafe fn liga(placa: Placa) -> Option<Controle> {
    let base = placa.area(0)?;
    placa.acorda();
    paginas::garante(base, QUADRO);
    let (tam, versao) = (le32(base) & 0xFF, le32(base) >> 16);
    if versao == 0xFFFF { return None; }
    let (partes, partes2, jeito) = (le32(base + 4), le32(base + 8), le32(base + 0x10));
    let operacao = base + tam as u64;
    let campainhas = base + (le32(base + 0x14) & !3) as u64;
    let execucao = base + (le32(base + 0x18) & !31) as u64;
    let (n_vagas, portas) = (partes & 0xFF, (partes >> 24) as u8);
    paginas::garante(operacao, PORTAS + portas as u64 * 16);
    paginas::garante(campainhas, 256 * 4);
    paginas::garante(execucao, 0x40);

    // Tira o controlador da placa-mae, que as vezes o usa para imitar um teclado antigo
    let mut e = base + (jeito >> 16) as u64 * 4;
    for _ in 0..64 {
        if e == base { break; }
        paginas::garante(e, 8);
        let v = le32(e);
        if v as u8 == 1 {
            poe32(e, v | 1 << 24);
            espera(1000, || (le32(e) & 1 << 16 == 0).then_some(()));
            poe32(e, le32(e) & !(1 << 16) | 1 << 24);
            // Sem avisos para ela, e apaga os que estiverem pendentes
            poe32(e + 4, le32(e + 4) & 0x0E_1FEE | 0xE000_0000);
        }
        let passo = (v >> 8 & 0xFF) as u64 * 4;
        if passo == 0 { break; }
        e += passo;
    }

    let quieto = |bit: u32, valor: u32, ms| espera(ms, || (le32(operacao + ESTADO) & bit == valor).then_some(()));
    poe32(operacao + ORDEM, le32(operacao + ORDEM) & !(ANDA | 0xC));
    quieto(PARADO, PARADO, 100)?;
    poe32(operacao + ORDEM, RECOMECA);
    // Alguns travam se alguem ler logo depois
    dorme(2);
    espera(1000, || (le32(operacao + ORDEM) & RECOMECA == 0).then_some(()))?;
    quieto(AINDA_NAO, 0, 1000)?;

    let contextos = quadros(1)?;
    let emprestados = (partes2 >> 21 & 31) << 5 | partes2 >> 27;
    if emprestados > 0 {
        let lista = quadros((emprestados as usize * 8).div_ceil(QUADRO as usize))?;
        // So com paginas do tamanho das do kernel, que e o que todos usam
        if le32(operacao + 8) & 1 == 0 { return None; }
        for i in 0..emprestados as u64 { ((lista + i * 8) as *mut u64).write_volatile(quadros(1)?); }
        (contextos as *mut u64).write_volatile(lista);
    }
    let (ordens, eventos, tabela, entrada) = (Anel::novo()?, Anel::novo()?, quadros(1)?, quadros(1)?);
    // Os que so entendem 32 bits; a memoria vem da parte baixa primeiro
    if jeito & 1 == 0 && entrada >> 32 != 0 { return None; }
    (tabela as *mut u64).write_volatile(eventos.base);
    poe32(tabela + 8, POR_ANEL as u32);

    poe32(operacao + VAGAS, n_vagas);
    poe64(operacao + CONTEXTOS, contextos);
    poe64(operacao + ANEL_DE_ORDENS, ordens.proxima());
    let avisos = execucao + 0x20;
    poe32(avisos + 8, 1);
    poe64(avisos + 0x18, eventos.base);
    poe64(avisos + 0x10, tabela);
    poe32(operacao + ORDEM, ANDA);
    quieto(PARADO, 0, 100)?;

    let mut vagas = Vec::new();
    vagas.resize_with(n_vagas as usize + 1, || None);
    let x = Controle {
        operacao, avisos, campainhas, portas, ctx: if jeito & 4 != 0 { 64 } else { 32 }, contextos, entrada,
        ordens, esperada: 0, resposta: None, eventos, vagas, morto: false,
    };
    for p in 1..=portas {
        let v = le32(x.porta(p));
        if v & COM_FORCA == 0 { poe32(x.porta(p), v & MANTEM | COM_FORCA); }
    }
    Some(x)
}

/// Liga todos os controladores. Devolve, de cada um, a placa e se deu certo.
pub fn instala() -> Vec<(Placa, bool)> {
    let placas: Vec<Placa> = pci::placas().filter(Placa::e_xhci).collect();
    placas.into_iter().map(|p| {
        let x = unsafe { liga(p) };
        let certo = x.is_some();
        if let Some(x) = x {
            let mut todos = sem_interrupcoes(|| core::mem::take(unsafe { &mut *addr_of_mut!(CONTROLES) }));
            todos.push(x);
            sem_interrupcoes(|| unsafe { *addr_of_mut!(CONTROLES) = todos });
        }
        (p, certo)
    }).collect()
}

/// Quantas portas tem cada controlador que ainda responde
pub fn portas() -> Vec<(usize, u8)> {
    let n = unsafe { (*addr_of_mut!(CONTROLES)).len() };
    (0..n).filter_map(|c| com(c, |x| (!x.morto).then_some((c, x.portas)))).collect()
}

fn porta(c: usize, p: u8) -> u32 { com(c, |x| unsafe { le32(x.porta(p)) }) }

fn muda_porta(c: usize, p: u8, bits: u32) {
    com(c, |x| unsafe { poe32(x.porta(p), le32(x.porta(p)) & MANTEM | bits) });
}

/// Como esta a porta, e apaga os avisos dela
pub fn ve_porta(c: usize, p: u8) -> u32 {
    let v = porta(c, p);
    if v == u32::MAX {
        // A placa saiu do barramento
        perde(c);
        return 0;
    }
    if v & MUDANCAS != 0 { muda_porta(c, p, v & MUDANCAS); }
    v
}

/// Prepara o aparelho da porta para conversar, e devolve a velocidade dele. `de_novo` se ja falhou.
pub fn acorda_porta(c: usize, p: u8, de_novo: bool) -> Option<u8> {
    let velocidade = |v: u32| (v >> 10 & 15) as u8;
    let v = porta(c, p);
    if v & LIGADO == 0 { return None; }
    // Os USB 3 ligam sozinhos
    let usb3 = velocidade(v) >= 4;
    if !usb3 || v & HABILITADA == 0 || de_novo {
        muda_porta(c, p, if usb3 { REINICIA_QUENTE } else { REINICIA });
        let pronta = |v: u32| v & (REINICIA | REINICIA_QUENTE) == 0 && v & 0x28_0000 != 0;
        espera(800, || Some(porta(c, p)).filter(|&v| pronta(v)))?;
        dorme(20);
    }
    let v = ve_porta(c, p);
    (v & LIGADO != 0 && v & HABILITADA != 0).then(|| velocidade(v))
}

/// Onde um aparelho esta ligado
#[derive(Clone, Copy, PartialEq)]
pub struct Lugar {
    pub controle: usize,
    /// A porta do computador, e o caminho pelos hubs ate o aparelho
    pub raiz: u8,
    pub rota: u32,
    pub nivel: u8,
    /// Vaga do hub em que ele esta, ou zero, e a porta
    pub hub: u8,
    pub porta: u8,
}

pub const LENTA: u8 = 2;
pub const RAPIDA: u8 = 3;
pub const SUPER: u8 = 4;

/// Da uma vaga e um endereco ao aparelho que acabou de acordar. `tradutor`: o hub USB 2, e a porta
/// dele, por onde passa um aparelho USB 1.
pub fn abre(l: &Lugar, velocidade: u8, tradutor: Option<(u8, u8)>) -> Result<u8, Erro> {
    let c = l.controle;
    let v = ordem(c, 0, ABRE_VAGA << 10)?;
    let nova = || {
        let (contexto, pedidos, anel) = (quadros(1)?, quadros(1)?, Anel::novo()?);
        Some(Box::new(Vaga { contexto, pedidos, grande: 0, parado: false,
            pontas: alloc::vec![Ponta { indice: 1, endereco: 0, anel, resposta: None, avisos: None, leva: None, ouve: false, parada: false, pacotes: None }] }))
    };
    let Some(nova) = nova() else { let _ = ordem(c, 0, para_a_vaga(v, FECHA_VAGA)); return Err(Erro::Falhou) };
    let entrada = com(c, |x| unsafe {
        let (e, t) = (x.entrada, x.ctx);
        (e as *mut u8).write_bytes(0, QUADRO as usize);
        poe32(e + 4, 3); // vale o contexto da vaga e o do canal de pedidos
        poe32(e + t, l.rota | (velocidade as u32) << 20 | 1 << 27);
        poe32(e + t + 4, (l.raiz as u32) << 16);
        if let Some((hub, porta)) = tradutor { poe32(e + t + 8, hub as u32 | (porta as u32) << 8); }
        let pacote = match velocidade { LENTA | 1 => 8, RAPIDA => 64, _ => 512 };
        poe32(e + 2 * t + 4, 3 << 1 | 4 << 3 | pacote << 16);
        poe64(e + 2 * t + 8, nova.pontas[0].anel.proxima());
        poe32(e + 2 * t + 16, 8);
        ((x.contextos + v as u64 * 8) as *mut u64).write_volatile(nova.contexto);
        x.vagas[v as usize] = Some(nova);
        e
    });
    if let Err(e) = ordem(c, entrada, para_a_vaga(v, DA_ENDERECO)) { fecha(c, v); return Err(e); }
    dorme(10);
    Ok(v)
}

/// O aparelho saiu: devolve a vaga e a memoria dela
pub fn fecha(c: usize, v: u8) {
    let certo = ordem(c, 0, para_a_vaga(v, FECHA_VAGA)).is_ok();
    let Some(mut dela) = com(c, |x| x.vagas[v as usize].take()) else { return };
    sem_interrupcoes(|| for e in dela.pontas.iter_mut().filter_map(|p| p.leva.as_mut()) { e.solta_tudo(); });
    // Se o controlador nao confirmou, ele ainda pode escrever nela: melhor perder essa memoria
    if !certo { return; }
    com(c, |x| unsafe { ((x.contextos + v as u64 * 8) as *mut u64).write_volatile(0) });
    for q in [dela.contexto, dela.pedidos] { memoria::devolve(q, 1); }
    if dela.grande != 0 { memoria::devolve(dela.grande, GRANDE / QUADRO as usize); }
    for p in &dela.pontas {
        memoria::devolve(p.anel.base, 1);
        if let Some((a, _)) = p.avisos { memoria::devolve(a, 1); }
        if let Some(q) = &p.pacotes { memoria::devolve(q.onde, LUGARES * LUGAR / QUADRO as usize); }
    }
}

/// Acerta o tamanho do pacote de pedidos, que os aparelhos USB 1 so dizem depois
pub fn muda_pacote(c: usize, v: u8, tam: u16) -> Result<(), Erro> {
    let entrada = com(c, |x| unsafe {
        let (e, t) = (x.entrada, x.ctx);
        (e as *mut u8).write_bytes(0, QUADRO as usize);
        poe32(e + 4, 2);
        poe32(e + 2 * t + 4, 3 << 1 | 4 << 3 | (tam as u32) << 16);
        e
    });
    ordem(c, entrada, para_a_vaga(v, AVALIA)).map(|_| ())
}

pub struct Hub { pub portas: u8, pub tempo: u8 }

/// Abre os canais do aparelho
pub fn configura(c: usize, v: u8, velocidade: u8, canais: &[Canal], hub: Option<Hub>) -> Result<(), Erro> {
    let mut pontas = Vec::new();
    for k in canais {
        let ponta = || Some(Ponta { indice: k.indice(), endereco: k.endereco, anel: Anel::novo()?, resposta: None,
            avisos: if k.tipo == 3 { Some((quadros(1)?, k.pacote.min(1024) as u32)) } else { None }, leva: None, ouve: false, parada: false, pacotes: None });
        pontas.push(ponta().ok_or(Erro::Falhou)?);
    }
    let grande = if canais.iter().any(|k| k.tipo == 2) { quadros_grandes().ok_or(Erro::Falhou)? } else { 0 };
    let entrada = vaga(c, v, |x, dela| unsafe {
        let (e, t) = (x.entrada, x.ctx);
        (e as *mut u8).write_bytes(0, QUADRO as usize);
        copy_nonoverlapping(dela.contexto as *const u8, (e + t) as *mut u8, t as usize);
        let maior = canais.iter().map(Canal::indice).max().unwrap_or(1);
        poe32(e + 4, canais.iter().fold(1, |s, k| s | 1 << k.indice()));
        let mut geral = le32(e + t) & !(31 << 27) | (maior as u32) << 27;
        if let Some(h) = &hub {
            geral |= 1 << 26;
            poe32(e + t + 4, le32(e + t + 4) & 0xFF_FFFF | (h.portas as u32) << 24);
            poe32(e + t + 8, le32(e + t + 8) & !(3 << 16) | (h.tempo as u32) << 16);
        }
        poe32(e + t, geral);
        for (k, p) in canais.iter().zip(&pontas) {
            let a = e + (k.indice() as u64 + 1) * t;
            // De quanto em quanto tempo perguntar, em potencias de 2 de 125 us
            let i = k.intervalo.max(1);
            let intervalo = if k.tipo != 3 { 0 } else if velocidade >= RAPIDA { (i - 1).min(15) } else { 3 + i.ilog2() as u8 };
            let tipo = k.tipo as u32 | if k.entra() { 4 } else { 0 };
            poe32(a, (intervalo as u32) << 16);
            poe32(a + 4, 3 << 1 | tipo << 3 | (k.rajada as u32) << 8 | (k.pacote as u32) << 16);
            poe64(a + 8, p.anel.proxima());
            let por_vez = k.pacote as u32 * (k.rajada as u32 + 1);
            poe32(a + 16, if k.tipo == 3 { por_vez << 16 | k.pacote as u32 } else { 3072 });
        }
        // Aqui ja sao da vaga, para `fecha` devolver a memoria se algo falhar
        dela.grande = grande;
        e
    })?;
    // Fora do trecho sem interrupcoes so por usar o monte: a interrupcao nao mexe na lista
    let mut todas = vaga(c, v, |_, dela| core::mem::take(&mut dela.pontas))?;
    todas.extend(pontas);
    vaga(c, v, |_, dela| dela.pontas = todas)?;
    ordem(c, entrada, para_a_vaga(v, CONFIGURA)).map(|_| ())
}

/// Comeca a receber os avisos de um canal
pub fn escuta(c: usize, v: u8, indice: u8, leva: Option<Entrada>) -> Result<(), Erro> {
    vaga(c, v, |x, dela| {
        let Some(p) = dela.pontas.iter_mut().find(|p| p.indice == indice) else { return };
        let Some((onde, tam)) = p.avisos else { return };
        (p.leva, p.ouve, p.parada) = (leva, true, false);
        unsafe { p.anel.poe(onde, tam, NORMAL << 10 | AVISA); }
        x.toca(v, indice);
    })
}

/// Se o aparelho parou por erro
pub fn parou(c: usize, v: u8) -> bool { vaga(c, v, |_, dela| dela.parado).unwrap_or(false) }

/// Poe de volta os canais de avisos que pararam
pub fn retoma(c: usize, v: u8) -> Result<(), Erro> {
    let mut algum = false;
    while let Some((indice, leva)) = vaga(c, v, |_, dela| {
        let p = dela.pontas.iter_mut().find(|p| p.ouve && p.parada)?;
        p.parada = false;
        if let Some(e) = &mut p.leva { e.solta_tudo(); }
        Some((p.indice, p.leva.take()))
    })? {
        destrava(c, v, indice)?;
        escuta(c, v, indice, leva)?;
        recomeca_pacotes(c, v, indice)?;
        algum = true;
    }
    // Nenhum canal parou: foi o aparelho que deixou de responder
    if !algum { return Err(Erro::Falhou); }
    vaga(c, v, |_, dela| dela.parado = dela.pontas.iter().any(|p| p.parada))
}

fn responde(c: usize, v: u8, indice: u8, ms: u64) -> Result<u32, Erro> {
    let r = espera(ms, || match vaga(c, v, |_, dela| dela.pontas.iter_mut().find(|p| p.indice == indice).and_then(|p| p.resposta.take())) {
        Ok(None) => None,
        r => Some(r),
    });
    match r {
        Some(Ok(Some((CERTO | CURTO, sobrou)))) => Ok(sobrou),
        Some(Ok(Some((TRAVOU, _)))) => Err(Erro::Recusou),
        Some(Ok(_)) => Err(Erro::Falhou),
        Some(Err(e)) => Err(e),
        None => {
            // O pedido ainda pode ser atendido, fora de hora: este aparelho nao serve mais
            let _ = vaga(c, v, |_, dela| dela.parado = true);
            MUDOU.store(true, Relaxed);
            Err(Erro::Sumiu)
        }
    }
}

/// Um pedido ao aparelho, no formato do USB. A resposta, se houver, vai para `para`.
pub fn pede(c: usize, v: u8, tipo: u8, qual: u8, valor: u16, indice: u16, para: &mut [u8]) -> Result<(), Erro> {
    let n = para.len().min(PEDIDO);
    let pedido = tipo as u64 | (qual as u64) << 8 | (valor as u64) << 16 | (indice as u64) << 32 | (n as u64) << 48;
    let onde = vaga(c, v, |x, dela| unsafe {
        (dela.pedidos as *mut u8).write_bytes(0, n);
        let p = &mut dela.pontas[0];
        p.resposta = None;
        p.anel.poe(pedido, 8, PREPARA << 10 | JUNTO | if n > 0 { 3 << 16 } else { 0 });
        if n > 0 { p.anel.poe(dela.pedidos, n as u32, DADOS << 10 | ENTRA); }
        p.anel.poe(0, 0, FECHA << 10 | AVISA | if n > 0 { 0 } else { ENTRA });
        x.toca(v, 1);
        dela.pedidos
    })?;
    let r = responde(c, v, 1, 2000);
    if matches!(r, Err(Erro::Recusou | Erro::Falhou)) { destrava(c, v, 1)?; }
    r?;
    unsafe { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), n); }
    Ok(())
}

/// Faz de um canal de dados um canal de pacotes de rede. Na entrada, ja comeca a receber.
pub fn abre_pacotes(c: usize, v: u8, indice: u8) -> Result<(), Erro> {
    let mut novo = Some(Pacotes::novo(indice & 1 != 0).ok_or(Erro::Falhou)?);
    vaga(c, v, |_, dela| if let Some(p) = dela.pontas.iter_mut().find(|p| p.indice == indice) { (p.pacotes, p.ouve) = (novo.take(), true); })?;
    if let Some(q) = novo { memoria::devolve(q.onde, LUGARES * LUGAR / QUADRO as usize); return Err(Erro::Falhou); }
    recomeca_pacotes(c, v, indice)
}

// Com o canal vazio: ao abrir, ou depois de `destrava`, que esquece o que havia nele
fn recomeca_pacotes(c: usize, v: u8, indice: u8) -> Result<(), Erro> {
    vaga(c, v, |x, dela| {
        let Some(Ponta { anel, pacotes: Some(q), .. }) = dela.pontas.iter_mut().find(|p| p.indice == indice) else { return };
        (q.proximo, q.prontos) = (0, 0);
        if !q.entra { return; }
        for i in 0..LUGARES { unsafe { anel.poe(q.lugar(i), LUGAR as u32, NORMAL << 10 | AVISA); } }
        x.toca(v, indice);
    })
}

/// Poe um pacote na fila de saida. Devolve false se ela estiver cheia ou parada. Nunca espera.
pub fn manda_pacote(c: usize, v: u8, indice: u8, dados: &[u8]) -> bool {
    atende();
    vaga(c, v, |x, dela| {
        let Some(Ponta { anel, parada: false, pacotes: Some(q), .. }) = dela.pontas.iter_mut().find(|p| p.indice == indice) else { return false };
        if q.prontos == LUGARES || dados.len() > LUGAR { return false; }
        let a = q.lugar(q.proximo);
        unsafe {
            copy_nonoverlapping(dados.as_ptr(), a as *mut u8, dados.len());
            anel.poe(a, dados.len() as u32, NORMAL << 10 | AVISA);
        }
        (q.proximo, q.prontos) = ((q.proximo + 1) % LUGARES, q.prontos + 1);
        x.toca(v, indice);
        true
    }).unwrap_or(false)
}

/// O proximo pacote que chegou, se houver. Nunca espera. Um maior que `para` fica cortado.
pub fn recebe_pacote(c: usize, v: u8, indice: u8, para: &mut [u8]) -> Option<usize> {
    atende();
    vaga(c, v, |x, dela| {
        let Some(Ponta { anel, parada: false, pacotes: Some(q), .. }) = dela.pontas.iter_mut().find(|p| p.indice == indice) else { return None };
        if q.prontos == 0 { return None; }
        let a = q.lugar(q.proximo);
        let n = (q.tam[q.proximo] as usize).min(para.len());
        unsafe {
            copy_nonoverlapping(a as *const u8, para.as_mut_ptr(), n);
            anel.poe(a, LUGAR as u32, NORMAL << 10 | AVISA);
        }
        (q.proximo, q.prontos) = ((q.proximo + 1) % LUGARES, q.prontos - 1);
        x.toca(v, indice);
        Some(n)
    }).ok()?
}

/// Tira um canal do estado de erro, dos dois lados
pub fn destrava(c: usize, v: u8, indice: u8) -> Result<(), Erro> {
    let canal = (indice as u32) << 16;
    // Se ele nao estava travado, o controlador recusa, e tudo bem
    if ordem(c, 0, para_a_vaga(v, DESTRAVA) | canal) == Err(Erro::Sumiu) { return Err(Erro::Sumiu); }
    let (proxima, endereco) = vaga(c, v, |_, dela| dela.pontas.iter().find(|p| p.indice == indice).map(|p| (p.anel.proxima(), p.endereco)))?.ok_or(Erro::Falhou)?;
    ordem(c, proxima, para_a_vaga(v, REPOE) | canal)?;
    if indice > 1 { pede(c, v, 2, 1, 0, endereco as u16, &mut [])?; }
    Ok(())
}

/// Manda ou recebe `n` bytes por um canal, e devolve quantos passaram
fn passa(c: usize, v: u8, indice: u8, onde: impl FnOnce(&Vaga) -> u64, n: usize, ms: u64) -> Result<usize, Erro> {
    vaga(c, v, |x, dela| {
        let a = onde(dela);
        let p = dela.pontas.iter_mut().find(|p| p.indice == indice).ok_or(Erro::Falhou)?;
        p.resposta = None;
        unsafe { p.anel.poe(a, n as u32, NORMAL << 10 | AVISA); }
        x.toca(v, indice);
        Ok(())
    })??;
    responde(c, v, indice, ms).map(|sobrou| n.saturating_sub(sobrou as usize))
}

/// Manda uma mensagem curta
pub fn manda(c: usize, v: u8, indice: u8, dados: &[u8]) -> Result<(), Erro> {
    let n = dados.len().min(PEDIDO);
    let foi = passa(c, v, indice, |dela| {
        unsafe { copy_nonoverlapping(dados.as_ptr(), (dela.pedidos + RECADOS) as *mut u8, n); }
        dela.pedidos + RECADOS
    }, n, 5000)?;
    if foi == n { Ok(()) } else { Err(Erro::Falhou) }
}

/// Manda ate `GRANDE` bytes, e devolve quantos foram
pub fn manda_muito(c: usize, v: u8, indice: u8, dados: &[u8], ms: u64) -> Result<usize, Erro> {
    let n = dados.len().min(GRANDE);
    passa(c, v, indice, |dela| {
        unsafe { copy_nonoverlapping(dados.as_ptr(), dela.grande as *mut u8, n); }
        dela.grande
    }, n, ms)
}

/// Recebe ate `GRANDE` bytes
pub fn recebe(c: usize, v: u8, indice: u8, para: &mut [u8], ms: u64) -> Result<usize, Erro> {
    let mut a = 0;
    let n = passa(c, v, indice, |dela| { a = dela.grande; a }, para.len().min(GRANDE), ms)?;
    unsafe { copy_nonoverlapping(a as *const u8, para.as_mut_ptr(), n); }
    Ok(n)
}
