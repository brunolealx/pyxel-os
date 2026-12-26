// Sinais com a libc que a std ja traz: o que chega, quando chega, e se tudo volta como estava.
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::SeqCst};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

#[repr(C)]
struct Acao { trata: usize, esconde: [u64; 16], marcas: c_int, volta: usize }
extern "C" {
    fn sigaction(s: c_int, nova: *const Acao, velha: *mut Acao) -> c_int;
    fn raise(s: c_int) -> c_int;
    fn pthread_self() -> usize;
    fn pthread_kill(t: usize, s: c_int) -> c_int;
    fn sigprocmask(como: c_int, nova: *const u64, velha: *mut u64) -> c_int;
    fn sigpending(p: *mut u64) -> c_int;
    fn sigsuspend(m: *const u64) -> c_int;
    fn mmap(a: *mut c_void, n: usize, p: c_int, m: c_int, f: c_int, o: i64) -> *mut c_void;
    fn mprotect(a: *mut c_void, n: usize, p: c_int) -> c_int;
    fn nanosleep(t: *const [i64; 2], sobra: *mut [i64; 2]) -> c_int;
}
const COM_INFORMACAO: c_int = 4;
static VEZES: AtomicU64 = AtomicU64::new(0);
static ULTIMO: AtomicI64 = AtomicI64::new(0);
static VEIO: AtomicBool = AtomicBool::new(false);

extern "C" fn conta(s: c_int, info: *const i32, _c: *const c_void) {
    // Estraga de proposito os registradores de conta
    let mut x = 1.5f64;
    for i in 0..50 { x = std::hint::black_box(x * 1.01 + i as f64); }
    assert_eq!(unsafe { *info }, s);
    ULTIMO.store(s as i64, SeqCst);
    VEZES.fetch_add(1, SeqCst);
}
extern "C" fn libera(_s: c_int, info: *const u64, _c: *const c_void) {
    let onde = unsafe { *info.add(2) } & !4095;
    VEZES.fetch_add(1, SeqCst);
    assert_eq!(unsafe { mprotect(onde as *mut c_void, 4096, 3) }, 0);
}
extern "C" fn pede_para_sair(_s: c_int) { VEIO.store(true, SeqCst); }

fn trata(s: c_int, f: usize, marcas: c_int) { unsafe { assert_eq!(sigaction(s, &Acao { trata: f, esconde: [0; 16], marcas, volta: 0 }, std::ptr::null_mut()), 0); } }

fn estoura(n: u64) -> u64 { let v = std::hint::black_box([n; 64]); estoura(n + 1) + v[(n % 64) as usize] }

fn tudo() {
    let f = conta as *const () as usize;
    trata(10, f, COM_INFORMACAO);
    unsafe { raise(10); }
    assert_eq!((VEZES.load(SeqCst), ULTIMO.load(SeqCst)), (1, 10));
    println!("um sinal certo");

    // Muitos, de outro fio, no meio de contas: nenhuma pode mudar
    let eu = unsafe { pthread_self() };
    let fim = std::sync::Arc::new(AtomicBool::new(false));
    let f2 = fim.clone();
    let manda = thread::spawn(move || { for _ in 0..150 { unsafe { pthread_kill(eu, 10); } sleep(Duration::from_millis(1)); } f2.store(true, SeqCst); });
    while !fim.load(SeqCst) {
        let (mut a, mut b, mut c) = (1.0f64, 7u64, 3u64);
        for i in 0..3000u64 { a = a * 0.75 + 1.0; b = b.wrapping_mul(31).wrapping_add(i); c ^= b.rotate_left(7); }
        assert!((a - 4.0).abs() < 1e-9 && (b, c) == certo());
    }
    manda.join().unwrap();
    assert!(VEZES.load(SeqCst) > 20, "so {} sinais", VEZES.load(SeqCst));
    println!("sinais no meio de contas certos");

    // Escondido fica para depois, e o sigsuspend espera por ele
    let antes = VEZES.load(SeqCst);
    let (so10, nada, mut ve) = (1u64 << 9, [0u64; 16], [0u64; 16]);
    let so10 = { let mut m = [0u64; 16]; m[0] = so10; m };
    unsafe {
        assert_eq!(sigprocmask(0, so10.as_ptr(), std::ptr::null_mut()), 0);
        raise(10);
        assert_eq!(VEZES.load(SeqCst), antes);
        sigpending(ve.as_mut_ptr());
        assert_eq!(ve[0], 1 << 9);
        assert_eq!(sigsuspend(nada.as_ptr()), -1);
        assert_eq!(VEZES.load(SeqCst), antes + 1);
        raise(10);
        assert_eq!(VEZES.load(SeqCst), antes + 1);
        sigprocmask(1, so10.as_ptr(), std::ptr::null_mut());
    }
    assert_eq!(VEZES.load(SeqCst), antes + 2);
    println!("mascara certa");

    // Interrompe quem dorme, e diz quanto faltava
    let manda = thread::spawn(move || { sleep(Duration::from_millis(60)); unsafe { pthread_kill(eu, 10); } });
    let (t, mut sobra) = (Instant::now(), [0i64; 2]);
    assert_eq!(unsafe { nanosleep(&[30, 0], &mut sobra) }, -1);
    assert!(t.elapsed().as_secs() < 5 && (25..30).contains(&sobra[0]), "sobrou {sobra:?}");
    manda.join().unwrap();
    println!("sono interrompido certo");

    // Conserta a pagina e a mesma instrucao roda de novo
    trata(11, libera as *const () as usize, COM_INFORMACAO);
    let antes = VEZES.load(SeqCst);
    unsafe {
        let p = mmap(std::ptr::null_mut(), 4096, 1, 0x22, -1, 0) as *mut u64;
        p.add(3).write_volatile(42);
        assert_eq!(p.add(3).read_volatile(), 42);
    }
    assert_eq!(VEZES.load(SeqCst), antes + 1);
    println!("sinais do Linux certos");
}

fn certo() -> (u64, u64) {
    let (mut b, mut c) = (7u64, 3u64);
    for i in 0..3000u64 { b = std::hint::black_box(b.wrapping_mul(31).wrapping_add(i)); c ^= b.rotate_left(7); }
    (b, c)
}

fn main() {
    match std::env::args().nth(1).unwrap_or_default().as_str() {
        "" => tudo(),
        "educado" => {
            trata(2, pede_para_sair as *const () as usize, 0);
            println!("aperte Ctrl+C");
            // O sleep da std dormiria de novo
            while !VEIO.load(SeqCst) { unsafe { nanosleep(&[3600, 0], &mut [0; 2]); } }
            println!("recebi o Ctrl+C e guardei tudo");
        }
        "teimoso" => {
            trata(2, pede_para_sair as *const () as usize, 0);
            println!("nao saio");
            loop { if VEIO.swap(false, SeqCst) { println!("nem assim"); } std::hint::spin_loop(); }
        }
        "estoura" => { println!("{}", thread::spawn(|| estoura(0)).join().unwrap()); }
        "termina" => unsafe { raise(15); println!("nao devia chegar aqui"); },
        // Uma volta com lixo na pilha: so este programa pode sofrer
        _ => unsafe {
            let lixo = [0xDEAD_BEEF_DEAD_BEEFu64; 200];
            std::arch::asm!("mov rsp, {}", "mov eax, 15", "syscall", "ud2", in(reg) lixo.as_ptr(), options(noreturn));
        },
    }
}
