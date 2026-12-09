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

/// TIFF/EXIF body (no `Exif` prefix) with only the orientation tag, then `extra` bytes.
fn exif_tiff(orientation: u16, extra: &[u8]) -> Vec<u8> {
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II\x2A\x00\x08\x00\x00\x00"); // little endian, IFD at 8
    tiff.extend_from_slice(&1u16.to_le_bytes()); // one entry
    tiff.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
    tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_le_bytes()); // count
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0]); // value padding
    tiff.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    tiff.extend_from_slice(extra);
    tiff
}

/// Insert APPn segments right after the SOI of `jpeg`.
fn with_app_segments(jpeg: &[u8], segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    for (marker, payload) in segments {
        out.extend_from_slice(&[0xFF, *marker]);
        out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(payload);
    }
    out.extend_from_slice(&jpeg[2..]); // drop original SOI
    out
}

fn exif_app1(orientation: u16, extra: &[u8]) -> (u8, Vec<u8>) {
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&exif_tiff(orientation, extra));
    (0xE1, payload)
}

/// JPEG with an APP1 EXIF segment carrying only the orientation tag.
pub fn jpeg_with_orientation(w: u32, h: u32, orientation: u16) -> Vec<u8> {
    with_app_segments(&jpeg(w, h, 80), &[exif_app1(orientation, &[])])
}

/// Grey `w`x`h` JPEG with a red 8x8 block at the STORED top-left, plus EXIF orientation.
pub fn jpeg_marker_with_orientation(w: u32, h: u32, orientation: u16) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        if x < 8 && y < 8 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([128, 128, 128])
        }
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 95)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgb8)
        .unwrap();
    with_app_segments(&out, &[exif_app1(orientation, &[])])
}

const XMP: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" exif:GPSLatitude=\"48,51.5N\"/></rdf:RDF></x:xmpmeta>";

/// 32x16 JPEG carrying EXIF (with GPS text), XMP (APP1) and an ICC profile (APP2).
pub fn jpeg_with_all_metadata() -> Vec<u8> {
    let mut xmp = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    xmp.extend_from_slice(XMP.as_bytes());
    let mut icc = b"ICC_PROFILE\0\x01\x01".to_vec();
    icc.extend_from_slice(&icc_profile(P3_D50, 2.2));
    with_app_segments(
        &jpeg(32, 16, 85),
        &[exif_app1(1, b"GPSLatitude 48N"), (0xE1, xmp), (0xE2, icc)],
    )
}

