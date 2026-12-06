//! Fixture generators. No binary fixtures are committed; every byte is built here.
//! Shared with other test crates via `#[path = "fixtures.rs"] mod fixtures;`.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, Frame, ImageEncoder, RgbaImage};

/// Solid-colour RGBA PNG.
pub fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let raw: Vec<u8> = (0..(w as usize * h as usize)).flat_map(|_| rgba).collect();
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&raw, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// Fully transparent PNG (red with alpha 0).
pub fn transparent_png(w: u32, h: u32) -> Vec<u8> {
    png(w, h, [255, 0, 0, 0])
}

/// Gradient RGB JPEG.
pub fn jpeg(w: u32, h: u32, quality: u8) -> Vec<u8> {
    let mut raw = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h {
        for x in 0..w {
            raw.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128]);
        }
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(&raw, w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

/// JPEG with an APP1 EXIF segment carrying only the orientation tag.
pub fn jpeg_with_orientation(w: u32, h: u32, orientation: u16) -> Vec<u8> {
    let base = jpeg(w, h, 80);
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II\x2A\x00\x08\x00\x00\x00"); // little endian, IFD at 8
    tiff.extend_from_slice(&1u16.to_le_bytes()); // one entry
    tiff.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
    tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_le_bytes()); // count
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0]); // value padding
    tiff.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    let seg_len = (payload.len() + 2) as u16;
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&base[2..]); // drop original SOI
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// Valid IHDR claiming `w`x`h` followed by a tiny (not decodable to that size) IDAT.
pub fn png_with_header_dims(w: u32, h: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 1x1 PNG whose zlib-compressed `iCCP` chunk inflates to `inflated_len` zero bytes.
pub fn png_with_big_iccp(inflated_len: usize) -> Vec<u8> {
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    let zeros = vec![0u8; 1 << 20];
    let mut left = inflated_len;
    while left > 0 {
        let n = left.min(zeros.len());
        enc.write_all(&zeros[..n]).unwrap();
        left -= n;
    }
    let mut iccp = b"x\0\0".to_vec(); // profile name, compression method 0
    iccp.extend_from_slice(&enc.finish().unwrap());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    chunk(&mut out, b"iCCP", &iccp);
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

/// PNG with an `acTL` chunk before IDAT (animated PNG header only).
pub fn apng_header(w: u32, h: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

/// GIF with `frames` solid-colour frames.
pub fn gif(w: u32, h: u32, frames: usize) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        for i in 0..frames {
            let c = (i * 40 % 256) as u8;
            let img = RgbaImage::from_pixel(w, h, image::Rgba([c, 10, 200, 255]));
            enc.encode_frame(Frame::new(img)).unwrap();
        }
    }
    out
}

fn riff_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(kind);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

/// Minimal animated WebP container: VP8X (animation flag), ANIM, no real frames.
/// Only the container header is meaningful; used for the animation scan and dims.
pub fn webp_animated_header(w: u32, h: u32) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    let mut vp8x = vec![0x02, 0, 0, 0]; // animation flag
    vp8x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
    vp8x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
    riff_chunk(&mut body, b"VP8X", &vp8x);
    riff_chunk(&mut body, b"ANIM", &[0, 0, 0, 0, 0, 0]);
    let mut anmf = vec![0u8; 16]; // frame x/y/size/duration/flags
    anmf.extend_from_slice(b"VP8L\0\0\0\0"); // empty image sub-chunk (container shape only)
    anmf[6..9].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
    anmf[9..12].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
    riff_chunk(&mut body, b"ANMF", &anmf);
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn bmff_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

/// AVIF skeleton: `ftyp` + `meta/iprp/ipco/ispe` (container only, no image data).
pub fn avif_with_ispe(w: u32, h: u32) -> Vec<u8> {
    let mut ispe = vec![0, 0, 0, 0];
    ispe.extend_from_slice(&w.to_be_bytes());
    ispe.extend_from_slice(&h.to_be_bytes());
    let ipco = bmff_box(b"ipco", &bmff_box(b"ispe", &ispe));
    let iprp = bmff_box(b"iprp", &ipco);
    let mut meta_payload = vec![0, 0, 0, 0];
    meta_payload.extend_from_slice(&iprp);
    let mut out = bmff_box(b"ftyp", b"avif\0\0\0\0avifmif1");
    out.extend_from_slice(&bmff_box(b"meta", &meta_payload));
    out
}

/// AVIF skeleton with `ftyp` and an empty `meta` (no `ispe`).
pub fn avif_without_ispe() -> Vec<u8> {
    let mut out = bmff_box(b"ftyp", b"avif\0\0\0\0avifmif1");
    out.extend_from_slice(&bmff_box(b"meta", &[0, 0, 0, 0]));
    out
}

fn ico_dir(entries: &[(u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len();
    for (w, h, data) in entries {
        out.extend_from_slice(&[*w, *h, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, _, data) in entries {
        out.extend_from_slice(data);
    }
    out
}

/// BITMAPINFOHEADER (40 bytes) with the given raw `biWidth` / `biHeight` (ICO doubles the
/// height for the AND mask; pass the doubled value).
pub fn bmp_info_header(bi_w: i32, bi_h: i32) -> Vec<u8> {
    let mut h = 40u32.to_le_bytes().to_vec();
    h.extend_from_slice(&bi_w.to_le_bytes());
    h.extend_from_slice(&bi_h.to_le_bytes());
    h.extend_from_slice(&[1, 0, 32, 0]); // planes, bpp
    h.extend_from_slice(&[0u8; 24]);
    h
}

/// ICO whose single entry is an embedded PNG (directory dims given, 0 means 256).
pub fn ico_with_png(dir_w: u8, dir_h: u8, png: &[u8]) -> Vec<u8> {
    ico_dir(&[(dir_w, dir_h, png.to_vec())])
}

/// ICO with honest BMP-style entries (header matches the directory; 0 means 256).
pub fn ico_bmp_style(sizes: &[(u8, u8)]) -> Vec<u8> {
    let entries: Vec<_> = sizes
        .iter()
        .map(|&(w, h)| {
            let (pw, ph) = (
                if w == 0 { 256 } else { i32::from(w) },
                if h == 0 { 256 } else { i32::from(h) },
            );
            (w, h, bmp_info_header(pw, ph * 2))
        })
        .collect();
    ico_dir(&entries)
}

/// ICO with BMP-style entries given as (dir_w, dir_h, bi_width, bi_height_doubled).
pub fn ico_bmp_raw(entries: &[(u8, u8, i32, i32)]) -> Vec<u8> {
    let e: Vec<_> = entries
        .iter()
        .map(|&(w, h, bw, bh)| (w, h, bmp_info_header(bw, bh)))
        .collect();
    ico_dir(&e)
}

/// ICO with `n` directory entries all pointing at one tiny BMP header.
pub fn ico_with_entries(n: usize) -> Vec<u8> {
    let entries: Vec<_> = (0..n)
        .map(|_| (16u8, 16u8, bmp_info_header(16, 32)))
        .collect();
    ico_dir(&entries)
}

/// ICO with a single entry whose data is `data` (for truncation tests).
pub fn ico_with_raw_entry(w: u8, h: u8, data: &[u8]) -> Vec<u8> {
    ico_dir(&[(w, h, data.to_vec())])
}
