//! Caracteres especiales de las traducciones (`romkit_core.project.characters`):
//! inventario y sustitución con vista previa, sin tocar controles ni originales.

use crate::codecs::{encoded_len, Encoded};
use crate::error::{Error, Result};
use crate::model::{TranslationStatus, TranslationUnit};
use crate::pyunicode::PY_SPACE_CLASS;
use crate::validation::validate_translation;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

const PRINTF: &str = "diuoxXfFeEgGaAcspn";

/// `translation_memory.CONTROLS`: variables, etiquetas, printf y códigos de control.
pub static CONTROLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\{{[^{{}}]+\}}|<[^<>]+>|%(?:[^%{s}])+%|%%[{p}]?|%(?:\d+\$)?[-+#0]*(?:\d+|\*)?(?:\.(?:\d+|\*))?[{p}]|[\x00-\x08\x0B\x0C\x0E-\x1F\x{{2460}}-\x{{2473}}]",
        s = &PY_SPACE_CLASS[1..PY_SPACE_CLASS.len() - 1],
        p = PRINTF
    ))
    .unwrap()
});

/// Recuento de controles (`Counter(CONTROLS.findall(text))`).
pub fn control_counts(text: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for m in CONTROLS.find_iter(text) {
        *counts.entry(m.as_str()).or_insert(0) += 1;
    }
    counts
}

/// `spans`: trozos de la traducción, marcando los protegidos (controles y tokens).
pub fn spans(unit: &TranslationUnit) -> Vec<(bool, &str)> {
    let target = unit.target.as_str();
    let mut ranges: Vec<(usize, usize)> = CONTROLS
        .find_iter(target)
        .map(|m| (m.start(), m.end()))
        .collect();
    for token in unit.tokens.iter().filter(|t| !t.is_empty()) {
        ranges.extend(
            target
                .match_indices(token.as_str())
                .map(|(i, t)| (i, i + t.len())),
        );
    }
    ranges.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut out = Vec::new();
    let mut cursor = 0;
    for (start, end) in merged {
        out.push((false, &target[cursor..start]));
        out.push((true, &target[start..end]));
        cursor = end;
    }
    out.push((false, &target[cursor..]));
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterInfo {
    pub character: char,
    pub occurrences: usize,
    pub entries: usize,
    pub encodings: Vec<String>,
    pub unsupported: Vec<String>,
}

/// `inspect_characters`: caracteres no ASCII fuera de los controles, por código.
pub fn inspect_characters(units: &[TranslationUnit]) -> Vec<CharacterInfo> {
    let mut counts: BTreeMap<char, usize> = BTreeMap::new();
    let mut entries: HashMap<char, usize> = HashMap::new();
    let mut codecs: HashMap<char, BTreeSet<String>> = HashMap::new();
    for unit in units {
        let mut found: BTreeMap<char, usize> = BTreeMap::new();
        for (protected, text) in spans(unit) {
            if !protected {
                for c in text.chars().filter(|&c| c as u32 > 127) {
                    *found.entry(c).or_insert(0) += 1;
                }
            }
        }
        for (&c, &n) in &found {
            *counts.entry(c).or_insert(0) += n;
            *entries.entry(c).or_insert(0) += 1;
            let set = codecs.entry(c).or_default();
            if let Some(e) = &unit.encoding {
                set.insert(e.clone());
            }
        }
    }
    counts
        .into_iter()
        .map(|(c, occurrences)| {
            let encodings: Vec<String> = codecs[&c].iter().cloned().collect();
            let unsupported = encodings
                .iter()
                .filter(|e| !matches!(encoded_len(e, &c.to_string()), Encoded::Bytes(_)))
                .cloned()
                .collect();
            CharacterInfo {
                character: c,
                occurrences,
                entries: entries[&c],
                encodings,
                unsupported,
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterChange {
    pub row: usize,
    pub before: TranslationUnit,
    pub after: TranslationUnit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterPlan {
    pub mapping: Vec<(char, String)>,
    pub changes: Vec<CharacterChange>,
    pub occurrences: usize,
    pub invalid_entries: usize,
}

const MAX_RESULT_CHARS: usize = 64 * 1024 * 1024;

/// `plan_substitutions`: calcula sin aplicar las sustituciones de `mapping`.
/// Las sustituciones no se encadenan y los controles quedan intactos.
pub fn plan_substitutions(
    units: &[TranslationUnit],
    mapping: &[(char, String)],
) -> Result<CharacterPlan> {
    let mapping: BTreeMap<char, String> = mapping
        .iter()
        .filter(|(c, t)| *t != c.to_string())
        .cloned()
        .collect();
    if mapping.values().any(|t| t.contains('\0')) {
        return Err(Error::validation(
            "No se admiten bytes cero en las sustituciones",
        ));
    }
    let (mut changes, mut occurrences, mut invalid, mut size) = (Vec::new(), 0, 0, 0);
    for (row, unit) in units.iter().enumerate() {
        let mut target = String::with_capacity(unit.target.len());
        let mut hits = 0;
        for (protected, text) in spans(unit) {
            if protected {
                target.push_str(text);
                continue;
            }
            for c in text.chars() {
                match mapping.get(&c) {
                    Some(replacement) => {
                        target.push_str(replacement);
                        hits += 1;
                    }
                    None => target.push(c),
                }
            }
        }
        if target == unit.target {
            continue;
        }
        let tokens_changed =
            unit.tokens.iter().filter(|t| !t.is_empty()).any(|t| {
                target.matches(t.as_str()).count() != unit.target.matches(t.as_str()).count()
            });
        if control_counts(&target) != control_counts(&unit.target) || tokens_changed {
            return Err(Error::validation(format!(
                "{}: la sustitución crearía o alteraría controles protegidos",
                unit.id
            )));
        }
        size += target.chars().count();
        if size > MAX_RESULT_CHARS {
            return Err(Error::validation(
                "El resultado supera 64 millones de caracteres; divide las sustituciones en lotes",
            ));
        }
        let mut after = unit.clone();
        after.status = if target.is_empty() {
            TranslationStatus::Untranslated
        } else {
            TranslationStatus::Translated
        };
        after.target = target;
        invalid += usize::from(!validate_translation(&after).valid());
        changes.push(CharacterChange {
            row,
            before: unit.clone(),
            after,
        });
        occurrences += hits;
    }
    Ok(CharacterPlan {
        mapping: mapping.into_iter().collect(),
        changes,
        occurrences,
        invalid_entries: invalid,
    })
}
