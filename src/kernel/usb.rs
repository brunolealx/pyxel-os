// O que esta ligado no USB: acha os aparelhos, tambem atras de hubs, e liga teclados, mouses e pendrives.
// So o terminal mexe na lista. A interrupcao do timer so recebe as teclas e o mouse e avisa que algo mudou.
use alloc::{format, string::String, vec, vec::Vec};
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::controlador::{self, Canal, Erro, Hub, Lugar, LENTA, MUDOU, RAPIDA, SUPER};
use super::{janela, mouse, pci::Placa, teclado, uhci};
use super::{ehci, ohci, pendrive};

const NIVEIS: u8 = 5; // hubs em fila, o limite do USB
const TENTATIVAS: usize = 3;
const ERROS_MAX: u8 = 10;

// Pedidos
const DO_APARELHO: u8 = 0x80;
const DA_CLASSE: u8 = 0x20;
const DA_PARTE: u8 = 0x21;
const DO_HUB: u8 = 0xA0;
const DA_PORTA: u8 = 0x23;
const COMO_ESTA: u8 = 0;
const APAGA: u8 = 1;
const LIGA: u8 = 3;
const DESCREVE: u8 = 6;
const ESCOLHE: u8 = 9;

// Tipos de descricao
const APARELHO: u8 = 1;
const JEITO: u8 = 2;
const DOS_RELATOS: u8 = 0x21;
const RELATO: u8 = 0x22;
const TEXTO: u8 = 3;
const PARTE: u8 = 4;
const CANAL: u8 = 5;
const DA_CLASSE_DELA: u8 = 0x24; // so nas partes de rede
const HUB: u8 = 0x29;
const HUB_3: u8 = 0x2A;
const CANAL_3: u8 = 0x30;

// Porta de um hub
const REINICIA: u16 = 4;
const COM_FORCA: u16 = 8;
const TROCOU: u32 = 1 << 16;

/// O numero e novo a cada ligacao, mesmo que a porta e a vaga sejam as mesmas.
#[derive(Clone, Copy, PartialEq)]
pub struct Guardador { numero: u32, pub controle: usize, pub vaga: u8, pub parte: u8, pub dentro: u8, pub fora: u8, pub partes: u8 }

/// Um adaptador de rede. O numero e novo a cada ligacao, como o de um pendrive. `parte`: o tamanho em que os pacotes sao divididos.
#[derive(Clone, Copy, PartialEq)]
pub struct Rede { numero: u32, pub controle: usize, pub vaga: u8, pub dentro: u8, pub fora: u8, pub parte: u16, pub mac: [u8; 6] }

/// Quem entende o que um canal de avisos diz
pub enum Entrada { Teclado(teclado::Usb), Mouse(mouse::Usb) }

impl Entrada {
    pub fn chegou(&mut self, dados: &[u8]) { match self { Entrada::Teclado(t) => t.chegou(dados), Entrada::Mouse(m) => m.chegou(dados) } }
    /// Ele saiu, ou parou: nada pode ficar apertado
    pub fn solta_tudo(&mut self) { if let Entrada::Teclado(t) = self { t.chegou(&[0; 8]); } }
    pub fn nome(&self) -> &'static str { if let Entrada::Teclado(_) = self { "teclado" } else { "mouse" } }
}

enum Papel { Entrada, Guardador(Guardador), Rede(Rede), Hub(u8), Outro, NaoResponde }

struct Aparelho {
    lugar: Lugar,
    velocidade: u8,
    /// O hub USB 2, e a porta dele, por onde passam os aparelhos USB 1
    tradutor: Option<(u8, u8)>,
    vaga: u8, // zero se nao respondeu
    /// Quem fez, e o modelo
    marca: (u16, u16),
    nome: String,
    papel: Papel,
    erros: u8,
    olhado: bool,
}

static mut APARELHOS: Vec<Aparelho> = Vec::new();
static CUIDANDO: AtomicBool = AtomicBool::new(false);
static mut NUMERO: u32 = 0;
fn numero() -> u32 { unsafe { NUMERO += 1; NUMERO } }
// O adaptador em uso, ou o que pode ser usado. As tarefas dos programas tambem olham, entao nao e a lista.
static mut REDE: Option<Rede> = None;

fn aparelhos() -> &'static mut Vec<Aparelho> { unsafe { &mut *addr_of_mut!(APARELHOS) } }

