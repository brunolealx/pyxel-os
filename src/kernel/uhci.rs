// Controlador UHCI: o primeiro USB, de 1996, e o dos teclados e mouses em quase todo computador Intel e VIA ate 2010.
// So os ligados direto no computador, e que ja estavam la na abertura.
use alloc::{vec, vec::Vec};
use core::ptr::{addr_of_mut, copy_nonoverlapping};
use core::sync::atomic::{fence, AtomicBool, Ordering::{Acquire, Release, SeqCst}};

use super::pci::{self, Placa};
use super::portas::{manda, manda16, manda32, pega16};
use super::xhci::{dorme as espera, Canal};
use super::usb::{self, Entrada};
use super::{ate, memoria, mouse, teclado, Registros};
use crate::diz;

/// Como o PCI chama este tipo de controlador, e o do USB 2
pub const JEITO: u8 = 0x00;
const EHCI: u8 = 0x20;

const RELATO: usize = 16;
const POR_PORTA: usize = 2; // um receptor sem fio e um teclado e um mouse
static mut TECLADOS: Vec<Aparelho> = Vec::new();
static PRONTOS: AtomicBool = AtomicBool::new(false);

pub fn instala() {
    let antigos: Vec<Placa> = pci::placas().filter(|p| p.e_usb(JEITO)).collect();
    if antigos.is_empty() { return; }
    let mut todos = Vec::new();
    unsafe {
        // O EHCI passa os teclados para o controlador mais antigo ao lado dele: tem que vir antes
        for p in pci::placas().filter(|p| p.e_usb(EHCI)) { solta_ehci(&p); }
        for p in &antigos {
            let antes = todos.len();
            let certo = liga(p, &mut todos).is_some();
            diz!("[usb] controlador antigo {:04x}:{:04x} {}", p.marca, p.modelo, if certo { "ligado" } else { "nao respondeu" });
            for a in &todos[antes..] { diz!("  [usb: {}]", a.teclas.nome()); }
        }
        *addr_of_mut!(TECLADOS) = todos;
    }
    PRONTOS.store(true, Release);
}

const ORDEM: u16 = 0;
const ESTADO: u16 = 2;
const AVISOS: u16 = 4;
const QUADRO_N: u16 = 6;
const LISTA: u16 = 8;
const RITMO: u16 = 0x0C;
const PORTAS: [u16; 2] = [0x10, 0x12];

const LIGADO: u16 = 1;
const PRONTA: u16 = 4;
const MUDANCAS: u16 = 0x0A;
const LENTO: u16 = 1 << 8;
const REINICIA: u16 = 1 << 9;

const FIM: u32 = 1;
const E_FILA: u32 = 2;
const EM_ORDEM: u32 = 4; // um pedaco logo depois do outro

const ANDANDO: u32 = 1 << 23;
const ERROS: u32 = 0x76 << 16; // travou, erro da placa, barulho, sem resposta, bit perdido
const PEDIDO: u32 = 0x2D;
const VEM: u32 = 0x69;
const VAI: u32 = 0xE1;

type Pedaco = [u32; 8]; // so os 4 primeiros sao do controlador
const PEDACOS: usize = 100;
const FILAS: u32 = (PORTAS.len() * POR_PORTA) as u32;

// Em dois quadros: a lista (um quadro inteiro), e depois uma fila para cada teclado, a de controle e os pedacos dela
struct Uhci { p: u16, filas: u32 }
struct Aparelho { pedaco: *mut Pedaco, fila: *mut u32, jeito: u32, ficha: u32, vez: u32, relato: u32, teclas: Entrada }

/// O EHCI cuida so do USB rapido. Soltando as portas, os teclados voltam para o controlador ao lado dele.
unsafe fn solta_ehci(p: &Placa) {
    p.acorda();
    let Some(base) = p.area(0) else { return };
    let r = Registros::novos(base, 0x400);
    let onde = (r.le(8) >> 8) as u8;
    // O firmware pode ainda se achar dono dele
    if onde >= 0x40 && p.le(onde) & 0xFF == 1 {
        p.poe(onde, p.le(onde) | 1 << 24);
        ate(1000, || p.le(onde) & 1 << 16 == 0);
        p.poe(onde + 4, 0);
    }
    let o = Registros(base + (r.le(0) & 0xFF) as u64);
    o.poe(0, o.le(0) & !1);
    ate(100, || o.le(4) & 1 << 12 != 0);
    o.poe(0x40, 0);
    espera(100);
}

