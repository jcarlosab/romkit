use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn cli_emits_one_result_per_input_line_without_echoing_text() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_romkit-language"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let phrases = "Please wait here until the guard returns with your map.\nSave\n";
    child
        .stdin
        .take()
        .unwrap()
        .write_all(phrases.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<_> = stdout
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.len() == 5));
    assert_eq!(rows[0][0], "English");
    assert_eq!(rows[1][0], "Review");
    assert!(!stdout.contains("guard"));
}
