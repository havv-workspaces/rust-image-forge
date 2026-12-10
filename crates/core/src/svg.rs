//! SVG input: guarded parse with `roxmltree` + `usvg`, rasterised with `resvg`.
//!
//! The SVG text is untrusted. Before usvg sees it:
//! - entity declarations are refused (no entity expansion at all; probe already refused an
//!   internal DTD subset), so the DTD can be allowed for documents that carry an external
//!   DOCTYPE id, which is skipped and never fetched;
//! - a lexical scan caps element nesting at [`MAX_DEPTH`] (roxmltree and usvg recurse);
//! - roxmltree is capped at [`MAX_XML_NODES`] nodes;
//! - a reference analysis refuses `use` floods, reference cycles, reference chains that
//!   would recurse too deep, and documents whose reference expansion (`use`, `url(#..)`,
//!   `href`, markers per vertex, CSS-applied references) exceeds [`MAX_EXPANDED`].
//!
//! usvg runs with every external resource disabled: no image loading of any kind (file,
//! network, data URL, nested SVG), and no text (built without the `text` feature, so `<text>`
//! simply renders nothing). After the tree is built the canvas size and the rasteriser's
//! layer/pattern memory are checked against the limits BEFORE the pixmap is allocated.

use std::collections::HashMap;

use image::RgbaImage;
use resvg::{tiny_skia, usvg};

use crate::probe::{corrupt, skip_tag, skip_to};
use crate::{ForgeError, Limits, Options};

/// Default raster width for SVG input.
pub(crate) const DEFAULT_WIDTH: u32 = 1024;
const MAX_WIDTH: u32 = 16_384;
/// Lexical element nesting cap.
const MAX_DEPTH: u32 = 128;
/// Nesting cap after following references (`use` inside `use` ...).
const MAX_EFFECTIVE_DEPTH: u32 = 160;
const MAX_XML_NODES: u32 = 200_000;
const MAX_USE: usize = 1000;
/// Upper bound on elements usvg may instantiate while resolving references.
const MAX_EXPANDED: u64 = 400_000;
/// Cap on nodes of the final usvg tree.
const MAX_TREE_NODES: u64 = 200_000;
/// SVG raster canvas cap, on top of `Limits::max_pixels`.
pub(crate) const SVG_MAX_CANVAS_PIXELS: u64 = 16_000_000;
/// SVG source size cap (the general file limit still applies to other formats).
pub(crate) const SVG_MAX_BYTES: usize = 2 << 20;
const MAX_STYLE_BYTES: usize = 256 << 10;
/// Text bytes usvg copies over all element instances (`trim_text` makes an owned String
/// per text node per instance, `<tref>` one of all text under its target). Text is not
/// rendered in this build, so the cap only has to allow one copy of a document.
const MAX_TEXT_BYTES: u64 = SVG_MAX_BYTES as u64;
/// `<tref>` instances: each one searches the whole document for its target
/// (usvg text.rs `resolve_tref_text`, about 1.7 ns per node visited).
const MAX_TREFS: u64 = 1000;
/// Path vertices (path data bytes / 2) over all element instances: usvg parses and keeps
/// every `<use>` copy of a path.
const MAX_VERTICES: u64 = 5_000_000;
/// tiny-skia evaluates every stop per pixel, and usvg's equal-offset stop clean-up is
/// quadratic, so stops are capped per gradient and in total before usvg runs.
const MAX_STOPS_PER_GRADIENT: usize = 256;
const MAX_STOPS_TOTAL: u64 = 4096;
/// Painted area (sum of clipped path bounding boxes) per canvas pixel.
const MAX_FILL_FACTOR: f64 = 20.0;
const MAX_FILL_AREA: f64 = 1e9;
/// Dash intervals tiny-skia would generate (path length / period x entries, summed).
const MAX_DASHES: f64 = 1e6;
/// Filter work in "pixel operations": weights calibrated from native release timings
/// (turbulence ~90 ns per pixel-octave, morphology ~5 ns per pixel-tap), so the cap is
/// roughly 1.5 s of filter work natively.
const MAX_FILTER_OPS: f64 = 1e9;
const OPS_TURBULENCE_PER_OCTAVE: f64 = 60.0;
const OPS_CONVOLVE_PER_TAP: f64 = 2.0;
const OPS_MORPHOLOGY_PER_TAP: f64 = 4.0;
const OPS_OTHER_PRIMITIVE: f64 = 8.0;
/// feMerge composites each node over the whole layer (~12 ms per node per megapixel).
const OPS_MERGE_PER_INPUT: f64 = 12.0;

