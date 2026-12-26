// Sinais: um programa do Linux avisado no meio do que fazia. O kernel guarda onde ele estava na pilha dele, chama o
// tratador, e o rt_sigreturn volta para la. O desenho na pilha e o do Linux x86-64, que a libc e os programas leem.
use super::*;

const IGNORA: u64 = 1;
const NA_OUTRA_PILHA: u64 = 0x0800_0000;
const COM_VOLTA: u64 = 0x0400_0000;
const REPETE: u64 = 0x1000_0000;
const SEM_ESCONDER: u64 = 0x4000_0000;
const UMA_VEZ: u64 = 0x8000_0000;
const NUNCA_ESCONDE: u64 = bit(9) | bit(19);
// Sem tratador, estes nao fazem nada: CHLD, CONT, URG, WINCH, e os que so parariam o programa
const SEM_EFEITO: u64 = bit(17) | bit(18) | bit(23) | bit(28) | bit(19) | bit(20) | bit(21) | bit(22);
const CONTEXTO: usize = 304;
const INFORMACAO: usize = 128;
/// Quantos milissegundos depois do primeiro Ctrl+C outro fecha a forca
const INSISTE: u64 = 3000;

const fn bit(s: u64) -> u64 { 1 << (s - 1) }

/// De onde veio o sinal, para o siginfo: o codigo, e o endereco ou quem mandou
#[derive(Clone, Copy)]
pub struct Origem { pub codigo: i32, pub valor: u64 }

pub struct Sinais { pub pendente: u64, status: u32, origem: [Origem; 64] }
impl Sinais { pub const NENHUM: Self = Sinais { pendente: 0, status: 0, origem: [Origem { codigo: 0, valor: 0 }; 64] }; }

fn acao_de(e: &Estado, s: u64) -> [u64; 4] {
    let a = &e.acoes[s as usize - 1];
    core::array::from_fn(|i| u64::from_le_bytes(a[i * 8..i * 8 + 8].try_into().unwrap()))
}

fn ignorado(e: &Estado, s: u64) -> bool {
    match acao_de(e, s)[0] { 0 => SEM_EFEITO & bit(s) != 0, IGNORA => true, _ => false }
}

/// Se este fio tem um sinal para receber agora
pub fn chegou(do_programa: Option<&Estado>, f: &Fio) -> bool {
    do_programa.is_some_and(|e| (e.sinais.pendente | f.pendente) & !f.mascara != 0)
}

pub fn chegou_para_mim() -> bool { chegou(tarefas::programa().linux.as_deref(), fio()) }

fn anota(e: &mut Estado, s: u64, o: Origem) { e.sinais.origem[s as usize - 1] = o; }

/// Um sinal que este fio causou
pub fn para_mim(s: u64) {
    if ignorado(estado(), s) { return; }
    anota(estado(), s, Origem { codigo: 0x80, valor: 0 });
    fio().pendente |= bit(s);
}

/// Se este e o segundo Ctrl+C seguido. O primeiro fica anotado.
pub fn insistiu(e: &mut Estado) -> bool {
    let agora = interrupcoes::agora();
    let sim = e.ctrl_c.is_some_and(|a| agora - a < INSISTE);
    e.ctrl_c = Some(agora);
    sim
}

/// Ctrl+C. Devolve se o programa vai cuidar disso; insistir fecha.
pub fn interrompe(e: &mut Estado) -> bool {
    let agora = interrupcoes::agora();
    if acao_de(e, 2)[0] == 0 || e.ctrl_c.is_some_and(|a| agora - a < INSISTE) { return false; }
    e.ctrl_c = Some(agora);
    if !ignorado(e, 2) {
        anota(e, 2, Origem { codigo: 0x80, valor: 0 });
        e.sinais.pendente |= bit(2);
    }
    true
}

pub fn filho(e: &mut Estado, pid: u64, status: u32) -> bool {
    let [acao, marcas, ..] = acao_de(e, 17);
    if acao > IGNORA {
        let sinal = status & 127;
        e.sinais.status = if sinal == 0 { status >> 8 } else { sinal };
        anota(e, 17, Origem { codigo: if sinal == 0 { 1 } else { 2 }, valor: pid | 1000 << 32 });
        e.sinais.pendente |= bit(17);
    }
    acao != IGNORA && marcas & 2 == 0
}

/// O programa voltou para a frente: quem desenha a tela toda refaz o desenho com este sinal
pub fn tela_mudou(i: usize) {
    for j in tarefas::processos(i) {
        let Some(e) = tarefas::tarefa(j).linux.as_deref_mut() else { continue };
        if ignorado(e, 28) { continue; }
        anota(e, 28, Origem { codigo: 0x80, valor: 0 });
        e.sinais.pendente |= bit(28);
    }
}

