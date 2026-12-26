// Controlador OHCI: o outro USB 1, o dos computadores AMD, NVIDIA, SiS e ALi ate 2012. Faz para `usb` o mesmo
// que o `xhci`. Tem uma fila para os pedidos, uma para os dados, e uma tabela de avisos, que ele percorre a cada
// 32 milissegundos. So uma conversa anda por vez.
use alloc::{boxed::Box, vec::Vec};
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::{fence, Ordering::{Relaxed, SeqCst}};

use super::interrupcoes::{ate, sem_interrupcoes};
use super::memoria;
use super::pci::{self, Placa};
use super::usb::Entrada;
use super::xhci::{dorme, quadros, quadros_grandes, Canal, Erro, Hub, Lugar, GRANDE, LENTA, LIGADO, MUDOU, PEDIDO, TROCOU};
use super::Registros;

/// Como o PCI chama este tipo de controlador
pub const JEITO: u8 = 0x10;

const JEITO_DE_ANDAR: u64 = 0x04;
const ORDEM: u64 = 0x08;
const ESTADO: u64 = 0x0C;
const NAO_AVISA: u64 = 0x14;
const TABELA: u64 = 0x18;
const FILA_DE_PEDIDOS: u64 = 0x20;
const FILA_DE_DADOS: u64 = 0x28;
const RITMO: u64 = 0x34;
const QUADRO_N: u64 = 0x3C;
const HORA_DOS_AVISOS: u64 = 0x40;
const RAIZ: u64 = 0x48;
const RAIZ_ESTADO: u64 = 0x50;
const PORTAS: u64 = 0x54;

const COM_TABELA: u32 = 1 << 2;
const COM_PEDIDOS: u32 = 1 << 4;
const COM_DADOS: u32 = 1 << 5;
const ANDA: u32 = 2 << 6;
const DO_FIRMWARE: u32 = 1 << 8;
const ACORDA: u32 = 1 << 9;

const RECOMECA: u32 = 1;
const TEM_PEDIDOS: u32 = 1 << 1;
const TEM_DADOS: u32 = 1 << 2;
const QUERO: u32 = 1 << 3;

const QUEBROU: u32 = 1 << 4;
const PORTA_MUDOU: u32 = 1 << 6;

// Cada porta. Escrever um bit e uma ordem; escrever zero nao faz nada.
const TEM: u32 = 1;
const REINICIA: u32 = 1 << 4;
const COM_FORCA: u32 = 1 << 8;
const LENTO: u32 = 1 << 9;
const LIGACAO_MUDOU: u32 = 1 << 16;
const REINICIOU: u32 = 1 << 20;
const MUDANCAS: u32 = 0x1F << 16;

/// A velocidade dos USB 1 que nao sao lentos, como o `xhci` a conta
const CHEIA: u8 = 1;

// Na fila, junto do endereco do proximo pedaco
const PAROU: u32 = 1;
const VEZ: u32 = 2;

// Um pedaco de conversa
const ACEITA_CURTO: u32 = 1 << 18;
const PREPARA: u32 = 0;
const VAI: u32 = 1 << 19;
const VEM: u32 = 2 << 19;
const CALADO: u32 = 7 << 21;
const VEZ_0: u32 = 2 << 24;
const VEZ_1: u32 = 3 << 24;
const POR_FAZER: u32 = 0xF << 28;
const RECUSOU: u32 = 4;
const CURTO: u32 = 9;

const VAGAS: usize = 128;
const POR_PEDACO: usize = 8 * 1024; // duas paginas
const AVISOS: u64 = 8; // de quantos em quantos milissegundos pergunta a um teclado

unsafe fn le32(a: u64) -> u32 { (a as *const u32).read_volatile() }
unsafe fn poe32(a: u64, v: u32) { (a as *mut u32).write_volatile(v) }

// `avisos`: um quadro com a fila, o pedaco, um pedaco vazio e o que o aparelho escreve, e o tamanho
struct Ponta { indice: u8, endereco: u8, pacote: u16, vez: u32, avisos: Option<(u64, u32)>, leva: Option<Entrada>, ouve: bool, parada: bool }
const PEDACO: u64 = 0x40;
const VAZIO: u64 = 0x60;
const DADOS: u64 = 0x800;

