//! Núcleo de ROMKit en Rust.
//!
//! Puerto de `romkit_core` (Python) validado contra la referencia de paridad de
//! `tests/parity`. Cada módulo replica el comportamiento observable de Base: mismos
//! IDs, mismos JSONL y TOML byte a byte, mismos candidatos de texto.

pub mod characters;
pub mod codecs;
pub mod containers;
pub mod delta;
pub mod error;
pub mod gim;
pub mod image;
pub mod images;
pub mod inventory;
pub mod iso9660;
pub mod json;
pub mod model;
pub mod project;
pub mod psp;
pub mod pyunicode;
pub mod rebuild;
pub mod selection;
pub mod session;
pub mod studio;
pub mod suggestions;
pub mod text;
pub mod validation;
pub mod workspace;
pub mod zlib;

pub use error::{Error, ErrorKind, Result};

/// Progreso de una operación larga: `(completado, total, mensaje)`. Devolver un error
/// (normalmente [`Error::cancelled`]) cancela la operación, que limpia sus temporales
/// y no publica nada, como `TaskCancelled` en Base.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64, &str) -> Result<()>;

/// Progreso que no informa ni cancela.
pub fn no_progress(_: u64, _: u64, _: &str) -> Result<()> {
    Ok(())
}

use sha2::{Digest, Sha256};

/// SHA-256 en hexadecimal minúsculo.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

/// SHA-256 de un archivo leído por bloques.
pub fn sha256_file(path: &std::path::Path) -> Result<(String, u64)> {
    sha256_file_with(path, "", &mut no_progress)
}

/// SHA-256 de un archivo informando del avance con `message` por cada MiB.
pub fn sha256_file_with(
    path: &std::path::Path,
    message: &str,
    progress: Progress,
) -> Result<(String, u64)> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let total = file.metadata()?.len();
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        size += n as u64;
        if !message.is_empty() {
            progress(size, total, message)?;
        }
    }
    Ok((hex(&hasher.finalize()), size))
}

/// `PurePath.suffix` de Python 3.13 (sin pasar a minúsculas).
pub fn py_suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}
