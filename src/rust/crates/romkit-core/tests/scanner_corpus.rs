//! Corpus diferencial del escáner: mismos candidatos, veredictos e IDs que Base
//! (`tests/parity/reference/scanner-corpus.json`, generado con Python).

use romkit_core::model::{AnalysisStatus, ResourceEntry};
use romkit_core::project::stable_unit_id;
use romkit_core::text::{plausible_text, TextScanner};
use serde_json::Value;
use std::path::Path;

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/scanner-corpus.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn scanner_matches_base_on_every_sample() {
    let corpus = corpus();
    let scanner = TextScanner::default();
    let mut failures = Vec::new();
    for case in corpus["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let data = unhex(case["data"].as_str().unwrap());
        let resource = ResourceEntry {
            resource_id: format!("resource.{name}"),
            logical_path: format!("CORPUS/{name}.BIN"),
            size_bytes: data.len() as u64,
            sha256: "0".repeat(64),
            detected_type: "unknown".into(),
            analysis_status: AnalysisStatus::Unknown,
            type_status: "unknown".into(),
            extension: String::new(),
        };
        let found: Vec<Value> = scanner
            .scan(&data, &resource)
            .iter()
            .map(|c| c.to_value())
            .collect();
        if found != *case["candidates"].as_array().unwrap() {
            failures.push(format!(
                "{name}\n  Base: {}\n  Rust: {}",
                serde_json::to_string(&case["candidates"]).unwrap(),
                serde_json::to_string(&found).unwrap()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} muestras distintas:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn plausibility_matches_base() {
    let corpus = corpus();
    let wrong: Vec<String> = corpus["plausible"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| {
            plausible_text(v["text"].as_str().unwrap()) != v["plausible"].as_bool().unwrap()
        })
        .map(|v| {
            format!(
                "{:?} -> Base {}",
                v["text"].as_str().unwrap(),
                v["plausible"]
            )
        })
        .collect();
    assert!(wrong.is_empty(), "Veredictos distintos: {wrong:?}");
}

#[test]
fn stable_ids_match_base() {
    for case in corpus()["ids"].as_array().unwrap() {
        let id = stable_unit_id(
            case["path"].as_str().unwrap(),
            case["offset"].as_u64().unwrap(),
            case["encoding"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(id, case["id"].as_str().unwrap(), "{case}");
    }
}
