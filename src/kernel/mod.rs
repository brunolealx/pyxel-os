// Kernel proprio do Pyxel: sai da UEFI e assume a maquina. Escreve na janela e na serial.
// Tudo e dele: processador, memoria, timer, teclado, tela, rede, disco e energia.
use alloc::string::String;
use core::arch::asm;
use core::fmt;
use core::ptr::{addr_of, addr_of_mut};

use crate::{cor, print_str, tela, Handle, Sistema, SystemTable, AMARELO, BRANCO, CIANO, VERDE};

mod apic;
mod casa;
mod certificado;
mod controlador;
mod cripto;
mod der;
mod disco;
mod dns;
mod ehci;
mod filas;
mod modelo;
mod ohci;
mod energia;
mod falhas;
mod formatos;
mod guardados;
mod http;
mod instala;
mod internet;
mod interrupcoes;
pub mod janela;
mod linux;
mod memoria;
mod monte;
mod mouse;
mod nvme;
mod pacote;
mod paginas;
mod pci;
mod pendrive;
mod portas;
mod programa;
mod provas;
mod raizes;
pub mod rede;
mod relogio;
pub mod serial;
mod sorte;
mod tarefas;
mod teclado;
mod terminal;
mod tls;
pub mod tomadas;
mod usb;
mod uhci;
mod virtio;
mod xhci;

use provas::Prova;

// A primeira pagina e a guarda: sai do mapa, e uma pilha que estoura bate nela
const PILHA_TAM: usize = 64 * 1024;
#[repr(C, align(4096))]
struct Pilha { guarda: [u8; 4096], uso: [u8; PILHA_TAM] }
static mut PILHA: Pilha = Pilha { guarda: [0; 4096], uso: [0; PILHA_TAM] };

fn guarda_da_pilha() -> u64 { addr_of!(PILHA) as u64 }
fn guardas() -> impl Iterator<Item = u64> { tarefas::guardas().chain([guarda_da_pilha()]) }

// Serial sempre, e a janela quando ja estiver aberta
pub fn escreve(texto: fmt::Arguments) {
    let _ = fmt::write(&mut serial::Serial, texto);
    janela::escreve(texto);
    let _ = fmt::write(unsafe { &mut *addr_of_mut!(LINHA) }, texto);
}

/// O que um programa de Linux escreve, com as ordens de terminal dele. Devolve o que o terminal responde.
fn escreve_do_linux(bytes: &[u8], desce: bool) -> alloc::vec::Vec<u8> {
    serial::bytes(bytes);
    let r = janela::programa(bytes, desce);
    let l = unsafe { &mut *addr_of_mut!(LINHA) };
    // Com ordens de terminal no meio, nao da para refazer a linha depois
    match core::str::from_utf8(bytes) { Ok(s) if !bytes.contains(&27) => { let _ = fmt::Write::write_str(l, s); } _ => (l.tam, l.x) = (0, 0) }
    r
}

fn larga_programa() {
    if janela::larga_programa() { let _ = fmt::Write::write_str(&mut serial::Serial, "\x1b[?1049l\x1b[?2004l\x1b[?25h\x1b[r\x1b[0m"); }
}

// A linha que ainda nao terminou, e a cor de cada letra: o que um programa escreve de tras aparece
// acima dela. Cabe a maior linha que o terminal aceita.
const LINHA_MAX: usize = 600;
struct Linha { letras: [(char, u32); LINHA_MAX], tam: usize, x: usize }
static mut LINHA: Linha = Linha { letras: [('\0', 0); LINHA_MAX], tam: 0, x: 0 };

impl fmt::Write for Linha {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let cor = janela::cor_atual();
        for c in s.chars() {
            match c {
                '\n' => (self.tam, self.x) = (0, 0),
                '\r' => self.x = 0,
                '\x08' => self.x = self.x.saturating_sub(1),
                // Comprida demais para refazer: esquece o comeco dela
                c => {
                    if self.x == LINHA_MAX { (self.tam, self.x) = (0, 0); }
                    self.letras[self.x] = (c, cor);
                    self.x += 1;
                    self.tam = self.tam.max(self.x);
                }
            }
        }
        Ok(())
    }
}

#[macro_export]
macro_rules! escreve { ($($a:tt)*) => { $crate::kernel::escreve(format_args!($($a)*)) }; }

