//! Tables copied into a document, in pasted text or in the stories of pasted objects: the table
//! and cell styles they need come along, and their cells move to the styles they land on.

use std::collections::BTreeSet;
use std::sync::Arc;

use designcraft_doc::{AdoptedStyles, CopiedTables, Document, Item, Story, StoryId, Styles};

/// One copy from `src` into another place. [`Self::begin`] brings the table and cell styles;
/// [`Self::settle`] goes after the copy's text styles and swatches came.
pub(crate) struct TableLanding<'a> {
    src: &'a Document,
    /// The document's styles before the copy, when table or cell styles came along.
    before: Option<Arc<Styles>>,
    /// A sentence for each shortcut of a style that came along with the tables that was not kept.
    pub(crate) dropped: Vec<String>,
}

/// The tables a copy from `src` brings: those of its text `slice`, and of the stories its `items`
/// and the items anchored in either show.
#[derive(Default)]
pub(crate) struct Copied<'a> {
    pub(crate) slice: Option<&'a Story>,
    pub(crate) items: Vec<&'a Item>,
}

impl<'a> TableLanding<'a> {
    /// Brings from `src` the table and cell styles the copied tables use that `d` has none of
    /// that name for, with the styles, stroke styles and lists those name. Swatches wait for
    /// [`Self::settle`] so hidden base swatches rename and tints or gradients rebase onto them.
    /// Tables already in `d` keep their values, also where they named a style that comes
    /// ([`crate::cmd::load_styles::adopt_used_styles_only`]).
    pub(crate) fn begin(d: &mut Document, src: &'a Document, copied: &Copied) -> Self {
        let mut landing = Self { src, before: None, dropped: Vec::new() };
        if Arc::ptr_eq(&d.styles, &src.styles) {
            return landing;
        }
        let mut names = Names::default();
        if let Some(st) = copied.slice {
            names.text_of(src, st);
        }
        for it in &copied.items {
            it.walk(&mut |i| {
                if let Some(st) = i.text_frame().and_then(|tf| src.story(tf.story)) {
                    names.text_of(src, st);
                }
            });
        }
        let (cell, table): (Vec<String>, Vec<String>) = (names.cell.into_iter().collect(), names.table.into_iter().collect());
        if !cell.is_empty() || !table.is_empty() {
            let before = Arc::clone(&d.styles);
            // The one refusal is a style based on itself in `src`: the tables and cells then keep
            // their looks without the definitions.
            landing.dropped = crate::cmd::load_styles::adopt_used_styles_only(d, src, &cell, &table, "edit.paste").unwrap_or_default();
            landing.before = Some(before).filter(|before| !Arc::ptr_eq(before, &d.styles));
        }
        landing
    }

    /// Moves the copied tables, in `slice` (its own tables as `top` says) and in the stories
    /// `stories` of `d` made for the copy, to the styles here. `adopted` is what the copy's text
    /// and objects brought; the hidden swatches that came under new names for the styles that came
    /// along are added to it. Returns `src`'s styles with their swatches named as here, for a caller
    /// that settles copied cells itself.
    pub(crate) fn settle(
        self,
        d: &mut Document,
        adopted: &mut AdoptedStyles,
        slice: Option<(&mut Story, CopiedTables)>,
        stories: impl IntoIterator<Item = StoryId>,
    ) -> Arc<Styles> {
        // The styles that came along name the copied hidden swatches under the names those took
        // here, those the cells override included.
        if let Some(before) = &self.before {
            d.adopt_swatches_of_styles_since(self.src, before, adopted);
        }
        let from = adopted.source_styles(&self.src.styles);
        let here = Arc::clone(&d.styles);
        if let Some((st, top)) = slice {
            here.land_copied_tables(st, &from, top);
        }
        if !Arc::ptr_eq(&here, &from) {
            for sid in stories {
                // The document holds the only reference to a story just copied.
                if let Some(st) = d.story_mut(sid) {
                    here.land_copied_tables(st, &from, CopiedTables::Whole);
                }
            }
        }
        from
    }
}

/// The table styles copied tables name and the cell styles their cells do not get from those:
/// direct ones, and the names unlinked cells keep.
#[derive(Default)]
struct Names {
    table: BTreeSet<String>,
    cell: BTreeSet<String>,
}

impl Names {
    /// Those of `st` and of the stories its anchored text frames show in `src`.
    fn text_of(&mut self, src: &Document, st: &Story) {
        self.story(st, 0);
        for st in src.anchored_stories(st).values() {
            self.story(st, 0);
        }
    }

