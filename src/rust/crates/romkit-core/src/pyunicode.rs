//! Propiedades Unicode con la semántica exacta de Python 3.13 (Unicode 15.1).
//!
//! Las tablas de `data/` se generaron con el mismo intérprete que la edición Base
//! (ya retirada) y se guardan en el repositorio.

use std::collections::HashMap;
use std::sync::OnceLock;

const PRINTABLE: u16 = 1;
const ALPHA: u16 = 1 << 1;
const DECIMAL: u16 = 1 << 2;
const SPACE: u16 = 1 << 3;
const PUNCT: u16 = 1 << 4;
const LATIN: u16 = 1 << 5;
const ALNUM: u16 = 1 << 6;
const LOWER: u16 = 1 << 7;
const UPPER: u16 = 1 << 8;
const LOWER_AZ: u16 = 1 << 9;
const COMBINING: u16 = 1 << 10;
const FORMAT: u16 = 1 << 11;

/// Clase de expresión regular equivalente a `\s` de Python (`str.isspace`), que
/// incluye U+001C–U+001F a diferencia de `\s` del crate `regex`.
pub const PY_SPACE_CLASS: &str = r"[\t\n\x0B\x0C\r\x1C-\x1F \x{85}\x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}]";

static DATA: &[u8] = include_bytes!("../data/pyunicode.bin");

struct Tables {
    version: String,
    starts: Vec<u32>,
    flags: Vec<u16>,
    folds: HashMap<u32, Vec<char>>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut r = Reader { data: DATA, pos: 0 };
        assert_eq!(r.take(4), b"RKU1", "tabla Unicode no válida");
        let len = r.u8() as usize;
        let version = String::from_utf8(r.take(len).to_vec()).expect("versión Unicode");
        let n = r.u32() as usize;
        let (mut starts, mut flags) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for _ in 0..n {
            starts.push(r.u32());
            flags.push(r.u16());
        }
        let n = r.u32() as usize;
        let mut folds = HashMap::with_capacity(n);
        for _ in 0..n {
            let code = r.u32();
            let len = r.u8() as usize;
            let chars = (0..len)
                .map(|_| char::from_u32(r.u32()).expect("carácter"))
                .collect();
            folds.insert(code, chars);
        }
        Tables {
            version,
            starts,
            flags,
            folds,
        }
    })
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        s
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
}

/// Versión de Unicode de las tablas (la de `unicodedata` en Base).
pub fn unicode_version() -> &'static str {
    &tables().version
}

fn flags(c: char) -> u16 {
    let t = tables();
    let code = c as u32;
    let i = t.starts.partition_point(|&s| s <= code);
    t.flags[i - 1]
}

/// `str.isprintable()`
pub fn is_printable(c: char) -> bool {
    flags(c) & PRINTABLE != 0
}
/// `str.isalpha()`
pub fn is_alpha(c: char) -> bool {
    flags(c) & ALPHA != 0
}
/// `str.isdecimal()`
pub fn is_decimal(c: char) -> bool {
    flags(c) & DECIMAL != 0
}
/// `str.isspace()`
pub fn is_space(c: char) -> bool {
    flags(c) & SPACE != 0
}
/// `unicodedata.category(c).startswith("P")`
pub fn is_punct(c: char) -> bool {
    flags(c) & PUNCT != 0
}
/// `c.isalpha() and "LATIN" in unicodedata.name(c, "")`
pub fn is_latin_letter(c: char) -> bool {
    flags(c) & LATIN != 0
}
/// `str.isalnum()`
pub fn is_alnum(c: char) -> bool {
    flags(c) & ALNUM != 0
}
/// `str.islower()`
pub fn is_lower(c: char) -> bool {
    flags(c) & LOWER != 0
}
/// `str.isupper()`
pub fn is_upper(c: char) -> bool {
    flags(c) & UPPER != 0
}
/// `unicodedata.combining(c) != 0`
pub fn is_combining(c: char) -> bool {
    flags(c) & COMBINING != 0
}
/// `unicodedata.category(c) == "Cf"`
pub fn is_format(c: char) -> bool {
    flags(c) & FORMAT != 0
}
/// `len(text.splitlines())`
pub fn splitlines_count(text: &str) -> usize {
    let mut count = 0;
    let mut chars = text.chars().peekable();
    let mut open = false;
    while let Some(c) = chars.next() {
        open = true;
        if matches!(
            c,
            '\n' | '\x0B' | '\x0C' | '\x1C' | '\x1D' | '\x1E' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            count += 1;
            open = false;
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            count += 1;
            open = false;
        }
    }
    count + usize::from(open)
}
/// `repr(text)` de Python.
pub fn repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if (c as u32) < 0x7F || is_printable(c) => out.push(c),
            c if (c as u32) <= 0xFF => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) <= 0xFFFF => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push(quote);
    out
}
/// `"a" <= c.lower() <= "z"`
pub fn lower_in_a_z(c: char) -> bool {
    flags(c) & LOWER_AZ != 0
}

