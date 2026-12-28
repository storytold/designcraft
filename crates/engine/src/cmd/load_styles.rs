//! Load Styles: the paragraph, character, object, cell and table styles of another document (`.designcraft` or IDML)
//! come into this one, in their groups, with the styles, swatches, stroke styles, lists, composite fonts and mojikumi
//! tables they name.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use designcraft_color::{Swatch, SwatchValue};
use designcraft_doc::{
    AltFillsAttrs, AltStrokesAttrs, CellStroke, CellStrokeAttrs, CellStyle, CharAttrs, CharacterStyle, Document, Effects, MAX_GROUP_DEPTH,
    NO_CELL_STYLE, NO_CHAR_STYLE, NO_OBJECT_STYLE, NO_PARA_STYLE, NO_TABLE_STYLE, NumberedList, ObjectStyle, ParaAttrs, ParagraphStyle, RuleNames,
    StrokeStyleDef, StrokeType, StyleKind, Styles, Table, TableStyle, group_of, leaf_of, resolve_cell_style, restyle_table, restyle_table_cells,
    style_settings,
};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{EngineError, Result, Session};

const ID: &str = "style.load";

/// The kinds of style that load, in the order they are listed and reported.
const KINDS: [StyleKind; 5] = [StyleKind::Paragraph, StyleKind::Character, StyleKind::Object, StyleKind::Cell, StyleKind::Table];

/// Where `kind` sits in [`KINDS`] and in the arrays kept in that order.
fn slot(kind: StyleKind) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "style.load",
            "Load Styles…",
            [],
            None,
            "{path | base64, name?: the file's name (`.idml` reads IDML), paragraph?: [name], character?: [name], object?: [name], cell?: [name], table?: [name], conflicts?: redefine|useExisting|autoRename, conflictsFor?: {kind: {name: redefine|useExisting|autoRename}}} — styles of another document (.designcraft or .idml): the named ones of each kind (`[]`: none); without a list, every paragraph and character style and no object, cell or table style. The styles, swatches, stroke styles, lists, composite fonts and mojikumi tables they name come along where this document has none: a table style brings its based-on chain and the cell styles of its regions, a cell style its based-on chain and its paragraph style, an object style its based-on chain, its paragraph style, the swatches of its fill, stroke and effects, and its stroke's stroke style. A loaded style keeps its group (`Group/Name`), and a group this document lacks is made; groups nested deeper than 32 levels are cut at that depth. A style this document defines differently under the same name takes the loaded definition (redefine, the default: the cells, tables and items using a redefined cell, table or object style take it and keep their overrides), stays as it is (useExisting), or the loaded one gets a new name in its group (autoRename; the loaded styles that name it follow). `conflicts` decides for every such style, `conflictsFor` for the ones it names → {paragraph: {added, replaced, renamed: {name: new name}}, character: {…}, object: {…}, cell: {…}, table: {…}, swatches: [name], strokeStyles?: [the stroke styles that came], warnings?: [what the import of an .idml file could not keep of the paragraph styles loaded, such as a bullet glyph of a font that is not available], shortcutsDropped?: [a loaded style's shortcut that was not kept, with the reason: another style holds the chord, or it is not one a style may hold]} — a shortcut isn't part of a style's definition: a style that differs only by it is the same, and a replaced style whose loaded copy has no shortcut keeps its own",
            has_doc,
            load
        ),
        cmd!(query "style.load.list", "List Styles in File", [], None,
            "{path | base64, name?, describe?: bool} → {paragraph: [{name, conflict, incoming?, existing?}], character: […], object: […], cell: […], table: […]} — the styles `style.load` can bring; `conflict`: this document defines a style of that name differently (shortcuts aside). With `describe`, a conflicting row lists every attribute the file's style (`incoming`) and this document's (`existing`) set, as [{key, value}] with dotted keys",
            has_doc, list),
    ]
}

/// What happens to a loaded style when the document defines its name differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Conflict {
    /// The loaded definition replaces the document's.
    Redefine,
    /// The document's style stays.
    UseExisting,
    /// The loaded style comes in under a free name (`Name 2`).
    AutoRename,
}

/// The conflict choice for every style: one for all, and one for each style named.
#[derive(Clone, Debug)]
pub(crate) struct Conflicts {
    all: Conflict,
    by_style: HashMap<(StyleKind, String), Conflict>,
    /// The choice also applies to the styles the asked-for ones name; otherwise those never replace a style.
    dependencies: bool,
}

impl Conflicts {
    /// The same choice for every style.
    pub(crate) fn all(choice: Conflict) -> Self {
        Conflicts { all: choice, by_style: HashMap::new(), dependencies: false }
    }

    /// The same choices, applied to the styles the asked-for ones name as well.
    pub(crate) fn with_dependencies(self) -> Self {
        Conflicts { dependencies: true, ..self }
    }

    fn of(&self, kind: StyleKind, name: &str) -> Conflict {
        self.by_style.get(&(kind, name.to_string())).copied().unwrap_or(self.all)
    }

    /// The same choices with each style of `moved` named by its new name.
    fn moved(&self, moved: &Moved) -> Self {
        let by_style = self.by_style.iter().map(|((k, n), c)| ((*k, moved.get(&(*k, n.clone())).unwrap_or(n).clone()), *c)).collect();
        Conflicts { all: self.all, by_style, dependencies: self.dependencies }
    }
}

/// The styles of each kind to load, in [`KINDS`] order: every one (`None`) or the named ones (`[]`: none).
#[derive(Clone, Debug)]
pub(crate) struct Asked([Option<Vec<String>>; 5]);

impl Asked {
    /// No style of any kind.
    pub(crate) fn none() -> Self {
        Asked(std::array::from_fn(|_| Some(Vec::new())))
    }

    /// The styles of `kind` to load: every one (`None`) or `names`.
    pub(crate) fn with(mut self, kind: StyleKind, names: Option<Vec<String>>) -> Self {
        if let Some(list) = self.0.get_mut(slot(kind)) {
            *list = names;
        }
        self
    }

    fn of(&self, kind: StyleKind) -> Option<&[String]> {
        self.0.get(slot(kind)).and_then(|l| l.as_deref())
    }

    /// The same styles with each style of `moved` named by its new name.
    fn moved(&self, moved: &Moved) -> Self {
        let mut out = self.clone();
        for (kind, list) in KINDS.into_iter().zip(out.0.iter_mut()) {
            for n in list.iter_mut().flatten() {
                if let Some(new) = moved.get(&(kind, n.clone())) {
                    *n = new.clone();
                }
            }
        }
        out
    }
}

