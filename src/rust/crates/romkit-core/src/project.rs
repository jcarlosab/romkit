//! Contrato de proyecto: `project.toml`, `text/*.jsonl`, IDs estables y generación.

use crate::error::{Error, Result};
use crate::model::{
    check_fields, check_logical_path, InputImage, ProjectConfig, TextCandidate, TextConstraints,
    TranslationUnit, JSONL_FIELDS,
};
use crate::workspace::Workspace;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

/// `schema.stable_unit_id`: `text.` + 32 hex del SHA-256 de `[ruta, offset, códec]`.
pub fn stable_unit_id(logical_path: &str, offset: u64, encoding: &str) -> Result<String> {
    check_logical_path(logical_path)?;
    crate::model::check_text(encoding, "encoding")?;
    let identity = format!(
        "[{},{},{}]",
        crate::json::dumps_str(logical_path),
        offset,
        crate::json::dumps_str(encoding)
    );
    Ok(format!(
        "text.{}",
        &crate::sha256_hex(identity.as_bytes())[..32]
    ))
}

/// `resource.` + 24 hex del SHA-256 de la ruta lógica.
pub fn resource_id(logical_path: &str) -> String {
    format!(
        "resource.{}",
        &crate::sha256_hex(logical_path.as_bytes())[..24]
    )
}

