// A posicao e da abertura. O conteudo e do no, ate para quem abriu o
// mesmo arquivo de novo. So o terminal toca no disco.
use super::*;
use crate::kernel::{disco, guardados::{self, no, Ordem, Pedido, Resposta, ARQUIVO_MAX, CAMINHO_MAX}};
use alloc::string::String;
use core::mem::take;
use super::espera::{self, Ponta};

pub const MAX_FD: usize = 1024;
const TOTAL: usize = 32 << 20;
pub const AT_FDCWD: u64 = -100i64 as u64;
const AT_EMPTY_PATH: u64 = 0x1000;
const CRIA: u64 = 0o100;
const EXCL: u64 = 0o200;
const TRUNCA: u64 = 0o1000;
const FIM: u64 = 0o2000;
pub const NAO_ESPERA: u64 = 0o4000;
const PASTA: u64 = 0o200000;
const NAO_SEGUE: u64 = 0o400000;
pub const CLOEXEC: u64 = 0o2000000;
const SO_O_LUGAR: u64 = 0o10000000; // O_PATH
const SEM_EFEITO: u64 = 0o5150000; // O_SYNC, O_DSYNC, O_DIRECT, O_NOATIME e O_LARGEFILE
const PASTAS_DE_LINUX: [&str; 5] = ["/bin", "/usr", "/usr/bin", "/etc", "/proc"];
// So os arquivos do proprio programa, sem os que vieram com ele. Nenhum programa consegue pedir isto.
const SO_DELE: u64 = 1 << 62;
const ENOENT: i64 = 2;
const EEXIST: i64 = 17;
const ENOTDIR: i64 = 20;
const EISDIR: i64 = 21;
const EMFILE: i64 = 24;
const EFBIG: i64 = 27;
const ENOSPC: i64 = 28;
const ESPIPE: i64 = 29;
const EROFS: i64 = 30;
const ENAMETOOLONG: i64 = 36;

#[derive(Clone, Copy, PartialEq)]
pub enum Tipo {
    Terminal, Nulo, Zero, Sorte, Pasta(usize), Arquivo(usize),
    /// De onde se le, e para onde se escreve. Um cano so tem um dos dois; uma conversa (socketpair), os dois.
    Cano(Option<Ponta>, Option<Ponta>), Conta(Ponta), Relogio(Ponta), Lista(Ponta),
    /// Uma tomada da rede, e se ela e UDP
    Rede(u64, bool),
    Texto(Ponta),
    /// Um arquivo que veio com o programa, so para ler
    Junto(Ponta),
}

impl Tipo {
    fn no(self) -> Option<usize> {
        match self { Self::Arquivo(i) | Self::Pasta(i) => Some(i), _ => None }
    }
}

#[derive(Clone, Copy)]
pub struct Abertura { pub tipo: Tipo, pos: u64, pub marcas: u64, usos: usize, pub serie: u64 }

// Os indices sobrevivem ao crescimento da lista, referencias nao.
static mut ABERTOS: Vec<Option<Abertura>> = Vec::new();
fn abertos() -> &'static mut Vec<Option<Abertura>> { unsafe { &mut *core::ptr::addr_of_mut!(ABERTOS) } }
pub(super) fn abertura(i: usize) -> Resultado<&'static mut Abertura> { abertos().get_mut(i).and_then(Option::as_mut).ok_or(EBADF) }

pub(super) fn inclui(tipo: Tipo, marcas: u64, fecha: bool) -> Resultado<Fd> {
    let v = abertos();
    let indice = v.iter().position(Option::is_none).unwrap_or(v.len());
    if indice == v.len() {
        v.try_reserve(1).map_err(|_| ENOMEM)?;
        v.push(None);
    }
    v[indice] = Some(Abertura { tipo, pos: 0, marcas, usos: 1, serie: espera::serie() });
    Ok(Fd { indice, fecha })
}

fn solta(d: Fd, saiu: bool) {
    let Ok(a) = abertura(d.indice) else { return };
    a.usos -= 1;
    if a.usos != 0 { return; }
    let tipo = a.tipo;
    abertos()[d.indice] = None;
    if let Some(i) = tipo.no() { guardados::solta(i, saiu); } else { espera::larga(tipo); }
    if abertos().iter().all(Option::is_none) { *abertos() = Vec::new(); }
}

#[derive(Clone, Copy)]
pub struct Fd { indice: usize, fecha: bool }

pub struct Tabela {
    // So cresce ate o maior numero usado
    fds: Vec<Option<Fd>>,
    atual: Option<usize>,
    mascara: u64,
    // A tarefa pode ser parada em qualquer espera, sem voltar pela pilha.
    caminho: String,
    temporario: Option<usize>,
    lista: Vec<disco::Arquivo>,
}

impl Tabela {
    pub fn nova() -> Option<Self> {
        let mut t = Self {
            fds: Vec::new(), atual: None, mascara: 0o022,
            caminho: String::new(), temporario: None, lista: Vec::new(),
        };
        t.fds.try_reserve(16).ok()?;
        for i in 0..3 {
            let Ok(d) = inclui(Tipo::Terminal, (i != 0) as u64, false) else { t.fecha(); return None };
            t.fds.push(Some(d));
        }
        Some(t)
    }

    pub fn herda(&self) -> Resultado<Self> {
        let mut fds = Vec::new();
        fds.try_reserve_exact(self.fds.len()).map_err(|_| ENOMEM)?;
        fds.resize(self.fds.len(), None);
        if let Some(i) = self.atual { no(i)?.usos += 1; }
        let mut t = Self { fds, atual: self.atual, mascara: self.mascara,
            caminho: String::new(), temporario: None, lista: Vec::new() };
        for (k, d) in self.fds.iter().enumerate() {
            if let Some(d) = d {
                let Ok(a) = abertura(d.indice) else { t.fecha(); return Err(EBADF) };
                a.usos += 1;
                t.fds[k] = Some(*d);
            }
        }
        Ok(t)
    }

    fn arquivos(&self) -> impl Iterator<Item = usize> + '_ {
        self.fds.iter().flatten().filter_map(|d| match abertura(d.indice).ok()?.tipo { Tipo::Arquivo(i) => Some(i), _ => None }).chain(self.temporario)
    }

    fn cabe(&self, menos: Option<usize>) -> Resultado<usize> {
        let mut vistos = Vec::new();
        vistos.try_reserve_exact(self.fds.len() + 1).map_err(|_| ENOMEM)?;
        let mut livre = TOTAL;
        for i in self.arquivos() {
            if Some(i) == menos || vistos.contains(&i) { continue; }
            vistos.push(i);
            livre = livre.checked_sub(no(i)?.dados.len()).ok_or(ENOSPC)?;
        }
        Ok(livre)
    }

    pub fn fecha(&self) {
        for d in self.fds.iter().flatten() { solta(*d, true); }
        for i in self.atual.into_iter().chain(self.temporario) {
            guardados::solta(i, true);
        }
    }
}

