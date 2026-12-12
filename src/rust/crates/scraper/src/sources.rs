//! Fuentes de carátulas: Libretro (sin cuenta) y SteamGridDB (clave del usuario).

use crate::matching::normalized;
use crate::urls::{quote, unquote, urljoin, urlsplit};
use romkit_core::json::float_repr;
use romkit_core::pyunicode as u;
use serde_json::Value;
use std::collections::HashSet;
use std::io::Read;
use std::time::Duration;

pub const BASE: &str = "https://thumbnails.libretro.com/";
pub const USER_AGENT: &str = "ROMKit-Art/0.2 (desktop artwork downloader)";
/// Tamaño máximo de una respuesta (12 MiB, como Base).
pub const MAX_RESPONSE: u64 = 12 * 1024 * 1024;

/// Una carátula posible (`Candidate` de Base).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Candidate {
    pub name: String,
    pub url: String,
    pub source: String,
    pub page: String,
    pub license: String,
    pub score: Option<f64>,
}

impl Candidate {
    pub fn new(name: &str, url: &str, source: &str) -> Self {
        Candidate {
            name: name.into(),
            url: url.into(),
            source: source.into(),
            ..Default::default()
        }
    }
}

/// Error de una descarga, con el código HTTP si lo hubo.
#[derive(Clone, Debug)]
pub struct FetchError {
    pub status: Option<u16>,
    pub message: String,
}

impl FetchError {
    pub fn other(message: impl Into<String>) -> Self {
        FetchError {
            status: None,
            message: message.into(),
        }
    }
}

/// Descarga: URL y cabeceras adicionales.
pub type Fetch<'a> = &'a mut dyn FnMut(&str, &[(&str, &str)]) -> Result<Vec<u8>, FetchError>;

