// execve: o programa que chama da lugar a outro. O novo e montado ao lado do velho, e so entra se couber e estiver
// inteiro. O caminho e o do mundo do programa: a pasta de dados dele e, em /bin, os programas instalados.
use super::*;
use crate::kernel::{disco, guardados::{self, no, Pedido, Resposta}, programa};
use alloc::string::String;

const ENOENT: i64 = 2;
const E2BIG: i64 = 7;
const ENOEXEC: i64 = 8;
const EAGAIN: i64 = 11;
const TEXTOS_MAX: usize = 128 << 10;
const QUANTOS_MAX: usize = 1024;
/// O caminho do proprio programa
pub const EU: &str = "/proc/self/exe";

/// Varios textos seguidos, cada um com um zero no fim
#[derive(Default)]
pub struct Lista { pub bytes: Vec<u8>, pub quantos: usize }
impl Lista {
    pub fn poe(&mut self, s: &[u8]) -> Resultado<()> {
        if self.quantos >= QUANTOS_MAX || self.bytes.len() + s.len() >= TEXTOS_MAX { return Err(E2BIG); }
        self.bytes.try_reserve(s.len() + 1).map_err(|_| ENOMEM)?;
        self.bytes.extend_from_slice(s);
        self.bytes.push(0);
        self.quantos += 1;
        Ok(())
    }
    pub fn cada(&self) -> impl Iterator<Item = &[u8]> { self.bytes.split(|&b| b == 0).take(self.quantos) }

    // Do programa: um vetor de enderecos que acaba em zero
    fn le(p: u64) -> Resultado<Self> {
        let mut l = Self::default();
        if p == 0 { return Ok(l); }
        loop {
            let [a] = numeros(p.checked_add(l.quantos as u64 * 8).ok_or(EFAULT)?)?;
            if a == 0 { return Ok(l); }
            if l.quantos >= QUANTOS_MAX { return Err(E2BIG); }
            let mut b = [0; 256];
            let mut a = a;
            loop {
                let n = (QUADRO - a % QUADRO).min(b.len() as u64) as usize;
                le_em(a, &mut b[..n]).ok_or(EFAULT)?;
                let fim = b[..n].iter().position(|&c| c == 0);
                let parte = &b[..fim.unwrap_or(n)];
                if l.bytes.len() + parte.len() >= TEXTOS_MAX { return Err(E2BIG); }
                l.bytes.try_reserve(parte.len() + 1).map_err(|_| ENOMEM)?;
                l.bytes.extend_from_slice(parte);
                if fim.is_some() { break; }
                a = a.checked_add(n as u64).ok_or(EFAULT)?;
            }
            l.bytes.push(0);
            l.quantos += 1;
        }
    }
}

/// O que um exec em andamento ja juntou. Fica com o programa, que pode ser parado enquanto o disco trabalha.
#[derive(Default)]
pub struct Abrindo { args: Lista, ambiente: Lista, exe: String, origem: String, bytes: Vec<u8>, arquivo: Option<usize> }

/// O nome de um programa instalado, se o caminho for o de um. So a pasta `programas` e olhada.
pub fn instalado(c: &str) -> Option<&str> {
    c.strip_prefix("/usr").unwrap_or(c).strip_prefix("/bin/").filter(|n| guardados::parte(n) && !disco::comeca_no_disco(n))
}
pub fn no_disco(nome: &str) -> Resultado<String> {
    let mut s = String::new();
    s.try_reserve_exact(10 + nome.len()).map_err(|_| ENOMEM)?;
    s.push_str("programas/");
    s.push_str(nome);
    Ok(s)
}

fn abrindo() -> &'static mut Abrindo { estado().processo.abrindo.get_or_insert_with(Default::default) }
fn larga_arquivo() { if let Some(i) = abrindo().arquivo.take() { guardados::solta(i, false); } }
fn conteudo() -> Resultado<&'static [u8]> {
    match abrindo().arquivo { Some(i) => Ok(&no(i)?.dados), None => Ok(&abrindo().bytes) }
}

// Poe o arquivo na memoria do kernel
fn busca() -> Resultado<()> {
    let a = abrindo();
    let e = estado();
    a.origem = if a.exe == EU || a.exe == e.exe && !e.origem.is_empty() {
        a.exe = arquivos::copia(&e.exe)?;
        arquivos::copia(&e.origem)?
    } else { String::new() };
    if a.origem.is_empty() {
        match arquivos::para_abrir(arquivos::copia(&a.exe)?) {
            Ok(i) => { abrindo().arquivo = Some(i); return Ok(()); }
            Err(ENOENT) => abrindo().origem = no_disco(instalado(&abrindo().exe).ok_or(ENOENT)?)?,
            Err(e) => return Err(e),
        }
    }
    let Resposta::Bytes(b) = guardados::pede(Pedido::Programa(arquivos::copia(&abrindo().origem)?))? else { return Err(EIO) };
    abrindo().bytes = b;
    Ok(())
}

