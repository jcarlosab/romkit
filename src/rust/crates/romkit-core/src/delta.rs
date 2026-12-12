//! Parches BPS1 lineales (SourceRead/TargetRead) en streaming (`project.delta`).
//!
//! Especificación BPS de dominio público (byuu, conservada en Flips/bps_spec.md). La
//! verificación reconstruye la imagen destino por bloques y la compara byte a byte
//! antes de publicar el parche con un nombre nuevo.

use crate::error::{Error, Result};
use crate::zlib::crc32;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const BLOCK: usize = 65536;

fn invalid(message: &str) -> Error {
    Error::validation(message)
}

/// Número de longitud variable BPS.
pub fn number(mut value: u64) -> Vec<u8> {
    let mut data = Vec::new();
    loop {
        let digit = (value & 127) as u8;
        value >>= 7;
        if value == 0 {
            data.push(digit | 128);
            return data;
        }
        data.push(digit);
        value -= 1;
    }
}

fn read_number(stream: &mut impl Read) -> Result<u64> {
    let (mut value, mut shift) = (0u64, 1u64);
    for _ in 0..10 {
        let mut raw = [0u8];
        if stream.read(&mut raw)? == 0 {
            return Err(invalid("Parche BPS truncado"));
        }
        value = value.saturating_add((raw[0] & 127) as u64 * shift);
        if raw[0] & 128 != 0 {
            return Ok(value);
        }
        shift <<= 7;
        value = value.saturating_add(shift);
    }
    Err(invalid("Número BPS fuera de límites"))
}

