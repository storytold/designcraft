//! Headless DesignCraft.
//!
//! ```text
//! designcraft-cli run [--in FILE.designcraft|FILE.idml | --sample] [--cmd ID[=JSON]]... [--page N] [--scale S] [--pdf-options JSON] [--export OUT.png|.jpg|.pdf|.designcraft|.idml|.epub|.pptx|.html|.rtf|.txt] [--all-pages DIR]
//!                                      # --page, --scale and --pdf-options apply to the exports that follow them
//!                                      # .rtf and .txt hold the story being edited or of the selected frame
//! designcraft-cli commands [FILTER]   # list commands (JSON), optionally only ids/labels/menus containing FILTER
//! designcraft-cli describe ID          # one command: label, menu, shortcut, parameters
//! designcraft-cli script [FILE|-] [--in FILE | --sample] [--connect PORT] [--save OUT] [--export OUT] [--keep-going]
//!                                      # run a command script (crates/engine/src/script.rs): `$N.path` references
//! designcraft-cli app [--port PORT] COMMAND [JSON]   # run a command in the running app (designcraft --control PORT)
//! designcraft-cli app [--port PORT] --method METHOD [JSON]   # any control-channel method (ui.screenshot, ui.render, …)
//! designcraft-cli mcp [--headless | --when-closed launch|headless|error] [--sample] --automation-read-root DIR... --automation-write-root DIR...
//!                                      # MCP server over stdio (docs/mcp.md): in the open window while agents may use
//!                                      # it (Preferences > AI Agents) and its agent folders lie inside the
//!                                      # roots, else headless inside them; refuses to start without both roots
//! designcraft-cli mcp --connect PORT   # MCP server in the window that takes agents on PORT, inside its agent
//!                                      # folders; refuses to start when no window keeps agents to folders there
//! designcraft-cli perf [--pages N] [--frames N] [--chars N] [--images N] [--runs N] [--strict]  # budgets on a synthetic stress document
//! designcraft-cli bench FILE [--runs N]  # the same measurements on one document
//! designcraft-cli validate-pdf FILE.pdf [--standard x4|x1a]   # the built-in PDF/X-4 or PDF/X-1a checks (default: the
//!                                      # file's own GTS_PDFXVersion, which must be supported)
//! designcraft-cli thumbnail FILE.designcraft OUT.png [SIZE]   # the file's first-page preview, fitted to SIZE
//!                                      # (the freedesktop thumbnailer for Linux file managers)
//! designcraft-cli links                   # Discord, website, app page and GitHub links
//! designcraft-cli --version               # print the version
//! ```
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
use std::process::ExitCode;

/// `println!` that ends the program quietly when stdout is closed (`designcraft-cli commands |
/// head`) instead of panicking with "failed printing to stdout: Broken pipe (os error 32)".
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(e) = writeln!(std::io::stdout(), $($arg)*) {
            $crate::stdout_failed(e);
        }
    }};
}

mod automation_args;
mod perf;

use designcraft_engine::Session;
use serde_json::{Value, json};

/// The usage block. Shared by `--help` (stdout, success) and an unknown command (stderr, failure).
const USAGE: &str = "usage: designcraft-cli run [--in FILE | --sample] [--cmd ID[=JSON]]... [--page N] [--scale S] [--pdf-options JSON] [--export OUT] [--all-pages DIR]\n         (--page, --scale and --pdf-options apply to the exports that follow them)\n         stdout carries one JSON line per --cmd result and one {\"wrote\": PATH, ...} line per file written, including by a --cmd, in the order they happen;\n         the human lines stay on stderr\n       designcraft-cli commands [FILTER]\n       designcraft-cli describe COMMAND\n       designcraft-cli script [FILE|-] [--in FILE | --sample] [--connect PORT] [--save OUT] [--export OUT] [--keep-going]\n       designcraft-cli app [--port PORT] COMMAND [JSON] | --method METHOD [JSON]\n       designcraft-cli mcp [--headless | --when-closed launch|headless|error] [--sample] --automation-read-root DIR... --automation-write-root DIR...\n         refuses to start without both roots. Works in the open DesignCraft window while agents may use it (Preferences >\n         AI Agents > Let AI agents use this window; with the suite's AI-MCP flag, the ArtCraft Launcher's switch) and its\n         agent folders lie inside the roots, else headless inside them; with it closed, its closed-app choice;\n         --headless (or --sample) is always headless; --when-closed overrides the app's choice for when it is closed\n         (start it, headless, or an error). The roots confine every file its commands read (open, placed images, data\n         sources, libraries) and write (save, export, package) to those folders, links followed. Each may be given more\n         than once; a kind left out grants none of its access.\n       designcraft-cli mcp --connect PORT [--automation-read-root DIR]... [--automation-write-root DIR]...\n         works in the window that takes agents on PORT (Preferences > AI Agents > Control Port), inside the agent folders\n         it keeps them to; needs no roots, and with them its folders must lie inside them. Refuses to start when no\n         window keeps agents to folders on PORT (an app started with `designcraft --control PORT` keeps them to none).\n       designcraft-cli perf [--pages N] [--frames N] [--chars N] [--images N] [--runs N] [--strict]\n       designcraft-cli bench FILE [--runs N]\n       designcraft-cli validate-pdf FILE.pdf [--standard x4|x1a]  # built-in PDF/X checks (including visible unembedded fonts; without --standard the file must declare a supported standard)\n       designcraft-cli thumbnail FILE.designcraft OUT.png [SIZE]  # the saved first-page preview, at most SIZE px\n       designcraft-cli links\n       designcraft-cli --version";

