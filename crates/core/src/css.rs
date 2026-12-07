//! Bounds and a strict allow-list parser for SVG `<style>` sheets.
//!
//! usvg hands `<style>` text to simplecss, whose cost is not bounded (descendant
//! backtracking, every declaration of every matching rule applied to every element, the
//! declaration list cloned per selector of a list). Two independent lines of defence:
//!
//! 1. **Byte-level upper bounds** over the whole text (comments, `@media` and `@font-face`
//!    bodies included), which hold whatever simplecss makes of the declarations:
//!    - every simplecss declaration consumes one `:` byte, so `colons` bounds them;
//!    - every simplecss rule with declarations consumed one `{` and its selectors are
//!      separated by `,`, so `,` + `{` + 1 bounds the selectors;
//!    - usvg expands only the declarations named exactly `font` (14 attributes) and
//!      `marker` (3); a name equal to one of them is the substring `font` / `marker`
//!      (any case) followed by a byte that cannot continue a CSS name, so counting those
//!      occurrences bounds the heavy declarations.
//! 2. **A strict grammar** that refuses (never skips) everything outside a small subset,
//!    so every accepted rule's declaration block is exactly the `{ ... }` span simplecss
//!    reads for that rule. In particular a declaration value may not contain `*`, a `!`
//!    other than a final `!important`, nested or unclosed parentheses, or quotes, `;`,
//!    braces or comments inside parentheses (except one quoted string directly inside
//!    `url(...)`), and comments inside declaration blocks or between selectors may not
//!    contain braces. That makes the per-rule bound "selectors of the rule x `:` bytes of
//!    its block" hold as well; it is what charges a selector list for applying its
//!    declarations once per selector.
//!
//! All refusals return `Corrupt("svg stylesheet too complex")`.
//!
//! Accepted grammar (no backslash, no `<`, no NUL anywhere; non-ASCII only inside
//! comments, declaration values and skipped at-rule bodies):
//!
//! ```text
//! sheet       := (ws | comment | rule | import | font-face | media)*
//! import      := '@import' [^{};]* ';'
//! font-face   := '@font-face' ws* '{' [^{}]* '}'           (body skipped, as simplecss does)
//! media       := '@media' [^;{}"']* '{' body '}'            (body skipped, as simplecss does:
//!                body has no quotes, braces balance, nesting <= 4; its rules never apply)
//! rule        := selector gap (',' gap selector gap)* '{' declarations '}'
//! gap         := (ws | comment-nb)*                         (comment-nb: no braces inside)
//! selector    := compound (combinator compound)*           combinator: ws | '>' | '+'
//! compound    := simple+   (no whitespace or comment inside)
//! simple      := name | '*' | '.' ident | '#' ident | ':' pseudo | '[' name ('=' attr)? ']'
//! name        := ident ('|' ident)?
//! attr        := ident | '"' [^"{};\]\n]* '"' | '\'' [^'{};\]\n]* '\''
//! pseudo      := first-child | last-child | link | visited | hover | active | focus
//! declarations:= (gap | ';' | decl)*
//! decl        := '-'? ident gap ':' value
//! value       := (plain | comment-nb | quoted | group | '!important' gap &[;}])*
//! plain       := [A-Za-z0-9 \t\r\n#%.,+\-_/:=] | non-ASCII
//! quoted      := '"' [^"{};\n]{0,1024} '"' | '\'' [^'{};\n]{0,1024} '\''
//! group       := '(' (plain but not "/*")* ')'
//!              | 'url(' ws* string ws* ')'   (string: one quoted string without ( ) ; { } or quotes)
//! ```

use crate::ForgeError;
use crate::probe::corrupt;

