//! Usado por testes/kernel.py: confere as chamadas, e faz o que um programa nao pode fazer.
#![no_std]
#![no_main]
use core::arch::asm;
use core::hint::black_box;
use pyxel::{diz, dorme, escreve, letra, letra_pronta, memoria, tempo, termina};

pyxel::programa!(principal);

// Enderecos dentro de dados: so ficam certos se o kernel fizer as realocacoes
static NOMES: [&str; 3] = ["um", "dois", "tres"];
static mut ZERADA: [u8; 20_000] = [0; 20_000];

fn le(endereco: u64) -> u64 {
    let v;
    unsafe { asm!("mov {}, [{}]", out(reg) v, in(reg) endereco); }
    v
}

fn afunda(n: u64) -> u64 {
    let peso = black_box([n; 32]);
    if n == u64::MAX { 0 } else { afunda(n + 1) + peso[3] }
}

fn chama(numero: u64, a: u64, b: u64) -> i64 {
    let r;
    unsafe { asm!("int 48", inlateout("rax") numero => r, in("rdi") a, in("rsi") b); }
    r
}

fn certo() {
    assert!(black_box(&NOMES).iter().map(|n| n.len()).sum::<usize>() == 10 && NOMES[2] == "tres");
    let z = unsafe { &mut *core::ptr::addr_of_mut!(ZERADA) };
    assert!(z.iter().all(|&b| b == 0));
    z.fill(7);
    let antes = tempo();
    dorme(300);
    assert!((300..800).contains(&(tempo() - antes)), "dormiu errado");
    let (a, b) = (memoria(3 << 20).unwrap(), memoria(5000).unwrap());
    assert!(a.iter().chain(b.iter()).all(|&x| x == 0));
    a.fill(1);
    b.fill(2);
    assert!(a.iter().all(|&x| x == 1) && b.iter().all(|&x| x == 2) && z.iter().all(|&x| x == 7));
    assert!(memoria(1 << 40).is_none() && memoria(usize::MAX).is_none() && memoria(0).is_none());
    assert!(letra_pronta().is_none());
    // O kernel nao pode ler por nos o que nao e nosso, nem dar a volta nos enderecos
    let nosso = NOMES[0].as_ptr() as u64;
    for (p, n) in [(0, 8), (0x10_0000, 8), (nosso, 1 << 40), (nosso, u64::MAX), (u64::MAX - 3, 8), (1 << 63, 8), (0x7FFF_FFFF_F000, 8)] {
        assert!(chama(1, p, n) == -1, "escreveu de {p:#x}");
    }
    assert!(chama(99, 0, 0) == -1 && chama(u64::MAX, 0, 0) == -1);
    escreve("  acentua\u{e7}\u{e3}o\x1b[2J\n".as_bytes());
    diz!("  tudo certo");
}

fn principal(qual: &str) {
    match qual {
        "certo" => certo(),
        "kernel" => { le(0x10_0000); }
        "nulo" => { le(0); }
        "longe" => { le(1 << 63); }
        "codigo" => unsafe { asm!("mov byte ptr [{}], 0", in(reg) certo as fn() as usize) },
        "executa" => unsafe { asm!("call {}", in(reg) &[0xC3u8; 16]) },
        "porta" => unsafe { asm!("out 0x64, al", in("al") 0xFEu8) },
        "cli" => unsafe { asm!("cli") },
        "syscall" => unsafe { asm!("syscall", out("rcx") _, out("r11") _) },
        "passo" => unsafe { asm!("pushfq", "or qword ptr [rsp], 0x100", "popfq", "nop") },
        "falsa" => unsafe { asm!("int 14") },
        "divide" => unsafe { asm!("div {0:e}", in(reg) 0, inout("eax") 1 => _, inout("edx") 0 => _) },
        "pilha" => { black_box(afunda(0)); }
        "panico" => panic!("de proposito"),
        "codigo7" => termina(7),
        "laco" => { diz!("  rodando"); loop { black_box(0); } }
        "dorme" => { diz!("  dormindo"); dorme(u64::MAX); }
        "letra" => { diz!("  esperando"); let l = letra(); diz!("  veio {}", l as char); letra(); }
        _ => diz!("  nao conheco {qual}"),
    }
}
