//! Servicio de partidas guardadas para la interfaz web: escaneo en segundo plano,
//! copias de seguridad, cuarentena, restauración, asociaciones manuales y ajustes.

use crate::analysis::{run_scan, Entry, ScanResult};
use crate::config::{detect_known_dirs, link_key, Config};
use crate::ops::{self, SaveInfo, Stored};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

pub struct SaveService {
    pub cfg: Mutex<Config>,
    result: Mutex<Option<ScanResult>>,
    status: Mutex<(bool, String)>,
}

fn secs(t: Option<std::time::SystemTime>) -> Option<f64> {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64())
}

fn stored_json(s: &Stored) -> Value {
    let m = &s.manifest;
    json!({
        "dir": s.dir.to_string_lossy(), "content": s.content.to_string_lossy(),
        "original": m.original.to_string_lossy(), "is_dir": m.is_dir, "system": m.system, "game": m.game,
        "kind": m.kind, "emulator": m.emulator, "date": m.date, "size": m.size, "note": m.note,
    })
}

impl SaveService {
    pub fn new(roms_root: &Path) -> Arc<SaveService> {
        let mut cfg = Config::load();
        cfg.roms_root = roms_root.to_path_buf();
        if cfg.save_dirs.is_empty() {
            cfg.save_dirs = detect_known_dirs();
            let _ = cfg.save();
        }
        Arc::new(SaveService { cfg: Mutex::new(cfg), result: Mutex::new(None), status: Mutex::new((false, String::new())) })
    }

    pub fn start_scan(self: &Arc<Self>) -> bool {
        {
            let mut st = self.status.lock().unwrap();
            if st.0 {
                return false;
            }
            *st = (true, "Buscando guardados y asociándolos a las ROMs…".into());
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let cfg = me.cfg.lock().unwrap().clone();
            let r = std::panic::catch_unwind(|| run_scan(&cfg));
            let msg = match r {
                Ok(r) => {
                    *me.result.lock().unwrap() = Some(r);
                    String::new()
                }
                Err(_) => "Fallo inesperado al escanear los guardados".into(),
            };
            *me.status.lock().unwrap() = (false, msg);
        });
        true
    }

    pub fn status(&self) -> Value {
        let st = self.status.lock().unwrap();
        json!({"running": st.0, "message": st.1})
    }

    pub fn data(&self) -> Value {
        let cfg = self.cfg.lock().unwrap().clone();
        let res = self.result.lock().unwrap();
        let stored_backups = ops::list_stored(&cfg.backup_dir);
        let mut last: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for b in &stored_backups {
            let k = link_key(&b.manifest.original);
            if last.get(&k).is_none_or(|d| *d < b.manifest.date) {
                last.insert(k, b.manifest.date.clone());
            }
        }
        let (entries, roms) = match res.as_ref() {
            Some(r) => (
                r.entries.iter().enumerate().map(|(i, e)| entry_json(i, e, r, &cfg, &last)).collect::<Vec<_>>(),
                r.roms
                    .iter()
                    .map(|x| json!({"system": x.system, "name": x.name, "path": x.path.to_string_lossy()}))
                    .collect::<Vec<_>>(),
            ),
            None => (vec![], vec![]),
        };
        let backups: Vec<Value> = stored_backups.iter().map(stored_json).collect();
        let quarantined: Vec<Value> = ops::list_stored(&cfg.quarantine_dir).iter().map(stored_json).collect();
        json!({
            "scanned": res.is_some(),
            "config": {
                "save_dirs": cfg.save_dirs.iter().map(|d| d.to_string_lossy()).collect::<Vec<_>>(),
                "backup_dir": cfg.backup_dir.to_string_lossy(),
                "quarantine_dir": cfg.quarantine_dir.to_string_lossy(),
                "read_only": cfg.read_only,
                "manual_links": cfg.manual_links.len(),
                "config_path": crate::config::config_path().to_string_lossy(),
            },
            "entries": entries, "roms": roms, "backups": backups, "quarantined": quarantined,
        })
    }

    fn infos(&self, ids: &[usize]) -> Vec<SaveInfo> {
        let res = self.result.lock().unwrap();
        let Some(r) = res.as_ref() else { return vec![] };
        ids.iter()
            .filter_map(|&i| r.entries.get(i))
            .map(|e| SaveInfo {
                path: e.save.path.clone(),
                is_dir: e.save.is_dir,
                system: e.system(&r.roms),
                game: e.game(&r.roms),
                kind: e.save.kind.label().into(),
                emulator: e.save.emulator.clone(),
                hash: e.hash,
                size: e.save.size,
            })
            .collect()
    }

    pub fn backup(&self, ids: &[usize]) -> Value {
        let cfg = self.cfg.lock().unwrap().clone();
        let (mut made, mut same, mut errors) = (0, 0, vec![]);
        for info in self.infos(ids) {
            match ops::backup(&cfg, &info, "") {
                Ok(Some(_)) => made += 1,
                Ok(None) => same += 1,
                Err(e) => errors.push(e),
            }
        }
        let mut msg = format!("{made} copia(s) creada(s)");
        if same > 0 {
            msg += &format!(", {same} sin cambios desde la última copia");
        }
        json!({"message": msg, "errors": errors})
    }

    pub fn quarantine(self: &Arc<Self>, ids: &[usize]) -> Value {
        let cfg = self.cfg.lock().unwrap().clone();
        let (mut n, mut errors) = (0, vec![]);
        for info in self.infos(ids) {
            match ops::quarantine(&cfg, &info, "movido desde el gestor") {
                Ok(_) => n += 1,
                Err(e) => errors.push(e),
            }
        }
        self.start_scan();
        json!({"message": format!("{n} guardado(s) movidos a la cuarentena"), "errors": errors})
    }

    fn find_stored(base: &Path, dir: &str) -> Option<Stored> {
        ops::list_stored(base).into_iter().find(|s| s.dir.to_string_lossy() == dir)
    }

    pub fn restore_backup(self: &Arc<Self>, dir: &str) -> Value {
        let cfg = self.cfg.lock().unwrap().clone();
        let r = match Self::find_stored(&cfg.backup_dir, dir) {
            Some(b) => ops::restore_backup(&cfg, &b),
            None => Err("No se encuentra esa copia".into()),
        };
        self.start_scan();
        result_json(r)
    }

    pub fn restore_quarantined(self: &Arc<Self>, dir: &str) -> Value {
        let cfg = self.cfg.lock().unwrap().clone();
        let r = match Self::find_stored(&cfg.quarantine_dir, dir) {
            Some(q) => ops::restore_quarantined(&cfg, &q),
            None => Err("No se encuentra ese elemento en la cuarentena".into()),
        };
        self.start_scan();
        result_json(r)
    }

    pub fn link(self: &Arc<Self>, save: &str, rom: Option<&str>) -> Value {
        {
            let mut cfg = self.cfg.lock().unwrap();
            let key = link_key(Path::new(save));
            match rom {
                Some(r) => {
                    cfg.manual_links.insert(key, PathBuf::from(r));
                }
                None => {
                    cfg.manual_links.remove(&key);
                }
            }
            let _ = cfg.save();
        }
        self.start_scan();
        json!({"message": "Asociación guardada", "errors": []})
    }

    /// Cambia ajustes. Campos opcionales: save_dirs, backup_dir, quarantine_dir, read_only, add_dir, remove_dir.
    pub fn set_config(self: &Arc<Self>, v: &Value) -> Value {
        let mut rescan = false;
        {
            let mut cfg = self.cfg.lock().unwrap();
            if let Some(d) = v.get("add_dir").and_then(|x| x.as_str()) {
                let p = PathBuf::from(d);
                if !cfg.save_dirs.iter().any(|x| link_key(x) == link_key(&p)) {
                    cfg.save_dirs.push(p);
                    rescan = true;
                }
            }
            if let Some(d) = v.get("remove_dir").and_then(|x| x.as_str()) {
                cfg.save_dirs.retain(|x| x.to_string_lossy() != d);
                rescan = true;
            }
            if v.get("detect").and_then(|x| x.as_bool()) == Some(true) {
                for p in detect_known_dirs() {
                    if !cfg.save_dirs.iter().any(|x| link_key(x) == link_key(&p)) {
                        cfg.save_dirs.push(p);
                        rescan = true;
                    }
                }
            }
            if let Some(d) = v.get("backup_dir").and_then(|x| x.as_str()) {
                cfg.backup_dir = PathBuf::from(d);
            }
            if let Some(d) = v.get("quarantine_dir").and_then(|x| x.as_str()) {
                cfg.quarantine_dir = PathBuf::from(d);
            }
            if let Some(b) = v.get("read_only").and_then(|x| x.as_bool()) {
                cfg.read_only = b;
            }
            if let Err(e) = cfg.save() {
                return json!({"message": "", "errors": [format!("No se pudo guardar la configuración: {e}")]});
            }
        }
        if rescan {
            self.start_scan();
        }
        json!({"message": "Ajustes guardados", "errors": []})
    }
}