/// The new name of each style a source's group nesting moved (see [`shallow`]).
type Moved = HashMap<(StyleKind, String), String>;

/// What loading does with one style of the file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    /// The document keeps what it has.
    Skip,
    Add,
    Replace,
    /// Added under a new name.
    Rename,
}

/// The loaded styles of one kind, by their name in the file.
#[derive(Default)]
struct Kind {
    actions: HashMap<String, Action>,
    renames: HashMap<String, String>,
    added: Vec<String>,
    replaced: Vec<String>,
}

impl Kind {
    /// The name a style of the file has in this document.
    fn follow(&self, name: &mut String) {
        if let Some(new) = self.renames.get(name.as_str()) {
            *name = new.clone();
        }
    }

    /// Notes for the report what happened to the file's style `name`.
    fn record(&mut self, name: &str, action: Action) {
        match action {
            Action::Add => self.added.push(name.to_string()),
            Action::Replace => self.replaced.push(name.to_string()),
            Action::Skip | Action::Rename => {}
        }
    }

    fn changes(&self) -> bool {
        !(self.added.is_empty() && self.replaced.is_empty() && self.renames.is_empty())
    }

    fn report(&self) -> Value {
        let renamed: BTreeMap<&String, &String> = self.renames.iter().collect();
        json!({"added": self.added, "replaced": self.replaced, "renamed": renamed})
    }
}

/// The document a command reads styles from, with what the import of an `.idml` file warned
/// about each paragraph style (see [`designcraft_idml::Imported::style_warnings`]).
fn source(p: &Value, id: &str) -> Result<(Document, HashMap<String, Vec<String>>)> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let (bytes, name) = match (given("path"), given("base64")) {
        (None, Some(Value::String(b))) => (super::file::base64_decode(b), str_param(p, "name").unwrap_or("").to_string()),
        (Some(Value::String(path)), None) => (crate::io::read_file(path).map_err(|e| bad(id, e))?, path.clone()),
        (Some(_), Some(_)) => return Err(bad(id, "give `path` or `base64`, not both")),
        (None, None) => return Err(bad(id, "give `path` or `base64`")),
        _ => return Err(bad(id, "`path` and `base64` must be text")),
    };
    if craft_file_formats::detect(&name, &bytes) == Some(craft_file_formats::Format::Idml) {
        designcraft_idml::import_idml_report_with_fonts(&bytes, &|_| None, &std::collections::HashMap::new(), &super::interchange::glyph_char)
            .map(|r| (r.document, r.style_warnings))
            .map_err(|e| bad(id, e.to_string()))
    } else {
        super::file::from_bytes(&bytes).map(|d| (d, HashMap::new())).map_err(|e| bad(id, e.to_string()))
    }
}

/// The styles of one kind to load: every one (`None`) or the named ones.
fn names(p: &Value, key: &str) -> Result<Option<Vec<String>>> {
    let list = match p.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_array().and_then(|a| a.iter().map(|n| n.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()),
    };
    list.map(Some).ok_or_else(|| bad(ID, format!("`{key}` must be a list of style names")))
}

/// The styles a paragraph style names: its base, its next style and the character styles of its
/// paragraph attributes.
fn para_refs(s: &ParagraphStyle) -> Vec<(StyleKind, String)> {
    let chars = crate::cmd::style::refs::char_refs_in(&s.para).map(|n| (StyleKind::Character, n.clone()));
    s.based_on.iter().chain(&s.next_style).map(|n| (StyleKind::Paragraph, n.clone())).chain(chars).collect()
}

/// The styles an object style names: its base and its paragraph style.
fn object_refs(s: &ObjectStyle) -> Vec<(StyleKind, String)> {
    let para = s.paragraph_style.iter().map(|n| (StyleKind::Paragraph, n.clone()));
    s.based_on.iter().map(|n| (StyleKind::Object, n.clone())).chain(para).collect()
}

/// The styles a cell style names: its base and its paragraph style.
fn cell_refs(s: &CellStyle) -> Vec<(StyleKind, String)> {
    let para = s.paragraph_style.iter().map(|n| (StyleKind::Paragraph, n.clone()));
    s.based_on.iter().map(|n| (StyleKind::Cell, n.clone())).chain(para).collect()
}

/// The table style's region cell styles, [None] left out.
fn regions(s: &TableStyle) -> impl Iterator<Item = &String> {
    [&s.header, &s.body, &s.footer, &s.left_column, &s.right_column].into_iter().flatten().filter(|n| *n != NO_CELL_STYLE)
}

/// The styles a table style names: its base and its region cell styles.
fn table_refs(s: &TableStyle) -> Vec<(StyleKind, String)> {
    let cells = regions(s).map(|n| (StyleKind::Cell, n.clone()));
    s.based_on.iter().map(|n| (StyleKind::Table, n.clone())).chain(cells).collect()
}

fn char_swatches(c: &CharAttrs) -> impl Iterator<Item = &String> {
    [&c.fill, &c.stroke, &c.underline_color, &c.strikethrough_color, &c.kenten_fill, &c.kenten_stroke, &c.ruby_fill, &c.ruby_stroke]
        .into_iter()
        .flatten()
}

fn para_swatches(p: &ParaAttrs) -> impl Iterator<Item = &String> {
    p.rule_above
        .iter()
        .chain(&p.rule_below)
        .flat_map(|r| [&r.color, &r.gap_color])
        .chain(&p.shading_color)
        .chain(&p.border_color)
        .chain(&p.border_gap_color)
}

/// The stroke style of the document a stroke type names, if it names one.
fn named_stroke(kind: &StrokeType) -> Option<&String> {
    match kind {
        StrokeType::Style { name } => Some(name),
        _ => None,
    }
}

/// The stroke styles a paragraph's rules and border are drawn with.
fn para_stroke_styles(p: &ParaAttrs) -> impl Iterator<Item = &String> {
    p.rule_above.iter().chain(&p.rule_below).map(|r| &r.kind).chain(&p.border_type).filter_map(named_stroke)
}

fn edge_stroke_style(e: &CellStrokeAttrs) -> Option<&String> {
    e.kind.as_ref().and_then(named_stroke)
}

/// The stroke styles a cell style's edges are drawn with.
fn cell_stroke_styles(c: &CellStyle) -> Vec<&String> {
    let mut out: Vec<&String> = c.stroke.iter().filter_map(|s| named_stroke(&s.kind)).collect();
    out.extend(c.strokes.iter().filter_map(edge_stroke_style));
    out
}

