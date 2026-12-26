// Processos com a std e a libc que ela ja traz: abrir outros programas, canos, esperas e o terminal letra por letra.
use std::ffi::{c_int, c_void};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

extern "C" {
    fn fork() -> c_int;
    fn signal(s: c_int, f: usize) -> usize;
    fn waitpid(p: c_int, s: *mut c_int, o: c_int) -> c_int;
    fn _exit(n: c_int) -> !;
    fn getpid() -> c_int;
    fn getppid() -> c_int;
    fn pipe(p: *mut c_int) -> c_int;
    fn read(f: c_int, p: *mut c_void, n: usize) -> isize;
    fn write(f: c_int, p: *const c_void, n: usize) -> isize;
    fn close(f: c_int) -> c_int;
    fn poll(p: *mut Olha, n: u64, ms: c_int) -> c_int;
    fn eventfd(v: u32, m: c_int) -> c_int;
    fn epoll_create1(m: c_int) -> c_int;
    fn epoll_ctl(e: c_int, o: c_int, f: c_int, v: *mut Evento) -> c_int;
    fn epoll_wait(e: c_int, v: *mut Evento, n: c_int, ms: c_int) -> c_int;
    fn timerfd_create(r: c_int, m: c_int) -> c_int;
    fn timerfd_settime(f: c_int, m: c_int, n: *const [i64; 4], v: *mut [i64; 4]) -> c_int;
    fn socketpair(f: c_int, t: c_int, p: c_int, s: *mut c_int) -> c_int;
    fn recv(f: c_int, p: *mut c_void, n: usize, m: c_int) -> isize;
    fn tcgetattr(f: c_int, t: *mut [u32; 16]) -> c_int;
    fn tcsetattr(f: c_int, o: c_int, t: *const [u32; 16]) -> c_int;
}
#[repr(C)]
struct Olha { fd: c_int, quer: i16, veio: i16 }
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Evento { o_que: u32, dado: u64 }

fn eu(modo: &str) -> Command { let mut c = Command::new(std::env::current_exe().unwrap()); c.arg(modo); c }
fn cano() -> [c_int; 2] { let mut p = [0; 2]; assert_eq!(unsafe { pipe(p.as_mut_ptr()) }, 0); p }
fn poe(f: c_int, b: &[u8]) -> isize { unsafe { write(f, b.as_ptr().cast(), b.len()) } }
fn tira(f: c_int, n: usize) -> Vec<u8> { let mut b = vec![0; n]; let n = unsafe { read(f, b.as_mut_ptr().cast(), n) }; assert!(n >= 0); b.truncate(n as usize); b }
fn erro() -> i32 { std::io::Error::last_os_error().raw_os_error().unwrap() }

