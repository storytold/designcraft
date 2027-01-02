//! Original synthetic artwork; no external fixtures or fonts are required.
//! These tests read exported PDFs back to pixels, rather than trusting the export warning.
//! PDF encode/readback can exceed the usual integration-test budget; pages stay at 240×240.

use std::sync::Arc;

use designcraft_engine::{Session, cmd::base64_decode};
use serde_json::{Value, json};

fn artwork(parent: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 240, "height": 240})).unwrap();
    rectangle(&mut s, false, [30, 100, 150, 200]);
    if parent {
        let parent = s.doc().unwrap().doc.parents[0].id.0;
        s.execute("layout.pages.applyParent", &json!({"pages": [0], "parent": parent})).unwrap();
        rectangle(&mut s, true, [30, 30, 90, 70]);
        s.execute("object.opacity", &json!({"opacity": 0.5})).unwrap();
    }
    s
}

fn rectangle(s: &mut Session, parent: bool, rect: [u32; 4]) {
    let spread = if parent { json!({"kind": "parent", "index": 0}) } else { json!({"kind": "doc", "index": 0}) };
    s.execute("frame.create", &json!({"spread": spread, "rect": rect, "content": "unassigned"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
}

fn layer(s: &mut Session, name: &str) -> u64 {
    s.execute("layer.new", &json!({"name": name})).unwrap()["id"].as_u64().unwrap()
}

// Read premultiplied PDF pixels on white, as for the operated PDF-readback evidence.
fn exported(s: &mut Session, flatten: bool) -> Vec<[u8; 3]> {
    let before = s.doc().unwrap().clone();
    let document_before = serde_json::to_value(&before.doc).unwrap();
    let selection_before = serde_json::to_value(&before.selection).unwrap();
    let out = s.execute("file.exportPdf", &json!({"flatten": if flatten { json!("low") } else { json!(false) }})).unwrap();
    let after = s.doc().unwrap();
    assert!(Arc::ptr_eq(&before.doc, &after.doc), "export must keep the source document allocation");
    assert_eq!(document_before, serde_json::to_value(&after.doc).unwrap(), "export must preserve all source artwork and layer settings");
    assert_eq!(selection_before, serde_json::to_value(&after.selection).unwrap());
    assert_eq!(before.active_layer, after.active_layer);
    assert_eq!(before.history.undo.len(), after.history.undo.len());
    assert_eq!(before.history.redo.len(), after.history.redo.len());
    assert_eq!(before.is_dirty(), after.is_dirty());
    let bytes = base64_decode(out["base64"].as_str().unwrap());
    let image = designcraft_render::render_pdf_page(&bytes, 0, 240).expect("read back the actual exported PDF");
    image
        .data()
        .iter()
        .map(|p| {
            let white = 255 - p.a;
            [p.r.saturating_add(white), p.g.saturating_add(white), p.b.saturating_add(white)]
        })
        .collect()
}

// Separate exports are compared by appearance, not byte-for-byte: allow a few pixels of
// rasteriser or encoder drift, far fewer than any of the rectangles drawn here covers.
fn assert_same_print(a: &[[u8; 3]], b: &[[u8; 3]], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    let differing = a.iter().zip(b).filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 32)).count();
    assert!(differing <= a.len() / 200, "{what}: {differing} pixels differ");
}

fn dark(image: &[[u8; 3]], rect: [usize; 4]) -> usize {
    let [x0, y0, x1, y1] = rect;
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| image[y * 240 + x])).filter(|p| p.iter().any(|c| *c < 220)).count()
}

