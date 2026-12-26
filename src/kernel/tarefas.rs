// Tarefas: a 0 e o terminal, e as outras sao programas. O processador e um so, e passa de uma para
// outra quando a vez acaba ou quando ela espera algo. Dentro do kernel ninguem e interrompido por outra
// tarefa: a troca so acontece em `cede`, e quem chama nao pode estar no meio de uma mudanca.
//
// Um programa do Linux pode ter varios fios (threads): cada fio e uma tarefa, e o `grupo` diz qual e a primeira
// dele. O que e do programa inteiro, como a memoria e o nome, fica na primeira, que so solta a vaga no fim.
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::arch::{asm, global_asm};
use core::mem::{size_of, take};
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

use super::paginas::{self, Espaco};
use super::guardados::{self, Pedido};
use super::falhas::Quadro;
use super::{falhas, interrupcoes, janela, linux, tomadas, usb};
use crate::{diz, escreve};

const TERMINAL: usize = 0;
pub const MAX: usize = 64;
pub const PROGRAMAS_MAX: usize = 15;
const VEZ: u64 = 5; // batidas do timer, que sao de 1 ms
const LINHA_MAX: usize = 200; // de um programa que esta atras

// Uma pilha do kernel para cada programa. A primeira pagina e a guarda, como na do terminal.
const PILHA_TAM: usize = 32 * 1024;
#[repr(C, align(4096))]
struct Pilha { guarda: [u8; 4096], uso: [u8; PILHA_TAM] }
static mut PILHAS: [Pilha; MAX - 1] = [const { Pilha { guarda: [0; 4096], uso: [0; PILHA_TAM] } }; MAX - 1];

fn pilha(i: usize) -> u64 { addr_of!(PILHAS) as u64 + ((i - 1) * size_of::<Pilha>()) as u64 }
pub fn guardas() -> impl Iterator<Item = u64> { (1..MAX).map(pilha) }

#[derive(Clone, Copy)]
pub enum Espera {
    Nada,
    Ate(u64),
    Letra,
    /// Voltar a ser quem usa o teclado e a tela
    Frente,
    /// O terminal mexer no disco por ela
    Disco,
    Arquivos,
    /// Outro fio do programa acordar esta, ou chegar a hora
    Fio(u64),
    /// Mais nada: a primeira do grupo terminou antes dos outros fios
    Nunca,
    /// O filho largar a memoria emprestada
    Vfork(u64),
    /// Algo mudar depois desta versao, ate esta hora, ou chegar uma letra
    Mudanca(u64, u64, bool),
}

#[derive(Clone, Copy)]
pub enum Fim { Saiu(u8), Sinal(u8), Parado, Errou }

// A memoria pode sobreviver ao pai que a emprestou no vfork.
pub struct Memoria { espaco: Espaco, usos: usize, pub monte_fim: u64, pub mapeando: u64 }
impl Memoria { const VAZIA: Self = Self { espaco: Espaco::VAZIO, usos: 0, monte_fim: 0, mapeando: 0 }; }
static mut MEMORIAS: [Memoria; MAX] = [const { Memoria::VAZIA }; MAX];
fn memoria(i: usize) -> &'static mut Memoria { unsafe { &mut *addr_of_mut!(MEMORIAS[i]) } }
pub fn mapa() -> &'static mut Memoria { memoria(programa().vm) }
fn livre() -> Option<usize> { (1..MAX).find(|&i| memoria(i).usos == 0) }

static EVENTOS: AtomicU64 = AtomicU64::new(0);
pub fn mudou() { EVENTOS.fetch_add(1, Relaxed); }
pub fn versao() -> u64 { EVENTOS.load(Relaxed) }
/// `versao` e a de antes de olhar: o que mudou desde entao nao se perde
pub fn espera_mudanca(versao: u64, fim: u64, letra: bool) { cede(Espera::Mudanca(versao, fim, letra)); }