fn abre_outros() {
    assert_eq!(std::env::current_exe().unwrap().to_str(), Some("/bin/processos-linux"));
    let r = eu("filho").arg("dois tres").env("COR", "azul").output().unwrap();
    assert!(r.status.success());
    assert_eq!(String::from_utf8_lossy(&r.stdout), "filho dois tres azul\n");
    let r = Command::new("ola-linux").arg("vizinho").output().unwrap();
    assert!(String::from_utf8_lossy(&r.stdout).ends_with("arg ola-linux\narg vizinho\n"));
    assert_eq!(eu("codigo").status().unwrap().code(), Some(9));
    assert_eq!(eu("cai").stderr(Stdio::null()).status().unwrap().signal(), Some(6));
    println!("outros programas certos");

    for ruim in ["nao-existe", "/bin/nao-existe", "/bin/../programas/ola-linux"] { assert_eq!(Command::new(ruim).status().unwrap_err().kind(), ErrorKind::NotFound, "{ruim}"); }
    std::fs::write("/lixo", "isto nao e um programa").unwrap();
    assert_eq!(Command::new("/lixo").status().unwrap_err().raw_os_error(), Some(8));
    // Um ELF cortado no meio: quem chamou continua inteiro
    let inteiro = std::fs::read("/bin/ola-linux");
    assert!(inteiro.is_err() || inteiro.unwrap().starts_with(b"\x7fELF"));
    std::fs::write("/cortado", b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0\x3e\0").unwrap();
    let marca = std::hint::black_box(vec![7u8; 100_000]);
    assert_eq!(Command::new("/cortado").exec().raw_os_error(), Some(8));
    assert!(marca.iter().all(|&b| b == 7));
    unsafe { signal(13, 1); } // a std volta o SIGPIPE ao normal antes de um exec, mesmo que ele falhe
    std::fs::write("/roteiro", "#!/bin/ola-linux oi\nresto\n").unwrap();
    let r = Command::new("/roteiro").arg("fim").output().unwrap();
    assert!(String::from_utf8_lossy(&r.stdout).ends_with("arg /bin/ola-linux\narg oi\narg /roteiro\narg fim\n"), "{r:?}");
    for f in ["/lixo", "/cortado", "/roteiro"] { std::fs::remove_file(f).unwrap(); }
    println!("recusas e roteiro certos");
}

fn conversa() {
    let mut f = eu("espelho").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let dados: Vec<u8> = (0..300_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
    let (mut vai, d2) = (f.stdin.take().unwrap(), dados.clone());
    let t = std::thread::spawn(move || vai.write_all(&d2).unwrap());
    let mut volta = Vec::new();
    f.stdout.take().unwrap().read_to_end(&mut volta).unwrap();
    t.join().unwrap();
    assert!(f.wait().unwrap().success() && volta == dados);

    let mut f = eu("dorme").spawn().unwrap();
    assert!(f.try_wait().unwrap().is_none());
    f.kill().unwrap();
    assert_eq!(f.wait().unwrap().signal(), Some(9));
    println!("conversa certa");
}

fn copia_de_si() {
    let mut valor = std::hint::black_box(vec![1u64; 5000]);
    let (p, pai) = (cano(), unsafe { getpid() });
    let f = unsafe { fork() };
    assert!(f >= 0);
    if f == 0 {
        valor.iter_mut().for_each(|v| *v = 2);
        let certo = unsafe { getppid() } == pai && valor.iter().all(|&v| v == 2);
        poe(p[1], if certo { b"sim" } else { b"nao" });
        unsafe { _exit(3) }
    }
    unsafe { close(p[1]); }
    assert_eq!(tira(p[0], 10), b"sim");
    assert_eq!(tira(p[0], 10), b"");
    let mut s = 0;
    assert_eq!(unsafe { waitpid(f, &mut s, 0) }, f);
    assert!(s == 3 << 8 && valor.iter().all(|&v| v == 1));
    assert_eq!((unsafe { waitpid(-1, &mut s, 0) }, erro()), (-1, 10));
    unsafe { close(p[0]); }
    println!("copia certa");
}

// Um vetor que cresce muda de lugar, ou aumenta onde esta: nada pode se perder
fn cresce() {
    let (mut a, mut b): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    for i in 0..2_000_000u32 { a.push(i); if i % 3 == 0 { b.push(!i); } }
    a.truncate(700_000); a.shrink_to_fit();
    assert!(a.len() == 700_000 && a.iter().enumerate().all(|(i, &v)| v == i as u32) && b.iter().enumerate().all(|(i, &v)| v == !(i as u32 * 3)));
    println!("crescer certo");
}

fn esperas() {
    let p = cano();
    let mut o = [Olha { fd: p[0], quer: 1, veio: 0 }, Olha { fd: p[1], quer: 4, veio: 0 }];
    assert_eq!(unsafe { poll(o.as_mut_ptr(), 1, 30) }, 0);
    assert_eq!(unsafe { poll(o.as_mut_ptr(), 2, -1) }, 1);
    assert_eq!((o[0].veio, o[1].veio), (0, 4));

    let e = unsafe { epoll_create1(0) };
    let mut v = [Evento { o_que: 0, dado: 0 }; 4];
    let por = |f, o_que, dado| assert_eq!(unsafe { epoll_ctl(e, 1, f, &mut Evento { o_que, dado }) }, 0);
    let quais = |v: &mut [Evento; 4], ms| { let n = unsafe { epoll_wait(e, v.as_mut_ptr(), 4, ms) }; assert!(n >= 0); let mut r: Vec<u64> = v[..n as usize].iter().map(|x| x.dado).collect(); r.sort(); r };
    let conta = unsafe { eventfd(0, 0o4000) };
    let relogio = unsafe { timerfd_create(1, 0) };
    por(p[0], 1, 10); por(conta, 1 | 1 << 31, 20); por(relogio, 1, 30);
    assert!(quais(&mut v, 0).is_empty());
    poe(p[1], b"abc");
    assert_eq!(quais(&mut v, -1), [10]);
    assert_eq!(quais(&mut v, -1), [10]); // ainda ha o que ler
    assert_eq!(tira(p[0], 10), b"abc");
    poe(conta, &5u64.to_ne_bytes());
    assert_eq!(quais(&mut v, -1), [20]);
    assert!(quais(&mut v, 0).is_empty()); // so avisa do que e novo
    poe(conta, &2u64.to_ne_bytes());
    assert_eq!(quais(&mut v, -1), [20]);
    assert_eq!(tira(conta, 8), 7u64.to_ne_bytes());
    let antes = Instant::now();
    assert_eq!(unsafe { timerfd_settime(relogio, 0, &[0, 0, 0, 60_000_000], std::ptr::null_mut()) }, 0);
    assert_eq!(quais(&mut v, 5000), [30]);
    assert!((Duration::from_millis(50)..Duration::from_secs(3)).contains(&antes.elapsed()));
    assert_eq!(tira(relogio, 8), 1u64.to_ne_bytes());
    // Acordado por outro fio, enquanto dorme
    let t = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(40)); poe(p[1], b"z"); });
    assert_eq!(quais(&mut v, 5000), [10]);
    t.join().unwrap();

    let mut s = [0; 2];
    assert_eq!(unsafe { socketpair(1, 1, 0, s.as_mut_ptr()) }, 0);
    poe(s[0], b"ida"); poe(s[1], b"volta");
    assert_eq!((tira(s[1], 9), tira(s[0], 9)), (b"ida".to_vec(), b"volta".to_vec()));
    // Espiar (MSG_PEEK) nao tira nada de la; vazia, nao espera; e fechada, diz que acabou
    let mut b = [0u8; 9];
    let mut espia = |f: c_int| { let n = unsafe { recv(f, b.as_mut_ptr().cast(), 9, 0x42) }; (n, b) };
    assert_eq!((espia(s[1]).0, erro()), (-1, 11));
    poe(s[0], b"fica");
    for _ in 0..2 { let (n, b) = espia(s[1]); assert_eq!((n, &b[..4]), (4, &b"fica"[..])); }
    assert_eq!(tira(s[1], 9), b"fica");
    let mut outra = [0; 2];
    assert_eq!(unsafe { socketpair(1, 1, 0, outra.as_mut_ptr()) }, 0);
    unsafe { close(outra[0]); }
    assert_eq!(espia(outra[1]).0, 0);
    unsafe { close(outra[1]); }
    unsafe { close(p[0]); }
    assert_eq!((poe(p[1], b"x"), erro()), (-1, 32)); // a std ignora o SIGPIPE
    for f in [p[1], e, conta, relogio, s[0], s[1]] { assert_eq!(unsafe { close(f) }, 0); }
    println!("esperas certas");
}

