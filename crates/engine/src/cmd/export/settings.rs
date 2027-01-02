//! Output settings in stored form ([`OutputParams`]): the keys of `file.exportPdf`'s and
//! `file.print`'s parameters that a document or preset keeps, and [`effective_params`], the one
//! step that turns `pageNumbering`, `preset` and `useDocumentSettings` into the parameters a
//! command runs with.
//!
//! The stored form is the parameter model itself: what [`options_for`](super::pdf::options_for)
//! accepts for a stored key is valid here. An option added to the model adds its key to the list
//! of each kind that keeps it.

use designcraft_doc::page_range::{PageNumbering, resolve_page_range};
use designcraft_doc::{Document, OutputKind, OutputParams};
use serde_json::{Map, Value};

use super::pdf::{check_pdf_options, without_nulls};
use super::presets::{pdf_preset, preset_names};
use super::{EngineError, Result, Session, bad};

/// The `file.exportPdf` keys a document or preset keeps.
pub const PDF_KEYS: &[&str] = &[
    "spreads",
    "bleed",
    "slug",
    "marks",
    "standard",
    "compressImages",
    "compression",
    "output",
    "flatten",
    "tagged",
    "media",
    "fullScreen",
    "bookmarksPanel",
    "pageLayout",
    "view",
];

/// The `file.print` keys a document or preset keeps: the PDF keys that print (no interactive
/// view options or media) and the job's own.
pub const PRINT_KEYS: &[&str] = &[
    "spreads",
    "bleed",
    "slug",
    "marks",
    "standard",
    "compressImages",
    "compression",
    "output",
    "flatten",
    "tagged",
    "copies",
    "collate",
    "duplex",
    "scaling",
    "colorMode",
    "textAsBlack",
    "colorManagement",
    "grayscale",
    "sequence",
    "reverseOrder",
    "sendData",
    "outputResolution",
    "fonts",
    "asBitmap",
    "bitmapResolution",
    "pagesPerJob",
    "layers",
    "nonPrinting",
    "printBlankPages",
    "guides",
    "inks",
    "allSpotsToProcess",
    "flip",
    "negative",
    "plateResolution",
    "separationsOutput",
    "simulateOverprint",
    "paper",
    "orientation",
    "position",
    "scale",
    "tile",
    "thumbnails",
];

/// Keys chosen for one job or one machine, never stored. `media` is `file.print`'s paper key;
/// `file.exportPdf`'s interactive-media flag of the same name is in [`PDF_KEYS`].
pub(super) const PER_JOB_KEYS: &[&str] = &[
    "path",
    "parentPages",
    "separateSizes",
    "passThrough",
    "tileZeroPoint",
    "paperSize",
    "imageable",
    "pages",
    "pageNumbering",
    "layouts",
    "separateJobs",
    "dryRun",
    "title",
    "author",
    "created",
    "advanceSeconds",
    "printer",
    "media",
    "driverOptions",
    "preset",
    "useDocumentSettings",
    "preflight",
];

/// The keys of `file.print` a document or preset keeps ([`PRINT_KEYS`]): what a dialog or a preset store takes of a job's
/// parameters.
pub fn print_stored_keys() -> &'static [&'static str] {
    PRINT_KEYS
}

/// The keys `kind` keeps.
pub fn keys(kind: OutputKind) -> &'static [&'static str] {
    match kind {
        OutputKind::PdfExport => PDF_KEYS,
        OutputKind::Print => PRINT_KEYS,
    }
}

/// What [`from_params`] does with a key that is neither stored nor chosen per job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// Drop it: a preset written by a later version keeps the settings this one knows.
    Keep,
    /// Refuse the settings.
    Refuse,
}