// Os registradores de conta (x87 e SSE). O kernel nao usa, mas cada programa tem os seus.
#[repr(C, align(16))]
struct Fpu([u8; 512]);
impl Fpu {
    const fn nova() -> Self {
        let mut f = [0; 512];
        // Como o processador liga: todos os erros de conta calados
        (f[0], f[1], f[24], f[25]) = (0x7F, 0x03, 0x80, 0x1F);
        Fpu(f)
    }
}

pub struct Tarefa {
    viva: bool,
    grupo: usize,
    pub nome: String,
    espera: Espera,
    rsp: u64,
    vm: usize,
    pub familia: usize,
    fpu: Fpu,
    pub linux: Option<Box<linux::Estado>>,
    pub fio: linux::Fio,
    pub cor: u32,
    /// Se ela tem uma pasta em `dados`
    pub guarda: bool,
    // O que ela escreveu atras e ainda nao virou uma linha inteira
    linha: String,
    // Em que parte de uma ordem de terminal ela esta, quando escreve atras
    escape: u8,
    // O que ela quer do disco, e o que veio. Ficam aqui porque ela pode ser parada enquanto espera.
    pub pedido: Option<Pedido>,
    pub resposta: Option<guardados::Resultado>,
    // Nunca se repete, para uma resposta atrasada nao ir para outra na mesma vaga
    pub numero: u64,
}
impl Tarefa {
    const fn nova() -> Self {
        Tarefa {
            viva: false, grupo: 0, nome: String::new(), espera: Espera::Nada, rsp: 0, vm: 0, familia: 0, fpu: Fpu::nova(),
            linux: None, fio: linux::Fio::NOVO, cor: janela::NORMAL, guarda: false, linha: String::new(), escape: 0, pedido: None, resposta: None, numero: 0,
        }
    }
}

static mut TAREFAS: [Tarefa; MAX] = {
    let mut t = [const { Tarefa::nova() }; MAX];
    t[TERMINAL].viva = true;
    t
};
static ATUAL: AtomicUsize = AtomicUsize::new(TERMINAL);
// Quem usa o teclado e a tela
static FRENTE: AtomicUsize = AtomicUsize::new(TERMINAL);
// Pedidos das interrupcoes, atendidos na proxima troca
static VENCEU: AtomicBool = AtomicBool::new(false);
static PARAR: AtomicBool = AtomicBool::new(false);
static PARA_TRAS: AtomicBool = AtomicBool::new(false);
// Os Ctrl+C seguidos no modo cru
static DESDE: AtomicU64 = AtomicU64::new(0);
static VEZES: AtomicU64 = AtomicU64::new(0);
static FORCA: AtomicBool = AtomicBool::new(false);
static GASTO: AtomicU64 = AtomicU64::new(0);
static NUMERO: AtomicU64 = AtomicU64::new(0);

pub(super) fn tarefa(i: usize) -> &'static mut Tarefa { unsafe { &mut *addr_of_mut!(TAREFAS[i]) } }
pub fn todas() -> impl Iterator<Item = &'static mut Tarefa> { (1..MAX).map(tarefa).filter(|t| t.viva) }
pub fn atual() -> &'static mut Tarefa { tarefa(ATUAL.load(Relaxed)) }
pub(super) fn grupo() -> usize { atual().grupo }
/// O que e do programa inteiro, e nao so do fio que esta rodando
pub fn programa() -> &'static mut Tarefa { tarefa(grupo()) }
/// Os fios do programa que esta rodando, com o proprio
pub fn fios() -> impl Iterator<Item = &'static mut Tarefa> { let g = grupo(); todas().filter(move |t| t.grupo == g && !matches!(t.espera, Espera::Nunca)) }
/// O programa de que a tarefa `t` e um fio
pub fn programa_de(t: &Tarefa) -> &'static Tarefa { tarefa(t.grupo) }
pub fn no_terminal() -> bool { ATUAL.load(Relaxed) == TERMINAL }
pub fn familia() -> usize { programa().familia }
pub fn processos(f: usize) -> impl Iterator<Item = usize> {
    (1..MAX).filter(move |&i| tarefa(i).viva && tarefa(i).grupo == i && tarefa(i).familia == f)
}
pub fn na_frente() -> bool { familia() == FRENTE.load(Relaxed) }

