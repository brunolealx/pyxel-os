// Conversas de teste do terminal.
use super::*;
use crate::{diz, kernel::interrupcoes::espera};

const CLIENTE: u64 = u64::MAX;
const SERVIDOR: u64 = CLIENTE - 1;

macro_rules! confere {
    ($c:expr) => {
        if !($c) { diz!("[prova] tomadas, falha na linha {}", line!()); return Err(EINVAL); }
    };
}

fn limites() -> Resultado {
    // Pode haver outras tomadas abertas. A prova so fecha as dela.
    let antes = pilha().todas.len();
    let mut anterior = 0;
    for i in 0..MAX - antes {
        let dono = CLIENTE - 2 - (i / POR_DONO) as u64;
        let n = abre_udp(dono)?;
        confere!(n > anterior);
        anterior = n;
        if i == POR_DONO - 1 { confere!(abre_tcp(dono) == Err(EMFILE)); }
    }
    confere!(abre_tcp(CLIENTE - 6) == Err(ENFILE));
    for i in 2..6 { fecha_do(CLIENTE - i); }
    confere!(pilha().todas.len() == antes);
    Ok(())
}

fn udp() -> Resultado {
    let (a, b, estranho) = (abre_udp(CLIENTE)?, abre_udp(SERVIDOR)?, abre_udp(CLIENTE)?);
    let ip = [127, 1, 2, 3];
    prende(SERVIDOR, b, ip, 0)?;
    let porta = daqui(SERVIDOR, b)?.1;
    liga(CLIENTE, a, ip, porta)?;
    let (origem, p) = daqui(CLIENTE, a)?;
    confere!(origem == AQUI && resultado(CLIENTE, a) == Some(Ok(())));
    confere!(manda(CLIENTE, a, &[0; 1473]) == Err(EMSGSIZE));
    manda_para(CLIENTE, estranho, b"engano", origem, p)?;
    manda(CLIENTE, a, b"primeiro")?;
    manda(CLIENTE, a, b"")?;
    assenta();
    let mut buf = [0; 16];
    confere!(le(CLIENTE, a, &mut buf) == Err(EAGAIN));
    confere!(le_de(SERVIDOR, b, &mut buf[..2]) == Err(EMSGSIZE));
    confere!(le_de(SERVIDOR, b, &mut buf)? == (8, origem, p) && &buf[..8] == b"primeiro");
    confere!(le_de(SERVIDOR, b, &mut buf)? == (0, origem, p));
    for i in 0..DATAGRAMAS { manda_para(SERVIDOR, b, &[i as u8], origem, p)?; }
    confere!(manda_para(SERVIDOR, b, b"x", origem, p) == Err(EAGAIN));
    fecha_do(SERVIDOR);
    assenta();
    for i in 0..DATAGRAMAS { confere!(le(CLIENTE, a, &mut buf)? == 1 && buf[0] == i as u8); }
    confere!(le(CLIENTE, a, &mut buf) == Err(EAGAIN));
    fecha_do(CLIENTE);
    Ok(())
}

fn soma_tcp(p: &mut Pacote, fim: usize) {
    p[50..52].fill(0);
    let soma = soma_com_enderecos(TCP, &p[26..30], &p[30..34], &p[34..fim]);
    p[50..52].copy_from_slice(&soma.to_be_bytes());
}

fn sem_rede() -> Resultado {
    if !pilha().todas.is_empty() || rede().is_some() { return Ok(()); }
    let (a, b) = (abre_tcp(CLIENTE)?, abre_udp(CLIENTE)?);
    for n in [a, b] {
        liga(CLIENTE, n, [10, 0, 2, 2], 80)?;
        confere!(ha_pedido() && resultado(CLIENTE, n).is_none());
    }
    configura(None);
    for n in [a, b] {
        confere!(resultado(CLIENTE, n) == Some(Err(ENETUNREACH)) && erro(CLIENTE, n)? == ENETUNREACH);
        fecha(CLIENTE, n)?;
    }
    Ok(())
}

