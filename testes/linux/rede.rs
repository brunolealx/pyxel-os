// Rede com a std e a libc que ela ja traz: conversas dentro do Pyxel e, com `fora PORTA`, com um servidor la fora.
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::{Duration, Instant};

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Evento { o_que: u32, dado: u64 }
extern "C" {
    fn epoll_create1(m: i32) -> i32;
    fn epoll_ctl(e: i32, o: i32, f: i32, v: *mut Evento) -> i32;
    fn epoll_wait(e: i32, v: *mut Evento, n: i32, ms: i32) -> i32;
    fn close(f: i32) -> i32;
}

fn dados(n: usize, semente: u32) -> Vec<u8> { (0..n as u32).map(|i| (i.wrapping_mul(31).wrapping_add(semente) >> 3) as u8).collect() }

fn eco(mut s: TcpStream) { let mut b = [0; 5000]; loop { let n = s.read(&mut b).unwrap(); if n == 0 { return; } s.write_all(&b[..n]).unwrap(); } }

fn vai_e_volta(s: TcpStream, d: Vec<u8>) {
    let (mut manda, mut le) = (s.try_clone().unwrap(), s);
    let d2 = d.clone();
    let t = thread::spawn(move || { manda.write_all(&d2).unwrap(); manda.shutdown(Shutdown::Write).unwrap(); });
    let mut volta = Vec::new();
    le.read_to_end(&mut volta).unwrap();
    t.join().unwrap();
    assert!(volta == d, "{} de {}", volta.len(), d.len());
}

fn por_dentro() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let la = l.local_addr().unwrap();
    let t = thread::spawn(move || { let v: Vec<_> = (0..4).map(|_| { let s = l.accept().unwrap().0; thread::spawn(|| eco(s)) }).collect(); for t in v { t.join().unwrap(); } });
    let v: Vec<_> = (0..4).map(|i| thread::spawn(move || { let s = TcpStream::connect(la).unwrap(); assert_eq!(s.peer_addr().unwrap(), la); vai_e_volta(s, dados(150_000 + i, i as u32)); })).collect();
    for t in v { t.join().unwrap(); }
    t.join().unwrap();
    println!("quatro conversas certas");

    assert_eq!(TcpStream::connect(la).unwrap_err().kind(), ErrorKind::ConnectionRefused);
    assert_eq!(UdpSocket::bind("127.0.0.1:80").unwrap_err().kind(), ErrorKind::PermissionDenied);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let mut b = l.accept().unwrap().0;
    a.set_nodelay(true).unwrap();
    b.set_read_timeout(Some(Duration::from_millis(80))).unwrap();
    let antes = Instant::now();
    assert_eq!(b.read(&mut [0; 9]).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert!(antes.elapsed() >= Duration::from_millis(75));
    b.set_read_timeout(None).unwrap();
    a.write_all(b"espiado").unwrap();
    let mut x = [0; 20];
    while b.peek(&mut x).unwrap() < 7 {}
    assert_eq!((b.read(&mut x).unwrap(), &x[..7]), (7, &b"espiado"[..]));
    a.set_nonblocking(true).unwrap();
    assert_eq!(a.read(&mut x).unwrap_err().kind(), ErrorKind::WouldBlock);
    l.set_nonblocking(true).unwrap();
    assert_eq!(l.accept().unwrap_err().kind(), ErrorKind::WouldBlock);

    // Acordado pela rede, so com o que e novo
    unsafe {
        let e = epoll_create1(0);
        let mut v = [Evento { o_que: 0, dado: 0 }; 4];
        assert_eq!(epoll_ctl(e, 1, a.as_raw_fd(), &mut Evento { o_que: 1 | 0x2000 | 1 << 31, dado: 5 }), 0);
        assert_eq!(epoll_wait(e, v.as_mut_ptr(), 4, 0), 0);
        let t = thread::spawn(move || { thread::sleep(Duration::from_millis(40)); b.write_all(b"oi").unwrap(); thread::sleep(Duration::from_millis(40)); b });
        assert_eq!(epoll_wait(e, v.as_mut_ptr(), 4, 5000), 1);
        assert_eq!({ v[0].o_que }, 1);
        assert_eq!(epoll_wait(e, v.as_mut_ptr(), 4, 10), 0);
        assert_eq!(a.read(&mut x).unwrap(), 2);
        drop(t.join().unwrap());
        assert_eq!(epoll_wait(e, v.as_mut_ptr(), 4, 5000), 1);
        assert_eq!({ v[0].o_que } & 0x2001, 0x2001);
        assert_eq!(a.read(&mut x).unwrap(), 0);
        close(e);
    }
    println!("prazos e avisos certos");

    let (a, b) = (UdpSocket::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("127.0.0.1:0").unwrap());
    a.send_to(b"carta", b.local_addr().unwrap()).unwrap();
    assert_eq!(b.recv_from(&mut x).unwrap(), (5, a.local_addr().unwrap()));
    b.connect(a.local_addr().unwrap()).unwrap();
    b.send(b"uma resposta comprida demais").unwrap();
    assert_eq!((a.recv(&mut x[..8]).unwrap(), &x[..8]), (8, &b"uma resp"[..]));
    let (mut a, mut b) = UnixStream::pair().unwrap();
    a.write_all(b"vizinho").unwrap();
    a.shutdown(Shutdown::Write).unwrap();
    let mut s = String::new();
    b.read_to_string(&mut s).unwrap();
    b.write_all(b"volta").unwrap();
    assert_eq!((s.as_str(), a.read(&mut x).unwrap()), ("vizinho", 5));
    drop(b);
    assert_eq!(a.write(b"x").unwrap_err().kind(), ErrorKind::BrokenPipe);
    assert_eq!(("localhost", 80).to_socket_addrs().unwrap().next(), Some(SocketAddr::from(([127, 0, 0, 1], 80))));
    println!("cartas e vizinhos certos");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map_or("", |s| s) {
        "" => { por_dentro(); println!("rede do Linux certa"); }
        "fora" => {
            let porta: u16 = args[1].parse().unwrap();
            println!("{}", std::fs::read_to_string("/etc/resolv.conf").unwrap().trim());
            let v: Vec<_> = (0..3).map(|i| thread::spawn(move || vai_e_volta(TcpStream::connect(("10.0.2.2", porta)).unwrap(), dados(400_000, i)))).collect();
            for t in v { t.join().unwrap(); }
            println!("tres conversas la fora certas");
        }
        "nome" => match (args[1].as_str(), 443).to_socket_addrs() { Ok(v) => println!("{} fica em {:?}", args[1], v.map(|a| a.ip()).collect::<Vec<_>>()), Err(e) => println!("nao achei: {e}") },
        "busca" => {
            let mut s = TcpStream::connect((args[1].as_str(), 80)).unwrap();
            write!(s, "GET / HTTP/1.0\r\nHost: {}\r\n\r\n", args[1]).unwrap();
            let mut r = Vec::new();
            s.read_to_end(&mut r).unwrap();
            println!("{} bytes: {}", r.len(), String::from_utf8_lossy(&r).lines().next().unwrap_or(""));
        }
        outro => panic!("{outro}?"),
    }
}
