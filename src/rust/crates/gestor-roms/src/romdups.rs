//! Escaneo de la colección de ROMs: duplicados exactos (mismo tamaño, hash rápido y hash
//! completo), versiones del mismo juego (mismo título en el mismo sistema, contenido
//! distinto; solo informativo, sin copia recomendada) y avisos (archivos raros, mal
//! ubicados, discos que faltan).
//! Nunca borra: los duplicados se mueven a <raíz>/_Duplicados y se pueden restaurar.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

pub const QUARANTINE: &str = "_Duplicados";
const LOG_NAME: &str = "_registro.json";

// ------------------------------------------------------------------ sistemas
fn system_exts(sys: &str) -> Option<&'static [&'static str]> {
    Some(match sys {
        "arcade" => &[".zip", ".7z"],
        "nintendo 3ds" => &[".3ds", ".cci", ".zcci", ".cia", ".cxi", ".zcxi"],
        "nintendo 64" => &[".z64", ".n64", ".v64"],
        "nintendo ds" => &[".nds", ".dsi"],
        "nintendo gamecube" => &[".iso", ".gcm", ".rvz", ".gcz", ".ciso", ".wbfs"],
        "nintendo gb" => &[".gb"],
        "nintendo gba" => &[".gba"],
        "nintendo gbc" => &[".gbc", ".gb"],
        "nintendo nes" => &[".nes", ".fds", ".unf", ".unif"],
        "nintendo snes" => &[".sfc", ".smc", ".fig", ".swc", ".bs"],
        "sega 32x" => &[".32x", ".bin"],
        "sega dreamcast" => &[".chd", ".cdi", ".gdi"],
        "sega game gear" => &[".gg"],
        "sega master system" => &[".sms"],
        "sega mega cd" => &[".chd", ".cue", ".iso"],
        "sega mega drive" => &[".md", ".bin", ".gen", ".smd"],
        "sega saturn" => &[".chd", ".cue", ".iso"],
        "snk neo geo cd" => &[".chd", ".cue", ".iso"],
        "sony playstation" => &[".chd", ".cue", ".pbp", ".iso", ".m3u"],
        "sony playstation 2" => &[".chd", ".iso", ".cso", ".zso"],
        "sony psp" => &[".cso", ".iso", ".pbp", ".zso"],
        _ => return None,
    })
}
const ALL_SYSTEMS: &[&str] = &[
    "arcade", "nintendo 3ds", "nintendo 64", "nintendo ds", "nintendo gamecube", "nintendo gb", "nintendo gba",
    "nintendo gbc", "nintendo nes", "nintendo snes", "sega 32x", "sega dreamcast", "sega game gear",
    "sega master system", "sega mega cd", "sega mega drive", "sega saturn", "snk neo geo cd", "sony playstation",
    "sony playstation 2", "sony psp",
];
const GENERIC_EXTS: &[&str] = &[".zip", ".7z", ".rar", ".bin", ".cue", ".m3u", ".iso"];
const JUNK_EXTS: &[&str] = &[
    ".exe", ".dll", ".txt", ".nfo", ".url", ".ini", ".db", ".jpg", ".png", ".pdf", ".sav", ".srm", ".state",
];

