//! `file.print`'s Graphics, Fonts, Print as Bitmap, page group and hidden-page rules.

use std::sync::Arc;

use designcraft_doc::{Content, Item, ItemId, TextWrap, VerticalJustification, WrapMode};
use serde_json::{Value, json};

use super::run::{print_with, print_with_backend};
use crate::Session;

/// A session with `pages` single pages of 180 × 120 pt.
fn session(pages: usize) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": pages, "facingPages": false})).unwrap();
    s
}

/// A picture that is all red but not one flat color, which the writer could store as anything.
fn red(side: u32) -> image::DynamicImage {
    image::RgbImage::from_fn(side, side, |x, y| image::Rgb([255, (x % 9) as u8, (y % 9) as u8])).into()
}

/// Places a red `side` × `side` pixel picture 72 pt wide in a frame at (20, 20), and returns the
/// frame's id.
fn place_red(s: &mut Session, side: u32) -> Value {
    let mut png = Vec::new();
    red(side).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    place_file(s, &png, "red.png")
}

fn place_file(s: &mut Session, file: &[u8], name: &str) -> Value {
    let frame = s.execute("frame.create", &json!({"rect": [20, 20, 92, 92], "content": "graphic"})).unwrap()["id"].clone();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(file), "name": name, "frame": frame})).unwrap();
    s.execute("object.fit", &json!({"ids": [frame], "mode": "fitContentToFrame"})).unwrap();
    frame
}

/// A 1-bit BMP of `side` × `side` pixels, `side` a multiple of 32.
fn bitmap_file(side: u32) -> Vec<u8> {
    let data = side / 8 * side;
    let mut out = b"BM".to_vec();
    for v in [62 + data, 0, 62, 40, side, side] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1u16, 1].iter().flat_map(|v| v.to_le_bytes()));
    for v in [0, data, 23_622, 23_622, 2, 2, 0, 0x00FF_FFFF] {
        out.extend(v.to_le_bytes());
    }
    out.extend((0..data).map(|i| (i * 37 % 251) as u8));
    out
}

/// The PDFs of a job with `params`, and its result.
fn printed(s: &mut Session, params: Value) -> (Vec<Vec<u8>>, Value) {
    let mut sent = Vec::new();
    let result = print_with(s, &params, |pdf, _| {
        sent.push(pdf.to_vec());
        Ok(String::new())
    })
    .unwrap();
    (sent, result)
}

/// The width in pixels of each image in `pdf`.
fn image_widths(pdf: &[u8]) -> Vec<u32> {
    let text = String::from_utf8_lossy(pdf);
    text.split("/Width ").skip(1).map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()).collect()
}

fn page(pdf: &[u8]) -> Vec<[u8; 4]> {
    let page = designcraft_render::render_pdf_page_checked(pdf, 0, 720).unwrap();
    page.data().iter().map(|p| [p.r, p.g, p.b, p.a]).collect()
}

fn is_red(p: &[u8; 4]) -> bool {
    p[3] > 200 && p[0] > 180 && p[1] < 60 && p[2] < 60
}

fn mentions(result: &Value, text: &str) -> bool {
    result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains(text))
}

/// The Summary's page count, with the range typed.
fn printed_pages(summary: &Value) -> Value {
    let mut lines = summary["groups"].as_array().unwrap().iter().flat_map(|group| group["lines"].as_array().unwrap());
    lines.find(|line| line["key"] == "pages").unwrap()["value"].clone()
}

fn widest(s: &mut Session, params: Value) -> u32 {
    *image_widths(&printed(s, params).0[0]).iter().max().expect("a picture")
}

#[test]
fn send_data_sets_the_resolution_placed_images_go_out_at() {
    let mut s = session(1);
    place_red(&mut s, 600);
    let mut width = |params: Value| {
        let widths = image_widths(&printed(&mut s, params.clone()).0[0]);
        assert_eq!(widths.len(), 1, "{params}");
        widths[0]
    };
    let all = width(json!({"sendData": "all"}));
    assert_eq!(all, width(json!({})), "All is what a job without the key sends");
    let fine = width(json!({"sendData": "optimized", "outputResolution": 600}));
    let coarse = width(json!({"sendData": "optimized", "outputResolution": 300}));
    let proxy = width(json!({"sendData": "proxy"}));
    // The picture is an inch wide, so its width is its resolution.
    assert!(proxy <= 72 && proxy < coarse && coarse < fine && fine < all, "{proxy} {coarse} {fine} {all}");
    // The job's own, lower resolution stays.
    let own = json!({"color": {"downsample": "average", "ppi": 50, "abovePpi": 60}});
    assert!(width(json!({"sendData": "optimized", "outputResolution": 600, "compression": own})) < proxy);
}

