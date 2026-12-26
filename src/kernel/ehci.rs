// Controlador USB 2 (EHCI), o dos computadores de 2002 a 2012. Os aparelhos USB 1 passam por ele atras de um hub;
// direto na porta, ele os entrega ao controlador USB 1 ao lado. Faz para `usb` o mesmo que o `xhci`.
// Tem duas filas: a comum, com um pedido por vez, e a dos avisos, que ele percorre a cada milissegundo.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::{fence, Ordering::{Relaxed, SeqCst}};

use super::interrupcoes::{ate, sem_interrupcoes};
use super::memoria;
use super::pci::{self, Placa};
use super::usb::Entrada;
use super::xhci::{dorme, quadros, quadros_grandes, Canal, Erro, Hub, Lugar, GRANDE, LENTA, LIGADO, MUDOU, PEDIDO, RAPIDA, TROCOU};
use super::Registros;

/// Como o PCI chama este tipo de controlador
pub const JEITO: u8 = 0x20;

// Registradores, depois dos de apresentacao
const ORDEM: u64 = 0x00;
const ESTADO: u64 = 0x04;
const PARTE_ALTA: u64 = 0x10;
const LISTA: u64 = 0x14;
const FILA: u64 = 0x18;
const MEU: u64 = 0x40; // todas as portas comecam nele, e nao no USB 1
const PORTAS: u64 = 0x44;

const ANDA: u32 = 1;
const RECOMECA: u32 = 2;
const COM_LISTA: u32 = 1 << 4;
const COM_FILA: u32 = 1 << 5;
const PORTA_MUDOU: u32 = 1 << 2;
const QUEBROU: u32 = 1 << 4;
const PARADO: u32 = 1 << 12;
const FILA_ANDA: u32 = 1 << 15;

// Cada porta
const TEM: u32 = 1;
const HABILITADA: u32 = 1 << 2;
const REINICIA: u32 = 1 << 8;
const COM_FORCA: u32 = 1 << 12;
const DO_VIZINHO: u32 = 1 << 13;
const AVISOS_DA_PORTA: u32 = 0x2A; // escrever 1 apaga

// Um pedaco de conversa
const FIM: u32 = 1;
const E_FILA: u32 = 2;
const ATIVO: u32 = 0x80;
const TRAVOU: u32 = 0x40;
const ERROS: u32 = 0x38; // memoria, barulho, sem resposta
const TRES_VEZES: u32 = 3 << 10;
const VEZ: u32 = 1 << 31;
const VAI: u32 = 0;
const VEM: u32 = 1 << 8;
const PREPARA: u32 = 2 << 8;

const VAGAS: usize = 128;
const POR_PEDACO: usize = 16 * 1024;

unsafe fn le32(a: u64) -> u32 { (a as *const u32).read_volatile() }
unsafe fn poe32(a: u64, v: u32) { (a as *mut u32).write_volatile(v) }

// `avisos`: um quadro com a fila, o pedaco e o que o aparelho escreve, e o tamanho
struct Ponta { indice: u8, endereco: u8, pacote: u16, vez: u32, avisos: Option<(u64, u32)>, leva: Option<Entrada>, ouve: bool, parada: bool }
// Onde fica cada coisa nesse quadro
const PEDACO: u64 = 0x80;
const DADOS: u64 = 0x800;

struct Vaga { velocidade: u8, tradutor: Option<(u8, u8)>, pacote: u16, pontas: Vec<Ponta>, parado: bool }