/// The stroke styles a table style's border and alternating strokes are drawn with.
fn table_stroke_styles(t: &TableStyle) -> Vec<&String> {
    let mut out: Vec<&String> = t.border.iter().filter_map(|s| named_stroke(&s.kind)).collect();
    out.extend(t.borders.iter().filter_map(edge_stroke_style));
    for s in [&t.row_strokes, &t.column_strokes] {
        out.extend([&s.first_stroke, &s.next_stroke].into_iter().filter_map(edge_stroke_style));
    }
    out
}

fn effect_swatches(e: &Effects) -> [&String; 7] {
    [&e.drop_shadow.color, &e.inner_shadow.color, &e.outer_glow.color, &e.inner_glow.color, &e.satin.color, &e.bevel.highlight, &e.bevel.shadow]
}

/// The swatches an object style names: its fill, its stroke and gap, its effects' colours and its text frames' column rule.
fn object_swatches(o: &ObjectStyle) -> Vec<&String> {
    let mut out: Vec<&String> = o.fill.iter().map(|f| &f.swatch).collect();
    out.extend(o.stroke.iter().flat_map(|s| [&s.swatch, &s.gap_swatch]));
    out.extend(o.effects.iter().flat_map(effect_swatches));
    out.extend(o.text_frame.iter().map(|t| &t.column_rule_color));
    out
}

fn stroke_swatches(s: &CellStroke) -> [&String; 2] {
    [&s.color, &s.gap_color]
}

fn edge_swatches(e: &CellStrokeAttrs) -> impl Iterator<Item = &String> {
    e.color.iter().chain(&e.gap_color)
}

fn fills_swatches(f: &AltFillsAttrs) -> impl Iterator<Item = &String> {
    f.first_color.iter().chain(&f.next_color)
}

fn alt_strokes_swatches(s: &AltStrokesAttrs) -> impl Iterator<Item = &String> {
    edge_swatches(&s.first_stroke).chain(edge_swatches(&s.next_stroke))
}

/// The swatches a cell style names: its fill and the colours and gap colours of its edges.
fn cell_swatches(c: &CellStyle) -> Vec<&String> {
    let mut out: Vec<&String> = c.fill.iter().collect();
    out.extend(c.stroke.iter().flat_map(stroke_swatches));
    out.extend(c.strokes.iter().flat_map(edge_swatches));
    out
}

/// The swatches a table style names: its border and the alternating fills and strokes.
fn table_swatches(t: &TableStyle) -> Vec<&String> {
    let mut out: Vec<&String> = t.border.iter().flat_map(stroke_swatches).collect();
    out.extend(t.borders.iter().flat_map(edge_swatches));
    out.extend(t.alt_rows.iter().flat_map(|f| [&f.first_color, &f.next_color]));
    out.extend(fills_swatches(&t.row_fills).chain(fills_swatches(&t.column_fills)));
    out.extend(alt_strokes_swatches(&t.row_strokes).chain(alt_strokes_swatches(&t.column_strokes)));
    out
}

/// Do the styles define the same thing? A shortcut isn't part of the definition: the file's copy often has none (IDML
/// import never sets one), and the document's own would be lost to a replace for no other difference.
/// The stand-ins of a style's rules ([`Styles::rule_names`]) and its being one
/// ([`Styles::stand_ins`]) are part of the definition.
fn same_para(ours: &Styles, src: &Styles, mine: &ParagraphStyle, theirs: &ParagraphStyle) -> bool {
    ParagraphStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
        && ours.rule_names.get(&mine.name) == src.rule_names.get(&theirs.name)
}

fn same_char(ours: &Styles, src: &Styles, mine: &CharacterStyle, theirs: &CharacterStyle) -> bool {
    CharacterStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
        && ours.stand_ins.contains(&mine.name) == src.stand_ins.contains(&theirs.name)
}

fn same_cell(mine: &CellStyle, theirs: &CellStyle) -> bool {
    CellStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
}

fn same_table(mine: &TableStyle, theirs: &TableStyle) -> bool {
    TableStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
}

/// The style that stands for "none" of `kind`: it never loads.
pub(crate) fn no_style(kind: StyleKind) -> &'static str {
    match kind {
        StyleKind::Paragraph => NO_PARA_STYLE,
        StyleKind::Character => NO_CHAR_STYLE,
        StyleKind::Object => NO_OBJECT_STYLE,
        StyleKind::Cell => NO_CELL_STYLE,
        StyleKind::Table => NO_TABLE_STYLE,
    }
}

/// The names of the styles of `kind` that can load, in list order.
fn loadable(styles: &Styles, kind: StyleKind) -> Vec<&str> {
    styles.names(kind).into_iter().filter(|n| *n != no_style(kind)).collect()
}

/// For the style of `kind` named `name` in `theirs`: whether `mine` defines that name the same way (`None`: `mine`
/// has no style of the name), and the styles it names. `None` when `theirs` has no such style that can load.
fn compare(mine: &Styles, theirs: &Styles, kind: StyleKind, name: &str) -> Option<(Option<bool>, Vec<(StyleKind, String)>)> {
    if name == no_style(kind) {
        return None;
    }
    Some(match kind {
        StyleKind::Paragraph => {
            let s = theirs.para(name)?;
            // The stand-ins for its rules are named by the style too.
            let stand_ins = theirs.rule_names.get(name).into_iter().flat_map(|n| n.chars.values().chain(n.bullet.values()));
            let mut refs = para_refs(s);
            refs.extend(stand_ins.map(|n| (StyleKind::Character, n.clone())));
            (mine.para(name).map(|m| same_para(mine, theirs, m, s)), refs)
        }
        StyleKind::Character => {
            let s = theirs.char_style(name)?;
            (mine.char_style(name).map(|m| same_char(mine, theirs, m, s)), s.based_on.iter().map(|b| (StyleKind::Character, b.clone())).collect())
        }
        // An object style has no shortcut: its whole definition counts.
        StyleKind::Object => {
            let s = theirs.object_style(name)?;
            (mine.object_style(name).map(|m| m == s), object_refs(s))
        }
        StyleKind::Cell => {
            let s = theirs.cell.iter().find(|s| s.name == name)?;
            (mine.cell.iter().find(|m| m.name == name).map(|m| same_cell(m, s)), cell_refs(s))
        }
        StyleKind::Table => {
            let s = theirs.table.iter().find(|s| s.name == name)?;
            (mine.table.iter().find(|m| m.name == name).map(|m| same_table(m, s)), table_refs(s))
        }
    })
}

