//! Strict allow-list parser for SVG `<style>` sheets.
//!
//! usvg hands `<style>` text to simplecss, whose matching cost is not bounded
//! (descendant backtracking, every declaration applied to every matching element, the
//! declaration list cloned per selector). Counting tokens loosely is not enough, because
//! any difference between a loose scanner and simplecss's own tokenisation can hide a
//! rule. So this module ACCEPTS ONLY a small, unambiguous subset and refuses everything
//! else with `Corrupt("svg stylesheet too complex")`; nothing is ever skipped silently.
//!
//! `@media` and `@font-face` bodies are skipped exactly the way simplecss skips at-rules
//! (raw brace counting), so they cost nothing at match time; they still count toward the
//! 256 KiB sheet cap enforced by the caller.
//!
//! Accepted grammar (ASCII only, no backslash anywhere, no `<`, no NUL):
//!
//! ```text
//! sheet       := (ws | comment | rule | import | font-face)*
//! import      := '@import' [^{};]* ';'
//! font-face   := '@font-face' ws* '{' [^{}]* '}'           (body skipped, as simplecss does)
//! media       := '@media' [^;{}"']* '{' body '}'            (body skipped, as simplecss does:
//!                body has no quotes, braces balance, nesting <= 4; its rules never apply)
//! rule        := selector (',' selector)* '{' declarations '}'
//! selector    := compound (combinator compound)*           combinator: ws | '>' | '+'
//! compound    := simple+   (no whitespace inside)
//! simple      := name | '*' | '.' ident | '#' ident | ':' pseudo | '[' name ('=' attr)? ']'
//! name        := ident ('|' ident)?
//! attr        := ident | '"' [^"{};\]\n]* '"' | '\'' [^'{};\]\n]* '\''
//! pseudo      := first-child | last-child | link | visited | hover | active | focus
//! declarations:= (ws | comment)* (decl ((ws|comment)* ';' (ws|comment)* decl)* ';'?)?
//! decl        := '-'? ident ws* ':' value
//! value       := ([A-Za-z0-9 \t\r\n#%.,()+\-_/!:*=] | quoted)+   (no "/*", no braces, no ';')
//! quoted      := '"' [^"{};\n]{0,1024} '"' | '\'' [^'{};\n]{0,1024} '\''
//! ```
//!
//! Every accepted rule ends at the same `{` / `}` that simplecss finds (no braces can
//! appear inside selectors, values or the `@font-face` body), so the counts below are
//! upper bounds on what simplecss and usvg will do.

use crate::ForgeError;
use crate::probe::corrupt;

/// Selectors (comma-separated parts of every rule) in all style sheets.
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
const MAX_DECLARATIONS: u64 = 2000;
/// simplecss clones a rule's declaration list for every selector of its list.
const MAX_CLONED_DECLARATIONS: u64 = 100_000;
/// usvg applies every declaration of every matching rule to every element, expanding
/// shorthands; weighted declarations x matched elements.
const MAX_DECLARATION_APPLICATIONS: u64 = 10_000_000;
const MAX_QUOTED: usize = 1024;
/// Brace nesting inside a skipped `@media` block (the block itself is level 1).
const MAX_MEDIA_DEPTH: u32 = 4;
/// Shorthands usvg expands into many attributes.
const SHORTHAND_WEIGHT: u64 = 14;

fn too() -> ForgeError {
    corrupt("svg stylesheet too complex")
}

/// Totals over every accepted style sheet of a document.
#[derive(Default)]
pub(crate) struct CssStats {
    selectors: u64,
    /// Selectors by number of descendant combinators (0..=3).
    by_descendants: [u64; 4],
    declarations: u64,
    /// Weighted declarations of selectors that may match any element.
    applied_any: u64,
    /// Weighted declarations of `#id` selectors (match at most one element).
    applied_id: u64,
}

struct Sel {
    descendants: u32,
    id_only: bool,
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

    fn comment(&mut self) -> Result<bool, ForgeError> {
        if !self.at(b"/*") {
            return Ok(false);
        }
        let rest = self.b.get(self.i + 2..).unwrap_or_default();
        let end = rest.windows(2).position(|w| w == b"*/").ok_or_else(too)?;
        self.i += 2 + end + 2;
        Ok(true)
    }

