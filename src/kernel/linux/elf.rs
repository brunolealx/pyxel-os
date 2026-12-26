// Os programas do Linux na memoria. O arquivo fica inteiro com o kernel, uma vez so, e cada pagina dele so e copiada
// para o programa quando ele a toca. Abrir de novo o mesmo programa nao le o disco outra vez.
use super::*;
use crate::kernel::{disco, paginas::{BAIXO_FIM, BAIXO_INICIO, CODIGO, USUARIO}, programa::copia};
use alloc::rc::{Rc, Weak};
use core::ptr::addr_of_mut;

pub const TAM_MAX: usize = 1 << 30;
const CARREGADOR: u64 = USUARIO + (32 << 30);

pub struct Imagem { pub caminho: String, pub dados: Vec<u8> }
static mut ABERTAS: Vec<Weak<Imagem>> = Vec::new();
fn abertas() -> &'static mut Vec<Weak<Imagem>> { unsafe { &mut *addr_of_mut!(ABERTAS) } }

/// Uma que alguem ainda usa
pub fn procura(caminho: &str) -> Option<Rc<Imagem>> { abertas().iter().filter_map(Weak::upgrade).find(|i| i.caminho.eq_ignore_ascii_case(caminho)) }

/// `caminho` e o do disco. Vazio: nao da para achar de novo.
pub fn guarda(caminho: String, dados: Vec<u8>) -> Rc<Imagem> {
    let i = Rc::new(Imagem { caminho, dados });
    abertas().retain(|w| w.strong_count() != 0);
    if !i.caminho.is_empty() { abertas().push(Rc::downgrade(&i)); }
    i
}
/// Devolve a memoria da lista quando ninguem usa mais nenhuma
pub fn limpa() { if abertas().iter().all(|w| w.strong_count() == 0) { *abertas() = Vec::new(); } }

pub fn do_disco(caminho: String) -> Option<Rc<Imagem>> {
    if let Some(i) = procura(&caminho) { return Some(i); }
    let (dados, tam) = disco::le(&caminho, TAM_MAX)?;
    (dados.len() == tam).then(|| guarda(caminho, dados))
}

pub struct Carga { pub comeco: u64, pub entrada: u64, pub tabela: u64, pub partes: u64, pub carregador: u64 }
struct Parte { tipo: u32, marcas: u32, no_arquivo: u64, onde: u64, tam_arquivo: u64, tam: u64 }

// O arquivo pode estar estragado: toda leitura confere o tamanho
fn n<const N: usize>(b: &[u8], i: u64) -> Option<u64> {
    Some(b.get(usize::try_from(i).ok()?..)?.get(..N)?.iter().rev().fold(0, |n, &b| n << 8 | b as u64))
}

fn partes(b: &[u8]) -> Option<(u64, u64, impl Iterator<Item = Option<Parte>> + '_)> {
    // ELF, 64 bits, little endian, x86-64
    if n::<6>(b, 0)? != 0x0102_464C_457F || !matches!(n::<2>(b, 16)?, 2 | 3) || n::<2>(b, 18)? != 62 { return None; }
    let (onde, passo, quantas) = (n::<8>(b, 32)?, n::<2>(b, 54)?, n::<2>(b, 56)?);
    if passo != 56 || quantas > 1024 { return None; }
    onde.checked_add(passo * quantas)?;
    Some((onde, quantas, (0..quantas).map(move |i| {
        let p = onde + i * passo;
        Some(Parte { tipo: n::<4>(b, p)? as u32, marcas: n::<4>(b, p + 4)? as u32, no_arquivo: n::<8>(b, p + 8)?, onde: n::<8>(b, p + 16)?, tam_arquivo: n::<8>(b, p + 32)?, tam: n::<8>(b, p + 40)? })
    })))
}

/// O programa que sabe carregar este, com as bibliotecas dele
pub fn quem_carrega(b: &[u8]) -> Option<&str> {
    let p = partes(b)?.2.flatten().find(|p| p.tipo == 3)?;
    let s = b.get(usize::try_from(p.no_arquivo).ok()?..)?.get(..usize::try_from(p.tam_arquivo).ok()?)?;
    core::str::from_utf8(s.split(|&c| c == 0).next()?).ok().filter(|s| s.starts_with('/') && s.len() < 256)
}

