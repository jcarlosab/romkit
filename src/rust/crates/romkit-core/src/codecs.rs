//! Códecs del escáner de texto con la decodificación estricta de Python.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Codec {
    Ascii,
    Utf8,
    Utf16Le,
    Utf16Be,
    ShiftJis,
    Cp932,
}

impl Codec {
    /// Orden por defecto de `ScannerConfig.encodings`.
    pub const ALL: [Codec; 6] = [
        Codec::Ascii,
        Codec::Utf8,
        Codec::Utf16Le,
        Codec::Utf16Be,
        Codec::ShiftJis,
        Codec::Cp932,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Codec::Ascii => "ascii",
            Codec::Utf8 => "utf-8",
            Codec::Utf16Le => "utf-16-le",
            Codec::Utf16Be => "utf-16-be",
            Codec::ShiftJis => "shift_jis",
            Codec::Cp932 => "cp932",
        }
    }

    pub fn from_name(name: &str) -> Option<Codec> {
        Codec::ALL.into_iter().find(|c| c.name() == name)
    }

    pub fn is_wide(self) -> bool {
        matches!(self, Codec::Utf16Le | Codec::Utf16Be)
    }

    /// `bytes.decode(codec, errors="strict")`.
    pub fn decode(self, raw: &[u8]) -> Option<String> {
        match self {
            Codec::Ascii => raw
                .is_ascii()
                .then(|| raw.iter().map(|&b| b as char).collect()),
            Codec::Utf8 => std::str::from_utf8(raw).ok().map(str::to_owned),
            Codec::Utf16Le | Codec::Utf16Be => {
                if !raw.len().is_multiple_of(2) {
                    return None;
                }
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| {
                        if self == Codec::Utf16Le {
                            u16::from_le_bytes(*c)
                        } else {
                            u16::from_be_bytes(*c)
                        }
                    })
                    .collect();
                String::from_utf16(&units).ok()
            }
            Codec::ShiftJis | Codec::Cp932 => {
                let table = sjis_table(self);
                let mut out = String::new();
                let mut i = 0;
                while i < raw.len() {
                    let width = if is_sjis_lead(raw[i]) { 2 } else { 1 };
                    match table.lookup(raw.get(i..i + width)?) {
                        Lookup::Char(c) => out.push(c),
                        _ => return None,
                    }
                    i += width;
                }
                Some(out)
            }
        }
    }
}

/// Primer byte de un carácter de dos bytes según el escáner de Base.
pub fn is_sjis_lead(b: u8) -> bool {
    (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b)
}

/// Resultado de decodificar una unidad Shift_JIS.
pub enum Lookup {
    Char(char),
    /// El códec rechaza los bytes (`UnicodeDecodeError`).
    Error,
    /// Decodifica, pero no a un único carácter.
    Multi,
}

pub struct SjisTable {
    single: Vec<u16>,
    double: Vec<u16>,
}

const INVALID: u16 = 0xFFFF;
const MULTI: u16 = 0xFFFE;