/// Decide what happens to every asked-for style and to the styles those name. A style the
/// document defines the same way is left alone; one that is only named by another is added when
/// the document has none, and replaces one only with [`Conflicts::with_dependencies`].
fn plan(doc: &Document, src: &Document, asked: &Asked, conflicts: &Conflicts) -> Result<[Kind; 5]> {
    let (theirs, mine) = (&src.styles, &doc.styles);
    let mut todo: Vec<(StyleKind, String)> = Vec::new();
    for kind in KINDS {
        match asked.of(kind) {
            Some(names) => {
                for n in names {
                    if n == no_style(kind) || !theirs.has(kind, n) {
                        return Err(bad(ID, format!("the file has no {} style `{n}`", kind.label())));
                    }
                    todo.push((kind, n.clone()));
                }
            }
            None => todo.extend(loadable(theirs, kind).into_iter().map(|n| (kind, n.to_string()))),
        }
    }
    let asked: HashSet<(StyleKind, String)> = todo.iter().cloned().collect();
    let mut kinds: [Kind; 5] = Default::default();
    while let Some(key) = todo.pop() {
        let Some(kind) = kinds.get_mut(slot(key.0)) else { continue };
        if kind.actions.contains_key(&key.1) {
            continue;
        }
        // Is the document's style of that name the same, and which styles does the file's name?
        let Some((same, refs)) = compare(mine, theirs, key.0, &key.1) else { continue };
        let action = match same {
            None => Action::Add,
            Some(false) if conflicts.dependencies || asked.contains(&key) => match conflicts.of(key.0, &key.1) {
                Conflict::Redefine => Action::Replace,
                Conflict::UseExisting => Action::Skip,
                Conflict::AutoRename => Action::Rename,
            },
            Some(_) => Action::Skip,
        };
        if action != Action::Skip {
            todo.extend(refs);
        }
        kind.actions.insert(key.1, action);
    }
    // Free names for the renamed styles, in the file's order. A grouped style keeps its group: `Body/Head` becomes
    // `Body/Head 2`.
    for (k, kind) in KINDS.into_iter().zip(kinds.iter_mut()) {
        for name in loadable(theirs, k) {
            if kind.actions.get(name) != Some(&Action::Rename) || kind.renames.contains_key(name) {
                continue;
            }
            // A built-in style comes in as an ordinary one, without its brackets.
            let base = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).filter(|n| !n.is_empty()).unwrap_or(name);
            let taken = |n: &str| mine.has(k, n) || kind.actions.get(n).is_some_and(|a| *a != Action::Skip) || kind.renames.values().any(|r| r == n);
            let new = Styles::unique_name(taken, base);
            kind.renames.insert(name.to_string(), new);
        }
    }
    Ok(kinds)
}

/// One conflict choice, `what` naming the parameter it comes from.
fn conflict_value(v: &Value, what: &str) -> Result<Conflict> {
    match v.as_str() {
        Some("redefine") => Ok(Conflict::Redefine),
        Some("useExisting") => Ok(Conflict::UseExisting),
        Some("autoRename") => Ok(Conflict::AutoRename),
        _ => Err(bad(ID, format!("{what} must be redefine, useExisting or autoRename"))),
    }
}

/// The `conflicts` and `conflictsFor` parameters: how a style that differs under the same name is handled.
fn conflicts_param(p: &Value) -> Result<Conflicts> {
    let all = match p.get("conflicts") {
        None | Some(Value::Null) => Conflict::Redefine,
        Some(v) => conflict_value(v, "`conflicts`")?,
    };
    let mut by_style = HashMap::new();
    match p.get("conflictsFor") {
        None | Some(Value::Null) => {}
        Some(Value::Object(kinds)) => {
            for (k, styles) in kinds {
                let kind = StyleKind::parse(k).ok_or_else(|| bad(ID, format!("unknown kind `{k}`")))?;
                let styles = styles.as_object().ok_or_else(|| bad(ID, format!("`conflictsFor.{k}` must map style names to a choice")))?;
                for (name, choice) in styles {
                    by_style.insert((kind, name.clone()), conflict_value(choice, &format!("`conflictsFor.{k}.{name}`"))?);
                }
            }
        }
        Some(_) => return Err(bad(ID, "`conflictsFor` must map kinds to {style name: choice}")),
    }
    Ok(Conflicts { all, by_style, dependencies: false })
}

/// Give the loaded style `ours` of `kind` the export tag the source had for `theirs`.
fn carry_export_tag(src: &Styles, dst: &mut Styles, kind: StyleKind, theirs: &str, ours: &str) {
    let prefix = kind.tag_prefix();
    let tag = format!("{prefix}:{ours}");
    match src.export_tags.get(&format!("{prefix}:{theirs}")) {
        Some(t) => dst.export_tags.insert(tag, t.clone()),
        None => dst.export_tags.remove(&tag),
    };
}

/// Whether the based-on chain of the style `name` comes back to it; `base_of` gives a style's base.
fn comes_back<'a>(name: &str, base_of: impl Fn(&str) -> Option<&'a str>) -> bool {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut cur = base_of(name);
    while let Some(base) = cur {
        if base == name {
            return true;
        }
        // A loop further up that does not pass through `name`.
        if !seen.insert(base) {
            return false;
        }
        cur = base_of(base);
    }
    false
}

/// A loaded style and one the document keeps can name each other as their base.
/// The first of `loaded` that is based on itself, as "paragraph style `A`".
fn based_on_loop(styles: &Styles, loaded: &[(StyleKind, String)]) -> Option<String> {
    loaded.iter().find_map(|(kind, name)| {
        let looped = match kind {
            StyleKind::Paragraph => styles.para(name).and_then(|s| s.based_on.as_deref()).is_some_and(|b| styles.para_based_on_cycles(name, b)),
            StyleKind::Character => styles.char_style(name).and_then(|s| s.based_on.as_deref()).is_some_and(|b| styles.char_based_on_cycles(name, b)),
            StyleKind::Object => comes_back(name, |n| styles.object_style(n).and_then(|s| s.based_on.as_deref())),
            StyleKind::Cell => comes_back(name, |n| styles.cell.iter().find(|s| s.name == n).and_then(|s| s.based_on.as_deref())),
            StyleKind::Table => comes_back(name, |n| styles.table.iter().find(|s| s.name == n).and_then(|s| s.based_on.as_deref())),
        };
        looped.then(|| format!("{} style `{name}`", kind.label()))
    })
}

