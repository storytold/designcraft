//! Which trap preset each page of the active document uses: assign one to a range of pages, and
//! list the pages, or the parts of a sheet, with what they are trapped with.

use std::sync::Arc;

use designcraft_doc::page_range::PageNumbering;
use designcraft_doc::{Document, Page};
use serde_json::{Value, json};

use super::{assignable, warn};
use crate::cmd::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::trapping::{self, Effective, Fault};
use crate::{Result, Session};

const ASSIGN: &str = "trap.assign";
const SHEET: &str = "trap.sheet";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "trap.assign",
            "Assign Trap Preset",
            [],
            None,
            "{preset: name, pages?: \"all\" or a range such as \"2-4, 6, 12-\" (default \"all\"), pageNumbering?: section|absolute = section (`section` reads page numbers as the page box shows them, `absolute` as positions)} → {preset, pages: [1-based positions], warnings?}: the pages use that trap preset of the document. `[Default]` takes their assignment away; `[No Trap Preset]` leaves them untrapped. Parent pages have no trap preset",
            has_doc,
            assign
        ),
        cmd!(query "trap.assignments", "Trap Assignments", [], None,
        "{} → [{page: 1-based position, label: the page's name, preset: the assigned name, or null, effective: the preset used, trapped: bool, missing?: true (the document has no preset of the assigned name), unreadable?: true (it has one that this version can't read), defaultUnreadable?: true (the page uses `[Default]`, and this version can't read the document's own settings for it, so the built-in ones apply), warning?}], one per document page. A page without an assignment, or whose preset is missing or unreadable, uses `[Default]`",
        has_doc, |s, _| {
            let doc = &s.doc()?.doc;
            Ok(Value::Array(doc.pages().map(|(abs, _, page)| {
                let effective = trapping::effective(doc, page);
                let mut row = json!({
                    "page": abs + 1,
                    "label": doc.page_name(abs),
                    "preset": trapping::assigned(page),
                    "effective": effective.preset,
                    "trapped": effective.trapped(),
                });
                add_fault(&mut row, &effective);
                let default_unreadable = effective.default_unreadable.then(|| trapping::DEFAULT_UNREADABLE.to_owned());
                let warnings: Vec<String> = trapping::warning(abs + 1, page, &effective).into_iter().chain(default_unreadable).collect();
                if !warnings.is_empty() {
                    row["warning"] = json!(warnings.join("; "));
                }
                row
            }).collect()))
        }),
        cmd!(query "trap.sheet", "Trap Areas of a Sheet", [], None,
        "{spread: 0-based index} → [{page: 1-based position, rect: [x, y, width, height] (pt, in the spread), preset: the preset used, trapped: bool, missing?: true, unreadable?: true, defaultUnreadable?: true (as in trap.assignments)}]: the parts of the spread's sheet, left to right, that its pages' trap presets govern. Together they cover the pages, the bleed and the slug; two pages meet at the spine",
        has_doc, |s, p| {
            let doc = &s.doc()?.doc;
            let spread = p.get("spread").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(SHEET, "`spread`: a 0-based index"))?;
            if spread >= doc.spreads.len() {
                return Err(bad(SHEET, format!("no spread {spread}")));
            }
            Ok(Value::Array(trapping::sheet_areas(doc, spread).iter().map(|area| {
                let r = area.rect;
                let mut row = json!({
                    "page": area.page,
                    "rect": [r.x0, r.y0, r.width(), r.height()],
                    "preset": area.effective.preset,
                    "trapped": area.effective.trapped(),
                });
                add_fault(&mut row, &area.effective);
                row
            }).collect()))
        }),
    ]
}

fn add_fault(row: &mut Value, effective: &Effective) {
    match effective.fault {
        Some(Fault::Missing) => row["missing"] = json!(true),
        Some(Fault::Unreadable) => row["unreadable"] = json!(true),
        None => {}
    }
    if effective.default_unreadable {
        row["defaultUnreadable"] = json!(true);
    }
}

/// The 0-based pages `p` names in `doc`, ascending.
fn pages_param(doc: &Document, p: &Value) -> Result<Vec<usize>> {
    let numbering = match p.get("pageNumbering") {
        None | Some(Value::Null) => PageNumbering::Section,
        Some(Value::String(v)) if v == "section" => PageNumbering::Section,
        Some(Value::String(v)) if v == "absolute" => PageNumbering::Absolute,
        Some(_) => return Err(bad(ASSIGN, "`pageNumbering`: absolute or section")),
    };
    let text = match p.get("pages") {
        None | Some(Value::Null) => "all",
        Some(Value::String(text)) => text,
        Some(_) => return Err(bad(ASSIGN, "`pages`: \"all\" or a page range such as \"2-4, 6\"")),
    };
    trapping::named_pages(doc, text, numbering).map_err(|e| bad(ASSIGN, e))
}

fn assign(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = &s.doc()?.doc;
    let preset = assignable(doc, ASSIGN, str_param(p, "preset").ok_or_else(|| bad(ASSIGN, "`preset` names a trap preset"))?)?;
    let pages = pages_param(doc, p)?;
    // An assignment that changes nothing is no undo step.
    let changes = |page: &Page| page.trap_preset.as_deref() != trapping::stored_name(&preset);
    let changed: Vec<(usize, usize)> = pages.iter().filter(|&&abs| doc.page(abs).is_some_and(changes)).filter_map(|&abs| doc.page_loc(abs)).collect();
    if !changed.is_empty() {
        s.edit(|d, _| {
            for &(si, pi) in &changed {
                if let Some(page) = d.spreads.get_mut(si).and_then(|sp| Arc::make_mut(sp).pages.get_mut(pi)) {
                    trapping::assign(page, &preset);
                }
            }
            Ok(())
        })?;
    }
    let mut result = json!({"preset": preset, "pages": pages.iter().map(|abs| abs + 1).collect::<Vec<_>>()});
    if !trapping::AVAILABLE {
        warn(&mut result, trapping::ASSIGNED_UNAVAILABLE.to_owned());
    }
    Ok(result)
}
