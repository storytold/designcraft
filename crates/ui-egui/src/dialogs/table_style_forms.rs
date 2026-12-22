//! New Cell Style, New Table Style, Cell Style Options, Table Style Options, Delete Cell Style and Delete Table Style
//! on the framework's forms.
//!
//! The options forms edit a draft of the style's settings, by category. Every attribute can be on "(Ignore)": not part
//! of the style. OK sends the edited attributes to `style.cell.edit` or `style.table.edit` (a new name goes as `rename`,
//! an attribute put on "(Ignore)" as `null`). In new mode (`new` in the draft) the form starts from the look of the
//! target cell or table (`prefill`, a style holding it) and OK sends every attribute not on "(Ignore)" to
//! `style.cell.create` or `style.table.create`. An attribute the style leaves to its Based On style shows the inherited
//! value and says where it comes from. The delete forms choose what the cells or tables using the style take, and
//! whether they keep the style's formatting, and OK runs `style.cell.delete` or `style.table.delete`.

use craft_ui_panels::sections::{GroupBox, Section};
use craft_ui_widgets::contract::{Props as _, ShowContainer as _};
use craft_ui_widgets::layout_components::Stack;
use designcraft_doc::{AltFillsAttrs, AltStrokesAttrs, CellStroke, CellStrokeAttrs, CellStyle, TableStyle};
use egui::Ui;
use serde_json::{Map, Value, json};

use super::Dialog;
use super::framework::Form;
use super::framework::style_forms::{ShortcutKind, shortcut_field};
use super::text_forms::{Attrs, Spec, field, line, message, number_edit, pick, text, toggle};
use crate::DesignApp;
use crate::panels::cell_stroke::framework as stroke;

/// Cell Style Options, and New Cell Style.
pub(crate) const CELL_STYLE_OPTIONS: Form = Form::new(cell_style_options).width(480.0);
/// Table Style Options, and New Table Style.
pub(crate) const TABLE_STYLE_OPTIONS: Form = Form::new(table_style_options).width(480.0);
/// Delete Cell Style: what the cells using it take.
pub(crate) const DELETE_CELL_STYLE: Form = Form::new(delete_cell_style).width(380.0).fixed_size();
/// Delete Table Style: what the tables using it take.
pub(crate) const DELETE_TABLE_STYLE: Form = Form::new(delete_table_style).width(380.0).fixed_size();

/// The form ids and what each is for.
pub(crate) const IDS: [&str; 4] = ["cellStyleOptions", "tableStyleOptions", "deleteCellStyle", "deleteTableStyle"];

/// The choice of a select that leaves the attribute out of the style; no style or swatch has this name.
const IGNORE: &str = "\u{0}ignore";

fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_string()
}

/// The options dialog of cell style (`cell`) or table style `name`. [None] has none: it holds no formatting. [Basic
/// Table] has one, without a name to change.
pub(crate) fn open_options(app: &mut DesignApp, cell: bool, name: &str) {
    if cell && name == designcraft_doc::NO_CELL_STYLE {
        return;
    }
    let id = if cell { "cellStyleOptions" } else { "tableStyleOptions" };
    let mut d = Dialog::new(id, json!({"name": name, "rename": name}));
    d.document = active_document(app);
    super::replace_dialog(app, d);
}

/// New Cell Style (`cell`) or New Table Style: the options form in new mode, named with the first free "Cell Style N"
/// or "Table Style N". With a target cell (table) it holds that cell's (table's) look, each attribute set; without one
/// every attribute is on "(Ignore)". Whether it opened: not without a document.
pub fn open_new(app: &mut DesignApp, cell: bool) -> bool {
    if app.session.active().is_none() {
        return false;
    }
    // The prefill is the document's own look, not an open dialog's preview of another.
    super::end_open_dialog_preview(app);
    let Some(st) = app.session.active() else { return false };
    let styles = &st.doc.styles;
    let taken = |n: &str| if cell { styles.cell.iter().any(|s| s.name == n) } else { styles.table.iter().any(|s| s.name == n) };
    let stem = if cell { "Cell Style" } else { "Table Style" };
    let name = (1..).map(|n: u32| format!("{stem} {n}")).find(|n| !taken(n)).unwrap_or_else(|| stem.to_owned());
    let mut fields = json!({"new": true, "name": name, "rename": name});
    if let Some(look) = target_look(app, cell) {
        fields["prefill"] = look;
    }
    let id = if cell { "cellStyleOptions" } else { "tableStyleOptions" };
    let mut d = Dialog::new(id, fields);
    d.document = active_document(app);
    super::replace_dialog(app, d);
    true
}

/// The look of the target as a style: the cell the selection starts in (its owner when merged; the top-left cell's
/// owner at a table anchor), or the table at the selection, as the `table.*` commands find them.
fn target_look(app: &DesignApp, cell: bool) -> Option<Value> {
    let st = app.session.active()?;
    let doc = &st.doc;
    let (story, table, at) = if let Some(c) = st.selection.cells {
        (c.story, c.table, Some((c.range.r0, c.range.c0)))
    } else {
        let t = st.selection.text?;
        match t.cell {
            Some(c) if c.footnote_id().is_some() => return None,
            Some(c) => (t.story, c.table, Some((c.row, c.col))),
            None => (t.story, doc.story(t.story)?.table_at(t.focus)?, None),
        }
    };
    let t = doc.story(story)?.find_table(table)?;
    if cell {
        // At a table anchor the whole table is the target, and its top-left cell gives the look.
        let (r, c) = at.unwrap_or((0, 0));
        let (r, c) = t.owner(r, c);
        serde_json::to_value(cell_look(t.cell(r, c)?)).ok()
    } else {
        serde_json::to_value(table_look(t)).ok()
    }
}

/// A cell style holding `c`'s fill, insets, text placement, four edge strokes and first paragraph style.
fn cell_look(c: &designcraft_doc::Cell) -> CellStyle {
    CellStyle {
        fill: Some(c.fill.clone()),
        fill_tint: Some(c.fill_tint),
        insets: Some(c.insets),
        vj: Some(c.vj),
        first_baseline: Some(c.first_baseline),
        first_baseline_min: Some(c.first_baseline_min),
        strokes: std::array::from_fn(|i| CellStrokeAttrs::from_stroke(&c.strokes[i])),
        paragraph_style: c.text.paras.first().map(|p| p.style.clone()),
        ..Default::default()
    }
}

/// A table style holding `t`'s look as `fromSelection` stores it: the four border edges, alternating fills and strokes,
/// and space before and after.
fn table_look(t: &designcraft_doc::Table) -> TableStyle {
    TableStyle::from_table(&t.options)
}

/// The delete dialog of cell style (`cell`) or table style `name`.
pub(crate) fn open_delete(app: &mut DesignApp, cell: bool, name: &str) {
    let id = if cell { "deleteCellStyle" } else { "deleteTableStyle" };
    let mut d = Dialog::new(id, json!({"name": name}));
    d.document = active_document(app);
    super::replace_dialog(app, d);
}

/// The document a dialog edits: its `(uid, identity_epoch)`. A dialog opened on one document never reads or
/// changes the styles of another, whichever is active when it is shown or confirmed.
fn active_document(app: &DesignApp) -> Option<(u64, u64)> {
    app.session.active().map(|st| (st.uid, st.identity_epoch))
}

/// Whether the active document is the one `d` opened on; when not, the form says so.
fn on_opening_document(app: &DesignApp, ui: &mut Ui, d: &Dialog) -> bool {
    let same = active_document(app) == d.document;
    if !same {
        line(ui, &tr(app, "The document this dialog opened on is no longer active."));
    }
    same
}

/// A dialog's title.
pub(crate) fn title(d: &Dialog) -> &'static str {
    match (d.id.as_str(), d.b("new")) {
        ("cellStyleOptions", true) => "New Cell Style",
        ("cellStyleOptions", false) => "Cell Style Options",
        ("tableStyleOptions", true) => "New Table Style",
        ("tableStyleOptions", false) => "Table Style Options",
        ("deleteCellStyle", _) => "Delete Cell Style",
        _ => "Delete Table Style",
    }
}

/// The cell style the form edits: the stored one, or in new mode the prefilled look under the new name.
fn draft_cell_style(app: &DesignApp, d: &Dialog) -> Option<CellStyle> {
    let name = d.s("name");
    if d.b("new") {
        let prefill = d.fields.get("prefill").and_then(|v| serde_json::from_value::<CellStyle>(v.clone()).ok());
        return Some(CellStyle { name, ..prefill.unwrap_or_default() });
    }
    app.session.active()?.doc.styles.cell.iter().find(|c| c.name == name).cloned()
}