// O mesmo, e pula linha
#[macro_export]
macro_rules! diz { ($($a:tt)*) => { $crate::kernel::escreve(format_args!("{}\n", format_args!($($a)*))) }; }

fn linha_aberta() -> String {
    let l = unsafe { &*addr_of!(LINHA) };
    l.letras[..l.tam].iter().map(|l| l.0).collect()
}

/// Escreve uma linha inteira acima da que esta sendo escrita
fn por_cima(cor: u32, texto: &str) {
    let l = unsafe { &*addr_of!(LINHA) };
    let (letras, tam, x) = (l.letras[..l.tam].to_vec(), l.tam, l.x);
    let antes = janela::cor_atual();
    escreve!("{}{}", " ".repeat(tam - x), "\x08 \x08".repeat(tam));
    janela::cor(cor);
    diz!("{texto}");
    for parte in letras.chunk_by(|a, b| a.1 == b.1) {
        janela::cor(parte[0].1);
        escreve!("{}", parte.iter().map(|l| l.0).collect::<String>());
    }
    escreve!("{}", "\x08".repeat(tam - x));
    janela::cor(antes);
}

struct Partida { mapa: memoria::Mapa, quadro: Option<tela::Quadro>, prova: Prova }

pub fn para() -> ! {
    loop { unsafe { asm!("cli", "hlt", options(nomem, nostack)); } }
}

// O que o resto do sistema pede quando quem manda e o kernel

pub fn muda_cor(c: usize) {
    janela::cor(match c { VERDE => janela::VERDE, CIANO => janela::CIANO, AMARELO => janela::AMARELO, _ => janela::NORMAL });
}
pub fn limpa() { janela::limpa(); }
/// Limpa tambem o terminal de quem estiver na serial
fn limpa_tudo() {
    let _ = fmt::Write::write_str(&mut serial::Serial, "\x1b[2J\x1b[H");
    janela::limpa();
}
pub fn tamanho() -> (usize, usize) { janela::tamanho() }
pub fn agora() -> u64 { interrupcoes::agora() }
pub fn espera(ms: usize) { interrupcoes::espera(ms as u64); }

/// A proxima tecla, com os codigos que a UEFI daria
pub fn tecla() -> Option<u16> {
    core::iter::from_fn(interrupcoes::letra_pronta).find(|l| *l < teclado::CIMA).map(|l| match l { b'\n' => 13, 127 => 8, l => l as u16 })
}

pub fn le_arquivo(caminho: &str, para: &mut [u8]) -> Option<usize> {
    let (v, _) = disco::le(caminho, para.len())?;
    para[..v.len()].copy_from_slice(&v);
    Some(v.len())
}

/// Se o kernel da conta deste computador: tem que saber usar a tela e a rede dele.
/// Senao, o Pyxel fica na UEFI, que tem os drivers do fabricante.
///
/// Em um computador de verdade isso ainda e uma escolha da pessoa, com o comando `kernel`: la os drivers
/// nao foram testados, e um teclado que ele nao conheca deixaria a pessoa sem saida.
pub fn da_conta() -> bool { tela::quadro().is_some_and(|q| janela::serve(&q)) && maquina_virtual() && rede::existe() }

fn maquina_virtual() -> bool { core::arch::x86_64::__cpuid(1).ecx & 1 << 31 != 0 }

/// Pergunta ate a resposta ser sim, por no maximo `ms`, sem ceder a vez
fn ate(ms: u64, mut pronto: impl FnMut() -> bool) -> bool {
    let fim = interrupcoes::agora() + ms;
    loop {
        if pronto() { return true; }
        if interrupcoes::agora() > fim { return false; }
        core::hint::spin_loop();
    }
}

/// Registradores de uma placa que ficam na memoria
#[derive(Clone, Copy)]
struct Registros(u64);
impl Registros {
    unsafe fn novos(inicio: u64, tam: u64) -> Self { paginas::garante(inicio, tam); Registros(inicio) }
    unsafe fn le(&self, onde: u64) -> u32 { ((self.0 + onde) as *const u32).read_volatile() }
    unsafe fn poe(&self, onde: u64, v: u32) { ((self.0 + onde) as *mut u32).write_volatile(v) }
}