struct Controle {
    r: Registros,
    portas: u8,
    lista: u64,
    /// A fila comum e os pedacos dela, o lugar dos pedidos, e o das transferencias grandes
    obra: u64,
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

fn ponta<R>(c: usize, v: u8, indice: u8, f: impl FnOnce(&mut Ponta) -> R) -> Result<R, Erro> {
    vaga(c, v, |_, dela| dela.pontas.iter_mut().find(|p| p.indice == indice).map(f))?.ok_or(Erro::Falhou)
}

/// Olha o que chegou. Nao usa o monte: e chamada pelo timer.
pub fn atende() {
    sem_interrupcoes(|| for x in unsafe { (*addr_of_mut!(CONTROLES)).iter_mut() } { unsafe { x.atende(); } });
}

impl Controle {
    unsafe fn atende(&mut self) {
        if self.morto { return; }
        let estado = self.r.le(ESTADO);
        if estado == u32::MAX || estado & QUEBROU != 0 {
            self.morto = true;
            MUDOU.store(true, Relaxed);
            return;
        }
        if estado & PORTA_MUDOU != 0 {
            self.r.poe(ESTADO, PORTA_MUDOU);
            MUDOU.store(true, Relaxed);
        }
        for dela in self.vagas.iter_mut().flatten() {
            for p in dela.pontas.iter_mut().filter(|p| p.ouve && !p.parada) {
                let Some((q, tam)) = p.avisos else { continue };
                let ficha = le32(q + PEDACO + 8);
                if ficha & ATIVO != 0 { continue; }
                fence(SeqCst);
                if ficha & TRAVOU != 0 {
                    (dela.parado, p.parada) = (true, true);
                    MUDOU.store(true, Relaxed);
                    continue;
                }
                let n = tam.saturating_sub(ficha >> 16 & 0x7FFF) as usize;
                match &mut p.leva {
                    Some(e) => e.chegou(core::slice::from_raw_parts((q + DADOS) as *const u8, n)),
                    // Foi um hub
                    None => MUDOU.store(true, Relaxed),
                }
                pergunta(q, tam);
            }
        }
    }