pub(crate) fn rasterize(
    bytes: &[u8],
    opts: &Options,
    limits: &Limits,
) -> Result<RgbaImage, ForgeError> {
    if bytes.len() > SVG_MAX_BYTES {
        return Err(corrupt("svg too large"));
    }
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(b).map_err(|_| corrupt("svg is not utf-8"))?;
    if text.contains("<!ENTITY") {
        return Err(corrupt("svg DTD not supported"));
    }
    check_depth(b)?;
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            // Safe here: no entity declaration can exist (checked above), and the probe
            // refused any internal subset; an external id is never fetched.
            allow_dtd: true,
            nodes_limit: MAX_XML_NODES,
            // No resolver: an external entity is never fetched (it would error if referenced).
            entity_resolver: None,
        },
    )
    .map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => corrupt("svg too complex"),
        _ => corrupt("svg parse failed"),
    })?;
    check_references(&doc)?;

    let uopts = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &uopts).map_err(|_| corrupt("svg parse failed"))?;
    drop(doc);

    let size = tree.size();
    let (cw, ch) = canvas(size.width(), size.height(), opts.svg_width)?;
    let limits = &Limits {
        max_pixels: limits.max_pixels.min(SVG_MAX_CANVAS_PIXELS),
        ..*limits
    };
    crate::pipeline::check_pixels(cw, ch, limits)?;
    let sx = f64::from(cw) / f64::from(size.width());
    let sy = f64::from(ch) / f64::from(size.height());
    check_raster_cost(&tree, cw, ch, sx, sy, limits)?;

    let mut pixmap = tiny_skia::Pixmap::new(cw, ch).ok_or_else(|| corrupt("svg canvas invalid"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx as f32, sy as f32),
        &mut pixmap.as_mut(),
    );
    let mut data = pixmap.take();
    unpremultiply(&mut data);
    RgbaImage::from_raw(cw, ch, data).ok_or_else(|| corrupt("svg canvas invalid"))
}

/// Canvas: the requested width (clamped) and the height from the document's aspect ratio,
/// rounded up, all checked. Too tall to represent at all counts as too many pixels.
fn canvas(w: f32, h: f32, requested: Option<u32>) -> Result<(u32, u32), ForgeError> {
    let cw = requested.unwrap_or(DEFAULT_WIDTH).clamp(1, MAX_WIDTH);
    let (w, h) = (f64::from(w), f64::from(h));
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(corrupt("svg has no size"));
    }
    let ch = (f64::from(cw) * h / w).ceil().max(1.0);
    if !ch.is_finite() || ch > f64::from(u32::MAX) {
        return Err(ForgeError::TooManyPixels { pixels: u64::MAX });
    }
    Ok((cw, ch as u32))
}

/// tiny-skia pixmaps are premultiplied; the pipeline works on straight alpha.
fn unpremultiply(data: &mut [u8]) {
    for px in data.as_chunks_mut::<4>().0 {
        {
            let [r, g, b, a] = px;
            let alpha = u16::from(*a);
            if alpha != 0 && alpha != 255 {
                for c in [r, g, b] {
                    let v = (u16::from(*c) * 255 + alpha / 2) / alpha;
                    *c = u8::try_from(v).unwrap_or(255);
                }
            }
        }
    }
}

/// Lexical element-depth scan, linear in the input, before any recursive parser runs.
/// Comments, CDATA, PIs and declarations are skipped; quotes inside tags are honoured.
/// Malformed tails stop the scan (the XML parser reports them).
fn check_depth(b: &[u8]) -> Result<(), ForgeError> {
    let mut i = 0usize;
    let mut depth = 0u32;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) {
        i = i.saturating_add(off);
        let rest = b.get(i..).unwrap_or_default();
        let next = if rest.starts_with(b"<!--") {
            skip_to(b, i.saturating_add(4), b"-->")
        } else if rest.starts_with(b"<![CDATA[") {
            skip_to(b, i.saturating_add(9), b"]]>")
        } else if rest.starts_with(b"<?") {
            skip_to(b, i.saturating_add(2), b"?>")
        } else if rest.starts_with(b"<!") {
            skip_to(b, i.saturating_add(2), b">")
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            skip_to(b, i.saturating_add(2), b">")
        } else {
            skip_tag(b, i.saturating_add(1)).map(|(end, selfclose)| {
                if !selfclose {
                    depth = depth.saturating_add(1);
                }
                end
            })
        };
        if depth > MAX_DEPTH {
            return Err(corrupt("svg too deeply nested"));
        }
        match next {
            Some(n) if n > i => i = n,
            _ => break,
        }
    }
    Ok(())
}

/// The value of the attribute `name` that has NO namespace. Only used for `id`: a namespaced `id` is
/// refused earlier (`check_ids_and_links`), so the plain one is the only one left.
///
/// roxmltree >= 0.21 matches `Node::attribute("a")` on the local name in ANY namespace and returns the
/// first hit in document order, so `<e n:a="x" a="y"/>` would yield `x`; never call `attribute("name")` on
/// SVG input without deciding which of the helpers below mirrors what usvg does for that attribute.
pub(crate) fn plain_attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == name && a.namespace().is_none())
        .map(|a| a.value())
}

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// Namespaces whose attributes usvg 0.49 copies into its tree (`svgtree/parse.rs` `parse_svg_element`).
fn read_by_usvg(ns: Option<&str>) -> bool {
    matches!(ns, None | Some(SVG_NS) | Some(XLINK_NS) | Some(XML_NS))
}

