// ABI Linux x86-64. Os fios (threads) ficam em `fios`, os sinais em `sinais`, os processos em `processos` e `abre`,
// os canos e as esperas em `espera`, e o terminal em `teclas`.
mod abre;
mod arquivos;
pub mod elf;
mod espera;
mod teclas;
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::arch::{asm, x86_64::__cpuid};
use super::falhas::{self, Quadro};
use super::memoria::{self, QUADRO};
use super::paginas::{self, ANONIMA, DADOS, ESCRITA, SEM_ACESSO};
use super::programa::{confere, le_em, poe_no_programa, MONTE, PILHA_FIM};
use super::tarefas::{self, Espera, Fim};
pub use abre::Lista;
pub use elf::{carrega, do_disco, guarda, quem_carrega, Imagem, TAM_MAX};
use alloc::rc::Rc;
pub use teclas::so_letras;
use teclas::{ioctl, tem_entrada, teclado};
use super::{interrupcoes, janela, relogio, sorte};
use crate::{diz, sha::hmac};

mod fios;
mod rede;
mod textos;
pub(super) mod processos;
pub mod sinais;

pub const PILHA_TAM: u64 = 8 << 20;
const GUARDA: u64 = PILHA_FIM - PILHA_TAM - QUADRO;
const FS_BASE: u32 = 0xC000_0100;
const EFER: u32 = 0xC000_0080;
// So entre SYSCALL e o quadro de interrupcao pronto, num unico nucleo.
pub static mut PILHA: u64 = 0;
pub static mut RSP_USUARIO: u64 = 0;

unsafe fn le_msr(n: u32) -> u64 {
    let (a, d): (u32, u32);
    asm!("rdmsr", in("ecx") n, out("eax") a, out("edx") d, options(nostack));
    a as u64 | (d as u64) << 32
}

unsafe fn poe_msr(n: u32, v: u64) {
    asm!("wrmsr", in("ecx") n, in("eax") v as u32, in("edx") (v >> 32) as u32, options(nostack));
}

fn tem_syscall() -> bool { __cpuid(0x8000_0001).edx & (1 << 11) != 0 }

pub fn disponivel() -> bool {
    if !tem_syscall() { diz!("  Este processador nao tem SYSCALL para rodar programas do Linux."); return false; }
    if __cpuid(0x8000_0001).edx & (1 << 20) == 0 { diz!("  Para rodar programas do Linux preciso da protecao NX."); return false; }
    true
}

/// Depois da GDT e antes do primeiro programa, com as interrupcoes desligadas.
pub unsafe fn instala() {
    if !tem_syscall() { return; }
    poe_msr(0xC000_0081, (falhas::CODIGO as u64) << 32 | ((falhas::CODIGO_USUARIO - 16) as u64) << 48);
    poe_msr(0xC000_0082, falhas::pyxel_syscall as *const () as u64 | paginas::ALTO);
    poe_msr(0xC000_0084, 0x47700); // TF, IF, DF, IOPL, NT, AC
    poe_msr(EFER, le_msr(EFER) | 1);
}

/// Com as interrupcoes desligadas. Um seletor de FS carregado em modo usuario
/// pode ter zerado a base desde o ultimo arch_prctl.
pub unsafe fn muda(topo: u64, de: &mut Fio, para: &Fio) {
    PILHA = topo;
    de.fs = le_msr(FS_BASE);
    asm!("mov fs, {0:x}", in(reg) 0u32, options(nostack));
    poe_msr(FS_BASE, para.fs);
}

/// O que cada fio tem so dele
pub struct Fio {
    fs: u64,
    mascara: u64,
    alternativa: [u64; 3],
    /// Onde escrever zero, e acordar quem espera, quando ele terminar
    pub(super) tid: u64,
    // O endereco em que ele dorme, e com que marcas
    dorme: (u64, u32),
    pub acordado: bool,
    pub pendente: u64,
    // A mascara de antes de um rt_sigsuspend
    guardada: Option<u64>,
    // Os pedacos de memoria do readv ou writev em andamento
    vetores: Vec<[u64; 2]>,
    copia: paginas::Espaco,
}
impl Fio { pub const NOVO: Self = Fio { fs: 0, mascara: 0, alternativa: [0, 2, 0], tid: 0, dorme: (0, 0), acordado: false, pendente: 0, guardada: None, vetores: Vec::new(), copia: paginas::Espaco::VAZIO }; }
impl Drop for Fio {
    fn drop(&mut self) { paginas::solta(core::mem::take(&mut self.copia)); }
}