/// Selectors (comma-separated parts of every rule) the strict parser found.
const MAX_SELECTORS: u64 = 2000;
/// usvg/simplecss matches every selector against every element.
const MAX_SELECTOR_MATCHES: u64 = 10_000_000;
/// Combinators (descendant, child, adjacent) per selector.
const MAX_COMBINATORS: u32 = 3;
/// simplecss backtracks through ancestors for every descendant combinator without
/// memoisation: an element at depth d costs about C(d, k) for k descendant combinators.
/// Measured at about 10 ns per unit natively, so this cap is roughly 1 s natively
/// (slower in wasm).
const MAX_DESCENDANT_WORK: f64 = 1e8;
/// Byte-level bound on declarations: `:` bytes in all style text.
const MAX_COLONS: u64 = 4000;
/// Byte-level bound on selectors: `,` + `{` + 1 per style text.
const MAX_SELECTOR_BOUND: u64 = 2000;
/// simplecss clones a rule's declaration list for every selector of its list; selector
/// bound x declaration bound caps the cloned declarations (about 40 bytes each).
const MAX_CLONED_DECLARATIONS: u64 = 1_000_000;
/// Memory usvg keeps per attribute of an element instance, not counting an owned value:
/// measured about 81-85 bytes per declaration write when every write is a distinct
/// property with a one-byte value.
pub(crate) const BYTES_PER_ATTRIBUTE: u64 = 85;
/// Memory budget for what usvg's svgtree parse keeps per element instance: attributes,
/// owned declaration values (style sheets and `style` attributes are copied with
/// `StringStorage::new_owned` for every instance, parse.rs `insert_attribute`) and text
/// (wasm32 has about 4 GiB shared by all workers).
pub(crate) const PARSE_MEMORY_BUDGET: u64 = 200 << 20;
/// Extra weight of a `font` shorthand (usvg writes 14 attributes for it).
const FONT_EXTRA: u64 = 13;
/// Extra weight of a `marker` shorthand (usvg writes 3 attributes for it).
const MARKER_EXTRA: u64 = 2;
/// simplecss builds every error with a row and column, counting from the start of the
/// text (stream.rs `gen_text_pos`), and it errors on every unitless number and every
/// `#` followed by a digit (lib.rs:502-560), so a long sheet or `style` attribute full of
/// numbers is quadratic. Bound: error sites x text length (measured about 0.26 ns per
/// unit natively, so about 0.5 s).
const MAX_POSITION_WORK: u64 = 2_000_000_000;
const MAX_QUOTED: usize = 1024;
/// Brace nesting inside a skipped `@media` block (the block itself is level 1).
const MAX_MEDIA_DEPTH: u32 = 4;

fn too() -> ForgeError {
    corrupt("svg stylesheet too complex")
}

/// Totals over every accepted style sheet of a document.
#[derive(Default)]
pub(crate) struct CssStats {
    /// Byte level: `:` bytes in all style text.
    pub(crate) colons: u64,
    /// Byte level: `,` + `{` + 1 for each style text.
    pub(crate) selector_bound: u64,
    /// Byte level: extra weight of `font` / `marker` names (see `shorthand_extra`).
    pub(crate) shorthand_extra: u64,
    /// Per rule: selectors x (`:` bytes + shorthand extra) of its declaration block.
    pub(crate) applied: u64,
    /// Per rule: selectors x (85 x (`:` bytes + shorthand extra) + value bytes), where
    /// the value bytes are the block's bytes (three times with a `marker` shorthand,
    /// which usvg writes into three attributes): memory per element instance.
    applied_bytes: u64,
    /// Error sites x text length, summed over sheets (see `MAX_POSITION_WORK`).
    position_work: u64,
    /// Selectors the strict parser found.
    pub(crate) selectors: u64,
    /// Selectors by number of descendant combinators (0..=3).
    by_descendants: [u64; 4],
}

fn count(b: &[u8], c: u8) -> u64 {
    b.iter().filter(|&&x| x == c).count() as u64
}

/// Byte that may continue a CSS name (ASCII part of simplecss's `is_name_char`; any
/// non-ASCII byte is treated as ending the name, which only over-counts).
fn name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

/// Occurrences of `font` / `marker` (ASCII case-insensitive) not followed by a name byte
/// bound the declarations whose name is exactly `font` or `marker`; returns their extra
/// weight (13 per `font`, 2 per `marker`).
fn shorthand_extra(b: &[u8]) -> u64 {
    let mut n = 0u64;
    for (i, &c) in b.iter().enumerate() {
        let (word, extra): (&[u8], u64) = match c | 0x20 {
            b'f' => (b"font", FONT_EXTRA),
            b'm' => (b"marker", MARKER_EXTRA),
            _ => continue,
        };
        let rest = b.get(i..).unwrap_or_default();
        if rest
            .get(..word.len())
            .is_some_and(|w| w.eq_ignore_ascii_case(word))
            && !rest.get(word.len()).is_some_and(|&c| name_byte(c))
        {
            n = n.saturating_add(extra);
        }
    }
    n
}

