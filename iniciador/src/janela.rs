//! Janela de abertura do Pyxel OS, feita direto na API do Windows.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

type Handle = *mut c_void;

#[repr(C)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }

#[repr(C)]
struct Msg { hwnd: Handle, msg: u32, w: usize, l: isize, time: u32, x: i32, y: i32, extra: u32 }

#[repr(C)]
struct WndClass {
    style: u32,
    proc: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
}

#[repr(C)]
struct PaintStruct { hdc: Handle, erase: i32, rect: Rect, restore: i32, inc: i32, reserved: [u8; 32] }

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(c: *const WndClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32,
        w: i32, h: i32, parent: Handle, menu: Handle, inst: Handle, param: *const c_void) -> Handle;
    fn DefWindowProcW(h: Handle, m: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(m: *mut Msg, h: Handle, min: u32, max: u32) -> i32;
    fn DispatchMessageW(m: *const Msg) -> isize;
    fn PostMessageW(h: Handle, m: u32, w: usize, l: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn InvalidateRect(h: Handle, r: *const Rect, erase: i32) -> i32;
    fn BeginPaint(h: Handle, p: *mut PaintStruct) -> Handle;
    fn EndPaint(h: Handle, p: *const PaintStruct) -> i32;
    fn FillRect(dc: Handle, r: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, s: *const u16, n: i32, r: *mut Rect, fmt: u32) -> i32;
    fn GetSystemMetrics(i: i32) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn GetDC(h: Handle) -> Handle;
    fn ReleaseDC(h: Handle, dc: Handle) -> i32;
    fn LoadIconW(inst: Handle, name: *const u16) -> Handle;
    fn LoadCursorW(inst: Handle, name: *const u16) -> Handle;
    fn MessageBoxW(h: Handle, text: *const u16, title: *const u16, kind: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(o: Handle) -> i32;
    fn SelectObject(dc: Handle, o: Handle) -> Handle;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn GetDeviceCaps(dc: Handle, i: i32) -> i32;
    fn CreateFontW(h: i32, w: i32, esc: i32, ori: i32, weight: i32, it: u32, un: u32, st: u32,
        charset: u32, out: u32, clip: u32, quality: u32, pitch: u32, face: *const u16) -> Handle;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}

const WM_DESTROY: u32 = 0x0002;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const WS_POPUP_VISIVEL: u32 = 0x9000_0000;

// Cores no formato do GDI: 0xBBGGRR.
const FUNDO: u32 = 0x1A_0F_0F;
const LETRA: u32 = 0xB4_E5_3C;
const TEXTO: u32 = 0xC8_BE_BE;

const LARGURA: i32 = 440;
const ALTURA: i32 = 220;
const PIXEL: i32 = 11;

/// "PYXEL" em pixels: 5 letras de 5 colunas, com uma coluna vazia entre elas.
const LOGO: [&str; 7] = [
    "####. #...# #...# ##### #....",
    "#...# #...# #...# #.... #....",
    "#...# .#.#. .#.#. #.... #....",
    "####. ..#.. ..#.. ####. #....",
    "#.... ..#.. .#.#. #.... #....",
    "#.... ..#.. #...# #.... #....",
    "#.... ..#.. #...# ##### #####",
];

static JANELA: AtomicIsize = AtomicIsize::new(0);
static STATUS: Mutex<String> = Mutex::new(String::new());

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Tamanho da tela em relacao a 96 DPI, em porcentagem.
fn escala() -> i32 {
    unsafe {
        let dc = GetDC(null_mut());
        let dpi = GetDeviceCaps(dc, 88);
        ReleaseDC(null_mut(), dc);
        dpi.max(96) * 100 / 96
    }
}

unsafe fn retangulo(dc: Handle, x: i32, y: i32, w: i32, h: i32, cor: u32) {
    let pincel = CreateSolidBrush(cor);
    FillRect(dc, &Rect { left: x, top: y, right: x + w, bottom: y + h }, pincel);
    DeleteObject(pincel);
}

unsafe fn pintar(hwnd: Handle) {
    let mut ps: PaintStruct = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let e = |v: i32| v * escala() / 100;
    retangulo(dc, 0, 0, e(LARGURA), e(ALTURA), FUNDO);

    let p = e(PIXEL);
    let x0 = (e(LARGURA) - LOGO[0].len() as i32 * p) / 2;
    for (linha, desenho) in LOGO.iter().enumerate() {
        for (coluna, c) in desenho.bytes().enumerate() {
            if c == b'#' {
                retangulo(dc, x0 + coluna as i32 * p, e(48) + linha as i32 * p, p - e(1), p - e(1), LETRA);
            }
        }
    }

    let fonte = CreateFontW(-e(15), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, utf16("Consolas").as_ptr());
    let antiga = SelectObject(dc, fonte);
    SetTextColor(dc, TEXTO);
    SetBkMode(dc, 1);
    let texto = utf16(&STATUS.lock().unwrap());
    let mut area = Rect { left: 0, top: e(160), right: e(LARGURA), bottom: e(190) };
    DrawTextW(dc, texto.as_ptr(), -1, &mut area, 0x1 | 0x4 | 0x20); // centro, meio, uma linha
    SelectObject(dc, antiga);
    DeleteObject(fonte);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn eventos(h: Handle, m: u32, w: usize, l: isize) -> isize {
    match m {
        WM_PAINT => { pintar(h); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(h, m, w, l),
    }
}

/// Cria a janela na thread atual, que depois precisa chamar [`rodar`].
pub fn abrir() {
    unsafe {
        SetProcessDPIAware();
        let inst = GetModuleHandleW(null());
        let nome = utf16("PyxelOS");
        RegisterClassW(&WndClass {
            style: 0, proc: eventos, cls_extra: 0, wnd_extra: 0, instance: inst,
            icon: LoadIconW(inst, 1 as *const u16),
            cursor: LoadCursorW(null_mut(), 32514 as *const u16), // ampulheta
            background: null_mut(), menu: null(), name: nome.as_ptr(),
        });
        let (w, h) = (LARGURA * escala() / 100, ALTURA * escala() / 100);
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, nome.as_ptr(), utf16("Pyxel OS").as_ptr(),
            WS_POPUP_VISIVEL, (GetSystemMetrics(0) - w) / 2, (GetSystemMetrics(1) - h) / 2, w, h,
            null_mut(), null_mut(), inst, null());
        JANELA.store(hwnd as isize, Ordering::SeqCst);
    }
}

/// Atende a janela ate ela fechar.
pub fn rodar() {
    unsafe {
        let mut m: Msg = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    }
}

pub fn status(s: &str) {
    *STATUS.lock().unwrap() = s.to_string();
    unsafe { InvalidateRect(JANELA.load(Ordering::SeqCst) as Handle, null(), 0) };
}

pub fn fechar() {
    unsafe { PostMessageW(JANELA.load(Ordering::SeqCst) as Handle, WM_CLOSE, 0, 0) };
}

pub fn erro(texto: &str) {
    unsafe { MessageBoxW(null_mut(), utf16(texto).as_ptr(), utf16("Pyxel OS").as_ptr(), 0x10 | 0x1_0000) };
}
