//! Órdenes de la interfaz (`ui.html`) sobre la ventana común `romkit-shell`.

use std::path::PathBuf;

use romkit_shell::{App, Outcome};
use serde_json::{json, Value};
use tao::window::Window;

pub fn run(smoke: Option<PathBuf>) -> Result<(), String> {
    let app = App {
        title: "Retro M3U Organizer".into(),
        icon_resource: 1,
        size: (820.0, 640.0),
        min_size: (600.0, 460.0),
        html: include_str!("ui.html").into(),
        data_folder: "RetroM3UOrganizer",
        smoke,
    };
    romkit_shell::run(app, |request| {
        let mut body = request.body;
        body["cmd"] = json!(request.cmd);
        let (_, reply) = handle(request.window, &body.to_string());
        Outcome::Reply(reply)
    })
}

/// Atiende una orden de la página: `{"id": n, "cmd": "...", ...}`.
fn handle(window: &Window, body: &str) -> (u64, Value) {
    let request: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let id = request["id"].as_u64().unwrap_or(0);
    let result = match request["cmd"].as_str().unwrap_or_default() {
        "pickFolder" => pick_folder(window),
        "scan" => scan(request["dir"].as_str().unwrap_or_default()),
        "generateAuto" => generate_auto(&request),
        "addFiles" => add_files(window),
        "generateManual" => generate_manual(window, &request),
        other => Err(format!("Orden desconocida: {other}")),
    };
    (id, result.unwrap_or_else(|e| json!({"error": e})))
}

fn pick_folder(window: &Window) -> Result<Value, String> {
    let Some(dir) = rfd::FileDialog::new()
        .set_title("Seleccionar la carpeta de ROMs")
        .set_parent(window)
        .pick_folder()
    else {
        return Ok(json!({"cancelled": true}));
    };
    scan(&dir.to_string_lossy())
}

fn scan(dir: &str) -> Result<Value, String> {
    if dir.is_empty() {
        return Err("Debe seleccionar un directorio de ROMs primero.".into());
    }
    let found = m3u_organizer::scan(&PathBuf::from(dir))
        .map_err(|e| format!("No se pudo leer {dir}: {e}"))?;
    let mut value = crate::scan_json(&found);
    value["dir"] = json!(dir);
    Ok(value)
}

/// Vuelve a escanear y genera solo los juegos pedidos, por nombre (no por posición).
fn generate_auto(request: &Value) -> Result<Value, String> {
    let dir = request["dir"].as_str().unwrap_or_default();
    let wanted: Vec<&str> = request["games"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if wanted.is_empty() {
        return Err("Debe seleccionar al menos un juego del listado.".into());
    }
    let root = PathBuf::from(dir);
    let found = m3u_organizer::scan(&root).map_err(|e| format!("No se pudo leer {dir}: {e}"))?;
    let mut results = Vec::new();
    for name in wanted {
        let outcome = match found.games.iter().find(|g| g.name == name) {
            None => Err("El juego ya no está en la carpeta.".to_owned()),
            Some(game) if !game.conflicts.is_empty() => Err(game.conflicts.join("; ")),
            Some(game) => {
                let discs: Vec<PathBuf> = game.discs.values().map(|f| root.join(f)).collect();
                m3u_organizer::generate(&game.name, &root, &discs)
            }
        };
        results.push(outcome_json(name, outcome));
    }
    let mut value = scan(dir)?;
    value["results"] = json!(results);
    Ok(value)
}

fn add_files(window: &Window) -> Result<Value, String> {
    let extensions: Vec<&str> = m3u_organizer::VALID_EXTENSIONS
        .iter()
        .map(|e| &e[1..])
        .collect();
    let files = rfd::FileDialog::new()
        .set_title("Seleccionar archivos de disco (en orden)")
        .add_filter("Archivos de disco", &extensions)
        .add_filter("Todos los archivos", &["*"])
        .set_parent(window)
        .pick_files()
        .unwrap_or_default();
    Ok(json!({"files": files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>()}))
}

fn generate_manual(window: &Window, request: &Value) -> Result<Value, String> {
    let name = request["name"].as_str().unwrap_or_default();
    let files: Vec<PathBuf> = request["files"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    if files.is_empty() {
        return Err("No ha seleccionado ningún archivo de disco.".into());
    }
    m3u_organizer::validate_game_name(name)?;
    let Some(output) = rfd::FileDialog::new()
        .set_title("Seleccionar carpeta de destino (donde se guardará el M3U)")
        .set_parent(window)
        .pick_folder()
    else {
        return Ok(json!({"cancelled": true}));
    };
    Ok(json!({"results": [outcome_json(name, m3u_organizer::generate(name, &output, &files))]}))
}

fn outcome_json(name: &str, outcome: Result<m3u_organizer::Generated, String>) -> Value {
    match outcome {
        Ok(done) => {
            json!({"game": name, "ok": true, "playlist": done.playlist.to_string_lossy(), "moved": done.moved})
        }
        Err(e) => json!({"game": name, "ok": false, "error": e}),
    }
}