/// An effect or the flattener makes a picture of the objects it covers: the graphics in it are
/// frames too.
#[test]
fn graphics_print_as_frames_also_under_effects_and_the_flattener() {
    let mut s = session(1);
    let frame = place_red(&mut s, 60);
    let over = s.execute("frame.create", &json!({"rect": [60, 60, 150, 110]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [over], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    for (what, params) in [
        ("plain", json!({"sendData": "none"})),
        ("shadowed group", json!({"sendData": "none"})),
        ("flattened group", json!({"sendData": "none", "flatten": "medium"})),
    ] {
        if what == "shadowed group" {
            let group = s.execute("object.group", &json!({"ids": [frame, over]})).unwrap()["id"].clone();
            s.execute("object.dropShadow", &json!({"ids": [group], "on": true, "distance": 4, "size": 3})).unwrap();
        }
        let (sent, result) = printed(&mut s, params);
        let pixels = page(&sent[0]);
        assert!(!pixels.iter().any(is_red), "{what}: the picture is left out");
        // 4 pixels a point: the diagonals cross at the frame's centre, (56, 56).
        let dark = (54 * 4..58 * 4).flat_map(|y| (54 * 4..58 * 4).map(move |x| y * 720 + x)).filter(|&i| pixels[i][3] > 60 && pixels[i][0] < 200);
        assert!(dark.count() > 4, "{what}: the diagonals show");
        assert_eq!(result["graphics"], json!({"sendData": "none", "replaced": 1}), "{what}");
        assert!(mentions(&result, "replaced by frames: 1"), "{what}: {result}");
    }
    let (sent, result) = printed(&mut s, json!({}));
    assert!(page(&sent[0]).iter().any(is_red), "the document still has its picture");
    assert_eq!(result["graphics"]["replaced"], 0);
}

/// A print shows the text of form fields, as on the screen, and holds no field: a renderer draws no text field or list itself.
#[test]
fn the_text_of_form_fields_is_printed() {
    for kind in ["textField", "comboBox", "listBox", "signature"] {
        let mut s = session(1);
        let frame = json!({"rect": [10, 10, 160, 50], "content": "text", "text": "Filled in"});
        let id = s.execute("frame.create", &frame).unwrap()["id"].clone();
        let jobs = ways_to_print();
        let pages = |s: &mut Session| jobs.clone().map(|job| printed(s, job).0.iter().map(|pdf| page(pdf)).collect::<Vec<_>>());
        let preview = |s: &Session| {
            let doc = &s.active().unwrap().doc;
            crate::separations::separate(doc, &s.cache, 0, 72.0, &Default::default()).unwrap().plates.planes
        };
        let (plain, plain_preview) = (pages(&mut s), preview(&s));
        let empty = plain.iter().flatten().any(|page| page.iter().all(|p| *p == page[0]));
        assert!(!empty, "the text shows without a field");
        s.execute("form.set", &json!({"ids": [id], "kind": kind, "options": ["Filled in"]})).unwrap();
        for ((job, plain), field) in jobs.iter().zip(&plain).zip(pages(&mut s)) {
            assert!(*plain == field, "{kind}, {job}");
        }
        assert!(plain_preview == preview(&s), "{kind}, Separations Preview");
    }
}

/// Prints that draw their pages in different ways.
fn ways_to_print() -> [Value; 7] {
    [
        json!({}),
        json!({"standard": "x4"}),
        json!({"asBitmap": true}),
        json!({"grayscale": true}),
        json!({"colorMode": "separations"}),
        json!({"colorMode": "cmyk", "simulateOverprint": true}),
        json!({"flatten": "medium"}),
    ]
}

/// Changes object `id` of the document.
fn change(s: &mut Session, id: &Value, f: impl Fn(&mut designcraft_doc::Item)) {
    let id = ItemId(id.as_u64().unwrap());
    s.edit(|d, _| {
        f(d.item_mut(id).unwrap());
        Ok(Value::Null)
    })
    .unwrap();
}

/// How many pixels of a page are dark.
fn ink(pdf: &[u8]) -> usize {
    page(pdf).iter().filter(|p| p[3] > 60 && p[..3].iter().all(|c| *c < 200)).count()
}

/// The ink of the page `job` prints with `params` for a field made of a new object, changed by `f`.
fn field_ink(job: &Value, frame: &Value, field: &Value, f: impl FnOnce(&mut Session, &Value)) -> usize {
    let mut s = session(1);
    let id = s.execute("frame.create", frame).unwrap()["id"].clone();
    let mut field = field.clone();
    field["ids"] = json!([id]);
    s.execute("form.set", &field).unwrap();
    f(&mut s, &id);
    let (sent, _) = printed(&mut s, job.clone());
    for pdf in &sent {
        let text = String::from_utf8_lossy(pdf);
        assert!(!text.contains("/AcroForm") && !text.contains("/Widget"), "{job}, {field}: the print has a field");
    }
    sent.iter().map(|pdf| ink(pdf)).sum()
}

/// A field whose frame is empty prints its value, and a check box its mark; one that is hidden or nonprinting prints
/// nothing.
#[test]
fn form_fields_print_their_value_and_check_mark() {
    let none = |_: &mut Session, _: &Value| {};
    let frames = [json!({"rect": [10, 10, 160, 50]}), json!({"rect": [10, 10, 160, 50], "content": "text", "text": ""})];
    for frame in &frames {
        for field in [
            json!({"kind": "textField", "value": "Filled in"}),
            json!({"kind": "textField", "value": "Filled\nin", "multiline": true}),
            json!({"kind": "comboBox", "value": "Filled in", "options": ["Filled in", "Other"]}),
            json!({"kind": "listBox", "value": "Filled in", "options": ["Filled in", "Other"]}),
            json!({"kind": "checkBox", "value": "On"}),
        ] {
            for job in ways_to_print() {
                assert!(field_ink(&job, frame, &field, none) > 100, "{job}, {frame}, {field}");
                // The value has the size and place it has in a text frame set up as a field shows its value.
                let pages = |frame: &Value| {
                    let mut s = session(1);
                    let id = s.execute("frame.create", frame).unwrap()["id"].clone();
                    let mut field = field.clone();
                    (field["ids"], field["fontSize"]) = (json!([id]), json!(20));
                    s.execute("form.set", &field).unwrap();
                    change(&mut s, &id, |it| {
                        if let Some(text) = it.text_frame_mut() {
                            text.options.inset = [2.0; 4];
                            text.options.vertical_justification =
                                if field["multiline"] == true { VerticalJustification::Top } else { VerticalJustification::Center };
                        }
                    });
                    printed(&mut s, job.clone()).0.iter().map(|pdf| page(pdf)).collect::<Vec<_>>()
                };
                assert!(pages(frame) == pages(&frames[1]), "{job}, {frame}, {field}: as in a text frame");
            }
            let live = json!({});
            let mut off = field.clone();
            off["value"] = json!(if field["kind"] == "checkBox" { "Off" } else { "" });
            assert_eq!(field_ink(&live, frame, &off, none), 0, "{frame}, {off}: nothing to show");
            for set in [json!({"hidden": true}), json!({"nonprinting": true})] {
                let hide = |s: &mut Session, id: &Value| {
                    let id = designcraft_doc::ItemId(id.as_u64().unwrap());
                    let keep = s.execute("frame.create", &json!({"rect": [170, 100, 175, 110]})).unwrap()["id"].clone();
                    s.execute("object.fill", &json!({"ids": [keep], "swatch": "[Black]"})).unwrap();
                    s.edit(|d, _| {
                        let it = d.item_mut(id).unwrap();
                        (it.hidden, it.nonprinting) = (set["hidden"] == true, set["nonprinting"] == true);
                        Ok(Value::Null)
                    })
                    .unwrap();
                };
                let beside = 20 * 40;
                assert!(field_ink(&live, frame, &field, hide).abs_diff(beside) < 100, "{frame}, {field}, {set}");
            }
        }
    }
    // What is in the frame is what the page shows, not the value; a check mark lies over it.
    let own = json!({"rect": [10, 10, 160, 50], "content": "text", "text": "Own"});
    let value = |value: &str| json!({"kind": "textField", "value": value});
    assert_eq!(field_ink(&json!({}), &own, &value("Another value"), none), field_ink(&json!({}), &own, &value(""), none));
    let check = |value: &str| json!({"kind": "checkBox", "value": value});
    assert!(field_ink(&json!({}), &own, &check("On"), none) > field_ink(&json!({}), &own, &check(""), none) + 100);
    // A value too large for its field is set smaller, also at a size of the field's own.
    let low = json!({"rect": [10, 10, 60, 18]});
    for size in [0, 40] {
        let field = json!({"kind": "textField", "value": "Filled in with much more", "fontSize": size});
        assert!(field_ink(&json!({}), &low, &field, none) > 100, "{size} pt");
    }
}

/// Fields on a parent page, in a group and in text print as those of the page do, and only the print changes: the document
/// keeps its fields, and a PDF export writes them.
#[test]
fn form_fields_print_wherever_they_are_and_stay_fields() {
    let mut s = session(1);
    let spreads = [json!({"kind": "parent", "index": 0}), json!({"kind": "doc", "index": 0}), json!({"kind": "doc", "index": 0})];
    let mut ids = Vec::new();
    for (spread, x) in spreads.iter().zip([10, 60, 110]) {
        let frame = json!({"spread": spread, "rect": [x, 10, x + 40, 50]});
        let id = s.execute("frame.create", &frame).unwrap()["id"].clone();
        s.execute("form.set", &json!({"ids": [id], "kind": "checkBox", "value": "On"})).unwrap();
        ids.push(id);
    }
    s.execute("object.group", &json!({"ids": &ids[1..]})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let marks = |s: &mut Session, params: Value| {
        let pixels = page(&printed(s, params).0[0]);
        [10, 60, 110].map(|x| (40..200).flat_map(|y| (x * 4..(x + 40) * 4).map(move |x| y * 720 + x)).filter(|&i| pixels[i][3] > 60).count())
    };
    assert!(marks(&mut s, json!({})).iter().all(|mark| *mark > 100));
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    let out = s.execute("file.exportPdf", &json!({})).unwrap();
    let pdf = crate::cmd::base64_decode(out["base64"].as_str().unwrap());
    assert_eq!(String::from_utf8_lossy(&pdf).matches("/FT/Btn").count(), 2, "the fields of the page");
}

/// The kinds of object a check box can be: an empty frame, one with text, a graphic or an object in it, a group, and an
/// object with states. Each fills the box at (20, 20), 40 pt a side.
const BOXES: [&str; 6] = ["empty", "text", "graphic", "pasted", "group", "states"];

/// Makes a check box of `kind` on `spread` that is on or off, and returns its id.
fn check_box(s: &mut Session, kind: &str, spread: &Value, on: bool) -> Value {
    let mut frame = |text: Value| {
        let mut p = json!({"spread": spread, "rect": [20, 20, 60, 60]});
        p.as_object_mut().unwrap().extend(text.as_object().unwrap().clone());
        let id = s.execute("frame.create", &p).unwrap()["id"].clone();
        s.execute("object.stroke", &json!({"ids": [id], "swatch": "[Black]", "weight": 1})).unwrap();
        id
    };
    let id = match kind {
        "text" => frame(json!({"content": "text", "text": "box"})),
        "group" | "states" => {
            let parts = json!({"ids": [frame(json!({})), frame(json!({}))]});
            s.execute(if kind == "group" { "object.group" } else { "states.create" }, &parts).unwrap()["id"].clone()
        }
        _ => frame(json!({})),
    };
    if kind == "graphic" {
        let mut png = Vec::new();
        red(20).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "red.png", "frame": id})).unwrap();
    }
    if kind == "pasted" {
        let inner = s.edit(|d, _| Ok(json!(d.alloc()))).unwrap().as_u64().unwrap();
        change(s, &id, |it| {
            let path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(30.0, 30.0, 40.0, 40.0));
            let mut inner = Item::new(ItemId(inner), it.layer, it.shape, path);
            inner.fill = designcraft_doc::Fill::swatch("[Black]");
            it.content = Content::Group { items: vec![Arc::new(inner)] };
        });
    }
    s.execute("form.set", &json!({"ids": [id], "kind": "checkBox", "value": if on { "On" } else { "Off" }})).unwrap();
    id
}