struct Vaga { velocidade: u8, pacote: u16, pontas: Vec<Ponta>, parado: bool }

struct Controle {
    r: Registros,
    portas: u8,
    tabela: u64,
    /// A fila e os pedacos da conversa, o lugar dos pedidos, e o das transferencias grandes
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
                let (ficha, proximo) = (le32(q + PEDACO), le32(q + 8));
                // Ele larga o pedaco e a fila em duas escritas: espera as duas
                if ficha >> 28 >= 0xE || (proximo & PAROU == 0 && proximo & !15 != (q + VAZIO) as u32) { continue; }
                fence(SeqCst);
                if ficha >> 28 != 0 {
                    (dela.parado, p.parada) = (true, true);
                    MUDOU.store(true, Relaxed);
                    continue;
                }
                let n = passou(q + PEDACO, q + DADOS, tam as usize);
                match &mut p.leva {
                    Some(e) => e.chegou(core::slice::from_raw_parts((q + DADOS) as *const u8, n)),
                    // Foi um hub
                    None => MUDOU.store(true, Relaxed),
                }
                pergunta(q, tam, proximo & VEZ);
            }
        }
    }
}

// Quantos bytes de um pedaco pronto passaram: ele para de apontar para o dado seguinte quando passam todos
unsafe fn passou(pedaco: u64, dados: u64, tam: usize) -> usize {
    match le32(pedaco + 4) { 0 => tam, a => (a.wrapping_sub(dados as u32) as usize).min(tam) }
}

// Arma de novo o pedaco dos avisos. A fila esta vazia ou parada, entao o controlador nao mexe nela.
unsafe fn pergunta(q: u64, tam: u32, vez: u32) {
    escreve_pedaco(q + PEDACO, (q + VAZIO) as u32, VEM | ACEITA_CURTO, q + DADOS, tam as usize);
    fence(SeqCst);
    poe32(q + 8, (q + PEDACO) as u32 | vez);
}

unsafe fn escreve_pedaco(onde: u64, proximo: u32, ficha: u32, dados: u64, tam: usize) {
    poe32(onde + 4, if tam > 0 { dados as u32 } else { 0 });
    poe32(onde + 8, proximo);
    poe32(onde + 12, if tam > 0 { (dados + tam as u64 - 1) as u32 } else { 0 });
    poe32(onde, ficha | CALADO | POR_FAZER);
}

/// A palavra que diz com quem a fila fala
fn com_quem(numero: u8, dela: &Vaga, canal: u8, pacote: u16) -> u32 {
    numero as u32 | (canal as u32) << 7 | ((dela.velocidade == LENTA) as u32) << 13 | (pacote as u32) << 16
}

struct Pedaco { ficha: u32, dados: u64, tam: usize }