/// The error for a loaded style that would be based on itself.
fn looped_error(looped: &str) -> EngineError {
    bad(ID, format!("{looped} would be based on itself; load the style it is based on as well"))
}

/// The style lists of each kind a parameter names; `object`, `cell` and `table` load none without one, so calls
/// that name only text styles load what they always did.
fn asked_param(p: &Value) -> Result<Asked> {
    let mut asked = Asked::none().with(StyleKind::Paragraph, names(p, "paragraph")?).with(StyleKind::Character, names(p, "character")?);
    for kind in [StyleKind::Object, StyleKind::Cell, StyleKind::Table] {
        asked = asked.with(kind, Some(names(p, kind.id())?.unwrap_or_default()));
    }
    Ok(asked)
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    let conflicts = conflicts_param(p)?;
    let asked = asked_param(p)?;
    let (src, style_warnings) = source(p, ID)?;
    // A choice for a style the file doesn't have would otherwise be dropped unseen.
    if let Some((kind, name)) = conflicts.by_style.keys().find(|(kind, name)| !src.styles.has(*kind, name)) {
        return Err(bad(ID, format!("`conflictsFor.{}` names `{name}`, which the file has no {} style of", kind.id(), kind.label())));
    }
    let doc = s.doc()?.doc.clone();
    let mut loaded = merge(&doc, &src, &asked, &conflicts, &style_warnings, true)?;
    if let Some(looped) = &loaded.looped {
        return Err(looped_error(looped));
    }
    let report = std::mem::take(&mut loaded.report);
    // Nothing to load leaves no undo step.
    if loaded.changed {
        s.edit(|d, _| {
            loaded.apply(d);
            Ok(())
        })?;
    }
    Ok(report)
}

/// `style.load` without the session: the `asked` styles of `src` (with what they name) come into `doc` as `conflicts`
/// says, and the result is `style.load`'s report. Book sync, Save Styles and other callers that copy styles between
/// documents use it.
pub(crate) fn load_styles(doc: &mut Document, src: &Document, asked: &Asked, conflicts: &Conflicts) -> Result<Value> {
    let mut loaded = merge(doc, src, asked, conflicts, &HashMap::new(), true)?;
    if let Some(looped) = &loaded.looped {
        return Err(looped_error(looped));
    }
    let report = std::mem::take(&mut loaded.report);
    if loaded.changed {
        loaded.apply(doc);
    }
    Ok(report)
}

/// Bring the paragraph, character, cell and table styles named `paragraph`, `character`, `cell`
/// and `table` that `src` has into `doc`, with the styles, swatches and lists they name, where
/// `doc` has none of that name: a style `doc` already has keeps its definition (pages moved from
/// another document, cells pasted from one).
///
/// No value of a table or cell in `doc` changes, also where one names a style that comes: what
/// differs from the style is an override. Cells that get their style from a region take its name.
/// Text is not covered: text naming a missing paragraph or character style takes the look of the
/// style as soon as `doc` has it.
pub(crate) fn adopt_used(
    doc: &mut Document,
    src: &Document,
    paragraph: &[String],
    character: &[String],
    cell: &[String],
    table: &[String],
    command: &str,
) -> Result<Vec<String>> {
    let paragraph: Vec<String> = paragraph.iter().filter(|n| *n != NO_PARA_STYLE && src.styles.para(n).is_some()).cloned().collect();
    let character: Vec<String> = character.iter().filter(|n| *n != NO_CHAR_STYLE && src.styles.char_style(n).is_some()).cloned().collect();
    let cell: Vec<String> = cell.iter().filter(|n| *n != NO_CELL_STYLE && src.styles.cell.iter().any(|c| &c.name == *n)).cloned().collect();
    let table: Vec<String> = table.iter().filter(|n| *n != NO_TABLE_STYLE && src.styles.table.iter().any(|t| &t.name == *n)).cloned().collect();
    let asked = Asked::none()
        .with(StyleKind::Paragraph, Some(paragraph))
        .with(StyleKind::Character, Some(character))
        .with(StyleKind::Cell, Some(cell))
        .with(StyleKind::Table, Some(table));
    // The copied text names the styles as `src` does, so they come in under those names, however deep their groups.
    let loaded = merge(doc, src, &asked, &Conflicts::all(Conflict::UseExisting), &HashMap::new(), false)?;
    if let Some(looped) = &loaded.looped {
        return Err(bad(command, format!("{looped} would be based on itself here: change what it is based on in the document it comes from first")));
    }
    let dropped = loaded.dropped.clone();
    if loaded.changed {
        let table_styles_came = loaded.restyle;
        loaded.add(doc);
        if table_styles_came {
            let renamed = doc.name_region_cells();
            super::links::keep_unedited(doc, &renamed);
        }
    }
    Ok(dropped)
}

/// What loading styles from another document makes of a document's styles.
struct Loaded {
    styles: Styles,
    swatches: Vec<Swatch>,
    stroke_styles: Vec<StrokeStyleDef>,
    lists: Vec<NumberedList>,
    report: Value,
    /// A style is added, replaced or renamed.
    changed: bool,
    /// A cell or table style is added or replaced, so tables using it may have to take it.
    restyle: bool,
    /// The object styles replaced, as the document had them and as they come in.
    redefined: Vec<(ObjectStyle, ObjectStyle)>,
    /// A sentence for each shortcut of a loaded style that was not kept.
    dropped: Vec<String>,
    /// A loaded style that would be based on itself, such as "paragraph style `A`".
    looped: Option<String>,
}

impl Loaded {
    /// Load Styles: the user asks for the styles, so tables using one take it as they take a style
    /// edit. Styles that only come along with a copy leave them as they are ([`adopt_used`]).
    fn apply(mut self, d: &mut Document) {
        // The styles before the load: tables keep their overrides against them, and a redefined object style's old
        // paragraph style chain resolves in them.
        let before = d.styles.clone();
        let (restyle, redefined) = (self.restyle, std::mem::take(&mut self.redefined));
        self.add(d);
        if restyle {
            restyle_tables(d, &before);
        }
        // The items using a redefined object style follow it as they follow an edit of the style.
        for (old, new) in &redefined {
            super::style::follow_object_style(d, &before, old, new);
        }
    }

    /// Puts the styles, swatches, stroke styles and lists into `d`; its tables and objects stay as they are.
    fn add(self, d: &mut Document) {
        d.styles = std::sync::Arc::new(self.styles);
        let new_swatches = !self.swatches.is_empty();
        d.swatches.extend(self.swatches);
        if new_swatches {
            // A copied gradient's stops cache the source's colours; a stop naming a swatch this
            // document already had takes this document's colour.
            d.refresh_gradient_stops();
        }
        d.stroke_styles.extend(self.stroke_styles);
        d.settings.lists.extend(self.lists);
    }
}

