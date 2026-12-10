//! Link settings for the browser package: a hard 1 GiB linear-memory maximum (a 16 MP encode measured about
//! 0.5 GiB), so a runaway fails inside the worker instead of exhausting the tab.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=--max-memory=1073741824");
    }
}
