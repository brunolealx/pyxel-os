// Controlador UHCI: o primeiro USB, de 1996, e o USB 1 dos computadores Intel e VIA ate 2010. E o mais simples:
// a cada milissegundo ele percorre uma lista, e cada pedaco dela e um pacote so.
use alloc::boxed::Box;
use core::sync::atomic::{fence, Ordering::SeqCst};

use super::filas::{baixos, le32, poe32, Motor, Pedaco, Quem, Saude, Tipo, AVISOS, CHEIA, DADOS};
use super::interrupcoes::ate;
use super::pci::Placa;
use super::portas::{manda, manda16, manda32, pega16};
use super::xhci::{dorme, Erro, GRANDE, LENTA, LIGADO, TROCOU};

/// Como o PCI chama este tipo de controlador
pub const JEITO: u8 = 0x00;

const ORDEM: u16 = 0;
const ESTADO: u16 = 2;
const NAO_AVISA: u16 = 4;
const QUADRO_N: u16 = 6;
const LISTA: u16 = 8;
const RITMO: u16 = 0x0C;
const PORTAS: u16 = 0x10;

const TEM: u16 = 1;
const MUDOU_A_LIGACAO: u16 = 2;
const HABILITADA: u16 = 4;
const MUDANCAS: u16 = 0x0A; // escrever 1 apaga
const LENTO: u16 = 1 << 8;
const REINICIA: u16 = 1 << 9;

const FIM: u32 = 1;
const E_FILA: u32 = 2;
const EM_ORDEM: u32 = 4; // um pedaco logo depois do outro, sem esperar o proximo milissegundo

const ATIVO: u32 = 1 << 23;
const TRAVOU: u32 = 1 << 22;
const ERROS: u32 = 0x36 << 16; // erro da placa, barulho, sem resposta, bit perdido
const TRES_VEZES: u32 = 3 << 27;
const PARA_SE_CURTO: u32 = 1 << 29;

const PEDACO: u64 = 0x40;
// O pior caso: uma transferencia grande em pacotes de 8 bytes
const PEDACOS: usize = GRANDE / 8 + 8;

pub unsafe fn liga(placa: &Placa) -> Option<&'static dyn Motor> {
    placa.acorda();
    let p = placa.portas(4)?;
    placa.poe(0xC0, 0x8F00); // o firmware para de fingir que o teclado e PS/2
    manda16(p + ORDEM, 4);
    dorme(20);
    manda16(p + ORDEM, 0);
    manda16(p + ORDEM, 2);
    ate(100, || (pega16(p + ORDEM) & 2 == 0).then_some(()))?;

    let (lista, fila, obra) = (baixos(1)?, baixos(1)?, baixos((PEDACOS * 16).div_ceil(4096))?);
    // Todo milissegundo termina na fila das conversas
    poe32(fila, FIM);
    poe32(fila + 4, FIM);
    for i in 0..1024 { poe32(lista + i * 4, fila as u32 | E_FILA); }
    fence(SeqCst);
    manda16(p + NAO_AVISA, 0);
    manda16(p + QUADRO_N, 0);
    manda32(p + LISTA, lista as u32);
    manda(p + RITMO, 0x40);
    manda16(p + ESTADO, 0x3F);
    manda16(p + ORDEM, 1 | 1 << 6 | 1 << 7);
    let u = Uhci { p, lista, fila, obra };
    ate(100, || (!u.quebrou()).then_some(()))?;
    dorme(100);
    Some(Box::leak(Box::new(u)))
}

fn onde_fica(p: u8) -> u16 { PORTAS + (p as u16 - 1) * 2 }

/// As duas palavras do meio de um pedaco: o estado dele, e com quem fala
fn com_quem(q: &Quem, tipo: Tipo, vez: u32, tam: usize) -> [u32; 2] {
    let (nome, curto) = match tipo { Tipo::Prepara => (0x2D, 0), Tipo::Vai => (0xE1, 0), Tipo::Vem => (0x69, PARA_SE_CURTO) };
    [ATIVO | TRES_VEZES | curto | (q.lento() as u32) << 26, (tam as u32).wrapping_sub(1) << 21 | vez << 19 | (q.canal as u32) << 15 | (q.numero as u32) << 8 | nome]
}

