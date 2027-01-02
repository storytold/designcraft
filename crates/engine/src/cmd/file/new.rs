#[cfg(test)]
use super::bytes::base64_encode;
use super::{Arc, DocState, Document, NewDocument, Result, Session, Value, bad, f64_or, json, str_param};

/// How many saved document presets are kept.
const MAX_PRESETS: usize = 500;

/// Document presets: `file.savePreset`'s settings, named by the preset (`title`).
impl crate::presets::PresetKind for NewDocument {
    const ID: &'static str = "document";
    const LABEL: &'static str = "Document Presets";
    const MAX_USER: usize = MAX_PRESETS;

    fn builtins() -> Vec<(String, Self)> {
        designcraft_doc::build::PRESETS
            .iter()
            .filter_map(|p| {
                let mut nd = NewDocument::from_preset(p.name)?;
                nd.title = p.name.to_owned();
                Some((p.name.to_owned(), nd))
            })
            .collect()
    }

    /// The ranges `file.new` clamps its parameters to, and its page size check.
    fn check(&mut self) -> std::result::Result<(), String> {
        let edge = |v: f64| if v.is_finite() { v.clamp(0.0, 1296.0) } else { 0.0 };
        self.pages = self.pages.clamp(1, 9999);
        self.start_page = self.start_page.clamp(1, 99_999);
        self.columns = self.columns.clamp(1, 216);
        self.gutter = if self.gutter.is_finite() { self.gutter.max(0.0) } else { 0.0 };
        self.bleed = self.bleed.map(edge);
        self.slug = self.slug.map(edge);
        match size_fault(self) {
            Some(why) => Err(why.into()),
            None => Ok(()),
        }
    }

    /// Older builds read the preset's name from `title`.
    fn set_name(&mut self, name: &str) {
        self.title = name.to_owned();
    }

    fn from_legacy(v: &Value) -> Option<(String, Self)> {
        let name = v.get("title")?.as_str()?.to_owned();
        Some((name, serde_json::from_value(v.clone()).ok()?))
    }

    fn summary(&self) -> Vec<(&'static str, String)> {
        let pt = |v: f64| format!("{}", (v * 100.0).round() / 100.0);
        let units = serde_json::to_value(self.units).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        vec![
            ("Page Size", format!("{} × {} pt", pt(self.width), pt(self.height))),
            ("Pages", self.pages.to_string()),
            ("Facing Pages", if self.facing_pages { "Yes" } else { "No" }.to_owned()),
            ("Columns", self.columns.to_string()),
            ("Units", units),
        ]
    }
}

/// A document preset by name (case ignored): the user's, or a built-in; also the preset saved or
/// migrated under a name older builds allowed that a file name can't hold.
fn find_preset(s: &Session, name: &str) -> Option<NewDocument> {
    crate::presets::get_legacy::<NewDocument>(s, name)
}

/// The settings `file.new` makes a document with for `p`: its preset (without one, the default
/// document preset when one is set), then the settings over it, and whether the document's units
/// are a preset's own. Without a preset or `units`, it is in the default units (Preferences with no
/// document).
fn new_document_settings(s: &Session, p: &Value) -> Result<(NewDocument, bool)> {
    let given = p.get("units").is_some_and(|v| !v.is_null());
    let (mut nd, own_units) = match str_param(p, "preset") {
        Some(name) => (find_preset(s, name).ok_or_else(|| bad("file.new", format!("unknown preset `{name}`")))?, true),
        None => match crate::presets::default::<NewDocument>(s) {
            Some((_, nd)) => (nd, !given),
            None => (s.default_new_document(), false),
        },
    };
    check_binding("file.new", p)?;
    check_units("file.new", p)?;
    apply_settings(&mut nd, p);
    check_size("file.new", &nd)?;
    Ok((nd, own_units))
}

