//! ROMKit Scraper (Rust): busca carátulas en Libretro o SteamGridDB, las elige o las
//! descarga en bloque y las guarda para Cannoli, EmulationStation / RetroPie o ES-DE.
//! También migra las carátulas guardadas de un frontend a otro.
//!
//! La lógica es la de la biblioteca `romkit_scraper` (con paridad comprobada frente a
//! Base); este archivo replica el flujo de la ventana Tk de Base y ejecuta las tareas
//! en un hilo, con estado, progreso y cancelación.
//!
//! Uso: `scraper [--smoke-test informe.json] [--fixtures mapa.json]`. `--fixtures`
//! sustituye la red por archivos locales (`{"url": "ruta" | código HTTP}`) para probar
//! la ventana sin enviar peticiones.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use base64::Engine;
use romkit_core::json::Ordered;
use romkit_scraper::config::ConfigStore;
use romkit_scraper::export::{Export, EXTENSIONS, FRONTENDS, SYSTEMS};
use romkit_scraper::matching::{
    automatic, automatic_steamgriddb, index_candidates, indexed_candidates, normalized, search,
};
use romkit_scraper::migrate::{migrate_covers, MAX_ENTRIES, MAX_IMAGE};
use romkit_scraper::sources::{format_g, libretro, steamgriddb, FetchError};
use romkit_scraper::{pypath, Candidate};
use romkit_shell::{App, Outcome, Request, Responder};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Versión visible como en Base («0.32»): mayor y menor.
const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);
const TITLE: &str = concat!(
    "ROMKit Scraper · v",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);
const SOURCES: [&str; 2] = ["Libretro", "SteamGridDB"];
const REGIONS: [&str; 5] = ["Europe", "USA", "Japan", "World", "Sin preferencia"];
const PREFERENCES: [&str; 9] = [
    "frontend",
    "platform",
    "tag",
    "roms",
    "output",
    "source",
    "region",
    "analysis_source",
    "platform_filter",
];
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

type Fetcher = Arc<dyn Fn(&str, &[(&str, &str)]) -> Result<Vec<u8>, FetchError> + Send + Sync>;
type Index = HashMap<String, Vec<usize>>;
type Shared = Arc<Mutex<State>>;

/// Consola visible («Nintendo Game Boy Advance») → etiqueta (`GBA`).
fn platform_names() -> Vec<(String, &'static str)> {
    SYSTEMS
        .iter()
        .map(|(tag, name, _)| (name.replace(" - ", " "), *tag))
        .collect()
}

fn platform_tag(name: &str) -> &'static str {
    platform_names()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, t)| t)
        .unwrap_or("GBA")
}

fn system_of(tag: &str) -> (&'static str, &'static str) {
    SYSTEMS
        .iter()
        .find(|(t, _, _)| *t == tag)
        .map(|(_, name, folder)| (*name, *folder))
        .unwrap_or(("", ""))
}

struct State {
    prefs: HashMap<&'static str, String>,
    api_key: String,
    store: ConfigStore,
    files: Vec<PathBuf>,
    states: Vec<String>,
    export: Option<Arc<Export>>,
    catalog: Arc<Vec<Candidate>>,
    catalog_index: Arc<Index>,
    catalogs: HashMap<String, (Arc<Vec<Candidate>>, Arc<Index>)>,
    suggestions: HashMap<usize, Vec<Candidate>>,
    base_states: HashMap<usize, String>,
    /// Selecciones pendientes, en el orden en que se eligieron (`dict` de Base).
    pending: Vec<(usize, Candidate)>,
    analyzed: usize,
    library_system: Option<String>,
    active_source: String,
    selected: Option<usize>,
    results: Vec<Candidate>,
    result_index: Option<usize>,
    busy: bool,
    analysis_running: bool,
    migration_running: bool,
}

impl State {
    fn pref(&self, name: &str) -> String {
        self.prefs.get(name).cloned().unwrap_or_default()
    }

