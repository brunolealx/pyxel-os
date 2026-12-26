// Os programas nao usam a busca do terminal, que junta pastas de varios discos
// e aceita tambem o segundo nome (8.3) de cada arquivo.
use super::{grava, nao_repete, preferidos, separa, volumes, Arquivo, Fat, Volume, JA_EXISTE};
use alloc::vec::Vec;

type Resultado<T = ()> = Result<T, i64>;
const ENOENT: i64 = 2;
const EIO: i64 = 5;
const EEXIST: i64 = 17;
const ENOTDIR: i64 = 20;
const EISDIR: i64 = 21;
const EROFS: i64 = 30;
const ENOTEMPTY: i64 = 39;

fn erro(e: &str) -> i64 {
    match e {
        JA_EXISTE => EEXIST,
        grava::CHEIO | grava::PASTA_CHEIA | grava::RAIZ_CHEIA => 28,
        grava::SEM_MEMORIA => 12,
        _ => EIO,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Dados(Fat);

impl Dados {
    // Fixa a particao antes de comecar o programa. O disco de boot do QEMU
    // pode ser so para leitura, com os dados no segundo virtio.
    pub fn escolhe() -> Option<Self> {
        let mut leitura = None;
        for v in volumes(preferidos()) {
            if let Volume::Fat(f) = v {
                if f.d.grava() && !f.do_qemu { return Some(Self(f)); }
                if leitura.is_none() && v.acha("dados").is_some() { leitura = Some(Self(f)); }
            }
        }
        leitura
    }

    pub fn confere(&self, escrita: bool) -> Resultado {
        let f = self.0;
        if Fat::abre(f.d, f.inicio) != Some(f) { return Err(EIO); }
        if escrita {
            if !f.d.grava() || f.do_qemu { return Err(EROFS); }
            f.aceita().map_err(erro)?;
        }
        Ok(())
    }

    fn filho(&self, pai: u32, nome: &str) -> Resultado<Option<Arquivo>> {
        let a = self.0.pasta(pai).ok_or(EIO)?.into_iter().find(|a| a.nome.eq_ignore_ascii_case(nome));
        if let Some(a) = &a {
            if a.pasta && (a.inicio < 2 || a.inicio - 2 >= self.0.blocos || self.0.bits == 32 && a.inicio == self.0.raiz_bloco) { return Err(EIO); }
        }
        Ok(a)
    }

    fn pasta(&self, caminho: &str, cria: bool) -> Resultado<u32> {
        let mut pai = 0;
        for (i, n) in caminho.split('/').filter(|s| !s.is_empty()).enumerate() {
            if i != 0 && i % 16 == 0 { crate::kernel::guardados::pausa(); }
            pai = match self.filho(pai, n)? {
                Some(a) if a.pasta => a.inicio,
                Some(_) => return Err(ENOTDIR),
                None if cria => {
                    nao_repete(&self.0, pai, n, None).map_err(erro)?;
                    self.0.cria_pasta(pai, n).map_err(erro)?
                }
                None => return Err(ENOENT),
            };
        }
        Ok(pai)
    }

    pub fn prepara(&self, raiz: &str) -> Resultado { self.pasta(raiz, true).map(|_| ()) }

    fn lugar(&self, c: &str) -> Resultado<(u32, Option<Arquivo>)> {
        let (pai, nome) = separa(c);
        let p = self.pasta(pai, false)?;
        Ok((p, self.filho(p, nome)?))
    }

    pub fn ve(&self, c: &str, escrita: bool) -> Resultado<Arquivo> {
        let a = self.lugar(c)?.1.ok_or(ENOENT)?;
        if escrita && a.protegido { return Err(EROFS); }
        Ok(a)
    }

    pub fn le(&self, a: &Arquivo) -> Resultado<Vec<u8>> {
        let mut v = Vec::new();
        let tam = a.tam.checked_next_multiple_of(self.0.por_bloco * super::SETOR).ok_or(EIO)?;
        v.try_reserve_exact(tam).map_err(|_| 12)?;
        self.0.le_blocos(a.inicio, a.tam, v).filter(|b| b.len() == a.tam).ok_or(EIO)
    }

    pub fn lista(&self, c: &str) -> Resultado<Vec<Arquivo>> {
        self.0.pasta(self.pasta(c, false)?).ok_or(EIO)
    }

    pub fn cria(&self, c: &str, pasta: bool) -> Resultado {
        let (p, ja) = self.lugar(c)?;
        if ja.is_some() { return Err(EEXIST); }
        let nome = separa(c).1;
        nao_repete(&self.0, p, nome, None).map_err(erro)?;
        if pasta { self.0.cria_pasta(p, nome).map_err(erro)?; }
        else { self.0.grava_arquivo(p, nome, None, &[]).map_err(erro)?; }
        Ok(())
    }

    pub fn grava(&self, c: &str, dados: &[u8]) -> Resultado {
        let (p, a) = self.lugar(c)?;
        let a = a.ok_or(ENOENT)?;
        if a.pasta { return Err(EISDIR); }
        if a.protegido { return Err(EROFS); }
        self.0.grava_arquivo(p, "", Some(&a), dados).map_err(erro)
    }

    /// Guarda no disco a data de um item, se a de la for outra. Um minuto de diferenca nao vale gastar o pendrive.
    pub fn data(&self, c: &str, ms: u64) -> Resultado {
        let (p, a) = self.lugar(c)?;
        let a = a.ok_or(ENOENT)?;
        if a.protegido || a.data.abs_diff(ms) <= 60_000 { return Ok(()); }
        self.0.data(p, &a, ms).map_err(erro)
    }

    fn pode_tirar(&self, a: &Arquivo, pasta: bool) -> Resultado {
        if a.pasta != pasta { return Err(if pasta { ENOTDIR } else { EISDIR }); }
        if a.protegido { return Err(EROFS); }
        if pasta && !self.0.pasta(a.inicio).ok_or(EIO)?.is_empty() { return Err(ENOTEMPTY); }
        Ok(())
    }

    pub fn apaga(&self, c: &str, pasta: bool) -> Resultado {
        let (p, a) = self.lugar(c)?;
        let a = a.ok_or(ENOENT)?;
        self.pode_tirar(&a, pasta)?;
        self.0.apaga(p, &a).map_err(erro)
    }

    pub fn muda(&self, de: &str, para: &str, exclusivo: bool) -> Resultado {
        let (p, a) = self.lugar(de)?;
        let a = a.ok_or(ENOENT)?;
        let (q, b) = self.lugar(para)?;
        if exclusivo && b.is_some() { return Err(EEXIST); }
        if de == para { return Ok(()); }
        if a.protegido { return Err(EROFS); }
        let nome = separa(para).1;
        let troca = b.as_ref().filter(|b| p != q || a.lugar != b.lugar);
        if let Some(b) = troca { self.pode_tirar(b, a.pasta)?; }
        else { nao_repete(&self.0, q, nome, Some(&a).filter(|_| p == q)).map_err(erro)?; }
        self.0.renomeia(p, &a, q, nome, troca).map_err(erro)
    }
}
