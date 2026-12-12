//! ROMKit Studio (Rust): abre una ROM/ISO PSP, extrae sus archivos, busca textos y
//! exporta un proyecto para Translator, extrae y reinserta imágenes y crea parches BPS.
//!
//! Toda la lógica es la de `romkit-core` (con paridad comprobada frente a Base); este
//! archivo traduce las órdenes de `ui.html` y ejecuta las tareas largas en un hilo,
//! con progreso y cancelación (al cerrar la ventana durante una tarea).
//!
//! Uso: `studio [--smoke-test informe.json]`.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use romkit_core::delta::create_bps;
use romkit_core::images::export_images;
use romkit_core::model::{InputImage, ResourceEntry, TextCandidate};
use romkit_core::rebuild::rebuild_images;
use romkit_core::selection::select_compatible;
use romkit_core::workspace::Workspace;
use romkit_core::{studio, Error};
use romkit_shell::{App, Outcome, Request};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TITLE: &str = concat!("ROMKit Studio · v", env!("CARGO_PKG_VERSION"));
const PLATFORMS: [(&str, &str); 1] = [("psp", "PlayStation Portable")];

/// Una eliminación de la lista que se puede restaurar: lista previa, marcas previas y filas quitadas.
type Removal = (Vec<TextCandidate>, BTreeSet<usize>, BTreeSet<usize>);

#[derive(Default)]
struct State {
    /// Imagen inspeccionada que espera plataforma y carpeta de trabajo.
    inspected: Option<InputImage>,
    image: Option<InputImage>,
    workspace: Option<PathBuf>,
    resources: Vec<ResourceEntry>,
    candidates: Vec<TextCandidate>,
    checked: BTreeSet<usize>,
    removals: Vec<Removal>,
    busy: bool,
}

type Shared = Arc<Mutex<State>>;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut smoke = None;
    while let Some(arg) = args.next() {
        if arg == "--smoke-test" {
            match args.next() {
                Some(path) => smoke = Some(PathBuf::from(path)),
                None => {
                    romkit_shell::attach_console();
                    eprintln!("--smoke-test necesita una ruta para el informe");
                    std::process::exit(2);
                }
            }
        }
    }
    let app = App {
        title: TITLE.into(),
        icon_resource: 1,
        size: (1120.0, 740.0),
        min_size: (960.0, 620.0),
        html: romkit_shell::page(include_str!("ui.html")),
        data_folder: "ROMKitStudio",
        smoke,
    };
    let state: Shared = Arc::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = romkit_shell::run(app, move |request| handle(&state, &cancel, request));
    if let Err(e) = result {
        romkit_shell::attach_console();
        romkit_shell::error_dialog("ROMKit Studio", &e);
        std::process::exit(1);
    }
}

