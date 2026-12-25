fn main() {
    let icone = "../../iniciador/pyxel.ico";
    println!("cargo:rerun-if-changed={icone}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icone);
    res.set("ProductName", "Pyxel no pendrive");
    res.set("FileDescription", "Instala o Pyxel em um pendrive");
    // Gravar direto em um disco exige administrador.
    res.set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
<requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
</requestedPrivileges></security></trustInfo></assembly>"#);
    res.compile().expect("falha ao embutir o icone");
}
