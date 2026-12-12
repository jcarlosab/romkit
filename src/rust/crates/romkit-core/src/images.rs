//! Exportación de imágenes (`analysis.images`): PNG incrustados verificados, archivos
//! JPEG/GIF/BMP/WebP completos y texturas GIM convertidas a PNG, con un manifiesto
//! (`imagenes.json`) que permite reinsertarlas después.

use crate::containers::{walk_payloads, Traversal};
use crate::error::{Error, Result};
use crate::gim::{decode_gim, gim_end, MAGIC as GIM_MAGIC};
use crate::json::{dumps_indent, Ordered};
use crate::ordered;
use crate::workspace::Workspace;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
pub const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_FILES: usize = 20000;

fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= data.len() {
        return None;
    }
    memchr_find(&data[from..], needle).map(|i| i + from)
}

fn memchr_find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let first = needle[0];
    let mut start = 0;
    while let Some(i) = hay[start..].iter().position(|&b| b == first) {
        let at = start + i;
        if hay[at..].starts_with(needle) {
            return Some(at);
        }
        start = at + 1;
    }
    None
}

fn u32be(data: &[u8], at: usize) -> usize {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize
}

/// `png_end`: final de un PNG estructuralmente válido (CRC de cada bloque incluido).
pub fn png_end(data: &[u8], start: usize) -> Option<usize> {
    let (mut offset, mut first, mut has_image_data) = (start + 8, true, false);
    let limit = data.len().min(start + MAX_IMAGE_BYTES);
    while offset + 12 <= limit {
        let size = u32be(data, offset);
        let end = offset + 12 + size;
        if end > limit {
            return None;
        }
        let kind = &data[offset + 4..offset + 8];
        if first && (kind != b"IHDR" || size != 13) {
            return None;
        }
        if first {
            let (width, height) = (
                u32be(data, offset + 8) as u64,
                u32be(data, offset + 12) as u64,
            );
            if width == 0 || height == 0 || width * height > 100_000_000 {
                return None;
            }
        }
        if crate::zlib::crc32(&data[offset + 4..end - 4], 0) as usize != u32be(data, end - 4) {
            return None;
        }
        if kind == b"IEND" {
            return (size == 0 && has_image_data).then_some(end);
        }
        if kind == b"IDAT" {
            has_image_data = true;
        }
        first = false;
        offset = end;
    }
    None
}

