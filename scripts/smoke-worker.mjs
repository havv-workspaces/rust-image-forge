#!/usr/bin/env node
// Local smoke test of the stats Worker against `wrangler dev --local --test-scheduled`.
//
//   wrangler d1 migrations apply DB --local [--persist-to DIR]
//   wrangler dev --local --port 8787 --test-scheduled [--persist-to DIR]
//   node scripts/smoke-worker.mjs http://127.0.0.1:8787 [--persist-to DIR] [--config FILE] [--assets]
//
// LOCAL ONLY: the base URL must be loopback and every wrangler call uses `--local`. The
// script empties the LOCAL daily_stats table first so it can assert exact counts.
import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const base = (args[0] ?? "http://127.0.0.1:8787").replace(/\/+$/, "");
const persistIdx = args.indexOf("--persist-to");
const persistTo = persistIdx >= 0 ? args[persistIdx + 1] : undefined;
// --assets: the dev server runs with an ASSETS binding whose directory holds an
// index.html containing "smoke-asset" (and run_worker_first = true).
const withAssets = args.includes("--assets");
const configIdx = args.indexOf("--config");
const config = configIdx >= 0 ? args[configIdx + 1] : undefined;

const host = new URL(base).hostname;
if (!["127.0.0.1", "localhost", "[::1]"].includes(host)) {
  console.error(`refusing non-loopback target ${base}`);
  process.exit(2);
}

let failures = 0;
const rows = [];
function check(name, cond, detail = "") {
  rows.push({ name, ok: !!cond, detail });
  if (!cond) failures++;
  console.log(`${cond ? "PASS" : "FAIL"}  ${name}${detail ? `  (${detail})` : ""}`);
}

function quote(a) {
  return `"${String(a).replace(/"/g, '\\"')}"`;
}

function d1(sql) {
  const argv = ["d1", "execute", "DB", "--local", "--json", "--command", sql];
  if (persistTo) argv.push("--persist-to", persistTo);
  if (config) argv.push("--config", config);
  // wrangler is a .cmd shim on Windows, so go through the shell with quoted arguments.
  const r = spawnSync(`wrangler ${argv.map(quote).join(" ")}`, {
    cwd: repo,
    shell: true,
    encoding: "utf8",
    env: { ...process.env, WRANGLER_SEND_METRICS: "false" },
  });
  if (r.status !== 0) throw new Error(`wrangler d1 execute failed: ${r.stderr || r.stdout}`);
  const out = r.stdout.slice(r.stdout.indexOf("["));
  return JSON.parse(out)[0].results;
}

const API_HEADERS = {
  "x-content-type-options": "nosniff",
  "referrer-policy": "no-referrer",
  "cache-control": "no-store",
  "content-security-policy": "default-src 'none'; frame-ancestors 'none'",
};

function headersOk(res) {
  for (const [k, v] of Object.entries(API_HEADERS)) {
    if (res.headers.get(k) !== v) return `${k}=${res.headers.get(k)}`;
  }
  for (const k of res.headers.keys()) {
    if (k.startsWith("access-control-")) return `unexpected ${k}`;
  }
  return "";
}

async function call(name, init, path = "/api/events") {
  const res = await fetch(base + path, init);
  await res.arrayBuffer();
  const bad = headersOk(res);
  check(`${name}: security headers, no CORS`, bad === "", bad);
  return res;
}

const item = (src, dst, ok) => ({ src, dst, ok });
const post = (body, contentType) => ({
  method: "POST",
  body,
  headers: contentType ? { "content-type": contentType } : {},
});

