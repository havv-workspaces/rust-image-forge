import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (p) => readFileSync(join(root, p), "utf8").replace(/\r\n/g, "\n");
const fuzz = read(".github/workflows/fuzz.yml");

test("the nightly toolchain is pinned to a dated build in one file", () => {
  assert.match(read("rust-toolchain-nightly.txt").trim(), /^nightly-\d{4}-\d{2}-\d{2}$/);
  assert.match(fuzz, /rust-toolchain-nightly\.txt/);
  assert.doesNotMatch(fuzz, /toolchain:\s*nightly\s*$/m);
});

test("it runs weekly and on demand, with a read-only token", () => {
  assert.match(fuzz, /^\s+- cron: "\d+ \d+ \* \* \d"$/m);
  assert.match(fuzz, /^ {2}workflow_dispatch:$/m);
  const block = /^permissions:\n((?: {2}.*\n)+)/m.exec(fuzz);
  assert.ok(block, "top-level permissions block");
  assert.equal(block[1].trim(), "contents: read");
});

test("cargo-fuzz is installed with the pinned nightly, not the repo's stable toolchain", () => {
  assert.match(fuzz, /cargo \+\$\{\{ steps\.nightly\.outputs\.toolchain \}\} install --locked cargo-fuzz/);
});

test("the fuzz corpus survives between runs (cache per target)", () => {
  assert.match(fuzz, /fuzz\/corpus\/\$\{\{ matrix\.target \}\}/);
  assert.match(fuzz, /restore-keys:/);
});

test("the smoke job in ci.yml and this workflow use the same cargo-fuzz version", () => {
  const version = (text) => /CARGO_FUZZ_VERSION: "(\d+\.\d+\.\d+)"/.exec(text)?.[1];
  assert.ok(version(fuzz));
  assert.equal(version(fuzz), version(read(".github/workflows/ci.yml")));
});

test("every action is pinned by commit SHA and cargo-fuzz by exact version", () => {
  const uses = [...fuzz.matchAll(/uses:\s*(\S+)/g)].map((m) => m[1]);
  assert.ok(uses.length >= 3);
  // local composite actions (./.github/actions/...) are part of this repo; everything else is pinned by SHA
  for (const u of uses.filter((x) => !x.startsWith("./"))) assert.match(u, /@[0-9a-f]{40}$/, u);
  assert.match(fuzz, /install --locked cargo-fuzz --version "\$CARGO_FUZZ_VERSION"/);
});

test("the matrix is exactly the fuzz targets of the crate, and crashes are kept", () => {
  const toml = read("fuzz/Cargo.toml");
  const targets = [...toml.matchAll(/^\[\[bin\]\]\nname = "([a-z_]+)"/gm)].map((m) => m[1]).filter((n) => n !== "seed");
  const line = /^\s+target: \[([^\]]*)\]$/m.exec(fuzz);
  assert.ok(line, "matrix.target line");
  const matrix = line[1].split(",").map((x) => x.trim());
  assert.deepEqual([...matrix].sort(), [...targets].sort());
  assert.match(fuzz, /upload-artifact/);
  assert.match(fuzz, /fuzz\/artifacts\//);
});
