//! Interactive PDF buttons: each button becomes a push-button field whose widgets carry the
//! button's release actions as their `/A` and the other events' in event dictionaries (`/AA`), and
//! form-field widgets get the same. krilla
//! writes neither widgets nor these action kinds, so they go into an incremental update written
//! through craft-pdf's object layer.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_pdf::cos::{self, Dict, ObjRef, Object, PdfString, Stream};
use designcraft_compose::Cache;
use designcraft_doc::{Button, ButtonAction, ButtonEvent, Document, ExportTarget, Item, ItemId, ViewZoom, Zoom};

use super::visit;
use crate::export::Sheet;

/// Push-button field flag (ISO 32000-1 Table 226).
const PUSH_BUTTON: i64 = 1 << 16;
/// Annotation flags: Print, and Hidden for an item that starts hidden.
const PRINT: i64 = 4;
const HIDDEN: i64 = 2;
/// Deepest page tree followed.
const MAX_PAGE_DEPTH: usize = 64;

/// Each widget event key with the events whose actions it runs, in order. Tap has no PDF event.
/// The release chain (`U`) is written as the widget's `/A`, the action every viewer runs for a
/// push button; some run `/AA` entries only when they are scripts.
const EVENT_KEYS: [(&str, &[ButtonEvent]); 6] = [
    ("U", &[ButtonEvent::ReleaseOrTap, ButtonEvent::Release]),
    ("D", &[ButtonEvent::Click]),
    ("E", &[ButtonEvent::RollOver]),
    ("X", &[ButtonEvent::RollOff]),
    ("Fo", &[ButtonEvent::Focus]),
    ("Bl", &[ButtonEvent::Blur]),
];

/// The start of every Show/Hide group's name.
pub(crate) const SHOW_GROUP_PREFIX: &str = "dc-show:";

/// The name of the optional content group that shows and hides item `id`.
pub(crate) fn show_group_name(id: ItemId) -> String {
    format!("{SHOW_GROUP_PREFIX}{id}")
}

/// Whether `it` is a button (a form field's events belong to the field).
fn is_button(it: &Item) -> bool {
    it.button.is_some() && it.form_field.is_none()
}

/// The actions [`designcraft_doc::button_issues`] lists for PDF, by button, event and index.
pub(crate) type Reported = HashSet<(ItemId, ButtonEvent, usize)>;

pub(crate) fn reported(doc: &Document) -> Reported {
    designcraft_doc::button_issues(doc, ExportTarget::Pdf).into_iter().map(|i| (i.id, i.event, i.index)).collect()
}

/// The actions of `button` (item `id`) an interactive PDF writes, with their events: enabled,
/// supported in PDF for both the event and the kind, and not listed in `reported`, so the file
/// leaves out exactly what the export reports (a Show/Hide with one target gone is skipped whole,
/// as the preview skips it).
fn exported_actions<'b>(id: ItemId, button: &'b Button, reported: &'b Reported) -> impl Iterator<Item = (ButtonEvent, &'b ButtonAction)> {
    button.events.iter().filter(|e| e.event.supported(ExportTarget::Pdf)).flat_map(move |e| {
        e.actions
            .iter()
            .enumerate()
            .filter(move |(i, a)| a.enabled && a.action.supported(ExportTarget::Pdf) && !reported.contains(&(id, e.event, *i)))
            .map(move |(_, a)| (e.event, &a.action))
    })
}

