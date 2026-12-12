//! Retro M3U Organizer: ventana nativa (WebView2) y modo de consola.
//!
//! - Sin argumentos: abre la ventana.
//! - `--scan <carpeta>`: muestra en JSON los juegos multidisco encontrados, sin mover nada.
//! - `--smoke-test <informe.json>`: abre la ventana, escribe el informe al cargar y sale.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod window;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .map(|i| args.get(i + 1).cloned())
    };
    if let Some(dir) = value("--scan") {
        attach_console();
        let Some(dir) = dir else {
            eprintln!("--scan necesita una carpeta");
            std::process::exit(2);
        };
        match m3u_organizer::scan(&PathBuf::from(dir)) {
            Ok(found) => println!(
                "{}",
                serde_json::to_string_pretty(&scan_json(&found)).unwrap()
            ),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let smoke = match value("--smoke-test") {
        Some(Some(path)) => Some(PathBuf::from(path)),
        Some(None) => {
            attach_console();
            eprintln!("--smoke-test necesita una ruta para el informe");
            std::process::exit(2);
        }
        None => None,
    };
    #[cfg(windows)]
    if let Err(e) = window::run(smoke) {
        attach_console();
        eprintln!("{e}");
        let _ = rfd::MessageDialog::new()
            .set_title("Retro M3U Organizer")
            .set_level(rfd::MessageLevel::Error)
            .set_description(e)
            .show();
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    {
        let _ = smoke;
        eprintln!("La ventana solo está disponible en Windows; usa --scan <carpeta>.");
        std::process::exit(2);
    }
}

pub fn scan_json(found: &m3u_organizer::Scan) -> serde_json::Value {
    serde_json::json!({
        "games": found.games.iter().map(|g| serde_json::json!({
            "name": g.name,
            "discs": g.discs.iter().map(|(n, f)| serde_json::json!({"number": n, "file": f})).collect::<Vec<_>>(),
            "conflicts": g.conflicts,
        })).collect::<Vec<_>>(),
        "warnings": found.warnings,
    })
}

fn attach_console() {
    romkit_shell::attach_console();
}
