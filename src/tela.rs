// Front grafico do Pyxel OS: fundo, robozinho, janela do terminal e barra com relogio.
// Todo desenho passa pelo Blt da GOP, que funciona em qualquer formato de pixel.
use core::ffi::c_void;
use core::ptr::{addr_of_mut, null_mut};

use crate::fonte::{FONTE, PRIMEIRO, ULTIMO};
use crate::{Guid, Status, SystemTable, TableHeader};

#[repr(C)]
struct GopModeInfo { version: u32, largura: u32, altura: u32, formato: u32, mascara: [u32; 4], pixels_por_linha: u32 }
#[repr(C)]
struct GopMode { max_modo: u32, modo: u32, info: *mut GopModeInfo, tam_info: usize, base: u64, tamanho: usize }
#[repr(C)]
struct Gop {
    query: usize, set_mode: usize,
    blt: extern "efiapi" fn(*mut Gop, *mut u32, u32, usize, usize, usize, usize, usize, usize, usize) -> Status,
    mode: *mut GopMode,
}
const BLT_PREENCHE: u32 = 0;
const BLT_COPIA: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Hora { ano: u16, mes: u8, dia: u8, hora: u8, minuto: u8, segundo: u8, pad1: u8, nano: u32, fuso: i16, verao: u8, pad2: u8 }

#[repr(C)]
struct RuntimeServices {
    hdr: TableHeader,
    get_time: extern "efiapi" fn(*mut Hora, *mut c_void) -> Status,
}

const LETRA_L: usize = 8;
const LETRA_A: usize = 16;
const ESCALA_MAX: usize = 4;
const MAX_COLUNAS: usize = 160;
const MAX_LINHAS: usize = 64;
const BARRA: usize = 48;
const TITULO: usize = 32;
const MARGEM: usize = 8;

const FUNDO_JANELA: u32 = 0x0F172A;
const AZUL: u32 = 0x2563EB;
const ESCURO: u32 = 0x1E293B;
const FUNDO_BARRA: u32 = 0x111827;
const CLARO: u32 = 0xF5F7FA;
const OLHO: u32 = 0x00E5FF;

#[derive(Clone, Copy, PartialEq)]
struct Celula { letra: u8, cor: u8, cursor: bool }
const VAZIA: Celula = Celula { letra: b' ', cor: 0x0F, cursor: false };
// Nunca e igual a uma celula real, entao obriga a redesenhar
const APAGADA: Celula = Celula { letra: 0, cor: 0, cursor: false };

struct Tela {
    ativa: bool,
    gop: *mut Gop,
    larg: usize, alt: usize, escala: usize,
    // area de texto da janela, em pixels e em letras
    tx: usize, ty: usize, colunas: usize, linhas: usize,
    x: usize, y: usize, cor: u8,
    quer: [[Celula; MAX_COLUNAS]; MAX_LINHAS],
    mostra: [[Celula; MAX_COLUNAS]; MAX_LINHAS],
    pixels: [u32; LETRA_L * LETRA_A * ESCALA_MAX * ESCALA_MAX],
    // robozinho grande: canto e largura da cabeca (0 = nao coube)
    rx: usize, ry: usize, rtam: usize, piscando: bool,
    ms: usize,
}

// Comeca toda zerada para nao ocupar espaco no arquivo .EFI
static mut TELA: Tela = Tela {
    ativa: false, gop: null_mut(),
    larg: 0, alt: 0, escala: 0,
    tx: 0, ty: 0, colunas: 0, linhas: 0,
    x: 0, y: 0, cor: 0,
    quer: [[APAGADA; MAX_COLUNAS]; MAX_LINHAS],
    mostra: [[APAGADA; MAX_COLUNAS]; MAX_LINHAS],
    pixels: [0; LETRA_L * LETRA_A * ESCALA_MAX * ESCALA_MAX],
    rx: 0, ry: 0, rtam: 0, piscando: false,
    ms: 0,
};

// A UEFI roda o sistema em uma linha so, sem interrupcao nossa mexendo na tela
fn tela() -> &'static mut Tela { unsafe { &mut *addr_of_mut!(TELA) } }

