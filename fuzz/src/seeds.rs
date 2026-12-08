//! Seed inputs generated in code (no binary files are committed). Used by `src/bin/seed.rs`
//! to fill `fuzz/corpus/<target>/` and by the smoke test as the base of its mutations.
//! This file must stay free of `crate::` paths (it is also `#[path]`-included).
#![allow(dead_code)]

use image_forge_core::{Format, Limits, Options, encode, prepare_rgba};

/// One seed input. `kind` tells the smoke test which focused mutators apply.
pub struct Seed {
    pub name: String,
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Raster,
    Gif,
    Ico,
    Svg,
    Json,
}

/// 24x16 gradient with a transparent corner, encoded in every writable format.
fn raster_seeds() -> Vec<Seed> {
    let (w, h) = (24u32, 16u32);
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let a = if x < 4 && y < 4 { 0 } else { 255 };
            rgba.extend_from_slice(&[(x * 10) as u8, (y * 15) as u8, 90, a]);
        }
    }
    let Ok(img) = prepare_rgba(rgba, w, h, &Options::default(), &Limits::default()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for f in Format::ALL.into_iter().filter(|f| f.core_writes()) {
        let opts = Options {
            target: f,
            ..Options::default()
        };
        if let Ok(bytes) = encode(&img, &opts) {
            let kind = match f {
                Format::Gif => Kind::Gif,
                Format::Ico => Kind::Ico,
                _ => Kind::Raster,
            };
            out.push(Seed {
                name: format!("tiny-{}", f.name()),
                kind,
                bytes,
            });
        }
    }
    out
}

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}
fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// ICO directory + entries (`(w, h, data)`).
fn ico_dir(entries: &[(u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&le16(entries.len() as u16));
    let mut offset = 6 + 16 * entries.len();
    for (w, h, data) in entries {
        out.extend_from_slice(&[*w, *h, 0, 0]);
        out.extend_from_slice(&le16(1));
        out.extend_from_slice(&le16(32));
        out.extend_from_slice(&le32(data.len() as u32));
        out.extend_from_slice(&le32(offset as u32));
        offset += data.len();
    }
    for (_, _, data) in entries {
        out.extend_from_slice(data);
    }
    out
}

/// BMP-in-ICO entry data: 32 bpp (or 8 bpp with a palette) XOR bitmap plus AND mask.
fn ico_bmp_data(w: u32, h: u32, bpp: u16) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&le32(40));
    d.extend_from_slice(&(w as i32).to_le_bytes());
    d.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    d.extend_from_slice(&le16(1));
    d.extend_from_slice(&le16(bpp));
    d.extend_from_slice(&[0; 24]);
    if bpp == 8 {
        for i in 0..=255u32 {
            d.extend_from_slice(&[i as u8, (255 - i) as u8, 7, 0]);
        }
        d.extend((0..w * h).map(|i| (i % 251) as u8));
    } else {
        for i in 0..w * h {
            d.extend_from_slice(&[(i % 256) as u8, 60, 200, 255]);
        }
    }
    let mask = w.div_ceil(32) * 4 * h;
    d.extend(std::iter::repeat_n(0x55u8, mask as usize));
    d
}

fn ico_seeds() -> Vec<Seed> {
    vec![
        Seed {
            name: "ico-bmp32".into(),
            kind: Kind::Ico,
            bytes: ico_dir(&[(8, 8, ico_bmp_data(8, 8, 32))]),
        },
        Seed {
            name: "ico-bmp8-two-entries".into(),
            kind: Kind::Ico,
            bytes: ico_dir(&[
                (4, 4, ico_bmp_data(4, 4, 8)),
                (8, 8, ico_bmp_data(8, 8, 32)),
            ]),
        },
    ]
}