unsafe fn liga(placa: &Placa, teclados: &mut Vec<Aparelho>) -> Option<()> {
    placa.acorda();
    let p = placa.portas(4)?;
    placa.poe(0xC0, 0x8F00); // o firmware para de fingir que o teclado e PS/2
    manda16(p + ORDEM, 4);
    espera(20);
    manda16(p + ORDEM, 0);
    manda16(p + ORDEM, 2);
    if !ate(100, || pega16(p + ORDEM) & 2 == 0) { return None; }

    let base = memoria::pega(3).filter(|a| a + 0x3000 < 1 << 32)? as u32;
    (base as *mut u8).write_bytes(0, 0x3000);
    let filas = base + 0x1000;
    // Uma fila leva a outra, e a ultima e a de controle
    for i in 0..=FILAS { ((filas + i * 16) as *mut [u32; 2]).write_volatile([if i < FILAS { filas + (i + 1) * 16 | E_FILA } else { FIM }, FIM]); }
    for i in 0..1024 { (base as *mut u32).add(i).write_volatile(filas | E_FILA); }
    fence(SeqCst);
    manda16(p + AVISOS, 0);
    manda16(p + QUADRO_N, 0);
    manda32(p + LISTA, base);
    manda(p + RITMO, 0x40);
    manda16(p + ESTADO, 0x3F);
    manda16(p + ORDEM, 1 | 1 << 6 | 1 << 7);
    let u = Uhci { p, filas };
    espera(100);
    let antes = teclados.len();
    for i in 0..PORTAS.len() { teclados.extend(u.conhece(i)); }
    // Sem teclados ele nao tem o que fazer, e assim nao mexe mais na memoria
    if teclados.len() == antes { manda16(p + ORDEM, 0); }
    Some(())
}

impl Uhci {
    unsafe fn conhece(&self, i: usize) -> Vec<Aparelho> { self.tenta(i).unwrap_or_default() }

    unsafe fn tenta(&self, i: usize) -> Option<Vec<Aparelho>> {
        let porta = self.p + PORTAS[i];
        if pega16(porta) & LIGADO == 0 { return None; }
        manda16(porta, REINICIA);
        espera(50);
        manda16(porta, 0);
        espera(1);
        manda16(porta, PRONTA | MUDANCAS);
        espera(20);
        if pega16(porta) & PRONTA == 0 { return None; }
        let lento = if pega16(porta) & LENTO != 0 { 1 << 26 } else { 0 };
        let mut f = Falando { fila: self.filas + FILAS * 16, pedacos: self.filas + 0x80, dados: self.filas + 0x1000, lento, endereco: 0, tam: 8 };
        let mut d = [0; 8];
        f.descreve(APARELHO, &mut d)?;
        if !matches!(d[7], 8 | 16 | 32 | 64) { return None; }
        let endereco = i as u32 + 1;
        f.controla([0, 5, endereco as u8, 0, 0, 0, 0, 0], &mut [])?;
        espera(5);
        (f.endereco, f.tam) = (endereco, d[7] as usize);
        Some(f.apresenta()?.into_iter().enumerate().map(|(k, (e_teclado, a))| {
            let qual = (i * POR_PORTA + k) as u32;
            let mut t = Aparelho {
                // Lugares fixos, longe do que a apresentacao usa
                pedaco: (self.filas + 0x1E00 + qual * 32) as *mut Pedaco, fila: (self.filas + qual * 16 + 4) as *mut u32,
                jeito: lento | 3 << 27 | 1 << 29, ficha: (RELATO as u32).min(a.pacote as u32) - 1 << 21 | (a.endereco as u32 & 15) << 15 | endereco << 8 | VEM,
                vez: 0, relato: self.filas + 0x1F00 + qual * 16,
                teclas: if e_teclado { Entrada::Teclado(teclado::Usb::default()) } else { Entrada::Mouse(mouse::Usb::novo(mouse::Formato::SIMPLES)) },
            };
            t.pergunta();
            t
        }).collect())
    }
}

struct Falando { fila: u32, pedacos: u32, dados: u32, lento: u32, endereco: u32, tam: usize }
const DESCRICAO: u8 = 6;
const APARELHO: u8 = 1;
const CONFIGURACAO: u8 = 2;

impl Falando {
    unsafe fn descreve(&mut self, tipo: u8, para: &mut [u8]) -> Option<()> {
        let tam = para.len() as u16;
        self.controla([0x80, DESCRICAO, 0, tipo, 0, 0, tam as u8, (tam >> 8) as u8], para)
    }

