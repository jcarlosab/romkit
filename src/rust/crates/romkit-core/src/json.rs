//! JSON con el formato de `json.dumps(..., ensure_ascii=False)` de Python y lectura
//! estricta (claves duplicadas rechazadas, como el `object_pairs_hook` de Base).

use serde_json::{Map, Number, Value};
use std::fmt::Write;

/// Escribe una cadena JSON como `json.dumps(s, ensure_ascii=False)`.
pub fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `json.dumps(s, ensure_ascii=False)` de una cadena.
pub fn dumps_str(s: &str) -> String {
    let mut out = String::new();
    write_str(&mut out, s);
    out
}

/// Escribe un valor en formato compacto (`separators=(",", ":")`), conservando el orden.
pub fn write_compact(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_str(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_compact(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, k);
                out.push(':');
                write_compact(out, v);
            }
            out.push('}');
        }
    }
}

/// Lee JSON rechazando claves duplicadas en cualquier nivel.
pub fn parse_strict(text: &str) -> Result<Value, String> {
    use serde::de::DeserializeSeed;
    let mut de = serde_json::Deserializer::from_str(text);
    let value = StrictValue
        .deserialize(&mut de)
        .map_err(|e| e.to_string())?;
    de.end().map_err(|e| e.to_string())?;
    Ok(value)
}

struct StrictValue;

