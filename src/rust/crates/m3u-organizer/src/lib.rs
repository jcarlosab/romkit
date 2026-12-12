//! Retro M3U Organizer: agrupa juegos multidisco y genera listas `.m3u` relativas.
//!
//! Las reglas de nombres reproducen las de la versión Python (`retro_m3u_lib.core`),
//! comprobadas con `tests/parity/reference/m3u-corpus.json`. La escritura es más
//! estricta que la original: nunca sobrescribe discos ni listas existentes y publica
//! el `.m3u` solo cuando todos los discos están en su sitio.

use regex::Regex;
use romkit_core::pyunicode as u;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Extensiones de disco admitidas, en minúsculas.
pub const VALID_EXTENSIONS: [&str; 8] = [
    ".chd", ".bin", ".cue", ".iso", ".gdi", ".cdi", ".ccd", ".img",
];
/// Límite de entradas que se examinan en una carpeta.
pub const MAX_ENTRIES: usize = 100_000;

// `\s` de Python (`str.isspace`) incluye U+001C–U+001F, que `\s` de Rust no incluye.
const PY_SPACE: &str = r"[\t\n\x0B\x0C\r\x1C-\x1F \x{85}\x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}]";

static DISC_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)(?:{PY_SPACE}|[(\[-])(Disc|CD|Disco|D){PY_SPACE}?(\d+)[\])]"
    ))
    .unwrap()
});
static CLEAN_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)(?:{PY_SPACE}|[(\[-])(?:Disc|CD|Disco|D){PY_SPACE}?\d+[\])]|\([\s\S]*?\)|\[[\s\S]*?\]|-{PY_SPACE}*.*"
    ))
    .unwrap()
});

/// `os.path.splitext(name)[0]`: quita la extensión sin tratar los puntos iniciales como tal.
fn stem(name: &str) -> &str {
    let separator = name.rfind(['/', '\\']).map_or(0, |i| i + 1);
    match name.rfind('.') {
        Some(dot) if dot > separator && name[separator..dot].chars().any(|c| c != '.') => {
            &name[..dot]
        }
        _ => name,
    }
}

/// `str.rstrip(chars)` de Python.
fn rstrip_dots(s: &str) -> &str {
    s.trim_end_matches('.')
}

/// Valor de un dígito decimal Unicode (`int()` de Python acepta cualquier categoría Nd).
fn digit_value(c: char) -> Option<u32> {
    if !u::is_decimal(c) {
        return None;
    }
    // Los dígitos Nd forman bloques consecutivos de diez que empiezan en cero.
    let mut start = c as u32;
    while let Some(previous) = start.checked_sub(1).and_then(char::from_u32) {
        if !u::is_decimal(previous) {
            break;
        }
        start -= 1;
    }
    Some((c as u32 - start) % 10)
}

fn parse_number(digits: &str) -> Option<u64> {
    digits.chars().try_fold(0u64, |acc, c| {
        acc.checked_mul(10)?.checked_add(u64::from(digit_value(c)?))
    })
}

/// ¿Tiene extensión de disco? (`filename.lower().endswith(VALID_EXTENSIONS)`)
pub fn has_disc_extension(name: &str) -> bool {
    let lower = name.to_lowercase();
    VALID_EXTENSIONS.iter().any(|e| lower.ends_with(e))
}

/// Número de disco del primer marcador (`(Disc 2)`, `[CD 3]`, `- D4`…).
/// `Err` si el número no cabe en 64 bits.
pub fn disc_number(name: &str) -> Option<Result<u64, String>> {
    let captures = DISC_PATTERN.captures(name)?;
    let digits = &captures[2];
    Some(parse_number(digits).ok_or_else(|| format!("Número de disco fuera de rango: {digits}")))
}

