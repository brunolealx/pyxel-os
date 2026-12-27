// Criar, mudar e apagar arquivos em uma particao FAT. A ordem de cada passo e sempre a que perde menos se a
// luz acabar no meio: primeiro os dados, depois a tabela, e so entao a pasta que leva a eles.
use alloc::{format, string::String, vec, vec::Vec};

use super::{n16, n32, Arquivo, Fat, SETOR};
use crate::kernel::relogio;

pub type Feito<T = ()> = Result<T, &'static str>;

const NAO_LI: &str = "Nao consegui ler o disco.";
const NAO_GRAVEI: &str = "O disco nao aceitou a gravacao.";
pub(super) const PASTA_CHEIA: &str = "Essa pasta esta cheia.";
pub(super) const RAIZ_CHEIA: &str = "A pasta de cima desse disco esta cheia. Grave dentro de outra pasta.";
pub(super) const SEM_MEMORIA: &str = "Nao ha memoria para isso.";
pub(super) const CHEIO: &str = "Nao ha espaco no disco.";
const ESTRAGADO: &str = "Esse disco esta com defeito na tabela de arquivos. Conserte em outro computador antes de gravar.";
const PASTA_MAX: usize = 2 << 20;
const ITEM: usize = 32;
const PASTA: u8 = 0x10;
const NORMAL: u8 = 0x20;

/// Se da para dar esse nome a um arquivo
pub fn nome_serve(nome: &str) -> Feito {
    // Um nome com acentos nao se digita aqui, mas pode vir em uma pasta copiada
    if !(1..=200).contains(&nome.encode_utf16().count()) { return Err("O nome precisa ter de 1 a 200 letras."); }
    if nome.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)) { return Err("O nome nao pode ter \\ / : * ? \" < > |"); }
    if nome.ends_with(['.', ' ']) || nome.starts_with(' ') { return Err("O nome nao pode comecar com espaco, nem terminar com espaco ou ponto."); }
    let sem_fim = nome.split('.').next().unwrap_or("").to_ascii_uppercase();
    let do_windows = matches!(sem_fim.as_str(), "CON" | "PRN" | "AUX" | "NUL") || sem_fim.len() == 4 && (sem_fim.starts_with("COM") || sem_fim.starts_with("LPT")) && sem_fim.as_bytes()[3].is_ascii_digit();
    if do_windows { Err("O Windows nao abre arquivos com esse nome. Escolha outro.") } else { Ok(()) }
}

/// O conteudo de uma pasta, do jeito que esta no disco, e em que setor esta cada pedaco
struct Bruto { bytes: Vec<u8>, setores: Vec<u64> }

impl Bruto {
    fn copia(&self) -> Feito<Vec<u8>> {
        let mut v = Vec::new();
        v.try_reserve_exact(self.bytes.len()).map_err(|_| SEM_MEMORIA)?;
        v.extend_from_slice(&self.bytes);
        Ok(v)
    }
}

impl Fat {
    fn grava_setores(&self, setor: u64, de: &[u8]) -> Feito {
        // Nem um defeito nos numeros da particao pode levar a gravacao para fora dela
        let fim = setor.checked_add((de.len() / SETOR) as u64).ok_or(ESTRAGADO)?;
        if setor <= self.inicio || fim > self.inicio + self.total { return Err(ESTRAGADO); }
        self.d.escreve(setor, de).ok_or(NAO_GRAVEI)
    }

    fn onde(&self, bloco: u32) -> u64 { self.dados + (bloco - 2) as u64 * self.por_bloco as u64 }
    fn existe(&self, bloco: u32) -> bool { bloco >= 2 && bloco - 2 < self.blocos }
    fn fim(&self) -> u32 { match self.bits { 32 => 0x0FFF_FFFF, 12 => 0xFFF, _ => 0xFFFF } }

