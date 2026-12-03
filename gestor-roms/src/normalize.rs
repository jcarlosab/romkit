//! Normalización de nombres de juegos para poder comparar el nombre de una ROM
//! ("Tekken 3 (Europe) (En,Fr,De).chd") con el de un guardado ("TEKKEN 3", "Tekken 3_1.mcd").

use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

/// Quita el contenido entre (), [] y {} (regiones, idiomas, versiones, "Disc 1", traducciones...).
fn strip_brackets(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

const STOP: &[&str] = &["the", "a", "an", "el", "la", "los", "las", "of", "de", "and", "y"];

fn is_noise_token(t: &str) -> bool {
    // versiones sueltas: v1, v1.0 (los puntos ya son espacios), rev
    if t.len() >= 2 && t.starts_with('v') && t[1..].chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    matches!(t, "rev" | "disc" | "disco" | "cd" | "hack" | "es" | "ia" | "beta" | "proto" | "demo")
}

/// Normaliza un título: minúsculas, sin acentos, sin etiquetas entre paréntesis,
/// sin puntuación y sin palabras vacías.
pub fn normalize(title: &str) -> String {
    tokens(title).join(" ")
}

pub fn tokens(title: &str) -> Vec<String> {
    let s = fold(&strip_brackets(title)).replace('&', " and ").replace('×', "x");
    let mut cleaned = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_alphanumeric() {
            cleaned.push(c);
        } else if c == '\'' || c == '’' {
            // "Alice's" -> "alices"
        } else {
            cleaned.push(' ');
        }
    }
    let all: Vec<&str> = cleaned.split_whitespace().collect();
    let mut out: Vec<String> = all
        .iter()
        .filter(|t| !STOP.contains(t) && !is_noise_token(t))
        .map(|t| t.to_string())
        .collect();
    // Elimina números sueltos que siguen a un token de versión ("v1 0" -> se quitó "v1", queda "0")
    if out.is_empty() {
        out = all.iter().map(|t| t.to_string()).collect();
    }
    out
}

/// Título principal: lo que va antes de " - ", ":" o " ~ " (subtítulos).
pub fn main_title(title: &str) -> String {
    let t = strip_brackets(title);
    let cut = [" - ", ":", " ~ "]
        .iter()
        .filter_map(|sep| t.find(sep))
        .min()
        .unwrap_or(t.len());
    normalize(&t[..cut])
}

/// Puntuación de parecido entre dos títulos (0.0 – 1.0).
pub fn similarity(a: &str, b: &str) -> f32 {
    let na = normalize(a);
    let nb = normalize(b);
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    // Sin espacios ("Pokemon Ruby" vs "PokemonRuby")
    if na.replace(' ', "") == nb.replace(' ', "") {
        return 0.97;
    }
    let ma = main_title(a);
    let mb = main_title(b);
    let mut best = 0.0f32;
    if (!ma.is_empty() && ma == nb) || (!mb.is_empty() && mb == na) {
        best = 0.9;
    }
    let ta: HashSet<String> = tokens(a).into_iter().collect();
    let tb: HashSet<String> = tokens(b).into_iter().collect();
    let inter = ta.intersection(&tb).count() as f32;
    let union = ta.union(&tb).count() as f32;
    if union > 0.0 {
        best = best.max(inter / union);
    }
    // Contención: todos los tokens del título corto (>=3 tokens) están en el largo
    let (small, big) = if ta.len() <= tb.len() { (&ta, &tb) } else { (&tb, &ta) };
    if small.len() >= 3 && small.iter().all(|t| big.contains(t)) {
        best = best.max(0.8);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normaliza_etiquetas() {
        assert_eq!(normalize("Tekken 3 (Europe) (En,Fr,De,Es,It)"), "tekken 3");
        assert_eq!(normalize("7th Saga, The"), "7th saga");
        assert_eq!(normalize("Pokémon Esmeralda (Spanish v1.0)"), "pokemon esmeralda");
        assert_eq!(normalize("7th Dragon 2020 [es_ia v1.0]"), "7th dragon 2020");
    }

    #[test]
    fn parecido() {
        assert_eq!(similarity("TEKKEN 3", "Tekken 3 (USA)"), 1.0);
        assert!(similarity("Tekken 2", "Tekken 3") < 0.75);
        assert!(similarity("Castlevania - Dawn of Sorrow", "Castlevania") >= 0.9);
        assert!(similarity("DISSIDIA duodecim FINAL FANTASY", "Dissidia 012 - Duodecim Final Fantasy") >= 0.75);
    }
}
