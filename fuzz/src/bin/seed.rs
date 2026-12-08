//! Writes the seed corpora: `cargo run --manifest-path fuzz/Cargo.toml --bin seed`
//! (run from the repository root; output goes to `fuzz/corpus/<target>/`, which is
//! git-ignored).

use std::fs;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus");
    let mut n = 0;
    for (target, name, bytes) in image_forge_fuzz::seeds::corpus_files() {
        let dir = root.join(target);
        if let Err(e) = fs::create_dir_all(&dir) {
            eprintln!("cannot create {}: {e}", dir.display());
            std::process::exit(1);
        }
        if let Err(e) = fs::write(dir.join(&name), bytes) {
            eprintln!("cannot write {name}: {e}");
            std::process::exit(1);
        }
        n += 1;
    }
    println!("wrote {n} seed files under {}", root.display());
}
