// Controlador OHCI: o outro USB 1, o dos computadores AMD, NVIDIA, SiS e ALi ate 2012. Tem uma fila para os pedidos, uma para os dados, e uma tabela de avisos, que ele percorre a cada
// 32 milissegundos. So uma conversa anda por vez.
use alloc::boxed::Box;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::interrupcoes::{ate, sem_interrupcoes};
use super::filas::{baixos, le32, poe32, Motor, Pedaco, Quem, Saude, Tipo, AVISOS, CHEIA, DADOS};
use super::pci::Placa;
use super::xhci::{dorme, Erro, LENTA, LIGADO, TROCOU};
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

const PEDACO: u64 = 0x40;
const VAZIO: u64 = 0x60;
// Quantos bytes de um pedaco pronto passaram: ele para de apontar para o dado seguinte quando passam todos
unsafe fn passou(pedaco: u64, dados: u64, tam: usize) -> usize {
    match le32(pedaco + 4) { 0 => tam, a => (a.wrapping_sub(dados as u32) as usize).min(tam) }
}

unsafe fn escreve_pedaco(onde: u64, proximo: u32, ficha: u32, dados: u64, tam: usize) {
    poe32(onde + 4, if tam > 0 { dados as u32 } else { 0 });
    poe32(onde + 8, proximo);
    poe32(onde + 12, if tam > 0 { (dados + tam as u64 - 1) as u32 } else { 0 });
    poe32(onde, ficha | CALADO | POR_FAZER);
}

/// A palavra que diz com quem a fila fala
fn com_quem(q: &Quem) -> u32 { q.numero as u32 | (q.canal as u32) << 7 | (q.lento() as u32) << 13 | (q.pacote as u32) << 16 }

fn onde_fica(p: u8) -> u64 { PORTAS + (p as u64 - 1) * 4 }

// A tabela tem 32 entradas, uma por milissegundo. Cada aparelho fica em uma a cada `AVISOS`, para nao
// ficarem todos no mesmo.
fn entradas(tabela: u64, v: u8) -> impl Iterator<Item = u64> { (0..32).filter(move |i| i % AVISOS == v as u64 % AVISOS).map(move |i| tabela + i * 4) }

pub unsafe fn liga(placa: &Placa) -> Option<&'static dyn Motor> {
    placa.acorda();
    let r = Registros::novos(placa.area(0)?, 0x1000);
    if r.le(0) & 0xFF != 0x10 { return None; }
    // Tira dele o firmware, que as vezes o usa para imitar um teclado antigo
    if r.le(JEITO_DE_ANDAR) & DO_FIRMWARE != 0 {
        r.poe(ORDEM, QUERO);
        ate(1000, || (r.le(JEITO_DE_ANDAR) & DO_FIRMWARE == 0).then_some(()));
    }
    r.poe(NAO_AVISA, 0xC000_007F);
    let (tabela, obra) = (baixos(1)?, baixos(1)?);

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
    Some(Box::leak(Box::new(Ohci { r, portas, tabela, obra })))
}

// `obra`: a fila e os pedacos da conversa
struct Ohci { r: Registros, portas: u8, tabela: u64, obra: u64 }

impl Ohci {
    fn quebrou(&self) -> bool { matches!(unsafe { self.r.le(ESTADO) }, v if v == u32::MAX || v & QUEBROU != 0) }
}

impl Motor for Ohci {
    fn portas(&self) -> u8 { self.portas }
    fn por_pedaco(&self) -> usize { 8 * 1024 } // duas paginas

    fn saude(&self) -> Saude {
        if self.quebrou() { return Saude::Quebrou; }
        if unsafe { self.r.le(ESTADO) } & PORTA_MUDOU == 0 { return Saude::Bem; }
        unsafe { self.r.poe(ESTADO, PORTA_MUDOU); }
        Saude::PortaMudou
    }

    fn ve_porta(&self, p: u8) -> u32 {
        let onde = onde_fica(p);
        let v = unsafe { self.r.le(onde) };
        if v & MUDANCAS != 0 { unsafe { self.r.poe(onde, v & MUDANCAS); } }
        (if v & TEM != 0 { LIGADO } else { 0 }) | if v & LIGACAO_MUDOU != 0 { TROCOU } else { 0 }
    }

    fn acorda_porta(&self, p: u8) -> Option<u8> {
        let (r, onde) = (&self.r, onde_fica(p));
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
        (v & TEM != 0).then_some(if v & LENTO != 0 { LENTA } else { CHEIA })
    }