/// The table style the form edits, as [`draft_cell_style`].
fn draft_table_style(app: &DesignApp, d: &Dialog) -> Option<TableStyle> {
    let name = d.s("name");
    if d.b("new") {
        let prefill = d.fields.get("prefill").and_then(|v| serde_json::from_value::<TableStyle>(v.clone()).ok());
        return Some(TableStyle { name, ..prefill.unwrap_or_default() });
    }
    app.session.active()?.doc.styles.table.iter().find(|t| t.name == name).cloned()
}

/// The Based On style the dialog has chosen, else the stored one; `None` for no base.
fn chosen_base(d: &Dialog, stored: Option<&str>) -> Option<String> {
    match d.fields.get("basedOn") {
        Some(v) => v.as_str().filter(|b| !b.is_empty()).map(str::to_owned),
        None => stored.filter(|b| !b.is_empty()).map(str::to_owned),
    }
}

/// What the form shows for an attribute: the draft's edit (`null` for "(Ignore)"), else the style's own value under
/// `own_key`; when that leaves it out, the value `inherited` (the resolved Based On style) gives, with `true`.
fn attr(d: &Dialog, own: &Value, inherited: &Value, key: &str, own_key: &str) -> (Value, bool) {
    let set = d.fields.get(key).cloned().unwrap_or_else(|| own.get(own_key).cloned().unwrap_or(Value::Null));
    match inherited.get(own_key).filter(|v| set.is_null() && !v.is_null()) {
        Some(v) => (v.clone(), true),
        None => (set, false),
    }
}

/// Where an attribute's value comes from: the style's own values, what its Based On style gives, and that style's name.
struct Inherit<'a> {
    own: &'a Value,
    inherited: &'a Value,
    base: &'a str,
}

/// One attribute with a single value: `body` shows it and returns an edit; the note follows when the value is inherited.
fn one(
    app: &DesignApp,
    ui: &mut Ui,
    d: &mut Dialog,
    inh: &Inherit,
    (key, own_key): (&str, &str),
    body: impl FnOnce(&mut Ui, &Value) -> Option<Value>,
) {
    let (value, from_base) = attr(d, inh.own, inh.inherited, key, own_key);
    if let Some(edit) = body(ui, &value) {
        d.fields.insert(key.into(), edit);
    }
    if from_base {
        inherited_note(app, ui, inh.base);
    }
}

/// The note under a field whose value comes from the Based On style `base`.
fn inherited_note(app: &DesignApp, ui: &mut Ui, base: &str) {
    let text = tr(app, "Inherited from {style}").replace("{style}", crate::i18n::style_name(&app.ui.language, base));
    message(ui, &text, false);
}

/// A select over `options` with "(Ignore)" first: the value picked in this pass, `null` for "(Ignore)".
fn pick_or_ignore(app: &DesignApp, ui: &mut Ui, salt: &str, label: &str, value: &Value, options: &[(String, String)]) -> Option<Value> {
    let mut entries = vec![(IGNORE.to_owned(), tr(app, "(Ignore)"))];
    entries.extend(options.iter().cloned());
    let current = value.as_str().unwrap_or(IGNORE);
    let picked = pick(ui, salt, label, current, &entries, true)?;
    Some(if picked == IGNORE { Value::Null } else { json!(picked) })
}

/// A number field where emptying it puts the attribute on "(Ignore)": the edit as the value to store, `null` for that.
fn number_or_ignore(ui: &mut Ui, salt: &str, label: &str, value: &Value, spec: Spec) -> Option<Value> {
    match number_edit(ui, salt, label, value.as_f64(), &spec.clearable(), true)? {
        Some(v) => Some(json!(v)),
        None => Some(Value::Null),
    }
}

/// The document's swatches, as select entries.
fn swatch_entries(app: &DesignApp) -> Vec<(String, String)> {
    app.session.active().map(|st| st.doc.swatches.iter().map(|s| (s.name.clone(), s.name.clone())).collect()).unwrap_or_default()
}

/// A stroke as `stroke_fields` and the style commands name its attributes.
fn stroke_value(s: &CellStroke) -> Map<String, Value> {
    let mut v = Map::new();
    v.insert("weight".into(), json!(s.weight));
    v.insert("color".into(), json!(s.color));
    v.insert("tint".into(), json!(s.tint));
    v.insert("type".into(), serde_json::to_value(s.kind.clone()).unwrap_or(Value::Null));
    v.insert("gapColor".into(), json!(s.gap_color));
    v.insert("gapTint".into(), json!(s.gap_tint));
    v.insert("overprint".into(), json!(s.overprint));
    v.insert("gapOverprint".into(), json!(s.gap_overprint));
    v
}

/// The attributes `a` sets, named as `stroke_value` names them.
fn stroke_attrs_value(a: &CellStrokeAttrs) -> Map<String, Value> {
    let mut v = Map::new();
    let mut put = |k: &str, x: Option<Value>| {
        if let Some(x) = x {
            v.insert(k.into(), x);
        }
    };
    put("weight", a.weight.map(|x| json!(x)));
    put("color", a.color.as_ref().map(|x| json!(x)));
    put("tint", a.tint.map(|x| json!(x)));
    put("type", a.kind.as_ref().and_then(|k| serde_json::to_value(k).ok()));
    put("gapColor", a.gap_color.as_ref().map(|x| json!(x)));
    put("gapTint", a.gap_tint.map(|x| json!(x)));
    put("overprint", a.overprint.map(|x| json!(x)));
    put("gapOverprint", a.gap_overprint.map(|x| json!(x)));
    v
}

/// The edges of a style's stroke as the `strokes` and `borders` parameters name them, in the order of
/// `CellStyle::strokes`, with their labels.
const EDGES: [(&str, &str); 4] = [("top", "Top"), ("left", "Left"), ("bottom", "Bottom"), ("right", "Right")];

/// Each edge a style sets: its uniform stroke with the edge's own attributes over it, empty where it sets none.
fn edge_values(uniform: Option<&CellStroke>, edges: &[CellStrokeAttrs; 4]) -> [Map<String, Value>; 4] {
    std::array::from_fn(|i| {
        let mut v = uniform.map(stroke_value).unwrap_or_default();
        v.extend(stroke_attrs_value(&edges[i]));
        v
    })
}

/// The edges of the style the form edits (`cell`, else table) and the edges its Based On (the one chosen in the dialog,
/// else the stored one) gives.
fn style_edges(app: &DesignApp, d: &Dialog, cell: bool) -> ([Map<String, Value>; 4], [Map<String, Value>; 4]) {
    let st = app.session.active();
    if cell {
        let style = draft_cell_style(app, d).unwrap_or_default();
        let inherited = chosen_base(d, style.based_on.as_deref()).zip(st).map(|(b, st)| {
            let base = designcraft_doc::resolve_cell_style(&st.doc.styles.cell, &b);
            edge_values(base.stroke.as_ref(), &base.strokes)
        });
        (edge_values(style.stroke.as_ref(), &style.strokes), inherited.unwrap_or_default())
    } else {
        let style = draft_table_style(app, d).unwrap_or_default();
        let inherited = chosen_base(d, style.based_on.as_deref()).zip(st).map(|(b, st)| {
            let base = st.doc.styles.resolve_table_style(&b);
            edge_values(base.border.as_ref(), &base.borders)
        });
        (edge_values(style.border.as_ref(), &style.borders), inherited.unwrap_or_default())
    }
}

/// What edge `i` shows, and whether the style sets it: the edits (the draft's `key` object, `null` for "(Ignore)") over
/// the style's own edge over what Based On gives over the default edge. An edge the style leaves out shows what Based On
/// gives, empty when that is nothing.
fn edge_shown(d: &Dialog, key: &str, own: &Map<String, Value>, inherited: &Map<String, Value>, i: usize) -> (Map<String, Value>, bool) {
    let under = |over: &[&Map<String, Value>]| {
        let mut v = stroke_value(&CellStroke::default());
        v.extend(inherited.clone());
        for m in over {
            v.extend((*m).clone());
        }
        v
    };
    let from_base = || if inherited.is_empty() { Map::new() } else { under(&[]) };
    match d.fields.get(key).and_then(|edges| edges.get(EDGES[i].0)) {
        Some(Value::Object(edits)) => (under(&[own, edits]), true),
        Some(_) => (from_base(), false),
        None if !own.is_empty() => (under(&[own]), true),
        None => (from_base(), false),
    }
}