/// A facing document of four 240 pt pages with a different bleed and slug on each side. On every page a transparent
/// parent item and an item of the spread's own run past all edges, and differ between the pages.
fn running_off() -> Session {
    let mut s = Session::new();
    let setup = json!({"pages": 4, "facingPages": true, "width": 240, "height": 240, "bleed": [6, 12, 9, 18], "slug": [30, 24, 15, 36]});
    s.execute("file.new", &setup).unwrap();
    for (rect, opacity) in [([-60, 40, 200, 80], 0.5), ([60, -60, 100, 300], 1.0), ([300, 120, 540, 150], 0.5), ([400, -60, 430, 300], 1.0)] {
        s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        s.execute("object.opacity", &json!({"opacity": opacity})).unwrap();
    }
    for (spread, rect) in [(0, [200, 180, 300, 200]), (1, [-60, 170, 540, 190]), (1, [225, 195, 232, 300]), (2, [-60, 210, 20, 300])] {
        s.execute("frame.create", &json!({"spread": spread, "rect": rect, "content": "unassigned"})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
    }
    s
}

/// The pages of spread 1 of [`running_off`] changed by `change`.
fn with_pages(change: impl FnOnce(&mut Vec<designcraft_doc::Page>)) -> Session {
    let mut s = running_off();
    let st = s.doc_mut().unwrap();
    change(&mut Arc::make_mut(&mut Arc::make_mut(&mut st.doc).spreads[1]).pages);
    st.bump_revision();
    s
}

/// What the flattener makes a picture of prints as far as the live page does: to the end of the bleed and the slug the
/// export includes, and never over the page beside it.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_flattened_spread_reaches_as_far_as_a_live_one() {
    let facing = running_off();
    let mut single = running_off();
    single.execute("layout.documentSetup", &json!({"facingPages": false})).unwrap();
    let uneven = with_pages(|pages| (pages[0].height, pages[1].height) = (180.0, 300.0));
    let three = with_pages(|pages| {
        let mut third = pages[1].clone();
        third.id = designcraft_doc::PageId(900_001);
        third.x += third.width;
        pages.push(third);
    });
    for (what, mut s) in [("facing", facing), ("single", single), ("uneven", uneven), ("three", three)] {
        for p in [
            json!({}),
            json!({"bleed": true}),
            json!({"bleed": [20, 0, 10, 4], "marks": true}),
            json!({"bleed": true, "slug": true}),
            json!({"slug": 20}),
            json!({"bleed": true, "spreads": true}),
            json!({"bleed": true, "slug": true, "pages": "3"}),
        ] {
            let mut export = |flatten: bool| {
                let mut p = p.clone();
                p["flatten"] = if flatten { json!("low") } else { json!(false) };
                let out = s.execute("file.exportPdf", &p).unwrap();
                (base64_decode(out["base64"].as_str().unwrap()), out["warnings"].to_string())
            };
            let ((live, _), (flat, warnings)) = (export(false), export(true));
            assert!(warnings.contains("rasterised") && !warnings.contains("slug"), "{what} {p}: {warnings}");
            let pages = designcraft_render::pdf_page_count(&live).unwrap();
            assert_eq!(designcraft_render::pdf_page_count(&flat).unwrap(), pages, "{what} {p}");
            for page in 0..pages {
                for name in ["MediaBox", "TrimBox", "BleedBox"] {
                    let of = |bytes: &[u8]| designcraft_render::pdf_page_box(bytes, page, name);
                    assert_eq!(of(&flat), of(&live), "{what} {p}, page {page}: {name}");
                }
                let inked = |bytes: &[u8]| {
                    let image = designcraft_render::render_pdf_page(bytes, page, 300).unwrap();
                    let inked: Vec<bool> = image.data().iter().map(|p| 255 - p.a + p.r.min(p.g).min(p.b) < 220).collect();
                    (usize::from(image.width()), inked)
                };
                let ((width, live), (flat_width, flat)) = (inked(&live), inked(&flat));
                assert_eq!((width, live.len()), (flat_width, flat.len()), "{what} {p}, page {page}");
                // The edges of a 72 ppi picture are softer, so ink counts as the same when the other page
                // has it two pixels away. The narrowest bleed here is wider than that.
                let alone = |a: &[bool], b: &[bool]| {
                    let near = |i: usize| {
                        let (x, y) = (i % width, i / width);
                        let rows = y.saturating_sub(2)..=(y + 2).min(b.len() / width - 1);
                        rows.flat_map(|y| (x.saturating_sub(2)..=(x + 2).min(width - 1)).map(move |x| y * width + x)).any(|j| b[j])
                    };
                    (0..a.len()).filter(|&i| a[i] && !near(i)).map(|i| (i % width, i / width)).collect::<Vec<_>>()
                };
                let (lost, added) = (alone(&live, &flat), alone(&flat, &live));
                assert!(
                    lost.is_empty() && added.is_empty(),
                    "{what} {p}, page {page}: {} pixels lost from {:?}, {} added from {:?}",
                    lost.len(),
                    lost.first(),
                    added.len(),
                    added.first()
                );
            }
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn transparent_parent_artwork_survives_empty_nonprinting_and_hidden_top_layers() {
    let mut s = artwork(true);
    let baseline = exported(&mut s, true);
    assert!(dark(&baseline, [40, 110, 140, 190]) > 0, "printable page artwork must be visible");
    assert!(dark(&baseline, [40, 40, 80, 60]) > 0, "the applied transparent parent must print too");
    let notes = layer(&mut s, "Notes");
    s.execute("layer.set", &json!({"id": notes, "printable": false})).unwrap();
    assert_same_print(&exported(&mut s, true), &baseline, "an empty nonprinting top layer must not blank the PDF");
    let hidden = layer(&mut s, "Hidden printable layer");
    s.execute("layer.set", &json!({"id": hidden, "visible": false})).unwrap();
    assert_same_print(&exported(&mut s, true), &baseline, "the raster destination must also be visible");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn whole_page_flattening_does_not_bake_nonprinting_page_or_parent_notes_into_pdf() {
    let mut s = artwork(true);
    let baseline = exported(&mut s, true);
    let notes = layer(&mut s, "Notes");
    rectangle(&mut s, false, [170, 170, 220, 220]);
    rectangle(&mut s, true, [170, 30, 220, 70]);
    s.execute("layer.set", &json!({"id": notes, "printable": false})).unwrap();
    // Keep the original destination printable, so the separate blank-output defect cannot
    // hide a leak from the raster-input filter.
    layer(&mut s, "Printable output");
    let excluded = exported(&mut s, true);
    assert_same_print(&excluded, &baseline, "nonprinting Notes must not be baked into the exported image");
    assert_eq!(dark(&excluded, [180, 180, 210, 210]) + dark(&excluded, [180, 40, 210, 60]), 0, "no page or parent Notes ink");
    s.execute("layer.set", &json!({"id": notes, "printable": true})).unwrap();
    let printed = exported(&mut s, true);
    assert!(dark(&printed, [180, 180, 210, 210]) > dark(&excluded, [180, 180, 210, 210]), "the page Notes control must be detectable when printable");
    assert!(dark(&printed, [180, 40, 210, 60]) > dark(&excluded, [180, 40, 210, 60]), "the parent Notes control must be detectable when printable");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_document_without_an_exportable_layer_stays_blank_with_or_without_flattening() {
    let mut s = artwork(true);
    let original = s.doc().unwrap().doc.layers[0].id.0;
    s.execute("layer.set", &json!({"id": original, "printable": false})).unwrap();
    let hidden = layer(&mut s, "Hidden printable layer");
    s.execute("layer.set", &json!({"id": hidden, "visible": false})).unwrap();
    let ordinary = exported(&mut s, false);
    assert_eq!(dark(&ordinary, [0, 0, 240, 240]), 0, "the ordinary print pipeline excludes both layers");
    assert_eq!(dark(&exported(&mut s, true), [0, 0, 240, 240]), 0, "flattening must not make any excluded content printable");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn ordinary_printable_artwork_keeps_its_pdf_appearance_when_flattening_is_requested() {
    let mut s = artwork(false);
    let ordinary = exported(&mut s, false);
    assert!(dark(&ordinary, [40, 110, 140, 190]) > 0);
    assert_same_print(&exported(&mut s, true), &ordinary, "opaque artwork needs no flattening and must keep printing");
}

/// A picture the flattener makes holds the ink of the page and no more, as the live PDF does: a [Paper] with a color of its
/// own shows on the screen and prints none, neither as the page nor in an object or a gradient, in inks and in RGB.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_colored_paper_prints_in_no_picture() {
    for parent in [true, false] {
        for effect in [false, true] {
            let export = |cream: bool, job: &Value| {
                let mut s = Session::new();
                s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 120, "height": 120, "bleed": 9})).unwrap();
                s.execute("swatch.create", &json!({"name": "Sky", "color": "#2878dc"})).unwrap();
                for (name, other) in [("To ink", "[Black]"), ("To RGB", "Sky"), ("Blank", "[Paper]")] {
                    let stops = json!([{"swatch": other, "location": 0}, {"swatch": "[Paper]", "location": 100}]);
                    s.execute("swatch.create", &json!({"name": name, "gradient": {"stops": stops}})).unwrap();
                }
                let spread = json!({"kind": if parent { "parent" } else { "doc" }, "index": 0});
                for (rect, swatch, blend) in [
                    ([10, 10, 60, 60], "[Black]", "normal"),
                    ([30, 30, 110, 50], "[Paper]", "normal"),
                    ([20, 70, 100, 110], "C=0 M=100 Y=0 K=0", "screen"),
                    ([66, 6, 114, 14], "To ink", "normal"),
                    ([66, 18, 114, 26], "To RGB", "normal"),
                    ([104, 54, 116, 116], "Blank", "normal"),
                ] {
                    let id = s.execute("frame.create", &json!({"spread": spread, "rect": rect, "content": "unassigned"})).unwrap()["id"].clone();
                    s.execute("object.fill", &json!({"swatch": swatch})).unwrap();
                    s.execute("object.opacity", &json!({"opacity": 0.9, "blend": blend})).unwrap();
                    if effect {
                        let st = s.doc_mut().unwrap();
                        let it = Arc::make_mut(&mut st.doc).item_mut(designcraft_doc::ItemId(id.as_u64().unwrap())).unwrap();
                        it.effects.outer_glow.on = true;
                        st.bump_revision();
                    }
                }
                if cream {
                    s.execute("swatch.options", &json!({"name": "[Paper]", "color": "#ffd999"})).unwrap();
                }
                let mut job = job.clone();
                job["bleed"] = json!(true);
                let out = s.execute("file.exportPdf", &job).unwrap();
                let image = designcraft_render::render_pdf_page(&base64_decode(out["base64"].as_str().unwrap()), 0, 276).unwrap();
                image.data().iter().map(|p| [255 - p.a + p.r, 255 - p.a + p.g, 255 - p.a + p.b]).collect::<Vec<_>>()
            };
            let in_rgb = json!({"conversion": "destination", "destination": designcraft_doc::color::cms::SRGB});
            for job in [json!({"flatten": false}), json!({"flatten": "medium"}), json!({"output": in_rgb})] {
                let (white, cream) = (export(false, &job), export(true, &job));
                assert!(white == cream, "parent {parent}, effect {effect}, {job}");
                // At 2 pixels a point, with 9 pt of bleed: paper, and the object that blends with nothing but it.
                let at = |x: usize, y: usize| white[(y + 9) * 2 * 276 + (x + 9) * 2];
                assert_eq!(at(3, 64), [255; 3], "no ink");
                let [r, g, b] = at(60, 100);
                assert!(r > 150 && g < 120 && b > 80, "{:?} shows over blank paper", [r, g, b]);
            }
        }
    }
}