/// `fetch()`: solo HTTPS, 20 s y 12 MiB como máximo.
pub fn fetch(url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, FetchError> {
    if urlsplit(url, "").map(|s| s.scheme).ok().as_deref() != Some("https") {
        return Err(FetchError::other("Solo se permiten URLs HTTPS"));
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .build();
    let mut request = agent.get(url).set("User-Agent", USER_AGENT);
    for (k, v) in headers {
        request = request.set(k, v);
    }
    match request.call() {
        Ok(response) => {
            let mut data = Vec::new();
            response
                .into_reader()
                .take(MAX_RESPONSE + 1)
                .read_to_end(&mut data)
                .map_err(|e| FetchError::other(e.to_string()))?;
            if data.len() as u64 > MAX_RESPONSE {
                return Err(FetchError::other("Respuesta demasiado grande"));
            }
            Ok(data)
        }
        Err(ureq::Error::Status(code, response)) => Err(FetchError {
            status: Some(code),
            message: format!("HTTP Error {code}: {}", response.status_text()),
        }),
        Err(e) => Err(FetchError::other(format!("<urlopen error {e}>"))),
    }
}

/// Mensaje de `bytes.decode("utf-8")` estricto.
pub fn decode_utf8(data: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(data).map_err(|e| {
        let pos = e.valid_up_to();
        let byte = data[pos];
        let reason = match e.error_len() {
            None => "unexpected end of data",
            Some(_) if (0x80..0xC2).contains(&byte) || byte > 0xF4 => "invalid start byte",
            Some(_) => "invalid continuation byte",
        };
        format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {pos}: {reason}")
    })
}

// ---------------------------------------------------------------------------
// html.parser: solo lo necesario para reunir los `href` de las etiquetas `<a>`.

const WS: &[char] = &['\t', '\n', '\r', '\x0c', ' '];

fn ws(c: char) -> bool {
    WS.contains(&c)
}

fn char_at(s: &str, i: usize) -> Option<char> {
    s.get(i..).and_then(|r| r.chars().next())
}

fn skip(s: &str, mut i: usize, f: impl Fn(char) -> bool) -> usize {
    while let Some(c) = char_at(s, i) {
        if !f(c) {
            break;
        }
        i += c.len_utf8();
    }
    i
}

/// Valor de atributo (`[ws]*=[ws]*('..'|".."|(?!['"])[^>ws]*)`) a partir de `i`,
/// con el retroceso de `re`: devuelve el final y el valor tal cual, o `None`.
fn attr_value(s: &str, i: usize) -> Option<(usize, &str)> {
    let p = skip(s, i, ws);
    if char_at(s, p) != Some('=') {
        return None;
    }
    let start = p + 1;
    let end_ws = skip(s, start, ws);
    match char_at(s, end_ws) {
        Some(q @ ('\'' | '"')) => match s[end_ws + 1..].find(q) {
            Some(close) => Some((end_ws + 2 + close, &s[end_ws..end_ws + 2 + close])),
            // Sin comilla de cierre, `re` cede un espacio y acepta un valor vacío.
            None if end_ws > start => {
                let back = end_ws - 1;
                Some((back, ""))
            }
            None => None,
        },
        _ => {
            let end = skip(s, end_ws, |c| c != '>' && !ws(c));
            Some((end, &s[end_ws..end]))
        }
    }
}

/// `locatetagend` desde el nombre de la etiqueta: posición final.
fn locate_tag_end(s: &str, i: usize) -> usize {
    let mut p = skip(s, i + 1, |c| !ws(c) && c != '/' && c != '>');
    p = skip(s, p, |c| ws(c) || c == '/');
    loop {
        let prev = s[..p].chars().next_back();
        if !prev.is_some_and(|c| matches!(c, '\'' | '"' | '/') || ws(c)) {
            break;
        }
        match char_at(s, p) {
            Some(c) if !ws(c) && c != '/' && c != '>' => p += c.len_utf8(),
            _ => break,
        }
        p = skip(s, p, |c| !ws(c) && c != '/' && c != '=' && c != '>');
        if let Some((end, _)) = attr_value(s, p) {
            p = end;
        }
        p = skip(s, p, |c| ws(c) || c == '/');
    }
    if char_at(s, p) == Some('>') {
        p += 1;
    }
    p
}

/// `(?:[\t\n\r\f ]|/(?!>))*`
fn skip_attr_gap(s: &str, mut p: usize) -> usize {
    loop {
        match char_at(s, p) {
            Some(c) if ws(c) => p += 1,
            Some('/') if char_at(s, p + 1) != Some('>') => p += 1,
            _ => return p,
        }
    }
}

/// `_unescape_attrvalue`: referencias de carácter dentro de un atributo.
fn unescape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    while let Some(off) = value[i..].find('&') {
        let p = i + off;
        out.push_str(&value[i..p]);
        let rest = &value[p + 1..];
        let body_len = if let Some(r) = rest.strip_prefix('#') {
            let (digits, extra) = match r.strip_prefix(['x', 'X']) {
                Some(h) => (
                    h.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(h.len()),
                    2,
                ),
                None => (r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len()), 1),
            };
            (digits > 0).then_some(digits + extra)
        } else if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            Some(
                rest.find(|c: char| !c.is_ascii_alphanumeric())
                    .unwrap_or(rest.len()),
            )
        } else {
            None
        };
        let Some(mut len) = body_len else {
            out.push('&');
            i = p + 1;
            continue;
        };
        if rest[len..].starts_with([';', '=']) {
            len += 1;
        }
        let reference = &value[p..p + 1 + len];
        let decoded = if reference.starts_with("&#")
            || (!reference.ends_with('=')
                && romkit_core::suggestions::is_html5_entity(&reference[1..]))
        {
            romkit_core::suggestions::html_unescape(reference)
        } else {
            reference.to_owned()
        };
        out.push_str(&decoded);
        i = p + 1 + len;
    }
    out.push_str(&value[i..]);
    out
}

/// Atributos de una etiqueta: nombre y valor (ausente en `<a href>`).
type Attributes = Vec<(String, Option<String>)>;