/// 32x16 RGB PNG carrying iCCP, eXIf (with GPS text), iTXt XMP and tEXt.
pub fn png_with_all_metadata() -> Vec<u8> {
    let (w, h) = (32u32, 16u32);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let row: Vec<u8> = std::iter::once(0)
        .chain((0..w).flat_map(|x| [x as u8 * 8, 100, 50]))
        .collect();
    let mut iccp = b"P3\0\0".to_vec();
    iccp.extend_from_slice(&zlib(&icc_profile(P3_D50, 2.2)));
    let mut itxt = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
    itxt.extend_from_slice(XMP.as_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"iCCP", &iccp);
    chunk(&mut out, b"eXIf", &exif_tiff(1, b"GPSLatitude 48N"));
    chunk(&mut out, b"iTXt", &itxt);
    chunk(&mut out, b"tEXt", b"Comment\0GPS somewhere");
    chunk(&mut out, b"IDAT", &zlib(&row.repeat(h as usize)));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// GIF with a 1x1 logical screen whose first image descriptor claims `w`x`h`
/// (truncated image data).
pub fn gif_with_big_frame(w: u16, h: u16) -> Vec<u8> {
    let mut g = b"GIF89a".to_vec();
    g.extend_from_slice(&[1, 0, 1, 0, 0x80, 0, 0]);
    g.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
    g.push(0x2C);
    g.extend_from_slice(&[0, 0, 0, 0]);
    g.extend_from_slice(&w.to_le_bytes());
    g.extend_from_slice(&h.to_le_bytes());
    g.push(0);
    g.extend_from_slice(&[2, 2, 0x4C, 0x01, 0, 0x3B]);
    g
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

fn zlib(data: &[u8]) -> Vec<u8> {
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// 1x1 RGB PNG (pixel 10,20,30) whose zlib-compressed `iCCP` chunk inflates to
/// `inflated_len` zero bytes. The IDAT is valid, so the image itself decodes.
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
    chunk(&mut out, b"IDAT", &zlib(&[0, 10, 20, 30]));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// RGB8 PNG filled with `rgb`, carrying `profile` in an `iCCP` chunk.
pub fn png_with_iccp(w: u32, h: u32, rgb: [u8; 3], profile: &[u8]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let row: Vec<u8> = std::iter::once(0).chain((0..w).flat_map(|_| rgb)).collect();
    let raw = row.repeat(h as usize);
    let mut iccp = b"P3\0\0".to_vec();
    iccp.extend_from_slice(&zlib(profile));
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"iCCP", &iccp);
    chunk(&mut out, b"IDAT", &zlib(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// PNG with a `tEXt` chunk carrying `text` and a corrupt IDAT.
pub fn png_with_text_and_bad_idat(text: &str) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0]);
    let mut t = b"Comment\0".to_vec();
    t.extend_from_slice(text.as_bytes());
    chunk(&mut out, b"tEXt", &t);
    let mut idat = vec![0x78, 0x9C];
    idat.extend_from_slice(text.as_bytes());
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Small JPEG whose SOF0 segment is patched to claim `w`x`h`.
pub fn jpeg_with_sof_dims(w: u16, h: u16) -> Vec<u8> {
    let mut out = jpeg(16, 16, 80);
    let at = out
        .windows(2)
        .position(|m| m == [0xFF, 0xC0])
        .expect("baseline SOF0");
    out[at + 5..at + 7].copy_from_slice(&h.to_be_bytes());
    out[at + 7..at + 9].copy_from_slice(&w.to_be_bytes());
    out
}

/// Horizontal RGBA gradient (opaque) as raw pixels.
pub fn gradient(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([
            (x * 255 / w.max(1)) as u8,
            (y * 255 / h.max(1)) as u8,
            90,
            255,
        ])
    })
}

/// PNG-encoded RGBA image.
pub fn png_of(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}

/// Minimal ICC v2 RGB display profile with the given D50 colorants and a gamma curve.
pub fn icc_profile(colorants: [[f64; 3]; 3], gamma: f64) -> Vec<u8> {
    fn s15(v: f64) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }
    fn xyz(v: [f64; 3]) -> Vec<u8> {
        let mut t = b"XYZ \0\0\0\0".to_vec();
        for c in v {
            t.extend_from_slice(&s15(c));
        }
        t
    }
    let mut curv = b"curv\0\0\0\0".to_vec();
    curv.extend_from_slice(&1u32.to_be_bytes());
    curv.extend_from_slice(&((gamma * 256.0).round() as u16).to_be_bytes());
    curv.extend_from_slice(&[0, 0]); // pad to 4
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"rXYZ", xyz(colorants[0])),
        (b"gXYZ", xyz(colorants[1])),
        (b"bXYZ", xyz(colorants[2])),
        (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
        (b"rTRC", curv.clone()),
        (b"gTRC", curv.clone()),
        (b"bTRC", curv),
    ];
    let table_len = 4 + 12 * tags.len();
    let mut offset = 128 + table_len;
    let mut table = (tags.len() as u32).to_be_bytes().to_vec();
    let mut data = Vec::new();
    for (sig, body) in &tags {
        table.extend_from_slice(*sig);
        table.extend_from_slice(&(offset as u32).to_be_bytes());
        table.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(body);
        offset += body.len();
    }
    let total = 128 + table.len() + data.len();
    let mut h = vec![0u8; 128];
    h[0..4].copy_from_slice(&(total as u32).to_be_bytes());
    h[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
    h[12..16].copy_from_slice(b"mntr");
    h[16..20].copy_from_slice(b"RGB ");
    h[20..24].copy_from_slice(b"XYZ ");
    h[36..40].copy_from_slice(b"acsp");
    for (i, c) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        h[68 + i * 4..72 + i * 4].copy_from_slice(&s15(c));
    }
    h.extend_from_slice(&table);
    h.extend_from_slice(&data);
    h
}

/// Display P3 colorants adapted to D50 (as in common Display P3 profiles).
pub const P3_D50: [[f64; 3]; 3] = [
    [0.515102, 0.241196, -0.001053],
    [0.291965, 0.692245, 0.041885],
    [0.157153, 0.066561, 0.784073],
];