/// Upper bound on the errors simplecss reports while tokenizing `b` (each error scans
/// from the start of the text to its position). Every number or `#` term starts with a
/// byte in `[0-9+\-.#]`; a term never starts right after a digit (digits are consumed
/// greedily) unless it starts with `.`, so counting those bytes that are `.` or not
/// preceded by a digit bounds the term errors. Other errors (a bad name, a missing `:`,
/// a failed selector) end a declaration, block or selector, so they are bounded by the
/// `:`, `,` and `{` bytes.
fn error_sites(b: &[u8]) -> u64 {
    let mut sites = 0u64;
    let mut prev_digit = false;
    for &c in b {
        let term_start = c == b'.'
            || (matches!(c, b'0'..=b'9' | b'+' | b'-' | b'#') && !prev_digit)
            || matches!(c, b':' | b',' | b'{');
        if term_start {
            sites += 1;
        }
        prev_digit = c.is_ascii_digit();
    }
    sites
}

/// Owned value bytes usvg may copy for a declaration block or `style` value: its length,
/// three times when it may hold a `marker` shorthand (written to three attributes).
fn value_bytes(b: &[u8]) -> u64 {
    let len = b.len() as u64;
    // a `marker` name, matched as in `shorthand_extra`
    let marker = (0..b.len()).any(|i| {
        b.get(i..i + 6)
            .is_some_and(|w| w.eq_ignore_ascii_case(b"marker"))
            && !b.get(i + 6).is_some_and(|&c| name_byte(c))
    });
    if marker { len.saturating_mul(3) } else { len }
}

/// simplecss's error-position work for a `style` attribute value.
fn position_work(b: &[u8]) -> u64 {
    error_sites(b)
        .saturating_add(1)
        .saturating_mul(b.len() as u64)
}

/// What usvg parses per element instance (a `<use>` copy is parsed again): the element,
/// the attributes it keeps (XML attributes and inline `style` declarations, `font` and
/// `marker` weighted), the bytes it owns (inline `style` values and text), simplecss's
/// position work for its `style` attribute, its text bytes, its path vertices and its
/// `<tref>` elements.
#[derive(Clone, Copy, Default)]
pub(crate) struct Parsed {
    pub(crate) elements: u64,
    pub(crate) attributes: u64,
    pub(crate) bytes: u64,
    pub(crate) inline_work: u64,
    pub(crate) text: u64,
    pub(crate) vertices: u64,
    pub(crate) trefs: u64,
}

impl Parsed {
    /// One element with `attributes` XML attributes and an optional `style` attribute.
    pub(crate) fn element(attributes: usize, style: Option<&str>) -> Self {
        let (decls, bytes, work) = style.map_or((0, 0, 0), |v| {
            let b = v.as_bytes();
            (
                count(b, b':').saturating_add(shorthand_extra(b)),
                value_bytes(b),
                position_work(b),
            )
        });
        Parsed {
            elements: 1,
            attributes: (attributes as u64).saturating_add(decls),
            bytes,
            inline_work: work,
            ..Parsed::default()
        }
    }

    pub(crate) fn add(&mut self, o: &Parsed, elements_cap: u64) {
        self.elements = self.elements.saturating_add(o.elements).min(elements_cap);
        self.attributes = self.attributes.saturating_add(o.attributes);
        self.bytes = self.bytes.saturating_add(o.bytes);
        self.inline_work = self.inline_work.saturating_add(o.inline_work);
        self.text = self.text.saturating_add(o.text);
        self.vertices = self.vertices.saturating_add(o.vertices);
        self.trefs = self.trefs.saturating_add(o.trefs);
    }

