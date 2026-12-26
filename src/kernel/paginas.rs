// Tabelas de pagina proprias. Cada endereco aponta para ele mesmo, mas so existe o que e memoria
// ou tela: o resto, o endereco zero e a guarda da pilha dao falha de pagina.
use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::ptr::{addr_of, addr_of_mut};
use alloc::{rc::Rc, vec::Vec};
use super::linux::Imagem;

use super::interrupcoes;
use super::memoria::{self, Mapa, QUADRO};
use crate::tela;

const EXISTE: u64 = 1;
const ESCREVE: u64 = 2;
const DE_USUARIO: u64 = 4;
// Bit de cache: `instala` faz ele querer dizer "junta as escritas", bom para video
const VIDEO: u64 = 0x08;
// Bit que desliga o cache, para falar com as placas
const PLACA: u64 = 0x10;
const GRANDE: u64 = 0x80;
const NAO_EXECUTA: u64 = 1 << 63;
const ENDERECO: u64 = 0x000F_FFFF_FFFF_F000;
const DOIS_MB: u64 = 0x20_0000;

/// Faixa dos programas: 512 GB, uma entrada inteira da tabela de cima, longe de toda memoria de verdade
pub const USUARIO: u64 = 0x4000_0000_0000;
const USUARIO_ENTRADA: usize = (USUARIO >> 39) as usize;
pub const FIM: u64 = USUARIO + (1 << 39);
const RESERVA: usize = 8192; // 32 MB so para o kernel, mesmo contando as tabelas
pub const CODIGO: u64 = 0;
pub const DADOS: u64 = NAO_EXECUTA;
pub const ESCRITA: u64 = ESCREVE;
// Bits livres da entrada. SEM_ACESSO conserva o quadro presente, so para o kernel.
pub const SEM_ACESSO: u64 = 1 << 9;
pub const ANONIMA: u64 = 1 << 11;
// Bit de software acima do endereco fisico: MAP_SHARED so para leitura.
pub const COMPARTILHADA: u64 = 1 << 52;

/// Um programa feito para um endereco fixo mora na faixa de baixo, onde o kernel ve a memoria de verdade. Enquanto um
/// desses roda, o processador usa uma tabela so dele. O kernel aparece nas duas tambem com este bit ligado, e e por
/// esse outro endereco que se entra e sai dele: `pyxel_comum`, em falhas.rs, troca a tabela.
pub const ALTO: u64 = 1 << 45;
pub const BAIXO_INICIO: u64 = 0x1_0000;
pub const BAIXO_FIM: u64 = 1 << 39;
static mut RAIZ_DO_PROGRAMA: u64 = 0;
static mut CR3_DO_PROGRAMA: u64 = 0;
/// A do kernel, e a de quem vai rodar agora. Zero: serve a do kernel.
pub static mut CR3_KERNEL: u64 = 0;
pub static mut CR3_NA_VOLTA: u64 = 0;
static mut BAIXO: bool = false;

/// Se o programa montado agora mora na faixa de baixo
pub fn baixo() -> bool { unsafe { BAIXO } }
/// Se este endereco pode ser do programa montado agora
pub fn na_faixa(a: u64) -> bool { (USUARIO..FIM).contains(&a) || baixo() && (BAIXO_INICIO..BAIXO_FIM).contains(&a) }

// A tabela de cima em que esse endereco do programa mora
fn raiz_de(a: u64) -> Option<u64> {
    match a >> 39 { 0 if baixo() => Some(unsafe { RAIZ_DO_PROGRAMA }), n if n == USUARIO >> 39 => Some(unsafe { EM_USO.0 }), _ => None }
}
// As duas tabelas mostram a mesma faixa dos programas
unsafe fn espelha() {
    *(RAIZ_DO_PROGRAMA as *mut u64).add(USUARIO_ENTRADA) = *(EM_USO.0 as *const u64).add(USUARIO_ENTRADA);
    CR3_NA_VOLTA = if BAIXO { CR3_DO_PROGRAMA } else { 0 };
}

extern "C" { static __ImageBase: u8; }

