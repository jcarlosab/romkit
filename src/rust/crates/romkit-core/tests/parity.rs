//! Puerta de paridad PSP: el núcleo Rust debe reproducir la referencia de Base
//! (`tests/parity/reference`, generada con Python) sección a sección y byte a byte.

use romkit_core::model::TranslationStatus;
use romkit_core::session::ProjectSession;
use romkit_core::workspace::Workspace;
use romkit_core::{project, sha256_file, studio};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn reference_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/parity/reference")
}

fn sha(path: &Path) -> String {
    sha256_file(path).unwrap().0
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// `_tree` de la referencia: rutas relativas POSIX, con `/` final en carpetas.
fn tree(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .map(|e| {
            let e = e.unwrap();
            let rel = e
                .path()
                .strip_prefix(root)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            if e.file_type().is_dir() {
                format!("{rel}/")
            } else {
                rel
            }
        })
        .collect();
    out.sort();
    out
}

fn copy_tree(from: &Path, to: &Path) {
    for e in walkdir::WalkDir::new(from) {
        let e = e.unwrap();
        let target = to.join(e.path().strip_prefix(from).unwrap());
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
        } else {
            std::fs::copy(e.path(), &target).unwrap();
        }
    }
}

struct Run {
    snapshot: Value,
    project: PathBuf,
    edited: PathBuf,
}

fn run(iso: &Path, work: &Path) -> Run {
    let source = work.join("input.iso");
    std::fs::copy(iso, &source).unwrap();
    let before = (
        std::fs::read(&source).unwrap(),
        std::fs::metadata(&source).unwrap().modified().unwrap(),
    );
    let (workspace_dir, project_dir) = (work.join("workspace"), work.join("project"));
    let workspace = Workspace::new(&workspace_dir).unwrap();

    let (image, _) = studio::open(&source, None, &workspace).unwrap();
    let extracted = studio::extract(&image, &workspace).unwrap();
    let (_, candidates) = studio::analyze(&extracted, &workspace).unwrap();
    let selected = studio::mark_results(&candidates);
    studio::export(&project_dir, &image, &selected, "en", "es-ES", &workspace).unwrap();

    let metadata = workspace_dir.join(".romkit").join("metadata");
    let exported: Vec<Value> = project::read_jsonl(&project_dir.join("text/main.jsonl"))
        .unwrap()
        .iter()
        .map(|u| u.to_value())
        .collect();

    let edited = work.join("edited");
    copy_tree(&project_dir, &edited);
    let mut session = ProjectSession::default();
    session.load(&edited).unwrap();
    let first = session.records[0].unit.clone();
    session.update(0, "Hola", TranslationStatus::Translated, "Revisar contexto");
    session.save().unwrap();
    let mut reopened = ProjectSession::default();
    reopened.load(&edited).unwrap();
    let changed = reopened
        .records
        .iter()
        .find(|r| r.unit.id == first.id)
        .unwrap()
        .unit
        .clone();

    let after = (
        std::fs::read(&source).unwrap(),
        std::fs::metadata(&source).unwrap().modified().unwrap(),
    );
    let snapshot = json!({
        "schema": 1,
        "fixture": {"file": iso.file_name().unwrap().to_string_lossy(), "size": std::fs::metadata(iso).unwrap().len(), "sha256": sha(iso)},
        "open": {"sha256": image.sha256, "size": image.size_bytes, "detected_platform": image.detected_platform, "selected_platform": image.selected_platform},
        "extract": {"resources": studio::resources_value(&extracted)},
        "analyze": {
            "resources": read_json(&metadata.join("resources.json"))["resources"],
            "candidates": read_json(&metadata.join("text_candidates.json"))["candidates"],
            "detection": read_json(&metadata.join("text_detection.json")),
        },
        "export": {
            "selected": selected.iter().map(|c| c.to_value()).collect::<Vec<_>>(),
            "units": exported,
            "files": {"project.toml": sha(&project_dir.join("project.toml")), "text/main.jsonl": sha(&project_dir.join("text/main.jsonl"))},
            "tree": tree(&project_dir),
        },
        "workspace": {"metadata": tree(&metadata)},
        "translator": {
            "edited_id": first.id,
            "unit": changed.to_value(),
            "order": reopened.records.iter().map(|r| r.unit.id.clone()).collect::<Vec<_>>(),
            "files": {"text/main.jsonl": sha(&edited.join("text/main.jsonl"))},
        },
        "source_unchanged": before == after,
        "contracts": {"unknown_jsonl_field": unknown_field_contract(&project_dir, work)},
    });
    Run {
        snapshot,
        project: project_dir,
        edited,
    }
}

/// Base rechaza un campo desconocido en el JSONL y no toca el archivo.
fn unknown_field_contract(project: &Path, work: &Path) -> Value {
    let probe = work.join("unknown-field");
    copy_tree(project, &probe);
    let path = probe.join("text/main.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut record: Value = serde_json::from_str(&lines[0]).unwrap();
    record["x_future_field"] = json!("valor");
    lines[0] = record.to_string();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let before = std::fs::read(&path).unwrap();
    let mut session = ProjectSession::default();
    let result = session.load(&probe);
    let unchanged = std::fs::read(&path).unwrap() == before;
    match result {
        Ok(()) => json!({"loads": true, "file_unchanged": unchanged}),
        Err(e) => {
            json!({"loads": false, "error": e.kind.python_name(), "file_unchanged": unchanged})
        }
    }
}

#[test]
fn rust_core_matches_base_reference() {
    let reference_root = reference_dir();
    let reference = read_json(&reference_root.join("psp-synthetic.json"));
    let work = tempfile::tempdir().unwrap();
    let result = run(&reference_root.join("psp-synthetic.iso"), work.path());
    let mut differences = Vec::new();
    for (section, expected) in reference.as_object().unwrap() {
        if result.snapshot.get(section) != Some(expected) {
            differences.push(format!(
                "== {section}\nBase: {}\nRust: {}",
                serde_json::to_string_pretty(expected).unwrap(),
                serde_json::to_string_pretty(&result.snapshot[section.as_str()]).unwrap()
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "Secciones distintas de la referencia:\n{}",
        differences.join("\n")
    );
    for (name, root) in [("project", &result.project), ("edited", &result.edited)] {
        for relative in ["project.toml", "text/main.jsonl"] {
            let expected = std::fs::read(
                reference_root
                    .join("psp-synthetic")
                    .join(name)
                    .join(relative),
            )
            .unwrap();
            assert_eq!(
                std::fs::read(root.join(relative)).unwrap(),
                expected,
                "{name}/{relative} no coincide byte a byte"
            );
        }
    }
}

#[test]
fn reopening_an_existing_workspace_reuses_the_extraction() {
    let reference_root = reference_dir();
    let work = tempfile::tempdir().unwrap();
    let source = work.path().join("input.iso");
    std::fs::copy(reference_root.join("psp-synthetic.iso"), &source).unwrap();
    let workspace = Workspace::new(&work.path().join("ws")).unwrap();
    let (image, existing) = studio::open(&source, None, &workspace).unwrap();
    assert!(existing.is_empty());
    let first = studio::extract(&image, &workspace).unwrap();
    let (_, again) = studio::open(&source, None, &workspace).unwrap();
    assert_eq!(again, first);
    // Otra imagen no puede reutilizar el mismo workspace.
    let other = work.path().join("other.iso");
    let mut bytes = std::fs::read(&source).unwrap();
    bytes.push(0);
    std::fs::write(&other, bytes).unwrap();
    assert!(studio::open(&other, Some("psp"), &workspace).is_err());
}