/// A document as `file.new` makes it. Its Basic Paragraph doesn't hyphenate capitalized words, a
/// paragraph's last word or across a column. Opened and imported files keep their own values,
/// which is why `ParaProps` keeps the IDML defaults (on).
fn new_document(nd: &NewDocument) -> Document {
    let mut d = Document::new(nd);
    if let Some(st) = Arc::make_mut(&mut d.styles).para_mut(designcraft_doc::BASIC_PARAGRAPH) {
        st.para.hyph_capitalized = Some(false);
        st.para.hyph_last_word = Some(false);
        st.para.hyph_across_column = Some(false);
    }
    d
}

pub(super) fn file_new(s: &mut Session, p: &Value) -> Result<Value> {
    let (mut nd, own_units) = new_document_settings(s, p)?;
    s.untitled += 1;
    nd.title = str_param(p, "title").map(str::to_string).unwrap_or_else(|| format!("Untitled-{}", s.untitled));
    let mut d = new_document(&nd);
    s.prefs.apply_new_document(&mut d.settings, own_units);
    crate::cmd::preflight::embed_working(s, &mut d);
    let i = s.add_document(DocState::new(d, None));
    // A new document follows the working profile, also with a copy of it embedded.
    s.doc_mut()?.preflight.follow_working();
    Ok(json!({"index": i}))
}

impl Session {
    /// What New Document starts with: the factory settings, in the default units (Preferences
    /// with no document open).
    pub fn default_new_document(&self) -> NewDocument {
        NewDocument { units: self.prefs.default_units.horizontal_units, ..NewDocument::default() }
    }

    /// New Document's Preview: a document made as `file.new` would make it with `p`, shown while
    /// the New Document window is open. It replaces the previous preview document in its tab and
    /// takes no Untitled number, no undo step and no recovery entry. Settings `file.new` refuses
    /// leave the previous preview as it was. Returns the preview document's uid.
    pub fn preview_new_document(&mut self, p: &Value) -> Result<u64> {
        let (mut nd, own_units) = new_document_settings(self, p)?;
        let previous = match self.new_document_preview {
            Some((_, previous)) => previous,
            None => self.active().map(|d| d.uid),
        };
        let shown = self.new_document_preview.and_then(|(old, _)| self.docs.iter().position(|d| d.uid == old));
        // A preview edited or saved by a menu or script while the window is open has become a
        // document of its own: it stays, and the preview gets a tab of its own.
        let replace = shown.filter(|&i| self.docs.get(i).is_some_and(|d| !d.is_dirty() && d.path.is_none()));
        if replace.is_none() && shown.is_some() {
            self.preview_became_document();
        }
        nd.title = str_param(p, "title").map(str::to_string).unwrap_or_else(|| self.next_untitled_title());
        let mut d = new_document(&nd);
        self.prefs.apply_new_document(&mut d.settings, own_units);
        d.dictionaries = self.user_dictionaries.clone();
        crate::cmd::preflight::embed_working(self, &mut d);
        let mut st = DocState::new(d, None);
        // As `file_new` leaves it: the switch from the options, the working profile.
        st.preflight.on = self.prefs.preflight.enable_for_all;
        let uid = st.uid;
        match replace.and_then(|i| self.docs.get_mut(i).map(|d| (i, d))) {
            Some((i, d)) => {
                *d = st;
                self.active = Some(i);
            }
            None => {
                // Pushed without `add_document`: the document that was active stays as it is.
                self.docs.push(st);
                self.active = Some(self.docs.len() - 1);
            }
        }
        self.sync_tool_doc();
        self.sync_color();
        self.new_document_preview = Some((uid, previous));
        Ok(uid)
    }

    /// The preview stays as a document of its own: it takes an Untitled number and counts as added.
    fn preview_became_document(&mut self) {
        self.untitled += 1;
        self.documents_added += 1;
    }