/// Uma conversa inteira. Devolve quantos bytes passaram, e de quem e a proxima vez.
fn conversa(c: usize, quem: u32, pedido: bool, vez: u32, pedacos: &[Pedaco], ms: u64) -> Result<(usize, u32), Erro> {
    let (obra, r, morto) = com(c, |x| (x.obra, x.r, x.morto));
    if morto { return Err(Erro::Sumiu); }
    let onde = |i: usize| obra + 0x100 + i as u64 * 16;
    let (fila, liga, tem) = if pedido { (FILA_DE_PEDIDOS, COM_PEDIDOS, TEM_PEDIDOS) } else { (FILA_DE_DADOS, COM_DADOS, TEM_DADOS) };
    let n = pedacos.len();
    // As duas filas ficam desligadas entre uma conversa e outra, entao ninguem esta lendo isto
    unsafe {
        for (i, p) in pedacos.iter().enumerate() { escreve_pedaco(onde(i), onde(i + 1) as u32, p.ficha, p.dados, p.tam); }
        poe32(obra, quem);
        poe32(obra + 4, onde(n) as u32);
        poe32(obra + 8, onde(0) as u32 | vez);
        poe32(obra + 12, 0);
    }
    fence(SeqCst);
    com(c, |x| unsafe {
        x.r.poe(fila, obra as u32);
        x.r.poe(fila + 4, 0);
        x.r.poe(JEITO_DE_ANDAR, x.r.le(JEITO_DE_ANDAR) | liga);
        x.r.poe(ORDEM, tem);
    });
    let codigo = |i: usize| unsafe { le32(onde(i)) } >> 28;
    let cabeca = || unsafe { le32(obra + 8) };
    let acabou = || {
        let h = cabeca();
        // Parou por um erro, ou chegou ao fim; e ja anotou o ultimo pedaco
        let certo = if h & PAROU != 0 { (0..n).any(|i| (1..0xE).contains(&codigo(i))) } else { h & !15 == onde(n) as u32 && codigo(n - 1) < 0xE };
        (certo || com(c, |x| x.morto)).then_some(())
    };
    let respondeu = ate(ms, acabou).is_some();
    // Desliga a fila, e espera o milissegundo seguinte, quando ele obedece
    com(c, |x| unsafe { x.r.poe(JEITO_DE_ANDAR, x.r.le(JEITO_DE_ANDAR) & !liga); });
    let agora = unsafe { r.le(QUADRO_N) } & 0xFFFF;
    if ate(200, || (unsafe { r.le(QUADRO_N) } & 0xFFFF != agora).then_some(())).is_none() || com(c, |x| x.morto) {
        com(c, |x| x.morto = true);
        MUDOU.store(true, Relaxed);
        return Err(Erro::Sumiu);
    }
    if !respondeu { return Err(Erro::Sumiu); }
    fence(SeqCst);
    let mut total = 0;
    for (i, p) in pedacos.iter().enumerate() {
        let k = codigo(i);
        // Os de depois de uma leitura curta ficam por fazer
        if k >= 0xE { break; }
        if k != 0 && (k != CURTO || pedido) { return Err(if k == RECUSOU { Erro::Recusou } else { Erro::Falhou }); }
        if !pedido || i > 0 { total += unsafe { passou(onde(i), p.dados, p.tam) }; }
    }
    Ok((total, cabeca() & VEZ))
}

