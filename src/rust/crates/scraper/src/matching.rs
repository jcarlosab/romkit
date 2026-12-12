//! Identificación por nombre de archivo: `normalized`, `automatic`, `search` y
//! `automatic_steamgriddb` de Base, con las reglas de `re` reproducidas a mano.

use crate::difflib::ratio;
use crate::sources::Candidate;
use romkit_core::pyunicode as u;
use std::collections::HashMap;

const KNOWN: &[&str] = &[
    "usa",
    "europe",
    "japan",
    "world",
    "uk",
    "spain",
    "france",
    "germany",
    "italy",
    "australia",
    "korea",
    "china",
    "taiwan",
    "canada",
    "brazil",
    "u",
    "e",
    "j",
    "en",
    "fr",
    "de",
    "es",
    "it",
    "ja",
    "pt",
    "nl",
    "sv",
    "no",
    "da",
    "fi",
    "zh",
    "ko",
    "ru",
    "pl",
];

fn known(part: &str) -> bool {
    KNOWN.contains(&part)
}

/// `[\d]+(?:\.\d+)*` hasta el final.
fn version_number(s: &str) -> bool {
    let mut chars = s.chars().peekable();
    let mut digits = 0;
    while chars.peek().is_some_and(|&c| u::is_decimal(c)) {
        chars.next();
        digits += 1;
    }
    if digits == 0 {
        return false;
    }
    loop {
        match chars.next() {
            None => return true,
            Some('.') => {
                let mut n = 0;
                while chars.peek().is_some_and(|&c| u::is_decimal(c)) {
                    chars.next();
                    n += 1;
                }
                if n == 0 {
                    return false;
                }
            }
            Some(_) => return false,
        }
    }
}

/// `re.fullmatch(r"(?:rev|v|version)[ .]*[\d]+(?:\.\d+)*", text)`
fn revision(text: &str) -> bool {
    ["rev", "v", "version"].iter().any(|prefix| {
        text.strip_prefix(prefix)
            .is_some_and(|rest| version_number(rest.trim_start_matches([' ', '.'])))
    })
}

fn skip_space(s: &str) -> &str {
    s.trim_start_matches(u::is_space)
}

fn digits(s: &str) -> Option<&str> {
    let end = s.find(|c: char| !u::is_decimal(c)).unwrap_or(s.len());
    (end > 0).then(|| &s[end..])
}

/// `re.fullmatch(r"(?:disc|disk|cd)\s*\d+(?:\s*(?:of|/)\s*\d+)?", text)`
fn disc(text: &str) -> bool {
    ["disc", "disk", "cd"].iter().any(|prefix| {
        let Some(rest) = text.strip_prefix(prefix) else {
            return false;
        };
        let Some(rest) = digits(skip_space(rest)) else {
            return false;
        };
        if rest.is_empty() {
            return true;
        }
        let rest = skip_space(rest);
        let Some(rest) = rest.strip_prefix("of").or_else(|| rest.strip_prefix('/')) else {
            return false;
        };
        digits(skip_space(rest)).is_some_and(str::is_empty)
    })
}

/// `metadata()`: el contenido de `(...)` o `[...]` que se elimina.
fn metadata(content: &str) -> bool {
    let stripped = u::strip(content);
    // `re.split(r"[,\s]+")`: las cadenas vacías solo pueden quedar en los extremos.
    let pieces: Vec<&str> = stripped
        .split(|c: char| c == ',' || u::is_space(c))
        .collect();
    let last = pieces.len() - 1;
    let text = u::casefold(stripped);
    pieces
        .iter()
        .enumerate()
        .filter(|(i, p)| !p.is_empty() || *i == 0 || *i == last)
        .all(|(_, p)| known(&u::casefold(p)))
        || revision(&text)
        || disc(&text)
        || text == "!"
}