// `troca` guarda uma tarefa na pilha dela e retoma a outra. Uma nova comeca por `pyxel_retoma`, com o
// quadro que `comeca` montou.
global_asm!(
    "pyxel_troca:", // rdi = onde guardar a pilha desta, rsi = a pilha da outra
    "push rbx", "push rbp", "push r12", "push r13", "push r14", "push r15",
    "mov [rdi], rsp",
    "mov rsp, rsi",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop rbp", "pop rbx",
    "ret",
);
extern "sysv64" {
    fn pyxel_troca(guarda: *mut u64, outra: u64);
}

/// Prepara o processador para guardar as contas de cada tarefa.
///
/// # Safety
/// Uma vez so, antes do primeiro programa.
pub unsafe fn instala() {
    asm!("mov {t}, cr0", "and {t}, -13", "or {t}, 2", "mov cr0, {t}", t = out(reg) _, options(nostack));
    // Liga o FXSAVE. Desliga o AVX (OSXSAVE) e o FSGSBASE, que `muda` nao guarda: seriam um jeito de um programa mexer em outro.
    asm!("mov {t}, cr4", "or {t}, 0x600", "and {t}, {fora}", "mov cr4, {t}", t = out(reg) _, fora = in(reg) !(1u64 << 18 | 1 << 16), options(nostack));
}

/// O timer bateu
pub fn tique() { if GASTO.fetch_add(1, Relaxed) + 1 >= VEZ { VENCEU.store(true, Relaxed); } }
/// Chegou uma letra: quem espera por ela nao precisa aguardar a vez dos outros acabar
pub fn terminal_na_frente() -> bool { FRENTE.load(Relaxed) == TERMINAL }
pub fn chegou_letra() { VENCEU.store(true, Relaxed); }
/// Ctrl+C e Ctrl+Z. Devolve se havia um programa na frente para receber.
pub fn pede(para_tras: bool) -> bool {
    let i = FRENTE.load(Relaxed);
    if i == TERMINAL { return false; }
    // No modo cru as duas sao letras do programa. Quatro Ctrl+C em dois segundos ainda fecham um que travou.
    if tarefa(i).linux.as_deref().is_some_and(linux::so_letras) {
        if para_tras { return false; }
        let agora = interrupcoes::agora();
        if agora >= DESDE.load(Relaxed) + 2000 { DESDE.store(agora, Relaxed); VEZES.store(0, Relaxed); }
        if VEZES.fetch_add(1, Relaxed) < 3 { return false; }
        FORCA.store(true, Relaxed);
    }
    if para_tras { PARA_TRAS.store(true, Relaxed); } else { PARAR.store(true, Relaxed); }
    VENCEU.store(true, Relaxed);
    true
}

/// O programa foi interrompido, ou terminou de falar com o kernel. Com as interrupcoes desligadas.
pub fn confere_vez() {
    if VENCEU.load(Relaxed) { cede(Espera::Nada); } else { janela::anima(interrupcoes::agora()); }
}

/// Deixa as outras tarefas rodarem, e volta quando chegar a vez desta e o que ela espera tiver acontecido
pub fn cede(espera: Espera) {
    loop {
        // confere_vez tambem chega aqui pela interrupcao do timer, com IF desligada.
        if interrupcoes::ligadas() { tomadas::cuida(); }
        interrupcoes::sem_interrupcoes(|| {
            atual().espera = espera;
            despacha();
        });
        // O terminal pode ter acordado so para cuidar da rede.
        if !no_terminal() || !matches!(espera, Espera::Ate(fim) if interrupcoes::agora() < fim) { break; }
    }
}