fn gif_seeds() -> Vec<Seed> {
    // 1x1 screen, frame claims 1x1, minimal LZW data
    let mut g = b"GIF89a".to_vec();
    g.extend_from_slice(&[1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    g.extend_from_slice(&[0x21, 0xF9, 4, 0, 10, 0, 0, 0]); // graphic control
    g.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
    g.extend_from_slice(&[2, 2, 0x4C, 0x01, 0, 0x3B]);
    vec![Seed {
        name: "gif-1x1".into(),
        kind: Kind::Gif,
        bytes: g,
    }]
}

const SVG_NS: &str =
    "xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"";

fn svg_seeds() -> Vec<Seed> {
    let s = |name: &str, body: String| Seed {
        name: name.into(),
        kind: Kind::Svg,
        bytes: body.into_bytes(),
    };
    vec![
        s(
            "svg-basic",
            format!(
                "<svg {SVG_NS} width=\"64\" height=\"48\" viewBox=\"0 0 64 48\"><rect width=\"64\" height=\"48\" fill=\"#09c\"/><circle cx=\"32\" cy=\"24\" r=\"12\" fill=\"white\" stroke=\"black\"/></svg>"
            ),
        ),
        s(
            "svg-style-and-use",
            format!(
                "<svg {SVG_NS} viewBox=\"0 0 100 100\"><style>.a{{fill:red}} svg > .b{{fill:#00ff00;stroke:blue}} g rect:first-child{{opacity:.5}}</style>\
<defs><g id=\"g1\"><rect class=\"a\" width=\"10\" height=\"10\"/><rect class=\"b\" x=\"12\" width=\"10\" height=\"10\"/></g></defs>\
<use xlink:href=\"#g1\" x=\"5\" y=\"5\"/><use href=\"#g1\" x=\"40\" y=\"40\"/></svg>"
            ),
        ),
        s(
            "svg-gradient-filter-clip",
            format!(
                "<svg {SVG_NS} viewBox=\"0 0 50 50\"><defs><linearGradient id=\"l\"><stop offset=\"0\" stop-color=\"red\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient>\
<clipPath id=\"c\"><circle cx=\"25\" cy=\"25\" r=\"20\"/></clipPath><filter id=\"f\"><feGaussianBlur stdDeviation=\"2\"/><feOffset dx=\"1\" dy=\"1\"/></filter></defs>\
<rect width=\"50\" height=\"50\" fill=\"url(#l)\" clip-path=\"url(#c)\" filter=\"url(#f)\"/><path d=\"M5 5 L45 5 L25 45 Z\" stroke=\"black\" stroke-dasharray=\"3 2\" fill=\"none\"/></svg>"
            ),
        ),
        s(
            "svg-doctype-comment",
            format!(
                "<?xml version=\"1.0\"?><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"><!-- c --><svg {SVG_NS} width=\"10\" height=\"10\"><image width=\"10\" height=\"10\" href=\"data:image/png;base64,AAAA\"/></svg>"
            ),
        ),
    ]
}

fn json_seeds() -> Vec<Seed> {
    let s = |name: &str, body: &str| Seed {
        name: name.into(),
        kind: Kind::Json,
        bytes: body.as_bytes().to_vec(),
    };
    vec![
        s("events-empty", "[]"),
        s(
            "events-two",
            "[{\"src\":\"png\",\"dst\":\"webp\",\"ok\":true},{\"src\":\"JPG\",\"dst\":\"avif\",\"ok\":false}]",
        ),
        s(
            "events-aliases",
            "[{\"dst\":\"tif\",\"ok\":true,\"src\":\"svg\"},{\"src\":\"gif\",\"dst\":\"ico\",\"ok\":true}]",
        ),
        s("events-bad-shape", "[[\"png\",\"webp\",true]]"),
    ]
}

/// Image seeds (for `probe`, and for `convert` once prefixed with a mode byte).
pub fn image_seeds() -> Vec<Seed> {
    let mut v = raster_seeds();
    v.extend(ico_seeds());
    v.extend(gif_seeds());
    v.extend(svg_seeds());
    v
}

pub fn json_event_seeds() -> Vec<Seed> {
    json_seeds()
}

/// `(target, file name, bytes)` for every corpus file, as written by `src/bin/seed.rs`.
/// `convert` files carry a leading mode byte that selects the target format.
pub fn corpus_files() -> Vec<(&'static str, String, Vec<u8>)> {
    let mut out = Vec::new();
    for (i, s) in image_seeds().into_iter().enumerate() {
        out.push(("probe", s.name.clone(), s.bytes.clone()));
        let mut with_mode = vec![i as u8];
        with_mode.extend_from_slice(&s.bytes);
        out.push(("convert", s.name, with_mode));
    }
    for s in json_event_seeds() {
        out.push(("stats_parse_events", s.name, s.bytes));
    }
    out
}
