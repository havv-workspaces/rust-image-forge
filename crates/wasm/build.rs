//! Link settings for the browser package only (the worker crate shares the wasm32 target
//! and `.cargo/config.toml`, but has a 128 MB isolate and needs no cap of its own).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        // Hard 2 GiB (32768 pages) linear-memory maximum: a memory bomb fails inside the
        // worker instead of exhausting the tab, while a maximum-size (50 MP) conversion
        // still fits. Applies to the cdylib and to the wasm-bindgen test binaries.
        println!("cargo:rustc-link-arg=--max-memory=2147483648");
    }
}
