//! Headless IDML to PNG and PDF rendering.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod analysis;
mod batch;
mod fonts;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const MAX_FILE: u64 = 256 * 1024 * 1024;
const USAGE: &str = "usage: idml-render --in FILE.idml [--png-dir DIR] [--pdf FILE.pdf] [--analysis FILE.json] [--font-dir DIR] [--fallback-font FAMILY] [--scale PIXELS_PER_POINT]\n       idml-render --in-dir DIR --analysis-dir DIR [--font-dir DIR] [--fallback-font FAMILY]";

enum Job {
    File(Options),
    Batch(batch::Options),
}

impl Job {
    fn run(self) -> Result<(), String> {
        match self {
            Self::File(opts) => run(opts),
            Self::Batch(opts) => batch::run(opts),
        }
    }
}

struct Options {
    input: PathBuf,
    png_dir: Option<PathBuf>,
    pdf: Option<PathBuf>,
    analysis: Option<PathBuf>,
    fallback: Option<String>,
    font_dir: Option<PathBuf>,
    scale: f64,
}

fn options(args: impl IntoIterator<Item = String>) -> Result<Job, String> {
    let mut input = None;
    let mut input_dir = None;
    let mut analysis_dir = None;
    let mut png_dir = None;
    let mut pdf = None;
    let mut analysis = None;
    let mut fallback = None;
    let mut font_dir = None;
    let mut scale = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            return Err(USAGE.into());
        }
        let value = args.next().filter(|v| !v.starts_with("--")).ok_or_else(|| format!("{arg}: missing value\n{USAGE}"))?;
        match arg.as_str() {
            "--in" => input = Some(PathBuf::from(value)),
            "--in-dir" => input_dir = Some(PathBuf::from(value)),
            "--analysis-dir" => analysis_dir = Some(PathBuf::from(value)),
            "--png-dir" => png_dir = Some(PathBuf::from(value)),
            "--pdf" => pdf = Some(PathBuf::from(value)),
            "--analysis" => analysis = Some(PathBuf::from(value)),
            "--fallback-font" => fallback = Some(value),
            "--font-dir" => font_dir = Some(PathBuf::from(value)),
            "--scale" => scale = Some(value.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).ok_or("--scale must be positive and finite")?),
            _ => return Err(format!("unknown option {arg}\n{USAGE}")),
        }
    }
    if let Some(input_dir) = input_dir {
        if input.is_some() || png_dir.is_some() || pdf.is_some() || analysis.is_some() || scale.is_some() {
            return Err(format!("--in-dir cannot be combined with --in, --png-dir, --pdf, --analysis or --scale\n{USAGE}"));
        }
        let analysis_dir = analysis_dir.ok_or_else(|| format!("--in-dir requires --analysis-dir\n{USAGE}"))?;
        return Ok(Job::Batch(batch::Options { input_dir, analysis_dir, fallback, font_dir }));
    }
    if analysis_dir.is_some() {
        return Err(format!("--analysis-dir requires --in-dir\n{USAGE}"));
    }
    let input = input.ok_or_else(|| format!("missing --in or --in-dir\n{USAGE}"))?;
    if png_dir.is_none() && pdf.is_none() && analysis.is_none() {
        return Err(format!("choose --png-dir, --pdf or --analysis\n{USAGE}"));
    }
    Ok(Job::File(Options { input, png_dir, pdf, analysis, fallback, font_dir, scale: scale.unwrap_or(1.0) }))
}

