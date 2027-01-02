//! File › Print Booklet: `file.printBooklet`'s options, its plan (`file.bookletPlan`) and the PDF or
//! print job it makes of the plan. The planning itself is `designcraft_pdf::plan_booklet`.

use designcraft_doc::page_range::resolve_page_range;
use designcraft_doc::{Document, OutputKind};
use designcraft_pdf::{
    Binding, BookletConflict, BookletKind, BookletOptions, BookletPart, BookletPlan, ConflictCode, ConflictLevel, Face, MAX_BOOKLET_PARTS, PdfError,
    PdfOptions, plan_booklet, with_printed_fields, with_white_paper, write_booklet,
};

use super::hidden::with_skipped;
use super::pdf::{options_for, pages_param};
use super::settings::{PER_JOB_KEYS, effective_params, keys, numbering};
use super::{EngineError, Result, Session, Value, bad, json, str_param};
use crate::cmd::print::color::ColorPlan;
use crate::cmd::print::{PageOrder, bool_opt, build_job};

pub(super) const ID: &str = "file.printBooklet";

/// The `file.print` keys about the pages or the sheets that a booklet takes.
const SHEET_KEYS: &[&str] = &["marks", "bleed", "output", "sequence", "reverseOrder", "printBlankPages", "layers", "nonPrinting", "guides"];
/// The `file.print` keys about the print job that a booklet takes, with `print: true`.
const JOB_KEYS: &[&str] = &["printer", "copies", "collate", "duplex", "colorMode", "grayscale", "media", "driverOptions", "dryRun"];
/// The `file.print` keys about the print job that a booklet takes only as its own parameters: a stored one was chosen for
/// single pages and is left out.
const GIVEN_JOB_KEYS: &[&str] = &["scaling"];
/// The other `file.print` keys a booklet takes, printed or not. It reads `paper` and `orientation` its own way, so `file.print`'s
/// stored ones are left out.
const OWN_KEYS: &[&str] = &["path", "pages", "pageNumbering", "title", "created", "preset", "useDocumentSettings", "paper", "orientation"];

/// Whether a booklet uses the stored `file.print` setting `key` with this `value`. The others can't stop it: a colour mode
/// that converts is one, as a booklet is written without its conversion.
pub(super) fn uses(key: &str, value: &Value, print: bool) -> bool {
    let converts = key == "colorMode" && !matches!(value.as_str(), Some("unchanged" | "gray"));
    !converts && (SHEET_KEYS.contains(&key) || (print && JOB_KEYS.contains(&key)))
}

/// What the parameters ask for, before the document's pages are planned.
struct Request {
    /// The parameters with the preset's or the document's settings under them, without the keys a
    /// booklet doesn't take.
    params: Value,
    opts: BookletOptions,
    order: PageOrder,
    print: bool,
    /// What the plan's conflicts don't say, about the parameters themselves.
    notes: Vec<BookletConflict>,
}

/// Of these, the one that has values only a booklet takes (`duplex: "auto"`).
const WIDER_KEYS: &[&str] = &["duplex"];

/// Whether `p` asks for the booklet to be printed; `print` with a `path` is refused.
fn print_requested(p: &Value) -> Result<bool> {
    let print = bool_opt(ID, p, "print", false)?;
    let path = match p.get("path") {
        None | Some(Value::Null) => false,
        Some(Value::String(_)) => true,
        Some(_) => return Err(bad(ID, "`path` must be a string")),
    };
    if print && path {
        return Err(bad(ID, "`path` and `print` can't be combined"));
    }
    if !print && let Some(k) = JOB_KEYS.iter().chain(GIVEN_JOB_KEYS).find(|k| given(p, k)) {
        return Err(bad(ID, format!("`{k}` is for printing: add `print: true`")));
    }
    Ok(print)
}

/// Whether `p` has `key` with a value: null is a key left out.
fn given(p: &Value, key: &str) -> bool {
    p.get(key).is_some_and(|v| !v.is_null())
}