    /// Os blocos de um arquivo, em ordem. Recusa uma corrente em circulo ou partida.
    fn elos(&self, inicio: u32) -> Feito<Vec<u32>> {
        let mut v = Vec::new();
        if inicio == 0 { return Ok(v); }
        let (mut bloco, mut pagina, mut qual) = (inicio, [0; SETOR], u64::MAX);
        loop {
            if !self.existe(bloco) || v.len() >= self.blocos as usize { return Err(ESTRAGADO); }
            v.try_reserve(1).map_err(|_| SEM_MEMORIA)?;
            v.push(bloco);
            bloco = self.proximo(bloco, &mut pagina, &mut qual).ok_or(NAO_LI)?;
            if bloco >= self.fim() & !7 { return Ok(v); }
        }
    }

    /// Escreve na tabela, e nas copias dela. Em ordem de bloco, para gravar cada setor uma vez so.
    fn muda_tabela(&self, mudancas: &mut [(u32, u32)]) -> Feito {
        mudancas.sort_unstable();
        for copia in 0..self.tabelas as u64 {
            let tabela = self.tabela + copia * self.tabela_tam as u64;
            let (mut pagina, mut qual) = ([0; SETOR], None);
            for &(bloco, v) in mudancas.iter() {
                let onde = bloco as usize * self.bits / 8;
                for i in 0..self.bits.div_ceil(8) {
                    let setor = tabela + ((onde + i) / SETOR) as u64;
                    if qual != Some(setor) {
                        if let Some(q) = qual { self.grava_setores(q, &pagina)?; }
                        self.d.le(setor, &mut pagina).ok_or(NAO_LI)?;
                        qual = Some(setor);
                    }
                    let b = &mut pagina[(onde + i) % SETOR];
                    let novo = (if self.bits == 12 { v << (bloco % 2 * 4) } else { v } >> (8 * i)) as u8;
                    // Os bits que sao do vizinho, ou reservados, ficam como estavam
                    let meus = match (self.bits, i) { (12, _) => (0xFFFu32 << (bloco % 2 * 4) >> (8 * i)) as u8, (32, 3) => 0x0F, _ => 0xFF };
                    *b = *b & !meus | novo & meus;
                }
            }
            if let Some(q) = qual { self.grava_setores(q, &pagina)?; }
        }
        Ok(())
    }

    pub(super) fn livres(&self, quantos: usize) -> Feito<Vec<u32>> {
        let mut v = Vec::new();
        v.try_reserve_exact(quantos).map_err(|_| SEM_MEMORIA)?;
        // Um numero inteiro de setores e de blocos, em qualquer tipo de FAT
        const PEDACO: usize = 96;
        let por_pedaco = PEDACO * SETOR * 8 / self.bits;
        let mut b = vec![0; PEDACO * SETOR];
        for i in 0..(self.blocos as usize + 2).div_ceil(por_pedaco) {
            if v.len() == quantos { break; }
            let ha = (self.tabela_tam as usize - i * PEDACO).min(PEDACO) * SETOR;
            self.d.le(self.tabela + (i * PEDACO) as u64, &mut b[..ha]).ok_or(NAO_LI)?;
            for k in 0..por_pedaco {
                let bloco = (i * por_pedaco + k) as u32;
                if v.len() == quantos || bloco >= self.blocos + 2 { break; }
                let onde = k * self.bits / 8;
                let n = match self.bits { 32 => n32(&b, onde) & 0x0FFF_FFFF, 12 => n16(&b, onde) >> (k % 2 * 4) & 0xFFF, _ => n16(&b, onde) };
                if bloco >= 2 && n == 0 { v.push(bloco); }
            }
        }
        if v.len() == quantos { Ok(v) } else { Err(CHEIO) }
    }

    /// O FAT32 anota quantos blocos ha livres. Depois de gravar, o numero e "nao sei", e quem abrir conta de novo.
    fn esquece_contagem(&self) -> Feito {
        let Some(setor) = self.anota else { return Ok(()) };
        let mut b = [0; SETOR];
        self.d.le(setor, &mut b).ok_or(NAO_LI)?;
        if n32(&b, 0) != 0x4161_5252 || n32(&b, 484) != 0x6141_7272 || n32(&b, 488) == u32::MAX { return Ok(()); }
        b[488..496].fill(0xFF);
        self.grava_setores(setor, &b)
    }

