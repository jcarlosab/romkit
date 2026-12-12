// Incrusta el icono de Translator y los datos de versión.
fn main() {
    let icon = "../../assets/translator.ico";
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon)
            .set("ProductName", "ROMKit Translator")
            .set("FileDescription", "ROMKit Translator");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No se pudo incrustar el icono: {e}");
        }
    }
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=src/ui.html");
}