/// `v` as the stored settings of `kind`, refused as command `id`: an object of `kind`'s keys
/// (null members dropped at any depth), each value one the command accepts; the flattener presets
/// it names are `s`'s. Values are kept as given, so the stored form runs exactly as the parameters
/// did. A per-job key is refused; any other key `kind` doesn't keep is refused or left out, as
/// `unknown` says.
pub fn from_params(s: &Session, kind: OutputKind, id: &str, v: &Value, unknown: Unknown) -> Result<OutputParams> {
    let Value::Object(mut m) = without_nulls(v) else { return Err(bad(id, "settings must be an object")) };
    let allowed = keys(kind);
    let mut dropped = Vec::new();
    for k in m.keys() {
        if allowed.contains(&k.as_str()) {
            continue;
        }
        if PER_JOB_KEYS.contains(&k.as_str()) {
            return Err(bad(id, format!("`{k}` is chosen per job and isn't stored")));
        }
        if unknown == Unknown::Keep {
            dropped.push(k.clone());
            continue;
        }
        return Err(bad(id, format!("unknown setting `{k}` for {} (one of {})", kind.id(), allowed.join(", "))));
    }
    for k in dropped {
        m.remove(&k);
    }
    let mut obj = Value::Object(m.clone());
    if kind == OutputKind::Print {
        obj = crate::cmd::print::color::ColorPlan::parse(id, &obj)?.apply(&obj);
    }
    check_pdf_options(s, id, &obj, 1)?;
    if kind == OutputKind::Print {
        let spreads = obj.get("spreads").and_then(Value::as_bool).unwrap_or(false);
        crate::cmd::print::PageOrder::parse(id, &obj, spreads)?;
        crate::cmd::print::bool_opt(id, &obj, "printBlankPages", true)?;
        crate::cmd::print::separation::Separation::parse(id, &obj)?;
        crate::cmd::print::paper::SheetKeys::parse(id, &obj)?;
        let job = crate::cmd::print::build_job(id, &obj, String::new(), None)?;
        crate::cmd::print::groups::check(id, &obj, &job)?;
    }
    Ok(OutputParams(m))
}

/// Where `useDocumentSettings` takes its settings from, and section page names from.
#[derive(Clone, Copy)]
pub(crate) enum Stored<'a> {
    /// The document being output, with its stored settings and sections, and the session whose
    /// saved presets those settings may name.
    Document(&'a Session, &'a Document),
    /// A book, which has no single document's settings.
    Book,
}

/// The parameters command `id` runs with for `p`: the active document's sections with
/// `pageNumbering` and its stored settings with `useDocumentSettings`, see
/// [`effective_params_with`].
pub(crate) fn effective_params(s: &Session, id: &str, kind: OutputKind, p: &Value) -> Result<Value> {
    effective_params_with(Stored::Document(s, &s.doc()?.doc), id, kind, p)
}

/// The parameters command `id` runs with for `p`, in order:
/// 1. `pageNumbering`, see [`page_numbering`];
/// 2. `preset`: the built-in PDF preset of that name, matched without case;
/// 3. `useDocumentSettings: true`: the settings of `kind` in `stored` (none stored: nothing);
/// 4. the explicit keys of `p` over that base: an object merges into the base's object of the
///    same key member by member, at any depth; another value replaces; `null` removes the key,
///    which then takes the command's default;
/// 5. `preset` and `useDocumentSettings` removed.
///
/// Without `pageNumbering`, `preset` and `useDocumentSettings` the result is `p`, so every command
/// behaves as it did before the stored form existed.
pub(crate) fn effective_params_with(stored: Stored<'_>, id: &str, kind: OutputKind, p: &Value) -> Result<Value> {
    let numbered = match stored {
        Stored::Document(_, doc) => page_numbering_in(doc, id, p)?,
        Stored::Book => {
            book_page_numbering(id, p)?;
            p.clone()
        }
    };
    resolve(stored, id, kind, &numbered, |_, _| Ok(()))
}

/// The page numbering `p` asks for: `pageNumbering`, absolute when left out.
pub(crate) fn numbering(id: &str, p: &Value) -> Result<PageNumbering> {
    match p.get("pageNumbering") {
        None | Some(Value::Null) => Ok(PageNumbering::Absolute),
        Some(Value::String(v)) if v == "absolute" => Ok(PageNumbering::Absolute),
        Some(Value::String(v)) if v == "section" => Ok(PageNumbering::Section),
        Some(_) => Err(bad(id, "`pageNumbering`: absolute or section")),
    }
}

/// A book's `pageNumbering`: positions only, as a book has no single set of sections.
pub(crate) fn book_page_numbering(id: &str, p: &Value) -> Result<()> {
    match numbering(id, p)? {
        PageNumbering::Absolute => Ok(()),
        PageNumbering::Section => Err(bad(id, "book page ranges are positions; `pageNumbering` section isn't available")),
    }
}

/// `p` with `pageNumbering` applied against the active document, for a command without stored
/// settings (`file.exportPng`, `file.exportJpeg`, `file.exportPptx`): see [`page_numbering_in`].
pub(crate) fn page_numbering(s: &Session, id: &str, p: &Value) -> Result<Value> {
    if p.get("pageNumbering").is_none() {
        return Ok(p.clone());
    }
    page_numbering_in(&s.doc()?.doc, id, p)
}

