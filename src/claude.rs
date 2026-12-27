// Comando `claude`: manda a pergunta para a ponte (programa que roda num PC com
// o Claude Code) e mostra a resposta conforme ela chega. Protocolo em ponte/README.md.
use crate::tcp::{Conexao, Estado, Falha, Rede};
use crate::{agora, cor, espera, igual, le_arquivo, le_linha, le_tecla, print, print_num, print_str, sha, tamanho};
use crate::{Sistema, AMARELO, BRANCO, CIANO, ESC, LINHA_MAX, VERDE};

const ARQUIVO: &str = "\\EFI\\BOOT\\PONTE.TXT";
const FIM: u8 = 0x04;
const ERRO: u8 = 0x15;
const ESPERA_MAX: u64 = 5 * 60 * 1000;
const RECUO: usize = 2;

struct Ponte { ip: [u8; 4], porta: u16, senha: [u8; 64] }

#[derive(Default)]
pub struct Conversa { rede_uefi: Option<Rede>, comecou: bool }

// ponte.txt: "ip:porta" na primeira linha, senha de 64 letras na segunda
fn le_ponte(texto: &[u8]) -> Option<Ponte> {
    let texto = texto.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(texto);
    let mut linhas = texto.split(|b| *b == b'\n').map(|l| l.trim_ascii()).filter(|l| !l.is_empty());
    let mut endereco = linhas.next()?.split(|b| *b == b':');
    let mut ip = [0u8; 4];
    let mut partes = endereco.next()?.split(|b| *b == b'.');
    for i in ip.iter_mut() { *i = numero(partes.next()?)?.try_into().ok()?; }
    let porta = numero(endereco.next()?)?.try_into().ok()?;
    let mut senha = [0u8; 64];
    let s = linhas.next()?;
    if s.len() != 64 || partes.next().is_some() { return None; }
    senha.copy_from_slice(s);
    Some(Ponte { ip, porta, senha })
}

fn numero(s: &[u8]) -> Option<u32> {
    if s.is_empty() || s.len() > 5 || !s.iter().all(u8::is_ascii_digit) { return None; }
    Some(s.iter().fold(0, |n, b| n * 10 + (b - b'0') as u32))
}

fn aviso(st: &Sistema, texto: &str) {
    cor(st, AMARELO);
    print_str(st, texto);
    cor(st, BRANCO);
}

// Escreve quebrando a linha entre palavras e parando a cada tela cheia,
// porque o terminal nao rola para tras.
struct Escritor { largura: usize, altura: usize, col: usize, linhas: usize, palavra: [u8; 160], n: usize, cor: usize }

impl Escritor {
    fn novo(st: &Sistema) -> Escritor {
        let (colunas, linhas) = tamanho(st);
        Escritor { largura: colunas - 1, altura: linhas - 2, col: 0, linhas: 0, palavra: [0; 160], n: 0, cor: CIANO }
    }

    fn escreve(&mut self, st: &Sistema, con: &mut Conexao, b: u8) -> bool {
        match b {
            b'\n' => { self.solta(st, con) && self.pula(st, con) }
            b' ' => {
                if !self.solta(st, con) { return false; }
                if self.col > 0 && self.col < self.largura { print_str(st, " "); self.col += 1; }
                else if self.col == 0 { self.recua(st); print_str(st, " "); self.col += 1; }
                true
            }
            32..=126 => {
                // palavra maior que a linha: corta
                if self.n == self.palavra.len() || self.n + RECUO >= self.largura { if !self.solta(st, con) { return false; } }
                self.palavra[self.n] = b;
                self.n += 1;
                true
            }
            _ => true,
        }
    }

    fn recua(&mut self, st: &Sistema) {
        for _ in 0..RECUO { print_str(st, " "); }
        self.col = RECUO;
    }

    // Mostra a palavra que estava juntando
    fn solta(&mut self, st: &Sistema, con: &mut Conexao) -> bool {
        if self.n == 0 { return true; }
        if self.col + self.n > self.largura && self.col > RECUO && !self.pula(st, con) { return false; }
        if self.col == 0 { self.recua(st); }
        let mut buf = [0u16; 161];
        for i in 0..self.n { buf[i] = self.palavra[i] as u16; }
        print(st, &buf);
        self.col += self.n;
        self.n = 0;
        true
    }