/// The attribute `name` as usvg's own lookup sees it: among the attributes in the namespaces usvg reads, the
/// first one in document order. Used where the probe must agree with usvg (document size).
pub(crate) fn usvg_attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == name && read_by_usvg(a.namespace()))
        .map(|a| a.value())
}

/// The longest value of `name` over the namespaces usvg reads: an upper bound for cost estimates, whichever
/// duplicate usvg ends up using.
fn longest_usvg_attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes()
        .filter(|a| a.name() == name && read_by_usvg(a.namespace()))
        .map(|a| a.value())
        .max_by_key(|v| v.len())
}

/// The longest value of `name` in ANY namespace: usvg reads `style` with roxmltree's local-name lookup
/// (first hit, any namespace), so the longest is a safe upper bound.
fn longest_any_ns_attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes()
        .filter(|a| a.name() == name)
        .map(|a| a.value())
        .max_by_key(|v| v.len())
}

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// `#id` of an href value, trimmed the lenient way (any Unicode whitespace).
fn href_id(v: &str) -> Option<&str> {
    v.trim().strip_prefix('#').filter(|s| !s.is_empty())
}

/// svgtypes 0.16 `Stream::skip_spaces`.
fn svg_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_svg_spaces(b: &[u8], mut i: usize) -> usize {
    while b.get(i).copied().is_some_and(svg_space) {
        i += 1;
    }
    i
}

/// svgtypes 0.16 `IRI::from_str` (funciri.rs `parse_iri`), which usvg uses for every
/// `href` (svgtree/parse.rs `resolve_href`, text.rs `resolve_tref_text`): spaces, `#`,
/// the link up to the first `' '` (so a TAB, CR, LF or NBSP stays in the id), then only
/// spaces.
fn iri(v: &str) -> Option<&str> {
    let b = v.as_bytes();
    let mut i = skip_svg_spaces(b, 0);
    if b.get(i) != Some(&b'#') {
        return None;
    }
    i += 1;
    let start = i;
    while b.get(i).is_some_and(|&c| c != b' ') {
        i += 1;
    }
    let link = v.get(start..i).filter(|l| !l.is_empty())?;
    (skip_svg_spaces(b, i) == b.len()).then_some(link)
}

/// svgtypes 0.16 `parse_func_iri` from the `url(` at byte `at`.
fn func_iri(v: &str, at: usize) -> Option<&str> {
    let b = v.as_bytes();
    let mut i = skip_svg_spaces(b, at.saturating_add(4));
    let quote = match b.get(i) {
        Some(&q @ (b'\'' | b'"')) => {
            i = skip_svg_spaces(b, i + 1);
            Some(q)
        }
        _ => None,
    };
    if b.get(i) != Some(&b'#') {
        return None;
    }
    i += 1;
    let start = i;
    let link = if let Some(q) = quote {
        while b.get(i).is_some_and(|&c| c != q) {
            i += 1;
        }
        v.get(start..i)?.trim_end()
    } else {
        while b.get(i).is_some_and(|&c| c != b' ' && c != b')') {
            i += 1;
        }
        v.get(start..i)?
    };
    if link.is_empty() || link.contains(['\'', '"']) {
        return None;
    }
    i = skip_svg_spaces(b, i);
    if let Some(q) = quote {
        if b.get(i) != Some(&q) {
            return None;
        }
        i = skip_svg_spaces(b, i + 1);
    }
    (b.get(i) == Some(&b')')).then_some(link)
}

/// Every id an href value may link to: svgtypes' exact reading and the lenient trimmed
/// one (charging both can only over-count).
fn href_ids(v: &str) -> impl Iterator<Item = &str> {
    iri(v).into_iter().chain(href_id(v))
}

/// Every id a `url(#id)` in a value (attribute, style attribute or style sheet) may link
/// to: svgtypes' exact `FuncIRI` reading from every `url(` (Paint, FuncIRI and filter
/// lists all start there) and the lenient reading.
fn url_ids(v: &str) -> impl Iterator<Item = &str> {
    v.match_indices("url(").flat_map(move |(at, _)| {
        let lenient = v
            .get(at + 4..)
            .and_then(|rest| rest.split(')').next())
            .map(|inner| inner.trim().trim_matches(|c| c == '"' || c == '\'').trim())
            .and_then(href_id);
        func_iri(v, at).into_iter().chain(lenient)
    })
}

/// Text bytes of an element's own text children. usvg copies text only inside `<text>`
/// (svgtree text.rs); `parse_xml_node` drops text nodes everywhere else, so text outside
/// a `<text>` element (pretty-printing whitespace, `<title>`, ...) is not charged.
fn own_text(n: roxmltree::Node, inside_text: bool) -> u64 {
    if !inside_text || matches!(n.tag_name().name(), "style" | "script") {
        return 0;
    }
    n.children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .map(|t| t.len() as u64)
        .fold(0u64, u64::saturating_add)
}