pub struct Estado {
    pub arquivos: arquivos::Tabela,
    pub disco: Option<super::disco::Dados>,
    pub tela: teclas::Tela,
    // O caminho que ele ve de si mesmo, e onde ele esta no disco, se nao for um arquivo dele
    exe: String,
    origem: String,
    pub imagem: Rc<Imagem>,
    acoes: [[u8; 32]; 64],
    pub processo: processos::Processo,
    pub sinais: sinais::Sinais,
    // Quando foi o ultimo Ctrl+C que ele recebeu
    ctrl_c: Option<u64>,
    sorte: [u8; 32],
    avisos: Vec<u64>,
}

fn estado() -> &'static mut Estado { tarefas::programa().linux.as_deref_mut().unwrap() }
fn fio() -> &'static mut Fio { &mut tarefas::atual().fio }

fn so_um<T>(faz: impl FnOnce() -> T) -> T {
    while tarefas::mapa().mapeando != 0 { tarefas::cede(Espera::Nada); }
    tarefas::mapa().mapeando = tarefas::atual().numero;
    let r = faz();
    tarefas::mapa().mapeando = 0;
    r
}

// Quem atualiza o Claude Code e o `instalar claude`: sozinho, ele encheria o pendrive
const AMBIENTE: [&str; 9] = ["LANG=C.UTF-8", "PATH=/bin:/usr/bin", "HOME=/", "TERM=xterm-256color", "COLORTERM=truecolor", "USER=pessoa", "SHELL=/bin/sh", "TMPDIR=/tmp", "DISABLE_AUTOUPDATER=1"];

/// O programa que a pessoa abriu: a pilha dele e o estado
pub fn comeca(nome: &str, mut texto: &str, origem: String, carga: &elf::Carga, imagem: Rc<Imagem>, disco: Option<super::disco::Dados>) -> Option<(u64, Box<Estado>)> {
    let bytes = sorte::sorteia::<48>();
    let (mut args, mut ambiente) = (Lista::default(), Lista::default());
    args.poe(nome.as_bytes()).ok()?;
    while !texto.is_empty() {
        let (arg, resto) = super::terminal::separa(texto);
        args.poe(arg.as_bytes()).ok()?;
        texto = resto;
    }
    for a in AMBIENTE { ambiente.poe(a.as_bytes()).ok()?; }
    let exe = format!("/bin/{nome}");
    let rsp = pilha(&args, &ambiente, &exe, carga, &bytes[..16])?;
    Some((rsp, Box::new(Estado {
        arquivos: arquivos::Tabela::nova()?, disco, tela: teclas::Tela::NOVA, exe, origem, imagem,
        acoes: [[0; 32]; 64], processo: processos::Processo::novo(), sinais: sinais::Sinais::NENHUM, ctrl_c: None,
        sorte: bytes[16..].try_into().ok()?, avisos: Vec::new(),
    })))
}

/// As strings ficam acima dos vetores. A pagina antes da pilha fica sempre livre.
fn pilha(args: &Lista, ambiente: &Lista, exe: &str, c: &elf::Carga, semente: &[u8]) -> Option<u64> {
    let aleatorio = PILHA_FIM - 16;
    poe_no_programa(aleatorio, semente)?;
    let arquivo = aleatorio - exe.len() as u64 - 1;
    poe_no_programa(arquivo, exe.as_bytes())?; // ja tem o zero no fim
    let mut topo = arquivo;
    let mut v = Vec::new();
    v.try_reserve_exact(args.quantos + ambiente.quantos + 32).ok()?;
    v.push(args.quantos as u64);
    for l in [args, ambiente] {
        topo -= l.bytes.len() as u64;
        poe_no_programa(topo, &l.bytes)?;
        let mut a = topo;
        for s in l.cada() { v.push(a); a += s.len() as u64 + 1; }
        v.push(0);
    }
    // PHDR, PHENT, PHNUM, PAGESZ, BASE, ENTRY, ids, HWCAP, SECURE, RANDOM, EXECFN, NULL
    v.extend([3, c.tabela, 4, 56, 5, c.partes, 6, QUADRO, 7, c.carregador, 9, c.entrada,
        11, 1000, 12, 1000, 13, 1000, 14, 1000, 16, __cpuid(1).edx as u64,
        23, 0, 25, aleatorio, 31, arquivo, 0, 0]);
    let rsp = (topo - v.len() as u64 * 8) & !15;
    for (i, a) in v.iter().enumerate() { poe_no_programa(rsp + i as u64 * 8, &a.to_le_bytes())?; }
    Some(rsp)
}

