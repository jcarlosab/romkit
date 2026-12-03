// Incrusta el icono y los datos de versión en el .exe de Windows.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("logo/logo.ico")
            .set("ProductName", "Gestor de ROMs")
            .set("FileDescription", "Gestor de ROMs, guardados y trucos");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No se pudo incrustar el icono: {e}");
        }
    }
    println!("cargo:rerun-if-changed=logo/logo.ico");
    println!("cargo:rerun-if-changed=index.html");
}
