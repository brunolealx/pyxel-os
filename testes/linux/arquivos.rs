use std::arch::asm;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::os::unix::fs::{FileExt, OpenOptionsExt};

fn chama(n: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> i64 {
    let r;
    unsafe {
        asm!("syscall", inlateout("rax") n => r, in("rdi") a, in("rsi") b, in("rdx") c,
            in("r10") d, in("r8") e, in("r9") f, out("rcx") _, out("r11") _);
    }
    r
}

fn faz(n: u64, a: u64, b: u64, c: u64) -> i64 { chama(n, a, b, c, 0, 0, 0) }
fn ptr(b: &[u8]) -> u64 { b.as_ptr() as u64 }

// Quem limpa o que e velho olha as datas: se elas mentem, ele apaga o que esta em uso
fn datas() {
    let de = |c: &str| fs::metadata(c).unwrap().modified().unwrap();
    let espera = || std::thread::sleep(Duration::from_millis(30));
    let comeco = SystemTime::now();
    let agora = |t: SystemTime| assert!(t >= comeco && t <= SystemTime::now(), "{t:?}, e comecou em {comeco:?}");
    fs::create_dir("/datas").unwrap();
    fs::write("/datas/a", b"um").unwrap();
    let a = de("/datas/a");
    agora(a);
    agora(de("/datas"));
    espera();
    // Ler e mudar de nome nao mudam a data; escrever muda, e a pasta sabe do que entra e do que sai
    assert_eq!(fs::read("/datas/a").unwrap(), b"um");
    let pasta = de("/datas");
    fs::rename("/datas/a", "/datas/b").unwrap();
    assert_eq!(de("/datas/b"), a);
    assert!(de("/datas") > pasta);
    let mut f = OpenOptions::new().append(true).open("/datas/b").unwrap();
    f.write_all(b" dois").unwrap();
    let b = f.metadata().unwrap().modified().unwrap();
    assert!(b > a);
    assert_eq!(de("/datas/b"), b);
    // Escolhida pelo programa, com o arquivo aberto e fechado, e em uma pasta
    let certa = UNIX_EPOCH + Duration::from_millis(1_000_000_001_234);
    f.set_modified(certa).unwrap();
    assert_eq!(f.metadata().unwrap().modified().unwrap(), certa);
    drop(f);
    assert_eq!(de("/datas/b"), certa);
    let p = File::open("/datas").unwrap();
    p.set_modified(certa).unwrap();
    assert_eq!((de("/datas"), p.metadata().unwrap().modified().unwrap()), (certa, certa));
    drop(p);
    fs::remove_file("/datas/b").unwrap();
    agora(de("/datas"));
    fs::remove_dir("/datas").unwrap();
    // O que nao tem data e de quando o computador ligou, e nao de 1970
    let hoje = |t: SystemTime| assert!(comeco.duration_since(t).unwrap() < Duration::from_secs(3 * 3600));
    hoje(de("/tmp")); hoje(de("/dev/null")); hoje(de("/proc/self/exe"));
}

// O disco lembra a data depois que o programa acaba
fn data_no_disco(guarda: bool) {
    let certa = UNIX_EPOCH + Duration::from_secs(951_782_398); // 28/2/2000 23:59:58
    if guarda {
        let f = File::create("/velho").unwrap();
        f.set_modified(certa).unwrap();
        println!("data guardada");
    } else {
        assert_eq!(fs::metadata("/velho").unwrap().modified().unwrap(), certa);
        fs::write("/velho", b"novo").unwrap();
        assert!(fs::metadata("/velho").unwrap().modified().unwrap() > certa);
        fs::remove_file("/velho").unwrap();
        println!("data lembrada");
    }
}

fn ponteiros() {
    let f = File::create("teste").unwrap();
    let fd = f.as_raw_fd() as u64;
    let p = ptr(b"teste\0");
    let ruim = u64::MAX - 1;
    let mut b = [0u8; 256];
    let bom = b.as_mut_ptr() as u64;
    let v = [p, 1, ruim, 8];
    let lista = v.as_ptr() as u64;
    assert_eq!(faz(1, fd, p, u64::MAX), -22);
    assert_eq!(faz(1, fd, ruim, 8), -14);
    assert_eq!(faz(20, fd, lista, 2), -14);
    assert_eq!(faz(20, fd, lista, u64::MAX), -22);
    assert_eq!(faz(0, fd, bom, 1), -9);
    assert_eq!(faz(8, fd, u64::MAX, 0), -22);
    assert_eq!(faz(8, fd, i64::MAX as u64, 0), i64::MAX);
    assert_eq!(faz(1, fd, p, 1), -27);
    assert_eq!(faz(77, fd, 1 + (16 << 20), 0), -27);
    assert_eq!(faz(77, fd, u64::MAX, 0), -22);
    assert_eq!(faz(2, ptr(&[b'a'; 4096]), 0, 0), -36);
    assert_eq!(faz(2, ruim, 0o1101, 0), -14);
    assert_eq!(faz(2, p, 1 << 40, 0), -22);
    assert_eq!(faz(82, p, ruim, 0), -14);
    assert_eq!(faz(4, p, ruim, 0), -14);
    assert_eq!(faz(79, ruim, 8, 0), -14);
    assert_eq!(faz(257, u64::MAX, p, 0), -9);
    assert_eq!(faz(3, u64::MAX, 0, 0), -9);
    assert_eq!(faz(33, fd, 1024, 0), -9);
    assert_eq!(faz(292, fd, fd, 0), -22);
    assert_eq!(faz(40, fd, fd, 0), -22);
    assert_eq!(faz(326, fd, 0, fd), -38);
    assert_eq!(faz(89, p, bom, 10), -22);
    assert_eq!(faz(89, ptr(b"nada\0"), bom, 10), -2);
    assert_eq!(f.metadata().unwrap().len(), 0);
    let leitura = File::open("teste").unwrap();
    let le = leitura.as_raw_fd() as u64;
    assert_eq!(faz(1, le, p, 1), -9);
    assert_eq!(faz(0, le, ruim, 8), -14);
    assert_eq!(chama(262, le, ptr(b"\0"), bom, 0x1000, 0, 0), 0);
    assert_eq!(chama(332, le, ptr(b"\0"), 0x1000, 0x7ff, bom, 0), 0);
    assert_eq!(u16::from_le_bytes([b[28], b[29]]) & 0o170000, 0o100000);
    let pasta = File::open("/").unwrap();
    let dir = pasta.as_raw_fd() as u64;
    assert_eq!(faz(217, dir, ruim, 16), -14);
    assert_eq!(faz(217, dir, bom, 1), -22);
    assert!(faz(217, dir, bom, 48) == 48 && &b[19..21] == b".\0" && &b[43..46] == b"..\0");
    let outro = faz(257, dir, p, 0o2000000);
    assert!(outro >= 0);
    assert_eq!(faz(72, outro as u64, 1, 0), 1);
    assert_eq!(faz(3, outro as u64, 0, 0), 0);
    assert_eq!(chama(316, dir, p, dir, p, 1, 0), -17);
    fs::remove_file("teste").unwrap();
}

fn descritores() {
    let mut f = File::options().read(true).write(true).create_new(true).open("aberto").unwrap();
    f.write_all(b"um").unwrap();
    let mut g = File::open("ABERTO").unwrap();
    let mut d = g.try_clone().unwrap();
    let mut b = [0; 1];
    g.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"u");
    d.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"m");
    f.write_at(b"!", 2).unwrap();
    assert_eq!(f.stream_position().unwrap(), 2);
    g.read_at(&mut b, 2).unwrap();
    assert_eq!(&b, b"!");
    fs::rename("aberto", "novo").unwrap();
    f.write_all(b"a").unwrap();
    f.sync_data().unwrap();
    assert_eq!(fs::read("novo").unwrap(), b"uma");
    assert!(!std::path::Path::new("aberto").exists());
    fs::remove_file("novo").unwrap();
    f.write_all(b"!").unwrap();
    f.sync_all().unwrap();
    let mut texto = String::new();
    g.read_to_string(&mut texto).unwrap();
    assert_eq!(texto, "a!");
    fs::write("novo", b"outro").unwrap();
    drop((g, f, d));
    assert_eq!(fs::read("novo").unwrap(), b"outro");
    fs::remove_file("novo").unwrap();

    let f = File::create("saida").unwrap();
    let salvo = faz(32, 1, 0, 0);
    assert!(salvo >= 0);
    assert_eq!(faz(33, f.as_raw_fd() as u64, 1, 0), 1);
    assert_eq!(faz(1, 1, ptr(b"oi"), 2), 2);
    assert_eq!(faz(33, salvo as u64, 1, 0), 1);
    assert_eq!(faz(3, salvo as u64, 0, 0), 0);
    drop(f);
    assert_eq!(fs::read("saida").unwrap(), b"oi");
    fs::remove_file("saida").unwrap();
}