// Memoria da tela, para desenhar sem a UEFI
pub struct Quadro { pub base: u64, pub tamanho: usize, pub largura: u32, pub altura: u32, pub por_linha: u32, pub formato: u32 }
const SO_BLT: u32 = 3;

// None sem tela grafica, ou quando ela so aceita o Blt da UEFI
pub fn quadro() -> Option<Quadro> {
    let gop = tela().gop;
    if gop.is_null() { return None; }
    let m = unsafe { &*(*gop).mode };
    let i = unsafe { &*m.info };
    if i.formato >= SO_BLT || m.base == 0 { return None; }
    Some(Quadro { base: m.base, tamanho: m.tamanho, largura: i.largura, altura: i.altura, por_linha: i.pixels_por_linha, formato: i.formato })
}

pub fn ativa() -> bool { tela().ativa }
pub fn desliga() { tela().ativa = false; }
// (colunas, linhas) de texto; sem tela grafica, o padrao da UEFI
pub fn tamanho() -> (usize, usize) {
    let t = tela();
    if t.ativa { (t.colunas, t.linhas) } else { (80, 25) }
}
pub fn muda_cor(c: usize) { tela().cor = c as u8; }

// Liga a tela grafica. Devolve false se o computador nao tiver uma que sirva.
pub fn liga(st: &SystemTable) -> bool {
    // EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID
    let guid = Guid { a: 0x9042A9DE, b: 0x23DC, c: 0x4A38, d: [0x96,0xFB,0x7A,0xDE,0xD0,0x80,0x51,0x6A] };
    let mut proto: *mut c_void = null_mut();
    let bs = unsafe { &*st.boot_services };
    if (bs.locate_protocol)(&guid, null_mut(), &mut proto) != 0 || proto.is_null() { return false; }
    let t = tela();
    t.gop = proto as *mut Gop;
    if !t.mede() { return false; }
    t.ativa = true;
    t.limpa();
    t.desenha_tudo(st);
    true
}

// Os drivers podem ter trocado a resolucao ou escrito por cima
pub fn redesenha(st: &SystemTable) {
    let t = tela();
    if !t.ativa { return; }
    let (larg, alt) = (t.larg, t.alt);
    if !t.mede() { t.ativa = false; return; }
    if (larg, alt) != (t.larg, t.alt) { t.limpa(); }
    t.desenha_tudo(st);
}

pub fn limpa() {
    let t = tela();
    t.limpa();
    t.mostra_texto();
}

pub fn escreve(texto: &[u16]) {
    let t = tela();
    for &c in texto {
        match c {
            0 => break,
            8 => {
                if t.x > 0 { t.x -= 1; } else if t.y > 0 { t.y -= 1; t.x = t.colunas - 1; }
            }
            10 => t.pula_linha(),
            13 => t.x = 0,
            c => {
                if t.x == t.colunas { t.x = 0; t.pula_linha(); }
                let letra = if c >= PRIMEIRO as u16 && c <= ULTIMO as u16 { c as u8 } else { b'?' };
                t.quer[t.y][t.x] = Celula { letra, cor: t.cor, cursor: false };
                t.x += 1;
            }
        }
    }
    t.mostra_texto();
}

// Chamada enquanto o sistema espera: move o relogio e o robozinho
pub fn passa_tempo(st: &SystemTable, ms: usize) {
    let t = tela();
    if !t.ativa { return; }
    let antes = t.ms;
    t.ms = (t.ms + ms) % 4000;
    if antes / 500 != t.ms / 500 { t.desenha_relogio(st); }
    let piscando = t.ms >= 3800;
    if piscando != t.piscando {
        t.piscando = piscando;
        t.desenha_olhos();
    }
}

// Cores de texto da UEFI que o sistema usa
fn cor_rgb(c: u8) -> u32 {
    match c {
        0x0A => 0x4ADE80,
        0x0B => 0x67E8F9,
        0x0E => 0xFACC15,
        _ => CLARO,
    }
}

fn dois_digitos(n: u8) -> [u8; 2] { [b'0' + n / 10 % 10, b'0' + n % 10] }