/// Path data bytes / 2: every vertex needs at least two characters.
fn path_vertices(n: roxmltree::Node) -> u64 {
    let len = ["d", "points"]
        .iter()
        .filter_map(|a| longest_usvg_attr(n, a))
        .map(str::len)
        .sum::<usize>();
    (len / 2) as u64
}

/// `url` followed by whitespace before `(`: svgtypes' filter-list parser accepts it
/// (filter_functions.rs reads the name, skips spaces, then wants `(`), but the reference
/// scan looks for `url(`, so it is refused. svgtypes matches `url` case-sensitively.
fn spaced_url(v: &str) -> bool {
    let b = v.as_bytes();
    v.match_indices("url").any(|(i, _)| {
        let after = skip_svg_spaces(b, i + 3);
        after > i + 3 && b.get(after) == Some(&b'(')
    })
}

/// Links other than `<use>` and `<tref>` go through usvg's svgtree id map, which is
/// last-wins, counts `xml:id`/`xlink:id`/`svg:id`, and reads `href` in any namespace
/// (svgtree/parse.rs: `id_map` in `parse`, `links` in `parse_svg_element`). Rather than mirror it, documents where the two maps
/// could differ are refused: a namespaced `id`, an `href` in a namespace other than
/// XLink, or the same `id` on two elements. `url (...)` with whitespace is refused too.
fn check_ids_and_links<'a>(
    n: roxmltree::Node<'a, '_>,
    seen: &mut std::collections::HashSet<&'a str>,
) -> Result<(), ForgeError> {
    for a in n.attributes() {
        let namespaced = a.namespace().is_some();
        if (a.name() == "id" && namespaced)
            || (a.name() == "href" && namespaced && a.namespace() != Some(XLINK_NS))
            || spaced_url(a.value())
        {
            return Err(corrupt("svg too complex"));
        }
    }
    if let Some(id) = plain_attr(n, "id")
        && !seen.insert(id)
    {
        return Err(corrupt("svg too complex"));
    }
    Ok(())
}

/// Costs of the parse that are not style-sheet costs, over all element instances.
fn check_parsed(p: &crate::css::Parsed) -> Result<(), ForgeError> {
    if p.memory() > crate::css::PARSE_MEMORY_BUDGET
        || p.text > MAX_TEXT_BYTES
        || p.trefs > MAX_TREFS
        || p.vertices > MAX_VERTICES
    {
        return Err(corrupt("svg too complex"));
    }
    Ok(())
}

/// Rough upper bound on path vertices (for markers): every vertex needs at least two
/// characters of path data.
fn vertex_bound(n: roxmltree::Node) -> u64 {
    let len = ["d", "points"]
        .iter()
        .filter_map(|a| longest_usvg_attr(n, a))
        .map(str::len)
        .sum::<usize>();
    u64::try_from(len / 2).unwrap_or(u64::MAX).saturating_add(3)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    New,
    Open,
    Done,
}

struct Frame {
    node: usize,
    /// (target node, multiplier, whether usvg parses the target again here)
    edges: Vec<(usize, u64, bool)>,
    next: usize,
    size: u64,
    /// What usvg's svgtree parse does for this node: itself, its children, and the linked
    /// subtree of every `<use>` (usvg-0.49.0 svgtree/parse.rs re-runs
    /// `parse_xml_node`, which copies the attributes and applies the style sheet and the
    /// `style` attribute again, parse.rs `parse_xml_node`).
    parsed: crate::css::Parsed,
    depth: u32,
}