fn ext_owners(ext: &str) -> Vec<&'static str> {
    if GENERIC_EXTS.contains(&ext) {
        return vec![];
    }
    ALL_SYSTEMS.iter().copied().filter(|s| system_exts(s).is_some_and(|e| e.contains(&ext))).collect()
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ------------------------------------------------------------------ nombres
macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}
re!(DISC_RE, r"(?i)[\(\[]?\b(?:disc|disco|disk|cd)\s*([0-9]+|[a-d])\b(?:\s*of\s*\d+)?[\)\]]?");
re!(NAMED_DISC_RE, r"(?i)\b(\w+)\s+dis[ck]o?\b|\bdis[ck]o?\s+(\w+)");
re!(TAG_RE, r"\(([^()]*)\)|\[([^\[\]]*)\]");
re!(V_RE, r"(?i)\bv(?:er(?:sion)?)?\.?\s*(\d+(?:\.\d+)*)([a-z])?\b");
re!(REV_RE, r"(?i)\brev(?:ision)?\.?\s*([0-9]+|[a-z])\b");
re!(BETA_RE, r"(?i)\bbeta\s*(\d+(?:\.\d+)*)()");
re!(NUM_RE, r"(?i)(?:^|[^\d.])b?(\d+\.\d+(?:\.\d+)*)([a-z])?\b");
re!(V_STRIP_RE, r"(?i)\bv(?:er)?\.?\s*\d+(?:\.\d+)*[a-z]?\b");
re!(HACK_RE, r"\bhack\b");
re!(BETA_FLAG_RE, r"\bbeta\b|\bproto");
re!(ES_RE, r"\(es|\[es|spanish|esp\b|espa|castellano|\bia\b");
re!(ES_TR_RE, r"spanish v|es - ia|es_ia|\bia\b|\(es\)|esp v");
re!(EN_TR_RE, r"english v|english \d");
re!(NONALNUM_RE, r"[^a-z0-9]+");
re!(LEAD_ART_RE, r"^(the|el|la|los|las) ");
re!(TRAIL_ART_RE, r" (the|el|la|los|las)$");
re!(EDITION_RE, r"\b(edicion|edition|version)\b");
re!(SPACES_RE, r"\s+");

#[derive(Clone, Debug, Serialize)]
pub struct RomFile {
    pub id: usize,
    pub name: String,
    pub rel: String,
    pub path: String,
    pub system: String,
    pub size: u64,
    pub mtime: f64,
    pub title: String,
    #[serde(skip)]
    pub key: String,
    pub disc: String,
    #[serde(skip)]
    pub version: Vec<u64>,
    pub version_txt: String,
    pub tags: Vec<String>,
    pub flags: Vec<String>,
    pub ext: String,
    pub hash: Option<String>,
}

struct Parsed {
    title: String,
    key: String,
    disc: String,
    version: Vec<u64>,
    version_txt: String,
    tags: Vec<String>,
    flags: Vec<String>,
    ext: String,
}

fn strip_accents(s: &str) -> String {
    s.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect()
}

fn parse_version(c: &regex::Captures) -> Vec<u64> {
    let mut parts: Vec<u64> = c[1]
        .split('.')
        .map(|p| p.parse::<u64>().unwrap_or_else(|_| p.to_lowercase().chars().next().map_or(0, |ch| ch as u64 - 96)))
        .collect();
    if let Some(l) = c.get(2).filter(|m| !m.as_str().is_empty()) {
        parts.push(l.as_str().to_lowercase().chars().next().unwrap() as u64 - 96);
    }
    parts
}

