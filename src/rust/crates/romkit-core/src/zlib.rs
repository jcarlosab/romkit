//! zlib de referencia (la misma implementación que usa Python), para que los PNG y
//! los flujos comprimidos que genera ROMKit coincidan byte a byte con Base.

use libz_sys as z;
use std::os::raw::c_int;

pub const Z_DEFAULT_STRATEGY: i32 = 0;
pub const Z_FILTERED: i32 = 1;
pub const Z_HUFFMAN_ONLY: i32 = 2;
pub const Z_RLE: i32 = 3;
pub const Z_FIXED: i32 = 4;

pub fn version() -> String {
    // SAFETY: zlibVersion devuelve una cadena estática terminada en NUL.
    unsafe { std::ffi::CStr::from_ptr(z::zlibVersion()) }
        .to_string_lossy()
        .into_owned()
}

/// `z_stream` con los punteros de asignación anulables, como en C (`Z_NULL` = asignador
/// por defecto). Misma disposición que `libz_sys::z_stream`.
#[repr(C)]
struct Stream {
    next_in: *const u8,
    avail_in: z::uInt,
    total_in: z::uLong,
    next_out: *mut u8,
    avail_out: z::uInt,
    total_out: z::uLong,
    msg: *const std::os::raw::c_char,
    state: *mut std::ffi::c_void,
    zalloc: Option<z::alloc_func>,
    zfree: Option<z::free_func>,
    opaque: z::voidpf,
    data_type: c_int,
    adler: z::uLong,
    reserved: z::uLong,
}

const _: () = assert!(std::mem::size_of::<Stream>() == std::mem::size_of::<z::z_stream>());

impl Stream {
    fn new() -> Self {
        Self {
            next_in: std::ptr::null(),
            avail_in: 0,
            total_in: 0,
            next_out: std::ptr::null_mut(),
            avail_out: 0,
            total_out: 0,
            msg: std::ptr::null(),
            state: std::ptr::null_mut(),
            zalloc: None,
            zfree: None,
            opaque: std::ptr::null_mut(),
            data_type: 0,
            adler: 0,
            reserved: 0,
        }
    }

    fn raw(&mut self) -> *mut z::z_stream {
        (self as *mut Stream).cast()
    }
}

/// `zlib.compressobj(level, DEFLATED, wbits, memlevel, strategy)` + `compress` + `flush`.
pub fn compress(data: &[u8], level: i32, wbits: i32, memlevel: i32, strategy: i32) -> Vec<u8> {
    let mut s = Stream::new();
    // SAFETY: inicialización estándar; los punteros de entrada y salida apuntan a
    // búferes vivos y de la longitud indicada durante cada llamada a deflate.
    unsafe {
        let rc = z::deflateInit2_(
            s.raw(),
            level,
            z::Z_DEFLATED,
            wbits,
            memlevel,
            strategy,
            z::zlibVersion(),
            std::mem::size_of::<z::z_stream>() as c_int,
        );
        assert_eq!(rc, z::Z_OK, "deflateInit2 falló");
        let bound = z::deflateBound(s.raw(), data.len() as z::uLong) as usize + 64;
        let mut out = vec![0u8; bound];
        s.next_in = data.as_ptr();
        s.avail_in = data.len() as z::uInt;
        s.next_out = out.as_mut_ptr();
        s.avail_out = out.len() as z::uInt;
        let rc = z::deflate(s.raw(), z::Z_FINISH);
        let written = s.total_out as usize;
        z::deflateEnd(s.raw());
        assert_eq!(rc, z::Z_STREAM_END, "deflate no terminó");
        out.truncate(written);
        out
    }
}

/// `zlib.compress(data, level)`
pub fn compress_level(data: &[u8], level: i32) -> Vec<u8> {
    compress(data, level, 15, 8, Z_DEFAULT_STRATEGY)
}

