// Os arquivos dos programas. Cada um so ve a pasta `dados/NOME DELE`, se morar em `programas`, e pede ao terminal, que e quem mexe nos discos.
use alloc::{format, string::String, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::{disco, tarefas};

pub const NOME_MAX: usize = 100;
pub const ARQUIVO_MAX: usize = 16 << 20;
const PASTA: &str = "dados";

pub enum Pedido { Le(String), Grava(String, Vec<u8>), Apaga(String), Lista }

static ATENDENDO: AtomicBool = AtomicBool::new(false);

// Enquanto um e atendido, os outros esperam
pub fn ha_pedido() -> bool { !ATENDENDO.load(Relaxed) && tarefas::todas().any(|t| t.pedido.is_some()) }

/// Faz o que os programas pediram. So o terminal chama, e nunca no meio de um uso do disco.
pub fn atende() {
    if !ha_pedido() { return; }
    ATENDENDO.store(true, Relaxed);
    while let Some((numero, pasta, p)) = tarefas::todas().find_map(|t| t.pedido.take().map(|p| (t.numero, t.guarda.then(|| pasta_de(&t.nome)), p))) {
        let r = match pasta {
            Some(pasta) => faz(&pasta, p),
            None => matches!(p, Pedido::Lista).then(Vec::new),
        };
        // Ele pode ter sido fechado enquanto o disco trabalhava
        if let Some(t) = tarefas::todas().find(|t| t.numero == numero) { t.resposta = Some(r); }
    }
    ATENDENDO.store(false, Relaxed);
}

fn pasta_de(programa: &str) -> String {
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
