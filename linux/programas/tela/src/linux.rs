//! O que depende do Linux: framebuffer, console e pseudoterminal.
use pyxel_nucleo::Area;
use std::ffi::CStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};

const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
const FBIOPUT_VSCREENINFO: libc::c_ulong = 0x4601;
const FBIOBLANK: libc::c_ulong = 0x4611;
const FB_ACTIVATE_FORCE: u32 = 128;
const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;
const KDSETMODE: libc::c_ulong = 0x4B3A;
const VT_GETSTATE: libc::c_ulong = 0x5603;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Bits { inicio: u32, tamanho: u32, msb_direita: u32 }

#[repr(C)]
#[derive(Default)]
struct VarInfo {
    larg: u32, alt: u32, larg_virtual: u32, alt_virtual: u32, desloc_x: u32, desloc_y: u32,
    bits: u32, cinza: u32,
    vermelho: Bits, verde: Bits, azul: Bits, transparencia: Bits,
    fora_do_padrao: u32, ativa: u32,
    resto: [u32; 18],
}

#[repr(C)]
#[derive(Default)]
struct FixInfo {
    id: [u8; 16], inicio: libc::c_ulong, tamanho: u32, tipo: u32, tipo_aux: u32, visual: u32,
    passo_x: u16, passo_y: u16, passo_wrap: u16, bytes_por_linha: u32,
    mmio: libc::c_ulong, mmio_tam: u32, acel: u32, capacidades: u16, reservado: [u16; 2],
}

pub struct Video {
    memoria: *mut u8,
    tamanho: usize,
    inicio: usize,
    bytes_por_linha: usize,
    bytes: usize,
    cores: [Bits; 3],
    pub larg: usize,
    pub alt: usize,
    marca: String,
}

/// Muda quando o driver definitivo da placa assume o lugar do provisorio.
fn marca_do_video() -> String {
    ["name", "virtual_size", "bits_per_pixel"]
        .map(|n| std::fs::read_to_string(format!("/sys/class/graphics/fb0/{n}")).unwrap_or_default())
        .concat()
}

impl Video {
    pub fn abre() -> io::Result<Self> {
        let marca = marca_do_video();
        let fb: File = OpenOptions::new().read(true).write(true).open("/dev/fb0")?;
        let (mut v, mut f) = (VarInfo::default(), FixInfo::default());
        unsafe {
            erro(libc::ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, &mut v))?;
            // Com UEFI e boot sem mensagens, o Linux so ativa o video quando alguem pede.
            v.ativa = FB_ACTIVATE_FORCE;
            libc::ioctl(fb.as_raw_fd(), FBIOPUT_VSCREENINFO, &mut v);
            libc::ioctl(fb.as_raw_fd(), FBIOBLANK, 0);
            erro(libc::ioctl(fb.as_raw_fd(), FBIOGET_VSCREENINFO, &mut v))?;
            erro(libc::ioctl(fb.as_raw_fd(), FBIOGET_FSCREENINFO, &mut f))?;
        }
        if !matches!(v.bits, 16 | 24 | 32) || f.tamanho == 0 {
            return Err(io::Error::other("formato de video nao suportado"));
        }
        let bytes = v.bits as usize / 8;
        let bytes_por_linha = f.bytes_por_linha as usize;
        let inicio = v.desloc_y as usize * bytes_por_linha + v.desloc_x as usize * bytes;
        let tamanho = f.tamanho as usize;
        if inicio + v.alt as usize * bytes_por_linha > tamanho {
            return Err(io::Error::other("memoria de video menor que a tela"));
        }
        let memoria = unsafe {
            libc::mmap(std::ptr::null_mut(), tamanho, libc::PROT_READ | libc::PROT_WRITE,
                       libc::MAP_SHARED, fb.as_raw_fd(), 0)
        };
        if memoria == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Video {
            memoria: memoria.cast(), tamanho, inicio, bytes_por_linha, bytes,
            cores: [v.vermelho, v.verde, v.azul],
            larg: v.larg as usize, alt: v.alt as usize, marca,
        })
    }

    /// Uma tela so na memoria, para o teste.
    pub fn de_teste(larg: usize, alt: usize) -> Self {
        let tamanho = larg * alt * 4;
        let memoria = unsafe {
            libc::mmap(std::ptr::null_mut(), tamanho, libc::PROT_READ | libc::PROT_WRITE,
                       libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0)
        };
        assert!(memoria != libc::MAP_FAILED);
        let cor = |inicio| Bits { inicio, tamanho: 8, msb_direita: 0 };
        Video { memoria: memoria.cast(), tamanho, inicio: 0, bytes_por_linha: larg * 4, bytes: 4,
                cores: [cor(16), cor(8), cor(0)], larg, alt, marca: String::new() }
    }

    pub fn trocou(&self) -> bool {
        self.marca != marca_do_video()
    }

    /// Copia uma area do desenho para a tela.
    pub fn mostra(&mut self, pixels: &[u32], a: Area) {
        let (fim_x, fim_y) = ((a.x + a.l).min(self.larg), (a.y + a.a).min(self.alt));
        for y in a.y..fim_y {
            for x in a.x..fim_x {
                let p = pixels[y * self.larg + x];
                let mut v = 0u32;
                for (cor, desloc) in self.cores.iter().zip([16, 8, 0]) {
                    v |= ((p >> desloc & 0xFF) >> 8u32.saturating_sub(cor.tamanho)) << cor.inicio;
                }
                // x < larg e y < alt, e `abre` conferiu que a tela cabe na memoria
                unsafe {
                    let destino = self.memoria.add(self.inicio + y * self.bytes_por_linha + x * self.bytes);
                    std::ptr::copy_nonoverlapping(v.to_le_bytes().as_ptr(), destino, self.bytes);
                }
            }
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.memoria.cast(), self.tamanho); }
    }
}

