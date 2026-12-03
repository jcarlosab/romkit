//! Detección de guardados (partidas in-game y save states) en las carpetas configuradas.
//! Todo es de solo lectura.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Partida guardada por el propio juego (SRAM, tarjeta de memoria, SAVEDATA...).
    Partida,
    /// Save state del emulador.
    Estado,
}

impl Kind {
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Partida => "Partida",
            Kind::Estado => "Estado",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Save {
    pub path: PathBuf,
    /// Carpeta configurada en la que se encontró.
    pub root: PathBuf,
    pub is_dir: bool,
    pub kind: Kind,
    pub emulator: String,
    /// Sistemas posibles (nombres de carpeta de G:\Roms). Vacío = desconocido.
    pub systems: Vec<String>,
    /// Título del juego extraído del guardado (nombre de archivo o cabecera).
    pub title: String,
    /// Identificador interno (código de juego, ID de título...) en minúsculas sin guiones.
    pub game_id: Option<String>,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub files: usize,
}

const PS1: &str = "Sony PlayStation";
const PS2: &str = "Sony PlayStation 2";
const PSP: &str = "Sony PSP";
const GC: &str = "Nintendo GameCube";
const N3DS: &str = "Nintendo 3DS";
const NDS: &str = "Nintendo DS";
const N64: &str = "Nintendo 64";
const GBA: &str = "Nintendo GBA";
const GB: &str = "Nintendo GB";
const GBC: &str = "Nintendo GBC";
const DC: &str = "Sega Dreamcast";

fn sv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Carpetas que nunca contienen guardados (texturas, cachés...).
const SKIP_DIRS: &[&str] = &[
    "textures", "cache", "shaders", "covers", "screenshots", "bios", "cheats", "resources", "gameicons", "logs",
    "texture", "dump", "load", "shadercache", "inputprofiles", "patches", "videos", "subchannels", "system", "plugins",
    "extdata", "sysdata", "private",
];

const SAVE_EXT: &[&str] = &[
    "sav", "srm", "eep", "fla", "sra", "mpk", "dsv", "mcr", "mcd", "mc", "mcs", "ps2", "gci", "vmu", "bkr", "bcr", "rtc",
    "nv", "duckstation", "vmp", "psv", "max", "sps", "xps",
];

fn is_state_ext(ext: &str) -> bool {
    matches!(ext, "state" | "ppst" | "p2s" | "auto" | "sstate" | "dst" | "mst")
        || (ext.len() == 3 && (ext.starts_with("ss") || ext.starts_with("st") || ext.starts_with("ml")) && ext.as_bytes()[2].is_ascii_digit())
        || (ext.starts_with("state") && ext[5..].chars().all(|c| c.is_ascii_digit()))
        || (ext.len() == 3 && ext.starts_with('s') && ext[1..].chars().all(|c| c.is_ascii_digit()))
}

pub fn scan_saves(dirs: &[PathBuf], exclude: &[PathBuf]) -> Vec<Save> {
    let excl: Vec<String> = exclude.iter().map(|p| crate::config::link_key(p)).collect();
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for root in dirs {
        let mut it = walkdir::WalkDir::new(root).into_iter();
        while let Some(entry) = it.next() {
            let Ok(e) = entry else { continue };
            let p = e.path();
            let key = crate::config::link_key(p);
            if excl.iter().any(|x| key.starts_with(x.as_str())) {
                if e.file_type().is_dir() {
                    it.skip_current_dir();
                }
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let lname = name.to_lowercase();
            if e.file_type().is_dir() {
                if e.depth() > 0 && SKIP_DIRS.contains(&lname.as_str()) {
                    it.skip_current_dir();
                    continue;
                }
                if let Some(s) = dir_unit(p, root) {
                    if seen.insert(key) {
                        out.push(s);
                    }
                    it.skip_current_dir();
                }
                continue;
            }
            if !e.file_type().is_file() {
                continue;
            }
            if let Some(s) = file_unit(p, root) {
                if seen.insert(key) {
                    out.push(s);
                }
            }
        }
    }
    out
}

fn path_lower(p: &Path) -> String {
    p.to_string_lossy().to_lowercase().replace('/', "\\")
}

fn emulator_from_path(lp: &str) -> &'static str {
    for (needle, name) in [
        ("duckstation", "DuckStation"),
        ("ppsspp", "PPSSPP"),
        ("pcsx2", "PCSX2"),
        ("dolphin", "Dolphin"),
        ("primehack", "Dolphin"),
        ("azahar", "Azahar"),
        ("citra", "Citra"),
        ("lime3ds", "Lime3DS"),
        ("melonds", "melonDS"),
        ("mgba", "mGBA"),
        ("retroarch", "RetroArch"),
        ("flycast", "Flycast"),
        ("vita3k", "Vita3K"),
        ("desmume", "DeSmuME"),
    ] {
        if lp.contains(needle) {
            return name;
        }
    }
    "?"
}

/// Sistemas probables según el emulador / núcleo que aparece en la ruta.
fn systems_from_path(lp: &str) -> Vec<String> {
    let rules: &[(&str, &[&str])] = &[
        ("duckstation", &[PS1]),
        ("swanstation", &[PS1]),
        ("beetle psx", &[PS1]),
        ("pcsx-rearmed", &[PS1]),
        ("pcsx2", &[PS2]),
        ("ppsspp", &[PSP]),
        ("dolphin", &[GC]),
        ("azahar", &[N3DS]),
        ("citra", &[N3DS]),
        ("lime3ds", &[N3DS]),
        ("melonds", &[NDS]),
        ("desmume", &[NDS]),
        ("mupen64", &[N64]),
        ("parallel n64", &[N64]),
        ("mgba", &[GBA, GB, GBC]),
        ("gpsp", &[GBA]),
        ("vba", &[GBA]),
        ("gambatte", &[GB, GBC]),
        ("sameboy", &[GB, GBC]),
        ("gearboy", &[GB, GBC]),
        ("snes9x", &["Nintendo SNES"]),
        ("bsnes", &["Nintendo SNES"]),
        ("nestopia", &["Nintendo NES"]),
        ("fceumm", &["Nintendo NES"]),
        ("mesen", &["Nintendo NES"]),
        ("genesis plus gx", &["Sega Mega Drive", "Sega Master System", "Sega Game Gear", "Sega Mega CD"]),
        ("picodrive", &["Sega Mega Drive", "Sega 32x", "Sega Mega CD", "Sega Master System"]),
        ("beetle saturn", &["Sega Saturn"]),
        ("yabause", &["Sega Saturn"]),
        ("kronos", &["Sega Saturn"]),
        ("flycast", &[DC]),
        ("finalburn", &["Arcade", "SNK Neo Geo CD"]),
        ("neocd", &["SNK Neo Geo CD"]),
    ];
    for (needle, sys) in rules {
        if lp.contains(needle) {
            return sv(sys);
        }
    }
    Vec::new()
}

fn systems_from_ext(ext: &str) -> Vec<String> {
    match ext {
        "eep" | "fla" | "sra" | "mpk" => sv(&[N64]),
        "dsv" => sv(&[NDS]),
        "mcr" | "mcd" | "mc" | "mcs" | "vmp" | "psv" => sv(&[PS1]),
        "ps2" | "p2s" | "max" | "xps" | "sps" => sv(&[PS2]),
        "gci" => sv(&[GC]),
        "vmu" => sv(&[DC]),
        "ppst" => sv(&[PSP]),
        "bkr" | "bcr" => sv(&["Sega Saturn"]),
        _ => Vec::new(),
    }
}

fn dir_size(p: &Path) -> (u64, usize, Option<SystemTime>) {
    let mut size = 0;
    let mut n = 0;
    let mut newest: Option<SystemTime> = None;
    for e in walkdir::WalkDir::new(p).into_iter().filter_map(|e| e.ok()) {
        if e.file_type().is_file() {
            if let Ok(m) = e.metadata() {
                size += m.len();
                n += 1;
                if let Ok(t) = m.modified() {
                    newest = Some(newest.map_or(t, |x| x.max(t)));
                }
            }
        }
    }
    (size, n, newest)
}

/// Guardados que son una carpeta completa (PSP SAVEDATA, 3DS, Vita, memcards de PCSX2 en carpeta).
fn dir_unit(p: &Path, root: &Path) -> Option<Save> {
    let lp = path_lower(p);
    let name = p.file_name()?.to_string_lossy().to_string();
    let parent = p.parent().and_then(|x| x.file_name()).map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mk = |emulator: &str, systems: Vec<String>, title: String, game_id: Option<String>| {
        let (size, files, modified) = dir_size(p);
        Some(Save {
            path: p.to_path_buf(),
            root: root.to_path_buf(),
            is_dir: true,
            kind: Kind::Partida,
            emulator: emulator.to_string(),
            systems,
            title,
            game_id,
            size,
            modified,
            files,
        })
    };

    // PSP / Vita: <...>\SAVEDATA\<CODIGO...>  o  ux0\user\00\savedata\<TITLEID>
    if parent == "savedata" {
        let code: String = name.chars().take(9).collect::<String>().to_lowercase();
        let sfo = p.join("PARAM.SFO");
        if sfo.exists() || !lp.contains("vita3k") {
            let title = read_sfo_title(&sfo).unwrap_or_else(|| name.clone());
            let emu = emulator_from_path(&lp);
            return mk(if emu == "?" { "PPSSPP" } else { emu }, sv(&[PSP]), title, Some(code));
        }
        return mk("Vita3K", sv(&["Sony PS Vita"]), name.clone(), Some(code));
    }
    // 3DS: ...\title\<8 hex>\<8 hex>
    let grand = p.parent().and_then(|x| x.parent()).and_then(|x| x.file_name()).map(|x| x.to_string_lossy().to_lowercase());
    if grand.as_deref() == Some("title") && parent.len() == 8 && name.len() == 8 && is_hex(&parent) && is_hex(&name) {
        if !p.join("data").exists() {
            return None;
        }
        let id = format!("{}{}", parent, name.to_lowercase());
        let emu = emulator_from_path(&lp);
        return mk(if emu == "?" { "Azahar" } else { emu }, sv(&[N3DS]), format!("3DS {id}"), Some(id));
    }
    // PCSX2: memory card en carpeta (Mcd001.ps2 como directorio)
    if name.to_lowercase().ends_with(".ps2") && p.join("_pcsx2_superblock").exists() {
        return mk("PCSX2", sv(&[PS2]), name.trim_end_matches(".ps2").to_string(), None);
    }
    None
}

fn is_hex(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_hexdigit())
}

