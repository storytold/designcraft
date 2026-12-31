//! What each subcommand does once its arguments are parsed.

use std::path::{Path, PathBuf};

use designcraft_engine::Session;
use serde_json::{Value, json};

use crate::args::{AppArgs, Command, CommandsArgs, DescribeArgs, Export, McpArgs, PdfStandard, RunArgs, RunStep, ScriptArgs, Setup};
use crate::args::{ThumbnailArgs, ValidatePdfArgs};
use crate::error::{CliError, unicode};
use crate::{Io, errln, outln, perf};

/// Run one subcommand.
pub(crate) fn dispatch(command: Command, io: &mut Io) -> Result<(), CliError> {
    match command {
        Command::Run(a) => run(&a, io),
        Command::Commands(a) => commands(&a, io),
        Command::Describe(a) => describe(&a, io),
        Command::Script(a) => script(&a, io),
        Command::App(a) => app(&a, io),
        Command::Mcp(a) => mcp(&a, io),
        Command::Perf(a) => perf::perf(&a, io),
        Command::Bench(a) => perf::bench(&a, io),
        Command::ValidatePdf(a) => validate_pdf(&a, io),
        Command::Thumbnail(a) => thumbnail(&a),
        Command::Links => {
            use designcraft_engine::links::{APP_PAGE, DISCORD, GITHUB, ISSUES, WEBSITE};
            outln!(io, "Discord   {DISCORD}\nWebsite   {WEBSITE}\nApp page  {APP_PAGE}\nGitHub    {GITHUB}\nIssues    {ISSUES}");
            Ok(())
        }
    }
}

fn commands(a: &CommandsArgs, io: &mut Io) -> Result<(), CliError> {
    let s = Session::new();
    let filter = a.filter.as_ref().map(|f| f.to_lowercase());
    let list: Vec<Value> = serde_json::to_value(s.commands())
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|c| filter.as_ref().is_none_or(|f| c.to_string().to_lowercase().contains(f.as_str())))
        .collect();
    outln!(io, "{}", serde_json::to_string_pretty(&list).unwrap_or_default());
    Ok(())
}

fn validate_pdf(a: &ValidatePdfArgs, io: &mut Io) -> Result<(), CliError> {
    let bytes = std::fs::read(&a.file).map_err(|source| CliError::File { path: a.file.clone(), source })?;
    // Without --standard the file must declare a standard this checks: one it doesn't is not guessed at. Such a file
    // gets a report that says why, and fails, as an invalid one does.
    let standard: Result<designcraft_pdf::Standard, String> = match a.standard {
        Some(PdfStandard::X4) => Ok(designcraft_pdf::Standard::PdfX4),
        Some(PdfStandard::X1a) => Ok(designcraft_pdf::Standard::PdfX1a),
        None => match designcraft_pdf::pdfx_version(&bytes) {
            Ok(Some(version)) if version == "PDF/X-1:2003" => Ok(designcraft_pdf::Standard::PdfX1a),
            Ok(Some(version)) if version == "PDF/X-4" => Ok(designcraft_pdf::Standard::PdfX4),
            Ok(Some(version)) => Err(format!("unsupported PDF/X declaration: {version:?}")),
            Ok(None) => Err("no PDF/X standard declared; use --standard x4 or x1a to select a check".into()),
            Err(error) => Err(error.into()),
        },
    };
    let (name, issues) = match standard {
        Ok(designcraft_pdf::Standard::PdfX1a) => (Some("PDF/X-1a:2003"), designcraft_pdf::check_pdfx1a(&bytes)),
        Ok(_) => (Some("PDF/X-4"), designcraft_pdf::check_pdfx4(&bytes)),
        Err(issue) => (None, vec![issue]),
    };
    let (warnings, issues): (Vec<String>, Vec<String>) = issues.into_iter().partition(|i| i.starts_with("warning: "));
    let warnings: Vec<&str> = warnings.iter().map(|w| w.trim_start_matches("warning: ")).collect();
    let valid = issues.is_empty();
    let reason = issues.join("; ");
    let report = json!({"path": unicode(&a.file)?, "standard": name, "valid": valid, "issues": issues, "warnings": warnings});
    outln!(io, "{}", serde_json::to_string_pretty(&report).map_err(CliError::engine)?);
    if valid {
        Ok(())
    } else if let Some(name) = name {
        Err(CliError::Invalid { path: a.file.clone(), standard: name })
    } else {
        Err(CliError::Engine(format!("{}: {reason}", a.file.display())))
    }
}