/// Etiqueta de inicio en `i` (`parse_starttag`): nombre y `href`, y posición final.
fn start_tag(s: &str, i: usize) -> Option<(usize, String, Attributes, bool)> {
    let endpos = locate_tag_end(s, i);
    if !s[..endpos].ends_with('>') {
        return None;
    }
    let name_end = skip(s, i + 2, |c| !ws(c) && c != '/' && c != '>');
    let tag = s[i + 1..name_end].to_lowercase();
    let mut k = skip_attr_gap(s, name_end);
    let mut attrs = Vec::new();
    while k < endpos {
        let prev = s[..k].chars().next_back();
        if !prev.is_some_and(|c| matches!(c, '\'' | '"' | '/') || ws(c)) {
            break;
        }
        let Some(first) = char_at(s, k).filter(|&c| !ws(c) && c != '/' && c != '>') else {
            break;
        };
        let name_end = skip(s, k + first.len_utf8(), |c| {
            !ws(c) && c != '/' && c != '=' && c != '>'
        });
        let name = s[k..name_end].to_lowercase();
        let mut value = None;
        let mut end = name_end;
        if let Some((e, raw)) = attr_value(s, name_end) {
            end = e;
            let mut v = raw;
            if v.len() >= 2
                && ((v.starts_with('\'') && v.ends_with('\''))
                    || (v.starts_with('"') && v.ends_with('"')))
            {
                v = &v[1..v.len() - 1];
            }
            value = Some(if v.is_empty() {
                String::new()
            } else {
                unescape_attr(v)
            });
        }
        attrs.push((name, value));
        k = skip_attr_gap(s, end);
    }
    let end = u::strip(&s[k..endpos]);
    if end != ">" && end != "/>" {
        return Some((endpos, String::new(), Vec::new(), true));
    }
    Some((endpos, tag, attrs, end == "/>"))
}

const RAW_TEXT: &[&str] = &[
    "script", "style", "xmp", "iframe", "noembed", "noframes", "textarea", "title",
];

/// `</tag` seguido de espacio, `/` o `>` (sin distinguir mayúsculas ASCII).
fn find_raw_end(s: &str, from: usize, tag: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    let needle = format!("</{tag}");
    let mut start = from;
    while let Some(off) = lower[start..].find(&needle) {
        let p = start + off;
        if matches!(char_at(s, p + needle.len()), Some(c) if ws(c) || c == '/' || c == '>') {
            return Some(p);
        }
        start = p + 1;
    }
    None
}