impl Tela {
    // Le a resolucao e calcula onde fica cada coisa
    fn mede(&mut self) -> bool {
        let info = unsafe { &*(*(*self.gop).mode).info };
        let (larg, alt) = (info.largura as usize, info.altura as usize);
        if larg < 640 || alt < 400 { return false; }
        self.larg = larg;
        self.alt = alt;
        self.escala = (larg / 1280).clamp(1, ESCALA_MAX);
        let e = self.escala;
        // o robozinho so aparece quando sobra espaco ao lado da janela
        self.rtam = if larg / e >= 1000 { 140 * e } else { 0 };
        let lado = if self.rtam > 0 { 220 * e } else { 0 };
        let borda = 32 * e;
        self.colunas = ((larg - lado - 2 * borda - 2 * MARGEM * e) / (LETRA_L * e)).min(MAX_COLUNAS);
        self.linhas = ((alt - BARRA * e - 2 * borda - TITULO * e - 2 * MARGEM * e) / (LETRA_A * e)).min(MAX_LINHAS);
        self.tx = borda + MARGEM * e;
        self.ty = borda + TITULO * e + MARGEM * e;
        let fim_janela = self.tx + self.colunas * LETRA_L * e + MARGEM * e;
        self.rx = fim_janela + (larg - fim_janela).saturating_sub(self.rtam) / 2;
        self.ry = alt - BARRA * e - 2 * borda - 100 * e;
        true
    }

    fn caixa(&self, x: usize, y: usize, l: usize, a: usize, cor: u32) {
        if x >= self.larg || y >= self.alt { return; }
        let (l, a) = (l.min(self.larg - x), a.min(self.alt - y));
        if l == 0 || a == 0 { return; }
        let mut cor = cor;
        unsafe { ((*self.gop).blt)(self.gop, &mut cor, BLT_PREENCHE, 0, 0, x, y, l, a, 0); }
    }

    fn letra(&mut self, x: usize, y: usize, letra: u8, frente: u32, fundo: u32) {
        let e = self.escala;
        let (l, a) = (LETRA_L * e, LETRA_A * e);
        if x + l > self.larg || y + a > self.alt { return; }
        let desenho = &FONTE[(letra.clamp(PRIMEIRO, ULTIMO) - PRIMEIRO) as usize];
        for py in 0..a {
            for px in 0..l {
                let aceso = desenho[py / e] & (0x80 >> (px / e)) != 0;
                self.pixels[py * l + px] = if aceso { frente } else { fundo };
            }
        }
        unsafe { ((*self.gop).blt)(self.gop, self.pixels.as_mut_ptr(), BLT_COPIA, 0, 0, x, y, l, a, 0); }
    }

    fn texto(&mut self, x: usize, y: usize, s: &[u8], frente: u32, fundo: u32) {
        for (i, &c) in s.iter().enumerate() {
            self.letra(x + i * LETRA_L * self.escala, y, c, frente, fundo);
        }
    }

    fn limpa(&mut self) {
        for linha in self.quer.iter_mut() { linha.fill(VAZIA); }
        self.x = 0;
        self.y = 0;
    }

    fn pula_linha(&mut self) {
        if self.y + 1 < self.linhas { self.y += 1; return; }
        self.quer.copy_within(1..self.linhas, 0);
        self.quer[self.linhas - 1].fill(VAZIA);
    }

    // Desenha so as letras que mudaram
    fn mostra_texto(&mut self) {
        let e = self.escala;
        for l in 0..self.linhas {
            for c in 0..self.colunas {
                let mut cel = self.quer[l][c];
                cel.cursor = l == self.y && c == self.x;
                if cel == self.mostra[l][c] { continue; }
                self.mostra[l][c] = cel;
                let (mut frente, mut fundo) = (cor_rgb(cel.cor), FUNDO_JANELA);
                if cel.cursor { (frente, fundo) = (FUNDO_JANELA, CLARO); }
                self.letra(self.tx + c * LETRA_L * e, self.ty + l * LETRA_A * e, cel.letra, frente, fundo);
            }
        }
    }

