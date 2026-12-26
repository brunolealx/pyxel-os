// Programas, em modo usuario. Cada um tem a propria memoria, na mesma faixa de enderecos, e as
// paginas do kernel nao respondem nesse modo. Quem divide o processador entre eles e `tarefas`. O que pedem ao kernel esta em programas/README.md.
use alloc::{format, string::String, vec::Vec};
use core::arch::asm;

use super::falhas::Quadro;
use super::memoria::QUADRO;
use super::paginas::{self, CODIGO, DADOS, ESCRITA};
use super::tarefas::{self, Fim};
use super::guardados::{self, Pedido};
use super::{casa, disco, interrupcoes, janela, linux};
use crate::diz;

pub const DE_DENTRO: [(&str, &[u8]); 3] = [
    ("ola", include_bytes!(concat!(env!("PROGRAMAS"), "/ola"))),
    ("adivinha", include_bytes!(concat!(env!("PROGRAMAS"), "/adivinha"))),
    ("conta", include_bytes!(concat!(env!("PROGRAMAS"), "/conta"))),
];

const BASE: u64 = paginas::USUARIO;
const TAM_MAX: u64 = 256 << 20; // do programa carregado, e do arquivo
pub const MONTE: u64 = BASE + (64 << 30);
pub const PILHA_FIM: u64 = BASE + (128 << 30);
const PILHA_TAM: u64 = 256 << 10;
const TEXTO_MAX: usize = 1024; // o que veio depois do nome mora no fim da pilha
const NAO: u64 = u64::MAX;

/// O programa fez algo proibido
pub fn errou(q: &Quadro, nome: &str, endereco: Option<u64>) -> ! {
    {
        let base = PILHA_FIM - if tarefas::programa().linux.is_some() { linux::PILHA_TAM } else { PILHA_TAM };
        let mut erro = match endereco {
            Some(a) if (base - QUADRO..base).contains(&a) => String::from("a pilha dele estourou"),
            Some(a) if paginas::jeito_do_usuario(a).is_some() => format!("{nome}: {a:#x} e dele, mas nao pode ser usado assim"),
            Some(a) => format!("{nome}: mexeu em {a:#x}, que nao e dele"),
            None => format!("{nome} (vetor {})", q.vetor),
        };
        if (BASE..BASE + TAM_MAX).contains(&q.rip) { erro += &format!(", na posicao {:#x} do programa", q.rip - BASE); }
        tarefas::programa().cor = janela::AMARELO;
        janela_da_tarefa();
        tarefas::escreve(&format!("\n[programa] {erro}\n"));
    }
    termina(Fim::Errou)
}

fn termina(fim: Fim) -> ! { tarefas::fecha_atual(fim) }

// A cor da janela e uma so: acompanha a de quem esta na frente
fn janela_da_tarefa() { if tarefas::na_frente() { janela::cor(tarefas::programa().cor); } }

// O endereco pode ser qualquer coisa: so le por onde o proprio programa poderia ler
fn le_do_programa(de: u64, tam: u64) -> Option<Vec<u8>> { le_ate(de, tam, 1 << 20) }
fn le_ate(de: u64, tam: u64, max: usize) -> Option<Vec<u8>> {
    if tam > max as u64 { return None; }
    let mut v = Vec::new();
    v.try_reserve_exact(tam as usize).ok()?;
    v.resize(tam as usize, 0);
    le_em(de, &mut v)?;
    Some(v)
}

pub fn le_em(de: u64, dados: &mut [u8]) -> Option<()> {
    let fim = de.checked_add(dados.len() as u64)?;
    let mut a = de;
    while a < fim {
        let n = (QUADRO - a % QUADRO).min(fim - a);
        let p = paginas::do_usuario(a)?;
        unsafe { core::ptr::copy_nonoverlapping(p as *const u8, dados.as_mut_ptr().add((a - de) as usize), n as usize); }
        a += n;
    }
    Some(())
}

pub fn confere(de: u64, tam: u64, escrita: bool) -> Option<()> {
    if tam == 0 { return Some(()); }
    let fim = de.checked_add(tam)?;
    let pode = |j: u64| j & paginas::SEM_ACESSO == 0 && (!escrita || j & ESCRITA != 0);
    (paginas::inteira(de, fim) && paginas::pedacos(de, fim).all(|r| pode(r.jeito))).then_some(())
}

// Escreve so onde o proprio programa poderia escrever
pub fn poe_no_programa(para: u64, dados: &[u8]) -> Option<()> {
    confere(para, dados.len() as u64, true)?;
    copia(para, dados)
}

// Pede ao terminal, que e quem mexe no disco, e espera. Nada do monte pode ficar nesta pilha enquanto isso.
fn do_disco(pedido: Option<Pedido>) -> Option<Vec<u8>> {
    match guardados::pede(pedido?).ok()? { guardados::Resposta::Bytes(v) => Some(v), _ => None }
}

