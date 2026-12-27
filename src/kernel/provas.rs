// Testes pedidos com `kernel NOME` ou `prova NOME`: dois conferem memoria e tempo, os outros provocam erros de proposito.
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::arch::asm;
use core::hint::black_box;

use super::{interrupcoes, memoria, monte};
use super::memoria::{Mapa, QUADRO};
use crate::diz;

#[derive(Clone, Copy, PartialEq)]
pub enum Prova { Nenhuma, Memoria, Tempo, Tomadas(Option<u16>), Pacote, Qr, Ram, Pagina, Nulo, Escrita, Executa, Pilha, Panico, Realtek, Uefi }

pub const NOMES: &str = "memoria, tempo, tomadas, pacote, qr, ram, pagina, nulo,\r\n  escrita, executa, pilha ou panico";

// Estes desenhos um leitor de verdade ja leu
const SOMA_DO_QR: u32 = 0x945A4F43;
// Endereco sem memoria nenhuma por tras
const VAZIO: u64 = 0x7FFF_0000_0000;

impl Prova {
    pub fn le(nome: &[u8]) -> Option<Self> {
        Some(match nome {
            b"" => Self::Nenhuma,
            b"memoria" => Self::Memoria,
            b"tempo" => Self::Tempo,
            b"tomadas" => Self::Tomadas(None),
            _ if nome.starts_with(b"tomadas ") => Self::Tomadas(Some(core::str::from_utf8(&nome[8..]).ok()?.parse().ok()?)),
            b"pacote" => Self::Pacote,
            b"qr" => Self::Qr,
            b"ram" => Self::Ram,
            b"pagina" => Self::Pagina,
            b"nulo" => Self::Nulo,
            b"escrita" => Self::Escrita,
            b"executa" => Self::Executa,
            b"pilha" => Self::Pilha,
            b"panico" => Self::Panico,
            b"realtek" => Self::Realtek,
            b"uefi" => Self::Uefi,
            _ => return None,
        })
    }

    pub fn roda(self, mapa: &Mapa) {
        match self {
            Self::Nenhuma => {}
            Self::Tomadas(porta) => super::tomadas::prova::roda(porta),
            Self::Pacote => match super::pacote::prova() { Ok(n) => diz!("[prova] pacote certo, com {n} estragos recusados"), Err(e) => diz!("[prova] pacote ERRADO: {e}") },
            Self::Ram => match super::disco::prova_da_memoria() { Some(()) => diz!("[prova] disco na memoria certo"), None => diz!("[prova] disco na memoria ERRADO") },
            Self::Qr => match super::janela::qr::prova() { SOMA_DO_QR => diz!("[prova] QR code certo"), s => diz!("[prova] QR code ERRADO: {s:#x}") },
            Self::Memoria => {
                percorre(mapa);
                quadros();
                reaproveita();
                sobrepostos();
                diz!("[prova] memoria certa");
            }
            Self::Tempo => {
                diz!("[prova] contando 3 segundos");
                interrupcoes::espera(3000);
                diz!("[prova] passaram 3 segundos");
            }
            Self::Pagina => le_em(VAZIO),
            Self::Nulo => le_em(0),
            Self::Escrita => unsafe { asm!("mov byte ptr [{}], 0", in(reg) super::para as fn() -> ! as usize) },
            Self::Executa => {
                let codigo = Box::new([0xC3u8; 16]); // ret
                unsafe { asm!("call {}", in(reg) black_box(codigo.as_ptr())); }
            }
            Self::Pilha => { black_box(afunda(0)); }
            Self::Panico => panic!("panico de teste"),
            Self::Uefi => { super::energia::SO_UEFI.store(true, core::sync::atomic::Ordering::Relaxed); diz!("[prova] desligar e reiniciar so pela UEFI"); }
            Self::Realtek => { super::rede::testa_realtek(); diz!("[prova] a 8139 vai usar o driver das Realtek de 1 Gb/s"); }
        }
    }
}

fn le_em(endereco: u64) { unsafe { asm!("mov {0}, [{0}]", inout(reg) endereco => _, options(nostack)); } }

fn afunda(n: u64) -> u64 {
    let mut peso = [n as u8; 256];
    black_box(&mut peso);
    if n == u64::MAX { return 0; }
    afunda(n + 1) + peso[0] as u64
}

