//! Verificación de ROMs contra bases de datos de volcados conocidos (DAT):
//! No-Intro (cartuchos) y Redump (discos), descargadas de libretro-database o importadas por el usuario.
//! Se compara el CRC32 + tamaño y el SHA1 del contenido.

use crate::romdups::RomFile;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

const RAW: &str = "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/";
const DAT_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// Carpeta de G:\Roms -> DATs (fuente/nombre) y extensiones que se pueden verificar.
fn dats_for(system: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match system.to_lowercase().as_str() {
        "nintendo nes" => (&["no-intro/Nintendo - Nintendo Entertainment System", "no-intro/Nintendo - Family Computer Disk System"], &["nes", "fds", "unh"]),
        "nintendo snes" => (&["no-intro/Nintendo - Super Nintendo Entertainment System", "no-intro/Nintendo - Satellaview"], &["sfc", "smc", "bs", "fig", "swc"]),
        "nintendo 64" => (&["no-intro/Nintendo - Nintendo 64"], &["z64", "n64", "v64"]),
        "nintendo gb" => (&["no-intro/Nintendo - Game Boy"], &["gb"]),
        "nintendo gbc" => (&["no-intro/Nintendo - Game Boy Color", "no-intro/Nintendo - Game Boy"], &["gbc", "gb"]),
        "nintendo gba" => (&["no-intro/Nintendo - Game Boy Advance"], &["gba"]),
        "nintendo ds" => (&["no-intro/Nintendo - Nintendo DS", "no-intro/Nintendo - Nintendo DSi"], &["nds", "dsi"]),
        "nintendo 3ds" => (&["no-intro/Nintendo - Nintendo 3DS"], &["3ds", "cci"]),
        "nintendo gamecube" => (&["redump/Nintendo - GameCube"], &["iso", "gcm"]),
        "sega master system" => (&["no-intro/Sega - Master System - Mark III"], &["sms"]),
        "sega game gear" => (&["no-intro/Sega - Game Gear"], &["gg"]),
        "sega mega drive" => (&["no-intro/Sega - Mega Drive - Genesis"], &["md", "gen", "bin"]),
        "sega 32x" => (&["no-intro/Sega - 32X"], &["32x", "bin"]),
        "sega dreamcast" => (&["redump/Sega - Dreamcast"], &["bin"]),
        "sega saturn" => (&["redump/Sega - Saturn"], &["bin", "iso"]),
        "sega mega cd" => (&["redump/Sega - Mega-CD - Sega CD"], &["bin", "iso"]),
        "snk neo geo cd" => (&["redump/SNK - Neo Geo CD"], &["bin", "iso"]),
        "sony playstation" => (&["redump/Sony - PlayStation"], &["bin", "iso"]),
        "sony playstation 2" => (&["redump/Sony - PlayStation 2"], &["iso", "bin"]),
        "sony psp" => (&["redump/Sony - PlayStation Portable"], &["iso", "cso"]),
        _ => (&[], &[]),
    }
}

// ------------------------------------------------------------------ DATs
#[derive(Clone, Debug)]
struct DatRom {
    game: String,
    file: String,
    source: String,
}

#[derive(Default)]
struct DatIndex {
    by_sha1: HashMap<String, DatRom>,
    by_crc: HashMap<(String, u64), DatRom>,
    /// Nombre normalizado -> nombre oficial (para decir a qué juego se parece una ROM que no coincide)
    by_name: HashMap<String, String>,
    games: usize,
}

impl DatIndex {
    fn lookup(&self, h: &Hashes) -> Option<&DatRom> {
        self.by_sha1.get(&h.sha1).or_else(|| self.by_crc.get(&(h.crc.clone(), h.size)))
    }
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">")
}

