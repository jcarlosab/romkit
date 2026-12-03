//! Trucos: búsqueda en la base de datos pública de libretro (GitHub), descarga y
//! almacenamiento local en formato .cht de RetroArch (Documentos\GestorRoms\Trucos).

use crate::normalize::similarity;
use crate::roms::Rom;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const REPO_TREE: &str = "https://api.github.com/repos/libretro/libretro-database/git/trees/master:cht/";
const REPO_RAW: &str = "https://raw.githubusercontent.com/libretro/libretro-database/master/cht/";
const INDEX_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// Carpeta de G:\Roms -> carpeta de trucos de libretro.
pub fn libretro_dir(system: &str) -> Option<&'static str> {
    Some(match system.to_lowercase().as_str() {
        "arcade" => "FBNeo - Arcade Games",
        "nintendo 64" => "Nintendo - Nintendo 64",
        "nintendo ds" => "Nintendo - Nintendo DS",
        "nintendo gb" => "Nintendo - Game Boy",
        "nintendo gba" => "Nintendo - Game Boy Advance",
        "nintendo gbc" => "Nintendo - Game Boy Color",
        "nintendo nes" => "Nintendo - Nintendo Entertainment System",
        "nintendo snes" => "Nintendo - Super Nintendo Entertainment System",
        "sega 32x" => "Sega - 32X",
        "sega dreamcast" => "Sega - Dreamcast",
        "sega game gear" => "Sega - Game Gear",
        "sega master system" => "Sega - Master System - Mark III",
        "sega mega cd" => "Sega - Mega-CD - Sega CD",
        "sega mega drive" => "Sega - Mega Drive - Genesis",
        "sega saturn" => "Sega - Saturn",
        "sony playstation" => "Sony - PlayStation",
        "sony psp" => "Sony - PlayStation Portable",
        _ => return None,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cheat {
    pub desc: String,
    pub code: String,
    #[serde(default)]
    pub enable: bool,
}

#[derive(Default)]
pub struct Bulk {
    pub running: bool,
    pub system: String,
    pub done: usize,
    pub total: usize,
    pub saved: usize,
    pub message: String,
}

pub struct Cheats {
    pub dir: PathBuf,
    pub bulk: Mutex<Bulk>,
    /// Correcciones manuales: ruta de ROM (minúsculas) -> es hack o no.
    overrides: Mutex<std::collections::HashMap<String, bool>>,
}

fn overrides_path() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("GestorRoms").join("hacks.json")
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).user_agent("gestor-roms/0.2").build()
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn safe(s: &str) -> String {
    s.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect::<String>().trim().to_string()
}

/// "[ULES-01505]" -> "ules01505"
fn bracket_serial(name: &str) -> Option<String> {
    let re = regex::Regex::new(r"\[([A-Z]{4})-?(\d{5})\]").unwrap();
    re.captures(name).map(|c| format!("{}{}", &c[1], &c[2]).to_lowercase())
}

pub fn parse_cht(text: &str) -> Vec<Cheat> {
    let mut map: std::collections::BTreeMap<usize, Cheat> = Default::default();
    for line in text.lines() {
        let line = line.trim();
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        let v = v.trim().trim_matches('"').to_string();
        let Some(rest) = k.strip_prefix("cheat") else { continue };
        let Some((n, field)) = rest.split_once('_') else { continue };
        let Ok(n) = n.parse::<usize>() else { continue };
        let c = map.entry(n).or_insert(Cheat { desc: String::new(), code: String::new(), enable: false });
        match field {
            "desc" => c.desc = v,
            "code" => c.code = v,
            "enable" => c.enable = v == "true",
            _ => {}
        }
    }
    map.into_values().filter(|c| !c.code.is_empty()).collect()
}

/// ¿Es un hack (mod hecho por fans)? Se mira solo en las etiquetas entre () y []:
/// "Hack", "Mod", "Redux"… o una versión acompañada de un nombre que no sea de traducción
/// ("Amped Up v3.10", "X-Fusion v1.3"). Las traducciones ("Spanish v1.0", "es - ia") y los
/// undub no cuentan como hack.
pub fn is_hack(name: &str) -> bool {
    use std::sync::LazyLock;
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\(([^()]*)\)|\[([^\[\]]*)\]").unwrap());
    static EXPLICIT: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)\b(hack|rom ?hack|mod|redux|randomizer|kaizo)\b").unwrap());
    static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\bv\d+(\.\d+)*[a-z]?\b|\b\d+(\.\d+)+[a-z]?\b").unwrap());
    const NOT_HACK: &[&str] = &[
        "spanish", "english", "french", "german", "italian", "portuguese", "es", "en", "ia", "esp", "eng", "spa",
        "mtl", "undub", "translation", "traduccion", "traducción", "final", "beta", "fix", "patch", "rev", "ver",
        "version", "versión", "sin", "optional", "world", "europe", "usa", "japan", "hqoped", "no", "re", "dub",
    ];
    for c in TAG.captures_iter(name) {
        let t = c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or("");
        if EXPLICIT.is_match(t) {
            return true;
        }
        if VERSION.is_match(t) {
            let rest = VERSION.replace_all(t, " ").to_lowercase();
            let extra = rest
                .split(|ch: char| !ch.is_alphanumeric())
                .filter(|w| !w.is_empty() && !NOT_HACK.contains(w) && !w.chars().all(|ch| ch.is_ascii_digit()))
                .count();
            if extra > 0 {
                return true;
            }
        }
    }
    false
}