// Mapas sorteados, com trechos repetidos e um por cima do outro: cada quadro so pode sair uma vez, e so se ninguem
// mais cuidadoso o quiser
fn sobrepostos() {
    use memoria::{Trecho, Uso::*};
    let mut sorte = 0x9E37_79B9_7F4A_7C15u64;
    let mut sorteia = |n: u64| { sorte ^= sorte << 13; sorte ^= sorte >> 7; sorte ^= sorte << 17; sorte % n };
    for volta in 0..2000 {
        let mapa: Vec<Trecho> = (0..1 + sorteia(9)).map(|_| {
            let inicio = sorteia(60);
            Trecho { inicio, fim: inicio + sorteia(20), uso: [Livre, Livre, DaUefi, Outra, Reservada][sorteia(5) as usize] }
        }).collect();
        for uso in [Livre, DaUefi] {
            let mut saiu = [0u8; 80];
            memoria::reparte(|| mapa.iter().copied(), uso, |i, f| for a in i..f { saiu[a as usize] += 1; });
            for (a, &n) in saiu.iter().enumerate() {
                let tem = |u| mapa.iter().any(|t| t.uso == u && (t.inicio..t.fim).contains(&(a as u64)));
                let certo = tem(uso) && !tem(Outra) && !tem(Reservada) && !(uso == DaUefi && tem(Livre));
                assert!(n == certo as u8, "mapa sobreposto {volta}, quadro {a}");
            }
        }
    }
    diz!("[prova] 2000 mapas de memoria estranhos repartidos");
}

// Encosta em cada 2 MB de memoria, sem mudar nada: pega um pedaco que faltou nas tabelas
fn percorre(mapa: &Mapa) {
    let mut n = 0;
    for t in mapa.trechos().filter(|t| t.uso != memoria::Uso::Outra) {
        for a in (t.inicio.max(QUADRO)..t.fim).step_by(0x20_0000) {
            unsafe { black_box((a as *const u64).read_volatile()); }
            n += 1;
        }
    }
    diz!("[prova] {n} pontos da memoria lidos");
}

// Encadeia muitos quadros pelo proprio conteudo: se dois fossem o mesmo, a corrente quebraria
fn quadros() {
    let antes = memoria::livres();
    assert!(memoria::pega(antes + 1).is_none());
    let (mut ultimo, mut n) = (0u64, 0u64);
    while n < 16384 {
        let Some(q) = memoria::pega(1) else { break };
        assert!(q % QUADRO == 0);
        unsafe { (q as *mut [u64; 2]).write_volatile([ultimo, n]); }
        ultimo = q;
        n += 1;
    }
    let total = n;
    while ultimo != 0 {
        let [prox, numero] = unsafe { (ultimo as *const [u64; 2]).read_volatile() };
        n -= 1;
        assert!(numero == n, "quadro repetido em {ultimo:#x}");
        memoria::devolve(ultimo, 1);
        ultimo = prox;
    }
    assert!(n == 0 && memoria::livres() == antes);
    let junto = memoria::pega(1024).expect("4 MB seguidos");
    memoria::devolve(junto, 1024);
    assert!(memoria::livres() == antes);
    diz!("[prova] {total} quadros pegos e devolvidos");
}

#[repr(align(8192))]
struct Alinhado(u8);

fn reaproveita() {
    let (antes, uso) = monte::estado();
    let mut sorte = 0x2545_F491_4F6C_DD1Du64;
    let mut vivos: Vec<Vec<u8>> = Vec::with_capacity(64);
    for i in 0..20_000u32 {
        sorte ^= sorte << 13;
        sorte ^= sorte >> 7;
        sorte ^= sorte << 17;
        if vivos.len() == 64 || (sorte & 1 == 0 && !vivos.is_empty()) {
            let v = vivos.swap_remove((sorte >> 8) as usize % vivos.len());
            assert!(v.iter().all(|&b| b == v[0]), "memoria pisada na volta {i}");
        } else {
            vivos.push(vec![i as u8; 1 + (sorte >> 16) as usize % 3000]);
        }
    }
    drop(vivos);
    let a = Box::new(Alinhado(7));
    assert!(&*a as *const Alinhado as usize % 8192 == 0 && a.0 == 7);
    drop(a);
    let grande = vec![1u8; 3 << 20];
    assert!(grande.iter().map(|&b| b as usize).sum::<usize>() == 3 << 20);
    drop(grande);
    let frase: String = format!("{}-{}", "py", "xel");
    assert!(frase == "py-xel");
    drop(frase);
    // Com tudo devolvido, os pedacos tem que ter se juntado; so o que a prova fez crescer pode sobrar separado
    let (buracos, agora) = monte::estado();
    assert!(agora == uso && buracos <= antes + 3, "{antes} e {buracos} buracos, {uso} bytes em uso antes e {agora} depois");
    diz!("[prova] monte de volta ao que era, em {buracos} buracos");
}