fn parse_name(filename: &str) -> Parsed {
    let (stem, ext) = match filename.rfind('.') {
        Some(i) if i > 0 => (&filename[..i], filename[i..].to_lowercase()),
        _ => (filename, String::new()),
    };
    let tags: Vec<String> = TAG_RE
        .captures_iter(stem)
        .map(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string()).unwrap_or_default())
        .collect();

    let mut disc = String::new();
    if let Some(c) = DISC_RE.captures(stem) {
        disc = c[1].to_uppercase();
    } else {
        for t in &tags {
            if let Some(c) = NAMED_DISC_RE.captures(t) {
                disc = title_case(&c.get(1).or(c.get(2)).unwrap().as_str().to_lowercase());
                break;
            }
        }
    }

    let mut version = Vec::new();
    let mut version_txt = String::new();
    for t in &tags {
        for rx in [&*V_RE, &*REV_RE, &*BETA_RE, &*NUM_RE] {
            if let Some(c) = rx.captures(t) {
                version_txt = c[0].trim().trim_start_matches(|ch: char| !ch.is_alphanumeric()).to_string();
                version = parse_version(&c);
            }
        }
    }
    if version.is_empty() {
        let outside = TAG_RE.replace_all(stem, " ");
        if let Some(c) = V_RE.captures(&outside) {
            version_txt = c[0].trim().to_string();
            version = parse_version(&c);
        }
    }

    let low = stem.to_lowercase();
    let mut flags = Vec::new();
    if HACK_RE.is_match(&low) {
        flags.push("Hack".to_string());
    }
    if low.contains("undub") {
        flags.push("Undub".into());
    }
    if BETA_FLAG_RE.is_match(&low) {
        flags.push("Beta".into());
    }
    if ES_RE.is_match(&low) {
        flags.push(if ES_TR_RE.is_match(&low) { "Traducción ES" } else { "ES" }.into());
    } else if EN_TR_RE.is_match(&low) {
        flags.push("Traducción EN".into());
    }

    let title = TAG_RE.replace_all(stem, " ");
    let title = DISC_RE.replace_all(&title, " ");
    let title = V_STRIP_RE.replace_all(&title, " ");
    let display = SPACES_RE.replace_all(&title, " ").trim_matches(|c| " -_.".contains(c)).to_string();
    let key = strip_accents(&title).to_lowercase().replace('&', " and ").replace('_', " ");
    let key = NONALNUM_RE.replace_all(&key, " ").trim().to_string();
    let key = LEAD_ART_RE.replace(&key, "").to_string();
    let key = TRAIL_ART_RE.replace(&key, "").to_string();
    let key = EDITION_RE.replace_all(&key, " ");
    let key = SPACES_RE.replace_all(&key, " ").trim().to_string();
    Parsed {
        title: if display.is_empty() { stem.to_string() } else { display },
        key: if key.is_empty() { stem.to_lowercase() } else { key },
        disc,
        version,
        version_txt,
        tags,
        flags,
        ext,
    }
}

// ------------------------------------------------------------------ hashes
fn quick_hash(p: &Path, size: u64) -> std::io::Result<String> {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    h.update(&size.to_le_bytes());
    let chunk: u64 = 1 << 20;
    let mut f = File::open(p)?;
    let mut buf = vec![0u8; chunk as usize];
    for off in [0, (size / 2).saturating_sub(chunk / 2), size.saturating_sub(chunk)] {
        f.seek(SeekFrom::Start(off))?;
        let n = f.read(&mut buf)?;
        h.update(&buf[..n]);
    }
    Ok(format!("{:032x}", h.digest128()))
}

fn full_hash(p: &Path, progress: &AtomicU64) -> std::io::Result<String> {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    let mut f = File::open(p)?;
    let mut buf = vec![0u8; 8 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        progress.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(format!("{:032x}", h.digest128()))
}

// ------------------------------------------------------------------ caché
#[derive(Default, Serialize, Deserialize)]
struct HashEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    q: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    h: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    root: String,
    #[serde(default)]
    hashes: HashMap<String, HashEntry>,
    #[serde(default)]
    known_groups: Vec<String>,
    #[serde(default)]
    last_scan: Option<f64>,
}

fn cache_path() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("GestorRoms").join("roms_cache.json")
}

impl Cache {
    fn load(root: &str) -> Cache {
        std::fs::read_to_string(cache_path())
            .ok()
            .and_then(|s| serde_json::from_str::<Cache>(&s).ok())
            .filter(|c| c.root == root)
            .unwrap_or(Cache { root: root.into(), ..Default::default() })
    }
    fn save(&self) {
        let p = cache_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_string(self).unwrap()).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
}

fn ckey(f: &RomFile) -> String {
    format!("{}|{}|{}", f.path, f.size, f.mtime as i64)
}

// ------------------------------------------------------------------ estado
#[derive(Clone, Serialize, Default)]
pub struct Status {
    pub running: bool,
    pub phase: String,
    pub done: u64,
    pub total: u64,
    pub message: String,
}

