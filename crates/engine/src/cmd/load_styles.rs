//! Load Styles: the paragraph, character, cell and table styles of another document (`.designcraft` or IDML) come
//! into this one, with the styles, swatches and lists they name.

use std::collections::{BTreeMap, HashMap, HashSet};

use designcraft_color::{Swatch, SwatchValue};
use designcraft_doc::{
    AltFillsAttrs, AltStrokesAttrs, CellStroke, CellStrokeAttrs, CellStyle, CharAttrs, CharacterStyle, Document, NO_CELL_STYLE, NO_CHAR_STYLE,
    NO_PARA_STYLE, NO_TABLE_STYLE, NumberedList, ParaAttrs, ParagraphStyle, Styles, Table, TableStyle, resolve_cell_style, restyle_table,
    restyle_table_cells,
};
use serde_json::{Value, json};

use super::style::shortcut::StyleKind;
use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

const ID: &str = "style.load";

/// The kinds of style that load, in the order they are listed and reported. Each sits at the index `kind as usize`.
const KINDS: [StyleKind; 4] = [StyleKind::Paragraph, StyleKind::Character, StyleKind::Cell, StyleKind::Table];

/// The styles to load of each kind, in [`KINDS`] order: every one (`None`) or the named ones.
type Asked<'a> = [Option<&'a [String]>; 4];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "style.load",
            "Load Styles…",
            [],
            None,
            "{path | base64, name?: the file's name (`.idml` reads IDML), paragraph?: [name], character?: [name], cell?: [name], table?: [name], conflicts?: redefine|useExisting|autoRename} — styles of another document (.designcraft or .idml): the named ones of each kind (`[]`: none); without a list, every paragraph and character style and no cell or table style. The styles, swatches and lists they name come along where this document has none: a table style brings its based-on chain and the cell styles of its regions, a cell style its based-on chain and its paragraph style. A style this document defines differently under the same name takes the loaded definition (redefine, the default: the cells and tables using a redefined cell or table style take it and keep their overrides), stays as it is (useExisting), or the loaded one gets a new name (autoRename; the loaded styles that name it follow) → {paragraph: {added, replaced, renamed: {name: new name}}, character: {…}, cell: {…}, table: {…}, swatches: [name], warnings?: [what the import of an .idml file could not keep of the paragraph styles loaded, such as a bullet glyph of a font that is not available], shortcutsDropped?: [a loaded style's shortcut that was not kept, with the reason: another style holds the chord, or it is not one a style may hold]} — a shortcut isn't part of a style's definition: a style that differs only by it is the same, and a replaced style whose loaded copy has no shortcut keeps its own",
            has_doc,
            load
        ),
        cmd!(query "style.load.list", "List Styles in File", [], None,
            "{path | base64, name?} → {paragraph: [{name, conflict}], character: […], cell: […], table: […]} — the styles `style.load` can bring; `conflict`: this document defines a style of that name differently (shortcuts aside)",
            has_doc, list),
    ]
}