    fn story(&mut self, st: &Story, depth: usize) {
        // Tables nest at most 8 deep; the bound only stops a malformed story.
        if depth > 16 {
            return;
        }
        for t in st.tables.values() {
            if !t.style.is_empty() && !self.table.contains(&t.style) {
                self.table.insert(t.style.clone());
            }
            for c in &t.cells {
                let name = if c.unlinked { Some(c.style.as_str()).filter(|n| !n.is_empty()) } else { c.direct_style() };
                if let Some(name) = name.filter(|n| !self.cell.contains(*n)) {
                    self.cell.insert(name.to_string());
                }
                self.story(&c.text, depth + 1);
            }
        }
        for note in st.notes.iter().chain(&st.endnotes) {
            self.story(&note.text, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use designcraft_color::{Color, ColorType, Gradient, GradientKind, GradientStop, Swatch, SwatchValue};
    use designcraft_doc::ItemId;
    use serde_json::{Value, json};

    use crate::Session;

    const CLASH: &str = "Unnamed";

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap()
    }

    fn hidden_swatch(name: &str, rgb: [f32; 3]) -> Swatch {
        let [r, g, b] = rgb;
        Swatch {
            name: name.into(),
            value: SwatchValue::Color { color: Color::rgb(r, g, b), color_type: ColorType::Process },
            locked: false,
            named: false,
            hidden: true,
        }
    }

    fn tint_swatch(name: &str, base: &str, tint: f32) -> Swatch {
        Swatch { name: name.into(), value: SwatchValue::Tint { base: base.into(), tint }, locked: false, named: true, hidden: false }
    }

    fn gradient_swatch(name: &str, stop_swatch: &str, stop_rgb: [f32; 3]) -> Swatch {
        let [r, g, b] = stop_rgb;
        let mut first = GradientStop::new(0.0, Color::rgb(r, g, b));
        first.swatch = Some(stop_swatch.into());
        let gradient = Gradient { kind: GradientKind::Linear, stops: vec![first, GradientStop::new(1.0, Color::WHITE)] };
        Swatch { name: name.into(), value: SwatchValue::Gradient { gradient }, locked: false, named: true, hidden: false }
    }

    fn doc_with_hidden(rgb: [f32; 3]) -> Session {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        s.edit(|d, _| {
            d.swatches.push(hidden_swatch(CLASH, rgb));
            Ok(())
        })
        .unwrap();
        s
    }

    /// Build a source document with a red hidden swatch `Unnamed`, a tint `Half(base=Unnamed)`,
    /// a gradient `Grad(stop=Unnamed)`, a cell style `TintCell` (whose paragraph style also uses
    /// `Half`), a table style `GradTable` (header `TintCell`, alternating row fill `Grad`), a
    /// text frame holding a table styled with `GradTable`, and optionally a second rectangle
    /// directly filled with `Unnamed`.
    fn source_with_styled_table(with_direct_rect: bool) -> (Session, u64, u64, Option<u64>) {
        let red = [1.0, 0.0, 0.0];
        let mut src = doc_with_hidden(red);
        src.edit(|d, _| {
            d.swatches.push(tint_swatch("Half", CLASH, 0.5));
            d.swatches.push(gradient_swatch("Grad", CLASH, red));
            Ok(())
        })
        .unwrap();
        run(&mut src, "style.paragraph.create", json!({"name": "CellPara", "chars": {"fill": "Half"}}));
        run(&mut src, "style.cell.create", json!({"name": "TintCell", "fill": "Half", "paragraphStyle": "CellPara"}));
        run(
            &mut src,
            "style.table.create",
            json!({
                "name": "GradTable",
                "header": "TintCell",
                "altRows": {"first": 1, "firstColor": "Grad", "next": 1, "nextColor": "[Paper]"}
            }),
        );
        let frame = run(&mut src, "frame.create", json!({"rect": [72, 72, 320, 260], "content": "text"}));
        let frame_id = frame["id"].as_u64().unwrap();
        let story_id = frame["story"].as_u64().unwrap();
        run(&mut src, "text.select", json!({"story": story_id, "anchor": 0, "focus": 0}));
        run(&mut src, "table.insert", json!({"rows": 2, "cols": 2, "headerRows": 1, "tableStyle": "GradTable"}));
        let rect_id = if with_direct_rect {
            let r = run(&mut src, "frame.create", json!({"rect": [360, 72, 440, 152]}))["id"].as_u64().unwrap();
            run(&mut src, "object.fill", json!({"ids": [r], "swatch": CLASH}));
            Some(r)
        } else {
            None
        };
        (src, frame_id, story_id, rect_id)
    }

    fn assert_table_swatches_rebased(s: &Session, expected_half: Color, expected_red: Color, expected_base: Option<&str>, label: &str) {
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert_eq!(d.resolve_color(CLASH, 1.0), Some(Color::rgb(0.0, 0.0, 1.0)), "{label}: destination Unnamed stays blue");
        let SwatchValue::Tint { base, .. } = &d.swatch("Half").expect(label).value else {
            panic!("{label}: Half must be a tint");
        };
        assert_ne!(base, CLASH, "{label}: Half base must follow renamed hidden swatch");
        if let Some(shared) = expected_base {
            assert_eq!(base, shared, "{label}: Half must share the renamed base swatch");
        }
        assert_eq!(d.resolve_color("Half", 1.0), Some(expected_half), "{label}: Half resolves to source tint");
        let SwatchValue::Gradient { gradient } = &d.swatch("Grad").expect(label).value else {
            panic!("{label}: Grad must be a gradient");
        };
        assert_eq!(gradient.stops[0].swatch.as_deref(), Some(base.as_str()), "{label}: Grad stop follows renamed base");
        assert_eq!(gradient.stops[0].color, expected_red, "{label}: Grad stop color refreshed to source red");
        assert_eq!(d.resolve_color("Grad", 1.0), Some(expected_red), "{label}: Grad resolves to source red");
    }

    /// Issue #5112: tints and gradients brought in with copied or placed table/cell styles follow
    /// the renamed hidden base swatch across paste (objects and text), snippet.place and file.place.
    #[test]
    fn table_style_tint_and_gradient_follow_renamed_hidden_base_across_paste_and_place() {
        let (mut src, frame_id, _, rect_id) = source_with_styled_table(true);
        let rect_id = rect_id.unwrap();
        let expected_red = Color::rgb(1.0, 0.0, 0.0);
        let expected_half = src.doc().unwrap().doc.resolve_color("Half", 1.0).unwrap();

        // Export snippet and whole file before mutating session clipboard/document.
        run(&mut src, "selection.set", json!({"ids": [frame_id, rect_id]}));
        let snippet = run(&mut src, "snippet.export", json!({}))["base64"].clone();
        let whole = crate::cmd::base64_encode(&designcraft_format::save(&src.doc().unwrap().doc).unwrap());

        // 1. Page-object edit.paste
        run(&mut src, "selection.set", json!({"ids": [frame_id, rect_id]}));
        run(&mut src, "edit.copy", json!({}));
        run(&mut src, "file.new", json!({}));
        src.edit(|d, _| {
            d.swatches.push(hidden_swatch(CLASH, [0.0, 0.0, 1.0]));
            Ok(())
        })
        .unwrap();
        let pasted_ids = run(&mut src, "edit.paste", json!({}))["ids"].clone();
        let shared_base = {
            let d = &src.doc().unwrap().doc;
            pasted_ids
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| d.item(ItemId(v.as_u64().unwrap())))
                .find(|it| it.text_frame().is_none())
                .map(|it| it.fill.swatch.clone())
                .unwrap()
        };
        assert_ne!(shared_base, CLASH, "edit.paste object: rect fill renamed");
        assert_table_swatches_rebased(&src, expected_half, expected_red, Some(&shared_base), "edit.paste object");

        // 2. Text-slice edit.paste (table copied as formatted text)
        let (mut text_src, _, text_story, _) = source_with_styled_table(false);
        let len = text_src.doc().unwrap().doc.story(designcraft_doc::StoryId(text_story)).unwrap().len();
        run(&mut text_src, "text.select", json!({"story": text_story, "anchor": 0, "focus": len}));
        run(&mut text_src, "edit.copy", json!({}));
        run(&mut text_src, "file.new", json!({}));
        text_src
            .edit(|d, _| {
                d.swatches.push(hidden_swatch(CLASH, [0.0, 0.0, 1.0]));
                Ok(())
            })
            .unwrap();
        let target = run(&mut text_src, "frame.create", json!({"rect": [72, 72, 320, 260], "content": "text"}));
        run(&mut text_src, "text.select", json!({"story": target["story"], "anchor": 0, "focus": 0}));
        run(&mut text_src, "edit.paste", json!({}));
        assert_table_swatches_rebased(&text_src, expected_half, expected_red, None, "edit.paste text");

        // 2b. Anchored-object edit.paste (frame containing table pasted into text)
        let (mut anchor_src, anchor_frame, _, anchor_rect) = source_with_styled_table(true);
        run(&mut anchor_src, "selection.set", json!({"ids": [anchor_frame, anchor_rect.unwrap()]}));
        run(&mut anchor_src, "edit.copy", json!({}));
        run(&mut anchor_src, "file.new", json!({}));
        anchor_src
            .edit(|d, _| {
                d.swatches.push(hidden_swatch(CLASH, [0.0, 0.0, 1.0]));
                Ok(())
            })
            .unwrap();
        let host = run(&mut anchor_src, "frame.create", json!({"rect": [72, 72, 480, 320], "content": "text"}));
        run(&mut anchor_src, "text.select", json!({"story": host["story"], "anchor": 0, "focus": 0}));
        run(&mut anchor_src, "edit.paste", json!({}));
        assert_table_swatches_rebased(&anchor_src, expected_half, expected_red, None, "edit.paste anchored");

        // 3 & 4. snippet.place and file.place
        for (id, params) in [("snippet.place", json!({"base64": snippet})), ("file.place", json!({"base64": whole, "name": "table.designcraft"}))] {
            let mut dst = doc_with_hidden([0.0, 0.0, 1.0]);
            run(&mut dst, id, params);
            let shared_base = {
                let d = &dst.doc().unwrap().doc;
                let mut found = None;
                for it in &d.spreads[0].items {
                    it.walk(&mut |i| {
                        if i.text_frame().is_none() && i.children().is_empty() && !i.fill.swatch.is_empty() && i.fill.swatch != "[None]" {
                            found = Some(i.fill.swatch.clone());
                        }
                    });
                }
                found.unwrap()
            };
            assert_ne!(shared_base, CLASH, "{id}: rect fill renamed");
            assert_table_swatches_rebased(&dst, expected_half, expected_red, Some(&shared_base), id);
            let d = &dst.doc().unwrap().doc;
            let order: Vec<&str> =
                d.swatches.iter().map(|w| w.name.as_str()).filter(|n| [shared_base.as_str(), "Half", "Grad"].contains(n)).collect();
            assert_eq!(order, [shared_base.as_str(), "Half", "Grad"], "{id}: swatch order preserved");
        }
    }

    /// Issue #5112: even when no pasted object or text directly references the hidden base swatch,
    /// a tint or gradient brought in solely through a table/cell style still renames the clashing
    /// hidden base and rebases onto it.
    #[test]
    fn table_style_tint_alone_renames_clashing_hidden_base() {
        let (mut src, frame_id, _, _) = source_with_styled_table(false);
        let expected_red = Color::rgb(1.0, 0.0, 0.0);
        let expected_half = src.doc().unwrap().doc.resolve_color("Half", 1.0).unwrap();

        run(&mut src, "selection.set", json!({"ids": [frame_id]}));
        let snippet = run(&mut src, "snippet.export", json!({}))["base64"].clone();

        // Paste frame alone
        run(&mut src, "edit.copy", json!({}));
        run(&mut src, "file.new", json!({}));
        src.edit(|d, _| {
            d.swatches.push(hidden_swatch(CLASH, [0.0, 0.0, 1.0]));
            Ok(())
        })
        .unwrap();
        run(&mut src, "edit.paste", json!({}));
        assert_table_swatches_rebased(&src, expected_half, expected_red, None, "edit.paste table alone");

        // Place snippet alone
        let mut dst = doc_with_hidden([0.0, 0.0, 1.0]);
        run(&mut dst, "snippet.place", json!({"base64": snippet}));
        assert_table_swatches_rebased(&dst, expected_half, expected_red, None, "snippet.place table alone");
    }

    /// Issue #5112: a tint or gradient the destination document already owned keeps its own base
    /// and colour when a table referencing that swatch name is copied or placed.
    #[test]
    fn table_style_copy_leaves_destination_owned_tint_and_gradient_unchanged() {
        let (mut src, frame_id, _, rect_id) = source_with_styled_table(true);
        let rect_id = rect_id.unwrap();
        run(&mut src, "selection.set", json!({"ids": [frame_id, rect_id]}));
        let snippet = run(&mut src, "snippet.export", json!({}))["base64"].clone();

        let blue = [0.0, 0.0, 1.0];
        let mut dst = doc_with_hidden(blue);
        dst.edit(|d, _| {
            d.swatches.push(tint_swatch("Half", CLASH, 0.5));
            d.swatches.push(gradient_swatch("Grad", CLASH, blue));
            Ok(())
        })
        .unwrap();
        let owned_half = dst.doc().unwrap().doc.resolve_color("Half", 1.0).unwrap();

        run(&mut dst, "snippet.place", json!({"base64": snippet}));
        let d = &dst.doc().unwrap().doc;
        d.check().unwrap();
        let SwatchValue::Tint { base, .. } = &d.swatch("Half").unwrap().value else { panic!() };
        assert_eq!(base, CLASH, "destination-owned Half must keep its own base");
        assert_eq!(d.resolve_color("Half", 1.0), Some(owned_half), "destination-owned Half keeps its blue tint");
        let SwatchValue::Gradient { gradient } = &d.swatch("Grad").unwrap().value else { panic!() };
        assert_eq!(gradient.stops[0].swatch.as_deref(), Some(CLASH), "destination-owned Grad keeps its own stop swatch");
        assert_eq!(gradient.stops[0].color, Color::rgb(0.0, 0.0, 1.0), "destination-owned Grad keeps its blue stop color");
    }
}
