// Os arquivos dos programas. Cada um so ve a pasta `dados/NOME DELE`, se morar em `programas`, e pede ao terminal, que e quem mexe nos discos.
use alloc::{format, string::String, vec::Vec};
use core::mem::take;
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use super::{disco, linux, programa, tarefas};

pub const NOME_MAX: usize = 100;
pub const ARQUIVO_MAX: usize = 16 << 20;
const PASTA: &str = "dados";

pub enum Pedido { Le(String), Grava(String, Vec<u8>), Apaga(String), Lista, Linux(String, Ordem),
    /// Um arquivo que veio com um programa de Linux: o conteudo, ou so se ele existe. O caminho e do kernel, e fica em `programas`.
    Traz(String), Olha(String) }
pub enum Ordem {
    Ver(bool), Abrir { cria: bool, exclusivo: bool, escrita: bool, trunca: bool, pasta: bool, cabe: usize },
    Listar, Criar, Apagar(bool), Mudar(String, bool), Salvar(usize),
}
pub enum Resposta { Bytes(Vec<u8>), Item(bool, usize), Pasta(Vec<disco::Arquivo>), Aberto(bool, Vec<u8>), Feito }
pub type Resultado<T = Resposta> = Result<T, i64>;

pub fn pede(p: Pedido) -> Resultado {
    tarefas::atual().pedido = Some(p);
    tarefas::cede(tarefas::Espera::Disco);
    tarefas::atual().resposta.take().ok_or(EIO)?
}

static ATENDENDO: AtomicBool = AtomicBool::new(false);

// Entre blocos de um pedido longo. O terminal conserva o disco ate o fim.
pub fn pausa() {
    if ATENDENDO.load(Relaxed) { super::interrupcoes::sem_interrupcoes(tarefas::confere_vez); }
}

// Enquanto um e atendido, os outros esperam
pub fn ha_pedido() -> bool { !ATENDENDO.load(Relaxed) && (pode_gravar() || tarefas::todas().any(|t| t.pedido.is_some())) }

/// Faz o que os programas pediram. So o terminal chama, e nunca no meio de um uso do disco.
pub fn atende() {
    if !ha_pedido() { return; }
    ATENDENDO.store(true, Relaxed);
    loop {
        if pode_gravar() { descarrega(); continue; }
        let Some((numero, pasta, disco, p)) = tarefas::todas().find_map(|t| {
            let p = t.pedido.take()?;
            // Quem pede pode ser um fio: o disco e o nome sao do programa
            let dele = tarefas::programa_de(t);
            let disco = dele.linux.as_ref().and_then(|e| e.disco);
            let pasta = dele.guarda.then(|| pasta_de(&dele.nome, dele.linux.is_some()));
            Some((t.numero, pasta, disco, p))
        }) else { break };
        let r = match (pasta, p) {
            (_, Pedido::Traz(c)) => disco::le(&c, linux::TAM_MAX).filter(|(b, tam)| b.len() == *tam).map(|a| Resposta::Bytes(a.0)).ok_or(ENOENT),
            (_, Pedido::Olha(c)) => disco::acha(&c).filter(|_| c.split('/').nth(1).is_some_and(|n| programa::de_linux(&format!("programas/{n}")))).map(|a| Resposta::Item(a.pasta, a.tam)).ok_or(ENOENT),
            (Some(pasta), Pedido::Linux(c, o)) => do_linux(&pasta, disco, &c, o),
            (None, Pedido::Linux(c, o)) => sem_disco(&c, o),
            (Some(pasta), p) => faz(&pasta, p).map(Resposta::Bytes).ok_or(EIO),
            (None, Pedido::Lista) => Ok(Resposta::Bytes(Vec::new())),
            _ => Err(EIO),
        };
        // Ele pode ter sido fechado enquanto o disco trabalhava
        if let Some(t) = tarefas::todas().find(|t| t.numero == numero) { t.resposta = Some(r); }
    }
    ATENDENDO.store(false, Relaxed);
}

// Outra tarefa pode estar terminando uma chamada quando a da frente sai.
// Deixe-a completar, atendendo tambem o disco de que ela pode precisar.
pub fn antes_do_comando() {
    while FILA.load(Relaxed) {
        atende();
        if FILA.load(Relaxed) { tarefas::cede(tarefas::Espera::Nada); }
    }
}