fn tabela() -> &'static mut Tabela { &mut estado().arquivos }
fn fd(n: u64) -> Resultado<Fd> { tabela().fds.get(n as usize).copied().flatten().ok_or(EBADF) }
pub(super) fn aberto(n: u64) -> Resultado<&'static mut Abertura> {
    let i = fd(n)?.indice;
    abertura(i)
}

/// Quem cria ou fecha um numero precisa da vez: outro fio pode ter escolhido o mesmo, e estar esperando o disco
pub(super) fn com_vez(faz: impl FnOnce() -> Resultado) -> Resultado {
    guardados::entra();
    let r = faz();
    guardados::sai(tarefas::atual().numero);
    r
}
pub(super) fn numero_de(d: Fd) -> Resultado {
    let n = vaga(0).inspect_err(|_| solta(d, false))?;
    tabela().fds[n] = Some(d);
    Ok(n as u64)
}
pub(super) fn com_indice(n: u64) -> Resultado<(usize, Abertura)> { let d = fd(n)?; Ok((d.indice, *abertura(d.indice)?)) }
pub(super) fn fecha_no_exec() { for n in 0..tabela().fds.len() as u64 { if fd(n).is_ok_and(|d| d.fecha) { let _ = fecha(n); } } }

/// Um arquivo do programa, para um exec. Devolve o no, que conta como em uso.
pub(super) fn para_abrir(c: String) -> Resultado<usize> {
    match adquire(c, SO_DELE)? { Tipo::Arquivo(i) => Ok(i), t => { if let Some(i) = t.no() { guardados::solta(i, false); } else { espera::larga(t); } Err(EACCES) } }
}

// Os comandos que o busybox faz. Se ele veio com o programa, cada um deles existe em /bin.
const DO_BUSYBOX: &str = " [ [[ ash awk base64 basename bc bunzip2 bzcat bzip2 cat chgrp chmod chown cksum clear cmp comm cp cut date dd df diff dirname du echo egrep env expand expr factor false fgrep find fold free getopt grep groups gunzip gzip head hexdump hostname id install kill killall less link ln ls md5sum mkdir mktemp more mv nc nl nohup nproc od paste pgrep pidof pkill printenv printf ps pwd readlink realpath rev rm rmdir sed seq sh sha1sum sha256sum sha512sum shuf sleep sort split stat strings stty sum sync tac tail tar tee test time timeout top touch tr tree true truncate tty uname unexpand uniq unlink unxz unzip uptime usleep vi watch wc wget which whoami xargs xxd xzcat yes zcat ";

/// Onde um arquivo que nao e do programa pode estar no disco: com o primeiro da familia, com ele mesmo, ou em /bin
fn junto(c: &str, qual: usize) -> Resultado<Option<String>> {
    let comando = abre::instalado(c);
    let familia = &tarefas::tarefa(tarefas::familia()).linux.as_deref().ok_or(EIO)?.origem;
    let (pasta, resto) = match qual {
        0 => (copia(familia)?, c),
        1 if *familia != estado().origem => (copia(&estado().origem)?, c),
        2 if comando.is_some_and(|n| DO_BUSYBOX.split(' ').any(|p| !p.is_empty() && p == n)) => (copia(familia)?, "/bin/busybox"),
        3 => match comando { Some(n) => (abre::no_disco(n)?, "/programa"), None => return Ok(None) },
        _ => return Ok(None),
    };
    if pasta.is_empty() || resto == "/" { return Ok(None); }
    let mut s = pasta;
    s.try_reserve(resto.len()).map_err(|_| ENOMEM)?;
    s.push_str(resto);
    Ok(Some(s))
}
// O caminho no disco, se e pasta, e o tamanho
fn olha_junto(c: &str) -> Resultado<(String, bool, usize)> {
    for i in 0..4 {
        let Some(onde) = junto(c, i)? else { continue };
        match guardados::pede(Pedido::Olha(copia(&onde)?)) {
            Ok(Resposta::Item(pasta, tam)) => return Ok((onde, pasta, tam)),
            Err(ENOENT) => {}
            Err(e) => return Err(e),
            _ => return Err(EIO),
        }
    }
    Err(ENOENT)
}
/// O arquivo, e a pasta do programa de onde ele veio
pub(super) fn que_veio_junto(c: &str) -> Resultado<(Rc<Imagem>, String)> {
    let (onde, e_pasta, _) = olha_junto(c)?;
    traz_junto(onde, e_pasta)
}
/// O mesmo, so na pasta de um certo programa
pub(super) fn que_veio_com(programa: &str, c: &str) -> Resultado<(Rc<Imagem>, String)> {
    let mut onde = copia(programa)?;
    onde.try_reserve(c.len()).map_err(|_| ENOMEM)?;
    onde.push_str(c);
    match guardados::pede(Pedido::Olha(copia(&onde)?))? { Resposta::Item(pasta, _) => traz_junto(onde, pasta), _ => Err(EIO) }
}
fn traz_junto(onde: String, e_pasta: bool) -> Resultado<(Rc<Imagem>, String)> {
    let pasta = copia(&onde[..onde.bytes().enumerate().filter(|b| b.1 == b'/').nth(1).map_or(onde.len(), |b| b.0)])?;
    if let Some(i) = elf::procura(&onde) { return Ok((i, pasta)); }
    if e_pasta { return Err(EACCES); }
    let Resposta::Bytes(b) = guardados::pede(Pedido::Traz(copia(&onde)?))? else { return Err(EIO) };
    Ok((guarda(onde, b), pasta))
}
pub(super) fn imagem(n: u64) -> Option<Rc<Imagem>> {
    match aberto(n).ok()? { Abertura { tipo: Tipo::Junto(p), marcas, .. } if *marcas & 3 != 1 => espera::imagem(*p), _ => None }
}