    fn current_system(&self) -> &'static str {
        system_of(platform_tag(&self.pref("platform"))).0
    }

    /// `selected_rom()`: nada si la biblioteca analizada es de otra consola.
    fn selected_rom(&self) -> Option<usize> {
        if self
            .library_system
            .as_deref()
            .is_some_and(|s| s != self.current_system())
        {
            return None;
        }
        self.selected.filter(|i| *i < self.files.len())
    }

    fn pending_of(&self, rom: usize) -> Option<&Candidate> {
        self.pending.iter().find(|(r, _)| *r == rom).map(|(_, c)| c)
    }

    fn remove_pending(&mut self, rom: usize) {
        self.pending.retain(|(r, _)| *r != rom);
    }

    fn set_pending(&mut self, rom: usize, candidate: Candidate) {
        match self.pending.iter_mut().find(|(r, _)| *r == rom) {
            Some(slot) => slot.1 = candidate,
            None => self.pending.push((rom, candidate)),
        }
    }

    fn existing(&self, rom: usize) -> Option<PathBuf> {
        self.export
            .as_ref()
            .and_then(|e| e.existing(&self.files[rom]).ok().flatten())
    }

    fn summary(&self) -> Value {
        json!({
            "text": format!("{} juegos · {} analizados\n{} carátulas pendientes de guardar", self.files.len(), self.analyzed, self.pending.len()),
            "pending": self.pending.len(),
        })
    }

    fn set_catalog(&mut self, system: &str, candidates: Arc<Vec<Candidate>>, index: Arc<Index>) {
        self.catalogs.insert(
            system.to_owned(),
            (Arc::clone(&candidates), Arc::clone(&index)),
        );
        if self.library_system.as_deref().is_none_or(|s| s == system) {
            self.catalog = candidates;
            self.catalog_index = index;
        }
    }

    /// `show_results()`.
    fn show_results(&mut self, rom: Option<usize>, found: &[Candidate]) -> Value {
        let mut first = Vec::new();
        if let Some(chosen) = rom.and_then(|r| self.pending_of(r)) {
            first.push(chosen.clone());
        }
        if let Some(existing) = rom.and_then(|r| self.existing(r)) {
            let stem = pypath::stem(&pypath::file_name(&self.files[rom.unwrap()])).to_owned();
            first.push(Candidate::new(
                &stem,
                &pypath::display(&existing),
                "Imagen guardada",
            ));
        }
        let mut seen = HashSet::new();
        self.results = first
            .into_iter()
            .chain(found.iter().cloned())
            .filter(|c| seen.insert(c.url.clone()))
            .collect();
        self.result_index = if self.results.is_empty() {
            None
        } else {
            Some(0)
        };
        let details = match self.results.first() {
            Some(c) => format!("{}\n{}", c.name, c.source),
            None => "Sin resultados. Prueba otro nombre o fuente.".into(),
        };
        self.results_view(details, true)
    }

    fn results_view(&self, details: String, reset: bool) -> Value {
        let chosen = self.selected_rom().and_then(|r| self.pending_of(r));
        let items: Vec<Value> = self
            .results
            .iter()
            .map(|c| json!({"name": c.name, "source": c.source, "saved": c.source == "Imagen guardada", "picked": Some(c) == chosen}))
            .collect();
        json!({"items": items, "index": self.result_index, "details": details, "reset": reset})
    }

    /// `select_rom()`: resultados del juego seleccionado (calculados si aún no hay).
    fn select_rom(&mut self) -> Option<Value> {
        let rom = self.selected_rom()?;
        let stem = pypath::stem(&pypath::file_name(&self.files[rom])).to_owned();
        let found = match self.suggestions.get(&rom).filter(|f| !f.is_empty()) {
            Some(found) => found.clone(),
            None => {
                let pool = if self.catalog_index.is_empty() {
                    self.catalog.as_ref().clone()
                } else {
                    indexed_candidates(&stem, &self.catalog_index, &self.catalog)
                };
                let found = match automatic(&stem, &pool, &self.pref("region")) {
                    Some(m) => vec![m.clone()],
                    None => search(&stem, &self.catalog).into_iter().take(10).collect(),
                };
                self.suggestions.insert(rom, found.clone());
                found
            }
        };
        Some(json!({"query": stem, "results": self.show_results(Some(rom), &found)}))
    }
}

/// Caché de imágenes descargadas (120 entradas o 48 MiB) sin peticiones duplicadas.
#[derive(Default)]
struct Images {
    inner: Mutex<ImageCache>,
}

#[derive(Default)]
struct ImageCache {
    data: HashMap<String, Arc<Vec<u8>>>,
    order: VecDeque<String>,
    size: usize,
    inflight: HashMap<String, Arc<Slot>>,
}

type Slot = (Mutex<Option<Result<Arc<Vec<u8>>, String>>>, Condvar);

impl Images {
    fn get(&self, candidate: &Candidate, fetcher: &Fetcher) -> Result<Arc<Vec<u8>>, String> {
        if candidate.source == "Imagen guardada" || candidate.source == "Imagen local" {
            return read_limited(Path::new(&candidate.url)).map(Arc::new);
        }
        let (slot, owner) = {
            let mut cache = self.inner.lock().unwrap();
            if let Some(data) = cache.data.get(&candidate.url).cloned() {
                cache.order.retain(|u| u != &candidate.url);
                cache.order.push_back(candidate.url.clone());
                return Ok(data);
            }
            match cache.inflight.get(&candidate.url) {
                Some(slot) => (Arc::clone(slot), false),
                None => {
                    let slot: Arc<Slot> = Arc::default();
                    cache
                        .inflight
                        .insert(candidate.url.clone(), Arc::clone(&slot));
                    (slot, true)
                }
            }
        };
        if !owner {
            let mut value = slot.0.lock().unwrap();
            while value.is_none() {
                value = slot.1.wait(value).unwrap();
            }
            return value.clone().unwrap();
        }
        let result = fetcher(&candidate.url, &[])
            .map(Arc::new)
            .map_err(|e| e.message);
        let mut cache = self.inner.lock().unwrap();
        if let Ok(data) = &result {
            cache.data.insert(candidate.url.clone(), Arc::clone(data));
            cache.order.push_back(candidate.url.clone());
            cache.size += data.len();
            while cache.order.len() > 120 || cache.size > 48 * 1024 * 1024 {
                let Some(old) = cache.order.pop_front() else {
                    break;
                };
                if let Some(removed) = cache.data.remove(&old) {
                    cache.size -= removed.len();
                }
            }
        }
        cache.inflight.remove(&candidate.url);
        *slot.0.lock().unwrap() = Some(result.clone());
        slot.1.notify_all();
        result
    }
}

fn read_limited(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.take(MAX_IMAGE + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_IMAGE {
        return Err(format!(
            "{}: la imagen supera {} MiB",
            pypath::display(path),
            MAX_IMAGE >> 20
        ));
    }
    Ok(data)
}

fn data_url(data: &[u8]) -> Option<String> {
    let mime = if data.starts_with(PNG_MAGIC) {
        "image/png"
    } else if data.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "image/webp"
    } else if data.starts_with(b"GIF8") {
        "image/gif"
    } else if data.starts_with(b"BM") {
        "image/bmp"
    } else {
        return None;
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(data)
    ))
}

