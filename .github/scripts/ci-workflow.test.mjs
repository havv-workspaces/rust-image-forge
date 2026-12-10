import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const ci = readFileSync(join(root, ".github", "workflows", "ci.yml"), "utf8").replace(/\r\n/g, "\n");

/** Text of one top-level job of the workflow. */
function job(name) {
  const m = new RegExp(`^  ${name}:\\n((?:    .*\\n|\\n)+)`, "m").exec(ci);
  assert.ok(m, `job ${name} not found`);
  return m[1];
}

test("licences, bans and sources block the build; advisories are reported but never block", () => {
  assert.match(job("check"), /cargo deny check licenses bans sources/);
  assert.doesNotMatch(job("check"), /cargo deny check advisories/);
  const adv = job("advisories");
  assert.match(adv, /cargo deny check advisories/);
  assert.match(adv, /^ {4}continue-on-error: true$/m);
});

test("the wasm build uses pinned tools and never downloads any itself", () => {
  const wasm = job("wasm");
  // wasm-pack must not fetch wasm-bindgen / wasm-opt: both come from the steps below
  assert.match(wasm, /wasm-pack build crates\/wasm --target web --release --mode no-install/);
  assert.match(wasm, /wasm-pack test --node --release --mode no-install crates\/wasm/);
  // wasm-bindgen-cli: exactly the wasm-bindgen version of Cargo.lock, built from the crates.io source
  assert.match(wasm, /cargo install --locked wasm-bindgen-cli --version "\$wbg"/);
  assert.match(wasm, /Cargo\.lock/);
  // binaryen's wasm-opt: pinned release asset checked against a SHA-256 before use
  assert.match(ci, /^ {2}BINARYEN_VERSION: "version_\d+"$/m);
  assert.match(ci, /^ {2}BINARYEN_SHA256: "[0-9a-f]{64}"$/m);
  assert.match(wasm, /sha256sum --check/);
});

test("CI runs every workflow guard test in .github/scripts", () => {
  const guards = readdirSync(join(root, ".github", "scripts")).filter((f) => f.endsWith("-workflow.test.mjs"));
  assert.ok(guards.length >= 3);
  const step = /- name: Workflow guards\n\s+run: (node --test .*)\n/.exec(ci);
  assert.ok(step, "the Workflow guards step");
  for (const g of guards) assert.ok(step[1].includes(g), `${g} is not run by the Workflow guards step`);
});

test("the wasm-bindgen version is read from exactly one Cargo.lock entry", () => {
  assert.match(job("wasm"), /grep -c '\^name = "wasm-bindgen"\$' Cargo\.lock/);
});

test("every job that loads the Cargo workspace checks the shared crates out first", () => {
  // `vendor/rust-shared` is a path dependency of the core crate: cargo needs it for any command, even cargo deny
  for (const name of ["check", "advisories", "wasm", "provenance", "avif", "avif-mt", "worker", "fuzz"]) {
    assert.match(job(name), /uses: \.\/\.github\/actions\/shared-checkout/, `job ${name}`);
  }
});

test("the fuzz workflow does too, and fuzzes the metadata target", () => {
  const fuzz = readFileSync(join(root, ".github", "workflows", "fuzz.yml"), "utf8").replace(/\r\n/g, "\n");
  assert.match(fuzz, /uses: \.\/\.github\/actions\/shared-checkout/);
  assert.match(fuzz, /RUST_SHARED_DEPLOY_KEY/);
  assert.match(ci, /cargo \+nightly fuzz run meta/);
});

test("the threads package builds on the pinned nightly with the full flag set, and is tested", () => {
  const mt = job("avif-mt");
  // pinned by date in a file, never the floating `nightly` channel
  assert.match(mt, /NIGHTLY="\$\(cat rust-toolchain-nightly\.txt\)"/);
  assert.match(mt, /\[\[ "\$NIGHTLY" =~ \^nightly-\[0-9\]\{4\}-\[0-9\]\{2\}-\[0-9\]\{2\}\$ \]\]/);
  assert.match(mt, /components: rust-src/);
  // rust-toolchain.toml pins stable 1.100.1 and wins over the action's default: force the nightly for every later step
  assert.match(mt, /echo "RUSTUP_TOOLCHAIN=\$NIGHTLY" >> "\$GITHUB_ENV"/);
  // RUSTFLAGS replaces .cargo/config.toml, so simd128 is repeated next to the threading features
  assert.match(mt, /RUSTFLAGS: -C target-feature=\+simd128,\+atomics,\+bulk-memory,\+mutable-globals/);
  assert.match(mt, /-Z build-std=std,panic_abort/);
  assert.match(mt, /--features threads/);
  assert.match(mt, /node --test crates\/wasm-avif\/tests\/glue-mt\.test\.mjs/);
  assert.match(mt, /name: release-avif-mt/);
  assert.match(mt, /image-forge-avif-mt-v/);
});