fn handle(state: &Shared, cancel: &Arc<AtomicBool>, request: Request<'_>) -> Outcome {
    let body = &request.body;
    let rows = || -> Vec<usize> {
        body["rows"]
            .as_array()
            .map(|r| {
                r.iter()
                    .filter_map(Value::as_u64)
                    .map(|r| r as usize)
                    .collect()
            })
            .unwrap_or_default()
    };
    match request.cmd.as_str() {
        "init" => Outcome::Reply(json!({"title": TITLE})),
        "chooseImage" => Outcome::Reply(json!({"path": choose_image(&request)})),
        "inspect" => inspect(state, cancel, &request),
        "chooseWorkspace" => {
            let start = state
                .lock()
                .unwrap()
                .inspected
                .as_ref()
                .and_then(|i| plain(&i.path).parent().map(Path::to_path_buf));
            Outcome::Reply(
                json!({"path": pick_folder(&request, "Seleccionar carpeta de trabajo", start.as_deref())}),
            )
        }
        "prepare" => prepare(state, cancel, &request),
        "closeImage" => {
            let mut s = state.lock().unwrap();
            if !s.busy {
                *s = State::default();
            }
            Outcome::Reply(view(&s))
        }
        "extract" => extract(state, cancel, &request),
        "analyze" => analyze(state, cancel, &request),
        "check" => edit_checks(state, |s| {
            let row = body["row"].as_u64().unwrap_or(u64::MAX) as usize;
            if row < s.candidates.len() {
                if body["value"].as_bool() == Some(true) {
                    s.checked.insert(row);
                } else {
                    s.checked.remove(&row);
                }
            }
        }),
        "mark" => edit_checks(state, |s| {
            s.checked = select_compatible(&s.candidates, Some(&valid(&rows(), s)), &s.checked)
        }),
        "unmark" => edit_checks(state, |s| {
            for row in rows() {
                s.checked.remove(&row);
            }
        }),
        "toggle" => edit_checks(state, |s| {
            let rows = valid(&rows(), s);
            if !rows.is_empty() && rows.iter().all(|r| s.checked.contains(r)) {
                for row in rows {
                    s.checked.remove(&row);
                }
            } else {
                s.checked = select_compatible(&s.candidates, Some(&rows), &s.checked);
            }
        }),
        "clearMarks" => edit_checks(state, |s| s.checked.clear()),
        "remove" => {
            let mut s = state.lock().unwrap();
            remove_rows(&mut s, &rows());
            Outcome::Reply(table(&s))
        }
        "restore" => {
            let mut s = state.lock().unwrap();
            restore_removal(&mut s);
            Outcome::Reply(table(&s))
        }
        "table" => Outcome::Reply(table(&state.lock().unwrap())),
        "chooseProject" => {
            let start = state.lock().unwrap().workspace.clone();
            Outcome::Reply(
                json!({"path": pick_folder(&request, "Crear proyecto de traducción en esta carpeta", start.as_deref())}),
            )
        }
        "exportProject" => export_project(state, cancel, &request),
        "exportImages" => export_images_task(state, cancel, &request),
        "importImages" => import_images(state, cancel, &request),
        "createDelta" => create_delta(state, cancel, &request),
        "cancel" => {
            cancel.store(true, Ordering::SeqCst);
            Outcome::Reply(json!({"busy": state.lock().unwrap().busy}))
        }
        other => Outcome::Reply(json!({"error": format!("Orden desconocida: {other}")})),
    }
}

fn valid(rows: &[usize], state: &State) -> Vec<usize> {
    rows.iter()
        .copied()
        .filter(|&r| r < state.candidates.len())
        .collect()
}

fn edit_checks(state: &Shared, change: impl FnOnce(&mut State)) -> Outcome {
    let mut s = state.lock().unwrap();
    if !s.busy {
        change(&mut s);
    }
    Outcome::Reply(json!({"checked": s.checked, "restorable": !s.removals.is_empty()}))
}

/// `CandidateTableModel.remove_rows`: solo quita filas de la lista (hasta 10 deshacer).
fn remove_rows(state: &mut State, rows: &[usize]) {
    let removed: BTreeSet<usize> = valid(rows, state).into_iter().collect();
    if removed.is_empty() || state.busy {
        return;
    }
    let previous = std::mem::take(&mut state.candidates);
    let mut checked = BTreeSet::new();
    for (old, candidate) in previous.iter().enumerate() {
        if !removed.contains(&old) {
            if state.checked.contains(&old) {
                checked.insert(state.candidates.len());
            }
            state.candidates.push(candidate.clone());
        }
    }
    state.removals.push((
        previous,
        std::mem::replace(&mut state.checked, checked),
        removed,
    ));
    if state.removals.len() > 10 {
        state.removals.remove(0);
    }
}

/// `CandidateTableModel.restore_removal`
fn restore_removal(state: &mut State) {
    if state.busy {
        return;
    }
    let Some((candidates, previous_checks, removed)) = state.removals.pop() else {
        return;
    };
    let (mut checked, mut surviving) = (BTreeSet::new(), 0);
    for old in 0..candidates.len() {
        if removed.contains(&old) {
            if previous_checks.contains(&old) {
                checked.insert(old);
            }
        } else {
            if state.checked.contains(&surviving) {
                checked.insert(old);
            }
            surviving += 1;
        }
    }
    state.candidates = candidates;
    state.checked = checked;
}

/// Ruta para mostrar, sin el prefijo `\\?\` de las rutas canónicas de Windows.
fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }
}

fn plain(path: &Path) -> PathBuf {
    PathBuf::from(shown(path))
}

fn candidate_row(candidate: &TextCandidate) -> Value {
    json!([
        candidate.text,
        candidate.logical_path,
        candidate.encoding,
        candidate.confidence,
        candidate.offset,
        candidate.length_bytes,
        candidate.evidence.join("\n")
    ])
}

