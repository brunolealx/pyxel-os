// DER, o formato dos certificados: cada coisa tem um tipo, um tamanho e o conteudo. Nada aqui confia no tamanho dito.
pub const INTEIRO: u8 = 2;
pub const BITS: u8 = 3;
pub const BYTES: u8 = 4;
pub const NOME: u8 = 6; // de um algoritmo ou de uma extensao
pub const LISTA: u8 = 0x30;

#[derive(Clone, Copy)]
pub struct Der<'a>(pub &'a [u8]);

impl<'a> Der<'a> {
    /// A proxima coisa: o tipo, o conteudo, e ela inteira
    pub fn item(&mut self) -> Option<(u8, &'a [u8], &'a [u8])> {
        let b = self.0;
        let (tipo, primeiro) = (*b.first()?, *b.get(1)? as usize);
        let (inicio, tam) = match primeiro {
            0..=0x7F => (2, primeiro),
            0x81..=0x83 => {
                let n = primeiro & 0x7F;
                (2 + n, b.get(2..2 + n)?.iter().fold(0, |t, &b| t << 8 | b as usize))
            }
            _ => return None,
        };
        // O DER so aceita o jeito mais curto de dizer um tamanho
        if primeiro > 0x7F && tam < [0x80, 0x100, 0x1_0000][(primeiro & 0x7F) - 1] { return None; }
        let conteudo = b.get(inicio..inicio + tam)?;
        self.0 = &b[inicio + tam..];
        Some((tipo, conteudo, &b[..inicio + tam]))
    }

    pub fn pega(&mut self, tipo: u8) -> Option<&'a [u8]> { self.item().filter(|i| i.0 == tipo).map(|i| i.1) }

    /// So se a proxima coisa for desse tipo; senao, nem mexe
    pub fn talvez(&mut self, tipo: u8) -> Option<&'a [u8]> { if self.0.first() == Some(&tipo) { self.pega(tipo) } else { None } }
}