    /// The uid of New Document's preview document, while one is shown.
    pub fn new_document_preview(&self) -> Option<u64> {
        self.new_document_preview.map(|(uid, _)| uid)
    }

    /// End New Document's preview. Its document goes, and if it was still the active document,
    /// the one that was active before it is active again. A preview that a menu or script has
    /// edited or saved stays open as a document, with an Untitled number. Returns the uid of the
    /// document removed. Without a preview it does nothing.
    pub fn end_new_document_preview(&mut self) -> Option<u64> {
        let (uid, previous) = self.new_document_preview.take()?;
        let i = self.docs.iter().position(|d| d.uid == uid)?;
        let d = self.docs.get(i)?;
        if d.is_dirty() || d.path.is_some() {
            self.preview_became_document();
            return None;
        }
        let prev_uid = self.active().map(|d| d.uid);
        self.docs.remove(i);
        self.view_shifts.retain(|(u, _)| *u != uid);
        self.active = match self.active {
            Some(a) if a == i => previous.and_then(|p| self.docs.iter().position(|d| d.uid == p)).or_else(|| self.docs.len().checked_sub(1)),
            Some(a) if a > i => Some(a - 1),
            a => a,
        };
        if let Some(a) = self.active
            && self.docs.get(a).is_some_and(|d| Some(d.uid) != prev_uid)
        {
            self.refresh_pasteboards_of(a);
        }
        self.sync_tool_doc();
        self.sync_color();
        Some(uid)
    }

    /// Create in the New Document window, with the settings the preview shows: the preview
    /// document becomes the new document, as `file.new` would make it (the next Untitled number,
    /// no undo history). Returns its index, or `None` when there is no unedited preview to keep.
    pub fn keep_new_document_preview(&mut self) -> Option<usize> {
        let (uid, _) = self.new_document_preview?;
        let i = self.docs.iter().position(|d| d.uid == uid && !d.is_dirty() && d.path.is_none())?;
        let prev_uid = self.active().map(|d| d.uid);
        self.new_document_preview = None;
        self.preview_became_document();
        if let Some(d) = self.docs.get_mut(i) {
            d.history.undo.clear();
            d.history.redo.clear();
        }
        self.active = Some(i);
        if Some(uid) != prev_uid {
            self.refresh_pasteboards_of(i);
        }
        self.sync_tool_doc();
        self.sync_color();
        Some(i)
    }
}

pub(super) fn save_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.savePreset";
    let name = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(CMD, "missing `name`"))?.to_string();
    check_binding(CMD, p)?;
    check_units(CMD, p)?;
    let mut nd = NewDocument::default();
    apply_settings(&mut nd, p);
    check_size(CMD, &nd)?;
    let name = crate::presets::save_legacy(s, &name, nd).map_err(|e| bad(CMD, e))?;
    Ok(json!({"name": name}))
}

fn size_fault(nd: &NewDocument) -> Option<&'static str> {
    (!(nd.width > 0.0 && nd.height > 0.0 && nd.width <= 15552.0 && nd.height <= 15552.0)).then_some("page size out of range (0 < size ≤ 216 in)")
}

fn check_size(cmd: &str, nd: &NewDocument) -> Result<()> {
    match size_fault(nd) {
        Some(why) => Err(bad(cmd, why)),
        None => Ok(()),
    }
}

