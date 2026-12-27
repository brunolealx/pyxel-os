// Os programas nao usam a busca do terminal, que junta pastas de varios discos
// e aceita tambem o segundo nome (8.3) de cada arquivo.
use super::{grava, na_memoria, nao_repete, preferidos, ram, separa, volumes, Disco, Arquivo, Fat, Volume, JA_EXISTE};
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

/// Um arquivo de varios pedacos vai e volta igual, e o que se guarda sem escolher continua indo para o disco de verdade
pub fn prova_da_memoria() -> Option<()> {
    let antes = Dados::escolhe();
    let d = Dados::da_memoria()?;
    d.prepara("prova/dentro").ok()?;
    let v: Vec<u8> = (0..5_000_001u32).map(|i| (i ^ i >> 8 ^ i >> 16) as u8).collect();
    for _ in 0..2 {
        if d.ve("prova/dentro/grande", true).is_err() { d.cria("prova/dentro/grande", false).ok()?; }
        d.grava("prova/dentro/grande", &v).ok()?;
    }
    let certo = super::le("prova/dentro/grande", v.len()).is_some_and(|l| l.0 == v);
    d.apaga("prova/dentro/grande", false).ok()?;
    (certo && d.confere(true).is_ok() && antes.is_none_or(|a| Dados::escolhe() == Some(a))).then_some(())
}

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

    /// Uma particao com lugar para mais `bytes`. Se `fica` ja existir em uma delas, so serve ela: com duas copias,
    /// valeria a antiga.
    pub fn com_lugar(bytes: usize, fica: &str) -> Result<Option<Self>, ()> {
        let todas = || volumes(preferidos()).filter_map(|v| if let Volume::Fat(f) = v { (f.d.grava() && !f.do_qemu && f.aceita().is_ok()).then_some(Self(f)) } else { None });
        let cabe = |d: &Self| d.0.livres(bytes.div_ceil(d.0.por_bloco * super::SETOR)).is_ok();
        match todas().find(|d| d.ve(fica, false).is_ok()) {
            Some(d) => if cabe(&d) { Ok(Some(d)) } else { Err(()) },
            None => Ok(todas().find(cabe)),
        }
    }

    /// O disco de memoria, que passa a existir agora se ainda nao houver
    pub fn da_memoria() -> Option<Self> {
        if na_memoria().is_none() { *na_memoria() = Some(ram::Ram::novo()?); }
        Fat::abre(Disco::Ram, 0).map(Self)
    }
    pub fn e_da_memoria(&self) -> bool { self.0.d == Disco::Ram }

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