fn aviso(texto: &str) { super::por_cima(janela::AMARELO, texto); }

/// O timer bateu
pub fn tique() {
    controlador::atende();
    teclado::repete();
}

pub fn mudou() -> bool { MUDOU.load(Relaxed) }

/// Se ha um driver para esse controlador
pub fn driver(p: &Placa) -> Option<&'static str> {
    if p.e_xhci() { Some("USB 3") } else if p.e_usb(ehci::JEITO) { Some("USB 2") } else if p.e_usb(ohci::JEITO) || p.e_usb(uhci::JEITO) { Some("USB 1") } else { None }
}

/// Liga os controladores e o que ja estiver neles
pub fn instala() {
    let mut algum = false;
    for (p, certo) in controlador::instala() {
        crate::diz!("[usb] controlador {:04x}:{:04x} {}", p.marca, p.modelo, if certo { "ligado" } else { "nao respondeu" });
        algum |= certo;
    }
    if !algum { return; }
    // Tempo de os aparelhos perceberem que ha alguem do outro lado
    controlador::dorme(200);
    MUDOU.store(true, Relaxed);
    cuida();
}

/// Se algo mudou, acha o que chegou e esquece o que saiu. So o terminal chama.
pub fn cuida() {
    if !mudou() || CUIDANDO.swap(true, Relaxed) { return; }
    MUDOU.store(false, Relaxed);
    let vivos = controlador::portas();
    // Um controlador que parou leva junto o que estava nele
    while let Some(i) = aparelhos().iter().position(|a| !vivos.iter().any(|v| v.0 == a.lugar.controle)) {
        aviso(&format!("  [usb: {} parou, com o controlador]", aparelhos()[i].nome));
        let l = aparelhos()[i].lugar;
        esquece(l);
    }
    for (c, portas) in vivos {
        for p in 1..=portas {
            let v = controlador::ve_porta(c, p);
            let lugar = Lugar { controle: c, raiz: p, rota: 0, nivel: 0, hub: 0, porta: p };
            confere(lugar, v & controlador::LIGADO != 0, v & controlador::TROCOU != 0);
        }
    }
    // Um hub pode ter outro dentro: vai ate nao sobrar nenhum sem olhar
    let mut vistos = Vec::new();
    while let Some(i) = aparelhos().iter().position(|a| matches!(a.papel, Papel::Hub(_)) && !vistos.contains(&(a.lugar.controle, a.vaga))) {
        vistos.push((aparelhos()[i].lugar.controle, aparelhos()[i].vaga));
        olha_hub(i);
    }
    retoma_parados();
    mostra_a_rede();
    CUIDANDO.store(false, Relaxed);
}

// Um adaptador que chegou como CD vira rede: ele sai da porta e volta, e `MUDOU` avisa
fn mostra_a_rede() {
    for a in aparelhos().iter_mut() {
        let Papel::Guardador(g) = a.papel else { continue };
        if a.olhado || !parece_rede(&a.nome) { continue; }
        a.olhado = true;
        if pendrive::tira_cd(g) { aviso(&format!("  [usb: tirei o CD de {}, para ele virar rede]", a.nome)); }
        return;
    }
}

fn parece_rede(nome: &str) -> bool {
    nome.split(|c: char| !c.is_ascii_alphanumeric()).any(|p| ["LAN", "NIC", "Ethernet", "Network"].iter().any(|r| p.eq_ignore_ascii_case(r)))
}

/// O adaptador de rede que esta ligado, se houver
pub fn rede() -> Option<Rede> { super::interrupcoes::sem_interrupcoes(|| unsafe { *addr_of_mut!(REDE) }) }

fn confere_rede() {
    let agora = aparelhos().iter().find_map(|a| if let Papel::Rede(r) = a.papel { Some(r) } else { None });
    super::interrupcoes::sem_interrupcoes(|| unsafe { *addr_of_mut!(REDE) = agora });
}

// Um teclado ou hub que parou por erro de comunicacao volta, a menos que erre sempre
fn retoma_parados() {
    let mut i = 0;
    while i < aparelhos().len() {
        let a = &mut aparelhos()[i];
        i += 1;
        if a.vaga == 0 || !controlador::parou(a.lugar.controle, a.vaga) { continue; }
        a.erros += 1;
        if a.erros <= ERROS_MAX && controlador::retoma(a.lugar.controle, a.vaga).is_ok() { continue; }
        // Fica na lista sem vaga, para nao ser procurado de novo ate sair da porta
        let l = a.lugar;
        aviso(&format!("  [usb: {} parou de responder]", a.nome));
        esquece(l);
        aparelhos().push(sem_resposta(l));
        i = 0;
    }
}

