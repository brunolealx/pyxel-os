// Os fios (threads) de um programa do Linux: criar, dormir e acordar pelo futex, e terminar.
use super::*;

const EAGAIN: i64 = 11;
const ESRCH: i64 = 3;
const ETIMEDOUT: i64 = 110;

/// So a forma que cria um fio. A que cria outro programa (fork) ainda nao existe.
pub fn clone(q: &Quadro) -> Resultado {
    const FIO: u64 = 0x50F00; // VM, FS, FILES, SIGHAND, THREAD e SYSVSEM
    const TLS: u64 = 0x80000;
    const AVISA_PAI: u64 = 0x10_0000;
    const LIMPA: u64 = 0x20_0000;
    const SOLTO: u64 = 0x40_0000; // sem efeito desde o Linux 2.6
    const AVISA_FILHO: u64 = 0x100_0000;
    let (marcas, topo, pai, filho, tls) = (q.rdi, q.rsi, q.rdx, q.r10, q.r8);
    if marcas & 0x100 == 0 { return falta(56); }
    if marcas & !(TLS | AVISA_PAI | LIMPA | SOLTO | AVISA_FILHO) != FIO || topo == 0 { return Err(EINVAL); }
    let mut novo = Fio { mascara: fio().mascara, ..Fio::NOVO };
    novo.fs = if marcas & TLS != 0 { tls } else { unsafe { le_msr(FS_BASE) } };
    if novo.fs != 0 && !(USUARIO..paginas::FIM).contains(&novo.fs) { return Err(EPERM); }
    if marcas & AVISA_PAI != 0 { confere(pai, 4, true).ok_or(EFAULT)?; }
    if marcas & AVISA_FILHO != 0 { confere(filho, 4, true).ok_or(EFAULT)?; }
    if marcas & LIMPA != 0 { novo.tid = filho; }
    let mut quadro = *q;
    (quadro.rax, quadro.rsp) = (0, topo);
    let numero = tarefas::abre_fio(quadro, novo).ok_or(EAGAIN)?.numero;
    let n = (numero as u32).to_le_bytes();
    if marcas & AVISA_PAI != 0 { poe(pai, &n)?; }
    if marcas & AVISA_FILHO != 0 { poe(filho, &n)?; }
    Ok(numero)
}

pub fn sai(codigo: u8) -> ! {
    let onde = fio().tid;
    // Quem espera por ele no `join`. O endereco pode nem existir mais.
    if onde != 0 && poe(onde, &[0; 4]).is_ok() { acorda(onde, 1, u32::MAX); }
    tarefas::fecha_fio(codigo)
}

fn dormindo(onde: u64) -> impl Iterator<Item = &'static mut Fio> {
    tarefas::fios().map(|t| &mut t.fio).filter(move |f| !f.acordado && f.dorme.0 == onde)
}

fn acorda(onde: u64, quantos: u32, marcas: u32) -> u64 {
    dormindo(onde).filter(|f| f.dorme.1 & marcas != 0).take(quantos as usize).map(|f| f.acordado = true).count() as u64
}

/// Entre olhar o valor e dormir nenhum outro fio roda: a troca so acontece em `cede`
pub fn futex(onde: u64, ordem: u32, valor: u32, prazo: u64, onde2: u64, valor3: u32) -> Resultado {
    const RELOGIO_COMUM: u32 = 256;
    if ordem & !(127 | 128 | RELOGIO_COMUM) != 0 || onde % 4 != 0 { return Err(EINVAL); }
    let marcas = if matches!(ordem & 127, 9 | 10) { valor3 } else { u32::MAX };
    if marcas == 0 { return Err(EINVAL); }
    let agora_vale = || le(onde).map(u32::from_le_bytes);
    match ordem & 127 {
        0 | 9 => {
            let fim = if prazo == 0 { u64::MAX } else {
                let [s, ns] = numeros(prazo)?;
                if (s as i64) < 0 || ns >= 1_000_000_000 { return Err(EINVAL); }
                let ms = s.saturating_mul(1000).saturating_add(ns.div_ceil(1_000_000));
                // O WAIT conta a partir de agora; o WAIT_BITSET diz a hora
                let falta = if ordem & 127 == 0 { ms } else { ms.saturating_sub(relogio_ms((ordem & RELOGIO_COMUM == 0) as u64)?) };
                interrupcoes::agora().saturating_add(falta)
            };
            if agora_vale()? != valor { return Err(EAGAIN); }
            let f = fio();
            (f.dorme, f.acordado) = ((onde, marcas), false);
            tarefas::cede(Espera::Fio(fim));
            f.dorme = (0, 0);
            if core::mem::take(&mut f.acordado) { Ok(0) } else { Err(ETIMEDOUT) }
        }
        1 | 10 => { agora_vale()?; Ok(acorda(onde, valor, marcas)) }
        o @ (3 | 4) => {
            // `prazo` aqui e quantos mudam de fila
            if onde2 % 4 != 0 { return Err(EINVAL); }
            le::<4>(onde2)?;
            if o == 4 && agora_vale()? != valor3 { return Err(EAGAIN); }
            let acordou = acorda(onde, valor, u32::MAX);
            let mudou = dormindo(onde).take(prazo.min(1 << 20) as usize).map(|f| f.dorme.0 = onde2).count() as u64;
            Ok(acordou + if o == 4 { mudou } else { 0 })
        }
        _ => Err(ENOSYS),
    }
}

/// Um sinal para o proprio programa. Sem tratador, faz o que o Linux faria; entregar a um tratador ainda nao existe.
pub fn mata(para: u64, sinal: u64) -> Resultado {
    if sinal > 64 { return Err(EINVAL); }
    if para != tarefas::programa().numero && !tarefas::fios().any(|t| t.numero == para) { return Err(ESRCH); }
    if sinal == 0 { return Ok(0); }
    match u64::from_le_bytes(estado().acoes[sinal as usize - 1][..8].try_into().unwrap()) {
        0 if !matches!(sinal, 17 | 18 | 23 | 28) => tarefas::fecha_atual(Fim::Saiu(128 + sinal as u8)),
        0 | 1 => Ok(0),
        _ => falta(62),
    }
}

/// Um nucleo so
pub fn nucleos(de: u64, tam: u64, p: u64) -> Resultado {
    if de != 0 && de != tarefas::programa().numero && !tarefas::fios().any(|t| t.numero == de) { return Err(ESRCH); }
    if tam < 8 || tam % 8 != 0 { return Err(EINVAL); }
    devolve(p, &[1])?;
    Ok(8)
}
