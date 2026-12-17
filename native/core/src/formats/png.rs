//! A minimal PNG encoder (8-bit RGBA, unfiltered rows), for the preview pictures some formats carry.

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::{Compression, Crc};

const SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// Whether the bytes start like a PNG file and go on after the signature.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.len() > SIGNATURE.len() && bytes[..SIGNATURE.len()] == SIGNATURE
}

/// One chunk: length, four-letter type, data, and a CRC over type and data.
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

/// Encodes pixels given as red, green, blue, alpha bytes, row by row from the top.
///
/// Panics when the pixel data does not match the size, which is a mistake of the caller.
pub fn encode_png(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    assert!(rgba.len() == width * height * 4, "PNG pixel data does not match its size");
    let mut header = [0u8; 13];
    header[0..4].copy_from_slice(&(width as u32).to_be_bytes());
    header[4..8].copy_from_slice(&(height as u32).to_be_bytes());
    header[8] = 8; // bits per channel
    header[9] = 6; // colour type: RGB with alpha
                   // Every row starts with its filter type; 0 means the bytes are stored as they are.
    let mut rows = Vec::with_capacity((width * 4 + 1) * height);
    for y in 0..height {
        rows.push(0);
        rows.extend_from_slice(&rgba[y * width * 4..(y + 1) * width * 4]);
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(&rows).expect("writing to memory cannot fail");
    let packed = encoder.finish().expect("writing to memory cannot fail");

    let mut out = Vec::with_capacity(SIGNATURE.len() + 12 * 3 + header.len() + packed.len());
    out.extend_from_slice(&SIGNATURE);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &packed);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Encodes pixels given as 0xAARRGGBB numbers.
pub fn encode_png_from_argb(width: usize, height: usize, argb: &[i32]) -> Vec<u8> {
    let mut rgba = vec![0u8; width * height * 4];
    for (i, &p) in argb.iter().take(width * height).enumerate() {
        let p = p as u32;
        rgba[i * 4] = (p >> 16) as u8;
        rgba[i * 4 + 1] = (p >> 8) as u8;
        rgba[i * 4 + 2] = p as u8;
        rgba[i * 4 + 3] = (p >> 24) as u8;
    }
    encode_png(width, height, &rgba)
}

/// The picture a blueprint gets when the editor has none: a plain grey tile, 96 × 96 like Axiom's own.
pub fn placeholder_png() -> Vec<u8> {
    const SIDE: usize = 96;
    let rgba: Vec<u8> = [0x8a, 0x93, 0x9e, 0xff].iter().copied().cycle().take(SIDE * SIDE * 4).collect();
    encode_png(SIDE, SIDE, &rgba)
}
