//! Gestor de ROMs y partidas guardadas.
//! Uso: GestorRoms.exe [carpeta_roms] [--port N] [--browser | --no-browser] [--smoke-test informe.json]
//! Sirve la interfaz en http://127.0.0.1:8790 y la muestra en su propia ventana (WebView2).
//! `--browser` usa el navegador con consola, como antes; `--no-browser` solo sirve la interfaz.
// En release no se abre consola: la ventana es la aplicación.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod analysis;
mod cheats;
mod config;
mod normalize;
mod ops;
mod romdups;
mod roms;
mod saveimg;
mod saves;
mod savesvc;
#[cfg(windows)]
mod window;

use romdups::RomManager;
use savesvc::SaveService;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use tiny_http::{Header, Method, Request, Response, Server};

const INDEX: &str = include_str!("../index.html");
const LOGO: &[u8] = include_bytes!("../logo/logo-128.png");
const APP_ID: &str = "gestor-roms";

struct App {
    roms: std::sync::Mutex<Arc<RomManager>>,
    saves: Arc<SaveService>,
    cheats: Arc<cheats::Cheats>,
}

impl App {
    fn roms(&self) -> Arc<RomManager> {
        self.roms.lock().unwrap().clone()
    }

    /// Cambia la carpeta de ROMs: la guarda en la configuración y vuelve a escanear todo.
    fn set_root(&self, path: &str) -> Value {
        let p = PathBuf::from(path.trim());
        if !p.is_dir() {
            return json!({"message": "", "errors": [format!("No existe la carpeta {}", p.display())]});
        }
        let systems = count_systems(&p);
        {
            let mut cfg = self.saves.cfg.lock().unwrap();
            cfg.roms_root = p.clone();
            if let Err(e) = cfg.save() {
                return json!({"message": "", "errors": [format!("No se pudo guardar la configuración: {e}")]});
            }
        }
        let m = RomManager::new(p.clone());
        m.start_scan();
        *self.roms.lock().unwrap() = m;
        self.saves.start_scan();
        let mut msg = format!("Carpeta de ROMs: {} ({systems} sistemas)", p.display());
        if systems == 0 {
            msg += "\n\nAviso: no tiene subcarpetas. El gestor espera una subcarpeta por sistema (p. ej. «Nintendo GBA», «Sony PSP»).";
        }
        json!({"message": msg, "errors": []})
    }
}

fn count_systems(p: &std::path::Path) -> usize {
    std::fs::read_dir(p)
        .map(|r| {
            r.flatten()
                .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('_'))
                .count()
        })
        .unwrap_or(0)
}