/// Escritura atómica: archivo temporal en la misma carpeta, `fsync` y reemplazo.
pub fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut temporary = None;
    let result = (|| -> Result<()> {
        for attempt in 0..100u32 {
            let candidate = parent.join(format!(".tmp-romkit-{}-{attempt}", std::process::id()));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(mut file) => {
                    temporary = Some(candidate.clone());
                    file.write_all(content)?;
                    file.sync_all()?;
                    drop(file);
                    std::fs::rename(&candidate, path)?;
                    temporary = None;
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::serialization("No se pudo crear un archivo temporal"))
    })();
    if let Some(t) = temporary {
        let _ = std::fs::remove_file(t);
    }
    result
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `read_jsonl`: una unidad por línea, UTF-8 estricto, campos exactos e IDs únicos.
pub fn read_jsonl(path: &Path) -> Result<Vec<TranslationUnit>> {
    let data = std::fs::read(path)?;
    let name = file_name(path);
    let mut units = Vec::new();
    let mut seen = HashSet::new();
    let mut lines: Vec<&[u8]> = data.split_inclusive(|&b| b == b'\n').collect();
    if data.is_empty() {
        lines.clear();
    }
    for (number, raw) in lines.into_iter().enumerate() {
        let mut parse = || -> std::result::Result<TranslationUnit, String> {
            let line = std::str::from_utf8(raw).map_err(|e| e.to_string())?;
            if crate::pyunicode::strip(line).is_empty() {
                return Err("Línea vacía".into());
            }
            let value = crate::json::parse_strict(line)?;
            let object = value.as_object().ok_or("Expected an object")?;
            let mut allowed = JSONL_FIELDS.to_vec();
            allowed.push("notes");
            check_fields(object, &allowed, &JSONL_FIELDS).map_err(|e| e.message)?;
            let unit = TranslationUnit::from_value(&value).map_err(|e| e.message)?;
            if !seen.insert(unit.id.clone()) {
                return Err(format!("ID duplicado: {}", unit.id));
            }
            Ok(unit)
        };
        units.push(
            parse()
                .map_err(|e| Error::serialization(format!("{name}, línea {}: {e}", number + 1)))?,
        );
    }
    Ok(units)
}

pub fn jsonl_content(units: &[TranslationUnit]) -> Result<String> {
    let ids: HashSet<&str> = units.iter().map(|u| u.id.as_str()).collect();
    if ids.len() != units.len() {
        return Err(Error::serialization("IDs de traducción duplicados"));
    }
    let mut out = String::new();
    for unit in units {
        out.push_str(&unit.to_jsonl());
        out.push('\n');
    }
    Ok(out)
}

pub fn write_jsonl(path: &Path, units: &[TranslationUnit]) -> Result<()> {
    atomic_write(path, jsonl_content(units)?.as_bytes())
}

pub fn read_config(path: &Path) -> Result<ProjectConfig> {
    let wrap = |e: Error| Error::serialization(format!("{}: {}", file_name(path), e.message));
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8(bytes).map_err(|e| wrap(Error::serialization(e.to_string())))?;
    ProjectConfig::from_toml(&text).map_err(wrap)
}

pub fn write_config(path: &Path, config: &ProjectConfig) -> Result<()> {
    atomic_write(path, config.to_toml().as_bytes())
}

/// `ProjectGenerator.generate`: crea o actualiza un proyecto sin perder ediciones.
pub fn generate(
    destination: &Path,
    image: &InputImage,
    platform: &str,
    candidates: &[TextCandidate],
    source_language: &str,
    target_language: &str,
    workspace: Option<&Workspace>,
) -> Result<Vec<TranslationUnit>> {
    let destination = std::path::absolute(destination)?;
    let config = ProjectConfig::new(platform, &image.sha256, source_language, target_language)?;
    if candidates.is_empty() {
        return Err(Error::validation(
            "Selecciona al menos un candidato de texto confirmado",
        ));
    }
    let mut ordered: Vec<&TextCandidate> = candidates.iter().collect();
    ordered.sort_by(|a, b| {
        (&a.logical_path, a.offset, &a.encoding).cmp(&(&b.logical_path, b.offset, &b.encoding))
    });
    let mut units = Vec::new();
    let mut previous_end: HashMap<&str, u64> = HashMap::new();
    for candidate in ordered {
        if candidate.offset
            < *previous_end
                .get(candidate.logical_path.as_str())
                .unwrap_or(&0)
        {
            return Err(Error::validation(format!(
                "Candidatos solapados: {}; selecciona una sola codificación",
                candidate.logical_path
            )));
        }
        previous_end.insert(&candidate.logical_path, candidate.end());
        let mut unit = TranslationUnit::new(
            stable_unit_id(
                &candidate.logical_path,
                candidate.offset,
                &candidate.encoding,
            )?,
            candidate.text.clone(),
        );
        unit.encoding = Some(candidate.encoding.clone());
        unit.constraints = TextConstraints {
            max_bytes: Some(candidate.length_bytes),
            ..Default::default()
        };
        unit.validate()?;
        units.push(unit);
    }
    let config_path = destination.join("project.toml");
    let text_path = destination.join("text").join("main.jsonl");
    if config_path.exists() && read_config(&config_path)? != config {
        return Err(Error::validation(
            "El destino ya contiene un proyecto con otra configuración",
        ));
    }
    if text_path.exists() {
        let old: HashMap<String, TranslationUnit> = read_jsonl(&text_path)?
            .into_iter()
            .map(|u| (u.id.clone(), u))
            .collect();
        let same_ids = old.len() == units.len() && units.iter().all(|u| old.contains_key(&u.id));
        if !same_ids || units.iter().any(|u| old[&u.id].source != u.source) {
            return Err(Error::validation(
                "El destino ya contiene textos diferentes; elige otra carpeta",
            ));
        }
        units = units.iter().map(|u| old[&u.id].clone()).collect();
    }
    let own;
    let workspace = match workspace {
        Some(w) => w,
        None => {
            own = Workspace::new(&destination)?;
            &own
        }
    };
    let mut registered = image.clone();
    registered.selected_platform = Some(platform.to_owned());
    workspace.register_source(&registered)?;
    let source = std::fs::canonicalize(&image.path)?;
    for path in [&config_path, &text_path] {
        if path.is_symlink() {
            return Err(Error::validation(
                "Un archivo del proyecto sale de la carpeta destino",
            ));
        }
        if path.exists() && std::fs::canonicalize(path)? == source {
            return Err(Error::validation(
                "El proyecto no puede sobrescribir la imagen original",
            ));
        }
    }
    write_config(&config_path, &config)?;
    write_jsonl(&text_path, &units)?;
    Ok(units)
}

/// Archivos JSONL de un proyecto en el orden de Base (`sorted(glob("*.jsonl"))`).
pub fn text_files(root: &Path) -> Result<Vec<PathBuf>> {
    let text_root = root.join("text");
    if !text_root.is_dir() || text_root.is_symlink() {
        return Err(Error::serialization(
            "El proyecto necesita una carpeta text con archivos JSONL",
        ));
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&text_root)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(Error::serialization(
            "No hay archivos text/*.jsonl en el proyecto",
        ));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_match_python() {
        // Valores de la referencia de paridad (tests/parity).
        assert_eq!(
            stable_unit_id("PSP_GAME/USRDIR/TEXT.BIN", 2, "ascii").unwrap(),
            "text.5d36d5af097e792053f341034dab596e"
        );
        assert!(stable_unit_id("../x", 0, "ascii").is_err());
    }

    #[test]
    fn rejects_unknown_and_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.jsonl");
        let line = r#"{"id":"a","source":"Hi","target":"","status":"untranslated","context":"","encoding":null,"constraints":{},"tokens":[],"notes":""}"#;
        std::fs::write(&path, format!("{line}\n")).unwrap();
        assert_eq!(read_jsonl(&path).unwrap()[0].to_jsonl(), line);
        std::fs::write(
            &path,
            line.replace("\"notes\":\"\"", "\"notes\":\"\",\"x\":1"),
        )
        .unwrap();
        assert_eq!(
            read_jsonl(&path).unwrap_err().kind,
            crate::ErrorKind::Serialization
        );
        std::fs::write(&path, line.replace(",\"tokens\":[]", "")).unwrap();
        assert!(read_jsonl(&path).is_err());
        std::fs::write(&path, format!("{line}\n\n")).unwrap();
        assert!(read_jsonl(&path).unwrap_err().message.contains("línea 2"));
    }
}