/// Encabezados de sección que usan algunos .cht ("___[>>>Game Fixes<<<]___" con código a cero).
fn is_section(c: &Cheat) -> bool {
    let code_empty = c
        .code
        .replace("_L", "")
        .replace("0x", "")
        .chars()
        .all(|ch| ch == '0' || ch.is_whitespace() || ch == '+' || ch == ':');
    code_empty || c.desc.contains(">>>") || c.desc.contains("<<<")
}

fn to_cht(cheats: &[Cheat], source: &str) -> String {
    let mut s = String::new();
    if !source.is_empty() {
        s += &format!("# fuente: {source}\n");
    }
    s += &format!("cheats = {}\n\n", cheats.len());
    for (i, c) in cheats.iter().enumerate() {
        let q = |x: &str| x.replace('"', "'");
        s += &format!(
            "cheat{i}_desc = \"{}\"\ncheat{i}_code = \"{}\"\ncheat{i}_enable = {}\n\n",
            q(&c.desc),
            q(&c.code),
            c.enable
        );
    }
    s
}

impl Cheats {
    pub fn new() -> Cheats {
        let docs = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Documents");
        let overrides = std::fs::read_to_string(overrides_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Cheats {
            dir: docs.join("GestorRoms").join("Trucos"),
            bulk: Mutex::new(Bulk::default()),
            overrides: Mutex::new(overrides),
        }
    }

    /// Hack según la detección automática, salvo que se haya corregido a mano.
    pub fn hack_of(&self, rom: &Rom) -> bool {
        let key = rom.path.to_string_lossy().to_lowercase();
        self.overrides.lock().unwrap().get(&key).copied().unwrap_or_else(|| is_hack(&rom.name))
    }

    pub fn set_hack(&self, rom: &Rom, hack: bool) -> Result<(), String> {
        let key = rom.path.to_string_lossy().to_lowercase();
        let mut o = self.overrides.lock().unwrap();
        if hack == is_hack(&rom.name) {
            o.remove(&key);
        } else {
            o.insert(key, hack);
        }
        let p = overrides_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        std::fs::write(&p, serde_json::to_string_pretty(&*o).unwrap()).map_err(|e| e.to_string())
    }

    pub fn local_path(&self, rom: &Rom) -> PathBuf {
        self.dir.join(safe(&rom.system)).join(format!("{}.cht", safe(&rom.name)))
    }

    fn source_of(path: &Path) -> String {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| t.lines().next().and_then(|l| l.strip_prefix("# fuente: ")).map(String::from))
            .unwrap_or_default()
    }

    pub fn read_local(&self, rom: &Rom) -> Vec<Cheat> {
        std::fs::read_to_string(self.local_path(rom)).map(|t| parse_cht(&t)).unwrap_or_default()
    }