/// Pregunta la carpeta de ROMs con el diálogo de Windows (primer arranque o carpeta desaparecida).
fn ask_root(missing: &std::path::Path) -> Option<PathBuf> {
    println!("No encuentro la carpeta de ROMs: {}", missing.display());
    println!("Elige tu carpeta de ROMs en la ventana que se ha abierto…");
    loop {
        let picked = rfd::FileDialog::new()
            .set_title("Elige la carpeta de tus ROMs (una subcarpeta por sistema)")
            .pick_folder()?;
        if count_systems(&picked) > 0 {
            return Some(picked);
        }
        let again = rfd::MessageDialog::new()
            .set_title("Gestor de ROMs")
            .set_description(format!(
                "«{}» no tiene subcarpetas.\n\nEl gestor espera una subcarpeta por sistema (p. ej. «Nintendo GBA», «Sony PSP»).\n\n¿Usarla de todos modos?",
                picked.display()
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if again == rfd::MessageDialogResult::Yes {
            return Some(picked);
        }
    }
}

/// Cómo se muestra la interfaz.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Ventana propia con WebView2 (predeterminado en Windows).
    Window,
    /// Navegador del sistema y consola abierta mientras se usa.
    Browser,
    /// Solo el servidor, sin abrir nada.
    Headless,
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut port: u16 = 8790;
    if let Some(i) = args.iter().position(|a| a == "--port") {
        port = args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(port);
        args.drain(i..(i + 2).min(args.len()));
    }
    let mut smoke = None;
    if let Some(i) = args.iter().position(|a| a == "--smoke-test") {
        smoke = args.get(i + 1).map(PathBuf::from);
        args.drain(i..(i + 2).min(args.len()));
        if smoke.is_none() {
            attach_console();
            eprintln!("--smoke-test necesita una ruta para el informe");
            std::process::exit(2);
        }
    }
    #[allow(unused_mut)]
    let mut mode = if args.iter().any(|a| a == "--no-browser") {
        Mode::Headless
    } else if args.iter().any(|a| a == "--browser") || !cfg!(windows) {
        Mode::Browser
    } else {
        Mode::Window
    };
    args.retain(|a| !a.starts_with("--"));
    if mode != Mode::Window {
        attach_console();
    }

    // Si ya hay una instancia abierta, se trae su ventana al frente (o se abre el navegador).
    if smoke.is_none() {
        if let Some(focused) = already_running(port) {
            if !focused {
                println!("El gestor ya está abierto; abriendo el navegador…");
                open_browser(&format!("http://127.0.0.1:{port}"));
            }
            return;
        }
    }

    let mut cfg = config::Config::load();
    let first_run = !config::config_path().exists();
    let mut cfg_root = cfg.roms_root.clone();
    if let Some(r) = args.first() {
        cfg_root = PathBuf::from(r);
    }
    if !cfg_root.is_dir() || (first_run && args.is_empty() && count_systems(&cfg_root) == 0) {
        match ask_root(&cfg_root) {
            Some(p) => {
                cfg_root = p;
                cfg.roms_root = cfg_root.clone();
                if let Err(e) = cfg.save() {
                    eprintln!("Aviso: no se pudo guardar la configuración: {e}");
                }
            }
            None => {
                fail("No se ha elegido carpeta de ROMs. Vuelve a abrir el gestor cuando quieras.", mode);
                return;
            }
        }
    }
    let mut server = None;
    for p in port..port + 20 {
        if let Ok(s) = Server::http(("127.0.0.1", p)) {
            server = Some(s);
            port = p;
            break;
        }
    }
    let Some(server) = server else {
        fail(&format!("No hay ningún puerto libre entre {port} y {}", port + 19), mode);
        return;
    };

    let app = Arc::new(App {
        roms: std::sync::Mutex::new(RomManager::new(cfg_root.clone())),
        saves: SaveService::new(&cfg_root),
        cheats: Arc::new(cheats::Cheats::new()),
    });
    app.roms().start_scan();
    app.saves.start_scan();

    let url = format!("http://127.0.0.1:{port}");
    let serving = std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let app = app.clone();
            std::thread::spawn(move || handle(&app, req));
        }
    });

    #[cfg(windows)]
    if mode == Mode::Window {
        // Solo vuelve si no se pudo crear la ventana; al cerrarla termina el proceso.
        let Err(e) = window::run(&url, smoke.clone());
        if smoke.is_some() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        let _ = rfd::MessageDialog::new()
            .set_title("Gestor de ROMs")
            .set_level(rfd::MessageLevel::Warning)
            .set_description(format!(
                "No se pudo abrir la ventana del gestor ({e}).\n\nSe usará el navegador. Para la ventana propia instala Microsoft Edge WebView2 Runtime."
            ))
            .show();
        mode = Mode::Browser;
        attach_console();
    }
    if smoke.is_some() {
        eprintln!("--smoke-test solo está disponible con la ventana propia");
        std::process::exit(2);
    }

    println!("Gestor de ROMs");
    println!("  Carpeta de ROMs: {}", cfg_root.display());
    println!("  Abierto en:      {url}");
    println!("\nDeja esta ventana abierta mientras uses el gestor. Ciérrala para salir.");
    if mode == Mode::Browser {
        open_browser(&url);
    }
    let _ = serving.join();
}

/// Informa de un error: por consola, o con un diálogo si la aplicación no tiene consola.
fn fail(message: &str, mode: Mode) {
    eprintln!("{message}");
    if mode == Mode::Window {
        let _ = rfd::MessageDialog::new()
            .set_title("Gestor de ROMs")
            .set_level(rfd::MessageLevel::Error)
            .set_description(message)
            .show();
    } else {
        pause();
    }
}

/// Recupera una consola para los modos navegador y servidor (en release no hay ninguna).
fn attach_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process: u32) -> i32;
            fn AllocConsole() -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: llamadas de Win32 sin punteros; fallan sin efectos si ya hay consola.
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                AllocConsole();
            }
        }
    }
}

fn pause() {
    println!("\nPulsa Intro para salir…");
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// Si hay otra instancia en `port`: `Some(true)` si ha traído su ventana al frente,
/// `Some(false)` si no tiene ventana propia. `None` si no hay ninguna.
fn already_running(port: u16) -> Option<bool> {
    let ping = local_get(port, "/api/ping")?;
    if !ping.contains(APP_ID) {
        return None;
    }
    Some(local_get(port, "/api/focus").is_some_and(|r| r.contains("\"focused\":true")))
}

fn local_get(port: u16, path: &str) -> Option<String> {
    let mut s = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::time::Duration::from_millis(300),
    )
    .ok()?;
    let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(800)));
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).ok()?;
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    Some(buf)
}

