//! Operaciones que escriben en disco: copias de seguridad, restauración y cuarentena.
//! Regla de oro: nunca se borra nada. Lo que se sustituye o se quita va a la cuarentena.

use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, String>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    /// Ruta original del guardado (archivo o carpeta).
    pub original: PathBuf,
    pub is_dir: bool,
    pub system: String,
    pub game: String,
    pub kind: String,
    pub emulator: String,
    /// Fecha local "AAAA-MM-DD HH:MM:SS".
    pub date: String,
    pub hash: String,
    pub size: u64,
    /// "copia" o "cuarentena"
    pub reason: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct Stored {
    /// Carpeta de la versión (contiene manifest.json y el archivo/carpeta guardado).
    pub dir: PathBuf,
    /// Ruta del contenido guardado dentro de `dir`.
    pub content: PathBuf,
    pub manifest: Manifest,
}

pub struct SaveInfo {
    pub path: PathBuf,
    pub is_dir: bool,
    pub system: String,
    pub game: String,
    pub kind: String,
    pub emulator: String,
    pub hash: u128,
    pub size: u64,
}

fn check_rw(cfg: &Config) -> Res<()> {
    if cfg.read_only {
        Err("Modo solo lectura activado: no se ha modificado nada.".into())
    } else {
        Ok(())
    }
}

/// Nombre válido para carpeta de Windows.
pub fn safe_name(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    out = out.trim().trim_end_matches('.').to_string();
    if out.is_empty() {
        out = "sin_nombre".into();
    }
    out.chars().take(80).collect()
}

fn now_stamp() -> (String, String) {
    let n = chrono::Local::now();
    (n.format("%Y-%m-%d_%H-%M-%S").to_string(), n.format("%Y-%m-%d %H:%M:%S").to_string())
}

fn unique_dir(base: &Path) -> PathBuf {
    if !base.exists() {
        return base.to_path_buf();
    }
    for i in 2.. {
        let p = PathBuf::from(format!("{}_{i}", base.display()));
        if !p.exists() {
            return p;
        }
    }
    unreachable!()
}

pub fn copy_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_recursive(&e.path(), &dst.join(e.file_name()))?;
        }
    } else {
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(src, dst)?;
    }
    Ok(())
}

/// Mueve archivo o carpeta. Si está en otra unidad, copia, verifica y solo entonces quita el original.
fn move_path(src: &Path, dst: &Path) -> Res<()> {
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("No se pudo crear {}: {e}", p.display()))?;
    }
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    let is_dir = src.is_dir();
    copy_recursive(src, dst).map_err(|e| format!("Error copiando {}: {e}", src.display()))?;
    if crate::analysis::hash_save(src, is_dir) != crate::analysis::hash_save(dst, is_dir) {
        return Err(format!("La copia de {} no coincide con el original; se deja el original en su sitio.", src.display()));
    }
    let r = if is_dir { std::fs::remove_dir_all(src) } else { std::fs::remove_file(src) };
    r.map_err(|e| format!("Copiado, pero no se pudo quitar el original {}: {e}", src.display()))
}

fn write_manifest(dir: &Path, m: &Manifest) -> Res<()> {
    std::fs::write(dir.join("manifest.json"), serde_json::to_string_pretty(m).unwrap())
        .map_err(|e| format!("No se pudo escribir el manifiesto: {e}"))
}

fn file_name_of(p: &Path) -> String {
    p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "guardado".into())
}