fn sem_resposta(lugar: Lugar) -> Aparelho {
    Aparelho { lugar, velocidade: 0, tradutor: None, vaga: 0, marca: (0, 0), olhado: false, nome: String::from("aparelho que nao respondeu"), papel: Papel::NaoResponde, erros: 0 }
}

fn confere(lugar: Lugar, ligado: bool, trocou: bool) {
    let ja = aparelhos().iter().position(|a| a.lugar == lugar);
    if let Some(i) = ja {
        if ligado && !trocou { return; }
        let nome = core::mem::take(&mut aparelhos()[i].nome);
        esquece(lugar);
        if !ligado { aviso(&format!("  [usb: saiu {nome}]")); }
    }
    if !ligado { return; }
    let novo = match chegou(lugar) {
        Some(novo) => novo,
        // O USB 2 passou a porta para o USB 1 ao lado, que vai achar o aparelho. Ou ele saiu.
        None if lugar.hub == 0 && controlador::ve_porta(lugar.controle, lugar.raiz) & controlador::LIGADO == 0 => return,
        None => sem_resposta(lugar),
    };
    aviso(&format!("  [usb: {}]", novo.nome));
    aparelhos().push(novo);
    confere_rede();
}

/// Tira da lista o que esta nesse lugar, e o que estiver ligado nele
fn esquece(lugar: Lugar) {
    let Some(i) = aparelhos().iter().position(|a| a.lugar == lugar) else { return };
    let a = aparelhos().swap_remove(i);
    // Antes de a vaga poder ser de outro
    confere_rede();
    if a.vaga == 0 { return; }
    while let Some(filho) = aparelhos().iter().map(|f| f.lugar).find(|f| f.controle == lugar.controle && f.hub == a.vaga) { esquece(filho); }
    controlador::fecha(lugar.controle, a.vaga);
}

fn chegou(l: Lugar) -> Option<Aparelho> {
    // O encaixe leva um tempo para firmar
    controlador::dorme(100);
    for t in 0..TENTATIVAS {
        let (velocidade, tradutor) = if l.hub == 0 {
            (controlador::acorda_porta(l.controle, l.raiz, t > 0), None)
        } else {
            let pai = aparelhos().iter().find(|a| a.lugar.controle == l.controle && a.vaga == l.hub)?;
            let tradutor = if pai.velocidade == RAPIDA { Some((pai.vaga, l.porta)) } else { pai.tradutor };
            (acorda_no_hub(&l, pai.velocidade >= SUPER, t > 0), tradutor)
        };
        let Some(velocidade) = velocidade else { continue };
        let tradutor = tradutor.filter(|_| velocidade < RAPIDA);
        let Ok(vaga) = controlador::abre(&l, velocidade, tradutor) else { continue };
        match conhece(&l, vaga, velocidade) {
            Ok((papel, nome, marca)) => return Some(Aparelho { lugar: l, velocidade, tradutor, vaga, marca, olhado: false, nome, papel, erros: 0 }),
            Err(_) => controlador::fecha(l.controle, vaga),
        }
    }
    None
}

fn descricao(l: &Lugar, vaga: u8, tipo: u8, qual: u8, lingua: u16, para: &mut [u8]) -> Result<(), Erro> {
    controlador::pede(l.controle, vaga, DO_APARELHO, DESCREVE, (tipo as u16) << 8 | qual as u16, lingua, para)
}

// So letras que a tela tem. Quem escreve e o aparelho, entao pode vir qualquer coisa.
fn texto(l: &Lugar, vaga: u8, qual: u8) -> Option<String> {
    if qual == 0 { return None; }
    let mut v = [0; 255];
    descricao(l, vaga, TEXTO, 0, 0, &mut v[..4]).ok()?;
    let lingua = u16::from_le_bytes([v[2], v[3]]);
    descricao(l, vaga, TEXTO, qual, lingua, &mut v).ok()?;
    let fim = (v[0] as usize).clamp(2, 82);
    let s: String = v[2..fim].chunks_exact(2).map(|p| if p[1] == 0 && matches!(p[0], b' '..=b'~') { p[0] as char } else { ' ' }).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| String::from(s))
}