/// The pages a print, a booklet and Separations Preview draw.
fn every_output(s: &mut Session) -> Vec<(String, Vec<Vec<[u8; 4]>>)> {
    let pages = |pdf: &[u8]| {
        let count = designcraft_render::pdf_page_count(pdf).unwrap();
        (0..count).map(|i| designcraft_render::render_pdf_page(pdf, i, 720).unwrap().data().iter().map(|p| [p.r, p.g, p.b, p.a]).collect()).collect()
    };
    let mut out: Vec<(String, Vec<Vec<[u8; 4]>>)> = [json!({}), json!({"flatten": "medium"}), json!({"standard": "x4"})]
        .into_iter()
        .map(|job| (job.to_string(), pages(&printed(s, job).0[0])))
        .collect();
    let booklet = s.execute("file.printBooklet", &json!({})).unwrap();
    out.push(("booklet".into(), pages(&crate::cmd::base64_decode(booklet["base64"].as_str().unwrap()))));
    let doc = s.active().unwrap().doc.clone();
    let plates = (0..doc.spreads.len()).map(|spread| {
        let sheet = crate::separations::separate(&doc, &s.cache, spread, 72.0, &Default::default()).unwrap();
        sheet.plates.planes.iter().flatten().map(|v| [*v; 4]).collect()
    });
    out.push(("separations".into(), plates.collect()));
    out
}

/// A page with an override of a check box from its parent shows the override alone, whatever the parent's box is set to.
#[test]
fn an_overridden_check_box_prints_as_its_override() {
    let parent = json!({"kind": "parent", "index": 0});
    for kind in BOXES {
        let outputs = [true, false].map(|on| {
            let mut s = session(2);
            check_box(&mut s, kind, &parent, on);
            let copies = s.execute("layout.overrideParentItems", &json!({"page": 0})).unwrap()["ids"].clone();
            change(&mut s, &copies[0], |it| {
                it.xf = designcraft_geom::Affine::translate((90.0, 0.0)) * it.xf;
                it.form_field.as_mut().unwrap().value = "Off".into();
            });
            every_output(&mut s)
        });
        for ((what, on), (_, off)) in outputs[0].iter().zip(&outputs[1]) {
            if what != "booklet" {
                assert!(on[0] == off[0], "{kind}, {what}: the page with the override");
                assert!(on[1] != off[1], "{kind}, {what}: the other page shows the mark");
            }
        }
        // A booklet of two pages has both on one sheet: the mark is in one half only.
        let (on, off) = (&outputs[0][3].1, &outputs[1][3].1);
        let width = 720;
        let halves: std::collections::HashSet<(usize, usize)> = on
            .iter()
            .zip(off)
            .enumerate()
            .flat_map(|(sheet, (on, off))| (0..on.len()).filter(|&i| on[i] != off[i]).map(move |i| (sheet, i % width * 2 / width)))
            .collect();
        assert_eq!(halves.len(), 1, "{kind}: {halves:?}");
    }
}

/// The text around a check box anchored in it runs as it does when the box is off.
#[test]
fn text_wraps_around_an_anchored_check_box_that_is_on() {
    for kind in BOXES {
        let outputs = [true, false].map(|on| {
            let mut s = session(1);
            let text = "Words that run around the box which is anchored in this very text. ".repeat(5);
            let host = json!({"rect": [5, 5, 175, 115], "content": "text", "text": text});
            let story = s.execute("frame.create", &host).unwrap()["story"].clone();
            let id = check_box(&mut s, kind, &json!({"kind": "doc", "index": 0}), on);
            change(&mut s, &id, |it| {
                it.wrap = TextWrap { mode: WrapMode::BoundingBox, offsets: [4.0; 4], ..Default::default() };
            });
            let anchor = json!({"ids": [id], "story": story, "pos": 3, "position": "custom", "xRelative": "pageEdge", "yRelative": "pageEdge",
                "refPoint": 0, "objectPoint": 0, "xOffset": 70, "yOffset": 40});
            s.execute("anchored.insert", &anchor).unwrap();
            page(&printed(&mut s, json!({})).0[0])
        });
        let changed: Vec<(usize, usize)> = (0..outputs[0].len()).filter(|&i| outputs[0][i] != outputs[1][i]).map(|i| (i % 720, i / 720)).collect();
        // The box is 40 pt a side from (70, 40), at 4 pixels a point.
        let inside = |&(x, y): &(usize, usize)| (276..444).contains(&x) && (156..324).contains(&y);
        assert!(changed.len() > 100, "{kind}: the mark shows");
        assert!(changed.iter().all(inside), "{kind}: {} pixels changed beside the box", changed.iter().filter(|at| !inside(at)).count());
    }
}

#[test]
fn bitmap_pages_are_one_picture_at_the_resolution_asked_for() {
    let mut s = session(1);
    s.execute("frame.create", &json!({"rect": [10, 10, 160, 50], "content": "text", "text": "Live text"})).unwrap();
    place_red(&mut s, 60);
    let bitmap = |dpi: u32, more: Value| {
        let mut params = json!({"asBitmap": true, "bitmapResolution": dpi});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        params
    };
    let (sent, result) = printed(&mut s, bitmap(144, json!({})));
    let single = image_widths(&sent[0]);
    assert_eq!(single.len(), 1);
    assert!(!String::from_utf8_lossy(&sent[0]).contains("/Font"), "no text is left");
    assert_eq!(designcraft_render::pdf_page_sizes(&sent[0]).unwrap(), [(180.0, 120.0)]);
    assert!(page(&sent[0]).iter().any(is_red));
    assert!(mentions(&result, "printed as pictures"), "{result}");
    let (sent, _) = printed(&mut s, bitmap(288, json!({"grayscale": true})));
    assert_eq!(image_widths(&sent[0]), [single[0] * 2], "grey pages follow the resolution");
    assert!(page(&sent[0]).iter().all(|p| p[0] == p[1] && p[1] == p[2]));

    // A page too long for the resolution, drawn in tiles, prints at the one it fits, each tile where it belongs.
    let marks = [(600, "C=100 M=0 Y=0 K=0"), (1900, "C=0 M=100 Y=0 K=0"), (3100, "C=0 M=0 Y=100 K=0"), (4400, "C=75 M=5 Y=100 K=0")];
    for (x, swatch) in marks {
        let mark = s.execute("frame.create", &json!({"rect": [x, 0, x + 200, 100]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [mark], "swatch": swatch})).unwrap();
    }
    s.edit(|d, _| {
        let page = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
        (page.width, page.height) = (5000.0, 100.0);
        Ok(Value::Null)
    })
    .unwrap();
    let (sent, result) = printed(&mut s, bitmap(300, json!({})));
    let dpi = result["bitmap"]["pages"][0]["dpi"].as_f64().unwrap();
    assert!(dpi < 300.0 && f64::from(image_widths(&sent[0])[0]) > dpi * 5000.0 / 72.0 - 100.0, "{result}");
    assert!(mentions(&result, "page 1 printed at"), "{result}");
    let vectors = page(&printed(&mut s, json!({})).0[0]);
    let picture = page(&sent[0]);
    assert_eq!(picture.len(), vectors.len());
    for (x, swatch) in marks {
        // The middle of the mark, on a page drawn 720 pixels wide.
        let at = 720 * (picture.len() / 720 / 2) + (x + 100) * 720 / 5000;
        let near = |a: u8, b: u8| a.abs_diff(b) < 40;
        assert!((0..3).all(|c| near(picture[at][c], vectors[at][c])), "{swatch}: {:?}, not {:?}", picture[at], vectors[at]);
        assert!(!(0..3).all(|c| near(picture[at][c], 255)), "{swatch} is not paper");
    }
}

#[test]
fn keys_out_of_range_or_in_conflict_are_refused_before_spooling() {
    let mut s = session(3);
    for (params, says) in [
        (json!({"sendData": "half"}), "`sendData`"),
        (json!({"outputResolution": 71}), "from 72 to 4800"),
        (json!({"sendData": "all", "outputResolution": "600"}), "from 72 to 4800"),
        (json!({"fonts": "none"}), "`fonts`"),
        (json!({"bitmapResolution": 50}), "from 72 to 1200"),
        (json!({"asBitmap": true, "bitmapResolution": "x"}), "from 72 to 1200"),
        (json!({"asBitmap": 1}), "`asBitmap`"),
        (json!({"asBitmap": true, "colorMode": "cmyk"}), "RGB or grey"),
        (json!({"pagesPerJob": 0}), "from 1 to 999"),
        (json!({"pagesPerJob": 1.5}), "from 1 to 999"),
        (json!({"pagesPerJob": 1000}), "from 1 to 999"),
        (json!({"pagesPerJob": 2, "copies": 2}), "interleave"),
    ] {
        let refused = print_with(&mut s, &params, |_, _| panic!("must not spool: {params}")).unwrap_err().to_string();
        assert!(refused.contains(says), "{params}: {refused}");
    }
    // The document stores them, under the same checks.
    let stored = |settings: Value| json!({"kind": "print", "settings": settings});
    s.execute("document.outputSettings", &stored(json!({"sendData": "proxy", "fonts": "complete", "asBitmap": true, "pagesPerJob": 2}))).unwrap();
    assert!(s.execute("document.outputSettings", &stored(json!({"pagesPerJob": 0}))).is_err());
    assert!(s.execute("document.outputSettings", &stored(json!({"bitmapResolution": 50}))).is_err());
}