/// Resultado de `zlib.decompressobj(wbits).decompress(data, max_length)`.
pub struct Inflated {
    pub data: Vec<u8>,
    /// `decoder.eof`
    pub eof: bool,
    /// `decoder.unconsumed_tail` no vacío (quedó entrada sin procesar por el límite).
    pub unconsumed: bool,
    /// `decoder.unused_data`: bytes tras el final del flujo.
    pub unused: Vec<u8>,
}

/// Descomprime como mucho `max_length` bytes. `Err` equivale a `zlib.error`.
pub fn decompress(data: &[u8], wbits: i32, max_length: usize) -> Result<Inflated, String> {
    let mut s = Stream::new();
    let mut out = Vec::new();
    // SAFETY: igual que en `compress`; el búfer de salida crece fuera de las llamadas.
    unsafe {
        let rc = z::inflateInit2_(
            s.raw(),
            wbits,
            z::zlibVersion(),
            std::mem::size_of::<z::z_stream>() as c_int,
        );
        if rc != z::Z_OK {
            return Err("inflateInit2 falló".into());
        }
        s.next_in = data.as_ptr();
        s.avail_in = data.len() as z::uInt;
        let mut eof = false;
        loop {
            let room = (max_length - out.len()).min(1 << 20);
            if room == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + room, 0);
            s.next_out = out.as_mut_ptr().add(start);
            s.avail_out = room as z::uInt;
            let rc = z::inflate(s.raw(), z::Z_SYNC_FLUSH);
            out.truncate(start + room - s.avail_out as usize);
            match rc {
                z::Z_STREAM_END => {
                    eof = true;
                    break;
                }
                z::Z_OK => {}
                z::Z_BUF_ERROR if s.avail_in == 0 => break,
                _ => {
                    let message = if s.msg.is_null() {
                        format!("Error -{} while decompressing data", -rc)
                    } else {
                        format!(
                            "Error {rc} while decompressing data: {}",
                            std::ffi::CStr::from_ptr(s.msg).to_string_lossy()
                        )
                    };
                    z::inflateEnd(s.raw());
                    return Err(message);
                }
            }
            if s.avail_in == 0 && s.avail_out != 0 {
                break;
            }
        }
        let consumed = data.len() - s.avail_in as usize;
        z::inflateEnd(s.raw());
        let rest = &data[consumed..];
        Ok(Inflated {
            eof,
            unconsumed: !eof && !rest.is_empty(),
            unused: if eof { rest.to_vec() } else { Vec::new() },
            data: out,
        })
    }
}

/// `zlib.crc32(data, value)`
pub fn crc32(data: &[u8], value: u32) -> u32 {
    let mut crc = value as z::uLong;
    for part in data.chunks(1 << 30) {
        // SAFETY: puntero y longitud de un trozo válido del búfer.
        crc = unsafe { z::crc32(crc, part.as_ptr(), part.len() as z::uInt) };
    }
    crc as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_reports_tail() {
        let data = b"ROMKit ".repeat(1000);
        for strategy in [
            Z_DEFAULT_STRATEGY,
            Z_FILTERED,
            Z_RLE,
            Z_HUFFMAN_ONLY,
            Z_FIXED,
        ] {
            for wbits in [15, 31] {
                let packed = compress(&data, 9, wbits, 9, strategy);
                let out = decompress(&packed, wbits, usize::MAX).unwrap();
                assert!(out.eof && out.unused.is_empty() && out.data == data);
            }
        }
        let mut packed = compress_level(&data, 6);
        packed.extend_from_slice(b"\x01\x02");
        let out = decompress(&packed, 15, usize::MAX).unwrap();
        assert_eq!(out.unused, b"\x01\x02");
        let limited = decompress(&compress_level(&data, 6), 15, 10).unwrap();
        assert!(!limited.eof && limited.data.len() == 10);
        assert!(decompress(b"\x78\x9c\xff\xff", 15, 100).is_err());
    }
}