struct Ctx {
    state: Shared,
    stop: Arc<AtomicBool>,
    fetcher: Fetcher,
    images: Arc<Images>,
}

impl Ctx {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// `Event.wait(seconds)`: `true` si se pidió detener.
    fn wait(&self, seconds: f64) -> bool {
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < end {
            if self.stopped() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.stopped()
    }

    fn libretro(&self, system: &str) -> Result<Vec<Candidate>, String> {
        let fetcher = Arc::clone(&self.fetcher);
        libretro(system, &mut |url: &str, headers: &[(&str, &str)]| {
            fetcher(url, headers)
        })
    }

    fn steamgriddb(
        &self,
        query: &str,
        key: &str,
        titles: Option<&HashSet<String>>,
    ) -> Result<Vec<Candidate>, String> {
        let fetcher = Arc::clone(&self.fetcher);
        steamgriddb(
            query,
            key,
            titles,
            &mut |url: &str, headers: &[(&str, &str)]| fetcher(url, headers),
        )
    }

    /// Catálogo de Libretro de la consola, en caché tras la primera descarga.
    fn catalog(
        &self,
        system: &str,
        cached: Option<(Arc<Vec<Candidate>>, Arc<Index>)>,
    ) -> Result<(Arc<Vec<Candidate>>, Arc<Index>), String> {
        let (candidates, index) = match cached {
            Some(found) => found,
            None => {
                let candidates = self.libretro(system)?;
                let index = index_candidates(&candidates);
                (Arc::new(candidates), Arc::new(index))
            }
        };
        self.state
            .lock()
            .unwrap()
            .set_catalog(system, Arc::clone(&candidates), Arc::clone(&index));
        Ok((candidates, index))
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut smoke, mut fixtures) = (None, None);
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--smoke-test" => &mut smoke,
            "--fixtures" => &mut fixtures,
            _ => continue,
        };
        match args.next() {
            Some(path) => *slot = Some(PathBuf::from(path)),
            None => {
                romkit_shell::attach_console();
                eprintln!("{arg} necesita una ruta");
                std::process::exit(2);
            }
        }
    }
    let fetcher: Fetcher = match fixtures {
        Some(path) => match fixture_fetcher(&path) {
            Ok(f) => f,
            Err(e) => {
                romkit_shell::attach_console();
                romkit_shell::error_dialog("ROMKit Scraper", &e);
                std::process::exit(2);
            }
        },
        None => Arc::new(romkit_scraper::sources::fetch),
    };
    let app = App {
        title: TITLE.into(),
        icon_resource: 1,
        size: (1200.0, 900.0),
        min_size: (1100.0, 780.0),
        html: romkit_shell::page(include_str!("ui.html")),
        data_folder: "ROMKitScraper",
        smoke,
    };
    let state = Arc::new(Mutex::new(new_state(ConfigStore::beside_executable())));
    let ctx = Arc::new(Ctx {
        state,
        stop: Arc::default(),
        fetcher,
        images: Arc::default(),
    });
    let result = romkit_shell::run(app, move |request| handle(&ctx, request));
    if let Err(e) = result {
        romkit_shell::attach_console();
        romkit_shell::error_dialog("ROMKit Scraper", &e);
        std::process::exit(1);
    }
}

/// Red simulada para pruebas: `{"url": "archivo" | código}`, rutas relativas al mapa.
fn fixture_fetcher(path: &Path) -> Result<Fetcher, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let map: HashMap<String, Value> =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    Ok(Arc::new(move |url: &str, _headers: &[(&str, &str)]| {
        std::thread::sleep(Duration::from_millis(30));
        match map.get(url) {
            Some(Value::String(file)) => {
                std::fs::read(base.join(file)).map_err(|e| FetchError::other(e.to_string()))
            }
            Some(Value::Number(code)) => {
                let code = code.as_u64().unwrap_or(500) as u16;
                Err(FetchError {
                    status: Some(code),
                    message: format!("HTTP Error {code}: simulado"),
                })
            }
            _ => Err(FetchError::other(format!(
                "<urlopen error sin respuesta simulada para {url}>"
            ))),
        }
    }))
}

/// Preferencias por defecto y las guardadas que siguen siendo válidas (`restore_config`).
fn new_state(mut store: ConfigStore) -> State {
    let mut prefs: HashMap<&'static str, String> = [
        ("frontend", "Cannoli"),
        ("platform", "Nintendo Game Boy Advance"),
        ("tag", "GBA"),
        ("roms", ""),
        ("output", ""),
        ("source", "Libretro"),
        ("region", "Europe"),
        ("analysis_source", "Libretro"),
        ("platform_filter", "Sí"),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.to_owned()))
    .collect();
    let (saved, secrets) = store.load();
    let names: Vec<String> = platform_names().into_iter().map(|(n, _)| n).collect();
    for name in PREFERENCES {
        let Some((_, Ordered::Str(value))) = saved.iter().find(|(k, _)| k == name) else {
            continue;
        };
        let valid = match name {
            "frontend" => FRONTENDS.contains(&value.as_str()),
            "platform" => names.contains(value),
            "source" | "analysis_source" => SOURCES.contains(&value.as_str()),
            "region" => REGIONS.contains(&value.as_str()),
            "platform_filter" => value == "Sí" || value == "No",
            _ => true,
        };
        if valid {
            prefs.insert(name, value.clone());
        }
    }
    let api_key = match secrets.iter().find(|(k, _)| k == "steamgriddb") {
        Some((_, Ordered::Str(key))) => key.clone(),
        _ => String::new(),
    };
    State {
        prefs,
        api_key,
        store,
        files: Vec::new(),
        states: Vec::new(),
        export: None,
        catalog: Arc::default(),
        catalog_index: Arc::default(),
        catalogs: HashMap::new(),
        suggestions: HashMap::new(),
        base_states: HashMap::new(),
        pending: Vec::new(),
        analyzed: 0,
        library_system: None,
        active_source: String::new(),
        selected: None,
        results: Vec::new(),
        result_index: None,
        busy: false,
        analysis_running: false,
        migration_running: false,
    }
}

