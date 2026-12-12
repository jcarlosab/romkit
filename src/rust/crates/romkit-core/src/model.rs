//! Modelos de `romkit_core.models` con sus mismas validaciones y serialización.

use crate::error::{Error, Result};
use crate::pyunicode;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

// --- Validadores (`romkit_core.models.common`) ---

pub fn check_text(value: &str, field: &str) -> Result<()> {
    if pyunicode::strip(value).is_empty() {
        return Err(Error::validation(format!(
            "{field} must be a non-empty string"
        )));
    }
    Ok(())
}

pub fn check_sha256(value: &str) -> Result<()> {
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(Error::validation(
            "sha256 must contain 64 lowercase hexadecimal digits",
        ))
    }
}

pub fn check_platform(value: &str) -> Result<()> {
    let mut chars = value.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(Error::validation(
            "platform must be a non-empty lowercase backend ID",
        ))
    }
}

pub fn check_logical_path(value: &str) -> Result<()> {
    check_text(value, "logical_path")?;
    if value.contains('\\')
        || value.contains(':')
        || value.starts_with('/')
        || value
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(Error::validation(
            "logical_path must be a relative POSIX path without traversal",
        ));
    }
    Ok(())
}

/// `v.fields`: claves obligatorias presentes y ninguna desconocida.
pub fn check_fields(data: &Map<String, Value>, allowed: &[&str], required: &[&str]) -> Result<()> {
    let mut missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|k| !data.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        missing.sort_unstable();
        return Err(Error::validation(format!("Missing fields: {missing:?}")));
    }
    let mut unknown: Vec<&str> = data
        .keys()
        .map(String::as_str)
        .filter(|k| !allowed.contains(k))
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        return Err(Error::validation(format!("Unknown fields: {unknown:?}")));
    }
    Ok(())
}

fn as_object(value: &Value) -> Result<&Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| Error::validation("Expected an object"))
}

/// `type(value) is int and value >= 0` (un `bool` o un `float` no valen).
fn as_int(value: &Value, field: &str) -> Result<u64> {
    value
        .as_u64()
        .filter(|_| value.is_u64())
        .ok_or_else(|| Error::validation(format!("{field} must be an integer >= 0")))
}

fn as_string(value: &Value, field: &str, empty: bool) -> Result<String> {
    let s = value.as_str().ok_or_else(|| {
        Error::validation(format!(
            "{field} must be a {}",
            if empty { "string" } else { "non-empty string" }
        ))
    })?;
    if !empty {
        check_text(s, field)?;
    }
    Ok(s.to_owned())
}

// --- Traducción ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationStatus {
    Untranslated,
    Translated,
    Reviewed,
}

impl TranslationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Untranslated => "untranslated",
            Self::Translated => "translated",
            Self::Reviewed => "reviewed",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "untranslated" => Ok(Self::Untranslated),
            "translated" => Ok(Self::Translated),
            "reviewed" => Ok(Self::Reviewed),
            _ => Err(Error::validation(format!("Invalid status: {value:?}"))),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextConstraints {
    pub max_bytes: Option<u64>,
    pub max_chars: Option<u64>,
    pub max_lines: Option<u64>,
}

impl TextConstraints {
    const NAMES: [&'static str; 3] = ["max_bytes", "max_chars", "max_lines"];

    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        for (name, value) in
            Self::NAMES
                .iter()
                .zip([self.max_bytes, self.max_chars, self.max_lines])
        {
            if let Some(v) = value {
                map.insert((*name).into(), v.into());
            }
        }
        Value::Object(map)
    }