impl SjisTable {
    fn load(data: &[u8]) -> Self {
        assert_eq!(&data[..4], b"RKC1", "tabla de códec no válida");
        let values: Vec<u16> = data[4..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Self {
            single: values[..256].to_vec(),
            double: values[256..].to_vec(),
        }
    }

    fn lead_index(lead: u8) -> usize {
        if lead <= 0x9F {
            (lead - 0x81) as usize
        } else {
            (lead - 0xE0) as usize + 31
        }
    }

    pub fn lookup(&self, raw: &[u8]) -> Lookup {
        let value = match raw {
            [b] => self.single[*b as usize],
            [lead, trail] if is_sjis_lead(*lead) => {
                self.double[Self::lead_index(*lead) * 256 + *trail as usize]
            }
            _ => INVALID,
        };
        match value {
            INVALID => Lookup::Error,
            MULTI => Lookup::Multi,
            v => char::from_u32(v as u32).map_or(Lookup::Multi, Lookup::Char),
        }
    }
}

/// `raw.decode(codec, errors="replace")` para Shift_JIS/CP932: cada error sustituye
/// solo el primer byte por U+FFFD y el resto se vuelve a analizar.
pub fn decode_replace(codec: Codec, raw: &[u8]) -> String {
    let table = sjis_table(codec);
    let mut out = String::new();
    let mut i = 0;
    while i < raw.len() {
        let width = if is_sjis_lead(raw[i]) { 2 } else { 1 };
        match (i + width <= raw.len()).then(|| table.lookup(&raw[i..i + width])) {
            Some(Lookup::Char(c)) => {
                out.push(c);
                i += width;
            }
            _ => {
                out.push('\u{FFFD}');
                i += 1;
            }
        }
    }
    out
}

/// Resultado de `len(text.encode(encoding, errors="strict"))`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoded {
    Bytes(usize),
    /// `UnicodeEncodeError`
    Unencodable,
    /// `LookupError`: códec que Base no usa o desconocido.
    Unknown,
}

/// `encodings.normalize_encoding` seguido de los alias de los códecs admitidos.
fn canonical(encoding: &str) -> Option<&'static str> {
    let mut norm = String::new();
    let mut punct = false;
    for c in encoding.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '.' {
            if punct && !norm.is_empty() {
                norm.push('_');
            }
            if c.is_ascii() {
                norm.push(c);
            }
            punct = false;
        } else {
            punct = true;
        }
    }
    let norm = norm.replace('.', "_");
    Some(match norm.as_str() {
        "ascii" | "646" | "ansi_x3_4_1968" | "ansi_x3_4_1986" | "cp367" | "csascii" | "ibm367"
        | "iso646_us" | "iso_646_irv_1991" | "iso_ir_6" | "us" | "us_ascii" => "ascii",
        "utf_8" | "u8" | "utf" | "utf8" | "utf8_ucs2" | "utf8_ucs4" | "cp65001" => "utf_8",
        "utf_16_le" | "utf_16le" | "unicodelittleunmarked" => "utf_16_le",
        "utf_16_be" | "utf_16be" | "unicodebigunmarked" => "utf_16_be",
        "utf_16" | "u16" | "utf16" => "utf_16",
        "utf_32" | "u32" | "utf32" => "utf_32",
        "utf_32_le" | "utf_32le" => "utf_32_le",
        "utf_32_be" | "utf_32be" => "utf_32_be",
        "latin_1" | "8859" | "cp819" | "csisolatin1" | "ibm819" | "iso8859" | "iso8859_1"
        | "iso_8859_1" | "iso_8859_1_1987" | "iso_ir_100" | "l1" | "latin" | "latin1" => "latin_1",
        "shift_jis" | "csshiftjis" | "shiftjis" | "sjis" | "s_jis" => "shift_jis",
        "cp932" | "932" | "ms932" | "mskanji" | "ms_kanji" => "cp932",
        _ => return None,
    })
}

struct WidthTable {
    starts: Vec<u32>,
    widths: Vec<u8>,
}

impl WidthTable {
    fn load(data: &[u8]) -> Self {
        assert_eq!(&data[..4], b"RKE1", "tabla de codificación no válida");
        let count = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let (mut starts, mut widths) = (Vec::with_capacity(count), Vec::with_capacity(count));
        for record in data[8..].as_chunks::<5>().0.iter().take(count) {
            starts.push(u32::from_le_bytes([
                record[0], record[1], record[2], record[3],
            ]));
            widths.push(record[4]);
        }
        Self { starts, widths }
    }

    fn width(&self, c: char) -> u8 {
        self.widths[self.starts.partition_point(|&s| s <= c as u32) - 1]
    }
}

fn width_table(sjis: bool) -> &'static WidthTable {
    static SJIS: OnceLock<WidthTable> = OnceLock::new();
    static CP932: OnceLock<WidthTable> = OnceLock::new();
    if sjis {
        SJIS.get_or_init(|| WidthTable::load(include_bytes!("../data/shift_jis-encode.bin")))
    } else {
        CP932.get_or_init(|| WidthTable::load(include_bytes!("../data/cp932-encode.bin")))
    }
}