/// `script --help`: the script syntax, otherwise only in `describe script.run` and docs/agents.md.
const SCRIPT_HELP: &str = r#"usage: designcraft-cli script [FILE|-] [--in FILE | --sample] [--connect PORT] [--save OUT] [--export OUT] [--keep-going]

Runs a command script from FILE (stdin when FILE is `-` or missing), headless or, with
--connect PORT, in the running app (designcraft --control PORT).

Script text, one step per line:
  command.id {"param": 1}     also `command.id={json}`, or `command.id` alone
  {"command": "command.id", "params": {...}}   JSON lines, or a JSON array of them
  # comment, // comment       skipped, like blank lines
  UTF-8 with or without a byte order mark; LF or CRLF line endings.

References to earlier results (in string parameters):
  "$N.path"     the value at `path` in the result of step N. N is the 0-based step index:
                comments and blank lines are not steps. `$last` is the previous step.
                Paths go through result fields and array indices: "$1.story", "$3.ids.0".
  "${N.path}"   inside a longer string, replaced by the value's text: "Frame ${0.id}".
  Any other string starting with `$` stays as written ("$1-$2", "$5 off").
  "$$"          a literal `$` anywhere: "$$1" passes `$1` (a GREP group), "$${0.id}" passes `${0.id}`.

