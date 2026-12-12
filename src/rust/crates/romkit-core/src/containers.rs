//! Recorrido acotado de contenedores (`analysis.containers`): BND, ZIP, gzip y zlib.

use crate::zlib;
use std::io::Read;

pub const MAX_MEMBER: usize = 64 * 1024 * 1024;

/// Estado y límites de un recorrido.
pub struct Traversal {
    pub max_depth: usize,
    pub max_expanded: usize,
    pub max_nodes: usize,
    pub expanded: usize,
    pub nodes: usize,
    pub containers: usize,
    /// `(origen, mensaje)`, como mucho 200.
    pub warnings: Vec<(String, String)>,
}

impl Default for Traversal {
    fn default() -> Self {
        Self {
            max_depth: 8,
            max_expanded: 2 * 1024 * 1024 * 1024,
            max_nodes: 50000,
            expanded: 0,
            nodes: 0,
            containers: 0,
            warnings: Vec::new(),
        }
    }
}

impl Traversal {
    pub fn warn(&mut self, path: &str, message: impl Into<String>) {
        if self.warnings.len() < 200 {
            self.warnings.push((path.into(), message.into()));
        }
    }

    fn charge(&mut self, length: usize) -> Result<(), Fail> {
        if length > MAX_MEMBER
            || self.expanded + length > self.max_expanded
            || self.nodes >= self.max_nodes
        {
            return Err(Fail::Value(
                "Límite de expansión del contenedor alcanzado".into(),
            ));
        }
        self.expanded += length;
        self.nodes += 1;
        Ok(())
    }
}

/// Errores de `_children`, separados como las excepciones de Base.
#[derive(Debug)]
pub enum Fail {
    /// `zlib.error`
    Zlib(String),
    /// `ValueError`, `BadZipFile` y similares.
    Value(String),
}

/// `_name`: nombre virtual de procedencia (nunca una ruta del sistema de archivos).
pub fn virtual_name(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let last = normalized.rsplit('/').next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "entry".into()
    } else {
        cleaned
    }
}

fn zlib_header(head: &[u8]) -> bool {
    head.len() >= 2
        && head[0] & 15 == 8
        && head[0] >> 4 <= 7
        && u16::from_be_bytes([head[0], head[1]]).is_multiple_of(31)
}

/// `recognized_container`
pub fn recognized_container(data: &[u8]) -> bool {
    let head = &data[..data.len().min(16)];
    [&b"BND\0"[..], b"PK\x03\x04", b"PK\x05\x06", b"\x1f\x8b"]
        .iter()
        .any(|m| head.starts_with(m))
        || zlib_header(head)
}