/// `thumbnail FILE OUT [SIZE]`: the first-page preview saved in a `.designcraft` file, as a PNG
/// whose longer side is at most SIZE pixels (never enlarged). It is the freedesktop thumbnailer
/// (`packaging/linux/ai.storyteller.designcraft.thumbnailer`), so it only reads the preview: a file
/// without one fails, and the file manager keeps the file type's icon.
fn thumbnail(a: &ThumbnailArgs) -> Result<(), CliError> {
    let ThumbnailArgs { input, out, size } = a;
    if names_the_same_file(input, out) {
        return Err(CliError::WouldReplace { out: out.clone(), input: input.clone() });
    }
    let file = std::fs::File::open(input).map_err(|source| CliError::File { path: input.clone(), source })?;
    let preview = designcraft_format::read_preview(std::io::BufReader::new(file)).ok_or_else(|| CliError::NoPreview(input.clone()))?;
    let png = fit_png(preview, *size).map_err(|why| CliError::Preview { path: input.clone(), why })?;
    designcraft_engine::atomic::write_atomic(out, &png).map_err(|source| CliError::File { path: out.clone(), source })
}

/// Whether `out` is the file `input` names: the same path, a symlink to it or, on Unix, a hard
/// link (the same device and inode). An `out` that doesn't exist yet can't be the input.
fn names_the_same_file(input: &std::path::Path, out: &std::path::Path) -> bool {
    let (Ok(a), Ok(b)) = (std::fs::canonicalize(input), std::fs::canonicalize(out)) else { return false };
    if a == b {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (std::fs::metadata(&a), std::fs::metadata(&b)) {
            return (a.dev(), a.ino()) == (b.dev(), b.ino());
        }
    }
    false
}

/// `png` with its longer side brought down to `size`. A picture already that small is returned
/// as it is; it is decoded anyway, so a broken one is an error rather than an unreadable thumbnail.
fn fit_png(png: Vec<u8>, size: Option<u32>) -> Result<Vec<u8>, String> {
    // The preview comes from the file: it may claim any size.
    let info = craft_image_codecs::inspect_raster(&png).map_err(|e| e.to_string())?.ok_or("invalid PNG preview")?;
    if info.width > 4096 || info.height > 4096 {
        return Err("preview is larger than 4096 pixels".into());
    }
    let decoded = craft_image_codecs::decode(&png).map_err(|e| e.to_string())?;
    let Some(size) = size.filter(|s| decoded.width().max(decoded.height()) > *s) else { return Ok(png) };
    let rgba = image::RgbaImage::from_raw(decoded.width(), decoded.height(), decoded.to_rgba8()).ok_or("invalid PNG pixel data")?;
    let resized = image::DynamicImage::ImageRgba8(rgba).resize(size, size, image::imageops::FilterType::Triangle).to_rgba8();
    let encoded = craft_image_codecs::Image::from_u8(resized.width(), resized.height(), craft_image_codecs::ChannelLayout::Rgba, resized.into_raw())
        .map_err(|e| e.to_string())?;
    craft_image_codecs::encode(&encoded, craft_image_codecs::Format::Png, &Default::default()).map_err(|e| e.to_string())
}

/// Why `mcp` refused to start, and what to give it (AGENTS.md rule 18).
const NEEDS_ROOTS: &str = "Give both --automation-read-root DIR and --automation-write-root DIR (docs/mcp.md)";

