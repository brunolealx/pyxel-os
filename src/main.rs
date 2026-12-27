// Pyxel OS - kernel em Rust, sem biblioteca (no_std), direto na UEFI
#![no_std]
#![no_main]

extern crate alloc;

use core::ffi::c_void;
use core::panic::PanicInfo;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

mod arquivo;
mod claude;
mod fonte;
mod kernel;
mod sha;
mod tcp;
mod tela;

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
    allocate_pages: usize, free_pages: usize,
    get_memory_map: extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status,
    allocate_pool: usize, free_pool: usize,
    create_event: usize, set_timer: usize, wait_for_event: usize,
    signal_event: usize, close_event: usize, check_event: usize,
    install_protocol: usize, reinstall_protocol: usize, uninstall_protocol: usize,
    handle_protocol: usize, reserved: usize, register_protocol_notify: usize,
    locate_handle: usize, locate_device_path: usize, install_configuration_table: usize,
    load_image: usize, start_image: usize, exit: usize, unload_image: usize,
    exit_boot_services: extern "efiapi" fn(Handle, usize) -> Status,
    get_next_monotonic: usize,
    stall: extern "efiapi" fn(usize) -> Status,
    set_watchdog: extern "efiapi" fn(usize, u64, usize, *const u16) -> Status,
    connect_controller: extern "efiapi" fn(Handle, *mut c_void, *mut c_void, u8) -> Status,
    disconnect_controller: usize,
    open_protocol: extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void, Handle, Handle, u32) -> Status,
    close_protocol: usize, open_protocol_information: usize,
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

const ESC: u16 = 27;
const LINHA_MAX: usize = 512;