pub(super) fn terminal(n: u64) -> Resultado<bool> { Ok(aberto(n)?.tipo == Tipo::Terminal) }
fn vaga(minimo: u64) -> Resultado<usize> {
    if minimo >= MAX_FD as u64 { return Err(EINVAL); }
    let n = (minimo as usize..MAX_FD).find(|&i| tabela().fds.get(i).is_none_or(Option::is_none)).ok_or(EMFILE)?;
    alcanca(n)?;
    Ok(n)
}
fn alcanca(n: usize) -> Resultado<()> {
    let v = &mut tabela().fds;
    if n >= v.len() {
        v.try_reserve(n + 1 - v.len()).map_err(|_| ENOMEM)?;
        v.resize(n + 1, None);
    }
    Ok(())
}
fn fecha_varios(de: u64, ate: u64, marcas: u64) -> Resultado {
    if de > ate || marcas & !6 != 0 { return Err(EINVAL); }
    for n in de..(ate.saturating_add(1)).min(tabela().fds.len() as u64) {
        let Ok(d) = fd(n) else { continue };
        if marcas & 4 != 0 { tabela().fds[n as usize] = Some(Fd { fecha: true, ..d }); } else { let _ = fecha(n); }
    }
    Ok(0)
}

// Quanto cabe e quanto sobra: o que a memoria do computador aguenta
fn espaco(p: u64) -> Resultado {
    let (tudo, livre) = (memoria::total() as u64, memoria::livres() as u64);
    devolve(p, &[0x4D44, QUADRO, tudo, livre, livre, 0, 0, 0, 255, QUADRO, 0, 0, 0, 0, 0])
}

fn pede(c: String, o: Ordem) -> Resultado<Resposta> { guardados::pede(Pedido::Linux(c, o)) }

pub(super) fn copia(s: &str) -> Resultado<String> {
    let mut r = String::new();
    r.try_reserve_exact(s.len()).map_err(|_| ENOMEM)?;
    r.push_str(s);
    Ok(r)
}

fn base(dir: u64) -> Resultado<&'static str> {
    let i = if dir == AT_FDCWD || dir == AT_FDCWD as u32 as u64 {
        let Some(i) = tabela().atual else { return Ok("/") };
        i
    } else {
        let Tipo::Pasta(i) = aberto(dir)?.tipo else { return Err(ENOTDIR) };
        i
    };
    let c = &no(i)?.c;
    if c.is_empty() { return Err(ENOENT); }
    Ok(c)
}

// Le ate o zero sem exigir acesso a pagina seguinte.
pub(super) fn caminho(dir: u64, p: u64) -> Resultado<String> {
    let mut b = [0; CAMINHO_MAX];
    let mut fim = 0;
    loop {
        if fim == b.len() { return Err(ENAMETOOLONG); }
        let a = p.checked_add(fim as u64).ok_or(EFAULT)?;
        let n = (QUADRO - a % QUADRO).min((b.len() - fim) as u64) as usize;
        let parte = &mut b[fim..fim + n];
        le_em(a, parte).ok_or(EFAULT)?;
        if let Some(i) = parte.iter().position(|&c| c == 0) { fim += i; break; }
        fim += n;
    }
    if fim == 0 { return Err(ENOENT); }
    let s = core::str::from_utf8(&b[..fim]).map_err(|_| EINVAL)?;
    let c = junta(if s.starts_with('/') { "/" } else { base(dir)? }, s)?;
    // `/proc/self/fd/13/nome` e o que ha com esse nome na pasta aberta como 13
    let Some((n, resto)) = c.strip_prefix("/proc/self/fd/").and_then(|r| r.split_once('/')) else { return Ok(c) };
    junta(base(n.parse().map_err(|_| ENOENT)?).map_err(|e| if e == EBADF { ENOENT } else { e })?, resto)
}

/// Um caminho que comeca na raiz, sem nada para subir
pub(super) fn resolve(s: &str) -> Resultado<String> { junta("/", s) }

fn junta(raiz: &str, s: &str) -> Resultado<String> {
    let mut r = String::new();
    r.try_reserve_exact(raiz.len().checked_add(s.len() + 1).ok_or(ENAMETOOLONG)?).map_err(|_| ENOMEM)?;
    r.push_str(raiz.trim_end_matches('/'));
    for parte in s.split('/') {
        match parte {
            "" | "." => {}
            ".." => r.truncate(r.rfind('/').unwrap_or(0)),
            nome => {
                if nome.encode_utf16().count() > 200 { return Err(ENAMETOOLONG); }
                if !guardados::parte(nome) || r.is_empty() && disco::comeca_no_disco(nome) { return Err(EINVAL); }
                r.push('/');
                r.push_str(nome);
            }
        }
    }
    if r.len() >= CAMINHO_MAX { return Err(ENAMETOOLONG); }
    if r.is_empty() { r.push('/'); }
    Ok(r)
}

const DISPOSITIVOS: [(&str, Tipo); 5] = [
    ("null", Tipo::Nulo), ("zero", Tipo::Zero), ("tty", Tipo::Terminal),
    ("urandom", Tipo::Sorte), ("random", Tipo::Sorte),
];

/// `/dev/fd/3` e o proprio descritor 3, e o bash usa isso em <(comando)
fn descritor(c: &str) -> Option<u64> {
    match c {
        "/dev/stdin" => return Some(0), "/dev/stdout" => return Some(1), "/dev/stderr" => return Some(2),
        _ => {}
    }
    let n = c.strip_prefix("/dev/fd/").or_else(|| c.strip_prefix("/proc/self/fd/"))?;
    if n.bytes().all(|b| b.is_ascii_digit()) { n.parse().ok() } else { None }
}

fn dispositivo(c: &str) -> Resultado<Option<Tipo>> {
    let Some(n) = c.strip_prefix("/dev/") else { return Ok(None) };
    DISPOSITIVOS.iter().find(|p| p.0 == n).map(|p| Some(p.1)).ok_or(ENOENT)
}

fn sincroniza(i: usize) -> Resultado {
    let n = no(i)?;
    if n.sujo && !n.c.is_empty() { pede(copia(&n.c)?, Ordem::Salvar(i))?; }
    Ok(0)
}

pub(super) fn fecha(n: u64) -> Resultado {
    let d = fd(n)?;
    // Ate o disco responder a tarefa ainda responde pela ultima referencia.
    let mut r = Ok(0);
    let a = abertura(d.indice)?;
    if a.usos == 1 {
        if let Some(i) = a.tipo.no() {
            if no(i)?.usos == 1 { r = sincroniza(i); }
        }
    }
    tabela().fds[n as usize] = None;
    solta(d, r.is_err());
    r
}

fn dup(n: u64, outro: u64, marcas: u64, igual: bool) -> Resultado {
    let d = fd(n)?;
    if marcas & !CLOEXEC != 0 || n == outro && !igual { return Err(EINVAL); }
    if outro >= MAX_FD as u64 { return Err(EBADF); }
    if outro != n {
        alcanca(outro as usize)?;
        if fd(outro).is_ok() { fecha(outro)?; }
        abertura(d.indice)?.usos += 1;
        tabela().fds[outro as usize] = Some(Fd { indice: d.indice, fecha: marcas != 0 });
    }
    Ok(outro)
}