fn pronta(i: usize) -> bool {
    let t = tarefa(i);
    let frente = FRENTE.load(Relaxed) == tarefa(t.grupo).familia;
    // Quem cuida do USB e do disco e o terminal, mesmo com um programa na frente
    let rede = i == TERMINAL && tomadas::na_hora();
    let chamado = i == TERMINAL && (rede || tomadas::ha_pedido() || usb::mudou() || guardados::ha_pedido());
    // Um sinal interrompe o que pode demorar para sempre
    let sinal = || linux::sinais::chegou(tarefa(t.grupo).linux.as_deref(), &t.fio);
    t.viva && match t.espera {
        Espera::Nada => true,
        Espera::Ate(fim) => rede || interrupcoes::agora() >= fim || sinal(),
        Espera::Letra => chamado || frente && interrupcoes::tem_letra() || sinal(),
        Espera::Frente => chamado || frente,
        Espera::Disco => t.resposta.is_some(),
        Espera::Arquivos => guardados::livre(),
        Espera::Fio(fim) => t.fio.acordado || interrupcoes::agora() >= fim || sinal(),
        Espera::Nunca => false,
        Espera::Mudanca(v, fim, letra) => EVENTOS.load(Relaxed) != v || interrupcoes::agora() >= fim || letra && frente && interrupcoes::tem_letra() || sinal(),
        Espera::Vfork(pid) => !todas().any(|t| t.numero == pid && t.linux.as_ref().is_some_and(|e| e.processo.emprestado)),
    }
}

// Com as interrupcoes desligadas
fn despacha() {
    let eu = ATUAL.load(Relaxed);
    let outra = loop {
        atende_pedidos();
        janela::anima(interrupcoes::agora());
        if let Some(i) = (1..=MAX).map(|k| (eu + k) % MAX).find(|&i| pronta(i)) { break i; }
        // Ninguem quer o processador. O `sti` so vale depois da instrucao seguinte: nada chega antes do `hlt`.
        if interrupcoes::batendo() {
            unsafe { asm!("sti", "hlt", "cli", options(nomem, nostack)); }
        } else {
            // Sem timer, nada acordaria o processador, nem olharia o USB
            usb::tique();
            unsafe { asm!("sti", "pause", "cli", options(nomem, nostack)); }
        }
    };
    GASTO.store(0, Relaxed);
    VENCEU.store(false, Relaxed);
    if outra != eu { unsafe { muda(eu, outra); } }
}

unsafe fn muda(de: usize, para: usize) {
    let (a, b) = (tarefa(de), tarefa(para));
    asm!("fxsave64 [{}]", in(reg) &mut a.fpu, options(nostack));
    asm!("fxrstor64 [{}]", in(reg) &b.fpu, options(nostack));
    let (antes, depois) = (tarefa(a.grupo).vm, tarefa(b.grupo).vm);
    if antes != depois { memoria(antes).espaco = paginas::troca_espaco(take(&mut memoria(depois).espaco)); }
    let topo = if para == TERMINAL { 0 } else { (pilha(para) + size_of::<Pilha>() as u64) | paginas::ALTO };
    falhas::pilha_das_interrupcoes().write_unaligned(topo);
    linux::muda(topo, &mut a.fio, &b.fio);
    ATUAL.store(para, Relaxed);
    pyxel_troca(&mut a.rsp, b.rsp);
}

fn atende_pedidos() {
    let (parar, para_tras) = (PARAR.swap(false, Relaxed), PARA_TRAS.swap(false, Relaxed));
    let i = FRENTE.load(Relaxed);
    if i == TERMINAL { return; }
    if parar {
        if FORCA.swap(false, Relaxed) { fecha(i, Fim::Parado); return; }
        ctrl_c(i);
    } else if para_tras {
        FRENTE.store(TERMINAL, Relaxed);
        // Para continuar de onde parou, quando voltar
        tarefa(i).linha = super::linha_aberta();
        super::larga_programa();
        janela::cor(janela::AMARELO);
        diz!("\n  [{} foi para tras, com o numero {i}. Para voltar: frente {i}]", tarefa(i).nome);
        janela::cor(janela::NORMAL);
    }
}

