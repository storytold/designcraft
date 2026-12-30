//! Modal dialogs. Each dialog keeps its fields in a JSON map so the control channel can set them
//! (`ui.dialog.set {field, value}`) and confirm them (`ui.dialog.confirm`) like a user would.

use designcraft_doc::SpreadRef;
use designcraft_doc::page_range::{PageNumbering, format_page_range};
use designcraft_geom::{Unit, format_measure, units::parse_measure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::{Bound, with_path};
use designcraft_engine::cmd::prefs::DOCUMENT_DEFAULT_KEYS;

mod cell_options_form;
pub(crate) mod char_sections;
mod color_forms;
pub(crate) mod colormgmt_forms;
mod command_form;
pub(crate) mod document_forms;
pub(crate) mod export_forms;
pub(crate) mod find_forms;
mod find_glyph;
pub(crate) mod find_missing;
pub(crate) mod frame_forms;
pub(crate) mod framework;
pub(crate) mod import_forms;
mod layout_forms;
pub(crate) mod link_forms;
#[cfg(test)]
mod link_tests;
mod object_format;
mod options;
pub(crate) mod paragraph_forms;
pub(crate) mod preferences;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod print_controls;
pub(crate) mod relink_forms;
pub(crate) mod special_codes;
mod special_forms;
pub(crate) mod style_cjk;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_dialog_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_find_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_pending_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
pub(crate) mod table_forms;
#[cfg(test)]
pub(crate) mod table_layout_kit;
pub(crate) mod table_sort_form;
pub(crate) mod table_style_forms;
pub(crate) mod text_forms;
pub use options::{open_color_group_options, open_layer_options, open_swatch_options};
pub(crate) use table_forms::{
    default_style_dialog, open_alternating_fills, open_alternating_strokes, open_insert_tracks, open_table_options, open_with_default_style,
};

#[derive(Clone, Debug)]
pub(crate) struct MovePagesSource {
    uid: u64,
    identity_epoch: u64,
    removal_seq: u64,
    page_order: Vec<designcraft_doc::PageId>,
}

impl MovePagesSource {
    fn capture(st: &designcraft_engine::DocState) -> Self {
        Self {
            uid: st.uid,
            identity_epoch: st.identity_epoch,
            removal_seq: st.page_removal_seq,
            page_order: st.doc.pages().map(|(_, _, p)| p.id).collect(),
        }
    }

    fn matches(&self, st: &designcraft_engine::DocState) -> bool {
        if st.uid != self.uid || st.identity_epoch != self.identity_epoch {
            return false;
        }
        if st.page_removal_seq != self.removal_seq {
            let survives = |id: &designcraft_doc::PageId| {
                self.removal_seq >= st.page_removed_floor && st.page_removed_at.get(id).is_none_or(|&seq| seq <= self.removal_seq)
            };
            if !self.page_order.iter().all(survives) {
                return false;
            }
        }
        let mut cur = st.doc.pages();
        for &id in &self.page_order {
            let Some((_, _, pg)) = cur.next() else { return false };
            if pg.id != id {
                return false;
            }
        }
        cur.next().is_none()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Dialog {
    pub id: String,
    pub fields: Map<String, Value>,
    /// What a bare number such as `12` means in a measurement field: the document's ruler unit, set when the dialog
    /// is shown or confirmed (picas without one), or for Preferences the unit its measures show in (`preferences_dialog`).
    #[serde(skip)]
    pub unit: Unit,
    /// The vertical ruler unit, for a dialog with a height field (the Rectangle dialog): kept
    /// from when it opened, so a bare `50` means what it did then. `None` falls back to `unit`.
    #[serde(skip)]
    pub vertical_unit: Option<Unit>,
    /// The document contents the dialog opened with (Cell Options), held while it is open: an
    /// edit replaces them, so a dialog whose document holds other contents knows it was edited.
    #[serde(skip)]
    pub contents: Option<std::sync::Arc<designcraft_doc::Document>>,
    /// The document `(uid, identity_epoch)` the dialog opened on, when confirmation must stay on it.
    #[serde(skip)]
    pub(crate) document: Option<(u64, u64)>,
    /// Whether `fields["status"]` holds a new refusal to announce once through the polite live region.
    #[serde(skip)]
    pub(crate) announce_status: bool,
    /// The document identity and page order when Move Pages… opened, so confirming after switching
    /// documents or reordering pages rejects cleanly without touching another target.
    #[serde(skip)]
    pub(crate) move_pages_source: Option<MovePagesSource>,
    /// What the Preferences window keeps between passes: the picked page, the search and the opening values.
    #[serde(skip)]
    preferences: Option<Box<preferences::Shell>>,
    #[cfg(windows)]
    #[serde(skip)]
    print_driver: print_controls::DriverDraft,
    #[cfg(unix)]
    #[serde(skip)]
    print_paper: print_controls::PaperDraft,
}

impl Dialog {
    /// Dialog `id` with the fields `params` gives (an object), over the dialog's defaults.
    pub fn new(id: &str, params: Value) -> Self {
        let mut fields = match params {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let defaults = match id {
            "newDocument" => crate::new_document::defaults(),
            "contactSheet" => json!({"columns": 3, "rows": 4, "gutter": "6pt", "margin": "36pt"}),
            "goToPage" => json!({"page": "1"}),
            "applyParent" => json!({"parent": "", "pages": "1"}),
            "exportImages" => json!({
                "format": "jpeg", "pages": "all", "spreads": false, "ppi": "300", "quality": "85", "colorSpace": "rgb", "bleed": false, "transparent": false
            }),
            "epubExport" => json!({"split": false, "mode": "style", "style": designcraft_doc::BASIC_PARAGRAPH, "coverImage": ""}),
            "printBooklet" => {
                json!({"type": "saddleStitch", "spaceBetween": "0 pt", "paper": "", "paperWidth": "", "paperHeight": "", "orientation": "landscape", "destination": "", "copies": 1, "duplex": "auto"})
            }
            "qrCode" => json!({"type": "url", "content": "https://", "color": "[Black]"}),
            "insertTable" => json!({"bodyRows": 4, "columns": 4, "headerRows": 0, "footerRows": 0, "headerColumns": 0, "headerColumnsSide": "left"}),
            "anchoredOptions" => json!({
                "position": "custom",
                "refPoint": 4,
                "xRelative": "anchor",
                "yRelative": "anchor",
                "xOffset": 0.0,
                "yOffset": 0.0,
                "keepWithinColumn": true,
                "spineRelative": false,
                "align": "left",
                "spaceBefore": 0.0,
                "spaceAfter": 0.0
            }),
            "convertTextToTable" => json!({"columnSeparator": "tab", "rowSeparator": "paragraph", "columns": 1}),
            "convertTableToText" => json!({"columnSeparator": "tab", "rowSeparator": "paragraph"}),
            "insertXref" => json!({"linkTo": "paragraph", "style": "", "target": "", "format": ""}),
            "findChange" => json!({"find": "", "change": "", "wholeWord": false, "scope": "document"}),
            "documentSetup" => json!({}),
            "pdfExport" => {
                json!({
                    "preset": "Desktop Printing",
                    "standard": "none",
                    "colorDownsample": "bicubic",
                    "colorPpi": "300",
                    "colorAbove": "450",
                    "colorCompression": "auto",
                    "colorQuality": "maximum",
                    "grayDownsample": "bicubic",
                    "grayPpi": "300",
                    "grayAbove": "450",
                    "grayCompression": "auto",
                    "grayQuality": "maximum",
                    "monoDownsample": "bicubic",
                    "monoPpi": "1200",
                    "monoAbove": "1800",
                    "colorConversion": "none",
                    "destination": "",
                    "flatten": "",
                    "spreads": false,
                    "bleed": true,
                    "marksCrop": false,
                    "marksBleed": false,
                    "marksPageInfo": false,
                    "marksWeight": "0.25",
                    "marksOffset": "6",
                    "tagged": true
                })
            }
            _ => json!({}),
        };
        if id == "pdfExport" {
            // A draft given without Compression fields (`ui.dialog.open`) reads like saved settings without them.
            fill_legacy_pdf_compression(&mut fields);
        }
        if let Value::Object(d) = defaults {
            for (k, v) in d {
                fields.entry(k).or_insert(v);
            }
        }
        if id == "footnoteOptions" {
            // Flatten the rule and show special characters as InDesign metacharacters.
            if let Some(Value::Object(r)) = fields.remove("rule") {
                for (k, v) in r {
                    fields.insert(format!("rule.{k}"), v);
                }
            }
            let sep = fields.get("separator").and_then(Value::as_str).unwrap_or("").to_string();
            fields.insert("separator".into(), json!(sep.replace('\t', "^t").replace('\u{2003}', "^m").replace('\u{2002}', "^>")));
            fields.entry("tab".to_string()).or_insert(json!("numbering"));
            // Custom marks as rows (`mark.{i}.text`, `mark.{i}.charStyle`) and the Style menu's
            // "Custom" entry; the built-in style stays for when Custom is left.
            let base = fields.get("style").cloned().unwrap_or(json!("arabic"));
            fields.insert("baseStyle".into(), base);
            let custom = fields.remove("customMarks");
            let marks = custom.as_ref().and_then(|c| c.get("marks")).and_then(Value::as_array).cloned().unwrap_or_default();
            for (i, m) in marks.iter().enumerate() {
                fields.insert(format!("mark.{i}.text"), m.get("text").cloned().unwrap_or(json!("")));
                fields.insert(format!("mark.{i}.charStyle"), m.get("charStyle").cloned().unwrap_or(json!(designcraft_doc::NO_CHAR_STYLE)));
            }
            fields.insert("markCount".into(), json!(marks.len()));
            fields.insert("marksAfter".into(), custom.as_ref().and_then(|c| c.get("after")).cloned().unwrap_or(json!("double")));
            if !marks.is_empty() {
                fields.insert("style".into(), json!(CUSTOM_MARKS));
            }
        }
        if id == "paragraphStyleOptions" || id == "characterStyleOptions" {
            fields.entry("section".to_string()).or_insert(json!("general"));
        }
        if id == "ruby" {
            fields.entry("section".to_string()).or_insert(json!("cjk.rubyPlacement"));
        }
        Dialog {
            id: id.into(),
            fields,
            unit: Unit::Picas,
            vertical_unit: None,
            contents: None,
            document: None,
            announce_status: false,
            move_pages_source: None,
            preferences: None,
            #[cfg(windows)]
            print_driver: Default::default(),
            #[cfg(unix)]
            print_paper: Default::default(),
        }
    }
    /// A new queue starts with no driver settings and no refusal from the old one.
    #[cfg(windows)]
    pub(crate) fn forget_printer_driver(&mut self) {
        if self.print_driver.error.is_some() {
            self.fields.remove("status");
        }
        self.print_driver = Default::default();
    }

    /// Set a field and report a genuine Find domain/mode transition to the caller.
    pub(crate) fn set_field(&mut self, key: &str, value: Value) -> bool {
        let before =
            (self.id == "findChange" && matches!(key, "scope" | "story" | "mode")).then(|| (find_mode(self) == "object", find_change_params(self)));
        #[cfg(windows)]
        if self.id == "print" && key == "printer" && self.fields.get(key) != Some(&value) {
            self.forget_printer_driver();
        }
        if self.id == "applyParent" && matches!(key, "parent" | "pages") && self.fields.get(key) != Some(&value) {
            self.fields.remove("status");
            self.announce_status = false;
        }
        // Cell Options keeps its Diagonal Lines values in `diagonal`: `lines` and `inFront` are only there, and
        // `diagonal.<key>` names its stroke keys, which share names with the Strokes and Fills keys.
        let diagonal_key = match key {
            "lines" | "inFront" => Some(key),
            _ => key.strip_prefix("diagonal."),
        };
        match diagonal_key {
            Some(k) if self.id == "cellOptions" => {
                if let Some(Value::Object(diagonal)) = self.fields.get_mut("diagonal") {
                    diagonal.insert(k.into(), value);
                }
            }
            _ => {
                self.fields.insert(key.into(), value);
            }
        }
        before.is_some_and(|(object, params)| {
            object != (find_mode(self) == "object") || !designcraft_engine::cmd::same_find_domain(&params, &find_change_params(self))
        })
    }

    pub(crate) fn s(&self, k: &str) -> String {
        match self.fields.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        }
    }
    pub(crate) fn m(&self, k: &str) -> Option<f64> {
        self.m_in(k, self.unit)
    }
    /// A measure where a bare number is in `unit`.
    fn m_in(&self, k: &str, unit: Unit) -> Option<f64> {
        match self.fields.get(k) {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => self.exact(k, s, unit).or_else(|| parse_measure(s, unit).ok()),
            _ => None,
        }
    }
    /// A measure in points ("6", "6 pt", "0p6", "2 mm").
    fn pt(&self, k: &str) -> Option<f64> {
        match self.fields.get(k) {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => self.exact(k, s, self.unit).or_else(|| parse_measure(s, Unit::Points).ok()),
            _ => None,
        }
    }
    /// The points a measure field was committed as, while its text is still what was shown for them: the text is rounded for
    /// display, so reading the points back from it would lose what the field was given ("3 cm" in picas).
    fn exact(&self, k: &str, text: &str, unit: Unit) -> Option<f64> {
        let points = self.fields.get(&format!("_pt.{k}"))?.as_f64()?;
        (designcraft_geom::format_measure(points, unit) == text).then_some(points)
    }
    /// Commits the measure `points` to the field `k`: its text in the document's unit, and the exact points beside it.
    pub(crate) fn set_measure(&mut self, k: &str, points: f64) -> String {
        self.set_measure_in(k, points, self.unit)
    }

    /// [`set_measure`](Self::set_measure) in `unit`: the vertical ruler unit for a height field, which shows and reads
    /// its own unit while the dialog is open.
    pub(crate) fn set_measure_in(&mut self, k: &str, points: f64, unit: Unit) -> String {
        let shown = designcraft_geom::format_measure(points, unit);
        self.fields.insert(k.into(), json!(shown));
        self.fields.insert(format!("_pt.{k}"), json!(points));
        shown
    }
    pub(crate) fn b(&self, k: &str) -> bool {
        self.fields.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    pub(crate) fn n(&self, k: &str) -> Option<f64> {
        match self.fields.get(k) {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

pub(crate) const INDEX_REFERENCE: &str = "index.addReference";
const INDEX_SOURCE: &str = "_indexSource";

fn index_reference_source(app: &DesignApp) -> Option<Value> {
    let st = app.session.active()?;
    let selection = st.selection.text.filter(|t| t.cell.is_none())?;
    let story = st.doc.story(selection.story)?;
    let topic = designcraft_doc::xref::clean(story.slice(selection.range()));
    // Revert preserves the open document's UID but replaces the state this draft was opened from.
    Some(json!({"document": st.uid, "epoch": st.identity_epoch, "selection": selection, "topic": topic}))
}

/// Start Topic with the selected story text without replacing the document's selection.
pub(crate) fn open_index_reference(app: &mut DesignApp) {
    let mut d = Dialog::new("cmd:index.addReference", json!({}));
    if let Some(source) = index_reference_source(app) {
        d.fields.insert("topic".into(), source["topic"].clone());
        d.fields.insert(INDEX_SOURCE.into(), source);
    }
    app.ui.dialog = Some(d);
}

/// Insert Pages…, after page `abs` and with that page's parent, as InDesign's.
pub(crate) fn open_insert_pages(app: &mut DesignApp, abs: usize) {
    let Some(st) = app.session.active() else { return };
    let abs = abs.min(st.doc.page_count().saturating_sub(1));
    let parent = st.doc.page(abs).and_then(|p| p.parent).map_or_else(String::new, |id| id.0.to_string());
    app.ui.dialog = Some(Dialog::new("insertPages", json!({"count": 1, "insert": "after", "page": abs, "parent": parent})));
}

/// The page Apply Parent to Pages… targets when opened from a menu without a clicked page:
/// the selected page when in range, otherwise the page in view.
pub(crate) fn apply_parent_target_page(app: &DesignApp) -> usize {
    app.session
        .active()
        .and_then(|st| st.selection.page.filter(|&p| p < st.doc.page_count()))
        .or_else(|| crate::canvas::current_page(app))
        .unwrap_or(0)
}

/// The Apply Parent to Pages dialog for `ui.dialog.open`, bound to the document active when it opened.
pub(crate) fn apply_parent_dialog(app: &DesignApp, fields: Value) -> Dialog {
    let mut d = Dialog::new("applyParent", fields);
    d.document = app.session.active().map(|st| (st.uid, st.identity_epoch));
    d
}

/// The `"parent"` key shown in the Apply Parent selector (`""` for `[None]`, numeric id string for a parent).
pub(crate) fn apply_parent_selected(d: &Dialog) -> String {
    match d.fields.get("parent") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) if s.is_empty() || s == "[None]" => String::new(),
        Some(Value::Number(n)) => n.as_u64().map_or_else(|| n.to_string(), |id| id.to_string()),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// The `"pages"` text of an Apply Parent dialog, shared by the form and confirmation so what the field displays is
/// always what OK sends.
pub(crate) fn apply_parent_pages_text(d: &Dialog) -> String {
    match d.fields.get("pages") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

fn apply_parent_confirm_parent(d: &Dialog) -> Value {
    let key = apply_parent_selected(d);
    if key.is_empty() {
        Value::Null
    } else if let Ok(id) = key.parse::<u64>() {
        json!(id)
    } else {
        Value::String(key)
    }
}

/// The New Parent or Parent Options dialog for `ui.dialog.open`, bound to the active document and its horizontal units.
pub(crate) fn parent_dialog(app: &DesignApp, id: &str, fields: Value) -> Dialog {
    let mut d = Dialog::new(id, fields);
    if let Some(st) = app.session.active() {
        d.document = Some((st.uid, st.identity_epoch));
        let units = d.fields.get("units").and_then(|v| serde_json::from_value::<Unit>(v.clone()).ok()).unwrap_or(st.doc.settings.horizontal_units);
        d.unit = units;
        d.fields.entry("units").or_insert_with(|| json!(units));
        fill_parent_dialog_defaults(&mut d, &st.doc);
    }
    d
}

/// Store what a menu-opened New Parent or Parent Options dialog starts with (Number of Pages and the
/// page size) for every field the caller left out, so the form shows what is stored and OK sends it.
fn fill_parent_dialog_defaults(d: &mut Dialog, doc: &designcraft_doc::Document) {
    if d.id == "newParent" {
        if !d.fields.contains_key("pages") {
            d.fields.insert("pages".into(), json!(if doc.settings.facing_pages { 2 } else { 1 }));
        }
        if !d.fields.contains_key("width") {
            set_exact_measure(d, "width", doc.settings.page_width);
        }
        if !d.fields.contains_key("height") {
            set_exact_measure(d, "height", doc.settings.page_height);
        }
        return;
    }
    let Some(sp) = d
        .fields
        .get("parent")
        .and_then(Value::as_u64)
        .and_then(|id| doc.parent_index(designcraft_doc::SpreadId(id)))
        .and_then(|i| doc.parents.get(i))
    else {
        return;
    };
    if !d.fields.contains_key("pages") {
        let pages = sp.pages.len().max(1);
        d.fields.insert("pages".into(), json!(pages));
        d.fields.insert("pagesShown".into(), json!(pages));
    }
    let uniform = sp.pages.first().and_then(|p0| {
        sp.pages.iter().all(|p| (p.width - p0.width).abs() < 0.01 && (p.height - p0.height).abs() < 0.01).then_some((p0.width, p0.height))
    });
    for (key, size) in [("width", uniform.map(|s| s.0)), ("height", uniform.map(|s| s.1))] {
        if d.fields.contains_key(key) {
            continue;
        }
        match size {
            Some(pts) => set_exact_measure(d, key, pts),
            None => {
                d.fields.insert(key.into(), json!(""));
            }
        }
        if let Some(v) = d.fields.get(key).cloned() {
            d.fields.insert(format!("{key}Shown"), v);
        }
    }
}

fn check_parent_dialog_document(app: &DesignApp, d: &Dialog, title: &str) -> Result<(), String> {
    let active = app.session.active().map(|st| (st.uid, st.identity_epoch));
    if active.is_none() && d.document.is_none() {
        Err("no document open".into())
    } else if active != d.document {
        Err(format!("{title}: the document the dialog opened on is no longer active"))
    } else {
        Ok(())
    }
}

fn parent_dialog_pages(d: &Dialog) -> Result<u64, String> {
    let max = designcraft_doc::build::MAX_SPREAD_PAGES as f64;
    d.n("pages")
        .filter(|n| n.is_finite() && n.fract() == 0.0 && (1.0..=max).contains(n))
        .map(|n| n as u64)
        .ok_or_else(|| format!("Number of Pages: a whole number from 1 to {}", designcraft_doc::build::MAX_SPREAD_PAGES))
}

fn parent_dialog_dim(d: &Dialog, key: &str, label: &str) -> Result<f64, String> {
    exact_measure(d, key)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 15552.0)
        .ok_or_else(|| format!("{label}: page size out of range (0 < size ≤ 216 in)"))
}

fn confirm_new_parent(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    check_parent_dialog_document(app, d, "New Parent")?;
    let base = d.s("basedOn").parse::<u64>().map_or(Value::Null, |id| json!(id));
    let pages = parent_dialog_pages(d)?;
    let width = parent_dialog_dim(d, "width", "Width")?;
    let height = parent_dialog_dim(d, "height", "Height")?;
    let made = app.run(
        "layout.parents.new",
        json!({
            "prefix": d.s("prefix"),
            "name": d.s("name"),
            "basedOn": base,
            "pages": pages,
            "width": width,
            "height": height,
        }),
    )?;
    if let Some(id) = made.get("id").and_then(Value::as_u64).map(designcraft_doc::SpreadId) {
        crate::panels::pages::select_parent(app, Some(id));
    }
    Ok(made)
}

fn confirm_parent_options(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    check_parent_dialog_document(app, d, "Parent Options")?;
    let base = d.s("basedOn").parse::<u64>().map_or(Value::Null, |id| json!(id));
    let parent = d.fields.get("parent").cloned().unwrap_or(Value::Null);
    let mut p = json!({"parent": parent, "prefix": d.s("prefix"), "name": d.s("name"), "basedOn": base});
    if d.fields.contains_key("pages") && d.fields.get("pages") != d.fields.get("pagesShown") {
        p["pages"] = json!(parent_dialog_pages(d)?);
    }
    if d.fields.contains_key("width") && d.fields.get("width") != d.fields.get("widthShown") {
        p["width"] = json!(parent_dialog_dim(d, "width", "Width")?);
    }
    if d.fields.contains_key("height") && d.fields.get("height") != d.fields.get("heightShown") {
        p["height"] = json!(parent_dialog_dim(d, "height", "Height")?);
    }
    app.run("layout.parents.options", p)
}

/// How Print, Export PDF and Export Images read a typed page range: as the page box names pages,
/// unless the preference shows absolute page numbers.
fn typed_page_numbering(app: &DesignApp) -> PageNumbering {
    if app.session.prefs.absolute_page_numbers { PageNumbering::Absolute } else { PageNumbering::Section }
}

/// [`typed_page_numbering`] as the `pageNumbering` parameter.
fn page_numbering_param(app: &DesignApp) -> Value {
    json!(match typed_page_numbering(app) {
        PageNumbering::Absolute => "absolute",
        PageNumbering::Section => "section",
    })
}

/// Apply Parent to Pages…, prefilled with the 0-based page indices `pages` (shown 1-based in To Pages) and the selected
/// parent, or else the first page's.
pub(crate) fn open_apply_parent(app: &mut DesignApp, pages: &[usize]) {
    let Some(st) = app.session.active() else { return };
    let last = st.doc.page_count().saturating_sub(1);
    let mut pages: Vec<usize> = pages.iter().map(|&p| p.min(last)).collect();
    pages.sort_unstable();
    let abs = pages.first().copied().unwrap_or(0);
    let parent = crate::panels::pages::target_parent(app, &st.doc)
        .or_else(|| match st.doc.page(abs) {
            Some(page) => page.parent,
            None => st.doc.parents.first().map(|p| p.id),
        })
        .map_or_else(String::new, |id| id.0.to_string());
    let mut d = Dialog::new("applyParent", json!({"parent": parent, "pages": format_page_range(&st.doc, &pages, PageNumbering::Absolute)}));
    d.document = Some((st.uid, st.identity_epoch));
    app.ui.dialog = Some(d);
}

/// Move Pages…, bound to the active document identity and page order when the dialog opened.
pub(crate) fn open_move_pages(app: &mut DesignApp, pages: Vec<usize>) {
    let params = if pages.len() > 1 {
        json!({"pages": pages})
    } else {
        let page = pages.first().copied().unwrap_or(0);
        json!({"from": page, "to": page})
    };
    let mut dialog = Dialog::new("cmd:layout.pages.move", params);
    dialog.move_pages_source = app.session.active().map(MovePagesSource::capture);
    app.ui.dialog = Some(dialog);
}

/// Move Pages to Document…: the pages, going to the first other open document, bound to the active
/// document and its page order as Move Pages… is.
pub(crate) fn open_move_pages_to_document(app: &mut DesignApp, pages: Vec<usize>) {
    let active = app.session.active_index();
    let pages_text = app.session.active().map(|st| format_page_range(&st.doc, &pages, PageNumbering::Absolute)).unwrap_or_default();
    let Some(uid) = app.session.documents().iter().enumerate().find(|(i, _)| Some(*i) != active).map(|(_, st)| st.uid) else {
        // Quick Apply and the shortcut list offer the command with one document open.
        let message = crate::i18n::tr(&app.ui.language, "Open another document to move pages to it.").to_string();
        app.status(message);
        return;
    };
    let params = json!({"pages": pages_text, DOCUMENT_UID: uid, "deleteAfterMoving": true});
    let mut dialog = Dialog::new(&format!("cmd:{MOVE_PAGES_TO_DOCUMENT}"), params);
    dialog.move_pages_source = app.session.active().map(MovePagesSource::capture);
    app.ui.dialog = Some(dialog);
}

/// Give `p` the index of the document the draft `d` picked by uid, if it picked one; false when
/// that document has closed since.
fn pass_picked_document(app: &DesignApp, d: &Dialog, p: &mut Map<String, Value>) -> bool {
    let Some(uid) = d.fields.get(DOCUMENT_UID).and_then(Value::as_u64) else { return true };
    let Some(i) = app.session.documents().iter().position(|st| st.uid == uid) else { return false };
    p.insert("document".into(), json!(i));
    true
}

/// Whether `key` of command `cid` is a 1-based page range typed as text: "2" is page 2, not a number.
fn is_page_range_field(cid: &str, key: &str) -> bool {
    key == "pages" && matches!(cid, MOVE_PAGES_TO_DOCUMENT | "layout.pages.copyFromDocument")
}

/// The command Move Pages to Document… runs.
pub(crate) const MOVE_PAGES_TO_DOCUMENT: &str = "layout.pages.moveToDocument";

/// Draft field of a form that picks an open document: its uid, which stays the same when other
/// documents close; OK passes the command the document's index at that moment.
pub(crate) const DOCUMENT_UID: &str = "documentUid";

/// Separators the Convert dialogs offer by name; anything else typed in the field is the
/// separator's own characters.
const SEPARATORS: [(&str, &str); 3] = [("tab", "Tab"), ("comma", "Comma"), ("paragraph", "Paragraph")];

/// The characters a separator field stands for (`table.convertFromText` resolves it the same
/// way), so "comma" and a typed "," are the same separator.
fn resolved_separator(v: &str) -> &str {
    match v {
        "tab" => "\t",
        "comma" => ",",
        "paragraph" => "\n",
        other => other,
    }
}

/// Whether the Convert dialog's two separators are the same (Number of Columns then applies).
fn same_separators(d: &Dialog) -> bool {
    resolved_separator(&d.s("columnSeparator")) == resolved_separator(&d.s("rowSeparator"))
}

/// A count field's value as the commands read it: a whole number is an integer (`as_u64` refuses `2.0`, which is how the
/// spinner stores it), anything else goes through unchanged for the command to refuse. One when unset.
fn whole_number(value: Option<&Value>) -> Value {
    match value {
        None => json!(1),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) if f >= 0.0 && f.fract() == 0.0 && f < u64::MAX as f64 => json!(f as u64),
            _ => Value::Number(n.clone()),
        },
        Some(other) => other.clone(),
    }
}

/// The dialog's chosen table style: none when unset, null or empty (a new table's [Basic Table]).
fn table_style_field(d: &Dialog) -> Option<String> {
    d.fields.get("tableStyle").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

/// The dialog's `tableStyle` as the table commands take it: null for none, the style's name, or
/// a value that is neither (set through `ui.dialog.set`) as it is, for the command to refuse.
fn table_style_value(d: &Dialog) -> Value {
    match d.fields.get("tableStyle") {
        None | Some(Value::String(_)) => table_style_field(d).map_or(Value::Null, Value::String),
        Some(v) => v.clone(),
    }
}

/// Extract once when opened. Cancel is read-only; confirmation adds exactly these colours.
pub(crate) fn open_color_theme(app: &mut DesignApp, params: Value) {
    // The open dialog's preview goes first, so the theme is read from the selection it leaves.
    if let Some(mut old) = app.ui.dialog.take() {
        end_dialog_preview(app, &mut old);
    }
    match app.run("color.extractTheme", params) {
        Ok(mut theme) => {
            theme["name"] = json!("Color Theme");
            app.ui.dialog = Some(Dialog::new("colorTheme", theme));
        }
        Err(message) => app.ui.dialog = Some(Dialog::new("alert", json!({"message": message}))),
    }
}

#[cfg(test)]
mod color_theme_tests {
    use super::*;

    /// A page past the end shows as the last page in the dialog, and Before Page puts the new
    /// page before that one rather than at the end.
    #[test]
    fn insert_pages_before_a_page_past_the_end_goes_before_the_last() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 4, "facingPages": false})).unwrap();
        let ids = |app: &DesignApp| {
            let d = &app.session.doc().unwrap().doc;
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let old = ids(&app);
        app.ui.dialog = Some(Dialog::new("insertPages", json!({"count": 1, "insert": "before", "page": 100, "parent": ""})));
        confirm(&mut app).unwrap();
        let now = ids(&app);
        assert_eq!(now.len(), 5);
        assert_eq!((now[..3].to_vec(), now[4]), (old[..3].to_vec(), old[3]), "the new page is fourth, before the old last page");
    }

    /// The course's chapter 25: Insert Pages as InDesign's. It opens after the page in view with
    /// that page's parent; At Start of Document with B-Cover puts a B page first, and Before Page
    /// with [None] puts a page without a parent before the page chosen.
    #[test]
    fn insert_pages_goes_before_a_page_or_at_the_start_with_the_chosen_parent() {
        use super::table_layout_kit as kit;
        use egui::accesskit::Role;
        use egui_kittest::{Harness, kittest::Queryable};
        // Facing: [1] [2 3] [4].
        let mut app = kit::app(4, false);
        let b = app.run("layout.parents.new", json!({"prefix": "B", "name": "Cover"})).unwrap()["id"].as_u64().unwrap();
        let ids = |app: &DesignApp| -> Vec<u64> {
            let d = &app.session.doc().unwrap().doc;
            (0..d.page_count()).map(|i| d.page(i).unwrap().id.0).collect()
        };
        let old = ids(&app);
        crate::menus::activate(&mut app, "layout.pages.insert", &Value::Null);
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "insertPages");
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 700.0));
        for l in ["Pages:", "Insert:", "Parent:"] {
            assert!(h.query_all_by_label(l).next().is_some(), "{l}");
        }
        // The dropdown named `label`, then its item `choice`.
        let pick = |h: &mut Harness<'_, DesignApp>, label: &str, choice: &str| kit::pick(h, label, choice);
        // After page 1 with A, at first; then At Start of Document, with B-Cover.
        pick(&mut h, "Insert:", "At Start of Document");
        pick(&mut h, "Parent:", "B-Cover");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let now = ids(h.state());
        assert_eq!(now[1..], old[..], "the new page is first");
        let parent = |app: &DesignApp, i: usize| app.session.doc().unwrap().doc.page(i).unwrap().parent.map(|p| p.0);
        assert_eq!(parent(h.state(), 0), Some(b));
        // Before page 4, with [None].
        crate::dialogs::open_insert_pages(h.state_mut(), 0);
        kit::steps(&mut h, 3);
        pick(&mut h, "Insert:", "Before Page");
        pick(&mut h, "Page", "4");
        pick(&mut h, "Parent:", "[None]");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        let then = ids(h.state());
        assert_eq!(then.len(), 6);
        assert_eq!(then[..3], now[..3], "the pages before it stay");
        assert_eq!(then[4..], now[3..], "page 4 and those after it follow the new page");
        assert_eq!(parent(h.state(), 3), None);
    }

    /// The course's chapter 18: Text Frame Options with Preview on shows the columns and the
    /// inset on the page while the dialog is open; Cancel puts the frame back, OK sets them as one
    /// undo step. The Paragraph Spacing Limit is set from the dialog too.
    #[test]
    fn text_frame_options_preview_shows_the_change_until_ok_or_cancel() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [36, 36, 336, 236], "content": "text", "text": "Hello"})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        app.run("selection.set", json!({"ids": [id.0]})).unwrap();
        let opts = |app: &DesignApp| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
        let open = |app: &mut DesignApp| {
            let mut d = Dialog::new("textFrameOptions", json!({}));
            seed_text_frame_options(app, &mut d);
            d
        };
        let mut d = open(&mut app);
        d.fields.insert("columns".into(), json!("3"));
        d.fields.insert("preview".into(), json!(true));
        text_frame_preview(&mut app, &mut d);
        assert_eq!(opts(&app).columns, 3, "previewed on the page");
        d.fields.insert("insetTop".into(), json!("1p0"));
        text_frame_preview(&mut app, &mut d);
        assert_eq!((opts(&app).columns, opts(&app).inset[0]), (3, 12.0), "redone when a field changes");
        d.fields.insert("preview".into(), json!(false));
        text_frame_preview(&mut app, &mut d);
        assert_eq!(opts(&app).columns, 1, "Preview off: the page as it was");
        // A value OK would refuse: the page goes back while the status says why.
        d.fields.insert("preview".into(), json!(true));
        text_frame_preview(&mut app, &mut d);
        assert_eq!(opts(&app).columns, 3);
        let gutter = d.fields.get("gutter").cloned().unwrap_or_default();
        d.fields.insert("gutter".into(), json!("wide"));
        text_frame_preview(&mut app, &mut d);
        assert_eq!(opts(&app).columns, 1, "the page as it was");
        assert!(!d.fields.contains_key(PREVIEWED) && !d.s("status").is_empty());
        d.fields.insert("gutter".into(), gutter);
        d.fields.remove("status");
        // Cancel after a preview: back as it was.
        d.fields.insert("preview".into(), json!(true));
        text_frame_preview(&mut app, &mut d);
        app.ui.dialog = Some(d);
        cancel(&mut app);
        assert_eq!(opts(&app).columns, 1);
        // OK after a preview: set once, one undo step.
        let mut d = open(&mut app);
        d.fields.insert("columns".into(), json!("2"));
        d.fields.insert("verticalJustification".into(), json!("justify"));
        d.fields.insert("paragraphSpacingLimit".into(), json!("2p0"));
        d.fields.insert("preview".into(), json!(true));
        text_frame_preview(&mut app, &mut d);
        app.ui.dialog = Some(d);
        confirm(&mut app).unwrap();
        let o = opts(&app);
        assert_eq!((o.columns, o.vj_paragraph_spacing_limit), (2, 24.0));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(opts(&app).columns, 1, "one undo step");
    }

    /// Opened with the caret on the last line of a frame, Text Frame Options keep acting on that
    /// frame while a preview pushes the caret's line into the next frame of the thread.
    #[test]
    fn text_frame_options_keep_their_frame_while_the_preview_reflows_the_caret() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let text = (0..40).map(|i| format!("Line {i} of the threaded story.")).collect::<Vec<_>>().join(" ");
        let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
        let b = app.run("frame.create", json!({"rect": [36, 200, 300, 700], "content": "text", "text": "", "caret": false})).unwrap();
        let (a, b, sid) =
            (designcraft_doc::ItemId(a["id"].as_u64().unwrap()), designcraft_doc::ItemId(b["id"].as_u64().unwrap()), a["story"].as_u64().unwrap());
        app.run("text.thread", json!({"from": a.0, "to": b.0})).unwrap();
        let shown = |app: &DesignApp, f| {
            let cs = designcraft_compose::compose_story(&app.session.doc().unwrap().doc, designcraft_doc::StoryId(sid), &Default::default());
            cs.frame(f).unwrap().range.clone()
        };
        let caret = shown(&app, a).end - 1;
        app.run("text.select", json!({"story": sid, "anchor": caret})).unwrap();
        let inset = |app: &DesignApp, f| app.session.doc().unwrap().doc.item(f).unwrap().text_frame().unwrap().options.inset[0];
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(&app, &mut d);
        d.fields.insert("inset".into(), json!("2p0"));
        d.fields.insert("preview".into(), json!(true));
        text_frame_preview(&mut app, &mut d);
        assert!(shown(&app, b).contains(&caret), "the preview moved the caret's line into the next frame");
        d.fields.insert("columns".into(), json!("2"));
        text_frame_preview(&mut app, &mut d);
        assert_eq!((inset(&app, a), inset(&app, b)), (24.0, 0.0), "the preview stays on the first frame");
        app.ui.dialog = Some(d);
        confirm(&mut app).unwrap();
        assert_eq!((inset(&app, a), inset(&app, b)), (24.0, 0.0));
    }

    /// With the caret in the oval second frame of a thread whose first frame has uneven insets, the
    /// dialog shows the one Inset of the oval and keeps the link on: both follow the frame it changes.
    #[test]
    fn text_frame_options_from_the_type_tool_show_the_inset_of_the_caret_frame() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let text = (0..40).map(|i| format!("Line {i} of the threaded story.")).collect::<Vec<_>>().join(" ");
        let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
        let b =
            app.run("frame.create", json!({"rect": [36, 200, 300, 700], "shape": "ellipse", "content": "text", "text": "", "caret": false})).unwrap();
        let (a, b, sid) =
            (designcraft_doc::ItemId(a["id"].as_u64().unwrap()), designcraft_doc::ItemId(b["id"].as_u64().unwrap()), a["story"].as_u64().unwrap());
        app.run("text.thread", json!({"from": a.0, "to": b.0})).unwrap();
        app.run("object.textFrameOptions", json!({"ids": [a.0], "inset": [1, 2, 3, 4]})).unwrap();
        let cs = designcraft_compose::compose_story(&app.session.doc().unwrap().doc, designcraft_doc::StoryId(sid), &Default::default());
        let caret = cs.frame(b).unwrap().range.start + 2;
        app.run("text.select", json!({"story": sid, "anchor": caret})).unwrap();
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(&app, &mut d);
        assert_eq!(d.fields.get("_targets"), Some(&json!([b.0])));
        assert!(d.b("_shaped"), "the oval shows one Inset");
        assert!(d.b("insetLinked"), "the first frame's uneven sides do not turn the link off");
    }

    /// A preview shown in one document goes when OK is refused, or Cancel is chosen, after another
    /// document became active.
    #[test]
    fn text_frame_options_preview_goes_from_its_document_after_another_becomes_active() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let make = |app: &mut crate::DesignApp| {
            app.run("file.new", json!({})).unwrap();
            let r = app.run("frame.create", json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
            app.run("text.select", json!({"story": r["story"], "anchor": 2})).unwrap();
            designcraft_doc::ItemId(r["id"].as_u64().unwrap())
        };
        let a = make(&mut app);
        let first = |app: &DesignApp| {
            let st = &app.session.documents()[0];
            (st.doc.item(a).unwrap().text_frame().unwrap().options.columns, st.interaction.is_some())
        };
        let preview = |app: &mut DesignApp| {
            let mut d = Dialog::new("textFrameOptions", json!({}));
            seed_text_frame_options(app, &mut d);
            d.fields.insert("columns".into(), json!("3"));
            d.fields.insert("preview".into(), json!(true));
            text_frame_preview(app, &mut d);
            assert_eq!(first(app), (3, true), "previewed in the first document");
            d
        };
        let d = preview(&mut app);
        make(&mut app);
        app.ui.dialog = Some(d);
        let err = confirm(&mut app).unwrap_err().to_string();
        assert!(err.contains("no longer the active one"), "{err}");
        assert_eq!(first(&app), (1, false), "OK refused: the first document is as it was");
        app.ui.dialog = None;
        app.session.set_active(0);
        let d = preview(&mut app);
        app.session.set_active(1);
        app.ui.dialog = Some(d);
        cancel(&mut app);
        assert_eq!(first(&app), (1, false), "Cancel: the first document is as it was");
    }

    /// A frame the dialog stored that Undo removes: OK is refused instead of changing the frame
    /// made after the Undo, which gets an id of its own.
    #[test]
    fn text_frame_options_from_the_type_tool_are_refused_after_undo_removes_the_frame() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "First"})).unwrap();
        app.run("text.select", json!({"story": a["story"], "anchor": 1})).unwrap();
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(&app, &mut d);
        d.fields.insert("columns".into(), json!("3"));
        app.run("edit.undo", json!({})).unwrap();
        let b = app.run("frame.create", json!({"rect": [36, 200, 300, 300], "content": "text", "text": "Second"})).unwrap();
        assert_ne!(a["id"], b["id"], "the new frame doesn't take the undone frame's id");
        app.run("text.select", json!({"story": b["story"], "anchor": 1})).unwrap();
        app.ui.dialog = Some(d);
        let err = confirm(&mut app).unwrap_err().to_string();
        assert!(err.contains("changed after the dialog opened"), "{err}");
        let b = designcraft_doc::ItemId(b["id"].as_u64().unwrap());
        assert_eq!(app.session.doc().unwrap().doc.item(b).unwrap().text_frame().unwrap().options.columns, 1, "the new frame is unchanged");
    }

    /// Undo while the preview is shown acts on the document without the preview, and OK does not
    /// put back the document from before the Undo.
    #[test]
    fn undo_during_a_text_frame_options_preview_is_kept() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let columns =
            |app: &DesignApp, id: designcraft_doc::ItemId| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.columns;
        let open = |app: &mut DesignApp| {
            let mut d = Dialog::new("textFrameOptions", json!({}));
            seed_text_frame_options(app, &mut d);
            d.fields.insert("columns".into(), json!("3"));
            d.fields.insert("preview".into(), json!(true));
            text_frame_preview(app, &mut d);
            app.ui.dialog = Some(d);
        };
        // Typing: the frames the dialog took are refused, and the Undo stays.
        app.run("file.new", json!({})).unwrap();
        let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "First"})).unwrap();
        let b = app.run("frame.create", json!({"rect": [36, 200, 300, 300], "content": "text", "text": "Second", "caret": false})).unwrap();
        let (a_id, b_id) = (designcraft_doc::ItemId(a["id"].as_u64().unwrap()), designcraft_doc::ItemId(b["id"].as_u64().unwrap()));
        app.run("text.select", json!({"story": a["story"], "anchor": 1})).unwrap();
        open(&mut app);
        assert_eq!(columns(&app, a_id), 3, "previewed");
        app.run("edit.undo", json!({})).unwrap();
        let err = confirm(&mut app).unwrap_err().to_string();
        assert!(err.contains("changed after the dialog opened"), "{err}");
        assert!(app.session.doc().unwrap().doc.item(b_id).is_none(), "the Undo is kept");
        assert_eq!(columns(&app, a_id), 1);
        // A selected frame: OK applies the options to the document the Undo left.
        app.ui.dialog = None;
        let b = app.run("frame.create", json!({"rect": [36, 200, 300, 300], "content": "text", "text": "Second", "caret": false})).unwrap();
        let b_id = designcraft_doc::ItemId(b["id"].as_u64().unwrap());
        app.run("selection.set", json!({"ids": [a_id.0]})).unwrap();
        open(&mut app);
        app.run("edit.undo", json!({})).unwrap();
        confirm(&mut app).unwrap();
        assert!(app.session.doc().unwrap().interaction.is_none());
        assert!(app.session.doc().unwrap().doc.item(b_id).is_none(), "the Undo is kept");
        assert_eq!(columns(&app, a_id), 3);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(columns(&app, a_id), 1, "OK is one undo step");
        assert!(app.session.doc().unwrap().doc.item(b_id).is_none());
    }

    /// Undo during a Create Guides preview is kept when the dialog is canceled.
    #[test]
    fn undo_during_a_create_guides_preview_is_kept() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        app.ui.dialog = Some(d);
        app.run("edit.undo", json!({})).unwrap();
        cancel(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, before, "the frame stays undone and the guides go");
        assert!(st.interaction.is_none());
    }

    /// Undo run by a script during a Create Guides preview is kept when the dialog is canceled.
    #[test]
    fn undo_in_a_script_during_a_preview_is_kept() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        app.ui.dialog = Some(d);
        app.run("script.run", json!({"text": "edit.undo"})).unwrap();
        cancel(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, before, "the frame stays undone and the guides go");
        assert!(st.interaction.is_none());
    }

    /// A script that fails before its Undo leaves the document as it was: the preview is shown
    /// again on the next update, and Cancel puts back the document from before the preview.
    #[test]
    fn a_script_that_fails_before_its_undo_keeps_the_document() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        let previewed = app.session.active().unwrap().doc.clone();
        app.ui.dialog = Some(d);
        assert!(app.run("script.run", json!({"text": "nope.command\nedit.undo"})).is_err());
        assert_eq!(app.session.active().unwrap().doc, before, "nothing was undone");
        let mut d = app.ui.dialog.take().expect("the dialog is open");
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        app.ui.dialog = Some(d);
        assert_eq!(app.session.active().unwrap().doc, previewed, "the preview is shown again");
        cancel(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, before, "Cancel keeps the frame and takes the guides away");
        assert!(st.interaction.is_none());
    }

    /// Undo in another document leaves a dialog's preview alone, and that document's own
    /// interaction too: Cancel in the preview's document still puts that document back.
    #[test]
    fn undo_in_another_document_keeps_a_dialogs_preview() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert_ne!(app.session.active().unwrap().doc, before, "previewed");
        app.ui.dialog = Some(d);
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        app.session.begin_interaction("Move").unwrap();
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.active().unwrap().interaction.is_some(), "the second document's own interaction stays");
        app.session.cancel_interaction();
        app.session.set_active(0);
        cancel(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, before, "Cancel puts the first document back");
        assert!(st.interaction.is_none());
    }

    /// OK, and Preview switched off, end a Create Guides preview in the document it is shown in
    /// while another document is active, and leave that document's own interaction alone.
    #[test]
    fn a_create_guides_preview_ends_in_its_own_document() {
        let open = |app: &mut DesignApp| {
            app.run("file.new", json!({})).unwrap();
            let before = app.session.active().unwrap().doc.clone();
            let mut d = Dialog::new(
                "createGuides",
                json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
            );
            layout_dialog_preview(app, &mut d, "layout.createGuides", "Create Guides");
            assert_ne!(app.session.active().unwrap().doc, before, "previewed");
            app.run("file.new", json!({})).unwrap();
            (d, before)
        };
        // OK with the second document active.
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let (d, before) = open(&mut app);
        app.ui.dialog = Some(d);
        confirm(&mut app).unwrap();
        let first = &app.session.documents()[0];
        assert_eq!(first.doc, before, "the preview goes from the first document");
        assert!(first.interaction.is_none());
        // Preview off with the second document active and in a gesture of its own.
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let (mut d, before) = open(&mut app);
        app.session.begin_interaction("Move").unwrap();
        d.fields.insert("preview".into(), json!(false));
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert!(app.session.active().unwrap().interaction.is_some(), "the second document's own interaction stays");
        let first = &app.session.documents()[0];
        assert_eq!(first.doc, before, "the preview goes from the first document");
        assert!(first.interaction.is_none());
    }

    /// A field changed while another document is active does not write the preview into that
    /// document, or into its own interaction; the status line says why, and the preview follows
    /// the field again once its document is active. Preview off there ends the preview in its own
    /// document and clears the reason.
    #[test]
    fn a_preview_is_not_written_into_another_document() {
        type Writer = fn(&mut DesignApp, &mut Dialog);
        let guides: Writer = |app, d| layout_dialog_preview(app, d, "layout.createGuides", "Create Guides");
        let cases: [(&str, Value, &str, Value, Writer); 4] = [
            (
                "createGuides",
                json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
                "rows",
                json!("3"),
                guides,
            ),
            (STEP_AND_REPEAT, json!({"count": "2", "preview": true}), "count", json!("3"), step_and_repeat_preview),
            ("textFrameOptions", json!({"columns": "2", "preview": true}), "columns", json!("3"), text_frame_preview),
            ("hyphenation", json!({"hyphMinWord": 6, "preview": true}), "hyphMinWord", json!(8), hyphenation_preview),
        ];
        for (id, fields, key, value, write) in cases {
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            let frame = |app: &mut DesignApp| {
                app.run("file.new", json!({})).unwrap();
                let f = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Text", "caret": false})).unwrap();
                app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
            };
            frame(&mut app);
            let mut d = Dialog::new(id, json!({}));
            if id == "textFrameOptions" {
                seed_text_frame_options(&app, &mut d);
            }
            let shown = fields[key].clone();
            for (k, v) in fields.as_object().unwrap() {
                d.fields.insert(k.clone(), v.clone());
            }
            let before = app.session.active().unwrap().doc.clone();
            write(&mut app, &mut d);
            let first = app.session.active().unwrap().doc.clone();
            assert!(app.session.active().unwrap().interaction.is_some(), "{id}: previewed {:?}", d.fields.get("status"));
            frame(&mut app);
            app.session.begin_interaction("Move").unwrap();
            let second = app.session.active().unwrap().doc.clone();
            d.fields.insert(key.into(), value.clone());
            write(&mut app, &mut d);
            assert_eq!(app.session.active().unwrap().doc, second, "{id}: the second document is not changed");
            assert_eq!(app.session.active().unwrap().interaction.as_ref().map(|it| it.label.as_str()), Some("Move"), "{id}: its interaction stays");
            assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_IN_OTHER_DOCUMENT)), "{id}");
            assert_eq!(app.session.documents()[0].doc, first, "{id}: the first document keeps its preview");
            // The field goes back to the value shown before the first document is active again:
            // the reason goes, and the preview stays as it is.
            d.fields.insert(key.into(), shown);
            app.session.cancel_interaction();
            app.session.set_active(0);
            write(&mut app, &mut d);
            assert!(!d.fields.contains_key("status"), "{id}: {:?}", d.fields.get("status"));
            assert_eq!(app.session.active().unwrap().doc, first, "{id}");
            d.fields.insert(key.into(), value.clone());
            write(&mut app, &mut d);
            assert!(!d.fields.contains_key("status"), "{id}: {:?}", d.fields.get("status"));
            assert_ne!(app.session.active().unwrap().doc, first, "{id}: the preview follows the field");
            // Preview off with the second document active.
            app.session.set_active(1);
            write(&mut app, &mut d);
            assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_IN_OTHER_DOCUMENT)), "{id}");
            d.fields.insert("preview".into(), json!(false));
            write(&mut app, &mut d);
            assert!(!d.fields.contains_key("status"), "{id}: {:?}", d.fields.get("status"));
            let first = &app.session.documents()[0];
            assert_eq!(first.doc, before, "{id}: the preview goes from the first document");
            assert!(first.interaction.is_none(), "{id}");
        }
    }

    /// A Text Frame Options preview at a text caret stays in its document while another document
    /// is active, also when that document has no frame the dialog could take.
    #[test]
    fn a_text_frame_options_preview_stays_while_another_document_is_active() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let a = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "First"})).unwrap();
        app.run("text.select", json!({"story": a["story"], "anchor": 1})).unwrap();
        let mut d = Dialog::new("textFrameOptions", json!({}));
        seed_text_frame_options(&app, &mut d);
        d.fields.insert("columns".into(), json!("2"));
        d.fields.insert("preview".into(), json!(true));
        text_frame_preview(&mut app, &mut d);
        let previewed = app.session.active().unwrap().doc.clone();
        app.run("file.new", json!({})).unwrap();
        d.fields.insert("columns".into(), json!("3"));
        text_frame_preview(&mut app, &mut d);
        assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_IN_OTHER_DOCUMENT)));
        let first = &app.session.documents()[0];
        assert_eq!(first.doc, previewed, "the preview stays");
        assert!(first.interaction.is_some());
    }

    /// OK in Create Guides waits while the active document has an interaction of its own: the
    /// dialog stays open with the reason, and nothing changes in either document until it ends.
    #[test]
    fn create_guides_ok_waits_for_another_documents_interaction() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        let previewed = app.session.active().unwrap().doc.clone();
        app.ui.dialog = Some(d);
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        app.session.begin_interaction("Move").unwrap();
        let second = app.session.active().unwrap().doc.clone();
        let err = confirm(&mut app).unwrap_err();
        assert_eq!(err, FINISH_OPEN_INTERACTION);
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(d.fields.get("status"), Some(&json!(FINISH_OPEN_INTERACTION)));
        assert_eq!(app.session.active().unwrap().doc, second, "no guides in the second document");
        assert!(app.session.active().unwrap().interaction.is_some());
        assert_eq!(app.session.documents()[0].doc, previewed, "the preview stays");
        // Once the interaction ends, OK makes the guides in the active document.
        app.session.cancel_interaction();
        let second = app.session.active().unwrap().doc.clone();
        confirm(&mut app).unwrap();
        assert!(app.ui.dialog.is_none());
        assert_ne!(app.session.active().unwrap().doc, second, "the guides are made");
        let first = &app.session.documents()[0];
        assert_eq!(first.doc, before, "the preview goes from the first document");
        assert!(first.interaction.is_none());
    }

    /// OK refused for a value that does not parse keeps the preview's document: once the value is
    /// fixed with another document active, the preview does not start in that document.
    #[test]
    fn a_refused_ok_keeps_the_previews_document() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        d.fields.insert("rowGutter".into(), json!("x"));
        app.ui.dialog = Some(d);
        assert!(confirm(&mut app).is_err());
        let mut d = app.ui.dialog.take().expect("the dialog stays open");
        assert_eq!(app.session.documents()[0].doc, before, "the preview goes while the value is refused");
        app.run("file.new", json!({})).unwrap();
        let second = app.session.active().unwrap().doc.clone();
        d.fields.insert("rowGutter".into(), json!("0"));
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_IN_OTHER_DOCUMENT)));
        let st = app.session.active().unwrap();
        assert_eq!(st.doc, second, "no preview in the second document");
        assert!(st.interaction.is_none());
    }

    /// A Hyphenation preview refused for its settings tries them again once OK's reason replaced
    /// the refusal's on the status line, so the refusal's reason shows again.
    #[test]
    fn a_hyphenation_refusal_shows_again_after_ok_was_refused() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Text", "caret": false})).unwrap();
        app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
        let mut d = Dialog::new("hyphenation", json!({"hyphMinWord": -1, "preview": true}));
        hyphenation_preview(&mut app, &mut d);
        let refused = d.fields.get("status").cloned().expect("the settings are refused");
        app.session.begin_interaction("Move").unwrap();
        app.ui.dialog = Some(d);
        assert_eq!(confirm(&mut app).unwrap_err(), FINISH_OPEN_INTERACTION);
        let mut d = app.ui.dialog.take().expect("the dialog stays open");
        app.session.cancel_interaction();
        hyphenation_preview(&mut app, &mut d);
        assert_eq!(d.fields.get("status"), Some(&refused));
    }

    /// A script started in another document that makes the preview's document active and undoes
    /// there acts on that document without the preview, and Cancel then keeps the undo.
    #[test]
    fn a_script_that_undoes_in_the_previews_document_ends_the_preview() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let empty = app.session.active().unwrap().doc.clone();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        app.ui.dialog = Some(d);
        app.run("file.new", json!({})).unwrap();
        app.run("script.run", json!({"text": "file.activate {\"index\": 0}\nedit.undo"})).unwrap();
        let first = &app.session.documents()[0];
        assert_eq!(first.doc, empty, "Undo takes the frame away, not the preview");
        assert!(first.interaction.is_none());
        cancel(&mut app);
        assert_eq!(app.session.documents()[0].doc, empty, "Cancel keeps the undo");
    }

    /// Effects opened in another document ends the open dialog's preview in its own document.
    #[test]
    fn opening_effects_ends_another_documents_preview() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert_ne!(app.session.active().unwrap().doc, before, "previewed");
        app.ui.dialog = Some(d);
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
        crate::effects_dialog::open(&mut app, "transparency").unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(crate::effects_dialog::ID));
        let first = &app.session.documents()[0];
        assert_eq!(first.doc, before, "the preview goes from the first document");
        assert!(first.interaction.is_none());
    }

    /// Undo in the preview's document keeps that document as the preview's: the preview does not
    /// start in another document made active before it is shown again, and starts again once its
    /// own document is active. Preview off in the other document then lets the dialog go.
    #[test]
    fn undo_keeps_a_dialogs_preview_in_its_document() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let write = |app: &mut DesignApp| {
            let mut d = app.ui.dialog.take().expect("the dialog is open");
            layout_dialog_preview(app, &mut d, "layout.createGuides", "Create Guides");
            app.ui.dialog = Some(d);
        };
        let status = |app: &DesignApp| app.ui.dialog.as_ref().and_then(|d| d.fields.get("status").cloned());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        app.run("frame.create", json!({"rect": [36, 320, 300, 500]})).unwrap();
        app.ui.dialog = Some(Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        ));
        write(&mut app);
        assert!(app.session.active().unwrap().interaction.is_some(), "previewed");
        app.run("edit.undo", json!({})).unwrap();
        let undone = app.session.active().unwrap().doc.clone();
        app.run("file.new", json!({})).unwrap();
        let second = app.session.active().unwrap().doc.clone();
        write(&mut app);
        assert_eq!(app.session.active().unwrap().doc, second, "no preview in the second document");
        assert!(app.session.active().unwrap().interaction.is_none());
        assert_eq!(status(&app), Some(json!(PREVIEW_IN_OTHER_DOCUMENT)));
        assert_eq!(app.session.documents()[0].doc, undone);
        // Back in the first document the preview is shown again.
        app.session.set_active(0);
        write(&mut app);
        assert_eq!(status(&app), None);
        assert!(app.session.active().unwrap().interaction.is_some(), "the preview starts again");
        assert_ne!(app.session.active().unwrap().doc, undone);
        // A second Undo there, then Preview off in the second document.
        app.run("edit.undo", json!({})).unwrap();
        let undone = app.session.active().unwrap().doc.clone();
        app.session.set_active(1);
        write(&mut app);
        assert_eq!(status(&app), Some(json!(PREVIEW_IN_OTHER_DOCUMENT)));
        if let Some(d) = app.ui.dialog.as_mut() {
            d.fields.insert("preview".into(), json!(false));
        }
        write(&mut app);
        assert_eq!(status(&app), None);
        assert!(!app.ui.dialog.as_ref().unwrap().fields.contains_key(PREVIEW_DOC));
        assert_eq!(app.session.documents()[0].doc, undone);
        assert!(app.session.documents().iter().all(|st| st.interaction.is_none()));
    }

    /// When the preview's document is closed, the next update starts the preview in the active
    /// document instead of waiting for a document that is gone.
    #[test]
    fn a_preview_starts_again_after_its_document_closes() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let write = |app: &mut DesignApp| {
            let mut d = app.ui.dialog.take().expect("the dialog is open");
            layout_dialog_preview(app, &mut d, "layout.createGuides", "Create Guides");
            app.ui.dialog = Some(d);
        };
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
        app.ui.dialog = Some(Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        ));
        write(&mut app);
        app.run("edit.undo", json!({})).unwrap();
        app.run("file.new", json!({})).unwrap();
        let second = app.session.active().unwrap().doc.clone();
        app.session.close_document(0);
        assert_eq!(app.session.documents().len(), 1);
        write(&mut app);
        write(&mut app);
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.fields.get("status"), None);
        assert!(app.session.active().unwrap().interaction.is_some(), "the preview starts in the open document");
        assert_ne!(app.session.active().unwrap().doc, second);
    }

    /// OK waits while a gesture begun in the preview's document has replaced the preview's
    /// interaction, and Cancel leaves that gesture open.
    #[test]
    fn ok_waits_for_a_gesture_that_replaced_a_dialogs_preview() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let gesture = |app: &DesignApp| app.session.active().unwrap().interaction.as_ref().map(|it| it.label.clone());
        app.run("file.new", json!({})).unwrap();
        let mut d = Dialog::new(
            "createGuides",
            json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
        );
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        app.ui.dialog = Some(d);
        // An open interaction refuses another, so the preview's ends before the gesture begins.
        app.session.cancel_interaction();
        app.session.begin_interaction("Move").unwrap();
        assert_eq!(confirm(&mut app).unwrap_err(), FINISH_OPEN_INTERACTION);
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(d.fields.get("status"), Some(&json!(FINISH_OPEN_INTERACTION)));
        assert_eq!(gesture(&app).as_deref(), Some("Move"), "OK leaves the gesture open");
        cancel(&mut app);
        assert!(app.ui.dialog.is_none());
        assert_eq!(gesture(&app).as_deref(), Some("Move"), "Cancel leaves the gesture open");
    }

    /// A preview does not start while a gesture is open in its document, before it is first shown
    /// or after Undo ended it: the gesture stays, and the reason is on the status line until the
    /// gesture ends.
    #[test]
    fn a_preview_does_not_replace_an_open_gesture() {
        let fields = json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true});
        for after_undo in [false, true] {
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            let write = |app: &mut DesignApp| {
                let mut d = app.ui.dialog.take().expect("the dialog is open");
                layout_dialog_preview(app, &mut d, "layout.createGuides", "Create Guides");
                app.ui.dialog = Some(d);
            };
            let status = |app: &DesignApp| app.ui.dialog.as_ref().and_then(|d| d.fields.get("status").cloned());
            app.run("file.new", json!({})).unwrap();
            app.run("frame.create", json!({"rect": [36, 36, 300, 300]})).unwrap();
            app.ui.dialog = Some(Dialog::new("createGuides", fields.clone()));
            if after_undo {
                write(&mut app);
                app.run("edit.undo", json!({})).unwrap();
            }
            app.session.begin_interaction("Move").unwrap();
            let moving = app.session.active().unwrap().doc.clone();
            write(&mut app);
            let st = app.session.active().unwrap();
            assert_eq!(st.interaction.as_ref().map(|it| it.label.as_str()), Some("Move"), "after Undo {after_undo}: the gesture stays");
            assert_eq!(st.doc, moving, "after Undo {after_undo}");
            assert_eq!(status(&app), Some(json!(PREVIEW_REPLACED)), "after Undo {after_undo}");
            app.session.cancel_interaction();
            write(&mut app);
            assert_eq!(status(&app), None, "after Undo {after_undo}");
            assert_eq!(app.session.active().unwrap().interaction.as_ref().map(|it| it.label.as_str()), Some("Create Guides"));
        }
    }

    /// Turning Preview off while another gesture waits clears the waiting reason, also when the
    /// dialog never showed a preview; the gesture stays open.
    #[test]
    fn preview_off_clears_the_waiting_reason() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let fields = json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true});
        app.run("file.new", json!({})).unwrap();
        app.session.begin_interaction("Move").unwrap();
        let mut d = Dialog::new("createGuides", fields);
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_REPLACED)));
        d.fields.insert("preview".into(), json!(false));
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert_eq!(d.fields.get("status"), None);
        assert_eq!(app.session.active().unwrap().interaction.as_ref().map(|it| it.label.as_str()), Some("Move"));
    }

    /// A Color Theme request in place of a previewing dialog takes that dialog's preview off.
    #[test]
    fn color_theme_request_ends_the_open_preview() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let fields = json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true});
        app.run("file.new", json!({})).unwrap();
        let mut d = Dialog::new("createGuides", fields);
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        app.ui.dialog = Some(d);
        assert!(app.session.active().unwrap().interaction.is_some(), "the preview is shown");
        open_color_theme(&mut app, json!({}));
        assert!(app.session.active().unwrap().interaction.is_none(), "the preview is gone");
    }

    /// `effects.dialog` refuses with an error when there is no document or nothing is selected.
    #[test]
    fn effects_dialog_refusals_are_errors() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert!(crate::effects_dialog::open(&mut app, "transparency").is_err(), "no document");
        app.run("file.new", json!({})).unwrap();
        assert_eq!(crate::effects_dialog::open(&mut app, "transparency").unwrap_err(), "Select an object.");
        assert!(app.ui.dialog.is_none());
    }

    /// A preview begun by a command after the dialog's preview was canceled is not the dialog's,
    /// also with the dialog's label at the revision the dialog's began at: a field change is not
    /// written into it, OK waits, and Cancel leaves it open.
    #[test]
    fn a_preview_with_the_dialogs_label_is_not_the_dialogs() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let fields = json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true});
        app.run("file.new", json!({})).unwrap();
        let mut d = Dialog::new("createGuides", fields.clone());
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        let began = app.session.active().unwrap().interaction.as_ref().unwrap().revision;
        app.run("edit.cancelPreview", json!({})).unwrap();
        let params = layout_dialog_params(&d).unwrap();
        app.run("edit.preview", json!({"label": "Create Guides", "command": "layout.createGuides", "params": params})).unwrap();
        let it = app.session.active().unwrap().interaction.as_ref().unwrap();
        assert_eq!((it.label.as_str(), it.revision), ("Create Guides", began), "the same label and revision");
        let other = app.session.active().unwrap().doc.clone();
        d.fields.insert("rows".into(), json!("3"));
        layout_dialog_preview(&mut app, &mut d, "layout.createGuides", "Create Guides");
        assert_eq!(app.session.active().unwrap().doc, other, "nothing is written into the other preview");
        assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_REPLACED)));
        app.ui.dialog = Some(d);
        assert_eq!(confirm(&mut app).unwrap_err(), FINISH_OPEN_INTERACTION);
        cancel(&mut app);
        assert!(app.ui.dialog.is_none());
        assert_eq!(app.session.active().unwrap().doc, other, "Cancel leaves the other preview");
        assert!(app.session.active().unwrap().interaction.is_some());
    }

    /// A field changed while a gesture begun in the preview's document has replaced the preview
    /// is not written into that gesture; the status line says why. Once the gesture ends, Preview
    /// is off and no other preview is written on the document the gesture left until it is on
    /// again.
    #[test]
    fn a_preview_is_not_written_into_a_gesture_that_replaced_it() {
        type Writer = fn(&mut DesignApp, &mut Dialog);
        let guides: Writer = |app, d| layout_dialog_preview(app, d, "layout.createGuides", "Create Guides");
        let cases: [(&str, Value, &str, Value, Writer); 4] = [
            (
                "createGuides",
                json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true}),
                "rows",
                json!("3"),
                guides,
            ),
            (STEP_AND_REPEAT, json!({"count": "2", "preview": true}), "count", json!("3"), step_and_repeat_preview),
            ("textFrameOptions", json!({"columns": "2", "preview": true}), "columns", json!("3"), text_frame_preview),
            ("hyphenation", json!({"hyphMinWord": 6, "preview": true}), "hyphMinWord", json!(8), hyphenation_preview),
        ];
        for (id, fields, key, value, write) in cases {
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({})).unwrap();
            let f = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Text", "caret": false})).unwrap();
            app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
            let mut d = Dialog::new(id, json!({}));
            if id == "textFrameOptions" {
                seed_text_frame_options(&app, &mut d);
            }
            for (k, v) in fields.as_object().unwrap() {
                d.fields.insert(k.clone(), v.clone());
            }
            write(&mut app, &mut d);
            assert!(app.session.active().unwrap().interaction.is_some(), "{id}: previewed {:?}", d.fields.get("status"));
            // An open interaction refuses another, so the preview's ends before the gesture begins.
            app.session.cancel_interaction();
            app.session.begin_interaction("Move").unwrap();
            let moving = app.session.active().unwrap().doc.clone();
            d.fields.insert(key.into(), value.clone());
            write(&mut app, &mut d);
            let st = app.session.active().unwrap();
            assert_eq!(st.doc, moving, "{id}: nothing is written into the gesture");
            assert_eq!(st.interaction.as_ref().map(|it| it.label.as_str()), Some("Move"), "{id}: the gesture stays");
            assert!(st.interaction.as_ref().is_some_and(|it| it.preview.is_none()), "{id}: the gesture has no dialog preview");
            assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_REPLACED)), "{id}");
            // Once the gesture ends, Preview is off and no other preview starts on what it left.
            app.session.cancel_interaction();
            let ended = app.session.active().unwrap().doc.clone();
            for _ in 0..2 {
                write(&mut app, &mut d);
                assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_ENDED)), "{id}");
                assert_eq!(d.fields.get("preview"), Some(&json!(false)), "{id}");
                let st = app.session.active().unwrap();
                assert_eq!(st.doc, ended, "{id}: no other preview");
                assert!(st.interaction.is_none(), "{id}");
            }
            end_dialog_preview(&mut app, &mut d);
            assert_eq!(app.session.active().unwrap().doc, ended, "{id}: Cancel leaves the document as the gesture left it");
            // Preview on again shows the preview on the document as it is now, and the reason goes.
            d.fields.insert("preview".into(), json!(true));
            write(&mut app, &mut d);
            assert!(!d.fields.contains_key("status"), "{id}: {:?}", d.fields.get("status"));
            assert!(app.session.active().unwrap().interaction.is_some(), "{id}: previewed again");
        }
    }

    /// Preview turned off once a replacing gesture has ended is announced through the live region,
    /// once, as the status line says it.
    #[test]
    fn the_preview_ended_status_is_announced() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        app.egui_ctx = Some(ctx.clone());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Text", "caret": false})).unwrap();
        app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
        let mut d = Dialog::new("hyphenation", json!({}));
        d.fields.insert("hyphMinWord".into(), json!(6));
        d.fields.insert("preview".into(), json!(true));
        hyphenation_preview(&mut app, &mut d);
        assert!(app.session.active().unwrap().interaction.is_some(), "{:?}", d.fields.get("status"));
        app.session.cancel_interaction();
        app.session.begin_interaction("Move").unwrap();
        d.fields.insert("hyphMinWord".into(), json!(8));
        hyphenation_preview(&mut app, &mut d);
        assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_REPLACED)));
        assert!(!craft_ui::runtime::frame::take_output(&ctx).announcements.iter().any(|a| a == PREVIEW_ENDED), "nothing is announced yet");
        app.session.cancel_interaction();
        for _ in 0..2 {
            hyphenation_preview(&mut app, &mut d);
            assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_ENDED)));
        }
        let announced = craft_ui::runtime::frame::take_output(&ctx).announcements;
        assert_eq!(announced.iter().filter(|a| a.as_str() == PREVIEW_ENDED).count(), 1, "{announced:?}");
    }

    /// A field that takes the preview off the page while Preview stays on (a value OK would
    /// refuse, or every field back to the value shown) keeps the preview's document: with another
    /// document active, the corrected field is not previewed there, and the preview starts again
    /// once its own document is active.
    #[test]
    fn a_preview_taken_off_by_a_field_stays_with_its_document() {
        for back_to_shown in [false, true] {
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            let frame = |app: &mut DesignApp| {
                app.run("file.new", json!({})).unwrap();
                let f = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Text", "caret": false})).unwrap();
                app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
            };
            frame(&mut app);
            let mut d = Dialog::new("textFrameOptions", json!({}));
            seed_text_frame_options(&app, &mut d);
            let shown = d.fields.get("columns").cloned().unwrap_or_default();
            d.fields.insert("columns".into(), json!("2"));
            d.fields.insert("preview".into(), json!(true));
            let before = app.session.active().unwrap().doc.clone();
            text_frame_preview(&mut app, &mut d);
            assert!(app.session.active().unwrap().interaction.is_some(), "{back_to_shown}: previewed {:?}", d.fields.get("status"));
            d.fields.insert("columns".into(), if back_to_shown { shown } else { json!("two") });
            text_frame_preview(&mut app, &mut d);
            let first = &app.session.documents()[0];
            assert_eq!(first.doc, before, "{back_to_shown}: the preview goes from the page");
            assert!(first.interaction.is_none(), "{back_to_shown}");
            frame(&mut app);
            let second = app.session.active().unwrap().doc.clone();
            d.fields.insert("columns".into(), json!("3"));
            text_frame_preview(&mut app, &mut d);
            let st = app.session.active().unwrap();
            assert_eq!(st.doc, second, "{back_to_shown}: no preview in the second document");
            assert!(st.interaction.is_none(), "{back_to_shown}");
            assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_IN_OTHER_DOCUMENT)), "{back_to_shown}");
            app.session.set_active(0);
            text_frame_preview(&mut app, &mut d);
            assert!(!d.fields.contains_key("status"), "{back_to_shown}: {:?}", d.fields.get("status"));
            let st = app.session.active().unwrap();
            assert!(st.interaction.is_some(), "{back_to_shown}: the preview starts again in the first document");
            assert_ne!(st.doc, before, "{back_to_shown}");
            assert_eq!(app.session.documents()[1].doc, second, "{back_to_shown}");
        }
    }

    /// A Hyphenation preview of settings the paragraphs refuse keeps its document and its reason:
    /// another document is not previewed, and back in the first document the reason shows again.
    #[test]
    fn a_refused_hyphenation_preview_shows_its_reason_again_in_its_document() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let frame = |app: &mut DesignApp| {
            app.run("file.new", json!({})).unwrap();
            let f = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Text", "caret": false})).unwrap();
            app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
        };
        frame(&mut app);
        let before = app.session.active().unwrap().doc.clone();
        let mut d = Dialog::new("hyphenation", json!({"hyphMinWord": "many", "preview": true}));
        hyphenation_preview(&mut app, &mut d);
        let refused = d.fields.get("status").cloned().expect("the reason shows");
        assert_ne!(refused, json!(PREVIEW_IN_OTHER_DOCUMENT));
        assert_eq!(app.session.active().unwrap().doc, before);
        assert!(app.session.active().unwrap().interaction.is_none());
        frame(&mut app);
        let second = app.session.active().unwrap().doc.clone();
        hyphenation_preview(&mut app, &mut d);
        assert_eq!(d.fields.get("status"), Some(&json!(PREVIEW_IN_OTHER_DOCUMENT)));
        assert_eq!(app.session.active().unwrap().doc, second, "no preview in the second document");
        assert!(app.session.active().unwrap().interaction.is_none());
        app.session.set_active(0);
        hyphenation_preview(&mut app, &mut d);
        assert_eq!(d.fields.get("status"), Some(&refused), "the reason shows again");
        assert_eq!(app.session.active().unwrap().doc, before);
        assert!(app.session.active().unwrap().interaction.is_none());
    }

    /// A dialog that names a preview but records no interaction does not own the interaction open
    /// in that document: OK waits for it, and Cancel leaves it open.
    #[test]
    fn a_dialog_without_a_recorded_interaction_does_not_own_an_open_one() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let uid = app.session.active().unwrap().uid;
        app.session.begin_interaction("Move").unwrap();
        let gesture = |app: &DesignApp| app.session.active().unwrap().interaction.as_ref().map(|it| it.label.clone());
        let fields = json!({"rows": "2", "columns": "2", "rowGutter": "0", "columnGutter": "0", "fitTo": "page", "preview": true, PREVIEWED: {}, PREVIEW_DOC: uid});
        app.ui.dialog = Some(Dialog::new("createGuides", fields));
        assert_eq!(confirm(&mut app).unwrap_err(), FINISH_OPEN_INTERACTION);
        assert_eq!(gesture(&app).as_deref(), Some("Move"), "OK leaves the gesture open");
        cancel(&mut app);
        assert!(app.ui.dialog.is_none());
        assert_eq!(gesture(&app).as_deref(), Some("Move"), "Cancel leaves the gesture open");
    }

    #[test]
    fn toc_right_indent_separator_survives_the_dialog_and_update() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.newSample", json!({})).unwrap();
        open_toc(&mut app);
        app.ui.dialog.as_mut().unwrap().fields.insert(
            "included".into(),
            json!([
                {"style": "Headline", "level": 1, "separator": " ^y "}
            ]),
        );
        confirm(&mut app).unwrap();
        if app.session.tool_id() == "tocPlace" {
            app.run("toc.place", json!({"x":36,"y":36})).unwrap();
        }
        let separator = format!(" {} ", designcraft_doc::story::RIGHT_INDENT_TAB);
        let d = &app.session.doc().unwrap().doc;
        let toc = &d.tocs[0];
        assert_eq!(toc.entries[0].separator.as_deref(), Some(separator.as_str()));
        assert!(d.story(toc.story).unwrap().text.contains(&separator));
        app.run("toc.update", json!({})).unwrap();
        open_toc(&mut app);
        assert_eq!(toc_rows(app.ui.dialog.as_ref().unwrap())[0].separator, " ^y ");
        for text in ["^y", "^t^y", "^m^>", "unknown ^q and trailing ^", "a\t\u{E006}\u{2003}\u{2002}z"] {
            assert_eq!(toc_separator_typed(&toc_separator_shown(text)), text);
        }
        // The picker after a literal caret: the caret stays, and the code is the code.
        for (field, typed) in [("^", "^\u{E006}"), ("^^", "^\u{E006}"), ("a", "a\u{E006}"), ("^^^", "^^\u{E006}")] {
            let mut f = field.to_string();
            toc_separator_append(&mut f, "^y");
            assert_eq!(toc_separator_typed(&f), typed, "{field:?} → {f:?}");
        }
    }

    #[test]
    fn color_theme_cancel_is_read_only_and_confirm_adds_the_preview() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let theme = json!({"name":"Fashion", "colors":["#102030", "#f0a020"]});
        app.ui.dialog = Some(Dialog::new("colorTheme", theme.clone()));
        cancel(&mut app);
        assert_eq!(app.session.active().unwrap().doc, before);
        app.ui.dialog = Some(Dialog::new("colorTheme", theme));
        confirm(&mut app).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.color_groups.last().unwrap().name, "Fashion");
        assert_eq!(doc.color_groups.last().unwrap().swatches.len(), 2);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc, before);
        app.ui.dialog = Some(Dialog::new("colorTheme", json!({"name":" ","colors":["#102030"]})));
        assert!(confirm(&mut app).is_err());
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "colorTheme");
        assert_eq!(app.session.active().unwrap().doc, before);
    }
}

/// File › Print, with the printers the system knows.
pub fn open_print(app: &mut DesignApp) {
    let p = app.session.execute("file.printers", &json!({})).unwrap_or_default();
    let printer = p["default"].as_str().map(str::to_string).or_else(|| p["printers"][0].as_str().map(str::to_string)).unwrap_or_default();
    app.ui.dialog = Some(Dialog::new(
        "print",
        json!({
            "printers": p["printers"],
            "defaultPrinter": p["default"],
            "printer": printer,
            "copies": 1,
            "collate": true,
            "grayscale": false,
            "range": "all",
            "pages": "1",
            "sequence": "all",
            "reverseOrder": false,
            "spreads": false,
            "scaling": "shrinkToFit",
            "duplex": "default",
            "bleed": false,
            "marksCrop": false,
            "marksBleed": false,
            "marksPageInfo": false,
            "marksWeight": "0.25 pt",
            "marksOffset": "6 pt",
            "standard": "none",
            "flatten": "",
            "compressImages": false,
        }),
    ));
}

/// Queue choices common to the print command and the Windows properties dialog.
fn print_job_params(d: &Dialog) -> Value {
    let printer = d.s("printer");
    json!({
        "printer": if printer.is_empty() { Value::Null } else { json!(printer) },
        "copies": d.n("copies").unwrap_or(1.0).max(1.0) as u64,
        "collate": d.fields.get("collate").filter(|v| !v.is_null()).cloned().unwrap_or(json!(true)),
        "duplex": print_choice(d, "duplex", json!("default")),
        "grayscale": d.b("grayscale"),
        "media": d.fields.get("media").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null),
    })
}

/// File › Export PDF…: the "Export PDF" options dialog, seeded from the persisted settings
/// (`UiState.pdf_export`). `pages` is per-job (not persisted); `flatten` falls back to the global
/// flattener preset until the user has chosen a flattener in the dialog (`flatten_chosen`).
/// `title` starts empty: a title given to the
/// dialog is the PDF's title and names the file, and without one the file is named after the
/// document and the PDF takes its title from File Info.
pub fn open_pdf_export(app: &mut DesignApp) {
    let mut fields = serde_json::to_value(&app.ui.pdf_export).unwrap_or_else(|_| json!({}));
    let mut announce = false;
    if let Value::Object(m) = &mut fields {
        m.insert("pages".into(), json!("all"));
        let flatten = app.ui.pdf_export.resolved_flatten(&app.ui.flattener);
        m.insert("flatten".into(), json!(flatten));
        // A remembered destination that is no longer loaded (its file gone, or a profile loaded
        // in an earlier session) falls back to the working CMYK rather than failing the export;
        // so does the working CMYK named, which the menu lists once, as the working CMYK.
        let destination = app.ui.pdf_export.destination.trim();
        let loaded = || {
            destination == designcraft_color::cms::SRGB
                || designcraft_color::cms::profiles().iter().any(|p| p.kind == designcraft_color::cms::ProfileKind::Cmyk && p.name == destination)
        };
        if !destination.is_empty() && (destination == designcraft_color::cms::active_settings().cmyk || !loaded()) {
            m.insert("destination".into(), json!(""));
            if destination != designcraft_color::cms::active_settings().cmyk {
                // The status line says so, and keeps saying it until the dialog closes.
                let note = crate::i18n::tr(&app.ui.language, "The destination profile “{name}” isn't loaded; the working CMYK is used.")
                    .replace("{name}", destination);
                m.insert("status".into(), json!(note));
                m.insert("destinationNote".into(), json!(note));
                // The substitution happens away from focus, so it is announced, unless no conversion uses it.
                announce = !matches!(app.ui.pdf_export.color_conversion.as_str(), "" | "none");
            }
        }
    }
    let mut d = Dialog::new("pdfExport", fields);
    d.announce_status = announce;
    app.ui.dialog = Some(d);
}

/// The pages of each of the book's documents, as the Book panel lists them (an unreadable document counts none; the
/// export names it). None when the book can't be listed.
fn book_chapter_pages(app: &mut DesignApp) -> Option<Vec<usize>> {
    let listed = app.session.execute("book.list", &json!({})).ok()?;
    Some(listed["documents"].as_array().into_iter().flatten().map(|d| d["pages"].as_u64().unwrap_or(0) as usize).collect())
}

/// The documents' page counts as they are now, for the book export about to ask where to save: the files may have been
/// saved since the dialog was opened. When they differ, the dialog takes the new counts, and a range that now merges puts
/// off what a merge can't keep, as editing the range would. A book that can't be listed leaves the counts as they were.
fn refresh_book_chapter_counts(app: &mut DesignApp, d: &mut Dialog) {
    let Some(counts) = book_chapter_pages(app) else { return };
    if counts == book_chapter_counts(d) {
        return;
    }
    d.fields.insert("chapterPages".into(), json!(counts));
    if book_export_merges(d) {
        keep_merge_options_off(d);
    }
    if let Some(Ok(merges)) = book_export_range(d) {
        d.fields.insert("merging".into(), json!(merges));
    }
}

/// The pages the Export PDF dialog asks for, as `file.exportPdf` and `book.exportPdf` take them (none: all).
fn pdf_export_pages(d: &Dialog) -> Option<String> {
    let pages = d.s("pages");
    (!pages.trim().is_empty() && pages != "all").then_some(pages)
}

/// What the engine says of this book export's page range, for the documents' page counts the dialog was opened with:
/// `Ok(true)` when it merges pages of several documents, which `book.exportPdf` can't do with a preset's standard or with
/// tagging; `Ok(false)` when the pages are one document's own export; the engine's refusal when it rejects the range.
/// None for a dialog that is not a book export's.
pub(super) fn book_export_range(d: &Dialog) -> Option<Result<bool, String>> {
    d.b("book").then(|| {
        designcraft_engine::cmd::book::export_merges(&book_chapter_counts(d), &json!({"pages": pdf_export_pages(d)})).map_err(|e| e.to_string())
    })
}

/// Whether this book export, with the page range typed so far, merges pages of several documents. A range the engine
/// rejects is not one document's pages and not a merge: see [`book_export_range`].
pub(super) fn book_export_merges(d: &Dialog) -> bool {
    matches!(book_export_range(d), Some(Ok(true)))
}

/// The page counts of the documents the book export dialog was opened with.
fn book_chapter_counts(d: &Dialog) -> Vec<usize> {
    d.fields.get("chapterPages").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).map(|n| n as usize).collect()
}

/// What a merge keeps off: the standard and tagging, and a preset that sets a standard (PDF/X-1a, PDF/X-4, PDF/A-2b),
/// which goes to Custom. The other presets set no standard, which a merge takes. Whether anything changed.
pub(super) fn keep_merge_options_off(d: &mut Dialog) -> bool {
    let before = d.fields.clone();
    if pdf_preset_sets_standard(&d.s("preset")) {
        d.fields.insert("preset".into(), json!("Custom"));
    }
    d.fields.insert("standard".into(), json!("none"));
    d.fields.insert("tagged".into(), json!(false));
    d.fields != before
}

/// Whether picking `preset` sets a PDF standard.
pub(super) fn pdf_preset_sets_standard(preset: &str) -> bool {
    let mut d = Dialog::new("pdfExport", json!({"standard": "none"}));
    apply_pdf_preset(&mut d, preset);
    d.s("standard") != "none"
}

/// Book panel › Export to PDF: the Export PDF dialog, confirming to `book.exportPdf`. A range across several documents
/// merges them, which keeps no standard or tagging, so no preset that sets one: they start off then, and the form keeps
/// them off while the range stays so.
pub fn open_book_pdf_export(app: &mut DesignApp) {
    open_pdf_export(app);
    let counts = book_chapter_pages(app).unwrap_or_default();
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("book".into(), json!(true));
        d.fields.insert("chapterPages".into(), json!(counts));
        // What File › Export PDF remembers is not the book's: no preset's standard, no standard, no tagging, whether or
        // not the range merges. They are chosen again, for a range that takes them.
        keep_merge_options_off(d);
        d.fields.insert("merging".into(), json!(book_export_merges(d)));
    }
}

/// File › Print Booklet…: the Print Booklet options, then the save dialog. The `file.printBooklet`
/// options in `p` fill the fields; a `[width, height]` paper is a Custom size. A `paper` of any
/// other kind is refused, so it isn't dropped for the printer spread's size.
pub fn open_print_booklet(app: &mut DesignApp, p: &Value) -> Result<(), String> {
    if app.session.active().is_none() {
        return Err("no document".into());
    }
    let mut fields = json!({});
    // The choices `file.printBooklet` takes, each with the dialog value it selects.
    let choices: [(&str, &[(&str, &str)]); 2] = [
        ("type", &[("saddleStitch", "saddleStitch"), ("twoUpConsecutive", "twoUpConsecutive"), ("twoUp", "twoUpConsecutive")]),
        ("orientation", &[("portrait", "portrait"), ("landscape", "landscape")]),
    ];
    for (key, values) in choices {
        let v = match p.get(key) {
            None | Some(Value::Null) => continue,
            Some(v) => v,
        };
        let Some(&(_, shown)) = v.as_str().and_then(|v| values.iter().find(|(given, _)| *given == v)) else {
            let names: Vec<&str> = values.iter().map(|(given, _)| *given).collect();
            return Err(format!("`{key}`: one of {}, not {v}", names.join(", ")));
        };
        fields[key] = json!(shown);
    }
    match p.get("spaceBetween") {
        None | Some(Value::Null) => {}
        Some(Value::Number(gap)) => fields["spaceBetween"] = json!(format!("{} pt", gap.as_f64().unwrap_or(0.0))),
        // A text is the dialog's field as typed: a measure ("10 mm"), or empty for none.
        Some(Value::String(gap)) if gap.trim().is_empty() || parse_measure(gap, doc_unit(app)).is_ok() => fields["spaceBetween"] = json!(gap),
        Some(v) => return Err(format!("`spaceBetween`: a measure, not {v}")),
    }
    match p.get("paper") {
        None | Some(Value::Null) => {}
        Some(Value::String(name)) => {
            // A preset spelled in another case is the preset the picker offers.
            let offered = BOOKLET_PAPERS.iter().find(|p| p.eq_ignore_ascii_case(name.trim()));
            // Any other page-size preset `file.printBooklet` takes is a Custom size of that preset's size.
            let other = designcraft_doc::build::PRESETS.iter().find(|p| offered.is_none() && p.name.eq_ignore_ascii_case(name.trim()));
            if let Some(preset) = other {
                let pt = |v: f64| format!("{} pt", (v * 1000.0).round() / 1000.0);
                fields["paper"] = json!("custom");
                fields["paperWidth"] = json!(pt(preset.width));
                fields["paperHeight"] = json!(pt(preset.height));
            } else if let Some(offered) = offered {
                fields["paper"] = json!(offered);
            } else {
                return Err(format!("`paper`: no paper size `{name}`"));
            }
        }
        Some(Value::Array(wh)) if wh.len() == 2 && wh.iter().all(Value::is_number) => {
            fields["paper"] = json!("custom");
            fields["paperWidth"] = json!(format!("{} pt", wh[0]));
            fields["paperHeight"] = json!(format!("{} pt", wh[1]));
        }
        Some(_) => return Err("`paper`: a page-size preset name or [width, height] in points".into()),
    }
    // Replacing a dialog ends its transaction, as its Cancel does: an open style preview must not stay applied.
    cancel(app);
    app.ui.dialog = Some(print_booklet_dialog(app, fields));
    Ok(())
}

/// The Print Booklet dialog with `fields`, their bare numbers in the document's ruler unit, for the
/// menu and for `ui.dialog.open` alike (a JSON number is read as the text of that number). Without
/// an `orientation`, the paper takes the printer spread's, as `file.printBooklet` does without one,
/// for as long as the user hasn't picked one ([`sync_booklet_orientation`]).
pub fn print_booklet_dialog(app: &mut DesignApp, mut fields: Value) -> Dialog {
    let chosen = fields.get("orientation").and_then(Value::as_str).is_some();
    for key in ["spaceBetween", "paperWidth", "paperHeight"] {
        if let Some(Value::Number(n)) = fields.get(key) {
            fields[key] = json!(n.to_string());
        }
    }
    let mut d = Dialog::new("printBooklet", fields);
    d.unit = doc_unit(app);
    // The printers the system knows, for Print To (the PDF file is the default destination).
    let printers = app.session.execute("file.printers", &json!({})).unwrap_or_default();
    d.fields.insert("printers".into(), printers["printers"].clone());
    if !chosen {
        d.fields.insert("_orientationAuto".into(), json!(true));
        d.fields.insert("_orientationAutoValue".into(), json!(d.s("orientation")));
        sync_booklet_orientation(app, &mut d);
    }
    d
}

/// While Print Booklet's Orientation is still the default (the printer spread's), keeps it the
/// spread's with the Space Between Pages as it is now. Once the user picks another, it stays.
pub(crate) fn sync_booklet_orientation(app: &DesignApp, d: &mut Dialog) {
    if !d.b("_orientationAuto") {
        return;
    }
    if d.s("orientation") != d.s("_orientationAutoValue") {
        d.fields.insert("_orientationAuto".into(), json!(false));
        return;
    }
    let Some(st) = app.session.active() else { return };
    let gap = d.m("spaceBetween").filter(|g| g.is_finite()).unwrap_or(0.0);
    let landscape = designcraft_engine::cmd::booklet_spread_is_landscape(&st.doc, gap);
    let shown = if landscape { "landscape" } else { "portrait" };
    d.fields.insert("orientation".into(), json!(shown));
    d.fields.insert("_orientationAutoValue".into(), json!(shown));
}

/// File › Export EPUB…: the EPUB Export Options dialog, seeded from the document's Split
/// Document setting.
pub fn open_epub_export(app: &mut DesignApp) {
    use designcraft_doc::EpubSplit;
    let split = app.session.active().map(|st| st.doc.settings.epub_split.clone()).unwrap_or_default();
    let fields = match split {
        EpubSplit::Off => json!({}),
        EpubSplit::Style(name) => json!({"split": true, "mode": "style", "style": name}),
        EpubSplit::ExportTags => json!({"split": true, "mode": "exportTags"}),
    };
    app.ui.dialog = Some(Dialog::new("epubExport", fields));
}

/// File › Export Images…: the dialog, with the pages selected in the Pages panel as the page range
/// (all pages when none is selected), written as the page box names pages.
pub fn open_image_export(app: &mut DesignApp) {
    let mut d = Dialog::new("exportImages", json!({}));
    if let Some(st) = app.session.active() {
        let selected = crate::panels::pages::explicit_selection(app, &st.doc).unwrap_or_default();
        if !selected.is_empty() {
            d.fields.insert("pages".into(), json!(format_page_range(&st.doc, &selected, typed_page_numbering(app))));
        }
    }
    app.ui.dialog = Some(d);
}

/// The options of an Export Images dialog as `file.exportPng` / `file.exportJpeg` parameters (plus `format`).
fn image_export_params(d: &Dialog) -> Result<Value, String> {
    let png = d.s("format") == "png";
    let ppi = d.n("ppi").filter(|v| v.is_finite()).ok_or_else(|| "Resolution must be a number from 72 to 1200 ppi".to_string())?;
    let mut params = json!({"format": if png { "png" } else { "jpeg" }, "ppi": ppi, "spreads": d.b("spreads"), "bleed": d.b("bleed"), "colorSpace": d.s("colorSpace")});
    if png {
        params["transparent"] = json!(d.b("transparent"));
    } else {
        let quality = d.s("quality").trim().parse::<u64>().map_err(|_| "Quality must be a whole number from 1 to 100".to_string())?;
        params["quality"] = json!(quality);
    }
    let pages = d.s("pages");
    if !pages.trim().is_empty() && pages.trim() != "all" {
        params["pages"] = json!(pages);
    }
    Ok(params)
}

/// The options of an Export Images dialog as parameters, once the export would take them: the
/// resolution, quality and pages are in their ranges for this document. The message says what to fix.
fn checked_image_export_params(app: &DesignApp, d: &Dialog) -> Result<Value, String> {
    let mut params = image_export_params(d)?;
    params["pageNumbering"] = page_numbering_param(app);
    crate::menus::image_labels(app, &params)?;
    Ok(params)
}

/// The paper sizes Print Booklet offers besides the printer spread's own size and Custom: page-size
/// presets (`designcraft_doc::build::PRESETS`) by name, which `file.printBooklet` takes as `paper`.
const BOOKLET_PAPERS: &[&str] = &["Letter", "Legal", "Tabloid", "A5", "A4", "A3", "B5"];

/// The `file.printBooklet` options Print Booklet's fields stand for, or what is wrong with them.
fn print_booklet_params(d: &Dialog) -> Result<Value, String> {
    let gap = match d.s("spaceBetween").trim() {
        "" => 0.0,
        _ => d
            .m("spaceBetween")
            .filter(|g| g.is_finite() && (0.0..=14_400.0).contains(g))
            .ok_or("Space Between Pages must be a measure between 0 and 200 in.")?,
    };
    let kind = match d.s("type").as_str() {
        "saddleStitch" => "saddleStitch",
        "twoUpConsecutive" | "twoUp" => "twoUpConsecutive",
        other => return Err(format!("Booklet Type must be 2-up Saddle Stitch or 2-up Consecutive, not {other}.")),
    };
    let mut params = json!({"type": kind, "spaceBetween": gap});
    let paper = d.s("paper");
    let preset = BOOKLET_PAPERS.iter().find(|name| name.eq_ignore_ascii_case(paper.trim()));
    if paper == "custom" {
        let size = |k: &str| d.m(k).filter(|v| v.is_finite() && *v >= 1.0 && *v <= 14_400.0);
        let (Some(w), Some(h)) = (size("paperWidth"), size("paperHeight")) else {
            return Err("Enter the paper's width and height, between 1 pt and 200 in.".into());
        };
        params["paper"] = json!([w, h]);
    } else if let Some(name) = preset {
        params["paper"] = json!(name);
    } else if !paper.is_empty() {
        return Err(format!("Paper Size must be one of {}, or Custom, not {paper}.", BOOKLET_PAPERS.join(", ")));
    }
    if params.get("paper").is_some() {
        let orientation = d.s("orientation");
        // Still the default: the engine takes the printer spread's with the gap sent.
        if !(d.b("_orientationAuto") && orientation == d.s("_orientationAutoValue")) {
            if !matches!(orientation.as_str(), "portrait" | "landscape") {
                return Err(format!("Orientation must be Portrait or Landscape, not {orientation}."));
            }
            params["orientation"] = json!(orientation);
        }
    }
    let printer = d.s("destination");
    if !printer.is_empty() {
        let copies =
            d.n("copies").filter(|n| n.fract() == 0.0 && (1.0..=999.0).contains(n)).ok_or("Copies must be a whole number from 1 to 999.")? as u32;
        params["print"] = json!(true);
        params["printer"] = json!(printer);
        params["copies"] = json!(copies);
        params["duplex"] = json!(d.s("duplex"));
    }
    Ok(params)
}

/// The Split Document setting the EPUB Export Options dialog's fields describe.
fn epub_export_split(d: &Dialog) -> designcraft_doc::EpubSplit {
    use designcraft_doc::EpubSplit;
    if !d.b("split") {
        EpubSplit::Off
    } else if d.s("mode") == "exportTags" {
        EpubSplit::ExportTags
    } else {
        EpubSplit::Style(d.s("style"))
    }
}

/// EPUB Export Options › Choose…: the image file picked goes into the dialog's Cover Image field
/// while it is open.
fn set_epub_cover(app: &mut DesignApp, path: String) -> Result<Value, String> {
    if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == "epubExport") {
        d.fields.insert("coverImage".into(), json!(path));
    }
    Ok(Value::Null)
}

/// The presets offered by the Export PDF dialog, in display order: the engine's built-in presets
/// (`file.pdfPresets`), then Custom, which the dialog alone has. The stored value is the English
/// name; the caption is translated.
const PDF_EXPORT_PRESETS: &[&str] =
    &["Desktop Printing", "Commercial Printing", "Screen and Email", "PDF/X-1a:2003", "PDF/X-4", "PDF/A-2b", "Custom"];

/// The image classes of Export PDF › Compression: field prefix and caption.
const PDF_IMAGE_CLASSES: [(&str, &str); 3] = [("color", "Color Images"), ("gray", "Grayscale Images"), ("mono", "Monochrome Images")];

/// The `compression` option from the Compression fields. Downsampling `none` sends no resolutions; any other sends
/// `ppi` and, when given, `abovePpi` (an empty threshold is left to the command's 1.5 × the resolution). Colour and
/// grey send their compression and, unless it is ZIP, their quality; monochrome is always ZIP. A value the command can't
/// read goes as it is, so the command refuses it instead of exporting something else.
fn pdf_images_param(d: &Dialog) -> Value {
    let field = |k: &str| match d.n(k).filter(|v| v.is_finite()) {
        Some(v) => json!(v),
        None => json!(d.s(k)),
    };
    let mut compression = Map::new();
    for (class, _) in PDF_IMAGE_CLASSES {
        let mut c = Map::new();
        let downsample = d.s(&format!("{class}Downsample"));
        if downsample != "none" {
            c.insert("ppi".into(), field(&format!("{class}Ppi")));
            let above = format!("{class}Above");
            if !d.s(&above).trim().is_empty() {
                c.insert("abovePpi".into(), field(&above));
            }
        }
        c.insert("downsample".into(), json!(downsample));
        if class == "mono" {
            c.insert("compression".into(), json!("zip"));
        } else {
            let codec = d.s(&format!("{class}Compression"));
            if codec != "zip" {
                c.insert("quality".into(), json!(d.s(&format!("{class}Quality"))));
            }
            c.insert("compression".into(), json!(codec));
        }
        compression.insert(class.into(), Value::Object(c));
    }
    Value::Object(compression)
}

/// Why the Compression fields can't be exported as they are: a class downsampling with a
/// resolution or threshold that isn't a number in the PDF writer's range (an empty threshold is
/// 1.5 × the resolution). Classes that don't downsample aren't checked.
fn pdf_images_error(d: &Dialog, lang: &str) -> Option<String> {
    // Unreadable is NaN, which no range takes.
    let value = |k: &str| d.n(k).filter(|v| v.is_finite()).unwrap_or(f64::NAN);
    PDF_IMAGE_CLASSES.iter().find_map(|(class, caption)| {
        if d.s(&format!("{class}Downsample")) == "none" {
            return None;
        }
        let ppi = value(&format!("{class}Ppi"));
        let above = format!("{class}Above");
        // The command doesn't check the threshold it derives, so a blank one stands in as the resolution.
        let above = if d.s(&above).trim().is_empty() { ppi } else { value(&above) };
        let mut compression = craft_pdf::settings::CompressionSettings::default();
        match *class {
            "color" => (compression.color.ppi, compression.color.above_ppi) = (ppi, above),
            "gray" => (compression.gray.ppi, compression.gray.above_ppi) = (ppi, above),
            _ => (compression.mono.ppi, compression.mono.above_ppi) = (ppi, above),
        }
        let e = craft_pdf::settings::PdfSettings { compression, ..Default::default() }.check_values().err()?;
        let range = e.value("range").unwrap_or_default();
        let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
        Some(format!("{}: {}", tr(caption), tr("Downsampling needs resolutions of {range}").replace("{range}", range)))
    })
}

/// Export PDF › Output › Color Conversion: the command's value and the caption.
const PDF_COLOR_CONVERSIONS: [(&str, &str); 3] =
    [("none", "No Color Conversion"), ("destination", "Convert to Destination"), ("preserveNumbers", "Convert to Destination (Preserve Numbers)")];

/// The `output` option: nothing without a conversion; the destination left out for the working
/// CMYK.
fn pdf_output_param(d: &Dialog) -> Option<Value> {
    let conversion = d.s("colorConversion");
    if !PDF_COLOR_CONVERSIONS.iter().any(|(v, _)| *v == conversion && *v != "none") {
        return None;
    }
    let destination = d.s("destination");
    Some(if destination.trim().is_empty() {
        json!({"conversion": conversion})
    } else {
        json!({"conversion": conversion, "destination": destination})
    })
}

fn marks_params(d: &Dialog) -> Value {
    json!({
        "crop": d.b("marksCrop"),
        "bleed": d.b("marksBleed"),
        "pageInfo": d.b("marksPageInfo"),
        "weight": d.pt("marksWeight").unwrap_or(0.25),
        "offset": d.pt("marksOffset").unwrap_or(6.0),
    })
}

/// The `file.exportPdf` options the Export PDF dialog's fields stand for (pages and title aside).
fn pdf_export_params(d: &Dialog) -> Value {
    let mut params = json!({
        "standard": d.s("standard"),
        "compression": pdf_images_param(d),
        "spreads": d.b("spreads"),
        "bleed": d.b("bleed"),
        "tagged": d.b("tagged"),
        "marks": marks_params(d),
    });
    let flatten = d.s("flatten");
    params["flatten"] = if flatten.is_empty() { json!(false) } else { json!(flatten) };
    if let Some(output) = pdf_output_param(d) {
        params["output"] = output;
    }
    params
}

/// Whether the Print dialog's draft asks for printer's marks: an individual mark, or the legacy boolean `marks: true`.
fn print_marks_on(d: &Dialog) -> bool {
    d.b("marksCrop") || d.b("marksBleed") || d.b("marksPageInfo") || d.b("marks")
}

/// Why the Print dialog's mark weight or offset cannot be used, when marks are on and the text is not a measure.
fn print_marks_error(d: &Dialog) -> Option<String> {
    if !print_marks_on(d) {
        return None;
    }
    [("marksWeight", "Enter the mark weight as a measure."), ("marksOffset", "Enter the mark offset as a measure.")]
        .into_iter()
        .find(|(k, _)| d.fields.contains_key(*k) && d.pt(k).is_none())
        .map(|(_, e)| e.to_string())
}

/// Why the Print dialog's Copies field can't print as typed: a value that isn't a whole number from
/// 1 to 999. Left empty, the job prints one copy.
fn print_copies_error(d: &Dialog) -> Option<String> {
    let typed = match d.fields.get("copies") {
        None | Some(Value::Null) => return None,
        Some(Value::String(s)) if s.trim().is_empty() => return None,
        Some(_) => d.n("copies"),
    };
    match typed {
        Some(n) if n.fract() == 0.0 && (1.0..=999.0).contains(&n) => None,
        _ => Some("Copies must be a whole number from 1 to 999.".to_string()),
    }
}

/// A choice field as `file.print` takes it: a text as typed, a boolean or number as given, and `fallback` when it is
/// missing, null or empty.
fn print_choice(d: &Dialog, k: &str, fallback: Value) -> Value {
    match d.fields.get(k) {
        None | Some(Value::Null) => fallback,
        Some(Value::String(s)) if s.is_empty() => fallback,
        Some(v) => v.clone(),
    }
}

/// The `file.print` options the Print dialog's fields stand for (alternate-layout choices aside).
pub(crate) fn print_params(d: &Dialog) -> Value {
    let pages = if d.s("range") == "range" { json!(d.s("pages")) } else { Value::Null };
    // A draft that sets the legacy boolean `marks: true` directly, with no individual mark, has all three marks on.
    let mut marks = marks_params(d);
    if !(d.b("marksCrop") || d.b("marksBleed") || d.b("marksPageInfo")) && d.b("marks") {
        for key in ["crop", "bleed", "pageInfo"] {
            marks[key] = json!(true);
        }
    }
    let spreads = d.b("spreads");
    let mut params = print_job_params(d);
    params["pages"] = pages;
    params["sequence"] = if spreads { json!("all") } else { print_choice(d, "sequence", json!("all")) };
    params["reverseOrder"] = json!(d.b("reverseOrder"));
    params["spreads"] = json!(spreads);
    params["scaling"] = print_choice(d, "scaling", json!("shrinkToFit"));
    params["bleed"] = json!(d.b("bleed"));
    params["marks"] = marks;
    params["standard"] = print_choice(d, "standard", json!("none"));
    params["flatten"] = print_choice(d, "flatten", json!(false));
    params["compressImages"] = json!(d.b("compressImages"));
    params
}

/// The PDF presets a document can be exported with, by name (Custom aside): the engine's built-in presets.
pub(crate) fn pdf_presets() -> impl Iterator<Item = &'static str> {
    designcraft_engine::cmd::pdf_presets().into_iter().map(|(name, _)| name)
}

/// The `file.exportPdf` options of PDF preset `preset`: the engine's, which the Export PDF dialog sets too.
pub(crate) fn pdf_preset_params(preset: &str) -> Value {
    match designcraft_engine::cmd::pdf_preset(preset) {
        Some(params) => Value::Object(params.0),
        None => pdf_export_params(&Dialog::new("pdfExport", json!({}))),
    }
}

/// The Compression fields of a preset, from the engine's preset table. Custom, which has no values of its own, and an
/// unknown name take the print presets' values (Desktop Printing's).
pub(crate) fn pdf_preset_compression(preset: &str) -> Map<String, Value> {
    let params = designcraft_engine::cmd::pdf_preset(preset).or_else(|| designcraft_engine::cmd::pdf_preset("Desktop Printing")).unwrap_or_default();
    pdf_compression_fields(params.0.get("compression"))
}

/// The Compression fields standing for a `compression` option: each class's downsampling, resolution and threshold, and
/// colour and grey's compression and quality (monochrome is always ZIP, so it has neither field).
fn pdf_compression_fields(compression: Option<&Value>) -> Map<String, Value> {
    let text = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    // A resolution as the fields show it: 300, not 300.0.
    let number = |c: &Value, k: &str| c.get(k).and_then(Value::as_f64).map(|n| n.to_string()).unwrap_or_default();
    let mut fields = Map::new();
    for (class, _) in PDF_IMAGE_CLASSES {
        let Some(c) = compression.and_then(|c| c.get(class)) else { continue };
        fields.insert(format!("{class}Downsample"), json!(text(c, "downsample")));
        fields.insert(format!("{class}Ppi"), json!(number(c, "ppi")));
        fields.insert(format!("{class}Above"), json!(number(c, "abovePpi")));
        if class != "mono" {
            fields.insert(format!("{class}Compression"), json!(text(c, "compression")));
            fields.insert(format!("{class}Quality"), json!(text(c, "quality")));
        }
    }
    fields
}

/// Compression fields for Export PDF settings or a draft without any, from before the section existed: the named
/// preset's values (the print values for Custom or none), and with the legacy `compressImages` on, colour and grey as
/// JPEG at quality `high`, as that flag exported them; that differs from every preset's values, so the settings become
/// Custom and picking the preset again visibly changes them. False, changing nothing, when there are Compression
/// fields: those stay authoritative.
pub(crate) fn fill_legacy_pdf_compression(pdf: &mut Map<String, Value>) -> bool {
    let has_any = PDF_IMAGE_CLASSES
        .iter()
        .any(|(class, _)| ["Downsample", "Ppi", "Above", "Compression", "Quality"].iter().any(|k| pdf.contains_key(&format!("{class}{k}"))));
    if has_any {
        return false;
    }
    let preset = pdf.get("preset").and_then(Value::as_str).unwrap_or("Custom").to_owned();
    let values = pdf_preset_compression(&preset);
    pdf.extend(values.clone());
    if pdf.get("compressImages").and_then(Value::as_bool) == Some(true) {
        for class in ["color", "gray"] {
            pdf.insert(format!("{class}Compression"), json!("jpeg"));
            pdf.insert(format!("{class}Quality"), json!("high"));
        }
        // Without a preset the settings name the default one, whose values these aren't either.
        if (preset != "Custom" || !pdf.contains_key("preset")) && values.iter().any(|(k, v)| pdf.get(k) != Some(v)) {
            pdf.insert("preset".into(), json!("Custom"));
        }
    }
    true
}

/// Apply a preset's dependent fields from the engine's preset table: the standard, the printer's marks, the flattener
/// (`""`, live transparency, unless the preset names one), the Compression fields and an sRGB destination. `"Custom"`
/// (and any unknown value) changes nothing. Screen and Email converts every colour to sRGB, so the file carries no CMYK
/// profile; the other presets turn that conversion off and leave a CMYK conversion as it is.
fn apply_pdf_preset(d: &mut Dialog, preset: &str) {
    let Some(params) = designcraft_engine::cmd::pdf_preset(preset) else { return };
    let p = &params.0;
    let mark = |k: &str| p.get("marks").and_then(|m| m.get(k)).and_then(Value::as_bool).unwrap_or(false);
    d.fields.extend(pdf_compression_fields(p.get("compression")));
    d.fields.insert("standard".into(), json!(p.get("standard").and_then(Value::as_str).unwrap_or("none")));
    d.fields.insert("marksCrop".into(), json!(mark("crop")));
    d.fields.insert("marksBleed".into(), json!(mark("bleed")));
    d.fields.insert("marksPageInfo".into(), json!(mark("pageInfo")));
    d.fields.insert("flatten".into(), json!(p.get("flatten").and_then(Value::as_str).unwrap_or_default()));
    let srgb = designcraft_color::cms::SRGB;
    if let Some(output) = p.get("output") {
        d.fields.insert("colorConversion".into(), json!(output.get("conversion").and_then(Value::as_str).unwrap_or("none")));
        d.fields.insert("destination".into(), json!(output.get("destination").and_then(Value::as_str).unwrap_or_default()));
    } else if d.s("destination").trim() == srgb {
        d.fields.insert("colorConversion".into(), json!("none"));
        d.fields.insert("destination".into(), json!(""));
    }
}

#[cfg(test)]
mod pdf_preset_tests {
    use super::*;

    /// The engine's preset table gives the Export PDF dialog what it exports for each preset, so a preset exported by
    /// name (`preset`, File › Package) and one picked in the dialog are the same file.
    #[test]
    fn a_preset_by_name_is_what_the_dialog_exports_for_it() {
        let names: Vec<&str> = pdf_presets().collect();
        let listed: Vec<&str> = PDF_EXPORT_PRESETS.iter().copied().filter(|p| *p != "Custom").collect();
        assert_eq!(names, listed, "the dialog lists the engine's presets");
        for name in names {
            let mut d = Dialog::new("pdfExport", json!({}));
            apply_pdf_preset(&mut d, name);
            assert_eq!(pdf_preset_params(name), pdf_export_params(&d), "{name}");
        }
    }
}

/// The first frame Text Frame Options changes: the first selected item, the frame that shows the
/// caret, or the first frame holding selected text.
fn options_frame(app: &DesignApp) -> Option<designcraft_doc::ItemId> {
    designcraft_engine::cmd::text_frame_options_frames(&app.session).first().copied()
}

/// The selected text frame's width (its own, before rotation).
fn selected_frame_width(app: &DesignApp) -> Option<f64> {
    let st = app.session.active()?;
    Some(st.doc.item(options_frame(app)?)?.inner_bounds().width())
}

/// The options of the frame Text Frame Options shows.
fn selected_frame_options(app: &DesignApp) -> Option<designcraft_doc::TextFrameOptions> {
    let st = app.session.active()?;
    st.doc.item(options_frame(app)?)?.text_frame().map(|t| t.options.clone())
}

/// True when every text frame the dialog changes has the same inset on all four sides: the
/// selected items, else the frame that shows the caret or every frame holding selected text.
fn selected_frames_have_even_insets(app: &DesignApp) -> bool {
    let Some(st) = app.session.active() else {
        return true;
    };
    let ids = designcraft_engine::cmd::text_frame_options_frames(&app.session);
    ids.iter().filter_map(|id| st.doc.item(*id)?.text_frame()).all(|t| t.options.inset.iter().all(|v| (v - t.options.inset[0]).abs() < 1e-9))
}

/// Whether every text frame the dialog changes (the selected items, else the frame that shows the
/// caret or every frame holding selected text) has an outline that is not its own axis-aligned rectangle: an oval, a polygon, rounded or other corner
/// options. Its text keeps one inset from the outline, as compose sets it; type on a path doesn't.
/// A selection that mixes them with rectangular frames shows the four sides, so each frame keeps
/// the sides left as shown.
fn selected_frame_is_shaped(app: &DesignApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let shaped = |fid: designcraft_doc::ItemId| -> Option<bool> {
        let item = st.doc.item(fid)?;
        if item.text_frame()?.options.path.is_some() {
            return Some(false);
        }
        let bp = if item.corners.is_none() { item.path.to_bezpath() } else { designcraft_geom::corners::apply(&item.path, &item.corners) };
        Some(designcraft_compose::FrameOutline::new(&bp, 0.0).is_some())
    };
    let ids = designcraft_engine::cmd::text_frame_options_frames(&app.session);
    !ids.is_empty() && ids.iter().all(|&fid| shaped(fid).unwrap_or(false))
}

/// Object › Text Frame Options shows the selected frame's options. `_shown` keeps what it showed,
/// so OK sends only the fields the user changed. Fields given when the dialog opened count as
/// changed.
fn seed_text_frame_options(app: &DesignApp, d: &mut Dialog) {
    if d.fields.contains_key("_shown") {
        return;
    }
    let o = selected_frame_options(app).unwrap_or_default();
    let units = doc_unit(app);
    // The spinner fields show their measures in it and a bare number typed is in it (#2739):
    // kept from when the dialog opened, as the Rectangle dialog keeps its units.
    d.unit = units;
    let mut shown = text_frame_fields(&o, units, selected_frame_width(app), &document_grid(app));
    // A non-rectangular frame shows one Inset (its top inset, the one kept from the outline).
    let shaped = selected_frame_is_shaped(app);
    if shaped && let Value::Object(m) = &mut shown {
        m.insert("inset".into(), json!(format_measure(o.inset[0], units)));
    }
    d.fields.insert("_shaped".into(), json!(shaped));
    if let Some(targets) = typing_frame_ids(app) {
        d.fields.entry("_targets").or_insert(targets);
        if let Some(epoch) = app.session.active().map(|doc| doc.identity_epoch) {
            d.fields.entry("_targetsDoc").or_insert(json!(epoch));
        }
    }
    if let Value::Object(m) = &shown {
        for (k, v) in m {
            d.fields.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    // Linked only when no selected frame has uneven sides, so a typed side cannot overwrite them.
    d.fields.entry("insetLinked".to_string()).or_insert_with(|| json!(selected_frames_have_even_insets(app)));
    // The frame's width: Fixed Number shows each column's width from it as the fields change.
    if let Some(w) = selected_frame_width(app) {
        d.fields.insert("_frameWidth".into(), json!(w));
    }
    // Typing in a frame: the frames taken when the dialog opens, so a preview that reflows the
    // text into another frame does not change which frames the options apply to.
    if let Some(ids) = typing_frame_ids(app) {
        d.fields.insert("_targets".into(), ids);
        // The document state those frames are in: another document, or the document after
        // Revert, can reuse their ids.
        d.fields.insert("_targetsDoc".into(), json!(app.session.active().map(|doc| doc.identity_epoch)));
        // Undo puts back the document's id counter, so a frame made after it can take a stored id.
        d.fields.insert("_targetsRevision".into(), json!(app.session.active().map(base_revision)));
    }
    d.fields.insert("_shown".into(), shown);
}

/// The active document's baseline grid (the default one without a document).
pub(crate) fn document_grid(app: &DesignApp) -> designcraft_doc::BaselineGrid {
    app.session.active().map(|s| s.doc.settings.baseline_grid.clone()).unwrap_or_default()
}

/// Text frame options `o` as the Text Frame Options dialog's fields, measures in `units`; with the
/// frame's width, a Fixed Number column shows the width it gets. Without a custom baseline grid of
/// its own, the frame shows `doc_grid`'s start and increment.
pub(crate) fn text_frame_fields(
    o: &designcraft_doc::TextFrameOptions,
    units: Unit,
    frame_width: Option<f64>,
    doc_grid: &designcraft_doc::BaselineGrid,
) -> Value {
    let fm = |v: f64| json!(format_measure(v, units));
    // Fixed Number: the width each column gets in the frame (shown, as in InDesign).
    let inner = frame_width.map(|w| w - o.inset[1] - o.inset[3]).unwrap_or(0.0);
    let n = o.columns.max(1) as f64;
    let width = match o.columns_kind {
        designcraft_doc::ColumnsKind::FixedWidth if o.column_width > 0.0 => o.column_width,
        _ => ((inner - o.gutter * (n - 1.0)) / n).max(0.0),
    };
    let kind = |v: Value| v.as_str().unwrap_or_default().to_string();
    // A frame without a custom baseline grid shows the document grid's start and increment.
    let grid = o.baseline_grid.unwrap_or_else(|| {
        let g = doc_grid;
        let relative_to = match g.relative_to {
            designcraft_doc::GridRelative::TopOfPage => designcraft_doc::FrameGridRelative::TopOfPage,
            designcraft_doc::GridRelative::TopMargin => designcraft_doc::FrameGridRelative::TopMargin,
        };
        designcraft_doc::FrameBaselineGrid { start: g.start, increment: g.increment, relative_to }
    });
    json!({
        "columns": o.columns, "gutter": fm(o.gutter),
        "columnsKind": kind(serde_json::to_value(o.columns_kind).unwrap_or_default()), "columnWidth": fm(width),
        "balanceColumns": o.balance_columns, "ignoreWrap": o.ignore_wrap,
        "firstBaseline": kind(serde_json::to_value(o.first_baseline).unwrap_or_default()), "firstBaselineMin": fm(o.first_baseline_min),
        "insetTop": fm(o.inset[0]), "insetLeft": fm(o.inset[1]), "insetBottom": fm(o.inset[2]), "insetRight": fm(o.inset[3]),
        "verticalJustification": serde_json::to_value(o.vertical_justification).unwrap_or(Value::Null),
        "paragraphSpacingLimit": fm(o.vj_paragraph_spacing_limit),
        "columnRule": o.column_rule, "columnRuleWeight": format_measure(o.column_rule_weight, Unit::Points), "columnRuleColor": o.column_rule_color,
        "columnRuleTint": percent(o.column_rule_tint), "columnRuleTopInset": fm(o.column_rule_top_inset),
        "columnRuleBottomInset": fm(o.column_rule_bottom_inset), "columnRuleOffset": fm(o.column_rule_offset),
        "autoSize": serde_json::to_value(o.auto_size).unwrap_or(Value::Null),
        "autoSizeReference": designcraft_engine::autosize::REFERENCES.get(usize::from(o.auto_size_ref)).copied().unwrap_or("topCenter"),
        "useMinimumHeight": o.auto_size_use_min_height, "minimumHeight": fm(o.auto_size_min_height),
        "useMinimumWidth": o.auto_size_use_min_width, "minimumWidth": fm(o.auto_size_min_width),
        "noLineBreaks": o.auto_size_no_line_breaks,
        "customGrid": o.baseline_grid.is_some(), "gridStart": fm(grid.start), "gridIncrement": fm(grid.increment),
        "gridRelativeTo": grid.relative_to.name(),
    })
}

/// The document's revision without a preview on top: the one the open gesture began at.
fn base_revision(st: &designcraft_engine::DocState) -> u64 {
    st.interaction.as_ref().map_or(st.revision, |it| it.revision)
}

/// With the Type tool and no frame selected: the frame that shows the caret, or every frame that
/// holds part of the selected text.
fn typing_frame_ids(app: &DesignApp) -> Option<Value> {
    let st = app.session.active()?;
    if !st.selection.items.is_empty() || st.selection.text.is_none() {
        return None;
    }
    let ids: Vec<u64> = designcraft_engine::cmd::text_frame_options_frames(&app.session).iter().map(|f| f.0).collect();
    Some(json!(ids))
}

/// A 0..1 tint as a percentage ("40", "12.5").
fn percent(t: f32) -> String {
    let s = format!("{:.2}", f64::from(t) * 100.0);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Preview on: the options show on the page (redone when a field changes) without an undo step;
/// off, the page goes back.
fn text_frame_preview(app: &mut DesignApp, d: &mut Dialog) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        clear_preview_replaced(d);
        return;
    }
    if preview_in_other_document(app, d) {
        return;
    }
    let params = match text_frame_params(app, d) {
        Ok(p) => Value::Object(p),
        Err(e) => {
            // Values OK would refuse don't stay on the page: it goes back to how it was.
            if shown.is_some() {
                take_off_dialog_preview(app, d);
            }
            d.fields.insert("status".into(), json!(e));
            return;
        }
    };
    if shown.as_ref() == Some(&params) {
        return;
    }
    // Nothing edited (yet, or any more): the page as it was.
    if params.as_object().is_some_and(|m| m.keys().all(|k| k == "ids")) {
        if shown.is_some() {
            take_off_dialog_preview(app, d);
        }
        return;
    }
    if shown.is_none() {
        if let Err(e) = app.session.begin_interaction("Text Frame Options") {
            d.fields.insert("status".into(), json!(e.to_string()));
            return;
        }
        record_preview_owner(app, d);
    }
    match app.session.preview("object.textFrameOptions", params.clone()) {
        Ok(()) => d.fields.remove("status"),
        Err(e) => d.fields.insert("status".into(), json!(e.to_string())),
    };
    d.fields.insert(PREVIEWED.into(), params);
}

/// A dialog's preview goes from the document it was shown in, also when another document is
/// active now. An interaction begun there since the preview, which replaced the preview's own,
/// stays open.
pub(crate) fn end_dialog_preview(app: &mut DesignApp, d: &mut Dialog) {
    let uid = d.fields.get(PREVIEW_DOC).and_then(Value::as_u64).or_else(|| app.session.active().map(|st| st.uid));
    // After Undo or Redo ended the preview, the document is still named but its interaction (if
    // any) is not the preview's.
    let ours = (d.fields.contains_key(PREVIEWED) || d.fields.contains_key(PREVIEW_INTERACTION))
        && uid.is_some_and(|uid| app.session.documents().iter().any(|st| st.uid == uid && is_preview_interaction(st, d)));
    for key in [PREVIEWED, PREVIEW_DOC, PREVIEW_INTERACTION] {
        d.fields.remove(key);
    }
    if ours && let Some(uid) = uid {
        app.session.cancel_interaction_of(uid);
    }
}

/// Takes a dialog's preview off the page while Preview stays on (a field OK would refuse, or every
/// field back to the value shown). The dialog keeps the document the preview was shown in, so the
/// next update shows the preview there again and not in another document made active meanwhile.
fn take_off_dialog_preview(app: &mut DesignApp, d: &mut Dialog) {
    let doc = d.fields.get(PREVIEW_DOC).cloned();
    end_dialog_preview(app, d);
    if let Some(doc) = doc {
        d.fields.insert(PREVIEW_DOC.into(), doc);
    }
}

/// Opens `d` in place of the open dialog, whose preview goes from the document it was shown in
/// first, also when another document is active now.
pub(crate) fn replace_dialog(app: &mut DesignApp, d: Dialog) {
    if let Some(mut old) = app.ui.dialog.take() {
        end_dialog_preview(app, &mut old);
        // Preferences' unsaved theme goes with it, as Cancel drops it.
        if old.id == "preferences" {
            app.appearance.drop_draft();
        }
    }
    app.ui.dialog = Some(d);
}

/// Ends the preview of the open dialog, if it has one, before another dialog reads the document
/// to open in its place: the values shown are the document's own, not the preview's.
pub(crate) fn end_open_dialog_preview(app: &mut DesignApp) {
    if let Some(mut old) = app.ui.dialog.take() {
        end_dialog_preview(app, &mut old);
        app.ui.dialog = Some(old);
    }
}

/// Records the document and the interaction a dialog's preview was just begun in.
pub(crate) fn record_preview_owner(app: &DesignApp, d: &mut Dialog) {
    let st = app.session.active();
    d.fields.insert(PREVIEW_DOC.into(), json!(st.map(|st| st.uid)));
    match st.and_then(|st| st.interaction.as_ref()) {
        Some(it) => d.fields.insert(PREVIEW_INTERACTION.into(), json!(it.id)),
        None => d.fields.remove(PREVIEW_INTERACTION),
    };
}

/// Whether `st`'s open interaction is the one the dialog's preview was begun in, and not one that
/// replaced it. A dialog that records no interaction does not own any open interaction.
fn is_preview_interaction(st: &designcraft_engine::DocState, d: &Dialog) -> bool {
    let Some(it) = st.interaction.as_ref() else { return false };
    d.fields.get(PREVIEW_INTERACTION).and_then(Value::as_u64) == Some(it.id)
}

/// Whether the open dialog's preview owns the active document's open interaction, so that
/// replacing the dialog ends it.
pub(crate) fn open_dialog_owns_interaction(app: &DesignApp) -> bool {
    let (Some(d), Some(st)) = (app.ui.dialog.as_ref(), app.session.active()) else { return false };
    d.fields.get(PREVIEW_DOC).and_then(Value::as_u64) == Some(st.uid) && is_preview_interaction(st, d)
}

/// The status line while a dialog's preview is shown in a document that is not the active one.
const PREVIEW_IN_OTHER_DOCUMENT: &str = "The preview is shown in another document. Switch back to that document to change it.";

/// The status line when OK would make its change inside the active document's own interaction.
const FINISH_OPEN_INTERACTION: &str = "Finish the action in progress in the active document before you click OK.";

/// The status line while a gesture other than the preview's is open in the preview's document.
const PREVIEW_REPLACED: &str = "Finish the action in progress in this document to update the preview.";

/// Removes the status line that waited for another gesture to end, once Preview is turned off: no
/// update waits any more. A dialog whose preview was never shown records no document, so this runs
/// whether or not the dialog owns a preview. Validation errors and `PREVIEW_ENDED` stay.
pub(crate) fn clear_preview_replaced(d: &mut Dialog) {
    if d.fields.get("status").and_then(Value::as_str) == Some(PREVIEW_REPLACED) {
        d.fields.remove("status");
    }
}

/// The status line once a gesture that replaced the preview has ended.
const PREVIEW_ENDED: &str = "The preview ended with the action in progress. Turn on Preview to show it again.";

/// Refuses a preview update while the dialog's preview is shown in a document other than the
/// active one (the update would be written into the active document), or while a gesture other
/// than the preview's is open in its document (the update would be written into that gesture, or
/// a new preview would replace it), with the reason on the status line. Once that document is
/// active again, the reason goes. Once the gesture ends, Preview is turned off with the reason on
/// the status line.
pub(crate) fn preview_in_other_document(app: &DesignApp, d: &mut Dialog) -> bool {
    let active = app.session.active().map(|st| st.uid);
    // A closed document takes the preview with it: this update is skipped, and the next one starts
    // the preview in the active document.
    if d.fields.get(PREVIEW_DOC).and_then(Value::as_u64).is_some_and(|uid| app.session.documents().iter().all(|st| st.uid != uid)) {
        for key in [PREVIEWED, PREVIEW_DOC, PREVIEW_INTERACTION] {
            d.fields.remove(key);
        }
        if d.fields.get("status").and_then(Value::as_str) == Some(PREVIEW_IN_OTHER_DOCUMENT) {
            d.fields.remove("status");
        }
        return true;
    }
    if d.fields.get(PREVIEW_DOC).and_then(Value::as_u64).is_none_or(|uid| Some(uid) == active) {
        // A gesture open in the document, and not the preview's own: the update would be written
        // into it, or a new preview would replace it.
        let ours = |st: &designcraft_engine::DocState| {
            (d.fields.contains_key(PREVIEWED) || d.fields.contains_key(PREVIEW_INTERACTION)) && is_preview_interaction(st, d)
        };
        if let Some(st) = app.session.active()
            && st.interaction.is_some()
            && !ours(st)
        {
            d.fields.insert("status".into(), json!(PREVIEW_REPLACED));
            return true;
        }
        if let Some(st) = app.session.active()
            && d.fields.contains_key(PREVIEWED)
            && st.interaction.is_none()
        {
            // The gesture that replaced the preview has ended, and the preview with it. The
            // dialog does not start another preview on the document that gesture left.
            for key in [PREVIEWED, PREVIEW_DOC, PREVIEW_INTERACTION] {
                d.fields.remove(key);
            }
            d.fields.insert("preview".into(), json!(false));
            d.fields.insert("status".into(), json!(PREVIEW_ENDED));
            // Preview turns off while focus is elsewhere (typically the canvas), so the status line
            // is also announced through the live region.
            if let Some(ctx) = &app.egui_ctx {
                craft_ui::runtime::access::announce(ctx, PREVIEW_ENDED, craft_ui::runtime::access::Politeness::Polite);
            }
            return true;
        }
        if matches!(d.fields.get("status").and_then(Value::as_str), Some(PREVIEW_IN_OTHER_DOCUMENT | PREVIEW_REPLACED | PREVIEW_ENDED)) {
            d.fields.remove("status");
        }
        return false;
    }
    d.fields.insert("status".into(), json!(PREVIEW_IN_OTHER_DOCUMENT));
    true
}

/// Refuses OK in a previewing dialog while the active document has an interaction of its own
/// (not the dialog's preview, also when it replaced the preview's), which the change would be
/// made inside; the dialog stays open with the reason on the status line, and its preview stays.
fn refuse_ok_during_interaction(app: &mut DesignApp, mut d: Dialog) -> Result<Dialog, String> {
    let busy = app.session.active().is_some_and(|st| {
        st.interaction.is_some()
            && !(d.fields.contains_key(PREVIEWED)
                && d.fields.get(PREVIEW_DOC).and_then(Value::as_u64) == Some(st.uid)
                && is_preview_interaction(st, &d))
    });
    if !busy {
        return Ok(d);
    }
    d.fields.insert("status".into(), json!(FINISH_OPEN_INTERACTION));
    app.ui.dialog = Some(d);
    Err(FINISH_OPEN_INTERACTION.into())
}

/// Whether command `id` moves through the undo history: `edit.undo`, `edit.redo`, the History
/// panel's `edit.history.*` commands, or a script with one of them among its steps. A script that
/// runs another script counts, since that script's text may come from an earlier step's result.
pub(crate) fn runs_history(id: &str, params: &Value) -> bool {
    fn moves(id: &str) -> bool {
        matches!(id, "edit.undo" | "edit.redo") || id.starts_with("edit.history.")
    }
    match id {
        "script.run" => params
            .get("text")
            .and_then(Value::as_str)
            .and_then(|t| designcraft_engine::script::parse(t).ok())
            .is_some_and(|steps| steps.iter().any(|s| moves(&s.command) || s.command == "script.run")),
        _ => moves(id),
    }
}

/// Ends the open dialog's preview before Undo or Redo runs in the document it is shown in, so they
/// act on the document without it and a later OK or Cancel does not put back the document from
/// before them. The dialog keeps that document as its preview's, and shows its preview again on
/// the document they leave once that document is active. A script ends the preview also when
/// another document is active, since its steps can make the preview's document active first.
pub(crate) fn end_preview_before_history(app: &mut DesignApp, id: &str) {
    let Some(d) = app.ui.dialog.as_mut() else { return };
    let Some(uid) = d.fields.get(PREVIEW_DOC).and_then(Value::as_u64) else { return };
    let active = app.session.active().map(|st| st.uid);
    let Some(st) = app.session.documents().iter().find(|st| st.uid == uid) else { return };
    if !d.fields.contains_key(PREVIEWED) || (id != "script.run" && active != Some(uid)) || !is_preview_interaction(st, d) {
        return;
    }
    d.fields.remove(PREVIEWED);
    d.fields.remove(PREVIEW_INTERACTION);
    app.session.cancel_interaction_of(uid);
}

/// Whether the user changed `key` from what the dialog showed.
fn edited(d: &Dialog, key: &str) -> bool {
    let shown = match d.fields.get("_shown").and_then(|s| s.get(key)) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => return d.fields.contains_key(key),
    };
    d.fields.contains_key(key) && d.s(key).trim() != shown.trim()
}

/// The custom baseline grid of Text Frame Options: `None` if nothing about it was edited, else off
/// (null) or the fields the user changed.
fn text_frame_baseline_grid(d: &Dialog, bad: &dyn Fn(&str) -> String) -> Result<Option<Value>, String> {
    let grid_keys = ["customGrid", "gridStart", "gridIncrement", "gridRelativeTo"];
    if !grid_keys.iter().any(|k| edited(d, k)) {
        return Ok(None);
    }
    if !d.b("customGrid") {
        return Ok(Some(Value::Null));
    }
    let all = edited(d, "customGrid");
    let mut g = Map::new();
    if all || edited(d, "gridStart") {
        g.insert("start".into(), json!(d.m("gridStart").ok_or_else(|| bad("the baseline grid start is not a measure"))?));
    }
    if all || edited(d, "gridIncrement") {
        g.insert(
            "increment".into(),
            json!(d.m("gridIncrement").filter(|v| *v > 0.0).ok_or_else(|| bad("the baseline grid increment must be a measure greater than zero"))?),
        );
    }
    if all || edited(d, "gridRelativeTo") {
        g.insert("relativeTo".into(), json!(d.s("gridRelativeTo")));
    }
    Ok(Some(Value::Object(g)))
}

fn confirm_text_frame_options(app: &mut DesignApp, d: &mut Dialog) -> Result<Value, String> {
    seed_text_frame_options(app, d);
    // The preview goes from its document; the options are set once, as one undo step. The dialog
    // keeps that document, so a refused value does not move the preview elsewhere.
    if d.fields.contains_key(PREVIEWED) {
        take_off_dialog_preview(app, d);
    }
    let p = text_frame_params(app, d)?;
    if p.keys().all(|k| k == "ids") {
        return Ok(Value::Null);
    }
    app.run("object.textFrameOptions", Value::Object(p))
}

/// The `object.textFrameOptions` params of what the dialog changed.
fn text_frame_params(app: &DesignApp, d: &Dialog) -> Result<Map<String, Value>, String> {
    let mut p = Map::new();
    let bad = |what: &str| format!("Text Frame Options: {what}");
    if edited(d, "columns") {
        p.insert("columns".into(), json!(d.n("columns").ok_or_else(|| bad("the number of columns is not a number"))?.max(1.0) as u64));
    }
    if edited(d, "gutter") {
        p.insert("gutter".into(), json!(d.m("gutter").ok_or_else(|| bad("the gutter is not a measure"))?));
    }
    let sides = ["insetTop", "insetLeft", "insetBottom", "insetRight"];
    if edited(d, "inset") {
        p.insert("inset".into(), json!(d.m("inset").ok_or_else(|| bad("the inset is not a measure"))?));
    } else if sides.iter().any(|k| edited(d, k)) {
        // Sides left as shown are null: each selected frame keeps its own.
        let mut inset = [None; 4];
        for (v, k) in inset.iter_mut().zip(sides) {
            if edited(d, k) {
                *v = Some(d.m(k).ok_or_else(|| bad("an inset is not a measure"))?);
            }
        }
        p.insert("inset".into(), json!(inset));
    }
    if edited(d, "balanceColumns") {
        p.insert("balanceColumns".into(), json!(d.b("balanceColumns")));
    }
    if edited(d, "verticalJustification") {
        p.insert("verticalJustification".into(), json!(d.s("verticalJustification")));
    }
    for key in ["columnsKind", "firstBaseline"] {
        if edited(d, key) {
            p.insert(key.into(), json!(d.s(key)));
        }
    }
    // The width counts only for Fixed Width columns (Fixed Number shows it).
    if d.s("columnsKind") == "fixedWidth" && (edited(d, "columnWidth") || edited(d, "columnsKind")) {
        p.insert("columnWidth".into(), json!(d.m("columnWidth").ok_or_else(|| bad("the column width is not a measure"))?));
    }
    if edited(d, "firstBaselineMin") {
        p.insert("firstBaselineMin".into(), json!(d.m("firstBaselineMin").ok_or_else(|| bad("the first baseline minimum is not a measure"))?));
    }
    for key in ["balanceColumns", "ignoreWrap"] {
        if edited(d, key) {
            p.insert(key.into(), json!(d.b(key)));
        }
    }
    if edited(d, "columnRule") {
        p.insert("columnRule".into(), json!(d.b("columnRule")));
    }
    if edited(d, "columnRuleWeight") {
        p.insert("columnRuleWeight".into(), json!(d.pt("columnRuleWeight").ok_or_else(|| bad("the column rule weight is not a measure"))?));
    }
    if edited(d, "columnRuleColor") {
        p.insert("columnRuleColor".into(), json!(d.s("columnRuleColor")));
    }
    if edited(d, "columnRuleTint") {
        p.insert("columnRuleTint".into(), json!(d.n("columnRuleTint").ok_or_else(|| bad("the column rule tint is not a number"))? / 100.0));
    }
    for (key, what) in [
        ("columnRuleTopInset", "the column rule top inset is not a measure"),
        ("columnRuleBottomInset", "the column rule bottom inset is not a measure"),
        ("columnRuleOffset", "the column rule offset is not a measure"),
    ] {
        if edited(d, key) {
            p.insert(key.into(), json!(d.m(key).ok_or_else(|| bad(what))?));
        }
    }
    for key in ["autoSize", "autoSizeReference"] {
        if edited(d, key) {
            p.insert(key.into(), json!(d.s(key)));
        }
    }
    for key in ["useMinimumHeight", "useMinimumWidth", "noLineBreaks"] {
        if edited(d, key) {
            p.insert(key.into(), json!(d.b(key)));
        }
    }
    for (key, what) in [("minimumHeight", "the minimum height is not a measure"), ("minimumWidth", "the minimum width is not a measure")] {
        if edited(d, key) {
            p.insert(key.into(), json!(d.m(key).filter(|v| *v >= 0.0).ok_or_else(|| bad(what))?));
        }
    }
    // The custom baseline grid: off, or the fields the user changed (all of them when it is
    // turned on, since it shows the document grid's).
    if let Some(grid) = text_frame_baseline_grid(d, &bad)? {
        p.insert("baselineGrid".into(), grid);
    }
    if edited(d, "paragraphSpacingLimit") {
        p.insert(
            "paragraphSpacingLimit".into(),
            json!(d.m("paragraphSpacingLimit").filter(|v| *v >= 0.0).ok_or_else(|| bad("the paragraph spacing limit is not a measure"))?),
        );
    }
    if let Some(ids) = text_frame_targets(app, d).map_err(bad)? {
        p.insert("ids".into(), ids);
    }
    Ok(p)
}

/// Typing in a frame: the frame that showed the caret, or every frame that held part of the
/// selected text, when the dialog opened. Those ids are refused once another document is active,
/// once Revert has replaced the document, or once the document has changed (Undo can give a new
/// frame a stored id).
fn text_frame_targets(app: &DesignApp, d: &Dialog) -> Result<Option<Value>, &'static str> {
    let Some(ids) = d.fields.get("_targets").cloned() else { return Ok(typing_frame_ids(app)) };
    let active = app.session.active().map(|doc| doc.identity_epoch);
    if d.fields.get("_targetsDoc").and_then(Value::as_u64) != active {
        return Err("the document the dialog opened on is no longer the active one");
    }
    if d.fields.get("_targetsRevision").and_then(Value::as_u64) != app.session.active().map(base_revision) {
        return Err("the document changed after the dialog opened");
    }
    Ok(Some(ids))
}

/// In a native batch's `pdfImport` dialog: the paths chosen after its PDF, placed once it is confirmed.
pub(crate) const PDF_IMPORT_REST: &str = "rest";

/// The Preferences dialog over `fields`. A bare number in one of its measures is read in the horizontal unit it opens
/// with: the draft's `horizontalUnits`, else the document's, else the one new documents start with.
pub(crate) fn preferences_dialog(app: &DesignApp, fields: Value) -> Dialog {
    let mut d = Dialog::new("preferences", fields);
    d.unit = d
        .fields
        .get("horizontalUnits")
        .and_then(|u| serde_json::from_value(u.clone()).ok())
        .or_else(|| app.session.active().map(|s| s.doc.settings.horizontal_units))
        .unwrap_or(app.session.prefs.default_units.horizontal_units);
    d
}

/// File › Document Setup, filled from the document.
/// The active document's ruler unit (picas without a document).
fn doc_unit(app: &DesignApp) -> Unit {
    app.session.active().map(|s| s.doc.settings.horizontal_units).unwrap_or(Unit::Picas)
}

/// Table › Go to Row…: opens on the target table's first selected row, numbered within its header,
/// body or footer rows.
pub fn open_go_to_row(app: &mut DesignApp) {
    let Ok(t) = app.run("table.get", json!({"cells": false})) else { return };
    let (h, f, r) = (count_at(&t, "headerRows"), count_at(&t, "footerRows"), count_at(&t["range"], "r0"));
    let nr = t["rows"].as_array().map_or(0, Vec::len);
    let (section, n) = if r < h {
        ("header", r + 1)
    } else if r >= nr.saturating_sub(f) {
        ("footer", r + 1 - nr.saturating_sub(f))
    } else {
        ("body", r + 1 - h)
    };
    app.ui.dialog = Some(Dialog::new(
        "goToRow",
        json!({
            "uid": app.session.active().map(|doc| doc.uid),
            "story": t["story"],
            "table": t["table"],
            "section": section,
            "row": n.to_string(),
            "hasHeader": h > 0,
            "hasFooter": f > 0
        }),
    ));
}

fn count_at(v: &Value, k: &str) -> usize {
    v[k].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

/// File › Place Contact Sheet…: bare numbers typed in the dialog are in the document's ruler unit
/// (the defaults keep their explicit `pt`).
pub fn open_contact_sheet(app: &mut DesignApp) {
    app.ui.dialog = Some(contact_sheet_dialog(app, json!({})));
}

/// The Place Contact Sheet dialog with `fields`, its bare numbers in the document's ruler unit,
/// for the menu and for `ui.dialog.open` alike.
pub fn contact_sheet_dialog(app: &DesignApp, fields: Value) -> Dialog {
    let mut d = Dialog::new("contactSheet", fields);
    d.unit = doc_unit(app);
    d
}

/// The document's vertical ruler unit: what a bare number means in a height field.
fn doc_vertical_unit(app: &DesignApp) -> Unit {
    app.session.active().map(|s| s.doc.settings.vertical_units).unwrap_or(Unit::Picas)
}

/// The Rectangle dialog a click with a frame tool opens: the width (points in `params`) shown in
/// the horizontal ruler unit, the height in the vertical one, as Preferences › Units &
/// Increments and the rulers' menus set them (#1964).
pub fn frame_size_dialog(app: &DesignApp, params: Value) -> Dialog {
    let mut d = Dialog::new("frameSize", params);
    for (k, unit) in [("width", doc_unit(app)), ("height", doc_vertical_unit(app))] {
        if let Some(v) = d.fields.get(k).and_then(Value::as_f64) {
            d.fields.insert(k.into(), json!(format_measure(v, unit)));
        }
    }
    d.unit = doc_unit(app);
    d.vertical_unit = Some(doc_vertical_unit(app));
    d
}

/// Layout › Create Guides…: guides go on every page of the spread in view (or of the parent
/// spread being edited), as InDesign's do; "This page" narrows them to
/// the page in view. The gutters are typed in the document's ruler unit.
pub fn open_create_guides(app: &mut DesignApp) {
    end_open_dialog_preview(app);
    let unit = doc_unit(app);
    let Some((spread, page)) = crate::canvas::current_spread_page(app) else { return };
    let gutter = json!(format_measure(12.0, unit));
    let mut d = Dialog::new(
        "createGuides",
        json!({"rows": 0, "columns": 0, "rowGutter": gutter, "columnGutter": gutter, "fitTo": "margins", "removeExisting": false,
            "spread": serde_json::to_value(spread).unwrap_or(json!(0)), "page": page,
            // InDesign puts the guides on both pages of a facing spread (and a parent spread is
            // edited as a whole, so they show on every page that uses it).
            "target": "spread",
            "where": target_description(app, spread, page)}),
    );
    d.unit = unit;
    replace_dialog(app, d);
}

/// "Page 4" / "Pages 4–5" / "Parent A-Parent": what a dialog's target choice refers to.
fn target_description(app: &DesignApp, spread: SpreadRef, page: usize) -> String {
    let Some(st) = app.session.active() else { return String::new() };
    match spread {
        SpreadRef::Doc(si) => {
            let first = st.doc.first_page_of_spread(si);
            format!("page {}", app.session.page_label(first + page))
        }
        SpreadRef::Parent(pi) => {
            let name = st.doc.parents.get(pi).and_then(|p| p.parent.as_ref()).map(|i| i.label()).unwrap_or_default();
            format!("parent {name}")
        }
    }
}

/// Layout › Margins and Columns…: the margins and columns of the page in view (or of the parent
/// spread while parents are edited), shown and typed in the document's ruler unit.
pub fn open_margins_and_columns(app: &mut DesignApp) {
    end_open_dialog_preview(app);
    let unit = doc_unit(app);
    let parent = crate::canvas::current_parent_page(app);
    let cur = crate::canvas::current_page(app).unwrap_or(0);
    let Some(st) = app.session.active() else { return };
    let page = match parent {
        Some((pi, qi)) => st.doc.parents.get(pi).and_then(|s| s.pages.get(qi)),
        None => st.doc.page(cur),
    };
    let Some(pg) = page else { return };
    let fm = |v: f64| json!(format_measure(v, unit));
    // The pages of the spread in view: both pages of a facing spread.
    let spread_pages: Vec<usize> = match parent {
        Some((pi, _)) => (0..st.doc.parents.get(pi).map_or(0, |s| s.pages.len())).collect(),
        None => st.doc.page_loc(cur).map_or_else(Vec::new, |(si, _)| {
            let first = st.doc.first_page_of_spread(si);
            (first..first + st.doc.spreads.get(si).map_or(0, |s| s.pages.len())).collect()
        }),
    };
    let where_ = match parent {
        Some((pi, qi)) => target_description(app, SpreadRef::Parent(pi), qi),
        None => format!("page {}", app.session.page_label(cur)),
    };
    let mut f = json!({
        "columns": pg.columns.count, "gutter": fm(pg.columns.gutter),
        "marginTop": fm(pg.margins.top), "marginBottom": fm(pg.margins.bottom),
        "marginInside": fm(pg.margins.inside), "marginOutside": fm(pg.margins.outside),
        "adjustLayout": false, "page": cur, "spreadPages": spread_pages,
        "target": if parent.is_some() { "spread" } else { "page" }, "where": where_,
    });
    if let Some((pi, qi)) = parent {
        f["parent"] = json!(pi);
        f["parentPage"] = json!(qi);
    }
    let mut d = Dialog::new("marginsAndColumns", f);
    d.unit = unit;
    replace_dialog(app, d);
}

/// The margin fields of Margins and Columns: (key, label on a facing page, label on a single one).
const MARGIN_FIELDS: [(&str, &str, &str); 4] = [
    ("marginTop", "Top:", "Top:"),
    ("marginBottom", "Bottom:", "Bottom:"),
    ("marginInside", "Inside:", "Left:"),
    ("marginOutside", "Outside:", "Right:"),
];

/// Linked margins: a margin changed since the dialog last looked (typed, or set over the control
/// channel) is all four.
fn link_margins(d: &mut Dialog) {
    let now: Vec<String> = MARGIN_FIELDS.iter().map(|(k, _, _)| d.s(k)).collect();
    let seen: Vec<String> = d.fields.get("_margins").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_else(|| now.clone());
    let mut now = now;
    if d.b("link")
        && let Some(i) = now.iter().zip(&seen).position(|(a, b)| a != b)
    {
        let v = now[i].clone();
        for (k, _, _) in &MARGIN_FIELDS {
            d.fields.insert((*k).into(), json!(v));
        }
        now = vec![v; MARGIN_FIELDS.len()];
    }
    d.fields.insert("_margins".into(), json!(now));
}

/// The command params of the Margins and Columns or Create Guides dialog. A measure that does
/// not parse is an error to show, never a silent 0.
fn layout_dialog_params(d: &Dialog) -> Result<Value, String> {
    let measure =
        |key: &str, what: &str| d.m(key).filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| format!("Enter a valid {what}, e.g. 12 or 12 mm."));
    if d.id == "createGuides" {
        let (row_gutter, column_gutter) = (measure("rowGutter", "gutter")?, measure("columnGutter", "gutter")?);
        let mut p = json!({"rows": d.n("rows").unwrap_or(0.0).max(0.0) as u64, "columns": d.n("columns").unwrap_or(0.0).max(0.0) as u64,
            "rowGutter": row_gutter, "columnGutter": column_gutter, "fitTo": d.s("fitTo"),
            "removeExisting": d.b("removeExisting"), "spread": d.fields.get("spread").cloned().unwrap_or(json!(0))});
        // Without `page` the command covers every page of the spread.
        if d.s("target") != "spread" {
            p["page"] = d.fields.get("page").cloned().unwrap_or(json!(0));
        }
        return Ok(p);
    }
    let mut v = Map::new();
    for (k, key) in [("top", "marginTop"), ("bottom", "marginBottom"), ("inside", "marginInside"), ("outside", "marginOutside")] {
        v.insert(k.into(), json!(measure(key, &format!("{k} value"))?));
    }
    let gutter = measure("gutter", "gutter value")?;
    let mut p =
        json!({"margins": v, "columns": d.n("columns").unwrap_or(1.0).max(1.0) as u64, "gutter": gutter, "adjustLayout": d.b("adjustLayout")});
    let spread_pages: Vec<u64> =
        d.fields.get("spreadPages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    if let Some(pi) = d.fields.get("parent").and_then(Value::as_u64) {
        p["parent"] = json!(pi);
        p["pages"] =
            if d.s("target") == "page" { json!([d.fields.get("parentPage").and_then(Value::as_u64).unwrap_or(0)]) } else { json!(spread_pages) };
    } else {
        match d.s("target").as_str() {
            "all" => {}
            "spread" if !spread_pages.is_empty() => p["pages"] = json!(spread_pages),
            _ => p["pages"] = json!([d.fields.get("page").and_then(Value::as_u64).unwrap_or(0)]),
        }
    }
    Ok(p)
}

/// Preview on: the change shows on the page (redone when a field changes) without an undo step;
/// off, the page goes back.
fn layout_dialog_preview(app: &mut DesignApp, d: &mut Dialog, cmd: &str, label: &str) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        clear_preview_replaced(d);
        return;
    }
    let params = match layout_dialog_params(d) {
        Ok(p) => p,
        Err(e) => {
            d.fields.insert("status".into(), json!(e));
            return;
        }
    };
    if preview_in_other_document(app, d) || shown.as_ref() == Some(&params) {
        return;
    }
    if shown.is_none()
        && let Err(e) = app.session.begin_interaction(label)
    {
        d.fields.insert("status".into(), json!(e.to_string()));
        return;
    }
    if shown.is_none() {
        record_preview_owner(app, d);
    }
    match app.session.preview(cmd, params.clone()) {
        Ok(()) => d.fields.remove("status"),
        Err(e) => d.fields.insert("status".into(), json!(e.to_string())),
    };
    d.fields.insert(PREVIEWED.into(), params);
}

pub fn open_document_setup(app: &mut DesignApp) {
    let Ok(cur) = app.session.execute("layout.documentSetup", &json!({})) else { return };
    let units = app.session.active().map(|s| s.doc.settings.horizontal_units).unwrap_or(Unit::Picas);
    let fm = |v: &Value| json!(format_measure(v.as_f64().unwrap_or(0.0), units));
    let mut f = json!({"intent": cur["intent"], "pages": cur["pages"], "startPage": cur["startPage"], "facingPages": cur["facingPages"],
        "binding": cur["binding"], "width": fm(&cur["width"]), "height": fm(&cur["height"]), "units": units,
        "primaryTextFrame": cur["primaryTextFrame"]});
    for (k, values) in [
        ("margin", ["top", "bottom", "inside", "outside"].map(|e| cur["margins"][e].clone())),
        ("bleed", [0, 1, 2, 3].map(|i| cur["bleed"][i].clone())),
        ("slug", [0, 1, 2, 3].map(|i| cur["slug"][i].clone())),
    ] {
        for (e, v) in SETUP_EDGES.iter().zip(&values) {
            f[format!("{k}{e}")] = fm(v);
        }
        let first = values[0].as_f64();
        f[format!("{k}Linked")] = json!(values.iter().all(|v| v.as_f64() == first));
    }
    // The margins as shown: OK applies them to every page only when they were edited.
    f["marginsShown"] = json!(SETUP_EDGES.map(|e| f[format!("margin{e}")].clone()));
    // The size as shown: OK sends it only when edited, so resized pages and parents keep theirs.
    f["widthShown"] = f["width"].clone();
    f["heightShown"] = f["height"].clone();
    let mut d = Dialog::new("documentSetup", f);
    d.unit = units;
    app.ui.dialog = Some(d);
}

/// The fields of File › File Info, in the order the dialog shows them, with their labels.
const FILE_INFO_FIELDS: [(&str, &str); 6] = [
    ("documentTitle", "Document Title:"),
    ("author", "Author:"),
    ("description", "Description:"),
    ("keywords", "Keywords:"),
    ("copyrightNotice", "Copyright Notice:"),
    ("copyrightInfoUrl", "Copyright Info URL:"),
];

/// File › File Info, filled from the document. Keywords show as one line, separated by semicolons.
pub fn open_file_info(app: &mut DesignApp) {
    let Ok(cur) = app.session.execute("file.info.get", &json!({})) else { return };
    let mut f = Map::new();
    for (key, _) in FILE_INFO_FIELDS {
        let v = match &cur[key] {
            Value::Array(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; "),
            v => v.as_str().unwrap_or_default().to_string(),
        };
        f.insert(key.into(), Value::String(v));
    }
    // The keywords as shown and as stored: OK sends them only when they were edited, and then a
    // stored keyword holding a semicolon or comma that is still there whole stays one keyword.
    let shown = f.get("keywords").cloned().unwrap_or_default();
    f.insert("keywordsShown".into(), shown);
    f.insert("keywordsStored".into(), cur["keywords"].clone());
    // The document the fields belong to, should another one become active before OK.
    f.insert("uid".into(), json!(app.session.active().map(|doc| doc.uid)));
    app.ui.dialog = Some(Dialog::new("fileInfo", Value::Object(f)));
}

/// File Info's OK: every field the dialog holds, as typed (an empty one clears it); the keywords
/// only when they were edited. A field that is not text (a keyword list, or `null` from
/// `ui.dialog.open`) goes to `file.info` as it is. The fields go to the document the dialog was
/// opened for, even when another one became active meanwhile, and the active document stays
/// active; when the dialog's document has closed, nothing is stored.
fn confirm_file_info(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let keywords_edited = d.fields.get("keywordsShown").and_then(Value::as_str) != Some(d.s("keywords").as_str());
    let stored: Vec<String> = match d.fields.get("keywordsStored") {
        Some(Value::Array(words)) => words.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    let p: Map<String, Value> = FILE_INFO_FIELDS
        .iter()
        .filter(|(key, _)| d.fields.contains_key(*key))
        .filter(|(key, _)| *key != "keywords" || keywords_edited)
        .map(|(key, _)| {
            let v = match d.fields.get(*key) {
                Some(Value::String(s)) if *key == "keywords" => json!(designcraft_doc::file_info::parse_keywords_keeping(s, &stored)),
                Some(v) => v.clone(),
                None => Value::Null,
            };
            (key.to_string(), v)
        })
        .collect();
    let uid = d.fields.get("uid").and_then(Value::as_u64);
    let active = app.session.active().map(|doc| doc.uid);
    if uid.is_none() || uid == active {
        return app.run("file.info", Value::Object(p));
    }
    let index = |app: &DesignApp, uid: Option<u64>| app.session.documents().iter().position(|doc| Some(doc.uid) == uid);
    let Some(i) = index(app, uid) else { return Ok(Value::Null) };
    // Switching documents ends the active document's Data Merge preview; it is shown again after.
    let preview = app.session.active().and_then(|doc| doc.preview_record);
    app.run("file.activate", json!({"index": i}))?;
    let r = app.run("file.info", Value::Object(p));
    if let Some(back) = index(app, active) {
        app.run("file.activate", json!({"index": back}))?;
        if let Some(record) = preview {
            app.run("data.preview", json!({"record": record}))?;
        }
    }
    r
}

/// The edges of Document Setup's margins, bleed and slug (field suffixes).
const SETUP_EDGES: [&str; 4] = ["Top", "Bottom", "Inside", "Outside"];

/// The units Document Setup shows its measures in (the document's horizontal units).
fn setup_units(d: &Dialog) -> Unit {
    d.fields.get("units").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(d.unit)
}

/// A Document Setup measure in points, read as every dialog reads its measures.
fn setup_measure(d: &Dialog, key: &str) -> Option<f64> {
    d.m(key).filter(|v| v.is_finite())
}

/// Document Setup's OK: `layout.documentSetup` with what was typed; a value that can't be read is
/// refused before anything changes. The margins (the first page's, shown) go to every page only
/// when they were edited, and so does the size, so pages keep their own margins and sizes otherwise.
fn confirm_document_setup(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let measure = |key: &str| setup_measure(d, key).ok_or_else(|| format!("{key}: not a measure"));
    let edges = |group: &str| -> Result<Vec<f64>, String> { SETUP_EDGES.iter().map(|e| measure(&format!("{group}{e}"))).collect() };
    let count = |key: &str| d.n(key).filter(|n| n.is_finite() && *n >= 1.0).map(|n| n as u64).ok_or_else(|| format!("{key}: a whole number from 1"));
    let size = |key: &str| -> Result<Option<f64>, String> {
        let v = measure(key)?;
        Ok((d.fields.get(key) != d.fields.get(&format!("{key}Shown"))).then_some(v))
    };
    let margins = edges("margin")?;
    let shown = d.fields.get("marginsShown").and_then(Value::as_array);
    let edited = SETUP_EDGES.iter().enumerate().any(|(i, e)| shown.and_then(|s| s.get(i)) != d.fields.get(&format!("margin{e}")));
    let mut p = json!({"intent": d.s("intent"), "pages": count("pages")?, "startPage": count("startPage")?, "facingPages": d.b("facingPages"),
        "binding": d.s("binding"), "bleed": edges("bleed")?, "slug": edges("slug")?});
    // Only the Adjust Layout button asks for an adjustment.
    if let Some(adjust) = d.fields.get("adjustLayout").and_then(Value::as_bool) {
        p["adjustLayout"] = json!(adjust);
    }
    if let Some(w) = size("width")? {
        p["width"] = json!(w);
    }
    if let Some(h) = size("height")? {
        p["height"] = json!(h);
    }
    if edited {
        p["margins"] = json!({"top": margins[0], "bottom": margins[1], "inside": margins[2], "outside": margins[3]});
    }
    app.run("layout.documentSetup", p)
}

/// Whether Adjust Locked Content is on when the Adjust Layout dialog opens. The command's own default is off.
const ADJUST_LOCKED_CONTENT: bool = true;

/// Seed and open the Adjust Layout dialog from the active document's setup.
pub fn open_adjust_layout(app: &mut DesignApp) {
    let Ok(cur) = app.session.execute("layout.adjust", &json!({})) else { return };
    let units = app.session.active().map(|s| s.doc.settings.horizontal_units).unwrap_or(Unit::Picas);
    let fm = |v: f64| json!(format_measure(v, units));
    let w = cur["width"].as_f64().unwrap_or(612.0);
    let h = cur["height"].as_f64().unwrap_or(792.0);
    let (page_w, page_h) = app.session.active().and_then(|s| s.doc.page(0)).map(|pg| (pg.width, pg.height)).unwrap_or((w, h));
    let mt = cur["margins"]["top"].as_f64().unwrap_or(36.0);
    let mb = cur["margins"]["bottom"].as_f64().unwrap_or(36.0);
    let mi = cur["margins"]["inside"].as_f64().unwrap_or(36.0);
    let mo = cur["margins"]["outside"].as_f64().unwrap_or(36.0);
    let mut f = json!({
        "uid": app.session.active().map(|doc| doc.identity_epoch),
        "units": units,
        "facingPages": cur["facingPages"],
        "width": fm(w),
        "height": fm(h),
        "origWidth": w,
        "origHeight": h,
        "origPageWidth": page_w,
        "origPageHeight": page_h,
        "origMarginTop": mt,
        "origMarginBottom": mb,
        "origMarginInside": mi,
        "origMarginOutside": mo,
        "autoAdjustMargins": false,
        "adjustFontSize": false,
        "fontSizeLimits": false,
        "minFontSize": 6.0,
        "maxFontSize": 324.0,
        "adjustLockedContent": ADJUST_LOCKED_CONTENT,
    });
    for (k, values) in [("margin", [mt, mb, mi, mo]), ("bleed", [0, 1, 2, 3].map(|i| cur["bleed"][i].as_f64().unwrap_or(0.0)))] {
        for (e, v) in SETUP_EDGES.iter().zip(values) {
            f[format!("{k}{e}")] = fm(v);
        }
        let first = values[0];
        f[format!("{k}Linked")] = json!(values.iter().all(|v| (v - first).abs() < 1e-6));
    }
    f["marginsShown"] = json!(SETUP_EDGES.map(|e| f[format!("margin{e}")].clone()));
    // The exact points behind the texts shown, so OK sends them rather than the rounded text.
    f["widthExact"] = json!([f["width"].clone(), w]);
    f["heightExact"] = json!([f["height"].clone(), h]);
    for (e, v) in SETUP_EDGES.iter().zip([0, 1, 2, 3].map(|i| cur["bleed"][i].as_f64().unwrap_or(0.0))) {
        f[format!("bleed{e}Exact")] = json!([f[format!("bleed{e}")].clone(), v]);
    }
    f["widthShown"] = f["width"].clone();
    f["heightShown"] = f["height"].clone();
    f["bleedShown"] = json!(SETUP_EDGES.map(|e| f[format!("bleed{e}")].clone()));
    let mut d = Dialog::new("adjustLayout", f);
    d.unit = units;
    app.ui.dialog = Some(d);
}

/// A measure in points for Adjust Layout: the exact value recorded for the text the field still
/// shows (an opened value, a preset or a swapped orientation), else the text as read.
pub(crate) fn exact_measure(d: &Dialog, key: &str) -> Option<f64> {
    if let Some([text, pts]) = d.fields.get(&format!("{key}Exact")).and_then(Value::as_array).map(Vec::as_slice)
        && d.fields.get(key) == Some(text)
        && let Some(v) = pts.as_f64().filter(|v| v.is_finite())
    {
        return Some(v);
    }
    setup_measure(d, key)
}

/// Shows `pts` in `key`'s field (in the dialog's units) and records the exact value behind the text.
pub(crate) fn set_exact_measure(d: &mut Dialog, key: &str, pts: f64) {
    let text = json!(format_measure(pts, setup_units(d)));
    d.fields.insert(format!("{key}Exact"), json!([text.clone(), pts]));
    d.fields.insert(key.into(), text);
}

/// Update displayed margin fields proportionally to page size changes when auto-adjust is enabled.
pub(super) fn sync_adjust_margins(d: &mut Dialog) {
    const PAGE_DIM_TOLERANCE: f64 = 1e-4;
    let Some(doc_ow) = d.n("origWidth").filter(|v| v.is_finite() && *v > 1e-6) else { return };
    let Some(doc_oh) = d.n("origHeight").filter(|v| v.is_finite() && *v > 1e-6) else { return };
    let page_ow = d.n("origPageWidth").filter(|v| v.is_finite() && *v > 1e-6).unwrap_or(doc_ow);
    let page_oh = d.n("origPageHeight").filter(|v| v.is_finite() && *v > 1e-6).unwrap_or(doc_oh);
    let Some(nw) = setup_measure(d, "width").filter(|v| v.is_finite() && *v > 0.0) else { return };
    let Some(nh) = setup_measure(d, "height").filter(|v| v.is_finite() && *v > 0.0) else { return };
    let width_changed = d.fields.get("widthShown") != d.fields.get("width") && (nw - doc_ow).abs() > PAGE_DIM_TOLERANCE;
    let height_changed = d.fields.get("heightShown") != d.fields.get("height") && (nh - doc_oh).abs() > PAGE_DIM_TOLERANCE;
    let sx = if width_changed { nw / page_ow } else { 1.0 };
    let sy = if height_changed { nh / page_oh } else { 1.0 };
    let units = setup_units(d);
    let mut next_margins = Vec::with_capacity(SETUP_EDGES.len());
    for (orig_key, key, scale) in [
        ("origMarginTop", "marginTop", sy),
        ("origMarginBottom", "marginBottom", sy),
        ("origMarginInside", "marginInside", sx),
        ("origMarginOutside", "marginOutside", sx),
    ] {
        if let Some(orig) = d.n(orig_key).filter(|v| v.is_finite()) {
            let next = (orig * scale).max(0.0);
            next_margins.push(next);
            d.fields.insert(key.into(), json!(format_measure(next, units)));
        }
    }
    // Top and bottom scale by one ratio and inside and outside by another: edges that no longer
    // match are not "the same", so the link comes off.
    if next_margins.iter().any(|m| (m - next_margins[0]).abs() > 1e-6) {
        d.fields.insert("marginLinked".into(), Value::Bool(false));
    }
}

/// Confirm Adjust Layout: validate dimensions, margins, bleed, and optional font-size limits, then
/// run `layout.adjust`.
fn confirm_adjust_layout(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    if let Some(uid) = d.fields.get("uid").and_then(Value::as_u64)
        && Some(uid) != app.session.active().map(|doc| doc.identity_epoch)
    {
        return Err(tr("The document the dialog opened on is no longer the active one"));
    }
    let measure = |key: &str| exact_measure(d, key).ok_or_else(|| format!("{key}: not a measure"));
    let width_edited = d.fields.get("widthShown") != d.fields.get("width");
    let height_edited = d.fields.get("heightShown") != d.fields.get("height");
    let auto_margins = d.b("autoAdjustMargins");
    let margins_shown = d.fields.get("marginsShown").and_then(Value::as_array);
    let margins_edited =
        !auto_margins && SETUP_EDGES.iter().enumerate().any(|(i, e)| margins_shown.and_then(|s| s.get(i)) != d.fields.get(&format!("margin{e}")));
    let bleed_shown = d.fields.get("bleedShown").and_then(Value::as_array);
    let bleed_edited = SETUP_EDGES.iter().enumerate().any(|(i, e)| bleed_shown.and_then(|s| s.get(i)) != d.fields.get(&format!("bleed{e}")));
    let adjust_font_size = d.b("adjustFontSize");
    let font_limits = adjust_font_size && d.b("fontSizeLimits");
    let mut p = json!({
        "autoAdjustMargins": auto_margins,
        "adjustFontSize": adjust_font_size,
        "fontSizeLimits": font_limits,
        "adjustLockedContent": d.b("adjustLockedContent"),
    });
    if width_edited {
        let w = measure("width")?;
        if !(1.0..=15552.0).contains(&w) {
            return Err(tr("Page size out of range (1 pt to 216 in)"));
        }
        p["width"] = json!(w);
    }
    if height_edited {
        let h = measure("height")?;
        if !(1.0..=15552.0).contains(&h) {
            return Err(tr("Page size out of range (1 pt to 216 in)"));
        }
        p["height"] = json!(h);
    }
    if margins_edited {
        let top = measure("marginTop")?;
        let bottom = measure("marginBottom")?;
        let inside = measure("marginInside")?;
        let outside = measure("marginOutside")?;
        if [top, bottom, inside, outside].iter().any(|v| !(0.0..=15552.0).contains(v)) {
            return Err(tr("Margins out of range"));
        }
        p["margins"] = json!({"top": top, "bottom": bottom, "inside": inside, "outside": outside});
    }
    if bleed_edited {
        let bleed = [measure("bleedTop")?, measure("bleedBottom")?, measure("bleedInside")?, measure("bleedOutside")?];
        if bleed.iter().any(|v| !(0.0..=720.0).contains(v)) {
            return Err(tr("Bleed out of range"));
        }
        p["bleed"] = json!(bleed);
    }
    if font_limits {
        let font = |key: &str, default: f64| match d.fields.get(key) {
            None => Ok(default),
            Some(_) => d.n(key).or_else(|| d.pt(key)).filter(|v| v.is_finite()).ok_or_else(|| format!("{key}: not a font size")),
        };
        let min_fs = font("minFontSize", 6.0)?;
        let max_fs = font("maxFontSize", 324.0)?;
        if min_fs < designcraft_doc::MIN_TYPE_SIZE || max_fs > designcraft_doc::MAX_TYPE_SIZE || min_fs > max_fs {
            return Err(tr("Font size limits must satisfy {lowest} <= min <= max <= {highest} pt")
                .replace("{lowest}", &designcraft_doc::MIN_TYPE_SIZE.to_string())
                .replace("{highest}", &designcraft_doc::MAX_TYPE_SIZE.to_string()));
        }
        p["minFontSize"] = json!(min_fs);
        p["maxFontSize"] = json!(max_fs);
    }
    // Nothing that sets a size, margin or bleed was edited: the options alone change nothing, so
    // OK reads the setup (a query) instead of running an edit that dirties the document.
    if ["width", "height", "margins", "bleed"].iter().all(|k| p.get(*k).is_none()) {
        return app.run("layout.adjust", json!({}));
    }
    app.run("layout.adjust", p)
}

/// The dialog's localized window title.
pub(crate) fn dialog_title(app: &DesignApp, d: &Dialog) -> String {
    let alert_title = d.s("title");
    let title = match d.id.as_str() {
        "alert" => crate::i18n::tr(&app.ui.language, &alert_title),
        "ruby" => crate::i18n::tr(&app.ui.language, "Ruby"),
        "newDocument" => crate::i18n::tr(&app.ui.language, "New Document"),
        "frameSize" => crate::i18n::tr(&app.ui.language, "Rectangle"),
        "goToRow" => crate::i18n::tr(&app.ui.language, "Go to Row"),
        "goToPage" => crate::i18n::tr(&app.ui.language, "Go to Page"),
        "insertPages" => crate::i18n::tr(&app.ui.language, "Insert Pages"),
        "applyParent" => crate::i18n::tr(&app.ui.language, "Apply Parent to Pages"),
        // Without a text caret the same dialog makes the table's frame too.
        "insertTable" if d.b("create") => crate::i18n::tr(&app.ui.language, "Create Table"),
        "insertTable" => crate::i18n::tr(&app.ui.language, "Insert Table…").trim_end_matches('…').trim_end(),
        "anchoredOptions" => crate::i18n::tr(&app.ui.language, "Anchored Object Options"),
        // The menu items' translations (every language has them), without the ellipsis.
        "convertTextToTable" => crate::i18n::tr(&app.ui.language, "Convert Text to Table…").trim_end_matches('…').trim_end(),
        "convertTableToText" => crate::i18n::tr(&app.ui.language, "Convert Table to Text…").trim_end_matches('…').trim_end(),
        "cellOptions" => crate::i18n::tr(&app.ui.language, "Cell Options"),
        table_forms::TABLE_OPTIONS_ID => crate::i18n::tr(&app.ui.language, "Table Options"),
        table_forms::INSERT_ROWS_ID => crate::i18n::tr(&app.ui.language, "Insert Rows"),
        table_forms::INSERT_COLUMNS_ID => crate::i18n::tr(&app.ui.language, "Insert Columns"),
        table_sort_form::ID => crate::i18n::tr(&app.ui.language, "Sort"),
        "createGuides" => crate::i18n::tr(&app.ui.language, "Create Guides"),
        "marginsAndColumns" => crate::i18n::tr(&app.ui.language, "Margins and Columns"),
        "textFrameOptions" => crate::i18n::tr(&app.ui.language, "Text Frame Options"),
        "colorTheme" => crate::i18n::tr(&app.ui.language, "Color Theme"),
        "documentSetup" => crate::i18n::tr(&app.ui.language, "Document Setup"),
        "adjustLayout" => crate::i18n::tr(&app.ui.language, "Adjust Layout"),
        "fileInfo" => crate::i18n::tr(&app.ui.language, "File Info"),
        // On a page that doesn't start a section yet, InDesign titles it New Section.
        "numberingSection" if d.b("newSection") => crate::i18n::tr(&app.ui.language, "New Section"),
        "numberingSection" => crate::i18n::tr(&app.ui.language, "Numbering & Section Options…").trim_end_matches('…'),
        "findChange" => crate::i18n::tr(&app.ui.language, "Find/Change"),
        "paragraphStyleOptions" if d.b("new") => crate::i18n::tr(&app.ui.language, "New Paragraph Style"),
        "paragraphStyleOptions" => crate::i18n::tr(&app.ui.language, "Paragraph Style Options"),
        id if framework::style_forms::IDS.contains(&id) => crate::i18n::tr(&app.ui.language, framework::style_forms::title(d)),
        id if table_style_forms::IDS.contains(&id) => crate::i18n::tr(&app.ui.language, table_style_forms::title(d)),
        "characterStyleOptions" if d.b("new") => crate::i18n::tr(&app.ui.language, "New Character Style"),
        "characterStyleOptions" => crate::i18n::tr(&app.ui.language, "Character Style Options"),
        "footnoteOptions" => crate::i18n::tr(&app.ui.language, "Footnote Options"),
        "paragraphRules" => crate::i18n::tr(&app.ui.language, "Paragraph Rules"),
        "paragraphLocal" => crate::i18n::tr(
            &app.ui.language,
            match d.s("section").as_str() {
                "span" => "Span Columns",
                "bullets" => "Bullets and Numbering",
                "keep" => "Keep Options",
                "nested" => "Drop Caps and Nested Styles",
                "grep" => "GREP Styles",
                _ => "Paragraph Borders and Shading",
            },
        ),
        "justification" => crate::i18n::tr(&app.ui.language, "Justification"),
        "hyphenation" => crate::i18n::tr(&app.ui.language, "Hyphenation Settings"),
        "insertXref" => crate::i18n::tr(&app.ui.language, "New Cross-Reference"),
        "findFont" => crate::i18n::tr(&app.ui.language, "Find/Replace Font"),
        "polygonSettings" => crate::i18n::tr(&app.ui.language, "Polygon Settings"),
        "userDictionary" => crate::i18n::tr(&app.ui.language, "User Dictionary"),
        "newWorkspace" => crate::i18n::tr(&app.ui.language, "New Workspace"),
        "closeDocument" => crate::i18n::tr(&app.ui.language, "Unsaved Changes"),
        "idmlLoss" => crate::i18n::tr(&app.ui.language, "Save as IDML"),
        "deletePages" => crate::i18n::tr(&app.ui.language, "Warning"),
        "bookOutsideFolder" => crate::i18n::tr(&app.ui.language, "Chapters Outside the Book's Folder"),
        "pagesPanelOptions" => crate::i18n::tr(&app.ui.language, "Panel Options"),
        "newParent" => crate::i18n::tr(&app.ui.language, "New Parent"),
        "parentOptions" => crate::i18n::tr(&app.ui.language, "Parent Options"),
        "updateLink" => crate::i18n::tr(&app.ui.language, "Update Link"),
        "menus" => crate::i18n::tr(&app.ui.language, "Menu Customization"),
        "importOptions" => crate::i18n::tr(&app.ui.language, "Import Options"),
        "spreadsheetImportOptions" => crate::i18n::tr(&app.ui.language, "Spreadsheet Import Options"),
        "loadStyles" => crate::i18n::tr(&app.ui.language, "Load Styles"),
        "fittingOptions" => crate::i18n::tr(&app.ui.language, "Frame Fitting Options"),
        "qrCode" => crate::i18n::tr(&app.ui.language, "Generate QR Code"),
        "preferences" => crate::i18n::tr(&app.ui.language, "Preferences"),
        "print" => crate::i18n::tr(&app.ui.language, "Print"),
        "contactSheet" => crate::i18n::tr(&app.ui.language, "Place Contact Sheet"),
        "pdfImport" => crate::i18n::tr(
            &app.ui.language,
            match (d.b("replace"), d.b("artboards")) {
                (true, true) => "Placed Artboard",
                (true, false) => "Placed PDF Page",
                (false, true) => "Place Artboard",
                (false, false) => "Place PDF",
            },
        ),
        link_forms::WARNING | link_forms::OUTPUT => crate::i18n::tr(&app.ui.language, link_forms::title(&d.id)),
        relink_forms::EXTENSION | relink_forms::UNLINK_MISSING => crate::i18n::tr(&app.ui.language, relink_forms::title(&d.id)),
        "pdfExport" => crate::i18n::tr(&app.ui.language, "Export PDF"),
        "epubExport" => crate::i18n::tr(&app.ui.language, "EPUB Export Options"),
        "exportImages" => crate::i18n::tr(&app.ui.language, "Export Images"),
        "printBooklet" => crate::i18n::tr(&app.ui.language, "Print Booklet"),
        "colorSettings" => crate::i18n::tr(&app.ui.language, "Color Settings"),
        "assignProfiles" => crate::i18n::tr(&app.ui.language, "Assign Profiles"),
        "imageColorSettings" => crate::i18n::tr(&app.ui.language, "Image Color Settings"),
        "profileAlert" => crate::i18n::tr(&app.ui.language, colormgmt_forms::profile_alert_title(d)),
        "layerOptions" => crate::i18n::tr(&app.ui.language, "Object Layer Options"),
        "colorPicker" => crate::i18n::tr(&app.ui.language, "Color Picker"),
        "swatchOptions" => crate::i18n::tr(&app.ui.language, "Swatch Options"),
        "colorGroupOptions" => crate::i18n::tr(&app.ui.language, "Color Group Options"),
        "layerSettings" => crate::i18n::tr(&app.ui.language, "Layer Options"),
        crate::effects_dialog::ID => crate::i18n::tr(&app.ui.language, "Effects"),
        crate::export_batch_dialog::ID => crate::i18n::tr(&app.ui.language, "Export Layouts and Versions"),
        crate::presets_dialog::ID => crate::i18n::tr(&app.ui.language, crate::presets_dialog::title(d)),
        crate::package_dialog::ID => crate::i18n::tr(&app.ui.language, "Package"),
        crate::ink_manager::ID => crate::i18n::tr(&app.ui.language, "Ink Manager"),
        crate::package_dialog::INSTRUCTIONS => crate::i18n::tr(&app.ui.language, "Printing Instructions"),
        crate::object_style_dialog::ID => crate::i18n::tr(&app.ui.language, crate::object_style_dialog::title(d)),
        id => match id.strip_prefix("cmd:").and_then(designcraft_engine::find_command) {
            Some(c) => crate::i18n::tr(&app.ui.language, c.label.trim_end_matches('…')),
            None => crate::i18n::tr(&app.ui.language, "Dialog"),
        },
    };
    title.to_string()
}

/// Whether the dialog's footer has a Cancel button: an alert, and the profile alert of an open (the document is already
/// open, so OK is all it offers; Escape keeps its defaults), have OK only.
pub(crate) fn has_cancel(d: &Dialog) -> bool {
    match d.id.as_str() {
        "alert" => false,
        "profileAlert" => colormgmt_forms::asks_paste(d),
        id if link_forms::is_link_dialog(id) => false,
        _ => true,
    }
}

/// The labels of the dialog's accept and cancel buttons.
pub(crate) fn footer_labels(app: &DesignApp, d: &Dialog) -> (String, &'static str) {
    if let Some((ok, cancel)) = framework::style_forms::footer_labels(d) {
        return (crate::i18n::tr(&app.ui.language, ok).to_string(), cancel);
    }
    let ok_label = match d.id.as_str() {
        "colorTheme" => crate::i18n::tr(&app.ui.language, "Add to Swatches").to_string(),
        "closeDocument" => crate::i18n::tr(&app.ui.language, "  Save  ").to_string(),
        "updateLink" => crate::i18n::tr(&app.ui.language, "  Update  ").to_string(),
        link_forms::WARNING | link_forms::OUTPUT => crate::i18n::tr(&app.ui.language, link_forms::accept_label(&d.id)).to_string(),
        relink_forms::UNLINK_MISSING => crate::i18n::tr(&app.ui.language, "Unlink").to_string(),
        "bookOutsideFolder" => crate::i18n::tr(&app.ui.language, "Update Anyway").to_string(),
        "findFont" => crate::i18n::tr(&app.ui.language, "Replace All").to_string(),
        "newDocument" => format!("  {}  ", crate::i18n::tr(&app.ui.language, "Create")),
        crate::export_batch_dialog::ID => format!("  {}  ", crate::i18n::tr(&app.ui.language, "Export…")),
        crate::package_dialog::ID => crate::i18n::tr(&app.ui.language, "Package…").to_string(),
        crate::package_dialog::INSTRUCTIONS => crate::i18n::tr(&app.ui.language, "Continue").to_string(),
        _ => crate::i18n::tr(&app.ui.language, "  OK  ").to_string(),
    };
    let cancel_label = match d.id.as_str() {
        "newDocument" => "Close",
        "findFont" => "Done",
        _ => "Cancel",
    };
    (ok_label, cancel_label)
}

/// Draw the active localized dialog; open popups own Enter/Escape, and result handling drives confirm or cancel.
pub fn show(app: &mut DesignApp, ctx: &egui::Context) {
    show_in(app, ctx, true);
}

/// [`show`] for an app whose Ui is `enabled` or not: a framework dialog of a disabled app takes no input.
pub fn show_in(app: &mut DesignApp, ctx: &egui::Context, enabled: bool) {
    let shortcuts = app.ui.dialog.as_ref().is_some_and(|d| d.id == crate::shortcuts_dialog::DIALOG_ID);
    if shortcuts || app.shortcut_dialog.is_some() {
        // Also the frames after the dialog was closed from outside, and after another dialog took its place (its edits are
        // cancelled): the framework dialog answers OK and Cancel inside a pass.
        crate::shortcuts_dialog::show(app, ctx);
        if shortcuts {
            return;
        }
    }
    if app.find_missing.is_some() {
        find_missing::show(app, ctx);
        if app.ui.dialog.as_ref().is_some_and(|d| d.id == find_missing::DIALOG_ID) {
            return;
        }
    }
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == "numberingSection") {
        crate::section_options::show_framework(app, ctx);
        return;
    }
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == crate::presets_dialog::ID) {
        crate::presets_dialog::show(app, ctx, enabled);
        return;
    }
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == "preferences") {
        preferences::show(app, ctx, enabled);
        return;
    }
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == crate::ink_manager::ID) {
        crate::ink_manager::show(app, ctx, enabled);
        return;
    }
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == "anchoredOptions") {
        show_anchored_options_window(app, ctx, enabled);
        return;
    }
    if let Some(form) = app.ui.dialog.as_ref().and_then(|d| framework::form(&d.id)) {
        framework::show(app, ctx, form, enabled);
    }
}

/// Cell Options keys of Strokes and Fills (`table.getCellStroke` names) and whether each belongs to the stroke.
const CELL_OPTION_KEYS: [(&str, bool); 11] = [
    ("weight", true),
    ("type", true),
    ("color", true),
    ("tint", true),
    ("gapColor", true),
    ("gapTint", true),
    ("overprint", true),
    ("gapOverprint", true),
    ("fill", false),
    ("fillTint", false),
    ("fillOverprint", false),
];

/// Cell Options keys of the Text, Graphics and Rows and Columns tabs: the `table.getCellOptions` name, and the
/// `table.setCell` key it is sent as (`rowOptions.*` for a row option, `columnOptions.*` for a column option).
const CELL_FIELD_KEYS: [(&str, &str); 12] = [
    ("vj", "vj"),
    ("paragraphSpacingLimit", "paragraphSpacingLimit"),
    ("firstBaseline", "firstBaseline"),
    ("firstBaselineMin", "firstBaselineMin"),
    ("rotation", "rotation"),
    ("clipText", "clipText"),
    ("clipGraphic", "clipGraphic"),
    ("rowHeight", "rowOptions.height"),
    ("rowMode", "rowOptions.mode"),
    ("maxHeight", "rowOptions.maxHeight"),
    ("keepWithNext", "rowOptions.keepWithNext"),
    ("start", "rowOptions.start"),
];

/// The column width field and its `table.setCell` key.
const COLUMN_WIDTH_KEY: (&str, &str) = ("columnWidth", "columnOptions.width");

/// The inset sides, in `[t, l, b, r]` order: the `table.setCell` side name and the draft field of the cell insets
/// (Text) and of the graphic insets (Graphics).
pub(super) const CELL_INSET_SIDES: [(&str, &str, &str); 4] = [
    ("top", "insetTop", "graphicInsetTop"),
    ("left", "insetLeft", "graphicInsetLeft"),
    ("bottom", "insetBottom", "graphicInsetBottom"),
    ("right", "insetRight", "graphicInsetRight"),
];

/// The Cell Options tabs: the `tab` field's value and its caption.
pub(super) const CELL_OPTIONS_TABS: [(&str, &str); 5] = [
    ("text", "Text"),
    ("graphics", "Graphics"),
    ("strokesFills", "Strokes and Fills"),
    ("rowsColumns", "Rows and Columns"),
    ("diagonalLines", "Diagonal Lines"),
];

/// Table › Cell Options › Strokes and Fills….
pub fn open_cell_options(app: &mut DesignApp) -> Result<Value, String> {
    open_cell_options_at(app, "strokesFills")
}

/// Table › Cell Options at `tab` (a `CELL_OPTIONS_TABS` value; another one opens Text).
pub fn open_cell_options_at(app: &mut DesignApp, tab: &str) -> Result<Value, String> {
    app.ui.dialog = Some(cell_options_dialog(app, json!({"tab": tab}))?);
    Ok(Value::Null)
}

/// The Cell Options dialog for the target cells. Its fields start from the cells' values, which it also keeps as
/// `seed`; OK applies the fields that differ from them. `params` (from `ui.dialog.open`) may name the `tab` and enter
/// field values in place of the cells' values, with the Diagonal Lines values in a `diagonal` object. The dialog keeps
/// the document it opened in (`document`: uid and identity epoch, and `Dialog::contents`) and its target cells
/// (`cells`), so OK edits those cells or nothing.
pub fn cell_options_dialog(app: &mut DesignApp, params: Value) -> Result<Dialog, String> {
    let opts = app.session.execute("table.getCellOptions", &json!({})).map_err(|e| e.to_string())?;
    let cells = json!({"story": opts["story"], "table": opts["table"], "rows": opts["rows"], "cols": opts["cols"]});
    let edges = crate::panels::cell_stroke::edges_param(&[true; 6]);
    let mut stroke_query = cells.clone();
    stroke_query["edges"] = edges.clone();
    let stroke = app.session.execute("table.getCellStroke", &stroke_query).map_err(|e| e.to_string())?;
    let diagonal = app.session.execute("table.getCellDiagonal", &cells).map_err(|e| e.to_string())?;
    let st = app.session.active().ok_or("no document open")?;
    let document = json!({"uid": st.uid, "epoch": st.identity_epoch});
    let contents = st.doc.clone();
    let mut fields = Map::new();
    for (k, is_stroke) in CELL_OPTION_KEYS {
        fields.insert(k.into(), if is_stroke { stroke[k].clone() } else { opts[k].clone() });
    }
    for (k, _) in CELL_FIELD_KEYS.into_iter().chain([COLUMN_WIDTH_KEY]) {
        fields.insert(k.into(), opts[k].clone());
    }
    for (i, (_, inset, graphic)) in CELL_INSET_SIDES.into_iter().enumerate() {
        fields.insert(inset.into(), opts["insets"][i].clone());
        fields.insert(graphic.into(), opts["graphicInsets"][i].clone());
    }
    let diagonal: Map<String, Value> = DIAGONAL_KEYS.iter().map(|k| ((*k).to_owned(), diagonal[*k].clone())).collect();
    fields.insert("diagonal".into(), Value::Object(diagonal));
    fields.insert("seed".into(), Value::Object(fields.clone()));
    if let Value::Object(given) = params {
        for (k, v) in given {
            if matches!(k.as_str(), "seed" | "document" | "cells" | "edges" | "_overset" | "_graphicCells" | "_cellCount" | "_startRow") {
                continue;
            }
            if k == "diagonal" {
                if let (Value::Object(d), Some(Value::Object(held))) = (v, fields.get_mut("diagonal")) {
                    held.extend(d.into_iter().filter(|(k, _)| DIAGONAL_KEYS.contains(&k.as_str())));
                }
                continue;
            }
            fields.insert(k, v);
        }
    }
    let tab = fields.get("tab").and_then(Value::as_str).filter(|t| CELL_OPTIONS_TABS.iter().any(|(id, _)| id == t)).unwrap_or("text").to_owned();
    fields.insert("tab".into(), json!(tab));
    fields.insert("edges".into(), edges);
    // "Make all settings the same" starts on for cells whose four insets are one value.
    let insets = opts["insets"].as_array().cloned().unwrap_or_default();
    let even = insets.first().is_some_and(|first| !first.is_null() && insets.iter().all(|side| side == first));
    fields.entry("insetLinked").or_insert(json!(even));
    fields.insert("_overset".into(), opts["overset"].clone());
    fields.insert("_graphicCells".into(), opts["graphicCells"].clone());
    let range = |k: &str| opts[k].as_array().and_then(|a| Some((a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize)));
    let count = match (range("rows"), range("cols"), opts["story"].as_u64(), opts["table"].as_u64()) {
        (Some((r0, r1)), Some((c0, c1)), Some(sid), Some(tid)) => st
            .doc
            .story(designcraft_doc::StoryId(sid))
            .and_then(|story| story.find_table(tid))
            .map_or(0, |t| t.selected_owners(designcraft_doc::CellRange { r0, c0, r1, c1 }).len()),
        _ => 0,
    };
    fields.insert("_cellCount".into(), json!(count));
    // A table nested in a cell takes no Start Row.
    let start_row = match (opts["story"].as_u64(), opts["table"].as_u64()) {
        (Some(sid), Some(tid)) => st.doc.story(designcraft_doc::StoryId(sid)).is_some_and(|story| story.takes_row_start(tid)),
        _ => false,
    };
    fields.insert("_startRow".into(), json!(start_row));
    fields.insert("document".into(), document);
    fields.insert("cells".into(), cells);
    let mut d = Dialog::new("cellOptions", Value::Object(fields));
    d.contents = Some(contents);
    d.unit = doc_unit(app);
    Ok(d)
}

/// Cell Options with a new edge choice: the stroke fields the user hasn't changed show the
/// chosen edges' values, and every stroke field's seed becomes those values, so OK applies
/// exactly the fields that differ from what the chosen edges show.
fn cell_options_edges_changed(app: &mut DesignApp, d: &mut Dialog, edges: &crate::panels::cell_stroke::Edges) {
    let param = crate::panels::cell_stroke::edges_param(edges);
    d.fields.insert("edges".into(), param.clone());
    let cur = match d.fields.get("cells") {
        Some(Value::Object(cells)) if edges.iter().any(|on| *on) => {
            let mut query = cells.clone();
            query.insert("edges".into(), param);
            app.session.execute("table.getCellStroke", &Value::Object(query)).unwrap_or(Value::Null)
        }
        _ => crate::panels::cell_stroke::current(app, edges),
    };
    let mut seed = d.fields.get("seed").and_then(Value::as_object).cloned().unwrap_or_default();
    for (k, stroke) in CELL_OPTION_KEYS {
        if !stroke {
            continue;
        }
        let v = cur.get(k).cloned().unwrap_or(Value::Null);
        // Null shows mixed values; the user can't type it.
        let field = d.fields.get(k).filter(|f| !f.is_null());
        if field.is_none_or(|f| same_cell_value(seed.get(k), k, f)) {
            d.fields.insert(k.into(), v.clone());
        }
        seed.insert(k.into(), v);
    }
    d.fields.insert("seed".into(), Value::Object(seed));
}

/// Whether the dialog field `k` holds the cells' value `seed`. The Type list picks a stroke type
/// by name (`"solid"`), and the cells' value is the type itself (`{"kind": "solid"}`).
fn same_cell_value(seed: Option<&Value>, k: &str, v: &Value) -> bool {
    seed == Some(v) || (k == "type" && v.as_str().is_some_and(|name| seed == Some(&json!({"kind": name}))))
}

/// The `table.setCell` parameters of the Cell Options fields that differ from the cells' values (`seed`): every tab's,
/// without the target cells.
fn cell_options_params(d: &Dialog) -> Map<String, Value> {
    let empty = Map::new();
    let seed = d.fields.get("seed").and_then(Value::as_object).unwrap_or(&empty);
    let changed = |fields: &Map<String, Value>, seed: &Map<String, Value>, k: &str| {
        fields.get(k).filter(|v| !v.is_null() && !same_cell_value(seed.get(k), k, v)).cloned()
    };
    let mut params = Map::new();
    let mut stroke = Map::new();
    for (k, is_stroke) in CELL_OPTION_KEYS {
        let Some(v) = changed(&d.fields, seed, k) else { continue };
        match (is_stroke, k) {
            (true, _) => {
                stroke.insert(k.into(), v);
            }
            (false, "fillTint") => {
                params.insert("tint".into(), v);
            }
            _ => {
                params.insert(k.into(), v);
            }
        }
    }
    if !stroke.is_empty() {
        stroke.insert("edges".into(), d.fields.get("edges").cloned().unwrap_or(json!("all")));
        params.insert("stroke".into(), Value::Object(stroke));
    }
    for (k, to) in CELL_FIELD_KEYS.into_iter().chain([COLUMN_WIDTH_KEY]) {
        let Some(v) = changed(&d.fields, seed, k) else { continue };
        match to.split_once('.') {
            Some((group, key)) => {
                if let Value::Object(g) = params.entry(group).or_insert_with(|| json!({})) {
                    g.insert(key.into(), v);
                }
            }
            None => {
                params.insert(to.into(), v);
            }
        }
    }
    // Only the sides that changed, so one side applies to cells whose other sides differ.
    for (param, graphic) in [("insets", false), ("graphicInsets", true)] {
        let sides: Map<String, Value> = CELL_INSET_SIDES
            .iter()
            .filter_map(|side| {
                let key = if graphic { side.2 } else { side.1 };
                changed(&d.fields, seed, key).map(|v| (side.0.to_owned(), v))
            })
            .collect();
        if !sides.is_empty() {
            params.insert(param.into(), Value::Object(sides));
        }
    }
    let fields = d.fields.get("diagonal").and_then(Value::as_object).unwrap_or(&empty);
    let seed = seed.get("diagonal").and_then(Value::as_object).unwrap_or(&empty);
    let diagonal: Map<String, Value> = DIAGONAL_KEYS.iter().filter_map(|k| changed(fields, seed, k).map(|v| ((*k).to_owned(), v))).collect();
    if !diagonal.is_empty() {
        params.insert("diagonal".into(), Value::Object(diagonal));
    }
    params
}

/// Whether the target table of the open Cell Options is the table it was when the dialog opened, in the active
/// document, so its saved range still names the same cells after an edit elsewhere (a stroke style deleted while the
/// dialog was open). Cells have no identity of their own: rows sorted, or a row inserted above and another deleted,
/// keep the grid and can keep the target cells' text while other cells move into the range, so any edit to the table
/// refuses.
fn same_cell_grid(app: &DesignApp, d: &Dialog) -> bool {
    let cells = d.fields.get("cells");
    let id = |k: &str| cells.and_then(|c| c.get(k)).and_then(Value::as_u64);
    let (Some(story), Some(table), Some(before)) = (id("story"), id("table"), d.contents.as_ref()) else {
        return false;
    };
    fn table_of(doc: &designcraft_doc::Document, story: u64, table: u64) -> Option<&designcraft_doc::Table> {
        doc.story(designcraft_doc::StoryId(story)).and_then(|s| s.find_table(table))
    }
    let now = app.session.active().and_then(|st| table_of(&st.doc, story, table));
    now.is_some() && now == table_of(before, story, table)
}

/// Whether a refused Cell Options stays open to be corrected: its document is open and its cells are still there.
fn cell_options_correctable(app: &DesignApp, d: &Dialog) -> bool {
    match dialog_document(app, d) {
        DialogDocument::Ready | DialogDocument::Inactive => true,
        DialogDocument::Changed => same_cell_grid(app, d),
        DialogDocument::Gone => false,
    }
}

/// Apply the Cell Options fields that differ from the cells' values, as one `table.setCell` on the cells the dialog
/// opened for, in the document it opened in; the change is announced.
fn confirm_cell_options(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    match dialog_document(app, d) {
        DialogDocument::Ready => {}
        DialogDocument::Changed if same_cell_grid(app, d) => {}
        DialogDocument::Inactive => return Err("Cell Options: the document the dialog opened in is not the active document".into()),
        DialogDocument::Changed => return Err("Cell Options: the document changed while the dialog was open".into()),
        DialogDocument::Gone => return Err("Cell Options: the document the dialog opened in was closed or reverted".into()),
    }
    let Some(Value::Object(cells)) = d.fields.get("cells") else {
        return Err("Cell Options: the dialog has no target cells".into());
    };
    let edits = cell_options_params(d);
    if edits.is_empty() {
        return Ok(Value::Null);
    }
    let mut params = cells.clone();
    params.extend(edits);
    let before = app.session.active().map(|st| st.doc.clone());
    let r = app.run("table.setCell", Value::Object(params))?;
    // The cells may already have every value: then the document is the one it was and there is nothing to announce.
    if before.zip(app.session.active()).is_some_and(|(b, st)| std::sync::Arc::ptr_eq(&b, &st.doc)) {
        return Ok(r);
    }
    let lang = app.ui.language.clone();
    let n = d.fields.get("_cellCount").and_then(Value::as_u64).unwrap_or(0);
    let changed = crate::i18n::tr(&lang, "{n} cells changed").replace("{n}", &n.to_string());
    app.status(format!("{}: {changed}", crate::i18n::tr(&lang, "Cell Options")));
    Ok(r)
}

/// The line buttons of Cell Options › Diagonal Lines: the `diagonal.lines` name and its label.
const DIAGONAL_LINES: [(&str, &str); 4] = [
    ("none", "No Diagonal Lines"),
    ("topLeft", "Diagonal Line from Top Left to Bottom Right"),
    ("topRight", "Diagonal Line from Top Right to Bottom Left"),
    ("crossed", "Crossed Diagonal Lines"),
];

/// Cell Options › Diagonal Lines keys (`table.getCellDiagonal` names), held in the dialog's `diagonal` field.
pub(super) const DIAGONAL_KEYS: [&str; 10] =
    ["lines", "weight", "type", "color", "tint", "gapColor", "gapTint", "overprint", "gapOverprint", "inFront"];

/// Table › Cell Options › Diagonal Lines….
pub fn open_diagonal_lines(app: &mut DesignApp) -> Result<Value, String> {
    open_cell_options_at(app, "diagonalLines")
}

/// `ui.dialog.open` with id `diagonalLines`: Cell Options at Diagonal Lines, with the `DIAGONAL_KEYS` values in
/// `params` entered in place of the cells' values.
pub fn diagonal_lines_dialog(app: &mut DesignApp, params: Value) -> Result<Dialog, String> {
    let diagonal: Map<String, Value> = DIAGONAL_KEYS.iter().filter_map(|k| params.get(*k).map(|v| ((*k).to_owned(), v.clone()))).collect();
    cell_options_dialog(app, json!({"tab": "diagonalLines", "diagonal": diagonal}))
}

/// Where the document a dialog that targets cells or a table opened in is now (Cell Options,
/// Table Options): the dialog keeps `fields["document"]` (uid and identity epoch) and its
/// `contents`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DialogDocument {
    /// Active and unchanged since the dialog opened.
    Ready,
    /// Open, but another document is active.
    Inactive,
    /// Active, but edited since the dialog opened: the saved cell range or table may name others.
    Changed,
    /// Closed or reverted.
    Gone,
}

/// An edit gives the document new contents, and a selection change keeps them. The dialog holds
/// the contents it opened with, so no new contents can take their address while it is open.
pub(super) fn dialog_document(app: &DesignApp, d: &Dialog) -> DialogDocument {
    let saved = d.fields.get("document");
    let get = |k: &str| saved.and_then(|s| s.get(k)).and_then(Value::as_u64);
    let (Some(uid), Some(epoch), Some(contents)) = (get("uid"), get("epoch"), d.contents.as_ref()) else {
        return DialogDocument::Gone;
    };
    let Some(i) = app.session.documents().iter().position(|st| st.uid == uid && st.identity_epoch == epoch) else {
        return DialogDocument::Gone;
    };
    if app.session.active_index() != Some(i) {
        DialogDocument::Inactive
    } else if !std::sync::Arc::ptr_eq(&app.session.documents()[i].doc, contents) {
        DialogDocument::Changed
    } else {
        DialogDocument::Ready
    }
}

/// Delete absolute pages `pages` as the Pages panel and Layout › Pages › Delete Page do: when
/// they hold objects, InDesign's warning asks first, unless it was told not to.
pub fn delete_pages(app: &mut DesignApp, pages: Vec<usize>) -> Result<Value, String> {
    let has_items = app.session.active().is_some_and(|st| pages.iter().any(|&abs| st.doc.page_has_items(abs)));
    if has_items && !app.ui.skip_delete_pages_warning {
        app.ui.dialog = Some(Dialog::new("deletePages", json!({"pages": pages})));
        return Ok(Value::Null);
    }
    app.run("layout.pages.delete", json!({"pages": pages}))
}

/// Close the open dialog without applying it (Cancel, Esc, the control channel): a previewing
/// dialog puts the document back as it was, and Preferences puts back the interface language it
/// opened with, since choosing one previews it at once.
pub fn cancel(app: &mut DesignApp) {
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange") {
        app.session.reset_find_scope();
    }
    let mut d = app.ui.dialog.take();
    if d.as_ref().is_some_and(|d| d.id == find_missing::DIALOG_ID) {
        app.find_missing = None;
    }
    if d.as_ref().is_some_and(|d| d.id == crate::shortcuts_dialog::DIALOG_ID) {
        let _ = crate::shortcuts_dialog::close(app, false);
    }
    if let Some(d) = d.as_ref().filter(|d| d.id == crate::presets_dialog::ID) {
        crate::presets_dialog::closed(app, d);
    }
    crate::new_document::end_preview(app);
    if let Some(d) = d.as_mut()
        && d.fields.contains_key(PREVIEWED)
    {
        // A previewing dialog names the document its preview is in.
        end_dialog_preview(app, d);
    }
    app.cancel_pdf_import();
    // The open's profile alert keeps its defaults; what the open queued behind it shows now.
    if let Some(d) = d.as_ref().filter(|d| d.id == "profileAlert") {
        app.asked_paste = None;
        colormgmt_forms::show_after_profile_alert(app, d);
    }
    if d.as_ref().is_some_and(|d| d.id == "idmlLoss")
        && let Err(e) = crate::menus::answer_idml_loss(app, crate::menus::LossyAnswer::Cancel)
    {
        app.status(e);
    }
    if let Some(d) = d
        && d.id == "preferences"
    {
        if let Some(lang) = d.fields.get("openedLanguage").and_then(Value::as_str)
            && lang != app.ui.language
        {
            let _ = app.run("app.language", json!({"lang": lang}));
        }
        // The theme shown while choosing goes back too.
        app.appearance.drop_draft();
    }
}

/// Find/Change's search mode, its `mode` field: `text` (the default), `grep`, `glyph` or `object`.
pub(crate) fn find_mode(d: &Dialog) -> &'static str {
    match d.fields.get("mode").and_then(Value::as_str) {
        Some("grep") => "grep",
        Some("glyph") => "glyph",
        Some("object") => "object",
        _ => "text",
    }
}

/// Find/Change's Case Sensitive: until it is chosen, on for GREP and off for text.
fn find_case_sensitive(d: &Dialog) -> bool {
    d.fields.get("caseSensitive").and_then(Value::as_bool).unwrap_or_else(|| find_mode(d) == "grep")
}

/// The find.find, find.next and find.change request of Find/Change's Text, GREP or Glyph page (Object sends its own).
fn find_change_params(d: &Dialog) -> Value {
    if find_mode(d) == "glyph" {
        // The engine reads the glyphs alone; what Find what, Change to and the formats hold stays for the other pages.
        let mut p = json!({
            "scope": d.s("scope"),
            "glyph": find_glyph::request(d.fields.get(find_glyph::FIND)),
            "changeGlyph": find_glyph::request(d.fields.get(find_glyph::CHANGE)),
        });
        if let Some(story) = d.fields.get("story") {
            p["story"] = story.clone();
        }
        return p;
    }
    let mut p = json!({
        "find": d.s("find"), "change": d.s("change"), "grep": find_mode(d) == "grep",
        "caseSensitive": find_case_sensitive(d), "wholeWord": d.b("wholeWord"), "scope": d.s("scope"),
    });
    if let Some(story) = d.fields.get("story") {
        p["story"] = story.clone();
    }
    // Find Format: only text with it is found (with nothing in Find what, all text with it).
    if let Some(f) = d.fields.get(FIND_FORMAT).and_then(Value::as_object).filter(|f| !f.is_empty()) {
        p["findFormat"] = Value::Object(f.clone());
    }
    // Change Format: find.change applies it to the changed text (the other commands ignore it).
    if let Some(f) = d.fields.get(CHANGE_FORMAT) {
        for key in ["charStyle", "paraStyle"] {
            if let Some(v) = f.get(key).filter(|v| v.is_string()) {
                p[key] = v.clone();
            }
        }
        if let Some(chars) = f.get("chars").filter(|c| c.as_object().is_some_and(|o| !o.is_empty())) {
            p["attrs"] = chars.clone();
        }
    }
    p
}

/// Find/Change's Find Format and Change Format ({charStyle?, paraStyle?, chars?}), as their
/// settings set them; absent when there is none.
const FIND_FORMAT: &str = "findFormat";
const CHANGE_FORMAT: &str = "changeFormat";
/// The fields of Find or Change Format Settings while it is open (`for`: find|change, its
/// section, `charStyle`, `paraStyle` and `c.<attr>`), until OK makes them the format.
const FORMAT_EDIT: &str = "formatEdit";

/// Whether the dialog has a Find (`FIND_FORMAT`) or Change Format.
fn format_set(d: &Dialog, key: &str) -> bool {
    d.fields.get(key).and_then(Value::as_object).is_some_and(|f| !f.is_empty())
}

/// The sections of Find and Change Format Settings: Style Options, then those of Character Style
/// Options.
const FORMAT_SECTIONS: &[(&str, &str)] = &[
    ("style", "Style Options"),
    ("chars", "Basic Character Formats"),
    ("advanced", "Advanced Character Formats"),
    ("color", "Character Color"),
    ("openType", "OpenType Features"),
    ("underline", "Underline Options"),
    ("strikethrough", "Strikethrough Options"),
];

/// What a Find or Change Format box shows: "Character Style: eggs + …".
fn format_summary(lang: &str, format: Option<&Value>) -> String {
    let Some(f) = format else { return String::new() };
    let mut parts = Vec::new();
    for (key, label) in [("charStyle", "Character Style:"), ("paraStyle", "Paragraph Style:")] {
        if let Some(name) = f.get(key).and_then(Value::as_str) {
            parts.push(format!("{} {}", crate::i18n::tr(lang, label), crate::i18n::style_name(lang, name)));
        }
    }
    parts.extend(
        f.get("chars").and_then(Value::as_object).into_iter().flatten().map(|(k, v)| format!("{}: {}", setting_label(lang, k), setting_text(v))),
    );
    parts.join(" + ")
}

/// Apply the open dialog.
pub fn confirm(app: &mut DesignApp) -> Result<Value, String> {
    let Some(mut d) = app.ui.dialog.take() else { return Err("no dialog open".into()) };
    if d.id == crate::shortcuts_dialog::DIALOG_ID {
        return crate::shortcuts_dialog::close(app, true).map(|()| Value::Null);
    }
    if d.id == find_missing::DIALOG_ID {
        find_missing::close(app);
        return Ok(Value::Null);
    }
    if matches!(
        d.id.as_str(),
        "createGuides"
            | "marginsAndColumns"
            | "textFrameOptions"
            | "hyphenation"
            | "paragraphStyleOptions"
            | "characterStyleOptions"
            | CORNER_OPTIONS
            | STEP_AND_REPEAT
            | crate::effects_dialog::ID
    ) {
        d = refuse_ok_during_interaction(app, d)?;
    }
    if matches!(d.id.as_str(), "paragraphStyleOptions" | "characterStyleOptions" | "anchoredOptions") && d.fields.contains_key(PREVIEWED) {
        // Restore the original before the ordinary command commits one undoable edit. The dialog
        // keeps the document the preview was shown in, so a refused value does not move it.
        take_off_dialog_preview(app, &mut d);
    }
    if d.id != "pdfImport" || !d.b("async") {
        app.cancel_pdf_import();
    }
    confirm_part1(app, d)
}

/// Whether Insert Pages goes to the start or the end of the document (`place`: `start` or `end`) and the spread there
/// doesn't shuffle: that spread takes pages put next to one of its own, but these get spreads of their own.
fn at_a_kept_end(app: &DesignApp, place: &str) -> bool {
    let Some(st) = app.session.active() else { return false };
    let spread = match place {
        "start" => st.doc.spreads.first(),
        "end" => st.doc.spreads.last(),
        _ => None,
    };
    spread.is_some_and(|sp| !sp.allow_shuffle)
}

/// One slice of the dialogs' Apply; later slices take the ids this one doesn't.
fn confirm_part1(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        "colorTheme" => {
            let result = app.run("swatch.addColorTheme", json!({"name": d.s("name"), "colors": d.fields.get("colors")}));
            if let Err(error) = &result {
                let mut d = d;
                d.fields.insert("status".into(), json!(error));
                app.ui.dialog = Some(d);
            }
            result
        }
        "createGuides" | "marginsAndColumns" => {
            // The preview goes from its document; the change is made once, as one undo step. The
            // dialog keeps that document, so a refused value does not move the preview elsewhere.
            let mut d = d;
            if d.fields.contains_key(PREVIEWED) {
                take_off_dialog_preview(app, &mut d);
            }
            let cmd = if d.id == "createGuides" { "layout.createGuides" } else { "layout.marginsAndColumns" };
            let r = layout_dialog_params(&d).and_then(|p| app.run(cmd, p));
            if let Err(e) = &r {
                // A value that does not parse, or a refused one, keeps the dialog open to be fixed.
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        "newDocument" => crate::new_document::create(app, d),
        "frameSize" => {
            let x = d.fields.get("x").and_then(Value::as_f64).unwrap_or(0.0);
            let y = d.fields.get("y").and_then(Value::as_f64).unwrap_or(0.0);
            // In the units the dialog showed, not ones changed while it was open.
            let (w, h) = (d.m("width"), d.m_in("height", d.vertical_unit.unwrap_or(d.unit)));
            let size = w.filter(|v| v.is_finite()).zip(h.filter(|v| v.is_finite()));
            let Some((w, h)) = size else {
                // A size that does not read as a measure keeps the dialog open to be fixed: a click never makes a
                // default rectangle for text nobody meant (framework `crates/ui-panels/src/dialog/modal.rs`, where
                // OK waits on a draft that does not parse).
                let message = crate::i18n::tr(&app.ui.language, "Enter a valid width and height, e.g. 72 or 2 in.");
                let mut held = d;
                held.fields.insert("status".into(), json!(message));
                held.announce_status = true;
                app.ui.dialog = Some(held);
                return Err(message.to_string());
            };
            app.run(
                "frame.create",
                json!({"spread": d.fields.get("spread").cloned().unwrap_or(json!(0)), "shape": d.s("shape"), "content": d.s("content"), "rect": [x, y, x + w, y + h]}),
            )
        }
        "ruby" => app.run("type.ruby", style_cjk::ruby_params(&d)),
        "goToRow" => crate::canvas::hidden::action(app, "", |app| {
            // The story and table belong to the document the dialog was opened for: that document
            // becomes active first, and when it has closed, nothing is selected.
            let uid = d.fields.get("uid").and_then(Value::as_u64);
            if uid.is_some() && uid != app.session.active().map(|doc| doc.uid) {
                let Some(i) = app.session.documents().iter().position(|doc| Some(doc.uid) == uid) else { return Ok(Value::Null) };
                app.run("file.activate", json!({"index": i}))?;
            }
            // Anything but a whole number goes as typed, and the command's message names the fault.
            let typed = d.s("row").trim().to_string();
            let row = typed.parse::<u64>().map_or_else(|_| json!(typed), |n| json!(n));
            let p = json!({"story": d.fields.get("story"), "table": d.fields.get("table"), "section": d.s("section"), "row": row});
            let r = app.run("table.goToRow", p);
            match &r {
                Ok(v) => {
                    // The view scrolls the row to its middle, at the same zoom, on the row's page or another.
                    let spread = serde_json::from_value::<designcraft_doc::SpreadRef>(v["spread"].clone()).ok();
                    let bounds = v["rowBounds"].as_array().and_then(|a| {
                        let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                        (n.len() == 4).then(|| designcraft_geom::Rect::new(n[0], n[1], n[2], n[3]))
                    });
                    if let (Some(spread), Some(b)) = (spread, bounds) {
                        crate::canvas::go_to_spread_rect(app, spread, b);
                    }
                }
                Err(e) => {
                    let mut d = d.clone();
                    d.fields.insert("status".into(), json!(e));
                    app.ui.dialog = Some(d);
                }
            }
            r
        }),
        "insertPages" => {
            let n = app.session.active().map_or(1, |st| st.doc.page_count());
            // The page the menu shows: a page past the end is the last.
            let page = (d.n("page").unwrap_or(0.0).max(0.0) as usize).min(n.saturating_sub(1));
            let mut p = json!({"count": d.n("count").unwrap_or(1.0).clamp(1.0, 9999.0) as u64});
            match d.s("insert").as_str() {
                "before" => p["before"] = json!(page),
                "start" => p["before"] = json!(0),
                "end" => p["after"] = json!(n.saturating_sub(1)),
                _ => p["after"] = json!(page),
            }
            if at_a_kept_end(app, &d.s("insert")) {
                p["join"] = json!(false);
            }
            // A parent's id, or [None].
            p["parent"] = d.s("parent").parse::<u64>().map_or(Value::Null, |id| json!(id));
            app.run("layout.pages.insert", p)
        }
        "goToPage" => {
            // A page name ("iv", "A-3"), a number, "+n" for an absolute position, or a parent.
            let typed = match d.fields.get("page") {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => "1".into(),
            };
            let r = crate::canvas::go_to_destination(app, &typed);
            // A name that is neither keeps the dialog open to be corrected.
            if let Err(e) = &r {
                app.status_announced(e.clone());
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        "convertTextToTable" | "convertTableToText" => {
            let r = if d.id == "convertTextToTable" {
                let same = same_separators(&d);
                let style = table_style_value(&d);
                app.run(
                    "table.convertFromText",
                    json!({"columnSeparator": d.s("columnSeparator"), "rowSeparator": d.s("rowSeparator"),
                        "columns": if same { whole_number(d.fields.get("columns")) } else { Value::Null }, "tableStyle": style}),
                )
            } else {
                app.run("table.convertToText", json!({"columnSeparator": d.s("columnSeparator"), "rowSeparator": d.s("rowSeparator")}))
            };
            // On an error (an emptied separator field) the dialog stays open to be corrected.
            if let Err(e) = &r {
                app.status(e.clone());
                app.ui.dialog = Some(d);
            }
            r
        }
        "insertTable" => table_forms::confirm_insert_table(app, d),
        "anchoredOptions" => confirm_anchored_options(app, d),
        "numberingSection" => {
            // On an error the dialog stays open to be corrected.
            let r = crate::section_options::confirm(app, &d);
            if let Err(e) = &r {
                app.status(e.clone());
                app.ui.dialog = Some(d);
            }
            r
        }
        table_forms::INSERT_ROWS_ID | table_forms::INSERT_COLUMNS_ID => table_forms::confirm_insert_tracks(app, d),
        table_sort_form::ID => table_sort_form::confirm(app, d),
        table_forms::TABLE_OPTIONS_ID => {
            // On an error the dialog stays open to be corrected, unless the document it opened in was closed, reverted
            // or edited.
            let r = table_forms::confirm_table_options(app, &d);
            if let Err(e) = &r {
                app.status(e.clone());
                if matches!(dialog_document(app, &d), DialogDocument::Ready | DialogDocument::Inactive) {
                    let mut d = d;
                    d.fields.insert("status".into(), json!(e));
                    d.announce_status = true;
                    app.ui.dialog = Some(d);
                }
            }
            r
        }
        "cellOptions" => {
            // On an error the dialog stays open to be corrected, unless the document it opened
            // in was closed or reverted, or its target table changed shape.
            let r = confirm_cell_options(app, &d);
            if let Err(e) = &r {
                app.status(e.clone());
                if cell_options_correctable(app, &d) {
                    app.ui.dialog = Some(d);
                }
            }
            r
        }
        "textFrameOptions" => {
            // On an error the dialog stays open to be corrected.
            let mut d = d;
            let r = confirm_text_frame_options(app, &mut d);
            if let Err(e) = &r {
                app.status(e.clone());
                app.ui.dialog = Some(d);
            }
            r
        }
        "documentSetup" => {
            // On an error the dialog stays open to be corrected.
            let r = confirm_document_setup(app, &d);
            if let Err(e) = &r {
                app.status(e.clone());
                let mut d = d;
                // The Adjust Layout button asked for this attempt only: OK on the corrected dialog doesn't.
                d.fields.remove("adjustLayout");
                app.ui.dialog = Some(d);
            }
            r
        }
        "adjustLayout" => {
            // On an error the dialog stays open to be corrected.
            let mut d = d;
            let r = confirm_adjust_layout(app, &d);
            if let Err(e) = &r {
                app.status(e.clone());
                // The dialog's error line is not where focus is: say it aloud.
                if let Some(ctx) = &app.egui_ctx {
                    use craft_ui::runtime::access::{Politeness, announce};
                    announce(ctx, e.clone(), Politeness::Assertive);
                }
                d.fields.insert("error".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        "fileInfo" => {
            let r = confirm_file_info(app, &d);
            if let Err(e) = &r {
                app.status(e.clone());
                app.ui.dialog = Some(d);
            }
            r
        }
        "paragraphStyleOptions" => {
            let mut d = d;
            let r = confirm_paragraph_style_options(app, &mut d);
            if let Err(e) = &r {
                // Keep the dialog open with the reason, on the section it concerns.
                if e.contains("bad GREP") {
                    d.fields.insert("section".into(), json!("grep"));
                }
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        _ => confirm_part2(app, d),
    }
}

/// One slice of the dialogs' Apply; later slices take the ids this one doesn't.
fn confirm_part2(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        id if framework::style_forms::IDS.contains(&id) => framework::style_forms::confirm(app, d),
        id if table_style_forms::IDS.contains(&id) => table_style_forms::confirm(app, d),
        "paragraphLocal" => {
            let attrs: Map<String, Value> = d.fields.iter().filter_map(|(k, v)| k.strip_prefix("p.").map(|a| (a.to_string(), v.clone()))).collect();
            if attrs.is_empty() {
                return Ok(Value::Null);
            }
            app.run("type.para", json!({"attrs": attrs}))
        }
        "hyphenation" => {
            // The preview goes from its document; the edits are made once, as one undo step. The
            // dialog keeps that document, so a refused value does not move the preview elsewhere.
            let mut d = d;
            if d.fields.contains_key(PREVIEWED) {
                take_off_dialog_preview(app, &mut d);
            }
            let attrs = hyphenation_edits(&d);
            if attrs.is_empty() {
                return Ok(Value::Null);
            }
            app.run("type.para", json!({"attrs": attrs})).inspect_err(|e| {
                // The dialog stays open, with the reason, to be corrected.
                app.status(e.clone());
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            })
        }
        "justification" => {
            let current = d.fields.get("current").cloned().unwrap_or_default();
            if let Err(e) = check_justification(&d, "", &current) {
                // The dialog stays open to be corrected.
                app.status(e.clone());
                let mut d = d;
                d.fields.insert("justifyError".into(), json!(e));
                app.ui.dialog = Some(d);
                return Err(e);
            }
            let attrs: Map<String, Value> = JUSTIFY_ATTRS.iter().filter_map(|k| d.fields.get(*k).map(|v| (k.to_string(), v.clone()))).collect();
            if attrs.is_empty() {
                return Ok(Value::Null);
            }
            app.run("type.para", json!({"attrs": attrs}))
        }
        "paragraphRules" => {
            let attrs = rule_edits(&d, "");
            if attrs.is_empty() {
                return Ok(Value::Null);
            }
            app.run("type.para", json!({"attrs": attrs}))
        }
        "characterStyleOptions" => {
            let name = d.s("name");
            let mut chars = Map::new();
            for (k, v) in &d.fields {
                if let Some(a) = k.strip_prefix("c.") {
                    chars.insert(a.into(), v.clone());
                }
            }
            let rename = d.s("rename").trim().to_string();
            let based = d.fields.get("basedOn").and_then(Value::as_str).map(str::to_string);
            let shortcut = d.fields.get("shortcut").filter(|v| v.is_string()).cloned();
            let r = if d.b("new") {
                // A new style sets only what was filled in.
                chars.retain(|_, v| !v.is_null());
                let mut params = json!({"name": if rename.is_empty() { "Character Style 1" } else { rename.as_str() }, "chars": chars});
                if let Some(b) = based.filter(|b| b != designcraft_doc::NO_CHAR_STYLE) {
                    params["basedOn"] = json!(b);
                }
                if let Some(sc) = shortcut {
                    params["shortcut"] = sc;
                }
                // Apply Style to Selection.
                app.run("style.character.create", params).and_then(|r| {
                    if d.b("apply") && app.session.active().is_some_and(|st| st.selection.text.is_some()) {
                        app.run("style.character.apply", json!({"name": r["name"]}))?;
                    }
                    Ok(r)
                })
            } else {
                let mut params = json!({"name": name, "chars": chars});
                if let Some(b) = based {
                    params["basedOn"] = if b == designcraft_doc::NO_CHAR_STYLE { Value::Null } else { json!(b) };
                }
                let renaming = !rename.is_empty() && rename != name;
                if renaming {
                    params["rename"] = json!(rename);
                }
                if let Some(sc) = shortcut {
                    params["shortcut"] = sc;
                }
                let r = app.run("style.character.edit", params);
                if renaming && r.is_ok() {
                    crate::list_select::style_renamed(app, "character", &name, &rename);
                }
                r
            };
            if let Err(e) = &r {
                // Keep the dialog open with the reason (a taken name, a based-on loop).
                let mut d = d.clone();
                d.fields.insert("status".into(), json!(e));
                d.fields.insert("section".into(), json!("general"));
                app.ui.dialog = Some(d);
            }
            r
        }
        "swatchOptions" | "colorGroupOptions" | "layerSettings" => {
            let r = match d.id.as_str() {
                "swatchOptions" => options::confirm_swatch_options(app, &d),
                "colorGroupOptions" => options::confirm_color_group_options(app, &d),
                _ => options::confirm_layer_options(app, &d),
            };
            if let Err(e) = &r {
                // Keep the dialog open with the reason (a taken or empty name).
                let mut d = d.clone();
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        _ => confirm_part3(app, d),
    }
}

/// The PDF Import Options dialog's OK: place the chosen page, or replace the page of the placements it was opened for.
fn confirm_pdf_import_options(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let crop = d.s("crop");
    // One page number, 1 or more; a blank field is page 1. A range or list ("4-5", "2,5"), a
    // fraction or a negative is refused rather than placing some other page.
    let raw = if d.fields.get("page").is_none_or(Value::is_null) { String::new() } else { d.s("page") };
    let page = match raw.trim() {
        "" => 1,
        t => match t.parse::<u64>() {
            Ok(n) if n >= 1 => n,
            _ => {
                let e = if d.b("artboards") {
                    "Enter a single artboard number; one artboard is placed at a time"
                } else {
                    "Enter a single page number; one page is placed at a time"
                }
                .to_string();
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
                return Err(e);
            }
        },
    };
    if d.b("replace") {
        // The placements and document the dialog was opened for, not whatever is selected or active now.
        let mut params = json!({"page": page, "crop": if crop.is_empty() { Value::Null } else { json!(crop) }});
        if let Some(ids) = d.fields.get("ids").filter(|v| v.is_array()) {
            params["ids"] = ids.clone();
        }
        let target = d.fields.get("target").and_then(Value::as_u64);
        let index = target.map(|uid| app.session.documents().iter().position(|doc| doc.uid == uid));
        let r = match index {
            Some(None) => Err("The document this dialog was opened for has closed".to_string()),
            Some(Some(index)) => {
                // Undo puts back the document's id counter, so a frame made after it can take a stored id.
                // Checked before activating, which would empty another document's place cursor.
                let revision = d.fields.get("revision").and_then(Value::as_u64);
                if revision.is_some() && revision != app.session.documents().get(index).map(|doc| doc.revision) {
                    Err("The document changed while the dialog was open".to_string())
                } else {
                    app.run("file.activate", json!({"index": index})).and_then(|_| app.run("object.pdfPage", params))
                }
            }
            None => app.run("object.pdfPage", params),
        };
        return match r {
            Ok(v) => Ok(v),
            Err(e) => {
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
                Err(e)
            }
        };
    }
    if d.b("async") {
        return app.confirm_pdf_import(page, if crop.is_empty() { "crop".into() } else { crop }, d.b("append"));
    }
    if let Some(target) = d.fields.get("target").and_then(Value::as_u64) {
        app.activate_import_target(&crate::ImportRequest { purpose: "place".into(), target: Some(target), ..Default::default() })?;
    }
    let placed = app.place_file(
        json!({"path": d.s("path"), "pdfPage": page, "pdfCrop": if crop.is_empty() { "crop".to_string() } else { crop }, "append": d.b("append")}),
    )?;
    // The files chosen after this PDF, which waited for its options.
    let rest: Vec<String> = d
        .fields
        .get(PDF_IMPORT_REST)
        .and_then(Value::as_array)
        .map(|paths| paths.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    app.place_paths(rest)?;
    Ok(placed)
}

/// One slice of the dialogs' Apply; later slices take the ids this one doesn't.
fn confirm_part3(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        // Nothing edited: OK leaves the fill or stroke as it was (its swatch and tint).
        "colorPicker" if !d.b("edited") => Ok(Value::Null),
        "colorPicker" => {
            let color = if d.s("model") == "cmyk" {
                let [c, m, y, k] = nums::<4>(&d, "cmyk").ok_or("no colour")?.map(|v| v / 100.0);
                json!({"model": "cmyk", "c": c, "m": m, "y": y, "k": k})
            } else {
                let [r, g, b] = nums::<3>(&d, "rgb").ok_or("no colour")?.map(|v| v / 255.0);
                json!({"model": "rgb", "r": r, "g": g, "b": b})
            };
            let mut params = json!({"color": color, "target": d.s("target"), "text": d.b("text")});
            // Opened with cells selected in container mode: the colour goes to those cells.
            if d.b("cells") {
                params["cells"] = json!(true);
                params["edges"] = d.fields.get("edges").cloned().unwrap_or(Value::Null);
            }
            app.run("object.color", params)
        }
        "layerOptions" => {
            let hidden: Vec<Value> = d
                .fields
                .get("layers")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter(|l| l["visible"] == false).map(|l| l["name"].clone()).collect())
                .unwrap_or_default();
            // A dialog opened without the menu's fields has no `useDefaults` at all: confirming it
            // with no layer unticked resets file defaults, as it did before all-on existed, rather
            // than making every layer explicitly visible. Only an explicit `false` means all-on.
            let use_defaults = d.fields.get("useDefaults").and_then(Value::as_bool).unwrap_or(hidden.is_empty());
            let hidden = if use_defaults { Vec::new() } else { hidden };
            app.run("object.layerOptions", json!({"hidden": hidden, "useDefaults": use_defaults}))
        }
        "colorSettings" => {
            let mut params = json!({"rgb": d.s("rgb"), "cmyk": d.s("cmyk"), "intent": d.s("intent"), "bpc": d.b("bpc")});
            for key in ["enabled", "rgbPolicy", "cmykPolicy", "askOpenMismatch", "askPasteMismatch", "askOpenMissing"] {
                if let Some(v) = d.fields.get(key) {
                    params[key] = v.clone();
                }
            }
            let r = app.run("color.settings", params)?;
            app.ui.color_settings = Some(designcraft_color::cms::working());
            app.canvas.shown = None;
            Ok(r)
        }
        "assignProfiles" => colormgmt_forms::confirm_assign_profiles(app, d),
        "imageColorSettings" => colormgmt_forms::confirm_image_color_settings(app, d),
        "profileAlert" => colormgmt_forms::confirm_profile_alert(app, d),
        "contactSheet" => {
            let result = (|| {
                // A bare number means the ruler unit, as typed or as a JSON number (`Dialog::m`
                // takes the latter as points).
                let measure = |k: &str| parse_measure(&d.s(k), d.unit).ok();
                let params = json!({
                    "columns": d.s("columns").trim().parse::<u64>().map_err(|_| "Columns must be a whole number")?,
                    "rows": d.s("rows").trim().parse::<u64>().map_err(|_| "Rows must be a whole number")?,
                    "gutter": measure("gutter").ok_or("Enter a valid gutter")?,
                    "margin": measure("margin").ok_or("Enter a valid margin")?,
                });
                app.run("place.contactSheet", params)
            })();
            // A mistake keeps the dialog, with what was typed and why it can't be placed.
            if let Err(error) = &result {
                let mut d = d;
                d.fields.insert("status".into(), json!(error));
                app.ui.dialog = Some(d);
            }
            result
        }
        "pdfImport" => confirm_pdf_import_options(app, d),
        "print" => {
            if let Some(e) = print_marks_error(&d).or_else(|| print_copies_error(&d)) {
                // Keep the dialog open, saying why, rather than print with a default weight, offset or copy count.
                let mut d = d.clone();
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
                return Err(e);
            }
            let mut params = print_params(&d);
            params["pageNumbering"] = page_numbering_param(app);
            if d.s("range") == "layouts" {
                let chosen = d.fields.get("layouts").cloned().unwrap_or_else(|| json!([]));
                if chosen.as_array().is_some_and(Vec::is_empty) {
                    // Keep the dialog open, saying why.
                    let e = "Choose at least one layout.".to_string();
                    let mut d = d.clone();
                    d.fields.insert("status".into(), json!(e));
                    d.announce_status = true;
                    app.ui.dialog = Some(d);
                    return Err(e);
                }
                params["layouts"] = chosen;
                params["separateJobs"] = json!(d.b("separateJobs"));
            }
            // Missing or modified links are said before printing, not after.
            let d = match link_forms::hold_output(app, d) {
                Ok(d) => d,
                Err(held) => return held,
            };
            #[cfg(windows)]
            if let Some(error) = d.print_driver.error.clone() {
                app.ui.dialog = Some(d);
                return Err(error);
            }
            #[cfg(windows)]
            app.session.stage_print_driver_settings(d.print_driver.settings.clone());
            let result = app.run("file.print", params);
            #[cfg(windows)]
            app.session.stage_print_driver_settings(None);
            let r = match result {
                Ok(r) => r,
                Err(e) => {
                    // Keep the dialog (and the layouts chosen) open, saying why.
                    let mut d = d;
                    d.fields.insert("status".into(), json!(e));
                    d.announce_status = true;
                    app.ui.dialog = Some(d);
                    return Err(e);
                }
            };
            let printer = r["printer"].as_str().unwrap_or_else(|| crate::i18n::tr(&app.ui.language, "the default printer"));
            let said = crate::i18n::tr(&app.ui.language, "Submitted {count} page(s) to {printer}")
                .replace("{count}", &r["pages"].to_string())
                .replace("{printer}", printer);
            app.status(app.with_hidden_note(&said, &r));
            Ok(r)
        }
        "printBooklet" => {
            let params = match print_booklet_params(&d) {
                Ok(p) => p,
                Err(e) => {
                    // Keep the dialog open, saying why.
                    let mut d = d;
                    d.fields.insert("status".into(), json!(e));
                    d.announce_status = true;
                    app.ui.dialog = Some(d);
                    return Err(e);
                }
            };
            // Missing or modified links are said before the booklet is printed or saved.
            let d = match link_forms::hold_output(app, d) {
                Ok(d) => d,
                Err(held) => return held,
            };
            if params["print"] != json!(true) {
                return crate::menus::print_booklet(app, &params, d);
            }
            let r = match app.run("file.printBooklet", params) {
                Ok(r) => r,
                Err(e) => {
                    // Keep the dialog open, saying why.
                    let mut d = d;
                    d.fields.insert("status".into(), json!(e));
                    d.announce_status = true;
                    app.ui.dialog = Some(d);
                    return Err(e);
                }
            };
            let printer = r["printer"].as_str().unwrap_or_else(|| crate::i18n::tr(&app.ui.language, "the default printer"));
            let said = crate::i18n::tr(&app.ui.language, "Sent {count} sheet(s) to {printer}")
                .replace("{count}", &r["sheets"].to_string())
                .replace("{printer}", printer);
            app.status(app.with_hidden_note(&said, &r));
            Ok(r)
        }
        "epubExport" => {
            // Missing or modified links are said before the export, before the document is changed.
            let d = match link_forms::hold_output(app, d) {
                Ok(d) => d,
                Err(held) => return held,
            };
            let split = epub_export_split(&d);
            let stored = app.session.active().map(|st| st.doc.settings.epub_split.clone());
            if stored.as_ref() != Some(&split) {
                let v = serde_json::to_value(&split).map_err(|e| e.to_string())?;
                app.run("document.epubSplit", json!({"split": v}))?;
            }
            // A cover image file named in the dialog; empty, the first page is the cover.
            let cover = d.s("coverImage");
            let cover = cover.trim();
            let params = if cover.is_empty() { json!({}) } else { json!({"coverImage": cover}) };
            crate::menus::export_epub(app, &params)
        }
        "exportImages" => {
            // Settings the export would refuse keep the dialog open to be fixed, before a file is asked for.
            match checked_image_export_params(app, &d) {
                Ok(params) => crate::menus::export_images(app, &params),
                Err(e) => {
                    let mut d = d;
                    d.fields.insert("status".into(), json!(e));
                    d.announce_status = true;
                    app.ui.dialog = Some(d);
                    Err(e)
                }
            }
        }
        link_forms::WARNING => link_forms::confirm_warning(app, d),
        link_forms::OUTPUT => link_forms::confirm_output(app, d),
        relink_forms::EXTENSION => relink_forms::confirm_extension(app, d),
        relink_forms::UNLINK_MISSING => relink_forms::confirm_unlink(app, d),
        "pdfExport" => {
            // Resolutions that don't read keep the dialog open to be fixed, rather than silently
            // not downsampling.
            if let Some(e) = pdf_images_error(&d, &app.ui.language) {
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
                return Err(e);
            }
            // Remember the last-used options; `pages` and `title` are per-job and not persisted. A book
            // export has its own dialog values and leaves what File › Export PDF remembers as it was:
            // the preset and the settings it set belong together.
            let book = d.b("book");
            if !book {
                app.ui.pdf_export.preset = d.s("preset");
                app.ui.pdf_export.standard = d.s("standard");
                let pe = &mut app.ui.pdf_export;
                pe.compress_images = false;
                pe.color_downsample = d.s("colorDownsample");
                pe.color_ppi = d.s("colorPpi");
                pe.color_above = d.s("colorAbove");
                pe.color_compression = d.s("colorCompression");
                pe.color_quality = d.s("colorQuality");
                pe.gray_downsample = d.s("grayDownsample");
                pe.gray_ppi = d.s("grayPpi");
                pe.gray_above = d.s("grayAbove");
                pe.gray_compression = d.s("grayCompression");
                pe.gray_quality = d.s("grayQuality");
                pe.mono_downsample = d.s("monoDownsample");
                pe.mono_ppi = d.s("monoPpi");
                pe.mono_above = d.s("monoAbove");
                pe.color_conversion = d.s("colorConversion");
                pe.destination = d.s("destination");
                app.ui.pdf_export.flatten = d.s("flatten");
                app.ui.pdf_export.flatten_chosen = true;
                app.ui.pdf_export.spreads = d.b("spreads");
                app.ui.pdf_export.bleed = d.b("bleed");
                app.ui.pdf_export.marks_crop = d.b("marksCrop");
                app.ui.pdf_export.marks_bleed = d.b("marksBleed");
                app.ui.pdf_export.marks_page_info = d.b("marksPageInfo");
                app.ui.pdf_export.marks_weight = d.s("marksWeight");
                app.ui.pdf_export.marks_offset = d.s("marksOffset");
                app.ui.pdf_export.tagged = d.b("tagged");
            }

            let mut params = pdf_export_params(&d);
            if let Some(pages) = pdf_export_pages(&d) {
                params["pages"] = json!(pages);
            }
            // A book's pages are positions through the book; a document's are typed as the page box names them.
            if !book {
                params["pageNumbering"] = page_numbering_param(app);
            }
            let title = d.s("title");
            // Without a title the file is named after the document — or, when the document has
            // been exported under another name before (#2712), after that name unchanged — and
            // the PDF's title comes from File Info.
            let doc_name = app.session.active().map(|st| st.doc.title.clone()).unwrap_or_default();
            if !title.is_empty() {
                params["title"] = json!(title);
            }
            if book {
                // The pages are counted as the files are now, not as the dialog found them. The options chosen are what
                // the export is checked with, so a merge the files now make is refused, not exported without them.
                let mut d = d;
                refresh_book_chapter_counts(app, &mut d);
                // A range the engine rejects is said now, in its words, not after a path is chosen.
                if let Some(Err(message)) = book_export_range(&d) {
                    let mut held = d;
                    held.fields.insert("status".into(), json!(message));
                    held.announce_status = true;
                    app.ui.dialog = Some(held);
                    return Err(message);
                }
                // Keep the dialog open, saying why, rather than ask where to save what the export would refuse.
                // The engine's rule decides; the dialog says it in its own words, not as the key it names.
                if designcraft_engine::cmd::book::check_export_merge(&book_chapter_counts(&d), &params).is_err() {
                    let message = crate::i18n::tr(&app.ui.language, export_forms::MERGE_NOTE).to_string();
                    let mut held = d;
                    held.fields.insert("status".into(), json!(message));
                    held.announce_status = true;
                    app.ui.dialog = Some(held);
                    return Err(message);
                }
                return app.ask_save("Book.pdf", Bound::App, move |app, path| {
                    app.run("book.exportPdf", with_path(&params, "path", path))
                        .inspect(|result| {
                            // As file import: the engine's warnings, as it wrote them, in the status line.
                            let warnings: Vec<&str> = result["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                            let said = match warnings.as_slice() {
                                [] => String::new(),
                                _ => format!("{}: {}", crate::i18n::tr(&app.ui.language, "Book"), warnings.join("; ")),
                            };
                            app.status(app.with_hidden_note(&said, result));
                        })
                        // As the Book panel's other actions: the status line keeps the "Book" prefix, and the failure is
                        // reported here rather than returned to be shown again without it.
                        .or_else(|e| {
                            app.status_error("Book", e);
                            Ok(Value::Null)
                        })
                });
            }
            // A range or option the engine refuses is said now, in its words, not after a path is chosen.
            if let Err(e) = designcraft_engine::cmd::check_export_pdf(&app.session, &params) {
                let message = e.to_string();
                let mut held = d;
                held.fields.insert("status".into(), json!(message));
                held.announce_status = true;
                app.ui.dialog = Some(held);
                return Err(message);
            }
            // Missing or modified links are said before the file is asked for, not after the export.
            if let Err(held) = link_forms::hold_output(app, d) {
                return held;
            }
            let name = if !title.is_empty() {
                format!("{title}.pdf")
            } else if let Some(remembered) = app.pdf_export_name() {
                remembered.to_owned()
            } else if doc_name.is_empty() {
                "Export.pdf".to_string()
            } else {
                format!("{doc_name}.pdf")
            };
            app.ask_save(&name, Bound::Document, move |app, path| crate::menus::export_pdf(app, &with_path(&params, "path", path)))
        }
        _ => confirm_part4(app, d),
    }
}

/// Color Settings › Load Profile…: load the chosen profile and list it in the dialog if it is
/// still open.
fn load_color_profile(app: &mut DesignApp, path: String) -> Result<Value, String> {
    if let Err(e) = app.session.execute("color.loadProfile", &json!({"path": path})) {
        app.status_error("Color Settings", e);
        return Ok(Value::Null);
    }
    // Replayed in load order at start-up, so the latest load of a path comes last.
    app.ui.color_profiles.retain(|p| p != &path);
    app.ui.color_profiles.push(path);
    let f = app.session.execute("color.settings", &json!({})).unwrap_or_default();
    if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == "colorSettings") {
        d.fields.insert("profiles".into(), f["profiles"].clone());
    }
    Ok(Value::Null)
}

/// The Preferences choices made from fixed lists, each only as a value the dialog shows: Save
/// documents as (File Handling), When Pasting from Other Applications (Clipboard Handling), and
/// Default Relink Folder and Find Missing Links When Opening (File Handling › Links).
fn radio_prefs(d: &Dialog, prefs: &mut Value) {
    const CHOICES: [(&str, &[&str]); 4] = [
        ("saveFormat", &["designcraft", "idml"]),
        ("clipboardPaste", &["formatted", "textOnly"]),
        ("relinkFolder", &["original", "recent", "document"]),
        ("findMissingLinks", &["auto", "ask", "off"]),
    ];
    for (key, shown) in CHOICES {
        let v = d.s(key);
        if shown.contains(&v.as_str()) {
            prefs[key] = json!(v);
        }
    }
}

/// One slice of the dialogs' Apply; later slices take the ids this one doesn't.
fn confirm_part4(app: &mut DesignApp, mut d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        "preferences" => {
            // Quick Apply lists at least one kind: OK with every kind off is refused before anything applies.
            let quick_apply: Vec<&str> =
                crate::menus::QuickType::ALL.into_iter().filter(|kind| d.b(&format!("quickApply.{}", kind.key()))).map(|kind| kind.key()).collect();
            if d.fields.contains_key("quickApply.commands") && quick_apply.is_empty() {
                let refusal = "Quick Apply needs at least one kind of item to list.";
                d.fields.insert("status".into(), json!(refusal));
                app.ui.dialog = Some(d);
                return Err(refusal.to_owned());
            }
            // A new user word that isn't one is refused here too, before any preference applies.
            // Lines already in the stored list pass: older documents can hold entries such as `new york`.
            let stored: Vec<String> = app
                .session
                .execute("spelling.words", &json!({}))
                .ok()
                .and_then(|words| words.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()))
                .unwrap_or_default();
            if d.fields.contains_key("userWords")
                && let Some(bad) = d.s("userWords").lines().find(|line| {
                    let w = line.trim();
                    !w.is_empty()
                        && !stored.iter().any(|s| s.as_str() == *line || s.as_str() == w)
                        && !designcraft_engine::cmd::spelling::is_list_word(w)
                })
            {
                let refusal = crate::i18n::tr(&app.ui.language, "A user dictionary word is a single word of at most 64 letters:").to_string()
                    + " "
                    + bad.trim();
                d.fields.insert("status".into(), json!(refusal));
                d.announce_status = true;
                app.ui.dialog = Some(d);
                return Err(refusal);
            }
            let mut prefs = json!({"scaleStrokes": d.b("scaleStrokes"), "dimensionsIncludeStroke": d.b("dimensionsIncludeStroke"), "transformationsAreTotals": d.b("transformationsAreTotals"), "absolutePageNumbers": d.b("absolutePageNumbers"), "highlightHj": d.b("highlightHj"), "highlightKeeps": d.b("highlightKeeps"), "highlightCustomTracking": d.b("highlightCustomTracking"), "highlightSubstitutedFonts": d.b("highlightSubstitutedFonts"), "richBlackOutput": d.b("richBlackOutput"), "typographersQuotes": d.b("typographersQuotes"), "showFontNamesInEnglish": d.b("showFontNamesInEnglish"), "smartTextReflow": d.b("smartTextReflow"),
                    "autocorrect": d.b("autocorrect"), "showAddedText": d.b("showAddedText"), "showNoteAnchors": d.b("showNoteAnchors"),
                    "recoveryMinutes": d.n("recoveryMinutes").unwrap_or(0.5), "linkTextFiles": d.b("linkTextFiles"),
                    "relinkPreservesDimensions": d.b("relinkPreservesDimensions"), "checkLinksOnOpen": d.b("checkLinksOnOpen"),
                    "recentFilesMax": d.n("recentFilesMax").unwrap_or(20.0).clamp(0.0, f64::from(designcraft_engine::MAX_RECENT_FILES)) as u32,
                    "autocorrectList": d.s("autocorrectText").lines().filter_map(|l| {
                        let (a, b) = l.split_once('→').or_else(|| l.split_once("->"))?;
                        let (a, b) = (a.trim().to_lowercase(), b.trim().to_string());
                        (!a.is_empty() && !b.is_empty()).then(|| json!([a, b]))
                    }).collect::<Vec<_>>()});
            // After Reset Section on Type, a box left at the value the reset gave it goes back to following the language.
            let type_reset = d.b(&preferences::reset_key("type"));
            for key in preferences::FOLLOW_LANGUAGE {
                if type_reset && d.fields.get(&format!("{key}.reset")) == d.fields.get(key) {
                    prefs[key] = Value::Null;
                } else if type_reset || d.b(key) != d.b(&format!("{key}.initial")) {
                    prefs[key] = json!(d.b(key));
                }
            }
            // Save documents as, the link choices (File Handling) and Paste (Clipboard Handling): only a choice the dialog shows.
            radio_prefs(&d, &mut prefs);
            // Every check comes before anything changes: the units' text, each page's own apply, then
            // `prefs.set`, which checks everything it is given before it changes anything. A value that
            // doesn't read, or that it refuses, keeps the dialog open to be fixed, with no preference
            // changed.
            let default_units = match default_units_of(&d) {
                Ok(du) => du,
                Err(e) => return refuse_preferences(app, d, e),
            };
            let defaults = match d.b("defaults").then(|| preferences_defaults(app, &d)).transpose() {
                Ok(defaults) => defaults,
                Err(e) => return refuse_preferences(app, d, e),
            };
            let mut document = if defaults.is_none() && d.fields.contains_key("horizontalUnits") { preferences_document(&d) } else { Map::new() };
            let mut page = preferences::Apply::default();
            for section in preferences::SECTIONS {
                if !(section.shown)(app, &d) {
                    continue;
                }
                if let Some(apply) = section.apply
                    && let Err(e) = apply(app, &d, &mut page)
                {
                    return refuse_preferences(app, d, e);
                }
            }
            // No document open: the document settings are what new documents start with, the Units &
            // Increments in `defaultUnits` and the rest in `documentDefaults`, in the same `prefs.set`.
            if let Some(mut defaults) = defaults {
                let mut units = default_units.unwrap_or_else(|| json!({}));
                for (k, v) in page.document {
                    if DOCUMENT_DEFAULT_KEYS.contains(&k.as_str()) {
                        defaults.insert(k, v);
                    } else {
                        units[k] = v;
                    }
                }
                prefs["defaultUnits"] = units;
                if !defaults.is_empty() {
                    prefs["documentDefaults"] = Value::Object(defaults);
                }
            } else {
                document.extend(page.document);
            }
            if let Value::Object(prefs) = &mut prefs {
                prefs.extend(page.prefs);
            }
            if let Err(e) = app.run("prefs.set", prefs) {
                return refuse_preferences(app, d, e);
            }
            // One call: the central keys, then the pages' (a page owns a key it sets).
            let mut interface = serde_json::Map::new();
            interface.insert("dynamicSpelling".to_owned(), json!(d.b("dynamicSpelling")));
            if let Some(size) = d.n("storyEditorSize").filter(|v| v.is_finite()) {
                interface.insert("storyEditorSize".to_owned(), json!(size));
            }
            if let Some(on) = d.fields.get("autoCollapseIconicPanels").and_then(Value::as_bool) {
                interface.insert("autoCollapseIconicPanels".to_owned(), json!(on));
            }
            interface.extend(page.ui);
            app.run("window.preferences", Value::Object(interface))?;
            if d.fields.contains_key("userWords") {
                let words: Vec<String> = d.s("userWords").lines().map(str::to_string).collect();
                app.run("spelling.setWords", json!({"words": words}))?;
            }
            // Highlight options change the screen view only.
            app.canvas.shown = None;
            let view = match d.s("displayQuality").as_str() {
                "fast" => "view.fastDisplay",
                "typical" => "view.typicalDisplay",
                _ => "view.highQualityDisplay",
            };
            app.run(view, json!({}))?;
            app.run("window.richBlack", json!({"on": d.b("richBlack")}))?;
            // Interface: the theme (already showing; one suite write for what changed) and the Tools panel.
            app.appearance.commit_draft(&mut app.ui.theme);
            app.restyle = true;
            if d.fields.contains_key("toolsColumns") {
                app.run("window.toolsDoubleColumn", json!({"on": d.s("toolsColumns") == "double"}))?;
            }
            if d.fields.contains_key("controlBarDock") {
                app.run("window.controlBarDock", json!({"dock": d.s("controlBarDock")}))?;
            }
            if let Some(v) = d.n("uiScale") {
                app.run("window.uiScale", json!({"scale": v / 100.0}))?;
            }
            if d.fields.contains_key("quickApply.commands") {
                app.run("window.quickApplyTypes", json!({ "types": quick_apply }))?;
            }
            if d.fields.contains_key("snap.alignEdges") {
                let mut snap = json!({
                    "alignEdges": d.b("snap.alignEdges"),
                    "alignCenters": d.b("snap.alignCenters"),
                    "smartDimensions": d.b("snap.dimensions"),
                    "smartSpacing": d.b("snap.spacing"),
                });
                if let Some(zone) = d.n("snap.zone") {
                    snap["zone"] = json!(zone);
                }
                app.run("view.snapPreferences", snap)?;
            }
            let out = if document.is_empty() { Value::Null } else { app.run("document.preferences", Value::Object(document))? };
            for (id, params) in page.then {
                app.run(&id, params)?;
            }
            Ok(out)
        }
        _ => confirm_part5(app, d),
    }
}

/// One slice of the dialogs' Apply; later slices take the ids this one doesn't.
fn confirm_part5(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        "newWorkspace" => app.run(
            "window.newWorkspace",
            json!({"name": d.s("name"), "panelLocations": d.b("panelLocations"), "menuCustomization": d.b("menuCustomization")}),
        ),
        "bookOutsideFolder" => match d.s("command").as_str() {
            command @ ("book.paginate" | "book.syncStyles" | "book.refreshToc") => {
                // The list was shown for one book: consent is not carried to another one opened
                // meanwhile, even if it names the same paths.
                let book = app.session.book.as_ref().map(|b| b.path.clone());
                let mut changed = book.as_deref() != d.fields.get("book").and_then(Value::as_str);
                if !changed {
                    let current = app.run("book.outsideFolder", json!({"command": command}))?;
                    changed = current.get("chapters") != d.fields.get("chapters");
                }
                if changed {
                    // The dialog is already closed and the caller drops this result, so say it here.
                    let why = crate::i18n::tr(&app.ui.language, "The chapters outside the book's folder changed. Start the update again.").to_string();
                    app.status_error("Book", &why);
                    return Err(why);
                }
                crate::panels::library::run_update(app, command, json!({"allowOutside": true}))
            }
            other => {
                let why = format!("not a book update: {other}");
                app.status_error("Book", &why);
                Err(why)
            }
        },
        "deletePages" => {
            if d.b("dontShowAgain") {
                app.ui.skip_delete_pages_warning = true;
            }
            app.run("layout.pages.delete", json!({"pages": d.fields.get("pages").cloned().unwrap_or_else(|| json!([]))}))
        }
        "newParent" => {
            let r = confirm_new_parent(app, &d);
            if let Err(e) = &r {
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
            }
            r
        }
        "parentOptions" => {
            let r = confirm_parent_options(app, &d);
            if let Err(e) = &r {
                // A refused prefix, name, page count or size: the dialog stays, with what was typed, saying why.
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
            }
            r
        }
        "applyParent" => {
            let active = app.session.active().map(|st| (st.uid, st.identity_epoch));
            let r = if active.is_none() && d.document.is_none() {
                Err("no document open".into())
            } else if active != d.document {
                Err("Apply Parent to Pages: the document the dialog opened on is no longer active".into())
            } else {
                let parent = apply_parent_confirm_parent(&d);
                let pages = Value::String(apply_parent_pages_text(&d));
                app.run("layout.pages.applyParent", json!({"pages": pages, "parent": parent}))
            };
            if let Err(e) = &r {
                // An invalid range or switched/reverted document keeps the dialog open with what was typed and why.
                let mut d = d;
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
            }
            r
        }
        "pagesPanelOptions" => {
            use crate::panels::pages::{IconSize, PanelResize};
            let o = &mut app.ui.pages_panel;
            o.icon_transparency = d.b("iconTransparency");
            o.icon_transition = d.b("iconTransition");
            o.icon_rotated = d.b("iconRotated");
            o.pages_vertical = d.b("pagesVertical");
            o.page_size = IconSize::from_key(&d.s("pageSize")).unwrap_or(o.page_size);
            o.page_thumbnails = d.b("pageThumbnails");
            o.parent_size = IconSize::from_key(&d.s("parentSize")).unwrap_or(o.parent_size);
            o.parent_thumbnails = d.b("parentThumbnails");
            o.parents_vertical = d.b("parentsVertical");
            o.pages_on_top = d.s("layout") == "pagesOnTop";
            o.resize = PanelResize::from_key(&d.s("resize")).unwrap_or(o.resize);
            Ok(Value::Null)
        }
        "updateLink" => crate::panels::properties::run_update_links(app, d.fields.get("target").cloned().unwrap_or_else(|| json!({}))),
        "idmlLoss" => {
            let answer = if d.b("asDesigncraft") { crate::menus::LossyAnswer::SaveAsDesigncraft } else { crate::menus::LossyAnswer::SaveAnyway };
            if matches!(answer, crate::menus::LossyAnswer::SaveAnyway)
                && d.b("dontAskAgain")
                && let Some(uid) = d.fields.get("uid").and_then(Value::as_u64)
            {
                app.idml_loss_accepted.insert(uid);
            }
            crate::menus::answer_idml_loss(app, answer)
        }
        "closeDocument" => {
            // The document may have moved in the tab row (or gone) while the dialog was open.
            let uid = d.fields.get("uid").and_then(Value::as_u64);
            if d.b("quitting") {
                if d.b("book") {
                    return app.confirm_quit_book(d.b("discard"));
                }
                return app.confirm_quit_document(uid.ok_or("Missing document in quit confirmation")?, d.b("discard"));
            }
            let index = move |app: &DesignApp| app.session.documents().iter().position(|doc| Some(doc.uid) == uid);
            let Some(i) = index(app) else { return Ok(Value::Null) };
            let discard = d.b("discard");
            // Closes the document once it is saved (or at once, for Don't Save). Still unsaved, the
            // save failed: the document stays open.
            let close = move |app: &mut DesignApp| match index(app) {
                Some(i) if discard || app.session.documents().get(i).is_some_and(|doc| !doc.is_dirty()) => app.run("file.close", json!({"index": i})),
                _ => Ok(Value::Null),
            };
            if discard {
                return close(app);
            }
            app.run("file.activate", json!({"index": i}))?;
            crate::menus::save_then(app, close)
        }
        "loadStyles" => framework::style_forms::confirm_load(app, d),
        "importOptions" => app.open_file(
            "file.place",
            json!({"path": d.s("path"), "removeStyles": d.b("removeStyles"), "styleConflicts": d.s("styleConflicts"), "styleMap": d.fields.get("map").cloned().unwrap_or(json!({}))}),
        ),
        "spreadsheetImportOptions" => {
            // A refusal or a placing error keeps the dialog, with the choices and why, in its status line.
            let refuse = |app: &mut DesignApp, mut d: Dialog, e: String| -> Result<Value, String> {
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
                Err(e)
            };
            let active = app.session.active().map(|st| (st.uid, st.identity_epoch));
            if d.document.is_some_and(|doc| active != Some(doc)) {
                // Switching back to the dialog's document lets OK place there.
                let e = crate::i18n::tr(&app.ui.language, "Spreadsheet Import Options: the document the dialog opened on is no longer active").to_string();
                return refuse(app, d, e);
            }
            let range = d.fields.get("range").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
            if !range.is_empty() && !import_forms::is_cell_range(&range) && !import_forms::is_range_name(&d, &range) {
                return refuse(app, d, "Cell Range must be like A1:G15 or a range name".into());
            }
            let text = |k: &str| d.fields.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map_or(Value::Null, |s| json!(s));
            let table = text("table");
            // Options the file's format can't give are not asked for: an .ods places every row and no pictures.
            let sheet = json!({
                "sheet": text("sheet"),
                "range": import_forms::range_param(&d, &range),
                "hidden": d.b("hidden") || !d.b("canHidden"),
                "table": table,
                "tableStyle": if table == "unformatted" { text("tableStyle") } else { Value::Null },
                "align": if table == "tabbedText" { Value::Null } else { text("align") },
                "pictures": d.b("pictures") && d.b("canPictures"),
                "decimals": d.fields.get("decimals").and_then(Value::as_u64).map_or(Value::Null, |n| json!(n)),
                "quotes": d.b("quotes"),
            });
            let path = d.s("path");
            match app.run("file.place", json!({"path": path, "sheet": sheet})) {
                Ok(placed) => {
                    let file = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().to_string());
                    app.show_warnings("Import Warnings", &file, &placed);
                    Ok(placed)
                }
                Err(e) => refuse(app, d, e),
            }
        }
        "fittingOptions" => {
            let m = |k: &str| d.m(k).unwrap_or(0.0);
            app.run(
                "object.fittingOptions",
                json!({"autoFit": d.b("autoFit"), "fitting": d.s("fitting"), "align": d.n("align").unwrap_or(4.0) as u64,
                    "crop": [m("cropTop"), m("cropLeft"), m("cropBottom"), m("cropRight")]}),
            )
        }
        "qrCode" => {
            let mut p = Value::Object(d.fields.clone());
            // Nothing selected: a 2-inch code at the top left of the page in view.
            if let Some(st) = app.session.active().filter(|s| s.selection.items.is_empty()) {
                // `current_spread_page` also answers while parents are edited, where there is no current document page.
                let (spread, pi) = crate::canvas::current_spread_page(app).unwrap_or((SpreadRef::Doc(0), 0));
                let x = st.doc.spread(spread).and_then(|sp| sp.pages.get(pi)).map_or(0.0, |pg| pg.x);
                p["rect"] = json!([x + 36.0, 36.0, x + 180.0, 180.0]);
                p["spread"] = match spread {
                    SpreadRef::Doc(si) => json!(si),
                    SpreadRef::Parent(si) => json!({"kind": "parent", "index": si}),
                };
            }
            app.run("object.qrCode", p)
        }
        "polygonSettings" => app.run("tool.polygonSettings", json!({"sides": d.n("sides").unwrap_or(6.0) as u64, "starInset": d.n("starInset").unwrap_or(0.0)})),
        "findFont" => {
            let result = app.run("font.replace", json!({"family": d.s("family"), "style": d.s("style"), "toFamily": d.s("toFamily"), "toStyle": d.s("toStyle")}));
            let mut d = d;
            match &result {
                Ok(_) => {
                    d.fields.remove("_fonts");
                    d.fields.remove("family");
                    d.fields.remove("style");
                    d.fields.remove("error");
                }
                Err(error) => { d.fields.insert("error".into(), json!(error)); }
            }
            app.ui.dialog = Some(d);
            result
        }
        _ => confirm_part6(app, d),
    }
}

/// Document Footnote Options' Apply: `footnote.options` with the dialog's settings and custom marks.
fn confirm_footnote_options(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let mut d = d;
    drop_unusable_mark_styles(app, &mut d);
    let pt = |k: &str| d.pt(k).map_or(Value::Null, |v| json!(v));
    // Custom: the marks with text (none: back to the built-in style), and the built-in
    // style kept underneath.
    let custom = d.s("style") == CUSTOM_MARKS;
    let marks = if custom { dialog_marks(&d) } else { Vec::new() };
    let style = if custom { d.s("baseStyle") } else { d.s("style") };
    let custom_marks =
        if marks.is_empty() { Value::Null } else { json!({"marks": serde_json::to_value(&marks).unwrap_or_default(), "after": d.s("marksAfter")}) };
    let mut p = json!({
        "style": style, "startAt": d.n("startAt").unwrap_or(1.0).max(0.0) as u32, "restart": d.s("restart"),
        "prefix": d.s("prefix"), "suffix": d.s("suffix"), "affixIn": d.s("affixIn"), "refPosition": d.s("refPosition"),
        "refCharStyle": d.s("refCharStyle"), "paraStyle": d.s("paraStyle"),
        "separator": d.s("separator").replace("^t", "\t").replace("^m", "\u{2003}").replace("^>", "\u{2002}"),
        "spaceBefore": pt("spaceBefore"), "spaceBetween": pt("spaceBetween"), "firstBaseline": d.s("firstBaseline"),
        "firstBaselineMin": pt("firstBaselineMin"), "spanColumns": d.b("spanColumns"),
        "rule": {"on": d.b("rule.on"), "weight": pt("rule.weight"), "color": d.s("rule.color"), "width": pt("rule.width"),
            "offset": pt("rule.offset"), "leftIndent": pt("rule.leftIndent")},
    });
    // Unparsable measures keep their current values.
    if let Some(o) = p.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    if let Some(r) = p.get_mut("rule").and_then(Value::as_object_mut) {
        r.retain(|_, v| !v.is_null());
    }
    // After the measures: null clears the custom marks.
    if let Some(o) = p.as_object_mut() {
        o.insert("customMarks".into(), custom_marks);
    }
    app.run("footnote.options", p)
}

/// One slice of the dialogs' Apply; later slices take the ids this one doesn't.
fn confirm_part6(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        "insertXref" => {
            let format = d.s("format");
            let target = d.s("target");
            // The destination has to be the kind Link To shows: a target kept from the other kind (the user switched Link To
            // after picking, or the list it was picked from is empty) is no destination.
            let anchors = d.s("linkTo") == "anchor";
            let params = match target.split_once(':') {
                Some(("a", id)) if anchors => json!({"anchor": id.parse::<u64>().unwrap_or(0), "format": format}),
                Some((sid, pi)) if sid != "a" && !anchors => {
                    json!({"story": sid.parse::<u64>().unwrap_or(0), "para": pi.parse::<u64>().unwrap_or(0), "format": format})
                }
                _ => {
                    let mut d = d.clone();
                    let wanted = if anchors { "Choose a text anchor." } else { "Choose a destination paragraph." };
                    d.fields.insert("status".into(), json!(wanted));
                    app.ui.dialog = Some(d);
                    return Err("no destination chosen".into());
                }
            };
            app.run("xref.insert", params)
        }
        "footnoteOptions" => confirm_footnote_options(app, d),
        "alert" => Ok(Value::Null),
        crate::effects_dialog::ID => crate::effects_dialog::confirm(app, &d),
        crate::export_batch_dialog::ID => crate::export_batch_dialog::confirm(app, &d),
        // Done: the manager has nothing to apply; it goes back to Export Layouts when it came from there.
        crate::presets_dialog::ID => {
            crate::presets_dialog::closed(app, &d);
            Ok(Value::Null)
        }
        crate::ink_manager::ID => crate::ink_manager::confirm(app, &d),
        crate::package_dialog::ID | crate::package_dialog::INSTRUCTIONS => {
            let r = if d.id == crate::package_dialog::ID {
                crate::package_dialog::confirm(app, &d)
            } else {
                crate::package_dialog::confirm_instructions(app, &d)
            };
            // Packaging failed: the dialog stays open with its options and instructions, and the
            // status line says why.
            if let Err(e) = &r
                && app.ui.dialog.is_none()
            {
                app.status(e.clone());
                app.ui.dialog = Some(d);
            }
            r
        }
        crate::object_style_dialog::ID => {
            let r = crate::object_style_dialog::confirm(app, &d);
            if let Err(e) = &r {
                // Keep the dialog and its edits open with the reason (an empty or taken name).
                let mut d = d.clone();
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        "findChange" => {
            // OK changes all; Object has no change of its own here, nor Glyph until its Change Glyph is complete.
            let result = match find_mode(&d) {
                "object" => Ok(Value::Null),
                "glyph" if !find_glyph::complete(d.fields.get(find_glyph::CHANGE)) => Ok(Value::Null),
                _ => app.run("find.change", find_change_params(&d)),
            };
            // Confirmation consumes retained bounds before closing, even on an error.
            app.session.reset_find_scope();
            // The dialog closes, so what the Change left alone because of a table goes in the status line.
            if let Some(line) = result.as_ref().ok().and_then(|r| find_forms::closing_status(&app.ui.language, r)) {
                app.status(line);
            }
            result
        }
        CORNER_OPTIONS => {
            // The preview goes from its document; the corners change once, as one undo step. The
            // dialog keeps that document, so a refused value does not move the preview elsewhere.
            let mut d = d;
            if d.fields.contains_key(PREVIEWED) {
                take_off_dialog_preview(app, &mut d);
            }
            seed_corner_options(app, &mut d);
            link_corners(&mut d);
            let r = corner_options_params(&d).and_then(|p| app.run("object.cornerOptions", p));
            if let Err(e) = &r {
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        STEP_AND_REPEAT => {
            // The preview goes from its document; the copies are made once, as one undo step. The
            // dialog keeps that document, so a refused value does not move the preview elsewhere.
            let mut d = d;
            if d.fields.contains_key(PREVIEWED) {
                take_off_dialog_preview(app, &mut d);
            }
            let r = step_and_repeat_params(app, &d).and_then(|p| app.run("edit.stepAndRepeat", p));
            if let Err(e) = &r {
                d.fields.insert("status".into(), json!(e));
                app.ui.dialog = Some(d);
            }
            r
        }
        TOC => {
            let r = app.run("toc.generate", toc_params(app, &d));
            if let Err(e) = &r {
                let mut d = d.clone();
                d.fields.insert("status".into(), json!(crate::panels::library::window_error(&app.ui.language, e)));
                app.ui.dialog = Some(d);
            }
            r
        }
        id if id.starts_with("cmd:") => {
            let cid = &id[4..];
            let doc = designcraft_engine::find_command(cid).map_or("", |c| c.params);
            // The document's layout names: a `layout` that is one of them is that layout's name, whatever it parses as
            // (a layout named "0" is not layout 0). The form picks the layout from these names.
            let layout_names: Vec<String> =
                app.session.active().map(|st| st.doc.layouts().iter().map(|l| l.name.clone()).collect()).unwrap_or_default();
            let mut p = Map::new();
            let index_source = d.fields.get(INDEX_SOURCE).filter(|_| cid == INDEX_REFERENCE);
            for f in dialog_command_fields(cid, &d, doc) {
                match d.fields.get(&f.key) {
                    Some(Value::String(v)) if cid == INDEX_REFERENCE && f.key == "topic" => {
                        // Let the engine take an unchanged prefill from the selection (a literal `>` is not a level separator).
                        // Keep a deliberate clear distinct from that fallback: the engine refuses an explicit empty topic.
                        let initial = index_source.and_then(|source| source["topic"].as_str()).unwrap_or_default();
                        if v.as_str() != initial && (!initial.is_empty() || !v.trim().is_empty()) {
                            p.insert(f.key, json!(v));
                        }
                    }
                    Some(Value::String(v)) if cid == INDEX_REFERENCE && f.key == "sort" && !v.trim().is_empty() => {
                        // Sort-as keys are text: `null`, `true` or `1984` typed there are keys, not JSON values. A
                        // JSON array stays a list of keys.
                        let v = v.trim();
                        let list = serde_json::from_str::<Value>(v).ok().filter(Value::is_array);
                        p.insert(f.key, list.unwrap_or_else(|| json!(v)));
                    }
                    Some(Value::String(v)) if f.key == "layout" && layout_names.iter().any(|name| name == v) => {
                        p.insert(f.key, json!(v));
                    }
                    // Pages typed as a 1-based range: "2" is page 2, not a number.
                    Some(Value::String(v)) if is_page_range_field(cid, &f.key) && !v.trim().is_empty() => {
                        p.insert(f.key, json!(v.trim()));
                    }
                    Some(Value::String(v)) if !v.trim().is_empty() => {
                        let v = v.trim();
                        // Numbers, booleans, arrays and objects as JSON; anything else is a string.
                        let parsed = serde_json::from_str::<Value>(v).ok().filter(|x| !x.is_string());
                        p.insert(f.key, parsed.unwrap_or_else(|| json!(v)));
                    }
                    Some(Value::String(_)) | None => {}
                    Some(value) => {
                        // Control/MCP callers can supply JSON directly. Preserve its type,
                        // including explicit null, for the command to interpret.
                        p.insert(f.key, value.clone());
                    }
                }
            }
            if cid == "layout.alternate.options" {
                drop_unchanged_size(&d, &mut p);
            }
            // Opened on a selected equation (not a form field): edit that one, not a new one.
            if cid == "math.insert"
                && let Some(id) = d.fields.get("id").filter(|v| v.is_u64())
            {
                p.insert("id".into(), id.clone());
            }
            // The LaTeX is always text, even when it reads as a number ("123") or `true`.
            if cid == "math.insert"
                && let Some(Value::String(v)) = d.fields.get("latex")
                && !v.trim().is_empty()
            {
                p.insert("latex".into(), json!(v.trim()));
            }
            let picked_closed = !pass_picked_document(app, &d, &mut p);
            let move_pages_stale = [MOVE_PAGES_TO_DOCUMENT, "layout.pages.move"].contains(&cid)
                && d.move_pages_source.as_ref().is_some_and(|src| !app.session.active().is_some_and(|st| src.matches(st)));
            let r = match command_form_refusal(app, &d, index_source, &p, picked_closed, move_pages_stale) {
                Some(refusal) => Err(refusal),
                None => app.run(cid, Value::Object(p)),
            };
            if let Err(e) = &r {
                // Keep the dialog open with the error, and say it: the focus stays on OK.
                let mut d = d.clone();
                d.fields.insert("status".into(), json!(e));
                d.announce_status = true;
                app.ui.dialog = Some(d);
            }
            r
        }
        other => Err(format!("unknown dialog {other}")),
    }
}

/// Why a generic command form's OK is refused before the command runs, if it is: the text selection
/// an index reference was opened on changed, its topic is empty, the document picked has closed, or
/// the pages of a Move Pages form changed.
fn command_form_refusal(
    app: &DesignApp,
    d: &Dialog,
    index_source: Option<&Value>,
    p: &Map<String, Value>,
    picked_closed: bool,
    move_pages_stale: bool,
) -> Option<String> {
    let tr = |text: &str| crate::i18n::tr(&app.ui.language, text).to_string();
    if index_source.is_some() && index_source != index_reference_source(app).as_ref() {
        Some(tr("The text selection changed. Reopen New Page Reference to use the current selection."))
    } else if index_source.is_some()
        && !p.get("topics").is_some_and(Value::is_array)
        && d.fields.get("topic").and_then(Value::as_str).is_some_and(|topic| topic.trim().is_empty())
    {
        Some(tr("Enter a topic for this page reference."))
    } else if picked_closed {
        Some(tr("The document you picked was closed. Choose another."))
    } else if move_pages_stale {
        Some(tr("The document or its pages changed. Reopen Move Pages to move the current pages."))
    } else {
        None
    }
}

/// Why `p` is not a pattern the GREP styles can use, if it isn't. (Checked as the user types.)
fn grep_error(p: &str) -> Option<String> {
    if p.is_empty() {
        return None;
    }
    designcraft_compose::grep::Grep::new(p, Default::default()).err().map(|e| e.to_string())
}

/// What paragraph style `style` resolves to when based on `based` (the Based On chosen in its
/// dialog, which may not be its own yet): `based`'s chain with the style's own settings over it.
fn style_over(
    styles: &designcraft_doc::Styles,
    based: &str,
    style: &designcraft_doc::ParagraphStyle,
) -> (designcraft_doc::ParaProps, designcraft_doc::CharProps) {
    styles.resolve_para(&designcraft_doc::ParaFormat {
        style: based.into(),
        para: style.para.clone(),
        chars: style.chars.clone(),
        ..Default::default()
    })
}

/// The Justification spacing check of Paragraph Style Options, against what the section showed:
/// the style's own values, or a new style's Based On.
fn check_paragraph_style_justification(app: &DesignApp, d: &Dialog) -> Result<(), String> {
    // After Reset To Base the style starts from its Based On (the one chosen here, if any).
    let base_of = |st: &designcraft_engine::DocState| {
        let chosen = d.s("basedOn");
        if chosen.is_empty() { st.doc.styles.para(&d.s("name")).and_then(|s| s.based_on.clone()).unwrap_or_default() } else { chosen }
    };
    let base = app
        .session
        .active()
        .map(|st| {
            let pp = if d.b("new") {
                st.doc.styles.resolve_para_style(&d.s("basedOn")).0
            } else if d.b("resetToBase") {
                st.doc.styles.resolve_para_style(&base_of(st)).0
            } else {
                // The style's own settings over the Based On chosen in the dialog.
                match st.doc.styles.para(&d.s("name")) {
                    Some(style) => style_over(&st.doc.styles, &base_of(st), style).0,
                    None => st.doc.styles.resolve_para_style(&d.s("name")).0,
                }
            };
            serde_json::to_value(pp).unwrap_or_default()
        })
        .unwrap_or_default();
    check_justification(d, "p.", &base)
}

/// The `p.*` and `c.*` dialog fields as the paragraph and character attribute maps a style
/// command takes. `p.ruleAbove.weight` is one field of a rule (the command keeps the others).
fn style_option_maps(d: &Dialog) -> (serde_json::Map<String, Value>, serde_json::Map<String, Value>) {
    let mut para = serde_json::Map::new();
    let mut chars = serde_json::Map::new();
    for (k, v) in &d.fields {
        if let Some(a) = k.strip_prefix("p.") {
            match a.split_once('.') {
                Some((attr, field)) => {
                    if let Value::Object(m) = para.entry(attr).or_insert_with(|| json!({})) {
                        m.insert(field.into(), v.clone());
                    }
                }
                None => {
                    para.insert(a.into(), v.clone());
                }
            }
        } else if let Some(a) = k.strip_prefix("c.") {
            chars.insert(a.into(), v.clone());
        }
    }
    (para, chars)
}

fn confirm_paragraph_style_options(app: &mut DesignApp, d: &mut Dialog) -> Result<Value, String> {
    let name = d.s("name");
    if let Err(e) = check_paragraph_style_justification(app, d) {
        // The caller shows the reason in the dialog's status line.
        d.fields.insert("section".into(), json!("justify"));
        return Err(e);
    }
    let (para, chars) = style_option_maps(d);
    let based = d.s("basedOn");
    let rename = d.s("rename").trim().to_string();
    let next = d.fields.get("nextStyle").cloned();
    let shortcut = d.fields.get("shortcut").filter(|v| v.is_string()).cloned();
    let (r, style) = if d.b("new") {
        let mut params = json!({"name": if rename.is_empty() { "Paragraph Style 1" } else { rename.as_str() }, "para": para, "chars": chars});
        if !based.is_empty() && based != designcraft_doc::NO_PARA_STYLE {
            params["basedOn"] = json!(based);
        }
        if let Some(Value::String(n)) = &next {
            params["nextStyle"] = json!(n);
        }
        let given = shortcut.is_some();
        if let Some(sc) = shortcut {
            params["shortcut"] = sc;
        }
        let r = app.run("style.paragraph.create", params).inspect_err(|e| {
            // A refused shortcut is shown next to its field; any other refusal leaves the page alone.
            if given && e.contains("shortcut") {
                d.fields.insert("section".into(), json!("general"));
            }
        })?;
        let style = r["name"].as_str().unwrap_or_default().to_string();
        (r, style)
    } else {
        let mut params = json!({"name": name, "para": para, "chars": chars});
        if let Some(n) = next {
            params["nextStyle"] = n;
        }
        if d.b("resetToBase") {
            params["resetToBase"] = json!(true);
        }
        if !based.is_empty() {
            params["basedOn"] = if based == designcraft_doc::NO_PARA_STYLE { Value::Null } else { json!(based) };
        }
        let renaming = !rename.is_empty() && rename != name;
        if renaming {
            params["rename"] = json!(rename);
        }
        let given = shortcut.is_some();
        if let Some(sc) = shortcut {
            params["shortcut"] = sc;
        }
        let r = app.run("style.paragraph.edit", params).inspect_err(|e| {
            // A refused name or shortcut is shown next to its field; any other refusal leaves the page alone.
            if renaming || (given && e.contains("shortcut")) {
                d.fields.insert("section".into(), json!("general"));
            }
        })?;
        if renaming {
            crate::list_select::style_renamed(app, "paragraph", &name, &rename);
        }
        (r, if renaming { rename } else { name })
    };
    // The style now exists under `style`: if a later step fails, the dialog stays open on it and
    // a second OK edits it rather than creating another one.
    let created = d.b("new");
    d.fields.insert("new".into(), json!(false));
    d.fields.insert("name".into(), json!(&style));
    d.fields.insert("rename".into(), json!(&style));
    // Apply Style to Selection.
    if created && d.b("apply") && app.session.active().is_some_and(|st| st.selection.text.is_some()) {
        app.run("style.paragraph.apply", json!({"name": style}))?;
    }
    if d.fields.contains_key("x.tag") {
        let tag = d.s("x.tag");
        let tag = if tag == "[Automatic]" { String::new() } else { tag };
        app.run("style.exportTag", json!({"style": style, "tag": tag, "class": d.s("x.class"), "split": d.b("x.split")}))?;
    }
    Ok(r)
}

/// Copies the dialog's `c.*` (and, for a paragraph style, `p.*`) fields into the preview params.
fn fill_style_preview_fields(params: &mut Value, d: &Dialog, paragraph: bool) {
    for (key, value) in &d.fields {
        if let Some(attr) = key.strip_prefix("c.") {
            params["chars"][attr] = value.clone();
        } else if paragraph && let Some(attr) = key.strip_prefix("p.") {
            if let Some((attr, field)) = attr.split_once('.') {
                if params["para"][attr].is_null() {
                    params["para"][attr] = json!({});
                }
                if let Some(fields) = params["para"][attr].as_object_mut() {
                    fields.insert(field.into(), value.clone());
                }
            } else {
                params["para"][attr] = value.clone();
            }
        }
    }
}

/// Preview the changed style attributes through the same engine commands as OK. Renaming and
/// export tagging have no visual effect and wait for OK, so the dialog can keep looking up the
/// original style while the preview is visible. The interaction restores its starting document
/// before each update, including after a field is cleared or Preview is switched off.
fn style_options_preview(app: &mut DesignApp, d: &mut Dialog) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") || d.b("new") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        clear_preview_replaced(d);
        return;
    }
    if preview_in_other_document(app, d) {
        return;
    }
    let paragraph = d.id == "paragraphStyleOptions";
    // Values OK would refuse don't reach the page either: the page goes back and the status
    // line says why.
    if paragraph && let Err(e) = check_paragraph_style_justification(app, d) {
        if shown.is_some() {
            take_off_dialog_preview(app, d);
        }
        d.fields.insert("status".into(), json!(e));
        return;
    }
    let mut params = json!({"name": d.s("name"), "chars": {}});
    if paragraph {
        params["para"] = json!({});
    }
    fill_style_preview_fields(&mut params, d, paragraph);
    if let Some(based) = d.fields.get("basedOn") {
        params["basedOn"] = match based.as_str() {
            Some(designcraft_doc::NO_PARA_STYLE | designcraft_doc::NO_CHAR_STYLE) => Value::Null,
            _ => based.clone(),
        };
    }
    // Reset To Base shows on the page too.
    if paragraph && d.b("resetToBase") {
        params["resetToBase"] = json!(true);
    }
    if shown.as_ref() == Some(&params) {
        return;
    }
    if shown.is_none()
        && let Err(error) = app.session.begin_interaction("Style Options")
    {
        d.fields.insert("status".into(), json!(error.to_string()));
        return;
    }
    if shown.is_none() {
        record_preview_owner(app, d);
    }
    let command = if paragraph { "style.paragraph.edit" } else { "style.character.edit" };
    match app.session.preview(command, params.clone()) {
        Ok(()) => d.fields.remove("status"),
        Err(error) => d.fields.insert("status".into(), json!(error.to_string())),
    };
    d.fields.insert(PREVIEWED.into(), params);
}

/// Show what the style changes from its parent, including edits waiting for OK. Fully captured
/// styles contain every default, so comparing resolved values keeps the summary readable.
fn paragraph_style_summary(lang: &str, d: &Dialog, style: &designcraft_doc::ParagraphStyle, styles: &designcraft_doc::Styles) -> String {
    let based = d.fields.get("basedOn").and_then(Value::as_str).or(style.based_on.as_deref()).unwrap_or(designcraft_doc::NO_PARA_STYLE);
    let (base_para, base_chars) = styles.resolve_para_style(based);
    let (mut para, mut chars) = (base_para.clone(), base_chars.clone());
    para.apply(&style.para);
    chars.apply(&style.chars);
    for (key, value) in &d.fields {
        if let Some(key) = key.strip_prefix("c.") {
            let mut delta = designcraft_doc::CharAttrs::default();
            if delta.set_json(key, value).is_ok() {
                chars.apply(&delta);
            }
        } else if let Some(key) = key.strip_prefix("p.") {
            let (key, value) = key.split_once('.').map_or((key, value.clone()), |(attr, field)| (attr, json!({field:value})));
            let mut delta = designcraft_doc::ParaAttrs::default();
            if delta.set_json_over(key, &value, &para).is_ok() {
                para.apply(&delta);
            }
        }
    }
    let mut char_delta = base_chars.delta(&chars);
    if base_chars.font_family != chars.font_family {
        char_delta.font_style = Some(chars.font_style.clone());
    }
    let mut parts = vec![crate::i18n::style_name(lang, based).to_string()];
    for value in [serde_json::to_value(base_para.delta(&para)), serde_json::to_value(char_delta)] {
        if let Ok(Value::Object(attrs)) = value {
            for (key, value) in attrs {
                let suffix = if matches!(
                    key.as_str(),
                    "size" | "spaceBefore" | "spaceAfter" | "leftIndent" | "rightIndent" | "firstLineIndent" | "lastLineIndent"
                ) {
                    " pt"
                } else {
                    ""
                };
                parts.push(format!("{}: {}{suffix}", setting_label(lang, &key), setting_text(&value)));
            }
        }
    }
    parts.join(" + ")
}

/// Whether the four values of `key` are linked ("Make all settings the same"): as the user left
/// the link, else when the four are the same, as InDesign starts it.
fn linked(d: &Dialog, key: &str, same: bool) -> bool {
    d.fields.get(&format!("_linked.{key}")).and_then(Value::as_bool).unwrap_or(same)
}

/// Number styles as the list's Format menu shows them (`NumberStyle` values).
const NUMBER_STYLES: [(&str, &str); 9] = [
    ("arabic", "1, 2, 3, 4..."),
    ("upperRoman", "I, II, III, IV..."),
    ("lowerRoman", "i, ii, iii, iv..."),
    ("upperLetters", "A, B, C, D..."),
    ("lowerLetters", "a, b, c, d..."),
    ("arabicLeadingZero", "01, 02, 03..."),
    ("arabicThreeDigits", "001, 002, 003..."),
    ("arabicFourDigits", "0001, 0002, 0003..."),
    ("symbols", "*, †, ‡, §..."),
];

/// What the Bullets and Numbering section offers besides the paragraph's attributes: the
/// document's character styles, the font families for the bullet, the fonts, and the scope those
/// families were read in.
pub(crate) fn list_parts(app: &DesignApp) -> (Vec<String>, Vec<String>, designcraft_fonts::ScopedFonts<'static>, u32) {
    let styles = app.session.active().map(|s| s.doc.styles.character.iter().map(|c| c.name.clone()).collect()).unwrap_or_default();
    let families = crate::panels::font_menu(app).into_iter().map(|f| f.family).collect();
    (styles, families, crate::panels::fonts(app), crate::panels::font_scope(app))
}

/// The document settings the Preferences draft `d` sets, in `document.preferences` form.
fn preferences_document(d: &Dialog) -> Map<String, Value> {
    let mut doc = json!({});
    if let Some(horizontal) = d.fields.get("horizontalUnits") {
        doc["horizontalUnits"] = horizontal.clone();
    }
    // Fields can come from `ui.dialog.open`; rulers it doesn't name keep their units.
    if let Some(vertical) = d.fields.get("verticalUnits") {
        doc["verticalUnits"] = vertical.clone();
    }
    if let Some(o) = d.fields.get("rulerOrigin").filter(|o| o.is_string()) {
        doc["rulerOrigin"] = o.clone();
    }
    let number = |doc: &mut Value, key: &str, member: &str, field: &str| {
        if let Some(v) = preferences_number(d, field) {
            doc[key][member] = v;
        }
    };
    doc["baselineGrid"] = json!({"relativeTo": d.s("bg.relativeTo"), "color": d.fields.get("bg.color").cloned().unwrap_or(json!([140, 205, 230]))});
    for k in ["start", "increment", "viewThreshold"] {
        number(&mut doc, "baselineGrid", k, &format!("bg.{k}"));
    }
    doc["grid"] = json!({"inBack": d.b("grid.inBack"), "color": d.fields.get("grid.color").cloned().unwrap_or(json!([200, 200, 200]))});
    for k in ["horizontal", "vertical", "subdivisions"] {
        number(&mut doc, "grid", k, &format!("grid.{k}"));
    }
    for k in ["marginColor", "columnColor", "bleedColor", "slugColor"] {
        if let Some(v) = d.fields.get(k) {
            doc[k] = v.clone();
        }
    }
    if let (Some(h), Some(v)) = (preferences_number(d, "pasteboard.h"), preferences_number(d, "pasteboard.v")) {
        doc["pasteboard"] = json!([h, v]);
    }
    if let Some(v) = d.fields.get("keyboardIncrement").and_then(Value::as_str).and_then(|s| parse_measure(s, Unit::Points).ok()) {
        doc["keyboardIncrement"] = json!(v.max(0.001));
    }
    if let Some(v) = d.n("kerningIncrement").filter(|v| v.is_finite()) {
        doc["kerningIncrement"] = json!(v.clamp(1.0, 1000.0));
    }
    doc["advancedType"] = json!({});
    for k in ["superscriptSize", "superscriptPosition", "subscriptSize", "subscriptPosition"] {
        number(&mut doc, "advancedType", k, &format!("adv.{k}"));
    }
    doc["overprintBlack"] = json!(d.b("overprintBlack"));
    doc["glyphFallback"] = json!(d.b("glyphFallback"));
    // Compose Using belongs to an open document; the draft has none without one.
    if let Some(using) = d.fields.get("composeUsing").filter(|v| v.is_string()) {
        doc["composeUsing"] = using.clone();
    }
    match doc {
        Value::Object(doc) => doc,
        _ => Map::new(),
    }
}

/// The Preferences fields that hold the new-document default `key` (one of `DOCUMENT_DEFAULT_KEYS`), each with the
/// member of the key's value it sets: a name in an object, an index in the pasteboard's `[h, v]`, or none for the
/// whole value.
fn preferences_default_fields(key: &str) -> Vec<(String, Option<Value>)> {
    let members =
        |prefix: &str, names: &[&str]| -> Vec<(String, Option<Value>)> { names.iter().map(|&n| (format!("{prefix}{n}"), Some(json!(n)))).collect() };
    match key {
        "baselineGrid" => members("bg.", &["start", "increment", "relativeTo", "viewThreshold", "color"]),
        "grid" => members("grid.", &["horizontal", "vertical", "subdivisions", "inBack", "color"]),
        "advancedType" => members("adv.", &["superscriptSize", "superscriptPosition", "subscriptSize", "subscriptPosition"]),
        "pasteboard" => vec![("pasteboard.h".to_owned(), Some(json!(0))), ("pasteboard.v".to_owned(), Some(json!(1)))],
        _ => vec![(key.to_owned(), None)],
    }
}

/// The number the Preferences field `field` of the draft `d` sets, as OK saves it (clamped, a spacing only when more
/// than 0), or None when `field` is not one of the numeric document settings or its text doesn't read.
fn preferences_number(d: &Dialog, field: &str) -> Option<Value> {
    let measure = d.m(field).filter(|v| v.is_finite());
    let number = d.n(field).filter(|v| v.is_finite());
    match field {
        "bg.start" | "pasteboard.h" | "pasteboard.v" => measure.map(|v| json!(v.max(0.0))),
        "bg.increment" | "grid.horizontal" | "grid.vertical" => measure.filter(|v| *v > 0.0).map(|v| json!(v)),
        "bg.viewThreshold" => number.map(|v| json!((v / 100.0).clamp(0.05, 40.0))),
        "grid.subdivisions" => number.map(|v| json!(v.clamp(1.0, 100.0) as u32)),
        "adv.superscriptSize" | "adv.subscriptSize" => number.map(|v| json!(v.clamp(1.0, 200.0))),
        "adv.superscriptPosition" | "adv.subscriptPosition" => number.map(|v| json!(v.clamp(-500.0, 500.0))),
        _ => None,
    }
}

/// The value the changed Preferences field `field` of the draft `d` saves: a numeric one read as OK reads it, or an
/// error naming the field when its text doesn't read; any other as the draft holds it, for `prefs.set` to check.
fn preferences_member(d: &Dialog, field: &str) -> Result<Value, String> {
    let label = match field {
        "bg.start" => "Start:",
        "bg.increment" => "Increment Every:",
        "bg.viewThreshold" => "View Threshold:",
        "grid.horizontal" => "Horizontal Gridline Every:",
        "grid.vertical" => "Vertical Gridline Every:",
        "grid.subdivisions" => "Subdivisions:",
        "adv.superscriptSize" => "Superscript Size:",
        "adv.superscriptPosition" => "Superscript Position:",
        "adv.subscriptSize" => "Subscript Size:",
        "adv.subscriptPosition" => "Subscript Position:",
        "pasteboard.h" => "Horizontal Margins:",
        "pasteboard.v" => "Vertical Margins:",
        _ => return Ok(d.fields.get(field).cloned().unwrap_or(Value::Null)),
    };
    preferences_number(d, field).ok_or_else(|| match field {
        "bg.increment" | "grid.horizontal" | "grid.vertical" => format!("{label} `{}` is not a measurement more than 0", d.s(field)),
        "bg.start" | "pasteboard.h" | "pasteboard.v" => format!("{label} `{}` is not a measurement", d.s(field)),
        _ => format!("{label} `{}` is not a number", d.s(field)),
    })
}

/// Preferences with no document open: the `documentDefaults` OK saves (Units & Increments go in `defaultUnits`).
/// A field counts only when the draft holds it and it differs from the text the window opened with, so a draft
/// from `ui.dialog.open` that names some fields leaves the rest as saved, and a measure shown in other units than
/// points isn't read back a hair off and kept. On a page Reset Section put back, the fields are compared with the
/// factory texts instead, and a setting none of them changed goes back to the factory value. A changed field that
/// doesn't read is an error naming it.
fn preferences_defaults(app: &mut DesignApp, d: &Dialog) -> Result<Map<String, Value>, String> {
    let opened = match d.fields.get("defaults.opened").filter(|v| v.is_object()) {
        Some(v) => v.clone(),
        None => app.session.execute("prefs.documentDefaults", &json!({})).unwrap_or_default(),
    };
    let factory = crate::menus::run::factory_document_preferences();
    let texts = |doc: &Value| {
        let mut f = json!({});
        crate::menus::run::document_preference_fields(&mut f, doc);
        f
    };
    let (opened_texts, factory_texts) = (texts(&opened), texts(&factory));
    let reset = |field: &str| preferences::SECTIONS.iter().any(|s| d.b(&preferences::reset_key(s.id)) && s.owns(field));
    let mut out = Map::new();
    for &key in DOCUMENT_DEFAULT_KEYS {
        let fields = preferences_default_fields(key);
        let is_reset = fields.iter().any(|(field, _)| reset(field));
        let (base, base_texts) = if is_reset { (&factory, &factory_texts) } else { (&opened, &opened_texts) };
        let changed: Vec<&(String, Option<Value>)> =
            fields.iter().filter(|(field, _)| d.fields.get(field).is_some_and(|v| base_texts.get(field) != Some(v))).collect();
        if changed.is_empty() {
            if is_reset {
                out.insert(key.to_owned(), Value::Null);
            }
            continue;
        }
        let mut value = match key {
            // The pasteboard is saved whole: the axis left as it was keeps its exact value.
            "pasteboard" => {
                base.get(key).filter(|v| v.as_array().is_some_and(|a| a.len() == 2)).or_else(|| factory.get(key)).cloned().unwrap_or_default()
            }
            // A reset group is saved whole, so members saved before the reset go.
            _ if is_reset => base.get(key).cloned().unwrap_or_default(),
            _ => json!({}),
        };
        for (field, member) in changed {
            let v = preferences_member(d, field)?;
            match member {
                Some(Value::String(name)) => value[name.as_str()] = v,
                Some(Value::Number(i)) => {
                    if let Some(slot) = i.as_u64().and_then(|i| value.get_mut(i as usize)) {
                        *slot = v;
                    }
                }
                _ => value = v,
            }
        }
        out.insert(key.to_owned(), value);
    }
    Ok(out)
}

/// Keeps Preferences open on the refusal `e`, shown in its status line and the app's, with nothing changed.
fn refuse_preferences(app: &mut DesignApp, mut d: Dialog, e: String) -> Result<Value, String> {
    d.fields.insert("status".into(), json!(e));
    app.status(e.clone());
    app.ui.dialog = Some(d);
    Err(e)
}

/// Preferences with no document open: the Units & Increments new documents start with, as
/// `prefs.set`'s `defaultUnits` (None with a document open). An increment that doesn't read is an
/// error naming the field.
fn default_units_of(d: &Dialog) -> Result<Option<Value>, String> {
    if !d.b("defaults") {
        return Ok(None);
    }
    let mut du = json!({});
    for k in ["horizontalUnits", "verticalUnits", "rulerOrigin"] {
        if let Some(v) = d.fields.get(k).filter(|v| v.is_string()) {
            du[k] = v.clone();
        }
    }
    if let Some(t) = d.fields.get("keyboardIncrement").and_then(Value::as_str) {
        du["keyboardIncrement"] = json!(parse_measure(t, Unit::Points).map_err(|_| format!("Cursor Key: `{t}` is not a measurement"))?);
    }
    if let Some(v) = d.fields.get("kerningIncrement").filter(|v| !v.is_null()) {
        let n = d.n("kerningIncrement").filter(|v| v.is_finite());
        du["kerningIncrement"] = json!(n.ok_or_else(|| format!("Kerning/Tracking: `{}` is not a number", v.as_str().unwrap_or_default()))?);
    }
    Ok(Some(du))
}

/// "Paragraph Style n" / "Character Style n": the first name no style has.
fn next_style_name(styles: &designcraft_doc::Styles, para: bool) -> String {
    let (base, count) = if para { ("Paragraph Style", styles.paragraph.len()) } else { ("Character Style", styles.character.len()) };
    let taken = |n: &str| if para { styles.para(n).is_some() } else { styles.char_style(n).is_some() };
    // Among count + 1 numbers at least one is free.
    (1..=count + 1).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_else(|| format!("{base} {}", count + 1))
}

/// Paragraph or Character Style Options for an existing style (a double-click on it in the styles
/// panel, or Edit in its menu). [None] and [No Paragraph Style] have no options.
pub fn open_style_options(app: &mut DesignApp, para: bool, name: &str) {
    if name == if para { designcraft_doc::NO_PARA_STYLE } else { designcraft_doc::NO_CHAR_STYLE } {
        return;
    }
    let id = if para { "paragraphStyleOptions" } else { "characterStyleOptions" };
    app.ui.dialog = Some(Dialog::new(id, json!({"name": name, "preview": app.ui.style_preview})));
}

/// New Paragraph Style… / New Character Style…: the style options for a style made on OK, named
/// with the next free "Paragraph Style n" / "Character Style n".
pub fn open_new_style(app: &mut DesignApp, para: bool) {
    let Some(st) = app.session.active() else { return };
    let name = next_style_name(&st.doc.styles, para);
    let has_text = st.selection.text.is_some();
    let (bp, bc) = st.doc.styles.resolve_para_style(designcraft_doc::NO_PARA_STYLE);
    let id = if para { "paragraphStyleOptions" } else { "characterStyleOptions" };
    let mut fields = json!({"new": true, "rename": name});
    // New Paragraph Style with text selected starts from it, as InDesign's: Based On [No Paragraph
    // Style] and every setting of the text that differs, applied to the selection on OK.
    if para
        && has_text
        && let Some(sel) = app.session.execute("type.selectionAttrs", &json!({})).ok().filter(|v| !v.is_null())
    {
        for (prefix, now, base) in
            [("p.", &sel["para"], serde_json::to_value(bp).unwrap_or_default()), ("c.", &sel["chars"], serde_json::to_value(bc).unwrap_or_default())]
        {
            for (k, v) in now.as_object().into_iter().flatten() {
                if !v.is_null() && base.get(k) != Some(v) && base.get(k).is_some() {
                    fields[format!("{prefix}{k}")] = v.clone();
                }
            }
        }
        fields["apply"] = json!(true);
    }
    // New Character Style with text selected starts from what the text has of its own over its
    // paragraph ("[None] + Bold + color"), applied to the selection on OK, as InDesign's.
    if !para
        && has_text
        && let Some(sel) = app.session.execute("type.selectionAttrs", &json!({})).ok().filter(|v| !v.is_null())
    {
        for (k, v) in sel["ownChars"].as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
            fields[format!("c.{k}")] = v.clone();
        }
        fields["apply"] = json!(true);
    }
    app.ui.dialog = Some(Dialog::new(id, fields));
}

/// An attribute's name as Style Settings shows it: the field's label where the name reads poorly.
pub(crate) fn setting_label(lang: &str, key: &str) -> String {
    match key {
        "hScale" => crate::i18n::tr(lang, "Horizontal Scale:").trim_end_matches([':', '：']).to_string(),
        "vScale" => crate::i18n::tr(lang, "Vertical Scale:").trim_end_matches([':', '：']).to_string(),
        "capitalization" => crate::i18n::tr(lang, "Case:").trim_end_matches([':', '：']).to_string(),
        "otfFeatures" => crate::i18n::tr(lang, "OpenType Features").to_string(),
        _ => crate::i18n::tr(lang, &humanize(key)).to_string(),
    }
}

/// An attribute value as Style Settings shows it.
pub(crate) fn setting_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |x| format!("{}", (x * 1000.0).round() / 1000.0)),
        Value::Bool(b) => if *b { "on" } else { "off" }.into(),
        Value::Array(a) => a.iter().map(setting_text).collect::<Vec<_>>().join(", "),
        Value::Object(o) => o.get("value").or_else(|| o.get("kind")).map(setting_text).unwrap_or_default(),
        Value::Null => String::new(),
    }
}

/// Where the character sections of the style options dialogs get the values they show: `base`
/// holds them by attribute name (resolved values for a paragraph style; for a character style the
/// attributes it sets, the others absent). `sparse` (a character style) lets a field be blank:
/// emptying it, or picking the blank entry, unsets the attribute.
pub(crate) struct CharFields<'a> {
    base: &'a Value,
    sparse: bool,
}

impl CharFields<'_> {
    /// The value shown for attribute `key`: the dialog's edit, else the base value.
    fn get(&self, d: &Dialog, key: &str) -> Value {
        d.fields.get(&format!("c.{key}")).cloned().unwrap_or_else(|| self.base.get(key).cloned().unwrap_or(Value::Null))
    }
    fn set(&self, d: &mut Dialog, key: &str, v: Value) {
        d.fields.insert(format!("c.{key}"), v);
    }
}

const RULES: [(&str, &str); 2] = [("ruleAbove", "Rule Above"), ("ruleBelow", "Rule Below")];

/// The paragraph attributes of the Justification controls.
pub const JUSTIFY_ATTRS: [&str; 15] = [
    "wordSpaceMin",
    "wordSpaceDesired",
    "wordSpaceMax",
    "letterSpaceMin",
    "letterSpaceDesired",
    "letterSpaceMax",
    "glyphScaleMin",
    "glyphScaleDesired",
    "glyphScaleMax",
    "autoLeading",
    "singleWordJustify",
    "composer",
    "worldReady",
    "kashidas",
    "koreanCharBreaks",
];

/// The spacing rows of the Justification controls: (label, attribute stem, allowed percent range).
const JUSTIFY_ROWS: [(&str, &str, (f64, f64)); 3] = [
    ("Word Spacing", "wordSpace", (0.0, 1000.0)),
    ("Letter Spacing", "letterSpace", (-100.0, 500.0)),
    ("Glyph Scaling", "glyphScale", (50.0, 200.0)),
];

/// The allowed Auto Leading, in percent of the type size.
const AUTO_LEADING_RANGE: (f64, f64) = (0.0, 500.0);

/// The Single Word Justification choices: (attribute value, label).
const SINGLE_WORD_CHOICES: [(&str, &str); 4] =
    [("left", "Align Left"), ("center", "Align Center"), ("right", "Align Right"), ("fullyJustified", "Full Justify")];

/// Checks the edited spacing values: each within its range, and minimum ≤ desired ≤ maximum
/// (values left mixed are not compared); an edited Auto Leading within its range, and an edited
/// Single Word Justification one of its choices.
fn check_justification(d: &Dialog, prefix: &str, current: &Value) -> Result<(), String> {
    if let Some(v) = d.fields.get(&format!("{prefix}autoLeading")) {
        let (lo, hi) = AUTO_LEADING_RANGE;
        let pct = v.as_f64().map(|x| x * 100.0).filter(|x| x.is_finite()).ok_or("Justification: Auto Leading is not a number")?;
        if !(lo..=hi).contains(&pct) {
            return Err(format!("Justification: Auto Leading must be between {lo}% and {hi}%"));
        }
    }
    if let Some(v) = d.fields.get(&format!("{prefix}singleWordJustify"))
        && !SINGLE_WORD_CHOICES.iter().any(|(k, _)| v.as_str() == Some(k))
    {
        return Err(format!("Justification: Single Word Justification cannot be {v}"));
    }
    for (label, stem, (lo, hi)) in JUSTIFY_ROWS {
        let mut edited = false;
        let mut known = Vec::new();
        for suffix in ["Min", "Desired", "Max"] {
            let key = format!("{stem}{suffix}");
            let v = match d.fields.get(&format!("{prefix}{key}")) {
                Some(v) => {
                    edited = true;
                    let pct =
                        v.as_f64().map(|x| x * 100.0).filter(|x| x.is_finite()).ok_or_else(|| format!("Justification: {label} is not a number"))?;
                    // The fields show whole percents; compare what was shown.
                    if pct.round() < lo || pct.round() > hi {
                        return Err(format!("Justification: {label} must be between {lo}% and {hi}%"));
                    }
                    Some(pct)
                }
                None => current[key.as_str()].as_f64().map(|x| x * 100.0),
            };
            known.extend(v);
        }
        if edited && known.windows(2).any(|w| w[0] > w[1] + 1e-9) {
            return Err(format!("Justification: {label} needs Minimum ≤ Desired ≤ Maximum"));
        }
    }
    Ok(())
}

/// Paragraph attributes the Hyphenation Settings dialog sets.
pub const HYPH_ATTRS: [&str; 10] = [
    "hyphenate",
    "hyphMinWord",
    "hyphAfterFirst",
    "hyphBeforeLast",
    "hyphLimit",
    "hyphZone",
    "hyphWeight",
    "hyphCapitalized",
    "hyphLastWord",
    "hyphAcrossColumn",
];

/// The Hyphenation dialog's edits, as `type.para` attrs.
fn hyphenation_edits(d: &Dialog) -> Map<String, Value> {
    HYPH_ATTRS.iter().filter_map(|k| d.fields.get(*k).map(|v| (k.to_string(), v.clone()))).collect()
}

/// Preview on: the edits show on the page (redone when a field changes) without an undo step;
/// off, the paragraphs go back.
fn hyphenation_preview(app: &mut DesignApp, d: &mut Dialog) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            if d.fields.get("status").and_then(Value::as_str) == Some(PREVIEW_IN_OTHER_DOCUMENT) {
                d.fields.remove("status");
            }
        }
        clear_preview_replaced(d);
        return;
    }
    let params = json!({"attrs": hyphenation_edits(d)});
    if preview_in_other_document(app, d) || shown.as_ref() == Some(&params) {
        return;
    }
    // Refused settings are tried again only once their reason is gone from the status line
    // (another document's reason, or OK's, replaced it), so the reason shows again.
    if d.fields.get(PREVIEW_FAILED) == Some(&params)
        && d.fields.contains_key("status")
        && d.fields.get("status") == d.fields.get(PREVIEW_FAILED_STATUS)
    {
        return;
    }
    if shown.is_none()
        && let Err(e) = app.session.begin_interaction("Hyphenation")
    {
        d.fields.insert("status".into(), json!(e.to_string()));
        return;
    }
    if shown.is_none() {
        record_preview_owner(app, d);
    }
    match app.session.preview("type.para", params.clone()) {
        Ok(_) => {
            d.fields.remove("status");
            d.fields.remove(PREVIEW_FAILED);
            d.fields.remove(PREVIEW_FAILED_STATUS);
            d.fields.insert(PREVIEWED.into(), params);
        }
        // Rejected settings: the paragraphs go back, and the reason shows until they change.
        Err(e) => {
            take_off_dialog_preview(app, d);
            d.fields.insert("status".into(), json!(e.to_string()));
            d.fields.insert(PREVIEW_FAILED_STATUS.into(), json!(e.to_string()));
            d.fields.insert(PREVIEW_FAILED.into(), params);
        }
    }
}

/// The hyphenation settings a preview was refused for (not tried again until they change, or until
/// the status line no longer shows the reason they were refused with).
const PREVIEW_FAILED: &str = "previewFailed";

/// The reason the preview of [`PREVIEW_FAILED`]'s settings was refused with.
const PREVIEW_FAILED_STATUS: &str = "previewFailedStatus";

/// The rule fields edited in the dialog, as `type.para` attrs: `{ruleAbove?: {…}, ruleBelow?: {…}}`.
fn rule_edits(d: &Dialog, prefix: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for (which, _) in RULES {
        let edited = format!("{prefix}{which}.");
        let fields: Map<String, Value> = d.fields.iter().filter_map(|(k, v)| k.strip_prefix(&edited).map(|f| (f.to_string(), v.clone()))).collect();
        if !fields.is_empty() {
            out.insert(which.into(), Value::Object(fields));
        }
    }
    out
}

/// The built-in stroke types a paragraph rule can have (Paragraph Rules › Type).
fn rule_types() -> Vec<designcraft_doc::StrokeType> {
    use designcraft_doc::StrokeType as T;
    vec![
        T::Solid,
        T::ThickThick,
        T::ThickThin,
        T::ThickThinThick,
        T::ThinThick,
        T::ThinThickThin,
        T::ThinThin,
        T::Dashed { pattern: vec![12.0, 4.0] },
        T::Dotted,
        T::Hashed,
        T::Wavy,
    ]
}

/// The Style menu's entry for the marks the user defines (not a numbering style).
pub(super) const CUSTOM_MARKS: &str = "custom";

/// Custom marks in the Footnote Options dialog's fields, in order, the ones without text left
/// out, each cut to [`MAX_MARK_CHARS`](designcraft_doc::MAX_MARK_CHARS) characters: the command
/// takes no more, and the dialog has closed by then.
pub(super) fn dialog_marks(d: &Dialog) -> Vec<designcraft_doc::NoteMark> {
    let n = d.n("markCount").unwrap_or(0.0).clamp(0.0, designcraft_doc::MAX_CUSTOM_MARKS as f64) as usize;
    (0..n)
        .map(|i| {
            let style = d.s(&format!("mark.{i}.charStyle"));
            designcraft_doc::NoteMark {
                text: d.s(&format!("mark.{i}.text")).chars().take(designcraft_doc::MAX_MARK_CHARS).collect(),
                char_style: if style.is_empty() { designcraft_doc::NO_CHAR_STYLE.into() } else { style },
            }
        })
        .filter(|m| !m.text.is_empty())
        .collect()
}

/// The first footnotes' marks as they will read: from Start At, counting on as the footnotes do.
pub(super) fn marks_preview(d: &Dialog) -> Vec<String> {
    let after = serde_json::from_value(json!(d.s("marksAfter"))).unwrap_or_default();
    let marks = designcraft_doc::CustomMarks { marks: dialog_marks(d), after };
    let start = d.n("startAt").unwrap_or(1.0).max(0.0) as u32;
    (0..8u32).filter_map(|k| marks.mark(start.saturating_add(k)).map(|(m, _)| m)).collect()
}

/// Marks whose character style is gone (deleted since), or has a name longer than a mark takes,
/// show and save with none of their own: on the page they already have none, and
/// `footnote.options` refuses such a style once the marks change, after the dialog has closed.
pub(super) fn drop_unusable_mark_styles(app: &DesignApp, d: &mut Dialog) {
    let n = d.n("markCount").unwrap_or(0.0).clamp(0.0, designcraft_doc::MAX_CUSTOM_MARKS as f64) as usize;
    let Some(doc) = app.session.active().map(|st| &st.doc) else { return };
    for i in 0..n {
        let key = format!("mark.{i}.charStyle");
        let style = d.s(&key);
        if style.is_empty() || style == designcraft_doc::NO_CHAR_STYLE {
            continue;
        }
        if style.chars().count() > designcraft_doc::MAX_MARK_STYLE_CHARS || doc.styles.char_style(&style).is_none() {
            d.fields.insert(key, json!(designcraft_doc::NO_CHAR_STYLE));
        }
    }
}

/// Footnote Options › Custom › Add Mark: an empty row at the end (at most [`MAX_CUSTOM_MARKS`]).
///
/// [`MAX_CUSTOM_MARKS`]: designcraft_doc::MAX_CUSTOM_MARKS
pub(super) fn add_mark_row(d: &mut Dialog) {
    let n = d.n("markCount").unwrap_or(0.0).clamp(0.0, designcraft_doc::MAX_CUSTOM_MARKS as f64) as usize;
    if n >= designcraft_doc::MAX_CUSTOM_MARKS {
        return;
    }
    d.fields.insert(format!("mark.{n}.text"), json!(""));
    d.fields.insert(format!("mark.{n}.charStyle"), json!(designcraft_doc::NO_CHAR_STYLE));
    d.fields.insert("markCount".into(), json!(n + 1));
}

/// Footnote Options › Custom › −: row `r` goes and the later rows move up one.
pub(super) fn remove_mark_row(d: &mut Dialog, r: usize) {
    let n = d.n("markCount").unwrap_or(0.0).clamp(0.0, designcraft_doc::MAX_CUSTOM_MARKS as f64) as usize;
    if r >= n {
        return;
    }
    for i in r..n - 1 {
        for f in ["text", "charStyle"] {
            let next = d.fields.get(&format!("mark.{}.{f}", i + 1)).cloned().unwrap_or(Value::Null);
            d.fields.insert(format!("mark.{i}.{f}"), next);
        }
    }
    for f in ["text", "charStyle"] {
        d.fields.remove(&format!("mark.{}.{f}", n - 1));
    }
    d.fields.insert("markCount".into(), json!(n - 1));
}

/// One parameter of a command, parsed from its params documentation
/// (`{name, type?: a|b|c, count?, flag?: bool, …}`).
#[derive(Clone, Debug, PartialEq)]
pub struct CommandField {
    pub key: String,
    pub optional: bool,
    /// Enumerated values (`a|b|c`).
    pub choices: Vec<String>,
    pub boolean: bool,
    /// The documented value spec (shown as a hint).
    pub hint: String,
}

fn brace_span(doc: &str) -> Option<(usize, usize)> {
    let start = doc.find('{')?;
    let mut depth = 0i32;
    let mut end = doc.len();
    for (i, c) in doc.get(start..)?.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth -= 1;
                if depth == 0 {
                    end = start.saturating_add(i);
                    break;
                }
            }
            _ => {}
        }
    }
    Some((start, end))
}

/// Parameters of a command from its documentation string: the top-level keys of the first `{…}`.
pub fn command_fields(doc: &str) -> Vec<CommandField> {
    let Some((start, end)) = brace_span(doc) else { return vec![] };
    let Some(body) = doc.get(start.saturating_add(1)..end) else { return vec![] };
    let mut parts = Vec::new();
    let (mut depth, mut from) = (0i32, 0usize);
    for (i, c) in body.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&body[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[from..]);
    let ident = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit());
    let mut out = Vec::new();
    for part in parts {
        // `key`, `key?`, `key: spec` or `key (spec)`: the key is the leading word.
        let part = part.trim();
        let k_end = part.find(|c: char| c.is_whitespace() || c == ':' || c == '(').unwrap_or(part.len());
        let (k, rest) = part.split_at(k_end);
        let rest = rest.trim_start();
        let spec = match rest.strip_prefix(':') {
            Some(v) => v.trim(),
            None => rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).unwrap_or(rest).trim(),
        };
        let optional = k.ends_with('?');
        let key = k.trim_end_matches('?');
        if !ident(key) || out.iter().any(|f: &CommandField| f.key == key) {
            continue;
        }
        let word = spec.split_whitespace().next().unwrap_or("");
        let choices: Vec<String> =
            // `name|index` says how the value may be written, not what it is: a layout, a page or a style named in a text field.
            if word.contains('|') && word.split('|').all(ident) && !matches!(word, "name|index" | "index|name") {
                word.split('|').map(str::to_string).collect()
            } else {
                vec![]
            };
        let boolean = spec.starts_with("bool") || spec.starts_with("true|false") || spec.starts_with("true") && spec.len() <= 5;
        out.push(CommandField {
            key: key.into(),
            optional,
            choices: if boolean { vec![] } else { choices },
            boolean,
            hint: spec.trim_start_matches(['|', ' ']).into(),
        });
    }
    out
}

/// Parameters of a `cmd:` dialog: uses the second `{…}` form when `layout.pages.move` is opened for a page group.
pub(crate) fn dialog_command_fields(command: &str, d: &Dialog, doc: &str) -> Vec<CommandField> {
    if command == "layout.pages.move"
        && d.fields.contains_key("pages")
        && let Some((_, first_end)) = brace_span(doc)
        && let Some(rest) = doc.get(first_end.saturating_add(1)..)
    {
        let alt = command_fields(rest);
        if !alt.is_empty() {
            return alt;
        }
    }
    command_fields(doc)
}

fn humanize(key: &str) -> String {
    let mut s = String::new();
    for (i, c) in key.chars().enumerate() {
        if i == 0 {
            s.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            s.push(' ');
            s.extend(c.to_lowercase());
        } else {
            s.push(c);
        }
    }
    s
}

/// Alternate Layout Options: the size fields start at the layout's first page's size (`sizeWas`),
/// and one left as it was isn't sent: it would resize every page of the layout to it.
fn drop_unchanged_size(d: &Dialog, p: &mut Map<String, Value>) {
    let num = |v: Option<&Value>| match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    let was = d.fields.get("sizeWas").and_then(Value::as_array);
    for (k, key) in ["width", "height"].into_iter().enumerate() {
        let before = num(was.and_then(|a| a.get(k)));
        if num(p.get(key)).zip(before).is_some_and(|(now, before)| (now - before).abs() < 1e-6) {
            p.remove(key);
        }
    }
}

const STEP_AND_REPEAT: &str = "cmd:edit.stepAndRepeat";
pub(crate) const CORNER_OPTIONS: &str = "cmd:object.cornerOptions";
const TOC: &str = "cmd:toc.generate";

/// One included style of the Table of Contents dialog, as `toc.generate` takes it, with the
/// separator in the dialog's notation (`^t` a tab).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct TocRow {
    style: String,
    level: u8,
    entry_style: String,
    page_number: String,
    separator: String,
    /// Character styles of the page number and the separator; "" is [None].
    page_number_style: String,
    separator_style: String,
    sort: bool,
}

fn toc_separator_shown(s: &str) -> String {
    designcraft_doc::story::toc_separator_notation(s)
}

fn toc_separator_typed(s: &str) -> String {
    designcraft_doc::story::toc_separator_text(s)
}

/// Appends the special-character `code` (such as `^y`) to the separator field's notation. A
/// trailing unescaped caret is a literal caret: it's escaped first, so it doesn't swallow the code.
fn toc_separator_append(field: &mut String, code: &str) {
    if field.chars().rev().take_while(|&c| c == '^').count() % 2 == 1 {
        field.push('^');
    }
    field.push_str(code);
}

fn toc_rows(d: &Dialog) -> Vec<TocRow> {
    d.fields.get("included").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// The dialog's rows for TOC `entries`, each with its own page number position.
fn toc_rows_of(entries: &[designcraft_doc::TocEntry]) -> Vec<TocRow> {
    entries
        .iter()
        .map(|e| TocRow {
            style: e.style.clone(),
            level: e.level,
            entry_style: e.entry_style.clone().unwrap_or_default(),
            page_number: match e.page_number {
                designcraft_doc::TocPageNumber::None => "none",
                designcraft_doc::TocPageNumber::Before => "before",
                _ => "after",
            }
            .into(),
            separator: toc_separator_shown(e.separator.as_deref().unwrap_or("\t")),
            page_number_style: e.page_number_style.clone().unwrap_or_default(),
            separator_style: e.separator_style.clone().unwrap_or_default(),
            sort: e.sort,
        })
        .collect()
}

/// The table of contents the selection is in, else the document's first one.
fn toc_in_view(st: &designcraft_engine::DocState) -> Option<&designcraft_doc::Toc> {
    let d = &st.doc;
    d.toc_at(&st.selection).and_then(|i| d.tocs.get(i)).or_else(|| d.tocs.iter().find(|t| d.story(t.story).is_some()))
}

/// Layout › Table of Contents…: prefilled from the table of contents the selection is in, else the document's first one.
pub fn open_toc(app: &mut DesignApp) {
    let Some(st) = app.session.active() else { return };
    let d = &st.doc;
    let styles: Vec<&str> = d.styles.paragraph.iter().map(|p| p.name.as_str()).filter(|n| *n != designcraft_doc::NO_PARA_STYLE).collect();
    let char_styles: Vec<&str> = d.styles.character.iter().map(|c| c.name.as_str()).filter(|n| *n != designcraft_doc::NO_CHAR_STYLE).collect();
    let toc = toc_in_view(st);
    let rows: Vec<TocRow> = toc.map(|t| toc_rows_of(&t.entries)).unwrap_or_default();
    let saved = toc.and_then(|t| t.style.clone()).filter(|n| d.toc_styles.iter().any(|s| s.name == *n));
    let mut fields = json!({
        "scope": toc.map_or(designcraft_doc::TocScope::CurrentDocument, |t| t.scope),
        "localStyles": styles,
        "_sourceScope": "currentDocument",
        "title": toc.map_or("Contents", |t| t.title.as_str()),
        "titleStyle": toc.and_then(|t| t.title_style.clone()).unwrap_or_default(),
        "included": rows,
        "selected": 0,
        "styles": styles,
        "charStyles": char_styles,
        "hasToc": toc.is_some(),
        "replace": toc.is_some(),
        "createBookmarks": toc.is_none_or(|t| t.create_bookmarks),
        "pageNumbers": toc.is_none_or(|t| t.page_numbers),
        "tocStyle": saved.unwrap_or_default(),
        "styleName": "",
    });
    if let Ok(info) = app.session.execute("toc.sourceStyles", &json!({})) {
        fields["bookAvailable"] = info["bookAvailable"].clone();
        fields["bookError"] = info["bookError"].clone();
    }
    let mut dialog = Dialog::new(TOC, fields);
    if dialog.s("scope") == "entireBook" {
        refresh_toc_sources(app, &mut dialog);
    }
    app.ui.dialog = Some(dialog);
}

/// Source style names come from the engine; output styles always belong to the destination.
fn refresh_toc_sources(app: &mut DesignApp, d: &mut Dialog) {
    d.fields.insert("_sourceScope".into(), json!(d.s("scope")));
    if d.s("scope") != "entireBook" {
        d.fields.insert("styles".into(), d.fields.get("localStyles").cloned().unwrap_or_else(|| json!([])));
        d.fields.remove("status");
        return;
    }
    match app.session.execute("toc.sourceStyles", &json!({"scope": "entireBook"})) {
        Ok(info) => {
            d.fields.insert("styles".into(), info["styles"].clone());
            d.fields.remove("status");
        }
        Err(e) => {
            d.fields.insert("styles".into(), json!([]));
            d.fields.insert("status".into(), json!(e.to_string()));
            d.announce_status = true;
        }
    }
}

/// Change the dialog's scope. Entire Book needs the active document to be in the open Book; when
/// it isn't, the scope stays and the status says why.
fn toc_set_scope(app: &mut DesignApp, d: &mut Dialog, scope: &str) {
    if toc_book_scope_refused(app, d, scope) {
        return;
    }
    d.fields.insert("scope".into(), json!(scope));
    d.fields.insert("other".into(), json!(""));
    refresh_toc_sources(app, d);
}

/// Whether `scope` is Entire Book while no open Book holds the document; the status then says why and nothing else
/// of the dialog changes.
fn toc_book_scope_refused(app: &mut DesignApp, d: &mut Dialog, scope: &str) -> bool {
    if scope != "entireBook" {
        return false;
    }
    // The Book may have become available, or stopped holding the document, since the dialog opened.
    if let Ok(info) = app.session.execute("toc.sourceStyles", &json!({})) {
        d.fields.insert("bookAvailable".into(), info["bookAvailable"].clone());
        d.fields.insert("bookError".into(), info["bookError"].clone());
    }
    if d.b("bookAvailable") {
        return false;
    }
    let why = d.s("bookError");
    let why = if why.is_empty() { "Entire Book needs an open Book that holds this document.".to_string() } else { why };
    d.fields.insert("status".into(), json!(why));
    d.announce_status = true;
    true
}

/// The saved TOC styles' names.
fn toc_style_names(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.toc_styles.iter().map(|t| t.name.clone()).collect()).unwrap_or_default()
}

/// Pick the saved TOC style `name` ("" is [Default]) in the dialog: a saved style's settings fill the form.
fn toc_pick_style(app: &mut DesignApp, d: &mut Dialog, name: &str) {
    let Some(st) = app.session.active() else { return };
    let style = st.doc.toc_styles.iter().find(|t| t.name == name).cloned();
    // A style of the Entire Book scope that can't be used here changes nothing: its settings and name would otherwise
    // make a Current Document table or be saved as a local copy.
    if let Some(t) = &style
        && toc_book_scope_refused(app, d, if t.scope == designcraft_doc::TocScope::EntireBook { "entireBook" } else { "currentDocument" })
    {
        return;
    }
    d.fields.insert("tocStyle".into(), json!(name));
    let Some(t) = style else { return };
    d.fields.insert("title".into(), json!(t.title));
    d.fields.insert("titleStyle".into(), json!(t.title_style.clone().unwrap_or_default()));
    d.fields.insert("included".into(), json!(toc_rows_of(&t.entries)));
    d.fields.insert("selected".into(), json!(0));
    d.fields.insert("createBookmarks".into(), json!(t.create_bookmarks));
    d.fields.insert("pageNumbers".into(), json!(t.page_numbers));
    // The style's scope, with the source styles of that scope. Entire Book needs the document in
    // the open Book, as when it is picked: otherwise the scope stays and the status says why.
    let scope = json!(t.scope);
    toc_set_scope(app, d, scope.as_str().unwrap_or("currentDocument"));
}

/// The dialog's TOC settings as `toc.style.save` takes them (without the name).
fn toc_settings_params(d: &Dialog) -> Value {
    let entries: Vec<Value> = toc_rows(d)
        .iter()
        .map(|r| {
            let mut e = json!({"style": r.style, "level": r.level, "separator": toc_separator_typed(&r.separator)});
            if !r.entry_style.is_empty() {
                e["entryStyle"] = json!(r.entry_style);
            }
            if !r.page_number.is_empty() {
                e["pageNumber"] = json!(r.page_number);
            }
            if !r.page_number_style.is_empty() {
                e["pageNumberStyle"] = json!(r.page_number_style);
            }
            if !r.separator_style.is_empty() {
                e["separatorStyle"] = json!(r.separator_style);
            }
            if r.sort && d.s("scope") != "entireBook" {
                e["sort"] = json!(true);
            }
            e
        })
        .collect();
    let scope = if d.s("scope") == "entireBook" { "entireBook" } else { "currentDocument" };
    // The table's or style's own setting, which the dialog has no control for; a form without it (a dialog confirmed over
    // the control channel) has page numbers.
    let page_numbers = d.fields.get("pageNumbers").and_then(Value::as_bool).unwrap_or(true);
    let mut p = json!({
        "scope": scope,
        "title": d.s("title"),
        "entries": entries,
        "pageNumbers": page_numbers,
        "createBookmarks": scope == "currentDocument" && d.b("createBookmarks"),
    });
    // An empty title style is sent too: it is the default, and must not fall back to a picked style's.
    p["titleStyle"] = json!(d.s("titleStyle"));
    p
}

/// The dialog's fields as `toc.generate` params. A new frame goes on the page in view.
fn toc_params(app: &DesignApp, d: &Dialog) -> Value {
    let mut p = toc_settings_params(d);
    p["replace"] = json!(d.b("replace"));
    let style = d.s("tocStyle");
    // A style deleted since it was picked is no longer one.
    if !style.is_empty() && toc_style_names(app).contains(&style) {
        p["style"] = json!(style);
    }
    if let Some(page) = crate::canvas::current_page(app) {
        p["page"] = json!(page + 1);
    }
    p
}

/// The params a previewing dialog shows on the page. Its interaction is open while it is set, until
/// a gesture replaces it: the field stays set then, so the update that finds the gesture over can
/// turn Preview off.
const PREVIEWED: &str = "_previewed";
/// The uid of the document a previewing dialog's preview is shown in.
pub(crate) const PREVIEW_DOC: &str = "_previewDoc";
/// The id of the interaction a previewing dialog's preview was begun in.
const PREVIEW_INTERACTION: &str = "_previewInteraction";

/// `edit.stepAndRepeat`'s params from the dialog: whole counts, offsets in the ruler units
/// (or any unit typed: "-0.75 in", "3p"). Empty fields are 1 copy and 1p0.
fn step_and_repeat_params(app: &DesignApp, d: &Dialog) -> Result<Value, String> {
    let (hu, vu) = app.session.active().map_or((Unit::Picas, Unit::Picas), |s| (s.doc.settings.horizontal_units, s.doc.settings.vertical_units));
    let invalid = |s: &str| format!("{}: {}", crate::i18n::tr(&app.ui.language, "Invalid value"), s.trim());
    // Fields not shown yet (a dialog confirmed over the control channel) take the defaults.
    let whole = |k: &str| {
        let s = d.s(k);
        if s.trim().is_empty() { Ok(1) } else { s.trim().parse::<u64>().map_err(|_| invalid(&s)) }
    };
    let measure = |k: &str, u: Unit| {
        let s = d.s(k);
        if s.trim().is_empty() {
            return Ok(12.0);
        }
        parse_measure(&s, u).ok().filter(|v| v.is_finite()).ok_or_else(|| invalid(&s))
    };
    let (dx, dy) = (measure("horizontal", hu)?, measure("vertical", vu)?);
    Ok(if d.b("grid") {
        json!({"rows": whole("rows")?, "columns": whole("columns")?, "dx": dx, "dy": dy})
    } else {
        json!({"count": whole("count")?, "dx": dx, "dy": dy})
    })
}

/// Preview on: the copies show on the page (redone when a field changes); off: they go.
fn step_and_repeat_preview(app: &mut DesignApp, d: &mut Dialog) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        clear_preview_replaced(d);
        return;
    }
    if preview_in_other_document(app, d) {
        return;
    }
    let params = match step_and_repeat_params(app, d) {
        Ok(p) => p,
        Err(e) => {
            d.fields.insert("status".into(), json!(e));
            return;
        }
    };
    if shown.as_ref() == Some(&params) {
        return;
    }
    if shown.is_none()
        && let Err(e) = app.session.begin_interaction("Step and Repeat")
    {
        d.fields.insert("status".into(), json!(e.to_string()));
        return;
    }
    if shown.is_none() {
        record_preview_owner(app, d);
    }
    match app.session.preview("edit.stepAndRepeat", params.clone()) {
        Ok(()) => d.fields.remove("status"),
        Err(e) => d.fields.insert("status".into(), json!(e.to_string())),
    };
    d.fields.insert(PREVIEWED.into(), params);
}

/// The corners of Object › Corner Options, in `object.cornerOptions` path order (top-left,
/// top-right, bottom-right, bottom-left), with the tip InDesign gives each.
const CORNERS: [(&str, &str); 4] = [("0", "Top Left:"), ("1", "Top Right:"), ("2", "Bottom Right:"), ("3", "Bottom Left:")];

/// The Corner Options dialog's fields from the first selected object's corners, once: each
/// corner's size (in the ruler units) and shape, linked when all four are the same.
fn seed_corner_options(app: &DesignApp, d: &mut Dialog) {
    use designcraft_geom::corners::Corner;
    let Some(st) = app.session.active() else { return };
    d.unit = st.doc.settings.horizontal_units;
    if d.fields.contains_key("_seeded") {
        return;
    }
    let corners: [Corner; 4] = st.selection.items.iter().find_map(|id| st.doc.item(*id)).map(|it| it.corners.corners).unwrap_or_default();
    for ((k, _), c) in CORNERS.iter().zip(corners) {
        d.fields.entry(format!("size{k}")).or_insert(json!(format_measure(c.size, d.unit)));
        d.fields.entry(format!("shape{k}")).or_insert(serde_json::to_value(c.shape).unwrap_or(json!("none")));
    }
    let first = corners[0];
    d.fields.entry("link").or_insert(json!(corners.iter().all(|c| *c == first)));
    d.fields.insert("_seed".into(), json!(corner_fields(d)));
    d.fields.insert("_seeded".into(), json!(true));
}

/// Each corner's size and shape fields, in `CORNERS` order.
fn corner_fields(d: &Dialog) -> Vec<(String, String)> {
    CORNERS.iter().map(|(k, _)| (d.s(&format!("size{k}")), d.s(&format!("shape{k}")))).collect()
}

/// The corners edited since the dialog opened: changed from the first object's, or set by a
/// linked edit (all four, even one that was already the value).
fn edited_corners(d: &Dialog) -> [bool; 4] {
    let touched: [bool; 4] = d.fields.get("_touched").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let seed: Vec<(String, String)> = d.fields.get("_seed").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let now = corner_fields(d);
    std::array::from_fn(|i| touched[i] || seed.get(i) != now.get(i))
}

/// Linked corners: a corner changed since the dialog last looked (size or shape, typed or set
/// over the control channel) is all four.
fn link_corners(d: &mut Dialog) {
    let now = corner_fields(d);
    let seen: Vec<(String, String)> = d.fields.get("_corners").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_else(|| now.clone());
    let mut now = now;
    let mut touched: [bool; 4] = d.fields.get("_touched").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    for (t, (a, b)) in touched.iter_mut().zip(now.iter().zip(&seen)) {
        *t |= a != b;
    }
    if d.b("link")
        && let Some(i) = now.iter().zip(&seen).position(|(a, b)| a != b)
        && let Some(changed) = now.get(i).cloned()
    {
        // The exact points go with the text they were shown as.
        let exact = CORNERS.get(i).and_then(|(k, _)| d.fields.get(&format!("_pt.size{k}")).cloned());
        for (k, _) in &CORNERS {
            d.fields.insert(format!("size{k}"), json!(changed.0));
            d.fields.insert(format!("shape{k}"), json!(changed.1));
            match &exact {
                Some(points) => d.fields.insert(format!("_pt.size{k}"), points.clone()),
                None => d.fields.remove(&format!("_pt.size{k}")),
            };
        }
        now = vec![changed; CORNERS.len()];
        touched = [true; 4];
    }
    d.fields.insert("_corners".into(), json!(now));
    d.fields.insert("_touched".into(), json!(touched));
}

/// `object.cornerOptions`' params from the dialog: the corners edited, the others null (each
/// selected object keeps its own). A size that does not parse, or a shape the dialog doesn't
/// offer, is an error to show.
fn corner_options_params(d: &Dialog) -> Result<Value, String> {
    use designcraft_geom::corners::CornerShape;
    let edited = edited_corners(d);
    let mut corners = Vec::with_capacity(CORNERS.len());
    for ((k, _), edited) in CORNERS.iter().zip(edited) {
        let key = format!("size{k}");
        let size =
            d.m(&key).filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(|| format!("Enter a valid corner size, e.g. 12 or 3 mm: {}", d.s(&key)))?;
        let shape: CornerShape = match d.fields.get(&format!("shape{k}")) {
            None => CornerShape::default(),
            Some(v) => serde_json::from_value(v.clone()).map_err(|_| format!("Choose a corner shape: {v} isn't one"))?,
        };
        corners.push(if edited { json!({"shape": shape, "size": size}) } else { Value::Null });
    }
    Ok(json!({"corners": corners}))
}

/// Preview on: the corners show on the frame (redone when a field changes); off: they go back.
fn corner_options_preview(app: &mut DesignApp, d: &mut Dialog) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        clear_preview_replaced(d);
        return;
    }
    let params = match corner_options_params(d) {
        Ok(p) => p,
        Err(e) => {
            d.fields.insert("status".into(), json!(e));
            return;
        }
    };
    if preview_in_other_document(app, d) || shown.as_ref() == Some(&params) {
        return;
    }
    if shown.is_none()
        && let Err(e) = app.session.begin_interaction("Corner Options")
    {
        d.fields.insert("status".into(), json!(e.to_string()));
        return;
    }
    if shown.is_none() {
        record_preview_owner(app, d);
    }
    match app.session.preview("object.cornerOptions", params.clone()) {
        Ok(()) => d.fields.remove("status"),
        Err(e) => d.fields.insert("status".into(), json!(e.to_string())),
    };
    d.fields.insert(PREVIEWED.into(), params);
}

/// `N` numbers from a dialog field holding a JSON array.
fn nums<const N: usize>(d: &Dialog, k: &str) -> Option<[f64; N]> {
    let a = d.fields.get(k)?.as_array()?;
    if a.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (o, v) in out.iter_mut().zip(a) {
        *o = v.as_f64().filter(|x| x.is_finite())?;
    }
    Some(out)
}

#[cfg(test)]
mod tests;

/// The Color Picker's components: the one picked runs along the slider, the other two of its
/// space across the field (InDesign's, as Photoshop's: R puts B across and G up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickComp {
    H,
    S,
    Br,
    L,
    A,
    Lb,
    R,
    G,
    Bl,
}

impl PickComp {
    const ALL: [PickComp; 9] =
        [PickComp::H, PickComp::S, PickComp::Br, PickComp::L, PickComp::A, PickComp::Lb, PickComp::R, PickComp::G, PickComp::Bl];

    fn key(self) -> &'static str {
        match self {
            PickComp::H => "h",
            PickComp::S => "s",
            PickComp::Br => "b",
            PickComp::L => "l",
            PickComp::A => "la",
            PickComp::Lb => "lb",
            PickComp::R => "r",
            PickComp::G => "g",
            PickComp::Bl => "bl",
        }
    }

    fn from_key(k: &str) -> PickComp {
        PickComp::ALL.into_iter().find(|c| c.key() == k).unwrap_or(PickComp::R)
    }
}

/// The colour the picker shows, in each of its spaces (HSB keeps its hue through greys).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Picked {
    pub rgb: [f32; 3],
    pub hsb: [f32; 3],
    pub lab: [f32; 3],
}

impl Picked {
    pub fn from_rgb(rgb: [f32; 3], hue: f32) -> Picked {
        let rgb = rgb.map(|v| v.clamp(0.0, 1.0));
        let c = designcraft_color::Color::Rgb { r: rgb[0], g: rgb[1], b: rgb[2] };
        let mut hsb = c.to_hsb();
        if hsb[1] <= 1e-4 || hsb[2] <= 1e-4 {
            hsb[0] = hue;
        }
        let l = designcraft_color::cms::lab::srgb_to_lab(rgb);
        Picked { rgb, hsb, lab: [l.l, l.a, l.b] }
    }

    fn from_hsb(hsb: [f32; 3]) -> Picked {
        let hsb = [hsb[0].rem_euclid(360.0), hsb[1].clamp(0.0, 1.0), hsb[2].clamp(0.0, 1.0)];
        let mut p = Picked::from_rgb(designcraft_color::Color::from_hsb(hsb[0], hsb[1], hsb[2]).to_rgb_uncalibrated(), hsb[0]);
        p.hsb = hsb;
        p
    }

    fn from_lab(lab: [f32; 3], hue: f32) -> Picked {
        let lab = [lab[0].clamp(0.0, 100.0), lab[1].clamp(-128.0, 127.0), lab[2].clamp(-128.0, 127.0)];
        let mut p = Picked::from_rgb(designcraft_color::cms::lab::lab_to_srgb(designcraft_color::cms::Lab::new(lab[0], lab[1], lab[2])), hue);
        p.lab = lab;
        p
    }

    pub fn hex(&self) -> String {
        let q = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", q(self.rgb[0]), q(self.rgb[1]), q(self.rgb[2]))
    }
}

/// The colour in the dialog's fields: `hex`, with the HSB hue and the Lab values kept while
/// they round-trip (`_hsb`, `_lab`).
fn picked_of(d: &Dialog) -> Picked {
    let mut rgb = designcraft_color::Color::from_hex(&d.s("hex")).map_or([0.0; 3], |c| c.to_rgb_uncalibrated());
    if let Some(raw) = nums::<3>(d, "rgb") {
        let raw = raw.map(|x| (x / 255.0) as f32);
        if Picked::from_rgb(raw, 0.0).hex() == Picked::from_rgb(rgb, 0.0).hex() {
            rgb = raw;
        }
    }
    let hue = nums::<3>(d, "_hsb").map_or(0.0, |h| h[0] as f32);
    let mut p = Picked::from_rgb(rgb, hue);
    // The exact values the picker last set, while they still give this colour.
    if let Some(h) = nums::<3>(d, "_hsb").map(|h| h.map(|v| v as f32))
        && Picked::from_hsb(h).hex() == p.hex()
    {
        p.hsb = h;
    }
    if let Some(l) = nums::<3>(d, "_lab").map(|l| l.map(|v| v as f32))
        && Picked::from_lab(l, p.hsb[0]).hex() == p.hex()
    {
        p.lab = l;
    }
    p
}

fn store_picked(d: &mut Dialog, p: &Picked) {
    d.fields.insert("edited".into(), json!(true));
    d.fields.insert("rgb".into(), json!(p.rgb.map(|x| x * 255.0)));
    d.fields.insert(
        "cmyk".into(),
        json!(
            designcraft_color::Color::Rgb { r: p.rgb[0], g: p.rgb[1], b: p.rgb[2] }
                .to_cmyk_managed(designcraft_color::cms::active_settings().intent)
                .map(|x| x * 100.0)
        ),
    );
    d.fields.insert("hex".into(), json!(p.hex()));
    d.fields.insert("_hsb".into(), json!(p.hsb));
    d.fields.insert("_lab".into(), json!(p.lab));
}

fn anchored_rel_to_str(r: designcraft_doc::anchored::AnchorRelative) -> &'static str {
    use designcraft_doc::anchored::AnchorRelative as R;
    match r {
        R::Anchor => "anchor",
        R::TextFrame => "textFrame",
        R::ColumnEdge => "columnEdge",
        R::PageMargin => "pageMargin",
        R::PageEdge => "pageEdge",
    }
}

fn anchored_align_to_str(a: designcraft_doc::anchored::AnchorAlign) -> &'static str {
    use designcraft_doc::anchored::AnchorAlign as A;
    match a {
        A::Left => "left",
        A::Center => "center",
        A::Right => "right",
    }
}

fn anchored_target_json(sel: designcraft_doc::AnchoredSel) -> Value {
    let mut v = json!({
        "story": sel.story.0,
        "index": sel.index,
    });
    if let Some(c) = sel.cell {
        v["table"] = json!(c.table);
        v["row"] = json!(c.row);
        v["col"] = json!(c.col);
    }
    v
}

fn populate_anchored_options_fields(d: &mut Dialog, sel: Option<designcraft_doc::AnchoredSel>, doc: &designcraft_doc::Document) {
    for k in ["_target", "_noTarget", "_originalParams", "status"] {
        d.fields.remove(k);
    }
    let Some(sel) = sel else {
        d.fields.insert("_noTarget".into(), json!(true));
        return;
    };
    let Some(obj) = sel.object(doc) else {
        d.fields.insert("_noTarget".into(), json!(true));
        return;
    };
    d.fields.insert("_target".into(), anchored_target_json(sel));
    d.fields.insert("_noTarget".into(), json!(false));
    match &obj.position {
        designcraft_doc::AnchorPosition::Inline { y_offset } => {
            d.fields.insert("position".into(), json!("inline"));
            d.fields.insert("yOffset".into(), json!(*y_offset));
        }
        designcraft_doc::AnchorPosition::AboveLine { align, space_before, space_after } => {
            d.fields.insert("position".into(), json!("aboveLine"));
            d.fields.insert("align".into(), json!(anchored_align_to_str(*align)));
            d.fields.insert("spaceBefore".into(), json!(*space_before));
            d.fields.insert("spaceAfter".into(), json!(*space_after));
        }
        designcraft_doc::AnchorPosition::Custom {
            x_relative,
            y_relative,
            x_offset,
            y_offset,
            object_point,
            ref_point,
            keep_within_column,
            spine_relative,
        } => {
            d.fields.insert("position".into(), json!("custom"));
            d.fields.insert("refPoint".into(), json!(*ref_point));
            d.fields.insert("objectPoint".into(), json!(*object_point));
            d.fields.insert("xRelative".into(), json!(anchored_rel_to_str(*x_relative)));
            d.fields.insert("yRelative".into(), json!(anchored_rel_to_str(*y_relative)));
            d.fields.insert("xOffset".into(), json!(*x_offset));
            d.fields.insert("yOffset".into(), json!(*y_offset));
            d.fields.insert("keepWithinColumn".into(), json!(*keep_within_column));
            d.fields.insert("spineRelative".into(), json!(*spine_relative));
        }
    }
    d.fields.insert("_originalParams".into(), anchored_options_params(d).unwrap_or(Value::Null));
}

fn current_anchored_target(app: &DesignApp) -> Option<designcraft_doc::AnchoredSel> {
    let st = app.session.active()?;
    if let Some(sel) = st.selection.anchored {
        return Some(sel);
    }
    None
}

pub fn open_anchored_options(app: &mut DesignApp) {
    let mut d = Dialog::new("anchoredOptions", Value::Null);
    d.fields.insert("preview".into(), json!(false));
    let sel = current_anchored_target(app);
    if let Some(st) = app.session.active() {
        populate_anchored_options_fields(&mut d, sel, &st.doc);
    } else {
        d.fields.insert("_noTarget".into(), json!(true));
    }
    app.ui.dialog = Some(d);
}

fn anchored_options_params(d: &Dialog) -> Result<Value, String> {
    if d.b("_noTarget") {
        return Err("No anchored object selected".into());
    }
    let Some(Value::Object(target)) = d.fields.get("_target") else {
        return Err("No anchored object selected".into());
    };
    let mut params = target.clone();
    let pos = d.s("position");
    params.insert("position".into(), json!(pos));
    match pos.as_str() {
        "inline" => {
            params.insert("yOffset".into(), json!(d.fields.get("yOffset").and_then(Value::as_f64).unwrap_or(0.0)));
        }
        "aboveLine" => {
            params.insert("align".into(), json!(d.s("align")));
            params.insert("spaceBefore".into(), json!(d.fields.get("spaceBefore").and_then(Value::as_f64).unwrap_or(0.0)));
            params.insert("spaceAfter".into(), json!(d.fields.get("spaceAfter").and_then(Value::as_f64).unwrap_or(0.0)));
        }
        _ => {
            params.insert("refPoint".into(), json!(d.fields.get("refPoint").and_then(Value::as_u64).unwrap_or(4)));
            if let Some(op) = d.fields.get("objectPoint").and_then(Value::as_u64) {
                params.insert("objectPoint".into(), json!(op));
            }
            params.insert("xRelative".into(), json!(d.s("xRelative")));
            params.insert("yRelative".into(), json!(d.s("yRelative")));
            params.insert("xOffset".into(), json!(d.fields.get("xOffset").and_then(Value::as_f64).unwrap_or(0.0)));
            params.insert("yOffset".into(), json!(d.fields.get("yOffset").and_then(Value::as_f64).unwrap_or(0.0)));
            params.insert("keepWithinColumn".into(), json!(d.b("keepWithinColumn")));
            params.insert("spineRelative".into(), json!(d.b("spineRelative")));
        }
    }
    Ok(Value::Object(params))
}

fn confirm_anchored_options(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let params = match anchored_options_params(&d) {
        Ok(p) => p,
        Err(e) => {
            app.status(e.clone());
            app.ui.dialog = Some(d);
            return Err(e);
        }
    };
    let r = app.run("anchored.options", params);
    if let Err(e) = &r {
        app.status(e.clone());
        app.ui.dialog = Some(d);
    }
    r
}

pub(crate) fn sync_anchored_options_selection(app: &mut DesignApp, d: &mut Dialog) {
    let sel = current_anchored_target(app);
    let sel_json = sel.map(anchored_target_json);
    let cur_json = d.fields.get("_target").cloned();
    let changed = match (&sel_json, &cur_json, d.b("_noTarget")) {
        (Some(new), Some(old), false) => new != old,
        (None, _, true) => false,
        _ => true,
    };
    if !changed {
        return;
    }
    // Revert any un-OK'd preview on the previous object before switching.
    let had_preview = d.fields.contains_key(PREVIEWED);
    let was_ours = had_preview
        && d.fields
            .get(PREVIEW_DOC)
            .and_then(Value::as_u64)
            .is_some_and(|uid| app.session.documents().iter().any(|st| st.uid == uid && is_preview_interaction(st, d)));
    if had_preview || d.fields.contains_key(PREVIEW_DOC) {
        end_dialog_preview(app, d);
    }
    if had_preview && !was_ours
        && let Some(orig) = d.fields.get("_originalParams").cloned()
        && orig.is_object()
    {
        let _ = app.run("anchored.options", orig);
    }
    if let Some(st) = app.session.active() {
        populate_anchored_options_fields(d, sel, &st.doc);
    } else {
        d.fields.remove("_target");
        d.fields.insert("_noTarget".into(), json!(true));
    }
}

pub(crate) fn anchored_options_preview(app: &mut DesignApp, d: &mut Dialog) {
    let shown = d.fields.get(PREVIEWED).cloned();
    if !d.b("preview") || d.b("_noTarget") {
        if shown.is_some() || d.fields.contains_key(PREVIEW_DOC) {
            end_dialog_preview(app, d);
            d.fields.remove("status");
        }
        clear_preview_replaced(d);
        return;
    }
    if preview_in_other_document(app, d) {
        return;
    }
    let params = match anchored_options_params(d) {
        Ok(p) => p,
        Err(e) => {
            if shown.is_some() {
                take_off_dialog_preview(app, d);
            }
            d.fields.insert("status".into(), json!(e));
            return;
        }
    };
    if shown.as_ref() == Some(&params) {
        return;
    }
    // Unchanged from original: no preview interaction or recompose needed.
    if d.fields.get("_originalParams") == Some(&params) {
        if shown.is_some() {
            take_off_dialog_preview(app, d);
        }
        return;
    }
    if shown.is_none() {
        if let Err(e) = app.session.begin_interaction("Anchored Object Options") {
            d.fields.insert("status".into(), json!(e.to_string()));
            return;
        }
        record_preview_owner(app, d);
    }
    match app.session.preview("anchored.options", params.clone()) {
        Ok(()) => {
            d.fields.remove("status");
        }
        Err(e) => {
            d.fields.insert("status".into(), json!(e.to_string()));
        }
    }
    d.fields.insert(PREVIEWED.into(), params);
}

fn reset_anchored_options_fields(d: &mut Dialog) {
    if let Some(Value::Object(orig)) = d.fields.get("_originalParams").cloned() {
        for (k, v) in orig {
            if !matches!(k.as_str(), "story" | "index" | "table" | "row" | "col") {
                d.fields.insert(k, v);
            }
        }
        d.fields.remove("status");
    }
}

fn apply_anchored_options(app: &mut DesignApp, d: &mut Dialog) {
    let params = match anchored_options_params(d) {
        Ok(p) => p,
        Err(e) => {
            d.fields.insert("status".into(), json!(e));
            return;
        }
    };
    if d.fields.contains_key(PREVIEWED) || d.fields.contains_key(PREVIEW_DOC) {
        take_off_dialog_preview(app, d);
    }
    match app.run("anchored.options", params.clone()) {
        Ok(_) => {
            d.fields.insert("_originalParams".into(), params);
            d.fields.remove("status");
        }
        Err(e) => {
            d.fields.insert("status".into(), json!(e));
        }
    }
}

fn show_anchored_options_window(app: &mut DesignApp, ctx: &egui::Context, enabled: bool) {
    let Some(mut d) = app.ui.dialog.take() else { return };
    sync_anchored_options_selection(app, &mut d);

    let mut open = true;
    let mut action: Option<bool> = None;
    let title = crate::i18n::tr(&app.ui.language, "Anchored Object Options").to_owned();

    if enabled && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        action = Some(false);
    }

    egui::Window::new(title)
        .id(egui::Id::unique("anchored_options_nonmodal"))
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .default_width(430.0)
        .show(ctx, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if d.b("_noTarget") {
                    ui.colored_label(egui::Color32::from_rgb(0xB4, 0x53, 0x09), "No anchored object selected");
                    ui.add_space(6.0);
                }
                ui.add_enabled_ui(!d.b("_noTarget"), |ui| {
                    let _ = draw_anchored_options(app, ui, &mut d);
                });
                let st = d.s("status");
                if !st.is_empty() {
                    ui.add_space(4.0);
                    ui.colored_label(egui::Color32::RED, st);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let mut preview = d.b("preview");
                    ui.add_enabled_ui(!d.b("_noTarget"), |ui| {
                        ui.checkbox(&mut preview, "Preview");
                    });
                    d.fields.insert("preview".into(), json!(preview));

                    if ui.add_enabled(!d.b("_noTarget"), egui::Button::new("Reset")).clicked() {
                        reset_anchored_options_fields(&mut d);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            action = Some(false);
                        }
                        if ui.add_enabled(!d.b("_noTarget"), egui::Button::new("OK")).clicked() {
                            action = Some(true);
                        }
                        if ui.add_enabled(!d.b("_noTarget"), egui::Button::new("Apply")).clicked() {
                            apply_anchored_options(app, &mut d);
                        }
                    });
                });
            });
        });

    anchored_options_preview(app, &mut d);
    app.ui.dialog = Some(d);

    if !open {
        action = Some(false);
    }
    match action {
        Some(true) => {
            let _ = confirm(app);
        }
        Some(false) => cancel(app),
        None => {}
    }
}

pub(crate) fn draw_anchored_options(_app: &DesignApp, ui: &mut egui::Ui, d: &mut Dialog) -> Option<bool> {
    ui.horizontal(|ui| {
        ui.label("Book Presets:");
        if ui.button("Side Margin").clicked() {
            d.fields.insert("position".into(), json!("custom"));
            d.fields.insert("refPoint".into(), json!(3));
            d.fields.insert("objectPoint".into(), json!(5));
            d.fields.insert("xRelative".into(), json!("pageMargin"));
            d.fields.insert("yRelative".into(), json!("anchor"));
            d.fields.insert("xOffset".into(), json!(-12.0));
            d.fields.insert("yOffset".into(), json!(0.0));
            d.fields.insert("keepWithinColumn".into(), json!(true));
        }
        if ui.button("Inline with Text").clicked() {
            d.fields.insert("position".into(), json!("inline"));
            d.fields.insert("yOffset".into(), json!(0.0));
        }
        if ui.button("Above Paragraph").clicked() {
            d.fields.insert("position".into(), json!("aboveLine"));
            d.fields.insert("align".into(), json!("center"));
            d.fields.insert("spaceBefore".into(), json!(4.0));
            d.fields.insert("spaceAfter".into(), json!(4.0));
        }
    });
    ui.separator();

    let mut pos = d.s("position");
    ui.horizontal(|ui| {
        ui.label("Position:");
        egui::ComboBox::from_id_salt("anchored_pos")
            .selected_text(match pos.as_str() {
                "inline" => "Inline",
                "aboveLine" => "Above Line",
                _ => "Custom",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut pos, "inline".into(), "Inline");
                ui.selectable_value(&mut pos, "aboveLine".into(), "Above Line");
                ui.selectable_value(&mut pos, "custom".into(), "Custom");
            });
    });
    d.fields.insert("position".into(), json!(pos));

    match pos.as_str() {
        "inline" => {
            let mut y = d.fields.get("yOffset").and_then(Value::as_f64).unwrap_or(0.0);
            ui.horizontal(|ui| {
                ui.label("Y Offset (pt):");
                ui.add(egui::DragValue::new(&mut y).speed(0.5));
            });
            d.fields.insert("yOffset".into(), json!(y));
        }
        "aboveLine" => {
            let mut align = d.s("align");
            ui.horizontal(|ui| {
                ui.label("Alignment:");
                egui::ComboBox::from_id_salt("anchored_align")
                    .selected_text(align.as_str())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut align, "left".into(), "Left");
                        ui.selectable_value(&mut align, "center".into(), "Center");
                        ui.selectable_value(&mut align, "right".into(), "Right");
                    });
            });
            d.fields.insert("align".into(), json!(align));
            let mut sb = d.fields.get("spaceBefore").and_then(Value::as_f64).unwrap_or(0.0);
            let mut sa = d.fields.get("spaceAfter").and_then(Value::as_f64).unwrap_or(0.0);
            ui.horizontal(|ui| {
                ui.label("Space Before (pt):");
                ui.add(egui::DragValue::new(&mut sb).speed(0.5));
                ui.label("Space After (pt):");
                ui.add(egui::DragValue::new(&mut sa).speed(0.5));
            });
            d.fields.insert("spaceBefore".into(), json!(sb));
            d.fields.insert("spaceAfter".into(), json!(sa));
        }
        _ => {
            let mut rp = d.fields.get("refPoint").and_then(Value::as_u64).unwrap_or(4) as usize;
            let mut op = d.fields.get("objectPoint").and_then(Value::as_u64).unwrap_or(rp as u64) as usize;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label("Reference Point:");
                    egui::Grid::new("anchored_ref_grid").spacing([2.0, 2.0]).show(ui, |ui| {
                        for row in 0..3 {
                            for col in 0..3 {
                                let idx = row * 3 + col;
                                if ui.add_sized([18.0, 18.0], egui::Button::selectable(rp == idx, "■")).clicked() {
                                    rp = idx;
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.label("Object Point:");
                    egui::Grid::new("anchored_obj_grid").spacing([2.0, 2.0]).show(ui, |ui| {
                        for row in 0..3 {
                            for col in 0..3 {
                                let idx = row * 3 + col;
                                if ui.add_sized([18.0, 18.0], egui::Button::selectable(op == idx, "■")).clicked() {
                                    op = idx;
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
            });
            d.fields.insert("refPoint".into(), json!(rp));
            d.fields.insert("objectPoint".into(), json!(op));

            let mut xr = d.s("xRelative");
            let mut yr = d.s("yRelative");
            ui.horizontal(|ui| {
                ui.label("X Relative To:");
                egui::ComboBox::from_id_salt("anchored_xr")
                    .selected_text(xr.as_str())
                    .show_ui(ui, |ui| {
                        for v in ["anchor", "textFrame", "columnEdge", "pageMargin", "pageEdge"] {
                            ui.selectable_value(&mut xr, v.into(), v);
                        }
                    });
                ui.label("Y Relative To:");
                egui::ComboBox::from_id_salt("anchored_yr")
                    .selected_text(yr.as_str())
                    .show_ui(ui, |ui| {
                        for v in ["anchor", "textFrame", "columnEdge", "pageMargin", "pageEdge"] {
                            ui.selectable_value(&mut yr, v.into(), v);
                        }
                    });
            });
            d.fields.insert("xRelative".into(), json!(xr));
            d.fields.insert("yRelative".into(), json!(yr));

            let mut xo = d.fields.get("xOffset").and_then(Value::as_f64).unwrap_or(0.0);
            let mut yo = d.fields.get("yOffset").and_then(Value::as_f64).unwrap_or(0.0);
            ui.horizontal(|ui| {
                ui.label("X Offset (pt):");
                ui.add(egui::DragValue::new(&mut xo).speed(0.5).suffix(" pt"));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if ui.add_sized([16.0, 11.0], egui::Button::new(egui::RichText::new("▲").size(7.0))).clicked() {
                        xo += 1.0;
                    }
                    if ui.add_sized([16.0, 11.0], egui::Button::new(egui::RichText::new("▼").size(7.0))).clicked() {
                        xo -= 1.0;
                    }
                });
                ui.add_space(8.0);
                ui.label("Y Offset (pt):");
                ui.add(egui::DragValue::new(&mut yo).speed(0.5).suffix(" pt"));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if ui.add_sized([16.0, 11.0], egui::Button::new(egui::RichText::new("▲").size(7.0))).clicked() {
                        yo += 1.0;
                    }
                    if ui.add_sized([16.0, 11.0], egui::Button::new(egui::RichText::new("▼").size(7.0))).clicked() {
                        yo -= 1.0;
                    }
                });
            });
            d.fields.insert("xOffset".into(), json!(xo));
            d.fields.insert("yOffset".into(), json!(yo));

            let mut keep = d.b("keepWithinColumn");
            let mut spine = d.b("spineRelative");
            ui.checkbox(&mut keep, "Keep within Top/Bottom Column Boundaries");
            ui.checkbox(&mut spine, "Relative to Spine");
            d.fields.insert("keepWithinColumn".into(), json!(keep));
            d.fields.insert("spineRelative".into(), json!(spine));
        }
    }
    None
}
#[cfg(test)]
mod anchored_options_tests {
    use super::*;

    fn setup_two_anchored() -> (DesignApp, designcraft_doc::StoryId, designcraft_doc::ItemId, designcraft_doc::ItemId) {
        let mut app = DesignApp::new(designcraft_engine::Session::default(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 400, "pages": 1})).unwrap();
        let frame = designcraft_doc::ItemId(
            app.run("frame.create", json!({"rect": [20, 20, 380, 380], "content": "text"})).unwrap()["id"].as_u64().unwrap(),
        );
        let st = app.session.active().unwrap();
        let sid = st.doc.item(frame).unwrap().text_frame().unwrap().story;
        app.run("story.replaceRange", json!({"story": sid.0, "start": 0, "end": 0, "text": "Hello world anchored test"})).unwrap();

        let a = designcraft_doc::ItemId(
            app.run("frame.create", json!({"rect": [50, 50, 90, 90]})).unwrap()["id"].as_u64().unwrap(),
        );
        let b = designcraft_doc::ItemId(
            app.run("frame.create", json!({"rect": [120, 50, 160, 90]})).unwrap()["id"].as_u64().unwrap(),
        );
        app.run(
            "anchored.insert",
            json!({
                "ids": [a.0], "story": sid.0, "pos": 5, "position": "custom",
                "xRelative": "anchor", "yRelative": "anchor", "xOffset": 14.5, "yOffset": -8.25,
                "refPoint": 2, "objectPoint": 0, "keepWithinColumn": true, "spineRelative": false
            }),
        )
        .unwrap();
        app.run(
            "anchored.insert",
            json!({
                "ids": [b.0], "story": sid.0, "pos": 15, "position": "aboveLine",
                "align": "right", "spaceBefore": 6.0, "spaceAfter": 3.0
            }),
        )
        .unwrap();
        (app, sid, a, b)
    }

    fn custom_offsets(app: &DesignApp, sid: designcraft_doc::StoryId, index: usize) -> (f64, f64) {
        let st = app.session.active().unwrap();
        match &st.doc.story(sid).unwrap().objects[index].position {
            designcraft_doc::AnchorPosition::Custom { x_offset, y_offset, .. } => (*x_offset, *y_offset),
            other => panic!("expected Custom, got {other:?}"),
        }
    }

    #[test]
    fn open_anchored_options_prefills_camel_case_and_preview_lifecycle() {
        let (mut app, sid, _a, _b) = setup_two_anchored();
        app.run("anchored.select", json!({"story": sid.0, "index": 0})).unwrap();
        open_anchored_options(&mut app);

        let mut d = app.ui.dialog.take().unwrap();
        assert_eq!(d.s("position"), "custom");
        assert_eq!(d.fields.get("xOffset").and_then(Value::as_f64), Some(14.5));
        assert_eq!(d.fields.get("yOffset").and_then(Value::as_f64), Some(-8.25));
        assert_eq!(d.fields.get("refPoint").and_then(Value::as_u64), Some(2));
        assert_eq!(d.fields.get("objectPoint").and_then(Value::as_u64), Some(0));
        assert!(!d.b("preview"), "Preview must default to off");

        let undo_before = app.session.active().unwrap().history.undo.len();

        // Preview on + change offset: updates page, zero undo entries.
        d.fields.insert("preview".into(), json!(true));
        d.fields.insert("xOffset".into(), json!(30.0));
        anchored_options_preview(&mut app, &mut d);
        assert_eq!(custom_offsets(&app, sid, 0), (30.0, -8.25));
        assert_eq!(app.session.active().unwrap().history.undo.len(), undo_before, "preview must not create undo entries");

        // Lag check: calling preview again with unchanged params does not touch revision.
        let rev_after_first = app.session.active().unwrap().revision;
        anchored_options_preview(&mut app, &mut d);
        assert_eq!(app.session.active().unwrap().revision, rev_after_first);

        // Preview off: reverts document, keeps dialog values.
        d.fields.insert("preview".into(), json!(false));
        anchored_options_preview(&mut app, &mut d);
        assert_eq!(custom_offsets(&app, sid, 0), (14.5, -8.25));
        assert_eq!(d.fields.get("xOffset").and_then(Value::as_f64), Some(30.0));

        // Preview on + Cancel: reverts completely, no undo entry.
        d.fields.insert("preview".into(), json!(true));
        anchored_options_preview(&mut app, &mut d);
        assert_eq!(custom_offsets(&app, sid, 0), (30.0, -8.25));
        app.ui.dialog = Some(d);
        cancel(&mut app);
        assert_eq!(custom_offsets(&app, sid, 0), (14.5, -8.25));
        assert_eq!(app.session.active().unwrap().history.undo.len(), undo_before);

        // Preview on + OK: exactly one undo step.
        open_anchored_options(&mut app);
        let mut d = app.ui.dialog.take().unwrap();
        d.fields.insert("preview".into(), json!(true));
        d.fields.insert("xOffset".into(), json!(42.0));
        anchored_options_preview(&mut app, &mut d);
        app.ui.dialog = Some(d);
        confirm(&mut app).unwrap();
        assert_eq!(custom_offsets(&app, sid, 0), (42.0, -8.25));
        assert_eq!(app.session.active().unwrap().history.undo.len(), undo_before + 1);
    }

    #[test]
    fn selection_sync_reverts_previous_and_loads_new_or_disables() {
        let (mut app, sid, _a, _b) = setup_two_anchored();
        app.run("anchored.select", json!({"story": sid.0, "index": 0})).unwrap();
        open_anchored_options(&mut app);

        let mut d = app.ui.dialog.take().unwrap();
        d.fields.insert("preview".into(), json!(true));
        d.fields.insert("xOffset".into(), json!(99.0));
        anchored_options_preview(&mut app, &mut d);
        assert_eq!(custom_offsets(&app, sid, 0), (99.0, -8.25));

        // Click object B while dialog is open: A reverts, B's AboveLine settings load.
        app.run("anchored.select", json!({"story": sid.0, "index": 1})).unwrap();
        sync_anchored_options_selection(&mut app, &mut d);
        assert_eq!(custom_offsets(&app, sid, 0), (14.5, -8.25), "A must revert to original");
        assert_eq!(d.s("position"), "aboveLine");
        assert_eq!(d.s("align"), "right");
        assert_eq!(d.fields.get("spaceBefore").and_then(Value::as_f64), Some(6.0));
        assert_eq!(d.fields.get("spaceAfter").and_then(Value::as_f64), Some(3.0));
        assert!(!d.b("_noTarget"));

        // Click empty canvas: disables controls.
        app.run("selection.set", json!({"ids": []})).unwrap();
        sync_anchored_options_selection(&mut app, &mut d);
        assert!(d.b("_noTarget"));
    }
}