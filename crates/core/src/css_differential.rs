//! Differential property test: for every style sheet the strict parser accepts, what
//! simplecss 0.2.2 (the version usvg 0.49.0 uses) actually builds stays within the
//! bounds `scan` computed. Sheets are generated deterministically (xorshift) from valid
//! rules plus the hostile constructs of the round-3 re-review.

use std::collections::HashSet;

use super::{CssStats, scan};

/// What simplecss/usvg will do with one sheet.
struct Simplecss {
    /// Rules after the per-selector expansion (one per selector of a list).
    rules: u64,
    /// Declarations over all rules after the expansion.
    expanded: u64,
    /// Same, with `font` weighing 14 and `marker` 3.
    expanded_weighted: u64,
    /// Distinct declarations (the expansion clones them, so the name pointer is shared).
    unique: u64,
    unique_shorthand_extra: u64,
}

fn measure(text: &str) -> Simplecss {
    let sheet = simplecss::StyleSheet::parse(text);
    let mut seen = HashSet::new();
    let mut m = Simplecss {
        rules: sheet.rules.len() as u64,
        expanded: 0,
        expanded_weighted: 0,
        unique: 0,
        unique_shorthand_extra: 0,
    };
    for rule in &sheet.rules {
        for d in &rule.declarations {
            // usvg writes 14 attributes for `font`, 3 for `marker`
            let weight = match d.name {
                "font" => 14,
                "marker" => 3,
                _ => 1,
            };
            m.expanded += 1;
            m.expanded_weighted += weight;
            if seen.insert(d.name.as_ptr() as usize) {
                m.unique += 1;
                m.unique_shorthand_extra += weight - 1;
            }
        }
    }
    m
}

/// `Some(stats)` when the strict parser accepts the sheet.
fn bounds(text: &str) -> Option<CssStats> {
    let mut st = CssStats::default();
    scan(text, &mut st).ok().map(|()| st)
}

/// Checks the bounds; returns simplecss's distinct declaration count.
fn assert_within(text: &str, st: &CssStats) -> u64 {
    let m = measure(text);
    let ctx = || format!("sheet {text:?}");
    assert!(m.unique <= st.colons, "declarations: {}", ctx());
    assert!(
        m.unique_shorthand_extra <= st.shorthand_extra,
        "shorthands: {}",
        ctx()
    );
    assert!(m.rules <= st.selector_bound, "selector bound: {}", ctx());
    assert!(m.rules <= st.selectors, "parser selectors: {}", ctx());
    assert!(
        m.expanded <= st.colons * st.selector_bound,
        "cloned declarations: {}",
        ctx()
    );
    assert!(m.expanded_weighted <= st.applied, "applied: {}", ctx());
    m.unique
}

const SELECTORS: &[&str] = &[
    "*",
    "g",
    "rect",
    ".a",
    "#i",
    "g > .b",
    "svg|rect",
    "[a=\"x,y\"]",
    "rect:first-child",
    "rect:last-child",
    "a b c",
    "g + rect",
    ".a.b",
    "[inkscape|label=\"L\"] path",
    "RECT.A",
    "*.a",
];

const DECLARATIONS: &[&str] = &[
    "fill:red",
    "fill: url(#g)",
    "fill:url(\"#g\")",
    "fill:url( '#g' )",
    "font:1px a",
    "font-family:'Be Vietnam Pro', Roboto",
    "font-family:\u{5fae}\u{8f6f}\u{96c5}\u{9ed1}",
    "font-family:Ph\u{f4}ng ch\u{1eef}",
    "marker:url(#m)",
    "marker-start:none",
    "stroke:rgb(1,2,3)",
    "opacity:.5 !important",
    "fill:red /* \u{111}\u{1ecf} */",
    "-webkit-x:1",
    "stroke-dasharray:1,2",
    "fill:#fff",
    "FILL:RED",
    "font-size:12px",
    "filter:url(#f) blur(2px)",
    "Font:1px a",
    "marker : none",
];