type Resultado<T = u64> = Result<T, i64>;
const EPERM: i64 = 1;
const EINTR: i64 = 4;
const EIO: i64 = 5;
const EBADF: i64 = 9;
const ENOMEM: i64 = 12;
const EACCES: i64 = 13;
const EFAULT: i64 = 14;
const EINVAL: i64 = 22;
const ENOTTY: i64 = 25;
const ENOSYS: i64 = 38;
const MAX: u64 = 1 << 20;

fn le<const N: usize>(p: u64) -> Resultado<[u8; N]> {
    let mut b = [0; N];
    le_em(p, &mut b).ok_or(EFAULT)?;
    Ok(b)
}

fn poe(p: u64, b: &[u8]) -> Resultado {
    poe_no_programa(p, b).ok_or(EFAULT)?;
    Ok(0)
}

fn numeros<const N: usize>(p: u64) -> Resultado<[u64; N]> {
    confere(p, N as u64 * 8, false).ok_or(EFAULT)?;
    let mut v = [0; N];
    for (i, a) in v.iter_mut().enumerate() { *a = u64::from_le_bytes(le(p + i as u64 * 8)?); }
    Ok(v)
}

fn devolve(p: u64, v: &[u64]) -> Resultado {
    confere(p, v.len() as u64 * 8, true).ok_or(EFAULT)?;
    for (i, a) in v.iter().enumerate() { poe(p + i as u64 * 8, &a.to_le_bytes())?; }
    Ok(0)
}

// A cada trecho as tabelas ja estao coerentes. Se Ctrl+C fechar a tarefa,
// limpa_usuario encontra ali ate os quadros de um mmap ainda em andamento.
fn pausa() { interrupcoes::sem_interrupcoes(tarefas::confere_vez); }

const LIMITE: u64 = 256 << 20; // de uma vez, em uma leitura ou escrita
const MAPA_MAX: u64 = 128 << 30; // de uma vez, em um mapa: so custa o que for tocado

fn faixa(de: u64, tam: u64) -> Resultado {
    if de % QUADRO != 0 { return Err(EINVAL); }
    if tam > MAPA_MAX { return Err(ENOMEM); }
    let fim = de.checked_add(tam.next_multiple_of(QUADRO)).ok_or(ENOMEM)?;
    if !paginas::na_faixa(de) || !paginas::na_faixa(fim.max(de + 1) - 1) || de >> 39 != (fim.max(de + 1) - 1) >> 39 || de <= GUARDA && fim > GUARDA { return Err(ENOMEM); }
    Ok(fim)
}

fn protecao(prot: u64) -> Resultado {
    if prot & !7 != 0 { return Err(EINVAL); }
    Ok(match prot {
        // Quem traduz codigo na hora (JavaScript, por exemplo) escreve e executa no mesmo lugar
        6 | 7 => paginas::CODIGO | ESCRITA,
        0 => SEM_ACESSO,
        2 | 3 => DADOS | ESCRITA,
        1 => DADOS,
        _ => paginas::CODIGO,
    })
}

// Do fim da pilha para cima nao ha mais nada: e onde moram os mapas que o programa nao escolheu
fn livre(tam: u64) -> Resultado { paginas::buraco(PILHA_FIM + (1 << 30), paginas::FIM, tam).ok_or(ENOMEM) }

const FIXO: u64 = 0x10;
const SEM_TROCA: u64 = 0x100000;

// Onde vai um mapa novo: onde o programa mandou, onde ele sugeriu, ou no primeiro buraco
fn escolhe(a: u64, tam: u64, marcas: u64) -> Resultado {
    let tam = tam.next_multiple_of(QUADRO);
    if marcas & (FIXO | SEM_TROCA) == 0 {
        let a = a & !(QUADRO - 1);
        return match faixa(a, tam) { Ok(fim) if paginas::pedacos(a, fim).next().is_none() => Ok(a), _ => livre(tam) };
    }
    let fim = faixa(a, tam)?;
    if marcas & SEM_TROCA != 0 && paginas::pedacos(a, fim).next().is_some() { return Err(17); } // EEXIST
    Ok(a)
}

