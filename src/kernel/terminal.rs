// O `pyxel>` de dentro do kernel, na janela e na serial ao mesmo tempo. Entende portugues e ingles, aceita
// frases simples, e quando nao entende sugere o que a pessoa quis dizer. O editor da linha fica em `linha`.
use alloc::{format, string::String, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::formatos::{self, Driver, Tipo};
use super::http::Endereco;
use super::memoria::{self, Mapa};
use super::provas::{self, Prova};
use super::tarefas::{self, Fim};
use super::{casa, disco, energia, instala, internet, interrupcoes, janela, mb, modelo, pci, programa, rede, relogio, usb};
use crate::claude::Conversa;
use crate::{diz, escreve, Sistema};

mod atendimento;
mod linha;

const MOSTRA_MAX: usize = 64 * 1024;
const ARQUIVO_MAX: usize = 16 << 20;
const ACHADOS_MAX: usize = 50;

#[derive(Clone, Copy, PartialEq)]
enum Faz {
    Cria, Escreve, Copia, Move, Apaga, Abre, Comeca, Volta, Fecha, Lista, Programas, Abertos, Frente, Acha, Detalhes, Discos, Placas, Drivers, Rede, Baixa, Claude, Pyxel, Casa,
    Memoria, Tempo, Data, Historia, Eco, Limpa, Sobre, Prova, Ajuda, Reinicia, Desliga, Kernel, Menu, Instala,
}
use Faz::*;

struct Comando { faz: Faz, nomes: &'static [&'static str], uso: &'static str, oque: &'static str, exemplo: &'static str }
const fn c(faz: Faz, nomes: &'static [&'static str], uso: &'static str, oque: &'static str, exemplo: &'static str) -> Comando { Comando { faz, nomes, uso, oque, exemplo } }

// Os dois primeiros nomes sao os que a ajuda mostra: em ingles e em portugues
const COMANDOS: [Comando; 37] = [
    c(Menu, &["menu", "opcoes", "inicio"], "", "mostra as opcoes, para fazer tudo passo a passo", "menu"),
    c(Abre, &["open", "abrir", "abre", "ver", "mostra", "mostrar", "cat", "type", "cd", "entrar"], "X", "abre uma pasta, um arquivo ou um programa", "open notas.txt em trabalho"),
    c(Volta, &["back", "voltar", "volta"], "", "volta para a pasta de antes", "back"),
    c(Casa, &["home", "casa"], "", "mostra as quatro pastas do Pyxel, e cria as que faltam", "home"),
    c(Comeca, &["start", "iniciar", "inicia", "rodar", "roda", "run", "comecar", "executar"], "X", "comeca o programa X. Com & no fim, ele roda atras", "start \"adivinha\""),
    c(Fecha, &["close", "fechar", "fecha", "parar", "stop", "kill"], "X", "fecha o programa X. Sem nada, fecha o que estiver aberto; `close all` fecha todos", "close conta"),
    c(Abertos, &["running", "abertos", "ps", "tarefas"], "", "mostra os programas abertos", "running"),
    c(Frente, &["front", "frente"], "X", "traz o programa X para a frente", "front conta"),
    c(Programas, &["programs", "programas", "apps"], "", "mostra os programas que ha para comecar", "programs"),
    c(Lista, &["list", "listar", "lista", "arquivos", "ls", "dir", "files"], "X", "mostra o que ha na pasta X, ou nesta", "list"),
    c(Acha, &["find", "achar", "acha", "procurar", "buscar"], "X", "procura arquivos com X no nome, desta pasta para dentro", "find txt"),
    c(Cria, &["create", "criar", "cria", "new", "novo", "nova", "mkdir", "touch"], "X", "cria o arquivo X. Uma pasta: create folder X", "create folder fotos"),
    c(Escreve, &["write", "escrever", "escreve", "edit", "editar"], "X", "escreve no fim do texto X", "write notas.txt comprar pao"),
    c(Copia, &["copy", "copiar", "copia", "cp"], "X", "copia um arquivo ou uma pasta: copy X to Y", "copy notas.txt to pendrive"),
    c(Move, &["rename", "renomear", "renomeia", "mover", "move", "mv", "ren"], "X", "muda o nome ou a pasta: rename X to Y", "rename notas.txt to ideias.txt"),
    c(Apaga, &["delete", "apagar", "apaga", "remover", "remove", "excluir", "rm", "del"], "X", "apaga o arquivo X, ou a pasta X com tudo dentro. Pergunta antes", "delete notas.txt"),
    c(Detalhes, &["info", "detalhes"], "X", "diz o que e o arquivo X", "info EFI/BOOT/BOOTX64.EFI"),
    c(Discos, &["disks", "discos"], "", "mostra os discos, e o que ha neles", "disks"),
    c(Placas, &["hardware", "placas"], "", "mostra as pecas do computador", "hardware"),
    c(Drivers, &["drivers", "driver"], "X", "reconhece drivers do Linux, do Windows e do Mac", "drivers e1000.ko"),
    c(Claude, &["claude", "perguntar"], "X", "conversa com o Claude", "claude o que e um kernel?"),
    c(Rede, &["net", "rede"], "", "testa a rede", "net"),
    c(Baixa, &["download", "baixar", "baixa", "wget", "curl"], "X", "baixa um arquivo da internet para esta pasta", "download https://site.com/arquivo.txt"),
    c(Instala, &["install", "instalar", "instala"], "X", "instala um programa da internet. Por enquanto, so o Claude Code", "install claude"),
    c(Memoria, &["memory", "memoria"], "", "quanta memoria ha livre", "memory"),
    c(Data, &["date", "data", "hora", "time"], "", "o dia e a hora", "date"),
    c(Tempo, &["uptime", "tempo"], "", "ha quanto tempo o computador esta ligado", "uptime"),
    c(Historia, &["history", "historico"], "", "o que voce ja digitou", "history"),
    c(Limpa, &["clear", "limpar", "limpa", "cls"], "", "limpa a tela", "clear"),
    c(Eco, &["echo", "eco", "repetir"], "X", "repete o texto X", "echo oi"),
    c(Sobre, &["about", "sobre"], "", "sobre o Pyxel OS", "about"),
    c(Prova, &["test", "prova"], "X", "testa o kernel. Alguns testes param o computador de proposito", "test memoria"),
    c(Reinicia, &["restart", "reiniciar", "reboot"], "", "reinicia o computador", "restart"),
    c(Desliga, &["shutdown", "desligar", "sair", "exit", "quit", "poweroff"], "", "desliga o computador", "shutdown"),
    c(Ajuda, &["help", "ajuda", "socorro", "?"], "X", "mostra esta lista, ou como usar o comando X", "help open"),
    // Os de baixo nao aparecem na ajuda
    c(Pyxel, &["pyxel", "oi", "bom", "boa", "tchau", "obrigado", "valeu"], "", "fala com o Pyxel", "pyxel quem e voce"),
    c(Kernel, &["kernel"], "", "voce ja esta nele", "kernel"),
];
const NA_AJUDA: usize = 35;

// Palavras que so ligam a frase: "quero abrir o programa conta"
const ANTES: [&str; 14] = ["por", "favor", "please", "eu", "i", "quero", "want", "to", "pode", "can", "you", "me", "vamos", "pyxel,"];
const LIGAM: [&str; 24] = ["o", "a", "os", "as", "um", "uma", "the", "an", "my", "meu", "minha", "programa", "program", "software", "app", "aplicativo", "arquivo", "file", "pasta", "folder", "disco", "disk", "para", "to"];

fn acha_comando(nome: &str) -> Option<&'static Comando> { COMANDOS.iter().find(|c| c.nomes.iter().any(|n| n.eq_ignore_ascii_case(nome))) }

/// A primeira palavra, ou o que estiver entre aspas, e o resto
pub(super) fn separa(s: &str) -> (&str, &str) {
    let s = s.trim();
    for aspa in ['"', '\''] {
        if let Some(r) = s.strip_prefix(aspa) { return r.split_once(aspa).map_or((r, ""), |(a, b)| (a, b.trim())); }
    }
    s.split_once(' ').map_or((s, ""), |(a, b)| (a, b.trim()))
}

fn sem_aspas(s: &str) -> &str { if s.starts_with(['"', '\'']) { separa(s).0 } else { s } }

// Guarda as aspas ate decidir se e nome ou numero da lista.
fn separa_dito(s: &str) -> (&str, &str) {
    let s = s.trim();
    let (_, resto) = separa(s);
    (s[..s.len() - resto.len()].trim(), resto)
}

/// O proprio texto, e depois ele sem as palavras de ligacao da frente, uma a uma
fn jeitos(s: &str) -> impl Iterator<Item = &str> {
    core::iter::successors(Some(s), |s| {
        let (p, resto) = separa(s);
        (!resto.is_empty() && !s.starts_with(['"', '\'']) && LIGAM.iter().any(|l| l.eq_ignore_ascii_case(p))).then_some(resto)
    })
}

/// Quantas letras precisam mudar para uma palavra virar a outra; trocar duas vizinhas conta como uma
fn distancia(a: &str, b: &str) -> usize {
    let (a, b): (Vec<u8>, Vec<u8>) = (a.bytes().map(|c| c.to_ascii_lowercase()).collect(), b.bytes().map(|c| c.to_ascii_lowercase()).collect());
    let mut t: Vec<Vec<usize>> = vec![(0..=b.len()).collect()];
    for i in 1..=a.len() {
        let mut l = vec![i];
        for j in 1..=b.len() {
            let mut d = (t[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize).min(t[i - 1][j] + 1).min(l[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { d = d.min(t[i - 2][j - 2] + 1); }
            l.push(d);
        }
        t.push(l);
    }
    t[a.len()][b.len()]
}

/// A opcao mais parecida com o que foi digitado, se alguma for parecida o bastante
fn parecido<'a>(palavra: &str, opcoes: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    if !(3..=40).contains(&palavra.len()) { return None; }
    let limite = if palavra.len() <= 4 { 1 } else { 2 };
    opcoes.filter(|o| o.len() <= 60).map(|o| (distancia(palavra, o), o)).filter(|o| o.0 <= limite).min_by_key(|o| o.0).map(|o| o.1)
}

// A fonte da tela so tem ASCII
fn mostravel(s: &str) -> String { s.chars().map(|c| match c { '\t' => ' ', ' '..='~' => c, _ => '?' }).collect() }
fn entre_aspas(s: &str) -> String { if s.contains(' ') || s.parse::<usize>().is_ok() { format!("\"{s}\"") } else { String::from(s) } }

fn aviso(texto: core::fmt::Arguments) {
    janela::cor(janela::AMARELO);
    diz!("  {texto}");
    janela::cor(janela::NORMAL);
}
macro_rules! avisa { ($($a:tt)*) => { aviso(format_args!($($a)*)) }; }

/// O que um numero da ultima lista mostrada quer dizer
#[derive(Clone)]
enum Alvo { Caminho(String), Programa(String), Aberto(usize) }

/// As marcas dos nomes de comandos na ajuda. As das listas tem o numero da lista em cima.
const DE_COMANDO: u32 = 0xFFFF_0000;

struct Terminal { /** Qual foi a ultima lista, para um clique em uma antiga nao abrir outra coisa */ vez: u16, pasta: String, antes: Vec<String>, lista: Vec<Alvo>, historia: Vec<String>, sugestao: String, /** O que perguntar no lugar do `pyxel>` */ outra: Option<&'static str>, conversa: Conversa,
    /** As opcoes do comeco estao na tela */ no_menu: bool, /** Dentro do passo a passo */ guiado: bool, /** Pediu para ir ao comeco */ sai: bool, /** A pergunta e uma lista de opcoes, e um clique responde */ opcoes: bool }

impl Terminal {
    /// O caminho inteiro de algo dito nesta pasta. A pasta de cima e o vazio; `2:` e o segundo disco.
    fn caminho(&self, dito: &str) -> String {
        let inteiro = dito.starts_with(['/', '\\']) || disco::comeca_no_disco(dito);
        let mut partes: Vec<&str> = Vec::new();
        for p in (if inteiro { "" } else { &self.pasta }).split('/').chain(dito.split(['/', '\\'])) {
            match p {
                "" | "." => {}
                ".." => { partes.pop(); }
                p => partes.push(p),
            }
        }
        partes.join("/")
    }

    fn pergunta(&self) -> String {
        if let Some(p) = self.outra { return String::from(p); }
        // So o fim, se for comprida
        let p = mostravel(&self.pasta);
        let p = if p.len() > 40 { format!("...{}", &p[p.len() - 37..]) } else { p };
        if p.is_empty() { String::from("pyxel> ") } else { format!("pyxel /{p}> ") }
    }

    fn numero(&self, dito: &str) -> Option<Alvo> { self.lista.get(dito.parse::<usize>().ok()?.checked_sub(1)?).cloned() }

    /// Mostra uma linha com o numero que serve para abrir ela
    fn mostra_item(&mut self, alvo: Alvo, texto: core::fmt::Arguments) {
        if self.lista.is_empty() { self.vez = (self.vez + 1) % 0xFFFF; }
        self.lista.push(alvo);
        let n = self.lista.len();
        janela::marca(if n <= 0xFFFF { (self.vez as u32) << 16 | n as u32 } else { 0 });
        escreve!("  {n:>3}  {texto}");
        janela::marca(0);
        diz!("");
    }

    fn mostra_pasta(&mut self, pasta: &str) -> bool {
        let Some(mut lista) = disco::lista(pasta) else { return false };
        lista.sort_by(|a, b| (!a.pasta, &a.nome).cmp(&(!b.pasta, &b.nome)));
        self.lista.clear();
        if lista.is_empty() { diz!("  Pasta vazia."); }
        for a in &lista {
            let alvo = Alvo::Caminho(self.caminho(&format!("/{pasta}/{}", a.nome)));
            let nome = mostravel(&a.nome);
            if a.pasta { self.mostra_item(alvo, format_args!("{:>10}  {nome}", "pasta")); } else { self.mostra_item(alvo, format_args!("{:>10}  {nome}", a.tam)); }
        }
        if !lista.is_empty() { diz!("  Para abrir um, digite o numero dele."); }
        true
    }

    fn entra(&mut self, pasta: String) {
        if !self.mostra_pasta(&pasta) { avisa!("Nao consegui ler essa pasta."); return; }
        if pasta != self.pasta {
            if self.antes.len() == 50 { self.antes.remove(0); }
            self.antes.push(core::mem::replace(&mut self.pasta, pasta));
        }
    }

    fn volta(&mut self) {
        let para = match self.antes.pop() {
            Some(p) => p,
            None if !self.pasta.is_empty() => self.caminho(".."),
            None => { diz!("  Voce ja esta no comeco."); return; }
        };
        self.pasta = para.clone();
        if !self.mostra_pasta(&para) { diz!("  Nao ha um disco que eu saiba ler aqui."); }
    }

    fn abre(&mut self, resto: &str) {
        if resto.is_empty() { let p = self.pasta.clone(); self.lista_pasta(&p); return; }
        if let Some(a) = jeitos(resto).find_map(|j| self.numero(j)) { return self.abre_alvo(a); }
        // Um arquivo ou pasta com esse nome vem antes de um programa
        for j in jeitos(resto).map(sem_aspas) {
            if j.eq_ignore_ascii_case("claude") { return self.faz(Claude, "", "claude"); }
            let c = self.caminho(j);
            if disco::acha(&c).is_some() { return self.abre_alvo(Alvo::Caminho(c)); }
        }
        if let Some(c) = jeitos(resto).find_map(|j| self.no_lugar(j)) { return self.abre_alvo(Alvo::Caminho(c)); }
        if jeitos(resto).any(|j| programa::acha(separa(j).0).is_some()) { return self.comeca(resto); }
        match self.pelo_nome(resto) {
            Achou::Um(c) => return self.abre_alvo(Alvo::Caminho(c)),
            Achou::Varios => return,
            Achou::Nada => {}
        }
        self.nao_achei("open", resto);
    }

    fn nao_achei(&mut self, comando: &str, dito: &str) {
        let dito = sem_aspas(jeitos(dito).last().unwrap_or(dito));
        let aqui = disco::lista(&self.pasta).unwrap_or_default();
        let do_disco = disco::lista("programas").unwrap_or_default();
        let programas = programa::DE_DENTRO.iter().map(|p| p.0).chain(do_disco.iter().map(|a| a.nome.as_str()));
        let arquivos = aqui.iter().map(|a| a.nome.as_str()).filter(|_| comando != "start");
        avisa!("Nao achei \"{}\".", mostravel(dito));
        match parecido(dito, programas.chain(arquivos)).map(entre_aspas) {
            Some(p) => self.sugere(format!("{comando} {p}")),
            None if comando == "start" => diz!("  Veja os programas com: programs"),
            None => diz!("  Veja o que ha aqui com: list. Para procurar: find"),
        }
    }

    /// Deixa a frase pronta na proxima linha: Enter aceita, e da para mudar antes
    fn sugere(&mut self, frase: String) {
        if frase.is_ascii() {
            diz!("  Voce quis dizer isto? Enter confirma, Esc apaga.");
            self.sugestao = frase;
        }
    }

    fn abre_alvo(&mut self, a: Alvo) {
        let c = match a {
            Alvo::Programa(p) => return self.comeca(&entre_aspas(&p)),
            Alvo::Aberto(i) => {
                if tarefas::aberto(i) { tarefas::leva_para_frente(i); } else { diz!("  Esse programa ja fechou."); }
                return;
            }
            Alvo::Caminho(c) => c,
        };
        let Some(a) = disco::acha(&c) else { avisa!("Esse arquivo nao esta mais ai."); return };
        if a.pasta && programa::em_pasta(&c) { return self.comeca_de(&c); }
        if a.pasta { return if termina_kext(&c) { self.driver_de(&c) } else { self.entra(c) }; }
        let Some((b, tam)) = disco::le(&c, ARQUIVO_MAX) else { avisa!("Nao consegui ler esse arquivo."); return };
        match formatos::identifica(&a.nome, &b) {
            Tipo::Pyxel => { drop(b); self.comeca_de(&c) }
            Tipo::Texto => mostra_texto(&b, tam),
            Tipo::Driver(d) => explica(&d),
            Tipo::Outro(o) => { diz!("  Isso e {o}."); diz!("  O Pyxel ainda nao abre esse tipo."); }
            Tipo::Desconhecido => diz!("  Esse arquivo nao e de texto ({tam} bytes), e nao sei o que e."),
        }
    }

    fn comeca_de(&mut self, c: &str) {
        match programa::le(c) { Some(p) => programa::roda(&mostravel(&p.nome.clone()), p, "", false), None => avisa!("Nao consegui ler esse programa.") }
    }

    fn comeca(&mut self, resto: &str) {
        let (resto, atras) = match resto.strip_suffix('&') { Some(r) => (r.trim(), true), None => (resto, false) };
        if resto.is_empty() { diz!("  Diga qual, assim: start ola"); self.programas(); return; }
        for j in jeitos(resto) {
            let (dito, texto) = separa_dito(j);
            let nome = sem_aspas(dito);
            if nome.eq_ignore_ascii_case("claude") { return self.faz(Claude, texto, "claude"); }
            let achado = match self.numero(dito) {
                Some(Alvo::Programa(p)) => programa::acha(&p),
                Some(Alvo::Caminho(c)) => programa::le(&c),
                Some(a) => return self.abre_alvo(a),
                None => programa::acha(nome).or_else(|| programa::le(&self.caminho(nome))),
            };
            let Some(p) = achado else { continue };
            let nome = p.nome.clone();
            // Se a ficha diz que e do Linux, quem confere o resto e o carregador
            if p.linux && p.bytes.starts_with(b"\x7FELF") { return programa::roda(&mostravel(&nome), p, texto, atras); }
            return match formatos::identifica(&nome, &p.bytes) {
                Tipo::Pyxel | Tipo::Desconhecido => programa::roda(&mostravel(&nome), p, texto, atras),
                Tipo::Texto => { diz!("  Isso nao e um programa, e um texto. Para ler: open {}", mostravel(&nome)); }
                Tipo::Driver(d) => explica(&d),
                Tipo::Outro(o) => { diz!("  Isso nao e um programa do Pyxel: e {o}."); }
            };
        }
        self.nao_achei("start", separa(jeitos(resto).last().unwrap_or(resto)).0);
    }

    fn fecha(&mut self, resto: &str) {
        let dito = jeitos(resto).last().unwrap_or(resto);
        if ["all", "tudo", "todos"].iter().any(|t| t.eq_ignore_ascii_case(dito)) {
            let todos: Vec<usize> = tarefas::abertas().map(|t| t.0).collect();
            if todos.is_empty() { diz!("  Nenhum programa aberto."); }
            for i in todos { tarefas::fecha(i, Fim::Parado); }
        } else if let Some(i) = self.escolhido(resto) { tarefas::fecha(i, Fim::Parado); }
    }

    /// O programa aberto que a pessoa escolheu, pelo numero ou pelo nome. Se so houver um, nao precisa dizer.
    fn escolhido(&mut self, dito: &str) -> Option<usize> {
        let abertos: Vec<(usize, String)> = tarefas::abertas().map(|t| (t.0, String::from(t.1))).collect();
        if abertos.is_empty() { diz!("  Nenhum programa aberto."); return None; }
        let mut serve: Vec<usize> = Vec::new();
        for j in jeitos(dito) {
            serve = abertos.iter().filter(|(i, n)| j.is_empty() || j.parse() == Ok(*i) || n.eq_ignore_ascii_case(sem_aspas(j))).map(|a| a.0).collect();
            if !serve.is_empty() { break; }
        }
        if let [um] = serve[..] { return Some(um); }
        diz!("  {} Diga o numero de um destes:", if serve.is_empty() { "Nao ha um programa aberto com esse nome." } else { "Ha mais de um." });
        self.abertos();
        None
    }

    fn abertos(&mut self) {
        self.lista.clear();
        if tarefas::abertas().next().is_none() { diz!("  Nenhum programa aberto."); }
        // Aqui o numero e o do proprio programa, que nao muda enquanto ele viver
        for (i, nome, quadros, faz) in tarefas::abertas() {
            self.lista.resize(i, Alvo::Aberto(0));
            self.lista[i - 1] = Alvo::Aberto(i);
            diz!("  {i:>3}  {nome:<12} {:>7} KB  {faz}", quadros * 4);
        }
    }

    fn programas(&mut self) {
        self.lista.clear();
        for (nome, de) in programas_que_ha() {
            let texto = if de.is_empty() { mostravel(&nome) } else { format!("{}  ({de})", mostravel(&nome)) };
            self.mostra_item(Alvo::Programa(nome), format_args!("{texto}"));
        }
        diz!("  Para comecar um: start e o nome, ou so o numero.");
    }

    /// As quatro pastas, e a pergunta para criar as que faltam
    fn casa(&mut self) {
        self.lista.clear();
        let mut faltam = Vec::new();
        for (nome, oque) in casa::COMODOS {
            match disco::pode_criar(nome) {
                Ok(_) => { diz!("    -  {nome:<10} {oque} (falta)"); faltam.push(nome); }
                Err(_) if disco::acha(nome).is_some_and(|a| a.pasta) => self.mostra_item(Alvo::Caminho(String::from(nome)), format_args!("{nome:<10} {oque}")),
                Err(e) => { avisa!("{nome}: {e}"); }
            }
        }
        if faltam.is_empty() { return; }
        diz!("  Crio as que faltam? O que ja existe fica como esta.");
        if !e_sim(&self.pergunta_algo("  sim ou nao? ")) { diz!("  Nao criei nada."); return; }
        if faltam.iter().all(|n| conta(disco::cria_pasta(n))) { diz!("  Casa pronta. O que e seu vai em: eu"); }
    }

    /// "notas.txt em trabalho": o arquivo primeiro, e a pasta so para dizer qual
    fn no_lugar(&self, dito: &str) -> Option<String> {
        let (i, n) = [" em ", " in "].iter().filter_map(|m| dito.rfind(m).map(|i| (i, m.len()))).max()?;
        let (nome, lugar) = (sem_aspas(dito[..i].trim()), sem_aspas(dito[i + n..].trim()));
        if nome.is_empty() || lugar.is_empty() { return None; }
        let e_pasta = |c: &String| disco::acha(c).is_some_and(|a| a.pasta);
        let pastas = match self.caminho(lugar) { c if e_pasta(&c) => vec![c], _ => onde_esta(lugar, casa::EU, true) };
        let mut achados: Vec<String> = pastas.iter().map(|p| self.caminho(&format!("/{p}/{nome}"))).filter(|c| disco::acha(c).is_some()).collect();
        if achados.is_empty() { achados = pastas.iter().flat_map(|p| onde_esta(nome, p, false)).collect(); }
        if achados.len() == 1 { achados.pop() } else { None }
    }

    /// So o nome, sem dizer a pasta: procura no que e da pessoa
    fn pelo_nome(&mut self, dito: &str) -> Achou {
        let mut achados = jeitos(dito).map(sem_aspas).filter(|j| !j.contains(['/', '\\', ':'])).map(|j| onde_esta(j, casa::EU, false)).find(|l| !l.is_empty()).unwrap_or_default();
        match achados.len() {
            0 => Achou::Nada,
            1 => { let c = achados.remove(0); diz!("  Esta em /{}", mostravel(acima(&c))); Achou::Um(c) }
            _ => {
                diz!("  Ha mais de um. Digite o numero do certo, ou diga a pasta: open X em PASTA");
                self.lista.clear();
                for c in achados { let t = format!("{}  em  /{}", mostravel(c.rsplit('/').next().unwrap_or(&c)), mostravel(acima(&c))); self.mostra_item(Alvo::Caminho(c), format_args!("{t}")); }
                Achou::Varios
            }
        }
    }

    fn lista_pasta(&mut self, pasta: &str) {
        if self.mostra_pasta(pasta) { return; }
        match disco::acha(pasta) {
            Some(a) => diz!("  {:>10}  {}", a.tam, mostravel(&a.nome)),
            None => { avisa!("Nao achei essa pasta em um disco que eu saiba ler."); diz!("  Veja os discos com: disks"); }
        }
    }

    fn acha(&mut self, dito: &str) {
        if dito.is_empty() { diz!("  Diga uma parte do nome, assim: find txt"); return; }
        let procurado = sem_aspas(dito).to_lowercase();
        self.lista.clear();
        let mut faltam = vec![self.pasta.clone()];
        let mut vistas = 0;
        while let Some(p) = faltam.pop() {
            vistas += 1;
            // O limite e para um disco estragado, com uma pasta dentro dela mesma
            if vistas > 2000 || self.lista.len() >= ACHADOS_MAX { diz!("  Parei por aqui: ha mais do que cabe."); break; }
            if interrupcoes::pediu_para_parar() { diz!("  Parei."); break; }
            for a in disco::lista(&p).unwrap_or_default() {
                let c = if p.is_empty() { a.nome.clone() } else { format!("{p}/{}", a.nome) };
                if a.nome.to_lowercase().contains(&procurado) && self.lista.len() < ACHADOS_MAX { self.mostra_item(Alvo::Caminho(c.clone()), format_args!("{}", mostravel(&c))); }
                if a.pasta && c.split('/').count() < 16 { faltam.push(c); }
            }
        }
        if self.lista.is_empty() { diz!("  Nada com esse nome."); } else { diz!("  Para abrir um, digite o numero dele."); }
    }

    /// Uma resposta da pessoa, na linha de baixo
    fn pergunta_algo(&mut self, o_que: &'static str) -> String {
        self.outra = Some(o_que);
        let r = self.le_linha();
        self.outra = None;
        r
    }

    fn cria(&mut self, resto: &str, linha: &str) {
        let mkdir = separa(linha).0.eq_ignore_ascii_case("mkdir");
        let (mut nome, mut pasta) = (resto, mkdir);
        // "a pasta fotos", "um arquivo notas.txt"
        while !nome.starts_with(['"', '\'']) {
            let (p, depois) = separa(nome);
            if ["pasta", "folder"].iter().any(|n| n.eq_ignore_ascii_case(p)) { pasta = true; } else if depois.is_empty() || !["o", "a", "um", "uma", "the", "an", "arquivo", "file", "texto", "text", "novo", "nova", "new"].iter().any(|n| n.eq_ignore_ascii_case(p)) { break; }
            nome = depois;
            if nome.is_empty() { break; }
        }
        let nome = sem_aspas(nome);
        if nome.is_empty() { diz!("  Diga o nome, assim: create notas.txt  ou  create folder fotos"); return; }
        let c = self.caminho(nome);
        if disco::acha(&c).is_some() { avisa!("Ja existe algo com esse nome."); return; }
        let feito = if pasta { disco::cria_pasta(&c) } else { disco::cria(&c, &[]) };
        if conta(feito) {
            diz!("  {} em /{}", if pasta { "Pasta criada" } else { "Arquivo criado" }, mostravel(&c));
            if !pasta { diz!("  Para escrever nele: write {}", entre_aspas(nome)); }
        }
    }

    /// Onde acaba o nome e comeca o texto, em `write minha lista.txt comprar pao`: no nome mais comprido que exista
    /// ou, em um arquivo novo, na primeira palavra com um ponto no meio
    fn nome_e_texto<'a>(&self, dito: &'a str) -> (&'a str, &'a str) {
        let (nome, texto) = separa_dito(dito);
        if dito.starts_with(['"', '\'']) { return (nome, texto); }
        let corta = |i: usize| (&dito[..i], dito[i..].trim());
        let fins: Vec<usize> = dito.match_indices(' ').map(|m| m.0).chain([dito.len()]).take(12).collect();
        if let Some(&i) = fins.iter().rev().find(|&&i| disco::acha(&self.caminho(&dito[..i])).is_some_and(|a| !a.pasta)) { return corta(i); }
        // So depois: `2 coisas.txt` pode ser um arquivo, e nao o numero 2 da lista
        if matches!(self.numero(nome), Some(Alvo::Caminho(_))) { return (nome, texto); }
        let tem_ponto = |p: &str| p.trim_matches('.').contains('.');
        fins.iter().find(|&&i| tem_ponto(dito[..i].rsplit(' ').next().unwrap_or(""))).map_or_else(|| separa(dito), |&i| corta(i))
    }

    fn escreve(&mut self, resto: &str) {
        let (dito, texto) = self.nome_e_texto(resto);
        let nome = sem_aspas(dito);
        if nome.is_empty() { diz!("  Diga em qual, assim: write notas.txt comprar pao"); return; }
        let c = match self.numero(dito) { Some(Alvo::Caminho(c)) => c, _ => self.caminho(nome) };
        let ja = match disco::para_escrever(&c) { Ok(l) => l, Err(e) => { avisa!("{e}"); return; } };
        let feito = if let Some(l) = ja {
            if l.item.pasta { avisa!("Isso e uma pasta."); return; }
            let Some(b) = l.le(ARQUIVO_MAX).filter(|b| b.is_empty() || matches!(formatos::identifica(&l.item.nome, b), Tipo::Texto)) else {
                avisa!("Esse arquivo nao e um texto que eu possa mudar."); return;
            };
            let Some(tudo) = self.linhas(b, texto) else { return };
            l.troca(&c, &tudo)
        } else {
            let l = match disco::pode_criar(&c) { Ok(l) => l, Err(e) => { avisa!("{e}"); return; } };
            let Some(tudo) = self.linhas(Vec::new(), texto) else { return };
            l.cria(&c, &tudo)
        };
        if conta(feito) { diz!("  Guardado em /{}", mostravel(&c)); }
    }

    fn linhas(&mut self, mut tudo: Vec<u8>, texto: &str) -> Option<Vec<u8>> {
        if !tudo.is_empty() && !tudo.ends_with(b"\n") { tudo.extend(b"\r\n"); }
        let mut linhas = 0;
        if texto.is_empty() {
            diz!("  Escreva as linhas. Para guardar, deixe uma linha vazia. Para desistir, escreva cancelar.");
            loop {
                let l = self.pergunta_algo("  | ");
                if self.sai { diz!("  Nada foi guardado."); return None; }
                if l.is_empty() { break; }
                if l.trim() == "cancelar" { diz!("  Nada foi guardado."); return None; }
                tudo.extend(l.bytes().chain(*b"\r\n"));
                linhas += 1;
            }
        } else { tudo.extend(sem_aspas(texto).bytes().chain(*b"\r\n")); linhas = 1; }
        if linhas == 0 { diz!("  Nada foi guardado."); return None; }
        Some(tudo)
    }

    /// Copia ou muda de lugar: "X to Y", "X para Y", ou so os dois nomes
    fn leva(&mut self, resto: &str, muda: bool) {
        const EXEMPLO: &str = "  Diga assim: copy notas.txt to pendrive  ou  rename notas.txt to ideias.txt";
        let meio = if resto.starts_with(['"', '\'']) { None } else { [" to ", " para "].iter().filter_map(|m| resto.find(m).map(|i| (i, m.len()))).min() };
        let (de, para) = match meio { Some((i, n)) => (resto[..i].trim(), resto[i + n..].trim()), None => {
            let (a, b) = separa_dito(resto);
            let (p, depois) = separa_dito(b);
            (a, if !depois.is_empty() && ["to", "para"].contains(&p) { depois } else { b })
        } };
        if sem_aspas(de).is_empty() || sem_aspas(para).is_empty() { diz!("{EXEMPLO}"); return; }
        let Some(de) = self.arquivo_dito(de) else { return };
        let Some(a) = disco::acha(&de) else { return };
        // "para a pasta fotos": se for uma pasta que existe, vai para dentro dela
        let dentro = jeitos(para).map(|j| self.caminho(sem_aspas(j))).find(|c| disco::acha(c).is_some_and(|p| p.pasta));
        let c = match dentro { Some(p) => format!("{p}/{}", a.nome), None => self.caminho(sem_aspas(para)) };
        let ja = disco::acha(&c).is_some();
        let feito = if muda { disco::muda(&de, &c) } else { disco::copia(&de, &c) };
        if a.pasta && !ja && feito.is_err() && disco::acha(&c).is_some_and(|p| p.pasta) { diz!("  Parei no meio: uma parte ja esta em /{}", mostravel(&c)); }
        if conta(feito) { diz!("  {}: /{}", if muda { "Agora esta em" } else { "Copiado para" }, mostravel(&c)); }
    }

    /// "https://site.com/a.txt", e se quiser "to nome.txt" ou "to pasta"
    fn baixa(&mut self, resto: &str) {
        let (dito, depois) = separa(jeitos(resto).find(|j| j.contains('.') && j.contains('/')).unwrap_or(resto));
        if dito.is_empty() { diz!("  Diga o endereco, assim: download https://site.com/arquivo.txt"); return; }
        let e = match Endereco::le(dito) { Ok(e) => e, Err(e) => { avisa!("{e}"); return; } };
        let (p, para) = separa(depois);
        let para = sem_aspas(if ["to", "para"].contains(&p) { para } else { depois });
        // O nome vem do site: so letras que qualquer disco aceita
        let do_site: String = e.arquivo().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).take(100).collect();
        let c = match self.caminho(para) {
            c if para.is_empty() || disco::acha(&c).is_some_and(|p| p.pasta) => format!("{c}/{do_site}"),
            c => c,
        };
        let c = self.caminho(&format!("/{c}"));
        if !casa::aceita_de_fora(&c) { avisa!("O que vem da internet nao entra direto ai."); diz!("  Baixe em outra pasta e, se confiar, leve com: move X to PASTA"); return; }
        // Melhor saber antes de baixar
        let l = match disco::pode_criar(&c) { Ok(l) => l, Err(e) => { avisa!("{e}"); diz!("  Para dar outro nome: download {} to nome.txt", mostravel(dito)); return; } };
        match internet::baixa(&e) {
            Ok(b) => if conta(l.cria(&c, &b)) { diz!("  Guardado em /{}, com {} bytes", mostravel(&c), b.len()); },
            Err(e) => { diz!(""); avisa!("{e}"); }
        }
    }

    fn pela_ponte(&mut self, pergunta: &str) { crate::comando(&Sistema::Kernel, &mut self.conversa, format!("claude {pergunta}").trim_end().as_bytes()); }

    /// O Claude Code do proprio Pyxel vem primeiro; sem ele, a ponte com o Windows; sem ela, da para instalar
    fn claude(&mut self, resto: &str) {
        if !instala::instalado() {
            if crate::claude::tem_ponte(&Sistema::Kernel) { return self.pela_ponte(resto); }
            diz!("  O Claude Code ainda nao esta instalado. Sao uns 160 MB de internet.");
            let r = self.pergunta_algo("  Instalar agora? sim ou nao? ");
            if !e_sim(&r) { diz!("  Nao instalei. Quando quiser: install claude"); return; }
            self.instala("claude");
            if !instala::instalado() { return; }
        }
        let Some(p) = programa::acha(instala::NOME) else { avisa!("Nao consegui ler o Claude Code. Instale de novo: install claude"); return };
        // A pergunta vai inteira, como um texto so. As aspas dela atrapalhariam
        let texto = if resto.is_empty() { String::new() } else { format!("\"{}\"", resto.replace('"', "'")) };
        programa::roda(instala::NOME, p, &texto, false);
    }

    fn instala(&mut self, resto: &str) {
        if !jeitos(resto).any(|r| ["claude", "claude code", "claude-code"].iter().any(|n| r.eq_ignore_ascii_case(n))) { diz!("  Por enquanto so sei instalar o Claude Code: install claude"); return; }
        if conta(instala::claude()) {
            diz!("  Para abrir: start {}", instala::NOME);
            self.lista.clear();
        }
    }

    fn apaga(&mut self, resto: &str) {
        if resto.is_empty() { diz!("  Diga qual, assim: delete notas.txt"); return; }
        let Some(c) = self.arquivo_dito(resto) else { return };
        let l = match disco::para_mexer(&c) { Ok(l) => l, Err(e) => { avisa!("{e}"); return; } };
        let n = match l.quantas_dentro() { Ok(n) => n, Err(e) => { avisa!("{e}"); return; } };
        let junto = match n { 0 => String::new(), 1 => String::from(", com 1 coisa dentro,"), n => format!(", com {n} coisas dentro,") };
        avisa!("Apagar {} /{}{junto} para sempre? Escreva sim para confirmar.", if l.item.pasta { "a pasta" } else { "o arquivo" }, mostravel(&c));
        let resposta = self.pergunta_algo("  sim ou nao? ");
        if !e_sim(&resposta) { diz!("  Nao apaguei."); return; }
        if conta(l.apaga(&c, n)) {
            diz!("  Apagado.");
            self.lista.clear();
        }
    }

    // Um caminho dito pela pessoa, ou um numero da lista
    fn arquivo_dito(&mut self, dito: &str) -> Option<String> {
        let c = jeitos(dito).find_map(|j| match self.numero(j) {
            Some(Alvo::Caminho(c)) => Some(c),
            _ => Some(self.caminho(sem_aspas(j))).filter(|c| disco::acha(c).is_some()).or_else(|| self.no_lugar(j)),
        });
        if c.is_none() { avisa!("Nao achei esse arquivo. Veja os nomes com: list"); }
        c
    }

    fn detalhes(&mut self, dito: &str) {
        if dito.is_empty() { diz!("  Diga qual, assim: info EFI/BOOT/BOOTX64.EFI"); return; }
        let Some(c) = self.arquivo_dito(dito) else { return };
        let Some(a) = disco::acha(&c) else { return };
        diz!("  Nome:     {}", mostravel(&a.nome));
        diz!("  Lugar:    /{}", mostravel(&c));
        if a.pasta {
            diz!("  E uma pasta, com {} itens dentro", disco::lista(&c).map_or(0, |l| l.len()));
            if termina_kext(&c) { self.driver_de(&c); }
            return;
        }
        diz!("  Tamanho:  {} bytes", a.tam);
        let Some((b, _)) = disco::le(&c, ARQUIVO_MAX) else { avisa!("Nao consegui ler esse arquivo."); return };
        match formatos::identifica(&a.nome, &b) {
            Tipo::Pyxel if programa::le(&c).is_some_and(|p| p.linux) => diz!("  Programa do Linux. Para comecar: start"),
            Tipo::Pyxel => diz!("  E um programa do Pyxel. Para comecar: start"),
            Tipo::Texto => diz!("  E um texto, com {} linhas", formatos::texto(&b).lines().count()),
            Tipo::Driver(d) => explica(&d),
            Tipo::Outro(o) => diz!("  E {o}"),
            Tipo::Desconhecido => diz!("  Nao sei o que e"),
        }
    }

    // O driver em um arquivo, ou em uma pasta .kext do Mac
    fn driver_de(&mut self, c: &str) {
        let Some(a) = disco::acha(c) else { return };
        let onde = if a.pasta {
            let Some(p) = ["Contents/Info.plist", "Info.plist"].iter().map(|p| format!("{c}/{p}")).find(|p| disco::acha(p).is_some()) else {
                diz!("  Essa pasta nao e um driver do Mac: falta o Info.plist dela.");
                return;
            };
            p
        } else { String::from(c) };
        match disco::le(&onde, ARQUIVO_MAX).map(|(b, _)| formatos::identifica(onde.rsplit('/').next().unwrap_or(""), &b)) {
            Some(Tipo::Driver(d)) => explica(&d),
            Some(_) => diz!("  Esse arquivo nao e um driver que eu reconheca."),
            None => avisa!("Nao consegui ler esse arquivo."),
        }
    }

    fn drivers(&mut self, dito: &str) {
        if !dito.is_empty() { if let Some(c) = self.arquivo_dito(dito) { self.driver_de(&c); } return; }
        diz!("  Drivers do proprio Pyxel, nas pecas deste computador:");
        for p in pci::placas() { if let Some(d) = driver_do_pyxel(&p) { diz!("       {d}, para {:04x}:{:04x} {}", p.marca, p.modelo, p.nome()); } }
        self.lista.clear();
        for pasta in casa::DRIVERS.into_iter().chain([""]) {
            for a in disco::lista(pasta).unwrap_or_default() {
                let c = if pasta.is_empty() { a.nome.clone() } else { format!("{pasta}/{}", a.nome) };
                let e = if a.pasta { termina_kext(&c) } else { [".ko", ".ko.xz", ".ko.zst", ".ko.gz", ".sys", ".inf", ".vxd", ".drv"].iter().any(|f| c.to_ascii_lowercase().ends_with(f)) };
                if !e { continue; }
                if self.lista.is_empty() { diz!("  Drivers de outros sistemas, no disco:"); }
                self.mostra_item(Alvo::Caminho(c.clone()), format_args!("{}", mostravel(&c)));
            }
        }
        if self.lista.is_empty() {
            diz!("  Para eu reconhecer um driver do Linux (.ko), do Windows (.sys, .inf) ou do Mac (.kext),");
            diz!("  ponha ele na pasta pyxel/drivers do disco.");
        } else { diz!("  Para saber sobre um, digite o numero dele."); }
    }

    fn discos(&mut self) {
        self.lista.clear();
        let discos = disco::mostra();
        if discos.is_empty() { diz!("  Nenhum disco que eu saiba usar."); }
        for d in discos {
            if d.mb == 0 && d.partes.is_empty() { diz!("  Leitor de {}, sem disco dentro", d.tipo); continue; }
            diz!("  {} de {} MB{}", maiuscula(&nome_do_disco(d.tipo)), d.mb, if d.grava { "" } else { ", so para leitura" });
            if d.partes.is_empty() { diz!("         vazio, ou em um formato que nao conheco"); }
            for (n, nome) in d.partes {
                match n {
                    Some(n) => self.mostra_item(Alvo::Caminho(format!("{n}:")), format_args!("{nome}")),
                    None => diz!("       {nome} (ainda nao sei ler)"),
                }
            }
        }
        if !self.lista.is_empty() { diz!("  Para abrir um, digite o numero dele."); }
    }

    fn ajuda(&self, dito: &str) {
        if !dito.is_empty() {
            let Some(c) = acha_comando(dito) else { avisa!("Nao conheco esse comando. Veja todos com: help"); return };
            diz!("  {}", c.oque);
            diz!("  Exemplo:  {}", c.exemplo);
            diz!("  Tambem atende por: {}", c.nomes.join(", "));
            return;
        }
        diz!("  Escreva o que voce quer, em portugues ou em ingles:");
        for (i, c) in COMANDOS[..NA_AJUDA].iter().enumerate() {
            janela::marca(DE_COMANDO | i as u32 + 1);
            escreve!("  {:<11}{:<11}{:<3}{}", c.nomes[0], c.nomes[1], c.uso, c.oque);
            janela::marca(0);
            diz!("");
        }
        diz!("  Tab completa, as setas repetem e corrigem, Page Up mostra o que ja passou.");
        diz!("  Com o mouse: a rodinha rola o texto, e um clique abre um item de uma lista.");
        diz!("  Em um programa: Ctrl+C fecha, Ctrl+Z deixa ele rodando atras.");
    }

    fn faz(&mut self, faz: Faz, resto: &str, linha: &str) {
        let st = &Sistema::Kernel;
        match faz {
            Abre => self.abre(resto),
            Cria => self.cria(resto, linha),
            Escreve => self.escreve(resto),
            Copia | Move => self.leva(resto, faz == Move),
            Apaga => self.apaga(resto),
            Baixa => self.baixa(resto),
            Instala => self.instala(resto),
            Comeca => self.comeca(resto),
            Volta => self.volta(),
            Casa => self.casa(),
            Fecha => self.fecha(resto),
            Lista => {
                let c = match self.numero(resto) { Some(Alvo::Caminho(c)) => c, _ => self.caminho(sem_aspas(resto)) };
                self.lista_pasta(&c);
            }
            Programas => self.programas(),
            Abertos => self.abertos(),
            Frente => if let Some(i) = self.escolhido(resto) { tarefas::leva_para_frente(i); },
            Acha => self.acha(resto),
            Detalhes => self.detalhes(resto),
            Discos => self.discos(),
            Placas => placas(false),
            Drivers => self.drivers(resto),
            Memoria if resto == "quadros" => diz!("  {} quadros livres", memoria::livres()),
            Memoria => diz!("  {} MB livres", mb(memoria::livres())),
            Tempo => {
                let ms = interrupcoes::agora();
                diz!("  {}h {:02}min {:02},{:02}s", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000 / 10);
            }
            Data => match relogio::le() {
                Some(h) => diz!("  {:02}/{:02}/{}, {:02}:{:02}:{:02}", h.dia, h.mes, h.ano, h.hora, h.minuto, h.segundo),
                None => avisa!("O relogio do computador nao respondeu."),
            },
            Historia => for (i, l) in self.historia.iter().enumerate() { diz!("  {:>3}  {l}", i + 1); },
            Ajuda => self.ajuda(resto),
            Menu => self.menu(),
            Kernel => diz!("  Voce ja esta no kernel."),
            Prova => match Prova::le(resto.as_bytes()) {
                Some(p) if p != Prova::Nenhuma => p.roda(mapa()),
                _ => diz!("  Use: test {}", provas::NOMES),
            },
            Desliga => {
                diz!("\n  Tchau, Bruno! Pyxel OS desligando...");
                energia::desliga(mapa());
                diz!("  O computador nao aceitou. Desligue no botao.");
            }
            Reinicia => {
                diz!("  Reiniciando...");
                energia::reinicia(mapa());
            }
            Eco => diz!("  {resto}"),
            // O que e igual com ou sem a UEFI
            Limpa => { crate::comando(st, &mut self.conversa, b"limpar"); }
            Sobre => { crate::comando(st, &mut self.conversa, b"sobre"); }
            Rede => { crate::comando(st, &mut self.conversa, b"rede"); }
            Claude => self.claude(resto),
            Pyxel => { crate::comando(st, &mut self.conversa, linha.to_ascii_lowercase().as_bytes()); }
        }
    }

    fn atende(&mut self, linha: &str) {
        let mut frase = linha;
        loop {
            let (nome, resto) = separa(frase);
            if let Some(c) = acha_comando(nome) { return self.faz(c.faz, resto, frase); }
            if resto.is_empty() || !ANTES.iter().any(|a| a.eq_ignore_ascii_case(nome)) { break; }
            frase = resto;
        }
        // Sem um comando: um numero da lista, um programa ou um arquivo
        let (nome, resto) = separa(linha);
        if let Some(a) = self.numero(linha) { return self.abre_alvo(a); }
        if nome.to_ascii_lowercase().starts_with("https://") { return self.baixa(linha); }
        if programa::acha(nome).is_some() { return self.comeca(linha); }
        let c = self.caminho(sem_aspas(linha));
        if !c.is_empty() && disco::acha(&c).is_some() { return self.abre_alvo(Alvo::Caminho(c)); }
        if linha.contains('.') { match self.pelo_nome(linha) {
            Achou::Um(c) => return self.abre_alvo(Alvo::Caminho(c)),
            Achou::Varios => return,
            Achou::Nada => {}
        } }
        avisa!("Nao conheco \"{}\".", mostravel(nome));
        let programas = programa::DE_DENTRO.iter().map(|p| p.0);
        match parecido(nome, COMANDOS[..NA_AJUDA].iter().flat_map(|c| c.nomes.iter().copied()).chain(programas)) {
            Some(p) => self.sugere(format!("{p} {resto}")),
            None => { diz!("  Veja o que da para fazer com: help"); diz!("  Ou pergunte ao Claude: claude e a pergunta"); diz!("  Ou aperte Enter para ver as opcoes."); }
        }
    }
}

static mut MAPA: *const Mapa = core::ptr::null();
fn mapa() -> &'static Mapa { unsafe { &*MAPA } }

/// Os programas que vem no Pyxel, e os do disco, com o que eles sao
fn programas_que_ha() -> Vec<(String, &'static str)> {
    let mut todos: Vec<_> = programa::DE_DENTRO.iter().map(|p| (String::from(p.0), "")).collect();
    for a in disco::lista("programas").unwrap_or_default() {
        let c = format!("programas/{}", a.nome);
        if a.pasta && !programa::em_pasta(&c) { continue; }
        todos.push((a.nome, if a.pasta && programa::de_linux(&c) { "Linux" } else { "do disco" }));
    }
    todos
}

enum Achou { Nada, Um(String), Varios }

fn e_sim(r: &str) -> bool { ["sim", "s", "yes", "y"].iter().any(|s| s.eq_ignore_ascii_case(r.trim())) }
fn acima(c: &str) -> &str { c.rsplit_once('/').map_or("", |c| c.0) }

/// Onde ha um arquivo com esse nome, com ou sem o final (`notas` acha `notas.txt`), da pasta `raiz` para dentro
fn onde_esta(nome: &str, raiz: &str, so_pasta: bool) -> Vec<String> {
    let mut achados = Vec::new();
    let mut faltam = vec![String::from(raiz)];
    let mut vistas = 0;
    while let Some(p) = faltam.pop() {
        vistas += 1;
        if vistas > 2000 || achados.len() >= ACHADOS_MAX || interrupcoes::pediu_para_parar() { break; }
        for a in disco::lista(&p).unwrap_or_default() {
            let c = format!("{p}/{}", a.nome);
            let igual = a.nome.eq_ignore_ascii_case(nome) || !a.pasta && a.nome.rsplit_once('.').is_some_and(|n| n.0.eq_ignore_ascii_case(nome));
            if igual && (a.pasta || !so_pasta) { achados.push(c.clone()); }
            if a.pasta && c.split('/').count() < 16 { faltam.push(c); }
        }
    }
    achados
}

/// Diz o que deu errado, se deu
fn conta(feito: disco::Feito) -> bool {
    if let Err(e) = feito { avisa!("{e}"); }
    feito.is_ok()
}

fn termina_kext(c: &str) -> bool { c.to_ascii_lowercase().ends_with(".kext") }

fn driver_do_pyxel(p: &pci::Placa) -> Option<&'static str> { rede::driver(p).or_else(|| disco::driver(p)).or_else(|| usb::driver(p)) }

fn nome_do_disco(tipo: &str) -> String {
    match tipo { disco::PENDRIVE => String::from(tipo), disco::SSD => format!("SSD {tipo}"), _ => format!("disco {tipo}") }
}

fn maiuscula(s: &str) -> String { s[..1].to_ascii_uppercase() + &s[1..] }

/// Se for so para a foto, sem o que nunca precisa de driver, para caber na tela
fn placas(so_o_que_importa: bool) {
    if !modelo::nome().is_empty() { diz!("  Este computador: {}", modelo::nome()); }
    for p in pci::placas().filter(|p| !so_o_que_importa || !matches!(p.classe, 5..=8 | 0x11..)) {
        let quem = match p.fabricante() { "" => String::new(), f => format!(", {f}") };
        let driver = driver_do_pyxel(&p).map_or(String::new(), |d| format!("  [driver do Pyxel: {d}]"));
        diz!("  {:04x}:{:04x}  {}{quem}{driver}", p.marca, p.modelo, p.nome());
    }
    for (nome, (marca, modelo), velocidade) in usb::ligados() { diz!("  {marca:04x}:{modelo:04x}  no USB: {nome} ({velocidade})"); }
    for d in disco::mostra().iter().filter(|d| d.mb != 0) { diz!("  {} de {} MB", nome_do_disco(d.tipo), d.mb); }
}

fn mostra_texto(b: &[u8], tam: usize) {
    let corte = b.len().min(MOSTRA_MAX);
    for linha in formatos::texto(&b[..corte]).lines() { diz!("{}", mostravel(linha)); }
    if tam > corte { diz!("  (parei em {corte} dos {tam} bytes)"); }
}

/// O que se sabe de um driver de outro sistema, e se ele serve para este computador
fn explica(d: &Driver) {
    janela::cor(janela::CIANO);
    diz!("  Driver do {}: {}", d.sistema, d.nome);
    janela::cor(janela::NORMAL);
    if !d.descricao.is_empty() { diz!("  {}", d.descricao); }
    for l in &d.detalhes { diz!("  {l}"); }
    if d.usb > 0 { diz!("  Atende {} aparelhos USB", d.usb); }
    if !d.atende.is_empty() {
        diz!("  Atende {} modelos de placa", d.atende.len());
        let mut achou = false;
        for p in pci::placas().filter(|p| d.atende.iter().any(|a| a.serve(p))) {
            achou = true;
            diz!("  Uma delas esta neste computador: {:04x}:{:04x} {}", p.marca, p.modelo, p.nome());
            match driver_do_pyxel(&p) {
                Some(m) => diz!("  Nao precisa dele: o Pyxel ja usa essa placa com o proprio driver ({m})."),
                None => diz!("  O Pyxel ainda nao tem um driver proprio para ela."),
            }
        }
        if !achou { diz!("  Nenhuma delas esta neste computador."); }
    }
    diz!("  O Pyxel reconhece este driver, mas nao roda: ele so funciona dentro do sistema dele.");
}

static SEM_TECLA: AtomicBool = AtomicBool::new(false);
/// Em um computador de verdade o teclado pode parar quando o kernel assume. Se for assim, mostra sozinho o que
/// falta saber para resolver.
pub fn sem_tecla(vigia: bool) { SEM_TECLA.store(vigia, Relaxed); }

/// `limpo`: nada do que ja esta na tela precisa ficar
pub fn abre(mapa: &Mapa, limpo: bool) -> ! {
    unsafe { MAPA = mapa; }
    if limpo { super::limpa_tudo(); }
    crate::banner(&Sistema::Kernel);
    let mut t = Terminal { vez: 0, pasta: String::new(), antes: Vec::new(), lista: Vec::new(), historia: Vec::new(), sugestao: String::new(), outra: None, conversa: Conversa::default(), no_menu: false, guiado: false, sai: false, opcoes: false };
    t.mostra_menu();
    loop {
        super::tomadas::atende();
        super::guardados::antes_do_comando();
        let linha = t.le_linha();
        super::guardados::antes_do_comando();
        let linha = linha.trim();
        if linha.is_empty() { t.menu(); continue; }
        if core::mem::take(&mut t.no_menu) {
            if let Some(n) = linha.parse().ok().filter(|n| (1..=t.lista.len()).contains(n)) { t.setor(n); continue; }
            t.lista.clear();
        }
        if t.historia.last().is_none_or(|u| u != linha) {
            if t.historia.len() == 50 { t.historia.remove(0); }
            t.historia.push(String::from(linha));
        }
        t.atende(linha);
    }
}