/// Bytes que ocupa `text` en `encoding`, como `len(text.encode(encoding))` en Base.
pub fn encoded_len(encoding: &str, text: &str) -> Encoded {
    let Some(name) = canonical(encoding) else {
        return Encoded::Unknown;
    };
    let fits = |limit: u32| text.chars().all(|c| (c as u32) < limit);
    let utf16 = || text.encode_utf16().count() * 2;
    let utf32 = || text.chars().count() * 4;
    let total = match name {
        "ascii" => fits(0x80).then_some(text.len()),
        "latin_1" => fits(0x100).then(|| text.chars().count()),
        "utf_8" => Some(text.len()),
        "utf_16_le" | "utf_16_be" => Some(utf16()),
        "utf_16" => Some(utf16() + 2),
        "utf_32_le" | "utf_32_be" => Some(utf32()),
        "utf_32" => Some(utf32() + 4),
        sjis => {
            let table = width_table(sjis == "shift_jis");
            text.chars()
                .try_fold(0usize, |total, c| match table.width(c) {
                    0 => None,
                    w => Some(total + w as usize),
                })
        }
    };
    total.map_or(Encoded::Unencodable, Encoded::Bytes)
}

pub fn sjis_table(codec: Codec) -> &'static SjisTable {
    static SJIS: OnceLock<SjisTable> = OnceLock::new();
    static CP932: OnceLock<SjisTable> = OnceLock::new();
    match codec {
        Codec::Cp932 => CP932.get_or_init(|| SjisTable::load(include_bytes!("../data/cp932.bin"))),
        _ => SJIS.get_or_init(|| SjisTable::load(include_bytes!("../data/shift_jis.bin"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_decoding_matches_python() {
        assert_eq!(Codec::ShiftJis.decode(&[0x82, 0xA0]).as_deref(), Some("あ"));
        assert_eq!(Codec::ShiftJis.decode(&[0x5C]).as_deref(), Some("\\"));
        assert_eq!(Codec::ShiftJis.decode(&[0x80]), None);
        assert_eq!(Codec::Cp932.decode(&[0x80]).as_deref(), Some("\u{80}"));
        assert_eq!(Codec::ShiftJis.decode(&[0x82]), None);
        assert_eq!(Codec::Utf16Le.decode(&[0x00, 0xD8]), None);
        assert_eq!(Codec::Utf8.decode(&[0xED, 0xA0, 0x80]), None);
    }

    #[test]
    fn replace_decoding_matches_python() {
        // `bytes.decode(codec, "replace")` en Python 3.13.
        let cases: [(&[u8], &str, &str); 9] = [
            (b"\x81 AB", "\u{FFFD} AB", "\u{FFFD} AB"),
            (b"\x85@AB", "\u{FFFD}@AB", "\u{FFFD}@AB"),
            (b"\x81", "\u{FFFD}", "\u{FFFD}"),
            (b"\xa0X", "\u{F8F0}X", "\u{FFFD}X"),
            (b"\x80X", "\u{80}X", "\u{FFFD}X"),
            (b"\xfd\xfeX", "\u{F8F1}\u{F8F2}X", "\u{FFFD}\u{FFFD}X"),
            (b"\x81\x7fX", "\u{FFFD}\x7fX", "\u{FFFD}\x7fX"),
            (b"\xeb@X", "\u{FFFD}@X", "\u{FFFD}@X"),
            (b"\xf0@X", "\u{E000}X", "\u{FFFD}@X"),
        ];
        for (raw, cp932, shift_jis) in cases {
            assert_eq!(decode_replace(Codec::Cp932, raw), cp932, "{raw:?}");
            assert_eq!(decode_replace(Codec::ShiftJis, raw), shift_jis, "{raw:?}");
        }
    }
}
