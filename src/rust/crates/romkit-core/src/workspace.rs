//! Workspace técnico (`.romkit/`): metadatos, extracción y caché fuera del proyecto editorial.

use crate::error::{Error, Result};
use crate::model::InputImage;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

pub const AREAS: [&str; 6] = [
    "source",
    "extracted",
    "analysis",
    "metadata",
    "build",
    "cache",
];

pub struct Workspace {
    project_root: PathBuf,
}

impl Workspace {
    pub fn new(project_root: &Path) -> Result<Self> {
        Ok(Self {
            project_root: std::path::absolute(project_root)?,
        })
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn root(&self) -> Result<PathBuf> {
        let root = self.project_root.join(".romkit");
        if root.is_symlink() {
            return Err(Error::workspace(
                ".romkit must not redirect to another directory",
            ));
        }
        Ok(root)
    }

    pub fn area(&self, area: &str) -> Result<PathBuf> {
        if !AREAS.contains(&area) {
            return Err(Error::workspace(format!("Unknown workspace area: {area}")));
        }
        let path = self.root()?.join(area);
        if path.is_symlink() {
            return Err(Error::workspace(format!(
                "Path is outside workspace: {}",
                path.display()
            )));
        }
        Ok(path)
    }

    /// Ruta relativa dentro de un área, sin `..` ni rutas absolutas.
    pub fn path(&self, area: &str, relative: &str) -> Result<PathBuf> {
        let rel = Path::new(relative);
        if relative.is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(Error::workspace(
                "Expected a relative file path without traversal",
            ));
        }
        Ok(self.area(area)?.join(rel))
    }

    fn source_path(&self) -> Result<PathBuf> {
        self.path("metadata", "source.json")
    }

    /// Registra la imagen original; un workspace pertenece a una sola imagen.
    pub fn register_source(&self, image: &InputImage) -> Result<()> {
        let source = std::fs::canonicalize(&image.path)?;
        if !source.is_file() {
            return Err(Error::workspace("Source image must be a file"));
        }
        if let Ok(root) = std::fs::canonicalize(self.root()?) {
            if source.starts_with(root) {
                return Err(Error::workspace("Original image must be outside .romkit"));
            }
        }
        let platform = image
            .selected_platform
            .clone()
            .or_else(|| image.detected_platform.clone());
        let metadata = json!({
            "path": python_path(&source), "sha256": image.sha256, "size_bytes": image.size_bytes, "platform": platform,
        });
        let destination = self.source_path()?;
        if destination.exists() {
            let current = self.read_metadata("source.json")?;
            let same = current.get("sha256") == metadata.get("sha256")
                && current.get("size_bytes") == metadata.get("size_bytes")
                && current.get("platform") == metadata.get("platform")
                && current
                    .get("path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .and_then(|p| std::fs::canonicalize(p).ok())
                    == Some(source);
            if !same {
                return Err(Error::workspace(
                    "Workspace already belongs to a different source image",
                ));
            }
            return Ok(());
        }
        self.write(&destination, &metadata)
    }

    pub fn write_metadata(&self, relative: &str, data: &Value) -> Result<PathBuf> {
        let destination = self.path("metadata", relative)?;
        if destination == self.source_path()? {
            return Err(Error::workspace(
                "Source metadata is reserved; use register_source",
            ));
        }
        self.write(&destination, data)?;
        Ok(destination)
    }

    fn write(&self, destination: &Path, data: &Value) -> Result<()> {
        let mut content =
            serde_json::to_string_pretty(data).map_err(|e| Error::serialization(e.to_string()))?;
        content.push('\n');
        crate::project::atomic_write(destination, content.as_bytes())
    }

    pub fn read_metadata(&self, relative: &str) -> Result<Value> {
        let text = std::fs::read_to_string(self.path("metadata", relative)?)?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| Error::serialization("Invalid workspace metadata JSON"))?;
        if !value.is_object() {
            return Err(Error::serialization("Workspace metadata must be an object"));
        }
        Ok(value)
    }
}

/// Ruta como la escribe Python en Windows (sin el prefijo `\\?\` de `canonicalize`).
pub fn python_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix(r"\\?\")
        .map(str::to_owned)
        .unwrap_or_else(|| s.into_owned())
}