/// `mcp`: the MCP server on stdio. It refuses to start without both automation roots (AGENTS.md
/// rule 18), whatever the window's agent settings are. With them, it works in the open DesignCraft
/// window while agents may use it (Preferences › AI Agents › Let AI agents use this window; with the
/// suite's `AI-MCP` flag, the ArtCraft Launcher's switch; with DesignCraft closed, its closed-app
/// choice) and the window's agent folders lie inside the roots (`designcraft_mcp::agents::Live`),
/// and headless inside the roots otherwise; `--headless` (or `--sample`, a headless document) is
/// always headless. `--connect PORT` works in the window that takes agents on that port, inside its
/// agent folders, and needs no roots of its own; it refuses to start when no window keeps agents
/// to folders there (`designcraft_mcp::agents::connect_window`). JSON-RPC on stdin/stdout; logs on
/// stderr.
fn mcp(a: &McpArgs, io: &mut Io) -> Result<(), CliError> {
    use designcraft_engine::file_access::{self, AutomationRoots};
    use designcraft_mcp::agents;
    use designcraft_mcp::{Backend, Headless};
    let read: Vec<&Path> = a.read_roots.iter().map(PathBuf::as_path).collect();
    let write: Vec<&Path> = a.write_roots.iter().map(PathBuf::as_path).collect();
    let both_roots = !a.read_roots.is_empty() && !a.write_roots.is_empty();
    let roots = AutomationRoots::new(&read, &write).map_err(CliError::Engine)?;
    if let Some(roots) = &roots {
        // Every thread of this process, not only the server's: nothing reaches past the roots.
        file_access::confine_process(roots.clone());
        errln!(io, "designcraft-cli: files confined: {}", roots.describe());
    }
    // `--connect` works inside the folders the window keeps agents to, which it enforces itself.
    if let Some(port) = &a.connect {
        let port: u16 = port.parse().map_err(|_| {
            CliError::Engine(format!("--connect {port}: expected the port DesignCraft serves agents on (Preferences › AI Agents › Control Port)"))
        })?;
        let dir = designcraft_engine::profile::settings_dir().ok_or_else(|| {
            CliError::Engine(format!(
                "DesignCraft has no settings folder here, so the window that takes agents on port {port} and its agent folders can't be found"
            ))
        })?;
        let default = craft_control::agents::default_folder(agents::APP_NAME);
        let remote = agents::connect_window(&dir, port, roots.as_deref(), default.as_deref()).map_err(CliError::Engine)?;
        return serve_mcp(Box::new(remote), io);
    }
    // Rule 18: plain `mcp` keeps to the roots it is given, whatever the window's agent settings are.
    if !both_roots {
        return Err(CliError::Engine(if a.headless || a.sample {
            format!("a headless session needs folders to keep to. {NEEDS_ROOTS}")
        } else {
            format!("`mcp` needs folders to keep to. {NEEDS_ROOTS}, or --connect PORT for the window that takes agents on that port")
        }));
    }
    // `mcp` finds the window through the settings folder; a `--sample` document is headless. The
    // open window's file commands run in its own process, inside its agent folders, where the
    // command's roots can't reach: with roots, the window is used only while those folders lie
    // inside them, and the session is headless inside them otherwise.
    let settings = if a.headless || a.sample { None } else { designcraft_engine::profile::settings_dir() };
    let backend: Box<dyn Backend> = match settings {
        Some(dir) => {
            let mut cfg = agents::LiveConfig::new(dir, Box::new(|| Ok(Headless::with_document())));
            cfg.when_closed = a.when_closed;
            // Writes stay out of the settings folder (the agent settings, the token), even when a
            // write root holds it.
            cfg.roots = roots.map(|roots| agents::guarded(roots, Some(&cfg.config_dir))).transpose().map_err(CliError::Engine)?;
            cfg.launch = std::env::current_exe().ok().and_then(|cli| craft_control::agents::launcher(&cli, agents::APP_EXE));
            Box::new(agents::live(cfg))
        }
        None => {
            // A `--sample` session is headless by choice: the closed-app choice has nothing to decide.
            if let Some(choice) = a.when_closed.filter(|c| !a.sample && *c != craft_control::agents::WhenAppClosed::Headless) {
                return Err(CliError::Engine(format!(
                    "--when-closed {}: DesignCraft has no settings folder here, so the open window can't be found or started; use --headless",
                    choice.name()
                )));
            }
            if !(a.headless || a.sample) {
                errln!(io, "designcraft-cli: DesignCraft has no settings folder here, so the open window can't be found; working headless");
            }
            let mut h = Headless::with_document();
            // `--sample` is the operator's own choice, made before the roots come into force.
            if a.sample {
                file_access::unconfined(|| h.session.execute("file.newSample", &json!({}))).map_err(CliError::engine)?;
            }
            // Writes stay out of the settings folder (the agent settings, the token), even when a
            // write root holds it.
            let roots = roots
                .map(|roots| agents::guarded(roots, designcraft_engine::profile::settings_dir().as_deref()))
                .transpose()
                .map_err(CliError::Engine)?;
            Box::new(h.with_automation_roots(roots))
        }
    };
    serve_mcp(backend, io)
}