/// Lee un DAT en formato clrmamepro o XML (Logiqx) y lo añade al índice.
fn parse_dat(text: &str, source: &str, idx: &mut DatIndex) {
    static CMP_GAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)(?:^|\n)\s*(?:game|machine) \((.*?)\n\s*\)"#).unwrap());
    static CMP_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*name "((?:[^"\\]|\\.)*)""#).unwrap());
    static CMP_ROM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"rom \((.*?)\)\s*$"#).unwrap());
    static CMP_ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(\w+) ("[^"]*"|\S+)"#).unwrap());
    static XML_GAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)<(?:game|machine)\b[^>]*?\bname="([^"]*)"[^>]*>(.*?)</(?:game|machine)>"#).unwrap());
    static XML_ROM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<rom\b([^>]*?)/?>"#).unwrap());
    static XML_ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(\w+)="([^"]*)""#).unwrap());

    let mut add = |game: &str, attrs: HashMap<String, String>| {
        idx.by_name.entry(crate::normalize::normalize(game)).or_insert_with(|| game.to_string());
        let size = attrs.get("size").and_then(|s| s.parse::<u64>().ok());
        let rom = DatRom {
            game: game.to_string(),
            file: attrs.get("name").cloned().unwrap_or_default(),
            source: source.to_string(),
        };
        if let Some(sha) = attrs.get("sha1").filter(|s| s.len() == 40) {
            idx.by_sha1.entry(sha.to_lowercase()).or_insert_with(|| rom.clone());
        }
        if let (Some(crc), Some(size)) = (attrs.get("crc").filter(|s| s.len() == 8), size) {
            idx.by_crc.entry((crc.to_lowercase(), size)).or_insert(rom);
        }
    };

    if text.trim_start().starts_with('<') {
        for g in XML_GAME.captures_iter(text) {
            let game = xml_unescape(&g[1]);
            idx.games += 1;
            for r in XML_ROM.captures_iter(&g[2]) {
                let attrs = XML_ATTR.captures_iter(&r[1]).map(|a| (a[1].to_lowercase(), xml_unescape(&a[2]))).collect();
                add(&game, attrs);
            }
        }
    } else {
        for g in CMP_GAME.captures_iter(text) {
            let body = &g[1];
            let Some(name) = CMP_NAME.captures(body).map(|c| c[1].replace("\\\"", "\"")) else { continue };
            idx.games += 1;
            for line in body.lines() {
                if let Some(r) = CMP_ROM.captures(line.trim()) {
                    let attrs = CMP_ATTR
                        .captures_iter(&r[1])
                        .map(|a| (a[1].to_lowercase(), a[2].trim_matches('"').to_string()))
                        .collect();
                    add(&name, attrs);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ hashes
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Hashes {
    pub crc: String,
    pub sha1: String,
    pub size: u64,
}

struct Hasher {
    crc: crc32fast::Hasher,
    sha: sha1_smol::Sha1,
    size: u64,
}

impl Hasher {
    fn new() -> Self {
        Hasher { crc: crc32fast::Hasher::new(), sha: sha1_smol::Sha1::new(), size: 0 }
    }
    fn update(&mut self, b: &[u8]) {
        self.crc.update(b);
        self.sha.update(b);
        self.size += b.len() as u64;
    }
    fn finish(self) -> Hashes {
        Hashes { crc: format!("{:08x}", self.crc.finalize()), sha1: self.sha.digest().to_string(), size: self.size }
    }
}

/// Lee el archivo entero y devuelve (hash completo, hash sin cabecera si la hay).
/// - NES: cabecera iNES de 16 bytes. SNES: cabecera de copiador de 512 bytes.
/// - N64: .n64 (little endian) y .v64 (byte-swapped) se pasan a .z64 (big endian), el formato de No-Intro.
fn hash_plain(p: &Path, ext: &str, progress: &dyn Fn(u64)) -> std::io::Result<(Hashes, Option<Hashes>)> {
    let size = std::fs::metadata(p)?.len();
    let mut f = BufReader::with_capacity(1 << 20, File::open(p)?);
    let mut head = vec![0u8; 16.min(size as usize)];
    f.read_exact(&mut head)?;
    f.seek(SeekFrom::Start(0))?;
    let skip = match ext {
        "nes" if head.starts_with(b"NES\x1a") => 16,
        "fds" if head.starts_with(b"FDS\x1a") => 16,
        "sfc" | "smc" | "fig" | "swc" if size % 1024 == 512 => 512,
        _ => 0,
    };
    let swap = match ext {
        "v64" => 2,
        "n64" => 4,
        _ => 0,
    };
    let mut full = Hasher::new();
    let mut alt = if skip > 0 { Some(Hasher::new()) } else { None };
    let mut buf = vec![0u8; 4 << 20];
    let mut pos: u64 = 0;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let chunk = &mut buf[..n];
        if swap == 2 {
            for w in chunk.chunks_exact_mut(2) {
                w.swap(0, 1);
            }
        } else if swap == 4 {
            for w in chunk.chunks_exact_mut(4) {
                w.reverse();
            }
        }
        full.update(chunk);
        if let Some(a) = alt.as_mut() {
            let from = (skip as u64).saturating_sub(pos).min(n as u64) as usize;
            a.update(&chunk[from..]);
        }
        pos += n as u64;
        progress(n as u64);
    }
    Ok((full.finish(), alt.map(|a| a.finish())))
}

/// Descomprime un CSO (PSP) por completo y calcula el hash de la ISO resultante.
fn hash_cso(p: &Path, progress: &dyn Fn(u64)) -> std::io::Result<Hashes> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "CSO no válido");
    let mut f = File::open(p)?;
    let mut h = [0u8; 0x18];
    f.read_exact(&mut h)?;
    if &h[0..4] != b"CISO" {
        return Err(bad());
    }
    let total = u64::from_le_bytes(h[8..16].try_into().unwrap());
    let block = u32::from_le_bytes(h[16..20].try_into().unwrap()) as u64;
    let align = h[21] as u32;
    if block == 0 {
        return Err(bad());
    }
    let blocks = total.div_ceil(block) as usize;
    let mut raw_idx = vec![0u8; (blocks + 1) * 4];
    f.read_exact(&mut raw_idx)?;
    let idx: Vec<u32> = raw_idx.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let mut r = BufReader::with_capacity(1 << 20, f);
    let mut hs = Hasher::new();
    let mut raw = Vec::new();
    let mut out = Vec::with_capacity(block as usize);
    let mut cur: u64 = 0x18 + raw_idx.len() as u64;
    for i in 0..blocks {
        let a = idx[i];
        let pos = ((a & 0x7FFF_FFFF) as u64) << align;
        let end = ((idx[i + 1] & 0x7FFF_FFFF) as u64) << align;
        if pos != cur {
            r.seek(SeekFrom::Start(pos))?;
        }
        raw.resize(end.saturating_sub(pos) as usize, 0);
        r.read_exact(&mut raw)?;
        cur = end;
        let want = block.min(total - i as u64 * block) as usize;
        if a & 0x8000_0000 != 0 {
            hs.update(&raw[..want.min(raw.len())]);
        } else {
            out.clear();
            flate2::read::DeflateDecoder::new(&raw[..]).take(block).read_to_end(&mut out)?;
            hs.update(&out[..want.min(out.len())]);
        }
        progress(raw.len() as u64);
    }
    Ok(hs.finish())
}

// ------------------------------------------------------------------ resultados
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct CacheEntry {
    h: Hashes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alt: Option<Hashes>,
}

#[derive(Clone, Serialize)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub system: String,
    /// ok | modificada | desconocida | no_verificable | sin_dat | error
    pub status: String,
    pub official: Option<String>,
    pub dat_file: Option<String>,
    pub source: Option<String>,
    pub crc: Option<String>,
    pub sha1: Option<String>,
    pub note: String,
    /// Juego de la base de datos con el mismo nombre (cuando el contenido no coincide)
    pub similar: Option<String>,
}