Text parameters: "\n" starts a new paragraph, "\u2028" is a forced line break, "\t" a tab.
"\u000b" (Word's line break, Chr(11)) is read as a forced line break too.
Most commands ignore parameters they do not know instead of rejecting them: check names
with `designcraft-cli describe COMMAND`.

Options:
  --in FILE / --sample   open a document (.designcraft or .idml) or the sample first
  --save OUT             save as .designcraft after the script succeeds
  --export OUT           export after the script succeeds (.pdf, .idml, .epub, .pptx, .png, .jpg); repeatable
  --keep-going           run every step, recording failures as {"error": ...} results

Prints {"completed": n, "results": [...]}, plus failedIndex / failedCommand / error and a
non-zero exit when a step fails."#;

/// The links line under the usage block.
fn usage_footer() -> String {
    format!(
        "\nCommunity: {}  ·  {}  ·  {}",
        designcraft_engine::links::DISCORD,
        designcraft_engine::links::APP_PAGE,
        designcraft_engine::links::GITHUB
    )
}

/// stdout went away. A reader that stopped early (a closed pipe) ends the program quietly, as
/// ripgrep does; any other write error is reported.
fn stdout_failed(e: std::io::Error) -> ! {
    if e.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    eprintln!("designcraft-cli: can't write to stdout: {e}");
    std::process::exit(1);
}

/// Options whose value is a path, and so can be written `./-name` when it starts with `-`, the
/// shell's own way out. None of them has an `--opt=value` form (the automation roots, parsed in
/// [`automation_args`], do and say so themselves).
const PATH_OPTIONS: [&str; 4] = ["--in", "--export", "--all-pages", "--save"];

/// An option's value, refusing the next token when it is another option: `--export --scale` used
/// to write a file called `--scale`.
fn value(a: &str, next: Option<&String>) -> Result<String, String> {
    match next {
        None => Err(format!("{a} needs a value")),
        Some(v) if !can_be_value(v) => {
            // The way out is worth offering only where the value could be such a name.
            let out = if PATH_OPTIONS.contains(&a) { format!("; if you did mean that name, write `./{v}`") } else { String::new() };
            Err(format!("{a} needs a value and `{v}` is another option{out}"))
        }
        Some(v) => Ok(v.clone()),
    }
}

/// Whether a token can be an option's value. A negative number can; anything else that starts
/// with `-` is another option. `-inf` and `-nan` parse as numbers too, so a bad `--scale` still
/// reaches the check that reports it rather than being called an option.
fn can_be_value(v: &str) -> bool {
    !(v.starts_with('-') && v.len() > 1 && v.parse::<f64>().is_err())
}

/// Whether `sub` is a subcommand [`USAGE`] lists. Read from the usage text rather than written
/// out again, so a subcommand added there cannot be missing here.
fn is_subcommand(sub: &str) -> bool {
    !sub.starts_with('-') && USAGE.lines().any(|line| usage_subcommand(line) == Some(sub))
}

/// The subcommand a `USAGE` line introduces, if it introduces one.
fn usage_subcommand(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    trimmed
        .strip_prefix("usage: designcraft-cli ")
        .or_else(|| trimmed.strip_prefix("designcraft-cli "))
        .and_then(|rest| rest.split_whitespace().next())
}

/// The usage lines for one subcommand, for `<sub> --help`. Each line of [`USAGE`] names its
/// subcommand, and the indented lines after it belong to it.
fn usage_for(sub: &str) -> String {
    let mut out = Vec::new();
    let mut keep = false;
    for line in USAGE.lines() {
        if let Some(named) = usage_subcommand(line) {
            keep = named == sub;
        }
        if keep {
            out.push(line);
        }
    }
    if out.is_empty() { USAGE.to_string() } else { out.join("\n") }
}

fn main() -> ExitCode {
    // `std::env::args` panics on an argument that is not UTF-8 ("called `Result::unwrap()` on an
    // `Err` value"), which a Latin-1 file name on Linux or macOS is. Such a name cannot be passed
    // through to the engine, whose paths are `str`, so it is a usage error here rather than a
    // crash (photocraft#1108).
    let mut args: Vec<String> = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.into_string() {
            Ok(a) => args.push(a),
            Err(bad) => {
                eprintln!("designcraft-cli: `{}` is not valid UTF-8, so it cannot be used as an argument", bad.to_string_lossy());
                return ExitCode::FAILURE;
            }
        }
    }
    // The Launcher's nightly-v1 profile is a desktop-only contract. Never let its arguments fall
    // through to the CLI's directory and credential discovery (which would read the stable
    // profile), and answer before any subcommand parses them. A file name after `--` is a file.
    if args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--launch-profile" || arg == "--profile-root" || arg.starts_with("--launch-profile=") || arg.starts_with("--profile-root="))
    {
        eprintln!("designcraft-cli: nightly-v1 is supported only by the DesignCraft desktop launcher protocol");
        return ExitCode::from(2);
    }
    // `<sub> --help` asks about that subcommand, which every parser but `script`'s read as an
    // unknown option (photocraft#423). It goes to stdout and succeeds, as `--help` does.
    //
    // Only for a subcommand that exists. Without that, `designcraft-cli typo --help` printed the
    // whole usage and *succeeded*, so a misspelled command was an error on its own and not an
    // error with `--help` after it -- and a script checking the exit status would carry on
    // (noted in review). An unknown one now falls through to the dispatch, which fails as it
    // does for `typo` alone.
    if let Some(sub) = args.first().map(String::as_str)
        && !matches!(sub, "--help" | "-h" | "help" | "script")
        && is_subcommand(sub)
        && args[1..].iter().any(|a| a == "--help" || a == "-h")
    {
        outln!("{}", usage_for(sub));
        return ExitCode::SUCCESS;
    }
    // `--version` returns before the settings folder is resolved: that can create it (a portable
    // install) and leave a file behind.
    if matches!(args.first().map(String::as_str), Some("--version" | "-V" | "version")) {
        outln!("designcraft-cli {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    designcraft_engine::cmd::spelling::use_settings_dictionaries(designcraft_engine::profile::settings_dir());
    match args.first().map(String::as_str) {
        Some("run") => report(run(&args[1..])),
        Some("commands") => {
            let s = Session::new();
            let filter = args.get(1).map(|f| f.to_lowercase());
            let list: Vec<Value> = serde_json::to_value(s.commands())
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .into_iter()
                .filter(|c| filter.as_ref().is_none_or(|f| c.to_string().to_lowercase().contains(f.as_str())))
                .collect();
            outln!("{}", serde_json::to_string_pretty(&list).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Some("describe") => report(describe(args.get(1).map(String::as_str))),
        Some("script") => report(script(&args[1..])),
        Some("app") => report(app(&args[1..])),
        Some("mcp") => report(mcp(&args[1..])),
        Some("perf") => report(perf::perf(&args[1..])),
        Some("bench") => report(perf::bench(&args[1..])),
        Some("validate-pdf") => report(validate_pdf(args.get(1..).unwrap_or_default())),
        Some("thumbnail") => report(thumbnail(&args[1..])),
        Some("links") => {
            use designcraft_engine::links::{APP_PAGE, DISCORD, GITHUB, ISSUES, WEBSITE};
            outln!("Discord   {DISCORD}\nWebsite   {WEBSITE}\nApp page  {APP_PAGE}\nGitHub    {GITHUB}\nIssues    {ISSUES}");
            ExitCode::SUCCESS
        }
        // Asking for help is not an error: it goes to stdout and succeeds. An unknown command
        // still prints the same usage to stderr and fails.
        Some("--help" | "-h" | "help") => {
            outln!("{USAGE}");
            outln!("{}", usage_footer());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            eprintln!("{}", usage_footer());
            ExitCode::FAILURE
        }
    }
}

fn report(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("designcraft-cli: {e}");
            ExitCode::FAILURE
        }
    }
}

fn validate_pdf(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: designcraft-cli validate-pdf FILE.pdf [--standard x4|x1a]";
    let mut path = None;
    let mut standard = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--standard" => standard = Some(it.next().ok_or(USAGE)?.as_str()),
            p if path.is_none() => path = Some(p),
            _ => return Err(USAGE.into()),
        }
    }
    let path = path.ok_or(USAGE)?;
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    use designcraft_pdf::Standard;
    let standard = match standard {
        Some(value) => Ok(Standard::parse(value).filter(|s| s.is_pdfx()).ok_or(USAGE)?),
        None => match designcraft_pdf::pdfx_version(&bytes) {
            Ok(Some(version)) if version == "PDF/X-1:2003" => Ok(Standard::PdfX1a),
            Ok(Some(version)) if version == "PDF/X-4" => Ok(Standard::PdfX4),
            Ok(Some(version)) => Err(format!("unsupported PDF/X declaration: {version:?}")),
            Ok(None) => Err("no PDF/X standard declared; use --standard x4 or x1a to select a check".into()),
            Err(error) => Err(error.into()),
        },
    };
    let (name, issues) = match standard {
        Ok(Standard::PdfX1a) => (Some("PDF/X-1a:2003"), designcraft_pdf::check_pdfx1a(&bytes)),
        Ok(Standard::PdfX4) => (Some("PDF/X-4"), designcraft_pdf::check_pdfx4(&bytes)),
        Err(issue) => (None, vec![issue]),
        Ok(_) => return Err(USAGE.into()),
    };
    let (warnings, issues): (Vec<String>, Vec<String>) = issues.into_iter().partition(|i| i.starts_with("warning: "));
    let warnings: Vec<&str> = warnings.iter().map(|w| w.trim_start_matches("warning: ")).collect();
    let valid = issues.is_empty();
    let report = json!({"path": path, "standard": name, "valid": valid, "issues": issues, "warnings": warnings});
    outln!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
    if valid {
        Ok(())
    } else if let Some(name) = name {
        Err(format!("{path} failed {name} validation"))
    } else {
        Err(format!("{path}: {}", issues.join("; ")))
    }
}

