// Tests of the generated JS package (the path the web app uses), run with Node's built-in
// test runner after a release build:
//   wasm-pack build crates/wasm --target web --release
//   node --test crates/wasm/tests/glue.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const PKG = new URL("../pkg/", import.meta.url);
const wasmBytes = readFileSync(new URL("image_forge_wasm_bg.wasm", PKG));
const m = await import(new URL("image_forge_wasm.js", PKG).href);
const exports = m.initSync({ module: wasmBytes });
const memory = exports.memory;
const pages = () => memory.buffer.byteLength / 65536;

const MAX_BYTES = 52_428_800;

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

/** The thrown value must be an `Error` whose message is exactly the code. */
function throwsCode(f, code) {
  let caught;
  try { f(); } catch (e) { caught = e; }
  assert.ok(caught !== undefined, `expected ${code}, nothing thrown`);
  assert.equal(Object.getPrototypeOf(caught), Error.prototype, `${caught?.constructor?.name}: ${caught?.message}`);
  assert.equal(caught.message, code);
  return caught;
}

const gradient = (w, h) => {
  const a = new Uint8Array(w * h * 4);
  for (let i = 0; i < w * h; i++) a.set([(i % w) * 255 / w, (i / w) * 255 / h, 90, 255], i * 4);
  return a;
};
const png = m.convertRgba(gradient(40, 30), 40, 30, { target: "png" });

test("module declares a 2 GiB memory maximum and uses SIMD", () => {
  const s = sections(wasmBytes);
  const { start } = s.byId[5];
  const [count, p1] = s.leb(start);
  assert.equal(count, 1);
  const [flags, p2] = s.leb(p1);
  const [, p3] = s.leb(p2);
  assert.equal(flags & 1, 1, "memory has a maximum");
  const [max] = s.leb(p3);
  assert.equal(max, 32768);
  // rustc's target_features section survives wasm-bindgen and wasm-opt; it is missing
  // `simd128` if a RUSTFLAGS override dropped the flag from .cargo/config.toml.
  const tf = Buffer.from(s.custom.target_features ?? []).toString("latin1");
  assert.ok(tf.includes("simd128"), `target_features: ${JSON.stringify(tf)}`);
});

test("errors are plain Errors whose message is the code", () => {
  throwsCode(() => m.convert(new TextEncoder().encode("hello"), { target: "png" }), "unknown_format");
  throwsCode(() => m.probe(new TextEncoder().encode("hello")), "unknown_format");
  throwsCode(() => m.convert(png, { target: "svg" }), "unsupported");
  throwsCode(() => m.convert(png, { target: "png", quality: "SECRET_MARKER_123" }), "bad_options");
  throwsCode(() => m.convertRgba(new Uint8Array(63), 4, 4, { target: "png" }), "corrupt");
  throwsCode(() => m.convertRgba(new Uint8Array(16), 100000, 100000, { target: "png" }), "too_many_pixels");
});

test("oversized input is refused before it is copied into wasm memory", () => {
  const big = new Uint8Array(MAX_BYTES + 7 * 1024 * 1024); // 60 MB
  big.set(png);
  const before = pages();
  throwsCode(() => m.probe(big), "too_large");
  throwsCode(() => m.convert(big, { target: "png" }), "too_large");
  throwsCode(() => m.prepare(big, { target: "png" }), "too_large");
  assert.ok(pages() - before < 16, `memory grew from ${before} to ${pages()} pages`);
});

test("input of exactly the byte limit still converts", () => {
  const exact = new Uint8Array(MAX_BYTES);
  exact.set(png); // trailing zeros after IEND are ignored by the decoder
  assert.equal(m.probe(exact).format, "png");
  const out = m.convert(exact, { target: "jpeg" });
  assert.deepEqual([...out.subarray(0, 3)], [0xff, 0xd8, 0xff]);
});