/// O nome de um arquivo do programa, que so pode estar na pasta dele
fn nome_de_arquivo(de: u64, tam: u64) -> Option<String> { String::from_utf8(le_ate(de, tam, guardados::NOME_MAX)?).ok() }

fn entrega(v: Option<Vec<u8>>, para: u64, cabe: u64) -> Option<u64> {
    let v = v?;
    poe_no_programa(para, &v[..v.len().min(cabe as usize)])?;
    Some(v.len() as u64)
}

/// Poe memoria zerada na faixa do programa, sem gastar a reserva do kernel. Ela ja entra toda: quem pede sabe se coube.
fn da_memoria(inicio: u64, fim: u64, jeito: u64) -> Option<()> {
    if (fim - inicio) / QUADRO > super::memoria::livres() as u64 { return None; }
    paginas::reserva(inicio, fim, jeito, || {})?;
    if (inicio..fim).step_by(QUADRO as usize).all(|a| paginas::do_usuario(a).is_some()) { return Some(()); }
    paginas::esvazia(inicio, fim, || {});
    None
}

/// O programa usou mais do que o computador tem
pub fn sem_memoria() -> ! {
    tarefas::programa().cor = janela::AMARELO;
    janela_da_tarefa();
    tarefas::escreve("\n[programa] a memoria do computador acabou\n");
    termina(Fim::Errou)
}

/// O programa chamou o kernel
pub fn chamada(q: &mut Quadro) {
    // Pode demorar: o timer e o teclado continuam
    unsafe { asm!("sti", options(nomem, nostack)); }
    let (a, b, c, d) = (q.rdi, q.rsi, q.rdx, q.rcx);
    q.rax = match q.rax {
        0 => termina(Fim::Saiu(a as u8)),
        1 => match le_do_programa(a, b) {
            Some(v) => {
                let limpo: String = String::from_utf8_lossy(&v).chars().filter(|&c| !c.is_control() || matches!(c, '\n' | '\r' | '\x08')).collect();
                tarefas::escreve(&limpo);
                b
            }
            None => NAO,
        },
        2 => tarefas::letra() as u64,
        3 => if tarefas::na_frente() { interrupcoes::letra_pronta().map_or(NAO, |l| l as u64) } else { NAO },
        4 => interrupcoes::agora(),
        5 => { interrupcoes::espera(a); 0 }
        6 => mais_memoria(a).unwrap_or(NAO),
        7 => {
            tarefas::programa().cor = [janela::NORMAL, janela::VERDE, janela::CIANO, janela::AMARELO][a as usize % 4];
            janela_da_tarefa();
            0
        }
        8 => entrega(do_disco(nome_de_arquivo(a, b).map(Pedido::Le)), c, d).unwrap_or(NAO),
        9 => do_disco(nome_de_arquivo(a, b).and_then(|n| Some(Pedido::Grava(n, le_ate(c, d, guardados::ARQUIVO_MAX)?)))).map_or(NAO, |_| 0),
        10 => do_disco(nome_de_arquivo(a, b).map(Pedido::Apaga)).map_or(NAO, |_| 0),
        11 => entrega(do_disco(Some(Pedido::Lista)), a, b).unwrap_or(NAO),
        _ => NAO,
    };
    unsafe { asm!("cli", options(nomem, nostack)); }
    // Quem so chama o kernel quase nunca seria pego pelo timer
    tarefas::confere_vez();
}

fn mais_memoria(bytes: u64) -> Option<u64> {
    let inicio = tarefas::mapa().monte_fim;
    let fim = inicio.checked_add(bytes)?.checked_next_multiple_of(QUADRO)?;
    // Longe da pilha, com sobra
    if bytes == 0 || fim > PILHA_FIM - (1 << 30) { return None; }
    da_memoria(inicio, fim, DADOS | ESCRITA)?;
    tarefas::mapa().monte_fim = fim;
    Some(inicio)
}

struct Elf<'a>(&'a [u8]);