#[derive(Clone, Serialize, Default)]
pub struct VStatus {
    pub running: bool,
    pub phase: String,
    pub done: u64,
    pub total: u64,
    pub message: String,
}

pub struct Verifier {
    pub status: Mutex<VStatus>,
    pub results: Mutex<Option<(f64, Vec<Item>)>>,
    pub dats: Mutex<Vec<Value>>,
}

fn base() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("GestorRoms")
}
fn dat_dir() -> PathBuf {
    base().join("dats")
}
pub fn own_dat_path(system: &str) -> PathBuf {
    dat_dir().join("propios").join(format!("{}.dat", system.replace(['\\', '/', ':'], "_")))
}
fn cache_path() -> PathBuf {
    base().join("verify_cache.json")
}
fn results_path() -> PathBuf {
    base().join("verify_results.json")
}

fn fetch_dat(rel: &str, force: bool) -> Result<String, String> {
    let p = dat_dir().join(format!("{rel}.dat"));
    let fresh = std::fs::metadata(&p)
        .and_then(|m| m.modified())
        .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() < DAT_MAX_AGE)
        .unwrap_or(false);
    if fresh && !force {
        if let Ok(t) = std::fs::read_to_string(&p) {
            return Ok(t);
        }
    }
    let url = format!(
        "{RAW}{}",
        rel.split('/').map(|s| s.replace(' ', "%20")).collect::<Vec<_>>().join("/") + ".dat"
    );
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).user_agent("gestor-roms/0.3").build();
    let downloaded: Result<String, String> = agent
        .get(&url)
        .call()
        .map_err(|e| e.to_string())
        .and_then(|r| r.into_string().map_err(|e| e.to_string()));
    match downloaded {
        Ok(t) if t.contains("game") => {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(&p, &t);
            Ok(t)
        }
        // Sin conexión o error: usamos la copia anterior si existe
        other => std::fs::read_to_string(&p).map_err(|_| match other {
            Err(e) => format!("No se pudo descargar {rel}: {e}"),
            _ => format!("{rel} está vacío"),
        }),
    }
}

