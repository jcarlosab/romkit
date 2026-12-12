//! Corpus diferencial de imágenes de Studio: `export_images` en Rust produce el mismo
//! `imagenes.json` (byte a byte) y los mismos archivos que Base
//! (`tests/parity/reference/images-corpus.json`, generado con Python).

use base64::Engine;
use romkit_core::images::export_images;
use romkit_core::workspace::Workspace;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/images-corpus.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn export_matches_base() {
    let corpus = corpus();
    for case in corpus["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(temporary.path()).unwrap();
        let resources: Vec<String> = case["resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap().to_owned())
            .collect();
        for logical in &resources {
            let target = workspace.path("extracted", logical).unwrap();
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            let content = base64::engine::general_purpose::STANDARD
                .decode(corpus["data"][logical].as_str().unwrap())
                .unwrap();
            std::fs::write(target, content).unwrap();
        }
        if let Some(sha) = case["source_sha256"].as_str() {
            let metadata = workspace.path("metadata", "source.json").unwrap();
            std::fs::create_dir_all(metadata.parent().unwrap()).unwrap();
            std::fs::write(metadata, format!("{{\"sha256\": \"{sha}\"}}")).unwrap();
        }
        let out = temporary.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let mut messages = 0;
        let result = export_images(&resources, &workspace, &out, &mut |_, _, _| {
            messages += 1;
            Ok(())
        })
        .unwrap();
        let expected = &case["expected"];
        assert_eq!(
            result.count as u64,
            expected["count"].as_u64().unwrap(),
            "{name}: imágenes"
        );
        assert!(messages > 0, "{name}: progreso");
        if expected["manifest"].is_null() {
            assert_eq!(
                result.path,
                std::fs::canonicalize(&out).unwrap(),
                "{name}: sin carpeta nueva"
            );
            assert_eq!(
                std::fs::read_dir(&out).unwrap().count(),
                0,
                "{name}: nada publicado"
            );
            continue;
        }
        assert_eq!(
            result.containers as u64,
            expected["containers"].as_u64().unwrap(),
            "{name}: contenedores"
        );
        assert_eq!(
            result.duplicates as u64,
            expected["duplicates"].as_u64().unwrap(),
            "{name}: duplicados"
        );
        assert_eq!(
            result.warnings as u64,
            expected["warnings"].as_u64().unwrap(),
            "{name}: avisos"
        );
        let manifest = std::fs::read_to_string(result.path.join("imagenes.json")).unwrap();
        assert_eq!(
            manifest,
            expected["manifest"].as_str().unwrap(),
            "{name}: imagenes.json"
        );
        let mut files = BTreeMap::new();
        for entry in walkdir::WalkDir::new(&result.path).sort_by_file_name() {
            let entry = entry.unwrap();
            if entry.file_type().is_file() && entry.file_name() != "imagenes.json" {
                let relative = entry
                    .path()
                    .strip_prefix(&result.path)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.insert(
                    relative,
                    Value::String(romkit_core::sha256_hex(
                        &std::fs::read(entry.path()).unwrap(),
                    )),
                );
            }
        }
        let expected_files: BTreeMap<String, Value> = expected["files"]
            .as_object()
            .unwrap()
            .clone()
            .into_iter()
            .collect();
        assert_eq!(files, expected_files, "{name}: archivos exportados");
        let leftovers: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            leftovers.len(),
            1,
            "{name}: solo la carpeta publicada, sin temporales: {leftovers:?}"
        );
    }
}

#[test]
fn cancelling_publishes_nothing() {
    let corpus = corpus();
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::new(temporary.path()).unwrap();
    let resources: Vec<String> = corpus["data"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    for logical in &resources {
        let target = workspace.path("extracted", logical).unwrap();
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(
            target,
            base64::engine::general_purpose::STANDARD
                .decode(corpus["data"][logical].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
    }
    let out = temporary.path().join("out");
    std::fs::create_dir(&out).unwrap();
    for limit in [0, 5, 40] {
        let mut calls = 0;
        let result = export_images(&resources, &workspace, &out, &mut |_, _, _| {
            calls += 1;
            if calls > limit {
                Err(romkit_core::Error::cancelled())
            } else {
                Ok(())
            }
        });
        assert!(result.unwrap_err().is_cancelled(), "límite {limit}");
        assert_eq!(
            std::fs::read_dir(&out).unwrap().count(),
            0,
            "límite {limit}: nada publicado ni temporales"
        );
    }
}