    /// Memory of the attributes and owned bytes alone.
    pub(crate) fn memory(&self) -> u64 {
        BYTES_PER_ATTRIBUTE
            .saturating_mul(self.attributes)
            .saturating_add(self.bytes)
    }
}

/// Plain value byte (outside strings, comments and parentheses).
fn plain(c: u8) -> bool {
    c >= 0x80
        || c.is_ascii_alphanumeric()
        || matches!(
            c,
            b' ' | b'\t'
                | b'\r'
                | b'\n'
                | b'#'
                | b'%'
                | b'.'
                | b','
                | b'+'
                | b'-'
                | b'_'
                | b'/'
                | b':'
                | b'='
        )
}

struct Sel {
    descendants: u32,
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn at(&self, s: &[u8]) -> bool {
        self.b.get(self.i..).is_some_and(|r| r.starts_with(s))
    }

    fn ws(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.i > start
    }

    /// A comment at the current position; with `no_braces`, one containing `{` or `}` is
    /// refused (simplecss may count braces raw from inside a block or selector list).
    fn comment(&mut self, no_braces: bool) -> Result<bool, ForgeError> {
        if !self.at(b"/*") {
            return Ok(false);
        }
        let rest = self.b.get(self.i + 2..).unwrap_or_default();
        let end = rest.windows(2).position(|w| w == b"*/").ok_or_else(too)?;
        if no_braces
            && rest
                .get(..end)
                .is_some_and(|body| body.iter().any(|&c| c == b'{' || c == b'}'))
        {
            return Err(too());
        }
        self.i += 2 + end + 2;
        Ok(true)
    }

    /// Whitespace and comments between statements.
    fn ws_comments(&mut self) -> Result<(), ForgeError> {
        while self.ws() || self.comment(false)? {}
        Ok(())
    }

    /// Whitespace and brace-free comments (inside blocks and selector lists).
    fn gap(&mut self) -> Result<(), ForgeError> {
        while self.ws() || self.comment(true)? {}
        Ok(())
    }