/// The action a non-interactive PDF keeps as a link annotation for `button` (item `id`) drawn on
/// sheet `sheet`: the first release page or URL action the PDF writes ([`exported_actions`], so
/// none `reported` lists) that resolves there (a skipped one lets the next run), with the sheet a
/// page action goes to (`None` for a URL).
pub(crate) fn link_action<'b>(
    doc: &Document,
    sheets: &[Sheet],
    sheet: usize,
    id: ItemId,
    button: &'b Button,
    reported: &'b Reported,
) -> Option<(&'b ButtonAction, Option<usize>)> {
    use ButtonAction as A;
    let total = doc.page_count();
    let here = step_page(doc, sheets, sheet, id);
    let release = exported_actions(id, button, reported).filter(|(e, _)| matches!(e, ButtonEvent::ReleaseOrTap | ButtonEvent::Release));
    release.map(|(_, a)| a).find_map(|a| {
        let page = match a {
            A::GoToUrl { url } => return designcraft_doc::is_safe_link_url(url).then_some((a, None)),
            A::GoToPage { page, .. } => Some(*page),
            A::GoToFirstPage { .. } => Some(0),
            A::GoToLastPage { .. } => total.checked_sub(1),
            A::GoToNextPage { .. } => here.map(|h| h + 1).filter(|p| *p < total),
            A::GoToPreviousPage { .. } => here.and_then(|h| h.checked_sub(1)),
            _ => return None,
        };
        let target = page.and_then(|p| crate::links::sheet_of_page(doc, sheets, p))?;
        Some((a, Some(target)))
    })
}

/// The enabled button actions of the exported pages a non-interactive PDF leaves out: all but
/// the one each button keeps as a link (where it is first drawn). Those
/// [`designcraft_doc::button_issues`] lists for PDF (unsupported, broken, or on a parent page or
/// anchored in text) are not counted: the export reports each of them on its own.
pub(crate) fn left_out(doc: &Document, sheets: &[Sheet]) -> usize {
    let issues = reported(doc);
    let mut seen = HashSet::new();
    let mut n = 0usize;
    visit(doc, sheets, |sheet, _, it| {
        let Some(b) = &it.button else { return };
        if !seen.insert(it.id) {
            return;
        }
        let enabled = b
            .events
            .iter()
            .flat_map(|e| e.actions.iter().enumerate().map(move |(i, a)| (e.event, i, a)))
            .filter(|(event, i, a)| a.enabled && !issues.contains(&(it.id, *event, *i)))
            .count();
        let linked = usize::from(it.form_field.is_none() && link_action(doc, sheets, sheet, it.id, b, &issues).is_some());
        n += enabled.saturating_sub(linked);
    });
    n
}

/// Whether the exported pages hold a button or a form field with events.
pub(crate) fn any(doc: &Document, sheets: &[Sheet]) -> bool {
    let mut found = false;
    visit(doc, sheets, |_, _, it| found |= it.button.is_some());
    found
}

/// Whether the exported pages hold a form field that is hidden until triggered, whose widget the
/// button pass hides.
pub(crate) fn any_hidden_field(doc: &Document, sheets: &[Sheet]) -> bool {
    let mut found = false;
    visit(doc, sheets, |_, _, it| found |= it.form_field.is_some() && it.hidden_until_triggered);
    found
}

/// Whether `it` starts hidden until triggered: a button, form field or multi-state object with the
/// flag, which an interactive PDF draws behind a show/hide group that starts off.
pub(crate) fn starts_hidden(it: &Item) -> bool {
    it.hidden_until_triggered && (it.button.is_some() || it.form_field.is_some() || !it.states.is_empty())
}

/// The items of the exported pages that need an optional content group, each with whether it
/// shows when the file opens: the targets of show/hide actions, and buttons, form fields and
/// multi-state objects that are hidden until triggered.
pub(crate) fn show_groups(doc: &Document, sheets: &[Sheet]) -> Vec<(ItemId, bool)> {
    let mut present = HashSet::new();
    let mut hidden = HashSet::new();
    let mut targets = HashSet::new();
    let reported = reported(doc);
    visit(doc, sheets, |_, _, it| {
        present.insert(it.id);
        if starts_hidden(it) {
            hidden.insert(it.id);
        }
        if let Some(b) = &it.button {
            for (_, a) in exported_actions(it.id, b, &reported) {
                if let ButtonAction::ShowHide { targets: t } = a {
                    targets.extend(t.iter().filter(|t| t.id != it.id).map(|t| t.id));
                }
            }
        }
    });
    let mut out: Vec<(ItemId, bool)> =
        present.into_iter().filter(|id| hidden.contains(id) || targets.contains(id)).map(|id| (id, !hidden.contains(&id))).collect();
    out.sort();
    out
}

