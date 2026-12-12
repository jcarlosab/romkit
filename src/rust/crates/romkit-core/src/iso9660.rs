//! Lector ISO9660 con las rutas lógicas de Base.
//!
//! Sustituye a pycdlib: recorre el directorio primario, normaliza nombres con las mismas
//! reglas (`normalize_iso_path`) y nunca escribe en la imagen abierta. Limita entradas,
//! profundidad y tamaño de directorios, y comprueba que cada extent cae dentro del archivo.
//! `patch_copy` escribe siempre una ISO nueva y deja intacta la original.

use crate::error::{Error, Result};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SECTOR: u64 = 2048;
const MAX_ENTRIES: usize = 500_000;
const MAX_DEPTH: usize = 64;
const MAX_DIRECTORY_BYTES: u64 = 64 * 1024 * 1024;
const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

/// `normalize_iso_path`: ruta relativa POSIX sin versión `;1` ni nombres peligrosos.
pub fn normalize_iso_path(raw: &str) -> Result<String> {
    let unsafe_name = || Error::platform(format!("Nombre ISO no seguro: {raw:?}"));
    if raw.contains('\\') || raw.contains(':') || raw.contains('\0') {
        return Err(unsafe_name());
    }
    let mut result = Vec::new();
    for part in raw.trim_start_matches('/').split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(Error::platform(format!("Ruta ISO no segura: {raw:?}")));
        }
        let mut name = part;
        if let Some(i) = name.rfind(';') {
            let version = &name[i + 1..];
            if !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit()) {
                name = &name[..i];
            }
        }
        let name = name.trim_end_matches('.');
        if name.is_empty() || name.ends_with(' ') || name.chars().any(|c| "<>\"|?*".contains(c)) {
            return Err(unsafe_name());
        }
        let stem = name.split('.').next().unwrap_or("").to_uppercase();
        let numbered = (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9');
        if RESERVED.contains(&stem.as_str()) || numbered {
            return Err(Error::platform(format!("Nombre reservado: {raw:?}")));
        }
        result.push(name);
    }
    Ok(result.join("/"))
}

#[derive(Clone, Debug)]
pub struct IsoEntry {
    pub logical_path: String,
    pub iso_path: String,
    pub size_bytes: u64,
    pub is_directory: bool,
    extents: Vec<(u64, u64)>,
}

pub struct IsoImage {
    path: PathBuf,
    file: File,
    file_size: u64,
    block_size: u64,
    root: (u64, u64),
}

struct Record {
    name: Vec<u8>,
    lba: u64,
    length: u64,
    directory: bool,
    multi_extent: bool,
}

fn parse_record(rec: &[u8]) -> Result<Record> {
    if rec.len() < 34 {
        return Err(Error::platform("Estructura ISO9660 inválida"));
    }
    let name_len = rec[32] as usize;
    if 33 + name_len > rec.len() {
        return Err(Error::platform("Estructura ISO9660 inválida"));
    }
    Ok(Record {
        name: rec[33..33 + name_len].to_vec(),
        lba: u32::from_le_bytes(rec[2..6].try_into().unwrap()) as u64,
        length: u32::from_le_bytes(rec[10..14].try_into().unwrap()) as u64,
        directory: rec[25] & 0x02 != 0,
        multi_extent: rec[25] & 0x80 != 0,
    })
}

