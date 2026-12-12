//! Validación de traducciones (`romkit_core.validation.translation`).

use crate::codecs::{encoded_len, Encoded};
use crate::model::TranslationUnit;
use crate::pyunicode::{repr, splitlines_count};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationValidation {
    pub encoded_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    pub issues: Vec<Issue>,
}

impl TranslationValidation {
    /// Todas las incidencias de Base son errores.
    pub fn valid(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn to_value(&self) -> Value {
        json!({
            "encoded_bytes": self.encoded_bytes,
            "max_bytes": self.max_bytes,
            "valid": self.valid(),
            "issues": self.issues.iter().map(|i| json!({"code": i.code, "message": i.message})).collect::<Vec<_>>(),
        })
    }
}

/// `validate_translation`: códec, límites de bytes, caracteres y líneas, y controles.
pub fn validate_translation(unit: &TranslationUnit) -> TranslationValidation {
    let mut issues = Vec::new();
    let mut used = None;
    let mut error = |code, message: String| issues.push(Issue { code, message });
    if let Some(encoding) = unit.encoding.as_deref().filter(|e| !e.is_empty()) {
        match encoded_len(encoding, &unit.target) {
            Encoded::Bytes(n) => used = Some(n as u64),
            Encoded::Unencodable => error(
                "unencodable",
                format!("La traducción contiene caracteres no representables en {encoding}"),
            ),
            Encoded::Unknown => error(
                "unknown_encoding",
                format!("Codificación no disponible: {encoding}"),
            ),
        }
    }
    let limits = &unit.constraints;
    if let (Some(used), Some(max)) = (used, limits.max_bytes) {
        if used > max {
            error(
                "max_bytes",
                format!("La traducción usa {used} bytes; el límite es {max}"),
            );
        }
    }
    if let Some(max) = limits.max_chars {
        if unit.target.chars().count() as u64 > max {
            error(
                "max_chars",
                format!("La traducción supera {max} caracteres"),
            );
        }
    }
    if let Some(max) = limits.max_lines {
        if splitlines_count(&unit.target).max(1) as u64 > max {
            error("max_lines", format!("La traducción supera {max} líneas"));
        }
    }
    // Se comparan también los recuentos: conservar una copia no oculta haber perdido otra.
    let mut seen: Vec<&str> = Vec::new();
    for token in &unit.tokens {
        if seen.contains(&token.as_str()) {
            continue;
        }
        seen.push(token);
        if unit.source.matches(token.as_str()).count()
            != unit.target.matches(token.as_str()).count()
        {
            error(
                "token",
                format!(
                    "Debe conservarse el control protegido {} y su número de apariciones",
                    repr(token)
                ),
            );
        }
    }
    TranslationValidation {
        encoded_bytes: used,
        max_bytes: limits.max_bytes,
        issues,
    }
}
