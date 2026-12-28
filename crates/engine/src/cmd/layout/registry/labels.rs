//! Colour labels of pages and parents in the Pages panel.

use std::sync::Arc;

use designcraft_doc::PageLabel;

use super::super::parents::parent_ref;
use super::super::{CommandSpec, LAYER_COLORS, Result, Value, bad, cmd, has_doc, json};
use super::{distinct_pages, page_indices};

const ID: &str = "layout.pages.colorLabel";

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "layout.pages.colorLabel",
        "Color Label",
        ["Layout", "Pages"],
        None,
        "{pages?: [0-based page indices] | parent?: id|\"A-Parent\"|\"A\" (one of the two), color: \"none\" | \"parent\" (pages only: the label of the page's parent) | Light Blue|Red|Green|Blue|Yellow|Magenta|Cyan|Gray|Black|Orange|Dark Green|Teal|Tan|Brown|Violet|Gold} → {labelled} — the colour label the Pages panel shows under a page; a parent's label shows on every page based on it that has none of its own",
        has_doc,
        |s, p| {
            let label = label_param(p)?;
            let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
            match (given("pages"), given("parent")) {
                (true, true) => return Err(bad(ID, "give pages or parent, not both")),
                (false, false) => return Err(bad(ID, "give pages or parent")),
                _ => {}
            }
            let doc = &s.doc()?.doc;
            if given("parent") {
                let id = parent_ref(ID, doc, p.get("parent"))?.flatten().ok_or_else(|| bad(ID, "`parent` names a parent"))?;
                let Some(label) = label else { return Err(bad(ID, "a parent page has no parent colour")) };
                return s.edit(|d, _| {
                    let at = d.parent_index(id).ok_or_else(|| bad(ID, "no such parent"))?;
                    if let Some(info) = d.parents.get_mut(at).and_then(|sp| Arc::make_mut(sp).parent.as_mut()) {
                        info.color_label = Some(label).filter(|l| *l != PageLabel::None);
                    }
                    Ok(json!({"labelled": 1}))
                });
            }
            let pages = page_indices(ID, doc.page_count(), p)?;
            if pages.is_empty() {
                return Err(bad(ID, "pages names no page"));
            }
            s.edit(|d, _| {
                for abs in &pages {
                    let Some((si, pi)) = d.page_loc(*abs) else { continue };
                    if let Some(pg) = d.spreads.get_mut(si).and_then(|sp| Arc::make_mut(sp).pages.get_mut(pi)) {
                        pg.color_label.clone_from(&label);
                    }
                }
                Ok(json!({"labelled": distinct_pages(&pages)}))
            })
        }
    )]
}

/// The label `color` asks for; `None` is the parent's.
fn label_param(p: &Value) -> Result<Option<PageLabel>> {
    let c = p.get("color").and_then(Value::as_str).ok_or_else(|| bad(ID, "`color` is a colour name, \"none\" or \"parent\""))?;
    if c.eq_ignore_ascii_case("parent") {
        return Ok(None);
    }
    PageLabel::named(c).map(Some).ok_or_else(|| {
        let shown: String = c.chars().take(40).collect();
        let names: Vec<&str> = LAYER_COLORS.iter().map(|(n, _)| *n).collect();
        bad(ID, format!("unknown colour \"{shown}\"; use one of: {}, none, parent", names.join(", ")))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    /// Each page's shown label and where it comes from, as `document.inspect` reports them.
    fn shown(s: &mut Session) -> Vec<(Value, Value)> {
        let r = s.execute("document.inspect", &json!({})).unwrap();
        let pages = r["spreads"].as_array().unwrap().iter().flat_map(|sp| sp["pages"].as_array().unwrap());
        pages.map(|p| (p["colorLabel"].clone(), p["colorLabelFrom"].clone())).collect()
    }

    #[test]
    fn a_label_is_one_undo_step_and_undo_restores_an_explicit_none() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let parent = s.doc().unwrap().doc.page(0).unwrap().parent.unwrap().0;
        s.execute("layout.pages.colorLabel", &json!({"parent": parent, "color": "Green"})).unwrap();
        s.execute("layout.pages.colorLabel", &json!({"pages": [1], "color": "none"})).unwrap();
        s.execute("layout.pages.colorLabel", &json!({"pages": [2, 3], "color": "red"})).unwrap();
        let before = shown(&mut s);
        let (own, inherited) = (json!("own"), json!("parent"));
        let label = |c: &str, from: &Value| (json!(c), from.clone());
        assert_eq!(before, [label("Green", &inherited), label("none", &own), label("Red", &own), label("Red", &own)]);
        s.execute("layout.pages.colorLabel", &json!({"pages": [1, 2, 3], "color": "parent"})).unwrap();
        assert!(shown(&mut s).iter().all(|l| *l == label("Green", &inherited)));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(shown(&mut s), before);
    }

    /// Every command that copies pages: the copies show the label of the page they copy, whether it is their own, none, or
    /// their parent's.
    #[test]
    fn copied_pages_keep_their_labels() {
        let source = || {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 3})).unwrap();
            let parent = s.doc().unwrap().doc.page(0).unwrap().parent.unwrap().0;
            s.execute("layout.pages.colorLabel", &json!({"parent": parent, "color": "Green"})).unwrap();
            s.execute("layout.pages.colorLabel", &json!({"pages": [1], "color": "none"})).unwrap();
            s.execute("layout.pages.colorLabel", &json!({"pages": [2], "color": "Red"})).unwrap();
            s
        };
        let want = shown(&mut source());
        assert!(want[0] != want[1] && want[1] != want[2] && want[0] != want[2]);

        for (command, params) in [
            ("layout.pages.duplicateSpread", json!({"spreads": [0, 1], "atEnd": true})),
            ("layout.createAlternate", json!({"name": "Tablet", "width": 500, "height": 700})),
            ("data.merge", json!({"csv": "Name\nAda\nGrace\n"})),
        ] {
            let mut s = source();
            s.execute(command, &params).unwrap();
            let got = shown(&mut s);
            assert_eq!(got.len(), 6, "{command}");
            assert_eq!(got[3..], want, "{command}");
        }

        // Into a second document, copied from there and moved from here.
        for (command, active, document) in [("layout.pages.copyFromDocument", 1, 0), ("layout.pages.moveToDocument", 0, 1)] {
            let mut s = source();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            s.set_active(active);
            s.execute(command, &json!({"document": document, "pages": [1, 2]})).unwrap();
            s.set_active(1);
            assert_eq!(shown(&mut s)[1..], want[1..], "{command}");
        }
    }

    #[test]
    fn a_refused_label_changes_neither_the_document_nor_the_undo_stack() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let parent = s.doc().unwrap().doc.parents[0].id.0;
        let state = |s: &Session| (s.doc().unwrap().revision, s.doc().unwrap().history.undo.len());
        let before = state(&s);
        for (params, why) in [
            (json!({"parent": parent, "color": "parent"}), "no parent colour"),
            (json!({"pages": [0], "color": "Mauve"}), "Light Blue"),
            (json!({"pages": [0], "parent": parent, "color": "Red"}), "not both"),
            (json!({"pages": [0, 7], "color": "Red"}), "no page 7"),
            (json!({"pages": [], "color": "Red"}), "no page"),
            (json!({"color": "Red"}), "give pages or parent"),
            (json!({"pages": [0]}), "color"),
        ] {
            let e = s.execute("layout.pages.colorLabel", &params).unwrap_err().to_string();
            assert!(e.contains(why), "{params}: {e}");
            assert_eq!(state(&s), before, "{params}");
        }
    }
}
