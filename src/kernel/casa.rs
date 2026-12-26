// A casa do Pyxel: quatro pastas, cada uma com um dono, e o dono decide quem mexe. As regras estao em docs/CASA.md.
use super::disco;

pub const COMODOS: [(&str, &str); 4] = [
    ("eu", "o que e seu. Nenhum programa mexe aqui"),
    ("programas", "os programas, cada um na pasta dele"),
    ("dados", "o que cada programa guarda. Um nao ve o do outro"),
    ("pyxel", "o que e do sistema: certificados e drivers"),
];
pub const EU: &str = "eu";
pub const PROGRAMAS: &str = "programas";
const DADOS: &str = "dados";
const PYXEL: &str = "pyxel";

// Um programa em pasta: o ELF, e a ficha que diz de quem ele e
pub const PROGRAMA: &str = "programa";
pub const FICHA: &str = "ficha.txt";

/// Os lugares do que e do sistema: o da casa, e o de antes dela
pub const CERTIFICADOS: [&str; 2] = ["pyxel/certificados", "certificados"];
pub const DRIVERS: [&str; 2] = ["pyxel/drivers", "drivers"];

fn partes(caminho: &str) -> impl Iterator<Item = &str> { caminho.split(['/', '\\', ':']).filter(|p| !p.is_empty()) }
fn e(a: Option<&str>, b: &str) -> bool { a.is_some_and(|a| a.eq_ignore_ascii_case(b)) }

/// So quem mora em `programas`, no disco do Pyxel, tem uma pasta em `dados`. Senao, um arquivo qualquer com o nome
/// de um programa leria o que ele guardou.
pub fn tem_dados(caminho: &str) -> bool {
    let mut p = partes(caminho);
    !disco::comeca_no_disco(caminho) && e(p.next(), PROGRAMAS) && p.next().is_some() && p.next().is_none_or(|u| e(Some(u), PROGRAMA)) && p.next().is_none()
}

/// O que vem da internet nao vira programa nem parte do sistema sem a pessoa levar para la
pub fn aceita_de_fora(caminho: &str) -> bool {
    let p = partes(caminho).nth(disco::comeca_no_disco(caminho) as usize);
    ![PROGRAMAS, DADOS, PYXEL].iter().any(|c| e(p, c))
}

/// As quatro pastas nao saem do lugar
pub fn e_comodo(nome: &str) -> bool { COMODOS.iter().any(|c| c.0.eq_ignore_ascii_case(nome)) }
/// O disco que tem esta pasta foi arrumado pelo Pyxel
pub const MARCA: &str = PYXEL;
