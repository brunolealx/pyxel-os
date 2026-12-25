// TCP proprio do Pyxel OS: uma conexao por vez, em cima da placa (SNP).
use core::ptr::{addr_of_mut, null_mut};

use crate::{envia, espera, soma16, Snp, SystemTable};

#[derive(Clone, Copy)]
pub struct Rede { pub snp: *mut Snp, pub mac: [u8; 6], pub ip: [u8; 4], pub mascara: [u8; 4], pub gateway: [u8; 4] }

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const PSH: u8 = 0x08;
const ACK: u8 = 0x10;

const CABECALHOS: usize = 14 + 20 + 20;
const PEDACO: usize = 1024;
const GUARDA: usize = 65536;

// Tudo que chegou e ainda nao foi lido (anel). Zerado para nao ocupar o .EFI.
static mut RECEBIDO: [u8; GUARDA] = [0; GUARDA];
fn recebido() -> &'static mut [u8; GUARDA] { unsafe { &mut *addr_of_mut!(RECEBIDO) } }

#[derive(Clone, Copy, PartialEq)]
pub enum Estado { Abrindo, Aberta, Terminou, Caiu }

#[derive(Clone, Copy, PartialEq)]
pub enum Falha { SemMaquina, SemResposta, Recusou }

pub struct Conexao {
    rede: Rede,
    la_mac: [u8; 6], la_ip: [u8; 4], la_porta: u16, porta: u16,
    seq: u32,        // proximo byte que vou mandar
    confirmado: u32, // ate onde o outro lado confirmou
    esperado: u32,   // proximo byte que quero receber
    inicio: usize, guardados: usize,
    pub estado: Estado,
}

fn recebe(snp: *mut Snp, buf: &mut [u8]) -> Option<usize> {
    let mut tam = buf.len();
    let r = unsafe { ((*snp).receive)(snp, null_mut(), &mut tam, buf.as_mut_ptr(), null_mut(), null_mut(), null_mut()) };
    if r == 0 { Some(tam.min(buf.len())) } else { None }
}

fn manda_arp(st: &SystemTable, rede: &Rede, resposta: bool, mac: &[u8; 6], ip: &[u8]) {
    let mut p = [0u8; 60];
    if resposta { p[..6].copy_from_slice(mac); } else { p[..6].fill(0xFF); }
    p[6..12].copy_from_slice(&rede.mac);
    p[12..20].copy_from_slice(&[0x08, 0x06, 0, 1, 0x08, 0x00, 6, 4]);
    p[21] = if resposta { 2 } else { 1 };
    p[22..28].copy_from_slice(&rede.mac);
    p[28..32].copy_from_slice(&rede.ip);
    if resposta { p[32..38].copy_from_slice(mac); }
    p[38..42].copy_from_slice(ip);
    envia(unsafe { &*st.boot_services }, rede.snp, &p);
}

// Pacote ARP: responde quem procura a gente e devolve quem mandou (mac, ip)
fn trata_arp(st: &SystemTable, rede: &Rede, q: &[u8]) -> Option<([u8; 6], [u8; 4])> {
    if q.len() < 42 || q[12..20] != [0x08, 0x06, 0, 1, 0x08, 0x00, 6, 4] { return None; }
    let mut mac = [0u8; 6];
    let mut ip = [0u8; 4];
    mac.copy_from_slice(&q[22..28]);
    ip.copy_from_slice(&q[28..32]);
    if q[21] == 1 && q[38..42] == rede.ip { manda_arp(st, rede, true, &mac, &ip); }
    Some((mac, ip))
}

fn acha_mac(st: &SystemTable, rede: &Rede, ip: &[u8; 4]) -> Option<[u8; 6]> {
    let mut buf = [0u8; 1514];
    for _ in 0..4 {
        manda_arp(st, rede, false, &[0; 6], ip);
        let mut ms = 0;
        while ms < 1000 {
            match recebe(rede.snp, &mut buf) {
                Some(n) => if let Some((mac, de)) = trata_arp(st, rede, &buf[..n]) { if de == *ip { return Some(mac); } },
                None => { espera(st, 1); ms += 1; }
            }
        }
    }
    None
}

// Soma de verificacao do TCP; da zero quando o pacote recebido esta certo
fn soma_tcp(de: &[u8], para: &[u8], seg: &[u8]) -> u16 {
    let mut p = [0u8; 12];
    p[..4].copy_from_slice(de);
    p[4..8].copy_from_slice(para);
    p[9] = 6;
    p[10..12].copy_from_slice(&(seg.len() as u16).to_be_bytes());
    let s = !soma16(&p) as u32 + !soma16(seg) as u32;
    !((s & 0xFFFF) + (s >> 16)) as u16
}