    /// Se da para gravar aqui
    pub fn aceita(&self) -> Feito {
        if self.do_qemu { return Err("Esse disco e a pasta do Windows, emprestada pelo QEMU: ali eu so leio."); }
        if !self.d.grava() { return Err("Nesse disco eu so leio. Gravo em pendrives e em discos virtio."); }
        // Numeros que nao combinam, ou uma tabela so valendo entre as copias
        if self.certo { Ok(()) } else { Err(ESTRAGADO) }
    }

    fn pode(&self) -> Feito {
        self.aceita()?;
        self.esquece_contagem()
    }

    /// Grava um conteudo em blocos novos, e devolve o primeiro. Vazio nao ocupa nenhum.
    fn guarda(&self, dados: &[u8]) -> Feito<u32> {
        let um = self.por_bloco * SETOR;
        let blocos = self.livres(dados.len().div_ceil(um))?;
        let (mut feito, mut i) = (0, 0);
        while i < blocos.len() {
            // Os que sao vizinhos vao juntos
            let mut n = 1;
            while i + n < blocos.len() && blocos[i + n] == blocos[i] + n as u32 && (n + 1) * um <= 64 * 1024 { n += 1; }
            let parte = &dados[feito..dados.len().min(feito + n * um)];
            if parte.len() == n * um { self.grava_setores(self.onde(blocos[i]), parte)?; } else {
                let mut cheio = vec![0; n * um];
                cheio[..parte.len()].copy_from_slice(parte);
                self.grava_setores(self.onde(blocos[i]), &cheio)?;
            }
            feito += parte.len();
            i += n;
            if feito % (1 << 20) < parte.len() { crate::kernel::guardados::pausa(); }
        }
        self.encadeia(&blocos)?;
        Ok(blocos.first().copied().unwrap_or(0))
    }

    fn encadeia(&self, blocos: &[u32]) -> Feito {
        let mut m = Vec::new();
        m.try_reserve_exact(blocos.len()).map_err(|_| SEM_MEMORIA)?;
        m.extend(blocos.iter().enumerate().map(|(i, &b)| (b, blocos.get(i + 1).copied().unwrap_or(self.fim()))));
        self.muda_tabela(&mut m)
    }

    fn solta(&self, inicio: u32) -> Feito {
        let blocos = self.elos(inicio)?;
        let mut m = Vec::new();
        m.try_reserve_exact(blocos.len()).map_err(|_| SEM_MEMORIA)?;
        m.extend(blocos.into_iter().map(|b| (b, 0)));
        self.muda_tabela(&mut m)
    }

    // Se foi o disco que falhou, a pasta pode ter ficado com o nome: melhor perder o espaco do que soltar blocos em uso
    fn desiste(&self, erro: &&str, inicio: u32) { if *erro != NAO_GRAVEI { let _ = self.solta(inicio); } }

    fn bruto(&self, pasta: u32) -> Feito<Bruto> {
        let mut setores = Vec::new();
        if pasta == 0 && self.bits != 32 {
            setores.extend((0..self.raiz_tam as u64).map(|i| self.raiz + i));
        } else {
            for b in self.elos(if pasta == 0 { self.raiz_bloco } else { pasta })? { setores.extend((0..self.por_bloco as u64).map(|i| self.onde(b) + i)); }
        }
        if setores.len() * SETOR > PASTA_MAX { return Err(ESTRAGADO); }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(setores.len() * SETOR).map_err(|_| SEM_MEMORIA)?;
        bytes.resize(setores.len() * SETOR, 0);
        for (s, p) in setores.iter().zip(bytes.chunks_exact_mut(SETOR)) { self.d.le(*s, p).ok_or(NAO_LI)?; }
        Ok(Bruto { bytes, setores })
    }

    /// Grava so os setores da pasta que mudaram
    fn grava_pasta(&self, antes: &Bruto, depois: &[u8]) -> Feito {
        for (i, s) in antes.setores.iter().enumerate() {
            let r = i * SETOR..(i + 1) * SETOR;
            if antes.bytes[r.clone()] != depois[r.clone()] { self.grava_setores(*s, &depois[r])?; }
        }
        Ok(())
    }