    /// `-`? [A-Za-z_] [A-Za-z0-9_-]*
    fn ident(&mut self) -> Result<&[u8], ForgeError> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        if !self
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        {
            return Err(too());
        }
        while self.peek().is_some_and(name_byte) {
            self.i += 1;
        }
        Ok(self.b.get(start..self.i).unwrap_or_default())
    }

    fn name(&mut self) -> Result<(), ForgeError> {
        self.ident()?;
        if self.peek() == Some(b'|') {
            self.i += 1;
            self.ident()?;
        }
        Ok(())
    }

    fn quoted(&mut self, forbid_bracket: bool) -> Result<(), ForgeError> {
        let q = self.peek().ok_or_else(too)?;
        self.i += 1;
        let start = self.i;
        loop {
            let c = self.peek().ok_or_else(too)?;
            if c == q {
                break;
            }
            if matches!(c, b'{' | b'}' | b';' | b'\n' | b'\r') || (forbid_bracket && c == b']') {
                return Err(too());
            }
            self.i += 1;
        }
        if self.i - start > MAX_QUOTED {
            return Err(too());
        }
        self.i += 1;
        Ok(())
    }

    fn compound(&mut self) -> Result<(), ForgeError> {
        let mut simples = 0u32;
        loop {
            match self.peek() {
                Some(b'*') => self.i += 1,
                Some(b'.' | b'#') => {
                    self.i += 1;
                    self.ident()?;
                }
                Some(b':') => {
                    self.i += 1;
                    let p = self.ident()?;
                    if !matches!(
                        p,
                        b"first-child"
                            | b"last-child"
                            | b"link"
                            | b"visited"
                            | b"hover"
                            | b"active"
                            | b"focus"
                    ) {
                        return Err(too());
                    }
                }
                Some(b'[') => {
                    self.i += 1;
                    self.name()?;
                    if self.peek() == Some(b'=') {
                        self.i += 1;
                        match self.peek() {
                            Some(b'"' | b'\'') => self.quoted(true)?,
                            _ => {
                                self.ident()?;
                            }
                        }
                    }
                    if self.peek() != Some(b']') {
                        return Err(too());
                    }
                    self.i += 1;
                }
                Some(c) if c.is_ascii_alphabetic() || c == b'_' || c == b'-' => {
                    if simples > 0 {
                        return Err(too()); // a type selector only comes first
                    }
                    self.name()?;
                }
                _ => break,
            }
            simples += 1;
        }
        if simples == 0 {
            return Err(too());
        }
        Ok(())
    }

    /// One selector, followed by its gap; stops at `,` or `{`.
    fn selector(&mut self) -> Result<Sel, ForgeError> {
        let mut combinators = 0u32;
        let mut descendants = 0u32;
        self.compound()?;
        loop {
            let spaced = self.ws();
            if self.at(b"/*") {
                // a comment ends the selector: only the gap before `,` or `{` may follow
                self.gap()?;
                if !matches!(self.peek(), Some(b',' | b'{')) {
                    return Err(too());
                }
                break;
            }
            match self.peek() {
                Some(b'>' | b'+') => {
                    self.i += 1;
                    self.ws();
                }
                Some(b',' | b'{') | None => break,
                Some(_) if spaced => descendants += 1,
                Some(_) => return Err(too()),
            }
            combinators += 1;
            if combinators > MAX_COMBINATORS {
                return Err(too());
            }
            self.compound()?;
        }
        Ok(Sel { descendants })
    }

    /// Skip a `@media` block exactly as simplecss 0.2.2 does: `consume_at_rule` skips the
    /// prelude to the first `;` or `{` (lib.rs:300), then `consume_block` /
    /// `consume_until_block_end` (lib.rs:352-382) count raw `{`/`}` bytes, ignoring
    /// comments and strings, up to the matching `}`, which is consumed. simplecss never
    /// applies rules inside it. Accepted only when the prelude reaches `{` (no `;`, `}` or
    /// quote before it), the body has no quotes (so raw counting cannot disagree with any
    /// string-aware reading), nesting stays within `MAX_MEDIA_DEPTH`, and braces balance.
    fn media(&mut self) -> Result<(), ForgeError> {
        loop {
            match self.peek() {
                Some(b'{') => break,
                Some(b';' | b'}' | b'"' | b'\'') | None => return Err(too()),
                _ => self.i += 1,
            }
        }
        self.i += 1;
        let mut depth = 1u32;
        loop {
            match self.peek() {
                Some(b'{') => {
                    depth += 1;
                    if depth > MAX_MEDIA_DEPTH {
                        return Err(too());
                    }
                }
                Some(b'}') => {
                    depth -= 1;
                    if depth == 0 {
                        self.i += 1;
                        return Ok(());
                    }
                }
                Some(b'"' | b'\'') | None => return Err(too()),
                _ => {}
            }
            self.i += 1;
        }
    }

    /// `( ... )` in a value. simplecss skips from `(` to the first `)` byte ignoring
    /// everything (lib.rs:553-556), so the group may hold nothing that a string- or
    /// brace-aware reading would end elsewhere: no `(`, quotes, `;`, braces, comments,
    /// `*` or `!`. `url(` may hold one quoted string without `(`, `)`, `;`, braces or
    /// quotes, so simplecss's `)` is still the closing one.
    fn group(&mut self) -> Result<(), ForgeError> {
        let before = self.b.get(..self.i).unwrap_or_default();
        let is_url = before.len() >= 3
            && before
                .get(before.len() - 3..)
                .is_some_and(|w| w.eq_ignore_ascii_case(b"url"))
            && !before
                .len()
                .checked_sub(4)
                .and_then(|k| before.get(k))
                .is_some_and(|&c| name_byte(c));
        self.i += 1; // `(`
        if is_url {
            let save = self.i;
            self.ws();
            if let Some(q @ (b'"' | b'\'')) = self.peek() {
                self.i += 1;
                let start = self.i;
                loop {
                    match self.peek() {
                        Some(c) if c == q => break,
                        Some(b'(' | b')' | b';' | b'{' | b'}' | b'"' | b'\'' | b'\n' | b'\r')
                        | None => return Err(too()),
                        Some(_) => self.i += 1,
                    }
                }
                if self.i - start > MAX_QUOTED {
                    return Err(too());
                }
                self.i += 1;
                self.ws();
                if self.peek() != Some(b')') {
                    return Err(too());
                }
                self.i += 1;
                return Ok(());
            }
            self.i = save;
        }
        loop {
            match self.peek() {
                Some(b')') => {
                    self.i += 1;
                    return Ok(());
                }
                Some(b'/') if self.at(b"/*") => return Err(too()),
                Some(c) if plain(c) => self.i += 1,
                _ => return Err(too()),
            }
        }
    }

    /// A declaration value, up to (not including) `;` or `}`.
    fn value(&mut self) -> Result<(), ForgeError> {
        loop {
            match self.peek() {
                Some(b';' | b'}') => return Ok(()),
                Some(b'/') if self.at(b"/*") => {
                    self.comment(true)?;
                }
                Some(b'"' | b'\'') => self.quoted(false)?,
                Some(b'(') => self.group()?,
                Some(b'!') => {
                    // only a final `!important`: simplecss ends the value at any `!`
                    // and starts a new declaration after it (lib.rs:470-487)
                    self.i += 1;
                    if !self.at(b"important") {
                        return Err(too());
                    }
                    self.i += b"important".len();
                    self.gap()?;
                    return match self.peek() {
                        Some(b';' | b'}') => Ok(()),
                        _ => Err(too()),
                    };
                }
                Some(c) if plain(c) => self.i += 1,
                // `*` (IE hack: simplecss starts a new declaration), `)`, `{`, end, ...
                _ => return Err(too()),
            }
        }
    }

    /// Declarations up to and including the closing `}`.
    fn declarations(&mut self) -> Result<(), ForgeError> {
        loop {
            self.gap()?;
            match self.peek() {
                Some(b'}') => {
                    self.i += 1;
                    return Ok(());
                }
                Some(b';') => {
                    self.i += 1;
                    continue;
                }
                None => return Err(too()),
                _ => {}
            }
            self.ident()?;
            self.gap()?;
            if self.peek() != Some(b':') {
                return Err(too());
            }
            self.i += 1;
            self.value()?;
        }
    }
}