fn pasta() {
    let raiz = File::open("/").unwrap();
    let dir = raiz.as_raw_fd() as u64;
    let sub = ptr(b"sub\0");
    assert_eq!(faz(258, dir, sub, 0o700), 0);
    let pasta = File::open("sub").unwrap();
    let dentro = pasta.as_raw_fd() as u64;
    assert_eq!(faz(81, dentro, 0, 0), 0);
    fs::rename("/sub", "/outra").unwrap();
    assert_eq!(env::current_dir().unwrap().to_str(), Some("/outra"));
    let nome = ptr(b"um\0");
    let f = faz(257, dentro, nome, 0o102);
    assert!(f > 2);
    let f = f as u64;
    assert_eq!(faz(72, f, 2, 1), 0);
    assert_eq!(faz(72, f, 1, 0), 1);
    let v = [ptr(b"abc"), 3, ptr(b"de"), 2];
    assert_eq!(faz(20, f, v.as_ptr() as u64, 2), 5);
    let mut b = [0u8; 6];
    let p = b.as_mut_ptr() as u64;
    let v = [p, 2, p + 3, 3];
    assert_eq!(faz(8, f, 0, 0), 0);
    assert_eq!(faz(19, f, v.as_ptr() as u64, 2), 5);
    assert_eq!(&b, b"ab\0cde");
    assert_eq!(faz(8, f, 0, 0), 0);
    assert_eq!(faz(72, f, 4, 0o2000), 0);
    assert_eq!(faz(72, f, 3, 0) & 0o2003, 0o2002);
    assert_eq!(faz(1, f, ptr(b"!"), 1), 1);
    assert_eq!(faz(162, 0, 0, 0), 0);
    assert_eq!(faz(3, f, 0, 0), 0);
    assert_eq!(fs::read("um").unwrap(), b"abcde!");
    assert_eq!(faz(76, nome, 3, 0), 0);
    assert_eq!(fs::read("um").unwrap(), b"abc");
    assert_eq!(faz(2, nome, 0o200000, 0), -20);
    assert_eq!(faz(87, ptr(b".\0"), 0, 0), -21);
    assert_eq!(chama(264, dentro, nome, dir, nome, 0, 0), 0);
    assert_eq!(faz(263, dir, nome, 0), 0);
    assert_eq!(faz(81, dir, 0, 0), 0);
    assert_eq!(faz(263, dir, ptr(b"outra\0"), 0x200), 0);
}