/// Serves MCP on stdio with `backend`. Nothing but JSON-RPC goes to stdout.
fn serve_mcp(backend: Box<dyn designcraft_mcp::Backend>, io: &mut Io) -> Result<(), CliError> {
    errln!(io, "designcraft-cli: MCP server on stdio ({})", backend.describe());
    let stdin = std::io::stdin();
    designcraft_mcp::Server::new(backend).serve(stdin.lock(), &mut *io.out).map_err(CliError::engine)
}

/// The running app at PORT or HOST:PORT.
fn connect(port: &str) -> Result<designcraft_mcp::Remote, CliError> {
    let addr = designcraft_mcp::control_addr(port);
    designcraft_mcp::Remote::connect(&addr).map_err(|message| CliError::Connect { addr, port: port.to_owned(), message: message.to_string() })
}

fn run(a: &RunArgs, io: &mut Io) -> Result<(), CliError> {
    let mut s = Session::new();
    let mut page = None;
    let mut scale = 1.0f64;
    let mut opened = false;
    // Documents opened with `--in` or with `--cmd file.open` / `file.openIdml`: an image is never written over one of them.
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut pdf_opts = json!({});
    // Earlier --cmd results, for `$N.path` references.
    let mut results: Vec<Value> = Vec::new();
    for step in &a.steps {
        match step {
            RunStep::Open(p) => {
                s.execute("file.open", &json!({"path": unicode(p)?})).map_err(CliError::engine)?;
                inputs.push(p.clone());
                opened = true;
            }
            RunStep::Sample => {
                s.execute("file.newSample", &json!({})).map_err(CliError::engine)?;
                opened = true;
            }
            RunStep::Cmd(c) => {
                if !opened {
                    s.execute("file.new", &json!({})).map_err(CliError::engine)?;
                    opened = true;
                }
                let id = c.id.as_str();
                let p = designcraft_engine::script::resolve(&c.params, &results).map_err(|e| CliError::Engine(format!("--cmd {id}: {e}")))?;
                // A key the command's description doesn't name is an error, not a default (#776).
                designcraft_engine::check_params(id, &p).map_err(CliError::engine)?;
                if matches!(id, "file.open" | "file.openIdml")
                    && let Some(path) = p.get("path").and_then(Value::as_str)
                {
                    inputs.push(PathBuf::from(path));
                }
                let r = s.execute(id, &p).map_err(CliError::engine)?;
                results.push(r.clone());
                if !r.is_null() {
                    outln!(io, "{}", serde_json::to_string(&r).unwrap_or_default());
                }
                // A command writes a file too, and a run reports every file it writes (#1214).
                // The commands that do answer with the path they wrote -- which they may have
                // normalised, so it is theirs and not the one asked for -- and the number of
                // bytes that went into it. A command that only names a path it read (`file.open`,
                // `book.list`) has no `bytes`, so it reports nothing here.
                if let Some(path) = r.get("path").and_then(Value::as_str)
                    && let Some(bytes) = r.get("bytes").cloned().filter(Value::is_number)
                {
                    errln!(io, "wrote {path} ({bytes} bytes)");
                    let mut line = json!({"wrote": path, "bytes": bytes});
                    for key in ["pages", "sheets", "slides", "skippedHidden"] {
                        if let Some(v) = r.get(key) {
                            line[key] = v.clone();
                        }
                    }
                    line["warnings"] = warnings(&r);
                    wrote(io, line)?;
                }
                // A command that writes several files (file.package, links.copyTo, an export of
                // every page) answers with the files it wrote rather than one `path`, so each of
                // them is reported in turn -- the run reports every file it writes (#1214).
                //
                // An entry is a path, or a record that carries one along with what the command
                // knows about it. Reading only the string form let a record-shaped list go by
                // without a single line.
                //
                // A record counts only when its file reached the disk: `file.exportBatch` with
                // `dryRun` plans the files (no `bytes`), and without `dir` it hands their bytes
                // back as `base64` -- in both the `path` is only the planned name.
                for file in r.get("files").and_then(Value::as_array).into_iter().flatten() {
                    if file.is_object() && (!file.get("bytes").is_some_and(Value::is_number) || file.get("base64").is_some()) {
                        continue;
                    }
                    let path = match file {
                        Value::String(path) => path.as_str(),
                        _ => match file.get("path").and_then(Value::as_str) {
                            Some(path) => path,
                            None => continue,
                        },
                    };
                    let mut line = json!({"wrote": path});
                    // Whatever the record says about the file it names; a plain path says only
                    // its own name, and `bytes` is left out rather than guessed.
                    for key in ["bytes", "page", "pages", "width", "height"] {
                        if let Some(v) = file.get(key).filter(|v| !v.is_null()) {
                            line[key] = v.clone();
                        }
                    }
                    match line.get("bytes") {
                        Some(bytes) => errln!(io, "wrote {path} ({bytes} bytes)"),
                        None => errln!(io, "wrote {path}"),
                    }
                    wrote(io, line)?;
                }
            }
            RunStep::Page(n) => page = Some(*n),
            RunStep::Scale(x) => scale = *x,
            // The export adds its path to them.
            RunStep::PdfOptions(o) => pdf_opts = o.clone(),
            RunStep::Export(t) => handle_export(&mut s, &t.path, t.kind, (page, scale), &pdf_opts, &inputs, io)?,
            RunStep::AllPages(dir) => {
                let dir = unicode(dir)?;
                let (pages, skipped) = s.doc().map_err(CliError::engine)?.doc.visible_pages(None);
                std::fs::create_dir_all(dir).map_err(|source| CliError::File { path: dir.into(), source })?;
                for p in pages {
                    export(&mut s, Path::new(&format!("{dir}/page-{:03}.png", p + 1)), Some(p), scale, &inputs, io)?;
                }
                say_skipped(io, u64::try_from(skipped).ok());
            }
        }
    }
    Ok(())
}