unsafe fn liga(placa: &Placa) -> Option<Controle> {
    placa.acorda();
    let r = Registros::novos(placa.area(0)?, 0x1000);
    if r.le(0) & 0xFF != 0x10 { return None; }
    // Tira dele o firmware, que as vezes o usa para imitar um teclado antigo
    if r.le(JEITO_DE_ANDAR) & DO_FIRMWARE != 0 {
        r.poe(ORDEM, QUERO);
        ate(1000, || (r.le(JEITO_DE_ANDAR) & DO_FIRMWARE == 0).then_some(()));
    }
    r.poe(NAO_AVISA, 0xC000_007F);
    let baixo = |a: Option<u64>| a.filter(|a| a >> 32 == 0);
    let (tabela, obra, pedidos, grande) = (baixo(quadros(1))?, baixo(quadros(1))?, baixo(quadros(1))?, baixo(quadros_grandes())?);
    let mut vagas = Vec::new();
    vagas.resize_with(VAGAS, || None);

    let acorda = r.le(JEITO_DE_ANDAR) & ACORDA;
    // Este estado tambem reinicia tudo o que esta nas portas
    r.poe(JEITO_DE_ANDAR, acorda);
    dorme(50);
    // Dai ate ele andar, so ha 2 milissegundos: ninguem interrompe
    let certo = sem_interrupcoes(|| {
        r.poe(ORDEM, RECOMECA);
        if !(0..100_000).any(|_| r.le(ORDEM) & RECOMECA == 0) { return false; }
        r.poe(TABELA, tabela as u32);
        r.poe(NAO_AVISA, 0xC000_007F);
        r.poe(ESTADO, 0xC000_007F);
        // 12000 bits por milissegundo, e quanto disso cabe em uma transferencia
        let bits = 11_999;
        r.poe(RITMO, (r.le(RITMO) ^ 1 << 31) & 1 << 31 | ((bits - 210) * 6 / 7) << 16 | bits);
        r.poe(HORA_DOS_AVISOS, bits * 9 / 10);
        r.poe(JEITO_DE_ANDAR, acorda | ANDA | COM_TABELA | 3);
        true
    });
    if !certo { return None; }
    let raiz = r.le(RAIZ);
    let portas = (raiz as u8).min(15);
    r.poe(RAIZ_ESTADO, 1 << 16); // forca em todas
    for p in 0..portas as u64 { r.poe(PORTAS + p * 4, COM_FORCA); }
    dorme((raiz >> 24) as u64 * 2 + 20);
    Some(Controle { r, portas, tabela, obra, pedidos, grande, vagas, morto: false })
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

fn onde_fica(p: u8) -> u64 { PORTAS + (p as u64 - 1) * 4 }

/// Como esta a porta, com as marcas do `xhci`, e apaga os avisos dela
pub fn ve_porta(c: usize, p: u8) -> u32 {
    com(c, |x| unsafe {
        let v = x.r.le(onde_fica(p));
        if v & MUDANCAS != 0 { x.r.poe(onde_fica(p), v & MUDANCAS); }
        (if v & TEM != 0 { LIGADO } else { 0 }) | if v & LIGACAO_MUDOU != 0 { TROCOU } else { 0 }
    })
}

pub fn acorda_porta(c: usize, p: u8, _de_novo: bool) -> Option<u8> {
    let (r, onde) = (com(c, |x| x.r), onde_fica(p));
    // Ele so segura 10 milissegundos por vez, e o USB pede 50
    for _ in 0..5 {
        unsafe {
            if r.le(onde) & TEM == 0 { return None; }
            r.poe(onde, REINICIA);
            ate(100, || (r.le(onde) & REINICIOU != 0).then_some(()))?;
            r.poe(onde, REINICIOU);
        }
    }
    dorme(10);
    let v = unsafe { r.le(onde) };
    ve_porta(c, p);
    (v & TEM != 0).then_some(if v & LENTO != 0 { LENTA } else { CHEIA })
}

pub fn abre(l: &Lugar, velocidade: u8, _tradutor: Option<(u8, u8)>) -> Result<u8, Erro> {
    let c = l.controle;
    let nova = Box::new(Vaga { velocidade, pacote: 8, parado: false, pontas: Vec::new() });
    let v = com(c, |x| (1..VAGAS).find(|&i| x.vagas[i].is_none())).ok_or(Erro::Falhou)? as u8;
    // Ate ganhar um numero, ele atende pelo zero
    let quem = com_quem(0, &nova, 0, nova.pacote);
    com(c, |x| x.vagas[v as usize] = Some(nova));
    if let Err(e) = pede_a(c, quem, 0, 5, v as u16, 0, &mut []) { fecha(c, v); return Err(e); }
    dorme(10);
    Ok(v)
}

pub fn fecha(c: usize, v: u8) {
    let Some(mut dela) = com(c, |x| x.vagas[v as usize].take()) else { return };
    let mut algum = false;
    com(c, |x| for p in &mut dela.pontas {
        if let Some(e) = &mut p.leva { e.solta_tudo(); }
        if let (true, Some((q, _))) = (p.ouve, p.avisos) { unsafe { tira_da_tabela(x.tabela, v, q); } algum = true; }
    });
    // Ate ele passar para o proximo milissegundo
    if algum { dorme(5); }
    for (q, _) in dela.pontas.iter().filter_map(|p| p.avisos) { memoria::devolve(q, 1); }
}

// A tabela tem 32 entradas, uma por milissegundo. Cada aparelho fica em uma a cada `AVISOS`, para nao
// ficarem todos no mesmo.
fn entradas(tabela: u64, v: u8) -> impl Iterator<Item = u64> { (0..32).filter(move |i| i % AVISOS == v as u64 % AVISOS).map(move |i| tabela + i * 4) }

unsafe fn poe_na_tabela(tabela: u64, v: u8, q: u64) {
    for (i, e) in entradas(tabela, v).enumerate() {
        if i == 0 { poe32(q + 12, le32(e)); fence(SeqCst); }
        poe32(e, q as u32);
    }
}

unsafe fn tira_da_tabela(tabela: u64, v: u8, q: u64) {
    let depois = le32(q + 12);
    for e in entradas(tabela, v) {
        let mut aqui = e;
        // O proximo fica no fim de cada fila
        while le32(aqui) != 0 {
            if le32(aqui) == q as u32 { poe32(aqui, depois); break; }
            aqui = le32(aqui) as u64 + 12;
        }
    }
}

pub fn muda_pacote(c: usize, v: u8, tam: u16) -> Result<(), Erro> { vaga(c, v, |_, dela| dela.pacote = tam) }

pub fn configura(c: usize, v: u8, _velocidade: u8, canais: &[Canal], _hub: Option<Hub>) -> Result<(), Erro> {
    let mut novas = Vec::new();
    for k in canais {
        let pacote = k.pacote.min(1023);
        let avisos = if k.tipo == 3 { Some((quadros(1).filter(|a| a >> 32 == 0).ok_or(Erro::Falhou)?, pacote as u32)) } else { None };
        novas.push(Ponta { indice: k.indice(), endereco: k.endereco, pacote, vez: 0, avisos, leva: None, ouve: false, parada: false });
    }
    vaga(c, v, |_, dela| core::mem::swap(&mut dela.pontas, &mut novas))
}

pub fn escuta(c: usize, v: u8, indice: u8, leva: Option<Entrada>) -> Result<(), Erro> {
    vaga(c, v, |x, dela| {
        let Some(i) = dela.pontas.iter().position(|p| p.indice == indice) else { return };
        let quem = com_quem(v, dela, dela.pontas[i].endereco & 15, dela.pontas[i].pacote);
        let p = &mut dela.pontas[i];
        let Some((q, tam)) = p.avisos else { return };
        let ja = core::mem::replace(&mut p.ouve, true);
        (p.leva, p.parada) = (leva, false);
        unsafe {
            poe32(q, quem);
            poe32(q + 4, (q + VAZIO) as u32);
            pergunta(q, tam, 0);
            if !ja { poe_na_tabela(x.tabela, v, q); }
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

fn pede_a(c: usize, quem: u32, tipo: u8, qual: u8, valor: u16, indice: u16, para: &mut [u8]) -> Result<(), Erro> {
    let n = para.len().min(PEDIDO);
    let onde = com(c, |x| x.pedidos);
    let pedido = tipo as u64 | (qual as u64) << 8 | (valor as u64) << 16 | (indice as u64) << 32 | (n as u64) << 48;
    // O pedido fica depois dos dados
    let cabeca = onde + PEDIDO as u64;
    unsafe {
        (onde as *mut u8).write_bytes(0, n);
        (cabeca as *mut u64).write_volatile(pedido);
    }
    let comeco = Pedaco { ficha: PREPARA | VEZ_0, dados: cabeca, tam: 8 };
    // Todos os pedidos com dados sao de receber; quem fecha vai no outro sentido
    if n > 0 {
        conversa(c, quem, true, 0, &[comeco, Pedaco { ficha: VEM | VEZ_1 | ACEITA_CURTO, dados: onde, tam: n }, Pedaco { ficha: VAI | VEZ_1, dados: 0, tam: 0 }], 2000)?;
        unsafe { copy_nonoverlapping(onde as *const u8, para.as_mut_ptr(), n); }
    } else {
        conversa(c, quem, true, 0, &[comeco, Pedaco { ficha: VEM | VEZ_1, dados: 0, tam: 0 }], 2000)?;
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
    let endereco = vaga(c, v, |_, dela| dela.pontas.iter_mut().find(|p| p.indice == indice).map(|p| { p.vez = 0; p.endereco }))?.ok_or(Erro::Falhou)?;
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
        // Uma leitura curta para a fila ali mesmo, e o resto nao e pedido
        pedacos.push(Pedaco { ficha: if entra { VEM } else { VAI }, dados: onde + feito as u64, tam: (n - feito).min(POR_PEDACO) });
    }
    let (passou, vez) = anota(c, v, conversa(c, quem, false, vez, &pedacos, ms))?;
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