fn read_capped(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(format!("{}: not a file", path.display()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(format!("{}: file exceeds 256 MiB", path.display()));
    }
    Ok(bytes)
}

/// Packaged links are resolved only beneath the IDML folder, including through symlinks.
fn read_link(root: &Path, link: &str) -> Option<Vec<u8>> {
    if link.len() > 128 * 1024 {
        return None;
    }
    let parts: Vec<_> = link.split(['/', '\\']).filter(|v| !v.is_empty()).collect();
    let valid = |part: &&str| *part != "." && *part != ".." && !part.contains(':');
    let name = parts.last().filter(|part| valid(part))?;
    let mut candidates = vec![root.join("Links").join(name), root.join(name)];
    if let Some(index) = parts.iter().rposition(|part| part.eq_ignore_ascii_case("Links")) {
        let suffix = parts.get(index + 1..)?;
        if !suffix.is_empty() && suffix.iter().all(valid) {
            candidates.insert(0, suffix.iter().fold(root.join("Links"), |path, part| path.join(part)));
        }
    }
    for candidate in candidates {
        let Ok(path) = candidate.canonicalize() else { continue };
        if !path.starts_with(root) {
            continue;
        }
        if let Ok(bytes) = read_capped(&path) {
            return Some(bytes);
        }
    }
    None
}

fn run(opts: Options) -> Result<(), String> {
    if let Some(folder) = &opts.font_dir {
        let added = designcraft_fonts::FontDb::global().load_external_fonts(folder, &|_| Ok(()))?;
        eprintln!("external fonts: {added} faces loaded from {}", folder.display());
    }
    let path = opts.input.canonicalize().map_err(|e| format!("{}: {e}", opts.input.display()))?;
    for output in [&opts.pdf, &opts.analysis].into_iter().flatten() {
        if output.canonicalize().ok().is_some_and(|p| p == path) {
            return Err("output must not overwrite the input document".into());
        }
    }
    if let (Some(pdf), Some(analysis)) = (&opts.pdf, &opts.analysis)
        && output_path(pdf)? == output_path(analysis)?
    {
        return Err("PDF and analysis outputs must use different paths".into());
    }
    let root = path.parent().ok_or("input has no parent directory")?;
    let bytes = read_capped(&path)?;
    let missing = std::cell::RefCell::new(std::collections::BTreeSet::new());
    let imported = designcraft_idml::import_idml_report(&bytes, &|link| {
        let data = read_link(root, link);
        if data.is_none() {
            missing.borrow_mut().insert(link.to_string());
        }
        data
    })
    .map_err(|e| e.to_string())?;
    let mut warnings = imported.warnings;
    warnings.extend(missing.into_inner().into_iter().map(|link| format!("linked image not found: {link}")));
    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    let mut doc = imported.document;
    let font_folder = std::fs::read_dir(root)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .find(|entry| entry.file_name().to_str().is_some_and(|name| name.eq_ignore_ascii_case("Document Fonts")) && entry.path().is_dir())
        .map(|entry| entry.path())
        .unwrap_or_else(|| root.join("Document Fonts"));
    let loaded = designcraft_fonts::FontDb::global().load_document_fonts(&font_folder, &|p| {
        let canonical = p.canonicalize().map_err(|e| e.to_string())?;
        if canonical.starts_with(root) { Ok(()) } else { Err("font path is outside the document folder".into()) }
    });
    doc.font_scope = loaded.scope;
    for warning in loaded.skipped {
        eprintln!("warning: document fonts: {warning}");
        warnings.push(format!("document fonts: {warning}"));
    }
    // Capture original formats before replace_missing mutates styles and character runs.
    let mut analysis = opts.analysis.as_ref().map(|_| analysis::extract(&doc, &imported.story_ids)).transpose()?;
    let fallback = opts.fallback.or_else(|| {
        let fonts = designcraft_fonts::FontDb::global().scoped(doc.font_scope);
        ["Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK KR", "Noto Sans KR", "Source Han Sans K"]
            .into_iter()
            .find(|family| fonts.has_family(family))
            .map(str::to_string)
    });
    let mut substitutions = Vec::new();
    if let Some(family) = &fallback {
        for original in fonts::replace_missing(&mut doc, family)? {
            eprintln!("warning: replaced missing font {original} with {family}");
            substitutions.push((original, family.clone()));
        }
    } else {
        eprintln!("warning: no Korean sans fallback is installed; missing fonts may render incorrectly");
    }
    let cache = designcraft_compose::Cache::new();
    if let Some(report) = &mut analysis {
        report.measure(&doc, &cache, &substitutions, warnings)?;
    }
    for story in doc.stories.values() {
        let Some(frame) = story.frames.last() else { continue };
        if !doc.find(*frame).is_some_and(|location| matches!(location.spread, designcraft_doc::SpreadRef::Doc(_))) {
            continue;
        }
        let composed = cache.get(&doc, story.id, None);
        if let Some(start) = composed.overset_at.filter(|_| composed.is_overset()) {
            let count = story.text.get(start..).map_or(0, |text| text.chars().count());
            if count > 0 {
                eprintln!("warning: {count} character(s) in frame {} do not fit", frame.0);
            }
        }
    }
    if let Some(dir) = opts.png_dir {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut renderer = designcraft_render::Renderer::new();
        for page in 0..doc.page_count() {
            let image = renderer
                .render_page(&doc, &cache, page, opts.scale, true, &designcraft_render::RenderOptions { printing_only: true, ..Default::default() })
                .ok_or_else(|| format!("page {} cannot be rendered at this scale", page + 1))?;
            let out = dir.join(format!("page-{:03}.png", page + 1));
            craft_atomic::atomic_write(&out, &image.to_png()).map_err(|e| format!("{}: {e}", out.display()))?;
            eprintln!("wrote {} ({}x{})", out.display(), image.width, image.height);
        }
    }
    if let Some(path) = opts.pdf {
        let report = designcraft_pdf::export_pdf_with_report(&doc, &cache, &Default::default()).map_err(|e| e.to_string())?;
        craft_atomic::atomic_write(&path, &report.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("wrote {} ({} pages)", path.display(), report.pages);
        for warning in report.warnings {
            eprintln!("warning: {warning}");
        }
    }
    if let (Some(path), Some(report)) = (opts.analysis, analysis) {
        let bytes = report.to_json()?;
        craft_atomic::atomic_write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("wrote {} ({} format candidates)", path.display(), report.candidates.len());
    }
    Ok(())
}

/// Resolve existing aliases, or the parent of an output that has not been created yet.
fn output_path(path: &Path) -> Result<PathBuf, String> {
    if let Ok(path) = path.canonicalize() {
        return Ok(path);
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let parent = parent.canonicalize().map_err(|e| format!("{}: {e}", parent.display()))?;
    Ok(parent.join(path.file_name().ok_or("output has no file name")?))
}

fn main() -> ExitCode {
    match std::panic::catch_unwind(|| {
        let args = std::env::args_os()
            .skip(1)
            .map(|arg| arg.into_string().map_err(|_| "arguments must be valid Unicode".to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        if args.iter().any(|arg| arg == "--help" || arg == "-h") {
            use std::io::Write as _;
            return writeln!(std::io::stdout(), "{USAGE}").map_err(|e| e.to_string());
        }
        options(args).and_then(Job::run)
    }) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(error)) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
        Err(_) => {
            eprintln!("rendering stopped unexpectedly");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_scale_is_rejected() {
        for value in ["0", "-1", "NaN", "inf"] {
            let args = ["--in", "in.idml", "--png-dir", "out", "--scale", value].map(str::to_string);
            assert!(options(args).is_err(), "{value}");
        }
    }

    #[test]
    fn batch_options_require_an_output_directory_and_reject_single_file_options() {
        assert!(matches!(options(["--in-dir", "input", "--analysis-dir", "output"].map(str::to_string)), Ok(Job::Batch(_))));
        for args in [
            vec!["--in-dir", "input"],
            vec!["--in", "input.idml", "--analysis-dir", "output"],
            vec!["--in-dir", "input", "--analysis-dir", "output", "--in", "input.idml"],
            vec!["--in-dir", "input", "--analysis-dir", "output", "--analysis", "file.json"],
            vec!["--in-dir", "input", "--analysis-dir", "output", "--png-dir", "pages"],
            vec!["--in-dir", "input", "--analysis-dir", "output", "--pdf", "file.pdf"],
            vec!["--in-dir", "input", "--analysis-dir", "output", "--scale", "1"],
        ] {
            assert!(options(args.into_iter().map(str::to_string)).is_err());
        }
    }

    #[test]
    fn links_find_packaged_subfolders_and_ignore_external_symlinks() {
        let root = std::env::temp_dir().join(format!("idml-links-{}", std::process::id()));
        let nested = root.join("Links").join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("image.jpg"), b"image").unwrap();
        let root = root.canonicalize().unwrap();
        assert_eq!(read_link(&root, "/old/Links/nested/image.jpg"), Some(b"image".to_vec()));
        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("idml-outside-{}", std::process::id()));
            std::fs::write(&outside, b"outside").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("Links").join("outside.jpg")).unwrap();
            assert!(read_link(&root, "outside.jpg").is_none());
            std::fs::remove_file(outside).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
