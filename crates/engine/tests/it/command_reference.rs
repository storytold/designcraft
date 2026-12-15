//! The command reference in the user docs is written from the registry; this keeps it current.
//! `cargo xtask commands` rewrites the page by running this test with
//! `DESIGNCRAFT_WRITE_COMMAND_REFERENCE` set.

use std::path::Path;

use designcraft_engine::cmd::reference;

#[test]
fn the_command_reference_page_matches_the_registry() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(reference::PATH);
    let want = reference::markdown();
    if std::env::var_os("DESIGNCRAFT_WRITE_COMMAND_REFERENCE").is_some() {
        std::fs::write(&path, &want).unwrap();
        return;
    }
    // A Windows checkout may have turned the page's line endings into CRLF.
    let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(have == want, "{} is out of date: run `cargo xtask commands` and commit the page", reference::PATH);
}
