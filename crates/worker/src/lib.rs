//! Cloudflare Worker glue over `image-forge-stats`.
//!
//! - `POST /api/events`: first the `EVENTS_LIMIT` rate limiter (one constant key, so it guards the D1
//!   write budget and cannot tell clients apart; every POST counts, valid or not; over the limit ->
//!   `429`; no binding or a limiter error -> allowed), then the capped body read -> `parse_events` -> `aggregate` -> one D1
//!   `batch()` of bound `UPSERT_SQL` statements (one per counter) -> `204`. D1 failures
//!   are swallowed (best-effort counters): the answer is still `204`.
//! - Any other method on `/api/events` (HEAD and OPTIONS included): `405` with
//!   `Allow: POST`.
//! - Any other path (matching is exact and case-sensitive): `404`. There is no static
//!   asset fallback: the platform serves assets before the Worker runs, and the deploy
//!   config (`run_worker_first = ["/api/*"]`) only sends `/api/*` here.
//! - Every response carries the API header set (`API_HEADERS`) and an empty body.
//! - Daily cron: `CLEANUP_SQL`.
//!
//! Privacy: nothing is logged and no request metadata is read. The only request header
//! looked at is `Content-Length` (for the size cap); IP, user agent, referrer, origin and
//! the `cf` object are never touched (enforced by `clippy.toml` and a source-scan test in
//! the stats crate). No CORS headers are sent: the endpoint is same-origin only.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use futures_util::StreamExt;
use image_forge_stats::{
    CLEANUP_SQL, Counter, MAX_BODY_BYTES, StatsError, UPSERT_SQL, aggregate, parse_events,
};
use worker::wasm_bindgen::JsValue;
use worker::{D1PreparedStatement, Env, Method, Request, Response, Result};

/// The one API path.
pub const EVENTS_PATH: &str = "/api/events";
/// D1 binding name (wrangler config).
pub const DB_BINDING: &str = "DB";
/// Rate-limit binding name (wrangler config, `[[ratelimits]]`).
pub const RATE_LIMIT_BINDING: &str = "EVENTS_LIMIT";
/// The one bucket every request counts against. Deliberately constant: it protects the D1 write
/// budget, it does not (and must not) tell clients apart, so no IP or header is ever read for it.
pub const RATE_LIMIT_KEY: &str = "events";
/// Status for a request over the limit.
pub const TOO_MANY_STATUS: u16 = 429;

/// What the limiter says about a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    TooMany,
}

/// `Some(success)` is the limiter's answer; `None` (binding missing or the call failed) allows:
/// the counters are best-effort and a limiter hiccup must not turn into an outage.
pub fn decide(limiter_success: Option<bool>) -> Decision {
    match limiter_success {
        Some(false) => Decision::TooMany,
        Some(true) | None => Decision::Allow,
    }
}

/// Headers set on every response the Worker builds.
pub const API_HEADERS: [(&str, &str); 4] = [
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cache-Control", "no-store"),
    (
        "Content-Security-Policy",
        "default-src 'none'; frame-ancestors 'none'",
    ),
];

/// What a request is routed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// `POST /api/events`.
    Events,
    /// Any other method on `/api/events`.
    EventsMethodNotAllowed,
    /// Every other path, whatever the method: `404`.
    NotFound,
}

/// Routes on the exact, case-sensitive path (without the query string, which the caller
/// strips). Only `/api/events` exists.
pub fn route(method: &Method, path: &str) -> Route {
    match (path == EVENTS_PATH, method) {
        (true, Method::Post) => Route::Events,
        (true, _) => Route::EventsMethodNotAllowed,
        (false, _) => Route::NotFound,
    }
}

/// HTTP status for a refused body: `413` for size, `400` for everything else.
pub fn status_for(err: StatsError) -> u16 {
    match err {
        StatsError::TooLarge => 413,
        StatsError::BadJson | StatsError::TooMany | StatsError::UnknownFormat => 400,
    }
}

/// `true` when a declared `Content-Length` already exceeds the cap. A missing or
/// unparsable value is not refused here: the capped read decides.
pub fn declared_too_large(content_length: Option<&str>) -> bool {
    content_length
        .and_then(|v| v.trim().parse::<u64>().ok())
        .is_some_and(|n| n > MAX_BODY_BYTES as u64)
}

/// Accumulates body chunks up to `MAX_BODY_BYTES`; `Err(TooLarge)` as soon as the total
/// would exceed it, so at most one chunk past the cap is ever held.
#[derive(Debug, Default)]
pub struct CappedBody {
    bytes: Vec<u8>,
}