// O arquivo pode estar estragado: toda leitura confere o tamanho
impl Elf<'_> {
    fn n<const N: usize>(&self, i: u64) -> Option<u64> {
        let b = self.0.get(usize::try_from(i).ok()?..)?.get(..N)?;
        Some(b.iter().rev().fold(0, |n, &b| n << 8 | b as u64))
    }

    /// Poe o programa na memoria dele e devolve onde ele comeca
    fn carrega(&self, linux: bool) -> Option<(u64, u64, u64)> {
        const PARTE: u64 = 1;
        const LIGACAO: u64 = 2;
        // ELF, 64 bits, little endian, realocavel, x86-64
        if self.n::<6>(0)? != 0x0102_464C_457F || self.n::<2>(16)? != 3 || self.n::<2>(18)? != 62 { return None; }
        let (onde, passo, quantas) = (self.n::<8>(32)?, self.n::<2>(54)?, self.n::<2>(56)?);
        if passo != 56 || quantas > 1024 { return None; }
        let fim_tabela = onde.checked_add(passo * quantas)?;
        let mut tabela = None;
        let mut ligacao = None;
        let mut total = 0u64;
        for i in 0..quantas {
            let p = onde.checked_add(i * passo)?;
            let (tipo, marcas) = (self.n::<4>(p)?, self.n::<4>(p.checked_add(4)?)?);
            let campo = |k: u64| self.n::<8>(p.checked_add(k)?);
            let (no_arquivo, inicio, tam_arquivo, tam) = (campo(8)?, campo(16)?, campo(32)?, campo(40)?);
            if tipo == LIGACAO { ligacao = Some((no_arquivo, tam_arquivo)); }
            if tipo == 3 { return None; } // PT_INTERP
            if tipo != PARTE || tam == 0 { continue; }
            let fim = inicio.checked_add(tam)?;
            total = total.checked_add(tam)?;
            if fim > TAM_MAX || total > TAM_MAX || tam_arquivo > tam { return None; }
            let dados = self.0.get(usize::try_from(no_arquivo).ok()?..)?.get(..tam_arquivo as usize)?;
            if no_arquivo <= onde && fim_tabela <= no_arquivo + tam_arquivo {
                tabela = Some(BASE + inicio + (onde - no_arquivo));
            }
            let jeito = match marcas & 3 { 1 => CODIGO, 0 => DADOS, 2 => DADOS | ESCRITA, _ => return None };
            for a in (inicio & !(QUADRO - 1)..fim).step_by(QUADRO as usize) {
                // Duas partes podem dividir uma pagina, se o jeito for o mesmo
                match paginas::jeito_do_usuario(BASE + a) {
                    None => paginas::reserva(BASE + a, BASE + a + QUADRO, jeito, || {})?,
                    Some(j) if j == jeito => {}
                    Some(_) => return None,
                }
            }
            copia(BASE + inicio, dados)?;
        }
        if !linux { if let Some((onde, tam)) = ligacao { self.realoca(onde, tam)?; } }
        let inicio = self.n::<8>(24)?;
        if inicio >= TAM_MAX || paginas::jeito_do_usuario(BASE + inicio)? != CODIGO { return None; }
        Some((BASE + inicio, if linux { tabela? } else { 0 }, quantas))
    }

    // O programa foi feito para o endereco zero: soma BASE nos ponteiros que estao nos dados dele
    fn realoca(&self, onde: u64, tam: u64) -> Option<()> {
        const RELATIVA: u64 = 8;
        let (mut lista, mut bytes) = (0, 0);
        for i in 0..(tam / 16).min(256) {
            let e = onde.checked_add(i * 16)?;
            match (self.n::<8>(e)?, self.n::<8>(e.checked_add(8)?)?) {
                (0, _) => break,
                (7, v) => lista = v,
                (8, v) => bytes = v,
                _ => {}
            }
        }
        if bytes > TAM_MAX || lista > TAM_MAX { return None; }
        for i in 0..bytes / 24 {
            let e = le_do_programa(BASE + lista + i * 24, 24)?;
            let n = |k: usize| u64::from_le_bytes(e[k..k + 8].try_into().unwrap());
            if n(8) != RELATIVA || n(0) > TAM_MAX || n(16) > TAM_MAX { return None; }
            copia(BASE + n(0), &(BASE + n(16)).to_le_bytes())?;
        }
        Some(())
    }
}

// So na carga, por cima de paginas que ja sao do programa, mesmo as que ele nao pode escrever
fn copia(para: u64, dados: &[u8]) -> Option<()> {
    let mut feito = 0;
    while feito < dados.len() {
        let a = para + feito as u64;
        let n = ((QUADRO - a % QUADRO) as usize).min(dados.len() - feito);
        let p = paginas::do_usuario(a)?;
        unsafe { core::ptr::copy_nonoverlapping(dados[feito..].as_ptr(), p as *mut u8, n); }
        feito += n;
    }
    Some(())
}

/// Um programa pronto para comecar. `guarda`: se ele tem uma pasta em `dados`.
pub struct Programa { pub nome: String, caminho: String, pub bytes: Vec<u8>, pub linux: bool, pub guarda: bool }

/// Se a pasta e um programa: o ELF e a ficha dele, lado a lado
pub fn em_pasta(c: &str) -> bool { [casa::PROGRAMA, casa::FICHA].iter().all(|n| disco::acha(&format!("{c}/{n}")).is_some_and(|a| !a.pasta)) }