// `#!/bin/sh -e`: quem abre e o interprete, e o arquivo vira um argumento dele
fn interprete() -> Resultado<bool> {
    let dados = conteudo()?;
    let Some(resto) = dados.strip_prefix(b"#!") else { return Ok(false) };
    let linha = resto[..resto.len().min(255)].split(|&b| b == b'\n').next().unwrap_or(b"");
    let linha = core::str::from_utf8(linha).map_err(|_| ENOEXEC)?.trim();
    let (quem, arg) = linha.split_once([' ', '\t']).unwrap_or((linha, ""));
    if !quem.starts_with('/') { return Err(ENOEXEC); }
    let mut args = Lista::default();
    args.poe(quem.as_bytes())?;
    if !arg.trim().is_empty() { args.poe(arg.trim().as_bytes())?; }
    let a = abrindo();
    args.poe(a.exe.as_bytes())?;
    for v in a.args.cada().skip(1) { args.poe(v)?; }
    let quem = arquivos::resolve(quem)?;
    larga_arquivo();
    let a = abrindo();
    (a.args, a.exe, a.bytes) = (args, quem, Vec::new());
    Ok(true)
}

fn prepara(dir: u64, p: u64, args: u64, ambiente: u64) -> Resultado<()> {
    let (args, ambiente) = (Lista::le(args)?, Lista::le(ambiente)?);
    if args.bytes.len() + ambiente.bytes.len() > TEXTOS_MAX { return Err(E2BIG); }
    let exe = arquivos::caminho(dir, p)?;
    *abrindo() = Abrindo { args, ambiente, exe, ..Default::default() };
    if abrindo().args.quantos == 0 { let nome = arquivos::copia(&abrindo().exe)?; abrindo().args.poe(nome.as_bytes())?; }
    busca()?;
    if interprete()? {
        busca()?;
        if conteudo()?.starts_with(b"#!") { return Err(ENOEXEC); }
    }
    Ok(())
}

// Sem nenhuma troca de tarefa no meio: a faixa dos programas esta com a memoria nova
fn monta() -> Resultado<(u64, u64)> {
    let dados = conteudo()?;
    let a = abrindo();
    let semente = hmac(&estado().sorte, &[b"exec"]);
    estado().sorte = hmac(&estado().sorte, &[b"depois do exec"]);
    let velha = unsafe { paginas::troca_espaco(paginas::Espaco::VAZIO) };
    let pronto = programa::carrega_linux(dados).and_then(|(inicio, tabela, n)|
        Some((inicio, pilha(&a.args, &a.ambiente, &a.exe, inicio, tabela, n, &semente[..16])?)));
    let Some(r) = pronto else {
        unsafe { paginas::limpa_usuario(); paginas::troca_espaco(velha); }
        return Err(if paginas::apertado() { ENOMEM } else { ENOEXEC });
    };
    tarefas::assume_memoria(velha, MONTE);
    Ok(r)
}

pub fn execve(q: &mut Quadro) -> Resultado {
    let (dir, p, args, ambiente, marcas) = if q.rax == 59 { (arquivos::AT_FDCWD, q.rdi, q.rsi, q.rdx, 0) } else { (q.rdi, q.rsi, q.rdx, q.r10, q.r8) };
    if marcas & !0x100 != 0 { return Err(EINVAL); }
    // Quem abre e sempre o primeiro fio: e dele o numero do processo
    if tarefas::atual().numero != tarefas::programa().numero { return Err(EAGAIN); }
    guardados::entra();
    let r = prepara(dir, p, args, ambiente).and_then(|_| monta());
    larga_arquivo();
    let feito = estado().processo.abrindo.take();
    let (inicio, topo) = match r {
        Ok(v) => v,
        Err(e) => { drop(feito); guardados::sai(tarefas::atual().numero); return Err(e); }
    };
    // Daqui nao ha volta
    let e = estado();
    if let Some(f) = feito { let f = *f; (e.exe, e.origem) = (f.exe, f.origem); }
    for a in &mut e.acoes { if a[..8] != 1u64.to_le_bytes() { *a = [0; 32]; } }
    let f = fio();
    (f.alternativa, f.tid, f.vetores) = ([0, 2, 0], 0, Vec::new());
    unsafe {
        poe_msr(FS_BASE, 0);
        let mxcsr = 0x1F80u32;
        asm!("fninit", "ldmxcsr [{}]", in(reg) &mxcsr, options(nostack));
    }
    (e.processo.emprestado, e.processo.executou) = (false, true);
    tarefas::mudou();
    arquivos::fecha_no_exec();
    guardados::sai(tarefas::atual().numero);
    (q.rbx, q.rcx, q.rdx, q.rsi, q.rdi, q.rbp) = (0, 0, 0, 0, 0, 0);
    (q.r8, q.r9, q.r10, q.r11, q.r12, q.r13, q.r14, q.r15) = (0, 0, 0, 0, 0, 0, 0, 0);
    (q.rip, q.rsp, q.rflags) = (inicio, topo, 0x202);
    Ok(0)
}