impl Conexao {
    pub fn abre(st: &SystemTable, rede: &Rede, ip: [u8; 4], porta: u16) -> Result<Conexao, Falha> {
        // joga fora o que chegou enquanto ninguem escutava
        let mut buf = [0u8; 1514];
        for _ in 0..256 { if recebe(rede.snp, &mut buf).is_none() { break; } }
        let perto = (0..4).all(|i| ip[i] & rede.mascara[i] == rede.ip[i] & rede.mascara[i]);
        let passo = if perto { ip } else { rede.gateway };
        let la_mac = acha_mac(st, rede, &passo).ok_or(Falha::SemMaquina)?;
        // numero inicial e porta diferentes a cada conexao
        let sorte = unsafe { core::arch::x86_64::_rdtsc() };
        let seq = (sorte >> 6) as u32;
        let mut c = Conexao {
            rede: *rede, la_mac, la_ip: ip, la_porta: porta,
            porta: 49152 + (sorte >> 12) as u16 % 16384,
            seq, confirmado: seq, esperado: 0, inicio: 0, guardados: 0, estado: Estado::Abrindo,
        };
        for _ in 0..4 {
            c.seq = seq;
            c.segmento(st, SYN, &[]);
            c.seq = seq.wrapping_add(1);
            let mut ms = 0;
            while ms < 1500 {
                if !c.escuta(st) { espera(st, 1); ms += 1; }
                match c.estado {
                    Estado::Abrindo => {}
                    Estado::Caiu => return Err(Falha::Recusou),
                    _ => return Ok(c),
                }
            }
        }
        Err(Falha::SemResposta)
    }

    fn janela(&self) -> u16 { (GUARDA - self.guardados).min(8192) as u16 }

    fn segmento(&self, st: &SystemTable, marcas: u8, dados: &[u8]) {
        let mut p = [0u8; CABECALHOS + 4 + PEDACO];
        let opcao = if marcas & SYN != 0 { 4 } else { 0 };
        let fim = CABECALHOS + opcao + dados.len();
        p[..6].copy_from_slice(&self.la_mac);
        p[6..12].copy_from_slice(&self.rede.mac);
        p[12] = 0x08;
        p[14] = 0x45;
        p[16..18].copy_from_slice(&((fim - 14) as u16).to_be_bytes());
        p[20] = 0x40; // nao fragmentar
        p[22] = 64;
        p[23] = 6;
        p[26..30].copy_from_slice(&self.rede.ip);
        p[30..34].copy_from_slice(&self.la_ip);
        let c = soma16(&p[14..34]);
        p[24..26].copy_from_slice(&c.to_be_bytes());
        p[34..36].copy_from_slice(&self.porta.to_be_bytes());
        p[36..38].copy_from_slice(&self.la_porta.to_be_bytes());
        p[38..42].copy_from_slice(&self.seq.to_be_bytes());
        if marcas & ACK != 0 { p[42..46].copy_from_slice(&self.esperado.to_be_bytes()); }
        p[46] = (((20 + opcao) / 4) << 4) as u8;
        p[47] = marcas;
        p[48..50].copy_from_slice(&self.janela().to_be_bytes());
        // tamanho maximo de segmento: 1460
        if opcao != 0 { p[54..58].copy_from_slice(&[2, 4, 0x05, 0xB4]); }
        p[CABECALHOS + opcao..fim].copy_from_slice(dados);
        let c = soma_tcp(&self.rede.ip, &self.la_ip, &p[34..fim]);
        p[50..52].copy_from_slice(&c.to_be_bytes());
        // Ethernet nao aceita quadro menor que 60 bytes
        envia(unsafe { &*st.boot_services }, self.rede.snp, &p[..fim.max(60)]);
    }

