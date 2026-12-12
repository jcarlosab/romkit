//! Texturas GIM de PSP (little-endian): primer fotograma de cada imagen convertido a
//! PNG RGBA sin pérdida (`analysis.gim`), y codificación inversa con paleta fija
//! (`image.pixels`).

pub const MAGIC: &[u8] = b"MIG.00.1PSP\0";
pub const MAX_PIXELS: usize = 4_194_304;
const MAX_BYTES: usize = 64 * 1024 * 1024;

fn u16le(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}
fn u32le(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize
}

/// `(tipo, tamaño, cuerpo)` de la cabecera de bloque en `at`.
fn block(data: &[u8], at: usize) -> (u16, usize, usize) {
    (u16le(data, at), u32le(data, at + 4), u32le(data, at + 12))
}

/// `gim_end`: final del archivo GIM que empieza en `offset`, si la cabecera es válida.
pub fn gim_end(data: &[u8], offset: usize) -> Option<usize> {
    if data.get(offset..offset + MAGIC.len()) != Some(MAGIC) || offset + 32 > data.len() {
        return None;
    }
    let (kind, size, body) = block(data, offset + 16);
    let end = offset + 16 + size;
    (kind == 2
        && (16..=MAX_BYTES).contains(&size)
        && (16..=size).contains(&body)
        && end <= data.len())
    .then_some(end)
}

/// Plano de píxeles ya desentrelazado.
#[derive(Clone)]
pub struct Plane {
    pub format: u16,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub pixels: Vec<u8>,
}

enum Node {
    Group(u16, Vec<Node>),
    Plane(u16, Plane),
}

fn chunks(data: &[u8], mut start: usize, end: usize, depth: usize) -> Result<Vec<Node>, String> {
    if depth > 12 {
        return Err("Demasiados niveles GIM".into());
    }
    let mut out = Vec::new();
    let mut blocks = 0;
    while start < end {
        if start + 16 > end || blocks > 512 {
            return Err("Bloque GIM truncado".into());
        }
        let (kind, size, body) = block(data, start);
        if size < 16 || start + size > end || !(16..=size).contains(&body) {
            return Err("Tamaño de bloque GIM inválido".into());
        }
        match kind {
            2 | 3 => out.push(Node::Group(
                kind,
                chunks(data, start + body, start + size, depth + 1)?,
            )),
            4 | 5 => out.push(Node::Plane(kind, plane(data, start, size, body)?)),
            _ => {}
        }
        start += size;
        blocks += 1;
    }
    Ok(out)
}

/// Desentrelaza bloques de 16×8 bytes (`unswizzle`).
pub fn unswizzle(raw: &[u8], stride: usize, rows: usize) -> Vec<u8> {
    let mut linear = raw.to_vec();
    for y in 0..rows {
        for x in (0..stride).step_by(16) {
            let at = ((y / 8) * (stride / 16) + x / 16) * 128 + (y % 8) * 16;
            linear[y * stride + x..y * stride + x + 16].copy_from_slice(&raw[at..at + 16]);
        }
    }
    linear
}

/// Entrelaza (`swizzle`), inversa de [`unswizzle`].
pub fn swizzle(linear: &[u8], stride: usize, rows: usize) -> Vec<u8> {
    let mut output = linear.to_vec();
    for y in 0..rows {
        for x in (0..stride).step_by(16) {
            let at = ((y / 8) * (stride / 16) + x / 16) * 128 + (y % 8) * 16;
            output[at..at + 16].copy_from_slice(&linear[y * stride + x..y * stride + x + 16]);
        }
    }
    output
}

fn bits_per_pixel(format: u16) -> Option<usize> {
    Some(match format {
        0..=2 | 6 => 16,
        3 | 7 => 32,
        4 => 4,
        5 => 8,
        _ => return None,
    })
}

fn plane(data: &[u8], start: usize, size: usize, body: usize) -> Result<Plane, String> {
    let base = start + body;
    if base + 48 > start + size {
        return Err("Cabecera de imagen GIM truncada".into());
    }
    let field = |i: usize| u16le(data, base + i * 2) as usize;
    let (format, order, width, height, bpp, pitch) = (
        field(2) as u16,
        field(3),
        field(4),
        field(5),
        field(6),
        field(7),
    );
    let Some(bits) = bits_per_pixel(format) else {
        return Err(format!("Formato GIM no compatible: {format}"));
    };
    if width == 0 || height == 0 || width * height > MAX_PIXELS || order > 1 {
        return Err("Dimensiones u orden GIM inválidos".into());
    }
    if bpp != bits || pitch == 0 || pitch > 4096 || pitch & (pitch - 1) != 0 {
        return Err("Paso de fila GIM inválido".into());
    }
    let (plane_start, plane_end) = (u32le(data, base + 28), u32le(data, base + 32));
    if !(48 <= plane_start && plane_start <= plane_end && plane_end <= size - body) {
        return Err("Datos GIM fuera del bloque".into());
    }
    let row_bytes = (width * bits).div_ceil(8);
    let stride = row_bytes.div_ceil(pitch) * pitch;
    let rows = if order == 1 {
        height.div_ceil(8) * 8
    } else {
        height
    };
    let required = rows * stride;
    if required > MAX_BYTES || required > plane_end - plane_start {
        return Err("Datos de píxeles GIM truncados".into());
    }
    let mut pixels = data[base + plane_start..base + plane_start + required].to_vec();
    if order == 1 {
        if stride % 16 != 0 {
            return Err("Swizzle GIM requiere bloques de 16 bytes".into());
        }
        pixels = unswizzle(&pixels, stride, rows);
    }
    Ok(Plane {
        format,
        width,
        height,
        stride,
        pixels,
    })
}

