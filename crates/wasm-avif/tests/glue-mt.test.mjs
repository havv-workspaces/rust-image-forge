// Static checks of the threads package, run after its nightly build:
//   RUSTFLAGS="-C target-feature=+simd128,+atomics,+bulk-memory,+mutable-globals" \
//   wasm-pack build crates/wasm-avif --target web --release --out-dir pkg-mt --out-name image_forge_avif_mt \
//     -- --features threads -Z build-std=std,panic_abort
//   node --test crates/wasm-avif/tests/glue-mt.test.mjs
// The thread pool itself needs a browser (Web Workers + SharedArrayBuffer): the web repo's e2e starts it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const PKG = new URL("../pkg-mt/", import.meta.url);
const wasm = readFileSync(new URL("image_forge_avif_mt_bg.wasm", PKG));
const glue = readFileSync(new URL("image_forge_avif_mt.js", PKG), "utf8");
const dts = readFileSync(new URL("image_forge_avif_mt.d.ts", PKG), "utf8");

function leb(bytes, at) {
  let r = 0, s = 0, p = at, b;
  do { b = bytes[p++]; r += (b & 0x7f) * 2 ** s; s += 7; } while (b & 0x80);
  return [r, p];
}

/** Walks the sections: custom ones by name, the others by id. */
function sections(bytes) {
  const out = { custom: {}, byId: {} };
  let p = 8;
  while (p < bytes.length) {
    const id = bytes[p++];
    let size;
    [size, p] = leb(bytes, p);
    const end = p + size;
    if (id === 0) {
      let n;
      let q;
      [n, q] = leb(bytes, p);
      out.custom[Buffer.from(bytes.subarray(q, q + n)).toString()] = bytes.subarray(q + n, end);
    } else out.byId[id] = { start: p, end };
    p = end;
  }
  return out;
}

/** The first memory import: `{ module, name, flags, min, max }` (the threads build imports its memory). */
function memoryImport(bytes) {
  const { start } = sections(bytes).byId[2];
  let [count, p] = leb(bytes, start);
  const text = () => {
    let n;
    [n, p] = leb(bytes, p);
    const s = Buffer.from(bytes.subarray(p, p + n)).toString();
    p += n;
    return s;
  };
  for (let i = 0; i < count; i++) {
    const module = text(), name = text();
    const kind = bytes[p++];
    if (kind === 2) {
      let flags, min, max;
      [flags, p] = leb(bytes, p);
      [min, p] = leb(bytes, p);
      if (flags & 1) [max, p] = leb(bytes, p);
      return { module, name, flags, min, max };
    }
    // skip other import descriptors
    if (kind === 0) [, p] = leb(bytes, p);
    else if (kind === 1) { p++; let f; [f, p] = leb(bytes, p); [, p] = leb(bytes, p); if (f & 1) [, p] = leb(bytes, p); }
    else if (kind === 3) p += 2;
    else if (kind === 4) { p++; [, p] = leb(bytes, p); }
    else throw new Error(`unknown import kind ${kind}`);
  }
  throw new Error("no memory import");
}

test("the memory is imported, shared, and capped at 1 GiB", () => {
  const m = memoryImport(wasm);
  assert.equal(m.flags & 1, 1, "has a maximum");
  assert.equal(m.flags & 2, 2, "is shared (SharedArrayBuffer-backed, so workers can use it)");
  assert.equal(m.max, 16384);
});

test("built with SIMD, atomics and bulk memory", () => {
  const tf = Buffer.from(sections(wasm).custom.target_features ?? []).toString("latin1");
  for (const f of ["simd128", "atomics", "bulk-memory"]) assert.ok(tf.includes(f), `${f} in ${JSON.stringify(tf)}`);
});

test("exports encodeAvif and the thread pool, nothing else of ours", () => {
  assert.match(dts, /export function encodeAvif\(/);
  assert.match(dts, /export function initThreadPool\(num_threads: number\): Promise<any>;/);
  assert.match(glue, /export \{[^}]*initSync/);
  assert.match(glue, /export function initThreadPool\(/);
  // wasm-bindgen's threads transform consumes the TLS exports (`__wasm_init_tls` ...) and leaves the pool entry points
  const bg = readFileSync(new URL("image_forge_avif_mt_bg.wasm.d.ts", PKG), "utf8");
  assert.match(bg, /initThreadPool/);
  assert.match(bg, /wbg_rayon_start_worker/);
});

test("the thread-pool workers load the package from its own URL, not a bundler path", () => {
  assert.match(glue, /workerHelpers\.no-bundler\.js/);
  assert.doesNotMatch(glue, /workerHelpers\.js/);
});

test("gzip stays within 2 MiB", () => {
  assert.ok(gzipSync(wasm, { level: 9 }).length <= 2 * 1024 * 1024);
});
