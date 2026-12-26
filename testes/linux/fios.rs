// Fios com a std: o que um programa comum do Linux usa. Os argumentos escolhem os que acabam de outro jeito.
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Barrier, Condvar, Mutex, RwLock};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

thread_local!(static MEU: Cell<u64> = const { Cell::new(0) });

fn conta() {
    // Cada um guarda as suas contas e a sua memoria local, com os outros no meio
    let soma = Arc::new(Mutex::new(0u64));
    let todos: Vec<_> = (0..12u64).map(|n| { let s = soma.clone(); thread::spawn(move || {
        MEU.set(n);
        let mut x = n as f64;
        for i in 0..20_000 { x = x * 0.5 + n as f64; if i % 20 == 0 { *s.lock().unwrap() += 1; } }
        assert_eq!(MEU.get(), n);
        assert!((x - 2.0 * n as f64).abs() < 1e-9);
        n * n
    }) }).collect();
    assert_eq!(todos.into_iter().map(|t| t.join().unwrap()).sum::<u64>(), 506);
    assert_eq!(*soma.lock().unwrap(), 12_000);
    assert_eq!(MEU.get(), 0);
}

fn conversa() {
    let (manda, recebe) = mpsc::sync_channel(3);
    for n in 0..5u64 { let m = manda.clone(); thread::spawn(move || for i in 0..200 { m.send(n * 1000 + i).unwrap(); }); }
    drop(manda);
    assert_eq!(recebe.iter().count(), 1000);
    let (_vivo, nada) = mpsc::channel::<()>();
    let antes = Instant::now();
    assert!(nada.recv_timeout(Duration::from_millis(80)).is_err());
    let levou = antes.elapsed().as_millis();
    assert!((80..1500).contains(&levou), "prazo de {levou} ms");
    let par = Arc::new((Mutex::new(false), Condvar::new()));
    let b = Arc::new(Barrier::new(8));
    let r = Arc::new(RwLock::new(0));
    let esperam: Vec<_> = (0..7).map(|_| { let (p, b, r) = (par.clone(), b.clone(), r.clone()); thread::spawn(move || {
        b.wait();
        let _v = p.1.wait_while(p.0.lock().unwrap(), |pronto| !*pronto).unwrap();
        *r.write().unwrap() += 1;
    }) }).collect();
    b.wait();
    sleep(Duration::from_millis(20));
    *par.0.lock().unwrap() = true;
    par.1.notify_all();
    for t in esperam { t.join().unwrap(); }
    assert_eq!(*r.read().unwrap(), 7);
}

fn memoria() {
    // Todos pedem e devolvem memoria ao mesmo tempo
    thread::scope(|s| for n in 0..6u8 { s.spawn(move || for i in 1..60usize {
        let v = vec![n; i * 9_000];
        thread::yield_now();
        assert!(v.iter().all(|b| *b == n));
    }); });
    // As vagas e as pilhas voltam
    for _ in 0..300 { thread::spawn(|| ()).join().unwrap(); }
    // Um que falha com panic! nao leva os outros
    std::panic::set_hook(Box::new(|_| ()));
    assert!(thread::spawn(|| panic!("de proposito")).join().is_err());
    // Mais fios do que ha vagas: um erro, e nao uma queda
    let para = Arc::new(AtomicU64::new(0));
    let mut muitos = Vec::new();
    while muitos.len() < 200 {
        let p = para.clone();
        match thread::Builder::new().stack_size(64 << 10).spawn(move || while p.load(SeqCst) == 0 { sleep(Duration::from_millis(5)); }) { Ok(t) => muitos.push(t), Err(_) => break }
    }
    assert!((20..200).contains(&muitos.len()), "{} fios", muitos.len());
    para.store(1, SeqCst);
    for t in muitos { t.join().unwrap(); }
}

fn main() {
    let jeito = std::env::args().nth(1).unwrap_or_default();
    if jeito.is_empty() {
        println!("nucleos: {}", thread::available_parallelism().unwrap());
        for (nome, faz) in [("conta", conta as fn()), ("conversa", conversa), ("memoria", memoria)] { faz(); println!("{nome} certa"); }
        println!("fios do Linux certos");
        return;
    }
    // Um dorme, um gasta o processador, e um espera para sempre
    thread::spawn(|| loop { sleep(Duration::from_millis(3)); });
    thread::spawn(|| loop { std::hint::spin_loop(); });
    thread::spawn(|| { let (_m, r) = mpsc::channel::<()>(); let _ = r.recv(); });
    println!("fios trabalhando");
    match jeito.as_str() {
        "sai" => { thread::spawn(|| std::process::exit(7)); loop { thread::park(); } }
        "erra" => { thread::spawn(|| unsafe { (8 as *mut u8).write_volatile(1) }); loop { thread::park(); } }
        "aborta" => { thread::spawn(|| std::process::abort()); loop { thread::park(); } }
        _ => loop { thread::park(); },
    }
}