    /// Poe um nome em uma pasta
    fn anota(&self, pasta: u32, nome: &str, jeito: u8, inicio: u32, tam: u32) -> Feito {
        let mut b = self.bruto(pasta)?;
        let itens = b.bytes.len() / ITEM;
        let letras: Vec<u16> = nome.encode_utf16().collect();
        let precisa = letras.len().div_ceil(13) + 1;
        // Depois do primeiro zero, tudo esta livre
        let usados = (0..itens).find(|i| b.bytes[i * ITEM] == 0).unwrap_or(itens);
        let livre = |i: usize| i >= usados || b.bytes[i * ITEM] == 0xE5;
        let mut seguidos = 0;
        let onde = (0..itens).find(|&i| { seguidos = if livre(i) { seguidos + 1 } else { 0 }; seguidos == precisa }).map(|i| i + 1 - precisa);
        let Some(onde) = onde else {
            // A pasta cresce um bloco. A de cima dos discos antigos tem tamanho fixo.
            if pasta == 0 && self.bits != 32 { return Err(RAIZ_CHEIA); }
            if b.bytes.len() + self.por_bloco * SETOR > PASTA_MAX { return Err(PASTA_CHEIA); }
            let ultimo = *self.elos(if pasta == 0 { self.raiz_bloco } else { pasta })?.last().ok_or(ESTRAGADO)?;
            let novo = self.guarda(&vec![0; self.por_bloco * SETOR])?;
            self.muda_tabela(&mut [(ultimo, novo)])?;
            drop(b);
            return self.anota(pasta, nome, jeito, inicio, tam);
        };

        let curto = nome_curto(nome, |c| b.bytes.chunks_exact(ITEM).take(usados).any(|e| e[0] != 0xE5 && e[11] != 0x0F && e[..11] == *c)).ok_or("Ha nomes parecidos demais nessa pasta.")?;
        let conta = curto.iter().fold(0u8, |s, &c| s.rotate_right(1).wrapping_add(c));
        let antes = Bruto { bytes: b.copia()?, setores: core::mem::take(&mut b.setores) };
        let fim = onde + precisa;
        if fim > usados && fim < itens { b.bytes[fim * ITEM..(fim + 1) * ITEM].fill(0); }
        for i in 0..precisa - 1 {
            // Do ultimo pedaco para o primeiro
            let n = precisa - 2 - i;
            let e = &mut b.bytes[(onde + i) * ITEM..(onde + i + 1) * ITEM];
            e.fill(0);
            (e[0], e[11], e[13]) = (n as u8 + 1 | if i == 0 { 0x40 } else { 0 }, 0x0F, conta);
            for (k, p) in (1..11).step_by(2).chain((14..26).step_by(2)).chain([28, 30]).enumerate() {
                let l = match letras.len().cmp(&(n * 13 + k)) { core::cmp::Ordering::Greater => letras[n * 13 + k], core::cmp::Ordering::Equal => 0, _ => 0xFFFF };
                e[p..p + 2].copy_from_slice(&l.to_le_bytes());
            }
        }
        let e = &mut b.bytes[(fim - 1) * ITEM..fim * ITEM];
        e.fill(0);
        e[..11].copy_from_slice(&curto);
        e[11] = jeito;
        preenche(e, inicio, tam);
        let (dia, hora) = agora();
        e[14..16].copy_from_slice(&hora);
        e[16..18].copy_from_slice(&dia);
        self.grava_pasta(&antes, &b.bytes)
    }

    fn risca(&self, pasta: u32, a: &Arquivo) -> Feito {
        let b = self.bruto(pasta)?;
        let mut novo = b.copia()?;
        let (de, ate) = a.lugar;
        if ate <= de || ate * ITEM > novo.len() { return Err(ESTRAGADO); }
        for i in de..ate { novo[i * ITEM] = 0xE5; }
        self.grava_pasta(&b, &novo)
    }

