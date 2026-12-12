//! Corpus diferencial de Translator: el núcleo Rust decide lo mismo que Base
//! (`tests/parity/reference/translator-corpus.json`, generado con Python).

use romkit_core::characters::{inspect_characters, plan_substitutions, spans, CONTROLS};
use romkit_core::model::TranslationUnit;
use romkit_core::suggestions::{html_unescape, parse_suggestion, request_url};
use romkit_core::validation::validate_translation;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::LazyLock;

static CORPUS: LazyLock<Value> = LazyLock::new(|| {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/translator-corpus.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
});

fn units() -> Vec<TranslationUnit> {
    CORPUS["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| TranslationUnit::from_value(u).unwrap())
        .collect()
}

fn compare(name: &str, expected: &[Value], actual: Vec<Value>) {
    assert_eq!(expected.len(), actual.len(), "{name}: número de casos");
    let wrong: Vec<String> = expected
        .iter()
        .zip(&actual)
        .enumerate()
        .filter(|(_, (e, a))| e != a)
        .map(|(i, (e, a))| format!("[{i}]\n  Base: {e}\n  Rust: {a}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "{name}: {} casos distintos\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn validation_matches_base() {
    let actual = units()
        .iter()
        .map(|u| validate_translation(u).to_value())
        .collect();
    compare(
        "validaciones",
        CORPUS["validations"].as_array().unwrap(),
        actual,
    );
}

#[test]
fn controls_and_spans_match_base() {
    let cases = CORPUS["controls"].as_array().unwrap();
    let actual = cases
        .iter()
        .map(|c| {
            let text = c["text"].as_str().unwrap();
            json!({"text": text, "found": CONTROLS.find_iter(text).map(|m| m.as_str()).collect::<Vec<_>>()})
        })
        .collect();
    compare("controles", cases, actual);
    let actual = units()
        .iter()
        .map(|u| {
            json!(spans(u)
                .into_iter()
                .map(|(p, t)| json!([p, t]))
                .collect::<Vec<_>>())
        })
        .collect();
    compare("tramos", CORPUS["spans"].as_array().unwrap(), actual);
}

#[test]
fn characters_and_plans_match_base() {
    let units = units();
    let actual = inspect_characters(&units)
        .into_iter()
        .map(|i| {
            json!({"character": i.character.to_string(), "occurrences": i.occurrences, "entries": i.entries,
                   "encodings": i.encodings, "unsupported": i.unsupported})
        })
        .collect();
    compare(
        "caracteres",
        CORPUS["characters"].as_array().unwrap(),
        actual,
    );
    let plans = CORPUS["plans"].as_array().unwrap();
    let actual = plans
        .iter()
        .map(|p| {
            let mapping: Vec<(char, String)> = p["mapping"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.chars().next().unwrap(), v.as_str().unwrap().to_owned()))
                .collect();
            let result = match plan_substitutions(&units, &mapping) {
                Err(e) => json!({"error": e.message}),
                Ok(plan) => json!({
                    "mapping": plan.mapping.iter().map(|(c, t)| json!([c.to_string(), t])).collect::<Vec<_>>(),
                    "occurrences": plan.occurrences,
                    "invalid_entries": plan.invalid_entries,
                    "changes": plan.changes.iter().map(|c| json!({"row": c.row, "target": c.after.target, "status": c.after.status.as_str()})).collect::<Vec<_>>(),
                }),
            };
            json!({"mapping": p["mapping"], "result": result})
        })
        .collect();
    compare("sustituciones", plans, actual);
}

#[test]
fn suggestions_match_base() {
    let cases = CORPUS["unescape"].as_array().unwrap();
    let actual = cases
        .iter()
        .map(|c| json!({"text": c["text"], "result": html_unescape(c["text"].as_str().unwrap())}))
        .collect();
    compare("html.unescape", cases, actual);
    let cases = CORPUS["urls"].as_array().unwrap();
    let actual = cases
        .iter()
        .map(|c| {
            let a: Vec<&str> = c["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            match request_url(a[0], a[1], a[2]) {
                Ok(url) => json!({"args": c["args"], "url": url}),
                Err(e) => json!({"args": c["args"], "error": e}),
            }
        })
        .collect();
    compare("consultas", cases, actual);
    let cases = CORPUS["responses"].as_array().unwrap();
    let actual = cases
        .iter()
        .map(
            |c| match parse_suggestion(c["data"].as_str().unwrap().as_bytes()) {
                Ok(text) => json!({"data": c["data"], "text": text}),
                Err(e) => json!({"data": c["data"], "error": e}),
            },
        )
        .collect();
    compare("respuestas", cases, actual);
}