/// Crea una copia de seguridad con fecha. Si la última copia del mismo guardado es idéntica, no hace nada.
pub fn backup(cfg: &Config, s: &SaveInfo, note: &str) -> Res<Option<PathBuf>> {
    check_rw(cfg)?;
    let hash = format!("{:032x}", s.hash);
    if let Some(last) = list_stored(&cfg.backup_dir)
        .into_iter()
        .filter(|b| crate::config::link_key(&b.manifest.original) == crate::config::link_key(&s.path))
        .max_by(|a, b| a.manifest.date.cmp(&b.manifest.date))
    {
        if last.manifest.hash == hash {
            return Ok(None);
        }
    }
    let (stamp, date) = now_stamp();
    let dir = unique_dir(&cfg.backup_dir.join(safe_name(&s.system)).join(safe_name(&s.game)).join(&stamp));
    std::fs::create_dir_all(&dir).map_err(|e| format!("No se pudo crear {}: {e}", dir.display()))?;
    let dst = dir.join(file_name_of(&s.path));
    copy_recursive(&s.path, &dst).map_err(|e| format!("Error copiando {}: {e}", s.path.display()))?;
    let m = Manifest {
        original: s.path.to_path_buf(),
        is_dir: s.is_dir,
        system: s.system.clone(),
        game: s.game.clone(),
        kind: s.kind.clone(),
        emulator: s.emulator.clone(),
        date,
        hash,
        size: s.size,
        reason: "copia".into(),
        note: note.into(),
    };
    write_manifest(&dir, &m)?;
    Ok(Some(dir))
}

/// Mueve un guardado a la cuarentena (nunca se borra).
pub fn quarantine(cfg: &Config, s: &SaveInfo, note: &str) -> Res<PathBuf> {
    check_rw(cfg)?;
    let (stamp, date) = now_stamp();
    let dir = unique_dir(&cfg.quarantine_dir.join(format!("{stamp}_{}", safe_name(&s.game))));
    std::fs::create_dir_all(&dir).map_err(|e| format!("No se pudo crear {}: {e}", dir.display()))?;
    let m = Manifest {
        original: s.path.to_path_buf(),
        is_dir: s.is_dir,
        system: s.system.clone(),
        game: s.game.clone(),
        kind: s.kind.clone(),
        emulator: s.emulator.clone(),
        date,
        hash: format!("{:032x}", s.hash),
        size: s.size,
        reason: "cuarentena".into(),
        note: note.into(),
    };
    write_manifest(&dir, &m)?;
    move_path(&s.path, &dir.join(file_name_of(&s.path)))?;
    Ok(dir)
}

/// Lista copias o elementos en cuarentena (carpetas con manifest.json).
pub fn list_stored(base: &Path) -> Vec<Stored> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(base).max_depth(4).into_iter().filter_map(|e| e.ok()) {
        if e.file_type().is_file() && e.file_name() == "manifest.json" {
            let dir = e.path().parent().unwrap().to_path_buf();
            if let Ok(text) = std::fs::read_to_string(e.path()) {
                if let Ok(m) = serde_json::from_str::<Manifest>(&text) {
                    let content = dir.join(file_name_of(&m.original));
                    out.push(Stored { dir, content, manifest: m });
                }
            }
        }
    }
    out.sort_by(|a, b| b.manifest.date.cmp(&a.manifest.date));
    out
}

fn info_from_current(m: &Manifest, path: &Path) -> SaveInfo {
    SaveInfo {
        path: path.to_path_buf(),
        is_dir: path.is_dir(),
        system: m.system.clone(),
        game: m.game.clone(),
        kind: m.kind.clone(),
        emulator: m.emulator.clone(),
        hash: crate::analysis::hash_save(path, path.is_dir()),
        size: 0,
    }
}

/// Restaura una copia a su ubicación original. Si allí hay algo, primero se mueve a cuarentena.
pub fn restore_backup(cfg: &Config, b: &Stored) -> Res<String> {
    check_rw(cfg)?;
    if !b.content.exists() {
        return Err(format!("No se encuentra el contenido de la copia: {}", b.content.display()));
    }
    let orig = &b.manifest.original;
    let mut msg = String::new();
    if orig.exists() {
        let info = info_from_current(&b.manifest, orig);
        let q = quarantine(cfg, &info, &format!("sustituido al restaurar la copia del {}", b.manifest.date))?;
        msg = format!("El guardado actual se ha movido a la cuarentena ({}). ", q.display());
    }
    copy_recursive(&b.content, orig).map_err(|e| format!("Error restaurando: {e}"))?;
    Ok(format!("{msg}Restaurada la copia del {} en {}", b.manifest.date, orig.display()))
}

