// Tests of the generated JS package, run after a release build:
//   wasm-pack build crates/wasm-avif --target web --release
//   node --test crates/wasm-avif/tests/glue.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const PKG = new URL("../pkg/", import.meta.url);
const wasmBytes = readFileSync(new URL("image_forge_avif_bg.wasm", PKG));
const m = await import(new URL("image_forge_avif.js", PKG).href);
m.initSync({ module: wasmBytes });

/** Section id -> list of payloads; custom sections keyed by name. */
function sections(bytes) {
  const out = { custom: {}, byId: {} };
  let p = 8;
  const leb = () => {
    let r = 0, s = 0, b;
    do { b = bytes[p++]; r += (b & 0x7f) * 2 ** s; s += 7; } while (b & 0x80);
    return r;
  };
  while (p < bytes.length) {
    const id = bytes[p++];
    const size = leb();
    const end = p + size;
    if (id === 0) {
      const n = leb();
      out.custom[Buffer.from(bytes.subarray(p, p + n)).toString()] = bytes.subarray(p + n, end);
    } else {
      out.byId[id] = { start: p, end };
    }
    p = end;
  }
  out.leb = (at) => { p = at; const v = leb(); return [v, p]; };
  return out;
}


function pixels(w, h) {
  const a = new Uint8Array(w * h * 4);
  for (let i = 0; i < a.length; i++) a[i] = (i * 7) % 251;
  return a;
}
const code = (e) => e instanceof Error && e.message;

test("encodes pixels to a real AVIF file", () => {
  const out = m.encodeAvif(pixels(16, 16), 16, 16, 60);
  assert.ok(out instanceof Uint8Array);
  assert.equal(Buffer.from(out.subarray(4, 12)).toString("latin1"), "ftypavif");
});

test("accepts ImageData-style Uint8ClampedArray and clamps the quality", () => {
  const px = new Uint8ClampedArray(pixels(8, 8));
  assert.equal(Buffer.from(m.encodeAvif(px, 8, 8, 0).subarray(4, 8)).toString("latin1"), "ftyp");
  assert.equal(Buffer.from(m.encodeAvif(px, 8, 8, 255).subarray(4, 8)).toString("latin1"), "ftyp");
});

test("errors are plain Errors whose message is a fixed code", () => {
  assert.throws(() => m.encodeAvif(new Uint8Array(10), 4, 4, 80), (e) => code(e) === "corrupt");
  assert.throws(() => m.encodeAvif("not bytes", 4, 4, 80), (e) => code(e) === "corrupt");
  assert.throws(() => m.encodeAvif({ length: 64 }, 4, 4, 80), (e) => code(e) === "corrupt");
  assert.throws(() => m.encodeAvif(pixels(4, 4), 4.5, 4, 80), (e) => code(e) === "corrupt");
  assert.throws(() => m.encodeAvif(pixels(4, 4), 4, 4, NaN), (e) => code(e) === "corrupt");
  assert.throws(() => m.encodeAvif(pixels(4, 4), 0, 4, 80), (e) => code(e) === "corrupt");
});

test("size limits are judged before any pixel is copied", () => {
  // tiny buffers with huge declared sizes: refused without allocating
  assert.throws(() => m.encodeAvif(new Uint8Array(16), 100000, 100000, 80), (e) => code(e) === "too_many_pixels");
  assert.throws(() => m.encodeAvif(new Uint8Array(16), 4294967295, 4294967295, 80), (e) => code(e) === "too_many_pixels");
  // 17 MP: within the converter's 50 MP limit but above the AVIF cap of 16 MP
  assert.throws(() => m.encodeAvif(new Uint8Array(16), 4250, 4000, 80), (e) => code(e) === "encode_failed");
});

test("the package is much smaller than the main package's AVIF share (gzip <= 2 MiB)", () => {
  assert.ok(gzipSync(wasmBytes, { level: 9 }).length <= 2 * 1024 * 1024);
});

test("module declares a 1 GiB memory maximum and uses SIMD", () => {
  const s = sections(wasmBytes);
  const { start } = s.byId[5];
  const [count, p1] = s.leb(start);
  assert.equal(count, 1);
  const [flags, p2] = s.leb(p1);
  const [, p3] = s.leb(p2);
  assert.equal(flags & 1, 1, "memory has a maximum");
  const [max] = s.leb(p3);
  assert.equal(max, 16384);
  const tf = Buffer.from(s.custom.target_features ?? []).toString("latin1");
  assert.ok(tf.includes("simd128"), `target_features: ${JSON.stringify(tf)}`);
});
