#[cfg(not(target_arch = "wasm32"))]
use super::EngineError;
use super::bytes::{base64_encode, from_bytes, to_bytes};
use super::place::read_source;
use super::{ItemId, Rect, Result, Selection, Session, Value, bad, json, str_param};
use designcraft_doc::{AdoptedStyles, Document};

/// The selection as `.designcraft` snippet bytes.
pub(crate) fn snippet_bytes(s: &mut Session) -> Result<Vec<u8>> {
    to_bytes(&snippet_doc(s)?)
}

/// The selection as a snippet's document. A snippet can be placed from anywhere, so its button actions name files by
/// their absolute paths.
fn snippet_doc(s: &Session) -> Result<designcraft_doc::Document> {
    let d = crate::cmd::edit::clip_doc(s)?;
    let folder = s.doc()?.path.as_deref().and_then(|p| std::path::absolute(p).ok()).and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    Ok(folder.and_then(|dir| crate::cmd::buttons::rebase_files(&d, &dir, None)).unwrap_or(d))
}

pub(super) fn snippet_export(s: &mut Session, p: &Value) -> Result<Value> {
    let d = snippet_doc(s)?;
    let bytes = to_bytes(&d)?;
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "items": d.spreads.first().map(|s| s.items.len()).unwrap_or(0)}))
        }
        None => Ok(json!({"base64": base64_encode(&bytes), "bytes": bytes.len()})),
    }
}

pub(crate) fn snippet_place(s: &mut Session, p: &Value) -> Result<Value> {
    let src = from_bytes(&read_source(p)?.bytes)?;
    let ids: Vec<ItemId> = src.spreads.first().map(|sp| sp.items.iter().map(|i| i.id).collect()).unwrap_or_default();
    if ids.is_empty() {
        return Err(bad("snippet.place", "the snippet is empty"));
    }
    let sr = crate::cmd::spread_param(p, "snippet.place")?;
    let bounds = ids.iter().filter_map(|i| src.item(*i).map(|it| it.bounds())).reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO);
    let off = match (p.get("x").and_then(Value::as_f64), p.get("y").and_then(Value::as_f64)) {
        (Some(x), Some(y)) => designcraft_geom::Vec2::new(x - bounds.x0, y - bounds.y0),
        _ => designcraft_geom::Vec2::ZERO,
    };
    // A snippet is no saved document: its button actions keep only targets inside it, and name other files as this
    // document stores them.
    let source = crate::cmd::object::CopySource::other(&src, None, s.doc()?.path.as_deref());
    s.edit(|d, sel| {
        let entries: Vec<_> = ids.iter().map(|&id| (id, sr, off)).collect();
        let mut op = crate::cmd::object::CopiedFieldNames::from_source(source);
        let had = Held::of(d);
        let from = crate::cmd::object::CopyFrom::OtherDocument;
        let copied = crate::cmd::object::duplicate_from_other_across(d, &src, &entries, &mut op, from)?;
        let new = copied.items;
        add_missing_styles_and_swatches(d, &src, had, copied.swatches, &mut op.dropped_shortcuts);
        *sel = Selection::items(new.clone());
        Ok(crate::cmd::object::with_dropped_actions(json!({"ids": new.iter().map(|i| i.0).collect::<Vec<_>>()}), &op))
    })
}

