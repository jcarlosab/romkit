//! Paridad con Base: `tests/parity/reference/scraper-corpus.json` (generado por la
//! versión Python antes de retirarla).

use base64::Engine;
use romkit_scraper::export::{image_extension, Export};
use romkit_scraper::matching::{
    automatic, automatic_steamgriddb, index_candidates, indexed_candidates, normalized, search,
};
use romkit_scraper::migrate::{migrate_covers, migration_system};
use romkit_scraper::sources::{libretro, steamgriddb, FetchError};
use romkit_scraper::{pypath, urls, Candidate};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/scraper-corpus.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("corpus")).expect("JSON")
}

fn b64(s: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(s.as_str().unwrap())
        .unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn to_json(c: &Candidate) -> Value {
    json!([c.name, c.url, c.source, c.page, c.license, c.score])
}

fn from_json(v: &Value) -> Candidate {
    Candidate {
        name: s(&v[0]).into(),
        url: s(&v[1]).into(),
        source: s(&v[2]).into(),
        page: s(&v[3]).into(),
        license: s(&v[4]).into(),
        score: v[5].as_f64(),
    }
}

#[test]
fn names_match_base() {
    let corpus = corpus();
    let cases = corpus["normalized"].as_array().unwrap();
    let wrong: Vec<_> = cases
        .iter()
        .filter(|c| normalized(s(&c[0])) != s(&c[1]))
        .map(|c| {
            (
                s(&c[0]).to_owned(),
                s(&c[1]).to_owned(),
                normalized(s(&c[0])),
            )
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} de {} difieren: {:#?}",
        wrong.len(),
        cases.len(),
        &wrong[..wrong.len().min(15)]
    );
    // Divergencia: Base falla con «()»; Rust lo conserva como texto.
    for case in corpus["normalized_errors"].as_array().unwrap() {
        assert_eq!(s(&case[1]), "AttributeError");
        assert!(normalized(s(&case[0])).contains("game"));
    }
    for case in corpus["ratio"].as_array().unwrap() {
        assert_eq!(
            romkit_scraper::difflib::ratio(s(&case[0]), s(&case[1])),
            case[2].as_f64().unwrap(),
            "{case}"
        );
    }
    for case in corpus["migration_system"].as_array().unwrap() {
        assert_eq!(
            migration_system(s(&case[0]), s(&case[1])),
            s(&case[2]),
            "{case}"
        );
    }
    for case in corpus["public_url"].as_array().unwrap() {
        let expected = match &case[1] {
            Value::String(t) => Ok(t.clone()),
            other => Err(s(&other["error"]).to_owned()),
        };
        assert_eq!(urls::public_url(s(&case[0])), expected, "{case}");
    }
    for case in corpus["image_extension"].as_array().unwrap() {
        assert_eq!(
            image_extension(&b64(&case[0])).ok(),
            case[1].as_str(),
            "{case}"
        );
    }
}

#[test]
fn choices_match_base() {
    let corpus = corpus();
    for case in corpus["automatic"].as_array().unwrap() {
        let candidates: Vec<Candidate> = case["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Candidate::new(s(&c[0]), s(&c[1]), "Libretro"))
            .collect();
        let position =
            |m: Option<&Candidate>| m.map(|m| candidates.iter().position(|c| c == m).unwrap());
        let found = position(automatic(s(&case["stem"]), &candidates, s(&case["region"])));
        assert_eq!(found, case["result"].as_u64().map(|v| v as usize), "{case}");
        let index = index_candidates(&candidates);
        let pool = indexed_candidates(s(&case["stem"]), &index, &candidates);
        let found = position(automatic(s(&case["stem"]), &pool, s(&case["region"])));
        assert_eq!(
            found,
            case["indexed"].as_u64().map(|v| v as usize),
            "{case}"
        );
    }
    for group in corpus["search"].as_array().unwrap() {
        let catalog: Vec<Candidate> = group["catalog"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(k, n)| Candidate::new(s(n), &format!("https://example.com/{k}"), "Libretro"))
            .collect();
        for case in group["cases"].as_array().unwrap() {
            let found: Vec<usize> = search(s(&case["query"]), &catalog)
                .iter()
                .map(|f| catalog.iter().position(|c| c == f).unwrap())
                .collect();
            let expected: Vec<usize> = case["result"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as usize)
                .collect();
            assert_eq!(found, expected, "{}", case["query"]);
        }
    }
    for case in corpus["steam_auto"].as_array().unwrap() {
        let candidates: Vec<Candidate> = case["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Candidate {
                score: c[2].as_f64(),
                ..Candidate::new(s(&c[0]), s(&c[1]), "SteamGridDB")
            })
            .collect();
        let found = automatic_steamgriddb(s(&case["stem"]), &candidates).map(|c| to_json(&c));
        assert_eq!(found.unwrap_or(Value::Null), case["result"], "{case}");
    }
}

#[test]
fn sources_match_base() {
    let corpus = corpus();
    for case in corpus["steamgriddb"].as_array().unwrap() {
        let mut calls = Vec::new();
        let responses = &case["responses"];
        let reasons = &case["reasons"];
        let mut fake = |url: &str, headers: &[(&str, &str)]| -> Result<Vec<u8>, FetchError> {
            let auth = headers
                .iter()
                .find(|(k, _)| *k == "Authorization")
                .map(|(_, v)| v.to_string());
            calls.push(json!([url, auth]));
            let path = url
                .strip_prefix("https://www.steamgriddb.com/api/v2/")
                .unwrap();
            let route = if path.starts_with("search/autocomplete/") {
                "autocomplete"
            } else {
                path.split('?').next().unwrap()
            };
            match &responses[route] {
                Value::Number(code) => {
                    let code = code.as_u64().unwrap() as u16;
                    Err(FetchError {
                        status: Some(code),
                        message: format!("HTTP Error {code}: {}", s(&reasons[code.to_string()])),
                    })
                }
                body => Ok(s(body).as_bytes().to_vec()),
            }
        };
        let titles: Option<HashSet<String>> = case["titles"]
            .as_array()
            .map(|t| t.iter().map(|n| normalized(s(n))).collect());
        let result = steamgriddb(
            s(&case["query"]),
            s(&case["key"]),
            titles.as_ref(),
            &mut fake,
        );
        match result {
            Ok(found) => assert_eq!(
                Value::Array(found.iter().map(to_json).collect()),
                case["candidates"],
                "{}",
                case["name"]
            ),
            Err(e) => assert_eq!(e, s(&case["error"]), "{}", case["name"]),
        }
        assert_eq!(Value::Array(calls), case["calls"], "{}", case["name"]);
    }
    for case in corpus["libretro"].as_array().unwrap() {
        let data = b64(&case["html"]);
        let mut fake =
            |_: &str, _: &[(&str, &str)]| -> Result<Vec<u8>, FetchError> { Ok(data.clone()) };
        match libretro("Nintendo - Game Boy", &mut fake) {
            Ok(found) => assert_eq!(
                Value::Array(found.iter().map(to_json).collect()),
                case["candidates"],
                "{}",
                case["name"]
            ),
            Err(e) => assert_eq!(e, s(&case["error"]), "{}", case["name"]),
        }
    }
}

// --- Árboles de archivos ---------------------------------------------------------

fn root_dir(temp: &Path) -> PathBuf {
    PathBuf::from(pypath::display(&temp.canonicalize().unwrap()))
}

fn placeholders(text: &str, root: &Path) -> String {
    text.replace("<ROOT_POSIX>", &pypath::posix(root))
        .replace("<ROOT>", &pypath::display(root))
}

fn unplace(text: &str, root: &Path) -> String {
    text.replace(&pypath::display(root), "<ROOT>")
        .replace(&pypath::posix(root), "<ROOT_POSIX>")
}

fn materialize(root: &Path, files: &Value) {
    for (rel, content) in files.as_object().unwrap() {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if let Some(text) = content["text"].as_str() {
            let text = placeholders(text, root);
            let bytes = match content["encoding"].as_str() {
                Some("latin-1") => text.chars().map(|c| c as u32 as u8).collect(),
                _ => text.into_bytes(),
            };
            std::fs::write(&path, bytes).unwrap();
        } else {
            std::fs::write(&path, b64(&content["b64"])).unwrap();
        }
    }
}

fn snapshot(root: &Path) -> Value {
    let mut out = BTreeMap::new();
    for entry in walk(root) {
        let rel = pypath::posix(entry.strip_prefix(root).unwrap());
        let data = std::fs::read(&entry).unwrap();
        let name = pypath::file_name(&entry).to_lowercase();
        let textual = [".xml", ".json", ".bak"]
            .iter()
            .any(|e| pypath::suffix(&name) == *e);
        let value = match std::str::from_utf8(&data) {
            Ok(text) if textual => json!({"text": unplace(text, root)}),
            _ => json!({"sha256": format!("{:x}", Sha256::digest(&data))}),
        };
        out.insert(rel, value);
    }
    serde_json::to_value(out).unwrap()
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn check_error(error: &str, expected: &Value, root: &Path, name: &str) {
    if expected["parse"].as_bool() == Some(true) {
        return;
    }
    assert_eq!(unplace(error, root), s(&expected["text"]), "{name}");
}

fn run_step(step: &Value, root: &Path, expected: &Value, name: &str) {
    if s(&step["op"]) == "save" {
        let roms = root.join(s(&step["roms"]));
        let export = Export::new(
            s(&step["frontend"]),
            &root.join(s(&step["root"])),
            &roms,
            s(&step["tag"]),
            s(&step["system"]),
        );
        let result = export.save(
            &roms.join(s(&step["rom"])),
            &from_json(&step["candidate"]),
            &b64(&step["data"]),
        );
        match result {
            Ok(path) => assert_eq!(
                pypath::posix(path.strip_prefix(root).unwrap()),
                s(&expected["path"]),
                "{name}"
            ),
            Err(e) => {
                assert!(
                    expected.get("error").is_some(),
                    "{name}: error inesperado {e}"
                );
                check_error(&e, &expected["error"], root, name);
            }
        }
        return;
    }
    let calls = Cell::new(0usize);
    let stop_after = step["stop_after"].as_u64().map(|v| v as usize);
    let mut progress = Vec::new();
    let result = migrate_covers(
        s(&step["source"]),
        &root.join(s(&step["source_root"])),
        s(&step["target"]),
        &root.join(s(&step["target_root"])),
        &|| stop_after.is_some_and(|n| calls.get() >= n),
        &mut |done, total, item| {
            progress.push(json!([done, total, item]));
            calls.set(calls.get() + 1);
        },
    );
    assert_eq!(Value::Array(progress), expected["progress"], "{name}");
    match result {
        Err(e) => {
            assert!(
                expected.get("error").is_some(),
                "{name}: error inesperado {e}"
            );
            check_error(&e, &expected["error"], root, name);
        }
        Ok(r) => {
            let fields = json!({"total": r.total, "systems": r.systems, "copied": r.copied, "existing": r.existing,
                "processed": r.processed, "cancelled": r.cancelled, "unlinked": r.unlinked});
            for (k, v) in fields.as_object().unwrap() {
                assert_eq!(v, &expected[k], "{name}: {k}");
            }
            let errors = expected["errors"].as_array().unwrap();
            assert_eq!(r.errors.len(), errors.len(), "{name}: {:?}", r.errors);
            for (got, want) in r.errors.iter().zip(errors) {
                match want["parse"].as_str() {
                    Some(prefix) => assert!(got.starts_with(prefix), "{name}: {got}"),
                    None => assert_eq!(unplace(got, root), s(&want["text"]), "{name}"),
                }
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn files_match_base() {
    let corpus = corpus();
    for scenario in corpus["files"].as_array().unwrap() {
        let name = s(&scenario["name"]);
        let temp = tempfile::tempdir().unwrap();
        let root = root_dir(temp.path());
        materialize(&root, &scenario["files"]);
        for (step, expected) in scenario["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(scenario["results"].as_array().unwrap())
        {
            run_step(step, &root, expected, name);
        }
        let got = snapshot(&root);
        if got != scenario["tree"] {
            let want = scenario["tree"].as_object().unwrap();
            let got = got.as_object().unwrap();
            for (k, v) in want {
                if got.get(k) != Some(v) {
                    panic!("{name}: {k}\nBase: {v}\nRust: {:?}", got.get(k));
                }
            }
            panic!(
                "{name}: archivos de más: {:?}",
                got.keys()
                    .filter(|k| !want.contains_key(*k))
                    .collect::<Vec<_>>()
            );
        }
    }
}