fn save_config(state: &mut State) -> Result<(), String> {
    let prefs: Vec<(String, String)> = PREFERENCES
        .iter()
        .map(|n| (n.to_string(), state.pref(n)))
        .collect();
    let secrets = vec![("steamgriddb".to_owned(), state.api_key.clone())];
    state.store.save(&prefs, &secrets)
}

fn prefs_json(state: &State) -> Value {
    let prefs: serde_json::Map<String, Value> = PREFERENCES
        .iter()
        .map(|n| (n.to_string(), json!(state.pref(n))))
        .collect();
    json!({"prefs": prefs, "hasKey": !state.api_key.trim().is_empty()})
}

fn status(responder: &Responder, text: &str) {
    responder.event("status", json!(text));
}

fn handle(ctx: &Arc<Ctx>, request: Request<'_>) -> Outcome {
    let body = &request.body;
    let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
    let r = &request.responder;
    match request.cmd.as_str() {
        "init" => {
            let s = ctx.state.lock().unwrap();
            let mut view = prefs_json(&s);
            view["title"] = json!(format!("ROMKit Scraper (v{VERSION})"));
            view["frontends"] = json!(FRONTENDS);
            view["platforms"] = json!(platform_names()
                .into_iter()
                .map(|(n, _)| n)
                .collect::<Vec<_>>());
            view["warning"] = json!(s.store.warning);
            Outcome::Reply(view)
        }
        "setPref" => set_pref(ctx, &text("name"), &text("value"), r),
        "browse" => {
            let key = text("name");
            if !matches!(key.as_str(), "roms" | "output") {
                return Outcome::Reply(json!({"error": "Campo desconocido"}));
            }
            match given(&request, "path").or_else(|| pick_folder(&request)) {
                Some(path) => set_pref(ctx, &key, &plain(&path), r),
                None => Outcome::Reply(prefs_json(&ctx.state.lock().unwrap())),
            }
        }
        "chooseFolder" => Outcome::Reply(
            json!({"path": given(&request, "path").or_else(|| pick_folder(&request)).map(|p| plain(&p))}),
        ),
        "settings" => {
            let mut s = ctx.state.lock().unwrap();
            let (key, filter) = (s.api_key.clone(), s.pref("platform_filter"));
            s.api_key = text("key").trim().to_owned();
            s.prefs.insert(
                "platform_filter",
                if text("filter") == "No" {
                    "No".into()
                } else {
                    "Sí".into()
                },
            );
            if let Err(e) = save_config(&mut s) {
                s.api_key = key;
                s.prefs.insert("platform_filter", filter);
                return Outcome::Reply(json!({"error": e}));
            }
            status(r, "Configuración guardada.");
            Outcome::Reply(prefs_json(&s))
        }
        "apiKey" => Outcome::Reply(json!({"key": ctx.state.lock().unwrap().api_key})),
        "analyze" => Outcome::Reply(analyze(ctx, r)),
        "stop" => {
            let s = ctx.state.lock().unwrap();
            if s.busy && (s.analysis_running || s.migration_running) {
                ctx.stop.store(true, Ordering::SeqCst);
                if s.analysis_running {
                    status(
                        r,
                        "Deteniendo el análisis; esperando a que termine la petición en curso…",
                    );
                }
            }
            Outcome::Reply(json!({}))
        }
        "selectRom" => {
            let mut s = ctx.state.lock().unwrap();
            s.selected = body["index"].as_u64().map(|v| v as usize);
            match s.select_rom() {
                Some(view) => Outcome::Reply(view),
                None => {
                    status(
                        r,
                        "Vuelve a analizar la biblioteca para usar los juegos de esta plataforma.",
                    );
                    Outcome::Reply(json!({}))
                }
            }
        }
        "pick" => {
            let index = body["index"].as_u64().map(|v| v as usize);
            Outcome::Reply(pick(
                &mut ctx.state.lock().unwrap(),
                index,
                body["toggle"].as_bool().unwrap_or(true),
            ))
        }
        "page" => {
            let mut s = ctx.state.lock().unwrap();
            s.result_index = body["index"]
                .as_u64()
                .map(|v| v as usize)
                .filter(|i| *i < s.results.len());
            let details = s
                .result_index
                .map(|i| format!("{}\n{}", s.results[i].name, s.results[i].source))
                .unwrap_or_default();
            Outcome::Reply(s.results_view(details, false))
        }
        "image" => {
            let candidate = {
                let s = ctx.state.lock().unwrap();
                body["index"]
                    .as_u64()
                    .and_then(|i| s.results.get(i as usize).cloned())
            };
            let Some(candidate) = candidate else {
                return Outcome::Reply(json!({"src": null}));
            };
            let (ctx, responder) = (Arc::clone(ctx), r.clone());
            std::thread::spawn(move || {
                let src = ctx
                    .images
                    .get(&candidate, &ctx.fetcher)
                    .ok()
                    .and_then(|d| data_url(&d));
                responder.reply(json!({"src": src}));
            });
            Outcome::Pending
        }
        "find" => Outcome::Reply(find(ctx, text("query").trim(), r)),
        "batch" => Outcome::Reply(batch(ctx, r)),
        "use" => Outcome::Reply(use_selected(ctx, r)),
        "local" => local(ctx, &request),
        "openSource" => {
            let s = ctx.state.lock().unwrap();
            if let Some(c) = s.result_index.and_then(|i| s.results.get(i)) {
                if c.page.starts_with("https://") {
                    open_url(&c.page);
                }
            }
            Outcome::Reply(json!({}))
        }
        "openKeyPage" => {
            open_url("https://www.steamgriddb.com/profile/preferences");
            Outcome::Reply(json!({}))
        }
        "migrate" => Outcome::Reply(migrate(ctx, body, r)),
        "busy" => Outcome::Reply(json!({"busy": ctx.state.lock().unwrap().busy})),
        "pending" => Outcome::Reply(json!({"pending": ctx.state.lock().unwrap().pending.len()})),
        "quit" => {
            let mut s = ctx.state.lock().unwrap();
            if let Err(e) = save_config(&mut s) {
                return Outcome::Reply(json!({"error": e}));
            }
            ctx.stop.store(true, Ordering::SeqCst);
            Outcome::Reply(json!({"busy": s.busy}))
        }
        other => Outcome::Reply(json!({"error": format!("Orden desconocida: {other}")})),
    }
}

