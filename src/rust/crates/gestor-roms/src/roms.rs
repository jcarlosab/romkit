//! Escaneo de la colección de ROMs (solo lectura). Extrae, cuando es barato, el
//! identificador interno del juego: ID de título 3DS, ID de GameCube y código PSP.

use crate::normalize::normalize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Rom {
    pub system: String,
    pub path: PathBuf,
    /// Nombre de archivo sin extensión (o nombre de carpeta).
    pub name: String,
    pub norm: String,
    /// Identificadores internos en minúsculas y sin guiones (p. ej. "ules01505", "0004000000038800", "gale01").
    pub ids: Vec<String>,
}

const ROM_EXT: &[&str] = &[
    "zip", "7z", "rar", "chd", "cue", "bin", "iso", "cso", "zso", "pbp", "cdi", "gdi", "rvz", "wia", "gcm", "ciso",
    "3ds", "cci", "cxi", "cia", "zcci", "zcxi", "z3dsx", "3dsx", "nds", "dsi", "gba", "gb", "gbc", "nes", "fds", "sfc", "smc",
    "z64", "n64", "v64", "md", "gen", "smd", "32x", "gg", "sms", "pce", "m3u", "img", "mdf", "ccd", "elf", "exe", "neo",
];

pub fn scan_roms(root: &Path) -> Vec<Rom> {
    let mut out = Vec::new();
    let Ok(systems) = std::fs::read_dir(root) else { return out };
    for sys in systems.flatten() {
        let sys_name = sys.file_name().to_string_lossy().to_string();
        if sys_name.starts_with('_') || !sys.path().is_dir() {
            continue;
        }
        let walker = walkdir::WalkDir::new(sys.path())
            .max_depth(3)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('_'));
        for e in walker.filter_map(|e| e.ok()) {
            if !e.file_type().is_file() {
                continue;
            }
            let p = e.path();
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !ROM_EXT.contains(&ext.as_str()) {
                continue;
            }
            // Las pistas .bin de un .cue no son juegos independientes
            if ext == "bin" && p.with_extension("cue").exists() {
                continue;
            }
            let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let mut ids = Vec::new();
            if let Some(id) = rom_internal_id(p, &ext) {
                ids.push(id);
            }
            out.push(Rom { system: sys_name.clone(), path: p.to_path_buf(), norm: normalize(&name), name, ids });
        }
    }
    out.sort_by(|a, b| (&a.system, &a.name).cmp(&(&b.system, &b.name)));
    out
}

