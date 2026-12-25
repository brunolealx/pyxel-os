// Kernel proprio do Pyxel: sai da UEFI e assume a maquina. Por enquanto escreve so na serial.
// Ja sao dele: serial, GDT/IDT, pilha, tabelas de pagina, memoria, timer e teclado.
use core::arch::asm;
use core::ptr::addr_of;

use crate::{cor, print_str, serial, tela, Handle, SystemTable, AMARELO, BRANCO};

mod falhas;
mod interrupcoes;
mod memoria;
mod monte;
mod paginas;
mod portas;
mod provas;
pub mod serial;
mod teclado;
mod terminal;

use provas::Prova;

// A primeira pagina e a guarda: sai do mapa, e uma pilha que estoura bate nela
const PILHA_TAM: usize = 64 * 1024;
#[repr(C, align(4096))]
struct Pilha { guarda: [u8; 4096], uso: [u8; PILHA_TAM] }
static mut PILHA: Pilha = Pilha { guarda: [0; 4096], uso: [0; PILHA_TAM] };

fn guarda_da_pilha() -> u64 { addr_of!(PILHA) as u64 }

struct Partida { mapa: memoria::Mapa, quadro: Option<tela::Quadro>, prova: Prova }

pub fn para() -> ! {
    loop { unsafe { asm!("cli", "hlt", options(nomem, nostack)); } }
}

// So volta se o pedido nao fizer sentido ou se ainda der para continuar na UEFI
pub fn comando(st: &SystemTable, imagem: Handle, resto: &[u8]) {
    let Some(prova) = Prova::le(resto) else {
        print_str(st, "  Use: kernel, ou kernel com um teste:\r\n  ");
        print_str(st, provas::NOMES);
        print_str(st, "\r\n");
        return;
    };
    cor(st, AMARELO);
    print_str(st, "  Saindo da UEFI. Daqui em diante o Pyxel\r\n  escreve so na porta serial, e para voltar\r\n  e preciso reiniciar.\r\n");
    cor(st, BRANCO);
    let quadro = tela::quadro();
    let Some(mapa) = sai_da_uefi(st, imagem) else {
        print_str(st, "  Pyxel: Nao consegui ler o mapa de memoria.\r\n");
        return;
    };
    serial::liga();
    serial!("\n[kernel] fora da UEFI");
    let partida = Partida { mapa, quadro, prova };
    unsafe {
        falhas::instala();
        serial!("[kernel] GDT, TSS e IDT proprias");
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
    serial!("Pyxel: a UEFI nao deixou sair. Reinicie.");
    para()
}

fn mb(quadros: usize) -> usize { quadros >> 8 }

unsafe extern "sysv64" fn assume(partida: *const Partida) -> ! {
    let Partida { mapa, quadro, prova } = partida.read();
    serial!("[kernel] pilha propria");
    memoria::instala(&mapa);
    paginas::instala(&mapa, quadro.as_ref(), guarda_da_pilha());
    serial!("[kernel] tabelas de pagina proprias");
    let antes = memoria::livres();
    memoria::recupera(&mapa);
    serial!("[memoria] {} MB livres, {} MB deles recuperados da UEFI", mb(memoria::livres()), mb(memoria::livres() - antes));
    match quadro {
        Some(q) => serial!("[tela] {}x{}, {} pixels por linha, formato {}, {} KB em {:#x}", q.largura, q.altura, q.por_linha, q.formato, q.tamanho >> 10, q.base),
        None => serial!("[tela] nenhuma; so a serial"),
    }
    asm!("int3");
    if interrupcoes::instala() {
        serial!("[kernel] timer e teclado proprios");
    } else {
        serial!("[kernel] o timer nao respondeu: sem contagem de tempo");
    }
    serial!("Pyxel no comando.");
    prova.roda(&mapa);
    terminal::abre(&mapa)
}