impl Verifier {
    pub fn new() -> Arc<Verifier> {
        let results = std::fs::read_to_string(results_path())
            .ok()
            .and_then(|t| serde_json::from_str::<(f64, Vec<ItemDe>)>(&t).ok())
            .map(|(t, v)| (t, v.into_iter().map(Item::from).collect()));
        Arc::new(Verifier {
            status: Mutex::new(VStatus { phase: "idle".into(), ..Default::default() }),
            results: Mutex::new(results),
            dats: Mutex::new(vec![]),
        })
    }

    pub fn data(&self) -> Value {
        let r = self.results.lock().unwrap();
        json!({
            "status": *self.status.lock().unwrap(),
            "when": r.as_ref().map(|x| x.0),
            "items": r.as_ref().map(|x| x.1.clone()).unwrap_or_default(),
            "dats": *self.dats.lock().unwrap(),
            "dat_dir": dat_dir().to_string_lossy(),
        })
    }

    pub fn start(self: &Arc<Self>, files: Vec<RomFile>, include_cso: bool, refresh: bool) -> Result<(), String> {
        {
            let mut s = self.status.lock().unwrap();
            if s.running {
                return Err("Ya hay una verificación en curso".into());
            }
            *s = VStatus { running: true, phase: "Preparando".into(), ..Default::default() };
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.run(files, include_cso, refresh)));
            let mut s = me.status.lock().unwrap();
            s.running = false;
            s.phase = "Listo".into();
            s.message = match r {
                Ok(Ok(m)) => m,
                Ok(Err(e)) => e,
                Err(_) => "Fallo inesperado durante la verificación".into(),
            };
        });
        Ok(())
    }

    fn set(&self, f: impl FnOnce(&mut VStatus)) {
        f(&mut self.status.lock().unwrap());
    }

    fn run(&self, files: Vec<RomFile>, include_cso: bool, refresh: bool) -> Result<String, String> {
        // 1) Qué se puede verificar
        let mut todo: Vec<(&RomFile, &'static str)> = Vec::new();
        let mut items: Vec<Item> = Vec::new();
        let mut systems_needed: Vec<String> = Vec::new();
        for f in &files {
            let ext = f.ext.trim_start_matches('.').to_lowercase();
            let (dats, exts) = dats_for(&f.system);
            let own = own_dat_path(&f.system).exists();
            let mut it = Item {
                path: f.path.clone(),
                name: f.name.clone(),
                system: f.system.clone(),
                status: String::new(),
                official: None,
                dat_file: None,
                source: None,
                crc: None,
                sha1: None,
                note: String::new(),
                similar: None,
            };
            if dats.is_empty() && !own {
                it.status = "sin_dat".into();
                it.note = "No hay base de datos para este sistema (puedes importar un DAT)".into();
            } else if ext == "cso" && exts.contains(&"cso") && !include_cso {
                it.status = "no_verificable".into();
                it.note = "CSO comprimido: activa «Incluir CSO» para descomprimirlo y verificarlo (lento)".into();
            } else if !exts.contains(&ext.as_str()) && !(own && !["chd", "7z", "zip", "rar", "rvz", "cdi", "zcci", "zso", "cue", "m3u"].contains(&ext.as_str())) {
                it.status = "no_verificable".into();
                it.note = match ext.as_str() {
                    "chd" => "CHD: la base de datos tiene el hash de las pistas originales, no del CHD".into(),
                    "7z" | "zip" | "rar" => "Comprimido: descomprímelo para poder verificarlo".into(),
                    "rvz" | "zcci" | "cdi" | "zso" => format!("Formato {ext} comprimido o convertido: no comparable con la base de datos"),
                    "cue" | "m3u" => "Índice de pistas: se verifican los .bin".into(),
                    _ => format!("Extensión .{ext} no verificable"),
                };
            } else {
                todo.push((f, if ext == "cso" { "cso" } else { "plain" }));
                if !systems_needed.contains(&f.system) {
                    systems_needed.push(f.system.clone());
                }
                it.status = "pendiente".into();
            }
            items.push(it);
        }

        // 2) DATs de los sistemas necesarios
        let mut idx: HashMap<String, DatIndex> = HashMap::new();
        let mut dat_info = Vec::new();
        for (i, sys) in systems_needed.iter().enumerate() {
            self.set(|s| {
                s.phase = "Descargando bases de datos".into();
                s.message = sys.clone();
                s.done = i as u64;
                s.total = systems_needed.len() as u64;
            });
            let mut ix = DatIndex::default();
            let mut sources = vec![];
            let own = own_dat_path(sys);
            if let Ok(t) = std::fs::read_to_string(&own) {
                parse_dat(&t, "propio", &mut ix);
                sources.push("DAT propio".to_string());
            }
            for rel in dats_for(sys).0 {
                match fetch_dat(rel, refresh) {
                    Ok(t) => {
                        let src = if rel.starts_with("redump") { "Redump" } else { "No-Intro" };
                        parse_dat(&t, src, &mut ix);
                        sources.push(rel.split('/').nth(1).unwrap_or(rel).to_string());
                    }
                    Err(e) => sources.push(format!("⚠ {e}")),
                }
            }
            dat_info.push(json!({"system": sys, "sources": sources, "games": ix.games}));
            idx.insert(sys.clone(), ix);
        }
        *self.dats.lock().unwrap() = dat_info;

        // 3) Hashes (con caché)
        let mut cache: HashMap<String, CacheEntry> = std::fs::read_to_string(cache_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let total: u64 = todo.iter().map(|(f, _)| f.size).sum();
        self.set(|s| {
            s.phase = "Calculando CRC32 y SHA1".into();
            s.done = 0;
            s.total = total.max(1);
        });
        let done = std::sync::atomic::AtomicU64::new(0);
        let progress = |n: u64| {
            let d = done.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
            self.status.lock().unwrap().done = d;
        };
        let mut hashed: HashMap<String, Result<CacheEntry, String>> = HashMap::new();
        for (f, kind) in &todo {
            let key = format!("{}|{}|{}", f.path, f.size, f.mtime as i64);
            if let Some(c) = cache.get(&key) {
                progress(f.size);
                hashed.insert(f.path.clone(), Ok(c.clone()));
                continue;
            }
            let name = f.name.clone();
            self.set(|s| s.message = name);
            let ext = f.ext.trim_start_matches('.').to_lowercase();
            let r = if *kind == "cso" {
                hash_cso(Path::new(&f.path), &progress).map(|h| CacheEntry { h, alt: None })
            } else {
                hash_plain(Path::new(&f.path), &ext, &progress).map(|(h, alt)| CacheEntry { h, alt })
            };
            match r {
                Ok(c) => {
                    cache.insert(key, c.clone());
                    hashed.insert(f.path.clone(), Ok(c));
                }
                Err(e) => {
                    hashed.insert(f.path.clone(), Err(e.to_string()));
                }
            }
        }
        let live: std::collections::HashSet<String> =
            files.iter().map(|f| format!("{}|{}|{}", f.path, f.size, f.mtime as i64)).collect();
        cache.retain(|k, _| live.contains(k));
        let _ = std::fs::create_dir_all(base());
        let _ = std::fs::write(cache_path(), serde_json::to_string(&cache).unwrap());

        // 4) Comparar
        let flags: HashMap<&str, &RomFile> = files.iter().map(|f| (f.path.as_str(), f)).collect();
        let (mut ok, mut unk, mut modi, mut dif) = (0, 0, 0, 0);
        for it in items.iter_mut().filter(|i| i.status == "pendiente") {
            match hashed.get(&it.path) {
                Some(Ok(c)) => {
                    it.crc = Some(c.h.crc.clone());
                    it.sha1 = Some(c.h.sha1.clone());
                    let ix = &idx[&it.system];
                    let hit = ix.lookup(&c.h).map(|d| (d, false)).or_else(|| c.alt.as_ref().and_then(|a| ix.lookup(a)).map(|d| (d, true)));
                    if let Some((d, headerless)) = hit {
                        ok += 1;
                        it.status = "ok".into();
                        it.official = Some(d.game.clone());
                        it.dat_file = Some(d.file.clone());
                        it.source = Some(d.source.clone());
                        let stem = |s: &str| s.rsplit_once('.').map(|x| x.0.to_string()).unwrap_or(s.to_string());
                        if stem(&it.name) != stem(&d.file) {
                            it.note = "Volcado correcto con otro nombre".into();
                        }
                        if headerless {
                            it.note = format!("{}{}", if it.note.is_empty() { "" } else { "; " }, "coincide sin la cabecera");
                        }
                    } else {
                        let f = flags.get(it.path.as_str());
                        let title = f.map(|f| f.title.as_str()).unwrap_or(&it.name);
                        it.similar = ix.by_name.get(&crate::normalize::normalize(title)).cloned();
                        let modified = f.is_some_and(|f| {
                            crate::cheats::is_hack(&f.name)
                                || f.flags.iter().any(|x| x.starts_with("Traducción") || x == "Hack" || x == "Undub" || x == "ES")
                        });
                        if modified {
                            modi += 1;
                            it.status = "modificada".into();
                            it.note = "Traducción, hack o parche: es normal que no esté en la base de datos".into();
                        } else if it.similar.is_some() {
                            dif += 1;
                            it.status = "distinta".into();
                            it.note = "El juego existe en la base de datos pero el contenido no coincide: probablemente traducido, parcheado, recortado o mal volcado".into();
                        } else {
                            unk += 1;
                            it.status = "desconocida".into();
                            it.note = "No aparece en la base de datos: homebrew, hack, juego de fans o versión no catalogada".into();
                        }
                    }
                }
                Some(Err(e)) => {
                    it.status = "error".into();
                    it.note = format!("No se pudo leer: {e}");
                }
                None => {
                    it.status = "error".into();
                }
            }
        }
        let when = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let _ = std::fs::write(results_path(), serde_json::to_string(&(when, &items)).unwrap());
        *self.results.lock().unwrap() = Some((when, items));
        Ok(format!("{ok} correctas, {dif} distintas al original, {modi} modificadas (traducciones o hacks), {unk} desconocidas"))
    }

    /// Importa un DAT propio (No-Intro/Redump oficial, clrmamepro o XML) para un sistema.
    pub fn import(&self, system: &str, file: &Path) -> Result<String, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("No se pudo leer el DAT: {e}"))?;
        let mut ix = DatIndex::default();
        parse_dat(&text, "propio", &mut ix);
        if ix.games == 0 {
            return Err("El archivo no parece un DAT (no tiene juegos)".into());
        }
        let p = own_dat_path(system);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, text).map_err(|e| e.to_string())?;
        Ok(format!("DAT importado para {system}: {} juegos. Vuelve a verificar para usarlo.", ix.games))
    }
}

