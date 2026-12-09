import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, describe, it } from "node:test";
import { checkHead, ensureLink, parseLock } from "./link-shared.mjs";

const SHA = "a".repeat(40);
const dirs = [];
const tmp = () => {
  const d = mkdtempSync(join(tmpdir(), "link-shared-"));
  dirs.push(d);
  return d;
};
after(() => dirs.forEach((d) => rmSync(d, { recursive: true, force: true })));

describe("parseLock", () => {
  it("returns the pinned sha", () => assert.equal(parseLock(`{ "rust-shared": "${SHA}" }`, "rust-shared"), SHA));
  it("rejects a missing key and a non 40-hex value", () => {
    assert.throws(() => parseLock("{}", "rust-shared"), /rust-shared/);
    assert.throws(() => parseLock('{ "rust-shared": "main" }', "rust-shared"), /40/);
    assert.throws(() => parseLock("not json", "rust-shared"), /JSON/);
  });
});

describe("checkHead", () => {
  it("is silent at the pinned sha, names both otherwise", () => {
    assert.equal(checkHead(SHA, SHA, "rust-shared"), null);
    const msg = checkHead("b".repeat(40), SHA, "rust-shared");
    assert.match(msg, /bbbbbbb/);
    assert.match(msg, /aaaaaaa/);
  });
});

describe("ensureLink", () => {
  it("creates a junction/symlink and is idempotent", () => {
    const root = tmp();
    const target = join(root, "shared");
    mkdirSync(target);
    writeFileSync(join(target, "marker.txt"), "x");
    const link = join(root, "vendor", "shared-link");
    assert.equal(ensureLink({ link, target }), "created");
    assert.equal(readFileSync(join(link, "marker.txt"), "utf8"), "x");
    assert.equal(realpathSync(link), realpathSync(target));
    assert.equal(ensureLink({ link, target }), "exists");
  });
  it("relinks to a new target and never touches the old target's files", () => {
    const root = tmp();
    const oldT = join(root, "old");
    const newT = join(root, "new");
    mkdirSync(oldT);
    mkdirSync(newT);
    writeFileSync(join(oldT, "keep.txt"), "old");
    const link = join(root, "vendor", "shared");
    ensureLink({ link, target: oldT });
    assert.equal(ensureLink({ link, target: newT }), "created");
    assert.equal(realpathSync(link), realpathSync(newT));
    assert.equal(readFileSync(join(oldT, "keep.txt"), "utf8"), "old");
  });
  it("reports a missing target (not a raw ENOENT) when the old link dangles", () => {
    const root = tmp();
    const oldT = join(root, "old");
    mkdirSync(oldT);
    const link = join(root, "vendor", "shared");
    ensureLink({ link, target: oldT });
    rmSync(oldT, { recursive: true });
    assert.throws(() => ensureLink({ link, target: join(root, "gone") }), /checkout missing/);
  });
  it("leaves a real directory alone (CI checkout)", () => {
    const root = tmp();
    const target = join(root, "shared");
    mkdirSync(target);
    const link = join(root, "vendor", "shared");
    mkdirSync(link, { recursive: true });
    assert.equal(ensureLink({ link, target }), "real-dir");
  });
  it("fails when neither target nor directory exists", () => {
    const root = tmp();
    assert.throws(() => ensureLink({ link: join(root, "v", "s"), target: join(root, "missing") }), /missing/);
  });
});