test("prepare returns a copy, not a view of wasm memory", () => {
  const p = m.prepare(png, { target: "webp" });
  assert.ok(p.rgba instanceof Uint8Array);
  assert.notEqual(p.rgba.buffer, memory.buffer);
  const snapshot = p.rgba.slice();
  // Reuse the freed wasm heap with different pixels, then grow memory.
  m.convertRgba(new Uint8Array(40 * 30 * 4).fill(7), 40, 30, { target: "png" });
  m.prepare(m.convertRgba(new Uint8Array(400 * 300 * 4).fill(1), 400, 300, { target: "png" }), { target: "png" });
  memory.grow(1);
  assert.deepEqual(p.rgba, snapshot);
});

test("hostile options objects give bad_options without echoing anything", () => {
  const cases = [
    { get target() { throw new Error("SECRET_GETTER"); } },
    new Proxy({}, { getPrototypeOf() { throw new Error("SECRET_PROXY"); } }),
    new Proxy({ target: "png" }, { get() { throw new Error("SECRET_PROXY_GET"); } }),
    new Map([["target", "png"]]),
    new (class Opts { constructor() { this.target = "png"; } })(),
    {},
    { target: null },
    { target: 42 },
    { target: "x".repeat(65) },
    { target: "png", background: [1, 2, 3, 4] },
    { target: "png", background: [1, 2] },
    { target: "png", background: { 0: 1, 1: 2, 2: 3, length: 3 } },
    { target: "png", background: [1, { valueOf() { throw new Error("SECRET_VALUEOF"); } }, 3] },
    { target: "png", maxWidth: 10n },
    { target: "png", quality: "80" },
    { target: "png", quality: 1.5 },
    [1, 2, 3],
    "png",
    null,
    undefined,
    Symbol("s"),
  ];
  for (const o of cases) {
    const e = throwsCode(() => m.convert(png, o), "bad_options");
    assert.ok(!e.message.includes("SECRET"));
    throwsCode(() => m.convertRgba(new Uint8Array(16), 2, 2, o), "bad_options");
  }
  // Still usable, and valid options with nulls and extras are accepted.
  const ok = m.convert(png, { target: "png", maxWidth: null, maxHeight: null, svgWidth: null, extra: 1 });
  assert.equal(ok[1], 0x50);
});

test("convertRgba refuses inputs that are not byte arrays or exact sizes", () => {
  const o = { target: "png" };
  throwsCode(() => m.convertRgba({ length: 16 }, 2, 2, o), "corrupt");
  throwsCode(() => m.convertRgba(new Float32Array(4), 2, 2, o), "corrupt");
  throwsCode(() => m.convertRgba([1, 2, 3, 4], 1, 1, o), "corrupt");
  throwsCode(() => m.convertRgba(Object.create(Uint8Array.prototype), 1, 1, o), "corrupt");
  // A real Uint8Array lying about its length.
  let calls = 0;
  const liar = new Uint8Array(8);
  Object.defineProperty(liar, "length", { get: () => (calls++ === 0 ? 16 : 8) });
  throwsCode(() => m.convertRgba(liar, 2, 2, o), "corrupt");
  for (const [w, h] of [[NaN, 2], [-1, -1], [1.5, 2], [2 ** 32 + 2, 2], [2, Infinity], ["2", 2], [2n, 2], [null, 2]]) {
    throwsCode(() => m.convertRgba(new Uint8Array(16), w, h, o), "corrupt");
  }
  // ImageData.data is a Uint8ClampedArray: accepted.
  const out = m.convertRgba(new Uint8ClampedArray(16).fill(200), 2, 2, o);
  assert.equal(out[1], 0x50);
});

test("image byte inputs must be byte arrays", () => {
  throwsCode(() => m.probe({ length: 8 }), "corrupt");
  throwsCode(() => m.convert([0x89, 0x50], { target: "png" }), "corrupt");
  throwsCode(() => m.prepare(new Float32Array(4), { target: "png" }), "corrupt");
  // Still works afterwards.
  assert.equal(m.probe(png).width, 40);
});