/// ICO with one 32bpp BMP entry: `w`x`h` pixels of `bgra`, AND mask bit set for (0,0).
pub fn ico_bmp32(w: u32, h: u32, bgra: [u8; 4]) -> Vec<u8> {
    let mut data = bmp_info_header(w as i32, (h * 2) as i32);
    for _ in 0..w * h {
        data.extend_from_slice(&bgra);
    }
    let mask_stride = w.div_ceil(32) * 4;
    for row in 0..h {
        let mut line = vec![0u8; mask_stride as usize];
        if row == h - 1 {
            line[0] = 0x80; // bottom-up: last stored row is the top row
        }
        data.extend_from_slice(&line);
    }
    ico_dir(&[(w as u8, h as u8, data)])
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

/// The reviewer's measured reproducers (round-3 re-review). Each made simplecss see far
/// more declarations than the strict parser counted (`!` and `*` end a value in
/// simplecss, function skipping crosses `}`, a quote inside `url(...)` re-synchronises
/// strings). Every one must be refused by the pre-pass, before usvg builds a tree. The
/// 100k-element variants are scaled to 20k so the debug-build XML parse stays fast; the
/// element count does not change why they are refused.
pub fn value_desync_reproducers() -> Vec<(&'static str, String)> {
    let doc = |style: String, elems: usize| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><style>{style}</style>{}</svg>",
            "<g/>".repeat(elems)
        )
    };
    let quote_part = format!(";x:\"!{}fill:red\"", "fill:red!".repeat(112));
    vec![
        (
            "bang 28k, 10k g",
            doc(format!("*{{{}}}", "fill:red!".repeat(28_000)), 10_000),
        ),
        (
            "bang 28k, 20k g (measured with 100k)",
            doc(format!("*{{{}}}", "fill:red!".repeat(28_000)), 20_000),
        ),
        (
            "bang important 10k, 10k g",
            doc(
                format!("*{{{}}}", "fill:red!important ".repeat(10_000)),
                10_000,
            ),
        ),
        (
            "ie star 10k, 10k g",
            doc(
                format!("*{{fill:red {}}}", "*fill:red ".repeat(10_000)),
                10_000,
            ),
        ),
        (
            "bang font 5k, 10k g",
            doc(format!("*{{{}}}", "font:1px a!".repeat(5_000)), 10_000),
        ),
        (
            "bang clone 500 x 20k",
            doc(
                format!("{}*{{{}}}", "*,".repeat(499), "fill:red!".repeat(20_000)),
                1,
            ),
        ),
        (
            "bang clone 1999 x 27k",
            doc(
                format!("{}*{{{}}}", "*,".repeat(1998), "fill:red!".repeat(27_000)),
                1,
            ),
        ),
        (
            "function across rules, 10k g",
            doc(
                format!("*{{a:f(}}#i{{b:c);{}}}", "fill:red;".repeat(1998)),
                10_000,
            ),
        ),
        (
            "function across rules, 20k g (measured with 100k)",
            doc(
                format!("*{{a:f(}}#i{{b:c);{}}}", "fill:red;".repeat(1998)),
                20_000,
            ),
        ),
        (
            "function across rules, font, 20k g (measured with 100k)",
            doc(
                format!("*{{a:f(}}#i{{b:c);{}}}", "font:1px a;".repeat(1998)),
                20_000,
            ),
        ),
        (
            "quote inside url(), 10k g",
            doc(
                format!("*{{fill:url(\"a)\"){}}}", quote_part.repeat(200)),
                10_000,
            ),
        ),
    ]
}

/// 55 distinct presentation properties: usvg keeps one owned attribute per property and
/// element, so `*{...}` with all of them costs memory per element.
pub const DISTINCT_PROPS: [&str; 55] = [
    "fill",
    "stroke",
    "opacity",
    "fill-opacity",
    "stroke-opacity",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "color",
    "display",
    "visibility",
    "fill-rule",
    "clip-rule",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "font-variant",
    "font-stretch",
    "letter-spacing",
    "word-spacing",
    "text-anchor",
    "text-decoration",
    "dominant-baseline",
    "alignment-baseline",
    "baseline-shift",
    "direction",
    "writing-mode",
    "stop-color",
    "stop-opacity",
    "flood-color",
    "flood-opacity",
    "lighting-color",
    "color-interpolation-filters",
    "color-interpolation",
    "shape-rendering",
    "text-rendering",
    "image-rendering",
    "mix-blend-mode",
    "isolation",
    "overflow",
    "paint-order",
    "mask",
    "clip-path",
    "filter",
    "marker-start",
    "marker-mid",
    "marker-end",
    "transform",
    "font-kerning",
    "font-size-adjust",
    "unicode-bidi",
];