/// The items of the exported pages that start hidden until triggered but that no exported
/// Show/Hide action shows (a multi-state object, which only state actions show), each once.
pub(crate) fn never_shown<'d>(doc: &'d Document, sheets: &[Sheet]) -> Vec<&'d Item> {
    let mut hidden: Vec<&Item> = Vec::new();
    let mut seen = HashSet::new();
    let mut shown = HashSet::new();
    let reported = reported(doc);
    visit(doc, sheets, |_, _, it| {
        if starts_hidden(it) && seen.insert(it.id) {
            hidden.push(it);
        }
        if let Some(b) = &it.button {
            for (_, a) in exported_actions(it.id, b, &reported) {
                if let ButtonAction::ShowHide { targets } = a {
                    shown.extend(targets.iter().filter(|t| t.show && t.id != it.id).map(|t| t.id));
                }
            }
        }
    });
    hidden.retain(|it| !shown.contains(&it.id));
    hidden
}

/// The absolute page that Next and Previous Page count from for item `id` drawn on sheet `sheet`:
/// the item's own page, as in the preview, or the sheet's first page for an item on no page.
fn step_page(doc: &Document, sheets: &[Sheet], sheet: usize, id: ItemId) -> Option<usize> {
    doc.page_of_item(id).or_else(|| sheets.get(sheet).and_then(|sh| sheet_page(doc, sh)))
}

/// The absolute page sheet `sh` starts with.
fn sheet_page(doc: &Document, sh: &Sheet) -> Option<usize> {
    let sp = doc.spreads.get(sh.spread)?;
    let first = doc.first_page_of_spread(sh.spread);
    sp.pages.iter().position(|p| p.bounds().intersect(sh.trim).area() > 0.0).map(|i| first + i)
}

/// The page objects of the file in page order. `None` when the page tree can't be read.
fn page_refs(pdf: &cos::Document, catalog: &Dict) -> Option<Vec<ObjRef>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(catalog.reference(b"Pages")?, 0usize)];
    while let Some((r, depth)) = stack.pop() {
        if depth > MAX_PAGE_DEPTH || !seen.insert(r) {
            return None;
        }
        let node = pdf.dict(&Object::Ref(r))?;
        match node.get(b"Kids") {
            Some(kids) => {
                let kids = pdf.resolve(kids);
                for k in kids.as_array()?.iter().rev() {
                    stack.push((k.as_ref()?, depth + 1));
                }
            }
            None => out.push(r),
        }
    }
    Some(out)
}

/// An action dictionary of kind `kind` with `entries`.
fn action<const N: usize>(kind: &str, entries: [(&str, Object); N]) -> Dict {
    let mut d = Dict::new();
    d.set("S", Object::name(kind));
    for (k, v) in entries {
        d.set(k, v);
    }
    d
}

/// A named viewer action.
fn named(name: &str) -> Vec<Dict> {
    vec![action("Named", [("N", Object::name(name))])]
}

/// The PDF exported from the document at `document`: the same path with a `.pdf` extension, as a
/// file specification string ([`designcraft_doc::pdf_file_path`]).
fn exported_pdf_path(document: &str) -> Option<String> {
    // The document's own path is checked too: a new extension could drop what made it unsafe.
    if !designcraft_doc::is_safe_file_path(document) {
        return None;
    }
    let d = document.replace('\\', "/");
    let name_at = d.rfind('/').map_or(0, |i| i + 1);
    let stem_end = d[name_at..].rfind('.').filter(|&i| i > 0).map_or(d.len(), |i| name_at + i);
    designcraft_doc::pdf_file_path(&format!("{}.pdf", &d[..stem_end]))
}