fn table(state: &State) -> Value {
    json!({
        "candidates": state.candidates.iter().map(candidate_row).collect::<Vec<_>>(),
        "checked": state.checked,
        "restorable": !state.removals.is_empty(),
    })
}

/// Lo que la interfaz necesita para habilitar acciones y mostrar la imagen.
fn view(state: &State) -> Value {
    let image = state.image.as_ref().map(|image| {
        let platform = image
            .selected_platform
            .clone()
            .or_else(|| image.detected_platform.clone());
        json!({
            "name": image.path.file_name().unwrap_or_default().to_string_lossy(),
            "path": shown(&image.path),
            "size": image.size_bytes,
            "sha256": image.sha256,
            "platform": platform.unwrap_or_else(|| "Sin seleccionar".into()),
        })
    });
    json!({"image": image, "workspace": state.workspace.is_some(), "resources": state.resources.len(), "busy": state.busy})
}

// ---- Diálogos nativos

/// Ruta indicada en la orden; si falta, la acción pregunta con un diálogo nativo. Permite
/// automatizar la ventana (pruebas) sin cambiar lo que ve la persona.
fn given(request: &Request<'_>, key: &str) -> Option<PathBuf> {
    request.body[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

#[cfg(windows)]
fn dialog(request: &Request<'_>, title: &str, start: Option<&Path>) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .set_parent(request.window);
    if let Some(start) = start.filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(start);
    }
    dialog
}

fn choose_image(request: &Request<'_>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        dialog(request, "Abrir ROM/ISO", None)
            .add_filter("Imágenes", &["iso", "rom", "bin", "img", "cso"])
            .add_filter("Todos los archivos", &["*"])
            .pick_file()
    }
    #[cfg(not(windows))]
    {
        let _ = request;
        None
    }
}

fn pick_folder(request: &Request<'_>, title: &str, start: Option<&Path>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        dialog(request, title, start).pick_folder()
    }
    #[cfg(not(windows))]
    {
        let _ = (request, title, start);
        None
    }
}

fn pick_file(
    request: &Request<'_>,
    title: &str,
    start: Option<&Path>,
    filter: (&str, &[&str]),
) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        dialog(request, title, start)
            .add_filter(filter.0, filter.1)
            .add_filter("Todos los archivos", &["*"])
            .pick_file()
    }
    #[cfg(not(windows))]
    {
        let _ = (request, title, start, filter);
        None
    }
}

/// Diálogo «Guardar como»; los destinos existentes se rechazan después (nunca se sobrescribe).
fn save_file(
    request: &Request<'_>,
    title: &str,
    suggested: &Path,
    filter: (&str, &[&str]),
) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut dialog = dialog(request, title, suggested.parent()).add_filter(filter.0, filter.1);
        if let Some(name) = suggested.file_name() {
            dialog = dialog.set_file_name(name.to_string_lossy());
        }
        dialog.save_file()
    }
    #[cfg(not(windows))]
    {
        let _ = (request, title, suggested, filter);
        None
    }
}

// ---- Tareas en segundo plano

/// Ejecuta `work` en otro hilo con progreso (como mucho cada 50 ms) y cancelación. La
/// respuesta es `{"value": …}`, `{"error": …}` o `{"cancelled": true}`.
fn spawn<F>(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>, work: F) -> Outcome
where
    F: FnOnce(&Shared, romkit_core::Progress) -> Result<Value, Error> + Send + 'static,
{
    {
        let mut s = state.lock().unwrap();
        if s.busy {
            return Outcome::Reply(json!({"error": "Ya hay una operación en curso"}));
        }
        s.busy = true;
    }
    cancel.store(false, Ordering::SeqCst);
    let (state, cancel, responder) = (
        Arc::clone(state),
        Arc::clone(cancel),
        request.responder.clone(),
    );
    std::thread::spawn(move || {
        let mut last = Instant::now() - Duration::from_secs(1);
        let mut progress = |completed: u64, total: u64, message: &str| -> Result<(), Error> {
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::cancelled());
            }
            if last.elapsed() >= Duration::from_millis(50) || completed >= total {
                last = Instant::now();
                responder.event(
                    "progress",
                    json!({"completed": completed, "total": total, "message": message}),
                );
            }
            Ok(())
        };
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&state, &mut progress)));
        let reply = match outcome {
            Ok(Ok(value)) => json!({"value": value}),
            Ok(Err(e)) if e.is_cancelled() => json!({"cancelled": true}),
            Ok(Err(e)) => json!({"error": e.message}),
            Err(_) => json!({"error": "Error interno inesperado"}),
        };
        let view = {
            let mut s = state.lock().unwrap();
            s.busy = false;
            view(&s)
        };
        responder.reply(json!({"result": reply, "view": view}));
    });
    Outcome::Pending
}

