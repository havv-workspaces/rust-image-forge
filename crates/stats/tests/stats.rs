//! Validation and aggregation of the anonymous log endpoint (`POST /api/events`).

use image_forge_stats::{
    CLEANUP_SQL, Counter, Event, FORMATS, MAX_BODY_BYTES, MAX_EVENTS, StatsError, UPSERT_SQL,
    aggregate, normalise_format, parse_events,
};

fn ev(src: &str, dst: &str, ok: bool) -> Event {
    Event {
        src: src.to_string(),
        dst: dst.to_string(),
        ok,
    }
}

fn body_of(n: usize) -> String {
    let item = r#"{"src":"png","dst":"webp","ok":true}"#;
    let items: Vec<&str> = std::iter::repeat_n(item, n).collect();
    format!("[{}]", items.join(","))
}

fn names(events: &[Event]) -> Vec<(&str, &str, bool)> {
    events
        .iter()
        .map(|e| (e.src.as_str(), e.dst.as_str(), e.ok))
        .collect()
}

#[test]
fn parses_valid_batch() {
    let body = br#"[{"src":"png","dst":"webp","ok":true},{"src":"svg","dst":"avif","ok":false}]"#;
    let events = parse_events(body).unwrap();
    assert_eq!(
        names(&events),
        vec![("png", "webp", true), ("svg", "avif", false)]
    );
}

#[test]
fn rejects_body_over_8k() {
    let body = vec![b' '; MAX_BODY_BYTES + 1];
    assert_eq!(parse_events(&body).unwrap_err(), StatsError::TooLarge);
    // A valid batch padded past the cap is still refused on size alone.
    let mut padded = br#"[{"src":"png","dst":"webp","ok":true}]"#.to_vec();
    padded.resize(MAX_BODY_BYTES + 1, b' ');
    assert_eq!(parse_events(&padded).unwrap_err(), StatsError::TooLarge);
    // Exactly at the cap the size check passes (and the content decides).
    padded.truncate(MAX_BODY_BYTES);
    assert_eq!(parse_events(&padded).unwrap().len(), 1);
}

#[test]
fn rejects_51_events() {
    assert_eq!(MAX_EVENTS, 50);
    let fifty = body_of(50);
    assert!(fifty.len() <= MAX_BODY_BYTES);
    assert_eq!(parse_events(fifty.as_bytes()).unwrap().len(), 50);
    let body = body_of(51);
    assert!(body.len() <= MAX_BODY_BYTES);
    assert_eq!(
        parse_events(body.as_bytes()).unwrap_err(),
        StatsError::TooMany
    );
}

#[test]
fn rejects_unknown_format() {
    let body = br#"[{"src":"exe","dst":"png","ok":true}]"#;
    assert_eq!(parse_events(body).unwrap_err(), StatsError::UnknownFormat);
    let body = br#"[{"src":"png","dst":"../etc/passwd","ok":true}]"#;
    assert_eq!(parse_events(body).unwrap_err(), StatsError::UnknownFormat);
    let body = br#"[{"src":"","dst":"png","ok":true}]"#;
    assert_eq!(parse_events(body).unwrap_err(), StatsError::UnknownFormat);
    // One bad item refuses the whole batch.
    let body = br#"[{"src":"png","dst":"gif","ok":true},{"src":"png","dst":"heic","ok":true}]"#;
    assert_eq!(parse_events(body).unwrap_err(), StatsError::UnknownFormat);
}

#[test]
fn normalises_jpg_to_jpeg() {
    let body = br#"[{"src":"JPG","dst":"tif","ok":true},{"src":"Png","dst":"WEBP","ok":false}]"#;
    let events = parse_events(body).unwrap();
    assert_eq!(
        names(&events),
        vec![("jpeg", "tiff", true), ("png", "webp", false)]
    );
}

#[test]
fn aggregate_merges_pairs() {
    let events = [
        ev("jpeg", "webp", true),
        ev("png", "jpeg", true),
        ev("jpeg", "webp", true),
        ev("jpeg", "webp", false),
    ];
    assert_eq!(
        aggregate(&events),
        vec![
            Counter {
                src: "jpeg",
                dst: "webp",
                ok: 2,
                failed: 1
            },
            Counter {
                src: "png",
                dst: "jpeg",
                ok: 1,
                failed: 0
            },
        ]
    );
}

#[test]
fn upsert_sql_has_one_statement_per_counter_not_per_event() {
    let events = parse_events(body_of(50).as_bytes()).unwrap();
    let counters = aggregate(&events);
    assert_eq!(counters.len(), 1);
    assert_eq!((counters[0].ok, counters[0].failed), (50, 0));
    // One SQL statement per counter: each template holds exactly one statement.
    assert!(!UPSERT_SQL.contains(';'));
    assert!(!CLEANUP_SQL.contains(';'));
}