/// `p` with `pageNumbering` applied: with `section`, a string `pages` is read as the page box names
/// `doc`'s pages and replaced by the 1-based positions it names, so the command reads positions as
/// before; `pageNumbering` itself is removed. With `absolute` the command reads `pages` itself.
fn page_numbering_in(doc: &Document, id: &str, p: &Value) -> Result<Value> {
    let numbering = numbering(id, p)?;
    let Value::Object(given) = p else { return Ok(p.clone()) };
    if !given.contains_key("pageNumbering") {
        return Ok(p.clone());
    }
    let mut out = given.clone();
    out.remove("pageNumbering");
    if numbering == PageNumbering::Section
        && let Some(Value::String(text)) = out.get("pages")
    {
        let pages = resolve_page_range(Some(doc), text, doc.page_count(), PageNumbering::Section).map_err(|e| bad(id, e.to_string()))?;
        out.insert("pages".into(), Value::Array(pages.into_iter().map(|p| Value::from(p + 1)).collect()));
    }
    Ok(Value::Object(out))
}

/// `book.exportPdf`'s parameters for `p`, see [`effective_params_with`]. When its pages merge several chapters
/// (`merges`), a preset's `tagged` is left out and a preset that sets a standard is refused unless `p` gives
/// `standard`, as the Export PDF dialog does for a book: a merged file keeps neither. Keys `p` gives itself are left to
/// the merge refusal.
pub(crate) fn book_params(p: &Value, merges: bool) -> Result<Value> {
    const ID: &str = "book.exportPdf";
    resolve(Stored::Book, ID, OutputKind::PdfExport, p, |name, base| {
        if !merges {
            return Ok(());
        }
        base.remove("tagged");
        match base.get("standard").and_then(Value::as_str) {
            Some(standard) if standard != "none" && p.get("standard").is_none() => Err(bad(
                ID,
                format!(
                    "preset `{name}` sets standard `{standard}`, which pages merged from several chapters can't keep: export pages of one chapter, or give `standard: \"none\"`"
                ),
            )),
            _ => Ok(()),
        }
    })
}

/// [`effective_params_with`], with `adjust` applied to a preset's settings (named as given) before `p`'s keys merge
/// over them.
fn resolve(
    stored: Stored<'_>,
    id: &str,
    kind: OutputKind,
    p: &Value,
    adjust: impl FnOnce(&str, &mut Map<String, Value>) -> Result<()>,
) -> Result<Value> {
    let Value::Object(given) = p else { return Ok(p.clone()) };
    if !given.contains_key("preset") && !given.contains_key("useDocumentSettings") {
        return Ok(p.clone());
    }
    let own;
    let given = match kind {
        OutputKind::Print => {
            own = crate::cmd::print::color::without_blank_destination(given);
            &own
        }
        OutputKind::PdfExport => given,
    };
    let preset = match given.get("preset") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => {
            let settings = pdf_preset(name).ok_or_else(|| bad(id, format!("unknown PDF preset `{name}` (one of {})", preset_names())))?;
            Some((name.as_str(), settings))
        }
        Some(_) => return Err(bad(id, "`preset` must be a preset name")),
    };
    let use_document = match given.get("useDocumentSettings") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(id, "`useDocumentSettings` must be a boolean")),
    };
    let mut merged = match (preset, use_document) {
        (Some(_), true) => return Err(bad(id, "choose `preset` or `useDocumentSettings`, not both")),
        (Some((name, preset)), false) => {
            let mut base = preset.0;
            adjust(name, &mut base)?;
            base
        }
        (None, true) => match stored {
            Stored::Book => return Err(bad(id, "useDocumentSettings needs one document; a book has several")),
            Stored::Document(s, doc) => match self::stored(doc, kind) {
                Some(settings) => stored_base(s, kind, id, &settings.0, given)?,
                None => Map::new(),
            },
        },
        (None, false) => Map::new(),
    };
    settle(kind, id, &mut merged, given)?;
    for (k, v) in given {
        if k != "preset" && k != "useDocumentSettings" {
            merge_setting(&mut merged, k, v);
        }
    }
    Ok(Value::Object(merged))
}

/// The settings of `kind` stored with `doc`, as commands and dialogs read them. A file can hold `flatten: true`, which no
/// command takes: it stands for 300 ppi.
pub(super) fn stored(doc: &Document, kind: OutputKind) -> Option<OutputParams> {
    let mut settings = doc.settings.output.get(kind)?.clone();
    if let Some(flatten @ Value::Bool(true)) = settings.0.get_mut("flatten") {
        *flatten = serde_json::json!(300);
    }
    Some(settings)
}