    pub fn from_value(value: &Value) -> Result<Self> {
        let data = as_object(value)?;
        check_fields(data, &Self::NAMES, &[])?;
        let get = |k: &str| -> Result<Option<u64>> {
            match data.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => as_int(v, k).map(Some),
            }
        };
        Ok(Self {
            max_bytes: get("max_bytes")?,
            max_chars: get("max_chars")?,
            max_lines: get("max_lines")?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationUnit {
    pub id: String,
    pub source: String,
    pub target: String,
    pub status: TranslationStatus,
    pub context: String,
    pub encoding: Option<String>,
    pub constraints: TextConstraints,
    pub tokens: Vec<String>,
    pub notes: String,
}

/// Campos obligatorios de una línea JSONL (`schema.JSONL_FIELDS`).
pub const JSONL_FIELDS: [&str; 8] = [
    "id",
    "source",
    "target",
    "status",
    "context",
    "encoding",
    "constraints",
    "tokens",
];
const UNIT_FIELDS: [&str; 9] = [
    "id",
    "source",
    "target",
    "status",
    "context",
    "encoding",
    "constraints",
    "tokens",
    "notes",
];

impl TranslationUnit {
    pub fn new(id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
            target: String::new(),
            status: TranslationStatus::Untranslated,
            context: String::new(),
            encoding: None,
            constraints: TextConstraints::default(),
            tokens: Vec::new(),
            notes: String::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        check_text(&self.id, "id")?;
        check_text(&self.source, "source")?;
        if let Some(e) = &self.encoding {
            check_text(e, "encoding")?;
        }
        for t in &self.tokens {
            check_text(t, "tokens")?;
        }
        Ok(())
    }

    pub fn to_value(&self) -> Value {
        json!({
            "id": self.id, "source": self.source, "target": self.target, "status": self.status.as_str(),
            "context": self.context, "encoding": self.encoding, "constraints": self.constraints.to_value(),
            "tokens": self.tokens, "notes": self.notes,
        })
    }

    /// `TranslationUnit.from_dict` (no exige los campos de JSONL).
    pub fn from_value(value: &Value) -> Result<Self> {
        let data = as_object(value)?;
        check_fields(data, &UNIT_FIELDS, &["id", "source"])?;
        let text = |k: &str, empty: bool| -> Result<String> {
            match data.get(k) {
                None => Ok(String::new()),
                Some(v) => as_string(v, k, empty),
            }
        };
        let unit = Self {
            id: text("id", false)?,
            source: text("source", false)?,
            target: text("target", true)?,
            status: match data.get("status") {
                None => TranslationStatus::Untranslated,
                Some(v) => TranslationStatus::parse(
                    v.as_str()
                        .ok_or_else(|| Error::validation(format!("Invalid status: {v}")))?,
                )?,
            },
            context: text("context", true)?,
            encoding: match data.get("encoding") {
                None | Some(Value::Null) => None,
                Some(v) => Some(as_string(v, "encoding", false)?),
            },
            constraints: match data.get("constraints") {
                None => TextConstraints::default(),
                Some(v) => TextConstraints::from_value(v)?,
            },
            tokens: match data.get("tokens") {
                None => Vec::new(),
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|t| as_string(t, "tokens", false))
                    .collect::<Result<_>>()?,
                Some(_) => return Err(Error::validation("tokens must be a list or tuple")),
            },
            notes: text("notes", true)?,
        };
        unit.validate()?;
        Ok(unit)
    }

    /// Línea JSONL idéntica a la de Base, sin el salto final.
    pub fn to_jsonl(&self) -> String {
        use crate::json::write_str;
        // Orden de campos de `TranslationUnit.to_dict` (serde_json ordenaría las claves).
        let mut out = String::from("{\"id\":");
        write_str(&mut out, &self.id);
        out.push_str(",\"source\":");
        write_str(&mut out, &self.source);
        out.push_str(",\"target\":");
        write_str(&mut out, &self.target);
        out.push_str(",\"status\":");
        write_str(&mut out, self.status.as_str());
        out.push_str(",\"context\":");
        write_str(&mut out, &self.context);
        out.push_str(",\"encoding\":");
        match &self.encoding {
            Some(e) => write_str(&mut out, e),
            None => out.push_str("null"),
        }
        out.push_str(",\"constraints\":{");
        let limits = [
            ("max_bytes", self.constraints.max_bytes),
            ("max_chars", self.constraints.max_chars),
            ("max_lines", self.constraints.max_lines),
        ];
        for (i, (name, value)) in limits
            .iter()
            .filter_map(|(n, v)| v.map(|v| (n, v)))
            .enumerate()
        {
            if i > 0 {
                out.push(',');
            }
            write_str(&mut out, name);
            out.push(':');
            out.push_str(&value.to_string());
        }
        out.push_str("},\"tokens\":[");
        for (i, token) in self.tokens.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_str(&mut out, token);
        }
        out.push_str("],\"notes\":");
        write_str(&mut out, &self.notes);
        out.push('}');
        out
    }
}

// --- Proyecto ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectConfig {
    pub platform: String,
    pub source_sha256: String,
    pub source_language: String,
    pub target_language: String,
    pub schema_version: u64,
}

