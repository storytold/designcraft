//! Save Styles: a document's styles, with everything they name, in a `.designcraft` file that Load Styles reads into
//! other documents.

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, StyleKind, style_settings};
use serde_json::{Map, Value, json};

use super::super::load_styles::{Asked, Conflict, Conflicts, load_styles, no_style};
use super::{Result, Session, bad};

const CMD: &str = "style.save";

/// A kind named in a parameter.
fn kind_of(v: &Value) -> Result<StyleKind> {
    v.as_str().and_then(StyleKind::parse).ok_or_else(|| {
        let k = v.as_str().map_or_else(|| v.to_string(), str::to_string);
        bad(CMD, format!("unknown kind `{k}`"))
    })
}

/// `kinds`: the kinds to save, each once; all five without it.
fn kinds_param(p: &Value) -> Result<Vec<StyleKind>> {
    match p.get("kinds") {
        None | Some(Value::Null) => Ok(StyleKind::ALL.to_vec()),
        Some(Value::Array(a)) => {
            let mut kinds = Vec::new();
            for v in a {
                let k = kind_of(v)?;
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            Ok(kinds)
        }
        Some(_) => Err(bad(CMD, "`kinds` must be a list of kinds")),
    }
}

/// `names`: the styles to save of the kinds it names (every style of the other kinds), each one the document has.
fn names_param(p: &Value, d: &Document, kinds: &[StyleKind]) -> Result<Vec<(StyleKind, Vec<String>)>> {
    let empty = Map::new();
    let map: &Map<String, Value> = match p.get("names") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(_) => return Err(bad(CMD, "`names` must map kinds to lists of style names")),
    };
    let mut out = Vec::new();
    for (k, list) in map {
        let kind = StyleKind::parse(k).ok_or_else(|| bad(CMD, format!("unknown kind `{k}`")))?;
        if !kinds.contains(&kind) {
            return Err(bad(CMD, format!("`names.{k}`: {k} styles are not among `kinds`")));
        }
        let names = list
            .as_array()
            .and_then(|a| a.iter().map(|n| n.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
            .ok_or_else(|| bad(CMD, format!("`names.{k}` must be a list of style names")))?;
        if let Some(n) = names.iter().find(|n| !d.styles.has(kind, n)) {
            return Err(bad(CMD, format!("no {} style `{n}`", kind.label())));
        }
        out.push((kind, names));
    }
    Ok(out)
}

/// What Load Styles is asked to bring from the document into the file: every style of each kind in `kinds`, or the
/// ones `names` gives with the kind's built-ins; nothing of the other kinds.
fn asked(d: &Document, kinds: &[StyleKind], names: Vec<(StyleKind, Vec<String>)>) -> Asked {
    let mut asked = Asked::none();
    for kind in kinds.iter().copied() {
        asked = asked.with(kind, None);
    }
    for (kind, mut chosen) in names {
        for b in d.styles.names(kind).into_iter().filter(|n| kind.is_builtin(n)) {
            if !chosen.iter().any(|c| c == b) {
                chosen.push(b.to_string());
            }
        }
        // The "none" style is in every document and never loads.
        chosen.retain(|n| n != no_style(kind));
        asked = asked.with(kind, Some(chosen));
    }
    asked
}

/// `style.save`: a document with one empty page whose styles are the chosen ones and everything they need (based-on
/// chains, next styles, the character styles paragraph styles name, region cell styles, the paragraph styles of cell
/// and object styles, swatches, stroke styles, numbered lists, composite fonts, mojikumi tables, export tags and their
/// groups), as Load Styles brings them, written to `path` or returned.
pub(super) fn save_styles(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let kinds = kinds_param(p)?;
    let names = names_param(p, d, &kinds)?;
    let asked = asked(d, &kinds, names);
    let mut file = Document::new(&NewDocument::default());
    // Of a new document's swatches only the special ones stay ([Paper] can be edited), as this document defines them:
    // the others would stand in for the document's own colours of the same names, which Load Styles brings where a
    // style names them.
    file.swatches.retain(|w| w.locked);
    for w in &mut file.swatches {
        if let Some(own) = d.swatch(&w.name) {
            w.clone_from(own);
        }
    }
    // The styles the chosen ones name come with the document's definitions too, so a saved style resolves in the file
    // as it does here even when it is based on a built-in the new file defines its own way.
    load_styles(&mut file, d, &asked, &Conflicts::all(Conflict::Redefine).with_dependencies())?;
    // Load Styles leaves a style defined the same way alone, export tag included: such a style takes the document's.
    for kind in StyleKind::ALL {
        let prefix = kind.tag_prefix();
        let same = |n: &str| d.styles.has(kind, n) && style_settings(kind, &file.styles, n) == style_settings(kind, &d.styles, n);
        let names: Vec<String> = file.styles.names(kind).into_iter().filter(|n| same(n)).map(str::to_string).collect();
        for n in names {
            let key = format!("{prefix}:{n}");
            match d.styles.export_tags.get(&key) {
                Some(tag) => file.styles_mut().export_tags.insert(key, tag.clone()),
                None => file.styles_mut().export_tags.remove(&key),
            };
        }
    }
    let styles: usize = kinds.iter().map(|k| file.styles.names(*k).into_iter().filter(|n| *n != no_style(*k)).count()).sum();
    let bytes = crate::cmd::file::to_bytes(&file)?;
    match p.get("path") {
        Some(Value::String(path)) => {
            crate::io::write_file(path, &bytes).map_err(|e| bad(CMD, e))?;
            Ok(json!({"path": path, "styles": styles}))
        }
        None | Some(Value::Null) => Ok(json!({"base64": crate::cmd::file::base64_encode(&bytes), "styles": styles})),
        Some(v) => Err(bad(CMD, format!("`path` must be a file path, not {v}"))),
    }
}