/// Trae la ventana propia al frente, si la hay.
fn focus_window() -> bool {
    #[cfg(windows)]
    return window::request_focus();
    #[cfg(not(windows))]
    false
}

fn open_browser(url: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
}

fn json_resp(v: &Value, code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(serde_json::to_vec(v).unwrap())
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
}

fn ids_of(v: &Value) -> Vec<usize> {
    v.get("ids")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect())
        .unwrap_or_default()
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn handle(app: &App, mut req: Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let query = url.split_once('?').map(|x| x.1.to_string()).unwrap_or_default();
    let method = req.method().clone();

    if method == Method::Post {
        // Solo aceptamos peticiones de la propia página (protección CSRF básica).
        let origin = req.headers().iter().find(|h| h.field.equiv("Origin")).map(|h| h.value.as_str().to_string());
        if let Some(o) = origin {
            let ok = o.starts_with("http://127.0.0.1:") || o.starts_with("http://localhost:");
            if !ok {
                let _ = req.respond(json_resp(&json!({"error": "origen no permitido"}), 403));
                return;
            }
        }
    }
    let mut body = String::new();
    let _ = req.as_reader().read_to_string(&mut body);
    let data: Value = serde_json::from_str(&body).unwrap_or(json!({}));

    let resp = match (method, path.as_str()) {
        (Method::Get, "/") | (Method::Get, "/index.html") => {
            let r = Response::from_string(INDEX)
                .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap());
            let _ = req.respond(r);
            return;
        }
        (Method::Get, "/logo.png") | (Method::Get, "/favicon.ico") => {
            let r = Response::from_data(LOGO)
                .with_header(Header::from_bytes("Content-Type", "image/png").unwrap())
                .with_header(Header::from_bytes("Cache-Control", "max-age=86400").unwrap());
            let _ = req.respond(r);
            return;
        }
        (Method::Get, "/api/ping") => json!({"app": APP_ID}),
        (Method::Get, "/api/focus") => json!({"focused": focus_window()}),
        (Method::Get, "/api/status") => serde_json::to_value(app.roms().status()).unwrap(),
        (Method::Get, "/api/data") => app.roms().snapshot(),
        (Method::Get, "/api/quarantine") => serde_json::to_value(app.roms().quarantined()).unwrap(),
        (Method::Post, "/api/scan") => json!({"started": app.roms().start_scan()}),
        (Method::Post, "/api/move") => {
            let (moved, errors) = app.roms().quarantine(&ids_of(&data));
            app.roms().start_scan();
            json!({"moved": moved, "errors": errors})
        }
        (Method::Post, "/api/restore") => {
            let targets: HashSet<String> = data
                .get("paths")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let (restored, errors) = app.roms().restore(&targets);
            app.roms().start_scan();
            json!({"restored": restored, "errors": errors})
        }
        (Method::Post, "/api/reveal") => {
            let p = PathBuf::from(str_of(&data, "path"));
            if p.exists() {
                ops::reveal(&p);
            }
            json!({"ok": true})
        }
        (Method::Post, "/api/roms/root") => app.set_root(str_of(&data, "path")),
        (Method::Post, "/api/pick_folder") => {
            let mut d = rfd::FileDialog::new().set_title("Elige una carpeta");
            let start = PathBuf::from(str_of(&data, "start"));
            if start.is_dir() {
                d = d.set_directory(start);
            }
            json!({"path": d.pick_folder().map(|p| p.to_string_lossy().to_string())})
        }
        // ---- guardados
        (Method::Get, "/api/saves/image") => {
            let id = query.split('&').find_map(|kv| kv.strip_prefix("id=")).and_then(|v| v.parse().ok());
            let img = id.and_then(|i| app.saves.image(i));
            let _ = match img {
                Some((bytes, mime)) => req.respond(
                    Response::from_data(bytes)
                        .with_header(Header::from_bytes("Content-Type", mime).unwrap())
                        .with_header(Header::from_bytes("Cache-Control", "max-age=60").unwrap()),
                ),
                None => req.respond(Response::from_string("sin imagen").with_status_code(404)),
            };
            return;
        }
        // ---- trucos
        (Method::Get, "/api/cheats/systems") => {
            let roms = app.saves.roms();
            let mut systems: Vec<String> = roms.iter().map(|r| r.system.clone()).collect();
            systems.dedup();
            json!({
                "loading": roms.is_empty() && app.saves.scanning(),
                "dir": app.cheats.dir.to_string_lossy(),
                "systems": systems.iter().map(|s| json!({
                    "system": s, "source": cheats::libretro_dir(s),
                    "roms": roms.iter().filter(|r| &r.system == s).count(),
                })).collect::<Vec<_>>(),
            })
        }
        (Method::Get, "/api/cheats/bulk") => app.cheats.bulk_status(),
        (Method::Post, p) if p.starts_with("/api/cheats/") => cheat_route(app, p, &data),
        (Method::Get, "/api/saves/status") => app.saves.status(),
        (Method::Get, "/api/saves/data") => app.saves.data(),
        (Method::Post, "/api/saves/scan") => json!({"started": app.saves.start_scan()}),
        (Method::Post, "/api/saves/backup") => app.saves.backup(&ids_of(&data)),
        (Method::Post, "/api/saves/quarantine") => app.saves.quarantine(&ids_of(&data)),
        (Method::Post, "/api/saves/restore_backup") => app.saves.restore_backup(str_of(&data, "dir")),
        (Method::Post, "/api/saves/restore_quarantined") => app.saves.restore_quarantined(str_of(&data, "dir")),
        (Method::Post, "/api/saves/link") => {
            let rom = data.get("rom").and_then(|x| x.as_str());
            app.saves.link(str_of(&data, "save"), rom)
        }
        (Method::Post, "/api/saves/config") => app.saves.set_config(&data),
        _ => {
            let _ = req.respond(json_resp(&json!({"error": "no encontrado"}), 404));
            return;
        }
    };
    let _ = req.respond(json_resp(&resp, 200));
}