    // Trata um pacote da placa. Devolve false se nao havia nenhum.
    pub fn escuta(&mut self, st: &SystemTable) -> bool {
        let mut buf = [0u8; 1514];
        let n = match recebe(self.rede.snp, &mut buf) { Some(n) => n, None => return false };
        let q = &buf[..n];
        if trata_arp(st, &self.rede, q).is_some() { return true; }
        if n < CABECALHOS || q[12] != 0x08 || q[13] != 0 || q[14] >> 4 != 4 || q[23] != 6 { return true; }
        let ihl = (q[14] & 15) as usize * 4;
        let total = u16::from_be_bytes([q[16], q[17]]) as usize;
        if ihl < 20 || total < ihl + 20 || 14 + total > n { return true; }
        // pedaco de pacote dividido: nao tratamos
        if q[20] & 0x3F != 0 || q[21] != 0 { return true; }
        if q[26..30] != self.la_ip || q[30..34] != self.rede.ip { return true; }
        let t = &q[14 + ihl..14 + total];
        if t[..2] != self.la_porta.to_be_bytes() || t[2..4] != self.porta.to_be_bytes() { return true; }
        if soma_tcp(&self.la_ip, &self.rede.ip, t) != 0 { return true; }
        let cab = (t[12] >> 4) as usize * 4;
        if cab < 20 || cab > t.len() { return true; }
        self.trata(st, t[13], u32::from_be_bytes([t[4], t[5], t[6], t[7]]), u32::from_be_bytes([t[8], t[9], t[10], t[11]]), &t[cab..]);
        true
    }

    fn trata(&mut self, st: &SystemTable, marcas: u8, seq: u32, ack: u32, dados: &[u8]) {
        if self.estado == Estado::Abrindo {
            if marcas & ACK == 0 || ack != self.seq { return; }
            if marcas & RST != 0 { self.estado = Estado::Caiu; return; }
            if marcas & SYN == 0 { return; }
            self.confirmado = ack;
            self.esperado = seq.wrapping_add(1);
            self.estado = Estado::Aberta;
            self.segmento(st, ACK, &[]);
            return;
        }
        if marcas & RST != 0 {
            if seq == self.esperado && self.estado == Estado::Aberta { self.estado = Estado::Caiu; }
            return;
        }
        if marcas & ACK != 0 {
            let andou = ack.wrapping_sub(self.confirmado);
            if andou <= self.seq.wrapping_sub(self.confirmado) { self.confirmado = ack; }
        }
        if dados.is_empty() && marcas & (FIN | SYN) == 0 { return; }
        // so aceita em ordem; o resto o outro lado manda de novo
        let velho = self.esperado.wrapping_sub(seq) as usize;
        if self.estado == Estado::Aberta && marcas & SYN == 0 && velho <= dados.len() {
            let novo = &dados[velho..];
            if novo.len() <= GUARDA - self.guardados {
                for &b in novo {
                    recebido()[(self.inicio + self.guardados) % GUARDA] = b;
                    self.guardados += 1;
                }
                self.esperado = self.esperado.wrapping_add(novo.len() as u32);
                if marcas & FIN != 0 {
                    self.esperado = self.esperado.wrapping_add(1);
                    self.estado = Estado::Terminou;
                }
            }
        }
        self.segmento(st, ACK, &[]);
    }

    pub fn manda(&mut self, st: &SystemTable, dados: &[u8]) -> bool {
        for pedaco in dados.chunks(PEDACO) {
            let inicio = self.seq;
            let fim = inicio.wrapping_add(pedaco.len() as u32);
            let mut foi = false;
            for tentativa in 0..6 {
                self.seq = inicio;
                self.segmento(st, ACK | PSH, pedaco);
                self.seq = fim;
                let mut ms = 0;
                while ms < 500 << tentativa.min(3) {
                    if self.confirmado == fim { foi = true; break; }
                    if self.estado == Estado::Caiu { return false; }
                    if !self.escuta(st) { espera(st, 1); ms += 1; }
                }
                if foi { break; }
            }
            if !foi { return false; }
        }
        true
    }

    pub fn le(&mut self, st: &SystemTable) -> Option<u8> {
        if self.guardados == 0 { return None; }
        let cheia = self.janela() < 1460;
        let b = recebido()[self.inicio];
        self.inicio = (self.inicio + 1) % GUARDA;
        self.guardados -= 1;
        // avisa que voltou a caber
        if cheia && self.janela() >= 1460 && self.estado == Estado::Aberta { self.segmento(st, ACK, &[]); }
        Some(b)
    }

    pub fn fecha(self, st: &SystemTable) {
        match self.estado {
            Estado::Terminou => self.segmento(st, FIN | ACK, &[]),
            Estado::Aberta => self.segmento(st, RST | ACK, &[]),
            _ => {}
        }
    }
}

// Desliga a placa do resto da UEFI: os drivers de rede dela tambem leem
// pacotes e roubariam os nossos.
pub fn reserva(st: &SystemTable, imagem: crate::Handle, placa: crate::Handle, guid: &crate::Guid) -> *mut Snp {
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