fn limites() {
    let mut v = [0u64; 2];
    assert_eq!(chama(302, 0, 7, 0, v.as_mut_ptr() as u64, 0, 0), 0);
    assert_eq!(v, [1024, 1024]);
    for i in 3..1024 { assert_eq!(faz(32, 1, 0, 0), i); }
    assert_eq!(faz(32, 1, 0, 0), -24);
    assert_eq!(faz(436, 3, u32::MAX as u64, 0), 0);
    assert_eq!(faz(3, 3, 0, 0), -9);
    let a = File::create("um").unwrap();
    let b = File::create("dois").unwrap();
    let c = File::create("tres").unwrap();
    for n in ["um", "dois", "tres"] { fs::remove_file(n).unwrap(); }
    a.set_len(16 << 20).unwrap();
    b.set_len(16 << 20).unwrap();
    assert_eq!(c.set_len(1).unwrap_err().raw_os_error(), Some(28));
    drop(a);
    c.set_len(1).unwrap();
}

fn mapa() {
    let f = File::options().read(true).write(true).create(true).open("mapa").unwrap();
    f.write_at(b"oi", 4096).unwrap();
    let fd = f.as_raw_fd() as u64;
    assert_eq!(chama(9, 0, 4096, 3, 1, fd, 0), -19);
    for (marcas, prot) in [(2, 3), (1, 1)] {
        let r = chama(9, 0, 4096, prot, marcas, fd, 4096);
        assert!(r > 0);
        if marcas == 1 { assert_eq!(faz(10, r as u64, 4096, 3), -13); }
        unsafe {
            let p = r as *mut u8;
            assert_eq!(std::slice::from_raw_parts(p, 4), b"oi\0\0");
            if prot == 3 { p.write_volatile(42); }
        }
        assert_eq!(faz(11, r as u64, 4096, 0), 0);
    }
    f.set_len(1).unwrap();
    drop(f);
    assert_eq!(fs::read("mapa").unwrap(), [0]);
    fs::remove_file("mapa").unwrap();
}

