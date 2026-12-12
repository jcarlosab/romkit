//! Escáner conservador de cadenas (`analysis.text_scanner` y `analysis.text_quality`).

use crate::codecs::{is_sjis_lead, sjis_table, Codec, Lookup};
use crate::error::Result;
use crate::model::{ResourceEntry, TextCandidate};
use crate::pyunicode as u;
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct ScannerConfig {
    pub min_chars: usize,
    pub min_printable_ratio: f64,
    pub min_confidence: f64,
    pub max_candidates: usize,
    pub max_text_bytes: usize,
    pub require_terminator: bool,
    pub encodings: Vec<Codec>,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            min_chars: 6,
            min_printable_ratio: 0.95,
            min_confidence: 0.85,
            max_candidates: 1000,
            max_text_bytes: 8192,
            require_terminator: false,
            encodings: Codec::ALL.to_vec(),
        }
    }
}

enum Unit {
    Char,
    Nul,
    Invalid,
}

/// `_character`: clasifica la unidad en `offset` y devuelve cuántos bytes avanzar.
fn character(data: &[u8], offset: usize, codec: Codec) -> (Unit, usize) {
    let value = data[offset];
    let wide = codec.is_wide();
    let fail = if wide { 2 } else { 1 };
    let width;
    let decoded: Option<String>;
    match codec {
        Codec::Utf16Le | Codec::Utf16Be => {
            if offset + 2 > data.len() {
                return (Unit::Invalid, 1);
            }
            let pair = [data[offset], data[offset + 1]];
            let code = if codec == Codec::Utf16Le {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            };
            width = if (0xD800..=0xDBFF).contains(&code) {
                4
            } else {
                2
            };
            if offset + width > data.len() {
                return (Unit::Invalid, fail);
            }
            decoded = codec.decode(&data[offset..offset + width]);
        }
        Codec::Ascii => {
            if value > 127 {
                return (Unit::Invalid, 1);
            }
            width = 1;
            decoded = Some((value as char).to_string());
        }
        Codec::Utf8 => {
            width = match value {
                0..=0x7F => 1,
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => return (Unit::Invalid, 1),
            };
            if offset + width > data.len() {
                return (Unit::Invalid, 1);
            }
            decoded = codec.decode(&data[offset..offset + width]);
        }
        Codec::ShiftJis | Codec::Cp932 => {
            width = if is_sjis_lead(value) { 2 } else { 1 };
            if offset + width > data.len() {
                return (Unit::Invalid, 1);
            }
            decoded = match sjis_table(codec).lookup(&data[offset..offset + width]) {
                Lookup::Char(c) => Some(c.to_string()),
                Lookup::Error => None,
                Lookup::Multi => return (Unit::Invalid, width),
            };
        }
    }
    let Some(text) = decoded else {
        return (Unit::Invalid, fail);
    };
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return (Unit::Invalid, width);
    };
    if c == '\0' {
        return (Unit::Nul, width);
    }
    if (!u::is_printable(c) && !"\r\n\t".contains(c)) || c == '\u{feff}' {
        return (Unit::Invalid, width);
    }
    (Unit::Char, width)
}

/// `plausible_text`: evidencia conservadora de texto natural.
pub fn plausible_text(text: &str) -> bool {
    let (mut latin, mut japanese, mut kana, mut halfwidth, mut other) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for c in text.chars() {
        let code = c as u32;
        if u::is_alpha(c) {
            if u::is_latin_letter(c) {
                latin += 1;
            } else if (0x3040..=0x30FF).contains(&code) {
                japanese += 1;
                kana += 1;
            } else if (0x3400..=0x9FFF).contains(&code) {
                japanese += 1;
            } else if (0xFF66..=0xFF9D).contains(&code) {
                japanese += 1;
                halfwidth += 1;
            } else {
                other += 1;
            }
        } else if !(u::is_space(c)
            || u::is_decimal(c)
            || u::is_punct(c)
            || "$%&+*=|~^@#_\\".contains(c))
        {
            other += 1;
        }
    }
    if other > 0 || latin + japanese == 0 {
        return false;
    }
    if japanese > 0 {
        return kana >= 2
            && japanese as f64 >= 0.6 * (latin + japanese) as f64
            && halfwidth as f64 <= japanese as f64 / 3.0;
    }
    let stripped = u::strip(text);
    if !stripped.chars().any(u::is_space) && stripped.chars().any(|c| "_/\\".contains(c)) {
        return false;
    }
    if stripped.chars().count() >= 8
        && stripped.chars().all(|c| c.is_ascii_hexdigit())
        && stripped.chars().any(|c| c.is_ascii_digit())
    {
        return false;
    }
    let words: Vec<Vec<char>> = stripped
        .split(|c: char| !u::is_word_letter(c))
        .map(|w| w.chars().collect::<Vec<_>>())
        .filter(|w| w.len() >= 2)
        .collect();
    if words.is_empty() {
        return false;
    }
    let normalized: Vec<Vec<char>> = words
        .iter()
        .map(|w| {
            let mut out = Vec::new();
            for &c in w {
                u::nfkd_casefold(c, &mut out);
            }
            out
        })
        .collect();
    let vowels = normalized
        .iter()
        .filter(|w| w.iter().any(|c| "aeiouy".contains(*c)))
        .count();
    if (vowels as f64) < f64::max(1.0, words.len() as f64 / 2.0) {
        return false;
    }
    let letters: Vec<char> = normalized.concat();
    if letters.len() >= 6 {
        let mut counts = std::collections::HashMap::new();
        for c in &letters {
            *counts.entry(c).or_insert(0usize) += 1;
        }
        if *counts.values().max().unwrap() as f64 / letters.len() as f64 > 0.65 {
            return false;
        }
    }
    if words.iter().any(|w| {
        w.len() >= 6
            && w.windows(2)
                .filter(|p| u::is_lower(p[0]) && u::is_upper(p[1]))
                .count()
                >= 2
    }) {
        return false;
    }
    let good = text
        .chars()
        .filter(|&c| u::is_alpha(c) || u::is_space(c) || "'’-.,!?;:{}()[]<>\"".contains(c))
        .count();
    good as f64 >= text.chars().count() as f64 * 0.9
}