impl IsoImage {
    pub fn open(path: &Path) -> Result<Self> {
        let path = std::fs::canonicalize(path)?;
        let unreadable = || {
            Error::platform(format!(
                "No se puede leer la imagen ISO9660: {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ))
        };
        let mut file = File::open(&path)?;
        let file_size = file.metadata()?.len();
        let mut descriptor = [0u8; SECTOR as usize];
        for sector in 16..48u64 {
            file.seek(SeekFrom::Start(sector * SECTOR))
                .map_err(|_| unreadable())?;
            file.read_exact(&mut descriptor).map_err(|_| unreadable())?;
            if &descriptor[1..6] != b"CD001" {
                return Err(unreadable());
            }
            match descriptor[0] {
                1 => {
                    let block_size = u16::from_le_bytes([descriptor[128], descriptor[129]]) as u64;
                    if !matches!(block_size, 512 | 1024 | 2048) {
                        return Err(unreadable());
                    }
                    let root = parse_record(&descriptor[156..190]).map_err(|_| unreadable())?;
                    let image = Self {
                        path: path.clone(),
                        file,
                        file_size,
                        block_size,
                        root: (root.lba, root.length),
                    };
                    image
                        .check_extent(root.lba, root.length)
                        .map_err(|_| unreadable())?;
                    return Ok(image);
                }
                255 => break,
                _ => {}
            }
        }
        Err(unreadable())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn check_extent(&self, lba: u64, length: u64) -> Result<()> {
        let start = lba
            .checked_mul(self.block_size)
            .ok_or_else(|| Error::platform("Extent fuera de la imagen"))?;
        if start
            .checked_add(length)
            .is_none_or(|end| end > self.file_size)
        {
            return Err(Error::platform("El archivo sale de la imagen ISO"));
        }
        Ok(())
    }

    fn read_extent(&self, lba: u64, length: u64) -> Result<Vec<u8>> {
        self.check_extent(lba, length)?;
        let mut file = &self.file;
        file.seek(SeekFrom::Start(lba * self.block_size))?;
        let mut data = vec![0u8; length as usize];
        file.read_exact(&mut data)?;
        Ok(data)
    }

    /// Entradas ordenadas por ruta lógica, como `Iso9660Reader.walk`.
    pub fn walk(&self) -> Result<Vec<IsoEntry>> {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        let mut visited = HashSet::new();
        let mut stack = vec![(String::from("/"), self.root, 0usize)];
        while let Some((parent, (lba, length), depth)) = stack.pop() {
            if depth > MAX_DEPTH || length > MAX_DIRECTORY_BYTES || !visited.insert(lba) {
                return Err(Error::platform("Estructura ISO9660 inválida"));
            }
            let data = self.read_extent(lba, length)?;
            let mut pos = 0usize;
            let mut pending: Option<IsoEntry> = None;
            while pos < data.len() {
                let len = data[pos] as usize;
                if len == 0 {
                    pos = (pos / SECTOR as usize + 1) * SECTOR as usize;
                    continue;
                }
                let sector_end = (pos / SECTOR as usize + 1) * SECTOR as usize;
                if pos + len > data.len().min(sector_end) {
                    return Err(Error::platform("Estructura ISO9660 inválida"));
                }
                let record = parse_record(&data[pos..pos + len])?;
                pos += len;
                if record.name == [0] || record.name == [1] {
                    continue;
                }
                let name = String::from_utf8(record.name)
                    .map_err(|_| Error::platform("Nombre ISO no seguro"))?;
                let raw = format!("{}/{}", parent.trim_end_matches('/'), name);
                self.check_extent(record.lba, record.length)?;
                if let Some(entry) = pending
                    .as_mut()
                    .filter(|e| e.iso_path == raw && !record.directory)
                {
                    entry.extents.push((record.lba, record.length));
                    entry.size_bytes += record.length;
                } else {
                    if let Some(done) = pending.take() {
                        entries.push(done);
                    }
                    let logical = normalize_iso_path(&raw)?;
                    if !seen.insert(logical.to_lowercase()) {
                        return Err(Error::platform(format!(
                            "Rutas ISO duplicadas tras normalizar: {logical}"
                        )));
                    }
                    if record.directory {
                        stack.push((raw.clone(), (record.lba, record.length), depth + 1));
                    }
                    pending = Some(IsoEntry {
                        logical_path: logical,
                        iso_path: raw,
                        size_bytes: if record.directory { 0 } else { record.length },
                        is_directory: record.directory,
                        extents: if record.directory {
                            Vec::new()
                        } else {
                            vec![(record.lba, record.length)]
                        },
                    });
                }
                if !record.multi_extent {
                    if let Some(done) = pending.take() {
                        entries.push(done);
                    }
                }
                if entries.len() > MAX_ENTRIES {
                    return Err(Error::platform("La imagen ISO tiene demasiadas entradas"));
                }
            }
            if let Some(done) = pending.take() {
                entries.push(done);
            }
        }
        entries.sort_by(|a, b| a.logical_path.cmp(&b.logical_path));
        Ok(entries)
    }

    /// Lee un archivo por bloques de 1 MiB.
    pub fn read_chunks(
        &self,
        entry: &IsoEntry,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        if entry.is_directory {
            return Err(Error::platform("El recurso ISO no es un archivo abierto"));
        }
        let mut file = &self.file;
        let mut buffer = vec![0u8; 1024 * 1024];
        for &(lba, length) in &entry.extents {
            self.check_extent(lba, length)?;
            file.seek(SeekFrom::Start(lba * self.block_size))?;
            let mut left = length;
            while left > 0 {
                let n = left.min(buffer.len() as u64) as usize;
                file.read_exact(&mut buffer[..n])?;
                sink(&buffer[..n])?;
                left -= n as u64;
            }
        }
        Ok(())
    }

    fn destination_path(&self, destination: &Path, entry: &IsoEntry) -> Result<PathBuf> {
        let logical = normalize_iso_path(&entry.logical_path)?;
        Ok(destination.join(logical.replace('/', std::path::MAIN_SEPARATOR_STR)))
    }

    /// Desplazamiento en bytes del único extent de un archivo (`None` si tiene varios).
    pub fn single_extent_offset(&self, entry: &IsoEntry) -> Option<u64> {
        match entry.extents.as_slice() {
            [(lba, _)] => Some(lba * self.block_size),
            _ => None,
        }
    }

    /// Contenido completo de un archivo, con un límite de memoria.
    pub fn read_file(&self, entry: &IsoEntry, limit: u64) -> Result<Vec<u8>> {
        if entry.size_bytes > limit {
            return Err(Error::platform(format!(
                "El recurso supera el límite de {} MiB: {}",
                limit >> 20,
                entry.logical_path
            )));
        }
        let mut data = Vec::with_capacity(entry.size_bytes as usize);
        self.read_chunks(entry, |block| {
            data.extend_from_slice(block);
            Ok(())
        })?;
        Ok(data)
    }

    /// `extract_all`: valida todos los nombres antes de escribir y nunca sobrescribe.
    pub fn extract_all(&self, destination: &Path) -> Result<()> {
        self.extract_all_with(destination, &mut crate::no_progress)
    }

    /// `extract_all` informando de cada entrada; un error de `progress` la detiene.
    pub fn extract_all_with(&self, destination: &Path, progress: crate::Progress) -> Result<()> {
        let entries = self.walk()?;
        let total = entries.len() as u64;
        std::fs::create_dir_all(destination)?;
        let destination = std::fs::canonicalize(destination)?;
        for entry in &entries {
            let target = self.destination_path(&destination, entry)?;
            if !entry.is_directory && target.exists() {
                return Err(Error::platform(format!(
                    "El archivo destino ya existe: {}",
                    entry.logical_path
                )));
            }
        }
        for (index, entry) in entries.iter().enumerate() {
            progress(index as u64, total, &entry.logical_path)?;
            let target = self.destination_path(&destination, entry)?;
            if entry.is_directory {
                std::fs::create_dir_all(&target)?;
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if !std::fs::canonicalize(target.parent().unwrap_or(&destination))?
                .starts_with(&destination)
            {
                return Err(Error::platform(
                    "El destino de extracción sale del directorio permitido",
                ));
            }
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            let written = self.read_chunks(entry, |block| Ok(output.write_all(block)?));
            let complete = written.is_ok()
                && output.metadata().map(|m| m.len()).ok() == Some(entry.size_bytes);
            drop(output);
            if !complete {
                let _ = std::fs::remove_file(&target);
                written?;
                return Err(Error::platform(format!(
                    "Extracción incompleta: {}",
                    entry.logical_path
                )));
            }
        }
        progress(total, total, "Extracción terminada")?;
        Ok(())
    }
}

/// `Iso9660Reader.patch_copy`: copia la ISO a un archivo nuevo sustituyendo archivos
/// del mismo tamaño en su único extent, sin reordenar la imagen; verifica la copia con
/// el lector y la publica sin sobrescribir nada.
pub fn patch_copy(
    source: &Path,
    destination: &Path,
    replacements: &std::collections::BTreeMap<String, Vec<u8>>,
    expected_sha256: Option<&str>,
    progress: crate::Progress,
) -> Result<PathBuf> {
    let source = std::fs::canonicalize(source)?;
    let destination = std::path::absolute(destination)?;
    let taken =
        || Error::platform("Elige un archivo ISO nuevo; no se sobrescriben imágenes existentes");
    if destination.exists() || destination.is_symlink() {
        return Err(taken());
    }
    let total = std::fs::metadata(&source)?.len();
    let mut regions = Vec::new();
    {
        let image = IsoImage::open(&source)?;
        let entries: std::collections::HashMap<String, IsoEntry> = image
            .walk()?
            .into_iter()
            .filter(|e| !e.is_directory)
            .map(|e| (e.logical_path.clone(), e))
            .collect();
        for (logical, data) in replacements {
            let entry = entries
                .get(logical)
                .ok_or_else(|| Error::platform(format!("Archivo ausente en la ISO: {logical}")))?;
            let offset = image
                .single_extent_offset(entry)
                .filter(|_| data.len() as u64 == entry.size_bytes)
                .ok_or_else(|| {
                    Error::platform(format!(
                        "La sustitución debe conservar el tamaño y un único extent: {logical}"
                    ))
                })?;
            if offset + entry.size_bytes > total {
                return Err(Error::platform("El archivo sale de la imagen ISO"));
            }
            regions.push((offset, offset + entry.size_bytes, logical.as_str()));
        }
    }
    regions.sort();
    if regions.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(Error::platform("Los archivos de la ISO se solapan"));
    }
    let parent = destination.parent().ok_or_else(taken)?;
    std::fs::create_dir_all(parent)?;
    let temporary = (0..100u32)
        .find_map(|attempt| {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos();
            let path = parent.join(format!(
                ".romkit-{:08x}{attempt:02x}.iso",
                nanos ^ std::process::id()
            ));
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .ok()
                .map(|file| (path, file))
        })
        .ok_or_else(|| Error::platform("No se pudo crear un archivo temporal"))?;
    let (temporary, mut output) = temporary;
    let result = (|| -> Result<()> {
        let mut original = File::open(&source)?;
        let mut hasher = sha2::Sha256::default();
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut completed = 0u64;
        loop {
            let n = original.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            progress(completed, total, "Copiando imagen original")?;
            output.write_all(&buffer[..n])?;
            sha2::Digest::update(&mut hasher, &buffer[..n]);
            completed += n as u64;
        }
        if expected_sha256
            .is_some_and(|expected| crate::hex(&sha2::Digest::finalize(hasher)) != expected)
        {
            return Err(Error::platform(
                "La imagen cambió mientras se copiaba; no se ha generado la ISO",
            ));
        }
        for (offset, _, logical) in &regions {
            output.seek(SeekFrom::Start(*offset))?;
            progress(*offset, total, "Insertando archivos reconstruidos")?;
            output.write_all(&replacements[*logical])?;
        }
        output.flush()?;
        output.sync_all()?;
        progress(total, total, "Verificando imagen nueva")?;
        let image = IsoImage::open(&temporary)?;
        let entries: std::collections::HashMap<String, IsoEntry> = image
            .walk()?
            .into_iter()
            .filter(|e| !e.is_directory)
            .map(|e| (e.logical_path.clone(), e))
            .collect();
        for (logical, expected) in replacements {
            let entry = entries.get(logical).ok_or_else(|| {
                Error::platform("La verificación de la ISO reconstruida ha fallado")
            })?;
            let mut at = 0usize;
            image.read_chunks(entry, |block| {
                progress(total, total, "Verificando archivos insertados")?;
                if expected.get(at..at + block.len()) != Some(block) {
                    return Err(Error::platform(
                        "La verificación de la ISO reconstruida ha fallado",
                    ));
                }
                at += block.len();
                Ok(())
            })?;
            if at != expected.len() {
                return Err(Error::platform(
                    "La verificación de la ISO reconstruida ha fallado",
                ));
            }
        }
        drop(image);
        // Publicación exclusiva: nunca se sobrescribe una salida existente.
        std::fs::hard_link(&temporary, &destination).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                taken()
            } else {
                e.into()
            }
        })
    })();
    drop(output);
    let _ = std::fs::remove_file(&temporary);
    result.map(|()| destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_names_are_rejected() {
        for path in [
            "../evil",
            "/DIR/../evil",
            "C:/evil",
            "DIR\\evil",
            "/NUL.TXT;1",
            "/a//b",
            "/COM1",
        ] {
            assert!(normalize_iso_path(path).is_err(), "{path}");
        }
        assert_eq!(
            normalize_iso_path("/PSP_GAME/PARAM.SFO;1").unwrap(),
            "PSP_GAME/PARAM.SFO"
        );
        assert_eq!(normalize_iso_path("/DATA.;1").unwrap(), "DATA");
        assert_eq!(normalize_iso_path("/COM10").unwrap(), "COM10");
    }
}