impl ProjectConfig {
    pub fn new(
        platform: &str,
        source_sha256: &str,
        source_language: &str,
        target_language: &str,
    ) -> Result<Self> {
        let config = Self {
            platform: platform.into(),
            source_sha256: source_sha256.into(),
            source_language: source_language.into(),
            target_language: target_language.into(),
            schema_version: 1,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
        check_platform(&self.platform)?;
        check_sha256(&self.source_sha256)?;
        check_text(&self.source_language, "source_language")?;
        check_text(&self.target_language, "target_language")?;
        if self.schema_version != 1 {
            return Err(Error::validation(format!(
                "Unsupported project schema: {}",
                self.schema_version
            )));
        }
        Ok(())
    }

    /// `ProjectConfig.to_toml()`: cada valor con `json.dumps(..., ensure_ascii=False)`.
    pub fn to_toml(&self) -> String {
        format!(
            "schema_version = {}\nplatform = {}\nsource_sha256 = {}\nsource_language = {}\ntarget_language = {}\n",
            self.schema_version,
            crate::json::dumps_str(&self.platform),
            crate::json::dumps_str(&self.source_sha256),
            crate::json::dumps_str(&self.source_language),
            crate::json::dumps_str(&self.target_language),
        )
    }

    pub fn from_toml(content: &str) -> Result<Self> {
        let table: toml::Table = content
            .parse()
            .map_err(|_| Error::serialization("Invalid TOML document"))?;
        let names = [
            "schema_version",
            "platform",
            "source_sha256",
            "source_language",
            "target_language",
        ];
        let mut missing: Vec<&str> = names[1..]
            .iter()
            .copied()
            .filter(|k| !table.contains_key(*k))
            .collect();
        if !missing.is_empty() {
            missing.sort_unstable();
            return Err(Error::validation(format!("Missing fields: {missing:?}")));
        }
        let mut unknown: Vec<&str> = table
            .keys()
            .map(String::as_str)
            .filter(|k| !names.contains(k))
            .collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            return Err(Error::validation(format!("Unknown fields: {unknown:?}")));
        }
        let text = |k: &str| -> Result<String> {
            table[k]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::validation(format!("{k} must be a non-empty string")))
        };
        let schema_version = match table.get("schema_version") {
            None => 1,
            Some(toml::Value::Integer(v)) if *v >= 1 => *v as u64,
            Some(_) => return Err(Error::validation("schema_version must be an integer >= 1")),
        };
        let config = Self {
            platform: table["platform"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::validation("platform must be a non-empty lowercase backend ID")
                })?,
            source_sha256: table["source_sha256"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::validation("sha256 must contain 64 lowercase hexadecimal digits")
                })?,
            source_language: text("source_language")?,
            target_language: text("target_language")?,
            schema_version,
        };
        config.validate()?;
        Ok(config)
    }
}

// --- Recursos e imágenes ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisStatus {
    Unknown,
    Pending,
    Analyzed,
    Failed,
}

impl AnalysisStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Pending => "pending",
            Self::Analyzed => "analyzed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceEntry {
    pub resource_id: String,
    pub logical_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub detected_type: String,
    pub analysis_status: AnalysisStatus,
    pub type_status: String,
    pub extension: String,
}

impl ResourceEntry {
    pub fn to_value(&self) -> Value {
        json!({
            "resource_id": self.resource_id, "logical_path": self.logical_path, "size_bytes": self.size_bytes,
            "sha256": self.sha256, "detected_type": self.detected_type, "analysis_status": self.analysis_status.as_str(),
            "type_status": self.type_status, "extension": self.extension,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextCandidate {
    pub resource_id: String,
    pub logical_path: String,
    pub offset: u64,
    pub encoding: String,
    pub length_bytes: u64,
    pub text: String,
    pub terminator: Vec<u8>,
    pub confidence: f64,
    pub evidence: Vec<String>,
}

impl TextCandidate {
    /// Fin del rango de bytes, incluido el terminador.
    pub fn end(&self) -> u64 {
        self.offset + self.length_bytes + self.terminator.len() as u64
    }

    pub fn to_value(&self) -> Value {
        json!({
            "resource_id": self.resource_id, "logical_path": self.logical_path, "offset": self.offset,
            "encoding": self.encoding, "length_bytes": self.length_bytes, "text": self.text,
            "terminator": crate::hex(&self.terminator), "confidence": self.confidence,
            "evidence": self.evidence, "transforms": {"schema_version": 1, "steps": []},
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputImage {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
    pub detected_platform: Option<String>,
    pub selected_platform: Option<String>,
}