fn request(s: &Session, p: &Value) -> Result<Request> {
    let takes = |k: &str| [SHEET_KEYS, JOB_KEYS, GIVEN_JOB_KEYS, OWN_KEYS].iter().any(|keys| keys.contains(&k));
    let of_print = |k: &str| keys(OutputKind::Print).contains(&k) || PER_JOB_KEYS.contains(&k);
    if let Some(k) = p.as_object().into_iter().flat_map(|m| m.keys()).find(|k| given(p, k) && of_print(k) && !takes(k)) {
        return Err(bad(ID, format!("`{k}` doesn't apply to a booklet")));
    }
    let print = print_requested(p)?;
    let doc = &s.doc()?.doc;
    let parts = parts_param(doc, p)?;

    // The keys this command reads as `file.print` does, to be judged and merged with the stored ones as that command's. The
    // others are this command's alone: a stored setting of the same name gives way to one, and `file.print` never sees it.
    let as_print = |k: &str| (SHEET_KEYS.contains(&k) || JOB_KEYS.contains(&k)) && !WIDER_KEYS.contains(&k);
    let source = |k: &str| matches!(k, "preset" | "useDocumentSettings");
    let mut shared = p.as_object().cloned().unwrap_or_default();
    // Page ranges are read above, part by part.
    shared.remove("pages");
    shared.remove("pageNumbering");
    let mut own = serde_json::Map::new();
    for (k, v) in shared.iter_mut().filter(|(k, _)| !as_print(k) && !source(k)) {
        own.insert(k.clone(), v.take());
    }
    let mut params = effective_params(s, ID, OutputKind::Print, &Value::Object(shared))?;
    let mut notes = Vec::new();
    if let Some(m) = params.as_object_mut() {
        m.extend(own);
        let mut dropped = Vec::new();
        m.retain(|k, v| {
            let used = given(p, k) || uses(k, v, print);
            if !used && !v.is_null() {
                dropped.push(format!("`{k}`"));
            }
            used
        });
        if !dropped.is_empty() {
            let from = if given(p, "preset") { "the preset" } else { "the document's print settings" };
            notes.push(BookletConflict::warning(ConflictCode::OptionIgnored, format!("left out of the booklet: {} from {from}", dropped.join(", "))));
        }
    }
    let p = &params;
    // A booklet takes no colour handling: DesignCraft converts what `output` or grey asks for.
    let colors = ColorPlan::parse(ID, p)?;
    if print {
        let said = colors.warnings().into_iter().filter(|w| Some(*w) != colors.idle_destination());
        notes.extend(said.map(|w| BookletConflict::warning(ConflictCode::Colors, w)));
    }
    notes.extend(colors.idle_destination().map(|w| BookletConflict::warning(ConflictCode::OptionIgnored, w)));

    let kind = match p.get("type") {
        None | Some(Value::Null) => BookletKind::default(),
        Some(v) => {
            let name = v.as_str().ok_or_else(|| bad(ID, "`type` must be a string"))?;
            BookletKind::parse(name)
                .ok_or_else(|| bad(ID, format!("unknown type `{name}` ({})", BookletKind::ALL.map(BookletKind::id).join(", "))))?
        }
    };
    let binding = match p.get("binding") {
        None | Some(Value::Null) => None,
        Some(Value::String(v)) if v == "left" => Some(Binding::Left),
        Some(Value::String(v)) if v == "right" => Some(Binding::Right),
        Some(Value::String(v)) => return Err(bad(ID, format!("unknown binding `{v}` (left, right)"))),
        Some(_) => return Err(bad(ID, "`binding` must be a string (left, right)")),
    };
    // A size that isn't a whole number is out of range like any other wrong size.
    let whole = |v: &Value| v.as_f64().filter(|n| n.fract() == 0.0 && (0.0..=1e6).contains(n)).map_or(0, |n| n as usize);
    let signature_size = p.get("signatureSize").filter(|v| !v.is_null()).map(whole);
    let auto_margins = bool_opt(ID, p, "autoMargins", true)?;
    let margins = margins_param(p)?;
    if auto_margins && margins.is_some() {
        notes.push(BookletConflict::warning(ConflictCode::OptionIgnored, "`margins` has no effect with automatic margins: add `autoMargins: false`"));
    }
    let landscape = match p.get("orientation") {
        None | Some(Value::Null) => None,
        Some(Value::String(o)) if o == "landscape" => Some(true),
        Some(Value::String(o)) if o == "portrait" => Some(false),
        Some(Value::String(o)) => return Err(bad(ID, format!("unknown orientation `{o}` (portrait, landscape)"))),
        Some(o) => return Err(bad(ID, format!("`orientation`: \"portrait\" or \"landscape\", not {o}"))),
    };
    let paper = paper_param(p)?;
    if paper.is_none() && landscape.is_some() {
        notes.push(BookletConflict::warning(
            ConflictCode::OptionIgnored,
            "`orientation` has no effect without `paper`: the sheet is the printer spread's own size",
        ));
    }
    if print && paper.is_some() && !given(p, "media") {
        // Without a paper key the printer feeds its own paper, whatever size the sheets are.
        notes.push(BookletConflict::warning(
            ConflictCode::PrinterPaper,
            "the print job can't choose the paper: the printer uses its own paper setting, so set the same paper size on the printer",
        ));
    }
    let look: serde_json::Map<String, Value> = ["marks", "bleed", "output", "layers", "nonPrinting", "guides", "title", "created"]
        .into_iter()
        .filter_map(|k| Some((k.to_string(), p.get(k)?.clone())))
        .collect();
    let pdf = PdfOptions { pages: None, ..options_for(ID, &Value::Object(look), doc.page_count())? };
    let opts = BookletOptions {
        kind,
        parts,
        binding,
        signature_size,
        space_between: measure(p, "spaceBetween")?,
        bleed_between: measure(p, "bleedBetween")?,
        creep: measure(p, "creep")?,
        print_blank_spreads: bool_opt(ID, p, "printBlankSpreads", true)?,
        print_blank_pages: bool_opt(ID, p, "printBlankPages", true)?,
        margins: if auto_margins { None } else { Some(margins.unwrap_or_default()) },
        paper,
        landscape,
        scale_to_fit: bool_opt(ID, p, "scaleToFit", true)?,
        pdf,
    };
    let order = PageOrder::parse(ID, p, false)?;
    // Read where the job is sent; checked here for the plan too.
    bool_opt(ID, p, "dryRun", false)?;
    Ok(Request { opts, order, print, notes, params })
}