/// What happens to a loaded style when the document defines its name differently.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Conflict {
    /// The loaded definition replaces the document's.
    Redefine,
    /// The document's style stays.
    UseExisting,
    /// The loaded style comes in under a free name (`Name 2`).
    AutoRename,
}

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
    let (bytes, name) = match (str_param(p, "path"), str_param(p, "base64")) {
        (_, Some(b)) => (super::file::base64_decode(b), str_param(p, "name").unwrap_or("").to_string()),
        (Some(path), None) => (crate::io::read_file(path).map_err(|e| bad(id, e))?, path.to_string()),
        _ => return Err(bad(id, "give `path` or `base64`")),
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

/// The character styles paragraph attributes name: nested, GREP and nested line styles, the drop
/// cap style, and the bullet and number styles.
pub(crate) fn para_char_styles(p: &ParaAttrs) -> impl Iterator<Item = &String> {
    p.nested_styles
        .iter()
        .flatten()
        .map(|n| &n.style)
        .chain(p.grep_styles.iter().flatten().map(|g| &g.style))
        .chain(p.nested_line_styles.iter().flatten().map(|l| &l.style))
        .chain(&p.drop_cap_style)
        .chain(&p.bullet_char_style)
        .chain(&p.number_char_style)
}

/// The styles a paragraph style names: its base, its next style and the character styles of its
/// paragraph attributes.
fn para_refs(s: &ParagraphStyle) -> Vec<(StyleKind, String)> {
    let chars = para_char_styles(&s.para).map(|n| (StyleKind::Character, n.clone()));
    s.based_on.iter().chain(&s.next_style).map(|n| (StyleKind::Paragraph, n.clone())).chain(chars).collect()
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
    [&c.fill, &c.stroke, &c.underline_color, &c.strikethrough_color].into_iter().flatten()
}

fn para_swatches(p: &ParaAttrs) -> impl Iterator<Item = &String> {
    p.rule_above.iter().chain(&p.rule_below).map(|r| &r.color).chain(&p.shading_color).chain(&p.border_color)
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
fn same_para(mine: &ParagraphStyle, theirs: &ParagraphStyle) -> bool {
    ParagraphStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
}

fn same_char(mine: &CharacterStyle, theirs: &CharacterStyle) -> bool {
    CharacterStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
}

fn same_cell(mine: &CellStyle, theirs: &CellStyle) -> bool {
    CellStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
}

fn same_table(mine: &TableStyle, theirs: &TableStyle) -> bool {
    TableStyle { shortcut: theirs.shortcut.clone(), ..mine.clone() } == *theirs
}

/// The style that stands for "none" of `kind`: it never loads.
fn no_style(kind: StyleKind) -> &'static str {
    match kind {
        StyleKind::Paragraph => NO_PARA_STYLE,
        StyleKind::Character => NO_CHAR_STYLE,
        StyleKind::Cell => NO_CELL_STYLE,
        StyleKind::Table => NO_TABLE_STYLE,
    }
}

/// The names of the styles of `kind` that can load, in list order.
fn loadable(styles: &Styles, kind: StyleKind) -> Vec<&str> {
    let names: Vec<&str> = match kind {
        StyleKind::Paragraph => styles.paragraph.iter().map(|s| s.name.as_str()).collect(),
        StyleKind::Character => styles.character.iter().map(|s| s.name.as_str()).collect(),
        StyleKind::Cell => styles.cell.iter().map(|s| s.name.as_str()).collect(),
        StyleKind::Table => styles.table.iter().map(|s| s.name.as_str()).collect(),
    };
    names.into_iter().filter(|n| *n != no_style(kind)).collect()
}

fn has(styles: &Styles, kind: StyleKind, name: &str) -> bool {
    match kind {
        StyleKind::Paragraph => styles.para(name).is_some(),
        StyleKind::Character => styles.char_style(name).is_some(),
        StyleKind::Cell => styles.cell.iter().any(|s| s.name == name),
        StyleKind::Table => styles.table.iter().any(|s| s.name == name),
    }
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
            (mine.para(name).map(|m| same_para(m, s)), para_refs(s))
        }
        StyleKind::Character => {
            let s = theirs.char_style(name)?;
            (mine.char_style(name).map(|m| same_char(m, s)), s.based_on.iter().map(|b| (StyleKind::Character, b.clone())).collect())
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
/// the document has none, and never replaces one.
fn plan(doc: &Document, src: &Document, asked: Asked, conflict: Conflict) -> Result<[Kind; 4]> {
    let (theirs, mine) = (&src.styles, &doc.styles);
    let mut todo: Vec<(StyleKind, String)> = Vec::new();
    for (kind, names) in KINDS.into_iter().zip(asked) {
        match names {
            Some(names) => {
                for n in names {
                    if n == no_style(kind) || !has(theirs, kind, n) {
                        return Err(bad(ID, format!("the file has no {} style `{n}`", kind.label())));
                    }
                    todo.push((kind, n.clone()));
                }
            }
            None => todo.extend(loadable(theirs, kind).into_iter().map(|n| (kind, n.to_string()))),
        }
    }
    let asked: HashSet<(StyleKind, String)> = todo.iter().cloned().collect();
    let mut kinds: [Kind; 4] = Default::default();
    while let Some(key) = todo.pop() {
        let kind = &mut kinds[key.0 as usize];
        if kind.actions.contains_key(&key.1) {
            continue;
        }
        // Is the document's style of that name the same, and which styles does the file's name?
        let Some((same, refs)) = compare(mine, theirs, key.0, &key.1) else { continue };
        let action = match same {
            None => Action::Add,
            Some(false) if asked.contains(&key) => match conflict {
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
    // Free names for the renamed styles, in the file's order.
    for k in KINDS {
        let kind = &mut kinds[k as usize];
        for name in loadable(theirs, k) {
            if kind.actions.get(name) != Some(&Action::Rename) || kind.renames.contains_key(name) {
                continue;
            }
            // A built-in style comes in as an ordinary one, without its brackets.
            let base = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).filter(|n| !n.is_empty()).unwrap_or(name);
            let taken = |n: &str| has(mine, k, n) || kind.actions.get(n).is_some_and(|a| *a != Action::Skip) || kind.renames.values().any(|r| r == n);
            let new = Styles::unique_name(taken, base);
            kind.renames.insert(name.to_string(), new);
        }
    }
    Ok(kinds)
}

/// The `conflicts` parameter: how a style that differs under the same name is handled.
fn conflict_param(p: &Value) -> Result<Conflict> {
    Ok(match p.get("conflicts") {
        None | Some(Value::Null) => Conflict::Redefine,
        Some(v) => match v.as_str() {
            Some("redefine") => Conflict::Redefine,
            Some("useExisting") => Conflict::UseExisting,
            Some("autoRename") => Conflict::AutoRename,
            _ => return Err(bad(ID, "`conflicts` must be redefine, useExisting or autoRename")),
        },
    })
}

/// Give the loaded style `ours` the export tag the source had for `theirs` (`kind` is `p` or `c`).
fn carry_export_tag(src: &Styles, dst: &mut Styles, kind: char, theirs: &str, ours: &str) {
    let tag = format!("{kind}:{ours}");
    match src.export_tags.get(&format!("{kind}:{theirs}")) {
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
            StyleKind::Cell => comes_back(name, |n| styles.cell.iter().find(|s| s.name == n).and_then(|s| s.based_on.as_deref())),
            StyleKind::Table => comes_back(name, |n| styles.table.iter().find(|s| s.name == n).and_then(|s| s.based_on.as_deref())),
        };
        looped.then(|| format!("{} style `{name}`", kind.label()))
    })
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    let conflict = conflict_param(p)?;
    let (paragraph, character) = (names(p, "paragraph")?, names(p, "character")?);
    // Without a list no cell or table style loads, so calls that name only text styles load what they always did.
    let (cell, table) = (names(p, "cell")?.unwrap_or_default(), names(p, "table")?.unwrap_or_default());
    let (src, style_warnings) = source(p, ID)?;
    let doc = s.doc()?.doc.clone();
    let asked = [paragraph.as_deref(), character.as_deref(), Some(cell.as_slice()), Some(table.as_slice())];
    let mut loaded = merge(&doc, &src, asked, conflict, &style_warnings)?;
    if let Some(looped) = &loaded.looped {
        return Err(bad(ID, format!("{looped} would be based on itself; load the style it is based on as well")));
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
    let asked = [Some(paragraph.as_slice()), Some(character.as_slice()), Some(cell.as_slice()), Some(table.as_slice())];
    let loaded = merge(doc, src, asked, Conflict::UseExisting, &HashMap::new())?;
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
    lists: Vec<NumberedList>,
    report: Value,
    /// A style is added, replaced or renamed.
    changed: bool,
    /// A cell or table style is added or replaced, so tables using it may have to take it.
    restyle: bool,
    /// A sentence for each shortcut of a loaded style that was not kept.
    dropped: Vec<String>,
    /// A loaded style that would be based on itself, such as "paragraph style `A`".
    looped: Option<String>,
}

impl Loaded {
    /// Load Styles: the user asks for the styles, so tables using one take it as they take a style
    /// edit. Styles that only come along with a copy leave them as they are ([`adopt_used`]).
    fn apply(self, d: &mut Document) {
        // The styles before the load, for the overrides tables keep.
        let old = self.restyle.then(|| d.styles.clone());
        self.add(d);
        if let Some(old) = old {
            restyle_tables(d, &old);
        }
    }

    /// Puts the styles, swatches and lists into `d`; its tables stay as they are.
    fn add(self, d: &mut Document) {
        *d.styles_mut() = self.styles;
        let new_swatches = !self.swatches.is_empty();
        d.swatches.extend(self.swatches);
        if new_swatches {
            // A copied gradient's stops cache the source's colours; a stop naming a swatch this
            // document already had takes this document's colour.
            d.refresh_gradient_stops();
        }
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
    fn shortcut(&mut self) -> &mut String;
}

macro_rules! impl_loadable {
    ($($t:ty),*) => {$(
        impl Loadable for $t {
            fn name(&self) -> &str {
                &self.name
            }
            fn shortcut(&mut self) -> &mut String {
                &mut self.shortcut
            }
        }
    )*};
}
impl_loadable!(ParagraphStyle, CharacterStyle, CellStyle, TableStyle);

/// Puts the loaded `style` into `list`: a replace takes the place of the document's style of its name and keeps the
/// document's shortcut when the loaded copy has none; anything else is added at the end. True when the style brings
/// a shortcut of its own, which may take a chord from another style.
fn put<T: Loadable>(list: &mut Vec<T>, mut style: T, action: Action) -> bool {
    if action == Action::Replace
        && let Some(mine) = list.iter_mut().find(|m| m.name() == style.name())
    {
        let own = !style.shortcut().is_empty();
        if !own {
            *style.shortcut() = mine.shortcut().clone();
        }
        *mine = style;
        return own;
    }
    list.push(style);
    true
}

/// The styles of `doc` with the asked-for styles of `src` loaded (see [`plan`]), and the swatches
/// and lists they bring.
fn merge(doc: &Document, src: &Document, asked: Asked, conflict: Conflict, style_warnings: &HashMap<String, Vec<String>>) -> Result<Loaded> {
    let [mut para, mut chars, mut cells, mut tables] = plan(doc, src, asked, conflict)?;

    let mut styles = (*doc.styles).clone();
    let (mut swatches, mut lists): (HashSet<String>, HashSet<String>) = Default::default();
    // (kind, name here) of every style that came in, for the based-on check.
    let mut loaded: Vec<(StyleKind, String)> = Vec::new();
    // The loaded styles that bring a shortcut of their own, the ones that may take a chord from another.
    let mut claiming: Vec<(StyleKind, String)> = Vec::new();
    // What the import warned about the paragraph styles that come in, and not about the others.
    let mut warnings: Vec<String> = Vec::new();
    for theirs in &src.styles.paragraph {
        let Some(action) = para.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
        for w in style_warnings.get(&theirs.name).into_iter().flatten() {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
        let mut style = theirs.clone();
        para.follow(&mut style.name);
        style.based_on.iter_mut().chain(&mut style.next_style).for_each(|n| para.follow(n));
        let p = &mut style.para;
        p.nested_styles.iter_mut().flatten().for_each(|n| chars.follow(&mut n.style));
        p.grep_styles.iter_mut().flatten().for_each(|g| chars.follow(&mut g.style));
        p.nested_line_styles.iter_mut().flatten().for_each(|l| chars.follow(&mut l.style));
        p.drop_cap_style.iter_mut().chain(&mut p.bullet_char_style).chain(&mut p.number_char_style).for_each(|n| chars.follow(n));
        swatches.extend(char_swatches(&style.chars).chain(para_swatches(&style.para)).cloned());
        lists.extend(style.para.list_name.iter().cloned());
        carry_export_tag(&src.styles, &mut styles, 'p', &theirs.name, &style.name);
        let name = style.name.clone();
        loaded.push((StyleKind::Paragraph, name.clone()));
        if put(&mut styles.paragraph, style, action) {
            claiming.push((StyleKind::Paragraph, name));
        }
        para.record(&theirs.name, action);
    }
    for theirs in &src.styles.character {
        let Some(action) = chars.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
        let mut style = theirs.clone();
        chars.follow(&mut style.name);
        style.based_on.iter_mut().for_each(|n| chars.follow(n));
        swatches.extend(char_swatches(&style.chars).cloned());
        carry_export_tag(&src.styles, &mut styles, 'c', &theirs.name, &style.name);
        let name = style.name.clone();
        loaded.push((StyleKind::Character, name.clone()));
        if put(&mut styles.character, style, action) {
            claiming.push((StyleKind::Character, name));
        }
        chars.record(&theirs.name, action);
    }
    for theirs in &src.styles.cell {
        let Some(action) = cells.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
        let mut style = theirs.clone();
        cells.follow(&mut style.name);
        style.based_on.iter_mut().for_each(|n| cells.follow(n));
        style.paragraph_style.iter_mut().for_each(|n| para.follow(n));
        swatches.extend(cell_swatches(&style).into_iter().cloned());
        let name = style.name.clone();
        loaded.push((StyleKind::Cell, name.clone()));
        if put(&mut styles.cell, style, action) {
            claiming.push((StyleKind::Cell, name));
        }
        cells.record(&theirs.name, action);
    }
    for theirs in &src.styles.table {
        let Some(action) = tables.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
        let mut style = theirs.clone();
        tables.follow(&mut style.name);
        style.based_on.iter_mut().for_each(|n| tables.follow(n));
        for region in [&mut style.header, &mut style.body, &mut style.footer, &mut style.left_column, &mut style.right_column] {
            region.iter_mut().for_each(|n| cells.follow(n));
        }
        swatches.extend(table_swatches(&style).into_iter().cloned());
        let name = style.name.clone();
        loaded.push((StyleKind::Table, name.clone()));
        if put(&mut styles.table, style, action) {
            claiming.push((StyleKind::Table, name));
        }
        tables.record(&theirs.name, action);
    }
    let looped = based_on_loop(&styles, &loaded);
    // A loaded style keeps its shortcut only while it is a chord a style may hold and no other style holds it.
    let dropped = super::style::drop_taken_shortcuts(&mut styles, &claiming);

    let swatches = missing_swatches(doc, src, swatches);
    let lists: Vec<NumberedList> = {
        let mut seen = HashSet::new();
        let has = |n: &str| doc.settings.lists.iter().any(|l| l.name == n);
        src.settings.lists.iter().filter(|l| lists.contains(&l.name) && !has(&l.name) && seen.insert(l.name.as_str())).cloned().collect()
    };
    let mut report = json!({
        "paragraph": para.report(),
        "character": chars.report(),
        "cell": cells.report(),
        "table": tables.report(),
        "swatches": swatches.iter().map(|w| &w.name).collect::<Vec<_>>(),
    });
    // Only when the import had something to say.
    if !warnings.is_empty() {
        report["warnings"] = json!(warnings);
    }
    if !dropped.is_empty() {
        report["shortcutsDropped"] = json!(dropped);
    }
    let restyle = cells.changes() || tables.changes();
    let changed = para.changes() || chars.changes() || restyle;
    Ok(Loaded { styles, swatches, lists, report, changed, restyle, dropped, looped })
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

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let (src, _) = source(p, "style.load.list")?;
    let mine = &s.doc()?.doc.styles;
    let mut out = serde_json::Map::new();
    for kind in KINDS {
        let rows: Vec<Value> = loadable(&src.styles, kind)
            .into_iter()
            .map(|name| json!({"name": name, "conflict": matches!(compare(mine, &src.styles, kind, name), Some((Some(false), _)))}))
            .collect();
        out.insert(kind.label().to_string(), Value::Array(rows));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests;
