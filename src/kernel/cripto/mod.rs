// A criptografia do HTTPS, escrita aqui mesmo: o kernel nao usa biblioteca de fora. O que mexe com segredos
// (X25519, ChaCha20-Poly1305, AES-GCM) nao tem desvio nem tabela que dependa deles, para o tempo gasto nao contar nada
// a ninguem. O que confere assinaturas so ve dados publicos.
pub mod aes;
pub mod assinatura;
pub mod chacha;
pub mod grande;
pub mod sha512;
pub mod x25519;

/// Se sao iguais, gastando sempre o mesmo tempo
pub fn iguais(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && core::hint::black_box(a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b))) == 0
}

/// Fecha e abre pacotes com uma chave. `nonce` nunca pode repetir com a mesma chave.
pub enum Cofre { ChaCha([u8; 32]), Aes(aes::Aes) }
pub const SELO: usize = 16;

impl Cofre {
    fn selo(&self, nonce: &[u8; 12], junto: &[u8], fechado: &[u8]) -> [u8; SELO] {
        match self { Cofre::ChaCha(k) => chacha::selo(k, nonce, junto, fechado), Cofre::Aes(a) => a.selo(nonce, junto, fechado) }
    }
    fn mistura(&self, nonce: &[u8; 12], dados: &mut [u8]) {
        match self { Cofre::ChaCha(k) => chacha::mistura(k, 1, nonce, dados), Cofre::Aes(a) => a.mistura(nonce, dados) }
    }

    pub fn fecha(&self, nonce: &[u8; 12], junto: &[u8], dados: &mut [u8]) -> [u8; SELO] {
        self.mistura(nonce, dados);
        self.selo(nonce, junto, dados)
    }

    /// Abre no proprio lugar. None se alguem mexeu no pacote: ai os dados ficam fechados.
    #[must_use]
    pub fn abre(&self, nonce: &[u8; 12], junto: &[u8], dados: &mut [u8], selo: &[u8]) -> Option<()> {
        if !iguais(&self.selo(nonce, junto, dados), selo) { return None; }
        self.mistura(nonce, dados);
        Some(())
    }
}