/// A length in points; 0 when left out.
fn measure(p: &Value, key: &str) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(0.0),
        Some(v) => v.as_f64().ok_or_else(|| bad(ID, format!("`{key}` must be a number of points, not {v}"))),
    }
}

/// The impositions `pages` asks for: a range string whose parts `;` separates, a list of such
/// strings, or a list or number of 1-based positions, which is one imposition. Empty parts are left
/// out. `None`, also for text with nothing in it: the whole document.
fn parts_param(doc: &Document, p: &Value) -> Result<Option<Vec<Vec<usize>>>> {
    let count = doc.page_count();
    let numbering = numbering(ID, p)?;
    let texts: Vec<&str> = match p.get("pages") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(t)) if t.trim().is_empty() => return Ok(None),
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(a)) if a.iter().any(Value::is_string) => a
            .iter()
            .map(|v| v.as_str().ok_or_else(|| bad(ID, format!("bad `pages` {v}: a list holds ranges or page numbers, not both"))))
            .collect::<Result<_>>()?,
        Some(_) => return Ok(Some(vec![pages_param(ID, p, count)?.unwrap_or_default()])),
    };
    let texts: Vec<&str> = texts.into_iter().flat_map(|t| t.split(';')).filter(|t| !t.trim().is_empty()).take(MAX_BOOKLET_PARTS + 1).collect();
    if texts.len() > MAX_BOOKLET_PARTS {
        return Err(bad(ID, format!("too many impositions (at most {MAX_BOOKLET_PARTS})")));
    }
    let part = |(i, text): (usize, &&str)| {
        resolve_page_range(Some(doc), text, count, numbering).map_err(|e| {
            let e = e.to_string();
            bad(ID, if texts.len() > 1 { format!("part {}: {e}", i + 1) } else { e })
        })
    };
    texts.iter().enumerate().map(part).collect::<Result<_>>().map(Some)
}

/// `margins`: `{top, bottom, left, right}`, a side left out being 0, or the four in that order.
fn margins_param(p: &Value) -> Result<Option<[f64; 4]>> {
    const SIDES: [&str; 4] = ["top", "bottom", "left", "right"];
    let wrong = || bad(ID, "`margins`: {top, bottom, left, right} or [top, bottom, left, right] in points");
    let mut out = [0.0; 4];
    match p.get("margins") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(m)) => {
            for (key, v) in m.iter().filter(|(_, v)| !v.is_null()) {
                let side = SIDES.iter().position(|s| s == key).ok_or_else(wrong)?;
                out[side] = v.as_f64().ok_or_else(wrong)?;
            }
        }
        Some(Value::Array(a)) if a.len() == 4 => {
            for (side, v) in out.iter_mut().zip(a) {
                *side = v.as_f64().ok_or_else(wrong)?;
            }
        }
        Some(_) => return Err(wrong()),
    }
    Ok(Some(out))
}