/// `clean_game_name`: nombre del juego sin marcadores, paréntesis, corchetes ni sufijos.
pub fn clean_game_name(name: &str) -> String {
    let cleaned = CLEAN_PATTERN.replace_all(stem(name), "");
    u::strip(rstrip_dots(u::strip(&cleaned))).to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    pub name: String,
    /// Discos ordenados por número.
    pub discs: BTreeMap<u64, String>,
    /// Archivos que repiten un número de disco: bloquean la generación.
    pub conflicts: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Scan {
    /// Juegos con dos o más discos, ordenados por nombre.
    pub games: Vec<Game>,
    pub warnings: Vec<String>,
}

/// Agrupa los discos de `directory` (sin entrar en subcarpetas).
pub fn scan(directory: &Path) -> std::io::Result<Scan> {
    let mut names = Vec::new();
    for (index, entry) in std::fs::read_dir(directory)?.enumerate() {
        if index >= MAX_ENTRIES {
            return Err(std::io::Error::other(format!(
                "La carpeta tiene más de {MAX_ENTRIES} entradas"
            )));
        }
        let entry = entry?;
        let kind = entry.file_type()?;
        if !kind.is_file() {
            continue; // carpetas y enlaces simbólicos
        }
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_owned());
        }
    }
    names.sort();
    let mut warnings = Vec::new();
    let mut groups: BTreeMap<String, Game> = BTreeMap::new();
    for name in names {
        if !has_disc_extension(&name) {
            continue;
        }
        let number = match disc_number(&name) {
            None => continue,
            Some(Err(e)) => {
                warnings.push(format!("{name}: {e}"));
                continue;
            }
            Some(Ok(n)) => n,
        };
        let game = clean_game_name(&name);
        if game.is_empty() {
            continue;
        }
        let entry = groups.entry(game.clone()).or_insert_with(|| Game {
            name: game,
            discs: BTreeMap::new(),
            conflicts: Vec::new(),
        });
        if let Some(previous) = entry.discs.get(&number) {
            entry
                .conflicts
                .push(format!("Disco {number} repetido: {previous} y {name}"));
        } else {
            entry.discs.insert(number, name);
        }
    }
    let games = groups
        .into_values()
        .filter(|g| g.discs.len() >= 2)
        .collect();
    Ok(Scan { games, warnings })
}