/// Los `href` de las etiquetas `<a>`, como `HTMLParser.feed` sin `close()`.
pub fn links(s: &str) -> Vec<String> {
    let mut found = Vec::new();
    let n = s.len();
    let mut i = 0;
    let mut cdata: Option<String> = None;
    while i < n {
        let j = match &cdata {
            None => match s[i..].find('<') {
                Some(off) => i + off,
                None => break,
            },
            Some(tag) if tag == "plaintext" => break,
            Some(tag) => match find_raw_end(s, i, tag) {
                Some(p) => p,
                None => break,
            },
        };
        i = j;
        let rest = &s[i..];
        let k = if rest.len() > 1 && rest.as_bytes()[1].is_ascii_alphabetic() {
            match start_tag(s, i) {
                None => break,
                Some((end, tag, attrs, closed)) => {
                    if tag == "a" {
                        for (name, value) in attrs {
                            if let Some(v) = value.filter(|v| name == "href" && !v.is_empty()) {
                                found.push(v);
                            }
                        }
                    }
                    if !closed && (RAW_TEXT.contains(&tag.as_str()) || tag == "plaintext") {
                        cdata = Some(tag);
                    }
                    end
                }
            }
        } else if rest.starts_with("</") {
            if !s[i + 2..].contains('>') {
                break;
            }
            if !rest
                .as_bytes()
                .get(2)
                .is_some_and(|b| b.is_ascii_alphabetic())
            {
                if rest.starts_with("</>") {
                    i + 3
                } else {
                    i + 2 + s[i + 2..].find('>').unwrap() + 1
                }
            } else {
                let end = locate_tag_end(s, i + 1);
                if !s[..end].ends_with('>') {
                    break;
                }
                cdata = None;
                end
            }
        } else if rest.starts_with("<!--") {
            let after = &s[i + 4..];
            if after.starts_with('>') {
                i + 5
            } else if after.starts_with("->") {
                i + 6
            } else {
                let close = (0..after.len())
                    .filter(|&p| after[p..].starts_with("--"))
                    .find_map(|p| {
                        let tail = &after[p + 2..];
                        if tail.starts_with('>') {
                            Some(p + 3)
                        } else if tail.starts_with("!>") {
                            Some(p + 4)
                        } else {
                            None
                        }
                    });
                match close {
                    Some(len) => i + 4 + len,
                    None => break,
                }
            }
        } else if rest.starts_with("<?") {
            match s[i + 2..].find('>') {
                Some(p) => i + 2 + p + 1,
                None => break,
            }
        } else if rest.starts_with("<!") {
            if rest.starts_with("<![CDATA[") {
                match s[i + 9..].find("]]>") {
                    Some(p) => i + 9 + p + 3,
                    None => break,
                }
            } else if rest
                .get(..9)
                .is_some_and(|d| d.eq_ignore_ascii_case("<!doctype"))
            {
                match s[i + 9..].find('>') {
                    Some(p) => i + 9 + p + 1,
                    None => break,
                }
            } else {
                match s[i + 2..].find('>') {
                    Some(p) => i + 2 + p + 1,
                    None => break,
                }
            }
        } else if i + 1 < n {
            i + 1
        } else {
            break;
        };
        i = k;
    }
    found
}

/// `libretro(system)`: carátulas `Named_Boxarts` de una consola.
pub fn libretro(system: &str, fetch: Fetch) -> Result<Vec<Candidate>, String> {
    let url = format!("{BASE}{}/Named_Boxarts/", quote(system, ""));
    let data = fetch(&url, &[]).map_err(|e| e.message)?;
    let html = decode_utf8(&data)?;
    libretro_page(&url, html)
}

/// Candidatos de una página de Libretro ya descargada.
pub fn libretro_page(url: &str, html: &str) -> Result<Vec<Candidate>, String> {
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for href in links(html) {
        let target = urljoin(url, &href)?;
        let split = urlsplit(&target, "")?;
        if !target.starts_with(url) || !split.query.is_empty() {
            continue;
        }
        let last = split.path.rsplit('/').next().unwrap_or("");
        let name = unquote(last);
        if name.to_lowercase().ends_with(".png") {
            let title: String = {
                let count = name.chars().count();
                name.chars().take(count.saturating_sub(4)).collect()
            };
            let candidate = Candidate {
                name: title,
                url: target.clone(),
                source: "Libretro".into(),
                page: target.clone(),
                ..Default::default()
            };
            // dict: una clave repetida conserva su posición y toma el último valor.
            match keys.iter().position(|k| *k == name) {
                Some(slot) => candidates[slot] = candidate,
                None => {
                    keys.push(name);
                    candidates.push(candidate);
                }
            }
        }
    }
    Ok(candidates)
}

// ---------------------------------------------------------------------------
// SteamGridDB

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `repr()` de un valor JSON en Python.
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => u::repr(s),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(py_repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", u::repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => py_str(other),
    }
}