/// Lee hasta `buf.len()` bytes (menos solo al final del archivo).
fn read_full(stream: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = stream.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

/// `verify_bps`: el parche reconstruye exactamente `target` a partir de `source`.
pub fn verify_bps(
    patch: &Path,
    source: &Path,
    target: &Path,
    progress: crate::Progress,
) -> Result<()> {
    let size = std::fs::metadata(patch)?.len();
    if size < 19 {
        return Err(invalid("Parche BPS truncado"));
    }
    let mut stream = BufReader::new(File::open(patch)?);
    let mut crc = 0u32;
    let mut remaining = size - 4;
    let mut block = vec![0u8; BLOCK];
    while remaining > 0 {
        let n = read_full(
            &mut stream,
            &mut block[..remaining.min(BLOCK as u64) as usize],
        )?;
        if n == 0 {
            return Err(invalid("Parche BPS truncado durante la verificación"));
        }
        crc = crc32(&block[..n], crc);
        remaining -= n as u64;
    }
    let mut footer = [0u8; 4];
    if read_full(&mut stream, &mut footer)? != 4 || footer != crc.to_le_bytes() {
        return Err(invalid("CRC del parche BPS incorrecto"));
    }
    let (source_size, target_size) = (
        std::fs::metadata(source)?.len(),
        std::fs::metadata(target)?.len(),
    );
    let mut stream = BufReader::new(File::open(patch)?);
    let mut original = File::open(source)?;
    let mut expected = BufReader::new(File::open(target)?);
    let mut magic = [0u8; 4];
    read_full(&mut stream, &mut magic)?;
    if &magic != b"BPS1"
        || read_number(&mut stream)? != source_size
        || read_number(&mut stream)? != target_size
    {
        return Err(invalid("El parche BPS no corresponde a los archivos"));
    }
    let metadata = read_number(&mut stream)?;
    let mut position = stream.stream_position()?;
    if metadata > (size - position).saturating_sub(12) {
        return Err(invalid("Metadata BPS fuera de límites"));
    }
    stream.seek_relative(metadata as i64)?;
    position += metadata;
    let mut source_crc = 0u32;
    loop {
        let n = read_full(&mut original, &mut block)?;
        if n == 0 {
            break;
        }
        source_crc = crc32(&block[..n], source_crc);
    }
    let (mut offset, mut target_crc) = (0u64, 0u32);
    let mut other = vec![0u8; BLOCK];
    while position < size - 12 {
        let before = stream.stream_position()?;
        let command = read_number(&mut stream)?;
        position += stream.stream_position()? - before;
        let (mode, mut remaining) = (command & 3, (command >> 2) + 1);
        if mode > 1 || offset + remaining > target_size {
            return Err(invalid("Acción BPS no válida para la verificación lineal"));
        }
        original.seek(SeekFrom::Start(offset))?;
        if mode == 0 && offset + remaining > source_size {
            return Err(invalid("Lectura BPS fuera del original"));
        }
        while remaining > 0 {
            let count = remaining.min(BLOCK as u64) as usize;
            if mode == 1 && position + count as u64 > size - 12 {
                return Err(invalid("Datos BPS truncados"));
            }
            let read = if mode == 0 {
                read_full(&mut original, &mut block[..count])?
            } else {
                let n = read_full(&mut stream, &mut block[..count])?;
                position += n as u64;
                n
            };
            if read != count
                || read_full(&mut expected, &mut other[..count])? != count
                || other[..count] != block[..count]
            {
                return Err(invalid(
                    "El parche BPS no reconstruye exactamente la imagen traducida",
                ));
            }
            target_crc = crc32(&block[..count], target_crc);
            remaining -= count as u64;
            offset += count as u64;
            progress(offset, target_size, "Verificando parche BPS")?;
        }
    }
    let mut footer = [0u8; 12];
    let complete = read_full(&mut stream, &mut footer)? == 12;
    let crcs = (
        u32::from_le_bytes(footer[0..4].try_into().unwrap()),
        u32::from_le_bytes(footer[4..8].try_into().unwrap()),
    );
    if offset != target_size || !complete || crcs != (source_crc, target_crc) {
        return Err(invalid("CRC o tamaño de los archivos BPS incorrecto"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaResult {
    pub path: PathBuf,
    pub size: u64,
    pub source_sha256: String,
    pub target_sha256: String,
}

/// `create_bps`: crea el parche en un temporal del destino, lo verifica y lo publica
/// sin sobrescribir nada.
pub fn create_bps(
    source: &Path,
    target: &Path,
    destination: &Path,
    expected_source_sha256: Option<&str>,
    progress: crate::Progress,
) -> Result<DeltaResult> {
    let (source, target) = (
        std::fs::canonicalize(source)?,
        std::fs::canonicalize(target)?,
    );
    let destination = std::path::absolute(destination)?;
    let clash = || invalid("Selecciona dos imágenes distintas y un nombre nuevo para el parche");
    if source == target || destination.exists() || destination.is_symlink() {
        return Err(clash());
    }
    let parent = destination.parent().ok_or_else(clash)?.to_path_buf();
    std::fs::create_dir_all(&parent)?;
    let temporary = tempfile_in(&parent, ".romkit-bps-")?;
    let result = (|| {
        let patch = temporary.join("patch.bps");
        let (source_sha, target_sha) =
            write_patch(&source, &target, &patch, expected_source_sha256, progress)?;
        verify_bps(&patch, &source, &target, progress)?;
        std::fs::hard_link(&patch, &destination).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                clash()
            } else {
                e.into()
            }
        })?;
        Ok(DeltaResult {
            size: std::fs::metadata(&destination)?.len(),
            path: destination.clone(),
            source_sha256: source_sha,
            target_sha256: target_sha,
        })
    })();
    let _ = std::fs::remove_dir_all(&temporary);
    result
}

/// Carpeta temporal nueva dentro de `parent` (nunca reutiliza una existente).
pub(crate) fn tempfile_in(parent: &Path, prefix: &str) -> Result<PathBuf> {
    for attempt in 0..100u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        let path = parent.join(format!(
            "{prefix}{:08x}{attempt:02x}",
            nanos ^ std::process::id()
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::validation("No se pudo crear una carpeta temporal"))
}

fn write_patch(
    source: &Path,
    target: &Path,
    patch: &Path,
    expected_source_sha256: Option<&str>,
    progress: crate::Progress,
) -> Result<(String, String)> {
    let (source_size, target_size) = (
        std::fs::metadata(source)?.len(),
        std::fs::metadata(target)?.len(),
    );
    let mut original = BufReader::new(File::open(source)?);
    let mut modified = BufReader::new(File::open(target)?);
    let file = File::create_new(patch)?;
    let mut output = BufWriter::new(&file);
    let (mut source_hash, mut target_hash) = (Sha256::new(), Sha256::new());
    let (mut crc, mut source_crc, mut target_crc, mut offset, mut pending) =
        (0u32, 0u32, 0u32, 0u64, 0u64);
    let mut write = |output: &mut BufWriter<&File>, data: &[u8]| -> Result<()> {
        output.write_all(data)?;
        crc = crc32(data, crc);
        Ok(())
    };
    let mut header = b"BPS1".to_vec();
    header.extend(number(source_size));
    header.extend(number(target_size));
    header.extend(number(0));
    write(&mut output, &header)?;
    let (mut block, mut before) = (vec![0u8; BLOCK], vec![0u8; BLOCK]);
    loop {
        let n = read_full(&mut modified, &mut block)?;
        if n == 0 {
            break;
        }
        let m = read_full(&mut original, &mut before[..n])?;
        let (block, before) = (&block[..n], &before[..m]);
        source_hash.update(before);
        target_hash.update(block);
        source_crc = crc32(before, source_crc);
        target_crc = crc32(block, target_crc);
        let matches = |i: usize| i < before.len() && before[i] == block[i];
        let mut pos = 0;
        while pos < n {
            let same = matches(pos);
            let mut end = pos + 1;
            if before == block {
                end = n;
            } else {
                while end < n && matches(end) == same {
                    end += 1;
                }
            }
            if same {
                pending += (end - pos) as u64;
            } else {
                if pending > 0 {
                    write(&mut output, &number((pending - 1) << 2))?;
                    pending = 0;
                }
                write(&mut output, &number((((end - pos - 1) as u64) << 2) | 1))?;
                write(&mut output, &block[pos..end])?;
            }
            pos = end;
        }
        offset += n as u64;
        progress(offset, target_size, "Creando parche BPS")?;
    }
    loop {
        let n = read_full(&mut original, &mut block)?;
        if n == 0 {
            break;
        }
        source_hash.update(&block[..n]);
        source_crc = crc32(&block[..n], source_crc);
    }
    if pending > 0 {
        write(&mut output, &number((pending - 1) << 2))?;
    }
    let source_sha = crate::hex(&source_hash.finalize());
    if expected_source_sha256.is_some_and(|expected| !expected.is_empty() && expected != source_sha)
    {
        return Err(invalid(
            "La imagen original no corresponde a la ISO abierta",
        ));
    }
    let mut crcs = source_crc.to_le_bytes().to_vec();
    crcs.extend(target_crc.to_le_bytes());
    write(&mut output, &crcs)?;
    output.write_all(&crc.to_le_bytes())?;
    output.flush()?;
    drop(output);
    file.sync_all()?;
    Ok((source_sha, crate::hex(&target_hash.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_round_trip() {
        for value in [
            0u64,
            1,
            127,
            128,
            129,
            16511,
            16512,
            1 << 40,
            u32::MAX as u64 * 7,
        ] {
            assert_eq!(read_number(&mut &number(value)[..]).unwrap(), value);
        }
        assert!(read_number(&mut &[0u8; 3][..]).is_err());
        assert!(read_number(&mut &[0u8; 11][..]).is_err());
    }
}
