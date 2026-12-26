// Controlador USB 2 (EHCI), o dos computadores de 2002 a 2012. Os aparelhos USB 1 passam por ele atras de um hub;
// direto na porta, ele os entrega ao controlador USB 1 ao lado. Tem duas filas: a comum, com um
// pedido por vez, e a dos avisos, com uma entrada para cada milissegundo.
use alloc::boxed::Box;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::filas::{baixos, le32, poe32, Motor, Pedaco, Quem, Saude, Tipo, AVISOS, DADOS};
use super::interrupcoes::ate;
use super::pci::Placa;
use super::xhci::{dorme, Erro, LENTA, LIGADO, RAPIDA, TROCOU};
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

// No quadro de um canal de avisos, depois da fila
const PEDACO: u64 = 0x80;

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
fn com_quem(q: &Quem) -> [u32; 2] {
    let &Quem { numero, canal, pacote, velocidade, tradutor } = q;
    let ritmo = match velocidade { RAPIDA => 2, LENTA => 1, _ => 0 };
    let de_pedidos = canal == 0 && ritmo != 2;
    // Nos pedidos quem diz a vez e cada pedaco
    let jeito = numero as u32 | (canal as u32) << 8 | ritmo << 12 | ((canal == 0) as u32) << 14 | (pacote as u32) << 16 | (de_pedidos as u32) << 27;
    let (hub, porta) = tradutor.unwrap_or((0, 0));
    [jeito, (hub as u32) << 16 | (porta as u32) << 23 | 1 << 30]
}

fn onde_fica(p: u8) -> u64 { PORTAS + (p as u64 - 1) * 4 }

pub unsafe fn liga(placa: &Placa) -> Option<&'static dyn Motor> {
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

    let (Some(lista), Some(obra)) = (baixos(1), baixos(1)) else { return desliga() };
    for i in 0..1024 { poe32(lista + i * 4, FIM); }
    if jeito & 1 != 0 { r.poe(PARTE_ALTA, 0); }
    r.poe(ESTADO, 0x3F);
    r.poe(LISTA, lista as u32);
    r.poe(ORDEM, 1 << 16 | ANDA | COM_LISTA);
    r.poe(MEU, 1);
    let portas = (partes & 15) as u8;
    if partes & 1 << 4 != 0 { for p in 1..=portas { r.poe(onde_fica(p), r.le(onde_fica(p)) & !AVISOS_DA_PORTA | COM_FORCA); } }
    dorme(120);
    // Os USB 1 vao logo para o vizinho, que so olha as portas uma vez
    for p in 1..=portas { reinicia_porta(&r, p); }
    Some(Box::leak(Box::new(Ehci { r, portas, lista, obra })))
}