/// `*{p:1;...}` over the first `n` distinct properties, on `elems` empty groups.
pub fn distinct_attrs_svg(n: usize, elems: usize) -> String {
    let decls: String = DISTINCT_PROPS
        .iter()
        .take(n)
        .map(|p| format!("{p}:1;"))
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><style>*{{{decls}}}</style>{}</svg>",
        "<g/>".repeat(elems)
    )
}

/// The round-4 re-review reproducers: few XML elements, but every `<use>` makes usvg
/// parse the linked subtree again and apply the style sheet to every copy.
pub fn use_amplification_reproducers() -> Vec<(&'static str, String)> {
    let doc = |decls: String, inner: usize, uses: usize| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 100 100\"><style>*{{{decls}}}</style><defs><g id=\"a\">{}</g></defs>{}</svg>",
            "<g/>".repeat(inner),
            "<use xlink:href=\"#a\"/>".repeat(uses)
        )
    };
    let distinct: String = DISTINCT_PROPS
        .iter()
        .take(45)
        .map(|p| format!("{p}:1;"))
        .collect();
    vec![
        (
            "useamp_fill: 4000 decls, 2000 g, 198 use",
            doc("fill:red;".repeat(4000), 2000, 198),
        ),
        (
            "h11: 3990 decls, 2400 g, 10 use",
            doc("fill:red;".repeat(3990), 2400, 10),
        ),
        (
            "useamp_font: 150 font, 2000 g, 198 use",
            doc("font:1px a;".repeat(150), 2000, 198),
        ),
        ("h12: 45 distinct, 4000 g, 97 use", doc(distinct, 4000, 97)),
    ]
}

/// Found while fixing round 5: usvg copies every attribute (and re-splits every `style`
/// attribute) for each `<use>` copy, and simplecss computes a row/column from the start
/// of the text for every unitless number, so long number lists are quadratic.
pub fn attribute_and_position_reproducers() -> Vec<(&'static str, String, &'static str)> {
    let h = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 100 100\">";
    let props = &DISTINCT_PROPS[..45];
    let attrs: String = props.iter().map(|p| format!(" {p}=\"1\"")).collect();
    let style: String = props.iter().map(|p| format!("{p}:1;")).collect();
    let used = |el: String| {
        format!(
            "{h}<defs><g id=\"a\">{}</g></defs>{}</svg>",
            el.repeat(1990),
            "<use xlink:href=\"#a\"/>".repeat(199)
        )
    };
    vec![
        (
            "use copies of 45 xml attributes",
            used(format!("<g{attrs}/>")),
            "svg too complex",
        ),
        (
            "use copies of a 45-declaration style attribute",
            used(format!("<g style=\"{style}\"/>")),
            "svg too complex",
        ),
        (
            "sheet with 100k unitless numbers",
            format!(
                "{h}<style>*{{stroke-dasharray:{}}}</style><g/></svg>",
                "1 ".repeat(100_000)
            ),
            "svg stylesheet too complex",
        ),
        (
            "sheet with 50k hex colours",
            format!(
                "{h}<style>*{{fill:{}}}</style><g/></svg>",
                "#1a ".repeat(50_000)
            ),
            "svg stylesheet too complex",
        ),
        (
            "style attribute with 400k unitless numbers",
            format!(
                "{h}<g style=\"stroke-dasharray:{}\"/></svg>",
                "1 ".repeat(400_000)
            ),
            "svg stylesheet too complex",
        ),
    ]
}