/// Moves every table whose cell or table styles resolve differently in the document than in `old` from the styles
/// of `old` to the document's, as a style edit does: cells and tables keep their overrides.
fn restyle_tables(d: &mut Document, old: &Styles) {
    let new = d.styles.clone();
    let names = old.cell.iter().chain(&new.cell).map(|c| c.name.as_str());
    let changed: HashSet<String> =
        names.filter(|n| resolve_cell_style(&old.cell, n) != resolve_cell_style(&new.cell, n)).map(str::to_string).collect();
    let uses_changed = |t: &Table, ts: &TableStyle| regions(ts).chain(t.cells.iter().map(|c| &c.style)).any(|n| changed.contains(n.as_str()));
    super::table::change_document_tables(
        d,
        |t| {
            let ts = new.table_style_of(t);
            old.table_style_of(t) != ts || uses_changed(t, &ts)
        },
        |t| {
            let (old_ts, new_ts) = (old.table_style_of(t), new.table_style_of(t));
            if old_ts != new_ts {
                restyle_table(t, &old_ts, &new_ts, true);
            }
            restyle_table_cells(t, &old.cell, &old_ts, &new.cell, &new_ts, true, false);
        },
    );
}

/// A style of any kind, as loading puts it into a document.
trait Loadable {
    fn name(&self) -> &str;
    /// Its keyboard shortcut; `None` for a kind that has none.
    fn shortcut(&mut self) -> Option<&mut String>;
}

macro_rules! impl_loadable {
    ($($t:ty),*) => {$(
        impl Loadable for $t {
            fn name(&self) -> &str {
                &self.name
            }
            fn shortcut(&mut self) -> Option<&mut String> {
                Some(&mut self.shortcut)
            }
        }
    )*};
}
impl_loadable!(ParagraphStyle, CharacterStyle, CellStyle, TableStyle);

impl Loadable for ObjectStyle {
    fn name(&self) -> &str {
        &self.name
    }
    fn shortcut(&mut self) -> Option<&mut String> {
        None
    }
}

/// Puts the loaded `style` into `list`: a replace takes the place of the document's style of its name and keeps the
/// document's shortcut when the loaded copy has none; anything else is added at the end. True when the style brings
/// a shortcut of its own, which may take a chord from another style.
fn put<T: Loadable>(list: &mut Vec<T>, mut style: T, action: Action) -> bool {
    if action == Action::Replace
        && let Some(mine) = list.iter_mut().find(|m| m.name() == style.name())
    {
        let own = style.shortcut().is_some_and(|s| !s.is_empty());
        if !own && let (Some(theirs), Some(kept)) = (style.shortcut(), mine.shortcut()) {
            *theirs = kept.clone();
        }
        *mine = style;
        return own;
    }
    let own = style.shortcut().is_some();
    list.push(style);
    own
}

/// Whether the group of style `name` nests deeper than [`MAX_GROUP_DEPTH`].
fn too_deep(name: &str) -> bool {
    !name.starts_with('[') && group_of(name).split('/').count() > MAX_GROUP_DEPTH
}

/// `src` with each style whose group nests deeper than [`MAX_GROUP_DEPTH`] moved into its group at that depth (its
/// leaf kept, made unique there) with every use following, and the new name of each style moved. `None` when no style
/// nests that deep. A style the rename refuses keeps its name.
fn shallow(src: &Document) -> Option<(Document, Moved)> {
    let deep: Vec<(StyleKind, String)> =
        KINDS.into_iter().flat_map(|k| src.styles.names(k).into_iter().filter(|n| too_deep(n)).map(move |n| (k, n.to_string()))).collect();
    if deep.is_empty() {
        return None;
    }
    let mut doc = src.clone();
    let mut moved = Moved::new();
    for (kind, name) in deep {
        let group: Vec<&str> = group_of(&name).split('/').take(MAX_GROUP_DEPTH).collect();
        let base = format!("{}/{}", group.join("/"), leaf_of(&name));
        let new = Styles::unique_name(|n| doc.styles.has(kind, n), &base);
        if super::style::kinds::rename_style_of(&mut doc, kind, &name, &new).is_ok() {
            moved.insert((kind, name), new);
        }
    }
    Some((doc, moved))
}

/// The styles of `doc` with the asked-for styles of `src` loaded (see [`plan`]), and the swatches
/// and lists they bring. With `cut`, styles grouped deeper than [`MAX_GROUP_DEPTH`] come in at that depth (see
/// [`shallow`]).
fn merge(
    doc: &Document,
    src: &Document,
    asked: &Asked,
    conflicts: &Conflicts,
    style_warnings: &HashMap<String, Vec<String>>,
    cut: bool,
) -> Result<Loaded> {
    let cut = if cut { shallow(src) } else { None };
    let (src, asked, conflicts, style_warnings) = match &cut {
        Some((cut, moved)) => {
            let warnings = style_warnings
                .iter()
                .map(|(n, w)| (moved.get(&(StyleKind::Paragraph, n.clone())).unwrap_or(n).clone(), w.clone()))
                .collect::<HashMap<_, _>>();
            (cut, Cow::Owned(asked.moved(moved)), Cow::Owned(conflicts.moved(moved)), Cow::Owned(warnings))
        }
        None => (src, Cow::Borrowed(asked), Cow::Borrowed(conflicts), Cow::Borrowed(style_warnings)),
    };
    let kinds = plan(doc, src, &asked, &conflicts)?;
    let mut m = Merge::new(src, kinds, (*doc.styles).clone());
    m.paragraphs(&style_warnings);
    m.characters();
    m.stand_ins(&doc.styles.stand_ins);
    m.objects();
    m.cells();
    m.tables();
    m.cjk();

    let looped = based_on_loop(&m.styles, &m.loaded);
    // A loaded style keeps its shortcut only while it is a chord a style may hold and no other style holds it.
    let dropped = super::style::drop_taken_shortcuts(&mut m.styles, &m.claiming);

    let swatches = missing_swatches(doc, src, std::mem::take(&mut m.swatches));
    // A stroke style the document already has keeps its definition, as a swatch does.
    let stroke_styles: Vec<StrokeStyleDef> = {
        let mut seen = HashSet::new();
        let has = |n: &str| doc.stroke_styles.iter().any(|s| s.name == n);
        src.stroke_styles.iter().filter(|s| m.stroke_styles.contains(&s.name) && !has(&s.name) && seen.insert(s.name.as_str())).cloned().collect()
    };
    let lists: Vec<NumberedList> = {
        let mut seen = HashSet::new();
        let has = |n: &str| doc.settings.lists.iter().any(|l| l.name == n);
        src.settings.lists.iter().filter(|l| m.lists.contains(&l.name) && !has(&l.name) && seen.insert(l.name.as_str())).cloned().collect()
    };
    let mut report = serde_json::Map::new();
    for (kind, k) in KINDS.into_iter().zip(&m.kinds) {
        report.insert(kind.id().to_string(), k.report());
    }
    report.insert("swatches".into(), json!(swatches.iter().map(|w| &w.name).collect::<Vec<_>>()));
    if !stroke_styles.is_empty() {
        report.insert("strokeStyles".into(), json!(stroke_styles.iter().map(|s| &s.name).collect::<Vec<_>>()));
    }
    // Only when the import had something to say.
    if !m.warnings.is_empty() {
        report.insert("warnings".into(), json!(m.warnings));
    }
    if !dropped.is_empty() {
        report.insert("shortcutsDropped".into(), json!(dropped));
    }
    let changes = |kind: StyleKind| m.kinds.get(slot(kind)).is_some_and(Kind::changes);
    let restyle = changes(StyleKind::Cell) || changes(StyleKind::Table);
    let changed = KINDS.into_iter().any(changes);
    Ok(Loaded {
        styles: m.styles,
        swatches,
        stroke_styles,
        lists,
        report: Value::Object(report),
        changed,
        restyle,
        redefined: m.redefined,
        dropped,
        looped,
    })
}

