// Kernel proprio do Pyxel: sai da UEFI e assume a maquina. Por enquanto fala so pela serial.
// Passo 1: serial, mapa de memoria, GDT/IDT. A pilha e as tabelas de pagina ainda sao
// as que a UEFI deixou, dentro da memoria "da UEFI": trocar antes de reaproveitar essa memoria.
use core::arch::asm;

use crate::{cor, print_str, serial, tela, Handle, SystemTable, AMARELO, BRANCO};

mod falhas;
mod memoria;
pub mod serial;

// Endereco sem memoria nenhuma por tras, para provocar erros
const VAZIO: u64 = 0x7FFF_0000_0000;

#[derive(Clone, Copy, PartialEq)]
enum Teste { Nenhum, Pagina, Pilha, Panico }

pub fn para() -> ! {
    loop { unsafe { asm!("cli", "hlt", options(nomem, nostack)); } }
}

// So volta se o pedido nao fizer sentido ou se ainda der para continuar na UEFI
pub fn comando(st: &SystemTable, imagem: Handle, resto: &[u8]) {
    let teste = match resto {
        b"" => Teste::Nenhum,
        b"pagina" => Teste::Pagina,
        b"pilha" => Teste::Pilha,
        b"panico" => Teste::Panico,
        _ => {
            print_str(st, "  Use: kernel, ou kernel com um erro de\r\n  teste: pagina, pilha ou panico\r\n");
            return;
        }
    };
    cor(st, AMARELO);
    print_str(st, "  Saindo da UEFI. Daqui em diante o Pyxel\r\n  fala so pela porta serial, e para voltar\r\n  e preciso reiniciar.\r\n");
    cor(st, BRANCO);
    let quadro = tela::quadro();
    let Some(mapa) = sai_da_uefi(st, imagem) else {
        print_str(st, "  Pyxel: Nao consegui ler o mapa de memoria.\r\n");
        return;
    };
    assume(mapa, quadro, teste)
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

fn assume(mapa: memoria::Mapa, quadro: Option<tela::Quadro>, teste: Teste) -> ! {
    serial::liga();
    serial!("\n[kernel] fora da UEFI");
    unsafe { falhas::instala(); }
    serial!("[kernel] GDT, TSS e IDT proprias");
    let r = mapa.resumo();
    serial!("[memoria] {} trechos, {} MB livres, {} MB da UEFI para recuperar", r.trechos, r.livre >> 20, r.da_uefi >> 20);
    serial!("[memoria] maior trecho livre: {} MB em {:#x}", r.maior >> 20, r.maior_inicio);
    match quadro {
        Some(q) => serial!("[tela] {}x{}, {} pixels por linha, formato {}, {} KB em {:#x}", q.largura, q.altura, q.por_linha, q.formato, q.tamanho >> 10, q.base),
        None => serial!("[tela] nenhuma; so a serial"),
    }
    unsafe { asm!("int3"); }
    serial!("Pyxel no comando.");
    match teste {
        Teste::Nenhum => {}
        Teste::Pagina => unsafe { asm!("mov {0}, [{0}]", inout(reg) VAZIO => _, options(nostack)); },
        // Sem pilha, o processador nao consegue nem entregar o primeiro erro: vira falha dupla
        Teste::Pilha => unsafe { asm!("mov rsp, {}", "push 0", "ud2", in(reg) VAZIO, options(noreturn)); },
        Teste::Panico => panic!("panico de teste"),
    }
    para()
}