/// Pergunta ao aparelho o que ele e, e liga se for algo que o kernel sabe usar
fn conhece(l: &Lugar, vaga: u8, velocidade: u8) -> Result<(Papel, String, (u16, u16)), Erro> {
    let c = l.controle;
    let mut d = [0; 18];
    descricao(l, vaga, APARELHO, 0, 0, &mut d[..8])?;
    if velocidade < RAPIDA && velocidade != LENTA && d[7] != 8 {
        if !matches!(d[7], 16 | 32 | 64) { return Err(Erro::Falhou); }
        controlador::muda_pacote(c, vaga, d[7] as u16)?;
    }
    descricao(l, vaga, APARELHO, 0, 0, &mut d)?;
    let marca = (u16::from_le_bytes([d[8], d[9]]), u16::from_le_bytes([d[10], d[11]]));
    conhece_o_papel(l, vaga, velocidade, &d).map(|(papel, nome)| (papel, nome, marca))
}

fn conhece_o_papel(l: &Lugar, vaga: u8, velocidade: u8, d: &[u8; 18]) -> Result<(Papel, String), Erro> {
    let c = l.controle;
    let nome = texto(l, vaga, d[15]);
    let com_nome = |o_que: &str| match &nome { Some(n) => format!("{o_que} {n}"), None => String::from(o_que) };

    // O jeito padrao de um adaptador de rede quase nunca e o primeiro
    if controlador::com_pacotes(c) {
        for i in 0..d[17].min(4) {
            let tudo = le_jeito(l, vaga, i)?;
            let Some(r) = acha_rede(&tudo) else { continue };
            return Ok((Papel::Rede(liga_rede(l, vaga, velocidade, tudo[5], r)?), com_nome("adaptador de rede")));
        }
    }
    let tudo = le_jeito(l, vaga, 0)?;
    let partes = escolhe_partes(&tudo, d[4] == 9);
    let Some(&Parte { tipo: oque, parte, ref canais, .. }) = partes.first() else { return Ok((Papel::Outro, com_nome("aparelho que ainda nao sei usar,"))) };
    let liga = || controlador::pede(c, vaga, 0, ESCOLHE, tudo[5] as u16, 0, &mut []);
    match oque {
        Tipo::Teclado | Tipo::Mouse => {
            // Um receptor sem fio e um teclado e um mouse no mesmo aparelho
            let todos: Vec<Canal> = partes.iter().map(|p| p.canais[0]).collect();
            controlador::configura(c, vaga, velocidade, &todos, None)?;
            liga()?;
            let mut nomes: Vec<&str> = Vec::new();
            for p in &partes {
                let pede = |tipo, qual, valor| controlador::pede(c, vaga, tipo, qual, valor, p.parte as u16, &mut []);
                let e = if let Tipo::Teclado = p.tipo {
                    // O formato simples, que todo teclado sabe
                    let _ = pede(DA_PARTE, 0x0B, 0);
                    Entrada::Teclado(teclado::Usb::default())
                } else {
                    let mut relato = vec![0; (p.relato as usize).min(controlador::PEDIDO)];
                    let leu = !relato.is_empty() && controlador::pede(c, vaga, DO_APARELHO | 1, DESCREVE, (RELATO as u16) << 8, p.parte as u16, &mut relato).is_ok();
                    let f = if leu { mouse::Formato::novo(&relato) } else { None };
                    if p.simples { let _ = pede(DA_PARTE, 0x0B, f.is_some() as u16); }
                    let Some(f) = f.or(p.simples.then_some(mouse::Formato::SIMPLES)) else { continue };
                    Entrada::Mouse(mouse::Usb::novo(f))
                };
                // Sem repetir a mesma coisa a toa
                let _ = pede(DA_PARTE, 0x0A, 0);
                if !nomes.contains(&e.nome()) { nomes.push(e.nome()); }
                controlador::escuta(c, vaga, p.canais[0].indice(), Some(e))?;
            }
            if nomes.is_empty() { return Ok((Papel::Outro, com_nome("aparelho que ainda nao sei usar,"))); }
            Ok((Papel::Entrada, com_nome(&nomes.join(" e "))))
        }
        Tipo::Guardador => {
            controlador::configura(c, vaga, velocidade, canais, None)?;
            liga()?;
            let mut ultimo = [0];
            // Quem so tem um disco pode recusar a pergunta
            let partes = match controlador::pede(c, vaga, DO_APARELHO | DA_PARTE, 0xFE, 0, parte as u16, &mut ultimo) {
                Ok(()) => ultimo[0].min(15) + 1,
                Err(Erro::Sumiu) => return Err(Erro::Sumiu),
                Err(_) => 1,
            };
            let qual = |entra: bool| canais.iter().find(|k| (k.endereco & 0x80 != 0) == entra).map(Canal::indice).ok_or(Erro::Falhou);
            Ok((Papel::Guardador(Guardador { numero: numero(), controle: c, vaga, parte, dentro: qual(true)?, fora: qual(false)?, partes }), com_nome("pendrive")))
        }
        Tipo::Hub => {
            if l.nivel >= NIVEIS { return Ok((Papel::Outro, String::from("hub alem do limite do USB"))); }
            // Primeiro o que ele e, porque o controlador tambem precisa saber
            let usb3 = velocidade >= SUPER;
            let mut h = [0; 7];
            controlador::pede(c, vaga, DO_HUB, DESCREVE, (if usb3 { HUB_3 } else { HUB } as u16) << 8, 0, &mut h)?;
            let portas = h[2].min(15);
            controlador::configura(c, vaga, velocidade, canais, Some(Hub { portas, tempo: if velocidade == RAPIDA { h[3] >> 5 & 3 } else { 0 } }))?;
            liga()?;
            // O nivel em que ele esta, para achar a parte dele no caminho
            if usb3 { controlador::pede(c, vaga, DA_CLASSE, 12, l.nivel as u16, 0, &mut [])?; }
            for p in 1..=portas { controlador::pede(c, vaga, DA_PORTA, LIGA, COM_FORCA, p as u16, &mut [])?; }
            controlador::dorme(h[5] as u64 * 2 + 100);
            controlador::escuta(c, vaga, canais[0].indice(), None)?;
            Ok((Papel::Hub(portas), com_nome("hub")))
        }
    }
}

