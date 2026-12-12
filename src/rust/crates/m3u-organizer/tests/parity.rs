//! Paridad de reglas de nombres con la versión Python y pruebas de escritura segura.

use m3u_organizer::{
    clean_game_name, disc_number, generate, has_disc_extension, scan, VALID_EXTENSIONS,
};
use serde_json::Value;
use std::path::Path;

#[test]
fn naming_rules_match_base_corpus() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/parity/reference/m3u-corpus.json");
    let corpus: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let extensions: Vec<&str> = corpus["extensions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(extensions, VALID_EXTENSIONS);
    let mut wrong = Vec::new();
    for case in corpus["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let disc = disc_number(name).map(|r| r.unwrap());
        let got = (has_disc_extension(name), disc, clean_game_name(name));
        let expected = (
            case["disc_extension"].as_bool().unwrap(),
            case["disc"].as_u64(),
            case["clean"].as_str().unwrap().to_owned(),
        );
        if got != expected {
            wrong.push(format!("{name:?}: Base {expected:?} · Rust {got:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} nombres distintos:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

fn touch(dir: &Path, name: &str, body: &[u8]) {
    std::fs::write(dir.join(name), body).unwrap();
}

#[test]
fn scans_and_generates_relative_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    touch(root, "Final Fantasy VII (Disc 2) (USA).chd", b"two");
    touch(root, "Final Fantasy VII (Disc 1) (USA).chd", b"one");
    touch(root, "Final Fantasy VII (Disc 3) (USA).chd", b"three");
    touch(root, "Single (Disc 1).chd", b"x");
    touch(root, "Notes (Disc 1).txt", b"x");
    touch(root, "Notes (Disc 2).txt", b"x");
    std::fs::create_dir(root.join("Folder (Disc 2).chd")).unwrap();
    let found = scan(root).unwrap();
    assert_eq!(found.games.len(), 1);
    let game = &found.games[0];
    assert_eq!(game.name, "Final Fantasy VII");
    let discs: Vec<_> = game.discs.values().map(|n| root.join(n)).collect();
    let result = generate(&game.name, root, &discs).unwrap();
    assert_eq!(result.moved, 3);
    let playlist = std::fs::read_to_string(root.join("Final Fantasy VII.m3u")).unwrap();
    assert_eq!(
        playlist,
        "Final Fantasy VII/Final Fantasy VII (Disc 1) (USA).chd\nFinal Fantasy VII/Final Fantasy VII (Disc 2) (USA).chd\nFinal Fantasy VII/Final Fantasy VII (Disc 3) (USA).chd\n"
    );
    assert_eq!(
        std::fs::read(root.join("Final Fantasy VII/Final Fantasy VII (Disc 3) (USA).chd")).unwrap(),
        b"three"
    );
    assert!(scan(root).unwrap().games.is_empty());
    // Una segunda generación no sobrescribe la lista.
    assert!(generate("Final Fantasy VII", root, &discs).is_err());
}

#[test]
fn never_overwrites_and_restores_on_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    touch(root, "Game (Disc 1).cue", b"1");
    touch(root, "Game (Disc 2).cue", b"2");
    std::fs::create_dir(root.join("Game")).unwrap();
    touch(&root.join("Game"), "Game (Disc 2).cue", b"existing");
    let discs = [
        root.join("Game (Disc 1).cue"),
        root.join("Game (Disc 2).cue"),
    ];
    let error = generate("Game", root, &discs).unwrap_err();
    assert!(error.contains("no se sobrescribe"), "{error}");
    assert_eq!(std::fs::read(root.join("Game (Disc 1).cue")).unwrap(), b"1");
    assert_eq!(
        std::fs::read(root.join("Game/Game (Disc 2).cue")).unwrap(),
        b"existing"
    );
    assert!(!root.join("Game.m3u").exists());
    // Nombres de juego que saldrían de la carpeta de destino.
    for bad in ["../Game", "Game/..", "C:Game"] {
        assert!(generate(bad, root, &discs).is_err(), "{bad}");
    }
}

#[test]
fn repeated_disc_numbers_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    touch(root, "Game (Disc 1).chd", b"1");
    touch(root, "Game (Disc 1) [b].chd", b"1b");
    touch(root, "Game (Disc 2).chd", b"2");
    let found = scan(root).unwrap();
    assert_eq!(found.games[0].discs.len(), 2);
    assert_eq!(found.games[0].conflicts.len(), 1);
}