// Quantos bytes passaram, que ele conta menos um
fn passou(estado: u32) -> usize { (estado as usize + 1) & 0x7FF }

unsafe fn escreve_pedaco(onde: u64, proximo: u32, quem: [u32; 2], dados: u64) {
    poe32(onde, proximo);
    poe32(onde + 8, quem[1]);
    poe32(onde + 12, dados as u32);
    poe32(onde + 4, quem[0]);
}

// `fila` e a das conversas, e `obra` os pedacos dela
struct Uhci { p: u16, lista: u64, fila: u64, obra: u64 }

impl Uhci {
    // Tambem se ele parou sozinho
    fn quebrou(&self) -> bool { matches!(unsafe { pega16(self.p + ESTADO) }, v if v == u16::MAX || v & 0x38 != 0) }

    fn proximo_milissegundo(&self) -> Option<()> {
        let agora = || unsafe { pega16(self.p + QUADRO_N) };
        let antes = agora();
        ate(200, || (agora() != antes).then_some(()))
    }

    // Uma a cada `AVISOS` entradas da lista, para os aparelhos nao ficarem todos no mesmo milissegundo
    fn entradas(&self, v: u8) -> impl Iterator<Item = u64> {
        let lista = self.lista;
        (0..1024).filter(move |i| i % AVISOS == v as u64 % AVISOS).map(move |i| lista + i * 4)
    }
}

impl Motor for Uhci {
    fn portas(&self) -> u8 { 2 }
    fn por_pedaco(&self) -> usize { GRANDE } // separa em pacotes aqui mesmo

    // Ele nao avisa que uma porta mudou: tem que olhar as duas
    fn saude(&self) -> Saude {
        if self.quebrou() { return Saude::Quebrou; }
        if (1..=2).any(|p| unsafe { pega16(self.p + onde_fica(p)) } & MUDOU_A_LIGACAO != 0) { Saude::PortaMudou } else { Saude::Bem }
    }

    fn ve_porta(&self, p: u8) -> u32 {
        let onde = self.p + onde_fica(p);
        let v = unsafe { pega16(onde) };
        if v & MUDANCAS != 0 { unsafe { manda16(onde, v & (HABILITADA | MUDANCAS)); } }
        (if v & TEM != 0 { LIGADO } else { 0 }) | if v & MUDOU_A_LIGACAO != 0 { TROCOU } else { 0 }
    }

    fn acorda_porta(&self, p: u8) -> Option<u8> {
        let onde = self.p + onde_fica(p);
        unsafe {
            if pega16(onde) & TEM == 0 { return None; }
            manda16(onde, REINICIA);
            dorme(50);
            manda16(onde, 0);
            dorme(1);
            manda16(onde, HABILITADA | MUDANCAS);
            dorme(20);
            let v = pega16(onde);
            (v & HABILITADA != 0).then_some(if v & LENTO != 0 { LENTA } else { CHEIA })
        }
    }