impl<'de> serde::de::DeserializeSeed<'de> for StrictValue {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> serde::de::Visitor<'de> for StrictVisitor {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("un valor JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Value, E> {
        Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom("número no finito"))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(StrictValue)? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if out.contains_key(&key) {
                return Err(serde::de::Error::custom(format!("Campo duplicado: {key}")));
            }
            let value = map.next_value_seed(StrictValue)?;
            out.insert(key, value);
        }
        Ok(Value::Object(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_python() {
        let s = "a\u{1b}\u{08}\u{0c}\u{2028}\u{7f}\u{0}\"\\\t\n\ré😀";
        assert_eq!(
            dumps_str(s),
            "\"a\\u001b\\b\\f\u{2028}\u{7f}\\u0000\\\"\\\\\\t\\n\\ré😀\""
        );
    }

    #[test]
    fn rejects_duplicates_at_any_level() {
        assert!(parse_strict(r#"{"a":1,"a":2}"#).is_err());
        assert!(parse_strict(r#"{"a":{"b":1,"b":2}}"#).is_err());
        assert!(parse_strict(r#"{"a":1} "#).is_ok());
    }
}

/// Valor JSON que conserva el orden de inserción de las claves, como los `dict` de
/// Python. Sirve para escribir archivos idénticos a `json.dumps` de Base.
#[derive(Clone, Debug, PartialEq)]
pub enum Ordered {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    List(Vec<Ordered>),
    Dict(Vec<(String, Ordered)>),
}

impl From<&str> for Ordered {
    fn from(s: &str) -> Self {
        Ordered::Str(s.into())
    }
}
impl From<String> for Ordered {
    fn from(s: String) -> Self {
        Ordered::Str(s)
    }
}
impl<T: Into<i128>> From<Option<T>> for Ordered {
    fn from(v: Option<T>) -> Self {
        v.map_or(Ordered::Null, |v| Ordered::Int(v.into()))
    }
}

/// Construye un `Ordered::Dict` con las claves en el orden dado.
#[macro_export]
macro_rules! ordered {
    ($($key:expr => $value:expr),* $(,)?) => {
        $crate::json::Ordered::Dict(vec![$(($key.to_string(), $value)),*])
    };
}

/// `json.dumps(value, ensure_ascii=False, indent=2)`
pub fn dumps_indent(value: &Ordered) -> String {
    fn write(out: &mut String, value: &Ordered, level: usize) {
        let pad = |out: &mut String, level: usize| {
            out.push('\n');
            out.push_str(&"  ".repeat(level));
        };
        match value {
            Ordered::Null => out.push_str("null"),
            Ordered::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Ordered::Int(n) => out.push_str(&n.to_string()),
            Ordered::Float(x) => out.push_str(&float_repr(*x)),
            Ordered::Str(s) => write_str(out, s),
            Ordered::List(items) if items.is_empty() => out.push_str("[]"),
            Ordered::Dict(items) if items.is_empty() => out.push_str("{}"),
            Ordered::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, level + 1);
                    write(out, item, level + 1);
                }
                pad(out, level);
                out.push(']');
            }
            Ordered::Dict(items) => {
                out.push('{');
                for (i, (key, item)) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, level + 1);
                    write_str(out, key);
                    out.push_str(": ");
                    write(out, item, level + 1);
                }
                pad(out, level);
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    write(&mut out, value, 0);
    out
}

/// `repr(float)` de Python (también es como lo escribe `json.dumps`).
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    // `{:e}` da los dígitos más cortos que conservan el valor, como Python.
    let sci = format!("{:e}", x.abs());
    let (mantissa, exponent) = sci.split_once('e').unwrap();
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().unwrap();
    let decpt = exponent + 1;
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if decpt <= -4 || decpt > 16 {
        let mut m = digits[..1].to_owned();
        if digits.len() > 1 {
            m.push('.');
            m.push_str(&digits[1..]);
        }
        let e = decpt - 1;
        return format!("{sign}{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    let body = if decpt <= 0 {
        format!("0.{}{digits}", "0".repeat((-decpt) as usize))
    } else if decpt as usize >= digits.len() {
        format!("{digits}{}.0", "0".repeat(decpt as usize - digits.len()))
    } else {
        format!(
            "{}.{}",
            &digits[..decpt as usize],
            &digits[decpt as usize..]
        )
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod float_tests {
    use super::float_repr;

    #[test]
    fn matches_python_repr() {
        for (x, s) in [
            (20.0, "20.0"),
            (0.1, "0.1"),
            (-2.5, "-2.5"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (0.0001, "0.0001"),
            (1e-5, "1e-05"),
            (123.456, "123.456"),
            (1.5e300, "1.5e+300"),
            (-0.0, "-0.0"),
        ] {
            assert_eq!(float_repr(x), s);
        }
    }
}

/// Lee JSON conservando el orden de las claves (como `json.loads` en un `dict`).
/// Una clave repetida conserva su primera posición y el último valor, como Python.
pub fn parse_ordered(text: &str) -> Result<Ordered, String> {
    use serde::de::{Deserializer as _, MapAccess, SeqAccess, Visitor};
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Ordered;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON")
        }
        fn visit_unit<E>(self) -> Result<Ordered, E> {
            Ok(Ordered::Null)
        }
        fn visit_bool<E>(self, v: bool) -> Result<Ordered, E> {
            Ok(Ordered::Bool(v))
        }
        fn visit_i64<E>(self, v: i64) -> Result<Ordered, E> {
            Ok(Ordered::Int(v.into()))
        }
        fn visit_u64<E>(self, v: u64) -> Result<Ordered, E> {
            Ok(Ordered::Int(v.into()))
        }
        fn visit_f64<E>(self, v: f64) -> Result<Ordered, E> {
            Ok(Ordered::Float(v))
        }
        fn visit_str<E>(self, v: &str) -> Result<Ordered, E> {
            Ok(Ordered::Str(v.into()))
        }
        fn visit_string<E>(self, v: String) -> Result<Ordered, E> {
            Ok(Ordered::Str(v))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Ordered, A::Error> {
            let mut items = Vec::new();
            while let Some(item) = seq.next_element_seed(Seed)? {
                items.push(item);
            }
            Ok(Ordered::List(items))
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
            let mut items: Vec<(String, Ordered)> = Vec::new();
            while let Some(key) = map.next_key::<String>()? {
                let value = map.next_value_seed(Seed)?;
                match items.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = value,
                    None => items.push((key, value)),
                }
            }
            Ok(Ordered::Dict(items))
        }
    }
    struct Seed;
    impl<'de> serde::de::DeserializeSeed<'de> for Seed {
        type Value = Ordered;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Ordered, D::Error> {
            d.deserialize_any(V)
        }
    }
    let mut de = serde_json::Deserializer::from_str(text);
    let value = (&mut de).deserialize_any(V).map_err(|e| e.to_string())?;
    de.end().map_err(|e| e.to_string())?;
    Ok(value)
}

impl Ordered {
    /// Valor de una clave de un `Dict`.
    pub fn get(&self, key: &str) -> Option<&Ordered> {
        match self {
            Ordered::Dict(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Verdad de Python (`bool(valor)`).
    pub fn truthy(&self) -> bool {
        match self {
            Ordered::Null => false,
            Ordered::Bool(b) => *b,
            Ordered::Int(n) => *n != 0,
            Ordered::Float(x) => *x != 0.0,
            Ordered::Str(s) => !s.is_empty(),
            Ordered::List(v) => !v.is_empty(),
            Ordered::Dict(v) => !v.is_empty(),
        }
    }
}