/// A load in progress: the document's styles with the loaded ones put in so far, and what they name.
struct Merge<'a> {
    src: &'a Document,
    kinds: [Kind; 5],
    styles: Styles,
    swatches: HashSet<String>,
    stroke_styles: HashSet<String>,
    lists: HashSet<String>,
    /// Font families the loaded text styles set, some of them composite fonts.
    fonts: BTreeSet<String>,
    mojikumi: BTreeSet<String>,
    /// (kind, name here) of every style that came in, for the based-on check and the groups.
    loaded: Vec<(StyleKind, String)>,
    /// The loaded styles that bring a shortcut of their own, the ones that may take a chord from another.
    claiming: Vec<(StyleKind, String)>,
    /// What the import warned about the paragraph styles that come in, and not about the others.
    warnings: Vec<String>,
    redefined: Vec<(ObjectStyle, ObjectStyle)>,
    /// The stand-ins for the rules of the paragraph styles that come in, under their names here.
    rule_names: Vec<(String, RuleNames)>,
}

impl<'a> Merge<'a> {
    fn new(src: &'a Document, kinds: [Kind; 5], styles: Styles) -> Self {
        Merge {
            src,
            kinds,
            styles,
            swatches: HashSet::new(),
            stroke_styles: HashSet::new(),
            lists: HashSet::new(),
            fonts: BTreeSet::new(),
            mojikumi: BTreeSet::new(),
            loaded: Vec::new(),
            claiming: Vec::new(),
            warnings: Vec::new(),
            redefined: Vec::new(),
            rule_names: Vec::new(),
        }
    }

    fn paragraphs(&mut self, style_warnings: &HashMap<String, Vec<String>>) {
        let src = self.src;
        let [para, chars, ..] = &mut self.kinds;
        for theirs in &src.styles.paragraph {
            let Some(action) = para.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
            for w in style_warnings.get(&theirs.name).into_iter().flatten() {
                if !self.warnings.contains(w) {
                    self.warnings.push(w.clone());
                }
            }
            let mut style = theirs.clone();
            para.follow(&mut style.name);
            style.based_on.iter_mut().chain(&mut style.next_style).for_each(|n| para.follow(n));
            crate::cmd::style::refs::char_refs(&mut style.para).for_each(|n| chars.follow(n));
            self.swatches.extend(char_swatches(&style.chars).chain(para_swatches(&style.para)).cloned());
            self.stroke_styles.extend(para_stroke_styles(&style.para).cloned());
            self.lists.extend(style.para.list_name.iter().cloned());
            self.fonts.extend(style.chars.font_family.iter().cloned());
            self.mojikumi.extend(style.para.mojikumi.iter().cloned());
            carry_export_tag(&src.styles, &mut self.styles, StyleKind::Paragraph, &theirs.name, &style.name);
            let name = style.name.clone();
            self.loaded.push((StyleKind::Paragraph, name.clone()));
            // The stand-ins for its rules come with it.
            let mut names = src.styles.rule_names.get(&theirs.name).cloned().unwrap_or_default();
            names.follow(|n| chars.follow(n));
            self.rule_names.push((name.clone(), names));
            if put(&mut self.styles.paragraph, style, action) {
                self.claiming.push((StyleKind::Paragraph, name));
            }
            para.record(&theirs.name, action);
        }
    }

    fn characters(&mut self) {
        let src = self.src;
        let [_, chars, ..] = &mut self.kinds;
        for theirs in &src.styles.character {
            let Some(action) = chars.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
            let mut style = theirs.clone();
            chars.follow(&mut style.name);
            style.based_on.iter_mut().for_each(|n| chars.follow(n));
            self.swatches.extend(char_swatches(&style.chars).cloned());
            self.fonts.extend(style.chars.font_family.iter().cloned());
            carry_export_tag(&src.styles, &mut self.styles, StyleKind::Character, &theirs.name, &style.name);
            let name = style.name.clone();
            if src.styles.stand_ins.contains(&theirs.name) {
                self.styles.stand_ins.insert(name.clone());
            } else {
                self.styles.stand_ins.remove(&name);
            }
            self.loaded.push((StyleKind::Character, name.clone()));
            if put(&mut self.styles.character, style, action) {
                self.claiming.push((StyleKind::Character, name));
            }
            chars.record(&theirs.name, action);
        }
    }

    /// Settles the rule stand-ins once the paragraph and character styles are in; `before` are the document's.
    fn stand_ins(&mut self, before: &BTreeSet<String>) {
        let [_, chars, ..] = &self.kinds;
        let theirs = self.src.styles.stand_ins.iter().map(|n| {
            let mut n = n.clone();
            chars.follow(&mut n);
            n
        });
        let theirs = theirs.collect();
        // A style of the document that did not load may show a stand-in that just stopped being one.
        // Before the incoming entries go in: they may name the ordinary style that took its place.
        self.styles.drop_lost_stand_ins(before);
        for (name, mut names) in std::mem::take(&mut self.rule_names) {
            names.retain_held(&theirs, &self.styles.stand_ins);
            if names == RuleNames::default() {
                self.styles.rule_names.remove(&name);
            } else {
                self.styles.rule_names.insert(name, names);
            }
        }
        self.styles.prune_rule_names();
    }