    fn conversa(&self, quem: &Quem, vez: u32, pedacos: &[Pedaco], ms: u64) -> Option<Result<(usize, u32), Erro>> {
        let (obra, r, pedido) = (self.obra, &self.r, quem.canal == 0);
        let onde = |i: usize| obra + 0x100 + i as u64 * 16;
        let (fila, liga, tem) = if pedido { (FILA_DE_PEDIDOS, COM_PEDIDOS, TEM_PEDIDOS) } else { (FILA_DE_DADOS, COM_DADOS, TEM_DADOS) };
        let n = pedacos.len();
        // As duas filas ficam desligadas entre uma conversa e outra, entao ninguem esta lendo isto
        unsafe {
            for (i, p) in pedacos.iter().enumerate() {
                let tipo = match p.tipo { Tipo::Prepara => PREPARA | VEZ_0, Tipo::Vai if pedido => VAI | VEZ_1, Tipo::Vem if pedido => VEM | VEZ_1 | ACEITA_CURTO, Tipo::Vai => VAI, Tipo::Vem => VEM };
                escreve_pedaco(onde(i), onde(i + 1) as u32, tipo, p.dados, p.tam);
            }
            poe32(obra, com_quem(quem));
            poe32(obra + 4, onde(n) as u32);
            poe32(obra + 8, onde(0) as u32 | vez);
            poe32(obra + 12, 0);
        }
        fence(SeqCst);
        unsafe {
            r.poe(fila, obra as u32);
            r.poe(fila + 4, 0);
            r.poe(JEITO_DE_ANDAR, r.le(JEITO_DE_ANDAR) | liga);
            r.poe(ORDEM, tem);
        }
        let codigo = |i: usize| unsafe { le32(onde(i)) } >> 28;
        let cabeca = || unsafe { le32(obra + 8) };
        let acabou = || {
            let h = cabeca();
            // Parou por um erro, ou chegou ao fim; e ja anotou o ultimo pedaco
            let certo = if h & PAROU != 0 { (0..n).any(|i| (1..0xE).contains(&codigo(i))) } else { h & !15 == onde(n) as u32 && codigo(n - 1) < 0xE };
            (certo || self.quebrou()).then_some(())
        };
        let respondeu = ate(ms, acabou).is_some();
        // Desliga a fila, e espera o milissegundo seguinte, quando ele obedece
        unsafe { r.poe(JEITO_DE_ANDAR, r.le(JEITO_DE_ANDAR) & !liga); }
        let agora = unsafe { r.le(QUADRO_N) } & 0xFFFF;
        ate(200, || (unsafe { r.le(QUADRO_N) } & 0xFFFF != agora).then_some(()))?;
        if self.quebrou() { return None; }
        if !respondeu { return Some(Err(Erro::Sumiu)); }
        fence(SeqCst);
        let mut total = 0;
        for (i, p) in pedacos.iter().enumerate() {
            let k = codigo(i);
            // Os de depois de uma leitura curta ficam por fazer
            if k >= 0xE { break; }
            if k != 0 && (k != CURTO || pedido) { return Some(Err(if k == RECUSOU { Erro::Recusou } else { Erro::Falhou })); }
            if !pedido || i > 0 { total += unsafe { passou(onde(i), p.dados, p.tam) }; }
        }
        Some(Ok((total, cabeca() & VEZ)))
    }

    // No quadro do canal: a fila, o pedaco, e um pedaco vazio que marca o fim
    unsafe fn apresenta(&self, q: u64, quem: &Quem) {
        poe32(q, com_quem(quem));
        poe32(q + 4, (q + VAZIO) as u32);
    }

    // A fila esta vazia ou parada, entao o controlador nao mexe nela
    unsafe fn pergunta(&self, q: u64, _quem: &Quem, tam: u32, vez: u32) {
        escreve_pedaco(q + PEDACO, (q + VAZIO) as u32, VEM | ACEITA_CURTO, q + DADOS, tam as usize);
        fence(SeqCst);
        poe32(q + 8, (q + PEDACO) as u32 | vez);
    }

    unsafe fn respondeu(&self, q: u64, tam: u32) -> Option<Option<(usize, u32)>> {
        let (ficha, proximo) = (le32(q + PEDACO), le32(q + 8));
        // Ele larga o pedaco e a fila em duas escritas: espera as duas
        if ficha >> 28 >= 0xE || (proximo & PAROU == 0 && proximo & !15 != (q + VAZIO) as u32) { return None; }
        fence(SeqCst);
        Some((ficha >> 28 == 0).then(|| (passou(q + PEDACO, q + DADOS, tam as usize), proximo & VEZ)))
    }

    unsafe fn poe_aviso(&self, v: u8, q: u64) {
        for (i, e) in entradas(self.tabela, v).enumerate() {
            if i == 0 { poe32(q + 12, le32(e)); fence(SeqCst); }
            poe32(e, q as u32);
        }
    }

    unsafe fn tira_aviso(&self, v: u8, q: u64) {
        let depois = le32(q + 12);
        for e in entradas(self.tabela, v) {
            let mut aqui = e;
            // O proximo fica no fim de cada fila
            while le32(aqui) != 0 {
                if le32(aqui) == q as u32 { poe32(aqui, depois); break; }
                aqui = le32(aqui) as u64 + 12;
            }
        }
    }
}