#[test]
fn page_groups_are_jobs_titled_with_their_pages() {
    let mut s = session(5);
    let mut groups = |params: Value| {
        let (sent, result) = printed(&mut s, params);
        let pages: Vec<_> = sent.iter().map(|pdf| designcraft_render::pdf_page_count(pdf).unwrap()).collect();
        let titles: Vec<String> = result["jobs"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect();
        assert_eq!(titles.len(), result["submissions"].as_array().unwrap().len());
        (pages, titles)
    };
    let (pages, titles) = groups(json!({"pagesPerJob": 2, "copies": 3, "collate": false}));
    assert_eq!(pages, [2, 2, 1]);
    assert!(titles[0].ends_with("(pages 1 to 2)") && titles[2].ends_with("(page 5)"), "{titles:?}");
    let (pages, titles) = groups(json!({"pagesPerJob": 2, "reverseOrder": true}));
    assert_eq!(pages, [2, 2, 1]);
    assert!(titles[0].ends_with("(pages 5 to 4)") && titles[2].ends_with("(page 1)"), "{titles:?}");
    let (pages, titles) = groups(json!({"pagesPerJob": 9}));
    assert_eq!((pages, titles[0].contains("page")), (vec![5], false), "one job, as without the key");
}

/// For every hidden spread, range and sequence, against a list of the visible pages numbered from 1: a page is odd or even
/// by its place there, whatever the range.
#[test]
fn hidden_spreads_are_left_out_before_odd_pages_are_counted() {
    let mut s = session(6);
    let height = |page: usize| 100.0 * (page + 1) as f64;
    for hidden in [vec![], vec![2], vec![0, 3], vec![5]] {
        s.edit(|d, _| {
            for (i, spread) in d.spreads.iter_mut().enumerate() {
                let spread = Arc::make_mut(spread);
                spread.pages[0].height = height(i);
                spread.hidden = hidden.contains(&i);
            }
            Ok(Value::Null)
        })
        .unwrap();
        let visible: Vec<usize> = (0..6).filter(|page| !hidden.contains(page)).collect();
        for range in [None, Some(vec![3, 4, 5]), Some(vec![4, 0, 1]), Some(vec![2, 3])] {
            for (sequence, rest) in [("all", None), ("odd", Some(0)), ("even", Some(1))] {
                let asked = range.clone().unwrap_or_else(|| (0..6).collect());
                let place = |page: &usize| visible.iter().position(|shown| shown == page);
                let want: Vec<f64> =
                    asked.iter().filter(|page| place(page).is_some_and(|at| rest.is_none_or(|rest| at % 2 == rest))).map(|&p| height(p)).collect();
                let mut params = json!({"sequence": sequence});
                if let Some(range) = &range {
                    params["pages"] = json!(range.iter().map(|page| page + 1).collect::<Vec<_>>());
                }
                let context = format!("{params} without {hidden:?}");
                if want.is_empty() {
                    assert!(print_with(&mut s, &params, |_, _| panic!("nothing to spool")).is_err(), "{context}");
                    continue;
                }
                let (sent, result) = printed(&mut s, params.clone());
                let heights: Vec<f64> = designcraft_render::pdf_page_sizes(&sent[0]).unwrap().into_iter().map(|(_, h)| h.round()).collect();
                assert_eq!(heights, want, "{context}");
                let left_out = asked.iter().filter(|page| hidden.contains(page)).count();
                assert_eq!(result.get("skippedHidden"), (left_out > 0).then(|| json!(left_out)).as_ref(), "{context}");
                let summary = s.execute("file.printSummary", &params).unwrap();
                let summary = printed_pages(&summary);
                assert_eq!(summary.as_str().unwrap().split(' ').next().unwrap(), want.len().to_string(), "{context}");
            }
        }
    }
    s.edit(|d, _| {
        Arc::make_mut(&mut d.spreads[2]).hidden = true;
        Ok(Value::Null)
    })
    .unwrap();
    let refused = print_with_backend(&mut s, &json!({"pages": "3"}), None, |_, _| panic!("nothing to spool")).unwrap_err().to_string();
    assert!(refused.contains("every page of the range is on a hidden spread"), "{refused}");
}

/// Continuous tones go out at half the output resolution, 1-bit art at all of it.
#[test]
fn grey_and_bitmap_pictures_have_their_own_resolution() {
    let mut grey = Vec::new();
    let tones = image::GrayImage::from_fn(640, 640, |x, y| image::Luma([(20 + (x * 3 + y) % 200) as u8]));
    image::DynamicImage::from(tones).write_to(&mut std::io::Cursor::new(&mut grey), image::ImageFormat::Png).unwrap();
    let mut widths = [("grey.png", grey), ("art.bmp", bitmap_file(640))].map(|(name, file)| {
        let mut s = session(1);
        place_file(&mut s, &file, name);
        ["all", "optimized", "proxy"].map(|send| widest(&mut s, json!({"sendData": send, "outputResolution": 300})))
    });
    let [grey, art] = &mut widths;
    assert!(grey[1] < art[1] && art[1] < art[0] && grey[0] == art[0], "{grey:?} {art:?}");
    assert!(grey[2] <= 72 && art[2] <= 72, "{grey:?} {art:?}");
}

/// A text frame over `area` of spread `spread` with a one-row table across it, and `graphic` 72 pt wide in its first cell.
fn picture_in_cell(
    d: &mut designcraft_doc::Document,
    graphic: designcraft_doc::Graphic,
    spread: usize,
    area: designcraft_geom::Rect,
    columns: usize,
) {
    let layer = d.default_layer();
    let (_, story) = d.add_text_frame(designcraft_doc::SpreadRef::Doc(spread), area, layer, "", Default::default()).unwrap();
    let mut table = designcraft_doc::Table::new(1, 1, columns, 0, 0, area.width() - 10.0);
    table.rows[0].height = 80.0;
    table.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    let scale = 72.0 / graphic.size.0;
    table.cell_mut(0, 0).unwrap().graphic =
        Some(designcraft_doc::Graphic { xf: designcraft_geom::Affine::scale(scale), auto_fit: Default::default(), ..graphic });
    d.story_mut(story).unwrap().insert_table(0, table);
}

/// A table across a spread shows on both pages, a picture in its left cell on one.
#[test]
fn a_picture_in_a_cell_counts_on_the_pages_it_shows_on() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 3, "facingPages": true})).unwrap();
    let frame = place_red(&mut s, 600);
    s.edit(|d, _| {
        let item = d.item_mut(designcraft_doc::ItemId(frame.as_u64().unwrap())).unwrap();
        item.nonprinting = true;
        let graphic = item.graphic().unwrap().clone();
        let left = d.spreads[1].pages[0].x;
        picture_in_cell(d, graphic, 1, designcraft_geom::Rect::new(left + 10.0, 10.0, left + 350.0, 110.0), 2);
        Ok(Value::Null)
    })
    .unwrap();
    let mut replaced = |params: Value| printed(&mut s, params).1["graphics"]["replaced"].clone();
    assert_eq!(replaced(json!({"sendData": "none"})), 1);
    assert_eq!(replaced(json!({"sendData": "none", "pages": "3"})), 0);
    assert_eq!(replaced(json!({"sendData": "none", "spreads": true})), 1);
    // Page 3's file holds the picture too, cut off by the page's edge: it is reduced all the same.
    for pages in ["2", "3", "2-3"] {
        assert_eq!(widest(&mut s, json!({"sendData": "proxy", "pages": pages})), 72, "page {pages}");
    }
}

/// The graphic of a table cell is measured where the cell draws it, alone or beside a smaller frame with the same file.
#[test]
fn pictures_in_table_cells_follow_send_data() {
    for beside in [false, true] {
        let mut s = session(1);
        let frame = place_red(&mut s, 600);
        s.edit(|d, _| {
            let id = designcraft_doc::ItemId(frame.as_u64().unwrap());
            let graphic = d.item(id).unwrap().graphic().unwrap().clone();
            // 72 pt wide in the cell; the frame's own is a quarter of that, or doesn't print.
            let item = d.item_mut(id).unwrap();
            item.nonprinting = !beside;
            if let designcraft_doc::Content::Graphic(g) = &mut item.content {
                g.xf *= designcraft_geom::Affine::scale(0.25);
            }
            picture_in_cell(d, graphic, 0, designcraft_geom::Rect::new(20.0, 20.0, 160.0, 110.0), 1);
            Ok(Value::Null)
        })
        .unwrap();
        assert_eq!(widest(&mut s, json!({})), 600, "beside {beside}");
        assert_eq!(widest(&mut s, json!({"sendData": "proxy"})), 72, "beside {beside}: the cell's size decides");
        let (_, none) = printed(&mut s, json!({"sendData": "none"}));
        assert_eq!(none["graphics"]["replaced"], 1 + usize::from(beside));
    }
}