fn file_unit(p: &Path, root: &Path) -> Option<Save> {
    let lp = path_lower(p);
    let fname = p.file_name()?.to_string_lossy().to_string();
    let lname = fname.to_lowercase();
    let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    if lname == "load_undo.ppst" || lname.ends_with(".undo.ppst") {
        // Copias de "deshacer" automáticas de PPSSPP: las mostramos como estados también
    }
    let meta = std::fs::metadata(p).ok()?;
    let mut kind;
    if is_state_ext(&ext) || lname.ends_with(".state.auto") {
        kind = Kind::Estado;
    } else if SAVE_EXT.contains(&ext.as_str()) {
        kind = Kind::Partida;
    } else if ext == "raw" && lname.starts_with("memorycard") {
        kind = Kind::Partida;
    } else if ext == "bin" && lname.starts_with("vmu_save") {
        kind = Kind::Partida;
    } else {
        return None;
    }
    let emu = emulator_from_path(&lp).to_string();
    let mut systems = systems_from_path(&lp);
    if systems.is_empty() {
        systems = systems_from_ext(&ext);
    }
    let stem = strip_save_suffix(&fname);
    let mut title = stem.clone();
    let mut game_id = None;

    match ext.as_str() {
        // DuckStation: estado con cabecera "DUCC" (título en 0x08, código en 0x88)
        "sav" if header(p, 4).as_deref() == Some(b"DUCC") => {
            kind = Kind::Estado;
            if let Some(h) = read_prefix(p, 0xA8) {
                title = cstr(&h[0x08..0x88]);
                game_id = Some(clean_id(&cstr(&h[0x88..0xA8])));
            }
            systems = sv(&[PS1]);
        }
        // PPSSPP: título en 0x30, código al inicio del nombre de archivo
        "ppst" => {
            if let Some(h) = read_prefix(p, 0xB0) {
                let t = cstr(&h[0x30..0xB0]);
                if !t.is_empty() {
                    title = t;
                }
            }
            game_id = Some(fname.chars().take(9).collect::<String>().to_lowercase());
            if lname.starts_with("load_undo") {
                game_id = None;
                title = "PPSSPP: deshacer última carga".into();
            }
        }
        // Dolphin: GALE01.s01
        e if e.len() == 3 && e.starts_with('s') && emu == "Dolphin" => {
            game_id = Some(stem.to_lowercase());
        }
        // GCI: ID del juego en los 6 primeros bytes
        "gci" => {
            if let Some(h) = read_prefix(p, 0x28) {
                game_id = Some(String::from_utf8_lossy(&h[0..6]).to_lowercase());
                let t = cstr(&h[0x08..0x28]);
                if !t.is_empty() {
                    title = t;
                }
            }
        }
        // PCSX2: "SLUS-20062 (ABCD1234).01.p2s"
        "p2s" => {
            let code = stem.split(' ').next().unwrap_or("").to_string();
            game_id = Some(clean_id(&code));
        }
        _ => {}
    }
    // Tarjetas de memoria por juego de DuckStation/PCSX2: "Título_1.mcd"
    if matches!(ext.as_str(), "mcd" | "mcr" | "ps2") {
        if let Some((t, n)) = title.rsplit_once('_') {
            if n.chars().all(|c| c.is_ascii_digit()) {
                title = t.to_string();
            }
        }
        if title.to_lowercase().starts_with("shared_card") || title.to_lowercase().starts_with("mcd00") {
            title = format!("Tarjeta compartida ({fname})");
        }
    }
    if emu == "DuckStation" && kind == Kind::Estado && game_id.is_none() {
        // "SLUS-00402_resume.sav" en un formato antiguo
        let code = stem.split('_').next().unwrap_or("");
        if code.len() >= 9 && code.contains('-') {
            game_id = Some(clean_id(code));
        }
    }
    Some(Save {
        path: p.to_path_buf(),
        root: root.to_path_buf(),
        is_dir: false,
        kind,
        emulator: emu,
        systems,
        title,
        game_id,
        size: meta.len(),
        modified: meta.modified().ok(),
        files: 1,
    })
}

