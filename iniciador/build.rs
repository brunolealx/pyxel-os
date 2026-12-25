fn main() {
    println!("cargo:rerun-if-changed=pyxel.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("pyxel.ico");
    res.set("ProductName", "Pyxel OS");
    res.set("FileDescription", "Pyxel OS");
    res.compile().expect("falha ao embutir o icone");
}