/// Um dos jeitos em que o aparelho pode trabalhar, com tudo que ha nele
fn le_jeito(l: &Lugar, vaga: u8, qual: u8) -> Result<Vec<u8>, Erro> {
    let mut cabeca = [0; 9];
    descricao(l, vaga, JEITO, qual, 0, &mut cabeca)?;
    let mut tudo = vec![0; (u16::from_le_bytes([cabeca[2], cabeca[3]]) as usize).clamp(9, controlador::PEDIDO)];
    descricao(l, vaga, JEITO, qual, 0, &mut tudo)?;
    Ok(tudo)
}

/// As partes de um adaptador CDC-ECM: a que recebe ordens, e a dos dados, que so tem canais em um dos jeitos dela (`outro`).
/// `mac`: o texto em que esta o endereco.
struct PartesDaRede { ordens: u8, dados: u8, outro: u8, canais: Vec<Canal>, mac: u8 }

fn acha_rede(tudo: &[u8]) -> Option<PartesDaRede> {
    let (mut ordens, mut dados, mut mac) = (None, None, 0);
    let mut resto = tudo;
    let mut aqui = (0, 0, 0); // classe, parte, jeito dela
    let mut canais: Vec<Canal> = Vec::new();
    while resto.len() >= 2 {
        let n = resto[0] as usize;
        if n < 2 || n > resto.len() { break; }
        let (d, depois) = resto.split_at(n);
        resto = depois;
        match d[1] {
            PARTE if n >= 9 => {
                aqui = (d[5], d[2], d[3]);
                canais.clear();
                if (d[5], d[6]) == (2, 6) { ordens = Some(d[2]); }
            }
            // Qual e a parte dos dados, e o endereco
            DA_CLASSE_DELA if ordens == Some(aqui.1) && aqui.0 == 2 => match d[2..] { [6, _, s, ..] => dados = Some(s), [15, m, ..] => mac = m, _ => {} },
            CANAL if n >= 7 && dados == Some(aqui.1) && d[3] & 3 == 2 => {
                let pacote = u16::from_le_bytes([d[4], d[5]]) & 0x7FF;
                let k = Canal { endereco: d[2], tipo: 2, pacote, intervalo: 0, rajada: 0 };
                if pacote > 0 && k.indice() > 1 && canais.iter().all(|j| (j.endereco ^ k.endereco) & 0x80 != 0) { canais.push(k); }
                if canais.len() == 2 { return Some(PartesDaRede { ordens: ordens?, dados: dados?, outro: aqui.2, canais, mac }); }
            }
            _ => {}
        }
    }
    None
}

