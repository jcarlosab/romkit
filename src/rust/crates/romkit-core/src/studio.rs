//! Flujo de Studio sin interfaz (`romkit_studio.services.controller`): abrir, extraer,
//! analizar, marcar y exportar. ROMKit Studio (Rust) llama a las variantes `_with`,
//! que informan del avance y se cancelan cuando el progreso devuelve un error.

use crate::error::{Error, Result};
use crate::model::{AnalysisStatus, InputImage, ResourceEntry, TextCandidate, TranslationUnit};
use crate::text::TextScanner;
use crate::workspace::Workspace;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

/// Abre la imagen, elige plataforma y registra el workspace.
/// Devuelve también los recursos ya extraídos si el workspace se reutiliza.
pub fn open(
    path: &Path,
    platform: Option<&str>,
    workspace: &Workspace,
) -> Result<(InputImage, Vec<ResourceEntry>)> {
    let image = inspect(path, platform)?;
    let resources = prepare_workspace(&image, workspace, &mut crate::no_progress)?;
    Ok((image, resources))
}

/// Inspecciona la imagen (SHA-256 incluido) y elige plataforma.
pub fn inspect(path: &Path, platform: Option<&str>) -> Result<InputImage> {
    let mut image = crate::image::inspect(path)?;
    let selected = platform
        .map(str::to_owned)
        .or_else(|| image.detected_platform.clone());
    let Some(selected) = selected else {
        return Err(Error::platform(
            "No se ha identificado la plataforma; elígela manualmente",
        ));
    };
    if selected != crate::psp::ID {
        return Err(Error::platform(format!(
            "Plataforma no disponible: {selected}"
        )));
    }
    image.selected_platform = Some(selected);
    Ok(image)
}

/// `_prepare_workspace`: registra la imagen y hace inventario de lo ya extraído.
pub fn prepare_workspace(
    image: &InputImage,
    workspace: &Workspace,
    progress: crate::Progress,
) -> Result<Vec<ResourceEntry>> {
    progress(0, 1, "Preparando carpeta de trabajo")?;
    workspace.register_source(image)?;
    let extracted = workspace.area("extracted")?;
    let resources = if extracted.exists() {
        crate::inventory::inventory_with(&extracted, progress)?
    } else {
        Vec::new()
    };
    progress(1, 1, "Imagen lista")?;
    Ok(resources)
}

/// Extrae en una carpeta temporal de la caché y la publica al terminar.
pub fn extract(image: &InputImage, workspace: &Workspace) -> Result<Vec<ResourceEntry>> {
    extract_with(image, workspace, &mut crate::no_progress)
}

/// `extract` con avance y cancelación.
pub fn extract_with(
    image: &InputImage,
    workspace: &Workspace,
    progress: crate::Progress,
) -> Result<Vec<ResourceEntry>> {
    if !crate::psp::probe(&image.path).compatible {
        return Err(Error::platform(
            "La imagen no contiene una estructura compatible con la plataforma seleccionada",
        ));
    }
    let destination = workspace.area("extracted")?;
    if destination.exists() && std::fs::read_dir(&destination)?.next().is_some() {
        return crate::inventory::inventory_with(&destination, progress);
    }
    let cache = workspace.area("cache")?;
    std::fs::create_dir_all(&cache)?;
    let staging = tempfile_dir(&cache, "extract-")?;
    let result = (|| {
        let tree = staging.join("tree");
        crate::psp::extract_with(&image.path, &tree, progress)?;
        progress(1, 1, "Guardando recursos extraídos")?;
        if destination.exists() {
            std::fs::remove_dir(&destination)?;
        }
        std::fs::rename(&tree, &destination)?;
        crate::inventory::inventory(&destination)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    let resources = result?;
    workspace.write_metadata(
        "resources.json",
        &json!({"resources": resources.iter().map(ResourceEntry::to_value).collect::<Vec<_>>()}),
    )?;
    Ok(resources)
}

fn tempfile_dir(parent: &Path, prefix: &str) -> Result<std::path::PathBuf> {
    for attempt in 0..1000u32 {
        let path = parent.join(format!("{prefix}{}-{attempt}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::workspace("No se pudo crear una carpeta temporal"))
}

/// Busca textos en cada recurso y guarda los metadatos del análisis.
pub fn analyze(
    resources: &[ResourceEntry],
    workspace: &Workspace,
) -> Result<(Vec<ResourceEntry>, Vec<TextCandidate>)> {
    analyze_with(resources, workspace, &mut crate::no_progress)
}

/// `analyze` con avance por recurso y cancelación.
pub fn analyze_with(
    resources: &[ResourceEntry],
    workspace: &Workspace,
    progress: crate::Progress,
) -> Result<(Vec<ResourceEntry>, Vec<TextCandidate>)> {
    let scanner = TextScanner::default();
    let mut candidates = Vec::new();
    let total = resources.len() as u64;
    for (index, resource) in resources.iter().enumerate() {
        progress(
            index as u64,
            total,
            &format!("Buscando texto · {}", resource.logical_path),
        )?;
        let path = workspace.path("extracted", &resource.logical_path)?;
        candidates.extend(scanner.scan_file(&path, resource)?);
    }
    let analyzed: Vec<ResourceEntry> = resources
        .iter()
        .cloned()
        .map(|mut r| {
            r.analysis_status = AnalysisStatus::Analyzed;
            r
        })
        .collect();
    workspace.write_metadata(
        "text_candidates.json",
        &json!({"candidates": candidates.iter().map(TextCandidate::to_value).collect::<Vec<_>>()}),
    )?;
    workspace.write_metadata(
        "resources.json",
        &json!({"resources": analyzed.iter().map(ResourceEntry::to_value).collect::<Vec<_>>()}),
    )?;
    workspace.write_metadata("text_detection.json", &json!({"mode": "conservative_strings", "candidates": candidates.len(), "indexed_tables": 0}))?;
    progress(
        1,
        1,
        &format!("{} candidatos encontrados", candidates.len()),
    )?;
    Ok((analyzed, candidates))
}

/// «Marcar resultados»: una interpretación por rango de bytes, en el orden de la tabla.
pub fn mark_results(candidates: &[TextCandidate]) -> Vec<TextCandidate> {
    let rows = crate::selection::select_compatible(candidates, None, &BTreeSet::new());
    rows.into_iter().map(|r| candidates[r].clone()).collect()
}

/// «Exportar marcados…»: genera el proyecto editorial.
pub fn export(
    destination: &Path,
    image: &InputImage,
    selected: &[TextCandidate],
    source_language: &str,
    target_language: &str,
    workspace: &Workspace,
) -> Result<Vec<TranslationUnit>> {
    let platform = image
        .selected_platform
        .as_deref()
        .ok_or_else(|| Error::validation("Falta la plataforma"))?;
    crate::project::generate(
        destination,
        image,
        platform,
        selected,
        source_language,
        target_language,
        Some(workspace),
    )
}

/// Valores JSON de una lista de recursos (para informes y comparaciones).
pub fn resources_value(resources: &[ResourceEntry]) -> Value {
    Value::Array(resources.iter().map(ResourceEntry::to_value).collect())
}