/// Cambia una preferencia. El frontend recalcula la carpeta del sistema; la consola,
/// además, vacía las carpetas y los resultados (`platform_changed`).
fn set_pref(ctx: &Arc<Ctx>, name: &str, value: &str, r: &Responder) -> Outcome {
    let Some(name) = PREFERENCES.iter().find(|n| **n == name).copied() else {
        return Outcome::Reply(json!({"error": "Preferencia desconocida"}));
    };
    let mut s = ctx.state.lock().unwrap();
    s.prefs.insert(name, value.to_owned());
    let mut extra = json!({});
    if name == "frontend" || name == "platform" {
        let tag = platform_tag(&s.pref("platform"));
        let folder = if s.pref("frontend") == "Cannoli" {
            tag
        } else {
            system_of(tag).1
        };
        s.prefs.insert("tag", folder.to_owned());
    }
    if name == "platform" {
        s.prefs.insert("roms", String::new());
        s.prefs.insert("output", String::new());
        s.selected = None;
        s.results.clear();
        s.result_index = None;
        extra = s.results_view(String::new(), true);
        status(
            r,
            "Plataforma cambiada. Elige sus carpetas y vuelve a analizar la biblioteca.",
        );
    }
    let mut view = prefs_json(&s);
    view["results"] = extra;
    Outcome::Reply(view)
}

/// `select_cover()`.
fn pick(s: &mut State, index: Option<usize>, toggle: bool) -> Value {
    s.result_index = index.filter(|i| *i < s.results.len());
    let candidate = s.result_index.map(|i| s.results[i].clone());
    let rom = s.selected_rom();
    let mut row = Value::Null;
    if let (Some(rom), Some(candidate)) = (rom, &candidate) {
        let state = if toggle && s.pending_of(rom) == Some(candidate) {
            s.remove_pending(rom);
            s.result_index = None;
            if s.existing(rom).is_some() {
                "Ya existe".to_owned()
            } else {
                s.base_states
                    .get(&rom)
                    .cloned()
                    .unwrap_or_else(|| "Sin selección".into())
            }
        } else if candidate.source == "Imagen guardada" {
            s.remove_pending(rom);
            "Ya existe".into()
        } else {
            s.set_pending(rom, candidate.clone());
            "Seleccionada".into()
        };
        s.states[rom] = state.clone();
        row = json!({"index": rom, "state": state});
    }
    let details = match &candidate {
        Some(c) => {
            let rating = c
                .score
                .map(|v| format!(" · Valoración: {}", format_g(v)))
                .unwrap_or_default();
            format!("{}\n{}{rating}", c.name, c.source)
        }
        None => String::new(),
    };
    json!({"results": s.results_view(details, false), "row": row, "summary": s.summary()})
}

/// Ejecuta una tarea en otro hilo (`task()` de Base): estado ocupado, errores como
/// «Error: …» y aviso de cancelación del análisis.
fn spawn<F>(ctx: &Arc<Ctx>, r: &Responder, work: F) -> Value
where
    F: FnOnce(&Ctx, &Responder) -> Result<(), String> + Send + 'static,
{
    {
        let mut s = ctx.state.lock().unwrap();
        if s.busy {
            return json!({"started": false});
        }
        s.busy = true;
        ctx.stop.store(false, Ordering::SeqCst);
        status(r, "Procesando…");
        r.event(
            "busy",
            json!({"busy": true, "analysis": s.analysis_running, "migration": s.migration_running}),
        );
    }
    let (ctx, r) = (Arc::clone(ctx), r.clone());
    std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&ctx, &r)));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) => status(&r, &format!("Error: {e}")),
            Err(_) => status(&r, "Error: error interno inesperado"),
        }
        let mut s = ctx.state.lock().unwrap();
        if s.analysis_running && ctx.stopped() {
            status(&r, "Análisis cancelado.");
        }
        s.analysis_running = false;
        s.migration_running = false;
        s.busy = false;
        r.event(
            "busy",
            json!({"busy": false, "analysis": false, "migration": false}),
        );
    });
    json!({"started": true})
}

fn row_event(r: &Responder, index: usize, state: &str) {
    r.event("row", json!({"index": index, "state": state}));
}

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty() && tag != "." && tag != ".." && !tag.chars().any(|c| "/\\:*?\"<>|".contains(c))
}