pub(super) fn fcntl(n: u64, op: u64, v: u64) -> Resultado {
    let d = fd(n)?;
    match op {
        0 | 1030 => dup(n, vaga(v)? as u64, if op == 0 { 0 } else { CLOEXEC }, false),
        1 => Ok(d.fecha as u64),
        2 => { tabela().fds[n as usize] = Some(Fd { fecha: v & 1 != 0, ..d }); Ok(0) }
        3 => Ok(aberto(n)?.marcas),
        4 => {
            let a = aberto(n)?;
            let muda = FIM | NAO_ESPERA;
            if v & !(muda | 3 | 0o100000 | PASTA | NAO_SEGUE) != 0 { return Err(EINVAL); }
            a.marcas = (a.marcas & !muda) | (v & muda);
            Ok(0)
        }
        _ => Err(EINVAL),
    }
}

fn adquire(c: String, m: u64) -> Resultado<Tipo> {
    let (cria, trunca) = (m & CRIA != 0, m & TRUNCA != 0);
    let exclusivo = cria && m & EXCL != 0;
    let escrita = m & 3 != 0 || trunca;
    if let Some(t) = dispositivo(&c)? {
        if exclusivo { return Err(EEXIST); }
        if m & PASTA != 0 { return Err(ENOTDIR); }
        return Ok(t);
    }
    if let Some(s) = textos::le_texto(&c) {
        if exclusivo { return Err(EEXIST); }
        if escrita { return Err(EROFS); }
        if m & PASTA != 0 { return Err(ENOTDIR); }
        return espera::texto(s);
    }
    if m & SO_DELE == 0 && (c == abre::EU || c == estado().exe && !estado().origem.is_empty()) {
        if escrita || cria { return Err(26); } // ETXTBSY
        return espera::junto(estado().imagem.clone());
    }
    if (escrita || cria) && !tarefas::atual().guarda { return Err(EROFS); }
    let i = if let Some(i) = guardados::procura(&c) {
        if exclusivo { return Err(EEXIST); }
        let n = no(i)?;
        if n.pasta && (escrita || cria) { return Err(EISDIR); }
        if !n.pasta && m & PASTA != 0 { return Err(ENOTDIR); }
        if !trunca && n.dados.len() > tabela().cabe(Some(i))? { return Err(ENOSPC); }
        if escrita { pede(c, Ordem::Ver(true))?; }
        no(i)?.usos += 1;
        i
    } else if c == "/dev" {
        if exclusivo { return Err(EEXIST); }
        if escrita || cria { return Err(EISDIR); }
        guardados::novo(c, true, Vec::new())?
    } else {
        let cabe = tabela().cabe(None)?;
        tabela().caminho = copia(&c)?;
        let r = pede(c, Ordem::Abrir { cria, exclusivo, escrita, trunca, pasta: m & PASTA != 0, cabe });
        let c = take(&mut tabela().caminho);
        let so_le = matches!(r, Err(ENOENT)) && !cria && !escrita;
        if so_le && m & SO_DELE == 0 && PASTAS_DE_LINUX.contains(&c.as_str()) { return Ok(Tipo::Pasta(guardados::novo(c, true, Vec::new())?)); }
        if so_le && m & (PASTA | SO_DELE) == 0 { return espera::junto(que_veio_junto(&c)?.0); }
        let Resposta::Aberto(pasta, dados) = r? else { return Err(EIO) };
        guardados::novo(c, pasta, dados)?
    };
    let n = no(i)?;
    if trunca { n.dados = Vec::new(); n.sujo = true; }
    Ok(if n.pasta { Tipo::Pasta(i) } else { Tipo::Arquivo(i) })
}

fn abre(dir: u64, p: u64, m: u64) -> Resultado {
    let m = if m & SO_O_LUGAR != 0 { m & (PASTA | NAO_SEGUE | CLOEXEC) } else { m & !SEM_EFEITO };
    // O_NOCTTY e O_LARGEFILE nao mudam nada aqui. Nao ha links no FAT.
    if m & !(3 | CRIA | EXCL | 0o400 | TRUNCA | FIM | NAO_ESPERA | 0o100000 | PASTA | NAO_SEGUE | CLOEXEC) != 0
        || m & 3 == 3 || m & (PASTA | CRIA) == (PASTA | CRIA) { return Err(EINVAL); }
    let n = vaga(0)?;
    let c = caminho(dir, p)?;
    let mut c = c;
    if let Some(d) = descritor(&c) {
        if let Some(Tipo::Pasta(i)) = aberto(d).ok().map(|a| a.tipo) { c = copia(&no(i)?.c)?; }
    }
    if let Some(d) = descritor(&c) { return dup(d, n as u64, m & CLOEXEC, false).map_err(|e| if e == EBADF { ENOENT } else { e }); }
    let tipo = adquire(c, m)?;
    let marcas = m & (3 | FIM | NAO_ESPERA | PASTA | NAO_SEGUE | 0o100000);
    match inclui(tipo, marcas, m & CLOEXEC != 0) {
        Ok(d) => tabela().fds[n] = Some(d),
        Err(e) => {
            if let Some(i) = tipo.no() { guardados::solta(i, true); } else { espera::larga(tipo); }
            return Err(e);
        }
    }
    Ok(n as u64)
}

pub(super) fn para_mapa(n: u64) -> Resultado<usize> {
    let a = aberto(n)?;
    if a.marcas & 3 == 1 { return Err(EACCES); }
    match a.tipo { Tipo::Arquivo(i) => Ok(i), _ => Err(19) }
}

fn busca(n: u64, onde: u64, de: u64) -> Resultado {
    let a = aberto(n)?;
    let fim = match a.tipo {
        Tipo::Arquivo(i) => no(i)?.dados.len() as u64,
        Tipo::Pasta(_) => 0,
        Tipo::Texto(p) | Tipo::Junto(p) => espera::tamanho(p),
        Tipo::Nulo | Tipo::Zero | Tipo::Sorte => return Ok(0),
        _ => return Err(ESPIPE),
    };
    let base = match de { 0 => 0, 1 => a.pos, 2 => fim, _ => return Err(EINVAL) };
    a.pos = base.checked_add_signed(onde as i64).filter(|&v| v <= i64::MAX as u64).ok_or(EINVAL)?;
    Ok(a.pos)
}

