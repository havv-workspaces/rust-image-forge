// Makes the private shared library available at vendor/<name>.
//   local:  vendor/<name> is a junction/symlink to the workspace checkout (edit shared code directly);
//   CI:     vendor/<name> is a real directory (actions/checkout of the pinned SHA) and is left alone.
// shared.lock pins the commit the repo was tested with: a local checkout at another commit only warns
// (so work in progress is possible); --strict (used in CI) turns the warning into an error.
import { execFileSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, rmdirSync, symlinkSync, unlinkSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SHA_RE = /^[0-9a-f]{40}$/;

/** Reads the pinned commit for `key` from the text of shared.lock. */
export function parseLock(text, key) {
  let data;
  try {
    data = JSON.parse(text);
  } catch {
    throw new Error("shared.lock is not valid JSON");
  }
  const sha = data?.[key];
  if (typeof sha !== "string") throw new Error(`shared.lock has no entry for ${key}`);
  if (!SHA_RE.test(sha)) throw new Error(`shared.lock entry for ${key} must be a 40-character lowercase hex SHA`);
  return sha;
}

/** null when `actual` is the pinned commit, otherwise a message naming both. */
export function checkHead(actual, pinned, name) {
  if (actual === pinned) return null;
  return `${name} is at ${actual.slice(0, 7)} but shared.lock pins ${pinned.slice(0, 7)}`;
}

/** lstat that returns null when nothing (not even a dangling link) is at `path`. */
function entry(path) {
  try {
    return lstatSync(path);
  } catch {
    return null;
  }
}

/** Removes a link only: never recursive, so the checkout it points at is never touched. */
function removeLink(link) {
  try {
    unlinkSync(link);
  } catch {
    rmdirSync(link); // Windows junction; fails (safely) on a non-empty real directory
  }
}

/** Creates `link` -> `target` (junction on Windows: no admin rights needed). */
export function ensureLink({ link, target }) {
  const found = entry(link);
  if (found && !found.isSymbolicLink()) return "real-dir";
  if (!existsSync(target)) throw new Error(`shared checkout missing at ${target}`);
  if (found) {
    let same = false;
    try {
      same = realpathSync(link) === realpathSync(target);
    } catch {
      /* dangling link: replace it */
    }
    if (same) return "exists";
    removeLink(link);
  }
  mkdirSync(dirname(link), { recursive: true });
  symlinkSync(target, link, "junction");
  return "created";
}

function main(argv) {
  const get = (flag) => {
    const i = argv.indexOf(flag);
    return i >= 0 ? argv[i + 1] : undefined;
  };
  const name = get("--name");
  const rel = get("--target");
  if (!name || !rel) throw new Error("usage: link-shared.mjs --name <repo> --target <relative dir> [--strict]");
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const pinned = parseLock(readFileSync(resolve(root, "shared.lock"), "utf8"), name);
  const link = resolve(root, "vendor", name);
  const state = ensureLink({ link, target: resolve(root, rel) });
  let head = null;
  try {
    head = execFileSync("git", ["-C", link, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
  } catch {
    /* not a git checkout */
  }
  const strict = argv.includes("--strict") || process.env.CI === "true";
  if (head === null) {
    if (strict) throw new Error(`cannot read the commit of ${link}`);
    console.warn(`warning: ${link} is not a git checkout, cannot compare with shared.lock`);
    console.log(`${name}: ${state}`);
    return;
  }
  const problem = checkHead(head, pinned, name);
  if (problem) {
    if (strict) throw new Error(problem);
    console.warn(`warning: ${problem}`);
  }
  console.log(`${name}: ${state} (${head.slice(0, 7)})`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`link-shared: ${e.message}`);
    process.exit(1);
  }
}
