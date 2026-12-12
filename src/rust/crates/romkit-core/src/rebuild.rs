//! Reinserción de PNG editados en una ISO nueva (`project.image_rebuild`): cada recurso
//! conserva su tamaño y su extent; los contenedores BND se reescriben en su sitio y los
//! flujos gzip/zlib se recomprimen dentro de la capacidad original.

use crate::containers::{children, recognized_container, Fail, Traversal};
use crate::error::{Error, Result};
use crate::iso9660::{patch_copy, IsoImage};
use crate::model::InputImage;
use crate::workspace::Workspace;
use crate::zlib;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_MODIFIED: usize = 256 * 1024 * 1024;
/// Límite de memoria por recurso de la ISO que contiene imágenes editadas.
const MAX_RESOURCE: u64 = 512 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct ImageBuildResult {
    pub path: PathBuf,
    pub images: usize,
    pub resources: usize,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::validation(message)
}

/// `png_rgba(...)[:2]`: dimensiones de un PNG que se puede decodificar por completo.
pub fn png_size(content: &[u8]) -> Result<(u32, u32)> {
    let dimensions = || invalid("Dimensiones PNG inválidas o demasiado grandes");
    let mut decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(content),
        png::Limits {
            bytes: 256 * 1024 * 1024,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|_| dimensions())?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 || width as u64 * height as u64 > crate::gim::MAX_PIXELS as u64 {
        return Err(dimensions());
    }
    let mut buffer = vec![0u8; reader.output_buffer_size()];
    reader
        .next_frame(&mut buffer)
        .map_err(|_| invalid("PNG no válido"))?;
    Ok((width, height))
}

/// `_safe_file`: archivo dentro del proyecto de imágenes, sin enlaces y de hasta 64 MiB.
fn safe_file(root: &Path, relative: &str) -> Result<PathBuf> {
    let rel = Path::new(relative);
    if relative.is_empty()
        || rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(invalid("Ruta de imagen fuera del proyecto"));
    }
    let path = root.join(rel);
    let outside = || invalid("No se admiten enlaces ni rutas fuera del proyecto de imágenes");
    if path.ancestors().any(Path::is_symlink) {
        return Err(outside());
    }
    if path.exists() && !std::fs::canonicalize(&path)?.starts_with(root) {
        return Err(outside());
    }
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE => Ok(path),
        _ => Err(invalid(
            "Falta una imagen exportada o supera el límite de 64 MiB",
        )),
    }
}

/// `_compress`: la menor de las cinco estrategias de zlib, si cabe en `capacity`.
fn compress(data: &[u8], capacity: usize, gzip: bool) -> Result<Vec<u8>> {
    let wbits = if gzip { 31 } else { 15 };
    let stored = [
        zlib::Z_DEFAULT_STRATEGY,
        zlib::Z_FILTERED,
        zlib::Z_RLE,
        zlib::Z_HUFFMAN_ONLY,
        zlib::Z_FIXED,
    ]
    .into_iter()
    .map(|strategy| zlib::compress(data, 9, wbits, 9, strategy))
    .reduce(|best, next| if next.len() < best.len() { next } else { best })
    .unwrap_or_default();
    if stored.len() > capacity {
        return Err(invalid(format!(
            "Recurso comprimido: necesita {} bytes y dispone de {capacity}; ampliación no implementada",
            stored.len()
        )));
    }
    Ok(stored)
}

fn fail(error: Fail) -> Error {
    match error {
        Fail::Zlib(message) | Fail::Value(message) => invalid(message),
    }
}

fn u32le(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize
}

