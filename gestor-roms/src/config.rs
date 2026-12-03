//! Configuración persistente (%APPDATA%\GestorGuardados\config.json).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    /// Carpeta raíz de las ROMs (una subcarpeta por sistema).
    pub roms_root: PathBuf,
    /// Carpetas donde buscar guardados.
    pub save_dirs: Vec<PathBuf>,
    /// Carpeta donde se guardan las copias de seguridad versionadas.
    pub backup_dir: PathBuf,
    /// Carpeta de cuarentena: todo lo que se "quita" se mueve aquí, nunca se borra.
    pub quarantine_dir: PathBuf,
    /// Asociaciones manuales guardado -> ROM (clave: ruta del guardado en minúsculas).
    #[serde(default)]
    pub manual_links: BTreeMap<String, PathBuf>,
    /// Si está activo, la aplicación no modifica ningún archivo (salvo esta configuración).
    #[serde(default)]
    pub read_only: bool,
}

fn env_path(var: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_default())
}

pub fn config_path() -> PathBuf {
    env_path("APPDATA").join("GestorRoms").join("config.json")
}

impl Default for Config {
    fn default() -> Self {
        let docs = env_path("USERPROFILE").join("Documents").join("GestorRoms");
        Config {
            roms_root: PathBuf::from(r"G:\Roms"),
            save_dirs: Vec::new(),
            backup_dir: docs.join("Copias"),
            quarantine_dir: docs.join("Cuarentena"),
            manual_links: BTreeMap::new(),
            read_only: false,
        }
    }
}

impl Config {
    pub fn load() -> Config {
        std::fs::read_to_string(config_path())
            .ok()
            // Tolera el BOM que añaden algunos editores de Windows
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = config_path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap())?;
        std::fs::rename(tmp, p)
    }
}

pub fn link_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Carpetas de guardado conocidas de los emuladores habituales en Windows que existen en este PC.
pub fn detect_known_dirs() -> Vec<PathBuf> {
    let appdata = env_path("APPDATA");
    let local = env_path("LOCALAPPDATA");
    let docs = env_path("USERPROFILE").join("Documents");
    let emudeck = appdata.join("EmuDeck").join("Emulators");
    let mut c: Vec<PathBuf> = vec![
        local.join(r"DuckStation\memcards"),
        local.join(r"DuckStation\savestates"),
        docs.join(r"DuckStation\memcards"),
        docs.join(r"DuckStation\savestates"),
        emudeck.join(r"duckstation\memcards"),
        emudeck.join(r"duckstation\savestates"),
        docs.join(r"PPSSPP\PSP\SAVEDATA"),
        docs.join(r"PPSSPP\PSP\PPSSPP_STATE"),
        emudeck.join(r"PPSSPP\memstick\PSP\SAVEDATA"),
        emudeck.join(r"PPSSPP\memstick\PSP\PPSSPP_STATE"),
        docs.join(r"PCSX2\memcards"),
        docs.join(r"PCSX2\sstates"),
        emudeck.join(r"PCSX2-Qt\memcards"),
        emudeck.join(r"PCSX2-Qt\sstates"),
        appdata.join(r"Dolphin Emulator\GC"),
        appdata.join(r"Dolphin Emulator\StateSaves"),
        docs.join(r"Dolphin Emulator\GC"),
        docs.join(r"Dolphin Emulator\StateSaves"),
        emudeck.join(r"Dolphin-x64\User\GC"),
        emudeck.join(r"Dolphin-x64\User\StateSaves"),
        appdata.join(r"Azahar\sdmc"),
        appdata.join(r"Citra\sdmc"),
        appdata.join(r"Lime3DS\sdmc"),
        emudeck.join(r"azahar\user\sdmc"),
        appdata.join(r"RetroArch\saves"),
        appdata.join(r"RetroArch\states"),
        emudeck.join(r"RetroArch\saves"),
        emudeck.join(r"RetroArch\states"),
        appdata.join(r"flycast\data"),
        emudeck.join(r"flycast\data"),
        appdata.join(r"Vita3K\Vita3K\ux0\user"),
        PathBuf::from(r"G:\Emulation\saves"),
    ];
    // Rutas personalizadas de melonDS y mGBA
    for (ini, keys) in [
        (emudeck.join(r"melonDS\melonDS.ini"), &["SaveFilePath", "SavestatePath"][..]),
        (emudeck.join(r"mGBA\config.ini"), &["savegamePath", "savestatePath"][..]),
    ] {
        if let Ok(text) = std::fs::read_to_string(&ini) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    if keys.contains(&k.trim()) && !v.trim().is_empty() {
                        c.push(PathBuf::from(v.trim().replace('/', "\\")));
                    }
                }
            }
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for p in c {
        if p.is_dir() && !out.iter().any(|o| link_key(o) == link_key(&p)) {
            let has_files = walkdir::WalkDir::new(&p)
                .into_iter()
                .filter_map(|e| e.ok())
                .any(|e| e.file_type().is_file());
            if has_files {
                out.push(p);
            }
        }
    }
    out
}