fn find_rom(app: &App, path: &str) -> Option<roms::Rom> {
    app.saves.roms().into_iter().find(|r| r.path.to_string_lossy() == path)
}

fn err(e: impl std::fmt::Display) -> Value {
    json!({"message": "", "errors": [e.to_string()]})
}

fn cheat_route(app: &App, p: &str, data: &Value) -> Value {
    let c = &app.cheats;
    if p == "/api/cheats/list" {
        return c.list(&app.saves.roms(), str_of(data, "system"));
    }
    if p == "/api/cheats/bulk" {
        let sys = str_of(data, "system").to_string();
        let over = data.get("overwrite").and_then(|x| x.as_bool()).unwrap_or(false);
        return match c.bulk(app.saves.roms(), sys, over) {
            Ok(()) => json!({"message": "Descarga iniciada", "errors": []}),
            Err(e) => err(e),
        };
    }
    if p == "/api/cheats/preview" {
        return match c.fetch(str_of(data, "system"), str_of(data, "file")) {
            Ok(v) => json!({"cheats": v, "errors": []}),
            Err(e) => err(e),
        };
    }
    let Some(rom) = find_rom(app, str_of(data, "rom")) else { return err("No encuentro esa ROM; vuelve a escanear") };
    match p {
        "/api/cheats/local" => {
            let f = c.local_path(&rom);
            json!({"cheats": c.read_local(&rom), "file": f.to_string_lossy(), "exists": f.exists()})
        }
        "/api/cheats/search" => match c.index(&rom.system) {
            Ok(files) => json!({
                "candidates": c.candidates(&rom, &files).into_iter()
                    .map(|(f, s, id)| json!({"file": f, "score": s.min(1.0), "by_id": id})).collect::<Vec<_>>(),
                "total": files.len(), "errors": [],
            }),
            Err(e) => err(e),
        },
        "/api/cheats/download" => match c.download(&rom, str_of(data, "file")) {
            Ok(n) => json!({"message": format!("{n} trucos guardados"), "errors": []}),
            Err(e) => err(e),
        },
        "/api/cheats/sethack" => {
            let hack = data.get("hack").and_then(|x| x.as_bool()).unwrap_or(false);
            match c.set_hack(&rom, hack) {
                Ok(()) => json!({"message": if hack { "Marcado como hack" } else { "Marcado como juego original" }, "errors": []}),
                Err(e) => err(e),
            }
        }
        "/api/cheats/add" => match c.add(&rom, str_of(data, "desc"), str_of(data, "code")) {
            Ok(()) => json!({"message": "Truco añadido", "errors": []}),
            Err(e) => err(e),
        },
        "/api/cheats/remove" => {
            let i = data.get("index").and_then(|x| x.as_u64()).unwrap_or(u64::MAX) as usize;
            match c.remove(&rom, i) {
                Ok(()) => json!({"message": "Truco quitado", "errors": []}),
                Err(e) => err(e),
            }
        }
        _ => err("ruta desconocida"),
    }
}
