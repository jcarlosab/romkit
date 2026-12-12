//! Corpus diferencial de parches BPS: `create_bps` en Rust escribe el mismo parche que
//! Base y `verify_bps` rechaza los parches alterados con el mismo error
//! (`tests/parity/reference/delta-corpus.json`, generado con Python).

use romkit_core::delta::{create_bps, verify_bps};
use serde_json::Value;
use std::path::Path;

const MASK: u128 = (1 << 64) - 1;

fn lcg(seed: u64, length: usize) -> Vec<u8> {
    let mut x = seed as u128;
    (0..length)
        .map(|_| {
            x = (x * 6364136223846793005 + 1442695040888963407) & MASK;
            (x >> 56) as u8
        })
        .collect()
}

fn build(spec: &Value) -> (Vec<u8>, Vec<u8>) {
    let (seed, size, target_size) = (
        spec["seed"].as_u64().unwrap(),
        spec["source"].as_u64().unwrap() as usize,
        spec["target"].as_u64().unwrap() as usize,
    );
    let source = lcg(seed, size);
    let mut target = source[..size.min(target_size)].to_vec();
    target.resize(target_size, 0);
    if target_size > size {
        target[size..].copy_from_slice(&lcg(seed + 1, target_size - size));
    }
    for edit in spec["edits"].as_array().unwrap() {
        let (offset, length, seed) = (
            edit[0].as_u64().unwrap() as usize,
            edit[1].as_u64().unwrap() as usize,
            edit[2].as_u64().unwrap(),
        );
        target[offset..offset + length].copy_from_slice(&lcg(seed, length));
    }
    (source, target)
}

fn recrc(mut patch: Vec<u8>) -> Vec<u8> {
    let n = patch.len() - 4;
    let crc = romkit_core::zlib::crc32(&patch[..n], 0);
    patch[n..].copy_from_slice(&crc.to_le_bytes());
    patch
}

#[test]
fn patches_match_base() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/delta-corpus.json");
    let corpus: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let root = tempfile::tempdir().unwrap();
    let (a, b) = (root.path().join("a"), root.path().join("b"));
    for spec in corpus["cases"].as_array().unwrap() {
        let name = spec["name"].as_str().unwrap();
        let (source, target) = build(spec);
        std::fs::write(&a, &source).unwrap();
        std::fs::write(&b, &target).unwrap();
        let out = root.path().join(format!("{name}.bps"));
        let mut calls = 0;
        let result = create_bps(
            &a,
            &b,
            &out,
            Some(spec["source_sha256"].as_str().unwrap()),
            &mut |_, _, _| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap();
        let patch = std::fs::read(&out).unwrap();
        assert_eq!(
            romkit_core::sha256_hex(&patch),
            spec["patch_sha256"].as_str().unwrap(),
            "{name}: parche"
        );
        assert_eq!(
            result.size,
            spec["size"].as_u64().unwrap(),
            "{name}: tamaño"
        );
        assert_eq!(
            result.source_sha256,
            spec["source_sha256"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            result.target_sha256,
            spec["target_sha256"].as_str().unwrap(),
            "{name}"
        );
        let n = patch.len();
        let flip = |at: usize, mask: u8, or: bool| {
            let mut p = patch.clone();
            p[at] = if or { p[at] | mask } else { p[at] ^ mask };
            p
        };
        let mut magic = patch.clone();
        magic[..4].copy_from_slice(b"BPS2");
        let tampered = [
            ("truncado", patch[..18].to_vec()),
            ("crc-parche", flip(n - 5, 1, false)),
            ("crc-final", recrc(flip(n - 12, 1, false))),
            ("magia", recrc(magic)),
            ("accion-copia", recrc(flip(n - 16, 2, true))),
        ];
        for (label, data) in tampered {
            let bad = root.path().join(format!("{name}-{label}.bps"));
            std::fs::write(&bad, data).unwrap();
            let error = verify_bps(&bad, &a, &b, &mut romkit_core::no_progress)
                .err()
                .map(|e| e.message);
            let expected = spec["tampered"][label].as_str().map(str::to_owned);
            assert_eq!(error, expected, "{name}: {label}");
        }
    }
    // Nunca se sobrescribe, y el original debe ser el de la ISO abierta.
    let existing = root.path().join("igual.bps");
    assert!(create_bps(&a, &b, &existing, None, &mut romkit_core::no_progress).is_err());
    let wrong = create_bps(
        &a,
        &b,
        &root.path().join("nuevo.bps"),
        Some(&"0".repeat(64)),
        &mut romkit_core::no_progress,
    );
    assert_eq!(
        wrong.unwrap_err().message,
        "La imagen original no corresponde a la ISO abierta"
    );
    assert!(!root.path().join("nuevo.bps").exists());
    assert!(create_bps(
        &a,
        &a,
        &root.path().join("otro.bps"),
        None,
        &mut romkit_core::no_progress
    )
    .is_err());
    let leftovers: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|n| n.starts_with(".romkit"))
        .collect();
    assert!(leftovers.is_empty(), "temporales: {leftovers:?}");
}

#[test]
fn cancelling_publishes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (a, b) = (root.path().join("a"), root.path().join("b"));
    std::fs::write(&a, lcg(1, 300000)).unwrap();
    std::fs::write(&b, lcg(2, 300000)).unwrap();
    for limit in [0, 3, 6] {
        let mut calls = 0;
        let out = root.path().join("p.bps");
        let result = create_bps(&a, &b, &out, None, &mut |_, _, _| {
            calls += 1;
            if calls > limit {
                Err(romkit_core::Error::cancelled())
            } else {
                Ok(())
            }
        });
        assert!(result.unwrap_err().is_cancelled(), "límite {limit}");
        let names: Vec<_> = std::fs::read_dir(root.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "límite {limit}: {names:?}");
    }
}