/// ROMs de la carpeta (sin enlaces), ordenadas como `sorted()` de rutas de Windows.
fn rom_files(roms: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(roms).map_err(|e| format!("{}: {e}", pypath::display(roms)))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if meta.is_file() && EXTENSIONS.contains(&pypath::suffix(&name).to_lowercase().as_str()) {
            files.push(entry.path());
            if files.len() > MAX_ENTRIES {
                return Err(format!("La carpeta tiene más de {MAX_ENTRIES} ROMs."));
            }
        }
    }
    files.sort_by_cached_key(|p| pypath::file_name(p).to_lowercase());
    Ok(files)
}

/// `analyze()`.
fn analyze(ctx: &Arc<Ctx>, r: &Responder) -> Value {
    let (export, system, source, key, region, filter) = {
        let mut s = ctx.state.lock().unwrap();
        if s.busy {
            return json!({});
        }
        let tag = s.pref("tag").trim().to_owned();
        if !valid_tag(&tag) {
            status(r, "La carpeta del sistema debe ser un nombre simple.");
            return json!({});
        }
        let (roms, output) = (s.pref("roms"), s.pref("output"));
        if roms.is_empty() || !Path::new(&roms).is_dir() || output.is_empty() {
            status(r, "Selecciona las carpetas de ROMs y destino.");
            return json!({});
        }
        let export = Arc::new(Export::new(
            &s.pref("frontend"),
            Path::new(&output),
            Path::new(&roms),
            &tag,
            &tag,
        ));
        let system = s.current_system().to_owned();
        let (source, key) = (s.pref("analysis_source"), s.api_key.clone());
        if source == "SteamGridDB" && key.trim().is_empty() {
            status(r, "Introduce la clave API de SteamGridDB en Configuración.");
            return json!({});
        }
        s.analysis_running = true;
        s.active_source = source.clone();
        s.library_system = Some(system.clone());
        s.suggestions.clear();
        s.pending.clear();
        s.base_states.clear();
        s.analyzed = 0;
        s.files.clear();
        s.states.clear();
        s.catalog = Arc::default();
        s.catalog_index = Arc::default();
        s.export = None;
        s.selected = None;
        s.results.clear();
        s.result_index = None;
        r.event("progress", json!(0));
        r.event("rows", json!({"names": [], "states": [], "summary": s.summary(), "results": s.results_view(String::new(), true)}));
        (
            export,
            system,
            source,
            key,
            s.pref("region"),
            s.pref("platform_filter") == "Sí",
        )
    };
    let roms = export.roms.clone();
    let value = spawn(ctx, r, move |ctx, r| {
        let files = rom_files(&roms)?;
        {
            let mut s = ctx.state.lock().unwrap();
            s.files = files.clone();
            s.states = vec!["Pendiente".into(); files.len()];
            s.export = Some(Arc::clone(&export));
            let names: Vec<String> = files.iter().map(|f| pypath::file_name(f)).collect();
            r.event("rows", json!({"names": names, "states": s.states, "summary": s.summary(), "tab": "covers"}));
        }
        status(
            r,
            &format!("{source}: preparando análisis de {} ROMs…", files.len()),
        );
        let (candidates, index) = if source == "Libretro" || filter {
            let cached = ctx.state.lock().unwrap().catalogs.get(&system).cloned();
            ctx.catalog(&system, cached)?
        } else {
            (Arc::default(), Arc::default())
        };
        let titles: Option<HashSet<String>> =
            filter.then(|| candidates.iter().map(|c| normalized(&c.name)).collect());
        for (i, rom) in files.iter().enumerate() {
            if ctx.stopped() {
                break;
            }
            let name = pypath::file_name(rom);
            let stem = pypath::stem(&name).to_owned();
            status(r, &format!("{source}: {}/{} · {stem}", i + 1, files.len()));
            let outcome = (|| -> Result<(Vec<Candidate>, String), String> {
                let found = if source == "SteamGridDB" {
                    ctx.steamgriddb(&stem, &key, titles.as_ref())?
                } else {
                    Vec::new()
                };
                let matched = if source == "SteamGridDB" {
                    automatic_steamgriddb(&stem, &found).is_some()
                } else {
                    automatic(
                        &stem,
                        &indexed_candidates(&stem, &index, &candidates),
                        &region,
                    )
                    .is_some()
                };
                let state = if export.existing(rom)?.is_some() {
                    "Ya existe"
                } else if matched {
                    "Coincidencia"
                } else if !found.is_empty() {
                    "Elegir carátula"
                } else {
                    "Buscar a mano"
                };
                Ok((found, state.to_owned()))
            })();
            let (found, state) = match outcome {
                Ok(v) => v,
                Err(e) => {
                    status(r, &format!("{name}: {e}"));
                    (Vec::new(), "Error".to_owned())
                }
            };
            {
                let mut s = ctx.state.lock().unwrap();
                s.suggestions.insert(i, found);
                s.base_states.insert(i, state.clone());
                s.analyzed += 1;
                if s.pending_of(i).is_none() {
                    s.states[i] = state.clone();
                    row_event(r, i, &state);
                }
                if s.selected_rom() == Some(i) {
                    if let Some(view) = s.select_rom() {
                        r.event("selection", view);
                    }
                }
                r.event("summary", s.summary());
            }
            r.event(
                "progress",
                json!(100.0 * (i + 1) as f64 / files.len().max(1) as f64),
            );
            if source != "Libretro" && ctx.wait(0.5) {
                break;
            }
        }
        let count = ctx.state.lock().unwrap().files.len();
        status(
            r,
            &format!(
                "{count} ROMs · Fuente: {source}. Configuración fijada hasta el próximo análisis."
            ),
        );
        if !ctx.stopped() {
            r.event("progress", json!(100));
        }
        Ok(())
    });
    if value["started"] == json!(false) {
        ctx.state.lock().unwrap().analysis_running = false;
    }
    value
}

