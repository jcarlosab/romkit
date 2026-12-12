//! Backend PSP (`romkit_core.platforms.psp`).

use crate::error::{Error, Result};
use crate::iso9660::IsoImage;
use crate::model::ResourceEntry;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;

pub const ID: &str = "psp";

#[derive(Clone, Debug, PartialEq)]
pub struct ProbeResult {
    pub compatible: bool,
    pub confidence: f64,
    pub evidence: Vec<String>,
}

/// Comprueba `PSP_GAME`, `PARAM.SFO` y `SYSDIR/EBOOT.BIN` sin modificar la imagen.
pub fn probe(path: &Path) -> ProbeResult {
    let incompatible = ProbeResult {
        compatible: false,
        confidence: 0.0,
        evidence: Vec::new(),
    };
    let Ok(entries) = IsoImage::open(path).and_then(|iso| iso.walk()) else {
        return incompatible;
    };
    let by_name: HashMap<String, bool> = entries
        .iter()
        .map(|e| (e.logical_path.to_uppercase(), e.is_directory))
        .collect();
    let ok = by_name.get("PSP_GAME") == Some(&true)
        && by_name.get("PSP_GAME/PARAM.SFO") == Some(&false)
        && by_name.get("PSP_GAME/SYSDIR/EBOOT.BIN") == Some(&false);
    if ok {
        ProbeResult {
            compatible: true,
            confidence: 0.98,
            evidence: vec![
                "Directorio PSP_GAME".into(),
                "PARAM.SFO y SYSDIR/EBOOT.BIN".into(),
            ],
        }
    } else {
        incompatible
    }
}

/// Recursos leídos directamente de la ISO, sin extraerla.
pub fn list_resources(path: &Path) -> Result<Vec<ResourceEntry>> {
    if !probe(path).compatible {
        return Err(Error::platform(
            "La imagen no contiene una estructura PSP compatible",
        ));
    }
    let iso = IsoImage::open(path)?;
    let mut resources = Vec::new();
    for entry in iso.walk()?.into_iter().filter(|e| !e.is_directory) {
        let mut digest = Sha256::new();
        let mut header = Vec::new();
        iso.read_chunks(&entry, |block| {
            if header.is_empty() {
                header = block[..block.len().min(16)].to_vec();
            }
            digest.update(block);
            Ok(())
        })?;
        resources.push(crate::inventory::resource_entry(
            &entry.logical_path,
            entry.size_bytes,
            crate::hex(&digest.finalize()),
            &header,
        ));
    }
    Ok(resources)
}

/// Extrae la ISO completa en `destination` y devuelve su inventario.
pub fn extract(path: &Path, destination: &Path) -> Result<Vec<ResourceEntry>> {
    extract_with(path, destination, &mut crate::no_progress)
}

/// `extract` informando del avance de la extracción y del inventario.
pub fn extract_with(
    path: &Path,
    destination: &Path,
    progress: crate::Progress,
) -> Result<Vec<ResourceEntry>> {
    IsoImage::open(path)?.extract_all_with(destination, progress)?;
    crate::inventory::inventory_with(destination, progress)
}
