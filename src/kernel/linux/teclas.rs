// O teclado e a tela de uma familia de programas, como o Linux mostra: linha inteira ou letra por letra (termios).
// Tudo fica no primeiro da familia: os filhos usam o mesmo terminal.
use super::*;
use super::arquivos::NAO_ESPERA;

const EAGAIN: i64 = 11;
const ENTER_VIRA_LINHA: u32 = 0x100; // ICRNL
const AVISA: u32 = 1; // ISIG
const LINHA: u32 = 2; // ICANON
const MOSTRA: u32 = 8; // ECHO
const SOBRA: usize = 8; // uma tecla pode virar varias letras

pub struct Tela { linha: [u8; 1024], fim: usize, pronta: bool, modo: [u32; 4], letras: [u8; 20], pub grupo: u64 }
impl Tela {
    pub const NOVA: Self = Tela {
        linha: [0; 1024], fim: 0, pronta: false, grupo: 0,
        modo: [0x500, 5, 0xBF, 0x8A3B],
        // O primeiro e a disciplina; depois INTR, QUIT, ERASE, KILL, EOF, TIME, MIN...
        letras: [0, 3, 28, 127, 21, 4, 0, 1, 0, 17, 19, 26, 0, 18, 15, 23, 22, 0, 0, 0],
    };
}

fn tela() -> &'static mut Tela { &mut tarefas::tarefa(tarefas::familia()).linux.as_deref_mut().unwrap().tela }

/// Se o Ctrl+C e o Ctrl+Z chegam ao programa como letras. Uma interrupcao pergunta.
pub fn so_letras(e: &Estado) -> bool { e.tela.modo[3] & AVISA == 0 }

fn mostra(s: &str) { if tela().modo[3] & MOSTRA != 0 { mostra_texto(s.as_bytes()); } }

/// O que o programa escreveu. Se ele fez uma pergunta ao terminal, a resposta entra como se fosse digitada.
pub fn mostra_texto(b: &[u8]) {
    let m = tela().modo[1];
    let r = tarefas::escreve_do_linux(b, m & 5 == 5); // OPOST e ONLCR
    let t = tela();
    if t.fim + r.len() < t.linha.len() {
        t.linha[t.fim..t.fim + r.len()].copy_from_slice(&r);
        t.fim += r.len();
    }
}

// As teclas que nao sao letras, como um terminal comum manda
fn da_tecla(c: u8) -> &'static [u8] {
    use crate::kernel::teclado::*;
    let setas = janela::setas_de_programa();
    match c {
        CIMA => if setas { b"\x1bOA" } else { b"\x1b[A" }, BAIXO => if setas { b"\x1bOB" } else { b"\x1b[B" },
        DIREITA => if setas { b"\x1bOC" } else { b"\x1b[C" }, ESQUERDA => if setas { b"\x1bOD" } else { b"\x1b[D" },
        COMECO => b"\x1b[H", FIM => b"\x1b[F", APAGA => b"\x1b[3~", PAGINA_CIMA => b"\x1b[5~", PAGINA_BAIXO => b"\x1b[6~",
        _ => b"",
    }
}

fn tecla(c: u8) {
    let t = tela();
    match c {
        b'\r' | b'\n' => {
            t.linha[t.fim] = b'\n';
            t.fim += 1;
            t.pronta = true;
            mostra("\n");
        }
        4 => t.pronta = true, // Ctrl+D
        8 | 127 if t.fim > 0 => {
            t.fim -= 1;
            mostra("\x08 \x08");
        }
        32..=126 if t.fim + 1 < t.linha.len() => {
            t.linha[t.fim] = c;
            t.fim += 1;
            mostra((c as char).encode_utf8(&mut [0; 4]));
        }
        _ => {}
    }
}

fn crua(c: u8) {
    if matches!(c, b'\r' | 3 | 27) { janela::larga_qr(); }
    let t = tela();
    if t.fim + SOBRA > t.linha.len() { return; }
    if (128..=139).contains(&c) {
        let s = da_tecla(c);
        t.linha[t.fim..t.fim + s.len()].copy_from_slice(s);
        t.fim += s.len();
        return;
    }
    // A tecla de apagar manda o que os terminais de hoje mandam
    let c = if c == 8 { 127 } else { c };
    let c = if c == b'\r' && t.modo[0] & ENTER_VIRA_LINHA != 0 { b'\n' } else { c };
    t.linha[t.fim] = c;
    t.fim += 1;
    if matches!(c, 32..=126 | b'\n') { mostra((c as char).encode_utf8(&mut [0; 4])); }
}