    // Devolve false se a pessoa apertou Esc na pausa
    fn pula(&mut self, st: &Sistema, con: &mut Conexao) -> bool {
        print_str(st, "\r\n");
        self.col = 0;
        self.linhas += 1;
        if self.linhas < self.altura { return true; }
        self.linhas = 0;
        aviso(st, "  -- Enter mostra mais, Esc para --");
        let segue = loop {
            match le_tecla(st) {
                Some(ESC) => break false,
                Some(13) | Some(32) => break true,
                _ => {}
            }
            // continua recebendo enquanto a pessoa le
            if !con.escuta(st) { espera(st, 5); }
        };
        apaga_linha(st);
        cor(st, self.cor);
        segue
    }
}

fn apaga_linha(st: &Sistema) {
    print_str(st, "\r                                                \r");
}

// Proximo byte da ponte; None se cancelou, caiu ou demorou demais
fn proximo(st: &Sistema, con: &mut Conexao, cancelou: &mut bool) -> Option<u8> {
    let fim = agora(st) + ESPERA_MAX;
    loop {
        if let Some(b) = con.le(st) { return Some(b); }
        if con.estado != Estado::Aberta || agora(st) > fim { return None; }
        let chegou = con.escuta(st);
        if le_tecla(st) == Some(ESC) { *cancelou = true; return None; }
        if !chegou { espera(st, 2); }
    }
}

fn hex(b: u8) -> [u8; 2] {
    let d = b"0123456789abcdef";
    [d[(b >> 4) as usize], d[(b & 15) as usize]]
}

// Uma pergunta e a resposta inteira
fn pergunta(st: &Sistema, conversa: &mut Conversa, texto: &[u8]) {
    let mut buf = [0u8; 256];
    let ponte = match le_arquivo(st, ARQUIVO, &mut buf) {
        None => {
            aviso(st, "  O Claude roda no kernel do Pyxel. Digite: kernel\r\n  E depois, ja dentro dele: claude\r\n");
            return;
        }
        Some(n) => match le_ponte(&buf[..n]) {
            Some(p) => p,
            None => { aviso(st, "  Nao entendi o arquivo EFI\\boot\\ponte.txt.\r\n  Feche e abra o Pyxel.exe de novo.\r\n"); return; }
        },
    };
    let kernel = matches!(st, Sistema::Kernel);
    let _uso = kernel.then(crate::kernel::rede::uso_antigo);
    let mut rede = if kernel { crate::kernel::tomadas::rede() } else { conversa.rede_uefi };
    if rede.is_none() {
        cor(st, CIANO);
        print_str(st, "  Ligando a rede...\r\n");
        cor(st, BRANCO);
        rede = crate::liga_rede(st, false);
        if !kernel { conversa.rede_uefi = rede; }
    }
    let Some(rede) = rede else { return };

    let mut con = match Conexao::abre(st, &rede, ponte.ip, ponte.porta) {
        Ok(c) => c,
        Err(f) => {
            // a rede pode ter mudado: pede outro IP na proxima vez
            if kernel { crate::kernel::tomadas::esquece(); } else { conversa.rede_uefi = None; }
            cor(st, AMARELO);
            print_str(st, "  Nao achei a ponte em ");
            for i in 0..4 { print_num(st, ponte.ip[i] as u32); print_str(st, if i < 3 { "." } else { ".\r\n" }); }
            print_str(st, match f {
                Falha::SemMaquina => "  Esse PC nao respondeu na rede. Ele esta ligado?\r\n",
                Falha::SemResposta => "  O PC existe, mas nao atendeu. Veja o firewall dele.\r\n",
                Falha::Recusou => "  O Ponte.exe fechou. Feche e abra o Pyxel.exe de novo.\r\n",
            });
            cor(st, BRANCO);
            return;
        }
    };
    print_str(st, "  Claude pensando... (Esc cancela)");
    let r = conversa_ponte(st, &mut con, conversa, &ponte, texto);
    con.fecha(st);
    match r {
        Fim::Certo => conversa.comecou = true,
        Fim::Erro => {}
        Fim::Cancelou => { conversa.comecou = true; aviso(st, "\r\n  Cancelado.\r\n"); }
        Fim::Caiu => aviso(st, "\r\n  A conexao com a ponte caiu. Tente de novo.\r\n"),
    }
    cor(st, BRANCO);
}