/// `str()` de un valor JSON en Python (lo que escribe una f-string).
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => i.to_string(),
            (_, Some(u)) => u.to_string(),
            _ => float_repr(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// `float(texto)` de Python, o `None` si no es un número válido.
fn py_float(text: &str) -> Option<f64> {
    let mapped: String = u::strip(text)
        .chars()
        .map(|c| match u::decimal_value(c) {
            Some(d) if !c.is_ascii() => char::from_digit(d, 10).unwrap(),
            _ => c,
        })
        .collect();
    let lower = mapped.to_ascii_lowercase();
    let body = lower.strip_prefix(['+', '-']).unwrap_or(&lower);
    if ["inf", "infinity", "nan"].contains(&body) {
        return lower.parse().ok().or(Some(f64::NAN));
    }
    // Guiones bajos solo entre dígitos.
    let bytes = mapped.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'_' {
            let ok = i > 0
                && i + 1 < bytes.len()
                && bytes[i - 1].is_ascii_digit()
                && bytes[i + 1].is_ascii_digit();
            if !ok {
                return None;
            }
        }
    }
    let plain = mapped.replace('_', "");
    let valid = {
        let s = plain.strip_prefix(['+', '-']).unwrap_or(&plain);
        let (mantissa, exponent) = match s.find(['e', 'E']) {
            Some(p) => (&s[..p], Some(&s[p + 1..])),
            None => (s, None),
        };
        let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
        let mantissa_ok = digits(int) && digits(frac) && !(int.is_empty() && frac.is_empty());
        let exponent_ok = exponent.is_none_or(|e| {
            let e = e.strip_prefix(['+', '-']).unwrap_or(e);
            !e.is_empty() && digits(e)
        });
        mantissa_ok && exponent_ok
    };
    valid.then(|| plain.parse().ok()).flatten()
}

/// `rating()`: la valoración de una carátula, si es un número finito.
fn rating(grid: &serde_json::Map<String, Value>) -> Option<f64> {
    let value = match grid.get("score") {
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => py_float(s),
        _ => None,
    }?;
    value.is_finite().then_some(value)
}

fn key<'a>(map: &'a serde_json::Map<String, Value>, k: &str) -> Result<&'a Value, String> {
    map.get(k).ok_or_else(|| format!("'{k}'"))
}

fn object(v: &Value) -> Result<&serde_json::Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("'{}' object has no attribute 'get'", type_name(v)))
}