/// Caracteres de `unicodedata.normalize("NFKD", c).casefold()`.
pub fn nfkd_casefold(c: char, out: &mut Vec<char>) {
    match tables().folds.get(&(c as u32)) {
        Some(chars) => out.extend_from_slice(chars),
        None => out.push(c),
    }
}

static NORM: &[u8] = include_bytes!("../data/pynorm.bin");

struct Norm {
    nfkd: HashMap<u32, Vec<char>>,
    casefold: HashMap<u32, Vec<char>>,
}

fn norm() -> &'static Norm {
    static NORM_TABLES: OnceLock<Norm> = OnceLock::new();
    NORM_TABLES.get_or_init(|| {
        let mut r = Reader { data: NORM, pos: 0 };
        assert_eq!(r.take(4), b"RKN1", "tabla de normalización no válida");
        let mut section = || {
            let n = r.u32() as usize;
            let mut map = HashMap::with_capacity(n);
            for _ in 0..n {
                let code = r.u32();
                let len = r.u8() as usize;
                let chars = (0..len)
                    .map(|_| char::from_u32(r.u32()).expect("carácter"))
                    .collect();
                map.insert(code, chars);
            }
            map
        };
        let nfkd = section();
        let casefold = section();
        Norm { nfkd, casefold }
    })
}

/// Añade `unicodedata.normalize("NFKD", c)` (sin reordenar marcas combinantes).
pub fn nfkd_char(c: char, out: &mut Vec<char>) {
    let code = c as u32;
    if (0xAC00..=0xD7A3).contains(&code) {
        // Descomposición algorítmica de las sílabas Hangul.
        let index = code - 0xAC00;
        out.push(char::from_u32(0x1100 + index / 588).unwrap());
        out.push(char::from_u32(0x1161 + (index % 588) / 28).unwrap());
        if !index.is_multiple_of(28) {
            out.push(char::from_u32(0x11A7 + index % 28).unwrap());
        }
        return;
    }
    match norm().nfkd.get(&code) {
        Some(chars) => out.extend_from_slice(chars),
        None => out.push(c),
    }
}

/// `str.casefold()`
pub fn casefold(s: &str) -> String {
    let t = norm();
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match t.casefold.get(&(c as u32)) {
            Some(chars) => out.extend(chars.iter()),
            None => out.push(c),
        }
    }
    out
}

/// `\w` de `re` con patrones `str`: `str.isalnum()` o `_`.
pub fn is_word(c: char) -> bool {
    c == '_' || is_alnum(c)
}

/// Valor de un dígito decimal Unicode (`int()` lo acepta), o `None`.
pub fn decimal_value(c: char) -> Option<u32> {
    if c.is_ascii_digit() {
        return Some(c as u32 - '0' as u32);
    }
    if !is_decimal(c) {
        return None;
    }
    // Los dígitos `Nd` forman bloques consecutivos de 0 a 9.
    let t = tables();
    let code = c as u32;
    let i = t.starts.partition_point(|&s| s <= code) - 1;
    Some((code - t.starts[i]) % 10)
}

/// Carácter de palabra de `re` sin dígitos ni `_` (`[^\W\d_]`).
pub fn is_word_letter(c: char) -> bool {
    is_alnum(c) && !is_decimal(c) && c != '_'
}

/// `str.strip()`
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `str.split()` sin argumentos.
pub fn split(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_semantics() {
        assert_eq!(unicode_version(), "15.1.0");
        assert!(is_printable(' ') && !is_printable('\n') && !is_printable('\u{a0}'));
        assert!(is_space('\u{1c}') && is_space('\u{3000}') && !is_space('\u{200b}'));
        assert!(is_latin_letter('é') && !is_latin_letter('あ') && is_alpha('あ'));
        assert!(lower_in_a_z('İ') && !lower_in_a_z('1'));
        let mut out = Vec::new();
        nfkd_casefold('ß', &mut out);
        assert_eq!(out, vec!['s', 's']);
        assert_eq!(split(" a\tb\u{3000}c "), vec!["a", "b", "c"]);
        assert_eq!(casefold("Straße ΣΑΣ"), "strasse σασ");
        let mut out = Vec::new();
        for c in "ﬁé한".chars() {
            nfkd_char(c, &mut out);
        }
        assert_eq!(
            out.iter().collect::<String>(),
            "fie\u{301}\u{1112}\u{1161}\u{11ab}"
        );
        assert_eq!(decimal_value('７'), Some(7));
        assert_eq!(decimal_value('٣'), Some(3));
        assert!(is_word('_') && !is_word('-'));
    }
}