fn mmap(a: u64, tam: u64, prot: u64, marcas: u64, fd: u64, offset: u64) -> Resultado {
    if tam == 0 || offset % QUADRO != 0 { return Err(EINVAL); }
    if tam > MAPA_MAX { return Err(ENOMEM); }
    let tipo = marcas & !(FIXO | SEM_TROCA | 0x20000 | 0x4000 | 0x8000);
    let arquivo = match tipo {
        0x22 => None,
        1 if prot & 2 != 0 => return Err(19), // ENODEV
        1 | 2 => {
            if offset.checked_add(tam).is_none_or(|n| n > i64::MAX as u64) { return Err(EINVAL); }
            if let Some(im) = arquivos::imagem(fd) {
                let jeito = protecao(prot)? | if tipo == 1 { paginas::COMPARTILHADA } else { 0 };
                let de = escolhe(a, tam, marcas)?;
                paginas::reserva_de(de, faixa(de, tam)?, jeito, im, offset).ok_or(ENOMEM)?;
                return Ok(de);
            }
            Some(arquivos::para_mapa(fd)?)
        }
        _ => return Err(EINVAL),
    };
    let jeito = protecao(prot)?;
    let pedido = tam;
    let de = escolhe(a, tam, marcas)?;
    let fim = faixa(de, tam)?;
    let Some(i) = arquivo else {
        paginas::reserva(de, fim, jeito | ANONIMA, pausa).ok_or(ENOMEM)?;
        return Ok(de);
    };
    // A copia entra inteira agora. Se nao couber, o que havia ali ja se foi, como no Linux.
    paginas::reserva(de, fim, DADOS | ESCRITA, pausa).ok_or(ENOMEM)?;
    for p in (de..fim).step_by(QUADRO as usize) {
        let pos = offset.checked_add(p - de).ok_or(EINVAL)?;
        let dados = &super::guardados::no(i)?.dados;
        let Some(b) = dados.get(pos as usize..).filter(|b| !b.is_empty()) else { break };
        if poe(p, &b[..b.len().min((pedido - (p - de)).min(QUADRO) as usize)]).is_err() {
            paginas::esvazia(de, fim, pausa);
            return Err(ENOMEM);
        }
        if (p - de) % (256 * QUADRO) == 0 { pausa(); }
    }
    paginas::muda_jeito(de, fim, |_| jeito | if tipo == 1 { paginas::COMPARTILHADA } else { 0 }, pausa).ok_or(ENOMEM)?;
    Ok(de)
}

fn munmap(de: u64, tam: u64) -> Resultado {
    if tam == 0 { return Err(EINVAL); }
    let fim = faixa(de, tam).map_err(|_| EINVAL)?;
    paginas::esvazia(de, fim, pausa).ok_or(ENOMEM)?;
    Ok(0)
}

// So a memoria comum, que e a que a libc aumenta: um mapa de arquivo teria de saber de onde veio
fn mremap(de: u64, antes: u64, tam: u64, marcas: u64) -> Resultado {
    if marcas & !1 != 0 || antes == 0 || tam == 0 { return Err(EINVAL); }
    let fim = faixa(de, antes)?;
    let jeito = paginas::jeito_do_usuario(de).ok_or(EFAULT)?;
    if jeito & ANONIMA == 0 || jeito & SEM_ACESSO != 0 { return Err(EINVAL); }
    if !paginas::inteira(de, fim) || paginas::pedacos(de, fim).any(|r| r.jeito != jeito) { return Err(EFAULT); }
    if tam > MAPA_MAX { return Err(ENOMEM); }
    let tam = tam.next_multiple_of(QUADRO);
    if de + tam <= fim {
        if de + tam < fim { paginas::esvazia(de + tam, fim, pausa).ok_or(ENOMEM)?; }
        return Ok(de);
    }
    if faixa(de, tam).is_ok_and(|novo| paginas::pedacos(fim, novo).next().is_none()) {
        paginas::reserva(fim, de + tam, jeito, pausa).ok_or(ENOMEM)?;
        return Ok(de);
    }
    if marcas & 1 == 0 { return Err(ENOMEM); }
    let para = livre(tam)?;
    paginas::reserva(para, para + tam, jeito, pausa).ok_or(ENOMEM)?;
    let (mut a, mut n) = (de, 0);
    while let Some(p) = paginas::presente(a, fim) {
        let (Some(x), Some(y)) = (paginas::do_usuario(p), paginas::do_usuario(para + (p - de))) else {
            paginas::esvazia(para, para + tam, pausa);
            return Err(ENOMEM);
        };
        unsafe { core::ptr::copy_nonoverlapping(x as *const u8, y as *mut u8, QUADRO as usize); }
        a = p + QUADRO;
        n += 1;
        if n % 256 == 0 { pausa(); }
    }
    paginas::esvazia(de, fim, pausa).ok_or(ENOMEM)?;
    Ok(para)
}