/// `re.sub(r"\(([^()]*)\)|\[([^\[\]]*)\]", metadata, name)`
fn strip_metadata(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut i = 0;
    while i < name.len() {
        let c = name[i..].chars().next().unwrap();
        let (close, other) = match c {
            '(' => (')', '('),
            '[' => (']', '['),
            _ => {
                out.push(c);
                i += c.len_utf8();
                continue;
            }
        };
        let body = &name[i + 1..];
        if let Some(end) = body.find([close, other]) {
            if body[end..].starts_with(close) {
                let content = &body[..end];
                if metadata(content) {
                    out.push(' ');
                } else {
                    out.push_str(&name[i..i + 2 + end]);
                }
                i += 2 + end;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `re.sub(r"^\s*\d{3,5}\s*[-_.]\s*", "", name)`
fn strip_number(name: &str) -> &str {
    let rest = skip_space(name);
    let end = rest.find(|c: char| !u::is_decimal(c)).unwrap_or(rest.len());
    if !(3..=5).contains(&rest[..end].chars().count()) {
        return name;
    }
    let after = skip_space(&rest[end..]);
    match after.strip_prefix(['-', '_', '.']) {
        Some(after) => skip_space(after),
        None => name,
    }
}

const ARTICLES: [&str; 3] = ["the", "a", "an"];

fn starts_with_article(s: &str, article: &str) -> bool {
    s.get(..article.len())
        .is_some_and(|w| w.eq_ignore_ascii_case(article))
}

/// `$` de `re`: final de la cadena o justo antes de un `\n` final.
fn at_end(s: &str) -> bool {
    s.is_empty() || s == "\n"
}

/// `re.sub(r",\s*(the|a|an)\s*$", r" \1", name, flags=re.I)`
fn move_article(name: &str) -> String {
    for (p, _) in name.match_indices(',') {
        let rest = skip_space(&name[p + 1..]);
        for article in ARTICLES {
            let Some(word) = rest
                .get(..article.len())
                .filter(|w| w.eq_ignore_ascii_case(article))
            else {
                continue;
            };
            if rest[article.len()..].chars().all(u::is_space) {
                return format!("{} {word}", &name[..p]);
            }
        }
    }
    name.to_owned()
}

/// `re.sub(r"^(the|a|an)\s+", "", name, flags=re.I)`
fn drop_leading_article(name: &str) -> &str {
    for article in ARTICLES {
        if starts_with_article(name, article) {
            let rest = &name[article.len()..];
            let trimmed = skip_space(rest);
            if trimmed.len() < rest.len() {
                return trimmed;
            }
        }
    }
    name
}

/// `re.sub(r"\s+(the|a|an)$", "", name, flags=re.I)`
fn drop_trailing_article(name: &str) -> String {
    for (p, _) in name.char_indices().filter(|(_, c)| u::is_space(*c)) {
        let after = skip_space(&name[p..]);
        for article in ARTICLES {
            if starts_with_article(after, article) && at_end(&after[article.len()..]) {
                return format!("{}{}", &name[..p], &after[article.len()..]);
            }
        }
    }
    name.to_owned()
}

/// `normalized()` de Base: clave para comparar títulos.
pub fn normalized(name: &str) -> String {
    let name = strip_metadata(name);
    let name = strip_number(&name).to_owned();
    let name = move_article(&name);
    let name = drop_leading_article(&name).to_owned();
    let name = drop_trailing_article(&name);
    let mut chars = Vec::with_capacity(name.len());
    for c in name.chars() {
        u::nfkd_char(c, &mut chars);
    }
    let mut words = String::with_capacity(chars.len());
    let mut gap = false;
    for c in chars.into_iter().filter(|&c| !u::is_combining(c)) {
        if u::is_word(c) {
            words.push(c);
            gap = false;
        } else if !gap {
            words.push(' ');
            gap = true;
        }
    }
    u::casefold(u::strip(&words))
}

/// `re.sub(r'[&*/:`<>?\\|]', "_", stem)`
pub fn sanitized(stem: &str) -> String {
    stem.chars()
        .map(|c| if "&*/:`<>?\\|".contains(c) { '_' } else { c })
        .collect()
}

const REGIONS: [(&str, &[&str]); 4] = [
    ("Europe", &["europe", "e", "eur"]),
    ("USA", &["usa", "u", "us"]),
    ("Japan", &["japan", "j", "jp"]),
    ("World", &["world"]),
];

/// `regions()` de `automatic`: regiones citadas entre paréntesis o corchetes.
pub fn regions(name: &str) -> Vec<&'static str> {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < name.len() {
        let c = name[i..].chars().next().unwrap();
        if c == '(' || c == '[' {
            let body = &name[i + 1..];
            if let Some(end) = body.find([']', ')']) {
                if end > 0 {
                    groups.push(&body[..end]);
                    i += 2 + end;
                    continue;
                }
            }
        }
        i += c.len_utf8();
    }
    let text = u::casefold(&groups.join(" "));
    let tokens: Vec<&str> = text
        .split(|c: char| !u::is_word(c))
        .filter(|t| !t.is_empty())
        .collect();
    REGIONS
        .iter()
        .filter(|(_, words)| tokens.iter().any(|t| words.contains(t)))
        .map(|(region, _)| *region)
        .collect()
}

/// `automatic()`: la variante del mismo título que mejor encaja, o `None`.
pub fn automatic<'a>(
    stem: &str,
    candidates: &'a [Candidate],
    preferred_region: &str,
) -> Option<&'a Candidate> {
    let sanitized = u::casefold(&sanitized(stem));
    let key = normalized(stem);
    if key.is_empty() {
        return None;
    }
    let mut priorities = regions(stem);
    if priorities.is_empty() {
        if let Some((region, _)) = REGIONS.iter().find(|(r, _)| *r == preferred_region) {
            priorities.push(region);
        }
    }
    let stem_folded = u::casefold(stem);
    // min((-exacto, -región, -parecido, nombre, url)): el primero de los mejores.
    let mut best: Option<(Rank, &Candidate)> = None;
    for candidate in candidates {
        let folded = u::casefold(&candidate.name);
        if folded != sanitized && normalized(&candidate.name) != key {
            continue;
        }
        let available = regions(&candidate.name);
        let region = priorities
            .iter()
            .position(|r| available.contains(r))
            .map_or(0, |index| priorities.len() - index);
        let rank = Rank {
            exact: folded == sanitized,
            region,
            proximity: ratio(&stem_folded, &folded),
            name: folded,
        };
        if best
            .as_ref()
            .is_none_or(|(b, c)| rank.before(b, &candidate.url, &c.url))
        {
            best = Some((rank, candidate));
        }
    }
    best.map(|(_, c)| c)
}

