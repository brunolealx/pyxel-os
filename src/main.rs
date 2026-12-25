// Pyxel OS v0.3 - kernel em Rust, sem biblioteca (no_std), direto na UEFI
#![no_std]
#![no_main]

use core::ffi::c_void;
use core::panic::PanicInfo;

type Status = usize;
type Handle = *mut c_void;

#[repr(C)]
struct TableHeader { signature: u64, revision: u32, header_size: u32, crc32: u32, reserved: u32 }

#[repr(C)]
struct TextOutput {
    reset: usize,
    output_string: extern "efiapi" fn(*mut TextOutput, *const u16) -> Status,
    test_string: usize, query_mode: usize, set_mode: usize,
    set_attribute: extern "efiapi" fn(*mut TextOutput, usize) -> Status,
    clear_screen: extern "efiapi" fn(*mut TextOutput) -> Status,
    set_cursor_position: usize, enable_cursor: usize, mode: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InputKey { scan_code: u16, unicode_char: u16 }

#[repr(C)]
struct TextInput {
    reset: usize,
    read_key_stroke: extern "efiapi" fn(*mut TextInput, *mut InputKey) -> Status,
    wait_for_key: usize,
}

#[repr(C)]
struct SystemTable {
    hdr: TableHeader,
    firmware_vendor: *const u16, firmware_revision: u32,
    console_in_handle: Handle, con_in: *mut TextInput,
    console_out_handle: Handle, con_out: *mut TextOutput,
    standard_error_handle: Handle, std_err: *mut TextOutput,
    runtime_services: *mut c_void, boot_services: *mut c_void,
    number_of_table_entries: usize, configuration_table: *mut c_void,
}

// Cores UEFI: fundo preto, texto colorido
const VERDE: usize = 0x0A;
const CIANO: usize = 0x0B;
const BRANCO: usize = 0x0F;
const AMARELO: usize = 0x0E;

fn cor(st: &SystemTable, c: usize) {
    unsafe { ((*st.con_out).set_attribute)(st.con_out, c); }
}

fn print(st: &SystemTable, s: &[u16]) {
    unsafe { ((*st.con_out).output_string)(st.con_out, s.as_ptr()); }
}

fn print_str(st: &SystemTable, s: &str) {
    let mut buf = [0u16; 160];
    for (i, b) in s.bytes().enumerate() {
        if i >= 159 { break; }
        buf[i] = b as u16;
    }
    print(st, &buf);
}

fn igual(a: &[u8], b: &str) -> bool {
    a.len() == b.len() && a.iter().zip(b.bytes()).all(|(x, y)| *x == y)
}

fn contem(linha: &[u8], trecho: &str) -> bool {
    let t = trecho.as_bytes();
    linha.windows(t.len()).any(|j| j == t)
}

fn banner(st: &SystemTable) {
    cor(st, VERDE);
    print_str(st, "\r\n  ================================\r\n");
    cor(st, BRANCO);
    print_str(st, "        PYXEL OS - v0.5\r\n");
    cor(st, CIANO);
    print_str(st, "   o sistema operacional do Bruno\r\n");
    cor(st, VERDE);
    print_str(st, "  ================================\r\n\r\n");
    cor(st, BRANCO);
    print_str(st, "  Digite 'ajuda', ou fale comigo: pyxel oi\r\n\r\n");
}

fn prompt(st: &SystemTable) {
    cor(st, VERDE);
    print_str(st, "  pyxel> ");
    cor(st, BRANCO);
}

// Retorna true se deve sair
fn comando(st: &SystemTable, linha: &[u8]) -> bool {
    if linha.is_empty() { return false; }
    if igual(linha, "ajuda") {
        cor(st, AMARELO);
        print_str(st, "  Comandos do Pyxel OS:\r\n");
        cor(st, BRANCO);
        print_str(st, "    ajuda   - mostra esta lista\r\n");
        print_str(st, "    sobre   - sobre o Pyxel OS\r\n");
        print_str(st, "    limpar  - limpa a tela\r\n");
        print_str(st, "    eco X   - repete o texto X\r\n");
        print_str(st, "    sair    - sai do Pyxel OS\r\n");
        print_str(st, "    pyxel X - fala com o Pyxel\r\n");
    } else if igual(linha, "sobre") {
        cor(st, CIANO);
        print_str(st, "  Pyxel OS v0.3 - feito do zero pelo Bruno\r\n");
        print_str(st, "  Kernel em Rust, sem biblioteca, direto\r\n");
        print_str(st, "  na UEFI. Nasceu em 25/12/2026.\r\n");
        cor(st, BRANCO);
    } else if igual(linha, "limpar") {
        unsafe { ((*st.con_out).clear_screen)(st.con_out); }
        banner(st);
    } else if linha.len() > 4 && igual(&linha[..4], "eco ") {
        print_str(st, "  ");
        for b in &linha[4..] { let buf = [*b as u16, 0]; print(st, &buf); }
        print_str(st, "\r\n");
    } else if contem(linha, "pyxel") || contem(linha, "oi") || contem(linha, "bom dia") || contem(linha, "boa tarde") || contem(linha, "boa noite") {
        cor(st, CIANO);
        if contem(linha, "bom dia") {
            print_str(st, "  Pyxel: Bom dia, Bruno! Bora construir\r\n  o Pyxel OS hoje?\r\n");
        } else if contem(linha, "boa tarde") {
            print_str(st, "  Pyxel: Boa tarde, Bruno!\r\n");
        } else if contem(linha, "boa noite") {
            print_str(st, "  Pyxel: Boa noite, Bruno! Descansa,\r\n  eu guardo o sistema.\r\n");
        } else if contem(linha, "oi") || contem(linha, "ola") {
            print_str(st, "  Pyxel: Oi, Bruno! Ja moro aqui dentro,\r\n  mesmo que por enquanto so com respostas\r\n  prontas. Rede e o proximo passo.\r\n");
        } else if contem(linha, "quem") {
            print_str(st, "  Pyxel: Sou o Pyxel, o assistente do Bruno,\r\n  agora dentro do Pyxel OS.\r\n");
        } else if contem(linha, "versao") {
            print_str(st, "  Pyxel: Estamos na v0.5, Bruno.\r\n");
        } else if contem(linha, "tchau") {
            print_str(st, "  Pyxel: Tchau, Bruno! Digita 'sair'\r\n  pra desligar.\r\n");
        } else if contem(linha, "obrigado") || contem(linha, "valeu") {
            print_str(st, "  Pyxel: Imagina, Bruno. Tamo junto.\r\n");
        } else {
            print_str(st, "  Pyxel: Ainda nao entendo isso, Bruno.\r\n  Minha rede ainda nao chegou.\r\n");
        }
        cor(st, BRANCO);
    } else if igual(linha, "sair") {
        return true;
    } else {
        cor(st, AMARELO);
        print_str(st, "  Comando nao reconhecido. Digite 'ajuda'.\r\n");
        cor(st, BRANCO);
    }
    false
}

#[no_mangle]
pub extern "efiapi" fn efi_main(_image: Handle, st: *mut SystemTable) -> Status {
    let st = unsafe { &*st };
    unsafe { ((*st.con_out).clear_screen)(st.con_out); }
    banner(st);
    prompt(st);
    let mut linha = [0u8; 64];
    let mut tam = 0usize;
    loop {
        let mut key = InputKey { scan_code: 0, unicode_char: 0 };
        let status = unsafe { ((*st.con_in).read_key_stroke)(st.con_in, &mut key) };
        if status != 0 { continue; }
        match key.unicode_char {
            27 => break,
            13 => {
                print_str(st, "\r\n");
                if comando(st, &linha[..tam]) { break; }
                tam = 0;
                prompt(st);
            }
            8 => {
                if tam > 0 {
                    tam -= 1;
                    print_str(st, "\x08 \x08");
                }
            }
            0 => {}
            c => {
                if tam < 63 && c < 128 {
                    linha[tam] = c as u8;
                    tam += 1;
                    let buf = [c, 0];
                    print(st, &buf);
                }
            }
        }
    }
    cor(st, CIANO);
    print_str(st, "\r\n  Tchau, Bruno! Pyxel OS desligando...\r\n");
    0
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { loop {} }