// Ao crescer, cabe tambem na conta das outras tarefas que abriram esse no.
fn tamanho(i: usize, tam: u64) -> Resultado {
    if tam > i64::MAX as u64 { return Err(EINVAL); }
    if tam > ARQUIVO_MAX as u64 { return Err(EFBIG); }
    let tam = tam as usize;
    let antes = no(i)?.dados.len();
    if tam > antes {
        for e in tarefas::todas().filter_map(|t| t.linux.as_deref()) {
            if e.arquivos.arquivos().any(|k| k == i) && tam > e.arquivos.cabe(Some(i))? { return Err(ENOSPC); }
        }
        no(i)?.dados.try_reserve_exact(tam - antes).map_err(|_| ENOMEM)?;
        while no(i)?.dados.len() < tam {
            let n = no(i)?;
            let fim = tam.min(n.dados.len() + MAX as usize);
            n.dados.resize(fim, 0);
            n.sujo = !n.c.is_empty();
            if fim < tam { pausa(); }
        }
    } else if tam < antes {
        // truncate tambem devolve a memoria, sem shrink_to_fit infalivel.
        let mut v = Vec::new();
        v.try_reserve_exact(tam).map_err(|_| ENOMEM)?;
        v.extend_from_slice(&no(i)?.dados[..tam]);
        no(i)?.dados = v;
    }
    let n = no(i)?;
    n.sujo = !n.c.is_empty();
    Ok(0)
}

fn trunca(c: String, tam: u64) -> Resultado {
    if tam > i64::MAX as u64 { return Err(EINVAL); }
    if tam > ARQUIVO_MAX as u64 { return Err(EFBIG); }
    let Tipo::Arquivo(i) = adquire(c, 1 | if tam == 0 { TRUNCA } else { 0 })? else { return Err(EINVAL) };
    tabela().temporario = Some(i);
    let r = tamanho(i, tam).and_then(|_| sincroniza(i));
    tabela().temporario = None;
    guardados::solta(i, false);
    r
}

fn ftrunca(n: u64, tam: u64) -> Resultado {
    let a = aberto(n)?;
    if a.marcas & 3 == 0 { return Err(EINVAL); }
    let Tipo::Arquivo(i) = a.tipo else { return Err(EINVAL) };
    tamanho(i, tam)
}

// Guarde uma copia dos iovec: um readv pode escrever por cima deles.
pub(super) fn vetores(p: u64, tam: u64, vetor: bool, grava: bool, max: u64) -> Resultado {
    let n = if vetor { tam } else { 1 };
    if n > 1024 { return Err(EINVAL); }
    if vetor { confere(p, n.checked_mul(16).ok_or(EINVAL)?, false).ok_or(EFAULT)?; }
    let v = &mut fio().vetores;
    v.clear();
    v.try_reserve_exact(n as usize).map_err(|_| ENOMEM)?;
    let mut total = 0u64;
    for i in 0..n {
        let [a, k] = if vetor { numeros(p.checked_add(i * 16).ok_or(EFAULT)?)? } else { [p, tam] };
        total = total.checked_add(k).ok_or(EINVAL)?;
        if total > i64::MAX as u64 { return Err(EINVAL); }
        if total > max { return Err(if grava && max == ARQUIVO_MAX as u64 { EFBIG } else { EINVAL }); }
        confere(a, k, !grava).ok_or(EFAULT)?;
        if k != 0 { v.push([a, k]); }
    }
    Ok(total)
}

fn transfere(n: u64, p: u64, tam: u64, grava: bool, vetor: bool, pos: Option<u64>) -> Resultado {
    let a = *aberto(n)?;
    if a.marcas & 3 == if grava { 0 } else { 1 } { return Err(EBADF); }
    if let Tipo::Pasta(_) = a.tipo { return Err(EISDIR); }
    if pos.is_some_and(|v| v > i64::MAX as u64) { return Err(EINVAL); }
    let especial = matches!(a.tipo, Tipo::Cano(..) | Tipo::Conta(_) | Tipo::Relogio(_) | Tipo::Lista(_) | Tipo::Rede(..));
    if pos.is_some() && (especial || a.tipo == Tipo::Terminal) { return Err(ESPIPE); }
    let max = if matches!(a.tipo, Tipo::Arquivo(_)) { ARQUIVO_MAX as u64 } else if especial { LIMITE } else { MAX };
    let mut total = vetores(p, tam, vetor, grava, max)?;
    if total == 0 { return Ok(0); }
    if let Tipo::Texto(t) | Tipo::Junto(t) = a.tipo {
        let k = espera::le_texto(t, pos.unwrap_or(a.pos), total)?;
        if pos.is_none() { aberto(n)?.pos += k; }
        return Ok(k);
    }
    if especial { return espera::transfere(a.tipo, a.marcas, total, grava); }
    let mut de = pos.unwrap_or(a.pos);
    if let Tipo::Arquivo(i) = a.tipo {
        let fim = no(i)?.dados.len() as u64;
        if grava {
            if a.marcas & FIM != 0 { de = fim; }
            let novo = de.checked_add(total).ok_or(EFBIG)?;
            if novo > ARQUIVO_MAX as u64 { return Err(EFBIG); }
            if novo > fim { tamanho(i, novo)?; }
        } else { total = total.min(fim.saturating_sub(de)); }
    }
    let mut feito = 0;
    for k in 0..fio().vetores.len() {
        let [p, tam] = fio().vetores[k];
        let mut dentro = 0;
        while dentro < tam && feito < total {
            let pedaco = (tam - dentro).min(total - feito).min(64 << 10);
            let aqui = p.checked_add(dentro).ok_or(EFAULT)?;
            let quantos = match a.tipo {
                Tipo::Arquivo(i) => {
                    let inicio = de.checked_add(feito).ok_or(EFBIG)? as usize;
                    let fim = inicio.checked_add(pedaco as usize).ok_or(EFBIG)?;
                    let arq = no(i)?;
                    let b = arq.dados.get_mut(inicio..fim).ok_or(EIO)?;
                    if grava {
                        le_em(aqui, b).ok_or(EFAULT)?;
                        arq.sujo = !arq.c.is_empty();
                    } else { poe(aqui, b)?; }
                    pedaco
                }
                Tipo::Terminal if grava => escreve(aqui, pedaco)?,
                Tipo::Terminal => {
                    return teclado(aqui, pedaco, a.marcas);
                }
                _ if grava => pedaco,
                Tipo::Nulo => return Ok(0),
                Tipo::Zero => {
                    const ZEROS: [u8; 4096] = [0; 4096];
                    let r = pedaco.min(QUADRO);
                    poe(aqui, &ZEROS[..r as usize])?;
                    r
                }
                Tipo::Sorte => aleatorio(aqui, pedaco, 0)?,
                _ => return Err(EISDIR),
            };
            feito += quantos;
            dentro += quantos;
            if feito < total { pausa(); }
        }
    }
    if pos.is_none() && matches!(a.tipo, Tipo::Arquivo(_)) { aberto(n)?.pos = de.checked_add(feito).ok_or(EINVAL)?; }
    Ok(feito)
}