// O Ctrl+C e de todos os que usam a tela. Quem nao trata termina; o primeiro da familia leva os outros junto.
fn ctrl_c(i: usize) {
    let grupo = tarefa(i).linux.as_deref().map_or(0, |e| e.tela.grupo);
    let ouve = |j: usize| grupo == 0 || tarefa(j).linux.as_deref().is_some_and(|e| e.processo.grupo == grupo);
    let trata = |j: usize| tarefa(j).linux.as_deref_mut().is_some_and(linux::sinais::interrompe);
    // Insistir fecha tudo, mesmo que o primeiro esteja fora do grupo da frente
    if ouve(i) && !trata(i) || !ouve(i) && tarefa(i).linux.as_deref_mut().is_some_and(linux::sinais::insistiu) { fecha(i, Fim::Parado); return; }
    let meu = grupo_de(ATUAL.load(Relaxed));
    let mut eu = false;
    for j in processos(i).filter(|&j| j != i && ouve(j)) {
        if trata(j) { continue; }
        // Fechar o que esta rodando nao volta: fica por ultimo
        if j == meu { eu = true; } else { fecha(j, Fim::Sinal(2)); }
    }
    if eu { fecha(meu, Fim::Sinal(2)); }
}
fn grupo_de(i: usize) -> usize { tarefa(i).grupo }

/// Um lugar para mais um programa
pub fn vaga() -> Option<usize> { if abertas().count() < PROGRAMAS_MAX { livres().next() } else { None } }
fn livres() -> impl DoubleEndedIterator<Item = usize> { (1..MAX).filter(|&i| !tarefa(i).viva) }

// Monta a pilha da vaga `i`: o que `pyxel_troca` tira, e depois o caminho de volta de uma chamada
unsafe fn comeca(i: usize, quadro: Quadro) -> u64 {
    let rsp = pilha(i) + (size_of::<Pilha>() - size_of::<Quadro>() - 7 * 8) as u64;
    (rsp as *mut [u64; 7]).write([0, 0, 0, 0, 0, 0, falhas::pyxel_retoma as *const () as u64]);
    ((rsp + 7 * 8) as *mut Quadro).write(quadro);
    rsp
}

/// O programa que esta montado na faixa dos programas vira a tarefa `i`.
///
/// # Safety
/// `i` veio de `vaga`, e os enderecos sao do programa.
pub unsafe fn abre(i: usize, nome: &str, inicio: u64, pilha_dele: u64, texto: u64, tam: u64, monte: u64, linux: Option<Box<linux::Estado>>, guarda: bool) {
    tomadas::prepara();
    let rsp = comeca(i, Quadro::comeco(inicio, pilha_dele, texto, tam));
    let numero = NUMERO.fetch_add(1, Relaxed) + 1;
    let mut linux = linux;
    if let Some(e) = &mut linux { e.processo.grupo = numero; e.processo.sessao = numero; }
    // Ha no maximo uma memoria por programa vivo.
    let vm = livre().unwrap_or(i);
    *memoria(vm) = Memoria { espaco: paginas::troca_espaco(Espaco::VAZIO), usos: 1, monte_fim: monte, mapeando: 0 };
    *tarefa(i) = Tarefa { viva: true, grupo: i, familia: i, vm, nome: String::from(nome), rsp, linux, guarda, numero, ..Tarefa::nova() };
}