    unsafe fn porta(&self, p: u8) -> u32 { self.r.le(PORTAS + (p as u64 - 1) * 4) }
    unsafe fn poe_porta(&self, p: u8, v: u32) { self.r.poe(PORTAS + (p as u64 - 1) * 4, v); }
}

// Arma de novo o pedaco dos avisos. A fila esta parada, entao o controlador nao mexe nela.
unsafe fn pergunta(q: u64, tam: u32) {
    escreve_pedaco(q + PEDACO, FIM, FIM, ATIVO | TRES_VEZES | VEM | tam << 16, q + DADOS);
    fence(SeqCst);
    poe32(q + 16, (q + PEDACO) as u32);
}

unsafe fn escreve_pedaco(onde: u64, proximo: u32, se_curto: u32, ficha: u32, dados: u64) {
    poe32(onde, proximo);
    poe32(onde + 4, se_curto);
    for i in 0..5u64 {
        poe32(onde + 12 + i * 4, if i == 0 { dados as u32 } else { (dados as u32 & !0xFFF) + i as u32 * 4096 });
        poe32(onde + 32 + i * 4, 0); // a parte alta, nos de 64 bits
    }
    poe32(onde + 8, ficha);
}

/// As duas palavras que dizem com quem a fila fala, e como
fn com_quem(numero: u8, dela: &Vaga, canal: u8, pacote: u16) -> [u32; 2] {
    let ritmo = match dela.velocidade { RAPIDA => 2, LENTA => 1, _ => 0 };
    let de_pedidos = canal == 0 && ritmo != 2;
    // Nos pedidos quem diz a vez e cada pedaco
    let jeito = numero as u32 | (canal as u32) << 8 | ritmo << 12 | ((canal == 0) as u32) << 14 | (pacote as u32) << 16 | (de_pedidos as u32) << 27;
    let (hub, porta) = dela.tradutor.unwrap_or((0, 0));
    [jeito, (hub as u32) << 16 | (porta as u32) << 23 | 1 << 30]
}

struct Pedaco { tipo: u32, dados: u64, tam: usize }

/// Uma conversa inteira na fila comum. Devolve quantos bytes passaram, e de quem e a proxima vez.
fn conversa(c: usize, quem: [u32; 2], vez: u32, pedacos: &[Pedaco], ms: u64) -> Result<(usize, u32), Erro> {
    let e_pedido = quem[0] & 1 << 14 != 0;
    let (obra, ligada) = com(c, |x| (x.obra, x.r));
    if com(c, |x| x.morto) { return Err(Erro::Sumiu); }
    let onde = |i: usize| obra + 0x100 + i as u64 * 64;
    // So da para trocar a fila com ela parada
    let para = || unsafe {
        com(c, |x| x.r.poe(ORDEM, x.r.le(ORDEM) & !COM_FILA));
        ate(200, || (ligada.le(ESTADO) & FILA_ANDA == 0).then_some(())).is_some()
    };
    let desiste = || {
        com(c, |x| x.morto = true);
        MUDOU.store(true, Relaxed);
        Err(Erro::Sumiu)
    };
    if !para() { return desiste(); }
    let ultimo = pedacos.len() - 1;
    unsafe {
        for (i, p) in pedacos.iter().enumerate() {
            let proximo = if i == ultimo { FIM } else { onde(i + 1) as u32 };
            // Um pedido com menos dados pula para o fecho; uma leitura curta acaba ali
            let curto = if e_pedido && i < ultimo { onde(ultimo) as u32 } else { FIM };
            let v = if e_pedido && i > 0 { VEZ } else { 0 };
            escreve_pedaco(onde(i), proximo, curto, ATIVO | TRES_VEZES | p.tipo | (p.tam as u32) << 16 | v, p.dados);
        }
        (obra as *mut u8).write_bytes(0, 96);
        poe32(obra, obra as u32 | E_FILA);
        poe32(obra + 4, quem[0] | 1 << 15); // a primeira, e unica, da roda
        poe32(obra + 8, quem[1]);
        poe32(obra + 16, onde(0) as u32);
        poe32(obra + 20, FIM);
        poe32(obra + 24, vez);
    }
    fence(SeqCst);
    com(c, |x| unsafe { x.r.poe(FILA, obra as u32); x.r.poe(ORDEM, x.r.le(ORDEM) | COM_FILA); });

    let ficha = |i: usize| unsafe { le32(onde(i) + 8) };
    let sobrou = |i: usize| (ficha(i) >> 16 & 0x7FFF) as usize;
    // Some(true) = acabou bem
    let acabou = || {
        for i in 0..=ultimo {
            let f = ficha(i);
            if f & TRAVOU != 0 { return Some(false); }
            if f & ATIVO != 0 {
                // Em um pedido curto, os do meio ficam para tras
                if e_pedido && i < ultimo && i > 0 && ficha(ultimo) & ATIVO == 0 { continue; }
                return if com(c, |x| x.morto) { Some(false) } else { None };
            }
            if !e_pedido && sobrou(i) > 0 { return Some(true); }
        }
        Some(true)
    };
    let r = ate(ms, acabou);
    if !para() { return desiste(); }
    fence(SeqCst);
    match r {
        None => Err(Erro::Sumiu),
        Some(false) => {
            if com(c, |x| x.morto) { return Err(Erro::Sumiu); }
            let f = (0..=ultimo).map(ficha).find(|f| f & TRAVOU != 0).unwrap_or(ERROS);
            // Sem nenhum erro de comunicacao, foi o aparelho que recusou
            Err(if f & ERROS == 0 && f & TRES_VEZES != 0 { Erro::Recusou } else { Erro::Falhou })
        }
        Some(true) => {
            let passou = (0..=ultimo).filter(|&i| pedacos[i].tipo != PREPARA && ficha(i) & ATIVO == 0).map(|i| pedacos[i].tam.saturating_sub(sobrou(i))).sum();
            Ok((passou, unsafe { le32(obra + 24) } & VEZ))
        }
    }
}

unsafe fn liga(placa: &Placa) -> Option<Controle> {
    placa.acorda();
    let base = placa.area(0)?;
    let r = Registros::novos(base, 0x400);
    let (partes, jeito) = (r.le(4), r.le(8));
    if r.le(0) == u32::MAX { return None; }
    // O firmware pode ainda se achar dono dele
    let dono = (jeito >> 8) as u8;
    if dono >= 0x40 && placa.le(dono) & 0xFF == 1 {
        placa.poe(dono, placa.le(dono) | 1 << 24);
        ate(1000, || (placa.le(dono) & 1 << 16 == 0).then_some(()));
        placa.poe(dono + 4, 0);
    }
    let r = Registros(base + (r.le(0) & 0xFF) as u64);
    let desliga = || {
        // As portas voltam para o USB 1
        r.poe(MEU, 0);
        None
    };
    r.poe(ORDEM, r.le(ORDEM) & !(ANDA | COM_LISTA | COM_FILA));
    ate(100, || (r.le(ESTADO) & PARADO != 0).then_some(()));
    r.poe(ORDEM, RECOMECA);
    if ate(500, || (r.le(ORDEM) & RECOMECA == 0).then_some(())).is_none() { return desliga(); }

    let baixo = |a: Option<u64>| a.filter(|a| a >> 32 == 0);
    let (Some(lista), Some(obra), Some(pedidos), Some(grande)) = (baixo(quadros(1)), baixo(quadros(1)), baixo(quadros(1)), baixo(quadros_grandes())) else { return desliga() };
    for i in 0..1024 { poe32(lista + i * 4, FIM); }
    if jeito & 1 != 0 { r.poe(PARTE_ALTA, 0); }
    r.poe(ESTADO, 0x3F);
    r.poe(LISTA, lista as u32);
    r.poe(ORDEM, 1 << 16 | ANDA | COM_LISTA);
    r.poe(MEU, 1);
    let mut vagas = Vec::new();
    vagas.resize_with(VAGAS, || None);
    let x = Controle { r, portas: (partes & 15) as u8, lista, obra, pedidos, grande, vagas, morto: false };
    if partes & 1 << 4 != 0 { for p in 1..=x.portas { x.poe_porta(p, x.porta(p) & !AVISOS_DA_PORTA | COM_FORCA); } }
    dorme(120);
    // Os USB 1 vao logo para o vizinho, que so olha as portas uma vez
    for p in 1..=x.portas { reinicia_porta(r, p); }
    Some(x)
}

/// Acorda o que estiver na porta. False se nao houver nada, ou se for USB 1, que vai para o vizinho.
unsafe fn reinicia_porta(r: Registros, p: u8) -> bool {
    let onde = PORTAS + (p as u64 - 1) * 4;
    let poe = |tira: u32, bota: u32| r.poe(onde, r.le(onde) & !(AVISOS_DA_PORTA | tira) | bota);
    let v = r.le(onde);
    if v & TEM == 0 || v & DO_VIZINHO != 0 { return false; }
    // Os de 1,5 Mb/s se mostram antes mesmo de acordar
    if v & HABILITADA == 0 && v >> 10 & 3 == 1 { poe(0, DO_VIZINHO); return false; }
    poe(HABILITADA, REINICIA);
    dorme(50);
    poe(REINICIA, 0);
    ate(20, || (r.le(onde) & REINICIA == 0).then_some(()));
    dorme(10);
    let v = r.le(onde);
    if v & TEM != 0 && v & HABILITADA == 0 { poe(0, DO_VIZINHO); }
    v & TEM != 0 && v & HABILITADA != 0
}

/// Liga todos os controladores. Devolve, de cada um, a placa e se deu certo.
pub fn instala() -> Vec<(Placa, bool)> {
    let placas: Vec<Placa> = pci::placas().filter(|p| p.e_usb(JEITO)).collect();
    placas.into_iter().map(|p| {
        let x = unsafe { liga(&p) };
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

/// Como esta a porta, com as marcas do `xhci`, e apaga os avisos dela
pub fn ve_porta(c: usize, p: u8) -> u32 {
    com(c, |x| unsafe {
        let v = x.porta(p);
        if v & AVISOS_DA_PORTA != 0 { x.poe_porta(p, v); }
        if v & DO_VIZINHO != 0 { return 0; }
        // Ele so diz que a ligacao mudou depois de entregar a porta; o resto quem conta e o proprio bit
        (if v & TEM != 0 { LIGADO } else { 0 }) | if v & 2 != 0 { TROCOU } else { 0 }
    })
}

pub fn acorda_porta(c: usize, p: u8, _de_novo: bool) -> Option<u8> {
    let r = com(c, |x| x.r);
    let certo = unsafe { reinicia_porta(r, p) };
    ve_porta(c, p);
    certo.then_some(RAPIDA)
}

pub fn abre(l: &Lugar, velocidade: u8, tradutor: Option<(u8, u8)>) -> Result<u8, Erro> {
    let c = l.controle;
    let nova = Box::new(Vaga { velocidade, tradutor, pacote: if velocidade == RAPIDA { 64 } else { 8 }, parado: false, pontas: Vec::new() });
    let v = com(c, |x| (1..VAGAS).find(|&i| x.vagas[i].is_none())).ok_or(Erro::Falhou)? as u8;
    // Ate ganhar um numero, ele atende pelo zero
    let quem = com_quem(0, &nova, 0, nova.pacote);
    com(c, |x| x.vagas[v as usize] = Some(nova));
    let r = pede_a(c, quem, 0, 5, v as u16, 0, &mut []);
    if let Err(e) = r { fecha(c, v); return Err(e); }
    dorme(10);
    Ok(v)
}

pub fn fecha(c: usize, v: u8) {
    let Some(mut dela) = com(c, |x| x.vagas[v as usize].take()) else { return };
    let mut algum = false;
    com(c, |x| for p in &mut dela.pontas {
        if let Some(e) = &mut p.leva { e.solta_tudo(); }
        if let (true, Some((q, _))) = (p.ouve, p.avisos) { unsafe { tira_da_lista(x.lista, q); } algum = true; }
    });
    // Ate ele passar para a proxima volta
    if algum { dorme(5); }
    for (q, _) in dela.pontas.iter().filter_map(|p| p.avisos) { memoria::devolve(q, 1); }
}

// A lista tem uma entrada para cada milissegundo, e todas levam ao mesmo lugar
unsafe fn poe_na_lista(lista: u64, q: u64) {
    poe32(q, le32(lista));
    fence(SeqCst);
    for i in 0..1024 { poe32(lista + i * 4, q as u32 | E_FILA); }
}

unsafe fn tira_da_lista(lista: u64, q: u64) {
    let (eu, depois) = (q as u32 | E_FILA, le32(q));
    if le32(lista) == eu {
        for i in 0..1024 { poe32(lista + i * 4, depois); }
        return;
    }
    let mut aqui = le32(lista);
    while aqui & FIM == 0 {
        let a = (aqui & !31) as u64;
        aqui = le32(a);
        if aqui == eu { poe32(a, depois); return; }
    }
}

pub fn muda_pacote(c: usize, v: u8, tam: u16) -> Result<(), Erro> { vaga(c, v, |_, dela| dela.pacote = tam) }

pub fn configura(c: usize, v: u8, _velocidade: u8, canais: &[Canal], _hub: Option<Hub>) -> Result<(), Erro> {
    let mut novas = Vec::new();
    for k in canais {
        let pacote = k.pacote.min(1024);
        let avisos = if k.tipo == 3 { Some((quadros(1).filter(|a| a >> 32 == 0).ok_or(Erro::Falhou)?, pacote as u32)) } else { None };
        novas.push(Ponta { indice: k.indice(), endereco: k.endereco, pacote, vez: 0, avisos, leva: None, ouve: false, parada: false });
    }
    vaga(c, v, |_, dela| core::mem::swap(&mut dela.pontas, &mut novas))
}

pub fn escuta(c: usize, v: u8, indice: u8, leva: Option<Entrada>) -> Result<(), Erro> {
    vaga(c, v, |x, dela| {
        let quem = |p: &Ponta| com_quem(v, dela, p.endereco & 15, p.pacote);
        let Some(i) = dela.pontas.iter().position(|p| p.indice == indice) else { return };
        let quem = quem(&dela.pontas[i]);
        let p = &mut dela.pontas[i];
        let Some((q, tam)) = p.avisos else { return };
        let ja = core::mem::replace(&mut p.ouve, true);
        (p.leva, p.parada) = (leva, false);
        unsafe {
            if !ja {
                poe32(q + 4, quem[0]);
                // Quando perguntar em cada milissegundo e, atras de um hub, quando buscar a resposta
                poe32(q + 8, quem[1] | 1 | if quem[0] >> 12 & 3 != 2 { 0x1C00 } else { 0 });
            }
            poe32(q + 20, FIM);
            poe32(q + 24, 0);
            pergunta(q, tam);
            if !ja { poe_na_lista(x.lista, q); }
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

fn pede_a(c: usize, quem: [u32; 2], tipo: u8, qual: u8, valor: u16, indice: u16, para: &mut [u8]) -> Result<(), Erro> {
    let n = para.len().min(PEDIDO);
    let onde = com(c, |x| x.pedidos);
    let pedido = tipo as u64 | (qual as u64) << 8 | (valor as u64) << 16 | (indice as u64) << 32 | (n as u64) << 48;
    // O pedido fica depois dos dados
    let cabeca = onde + PEDIDO as u64;
    unsafe {
        (onde as *mut u8).write_bytes(0, n);
        (cabeca as *mut u64).write_volatile(pedido);
    }
    let comeco = Pedaco { tipo: PREPARA, dados: cabeca, tam: 8 };
    // Todos os pedidos com dados sao de receber; quem fecha vai no outro sentido
    if n > 0 {
        conversa(c, quem, 0, &[comeco, Pedaco { tipo: VEM, dados: onde, tam: n }, Pedaco { tipo: VAI, dados: 0, tam: 0 }], 2000)?;
        unsafe { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), n); }
    } else {
        conversa(c, quem, 0, &[comeco, Pedaco { tipo: VEM, dados: 0, tam: 0 }], 2000)?;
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
    let quem = vaga(c, v, |_, dela| com_quem(v, dela, 0, dela.pacote))?;
    anota(c, v, pede_a(c, quem, tipo, qual, valor, indice, para))
}

/// Tira um canal do estado de erro, dos dois lados
pub fn destrava(c: usize, v: u8, indice: u8) -> Result<(), Erro> {
    if indice <= 1 { return Ok(()); }
    let endereco = ponta(c, v, indice, |p| { p.vez = 0; p.endereco })?;
    pede(c, v, 2, 1, 0, endereco as u16, &mut [])
}

/// Manda ou recebe `n` bytes por um canal, e devolve quantos passaram
fn passa(c: usize, v: u8, indice: u8, onde: u64, n: usize, ms: u64) -> Result<usize, Erro> {
    let (quem, vez, entra) = vaga(c, v, |_, dela| {
        let p = dela.pontas.iter().find(|p| p.indice == indice)?;
        Some((com_quem(v, dela, p.endereco & 15, p.pacote), p.vez, p.endereco & 0x80 != 0))
    })?.ok_or(Erro::Falhou)?;
    let mut pedacos = Vec::new();
    for i in 0..n.div_ceil(POR_PEDACO).max(1) {
        let feito = i * POR_PEDACO;
        pedacos.push(Pedaco { tipo: if entra { VEM } else { VAI }, dados: onde + feito as u64, tam: (n - feito).min(POR_PEDACO) });
    }
    let (passou, vez) = anota(c, v, conversa(c, quem, vez, &pedacos, ms))?;
    ponta(c, v, indice, |p| p.vez = vez)?;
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