/// Acorda o que estiver na porta. False se nao houver nada, ou se for USB 1, que vai para o vizinho.
unsafe fn reinicia_porta(r: &Registros, p: u8) -> bool {
    let onde = onde_fica(p);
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

// `obra`: a fila comum e os pedacos dela
struct Ehci { r: Registros, portas: u8, lista: u64, obra: u64 }

impl Ehci {
    fn entradas(&self, v: u8) -> impl Iterator<Item = u64> {
        let lista = self.lista;
        (0..1024).filter(move |i| i % AVISOS == v as u64 % AVISOS).map(move |i| lista + i * 4)
    }

    fn quebrou(&self) -> bool { matches!(unsafe { self.r.le(ESTADO) }, v if v == u32::MAX || v & QUEBROU != 0) }
}

impl Motor for Ehci {
    fn portas(&self) -> u8 { self.portas }
    fn por_pedaco(&self) -> usize { 16 * 1024 }

    fn saude(&self) -> Saude {
        if self.quebrou() { return Saude::Quebrou; }
        if unsafe { self.r.le(ESTADO) } & PORTA_MUDOU == 0 { return Saude::Bem; }
        unsafe { self.r.poe(ESTADO, PORTA_MUDOU); }
        Saude::PortaMudou
    }

    fn ve_porta(&self, p: u8) -> u32 {
        let onde = onde_fica(p);
        let v = unsafe { self.r.le(onde) };
        if v & AVISOS_DA_PORTA != 0 { unsafe { self.r.poe(onde, v); } }
        if v & DO_VIZINHO != 0 { return 0; }
        (if v & TEM != 0 { LIGADO } else { 0 }) | if v & 2 != 0 { TROCOU } else { 0 }
    }

    fn acorda_porta(&self, p: u8) -> Option<u8> { unsafe { reinicia_porta(&self.r, p) }.then_some(RAPIDA) }

    fn conversa(&self, quem: &Quem, vez: u32, pedacos: &[Pedaco], ms: u64) -> Option<Result<(usize, u32), Erro>> {
        let (obra, r, e_pedido, quem) = (self.obra, &self.r, quem.canal == 0, com_quem(quem));
        let onde = |i: usize| obra + 0x100 + i as u64 * 64;
        // So da para trocar a fila com ela parada
        let para = || unsafe {
            r.poe(ORDEM, r.le(ORDEM) & !COM_FILA);
            ate(200, || (r.le(ESTADO) & FILA_ANDA == 0).then_some(()))
        };
        para()?;
        let ultimo = pedacos.len() - 1;
        unsafe {
            for (i, p) in pedacos.iter().enumerate() {
                let proximo = if i == ultimo { FIM } else { onde(i + 1) as u32 };
                // Um pedido com menos dados pula para o fecho; uma leitura curta acaba ali
                let curto = if e_pedido && i < ultimo { onde(ultimo) as u32 } else { FIM };
                let v = if e_pedido && i > 0 { VEZ } else { 0 };
                let tipo = match p.tipo { Tipo::Prepara => PREPARA, Tipo::Vai => VAI, Tipo::Vem => VEM };
                escreve_pedaco(onde(i), proximo, curto, ATIVO | TRES_VEZES | tipo | (p.tam as u32) << 16 | v, p.dados);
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
        unsafe { r.poe(FILA, obra as u32); r.poe(ORDEM, r.le(ORDEM) | COM_FILA); }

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
                    return if self.quebrou() { Some(false) } else { None };
                }
                if !e_pedido && sobrou(i) > 0 { return Some(true); }
            }
            Some(true)
        };
        let fim = ate(ms, acabou);
        para()?;
        if self.quebrou() { return None; }
        fence(SeqCst);
        Some(match fim {
            None => Err(Erro::Sumiu),
            Some(false) => {
                let f = (0..=ultimo).map(ficha).find(|f| f & TRAVOU != 0).unwrap_or(ERROS);
                // Sem nenhum erro de comunicacao, foi o aparelho que recusou
                Err(if f & ERROS == 0 && f & TRES_VEZES != 0 { Erro::Recusou } else { Erro::Falhou })
            }
            Some(true) => {
                let passou = (0..=ultimo).filter(|&i| pedacos[i].tipo != Tipo::Prepara && ficha(i) & ATIVO == 0).map(|i| pedacos[i].tam.saturating_sub(sobrou(i))).sum();
                Ok((passou, unsafe { le32(obra + 24) } & VEZ))
            }
        })
    }

    unsafe fn apresenta(&self, q: u64, quem: &Quem) {
        let quem = com_quem(quem);
        poe32(q + 4, quem[0]);
        // Quando perguntar em cada milissegundo e, atras de um hub, quando buscar a resposta
        poe32(q + 8, quem[1] | 1 | if quem[0] >> 12 & 3 != 2 { 0x1C00 } else { 0 });
    }

    // A fila esta parada, entao o controlador nao mexe nela
    unsafe fn pergunta(&self, q: u64, _quem: &Quem, tam: u32, vez: u32) {
        escreve_pedaco(q + PEDACO, FIM, FIM, ATIVO | TRES_VEZES | VEM | tam << 16, q + DADOS);
        poe32(q + 20, FIM);
        poe32(q + 24, vez);
        fence(SeqCst);
        poe32(q + 16, (q + PEDACO) as u32);
    }

    unsafe fn respondeu(&self, q: u64, tam: u32) -> Option<Option<(usize, u32)>> {
        let ficha = le32(q + PEDACO + 8);
        if ficha & ATIVO != 0 { return None; }
        fence(SeqCst);
        Some((ficha & TRAVOU == 0).then(|| (tam.saturating_sub(ficha >> 16 & 0x7FFF) as usize, le32(q + 24) & VEZ)))
    }

    // Uma a cada `AVISOS` entradas da lista. Todos no mesmo milissegundo seria demais para o hub que traduz
    // os USB 1, como o que ha dentro dos computadores Intel de 2010 a 2012.
    unsafe fn poe_aviso(&self, v: u8, q: u64) {
        for (i, e) in self.entradas(v).enumerate() {
            if i == 0 { poe32(q, le32(e)); fence(SeqCst); }
            poe32(e, q as u32 | E_FILA);
        }
    }

    unsafe fn tira_aviso(&self, v: u8, q: u64) {
        let (eu, depois) = (q as u32 | E_FILA, le32(q));
        for e in self.entradas(v) {
            let mut aqui = e;
            while le32(aqui) & FIM == 0 {
                if le32(aqui) == eu { poe32(aqui, depois); break; }
                aqui = (le32(aqui) & !31) as u64;
            }
        }
    }
}
