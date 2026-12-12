//! ROMKit Translator (Rust): abre, edita, valida y guarda proyectos de traducción.
//!
//! La lógica es la de `romkit-core` (con paridad comprobada frente a Base); este
//! archivo solo traduce las órdenes de la interfaz `ui.html`.
//!
//! Uso: `translator [carpeta-del-proyecto] [--smoke-test informe.json]`.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use romkit_core::characters::{inspect_characters, plan_substitutions, CharacterPlan};
use romkit_core::model::{TranslationStatus, TranslationUnit};
use romkit_core::pyunicode as u;
use romkit_core::session::ProjectSession;
use romkit_core::suggestions;
use romkit_core::validation::validate_translation;
use romkit_shell::{App, Outcome, Request};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const TITLE: &str = concat!("ROMKit Translator · v", env!("CARGO_PKG_VERSION"));
const CACHE_LIMIT: usize = 256;

/// Sugerencias ya obtenidas: `(texto, origen, destino)` → propuesta, en orden de llegada.
type SuggestionCache = Arc<Mutex<Vec<((String, String, String), String)>>>;

#[derive(Default)]
struct State {
    session: ProjectSession,
    preview: Option<CharacterPlan>,
    undo: Option<CharacterPlan>,
    cache: SuggestionCache,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut smoke = None;
    let mut project = None;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--smoke-test" {
            match iter.next() {
                Some(path) => smoke = Some(PathBuf::from(path)),
                None => {
                    romkit_shell::attach_console();
                    eprintln!("--smoke-test necesita una ruta para el informe");
                    std::process::exit(2);
                }
            }
        } else {
            project = Some(PathBuf::from(arg));
        }
    }
    let app = App {
        title: TITLE.into(),
        icon_resource: 1,
        size: (1280.0, 800.0),
        min_size: (960.0, 600.0),
        html: romkit_shell::page(include_str!("ui.html")),
        data_folder: "ROMKitTranslator",
        smoke,
    };
    let mut state = State::default();
    let initial = project.map(|p| p.to_string_lossy().into_owned());
    let result = romkit_shell::run(app, move |request| {
        handle(&mut state, request, initial.as_deref())
    });
    if let Err(e) = result {
        romkit_shell::attach_console();
        romkit_shell::error_dialog("ROMKit Translator", &e);
        std::process::exit(1);
    }
}

fn handle(state: &mut State, request: Request<'_>, initial: Option<&str>) -> Outcome {
    let body = &request.body;
    let result = match request.cmd.as_str() {
        "init" => Ok(json!({"title": TITLE, "project": initial})),
        "open" => open(state, &request),
        "update" => update(state, body),
        "save" => save(state),
        "validate" => Ok(validate(state)),
        "charsInspect" => chars_inspect(state),
        "charsPreview" => chars_preview(state, body),
        "charsApply" => chars_apply(state, false),
        "charsUndo" => chars_apply(state, true),
        "suggest" => return suggest(state, &request),
        other => Err(format!("Orden desconocida: {other}")),
    };
    set_title(state, &request);
    result.into()
}

fn set_title(state: &State, request: &Request<'_>) {
    let dirty = state.session.root.is_some() && state.session.dirty();
    request
        .responder
        .set_title(&format!("{TITLE}{}", if dirty { " *" } else { "" }));
}

fn choose_folder(request: &Request<'_>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        rfd::FileDialog::new()
            .set_title("Abrir proyecto de traducción")
            .set_parent(request.window)
            .pick_folder()
    }
    #[cfg(not(windows))]
    {
        let _ = request;
        None
    }
}

fn summary(state: &State) -> Value {
    let (translated, total) = state.session.progress();
    json!({
        "translated": translated,
        "total": total,
        "dirty": state.session.root.is_some() && state.session.dirty(),
        "undo": state.undo.is_some(),
    })
}

fn record(row: usize, unit: &TranslationUnit) -> Value {
    json!({
        "row": row,
        "id": unit.id,
        "source": unit.source,
        "target": unit.target,
        "status": unit.status.as_str(),
        "notes": unit.notes,
        "encoding": unit.encoding,
        "tokens": unit.tokens,
        "validation": validate_translation(unit).to_value(),
    })
}

fn records(state: &State) -> Vec<Value> {
    state
        .session
        .records
        .iter()
        .enumerate()
        .map(|(i, r)| record(i, &r.unit))
        .collect()
}

fn open(state: &mut State, request: &Request<'_>) -> Result<Value, String> {
    let root = match request.body["path"].as_str() {
        Some(path) => PathBuf::from(path),
        None => match choose_folder(request) {
            Some(path) => path,
            None => return Ok(json!({"cancelled": true})),
        },
    };
    // Si falla, la sesión anterior queda intacta (como en Base).
    let mut session = ProjectSession::default();
    session
        .load(&root)
        .map_err(|e| format!("No se pudo abrir el proyecto: {}", e.message))?;
    state.session = session;
    state.preview = None;
    state.undo = None;
    let config = state.session.config.as_ref().unwrap();
    let name = state
        .session
        .root
        .as_deref()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    Ok(json!({
        "label": format!("{name} · {} → {}", config.source_language, config.target_language),
        "records": records(state),
        "summary": summary(state),
    }))
}

fn row_of(state: &State, body: &Value) -> Result<usize, String> {
    body["row"]
        .as_u64()
        .map(|r| r as usize)
        .filter(|&r| r < state.session.records.len())
        .ok_or_else(|| "Entrada no válida".into())
}