/// Comprueba que el nombre del juego es un único componente de ruta válido en Windows.
pub fn validate_game_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Debe introducir un nombre para el archivo M3U.".into());
    }
    if trimmed != name || name.ends_with('.') {
        return Err(
            "El nombre no puede empezar ni terminar con espacios ni terminar en punto.".into(),
        );
    }
    if name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c)) {
        return Err(
            "El nombre contiene caracteres no válidos en Windows (< > : \" / \\ | ? *).".into(),
        );
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit());
    if reserved || name.chars().count() > 200 {
        return Err("El nombre no es válido como nombre de archivo.".into());
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Generated {
    pub playlist: PathBuf,
    pub moved: usize,
    pub entries: Vec<String>,
}

/// `process_m3u_generation`: mueve los discos a `<salida>/<juego>/` y escribe `<juego>.m3u`.
///
/// Antes de tocar nada comprueba que ningún destino existe ya (salvo discos que ya están
/// en su subcarpeta) y que no hay nombres repetidos. Si un movimiento falla, deshace los
/// anteriores y no escribe la lista.
pub fn generate(game: &str, output_dir: &Path, discs: &[PathBuf]) -> Result<Generated, String> {
    validate_game_name(game)?;
    if discs.is_empty() {
        return Err("No ha seleccionado ningún archivo de disco.".into());
    }
    let output_dir = std::fs::canonicalize(output_dir)
        .map_err(|e| format!("Carpeta de destino no válida: {e}"))?;
    let folder = output_dir.join(game);
    let playlist = output_dir.join(format!("{game}.m3u"));
    if playlist.exists() {
        return Err(format!(
            "Ya existe {}; elimínalo o elige otro nombre.",
            playlist.display()
        ));
    }
    if folder.exists() && (folder.is_symlink() || !folder.is_dir()) {
        return Err(format!("{} existe y no es una carpeta.", folder.display()));
    }
    let mut plan = Vec::new();
    let mut names = std::collections::HashSet::new();
    for disc in discs {
        let meta =
            std::fs::symlink_metadata(disc).map_err(|e| format!("{}: {e}", disc.display()))?;
        if !meta.is_file() {
            return Err(format!("{} no es un archivo de disco.", disc.display()));
        }
        let source = std::fs::canonicalize(disc).map_err(|e| format!("{}: {e}", disc.display()))?;
        let name = source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("Nombre no válido: {}", disc.display()))?
            .to_owned();
        if !names.insert(name.to_lowercase()) {
            return Err(format!("Hay dos discos con el nombre {name}."));
        }
        let target = folder.join(&name);
        let already = source.parent() == Some(folder.as_path());
        if !already && target.exists() {
            return Err(format!(
                "Ya existe {}; no se sobrescribe.",
                target.display()
            ));
        }
        plan.push((source, target, already, name));
    }
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("No se pudo crear {}: {e}", folder.display()))?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (source, target, already, _) in &plan {
        if *already {
            continue;
        }
        if let Err(e) = move_file(source, target) {
            for (from, to) in moved.iter().rev() {
                let _ = move_file(to, from);
            }
            return Err(format!(
                "No se pudo mover {}: {e}. Se han restaurado los discos movidos.",
                source.display()
            ));
        }
        moved.push((source.clone(), target.clone()));
    }
    let entries: Vec<String> = plan
        .iter()
        .map(|(.., name)| format!("{game}/{name}"))
        .collect();
    let body: String = entries.iter().map(|e| format!("{e}\n")).collect();
    let partial = output_dir.join(format!(".{game}.m3u.partial"));
    let written = std::fs::write(&partial, body.as_bytes())
        .and_then(|()| {
            if std::fs::read(&partial)? == body.as_bytes() {
                Ok(())
            } else {
                Err(std::io::Error::other("verificación fallida"))
            }
        })
        .and_then(|()| {
            if playlist.exists() {
                Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "la lista apareció durante la generación",
                ))
            } else {
                std::fs::rename(&partial, &playlist)
            }
        });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        for (from, to) in moved.iter().rev() {
            let _ = move_file(to, from);
        }
        return Err(format!(
            "No se pudo escribir {}: {e}. Se han restaurado los discos movidos.",
            playlist.display()
        ));
    }
    Ok(Generated {
        playlist,
        moved: moved.len(),
        entries,
    })
}

/// Mueve sin sobrescribir; entre unidades copia, verifica el tamaño y borra el origen.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "el destino ya existe",
        ));
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) if from.parent().map(|p| p.exists()).unwrap_or(false) => {
            let size = std::fs::metadata(from)?.len();
            let mut source = std::fs::File::open(from)?;
            let mut target = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)?;
            let copied =
                std::io::copy(&mut source, &mut target).and_then(|n| target.sync_all().map(|()| n));
            drop(source);
            match copied {
                Ok(n) if n == size => std::fs::remove_file(from),
                Ok(_) | Err(_) => {
                    drop(target);
                    let _ = std::fs::remove_file(to);
                    Err(std::io::Error::other("la copia no se completó"))
                }
            }
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stem_matches_splitext() {
        assert_eq!(stem("Game.chd"), "Game");
        assert_eq!(stem(".hidden"), ".hidden");
        assert_eq!(stem("..chd"), "..chd");
        assert_eq!(stem("a."), "a");
        assert_eq!(stem("a.b.c"), "a.b");
        assert_eq!(stem("plain"), "plain");
    }

    #[test]
    fn unicode_digits_have_python_values() {
        assert_eq!(parse_number("١٢"), Some(12));
        assert_eq!(parse_number("０7"), Some(7));
        assert_eq!(parse_number("99999999999999999999"), None);
    }

    #[test]
    fn rejects_unsafe_names() {
        for bad in [
            "", " A", "A ", "a/b", "..", "A.", "CON", "com1.txt", "x\ty", "a:b",
        ] {
            assert!(validate_game_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_game_name("Final Fantasy VII").is_ok());
    }
}
