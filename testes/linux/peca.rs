// O programa que carrega outro, no lugar do ld-musl: o Pyxel poe os dois na memoria e comeca por este.
// Ele acha na pilha onde comeca o outro (AT_ENTRY) e onde ele mesmo esta (AT_BASE), e passa a vez.
#![no_std]
#![no_main]
use core::arch::global_asm;

global_asm!(
    ".global _start", "_start:",
    "mov rbx, [rsp]", "lea rbx, [rsp + rbx * 8 + 16]", // depois dos argumentos, o ambiente
    "2:", "add rbx, 8", "cmp qword ptr [rbx - 8], 0", "jne 2b",
    "3:", "mov rax, [rbx]", "mov rdx, [rbx + 8]", "add rbx, 16",
    "cmp rax, 9", "cmove r12, rdx", "cmp rax, 7", "cmove r13, rdx", "test rax, rax", "jnz 3b",
    "lea rsi, [rip + {frase}]", "mov edx, 12", "lea rax, [rip + __ehdr_start]", "cmp rax, r13", "jne 4f",
    "mov edi, 1", "mov eax, 1", "syscall", "jmp r12",
    "4:", "ud2",
    frase = sym FRASE,
);
static FRASE: [u8; 12] = *b"a peca abre\n";

#[panic_handler]
fn erro(_: &core::panic::PanicInfo) -> ! { loop {} }