fn erro(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r) }
}

/// Teclado cru e console sem texto enquanto a tela do Pyxel estiver aberta.
/// Quem devolve o console como era e o `pyxel-guarda`, porque esta tela pode dar lugar a outra.
pub struct Console;

impl Console {
    pub fn assume() -> io::Result<Self> {
        unsafe {
            let mut cru: libc::termios = std::mem::zeroed();
            erro(libc::tcgetattr(0, &mut cru))?;
            libc::cfmakeraw(&mut cru);
            erro(libc::tcsetattr(0, libc::TCSANOW, &cru))?;
            erro(libc::ioctl(0, KDSETMODE, 1))?;
            Ok(Console)
        }
    }

    /// Falso quando a pessoa foi para outro console com Ctrl+Alt+F2.
    pub fn visivel(&self) -> bool {
        let mut estado = [0u16; 3];
        let mut nosso: libc::stat = unsafe { std::mem::zeroed() };
        unsafe {
            if libc::ioctl(0, VT_GETSTATE, estado.as_mut_ptr()) < 0 || libc::fstat(0, &mut nosso) < 0 {
                return true;
            }
        }
        libc::minor(nosso.st_rdev) == estado[0] as u32
    }
}

static SAIR: AtomicBool = AtomicBool::new(false);
extern "C" fn pede_saida(_: libc::c_int) { SAIR.store(true, Ordering::Relaxed); }

pub fn prepara_sinais() {
    unsafe {
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(s, pede_saida as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
}
pub fn deve_sair() -> bool { SAIR.load(Ordering::Relaxed) }

/// O lado de ca do terminal. Quem o abriu, e cuida do shell, e o `pyxel-guarda`.
pub struct Pty { pub mestre: OwnedFd }

impl Pty {
    pub fn redimensiona(&self, colunas: usize, linhas: usize) {
        let ws = libc::winsize { ws_row: linhas as u16, ws_col: colunas as u16, ws_xpixel: 0, ws_ypixel: 0 };
        unsafe { libc::ioctl(self.mestre.as_raw_fd(), libc::TIOCSWINSZ, &ws); }
    }

    /// Um terminal sem nada do outro lado, para o teste.
    pub fn de_teste() -> io::Result<(Self, OwnedFd)> {
        let (mut m, mut e) = (0, 0);
        unsafe {
            erro(libc::openpty(&mut m, &mut e, std::ptr::null_mut(), std::ptr::null(), std::ptr::null()))?;
            erro(libc::fcntl(m, libc::F_SETFL, libc::O_NONBLOCK))?;
            Ok((Pty { mestre: OwnedFd::from_raw_fd(m) }, OwnedFd::from_raw_fd(e)))
        }
    }
}

/// Um arquivo que o `pyxel-guarda` deixou aberto para esta tela.
pub fn recebido(variavel: &str) -> io::Result<OwnedFd> {
    let fd = std::env::var(variavel).ok().and_then(|v| v.parse::<RawFd>().ok()).filter(|n| *n > 2)
        .ok_or_else(|| io::Error::other(format!("falta {variavel}: esta tela e aberta pelo pyxel-guarda")))?;
    unsafe { erro(libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC))?; }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Le o que houver. `Ok(0)` e fim; `WouldBlock` e "nada agora".
pub fn le(fd: RawFd, buf: &mut [u8]) -> io::Result<usize> {
    let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
}

pub fn escreve(fd: RawFd, dados: &[u8]) -> io::Result<usize> {
    let n = unsafe { libc::write(fd, dados.as_ptr().cast(), dados.len()) };
    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
}

/// Espera teclado ou terminal. Devolve (teclado, terminal le, terminal aceita escrita).
pub fn espera(pty: RawFd, quer_escrever: bool, ms: i32) -> (bool, bool, bool) {
    let mut fds = [
        libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: pty, events: libc::POLLIN | if quer_escrever { libc::POLLOUT } else { 0 }, revents: 0 },
    ];
    if unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) } <= 0 {
        return (false, false, false);
    }
    let fim = libc::POLLHUP | libc::POLLERR;
    (fds[0].revents & (libc::POLLIN | fim) != 0,
     fds[1].revents & (libc::POLLIN | fim) != 0,
     fds[1].revents & libc::POLLOUT != 0)
}

/// Data e hora locais: `25/12/2026` e `12:00:00`.
pub fn agora() -> (String, String) {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let formata = |f: &CStr| {
            let mut b = [0u8; 32];
            let n = libc::strftime(b.as_mut_ptr().cast(), b.len(), f.as_ptr(), &tm);
            String::from_utf8_lossy(&b[..n]).into_owned()
        };
        (formata(c"%d/%m/%Y"), formata(c"%H:%M:%S"))
    }
}