/// Selectors and declarations simplecss reads without errors or commas, for the large
/// sheets (simplecss computes a text position from the start of the sheet for every
/// error, even for a unitless number, which makes error-heavy large sheets slow to parse
/// in a debug build; see `MAX_POSITION_WORK`).
const PLAIN_SELECTORS: &[&str] = &[
    "*", "g", "rect", ".a", "#i", "g > .b", "a b c", "g + rect", ".a.b", "RECT.A", "*.a",
];
const PLAIN_DECLARATIONS: &[&str] = &[
    "fill:red",
    "fill: url(#g)",
    "fill:url(\"#g\")",
    "font:1px a",
    "marker:url(#m)",
    "marker-start:none",
    "opacity:50% !important",
    "fill:red /* \u{111}\u{1ecf} */",
    "-webkit-x:1px",
    "fill:#fff",
    "FILL:RED",
    "font-size:12px",
    "filter:url(#f) blur(2px)",
    "Font:1px a",
    "marker : none",
    "font-family:\u{5fae}\u{8f6f}\u{96c5}\u{9ed1}",
    "font-family:Ph\u{f4}ng ch\u{1eef}",
];

/// Declarations after which simplecss abandons the rest of the block (a value byte it
/// cannot read, or an empty value); picked rarely so blocks stay long.
const ODD_DECLARATIONS: &[&str] = &[
    "font:italic bold 12px/30px Georgia, serif",
    "a:b:c",
    "x:%",
    "fill:",
    "x:a=b",
];

const HOSTILE: &[&str] = &[
    "!",
    "!x",
    "!important",
    "! important",
    "*",
    "*fill:red",
    "f(",
    ")",
    "(",
    "url(\"a)\")",
    "url(\"#g\")",
    "\"",
    "'",
    "{",
    "}",
    ";",
    ":",
    ",",
    "/* { */",
    "/* } */",
    "/* x */",
    "/*",
    "*/",
    "@media x{.a{fill:red}}",
    "@font-face{src:url(a)}",
    "@import \"a\";",
    "\u{e9}",
    "\u{1b0}",
    "\u{4e2d}",
    "f(}#i{b:c)",
    "fill:red!fill:red!",
    "font:1px a!",
    " ",
    "\n",
    ">",
    "+",
    "[",
    "]",
    "#",
    ".",
    "=",
    "%",
];

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from.get(self.next() % from.len()).copied().unwrap_or("")
    }
}

fn sheet(r: &mut Rng) -> String {
    let mut s = String::new();
    // sizes: a quarter tiny, most medium (tens of declarations), some near the caps
    let (rules, max_decls, max_selectors, large) = match r.next() % 64 {
        0..=15 => (1 + r.next() % 5, 5, 3, false),
        16..=62 => (10 + r.next() % 40, 8, 3, false),
        // up to the caps: ':' <= 4000 and (',' + '{') x ':' <= 1e6
        _ => (150 + r.next() % 150, 20, 1, true),
    };
    for _ in 0..rules {
        match r.next() % 10 {
            0 => s.push_str("@media print { .x { fill: red } } "),
            1 => s.push_str(
                "@font-face { font-family: \"R\"; src: url(data:font/woff2;base64,AAAA) } ",
            ),
            2 => s.push_str("/* \u{111}\u{1ecf} { } */ "),
            _ => {}
        }
        for k in 0..(1 + r.next() % max_selectors) {
            if k > 0 {
                s.push_str(if r.next().is_multiple_of(4) {
                    " /* c */ , "
                } else {
                    ", "
                });
            }
            s.push_str(r.pick(if large { PLAIN_SELECTORS } else { SELECTORS }));
        }
        s.push_str(if r.next().is_multiple_of(4) {
            " /* gap */ {"
        } else {
            " {"
        });
        for k in 0..(r.next() % max_decls) {
            if k > 0 {
                s.push(';');
            }
            s.push_str(if large {
                r.pick(PLAIN_DECLARATIONS)
            } else if r.next().is_multiple_of(25) {
                r.pick(ODD_DECLARATIONS)
            } else {
                r.pick(DECLARATIONS)
            });
        }
        if r.next().is_multiple_of(2) {
            s.push(';');
        }
        // one rule per line, as editors write them (simplecss reports a column for
        // every error by scanning back to the previous newline)
        s.push_str("}\n");
    }
    // half of the sheets get 1-3 hostile edits at random places
    if r.next().is_multiple_of(2) {
        for _ in 0..(1 + r.next() % 3) {
            let at = r.next() % (s.len() + 1);
            let at = (0..=at).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
            match r.next() % 4 {
                0 => {
                    let end = (at + 1 + r.next() % 4).min(s.len());
                    if s.is_char_boundary(end) {
                        s.replace_range(at..end, "");
                    }
                }
                1 => {
                    let piece: String = s.get(at..).unwrap_or("").chars().take(8).collect();
                    s.insert_str(at, &piece);
                }
                _ => s.insert_str(at, r.pick(HOSTILE)),
            }
        }
    }
    s
}

