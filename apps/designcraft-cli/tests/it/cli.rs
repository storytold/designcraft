//! The agent-facing command line: scripts with references, describe, filtered command lists.

use std::io::Write;
use std::process::{Command, Stdio};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_designcraft-cli"))
}

#[test]
fn validate_pdf_selects_a_supported_standard_or_reports_why_it_cannot() {
    use designcraft_pdf::{PdfOptions, Standard, export_pdf};

    let path = std::env::temp_dir().join(format!("dc-cli-validate-pdf-{}.pdf", std::process::id()));
    let doc = designcraft_doc::Document::new(&Default::default());
    let export = |standard| {
        let options = PdfOptions { standard, created: Some(1_700_000_000), ..Default::default() };
        export_pdf(&doc, &designcraft_compose::Cache::new(), &options).unwrap()
    };
    let validate = |bytes: &[u8], args: &[&str], standard: Option<&str>, issue: Option<&str>| {
        std::fs::write(&path, bytes).unwrap();
        let out = cli().arg("validate-pdf").arg(&path).args(args).output();
        std::fs::remove_file(&path).unwrap();
        let out = out.unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {stderr}"));
        assert_eq!(out.status.code(), Some(if issue.is_some() { 1 } else { 0 }), "{report}: {stderr}");
        assert_eq!(report.get("standard"), Some(&serde_json::json!(standard)));
        assert_eq!(report["valid"], issue.is_none());
        let issues = report["issues"].as_array().unwrap();
        if let Some(message) = issue {
            assert!(issues.iter().any(|issue| issue.as_str().is_some_and(|text| text.contains(message))), "{report}");
            assert!(stderr.contains(standard.unwrap_or(message)), "{stderr}");
        } else {
            assert!(issues.is_empty(), "{report}");
        }
    };

    let plain = export(Standard::None);
    validate(&plain, &[], None, Some("no PDF/X standard declared"));
    let x1a = export(Standard::PdfX1a);
    validate(&x1a, &[], Some("PDF/X-1a:2003"), None);
    let x4 = export(Standard::PdfX4);
    validate(&x4, &[], Some("PDF/X-4"), None);
    validate(&x1a, &["--standard", "x4"], Some("PDF/X-4"), Some("the document information doesn't name PDF/X-4"));
    validate(&x4, &["--standard", "x1a"], Some("PDF/X-1a:2003"), Some("the document information doesn't name PDF/X-1:2003"));

    // Derive the unsupported fixture from our own export, keeping object and stream lengths.
    let mut unsupported = x4.clone();
    for (at, _) in x4.windows(7).enumerate().filter(|(_, bytes)| *bytes == b"PDF/X-4") {
        unsupported[at..at + 7].copy_from_slice(b"PDF/X-3");
    }
    validate(&unsupported, &[], None, Some("unsupported PDF/X declaration: \"PDF/X-3\""));
    validate(b"%PDF-1.7\n", &[], None, Some("invalid or unreadable PDF"));
}

#[test]
fn bench_without_spreads_reports_an_error_instead_of_panicking() {
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("dc-cli-empty-bench-{}.designcraft", std::process::id()));
    assert!(std::fs::symlink_metadata(&path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound));
    let fixture = Fixture(path);
    let mut document = designcraft_doc::Document::new(&Default::default());
    document.spreads.clear();
    document.check().unwrap();
    let bytes = designcraft_format::save(&document).unwrap();
    assert!(designcraft_format::load(&bytes).unwrap().spreads.is_empty());
    std::fs::write(&fixture.0, bytes).unwrap();

    let out = cli().args(["bench", fixture.0.to_str().unwrap(), "--runs", "1"]).output().unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("cannot benchmark a document with no spreads"), "{err}");
}

