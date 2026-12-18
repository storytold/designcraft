//! Workspace tooling: `cargo xtask <command>`.
//!
//! Pure Rust (std + serde_json). External tools (`cargo`, `curl`, `tar`) are
//! invoked through `std::process::Command`.

mod assets;
mod ico;
mod layers;
mod parity;
mod pdf_deps;
mod release_notes;
mod stats;
mod version;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  assets          check that every icon/image/font/asset is attributed in ASSETS.md
  layers          enforce the crate dependency layering (plan/architecture.md §3)
  pdf-deps        verify the pinned PDF backend, including Krilla dependencies
  wasm            cargo check --target wasm32-unknown-unknown for the wasm-safe crates (one call)
  test            workspace tests (cargo nextest when installed, else cargo test), then doctests
  i18n-report     list the interface strings each language shows in English (always passes)
  ci              fmt --check, pdf-deps, clippy -D warnings, test, i18n-report, doctest, assets,
                  layers, wasm (stops at first failure)
  corpus [--download]
                  show where test corpora live; --download fetches PngSuite into corpus/pngsuite
  stats [--exact] count tests and lines per crate (--exact: ask the test harness via `-- --list`)
  commands        rewrite the command reference (docs/user/reference/commands.md) from the registry
  parity          recompute the InDesign feature-parity summary in docs/parity-checklist.md
  release-notes [--from <ref>] [--to <ref>] [--repo <owner/name>] [--out <file>]
                  draft Markdown release notes from the PRs merged between two refs (read-only, needs gh)
  ico <out.ico> <in.png>...
                  pack square PNGs (<= 256 px) into a Windows .ico (see packaging/icons.sh)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let result = match args.first().map(String::as_str) {
        Some("assets") => assets::run(&root()),
        Some("layers") => cmd_layers(),
        Some("pdf-deps") => pdf_deps::run(&root()),
        Some("wasm") => cmd_wasm(),
        Some("test") => cmd_test().and_then(|()| cmd_doctest()),
        Some("i18n-report") => cmd_i18n_report(),
        Some("ci") => cmd_ci(),
        Some("corpus") => cmd_corpus(rest.contains(&"--download")),
        Some("stats") => stats::run(&root(), rest.contains(&"--exact")),
        Some("commands") => cmd_commands(),
        Some("parity") => parity::run(&root()),
        Some("ico") => ico::run(&rest),
        Some("release-notes") => release_notes::run(&root(), &rest),
        Some("version") => version::run(&root(), &rest),
        Some("-h" | "--help" | "help") | None => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Workspace root (parent of the xtask crate).
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask has a parent dir").to_path_buf()
}

pub fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    c
}

fn run(mut cmd: Command, what: &str) -> Result<(), String> {
    eprintln!("$ {what}");
    let status = cmd.status().map_err(|e| format!("{what}: failed to spawn: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{what}: exited with {status}")) }
}