#[derive(Clone, Serialize)]
pub struct Group {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub system: String,
    pub keep: Option<usize>,
    pub members: Vec<usize>,
    pub wasted: u64,
    pub new: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Warning {
    pub file: usize,
    #[serde(rename = "type")]
    pub kind: String,
    pub msg: String,
}

#[derive(Clone, Serialize)]
pub struct Report {
    pub groups: Vec<Group>,
    pub warnings: Vec<Warning>,
}

pub struct RomManager {
    pub root: PathBuf,
    pub status: Mutex<Status>,
    progress: AtomicU64,
    pub files: Mutex<Vec<RomFile>>,
    pub report: Mutex<Option<Report>>,
    last_scan: Mutex<Option<f64>>,
}

fn epoch(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn now() -> f64 {
    epoch(SystemTime::now())
}

impl RomManager {
    pub fn new(root: PathBuf) -> Arc<RomManager> {
        Arc::new(RomManager {
            root,
            status: Mutex::new(Status { phase: "idle".into(), ..Default::default() }),
            progress: AtomicU64::new(0),
            files: Mutex::new(vec![]),
            report: Mutex::new(None),
            last_scan: Mutex::new(None),
        })
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap().clone();
        if s.running && s.phase.starts_with("Verificando") {
            s.done = self.progress.load(Ordering::Relaxed);
        }
        s
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }

    pub fn start_scan(self: &Arc<Self>) -> bool {
        {
            let mut s = self.status.lock().unwrap();
            if s.running {
                return false;
            }
            *s = Status { running: true, phase: "Listando archivos".into(), ..Default::default() };
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.scan()));
            if r.is_err() {
                me.set(|s| {
                    s.running = false;
                    s.phase = "Error".into();
                    s.message = "Fallo inesperado durante el escaneo".into();
                });
            }
        });
        true
    }

    fn scan(&self) {
        let root_s = self.root.to_string_lossy().to_string();
        let mut cache = Cache::load(&root_s);
        let mut files: Vec<RomFile> = Vec::new();
        let mut systems: Vec<_> = std::fs::read_dir(&self.root).map(|r| r.flatten().collect()).unwrap_or_default();
        systems.sort_by_key(|e| e.file_name());
        for sys in systems {
            let sname = sys.file_name().to_string_lossy().to_string();
            if sname.starts_with('_') || !sys.path().is_dir() {
                continue;
            }
            let walker = walkdir::WalkDir::new(sys.path())
                .sort_by_file_name()
                .into_iter()
                .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('_'));
            for e in walker.filter_map(|e| e.ok()).filter(|e| e.file_type().is_file()) {
                let Ok(md) = e.metadata() else { continue };
                let fname = e.file_name().to_string_lossy().to_string();
                let p = parse_name(&fname);
                let path = e.path().to_string_lossy().to_string();
                let rel = e.path().strip_prefix(&self.root).unwrap_or(e.path()).to_string_lossy().to_string();
                files.push(RomFile {
                    id: files.len(),
                    name: fname,
                    rel,
                    path,
                    system: sname.clone(),
                    size: md.len(),
                    mtime: md.modified().map(epoch).unwrap_or(0.0),
                    title: p.title,
                    key: p.key,
                    disc: p.disc,
                    version: p.version,
                    version_txt: p.version_txt,
                    tags: p.tags,
                    flags: p.flags,
                    ext: p.ext,
                    hash: None,
                });
                let n = files.len() as u64;
                self.set(|s| s.done = n);
            }
        }

        // 1) mismo tamaño -> hash rápido -> hash completo
        let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
        for f in files.iter().filter(|f| f.size > 0) {
            by_size.entry(f.size).or_default().push(f.id);
        }
        let cands: Vec<usize> = by_size.values().filter(|g| g.len() > 1).flatten().copied().collect();
        let nc = cands.len() as u64;
        self.set(|s| {
            s.phase = "Comparando contenido (hash rápido)".into();
            s.done = 0;
            s.total = nc;
        });
        let mut qh: HashMap<usize, String> = HashMap::new();
        for &i in &cands {
            let f = &files[i];
            let e = cache.hashes.entry(ckey(f)).or_default();
            if e.q.is_none() {
                e.q = quick_hash(Path::new(&f.path), f.size).ok();
            }
            if let Some(q) = &e.q {
                qh.insert(i, q.clone());
            }
            self.set(|s| s.done += 1);
        }
        let mut by_q: HashMap<&str, Vec<usize>> = HashMap::new();
        for (&i, q) in &qh {
            by_q.entry(q.as_str()).or_default().push(i);
        }
        let mut full: Vec<usize> = by_q.values().filter(|g| g.len() > 1).flatten().copied().collect();
        full.sort();
        let total: u64 = full.iter().map(|&i| files[i].size).sum();
        self.progress.store(0, Ordering::Relaxed);
        self.set(|s| {
            s.phase = "Verificando duplicados (hash completo)".into();
            s.done = 0;
            s.total = total.max(1);
        });
        for &i in &full {
            let e = cache.hashes.entry(ckey(&files[i])).or_default();
            if e.h.is_none() {
                let name = files[i].name.clone();
                self.set(|s| s.message = name);
                e.h = full_hash(Path::new(&files[i].path), &self.progress).ok();
            } else {
                self.progress.fetch_add(files[i].size, Ordering::Relaxed);
            }
            files[i].hash = e.h.clone();
        }

        self.set(|s| {
            s.phase = "Analizando".into();
            s.message.clear();
        });
        let report = analyze(&files, &mut cache.known_groups);
        let live: HashSet<String> = files.iter().map(ckey).collect();
        cache.hashes.retain(|k, _| live.contains(k));
        let t = now();
        cache.last_scan = Some(t);
        cache.save();
        *self.files.lock().unwrap() = files;
        *self.report.lock().unwrap() = Some(report);
        *self.last_scan.lock().unwrap() = Some(t);
        self.set(|s| {
            s.running = false;
            s.phase = "Listo".into();
        });
    }

    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "root": self.root.to_string_lossy(),
            "last_scan": *self.last_scan.lock().unwrap(),
            "files": *self.files.lock().unwrap(),
            "report": *self.report.lock().unwrap(),
        })
    }

    // -------------------------------------------------------------- cuarentena
    fn log_path(&self) -> PathBuf {
        self.root.join(QUARANTINE).join(LOG_NAME)
    }
    fn read_log(&self) -> Vec<LogEntry> {
        std::fs::read_to_string(self.log_path())
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }
    fn write_log(&self, log: &[LogEntry]) {
        let p = self.log_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_string_pretty(log).unwrap());
    }

    pub fn quarantine(&self, ids: &[usize]) -> (Vec<String>, Vec<String>) {
        let mut log = self.read_log();
        let (mut moved, mut errors) = (vec![], vec![]);
        let files = self.files.lock().unwrap().clone();
        for &i in ids {
            let Some(f) = files.get(i) else { continue };
            let src = Path::new(&f.path);
            if !src.exists() {
                errors.push(format!("No existe: {}", f.rel));
                continue;
            }
            let mut dest = self.root.join(QUARANTINE).join(&f.rel);
            let _ = std::fs::create_dir_all(dest.parent().unwrap());
            let stem = dest.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let mut n = 1;
            while dest.exists() {
                dest = dest.with_file_name(format!("{stem} ({n}){ext}"));
                n += 1;
            }
            match std::fs::rename(src, &dest) {
                Ok(()) => {
                    log.push(LogEntry { from: f.path.clone(), to: dest.to_string_lossy().into(), size: f.size, when: now() });
                    moved.push(f.rel.clone());
                }
                Err(e) => errors.push(format!("{}: {e}", f.rel)),
            }
        }
        self.write_log(&log);
        (moved, errors)
    }

    pub fn quarantined(&self) -> Vec<LogEntry> {
        self.read_log().into_iter().filter(|e| Path::new(&e.to).exists()).collect()
    }

    pub fn restore(&self, targets: &HashSet<String>) -> (Vec<String>, Vec<String>) {
        let log = self.read_log();
        let (mut restored, mut errors) = (vec![], vec![]);
        for e in log.iter().filter(|e| targets.contains(&e.to)) {
            if Path::new(&e.from).exists() {
                errors.push(format!("Ya existe un archivo en {}", e.from));
                continue;
            }
            let _ = std::fs::create_dir_all(Path::new(&e.from).parent().unwrap());
            match std::fs::rename(&e.to, &e.from) {
                Ok(()) => restored.push(e.from.clone()),
                Err(err) => errors.push(err.to_string()),
            }
        }
        let log: Vec<_> = log.into_iter().filter(|e| Path::new(&e.to).exists()).collect();
        self.write_log(&log);
        (restored, errors)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub from: String,
    pub to: String,
    pub size: u64,
    pub when: f64,
}

