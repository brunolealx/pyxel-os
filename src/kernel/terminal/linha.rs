// O editor da linha: setas, Home, End, Delete, historia, e Tab para completar. A linha so tem letras ASCII.
use alloc::{format, string::String, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use super::{disco, entre_aspas, interrupcoes, janela, placas, programa, Terminal, SEM_TECLA, COMANDOS, DE_COMANDO, NA_AJUDA};
use crate::kernel::teclado::{APAGA, BAIXO, CIMA, COMECO, CLIQUE, DIREITA, ESQUERDA, FIM, PAGINA_BAIXO, PAGINA_CIMA, RODA_BAIXO, RODA_CIMA};
use crate::kernel::mouse;
use crate::{diz, escreve};

const LINHA_MAX: usize = 512;
const ESC: u8 = 27;
const ESPERA_TECLA: u64 = 20_000;

/// Pela serial, as setas chegam como um Esc e mais umas letras. Um Esc sozinho continua Esc, e a letra que
/// vier logo depois dele fica em `sobra` para a proxima vez.
fn tecla(sobra: &mut Option<u8>) -> u8 {
    let l = sobra.take().unwrap_or_else(interrupcoes::letra);
    if l != ESC { return l; }
    match interrupcoes::letra_em(60) {
        Some(b'[' | b'O') => {}
        outra => { *sobra = outra; return ESC; }
    }
    let mut numero = 0;
    while let Some(l) = interrupcoes::letra_em(60) {
        match l {
            b'0'..=b'9' => numero = (l - b'0').wrapping_add(10u8.wrapping_mul(numero)),
            b';' => numero = 0,
            b'~' => return match numero { 1 | 7 => COMECO, 3 => APAGA, 4 | 8 => FIM, 5 => PAGINA_CIMA, 6 => PAGINA_BAIXO, _ => 0 },
            _ => return match l { b'A' => CIMA, b'B' => BAIXO, b'C' => DIREITA, b'D' => ESQUERDA, b'H' => COMECO, b'F' => FIM, _ => 0 },
        }
    }
    0
}

#[derive(Default)]
struct Linha { texto: String, aqui: usize }

impl Linha {
    fn anda(&mut self, para: usize) {
        if para < self.aqui { escreve!("{}", "\x08".repeat(self.aqui - para)); } else { escreve!("{}", &self.texto[self.aqui..para]); }
        self.aqui = para;
    }

    // Troca um pedaco, e escreve de novo so do pedaco em diante
    fn troca(&mut self, de: usize, ate: usize, por: &str) {
        self.anda(de);
        let antes = self.texto.len();
        self.texto.replace_range(de..ate, por);
        let sobra = antes.saturating_sub(self.texto.len());
        escreve!("{}{}{}", &self.texto[de..], " ".repeat(sobra), "\x08".repeat(sobra));
        self.aqui = self.texto.len();
        self.anda(de + por.len());
    }

    fn tudo(&mut self, por: &str) { self.troca(0, self.texto.len(), por); }
}

impl Terminal {
    fn mostra_pergunta(&self) {
        janela::cor(janela::VERDE);
        escreve!("{}", self.pergunta());
        janela::cor(janela::NORMAL);
    }

    pub(super) fn le_linha(&mut self) -> String {
        self.mostra_pergunta();
        if SEM_TECLA.swap(false, Relaxed) && !interrupcoes::vem_letra(ESPERA_TECLA) {
            diz!("");
            placas(true);
            janela::cor(janela::AMARELO);
            diz!("  Nenhuma tecla em {} segundos. Se o teclado parou de funcionar, tire uma foto desta tela:", ESPERA_TECLA / 1000);
            diz!("  ela diz o que falta para ele funcionar neste computador. Para sair, segure o botao de ligar.");
            self.mostra_pergunta();
        }
        let mut l = Linha::default();
        l.tudo(&core::mem::take(&mut self.sugestao));
        // Onde se esta na historia, e o que estava escrito antes de ir para la
        let (mut qual, mut guardada) = (self.historia.len(), String::new());
        let mut sobra = None;
        loop {
            let t = tecla(&mut sobra);
            match t {
                PAGINA_CIMA => { janela::rola(true); continue; }
                PAGINA_BAIXO => { janela::rola(false); continue; }
                RODA_CIMA | RODA_BAIXO => { janela::rola_pouco(t == RODA_CIMA); continue; }
                CLIQUE => { if self.clicou(&mut l) { diz!(""); return l.texto; } continue; }
                _ => janela::no_fim(),
            }
            let fim = l.texto.len();
            match t {
                b'\r' | b'\n' => { l.anda(fim); diz!(""); return l.texto; }
                8 | 127 => if l.aqui > 0 { l.troca(l.aqui - 1, l.aqui, ""); },
                APAGA => if l.aqui < fim { let a = l.aqui; l.troca(a, a + 1, ""); },
                ESQUERDA => l.anda(l.aqui.saturating_sub(1)),
                DIREITA => l.anda((l.aqui + 1).min(fim)),
                COMECO | 1 => l.anda(0),
                FIM | 5 => l.anda(fim),
                3 if self.guiado => { self.sai = true; diz!(""); return String::new(); }
                // Esc, Ctrl+U e Ctrl+C apagam tudo
                ESC | 21 | 3 => l.tudo(""),
                CIMA | BAIXO => {
                    let para = if t == CIMA { qual.saturating_sub(1) } else { (qual + 1).min(self.historia.len()) };
                    if para == qual { continue; }
                    if qual == self.historia.len() { guardada = l.texto.clone(); }
                    qual = para;
                    let nova = self.historia.get(qual).unwrap_or(&guardada).clone();
                    l.tudo(&nova);
                }
                b'\t' if !self.guiado => self.completa(&mut l),
                32..=126 if fim < LINHA_MAX => {
                    let mut b = [0];
                    l.troca(l.aqui, l.aqui, (t as char).encode_utf8(&mut b));
                }
                _ => {}
            }
        }
    }

    /// Um clique em um item da lista escreve o numero dele e, se a linha estava vazia, abre. Em um comando da
    /// ajuda, escreve o nome. Na propria linha, leva o cursor. Devolve se ja e para obedecer.
    fn clicou(&self, l: &mut Linha) -> bool {
        let (x, y) = mouse::clique();
        let Some((marca, longe)) = janela::em(x, y) else { return false };
        let (qual, n) = (marca >> 16, marca as usize & 0xFFFF);
        // No meio de uma pergunta, um clique nao e resposta
        let texto = if marca == 0 || self.outra.is_some() && !self.opcoes {
            let para = l.aqui as isize + longe;
            if (0..=l.texto.len() as isize).contains(&para) { janela::no_fim(); l.anda(para as usize); }
            return false;
        } else if marca & DE_COMANDO == DE_COMANDO {
            let Some(c) = COMANDOS.get(n - 1).filter(|_| l.texto.is_empty()) else { return false };
            format!("{} ", c.nomes[0])
        } else if qual == self.vez as u32 && n <= self.lista.len() && (n > 0 || self.opcoes) { format!("{n}") } else { return false };
        janela::no_fim();
        let vazia = l.texto.is_empty();
        if l.texto.len() + texto.len() <= LINHA_MAX { l.troca(l.aqui, l.aqui, &texto); }
        vazia && marca & DE_COMANDO != DE_COMANDO
    }

    fn completa(&self, l: &mut Linha) {
        let antes = &l.texto[..l.aqui];
        // Dentro de aspas o espaco faz parte do nome
        let aspas = antes.matches('"').count() % 2 == 1;
        let de = if aspas { antes.rfind('"') } else { antes.rfind(' ').map(|i| i + 1) }.unwrap_or(0);
        let parte = antes[de..].trim_start_matches('"');
        let primeira = antes[..de].trim().is_empty();
        let (pasta, comeco) = parte.rfind(['/', '\\']).map_or(("", parte), |i| parte.split_at(i + 1));

        let mut opcoes: Vec<String> = Vec::new();
        let mut poe = |o: String| if o.is_ascii() && o.len() >= comeco.len() && o.as_bytes()[..comeco.len()].eq_ignore_ascii_case(comeco.as_bytes()) && !opcoes.contains(&o) { opcoes.push(o); };
        if primeira { for c in &COMANDOS[..NA_AJUDA] { for n in &c.nomes[..2] { poe(String::from(*n)); } } }
        if pasta.is_empty() {
            for p in programa::DE_DENTRO { poe(String::from(p.0)); }
            for a in disco::lista("programas").unwrap_or_default() { poe(a.nome); }
        }
        if !primeira || !pasta.is_empty() { for a in disco::lista(&self.caminho(pasta)).unwrap_or_default() { poe(if a.pasta { a.nome + "/" } else { a.nome }); } }

        let Some(um) = opcoes.first() else { return };
        // Ate onde todas sao iguais
        let igual = opcoes.iter().map(|o| um.bytes().zip(o.bytes()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()).min().unwrap_or(0);
        if opcoes.len() == 1 || igual > comeco.len() {
            let mut novo = String::from(pasta) + &um[..igual];
            if opcoes.len() == 1 {
                novo = entre_aspas(&novo);
                if !novo.ends_with('/') { novo.push(' '); }
            } else if aspas || novo.contains(' ') { novo.insert(0, '"'); }
            if l.texto.len() + novo.len() <= LINHA_MAX { l.troca(de, l.aqui, &novo); }
            return;
        }
        let aqui = l.aqui;
        l.anda(l.texto.len());
        diz!("");
        for o in opcoes.iter().take(40) { escreve!("  {o}"); }
        diz!("{}", if opcoes.len() > 40 { "  ..." } else { "" });
        self.mostra_pergunta();
        escreve!("{}", l.texto);
        l.aqui = l.texto.len();
        l.anda(aqui);
    }
}