/// Bound one `<style>` text, parse it strictly, and add its statistics to `st`.
pub(crate) fn scan(text: &str, st: &mut CssStats) -> Result<(), ForgeError> {
    let b = text.as_bytes();
    if b.iter().any(|&c| c == b'\\' || c == b'<' || c == 0) {
        return Err(too());
    }
    // 1. byte-level bounds, independent of how anything parses
    let (mut colons, mut separators) = (0u64, 1u64);
    for &c in b {
        match c {
            b':' => colons += 1,
            b',' | b'{' => separators += 1,
            _ => {}
        }
    }
    st.colons = st.colons.saturating_add(colons);
    st.selector_bound = st.selector_bound.saturating_add(separators);
    if st.colons > MAX_COLONS
        || st.selector_bound > MAX_SELECTOR_BOUND
        || st.colons.saturating_mul(st.selector_bound) > MAX_CLONED_DECLARATIONS
    {
        return Err(too());
    }
    st.shorthand_extra = st.shorthand_extra.saturating_add(shorthand_extra(b));
    // 2. strict grammar
    let mut p = P { b, i: 0 };
    // simplecss errors happen while it tokenizes rules and at-rule names; comments
    // between statements and the raw-skipped `@font-face` / `@media` bodies (whose spans
    // the grammar makes match simplecss's) produce none, so a large data URI is free
    let mut sites = 1u64;
    loop {
        p.ws_comments()?;
        let Some(c) = p.peek() else { break };
        if c == b'@' {
            sites += 1;
            p.i += 1;
            let kw = p.ident()?;
            if kw.eq_ignore_ascii_case(b"import") {
                // simplecss skips to the first `;` or `{`; only `;` is accepted
                loop {
                    match p.peek() {
                        Some(b';') => break,
                        Some(b'{' | b'}') | None => return Err(too()),
                        _ => p.i += 1,
                    }
                }
                p.i += 1;
            } else if kw.eq_ignore_ascii_case(b"font-face") {
                p.ws();
                if p.peek() != Some(b'{') {
                    return Err(too());
                }
                p.i += 1;
                // simplecss counts braces; with none inside, the first `}` ends it
                loop {
                    match p.peek() {
                        Some(b'}') => break,
                        Some(b'{') | None => return Err(too()),
                        _ => p.i += 1,
                    }
                }
                p.i += 1;
            } else if kw.eq_ignore_ascii_case(b"media") {
                p.media()?;
            } else {
                return Err(too());
            }
            continue;
        }
        let rule_start = p.i;
        let mut sels = Vec::new();
        loop {
            sels.push(p.selector()?);
            match p.peek() {
                Some(b',') => {
                    p.i += 1;
                    p.gap()?;
                }
                Some(b'{') => break,
                _ => return Err(too()),
            }
        }
        p.i += 1;
        let start = p.i;
        p.declarations()?;
        let block = b.get(start..p.i).unwrap_or_default();
        let weight = count(block, b':').saturating_add(shorthand_extra(block));
        let bytes = BYTES_PER_ATTRIBUTE
            .saturating_mul(weight)
            .saturating_add(value_bytes(block));
        sites = sites.saturating_add(error_sites(b.get(rule_start..p.i).unwrap_or_default()));
        let n = sels.len() as u64;
        st.selectors = st.selectors.saturating_add(n);
        st.applied = st.applied.saturating_add(n.saturating_mul(weight));
        st.applied_bytes = st.applied_bytes.saturating_add(n.saturating_mul(bytes));
        if st.selectors > MAX_SELECTORS {
            return Err(too());
        }
        for s in sels {
            if let Some(k) = st.by_descendants.get_mut(s.descendants as usize) {
                *k = k.saturating_add(1);
            }
        }
    }
    st.position_work = st
        .position_work
        .saturating_add(sites.saturating_mul(b.len() as u64));
    if st.position_work > MAX_POSITION_WORK {
        return Err(too());
    }
    Ok(())
}