/// `rewrite_payload`: aplica `edit` a la carga útil `leaf` dentro de `data`.
pub fn rewrite_payload(
    data: &[u8],
    logical: &str,
    leaf: &str,
    edit: &mut dyn FnMut(&[u8]) -> Result<Vec<u8>>,
    depth: usize,
) -> Result<Vec<u8>> {
    if depth > 8 {
        return Err(invalid("Demasiados contenedores anidados"));
    }
    if logical == leaf {
        if recognized_container(data) {
            return Err(invalid(
                "Contenedor sin índice compatible: no puede reinsertarse mediante escaneo",
            ));
        }
        return edit(data);
    }
    let mut found = Vec::new();
    children(
        data,
        logical,
        &mut Traversal::default(),
        &mut |_, name, raw| found.push((name, raw)),
    )
    .map_err(fail)?;
    let chosen: Vec<usize> = found
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| leaf == name || leaf.starts_with(&format!("{name}!")))
        .map(|(i, _)| i)
        .collect();
    let [i] = chosen[..] else {
        return Err(invalid(
            "La procedencia de la imagen no coincide con un contenedor compatible",
        ));
    };
    let (name, raw) = &found[i];
    let replacement = rewrite_payload(raw, name, leaf, edit, depth + 1)?;
    if replacement.len() != raw.len() {
        return Err(invalid(
            "No se admite crecimiento de imágenes dentro del contenedor",
        ));
    }
    if data.starts_with(b"BND\0") {
        let (at, length) = (u32le(data, 32 + i * 16 + 4), u32le(data, 32 + i * 16 + 8));
        let overlaps = (0..found.len()).any(|n| {
            let (other, size) = (u32le(data, 32 + n * 16 + 4), u32le(data, 32 + n * 16 + 8));
            n != i && at < other + size && other < at + length
        });
        if overlaps {
            return Err(invalid("Entradas BND solapadas"));
        }
        let mut output = data.to_vec();
        output[at..at + length].copy_from_slice(&replacement);
        return Ok(output);
    }
    if *name == format!("{logical}!decompressed") {
        let mut stored = compress(&replacement, data.len(), data.starts_with(b"\x1f\x8b"))?;
        stored.resize(data.len(), 0);
        return Ok(stored);
    }
    Err(invalid(
        "Escritura del contenedor no implementada (ZIP u otra variante)",
    ))
}

fn edit_resource(raw: Vec<u8>, root_name: &str, edits: &[(&Value, &[u8])]) -> Result<Vec<u8>> {
    let mut output = raw;
    for (entry, png) in edits {
        let mut edit = |payload: &[u8]| -> Result<Vec<u8>> {
            let bounds = || invalid("Límites de imagen incorrectos");
            let at = entry["offset"].as_u64().ok_or_else(bounds)? as usize;
            let length = entry["length_bytes"]
                .as_u64()
                .filter(|&l| l > 0)
                .ok_or_else(bounds)? as usize;
            if at + length > payload.len() {
                return Err(bounds());
            }
            let old = &payload[at..at + length];
            if Some(crate::sha256_hex(old).as_str()) != entry["sha256"].as_str() {
                return Err(invalid("Hash del PNG original incorrecto"));
            }
            let (width, height) = png_size(old)?;
            if png_size(png)? != (width, height) || png.len() > length {
                return Err(invalid(format!(
                    "PNG: conserva {width}x{height}; necesita {} bytes y dispone de {length}",
                    png.len()
                )));
            }
            let mut result = payload.to_vec();
            result[at..at + png.len()].copy_from_slice(png);
            result[at + png.len()..at + length].fill(0);
            Ok(result)
        };
        let source = entry["source"]
            .as_str()
            .ok_or_else(|| invalid("Manifiesto de imágenes demasiado grande o inválido"))?;
        output = rewrite_payload(&output, root_name, source, &mut edit, 0)?;
    }
    Ok(output)
}

struct Group<'a> {
    origin: &'a serde_json::Map<String, Value>,
    /// `(entrada del manifiesto, índice del PNG editado)`
    edits: Vec<(&'a Value, usize)>,
}