    /// Deixa os teclados e mouses do aparelho no jeito simples, e diz por onde cada um fala
    unsafe fn apresenta(&mut self) -> Option<Vec<(bool, Canal)>> {
        let mut inicio = [0; 9];
        self.descreve(CONFIGURACAO, &mut inicio)?;
        let tam = u16::from_le_bytes([inicio[2], inicio[3]]) as usize;
        let mut tudo = vec![0; tam.clamp(9, (PEDACOS - 2) * self.tam)];
        self.descreve(CONFIGURACAO, &mut tudo)?;
        let mut partes = usb::entradas_em(&tudo);
        partes.truncate(POR_PORTA);
        if partes.is_empty() { return None; }
        self.controla([0, 9, inicio[5], 0, 0, 0, 0, 0], &mut [])?;
        for (_, parte, _) in &partes {
            // O formato simples, que todos sabem; e sem repetir a mesma coisa a toa
            let _ = self.controla([0x21, 0x0B, 0, 0, *parte, 0, 0, 0], &mut []);
            let _ = self.controla([0x21, 0x0A, 0, 0, *parte, 0, 0, 0], &mut []);
        }
        Some(partes.into_iter().map(|p| (p.0, p.2)).collect())
    }

    // Um pedido de 8 bytes; os dados vao ou vem, conforme o proprio pedido
    unsafe fn controla(&mut self, pedido: [u8; 8], dados: &mut [u8]) -> Option<()> {
        let vem = pedido[0] & 0x80 != 0;
        // O pedido fica depois dos dados
        let onde_pedido = self.dados + 0xD00;
        (onde_pedido as *mut [u8; 8]).write_volatile(pedido);
        if !vem { copy_nonoverlapping(dados.as_ptr(), self.dados as *mut u8, dados.len()); }
        let partes = dados.len().div_ceil(self.tam);
        if partes + 2 > PEDACOS { return None; }
        let pedacos = self.pedacos as *mut Pedaco;
        let poe = |i: usize, tipo: u32, tam: usize, vez: usize, onde: u32| {
            let prox = if i == partes + 1 { FIM } else { self.pedacos + (i as u32 + 1) * 32 | EM_ORDEM };
            let ficha = (tam as u32).wrapping_sub(1) << 21 | (vez as u32 & 1) << 19 | self.endereco << 8 | tipo;
            pedacos.add(i).write_volatile([prox, ANDANDO | 3 << 27 | self.lento, ficha, onde, 0, 0, 0, 0]);
        };
        poe(0, PEDIDO, 8, 0, onde_pedido);
        for i in 0..partes {
            let feito = i * self.tam;
            poe(i + 1, if vem { VEM } else { VAI }, self.tam.min(dados.len() - feito), i + 1, self.dados + feito as u32);
        }
        poe(partes + 1, if vem && partes > 0 { VAI } else { VEM }, 0, 1, 0);
        fence(SeqCst);
        let fila = (self.fila + 4) as *mut u32;
        fila.write_volatile(self.pedacos);
        let estado = |i: usize| (pedacos.add(i) as *const u32).add(1).read_volatile();
        let certo = ate(1000, || (0..partes + 2).any(|i| estado(i) & ERROS != 0) || estado(partes + 1) & ANDANDO == 0)
            && (0..partes + 2).all(|i| estado(i) & (ERROS | ANDANDO) == 0);
        fila.write_volatile(FIM);
        espera(2); // ate o controlador passar para a proxima volta
        if !certo { return None; }
        if vem { copy_nonoverlapping(self.dados as *const u8, dados.as_mut_ptr(), dados.len()); }
        Some(())
    }
}

impl Aparelho {
    unsafe fn pergunta(&mut self) {
        self.pedaco.write_volatile([FIM, ANDANDO | self.jeito, self.ficha | self.vez << 19, self.relato, 0, 0, 0, 0]);
        fence(SeqCst);
        self.fila.write_volatile(self.pedaco as u32);
    }
}

/// O timer bateu. Nao espera nem pede memoria.
pub fn atende() {
    if !PRONTOS.load(Acquire) { return; }
    for t in unsafe { (*addr_of_mut!(TECLADOS)).iter_mut() } {
        unsafe {
            let estado = (t.pedaco as *const u32).add(1).read_volatile();
            if t.jeito == 0 || estado & ANDANDO != 0 { continue; }
            fence(SeqCst);
            if estado & ERROS & !(1 << 19) != 0 {
                // O mais comum e terem tirado o teclado: ele fica quieto, com tudo solto
                t.teclas.solta_tudo();
                t.jeito = 0;
                continue;
            }
            // Quantos bytes vieram, menos um
            let n = (estado as usize + 1 & 0x7FF).min(RELATO);
            t.teclas.chegou(&(t.relato as *const [u8; RELATO]).read_volatile()[..n]);
            t.vez ^= 1;
            t.pergunta();
        }
    }
}