fn u32le(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// `_children`: entrega cada hijo a `visit` en orden; un error puede llegar tras
/// haber entregado algunos (como el generador de Base).
pub fn children(
    data: &[u8],
    logical: &str,
    traversal: &mut Traversal,
    visit: &mut dyn FnMut(&mut Traversal, String, Vec<u8>),
) -> Result<(), Fail> {
    let head = &data[..data.len().min(16)];
    if head.starts_with(b"BND\0") {
        if data.len() < 32 {
            return Err(Fail::Value("Cabecera BND truncada".into()));
        }
        let (size, count) = (u32le(data, 12) as usize, u32le(data, 16) as usize);
        if size != data.len() || count > 20000 || 32 + count * 16 > size {
            return Err(Fail::Value("Tabla BND inválida".into()));
        }
        for index in 0..count {
            let at = 32 + index * 16;
            let (offset, length, name_offset) = (
                u32le(data, at + 4) as usize,
                u32le(data, at + 8) as usize,
                u32le(data, at + 12) as usize,
            );
            if offset < 32 + count * 16 || offset + length > size || name_offset >= size {
                return Err(Fail::Value("Entrada BND fuera de límites".into()));
            }
            let window = &data[name_offset..size.min(name_offset + 256)];
            let Some(end) = window.iter().position(|&b| b == 0) else {
                return Err(Fail::Value("Nombre BND sin terminador".into()));
            };
            let name = crate::codecs::decode_replace(crate::codecs::Codec::Cp932, &window[..end]);
            traversal.charge(length)?;
            visit(
                traversal,
                format!("{logical}!bnd/{index:05}-{}", virtual_name(&name)),
                data[offset..offset + length].to_vec(),
            );
        }
        Ok(())
    } else if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        if data.len() > MAX_MEMBER {
            return Err(Fail::Value(
                "ZIP demasiado grande para el lector en memoria".into(),
            ));
        }
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data))
            .map_err(|e| Fail::Value(e.to_string()))?;
        if archive.len() > 20000 {
            return Err(Fail::Value("ZIP con demasiadas entradas".into()));
        }
        for index in 0..archive.len() {
            let (name, size, directory, encrypted) = {
                let entry = archive
                    .by_index_raw(index)
                    .map_err(|e| Fail::Value(e.to_string()))?;
                (
                    entry.name().to_owned(),
                    entry.size(),
                    entry.is_dir(),
                    entry.encrypted(),
                )
            };
            if directory {
                continue;
            }
            if encrypted {
                traversal.warn(logical, "Entrada ZIP cifrada omitida");
                continue;
            }
            traversal.charge(usize::try_from(size).unwrap_or(usize::MAX))?;
            let mut raw = Vec::new();
            archive
                .by_index(index)
                .map_err(|e| Fail::Value(e.to_string()))?
                .take(MAX_MEMBER as u64 + 1)
                .read_to_end(&mut raw)
                .map_err(|e| Fail::Value(e.to_string()))?;
            if raw.len() as u64 != size {
                return Err(Fail::Value("Tamaño de entrada ZIP incorrecto".into()));
            }
            visit(
                traversal,
                format!("{logical}!zip/{index:05}-{}", virtual_name(&name)),
                raw,
            );
        }
        Ok(())
    } else if head.starts_with(b"\x1f\x8b") || zlib_header(head) {
        let wbits = if head.starts_with(b"\x1f\x8b") {
            31
        } else {
            15
        };
        let limit = MAX_MEMBER.min(traversal.max_expanded - traversal.expanded) + 1;
        let out = zlib::decompress(data, wbits, limit).map_err(Fail::Zlib)?;
        if !out.eof || out.unconsumed || out.unused.iter().any(|&b| b != 0) {
            return Err(Fail::Value(
                "Flujo comprimido inválido, múltiple o demasiado grande".into(),
            ));
        }
        traversal.charge(out.data.len())?;
        visit(traversal, format!("{logical}!decompressed"), out.data);
        Ok(())
    } else {
        Ok(())
    }
}

/// `walk_payloads`: entrega a `visit` cada carga útil que no es un contenedor.
/// `progress` recibe cada ruta lógica visitada.
pub fn walk_payloads(
    data: &[u8],
    logical: &str,
    traversal: &mut Traversal,
    depth: usize,
    progress: &mut dyn FnMut(&str),
    visit: &mut dyn FnMut(&mut Traversal, &str, &[u8]),
) {
    progress(logical);
    if !recognized_container(data) {
        visit(traversal, logical, data);
        return;
    }
    if depth >= traversal.max_depth {
        traversal.warn(logical, "Límite de profundidad del contenedor alcanzado");
        return;
    }
    traversal.containers += 1;
    let result = children(data, logical, traversal, &mut |t, name, raw| {
        walk_payloads(&raw, &name, t, depth + 1, progress, visit);
    });
    match result {
        Ok(()) => {}
        Err(Fail::Zlib(message)) => {
            if !data.starts_with(b"\x1f\x8b") {
                // Un prefijo de dos bytes parecido a zlib no basta para ser un contenedor.
                traversal.containers -= 1;
                visit(traversal, logical, data);
            } else {
                traversal.warn(logical, message);
            }
        }
        Err(Fail::Value(message)) => {
            traversal.warn(logical, message);
            if data.starts_with(b"BND\0") {
                // Incluso un BND no compatible puede contener GIM/PNG autodescriptivos.
                visit(traversal, logical, data);
            }
        }
    }
}
