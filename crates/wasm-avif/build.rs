//! Link settings for the browser package: a hard 1 GiB linear-memory maximum (a 16 MP encode measured about
//! 0.5 GiB), so a runaway fails inside the worker instead of exhausting the tab.
//!
//! The threads build (nightly, `+atomics`) also needs a shared memory that the thread-pool workers can import,
//! and the thread-local-storage symbols wasm-bindgen uses to give each worker its own TLS block.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=--max-memory=1073741824");
        let features = std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
        let atomics = features.split(',').any(|f| f == "atomics");
        // The thread pool cannot work on an unshared memory, and a shared one is no use without the pool.
        assert!(
            atomics == std::env::var("CARGO_FEATURE_THREADS").is_ok(),
            "feature `threads` and the `atomics` target feature go together (see docs/threads.md)"
        );
        if atomics {
            for arg in [
                "--shared-memory",
                "--import-memory",
                "--export=__wasm_init_tls",
                "--export=__tls_size",
                "--export=__tls_align",
                "--export=__tls_base",
            ] {
                println!("cargo:rustc-link-arg={arg}");
            }
        }
    }
}