    // Robozinho Pyxel; `tam` e a largura da cabeca
    fn robo(&self, x: usize, y: usize, tam: usize, cabeca: u32) {
        let m = |v: usize| (v * tam / 140).max(1);
        self.caixa(x + m(60), y - m(50), m(20), m(15), 0xFFCC00);
        self.caixa(x + m(67), y - m(35), m(6), m(35), cabeca);
        self.caixa(x, y, tam, m(100), cabeca);
        self.caixa(x + m(25), y + m(35), m(30), m(30), OLHO);
        self.caixa(x + m(85), y + m(35), m(30), m(30), OLHO);
    }

    fn desenha_olhos(&self) {
        if self.rtam == 0 { return; }
        let m = |v: usize| v * self.rtam / 140;
        for olho in [25, 85] {
            let x = self.rx + m(olho);
            if self.piscando {
                self.caixa(x, self.ry + m(35), m(30), m(30), ESCURO);
                self.caixa(x, self.ry + m(48), m(30), m(4), OLHO);
            } else {
                self.caixa(x, self.ry + m(35), m(30), m(30), OLHO);
            }
        }
    }

    fn desenha_relogio(&mut self, st: &SystemTable) {
        let e = self.escala;
        let mut h = Hora { ano: 0, mes: 0, dia: 0, hora: 0, minuto: 0, segundo: 0, pad1: 0, nano: 0, fuso: 0, verao: 0, pad2: 0 };
        let rs = st.runtime_services as *const RuntimeServices;
        let ok = unsafe { ((*rs).get_time)(&mut h, null_mut()) } == 0;
        let mut data = *b"--/--/----";
        let mut hora = *b"--:--:--";
        if ok {
            data[..2].copy_from_slice(&dois_digitos(h.dia));
            data[3..5].copy_from_slice(&dois_digitos(h.mes));
            data[6..8].copy_from_slice(&dois_digitos((h.ano / 100) as u8));
            data[8..].copy_from_slice(&dois_digitos((h.ano % 100) as u8));
            hora[..2].copy_from_slice(&dois_digitos(h.hora));
            hora[3..5].copy_from_slice(&dois_digitos(h.minuto));
            hora[6..].copy_from_slice(&dois_digitos(h.segundo));
        }
        let y = self.alt - 32 * e;
        self.texto(self.larg - (16 + 8 * LETRA_L) * e, y, &hora, CLARO, FUNDO_BARRA);
        self.texto(self.larg - (32 + 18 * LETRA_L) * e, y, &data, 0x94A3B8, FUNDO_BARRA);
    }

    fn desenha_tudo(&mut self, st: &SystemTable) {
        let e = self.escala;
        // fundo degrade roxo -> azul
        for y in 0..self.alt {
            let g = (y * 255 / self.alt) as u32;
            self.caixa(0, y, self.larg, 1, ((40 + g / 3) << 16) | ((10 + g / 6) << 8) | (90 + g / 2));
        }
        if self.rtam > 0 {
            self.robo(self.rx, self.ry, self.rtam, ESCURO);
            self.piscando = false;
        }
        // janela do terminal
        let (jx, jy) = (self.tx - MARGEM * e, self.ty - (MARGEM + TITULO) * e);
        let jl = self.colunas * LETRA_L * e + 2 * MARGEM * e;
        let ja = self.linhas * LETRA_A * e + (2 * MARGEM + TITULO) * e;
        self.caixa(jx + 6 * e, jy + 6 * e, jl, ja, 0x140A2E);
        self.caixa(jx, jy, jl, ja, FUNDO_JANELA);
        self.caixa(jx, jy, jl, TITULO * e, AZUL);
        self.texto(jx + 12 * e, jy + 8 * e, b"Terminal", CLARO, AZUL);
        // barra de baixo
        let by = self.alt - BARRA * e;
        self.caixa(0, by, self.larg, BARRA * e, FUNDO_BARRA);
        self.robo(16 * e, by + 18 * e, 28 * e, AZUL);
        self.texto(56 * e, by + 16 * e, b"Pyxel OS", CLARO, FUNDO_BARRA);
        self.desenha_relogio(st);
        for linha in self.mostra.iter_mut() { linha.fill(APAGADA); }
        self.mostra_texto();
    }
}
