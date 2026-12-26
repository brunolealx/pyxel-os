// HTTP/1.1: pede uma pagina ou um arquivo, e recebe. So por dentro do TLS.
use alloc::{format, string::String, vec::Vec};

use super::tls::{Cano, Feito, Tls};

const CABECA_MAX: usize = 64 << 10;
/// O maior arquivo que se baixa: ele fica inteiro na memoria antes de ir para o disco
pub const MAX: usize = 128 << 20;
const GRANDE: &str = "Isso e grande demais: passa de 128 MB, ou da memoria que ha.";
const ESTRANHO: &str = "Nao entendi a resposta do site.";
const CORTADO: &str = "A conexao caiu antes do fim. Nada foi guardado.";

/// Um endereco, como `https://site.com:443/pasta/arquivo`
#[derive(Clone, Debug, PartialEq)]
pub struct Endereco { pub site: String, pub porta: u16, pub caminho: String }

impl Endereco {
    pub fn le(dito: &str) -> Feito<Endereco> {
        const RUIM: &str = "Nao entendi esse endereco. Ele e assim: https://site.com/arquivo.txt";
        let resto = match dito.split_once("://") {
            Some((p, r)) if p.eq_ignore_ascii_case("https") => r,
            Some((p, _)) if p.eq_ignore_ascii_case("http") => return Err("Esse endereco e http, sem o s: qualquer um no caminho poderia ler e mudar. So uso https."),
            Some(_) => return Err(RUIM),
            None => dito,
        };
        // O que vem depois do # e so para o navegador
        let resto = resto.split('#').next().unwrap_or("");
        let i = resto.find(['/', '?']).unwrap_or(resto.len());
        let (site, caminho) = resto.split_at(i);
        let (site, porta) = match site.split_once(':') { Some((s, p)) => (s, p.parse().ok().filter(|&p| p != 0).ok_or(RUIM)?), None => (site, 443) };
        let site = site.trim_end_matches('.').to_ascii_lowercase();
        let nome_bom = |p: &str| (1..=63).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if site.len() > 253 || !site.contains('.') || !site.split('.').all(nome_bom) { return Err(RUIM); }
        // Nada que pudesse virar outra linha do pedido
        if caminho.bytes().any(|b| !b.is_ascii_graphic()) { return Err("O endereco nao pode ter espacos nem acentos."); }
        Ok(Endereco { site, porta, caminho: if caminho.starts_with('/') { String::from(caminho) } else { format!("/{caminho}") } })
    }

    /// Para onde o site mandou ir
    fn segue(&self, para: &str) -> Feito<Endereco> {
        if para.starts_with("//") { return Endereco::le(&format!("https:{para}")); }
        if para.contains("://") { return Endereco::le(para); }
        let caminho = if para.starts_with('/') { String::from(para) } else {
            let pasta = self.caminho.split('?').next().unwrap_or("/");
            format!("{}{para}", &pasta[..=pasta.rfind('/').unwrap_or(0)])
        };
        Endereco::le(&format!("https://{}:{}{caminho}", self.site, self.porta))
    }

    /// O nome do arquivo, que e o fim do caminho
    pub fn arquivo(&self) -> &str {
        match self.caminho.split('?').next().and_then(|c| c.rsplit('/').next()) { Some(n) if !n.is_empty() => n, _ => "pagina.html" }
    }

    fn com_porta(&self) -> String { if self.porta == 443 { self.site.clone() } else { format!("{}:{}", self.site, self.porta) } }

    /// Se o site e so um endereco de rede, como 10.0.2.2
    pub fn ip(&self) -> Option<[u8; 4]> {
        let mut p = self.site.split('.').map(|n| n.parse::<u8>().ok());
        let ip = [p.next()??, p.next()??, p.next()??, p.next()??];
        p.next().is_none().then_some(ip)
    }
}

pub enum Resposta { Conteudo(Vec<u8>), Vai(Endereco) }