fn handle_export(
    s: &mut Session,
    path: &Path,
    kind: Export,
    (page, scale): (Option<usize>, f64),
    pdf_opts: &Value,
    inputs: &[PathBuf],
    io: &mut Io,
) -> Result<(), CliError> {
    if kind == Export::Image {
        return export(s, path, page, scale, inputs, io);
    }
    // The engine's commands take the path as JSON, which holds only text.
    let out = unicode(path)?;
    match kind {
        // Written above.
        Export::Image => {}
        Export::Pdf => {
            let mut p = pdf_opts.clone();
            p["path"] = json!(out);
            let r = s.execute("file.exportPdf", &p).map_err(CliError::engine)?;
            errln!(io, "wrote {out} ({} pages, {} bytes)", r["pages"], r["bytes"]);
            for w in r["warnings"].as_array().into_iter().flatten() {
                errln!(io, "warning: {}", w.as_str().unwrap_or_default());
            }
            wrote_result(io, json!({"wrote": out, "pages": r["pages"], "bytes": r["bytes"], "warnings": warnings(&r)}), &r)?;
        }
        Export::Document => {
            s.execute("file.saveAs", &json!({"path": out})).map_err(CliError::engine)?;
            errln!(io, "saved {out}");
            wrote(io, json!({"wrote": out, "saved": true}))?;
        }
        Export::Pptx => {
            let r = s.execute("file.exportPptx", &json!({"path": out})).map_err(CliError::engine)?;
            errln!(io, "wrote {out} ({} slides, {} bytes)", r["slides"], r["bytes"]);
            for w in r["warnings"].as_array().into_iter().flatten() {
                errln!(io, "warning: {}", w.as_str().unwrap_or_default());
            }
            wrote_result(io, json!({"wrote": out, "slides": r["slides"], "bytes": r["bytes"], "warnings": warnings(&r)}), &r)?;
        }
        Export::Command(cmd) => {
            let r = s.execute(cmd, &json!({"path": out})).map_err(CliError::engine)?;
            errln!(io, "wrote {out} ({} bytes)", r["bytes"]);
            for w in r["warnings"].as_array().into_iter().flatten() {
                errln!(io, "warning: {}", w.as_str().unwrap_or_default());
            }
            // EPUB and HTML exports report what they left out: the line carries it as the PDF
            // and deck lines do.
            wrote_result(io, json!({"wrote": out, "bytes": r["bytes"], "warnings": warnings(&r)}), &r)?;
        }
    }
    Ok(())
}

/// The warnings of an export result, as an array whether it reported any or none: a command that
/// returns none left `warnings` null, and a reader of these lines should not have to tell the two
/// apart.
fn warnings(r: &Value) -> Value {
    Value::Array(r["warnings"].as_array().cloned().unwrap_or_default())
}

