// Sem libc, sem realocacoes. Ate o ponto de entrada e o de um ELF Linux.
#![no_std]
#![no_main]
use core::arch::{asm, global_asm};

global_asm!(" .global _start", "_start:", "mov rdi, rsp", "call principal", "ud2");

fn chama(n: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let r;
    unsafe {
        asm!("syscall", inlateout("rax") n => r, in("rdi") a, in("rsi") b, in("rdx") c,
             in("r10") d, in("r8") -1i64, in("r9") 0u64, out("rcx") _, out("r11") _);
    }
    r
}

fn sai(codigo: u64) -> ! {
    chama(60, codigo, 0, 0, 0);
    unsafe { asm!("ud2", options(noreturn)); }
}

#[panic_handler]
fn panico(_: &core::panic::PanicInfo) -> ! { sai(255) }

macro_rules! exige {
    ($teste:expr) => { if !$teste { sai(line!() as u64); } };
}

fn escreve(s: &str) {
    exige!(chama(1, 1, s.as_ptr() as u64, s.len() as u64, 0) == s.len() as i64);
}

fn registradores() {
    let (ok, a, b, c, d, x, y): (u64, u64, u64, u64, u64, u64, u64);
    unsafe {
        asm!(
            "push rbx", "push rbp", "mov ebx, 42", "mov ebp, 97",
            "movq xmm0, rbx", "movq xmm15, rbp",
            // Nem sequer se pode empilhar o endereco de volta no rsp do usuario.
            "mov r8, rsp", "xor esp, esp", "std", "syscall", "cld", "mov rsp, r8",
            "movq rdi, xmm0", "movq rsi, xmm15", "xor ebx, 42", "xor ebp, 97",
            "or rax, rbx", "or rax, rbp", "pop rbp", "pop rbx",
            inlateout("rax") 24u64 => ok, inout("r12") 12u64 => a, inout("r13") 13u64 => b,
            inout("r14") 14u64 => c, inout("r15") 15u64 => d, out("rdi") x, out("rsi") y,
            out("r8") _, out("rcx") _, out("r11") _, out("xmm0") _, out("xmm15") _,
        );
    }
    exige!(ok == 0 && a == 12 && b == 13 && c == 14 && d == 15 && x == 42 && y == 97);
}

const Q: u64 = 4096;
fn mapa(n: u64) -> u64 {
    let p = chama(9, 0, n, 3, 0x22);
    exige!(p > 0 && p as u64 % Q == 0);
    p as u64
}