/// `paper`: a page-size preset name, or `[width, height]` in points.
fn paper_param(p: &Value) -> Result<Option<(f64, f64)>> {
    match p.get("paper") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            let preset = designcraft_doc::build::PRESETS
                .iter()
                .find(|x| x.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| bad(ID, format!("no paper size `{name}`")))?;
            Ok(Some((preset.width, preset.height)))
        }
        Some(v) => match v.as_array().map(|a| a.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()) {
            Some(Some(wh)) if wh.len() == 2 && wh.iter().all(|x| x.is_finite() && *x >= 1.0 && *x <= 14_400.0) => Ok(Some((wh[0], wh[1]))),
            _ => Err(bad(ID, "`paper`: a page-size preset name or [width, height] in points (1–14400)")),
        },
    }
}

/// The plan of `rq` on `doc`, whose text `cache` composes: the printer spreads that will be written, in order, with every
/// conflict.
fn plan(doc: &Document, cache: &designcraft_compose::Cache, rq: &Request) -> Result<BookletPlan> {
    let mut plan = plan_booklet(doc, cache, &rq.opts).map_err(|e| match e {
        PdfError::Unsupported(message) => bad(ID, message),
        e => bad(ID, e.to_string()),
    })?;
    if plan.refusal().is_none() {
        match rq.order.apply(None, plan.spreads.len()) {
            Ok(None) => {}
            Ok(Some(order)) => {
                let mut spreads: Vec<_> = std::mem::take(&mut plan.spreads).into_iter().map(Some).collect();
                plan.spreads = order.into_iter().filter_map(|i| spreads.get_mut(i)?.take()).collect();
            }
            Err(_) => {
                plan.spreads.clear();
                plan.conflicts.push(BookletConflict::error(ConflictCode::NoPages, "no printer spreads match `sequence`"));
            }
        }
    }
    plan.conflicts.extend(rq.notes.iter().cloned());
    let landscapes: Vec<bool> = plan.spreads.iter().filter_map(|sp| plan.parts.get(sp.part)).map(is_landscape).collect();
    if automatic_duplex(rq) == Some(true) && rq.print && landscapes.contains(&true) && landscapes.contains(&false) {
        let edge = if landscapes.first() == Some(&true) { "short" } else { "long" };
        plan.conflicts.push(BookletConflict::warning(
            ConflictCode::MixedSheets,
            format!("the parts have landscape and portrait sheets: two-sided printing turns them all on the {edge} edge; print them one by one"),
        ));
    }
    Ok(plan)
}

fn is_landscape(part: &BookletPart) -> bool {
    part.sheet_size.0 > part.sheet_size.1
}

/// Whether the job is two-sided when `duplex` is left out or "auto": yes, except for the odd or the
/// even printer spreads alone, which are one side of every sheet. `None` with any other `duplex`.
fn automatic_duplex(rq: &Request) -> Option<bool> {
    match rq.params.get("duplex") {
        None | Some(Value::Null) => {}
        Some(v) if v == "auto" => {}
        Some(_) => return None,
    }
    Some(!matches!(str_param(&rq.params, "sequence"), Some("odd" | "even")))
}

/// The print job `rq` asks for. Automatic two-sided printing ([`automatic_duplex`]) turns on the
/// short edge of a landscape sheet and the long edge of a portrait one.
fn job(rq: &Request, plan: &BookletPlan, title: String) -> Result<craft_print::Job> {
    let landscape = plan.spreads.first().and_then(|sp| plan.parts.get(sp.part)).is_some_and(is_landscape);
    let duplex = match automatic_duplex(rq) {
        None => return build_job(ID, &rq.params, title, craft_print::backend()),
        Some(false) => "off",
        Some(true) if landscape => "shortEdge",
        Some(true) => "longEdge",
    };
    build_job(ID, &crate::cmd::with_param(&rq.params, "duplex", json!(duplex)), title, craft_print::backend())
}

/// `file.bookletPlan`: what `file.printBooklet` would write for the same parameters, without
/// writing or printing. Refusals name this command.
pub(super) fn booklet_plan(s: &mut Session, p: &Value) -> Result<Value> {
    let planned = || {
        let rq = request(s, p)?;
        let st = s.doc()?;
        let mut plan = plan(with_printed_fields(&st.doc).as_ref().unwrap_or(&st.doc), &s.cache, &rq)?;
        if rq.print {
            job(&rq, &plan, st.doc.title.clone())?;
            if cfg!(target_arch = "wasm32") {
                plan.conflicts.push(BookletConflict::error(ConflictCode::PrintingUnavailable, NO_PRINTING));
            }
        }
        Ok(with_skipped(plan_json(&plan, rq.opts.kind), plan.skipped_hidden))
    };
    planned().map_err(|e| match e {
        EngineError::BadParams { cmd, msg } if cmd == ID => bad("file.bookletPlan", msg),
        e => e,
    })
}