fn mprotect(de: u64, tam: u64, prot: u64) -> Resultado {
    let fim = faixa(de, tam)?;
    let jeito = protecao(prot)?;
    // Inclui o RELRO que a musl fecha depois de se realocar.
    if !paginas::inteira(de, fim) { return Err(ENOMEM); }
    if jeito & ESCRITA != 0 && paginas::pedacos(de, fim).any(|r| r.jeito & paginas::COMPARTILHADA != 0) { return Err(EACCES); }
    if de != fim { paginas::muda_jeito(de, fim, |antes| jeito | antes & (ANONIMA | paginas::COMPARTILHADA), pausa).ok_or(ENOMEM)?; }
    Ok(0)
}

fn madvise(de: u64, tam: u64, dica: u64) -> Resultado {
    let fim = faixa(de, tam)?;
    if !matches!(dica, 0..=4 | 8 | 10..=21) { return Err(EINVAL); }
    if !paginas::inteira(de, fim) { return Err(ENOMEM); }
    if matches!(dica, 4 | 8) && paginas::pedacos(de, fim).any(|r| r.jeito & ANONIMA == 0 && r.fonte.is_none()) { return Err(EINVAL); }
    if dica == 4 { paginas::larga_quadros(de, fim, pausa); } // MADV_DONTNEED
    Ok(0)
}

// brk devolve o limite anterior quando nao consegue crescer.
fn brk(novo: u64) -> u64 {
    let velho = tarefas::mapa().monte_fim;
    if !(MONTE..=MONTE + LIMITE).contains(&novo) { return velho; }
    let (a, b) = (velho.next_multiple_of(QUADRO), novo.next_multiple_of(QUADRO));
    if b > a && (paginas::pedacos(a, b).next().is_some() || paginas::reserva(a, b, DADOS | ESCRITA, pausa).is_none()) { return velho; }
    if b < a && paginas::esvazia(b, a, pausa).is_none() { return velho; }
    tarefas::mapa().monte_fim = novo;
    novo
}

fn escreve(p: u64, tam: u64) -> Resultado {
    let mut b = [0; 256];
    let mut i = 0;
    while i < tam {
        let n = (tam - i).min(b.len() as u64) as usize;
        le_em(p + i, &mut b[..n]).ok_or(EFAULT)?;
        teclas::mostra_texto(&b[..n]);
        i += n as u64;
        pausa();
    }
    Ok(tam)
}

fn acao(s: u64, nova: u64, velha: u64, tam: u64) -> Resultado {
    if tam != 8 || !(1..=64).contains(&s) || nova != 0 && matches!(s, 9 | 19) { return Err(EINVAL); }
    let v = (nova != 0).then(|| le(nova)).transpose()?;
    let a = &mut estado().acoes[s as usize - 1];
    if velha != 0 { poe(velha, a)?; }
    if let Some(v) = v { *a = v; }
    Ok(0)
}

fn mascara(como: u64, nova: u64, velha: u64, tam: u64) -> Resultado {
    if tam != 8 { return Err(EINVAL); }
    let m = fio().mascara;
    let mut r = m;
    if nova != 0 {
        let v = u64::from_le_bytes(le(nova)?);
        r = match como { 0 => m | v, 1 => m & !v, 2 => v, _ => return Err(EINVAL) };
    }
    if velha != 0 { devolve(velha, &[m])?; }
    fio().mascara = r & !(1 << 8 | 1 << 18);
    Ok(0)
}

fn alternativa(nova: u64, velha: u64) -> Resultado {
    let mut pilha = fio().alternativa;
    if nova != 0 {
        let [de, marcas, tam] = numeros(nova)?;
        pilha = match marcas as u32 {
            2 => [0, 2, 0],
            0 if tam < 2048 || tam > PILHA_TAM => return Err(ENOMEM),
            0 => {
                confere(de, tam, true).ok_or(EFAULT)?;
                [de, 0, tam]
            }
            _ => return Err(EINVAL),
        };
    }
    if velha != 0 { devolve(velha, &fio().alternativa)?; }
    fio().alternativa = pilha;
    Ok(0)
}