/// Gives `id` a drop shadow, so it goes out as a picture of its own, and says whether Proxy lowers its resolution.
fn proxy_lowers(s: &mut Session, id: &Value, context: &str) -> bool {
    s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": 4, "size": 3})).unwrap();
    let (all, proxy) = (widest(s, json!({})), widest(s, json!({"sendData": "proxy"})));
    assert!(proxy == all || proxy * 3 < all, "{context}: {proxy} of {all}");
    proxy < all
}

/// An object with a soft effect goes out at the resolution of its placed images when it shows some and nothing that needs
/// sharp edges, however deep: no text, PDF or SVG.
#[test]
fn effect_pictures_follow_send_data_when_they_show_only_placed_images() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><circle cx="10" cy="10" r="8" fill="blue"/></svg>"#;
    for (what, lowered) in [("a shape", false), ("a picture", true), ("a picture and text", false), ("a picture and an SVG", false)] {
        for nested in [false, true] {
            let mut s = session(1);
            let shape = |s: &mut Session, x: u32| {
                let id = s.execute("frame.create", &json!({"rect": [x, 60, x + 30, 100]})).unwrap()["id"].clone();
                s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
                id
            };
            let mut ids = vec![shape(&mut s, 100), shape(&mut s, 135)];
            if what.contains("picture") {
                ids.push(place_red(&mut s, 600));
            }
            if what.contains("text") {
                ids.push(s.execute("frame.create", &json!({"rect": [95, 10, 170, 50], "content": "text", "text": "Sharp"})).unwrap()["id"].clone());
            }
            if what.contains("SVG") {
                ids.push(place_file(&mut s, svg, "art.svg"));
            }
            let mut group = s.execute("object.group", &json!({"ids": ids})).unwrap()["id"].clone();
            if nested {
                let beside = shape(&mut s, 5);
                group = s.execute("object.group", &json!({"ids": [group, beside]})).unwrap()["id"].clone();
            }
            let context = format!("{what}, nested {nested}");
            assert_eq!(proxy_lowers(&mut s, &group, &context), lowered, "{context}");
        }
    }
    // A picture anchored in a text frame, alone and beside a word.
    for text in ["", "Word"] {
        let mut s = session(1);
        let picture = place_red(&mut s, 600);
        let frame = s.execute("frame.create", &json!({"rect": [5, 5, 175, 115], "content": "text", "text": text})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [picture], "story": frame["story"], "pos": 0})).unwrap();
        assert_eq!(proxy_lowers(&mut s, &frame["id"], text), text.is_empty(), "{text:?}");
    }
}

/// 1-bit art keeps its own resolution inside an effect picture.
#[test]
fn bitmap_art_with_a_shadow_goes_out_at_the_output_resolution() {
    let mut s = session(1);
    let art = place_file(&mut s, &bitmap_file(640), "art.bmp");
    s.execute("object.dropShadow", &json!({"ids": [art], "on": true, "distance": 4, "size": 3})).unwrap();
    assert!(widest(&mut s, json!({"sendData": "optimized", "outputResolution": 300})) >= 300);
}

/// A layout that Odd Pages Only leaves nothing of makes no job, and the Summary counts the same pages.
#[test]
fn a_layout_without_a_page_of_the_sequence_is_no_job() {
    let mut s = session(1);
    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 300, "height": 200})).unwrap();
    for (sequence, layout) in [("odd", "Layout 1"), ("even", "Wide")] {
        let params = json!({"layouts": [], "separateJobs": true, "sequence": sequence});
        let (sent, result) = printed(&mut s, params.clone());
        let titles = result["jobs"].as_array().unwrap();
        assert!(sent.len() == 1 && titles.len() == 1 && titles[0].as_str().unwrap().contains(layout), "{result}");
        let summary = s.execute("file.printSummary", &params).unwrap();
        let summary = printed_pages(&summary);
        assert_eq!(summary.as_str().unwrap().split(' ').next(), Some("1"), "{summary}");
    }
    let refused = json!({"layouts": ["Wide"], "separateJobs": true, "sequence": "odd"});
    let why = print_with(&mut s, &refused, |_, _| panic!("nothing to spool")).unwrap_err().to_string();
    assert!(why.contains("no pages match"), "{why}");
}

/// A frame stands in for a picture that can't be decoded, so nothing says it was skipped.
#[test]
fn a_frame_in_place_of_an_undecodable_picture_is_no_warning() {
    let mut s = session(1);
    let frame = place_red(&mut s, 60);
    s.execute("object.dropShadow", &json!({"ids": [frame], "on": true, "distance": 4, "size": 3})).unwrap();
    let group = s.execute("frame.create", &json!({"rect": [100, 60, 150, 110]})).unwrap()["id"].clone();
    let group = s.execute("object.group", &json!({"ids": [frame, group]})).unwrap()["id"].clone();
    s.execute("object.dropShadow", &json!({"ids": [group], "on": true, "distance": 4, "size": 3})).unwrap();
    let side = 17_000u32.to_be_bytes();
    let huge = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13], b"IHDR", &side, &side, &[8, 6, 0, 0, 0], &[0; 4]].concat();
    s.edit(|d, _| {
        for asset in d.assets.values_mut() {
            Arc::make_mut(asset).data = designcraft_doc::AssetData::embedded(huge.clone());
        }
        Ok(Value::Null)
    })
    .unwrap();
    assert!(mentions(&printed(&mut s, json!({})).1, "could not be decoded"));
    let (_, none) = printed(&mut s, json!({"sendData": "none"}));
    assert!(!mentions(&none, "skipped") && mentions(&none, "replaced by frames"), "{none}");
}

/// Layouts in jobs of their own are split each by itself; one that is wholly hidden is no job.
#[test]
fn layouts_in_separate_jobs_are_split_and_hidden_ones_left_out() {
    let mut s = session(3);
    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 300, "height": 200})).unwrap();
    let params = json!({"layouts": [], "separateJobs": true, "pagesPerJob": 2});
    let jobs = |s: &mut Session| {
        let (sent, result) = printed(s, params.clone());
        let pages: Vec<_> = sent.iter().map(|pdf| designcraft_render::pdf_page_count(pdf).unwrap()).collect();
        (pages, result)
    };
    let (pages, result) = jobs(&mut s);
    assert_eq!(pages, [2, 1, 2, 1], "{result}");
    let titles = result["jobs"].as_array().unwrap();
    assert!(titles[1].as_str().unwrap().contains("Layout 1") && titles[2].as_str().unwrap().contains("Wide"), "{result}");

    let hide = |s: &mut Session, from: usize| {
        s.edit(|d, _| {
            d.spreads.iter_mut().skip(from).for_each(|spread| Arc::make_mut(spread).hidden = true);
            Ok(Value::Null)
        })
        .unwrap();
    };
    hide(&mut s, 3);
    let (pages, result) = jobs(&mut s);
    assert_eq!((pages, result["skippedHidden"].clone()), (vec![2, 1], json!(3)), "{result}");
    hide(&mut s, 0);
    let refused = print_with(&mut s, &params, |_, _| panic!("nothing to spool")).unwrap_err().to_string();
    assert!(refused.contains("on a hidden spread"), "{refused}");
}

/// Two sections that both start at page 1 give groups of the same pages by name.
#[test]
fn page_groups_of_two_sections_have_titles_of_their_own() {
    let mut s = session(4);
    s.edit(|d, _| {
        d.sections.push(designcraft_doc::Section { start: 2, start_number: Some(1), ..d.sections[0].clone() });
        Ok(Value::Null)
    })
    .unwrap();
    let (_, result) = printed(&mut s, json!({"pagesPerJob": 2}));
    let titles = result["jobs"].as_array().unwrap();
    assert!(titles.len() == 2 && titles[0] != titles[1], "{titles:?}");
}