// Uma conversa inventada, sem emitir nada. Comeca perto da volta de u32.
fn pacotes() -> Resultado {
    let (ip, la) = ([10, 0, 0, 42], ([10, 0, 0, 7], 443));
    pilha().rede = Some(Rede { placa: crate::Placa::Kernel, mac: [2; 6], ip, mascara: [255; 4], gateway: QUALQUER, dns: la.0 });
    confere!(dns() == Some(la.0));
    let mut p = [0; rede::PACOTE];
    p[..6].fill(2);
    let u = abre_udp(CLIENTE)?;
    liga(CLIENTE, u, la.0, la.1)?;
    p[6..12].fill(4);
    p[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 2]);
    p[22..28].fill(4);
    p[28..32].copy_from_slice(&la.0);
    p[32..38].fill(2);
    p[38..42].copy_from_slice(&ip);
    confere!(!recebeu(&p[..60]));
    pilha().vizinhos[0] = Vizinho { ip: la.0, mac: [0; 6], perguntas: 1, ate: agora() + 1000 };
    confere!(recebeu(&p[..60]) && pilha().vizinhos[0].mac == [4; 6]);
    confere!(!recebeu(&p[..60]));
    let d = datagrama(daqui(CLIENTE, u)?, b"udp")?;
    let fim = monta_udp(&mut p, la, &d);
    p[42] ^= 1;
    confere!(!recebeu(&p[..fim]));
    p[42] ^= 1;
    p[39] = 7;
    p[40..42].fill(0);
    let c = soma_com_enderecos(UDP, &la.0, &ip, &p[34..fim]);
    p[40..42].copy_from_slice(&c.to_be_bytes());
    confere!(!recebeu(&p[..fim]) && le(CLIENTE, u, &mut [0; 3]) == Err(EAGAIN));
    fecha(CLIENTE, u)?;
    let a = abre_tcp(CLIENTE)?;
    liga(CLIENTE, a, la.0, la.1)?;
    let aqui = daqui(CLIENTE, a)?;
    let c = &mut acha(CLIENTE, a)?.tcp;
    c.base = u32::MAX;
    c.voo = 1;
    let mut outro = Tcp::default();
    let syn = Envio { seq: u32::MAX - 2, marcas: SYN | ACK, de: 0, tam: 0 };
    let fim = monta_tcp(&mut p, la, aqui, &outro, syn);
    for n in 0..fim { confere!(!recebeu(&p[..n])); }
    for (i, valor) in [(14, 0x41), (16, 0xff), (22, 63), (24, p[24] ^ 1), (50, p[50] ^ 1)] {
        let antes = p[i];
        p[i] = valor;
        confere!(!recebeu(&p[..fim]));
        p[i] = antes;
    }
    for (i, valor) in [(46, 0x40), (46, 0xf0), (55, 0), (55, 80)] {
        let antes = p[i];
        p[i] = valor;
        soma_tcp(&mut p, fim);
        confere!(!recebeu(&p[..fim]));
        p[i] = antes;
    }
    soma_tcp(&mut p, fim);
    confere!(resultado(CLIENTE, a).is_none() && recebeu(&p[..fim]) && resultado(CLIENTE, a) == Some(Ok(())));
    outro.saida.try_reserve(4).map_err(|_| ENOMEM)?;
    outro.saida.extend(b"abcd");
    for (seq, marcas) in [(500_000, RST), (3, RST), (500_000, ACK), (0x80000000, ACK)] {
        let fim = monta_tcp(&mut p, la, aqui, &outro, Envio { seq, marcas, de: 0, tam: if marcas == RST { 0 } else { 4 } });
        confere!(recebeu(&p[..fim]));
    }
    let mut b = [0; 4];
    confere!(le(CLIENTE, a, &mut b) == Err(EAGAIN) && erro(CLIENTE, a)? == 0);
    for de in [2, 2, 0] {
        let e = Envio { seq: (u32::MAX - 1).wrapping_add(de as u32), marcas: ACK, de, tam: 2 };
        let fim = monta_tcp(&mut p, la, aqui, &outro, e);
        confere!(recebeu(&p[..fim]));
        if de == 2 { confere!(le(CLIENTE, a, &mut b) == Err(EAGAIN)); }
    }
    confere!(le(CLIENTE, a, &mut b)? == 4 && &b == b"abcd");
    manda(CLIENTE, a, b"x")?;
    let t = acha(CLIENTE, a)?;
    confere!(t.proximo(100).is_some());
    for _ in 0..3 {
        let fim = monta_tcp(&mut p, la, aqui, &outro, Envio { seq: 2, marcas: ACK, de: 0, tam: 0 });
        confere!(recebeu(&p[..fim]));
    }
    let t = acha(CLIENTE, a)?;
    confere!(t.tcp.rapida && t.proximo(101).is_some_and(|e| e.seq == 0 && e.tam == 1));
    let vence = t.tcp.vence;
    confere!(t.proximo(vence).is_some() && t.tcp.vence - vence == 2 * (vence - 101));
    let fim = monta_tcp(&mut p, la, aqui, &outro, Envio { seq: 2, marcas: ACK, de: 0, tam: 0 });
    p[48..50].fill(0);
    soma_tcp(&mut p, fim);
    confere!(recebeu(&p[..fim]));
    let t = acha(CLIENTE, a)?;
    for _ in 0..10 {
        confere!(t.proximo(t.tcp.vence).is_some_and(|e| e.seq == 0 && e.tam == 1));
    }
    p[48..50].copy_from_slice(&1024u16.to_be_bytes());
    soma_tcp(&mut p, fim);
    confere!(recebeu(&p[..fim]) && acha(CLIENTE, a)?.proximo(agora()).is_some_and(|e| e.tam == 1));
    let fim = monta_tcp(&mut p, la, aqui, &outro, Envio { seq: 2, marcas: RST, de: 0, tam: 0 });
    confere!(recebeu(&p[..fim]) && erro(CLIENTE, a)? == ECONNRESET);
    fecha(CLIENTE, a)?;
    let s = abre_tcp(SERVIDOR)?;
    prende(SERVIDOR, s, QUALQUER, 0)?;
    escuta(SERVIDOR, s, 16)?;
    for de in [la.0, AQUI] {
        let e = Envio { seq: 42, marcas: SYN, de: 0, tam: 0 };
        let fim = monta_tcp(&mut p, (de, 3000), (ip, daqui(SERVIDOR, s)?.1), &outro, e);
        confere!(!recebeu(&p[..fim]) && aceita(SERVIDOR, s)?.is_none());
    }
    fecha(SERVIDOR, s)
}