fn sync() -> Resultado {
    let mut r = Ok(0);
    for k in 0..tabela().fds.len() {
        if let Ok(Tipo::Arquivo(i)) = aberto(k as u64).map(|a| a.tipo) {
            if let Err(e) = sincroniza(i) { r = Err(e); }
        }
    }
    r
}

struct Item { modo: u64, tam: u64, numero: u64, aparelho: u64, links: u64 }

fn numero(c: &str) -> u64 {
    c.bytes().fold(5381u64, |h, b| h.wrapping_mul(33).wrapping_add(b.to_ascii_lowercase() as u64)).max(2)
}

fn item(pasta: bool, tam: usize, numero: u64) -> Item {
    // O FAT nao diz quem pode ser aberto como programa: todos
    let modo = if pasta { 0o40755 } else { 0o100755 };
    Item { modo, tam: tam as u64, numero, aparelho: 0, links: if pasta { 2 } else { 1 } }
}

fn do_tipo(t: Tipo) -> Resultado<Item> {
    if let Some(i) = t.no() {
        let n = no(i)?;
        let mut a = item(n.pasta, n.dados.len(), numero(&n.c));
        if n.c.is_empty() { a.links = 0; }
        return Ok(a);
    }
    if let Tipo::Junto(p) = t { let n = espera::imagem(p).map_or(6, |i| if i.caminho.is_empty() { Rc::as_ptr(&i) as u64 } else { numero(&i.caminho) }); return Ok(item(false, espera::tamanho(p) as usize, n)); }
    if let Some(modo) = match t { Tipo::Cano(Some(_), Some(_)) | Tipo::Rede(..) => Some(0o140777), Tipo::Texto(_) => Some(0o100444), Tipo::Cano(..) => Some(0o10600), Tipo::Conta(_) | Tipo::Relogio(_) | Tipo::Lista(_) => Some(0o600), _ => None } {
        // Dois canos diferentes tem numeros diferentes, senao o diff acha que sao o mesmo arquivo
        let numero = match t { Tipo::Cano(Some(p), _) | Tipo::Cano(_, Some(p)) | Tipo::Conta(p) | Tipo::Relogio(p) | Tipo::Lista(p) => p.serie, Tipo::Rede(s, _) => s, _ => 0 };
        return Ok(Item { modo, tam: 0, numero: numero.wrapping_add(1 << 32), aparelho: 0, links: 1 });
    }
    let (numero, aparelho) = match t {
        Tipo::Terminal => (1, 0x500), Tipo::Nulo => (2, 0x103),
        Tipo::Zero => (3, 0x105), _ => (4, 0x109),
    };
    Ok(Item { modo: 0o20600, tam: 0, numero, aparelho, links: 1 })
}

fn ve(dir: u64, p: u64, marcas: u64, escrita: bool) -> Resultado<Item> {
    if marcas & AT_EMPTY_PATH != 0 && (p == 0 || le::<1>(p)?[0] == 0) {
        if dir as i32 != -100 { return do_tipo(aberto(dir)?.tipo); }
        return Ok(item(true, 0, numero(base(dir)?)));
    }
    let c = caminho(dir, p)?;
    if let Some(d) = descritor(&c) { return do_tipo(aberto(d).map_err(|_| ENOENT)?.tipo); }
    if let Some(t) = dispositivo(&c)? { return do_tipo(t); }
    let mut ino = numero(&c);
    if textos::existe(&c) { return if escrita { Err(EROFS) } else { do_tipo(Tipo::Texto(Ponta::NENHUMA)) }; }
    if c == "/dev" { return if escrita { Err(EROFS) } else { Ok(item(true, 0, ino)) }; }
    if !escrita {
        if let Some(i) = guardados::procura(&c) { return do_tipo(Tipo::Arquivo(i)); }
    }
    if c == abre::EU && !escrita { return Ok(item(false, estado().imagem.dados.len(), 6)); }
    // Os programas instalados aparecem em /bin, e o que veio com o programa aparece no lugar, sem poder ser mudado
    let nome = if escrita { String::new() } else { copia(&c)? };
    let virtual_ = PASTAS_DE_LINUX.contains(&c.as_str());
    let r = match pede(c, Ordem::Ver(escrita)) {
        Err(ENOENT) if virtual_ && !escrita => return Ok(item(true, 0, ino)),
        Err(ENOENT) if !escrita => olha_junto(&nome).map(|(onde, p, t)| { ino = numero(&onde); Resposta::Item(p, t) }),
        r => r,
    };
    let Resposta::Item(pasta, tam) = r? else { return Err(EIO) };
    Ok(item(pasta, tam, ino))
}

fn informa(a: Item, p: u64, estendido: bool) -> Resultado {
    fita::achou(a.numero, a.links, a.tam);
    let mut v = [0; 32];
    let blocos = a.tam.div_ceil(512);
    if estendido {
        // statx, sem hora de criacao nem atributos especiais.
        v[..7].copy_from_slice(&[0x7ff | QUADRO << 32, 0, a.links | 1000 << 32,
            1000 | a.modo << 32, a.numero, a.tam, blocos]);
        v[16] = a.aparelho >> 8 | (a.aparelho & 255) << 32;
        v[17] = 1 << 32;
        devolve(p, &v)
    } else {
        v[..9].copy_from_slice(&[1, a.numero, a.links, a.modo | 1000 << 32, 1000, a.aparelho, a.tam, QUADRO, blocos]);
        devolve(p, &v[..18])
    }
}

fn stat(dir: u64, nome: u64, p: u64, marcas: u64, x: bool) -> Resultado {
    let aceita = AT_EMPTY_PATH | 0x100 | 0x800 | if x { 0x6000 } else { 0 };
    if marcas & !aceita != 0 || marcas & 0x6000 == 0x6000 { return Err(EINVAL); }
    confere(p, if x { 256 } else { 144 }, true).ok_or(EFAULT)?;
    informa(ve(dir, nome, marcas, false)?, p, x)
}