fn isolamento() {
    env::set_current_dir("/../..").unwrap();
    assert_eq!(env::current_dir().unwrap().to_str(), Some("/"));
    for c in ["../../eu/segredo.txt", "/../../programas/arquivos-linux/programa", "/pyxel/segredo.txt",
        "../dados/outro/segredo.txt", "2:/x", "pendrive/x", "a\\..\\..\\x"] {
        assert!(File::open(c).is_err(), "leu {c}");
        assert!(fs::write(c, b"mudou").is_err(), "escreveu {c}");
    }
    let mut b = [9; 16];
    File::open("/dev/zero").unwrap().read_exact(&mut b).unwrap();
    assert_eq!(b, [0; 16]);
    for n in ["urandom", "random"] {
        File::open(format!("/dev/{n}")).unwrap().read_exact(&mut b).unwrap();
        assert_ne!(b, [0; 16]);
    }
    File::open("/dev/tty").unwrap();
    assert_eq!(File::open("/dev/null").unwrap().read(&mut b).unwrap(), 0);
    fs::write("/dev/null", b"nada").unwrap();
}

// Varios fios nos arquivos ao mesmo tempo, cada um com a sua lista de pedacos
fn juntos() {
    let fios: Vec<_> = (0..6u8).map(|n| std::thread::spawn(move || {
        let nome = format!("fio{n}");
        for vez in 0..8u8 {
            let bloco = vec![n * 16 + vez; 30_000 + n as usize * 7_000];
            fs::write(&nome, &bloco).unwrap();
            assert!(fs::read(&nome).unwrap() == bloco);
            let mut b = vec![9u8; 4096 * (n as usize + 1) * 20];
            let v: Vec<[u64; 2]> = b.chunks_mut(4096).map(|c| [c.as_mut_ptr() as u64, 4096]).collect();
            let zero = File::open("/dev/zero").unwrap();
            let r = faz(19, zero.as_raw_fd() as u64, v.as_ptr() as u64, v.len() as u64);
            assert_eq!(r as usize, b.len());
            assert!(b.iter().all(|&x| x == 0));
        }
        fs::remove_file(&nome).unwrap();
    })).collect();
    for f in fios { f.join().unwrap(); }
    assert!(fs::read_dir("/").unwrap().next().is_none());
}