// A tabela de cima (de 4 niveis) e o que ja vai em toda pagina de dados
static mut EM_USO: (u64, u64) = (0, 0);
// Quadros do programa que esta na faixa dos programas, contando as tabelas dele
static mut DO_USUARIO: usize = 0;
/// Quantos quadros o programa montado agora ocupa
pub fn usados() -> usize { unsafe { DO_USUARIO } }

/// A memoria de um programa que nao esta na faixa dos programas agora
#[derive(Default)]
pub struct Espaco { entrada: u64, embaixo: u64, baixo: bool, pub quadros: usize, regioes: Vec<Regiao> }
impl Espaco { pub const VAZIO: Self = Espaco { entrada: 0, embaixo: 0, baixo: false, quadros: 0, regioes: Vec::new() }; }

/// O que o programa pode usar, e como. So vira memoria de verdade, pagina por pagina, quando ele toca: pedir muito e
/// usar pouco nao custa nada. Em ordem, sem uma por cima da outra, e as vizinhas iguais sao uma so.
/// `fonte`: o arquivo de onde vem o conteudo, e o lugar nele em que a regiao comeca.
#[derive(Clone)]
pub struct Regiao { pub de: u64, pub fim: u64, pub jeito: u64, pub fonte: Option<(Rc<Imagem>, u64)> }
impl Regiao {
    // O que sobra dela de `a` em diante
    fn daqui(&self, a: u64) -> Self { Regiao { de: a, fonte: self.fonte.as_ref().map(|(i, o)| (i.clone(), o + a - self.de)), ..*self } }
    fn continua(&self, r: &Self) -> bool {
        self.fim == r.de && self.jeito == r.jeito && match (&self.fonte, &r.fonte) {
            (None, None) => true, (Some((a, x)), Some((b, y))) => Rc::ptr_eq(a, b) && x + (r.de - self.de) == *y, _ => false,
        }
    }
}
static mut REGIOES: Vec<Regiao> = Vec::new();
fn regioes() -> &'static mut Vec<Regiao> { unsafe { &mut *addr_of_mut!(REGIOES) } }

fn da_vez(a: u64) -> usize { regioes().partition_point(|r| r.fim <= a) }
fn regiao(a: u64) -> Option<&'static Regiao> { regioes().get(da_vez(a)).filter(|r| r.de <= a) }

// Cada mudanca poe no maximo tres a mais. Reservar antes faz ela dar certo inteira, ou nem comecar.
fn folga() -> Option<()> { regioes().try_reserve(4).ok() }

// Faz `a` ser o comeco de uma regiao, se ele estiver no meio de uma
fn corta(a: u64) -> usize {
    let i = da_vez(a);
    let v = regioes();
    if let Some(resto) = v.get(i).filter(|r| r.de < a).map(|r| r.daqui(a)) {
        v[i].fim = a;
        v.insert(i + 1, resto);
        return i + 1;
    }
    i
}

fn junta(de: usize, ate: usize) {
    let v = regioes();
    for i in (de.max(1)..=ate).rev() {
        if i < v.len() && v[i - 1].continua(&v[i]) { v[i - 1].fim = v[i].fim; v.remove(i); }
    }
}

/// Os pedacos com dono dentro da faixa, cortados nas pontas dela
pub fn pedacos(de: u64, fim: u64) -> impl Iterator<Item = Regiao> {
    regioes()[da_vez(de)..].iter().take_while(move |r| r.de < fim).map(move |r| Regiao { fim: r.fim.min(fim), ..r.daqui(r.de.max(de)) })
}
/// Se a faixa inteira tem dono
pub fn inteira(de: u64, fim: u64) -> bool { pedacos(de, fim).map(|r| r.fim - r.de).sum::<u64>() == fim - de }

/// O primeiro buraco desse tamanho
pub fn buraco(de: u64, fim: u64, tam: u64) -> Option<u64> {
    let mut a = de;
    for r in pedacos(de, fim) {
        if r.de - a >= tam { return Some(a); }
        a = r.fim;
    }
    (fim.checked_sub(a)? >= tam).then_some(a)
}

