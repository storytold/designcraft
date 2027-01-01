//! `preflight.report`: the active document's preflight as a text or PDF file.

use serde_json::{Value, json};

use super::report::{Format, Found, Part, Report, profile_fact, scope_facts, utc};
use super::{full_check, in_open_book, on_pages, request};
use crate::cmd::{CommandSpec, bad, base64_encode, cmd, export, has_doc, package, str_param};
use crate::{Result, Session};

const CMD: &str = "preflight.report";

pub(super) fn spec() -> CommandSpec {
    cmd!(noundo "preflight.report", "Save Preflight Report…", [], None,
        "{format?: txt|pdf (default: by the extension of `path`, else txt), path?, pages?: \"1-8, 3\", pageNumbering?: absolute|section, profile?: name, layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool (as in preflight.run)} → {path, bytes}, or {base64, fileName} without `path`: checks the document and writes what was found, by category and kind, with the cause and the fix of each kind. It lists every issue, whatever the row limit, and runs whether or not live preflight is on",
        has_doc, save)
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(CMD, "`path` is a file's path"))?),
    };
    let format = match p.get("format") {
        None | Some(Value::Null) => {
            let extension = path.and_then(|path| std::path::Path::new(path).extension()).and_then(|e| e.to_str());
            extension.and_then(|e| Format::from_id(&e.to_ascii_lowercase())).unwrap_or(Format::Text)
        }
        Some(v) => v.as_str().and_then(Format::from_id).ok_or_else(|| bad(CMD, "`format`: txt or pdf"))?,
    };
    let report = report(s, p)?;
    let bytes = report.bytes(format)?;
    match path {
        Some(path) => {
            export::write_file(path, &bytes)?;
            Ok(json!({"path": path, "bytes": bytes.len()}))
        }
        None => {
            let title = package::safe_component(&s.doc()?.doc.title, "Untitled");
            Ok(json!({"base64": base64_encode(&bytes), "fileName": format!("{title} preflight.{}", format.id())}))
        }
    }
}

/// Checks the active document as `p` asks and says what was found.
fn report(s: &mut Session, p: &Value) -> Result<Report> {
    let (used, scope, pages) = request(s, CMD, p)?;
    let mut issues = full_check(s, &used.profile, scope)?;
    let in_book = in_open_book(s);
    let st = s.doc()?;
    if let Some(pages) = &pages {
        issues = on_pages(&st.doc, &s.cache, issues, pages);
    }
    let found = Found::new(&st.doc, issues, in_book, |page| s.page_label(page));
    let fact = |name: &str, value: String| (name.to_owned(), value);
    let mut facts =
        vec![fact("Document", st.title()), fact("File", st.path.clone().unwrap_or_else(|| "unsaved".into())), fact("Profile", profile_fact(&used))];
    facts.extend(utc(designcraft_doc::vars::now()).map(|time| fact("Checked", time)));
    facts.extend(scope_facts(scope, pages.and(str_param(p, "pages"))));
    let (errors, warnings) = found.counts();
    let mut statistics =
        vec![fact("Pages", st.doc.page_count().to_string()), fact("Errors", errors.to_string()), fact("Warnings", warnings.to_string())];
    statistics.extend(found.by_category().into_iter().map(|(label, n)| fact(label, n.to_string())));
    Ok(Report { title: "Preflight report".into(), facts, statistics, parts: vec![Part { found: Some(found), ..Part::default() }] })
}
