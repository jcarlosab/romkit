//! Corpus diferencial de reinserción de imágenes: con la misma ISO y las mismas
//! ediciones, Rust escribe la misma ISO que Base (SHA-256) o falla con el mismo error
//! (`tests/parity/reference/rebuild-corpus.json`, generado con Python).

use base64::Engine;
use romkit_core::images::export_images;
use romkit_core::iso9660::IsoImage;
use romkit_core::model::InputImage;
use romkit_core::rebuild::rebuild_images;
use romkit_core::workspace::Workspace;
use serde_json::Value;
use std::path::Path;

#[test]
fn rebuild_matches_base() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/rebuild-corpus.json");
    let corpus: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let b64 = base64::engine::general_purpose::STANDARD;
    let packed = b64.decode(corpus["iso_zlib"].as_str().unwrap()).unwrap();
    let iso_bytes = romkit_core::zlib::decompress(&packed, 15, usize::MAX)
        .unwrap()
        .data;
    let sha = corpus["iso_sha256"].as_str().unwrap();
    assert_eq!(romkit_core::sha256_hex(&iso_bytes), sha);
    let root = tempfile::tempdir().unwrap();
    let iso = root.path().join("base.iso");
    std::fs::write(&iso, &iso_bytes).unwrap();
    let image = InputImage {
        path: iso.clone(),
        size_bytes: iso_bytes.len() as u64,
        sha256: sha.into(),
        detected_platform: Some("psp".into()),
        selected_platform: Some("psp".into()),
    };
    for scenario in corpus["scenarios"].as_array().unwrap() {
        let name = scenario["name"].as_str().unwrap();
        let work = root.path().join(name);
        let workspace = Workspace::new(&work).unwrap();
        let opened = IsoImage::open(&iso).unwrap();
        opened
            .extract_all(&workspace.area("extracted").unwrap())
            .unwrap();
        let resources: Vec<String> = opened
            .walk()
            .unwrap()
            .into_iter()
            .filter(|e| !e.is_directory)
            .map(|e| e.logical_path)
            .collect();
        drop(opened);
        let metadata = workspace.path("metadata", "source.json").unwrap();
        std::fs::create_dir_all(metadata.parent().unwrap()).unwrap();
        std::fs::write(metadata, format!("{{\"sha256\": \"{sha}\"}}")).unwrap();
        let out = work.join("out");
        std::fs::create_dir(&out).unwrap();
        let exported =
            export_images(&resources, &workspace, &out, &mut romkit_core::no_progress).unwrap();
        for (file, content) in scenario["files"].as_object().unwrap() {
            std::fs::write(
                exported.path.join(file),
                b64.decode(content.as_str().unwrap()).unwrap(),
            )
            .unwrap();
        }
        if let Some(change) = scenario["manifest"].as_str() {
            let manifest_path = exported.path.join("imagenes.json");
            let mut manifest: Value =
                serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
            match change {
                "schema" => manifest["schema_version"] = 1.into(),
                "escape" => {
                    manifest["images"][0]["file"] = "../fuera.png".into();
                    manifest["images"][0]["sha256"] = "0".repeat(64).into();
                }
                "source" => manifest["source_sha256"] = "f".repeat(64).into(),
                other => panic!("{other}"),
            }
            std::fs::write(
                manifest_path,
                serde_json::to_string_pretty(&manifest).unwrap(),
            )
            .unwrap();
        }
        let destination = work.join("nueva.iso");
        if scenario["destination"] == "exists" {
            std::fs::write(&destination, b"ocupado").unwrap();
        }
        let result = rebuild_images(
            &exported.path,
            &workspace,
            &image,
            &destination,
            &mut romkit_core::no_progress,
        );
        let expected = &scenario["expected"];
        match (result, expected["error"].as_str()) {
            (Ok(built), None) => {
                let output = std::fs::read(&built.path).unwrap();
                assert_eq!(
                    romkit_core::sha256_hex(&output),
                    expected["iso_sha256"].as_str().unwrap(),
                    "{name}: ISO"
                );
                assert_eq!(
                    built.images as u64,
                    expected["images"].as_u64().unwrap(),
                    "{name}: apariciones"
                );
                assert_eq!(
                    built.resources as u64,
                    expected["resources"].as_u64().unwrap(),
                    "{name}: recursos"
                );
            }
            (Err(error), Some(message)) => {
                assert_eq!(error.message, message, "{name}: error");
                if scenario["destination"] != "exists" {
                    assert!(!destination.exists(), "{name}: no se publica nada si falla");
                }
            }
            (Ok(_), Some(message)) => panic!("{name}: Base falla con «{message}» y Rust no"),
            (Err(error), None) => panic!("{name}: Rust falla con «{}» y Base no", error.message),
        }
        let leftovers: Vec<_> = std::fs::read_dir(&work)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter(|n| n.starts_with(".romkit-") && n.ends_with(".iso"))
            .collect();
        assert!(leftovers.is_empty(), "{name}: temporales {leftovers:?}");
    }
    assert_eq!(
        romkit_core::sha256_file(&iso).unwrap().0,
        sha,
        "la ISO original no cambia"
    );
}