    fn write_local(&self, rom: &Rom, cheats: &[Cheat], source: &str) -> Result<(), String> {
        let p = self.local_path(rom);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, to_cht(cheats, source)).map_err(|e| format!("No se pudo guardar {}: {e}", p.display()))
    }

    /// Índice de archivos .cht de un sistema (se descarga de GitHub y se guarda 7 días).
    pub fn index(&self, system: &str) -> Result<Vec<String>, String> {
        let dir = libretro_dir(system).ok_or_else(|| format!("No hay trucos de libretro para {system}"))?;
        let cache = self.dir.join("_indice").join(format!("{}.json", safe(dir)));
        let fresh = std::fs::metadata(&cache)
            .and_then(|m| m.modified())
            .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() < INDEX_MAX_AGE)
            .unwrap_or(false);
        if fresh {
            if let Some(v) = std::fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                return Ok(v);
            }
        }
        let url = format!("{REPO_TREE}{}", enc(dir));
        let resp = agent().get(&url).call();
        let body: Value = match resp {
            Ok(r) => r.into_json().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(403, _)) => {
                // Límite de GitHub: usamos el índice antiguo si lo hay
                if let Some(v) = std::fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                    return Ok(v);
                }
                return Err("GitHub ha limitado las consultas por ahora; prueba dentro de un rato.".into());
            }
            Err(e) => return Err(format!("No se pudo conectar con GitHub: {e}")),
        };
        let files: Vec<String> = body["tree"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["path"].as_str())
                    .filter(|p| p.to_lowercase().ends_with(".cht"))
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let _ = std::fs::create_dir_all(cache.parent().unwrap());
        let _ = std::fs::write(&cache, serde_json::to_string(&files).unwrap());
        Ok(files)
    }

    /// Candidatos del índice para una ROM, mejor primero.
    pub fn candidates(&self, rom: &Rom, files: &[String]) -> Vec<(String, f32, bool)> {
        let low = rom.name.to_lowercase();
        let spanish = ["spanish", "spain", "(esp", "[es", "(es", "español"].iter().any(|t| low.contains(t));
        let region = if spanish {
            "europe"
        } else {
            ["europe", "usa", "japan"].iter().find(|r| low.contains(*r)).copied().unwrap_or("usa")
        };
        let mut out: Vec<(String, f32, bool)> = Vec::new();
        for f in files {
            let stem = f.trim_end_matches(".cht");
            if let Some(id) = bracket_serial(stem) {
                if rom.ids.contains(&id) {
                    out.push((f.clone(), 1.5, true));
                    continue;
                }
            }
            let mut sc = similarity(&rom.name, stem);
            if sc < 0.5 {
                continue;
            }
            let fl = stem.to_lowercase();
            if fl.contains(region) {
                sc += 0.03;
            }
            if fl.contains("(demo)") && !low.contains("demo") {
                sc -= 0.1;
            }
            out.push((f.clone(), sc, false));
        }
        out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        out.truncate(12);
        out
    }

    pub fn fetch(&self, system: &str, file: &str) -> Result<Vec<Cheat>, String> {
        let dir = libretro_dir(system).ok_or("Sistema sin trucos")?;
        let url = format!("{REPO_RAW}{}/{}", enc(dir), enc(file));
        let text = agent()
            .get(&url)
            .call()
            .map_err(|e| format!("No se pudo descargar {file}: {e}"))?
            .into_string()
            .map_err(|e| e.to_string())?;
        let c = parse_cht(&text);
        if c.is_empty() {
            return Err(format!("{file} no contiene trucos"));
        }
        Ok(c)
    }

    pub fn download(&self, rom: &Rom, file: &str) -> Result<usize, String> {
        let c = self.fetch(&rom.system, file)?;
        let dir = libretro_dir(&rom.system).unwrap_or("");
        self.write_local(rom, &c, &format!("libretro-database/cht/{dir}/{file}"))?;
        Ok(c.len())
    }

    pub fn add(&self, rom: &Rom, desc: &str, code: &str) -> Result<(), String> {
        let p = self.local_path(rom);
        let mut c = self.read_local(rom);
        c.push(Cheat { desc: desc.into(), code: code.trim().into(), enable: false });
        let src = Self::source_of(&p);
        self.write_local(rom, &c, &src)
    }

    pub fn remove(&self, rom: &Rom, idx: usize) -> Result<(), String> {
        let p = self.local_path(rom);
        let mut c = self.read_local(rom);
        if idx >= c.len() {
            return Err("Ese truco ya no existe".into());
        }
        c.remove(idx);
        let src = Self::source_of(&p);
        self.write_local(rom, &c, &src)
    }

    /// Resumen por ROM de un sistema: trucos guardados.
    pub fn list(&self, roms: &[Rom], system: &str) -> Value {
        let items: Vec<Value> = roms
            .iter()
            .filter(|r| r.system == system)
            .map(|r| {
                let p = self.local_path(r);
                let n = if p.exists() { self.read_local(r).iter().filter(|c| !is_section(c)).count() } else { 0 };
                json!({"name": r.name, "path": r.path.to_string_lossy(), "saved": n, "file": p.to_string_lossy(), "hack": self.hack_of(r)})
            })
            .collect();
        json!({"system": system, "source": libretro_dir(system), "roms": items, "dir": self.dir.join(safe(system)).to_string_lossy()})
    }

    /// Descarga en segundo plano los trucos de todas las ROMs del sistema que tengan una coincidencia clara.
    pub fn bulk(self: &std::sync::Arc<Self>, roms: Vec<Rom>, system: String, overwrite: bool) -> Result<(), String> {
        {
            let mut b = self.bulk.lock().unwrap();
            if b.running {
                return Err("Ya hay una descarga en curso".into());
            }
            *b = Bulk { running: true, system: system.clone(), message: "Leyendo índice…".into(), ..Default::default() };
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<String, String> {
                let files = me.index(&system)?;
                let todo: Vec<&Rom> = roms
                    .iter()
                    .filter(|r| r.system == system && !me.hack_of(r) && (overwrite || !me.local_path(r).exists()))
                    .collect();
                me.bulk.lock().unwrap().total = todo.len();
                let (mut saved, mut nomatch) = (0, 0);
                for r in todo {
                    me.bulk.lock().unwrap().message = r.name.clone();
                    let best = me.candidates(r, &files).into_iter().next();
                    match best {
                        Some((f, sc, _)) if sc >= 0.9 => {
                            if me.download(r, &f).is_ok() {
                                saved += 1;
                            }
                            std::thread::sleep(Duration::from_millis(150));
                        }
                        _ => nomatch += 1,
                    }
                    let mut b = me.bulk.lock().unwrap();
                    b.done += 1;
                    b.saved = saved;
                }
                Ok(format!("{saved} juego(s) con trucos guardados; {nomatch} sin coincidencia clara (búscalos a mano)."))
            })();
            let mut b = me.bulk.lock().unwrap();
            b.running = false;
            b.message = res.unwrap_or_else(|e| e);
        });
        Ok(())
    }

    pub fn bulk_status(&self) -> Value {
        let b = self.bulk.lock().unwrap();
        json!({"running": b.running, "system": b.system, "done": b.done, "total": b.total, "saved": b.saved, "message": b.message})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cht() {
        let t = "cheats = 2\n\ncheat0_desc = \"Vida\"\ncheat0_code = \"800B+FF\"\ncheat0_enable = false\n\ncheat1_desc = \"X\"\ncheat1_code = \"1\"\n";
        let c = parse_cht(t);
        assert_eq!(c.len(), 2);
        assert_eq!(parse_cht(&to_cht(&c, "x")).len(), 2);
        assert_eq!(bracket_serial("Dissidia [EU] [ULES-01505]").as_deref(), Some("ules01505"));
        for h in [
            "Mario Kart 64 (Amped Up v3.10)",
            "Super Metroid (X-Fusion v1.3)",
            "The Ninjawarriors Again (Hack)",
            "Synthetic Adventure 2003 (Sample Mod v2.0)",
            "Super Mario World (Bowsers Return Redux v1.1)",
            "Super Mario World (30th Anniversary Edition v103125)",
        ] {
            assert!(is_hack(h), "{h}");
        }
        for o in [
            "Tekken 3 (Spanish)",
            "Synthetic Adventure (Spanish 1.1)",
            "Suikoden III [es_ia v1.0.5]",
            "Patapon 3 (v1.01)",
            "Growlanser Wayfarer of Time (Undub v1.2)[HQOPED]",
            "Melfand Stories (English v1.1a)[optional]",
            "Shin Megami Tensei if [es_ia v1.4]",
            "Suikoden III (mtl 1.0.2)",
            "Dissidia 012",
        ] {
            assert!(!is_hack(o), "{o}");
        }
    }
}