/// The round-5 re-review reproducers (scaled where the original file was large): href
/// ids that only svgtypes reads (TAB, CR, LF, NBSP), text copied per `<use>` and per
/// `<tref>`, long declaration values copied per element instance, and path data copied
/// per `<use>`. Each entry: name, document, expected fixed message.
pub fn round6_reproducers() -> Vec<(&'static str, String, &'static str)> {
    let h = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 100 100\">";
    let a = |n: usize| "a".repeat(n);
    let uses = |id: &str, n: usize| format!("<use href=\"#{id}\"/>").repeat(n);
    let rects = |n: usize| "<rect width='1' height='1'/>".repeat(n);
    let chain = |n: usize| "<g>".repeat(n);
    let unchain = |n: usize| "</g>".repeat(n);
    vec![
        // N1: `href="#a&#9;"` links to `id="a&#9;"` in usvg, not to `id="a"`
        (
            "v34 tab href, descendant selectors on deep copies",
            format!(
                "{h}<style>nope * * *{{fill:red}}</style><g id='a'/><defs>{}<g id='a&#9;'>{}</g>{}</defs>{}</svg>",
                chain(118),
                rects(100),
                unchain(118),
                "<use href='#a&#9;'/>".repeat(200)
            ),
            "svg stylesheet too complex",
        ),
        (
            "v31 tab href, nested copies",
            format!(
                "{h}<style>*{{fill:red;stroke:blue;stroke-width:2;opacity:.5;font:1px a}}</style><defs><g id='a'/><g id='a&#9;'>{}</g><g id='b'/><g id='b&#9;'>{}</g></defs>{}</svg>",
                rects(500),
                "<use href='#a&#9;'/>".repeat(30),
                "<use href='#b&#9;'/>".repeat(30)
            ),
            "svg stylesheet too complex",
        ),
        (
            "v29 tab href, plain",
            format!(
                "{h}<defs><g id='a'/><g id='a&#9;'>{}</g></defs>{}</svg>",
                rects(2000),
                "<use href='#a&#9;'/>".repeat(999)
            ),
            "svg too complex",
        ),
        (
            "LF, CR and NBSP in ids",
            format!(
                "{h}<defs><g id='a'/><g id='a&#10;'>{r}</g><g id='a&#13;'>{r}</g><g id='a\u{a0}'>{r}</g></defs>{}{}{}</svg>",
                "<use href='#a&#10;'/>".repeat(300),
                "<use href='#a&#13;'/>".repeat(300),
                "<use href='#a\u{a0}'/>".repeat(300),
                r = rects(1000)
            ),
            "svg too complex",
        ),
        // N3: text copied per `<use>` / `<tref>`
        (
            "v20 use of a text with 50 tref",
            format!(
                "{h}<defs><text id=\"t\">{}</text><text id=\"u\">{}</text></defs>{}</svg>",
                a(100_000),
                "<tref xlink:href=\"#t\"/>".repeat(50),
                uses("u", 999)
            ),
            "svg too complex",
        ),
        (
            "v25 use of a text with 50 tref of 20 KB",
            format!(
                "{h}<defs><text id=\"t\">{}</text><text id=\"u\">{}</text></defs>{}</svg>",
                a(20_000),
                "<tref xlink:href=\"#t\"/>".repeat(50),
                uses("u", 999)
            ),
            "svg too complex",
        ),
        // usvg >= 0.49 (SVG 2): an unprefixed `href` wins over `xlink:href`. The bound must hold for
        // whichever of the two a tref follows, so the big target hides behind the unprefixed one here.
        (
            "v35 tref with both href and xlink:href (unprefixed one is the big text)",
            format!(
                "{h}<defs><text id=\"t\">{}</text><text id=\"s\">a</text><text id=\"u\">{}</text></defs>{}</svg>",
                a(20_000),
                "<tref xlink:href=\"#s\" href=\"#t\"/>".repeat(50),
                uses("u", 1)
            ),
            "svg too complex",
        ),
        (
            "v06 text x 999 use (scaled to 100 KB)",
            format!(
                "{h}<defs><text id=\"t\">{}</text></defs>{}</svg>",
                a(100_000),
                uses("t", 999)
            ),
            "svg too complex",
        ),
        (
            "v24 tref x 400 (scaled to 100 KB)",
            format!(
                "{h}<defs><text id=\"t\">{}</text></defs><text>{}</text></svg>",
                a(100_000),
                "<tref xlink:href=\"#t\"/>".repeat(400)
            ),
            "svg too complex",
        ),
        (
            "v23 tref scans (scaled to 2000 tref)",
            format!(
                "{h}<text>{}</text><text id='t'>a</text></svg>",
                "<tref xlink:href='#t'/>".repeat(2000)
            ),
            "svg too complex",
        ),
        // N2: declaration values copied per element instance
        (
            "v01 sheet value of 250 KB on 4000 g",
            format!(
                "{h}<style>*{{fill:{}}}</style>{}</svg>",
                a(250_000),
                "<g/>".repeat(4000)
            ),
            "svg stylesheet too complex",
        ),
        (
            "v03 font-family of 250 KB on 2000 g",
            format!(
                "{h}<style>*{{font-family:{}}}</style>{}</svg>",
                a(250_000),
                "<g/>".repeat(2000)
            ),
            "svg stylesheet too complex",
        ),
        (
            "v27 sheet value of 250 KB on 8000 g",
            format!(
                "{h}<style>*{{fill:{}}}</style>{}</svg>",
                a(250_000),
                "<g/>".repeat(8000)
            ),
            "svg stylesheet too complex",
        ),
        (
            "v26 inline style value x 600 use (scaled to 400 KB)",
            format!(
                "{h}<defs><g id=\"a\" style=\"fill:{}\"/></defs>{}</svg>",
                a(400_000),
                uses("a", 600)
            ),
            "svg too complex",
        ),
        // roxmltree >= 0.21 matches attribute names in any namespace, and usvg reads the first `style` it
        // finds (and the SVG-namespaced `d`), so the cost model has to count those, not just plain ones.
        (
            "v36 namespaced style value x 600 use (scaled to 400 KB)",
            format!(
                "{h}<defs><g id=\"a\" xmlns:n=\"urn:x\" n:style=\"fill:{}\" style=\"fill:red\"/></defs>{}</svg>",
                a(400_000),
                uses("a", 600)
            ),
            "svg too complex",
        ),
        (
            "v37 svg-namespaced path data x 300 use (scaled to 200 KB)",
            format!(
                "{h}<defs><path id=\"p\" xmlns:s=\"http://www.w3.org/2000/svg\" s:d=\"M0 0{}\"/></defs>{}</svg>",
                " 1 1".repeat(50_000),
                uses("p", 300)
            ),
            "svg too complex",
        ),
        // N4: path data copied per `<use>`
        (
            "v28 path x 300 use (scaled to 200 KB)",
            format!(
                "{h}<defs><path id=\"p\" d=\"M0 0{}\"/></defs>{}</svg>",
                " 1 1".repeat(50_000),
                uses("p", 300)
            ),
            "svg too complex",
        ),
        (
            "v10 path x 999 use (scaled to 100 KB)",
            format!(
                "{h}<defs><path id=\"p\" d=\"M0 0{}\"/></defs>{}</svg>",
                " 1 1".repeat(25_000),
                uses("p", 999)
            ),
            "svg too complex",
        ),
    ]
}

