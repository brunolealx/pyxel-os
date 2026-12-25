// Le arquivos pequenos do disco de onde o Pyxel OS abriu (o pendrive).
use core::ffi::c_void;
use core::ptr::null_mut;

use crate::{Guid, Handle, Status, SystemTable};

#[repr(C)]
struct ImagemCarregada { revisao: u32, pai: Handle, sistema: *mut c_void, disco: Handle }

#[repr(C)]
struct Disco { revisao: u64, abre_raiz: extern "efiapi" fn(*mut Disco, *mut *mut Arquivo) -> Status }

#[repr(C)]
struct Arquivo {
    revisao: u64,
    abre: extern "efiapi" fn(*mut Arquivo, *mut *mut Arquivo, *const u16, u64, u64) -> Status,
    fecha: extern "efiapi" fn(*mut Arquivo) -> Status,
    apaga: usize,
    le: extern "efiapi" fn(*mut Arquivo, *mut usize, *mut u8) -> Status,
}

const SO_LEITURA: u64 = 1;

fn protocolo(st: &SystemTable, imagem: Handle, de: Handle, guid: &Guid) -> *mut c_void {
    let mut p = null_mut();
    let bs = unsafe { &*st.boot_services };
    if (bs.open_protocol)(de, guid, &mut p, imagem, null_mut(), 0x02) != 0 { return null_mut(); }
    p
}

// Devolve quantos bytes leu; None se o arquivo nao existe
pub fn le(st: &SystemTable, imagem: Handle, caminho: &str, para: &mut [u8]) -> Option<usize> {
    // EFI_LOADED_IMAGE_PROTOCOL_GUID e EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID
    let g_imagem = Guid { a: 0x5B1B31A1, b: 0x9562, c: 0x11D2, d: [0x8E,0x3F,0x00,0xA0,0xC9,0x69,0x72,0x3B] };
    let g_disco = Guid { a: 0x964E5B22, b: 0x6459, c: 0x11D2, d: [0x8E,0x39,0x00,0xA0,0xC9,0x69,0x72,0x3B] };
    let img = protocolo(st, imagem, imagem, &g_imagem) as *mut ImagemCarregada;
    if img.is_null() { return None; }
    let disco = protocolo(st, imagem, unsafe { (*img).disco }, &g_disco) as *mut Disco;
    if disco.is_null() { return None; }
    let mut nome = [0u16; 64];
    for (i, b) in caminho.bytes().take(63).enumerate() { nome[i] = b as u16; }
    unsafe {
        let mut raiz: *mut Arquivo = null_mut();
        if ((*disco).abre_raiz)(disco, &mut raiz) != 0 || raiz.is_null() { return None; }
        let mut arq: *mut Arquivo = null_mut();
        let achou = ((*raiz).abre)(raiz, &mut arq, nome.as_ptr(), SO_LEITURA, 0) == 0 && !arq.is_null();
        let mut tam = para.len();
        let leu = achou && ((*arq).le)(arq, &mut tam, para.as_mut_ptr()) == 0;
        if achou { ((*arq).fecha)(arq); }
        ((*raiz).fecha)(raiz);
        if leu { Some(tam) } else { None }
    }
}