/// `_color`: valor de píxel (formatos 0–3) a RGBA.
pub fn color(value: u32, format: u16) -> [u8; 4] {
    let expand5 = |v: u32| ((v << 3) | (v >> 2)) as u8;
    match format {
        0 => {
            let (r, g, b) = (value & 31, (value >> 5) & 63, (value >> 11) & 31);
            [expand5(r), ((g << 2) | (g >> 4)) as u8, expand5(b), 255]
        }
        1 => [
            expand5(value & 31),
            expand5((value >> 5) & 31),
            expand5((value >> 10) & 31),
            if value & 0x8000 != 0 { 255 } else { 0 },
        ],
        2 => [0, 4, 8, 12].map(|shift| (((value >> shift) & 15) * 17) as u8),
        _ => value.to_le_bytes(),
    }
}

fn read_le(bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(0, |acc, &b| (acc << 8) | b as u32)
}

/// `_palette`
pub fn palette(plane: &Plane) -> Result<Vec<[u8; 4]>, String> {
    if plane.format > 3 || plane.width * plane.height > 65536 {
        return Err("Paleta GIM no compatible".into());
    }
    let count = if plane.format == 3 { 4 } else { 2 };
    let mut colors = Vec::with_capacity(plane.width * plane.height);
    for y in 0..plane.height {
        for x in 0..plane.width {
            let at = y * plane.stride + x * count;
            colors.push(color(read_le(&plane.pixels[at..at + count]), plane.format));
        }
    }
    Ok(colors)
}

fn rgba(plane: &Plane, palette: Option<&[[u8; 4]]>) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(plane.width * plane.height * 4);
    for y in 0..plane.height {
        let row = &plane.pixels[y * plane.stride..(y + 1) * plane.stride];
        if plane.format == 3 {
            out.extend_from_slice(&row[..plane.width * 4]);
            continue;
        }
        for x in 0..plane.width {
            let pixel = if plane.format < 3 {
                color(read_le(&row[x * 2..x * 2 + 2]), plane.format)
            } else {
                let palette = palette
                    .filter(|p| !p.is_empty())
                    .ok_or("GIM indexado sin paleta")?;
                let index = match plane.format {
                    4 => ((row[x / 2] >> ((x % 2) * 4)) & 15) as usize,
                    f => {
                        let length = match f {
                            5 => 1,
                            6 => 2,
                            _ => 4,
                        };
                        read_le(&row[x * length..(x + 1) * length]) as usize
                    }
                };
                *palette.get(index).ok_or("Índice GIM fuera de la paleta")?
            };
            out.extend_from_slice(&pixel);
        }
    }
    Ok(out)
}

/// `rgba_png`: PNG RGBA de 8 bits, idéntico byte a byte al de Base.
pub fn rgba_png(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        let crc = crate::zlib::crc32(&out[start..], 0);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let mut rows = Vec::with_capacity(height * (width * 4 + 1));
    for y in 0..height {
        rows.push(0);
        rows.extend_from_slice(&rgba[y * width * 4..(y + 1) * width * 4]);
    }
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &crate::zlib::compress_level(&rows, 6));
    chunk(&mut out, b"IEND", b"");
    out
}

pub struct GimImage {
    pub width: usize,
    pub height: usize,
    pub png: Vec<u8>,
}

/// `decode_gim`: todas las imágenes del archivo, en orden.
pub fn decode_gim(data: &[u8]) -> Result<Vec<GimImage>, String> {
    let end = gim_end(data, 0).ok_or("Cabecera GIM inválida")?;
    let roots = chunks(data, 16, end, 0)?;
    fn pictures(nodes: &[Node], out: &mut Vec<GimImage>) -> Result<(), String> {
        for node in nodes {
            match node {
                Node::Group(3, body) => {
                    let palette = body
                        .iter()
                        .find_map(|n| match n {
                            Node::Plane(5, plane) => Some(palette(plane)),
                            _ => None,
                        })
                        .transpose()?;
                    for n in body {
                        if let Node::Plane(4, plane) = n {
                            let pixels = rgba(plane, palette.as_deref())?;
                            out.push(GimImage {
                                width: plane.width,
                                height: plane.height,
                                png: rgba_png(plane.width, plane.height, &pixels),
                            });
                        }
                    }
                }
                Node::Group(2, body) => pictures(body, out)?,
                _ => {}
            }
        }
        Ok(())
    }
    let mut images = Vec::new();
    pictures(&roots, &mut images)?;
    if images.is_empty() {
        return Err("GIM sin imagen".into());
    }
    Ok(images)
}