/// Reference analysis on the parsed XML: `use` count, cycles, expanded depth and size.
/// Iterative (explicit stack), so hostile input cannot overflow the call stack here.
fn check_references(doc: &roxmltree::Document) -> Result<(), ForgeError> {
    let nodes: Vec<roxmltree::Node> = doc.descendants().collect();
    let mut index = vec![usize::MAX; nodes.len()];
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut uses = 0usize;
    let mut css = crate::css::CssStats::default();
    let mut style_bytes = 0usize;
    let mut css_targets: Vec<&str> = Vec::new();
    let mut elements = 0u64;
    let mut vertices = 0u64;
    let mut stops = 0u64;
    // element depth (document order visits parents first)
    let mut depth_of = vec![0u32; nodes.len()];
    let mut depth_hist: Vec<u64> = Vec::new();
    // per node, what one parse of the element itself costs (children not included)
    let mut own = vec![crate::css::Parsed::default(); nodes.len()];
    // the href a tref follows: usvg 0.49 (pinned exactly) lets the unprefixed `href` win over `xlink:href`
    let mut trefs: Vec<(usize, &str)> = Vec::new();
    // elements inside a `<text>` (only their text is copied by usvg)
    let mut in_text = vec![false; nodes.len()];
    let mut seen_ids = std::collections::HashSet::new();
    for (i, n) in nodes.iter().enumerate() {
        if let Some(slot) = index.get_mut(n.id().get_usize()) {
            *slot = i;
        }
        if !n.is_element() {
            continue;
        }
        let parent_depth = n
            .parent()
            .and_then(|p| index.get(p.id().get_usize()))
            .and_then(|&pi| depth_of.get(pi))
            .copied()
            .unwrap_or(0);
        let d = parent_depth.saturating_add(1);
        if let Some(slot) = depth_of.get_mut(i) {
            *slot = d;
        }
        let du = d as usize;
        if depth_hist.len() <= du {
            depth_hist.resize(du.saturating_add(1), 0);
        }
        if let Some(h) = depth_hist.get_mut(du) {
            *h = h.saturating_add(1);
        }
        elements = elements.saturating_add(1);
        vertices = vertices.saturating_add(vertex_bound(*n));
        let mut weight =
            crate::css::Parsed::element(n.attributes().count(), longest_any_ns_attr(*n, "style"));
        check_ids_and_links(*n, &mut seen_ids)?;
        let inside_text = n.tag_name().name() == "text"
            || n.parent()
                .and_then(|p| index.get(p.id().get_usize()))
                .and_then(|&pi| in_text.get(pi))
                .copied()
                .unwrap_or(false);
        if let Some(slot) = in_text.get_mut(i) {
            *slot = inside_text;
        }
        let text = own_text(*n, inside_text);
        weight.text = text;
        weight.bytes = weight.bytes.saturating_add(text);
        weight.vertices = path_vertices(*n);
        if n.tag_name().name() == "tref" {
            weight.trefs = 1;
            let href = n
                .attributes()
                .find(|a| a.name() == "href" && a.namespace().is_none())
                .or_else(|| {
                    n.attributes()
                        .find(|a| a.name() == "href" && a.namespace() == Some(XLINK_NS))
                })
                .map(|a| a.value());
            if let Some(v) = href {
                trefs.push((i, v));
            }
        }
        if let Some(slot) = own.get_mut(i) {
            *slot = weight;
        }
        if let Some(id) = plain_attr(*n, "id") {
            // ids are unique here (`check_ids_and_links`), so this map agrees with both of
            // usvg's: first-wins `id_map` for `<use>`/`<tref>` and the svgtree map
            ids.entry(id).or_insert(i);
        }
        match n.tag_name().name() {
            "use" => uses = uses.saturating_add(1),
            "style" => {
                // usvg skips sheets with another `type` and reads only the first text
                // child; more than one text child is refused rather than guessed at.
                // usvg: `node.attribute("type")` (roxmltree local-name lookup, any namespace, first hit)
                if n.attribute("type").is_none_or(|t| t == "text/css") {
                    let mut texts = n
                        .children()
                        .filter(|c| c.is_text())
                        .filter_map(|c| c.text());
                    let first = texts.next();
                    if texts.next().is_some() {
                        return Err(corrupt("svg stylesheet too complex"));
                    }
                    if let Some(t) = first {
                        if spaced_url(t) {
                            return Err(corrupt("svg too complex"));
                        }
                        style_bytes = style_bytes.saturating_add(t.len());
                        if style_bytes > MAX_STYLE_BYTES {
                            return Err(corrupt("svg stylesheet too complex"));
                        }
                        css_targets.extend(url_ids(t));
                        crate::css::scan(t, &mut css)?;
                    }
                }
            }
            "stop" => stops = stops.saturating_add(1),
            "linearGradient" | "radialGradient" => {
                let own = n
                    .children()
                    .filter(|c| c.is_element() && c.tag_name().name() == "stop")
                    .count();
                if own > MAX_STOPS_PER_GRADIENT {
                    return Err(corrupt("svg gradient too complex"));
                }
            }
            _ => {}
        }
    }
    if uses > MAX_USE {
        return Err(corrupt("svg has too many use elements"));
    }
    if stops > MAX_STOPS_TOTAL {
        return Err(corrupt("svg gradient too complex"));
    }
    // `<tref>` copies all text under its target: text bytes per subtree (children come
    // after their parent in document order, so a reverse pass sums them).
    if !trefs.is_empty() {
        let mut sub_text = vec![0u64; nodes.len()];
        for (i, n) in nodes.iter().enumerate().rev() {
            let t = if n.is_text() {
                n.text().map_or(0, |t| t.len() as u64)
            } else {
                sub_text.get(i).copied().unwrap_or(0)
            };
            if let Some(slot) = n
                .parent()
                .and_then(|p| index.get(p.id().get_usize()))
                .and_then(|&pi| sub_text.get_mut(pi))
            {
                *slot = slot.saturating_add(t);
            }
        }
        for &(i, v) in &trefs {
            let copied = href_ids(v)
                .filter_map(|id| ids.get(id))
                .filter_map(|&t| sub_text.get(t).copied())
                .max()
                .unwrap_or(0);
            if let Some(w) = own.get_mut(i) {
                w.text = w.text.saturating_add(copied);
                w.bytes = w.bytes.saturating_add(copied);
            }
        }
    }
    let mut own_total = crate::css::Parsed::default();
    for w in &own {
        own_total.add(w, u64::MAX);
    }
    // Cheap first pass: every element is parsed at least once.
    check_parsed(&own_total)?;
    crate::css::check(&css, elements, &own_total, &depth_hist)?;
    let edges_of = |i: usize| -> Vec<(usize, u64, bool)> {
        let Some(n) = nodes.get(i) else {
            return Vec::new();
        };
        let mut e: Vec<(usize, u64, bool)> = n
            .children()
            .filter(|c| c.is_element())
            .filter_map(|c| index.get(c.id().get_usize()).copied())
            .map(|c| (c, 1, true))
            .collect();
        let is_use = n.tag_name().name() == "use";
        for a in n.attributes() {
            // Only elements whose href usvg follows (not `<a>` links).
            let is_href = a.name() == "href"
                && matches!(a.namespace(), None | Some(XLINK_NS))
                && matches!(
                    n.tag_name().name(),
                    "use" | "feImage" | "pattern" | "linearGradient" | "radialGradient"
                );
            let targets: Vec<&str> = if is_href {
                href_ids(a.value()).collect()
            } else if a.name() == "href" {
                Vec::new()
            } else {
                url_ids(a.value()).collect()
            };
            let mult = if a.name().starts_with("marker") || a.name() == "style" {
                vertex_bound(*n)
            } else {
                1
            };
            e.extend(
                targets
                    .into_iter()
                    .filter_map(|t| ids.get(t).copied())
                    .map(|t| (t, mult, is_use && is_href)),
            );
        }
        e
    };

    let mut mark = vec![Mark::New; nodes.len()];
    let mut size = vec![0u64; nodes.len()];
    let mut parsed = vec![crate::css::Parsed::default(); nodes.len()];
    let mut depth = vec![0u32; nodes.len()];
    let root = nodes
        .iter()
        .position(|n| n.is_element())
        .ok_or_else(|| corrupt("svg parse failed"))?;
    let mut stack: Vec<Frame> = Vec::new();
    let start = |i: usize, stack: &mut Vec<Frame>, mark: &mut [Mark]| -> Result<(), ForgeError> {
        if stack.len() >= MAX_EFFECTIVE_DEPTH as usize {
            return Err(corrupt("svg references nest too deeply"));
        }
        if let Some(m) = mark.get_mut(i) {
            *m = Mark::Open;
        }
        stack.push(Frame {
            node: i,
            edges: edges_of(i),
            next: 0,
            size: 1,
            parsed: own.get(i).copied().unwrap_or_default(),
            depth: 1,
        });
        Ok(())
    };
    start(root, &mut stack, &mut mark)?;
    while let Some(top) = stack.last_mut() {
        if let Some(&(t, mult, reparsed)) = top.edges.get(top.next) {
            top.next += 1;
            match mark.get(t).copied() {
                Some(Mark::Open) => return Err(corrupt("svg has recursive references")),
                Some(Mark::Done) => {
                    let s = size.get(t).copied().unwrap_or(0).saturating_mul(mult);
                    top.size = top.size.saturating_add(s).min(MAX_EXPANDED + 1);
                    if reparsed && let Some(p) = parsed.get(t) {
                        top.parsed.add(p, MAX_EXPANDED + 1);
                    }
                    let d = depth.get(t).copied().unwrap_or(0).saturating_add(1);
                    top.depth = top.depth.max(d);
                    if top.depth > MAX_EFFECTIVE_DEPTH {
                        return Err(corrupt("svg references nest too deeply"));
                    }
                }
                Some(Mark::New) => {
                    // Re-visit this edge after the target is done.
                    top.next -= 1;
                    start(t, &mut stack, &mut mark)?;
                }
                None => {}
            }
            continue;
        }
        let Some(done) = stack.pop() else { break };
        if let (Some(m), Some(s), Some(p), Some(d)) = (
            mark.get_mut(done.node),
            size.get_mut(done.node),
            parsed.get_mut(done.node),
            depth.get_mut(done.node),
        ) {
            *m = Mark::Done;
            *s = done.size;
            *p = done.parsed;
            *d = done.depth;
        }
    }
    // Style sheets, `style` attributes and attribute copies apply once per parsed element
    // instance, `<use>` copies included; refused here, before usvg builds anything.
    let all = parsed.get(root).copied().unwrap_or(own_total);
    check_parsed(&all)?;
    crate::css::check(&css, elements, &all, &depth_hist)?;
    let mut total = size.get(root).copied().unwrap_or(0);
    if !css_targets.is_empty() {
        // A style sheet can apply its references to every element (markers per vertex).
        let per_use = css_targets
            .iter()
            .filter_map(|t| ids.get(t))
            .map(|&t| {
                if mark.get(t) == Some(&Mark::Done) {
                    size.get(t).copied().unwrap_or(0)
                } else {
                    1
                }
            })
            .fold(0u64, u64::saturating_add);
        total = total.saturating_add(per_use.saturating_mul(elements.saturating_add(vertices)));
    }
    if total > MAX_EXPANDED {
        return Err(corrupt("svg too complex"));
    }
    Ok(())
}