enum Fim { Certo, Erro, Cancelou, Caiu }

fn conversa_ponte(st: &Sistema, con: &mut Conexao, conversa: &Conversa, ponte: &Ponte, texto: &[u8]) -> Fim {
    let mut cancelou = false;
    let parou = |cancelou: bool| if cancelou { Fim::Cancelou } else { Fim::Caiu };

    // a ponte abre com "PYXEL1 " + um numero sorteado de 32 letras
    let mut ola = [0u8; 40];
    for b in ola.iter_mut() {
        match proximo(st, con, &mut cancelou) { Some(x) => *b = x, None => return parou(cancelou) }
    }
    if &ola[..7] != b"PYXEL1 " { return Fim::Caiu; }

    let modo: &[u8] = if conversa.comecou { b"C" } else { b"N" };
    let prova = sha::hmac(&ponte.senha, &[&ola[7..39], modo, texto]);
    let mut cab = [b' '; 72];
    cab[0] = modo[0];
    let mut n = texto.len();
    for i in (2..6).rev() { cab[i] = b'0' + (n % 10) as u8; n /= 10; }
    for (i, b) in prova.iter().enumerate() { cab[7 + i * 2..9 + i * 2].copy_from_slice(&hex(*b)); }
    cab[71] = b'\n';
    if !con.manda(st, &cab) || !con.manda(st, texto) { return Fim::Caiu; }

    let mut e = Escritor::novo(st);
    let mut primeiro = true;
    let mut fim = Fim::Certo;
    loop {
        let b = match proximo(st, con, &mut cancelou) { Some(b) => b, None => return parou(cancelou) };
        if primeiro { apaga_linha(st); cor(st, e.cor); primeiro = false; }
        let segue = match b {
            FIM => break,
            ERRO => {
                fim = Fim::Erro;
                // o aviso comeca em linha propria
                let segue = (e.col == 0 && e.n == 0) || e.escreve(st, con, b'\n');
                e.cor = AMARELO;
                cor(st, e.cor);
                segue
            }
            b => e.escreve(st, con, b),
        };
        if !segue { return Fim::Cancelou; }
    }
    e.solta(st, con);
    if e.col > 0 { print_str(st, "\r\n"); }
    fim
}

/// Se o Pyxel.exe deixou a ponte aberta
pub fn tem_ponte(st: &Sistema) -> bool { le_arquivo(st, ARQUIVO, &mut [0; 256]).is_some() }

// `texto` vazio abre a conversa; com texto, faz uma pergunta so
pub fn comando(st: &Sistema, conversa: &mut Conversa, texto: &[u8]) {
    if !texto.is_empty() { pergunta(st, conversa, texto); return; }
    cor(st, CIANO);
    print_str(st, "  Conversa com o Claude. Escreva e tecle Enter.\r\n");
    print_str(st, "  novo = comeca outra conversa, sair = volta\r\n\r\n");
    let mut linha = [0u8; LINHA_MAX];
    loop {
        cor(st, VERDE);
        print_str(st, "  voce> ");
        cor(st, BRANCO);
        let n = match le_linha(st, &mut linha) { Some(n) => n, None => { print_str(st, "\r\n"); return; } };
        let l = linha[..n].trim_ascii();
        if igual(l, "sair") { return; }
        if igual(l, "novo") {
            conversa.comecou = false;
            aviso(st, "  Conversa nova.\r\n");
        } else if !l.is_empty() {
            pergunta(st, conversa, l);
        }
        print_str(st, "\r\n");
    }
}