struct Rank {
    exact: bool,
    region: usize,
    proximity: f64,
    name: String,
}

impl Rank {
    fn before(&self, other: &Rank, url: &str, other_url: &str) -> bool {
        use std::cmp::Ordering::*;
        let order = other
            .exact
            .cmp(&self.exact)
            .then(other.region.cmp(&self.region))
            .then(
                other
                    .proximity
                    .partial_cmp(&self.proximity)
                    .unwrap_or(Equal),
            )
            .then_with(|| self.name.cmp(&other.name))
            .then_with(|| url.cmp(other_url));
        order == Less
    }
}

/// `index_candidates()`: posiciones del catálogo por título normalizado.
pub fn index_candidates(candidates: &[Candidate]) -> HashMap<String, Vec<usize>> {
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, candidate) in candidates.iter().enumerate() {
        index
            .entry(normalized(&candidate.name))
            .or_default()
            .push(i);
    }
    index
}

/// `indexed_candidates()`: candidatos con el mismo título, sin repetir.
pub fn indexed_candidates(
    stem: &str,
    index: &HashMap<String, Vec<usize>>,
    catalog: &[Candidate],
) -> Vec<Candidate> {
    let keys = [normalized(stem), normalized(&sanitized(stem))];
    let mut out: Vec<Candidate> = Vec::new();
    for (k, key) in keys.iter().enumerate() {
        if k == 1 && keys[1] == keys[0] {
            break;
        }
        for &i in index.get(key).map(Vec::as_slice).unwrap_or(&[]) {
            if !out.contains(&catalog[i]) {
                out.push(catalog[i].clone());
            }
        }
    }
    out
}

/// `search()`: hasta 50 candidatos ordenados por inclusión y parecido.
pub fn search(query: &str, candidates: &[Candidate]) -> Vec<Candidate> {
    let key = normalized(query);
    if key.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(bool, f64, &Candidate)> = candidates
        .iter()
        .map(|c| {
            let name = normalized(&c.name);
            (name.contains(&key), ratio(&key, &name), c)
        })
        .collect();
    scored.sort_by(|a, b| (b.0, b.1).partial_cmp(&(a.0, a.1)).unwrap());
    scored
        .into_iter()
        .take(50)
        .map(|(_, _, c)| c.clone())
        .collect()
}

/// Título de un resultado de SteamGridDB (`nombre · ancho×alto · autor`).
fn steam_title(name: &str) -> &str {
    name.split_once(" · ").map_or(name, |(title, _)| title)
}

/// `int()` de una secuencia de dígitos decimales Unicode, como texto sin ceros a la izquierda.
fn digit_value(s: &str) -> String {
    let digits: String = s
        .chars()
        .map(|c| char::from_digit(u::decimal_value(c).unwrap_or(0), 10).unwrap())
        .collect();
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() {
        "0".into()
    } else {
        trimmed.into()
    }
}

fn bigger(a: &str, b: &str) -> bool {
    (a.len(), a) > (b.len(), b)
}

/// `re.search(r" · (\d+)×(\d+) · ", name)` y alto > ancho.
fn portrait(name: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = name[start..].find(" · ") {
        let p = start + offset + " · ".len();
        let rest = &name[p..];
        let w_end = rest.find(|c: char| !u::is_decimal(c)).unwrap_or(rest.len());
        if w_end > 0 {
            if let Some(after) = rest[w_end..].strip_prefix('×') {
                let h_end = after
                    .find(|c: char| !u::is_decimal(c))
                    .unwrap_or(after.len());
                if h_end > 0 && after[h_end..].starts_with(" · ") {
                    return bigger(&digit_value(&after[..h_end]), &digit_value(&rest[..w_end]));
                }
            }
        }
        start = start + offset + 1;
    }
    false
}

/// `automatic_steamgriddb()`: el mismo título, con preferencia por la carátula vertical.
pub fn automatic_steamgriddb(stem: &str, candidates: &[Candidate]) -> Option<Candidate> {
    let key = normalized(stem);
    let mut best: Option<((bool, bool, f64), &Candidate)> = None;
    for c in candidates {
        if normalized(steam_title(&c.name)) != key {
            continue;
        }
        let rank = (portrait(&c.name), c.score.is_some(), c.score.unwrap_or(0.0));
        if best
            .as_ref()
            .is_none_or(|(b, _)| rank.partial_cmp(b) == Some(std::cmp::Ordering::Greater))
        {
            best = Some((rank, c));
        }
    }
    best.map(|(_, c)| Candidate {
        name: steam_title(&c.name).to_owned(),
        ..c.clone()
    })
}