/// Devuelve un elemento de la cuarentena a su sitio original (solo si allí no hay nada).
pub fn restore_quarantined(cfg: &Config, q: &Stored) -> Res<String> {
    check_rw(cfg)?;
    let orig = &q.manifest.original;
    if orig.exists() {
        return Err(format!(
            "Ya existe un guardado en {}. Muévelo antes a la cuarentena o haz una copia y restáurala.",
            orig.display()
        ));
    }
    move_path(&q.content, orig)?;
    // La carpeta de cuarentena queda solo con el manifiesto: se marca como devuelta
    let mut m = q.manifest.clone();
    m.reason = "devuelto".into();
    let _ = std::fs::write(q.dir.join("manifest.devuelto.json"), serde_json::to_string_pretty(&m).unwrap());
    let _ = std::fs::rename(q.dir.join("manifest.json"), q.dir.join("manifest.json.devuelto"));
    Ok(format!("Devuelto a {}", orig.display()))
}

/// Abre el Explorador de Windows seleccionando la ruta.
pub fn reveal(p: &Path) {
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", p.display())).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(p: &Path) -> SaveInfo {
        SaveInfo {
            path: p.to_path_buf(),
            is_dir: p.is_dir(),
            system: "Sony PlayStation".into(),
            game: "Juego: prueba".into(),
            kind: "Partida".into(),
            emulator: "Prueba".into(),
            hash: crate::analysis::hash_save(p, p.is_dir()),
            size: 4,
        }
    }

    #[test]
    fn ciclo_copia_restauracion_cuarentena() {
        let base = std::env::temp_dir().join(format!("gg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let saves = base.join("saves");
        std::fs::create_dir_all(&saves).unwrap();
        let cfg = Config {
            backup_dir: base.join("copias"),
            quarantine_dir: base.join("cuarentena"),
            ..Config::default()
        };
        let f = saves.join("juego.srm");
        std::fs::write(&f, b"v1").unwrap();

        // Copia
        assert!(backup(&cfg, &info(&f), "").unwrap().is_some());
        // Sin cambios: no se duplica
        assert!(backup(&cfg, &info(&f), "").unwrap().is_none());
        let copias = list_stored(&cfg.backup_dir);
        assert_eq!(copias.len(), 1);

        // Modificar y restaurar: el actual va a cuarentena
        std::fs::write(&f, b"v2").unwrap();
        restore_backup(&cfg, &copias[0]).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"v1");
        let q = list_stored(&cfg.quarantine_dir);
        assert_eq!(q.len(), 1);
        assert_eq!(std::fs::read(&q[0].content).unwrap(), b"v2");

        // Devolver desde cuarentena falla si el original existe
        assert!(restore_quarantined(&cfg, &q[0]).is_err());

        // Cuarentena de carpeta y devolución
        let d = saves.join("ULES01505GameData00");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("DATA.BIN"), b"x").unwrap();
        quarantine(&cfg, &info(&d), "").unwrap();
        assert!(!d.exists());
        let q2 = list_stored(&cfg.quarantine_dir).into_iter().find(|s| s.manifest.is_dir).unwrap();
        restore_quarantined(&cfg, &q2).unwrap();
        assert_eq!(std::fs::read(d.join("DATA.BIN")).unwrap(), b"x");
        // Ya devuelto: no aparece en la lista
        assert!(list_stored(&cfg.quarantine_dir).iter().all(|s| !s.manifest.is_dir));

        // Solo lectura bloquea todo
        let ro = Config { read_only: true, ..cfg.clone() };
        assert!(backup(&ro, &info(&f), "").is_err());
        assert!(quarantine(&ro, &info(&f), "").is_err());
        assert!(f.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