/// Upper bound on a path's length in its own coordinates (control polygons for curves).
fn path_length(p: &tiny_skia::Path) -> f64 {
    use tiny_skia::PathSegment as S;
    let d = |a: tiny_skia::Point, b: tiny_skia::Point| {
        (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y))
    };
    let zero = tiny_skia::Point::zero();
    let (mut cur, mut start, mut len) = (zero, zero, 0.0f64);
    for seg in p.segments() {
        match seg {
            S::MoveTo(p) => {
                cur = p;
                start = p;
            }
            S::LineTo(p) => {
                len += d(cur, p);
                cur = p;
            }
            S::QuadTo(a, p) => {
                len += d(cur, a) + d(a, p);
                cur = p;
            }
            S::CubicTo(a, b, p) => {
                len += d(cur, a) + d(a, b) + d(b, p);
                cur = p;
            }
            S::Close => {
                len += d(cur, start);
                cur = start;
            }
        }
    }
    len
}

/// Running totals for the static render-cost bounds.
struct Budget {
    canvas_w: f64,
    canvas_h: f64,
    sx: f64,
    sy: f64,
    fill_area: f64,
    fill_cap: f64,
    dashes: f64,
    filter_ops: f64,
}

impl Budget {
    fn exceeded(&self) -> bool {
        !(self.fill_area <= self.fill_cap
            && self.dashes <= MAX_DASHES
            && self.filter_ops <= MAX_FILTER_OPS)
    }