/// The reviewer's svgo-style icon sprite: 500 symbols of 3 shapes, 500 `<use>`.
pub fn icon_sprite(with_style: bool) -> String {
    let sym: String = (0..500)
        .map(|i| format!("<symbol id=\"i{i}\" viewBox=\"0 0 24 24\"><path d=\"M{} 2l10 10-10 10z\"/><path d=\"M2 2h20v2H2z\" class=\"a\"/><circle cx=\"12\" cy=\"12\" r=\"3\" class=\"b\"/></symbol>", i % 20))
        .collect();
    let uses: String = (0..500)
        .map(|i| {
            format!(
                "<use href=\"#i{i}\" x=\"{}\" y=\"{}\" width=\"24\" height=\"24\"/>",
                (i % 40) * 25,
                (i / 40) * 25
            )
        })
        .collect();
    let style = if with_style {
        "<style>.a{fill:#333}.b{fill:#e44;stroke:#fff;stroke-width:1}</style>"
    } else {
        ""
    };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 1000\">{style}<defs>{sym}</defs>{uses}</svg>"
    )
}

/// Close-out reproducers (round-6 re-review), scaled down: links whose target usvg's
/// svgtree id map resolves differently from the pre-pass (duplicate ids, `xml:id`,
/// `xlink:id`, an unknown element holding the id first, namespaced `href`) and `url (...)`
/// with whitespace in filter lists. All must be refused with "svg too complex".
pub fn closeout_reproducers() -> Vec<(&'static str, String)> {
    let h = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:s=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 1000 1000\">";
    let marker_body = "<rect width=\"1\" height=\"1\"/>".repeat(50);
    let path = |attr: &str| {
        format!(
            "<path d=\"M0 0{}\" stroke=\"black\" {attr}/>",
            "h1".repeat(2000)
        )
    };
    let rects = |attr: &str| {
        (0..400)
            .map(|i| {
                format!(
                    "<rect x=\"{}\" y=\"{}\" width=\"10\" height=\"10\" {attr}/>",
                    i % 100 * 10,
                    i / 100 * 10
                )
            })
            .collect::<String>()
    };
    let body = "<rect width=\"1\" height=\"1\"/>".repeat(100);
    let fe = format!(
        "<defs><g id=\"g\">{body}</g><filter id=\"f\"><feImage href=\"#g\"/></filter></defs>"
    );
    let mid = path("marker-mid=\"url(#m)\"");
    vec![
        (
            "n01 duplicate id, marker",
            format!(
                "{h}<rect id=\"m\" width=\"1\" height=\"1\"/><defs><marker id=\"m\" overflow=\"visible\">{marker_body}</marker></defs>{mid}</svg>"
            ),
        ),
        (
            "n02 xml:id marker",
            format!(
                "{h}<defs><marker xml:id=\"m\" overflow=\"visible\">{marker_body}</marker></defs>{mid}</svg>"
            ),
        ),
        (
            "n03 unknown element holds the id first",
            format!(
                "{h}<foo id=\"m\"/><defs><marker id=\"m\" overflow=\"visible\">{marker_body}</marker></defs>{mid}</svg>"
            ),
        ),
        (
            "n04 xlink:id marker",
            format!(
                "{h}<defs><marker xlink:id=\"m\" overflow=\"visible\">{marker_body}</marker></defs>{mid}</svg>"
            ),
        ),
        (
            "n05 xml:id and id",
            format!(
                "{h}<defs><marker xml:id=\"m\" id=\"z\" overflow=\"visible\">{marker_body}</marker></defs>{mid}</svg>"
            ),
        ),
        (
            "n06 duplicate id, marker from a style sheet",
            format!(
                "{h}<style>path{{marker:url(#m)}}</style><rect id=\"m\" width=\"1\" height=\"1\"/><defs><marker id=\"m\" overflow=\"visible\">{marker_body}</marker></defs>{}</svg>",
                path("")
            ),
        ),
        (
            "n07 duplicate id, pattern",
            format!(
                "{h}<rect id=\"p\" width=\"1\" height=\"1\"/><defs><pattern id=\"p\" width=\"1\" height=\"1\">{body}</pattern></defs>{}</svg>",
                rects("fill=\"url(#p)\"")
            ),
        ),
        (
            "n10 xml:id group via feImage",
            format!(
                "{h}<g xml:id=\"g\">{body}</g><filter id=\"f\"><feImage href=\"#g\"/></filter>{}</svg>",
                rects("filter=\"url(#f)\"")
            ),
        ),
        (
            "n18 filter url (#f)",
            format!("{h}{fe}{}</svg>", rects("filter=\"url (#f)\"")),
        ),
        (
            "n19 filter url<TAB>(#f)",
            format!("{h}{fe}{}</svg>", rects("filter=\"url&#9;(#f)\"")),
        ),
        (
            "n20 filter url (#f) in a style sheet",
            format!(
                "{h}<style>rect{{filter:url (#f)}}</style>{fe}{}</svg>",
                rects("")
            ),
        ),
        (
            "n21 feImage s:href",
            format!(
                "{h}<defs><g id=\"g\">{body}</g><filter id=\"f\"><feImage s:href=\"#g\"/></filter></defs>{}</svg>",
                rects("filter=\"url(#f)\"")
            ),
        ),
        (
            "n22 feImage xml:href",
            format!(
                "{h}<defs><g id=\"g\">{body}</g><filter id=\"f\"><feImage xml:href=\"#g\"/></filter></defs>{}</svg>",
                rects("filter=\"url(#f)\"")
            ),
        ),
        (
            "n23 pattern s:href",
            format!(
                "{h}<defs><pattern id=\"h\" width=\"1\" height=\"1\">{body}</pattern><pattern id=\"p\" s:href=\"#h\"/></defs>{}</svg>",
                rects("fill=\"url(#p)\"")
            ),
        ),
    ]
}

/// A pretty-printed group of 300 paths used 600 times: the whitespace between elements
/// is never copied by usvg, so it must not be charged as text.
pub fn pretty_group_use() -> String {
    let paths: String = (0..300)
        .map(|i| format!("            <path d=\"M{i} 0h1v1z\"/>\n"))
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 1000\">\n<defs>\n<g id=\"g\">\n{paths}</g>\n</defs>\n{}</svg>",
        "<use href=\"#g\"/>\n".repeat(600)
    )
}