/// The document settings in `p` (as file.new takes them) over `nd`.
fn apply_settings(nd: &mut NewDocument, p: &Value) {
    if let Some(intent) = p.get("intent").and_then(|v| serde_json::from_value(v.clone()).ok()) {
        nd.intent = intent;
    }
    // Checked by `check_units` before the settings are applied.
    if let Some(units) = p.get("units").and_then(|v| serde_json::from_value(v.clone()).ok()) {
        nd.units = units;
    }
    nd.width = f64_or(p, "width", nd.width);
    nd.height = f64_or(p, "height", nd.height);
    nd.pages = p.get("pages").and_then(Value::as_u64).map(|v| v as usize).unwrap_or(nd.pages).clamp(1, 9999);
    nd.start_page = p.get("startPage").and_then(Value::as_u64).map(|v| v.clamp(1, 99_999) as u32).unwrap_or(nd.start_page);
    nd.facing_pages = p.get("facingPages").and_then(Value::as_bool).unwrap_or(nd.facing_pages);
    // Checked by `check_binding` before the settings are applied.
    match p.get("binding").and_then(Value::as_str) {
        Some("rightToLeft") => nd.right_to_left_binding = true,
        Some("leftToRight") => nd.right_to_left_binding = false,
        _ => {}
    }
    nd.columns = p.get("columns").and_then(Value::as_u64).map(|v| v.clamp(1, 216) as u32).unwrap_or(nd.columns);
    nd.gutter = p.get("gutter").and_then(Value::as_f64).filter(|g| g.is_finite()).unwrap_or(nd.gutter).max(0.0);
    nd.primary_text_frame = p.get("primaryTextFrame").and_then(Value::as_bool).unwrap_or(nd.primary_text_frame);
    match p.get("margins") {
        Some(Value::Number(n)) => nd.margins = designcraft_doc::Margins::uniform(n.as_f64().unwrap_or(36.0)),
        Some(v @ Value::Object(_)) => {
            if let Ok(m) = serde_json::from_value(v.clone()) {
                nd.margins = m;
            }
        }
        _ => {}
    }
    if let Some(b) = edges(p, "bleed") {
        nd.bleed = b;
    }
    if let Some(b) = edges(p, "slug") {
        nd.slug = b;
    }
}

/// `binding`, when given, is `leftToRight` or `rightToLeft`: a misspelt one is refused rather than
/// making a left-to-right document that looks like success.
fn check_binding(cmd: &str, p: &Value) -> Result<()> {
    match p.get("binding") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(b)) if b == "leftToRight" || b == "rightToLeft" => Ok(()),
        Some(v) => Err(bad(cmd, format!("binding must be leftToRight or rightToLeft, not {v}"))),
    }
}

/// `units`, when given, must be a valid ruler unit (`Unit`): an unknown value like `"mm"` or
/// `"furlongs"` is refused rather than silently keeping the default.
fn check_units(cmd: &str, p: &Value) -> Result<()> {
    match p.get("units") {
        None | Some(Value::Null) => Ok(()),
        Some(v) if serde_json::from_value::<designcraft_geom::Unit>(v.clone()).is_ok() => Ok(()),
        Some(v) => Err(bad(
            cmd,
            format!(
                "units must be a ruler unit (points, picas, inches, inchesDecimal, millimeters, centimeters, ciceros, agates, pixels, q, ha), not {v}"
            ),
        )),
    }
}

/// A bleed or slug parameter: one width for every edge, or [top, bottom, inside, outside].
fn edges(p: &Value, key: &str) -> Option<[f64; 4]> {
    let clean = |v: f64| if v.is_finite() { v.clamp(0.0, 1296.0) } else { 0.0 };
    match p.get(key)? {
        Value::Array(a) => match a.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()?.as_slice() {
            [t, b, i, o] => Some([clean(*t), clean(*b), clean(*i), clean(*o)]),
            _ => None,
        },
        v => v.as_f64().map(|b| [clean(b); 4]),
    }
}

pub(super) fn file_sample(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = crate::sample::magazine();
    let i = s.add_document(DocState::new(d, None));
    Ok(json!({"index": i}))
}

#[cfg(test)]
mod new_document_tests {
    use serde_json::json;

    use crate::Session;