fn acesso(dir: u64, p: u64, modo: u64, marcas: u64) -> Resultado {
    if modo & !7 != 0 || marcas & !(AT_EMPTY_PATH | 0x300) != 0 { return Err(EINVAL); }
    let a = ve(dir, p, marcas, modo & 2 != 0)?;
    if modo & 1 != 0 && a.modo & 0o111 == 0 { return Err(EACCES); }
    Ok(0)
}

fn atual(p: u64, tam: u64) -> Resultado {
    let c = base(AT_FDCWD)?;
    let n = c.len().checked_add(1).ok_or(EINVAL)? as u64;
    if tam < n { return Err(34); } // ERANGE
    confere(p, n, true).ok_or(EFAULT)?;
    poe(p, c.as_bytes())?;
    poe(p.checked_add(n - 1).ok_or(EFAULT)?, &[0])?;
    Ok(n)
}

fn entra(i: usize) -> Resultado {
    if let Some(velha) = tabela().atual.replace(i) { guardados::solta(velha, false); }
    Ok(0)
}

fn chdir(p: u64) -> Resultado {
    let Tipo::Pasta(i) = adquire(caminho(AT_FDCWD, p)?, PASTA)? else { return Err(ENOTDIR) };
    entra(i)
}

fn fchdir(n: u64) -> Resultado {
    let Tipo::Pasta(i) = aberto(n)?.tipo else { return Err(ENOTDIR) };
    no(i)?.usos += 1;
    entra(i)
}

fn lista(n: u64, p: u64, tam: u64) -> Resultado {
    let a = *aberto(n)?;
    let Tipo::Pasta(i) = a.tipo else { return Err(ENOTDIR) };
    if tam > i32::MAX as u64 { return Err(EINVAL); }
    confere(p, tam, true).ok_or(EFAULT)?;
    let dev = no(i)?.c == "/dev";
    if !dev {
        let Resposta::Pasta(v) = pede(copia(&no(i)?.c)?, Ordem::Listar)? else { return Err(EIO) };
        tabela().lista = v;
    }
    let r = entradas(n, p, tam, a.pos as usize, dev);
    tabela().lista = Vec::new();
    r
}

fn entradas(n: u64, p: u64, tam: u64, inicio: usize, dev: bool) -> Resultado {
    let mut total = 0u64;
    let fim = 2 + if dev { DISPOSITIVOS.len() } else { tabela().lista.len() };
    for i in inicio..fim {
        if i != inicio && i % 128 == 0 { pausa(); }
        let (nome, tipo) = match i {
            0 => (".", 4), 1 => ("..", 4),
            _ if dev => (DISPOSITIVOS[i - 2].0, 2),
            _ => {
                let a = &tabela().lista[i - 2];
                (a.nome.as_str(), if a.pasta { 4 } else { 8 })
            }
        };
        let mut b = [0u8; 624]; // ate 200 unidades UTF-16 em UTF-8
        let tamanho = (20 + nome.len()).next_multiple_of(8);
        if tamanho > b.len() { return Err(EIO); }
        if tamanho as u64 > tam - total {
            if total == 0 { return Err(EINVAL); }
            break;
        }
        b[..8].copy_from_slice(&numero(nome).to_le_bytes());
        b[8..16].copy_from_slice(&((i + 1) as u64).to_le_bytes());
        b[16..18].copy_from_slice(&(tamanho as u16).to_le_bytes());
        b[18] = tipo;
        b[19..19 + nome.len()].copy_from_slice(nome.as_bytes());
        poe(p.checked_add(total).ok_or(EFAULT)?, &b[..tamanho])?;
        total += tamanho as u64;
        aberto(n)?.pos = (i + 1) as u64;
    }
    Ok(total)
}

fn altera(dir: u64, p: u64, o: Ordem) -> Resultado {
    let c = caminho(dir, p)?;
    if !tarefas::atual().guarda { return Err(EROFS); }
    if c == "/" && matches!(o, Ordem::Criar) { return Err(EEXIST); }
    pede(c, o)?;
    Ok(0)
}

fn muda(dir: u64, de: u64, outro: u64, para: u64, marcas: u64) -> Resultado {
    if marcas & !1 != 0 { return Err(EINVAL); }
    let (a, b) = (caminho(dir, de)?, caminho(outro, para)?);
    pede(a, Ordem::Mudar(b, marcas != 0))?;
    Ok(0)
}

fn link(dir: u64, p: u64, saida: u64, tam: u64) -> Resultado {
    if tam == 0 || tam > i32::MAX as u64 { return Err(EINVAL); }
    confere(saida, tam, true).ok_or(EFAULT)?;
    let c = caminho(dir, p)?;
    // Para onde um descritor aponta: e assim que muitos programas descobrem o nome inteiro de uma pasta
    let aponta = if c == "/proc/self/cwd" { Some(copia(base(AT_FDCWD)?)?) } else if let Some(d) = descritor(&c) {
        let t = aberto(d).map_err(|_| ENOENT)?.tipo;
        Some(match t.no() {
            Some(i) => copia(&no(i)?.c)?,
            None => { let n = do_tipo(t)?.numero; match t { Tipo::Terminal => copia("/dev/tty")?, Tipo::Nulo => copia("/dev/null")?, Tipo::Cano(..) => format!("pipe:[{n}]"), Tipo::Rede(..) => format!("socket:[{n}]"), _ => return Err(ENOENT) } }
        })
    } else { None };
    if let Some(s) = aponta {
        let n = s.len().min(tam as usize);
        poe(saida, &s.as_bytes()[..n])?;
        return Ok(n as u64);
    }
    if c == abre::EU {
        let n = estado().exe.len().min(tam as usize);
        poe(saida, &estado().exe.as_bytes()[..n])?;
        return Ok(n as u64);
    }
    ve(dir, p, 0, false)?;
    Err(EINVAL)
}