fn read_at(f: &mut File, off: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn ascii_id(b: &[u8]) -> Option<String> {
    if b.iter().all(|c| c.is_ascii_alphanumeric()) {
        Some(String::from_utf8_lossy(b).to_lowercase())
    } else {
        None
    }
}

fn rom_internal_id(p: &Path, ext: &str) -> Option<String> {
    let mut f = File::open(p).ok()?;
    match ext {
        // GameCube / Wii
        "rvz" | "wia" => ascii_id(&read_at(&mut f, 0x58, 6)?),
        "iso" | "gcm" if is_gc_iso(&mut f) => ascii_id(&read_at(&mut f, 0, 6)?),
        // Nintendo 3DS: ID de título en 0x108 de la cabecera NCSD/NCCH
        "3ds" | "cci" | "cxi" => title_id_from_header(&read_at(&mut f, 0, 0x120)?),
        "zcci" | "zcxi" => {
            let hdr = read_at(&mut f, 0, 0x20)?;
            if &hdr[0..4] != b"Z3DS" {
                return None;
            }
            let header_size = u16::from_le_bytes([hdr[0x0A], hdr[0x0B]]) as u64;
            let meta_size = u32::from_le_bytes(hdr[0x0C..0x10].try_into().ok()?) as u64;
            f.seek(SeekFrom::Start(header_size + meta_size)).ok()?;
            let mut dec = ruzstd::decoding::StreamingDecoder::new(std::io::BufReader::new(f)).ok()?;
            let mut buf = vec![0u8; 0x120];
            dec.read_exact(&mut buf).ok()?;
            title_id_from_header(&buf)
        }
        // PSP: código del juego en UMD_DATA.BIN
        "iso" => psp_serial(&mut IsoSource::Plain(f)),
        "cso" => psp_serial(&mut IsoSource::Cso(CsoReader::new(f)?)),
        _ => None,
    }
}

fn is_gc_iso(f: &mut File) -> bool {
    // Palabra mágica de disco GameCube en 0x1C / Wii en 0x18
    matches!(read_at(f, 0x18, 8), Some(b) if b[4..8] == [0xC2, 0x33, 0x9F, 0x3D] || b[0..4] == [0x5D, 0x1C, 0x9E, 0xA3])
}

fn title_id_from_header(b: &[u8]) -> Option<String> {
    if b.len() < 0x110 || !(&b[0x100..0x104] == b"NCSD" || &b[0x100..0x104] == b"NCCH") {
        return None;
    }
    let id = u64::from_le_bytes(b[0x108..0x110].try_into().ok()?);
    Some(format!("{id:016x}"))
}

// ---------- Lectura de ISO / CSO para el código PSP ----------

struct CsoReader {
    f: File,
    block_size: u64,
    align: u32,
    index: Vec<u32>,
}

impl CsoReader {
    fn new(mut f: File) -> Option<Self> {
        let h = read_at(&mut f, 0, 0x18)?;
        if &h[0..4] != b"CISO" {
            return None;
        }
        let total = u64::from_le_bytes(h[8..16].try_into().ok()?);
        let block_size = u32::from_le_bytes(h[16..20].try_into().ok()?) as u64;
        let align = h[21] as u32;
        if block_size == 0 {
            return None;
        }
        let blocks = total.div_ceil(block_size) as usize;
        // Solo necesitamos el principio del disco: limitamos el índice leído
        let want = blocks.min(4096) + 1;
        let raw = read_at(&mut f, 0x18, want * 4)?;
        let index = raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        Some(CsoReader { f, block_size, align, index })
    }

    fn block(&mut self, n: usize) -> Option<Vec<u8>> {
        let a = *self.index.get(n)?;
        let b = *self.index.get(n + 1)?;
        let pos = ((a & 0x7FFF_FFFF) as u64) << self.align;
        let end = ((b & 0x7FFF_FFFF) as u64) << self.align;
        let raw = read_at(&mut self.f, pos, (end.saturating_sub(pos)) as usize)?;
        if a & 0x8000_0000 != 0 {
            return Some(raw);
        }
        let mut out = Vec::with_capacity(self.block_size as usize);
        flate2::read::DeflateDecoder::new(&raw[..]).take(self.block_size).read_to_end(&mut out).ok()?;
        Some(out)
    }
}

enum IsoSource {
    Plain(File),
    Cso(CsoReader),
}

impl IsoSource {
    fn read(&mut self, off: u64, len: usize) -> Option<Vec<u8>> {
        match self {
            IsoSource::Plain(f) => read_at(f, off, len),
            IsoSource::Cso(c) => {
                let mut out = Vec::with_capacity(len);
                let mut pos = off;
                while out.len() < len {
                    let blk = (pos / c.block_size) as usize;
                    let data = c.block(blk)?;
                    let start = (pos % c.block_size) as usize;
                    if start >= data.len() {
                        return None;
                    }
                    let take = (len - out.len()).min(data.len() - start);
                    out.extend_from_slice(&data[start..start + take]);
                    pos += take as u64;
                }
                Some(out)
            }
        }
    }
}

fn psp_serial(src: &mut IsoSource) -> Option<String> {
    let pvd = src.read(16 * 2048, 2048)?;
    if &pvd[1..6] != b"CD001" {
        return None;
    }
    let root = &pvd[156..156 + 34];
    let lba = u32::from_le_bytes(root[2..6].try_into().ok()?) as u64;
    let size = (u32::from_le_bytes(root[10..14].try_into().ok()?) as usize).min(16 * 2048);
    let dir = src.read(lba * 2048, size)?;
    let mut i = 0;
    while i < dir.len() {
        let len = dir[i] as usize;
        if len == 0 {
            // salto al siguiente sector
            i = (i / 2048 + 1) * 2048;
            continue;
        }
        if i + len > dir.len() || len < 34 {
            break;
        }
        let rec = &dir[i..i + len];
        let nlen = rec[32] as usize;
        let name = String::from_utf8_lossy(&rec[33..(33 + nlen).min(rec.len())]).to_uppercase();
        if name.starts_with("UMD_DATA.BIN") {
            let flba = u32::from_le_bytes(rec[2..6].try_into().ok()?) as u64;
            let data = src.read(flba * 2048, 16)?;
            let s = String::from_utf8_lossy(&data);
            let code: String = s.split('|').next()?.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            return if code.len() >= 9 { Some(code[..9].to_lowercase()) } else { None };
        }
        i += len;
    }
    None
}