    /// Bounding box in canvas pixels, clipped to the canvas.
    fn clipped_area(&self, r: tiny_skia::Rect) -> f64 {
        let span = |lo: f32, hi: f32, s: f64, max: f64| {
            let (a, b) = (
                (f64::from(lo) * s).clamp(0.0, max),
                (f64::from(hi) * s).clamp(0.0, max),
            );
            (b - a).max(0.0)
        };
        span(r.left(), r.right(), self.sx, self.canvas_w)
            * span(r.top(), r.bottom(), self.sy, self.canvas_h)
    }

    fn path(&mut self, p: &usvg::Path) {
        let bbox = if p.stroke().is_some() {
            p.abs_stroke_bounding_box()
        } else {
            p.abs_bounding_box()
        };
        // At least one pixel of work per path, even when it is off-canvas.
        self.fill_area += self.clipped_area(bbox).max(1.0);
        if let Some(dash) = p.stroke().and_then(|s| s.dasharray()) {
            let period: f64 = dash.iter().map(|v| f64::from(v.abs())).sum();
            let len = path_length(p.data());
            // every dash-array entry is one interval per period
            let per_period = dash.len() as f64;
            self.dashes += if period > 0.0 {
                len / period * per_period
            } else {
                f64::INFINITY
            };
        }
    }

    /// Filter work for one filtered layer of `lw` x `lh` pixels drawn with `ts`.
    fn filter(&mut self, f: &usvg::filter::Filter, ts: tiny_skia::Transform, lw: f64, lh: f64) {
        use usvg::filter::Kind as K;
        let px = lw * lh;
        let (ax, ay) = ts.get_scale();
        let (ax, ay) = (f64::from(ax), f64::from(ay));
        for p in f.primitives() {
            self.filter_ops += match p.kind() {
                K::Turbulence(t) => px * f64::from(t.num_octaves()) * OPS_TURBULENCE_PER_OCTAVE,
                K::Morphology(m) => {
                    // resvg: window min(ceil(r) * 2, side) per axis, per pixel
                    let wx = ((f64::from(m.radius_x().get()) * ax).ceil() * 2.0)
                        .min(lw)
                        .max(1.0);
                    let wy = ((f64::from(m.radius_y().get()) * ay).ceil() * 2.0)
                        .min(lh)
                        .max(1.0);
                    px * wx * wy * OPS_MORPHOLOGY_PER_TAP
                }
                // compositing per input over the whole layer
                K::Merge(m) => px * (m.inputs().len() as f64).max(1.0) * OPS_MERGE_PER_INPUT,
                K::Composite(_) | K::Blend(_) | K::DisplacementMap(_) => {
                    px * 2.0 * OPS_OTHER_PRIMITIVE
                }
                K::DiffuseLighting(_) | K::SpecularLighting(_) => px * 4.0 * OPS_OTHER_PRIMITIVE,
                K::ConvolveMatrix(c) => {
                    let taps = f64::from(c.matrix().columns()) * f64::from(c.matrix().rows());
                    px * taps.max(1.0) * OPS_CONVOLVE_PER_TAP
                }
                _ => px * OPS_OTHER_PRIMITIVE,
            };
        }
    }
}