/// O que estava na faixa deixa de ser do programa
pub fn esvazia(de: u64, fim: u64, pausa: fn()) -> Option<()> {
    folga()?;
    let i = corta(de);
    let j = corta(fim);
    regioes().drain(i..j);
    larga_quadros(de, fim, pausa);
    Some(())
}

/// So os quadros. Quem tocar de novo encontra zeros.
pub fn larga_quadros(de: u64, fim: u64, pausa: fn()) {
    let (mut a, mut n) = (de, 0);
    while let Some(p) = presente(a, fim) {
        retira(p);
        a = p + QUADRO;
        n += 1;
        if n % 256 == 0 { pausa(); }
    }
}

/// A faixa passa a ser do programa, zerada. O que havia nela some.
pub fn reserva(de: u64, fim: u64, jeito: u64, pausa: fn()) -> Option<()> { inclui(Regiao { de, fim, jeito, fonte: None }, pausa) }
/// A mesma coisa, com o conteudo de um arquivo a partir de `onde`
pub fn reserva_de(de: u64, fim: u64, jeito: u64, arquivo: Rc<Imagem>, onde: u64) -> Option<()> { inclui(Regiao { de, fim, jeito, fonte: Some((arquivo, onde)) }, || {}) }

fn inclui(r: Regiao, pausa: fn()) -> Option<()> {
    let (de, fim) = (r.de, r.fim);
    folga()?;
    if pedacos(de, fim).next().is_some() { esvazia(de, fim, pausa)?; folga()?; }
    let i = da_vez(de);
    regioes().insert(i, r);
    if de < BAIXO_FIM { unsafe { BAIXO = true; espelha(); } }
    junta(i, i + 1);
    Some(())
}

/// Troca o jeito de toda a faixa, que tem de estar inteira
pub fn muda_jeito(de: u64, fim: u64, novo: impl Fn(u64) -> u64, pausa: fn()) -> Option<()> {
    folga()?;
    let i = corta(de);
    let j = corta(fim);
    for r in &mut regioes()[i..j] { r.jeito = novo(r.jeito); }
    junta(i, j);
    let (mut a, mut n) = (de, 0);
    while let Some(p) = presente(a, fim) {
        if let Some(r) = regiao(p) { protege(p, r.jeito); }
        a = p + QUADRO;
        n += 1;
        if n % 256 == 0 { pausa(); }
    }
    Some(())
}

// A proxima pagina que ja virou memoria. Pula de uma vez o que nem tabela tem.
pub fn presente(mut a: u64, fim: u64) -> Option<u64> {
    'busca: while a < fim {
        let mut t = raiz_de(a)?;
        for nivel in (0..4).rev() {
            let e = unsafe { *(t as *const u64).add((a >> (12 + 9 * nivel) & 511) as usize) };
            if e & EXISTE == 0 {
                a = (a >> (12 + 9 * nivel)).wrapping_add(1) << (12 + 9 * nivel);
                continue 'busca;
            }
            t = e & ENDERECO;
        }
        return Some(a);
    }
    None
}

// Uma pagina nova da regiao, com zeros ou com o que o arquivo tem ali
fn enche(a: u64, r: &Regiao) -> Option<()> {
    da_ao_usuario(a, r.jeito)?;
    if let Some((im, onde)) = &r.fonte {
        let dados = im.dados.get((onde + (a - r.de)) as usize..).unwrap_or(&[]);
        let n = dados.len().min(QUADRO as usize);
        let e = unsafe { *entrada_do_usuario(a)? };
        unsafe { core::ptr::copy_nonoverlapping(dados.as_ptr(), (e & ENDERECO) as *mut u8, n); }
    }
    Some(())
}

/// O programa tocou em uma pagina que e dele e ainda nao era memoria. Falso: faltou memoria. Nada: nao pode.
pub fn tocou(a: u64, erro: u64) -> Option<bool> {
    let (existia, escrita, execucao) = (erro & 1 != 0, erro & 2 != 0, erro & 16 != 0);
    let r = regiao(a)?;
    if existia || r.jeito & SEM_ACESSO != 0 || escrita && r.jeito & ESCREVE == 0 || execucao && r.jeito & NAO_EXECUTA != 0 { return None; }
    Some(enche(a & !(QUADRO - 1), r).is_some())
}