fn inspect(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let Some(path) = request.body["path"].as_str().map(PathBuf::from) else {
        return Outcome::Reply(json!({"error": "Falta la imagen"}));
    };
    spawn(state, cancel, request, move |state, progress| {
        progress(0, 1, "Comprobando imagen")?;
        let image = romkit_core::image::inspect(&path)?;
        let detected = image.detected_platform.clone();
        state.lock().unwrap().inspected = Some(image);
        let platforms: Vec<Value> = PLATFORMS
            .iter()
            .map(|(id, name)| json!({"id": id, "name": name}))
            .collect();
        Ok(json!({"detected": detected, "platforms": platforms}))
    })
}

fn prepare(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let (Some(platform), Some(directory)) = (
        request.body["platform"].as_str(),
        request.body["workspace"].as_str(),
    ) else {
        return Outcome::Reply(json!({"error": "Faltan la plataforma o la carpeta de trabajo"}));
    };
    let Some(mut image) = state.lock().unwrap().inspected.clone() else {
        return Outcome::Reply(json!({"error": "No hay ninguna imagen inspeccionada"}));
    };
    if !PLATFORMS.iter().any(|(id, _)| *id == platform) {
        return Outcome::Reply(json!({"error": format!("Plataforma no disponible: {platform}")}));
    }
    image.selected_platform = Some(platform.to_owned());
    let directory = PathBuf::from(directory);
    spawn(state, cancel, request, move |state, progress| {
        let workspace = Workspace::new(&directory)?;
        let resources = studio::prepare_workspace(&image, &workspace, progress)?;
        let message = format!(
            "Imagen abierta · {} · {}",
            image.path.file_name().unwrap_or_default().to_string_lossy(),
            image.sha256
        );
        let mut s = state.lock().unwrap();
        *s = State {
            image: Some(image),
            workspace: Some(directory),
            resources,
            busy: true,
            ..State::default()
        };
        Ok(json!({"message": message}))
    })
}

fn current(state: &Shared) -> Result<(InputImage, PathBuf, Vec<ResourceEntry>), Value> {
    let s = state.lock().unwrap();
    match (&s.image, &s.workspace) {
        (Some(image), Some(workspace)) => {
            Ok((image.clone(), workspace.clone(), s.resources.clone()))
        }
        _ => Err(json!({"error": "No hay ninguna imagen abierta"})),
    }
}

fn extract(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let (image, directory, _) = match current(state) {
        Ok(v) => v,
        Err(e) => return Outcome::Reply(e),
    };
    spawn(state, cancel, request, move |state, progress| {
        let resources = studio::extract_with(&image, &Workspace::new(&directory)?, progress)?;
        let message = format!("{} archivos extraídos", resources.len());
        state.lock().unwrap().resources = resources;
        Ok(json!({"message": message}))
    })
}

fn analyze(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let (_, directory, resources) = match current(state) {
        Ok(v) => v,
        Err(e) => return Outcome::Reply(e),
    };
    spawn(state, cancel, request, move |state, progress| {
        let (analyzed, candidates) =
            studio::analyze_with(&resources, &Workspace::new(&directory)?, progress)?;
        let message = format!("{} candidatos encontrados", candidates.len());
        let mut s = state.lock().unwrap();
        s.resources = analyzed;
        s.candidates = candidates;
        s.checked.clear();
        s.removals.clear();
        Ok(json!({"message": message}))
    })
}