#[test]
fn simplecss_stays_within_the_bounds_of_accepted_sheets() {
    let mut r = Rng(0x1234_5678);
    let (mut accepted, mut refused) = (0u32, 0u32);
    // simplecss's distinct declarations in each accepted sheet
    let mut sizes = Vec::new();
    for _ in 0..4000 {
        let s = sheet(&mut r);
        match bounds(&s) {
            Some(st) => {
                accepted += 1;
                sizes.push(assert_within(&s, &st));
            }
            None => refused += 1,
        }
    }
    sizes.sort_unstable();
    let median = sizes.get(sizes.len() / 2).copied().unwrap_or(0);
    let max = sizes.last().copied().unwrap_or(0);
    eprintln!(
        "differential: {accepted} accepted, {refused} refused; declarations per accepted sheet: median {median}, max {max}"
    );
    // the property must have been exercised on both sides, and on large sheets
    assert!(accepted >= 1500, "accepted {accepted}, refused {refused}");
    assert!(refused >= 800, "accepted {accepted}, refused {refused}");
    assert!(median >= 40, "median {median}");
    assert!(max >= 2500, "max {max}");
}

#[test]
fn reviewer_constructs_are_refused() {
    for s in [
        // (a) `!` and `*` end a simplecss value and start a new declaration
        "*{fill:red!fill:red!fill:red}",
        "*{fill:red!important fill:red}",
        "*{fill:red *fill:red *fill:red}",
        "*{font:1px a!font:1px a}",
        "*{fill:red ! important}",
        // (b) function skipping crosses `}`
        "*{a:f(}#i{b:c);fill:red;fill:red}",
        "*{a:f(;fill:red)}",
        // (c) quote inside a function
        "*{fill:url(\"a)\");x:\"!fill:red!fill:red\"}",
        "*{fill:f(\"x\")}",
        "*{fill:url(\"#g\" x)}",
    ] {
        assert!(bounds(s).is_none(), "{s:?}");
    }
}

#[test]
fn accepted_usability_sheets_stay_within_bounds() {
    for s in [
        ".a{fill:url(\"#g\")} .b{fill:url( '#g' )} .c{fill:url(#g)}",
        "/* M\u{e0}u ch\u{1ee7} \u{111}\u{1ea1}o { } */ .t{font-family:'Be Vietnam Pro', Roboto}",
        ".a{fill:red /* \u{111}\u{1ecf} */ ; stroke : blue /* x */}",
        ".a /* x */ , .b/* y */{fill:red}",
        ".a{fill:red !important}",
        ".t{font:italic bold 12px/30px Georgia, serif; marker:url(#m)}",
        ".t{font-family:\u{5fae}\u{8f6f}\u{96c5}\u{9ed1}, \u{5b8b}\u{4f53}}",
        "@media (prefers-color-scheme: dark) { .a { fill: blue } } .a{fill:red}",
    ] {
        let st = bounds(s).unwrap_or_else(|| panic!("refused {s:?}"));
        assert_within(s, &st);
    }
}

/// The round-3 re-review reproducers, scaled down: refused by the byte-level bounds or
/// the grammar in well under a millisecond each.
#[test]
fn scaled_reproducers_are_refused() {
    let quote = format!(";x:\"!{}fill:red\"", "fill:red!".repeat(112));
    for s in [
        format!("*{{{}}}", "fill:red!".repeat(28_000)),
        format!("*{{{}}}", "fill:red!important ".repeat(10_000)),
        format!("*{{fill:red {}}}", "*fill:red ".repeat(10_000)),
        format!("*{{{}}}", "font:1px a!".repeat(5_000)),
        format!("{}*{{{}}}", "*,".repeat(1998), "fill:red!".repeat(27_000)),
        format!("*{{a:f(}}#i{{b:c);{}}}", "fill:red;".repeat(1998)),
        format!("*{{fill:url(\"a)\"){}}}", quote.repeat(200)),
        // the grammar alone (within the byte-level caps)
        format!("*{{{}}}", "fill:red!".repeat(100)),
        format!("*{{a:f(}}#i{{b:c);{}}}", "fill:red;".repeat(10)),
    ] {
        assert!(bounds(&s).is_none(), "{}", s.get(..40).unwrap_or(&s));
    }
}
