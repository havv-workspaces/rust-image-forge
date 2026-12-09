//! Link settings for the browser package: a hard 1 GiB linear-memory maximum, so a hostile manifest fails inside
//! the worker instead of exhausting the tab (inputs are at most 50 MiB).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=--max-memory=1073741824");
    }
}