impl CappedBody {
    pub fn push(&mut self, chunk: &[u8]) -> std::result::Result<(), StatsError> {
        if chunk.len() > MAX_BODY_BYTES.saturating_sub(self.bytes.len()) {
            return Err(StatsError::TooLarge);
        }
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

fn with_headers(mut resp: Response, headers: &[(&str, &str)]) -> Result<Response> {
    let h = resp.headers_mut();
    for (name, value) in headers {
        h.set(name, value)?;
    }
    Ok(resp)
}

/// An empty-bodied API response with the strict header set.
fn api_response(status: u16) -> Result<Response> {
    with_headers(Response::empty()?.with_status(status), &API_HEADERS)
}

fn method_not_allowed() -> Result<Response> {
    let resp = api_response(405)?;
    resp.headers().set("Allow", "POST")?;
    Ok(resp)
}

/// Reads the body with the cap enforced while streaming.
async fn read_capped(req: &mut Request) -> std::result::Result<Vec<u8>, StatsError> {
    // `stream()` fails only when there is no body: treat that as an empty body.
    let Ok(mut stream) = req.stream() else {
        return Ok(Vec::new());
    };
    let mut body = CappedBody::default();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| StatsError::BadJson)?;
        body.push(&chunk)?;
    }
    Ok(body.into_bytes())
}

#[allow(clippy::disallowed_methods)] // Content-Length only; no other header is read.
fn content_length(req: &Request) -> Option<String> {
    req.headers().get("Content-Length").ok().flatten()
}

fn upsert(db: &worker::D1Database, c: &Counter) -> Result<D1PreparedStatement> {
    db.prepare(UPSERT_SQL).bind(&[
        JsValue::from_str(c.src),
        JsValue::from_str(c.dst),
        JsValue::from(c.ok),
        JsValue::from(c.failed),
    ])
}

/// Best-effort write of all counters in one D1 batch. Every failure is dropped silently.
async fn record(env: &Env, counters: &[Counter]) {
    let Ok(db) = env.d1(DB_BINDING) else {
        return;
    };
    let Ok(statements) = counters
        .iter()
        .map(|c| upsert(&db, c))
        .collect::<Result<Vec<_>>>()
    else {
        return;
    };
    let _ = db.batch(statements).await;
}

/// The status to answer with instead of processing the request, if any.
pub fn gate(decision: Decision) -> Option<u16> {
    match decision {
        Decision::Allow => None,
        Decision::TooMany => Some(TOO_MANY_STATUS),
    }
}

/// Asks the rate limiter (if bound) before any body is read.
async fn limiter_decision(env: &Env) -> Decision {
    let answer = match env.rate_limiter(RATE_LIMIT_BINDING) {
        Ok(limiter) => limiter
            .limit(RATE_LIMIT_KEY.to_string())
            .await
            .ok()
            .map(|o| o.success),
        Err(_) => None,
    };
    decide(answer)
}

async fn post_events(mut req: Request, env: &Env) -> Result<Response> {
    if let Some(status) = gate(limiter_decision(env).await) {
        return api_response(status);
    }
    if declared_too_large(content_length(&req).as_deref()) {
        return api_response(413);
    }
    let parsed = match read_capped(&mut req).await {
        Ok(body) => parse_events(&body),
        Err(e) => Err(e),
    };
    let events = match parsed {
        Ok(events) => events,
        Err(e) => return api_response(status_for(e)),
    };
    if !events.is_empty() {
        record(env, &aggregate(&events)).await;
    }
    api_response(204)
}

async fn handle(req: Request, env: &Env) -> Result<Response> {
    let path = req.path();
    match route(&req.method(), &path) {
        Route::Events => post_events(req, env).await,
        Route::EventsMethodNotAllowed => method_not_allowed(),
        Route::NotFound => api_response(404),
    }
}

/// Runtime entry points. `#[event(fetch)]` expands to glue whose error branches call the
/// SDK's console error macro when the handler returns `Err` or its response cannot be
/// converted. `fetch` below never returns `Err` (every failure becomes a bare `500`), and the
/// responses it builds convert without error, so those branches do not run; the lint
/// allowance is scoped to this module so the ban still holds for the rest of the crate.
#[allow(clippy::disallowed_macros)]
mod entry {
    use super::{CLEANUP_SQL, DB_BINDING, api_response, handle};
    use worker::{Context, Env, Request, Response, Result, ScheduleContext, ScheduledEvent, event};