/// `rebuild_images`: crea `destination` con los PNG editados del proyecto de imágenes.
pub fn rebuild_images(
    project: &Path,
    workspace: &Workspace,
    image: &InputImage,
    destination: &Path,
    progress: crate::Progress,
) -> Result<ImageBuildResult> {
    let project = std::fs::canonicalize(project)?;
    let destination = std::path::absolute(destination)?;
    if destination.exists() || destination.is_symlink() {
        return Err(invalid("Elige un nombre nuevo para la ISO con imágenes"));
    }
    let manifest_path = safe_file(&project, "imagenes.json")?;
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(manifest_path)?)
        .map_err(|_| invalid("Manifiesto de imágenes demasiado grande o inválido"))?;
    if manifest["schema_version"] != 2 {
        return Err(invalid("Exportación antigua: vuelve a buscar y extraer imágenes para crear metadata de reinserción"));
    }
    let not_original = || invalid("Las imágenes no corresponden a la ROM PSP original abierta");
    let workspace_sha = workspace
        .read_metadata("source.json")
        .ok()
        .and_then(|v| v["sha256"].as_str().map(str::to_owned));
    if image.selected_platform.as_deref() != Some("psp")
        || manifest["source_sha256"].as_str() != Some(image.sha256.as_str())
        || workspace_sha.as_deref() != Some(image.sha256.as_str())
    {
        return Err(not_original());
    }
    if crate::sha256_file_with(&image.path, "Comprobando imagen original", progress)?.0
        != image.sha256
    {
        return Err(not_original());
    }
    let entries = manifest["images"]
        .as_array()
        .filter(|e| e.len() <= 100000)
        .ok_or_else(|| invalid("Manifiesto de imágenes demasiado grande o inválido"))?;
    // Una sola pasada, como Base: el orden de los errores es el mismo.
    let mut store: Vec<Vec<u8>> = Vec::new();
    let mut cache: HashMap<PathBuf, (String, Option<usize>)> = HashMap::new();
    let mut modified = 0usize;
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Group> = HashMap::new();
    let mut claims: HashMap<&str, String> = HashMap::new();
    let mut targets: HashMap<(String, String, String, String), String> = HashMap::new();
    let mut count = 0;
    for entry in entries {
        let path = safe_file(&project, entry["file"].as_str().unwrap_or_default())?;
        if !cache.contains_key(&path) {
            let content = std::fs::read(&path)?;
            let digest = crate::sha256_hex(&content);
            let changed = Some(digest.as_str()) != entry["sha256"].as_str();
            let slot = changed.then(|| {
                modified += content.len();
                store.push(content);
                store.len() - 1
            });
            if modified > MAX_MODIFIED {
                return Err(invalid("Límite de 256 MiB de imágenes modificadas por importación; divide el trabajo en lotes"));
            }
            cache.insert(path.clone(), (digest, slot));
        }
        let (digest, slot) = cache[&path].clone();
        if Some(digest.as_str()) == entry["sha256"].as_str() {
            continue;
        }
        let Some(slot) = slot else {
            return Err(invalid(
                "Hash original contradictorio para un PNG deduplicado",
            ));
        };
        png_size(&store[slot])?;
        let origin = entry["origin"]
            .as_object()
            .filter(|o| o.get("adapter").and_then(Value::as_str) == Some("file"))
            .ok_or_else(|| invalid("La edición base solo admite imágenes de archivos extraídos"))?;
        if entry["source_format"] != "png" {
            return Err(invalid(
                "La edición base solo permite sustituir imágenes PNG",
            ));
        }
        let claim = origin
            .get("logical_path")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .ok_or_else(|| invalid("Falta el recurso original en el manifiesto"))?;
        // serde_json ordena las claves, como `json.dumps(origin, sort_keys=True)`.
        let key = serde_json::to_string(origin).unwrap_or_default();
        if claims.get(claim).is_some_and(|k| *k != key) {
            return Err(invalid(
                "Procedencias contradictorias para el mismo recurso",
            ));
        }
        claims.insert(claim, key.clone());
        let target = (
            key.clone(),
            entry["source"].to_string(),
            entry["offset"].to_string(),
            entry["surface"].to_string(),
        );
        if let Some(previous) = targets.get(&target) {
            if *previous != digest {
                return Err(invalid(
                    "Dos PNG distintos intentan sustituir la misma imagen",
                ));
            }
            continue;
        }
        targets.insert(target, digest);
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups
            .entry(key)
            .or_insert(Group {
                origin,
                edits: Vec::new(),
            })
            .edits
            .push((entry, slot));
        count += 1;
    }
    let mut replacements = BTreeMap::new();
    {
        let iso = IsoImage::open(&image.path)?;
        let iso_entries: HashMap<String, _> = iso
            .walk()?
            .into_iter()
            .filter(|e| !e.is_directory)
            .map(|e| (e.logical_path.clone(), e))
            .collect();
        for (n, key) in order.iter().enumerate() {
            let group = &groups[key];
            progress(n as u64, order.len() as u64, "Reconstruyendo imágenes")?;
            let logical = group.origin["logical_path"].as_str().unwrap_or_default();
            let entry = iso_entries
                .get(logical)
                .ok_or_else(|| invalid("Falta el recurso original en la ISO"))?;
            let raw = iso.read_file(entry, MAX_RESOURCE)?;
            if Some(crate::sha256_hex(&raw).as_str())
                != group.origin.get("sha256").and_then(Value::as_str)
            {
                return Err(invalid("Hash del recurso original incorrecto"));
            }
            let length = raw.len();
            let edits: Vec<(&Value, &[u8])> = group
                .edits
                .iter()
                .map(|&(e, slot)| (e, store[slot].as_slice()))
                .collect();
            let output = edit_resource(raw, logical, &edits)?;
            if output.len() != length {
                return Err(invalid("El tamaño del recurso ha cambiado"));
            }
            replacements.insert(logical.to_owned(), output);
        }
    }
    let path = patch_copy(
        &image.path,
        &destination,
        &replacements,
        Some(&image.sha256),
        progress,
    )?;
    Ok(ImageBuildResult {
        path,
        images: count,
        resources: order.len(),
    })
}