fn aplica(q: &Quadro) -> Resultado {
    let (a, b, c, d, e) = (q.rdi, q.rsi, q.rdx, q.r10, q.r8);
    match q.rax {
        0 | 1 | 17..=20 => transfere(a, b, c, matches!(q.rax, 1 | 18 | 20), q.rax >= 19, matches!(q.rax, 17 | 18).then_some(d)),
        2 => abre(AT_FDCWD, a, b),
        3 => fecha(a),
        4 | 6 => stat(AT_FDCWD, a, b, 0, false),
        5 => informa(do_tipo(aberto(a)?.tipo)?, b, false),
        8 => busca(a, b, c),
        9 => so_um(|| mmap(a, b, c, d, e, q.r9)),
        21 => acesso(AT_FDCWD, a, b, 0),
        32 => fcntl(a, 0, 0),
        33 => dup(a, b, 0, true),
        40 => Err(EINVAL), // sendfile
        // preadv2 e pwritev2. Posicao -1: de onde o arquivo parou
        295 | 296 => transfere(a, b, c, q.rax == 296, true, Some(d)),
        327 | 328 if q.r9 & !0x1F == 0 => transfere(a, b, c, q.rax == 328, true, (d != u64::MAX).then_some(d)),
        327 | 328 => Err(95), // EOPNOTSUPP
        // inotify: nao ha como avisar de mudancas. Quem pede sabe olhar de tempos em tempos.
        253 | 294 => Err(EMFILE),
        72 => fcntl(a, b, c),
        73 | 91 => { fd(a)?; Ok(0) } // flock, fchmod
        74 | 75 => match aberto(a)?.tipo {
            Tipo::Arquivo(i) => sincroniza(i), Tipo::Pasta(_) => Ok(0), _ => Err(EINVAL),
        }
        76 => trunca(caminho(AT_FDCWD, a)?, b),
        77 => ftrunca(a, b),
        79 => atual(a, b),
        80 => chdir(a),
        81 => fchdir(a),
        82 => muda(AT_FDCWD, a, AT_FDCWD, b, 0),
        83 => altera(AT_FDCWD, a, Ordem::Criar),
        84 => altera(AT_FDCWD, a, Ordem::Apagar(true)),
        // Donos nao mudam, e a FAT nao tem ligacoes entre arquivos
        86 | 88 | 265 | 266 => Err(EPERM),
        92 | 94 => acesso(AT_FDCWD, a, 0, 0),
        93 => { fd(a)?; Ok(0) }
        260 => if e & 0x1000 != 0 { fd(a)?; Ok(0) } else { acesso(a, b, 0, 0) },
        137 => { ve(AT_FDCWD, a, 0, false)?; espaco(b) }
        138 => { fd(a)?; espaco(b) }
        436 => fecha_varios(a, b, c),
        85 => abre(AT_FDCWD, a, CRIA | TRUNCA | 1),
        87 => altera(AT_FDCWD, a, Ordem::Apagar(false)),
        89 => link(AT_FDCWD, a, b, c),
        90 => acesso(AT_FDCWD, a, 0, 0),
        95 => Ok(core::mem::replace(&mut tabela().mascara, a & 0o777)),
        97 => limite(0, a, 0, b),
        162 => sync(),
        217 => lista(a, b, c),
        257 => abre(a, b, c),
        258 => altera(a, b, Ordem::Criar),
        262 => stat(a, b, c, d, false),
        263 if c & !0x200 == 0 => altera(a, b, Ordem::Apagar(c != 0)),
        263 => Err(EINVAL),
        264 => muda(a, b, c, d, 0),
        267 => link(a, b, c, d),
        268 => acesso(a, b, 0, 0),
        269 => acesso(a, b, c, 0),
        280 => {
            if c != 0 { confere(c, 32, false).ok_or(EFAULT)?; }
            if b == 0 { fd(a)?; Ok(0) } else { acesso(a, b, 0, d) }
        }
        292 => dup(a, b, c, false),
        316 => muda(a, b, c, d, e),
        326 => Err(ENOSYS), // copy_file_range
        332 if d & 0x8000_0000 == 0 => stat(a, b, e, c, true),
        332 => Err(EINVAL),
        439 => acesso(a, b, c, d),
        n => falta(n),
    }
}

pub(super) fn executa(q: &Quadro) -> Resultado {
    if matches!(q.rax, 2 | 257) {
        let (dir, p) = if q.rax == 2 { (AT_FDCWD, q.rdi) } else { (q.rdi, q.rsi) };
        if caminho(dir, p)? == textos::NOMES { rede::espera_rede(); }
    }
    // Nunca segure a vez dos arquivos enquanto espera uma letra.
    if matches!(q.rax, 0 | 1 | 17..=20 | 295 | 296 | 327 | 328) && !matches!(aberto(q.rdi)?.tipo, Tipo::Arquivo(_)) {
        return aplica(q);
    }
    let antes = interrupcoes::agora();
    guardados::entra();
    let quem = tarefas::atual().numero;
    let texto = fita::pedido(q);
    let r = aplica(q);
    fita::poe(antes, quem, texto, &r);
    guardados::sai(quem);
    r
}

// SO NO RAMO DE TESTE: o que os programas pediram dos arquivos
pub mod fita {
    use super::*;
    static mut FITA: alloc::collections::VecDeque<String> = alloc::collections::VecDeque::new();
    static mut ACHOU: (u64, u64, u64) = (0, 0, 0);
    fn fita() -> &'static mut alloc::collections::VecDeque<String> { unsafe { &mut *core::ptr::addr_of_mut!(FITA) } }
    pub fn achou(ino: u64, links: u64, tam: u64) { unsafe { ACHOU = (ino, links, tam); } }
    fn nome(p: u64) -> String {
        let mut v = Vec::new();
        let mut b = [0u8; 1];
        while v.len() < 200 && le_em(p + v.len() as u64, &mut b).is_some() && b[0] != 0 { v.push(b[0]); }
        String::from_utf8_lossy(&v).into_owned()
    }
    pub fn pedido(q: &Quadro) -> String {
        achou(0, 0, 0);
        let (a, b, c, d) = (q.rdi, q.rsi, q.rdx, q.r10);
        match q.rax {
            2 | 4 | 6 | 21 | 76 | 80 | 83 | 84 | 87 | 89 | 137 => format!("{} {:?} {b:#x}", q.rax, nome(a)),
            82 => format!("82 {:?} {:?}", nome(a), nome(b)),
            264 | 316 => format!("{} {} {:?} {} {:?}", q.rax, a as i32, nome(b), c as i32, nome(d)),
            257 | 258 | 262 | 263 | 267 | 269 | 280 | 332 | 439 => format!("{} {} {:?} {c:#x} {d:#x}", q.rax, a as i32, nome(b)),
            n => format!("{n} {:#x} {b:#x} {c:#x}", a),
        }
    }
    pub fn poe(antes: u64, quem: u64, texto: String, r: &Resultado) {
        let a = unsafe { ACHOU };
        let extra = if a.1 != 0 { format!(" ino={:x} links={} tam={}", a.0, a.1, a.2) } else { String::new() };
        if fita().len() >= 12000 { fita().pop_front(); }
        fita().push_back(format!("{antes}-{} p{} n{quem} {texto} = {r:?}{extra}", interrupcoes::agora(), tarefas::programa().numero));
    }
    pub fn mostra() { for l in fita().iter() { diz!("{l}"); } diz!("fim da fita"); *fita() = Default::default(); }
}