/// Mais um fio para o programa que esta rodando. Ele comeca de onde o `quadro` diz, com as mesmas contas deste.
pub fn abre_fio(quadro: Quadro, fio: linux::Fio) -> Option<usize> {
    // Do fim: os numeros baixos sao os que a pessoa digita. E sobram vagas para os outros programas.
    if livres().count() <= PROGRAMAS_MAX { return None; }
    let i = livres().next_back()?;
    let mut nome = String::new();
    nome.try_reserve_exact(programa().nome.len()).ok()?;
    nome.push_str(&programa().nome);
    let rsp = unsafe { comeca(i, quadro) };
    let t = tarefa(i);
    *t = Tarefa { viva: true, grupo: grupo(), familia: familia(), nome, rsp, fio, guarda: programa().guarda, numero: NUMERO.fetch_add(1, Relaxed) + 1, ..Tarefa::nova() };
    // As contas so mudam quando um programa roda: ainda sao as deste
    unsafe { asm!("fxsave64 [{}]", in(reg) &mut t.fpu, options(nostack)); }
    Some(i)
}

// Publicado de uma vez, so depois de copiar tudo que pode falhar.
pub fn abre_filho(q: Quadro, fio: linux::Fio, e: Box<linux::Estado>, copia: Option<Espaco>) -> Result<u64, i64> {
    let vm = if copia.is_some() { livre() } else { Some(programa().vm) };
    let Some((vm, i)) = vm.and_then(|v| abre_fio(q, fio).map(|t| (v, t))) else {
        if let Some(c) = copia { paginas::solta(c); }
        e.arquivos.fecha();
        return Err(11);
    };
    if let Some(espaco) = copia {
        *memoria(vm) = Memoria { espaco, usos: 1, monte_fim: mapa().monte_fim, mapeando: 0 };
    } else { memoria(vm).usos += 1; }
    let t = tarefa(i);
    t.grupo = i;
    t.vm = vm;
    t.linux = Some(e);
    Ok(t.numero)
}

/// O exec montou uma memoria nova na faixa dos programas, e a `velha` saiu dela. Os outros fios acabam aqui.
pub fn assume_memoria(velha: Espaco, monte: u64) {
    let (eu, g) = (ATUAL.load(Relaxed), grupo());
    for k in 1..MAX { if k != eu && tarefa(k).viva && tarefa(k).grupo == g { descarta_fio(k); } }
    let v = programa().vm;
    let m = memoria(v);
    if m.mapeando == atual().numero { m.mapeando = 0; }
    if m.usos > 1 {
        // Era a do pai, que volta a ficar guardada
        m.usos -= 1;
        m.espaco = velha;
        let novo = livre().expect("ha uma memoria por programa vivo");
        *memoria(novo) = Memoria { espaco: Espaco::VAZIO, usos: 1, monte_fim: monte, mapeando: 0 };
        programa().vm = novo;
    } else {
        paginas::solta(velha);
        m.monte_fim = monte;
    }
}

fn no_mapa<T>(vm: usize, faz: impl FnOnce() -> T) -> T {
    if programa().vm == vm { return faz(); }
    interrupcoes::sem_interrupcoes(|| unsafe {
        let antes = paginas::troca_espaco(take(&mut memoria(vm).espaco));
        let r = faz();
        memoria(vm).espaco = paginas::troca_espaco(antes);
        r
    })
}

pub fn escreve_no_filho(pid: u64, onde: u64, bytes: &[u8]) -> Result<(), i64> {
    let vm = todas().find(|t| t.numero == pid).ok_or(3)?.vm;
    no_mapa(vm, || super::programa::poe_no_programa(onde, bytes)).ok_or(14)
}

fn descarta_fio(i: usize) {
    let t = tarefa(i);
    guardados::sai(t.numero);
    let m = memoria(tarefa(t.grupo).vm);
    if m.mapeando == t.numero { m.mapeando = 0; }
    (t.pedido, t.resposta) = (None, None);
    t.fio = linux::Fio::NOVO;
    if t.grupo != i { t.nome = String::new(); }
    t.viva = false;
}

