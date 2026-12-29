//! Writes the command reference page for the user docs from the registry.
//! `cargo xtask commands` runs it.

use std::path::Path;

use designcraft_engine::cmd::reference;

fn main() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(reference::PATH);
    std::fs::write(&path, reference::markdown()).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}