/// Bring from `src` the paragraph styles, character styles and swatches `d` still lacks. Called
/// after the placed objects are copied, which adopts what they use (following renamed swatches and
/// dropping taken shortcuts); the styles added here follow the same rules. `renamed` is what that
/// copy brought under new names (the source's hidden swatch → its name here), so a style added
/// here follows the swatch the copied objects use rather than getting another copy of it. `had` is
/// how many swatches and styles `d` held before that copy: the ones after it are put in `src`'s order.
/// `dropped` gains a sentence for each shortcut that was not kept.
pub(super) fn add_missing_styles_and_swatches(
    d: &mut Document,
    src: &Document,
    had: Held,
    mut renamed: std::collections::BTreeMap<String, String>,
    dropped: &mut Vec<String>,
) {
    let missing_p: Vec<_> = src.styles.paragraph.iter().filter(|ps| d.styles.para(&ps.name).is_none()).cloned().collect();
    let missing_c: Vec<_> = src.styles.character.iter().filter(|cs| d.styles.char_style(&cs.name).is_none()).cloned().collect();
    if !missing_p.is_empty() || !missing_c.is_empty() {
        let mut adopted = AdoptedStyles {
            paragraph: missing_p.iter().map(|ps| ps.name.clone()).collect(),
            character: missing_c.iter().map(|cs| cs.name.clone()).collect(),
            swatches: std::mem::take(&mut renamed),
        };
        let before = d.styles.clone();
        let st = d.styles_mut();
        st.paragraph.extend(missing_p);
        st.character.extend(missing_c);
        d.adopt_swatches_of_styles_since(src, &before, &mut adopted);
        dropped.extend(crate::cmd::style::drop_adopted_taken_shortcuts(d, &adopted));
        renamed = adopted.swatches;
    }
    // After the styles: the remaining tints and gradients follow the renamed swatches they are built from.
    d.adopt_missing_swatches(src, &mut renamed);
    // The swatches came in three groups (the objects', the styles', the rest); the Swatches panel lists the new ones in
    // the source's order, a renamed one where its source swatch stands.
    let swatches = had.swatches.min(d.swatches.len());
    let mut arrived = d.swatches.split_off(swatches);
    let there = |name: &String| {
        let source = renamed.iter().find(|(_, here)| *here == name).map_or(name, |(there, _)| there);
        src.swatches.iter().position(|w| &w.name == source).unwrap_or(usize::MAX)
    };
    arrived.sort_by_cached_key(|w| there(&w.name));
    d.swatches.extend(arrived);
    // The styles likewise: the copy brought those the objects use, base styles after the styles built on them, and
    // the rest came after those.
    let (paragraph, character) = (had.paragraph.min(d.styles.paragraph.len()), had.character.min(d.styles.character.len()));
    if d.styles.paragraph.len() - paragraph > 1 || d.styles.character.len() - character > 1 {
        let st = d.styles_mut();
        let mut arrived = st.paragraph.split_off(paragraph);
        arrived.sort_by_cached_key(|s| src.styles.paragraph.iter().position(|p| p.name == s.name).unwrap_or(usize::MAX));
        st.paragraph.extend(arrived);
        let mut arrived = st.character.split_off(character);
        arrived.sort_by_cached_key(|s| src.styles.character.iter().position(|c| c.name == s.name).unwrap_or(usize::MAX));
        st.character.extend(arrived);
    }
}

/// How many swatches, paragraph styles and character styles a document holds, taken before objects are copied into it.
#[derive(Clone, Copy)]
pub(super) struct Held {
    swatches: usize,
    paragraph: usize,
    character: usize,
}

impl Held {
    pub(super) fn of(d: &Document) -> Self {
        Self { swatches: d.swatches.len(), paragraph: d.styles.paragraph.len(), character: d.styles.character.len() }
    }
}