// tkill e tgkill so alcancam os proprios fios. kill fica dentro da familia.
pub fn mata(para: u64, s: u64, fio_so: bool) -> Resultado {
    if s > 64 { return Err(EINVAL); }
    let eu = tarefas::programa().numero;
    let o = Origem { codigo: if fio_so { -6 } else { 0 }, valor: eu | 1000 << 32 };
    if fio_so {
        let alvo = tarefas::fios().find(|t| t.numero == para).ok_or(3)?;
        if s == 0 || ignorado(estado(), s) { return Ok(0); }
        if s == 9 { tarefas::fecha_atual(Fim::Sinal(9)); }
        anota(estado(), s, o);
        alvo.fio.pendente |= bit(s);
        return Ok(0);
    }
    let (mut achou, mut sai) = (false, false);
    let meu = estado().processo.grupo;
    for i in tarefas::processos(tarefas::familia()) {
        let t = tarefas::tarefa(i);
        let Some(e) = t.linux.as_deref_mut() else { continue };
        let alvo = match para as i32 {
            0 => e.processo.grupo == meu,
            -1 => t.numero != eu,
            g if g < 0 => e.processo.grupo == g.unsigned_abs() as u64,
            p => t.numero == p as u64,
        };
        if !alvo { continue; }
        achou = true;
        if s == 0 || ignorado(e, s) { continue; }
        if s == 9 {
            if t.numero == eu { sai = true; } else { tarefas::fecha(i, Fim::Sinal(9)); }
        } else {
            anota(e, s, o);
            e.sinais.pendente |= bit(s);
        }
    }
    if sai { tarefas::fecha_atual(Fim::Sinal(9)); }
    if achou { Ok(0) } else { Err(3) }
}

pub fn pendentes(p: u64, tam: u64) -> Resultado {
    if tam != 8 { return Err(EINVAL); }
    devolve(p, &[(estado().sinais.pendente | fio().pendente) & fio().mascara])
}

/// Dorme ate um sinal com tratador. `nova` troca a mascara enquanto isso.
pub fn aguarda(nova: Option<u64>) -> Resultado {
    if let Some(m) = nova {
        fio().guardada = Some(fio().mascara);
        fio().mascara = m & !NUNCA_ESCONDE;
    }
    while !chegou_para_mim() { tarefas::cede(Espera::Ate(u64::MAX)); }
    Err(EINTR)
}

/// Um erro do processador no programa. Devolve se ha um tratador para ele.
pub fn erro(q: &mut Quadro, endereco: Option<u64>) -> bool {
    let Some(e) = tarefas::programa().linux.as_deref_mut() else { return false };
    let s = match q.vetor { 0 | 16 | 19 => 8, 1 | 3 => 5, 6 => 4, 17 => 7, _ => 11 };
    // Escondido ou ignorado, o Linux fecha: sem isso o mesmo erro se repetiria para sempre
    if acao_de(e, s)[0] <= IGNORA || fio().mascara & bit(s) != 0 { return false; }
    let codigo = match (s, endereco) { (11, Some(a)) => 1 + paginas::jeito_do_usuario(a).is_some() as i32, (11, None) => 0x80, _ => 1 };
    anota(e, s, Origem { codigo, valor: endereco.unwrap_or(q.rip) });
    fio().pendente |= bit(s);
    entrega(q, None);
    true
}

#[repr(C, align(16))]
struct Contas([u8; 512]);

/// Antes de voltar ao programa. `chamada`: o numero da que estava em andamento, para repetir se for o caso.
pub fn entrega(q: &mut Quadro, chamada: Option<u64>) {
    loop {
        let (e, f) = (estado(), fio());
        let prontos = (e.sinais.pendente | f.pendente) & !f.mascara;
        if prontos == 0 {
            // Um rt_sigsuspend que nao chegou a um tratador devolve a mascara aqui
            if let Some(m) = f.guardada.take() { f.mascara = m; }
            return;
        }
        // Os erros do processador primeiro: sao deste instante
        let erros = prontos & (bit(11) | bit(7) | bit(8) | bit(4) | bit(5));
        let s = (if erros != 0 { erros } else { prontos }).trailing_zeros() as u64 + 1;
        if f.pendente & bit(s) != 0 { f.pendente &= !bit(s); } else { e.sinais.pendente &= !bit(s); }
        let [trata, marcas, volta, esconde] = acao_de(e, s);
        if ignorado(e, s) { continue; }
        if trata == 0 { tarefas::fecha_atual(Fim::Sinal(s as u8)); }
        if let Some(n) = chamada.filter(|_| q.rax == (-EINTR) as u64) {
            // Volta para a instrucao `syscall`, de 2 bytes. Dormir e esperar com prazo nunca se repetem.
            if marcas & REPETE != 0 && matches!(n, 0 | 1 | 19 | 20 | 61 | 202 | 247) { (q.rax, q.rip) = (n, q.rip - 2); }
        }
        if marcas & COM_VOLTA == 0 || monta(q, s, trata, marcas, volta).is_err() { tarefas::fecha_atual(Fim::Sinal(11)); }
        f.mascara |= esconde & !NUNCA_ESCONDE | if marcas & SEM_ESCONDER == 0 { bit(s) } else { 0 };
        if marcas & UMA_VEZ != 0 { e.acoes[s as usize - 1] = [0; 32]; }
        return;
    }
}

