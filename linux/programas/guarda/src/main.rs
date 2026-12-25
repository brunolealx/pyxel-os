//! Dono do terminal e do que roda nele. A tela (`pyxel-tela janela`) so desenha: ela pode ser
//! trocada ou quebrar sem fechar o que esta aberto.
//!
//! - SIGHUP: troca a tela pela versao que estiver instalada agora.
//! - Se a tela cair ou parar de responder logo depois de abrir, entra a versao anterior.
//! - Se nenhuma funcionar, sobra o console do Linux em texto puro.
//!
//! Este programa e pequeno de proposito: uma mudanca nele so vale depois de reiniciar.
//! Ao mudar o combinado com a tela, aumente VERSAO.
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const VERSAO: u32 = 1;
const ATUAL: &str = "/usr/lib/pyxel/pyxel-tela";
const ANTERIOR: &str = "/usr/lib/pyxel/pyxel-tela.anterior";
/// A tela sai com este codigo quando o shell terminou.
const SHELL_ACABOU: i32 = 10;
/// Uma tela que cai antes disso e considerada quebrada.
const CEDO: Duration = Duration::from_secs(30);
/// A tela da sinal de vida duas vezes por segundo. O pendrive pode travar tudo por alguns segundos.
const SEM_SINAL: Duration = Duration::from_secs(20);
/// Aqui fica o programa que esta desenhando, depois do primeiro sinal de vida. O `troca-tela` le.
const VIVA: &str = "/run/pyxel-tela/viva";
const KDSETMODE: libc::c_ulong = 0x4B3A;