    fn objects(&mut self) {
        let src = self.src;
        let [para, _, objects, ..] = &mut self.kinds;
        for theirs in &src.styles.object {
            let Some(action) = objects.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
            let mut style = theirs.clone();
            objects.follow(&mut style.name);
            style.based_on.iter_mut().for_each(|n| objects.follow(n));
            style.paragraph_style.iter_mut().for_each(|n| para.follow(n));
            self.swatches.extend(object_swatches(&style).into_iter().cloned());
            self.stroke_styles.extend(style.stroke.as_ref().and_then(|s| named_stroke(&s.kind)).cloned());
            carry_export_tag(&src.styles, &mut self.styles, StyleKind::Object, &theirs.name, &style.name);
            if action == Action::Replace
                && let Some(old) = self.styles.object_style(&style.name)
            {
                self.redefined.push((old.clone(), style.clone()));
            }
            self.loaded.push((StyleKind::Object, style.name.clone()));
            // Object styles hold no shortcut, so none is claimed.
            put(&mut self.styles.object, style, action);
            objects.record(&theirs.name, action);
        }
    }

    fn cells(&mut self) {
        let src = self.src;
        let [para, _, _, cells, _] = &mut self.kinds;
        for theirs in &src.styles.cell {
            let Some(action) = cells.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
            let mut style = theirs.clone();
            cells.follow(&mut style.name);
            style.based_on.iter_mut().for_each(|n| cells.follow(n));
            style.paragraph_style.iter_mut().for_each(|n| para.follow(n));
            self.swatches.extend(cell_swatches(&style).into_iter().cloned());
            self.stroke_styles.extend(cell_stroke_styles(&style).into_iter().cloned());
            carry_export_tag(&src.styles, &mut self.styles, StyleKind::Cell, &theirs.name, &style.name);
            let name = style.name.clone();
            self.loaded.push((StyleKind::Cell, name.clone()));
            if put(&mut self.styles.cell, style, action) {
                self.claiming.push((StyleKind::Cell, name));
            }
            cells.record(&theirs.name, action);
        }
    }

    fn tables(&mut self) {
        let src = self.src;
        let [_, _, _, cells, tables] = &mut self.kinds;
        for theirs in &src.styles.table {
            let Some(action) = tables.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
            let mut style = theirs.clone();
            tables.follow(&mut style.name);
            style.based_on.iter_mut().for_each(|n| tables.follow(n));
            for region in [&mut style.header, &mut style.body, &mut style.footer, &mut style.left_column, &mut style.right_column] {
                region.iter_mut().for_each(|n| cells.follow(n));
            }
            self.swatches.extend(table_swatches(&style).into_iter().cloned());
            self.stroke_styles.extend(table_stroke_styles(&style).into_iter().cloned());
            carry_export_tag(&src.styles, &mut self.styles, StyleKind::Table, &theirs.name, &style.name);
            let name = style.name.clone();
            self.loaded.push((StyleKind::Table, name.clone()));
            if put(&mut self.styles.table, style, action) {
                self.claiming.push((StyleKind::Table, name));
            }
            tables.record(&theirs.name, action);
        }
    }

    /// The composite fonts and mojikumi tables (with the tables those are based on) the loaded text styles name and
    /// the document lacks.
    fn cjk(&mut self) {
        let theirs = &self.src.styles;
        for family in &self.fonts {
            if self.styles.composite_font(family).is_none()
                && let Some(f) = theirs.composite_font(family)
            {
                self.styles.composite_fonts.push(f.clone());
            }
        }
        let mut todo: Vec<String> = self.mojikumi.iter().cloned().collect();
        while let Some(name) = todo.pop() {
            if name.is_empty() || self.styles.mojikumi_tables.iter().any(|t| t.name == name) {
                continue;
            }
            let Some(t) = theirs.mojikumi_tables.iter().find(|t| t.name == name) else { continue };
            todo.push(t.based_on.clone());
            self.styles.mojikumi_tables.push(t.clone());
        }
    }
}

/// The swatches of the file that the loaded styles name and the document lacks, in the file's
/// order; a tint brings its base colour, a gradient its stops' swatches.
fn missing_swatches(doc: &Document, src: &Document, mut used: HashSet<String>) -> Vec<Swatch> {
    let mut todo: Vec<String> = used.iter().cloned().collect();
    while let Some(name) = todo.pop() {
        let built_from: Vec<&String> = match src.swatch(&name).map(|w| &w.value) {
            Some(SwatchValue::Tint { base, .. }) => vec![base],
            Some(SwatchValue::Gradient { gradient }) => gradient.stops.iter().filter_map(|s| s.swatch.as_ref()).collect(),
            _ => vec![],
        };
        for n in built_from {
            if used.insert(n.clone()) {
                todo.push(n.clone());
            }
        }
    }
    let mut seen = HashSet::new();
    src.swatches.iter().filter(|w| used.contains(&w.name) && doc.swatch(&w.name).is_none() && seen.insert(w.name.as_str())).cloned().collect()
}

/// Each attribute a style sets, as `style.load.list {describe}` lists it.
fn settings_rows(kind: StyleKind, styles: &Styles, name: &str) -> Value {
    Value::Array(style_settings(kind, styles, name).into_iter().map(|(key, value)| json!({"key": key, "value": value})).collect())
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "style.load.list";
    let describe = match p.get("describe") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`describe` must be true or false")),
    };
    let (src, _) = source(p, CMD)?;
    let mine = &s.doc()?.doc.styles;
    let mut out = serde_json::Map::new();
    for kind in KINDS {
        let rows: Vec<Value> = loadable(&src.styles, kind)
            .into_iter()
            .map(|name| {
                let conflict = matches!(compare(mine, &src.styles, kind, name), Some((Some(false), _)));
                let mut row = json!({"name": name, "conflict": conflict});
                if describe && conflict {
                    row["incoming"] = settings_rows(kind, &src.styles, name);
                    row["existing"] = settings_rows(kind, mine, name);
                }
                row
            })
            .collect();
        out.insert(kind.id().to_string(), Value::Array(rows));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests;
