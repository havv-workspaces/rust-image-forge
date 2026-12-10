//! Non-destructive edit recipe and its reference implementation (the export path).
//!
//! A [`Recipe`] is plain data (it is stored on the user's device and sent with a conversion request); [`apply`]
//! and [`apply_rgba8`] turn it into pixels. Order: crop, rotate, flip (geometry, exact on integers), then in
//! linear light exposure, contrast, temperature, saturation, and last the tone curve (applied to the
//! sRGB-encoded value, as editors do). Alpha is never touched. Every input is clamped, never rejected: an
//! out-of-range or non-finite value is brought into range, a crop is shrunk to the image and is at least 1x1.

use image::imageops;
use image::{ImageBuffer, Pixel, Rgba, Rgba32FImage, RgbaImage};

use crate::wide::Rgba16Image;
use serde::{Deserialize, Serialize};

/// A rectangle in source pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Most curve points accepted (more makes the whole curve unusable, so it is ignored).
pub const MAX_CURVE_POINTS: usize = 16;

/// The edits of one picture. Missing fields take their defaults, so an older stored recipe still loads.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Recipe {
    /// Schema version.
    pub v: u8,
    pub crop: Option<Rect>,
    /// Clockwise quarter turns in degrees: 0, 90, 180 or 270.
    pub rotate: u16,
    pub flip_h: bool,
    pub flip_v: bool,
    /// -3..=3 EV.
    pub exposure: f32,
    /// -1..=1.
    pub contrast: f32,
    /// -1..=1 (-1 is grey).
    pub saturation: f32,
    /// -1..=1 (positive is warmer).
    pub temperature: f32,
    /// Tone curve points (input, output) in 0..=1; fewer than two usable points means no curve.
    pub curve: Vec<(f32, f32)>,
}

impl Default for Recipe {
    fn default() -> Self {
        Self {
            v: 1,
            crop: None,
            rotate: 0,
            flip_h: false,
            flip_v: false,
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            curve: Vec::new(),
        }
    }
}

fn clamp_finite(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { 0.0 }
}

/// Sorted, in-range points with strictly increasing x; `None` when the curve is unusable or the identity.
fn clean_curve(points: &[(f32, f32)]) -> Option<Vec<(f32, f32)>> {
    if points.len() < 2 || points.len() > MAX_CURVE_POINTS {
        return None;
    }
    if points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return None;
    }
    let mut p: Vec<(f32, f32)> = points
        .iter()
        .map(|&(x, y)| (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)))
        .collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    if p.windows(2).any(|w| w[1].0 <= w[0].0) {
        return None;
    }
    if p.len() == 2 && p[0] == (0.0, 0.0) && p[1] == (1.0, 1.0) {
        return None; // a straight line from corner to corner
    }
    Some(p)
}

impl Recipe {
    /// The same recipe with every value brought into its range (non-finite becomes 0, unusable curve dropped).
    #[must_use]
    pub fn sanitised(&self) -> Self {
        Self {
            v: self.v,
            crop: self.crop,
            rotate: if self.rotate.is_multiple_of(90) {
                self.rotate % 360
            } else {
                0
            },
            flip_h: self.flip_h,
            flip_v: self.flip_v,
            exposure: clamp_finite(self.exposure, -3.0, 3.0),
            contrast: clamp_finite(self.contrast, -1.0, 1.0),
            saturation: clamp_finite(self.saturation, -1.0, 1.0),
            temperature: clamp_finite(self.temperature, -1.0, 1.0),
            curve: clean_curve(&self.curve).unwrap_or_default(),
        }
    }

    fn has_geometry(&self) -> bool {
        self.crop.is_some() || self.rotate != 0 || self.flip_h || self.flip_v
    }

    fn has_colour(&self) -> bool {
        self.exposure != 0.0
            || self.contrast != 0.0
            || self.saturation != 0.0
            || self.temperature != 0.0
            || !self.curve.is_empty()
    }

    /// Size after the crop (before rotation, which only swaps the sides): the crop clamped to a `w` x `h` image,
    /// at least 1x1. Everything else in a recipe keeps the pixel count.
    pub fn cropped_size(&self, w: u32, h: u32) -> (u32, u32) {
        match self.crop {
            Some(c) if w > 0 && h > 0 => {
                let (x, y) = (c.x.min(w - 1), c.y.min(h - 1));
                (c.w.clamp(1, w - x), c.h.clamp(1, h - y))
            }
            _ => (w, h),
        }
    }