static SAIR: AtomicBool = AtomicBool::new(false);
static TROCAR: AtomicBool = AtomicBool::new(false);
extern "C" fn sinal(s: libc::c_int) {
    if s == libc::SIGHUP { TROCAR.store(true, Relaxed) } else { SAIR.store(true, Relaxed) }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("versao") {
        println!("{VERSAO}");
        return;
    }
    unsafe {
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(s, sinal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
    let console = Console::novo();
    let r = roda();
    console.devolve();
    if let Err(e) = r {
        avisa(&format!("Tela do Pyxel indisponivel ({e}). Abrindo em texto."));
        avisa(&Command::new("/bin/bash").arg("-l").env("TERM", "linux").exec().to_string());
    }
}

/// Sem `eprintln!`: ele encerra o programa se o console nao aceitar o texto.
fn avisa(texto: &str) { let _ = writeln!(io::stderr(), "{texto}\r"); }

/// So volta com `Ok` quando o servico deve parar.
fn roda() -> io::Result<()> {
    loop {
        let mut shell = Shell::abre()?;
        let r = telas(&shell);
        let _ = shell.processo.kill();
        let _ = shell.processo.wait();
        if !r? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Mantem uma tela aberta para este shell. `true` quando o shell terminou.
fn telas(shell: &Shell) -> io::Result<bool> {
    let estado = unsafe { cria(libc::memfd_create(c"tela".as_ptr(), libc::MFD_CLOEXEC))? };
    let mut programa = ATUAL;
    let mut falhas = 0;
    let mut refaz = false;
    loop {
        TROCAR.store(false, Relaxed);
        let fim = match Janela::abre(programa, shell, &estado, refaz) {
            Ok(j) => j.acompanha(programa),
            Err(e) => Fim::Caiu(e.to_string(), Duration::ZERO),
        };
        match fim {
            Fim::Servico => return Ok(false),
            Fim::Shell => return Ok(true),
            Fim::Troca => {
                (programa, falhas, refaz) = (ATUAL, 0, false);
            }
            Fim::Caiu(motivo, viveu) => {
                avisa(&format!("{programa}: {motivo}"));
                refaz = true;
                if viveu >= CEDO {
                    // Ja estava funcionando: o que ela guardou ao abrir esta velho
                    falhas = 0;
                    unsafe { libc::ftruncate(estado.as_raw_fd(), 0); }
                    continue;
                }
                falhas += 1;
                if falhas >= 4 {
                    return Err(io::Error::other(motivo));
                }
                if programa == ATUAL && Path::new(ANTERIOR).exists() {
                    programa = ANTERIOR;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

/// `Caiu` traz o motivo e por quanto tempo a tela funcionou.
enum Fim { Servico, Shell, Troca, Caiu(String, Duration) }

struct Janela { processo: Child, sinal_de_vida: OwnedFd }

impl Janela {
    fn abre(programa: &str, shell: &Shell, estado: &OwnedFd, refaz: bool) -> io::Result<Self> {
        let mut cano = [0; 2];
        unsafe { erro(libc::pipe2(cano.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK))?; }
        let (le, escreve) = unsafe { (OwnedFd::from_raw_fd(cano[0]), OwnedFd::from_raw_fd(cano[1])) };
        let passa = [shell.mestre.as_raw_fd(), estado.as_raw_fd(), escreve.as_raw_fd()];
        let mut c = Command::new(programa);
        c.arg("janela")
            .env("PYXEL_TERMINAL", passa[0].to_string())
            .env("PYXEL_ESTADO", passa[1].to_string())
            .env("PYXEL_VIDA", passa[2].to_string());
        if refaz { c.env("PYXEL_REFAZ", "1"); }
        unsafe {
            c.pre_exec(move || {
                for fd in passa { erro(libc::fcntl(fd, libc::F_SETFD, 0))?; }
                Ok(())
            });
        }
        Ok(Janela { processo: c.spawn()?, sinal_de_vida: le })
    }

    fn acompanha(mut self, programa: &str) -> Fim {
        let abriu = Instant::now();
        let mut ultimo = abriu;
        loop {
            if let Ok(Some(s)) = self.processo.try_wait() {
                return if s.code() == Some(SHELL_ACABOU) { Fim::Shell } else { Fim::Caiu(motivo(s), ultimo - abriu) };
            }
            if SAIR.load(Relaxed) {
                self.fecha();
                return Fim::Servico;
            }
            if TROCAR.load(Relaxed) {
                return match self.fecha() {
                    Some(s) if s.code() == Some(SHELL_ACABOU) => Fim::Shell,
                    _ => Fim::Troca,
                };
            }
            if espera(self.sinal_de_vida.as_raw_fd(), 500) {
                if ultimo == abriu { let _ = std::fs::write(VIVA, programa); }
                ultimo = Instant::now();
            } else if ultimo.elapsed() > SEM_SINAL {
                let _ = self.processo.kill();
                let _ = self.processo.wait();
                return Fim::Caiu("parou de responder".into(), ultimo - abriu);
            }
        }
    }

    /// Pede para a tela guardar o que mostra e sair.
    fn fecha(&mut self) -> Option<ExitStatus> {
        unsafe { libc::kill(self.processo.id() as i32, libc::SIGTERM); }
        for _ in 0..30 {
            if let Ok(Some(s)) = self.processo.try_wait() { return Some(s); }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.processo.kill();
        self.processo.wait().ok()
    }
}

fn motivo(s: ExitStatus) -> String {
    match s.signal() {
        Some(n) => format!("caiu com o sinal {n}"),
        None => format!("saiu com o codigo {}", s.code().unwrap_or(-1)),
    }
}

/// `true` se chegou sinal de vida. Uma ponta fechada fica para o `try_wait`.
fn espera(fd: RawFd, ms: i32) -> bool {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    if unsafe { libc::poll(&mut p, 1, ms) } <= 0 { return false; }
    let mut lixo = [0u8; 256];
    if unsafe { libc::read(fd, lixo.as_mut_ptr().cast(), lixo.len()) } > 0 { return true; }
    std::thread::sleep(Duration::from_millis(100));
    false
}

struct Shell { mestre: OwnedFd, processo: Child }

impl Shell {
    fn abre() -> io::Result<Self> {
        let (mut m, mut e) = (0, 0);
        // A tela acerta o tamanho assim que abre
        let ws = libc::winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
        unsafe {
            erro(libc::openpty(&mut m, &mut e, std::ptr::null_mut(), std::ptr::null(), &ws))?;
            erro(libc::fcntl(m, libc::F_SETFD, libc::FD_CLOEXEC))?;
            // Um programa que nao le a entrada nao pode travar a tela
            erro(libc::fcntl(m, libc::F_SETFL, libc::O_NONBLOCK))?;
        }
        let (mestre, escravo) = unsafe { (OwnedFd::from_raw_fd(m), File::from_raw_fd(e)) };
        let mut c = Command::new("/bin/bash");
        c.arg("-l")
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .stdin(escravo.try_clone()?)
            .stdout(escravo.try_clone()?)
            .stderr(escravo);
        unsafe {
            c.pre_exec(|| {
                erro(libc::setsid())?;
                erro(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
                Ok(())
            });
        }
        Ok(Shell { mestre, processo: c.spawn()? })
    }
}

/// O console do Linux por baixo da tela, para devolver em ordem.
struct Console(Option<libc::termios>);
impl Console {
    fn novo() -> Self {
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            Console((libc::tcgetattr(0, &mut t) == 0).then_some(t))
        }
    }
    fn devolve(&self) {
        unsafe {
            libc::ioctl(0, KDSETMODE, 0);
            if let Some(t) = &self.0 { libc::tcsetattr(0, libc::TCSANOW, t); }
        }
    }
}

fn erro(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r) }
}
unsafe fn cria(fd: libc::c_int) -> io::Result<OwnedFd> { Ok(OwnedFd::from_raw_fd(erro(fd)?)) }