/// A file this run wrote, as one JSON line on stdout -- the same place a `--cmd` result goes, so a
/// script can read what was written without merging in stderr (#1214). The line on stderr stays as
/// it is, for anyone reading along.
fn wrote(io: &mut Io, result: Value) -> Result<(), CliError> {
    outln!(io, "{}", serde_json::to_string(&result).unwrap_or_default());
    Ok(())
}

/// [`wrote`] with the `skippedHidden` of the export's result `r`, which stderr says too.
fn wrote_result(io: &mut Io, mut line: Value, r: &Value) -> Result<(), CliError> {
    if let Some(n) = r.get("skippedHidden") {
        line["skippedHidden"] = n.clone();
        say_skipped(io, n.as_u64());
    }
    wrote(io, line)
}

fn say_skipped(io: &mut Io, pages: Option<u64>) {
    if let Some(n) = pages.filter(|n| *n > 0) {
        errln!(io, "{n} pages on hidden spreads were left out");
    }
}

/// A page as PNG, or as JPEG for `.jpg` and `.jpeg`. It is written through a link, so an `out` that names a document
/// this run opened (`--in` or `--cmd file.open`) is refused (RFC-0018: nothing destructive by default), as `thumbnail` does.
fn export(s: &mut Session, out: &Path, page: Option<usize>, scale: f64, inputs: &[PathBuf], io: &mut Io) -> Result<(), CliError> {
    // The session's path covers opens that did not go through `--in`, including `--cmd file.open`.
    let session_path = s.doc().ok().and_then(|d| d.path.as_deref()).map(PathBuf::from);
    if let Some(input) = inputs.iter().map(PathBuf::as_path).chain(session_path.as_deref()).find(|input| names_the_same_file(input, out)) {
        return Err(CliError::WouldReplace { out: out.to_owned(), input: input.to_path_buf() });
    }
    let st = s.doc().map_err(CliError::engine)?;
    let page = designcraft_engine::cmd::image_page("--export", &st.doc, page).map_err(CliError::engine)?;
    let mut r = designcraft_render::Renderer::new();
    let t = std::time::Instant::now();
    let img = r
        .render_page(&st.doc, &s.cache, page, scale, true, &designcraft_render::RenderOptions { printing_only: true, ..Default::default() })
        .ok_or(CliError::Usage("no such page"))?;
    let svg_warnings = r.omitted_svg_warnings(&st.doc);
    // Only the extension decides: a non-Unicode name can still end in `.jpg`.
    let jpeg = out.extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"));
    let bytes = if jpeg { img.to_jpeg(90) } else { img.to_png() };
    designcraft_engine::atomic::write_atomic(out, &bytes).map_err(|source| CliError::File { path: out.into(), source })?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    errln!(io, "wrote {} ({}×{}, {ms:.1} ms, {} glyphs)", out.display(), img.width, img.height, r.stats.glyphs);
    for w in &svg_warnings {
        errln!(io, "warning: {w}");
    }
    // A path that isn't Unicode is shown with its bad bytes replaced, in this report only: the file is written.
    wrote(
        io,
        json!({"wrote": out.to_string_lossy(), "width": img.width, "height": img.height, "ms": ms, "glyphs": r.stats.glyphs, "warnings": svg_warnings}),
    )
}

/// `describe ID`: one command's documentation.
fn describe(a: &DescribeArgs, io: &mut Io) -> Result<(), CliError> {
    let id = a.id.as_str();
    let s = Session::new();
    let all = serde_json::to_value(s.commands()).map_err(CliError::engine)?;
    let c = all.as_array().and_then(|a| a.iter().find(|c| c["id"] == id)).ok_or_else(|| {
        let near: Vec<String> = all
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["id"].as_str())
            .filter(|c| c.split('.').next() == id.split('.').next())
            .map(str::to_string)
            .collect();
        CliError::Engine(format!("no command `{id}`{}", if near.is_empty() { String::new() } else { format!(" (similar: {})", near.join(", ")) }))
    })?;
    // Enablement depends on a live document and selection: not meaningful here.
    let mut c = c.clone();
    if let Some(o) = c.as_object_mut() {
        o.remove("enabled");
        o.remove("disabled_reason");
    }
    outln!(io, "{}", serde_json::to_string_pretty(&c).unwrap_or_default());
    Ok(())
}

