fn main() {
    let icone = "../../iniciador/pyxel.ico";
    println!("cargo:rerun-if-changed={icone}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icone);
    res.set("ProductName", "Pyxel Linux");
    res.set("FileDescription", "Pyxel Linux");
    res.compile().expect("falha ao embutir o icone");
}
