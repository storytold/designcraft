//! Load Styles: the paragraph and character styles of another document (`.designcraft` or IDML)
//! come into this one, with the styles, swatches and lists they name.

use std::collections::{BTreeMap, HashMap, HashSet};

use designcraft_color::{Swatch, SwatchValue};
use designcraft_doc::{
    CharAttrs, CharacterStyle, Document, NO_CHAR_STYLE, NO_PARA_STYLE, NumberedList, ParaAttrs, ParagraphStyle, RuleNames, Styles,
};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

const ID: &str = "style.load";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "style.load",
            "Load Styles…",
            [],
            None,
            "{path | base64, name?: the file's name (`.idml` reads IDML), paragraph?: [name], character?: [name], conflicts?: redefine|useExisting|autoRename} — paragraph and character styles of another document (.designcraft or .idml): all of a kind, or the named ones (`[]`: none). The styles, swatches and lists they name come along where this document has none. A style this document defines differently under the same name takes the loaded definition (redefine, the default), stays as it is (useExisting), or the loaded one gets a new name (autoRename) → {paragraph: {added, replaced, renamed: {name: new name}}, character: {…}, swatches: [name], warnings?: [what the import of an .idml file could not keep of the paragraph styles loaded, such as a bullet glyph of a font that is not available], shortcutsDropped?: [a loaded style's shortcut that was not kept, with the reason: another style holds the chord, or it is not one a style may hold]} — a shortcut isn't part of a style's definition: a style that differs only by it is the same, and a replaced style whose loaded copy has no shortcut keeps its own",
            has_doc,
            load
        ),
        cmd!(query "style.load.list", "List Styles in File", [], None,
            "{path | base64, name?} → {paragraph: [{name, conflict}], character: [{name, conflict}]} — the styles `style.load` would bring; `conflict`: this document defines a style of that name differently (shortcuts aside)",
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

/// The loaded styles of one kind (paragraph or character), by their name in the file.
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
/// paragraph attributes. `true` marks a paragraph style.
fn para_refs(s: &ParagraphStyle) -> Vec<(bool, String)> {
    let chars = para_char_styles(&s.para);
    s.based_on.iter().chain(&s.next_style).map(|n| (true, n.clone())).chain(chars.map(|n| (false, n.clone()))).collect()
}

fn char_swatches(c: &CharAttrs) -> impl Iterator<Item = &String> {
    [&c.fill, &c.stroke, &c.underline_color, &c.strikethrough_color].into_iter().flatten()
}

fn para_swatches(p: &ParaAttrs) -> impl Iterator<Item = &String> {
    p.rule_above.iter().chain(&p.rule_below).map(|r| &r.color).chain(&p.shading_color).chain(&p.border_color)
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

/// Decide what happens to every asked-for style and to the styles those name. A style the
/// document defines the same way is left alone; one that is only named by another is added when
/// the document has none, and never replaces one.
fn plan(doc: &Document, src: &Document, paragraph: Option<&[String]>, character: Option<&[String]>, conflict: Conflict) -> Result<(Kind, Kind)> {
    let (theirs, mine) = (&src.styles, &doc.styles);
    let mut todo: Vec<(bool, String)> = Vec::new();
    match paragraph {
        Some(names) => {
            for n in names {
                if n == NO_PARA_STYLE || theirs.para(n).is_none() {
                    return Err(bad(ID, format!("the file has no paragraph style `{n}`")));
                }
                todo.push((true, n.clone()));
            }
        }
        None => todo.extend(theirs.paragraph.iter().filter(|s| s.name != NO_PARA_STYLE).map(|s| (true, s.name.clone()))),
    }
    match character {
        Some(names) => {
            for n in names {
                if n == NO_CHAR_STYLE || theirs.char_style(n).is_none() {
                    return Err(bad(ID, format!("the file has no character style `{n}`")));
                }
                todo.push((false, n.clone()));
            }
        }
        None => todo.extend(theirs.character.iter().filter(|s| s.name != NO_CHAR_STYLE).map(|s| (false, s.name.clone()))),
    }
    let asked: HashSet<(bool, String)> = todo.iter().cloned().collect();
    let (mut para, mut chars) = (Kind::default(), Kind::default());
    while let Some(key) = todo.pop() {
        let (is_para, name) = (key.0, key.1.as_str());
        let kind = if is_para { &mut para } else { &mut chars };
        if kind.actions.contains_key(name) {
            continue;
        }
        // Is the document's style of that name the same, and which styles does the file's name?
        let (same, refs) = if is_para {
            let Some(s) = theirs.para(name).filter(|s| s.name != NO_PARA_STYLE) else { continue };
            let stand_ins = theirs.rule_names.get(name).into_iter().flat_map(|n| n.chars.values().chain(n.bullet.values()));
            let mut refs = para_refs(s);
            refs.extend(stand_ins.map(|n| (false, n.clone())));
            (mine.para(name).map(|m| same_para(mine, theirs, m, s)), refs)
        } else {
            let Some(s) = theirs.char_style(name).filter(|s| s.name != NO_CHAR_STYLE) else { continue };
            (mine.char_style(name).map(|m| same_char(mine, theirs, m, s)), s.based_on.iter().map(|b| (false, b.clone())).collect())
        };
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
    let order = theirs.paragraph.iter().map(|s| (true, &s.name)).chain(theirs.character.iter().map(|s| (false, &s.name)));
    for (is_para, name) in order {
        let kind = if is_para { &mut para } else { &mut chars };
        if kind.actions.get(name) != Some(&Action::Rename) || kind.renames.contains_key(name) {
            continue;
        }
        // A built-in style comes in as an ordinary one, without its brackets.
        let base = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).filter(|n| !n.is_empty()).unwrap_or(name);
        let taken = |n: &str| {
            (if is_para { mine.para(n).is_some() } else { mine.char_style(n).is_some() })
                || kind.actions.get(n).is_some_and(|a| *a != Action::Skip)
                || kind.renames.values().any(|r| r == n)
        };
        let new = Styles::unique_name(taken, base);
        kind.renames.insert(name.clone(), new);
    }
    Ok((para, chars))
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

/// A loaded style and one the document keeps can name each other as their base.
/// The first of `loaded` that is based on itself, as "paragraph style `A`".
fn based_on_loop(styles: &Styles, loaded: &[(bool, String)]) -> Option<String> {
    loaded.iter().find_map(|(is_para, name)| {
        let looped = if *is_para {
            styles.para(name).and_then(|s| s.based_on.as_deref()).is_some_and(|b| styles.para_based_on_cycles(name, b))
        } else {
            styles.char_style(name).and_then(|s| s.based_on.as_deref()).is_some_and(|b| styles.char_based_on_cycles(name, b))
        };
        looped.then(|| format!("{} style `{name}`", if *is_para { "paragraph" } else { "character" }))
    })
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    let (src, style_warnings) = source(p, ID)?;
    let conflict = conflict_param(p)?;
    let (paragraph, character) = (names(p, "paragraph")?, names(p, "character")?);
    let doc = s.doc()?.doc.clone();
    let mut loaded = merge(&doc, &src, paragraph.as_deref(), character.as_deref(), conflict, &style_warnings)?;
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

/// Bring the paragraph and character styles named `paragraph` and `character` that `src` has into
/// `doc`, with the styles, swatches and lists they name, where `doc` has none of that name: a style
/// `doc` already has keeps its definition (pages moved from another document).
pub(crate) fn adopt_used(doc: &mut Document, src: &Document, paragraph: &[String], character: &[String], command: &str) -> Result<()> {
    let paragraph: Vec<String> = paragraph.iter().filter(|n| *n != NO_PARA_STYLE && src.styles.para(n).is_some()).cloned().collect();
    let character: Vec<String> = character.iter().filter(|n| *n != NO_CHAR_STYLE && src.styles.char_style(n).is_some()).cloned().collect();
    let loaded = merge(doc, src, Some(&paragraph), Some(&character), Conflict::UseExisting, &HashMap::new())?;
    if let Some(looped) = &loaded.looped {
        return Err(bad(command, format!("{looped} would be based on itself here: change what it is based on in the document it comes from first")));
    }
    if loaded.changed {
        loaded.apply(doc);
    }
    Ok(())
}

/// What loading styles from another document makes of a document's styles.
struct Loaded {
    styles: Styles,
    swatches: Vec<Swatch>,
    lists: Vec<NumberedList>,
    report: Value,
    /// A style is added, replaced or renamed.
    changed: bool,
    /// A loaded style that would be based on itself, such as "paragraph style `A`".
    looped: Option<String>,
}

impl Loaded {
    fn apply(self, d: &mut Document) {
        *d.styles_mut() = self.styles;
        d.swatches.extend(self.swatches);
        d.settings.lists.extend(self.lists);
    }
}

/// The styles of `doc` with the asked-for styles of `src` loaded (see [`plan`]), and the swatches
/// and lists they bring.
fn merge(
    doc: &Document,
    src: &Document,
    paragraph: Option<&[String]>,
    character: Option<&[String]>,
    conflict: Conflict,
    style_warnings: &HashMap<String, Vec<String>>,
) -> Result<Loaded> {
    let (mut para, mut chars) = plan(doc, src, paragraph, character, conflict)?;

    let mut styles = (*doc.styles).clone();
    let (mut swatches, mut lists): (HashSet<String>, HashSet<String>) = Default::default();
    // (kind, name here) of every style that came in, for the based-on check.
    let mut loaded: Vec<(bool, String)> = Vec::new();
    // The loaded styles that bring a shortcut of their own, the ones that may take a chord from another.
    let mut claiming: Vec<(bool, String)> = Vec::new();
    // What the import warned about the paragraph styles that come in, and not about the others.
    let mut warnings: Vec<String> = Vec::new();
    // The stand-ins for the rules of the paragraph styles that come in, under their names here.
    let mut rule_names = Vec::new();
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
        loaded.push((true, style.name.clone()));
        // The stand-ins for its rules come with it.
        let mut names = src.styles.rule_names.get(&theirs.name).cloned().unwrap_or_default();
        names.follow(|n| chars.follow(n));
        rule_names.push((style.name.clone(), names));
        match styles.para_mut(&style.name) {
            Some(m) if action == Action::Replace => {
                // A copy without a shortcut leaves the document's own.
                if style.shortcut.is_empty() {
                    style.shortcut = m.shortcut.clone();
                } else {
                    claiming.push((true, style.name.clone()));
                }
                *m = style;
                para.replaced.push(theirs.name.clone());
            }
            _ => {
                if action == Action::Add {
                    para.added.push(theirs.name.clone());
                }
                claiming.push((true, style.name.clone()));
                styles.paragraph.push(style);
            }
        }
    }
    for theirs in &src.styles.character {
        let Some(action) = chars.actions.remove(&theirs.name).filter(|a| *a != Action::Skip) else { continue };
        let mut style = theirs.clone();
        chars.follow(&mut style.name);
        style.based_on.iter_mut().for_each(|n| chars.follow(n));
        swatches.extend(char_swatches(&style.chars).cloned());
        carry_export_tag(&src.styles, &mut styles, 'c', &theirs.name, &style.name);
        if src.styles.stand_ins.contains(&theirs.name) {
            styles.stand_ins.insert(style.name.clone());
        } else {
            styles.stand_ins.remove(&style.name);
        }
        loaded.push((false, style.name.clone()));
        match styles.char_style_mut(&style.name) {
            Some(m) if action == Action::Replace => {
                if style.shortcut.is_empty() {
                    style.shortcut = m.shortcut.clone();
                } else {
                    claiming.push((false, style.name.clone()));
                }
                *m = style;
                chars.replaced.push(theirs.name.clone());
            }
            _ => {
                if action == Action::Add {
                    chars.added.push(theirs.name.clone());
                }
                claiming.push((false, style.name.clone()));
                styles.character.push(style);
            }
        }
    }
    let theirs = src.styles.stand_ins.iter().map(|n| {
        let mut n = n.clone();
        chars.follow(&mut n);
        n
    });
    let theirs = theirs.collect();
    // A style of the document that did not load may show a stand-in that just stopped being one.
    // Before the incoming entries go in: they may name the ordinary style that took its place.
    styles.drop_lost_stand_ins(&doc.styles.stand_ins);
    for (name, mut names) in rule_names {
        names.retain_held(&theirs, &styles.stand_ins);
        if names == RuleNames::default() {
            styles.rule_names.remove(&name);
        } else {
            styles.rule_names.insert(name, names);
        }
    }
    styles.prune_rule_names();
    let looped = based_on_loop(&styles, &loaded);
    // A loaded style keeps its shortcut only while it is a chord a style may hold and no other style holds it.
    let dropped = super::style::drop_taken_shortcuts(&mut styles, &claiming);

    let swatches = missing_swatches(doc, src, swatches);
    let lists: Vec<NumberedList> = {
        let mut seen = HashSet::new();
        let has = |n: &str| doc.settings.lists.iter().any(|l| l.name == n);
        src.settings.lists.iter().filter(|l| lists.contains(&l.name) && !has(&l.name) && seen.insert(l.name.as_str())).cloned().collect()
    };
    let mut report =
        json!({"paragraph": para.report(), "character": chars.report(), "swatches": swatches.iter().map(|w| &w.name).collect::<Vec<_>>()});
    // Only when the import had something to say.
    if !warnings.is_empty() {
        report["warnings"] = json!(warnings);
    }
    if !dropped.is_empty() {
        report["shortcutsDropped"] = json!(dropped);
    }
    let changed = para.changes() || chars.changes();
    Ok(Loaded { styles, swatches, lists, report, changed, looped })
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
    let row = |name: &str, conflict: bool| json!({"name": name, "conflict": conflict});
    let paragraph: Vec<Value> = src
        .styles
        .paragraph
        .iter()
        .filter(|x| x.name != NO_PARA_STYLE)
        .map(|x| row(&x.name, mine.para(&x.name).is_some_and(|m| !same_para(mine, &src.styles, m, x))))
        .collect();
    let character: Vec<Value> = src
        .styles
        .character
        .iter()
        .filter(|x| x.name != NO_CHAR_STYLE)
        .map(|x| row(&x.name, mine.char_style(&x.name).is_some_and(|m| !same_char(mine, &src.styles, m, x))))
        .collect();
    Ok(json!({"paragraph": paragraph, "character": character}))
}

#[cfg(test)]
mod tests;