#[cfg(test)]
mod tests {
    use designcraft_doc::Document;
    use designcraft_doc::color::{Color, ColorType, Swatch, SwatchValue};
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap()
    }

    /// A new document whose unnamed colour `Unnamed` is `rgb`.
    fn document(rgb: [f32; 3]) -> Session {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        let [r, g, b] = rgb;
        s.edit(|d, _| {
            let value = SwatchValue::Color { color: Color::rgb(r, g, b), color_type: ColorType::Process };
            d.swatches.push(Swatch { name: "Unnamed".into(), value, locked: false, named: false, hidden: true });
            Ok(())
        })
        .unwrap();
        s
    }

    fn style(s: &mut Session, name: &str, shortcut: &str, fill: &str) {
        run(s, "style.paragraph.create", json!({"name": name, "shortcut": shortcut, "chars": {"fill": fill}}));
    }

    #[test]
    fn placed_styles_keep_their_colour_and_take_no_shortcut_in_use() {
        let mut source = document([1.0, 0.0, 0.0]);
        source
            .edit(|d, _| {
                let value = SwatchValue::Tint { base: "Unnamed".into(), tint: 0.5 };
                d.swatches.push(Swatch { name: "Half".into(), value, locked: false, named: true, hidden: false });
                // A tint no style or object uses.
                let value = SwatchValue::Tint { base: "Unnamed".into(), tint: 0.25 };
                d.swatches.push(Swatch { name: "Loose".into(), value, locked: false, named: true, hidden: false });
                // A colour listed first that nothing uses.
                let value = SwatchValue::Color { color: Color::rgb(0.0, 1.0, 0.0), color_type: ColorType::Process };
                d.swatches.insert(0, Swatch { name: "Early".into(), value, locked: false, named: true, hidden: false });
                Ok(())
            })
            .unwrap();
        // Two styles the text uses and, between and after them, two it does not.
        style(&mut source, "Body", "", "Unnamed");
        style(&mut source, "Used", "Cmd+Alt+4", "Unnamed");
        style(&mut source, "Spare", "Cmd+Alt+5", "Unnamed");
        style(&mut source, "Tinted", "Cmd+Alt+6", "Half");
        let made = run(&mut source, "frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "A\nB"}));
        run(&mut source, "text.select", json!({"story": made["story"], "anchor": 0, "focus": 1}));
        run(&mut source, "style.paragraph.apply", json!({"name": "Used"}));
        run(&mut source, "text.select", json!({"story": made["story"], "anchor": 2, "focus": 3}));
        run(&mut source, "style.paragraph.apply", json!({"name": "Body"}));
        run(&mut source, "selection.set", json!({"ids": [made["id"]]}));
        let snippet = run(&mut source, "snippet.export", json!({}))["base64"].clone();
        let whole = crate::cmd::base64_encode(&designcraft_format::save(&source.doc().unwrap().doc).unwrap());

        for (id, p) in [("snippet.place", json!({"base64": snippet})), ("file.place", json!({"base64": whole, "name": "A.designcraft"}))] {
            let mut s = document([0.0, 0.0, 1.0]);
            style(&mut s, "First", "Cmd+Alt+4", "Unnamed");
            style(&mut s, "Second", "Cmd+Alt+5", "Unnamed");
            style(&mut s, "Third", "Cmd+Alt+6", "Unnamed");
            run(&mut s, id, p);
            let d = &s.doc().unwrap().doc;
            // The used and the unused style share one copy of the source's colour.
            let fill = |name: &str| d.styles.para(name).and_then(|p| p.chars.fill.clone());
            assert_eq!(fill("Used"), fill("Spare"), "{id}");
            assert_ne!(fill("Used"), Some("Unnamed".to_string()), "{id}");
            assert_eq!(d.resolve_color("Loose", 1.0), source.doc().unwrap().doc.resolve_color("Loose", 1.0), "{id}");
            // The new swatches follow the source's order, the renamed one where its source swatch stands.
            let used = fill("Used").unwrap();
            let order: Vec<&str> =
                d.swatches.iter().map(|w| w.name.as_str()).filter(|n| ["Early", used.as_str(), "Half", "Loose"].contains(n)).collect();
            assert_eq!(order, ["Early", used.as_str(), "Half", "Loose"], "{id}");
            // The styles follow the source's order, the used ones among the others.
            let styles: Vec<&str> =
                d.styles.paragraph.iter().map(|p| p.name.as_str()).filter(|n| ["Body", "Used", "Spare", "Tinted"].contains(n)).collect();
            assert_eq!(styles, ["Body", "Used", "Spare", "Tinted"], "{id}");
            for (name, mine) in [("Used", "First"), ("Spare", "Second"), ("Tinted", "Third")] {
                let arrived = d.styles.para(name).unwrap();
                assert_eq!(arrived.shortcut, "", "{id} {name}");
                assert_ne!(d.styles.para(mine).unwrap().shortcut, "", "{id} {mine}");
                let colour = |d: &Document, name: &str| d.resolve_color(d.styles.para(name)?.chars.fill.as_deref()?, 1.0);
                let there = colour(&source.doc().unwrap().doc, name);
                assert!(there.is_some(), "{id} {name}");
                assert_eq!(colour(d, name), there, "{id} {name}");
            }
        }
    }
}