fn result_json(r: Result<String, String>) -> Value {
    match r {
        Ok(m) => json!({"message": m, "errors": []}),
        Err(e) => json!({"message": "", "errors": [e]}),
    }
}

fn entry_json(i: usize, e: &Entry, r: &ScanResult, cfg: &Config, last: &std::collections::HashMap<String, String>) -> Value {
    let s = &e.save;
    let key = link_key(&s.path);
    let last_backup = last.get(&key);
    json!({
        "id": i,
        "path": s.path.to_string_lossy(),
        "is_dir": s.is_dir,
        "kind": s.kind.label(),
        "emulator": s.emulator,
        "system": e.system(&r.roms),
        "title": s.title,
        "game": e.game(&r.roms),
        "rom": e.rom.map(|x| r.roms[x].path.to_string_lossy().to_string()),
        "how": e.how.label(),
        "manual": cfg.manual_links.contains_key(&key),
        "size": s.size,
        "files": s.files,
        "modified": secs(s.modified),
        "dup_count": e.dup_count,
        "dup_group": e.dup_group,
        "last_backup": last_backup,
        "image": crate::saveimg::source(s).is_some(),
    })
}

impl SaveService {
    /// Imagen del guardado (icono, captura o miniatura), si la hay.
    pub fn image(&self, id: usize) -> Option<(Vec<u8>, &'static str)> {
        let res = self.result.lock().unwrap();
        let save = res.as_ref()?.entries.get(id)?.save.clone();
        drop(res);
        crate::saveimg::load(&crate::saveimg::source(&save)?)
    }

    /// ROMs leídas en el último escaneo (con sus IDs internos), para los trucos.
    pub fn roms(&self) -> Vec<crate::roms::Rom> {
        self.result.lock().unwrap().as_ref().map(|r| r.roms.clone()).unwrap_or_default()
    }

    pub fn scanning(&self) -> bool {
        self.status.lock().unwrap().0
    }
}