fn nova() -> u64 {
    let t = memoria::pega(1).expect("sem memoria para as tabelas de pagina");
    unsafe { core::ptr::write_bytes(t as *mut u8, 0, QUADRO as usize); }
    t
}

// Tabela para onde a entrada aponta; cria se faltar e reparte se for uma pagina de 2 MB
unsafe fn desce(e: *mut u64) -> *mut u64 {
    if *e & EXISTE == 0 {
        *e = nova() | EXISTE | ESCREVE;
    } else if *e & GRANDE != 0 {
        let (base, jeito) = (*e & ENDERECO, *e & !ENDERECO & !GRANDE);
        let t = nova();
        for i in 0..512 { *(t as *mut u64).add(i as usize) = (base + i * QUADRO) | jeito; }
        *e = t | EXISTE | ESCREVE;
    }
    (*e & ENDERECO) as *mut u64
}

// `jeito` zero tira o trecho do mapa
unsafe fn mapeia(raiz: u64, inicio: u64, fim: u64, jeito: u64) {
    let entrada = |a: u64| if jeito == 0 { 0 } else { a | jeito };
    let mut a = inicio & !(QUADRO - 1);
    let fim = fim.next_multiple_of(QUADRO);
    while a < fim {
        let indice = |nivel: u32| (a >> (12 + 9 * nivel) & 511) as usize;
        let n2 = desce((raiz as *mut u64).add(indice(3)));
        let e = desce(n2.add(indice(2))).add(indice(1));
        if a % DOIS_MB == 0 && fim - a >= DOIS_MB && (*e & EXISTE == 0 || *e & GRANDE != 0) {
            *e = if jeito == 0 { 0 } else { a | jeito | GRANDE };
            a += DOIS_MB;
        } else {
            *desce(e).add(indice(0)) = entrada(a);
            a += QUADRO;
        }
    }
}

// Codigo so executa, constantes so se leem, dados nunca executam: segue as secoes do proprio .EFI
unsafe fn mapeia_programa(raiz: u64, nx: u64) {
    let base = addr_of!(__ImageBase);
    let u16_em = |d: usize| (base.add(d) as *const u16).read_unaligned() as usize;
    let u32_em = |d: usize| (base.add(d) as *const u32).read_unaligned();
    let pe = u32_em(0x3C) as usize;
    assert!(u16_em(0) == 0x5A4D && u32_em(pe) == 0x4550, "cabecalho do .EFI sumiu da memoria");
    let secoes = pe + 24 + u16_em(pe + 20);
    for s in (0..u16_em(pe + 6)).map(|i| secoes + i * 40) {
        let (tam, inicio, tipo) = (u32_em(s + 8) as u64, u32_em(s + 12) as u64, u32_em(s + 36));
        let mut jeito = EXISTE;
        if tipo & 0x8000_0000 != 0 { jeito |= ESCREVE; }
        if tipo & 0x2000_0000 == 0 { jeito |= nx; }
        let inicio = base as u64 + inicio;
        mapeia(raiz, inicio, inicio + tam, jeito);
    }
}

// Tem alguma coisa nesse endereco?
unsafe fn tem(raiz: u64, a: u64) -> bool {
    let mut t = raiz;
    for nivel in (0..4).rev() {
        let e = *(t as *const u64).add((a >> (12 + 9 * nivel) & 511) as usize);
        if e & EXISTE == 0 { return false; }
        if e & GRANDE != 0 { return true; }
        t = e & ENDERECO;
    }
    true
}

/// Poe no mapa, sem cache, o que ainda nao estiver nele: areas das placas e tabelas da placa-mae.
///
/// # Safety
/// Tem que ser um lugar onde algo responde, e que ninguem mais use.
pub unsafe fn garante(inicio: u64, tam: u64) {
    let (raiz, dados) = EM_USO;
    let mut a = inicio & !(QUADRO - 1);
    while a < inicio + tam {
        // O que nao existia nao fica guardado no processador: nao ha o que limpar
        if !tem(raiz, a) { mapeia(raiz, a, a + QUADRO, dados | PLACA); }
        a += QUADRO;
    }
}