#[test]
fn rejects_extra_keys() {
    let body = br#"[{"src":"png","dst":"webp","ok":true,"name":"holiday.jpg"}]"#;
    assert_eq!(parse_events(body).unwrap_err(), StatsError::BadJson);
    let missing = br#"[{"src":"png","dst":"webp"}]"#;
    assert_eq!(parse_events(missing).unwrap_err(), StatsError::BadJson);
    let duplicate = br#"[{"src":"png","dst":"webp","ok":true,"src":"gif"}]"#;
    assert_eq!(parse_events(duplicate).unwrap_err(), StatsError::BadJson);
}

#[test]
fn rejects_wrong_types() {
    for body in [
        &br#"[{"src":"png","dst":"webp","ok":1}]"#[..],
        br#"[{"src":"png","dst":"webp","ok":"true"}]"#,
        br#"[{"src":"png","dst":"webp","ok":null}]"#,
        br#"[{"src":1,"dst":"webp","ok":true}]"#,
        br#"[{"src":["png"],"dst":"webp","ok":true}]"#,
        br#"[{"src":{"a":"png"},"dst":"webp","ok":true}]"#,
        br#"[{"src":null,"dst":"webp","ok":true}]"#,
        br#"[["png","webp",true]]"#,
        br#"[[]]"#,
        br#"["png"]"#,
        br#"[null]"#,
    ] {
        assert_eq!(
            parse_events(body).unwrap_err(),
            StatsError::BadJson,
            "{}",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn rejects_non_array_json() {
    for body in [
        &br#"{"src":"png","dst":"webp","ok":true}"#[..],
        b"",
        b"   ",
        b"null",
        b"42",
        b"\"png\"",
        b"[",
        b"[{\"src\":\"png\",\"dst\":\"webp\",\"ok\":true}] trailing",
        b"[][]",
        b"\xEF\xBB\xBF[]",
    ] {
        assert_eq!(
            parse_events(body).unwrap_err(),
            StatsError::BadJson,
            "{}",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn rejects_invalid_utf8() {
    let body = b"[{\"src\":\"pn\xFF\",\"dst\":\"webp\",\"ok\":true}]";
    assert_eq!(parse_events(body).unwrap_err(), StatsError::BadJson);
    let outside_strings = b"[{\"src\":\"png\",\"dst\":\"webp\",\"ok\":true}]\xC0";
    assert_eq!(
        parse_events(outside_strings).unwrap_err(),
        StatsError::BadJson
    );
}

#[test]
fn accepts_text_plain_style_body_without_content_type_logic() {
    // Exactly what the browser client sends: JSON.stringify of the queue, as a text/plain
    // Blob. The parser only ever sees bytes, so the Content-Type header cannot matter.
    let body = r#"[{"src":"jpeg","dst":"png","ok":true},{"src":"qoi","dst":"pnm","ok":false}]"#;
    let events = parse_events(body.as_bytes()).unwrap();
    assert_eq!(
        names(&events),
        vec![("jpeg", "png", true), ("qoi", "pnm", false)]
    );
    // Insignificant whitespace is fine.
    let spaced = b" [ { \"src\" : \"gif\" , \"dst\" : \"bmp\" , \"ok\" : true } ]\n";
    assert_eq!(parse_events(spaced).unwrap().len(), 1);
}

#[test]
fn empty_array_is_ok_empty() {
    assert!(parse_events(b"[]").unwrap().is_empty());
    assert!(parse_events(b" [ ] ").unwrap().is_empty());
    assert!(aggregate(&[]).is_empty());
}

#[test]
fn allow_list_matches_core_formats() {
    let core: Vec<&str> = image_forge_core::Format::ALL
        .iter()
        .map(|f| f.name())
        .collect();
    assert_eq!(FORMATS.to_vec(), core);
    // Normalisation agrees with core's `from_name` on names, aliases, case and junk.
    let mut candidates: Vec<String> = [
        "jpg",
        "JPG",
        "Jpg",
        "tif",
        "TIF",
        "jpe",
        "jfif",
        "tiff ",
        " png",
        "exe",
        "",
        "svgz",
        "web",
        "webp\0",
        "\u{3c1}ng",
        "JPEG\u{301}",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for name in FORMATS {
        candidates.push(name.to_string());
        candidates.push(name.to_ascii_uppercase());
    }
    for c in &candidates {
        assert_eq!(
            normalise_format(c),
            image_forge_core::Format::from_name(c).map(|f| f.name()),
            "{c:?}"
        );
    }
}

#[test]
fn sql_constants_use_bound_params_only() {
    assert_eq!(
        UPSERT_SQL,
        "INSERT INTO daily_stats (day, src, dst, ok, failed) VALUES (date('now'), ?1, ?2, ?3, ?4) ON CONFLICT (day, src, dst) DO UPDATE SET ok = ok + excluded.ok, failed = failed + excluded.failed"
    );
    assert_eq!(
        CLEANUP_SQL,
        "DELETE FROM daily_stats WHERE day < date('now', '-7 days')"
    );
    for p in ["?1", "?2", "?3", "?4"] {
        assert_eq!(UPSERT_SQL.matches(p).count(), 1, "{p}");
    }
    assert_eq!(UPSERT_SQL.matches('?').count(), 4);
    assert!(!CLEANUP_SQL.contains('?'));
    // No interpolation placeholders, and the only quoted literals are the fixed date
    // arguments, so no input can ever be spliced into the statement text.
    for sql in [UPSERT_SQL, CLEANUP_SQL] {
        assert!(!sql.contains('{') && !sql.contains('}') && !sql.contains('"'));
        assert!(!sql.contains("--") && !sql.contains("/*"));
    }
    assert_eq!(UPSERT_SQL.matches('\'').count(), 2);
    assert_eq!(CLEANUP_SQL.matches('\'').count(), 4);
}

/// xorshift64*: deterministic pseudo-random events without a `rand` dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn aggregate_total_count_preserved() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..300 {
        // Small alphabets in some rounds so pairs repeat often.
        let alphabet = 1 + rng.pick(FORMATS.len());
        let n = rng.pick(MAX_EVENTS + 1);
        let events: Vec<Event> = (0..n)
            .map(|_| {
                ev(
                    FORMATS[rng.pick(alphabet)],
                    FORMATS[rng.pick(alphabet)],
                    !rng.next().is_multiple_of(3),
                )
            })
            .collect();
        let counters = aggregate(&events);
        let total: u64 = counters
            .iter()
            .map(|c| u64::from(c.ok) + u64::from(c.failed))
            .sum();
        assert_eq!(total, n as u64, "round {round}");
        // Sorted by (src, dst), one entry per pair.
        for w in counters.windows(2) {
            assert!((w[0].src, w[0].dst) < (w[1].src, w[1].dst), "round {round}");
        }
        // Per pair, ok and failed match a naive count.
        for c in &counters {
            let count = |ok: bool| {
                events
                    .iter()
                    .filter(|e| e.src == c.src && e.dst == c.dst && e.ok == ok)
                    .count()
            };
            assert_eq!(
                (c.ok as usize, c.failed as usize),
                (count(true), count(false)),
                "round {round}"
            );
            assert!(c.ok + c.failed > 0);
        }
    }
}

#[test]
fn aggregate_skips_names_outside_the_allow_list() {
    // `Event` fields are public, so a hand-built event could bypass `parse_events`.
    let events = [ev("exe", "png", true), ev("JPG", "png", false)];
    assert_eq!(
        aggregate(&events),
        vec![Counter {
            src: "jpeg",
            dst: "png",
            ok: 0,
            failed: 1
        }]
    );
}

#[test]
fn no_logging_macros_in_worker_or_stats() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // Built by concatenation so this file never matches its own needles.
    let macros = [
        concat!("console", "_log"),
        concat!("console", "_error"),
        concat!("console", "_warn"),
        concat!("console", "_debug"),
        // Direct web-sys / js-sys console calls (`web_sys::console::log_1`, ...).
        concat!("console", "::"),
        concat!("print", "ln!"),
        concat!("eprint", "ln!"),
        concat!("print", "!("),
        concat!("dbg", "!"),
    ];
    // Identifying request data the Worker must never read (case-insensitive).
    let reads = [
        concat!("cf-connecting", "-ip"),
        concat!("x-forwarded", "-for"),
        concat!("x-real", "-ip"),
        concat!("true-client", "-ip"),
        concat!("user", "-agent"),
        concat!("\"refe", "rer\""),
        concat!("\"or", "igin\""),
        concat!(".c", "f("),
    ];
    let mut checked = 0;
    for dir in ["stats/src", "worker/src"] {
        let mut stack = vec![root.join(dir)];
        while let Some(path) = stack.pop() {
            for entry in std::fs::read_dir(&path).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|e| e == "rs") {
                    let src = std::fs::read_to_string(&p).unwrap();
                    let lower = src.to_ascii_lowercase();
                    for m in macros {
                        assert!(!src.contains(m), "{} uses {m}", p.display());
                    }
                    for r in reads {
                        assert!(!lower.contains(r), "{} mentions {r}", p.display());
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(
        checked >= 2,
        "expected to scan the stats and worker sources"
    );
}

#[test]
fn errors_have_stable_display() {
    assert_eq!(StatsError::TooLarge.to_string(), "body too large");
    assert_eq!(StatsError::BadJson.to_string(), "malformed event batch");
    assert_eq!(StatsError::TooMany.to_string(), "too many events");
    assert_eq!(StatsError::UnknownFormat.to_string(), "unknown format");
}
