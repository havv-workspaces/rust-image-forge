//! Differential tests: the SVG probe must never report a size smaller than the one usvg
//! (the rasteriser's parser) computes for the same root `<svg>` tag. usvg is a
//! dev-dependency only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use image_forge_core::{ForgeError, Limits, probe};

fn svg(attrs: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {attrs}/>")
}

fn usvg_size(s: &str) -> Option<usvg::Size> {
    usvg::Tree::from_str(s, &usvg::Options::default())
        .ok()
        .map(|t| t.size())
}

/// No pixel limit, so the comparison is about sizes, not about the limit.
fn open_limits() -> Limits {
    Limits {
        max_pixels: u64::MAX,
        ..Limits::default()
    }
}

/// `Ok(true)` when probe errs (stricter, safe) and `Ok(false)` when it reports a size;
/// `Err` describes an undersized report.
fn check(attrs: &str, limits: &Limits) -> Result<bool, String> {
    let s = svg(attrs);
    let Some(u) = usvg_size(&s) else {
        return Ok(true);
    };
    let int = u.to_int_size();
    match probe(s.as_bytes(), limits) {
        Err(_) => Ok(true),
        Ok(p) => {
            let wide = f64::from(p.width) >= f64::from(u.width()) && p.width >= int.width();
            let tall = f64::from(p.height) >= f64::from(u.height()) && p.height >= int.height();
            if wide && tall {
                Ok(false)
            } else {
                Err(format!(
                    "{attrs}: probe {}x{}, usvg {}x{} ({}x{} px)",
                    p.width,
                    p.height,
                    u.width(),
                    u.height(),
                    int.width(),
                    int.height()
                ))
            }
        }
    }
}

#[test]
fn reviewer_viewbox_inputs_are_not_undersized() {
    for attrs in [
        "width=\"40000%\" height=\"40000%\" viewBox=\"0 0 1e-50 1e-50\"",
        "width=\"40000%\" height=\"40000%\" viewBox=\"1000000 1000000 0.01 0.01\"",
        "width=\"700000%\" height=\"700000%\" viewBox=\"1000000 1000000 0.032 0.032\"",
    ] {
        check(attrs, &open_limits()).unwrap();
        // With the default limits the probe must never accept a size usvg would exceed.
        let s = svg(attrs);
        let u = usvg_size(&s).expect("usvg accepts the reviewer inputs");
        match probe(s.as_bytes(), &Limits::default()) {
            Ok(p) => assert!(
                p.width >= u.to_int_size().width() && p.height >= u.to_int_size().height(),
                "{attrs}: {p:?} vs {u:?}"
            ),
            Err(ForgeError::TooManyPixels { .. } | ForgeError::Corrupt(_)) => {}
            Err(e) => panic!("{attrs}: unexpected {e:?}"),
        }
    }
}