// A entrada da pagina de um programa, se existir
fn entrada_do_usuario(a: u64) -> Option<*mut u64> {
    unsafe {
        let mut t = raiz_de(a)?;
        for nivel in (0..4).rev() {
            let e = (t as *mut u64).add((a >> (12 + 9 * nivel) & 511) as usize);
            if *e & EXISTE == 0 { return None; }
            if nivel == 0 { return Some(e); }
            if *e & (GRANDE | DE_USUARIO) != DE_USUARIO { return None; }
            t = *e & ENDERECO;
        }
    }
    None
}

/// Onde o endereco `a` do programa fica na memoria de verdade. A primeira vez poe a memoria la.
pub fn do_usuario(a: u64) -> Option<u64> {
    let r = regiao(a)?;
    if r.jeito & SEM_ACESSO != 0 { return None; }
    if entrada_do_usuario(a).is_none() { enche(a & !(QUADRO - 1), r)?; }
    let e = unsafe { *entrada_do_usuario(a)? };
    (e & DE_USUARIO != 0).then_some(e & ENDERECO | a % QUADRO)
}

pub fn jeito_do_usuario(a: u64) -> Option<u64> { regiao(a).map(|r| r.jeito) }

fn marcas(jeito: u64) -> u64 {
    let nx = unsafe { EM_USO.1 } & NAO_EXECUTA;
    if jeito & SEM_ACESSO != 0 { EXISTE | nx | jeito & (SEM_ACESSO | ANONIMA | COMPARTILHADA) }
    else { EXISTE | DE_USUARIO | jeito & (ESCREVE | nx | ANONIMA | COMPARTILHADA) }
}

/// Se uma falha agora e por falta de memoria
pub fn apertado() -> bool { memoria::livres() < RESERVA + 512 }

/// Um quadro zerado e ate tres tabelas. Nao ha troca de tarefa no meio.
fn da_ao_usuario(a: u64, jeito: u64) -> Option<()> {
    if memoria::livres() < RESERVA + 4 { return None; }
    unsafe {
        let mut t = raiz_de(a)?;
        for nivel in (1..4).rev() {
            let e = (t as *mut u64).add((a >> (12 + 9 * nivel) & 511) as usize);
            if *e & EXISTE == 0 { *e = nova() | EXISTE | ESCREVE | DE_USUARIO; DO_USUARIO += 1; }
            if *e & (GRANDE | DE_USUARIO) != DE_USUARIO { return None; }
            t = *e & ENDERECO;
        }
        let e = (t as *mut u64).add((a >> 12 & 511) as usize);
        if *e != 0 { return None; }
        *e = nova() | marcas(jeito);
        DO_USUARIO += 1;
        espelha();
    }
    Some(())
}

// Inclusive uma pagina sem acesso
fn protege(a: u64, jeito: u64) {
    if let Some(e) = entrada_do_usuario(a) { unsafe {
        *e = *e & ENDERECO | marcas(jeito);
        asm!("invlpg [{}]", in(reg) a, options(nostack));
    } }
}

/// Desfaz o mapa antes de devolver o quadro. Solta tambem as tabelas vazias:
/// muitos MAP_FIXED esparsos nao podem reter a memoria delas.
fn retira(a: u64) {
    let (Some(e), Some(raiz)) = (entrada_do_usuario(a), raiz_de(a)) else { return };
    unsafe {
        let mut pais = [core::ptr::null_mut(); 3];
        let mut t = raiz;
        for nivel in (1..4).rev() {
            let pai = (t as *mut u64).add((a >> (12 + 9 * nivel) & 511) as usize);
            pais[nivel - 1] = pai;
            t = *pai & ENDERECO;
        }
        let q = e.replace(0) & ENDERECO;
        asm!("invlpg [{}]", in(reg) a, options(nostack));
        memoria::devolve(q, 1);
        DO_USUARIO -= 1;
        for pai in pais {
            let tabela = *pai & ENDERECO;
            if (0..512).any(|i| *(tabela as *const u64).add(i) != 0) { break; }
            *pai = 0;
            asm!("invlpg [{}]", in(reg) a, options(nostack));
            memoria::devolve(tabela, 1);
            DO_USUARIO -= 1;
        }
        espelha();
    }
}

