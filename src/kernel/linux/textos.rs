// Arquivos que nao existem no disco e que os programas de Linux esperam: o endereco de quem sabe os nomes dos sites,
// quem e a pessoa, e como esta o computador. So para ler, e feitos na hora em que sao abertos.
use super::*;
use crate::kernel::{memoria, tomadas};

pub const NOMES: &str = "/etc/resolv.conf";

pub fn le_texto(c: &str) -> Option<String> {
    Some(match c {
        NOMES => match tomadas::dns() { Some([a, b, c, d]) => format!("nameserver {a}.{b}.{c}.{d}\n"), None => String::from("# sem rede\n") },
        "/etc/hosts" => String::from("127.0.0.1 localhost pyxel\n"),
        "/etc/nsswitch.conf" => String::from("hosts: files dns\n"),
        "/etc/passwd" => String::from("pessoa:x:1000:1000::/:/bin/sh\n"),
        "/etc/group" => String::from("pessoa:x:1000:\n"),
        "/etc/os-release" => format!("NAME=\"Pyxel OS\"\nID=pyxel\nVERSION_ID={0}\nPRETTY_NAME=\"Pyxel OS {0}\"\n", env!("CARGO_PKG_VERSION")),
        "/proc/meminfo" => {
            let (tudo, livre) = (memoria::total() * 4, memoria::livres() * 4);
            format!("MemTotal: {tudo:>12} kB\nMemFree: {livre:>13} kB\nMemAvailable: {livre:>8} kB\nBuffers: 0 kB\nCached: 0 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n")
        }
        "/proc/cpuinfo" => String::from("processor\t: 0\nmodel name\t: Pyxel\ncpu cores\t: 1\n\n"),
        "/proc/sys/vm/overcommit_memory" => String::from("2\n"),
        "/proc/version" => format!("Pyxel OS {}\n", env!("CARGO_PKG_VERSION")),
        _ => return None,
    })
}
pub fn existe(c: &str) -> bool {
    matches!(c, NOMES | "/etc/hosts" | "/etc/nsswitch.conf" | "/etc/passwd" | "/etc/group" | "/etc/os-release"
        | "/proc/meminfo" | "/proc/cpuinfo" | "/proc/sys/vm/overcommit_memory" | "/proc/version")
}
