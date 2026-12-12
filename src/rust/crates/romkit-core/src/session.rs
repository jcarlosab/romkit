//! Sesión de Translator (`romkit_translator.services.project_session`).

use crate::error::{Error, Result};
use crate::model::{ProjectConfig, TranslationStatus, TranslationUnit};
use crate::project::{read_config, read_jsonl, text_files, write_jsonl};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Record {
    pub path: PathBuf,
    pub line: usize,
    pub unit: TranslationUnit,
}

#[derive(Default)]
pub struct ProjectSession {
    pub root: Option<PathBuf>,
    pub config: Option<ProjectConfig>,
    pub records: Vec<Record>,
    original_bytes: HashMap<PathBuf, Vec<u8>>,
    saved: HashMap<PathBuf, Vec<TranslationUnit>>,
    order: Vec<PathBuf>,
}

impl ProjectSession {
    /// Carga todos los JSONL; si alguno falla, la sesión anterior queda intacta.
    pub fn load(&mut self, root: &Path) -> Result<()> {
        let root = std::fs::canonicalize(root)?;
        let config = read_config(&root.join("project.toml"))?;
        let files = text_files(&root)?;
        let text_root = std::fs::canonicalize(root.join("text"))?;
        let (mut records, mut original, mut saved, mut seen) =
            (Vec::new(), HashMap::new(), HashMap::new(), HashSet::new());
        for path in &files {
            if path.is_symlink() || !std::fs::canonicalize(path)?.starts_with(&text_root) {
                return Err(Error::serialization(
                    "Un archivo de texto sale de la carpeta del proyecto",
                ));
            }
            original.insert(path.clone(), std::fs::read(path)?);
            let units = read_jsonl(path)?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            for (line, unit) in units.iter().enumerate() {
                if !seen.insert(unit.id.clone()) {
                    return Err(Error::serialization(format!(
                        "{name}, línea {}: ID duplicado en el proyecto: {}",
                        line + 1,
                        unit.id
                    )));
                }
                records.push(Record {
                    path: path.clone(),
                    line: line + 1,
                    unit: unit.clone(),
                });
            }
            saved.insert(path.clone(), units);
        }
        self.root = Some(root);
        self.config = Some(config);
        self.records = records;
        self.original_bytes = original;
        self.saved = saved;
        self.order = files;
        Ok(())
    }

    /// `(revisadas o traducidas, total)`
    pub fn progress(&self) -> (usize, usize) {
        (
            self.records
                .iter()
                .filter(|r| r.unit.status != TranslationStatus::Untranslated)
                .count(),
            self.records.len(),
        )
    }

    fn grouped(&self) -> Vec<(PathBuf, Vec<TranslationUnit>)> {
        self.order
            .iter()
            .map(|p| {
                (
                    p.clone(),
                    self.records
                        .iter()
                        .filter(|r| &r.path == p)
                        .map(|r| r.unit.clone())
                        .collect(),
                )
            })
            .collect()
    }

    pub fn dirty(&self) -> bool {
        self.grouped()
            .iter()
            .any(|(p, units)| &self.saved[p] != units)
    }

    pub fn update(
        &mut self,
        row: usize,
        target: &str,
        status: TranslationStatus,
        notes: &str,
    ) -> &TranslationUnit {
        let unit = &mut self.records[row].unit;
        unit.target = target.into();
        unit.status = status;
        unit.notes = notes.into();
        unit
    }

    /// Guarda solo los archivos cambiados, si nadie los modificó fuera de la sesión.
    pub fn save(&mut self) -> Result<()> {
        let changed: Vec<(PathBuf, Vec<TranslationUnit>)> = self
            .grouped()
            .into_iter()
            .filter(|(p, units)| &self.saved[p] != units)
            .collect();
        for (path, _) in &changed {
            if path.is_symlink() || std::fs::read(path)? != self.original_bytes[path] {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                return Err(Error::validation(format!("{name} cambió fuera de Translator; vuelve a abrir el proyecto antes de guardar")));
            }
        }
        for (path, units) in changed {
            write_jsonl(&path, &units)?;
            self.original_bytes
                .insert(path.clone(), std::fs::read(&path)?);
            self.saved.insert(path, units);
        }
        Ok(())
    }

    /// Aplica (o deshace) una sustitución previsualizada si los textos no han cambiado.
    pub fn apply_character_plan(
        &mut self,
        plan: &crate::characters::CharacterPlan,
        undo: bool,
    ) -> Result<()> {
        for change in &plan.changes {
            let expected = if undo { &change.after } else { &change.before };
            if self.records.get(change.row).map(|r| &r.unit) != Some(expected) {
                return Err(Error::validation(
                    "Los textos han cambiado desde la previsualización; vuelve a calcularla",
                ));
            }
        }
        for change in &plan.changes {
            self.records[change.row].unit = if undo {
                change.before.clone()
            } else {
                change.after.clone()
            };
        }
        Ok(())
    }
}
