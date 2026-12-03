//! Asociación guardado -> ROM, detección de duplicados y huérfanos.

use crate::config::{link_key, Config};
use crate::normalize::{normalize, similarity};
use crate::roms::{scan_roms, Rom};
use crate::saves::{scan_saves, Save};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum MatchHow {
    Manual,
    Id,
    Nombre(f32),
    Ninguno,
}

impl MatchHow {
    pub fn label(&self) -> String {
        match self {
            MatchHow::Manual => "manual".into(),
            MatchHow::Id => "por ID".into(),
            MatchHow::Nombre(s) => format!("por nombre ({:.0}%)", s * 100.0),
            MatchHow::Ninguno => "—".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub save: Save,
    pub rom: Option<usize>,
    pub how: MatchHow,
    pub hash: u128,
    /// Número de guardados con contenido idéntico (incluido este). 1 = sin duplicados.
    pub dup_count: usize,
    pub dup_group: usize,
}

impl Entry {
    pub fn system(&self, roms: &[Rom]) -> String {
        match self.rom {
            Some(i) => roms[i].system.clone(),
            None => self.save.systems.first().cloned().unwrap_or_else(|| "?".into()),
        }
    }
    pub fn game(&self, roms: &[Rom]) -> String {
        match self.rom {
            Some(i) => roms[i].name.clone(),
            None => self.save.title.clone(),
        }
    }
    pub fn orphan(&self) -> bool {
        self.rom.is_none()
    }
}

pub struct ScanResult {
    pub roms: Vec<Rom>,
    pub entries: Vec<Entry>,
}

pub fn run_scan(cfg: &Config) -> ScanResult {
    let roms = scan_roms(&cfg.roms_root);
    let saves = scan_saves(&cfg.save_dirs, &[cfg.backup_dir.clone(), cfg.quarantine_dir.clone()]);
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    for (i, r) in roms.iter().enumerate() {
        for id in &r.ids {
            by_id.entry(id.as_str()).or_insert(i);
        }
    }
    let by_path: HashMap<String, usize> = roms.iter().enumerate().map(|(i, r)| (link_key(&r.path), i)).collect();

    let mut entries: Vec<Entry> = saves
        .into_iter()
        .map(|s| {
            let (rom, how) = match_save(&s, &roms, &by_id, &by_path, cfg);
            let hash = hash_save(&s.path, s.is_dir);
            Entry { save: s, rom, how, hash, dup_count: 1, dup_group: 0 }
        })
        .collect();

    // Duplicados: mismo contenido (hash + tamaño)
    let mut groups: HashMap<(u128, u64), Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        if e.save.size > 0 {
            groups.entry((e.hash, e.save.size)).or_default().push(i);
        }
    }
    let mut gid = 0;
    for (_, idx) in groups.into_iter().filter(|(_, v)| v.len() > 1) {
        gid += 1;
        for &i in &idx {
            entries[i].dup_count = idx.len();
            entries[i].dup_group = gid;
        }
    }
    entries.sort_by(|a, b| {
        (a.system(&roms), a.game(&roms).to_lowercase(), a.save.path.clone())
            .cmp(&(b.system(&roms), b.game(&roms).to_lowercase(), b.save.path.clone()))
    });
    ScanResult { roms, entries }
}

fn match_save(
    s: &Save,
    roms: &[Rom],
    by_id: &HashMap<&str, usize>,
    by_path: &HashMap<String, usize>,
    cfg: &Config,
) -> (Option<usize>, MatchHow) {
    if let Some(rp) = cfg.manual_links.get(&link_key(&s.path)) {
        if let Some(&i) = by_path.get(&link_key(rp)) {
            return (Some(i), MatchHow::Manual);
        }
    }
    if let Some(id) = &s.game_id {
        if let Some(&i) = by_id.get(id.as_str()) {
            return (Some(i), MatchHow::Id);
        }
        // GameCube: mismo juego de otra región (GALE01 / GALP01): ignoramos el 4.º carácter
        if id.len() == 6 && id.is_ascii() {
            if let Some((_, &i)) = by_id
                .iter()
                .find(|(k, _)| k.len() == 6 && k.is_ascii() && k[..3] == id[..3] && k[4..] == id[4..])
            {
                return (Some(i), MatchHow::Id);
            }
        }
    }
    let norm = normalize(&s.title);
    if norm.is_empty() {
        return (None, MatchHow::Ninguno);
    }
    let mut best: Option<(usize, f32)> = None;
    for (i, r) in roms.iter().enumerate() {
        if !s.systems.is_empty() && !s.systems.contains(&r.system) {
            continue;
        }
        let sc = if r.norm == norm { 1.0 } else { similarity(&s.title, &r.name) };
        if sc >= 0.75 && best.is_none_or(|(_, b)| sc > b) {
            best = Some((i, sc));
            if sc >= 1.0 {
                break;
            }
        }
    }
    match best {
        Some((i, sc)) => (Some(i), MatchHow::Nombre(sc)),
        None => (None, MatchHow::Ninguno),
    }
}

fn hash_file(p: &Path, h: &mut xxhash_rust::xxh3::Xxh3) {
    if let Ok(f) = std::fs::File::open(p) {
        let mut r = std::io::BufReader::with_capacity(1 << 16, f);
        let mut buf = vec![0u8; 1 << 16];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
    }
}

/// Hash del contenido. Para carpetas, se combinan rutas relativas y contenidos en orden.
pub fn hash_save(p: &Path, is_dir: bool) -> u128 {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    if is_dir {
        let mut files: Vec<_> = walkdir::WalkDir::new(p)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect();
        files.sort();
        for f in files {
            let rel = f.strip_prefix(p).unwrap_or(&f).to_string_lossy().to_lowercase();
            h.update(rel.as_bytes());
            hash_file(&f, &mut h);
        }
    } else {
        hash_file(p, &mut h);
    }
    h.digest128()
}