#[derive(Default)]
pub struct TextScanner {
    pub config: ScannerConfig,
}

impl TextScanner {
    fn candidate(
        &self,
        data: &[u8],
        resource: &ResourceEntry,
        start: usize,
        end: usize,
        codec: Codec,
        terminator: &[u8],
    ) -> Option<TextCandidate> {
        let raw = &data[start..end];
        let text = codec.decode(raw)?;
        let len = text.chars().count();
        if len < self.config.min_chars
            || u::strip(&text).is_empty()
            || raw.len() > self.config.max_text_bytes
        {
            return None;
        }
        if !plausible_text(&text) {
            return None;
        }
        let plain_latin = text.chars().all(|c| (c as u32) < 128);
        let printable = text
            .chars()
            .filter(|&c| u::is_printable(c) || (plain_latin && "\r\n\t".contains(c)))
            .count() as f64
            / len as f64;
        let letters = text.chars().filter(|&c| u::is_alpha(c)).count() as f64 / len as f64;
        if printable < self.config.min_printable_ratio || letters < 0.5 {
            return None;
        }
        if self.config.require_terminator && terminator.is_empty() {
            return None;
        }
        let kana = text.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
        let words = u::split(&text);
        let natural = u::strip(&text).contains(' ') || kana || (plain_latin && words.len() >= 2);
        let latin = text.chars().any(u::lower_in_a_z);
        let mut confidence = 0.65
            + if terminator.is_empty() { 0.0 } else { 0.15 }
            + if natural { 0.1 } else { 0.0 }
            + if latin { 0.05 } else { 0.0 };
        if terminator.is_empty() && plain_latin && latin && words.len() >= 2 {
            confidence += 0.05;
        }
        if confidence + 1e-9 < self.config.min_confidence {
            return None;
        }
        Some(TextCandidate {
            resource_id: resource.resource_id.clone(),
            logical_path: resource.logical_path.clone(),
            offset: start as u64,
            encoding: codec.name().into(),
            length_bytes: raw.len() as u64,
            text,
            terminator: terminator.to_vec(),
            confidence: confidence.min(1.0),
            evidence: vec![
                "Escritura coherente".into(),
                if terminator.is_empty() {
                    "Sin terminador"
                } else {
                    "Terminador observado"
                }
                .into(),
                format!("Imprimibles: {:.0}%", printable * 100.0),
            ],
        })
    }