/// Bounds the usvg tree size and resvg's own allocations: each isolated group renders
/// into a layer (up to 5x5 canvases in resvg), plus one clip and one mask pixmap of that
/// size and a result per filter primitive; every pattern fill renders a tile pixmap. The
/// sum over the whole tree (an upper bound on both peak memory and fill work) must stay
/// within two images of `max_pixels`.
fn check_raster_cost(
    tree: &usvg::Tree,
    cw: u32,
    ch: u32,
    sx: f64,
    sy: f64,
    limits: &Limits,
) -> Result<(), ForgeError> {
    let canvas = u64::from(cw) * u64::from(ch);
    let max_layer = canvas.saturating_mul(25);
    let budget = limits.max_pixels.saturating_mul(2);
    let px = |w: f64, h: f64| -> u64 {
        let side = |v: f64| {
            if v.is_finite() && v > 0.0 {
                v.ceil().min(1e12) as u64
            } else if v.is_finite() {
                0
            } else {
                u64::MAX
            }
        };
        side(w).saturating_mul(side(h))
    };
    let mut cost = canvas;
    let canvas_f = canvas as f64;
    let mut b = Budget {
        canvas_w: f64::from(cw),
        canvas_h: f64::from(ch),
        sx,
        sy,
        fill_area: 0.0,
        fill_cap: (canvas_f * MAX_FILL_FACTOR).min(MAX_FILL_AREA),
        dashes: 0.0,
        filter_ops: 0.0,
    };
    let mut nodes = 0u64;
    let mut stack: Vec<&usvg::Group> = vec![tree.root()];
    while let Some(g) = stack.pop() {
        for node in g.children() {
            nodes = nodes.saturating_add(1);
            if nodes > MAX_TREE_NODES {
                return Err(corrupt("svg too complex"));
            }
            match node {
                usvg::Node::Group(c) => {
                    if c.should_isolate() {
                        let bb = c.abs_layer_bounding_box();
                        let layer = px(
                            f64::from(bb.width()) * sx + 4.0,
                            f64::from(bb.height()) * sy + 4.0,
                        )
                        .min(max_layer);
                        let mut mult = 1u64;
                        // Each clip/mask in a chain renders into its own layer-sized pixmap.
                        let mut clip = c.clip_path();
                        while let Some(cp) = clip {
                            mult = mult.saturating_add(1);
                            stack.push(cp.root());
                            clip = cp.clip_path();
                        }
                        let mut mask = c.mask();
                        while let Some(m) = mask {
                            mult = mult.saturating_add(2);
                            stack.push(m.root());
                            mask = m.mask();
                        }
                        // layer side lengths as resvg allocates them (capped at 5 canvases)
                        let lw = (f64::from(bb.width()) * sx + 4.0)
                            .min(5.0 * b.canvas_w)
                            .max(1.0);
                        let lh = (f64::from(bb.height()) * sy + 4.0)
                            .min(5.0 * b.canvas_h)
                            .max(1.0);
                        let ts = tiny_skia::Transform::from_scale(sx as f32, sy as f32)
                            .pre_concat(c.abs_transform());
                        for f in c.filters() {
                            b.filter(f, ts, lw, lh);
                            let n = u64::try_from(f.primitives().len()).unwrap_or(u64::MAX);
                            mult = mult.saturating_add(n.saturating_add(2));
                            for p in f.primitives() {
                                if let usvg::filter::Kind::Image(img) = p.kind() {
                                    stack.push(img.root());
                                }
                            }
                        }
                        cost = cost.saturating_add(layer.saturating_mul(mult));
                    }
                    stack.push(c);
                }
                usvg::Node::Path(p) => {
                    b.path(p);
                    let paints = [p.fill().map(|f| f.paint()), p.stroke().map(|s| s.paint())];
                    for paint in paints.into_iter().flatten() {
                        if let usvg::Paint::Pattern(pat) = paint {
                            let (ax, ay) =
                                p.abs_transform().pre_concat(pat.transform()).get_scale();
                            let r = pat.rect();
                            cost = cost.saturating_add(px(
                                f64::from(r.width()) * f64::from(ax) * sx,
                                f64::from(r.height()) * f64::from(ay) * sy,
                            ));
                            stack.push(pat.root());
                        }
                    }
                }
                // No image loading and no text: nothing else allocates pixmaps.
                usvg::Node::Image(_) | usvg::Node::Text(_) => {}
            }
            if cost > budget || b.exceeded() {
                return Err(corrupt("svg too complex to render"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod plain_attr_tests {
    use super::plain_attr;

    fn first<'a>(doc: &'a roxmltree::Document<'a>) -> roxmltree::Node<'a, 'a> {
        doc.root_element()
    }

    #[test]
    fn matches_only_attributes_without_a_namespace() {
        // roxmltree >= 0.21 matches `attribute("a")` on the local name in ANY namespace and returns the
        // first one in document order; the size checks must keep seeing only the plain attribute.
        let doc = roxmltree::Document::parse("<e xmlns:n='urn:x' n:a='ns' a='plain'/>").unwrap();
        assert_eq!(
            first(&doc).attribute("a"),
            Some("ns"),
            "the premise: the library alone is not enough"
        );
        assert_eq!(plain_attr(first(&doc), "a"), Some("plain"));
    }

    #[test]
    fn a_namespaced_attribute_alone_is_not_a_plain_one() {
        let doc =
            roxmltree::Document::parse("<e xmlns:n='urn:x' n:style='x' xml:space='preserve'/>")
                .unwrap();
        assert_eq!(plain_attr(first(&doc), "style"), None);
        assert_eq!(plain_attr(first(&doc), "space"), None);
    }
}