    /// The tone curve sampled at `n` evenly spaced inputs in 0..=1 (encoded domain), for a GPU lookup table: the
    /// identity ramp when the recipe has no usable curve.
    pub fn curve_lut(&self, n: usize) -> Vec<f32> {
        let n = n.clamp(2, 65_536);
        let curve = clean_curve(&self.curve).map(|p| Curve::new(&p));
        (0..n)
            .map(|i| {
                let x = i as f32 / (n - 1) as f32;
                curve.as_ref().map_or(x, |c| c.eval(x))
            })
            .collect()
    }

    /// True when applying the recipe changes nothing (after sanitising).
    pub fn is_identity(&self) -> bool {
        let s = self.sanitised();
        !s.has_geometry() && !s.has_colour()
    }
}

/// Crop, rotate, flip: exact on any pixel type.
fn geometry<P>(
    img: ImageBuffer<P, Vec<P::Subpixel>>,
    r: &Recipe,
) -> ImageBuffer<P, Vec<P::Subpixel>>
where
    P: Pixel + 'static,
    P::Subpixel: 'static,
{
    let mut img = img;
    if let Some(c) = r.crop {
        let (w, h) = img.dimensions();
        if w > 0 && h > 0 {
            let x = c.x.min(w - 1);
            let y = c.y.min(h - 1);
            let cw = c.w.clamp(1, w - x);
            let ch = c.h.clamp(1, h - y);
            if (x, y, cw, ch) != (0, 0, w, h) {
                img = imageops::crop_imm(&img, x, y, cw, ch).to_image();
            }
        }
    }
    img = match r.rotate {
        90 => imageops::rotate90(&img),
        180 => imageops::rotate180(&img),
        270 => imageops::rotate270(&img),
        _ => img,
    };
    if r.flip_h {
        imageops::flip_horizontal_in_place(&mut img);
    }
    if r.flip_v {
        imageops::flip_vertical_in_place(&mut img);
    }
    img
}

/// 18 % grey in linear light, as an sRGB-encoded value: `linear_to_srgb(0.18)`.
const MID_GREY_ENCODED: f32 = 0.461_356;
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Monotone cubic (Fritsch-Carlson / PCHIP) through the points; flat outside the first and last x.
struct Curve {
    x: Vec<f32>,
    y: Vec<f32>,
    m: Vec<f32>,
}

impl Curve {
    fn new(p: &[(f32, f32)]) -> Self {
        let n = p.len();
        let x: Vec<f32> = p.iter().map(|q| q.0).collect();
        let y: Vec<f32> = p.iter().map(|q| q.1).collect();
        let d: Vec<f32> = (0..n - 1)
            .map(|i| (y[i + 1] - y[i]) / (x[i + 1] - x[i]))
            .collect();
        let mut m = vec![0.0f32; n];
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for i in 1..n - 1 {
            m[i] = if d[i - 1] * d[i] <= 0.0 {
                0.0
            } else {
                // weighted harmonic mean keeps the interpolant monotone
                let (h0, h1) = (x[i] - x[i - 1], x[i + 1] - x[i]);
                let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                (w1 + w2) / (w1 / d[i - 1] + w2 / d[i])
            };
        }
        // Fritsch-Carlson limiter on the end slopes
        for i in 0..n - 1 {
            if d[i] == 0.0 {
                m[i] = 0.0;
                m[i + 1] = 0.0;
            } else {
                let (a, b) = (m[i] / d[i], m[i + 1] / d[i]);
                let s = a * a + b * b;
                if s > 9.0 {
                    let t = 3.0 / s.sqrt();
                    m[i] = t * a * d[i];
                    m[i + 1] = t * b * d[i];
                }
            }
        }
        Self { x, y, m }
    }

    fn eval(&self, v: f32) -> f32 {
        let n = self.x.len();
        if v <= self.x[0] {
            return self.y[0];
        }
        if v >= self.x[n - 1] {
            return self.y[n - 1];
        }
        let i = self.x.partition_point(|&x| x <= v) - 1;
        let h = self.x[i + 1] - self.x[i];
        let t = (v - self.x[i]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let out = (2.0 * t3 - 3.0 * t2 + 1.0) * self.y[i]
            + (t3 - 2.0 * t2 + t) * h * self.m[i]
            + (-2.0 * t3 + 3.0 * t2) * self.y[i + 1]
            + (t3 - t2) * h * self.m[i + 1];
        out.clamp(0.0, 1.0)
    }
}

/// Colour operations on one linear-light pixel (alpha excluded).
/// Per-recipe constants of the colour pass, computed once instead of per pixel.
struct Gains {
    exposure: f32,
    warm: f32,
}

impl Gains {
    fn of(r: &Recipe) -> Self {
        Self {
            exposure: 2.0f32.powf(r.exposure),
            warm: 2.0f32.powf(r.temperature * 0.5),
        }
    }
}

fn colour(px: &mut [f32; 3], r: &Recipe, g: &Gains, curve: Option<&Curve>) {
    let (gain, warm) = (g.exposure, g.warm);
    if gain != 1.0 {
        for v in px.iter_mut() {
            *v *= gain;
        }
    }
    if r.contrast != 0.0 {
        // a straight-line contrast about mid grey on the display-encoded value: continuous everywhere (at -1 every
        // tone is the same grey, black included) and monotone; mid grey is 18 % linear light
        let k = 1.0 + r.contrast;
        for v in px.iter_mut() {
            let e = MID_GREY_ENCODED + (linear_to_srgb(*v) - MID_GREY_ENCODED) * k;
            *v = srgb_to_linear(e.clamp(0.0, 1.0));
        }
    }
    if r.temperature != 0.0 {
        px[0] *= warm;
        px[2] /= warm;
    }
    if r.saturation != 0.0 {
        let y = LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2];
        let k = 1.0 + r.saturation;
        for v in px.iter_mut() {
            *v = y + (*v - y) * k;
        }
    }
    for v in px.iter_mut() {
        *v = v.clamp(0.0, 1.0);
    }
    if let Some(c) = curve {
        for v in px.iter_mut() {
            *v = srgb_to_linear(c.eval(linear_to_srgb(*v)));
        }
    }
}