/// So o fio que esta rodando termina. O ultimo leva o programa junto.
pub fn fecha_fio(codigo: u8) -> ! {
    if fios().count() == 1 { fecha_atual(Fim::Saiu(codigo)); }
    let i = ATUAL.load(Relaxed);
    let t = tarefa(i);
    (t.pedido, t.resposta) = (None, None);
    t.fio = linux::Fio::NOVO;
    unsafe { asm!("cli", options(nomem, nostack)); }
    if t.grupo == i { t.espera = Espera::Nunca; } else { t.nome = String::new(); t.viva = false; }
    despacha();
    unreachable!("um fio terminado voltou a rodar");
}

/// O programa que esta rodando termina
pub fn fecha_atual(fim: Fim) -> ! {
    fecha(grupo(), fim);
    unreachable!()
}

/// Termina um programa. Se for o que esta rodando, nao volta.
pub fn fecha(i: usize, fim: Fim) {
    let eu = ATUAL.load(Relaxed);
    if i == tarefa(i).familia {
        for j in processos(i).filter(|&j| j != i) { termina(j, Fim::Sinal(9)); }
    }
    termina(i, fim);
    if !tarefa(eu).viva {
        unsafe { asm!("cli", options(nomem, nostack)); }
        despacha();
        unreachable!("um programa terminado voltou a rodar");
    }
}

fn termina(i: usize, fim: Fim) {
    tomadas::fecha_do(tarefa(i).numero);
    if !matches!(fim, Fim::Parado) { solta_linha(i); }
    if tarefa(i).linux.is_some() { linux::processos::termina(i, fim); }
    let v = tarefa(i).vm;
    let montada = programa().vm == v;
    if memoria(v).usos > 1 {
        no_mapa(v, || {
            for t in todas().filter(|t| t.grupo == i) {
                if t.fio.tid != 0 { let _ = super::programa::poe_no_programa(t.fio.tid, &[0; 4]); }
            }
        });
    }
    for k in 1..MAX {
        if tarefa(k).viva && tarefa(k).grupo == i { descarta_fio(k); }
    }
    let m = memoria(v);
    m.usos -= 1;
    if m.usos == 0 {
        if montada { unsafe { paginas::limpa_usuario(); } } else { paginas::solta(take(&mut m.espaco)); }
    }
    let t = tarefa(i);
    if let Some(e) = t.linux.take() { e.arquivos.fecha(); drop(e.imagem); linux::elf::limpa(); }
    if t.familia != i { t.nome = String::new(); t.linha = String::new(); return; }
    t.linha = String::new();
    let nome = take(&mut t.nome);
    if FRENTE.load(Relaxed) == i {
        super::larga_programa();
        janela::cor(janela::AMARELO);
        match fim {
            Fim::Saiu(0) => {}
            Fim::Sinal(s) => diz!("  [{nome} terminou com o codigo {}]", 128 + s),
            Fim::Saiu(n) => diz!("  [{nome} terminou com o codigo {n}]"),
            Fim::Parado => diz!("\n  [{nome} parado]"),
            Fim::Errou => diz!("  [{nome} parado; o kernel continua]"),
        }
        janela::cor(janela::NORMAL);
        FRENTE.store(TERMINAL, Relaxed);
    } else {
        super::por_cima(janela::AMARELO, &match fim {
            Fim::Saiu(0) => format!("  [{i} {nome} terminou]"),
            Fim::Sinal(s) => format!("  [{i} {nome} terminou com o codigo {}]", 128 + s),
            Fim::Saiu(n) => format!("  [{i} {nome} terminou com o codigo {n}]"),
            Fim::Parado => format!("  [{i} {nome} parado]"),
            Fim::Errou => format!("  [{i} {nome} parado; o kernel continua]"),
        });
    }
}

/// O programa que esta rodando escreveu
pub fn escreve(texto: &str) {
    if na_frente() { escreve!("{texto}"); return; }
    let i = grupo();
    for c in texto.chars() {
        let linha = &mut programa().linha;
        match c {
            '\n' => solta_linha(i),
            '\r' => linha.clear(),
            '\x08' => { linha.pop(); }
            c => {
                linha.push(c);
                if linha.len() >= LINHA_MAX { solta_linha(i); }
            }
        }
    }
}