/// Root attributes chosen to hit f32 rounding, viewBox edge cases, units and percents.
const TABLE: &[&str] = &[
    "width=\"40000%\" height=\"40000%\" viewBox=\"0 0 1e-50 1e-50\"",
    "width=\"40000%\" height=\"40000%\" viewBox=\"1000000 1000000 0.01 0.01\"",
    "width=\"700000%\" height=\"700000%\" viewBox=\"1000000 1000000 0.032 0.032\"",
    "viewBox=\"1000000 1000000 0.032 0.032\"",
    "width=\"100%\" height=\"100%\" viewBox=\"-1000000 -1000000 0.07 0.07\"",
    "width=\"1e45%\" height=\"1e45%\" viewBox=\"0 0 1e-40 1e-40\"",
    "viewBox=\"3e38 3e38 1e38 1e38\"",
    "width=\"1\" height=\"1\" viewBox=\"-3e38 -3e38 3e38 3e38\"",
    "width=\"100%\" height=\"100%\" viewBox=\"0 0 16777217 16777217\"",
    "width=\"1000%\" height=\"1000%\" viewBox=\"0.5 0.5 0.3 0.3\"",
    "width=\"10.5\" height=\"10.4\" viewBox=\"0 0 10 10\"",
    "width=\"10.49\" height=\"0.4\"",
    "width=\"1in\" height=\"1pt\"",
    "width=\"3mm\" height=\"7cm\"",
    "width=\"2pc\" height=\"1.5in\"",
    "width=\"2em\" height=\"3ex\"",
    "width=\"abc\" height=\"5\" viewBox=\"0 0 20 20\"",
    "width=\"50%\" viewBox=\"0 0 7 9\"",
    "width=\"1e-30\" height=\"5\"",
    "width=\"1e-50\" height=\"5\"",
    "width=\"100%\" viewBox=\"0,0,30,20\"",
    "width=\"100%\" height=\"100%\" viewBox=\"0 0 30\"",
    "width=\"10\" height=\"10\" viewBox=\"0 0 -5 10\"",
    "width=\"1%\" height=\"1%\" viewBox=\"1e30 1e30 1e25 1e25\"",
    "width=\"100%\" height=\"100%\" viewBox=\"16777216 0 1 1\"",
    "width=\"100%\" height=\"100%\" viewBox=\"16777215 16777215 1 1\"",
    "width=\"12345.678%\" height=\"0.5%\" viewBox=\"0 0 0.1 3000\"",
    "width=\"  20  \" height=\"20px\"",
    "width=\"1e9\" height=\"1\"",
    "width=\"100%\" height=\"100%\" viewBox=\"-0.5 -0.5 1 1\"",
    "width=\"1e-5%\" height=\"100\" viewBox=\"0 0 100 100\"",
    "width=\"5\" height=\"5\" viewBox=\"0 0 1e-50 1e-50\"",
    "viewBox=\"0.1 0.2 33.3 44.4\"",
    "width=\"333.33333%\" height=\"66.666667%\" viewBox=\"0.1 0.1 3.3 4.7\"",
    "width=\"25.4mm\" height=\"72pt\"",
    "width=\"1.1in\" height=\"0.7cm\"",
];

#[test]
fn probe_never_undersizes_versus_usvg() {
    let mut compared = 0;
    let mut stricter = Vec::new();
    let mut undersized = Vec::new();
    for attrs in TABLE {
        if usvg_size(&svg(attrs)).is_none() {
            continue; // usvg refuses it too
        }
        match check(attrs, &open_limits()) {
            Ok(false) => compared += 1,
            Ok(true) => stricter.push(*attrs),
            Err(e) => undersized.push(e),
        }
    }
    assert!(undersized.is_empty(), "undersized: {undersized:#?}");
    // Keep the comparison meaningful: most rows must produce a size on both sides.
    assert!(
        compared >= 20,
        "only {compared} compared; stricter: {stricter:#?}"
    );
    // Probe is intentionally stricter only where a percent/missing side has no valid
    // viewBox (usvg falls back to its 100x100 default) or the size is out of u32 range.
    for attrs in &stricter {
        let r = probe(svg(attrs).as_bytes(), &open_limits());
        assert!(
            matches!(
                &r,
                Err(ForgeError::Corrupt(m)) if *m == "svg has no size" || *m == "svg size out of range"
            ),
            "{attrs}: {r:?}"
        );
    }
    println!(
        "compared {compared}, stricter {}: {stricter:#?}",
        stricter.len()
    );
}

/// Duplicate and mixed-namespace size attributes: whichever one usvg ends up using, the probe must not
/// report less (the namespaces usvg reads are none, SVG, XLink and XML; others are ignored).
#[test]
fn namespaced_and_duplicate_size_attributes_are_not_undersized() {
    let ns = "xmlns:s=\"http://www.w3.org/2000/svg\" xmlns:l=\"http://www.w3.org/1999/xlink\" xmlns:n=\"urn:x\"";
    let limits = open_limits();
    for attrs in [
        "s:width=\"7\" width=\"60000\" height=\"9\"",
        "width=\"60000\" s:width=\"7\" height=\"9\"",
        "s:width=\"60000\" width=\"7\" s:height=\"60000\" height=\"7\"",
        "xml:width=\"60000\" width=\"7\" xml:height=\"60000\" height=\"7\"",
        "l:width=\"60000\" width=\"7\" l:height=\"60000\" height=\"7\"",
        "n:width=\"60000\" width=\"7\" n:height=\"60000\" height=\"7\"",
        "width=\"7\" height=\"7\" viewBox=\"0 0 60000 60000\" s:viewBox=\"0 0 1 1\"",
        "s:viewBox=\"0 0 60000 60000\" viewBox=\"0 0 1 1\"",
    ] {
        let with_ns = format!("{ns} {attrs}");
        if let Err(e) = check(&with_ns, &limits) {
            panic!("{e}");
        }
    }
}
