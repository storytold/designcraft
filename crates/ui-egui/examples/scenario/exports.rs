//! Readers for exported files, run by the runner itself: an entry of a ZIP package (EPUB, IDML,
//! DOCX) and the text of a PDF. Export steps write under the run's output folder (`$out`).

use crate::driver::NOT_SCRIPTABLE;
use serde_json::{Value, json};
use std::io::Read;

/// Most bytes of one entry read as text.
const MAX_ENTRY: u64 = 16 << 20;

/// `zip_entry {path, entry?}`: the text of the entry named `entry`, or else of the only entry whose
/// name ends with it (`"chapter-1.xhtml"`); without `entry`, the list of entry names.
pub fn zip_entry(p: &Value) -> Result<Value, String> {
    let path = p.get("path").and_then(Value::as_str).ok_or("zip_entry needs params.path")?;
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut z = zip::ZipArchive::new(file).map_err(|e| format!("{path}: {e}"))?;
    let names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
    let Some(want) = p.get("entry").and_then(Value::as_str) else {
        let mut names = names;
        names.sort();
        return Ok(json!(names));
    };
    let name = if names.iter().any(|n| n == want) {
        want.to_string()
    } else {
        let hits: Vec<&String> = names.iter().filter(|n| n.ends_with(want)).collect();
        match hits[..] {
            [one] => one.clone(),
            [] => return Err(format!("{path} has no entry {want} (entries: {})", names.join(", "))),
            _ => {
                return Err(format!(
                    "{path}: more than one entry ends with {want}: {}",
                    hits.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                ));
            }
        }
    };
    let entry = z.by_name(&name).map_err(|e| format!("{path} {name}: {e}"))?;
    let mut bytes = Vec::new();
    entry.take(MAX_ENTRY).read_to_end(&mut bytes).map_err(|e| format!("{path} {name}: {e}"))?;
    Ok(json!(String::from_utf8_lossy(&bytes)))
}

/// `pdf_text {path, page?}`: the PDF's text laid out as on the page (`pdftotext -layout`), of one
/// page when `page` (1-based) is given. Not scriptable where pdftotext (poppler) is missing.
pub fn pdf_text(p: &Value) -> Result<Value, String> {
    let path = p.get("path").and_then(Value::as_str).ok_or("pdf_text needs params.path")?;
    let mut cmd = std::process::Command::new("pdftotext");
    cmd.arg("-layout").arg("-enc").arg("UTF-8");
    if let Some(page) = p.get("page") {
        let n = page.as_u64().filter(|n| *n >= 1).ok_or("pdf_text: page is a 1-based page number")?;
        cmd.arg("-f").arg(n.to_string()).arg("-l").arg(n.to_string());
    }
    let out = match cmd.arg(path).arg("-").output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("{NOT_SCRIPTABLE}: pdf_text needs pdftotext (poppler-utils), which is not installed"));
        }
        Err(e) => return Err(format!("pdftotext: {e}")),
    };
    if !out.status.success() {
        return Err(format!("pdftotext {path}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(json!(String::from_utf8_lossy(&out.stdout)))
}