/// A file specification dictionary for `path`; `None` when no file specification can name it
/// ([`designcraft_doc::pdf_file_path`]).
fn file_spec(path: &str) -> Option<Dict> {
    let p = designcraft_doc::pdf_file_path(path)?;
    let mut d = Dict::new();
    d.set("Type", Object::name("Filespec"));
    d.set("F", PdfString::literal(p.as_bytes()));
    d.set("UF", PdfString::text(&p));
    Some(d)
}

/// What the actions resolve against.
struct Targets<'a> {
    doc: &'a Document,
    cache: &'a Cache,
    sheets: &'a [Sheet],
    /// The page object of each sheet.
    pages: Vec<ObjRef>,
    /// The field name of each exported button and form field.
    names: HashMap<ItemId, String>,
    /// The optional content groups in the file, by name.
    groups: HashMap<String, ObjRef>,
    /// The actions the export reports instead of writing.
    reported: Reported,
}

impl Targets<'_> {
    /// A go-to action to absolute page `page` with `zoom`; `None` when the page isn't exported.
    fn go_to(&self, page: usize, zoom: &Zoom) -> Option<Dict> {
        let i = crate::links::sheet_of_page(self.doc, self.sheets, page)?;
        let page_ref = *self.pages.get(i)?;
        let sh = self.sheets.get(i)?;
        // The page's top left corner in PDF space (origin bottom left).
        let left = sh.trim.x0 - sh.media.x0;
        let top = sh.media.height() - (sh.trim.y0 - sh.media.y0);
        let mut dest = vec![Object::Ref(page_ref)];
        match zoom {
            Zoom::Inherit => dest.extend([Object::name("XYZ"), Object::Null, Object::Null, Object::Null]),
            Zoom::FitPage => dest.push(Object::name("Fit")),
            Zoom::FitWidth => dest.extend([Object::name("FitH"), Object::Real(top)]),
            Zoom::FitHeight => dest.extend([Object::name("FitV"), Object::Real(left)]),
            Zoom::FitVisible => dest.push(Object::name("FitB")),
            Zoom::ActualSize => dest.extend([Object::name("XYZ"), Object::Real(left), Object::Real(top), Object::Int(1)]),
        }
        Some(action("GoTo", [("D", Object::Array(dest))]))
    }

    /// The action dictionaries for `a` on a button of item `own` drawn on sheet `sheet`, in the
    /// order they run; none when its target is gone or not in this file.
    fn actions(&self, a: &ButtonAction, own: ItemId, sheet: usize) -> Vec<Dict> {
        use ButtonAction as A;
        let total = self.doc.page_count();
        let here = step_page(self.doc, self.sheets, sheet, own);
        let page = |p: Option<usize>, zoom: &Zoom| p.and_then(|p| self.go_to(p, zoom)).into_iter().collect::<Vec<_>>();
        match a {
            A::GoToPage { page: p, zoom } => page(Some(*p), zoom),
            A::GoToFirstPage { zoom } => page(Some(0), zoom),
            A::GoToLastPage { zoom } => page(total.checked_sub(1), zoom),
            A::GoToNextPage { zoom } => page(here.map(|h| h + 1).filter(|p| *p < total), zoom),
            A::GoToPreviousPage { zoom } => page(here.and_then(|h| h.checked_sub(1)), zoom),
            A::GoToUrl { url } if designcraft_doc::is_safe_link_url(url) => {
                vec![action("URI", [("URI", Object::String(PdfString::literal(url.as_bytes())))])]
            }
            A::GoToUrl { .. } => Vec::new(),
            A::GoToDestination { anchor, document, anchor_name, zoom } if document.is_empty() => {
                page(self.doc.destination_anchor(*anchor, anchor_name).and_then(|a| self.cache.xref_index(self.doc).page_index(a.id)), zoom)
            }
            // A path no file specification can name (a network share, a URL, a root without a drive) is
            // left out; `button_issues` reports it.
            A::GoToDestination { document, anchor_name, .. } => {
                let Some(file) = exported_pdf_path(document) else { return Vec::new() };
                // A named destination of the other document's PDF; its first page without a name.
                let dest = if anchor_name.is_empty() {
                    Object::Array(vec![Object::Int(0), Object::name("XYZ"), Object::Null, Object::Null, Object::Null])
                } else {
                    Object::String(PdfString::literal(anchor_name.as_bytes()))
                };
                vec![action("GoToR", [("F", Object::String(PdfString::literal(file.as_bytes()))), ("D", dest)])]
            }
            A::ShowHide { targets } => targets
                .iter()
                .filter(|t| t.id != own)
                .flat_map(|t| {
                    // A target that isn't an exported button or field is gone.
                    let Some(name) = self.names.get(&t.id) else { return Vec::new() };
                    let mut out = vec![action("Hide", [("T", Object::String(PdfString::text(name))), ("H", Object::Bool(!t.show))])];
                    if let Some(group) = self.groups.get(&show_group_name(t.id)) {
                        let state = Object::name(if t.show { "ON" } else { "OFF" });
                        out.push(action("SetOCGState", [("State", Object::Array(vec![state, Object::Ref(*group)]))]));
                    }
                    out
                })
                .collect(),
            // Object states aren't in the PDF yet (`supported` leaves these out).
            A::GoToState { .. } | A::GoToNextState { .. } | A::GoToPreviousState { .. } => Vec::new(),
            A::GoToPreviousView => named("GoBack"),
            A::GoToNextView => named("GoForward"),
            A::OpenFile { path } => {
                let Some(spec) = file_spec(path) else { return Vec::new() };
                if path.to_ascii_lowercase().ends_with(".pdf") {
                    let first = Object::Array(vec![Object::Int(0), Object::name("XYZ"), Object::Null, Object::Null, Object::Null]);
                    vec![action("GoToR", [("F", Object::Dict(spec)), ("D", first)])]
                } else {
                    vec![action("Launch", [("F", Object::Dict(spec)), ("NewWindow", Object::Bool(true))])]
                }
            }
            A::ViewZoom { view } => named(match view {
                ViewZoom::ActualSize => "ActualSize",
                ViewZoom::FitPage => "FitPage",
                ViewZoom::FitWidth => "FitWidth",
                ViewZoom::FitVisible => "FitVisible",
                ViewZoom::SinglePage => "SinglePage",
                ViewZoom::SinglePageContinuous => "OneColumn",
                ViewZoom::TwoUp => "TwoPages",
                ViewZoom::TwoUpContinuous => "TwoColumns",
                ViewZoom::RotateClockwise => "RotateCW",
                ViewZoom::RotateCounterclockwise => "RotateCCW",
            }),
        }
    }

    /// The release action and the event dictionary of a widget of item `own` on sheet `sheet`:
    /// per event key, the first action written, with the rest following it in `/Next`. The release
    /// chain is the first value (see [`EVENT_KEYS`]); nothing written leaves it `None` and the
    /// dictionary empty.
    fn events(&self, button: &Button, own: ItemId, sheet: usize) -> (Option<Dict>, Dict) {
        let mut release = None;
        let mut aa = Dict::new();
        for (key, events) in EVENT_KEYS {
            let mut chain: Vec<Dict> = Vec::new();
            for event in events {
                for (_, a) in exported_actions(own, button, &self.reported).filter(|(e, _)| e == event) {
                    chain.extend(self.actions(a, own, sheet));
                }
            }
            if chain.is_empty() {
                continue;
            }
            let mut first = chain.remove(0);
            if !chain.is_empty() {
                first.set("Next", Object::Array(chain.into_iter().map(Object::Dict).collect()));
            }
            if key == "U" {
                release = Some(first);
            } else {
                aa.set(key, Object::Dict(first));
            }
        }
        (release, aa)
    }
}

