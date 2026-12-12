//! Imagen asociada a un guardado:
//! - PSP / Vita (SAVEDATA): ICON0.PNG de la carpeta.
//! - PPSSPP: captura .jpg junto al .ppst.
//! - RetroArch: captura .png junto al .state.
//! - DuckStation: captura incrustada en el save state (RGBA comprimido con zstd/deflate).
//! - Tarjetas de memoria de PS1 (.mcd/.mcr): icono 16x16 de la primera partida.

use crate::saves::Save;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub enum Src {
    File(PathBuf, &'static str),
    Duck(PathBuf),
    Mcd(PathBuf),
}

fn mime_of(p: &Path) -> &'static str {
    match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("bmp") => "image/bmp",
        _ => "application/octet-stream",
    }
}

fn find_ci(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let files: Vec<_> = rd.flatten().collect();
    for n in names {
        if let Some(e) = files.iter().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(n)) {
            return Some(e.path());
        }
    }
    None
}

/// Busca de dónde sacar la imagen (barato: solo comprueba rutas y cabeceras).
pub fn source(s: &Save) -> Option<Src> {
    let p = &s.path;
    if s.is_dir {
        if let Some(f) = find_ci(p, &["ICON0.PNG", "icon0.png"]) {
            return Some(Src::File(f, "image/png"));
        }
        if let Some(f) = find_ci(&p.join("sce_sys"), &["icon0.png"]) {
            return Some(Src::File(f, "image/png"));
        }
        return None;
    }
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // Capturas junto al archivo: "X.ppst" -> "X.jpg"; "X.state" -> "X.state.png"
    for cand in [p.with_extension("jpg"), p.with_extension("png"), PathBuf::from(format!("{}.png", p.display()))] {
        if cand != *p && cand.is_file() {
            return Some(Src::File(cand.clone(), mime_of(&cand)));
        }
    }
    if ext == "sav" {
        let mut f = File::open(p).ok()?;
        let mut m = [0u8; 4];
        f.read_exact(&mut m).ok()?;
        if &m == b"DUCC" || &m == b"DUCS" {
            return Some(Src::Duck(p.clone()));
        }
    }
    if (ext == "mcd" || ext == "mcr" || name.ends_with(".mc")) && s.size == 128 * 1024 {
        return Some(Src::Mcd(p.clone()));
    }
    None
}

pub fn load(src: &Src) -> Option<(Vec<u8>, &'static str)> {
    match src {
        Src::File(p, mime) => std::fs::read(p).ok().map(|b| (b, *mime)),
        Src::Duck(p) => duck_screenshot(p).map(|b| (b, "image/bmp")),
        Src::Mcd(p) => mcd_icon(p).map(|b| (b, "image/bmp")),
    }
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

/// Cabecera de DuckStation (desde 0xA8): media_path_len, media_path_off, subimage,
/// screenshot_compression, width, height, compressed_size, screenshot_off.
fn duck_screenshot(p: &Path) -> Option<Vec<u8>> {
    let mut f = File::open(p).ok()?;
    let mut h = vec![0u8; 0xC8];
    f.read_exact(&mut h).ok()?;
    let comp = u32_at(&h, 0xB4);
    let (w, hgt, csize, off) = (u32_at(&h, 0xB8), u32_at(&h, 0xBC), u32_at(&h, 0xC0), u32_at(&h, 0xC4));
    if w == 0 || hgt == 0 || w > 4096 || hgt > 4096 || csize == 0 || csize > 64 << 20 {
        return None;
    }
    let want = (w * hgt * 4) as usize;
    f.seek(SeekFrom::Start(off as u64)).ok()?;
    let mut raw = vec![0u8; csize as usize];
    f.read_exact(&mut raw).ok()?;
    let rgba = match comp {
        0 => raw,
        1 => {
            let mut out = Vec::with_capacity(want);
            if flate2::read::ZlibDecoder::new(&raw[..]).read_to_end(&mut out).is_err() || out.len() != want {
                out.clear();
                flate2::read::DeflateDecoder::new(&raw[..]).read_to_end(&mut out).ok()?;
            }
            out
        }
        _ => {
            let mut out = Vec::with_capacity(want);
            ruzstd::decoding::StreamingDecoder::new(&raw[..]).ok()?.read_to_end(&mut out).ok()?;
            out
        }
    };
    if rgba.len() < want {
        return None;
    }
    Some(bmp(w, hgt, |x, y| {
        let i = ((y * w + x) * 4) as usize;
        (rgba[i], rgba[i + 1], rgba[i + 2])
    }))
}

/// Icono 16x16 (4 bpp, paleta BGR555) del primer bloque de partida de una tarjeta de PS1.
fn mcd_icon(p: &Path) -> Option<Vec<u8>> {
    let b = std::fs::read(p).ok()?;
    if b.len() < 128 * 1024 || &b[0..2] != b"MC" {
        return None;
    }
    for blk in 1..16usize {
        let o = blk * 0x2000;
        if &b[o..o + 2] != b"SC" {
            continue;
        }
        let pal: Vec<(u8, u8, u8)> = (0..16)
            .map(|i| {
                let c = u16::from_le_bytes([b[o + 0x60 + i * 2], b[o + 0x61 + i * 2]]);
                let ex = |v: u16| ((v & 31) << 3 | (v & 31) >> 2) as u8;
                (ex(c), ex(c >> 5), ex(c >> 10))
            })
            .collect();
        let img = &b[o + 0x80..o + 0x100];
        return Some(bmp(16, 16, |x, y| {
            let byte = img[(y * 8 + x / 2) as usize];
            let idx = if x % 2 == 0 { byte & 0xF } else { byte >> 4 };
            pal[idx as usize]
        }));
    }
    None
}

/// BMP de 24 bits (los navegadores lo muestran sin necesidad de librerías de imagen).
fn bmp(w: u32, h: u32, px: impl Fn(u32, u32) -> (u8, u8, u8)) -> Vec<u8> {
    let row = (w * 3).div_ceil(4) * 4;
    let size = 54 + row * h;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(b"BM");
    for v in [size, 0, 54, 40] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, row * h, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..h).rev() {
        let start = out.len();
        for x in 0..w {
            let (r, g, b) = px(x, y);
            out.extend_from_slice(&[b, g, r]);
        }
        out.resize(start + row as usize, 0);
    }
    out
}