    #[event(fetch)]
    async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
        match handle(req, &env).await {
            Ok(resp) => Ok(resp),
            Err(_) => api_response(500).or_else(|_| Ok(Response::empty()?.with_status(500))),
        }
    }

    #[event(scheduled)]
    async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
        // Errors are dropped without recording any text; the next run retries the delete.
        if let Ok(db) = env.d1(DB_BINDING) {
            let _ = db.prepare(CLEANUP_SQL).run().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_METHODS: [Method; 7] = [
        Method::Get,
        Method::Head,
        Method::Post,
        Method::Put,
        Method::Delete,
        Method::Options,
        Method::Patch,
    ];

    #[test]
    fn routes_post_events_only() {
        assert_eq!(route(&Method::Post, "/api/events"), Route::Events);
        for m in ALL_METHODS.iter().filter(|m| **m != Method::Post) {
            assert_eq!(
                route(m, "/api/events"),
                Route::EventsMethodNotAllowed,
                "{m:?}"
            );
        }
    }

    #[test]
    fn every_other_path_is_not_found_for_every_method() {
        // No asset fallback: under the deploy config (`run_worker_first = ["/api/*"]`)
        // only `/api/*` paths reach the Worker, and none of them is an asset.
        for p in [
            "/",
            "/index.html",
            "/api",
            "/api/",
            "/api/foo",
            "/api/events/",
            "/api/eventsx",
            "/api/events/x",
            "/API/events",
            "/api/Events",
            "/api//events",
            "//api/events",
            "",
        ] {
            for m in &ALL_METHODS {
                assert_eq!(route(m, p), Route::NotFound, "{m:?} {p:?}");
            }
        }
    }
    #[test]
    fn status_mapping() {
        assert_eq!(status_for(StatsError::TooLarge), 413);
        assert_eq!(status_for(StatsError::BadJson), 400);
        assert_eq!(status_for(StatsError::TooMany), 400);
        assert_eq!(status_for(StatsError::UnknownFormat), 400);
    }

    #[test]
    fn content_length_precheck() {
        assert!(!declared_too_large(None));
        assert!(!declared_too_large(Some("8192")));
        assert!(declared_too_large(Some("8193")));
        assert!(declared_too_large(Some(" 99999999999 ")));
        assert!(!declared_too_large(Some("abc")));
        assert!(!declared_too_large(Some("-1")));
    }

    #[test]
    fn capped_body_refuses_past_the_cap() {
        let mut b = CappedBody::default();
        assert!(b.push(&[b'a'; 8000]).is_ok());
        assert!(b.push(&[b'a'; 192]).is_ok());
        assert_eq!(b.push(b"a"), Err(StatsError::TooLarge));
        assert_eq!(b.into_bytes().len(), MAX_BODY_BYTES);
        let mut big = CappedBody::default();
        assert_eq!(
            big.push(&vec![0; MAX_BODY_BYTES + 1]),
            Err(StatsError::TooLarge)
        );
    }

    #[test]
    fn rate_limit_decision_never_fails_closed() {
        assert_eq!(decide(Some(true)), Decision::Allow);
        assert_eq!(decide(Some(false)), Decision::TooMany);
        // Binding missing (older runtime, local run) or the call failed: counters stay best-effort.
        assert_eq!(decide(None), Decision::Allow);
    }

    #[test]
    fn over_the_limit_is_answered_with_429_before_anything_else() {
        assert_eq!(gate(Decision::TooMany), Some(429));
        assert_eq!(gate(Decision::Allow), None);
    }

    #[test]
    fn local_wrangler_config_declares_the_binding_the_code_asks_for() {
        // A renamed binding would make the limiter silently inert (the lookup failing means "allow"),
        // so the name in code and in this repo's config must match, with a constant-key-sized budget.
        let cfg = include_str!("../../../wrangler.toml");
        assert!(cfg.contains("[[ratelimits]]"));
        assert!(cfg.contains(&format!("name = \"{RATE_LIMIT_BINDING}\"")));
        assert!(cfg.contains("simple = { limit = 300, period = 60 }"));
        assert_eq!(RATE_LIMIT_KEY, "events");
    }

    #[test]
    fn header_sets_are_strict() {
        let api: Vec<_> = API_HEADERS
            .iter()
            .map(|(n, _)| n.to_ascii_lowercase())
            .collect();
        assert!(api.iter().all(|n| !n.starts_with("access-control-")));
        assert_eq!(
            API_HEADERS,
            [
                ("X-Content-Type-Options", "nosniff"),
                ("Referrer-Policy", "no-referrer"),
                ("Cache-Control", "no-store"),
                (
                    "Content-Security-Policy",
                    "default-src 'none'; frame-ancestors 'none'"
                ),
            ]
        );
    }
}