fn colour_ops(r: &Recipe) -> Option<Curve> {
    if r.curve.len() >= 2 {
        Some(Curve::new(&r.curve))
    } else {
        None
    }
}

/// Reference implementation on linear-light float pixels (straight alpha). Geometry first, then colour.
pub fn apply(img: &mut Rgba32FImage, r: &Recipe) {
    let r = r.sanitised();
    if r.has_geometry() {
        let taken = std::mem::replace(img, Rgba32FImage::new(0, 0));
        *img = geometry(taken, &r);
    }
    if r.has_colour() {
        let curve = colour_ops(&r);
        let gains = Gains::of(&r);
        for p in img.pixels_mut() {
            let mut rgb = [p.0[0], p.0[1], p.0[2]];
            colour(&mut rgb, &r, &gains, curve.as_ref());
            p.0[..3].copy_from_slice(&rgb);
        }
    }
}

/// The export path for 8-bit sRGB pixels: geometry stays exact on the integers, colour goes through linear
/// light. A recipe that changes nothing returns the image untouched.
pub fn apply_rgba8(img: RgbaImage, r: &Recipe) -> RgbaImage {
    let r = r.sanitised();
    if !r.has_geometry() && !r.has_colour() {
        return img;
    }
    let img = if r.has_geometry() {
        geometry(img, &r)
    } else {
        img
    };
    if !r.has_colour() {
        return img;
    }
    let mut lut = [0.0f32; 256];
    for (i, v) in lut.iter_mut().enumerate() {
        *v = srgb_to_linear(i as f32 / 255.0);
    }
    let curve = colour_ops(&r);
    let gains = Gains::of(&r);
    // in place: no second image-sized buffer (a 50 MP export is already 200 MB of pixels)
    let mut img = img;
    for p in img.pixels_mut() {
        let mut rgb = [
            lut[usize::from(p.0[0])],
            lut[usize::from(p.0[1])],
            lut[usize::from(p.0[2])],
        ];
        colour(&mut rgb, &r, &gains, curve.as_ref());
        let enc = |v: f32| (linear_to_srgb(v) * 255.0 + 0.5) as u8;
        *p = Rgba([enc(rgb[0]), enc(rgb[1]), enc(rgb[2]), p.0[3]]);
    }
    img
}

/// The same edits on 16-bit pixels: geometry exact, colour through linear light with no full-size float copy
/// (each pixel is converted, edited and written back in place).
pub fn apply_rgba16(img: Rgba16Image, r: &Recipe) -> Rgba16Image {
    let r = r.sanitised();
    if !r.has_geometry() && !r.has_colour() {
        return img;
    }
    let mut img = if r.has_geometry() {
        geometry(img, &r)
    } else {
        img
    };
    if !r.has_colour() {
        return img;
    }
    let lut: Vec<f32> = (0..=65535u32)
        .map(|i| srgb_to_linear(i as f32 / 65535.0))
        .collect();
    let curve = colour_ops(&r);
    let gains = Gains::of(&r);
    for p in img.pixels_mut() {
        let mut rgb = [
            lut[usize::from(p.0[0])],
            lut[usize::from(p.0[1])],
            lut[usize::from(p.0[2])],
        ];
        colour(&mut rgb, &r, &gains, curve.as_ref());
        let enc = |v: f32| (linear_to_srgb(v) * 65535.0 + 0.5) as u16;
        *p = Rgba([enc(rgb[0]), enc(rgb[1]), enc(rgb[2]), p.0[3]]);
    }
    img
}