fn ataca() {
    registradores();
    let p = mapa(2 * Q);
    let dado = p as *mut u64;
    exige!(chama(11, p + Q, Q, 0, 0) == 0);
    for a in [0, 0x10_0000, 1 << 63, u64::MAX - 2, p + Q - 2] {
        exige!(chama(0, 0, a, 8, 0) == -14);
        exige!(chama(1, 2, a, 8, 0) == -14);
        exige!(chama(20, 1, a, 1, 0) == -14);
        exige!(chama(5, 0, a, 0, 0) == -14);
        exige!(chama(7, a, 1, 0, 0) == -14);
        exige!(chama(16, 1, 0x5413, a, 0) == -14);
        // Nestas, o nulo quer dizer que o programa nao quer esse dado
        let nulo = if a == 0 { 0 } else { -14 };
        exige!(chama(13, 1, a, 0, 8) == nulo);
        exige!(chama(14, 0, 0, a, 8) == nulo);
        exige!(chama(131, a, 0, 0, 0) == nulo);
        exige!(chama(158, 0x1003, a, 0, 0) == -14);
        exige!(chama(318, a, 8, 0, 0) == -14);
        exige!(chama(228, 1, a, 0, 0) == -14);
        exige!(chama(35, a, 0, 0, 0) == -14);
        exige!(chama(302, 0, 3, 0, a) == nulo);
    }
    for a in [0, 0x10_0000, 1 << 63, 0x4080_0000_0000, u64::MAX - Q + 1] {
        exige!(chama(9, a, Q, 3, 0x32) == -12);
        exige!(chama(10, a, Q, 1, 0) == -12);
        exige!(chama(11, a, Q, 0, 0) == -22);
        exige!(chama(158, 0x1002, a, 0, 0) == -1);
    }
    exige!(chama(9, 0, u64::MAX, 3, 0x22) == -12);
    exige!(chama(9, 0, Q, 7, 0x22) == -13);
    exige!(chama(9, 0, Q, 3, 2) == -9);
    exige!(chama(10, p, Q, 6, 0) == -13);
    exige!(chama(10, p, u64::MAX, 1, 0) == -12);
    exige!(chama(11, p, u64::MAX, 0, 0) == -22);
    exige!(chama(1, 1, p, u64::MAX, 0) == -22);
    exige!(chama(20, 1, p, u64::MAX, 0) == -22);
    exige!(chama(318, p, u64::MAX, 0, 0) == -22);
    exige!(chama(7, p, u64::MAX, 0, 0) == -22);
    exige!(chama(10, p, 2 * Q, 1, 0) == -12);
    unsafe { dado.write_volatile(77); }
    for _ in 0..2 {
        exige!(chama(10, p, Q, 0, 0) == 0);
        exige!(chama(1, 1, p, 1, 0) == -14);
        exige!(chama(10, p, Q, 1, 0) == 0);
        exige!(chama(318, p, 1, 0, 0) == -14);
        exige!(unsafe { dado.read_volatile() } == 77);
    }
    exige!(chama(9, p, Q, 3, 0x32) == p as i64);
    exige!(unsafe { dado.read_volatile() } == 0);
    exige!(chama(318, p, 32, 0, 0) == 32);
    exige!(chama(28, p, Q, 4, 0) == 0);
    exige!(unsafe { dado.read_volatile() } == 0);
    exige!(chama(16, 0, 1, p, 0) == -25);
    exige!(chama(16, 2, 0x5413, p, 0) == 0);
    exige!(unsafe { dado.read_volatile() } == (80 << 16 | 25));
    exige!(chama(5, 1, p, 0, 0) == 0);
    exige!(unsafe { dado.add(3).read_volatile() } as u32 == 0o20600);
    exige!(chama(3, 2, 0, 0, 0) == 0 && chama(3, 2, 0, 0, 0) == -9);
    exige!(chama(1, 2, p, 1, 0) == -9);
    for _ in 0..2 {
        exige!(chama(11, p, Q, 0, 0) == 0);
        exige!(chama(10, p, Q, 3, 0) == -12);
        exige!(chama(9999, 0, 0, 0, 0) == -38);
        exige!(chama(257, 0, 0, 0, 0) == -38);
    }
    let base = chama(12, 0, 0, 0, 0) as u64;
    exige!(chama(12, base + 1, 0, 0, 0) == base as i64 + 1);
    exige!(chama(12, base, 0, 0, 0) == base as i64);
    exige!(chama(1, 1, base, 1, 0) == -14);
    escreve("Linux conferido\n");
}

// Dois valores diferentes de FS, mesmo com o outro programa na vez entre as chamadas.
fn mistura(modo: u8) {
    let p = mapa(Q);
    let fs = p + modo as u64 * 8;
    unsafe { (fs as *mut u64).write_volatile(fs); }
    exige!(chama(158, 0x1002, fs, 0, 0) == 0);
    unsafe { ((p + 8) as *mut u64).write_volatile(50_000_000); }
    for _ in 0..40 {
        exige!(chama(35, p, 0, 0, 0) == 0);
        registradores();
        let v: u64;
        unsafe { asm!("mov {}, fs:[0]", out(reg) v); }
        exige!(v == fs);
        exige!(chama(158, 0x1003, p + 16, 0, 0) == 0);
        exige!(unsafe { ((p + 16) as *const u64).read_volatile() } == fs);
    }
    escreve(if modo == b'a' { "FS A certo\n" } else { "FS B certo\n" });
}

#[no_mangle]
unsafe extern "C" fn principal(pilha: *const u64) -> ! {
    exige!(pilha as u64 % 16 == 0);
    let modo = if *pilha >= 2 { *(*pilha.add(2) as *const u8) } else { 0 };
    match modo {
        b'a' | b'b' => mistura(modo),
        b'l' => { escreve("no laco\n"); loop { core::hint::spin_loop(); } }
        b't' => {
            let p = mapa(Q);
            escreve("teclado> ");
            exige!(chama(0, 0, p, 2, 0) == 2);
            exige!(chama(0, 0, p + 2, 20, 0) == 2);
            exige!(chama(1, 1, p, 4, 0) == 4);
        }
        b'n' | b'r' => {
            let p = mapa(Q);
            (p as *mut u8).write_volatile(7);
            exige!(chama(10, p, Q, (modo == b'r') as u64, 0) == 0);
            if modo == b'n' { (p as *const u8).read_volatile(); } else { (p as *mut u8).write_volatile(0); }
            sai(99);
        }
        b'i' => asm!("int 48", in("rax") 0),
        _ => ataca(),
    }
    sai(0)
}