fn arch_prctl(ordem: u64, v: u64) -> Resultado {
    match ordem {
        0x1002 => {
            if !paginas::na_faixa(v) { return Err(EPERM); }
            unsafe { poe_msr(FS_BASE, v); }
            Ok(0)
        }
        0x1003 => devolve(v, &[unsafe { le_msr(FS_BASE) }]),
        _ => Err(EINVAL),
    }
}

/// Que horas sao, em ms desde 1970, para as datas dos arquivos
pub fn data_de_agora() -> u64 { relogio_ms(0).unwrap_or(0) }

fn relogio_ms(id: u64) -> Resultado {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use super::certificado::minutos;
    static ORIGEM: AtomicU64 = AtomicU64::new(0);
    let agora = interrupcoes::agora();
    match id {
        0 | 5 => {
            // CMOS como esta na placa, sem correcao de fuso. Entre segundos,
            // o mesmo contador monotono que o resto do sistema usa.
            if ORIGEM.load(Relaxed) == 0 {
                let h = relogio::le().ok_or(EIO)?;
                let m = minutos(h.ano.into(), h.mes.into(), h.dia.into(), h.hora.into(), h.minuto.into());
                let s = (m - minutos(1970, 1, 1, 0, 0)) as u64 * 60 + h.segundo as u64;
                ORIGEM.store(s * 1000 - agora, Relaxed);
            }
            Ok(ORIGEM.load(Relaxed) + agora)
        }
        1 | 4 | 6 | 7 => Ok(agora),
        _ => Err(EINVAL),
    }
}

fn dorme(id: u64, modo: u64, p: u64, sobra: u64) -> Resultado {
    if !matches!(id, 0 | 1 | 7) || modo > 1 { return Err(EINVAL); }
    let [s, ns] = numeros(p)?;
    if (s as i64) < 0 || ns >= 1_000_000_000 { return Err(EINVAL); }
    let ms = s.saturating_mul(1000).saturating_add(ns.div_ceil(1_000_000));
    let falta = if modo == 1 { ms.saturating_sub(relogio_ms(id)?) } else { ms };
    let fim = interrupcoes::agora().saturating_add(falta);
    // Um sinal acorda todos os fios, mas so um o recebe: os outros voltam a dormir
    let resta = loop {
        let resta = fim.saturating_sub(interrupcoes::agora());
        if resta == 0 { return Ok(0); }
        if sinais::chegou_para_mim() { break resta; }
        interrupcoes::espera(resta);
    };
    if modo == 0 && sobra != 0 { devolve(sobra, &[resta / 1000, resta % 1000 * 1_000_000])?; }
    Err(EINTR)
}

fn aleatorio(p: u64, tam: u64, marcas: u64) -> Resultado {
    if tam > MAX || marcas & !7 != 0 || marcas & 6 == 6 { return Err(EINVAL); }
    confere(p, tam, true).ok_or(EFAULT)?;
    // O gerador do kernel deu a cada programa uma semente separada do AT_RANDOM.
    for i in (0..tam).step_by(32) {
        let chave = estado().sorte;
        estado().sorte = hmac(&chave, &[b"depois"]);
        poe(p + i, &hmac(&chave, &[b"sai"])[..(tam - i).min(32) as usize])?;
        if i % QUADRO == 0 { pausa(); }
    }
    Ok(tam)
}

fn limite(pid: u64, recurso: u64, novo: u64, velho: u64) -> Resultado {
    if pid != 0 && pid != tarefas::programa().numero { return Err(3); } // ESRCH
    let max = match recurso {
        0 | 1 | 5 | 8 | 9 => u64::MAX, 2 => LIMITE, 3 => PILHA_TAM, 4 => 0, 6 => processos::MAXIMO as u64, 7 => arquivos::MAX_FD as u64,
        _ => return Err(EINVAL),
    };
    // Os daqui nao mudam. Aceita quem pede o que ja tem, ou menos.
    if novo != 0 && { let [v, m] = numeros(novo)?; v > m || m != u64::MAX && m > max.max(1 << 20) } { return Err(EPERM); }
    if velho != 0 { devolve(velho, &[max, max])?; }
    Ok(0)
}

fn uname(p: u64) -> Resultado {
    let mut b = [0; 65 * 6];
    for (parte, s) in b.chunks_mut(65).zip(["Pyxel", "pyxel", env!("CARGO_PKG_VERSION"), "Pyxel OS", "x86_64", ""]) {
        parte[..s.len()].copy_from_slice(s.as_bytes());
    }
    poe(p, &b)
}