fn cru() {
    let mut antes = [0; 16];
    unsafe { assert_eq!(tcgetattr(0, &mut antes), 0); }
    let mut novo = antes;
    novo[3] &= !(1 | 2 | 8); // sem sinais, sem linha, sem eco
    unsafe { assert_eq!(tcsetattr(0, 0, &novo), 0); }
    println!("letra por letra");
    let mut v = Vec::new();
    while v.last() != Some(&b'q') { v.extend(tira(0, 1)); }
    unsafe { assert_eq!(tcsetattr(0, 0, &antes), 0); }
    println!("vieram {v:?}");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map_or("", |s| s) {
        "" => {
            abre_outros();
            conversa();
            copia_de_si();
            cresce();
            esperas();
            for _ in 0..15 { assert_eq!(eu("codigo").status().unwrap().code(), Some(9)); }
            println!("processos do Linux certos");
        }
        "filho" => println!("filho {} {}", args[1], std::env::var("COR").unwrap()),
        "codigo" => std::process::exit(9),
        "cai" => std::process::abort(),
        "dorme" => std::thread::sleep(Duration::from_secs(600)),
        "espelho" => { std::io::copy(&mut std::io::stdin(), &mut std::io::stdout()).unwrap(); }
        "espera" => { let mut f = eu("dorme").spawn().unwrap(); println!("esperando o filho"); f.wait().unwrap(); println!("o filho acabou"); }
        "larga" => { eu("dorme").spawn().unwrap(); println!("saio antes do filho"); }
        "cru" => cru(),
        outro => panic!("{outro}?"),
    }
}
