//! Sugerencias de MyMemory (`romkit_translator.services.suggestions`).
//!
//! Solo se envía el texto original seleccionado y solo cuando la persona lo pide.

use regex::Regex;
use std::sync::LazyLock;

const ENDPOINT: &str = "https://api.mymemory.translated.net/get";
const MAX_RESPONSE: u64 = 1024 * 1024;

static LANGUAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z]{2,3}(?:-[A-Za-z0-9]{2,8})*$").unwrap());

/// `request_url`: comprueba el texto y los idiomas y forma la consulta.
pub fn request_url(text: &str, source: &str, target: &str) -> Result<String, String> {
    if crate::pyunicode::strip(text).is_empty() {
        return Err("No hay texto original para traducir".into());
    }
    if text.len() > 500 {
        return Err(
            "MyMemory admite un máximo de 500 bytes por consulta. Este texto es demasiado largo"
                .into(),
        );
    }
    if [source, target].iter().any(|l| !LANGUAGE.is_match(l)) {
        return Err(
            "Revisa los códigos de idioma del proyecto (por ejemplo: en, ja, es-ES)".into(),
        );
    }
    Ok(format!(
        "{ENDPOINT}?q={}&langpair={}",
        quote_plus(text),
        quote_plus(&format!("{source}|{target}"))
    ))
}

/// `urllib.parse.quote_plus` (lo que usa `urlencode`).
fn quote_plus(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `parse_suggestion`: valida la respuesta y desescapa el HTML.
pub fn parse_suggestion(data: &[u8]) -> Result<String, String> {
    let invalid = || "Respuesta de traducción no válida".to_string();
    let response: serde_json::Value = serde_json::from_slice(data).map_err(|_| invalid())?;
    let object = response.as_object().ok_or_else(invalid)?;
    if object.get("quotaFinished").is_some_and(truthy) {
        return Err(
            "Se ha alcanzado el límite de consultas de MyMemory. Inténtalo más tarde".into(),
        );
    }
    let status = match object.get("responseStatus") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "None".into(),
    };
    if status != "200" {
        let details = object.get("responseDetails").filter(|v| truthy(v));
        return Err(match details {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => "El servicio no pudo traducir el texto".into(),
        });
    }
    let text = object
        .get("responseData")
        .and_then(|d| d.get("translatedText"))
        .and_then(|t| t.as_str());
    match text {
        Some(t) if !crate::pyunicode::strip(t).is_empty() => Ok(html_unescape(t)),
        _ => Err("El servicio no devolvió una sugerencia".into()),
    }
}

fn truthy(value: &serde_json::Value) -> bool {
    use serde_json::Value::*;
    match value {
        Null => false,
        Bool(b) => *b,
        Number(n) => n.as_f64() != Some(0.0),
        String(s) => !s.is_empty(),
        Array(a) => !a.is_empty(),
        Object(o) => !o.is_empty(),
    }
}

struct HtmlTables {
    entities: std::collections::HashMap<String, String>,
    replaced: std::collections::HashMap<u32, String>,
    ignored: std::collections::HashSet<u32>,
}

fn html_tables() -> &'static HtmlTables {
    static TABLES: std::sync::OnceLock<HtmlTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut t = HtmlTables {
            entities: Default::default(),
            replaced: Default::default(),
            ignored: Default::default(),
        };
        let text = |hex: &str| {
            hex.split(' ')
                .filter_map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32))
                .collect::<String>()
        };
        for line in include_str!("../data/html.tsv").lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                ["E", name, value] => {
                    t.entities.insert((*name).into(), text(value));
                }
                ["R", code, value] => {
                    t.replaced
                        .insert(u32::from_str_radix(code, 16).unwrap(), text(value));
                }
                ["X", code] => {
                    t.ignored.insert(u32::from_str_radix(code, 16).unwrap());
                }
                _ => {}
            }
        }
        t
    })
}

/// `name in html.entities.html5` (el nombre incluye el `;` final si lo lleva).
pub fn is_html5_entity(name: &str) -> bool {
    html_tables().entities.contains_key(name)
}

/// `html.unescape` de Python, con sus mismas tablas.
pub fn html_unescape(text: &str) -> String {
    static CHARREF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\x0C <&#;]{1,32};?)").unwrap()
    });
    if !text.contains('&') {
        return text.to_owned();
    }
    let t = html_tables();
    CHARREF
        .replace_all(text, |c: &regex::Captures| {
            let s = &c[1];
            if let Some(number) = s.strip_prefix('#') {
                let number = number.trim_end_matches(';');
                let parsed = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse::<u32>().ok(),
                };
                // Un número que no cabe en u32 es, para Python, mayor que 0x10FFFF.
                let n = parsed.unwrap_or(u32::MAX);
                if let Some(value) = t.replaced.get(&n) {
                    return value.clone();
                }
                if (0xD800..=0xDFFF).contains(&n) || n > 0x10FFFF {
                    return "\u{FFFD}".into();
                }
                if t.ignored.contains(&n) {
                    return String::new();
                }
                return char::from_u32(n).map(String::from).unwrap_or_default();
            }
            if let Some(value) = t.entities.get(s) {
                return value.clone();
            }
            // Prefijo más largo que sea una entidad (por ejemplo, `&notit;` → `¬it;`).
            let cuts: Vec<usize> = s.char_indices().map(|(i, _)| i).skip(2).collect();
            for &x in cuts.iter().rev() {
                if let Some(value) = t.entities.get(&s[..x]) {
                    return format!("{value}{}", &s[x..]);
                }
            }
            format!("&{s}")
        })
        .into_owned()
}

/// Consulta MyMemory (15 s como máximo, respuesta de 1 MiB como máximo).
pub fn fetch(text: &str, source: &str, target: &str) -> Result<String, String> {
    let url = request_url(text, source, target)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(15))
        .build();
    let response = agent
        .get(&url)
        .set("User-Agent", "ROMKit-Translator/0.1")
        .call()
        .map_err(|e| format!("No se pudo obtener la sugerencia: {e}"))?;
    let mut body = Vec::new();
    use std::io::Read;
    response
        .into_reader()
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("No se pudo obtener la sugerencia: {e}"))?;
    if body.len() as u64 > MAX_RESPONSE {
        return Err("Respuesta del servicio demasiado grande".into());
    }
    parse_suggestion(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_same_query_as_base() {
        assert_eq!(
            request_url("Hello traveller!", "en", "es-ES").unwrap(),
            "https://api.mymemory.translated.net/get?q=Hello+traveller%21&langpair=en%7Ces-ES"
        );
        assert!(request_url("  ", "en", "es").is_err());
        assert!(request_url("Hi", "english", "es").is_err());
        assert!(request_url(&"a".repeat(501), "en", "es").is_err());
    }

    #[test]
    fn parses_responses() {
        let ok = br#"{"responseStatus":200,"responseData":{"translatedText":"Hola &amp; adi&oacute;s &#39;x&#x27;"}}"#;
        assert_eq!(parse_suggestion(ok).unwrap(), "Hola & adi\u{f3}s 'x'");
        assert!(parse_suggestion(br#"{"quotaFinished":true}"#)
            .unwrap_err()
            .contains("límite"));
        assert_eq!(
            parse_suggestion(br#"{"responseStatus":403,"responseDetails":"bad"}"#).unwrap_err(),
            "bad"
        );
        assert!(parse_suggestion(b"[1]").is_err());
    }
}