/// `steamgriddb(query, api_key, platform_titles)`
pub fn steamgriddb(
    query: &str,
    api_key: &str,
    platform_titles: Option<&HashSet<String>>,
    fetch: Fetch,
) -> Result<Vec<Candidate>, String> {
    let key_text = u::strip(api_key);
    if key_text.is_empty() {
        return Err("Introduce tu clave API de SteamGridDB para buscar.".into());
    }
    let auth = format!("Bearer {key_text}");
    let mut api = |path: &str| -> Result<Value, String> {
        let url = format!("https://www.steamgriddb.com/api/v2/{path}");
        let data = fetch(&url, &[("Authorization", &auth)]).map_err(|e| match e.status {
            Some(401 | 403) => "SteamGridDB rechazó la clave API.".to_string(),
            Some(429) => "SteamGridDB ha limitado las peticiones. Prueba más tarde.".into(),
            _ => e.message,
        })?;
        let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
        let result: Value = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        let result = object(&result)?;
        if !result.get("success").is_some_and(truthy) {
            return Err("SteamGridDB no pudo completar la consulta.".into());
        }
        Ok(result
            .get("data")
            .cloned()
            .unwrap_or(Value::Array(Vec::new())))
    };
    let list = |v: Value| -> Result<Vec<Value>, String> {
        match v {
            Value::Array(items) => Ok(items),
            other => Err(format!("'{}' object is not a list", type_name(&other))),
        }
    };
    let name_of = |game: &Value| -> Result<String, String> {
        match key(object(game)?, "name")? {
            Value::String(s) => Ok(s.clone()),
            other => Err(format!(
                "expected string or bytes-like object, got '{}'",
                type_name(other)
            )),
        }
    };
    let mut games = list(api(&format!("search/autocomplete/{}", quote(query, "")))?)?;
    if let Some(titles) = platform_titles {
        let mut kept = Vec::new();
        for game in games {
            if titles.contains(&normalized(&name_of(&game)?)) {
                kept.push(game);
            }
        }
        games = kept;
    }
    let mut results = Vec::new();
    for game in games.iter().take(5) {
        let id = py_str(key(object(game)?, "id")?);
        let mut grids = Vec::new();
        for grid in list(api(&format!("grids/game/{id}?types=static&limit=50"))?)? {
            let map = object(&grid)?;
            let mime_ok = match map.get("mime") {
                None | Some(Value::Null) => true,
                Some(Value::String(m)) => m == "image/png" || m == "image/jpeg",
                Some(_) => false,
            };
            if mime_ok
                && !map.get("nsfw").is_some_and(truthy)
                && !map.get("humor").is_some_and(truthy)
            {
                grids.push(grid);
            }
        }
        // Se conserva la relevancia del juego; sus carátulas, por valoración.
        grids.sort_by(|a, b| {
            let ka = rating(a.as_object().unwrap());
            let kb = rating(b.as_object().unwrap());
            (ka.is_none(), -ka.unwrap_or(0.0))
                .partial_cmp(&(kb.is_none(), -kb.unwrap_or(0.0)))
                .unwrap()
        });
        for grid in grids.iter().take(12) {
            let map = grid.as_object().unwrap();
            let author = match map.get("author") {
                None => String::new(),
                Some(a) => object(a)?.get("name").map(py_str).unwrap_or_default(),
            };
            let dimension = |k: &str| map.get(k).map_or("?".to_string(), py_str);
            let title = py_str(key(object(game)?, "name")?);
            let name = format!(
                "{title} · {}×{} · {author}",
                dimension("width"),
                dimension("height")
            );
            let url = py_str(key(map, "url")?);
            let page = format!(
                "https://www.steamgriddb.com/grid/{}",
                py_str(key(map, "id")?)
            );
            results.push(Candidate {
                name,
                url,
                source: "SteamGridDB".into(),
                page,
                license: String::new(),
                score: rating(map),
            });
        }
    }
    Ok(results)
}

/// `f"{score:g}"`
pub fn format_g(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{:.5e}", x);
    let (mantissa, exponent) = sci.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    if (-4..6).contains(&exponent) {
        let decimals = (5 - exponent).max(0) as usize;
        let fixed = format!("{:.*}", decimals, x);
        let fixed = if fixed.contains('.') {
            fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            fixed
        };
        return fixed;
    }
    let mantissa = if mantissa.contains('.') {
        mantissa.trim_end_matches('0').trim_end_matches('.')
    } else {
        mantissa
    };
    format!(
        "{mantissa}e{}{:02}",
        if exponent < 0 { '-' } else { '+' },
        exponent.abs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_match_python() {
        assert_eq!(format_g(20.0), "20");
        assert_eq!(format_g(4.5), "4.5");
        assert_eq!(format_g(1234567.0), "1.23457e+06");
        assert_eq!(format_g(0.0001), "0.0001");
        assert_eq!(format_g(-2.0), "-2");
        assert_eq!(py_float(" 20 "), Some(20.0));
        assert_eq!(py_float("1_000"), Some(1000.0));
        assert_eq!(py_float("_1"), None);
        assert_eq!(py_float("１２"), Some(12.0));
        assert!(py_float("nan").unwrap().is_nan());
        assert_eq!(py_float("unknown"), None);
        assert_eq!(py_float("5."), Some(5.0));
        assert_eq!(py_float("."), None);
        assert_eq!(
            unescape_attr("a&amp;b&ampx&copy;&#65;&amp="),
            "a&b&ampx©A&amp="
        );
        assert_eq!(
            links(
                r#"<A HREF='x.png'>x</a><a href=y.png /><script><a href="no"></script><a href="&#122;.png">"#
            ),
            vec!["x.png", "y.png", "z.png"]
        );
    }
}