/// Store an edit of edge `i` in the draft's `key` object.
fn put_edge(d: &mut Dialog, key: &str, i: usize, edit: Value) {
    let mut edges = d.fields.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
    edges.insert(EDGES[i].0.into(), edit);
    d.fields.insert(key.into(), Value::Object(edges));
}

/// The stroke of a style by edge (`key`: `strokes` or `borders`): an Edge select, then the chosen edge's "(Ignore)"
/// check box and its stroke fields. Each edge keeps its own setting; an edge on "(Ignore)" that Based On gives shows that
/// value and says so (`base` names that style), and editing it makes it the style's own.
fn edges_form(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, cell: bool, (key, salt): (&str, &str), base: &str) {
    let (own, inherited) = style_edges(app, d, cell);
    let choice_key = format!("{key}Edge");
    let edge_label = tr(app, "Edge:");
    let entries: Vec<(String, String)> = EDGES.iter().map(|(k, label)| ((*k).to_owned(), tr(app, label))).collect();
    let chosen = d.fields.get(&choice_key).and_then(Value::as_str).unwrap_or(EDGES[0].0).to_owned();
    field(ui, &edge_label, &format!("{salt}_edge"), |ui| {
        if let Some(picked) = pick(ui, &format!("{salt}_edge_pick"), &edge_label, &chosen, &entries, true) {
            d.fields.insert(choice_key.clone(), json!(picked));
        }
    });
    let chosen = d.fields.get(&choice_key).and_then(Value::as_str).unwrap_or(EDGES[0].0);
    let i = EDGES.iter().position(|(k, _)| chosen == *k).unwrap_or(0);
    let edge_salt = format!("{salt}_{}", EDGES[i].0);
    let (mut shown, set) = edge_shown(d, key, &own[i], &inherited[i], i);
    if let Some(on) = toggle(ui, &format!("{edge_salt}_ignore"), &tr(app, "(Ignore)"), Some(!set), true) {
        put_edge(d, key, i, if on { Value::Null } else { json!({}) });
        return;
    }
    // The overprint flags go along with an edit but are not offered here: without the keys the fields leave them out.
    shown.remove("overprint");
    shown.remove("gapOverprint");
    if shown.is_empty() {
        return;
    }
    if let Some((attribute, value)) = stroke::table_stroke_fields(app, ui, &edge_salt, &Value::Object(shown), true) {
        let mut edits = d.fields.get(key).and_then(|e| e.get(EDGES[i].0)).and_then(Value::as_object).cloned().unwrap_or_default();
        edits.insert(attribute.into(), value);
        put_edge(d, key, i, Value::Object(edits));
    }
    if !set {
        inherited_note(app, ui, base);
    }
}