/// A warning that only repeats the settings is told from one about what came of the job, such as a page too large for the
/// resolution. Effects sent as pictures are what every print of the document does.
#[test]
fn warnings_of_the_settings_are_told_from_the_others() {
    let warned = |s: &mut Session, params: &Value| -> (Vec<String>, Vec<String>) {
        let result = printed(s, params.clone()).1;
        let texts = |key: &str| -> Vec<String> { serde_json::from_value(result[key].clone()).unwrap() };
        let of_settings = texts("settingWarnings");
        let (repeated, found): (Vec<_>, Vec<_>) = texts("warnings").into_iter().partition(|w| of_settings.contains(w));
        assert_eq!(repeated.len(), of_settings.len(), "each is among the warnings: {result}");
        (repeated, found)
    };
    let mut s = session(1);
    let bitmap = json!({"asBitmap": true, "bitmapResolution": 300, "standard": "x4"});
    let settings = [json!({"colorMode": "gray"}), json!({"colorMode": "rgb"}), json!({"colorMode": "cmyk"}), bitmap.clone()];
    for params in settings.iter().chain([&json!({"sendData": "proxy", "dryRun": true})]) {
        let (repeated, found) = warned(&mut s, params);
        assert!(!repeated.is_empty() && found.is_empty(), "{params}: {repeated:?}, {found:?}");
    }
    assert_eq!(warned(&mut s, &json!({})), (Vec::new(), Vec::new()));
    for (params, text) in [
        (json!({"standard": "x4", "paper": {"size": "a4"}}), "don't keep the PDF standard"),
        (json!({"marks": {"colorBars": true, "registration": true}}), "Color bars are shortened"),
        (
            json!({"paper": {"size": "custom", "width": 100, "height": 100}, "scaling": "exact", "tile": {"mode": "auto"}, "duplex": "longEdge"}),
            "both sides of the paper",
        ),
    ] {
        let (repeated, found) = warned(&mut s, &params);
        let count = |warnings: &[String]| warnings.iter().filter(|w| w.contains(text)).count();
        assert_eq!((count(&repeated), count(&found)), (1, 0), "{params}: {repeated:?}, {found:?}");
        let summary = s.execute("file.printSummary", &params).unwrap();
        assert_eq!(count(&serde_json::from_value::<Vec<String>>(summary["warnings"].clone()).unwrap()), 1, "{params}: {summary}");
    }
    // Said once: the pictures of the pages lose it before the paper does.
    let (repeated, _) = warned(&mut s, &json!({"standard": "x4", "paper": {"size": "a4"}, "asBitmap": true, "bitmapResolution": 72}));
    assert_eq!(repeated.iter().filter(|w| w.contains("keep the PDF standard")).count(), 1, "{repeated:?}");

    let frame = place_red(&mut s, 60);
    s.execute("object.dropShadow", &json!({"ids": [frame], "on": true, "distance": 4, "size": 3})).unwrap();
    let has = |warnings: &[String], text: &str| warnings.iter().any(|w| w.contains(text));
    let (repeated, found) = warned(&mut s, &json!({}));
    assert!(found.is_empty() && has(&repeated, "soft effects"), "{repeated:?}, {found:?}");
    let (repeated, _) = warned(&mut s, &json!({"sendData": "none"}));
    assert!(has(&repeated, "replaced by frames"), "{repeated:?}");
    let (repeated, found) = warned(&mut s, &json!({"flatten": "medium"}));
    assert!(found.is_empty() && has(&repeated, "transparency flattened"), "{repeated:?}, {found:?}");
    s.edit(|d, _| {
        let page = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
        (page.width, page.height) = (5000.0, 100.0);
        Ok(Value::Null)
    })
    .unwrap();
    let (repeated, found) = warned(&mut s, &bitmap);
    assert!(has(&repeated, "printed as pictures") && has(&found, "page 1 printed at"), "{repeated:?}, {found:?}");
}

#[test]
fn the_summary_says_what_send_data_leaves_out() {
    let mut s = session(1);
    for (send, says) in [("all", None), ("optimized", Some("reduced quality")), ("proxy", Some("reduced quality")), ("none", Some("frames"))] {
        let warnings = s.execute("file.printSummary", &json!({"sendData": send})).unwrap()["warnings"].to_string();
        assert!(says.map_or(warnings == "[]", |says| warnings.contains(says)), "{send}: {warnings}");
    }
}

/// Two-sided jobs in groups keep both sides of a sheet in one job, and the Summary says how many pages that leaves.
#[test]
fn two_sided_page_groups_end_with_a_sheets_back() {
    let mut s = session(6);
    let mut jobs = |duplex: &str, limit: u32| {
        let params = json!({"pagesPerJob": limit, "duplex": duplex});
        let lengths: Vec<usize> =
            printed(&mut s, params.clone()).0.iter().map(|pdf| designcraft_render::PrintPages::open(pdf).unwrap().sizes().len()).collect();
        let summary = s.execute("file.printSummary", &params).unwrap();
        let mut lines = summary["groups"].as_array().unwrap().iter().flat_map(|group| group["lines"].as_array().unwrap());
        (lengths, lines.find(|line| line["key"] == "pagesPerJob").unwrap()["value"].as_str().unwrap().to_owned())
    };
    assert_eq!(jobs("off", 3), (vec![3, 3], "3".to_owned()));
    for duplex in ["longEdge", "shortEdge"] {
        assert_eq!(jobs(duplex, 3), (vec![2, 2, 2], "2".to_owned()), "{duplex}");
        assert_eq!(jobs(duplex, 1), (vec![2, 2, 2], "2".to_owned()), "{duplex}");
        assert_eq!(jobs(duplex, 5), (vec![4, 2], "4".to_owned()), "{duplex}");
    }
    // The spreads 1, 2-3, 4-5 and 6: two fill the sides of a sheet, over the limit.
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 6, "facingPages": true})).unwrap();
    let params = json!({"pagesPerJob": 2, "duplex": "longEdge", "spreads": true});
    let titles = printed(&mut s, params.clone()).1["jobs"].to_string();
    assert!(titles.contains("(pages 1 to 3)") && titles.contains("(pages 4 to 6)"), "{titles}");
    let summary = s.execute("file.printSummary", &params).unwrap();
    let mut lines = summary["groups"].as_array().unwrap().iter().flat_map(|group| group["lines"].as_array().unwrap());
    assert_eq!(lines.find(|line| line["key"] == "pagesPerJob").unwrap()["value"], "3", "the pages of the largest job");
}