fn liga_rede(l: &Lugar, vaga: u8, velocidade: u8, jeito: u8, r: PartesDaRede) -> Result<Rede, Erro> {
    let c = l.controle;
    // O endereco vem escrito, em 12 letras
    let escrito = texto(l, vaga, r.mac).filter(|t| t.len() == 12 && t.is_ascii()).ok_or(Erro::Falhou)?;
    let mut mac = [0; 6];
    for (i, b) in mac.iter_mut().enumerate() { *b = u8::from_str_radix(&escrito[i * 2..i * 2 + 2], 16).map_err(|_| Erro::Falhou)?; }
    controlador::configura(c, vaga, velocidade, &r.canais, None)?;
    controlador::pede(c, vaga, 0, ESCOLHE, jeito as u16, 0, &mut [])?;
    controlador::pede(c, vaga, 1, 11, r.outro as u16, r.dados as u16, &mut [])?;
    // Para mim, para grupos e para todos. Quem nao sabe escolher manda tudo.
    match controlador::pede(c, vaga, DA_PARTE, 0x43, 2 | 4 | 8, r.ordens as u16, &mut []) { Err(Erro::Sumiu) => return Err(Erro::Sumiu), _ => {} }
    let qual = |entra: bool| r.canais.iter().find(|k| (k.endereco & 0x80 != 0) == entra).ok_or(Erro::Falhou);
    let (dentro, fora) = (qual(true)?, qual(false)?);
    for k in [dentro, fora] { super::xhci::abre_pacotes(c, vaga, k.indice())?; }
    Ok(Rede { numero: numero(), controle: c, vaga, dentro: dentro.indice(), fora: fora.indice(), parte: fora.pacote, mac })
}

#[derive(Clone, Copy)]
enum Tipo { Teclado, Mouse, Guardador, Hub }

/// Uma parte que o kernel sabe usar. `relato`: o tamanho da descricao do que ela manda.
struct Parte { tipo: Tipo, parte: u8, canais: Vec<Canal>, simples: bool, relato: u16 }

/// As partes do aparelho que o kernel sabe usar: so a primeira, ou todos os teclados e mouses
fn escolhe_partes(tudo: &[u8], e_hub: bool) -> Vec<Parte> {
    // Cada parte, com os canais que vem depois dela
    let mut partes: Vec<(Option<Tipo>, Parte)> = Vec::new();
    let mut resto = tudo;
    while resto.len() >= 2 {
        let n = resto[0] as usize;
        if n < 2 || n > resto.len() { break; }
        let (d, depois) = resto.split_at(n);
        resto = depois;
        match d[1] {
            PARTE if n >= 9 => {
                let tipo = match (d[3], d[5], d[6], d[7]) {
                    (0, 3, 1, 1) => Some(Tipo::Teclado),
                    // Os que nao dizem o que sao podem ser um mouse: a descricao do relato conta
                    (0, 3, 1, 2) | (0, 3, 0, _) => Some(Tipo::Mouse),
                    (0, 8, 6, 0x50) => Some(Tipo::Guardador),
                    (0, 9, ..) if e_hub => Some(Tipo::Hub),
                    _ => None,
                };
                partes.push((tipo, Parte { tipo: Tipo::Hub, parte: d[2], canais: Vec::new(), simples: d[6] == 1, relato: 0 }));
            }
            DOS_RELATOS if n >= 9 && d[6] == RELATO => if let Some(p) = partes.last_mut() { p.1.relato = u16::from_le_bytes([d[7], d[8]]); },
            CANAL if n >= 7 => if let Some(p) = partes.last_mut() {
                let pacote = u16::from_le_bytes([d[4], d[5]]);
                p.1.canais.push(Canal { endereco: d[2], tipo: d[3] & 3, pacote: pacote & 0x7FF, intervalo: d[6], rajada: (pacote >> 11 & 3) as u8 });
            },
            CANAL_3 if n >= 6 => if let Some(k) = partes.last_mut().and_then(|p| p.1.canais.last_mut()) { k.rajada = d[2].min(15); },
            _ => {}
        }
    }
    let mut boas: Vec<Parte> = Vec::new();
    for (tipo, p) in partes {
        let Some(tipo) = tipo else { continue };
        let acha = |t: u8, entra: bool| p.canais.iter().copied().find(|k| k.tipo == t && (k.endereco & 0x80 != 0) == entra && k.indice() > 1 && k.pacote > 0);
        let canais = match tipo { Tipo::Guardador => acha(2, true).zip(acha(2, false)).map(|(a, b)| vec![a, b]), _ => acha(3, true).map(|k| vec![k]) };
        let Some(canais) = canais else { continue };
        let entrada = |t: Tipo| matches!(t, Tipo::Teclado | Tipo::Mouse);
        if let Some(b) = boas.first() { if !entrada(b.tipo) || !entrada(tipo) || boas.iter().any(|b| b.canais[0].indice() == canais[0].indice()) { continue; } }
        boas.push(Parte { tipo, canais, ..p });
    }
    boas
}