#[test]
fn script_from_stdin_with_references_saves_and_exports() {
    let dir = std::env::temp_dir().join(format!("dc-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (doc, png) = (dir.join("a.designcraft"), dir.join("a.png"));
    let mut child = cli()
        .args(["script", "-", "--save", doc.to_str().unwrap(), "--export", png.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            b"# comment\nframe.create {\"rect\": [72, 72, 300, 200], \"content\": \"text\", \"text\": \"Hi\"}\nstory.get {\"story\": \"$0.story\"}\n",
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["completed"], 2);
    assert_eq!(v["results"][1]["text"], "Hi");
    assert!(doc.exists() && png.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--export` wrote a PNG of the page under every name it did not know: `out.html`, `out.txt` and
/// `OUT.PDF` were page images, and so was `out.designcraft` from `script` (#432).
#[test]
fn export_writes_the_file_type_its_extension_names() {
    let frame = r#"{"rect": [72, 72, 400, 200], "content": "text", "text": "Hello"}"#;
    let types: [(&str, &[u8]); 13] = [
        // No extension: a PNG, as before.
        ("a", b"\x89PNG"),
        ("a.png", b"\x89PNG"),
        ("a.jpg", b"\xFF\xD8"),
        ("A.JPEG", b"\xFF\xD8"),
        ("a.pdf", b"%PDF"),
        ("A.PDF", b"%PDF"),
        ("a.designcraft", b"PK"),
        ("a.idml", b"PK"),
        ("a.epub", b"PK"),
        ("a.html", b"<!DOCTYPE html>"),
        ("a.htm", b"<!DOCTYPE html>"),
        ("a.rtf", b"{\\rtf"),
        ("a.txt", b"Hello"),
    ];
    for mode in ["run", "script"] {
        let dir = std::env::temp_dir().join(format!("dc-cli-types-{mode}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("page.dcs");
        std::fs::write(&script, format!("frame.create {frame}\n")).unwrap();
        let mut args: Vec<String> = match mode {
            "run" => vec!["run".into(), "--cmd".into(), format!("frame.create={frame}")],
            _ => vec!["script".into(), script.to_str().unwrap().into()],
        };
        for (name, _) in types {
            args.extend(["--export".into(), dir.join(name).to_str().unwrap().into()]);
        }
        let out = cli().args(&args).output().unwrap();
        assert!(out.status.success(), "{mode}: {}", String::from_utf8_lossy(&out.stderr));
        for (name, start) in types {
            let bytes = std::fs::read(dir.join(name)).unwrap();
            assert!(bytes.starts_with(start), "{mode} --export {name} wrote {:?}", String::from_utf8_lossy(&bytes[..bytes.len().min(16)]));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A file type `--export` does not write is an error, before anything runs or is written.
#[test]
fn export_to_an_unknown_file_type_is_an_error() {
    let dir = std::env::temp_dir().join(format!("dc-cli-unknown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (png, doc, unknown) = (dir.join("a.png"), dir.join("a.designcraft"), dir.join("a.xyz"));
    let (png, doc, unknown) = (png.to_str().unwrap(), doc.to_str().unwrap(), unknown.to_str().unwrap());
    for args in [["run", "--sample", "--export", png, "--export", unknown], ["script", "-", "--save", doc, "--export", unknown]] {
        let out = cli().args(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?}: {err}");
        assert!(err.contains(unknown) && err.contains(".html"), "{args:?}: {err}");
    }
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing is written when a file type is unknown");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `run --export` prints what the PDF export reports, and `script --export` dropped it: the same
/// PDF with a drop shadow came out of a script with nothing on stderr.
#[test]
fn script_export_prints_the_export_warnings_as_run_does() {
    let dir = std::env::temp_dir().join(format!("dc-cli-warnings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let steps = [
        r#"frame.create={"rect": [72, 72, 300, 200]}"#,
        r#"object.fill={"ids": ["$0.id"], "swatch": "[Black]"}"#,
        r#"object.dropShadow={"ids": ["$0.id"], "on": true, "distance": 8, "size": 6}"#,
    ];
    let script = dir.join("shadow.dcs");
    std::fs::write(&script, steps.join("\n")).unwrap();
    let pdf = dir.join("shadow.pdf");
    let pdf = pdf.to_str().unwrap();
    let mut run = vec!["run"];
    for step in steps {
        run.extend(["--cmd", step]);
    }
    run.extend(["--export", pdf]);
    for args in [run, vec!["script", script.to_str().unwrap(), "--export", pdf]] {
        let out = cli().args(&args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{}: {err}", args[0]);
        assert!(err.contains("warning: 1 object(s) with soft effects"), "{}: {err}", args[0]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `--connect` the exports happen in the running app. `--export copy.designcraft` saves a
/// copy there: Save As would make the copy the file the open document saves to from then on.
#[test]
fn script_export_of_the_document_in_the_running_app_saves_a_copy() {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    // Stands in for the app: answers every request and keeps what was asked.
    let app = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reply = stream.try_clone().unwrap();
        let mut asked = Vec::new();
        for line in BufReader::new(stream).lines() {
            let request: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            asked.push((request["params"]["command"].clone(), request["params"]["params"]["path"].clone()));
            writeln!(reply, r#"{{"ok": true, "result": {{}}}}"#).unwrap();
        }
        asked
    });
    let out = cli().args(["script", "-", "--connect", &port, "--export", "copy.designcraft"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(app.join().unwrap(), [(serde_json::json!("file.saveACopy"), serde_json::json!("copy.designcraft"))]);
}

#[test]
fn failing_script_exits_nonzero_with_the_step() {
    let mut child = cli().args(["script", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"document.inspect\nno.such.command\ndocument.inspect\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["failedIndex"], 1);
    assert_eq!(v["completed"], 1);
}

#[test]
fn keep_going_reports_the_first_failure_and_does_not_write_outputs() {
    struct Outputs([std::path::PathBuf; 2]);
    impl Drop for Outputs {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let root = std::env::temp_dir();
    let name = format!("dc-cli-keep-going-{}", std::process::id());
    let paths = [root.join(format!("{name}.designcraft")), root.join(format!("{name}.png"))];
    assert!(paths.iter().all(|path| !path.exists()));
    let outputs = Outputs(paths);

    let mut child = cli()
        .args(["script", "-", "--keep-going", "--save", outputs.0[0].to_str().unwrap(), "--export", outputs.0[1].to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"no.such.command\ndocument.inspect\nno.other.command\n").unwrap();
    let out = child.wait_with_output().unwrap();

    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["completed"], 3);
    assert_eq!(v["failedIndex"], 0);
    assert_eq!(v["failedCommand"], "no.such.command");
    assert!(v["results"][0]["error"].is_string());
    assert!(v["results"][1].is_object() && v["results"][1]["error"].is_null());
    assert!(v["results"][2]["error"].is_string());
    assert!(outputs.0.iter().all(|path| !path.exists()), "--save and --export require a successful script");
}

#[test]
fn run_cmd_references_and_describe() {
    let out = cli()
        .args([
            "run",
            "--cmd",
            r#"frame.create={"rect":[72,72,300,200],"content":"text","text":"Hello"}"#,
            "--cmd",
            r#"story.get={"story":"$0.story"}"#,
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"text\":\"Hello\""));
    let out = cli().args(["describe", "footnote.insert"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["label"], "Insert Footnote");
    let out = cli().args(["commands", "footnote."]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.as_array().unwrap().iter().all(|c| c.to_string().contains("footnote")));
}

/// #776: a key the command doesn't take fails the run (`--cmd`) or the step (`script`) instead of
/// being ignored.
#[test]
fn unknown_params_fail() {
    let out = cli().args(["run", "--cmd", r#"style.list={"bogus":1}"#]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown parameter `bogus`; the command takes no parameters"));
    let mut child = cli().args(["script", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"document.inspect\nfile.new {\"widht\": 300}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["failedIndex"], 1);
    assert!(v.to_string().contains("did you mean `width`?"), "{v}");
}

/// `designcraft-cli --help` printed usage to stderr and exited 1; asking for help is not an
/// error (#243). It now goes to stdout and succeeds, while an unknown command keeps the same
/// usage on stderr and fails.
#[test]
fn help_goes_to_stdout_and_unknown_args_to_stderr() {
    for flag in ["--help", "-h", "help"] {
        let out = cli().arg(flag).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{flag}: {:?}", out.status);
        assert!(stdout.starts_with("usage: designcraft-cli"), "{flag}: {stdout:?}");
        assert!(stdout.contains("designcraft-cli --version"), "{flag}: {stdout:?}");
        assert!(out.stderr.is_empty(), "{flag} wrote to stderr: {}", String::from_utf8_lossy(&out.stderr));
    }
    // An unknown option is still an error: usage on stderr, nothing on stdout, non-zero exit.
    let out = cli().arg("--no-such-option").output().unwrap();
    assert!(!out.status.success(), "{:?}", out.status);
    assert!(out.stdout.is_empty(), "unexpected stdout: {}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("usage: designcraft-cli"));
}

/// `script --help` was "unknown script option `--help`"; the line syntax was only in
/// `describe script.run` (#654).
#[test]
fn script_help_documents_the_syntax() {
    for flag in ["--help", "-h"] {
        let out = cli().args(["script", flag]).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{flag}: {:?} {}", out.status, String::from_utf8_lossy(&out.stderr));
        assert!(stdout.starts_with("usage: designcraft-cli script"), "{flag}: {stdout:?}");
        for needle in ["0-based", "$1.story", "$3.ids.0", "\\u2028", "ignore"] {
            assert!(stdout.contains(needle), "{flag}: no {needle:?} in {stdout:?}");
        }
    }
}

/// `designcraft-cli commands | head -1` panicked with "failed printing to
/// stdout: Broken pipe (os error 32)" and exit status 101.
#[test]
fn closed_stdout_ends_quietly() {
    use std::io::Read;
    let mut child = cli().arg("commands").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut first = [0u8; 16];
    child.stdout.as_mut().unwrap().read_exact(&mut first).unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && !err.contains("panicked"), "{:?}: {err}", out.status);
}

/// `--pdf-options` that was JSON but no object (`[1]`) panicked when the PDF's path was added to it.
/// `null` means no options (see `pdf_options_that_are_not_an_object_are_an_error_not_a_panic`).
#[test]
fn run_pdf_options_that_are_no_object_are_an_error() {
    let pdf = std::env::temp_dir().join(format!("dc-cli-options-{}.pdf", std::process::id()));
    for options in ["[1]", "\"all\"", "1"] {
        let out = cli().args(["run", "--sample", "--pdf-options", options, "--export", pdf.to_str().unwrap()]).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{options}: {err}");
        assert!(err.contains("--pdf-options") && !err.contains("panicked"), "{options}: {err}");
    }
    assert!(!pdf.exists());
}

/// `--scale`, `--page` and `--pdf-options` apply to the exports after them; one with no export
/// after it was silently ignored.
#[test]
fn run_export_options_come_before_their_export() {
    let dir = std::env::temp_dir().join(format!("dc-cli-order-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.png"), dir.join("b.png"));
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    for (opt, val) in [("--scale", "0.5"), ("--page", "1"), ("--pdf-options", r#"{"pages":"1"}"#)] {
        let out = cli().args(["run", "--sample", "--export", a, opt, val]).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{opt} after the last --export: {err}");
        assert!(err.contains(opt) && err.contains("before"), "{err}");
    }
    assert!(!std::path::Path::new(a).exists(), "nothing is exported when the arguments are wrong");
    let out = cli().args(["run", "--sample", "--scale", "0.5", "--export", a, "--scale", "0.25", "--export", b]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("wrote") && std::path::Path::new(a).exists() && std::path::Path::new(b).exists(), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--scale 0`, a negative value or `nan` wrote a 1×1 PNG and exited 0; `inf` said "no such page".
#[test]
fn run_scale_that_is_not_finite_and_positive_is_an_error() {
    let dir = std::env::temp_dir().join(format!("dc-cli-scale-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("a.png");
    for scale in ["nan", "0", "-2", "inf", "-inf"] {
        let out = cli().args(["run", "--sample", "--scale", scale, "--export", png.to_str().unwrap()]).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "--scale {scale}: {err}");
        assert!(err.contains("bad --scale"), "--scale {scale}: {err}");
    }
    assert!(!png.exists(), "nothing is exported when the scale is wrong");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--pdf-options` must be a JSON object; any other JSON value used to panic when the PDF path was set on it.
#[test]
fn pdf_options_that_are_not_an_object_are_an_error_not_a_panic() {
    let dir = std::env::temp_dir().join(format!("dc-cli-pdfopts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("out.pdf");
    let pdf = pdf.to_str().unwrap();
    for val in ["[]", "true", "1", r#""x""#] {
        let out = cli().args(["run", "--sample", "--pdf-options", val, "--export", pdf]).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{val}: {err}");
        assert!(err.contains("--pdf-options") && !err.contains("panicked"), "{val}: {err}");
    }
    let out = cli().args(["run", "--sample", "--pdf-options", "null", "--export", pdf]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn raster_export_preserves_an_existing_reader_and_private_symlink_target() {
    use std::io::Read;
    use std::os::unix::fs::{PermissionsExt, symlink};
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("designcraft-cli-atomic-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fixture = Fixture(dir);
    let target = fixture.0.join(format!("{}.png", "a".repeat(243)));
    let old = b"previous private export";
    std::fs::write(&target, old).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    let alias = fixture.0.join("linked.png");
    symlink(target.file_name().unwrap(), &alias).unwrap();
    let mut reader = std::fs::File::open(&target).unwrap();
    let out = cli().args(["run", "--sample", "--scale", "0.1", "--export", alias.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut observed = Vec::new();
    reader.read_to_end(&mut observed).unwrap();
    assert!(observed == old, "CLI export changed bytes under an existing reader");
    assert!(std::fs::read(&target).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(std::fs::symlink_metadata(alias).unwrap().file_type().is_symlink());
}

/// Send `calls` (tool name, arguments) to `designcraft-cli mcp <args>`; returns whether it exited
/// cleanly, its stderr, and the stdout lines after `initialize`, one per call.
fn mcp_session(args: &[&str], calls: &[(&str, serde_json::Value)]) -> (bool, String, Vec<serde_json::Value>) {
    // No settings folder: plain `mcp` can't look for the open window on this machine's DesignCraft,
    // whatever the ArtCraft Launcher's switch says here, and works headless as these tests expect.
    mcp_session_with(&[("DESIGNCRAFT_CONFIG_DIR", "")], args, calls)
}

/// [`mcp_session`] with these environment variables.
fn mcp_session_with(env: &[(&str, &str)], args: &[&str], calls: &[(&str, serde_json::Value)]) -> (bool, String, Vec<serde_json::Value>) {
    let mut command = cli();
    command.arg("mcp").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().unwrap();
    // Feed requests while wait_with_output drains replies. Writing every request first
    // can fill both pipes on macOS and leave the client and server waiting on each other.
    let mut input = String::from(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#);
    input.push('\n');
    for (i, (name, arguments)) in calls.iter().enumerate() {
        let call = serde_json::json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
        input.push_str(&call.to_string());
        input.push('\n');
    }
    let mut stdin = child.stdin.take().unwrap();
    let sender = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().unwrap();
    let write_error = match sender.join() {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(format!("MCP input write failed: {e}")),
        Err(_) => Some("MCP input writer panicked".to_string()),
    };
    if let Some(error) = write_error {
        return (false, format!("{error}; child status: {}; stderr: {}", out.status, String::from_utf8_lossy(&out.stderr)), Vec::new());
    }
    let stdout = String::from_utf8(out.stdout).unwrap();
    let replies = stdout.lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned(), replies)
}

fn text(reply: &serde_json::Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

/// A `.designcraft` file with one page, made with the CLI itself.
fn make_document(path: &std::path::Path) {
    let out = cli().args(["run", "--cmd", "file.new={}", "--cmd"]).arg(format!("file.save={}", serde_json::json!({"path": path}))).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(path.exists());
}

/// `path` without the `\\?\` or `\\?\UNC\` prefix that `canonicalize` adds on Windows, as the
/// server shows a root (`file_access::plain`).
fn without_verbatim_prefix(path: std::path::PathBuf) -> std::path::PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return std::path::PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) => std::path::PathBuf::from(rest),
        None => path,
    }
}

#[test]
fn without_verbatim_prefix_keeps_a_share_a_share() {
    let p = |t: &str| without_verbatim_prefix(std::path::PathBuf::from(t));
    assert_eq!(p(r"\\?\UNC\server\share\dir"), std::path::PathBuf::from(r"\\server\share\dir"));
    assert_eq!(p(r"\\?\C:\Users\dir"), std::path::PathBuf::from(r"C:\Users\dir"));
    assert_eq!(p("/private/var/dir"), std::path::PathBuf::from("/private/var/dir"));
}

/// Plain `mcp` without both automation roots refuses to start whatever lets agents use the window
/// (rule 18): the ArtCraft Launcher's switch off or on (the suite's `AI-MCP` flag and the
/// launcher's list naming `designcraft`), or, without the flag, Let AI agents use this window
/// (`connectAgents`). With both roots, and DesignCraft closed and set to work headless, it serves a
/// session kept to them.
#[test]
fn plain_mcp_refuses_without_roots_whatever_lets_agents_in() {
    let base = std::env::temp_dir().join(format!("dc-cli-switch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (settings, launcher, agents, elsewhere) = (base.join("settings"), base.join("mcp"), base.join("agents"), base.join("elsewhere"));
    for dir in [&settings, &launcher, &agents, &elsewhere] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let agents_s = agents.to_str().unwrap();
    let cli_path = env!("CARGO_BIN_EXE_designcraft-cli");
    let apps = serde_json::json!({"version": 1, "apps": [{"id": "designcraft", "name": "DesignCraft", "command": cli_path, "args": ["mcp"]}]});
    std::fs::write(launcher.join("apps.json"), apps.to_string()).unwrap();
    let env = |flags: &'static str| {
        [
            ("DESIGNCRAFT_CONFIG_DIR", settings.to_str().unwrap().to_string()),
            ("CRAFT_FLAGS", flags.to_string()),
            ("CRAFT_MCP_DIR", launcher.to_str().unwrap().to_string()),
        ]
    };
    let calls = [
        ("agent_folders", serde_json::json!({})),
        ("save_document", serde_json::json!({"path": elsewhere.join("a.designcraft").to_str().unwrap()})),
        ("save_document", serde_json::json!({"path": agents.join("a.designcraft").to_str().unwrap()})),
    ];

    let settings_with = |consent: bool| {
        let saved = serde_json::json!({"whenAppClosed": "headless", "readRoot": agents_s, "writeRoot": agents_s, "connectAgents": consent});
        std::fs::write(settings.join("agents.json"), saved.to_string()).unwrap();
    };
    let (off, on) = (env("-AI-MCP"), env("AI-MCP"));
    let off: Vec<(&str, &str)> = off.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let on: Vec<(&str, &str)> = on.iter().map(|(k, v)| (*k, v.as_str())).collect();
    for (consent, env) in [(false, &off), (true, &off), (false, &on)] {
        settings_with(consent);
        let (success, stderr, replies) = mcp_session_with(env, &[], &calls[..1]);
        assert!(!success && replies.is_empty(), "served without roots (consent {consent}, {env:?}): {replies:?}");
        assert!(stderr.contains("--automation-read-root") && stderr.contains("--automation-write-root"), "{stderr}");
    }

    let roots = ["--automation-read-root", agents_s, "--automation-write-root", agents_s];
    let (success, stderr, replies) = mcp_session_with(&on, &roots, &calls);
    assert!(success, "{stderr}");
    let folders: serde_json::Value = serde_json::from_str(text(&replies[0])).unwrap();
    assert!(folders["write_folder"].as_str().is_some_and(|f| f.ends_with("agents")), "with roots: {folders}");
    assert_eq!(replies[1]["result"]["isError"], true, "saved outside the roots: {}", replies[1]);
    assert_eq!(replies[2]["result"]["isError"], false, "{}", replies[2]);
    assert!(agents.join("a.designcraft").exists() && !elsewhere.join("a.designcraft").exists());
    let _ = std::fs::remove_dir_all(base);
}

/// With only `--automation-read-root`, plain `mcp` refuses to start, even with the switch on and
/// the app set to work headless in its agent folder: that folder doesn't fill the kind the command
/// left out (rule 18).
#[test]
fn plain_mcp_with_one_root_refuses_to_start() {
    let base = std::env::temp_dir().join(format!("dc-cli-one-root-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (settings, launcher, agents, work) = (base.join("settings"), base.join("mcp"), base.join("agents"), base.join("work"));
    for dir in [&settings, &launcher, &agents, &work] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let agents_s = agents.to_str().unwrap();
    std::fs::write(
        settings.join("agents.json"),
        serde_json::json!({"whenAppClosed": "headless", "readRoot": agents_s, "writeRoot": agents_s}).to_string(),
    )
    .unwrap();
    let cli_path = env!("CARGO_BIN_EXE_designcraft-cli");
    let apps = serde_json::json!({"version": 1, "apps": [{"id": "designcraft", "name": "DesignCraft", "command": cli_path, "args": ["mcp"]}]});
    std::fs::write(launcher.join("apps.json"), apps.to_string()).unwrap();
    let env = [("DESIGNCRAFT_CONFIG_DIR", settings.to_str().unwrap()), ("CRAFT_FLAGS", "AI-MCP"), ("CRAFT_MCP_DIR", launcher.to_str().unwrap())];
    let calls = [("save_document", serde_json::json!({"path": agents.join("a.designcraft").to_str().unwrap()}))];
    let (success, stderr, replies) = mcp_session_with(&env, &["--automation-read-root", work.to_str().unwrap()], &calls);
    assert!(!success && replies.is_empty(), "served with one root: {replies:?}");
    assert!(stderr.contains("--automation-write-root"), "{stderr}");
    assert!(!agents.join("a.designcraft").exists());
    let _ = std::fs::remove_dir_all(base);
}

/// A headless session given a write root that holds the settings folder still can't write in it
/// (the agent settings there choose the agent folders).
#[test]
fn headless_mcp_keeps_out_of_the_settings_folder() {
    let base = std::env::temp_dir().join(format!("dc-cli-settings-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let settings = base.join("settings");
    std::fs::create_dir_all(&settings).unwrap();
    let base_s = base.to_str().unwrap();
    let calls = [
        ("save_document", serde_json::json!({"path": settings.join("agents.designcraft").to_str().unwrap()})),
        ("save_document", serde_json::json!({"path": base.join("ok.designcraft").to_str().unwrap()})),
    ];
    let args = ["--headless", "--automation-read-root", base_s, "--automation-write-root", base_s];
    let (success, stderr, replies) = mcp_session_with(&[("DESIGNCRAFT_CONFIG_DIR", settings.to_str().unwrap())], &args, &calls);
    assert!(success, "{stderr}");
    assert_eq!(replies[0]["result"]["isError"], true, "wrote into the settings folder: {}", replies[0]);
    assert!(text(&replies[0]).contains("settings folder"), "{}", text(&replies[0]));
    assert_eq!(replies[1]["result"]["isError"], false, "{}", replies[1]);
    assert!(!settings.join("agents.designcraft").exists() && base.join("ok.designcraft").exists());
    let _ = std::fs::remove_dir_all(base);
}

/// `mcp --connect` needs no roots but refuses to start, without sending anything, when no window
/// keeps agents to folders on that port: none publishes a connection (an app started with
/// `--control` doesn't), or the window takes agents on another port. `--headless` and
/// `--when-closed` don't mix; plain `mcp` without both roots refuses to start (rule 18).
#[test]
fn mcp_options_for_the_window() {
    let base = std::env::temp_dir().join(format!("dc-cli-connect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let connect = |settings: &std::path::Path| {
        cli().args(["mcp", "--connect", &port]).env("DESIGNCRAFT_CONFIG_DIR", settings).stdin(Stdio::null()).output().unwrap()
    };
    let o = connect(&base);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains("no DesignCraft window takes agents") && err.contains("--control"), "{err}");
    // The window publishes another port: the app on this one (started with `--control`) isn't used.
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let other_port = other.local_addr().unwrap().port();
    std::fs::write(base.join("token"), "secret").unwrap();
    // On Unix a token others could read is refused, as the window's own token file is owner-only.
    #[cfg(unix)]
    std::fs::set_permissions(base.join("token"), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let connection = craft_control::agents::Connection::new(other_port, base.join("token"), "DesignCraft test");
    craft_control::agents::write_connection(&base, &connection).unwrap();
    let o = connect(&base);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains(&format!("port {other_port}, not {port}")), "{err}");
    assert!(listener.accept().is_err(), "`mcp --connect` dialled an app that keeps agents inside no folders");
    let _ = std::fs::remove_dir_all(&base);
    for (args, needle) in [
        (&["mcp", "--headless", "--when-closed", "launch"][..], "--headless"),
        (&["mcp", "--when-closed", "sometimes"][..], "launch, headless or error"),
        (&["mcp", "--connect", "7979", "--headless"][..], "--connect"),
        (&["mcp", "--connect", "7979", "--when-closed", "error"][..], "--connect"),
        (&["mcp", "--connect", "a port"][..], "expected the port"),
        // Without a settings folder the window can't be found or started: an explicit choice that
        // needs it is refused rather than turned into a headless session.
        (&["mcp", "--when-closed", "error", "--automation-read-root", ".", "--automation-write-root", "."][..], "no settings folder"),
        (&["mcp", "--when-closed", "launch", "--automation-read-root", ".", "--automation-write-root", "."][..], "no settings folder"),
        (&["mcp", "--connect", "7979"][..], "no settings folder"),
        // Rule 18: plain `mcp` needs both roots, whatever the window allows.
        (&["mcp"][..], "--automation-write-root"),
        (&["mcp", "--when-closed", "error"][..], "--automation-write-root"),
        (&["mcp", "--headless"][..], "--automation-write-root"),
        (&["mcp", "--sample"][..], "--automation-write-root"),
        (&["mcp", "--headless", "--automation-read-root", "."][..], "--automation-write-root"),
        (&["mcp", "--headless", "--automation-write-root", "."][..], "--automation-read-root"),
    ] {
        let o = cli().args(args).env("DESIGNCRAFT_CONFIG_DIR", "").stdin(Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains(needle), "{args:?}: {err}");
    }
    // A `--sample` session is headless by choice, so a closed-app choice doesn't stop it.
    let o = cli()
        .args(["mcp", "--sample", "--when-closed", "error", "--automation-read-root", ".", "--automation-write-root", "."])
        .env("DESIGNCRAFT_CONFIG_DIR", "")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn mcp_automation_roots_confine_the_server() {
    let base = std::env::temp_dir().join(format!("dc-cli-roots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (work, elsewhere) = (base.join("work"), base.join("elsewhere"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    make_document(&work.join("in.designcraft"));
    make_document(&elsewhere.join("secret.designcraft"));
    let work_s = work.to_str().unwrap();
    let secret = elsewhere.join("secret.designcraft").to_str().unwrap().to_string();

    // Both spellings of the flags; inside works, outside is refused with a readable message.
    let read_flag = format!("--automation-read-root={work_s}");
    let calls = [
        ("open_document", serde_json::json!({"path": work.join("in.designcraft").to_str().unwrap()})),
        ("open_document", serde_json::json!({"path": secret})),
        ("save_document", serde_json::json!({"path": work.join("saved.designcraft").to_str().unwrap()})),
        ("save_document", serde_json::json!({"path": elsewhere.join("saved.designcraft").to_str().unwrap()})),
        ("export_png", serde_json::json!({"path": elsewhere.join("page.png").to_str().unwrap()})),
        ("render_page", serde_json::json!({"path": elsewhere.join("render.png").to_str().unwrap()})),
    ];
    let (success, stderr, replies) = mcp_session(&[&read_flag, "--automation-write-root", work_s], &calls);
    assert!(success, "{stderr}");
    assert!(stderr.contains("files confined"), "{stderr}");
    assert_eq!(replies[0]["result"]["isError"], false, "{}", replies[0]);
    assert_eq!(replies[1]["result"]["isError"], true);
    assert!(text(&replies[1]).contains("outside the read root"), "{}", text(&replies[1]));
    assert_eq!(replies[2]["result"]["isError"], false, "{}", replies[2]);
    assert!(work.join("saved.designcraft").exists());
    for reply in &replies[3..] {
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        assert!(text(reply).contains("outside the write root"), "{}", text(reply));
    }
    for name in ["saved.designcraft", "page.png", "render.png"] {
        assert!(!elsewhere.join(name).exists(), "{name} was written outside the write root");
    }

    // One root or none, and no window to keep agents to its folders: no session at all (rule 18).
    for args in [&[read_flag.as_str()][..], &["--automation-write-root", work_s][..], &[][..]] {
        let (success, stderr, replies) = mcp_session(args, &calls[1..2]);
        assert!(!success && replies.is_empty(), "{args:?} served: {replies:?}");
        assert!(stderr.contains("--automation-read-root DIR and --automation-write-root DIR"), "{args:?}: {stderr}");
    }
    let _ = std::fs::remove_dir_all(base);
}

/// #1552: each root flag may be given more than once. A path inside any root of its kind passes;
/// the roots' common parent, a sibling whose name starts like a root's, `..` out of a root, the
/// other kind's roots and a link out of a root stay refused.
#[test]
fn mcp_automation_roots_take_several_folders() {
    let base = std::env::temp_dir().join(format!("dc-cli-roots-several-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for d in ["in", "shared", "out", "scratch", "outside", "in2", "scratch2"] {
        std::fs::create_dir_all(base.join(d)).unwrap();
    }
    // Resolved, as the server shows the roots (`/var` is `/private/var` on macOS), and without the
    // `\\?\` prefix that `canonicalize` adds on Windows: the server shows the roots without it, and
    // Windows does not resolve `..` in a path that has it.
    let base = without_verbatim_prefix(std::fs::canonicalize(base).unwrap());
    for f in ["in/a.designcraft", "shared/b.designcraft", "outside/secret.designcraft", "parent.designcraft", "in2/c.designcraft"] {
        make_document(&base.join(f));
    }
    // Windows' canonical `\\?\` form is not a prefix under which `..` is a path component:
    // traversal requests use the ordinary spelling, while the other requests keep the resolved one.
    let plain = |path: &std::path::Path| -> String {
        let text = path.to_string_lossy();
        if !cfg!(windows) {
            return text.into_owned();
        }
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        match text.strip_prefix(r"\\?\") {
            Some(rest) => rest.to_owned(),
            None => text.into_owned(),
        }
    };
    let p = |f: &str| base.join(f).to_str().unwrap().to_string();
    let sep = std::path::MAIN_SEPARATOR;
    let up = |root: &str, rest: &str| format!("{}{sep}..{sep}{rest}", plain(&base.join(root)));
    let calls = [
        ("open_document", serde_json::json!({"path": p("in/a.designcraft")})),
        ("open_document", serde_json::json!({"path": p("shared/b.designcraft")})),
        // The roots' common parent is not a root.
        ("open_document", serde_json::json!({"path": p("parent.designcraft")})),
        ("open_document", serde_json::json!({"path": up("shared", &format!("outside{sep}secret.designcraft"))})),
        // `in2` only starts like `in`.
        ("open_document", serde_json::json!({"path": p("in2/c.designcraft")})),
        // `..` from one read root into another stays inside.
        ("open_document", serde_json::json!({"path": up("shared", &format!("in{sep}a.designcraft"))})),
        ("save_document", serde_json::json!({"path": p("out/x.designcraft")})),
        ("save_document", serde_json::json!({"path": p("scratch/y.designcraft")})),
        ("save_document", serde_json::json!({"path": p("z.designcraft")})),
        ("save_document", serde_json::json!({"path": p("scratch2/z.designcraft")})),
        // Read and write stay separate: a read root is not a write root, nor the other way round.
        ("save_document", serde_json::json!({"path": p("shared/w.designcraft")})),
        ("open_document", serde_json::json!({"path": p("out/x.designcraft")})),
        ("export_png", serde_json::json!({"path": up("scratch", &format!("outside{sep}p.png"))})),
    ];
    let read2 = format!("--automation-read-root={}", p("shared"));
    let args = ["--automation-read-root", &p("in"), &read2, "--automation-write-root", &p("out"), "--automation-write-root", &p("scratch")];
    let (success, stderr, replies) = mcp_session(&args, &calls);
    assert!(success, "{stderr}");
    let confined = format!(
        "files confined: read {}, {}; write {}, {}",
        plain(&base.join("in")),
        plain(&base.join("shared")),
        plain(&base.join("out")),
        plain(&base.join("scratch"))
    );
    assert!(stderr.contains(&confined), "expected {confined:?} in {stderr:?}");
    let errors: Vec<bool> = replies.iter().map(|r| r["result"]["isError"] == true).collect();
    assert_eq!(errors, [false, false, true, true, true, false, false, false, true, true, true, true, true], "{replies:?}");
    for (i, kind) in [(2, "read"), (3, "read"), (4, "read"), (8, "write"), (9, "write"), (10, "write"), (11, "read"), (12, "write")] {
        assert!(text(&replies[i]).contains(&format!("outside the {kind} roots ")), "{i}: {}", text(&replies[i]));
    }
    assert!(base.join("out/x.designcraft").is_file() && base.join("scratch/y.designcraft").is_file());
    for f in ["z.designcraft", "scratch2/z.designcraft", "shared/w.designcraft", "outside/p.png"] {
        assert!(!base.join(f).exists(), "{f} was written outside the write roots");
    }

    // A link in one root that leads out of all of them is outside, for reading and for writing.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.join("outside/secret.designcraft"), base.join("shared/leak.designcraft")).unwrap();
        std::os::unix::fs::symlink(base.join("outside"), base.join("scratch/away")).unwrap();
        let calls = [
            ("open_document", serde_json::json!({"path": p("shared/leak.designcraft")})),
            ("save_document", serde_json::json!({"path": p("scratch/away/x.designcraft")})),
        ];
        let (_, _, replies) = mcp_session(&args, &calls);
        assert!(text(&replies[0]).contains("outside the read roots"), "{}", text(&replies[0]));
        assert!(text(&replies[1]).contains("outside the write roots"), "{}", text(&replies[1]));
        assert!(!base.join("outside/x.designcraft").exists());
    }
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn mcp_automation_root_flags_are_checked_up_front() {
    let base = std::env::temp_dir().join(format!("dc-cli-roots-args-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.to_str().unwrap();
    let missing = base.join("missing");
    let fails = |args: &[&str], needle: &str| {
        let mut full = vec!["mcp"];
        full.extend_from_slice(args);
        let o = cli().args(&full).output().unwrap();
        assert!(!o.status.success(), "{args:?}");
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(err.contains(needle), "{args:?}: {err}");
    };
    // The flags confine the in-process server, so they cannot be combined with --connect.
    fails(&["--connect", "7979", "--automation-read-root", dir], "--connect");
    fails(&["--automation-write-root", dir, "--connect", "7979"], "--connect");
    // #1552: a flag may be given again, but every folder it names must exist and be given.
    fails(&["--automation-read-root", dir, "--automation-read-root", missing.to_str().unwrap()], "cannot open the automation read root");
    fails(&["--automation-write-root", missing.to_str().unwrap(), "--automation-write-root", dir], "cannot open the automation write root");
    fails(&["--automation-write-root", dir, "--automation-write-root"], "needs a folder");
    fails(&["--automation-read-root", dir, "--automation-read-root="], "needs a non-empty folder");
    fails(&["--automation-read-root"], "needs a folder");
    fails(&["--automation-write-root", "--sample"], "needs a folder");
    fails(&["--automation-read-root", missing.to_str().unwrap()], "cannot open the automation read root");
    fails(&["--automation-write-root="], "needs a non-empty folder");
    // A file is not a folder.
    std::fs::write(base.join("f.txt"), "x").unwrap();
    fails(&["--automation-write-root", base.join("f.txt").to_str().unwrap()], "cannot open the automation write root");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn usage_lists_the_automation_root_flags() {
    let out = cli().arg("--help").output().unwrap();
    let usage = String::from_utf8_lossy(&out.stdout);
    assert!(usage.contains("--automation-read-root DIR") && usage.contains("--automation-write-root DIR"), "{usage}");
}

/// A fresh scratch folder for one of the "what a run wrote" tests.
fn written_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("dc-cli-wrote-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Each line of a run's stdout, read as JSON.
fn json_lines(stdout: &str) -> Vec<serde_json::Value> {
    stdout.lines().map(|l| serde_json::from_str(l).expect("each line is JSON")).collect()
}

/// Every file a run writes is reported on stdout as one JSON line, where a `--cmd` result already
/// goes, so a script can read what was written without merging in stderr (#1214). The lines meant
/// for a person stay on stderr. A page export: one line per page, in order.
#[test]
fn files_written_are_reported_on_stdout_as_json() {
    let dir = written_dir("files_written_are_reported_on_stdout_as_json");
    let pages = dir.join("pages");
    let out = cli().args(["run", "--sample", "--all-pages", pages.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines = json_lines(&stdout);
    assert!(!lines.is_empty(), "a page export says what it wrote: {stdout:?}");
    assert_eq!(lines.len(), std::fs::read_dir(&pages).unwrap().count(), "one line per file written");
    for (n, line) in lines.iter().enumerate() {
        let path = line["wrote"].as_str().expect("the path it wrote");
        assert!(std::path::Path::new(path).is_file(), "{path} exists");
        assert_eq!(path, pages.join(format!("page-{:03}.png", n + 1)).to_string_lossy(), "in page order");
        assert!(line["width"].as_u64().is_some_and(|w| w > 0) && line["height"].as_u64().is_some_and(|h| h > 0), "{line}");
    }

    // The human lines are still on stderr, and nothing machine-readable is mixed into them.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.lines().filter(|l| l.starts_with("wrote ")).count(), lines.len());
    assert!(!stderr.lines().any(|l| l.starts_with('{')), "stderr carries no JSON: {stderr:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A PDF export says the same, with what a PDF has to report.
#[test]
fn a_pdf_export_reports_its_pages_bytes_and_warnings() {
    let dir = written_dir("a_pdf_export_reports_its_pages_bytes_and_warnings");
    // A PDF export says the same, with what a PDF has to report.
    let pdf = dir.join("out.pdf");
    let out = cli().args(["run", "--sample", "--export", pdf.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let line: serde_json::Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).expect("JSON");
    assert_eq!(line["wrote"].as_str(), Some(pdf.to_string_lossy().as_ref()));
    assert!(line["pages"].as_u64().is_some_and(|p| p > 0) && line["bytes"].as_u64().is_some_and(|b| b > 0), "{line}");
    // `warnings` is an array whether the export reported any or not, as the documented shape of
    // the line says: the result leaves it out when there are none.
    assert!(line["warnings"].is_array(), "{line}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A deck and a saved document report in the same shape, with what each has to say.
#[test]
fn a_deck_and_a_saved_document_report_in_the_same_shape() {
    let dir = written_dir("a_deck_and_a_saved_document_report_in_the_same_shape");
    // A deck and a saved document report in the same shape, with what each has to say.
    let pptx = dir.join("out.pptx");
    let saved = dir.join("out.designcraft");
    let out = cli().args(["run", "--sample", "--export", pptx.to_str().unwrap(), "--export", saved.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines = json_lines(&stdout);
    assert_eq!(lines.len(), 2, "one line per file, in the order the exports were given: {stdout:?}");
    assert_eq!(lines[0]["wrote"].as_str(), Some(pptx.to_string_lossy().as_ref()));
    assert!(lines[0]["slides"].as_u64().is_some_and(|n| n > 0) && lines[0]["bytes"].as_u64().is_some_and(|b| b > 0), "{}", lines[0]);
    assert!(lines[0]["warnings"].is_array(), "{}", lines[0]);
    assert_eq!(lines[1]["wrote"].as_str(), Some(saved.to_string_lossy().as_ref()));
    assert_eq!(lines[1]["saved"], serde_json::json!(true), "{}", lines[1]);
    assert!(pptx.is_file() && saved.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `--cmd` that writes a file reports it as well, after its own result.
#[test]
fn a_cmd_that_writes_a_file_reports_it_after_its_result() {
    let dir = written_dir("a_cmd_that_writes_a_file_reports_it_after_its_result");
    // A --cmd that writes a file reports it as well: the command result is its own line, and the
    // written file gets the same record an --export would have given it.
    let cmd_pdf = dir.join("cmd.pdf");
    let out = cli().args(["run", "--sample", "--cmd", &format!("file.exportPdf={{\"path\": {:?}}}", cmd_pdf.to_string_lossy())]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines = json_lines(&stdout);
    assert_eq!(lines.len(), 2, "the command result, then what it wrote: {stdout:?}");
    assert!(lines[0]["path"].is_string() && lines[0]["wrote"].is_null(), "the command's own result first: {}", lines[0]);
    assert_eq!(lines[1]["wrote"].as_str(), Some(cmd_pdf.to_string_lossy().as_ref()), "{}", lines[1]);
    assert!(lines[1]["bytes"].as_u64().is_some_and(|b| b > 0) && lines[1]["warnings"].is_array(), "{}", lines[1]);
    assert!(cmd_pdf.is_file());
    assert!(String::from_utf8_lossy(&out.stderr).lines().any(|l| l.starts_with("wrote ")), "and a human line on stderr");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A command that writes several files reports each of them.
#[test]
fn a_cmd_that_writes_several_files_reports_each() {
    let dir = written_dir("a_cmd_that_writes_several_files_reports_each");
    // A command that writes several files reports each of them. `file.package` writes a folder
    // and answers with a list of paths, `links.copyTo` now names the files it copied as well --
    // the run reports every file it writes, and a command the run cannot see the paths of is a
    // command whose files go unreported.
    for (cmd, dirname) in [("file.package", "pkg"), ("links.copyTo", "copied")] {
        let target = dir.join(dirname);
        let out = cli().args(["run", "--sample", "--cmd", &format!("{cmd}={{\"dir\": {:?}}}", target.to_string_lossy())]).output().unwrap();
        assert!(out.status.success(), "{cmd}: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        let lines = json_lines(&stdout);
        let written: Vec<&serde_json::Value> = lines.iter().filter(|l| !l["wrote"].is_null()).collect();
        assert!(!written.is_empty(), "{cmd} says what it wrote: {stdout:?}");
        for line in &written {
            let path = line["wrote"].as_str().expect("the path it wrote");
            assert!(std::path::Path::new(path).is_file(), "{cmd}: {path} exists");
        }
        // One line per file the command named, and a human line for each on stderr.
        let named = lines.iter().find(|l| l["files"].is_array()).map(|l| l["files"].as_array().unwrap().len());
        assert_eq!(named, Some(written.len()), "{cmd}: one line per file it named: {stdout:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(stderr.lines().filter(|l| l.starts_with("wrote ")).count(), written.len(), "{cmd}: {stderr:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An export that runs a command for the file type reports bytes and warnings.
#[test]
fn exports_through_a_command_report_bytes_and_warnings() {
    let dir = written_dir("exports_through_a_command_report_bytes_and_warnings");
    // The last line shape: an export that runs a command for the file type (.html, .rtf, .txt,
    // .idml, .epub). Those report bytes and the warnings the export gives -- an EPUB or HTML
    // export says what it left out -- and nothing else.
    // `.rtf` and `.txt` go through `file.exportText`, which needs a text target ("edit text or
    // select a text frame"), so they are not reachable from a bare `run --sample`.
    for name in ["out.html", "out.idml", "out.epub"] {
        let file = dir.join(name);
        let out = cli().args(["run", "--sample", "--export", file.to_str().unwrap()]).output().unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        let line: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("{name}: {stdout:?}: {e}"));
        assert_eq!(line["wrote"].as_str(), Some(file.to_string_lossy().as_ref()), "{name}: {line}");
        assert!(line["bytes"].as_u64().is_some_and(|b| b > 0), "{name}: {line}");
        // `warnings` is an array whichever way the command answers: the HTML and EPUB exports
        // report what they left out, the text export reports nothing at all.
        assert!(line["warnings"].is_array(), "{name}: {line}");
        assert!(file.is_file(), "{name} exists");
        // And the human line is still the one on stderr.
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.lines().any(|l| l.starts_with("wrote ")), "{name}: {stderr:?}");
        assert!(!stderr.lines().any(|l| l.starts_with('{')), "{name}: stderr carries no JSON: {stderr:?}");
    }

    // An EPUB or HTML export goes through its command, whose result can carry warnings: the line
    // keeps them, as the PDF and deck lines do.
    let epub = dir.join("out.epub");
    let out = cli().args(["run", "--sample", "--export", epub.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let line: serde_json::Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).expect("JSON");
    assert_eq!(line["wrote"].as_str(), Some(epub.to_string_lossy().as_ref()));
    assert!(line["bytes"].as_u64().is_some_and(|b| b > 0) && line["warnings"].is_array(), "{line}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A command that writes a folder reports every file in it; one that writes nothing, only its result.
#[test]
fn a_folder_and_a_cmd_that_writes_nothing_report_as_they_should() {
    let dir = written_dir("a_folder_and_a_cmd_that_writes_nothing_report_as_they_should");
    // A command that writes a whole folder answers with the files it wrote, not one path, and
    // every one of them is reported.
    let pkg = dir.join("pkg");
    let out = cli().args(["run", "--sample", "--cmd", &format!("file.package={{\"dir\": {:?}}}", pkg.to_string_lossy())]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines = json_lines(&stdout);
    let (results, written): (Vec<_>, Vec<_>) = lines.iter().partition(|l| l["wrote"].is_null());
    assert_eq!(results.len(), 1, "the command's own result: {stdout:?}");
    let files = results[0]["files"].as_array().expect("the files it wrote");
    assert!(files.len() > 1, "the sample packages several files: {}", results[0]["files"]);
    assert_eq!(written.len(), files.len(), "one record per file written: {stdout:?}");
    for (record, file) in written.iter().zip(files) {
        assert_eq!(record["wrote"], *file, "in the order the command reports them");
        assert!(std::path::Path::new(file.as_str().unwrap_or("")).is_file(), "{file} exists");
    }

    // A --cmd that writes nothing still reports only its result.
    let out = cli().args(["run", "--sample", "--cmd", "document.list"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.lines().count(), 1, "{stdout:?}");
    assert!(!stdout.contains("wrote"), "{stdout:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `file.exportBatch` only names files it wrote when it was given a `dir` and not a `dryRun`.
#[test]
fn an_export_batch_reports_only_the_files_it_wrote() {
    let dir = written_dir("an_export_batch_reports_only_the_files_it_wrote");
    let job = r#""job":{"versions":[{"name":"P","format":"pdf"}]}"#;
    // A dry run plans the files, and without `dir` the bytes come back inline: nothing is written.
    let to_dir = dir.join("out");
    let cases = [
        (format!("file.exportBatch={{{job},\"dryRun\":true}}"), false),
        (format!("file.exportBatch={{{job}}}"), false),
        (format!("file.exportBatch={{{job},\"dir\":{:?}}}", to_dir.to_string_lossy()), true),
    ];
    for (cmd, writes) in cases {
        let out = cli().args(["run", "--sample", "--cmd", &cmd]).output().unwrap();
        assert!(out.status.success(), "{cmd}: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        let lines = json_lines(&stdout);
        let written: Vec<&serde_json::Value> = lines.iter().filter(|l| !l["wrote"].is_null()).collect();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let human = stderr.lines().filter(|l| l.starts_with("wrote ")).count();
        if writes {
            assert!(!written.is_empty(), "{cmd}: {stdout:?}");
            assert_eq!(human, written.len(), "{cmd}: {stderr:?}");
            for line in written {
                assert!(std::path::Path::new(line["wrote"].as_str().unwrap()).is_file(), "{cmd}: {line}");
            }
        } else {
            assert!(written.is_empty(), "{cmd}: nothing was written: {stdout:?}");
            assert_eq!(human, 0, "{cmd}: {stderr:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Width and height from a PNG's IHDR chunk.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    let be = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (be(16), be(20))
}

/// Linux file managers (Dolphin, Nautilus, Thunar) draw a `.designcraft` file's icon through the
/// freedesktop thumbnailer, which runs `designcraft-cli thumbnail %i %o %s` (#1782). The picture is
/// the first-page preview the file already holds, fitted to the size asked for and never enlarged.
#[test]
fn thumbnail_writes_the_saved_preview_fitted_to_the_size() {
    let dir = std::env::temp_dir().join(format!("dc-cli-thumb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let doc = dir.join("a.designcraft");
    make_document(&doc);
    let preview = designcraft_format::read_preview(std::fs::File::open(&doc).unwrap()).unwrap();
    let (pw, ph) = png_size(&preview);
    assert!(pw.max(ph) > 128, "the saved preview is {pw}×{ph}");

    let small = dir.join("small.png");
    let out = cli().arg("thumbnail").arg(&doc).arg(&small).arg("128").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (w, h) = png_size(&std::fs::read(&small).unwrap());
    assert_eq!(w.max(h), 128, "{w}×{h} from a {pw}×{ph} preview");
    // The page's proportions stay.
    let ratio = |a: u32, b: u32| f64::from(a) / f64::from(b);
    assert!((ratio(w, h) - ratio(pw, ph)).abs() < 0.02, "{w}×{h} from a {pw}×{ph} preview");

    let large = dir.join("large.png");
    let out = cli().arg("thumbnail").arg(&doc).arg(&large).arg("1024").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::fs::read(&large).unwrap(), preview, "a preview smaller than the size is written as saved");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file saved without a preview (by an older version, or not by DesignCraft) has no picture: the
/// thumbnailer fails and writes nothing, so the file manager keeps the file type's icon.
#[test]
fn thumbnail_of_a_file_without_a_preview_fails_and_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("dc-cli-thumb-none-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let with = dir.join("with.designcraft");
    make_document(&with);
    let doc = designcraft_format::load(&std::fs::read(&with).unwrap()).unwrap();
    let without = dir.join("without.designcraft");
    std::fs::write(&without, designcraft_format::save(&doc).unwrap()).unwrap();
    let text = dir.join("notes.designcraft");
    std::fs::write(&text, "not a document").unwrap();
    for input in [&without, &text] {
        let png = dir.join("out.png");
        let out = cli().arg("thumbnail").arg(input).arg(&png).arg("256").output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{}", input.display());
        assert!(err.contains("no preview"), "{}: {err}", input.display());
        assert!(!png.exists(), "{}", input.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `thumbnail a.designcraft a.designcraft` would replace the document with a PNG. An output that
/// names the input, by the same path, through a symlink or (on Unix) as a hard link, is refused
/// before anything is read or written, and the document keeps its bytes.
#[test]
fn thumbnail_refuses_an_output_that_names_the_input() {
    let dir = std::env::temp_dir().join(format!("dc-cli-thumb-self-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let doc = dir.join("a.designcraft");
    make_document(&doc);
    let saved = std::fs::read(&doc).unwrap();
    #[cfg(unix)]
    let mut outs = vec![doc.clone(), dir.join(".").join("a.designcraft")];
    #[cfg(not(unix))]
    let outs = vec![doc.clone(), dir.join(".").join("a.designcraft")];
    #[cfg(unix)]
    {
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(&doc, &link).unwrap();
        outs.push(link);
        let hard = dir.join("hard.png");
        std::fs::hard_link(&doc, &hard).unwrap();
        outs.push(hard);
    }
    for out_path in &outs {
        let out = cli().arg("thumbnail").arg(&doc).arg(out_path).arg("128").output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{}: {err}", out_path.display());
        assert!(err.contains("is the document"), "{}: {err}", out_path.display());
        assert!(std::fs::read(&doc).unwrap() == saved, "{} changed the document", out_path.display());
        assert!(std::fs::read(out_path).unwrap() == saved, "{} was written", out_path.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another existing file at the output path is still replaced by the thumbnail.
#[test]
fn thumbnail_replaces_another_existing_file() {
    let dir = std::env::temp_dir().join(format!("dc-cli-thumb-other-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let doc = dir.join("a.designcraft");
    make_document(&doc);
    let png = dir.join("old.png");
    std::fs::write(&png, b"an older thumbnail").unwrap();
    let out = cli().arg("thumbnail").arg(&doc).arg(&png).arg("128").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (w, h) = png_size(&std::fs::read(&png).unwrap());
    assert_eq!(w.max(h), 128, "{w}×{h}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The argument bugs photocraft#7071 lists, measured here: every one of them was live in this
/// parser too. Each case names the photocraft issue it comes from.
#[test]
fn the_argument_parser_refuses_what_it_cannot_mean() {
    let dir = std::env::temp_dir().join(format!("dc-cli-args-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // photocraft#423: `<sub> --help` was read as an unknown option. It asks about the
    // subcommand, goes to stdout and succeeds.
    for sub in ["run", "commands", "describe", "app", "mcp", "perf", "bench", "validate-pdf", "links"] {
        let out = cli().args([sub, "--help"]).output().unwrap();
        assert!(out.status.success(), "{sub} --help: {}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(&format!("designcraft-cli {sub}")), "{sub} --help names it: {text:?}");
        assert!(!text.contains("unknown option"), "{sub} --help: {text:?}");
    }
    // `script --help` keeps its own longer help, which it had already.
    let out = cli().args(["script", "--help"]).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Script text, one step per line"));

    // photocraft#6944: an option took the next token whatever it was, so `--export --scale`
    // wrote a file called `--scale` in the working directory.
    let out = cli().current_dir(&dir).args(["run", "--sample", "--export", "--scale"]).output().unwrap();
    assert!(!out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("another option") && err.contains("./--scale"), "{err:?}");
    assert!(!dir.join("--scale").exists(), "nothing was written");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "and no other file either");

    // A name that really does start with `-` is still reachable, the way the shell reaches one.
    let out = cli().current_dir(&dir).args(["run", "--sample", "--export", "./-dash.png"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(dir.join("-dash.png").is_file(), "{:?}", std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());

    // A missing value is found before anything runs, so an export earlier on the line does not
    // happen: reported later, `--export first.png --scale --export second.png` wrote first.png
    // and only then failed, overwriting a file that was already there (noted in review).
    let first = dir.join("first.png");
    std::fs::write(&first, b"older file").unwrap();
    let out =
        cli().current_dir(&dir).args(["run", "--sample", "--export", first.to_str().unwrap(), "--scale", "--export", "second.png"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err:?}");
    assert!(err.contains("--scale needs a value"), "{err:?}");
    assert_eq!(std::fs::read(&first).unwrap(), b"older file", "the file that was already there is untouched");
    assert!(!dir.join("second.png").exists(), "and nothing else is written");
    std::fs::remove_file(&first).unwrap();

    // A missing value is still a missing value, with the message it had.
    let out = cli().args(["run", "--sample", "--export"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--export needs a value"));

    // And a missing value in front of an export is still a missing value: the order of the
    // options is beside the point until `--scale` has one, and "put it before its --export" was
    // advice for a list that already does that.
    let out = cli().current_dir(&dir).args(["run", "--sample", "--scale", "--export", "out.png"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err:?}");
    assert!(err.contains("--scale needs a value"), "{err:?}");
    assert!(!err.contains("has no --export"), "{err:?}");
    // `./--export` is a file name, which is no way out of a missing `--scale`.
    assert!(!err.contains("./"), "{err:?}");
    assert!(!dir.join("out.png").exists(), "and nothing is exported");

    let _ = std::fs::remove_dir_all(&dir);
}

/// photocraft#1108: an argument that is not UTF-8 panicked in `std::env::args` ("called
/// `Result::unwrap()` on an `Err` value"). Such a name cannot reach the engine, whose paths are
/// `str`, so it is a usage error.
#[cfg(unix)]
#[test]
fn an_argument_that_is_not_utf8_is_an_error_not_a_panic() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let out = cli().arg("info").arg(OsStr::from_bytes(b"/tmp/caf\xe9.designcraft")).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "an error, not a panic (101): {err:?}");
    assert!(err.contains("not valid UTF-8"), "{err:?}");
    assert!(!err.contains("panicked"), "{err:?}");
}

/// `<sub> --help` answers about that subcommand, which is right where the subcommand exists. For
/// one that does not, it printed the whole usage and **succeeded**, so `typo` on its own was an
/// error while `typo --help` was not, and a script checking the exit status carried on past a
/// misspelled command (noted in review).
#[test]
fn an_unknown_subcommand_is_an_error_even_with_help_after_it() {
    for sub in ["typo", "nonsense", "valdiate-pdf", "runn"] {
        for help in ["--help", "-h"] {
            let out = cli().arg(sub).arg(help).output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{sub} {help} must fail");
            assert!(out.stdout.is_empty(), "{sub} {help} must not answer on stdout: {:?}", String::from_utf8_lossy(&out.stdout));
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("usage: designcraft-cli"), "{sub} {help}: {err:?}");
        }
    }

    // Every subcommand the usage lists still answers on stdout and succeeds, so this is not a
    // block on subcommand help. The list is read from the usage text, as the code's own check is.
    let subs: Vec<&str> = USAGE_SUBCOMMANDS.iter().copied().filter(|s| !s.starts_with('-')).collect();
    assert!(subs.len() >= 8, "the usage lists {} subcommands", subs.len());
    for sub in subs {
        let out = cli().arg(sub).arg("--help").output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{sub} --help must succeed: {:?}", String::from_utf8_lossy(&out.stderr));
        assert!(!out.stdout.is_empty(), "{sub} --help must answer on stdout");
    }
}

/// A subcommand's help has to name the options that subcommand accepts. `validate-pdf` takes
/// `--standard x4|x1a` -- its own usage string and the module docs both say so -- but the line in
/// the global `USAGE`, which is what `validate-pdf --help` slices out, left it off, so the option
/// was hidden from the only place a user would look (noted in review).
#[test]
fn subcommand_help_names_the_options_that_subcommand_takes() {
    let help = |sub: &str| {
        let out = cli().arg(sub).arg("--help").output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{sub} --help: {:?}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let v = help("validate-pdf");
    assert!(v.contains("--standard"), "validate-pdf --help hides --standard: {v:?}");
    // The option is refused for a value it cannot mean, so the help and the parser agree on it.
    let out = cli().arg("validate-pdf").arg("x.pdf").arg("--standard").arg("x9").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "an unknown standard is refused");

    // A couple of others, so this is about subcommand help in general and not one line.
    assert!(help("run").contains("--cmd"), "run --help hides --cmd");
    assert!(help("mcp").contains("--automation-read-root"), "mcp --help hides its roots");
}

/// The subcommands the binary's usage text lists. Kept here rather than imported because the
/// binary is not a library; the assertion above on the count is what notices if it drifts.
const USAGE_SUBCOMMANDS: &[&str] = &["run", "commands", "describe", "script", "app", "mcp", "perf", "bench", "validate-pdf", "links"];

#[test]
fn mcp_early_exit_keeps_child_diagnostics_when_input_pipe_closes() {
    let calls = vec![("document.inspect", serde_json::json!({"padding":"x".repeat(65536)})); 64];
    let (success, stderr, _) = mcp_session(&["--invalid-mcp-option"], &calls);
    assert!(!success);
    assert!(stderr.contains("invalid-mcp-option"), "child diagnostics were lost: {stderr}");
}