fn main() {
    let args: Vec<_> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("guarda" | "espera" | "falha") => {
            let mut f = File::create("recado.txt").unwrap();
            writeln!(f, "{}", args.get(2).unwrap_or(&args[1])).unwrap();
            if args[1] == "espera" {
                println!("esperando Ctrl+C");
                loop { std::hint::spin_loop(); }
            }
            if args[1] == "falha" { unsafe { asm!("ud2", options(noreturn)); } }
            faz(60, 0, 0, 0);
            unreachable!()
        }
        Some("le") => { print!("{}", fs::read_to_string("recado.txt").unwrap()); return; }
        Some("data") => { data_no_disco(true); return; }
        Some("lembra") => { data_no_disco(false); return; }
        Some("vazio") => {
            assert!(fs::read_dir("/").unwrap().next().is_none());
            assert_eq!(File::create("recado.txt").unwrap_err().raw_os_error(), Some(30));
            println!("raiz vazia");
            return;
        }
        _ => {}
    }
    isolamento();
    fs::create_dir(".config").unwrap();
    env::set_current_dir("//.config/.").unwrap();
    assert_eq!(fs::read("nada").unwrap_err().kind(), ErrorKind::NotFound);
    fs::write("a", b"um").unwrap();
    assert_eq!(File::create_new("a").unwrap_err().kind(), ErrorKind::AlreadyExists);
    OpenOptions::new().append(true).open("a").unwrap().write_all(b" dois").unwrap();
    assert_eq!(fs::read_to_string("a").unwrap(), "um dois");
    fs::rename("a", "b").unwrap();
    let nomes = fs::read_dir(".").unwrap().map(|x| x.unwrap().file_name()).collect::<Vec<_>>();
    assert_eq!(nomes, ["b"]);
    assert_eq!(fs::metadata("b").unwrap().len(), 7);
    assert!(fs::metadata(".").unwrap().is_dir());
    let mut f = OpenOptions::new().write(true).open("b").unwrap();
    f.seek(SeekFrom::Start(10)).unwrap();
    f.write_all(b"x").unwrap();
    drop(f);
    assert_eq!(fs::copy("b", "c").unwrap(), 11);
    assert_eq!(fs::read("c").unwrap(), b"um dois\0\0\0x");
    assert_eq!(fs::remove_dir("/.config").unwrap_err().raw_os_error(), Some(39));
    fs::rename("c", "b").unwrap();
    fs::remove_file("b").unwrap();
    // Uma pasta aberta: o nome dela, e o que ha dentro dela pelo numero
    let aberta = OpenOptions::new().read(true).custom_flags(0o10200000).open("/.config").unwrap(); // O_PATH e O_DIRECTORY
    let n = format!("/proc/self/fd/{}", aberta.as_raw_fd());
    assert_eq!(fs::read_link(&n).unwrap().to_str(), Some("/.config"));
    fs::create_dir(format!("{n}/dentro")).unwrap();
    assert!(fs::metadata("/.config/dentro").unwrap().is_dir());
    fs::remove_dir("dentro").unwrap();
    assert_eq!(fs::create_dir("/proc/self/fd/77/x").unwrap_err().kind(), ErrorKind::NotFound);
    drop(aberta);
    assert_eq!(fs::read_link("/proc/self/cwd").unwrap().to_str(), Some("/.config"));
    assert!(fs::metadata("/tmp").unwrap().is_dir());
    env::set_current_dir("..").unwrap();
    fs::remove_dir(".config").unwrap();
    datas();
    ponteiros();
    descritores();
    pasta();
    mapa();
    limites();
    juntos();
    println!("arquivos do Linux certos");
}