/// Os que vem com o sistema tem preferencia; depois, a pasta `programas` do disco
pub fn acha(nome: &str) -> Option<Programa> {
    if let Some((n, b)) = DE_DENTRO.iter().find(|p| p.0.eq_ignore_ascii_case(nome)) { return Some(Programa { nome: String::from(*n), caminho: String::new(), bytes: b.to_vec(), linux: false, guarda: true }); }
    if nome.is_empty() || nome.starts_with('.') || nome.contains(['/', '\\', ':']) { return None; }
    le(&format!("programas/{nome}"))
}

/// Os do Linux e os do Pyxel podem ter o mesmo cabecalho: quem diz e a ficha, na linha `para = linux`
pub fn de_linux(pasta: &str) -> bool {
    disco::le(&format!("{pasta}/{}", casa::FICHA), 4096).is_some_and(|(b, _)| {
        String::from_utf8_lossy(&b).lines().filter_map(|l| l.split_once('=')).any(|(a, b)| a.trim().eq_ignore_ascii_case("para") && b.trim().eq_ignore_ascii_case("linux"))
    })
}

/// O tamanho de um programa de Linux que esta em uma pasta
pub fn instalado(pasta: &str) -> Option<usize> {
    if !em_pasta(pasta) || !de_linux(pasta) { return None; }
    Some(disco::acha(&format!("{pasta}/{}", casa::PROGRAMA))?.tam)
}

/// Um programa de Linux inteiro na faixa dos programas, com a pilha: o comeco, a tabela de partes e quantas sao
pub fn carrega_linux(dados: &[u8]) -> Option<(u64, u64, u64)> {
    let r = Elf(dados).carrega(true)?;
    paginas::reserva(PILHA_FIM - linux::PILHA_TAM, PILHA_FIM, DADOS | ESCRITA, || {})?;
    Some(r)
}

/// Um arquivo, ou a pasta de um programa
pub fn le(caminho: &str) -> Option<Programa> {
    let c = caminho.trim_matches('/');
    let (acima, ultimo) = c.rsplit_once('/').unwrap_or(("", c));
    let pasta = if em_pasta(c) { Some(c) } else { Some(acima).filter(|a| !a.is_empty() && ultimo.eq_ignore_ascii_case(casa::PROGRAMA) && em_pasta(a)) };
    let arquivo = pasta.map_or(String::from(c), |p| format!("{p}/{}", casa::PROGRAMA));
    let bytes = disco::le(&arquivo, TAM_MAX as usize)?.0;
    let nome = String::from(pasta.map_or(ultimo, |p| p.rsplit('/').next().unwrap_or(p)));
    let linux = pasta.is_some_and(de_linux);
    // O apelido 8.3 e o nome longo tem de abrir os mesmos dados.
    let nome = if linux { disco::acha(pasta?)?.nome } else { nome };
    Some(Programa { nome, caminho: pasta.map_or(String::new(), String::from), bytes, linux, guarda: casa::tem_dados(&arquivo) })
}

/// Abre o programa. Atras, o terminal continua livre; senao, so volta quando o programa sair da frente.
pub fn roda(nome: &str, p: Programa, texto: &str, atras: bool) {
    let Programa { bytes: arquivo, linux, guarda, nome: original, caminho } = p;
    let nome = if linux { &original } else { nome };
    let guarda = guarda && (!linux || disco::nome_serve(nome).is_ok());
    let Some(vaga) = tarefas::vaga() else {
        diz!("  Ha programas demais abertos. Feche um deles: close");
        return;
    };
    if linux && !linux::disponivel() { return; }
    let disco = if linux && guarda { disco::Dados::escolhe() } else { None };
    let pronto = if linux {
        carrega_linux(&arquivo).and_then(|p| {
            let (rsp, estado) = linux::comeca(nome, texto, caminho, p, disco)?;
            Some((p.0, rsp, 0, 0, Some(estado)))
        })
    } else {
        Elf(&arquivo).carrega(false).and_then(|(inicio, ..)| {
            da_memoria(PILHA_FIM - PILHA_TAM, PILHA_FIM, DADOS | ESCRITA)?;
            let texto = &texto.as_bytes()[..texto.len().min(TEXTO_MAX)];
            let onde = PILHA_FIM - TEXTO_MAX as u64;
            copia(onde, texto)?;
            Some((inicio, onde - 8, onde, texto.len() as u64, None))
        })
    };
    drop(arquivo);
    let Some((inicio, rsp, onde, tam, estado)) = pronto else {
        diz!("  Esse arquivo nao e um programa do tipo esperado, ou nao coube na memoria.");
        unsafe { paginas::limpa_usuario(); }
        return;
    };
    unsafe { tarefas::abre(vaga, nome, inicio, rsp, onde, tam, MONTE, estado, guarda); }
    if atras { diz!("  [{nome} rodando atras, com o numero {vaga}]"); } else { tarefas::leva_para_frente(vaga); }
}
