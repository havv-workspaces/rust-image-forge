// node --test .github/scripts/version.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { inheritsWorkspaceVersion, parseWorkspaceVersion } from "./version.mjs";

test("reads the version of [workspace.package] only", () => {
  const toml = `[workspace]\nmembers = ["a"]\n[dependencies.x]\nversion = "9.9.9"\n\n[workspace.package]\nedition = "2024"\nversion = "1.2.3" # release\n\n[profile.release]\nversion = "7.7.7"\n`;
  assert.equal(parseWorkspaceVersion(toml), "1.2.3");
});

test("handles CRLF line endings", () => {
  assert.equal(parseWorkspaceVersion('[workspace.package]\r\nversion = "0.1.0"\r\n'), "0.1.0");
});

test("rejects a missing version or anything but X.Y.Z", () => {
  assert.throws(() => parseWorkspaceVersion("[workspace]\nmembers = []\n"));
  assert.throws(() => parseWorkspaceVersion('[workspace.package]\nversion = "1.0.0-rc1"\n'));
  assert.throws(() => parseWorkspaceVersion('[workspace.package]\nversion = "1.0.0; rm -rf"\n'));
});

test("crate manifests must inherit the workspace version", () => {
  assert.equal(inheritsWorkspaceVersion('[package]\nname = "a"\nversion.workspace = true\n'), true);
  assert.equal(inheritsWorkspaceVersion('[package]\nname = "a"\nversion = "0.1.0"\n'), false);
  assert.equal(inheritsWorkspaceVersion('[dependencies]\nversion.workspace = true\n'), false);
});
