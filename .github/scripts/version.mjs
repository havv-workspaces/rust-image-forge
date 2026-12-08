#!/usr/bin/env node
// Prints the `[workspace.package] version` of the root Cargo.toml (the release version).
//
//   node .github/scripts/version.mjs            print the version
//   node .github/scripts/version.mjs --check    also assert that every crate in
//                                               crates/* uses `version.workspace = true`
//   node .github/scripts/version.mjs --check --pkg
//                                               and that crates/wasm/pkg/package.json
//                                               (after `wasm-pack build`) has the same version
import { readdirSync, readFileSync, existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SEMVER = /^\d+\.\d+\.\d+$/;

/** Version of the `[workspace.package]` table, or throws. Plain X.Y.Z only. */
export function parseWorkspaceVersion(toml) {
  let inTable = false;
  for (const raw of toml.split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, "").trim();
    if (line.startsWith("[")) {
      inTable = line === "[workspace.package]";
      continue;
    }
    if (!inTable) continue;
    const m = /^version\s*=\s*"([^"]*)"$/.exec(line);
    if (m) {
      if (!SEMVER.test(m[1])) throw new Error(`workspace version "${m[1]}" is not X.Y.Z`);
      return m[1];
    }
  }
  throw new Error("no version in [workspace.package]");
}

/** True when the `[package]` table of a crate manifest has `version.workspace = true`. */
export function inheritsWorkspaceVersion(toml) {
  let inPackage = false;
  for (const raw of toml.split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, "").trim();
    if (line.startsWith("[")) {
      inPackage = line === "[package]";
      continue;
    }
    if (inPackage && /^version\.workspace\s*=\s*true$/.test(line)) return true;
  }
  return false;
}

function main(argv) {
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const version = parseWorkspaceVersion(readFileSync(join(root, "Cargo.toml"), "utf8"));
  if (argv.includes("--check")) {
    const bad = [];
    for (const d of readdirSync(join(root, "crates"), { withFileTypes: true })) {
      if (!d.isDirectory()) continue;
      const manifest = join(root, "crates", d.name, "Cargo.toml");
      if (existsSync(manifest) && !inheritsWorkspaceVersion(readFileSync(manifest, "utf8"))) {
        bad.push(`crates/${d.name}/Cargo.toml does not use version.workspace = true`);
      }
    }
    if (argv.includes("--pkg")) {
      const pkgPath = join(root, "crates", "wasm", "pkg", "package.json");
      const pkg = JSON.parse(readFileSync(pkgPath, "utf8"));
      if (pkg.version !== version) {
        bad.push(`crates/wasm/pkg/package.json version ${pkg.version} != ${version}`);
      }
    }
    if (bad.length > 0) {
      for (const b of bad) console.error(b);
      process.exit(1);
    }
  }
  console.log(version);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(String(e.message ?? e));
    process.exit(1);
  }
}