async function main() {
  d1("DELETE FROM daily_stats");

  const batch1 = JSON.stringify([
    item("jpeg", "webp", true),
    item("jpeg", "webp", true),
    item("jpeg", "webp", false),
    item("png", "jpeg", true),
  ]);
  let r = await call("valid batch (text/plain)", post(batch1, "text/plain"));
  check("valid batch (text/plain) -> 204", r.status === 204, `got ${r.status}`);

  r = await call("valid batch (application/json)", post(JSON.stringify([item("JPG", "webp", true)]), "application/json"));
  check("valid batch (application/json, JPG alias) -> 204", r.status === 204, `got ${r.status}`);

  // An ArrayBuffer body makes fetch send no Content-Type at all.
  const raw = new TextEncoder().encode(JSON.stringify([item("png", "jpeg", false)]));
  r = await call("valid batch (no content-type)", { method: "POST", body: raw.buffer });
  check("valid batch (no content-type) -> 204", r.status === 204, `got ${r.status}`);

  r = await call("repeat batch", post(batch1, "text/plain"));
  check("same pairs again -> 204", r.status === 204, `got ${r.status}`);

  r = await call("empty array", post("[]", "text/plain"));
  check("empty array -> 204", r.status === 204, `got ${r.status}`);

  const big = `[${" ".repeat(9 * 1024)}]`;
  r = await call("9 KiB body", post(big, "text/plain"));
  check("9 KiB body (Content-Length) -> 413", r.status === 413, `got ${r.status}`);

  // Chunked upload without Content-Length: the streaming cap must catch it.
  const chunks = [new TextEncoder().encode("["), new Uint8Array(9 * 1024).fill(0x20), new TextEncoder().encode("]")];
  const stream = new ReadableStream({
    pull(c) {
      const next = chunks.shift();
      if (next) c.enqueue(next);
      else c.close();
    },
  });
  r = await call("9 KiB chunked body", { method: "POST", body: stream, duplex: "half", headers: { "content-type": "text/plain" } });
  check("9 KiB chunked body (no Content-Length) -> 413", r.status === 413, `got ${r.status}`);

  r = await call("invalid JSON", post("[{", "text/plain"));
  check("invalid JSON -> 400", r.status === 400, `got ${r.status}`);

  r = await call("unknown format", post(JSON.stringify([item("png", "gif", true), item("png", "heic", true)]), "text/plain"));
  check("unknown format (whole batch refused) -> 400", r.status === 400, `got ${r.status}`);

  r = await call("extra key", post(JSON.stringify([{ ...item("png", "gif", true), name: "a.jpg" }]), "text/plain"));
  check("extra key -> 400", r.status === 400, `got ${r.status}`);

  r = await call("51 events", post(JSON.stringify(Array.from({ length: 51 }, () => item("png", "webp", true))), "text/plain"));
  check("51 events -> 400", r.status === 400, `got ${r.status}`);

  r = await call("GET /api/events", { method: "GET" });
  check("GET /api/events -> 405", r.status === 405, `got ${r.status}`);
  check("GET /api/events Allow: POST", r.headers.get("allow") === "POST", `allow=${r.headers.get("allow")}`);

  r = await call("OPTIONS preflight", {
    method: "OPTIONS",
    headers: { origin: "https://evil.example", "access-control-request-method": "POST" },
  });
  check("OPTIONS /api/events -> 405 (no CORS)", r.status === 405, `got ${r.status}`);

  if (withAssets) {
    // Asset responses keep their own caching; the Worker adds nosniff and no-referrer.
    const a = await fetch(`${base}/index.html`, { headers: { "user-agent": "smoke", referer: "https://x.example/" } });
    const text = await a.text();
    check("GET /index.html via ASSETS -> 200", a.status === 200 && text.includes("smoke-asset"), `got ${a.status}`);
    check("asset: nosniff", a.headers.get("x-content-type-options") === "nosniff");
    check("asset: referrer-policy no-referrer", a.headers.get("referrer-policy") === "no-referrer");
    check("asset: no CORS", ![...a.headers.keys()].some((k) => k.startsWith("access-control-")));
  } else {
    r = await call("GET / without assets", { method: "GET" }, "/");
    check("GET / (no ASSETS binding) -> 404", r.status === 404, `got ${r.status}`);
  }

  // D1 contents: exactly the aggregation of the accepted batches.
  const today = d1("SELECT date('now') AS today")[0].today;
  const got = d1("SELECT day, src, dst, ok, failed FROM daily_stats ORDER BY src, dst");
  const want = [
    { day: today, src: "jpeg", dst: "webp", ok: 5, failed: 2 },
    { day: today, src: "png", dst: "jpeg", ok: 2, failed: 1 },
  ];
  check("D1 rows equal the aggregation", JSON.stringify(got) === JSON.stringify(want), JSON.stringify(got));

  // Cleanup: rows older than 7 days go, the rest stay.
  d1(
    "INSERT INTO daily_stats (day, src, dst, ok, failed) VALUES " +
      "(date('now','-8 days'), 'gif', 'png', 1, 0), " +
      "(date('now','-7 days'), 'gif', 'png', 2, 0), " +
      "(date('now','-6 days'), 'gif', 'png', 3, 0)",
  );
  const before = d1("SELECT COUNT(*) AS n FROM daily_stats WHERE day < date('now', '-7 days')")[0].n;
  check("8-day-old row present before cron", before === 1, `n=${before}`);
  const cron = await fetch(`${base}/__scheduled?cron=${encodeURIComponent("17 3 * * *").replace(/%20/g, "+")}`);
  await cron.arrayBuffer();
  check("cron trigger accepted", cron.status === 200, `got ${cron.status}`);
  const after = d1("SELECT day, src, dst, ok, failed FROM daily_stats ORDER BY day, src, dst");
  const days = after.map((x) => x.day);
  const [d8, d7, d6] = ["-8", "-7", "-6"].map((n) => d1(`SELECT date('now','${n} days') AS d`)[0].d);
  check("8-day-old row deleted", !days.includes(d8), JSON.stringify(days));
  check("7-day-old row kept (strict <)", days.includes(d7), JSON.stringify(days));
  check("6-day-old row kept", days.includes(d6), JSON.stringify(days));
  check("today's rows kept", after.filter((x) => x.day === today).length === 2, JSON.stringify(after));

  console.log(`\n${rows.length - failures}/${rows.length} checks passed`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