// Quem atende o resto do sistema: a UEFI, ou o kernel depois que assume
#[derive(Clone, Copy)]
enum Sistema { Uefi(&'static SystemTable, Handle), Kernel }

fn cor(st: &Sistema, c: usize) {
    let Sistema::Uefi(st, _) = st else { return kernel::muda_cor(c) };
    if tela::ativa() { tela::muda_cor(c); return; }
    unsafe { ((*st.con_out).set_attribute)(st.con_out, c); }
}

fn print(st: &Sistema, s: &[u16]) {
    let Sistema::Uefi(st, _) = st else {
        for &c in s.iter().take_while(|&&c| c != 0) { escreve!("{}", c as u8 as char); }
        return;
    };
    if tela::ativa() { tela::escreve(s); return; }
    unsafe { ((*st.con_out).output_string)(st.con_out, s.as_ptr()); }
}

fn limpa_tela(st: &Sistema) {
    let Sistema::Uefi(st, _) = st else { return kernel::limpa() };
    if tela::ativa() { tela::limpa(); return; }
    unsafe { ((*st.con_out).clear_screen)(st.con_out); }
}

// (colunas, linhas) de texto
fn tamanho(st: &Sistema) -> (usize, usize) {
    match st { Sistema::Uefi(..) => tela::tamanho(), Sistema::Kernel => kernel::tamanho() }
}

// Le um arquivo pequeno do disco do sistema. Devolve quantos bytes leu; None se ele nao existe.
fn le_arquivo(st: &Sistema, caminho: &str, para: &mut [u8]) -> Option<usize> {
    match st { Sistema::Uefi(st, imagem) => arquivo::le(st, *imagem, caminho, para), Sistema::Kernel => kernel::le_arquivo(caminho, para) }
}

// Espera sem deixar o relogio da tela parar
fn espera(st: &Sistema, ms: usize) {
    let Sistema::Uefi(st, _) = st else { return kernel::espera(ms) };
    unsafe { ((*st.boot_services).stall)(ms * 1000); }
    tela::passa_tempo(st, ms);
}

// Milissegundos que passaram, para os prazos. Contar esperas nao serve: em uma rede movimentada sempre ha um pacote
// para ler, e nunca se espera.
fn agora(st: &Sistema) -> u64 {
    if let Sistema::Kernel = st { return kernel::agora(); }
    static CICLOS_POR_MS: AtomicU64 = AtomicU64::new(0);
    let ciclos = || unsafe { core::arch::x86_64::_rdtsc() };
    if CICLOS_POR_MS.load(Relaxed) == 0 {
        let inicio = ciclos();
        espera(st, 20);
        CICLOS_POR_MS.store((ciclos().wrapping_sub(inicio) / 20).max(1), Relaxed);
    }
    ciclos() / CICLOS_POR_MS.load(Relaxed)
}

fn print_str(st: &Sistema, s: &str) {
    for parte in s.as_bytes().chunks(159) {
        let mut buf = [0u16; 160];
        for (i, b) in parte.iter().enumerate() { buf[i] = *b as u16; }
        print(st, &buf);
    }
}

fn igual(a: &[u8], b: &str) -> bool {
    a.len() == b.len() && a.iter().zip(b.bytes()).all(|(x, y)| *x == y)
}

fn contem(linha: &[u8], trecho: &str) -> bool {
    let t = trecho.as_bytes();
    linha.windows(t.len()).any(|j| j == t)
}

fn banner(st: &Sistema) {
    cor(st, VERDE);
    print_str(st, "\r\n  ================================\r\n");
    cor(st, BRANCO);
    print_str(st, "        PYXEL OS - v1.42\r\n");
    cor(st, CIANO);
    print_str(st, "   o sistema operacional do Bruno\r\n");
    cor(st, VERDE);
    print_str(st, "  ================================\r\n\r\n");
    cor(st, BRANCO);
    print_str(st, match st {
        Sistema::Uefi(..) => "  Digite 'kernel' para ligar o kernel do Pyxel\r\n\r\n",
        Sistema::Kernel => "  Aperte Enter para ver as opcoes\r\n\r\n",
    });
}

fn prompt(st: &Sistema) {
    cor(st, VERDE);
    print_str(st, "  pyxel> ");
    cor(st, BRANCO);
}

// Retorna true se deve sair
fn comando(st: &Sistema, conversa: &mut claude::Conversa, linha: &[u8]) -> bool {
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
        print_str(st, "    claude  - conversa com o Claude\r\n");
        print_str(st, "    rede    - testa a rede\r\n");
        print_str(st, "    tela    - troca entre janela e texto puro\r\n");
        print_str(st, "    kernel  - passa o comando para o kernel\r\n");
    } else if igual(linha, "sobre") {
        cor(st, CIANO);
        print_str(st, "  Pyxel OS v1.42 - feito do zero pelo Bruno\r\n");
        print_str(st, "  em Rust, sem biblioteca. Nasceu em 25/12/2026.\r\n");
        print_str(st, match st {
            Sistema::Uefi(..) => "  No comando: a UEFI. O kernel do Pyxel abre\r\n  com o comando kernel.\r\n",
            Sistema::Kernel => "  No comando: o kernel do Pyxel, sem a UEFI\r\n  e sem o Linux.\r\n",
        });
        cor(st, BRANCO);
    } else if igual(linha, "limpar") {
        limpa_tela(st);
        banner(st);
    } else if linha.len() > 4 && igual(&linha[..4], "eco ") {
        print_str(st, "  ");
        for b in &linha[4..] { let buf = [*b as u16, 0]; print(st, &buf); }
        print_str(st, "\r\n");
    } else if igual(linha, "claude") || linha.starts_with(b"claude ") {
        claude::comando(st, conversa, linha[6..].trim_ascii());
    } else if igual(linha, "kernel") || linha.starts_with(b"kernel ") {
        kernel::comando(st, linha[6..].trim_ascii());
    } else if contem(linha, "pyxel") || contem(linha, "oi") || contem(linha, "bom dia") || contem(linha, "boa tarde") || contem(linha, "boa noite") {
        cor(st, CIANO);
        if contem(linha, "bom dia") {
            print_str(st, "  Pyxel: Bom dia, Bruno! Bora construir\r\n  o Pyxel OS hoje?\r\n");
        } else if contem(linha, "boa tarde") {
            print_str(st, "  Pyxel: Boa tarde, Bruno!\r\n");
        } else if contem(linha, "boa noite") {
            print_str(st, "  Pyxel: Boa noite, Bruno! Descansa,\r\n  eu guardo o sistema.\r\n");
        } else if contem(linha, "oi") || contem(linha, "ola") {
            print_str(st, "  Pyxel: Oi, Bruno! Eu so sei respostas\r\n  prontas. Para conversar de verdade,\r\n  digite: claude\r\n");
        } else if contem(linha, "quem") {
            print_str(st, "  Pyxel: Sou o Pyxel, o assistente do Bruno,\r\n  agora dentro do Pyxel OS.\r\n");
        } else if contem(linha, "versao") {
            print_str(st, "  Pyxel: Estamos na v1.42, Bruno.\r\n");
        } else if contem(linha, "tchau") {
            print_str(st, "  Pyxel: Tchau, Bruno! Digita 'sair'\r\n  pra desligar.\r\n");
        } else if contem(linha, "obrigado") || contem(linha, "valeu") {
            print_str(st, "  Pyxel: Imagina, Bruno. Tamo junto.\r\n");
        } else {
            print_str(st, "  Pyxel: Isso eu nao sei, Bruno.\r\n  Pergunta pro Claude: digite claude\r\n");
        }
        cor(st, BRANCO);
    } else if igual(linha, "tela") {
        let Sistema::Uefi(uefi, _) = st else {
            print_str(st, "  Pyxel: O texto puro e so na UEFI.\r\n");
            return false;
        };
        if tela::ativa() {
            tela::desliga();
        } else if !tela::liga(uefi) {
            print_str(st, "  Pyxel: Sem tela grafica aqui.\r\n");
            return false;
        }
        limpa_tela(st);
        banner(st);
    } else if igual(linha, "rede") {
        liga_rede(st, true);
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

// Por onde os pacotes entram e saem
#[derive(Clone, Copy)]
enum Placa { Uefi(*mut Snp), Kernel }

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

// Soma de verificacao do TCP e do UDP, que inclui os enderecos; da zero quando o pacote recebido esta certo
fn soma_com_enderecos(qual: u8, de: &[u8], para: &[u8], seg: &[u8]) -> u16 {
    let mut p = [0u8; 12];
    p[..4].copy_from_slice(de);
    p[4..8].copy_from_slice(para);
    p[9] = qual;
    p[10..12].copy_from_slice(&(seg.len() as u16).to_be_bytes());
    let s = !soma16(&p) as u32 + !soma16(seg) as u32;
    !((s & 0xFFFF) + (s >> 16)) as u16
}

fn print_num(st: &Sistema, mut n: u32) {
    if n == 0 { print_str(st, "0"); return; }
    let mut buf = [0u8; 10];
    let mut i = 0;
    while n > 0 { buf[i] = b'0' + (n % 10) as u8; n /= 10; i += 1; }
    while i > 0 { i -= 1; let b = [buf[i] as u16, 0]; print(st, &b); }
}

// Pacote: Ethernet(14) + IP(20) + UDP(8) + DHCP(300, minimo do BOOTP)
const DHCP_TAM: usize = 300;
const PKT_TAM: usize = 14 + 20 + 8 + DHCP_TAM;
const DHCP_XID: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
const DHCP_COOKIE: [u8; 4] = [0x63, 0x82, 0x53, 0x63];
const DHCP_DISCOVER: u8 = 1;
const DHCP_OFFER: u8 = 2;
const DHCP_REQUEST: u8 = 3;
const DHCP_ACK: u8 = 5;
const DHCP_NAK: u8 = 6;

#[derive(Clone, Copy)]
struct Resposta { tipo: u8, ip: [u8; 4], servidor: [u8; 4], mascara: [u8; 4], gateway: [u8; 4], dns: [u8; 4] }

// Monta um DISCOVER, ou um REQUEST quando ja existe uma oferta
fn monta_dhcp(mac: &[u8], oferta: Option<&Resposta>) -> [u8; PKT_TAM] {
    let mut pkt = [0u8; PKT_TAM];
    pkt[..6].fill(0xFF);
    pkt[6..12].copy_from_slice(mac);
    pkt[12] = 0x08; // IPv4 = 0x0800
    let ip = 14;
    pkt[ip] = 0x45;
    pkt[ip + 2..ip + 4].copy_from_slice(&((PKT_TAM - 14) as u16).to_be_bytes());
    pkt[ip + 8] = 64;
    pkt[ip + 9] = 17;
    pkt[ip + 16..ip + 20].fill(0xFF);
    let c = soma16(&pkt[ip..ip + 20]);
    pkt[ip + 10..ip + 12].copy_from_slice(&c.to_be_bytes());
    let udp = ip + 20;
    pkt[udp + 1] = 68;
    pkt[udp + 3] = 67;
    pkt[udp + 4..udp + 6].copy_from_slice(&((8 + DHCP_TAM) as u16).to_be_bytes());
    let d = udp + 8;
    pkt[d] = 1; pkt[d + 1] = 1; pkt[d + 2] = 6;
    pkt[d + 4..d + 8].copy_from_slice(&DHCP_XID);
    pkt[d + 10] = 0x80; // pede resposta em broadcast
    pkt[d + 28..d + 34].copy_from_slice(mac);
    pkt[d + 236..d + 240].copy_from_slice(&DHCP_COOKIE);
    // opcao 53 = tipo, 55 = parametros, 50 = IP pedido, 54 = servidor, 255 = fim
    let o = d + 240;
    let tipo = if oferta.is_some() { DHCP_REQUEST } else { DHCP_DISCOVER };
    pkt[o..o + 8].copy_from_slice(&[53, 1, tipo, 55, 3, 1, 3, 6]);
    let mut fim = o + 8;
    if let Some(r) = oferta {
        pkt[fim] = 50; pkt[fim + 1] = 4;
        pkt[fim + 2..fim + 6].copy_from_slice(&r.ip);
        pkt[fim + 6] = 54; pkt[fim + 7] = 4;
        pkt[fim + 8..fim + 12].copy_from_slice(&r.servidor);
        fim += 12;
    }
    pkt[fim] = 255;
    pkt
}

// Le uma resposta DHCP; None se o pacote nao for pra gente
fn le_dhcp(q: &[u8], mac: &[u8]) -> Option<Resposta> {
    if q.len() < 34 || q[12] != 0x08 || q[13] != 0x00 || q[14] >> 4 != 4 || q[23] != 17 { return None; }
    let udp = 14 + ((q[14] & 0x0F) as usize) * 4;
    let d = udp + 8;
    // So o que o pacote diz que tem: depois dele pode vir enchimento
    let q = q.get(..14 + u16::from_be_bytes([q[16], q[17]]) as usize)?;
    if udp < 34 || q.len() < d || soma16(&q[14..udp]) != 0 { return None; }
    let q = q.get(..udp + u16::from_be_bytes([q[udp + 4], q[udp + 5]]) as usize)?;
    // A soma e opcional: zero quer dizer que nao foi feita
    if q.len() < d || q[udp + 6..d] != [0, 0] && soma_com_enderecos(17, &q[26..30], &q[30..34], &q[udp..]) != 0 { return None; }
    if q.len() < d + 240 || q[udp + 2] != 0 || q[udp + 3] != 68 { return None; }
    if q[d] != 2 || q[d + 4..d + 8] != DHCP_XID || q[d + 28..d + 34] != *mac { return None; }
    if q[d + 236..d + 240] != DHCP_COOKIE { return None; }
    let mut r = Resposta { tipo: 0, ip: [0; 4], servidor: [0; 4], mascara: [0; 4], gateway: [0; 4], dns: [0; 4] };
    r.ip.copy_from_slice(&q[d + 16..d + 20]);
    let mut i = d + 240;
    while i < q.len() && q[i] != 255 {
        if q[i] == 0 { i += 1; continue; }
        if i + 1 >= q.len() { break; }
        let tam = q[i + 1] as usize;
        let v = i + 2;
        if v + tam > q.len() { break; }
        match q[i] {
            53 if tam >= 1 => r.tipo = q[v],
            1 if tam >= 4 => r.mascara.copy_from_slice(&q[v..v + 4]),
            3 if tam >= 4 => r.gateway.copy_from_slice(&q[v..v + 4]),
            6 if tam >= 4 => r.dns.copy_from_slice(&q[v..v + 4]),
            54 if tam >= 4 => r.servidor.copy_from_slice(&q[v..v + 4]),
            _ => {}
        }
        i = v + tam;
    }
    Some(r)
}

fn print_ip(st: &Sistema, nome: &str, ip: &[u8; 4]) {
    print_str(st, nome);
    for i in 0..4 {
        print_num(st, ip[i] as u32);
        if i < 3 { print_str(st, "."); }
    }
    print_str(st, "\r\n");
}

// Envia um pacote. Na UEFI, espera a placa devolver o buffer.
fn envia(st: &Sistema, placa: Placa, pkt: &[u8]) -> bool {
    let snp = match placa { Placa::Uefi(p) => p, Placa::Kernel => return kernel::rede::manda(pkt) };
    let s = unsafe { &*snp };
    // header_size 0: o cabecalho Ethernet ja vai pronto dentro do pacote
    if (s.transmit)(snp, 0, pkt.len(), pkt.as_ptr(), null_mut(), null_mut(), null_mut()) != 0 {
        return false;
    }
    for _ in 0..100 {
        let mut livre: *mut u8 = null_mut();
        let _ = (s.get_status)(snp, null_mut(), &mut livre);
        if !livre.is_null() { break; }
        espera(st, 1);
    }
    true
}

// O proximo pacote que chegou, se houver
fn recebe(placa: Placa, buf: &mut [u8]) -> Option<usize> {
    let snp = match placa { Placa::Uefi(p) => p, Placa::Kernel => return kernel::rede::recebe(buf) };
    let mut tam = buf.len();
    let r = unsafe { ((*snp).receive)(snp, null_mut(), &mut tam, buf.as_mut_ptr(), null_mut(), null_mut(), null_mut()) };
    if r == 0 { Some(tam.min(buf.len())) } else { None }
}

// Envia e espera a resposta DHCP; reenvia a cada 2 segundos, 4 vezes
fn conversa_dhcp(st: &Sistema, placa: Placa, mac: &[u8], oferta: Option<&Resposta>, vistos: &mut u32) -> Option<Resposta> {
    let pkt = monta_dhcp(mac, oferta);
    let mut buf = [0u8; 1514];
    for _ in 0..4 {
        let fim = agora(st) + 2000;
        envia(st, placa, &pkt);
        while agora(st) < fim {
            let Some(tam) = recebe(placa, &mut buf) else { espera(st, 1); continue };
            *vistos += 1;
            if let Some(resp) = le_dhcp(&buf[..tam], mac) {
                let serve = match oferta {
                    None => resp.tipo == DHCP_OFFER,
                    Some(_) => resp.tipo == DHCP_ACK || resp.tipo == DHCP_NAK,
                };
                if serve { return Some(resp); }
            }
        }
    }
    None
}

// Acorda a placa de rede e pega um IP. `detalhes` mostra tudo que recebeu.
fn liga_rede(st: &Sistema, detalhes: bool) -> Option<tcp::Rede> {
    let _uso = matches!(st, Sistema::Kernel).then(kernel::rede::uso_antigo);
    let achada = match st {
        Sistema::Uefi(st, imagem) => acha_placa(st, *imagem),
        Sistema::Kernel => kernel::rede::acorda().map(|mac| (Placa::Kernel, mac)),
    };
    cor(st, CIANO);
    let rede = match achada {
        Some((placa, mac)) => rede_dhcp(st, placa, &mac, detalhes),
        None => { print_str(st, "  Pyxel: Sem rede por aqui ainda, Bruno.\r\n  Nao achei uma placa que eu saiba usar.\r\n"); None }
    };
    cor(st, BRANCO);
    if matches!(st, Sistema::Kernel) { kernel::tomadas::configura(rede); }
    rede
}

// Procura uma placa com cabo ligado; sem nenhuma, fica com a primeira
fn acha_placa(st: &SystemTable, imagem: Handle) -> Option<(Placa, [u8; 6])> {
    const POR_PROTOCOLO: usize = 2;
    let bs = unsafe { &*st.boot_services };
    // Acorda todos os drivers (inclusive o de rede)
    let mut qtd: usize = 0;
    let mut handles: *mut Handle = null_mut();
    (bs.locate_handle_buffer)(0, core::ptr::null(), null_mut(), &mut qtd, &mut handles);
    if !handles.is_null() {
        for i in 0..qtd {
            let h = unsafe { *handles.add(i) };
            (bs.connect_controller)(h, null_mut(), null_mut(), 1);
        }
        tela::redesenha(st);
    }
    // EFI_SIMPLE_NETWORK_PROTOCOL_GUID
    let guid = Guid { a: 0xA19832B9, b: 0xAC25, c: 0x11D3, d: [0x9A,0x2D,0x00,0x90,0x27,0x3F,0xC1,0x4D] };
    let mut qtd: usize = 0;
    let mut placas: *mut Handle = null_mut();
    (bs.locate_handle_buffer)(POR_PROTOCOLO, &guid, null_mut(), &mut qtd, &mut placas);
    let mut primeira = None;
    if placas.is_null() { return None; }
    for i in 0..qtd {
        let snp = reserva(st, imagem, unsafe { *placas.add(i) }, &guid);
        if snp.is_null() { continue; }
        let s = unsafe { &*snp };
        let _ = (s.start)(snp);
        let _ = (s.initialize)(snp, 0, 0);
        let m = unsafe { &*s.mode };
        // unicast + broadcast, so o que a placa suporta
        let _ = (s.receive_filters)(snp, 0x05 & m.receive_filter_mask, 0, 0, 0, core::ptr::null());
        let mut mac = [0; 6];
        mac.copy_from_slice(&m.current_address[..6]);
        let placa = Some((Placa::Uefi(snp), mac));
        if m.media_present_supported == 0 || m.media_present != 0 { return placa; }
        if primeira.is_none() { primeira = placa; }
    }
    primeira
}

// Desliga a placa do resto da UEFI: os drivers de rede dela tambem leem
// pacotes e roubariam os nossos.
fn reserva(st: &SystemTable, imagem: Handle, placa: Handle, guid: &Guid) -> *mut Snp {
    const EXCLUSIVO: u32 = 0x20;
    const SO_PEGA: u32 = 0x02;
    let bs = unsafe { &*st.boot_services };
    let mut p = null_mut();
    if (bs.open_protocol)(placa, guid, &mut p, imagem, null_mut(), EXCLUSIVO) != 0 || p.is_null() {
        p = null_mut();
        (bs.open_protocol)(placa, guid, &mut p, imagem, null_mut(), SO_PEGA);
    }
    p as *mut Snp
}

// DHCP completo: DISCOVER, OFFER, REQUEST, ACK
fn rede_dhcp(st: &Sistema, placa: Placa, mac: &[u8; 6], detalhes: bool) -> Option<tcp::Rede> {
    if detalhes {
        print_str(st, "  Pyxel: Placa ");
        for i in 0..6 {
            let hex = b"0123456789ABCDEF";
            let b = [hex[(mac[i] >> 4) as usize] as u16, hex[(mac[i] & 15) as usize] as u16, 0];
            print(st, &b);
            if i < 5 { print_str(st, ":"); }
        }
        print_str(st, "\r\n  Pedindo IP pra rede (DHCP)...\r\n");
    }

    let mut vistos: u32 = 0;
    let oferta = match conversa_dhcp(st, placa, mac, None, &mut vistos) {
        Some(r) => r,
        None => {
            print_str(st, "  Pyxel: Ninguem respondeu o DHCP ainda.\r\n  Pacotes vistos: ");
            print_num(st, vistos);
            print_str(st, "\r\n");
            return None;
        }
    };
    match conversa_dhcp(st, placa, mac, Some(&oferta), &mut vistos) {
        Some(r) if r.tipo == DHCP_ACK => {
            if detalhes {
                print_ip(st, "  Pyxel: IP recebido: ", &r.ip);
                print_ip(st, "  Mascara: ", &r.mascara);
                print_ip(st, "  Gateway: ", &r.gateway);
                print_ip(st, "  DNS:     ", &r.dns);
                print_str(st, "  Estamos na rede, Bruno!\r\n");
            }
            return Some(tcp::Rede { placa, mac: *mac, ip: r.ip, mascara: r.mascara, gateway: r.gateway, dns: r.dns });
        }
        Some(_) => print_str(st, "  Pyxel: O servidor recusou o IP. Tenta\r\n  de novo.\r\n"),
        None => print_ip(st, "  Pyxel: O servidor nao confirmou o IP ", &oferta.ip),
    }
    None
}

fn le_tecla(st: &Sistema) -> Option<u16> {
    let Sistema::Uefi(st, _) = st else { return kernel::tecla() };
    let mut key = InputKey { scan_code: 0, unicode_char: 0 };
    if unsafe { ((*st.con_in).read_key_stroke)(st.con_in, &mut key) } != 0 { return None; }
    // a tecla Esc chega sem letra, so com o codigo 0x17
    Some(if key.scan_code == 0x17 { ESC } else { key.unicode_char })
}

// Le uma linha do teclado; None se a pessoa apertou Esc
fn le_linha(st: &Sistema, linha: &mut [u8; LINHA_MAX]) -> Option<usize> {
    let mut tam = 0;
    loop {
        match le_tecla(st) {
            None => espera(st, 10),
            Some(ESC) => return None,
            Some(13) => { print_str(st, "\r\n"); return Some(tam); }
            Some(8) => if tam > 0 { tam -= 1; print_str(st, "\x08 \x08"); },
            Some(c) => if (32..127).contains(&c) && tam < LINHA_MAX {
                linha[tam] = c as u8;
                tam += 1;
                print(st, &[c, 0]);
            },
        }
    }
}

// Quem segura a tecla u na abertura fica na UEFI. Uma tecla segurada se repete: basta olhar um instante.
fn quer_uefi(st: &Sistema) -> bool {
    if !(0..10).any(|_| { espera(st, 10); matches!(le_tecla(st), Some(0x75 | 0x55)) }) { return false; }
    // As repeticoes nao podem cair no terminal: espera soltar
    let mut quieto = 0;
    while quieto < 30 {
        espera(st, 10);
        if le_tecla(st).is_some() { quieto = 0; } else { quieto += 1; }
    }
    true
}

#[no_mangle]
pub extern "efiapi" fn efi_main(imagem: Handle, st: *mut SystemTable) -> Status {
    let uefi: &'static SystemTable = unsafe { &*st };
    // A UEFI reinicia o computador 5 minutos depois do boot se ninguem desligar isto
    unsafe { ((*uefi.boot_services).set_watchdog)(0, 0, 0, core::ptr::null()); }
    // Sem tela grafica, o sistema segue em texto puro
    tela::liga(uefi);
    let st = &Sistema::Uefi(uefi, imagem);
    limpa_tela(st);
    // So volta se o kernel nao puder assumir
    if kernel::da_conta() && !quer_uefi(st) { kernel::comando(st, b""); }
    banner(st);
    prompt(st);
    let mut linha = [0u8; LINHA_MAX];
    let mut conversa = claude::Conversa::default();
    while let Some(tam) = le_linha(st, &mut linha) {
        if comando(st, &mut conversa, &linha[..tam]) { break; }
        prompt(st);
    }
    if tela::ativa() {
        tela::desliga();
        limpa_tela(st);
    }
    cor(st, CIANO);
    print_str(st, "\r\n  Tchau, Bruno! Pyxel OS desligando...\r\n");
    0
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    kernel::serial::liga();
    kernel::janela::liberta();
    diz!("\n[panico] {info}\nPyxel parado.");
    kernel::para()
}