// Deserialización de resultados guardados
#[derive(Deserialize)]
struct ItemDe {
    path: String,
    name: String,
    system: String,
    status: String,
    official: Option<String>,
    dat_file: Option<String>,
    source: Option<String>,
    crc: Option<String>,
    sha1: Option<String>,
    note: String,
    #[serde(default)]
    similar: Option<String>,
}
impl From<ItemDe> for Item {
    fn from(d: ItemDe) -> Item {
        Item {
            path: d.path,
            name: d.name,
            system: d.system,
            status: d.status,
            official: d.official,
            dat_file: d.dat_file,
            source: d.source,
            crc: d.crc,
            sha1: d.sha1,
            note: d.note,
            similar: d.similar,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dats() {
        let cmp = "clrmamepro (\n\tname \"X\"\n)\n\ngame (\n\tname \"Advance Wars (USA)\"\n\tregion \"USA\"\n\trom ( name \"Advance Wars (USA).gba\" size 8388608 crc 5AD0E571 sha1 ABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCD )\n)\n";
        let mut ix = DatIndex::default();
        parse_dat(cmp, "No-Intro", &mut ix);
        assert_eq!(ix.games, 1);
        let h = Hashes { crc: "5ad0e571".into(), sha1: "x".into(), size: 8388608 };
        assert_eq!(ix.lookup(&h).unwrap().game, "Advance Wars (USA)");
        let xml = r#"<?xml version="1.0"?><datafile><game name="Tetris (World) &amp; Co"><rom name="Tetris.gb" size="32768" crc="46df91ad" sha1="74591cc9501af93873f9a5d3eb12da12c0723bbc"/></game></datafile>"#;
        let mut ix = DatIndex::default();
        parse_dat(xml, "propio", &mut ix);
        let h = Hashes { crc: "0".into(), sha1: "74591cc9501af93873f9a5d3eb12da12c0723bbc".into(), size: 1 };
        assert_eq!(ix.lookup(&h).unwrap().game, "Tetris (World) & Co");
    }

    #[test]
    fn cabeceras() {
        let dir = std::env::temp_dir().join(format!("gr-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.nes");
        let mut data = b"NES\x1a".to_vec();
        data.extend_from_slice(&[0u8; 12]);
        data.extend_from_slice(b"PRGDATA");
        std::fs::write(&p, &data).unwrap();
        let (full, alt) = hash_plain(&p, "nes", &|_| {}).unwrap();
        assert_eq!(full.size, 23);
        let alt = alt.unwrap();
        assert_eq!(alt.size, 7);
        assert_eq!(alt.crc, format!("{:08x}", crc32fast::hash(b"PRGDATA")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
