fn main() {
    let icone = "../../iniciador/pyxel.ico";
    println!("cargo:rerun-if-changed={icone}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icone);
    res.set("ProductName", "Espaço para o Pyxel");
    res.set("FileDescription", "Separa espaço no SSD para o Pyxel");
    // Mudar o tamanho de uma particao exige administrador.
    res.set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
<requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
</requestedPrivileges></security></trustInfo></assembly>"#);
    res.compile().expect("falha ao embutir o icone");
}