/// Poe a memoria de outro programa na faixa dos programas, e devolve a que estava.
///
/// # Safety
/// Com as interrupcoes desligadas, ou sem nenhum programa na faixa.
pub unsafe fn troca_espaco(novo: Espaco) -> Espaco {
    let e = (EM_USO.0 as *mut u64).add(USUARIO_ENTRADA);
    let b = RAIZ_DO_PROGRAMA as *mut u64;
    let antigo = Espaco { entrada: e.read(), embaixo: b.read(), baixo: BAIXO, quadros: DO_USUARIO, regioes: core::mem::replace(regioes(), novo.regioes) };
    e.write(novo.entrada);
    b.write(novo.embaixo);
    BAIXO = novo.baixo;
    espelha();
    DO_USUARIO = novo.quadros;
    esquece();
    antigo
}

// O processador guarda traducoes: carregar as tabelas de novo faz ele esquecer
unsafe fn esquece() { asm!("mov {t}, cr3", "mov cr3, {t}", t = out(reg) _, options(nostack)); }

// Fora da faixa montada. Tambem serve para desfazer uma copia incompleta.
pub fn solta(espaco: Espaco) {
    unsafe fn larga(e: u64, nivel: u32) {
        if e & EXISTE == 0 { return; }
        let q = e & ENDERECO;
        if nivel > 0 {
            for i in 0..512 { larga(*(q as *const u64).add(i), nivel - 1); }
        }
        memoria::devolve(q, 1);
    }
    unsafe { larga(espaco.entrada, 3); larga(espaco.embaixo, 3); }
}

/// So com o programa ja terminado.
pub unsafe fn limpa_usuario() { solta(troca_espaco(Espaco::VAZIO)); }

// As tabelas sao esparsas. Copie so as entradas existentes, inclusive PROT_NONE.
// Cada quadro ja esta ligado a raiz quando o dono pode parar.
pub fn duplica(pausa: fn(&mut Espaco)) -> Option<Espaco> {
    unsafe fn copia(e: u64, destino: *mut u64, nivel: u32, novo: &mut Espaco, pausa: fn(&mut Espaco)) -> Option<()> {
        if memoria::livres() <= RESERVA { return None; }
        let q = memoria::pega(1)?;
        novo.quadros += 1;
        let origem = (e & ENDERECO) as *const u64;
        let t = q as *mut u64;
        if nivel == 0 { t.copy_from_nonoverlapping(origem, 512); } else { t.write_bytes(0, 512); }
        let entrada = q | (e & !ENDERECO);
        destino.write(entrada);
        if novo.quadros % 256 == 0 { pausa(novo); }
        if nivel > 0 {
            for i in 0..512 {
                let a = *origem.add(i);
                if a & EXISTE != 0 { copia(a, t.add(i), nivel - 1, novo, pausa)?; }
            }
        }
        Some(())
    }
    let mut novo = Espaco::VAZIO;
    novo.regioes.try_reserve_exact(regioes().len()).ok()?;
    novo.regioes.extend(regioes().iter().cloned());
    unsafe {
        if DO_USUARIO > memoria::livres().saturating_sub(RESERVA) { return None; }
        novo.baixo = BAIXO;
        for (e, destino) in [(*(EM_USO.0 as *const u64).add(USUARIO_ENTRADA), addr_of_mut!(novo.entrada)), (*(RAIZ_DO_PROGRAMA as *const u64), addr_of_mut!(novo.embaixo))] {
            if e & EXISTE != 0 && copia(e, destino, 3, &mut novo, pausa).is_none() {
                solta(novo);
                return None;
            }
        }
    }
    Some(novo)
}