    /// Cria um arquivo, ou troca o conteudo do que ja existe
    pub fn grava_arquivo(&self, pasta: u32, nome: &str, ja: Option<&Arquivo>, dados: &[u8]) -> Feito {
        self.pode()?;
        let tam = u32::try_from(dados.len()).map_err(|_| "Esse arquivo e grande demais.")?;
        let Some(ja) = ja else {
            nome_serve(nome)?;
            let inicio = self.guarda(dados)?;
            return self.anota(pasta, nome, NORMAL, inicio, tam).inspect_err(|e| self.desiste(e, inicio));
        };
        // O de antes so sai depois que o novo estiver inteiro
        self.elos(ja.inicio)?;
        let inicio = self.guarda(dados)?;
        let b = self.bruto(pasta)?;
        let mut novo = b.copia()?;
        let i = ja.lugar.1.checked_sub(1).filter(|i| (i + 1) * ITEM <= novo.len()).ok_or(ESTRAGADO)?;
        preenche(&mut novo[i * ITEM..(i + 1) * ITEM], inicio, tam);
        self.grava_pasta(&b, &novo)?;
        self.solta(ja.inicio)
    }

    /// Devolve onde ela comeca
    pub fn cria_pasta(&self, pasta: u32, nome: &str) -> Feito<u32> {
        self.pode()?;
        nome_serve(nome)?;
        let inicio = self.guarda(&vec![0; self.por_bloco * SETOR])?;
        let mut v = vec![0; self.por_bloco * SETOR];
        for (i, (nome, para)) in [(b".          ", inicio), (b"..         ", pasta)].into_iter().enumerate() {
            let e = &mut v[i * ITEM..(i + 1) * ITEM];
            e[..11].copy_from_slice(nome);
            e[11] = PASTA;
            preenche(e, para, 0);
        }
        self.grava_setores(self.onde(inicio), &v)?;
        self.anota(pasta, nome, PASTA, inicio, 0).inspect_err(|e| self.desiste(e, inicio))?;
        Ok(inicio)
    }

    /// Troca so a data de um item
    pub(super) fn data(&self, pasta: u32, a: &Arquivo, ms: u64) -> Feito {
        self.pode()?;
        let b = self.bruto(pasta)?;
        let mut novo = b.copia()?;
        let i = a.lugar.1.checked_sub(1).ok_or(ESTRAGADO)?;
        let e = novo.get_mut(i * ITEM..(i + 1) * ITEM).ok_or(ESTRAGADO)?;
        let (dia, hora) = relogio::para_fat(ms);
        e[22..24].copy_from_slice(&hora.to_le_bytes());
        e[24..26].copy_from_slice(&dia.to_le_bytes());
        self.grava_pasta(&b, &novo)
    }

    /// Uma pasta so sai vazia
    pub fn apaga(&self, pasta: u32, a: &Arquivo) -> Feito {
        self.pode()?;
        self.elos(a.inicio)?;
        if a.pasta && !self.pasta(a.inicio).ok_or(NAO_LI)?.is_empty() { return Err("Essa pasta nao esta vazia. Apague antes o que ha dentro dela."); }
        self.risca(pasta, a)?;
        self.solta(a.inicio)
    }

    /// Muda o nome ou a pasta. O conteudo nao sai do lugar.
    pub fn muda(&self, pasta: u32, a: &Arquivo, para: u32, nome: &str) -> Feito {
        self.renomeia(pasta, a, para, nome, None)
    }

