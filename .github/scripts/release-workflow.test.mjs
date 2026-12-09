import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const release = readFileSync(join(here, "..", "workflows", "release.yml"), "utf8").replace(/\r\n/g, "\n");

/** Text of one top-level job of the workflow. */
function job(name) {
  const m = new RegExp(`^  ${name}:\n((?:    .*\n|\n)+)`, "m").exec(release);
  assert.ok(m, `job ${name} not found`);
  return m[1];
}

test("publish runs in the `release` environment (main only) and is the only writer", () => {
  assert.match(job("publish"), /^    environment: release$/m);
  assert.match(job("publish"), /^      contents: write$/m);
});

test("the decide job runs on the main branch only, and publish needs it", () => {
  assert.match(job("decide"), /^    if: github\.ref == 'refs\/heads\/main'$/m);
  assert.match(job("publish"), /^    needs: \[decide, checks\]$/m);
  assert.match(job("publish"), /^    if: needs\.decide\.outputs\.go == 'true'$/m);
});

test("no job but publish gets a write token, in any spelling", () => {
  const others = release.replace(job("publish"), "");
  assert.doesNotMatch(others, /write-all/);
  assert.doesNotMatch(others, /:\s*["']?write["']?\s*$/m);
  assert.doesNotMatch(others, /\{[^}]*write[^}]*\}/);
  assert.match(release, /^permissions:\n  contents: read$/m);
});

test("the publish job attests both tarballs with a pinned action and the minimum extra permissions", () => {
  const publish = job("publish");
  assert.match(publish, /uses: actions\/attest-build-provenance@[0-9a-f]{40}/);
  assert.match(publish, /subject-path:/);
  assert.match(publish, /^      id-token: write$/m);
  assert.match(publish, /^      attestations: write$/m);
  // the attestation must come before the release is created, so a release never exists without one
  assert.ok(publish.indexOf("attest-build-provenance") < publish.indexOf("gh release create"));
});
