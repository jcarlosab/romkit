// Incrusta el icono y los datos de versión en el .exe de Windows.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("m3u-logo.ico")
            .set("ProductName", "Retro M3U Organizer")
            .set("FileDescription", "Retro M3U Organizer");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No se pudo incrustar el icono: {e}");
        }
    }
    println!("cargo:rerun-if-changed=m3u-logo.ico");
    println!("cargo:rerun-if-changed=src/ui.html");
}