/// "Juego.state1" -> "Juego", "Juego.state.auto" -> "Juego", "Juego (USA).srm" -> "Juego (USA)"
fn strip_save_suffix(fname: &str) -> String {
    let lower = fname.to_lowercase();
    for suf in [".state.auto"] {
        if lower.ends_with(suf) {
            return fname[..fname.len() - suf.len()].to_string();
        }
    }
    match fname.rfind('.') {
        Some(i) => fname[..i].to_string(),
        None => fname.to_string(),
    }
}

fn clean_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
}

fn header(p: &Path, n: usize) -> Option<Vec<u8>> {
    read_prefix(p, n)
}

fn read_prefix(p: &Path, n: usize) -> Option<Vec<u8>> {
    let mut f = File::open(p).ok()?;
    let mut buf = vec![0u8; n];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// Lee el campo TITLE de un PARAM.SFO de PSP.
pub fn read_sfo_title(path: &Path) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 20 || &data[0..4] != b"\0PSF" {
        return None;
    }
    let u32at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap()) as usize;
    let key_tab = u32at(8);
    let data_tab = u32at(12);
    let count = u32at(16);
    for i in 0..count {
        let e = 20 + i * 16;
        if e + 16 > data.len() {
            break;
        }
        let key_off = u16::from_le_bytes([data[e], data[e + 1]]) as usize;
        let len = u32at(e + 4);
        let off = u32at(e + 12);
        let ks = key_tab + key_off;
        let key = cstr(data.get(ks..(ks + 32).min(data.len()))?);
        if key == "TITLE" {
            let s = data_tab + off;
            return Some(cstr(data.get(s..s + len)?));
        }
    }
    None
}