fn falta(n: u64) -> Resultado {
    let nome = match n {
        158 => " arch_prctl", _ => "",
    };
    // Limita o registro de numeros inventados para nao esgotar o monte.
    let v = &mut estado().avisos;
    if v.len() < 1024 && !v.contains(&n) && v.try_reserve(1).is_ok() {
        v.push(n);
        // So na serial: na tela, estragaria o desenho do programa
        super::serial::bytes(format!("[Linux] chamada {n}{nome} ainda nao implementada\n").as_bytes());
    }
    Err(ENOSYS)
}

// Troca a mascara de sinais so enquanto espera. Quem devolve a de antes e `sinais::entrega`.
fn com_mascara(p: u64, tam: u64, faz: impl FnOnce() -> Resultado) -> Resultado {
    if p != 0 {
        if tam != 8 { return Err(EINVAL); }
        let nova = u64::from_le_bytes(le(p)?);
        fio().guardada = Some(fio().mascara);
        fio().mascara = nova & !(1 << 8 | 1 << 18);
    }
    faz()
}

fn executa(q: &Quadro) -> Resultado {
    let (a, b, c, d) = (q.rdi, q.rsi, q.rdx, q.r10);
    match q.rax {
        7 => espera::poll(a, b, espera::prazo(c as i32)),
        271 => com_mascara(d, q.r8, || espera::poll(a, b, espera::prazo_de(c)?)),
        23 => {
            let fim = if q.r8 == 0 { u64::MAX } else { let [s, us] = numeros(q.r8)?; espera::prazo_em(s, us.saturating_mul(1000))? };
            espera::select(a, [b, c, d], fim)
        }
        270 => {
            let [m, tam] = if q.r9 == 0 { [0; 2] } else { numeros(q.r9)? };
            com_mascara(m, tam, || espera::select(a, [b, c, d], espera::prazo_de(q.r8)?))
        }
        22 => espera::pipe(a, 0),
        293 => espera::pipe(a, b),
        53 => espera::socketpair(a, b, c, d),
        41 => rede::socket(a, b, c),
        42 => rede::connect(a, b, c),
        43 => rede::accept(a, b, c, 0),
        288 => rede::accept(a, b, c, d),
        44 => rede::sendto(q),
        45 => rede::recvfrom(q),
        46 => rede::sendmsg(a, b, c),
        47 => rede::recvmsg(a, b, c),
        48 => rede::shutdown(a, b),
        49 => rede::bind(a, b, c),
        50 => rede::listen(a, b),
        51 | 52 => rede::nome(a, b, c, q.rax == 52),
        54 => rede::opcao(a, b, c, d, q.r8),
        55 => rede::ve_opcao(a, b, c, d, q.r8),
        307 => rede::sendmmsg(a, b, c, d),
        284 => espera::eventfd(a, 0),
        290 => espera::eventfd(a, b),
        283 => espera::timerfd(a, b),
        286 => espera::timerfd_acerta(a, b, c, d),
        287 => espera::timerfd_ve(a, b),
        213 => espera::epoll(0),
        291 => espera::epoll(a),
        233 => espera::epoll_muda(a, b, c, d),
        232 => espera::epoll_espera(a, b, c, espera::prazo(d as i32)),
        281 => com_mascara(q.r8, q.r9, || espera::epoll_espera(a, b, c, espera::prazo(d as i32))),
        9 if d & 0x20 != 0 => so_um(|| mmap(a, b, c, d, q.r8, q.r9)),
        10 => so_um(|| mprotect(a, b, c)),
        11 => so_um(|| munmap(a, b)),
        12 => Ok(so_um(|| brk(a))),
        13 => acao(a, b, c, d),
        14 => mascara(a, b, c, d),
        16 => ioctl(a, b, c),
        25 => so_um(|| mremap(a, b, c, d)),
        24 => { tarefas::cede(Espera::Nada); Ok(0) }
        28 => so_um(|| madvise(a, b, c)),
        35 => dorme(1, 0, a, b),
        39 => Ok(tarefas::programa().numero),
        186 => Ok(tarefas::atual().numero),
        56 if a & 0x10000 != 0 => fios::clone(q),
        56..=58 => processos::cria(q),
        61 | 247 => processos::espera(q),
        110 => Ok(estado().processo.pai),
        109 | 112 | 121 | 124 => processos::grupo(q),
        111 => Ok(estado().processo.grupo),
        60 => fios::sai(a as u8),
        62 => sinais::mata(a, b, false),
        200 => sinais::mata(a, b, true),
        234 if a != tarefas::programa().numero => Err(3),
        234 => sinais::mata(b, c, true),
        34 => sinais::aguarda(None),
        127 => sinais::pendentes(a, b),
        130 => { if b != 8 { return Err(EINVAL); } sinais::aguarda(Some(u64::from_le_bytes(le(a)?))) }
        157 => match a {
            15 => { le::<1>(b)?; Ok(0) } // o nome do fio
            1 | 4 | 38 => Ok(0), // o que fazer se o pai morrer, se guarda um retrato ao cair, e nunca ganhar poderes
            3 => Ok(1),
            39 => Ok(1),
            _ => Err(EINVAL),
        },
        98 => { // quanto ja gastou: o tempo desde que o computador ligou, e a memoria de agora
            if !matches!(a as i32, -1..=1) { return Err(EINVAL); }
            let mut v = [0; 18];
            let t = interrupcoes::agora();
            (v[0], v[1], v[4]) = (t / 1000, t % 1000 * 1000, paginas::usados() as u64 * 4);
            devolve(b, &v)
        }
        99 => {
            let (tudo, livre) = (memoria::total() as u64, memoria::livres() as u64);
            devolve(a, &[interrupcoes::agora() / 1000, 0, 0, 0, tudo, livre, 0, 0, 0, 0, tarefas::PROGRAMAS_MAX as u64, 0, 0, QUADRO])
        }
        140 => Ok(20),
        141 | 142 | 144 => Ok(0),
        145 => Ok(0),
        203 => Ok(0), // ha um nucleo so
        // Com um nucleo, trocar de fio ja poe as escritas em ordem
        324 => Ok(if a == 0 { 0x1F } else { 0 }),
        202 => fios::futex(a, b as u32, c as u32, d, q.r8, q.r9 as u32),
        204 => fios::nucleos(a, b, c),
        273 => Ok(0),
        // Quem pede sabe viver sem elas: clone3 e rseq
        334 | 434 | 435 => Err(ENOSYS),
        231 => tarefas::fecha_atual(Fim::Saiu(a as u8)),
        63 => uname(a),
        96 => {
            let t = relogio_ms(0)?;
            if a != 0 { devolve(a, &[t / 1000, t % 1000 * 1000])?; }
            if b != 0 { devolve(b, &[0])?; }
            Ok(0)
        }
        102 | 104 | 107 | 108 => Ok(1000),
        // So existe uma pessoa: pode continuar sendo ela, e nenhuma outra
        105 | 106 | 113 | 114 | 117 | 119 => if [a, b, c][..match q.rax { 105 | 106 => 1, 113 | 114 => 2, _ => 3 }].iter().all(|&n| n == 1000 || n as u32 == u32::MAX) { Ok(0) } else { Err(EPERM) },
        118 | 120 => { for p in [a, b, c] { poe(p, &1000u32.to_le_bytes())?; } Ok(0) }
        115 => Ok(0),
        116 => Err(EPERM),
        131 => alternativa(a, b),
        158 => arch_prctl(a, b),
        218 => {
            if a != 0 { confere(a, 4, true).ok_or(EFAULT)?; }
            fio().tid = a;
            Ok(tarefas::atual().numero)
        }
        201 => { let t = relogio_ms(0)? / 1000; if a != 0 { poe(a, &t.to_le_bytes())?; } Ok(t) }
        228 => { let t = relogio_ms(a)?; devolve(b, &[t / 1000, t % 1000 * 1_000_000]) }
        229 => { relogio_ms(a)?; if b == 0 { Ok(0) } else { devolve(b, &[0, 1_000_000]) } }
        230 => dorme(a, b, c, d),
        160 => limite(0, a, b, 0),
        302 => limite(a, b, c, d),
        318 => aleatorio(a, b, c),
        _ => arquivos::executa(q),
    }
}

pub fn chamada(q: &mut Quadro) {
    unsafe { asm!("sti", options(nostack)); }
    let n = q.rax;
    if n == 15 {
        if sinais::volta(q).is_err() { tarefas::fecha_atual(Fim::Sinal(11)); }
    } else {
        let r = if matches!(n, 59 | 322) { abre::execve(q) } else { executa(q) };
        q.rax = r.unwrap_or_else(|errno| (-errno) as u64);
    }
    unsafe { asm!("cli", options(nostack)); }
    // Antes de dar a vez: se outro fio ficasse com o sinal, este teria um EINTR sem motivo
    sinais::entrega(q, (n != 15).then_some(n));
    tarefas::confere_vez();
    sinais::entrega(q, None);
}