pub fn metadata() -> Result<serde_json::Value, String> {
    let out = cargo().args(["metadata", "--format-version", "1", "--no-deps"]).output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

fn cmd_layers() -> Result<(), String> {
    let crates = layers::from_metadata(&metadata()?)?;
    println!("Dependency layering (plan/architecture.md §3)\n");
    println!("{:<28} {:<14} workspace deps", "crate", "layer");
    for c in &crates {
        let ws: Vec<String> = c
            .deps
            .iter()
            .filter(|d| d.workspace)
            .map(|d| {
                let k = match d.kind {
                    layers::DepKind::Normal => "",
                    layers::DepKind::Dev => " (dev)",
                    layers::DepKind::Build => " (build)",
                };
                format!("{}{k}", layers::short_name(&d.name))
            })
            .collect();
        println!("{:<28} {:<14} {}", c.name, layers::describe(layers::classify(&c.name)), ws.join(", "));
    }
    let violations = layers::check(&crates);
    println!();
    if violations.is_empty() {
        println!("OK: {} crates, no layering violations.", crates.len());
        Ok(())
    } else {
        println!("{} violation(s):", violations.len());
        for v in &violations {
            println!("  - {v}");
        }
        Err(format!("{} layering violation(s)", violations.len()))
    }
}

/// Workspace packages that must build for wasm32: all L0–L5 crates plus
/// the egui shell.
fn wasm_set() -> Result<Vec<String>, String> {
    let crates = layers::from_metadata(&metadata()?)?;
    Ok(crates
        .into_iter()
        .filter(|c| match layers::classify(&c.name) {
            Some(layers::Class::Layer(l)) => l <= 5 || layers::short_name(&c.name) == "ui-egui",
            Some(layers::Class::Standalone) => true,
            _ => false,
        })
        .map(|c| c.name)
        .collect())
}

/// One `cargo check` for the whole set: each crate is checked once, and
/// `--keep-going` still reports every failing crate. Features unify across the
/// set, so each crate is checked with the union of the features the set enables.
fn cmd_wasm() -> Result<(), String> {
    let set = wasm_set()?;
    if set.is_empty() {
        return Err("no wasm-safe crates found in the workspace metadata".into());
    }
    let mut c = cargo();
    c.args(["check", "--target", "wasm32-unknown-unknown", "--keep-going"]);
    for pkg in &set {
        c.args(["-p", pkg]);
    }
    run(c, &format!("cargo check --target wasm32-unknown-unknown --keep-going -p {}", set.join(" -p ")))?;
    println!("\nwasm32-unknown-unknown check: ok ({} crates: {})", set.len(), set.join(", "));
    Ok(())
}

/// Test targets for the test build. Examples are left out so they aren't
/// linked; clippy `--all-targets` still compiles them.
const TEST_TARGETS: [&str; 4] = ["--workspace", "--lib", "--bins", "--tests"];

fn nextest_available() -> bool {
    cargo().args(["nextest", "--version"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn cmd_test() -> Result<(), String> {
    let mut c = cargo();
    let tool = if nextest_available() {
        c.args(["nextest", "run"]);
        "nextest run"
    } else {
        eprintln!("note: cargo-nextest is not installed, running cargo test (cargo install cargo-nextest --locked)");
        c.arg("test");
        "test"
    };
    c.args(TEST_TARGETS);
    run(c, &format!("cargo {tool} {}", TEST_TARGETS.join(" ")))
}

/// Runs the ignored `missing_translations_report` test with its output shown. It takes the test
/// step's targets, so it reuses that build.
fn cmd_i18n_report() -> Result<(), String> {
    const REPORT: &str = "i18n::tests::missing_translations_report";
    let mut c = cargo();
    if nextest_available() {
        c.args(["nextest", "run", "--cargo-quiet"]).args(TEST_TARGETS);
        c.args(["--run-ignored", "only", "--no-capture", "--status-level", "fail", "--final-status-level", "fail", "-E"]);
        c.arg(format!("package(designcraft-ui-egui) & test(={REPORT})"));
    } else {
        c.args(["test", "-q"]).args(TEST_TARGETS).args(["--", "--ignored", "--exact", REPORT, "--nocapture"]);
    }
    run(c, &format!("missing translations ({REPORT})"))
}

/// nextest does not run doctests.
fn cmd_doctest() -> Result<(), String> {
    let mut c = cargo();
    c.args(["test", "--workspace", "--doc"]);
    run(c, "cargo test --workspace --doc")
}

/// The engine's command-reference test writes the page when the variable is set; without it the
/// same test, run by `cargo xtask test`, fails while the page is out of date.
fn cmd_commands() -> Result<(), String> {
    let mut c = cargo();
    c.args(["test", "-p", "designcraft-engine", "--test", "it", "--", "command_reference::", "--quiet"]);
    c.env("DESIGNCRAFT_WRITE_COMMAND_REFERENCE", "1");
    run(c, "DESIGNCRAFT_WRITE_COMMAND_REFERENCE=1 cargo test -p designcraft-engine --test it -- command_reference::")
}

fn cmd_ci() -> Result<(), String> {
    type Step = (&'static str, Box<dyn Fn() -> Result<(), String>>);
    let steps: Vec<Step> = vec![
        (
            "fmt",
            Box::new(|| {
                let mut c = cargo();
                c.args(["fmt", "--all", "--", "--check"]);
                run(c, "cargo fmt --all -- --check")
            }),
        ),
        ("pdf-deps", Box::new(|| pdf_deps::run(&root()))),
        (
            "clippy",
            Box::new(|| {
                let mut c = cargo();
                c.args(["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]);
                run(c, "cargo clippy --workspace --all-targets -- -D warnings")
            }),
        ),
        ("test", Box::new(cmd_test)),
        ("i18n-report", Box::new(cmd_i18n_report)),
        ("doctest", Box::new(cmd_doctest)),
        ("assets", Box::new(|| assets::run(&root()))),
        ("layers", Box::new(cmd_layers)),
        ("wasm", Box::new(cmd_wasm)),
    ];
    let mut done = Vec::new();
    for (name, f) in &steps {
        eprintln!("\n=== ci: {name} ===");
        if let Err(e) = f() {
            println!("\nCI summary:");
            for d in &done {
                println!("  ok    {d}");
            }
            println!("  FAIL  {name}: {e}");
            for (n, _) in steps.iter().skip(done.len() + 1) {
                println!("  skip  {n}");
            }
            return Err(format!("ci failed at `{name}`"));
        }
        done.push(*name);
    }
    println!("\nCI summary: all {} steps passed ({})", done.len(), done.join(", "));
    Ok(())
}

const PNGSUITE_URL: &str = "http://www.schaik.com/pngsuite/PngSuite-2017jul19.tgz";
/// The real archive is 68 KB, 178 entries and 256 KB expanded; the site has no HTTPS, so what
/// arrives is bounded instead of trusted: compressed size, entries, and expanded bytes.
const PNGSUITE_MAX_ARCHIVE: u64 = 1 << 20;
const PNGSUITE_MAX_ENTRIES: usize = 1000;
const PNGSUITE_MAX_EXTRACTED: u64 = 16 << 20;

/// Bytes of the files under `dir`; `u64::MAX` when any part of it cannot be read, so the caller refuses it.
fn dir_bytes(dir: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { return u64::MAX };
        for e in rd {
            let Ok(e) = e else { return u64::MAX };
            match e.metadata() {
                Ok(m) if m.is_dir() => stack.push(e.path()),
                Ok(m) => total = total.saturating_add(m.len()),
                Err(_) => return u64::MAX,
            }
        }
    }
    total
}

/// Whether the file bytes of the tar.gz at `tgz` add up to at most `max`, found by streaming them
/// through `tar -xzOf` and counting: nothing is written to disk, and a decompression bomb is cut
/// off (the child is killed) as soon as it passes `max`.
fn expands_within(tgz: &Path, max: u64) -> Result<bool, String> {
    use std::io::Read;
    let mut child = Command::new("tar")
        .arg("-xzOf")
        .arg(tgz)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("tar -xzOf: failed to spawn: {e}"))?;
    let Some(out) = child.stdout.take() else { return Err("tar -xzOf: no stdout".into()) };
    let n = std::io::copy(&mut out.take(max.saturating_add(1)), &mut std::io::sink()).map_err(|e| format!("tar -xzOf: {e}"))?;
    if n > max {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(false);
    }
    // Within the cap only counts when tar read the whole archive: an early exit proves nothing.
    let status = child.wait().map_err(|e| format!("tar -xzOf: {e}"))?;
    if status.success() { Ok(true) } else { Err(format!("tar -xzOf {} failed ({status}); archive refused", tgz.display())) }
}

/// Why a tar listing can't be extracted safely, if it can't: `names` is the `tar -tzf` output (one
/// member name per line) and `verbose` the `tar -tvzf` output, whose first character on each line is the
/// member type. Only regular files (`-`) and directories (`d`) with relative names that never climb
/// out of the target (`..`) are allowed, so a symlink, hard link or device can't be planted.
fn unsafe_tar_member(names: &str, verbose: &str) -> Option<String> {
    for name in names.lines() {
        let climbs = name.split(['/', '\\']).any(|part| part == "..");
        if climbs || name.starts_with(['/', '\\']) || name.as_bytes().get(1) == Some(&b':') {
            return Some(format!("name {name:?}"));
        }
    }
    for line in verbose.lines() {
        if !matches!(line.chars().next(), Some('-' | 'd')) {
            return Some(format!("entry type in {line:?}"));
        }
    }
    None
}

fn cmd_corpus(download: bool) -> Result<(), String> {
    let corpus = root().join("corpus");
    println!(
        "Test corpora live under {} (git-ignored, never committed).
Tests that use a corpus skip cleanly when it is absent.

  corpus/pngsuite/   PngSuite (public domain) — designcraft-codecs compares every file
                     against the `image` crate. Fetch: cargo xtask corpus --download
  corpus/psd/        PSD samples from MIT/BSD projects (ag-psd, psd-tools test data).
                     Copy files in manually; licences must be MIT/BSD/CC0.
  corpus/tiff/       libtiff pics (optional)
  corpus/exr/        OpenEXR sample images (optional)
  corpus/raw/        raw.pixls.us samples, CC0 (optional)
",
        corpus.display()
    );
    if !download {
        return Ok(());
    }
    let dest = corpus.join("pngsuite");
    std::fs::create_dir_all(&dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
    let tgz = corpus.join("PngSuite-2017jul19.tgz");
    let mut curl = Command::new("curl");
    curl.args(["-fsSL", "--max-filesize"]).arg(PNGSUITE_MAX_ARCHIVE.to_string()).arg("-o").arg(&tgz).arg(PNGSUITE_URL);
    run(curl, &format!("curl {PNGSUITE_URL}"))?;
    let refuse = |why: String| {
        let _ = std::fs::remove_file(&tgz);
        Err(why)
    };
    if std::fs::metadata(&tgz).map_or(true, |m| m.len() > PNGSUITE_MAX_ARCHIVE) {
        return refuse(format!("the PngSuite download is larger than {PNGSUITE_MAX_ARCHIVE} bytes"));
    }
    let listing = Command::new("tar").arg("-tzf").arg(&tgz).output().map_err(|e| format!("tar -tzf: failed to spawn: {e}"))?;
    if !listing.status.success() || listing.stdout.iter().filter(|b| **b == b'\n').count() > PNGSUITE_MAX_ENTRIES {
        return refuse(format!("the PngSuite download isn't a tar.gz of at most {PNGSUITE_MAX_ENTRIES} entries"));
    }
    let verbose = Command::new("tar").arg("-tvzf").arg(&tgz).output().map_err(|e| format!("tar -tvzf: failed to spawn: {e}"))?;
    if !verbose.status.success() {
        return refuse("the PngSuite download isn't a readable tar.gz".into());
    }
    if let Some(why) = unsafe_tar_member(&String::from_utf8_lossy(&listing.stdout), &String::from_utf8_lossy(&verbose.stdout)) {
        return refuse(format!("the PngSuite archive has an unsafe member ({why}); nothing was extracted"));
    }
    match expands_within(&tgz, PNGSUITE_MAX_EXTRACTED) {
        Ok(true) => {}
        Ok(false) => return refuse(format!("the PngSuite archive expands to more than {PNGSUITE_MAX_EXTRACTED} bytes; nothing was extracted")),
        Err(e) => return refuse(e),
    }
    let mut tar = Command::new("tar");
    tar.arg("-xzf").arg(&tgz).arg("-C").arg(&dest);
    if let Err(e) = run(tar, "tar -xzf PngSuite-2017jul19.tgz") {
        let _ = std::fs::remove_dir_all(&dest);
        return refuse(e);
    }
    let _ = std::fs::remove_file(&tgz);
    if dir_bytes(&dest) > PNGSUITE_MAX_EXTRACTED {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(format!("the PngSuite archive expanded to more than {PNGSUITE_MAX_EXTRACTED} bytes; removed {}", dest.display()));
    }
    let n = std::fs::read_dir(&dest).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
    println!("PngSuite: {n} PNG files in {}", dest.display());
    if n == 0 { Err("no PNG files extracted".into()) } else { Ok(()) }
}

#[cfg(test)]
mod corpus_tests {
    use super::*;

    #[test]
    fn a_tarball_that_expands_past_the_cap_is_refused_without_extracting() {
        let dir = std::env::temp_dir().join(format!("dc-xtask-corpus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("big"), vec![0u8; 100_000]).unwrap();
        let tgz = dir.join("a.tgz");
        let made = Command::new("tar").arg("-czf").arg(&tgz).arg("-C").arg(&dir).arg("big").status();
        if made.is_ok_and(|s| s.success()) {
            assert_eq!(expands_within(&tgz, 100_000), Ok(true));
            assert_eq!(expands_within(&tgz, 99_999), Ok(false));
            // A truncated archive makes tar fail: not a within-cap answer.
            let bytes = std::fs::read(&tgz).unwrap();
            std::fs::write(&tgz, &bytes[..bytes.len() / 2]).unwrap();
            assert!(expands_within(&tgz, 1 << 20).is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_tar_members_are_refused() {
        let ok_names = "PngSuite/\nPngSuite/basn0g01.png\n";
        let ok_verbose = "drwxr-xr-x 0/0 0 2017-07-19 00:00 PngSuite/\n-rw-r--r-- 0/0 164 2017-07-19 00:00 PngSuite/basn0g01.png\n";
        assert_eq!(unsafe_tar_member(ok_names, ok_verbose), None);
        assert!(unsafe_tar_member("../evil.png\n", "-rw-r--r-- 0/0 1 2017-07-19 00:00 ../evil.png\n").is_some());
        assert!(unsafe_tar_member("a/../../evil.png\n", "-rw-r--r-- 0/0 1 2017-07-19 00:00 a/../../evil.png\n").is_some());
        assert!(unsafe_tar_member("/etc/evil.png\n", "-rw-r--r-- 0/0 1 2017-07-19 00:00 /etc/evil.png\n").is_some());
        assert!(unsafe_tar_member("link\n", "lrwxrwxrwx 0/0 0 2017-07-19 00:00 link -> /etc\n").is_some());
        assert!(unsafe_tar_member("dev\n", "crw-r--r-- 0/0 0 2017-07-19 00:00 dev\n").is_some());
    }
}
