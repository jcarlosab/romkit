//! Apertura de imágenes (`ImageService.inspect`): hash, tamaño y plataforma detectada.

use crate::error::{Error, Result};
use crate::model::InputImage;
use std::path::Path;

pub fn inspect(path: &Path) -> Result<InputImage> {
    let path = std::fs::canonicalize(path)?;
    if !path.is_file() {
        return Err(Error::validation("La imagen debe ser un archivo"));
    }
    let before = std::fs::metadata(&path)?;
    let (sha256, size) = crate::sha256_file(&path)?;
    let after = std::fs::metadata(&path)?;
    if before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || size != before.len()
    {
        return Err(Error::validation(
            "La imagen cambió durante la lectura; vuelve a abrirla",
        ));
    }
    let probe = crate::psp::probe(&path);
    let detected = (probe.compatible && probe.confidence >= 0.9).then(|| crate::psp::ID.to_owned());
    Ok(InputImage {
        path,
        size_bytes: size,
        sha256,
        detected_platform: detected,
        selected_platform: None,
    })
}