// Devolve a entrada, a tabela de partes e quantas sao
fn poe_na_memoria(im: &Rc<Imagem>, longe: u64) -> Option<(u64, u64, u64)> {
    let b = &im.dados[..];
    let (onde, quantas, todas) = partes(b)?;
    let fixo = n::<2>(b, 16)? == 2;
    let base = if fixo { 0 } else { longe };
    let cabe = |de: u64, fim: u64| if fixo { de >= BAIXO_INICIO && fim <= BAIXO_FIM } else { fim <= longe + (16 << 30) };
    let mut tabela = None;
    let mut total = 0u64;
    for p in todas {
        let p = p?;
        if p.tipo != 1 || p.tam == 0 { continue; }
        let de = base.checked_add(p.onde)?;
        let fim = de.checked_add(p.tam)?;
        total = total.checked_add(p.tam)?;
        if !cabe(de, fim) || total > 4 << 30 || p.tam_arquivo > p.tam || p.no_arquivo % QUADRO != de % QUADRO { return None; }
        let fim_arquivo = p.no_arquivo.checked_add(p.tam_arquivo)?;
        if fim_arquivo > b.len() as u64 { return None; }
        if p.no_arquivo <= onde && onde + quantas * 56 <= fim_arquivo { tabela = Some(de + (onde - p.no_arquivo)); }
        let jeito = if p.marcas & 1 != 0 { CODIGO } else { DADOS } | if p.marcas & 2 != 0 { ESCRITA } else { 0 };
        let (mut inicio, ultima) = (de & !(QUADRO - 1), fim.next_multiple_of(QUADRO));
        // Duas partes podem dividir uma pagina, se o jeito for o mesmo
        if let Some(j) = paginas::jeito_do_usuario(inicio) {
            if j != jeito { return None; }
            inicio += QUADRO;
        }
        if inicio < ultima && paginas::pedacos(inicio, ultima).next().is_some() { return None; }
        // As paginas cheias vem do arquivo quando forem tocadas. A do fim tem zeros depois dos dados: vai agora.
        let cheias = ((de + p.tam_arquivo) & !(QUADRO - 1)).max(inicio);
        if inicio < cheias { paginas::reserva_de(inicio, cheias, jeito, im.clone(), p.no_arquivo + inicio - de)?; }
        if cheias < ultima { paginas::reserva(cheias, ultima, jeito, || {})?; }
        let dados = |a: u64, f: u64| (a < f).then(|| (a, &b[(p.no_arquivo + a - de) as usize..(p.no_arquivo + f - de) as usize]));
        for (a, d) in [dados(de, inicio.min(de + p.tam_arquivo)), dados(cheias.max(de), de + p.tam_arquivo)].into_iter().flatten() { copia(a, d)?; }
    }
    let entrada = base.checked_add(n::<8>(b, 24)?)?;
    if paginas::jeito_do_usuario(entrada)? & !ESCRITA != CODIGO { return None; }
    Some((entrada, tabela.unwrap_or(0), quantas))
}

/// O programa inteiro na faixa dos programas, com o carregador dele e a pilha
pub fn carrega(im: &Rc<Imagem>, carregador: Option<&Rc<Imagem>>) -> Option<Carga> {
    let (entrada, tabela, partes) = poe_na_memoria(im, USUARIO)?;
    let (comeco, base) = match carregador {
        Some(c) => { if n::<2>(&c.dados, 16)? != 3 || quem_carrega(&c.dados).is_some() { return None; } (poe_na_memoria(c, CARREGADOR)?.0, CARREGADOR) }
        None => (entrada, 0),
    };
    paginas::reserva(PILHA_FIM - PILHA_TAM, PILHA_FIM, DADOS | ESCRITA, || {})?;
    Some(Carga { comeco, entrada, tabela, partes, carregador: base })
}