    /// `file.new {binding}` makes a right-to-left bound document, as Document Setup's Binding
    /// does later; left to right is the default, and a misspelt value is refused.
    #[test]
    fn new_documents_take_their_binding() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        assert!(!s.doc().unwrap().doc.settings.right_to_left_binding);
        s.execute("file.new", &json!({"pages": 3, "binding": "rightToLeft"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.settings.right_to_left_binding);
        // A misspelt binding is refused, and makes no document.
        let docs = s.documents().len();
        for bad in [json!("righttoleft"), json!("sideways"), json!(true)] {
            assert!(s.execute("file.new", &json!({"binding": bad})).is_err(), "{bad}");
            assert!(s.execute("file.savePreset", &json!({"name": "Bad", "binding": bad})).is_err(), "{bad}");
        }
        assert_eq!(s.documents().len(), docs);
        assert!(crate::presets::saved::<designcraft_doc::build::NewDocument>(&s).is_empty());
        // A saved preset keeps its binding, and the presets list shows it.
        s.execute("file.savePreset", &json!({"name": "Hebrew Book", "binding": "rightToLeft"})).unwrap();
        let listed = s.execute("file.presets", &json!({})).unwrap();
        let saved = listed.as_array().unwrap().iter().find(|p| p["name"] == "Hebrew Book").unwrap().clone();
        assert_eq!(saved["binding"], "rightToLeft");
        s.execute("file.new", &json!({"preset": "Hebrew Book"})).unwrap();
        assert!(s.doc().unwrap().doc.settings.right_to_left_binding);
    }

    /// `units` sets the document's ruler units (numeric sizes stay in points); invalid values like
    /// `"mm"` or `"furlongs"` are refused instead of silently keeping the default.
    #[test]
    fn new_documents_refuse_invalid_units_and_keep_sizes_in_points() {
        let mut s = Session::new();
        let preview = s.preview_new_document(&json!({"width": 300, "height": 200})).unwrap();
        let docs = s.documents().len();
        for bad in [json!("mm"), json!("Millimeters"), json!("furlongs"), json!(12), json!(true)] {
            assert!(s.execute("file.new", &json!({"units": bad})).is_err(), "{bad}");
            assert!(s.execute("file.savePreset", &json!({"name": "Bad", "units": bad})).is_err(), "{bad}");
            assert!(s.preview_new_document(&json!({"units": bad})).is_err(), "{bad}");
        }
        assert_eq!(s.documents().len(), docs);
        assert_eq!(s.new_document_preview(), Some(preview), "a refused unit keeps the preview");
        assert!(crate::presets::saved::<designcraft_doc::build::NewDocument>(&s).is_empty());
        assert_eq!(s.end_new_document_preview(), Some(preview));

        // Explicit `null` keeps the preset or default units.
        s.execute("file.new", &json!({"preset": "A4", "units": null})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.horizontal_units, designcraft_geom::Unit::Millimeters);

        // Every ruler unit is accepted and sets ruler units only; sizes remain in points.
        for unit in designcraft_geom::Unit::ALL {
            s.execute("file.new", &json!({"units": unit, "width": 210, "height": 210, "bleed": 9, "margins": 18})).unwrap();
            let d = &s.doc().unwrap().doc;
            assert_eq!((d.settings.horizontal_units, d.settings.vertical_units), (unit, unit));
            assert_eq!((d.settings.page_width, d.settings.page_height), (210.0, 210.0));
            assert_eq!(d.settings.bleed, [9.0; 4]);
            assert_eq!(d.page(0).unwrap().margins.top, 18.0);
        }
    }

    #[test]
    fn saved_presets_make_documents_by_name() {
        let mut s = Session::new();
        let newsletter = json!({"name": "Newsletter", "units": "millimeters", "width": 595.2755905511812, "height": 841.8897637795277,
            "pages": 8, "facingPages": false, "columns": 3, "margins": {"top": 20, "bottom": 30, "inside": 40, "outside": 50},
            "bleed": [9, 9, 0, 9], "primaryTextFrame": true});
        assert_eq!(s.execute("file.savePreset", &newsletter).unwrap()["name"], "Newsletter");
        let listed = s.execute("file.presets", &json!({})).unwrap();
        let saved: Vec<_> = listed.as_array().unwrap().iter().filter(|p| p["saved"] == true).collect();
        assert_eq!(saved.len(), 1);
        assert_eq!((&saved[0]["name"], &saved[0]["units"]), (&json!("Newsletter"), &json!("millimeters")));
        // By name, case ignored; parameters still override the preset.
        s.execute("file.new", &json!({"preset": "newsletter", "pages": 4})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page_count(), 4);
        assert!(!d.settings.facing_pages && d.settings.primary_text_frame);
        assert_eq!(d.settings.horizontal_units, designcraft_geom::Unit::Millimeters);
        assert_eq!(d.settings.bleed, [9.0, 9.0, 0.0, 9.0]);
        assert_eq!(d.page(0).unwrap().margins.outside, 50.0);
        assert!(d.title.starts_with("Untitled-"), "the preset's name isn't the document's");
        // The same name replaces it.
        s.execute("file.savePreset", &json!({"name": "NEWSLETTER", "pages": 2})).unwrap();
        assert_eq!(crate::presets::saved::<designcraft_doc::build::NewDocument>(&s).len(), 1);
        s.execute("file.new", &json!({"preset": "Newsletter"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 2);
        // Built-in names, empty and overlong names and impossible sizes are refused.
        for bad in [json!({"name": "a4"}), json!({"name": "  "}), json!({}), json!({"name": "x".repeat(101)}), json!({"name": "Huge", "width": 1e9})]
        {
            assert!(s.execute("file.savePreset", &bad).is_err(), "{bad}");
        }
        s.execute("file.deletePreset", &json!({"name": "newsletter"})).unwrap();
        assert!(s.execute("file.deletePreset", &json!({"name": "newsletter"})).is_err());
        assert!(s.execute("file.new", &json!({"preset": "Newsletter"})).is_err());
    }

    #[test]
    fn japanese_page_presets_make_documents() {
        use designcraft_geom::units::PT_PER_MM;

        for (name, w_mm, h_mm) in [
            ("Bunko (105 × 148 mm)", 105.0, 148.0),
            ("Shinsho (103 × 182 mm)", 103.0, 182.0),
            ("Shiroku (127 × 188 mm)", 127.0, 188.0),
            ("Kiku (152 × 227 mm)", 152.0, 227.0),
            ("AB (210 × 257 mm)", 210.0, 257.0),
            ("Japanese Postcard (100 × 148 mm)", 100.0, 148.0),
            ("Japanese Double Postcard (148 × 200 mm)", 148.0, 200.0),
            ("B6 (JIS 128 × 182 mm)", 128.0, 182.0),
            ("Japanese Business Card (91 × 55 mm)", 91.0, 55.0),
        ] {
            let mut s = Session::new();
            // The command resolves the name case-insensitively, as it always has.
            s.execute("file.new", &json!({"preset": name.to_lowercase()})).unwrap();
            let d = &s.doc().unwrap().doc;
            assert!((d.settings.page_width - w_mm * PT_PER_MM).abs() < 0.01 * PT_PER_MM, "{name}: {} pt", d.settings.page_width);
            assert!((d.settings.page_height - h_mm * PT_PER_MM).abs() < 0.01 * PT_PER_MM, "{name}: {} pt", d.settings.page_height);
            assert_eq!(d.settings.horizontal_units, designcraft_geom::Unit::Millimeters, "{name}");
            assert!(d.settings.facing_pages, "{name}");
            let page = d.page(0).unwrap();
            assert_eq!((page.width, page.height), (d.settings.page_width, d.settings.page_height), "{name}");
        }
        // A preset that was here before still makes the document it did.
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "Letter"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!((d.settings.page_width, d.settings.page_height), (612.0, 792.0));
        assert_eq!(d.settings.horizontal_units, designcraft_geom::Unit::Picas);
    }

    #[test]
    fn negative_gutter_is_clamped_to_zero() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"gutter": -50, "columns": 2})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page(0).unwrap().columns.gutter, 0.0);
        s.execute("file.savePreset", &json!({"name": "Tight", "gutter": -50, "columns": 2})).unwrap();
        assert_eq!(crate::presets::saved::<designcraft_doc::build::NewDocument>(&s)[0].1.gutter, 0.0);
    }

    #[test]
    fn new_document_takes_intent_units_start_page_bleed_and_slug() {
        let mut s = Session::new();
        let p = json!({"preset": "A4", "intent": "web", "units": "pixels", "startPage": 4, "bleed": [9, 0, 3, 6], "slug": 18});
        s.execute("file.new", &p).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.settings.intent, designcraft_doc::Intent::Web);
        assert_eq!(d.settings.horizontal_units, designcraft_geom::Unit::Pixels);
        assert_eq!(d.settings.bleed, [9.0, 0.0, 3.0, 6.0]);
        assert_eq!(d.settings.slug, [18.0; 4]);
        assert_eq!(d.page_name(0), "4");
        // Malformed edges are ignored, hostile ones bounded.
        s.execute("file.new", &json!({"bleed": [1, 2], "slug": [-5, 1e12, 0, 0]})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.settings.bleed, [0.0; 4]);
        assert_eq!(d.settings.slug, [0.0, 1296.0, 0.0, 0.0]);
    }

    #[test]
    fn a_new_document_preview_replaces_itself_and_leaves_the_session_as_it_was() {
        let dir = std::env::temp_dir().join(format!("dc-new-doc-preview-{}", std::process::id()));
        let mut s = Session::new();
        s.recovery_dir = Some(dir.clone());
        s.execute("file.new", &json!({})).unwrap();
        let first = s.doc().unwrap().uid;
        let a = s.preview_new_document(&json!({"width": 300})).unwrap();
        assert_eq!((s.doc().unwrap().uid, s.doc().unwrap().doc.title.as_str()), (a, "Untitled-2"));
        let b = s.preview_new_document(&json!({"width": 400, "columns": 3})).unwrap();
        assert_eq!(s.documents().len(), 2, "the preview replaces itself");
        assert!(s.preview_new_document(&json!({"width": 0})).is_err());
        let d = s.doc().unwrap();
        assert_eq!((d.uid, d.doc.settings.page_width, d.doc.page(0).unwrap().columns.count), (b, 400.0, 3), "a refused size keeps it");
        let listed = s.execute("document.list", &json!({})).unwrap();
        assert_eq!((listed[0].get("preview"), &listed[1]["preview"]), (None, &json!(true)));
        assert_eq!(s.end_new_document_preview(), Some(b));
        let d = s.doc().unwrap();
        assert_eq!((s.documents().len(), d.uid, d.is_dirty(), d.history.undo.len()), (1, first, false, 0));
        assert_eq!(s.end_new_document_preview(), None, "without a preview it does nothing");
        // Edited by a script while shown, it writes no recovery data while it is a preview, and
        // stays as a document when the window closes, with its Untitled number.
        let c = s.preview_new_document(&json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 100, 100]})).unwrap();
        assert_eq!(crate::recovery::save(&s, &dir).unwrap(), 0);
        // The app's timer saves through the command.
        assert_eq!(s.execute("file.recovery.save", &json!({})).unwrap()["saved"], 0);
        assert!(crate::recovery::list(&dir).is_empty());
        assert_eq!(s.end_new_document_preview(), None);
        assert_eq!((s.documents().len(), s.doc().unwrap().uid, s.doc().unwrap().doc.title.as_str()), (2, c, "Untitled-2"));
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.title, "Untitled-3");
        // Create with the previewed settings keeps the preview as the document.
        let d = s.preview_new_document(&json!({"pages": 2})).unwrap();
        assert_eq!(s.keep_new_document_preview(), Some(3));
        let st = s.doc().unwrap();
        assert_eq!((st.uid, st.doc.title.as_str(), s.new_document_preview()), (d, "Untitled-4", None));
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.title, "Untitled-5");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ending_or_keeping_new_document_preview_refreshes_reactivated_pasteboards() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let base_a = s.layout().slots[0].pasteboard;
        let uid_a = s.doc().unwrap().uid;
        s.execute("frame.create", &json!({"rect": [100, 900, 200, 1200], "content": "unassigned"})).unwrap();
        assert_eq!(s.layout().slots[0].pasteboard, base_a);

        // Ending a New Document preview returns to doc A, enlarging its pasteboard and recording the shift.
        let preview = s.preview_new_document(&json!({})).unwrap();
        assert_eq!(s.end_new_document_preview(), Some(preview));
        assert_eq!(s.doc().unwrap().uid, uid_a);
        assert!(s.layout().slots[0].pasteboard.height() > base_a.height(), "returning from preview must enlarge pasteboard");
        assert!(s.view_shifts.iter().any(|(u, _)| *u == uid_a), "view shift must be recorded for reactivated doc");

        // Keeping a preview when another tab is active switches back to the preview and refreshes its pasteboards.
        s.view_shifts.clear();
        let preview2 = s.preview_new_document(&json!({"pages": 1})).unwrap();
        let preview_idx = s.active_index().unwrap();
        let base_p = s.layout().slots[0].pasteboard;
        {
            let doc = std::sync::Arc::make_mut(&mut s.docs[preview_idx].doc);
            let lid = doc.default_layer();
            let id = designcraft_doc::ItemId(doc.alloc());
            let item = designcraft_doc::Item::new(
                id,
                lid,
                designcraft_doc::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(100.0, 900.0, 200.0, 1200.0)),
            );
            doc.insert_item(designcraft_doc::SpreadRef::Doc(0), item, None).unwrap();
        }
        s.docs[preview_idx].saved_doc = std::sync::Arc::clone(&s.docs[preview_idx].doc);
        s.set_active(0);
        assert_eq!(s.keep_new_document_preview(), Some(preview_idx));
        assert_eq!(s.doc().unwrap().uid, preview2);
        assert!(s.layout().slots[0].pasteboard.height() > base_p.height(), "keeping preview must refresh its pasteboards");
        assert!(s.view_shifts.iter().any(|(u, _)| *u == preview2), "view shift must be recorded for kept preview");
    }
}