// ------------------------------------------------------------------ análisis
fn group_id(kind: &str, members: &[&RomFile]) -> String {
    let mut rels: Vec<&str> = members.iter().map(|m| m.rel.as_str()).collect();
    rels.sort();
    let s = format!("{kind}:{}", rels.join("|"));
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(s.as_bytes()))[..12].to_string()
}

fn mk_group(kind: &str, mut members: Vec<&RomFile>, label: String) -> Group {
    members.sort_by(|a, b| {
        (&b.version, b.mtime).partial_cmp(&(&a.version, a.mtime)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut keep = members[0].id;
    if kind == "exact" {
        keep = members
            .iter()
            .max_by(|a, b| {
                let sc = |f: &RomFile| {
                    let ok = system_exts(&f.system.to_lowercase()).is_some_and(|e| e.contains(&f.ext.as_str()));
                    (ok, f.tags.len(), f.name.chars().count())
                };
                sc(a).cmp(&sc(b)).then(a.mtime.partial_cmp(&b.mtime).unwrap_or(std::cmp::Ordering::Equal))
            })
            .unwrap()
            .id;
    }
    let total: u64 = members.iter().map(|m| m.size).sum();
    let ksize = members.iter().find(|m| m.id == keep).unwrap().size;
    Group {
        id: group_id(kind, &members),
        kind: kind.into(),
        label,
        system: members[0].system.clone(),
        keep: Some(keep),
        members: members.iter().map(|m| m.id).collect(),
        wasted: total - ksize,
        new: false,
        note: None,
    }
}

fn analyze(files: &[RomFile], known_groups: &mut Vec<String>) -> Report {
    let mut groups: Vec<Group> = Vec::new();

    let mut by_hash: BTreeMap<&str, Vec<&RomFile>> = BTreeMap::new();
    for f in files {
        if let Some(h) = &f.hash {
            by_hash.entry(h.as_str()).or_default().push(f);
        }
    }
    for g in by_hash.into_values().filter(|g| g.len() > 1) {
        let discs: HashSet<&str> = g.iter().map(|m| m.disc.as_str()).collect();
        let label = g[0].title.clone();
        let mut gr = mk_group("exact", g, label);
        if discs.len() > 1 && !discs.contains("") {
            gr.note = Some(
                "Discos distintos con contenido idéntico: uno de ellos es una copia errónea. \
                 No borres ninguno; consigue el disco correcto."
                    .into(),
            );
            gr.keep = None;
            gr.wasted = 0;
        }
        groups.push(gr);
    }

    // Mismo juego (título normalizado y disco) en el mismo sistema con contenido distinto:
    // revisiones, regiones, traducciones o hacks. Se muestran aparte y sin copia recomendada,
    // porque solo el usuario sabe cuál quiere conservar.
    let exact_sets: Vec<HashSet<usize>> = groups.iter().map(|g| g.members.iter().copied().collect()).collect();
    let mut by_title: BTreeMap<(String, &str, &str), Vec<&RomFile>> = BTreeMap::new();
    for f in files {
        if f.ext.is_empty() || JUNK_EXTS.contains(&f.ext.as_str()) {
            continue;
        }
        by_title.entry((f.system.to_lowercase(), f.key.as_str(), f.disc.as_str())).or_default().push(f);
    }
    for ((_, _, disc), g) in by_title.into_iter().filter(|(_, g)| g.len() > 1) {
        let ids: HashSet<usize> = g.iter().map(|m| m.id).collect();
        if exact_sets.iter().any(|s| ids.is_subset(s)) {
            continue;
        }
        let label = if disc.is_empty() { g[0].title.clone() } else { format!("{} (Disco {disc})", g[0].title) };
        let mut gr = mk_group("version", g, label);
        gr.keep = None;
        gr.wasted = 0;
        groups.push(gr);
    }

    // avisos
    let mut warnings = Vec::new();
    for f in files {
        let sys = f.system.to_lowercase();
        let w = |kind: &str, msg: String| Warning { file: f.id, kind: kind.into(), msg };
        if f.ext.is_empty() {
            warnings.push(w("sin_extension", "Archivo sin extensión (¿nombre mal escrito?)".into()));
        } else if JUNK_EXTS.contains(&f.ext.as_str()) {
            warnings.push(w("no_rom", format!("No es una ROM ({})", f.ext)));
        } else if let Some(exts) = system_exts(&sys) {
            if !exts.contains(&f.ext.as_str()) && !GENERIC_EXTS.contains(&f.ext.as_str()) {
                let owners = ext_owners(&f.ext);
                if owners.is_empty() {
                    warnings.push(w("ext_rara", format!("Extensión poco habitual para {}: {}", f.system, f.ext)));
                } else {
                    let nice = owners.iter().map(|o| title_case(o)).collect::<Vec<_>>().join(", ");
                    warnings.push(w("mal_ubicado", format!("Extensión {} es de {nice}, no de {}", f.ext, f.system)));
                }
            } else if f.size == 0 {
                warnings.push(w("vacio", "Archivo vacío (0 bytes)".into()));
            }
        }
    }
    let mut multi: BTreeMap<(&str, &str), HashSet<u32>> = BTreeMap::new();
    for f in files {
        if let Ok(d) = f.disc.parse::<u32>() {
            multi.entry((f.system.as_str(), f.key.as_str())).or_default().insert(d);
        }
    }
    for ((system, key), discs) in multi {
        let max = *discs.iter().max().unwrap();
        let missing: Vec<String> = (1..=max).filter(|d| !discs.contains(d)).map(|d| d.to_string()).collect();
        if !missing.is_empty() {
            let f = files.iter().find(|x| x.system == system && x.key == key && !x.disc.is_empty()).unwrap();
            warnings.push(Warning {
                file: f.id,
                kind: "disco_falta".into(),
                msg: format!("Juego multidisco incompleto: falta(n) disco(s) {}", missing.join(", ")),
            });
        }
    }

    let known: HashSet<&String> = known_groups.iter().collect();
    for g in groups.iter_mut() {
        g.new = !known.is_empty() && !known.contains(&g.id);
    }
    let mut ids: Vec<String> = groups.iter().map(|g| g.id.clone()).collect();
    ids.sort();
    *known_groups = ids;
    Report { groups, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombres() {
        let p = parse_name("Synthetic Adventure (Spanish 1.1).cso");
        assert_eq!((p.key.as_str(), p.version.clone()), ("synthetic adventure", vec![1, 1]));
        let p = parse_name("Rival Schools - United by Fate (Arcade Disc).chd");
        assert_eq!(p.disc, "Arcade");
        let p = parse_name("Shenmue 2 (Disco 1).chd");
        assert_eq!((p.key.as_str(), p.disc.as_str()), ("shenmue 2", "1"));
        let p = parse_name("Tony Hawk's Pro Skater 2 v1.001 (2000)(Activision)(NTSC)(US)[!].chd");
        assert_eq!(p.version, vec![1, 1]);
        let p = parse_name("Melfand Stories (English v1.1a)[optional].sfc");
        assert_eq!(p.version, vec![1, 1, 1]);
        let p = parse_name("Profesor Layton y la Mascara de los Prodigios, El (Spain) (Rev 1).zcci");
        assert_eq!((p.key.as_str(), p.version.clone()), ("profesor layton y la mascara de los prodigios", vec![1]));
        let p = parse_name("Suikoden III (mtl 1.0.2).chd");
        assert_eq!(p.version, vec![1, 0, 2]);
        assert_eq!(parse_name("Corpse Party3ds").ext, "");
    }

    fn rom(id: usize, name: &str, hash: Option<&str>) -> RomFile {
        let p = parse_name(name);
        RomFile {
            id,
            name: name.into(),
            rel: format!("Nintendo SNES/{name}"),
            path: format!("C:/Roms/Nintendo SNES/{name}"),
            system: "Nintendo SNES".into(),
            size: 4,
            mtime: id as f64,
            title: p.title,
            key: p.key,
            disc: p.disc,
            version: p.version,
            version_txt: p.version_txt,
            tags: p.tags,
            flags: p.flags,
            ext: p.ext,
            hash: hash.map(str::to_owned),
        }
    }

    /// Los nombres parecidos (hacks, revisiones, traducciones) no forman grupo; solo el
    /// mismo contenido (hash completo) cuenta como duplicado.
    fn sorted(mut ids: Vec<usize>) -> Vec<usize> {
        ids.sort();
        ids
    }

    #[test]
    fn identicos_por_contenido_y_versiones_aparte() {
        let files = vec![
            rom(0, "Synthetic Quest.sfc", Some("aaa")),
            rom(1, "Synthetic Quest (Fan Hack v1.3).smc", Some("bbb")),
            rom(2, "Synthetic Quest (Rev 1).sfc", None),
            rom(3, "Synthetic Quest (Spanish 1.1).sfc", Some("ccc")),
            rom(4, "Otro Nombre Cualquiera.sfc", Some("aaa")),
        ];
        let report = analyze(&files, &mut Vec::new());
        assert_eq!(report.groups.len(), 2);
        let exact = report.groups.iter().find(|g| g.kind == "exact").unwrap();
        assert_eq!(sorted(exact.members.clone()), vec![0, 4]);
        assert!(exact.keep.is_some());
        let version = report.groups.iter().find(|g| g.kind == "version").unwrap();
        assert_eq!(sorted(version.members.clone()), vec![0, 1, 2, 3]);
        assert_eq!(version.keep, None, "las versiones no recomiendan ninguna copia");
        assert_eq!(version.wasted, 0);
    }

    #[test]
    fn versiones_con_puntuacion_distinta_y_discos_separados() {
        let files = vec![
            rom(0, "Synthetic Saga - Black 2.sfc", Some("aaa")),
            rom(1, "Synthetic Saga Black 2.sfc", Some("bbb")),
            rom(2, "Synthetic Epic (Disc 1).sfc", None),
            rom(3, "Synthetic Epic (Disc 2).sfc", None),
            rom(4, "Synthetic Twin.sfc", Some("ccc")),
            rom(5, "Synthetic Twin (USA).sfc", Some("ccc")),
        ];
        let report = analyze(&files, &mut Vec::new());
        let kinds: Vec<(&str, Vec<usize>)> =
            report.groups.iter().map(|g| (g.kind.as_str(), sorted(g.members.clone()))).collect();
        // Título igual salvo puntuación: versión. Discos distintos: nada. Idénticos con el
        // mismo título: solo el grupo exacto, sin repetirlo como versión.
        assert_eq!(kinds, vec![("exact", vec![4, 5]), ("version", vec![0, 1])]);
    }
}
