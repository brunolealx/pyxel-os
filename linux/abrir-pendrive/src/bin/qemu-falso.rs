//! QEMU de mentira, so para o teste: abre o disco do mesmo jeito que o QEMU do Windows
//! (so leitura compartilhada) e grava uma marca no comeco da particao do sistema.
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a.starts_with("whpx")) {
        eprintln!("WHPX: sem aceleracao neste teste");
        std::process::exit(1);
    }
    let drive = args.iter().find_map(|a| a.split(',').find_map(|o| o.strip_prefix("file="))).expect("sem -drive");
    let mut f = OpenOptions::new().read(true).write(true).share_mode(1).open(drive).expect("nao abriu o disco");
    std::thread::sleep(std::time::Duration::from_secs(8));
    let mut marca = [0u8; 512];
    marca[..16].copy_from_slice(b"PYXEL-NA-JANELA!");
    f.seek(SeekFrom::Start(135168 * 512 + 4096)).unwrap();
    f.write_all(&marca).unwrap();
    f.sync_all().unwrap();
}