fn export_project(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let body = &request.body;
    let (Some(destination), Some(source), Some(target)) = (
        body["destination"].as_str(),
        body["source"].as_str(),
        body["target"].as_str(),
    ) else {
        return Outcome::Reply(json!({"error": "Faltan la carpeta o los idiomas"}));
    };
    let (image, directory, _) = match current(state) {
        Ok(v) => v,
        Err(e) => return Outcome::Reply(e),
    };
    let selected: Vec<TextCandidate> = {
        let s = state.lock().unwrap();
        s.checked.iter().map(|&r| s.candidates[r].clone()).collect()
    };
    let (destination, source, target) = (
        PathBuf::from(destination),
        source.to_owned(),
        target.to_owned(),
    );
    spawn(state, cancel, request, move |_, progress| {
        progress(0, 1, "Creando proyecto de traducción")?;
        let units = studio::export(
            &destination,
            &image,
            &selected,
            &source,
            &target,
            &Workspace::new(&directory)?,
        )?;
        let root = std::path::absolute(&destination)?;
        Ok(
            json!({"message": format!("Proyecto creado · {} · {} unidades", shown(&root), units.len())}),
        )
    })
}

fn export_images_task(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let (_, directory, resources) = match current(state) {
        Ok(v) => v,
        Err(e) => return Outcome::Reply(e),
    };
    let Some(destination) = given(request, "destination")
        .or_else(|| pick_folder(request, "Guardar imágenes extraídas", Some(&directory)))
    else {
        return Outcome::Reply(json!({"result": null}));
    };
    let logical: Vec<String> = resources.into_iter().map(|r| r.logical_path).collect();
    spawn(state, cancel, request, move |_, progress| {
        let result = export_images(
            &logical,
            &Workspace::new(&directory)?,
            &destination,
            progress,
        )?;
        Ok(json!({
            "count": result.count, "path": shown(&result.path), "containers": result.containers,
            "duplicates": result.duplicates, "warnings": result.warnings,
            "manifest": shown(&result.path.join("imagenes.json")),
        }))
    })
}

fn import_images(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let (image, directory, _) = match current(state) {
        Ok(v) => v,
        Err(e) => return Outcome::Reply(e),
    };
    let Some(project) = given(request, "project").or_else(|| {
        pick_folder(
            request,
            "Abrir imágenes editadas (carpeta con imagenes.json)",
            Some(&directory),
        )
    }) else {
        return Outcome::Reply(json!({"result": null}));
    };
    let stem = image.path.file_stem().unwrap_or_default().to_string_lossy();
    let suggested = plain(&image.path).with_file_name(format!("{stem}-imagenes.iso"));
    let Some(destination) = given(request, "destination").or_else(|| {
        save_file(
            request,
            "Guardar ISO con imágenes con un nombre nuevo",
            &suggested,
            ("Imagen PSP", &["iso"]),
        )
    }) else {
        return Outcome::Reply(json!({"result": null}));
    };
    spawn(state, cancel, request, move |_, progress| {
        let result = rebuild_images(
            &project,
            &Workspace::new(&directory)?,
            &image,
            &destination,
            progress,
        )?;
        Ok(
            json!({"path": shown(&result.path), "images": result.images, "resources": result.resources}),
        )
    })
}

fn create_delta(state: &Shared, cancel: &Arc<AtomicBool>, request: &Request<'_>) -> Outcome {
    let image = match state.lock().unwrap().image.clone() {
        Some(image) => image,
        None => return Outcome::Reply(json!({"error": "No hay ninguna imagen abierta"})),
    };
    let Some(target) = given(request, "target").or_else(|| {
        pick_file(
            request,
            "Elegir la ISO de destino para el parche",
            plain(&image.path).parent(),
            ("Imagen", &["iso"]),
        )
    }) else {
        return Outcome::Reply(json!({"result": null}));
    };
    let Some(destination) = given(request, "destination").or_else(|| {
        save_file(
            request,
            "Guardar parche BPS",
            &target.with_extension("bps"),
            ("Parche BPS", &["bps"]),
        )
    }) else {
        return Outcome::Reply(json!({"result": null}));
    };
    spawn(state, cancel, request, move |_, progress| {
        let result = create_bps(
            &image.path,
            &target,
            &destination,
            Some(&image.sha256),
            progress,
        )?;
        Ok(json!({"path": shown(&result.path), "size": result.size,
                  "source_sha256": result.source_sha256, "target_sha256": result.target_sha256}))
    })
}