fn porta_do_hub(c: usize, vaga: u8, porta: u8) -> Option<u32> {
    let mut v = [0; 4];
    controlador::pede(c, vaga, DO_HUB | 3, COMO_ESTA, 0, porta as u16, &mut v).ok()?;
    let v = u32::from_le_bytes(v);
    // Apaga os avisos: cada um tem um numero, a partir de 16
    for i in (0..8).filter(|i| v >> (16 + i) & 1 != 0) {
        let qual = match i { 5 => 29, 6 => 25, 7 => 26, i => 16 + i };
        let _ = controlador::pede(c, vaga, DA_PORTA, APAGA, qual, porta as u16, &mut []);
    }
    Some(v)
}

fn olha_hub(i: usize) {
    let (l, vaga) = (aparelhos()[i].lugar, aparelhos()[i].vaga);
    let Papel::Hub(portas) = aparelhos()[i].papel else { return };
    for p in 1..=portas {
        let Some(v) = porta_do_hub(l.controle, vaga, p) else { return };
        let lugar = Lugar { rota: l.rota | (p as u32) << (4 * l.nivel), nivel: l.nivel + 1, hub: vaga, porta: p, ..l };
        confere(lugar, v & 1 != 0, v & TROCOU != 0);
    }
}

// O mesmo que `controlador::acorda_porta`, em uma porta de hub
fn acorda_no_hub(l: &Lugar, usb3: bool, de_novo: bool) -> Option<u8> {
    let (c, hub, p) = (l.controle, l.hub, l.porta);
    let mut v = porta_do_hub(c, hub, p)?;
    if !usb3 || v & 2 == 0 || de_novo {
        controlador::pede(c, hub, DA_PORTA, LIGA, REINICIA, p as u16, &mut []).ok()?;
        for _ in 0..40 {
            controlador::dorme(20);
            v = porta_do_hub(c, hub, p)?;
            if v & 1 << REINICIA == 0 && v & 2 != 0 { break; }
        }
        controlador::dorme(20);
    }
    if v & 3 != 3 { return None; }
    Some(if usb3 { SUPER } else if v & 1 << 9 != 0 { LENTA } else if v & 1 << 10 != 0 { RAPIDA } else { 1 })
}

pub fn guardadores() -> Vec<Guardador> {
    aparelhos().iter().filter_map(|a| if let Papel::Guardador(g) = a.papel { Some(g) } else { None }).collect()
}

/// Se ele ainda esta ligado, e respondendo
pub fn ainda_esta(g: &Guardador) -> bool { guardadores().iter().any(|o| o.numero == g.numero) && !controlador::parou(g.controle, g.vaga) }

/// Nome, quem fez e o modelo, e velocidade de tudo que esta ligado
pub fn ligados() -> impl Iterator<Item = (&'static str, (u16, u16), &'static str)> {
    aparelhos().iter().map(|a| (a.nome.as_str(), a.marca, match a.velocidade { 0 => "sem resposta", LENTA => "USB 1, 1,5 Mb/s", 1 => "USB 1, 12 Mb/s", RAPIDA => "USB 2, 480 Mb/s", _ => "USB 3, 5 Gb/s ou mais" }))
}
