//! Usado por testes/kernel.py: confere as chamadas, e faz o que um programa nao pode fazer.
#![no_std]
#![no_main]
use core::arch::asm;
use core::hint::black_box;
use pyxel::{apaga_arquivo, arquivos, diz, dorme, escreve, grava_arquivo, le_arquivo, letra, letra_pronta, memoria, tempo, termina};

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

// Com outros iguais rodando junto: a memoria, os registradores e as contas tem que ser so deste
fn mistura(n: u64) {
    let z = unsafe { &mut *core::ptr::addr_of_mut!(ZERADA) };
    z.fill(n as u8);
    let meu = n.wrapping_mul(0x0101_0101_0101_0101);
    let (fim, mut voltas) = (tempo() + 3000, 0u64);
    while tempo() < fim {
        let (xmm, reg, x87): (u64, u64, u64);
        unsafe {
            asm!(
                "movq xmm0, {m}", "movq xmm15, {m}", "push {m}", "fild qword ptr [rsp]", "mov r12, {m}",
                "mov ecx, 300000", "2:", "dec ecx", "jnz 2b",
                "fistp qword ptr [rsp]", "pop {f}", "pxor xmm0, xmm15", "movq {x}, xmm0", "movq {x2}, xmm15", "xor {x2}, {m}", "or {x}, {x2}",
                m = in(reg) meu, f = out(reg) x87, x = out(reg) xmm, x2 = out(reg) _, inout("r12") 0u64 => reg, out("ecx") _,
            );
        }
        assert!(xmm == 0 && reg == meu && x87 == meu, "registradores misturados: {xmm:#x} {reg:#x} {x87:#x}");
        assert!(z.iter().all(|&b| b == n as u8), "memoria misturada");
        voltas += 1;
    }
    assert!(voltas > 1);
    diz!("  mistura {n} certa");
}

fn chama4(numero: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let r;
    unsafe { asm!("int 48", inlateout("rax") numero => r, in("rdi") a, in("rsi") b, in("rdx") c, in("rcx") d); }
    r
}

fn com_arquivos() {
    let grande = memoria(1_500_000).unwrap();
    for (i, b) in grande.iter_mut().enumerate() { *b = (i * i >> 7) as u8; }
    let volta = memoria(1_500_000).unwrap();
    let mut b = [0; 64];
    assert!(le_arquivo("nada.txt", &mut b).is_none() && !apaga_arquivo("nada.txt"));
    assert!(grava_arquivo("um.txt", b"primeiro") && le_arquivo("um.txt", &mut b) == Some(8) && b[..9] == *b"primeiro\0");
    assert!(grava_arquivo("um.txt", b"outro") && le_arquivo("um.txt", &mut b[..2]) == Some(5) && b[..4] == *b"ouim");
    assert!(grava_arquivo("vazio", b"") && le_arquivo("vazio", &mut b) == Some(0));
    assert!(grava_arquivo("grande.bin", grande) && le_arquivo("grande.bin", volta) == Some(grande.len()) && grande == volta);
    let n = arquivos(&mut b).unwrap();
    assert!(n == 23 && b[..n].split(|&c| c == b'\n').filter(|p| [&b"um.txt"[..], b"vazio", b"grande.bin"].contains(p)).count() == 3);
    assert!(apaga_arquivo("vazio") && le_arquivo("vazio", &mut b).is_none());
    // So a pasta dele, e so nomes simples
    for ruim in ["", ".", "..", "../x", "/curto.txt", "a/b", "a\\b", "2:x", "a:b", "con", ".oculto", "a\nb", " a", "a."] {
        assert!(!grava_arquivo(ruim, b"x") && le_arquivo(ruim, &mut b).is_none() && !apaga_arquivo(ruim), "aceitou {ruim:?}");
    }
    // O kernel nao pode ler nem escrever por nos onde nao podemos
    let (nome, tam) = ("um.txt".as_ptr() as u64, 6);
    let codigo = com_arquivos as fn() as u64;
    for p in [0, 0x10_0000, codigo, nome, u64::MAX - 1, 1 << 63] {
        assert!(chama4(8, nome, tam, p, 64) == -1, "escreveu em {p:#x}");
        assert!(p == codigo || p == nome || chama4(9, nome, tam, p, 64) == -1 && chama4(8, p, 6, b.as_mut_ptr() as u64, 64) == -1, "leu de {p:#x}");
    }
    assert!(chama4(9, nome, tam, nome, 1 << 40) == -1 && chama4(8, nome, u64::MAX, 0, 0) == -1 && chama4(11, codigo, 64, 0, 0) == -1);
    assert!(le_arquivo("um.txt", &mut b) == Some(5));
    diz!("  arquivos certos");
}

fn principal(qual: &str) {
    if let Some(n) = qual.strip_prefix("mistura ") { return mistura(n.parse().unwrap()); }
    match qual {
        "certo" => certo(),
        "arquivos" => com_arquivos(),
        "sem disco" => { assert!(!grava_arquivo("a", b"a") && arquivos(&mut [0; 9]) == Some(0)); diz!("  sem disco"); }
        "grava" => { diz!("  gravando"); loop { grava_arquivo("sempre.txt", &[b's'; 5000]); } }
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
        "chama" => { diz!("  chamando"); loop { tempo(); } }
        "dorme" => { diz!("  dormindo"); dorme(u64::MAX); }
        "letra" => { diz!("  esperando"); let l = letra(); diz!("  veio {}", l as char); letra(); }
        _ => diz!("  nao conheco {qual}"),
    }
}
