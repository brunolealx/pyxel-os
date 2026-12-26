// Um processo por grupo de fios. O numero da familia e a vaga que a pessoa abriu.
use super::*;
use crate::kernel::guardados;
use core::mem::take;

pub const MAXIMO: usize = 24;
const EAGAIN: i64 = 11;
const ECHILD: i64 = 10;

#[derive(Clone, Copy)]
struct Zumbi { pid: u64, grupo: u64, status: u32 }

pub struct Processo {
    pub pai: u64,
    pub grupo: u64,
    pub sessao: u64,
    pub emprestado: bool,
    pub executou: bool,
    pub abrindo: Option<Box<abre::Abrindo>>,
    mortos: Vec<Zumbi>,
}
impl Processo {
    pub fn novo() -> Self { Self { pai: 0, grupo: 0, sessao: 0, emprestado: false, executou: false, abrindo: None, mortos: Vec::new() } }
}

fn processo(i: usize) -> &'static mut Processo { &mut tarefas::tarefa(i).linux.as_deref_mut().unwrap().processo }
fn familia() -> impl Iterator<Item = usize> { tarefas::processos(tarefas::familia()) }
fn pid(i: usize) -> u64 { tarefas::tarefa(i).numero }

pub fn grupo(q: &Quadro) -> Resultado {
    let eu = tarefas::grupo();
    if q.rax == 112 {
        if familia().any(|i| processo(i).grupo == pid(eu)) { return Err(EPERM); }
        processo(eu).grupo = pid(eu);
        processo(eu).sessao = pid(eu);
        return Ok(pid(eu));
    }
    let i = if q.rdi == 0 { eu } else { familia().find(|&i| pid(i) == q.rdi).ok_or(3)? };
    if q.rax == 121 { return Ok(processo(i).grupo); }
    if q.rax == 124 { return Ok(processo(i).sessao); }
    if i != eu {
        if processo(i).pai != pid(eu) { return Err(3); }
        if processo(i).executou { return Err(EACCES); }
    }
    if q.rsi > i32::MAX as u64 { return Err(EINVAL); }
    let g = if q.rsi == 0 { pid(i) } else { q.rsi };
    let sessao = processo(eu).sessao;
    if processo(i).sessao != sessao || pid(i) == sessao { return Err(EPERM); }
    if g != pid(i) && !familia().any(|k| processo(k).sessao == sessao && processo(k).grupo == g) { return Err(EPERM); }
    processo(i).grupo = g;
    tarefas::mudou();
    Ok(0)
}

pub fn tem_grupo(g: u64) -> bool { familia().any(|i| processo(i).grupo == g) }

const AVISA_PAI: u64 = 0x10_0000;
const LIMPA: u64 = 0x20_0000;
const AVISA_FILHO: u64 = 0x100_0000;

pub fn cria(q: &Quadro) -> Resultado {
    let marcas = match q.rax { 57 => 17, 58 => 0x4111, _ => q.rdi };
    let divide = match marcas & !(AVISA_PAI | LIMPA | AVISA_FILHO) {
        17 => false, 0x4111 => true, _ => return Err(EINVAL),
    };
    guardados::entra();
    let r = so_um(|| copia(q, marcas, divide));
    guardados::sai(tarefas::atual().numero);
    let filho = r?;
    if divide { tarefas::cede(Espera::Vfork(filho)); }
    Ok(filho)
}

fn copia(q: &Quadro, marcas: u64, divide: bool) -> Resultado {
    let pai = tarefas::programa().numero;
    let mut filhos = 0;
    let mut total = 0;
    for i in familia() {
        total += 1 + processo(i).mortos.len();
        if processo(i).pai == pai { filhos += 1; }
    }
    if total >= MAXIMO { return Err(EAGAIN); }
    if marcas & AVISA_PAI != 0 { confere(q.rdx, 4, true).ok_or(EFAULT)?; }
    if marcas & (AVISA_FILHO | LIMPA) != 0 && (q.r10 != 0 || marcas & AVISA_FILHO != 0) { confere(q.r10, 4, true).ok_or(EFAULT)?; }
    // Ao sair nao se pode precisar de mais memoria para avisar o pai.
    estado().processo.mortos.try_reserve(filhos + 1).map_err(|_| ENOMEM)?;
    let mut quadro = *q;
    quadro.rax = 0;
    if q.rax == 56 && q.rsi != 0 { quadro.rsp = q.rsi; }
    let mut f = Fio::NOVO;
    f.fs = unsafe { le_msr(FS_BASE) };
    f.mascara = fio().mascara;
    f.alternativa = fio().alternativa;
    if marcas & LIMPA != 0 { f.tid = q.r10; }
    let mut memoria = if divide { None } else {
        Some(paginas::duplica(|c| {
            fio().copia = take(c);
            pausa();
            *c = take(&mut fio().copia);
        }).ok_or(ENOMEM)?)
    };
    let r = herda(pai, divide);
    let e = match r {
        Ok(e) => e,
        Err(erro) => { if let Some(c) = memoria { paginas::solta(c); } return Err(erro); }
    };
    let filho = tarefas::abre_filho(quadro, f, e, memoria.take())?;
    let n = (filho as u32).to_le_bytes();
    if marcas & AVISA_PAI != 0 { poe(q.rdx, &n)?; }
    if marcas & AVISA_FILHO != 0 { tarefas::escreve_no_filho(filho, q.r10, &n)?; }
    Ok(filho)
}

