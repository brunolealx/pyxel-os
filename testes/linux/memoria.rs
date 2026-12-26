// Memoria que so existe quando e tocada: reservas enormes, trocas de jeito, codigo feito na hora e o fim da memoria.
use std::arch::asm;
use std::thread;

const Q: u64 = 4096;
const GB: u64 = 1 << 30;

fn chama(n: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let r;
    unsafe { asm!("syscall", inlateout("rax") n => r, in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") u64::MAX, in("r9") 0u64, lateout("rcx") _, lateout("r11") _); }
    r
}
fn mapa(tam: u64, prot: u64) -> u64 { let r = chama(9, 0, tam, prot, 0x4022); assert!(r > 0, "mmap: {r}"); r as u64 }
fn livre() -> u64 {
    let s = std::fs::read_to_string("/proc/meminfo").unwrap();
    s.lines().find_map(|l| l.strip_prefix("MemFree:")).unwrap().trim().trim_end_matches(" kB").parse().unwrap()
}
fn poe(a: u64, v: u64) { unsafe { (a as *mut u64).write_volatile(v) } }
fn ve(a: u64) -> u64 { unsafe { (a as *const u64).read_volatile() } }

fn tudo() {
    let antes = livre();
    let p = mapa(64 * GB, 3);
    assert!(antes - livre() < 1000);
    for i in 0..500 { poe(p + i * 131_072_000 / Q * Q, i + 1); }
    for i in 0..500 { assert_eq!(ve(p + i * 131_072_000 / Q * Q), i + 1); }
    assert_eq!(ve(p + 40 * Q), 0);
    assert!(antes - livre() > 2000);
    assert_eq!(chama(28, p, 64 * GB, 4, 0), 0); // MADV_DONTNEED
    assert!(antes - livre() < 1000);
    assert_eq!(ve(p + 131_072_000), 0);
    assert_eq!(chama(11, p + GB, GB, 0, 0), 0);
    assert_eq!((chama(1, 1, p + GB, 1, 0), chama(28, p, 2 * GB, 4, 0)), (-14, -12));
    assert_eq!(chama(9, p + GB, Q, 3, 0x32), (p + GB) as i64);
    poe(p + GB, 9);
    assert_eq!(chama(11, p, 64 * GB, 0, 0), 0);
    println!("reserva enorme certa");

    // Reservar sem acesso, e abrir aos poucos: como fazem os que cuidam da propria memoria
    let p = mapa(4 * GB, 0);
    assert_eq!(chama(1, 1, p, 1, 0), -14);
    for i in 0..64 {
        let a = p + i * 50 * Q;
        assert_eq!(chama(10, a, 3 * Q, 3, 0), 0);
        for k in 0..3 { poe(a + k * Q, i * 3 + k); }
        assert_eq!(chama(1, 1, a + 3 * Q, 1, 0), -14);
    }
    for i in 0..64 { assert_eq!(chama(10, p + i * 50 * Q, 3 * Q, 1, 0), 0); }
    for i in 0..64 { for k in 0..3 { assert_eq!(ve(p + (i * 50 + k) * Q), i * 3 + k); } }
    assert_eq!(chama(10, p, 4 * GB, 0, 0), 0);
    assert_eq!(chama(11, p, 4 * GB, 0, 0), 0);
    println!("reserva aos poucos certa");

    // mov eax, N; ret
    let p = mapa(GB, 7);
    for n in 0..50u64 {
        let a = p + n * 777_777;
        unsafe { (a as *mut [u8; 6]).write_volatile([0xB8, n as u8, 1, 0, 0, 0xC3]); }
        let f: extern "C" fn() -> u32 = unsafe { std::mem::transmute(a) };
        assert_eq!(f(), 256 + n as u32);
    }
    assert_eq!(chama(11, p, GB, 0, 0), 0);
    println!("codigo na hora certo");

    let p = mapa(256 * Q, 3);
    for i in (0..256).step_by(5) { poe(p + i * Q, i + 7); }
    let vizinho = chama(9, p + 256 * Q, Q, 3, 0x32);
    let n = chama(25, p, 256 * Q, GB, 1);
    assert!(n > 0 && vizinho == (p + 256 * Q) as i64);
    for i in 0..256 { assert_eq!(ve(n as u64 + i * Q), if i % 5 == 0 { i + 7 } else { 0 }); }
    assert_eq!(chama(1, 1, p, 1, 0), -14);
    assert_eq!(chama(11, n as u64, GB, 0, 0), 0);
    assert_eq!(chama(11, vizinho as u64, Q, 0, 0), 0);
    println!("mudanca certa");

    // Varios fios na mesma pagina, na primeira vez dela, enquanto outro faz e desfaz mapas
    let p = mapa(GB, 3);
    let v: Vec<_> = (0..4u64).map(|t| thread::spawn(move || for i in 0..1500 { poe(p + i * Q + t * 8, i * 10 + t); })).collect();
    for _ in 0..300 { let m = mapa(9 * Q, 3); poe(m + 8 * Q, 1); assert_eq!(chama(11, m, 9 * Q, 0, 0), 0); }
    for t in v { t.join().unwrap(); }
    for i in 0..1500 { for t in 0..4 { assert_eq!(ve(p + i * Q + t * 8), i * 10 + t); } }
    // O filho herda a reserva, e nao mexe na do pai
    let f = chama(57, 0, 0, 0, 0);
    if f == 0 {
        let certo = ve(p + 5 * Q) == 50 && ve(p + GB - Q) == 0;
        poe(p + 5 * Q, 1);
        chama(231, certo as u64 * 7, 0, 0, 0);
    }
    let mut s = 0u32;
    assert_eq!(chama(61, f as u64, &mut s as *mut u32 as u64, 0, 0), f);
    assert_eq!((s, ve(p + 5 * Q)), (7 << 8, 50));
    assert_eq!(chama(11, p, GB, 0, 0), 0);
    println!("fios e filho certos");
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        None => { tudo(); println!("memoria do Linux certa"); }
        Some("gasta") => { let p = mapa(64 * GB, 3); println!("gastando"); for i in 0.. { poe(p + i * Q, i); } }
        Some("pilha") => { fn desce(n: u64) -> u64 { let v = std::hint::black_box([n; 100]); if n == 0 { 0 } else { desce(n - 1) + v[50] / n } } println!("desceu {}", desce(6000)); }
        outro => panic!("{outro:?}?"),
    }
}
