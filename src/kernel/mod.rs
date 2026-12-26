// Kernel proprio do Pyxel: sai da UEFI e assume a maquina. Escreve na janela e na serial.
// Tudo e dele: processador, memoria, timer, teclado, tela, rede, disco e energia.
use core::arch::asm;
use core::fmt;
use core::ptr::addr_of;

use crate::{cor, print_str, tela, Handle, Sistema, SystemTable, AMARELO, BRANCO, CIANO, VERDE};

mod disco;
mod energia;
mod falhas;
mod interrupcoes;
mod janela;
mod memoria;
mod monte;
mod paginas;
mod pci;
mod portas;
mod programa;
mod provas;
mod relogio;
pub mod serial;
mod teclado;
mod terminal;
pub mod virtio;

use provas::Prova;

// A primeira pagina e a guarda: sai do mapa, e uma pilha que estoura bate nela
const PILHA_TAM: usize = 64 * 1024;
#[repr(C, align(4096))]
struct Pilha { guarda: [u8; 4096], uso: [u8; PILHA_TAM] }
static mut PILHA: Pilha = Pilha { guarda: [0; 4096], uso: [0; PILHA_TAM] };

fn guarda_da_pilha() -> u64 { addr_of!(PILHA) as u64 }

// Serial sempre, e a janela quando ja estiver aberta
pub fn escreve(texto: fmt::Arguments) {
    let _ = fmt::write(&mut serial::Serial, texto);
    janela::escreve(texto);
}

#[macro_export]
macro_rules! escreve { ($($a:tt)*) => { $crate::kernel::escreve(format_args!($($a)*)) }; }

// O mesmo, e pula linha
#[macro_export]
macro_rules! diz { ($($a:tt)*) => { $crate::kernel::escreve(format_args!("{}\n", format_args!($($a)*))) }; }

struct Partida { mapa: memoria::Mapa, quadro: Option<tela::Quadro>, prova: Prova }

pub fn para() -> ! {
    loop { unsafe { asm!("cli", "hlt", options(nomem, nostack)); } }
}

// O que o resto do sistema pede quando quem manda e o kernel

pub fn muda_cor(c: usize) {
    janela::cor(match c { VERDE => janela::VERDE, CIANO => janela::CIANO, AMARELO => janela::AMARELO, _ => janela::NORMAL });
}
pub fn limpa() { janela::limpa(); }
pub fn tamanho() -> (usize, usize) { janela::tamanho() }
pub fn espera(ms: usize) { interrupcoes::espera(ms as u64); }

/// A proxima tecla, com os codigos que a UEFI daria
pub fn tecla() -> Option<u16> {
    interrupcoes::letra_pronta().map(|l| match l { b'\n' => 13, 127 => 8, l => l as u16 })
}

pub fn le_arquivo(caminho: &str, para: &mut [u8]) -> Option<usize> {
    let (v, _) = disco::le(caminho, para.len())?;
    para[..v.len()].copy_from_slice(&v);
    Some(v.len())
}

/// Se o kernel da conta deste computador: tem que saber usar a tela e a rede dele.
/// Senao, o Pyxel fica na UEFI, que tem os drivers do fabricante.
pub fn da_conta() -> bool { tela::quadro().is_some_and(|q| janela::serve(&q)) && virtio::existe() }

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
        falhas::instala();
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
    paginas::instala(&mapa, quadro.as_ref(), guarda_da_pilha());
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
    diz!("Pyxel no comando.");
    prova.roda(&mapa);
    terminal::abre(&mapa)
}