/// The edges OK sends under `key`: in new mode every edge the style sets, else each edited edge (`null` for one put on
/// "(Ignore)"), each a whole stroke as the form shows it. `None` when there are none.
fn edges_param(app: &DesignApp, d: &Dialog, cell: bool, key: &str) -> Option<Value> {
    let (own, inherited) = style_edges(app, d, cell);
    let edited = d.fields.get(key).and_then(Value::as_object);
    let mut out = Map::new();
    for (i, (edge, _)) in EDGES.iter().enumerate() {
        let (shown, set) = edge_shown(d, key, &own[i], &inherited[i], i);
        if d.b("new") {
            if set {
                out.insert((*edge).into(), Value::Object(shown));
            }
        } else if edited.is_some_and(|e| e.contains_key(*edge)) {
            out.insert((*edge).into(), if set { Value::Object(shown) } else { Value::Null });
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// The Style Name, Based On and Shortcut fields every options form starts with. `styles` are the names Based On can
/// take; a built-in style keeps its name.
fn general_fields(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, base: &Value, styles: &[String], shortcut: (ShortcutKind, &str)) {
    let lang = app.ui.language.clone();
    let (name_label, based_label) = (tr(app, "Style Name:"), tr(app, "Based On:"));
    let plain_base = Value::Null;
    let plain = Attrs::new("", &plain_base);
    let built_in = matches!(shortcut.0, ShortcutKind::Table) && d.s("name") == designcraft_doc::BASIC_TABLE && !d.b("new");
    field(ui, &name_label, "style_name", |ui| text(ui, d, &plain, "rename", &name_label, !built_in));
    // No base is its own choice: the built-in style can hold formatting, so choosing it is not the same.
    let mut entries: Vec<(String, String)> = vec![(String::new(), tr(app, "No Base Style"))];
    entries.extend(styles.iter().map(|n| (n.clone(), crate::i18n::style_name(&lang, n).to_string())));
    let current =
        d.fields.get("basedOn").and_then(Value::as_str).map(str::to_owned).or_else(|| base.get("basedOn").and_then(Value::as_str).map(str::to_owned));
    let current = current.unwrap_or_default();
    field(ui, &based_label, "style_based_on", |ui| {
        if let Some(picked) = pick(ui, "table_style_based_on", &based_label, &current, &entries, true) {
            d.fields.insert("basedOn".into(), json!(picked));
        }
    });
    if let Some(st) = app.session.active() {
        let stored = base.get("shortcut").and_then(Value::as_str).unwrap_or_default().to_owned();
        shortcut_field(app, ui, d, &st.doc.styles, shortcut, &stored);
    }
}

/// The draft's fields but the status, to tell whether a form pass edited one.
fn fields_before(d: &Dialog) -> Map<String, Value> {
    d.fields.iter().filter(|(k, _)| *k != "status").map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The status line of the form, which an edit of a field since `before` takes away: the reason it showed was about the
/// fields as they were.
fn status_line(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, before: &Map<String, Value>) {
    if fields_before(d) != *before {
        d.fields.remove("status");
        d.announce_status = false;
    }
    let status = d.s("status");
    if !status.is_empty() {
        line(ui, &tr(app, &status));
    }
}

/// The names of the document's cell styles, `[None]` first.
fn cell_style_names(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.cell.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// The names of the document's table styles, `[Basic Table]` first.
fn table_style_names(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.table.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// The note "the style is gone" when an options form's style no longer exists.
fn no_style(app: &DesignApp, ui: &mut Ui, d: &Dialog) {
    line(ui, &tr(app, "No style named {name}").replace("{name}", &d.s("name")));
}

// ---------------------------------------------------------------------------------------------------------------------
// Cell Style Options

/// The sides of `insets`, in the order of the fields.
const INSET_SIDES: [&str; 4] = ["top", "left", "bottom", "right"];

/// The cell style attributes with one value each: the command parameter and the style's own key.
const CELL_ATTRS: [(&str, &str); 6] = [
    ("fill", "fill"),
    ("tint", "fillTint"),
    ("vj", "vj"),
    ("firstBaseline", "firstBaseline"),
    ("firstBaselineMin", "firstBaselineMin"),
    ("paragraphStyle", "paragraphStyle"),
];

/// What an inset side shows: the edit, else the style's own side, else the side Based On gives (with `true`).
fn inset_shown(d: &Dialog, style: &CellStyle, inherited: &[Option<f64>; 4], i: usize) -> (Option<f64>, bool) {
    let own = match d.fields.get("insets").and_then(|v| v.get(INSET_SIDES[i])) {
        Some(v) => v.as_f64(),
        None => style.inset_overrides[i].or(style.insets.map(|a| a[i])),
    };
    match own {
        Some(v) => (Some(v), false),
        None => (inherited[i], inherited[i].is_some()),
    }
}

fn cell_style_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if !on_opening_document(app, ui, d) {
        return None;
    }
    let Some(style) = draft_cell_style(app, d) else {
        no_style(app, ui, d);
        return None;
    };
    let name = style.name.clone();
    let before = fields_before(d);
    let own = serde_json::to_value(&style).unwrap_or_default();
    let lang = app.ui.language.clone();
    let styles: Vec<String> = cell_style_names(app).into_iter().filter(|n| *n != name).collect();
    let base_name = chosen_base(d, style.based_on.as_deref());
    // What the Based On chosen in the dialog gives, as the stroke lock follows it.
    let resolved_base = base_name.as_ref().zip(app.session.active()).map(|(b, st)| designcraft_doc::resolve_cell_style(&st.doc.styles.cell, b));
    let inherited = resolved_base.as_ref().and_then(|b| serde_json::to_value(b).ok()).unwrap_or_default();
    let inherited_insets = resolved_base.as_ref().map(|b| b.inset_overrides).unwrap_or_default();
    let base_label = base_name.clone().unwrap_or_default();
    let paragraph_styles: Vec<(String, String)> = app
        .session
        .active()
        .map(|st| st.doc.styles.paragraph.iter().map(|p| (p.name.clone(), crate::i18n::style_name(&lang, &p.name).to_string())).collect())
        .unwrap_or_default();
    let vj_options: Vec<(String, String)> = [("top", "Top"), ("center", "Center"), ("bottom", "Bottom"), ("justify", "Justify")]
        .iter()
        .map(|(v, c)| ((*v).to_owned(), tr(app, c)))
        .collect();
    let baseline_options: Vec<(String, String)> = [
        ("ascent", "Ascent"),
        ("capHeight", "Cap Height"),
        ("leading", "Leading"),
        ("xHeight", "x Height"),
        ("fixed", "Fixed"),
        ("emboxHeight", "Em Box Height"),
    ]
    .iter()
    .map(|(v, c)| ((*v).to_owned(), tr(app, c)))
    .collect();
    let swatches = swatch_entries(app);
    let (fill_label, tint_label, vj_label, para_label, offset_label, min_label) =
        (tr(app, "Color"), tr(app, "Tint"), tr(app, "Vertical Justification:"), tr(app, "Paragraph Style:"), tr(app, "Offset:"), tr(app, "Min:"));
    let inset_labels = ["Top", "Left", "Bottom", "Right"].map(|l| tr(app, l));
    let inh = Inherit { own: &own, inherited: &inherited, base: &base_label };
    Stack::new().id_salt("cell_style_options").fill_width().show(ui, |ui, _| {
        Section::new(tr(app, "General")).id_salt("cell_style_general").show(ui, |ui, _| {
            general_fields(app, ui, d, &own, &styles, (ShortcutKind::Cell, name.as_str()));
            field(ui, &para_label, "cell_style_paragraph", |ui| {
                one(app, ui, d, &inh, CELL_ATTRS[5], |ui, v| pick_or_ignore(app, ui, "cell_style_paragraph_pick", &para_label, v, &paragraph_styles));
            });
        });
        Section::new(tr(app, "Text")).id_salt("cell_style_text").show(ui, |ui, _| {
            // Each side shows the edit over the style's value, inherited ones included, and an edit sends that side
            // alone: the other sides keep their value and what they inherit.
            GroupBox::new(tr(app, "Cell Insets"), None).id_salt("cell_style_insets").show(ui, |ui, _| {
                for (i, (label, side)) in inset_labels.iter().zip(INSET_SIDES).enumerate() {
                    let (value, from_base) = inset_shown(d, &style, &inherited_insets, i);
                    field(ui, label, &format!("cell_style_inset{i}"), |ui| {
                        let spec = Spec::real(0.0, 1000.0).unit("pt").clearable();
                        if let Some(edit) = number_edit(ui, &format!("cell_style_inset{i}"), label, value, &spec, true) {
                            let mut sides = d.fields.get("insets").and_then(Value::as_object).cloned().unwrap_or_default();
                            sides.insert(side.into(), edit.map_or(Value::Null, |v| json!(v)));
                            d.fields.insert("insets".into(), Value::Object(sides));
                        }
                    });
                    if from_base {
                        inherited_note(app, ui, &base_label);
                    }
                }
            });
            field(ui, &vj_label, "cell_style_vj", |ui| {
                one(app, ui, d, &inh, CELL_ATTRS[2], |ui, v| pick_or_ignore(app, ui, "cell_style_vj_pick", &vj_label, v, &vj_options));
            });
            GroupBox::new(tr(app, "First Baseline"), None).id_salt("cell_style_first_baseline").show(ui, |ui, _| {
                field(ui, &offset_label, "cell_style_baseline", |ui| {
                    one(app, ui, d, &inh, CELL_ATTRS[3], |ui, v| {
                        pick_or_ignore(app, ui, "cell_style_baseline_pick", &offset_label, v, &baseline_options)
                    });
                });
                field(ui, &min_label, "cell_style_baseline_min", |ui| {
                    one(app, ui, d, &inh, CELL_ATTRS[4], |ui, v| {
                        number_or_ignore(ui, "cell_style_baseline_min", &min_label, v, Spec::real(0.0, 8640.0).unit("pt"))
                    });
                });
            });
        });
        Section::new(tr(app, "Strokes and Fills")).id_salt("cell_style_strokes_fills").show(ui, |ui, _| {
            GroupBox::new(tr(app, "Cell Stroke"), None).id_salt("cell_style_stroke").show(ui, |ui, _| {
                edges_form(app, ui, d, true, ("strokes", "cell_style_stroke"), &base_label);
            });
            GroupBox::new(tr(app, "Cell Fill"), None).id_salt("cell_style_fill").show(ui, |ui, _| {
                field(ui, &fill_label, "cell_style_fill_color", |ui| {
                    one(app, ui, d, &inh, CELL_ATTRS[0], |ui, v| pick_or_ignore(app, ui, "cell_style_fill", &fill_label, v, &swatches));
                });
                field(ui, &tint_label, "cell_style_fill_tint", |ui| {
                    one(app, ui, d, &inh, CELL_ATTRS[1], |ui, v| {
                        number_or_ignore(ui, "cell_style_tint", &tint_label, v, Spec::whole(0.0, 100.0).scaled(100.0).unit("%"))
                    });
                });
            });
        });
        status_line(app, ui, d, &before);
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Table Style Options

/// The regions of a table style, each set to a cell style: the draft key and the label.
const REGIONS: [(&str, &str); 5] =
    [("header", "Header Rows"), ("footer", "Footer Rows"), ("body", "Body Rows"), ("leftColumn", "Left Column"), ("rightColumn", "Right Column")];

/// The flags of the regions that can take the body's cell style.
const SAME_AS_BODY_FLAGS: [&str; 4] = ["headerSameAsBody", "footerSameAsBody", "leftColumnSameAsBody", "rightColumnSameAsBody"];

/// The choice of a region that takes the body's cell style; no cell style has this name.
const SAME_AS_BODY: &str = "\u{0}same-as-body";

/// An alternating pattern of a table style: its command parameter (the draft key), whether it holds strokes (else
/// fills), and its labels.
struct Pattern {
    key: &'static str,
    strokes: bool,
    switch: &'static str,
    first: &'static str,
    next: &'static str,
    skip_first: &'static str,
    skip_last: &'static str,
}

const ROW_LABELS: [&str; 4] = ["First Rows", "Next Rows", "Skip First Rows", "Skip Last Rows"];
const COLUMN_LABELS: [&str; 4] = ["First Columns", "Next Columns", "Skip First Columns", "Skip Last Columns"];

const fn pattern(key: &'static str, strokes: bool, switch: &'static str, labels: [&'static str; 4]) -> Pattern {
    Pattern { key, strokes, switch, first: labels[0], next: labels[1], skip_first: labels[2], skip_last: labels[3] }
}

/// The patterns in the order of `pattern_values`.
const PATTERNS: [Pattern; 4] = [
    pattern("rowStrokes", true, "Row Strokes", ROW_LABELS),
    pattern("columnStrokes", true, "Column Strokes", COLUMN_LABELS),
    pattern("altRows", false, "Alternating Row Fills", ROW_LABELS),
    pattern("altCols", false, "Alternating Column Fills", COLUMN_LABELS),
];

/// The settings of an alternating stroke pattern as its command parameter names them.
fn strokes_value(a: &AltStrokesAttrs) -> Value {
    let mut v = Map::new();
    for (k, x) in [("first", a.first), ("next", a.next), ("skipFirst", a.skip_first), ("skipLast", a.skip_last)] {
        if let Some(x) = x {
            v.insert(k.into(), json!(x));
        }
    }
    for (k, s) in [("firstStroke", &a.first_stroke), ("nextStroke", &a.next_stroke)] {
        if !s.is_empty() {
            v.insert(k.into(), Value::Object(stroke_attrs_value(s)));
        }
    }
    Value::Object(v)
}

/// The patterns `s` sets, in the order of [`PATTERNS`], each as its command parameter; an empty object where it sets
/// none. The row fills are the complete legacy value with the partial attributes over it.
fn pattern_values(s: &TableStyle) -> [Value; 4] {
    let mut rows: AltFillsAttrs =
        s.alt_rows.as_ref().and_then(|f| serde_json::to_value(f).ok()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    rows.merge(&s.row_fills);
    [
        strokes_value(&s.row_strokes),
        strokes_value(&s.column_strokes),
        serde_json::to_value(rows).unwrap_or_default(),
        serde_json::to_value(&s.column_fills).unwrap_or_default(),
    ]
}

/// The settings a pattern starts with when it is taken off "(Ignore)".
fn pattern_start(p: &Pattern) -> Value {
    if p.strokes {
        // Both runs start with the same stroke, so a pattern just turned on is one the table draws.
        let d = designcraft_doc::AltStrokes::default();
        let s = designcraft_doc::AltStrokes { first: 1, next: 1, next_stroke: d.first_stroke.clone(), ..d };
        strokes_value(&AltStrokesAttrs::from_strokes(&s))
    } else {
        serde_json::to_value(designcraft_doc::AltFills::default()).unwrap_or_default()
    }
}

fn is_set(v: &Value) -> bool {
    v.as_object().is_some_and(|o| !o.is_empty())
}

/// Pattern `own` over `under`, setting by setting; the stroke settings of a run (`firstStroke`, `nextStroke`) merge
/// setting by setting too. The commands take a pattern as a whole, so a style that sets part of one sends it composed
/// with what its Based On style gives.
fn compose_pattern(under: &Value, own: &Value) -> Value {
    let mut out = under.as_object().cloned().unwrap_or_default();
    for (k, v) in own.as_object().into_iter().flatten() {
        match (out.get_mut(k), v) {
            (Some(Value::Object(base)), Value::Object(set)) => base.extend(set.clone()),
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

/// One alternating pattern under an "(Ignore)" check box. An edit stores the whole pattern in the draft (`null` for
/// "(Ignore)"); a pattern the style leaves to Based On shows the inherited one, and an edit of it makes it the style's.
/// A pattern the style sets part of shows and stores it composed with the inherited one.
fn pattern_form(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, p: &Pattern, own: &Value, inherited: &Value, base: &str) {
    let set = d.fields.get(p.key).cloned().unwrap_or_else(|| own.clone());
    let from_base = !is_set(&set) && is_set(inherited);
    if let Some(on) = toggle(ui, &format!("table_style_{}_ignore", p.key), &tr(app, "(Ignore)"), Some(!is_set(&set)), true) {
        let start = if from_base { inherited.clone() } else { pattern_start(p) };
        d.fields.insert(p.key.into(), if on { Value::Null } else { start });
        return;
    }
    let shown = if from_base { inherited.clone() } else { compose_pattern(inherited, &set) };
    let Some(mut pattern) = shown.as_object().filter(|o| !o.is_empty()).cloned() else { return };
    let before = pattern.clone();
    // Every count takes 0: no first fills turns the fill pattern off, which "(Ignore)" does not when Based On gives one.
    let count = |ui: &mut Ui, pattern: &mut Map<String, Value>, key: &str, label: &str| {
        let label = tr(app, label);
        field(ui, &label, &format!("table_style_{}_{key}", p.key), |ui| {
            let shown = pattern.get(key).and_then(Value::as_f64);
            if let Some(Some(v)) = number_edit(ui, &format!("table_style_{}_{key}", p.key), &label, shown, &Spec::whole(0.0, 9999.0), true) {
                pattern.insert(key.into(), json!(v.max(0.0) as u64));
            }
        });
    };
    for (run, label) in [("first", p.first), ("next", p.next)] {
        count(ui, &mut pattern, run, label);
        let salt = format!("table_style_{}_{run}", p.key);
        if p.strokes {
            let key = format!("{run}Stroke");
            let sub = pattern.get(&key).cloned().unwrap_or_else(|| json!({}));
            // The overprint flags go along with an edit but are not offered here, as in the edge form.
            let mut fields = sub.clone();
            if let Some(o) = fields.as_object_mut() {
                o.remove("overprint");
                o.remove("gapOverprint");
            }
            if let Some((attribute, value)) = stroke::table_stroke_fields(app, ui, &salt, &fields, true) {
                let mut sub = sub.as_object().cloned().unwrap_or_default();
                sub.insert(attribute.into(), value);
                pattern.insert(key, Value::Object(sub));
            }
        } else {
            let (color, tint) = (format!("{run}Color"), format!("{run}Tint"));
            let (color_label, tint_label) = (tr(app, "Color"), tr(app, "Tint"));
            field(ui, &color_label, &format!("{salt}_color"), |ui| {
                let current = pattern.get(&color).and_then(Value::as_str).map(str::to_owned);
                if let Some(name) = stroke::swatch_select(app, ui, &salt, &color_label, current.as_deref()) {
                    pattern.insert(color.clone(), json!(name));
                }
            });
            field(ui, &tint_label, &format!("{salt}_tint"), |ui| {
                if let Some(t) = stroke::percent_field(ui, &salt, &tint_label, pattern.get(&tint).and_then(Value::as_f64)) {
                    pattern.insert(tint.clone(), json!(t / 100.0));
                }
            });
        }
    }
    count(ui, &mut pattern, "skipFirst", p.skip_first);
    count(ui, &mut pattern, "skipLast", p.skip_last);
    if pattern != before {
        d.fields.insert(p.key.into(), Value::Object(pattern));
    }
    if from_base {
        inherited_note(app, ui, base);
    }
}

fn table_style_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if !on_opening_document(app, ui, d) {
        return None;
    }
    let Some(style) = draft_table_style(app, d) else {
        no_style(app, ui, d);
        return None;
    };
    let name = style.name.clone();
    let before = fields_before(d);
    let own = serde_json::to_value(&style).unwrap_or_default();
    let lang = app.ui.language.clone();
    let styles: Vec<String> = table_style_names(app).into_iter().filter(|n| *n != name).collect();
    let base_name = chosen_base(d, style.based_on.as_deref());
    let resolved_base = base_name.as_ref().zip(app.session.active()).map(|(b, st)| st.doc.styles.resolve_table_style(b));
    let inherited = resolved_base.as_ref().and_then(|b| serde_json::to_value(b).ok()).unwrap_or_default();
    let own_patterns = pattern_values(&style);
    let inherited_patterns = resolved_base.as_ref().map(pattern_values).unwrap_or_default();
    let base_label = base_name.clone().unwrap_or_default();
    let inh = Inherit { own: &own, inherited: &inherited, base: &base_label };
    let cell_styles: Vec<(String, String)> =
        cell_style_names(app).into_iter().map(|n| (n.clone(), crate::i18n::style_name(&lang, &n).to_string())).collect();
    let ignore = (IGNORE.to_owned(), tr(app, "(Ignore)"));
    let mut plain: Vec<(String, String)> = vec![ignore.clone()];
    plain.extend(cell_styles.iter().cloned());
    // The regions that can take the body's cell style have it as a choice.
    let mut with_same: Vec<(String, String)> = vec![ignore, (SAME_AS_BODY.to_owned(), tr(app, "Same as Body"))];
    with_same.extend(cell_styles.iter().cloned());
    let region_labels = REGIONS.map(|(_, label)| format!("{}:", tr(app, label)));
    let (before_label, after_label) = (tr(app, "Space Before:"), tr(app, "Space After:"));
    Stack::new().id_salt("table_style_options").fill_width().show(ui, |ui, _| {
        Section::new(tr(app, "General")).id_salt("table_style_general").show(ui, |ui, _| {
            general_fields(app, ui, d, &own, &styles, (ShortcutKind::Table, name.as_str()));
            GroupBox::new(tr(app, "Cell Styles"), None).id_salt("table_style_regions").show(ui, |ui, _| {
                for ((key, _), label) in REGIONS.iter().zip(&region_labels) {
                    // The body is the style the other regions can take.
                    let same_key = (*key != "body").then(|| format!("{key}SameAsBody"));
                    // A region on Same as Body gets the body's style, whatever name it stores. The flag is the draft's,
                    // else off for a cell style named in the draft, else the style's own; a region put on "(Ignore)" in
                    // the draft, or a style that leaves the flag out, takes it from Based On (with `true`).
                    let (same, same_from_base) = same_key.as_ref().map_or((false, false), |k| {
                        let from_base = inherited.get(k).and_then(Value::as_bool) == Some(true);
                        match (d.fields.get(k).and_then(Value::as_bool), d.fields.get(*key)) {
                            (Some(b), _) => (b, false),
                            (None, Some(Value::Null)) => (from_base, from_base),
                            (None, Some(_)) => (false, false),
                            (None, None) => own.get(k).and_then(Value::as_bool).map_or((from_base, from_base), |b| (b, false)),
                        }
                    });
                    let (value, from_base) = attr(d, &own, &inherited, key, key);
                    field(ui, label, &format!("table_style_{key}"), |ui| {
                        let current = if same { SAME_AS_BODY } else { value.as_str().unwrap_or(IGNORE) };
                        let options = if same_key.is_some() { &with_same } else { &plain };
                        let Some(picked) = pick(ui, &format!("table_style_{key}_pick"), label, current, options, true) else { return };
                        match &same_key {
                            Some(k) if picked == SAME_AS_BODY => {
                                d.fields.remove(*key);
                                d.fields.insert(k.clone(), json!(true));
                            }
                            // Taking the region out of the style takes its Same as Body flag with it.
                            _ if picked == IGNORE => {
                                d.fields.insert((*key).into(), Value::Null);
                                if let Some(k) = &same_key {
                                    d.fields.remove(k);
                                }
                            }
                            _ => {
                                if let Some(k) = &same_key {
                                    d.fields.remove(k);
                                }
                                d.fields.insert((*key).into(), json!(picked));
                            }
                        }
                    });
                    let inherits = if same { same_from_base } else { from_base };
                    if inherits {
                        inherited_note(app, ui, &base_label);
                    }
                }
            });
        });
        Section::new(tr(app, "Table Setup")).id_salt("table_style_setup").show(ui, |ui, _| {
            GroupBox::new(tr(app, "Table Border"), None).id_salt("table_style_border").show(ui, |ui, _| {
                edges_form(app, ui, d, false, ("borders", "table_style_border"), &base_label);
            });
            for (key, label) in [("spaceBefore", &before_label), ("spaceAfter", &after_label)] {
                field(ui, label, &format!("table_style_{key}"), |ui| {
                    one(app, ui, d, &inh, (key, key), |ui, v| {
                        number_or_ignore(ui, &format!("table_style_{key}"), label, v, Spec::real(-1000.0, 1000.0).unit("pt"))
                    });
                });
            }
        });
        for (i, title) in [(0, "Row Strokes"), (1, "Column Strokes")] {
            Section::new(tr(app, title)).id_salt(("table_style_strokes", i)).show(ui, |ui, _| {
                pattern_form(app, ui, d, &PATTERNS[i], &own_patterns[i], &inherited_patterns[i], &base_label);
            });
        }
        Section::new(tr(app, "Fills")).id_salt("table_style_fills").show(ui, |ui, _| {
            for i in [2, 3] {
                GroupBox::new(tr(app, PATTERNS[i].switch), None).id_salt(("table_style_fills", i)).show(ui, |ui, _| {
                    pattern_form(app, ui, d, &PATTERNS[i], &own_patterns[i], &inherited_patterns[i], &base_label);
                });
            }
        });
        status_line(app, ui, d, &before);
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Delete styles

/// Whether the delete form's replacement is the built-in "no style" one, the only one Preserve Formatting applies to.
fn replaces_with_built_in(d: &Dialog, cell: bool) -> bool {
    let replace = d.s("replaceWith");
    replace.is_empty() || replace == if cell { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE }
}

fn delete_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, cell: bool) -> Option<bool> {
    if !on_opening_document(app, ui, d) {
        return None;
    }
    let name = d.s("name");
    let before = fields_before(d);
    let lang = app.ui.language.clone();
    let question = crate::i18n::tr(&lang, if cell { "Delete the cell style \"{name}\"?" } else { "Delete the table style \"{name}\"?" })
        .replace("{name}", crate::i18n::style_name(&lang, &name));
    let st = app.session.active()?;
    fn uses(
        styles: &designcraft_doc::Styles,
        tables: &std::collections::BTreeMap<u64, std::sync::Arc<designcraft_doc::Table>>,
        name: &str,
        cell: bool,
        depth: usize,
    ) -> bool {
        // A linked cell that stores no style name (as an IDML import leaves one) takes the region styles its place gives it.
        let cell_uses = |t: &designcraft_doc::Table| {
            let regions = styles.table_style_of(t);
            let nc = t.columns.len().max(1);
            t.cells.iter().enumerate().any(|(i, c)| {
                c.style == name || (c.style.is_empty() && !c.unlinked && regions.region_styles(t, i / nc, i % nc).iter().any(|n| n == name))
            })
        };
        tables.values().any(|t| {
            (if cell { cell_uses(t) } else { t.style == name })
                || (depth < designcraft_doc::TABLE_LOOKUP_DEPTH && t.cells.iter().any(|c| uses(styles, &c.text.tables, name, cell, depth + 1)))
        })
    }
    let in_use = st.doc.stories.values().any(|s| uses(&st.doc.styles, &s.tables, &name, cell, 0));
    let names: Vec<String> = if cell { cell_style_names(app) } else { table_style_names(app) }.into_iter().filter(|n| *n != name).collect();
    let default = if cell { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE };
    if !d.fields.contains_key("replaceWith") {
        d.fields.insert("replaceWith".into(), json!(default));
    }
    let entries: Vec<(String, String)> = names.iter().map(|n| (n.clone(), crate::i18n::style_name(&lang, n).to_string())).collect();
    let replace = d.s("replaceWith");
    let prompt = crate::i18n::tr(
        &lang,
        match (in_use, cell) {
            (true, true) => "This style is in use. Cells using it will be reassigned to:",
            (true, false) => "This style is in use. Tables using it will be reassigned to:",
            (false, _) => "Replace with:",
        },
    )
    .to_string();
    let (preserve_label, only_built_in) = (
        tr(app, "Preserve Formatting"),
        tr(app, if cell { "Applies only when replacing with [None]" } else { "Applies only when replacing with [Basic Table]" }),
    );
    Stack::new().id_salt(("delete_table_style", cell)).fill_width().show(ui, |ui, _| {
        line(ui, &question);
        message(ui, &prompt, false);
        if let Some(next) = pick(ui, if cell { "delete_cell_replace" } else { "delete_table_replace" }, &prompt, &replace, &entries, true) {
            d.fields.insert("replaceWith".into(), json!(next));
        }
        // Keeping the look only means something when the cells or tables take no other style.
        let built_in = replaces_with_built_in(d, cell);
        let preserve = built_in && d.fields.get("preserveFormatting").and_then(Value::as_bool).unwrap_or(true);
        if let Some(on) = toggle(ui, if cell { "delete_cell_preserve" } else { "delete_table_preserve" }, &preserve_label, Some(preserve), built_in) {
            d.fields.insert("preserveFormatting".into(), json!(on));
        }
        if !built_in {
            message(ui, &only_built_in, false);
        }
        status_line(app, ui, d, &before);
    });
    None
}

fn delete_cell_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    delete_style(app, ui, d, true)
}

fn delete_table_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    delete_style(app, ui, d, false)
}

// ---------------------------------------------------------------------------------------------------------------------
// OK

/// The draft's Shortcut, when it was changed (`""` clears it).
fn shortcut_param(d: &Dialog) -> Option<Value> {
    d.fields.get("shortcut").filter(|v| v.is_string()).cloned()
}

/// `style.cell.create` or `style.table.create` for a new-mode form: the trimmed name, Based On, Shortcut and every
/// attribute not on "(Ignore)".
fn create_params(app: &DesignApp, d: &Dialog, cell: bool) -> Value {
    // The name as typed: the command refuses an empty or reserved one and the form stays open with the reason.
    let mut params = json!({"name": d.s("rename").trim()});
    if let Some(b) = d.fields.get("basedOn").and_then(Value::as_str).filter(|b| !b.is_empty()) {
        params["basedOn"] = json!(b);
    }
    if let Some(sc) = shortcut_param(d).filter(|v| v.as_str() != Some("")) {
        params["shortcut"] = sc;
    }
    // Each attribute: the edit, else the prefilled value.
    let put = |params: &mut Value, key: &str, prefilled: Option<&Value>| {
        let v = d.fields.get(key).or(prefilled).cloned().unwrap_or(Value::Null);
        if !v.is_null() && !v.as_object().is_some_and(Map::is_empty) {
            params[key] = v;
        }
    };
    if cell {
        let style = draft_cell_style(app, d).unwrap_or_default();
        let own = serde_json::to_value(&style).unwrap_or_default();
        for (key, own_key) in CELL_ATTRS {
            put(&mut params, key, own.get(own_key));
        }
        let mut sides = Map::new();
        for (i, side) in INSET_SIDES.iter().enumerate() {
            if let (Some(v), false) = inset_shown(d, &style, &[None; 4], i) {
                sides.insert((*side).into(), json!(v));
            }
        }
        if !sides.is_empty() {
            params["insets"] = Value::Object(sides);
        }
        if let Some(edges) = edges_param(app, d, true, "strokes") {
            params["strokes"] = edges;
        }
    } else {
        let style = draft_table_style(app, d).unwrap_or_default();
        let own = serde_json::to_value(&style).unwrap_or_default();
        for key in REGIONS.iter().map(|(k, _)| *k).chain(SAME_AS_BODY_FLAGS).chain(["spaceBefore", "spaceAfter"]) {
            put(&mut params, key, own.get(key));
        }
        let base = chosen_base(d, style.based_on.as_deref());
        let inherited = base.zip(app.session.active()).map(|(b, st)| pattern_values(&st.doc.styles.resolve_table_style(&b))).unwrap_or_default();
        for ((p, own), under) in PATTERNS.iter().zip(pattern_values(&style)).zip(inherited) {
            // A pattern the style sets part of goes composed, as the form shows it; one it leaves out stays inherited.
            let own = if is_set(&own) { compose_pattern(&under, &own) } else { own };
            put(&mut params, p.key, Some(&own));
        }
        if let Some(edges) = edges_param(app, d, false, "borders") {
            params["borders"] = edges;
        }
    }
    params
}

/// `style.cell.edit` or `style.table.edit` for an options form: the name, a new name, and the edited attributes.
fn edit_params(app: &DesignApp, d: &Dialog, cell: bool) -> Value {
    let name = d.s("name");
    let mut params = json!({"name": name});
    // A cleared name goes to the command, which refuses it, instead of keeping the old name.
    let rename = d.s("rename").trim().to_owned();
    if rename != name {
        params["rename"] = json!(rename);
    }
    let keys: Vec<&str> = if cell {
        CELL_ATTRS.iter().map(|(k, _)| *k).chain(["insets"]).collect()
    } else {
        REGIONS.iter().map(|(k, _)| *k).chain(SAME_AS_BODY_FLAGS).chain(["spaceBefore", "spaceAfter"]).chain(PATTERNS.iter().map(|p| p.key)).collect()
    };
    // An attribute put on "(Ignore)" goes as `null`, which takes it out of the style.
    for key in keys {
        if let Some(v) = d.fields.get(key) {
            params[key] = v.clone();
        }
    }
    // The empty choice is no base; a built-in style is sent by name.
    if let Some(v) = d.fields.get("basedOn") {
        params["basedOn"] = if v.as_str() == Some("") { Value::Null } else { v.clone() };
    }
    if let Some(sc) = shortcut_param(d) {
        params["shortcut"] = sc;
    }
    let edges_key = if cell { "strokes" } else { "borders" };
    if let Some(edges) = edges_param(app, d, cell, edges_key) {
        params[edges_key] = edges;
    }
    params
}

/// OK of an options form or a delete form; the form stays open, with the reason, when the command refuses.
pub(crate) fn confirm(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let cell = matches!(d.id.as_str(), "cellStyleOptions" | "deleteCellStyle");
    let kind = if cell { "cell" } else { "table" };
    let result = if active_document(app) != d.document {
        Err(tr(app, "The document this dialog opened on is no longer active."))
    } else if d.id.starts_with("delete") {
        let replace = d.s("replaceWith");
        let default = if cell { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE };
        let mut params = json!({"name": d.s("name"), "replaceWith": if replace.is_empty() { default } else { replace.as_str() }});
        if replaces_with_built_in(&d, cell) {
            params["preserveFormatting"] = json!(d.fields.get("preserveFormatting").and_then(Value::as_bool).unwrap_or(true));
        }
        app.run(&format!("style.{kind}.delete"), params)
    } else if d.b("new") {
        let params = create_params(app, &d, cell);
        app.run(&format!("style.{kind}.create"), params)
    } else {
        let params = edit_params(app, &d, cell);
        app.run(&format!("style.{kind}.edit"), params)
    };
    if let Err(e) = &result {
        // Keep the dialog open with the reason (a taken name, a based-on loop, a taken shortcut).
        let mut d = d;
        d.fields.insert("status".into(), json!(e));
        d.announce_status = true;
        app.ui.dialog = Some(d);
    }
    result
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use serde_json::json;

    use super::super::framework::style_forms::tests::{app_of, choose, click, dialog, journal, open, shows, type_into};

    fn cell_style(h: &super::super::framework::style_forms::tests::Window, name: &str) -> Option<designcraft_doc::CellStyle> {
        h.state().session.active().unwrap().doc.styles.cell.iter().find(|c| c.name == name).cloned()
    }

    #[test]
    fn every_table_style_dialog_has_a_framework_form() {
        for id in super::IDS {
            assert!(super::super::framework::form(id).is_some(), "{id} is registered with the host");
        }
    }

    #[test]
    fn cell_style_options_rename_and_rebase_in_one_edit_and_a_taken_name_keeps_the_dialog_open() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
        app.run("style.cell.create", json!({"name": "Other"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        let mut h = open(app);
        assert!(shows(&h, "Style Name:"));
        assert_eq!(dialog(&h).s("rename"), "Shaded", "the field starts at the style's name");

        type_into(&mut h, Role::TextInput, "Style Name:", "Other");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_some(), "a taken name keeps the dialog open");
        assert!(!dialog(&h).s("status").is_empty(), "and says why");
        assert!(cell_style(&h, "Shaded").is_some());

        type_into(&mut h, Role::TextInput, "Style Name:", "Dark");
        choose(&mut h, "Based On:", "Other");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(cell_style(&h, "Shaded").is_none());
        let dark = cell_style(&h, "Dark").expect("renamed");
        assert_eq!((dark.based_on.as_deref(), dark.fill.as_deref()), (Some("Other"), Some("[Black]")), "the settings it had stay");
        let edits = journal(&h, "style.cell.edit");
        assert_eq!(edits.last().unwrap()["rename"], "Dark");
    }

    #[test]
    fn table_style_options_set_the_cell_style_of_a_region() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Head"})).unwrap();
        app.run("style.table.create", json!({"name": "Data"})).unwrap();
        super::open_options(&mut app, false, "Data");
        let mut h = open(app);
        choose(&mut h, "Header Rows:", "Head");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let styles = &h.state().session.active().unwrap().doc.styles;
        assert_eq!(styles.table.iter().find(|t| t.name == "Data").unwrap().header.as_deref(), Some("Head"));
    }

    #[test]
    fn a_region_on_same_as_body_shows_it_and_can_be_put_back_there() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Head"})).unwrap();
        app.run("style.table.create", json!({"name": "Data", "header": "Head"})).unwrap();
        let doc = std::sync::Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
        doc.styles_mut().table.iter_mut().find(|t| t.name == "Data").unwrap().header_same_as_body = Some(true);
        super::open_options(&mut app, false, "Data");
        let mut h = open(app);
        let header = |h: &super::super::framework::style_forms::tests::Window| {
            h.state().session.active().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").unwrap().header_same_as_body
        };
        let picked = |h: &super::super::framework::style_forms::tests::Window| h.get_by_role_and_label(Role::ComboBox, "Header Rows:").value();
        assert_eq!(picked(&h).as_deref(), Some("Same as Body"), "the header takes the body's style, not the one it stores");
        choose(&mut h, "Header Rows:", "Head");
        click(&mut h, Role::Button, "OK");
        assert_eq!(header(&h), Some(false), "a cell style of its own");

        super::open_options(h.state_mut(), false, "Data");
        h.run();
        choose(&mut h, "Header Rows:", "Same as Body");
        click(&mut h, Role::Button, "OK");
        assert_eq!(header(&h), Some(true), "back on the body's style");
    }

    #[test]
    fn a_refusal_goes_when_the_user_changes_a_field() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
        app.run("style.cell.create", json!({"name": "Other"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        let mut h = open(app);
        type_into(&mut h, Role::TextInput, "Style Name:", "Other");
        click(&mut h, Role::Button, "OK");
        assert!(!dialog(&h).s("status").is_empty(), "refused, with the reason");
        type_into(&mut h, Role::TextInput, "Style Name:", "Fresh");
        assert!(dialog(&h).s("status").is_empty(), "the reason is gone once the name changed");
    }

    #[test]
    fn the_inset_fields_follow_the_based_on_chosen_in_the_dialog() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Tight", "insets": [1, 1, 1, 1]})).unwrap();
        app.run("style.cell.create", json!({"name": "Roomy", "insets": [9, 9, 9, 9]})).unwrap();
        app.run("style.cell.create", json!({"name": "Child", "basedOn": "Tight"})).unwrap();
        super::open_options(&mut app, true, "Child");
        let mut h = open(app);
        let top = |h: &super::super::framework::style_forms::tests::Window| h.get_by_role_and_label(Role::SpinButton, "Top").value();
        let before = top(&h);
        choose(&mut h, "Based On:", "Roomy");
        assert_ne!(top(&h), before, "the Top field shows what the chosen base gives");
    }

    #[test]
    fn deleting_a_cell_style_takes_the_chosen_replacement_and_cancel_deletes_nothing() {
        let setup = || {
            let mut app = app_of();
            app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
            app.run("style.cell.create", json!({"name": "Plain"})).unwrap();
            super::open_delete(&mut app, true, "Shaded");
            app
        };
        let mut h = open(setup());
        assert_eq!(dialog(&h).s("replaceWith"), designcraft_doc::NO_CELL_STYLE, "the default replacement");
        click(&mut h, Role::Button, "Cancel");
        assert!(cell_style(&h, "Shaded").is_some(), "Cancel deletes nothing");

        let mut h = open(setup());
        choose(&mut h, "Replace with:", "Plain");
        assert_eq!(dialog(&h).s("replaceWith"), "Plain");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(cell_style(&h, "Shaded").is_none());
        assert_eq!(journal(&h, "style.cell.delete"), [json!({"name": "Shaded", "replaceWith": "Plain"})]);
    }

    #[test]
    fn deleting_a_table_style_rebases_the_styles_based_on_it_onto_the_replacement() {
        let mut app = app_of();
        app.run("style.table.create", json!({"name": "Data"})).unwrap();
        app.run("style.table.create", json!({"name": "Ruled"})).unwrap();
        app.run("style.table.create", json!({"name": "Boxed", "basedOn": "Ruled"})).unwrap();
        super::open_delete(&mut app, false, "Ruled");
        let mut h = open(app);
        choose(&mut h, "Replace with:", "Data");
        click(&mut h, Role::Button, "OK");
        let styles = &h.state().session.active().unwrap().doc.styles;
        assert!(styles.table.iter().all(|t| t.name != "Ruled"));
        assert_eq!(styles.table.iter().find(|t| t.name == "Boxed").unwrap().based_on.as_deref(), Some("Data"));
    }

    #[test]
    fn a_cleared_style_name_is_refused_with_the_dialog_kept_open() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        let mut h = open(app);
        // The framework's text field cannot be emptied by typing here, so the draft is set as the field would.
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("rename".into(), json!("  "));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_some(), "the dialog stays");
        assert!(!dialog(&h).s("status").is_empty(), "and says why");
        assert!(cell_style(&h, "Shaded").is_some(), "the style keeps its name");
    }

    #[test]
    fn editing_one_inset_side_sends_that_side_and_the_inherited_ones_stay() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Base", "insets": [6, 7, 8, 9]})).unwrap();
        app.run("style.cell.create", json!({"name": "Roomy", "basedOn": "Base"})).unwrap();
        super::open_options(&mut app, true, "Roomy");
        let mut h = open(app);
        type_into(&mut h, Role::SpinButton, "Top", "4");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let roomy = cell_style(&h, "Roomy").unwrap();
        assert_eq!(roomy.insets, None, "no full set of four is written");
        assert_eq!(roomy.inset_overrides, [Some(4.0), None, None, None]);
    }

    #[test]
    fn a_style_with_edges_set_one_by_one_keeps_them_when_another_setting_changes() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Edged"})).unwrap();
        let edge = designcraft_doc::CellStrokeAttrs { weight: Some(3.0), ..Default::default() };
        let doc = std::sync::Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
        doc.styles_mut().cell.iter_mut().find(|c| c.name == "Edged").unwrap().strokes[1] = edge.clone();
        super::open_options(&mut app, true, "Edged");
        let mut h = open(app);
        click(&mut h, Role::Button, "OK");
        assert_eq!(cell_style(&h, "Edged").unwrap().strokes[1], edge);
    }

    #[test]
    fn editing_an_edge_keeps_its_overprint_flags() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Edged"})).unwrap();
        let edge = designcraft_doc::CellStrokeAttrs { weight: Some(3.0), overprint: Some(true), gap_overprint: Some(true), ..Default::default() };
        let doc = std::sync::Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
        doc.styles_mut().cell.iter_mut().find(|c| c.name == "Edged").unwrap().strokes[1] = edge;
        super::open_options(&mut app, true, "Edged");
        let mut h = open(app);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("strokes".into(), json!({"left": {"weight": 4}}));
        click(&mut h, Role::Button, "OK");
        let left = cell_style(&h, "Edged").unwrap().strokes[1].clone();
        assert_eq!(left.weight, Some(4.0), "the edit applied");
        assert_eq!((left.overprint, left.gap_overprint), (Some(true), Some(true)), "the overprint flags stay");
    }

    #[test]
    fn a_style_that_inherits_its_stroke_keeps_inheriting_on_ok() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Base", "stroke": {"weight": 2, "color": "[Paper]"}})).unwrap();
        app.run("style.cell.create", json!({"name": "Child", "basedOn": "Base"})).unwrap();
        super::open_options(&mut app, true, "Child");
        let mut h = open(app);
        assert!(shows(&h, "Inherited from Base"));
        click(&mut h, Role::Button, "OK");
        let child = cell_style(&h, "Child").unwrap();
        assert!(child.stroke.is_none() && child.strokes.iter().all(|e| e.is_empty()), "the child keeps inheriting");
    }

    #[test]
    fn an_edge_typed_before_a_base_that_gives_one_is_chosen_keeps_the_base_values_it_did_not_change() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Base", "stroke": {"weight": 2, "color": "[Paper]"}})).unwrap();
        app.run("style.cell.create", json!({"name": "Plain"})).unwrap();
        super::open_options(&mut app, true, "Plain");
        let mut h = open(app);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("strokes".into(), json!({"top": {"weight": 5}}));
        choose(&mut h, "Based On:", "Base");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none(), "OK is not refused");
        let plain = cell_style(&h, "Plain").unwrap();
        assert_eq!(plain.based_on.as_deref(), Some("Base"));
        assert_eq!((plain.strokes[0].weight, plain.strokes[0].color.as_deref()), (Some(5.0), Some("[Paper]")), "the typed edge over the base's");
        assert!(plain.strokes[1..].iter().all(|e| e.is_empty()), "the other edges keep inheriting");
    }

    #[test]
    fn choosing_a_built_in_base_keeps_its_name_and_no_base_is_its_own_choice() {
        let mut app = app_of();
        app.run("style.table.edit", json!({"name": designcraft_doc::BASIC_TABLE, "spaceBefore": 7})).unwrap();
        app.run("style.table.create", json!({"name": "Data"})).unwrap();
        super::open_options(&mut app, false, "Data");
        let mut h = open(app);
        choose(&mut h, "Based On:", designcraft_doc::BASIC_TABLE);
        click(&mut h, Role::Button, "OK");
        let based = h.state().session.active().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").unwrap().based_on.clone();
        assert_eq!(based.as_deref(), Some(designcraft_doc::BASIC_TABLE));

        // No Base Style is a different choice from the built-in one: it clears the base.
        super::open_options(h.state_mut(), false, "Data");
        h.run();
        choose(&mut h, "Based On:", "No Base Style");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let based = h.state().session.active().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").unwrap().based_on.clone();
        assert_eq!(based, None);
    }

    #[test]
    fn a_dialog_does_not_edit_the_styles_of_another_document() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        app.run("file.new", json!({})).unwrap();
        app.run("style.cell.create", json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
        let mut h = open(app);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("rename".into(), json!("Renamed"));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_some(), "refused, the dialog stays");
        assert!(journal(&h, "style.cell.edit").is_empty(), "no command ran");
        assert!(cell_style(&h, "Shaded").is_some(), "the active document keeps its style");
    }

    #[test]
    fn none_has_no_options_dialog_and_basic_table_keeps_its_name() {
        let mut app = app_of();
        super::open_options(&mut app, true, designcraft_doc::NO_CELL_STYLE);
        assert!(app.ui.dialog.is_none(), "[None] holds no formatting");
        super::open_options(&mut app, false, designcraft_doc::BASIC_TABLE);
        let h = open(app);
        assert!(h.state().ui.dialog.is_some(), "[Basic Table] can be edited");
        assert!(h.get_by_role_and_label(Role::TextInput, "Style Name:").accesskit_node().is_disabled(), "but keeps its name");
    }
}