fn pasta_de(programa: &str, linux: bool) -> String {
    // No Linux, preserve o nome completo: a.b e a_b tem donos diferentes.
    if linux { return format!("{PASTA}/{}", programa.to_ascii_lowercase()); }
    let nome: String = programa.chars().map(|c| if c.is_ascii_alphanumeric() || "_-".contains(c) { c.to_ascii_lowercase() } else { '_' }).take(NOME_MAX).collect();
    format!("{PASTA}/{nome}")
}

/// So um nome simples: nada que leve a outra pasta ou a outro disco
fn serve(nome: &str) -> bool {
    nome.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b)) && !nome.starts_with(['.', ' ']) && !nome.ends_with(['.', ' ']) && disco::nome_serve(nome).is_ok()
}

fn faz(pasta: &str, p: Pedido) -> Option<Vec<u8>> {
    if let Pedido::Le(n) | Pedido::Grava(n, _) | Pedido::Apaga(n) = &p { if !serve(n) { return None; } }
    let onde = |n: &str| format!("{pasta}/{n}");
    let vazio = |feito: disco::Feito| feito.ok().map(|_| Vec::new());
    match p {
        Pedido::Linux(..) | Pedido::Traz(_) | Pedido::Olha(_) => None,
        Pedido::Le(n) => disco::le(&onde(&n), ARQUIVO_MAX).filter(|(b, tam)| b.len() == *tam).map(|a| a.0),
        Pedido::Apaga(n) => {
            let c = onde(&n);
            let l = disco::para_mexer(&c).ok().filter(|l| !l.item.pasta)?;
            vazio(l.apaga(&c, 0))
        }
        Pedido::Lista => Some(disco::lista(pasta).unwrap_or_default().into_iter().filter(|a| !a.pasta).map(|a| a.nome).collect::<Vec<_>>().join("\n").into_bytes()),
        Pedido::Grava(n, dados) => {
            let c = onde(&n);
            if let Some(l) = disco::para_escrever(&c).ok()? { return vazio(l.troca(&c, &dados)); }
            if disco::acha(pasta).is_none() {
                // Se uma ja existir, ou nao houver onde gravar, quem diz e o arquivo
                let _ = disco::cria_pasta(PASTA);
                let _ = disco::cria_pasta(pasta);
            }
            vazio(disco::cria(&c, &dados))
        }
    }
}

const ENOENT: i64 = 2;
const EIO: i64 = 5;
const ENOMEM: i64 = 12;
const EEXIST: i64 = 17;
const ENOTDIR: i64 = 20;
const EISDIR: i64 = 21;
const EINVAL: i64 = 22;
const EROFS: i64 = 30;
pub const CAMINHO_MAX: usize = 4096;

pub fn parte(n: &str) -> bool {
    !matches!(n, "" | "." | "..") && !n.contains(['/', '\\', ':']) && disco::nome_serve(n).is_ok()
}

// Recebe so caminhos ja resolvidos, nunca instrucoes para subir uma pasta.
fn confere(c: &str) -> Resultado<()> {
    let resto = c.strip_prefix('/').ok_or(EINVAL)?;
    if c.len() >= CAMINHO_MAX || disco::comeca_no_disco(resto) || !resto.is_empty() && !resto.split('/').all(parte) { return Err(EINVAL); }
    if resto.split('/').next().is_some_and(|n| n.eq_ignore_ascii_case("dev")) { return Err(EROFS); }
    Ok(())
}

fn caminho(pasta: &str, c: &str) -> Resultado<String> {
    confere(c)?;
    if !pasta.strip_prefix("dados/").is_some_and(parte) { return Err(EINVAL); }
    let mut s = String::new();
    s.try_reserve_exact(pasta.len().checked_add(c.len()).ok_or(ENOMEM)?).map_err(|_| ENOMEM)?;
    s.push_str(pasta);
    if c != "/" { s.push_str(c); }
    Ok(s)
}

fn sem_disco(c: &str, o: Ordem) -> Resultado {
    confere(c)?;
    match o {
        Ordem::Ver(false) if c == "/" => Ok(Resposta::Item(true, 0)),
        Ordem::Abrir { escrita: false, cria: false, .. } if c == "/" => Ok(Resposta::Aberto(true, Vec::new())),
        Ordem::Listar if c == "/" => Ok(Resposta::Pasta(Vec::new())),
        Ordem::Ver(false) | Ordem::Abrir { escrita: false, cria: false, .. } | Ordem::Listar => Err(ENOENT),
        _ => Err(EROFS),
    }
}