/// `batch()`: descarga las coincidencias automáticas.
fn batch(ctx: &Arc<Ctx>, r: &Responder) -> Value {
    let (files, catalog, index, export, region, suggestions, source) = {
        let s = ctx.state.lock().unwrap();
        if s.busy {
            return json!({});
        }
        let Some(export) = s.export.clone() else {
            status(r, "Analiza primero la biblioteca.");
            return json!({});
        };
        (
            s.files.clone(),
            Arc::clone(&s.catalog),
            Arc::clone(&s.catalog_index),
            export,
            s.pref("region"),
            s.suggestions.clone(),
            s.active_source.clone(),
        )
    };
    spawn(ctx, r, move |ctx, r| {
        for (i, rom) in files.iter().enumerate() {
            if ctx.stopped() {
                break;
            }
            let stem = pypath::stem(&pypath::file_name(rom)).to_owned();
            let matched = if source == "SteamGridDB" {
                automatic_steamgriddb(
                    &stem,
                    suggestions.get(&i).map(Vec::as_slice).unwrap_or_default(),
                )
            } else {
                let pool = if index.is_empty() {
                    catalog.as_ref().clone()
                } else {
                    indexed_candidates(&stem, &index, &catalog)
                };
                automatic(&stem, &pool, &region).cloned()
            };
            let Some(matched) = matched else { continue };
            let saved = (|| -> Result<(), String> {
                let data = if export.existing(rom)?.is_none() {
                    (ctx.fetcher)(&matched.url, &[]).map_err(|e| e.message)?
                } else {
                    PNG_MAGIC.to_vec()
                };
                export.save(rom, &matched, &data).map(|_| ())
            })();
            set_state(ctx, r, i, if saved.is_ok() { "Guardada" } else { "Error" });
            if let Err(e) = saved {
                status(r, &format!("{}: {e}", pypath::file_name(rom)));
            }
            if ctx.wait(0.5) {
                break;
            }
        }
        Ok(())
    })
}

/// Evento `state` de Base: cambia el estado, lo anuncia y refresca el juego abierto.
fn set_state(ctx: &Ctx, r: &Responder, index: usize, state: &str) {
    let mut s = ctx.state.lock().unwrap();
    if index >= s.states.len() {
        return;
    }
    s.states[index] = state.to_owned();
    row_event(r, index, state);
    status(
        r,
        &format!("{}: {state}", pypath::file_name(&s.files[index])),
    );
    if state == "Guardada" && s.selected_rom() == Some(index) {
        if let Some(view) = s.select_rom() {
            r.event("selection", view);
        }
    }
}

/// `find()`: búsqueda individual en la fuente elegida.
fn find(ctx: &Arc<Ctx>, query: &str, r: &Responder) -> Value {
    if query.is_empty() {
        return json!({});
    }
    let (source, key, system, rom, cached, filter) = {
        let s = ctx.state.lock().unwrap();
        if s.busy {
            return json!({});
        }
        let system = s.current_system().to_owned();
        let cached = s.catalogs.get(&system).cloned();
        (
            s.pref("source"),
            s.api_key.clone(),
            system,
            s.selected_rom(),
            cached,
            s.pref("platform_filter") == "Sí",
        )
    };
    let query = query.to_owned();
    spawn(ctx, r, move |ctx, r| {
        let found = if source == "Libretro" {
            let (candidates, _) = ctx.catalog(&system, cached)?;
            search(&query, &candidates)
        } else {
            let candidates = if filter {
                ctx.catalog(&system, cached)?.0
            } else {
                Arc::default()
            };
            let titles: Option<HashSet<String>> =
                filter.then(|| candidates.iter().map(|c| normalized(&c.name)).collect());
            ctx.steamgriddb(&query, &key, titles.as_ref())?
        };
        let empty = found.is_empty();
        {
            let mut s = ctx.state.lock().unwrap();
            if s.current_system() != system {
                return Ok(());
            }
            if let Some(rom) = rom {
                s.suggestions.insert(rom, found.clone());
            }
            if s.selected_rom() != rom {
                status(r, "Resultados disponibles en el juego que buscaste.");
            } else {
                let view = s.show_results(rom, &found);
                r.event("selection", json!({"results": view}));
                status(r, &format!("{} resultados. Haz clic en una portada; puedes guardar todas las seleccionadas juntas.", found.len()));
            }
        }
        if source == "SteamGridDB" && filter && empty {
            status(r, "Sin resultados con el filtro de consola. Puedes desactivarlo en Configuración para buscar fuera del catálogo.");
        }
        Ok(())
    })
}