fn update(state: &mut State, body: &Value) -> Result<Value, String> {
    let row = row_of(state, body)?;
    let status = TranslationStatus::parse(body["status"].as_str().unwrap_or_default())
        .map_err(|e| e.message)?;
    let target = body["target"].as_str().unwrap_or_default();
    let notes = body["notes"].as_str().unwrap_or_default();
    let unit = state.session.update(row, target, status, notes).clone();
    Ok(json!({"record": record(row, &unit), "summary": summary(state)}))
}

fn save(state: &mut State) -> Result<Value, String> {
    if state.session.root.is_none() {
        return Err("No hay ningún proyecto abierto".into());
    }
    state
        .session
        .save()
        .map_err(|e| format!("No se pudo guardar: {}", e.message))?;
    Ok(json!({"summary": summary(state)}))
}

fn validate(state: &State) -> Value {
    let records = records(state);
    let errors = records
        .iter()
        .filter(|r| r["status"] != "untranslated" && r["validation"]["valid"] == false)
        .count();
    json!({"errors": errors, "records": records})
}

fn units(state: &State) -> Vec<TranslationUnit> {
    state
        .session
        .records
        .iter()
        .map(|r| r.unit.clone())
        .collect()
}

fn chars_inspect(state: &State) -> Result<Value, String> {
    let found = inspect_characters(&units(state));
    Ok(json!({"characters": found.iter().map(|info| {
        let c = info.character;
        let visible = if u::is_combining(c) { format!("◌{c}") } else if u::is_space(c) { "␣".into() } else if u::is_format(c) { "□".into() } else { c.to_string() };
        let compatibility = if !info.unsupported.is_empty() {
            format!("No: {}", info.unsupported.join(", "))
        } else if !info.encodings.is_empty() {
            format!("Compatible: {}", info.encodings.join(", "))
        } else {
            "Sin codec definido".into()
        };
        json!({"character": c.to_string(), "visible": visible, "code": format!("U+{:04X}", c as u32),
               "occurrences": info.occurrences, "entries": info.entries, "compatibility": compatibility})
    }).collect::<Vec<_>>()}))
}

fn chars_preview(state: &mut State, body: &Value) -> Result<Value, String> {
    state.preview = None;
    let mut mapping = Vec::new();
    for pair in body["mapping"].as_array().into_iter().flatten() {
        let source = pair[0].as_str().unwrap_or_default();
        let mut chars = source.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err(
                "Cada origen debe ser un único carácter y su sustitución debe ser texto".into(),
            );
        };
        mapping.push((
            c,
            pair[1]
                .as_str()
                .ok_or("Cada origen debe ser un único carácter y su sustitución debe ser texto")?
                .to_owned(),
        ));
    }
    let plan = plan_substitutions(&units(state), &mapping).map_err(|e| e.message)?;
    let value = json!({
        "changes": plan.changes.len(),
        "occurrences": plan.occurrences,
        "invalid": plan.invalid_entries,
        "sample": plan.changes.iter().take(10).map(|c| json!([c.before.id, c.before.target, c.after.target])).collect::<Vec<_>>(),
    });
    state.preview = Some(plan);
    Ok(value)
}

fn chars_apply(state: &mut State, undo: bool) -> Result<Value, String> {
    let plan = if undo {
        state.undo.clone()
    } else {
        state.preview.take()
    };
    let Some(plan) = plan else {
        return Err(if undo {
            "No hay ninguna sustitución que deshacer"
        } else {
            "Pulsa Previsualizar antes de aplicar"
        }
        .into());
    };
    state
        .session
        .apply_character_plan(&plan, undo)
        .map_err(|e| e.message)?;
    let message = if undo {
        state.undo = None;
        "Sustitución deshecha. Se han restaurado los textos y sus estados anteriores.".to_owned()
    } else {
        let message = format!(
            "{} traducciones modificadas · {} sustituciones. Guarda para conservar los cambios.",
            plan.changes.len(),
            plan.occurrences
        );
        state.undo = Some(plan);
        message
    };
    Ok(json!({"message": message, "records": records(state), "summary": summary(state)}))
}

/// Consulta MyMemory en otro hilo; la interfaz descarta respuestas de otra entrada.
fn suggest(state: &State, request: &Request<'_>) -> Outcome {
    let row = match row_of(state, &request.body) {
        Ok(row) => row,
        Err(e) => return Outcome::Reply(json!({"error": e})),
    };
    let Some(config) = &state.session.config else {
        return Outcome::Reply(json!({"error": "No hay ningún proyecto abierto"}));
    };
    let unit = state.session.records[row].unit.clone();
    let key = (
        unit.source.clone(),
        config.source_language.clone(),
        config.target_language.clone(),
    );
    let cache = Arc::clone(&state.cache);
    let responder = request.responder.clone();
    std::thread::spawn(move || {
        let cached = cache
            .lock()
            .unwrap()
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone());
        let result = cached.map(Ok).unwrap_or_else(|| {
            let fetched = suggestions::fetch(&key.0, &key.1, &key.2);
            if let Ok(text) = &fetched {
                let mut cache = cache.lock().unwrap();
                if cache.len() >= CACHE_LIMIT {
                    cache.remove(0);
                }
                cache.push((key.clone(), text.clone()));
            }
            fetched
        });
        responder.reply(match result {
            Ok(text) => {
                let mut proposal = unit.clone();
                proposal.target = text.clone();
                let issues: Vec<String> = validate_translation(&proposal)
                    .issues
                    .into_iter()
                    .map(|i| i.message)
                    .collect();
                json!({"row": row, "text": text, "issues": issues})
            }
            Err(e) => json!({"row": row, "error": e}),
        });
    });
    Outcome::Pending
}