// Box::try_new ainda nao faz parte do Rust estavel.
pub(super) fn reserva() -> Resultado<Box<core::mem::MaybeUninit<Estado>>> {
    unsafe {
        let p = alloc::alloc::alloc(core::alloc::Layout::new::<Estado>());
        if p.is_null() { return Err(ENOMEM); }
        Ok(Box::from_raw(p.cast()))
    }
}

#[inline(never)]
fn herda(pai: u64, divide: bool) -> Resultado<Box<Estado>> {
    let mut novo = reserva()?;
    let e = estado();
    let (exe, origem) = (arquivos::copia(&e.exe)?, arquivos::copia(&e.origem)?);
    let processo = Processo { pai, grupo: e.processo.grupo, sessao: e.processo.sessao, emprestado: divide, ..Processo::novo() };
    let sorte = hmac(&e.sorte, &[b"filho"]);
    e.sorte = hmac(&e.sorte, &[b"pai"]);
    novo.write(Estado {
        arquivos: e.arquivos.herda()?, disco: e.disco, tela: teclas::Tela::NOVA, exe, origem, imagem: e.imagem.clone(),
        acoes: e.acoes, processo, sinais: sinais::Sinais::NENHUM, ctrl_c: None, sorte, avisos: Vec::new(),
    });
    Ok(unsafe { novo.assume_init() })
}

pub fn termina(i: usize, fim: Fim) {
    let (numero, pai, grupo) = (pid(i), processo(i).pai, processo(i).grupo);
    let status = match fim { Fim::Saiu(n) => (n as u32) << 8, Fim::Sinal(s) => s as u32, Fim::Parado => 2, Fim::Errou => 11 };
    for k in tarefas::processos(tarefas::tarefa(i).familia) {
        if processo(k).pai == numero { processo(k).pai = 0; }
        if pid(k) == pai {
            let Some(e) = tarefas::tarefa(k).linux.as_deref_mut() else { continue };
            if sinais::filho(e, numero, status) {
                e.processo.mortos.push(Zumbi { pid: numero, grupo, status });
            }
        }
    }
    tarefas::mudou();
}

pub fn espera(q: &Quadro) -> Resultado {
    let id = q.rax == 247;
    let (qual, p, op, uso) = if id {
        let a = match q.rdi {
            0 => -1, 1 if q.rsi > 0 && q.rsi <= i32::MAX as u64 => q.rsi as i64,
            2 if q.rsi <= i32::MAX as u64 => -(q.rsi as i64), _ => return Err(EINVAL),
        };
        if q.r10 & 4 == 0 || q.r10 & !0x100000F != 0 { return Err(EINVAL); }
        (a, q.rdx, q.r10, q.r8)
    } else {
        if q.rdx & !11 != 0 { return Err(EINVAL); }
        (q.rdi as i32 as i64, q.rsi, q.rdx, q.r10)
    };
    let pai = tarefas::programa().numero;
    loop {
        let versao = tarefas::versao();
        let meu = estado().processo.grupo;
        let serve = |pid: u64, grupo: u64| match qual {
            -1 => true, 0 => grupo == meu, n if n < 0 => grupo == n.unsigned_abs(), n => pid == n as u64,
        };
        if let Some(k) = estado().processo.mortos.iter().position(|z| serve(z.pid, z.grupo)) {
            let z = estado().processo.mortos[k];
            if uso != 0 { poe(uso, &[0; 144])?; }
            if id && p != 0 {
                let mut info = [0; 16];
                let sinal = z.status & 127;
                info[..4].copy_from_slice(&[17, if sinal == 0 { 1 } else { 2 }, z.pid | 1000 << 32,
                    if sinal == 0 { (z.status >> 8) as u64 } else { sinal as u64 }]);
                devolve(p, &info)?;
            } else if p != 0 { poe(p, &z.status.to_le_bytes())?; }
            if op & 0x1000000 == 0 { estado().processo.mortos.remove(k); }
            return Ok(if id { 0 } else { z.pid });
        }
        if !familia().any(|i| processo(i).pai == pai && serve(pid(i), processo(i).grupo)) { return Err(ECHILD); }
        if op & 1 != 0 {
            if id && p != 0 { poe(p, &[0; 128])?; }
            return Ok(0);
        }
        if sinais::chegou_para_mim() { return Err(EINTR); }
        tarefas::espera_mudanca(versao, u64::MAX, false);
    }
}