/// `use()`: guarda las carátulas seleccionadas.
fn use_selected(ctx: &Arc<Ctx>, r: &Responder) -> Value {
    let (choices, export, files) = {
        let s = ctx.state.lock().unwrap();
        if s.busy {
            return json!({});
        }
        let Some(export) = s.export.clone().filter(|_| !s.pending.is_empty()) else {
            status(
                r,
                "Haz clic en las carátulas que quieras guardar, una por juego.",
            );
            return json!({});
        };
        (s.pending.clone(), export, s.files.clone())
    };
    spawn(ctx, r, move |ctx, r| {
        let mut saved = 0;
        for (index, candidate) in &choices {
            if ctx.stopped() {
                break;
            }
            let rom = &files[*index];
            let result = ctx
                .images
                .get(candidate, &ctx.fetcher)
                .and_then(|data| export.save(rom, candidate, &data));
            match result {
                Ok(_) => {
                    saved += 1;
                    let mut s = ctx.state.lock().unwrap();
                    if s.pending_of(*index) == Some(candidate) {
                        s.remove_pending(*index);
                        s.states[*index] = "Guardada".into();
                        row_event(r, *index, "Guardada");
                    }
                    r.event("summary", s.summary());
                    if s.selected_rom() == Some(*index) {
                        if let Some(view) = s.select_rom() {
                            r.event("selection", view);
                        }
                    }
                }
                Err(e) => {
                    set_state(ctx, r, *index, "Error");
                    status(r, &format!("{}: {e}", pypath::file_name(rom)));
                }
            }
        }
        status(
            r,
            &format!(
                "{saved}/{} carátulas guardadas. Las restantes siguen seleccionadas.",
                choices.len()
            ),
        );
        Ok(())
    })
}

/// `local()`: importa una imagen del disco para el juego seleccionado.
fn local(ctx: &Arc<Ctx>, request: &Request<'_>) -> Outcome {
    let r = &request.responder;
    let (rom, index, export) = {
        let s = ctx.state.lock().unwrap();
        match (s.selected_rom(), s.export.clone()) {
            (Some(i), Some(export)) if !s.busy => (s.files[i].clone(), i, export),
            (_, _) if s.busy => return Outcome::Reply(json!({})),
            _ => {
                status(r, "Selecciona una ROM.");
                return Outcome::Reply(json!({}));
            }
        }
    };
    let Some(path) = given(request, "path").or_else(|| pick_image(request)) else {
        return Outcome::Reply(json!({}));
    };
    Outcome::Reply(spawn(ctx, r, move |ctx, r| {
        let stem = pypath::stem(&pypath::file_name(&rom)).to_owned();
        let shown = plain(&path);
        let data = read_limited(&path)?;
        export.save(&rom, &Candidate::new(&stem, &shown, "Imagen local"), &data)?;
        set_state(ctx, r, index, "Guardada");
        Ok(())
    }))
}

/// Copia las carátulas de un frontend a otro (diálogo «Migrar carátulas»).
fn migrate(ctx: &Arc<Ctx>, body: &Value, r: &Responder) -> Value {
    let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
    {
        let mut s = ctx.state.lock().unwrap();
        if s.busy {
            return json!({"error": "Espera a que termine la operación actual."});
        }
        if text("sourceRoot").trim().is_empty() || text("targetRoot").trim().is_empty() {
            return json!({"error": "Selecciona las raíces de ambos frontends."});
        }
        s.migration_running = true;
    }
    let (source, source_root, target, target_root) = (
        text("source"),
        PathBuf::from(text("sourceRoot")),
        text("target"),
        PathBuf::from(text("targetRoot")),
    );
    let value = spawn(ctx, r, move |ctx, r| {
        status(r, "Procesando…");
        let mut last = Instant::now() - Duration::from_secs(1);
        let result = migrate_covers(
            &source,
            &source_root,
            &target,
            &target_root,
            &|| ctx.stopped(),
            &mut |done, total, name| {
                if last.elapsed() >= Duration::from_millis(50) || done >= total {
                    last = Instant::now();
                    r.event(
                        "migration",
                        json!({"done": done, "total": total, "name": name}),
                    );
                }
            },
        );
        match result {
            Err(e) => r.event("migrationDone", json!({"error": e})),
            Ok(m) => {
                let mut text = format!(
                    "{}: {} copiadas · {} ya existentes · {} sistemas · {} errores.",
                    if m.cancelled {
                        "Migración detenida"
                    } else {
                        "Migración terminada"
                    },
                    m.copied,
                    m.existing,
                    m.systems,
                    m.errors.len()
                );
                if m.unlinked > 0 {
                    text += &format!(
                        " {} carátulas sin enlace: el destino necesita un listado de juegos.",
                        m.unlinked
                    );
                }
                status(r, &text);
                r.event("migrationDone", json!({"text": text, "cancelled": m.cancelled, "errors": m.errors.iter().take(10).collect::<Vec<_>>()}));
            }
        }
        Ok(())
    });
    if value["started"] == json!(false) {
        ctx.state.lock().unwrap().migration_running = false;
    }
    value
}

// ---- Diálogos nativos y enlaces

/// Ruta para mostrar, sin el prefijo `\\?\` de las rutas canónicas de Windows.
fn plain(path: &Path) -> String {
    pypath::display(path)
}

/// Ruta indicada en la orden (automatización de pruebas); si falta, se pregunta.
fn given(request: &Request<'_>, key: &str) -> Option<PathBuf> {
    request.body[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn pick_folder(request: &Request<'_>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        rfd::FileDialog::new()
            .set_parent(request.window)
            .pick_folder()
    }
    #[cfg(not(windows))]
    {
        let _ = request;
        None
    }
}

fn pick_image(request: &Request<'_>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        rfd::FileDialog::new()
            .set_parent(request.window)
            .add_filter("Imágenes", &["png", "jpg", "jpeg"])
            .pick_file()
    }
    #[cfg(not(windows))]
    {
        let _ = request;
        None
    }
}

/// Abre una página `https://` en el navegador predeterminado.
fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, target) = (wide("open"), wide(url));
        // SAFETY: cadenas UTF-16 terminadas en cero que viven durante la llamada.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}