/// `entries` added to the array at `key` of `d`: a direct array, or a new one when `d` has none
/// or an unreadable one. An indirect array is read through `pdf`.
fn appended(pdf: &cos::Document, d: &Dict, key: &[u8], entries: &[ObjRef]) -> Vec<Object> {
    let mut arr = d.get(key).and_then(|o| pdf.resolve(o).as_array().cloned()).unwrap_or_default();
    arr.extend(entries.iter().map(|r| Object::Ref(*r)));
    arr
}

/// Add the buttons of the exported pages as push-button fields with their actions, and the
/// actions of form fields to their widgets (`fields`: each field's item, sheet index and widget
/// object number). `None` when the file's structure can't be read.
pub(crate) fn add(pdf: &[u8], doc: &Document, cache: &Cache, sheets: &[Sheet], fields: &[(ItemId, usize, u32)]) -> Option<Vec<u8>> {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    if super::unreadable_tests::failing_buttons() {
        return None;
    }
    // Buttons in page order, each with its placements: (sheet, rectangle).
    let mut buttons: Vec<(&Item, Vec<(usize, [f64; 4])>)> = Vec::new();
    let mut items: HashMap<ItemId, &Item> = HashMap::new();
    visit(doc, sheets, |pi, r, it| {
        items.insert(it.id, it);
        if !is_button(it) {
            return;
        }
        match buttons.iter_mut().find(|(b, _)| b.id == it.id) {
            Some((_, placed)) => placed.push((pi, r)),
            None => buttons.push((it, vec![(pi, r)])),
        }
    });
    let field_actions = fields.iter().any(|(id, _, _)| items.get(id).is_some_and(|it| it.button.is_some() || it.hidden_until_triggered));
    if buttons.is_empty() && !field_actions {
        return Some(pdf.to_vec());
    }

    let mut file = cos::Document::open(Arc::new(pdf.to_vec())).ok()?;
    let root = file.root()?;
    let catalog = file.dict(&Object::Ref(root))?;
    let pages = page_refs(&file, &catalog)?;

    // Field names: form fields keep theirs; a button takes its own name, made unique among the
    // fields and the other buttons. A period in `/T` separates the levels of the field hierarchy,
    // so a viewer would look for a Hide target named "a.b" as field "b" under "a": it becomes "_".
    let mut names: HashMap<ItemId, String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    for (id, _, _) in fields {
        if let Some(f) = items.get(id).and_then(|it| it.form_field.as_ref()) {
            taken.insert(f.name.clone());
            names.insert(*id, f.name.clone());
        }
    }
    for (it, _) in &buttons {
        let base = if it.name.trim().is_empty() { "Button".to_string() } else { it.name.replace('.', "_") };
        let mut name = base.clone();
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{base} {n}");
            n += 1;
        }
        taken.insert(name.clone());
        names.insert(it.id, name);
    }

    // The show/hide groups the export drew items in, by name.
    let mut groups = HashMap::new();
    if let Some(oc) = catalog.get(b"OCProperties").and_then(|o| file.dict(o))
        && let Some(ocgs) = oc.get(b"OCGs").map(|o| file.resolve(o))
        && let Some(list) = ocgs.as_array()
    {
        for r in list.iter().filter_map(Object::as_ref) {
            if let Some(name) = file.dict(&Object::Ref(r)).and_then(|g| g.get(b"Name").and_then(Object::as_string).map(PdfString::to_text))
                && name.starts_with(SHOW_GROUP_PREFIX)
            {
                groups.entry(name).or_insert(r);
            }
        }
    }

    let targets = Targets { doc, cache, sheets, pages, names, groups, reported: reported(doc) };

    // One empty appearance: the page content krilla drew stays what the reader sees.
    let mut ap = Dict::new();
    ap.set("Type", Object::name("XObject"));
    ap.set("Subtype", Object::name("Form"));
    ap.set("BBox", Object::Array(vec![Object::Int(0), Object::Int(0), Object::Int(1), Object::Int(1)]));
    let appearance = file.add(Stream::from_raw(ap, Vec::new()));

    let mut per_page: Vec<Vec<ObjRef>> = vec![Vec::new(); targets.pages.len()];
    let mut new_fields = Vec::new();
    for (it, placed) in &buttons {
        let Some(button) = &it.button else { continue };
        let Some(name) = targets.names.get(&it.id) else { continue };
        let field = file.add(Object::Null);
        let flags = PRINT | if it.hidden_until_triggered { HIDDEN } else { 0 };
        let mut kids = Vec::new();
        for (sheet, r) in placed {
            let Some(&page_ref) = targets.pages.get(*sheet) else { continue };
            let mut w = Dict::new();
            w.set("Type", Object::name("Annot"));
            w.set("Subtype", Object::name("Widget"));
            w.set("Parent", Object::Ref(field));
            w.set("Rect", Object::Array(r.iter().map(|v| Object::Real(*v)).collect()));
            w.set("P", Object::Ref(page_ref));
            w.set("F", Object::Int(flags));
            w.set("H", Object::name("N"));
            let mut ap = Dict::new();
            ap.set("N", Object::Ref(appearance));
            w.set("AP", Object::Dict(ap));
            let (release, aa) = targets.events(button, it.id, *sheet);
            if let Some(release) = release {
                w.set("A", Object::Dict(release));
            }
            if !aa.is_empty() {
                w.set("AA", Object::Dict(aa));
            }
            let widget = file.add(Object::Dict(w));
            kids.push(Object::Ref(widget));
            per_page[*sheet].push(widget);
        }
        let mut f = Dict::new();
        f.set("FT", Object::name("Btn"));
        f.set("Ff", Object::Int(PUSH_BUTTON));
        f.set("T", Object::String(PdfString::text(name)));
        f.set("Kids", Object::Array(kids));
        file.set(field, Object::Dict(f));
        new_fields.push(field);
    }

    // Form-field widgets get their events, and start hidden when hidden until triggered.
    for (id, sheet, widget) in fields {
        let Some(it) = items.get(id) else { continue };
        let (release, aa) = it.button.as_ref().map(|b| targets.events(b, *id, *sheet)).unwrap_or_default();
        if release.is_none() && aa.is_empty() && !it.hidden_until_triggered {
            continue;
        }
        let hidden = it.hidden_until_triggered;
        file.update_dict(ObjRef::new(*widget, 0), |w| {
            if let Some(release) = release {
                w.set("A", Object::Dict(release));
            }
            if !aa.is_empty() {
                w.set("AA", Object::Dict(aa));
            }
            if hidden {
                let flags = w.int(b"F").unwrap_or(PRINT);
                w.set("F", Object::Int(flags | HIDDEN));
            }
        })
        .ok()?;
    }

    // Pages list their widgets.
    for (page_ref, widgets) in targets.pages.iter().zip(&per_page) {
        if widgets.is_empty() {
            continue;
        }
        let page = file.dict(&Object::Ref(*page_ref))?;
        match page.get(b"Annots") {
            Some(Object::Ref(arr)) => {
                let arr = *arr;
                let list = appended(&file, &page, b"Annots", widgets);
                file.set(arr, Object::Array(list));
            }
            _ => {
                let list = appended(&file, &page, b"Annots", widgets);
                file.update_dict(*page_ref, |p| p.set("Annots", Object::Array(list))).ok()?;
            }
        }
    }

    // The catalog's form lists the new fields.
    if !new_fields.is_empty() {
        match catalog.get(b"AcroForm") {
            Some(Object::Ref(form)) => {
                let form = *form;
                let current = file.dict(&Object::Ref(form))?;
                let list = appended(&file, &current, b"Fields", &new_fields);
                file.update_dict(form, |f| f.set("Fields", Object::Array(list))).ok()?;
            }
            other => {
                let mut form = other.and_then(Object::as_dict).cloned().unwrap_or_default();
                let list = appended(&file, &form, b"Fields", &new_fields);
                form.set("Fields", Object::Array(list));
                file.update_dict(root, |c| c.set("AcroForm", Object::Dict(form))).ok()?;
            }
        }
    }

    // A classic cross-reference section, which the later byte-level updates read.
    cos::write_incremental(&file, &cos::SaveOptions { object_streams: false, ..Default::default() }).ok()
}