fn na_alternativa(rsp: u64) -> bool {
    let [de, marcas, tam] = fio().alternativa;
    marcas != 2 && rsp > de && rsp <= de + tam
}

fn monta(q: &mut Quadro, s: u64, trata: u64, marcas: u64, volta: u64) -> Resultado<()> {
    let [de, desligada, tam] = fio().alternativa;
    let usa_outra = marcas & NA_OUTRA_PILHA != 0 && desligada != 2 && !na_alternativa(q.rsp);
    // Os 128 bytes abaixo da pilha sao do codigo interrompido
    let topo = if usa_outra { de + tam } else { q.rsp.checked_sub(128).ok_or(EFAULT)? };
    let contas = topo.checked_sub(512).ok_or(EFAULT)? & !63;
    let base = (contas.checked_sub((8 + CONTEXTO + INFORMACAO) as u64).ok_or(EFAULT)? & !15).checked_sub(8).ok_or(EFAULT)?;
    if usa_outra && base < de { return Err(EFAULT); }
    confere(base, contas + 512 - base, true).ok_or(EFAULT)?;
    let mut c = Contas([0; 512]);
    unsafe { asm!("fxsave64 [{}]", in(reg) &mut c, options(nostack)); }
    poe(contas, &c.0)?;
    let o = estado().sinais.origem[s as usize - 1];
    let mascara = fio().guardada.take().unwrap_or(fio().mascara);
    let quadro = [
        volta, 0, 0, de, if desligada == 2 { 2 } else { na_alternativa(q.rsp) as u64 }, tam,
        q.r8, q.r9, q.r10, q.r11, q.r12, q.r13, q.r14, q.r15, q.rdi, q.rsi, q.rbp, q.rbx, q.rdx, q.rax, q.rcx, q.rsp, q.rip, q.rflags,
        0x33 | 0x2B << 48, 0, q.vetor, mascara, if s == 11 { o.valor } else { 0 }, contas, 0, 0, 0, 0, 0, 0, 0, 0, mascara,
        // siginfo
        s, o.codigo as u32 as u64, o.valor, if s == 17 { estado().sinais.status as u64 } else { 0 },
    ];
    let info = base + 8 + CONTEXTO as u64;
    poe(info, &[0; INFORMACAO])?;
    devolve(base, &quadro)?;
    (q.rdi, q.rsi, q.rdx, q.rax, q.rsp, q.rip) = (s, info, base + 8, 0, base, trata);
    q.rflags &= !0x500; // DF e TF
    Ok(())
}

/// O tratador terminou: tudo volta a ser como estava. A pilha pode ter sido mexida, entao so entra o que e seguro.
pub fn volta(q: &mut Quadro) -> Resultado<()> {
    let v: [u64; 38] = numeros(q.rsp)?;
    let contas = v[28];
    if contas != 0 {
        let mut c = Contas(le(contas)?);
        // Um bit reservado do MXCSR seria uma falha dentro do kernel
        let mxcsr = u32::from_le_bytes(c.0[24..28].try_into().unwrap()) & 0xFFBF;
        c.0[24..28].copy_from_slice(&mxcsr.to_le_bytes());
        unsafe { asm!("fxrstor64 [{}]", in(reg) &c, options(nostack)); }
    }
    let r = &v[5..];
    (q.r8, q.r9, q.r10, q.r11, q.r12, q.r13, q.r14, q.r15) = (r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]);
    (q.rdi, q.rsi, q.rbp, q.rbx, q.rdx, q.rax, q.rcx, q.rsp, q.rip) = (r[8], r[9], r[10], r[11], r[12], r[13], r[14], r[15], r[16]);
    q.rflags = r[17] & 0xCD5 | 0x202;
    fio().mascara = v[37] & !NUNCA_ESCONDE;
    Ok(())
}