#[cfg(test)]
mod hyphenation_default_tests {
    use std::sync::Arc;

    use designcraft_doc::BASIC_PARAGRAPH;
    use designcraft_doc::build::NewDocument;
    use serde_json::json;

    use crate::Session;

    fn hyph_flags(d: &designcraft_doc::Document) -> (bool, bool, bool) {
        let (pp, _) = d.styles.resolve_para(&designcraft_doc::ParaFormat::default());
        (pp.hyph_capitalized, pp.hyph_last_word, pp.hyph_across_column)
    }

    #[test]
    fn new_documents_hyphenate_no_capitalized_last_or_column_end_words_and_imports_keep_theirs() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(hyph_flags(&s.doc().unwrap().doc), (false, false, false));

        let mut d = designcraft_doc::Document::new(&NewDocument::default());
        let st = Arc::make_mut(&mut d.styles).para_mut(BASIC_PARAGRAPH).unwrap();
        st.para.hyph_capitalized = Some(true);
        st.para.hyph_last_word = Some(true);
        st.para.hyph_across_column = Some(true);
        let b64 = super::base64_encode(&designcraft_idml::export_idml(&d));
        s.execute("file.openIdml", &json!({"base64": b64, "name": "in.idml"})).unwrap();
        assert_eq!(hyph_flags(&s.doc().unwrap().doc), (true, true, true));
    }
}
