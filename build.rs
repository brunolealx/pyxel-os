// Compila os programas que vao dentro do sistema (programas/), antes do sistema.
use std::{env, path::Path, process::Command};

fn main() {
    for p in ["Cargo.toml", "Cargo.lock", "src"] { println!("cargo:rerun-if-changed=programas/{p}"); }
    let saida = Path::new(&env::var("OUT_DIR").unwrap()).join("programas");
    let certo = Command::new(env::var("CARGO").unwrap())
        .current_dir("programas")
        .args(["build", "--release", "--locked", "--bins", "--target", "x86_64-unknown-none", "--target-dir"])
        .arg(&saida)
        // As opcoes do sistema nao servem para os programas
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .status()
        .expect("nao consegui abrir o cargo");
    assert!(certo.success(), "os programas nao compilaram. Se faltar o alvo: rustup target add x86_64-unknown-none");
    println!("cargo:rustc-env=PROGRAMAS={}", saida.join("x86_64-unknown-none/release").display());
}