    /// `TextScanner.scan`: candidatos ordenados por `(offset, encoding)`.
    pub fn scan(&self, data: &[u8], resource: &ResourceEntry) -> Vec<TextCandidate> {
        let mut candidates: Vec<TextCandidate> = Vec::new();
        let mut seen: HashSet<(u64, u64, String)> = HashSet::new();
        let finish = |mut c: Vec<TextCandidate>| {
            c.sort_by(|a, b| (a.offset, &a.encoding).cmp(&(b.offset, &b.encoding)));
            c
        };
        for &codec in &self.config.encodings {
            for alignment in 0..if codec.is_wide() { 2 } else { 1 } {
                let mut offset = alignment;
                let mut start: Option<usize> = None;
                while offset < data.len() {
                    let (mut unit, mut width) = character(data, offset, codec);
                    if matches!(unit, Unit::Invalid | Unit::Nul) {
                        if let Some(s) = start {
                            let terminator = if matches!(unit, Unit::Nul) {
                                &data[offset..(offset + width).min(data.len())]
                            } else {
                                &[][..]
                            };
                            if let Some(candidate) =
                                self.candidate(data, resource, s, offset, codec, terminator)
                            {
                                let key = (
                                    candidate.offset,
                                    candidate.length_bytes,
                                    candidate.text.clone(),
                                );
                                if seen.insert(key) {
                                    candidates.push(candidate);
                                    if candidates.len() >= self.config.max_candidates {
                                        return finish(candidates);
                                    }
                                }
                            }
                        }
                        start = None;
                    } else {
                        let s = *start.get_or_insert(offset);
                        if offset - s > self.config.max_text_bytes {
                            // Descarta la secuencia demasiado larga completa, incluido su final.
                            while offset < data.len() {
                                (unit, width) = character(data, offset, codec);
                                if matches!(unit, Unit::Invalid | Unit::Nul) {
                                    break;
                                }
                                offset += width;
                            }
                            start = None;
                        }
                    }
                    offset += width;
                }
                if let (Some(s), false) = (start, self.config.require_terminator) {
                    if let Some(candidate) =
                        self.candidate(data, resource, s, data.len(), codec, &[])
                    {
                        if seen.insert((
                            candidate.offset,
                            candidate.length_bytes,
                            candidate.text.clone(),
                        )) {
                            candidates.push(candidate);
                        }
                    }
                }
            }
        }
        finish(candidates)
    }

    /// `scan_file`: omite formatos binarios conocidos y contenedores.
    pub fn scan_file(&self, path: &Path, resource: &ResourceEntry) -> Result<Vec<TextCandidate>> {
        let file = std::fs::File::open(path)?;
        if file.metadata()?.len() == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: mapa de solo lectura; el archivo no se modifica mientras se analiza.
        let data = unsafe { memmap2::Mmap::map(&file)? };
        const SKIP: [&[u8]; 16] = [
            b"\x89PNG",
            b"\xff\xd8\xff",
            b"GIF87a",
            b"GIF89a",
            b"BM",
            b"RIFF",
            b"OggS",
            b"fLaC",
            b"ID3",
            b"PSMF",
            b"\x7fELF",
            b"~PSP",
            b"\x00PSF",
            b"MIG.",
            b"LDMU",
            b"DRB\x00",
        ];
        if SKIP.iter().any(|m| data.starts_with(m)) || recognized_container(&data) {
            return Ok(Vec::new());
        }
        Ok(self.scan(&data, resource))
    }
}

/// `recognized_container`: BND, ZIP, gzip o cabecera zlib.
pub fn recognized_container(data: &[u8]) -> bool {
    let head = &data[..data.len().min(16)];
    let zlib = head.len() >= 2
        && head[0] & 15 == 8
        && head[0] >> 4 <= 7
        && u16::from_be_bytes([head[0], head[1]]).is_multiple_of(31);
    [&b"BND\0"[..], b"PK\x03\x04", b"PK\x05\x06", b"\x1f\x8b"]
        .iter()
        .any(|m| head.starts_with(m))
        || zlib
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource() -> ResourceEntry {
        crate::inventory::resource_entry("TEXT.BIN", 0, "0".repeat(64), b"")
    }

    #[test]
    fn finds_terminated_strings_like_base() {
        let data = b"\xff\x00Hello traveller!\x00Good morning!\x00";
        let found = TextScanner::default().scan(data, &resource());
        let texts: Vec<_> = found
            .iter()
            .map(|c| (c.offset, c.encoding.as_str(), c.text.as_str(), c.confidence))
            .collect();
        assert_eq!(
            texts,
            vec![
                (2, "ascii", "Hello traveller!", 0.9500000000000001),
                (19, "ascii", "Good morning!", 0.9500000000000001)
            ]
        );
        assert_eq!(found[0].evidence[2], "Imprimibles: 100%");
    }

    #[test]
    fn rejects_noise() {
        for noise in ["AbCdEfGhIjKl", "deadbeef1234", "path/to_file", "aaaaaaaaaa"] {
            assert!(!plausible_text(noise), "{noise}");
        }
        assert!(plausible_text("こんにちは、世界"));
        assert!(plausible_text("Good morning!"));
    }

    #[test]
    fn percent_rounding_is_half_even() {
        assert_eq!(format!("{:.0}%", 0.125 * 100.0), "12%");
        assert_eq!(format!("{:.0}%", 0.875 * 100.0), "88%");
    }
}