/// `thumbnail FILE OUT [SIZE]`: the first-page preview saved in a `.designcraft` file, as a PNG
/// whose longer side is at most SIZE pixels (never enlarged). It is the freedesktop thumbnailer
/// (`packaging/linux/ai.storyteller.designcraft.thumbnailer`), so it only reads the preview: a file
/// without one fails, and the file manager keeps the file type's icon.
fn thumbnail(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: designcraft-cli thumbnail FILE.designcraft OUT.png [SIZE]";
    let [input, out, rest @ ..] = args else { return Err(USAGE.into()) };
    let size = match rest {
        [] => None,
        [s] => Some(s.parse::<u32>().ok().filter(|s| *s > 0).ok_or_else(|| format!("bad SIZE `{s}`: expected a positive number of pixels"))?),
        _ => return Err(USAGE.into()),
    };
    if names_the_same_file(input.as_ref(), out.as_ref()) {
        return Err(format!("{out} is the document {input}: the thumbnail would replace it"));
    }
    let file = std::fs::File::open(input).map_err(|e| format!("{input}: {e}"))?;
    let preview = designcraft_format::read_preview(std::io::BufReader::new(file))
        .ok_or_else(|| format!("{input} has no preview (a DesignCraft file saved before they had one, or not a DesignCraft file)"))?;
    let png = fit_png(preview, size).map_err(|e| format!("{input}: the preview can't be read: {e}"))?;
    designcraft_engine::atomic::write_atomic(std::path::Path::new(out), &png).map_err(|e| format!("{out}: {e}"))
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

/// The options of `mcp`.
const MCP_USAGE: &str = "usage: designcraft-cli mcp [--headless | --when-closed launch|headless|error] [--sample] --automation-read-root DIR... --automation-write-root DIR... | designcraft-cli mcp --connect PORT [--automation-read-root DIR]... [--automation-write-root DIR]...";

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
fn mcp(args: &[String]) -> Result<(), String> {
    use designcraft_engine::file_access::{self, AutomationRoots};
    use designcraft_mcp::agents;
    use designcraft_mcp::{Backend, Headless};
    let mut connect: Option<String> = None;
    let mut sample = false;
    let mut headless = false;
    let mut when_closed = None;
    let mut roots_args = automation_args::AutomationArgs::default();
    let mut it = args.iter().cloned();
    while let Some(a) = it.next() {
        if roots_args.consume(&a, &mut it)? {
            continue;
        }
        match a.as_str() {
            "--connect" => connect = Some(value(&a, it.next().as_ref())?),
            "--sample" => sample = true,
            "--headless" => headless = true,
            "--when-closed" => {
                let v = value(&a, it.next().as_ref())?;
                when_closed = Some(
                    craft_control::agents::WhenAppClosed::parse(&v)
                        .ok_or_else(|| format!("--when-closed {v}: expected launch, headless or error"))?,
                );
            }
            other => return Err(format!("unknown mcp option `{other}` ({MCP_USAGE})")),
        }
    }
    if headless && when_closed.is_some() {
        return Err("--headless never looks for the window, so --when-closed has nothing to decide; give one of them".into());
    }
    let both_roots = !roots_args.read_roots.is_empty() && !roots_args.write_roots.is_empty();
    let read: Vec<&std::path::Path> = roots_args.read_roots.iter().map(std::path::PathBuf::as_path).collect();
    let write: Vec<&std::path::Path> = roots_args.write_roots.iter().map(std::path::PathBuf::as_path).collect();
    let roots = AutomationRoots::new(&read, &write)?;
    if let Some(roots) = &roots {
        // Every thread of this process, not only the server's: nothing reaches past the roots.
        file_access::confine_process(roots.clone());
        eprintln!("designcraft-cli: files confined: {}", roots.describe());
    }
    // `--connect` works inside the folders the window keeps agents to, which it enforces itself.
    if let Some(port) = connect {
        if headless || sample || when_closed.is_some() {
            return Err(
                "--connect works in the window that takes agents on that port; it takes neither --headless, --sample nor --when-closed".into()
            );
        }
        let port: u16 = port
            .parse()
            .map_err(|_| format!("--connect {port}: expected the port DesignCraft serves agents on (Preferences › AI Agents › Control Port)"))?;
        let dir = designcraft_engine::profile::settings_dir()
            .ok_or("DesignCraft has no settings folder here, so the window that takes agents on that port and its agent folders can't be found")?;
        let default = craft_control::agents::default_folder(agents::APP_NAME);
        let remote = agents::connect_window(&dir, port, roots.as_deref(), default.as_deref())?;
        return serve_mcp(Box::new(remote));
    }
    // Rule 18: plain `mcp` keeps to the roots it is given, whatever the window's agent settings are.
    if !both_roots {
        return Err(if headless || sample {
            format!("a headless session needs folders to keep to. {NEEDS_ROOTS}")
        } else {
            format!("`mcp` needs folders to keep to. {NEEDS_ROOTS}, or --connect PORT for the window that takes agents on that port")
        });
    }
    // `mcp` finds the window through the settings folder; a `--sample` document is headless. The
    // open window's file commands run in its own process, inside its agent folders, where the
    // command's roots can't reach: with roots, the window is used only while those folders lie
    // inside them, and the session is headless inside them otherwise.
    let settings = if headless || sample { None } else { designcraft_engine::profile::settings_dir() };
    let backend: Box<dyn Backend> = match settings {
        Some(dir) => {
            let mut cfg = agents::LiveConfig::new(dir, Box::new(|| Ok(Headless::with_document())));
            cfg.when_closed = when_closed;
            // Writes stay out of the settings folder (the agent settings, the token), even when a
            // write root holds it.
            cfg.roots = roots.map(|roots| agents::guarded(roots, Some(&cfg.config_dir))).transpose()?;
            cfg.launch = std::env::current_exe().ok().and_then(|cli| craft_control::agents::launcher(&cli, agents::APP_EXE));
            Box::new(agents::live(cfg))
        }
        None => {
            // A `--sample` session is headless by choice: the closed-app choice has nothing to decide.
            if let Some(choice) = when_closed.filter(|c| !sample && *c != craft_control::agents::WhenAppClosed::Headless) {
                return Err(format!(
                    "--when-closed {}: DesignCraft has no settings folder here, so the open window can't be found or started; use --headless",
                    choice.name()
                ));
            }
            if !(headless || sample) {
                eprintln!("designcraft-cli: DesignCraft has no settings folder here, so the open window can't be found; working headless");
            }
            let mut h = Headless::with_document();
            // `--sample` is the operator's own choice, made before the roots come into force.
            if sample {
                file_access::unconfined(|| h.session.execute("file.newSample", &json!({}))).map_err(|e| e.to_string())?;
            }
            // Writes stay out of the settings folder (the agent settings, the token), even when a
            // write root holds it.
            let roots = roots.map(|roots| agents::guarded(roots, designcraft_engine::profile::settings_dir().as_deref())).transpose()?;
            Box::new(h.with_automation_roots(roots))
        }
    };
    serve_mcp(backend)
}

/// Serves MCP on stdio with `backend`.
fn serve_mcp(backend: Box<dyn designcraft_mcp::Backend>) -> Result<(), String> {
    eprintln!("designcraft-cli: MCP server on stdio ({})", backend.describe());
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    designcraft_mcp::Server::new(backend).serve(stdin.lock(), stdout.lock()).map_err(|e| e.to_string())
}

/// The first `--page`, `--scale` or `--pdf-options` with no `--export` or `--all-pages` after it.
/// They apply to the exports that follow them, so one after the last export would do nothing.
fn option_after_last_export(args: &[String]) -> Option<&str> {
    let mut unused = None;
    let mut it = args.iter().peekable();
    // A value is skipped only where the next token can be one. Taking it whatever it is read
    // `--scale --export out.png` as --scale applied to no export, so a missing value was
    // reported as the order of the options -- and "put it before its --export" is advice for a
    // list that already does that (photocraft#7071).
    while let Some(a) = it.next() {
        let is_opt = matches!(a.as_str(), "--page" | "--scale" | "--pdf-options" | "--export" | "--all-pages" | "--in" | "--cmd");
        match a.as_str() {
            "--page" | "--scale" | "--pdf-options" => unused = unused.or(Some(a.as_str())),
            "--export" | "--all-pages" => unused = None,
            _ => {}
        }
        if is_opt {
            match it.peek() {
                Some(v) if can_be_value(v.as_str()) => {
                    it.next();
                }
                // The option has no value. That is what is wrong with the line, so this check
                // stands aside and lets `value()` say so: reporting the order instead advised
                // moving an option that is already where it belongs (photocraft#7071).
                _ => return None,
            }
        }
    }
    unused
}

/// What `--export OUT` writes. The extension of `OUT` picks it, in any case.
enum Export {
    /// A page as PNG or JPEG.
    Image,
    Pdf,
    /// The document itself.
    Document,
    /// Editable PowerPoint slides.
    Pptx,
    /// What this command writes to a `path`.
    Command(&'static str),
}

impl Export {
    /// A name with another extension is an error: it used to get a PNG of the page. One with no
    /// extension still does (`--export /dev/stdout`).
    fn of(out: &str) -> Result<Self, String> {
        let ext = std::path::Path::new(out).extension().and_then(std::ffi::OsStr::to_str).map(str::to_lowercase);
        Ok(match ext.as_deref() {
            None | Some("png" | "jpg" | "jpeg") => Export::Image,
            Some("pdf") => Export::Pdf,
            Some("designcraft") => Export::Document,
            Some("idml") => Export::Command("file.exportIdml"),
            Some("epub") => Export::Command("file.exportEpub"),
            Some("pptx") => Export::Pptx,
            Some("html" | "htm") => Export::Command("file.exportHtml"),
            // The story being edited or of the selected frame.
            Some("rtf" | "txt") => Export::Command("file.exportText"),
            Some(_) => {
                return Err(format!("--export {out}: unknown file type (.png, .jpg, .pdf, .designcraft, .idml, .epub, .pptx, .html, .rtf, .txt)"));
            }
        })
    }
}

/// Every option that takes a value has one, checked before anything runs. Found later, a missing
/// value is reported only after the exports before it have been written -- and `run --export
/// first.png --scale --export second.png` would then have overwritten an existing `first.png` on
/// an invocation that fails (noted in review).
fn values_present(args: &[String]) -> Result<(), String> {
    let mut i = 0;
    while let Some(a) = args.get(i) {
        i += 1;
        if !matches!(a.as_str(), "--in" | "--cmd" | "--export" | "--all-pages" | "--page" | "--scale" | "--pdf-options") {
            continue;
        }
        value(a, args.get(i))?;
        // Step over the value, so one that looks like an option is not checked as one.
        i += 1;
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    // Before the order check and before any export: a value error is about the line as written,
    // and reporting it must not cost a file that was already there.
    values_present(args)?;
    if let Some(opt) = option_after_last_export(args) {
        return Err(format!(
            "{opt} has no --export or --all-pages after it; options apply to the exports that follow them, so put it before its --export"
        ));
    }
    // Nothing runs when one of the exports cannot be written.
    for a in args.windows(2) {
        if a[0] == "--export" {
            Export::of(&a[1])?;
        }
    }
    let mut s = Session::new();
    let mut page = 0usize;
    let mut scale = 1.0f64;
    let mut it = args.iter();
    let mut opened = false;
    let mut pdf_opts = json!({});
    // Earlier --cmd results, for `$N.path` references.
    let mut results: Vec<Value> = Vec::new();
    while let Some(a) = it.next() {
        let mut val = || value(a, it.next());
        match a.as_str() {
            "--in" => {
                let p = val()?;
                s.execute("file.open", &json!({"path": p})).map_err(|e| e.to_string())?;
                opened = true;
            }
            "--sample" => {
                s.execute("file.newSample", &json!({})).map_err(|e| e.to_string())?;
                opened = true;
            }
            "--cmd" => {
                if !opened {
                    s.execute("file.new", &json!({})).map_err(|e| e.to_string())?;
                    opened = true;
                }
                let c = val()?;
                let (id, p) = c.split_once('=').unwrap_or((&c, "{}"));
                let p: Value = serde_json::from_str(p).map_err(|e| format!("--cmd {id}: {e}"))?;
                let p = designcraft_engine::script::resolve(&p, &results).map_err(|e| format!("--cmd {id}: {e}"))?;
                // A key the command's description doesn't name is an error, not a default (#776).
                designcraft_engine::check_params(id, &p).map_err(|e| e.to_string())?;
                let r = s.execute(id, &p).map_err(|e| e.to_string())?;
                results.push(r.clone());
                if !r.is_null() {
                    outln!("{}", serde_json::to_string(&r).unwrap_or_default());
                }
                // A command writes a file too, and a run reports every file it writes (#1214).
                // The commands that do answer with the path they wrote -- which they may have
                // normalised, so it is theirs and not the one asked for -- and the number of
                // bytes that went into it. A command that only names a path it read (`file.open`,
                // `book.list`) has no `bytes`, so it reports nothing here.
                if let Some(path) = r.get("path").and_then(Value::as_str)
                    && let Some(bytes) = r.get("bytes").cloned().filter(Value::is_number)
                {
                    eprintln!("wrote {path} ({bytes} bytes)");
                    let mut line = json!({"wrote": path, "bytes": bytes});
                    for key in ["pages", "sheets", "slides"] {
                        if let Some(v) = r.get(key) {
                            line[key] = v.clone();
                        }
                    }
                    line["warnings"] = warnings(&r);
                    wrote(line);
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
                        Some(bytes) => eprintln!("wrote {path} ({bytes} bytes)"),
                        None => eprintln!("wrote {path}"),
                    }
                    wrote(line);
                }
            }
            "--page" => page = val()?.parse().map_err(|_| "bad --page")?,
            "--scale" => {
                // 0, a negative value and NaN made a 1×1 image; infinity, "no such page".
                scale = val()?.parse().ok().filter(|s: &f64| s.is_finite() && *s > 0.0).ok_or("bad --scale: expected a positive number")?;
            }
            "--pdf-options" => {
                // The export adds its path to them.
                pdf_opts = match serde_json::from_str(&val()?).map_err(|e| format!("--pdf-options: {e}"))? {
                    Value::Null => json!({}),
                    o @ Value::Object(_) => o,
                    _ => return Err("--pdf-options: expected a JSON object".to_string()),
                };
            }
            "--export" => {
                let out = val()?;
                handle_export(&mut s, &out, page, scale, &pdf_opts)?;
            }
            "--all-pages" => {
                let dir = val()?;
                let n = s.doc().map_err(|e| e.to_string())?.doc.page_count();
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                for p in 0..n {
                    export(&mut s, &format!("{dir}/page-{:03}.png", p + 1), p, scale)?;
                }
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(())
}

fn handle_export(s: &mut Session, out: &str, page: usize, scale: f64, pdf_opts: &Value) -> Result<(), String> {
    match Export::of(out)? {
        Export::Image => export(s, out, page, scale)?,
        Export::Pdf => {
            let mut p = pdf_opts.clone();
            p["path"] = json!(out);
            let r = s.execute("file.exportPdf", &p).map_err(|e| e.to_string())?;
            eprintln!("wrote {out} ({} pages, {} bytes)", r["pages"], r["bytes"]);
            for w in r["warnings"].as_array().into_iter().flatten() {
                eprintln!("warning: {}", w.as_str().unwrap_or_default());
            }
            wrote(json!({"wrote": out, "pages": r["pages"], "bytes": r["bytes"], "warnings": warnings(&r)}));
        }
        Export::Document => {
            s.execute("file.saveAs", &json!({"path": out})).map_err(|e| e.to_string())?;
            eprintln!("saved {out}");
            wrote(json!({"wrote": out, "saved": true}));
        }
        Export::Pptx => {
            let r = s.execute("file.exportPptx", &json!({"path": out})).map_err(|e| e.to_string())?;
            eprintln!("wrote {out} ({} slides, {} bytes)", r["slides"], r["bytes"]);
            for w in r["warnings"].as_array().into_iter().flatten() {
                eprintln!("warning: {}", w.as_str().unwrap_or_default());
            }
            wrote(json!({"wrote": out, "slides": r["slides"], "bytes": r["bytes"], "warnings": warnings(&r)}));
        }
        Export::Command(cmd) => {
            let r = s.execute(cmd, &json!({"path": out})).map_err(|e| e.to_string())?;
            eprintln!("wrote {out} ({} bytes)", r["bytes"]);
            for w in r["warnings"].as_array().into_iter().flatten() {
                eprintln!("warning: {}", w.as_str().unwrap_or_default());
            }
            // EPUB and HTML exports report what they left out: the line carries it as the PDF
            // and deck lines do.
            wrote(json!({"wrote": out, "bytes": r["bytes"], "warnings": warnings(&r)}));
        }
    }
    Ok(())
}

/// A page as PNG, or as JPEG for `.jpg` and `.jpeg`.
fn export(s: &mut Session, out: &str, page: usize, scale: f64) -> Result<(), String> {
    let st = s.doc().map_err(|e| e.to_string())?;
    let mut r = designcraft_render::Renderer::new();
    let t = std::time::Instant::now();
    let img = r
        .render_page(&st.doc, &s.cache, page, scale, true, &designcraft_render::RenderOptions { printing_only: true, ..Default::default() })
        .ok_or("no such page")?;
    let jpeg = craft_file_formats::detect(out, &[]) == Some(craft_file_formats::Format::Jpeg);
    let bytes = if jpeg { img.to_jpeg(90) } else { img.to_png() };
    designcraft_engine::atomic::write_atomic(std::path::Path::new(out), &bytes).map_err(|e| format!("{out}: {e}"))?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!("wrote {out} ({}×{}, {ms:.1} ms, {} glyphs)", img.width, img.height, r.stats.glyphs);
    wrote(json!({"wrote": out, "width": img.width, "height": img.height, "ms": ms, "glyphs": r.stats.glyphs}));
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
fn wrote(result: Value) {
    outln!("{}", serde_json::to_string(&result).unwrap_or_default());
}

/// `describe ID`: one command's documentation.
fn describe(id: Option<&str>) -> Result<(), String> {
    let id = id.ok_or("usage: designcraft-cli describe COMMAND")?;
    let s = Session::new();
    let all = serde_json::to_value(s.commands()).map_err(|e| e.to_string())?;
    let c = all.as_array().and_then(|a| a.iter().find(|c| c["id"] == id)).ok_or_else(|| {
        let near: Vec<String> = all
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["id"].as_str())
            .filter(|c| c.split('.').next() == id.split('.').next())
            .map(str::to_string)
            .collect();
        format!("no command `{id}`{}", if near.is_empty() { String::new() } else { format!(" (similar: {})", near.join(", ")) })
    })?;
    // Enablement depends on a live document and selection: not meaningful here.
    let mut c = c.clone();
    if let Some(o) = c.as_object_mut() {
        o.remove("enabled");
        o.remove("disabled_reason");
    }
    outln!("{}", serde_json::to_string_pretty(&c).unwrap_or_default());
    Ok(())
}

/// `script`: run a command script headless (or in the running app with `--connect`).
fn script(args: &[String]) -> Result<(), String> {
    use designcraft_mcp::{Backend, Headless, Remote, control_addr};
    let mut file: Option<String> = None;
    let mut setup: Vec<(String, Value)> = Vec::new();
    let mut connect: Option<String> = None;
    let mut save: Option<String> = None;
    let mut export: Vec<(Export, String)> = Vec::new();
    let mut keep_going = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || value(a, it.next());
        match a.as_str() {
            "--in" => {
                let p = val()?;
                let cmd = if craft_file_formats::detect(&p, &[]) == Some(craft_file_formats::Format::Idml) { "file.openIdml" } else { "file.open" };
                setup.push((cmd.into(), json!({"path": p})));
            }
            "--sample" => setup.push(("file.newSample".into(), json!({}))),
            "--connect" => connect = Some(val()?),
            "--save" => save = Some(val()?),
            "--export" => {
                let out = val()?;
                export.push((Export::of(&out)?, out));
            }
            "--keep-going" => keep_going = true,
            "--help" | "-h" => {
                outln!("{SCRIPT_HELP}");
                return Ok(());
            }
            f if !f.starts_with("--") && file.is_none() => file = Some(f.to_string()),
            other => return Err(format!("unknown script option `{other}`")),
        }
    }
    let text = match file.as_deref() {
        None | Some("-") => {
            let mut t = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut t).map_err(|e| e.to_string())?;
            t
        }
        Some(f) => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?,
    };
    let steps = designcraft_engine::script::parse(&text)?;
    let mut backend: Box<dyn Backend> = match &connect {
        Some(c) => {
            let addr = control_addr(c);
            Box::new(
                Remote::connect(&addr)
                    .map_err(|e| format!("cannot connect to the DesignCraft app at {addr}: {e} (start it with `designcraft --control PORT`)"))?,
            )
        }
        None => Box::new(Headless::with_document()),
    };
    let b = &mut *backend;
    let exec = |b: &mut dyn Backend, id: &str, p: Value| b.call("engine.execute", json!({"command": id, "params": p}));
    for (c, p) in &setup {
        exec(b, c, p.clone())?;
    }
    let report = if keep_going {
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
        if let Some(out) = &save {
            exec(b, "file.saveAs", json!({"path": out}))?;
        }
        for (kind, out) in &export {
            let p = json!({"path": out});
            let r = match kind {
                // PNG / JPEG of the first page.
                Export::Image => b.call("app.export", p)?,
                Export::Pdf => exec(b, "file.exportPdf", p)?,
                // A copy: the document in the app stays the file it is (`--save` is Save As).
                Export::Document => exec(b, "file.saveACopy", p)?,
                Export::Pptx => exec(b, "file.exportPptx", p)?,
                Export::Command(cmd) => exec(b, cmd, p)?,
            };
            // What the export itself reports (effects rasterised, transparency flattened…) goes
            // to stderr, as `run --export` prints it: the report on stdout covers only the steps.
            for w in r["warnings"].as_array().into_iter().flatten() {
                eprintln!("warning: {}", w.as_str().unwrap_or_default());
            }
        }
    }
    outln!("{}", serde_json::to_string_pretty(&report.to_json()).unwrap_or_default());
    match report.failed {
        Some((i, c, e)) => Err(format!("step {i} ({c}) failed: {e}")),
        None => Ok(()),
    }
}

/// `app`: one command or control-channel method in the running app.
fn app(args: &[String]) -> Result<(), String> {
    use designcraft_mcp::{Backend, Remote, control_addr};
    let mut port = "7979".to_string();
    let mut method: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" | "--connect" => port = it.next().cloned().ok_or("--port needs a value")?,
            "--method" => method = Some(it.next().cloned().ok_or("--method needs a value")?),
            _ => rest.push(a.clone()),
        }
    }
    let addr = control_addr(&port);
    let mut r = Remote::connect(&addr)
        .map_err(|e| format!("cannot connect to the DesignCraft app at {addr}: {e} (start it with `designcraft --control {port}`)"))?;
    let json_arg =
        |s: Option<&String>| -> Result<Value, String> { s.map_or(Ok(json!({})), |t| serde_json::from_str(t).map_err(|e| format!("bad JSON: {e}"))) };
    let out = match method {
        Some(m) => r.call(&m, json_arg(rest.first())?)?,
        None => {
            let cmd = rest.first().ok_or("usage: designcraft-cli app [--port PORT] COMMAND [JSON]")?;
            r.call("engine.execute", json!({"command": cmd, "params": json_arg(rest.get(1))?}))?
        }
    };
    outln!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    Ok(())
}
