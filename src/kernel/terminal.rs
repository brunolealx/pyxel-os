// O `pyxel>` de dentro do kernel, na janela e na serial ao mesmo tempo.
use alloc::string::String;

use super::memoria::{self, Mapa};
use super::provas::{self, Prova};
use super::tarefas::{self, Fim};
use super::{disco, energia, interrupcoes, janela, mb, pci, programa, usb};
use crate::claude::Conversa;
use crate::{diz, escreve, Sistema};

const LINHA_MAX: usize = 512;
const MOSTRA_MAX: usize = 64 * 1024;

fn le_linha() -> String {
    let mut linha = String::new();
    loop {
        match interrupcoes::letra() {
            b'\r' | b'\n' => { diz!(""); return linha; }
            8 | 127 => if linha.pop().is_some() { escreve!("\x08 \x08"); },
            l @ 32..=126 if linha.len() < LINHA_MAX => {
                linha.push(l as char);
                escreve!("{}", l as char);
            }
            _ => {}
        }
    }
}

fn ajuda() {
    diz!("  claude       conversa com o Claude");
    diz!("  pyxel X      fala com o Pyxel");
    diz!("  rede         testa a rede");
    diz!("  programas    mostra os programas que ha para rodar");
    diz!("  rodar X Y    roda o programa X com o texto Y");
    diz!("               Ctrl+C para, Ctrl+Z deixa rodando atras");
    diz!("  rodar X Y &  roda atras, e o terminal continua livre");
    diz!("  abertos      mostra os programas que estao rodando");
    diz!("  frente N     traz para a frente o programa de numero N");
    diz!("  parar N      para o programa de numero N");
    diz!("  arquivos X   mostra o que ha na pasta X do disco");
    diz!("               No pendrive: arquivos pendrive/X, e no SSD: arquivos ssd/X");
    diz!("  mostra X     mostra o texto do arquivo X");
    diz!("  placas       o que ha dentro do computador");
    diz!("  memoria      quanto ha livre");
    diz!("  tempo        ha quanto tempo o kernel esta no comando");
    diz!("  sobre        sobre o Pyxel OS");
    diz!("  limpar       limpa a janela");
    diz!("  eco X        repete o texto X");
    diz!("  prova X      testa o kernel: {}", provas::NOMES);
    diz!("  sair         desliga o computador (ou: desligar)");
    diz!("  reiniciar    reinicia o computador");
}

fn arquivos(pasta: &str) {
    let Some(mut lista) = disco::lista(pasta) else {
        diz!("  Nao achei essa pasta em um disco que eu saiba ler (virtio, IDE, NVMe ou pendrive, com FAT16 ou FAT32).");
        return;
    };
    lista.sort_by(|a, b| (!a.pasta, &a.nome).cmp(&(!b.pasta, &b.nome)));
    if lista.is_empty() { diz!("  Pasta vazia."); }
    for a in lista {
        if a.pasta { diz!("  {:>12}  {}", "pasta", a.nome); } else { diz!("  {:>12}  {}", a.tam, a.nome); }
    }
}

fn mostra(caminho: &str) {
    let Some((texto, tam)) = disco::le(caminho, MOSTRA_MAX) else {
        diz!("  Nao achei esse arquivo. Veja os nomes com: arquivos");
        return;
    };
    if texto.contains(&0) { diz!("  Esse arquivo nao e de texto ({tam} bytes)."); return; }
    for linha in String::from_utf8_lossy(&texto).lines() {
        let limpa: String = linha.chars().map(|c| match c { '\t' => ' ', ' '..='~' => c, _ => '?' }).collect();
        diz!("{limpa}");
    }
    if tam > texto.len() { diz!("  (parei em {MOSTRA_MAX} dos {tam} bytes)"); }
}

fn programas() {
    for (nome, _) in programa::DE_DENTRO { diz!("  {nome}"); }
    for a in disco::lista("programas").unwrap_or_default() { if !a.pasta { diz!("  {}  (do disco)", a.nome); } }
}

fn abertos() {
    if tarefas::abertas().next().is_none() { diz!("  Nenhum programa aberto."); }
    for (i, nome, quadros, faz) in tarefas::abertas() { diz!("  {i:>2}  {nome:<12} {:>7} KB  {faz}", quadros * 4); }
}

// O programa aberto que a pessoa escolheu. Se so houver um, nao precisa dizer o numero.
fn escolhido(numero: &str) -> Option<usize> {
    let mut todos = tarefas::abertas().map(|t| t.0);
    let i = match (numero, todos.next(), todos.next()) {
        ("", Some(i), None) => Some(i),
        _ => numero.parse().ok().filter(|&i| tarefas::aberto(i)),
    };
    if i.is_none() { diz!("  Diga o numero de um programa aberto. Veja com: abertos"); }
    i
}

fn placas() {
    for p in pci::placas() { diz!("  {:04x}:{:04x}  {}", p.marca, p.modelo, p.nome()); }
    for (nome, velocidade) in usb::ligados() { diz!("  no USB: {nome} ({velocidade})"); }
    for d in disco::discos() { diz!("  {} de {} MB", d.nome(), d.setores() >> 11); }
}

pub fn abre(mapa: &Mapa) -> ! {
    let st = &Sistema::Kernel;
    let mut conversa = Conversa::default();
    crate::banner(st);
    loop {
        janela::cor(janela::VERDE);
        escreve!("pyxel> ");
        janela::cor(janela::NORMAL);
        let linha = le_linha();
        let linha = linha.trim();
        let (comando, resto) = linha.split_once(' ').unwrap_or((linha, ""));
        let resto = resto.trim();
        match comando {
            "ajuda" => ajuda(),
            "tempo" => {
                let ms = interrupcoes::agora();
                diz!("  {}h {:02}min {:02},{:02}s", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000 / 10);
            }
            "memoria" => diz!("  {} MB livres", mb(memoria::livres())),
            "arquivos" => arquivos(resto),
            "mostra" => mostra(resto),
            "programas" => programas(),
            "rodar" => {
                let (resto, atras) = match resto.strip_suffix('&') { Some(r) => (r.trim(), true), None => (resto, false) };
                match resto.split_once(' ').unwrap_or((resto, "")) {
                    ("", _) => diz!("  Diga qual. Veja a lista com: programas"),
                    (nome, texto) => programa::roda(nome, texto.trim(), atras),
                }
            }
            "abertos" => abertos(),
            "frente" => if let Some(i) = escolhido(resto) { tarefas::leva_para_frente(i); },
            "parar" => if let Some(i) = escolhido(resto) { tarefas::fecha(i, Fim::Parado); },
            "placas" => placas(),
            "kernel" => diz!("  Voce ja esta no kernel."),
            "prova" => match Prova::le(resto.as_bytes()) {
                Some(p) if p != Prova::Nenhuma => p.roda(mapa),
                _ => diz!("  Use: prova {}", provas::NOMES),
            },
            "sair" | "desligar" => {
                diz!("\n  Tchau, Bruno! Pyxel OS desligando...");
                energia::desliga();
                diz!("  O computador nao aceitou. Desligue no botao.");
            }
            "reiniciar" => {
                diz!("  Reiniciando...");
                energia::reinicia();
            }
            // O que e igual com ou sem a UEFI: sobre, limpar, eco, claude, rede e a conversa do Pyxel
            _ => { crate::comando(st, &mut conversa, linha.as_bytes()); }
        }
    }
}