/// The mark of a see-through check box whose text runs on a path, alone or with an object in that text, is part of the box: the
/// fill doesn't show through it, and as much of it shows as in the flattened picture, where it lies over all that is in the box.
#[test]
fn the_mark_of_a_see_through_check_box_is_part_of_it() {
    for anchored in [false, true] {
        let mut s = session(1);
        let id = s.execute("frame.create", &json!({"rect": [20, 20, 100, 100]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "C=0 M=0 Y=100 K=0"})).unwrap();
        let text = s.execute("type.onPath", &json!({"id": id, "text": "Along the path we go"})).unwrap();
        if anchored {
            let inner = s.execute("frame.create", &json!({"rect": [110, 20, 170, 80]})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"ids": [inner], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
            s.execute("anchored.insert", &json!({"ids": [inner], "story": text["story"], "pos": 2})).unwrap();
        }
        s.execute("form.set", &json!({"ids": [id], "kind": "checkBox", "value": "On"})).unwrap();
        s.execute("object.opacity", &json!({"ids": [id], "opacity": 0.4})).unwrap();
        let [live, flat] = [json!({}), json!({"flatten": "high"})].map(|job| page(&printed(&mut s, job).0[0]));
        // The dark pixels, grey or with a hue. At 40 % the mark is a middle grey; its edges to the yellow fill are lighter.
        let dark = |page: &[[u8; 4]]| {
            let pixels = page.iter().map(|p| [0, 1, 2].map(|c| 255 - p[3] + p[c])).filter(|p| p.iter().all(|c| *c < 185));
            let (grey, hue): (Vec<_>, Vec<_>) = pixels.partition(|p| p.iter().max().unwrap() - p.iter().min().unwrap() < 30);
            (grey.len(), hue.len())
        };
        let ((grey, hue), (flat_grey, _)) = (dark(&live), dark(&flat));
        assert!(grey > 5_000 && hue < grey / 20, "object in the text {anchored}: {grey} grey, {hue} with a hue");
        assert!(grey.abs_diff(flat_grey) < grey / 5, "object in the text {anchored}: {grey} grey, {flat_grey} when flattened");
    }
}

/// A value its field has no room for is cut off where no one sees it before the page is printed, so the print says it, in the
/// words an export has for overset text. Text that shows as cut on the canvas is left to the preflight.
#[test]
fn a_print_says_which_field_values_it_cuts_off() {
    let small = json!([10, 10, 16, 40]);
    let long = "A value that is much too long for the field it is in. ".repeat(3);
    let field = |value: &str| json!({"kind": "textField", "value": value, "multiline": true});
    let none = |_: &mut Session, _: &Value| {};
    type Change = fn(&mut Session, &Value);
    let in_text: Change = |s, id| {
        let host = json!({"rect": [30, 10, 170, 70], "content": "text", "text": "Name: "});
        let story = s.execute("frame.create", &host).unwrap()["story"].clone();
        s.execute("anchored.insert", &json!({"ids": [id], "story": story, "pos": 6})).unwrap();
    };
    let cases: [(&str, Value, Value, Change, bool); 8] = [
        ("a field in text", json!({"rect": [10, 10, 16, 20]}), field(&long), in_text, true),
        ("an empty frame", json!({"rect": small}), field(&long), none, true),
        ("a text frame", json!({"rect": small, "content": "text", "text": ""}), field(&long), none, true),
        ("a field on a parent page", json!({"rect": small, "spread": {"kind": "parent", "index": 0}}), field(&long), none, true),
        ("a value with room", json!({"rect": [10, 10, 160, 60]}), field(&long), none, false),
        ("text of the frame's own", json!({"rect": small, "content": "text", "text": long}), field("Other"), none, false),
        ("a check box", json!({"rect": small}), json!({"kind": "checkBox", "value": "On"}), none, false),
        ("a field that doesn't print", json!({"rect": small}), field(&long), |s, id| change(s, id, |it| it.nonprinting = true), false),
    ];
    for (what, frame, field, set, cut) in cases {
        let mut s = session(2);
        let id = s.execute("frame.create", &frame).unwrap()["id"].clone();
        let mut field = field.clone();
        field["ids"] = json!([id]);
        s.execute("form.set", &field).unwrap();
        set(&mut s, &id);
        // Overset text of a frame that is no field.
        s.execute("frame.create", &json!({"rect": [60, 80, 80, 90], "content": "text", "text": long})).unwrap();
        // The warning of a frame in text names the frame around it.
        let frame_named = if what == "a field in text" { String::new() } else { format!("frame {id} ") };
        let said = format!("{frame_named}do not fit it and are not in the export");
        let (_, job) = printed(&mut s, json!({}));
        let booklet = s.execute("file.printBooklet", &json!({})).unwrap();
        for (by, result) in [("print", &job), ("booklet", &booklet)] {
            assert_eq!(mentions(result, &said), cut, "{what}, {by}: {result}");
            let about_text = result["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("do not fit")).count();
            assert_eq!(about_text, usize::from(cut), "{what}, {by}: {result}");
        }
        assert!(!job["settingWarnings"].to_string().contains("do not fit"), "{what}: no setting of the job: {job}");
        let (_, second) = printed(&mut s, json!({"pages": "2"}));
        assert_eq!(mentions(&second, &said), cut && frame.get("spread").is_some(), "{what}, page 2 alone: {second}");
    }
}

/// The print speaks of a cut value only where it draws the field: not in a group or a text frame that is hidden or doesn't print,
/// not on a page that overrides the parent page's field, and not by a page number the document doesn't have.
#[test]
fn a_cut_value_is_said_only_where_it_prints() {
    let small = json!([10, 10, 16, 40]);
    let long = "A value that is much too long for the field it is in. ".repeat(3);
    let said = |result: &Value| -> Vec<String> {
        let warnings = result["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_owned());
        warnings.filter(|w| w.contains("do not fit")).collect()
    };
    let field = |s: &mut Session, frame: Value| {
        let id = s.execute("frame.create", &frame).unwrap()["id"].clone();
        s.execute("form.set", &json!({"ids": [id], "kind": "textField", "value": long, "multiline": true})).unwrap();
        id
    };
    for in_text in [false, true] {
        for (what, hide) in [("shown", None), ("hidden", Some(true)), ("nonprinting", Some(false))] {
            let mut s = session(1);
            let id = field(&mut s, json!({"rect": small}));
            let around = if in_text {
                let host = s.execute("frame.create", &json!({"rect": [30, 10, 170, 70], "content": "text", "text": "Name: "})).unwrap();
                s.execute("anchored.insert", &json!({"ids": [id], "story": host["story"], "pos": 6})).unwrap();
                host["id"].clone()
            } else {
                let other = s.execute("frame.create", &json!({"rect": [60, 10, 80, 40]})).unwrap()["id"].clone();
                s.execute("object.group", &json!({"ids": [id, other]})).unwrap()["id"].clone()
            };
            if let Some(hidden) = hide {
                change(&mut s, &around, |it| if hidden { it.hidden = true } else { it.nonprinting = true });
            }
            let booklet = s.execute("file.printBooklet", &json!({})).unwrap();
            for result in [printed(&mut s, json!({})).1, booklet] {
                assert_eq!(said(&result).len(), usize::from(hide.is_none()), "{what} around it, in text {in_text}: {result}");
            }
        }
    }
    let mut s = session(3);
    field(&mut s, json!({"rect": small, "spread": {"kind": "parent", "index": 0}}));
    let all = said(&printed(&mut s, json!({})).1);
    assert!(all.len() == 1 && all[0].contains("pages 1, 2, 3"), "{all:?}");
    assert_eq!(said(&printed(&mut s, json!({"parentPages": true})).1), Vec::<String>::new(), "a parent page");
    let own = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap()["ids"][0].clone();
    change(&mut s, &own, |it| {
        let (from, to) = (designcraft_geom::Point::new(10.0, 10.0), designcraft_geom::Point::new(160.0, 100.0));
        it.path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::from_points(from, to));
    });
    let others = said(&printed(&mut s, json!({})).1);
    assert!(others.len() == 1 && others[0].contains("pages 1, 3"), "{others:?}");
    assert_eq!(said(&printed(&mut s, json!({"pages": "2"})).1), Vec::<String>::new(), "the page with room");
}

/// Cut text and missing glyphs of a parent page are reported on the pages that show them, also in a group whose centre is on
/// the facing page, and in a frame anchored in the text of another; beside a page, they count as on a document page.
#[test]
fn cut_text_of_a_parent_page_is_reported_where_it_prints() {
    let long = "A value that is much too long for the field it is in. ".repeat(3);
    let parent = json!({"kind": "parent", "index": 0});
    let said = |result: &Value| -> Vec<String> {
        let warnings = result["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_owned());
        warnings.filter(|w| w.contains("do not fit") || w.contains("missing-glyph")).collect()
    };
    let of_pages = |pages: Option<&str>| pages.map_or(json!({}), |pages| json!({"pages": pages}));
    let check = |what: &str, got: &[String], on: Option<&str>| {
        assert!(got.len() == usize::from(on.is_some()) && got.iter().all(|w| w.starts_with(on.unwrap())), "{what}, expected {on:?}: {got:?}");
    };
    // Two frames as far from the spine on the left as on the right, apart and as a group; page 1 is a right page.
    for (kind, grouped) in ["text", "field", "glyph"].into_iter().flat_map(|kind| [(kind, false), (kind, true)]) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 5, "facingPages": true})).unwrap();
        let text = match kind {
            "text" => &long,
            "glyph" => "\u{F0B00}",
            _ => "",
        };
        let left = json!({"rect": [20, 20, 40, 40], "spread": parent, "content": "text", "text": text});
        let left = s.execute("frame.create", &left).unwrap()["id"].clone();
        let right = s.execute("frame.create", &json!({"rect": [320, 20, 340, 40], "spread": parent})).unwrap()["id"].clone();
        if kind == "field" {
            s.execute("form.set", &json!({"ids": [left], "kind": "textField", "value": long, "multiline": true})).unwrap();
        }
        if grouped {
            s.execute("object.group", &json!({"ids": [left, right]})).unwrap();
        }
        for (pages, on) in
            [(None, Some("pages 2, 4: ")), (Some("1"), None), (Some("2"), Some("page 2: ")), (Some("1,4"), Some("page 4: ")), (Some("3"), None)]
        {
            let p = of_pages(pages);
            let got = if kind == "field" { said(&printed(&mut s, p).1) } else { said(&s.execute("file.exportPdf", &p).unwrap()) };
            check(&format!("{kind}, grouped {grouped}, pages {pages:?}"), &got, on);
        }
    }
    for spread in [&parent, &json!(0)] {
        // Beside the page, where the export's own bleed can print it.
        let mut s = session(2);
        s.execute("frame.create", &json!({"rect": [-18, 20, -2, 40], "spread": spread, "content": "text", "text": long})).unwrap();
        check(&format!("beside {spread}"), &said(&s.execute("file.exportPdf", &json!({"bleed": 20, "pages": "1"})).unwrap()), Some("page 1: "));
        // A thread whose last frame is on the pasteboard: its first frame prints the start of a text that goes on.
        let mut s = session(2);
        let [first, last] = [[20, 20, 50, 40], [-160, 20, -130, 40]].map(|rect| {
            let frame = json!({"rect": rect, "spread": spread, "content": "text", "text": if rect[0] > 0 { &long } else { "" }});
            s.execute("frame.create", &frame).unwrap()["id"].clone()
        });
        s.execute("text.thread", &json!({"from": first, "to": last})).unwrap();
        check(&format!("thread on {spread}"), &said(&s.execute("file.exportPdf", &json!({"pages": "1"})).unwrap()), Some("page 1: "));
        // A frame anchored in text, with room for the anchor and without. Page 2 has no parent page.
        for (field, height, before) in [(true, 60, "Name: "), (false, 60, "Name: "), (false, 14, "Name: \n\n\n\n")] {
            let mut s = session(2);
            let host = json!({"rect": [30, 10, 170, 10 + height], "spread": spread, "content": "text", "text": before});
            let host = s.execute("frame.create", &host).unwrap();
            let inner = json!({"rect": [10, 10, 16, 20], "content": "text", "text": if field { "" } else { &long }});
            let inner = s.execute("frame.create", &inner).unwrap()["id"].clone();
            if field {
                s.execute("form.set", &json!({"ids": [inner], "kind": "textField", "value": long, "multiline": true})).unwrap();
            }
            s.execute("anchored.insert", &json!({"ids": [inner], "story": host["story"], "pos": before.len()})).unwrap();
            s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": null})).unwrap();
            for (pages, on) in [("1-2", Some("page 1: ")), ("1", Some("page 1: ")), ("2", None)] {
                let p = of_pages(Some(pages));
                let got = if field { said(&printed(&mut s, p).1) } else { said(&s.execute("file.exportPdf", &p).unwrap()) };
                let what = format!("anchored on {spread}, field {field}, height {height}, pages {pages}");
                // The host without room reports its own text too.
                if height == 14 && on.is_some() {
                    assert!(got.len() == 2 && got.iter().all(|w| w.starts_with("page 1: ")), "{what}: {got:?}");
                } else {
                    check(&what, &got, on);
                }
            }
        }
    }
}

