// Adaptadores de rede USB que falam do jeito padrao, o CDC-ECM: cada pacote e uma transferencia. Quem os acha e `usb`,
// e quem conversa com o controlador e `xhci`. So nos controladores USB 3, que tambem cuidam dos aparelhos USB 2.
use alloc::boxed::Box;

use super::{Motor, MENOR, PACOTE, RESERVADO};
use crate::kernel::usb::{self, Rede};
use crate::kernel::{ate, xhci};

struct Adaptador(Rede);

/// O primeiro que estiver ligado
pub fn liga() -> Option<Box<dyn Motor>> { usb::rede().map(|r| Box::new(Adaptador(r)) as Box<dyn Motor>) }

impl Motor for Adaptador {
    fn mac(&self) -> [u8; 6] { self.0.mac }
    // Sem o adaptador, e como se o cabo tivesse saido: quem pedir a rede procura outra
    fn tem_cabo(&self) -> bool { usb::rede() == Some(self.0) }

    fn manda(&mut self, pacote: &[u8]) -> bool {
        if !self.tem_cabo() { return false; }
        let mut p = [0; RESERVADO];
        p[..pacote.len()].copy_from_slice(pacote);
        let mut n = pacote.len().max(MENOR);
        // O fim de um pacote e uma parte menor que as outras. Se todas forem iguais, um byte a mais resolve.
        if n % self.0.parte as usize == 0 { n += 1; }
        ate(100, || xhci::manda_pacote(self.0.controle, self.0.vaga, self.0.fora, &p[..n]))
    }

    fn recebe(&mut self, para: &mut [u8]) -> Option<usize> {
        if !self.tem_cabo() { return None; }
        let max = para.len().min(PACOTE);
        xhci::recebe_pacote(self.0.controle, self.0.vaga, self.0.dentro, &mut para[..max])
    }
}