/// `image_ranges` seguido de `gim_ranges`: `(inicio, fin, tipo)`.
pub fn ranges(data: &[u8]) -> Vec<(usize, usize, &'static str)> {
    let mut out = Vec::new();
    let mut offset = 0;
    while let Some(start) = find(data, PNG, offset) {
        let end = png_end(data, start);
        if let Some(end) = end {
            out.push((start, end, "png"));
        }
        offset = end.unwrap_or(start + 8);
    }
    let n = data.len();
    if n > 0 && n <= MAX_IMAGE_BYTES {
        let head = &data[..n.min(16)];
        if head.starts_with(b"\xff\xd8\xff") && data.ends_with(b"\xff\xd9") {
            out.push((0, n, "jpg"));
        } else if (head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"))
            && data[n - 1] == 0x3b
        {
            out.push((0, n, "gif"));
        } else if head.starts_with(b"BM")
            && n >= 26
            && u32::from_le_bytes([data[2], data[3], data[4], data[5]]) as usize == n
        {
            out.push((0, n, "bmp"));
        } else if head.len() >= 16
            && &head[..4] == b"RIFF"
            && &head[8..12] == b"WEBP"
            && u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize + 8 == n
        {
            out.push((0, n, "webp"));
        }
    }
    let mut offset = 0;
    while let Some(start) = find(data, GIM_MAGIC, offset) {
        let end = gim_end(data, start);
        if let Some(end) = end {
            out.push((start, end, "gim"));
        }
        offset = end.unwrap_or(start + GIM_MAGIC.len());
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
pub struct ImageExport {
    pub path: PathBuf,
    pub count: usize,
    pub containers: usize,
    pub duplicates: usize,
    pub warnings: usize,
}

/// `(contenido, extensión, ancho, alto)` de cada superficie convertida.
type Converted = (Vec<u8>, &'static str, Option<usize>, Option<usize>);

struct Surface {
    file: String,
    sha256: String,
    width: Option<usize>,
    height: Option<usize>,
}

fn random_hex(len: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    while out.len() < len {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out[..len].to_owned()
}

/// `export_images` sobre las rutas lógicas de los recursos extraídos: crea `ROMKit-imagenes-xxxxxxxx` en `destination` solo al terminar.
/// `progress(índice, total, mensaje)`; un error de `progress` cancela sin publicar nada.
pub fn export_images(
    resources: &[String],
    workspace: &Workspace,
    destination: &Path,
    progress: crate::Progress,
) -> Result<ImageExport> {
    let destination = std::fs::canonicalize(destination)?;
    let output = destination.join(format!("ROMKit-imagenes-{}", random_hex(8)));
    let staging = destination.join(format!(".romkit-images-{}", random_hex(12)));
    std::fs::create_dir(&staging)?;
    let result = export_into(
        resources,
        workspace,
        &destination,
        &staging,
        &output,
        progress,
    );
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn export_into(
    resources: &[String],
    workspace: &Workspace,
    destination: &Path,
    staging: &Path,
    output: &Path,
    progress: crate::Progress,
) -> Result<ImageExport> {
    let mut manifest: Vec<Ordered> = Vec::new();
    let mut cached: HashMap<String, Vec<Surface>> = HashMap::new();
    let mut files: HashMap<String, String> = HashMap::new();
    let mut traversal = Traversal::default();
    let mut failure: Option<Error> = None;
    let total = resources.len();
    for (index, resource) in resources.iter().enumerate() {
        progress(
            index as u64,
            total as u64,
            &format!("Buscando imágenes · {resource}"),
        )?;
        let source = workspace.path("extracted", resource)?;
        if source.is_symlink() || std::fs::metadata(&source)?.len() == 0 {
            continue;
        }
        let file = std::fs::File::open(&source)?;
        // SAFETY: mapa de solo lectura de un archivo del workspace que no se modifica aquí.
        let data = unsafe { memmap2::Mmap::map(&file)? };
        let origin = ordered! {
            "adapter" => "file".into(),
            "logical_path" => resource.as_str().into(),
            "sha256" => crate::sha256_hex(&data).into(),
        };
        // La cancelación desde `visiting` detiene también la extracción de este recurso.
        let stop: std::cell::Cell<Option<Error>> = std::cell::Cell::new(None);
        let mut visiting = |name: &str| {
            if let Err(e) = progress(
                index as u64,
                total as u64,
                &format!("Abriendo contenedor · {name}"),
            ) {
                stop.set(Some(e));
            }
        };
        let mut extracting: Vec<String> = Vec::new();
        walk_payloads(
            &data,
            resource,
            &mut traversal,
            0,
            &mut visiting,
            &mut |traversal, name, payload| {
                if failure.is_some() || stop.take().map(|e| failure = Some(e)).is_some() {
                    return;
                }
                if payload.starts_with(GIM_MAGIC) && gim_end(payload, 0).is_none() {
                    traversal.warn(name, "Cabecera GIM truncada o inválida");
                }
                for (start, end, kind) in ranges(payload) {
                    extracting.push(name.to_owned());
                    let raw = &payload[start..end];
                    let key = format!("{kind}{}", crate::sha256_hex(raw));
                    if !cached.contains_key(&key) {
                        let converted: Vec<Converted> = if kind == "gim" {
                            match decode_gim(raw) {
                                Ok(images) => images
                                    .into_iter()
                                    .map(|i| (i.png, "png", Some(i.width), Some(i.height)))
                                    .collect(),
                                Err(e) => {
                                    traversal.warn(&format!("{name}@{start:x}"), e);
                                    cached.insert(key, Vec::new());
                                    continue;
                                }
                            }
                        } else {
                            vec![(raw.to_vec(), kind, None, None)]
                        };
                        let mut surfaces = Vec::new();
                        for (content, extension, width, height) in converted {
                            let digest = crate::sha256_hex(&content);
                            if !files.contains_key(&digest) {
                                if files.len() >= MAX_FILES {
                                    traversal.warn(name, "Límite de 20000 imágenes alcanzado");
                                    continue;
                                }
                                let relative =
                                    format!("imagenes/{:05}-{kind}.{extension}", files.len() + 1);
                                let target = staging
                                    .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
                                let written = std::fs::create_dir_all(target.parent().unwrap())
                                    .and_then(|()| std::fs::write(&target, &content));
                                if let Err(e) = written {
                                    failure = Some(e.into());
                                    return;
                                }
                                files.insert(digest.clone(), relative);
                            }
                            surfaces.push(Surface {
                                file: files[&digest].clone(),
                                sha256: digest,
                                width,
                                height,
                            });
                        }
                        cached.insert(key.clone(), surfaces);
                    }
                    for (surface, image) in cached[&key].iter().enumerate() {
                        manifest.push(ordered! {
                            "source" => name.into(),
                            "offset" => Ordered::Int(start as i128),
                            "length_bytes" => Ordered::Int((end - start) as i128),
                            "source_format" => kind.into(),
                            "surface" => Ordered::Int(surface as i128),
                            "origin" => origin.clone(),
                            "file" => image.file.as_str().into(),
                            "sha256" => image.sha256.as_str().into(),
                            "width" => image.width.map(|w| w as i128).into(),
                            "height" => image.height.map(|h| h as i128).into(),
                        });
                    }
                }
            },
        );
        for name in extracting {
            progress(
                index as u64,
                total as u64,
                &format!("Extrayendo imagen · {name}"),
            )?;
        }
        if let Some(e) = failure.take().or_else(|| stop.take()) {
            return Err(e);
        }
    }
    if manifest.is_empty() && traversal.warnings.is_empty() {
        return Ok(ImageExport {
            path: destination.to_path_buf(),
            count: 0,
            containers: 0,
            duplicates: 0,
            warnings: 0,
        });
    }
    let duplicates = manifest.len() - files.len();
    let source_sha = match workspace.read_metadata("source.json") {
        Ok(source) => source["sha256"]
            .as_str()
            .map(|s| Ordered::Str(s.into()))
            .unwrap_or(Ordered::Null),
        Err(_) => Ordered::Null,
    };
    let warnings: Vec<Ordered> =
        traversal.warnings.iter().map(|(source, message)| ordered! {"source" => source.as_str().into(), "message" => message.as_str().into()}).collect();
    let document = ordered! {
        "schema_version" => Ordered::Int(2),
        "source_sha256" => source_sha,
        "images" => Ordered::List(manifest),
        "containers" => Ordered::Int(traversal.containers as i128),
        "duplicates" => Ordered::Int(duplicates as i128),
        "warnings" => Ordered::List(warnings),
    };
    std::fs::write(staging.join("imagenes.json"), dumps_indent(&document))?;
    progress(
        total as u64,
        total as u64,
        &format!("Guardando {} imágenes", files.len()),
    )?;
    std::fs::rename(staging, output)?;
    Ok(ImageExport {
        path: output.to_path_buf(),
        count: files.len(),
        containers: traversal.containers,
        duplicates,
        warnings: traversal.warnings.len(),
    })
}