/// Faz algo com um mapa como o que a UEFI deixou: toda a memoria no lugar, e o codigo dela podendo executar.
///
/// # Safety
/// So para chamar o que e da UEFI. Enquanto isso, nada fica protegido.
pub unsafe fn como_a_uefi(mapa: &Mapa, faz: impl FnOnce()) {
    let raiz = nova();
    for t in mapa.trechos() { mapeia(raiz, t.inicio, t.fim, EXISTE | ESCREVE); }
    for (t, e_placa) in mapa.da_uefi_viva() { mapeia(raiz, t.inicio, t.fim, EXISTE | ESCREVE | if e_placa { PLACA } else { 0 }); }
    interrupcoes::sem_interrupcoes(|| {
        let (antes, cr4): (u64, u64);
        asm!("mov {}, cr3", "mov {}, cr4", out(reg) antes, out(reg) cr4, options(nostack));
        let mut topo = raiz;
        if cr4 & 1 << 12 != 0 {
            topo = nova();
            *(topo as *mut u64) = raiz | EXISTE | ESCREVE;
        }
        asm!("mov cr3, {}", in(reg) topo, options(nostack));
        faz();
        asm!("mov cr3, {}", in(reg) antes, options(nostack));
    });
}

/// Monta as tabelas e passa a usa-las.
///
/// # Safety
/// Com a pilha ja trocada, as interrupcoes desligadas e `memoria` instalada.
pub unsafe fn instala(mapa: &Mapa, quadro: Option<&tela::Quadro>, guardas: impl Iterator<Item = u64>) {
    let nx = if __cpuid(0x8000_0001).edx & 1 << 20 != 0 { NAO_EXECUTA } else { 0 };
    let dados = EXISTE | ESCREVE | nx;
    let raiz = nova();
    for t in mapa.trechos() { mapeia(raiz, t.inicio, t.fim, dados); }
    if let Some(q) = quadro { mapeia(raiz, q.base, q.base + q.tamanho as u64, dados | VIDEO); }
    mapeia_programa(raiz, nx);
    mapeia(raiz, 0, QUADRO, 0);
    for g in guardas { mapeia(raiz, g, g + QUADRO, 0); }

    // EFER.NXE: sem ele, o bit de nao executar seria invalido. Desliga as entradas
    // da UEFI. So liga SCE depois de instalar a nossa entrada em linux::instala.
    asm!("rdmsr", "and eax, 0xFFFFFFFE", "or eax, {nxe:e}", "wrmsr", nxe = in(reg) if nx != 0 { 0x800 } else { 0 },
        in("ecx") 0xC000_0080u32, out("eax") _, out("edx") _, options(nostack));
    asm!("wrmsr", in("ecx") 0x174u32, in("eax") 0, in("edx") 0, options(nostack));
    // CR0.WP: o kernel tambem respeita o que e so leitura
    asm!("mov {t}, cr0", "or {t}, 0x10000", "mov cr0, {t}", t = out(reg) _, options(nostack));
    let cr4: u64;
    asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack));
    // Alguns computadores ligam com 5 niveis de tabela: ai entra mais um por cima
    let de_cima = |raiz: u64| if cr4 & 1 << 12 == 0 { raiz } else {
        let t = nova();
        *(t as *mut u64) = raiz | EXISTE | ESCREVE | DE_USUARIO; // quem protege o kernel sao os niveis de baixo
        t
    };
    // O kernel cabe inteiro nos primeiros 512 GB, que sao uma entrada so
    let kernel = *(raiz as *const u64);
    let do_programa = nova();
    for r in [raiz, do_programa] { *(r as *mut u64).add((ALTO >> 39) as usize) = kernel; }
    let topo = de_cima(raiz);
    (RAIZ_DO_PROGRAMA, CR3_DO_PROGRAMA, CR3_KERNEL) = (do_programa, de_cima(do_programa), topo);
    // PAT: o tipo 1, escolhido pelo bit VIDEO, passa a ser write-combining
    asm!("rdmsr", "and eax, 0xFFFF00FF", "or eax, 0x100", "wrmsr", in("ecx") 0x277u32, out("eax") _, out("edx") _, options(nostack));
    // Sem paginas globais: as da UEFI continuariam valendo depois da troca
    asm!("mov cr4, {}", in(reg) cr4 & !(1 << 7), options(nostack));
    asm!("mov cr3, {}", in(reg) topo, options(nostack));
    EM_USO = (raiz, dados);
}
