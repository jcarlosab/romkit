// Incrusta el icono de Studio y los datos de versión.
fn main() {
    let icon = "../../assets/studio.ico";
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon)
            .set("ProductName", "ROMKit Studio")
            .set("FileDescription", "ROMKit Studio");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No se pudo incrustar el icono: {e}");
        }
    }
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=src/ui.html");
}