// So volta se o pedido nao fizer sentido ou se ainda der para continuar na UEFI
pub fn comando(sis: &Sistema, resto: &[u8]) {
    let &Sistema::Uefi(st, imagem) = sis else { return };
    let Some(prova) = Prova::le(resto) else {
        print_str(sis, "  Use: kernel, ou kernel com um teste:\r\n  ");
        print_str(sis, provas::NOMES);
        print_str(sis, "\r\n");
        return;
    };
    cor(sis, AMARELO);
    print_str(sis, "  Saindo da UEFI. Para voltar, reinicie.\r\n");
    let quadro = tela::quadro();
    energia::anota(st);
    modelo::anota(st);
    terminal::sem_tecla(resto.is_empty() && !da_conta());
    interrupcoes::mede_ciclos(unsafe { &*st.boot_services });
    if quadro.is_none() { print_str(sis, "  Sem memoria de video: daqui em diante o\r\n  Pyxel escreve so na porta serial.\r\n"); }
    cor(sis, BRANCO);
    let Some(mapa) = sai_da_uefi(st, imagem) else {
        print_str(sis, "  Pyxel: Nao consegui ler o mapa de memoria.\r\n");
        return;
    };
    serial::liga();
    diz!("\n[kernel] fora da UEFI");
    let partida = Partida { mapa, quadro, prova };
    unsafe {
        falhas::instala(0);
        diz!("[kernel] GDT, TSS e IDT proprias");
        // `assume` copia a partida antes de a pilha antiga ser reaproveitada
        asm!(
            "mov rsp, {topo}", "xor ebp, ebp", "call {assume}", "ud2",
            topo = in(reg) guarda_da_pilha() + size_of::<Pilha>() as u64,
            assume = sym assume, in("rdi") &partida, options(noreturn),
        );
    }
}

// None so antes da primeira tentativa: depois dela a UEFI ja pode ter desligado partes
fn sai_da_uefi(st: &SystemTable, imagem: Handle) -> Option<memoria::Mapa> {
    let bs = unsafe { &*st.boot_services };
    // O mapa pode mudar entre ler e sair; ai a UEFI recusa a chave e e preciso ler de novo
    for tentativa in 0..8 {
        let (mut tam, mut chave, mut passo, mut versao) = (memoria::TAM, 0, 0, 0);
        if (bs.get_memory_map)(&mut tam, memoria::guarda(), &mut chave, &mut passo, &mut versao) != 0 {
            if tentativa == 0 { return None; }
            break;
        }
        if (bs.exit_boot_services)(imagem, chave) == 0 {
            unsafe { asm!("cli", options(nomem, nostack)); }
            return Some(memoria::Mapa { tam, passo });
        }
    }
    serial::liga();
    diz!("Pyxel: a UEFI nao deixou sair. Reinicie.");
    para()
}

fn mb(quadros: usize) -> usize { quadros >> 8 }

unsafe extern "sysv64" fn assume(partida: *const Partida) -> ! {
    let Partida { mapa, quadro, prova } = partida.read();
    diz!("[kernel] pilha propria");
    memoria::instala(&mapa);
    paginas::instala(&mapa, quadro.as_ref(), guardas());
    falhas::instala(paginas::ALTO);
    tarefas::instala();
    linux::instala();
    diz!("[kernel] tabelas de pagina proprias");
    let antes = memoria::livres();
    memoria::recupera(&mapa);
    let recuperados = memoria::livres() - antes;
    let aberta = quadro.as_ref().is_some_and(|q| janela::abre(q));
    diz!("[memoria] {} MB livres, {} MB deles recuperados da UEFI", mb(memoria::livres()), mb(recuperados));
    match quadro {
        Some(q) => diz!("[tela] {}, {}x{}, {} pixels por linha, formato {}, {} KB em {:#x}", if aberta { "janela aberta" } else { "formato que ainda nao sei usar" }, q.largura, q.altura, q.por_linha, q.formato, q.tamanho >> 10, q.base),
        None => diz!("[tela] nenhuma; so a serial"),
    }
    asm!("int3");
    if interrupcoes::instala() {
        diz!("[kernel] timer e teclado proprios");
    } else {
        diz!("[kernel] o timer nao respondeu: sem contagem de tempo");
    }
    usb::instala();
    diz!("Pyxel no comando.");
    prova.roda(&mapa);
    terminal::abre(&mapa, prova == Prova::Nenhuma)
}