/// Vai lendo da conexao, e guarda o que ainda nao foi usado
struct Chegando<'a, C: Cano> { tls: &'a mut Tls<C>, tem: Vec<u8>, usado: usize }
impl<C: Cano> Chegando<'_, C> {
    fn mais(&mut self) -> Feito<bool> {
        if self.usado == self.tem.len() { self.tem.clear(); self.usado = 0; }
        let Some(d) = self.tls.le()? else { return Ok(false) };
        self.tem.extend(d);
        Ok(true)
    }

    /// Uma linha, sem o fim dela
    fn linha(&mut self, max: usize) -> Feito<Vec<u8>> {
        let mut vistos = 0;
        loop {
            let resto = &self.tem[self.usado..];
            if let Some(i) = resto[vistos..].iter().position(|&b| b == b'\n') {
                let l = &resto[..vistos + i];
                let l = l.strip_suffix(b"\r").unwrap_or(l).to_vec();
                self.usado += vistos + i + 1;
                return Ok(l);
            }
            vistos = resto.len();
            if vistos > max { return Err(ESTRANHO); }
            if !self.mais()? { return Err(CORTADO); }
        }
    }

    /// Passa `n` bytes para `para`, ou tudo ate a despedida
    fn passa(&mut self, n: Option<usize>, para: &mut Vec<u8>, conta: &mut dyn FnMut(usize)) -> Feito {
        let mut falta = n.unwrap_or(usize::MAX);
        while falta > 0 {
            if self.usado == self.tem.len() && !self.mais().map_err(|e| if para.is_empty() { e } else { CORTADO })? { return if n.is_none() { Ok(()) } else { Err(CORTADO) }; }
            let k = falta.min(self.tem.len() - self.usado);
            if para.len() + k > MAX { return Err(GRANDE); }
            para.try_reserve(k).map_err(|_| GRANDE)?;
            para.extend_from_slice(&self.tem[self.usado..self.usado + k]);
            self.usado += k;
            falta -= k;
            conta(para.len());
        }
        Ok(())
    }
}

/// Pede um endereco. `conta` fica sabendo quantos bytes ja chegaram.
pub fn pede<C: Cano>(tls: &mut Tls<C>, e: &Endereco, conta: &mut dyn FnMut(usize)) -> Feito<Resposta> {
    tls.escreve(format!("GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: PyxelOS\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n", e.caminho, e.com_porta()).as_bytes())?;
    let mut c = Chegando { tls, tem: Vec::new(), usado: 0 };
    loop {
        let primeira = c.linha(CABECA_MAX)?;
        let numero = primeira.strip_prefix(b"HTTP/1.").and_then(|l| l.get(2..5)).and_then(|n| core::str::from_utf8(n).ok()).and_then(|n| n.parse::<u16>().ok()).ok_or(ESTRANHO)?;
        let (mut tam, mut em_partes, mut vai, mut total) = (None, false, None, 0);
        loop {
            let l = c.linha(CABECA_MAX)?;
            if l.is_empty() { break; }
            total += l.len();
            if total > CABECA_MAX { return Err(ESTRANHO); }
            let l = String::from_utf8_lossy(&l);
            let (nome, valor) = l.split_once(':').ok_or(ESTRANHO)?;
            let valor = valor.trim();
            match nome.to_ascii_lowercase().as_str() {
                "content-length" => {
                    let n = valor.parse::<usize>().ok().filter(|_| valor.bytes().all(|b| b.is_ascii_digit())).ok_or(ESTRANHO)?;
                    if tam.is_some_and(|t| t != n) { return Err(ESTRANHO); }
                    tam = Some(n);
                }
                "transfer-encoding" => if valor.eq_ignore_ascii_case("chunked") { em_partes = true } else { return Err(ESTRANHO) },
                "content-encoding" => if !valor.eq_ignore_ascii_case("identity") { return Err("O site mandou isso comprimido, e ainda nao sei abrir."); },
                "location" => vai = Some(String::from(valor)),
                _ => {}
            }
        }
        match numero {
            // Um aviso, antes da resposta de verdade
            100..=199 => continue,
            200 => {}
            301 | 302 | 303 | 307 | 308 => return e.segue(&vai.ok_or(ESTRANHO)?).map(Resposta::Vai),
            401 | 403 => return Err("O site nao deixou pegar isso."),
            404 | 410 => return Err("O site disse que isso nao existe. Confira o endereco."),
            429 => return Err("O site pediu para esperar um pouco e tentar de novo."),
            500..=599 => return Err("O site esta com defeito agora. Tente mais tarde."),
            _ => return Err(ESTRANHO),
        }
        let mut v = Vec::new();
        if em_partes {
            loop {
                let l = c.linha(1024)?;
                let n = core::str::from_utf8(&l).ok().and_then(|l| usize::from_str_radix(l.split(';').next()?.trim(), 16).ok()).ok_or(ESTRANHO)?;
                if n == 0 { return Ok(Resposta::Conteudo(v)); }
                c.passa(Some(n), &mut v, conta)?;
                if !c.linha(2)?.is_empty() { return Err(ESTRANHO); }
            }
        }
        if let Some(n) = tam {
            if n > MAX { return Err(GRANDE); }
            v.try_reserve_exact(n).map_err(|_| GRANDE)?;
        }
        c.passa(tam, &mut v, conta)?;
        return Ok(Resposta::Conteudo(v));
    }
}
