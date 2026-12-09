// Tests of the generated JS package, run after a release build:
//   wasm-pack build crates/provenance --target web --release
//   node --test crates/provenance/tests/glue.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, statSync } from "node:fs";
import { gzipSync } from "node:zlib";

const PKG = new URL("../pkg/", import.meta.url);
const wasmBytes = readFileSync(new URL("image_forge_provenance_bg.wasm", PKG));
const m = await import(new URL("image_forge_provenance.js", PKG).href);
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

const plainJpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xda, 0, 2, 0x12, 0x34, 0xff, 0xd9]);

test("an image without Content Credentials reports none", () => {
  const p = m.verifyProvenance(plainJpeg);
  assert.equal(p.state, "none");
  assert.deepEqual(p.actions, []);
  assert.equal(p.aiGenerated, false);
});

test("errors are plain Errors whose message is a fixed code", () => {
  assert.throws(() => m.verifyProvenance(new Uint8Array([1, 2, 3])), (e) => e instanceof Error && e.message === "unknown_format");
  assert.throws(() => m.verifyProvenance("not bytes"), (e) => e instanceof Error && e.message === "corrupt");
  assert.throws(() => m.verifyProvenance({ length: 3 }), (e) => e.message === "corrupt");
});

test("the package stays small enough to load on demand (gzip <= 4 MiB)", () => {
  assert.ok(gzipSync(wasmBytes, { level: 9 }).length <= 4 * 1024 * 1024, `${statSync(new URL("image_forge_provenance_bg.wasm", PKG)).size} bytes raw`);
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