/// `script`: run a command script headless (or in the running app with `--connect`).
fn script(a: &ScriptArgs, io: &mut Io) -> Result<(), CliError> {
    use designcraft_mcp::{Backend, Headless};
    let mut setup: Vec<(&str, Value)> = Vec::new();
    for step in &a.setup {
        match step {
            Setup::Open(p) => {
                let p = unicode(p)?;
                let cmd = if craft_file_formats::detect(p, &[]) == Some(craft_file_formats::Format::Idml) { "file.openIdml" } else { "file.open" };
                setup.push((cmd, json!({"path": p})));
            }
            Setup::Sample => setup.push(("file.newSample", json!({}))),
        }
    }
    // A script name is a native path; only `-` (or none) is stdin.
    let text = match a.file.as_deref() {
        None => read_stdin()?,
        Some(f) if f == Path::new("-") => read_stdin()?,
        Some(f) => std::fs::read_to_string(f).map_err(|source| CliError::File { path: f.into(), source })?,
    };
    let steps = designcraft_engine::script::parse(&text).map_err(CliError::Engine)?;
    let mut backend: Box<dyn Backend> = match &a.connect {
        Some(c) => Box::new(connect(c)?),
        None => Box::new(Headless::with_document()),
    };
    let b = &mut *backend;
    let exec = |b: &mut dyn Backend, id: &str, p: Value| b.call("engine.execute", json!({"command": id, "params": p}));
    for (c, p) in &setup {
        exec(b, c, p.clone()).map_err(CliError::Engine)?;
    }
    let report = if a.keep_going {
        // Run every step; failures become {"error": …} results.
        let mut results: Vec<Value> = Vec::new();
        let mut failed = None;
        for (i, st) in steps.iter().enumerate() {
            let r = designcraft_engine::script::resolve(&st.params, &results).and_then(|p| exec(b, &st.command, p));
            results.push(r.unwrap_or_else(|e| {
                failed.get_or_insert_with(|| (i, st.command.clone(), e.clone()));
                json!({"error": e, "command": st.command})
            }));
        }
        designcraft_engine::script::Report { results, failed }
    } else {
        designcraft_engine::script::run(&steps, |id, p| exec(b, id, p))
    };
    if report.failed.is_none() {
        if let Some(out) = &a.save {
            exec(b, "file.saveAs", json!({"path": unicode(out)?})).map_err(CliError::Engine)?;
        }
        for target in &a.exports {
            let p = json!({"path": unicode(&target.path)?});
            let r = match target.kind {
                // PNG / JPEG of the first page.
                Export::Image => b.call("app.export", p),
                Export::Pdf => exec(b, "file.exportPdf", p),
                // A copy: the document in the app stays the file it is (`--save` is Save As).
                Export::Document => exec(b, "file.saveACopy", p),
                Export::Pptx => exec(b, "file.exportPptx", p),
                Export::Command(cmd) => exec(b, cmd, p),
            }
            .map_err(CliError::Engine)?;
            // What the export itself reports (effects rasterised, transparency flattened…) goes
            // to stderr, as `run --export` prints it: the report on stdout covers only the steps.
            for w in r["warnings"].as_array().into_iter().flatten() {
                errln!(io, "warning: {}", w.as_str().unwrap_or_default());
            }
        }
    }
    outln!(io, "{}", serde_json::to_string_pretty(&report.to_json()).unwrap_or_default());
    match report.failed {
        Some((index, command, message)) => Err(CliError::Step { index, command, message }),
        None => Ok(()),
    }
}

fn read_stdin() -> Result<String, CliError> {
    let mut t = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut t).map_err(CliError::engine)?;
    Ok(t)
}

/// `app`: one command or control-channel method in the running app.
fn app(a: &AppArgs, io: &mut Io) -> Result<(), CliError> {
    use designcraft_mcp::Backend;
    let mut r = connect(&a.port)?;
    let out = match (&a.method, &a.command) {
        (Some(m), _) => r.call(m, a.params.clone()),
        (None, Some(cmd)) => r.call("engine.execute", json!({"command": cmd, "params": a.params})),
        (None, None) => return Err(CliError::Usage("usage: designcraft-cli app [--port PORT] COMMAND [JSON]")),
    }
    .map_err(CliError::Engine)?;
    outln!(io, "{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    Ok(())
}
