//! Semántica de `pathlib.PureWindowsPath` que usa Base (nombre, raíz, sufijo).

use std::path::Path;

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Separa la unidad (`C:` o `\\servidor\recurso`) del resto.
fn split_drive(s: &str) -> (&str, &str) {
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        return s.split_at(2);
    }
    if b.len() >= 2 && is_sep(b[0] as char) && is_sep(b[1] as char) {
        // UNC: \\servidor\recurso
        let rest = &s[2..];
        let server = rest.find(is_sep).map(|i| i + 2);
        if let Some(server) = server {
            let share = s[server + 1..]
                .find(is_sep)
                .map_or(s.len(), |i| i + server + 1);
            return s.split_at(share);
        }
        return (s, "");
    }
    ("", s)
}

/// Componentes sin separadores vacíos ni `.` (como `pathlib`).
fn parts(s: &str) -> Vec<&str> {
    split_drive(s)
        .1
        .split(is_sep)
        .filter(|p| !p.is_empty() && *p != ".")
        .collect()
}

/// `PureWindowsPath(s).name`
pub fn name(s: &str) -> &str {
    parts(s).last().copied().unwrap_or("")
}

fn dot(name: &str) -> Option<usize> {
    let i = name.rfind('.')?;
    (i > 0 && i + 1 < name.len()).then_some(i)
}

/// `.suffix` de un nombre (3.13: el punto no puede ser el primero ni el último).
pub fn suffix(name: &str) -> &str {
    dot(name).map_or("", |i| &name[i..])
}

/// `.stem` de un nombre.
pub fn stem(name: &str) -> &str {
    dot(name).map_or(name, |i| &name[..i])
}

/// `PureWindowsPath(s).is_absolute()`
pub fn is_absolute(s: &str) -> bool {
    let (drive, rest) = split_drive(s);
    if drive.len() > 2 || (drive.starts_with(['\\', '/']) && !drive.is_empty()) {
        return true;
    }
    !drive.is_empty() && rest.starts_with(is_sep)
}

/// Nombre de archivo (o cadena vacía) de una ruta real.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `str(Path(p))` en Windows: barras invertidas y sin componentes `.` ni separadores dobles.
pub fn display(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let (drive, rest) = split_drive(raw);
    let mut out = drive.replace('/', "\\");
    if rest.starts_with(is_sep) {
        out.push('\\');
    }
    out.push_str(&parts(raw).join("\\"));
    if out.is_empty() {
        out.push('.');
    }
    out
}

/// `Path(p).as_posix()`
pub fn posix(path: &Path) -> String {
    display(path).replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_pure_windows_path() {
        for (s, n, st, su, abs) in [
            ("a.", "a.", "a.", "", false),
            (".png", ".png", ".png", "", false),
            (".a.png", ".a.png", ".a", ".png", false),
            ("a..png", "a..png", "a.", ".png", false),
            ("..", "..", "..", "", false),
            (".", "", "", "", false),
            ("a. ", "a. ", "a", ". ", false),
            ("C:", "", "", "", false),
            ("C:x.png", "x.png", "x", ".png", false),
            ("/home/x.zip", "x.zip", "x", ".zip", false),
            (r"\\srv\sh\x", "x", "x", "", true),
            ("C:/x", "x", "x", "", true),
            ("a/b.c/", "b.c", "b", ".c", false),
        ] {
            assert_eq!(name(s), n, "{s}");
            assert_eq!(stem(name(s)), st, "{s}");
            assert_eq!(suffix(name(s)), su, "{s}");
            assert_eq!(is_absolute(s), abs, "{s}");
        }
        assert_eq!(display(Path::new("C:/a//b/./c")), r"C:\a\b\c");
        assert_eq!(posix(Path::new(r"\\?\C:\a\b")), "C:/a/b");
    }
}
