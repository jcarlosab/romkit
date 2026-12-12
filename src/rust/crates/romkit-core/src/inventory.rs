//! Inventario de recursos extraídos (`romkit_core.analysis.inventory`).

use crate::error::{Error, Result};
use crate::model::{AnalysisStatus, ResourceEntry};
use crate::project::resource_id;
use std::path::Path;

/// `detect_type`: `(type_status, detected_type)` a partir de la cabecera y la extensión.
pub fn detect_type(header: &[u8], extension: &str) -> (&'static str, String) {
    const MAGIC: [(&[u8], &str); 5] = [
        (b"\x89PNG\r\n\x1a\n", "png"),
        (b"\x7fELF", "elf"),
        (b"RIFF", "riff"),
        (b"PK\x03\x04", "zip"),
        (b"\xff\xd8\xff", "jpeg"),
    ];
    for (magic, name) in MAGIC {
        if header.starts_with(magic) {
            return ("known", name.into());
        }
    }
    let lower = extension.to_lowercase();
    if [".txt", ".json", ".xml", ".csv", ".sfo", ".bin", ".dat"].contains(&lower.as_str()) {
        return ("candidate", lower.trim_start_matches('.').into());
    }
    ("unknown", "unknown".into())
}

pub fn resource_entry(logical: &str, size: u64, sha256: String, header: &[u8]) -> ResourceEntry {
    let name = logical.rsplit('/').next().unwrap_or(logical);
    let extension = crate::py_suffix(name);
    let (status, kind) = detect_type(header, extension);
    ResourceEntry {
        resource_id: resource_id(logical),
        logical_path: logical.into(),
        size_bytes: size,
        sha256,
        detected_type: kind,
        analysis_status: AnalysisStatus::Unknown,
        type_status: status.into(),
        extension: extension.to_lowercase(),
    }
}

/// `inventory`: archivos bajo `root` ordenados por ruta lógica, sin enlaces simbólicos.
pub fn inventory(root: &Path) -> Result<Vec<ResourceEntry>> {
    inventory_with(root, &mut crate::no_progress)
}

/// `inventory` informando de cada archivo, como Base.
pub fn inventory_with(root: &Path, progress: crate::Progress) -> Result<Vec<ResourceEntry>> {
    let root = std::fs::canonicalize(root)?;
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(&root)
        .follow_links(false)
        .max_depth(64)
    {
        let entry = entry.map_err(|e| Error::validation(e.to_string()))?;
        if entry.path_is_symlink() {
            return Err(Error::validation(format!(
                "El recurso sale del directorio extraído: {}",
                entry.path().display()
            )));
        }
        if entry.file_type().is_file() {
            let relative = entry
                .path()
                .strip_prefix(&root)
                .map_err(|e| Error::validation(e.to_string()))?;
            let logical = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.push((logical, entry.into_path()));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut resources = Vec::with_capacity(files.len());
    let total = files.len() as u64;
    for (index, (logical, path)) in files.into_iter().enumerate() {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        progress(index as u64, total, &name)?;
        let (sha256, size) = crate::sha256_file(&path)?;
        let mut header = [0u8; 16];
        let n = std::io::Read::read(&mut std::fs::File::open(&path)?, &mut header)?;
        resources.push(resource_entry(&logical, size, sha256, &header[..n]));
    }
    progress(total, total, "Inventario terminado")?;
    Ok(resources)
}