fn por_linha() -> bool { tela().modo[3] & LINHA != 0 }

/// Se um read volta na hora. Tira da fila do teclado o que ja chegou.
pub fn tem_entrada() -> bool {
    while tarefas::na_frente() && !(por_linha() && tela().pronta) && tela().fim + SOBRA <= tela().linha.len() {
        let Some(c) = interrupcoes::letra_pronta() else { break };
        if por_linha() { tecla(c) } else { crua(c) }
    }
    if por_linha() { tela().pronta } else { tela().fim != 0 }
}

pub fn teclado(p: u64, tam: u64, marcas: u64) -> Resultado {
    if tam > MAX { return Err(EINVAL); }
    if tam == 0 { return Ok(0); }
    confere(p, tam, true).ok_or(EFAULT)?;
    let inicio = interrupcoes::agora();
    let (tempo, minimo) = (tela().letras[6] as u64 * 100, tela().letras[7] as usize);
    while !tem_entrada() {
        if !por_linha() && minimo == 0 && interrupcoes::agora() >= inicio + tempo { return Ok(0); }
        if marcas & NAO_ESPERA != 0 { return Err(EAGAIN); }
        if !por_linha() && minimo == 0 {
            if sinais::chegou_para_mim() { return Err(EINTR); }
            tarefas::espera_mudanca(tarefas::versao(), inicio + tempo, true);
            continue;
        }
        let c = tarefas::letra_ou(sinais::chegou_para_mim).ok_or(EINTR)?;
        if por_linha() { tecla(c) } else { crua(c) }
        pausa();
    }
    let t = tela();
    let n = t.fim.min(tam as usize);
    poe(p, &t.linha[..n])?;
    t.linha.copy_within(n..t.fim, 0);
    t.fim -= n;
    t.pronta = por_linha() && t.fim > 0;
    Ok(n as u64)
}

pub fn ioctl(fd: u64, ordem: u64, p: u64) -> Resultado {
    let a = arquivos::aberto(fd)?;
    match ordem as u32 {
        0x5421 => { // FIONBIO
            let sim = le::<4>(p)? != [0; 4];
            a.marcas = a.marcas & !NAO_ESPERA | if sim { NAO_ESPERA } else { 0 };
            return Ok(0);
        }
        0x5450 | 0x5451 => return arquivos::fcntl(fd, 2, (ordem & 1) as u64), // FIONCLEX e FIOCLEX
        0x541B if !arquivos::terminal(fd)? => return poe(p, &(espera::guardado(a.tipo) as u32).to_le_bytes()),
        _ => {}
    }
    if !arquivos::terminal(fd)? { return Err(ENOTTY); }
    match ordem as u32 {
        0x5401 => {
            let t = tela();
            let mut b = [0; 36];
            for (d, v) in b.chunks_exact_mut(4).zip(t.modo) { d.copy_from_slice(&v.to_le_bytes()); }
            b[16..].copy_from_slice(&t.letras);
            poe(p, &b)
        }
        0x5402..=0x5404 => {
            let b = le::<36>(p)?;
            let t = tela();
            for (v, d) in t.modo.iter_mut().zip(b.chunks_exact(4)) { *v = u32::from_le_bytes([d[0], d[1], d[2], d[3]]); }
            t.letras.copy_from_slice(&b[16..]);
            // TCSETSF joga fora o que nao foi lido
            if ordem == 0x5404 { t.fim = 0; while tarefas::na_frente() && interrupcoes::letra_pronta().is_some() {} }
            t.pronta = por_linha() && t.linha[..t.fim].contains(&b'\n');
            Ok(0)
        }
        0x540E => Ok(0), // TIOCSCTTY
        0x540F => {
            let g = if tela().grupo == 0 { estado().processo.grupo } else { tela().grupo };
            poe(p, &(g as u32).to_le_bytes())
        }
        0x5410 => {
            let g = u32::from_le_bytes(le(p)?) as u64;
            if !processos::tem_grupo(g) { return Err(EPERM); }
            tela().grupo = g;
            Ok(0)
        }
        0x5413 => {
            let (colunas, linhas) = janela::tamanho();
            devolve(p, &[linhas as u64 | (colunas as u64) << 16])
        }
        0x5414 => { le::<8>(p)?; Ok(0) } // quem decide o tamanho e a tela
        0x541B => { let tem = tem_entrada(); poe(p, &(if tem { tela().fim as u32 } else { 0 }).to_le_bytes()) }
        _ => Err(ENOTTY),
    }
}