fn passo() { espera(1); cuida(); }
// Cada volta manda pouco, e divide a vez com o que sobrou de conversas anteriores
fn assenta() { for _ in 0..12 { passo(); } }

fn local_tcp() -> Resultado {
    let s = abre_tcp(SERVIDOR)?;
    confere!(prende(SERVIDOR, s, AQUI, 80) == Err(EACCES));
    prende(SERVIDOR, s, AQUI, 0)?;
    let porta = daqui(SERVIDOR, s)?.1;
    let a = abre_tcp(CLIENTE)?;
    confere!(prende(CLIENTE, a, AQUI, porta) == Err(EADDRINUSE));
    liga(CLIENTE, a, AQUI, porta)?;
    confere!(resultado(CLIENTE, a).is_none());
    assenta();
    confere!(resultado(CLIENTE, a) == Some(Err(ECONNREFUSED)) && estado(CLIENTE, a)? & ERRO != 0);
    confere!(erro(CLIENTE, a)? == ECONNREFUSED && erro(CLIENTE, a)? == 0);
    fecha(CLIENTE, a)?;
    escuta(SERVIDOR, s, 1)?;
    for _ in 0..2 { liga(CLIENTE, abre_tcp(CLIENTE)?, AQUI, porta)?; }
    assenta();
    confere!(estado(SERVIDOR, s)? & LER != 0);
    confere!(aceita(SERVIDOR, s)?.is_some() && aceita(SERVIDOR, s)?.is_none());
    confere!(pilha().todas.iter().any(|t| t.dono == CLIENTE && t.fase == Fase::Falhou(ECONNREFUSED)));
    fecha_do(CLIENTE);
    fecha_do(SERVIDOR);
    assenta();
    Ok(())
}