    fn conversa(&self, quem: &Quem, vez: u32, pedacos: &[Pedaco], ms: u64) -> Option<Result<(usize, u32), Erro>> {
        let (pacote, pedido) = (quem.pacote.max(8) as usize, quem.canal == 0);
        let onde = |i: usize| self.obra + i as u64 * 16;
        let total: usize = pedacos.iter().map(|p| p.tam.div_ceil(pacote).max(1)).sum();
        if total > PEDACOS { return Some(Err(Erro::Falhou)); }
        // Os lentos vao um por milissegundo, para sobrar tempo aos outros
        let em_ordem = if quem.lento() { 0 } else { EM_ORDEM };
        let mut i = 0;
        for p in pedacos {
            for k in 0..p.tam.div_ceil(pacote).max(1) {
                let feito = k * pacote;
                let tam = pacote.min(p.tam - feito);
                // Em um pedido, quem abre e a vez zero, e quem fecha e sempre a um
                let v = if !pedido { vez as usize + i } else if i + 1 == total { 1 } else { i };
                unsafe { escreve_pedaco(onde(i), if i + 1 == total { FIM } else { onde(i + 1) as u32 | em_ordem }, com_quem(quem, p.tipo, v as u32 & 1, tam), p.dados + feito as u64); }
                i += 1;
            }
        }
        fence(SeqCst);
        unsafe { poe32(self.fila + 4, self.obra as u32); }

        let (mut feitos, mut bytes) = (0, 0);
        let fim = ate(ms, || {
            while feitos < total {
                let (estado, ficha) = unsafe { (le32(onde(feitos) + 4), le32(onde(feitos) + 8)) };
                if estado & ATIVO != 0 { return if self.quebrou() { Some(Err(Erro::Sumiu)) } else { None }; }
                if estado & TRAVOU != 0 { return Some(Err(if estado & ERROS == 0 { Erro::Recusou } else { Erro::Falhou })); }
                if estado & ERROS & !(0x6 << 16) != 0 { return Some(Err(Erro::Falhou)); }
                let (n, cabia) = (passou(estado), passou(ficha >> 21));
                feitos += 1;
                if !pedido || feitos > 1 { bytes += n; }
                if n < cabia {
                    // Veio menos: ele para ali. Em um pedido, falta o fecho.
                    if !pedido || feitos >= total { return Some(Ok(())); }
                    feitos = total - 1;
                    unsafe { poe32(self.fila + 4, onde(feitos) as u32); }
                }
            }
            Some(Ok(()))
        });
        // Ele pode estar no meio da fila, e escrever nela mais uma vez
        for _ in 0..if let Some(Ok(())) = fim { 1 } else { 2 } {
            unsafe { poe32(self.fila + 4, FIM); }
            self.proximo_milissegundo()?;
        }
        if self.quebrou() { return None; }
        fence(SeqCst);
        Some(fim.unwrap_or(Err(Erro::Sumiu)).map(|_| (bytes, (vez + feitos as u32) & 1)))
    }

    // No quadro do canal: a fila, e o pedaco
    unsafe fn apresenta(&self, q: u64, _quem: &Quem) { poe32(q + 4, FIM); }

    unsafe fn pergunta(&self, q: u64, quem: &Quem, tam: u32, vez: u32) {
        let mut quem = com_quem(quem, Tipo::Vem, vez, tam as usize);
        // Uma resposta curta e normal aqui, e nao pode prender a fila
        quem[0] &= !PARA_SE_CURTO;
        escreve_pedaco(q + PEDACO, FIM, quem, q + DADOS);
        fence(SeqCst);
        poe32(q + 4, (q + PEDACO) as u32);
    }

    unsafe fn respondeu(&self, q: u64, tam: u32) -> Option<Option<(usize, u32)>> {
        let (estado, ficha) = (le32(q + PEDACO + 4), le32(q + PEDACO + 8));
        if estado & ATIVO != 0 { return None; }
        fence(SeqCst);
        Some((estado & TRAVOU == 0).then(|| (passou(estado).min(tam as usize), (ficha >> 19 & 1) ^ 1)))
    }

    unsafe fn poe_aviso(&self, v: u8, q: u64) {
        for (i, e) in self.entradas(v).enumerate() {
            if i == 0 { poe32(q, le32(e)); fence(SeqCst); }
            poe32(e, q as u32 | E_FILA);
        }
    }

    unsafe fn tira_aviso(&self, v: u8, q: u64) {
        let (eu, depois, ultima) = (q as u32 | E_FILA, le32(q), self.fila as u32 | E_FILA);
        for e in self.entradas(v) {
            let mut aqui = e;
            while le32(aqui) != ultima {
                if le32(aqui) == eu { poe32(aqui, depois); break; }
                aqui = (le32(aqui) & !15) as u64;
            }
        }
    }
}