/// Document-level caps once every sheet has been scanned. Every declaration is assumed
/// to apply to every parsed element instance (no selector is trusted to match fewer).
/// `parsed` counts what usvg parses, `<use>` copies included (`parsed.elements` >=
/// `elements`); simplecss matches each copy against its XML node, so ancestor
/// backtracking for a copy is bounded by the deepest XML element. Attributes usvg keeps
/// (from XML, inline `style` and the style sheets) share one memory budget.
pub(crate) fn check(
    st: &CssStats,
    elements: u64,
    parsed: &Parsed,
    depth_hist: &[u64],
) -> Result<(), ForgeError> {
    let instances = parsed.elements.max(elements);
    let bytes_weighted = st.colons.saturating_add(st.shorthand_extra);
    // memory per instance from the sheets, times instances, plus what the document keeps
    let kept = |per_instance: u64| {
        per_instance
            .saturating_mul(instances)
            .saturating_add(parsed.memory())
    };
    if st.selectors.saturating_mul(instances) > MAX_SELECTOR_MATCHES
        || kept(BYTES_PER_ATTRIBUTE.saturating_mul(bytes_weighted)) > PARSE_MEMORY_BUDGET
        || kept(st.applied_bytes) > PARSE_MEMORY_BUDGET
        || st.position_work.saturating_add(parsed.inline_work) > MAX_POSITION_WORK
    {
        return Err(too());
    }
    let copies = (instances - elements) as f64;
    let deepest = depth_hist.len().saturating_sub(1) as f64;
    let choose = |d: f64, k: usize| match k {
        0 => 1.0,
        1 => d,
        2 => d * (d - 1.0) / 2.0,
        _ => d * (d - 1.0) * (d - 2.0) / 6.0,
    };
    let mut work = 0.0f64;
    for (k, &n) in st.by_descendants.iter().enumerate() {
        if n == 0 {
            continue;
        }
        let per_selector: f64 = depth_hist
            .iter()
            .enumerate()
            .map(|(d, &e)| e as f64 * choose(d as f64, k).max(1.0))
            .sum::<f64>()
            + copies * choose(deepest, k).max(1.0);
        work += n as f64 * per_selector;
    }
    if work > MAX_DESCENDANT_WORK {
        return Err(too());
    }
    Ok(())
}

#[cfg(test)]
#[path = "css_differential.rs"]
mod differential;