// O mesmo trecho pode ser refeito em qualquer posicao, mesmo com leituras curtas.
fn enche(buf: &mut [u8], inicio: usize, chave: u64) {
    let mut x = 0;
    for (i, b) in buf.iter_mut().enumerate() {
        let pos = inicio + i;
        if i == 0 || pos % 8 == 0 {
            x = (chave ^ (pos / 8) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            x ^= x >> 29;
            x = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        }
        *b = (x >> (pos % 8 * 8)) as u8;
    }
}

fn conversa(porta: Option<u16>) -> Resultado {
    let fora = porta.is_some();
    let (ip, porta, servidor) = if let Some(porta) = porta { ([10, 0, 2, 2], porta, 0) } else {
        let s = abre_tcp(SERVIDOR)?;
        prende(SERVIDOR, s, AQUI, 0)?;
        escuta(SERVIDOR, s, 4)?;
        (AQUI, daqui(SERVIDOR, s)?.1, s)
    };
    let mut clientes = [0; 4];
    let mut pares = [0; 4];
    for a in &mut clientes {
        *a = abre_tcp(CLIENTE)?;
        liga(CLIENTE, *a, ip, porta)?;
        confere!(resultado(CLIENTE, *a).is_none());
        confere!(estado(SERVIDOR, *a) == Err(EBADF) && fecha(SERVIDOR, *a) == Err(EBADF));
        confere!(manda(SERVIDOR, *a, b"x") == Err(EBADF) && le(SERVIDOR, *a, &mut [0]) == Err(EBADF));
    }
    atende();
    let fim = agora() + 90_000;
    while clientes.iter().any(|&a| resultado(CLIENTE, a).is_none()) {
        if agora() > fim { return Err(ETIMEDOUT); }
        passo();
    }
    for &a in &clientes { resultado(CLIENTE, a).ok_or(ETIMEDOUT)??; }
    if !fora {
        for _ in 0..4 {
            // Quem ligou sabe que abriu um passo antes de quem aceita
            let b = loop {
                if let Some(b) = aceita(SERVIDOR, servidor)? { break b; }
                if agora() > fim { return Err(ETIMEDOUT); }
                passo();
            };
            let de = de_la(SERVIDOR, b)?;
            let i = clientes.iter().position(|&a| daqui(CLIENTE, a) == Ok(de)).ok_or(EINVAL)?;
            pares[i] = b;
        }
        fecha(SERVIDOR, servidor)?;
    }
    let chave = u64::from_le_bytes(sorte::sorteia());
    let (mut enviados, mut lidos, mut prontos) = ([0; 4], [0; 4], [false; 4]);
    let (mut buf, mut certo) = ([0; 4096], [0; 4096]);
    let mut cheia = fora;
    while !prontos.iter().all(|&b| b) {
        if agora() > fim { return Err(ETIMEDOUT); }
        for i in 0..4 {
            if prontos[i] { continue; }
            let a = clientes[i];
            let (d, b) = if fora { (CLIENTE, a) } else { (SERVIDOR, pares[i]) };
            let tam = (if fora { 2_000_000 } else { 410_000 }) + i;
            let semente = chave ^ ((i as u64) << 40);
            while enviados[i] < tam {
                let n = buf.len().min(tam - enviados[i]);
                enche(&mut buf[..n], enviados[i], semente);
                match manda(CLIENTE, a, &buf[..n]) {
                    Err(EAGAIN) => { confere!(estado(CLIENTE, a)? & ESCREVER == 0); break; }
                    r => enviados[i] += r?,
                }
                if enviados[i] == tam {
                    desliga(CLIENTE, a, false, true)?;
                    confere!(manda(CLIENTE, a, b"nao") == Err(EPIPE));
                }
            }
            if !cheia && i == 0 {
                let c = &acha(CLIENTE, a)?.tcp;
                if c.janela != 0 || c.voo == 0 { continue; }
                // A janela vai em grupos de oito. O resto ja nao cabe nela.
                confere!(RECEPCAO - acha(SERVIDOR, b)?.tcp.entrada.prontos < 1 << ESCALA);
                confere!(manda(CLIENTE, a, b"x") == Err(EAGAIN) && acha(CLIENTE, a)?.tcp.voo == 1);
                cheia = true;
            }
            if lidos[i] < tam {
                let n = buf.len().min(tam - lidos[i]);
                match le(d, b, &mut buf[..n]) {
                    Err(EAGAIN) => continue,
                    r => {
                        let n = r?;
                        enche(&mut certo[..n], lidos[i], semente);
                        if fora { for x in &mut certo[..n] { *x = !*x; } }
                        confere!(n > 0 && buf[..n] == certo[..n]);
                        lidos[i] += n;
                    }
                }
            } else if !fora && pares[i] != 0 {
                match le(SERVIDOR, b, &mut buf) {
                    Err(EAGAIN) => continue,
                    r => confere!(r? == 0),
                }
                // A resposta na fila ainda tem que sair, mesmo depois do fecha.
                manda(SERVIDOR, b, b"!")?;
                fecha(SERVIDOR, b)?;
                pares[i] = 0;
            } else if lidos[i] == tam {
                match le(CLIENTE, a, &mut buf) {
                    Err(EAGAIN) => continue,
                    r => confere!(r? == 1 && buf[0] == b'!'),
                }
                lidos[i] += 1;
            } else {
                match le(CLIENTE, a, &mut buf) {
                    Err(EAGAIN) => continue,
                    r => confere!(r? == 0 && estado(CLIENTE, a)? & DESLIGOU != 0),
                }
                prontos[i] = true;
                fecha(CLIENTE, a)?;
            }
        }
        passo();
    }
    confere!(cheia);
    Ok(())
}

fn locais() -> Resultado {
    limites()?;
    sem_rede()?;
    let antes = rede();
    let vizinhos = take(&mut pilha().vizinhos);
    let r = pacotes();
    pilha().rede = antes;
    pilha().vizinhos = vizinhos;
    r?;
    udp()?;
    local_tcp()?;
    conversa(None)
}

pub fn roda(porta: Option<u16>) {
    prepara();
    let r = if porta.is_some() { conversa(porta) } else { locais() };
    for i in 0..6 { fecha_do(CLIENTE - i); }
    match r {
        Err(e) => diz!("[prova] tomadas falharam, erro {e}"),
        Ok(()) if porta.is_some() => diz!("[prova] 4 conexoes certas, 8000006 bytes em cada sentido"),
        Ok(()) => diz!("[prova] tomadas certas"),
    }
}