/// A thread whose last frame is on no sheet of a page is reported there by the frame before it, and text anchored in the cut text
/// of a table cell on the page of that cell.
#[test]
fn cut_text_is_reported_where_the_part_before_it_prints() {
    let long = "A value that is much too long for the field it is in. ".repeat(3);
    let parent = json!({"kind": "parent", "index": 0});
    let exported = |s: &mut Session, pages: &str| s.execute("file.exportPdf", &json!({"pages": pages})).unwrap()["warnings"].clone();
    let starts = |warnings: &Value, with: &str| warnings.as_array().is_some_and(|w| w.len() == 1 && w[0].as_str().unwrap().starts_with(with));

    // From the right page to the left one in a group on the right page; page 1 has no left page beside it.
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 3, "facingPages": true})).unwrap();
    let [first, last] = [[300, 20, 340, 40], [60, 20, 90, 40]].map(|rect| {
        let text = if rect[0] == 300 { &long } else { "" };
        s.execute("frame.create", &json!({"rect": rect, "spread": parent, "content": "text", "text": text})).unwrap()["id"].clone()
    });
    s.execute("text.thread", &json!({"from": first, "to": last})).unwrap();
    s.execute("object.group", &json!({"ids": [first, last]})).unwrap();
    let got = exported(&mut s, "1");
    assert!(starts(&got, "page 1: "), "{got}");

    // From the left page to the right one, apart: page 4 is a left page alone, and the text of page 2 goes on on page 3.
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 4, "facingPages": true})).unwrap();
    let [first, last] = [[20, 20, 60, 40], [300, 20, 330, 40]].map(|rect| {
        let text = if rect[0] == 20 { &long } else { "" };
        s.execute("frame.create", &json!({"rect": rect, "spread": parent, "content": "text", "text": text})).unwrap()["id"].clone()
    });
    s.execute("text.thread", &json!({"from": first, "to": last})).unwrap();
    for (pages, on) in [("4", "page 4: "), ("1-4", "pages 1, 3, 4: ")] {
        let got = exported(&mut s, pages);
        assert!(starts(&got, on), "{pages}: {got}");
    }
    assert_eq!(exported(&mut s, "2"), json!([]), "as on document pages");
    // Cut text that the right frame shows is on no page without that frame.
    let thread = s.doc().unwrap().doc.item(designcraft_doc::ItemId(last.as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.edit(|d, _| {
        let story = d.story_mut(thread).unwrap();
        let whole = 0..story.text.len();
        story.delete(whole);
        story.insert(0, "One\nTwo");
        Ok(Value::Null)
    })
    .unwrap();
    let inner = json!({"rect": [10, 10, 14, 16], "content": "text", "text": long});
    let inner = s.execute("frame.create", &inner).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [inner], "story": thread.0, "pos": 7})).unwrap();
    assert!(starts(&exported(&mut s, "1-4"), "pages 1, 3: "), "{}", exported(&mut s, "1-4"));
    assert_eq!(exported(&mut s, "4"), json!([]), "shown by the right frame");
    // In a table row that neither frame has room for, it is cut wherever the thread ends.
    s.edit(|d, _| {
        let story = d.story_mut(thread).unwrap();
        let object = (*story.objects[0]).clone();
        let whole = 0..story.text.len();
        story.delete(whole);
        let mut table = designcraft_doc::Table::new(1, 6, 1, 0, 0, 30.0);
        table.cells[5].text.insert_object(0, object);
        story.insert_table(0, table);
        Ok(Value::Null)
    })
    .unwrap();
    for (pages, on) in [("4", "page 4: 162 "), ("1-4", "pages 1, 3, 4: 162 ")] {
        let got = exported(&mut s, pages);
        assert!(got.as_array().unwrap().iter().any(|w| w.as_str().unwrap().starts_with(on)), "{pages}: {got}");
    }

    // A page much narrower than its parent page ends before the last column.
    let mut s = session(2);
    let [first, last] = [[10, 20, 40, 40], [140, 20, 170, 40]].map(|rect| {
        let text = if rect[0] == 10 { &long } else { "" };
        s.execute("frame.create", &json!({"rect": rect, "spread": parent, "content": "text", "text": text})).unwrap()["id"].clone()
    });
    s.execute("text.thread", &json!({"from": first, "to": last})).unwrap();
    s.execute("layout.pageSize", &json!({"width": 60, "height": 120, "pages": [2]})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[1].pages[0].width, 60.0);
    let got = exported(&mut s, "2");
    assert!(starts(&got, "page 2: "), "{got}");
    // Also beside a page with a copy of the whole thread.
    s.execute("layout.pages.toSpread", &json!({"page": 2, "spread": 0})).unwrap();
    assert_eq!(s.doc().unwrap().doc.spreads[0].pages[1].width, 60.0);
    let got = exported(&mut s, "2");
    assert!(starts(&got, "page 2: "), "in one spread: {got}");

    // A cell on page 1 with no room for the frame anchored in it, in a thread that goes on to page 3 and fits there.
    let mut s = session(3);
    let [first, last] = [0, 2].map(|spread| {
        let frame = json!({"rect": [20, 20, 160, 100], "spread": spread, "content": "text", "text": ""});
        s.execute("frame.create", &frame).unwrap()
    });
    s.execute("text.thread", &json!({"from": first["id"], "to": last["id"]})).unwrap();
    let first = s.doc().unwrap().doc.item(designcraft_doc::ItemId(first["id"].as_u64().unwrap())).unwrap();
    let id = first.text_frame().unwrap().story;
    let inner = json!({"rect": [10, 10, 16, 20], "content": "text", "text": long});
    let inner = s.execute("frame.create", &inner).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [inner], "story": id.0, "pos": 0})).unwrap();
    s.edit(|d, _| {
        let story = d.story_mut(id).unwrap();
        let object = (*story.objects[0]).clone();
        let whole = 0..story.text.chars().next().unwrap().len_utf8();
        story.delete(whole);
        let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
        table.rows[0].height = 14.0;
        table.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
        table.cells[0].text.insert(0, "One\nTwo\nThree\n");
        let end = table.cells[0].text.len();
        table.cells[0].text.insert_object(end, object);
        story.insert_table(0, table);
        Ok(Value::Null)
    })
    .unwrap();
    let got = exported(&mut s, "1");
    assert!(starts(&got, "page 1: "), "{got}");
    assert_eq!(exported(&mut s, "3"), json!([]), "nothing of the cell is there");
    // As a header row it repeats, with the same cut text, on the pages the table runs on to.
    s.edit(|d, _| {
        let story = d.story_mut(id).unwrap();
        let cell = story.tables.values().next().unwrap().cells[0].clone();
        let whole = 0..story.text.chars().next().unwrap().len_utf8();
        story.delete(whole);
        let mut table = designcraft_doc::Table::new(1, 5, 1, 1, 0, 100.0);
        table.rows[0].height = 14.0;
        table.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
        table.cells[0] = cell;
        story.insert_table(0, table);
        Ok(Value::Null)
    })
    .unwrap();
    for page in ["1", "3"] {
        let got = exported(&mut s, page);
        assert!(starts(&got, &format!("page {page}: ")), "{got}");
    }
}