fn do_linux(pasta: &str, disco: Option<disco::Dados>, c: &str, o: Ordem) -> Resultado {
    use Ordem::*;
    let nome = caminho(pasta, c)?;
    let Some(d) = disco else { return sem_disco(c, o) };
    let muda = !matches!(o, Ver(false) | Listar | Abrir { escrita: false, cria: false, .. });
    d.confere(muda)?;
    if c == "/" && !matches!(o, Ver(_) | Listar | Abrir { .. }) { return Err(16); }
    // Todo programa conta com um /tmp. Enquanto ninguem guarda nada nele, ele so parece existir.
    let tmp = c == "/tmp";
    if c.starts_with("/tmp/") && matches!(o, Abrir { cria: true, .. } | Criar) || matches!(&o, Mudar(p, _) if p.starts_with("/tmp/")) { d.prepara(&caminho(pasta, "/tmp")?)?; }
    match o {
        Ver(escrita) => {
            if c == "/" { return Ok(Resposta::Item(true, 0)); }
            if tmp && matches!(d.ve(&nome, false), Err(ENOENT)) { return Ok(Resposta::Item(true, 0)); }
            let a = d.ve(&nome, escrita)?;
            Ok(Resposta::Item(a.pasta, a.tam))
        }
        Abrir { cria, exclusivo, escrita, trunca, pasta: so_pasta, cabe } => {
            if c == "/" {
                if exclusivo { return Err(EEXIST); }
                if escrita || cria { return Err(EISDIR); }
                return Ok(Resposta::Aberto(true, Vec::new()));
            }
            match d.ve(&nome, escrita) {
                Err(ENOENT) if cria => {
                    d.prepara(pasta)?;
                    d.cria(&nome, false)?;
                    Ok(Resposta::Aberto(false, Vec::new()))
                }
                Err(ENOENT) if tmp => Ok(Resposta::Aberto(true, Vec::new())),
                Err(e) => Err(e),
                Ok(_) if exclusivo => Err(EEXIST),
                Ok(a) if !a.pasta && so_pasta => Err(ENOTDIR),
                Ok(a) if a.pasta && (escrita || cria) => Err(EISDIR),
                Ok(a) if a.pasta || trunca => Ok(Resposta::Aberto(a.pasta, Vec::new())),
                Ok(a) if a.tam > ARQUIVO_MAX => Err(27),
                Ok(a) if a.tam > cabe => Err(28),
                Ok(a) => Ok(Resposta::Aberto(false, d.le(&a)?)),
            }
        }
        Listar => {
            let mut v = match d.lista(&nome) {
                Err(ENOENT) if c == "/" || tmp => Vec::new(),
                r => r?,
            };
            v.retain(|a| parte(&a.nome) && (c != "/" || !disco::comeca_no_disco(&a.nome) && !a.nome.eq_ignore_ascii_case("dev")));
            Ok(Resposta::Pasta(v))
        }
        Criar => { d.prepara(pasta)?; d.cria(&nome, true)?; Ok(Resposta::Feito) }
        Apagar(p) => {
            d.apaga(&nome, p)?;
            desliga(pasta, d, c);
            Ok(Resposta::Feito)
        }
        Mudar(para, exclusivo) => {
            let destino = caminho(pasta, &para)?;
            if para == "/" || abaixo(&para, c) { return Err(EINVAL); }
            // Nada pode falhar por falta de memoria depois da troca no disco.
            for n in nos().iter_mut().flatten().filter(|n| n.da(pasta, d) && (abaixo(&n.c, c) || n.c.eq_ignore_ascii_case(c))) {
                let tam = (n.c.len() - c.len()).checked_add(para.len()).ok_or(36)?;
                if tam >= CAMINHO_MAX { return Err(36); }
                n.c.try_reserve(tam.saturating_sub(n.c.len())).map_err(|_| ENOMEM)?;
            }
            d.muda(&nome, &destino, exclusivo)?;
            if !c.eq_ignore_ascii_case(&para) { desliga(pasta, d, &para); }
            for n in nos().iter_mut().flatten().filter(|n| n.da(pasta, d) && (abaixo(&n.c, c) || n.c.eq_ignore_ascii_case(c))) {
                n.c.replace_range(..c.len(), &para);
            }
            Ok(Resposta::Feito)
        }
        Salvar(i) => {
            let n = no(i)?;
            if !n.da(pasta, d) || n.c != c || n.pasta || n.dados.len() > ARQUIVO_MAX { return Err(EINVAL); }
            // Durante a gravacao a tarefa pode morrer. O no sujo continua na fila.
            let dados = take(&mut n.dados);
            let r = d.grava(&nome, &dados);
            let n = no(i)?;
            n.dados = dados;
            if r.is_ok() { n.sujo = false; }
            r.map(|_| Resposta::Feito)
        }
    }
}