/// O que um programa de Linux escreve. Atras, so o texto: as ordens de terminal nao fazem sentido em uma linha solta.
pub fn escreve_do_linux(b: &[u8], desce: bool) -> Vec<u8> {
    if na_frente() { return super::escreve_do_linux(b, desce); }
    let mut limpo = String::new();
    let onde = &mut programa().escape;
    for c in String::from_utf8_lossy(b).chars() {
        // 1: veio um ESC; 2: uma ordem, ate a letra dela; 3: uma frase, ate um BEL ou outro ESC
        *onde = match (*onde, c) {
            (_, '\x1b') => 1,
            (1, '[') => 2,
            (1, ']' | 'P' | '_' | '^') => 3,
            (1, _) | (2, '@'..='~') | (3, '\x07') => 0,
            (n @ 2..=3, _) => n,
            (_, c) => { if c == '\t' { limpo.push(' '); } else if !c.is_control() || matches!(c, '\n' | '\r' | '\x08') { limpo.push(c); } 0 }
        };
    }
    escreve(&limpo);
    Vec::new()
}

// Linhas vazias nao fazem falta la em cima
fn solta_linha(i: usize) {
    let t = tarefa(i);
    let linha = take(&mut t.linha);
    if !linha.trim().is_empty() { super::por_cima(t.cor, &format!("  [{i} {}] {}", t.nome, linha.trim())); }
}

/// Espera uma letra para o programa que esta rodando
pub fn letra() -> u8 { letra_ou(|| false).unwrap() }
/// A letra, ou nada se `desiste` disser que sim
pub fn letra_ou(desiste: impl Fn() -> bool) -> Option<u8> {
    if !na_frente() {
        let i = grupo();
        super::por_cima(janela::AMARELO, &format!("  [{i} {}] espera voce digitar. Use: frente {i}", atual().nome));
    }
    loop {
        // Entre a letra chegar e a vez deste programa, ele pode ter ido para tras
        if na_frente() { if let Some(l) = interrupcoes::letra_pronta() { return Some(l); } }
        if desiste() { return None; }
        cede(Espera::Letra);
    }
}

/// Entrega o teclado e a tela ao programa `i`, e espera ele devolver. So o terminal chama.
pub fn leva_para_frente(i: usize) {
    let t = tarefa(i);
    PARAR.store(false, Relaxed);
    PARA_TRAS.store(false, Relaxed);
    janela::cor(t.cor);
    let linha = take(&mut t.linha);
    escreve!("{linha}");
    drop(linha);
    FRENTE.store(i, Relaxed);
    // Quem desenha a tela toda precisa desenhar de novo
    linux::sinais::tela_mudou(i);
    while !na_frente() {
        cede(Espera::Frente);
        usb::cuida();
        guardados::atende();
        tomadas::atende();
    }
}

pub fn aberto(i: usize) -> bool { (1..MAX).contains(&i) && tarefa(i).viva && tarefa(i).grupo == i && tarefa(i).familia == i }

/// Numero, nome, quadros de memoria e o que esta fazendo
pub fn abertas() -> impl Iterator<Item = (usize, &'static str, usize, &'static str)> {
    (1..MAX).filter(|&i| aberto(i)).map(|i| {
        let t = tarefa(i);
        let faz = match t.espera { Espera::Ate(_) => "dormindo", Espera::Letra => "espera voce digitar", Espera::Disco | Espera::Arquivos => "usando o disco", _ => "rodando" };
        // A memoria e da familia toda. Quem divide a do pai nao conta duas vezes.
        let quadros = (1..MAX).filter(|&v| processos(i).any(|j| tarefa(j).vm == v)).map(|v| memoria(v).espaco.quadros).sum();
        (i, t.nome.as_str(), quadros, faz)
    })
}
