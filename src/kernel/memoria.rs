// Mapa de memoria que a UEFI entrega na saida.
use core::ptr::addr_of_mut;

pub const TAM: usize = 64 * 1024;
#[repr(C, align(8))]
struct Guarda([u8; TAM]);
static mut GUARDA: Guarda = Guarda([0; TAM]);

pub fn guarda() -> *mut u8 { addr_of_mut!(GUARDA) as *mut u8 }

#[repr(C)]
#[derive(Clone, Copy)]
struct Trecho { tipo: u32, sobra: u32, inicio: u64, virtual_: u64, paginas: u64, atributos: u64 }

const DA_UEFI_CODIGO: u32 = 3;
const DA_UEFI_DADOS: u32 = 4;
const LIVRE: u32 = 7;

pub struct Mapa { pub tam: usize, pub passo: usize }

pub struct Resumo { pub trechos: usize, pub livre: u64, pub da_uefi: u64, pub maior_inicio: u64, pub maior: u64 }

impl Mapa {
    // A UEFI pode usar um passo maior que a nossa estrutura: anda sempre pelo passo dela
    pub fn resumo(&self) -> Resumo {
        let mut r = Resumo { trechos: 0, livre: 0, da_uefi: 0, maior_inicio: 0, maior: 0 };
        if self.passo < core::mem::size_of::<Trecho>() { return r; }
        for i in 0..self.tam / self.passo {
            let t = unsafe { (guarda().add(i * self.passo) as *const Trecho).read_unaligned() };
            let bytes = t.paginas * 4096;
            r.trechos += 1;
            match t.tipo {
                LIVRE => {
                    r.livre += bytes;
                    if bytes > r.maior { r.maior = bytes; r.maior_inicio = t.inicio; }
                }
                DA_UEFI_CODIGO | DA_UEFI_DADOS => r.da_uefi += bytes,
                _ => {}
            }
        }
        r
    }
}