const NO_PRINTING: &str = "printing isn't available on the web: export a PDF and print it";

/// How many spreads of part `i` the plan writes, after `sequence`.
fn written(plan: &BookletPlan, i: usize) -> usize {
    plan.spreads.iter().filter(|sp| sp.part == i).count()
}

fn parts_json(plan: &BookletPlan, kind: BookletKind) -> Value {
    let part = |(i, part): (usize, &BookletPart)| {
        let k = part.scale;
        json!({
            "part": part.number,
            "pages": part.pages.iter().map(|p| p + 1).collect::<Vec<_>>(),
            "type": kind.id(),
            "signatures": part.signatures,
            "sheets": part.sheets,
            "spreads": written(plan, i),
            "pageSize": [part.page_size.0, part.page_size.1],
            "trim": [part.trim.0 * k, part.trim.1 * k],
            "margins": part.margins.map(|m| m * k),
            "sheetSize": [part.sheet_size.0, part.sheet_size.1],
            "scale": k,
        })
    };
    plan.parts.iter().enumerate().map(part).collect()
}

fn plan_json(plan: &BookletPlan, kind: BookletKind) -> Value {
    let rect = |r: &designcraft_geom::Rect| json!([r.x0, r.y0, r.width(), r.height()]);
    let rects = |rects: &[designcraft_geom::Rect]| rects.iter().map(rect).collect::<Vec<_>>();
    let spreads: Vec<Value> = plan
        .spreads
        .iter()
        .enumerate()
        .map(|(index, sp)| {
            let part = plan.parts.get(sp.part);
            let scale = part.map_or(1.0, |part| part.scale);
            json!({
                "index": index,
                "part": part.map(|part| part.number),
                "signature": sp.signature,
                "sheet": sp.face.map(|_| sp.sheet),
                "face": sp.face.map(|face| if face == Face::Front { "front" } else { "back" }),
                "cells": sp.cells.iter().map(|cell| cell.map(|p| p + 1)).collect::<Vec<_>>(),
                "blank": sp.cells.iter().map(Option::is_none).collect::<Vec<_>>(),
                "shift": sp.shifts.iter().map(|x| x * scale).collect::<Vec<_>>(),
                "rects": rects(&sp.rects),
                "visible": sp.visible.iter().map(|page| page.as_ref().map(rect)).collect::<Vec<_>>(),
                "overflow": part.map(|part| rects(&part.overflow)).unwrap_or_default(),
            })
        })
        .collect();
    let conflicts: Vec<Value> = plan.conflicts.iter().map(|c| json!({"level": c.level.id(), "code": c.code.id(), "message": c.message})).collect();
    json!({"parts": parts_json(plan, kind), "spreads": spreads, "conflicts": conflicts})
}

pub(super) fn print_booklet(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    return print_booklet_with(s, p);
    #[cfg(not(target_arch = "wasm32"))]
    print_booklet_with(s, p, craft_print::submit)
}

fn print_booklet_with(
    s: &mut Session,
    p: &Value,
    #[cfg(not(target_arch = "wasm32"))] mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    let rq = request(s, p)?;
    let st = s.doc()?;
    let printed = with_printed_fields(&st.doc);
    let doc = printed.as_ref().unwrap_or(&st.doc);
    let white = with_white_paper(doc, rq.opts.pdf.standard);
    let doc = white.as_ref().unwrap_or(doc);
    let plan = plan(doc, &s.cache, &rq)?;
    if let Some(refusal) = plan.refusal() {
        return Err(bad(ID, refusal.message.clone()));
    }
    let job = if rq.print { Some(job(&rq, &plan, st.doc.title.clone())?) } else { None };
    #[cfg(target_arch = "wasm32")]
    if job.is_some() {
        return Err(bad(ID, NO_PRINTING));
    }
    #[cfg(not(target_arch = "wasm32"))]
    let dry_run = rq.print && bool_opt(ID, &rq.params, "dryRun", false)?;
    let written =
        write_booklet(&crate::cmd::interchange::with_pdf_boxes(doc), &s.cache, &rq.opts, &plan).map_err(|e| EngineError::Other(e.to_string()))?;
    let mut warnings = written.warnings;
    let pages = doc.visible_pages(rq.opts.parts.as_ref().map(|parts| parts.concat()).as_deref()).0;
    warnings.extend(super::cut_value_warnings(&st.doc, doc, &s.cache, &rq.opts.pdf, Some(&pages)));
    warnings.extend(plan.conflicts.iter().filter(|c| c.level != ConflictLevel::Error).map(|c| c.message.clone()));
    let booklet = json!({
        "sheets": written.pages,
        "parts": parts_json(&plan, rq.opts.kind),
        "signatures": plan.parts.iter().map(|part| part.signatures).sum::<usize>(),
        "warnings": warnings,
    });
    let mut out = with_skipped(booklet, plan.skipped_hidden);
    let bytes = written.bytes;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(mut job) = job {
        let mut bytes = bytes;
        if job.grayscale && !dry_run {
            bytes = crate::cmd::print::gray_pages(&bytes, &job.title, Default::default(), &[], &designcraft_pdf::RasterBudget::new(usize::MAX))
                .map_err(|e| bad(ID, e))?;
            // The pages are neutral now: the driver's grayscale request must not make the job refuse.
            job.grey_pages = true;
        }
        let command = craft_print::command_preview(&job).map_err(|e| bad(ID, e.to_string()))?;
        if !dry_run {
            submit(&bytes, &job).map_err(|e| bad(ID, e.to_string()))?;
        }
        out["printer"] = json!(job.printer);
        out["copies"] = json!(job.copies);
        out["bytes"] = json!(bytes.len());
        out["command"] = json!(command);
        return Ok(out);
    }
    out["bytes"] = json!(bytes.len());
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
            out["path"] = json!(path);
        }
        None => out["base64"] = json!(crate::cmd::file::base64_encode(&bytes)),
    }
    Ok(out)
}