    pub(super) fn renomeia(&self, pasta: u32, a: &Arquivo, para: u32, nome: &str, troca: Option<&Arquivo>) -> Feito {
        self.pode()?;
        nome_serve(nome)?;
        if let Some(velho) = troca {
            // Mesmo sem espaco para outra entrada, o destino continua valendo.
            self.elos(velho.inicio)?;
            let b = self.bruto(para)?;
            let mut novo = b.copia()?;
            let i = velho.lugar.1.checked_sub(1).ok_or(ESTRAGADO)?;
            preenche(novo.get_mut(i * ITEM..(i + 1) * ITEM).ok_or(ESTRAGADO)?, a.inicio, a.tam as u32);
            self.grava_pasta(&b, &novo)?;
        } else {
            self.anota(para, nome, if a.pasta { PASTA } else { NORMAL }, a.inicio, a.tam as u32)?;
        }
        if a.pasta && pasta != para {
            // O `..` dela aponta para a pasta de cima
            let b = self.bruto(a.inicio)?;
            let mut novo = b.copia()?;
            if novo.get(ITEM..).is_some_and(|b| b.starts_with(b"..         ")) {
                novo[ITEM + 20..ITEM + 22].copy_from_slice(&((para >> 16) as u16).to_le_bytes());
                novo[ITEM + 26..ITEM + 28].copy_from_slice(&(para as u16).to_le_bytes());
                self.grava_pasta(&b, &novo)?;
            }
        }
        self.risca(pasta, a)?;
        if let Some(velho) = troca { self.solta(velho.inicio)?; }
        Ok(())
    }
}

/// O que muda em um item quando o conteudo muda: onde comeca, o tamanho e a hora
fn preenche(e: &mut [u8], inicio: u32, tam: u32) {
    let (dia, hora) = agora();
    e[18..20].copy_from_slice(&dia);
    e[20..22].copy_from_slice(&((inicio >> 16) as u16).to_le_bytes());
    e[22..24].copy_from_slice(&hora);
    e[24..26].copy_from_slice(&dia);
    e[26..28].copy_from_slice(&(inicio as u16).to_le_bytes());
    e[28..32].copy_from_slice(&tam.to_le_bytes());
}

fn agora() -> ([u8; 2], [u8; 2]) {
    let Some(h) = relogio::le() else { return ([0x21, 0], [0, 0]) };
    let dia = h.ano.saturating_sub(1980).min(127) << 9 | (h.mes as u16) << 5 | h.dia as u16;
    let hora = (h.hora as u16) << 11 | (h.minuto as u16) << 5 | h.segundo as u16 / 2;
    (dia.to_le_bytes(), hora.to_le_bytes())
}

/// O nome de 8 letras e 3 do fim, para os sistemas antigos, sem repetir nenhum da pasta
fn nome_curto(nome: &str, ja_tem: impl Fn(&[u8; 11]) -> bool) -> Option<[u8; 11]> {
    let (comeco, fim) = nome.rsplit_once('.').filter(|p| !p.0.is_empty()).unwrap_or((nome, ""));
    let limpa = |s: &str, max: usize| -> Vec<u8> {
        s.bytes().filter(|b| !b" .".contains(b)).map(|b| if b.is_ascii_alphanumeric() || b"_-!#$%&@~".contains(&b) { b.to_ascii_uppercase() } else { b'_' }).take(max).collect()
    };
    let (comeco, fim) = (limpa(comeco, 8), limpa(fim, 3));
    (0..100_000).find_map(|n| {
        let rabo: String = if n == 0 { String::new() } else { format!("~{n}") };
        // Sem numero, so se o nome couber inteiro
        if n == 0 && (nome.len() > 12 || nome.contains(' ') || comeco.is_empty()) { return None; }
        let mut c = [b' '; 11];
        let fica = comeco.len().min(8 - rabo.len());
        c[..fica].copy_from_slice(&comeco[..fica]);
        c[fica..fica + rabo.len()].copy_from_slice(rabo.as_bytes());
        c[8..8 + fim.len()].copy_from_slice(&fim);
        (!ja_tem(&c)).then_some(c)
    })
}

/// Se os numeros do comeco da particao combinam entre si
pub fn combina(b: &[u8], blocos: u32, bits: usize, tabela_tam: u32) -> bool {
    let cabem = tabela_tam as u64 * SETOR as u64 * 8 / bits as u64;
    // No FAT32, o bit 7 diz que so uma das copias da tabela vale
    n16(b, 14) > 0 && (1..=2).contains(&b[16]) && blocos > 0 && blocos as u64 + 2 <= cabem && !(bits == 32 && n16(b, 40) & 0x80 != 0)
}