fn abaixo(filho: &str, pai: &str) -> bool {
    filho.as_bytes().get(pai.len()) == Some(&b'/') && filho[..pai.len()].eq_ignore_ascii_case(pai)
}

// Um no por caminho, mesmo com duas copias do programa. Cada tarefa tem ate
// 64 aberturas, a pasta atual e uma vaga transitoria para truncate ou chdir.
pub struct No {
    raiz: String, disco: Option<disco::Dados>, pub c: String, pub pasta: bool,
    pub dados: Vec<u8>, pub sujo: bool, pub usos: usize, fila: bool,
}

impl No {
    fn da(&self, raiz: &str, d: disco::Dados) -> bool { self.disco == Some(d) && self.raiz == raiz }
}

const QUANTOS: usize = tarefas::PROGRAMAS_MAX * 66;
static mut NOS: Vec<Option<No>> = Vec::new();
static FILA: AtomicBool = AtomicBool::new(false);
static DONO: AtomicU64 = AtomicU64::new(0);

// Um nucleo. Nenhuma referencia aos nos atravessa uma troca de tarefa.
fn nos() -> &'static mut Vec<Option<No>> { unsafe { &mut *addr_of_mut!(NOS) } }
pub fn no(i: usize) -> Resultado<&'static mut No> { nos().get_mut(i).and_then(Option::as_mut).ok_or(EIO) }

pub fn procura(c: &str) -> Option<usize> {
    let t = tarefas::programa();
    let d = t.linux.as_ref()?.disco?;
    let raiz = pasta_de(&t.nome, true);
    nos().iter().position(|n| n.as_ref().is_some_and(|n| n.da(&raiz, d) && n.c.eq_ignore_ascii_case(c)))
}

pub fn novo(c: String, pasta: bool, dados: Vec<u8>) -> Resultado<usize> {
    let t = tarefas::programa();
    let i = nos().iter().position(Option::is_none).unwrap_or(nos().len());
    if i == QUANTOS { return Err(ENOMEM); }
    if i == nos().len() {
        nos().try_reserve(1).map_err(|_| ENOMEM)?;
        nos().push(None);
    }
    nos()[i] = Some(No { raiz: pasta_de(&t.nome, true), disco: t.linux.as_ref().and_then(|e| e.disco),
        c, pasta, dados, sujo: false, usos: 1, fila: false });
    Ok(i)
}

fn desliga(raiz: &str, d: disco::Dados, c: &str) {
    for n in nos().iter_mut().flatten().filter(|n| n.da(raiz, d) && n.c.eq_ignore_ascii_case(c)) {
        n.c.clear();
        n.sujo = false;
    }
}

pub fn solta(i: usize, saiu: bool) {
    let Ok(n) = no(i) else { return };
    n.usos -= 1;
    if saiu && n.sujo && !n.c.is_empty() {
        n.fila = true;
        FILA.store(true, Relaxed);
    }
    if n.usos == 0 && !n.fila { larga(i); }
}

// So quem esta dentro de uma chamada de arquivos pode esperar o disco com
// uma mudanca pela metade. O terminal atende sem tomar essa vez.
pub fn livre() -> bool { DONO.load(Relaxed) == 0 && !ATENDENDO.load(Relaxed) && !FILA.load(Relaxed) }
pub fn entra() {
    while !livre() { tarefas::cede(tarefas::Espera::Arquivos); }
    DONO.store(tarefas::atual().numero, Relaxed);
}
pub fn sai(numero: u64) { if DONO.load(Relaxed) == numero { DONO.store(0, Relaxed); } }

fn pode_gravar() -> bool { FILA.load(Relaxed) && DONO.load(Relaxed) == 0 }

fn descarrega() {
    FILA.store(false, Relaxed);
    for i in 0..nos().len() {
        let Ok(n) = no(i) else { continue };
        if !n.fila { continue; }
        n.fila = false;
        if n.sujo && !n.c.is_empty() {
            let (raiz, d, c) = (n.raiz.clone(), n.disco, n.c.clone());
            if do_linux(&raiz, d, &c, Ordem::Salvar(i)).is_err() {
                crate::diz!("  Nao consegui guardar {raiz}{c} no disco.");
            }
        }
        if no(i).is_ok_and(|n| n.usos == 0) { larga(i); }
    }
}

// A lista devolve a memoria quando ninguem mais tem um arquivo aberto
fn larga(i: usize) {
    nos()[i] = None;
    if nos().iter().all(Option::is_none) { *nos() = Vec::new(); }
}