/// Whether a printer spread of two of `doc`'s pages with `space_between` (a negative gap is none)
/// between them is wider than tall: the paper orientation a two-page booklet takes by default. Saddle
/// stitch has no gap. In a document of several page sizes, the largest width and height count, without
/// the pages on hidden spreads.
pub fn booklet_spread_is_landscape(doc: &Document, space_between: f64) -> bool {
    let (mut pw, mut ph) = (0.0f64, 0.0f64);
    for page in doc.spreads.iter().filter(|s| !s.hidden).flat_map(|s| &s.pages) {
        pw = pw.max(page.width);
        ph = ph.max(page.height);
    }
    2.0 * pw + space_between.max(0.0) > ph
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn booklet_imposes_pages_in_pairs() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let r = s.execute("file.printBooklet", &json!({"type": "twoUp", "spaceBetween": 18})).unwrap();
        assert_eq!(r["sheets"], 2);
        let pdf = String::from_utf8_lossy(&crate::cmd::file::base64_decode(r["base64"].as_str().unwrap())).into_owned();
        let mb = pdf.find("/MediaBox").map(|i| pdf[i..i + 40].to_string()).unwrap_or_default();
        assert!(mb.contains("1242"), "two 612 pt pages and an 18 pt gap: {mb}");
        // Page 1's black box lands on the right half of the first sheet (page 4 is on the left).
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        let r = s.execute("file.printBooklet", &json!({})).unwrap();
        let bytes = crate::cmd::file::base64_decode(r["base64"].as_str().unwrap());
        let px = designcraft_render::decode_pixmap_page(&bytes, 0).expect("rasterised");
        let (w, h) = (px.width() as f64, px.height() as f64);
        let at = |x: f64, y: f64| px.sample((x / 1224.0 * w) as u16, (y / 792.0 * h) as u16);
        let (ink, blank) = (at(612.0 + 200.0, 200.0), at(200.0, 200.0));
        assert!(ink.a > 200 && ink.r < 60, "right half has page 1: {ink:?}");
        assert!(blank.a < 30 || blank.r > 200, "left half (page 4) is empty: {blank:?}");
    }

    /// A chosen paper size and orientation set each sheet's size; a printer spread larger than the paper
    /// is scaled down to fit inside it.
    #[test]
    fn booklet_on_a_paper_size_fits_the_spread_on_the_sheet() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "Letter", "pages": 4})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        let sheets = |s: &mut Session, p: serde_json::Value| {
            let r = s.execute("file.printBooklet", &p).unwrap();
            let bytes = crate::cmd::file::base64_decode(r["base64"].as_str().unwrap());
            (designcraft_render::pdf_page_sizes(&bytes).unwrap(), bytes)
        };
        let (wide, bytes) = sheets(&mut s, json!({"paper": "A4"}));
        let (tall, _) = sheets(&mut s, json!({"paper": "A4", "orientation": "portrait"}));
        let (custom, _) = sheets(&mut s, json!({"paper": [500, 400], "orientation": "landscape"}));
        let (spread, _) = sheets(&mut s, json!({}));
        assert!(wide[0].0 > wide[0].1, "a spread of two pages takes landscape paper: {wide:?}");
        assert_eq!((wide[0].0.round(), wide[0].1.round()), (tall[0].1.round(), tall[0].0.round()), "portrait turns the same paper");
        assert_eq!((custom[0].0.round(), custom[0].1.round()), (500.0, 400.0));
        assert!(wide[0].0 < spread[0].0 && wide[0].1 < spread[0].1, "A4 is smaller than two Letter pages: {wide:?} {spread:?}");
        // Page 1's box sits in the right half of the scaled-down spread, not where it lies on the unscaled one.
        let (sw, sh) = wide[0];
        let k = (sw / 1224.0).min(sh / 792.0);
        let (ox, oy) = ((sw - 1224.0 * k) / 2.0, (sh - 792.0 * k) / 2.0);
        let px = designcraft_render::decode_pixmap_page(&bytes, 0).expect("rasterised");
        let at = |x: f64, y: f64| px.sample((x / sw * px.width() as f64) as u16, (y / sh * px.height() as f64) as u16);
        let (ink, unscaled) = (at(ox + (612.0 + 200.0) * k, oy + 200.0 * k), at(612.0 + 108.0, 290.0));
        assert!(ink.a > 200 && ink.r < 60, "page 1's box is scaled with its spread: {ink:?}");
        assert!(unscaled.a < 30 || unscaled.r > 200, "nothing at the unscaled position: {unscaled:?}");
        for bad in [
            json!({"paper": "No Such Paper"}),
            json!({"paper": [0, 100]}),
            json!({"paper": "A4", "orientation": "sideways"}),
            json!({"orientation": "sideways"}),
            json!({"paper": "A4", "orientation": false}),
        ] {
            assert!(s.execute("file.printBooklet", &bad).is_err(), "{bad}");
        }
    }

    /// The default orientation follows the printer spread the writer builds, gap included.
    #[test]
    fn booklet_paper_orientation_counts_the_gap() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 620, "pages": 4})).unwrap();
        let sheet = |s: &mut Session, p: serde_json::Value| {
            let r = s.execute("file.printBooklet", &p).unwrap();
            designcraft_render::pdf_page_sizes(&crate::cmd::file::base64_decode(r["base64"].as_str().unwrap())).unwrap()[0]
        };
        let gapped = sheet(&mut s, json!({"paper": "A4", "type": "twoUp", "spaceBetween": 30}));
        let tight = sheet(&mut s, json!({"paper": "A4", "type": "twoUp", "spaceBetween": 0}));
        assert!(gapped.0 > gapped.1, "a 630 pt wide spread takes landscape paper: {gapped:?}");
        assert!(tight.0 < tight.1, "a 600 pt wide spread under 620 pt pages takes portrait paper: {tight:?}");
    }

    /// The odd or the even spreads alone are one side of each sheet: two-sided, two fronts would share
    /// one. A `duplex` that is given wins.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn one_side_of_the_sheets_prints_one_sided() {
        use craft_print::Duplex::{LongEdge, Off, ShortEdge};
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 8})).unwrap();
        for (sequence, duplex, expected) in [
            (json!("odd"), json!(null), Off),
            (json!("even"), json!("auto"), Off),
            (json!("odd"), json!("longEdge"), LongEdge),
            (json!("even"), json!("shortEdge"), ShortEdge),
            (json!("all"), json!("auto"), ShortEdge),
        ] {
            let mut sent = None;
            let params = json!({"print": true, "sequence": sequence, "duplex": duplex});
            super::print_booklet_with(&mut s, &params, |_, job| {
                sent = job.duplex;
                Ok("ok".into())
            })
            .unwrap();
            assert_eq!(sent, Some(expected), "{params}");
        }
        // A paper key goes to the queue, on the systems that take one.
        if craft_print::backend() == Some(craft_print::Backend::Cups) {
            let mut options = Vec::new();
            super::print_booklet_with(&mut s, &json!({"print": true, "printer": "Office", "media": "A4"}), |_, job| {
                options = job.options.clone();
                Ok("ok".into())
            })
            .unwrap();
            assert!(options.contains(&("media".to_string(), "A4".to_string())), "{options:?}");
        }
    }

    /// The job has the `scaling` asked for. A stored one was chosen for single pages, so it is left out and named.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_booklets_own_scaling_reaches_the_job() {
        use craft_print::Scaling::{Exact, ShrinkToFit};
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("document.outputSettings", &json!({"kind": "print", "settings": {"scaling": "exact"}})).unwrap();
        for (params, expected, left_out) in [
            (json!({}), ShrinkToFit, false),
            (json!({"scaling": null}), ShrinkToFit, false),
            (json!({"scaling": "shrinkToFit"}), ShrinkToFit, false),
            (json!({"scaling": "exact"}), Exact, false),
            (json!({"useDocumentSettings": true}), ShrinkToFit, true),
            (json!({"useDocumentSettings": true, "scaling": "exact"}), Exact, false),
        ] {
            let mut sent = None;
            let r = super::print_booklet_with(&mut s, &crate::cmd::with_param(&params, "print", json!(true)), |_, job| {
                sent = Some(job.scaling);
                Ok("ok".into())
            })
            .unwrap();
            assert_eq!((sent, r["warnings"].to_string().contains("`scaling`")), (Some(expected), left_out), "{params}: {r}");
        }
        let e = s.execute("file.printBooklet", &json!({"print": true, "dryRun": true, "scaling": "stretch"})).unwrap_err().to_string();
        assert!(e.contains("shrinkToFit, exact"), "{e}");
    }

    /// Printing sends the booklet's PDF to one job; Automatic two-sided flips on the short edge of a
    /// landscape sheet and the long edge of a portrait one, and an explicit choice wins.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn booklet_prints_as_one_two_sided_job() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let print = |s: &mut Session, p: serde_json::Value| {
            let mut jobs = Vec::new();
            let r = super::print_booklet_with(s, &p, |pdf, job| {
                jobs.push((pdf.to_vec(), job.clone()));
                Ok("ok".into())
            });
            (r, jobs)
        };
        let (r, jobs) = print(&mut s, json!({"print": true, "printer": "Office", "copies": 2}));
        let r = r.unwrap();
        assert_eq!(jobs.len(), 1);
        let (pdf, job) = &jobs[0];
        assert_eq!(designcraft_render::pdf_page_sizes(pdf).unwrap().len() as u64, r["sheets"].as_u64().unwrap());
        assert_eq!((job.printer.as_deref(), job.copies), (Some("Office"), 2));
        assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge), "two portrait pages side by side make a landscape sheet");
        assert!(r["command"].is_array() && r["bytes"].as_u64() == Some(pdf.len() as u64));
        let (_, jobs) = print(&mut s, json!({"print": true, "paper": "A4", "orientation": "portrait", "duplex": "auto"}));
        assert_eq!(jobs[0].1.duplex, Some(craft_print::Duplex::LongEdge));
        let (_, jobs) = print(&mut s, json!({"print": true, "duplex": "off"}));
        assert_eq!(jobs[0].1.duplex, Some(craft_print::Duplex::Off));
        let (r, jobs) = print(&mut s, json!({"print": true, "dryRun": true}));
        assert!(jobs.is_empty() && r.unwrap()["command"].is_array(), "a dry run submits nothing");
        for dry in [json!("true"), json!(1)] {
            let (r, jobs) = print(&mut s, json!({"print": true, "dryRun": dry}));
            assert!(r.is_err() && jobs.is_empty(), "a dryRun that isn't a boolean is refused, not read as false");
        }
        let (r, _) = print(&mut s, json!({"print": true, "dryRun": true, "duplex": "sideways"}));
        let e = r.unwrap_err().to_string();
        assert!(e.contains("file.printBooklet") && e.contains("auto"), "{e}");
        let (r, _) = print(&mut s, json!({"print": true, "dryRun": true, "paper": "A4"}));
        let warned =
            |r: &serde_json::Value, what: &str| r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains(what)));
        assert!(warned(&r.unwrap(), "paper"), "a paper size can't be sent to the printer");
        let (r, _) = print(&mut s, json!({"orientation": "portrait"}));
        assert!(warned(&r.unwrap(), "orientation"), "an orientation without a paper is said to do nothing");
        let (r, jobs) = print(&mut s, json!({"printer": "Office", "copies": 2}));
        assert!(r.is_err() && jobs.is_empty(), "job options without `print` are refused, not dropped");
        let (r, jobs) = print(&mut s, json!({"print": true, "path": "/tmp/x.pdf"}));
        assert!(r.is_err() && jobs.is_empty(), "print and path don't combine");
        let (r, jobs) = print(&mut s, json!({"print": true, "path": 42}));
        assert!(r.is_err() && jobs.is_empty(), "a path that isn't a string is refused, not ignored");
        let (r, _) = print(&mut s, json!({"paper": "A4", "spaceBetween": 1e308}));
        assert!(r.is_err(), "a gap wider than any sheet is refused, not written as empty sheets");
        let (r, jobs) = print(&mut s, json!({}));
        assert!(r.unwrap()["base64"].is_string() && jobs.is_empty(), "without print the booklet is returned");
    }
}
