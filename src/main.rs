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
struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }

#[repr(C)]
struct BootServices {
    hdr: TableHeader,
    raise_tpl: usize, restore_tpl: usize,
    allocate_pages: usize, free_pages: usize, get_memory_map: usize,
    allocate_pool: usize, free_pool: usize,
    create_event: usize, set_timer: usize, wait_for_event: usize,
    signal_event: usize, close_event: usize, check_event: usize,
    install_protocol: usize, reinstall_protocol: usize, uninstall_protocol: usize,
    handle_protocol: usize, reserved: usize, register_protocol_notify: usize,
    locate_handle: usize, locate_device_path: usize, install_configuration_table: usize,
    load_image: usize, start_image: usize, exit: usize, unload_image: usize,
    exit_boot_services: usize, get_next_monotonic: usize, stall: usize,
    set_watchdog: usize,
    connect_controller: extern "efiapi" fn(Handle, *mut c_void, *mut c_void, u8) -> Status,
    disconnect_controller: usize,
    open_protocol: usize, close_protocol: usize, open_protocol_information: usize,
    protocols_per_handle: usize,
    locate_handle_buffer: extern "efiapi" fn(usize, *const Guid, *mut c_void, *mut usize, *mut *mut Handle) -> Status,
    locate_protocol: extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

#[repr(C)]
struct SystemTable {
    hdr: TableHeader,
    firmware_vendor: *const u16, firmware_revision: u32,
    console_in_handle: Handle, con_in: *mut TextInput,
    console_out_handle: Handle, con_out: *mut TextOutput,
    standard_error_handle: Handle, std_err: *mut TextOutput,
    runtime_services: *mut c_void, boot_services: *mut BootServices,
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
    print_str(st, "        PYXEL OS - v1.4\r\n");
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
        print_str(st, "    rede    - testa a rede\r\n");
        print_str(st, "    tela    - front grafico\r\n");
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
            print_str(st, "  Pyxel: Estamos na v1.4, Bruno.\r\n");
        } else if contem(linha, "tchau") {
            print_str(st, "  Pyxel: Tchau, Bruno! Digita 'sair'\r\n  pra desligar.\r\n");
        } else if contem(linha, "obrigado") || contem(linha, "valeu") {
            print_str(st, "  Pyxel: Imagina, Bruno. Tamo junto.\r\n");
        } else {
            print_str(st, "  Pyxel: Ainda nao entendo isso, Bruno.\r\n  Minha rede ainda nao chegou.\r\n");
        }
        cor(st, BRANCO);
    } else if igual(linha, "tela") {
        tela_grafica(st);
    } else if igual(linha, "rede") {
        // EFI_TCP4_SERVICE_BINDING_PROTOCOL_GUID
        let guid = Guid { a: 0x00720665, b: 0x67EB, c: 0x4a99, d: [0xBA,0xF7,0xD3,0xC3,0x3A,0x1C,0x7C,0xC9] };
        let mut proto: *mut c_void = core::ptr::null_mut();
        let bs = unsafe { &*st.boot_services };
        // Acorda todos os drivers (inclusive o de rede)
        let mut qtd: usize = 0;
        let mut handles: *mut Handle = core::ptr::null_mut();
        (bs.locate_handle_buffer)(0, core::ptr::null(), core::ptr::null_mut(), &mut qtd, &mut handles);
        if !handles.is_null() {
            for i in 0..qtd {
                let h = unsafe { *handles.add(i) };
                (bs.connect_controller)(h, core::ptr::null_mut(), core::ptr::null_mut(), 1);
            }
        }
        let status = (bs.locate_protocol)(&guid, core::ptr::null_mut(), &mut proto);
        // EFI_SIMPLE_NETWORK_PROTOCOL_GUID
        let snp_guid = Guid { a: 0xA19832B9, b: 0xAC25, c: 0x11D3, d: [0x9A,0x2D,0x00,0x90,0x27,0x3F,0xC1,0x4D] };
        let mut snp: *mut c_void = core::ptr::null_mut();
        let snp_status = (bs.locate_protocol)(&snp_guid, core::ptr::null_mut(), &mut snp);
        cor(st, CIANO);
        if status == 0 && !proto.is_null() {
            print_str(st, "  Pyxel: Rede encontrada! Protocolo TCP4\r\n  da UEFI respondeu. Proximo passo:\r\n  conectar e conversar de verdade.\r\n");
        } else if snp_status == 0 && !snp.is_null() {
            rede_dhcp(st, snp as *mut Snp);
        } else {
            print_str(st, "  Pyxel: Sem rede por aqui ainda, Bruno.\r\n  A placa nao respondeu na UEFI.\r\n");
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


// ===== Driver de rede proprio sobre SNP (placa vista pela UEFI) =====
#[repr(C)]
struct SnpMode {
    state: u32, hw_addr_size: u32, media_header_size: u32, max_packet_size: u32,
    nvram_size: u32, nvram_access_size: u32, receive_filter_mask: u32,
    receive_filter_setting: u32, max_mcast_filter_count: u32, mcast_filter_count: u32,
    mcast_filter: [[u8; 32]; 16],
    current_address: [u8; 32], broadcast_address: [u8; 32], permanent_address: [u8; 32],
    if_type: u8, mac_address_changeable: u8, multiple_tx_supported: u8,
    media_present_supported: u8, media_present: u8,
}

#[repr(C)]
struct Snp {
    revision: u64,
    start: extern "efiapi" fn(*mut Snp) -> Status,
    stop: usize,
    initialize: extern "efiapi" fn(*mut Snp, usize, usize) -> Status,
    reset: usize, shutdown: usize,
    receive_filters: extern "efiapi" fn(*mut Snp, u32, u32, u8, usize, *const u8) -> Status,
    station_address: usize, statistics: usize, mcast_ip_to_mac: usize, nvdata: usize,
    get_status: extern "efiapi" fn(*mut Snp, *mut u32, *mut *mut u8) -> Status,
    transmit: extern "efiapi" fn(*mut Snp, usize, usize, *const u8, *const u8, *const u8, *const u16) -> Status,
    receive: extern "efiapi" fn(*mut Snp, *mut usize, *mut usize, *mut u8, *mut u8, *mut u8, *mut u16) -> Status,
    wait_for_packet: usize,
    mode: *mut SnpMode,
}

fn soma16(dados: &[u8]) -> u16 {
    let mut soma: u32 = 0;
    let mut i = 0;
    while i + 1 < dados.len() {
        soma += ((dados[i] as u32) << 8) | dados[i + 1] as u32;
        i += 2;
    }
    if i < dados.len() { soma += (dados[i] as u32) << 8; }
    while soma >> 16 != 0 { soma = (soma & 0xFFFF) + (soma >> 16); }
    !(soma as u16)
}

fn print_num(st: &SystemTable, mut n: u32) {
    if n == 0 { print_str(st, "0"); return; }
    let mut buf = [0u8; 10];
    let mut i = 0;
    while n > 0 { buf[i] = b'0' + (n % 10) as u8; n /= 10; i += 1; }
    while i > 0 { i -= 1; let b = [buf[i] as u16, 0]; print(st, &b); }
}

// DHCP: pede um IP pra rede e mostra o que recebeu
fn rede_dhcp(st: &SystemTable, snp: *mut Snp) {
    let s = unsafe { &mut *snp };
    let _ = (s.start)(snp);
    let _ = (s.initialize)(snp, 0, 0);
    let _ = (s.receive_filters)(snp, 0x01 | 0x04 | 0x08, 0, 0, 0, core::ptr::null());
    let mac = unsafe { (*s.mode).current_address };
    cor(st, CIANO);
    print_str(st, "  Pyxel: Placa ");
    for i in 0..6 {
        let hex = b"0123456789ABCDEF";
        let b = [hex[(mac[i] >> 4) as usize] as u16, hex[(mac[i] & 15) as usize] as u16, 0];
        print(st, &b);
        if i < 5 { print_str(st, ":"); }
    }
    print_str(st, "\r\n  Pedindo IP pra rede (DHCP)...\r\n");

    // Pacote: Ethernet(14) + IP(20) + UDP(8) + DHCP(240)
    let mut pkt = [0u8; 282];
    for i in 0..6 { pkt[i] = 0xFF; pkt[6 + i] = mac[i]; }
    pkt[12] = 0x08; pkt[13] = 0x00;
    let ip = 14;
    pkt[ip] = 0x45; pkt[ip + 2] = 0; pkt[ip + 2] = 278u16.to_be_bytes()[0]; pkt[ip + 3] = 278u16.to_be_bytes()[1];
    pkt[ip + 8] = 64; pkt[ip + 9] = 17;
    for i in 0..4 { pkt[ip + 16 + i] = 0xFF; }
    let c = soma16(&pkt[ip..ip + 20]);
    pkt[ip + 10] = (c >> 8) as u8; pkt[ip + 11] = c as u8;
    let udp = ip + 20;
    pkt[udp] = 0; pkt[udp + 1] = 68; pkt[udp + 2] = 0; pkt[udp + 3] = 67;
    pkt[udp + 4] = 1; pkt[udp + 5] = 2;
    let d = udp + 8;
    pkt[d] = 1; pkt[d + 1] = 1; pkt[d + 2] = 6;
    pkt[d + 4] = 0x12; pkt[d + 5] = 0x34; pkt[d + 6] = 0x56; pkt[d + 7] = 0x78;
    pkt[d + 10] = 0x80;
    for i in 0..6 { pkt[d + 28 + i] = mac[i]; }
    pkt[d + 236] = 0x63; pkt[d + 237] = 0x82; pkt[d + 238] = 0x53; pkt[d + 239] = 0x63;
    // opcao 53 = discover, opcao 55 = parametros, fim
    let mut opcoes = [53u8, 1, 1, 55, 4, 1, 3, 6, 15, 255];
    let mut pkt2 = [0u8; 292];
    pkt2[..282].copy_from_slice(&pkt);
    pkt2[282..292].copy_from_slice(&opcoes);
    let _ = &mut opcoes;
    let proto: u16 = 0x0008;
    let destino = [0xFFu8; 32];
    let mut origem = [0u8; 32];
    origem[..6].copy_from_slice(&mac[..6]);
    let status = (s.transmit)(snp, 14, 292, pkt2.as_ptr(), origem.as_ptr(), destino.as_ptr(), &proto);
    if status != 0 {
        print_str(st, "  Pyxel: Nao consegui enviar o pedido.\r\n");
        cor(st, BRANCO);
        return;
    }
    let mut lixo: *mut u8 = core::ptr::null_mut();
    let mut irq: u32 = 0;
    for _ in 0..1000 { let _ = (s.get_status)(snp, &mut irq, &mut lixo); }
    // Espera a resposta
    let mut buf = [0u8; 1514];
    let mut recebidos: u32 = 0;
    for rodada in 0..5_000_000u32 {
        if rodada > 0 && rodada % 1_000_000 == 0 {
            let _ = (s.transmit)(snp, 14, 292, pkt2.as_ptr(), origem.as_ptr(), destino.as_ptr(), &proto);
        }
        let mut tam: usize = 1514;
        let mut cab: usize = 0;
        let r = (s.receive)(snp, &mut cab, &mut tam, buf.as_mut_ptr(),
            core::ptr::null_mut(), core::ptr::null_mut(), core::ptr::null_mut());
        if r == 0 { recebidos += 1; }
        if r == 0 && tam > 14 + 20 + 8 + 20 {
            let ihl = ((buf[14] & 0x0F) as usize) * 4;
            let udp_r = 14 + ihl;
            if buf[udp_r + 2] == 0 && buf[udp_r + 3] == 68 {
                let dhcp = udp_r + 8;
                if buf[dhcp] == 2 {
                    print_str(st, "  Pyxel: IP recebido: ");
                    for i in 0..4 {
                        print_num(st, buf[dhcp + 16 + i] as u32);
                        if i < 3 { print_str(st, "."); }
                    }
                    print_str(st, "\r\n  Estamos na rede, Bruno!\r\n");
                    cor(st, BRANCO);
                    return;
                }
            }
        }
    }
    print_str(st, "  Pyxel: Ninguem respondeu o DHCP ainda.\r\n  Pacotes vistos: ");
    print_num(st, recebidos);
    print_str(st, "\r\n");
    cor(st, BRANCO);
}


// ===== Front grafico (GOP): desktop do Pyxel OS =====
#[repr(C)]
struct GopModeInfo { version: u32, largura: u32, altura: u32, formato: u32, mascara: [u32; 4], pixels_por_linha: u32 }
#[repr(C)]
struct GopMode { max_modo: u32, modo: u32, info: *mut GopModeInfo, base: u64, tamanho: usize }
#[repr(C)]
struct Gop {
    query: usize, set_mode: usize,
    blt: extern "efiapi" fn(*mut Gop, *mut u32, u32, usize, usize, usize, usize, usize, usize, usize) -> Status,
    mode: *mut GopMode,
}

fn tela_grafica(st: &SystemTable) {
    // EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID
    let guid = Guid { a: 0x9042A9DE, b: 0x23DC, c: 0x4A38, d: [0x96,0xFB,0x7A,0xDE,0xD0,0x80,0x51,0x6A] };
    let mut proto: *mut c_void = core::ptr::null_mut();
    let bs = unsafe { &*st.boot_services };
    if (bs.locate_protocol)(&guid, core::ptr::null_mut(), &mut proto) != 0 || proto.is_null() {
        print_str(st, "  Pyxel: Sem tela grafica aqui.\r\n");
        return;
    }
    let gop = proto as *mut Gop;
    let (larg, alt, ppl, base) = unsafe {
        let m = &*(*gop).mode;
        let i = &*m.info;
        (i.largura as usize, i.altura as usize, i.pixels_por_linha as usize, m.base as *mut u32)
    };
    let px = |x: usize, y: usize, cor: u32| {
        if x < larg && y < alt { unsafe { *base.add(y * ppl + x) = cor; } }
    };
    // fundo degrade roxo -> azul
    for y in 0..alt {
        let t = (y * 255 / alt.max(1)) as u32;
        let cor = ((40 + t / 3) << 16) | ((10 + t / 6) << 8) | (90 + t / 2);
        for x in 0..larg { px(x, y, cor); }
    }
    // janela central branca arredondada (simples)
    let (jx, jy, jw, jh) = (larg / 4, alt / 4, larg / 2, alt / 2);
    for y in jy..jy + jh { for x in jx..jx + jw { px(x, y, 0x00F5F7FA); } }
    for y in jy..jy + 36 { for x in jx..jx + jw { px(x, y, 0x002563EB); } }
    // robozinho Pyxel: cabeca, olhos, antena
    let (cx, cy) = (larg / 2, alt / 2);
    for y in cy - 60..cy + 40 { for x in cx - 70..cx + 70 { px(x, y, 0x001E293B); } }
    for y in cy - 25..cy + 5 { for x in cx - 45..cx - 15 { px(x, y, 0x0000E5FF); } }
    for y in cy - 25..cy + 5 { for x in cx + 15..cx + 45 { px(x, y, 0x0000E5FF); } }
    for y in cy - 95..cy - 60 { for x in cx - 3..cx + 3 { px(x, y, 0x001E293B); } }
    for y in cy - 110..cy - 95 { for x in cx - 10..cx + 10 { px(x, y, 0x00FFCC00); } }
    // barra inferior
    for y in alt - 48..alt { for x in 0..larg { px(x, y, 0x00111827); } }
    for y in alt - 38..alt - 10 { for x in 16..44 { px(x, y, 0x002563EB); } }
    print_str(st, "\r\n  Pyxel OS grafico. Aperta Enter pra voltar.\r\n");
    // espera Enter
    let entrada = unsafe { &mut *st.con_in };
    loop {
        let mut tecla = InputKey { scan_code: 0, unicode_char: 0 };
        if (entrada.read_key_stroke)(st.con_in, &mut tecla) == 0 && tecla.unicode_char == 13 { break; }
    }
    (unsafe { &mut *st.con_out }.clear_screen)(st.con_out);
    banner(st);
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
