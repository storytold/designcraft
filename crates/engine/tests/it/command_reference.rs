//! `cargo xtask commands` writes the command reference from the registry of the system it runs on,
//! so every system registers the same commands (#5240). One that a system can't run is disabled
//! there, with the reason.

use std::path::{Path, PathBuf};

use designcraft_engine::{Session, cmd::reference, find_command};
use serde_json::json;

/// The Rust files under `dir`.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(path);
            }
        }
    }
    files
}

/// Whether `line` starts a command's entry, adds a list of them to the registry, or declares one.
fn registers(line: &str) -> bool {
    line.contains("cmd!(") || line.contains("specs()") || line.contains("CommandSpec")
}

/// The lines of `source` that register commands under a `#[cfg]` other than `#[cfg(test)]`.
fn conditional_registrations(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut conditional = false;
    for line in source.lines().map(str::trim) {
        if line.starts_with("#[cfg(") {
            conditional |= line != "#[cfg(test)]";
        } else if !(line.is_empty() || line.starts_with("#[") || line.starts_with("//")) {
            if conditional && registers(line) {
                found.push(line);
            }
            conditional = false;
        }
    }
    found
}

#[test]
fn no_command_is_registered_on_some_systems_only() {
    // The other system's registry can't be built here, so this reads the source.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = rust_files(&src.join("cmd"));
    files.push(src.join("cmd.rs"));
    let mut entries = 0;
    let mut conditional = Vec::new();
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        entries += source.lines().filter(|line| registers(line)).count();
        conditional.extend(conditional_registrations(&source).into_iter().map(|line| format!("{}: {line}", file.display())));
    }
    assert!(entries >= designcraft_engine::command_specs().len(), "the scan finds where commands are registered");
    assert!(
        conditional.is_empty(),
        "register these on every system and disable them, with the reason, where they can't run:\n{}",
        conditional.join("\n")
    );
}

#[test]
fn printer_media_is_listed_everywhere_and_refused_without_cups() {
    assert!(reference::markdown().contains("\n### `file.printerMedia`\n"));
    let mut s = Session::new();
    let info = find_command("file.printerMedia").unwrap().info(&s);
    let cups = craft_print::backend() == Some(craft_print::Backend::Cups);
    assert_eq!(info.enabled, cups);
    if !cups {
        let reason = info.disabled_reason.unwrap();
        assert!(reason.contains("CUPS"), "{reason}");
        let error = s.execute("file.printerMedia", &json!({"printer": "Office"})).unwrap_err().to_string();
        assert!(error.contains(&reason), "{error}");
    }
}
