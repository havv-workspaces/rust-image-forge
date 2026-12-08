# Contributing

Thanks for your interest. This is a small project; keep changes small and focused.

## Branches

Work happens on `dev`; `main` holds released code and is updated from `dev` by the owner. Open pull requests against `dev`. Keep `git pull` merge-based: no rebasing of shared branches, no force pushes.

Dependabot opens its weekly update pull requests against `dev`; its security updates always target the default branch (`main`) and need a merge back into `dev`.

## Toolchain

The Rust toolchain is pinned to an exact version in `rust-toolchain.toml` and in `RUST_TOOLCHAIN` of `.github/workflows/ci.yml`. Bumping it is a manual change: update both files together and run the full checks (new lints can break `-D warnings`). Run `rustup toolchain install <version>` once after a bump.

## Tests

Before opening a pull request, run:

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
```

For changes under `crates/wasm`, also `wasm-pack build crates/wasm --target web --release`, `wasm-pack test --node --release crates/wasm` and `node --test crates/wasm/tests/glue.test.mjs`. For `crates/worker`, `worker-build --release crates/worker` and the local smoke test (see the README). Bug fixes need a test that fails without the fix. `core` and `stats` forbid `unsafe` code; avoid `unwrap`, `expect` and indexing on paths that handle input data.

## No unmeasured performance claims

Do not write a speed, size or memory number anywhere (code comments, README, pull request text) unless you measured it and recorded the method, machine and commit in `docs/benchmarks.md`. Say "not measured" instead of guessing.

## Privacy

Nothing may send image data, file names, sizes, IP addresses or other identifying data to a server. The Worker must keep ignoring IP, User-Agent, Referer and Origin.

## Commits

English, imperative subject in the form `type(scope): summary`, for example `fix(core): refuse SVG ids the pre-pass cannot map`. Types in use: `feat`, `fix`, `test`, `docs`, `build`, `ci`, `chore`. One logical change per commit.

## Licence

By contributing you agree that your contribution is licensed under the MIT licence of this project.