    fn ws_comments(&mut self) -> Result<(), ForgeError> {
        while self.ws() || self.comment()? {}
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
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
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

    /// One compound selector; returns whether it is exactly `#ident`.
    fn compound(&mut self) -> Result<bool, ForgeError> {
        let mut simples = 0u32;
        let mut id_only = false;
        loop {
            match self.peek() {
                Some(b'*') => self.i += 1,
                Some(b'.') => {
                    self.i += 1;
                    self.ident()?;
                }
                Some(b'#') => {
                    self.i += 1;
                    self.ident()?;
                    id_only = simples == 0;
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
            if simples > 1 {
                id_only = false;
            }
        }
        if simples == 0 {
            return Err(too());
        }
        Ok(id_only)
    }

    fn selector(&mut self) -> Result<Sel, ForgeError> {
        let mut combinators = 0u32;
        let mut descendants = 0u32;
        let mut id_only = self.compound()?;
        loop {
            let spaced = self.ws();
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
            id_only = false;
        }
        Ok(Sel {
            descendants,
            id_only,
        })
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

    /// Declarations up to and including the closing `}`; returns (count, weighted).
    fn declarations(&mut self) -> Result<(u64, u64), ForgeError> {
        let (mut count, mut weighted) = (0u64, 0u64);
        loop {
            self.ws_comments()?;
            match self.peek() {
                Some(b'}') => {
                    self.i += 1;
                    return Ok((count, weighted));
                }
                Some(b';') => {
                    self.i += 1;
                    continue;
                }
                None => return Err(too()),
                _ => {}
            }
            let prop = self.ident()?.to_ascii_lowercase();
            self.ws_comments()?;
            if self.peek() != Some(b':') {
                return Err(too());
            }
            self.i += 1;
            loop {
                match self.peek() {
                    Some(b';' | b'}') => break,
                    Some(b'"' | b'\'') => self.quoted(false)?,
                    Some(b'/') if self.at(b"/*") => return Err(too()),
                    Some(c)
                        if c.is_ascii_alphanumeric()
                            || matches!(
                                c,
                                b' ' | b'\t'
                                    | b'\r'
                                    | b'\n'
                                    | b'#'
                                    | b'%'
                                    | b'.'
                                    | b','
                                    | b'('
                                    | b')'
                                    | b'+'
                                    | b'-'
                                    | b'_'
                                    | b'/'
                                    | b'!'
                                    | b':'
                                    | b'*'
                                    | b'='
                            ) =>
                    {
                        self.i += 1
                    }
                    _ => return Err(too()),
                }
            }
            count += 1;
            weighted += match prop.as_slice() {
                b"font" | b"font-variant" | b"marker" => SHORTHAND_WEIGHT,
                _ => 1,
            };
            if count > MAX_DECLARATIONS {
                return Err(too());
            }
        }
    }
}

/// Parse one `<style>` text strictly and add its statistics to `st`.
pub(crate) fn scan(text: &str, st: &mut CssStats) -> Result<(), ForgeError> {
    let b = text.as_bytes();
    if b.iter()
        .any(|&c| c >= 0x80 || c == b'\\' || c == b'<' || c == 0)
    {
        return Err(too());
    }
    let mut p = P { b, i: 0 };
    loop {
        p.ws_comments()?;
        let Some(c) = p.peek() else { break };
        if c == b'@' {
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
        let mut sels = Vec::new();
        loop {
            sels.push(p.selector()?);
            match p.peek() {
                Some(b',') => {
                    p.i += 1;
                    p.ws();
                }
                Some(b'{') => break,
                _ => return Err(too()),
            }
        }
        p.i += 1;
        let (count, weighted) = p.declarations()?;
        let n = sels.len() as u64;
        st.selectors = st.selectors.saturating_add(n);
        st.declarations = st.declarations.saturating_add(count);
        if st.selectors > MAX_SELECTORS
            || st.declarations > MAX_DECLARATIONS
            || count.saturating_mul(n) > MAX_CLONED_DECLARATIONS
        {
            return Err(too());
        }
        for s in sels {
            if let Some(k) = st.by_descendants.get_mut(s.descendants as usize) {
                *k = k.saturating_add(1);
            }
            if s.id_only {
                st.applied_id = st.applied_id.saturating_add(weighted);
            } else {
                st.applied_any = st.applied_any.saturating_add(weighted);
            }
        }
    }
    Ok(())
}

/// Document-level caps once every sheet has been scanned.
pub(crate) fn check(st: &CssStats, elements: u64, depth_hist: &[u64]) -> Result<(), ForgeError> {
    if st.selectors.saturating_mul(elements) > MAX_SELECTOR_MATCHES
        || st
            .applied_any
            .saturating_mul(elements)
            .saturating_add(st.applied_id)
            > MAX_DECLARATION_APPLICATIONS
    {
        return Err(too());
    }
    let choose = |d: f64, k: usize| match k {
        0 => 1.0,
        1 => d,
        2 => d * (d - 1.0) / 2.0,
        _ => d * (d - 1.0) * (d - 2.0) / 6.0,
    };
    let mut work = 0.0f64;
    for (k, &count) in st.by_descendants.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let per_selector: f64 = depth_hist
            .iter()
            .enumerate()
            .map(|(d, &n)| n as f64 * choose(d as f64, k).max(1.0))
            .sum();
        work += count as f64 * per_selector;
    }
    if work > MAX_DESCENDANT_WORK {
        return Err(too());
    }
    Ok(())
}