/// The document's stored settings of `kind`, as the base `given`'s keys merge over. They are checked
/// as the command they are stored for reads them, whichever command `id` uses them. A booklet takes
/// fewer of them and leaves the others out itself, so they can't stop it. A stored value
/// this build refuses (a profile that isn't installed, say) is refused only while it stays in
/// effect: when `given`'s keys of `kind` replace or remove it, the stored settings are the base as
/// they are, and the later merge of `given` leaves the result valid.
fn stored_base(s: &Session, kind: OutputKind, id: &str, stored: &Map<String, Value>, given: &Map<String, Value>) -> Result<Map<String, Value>> {
    let command = match kind {
        OutputKind::PdfExport => "file.exportPdf",
        OutputKind::Print => "file.print",
    };
    let err = match from_params(s, kind, command, &Value::Object(stored.clone()), Unknown::Refuse) {
        Ok(settings) => return Ok(settings.0),
        Err(e) => e,
    };
    // Only `given`'s keys of `kind` merge here: its per-job keys aren't settings, and a stored key
    // this build doesn't know stays in the trial so it is still refused.
    let mut trial = stored.clone();
    settle(kind, id, &mut trial, given)?;
    for (k, v) in given {
        if k != "preset" && k != "useDocumentSettings" && keys(kind).contains(&k.as_str()) {
            merge_setting(&mut trial, k, v);
        }
    }
    if id == super::booklet::ID {
        let print = given.get("print") == Some(&Value::Bool(true));
        trial.retain(|k, v| super::booklet::uses(k, v, print));
    }
    match from_params(s, kind, command, &Value::Object(trial), Unknown::Refuse) {
        Ok(_) => Ok(stored.clone()),
        Err(_) => Err(from_document(err, id, kind)),
    }
}

/// Takes out of the stored settings `base` of `kind` what `given` chooses another way. Only printing
/// has settings that say one thing in two keys; to another command its keys mean nothing.
fn settle(kind: OutputKind, id: &str, base: &mut Map<String, Value>, given: &Map<String, Value>) -> Result<()> {
    match kind {
        OutputKind::Print => {
            crate::cmd::print::color::settle_stored(id, base, given)?;
            crate::cmd::print::paper::settle_stored(base, given);
            Ok(())
        }
        OutputKind::PdfExport => Ok(()),
    }
}

/// The explicit setting `v` at `key` over `base`, as [`merge`] does, with two forms the command reads alike made one
/// first: `marks: true` is all three marks, so an object merges into them; a compression class given `ppi` without
/// `abovePpi` takes the command's threshold for that `ppi`, not the base's.
fn merge_setting(base: &mut Map<String, Value>, key: &str, v: &Value) {
    match (key, base.get_mut(key), v) {
        ("marks", Some(marks @ Value::Bool(_)), Value::Object(_)) => {
            let on = marks.as_bool().unwrap_or(false);
            *marks = serde_json::json!({"crop": on, "bleed": on, "pageInfo": on});
        }
        ("compression", Some(Value::Object(classes)), Value::Object(over)) => {
            for (class, given) in over {
                if given.get("ppi").is_some_and(|ppi| !ppi.is_null())
                    && given.get("abovePpi").is_none()
                    && let Some(Value::Object(c)) = classes.get_mut(class)
                {
                    c.remove("abovePpi");
                }
            }
        }
        _ => {}
    }
    merge(base, key, v);
}

/// `v` at `key` of `base`: an object merges into an object member by member, `null` removes the
/// key, anything else replaces it. Recursion follows the base, whose depth the stored keys bound.
fn merge(base: &mut Map<String, Value>, key: &str, v: &Value) {
    if v.is_null() {
        base.remove(key);
        return;
    }
    if let (Some(Value::Object(inner)), Value::Object(over)) = (base.get_mut(key), v) {
        for (k, v) in over {
            merge(inner, k, v);
        }
        return;
    }
    base.insert(key.to_string(), v.clone());
}

/// Refusal `e` of a document's stored settings by command `id`, saying where the value came from.
fn from_document(e: EngineError, id: &str, kind: OutputKind) -> EngineError {
    let note = format!(" (from the document's stored {} settings)", kind.id());
    match e {
        EngineError::BadParams { msg, .. } => EngineError::BadParams { cmd: id.into(), msg: msg + &note },
        e => EngineError::Other(format!("{e}{note}")),
    }
}
