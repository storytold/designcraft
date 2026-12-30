//! Preflight profiles: what each rule reports and stops reporting, the objects a check looks at,
//! which profile a document is checked with, and the one it keeps.

use std::sync::Arc;

use designcraft_doc::presets::PresetEntry;
use designcraft_doc::{
    AnchorPosition, AnchoredObject, BlendSpace, CrossRef, Document, ItemId, PageId, ParaFormat, SpreadId, Story, StoryId, StrokeAlign, Table,
};
use designcraft_engine::Session;
use designcraft_engine::cmd::base64_encode;
use designcraft_geom::Affine;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn new(params: Value) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.new", params);
    s
}

fn edit(s: &mut Session, f: impl FnOnce(&mut Document)) {
    s.edit(|d, _| {
        f(d);
        Ok(())
    })
    .unwrap();
}

/// The graphic of `image` as a table cell holds it: at the cell's top left.
fn in_a_cell(d: &Document, image: ItemId) -> designcraft_doc::Graphic {
    let mut graphic = d.item(image).unwrap().graphic().unwrap().clone();
    graphic.xf = graphic.xf.with_translation(Default::default());
    graphic
}

/// Saves a user profile: every rule off but `rules`.
fn profile(s: &mut Session, name: &str, rules: &Value) {
    let mut settings = json!({});
    for rule in run(s, "preflight.rules", json!({})).as_array().unwrap() {
        settings[rule["category"].as_str().unwrap()][rule["id"].as_str().unwrap()]["on"] = json!(false);
    }
    for (category, given) in rules.as_object().unwrap() {
        for (id, set) in given.as_object().unwrap() {
            settings[category][id] = set.clone();
        }
    }
    run(s, "preset.save", json!({"kind": "preflight", "name": name, "settings": settings}));
}

fn issues(s: &mut Session, params: Value) -> Vec<Value> {
    run(s, "preflight.run", params)["issues"].as_array().unwrap().clone()
}

fn kinds(s: &mut Session, params: Value) -> Vec<String> {
    issues(s, params).iter().map(|i| i["kind"].as_str().unwrap().to_owned()).collect()
}

/// Places a grey square image of `pixels` a side, `width` points wide, in a frame of its own.
fn place_image(s: &mut Session, pixels: u32, at: (f64, f64), width: f64) -> ItemId {
    run(s, "selection.set", json!({"ids": []}));
    let png = designcraft_render::Rendered { width: pixels, height: pixels, pixels: vec![200; (pixels * pixels * 4) as usize] }.to_png();
    let placed = run(s, "file.place", json!({"base64": base64_encode(&png), "name": "photo.png", "x": at.0, "y": at.1, "width": width}));
    ItemId(placed["id"].as_u64().unwrap())
}

/// Each rule about the document and its pages reports what breaks it under its category and id,
/// with the profile's severity, and stops when the document or the rule's limit changes.
#[test]
fn document_rules_follow_their_limits_and_severity() {
    type Fix = fn(&mut Document);
    // Category, rule, its parameters, a document that breaks it, and one that doesn't.
    let cases: [(&str, &str, Value, Fix, Fix); 8] = [
        (
            "color",
            "blendSpace",
            json!({"require": "cmyk"}),
            |d| d.settings.blend_space = BlendSpace::Rgb,
            |d| {
                d.settings.blend_space = BlendSpace::Cmyk;
            },
        ),
        ("document", "bleed", json!({"minPt": 9}), |d| d.settings.bleed = [9.0, 9.0, 3.0, 9.0], |d| d.settings.bleed = [9.0; 4]),
        ("document", "slug", json!({"minPt": 20}), |d| d.settings.slug = [20.0, 0.0, 20.0, 20.0], |d| d.settings.slug = [20.0; 4]),
        ("document", "pageCount", json!({"min": 2}), |_| {}, add_page),
        ("document", "pageCount", json!({"parity": "even"}), |_| {}, add_page),
        ("document", "pageSize", json!({"sizes": [{"width": 595, "height": 842}]}), |d| resize(d, 600.0, 842.0), |d| resize(d, 842.0, 595.2)),
        ("document", "pageSize", json!({"orientation": "portrait"}), |d| resize(d, 842.0, 595.0), |d| resize(d, 595.0, 842.0)),
        ("document", "pageSize", json!({"orientation": "landscape"}), |d| resize(d, 595.0, 842.0), |d| resize(d, 500.0, 500.0)),
    ];
    for (category, rule, params, broken, fine) in cases {
        let mut s = new(json!({"width": 595, "height": 842, "pages": 1, "facingPages": false}));
        for severity in ["error", "warning"] {
            let mut set = params.clone();
            set["on"] = json!(true);
            set["severity"] = json!(severity);
            profile(&mut s, "Rule", &json!({category: {rule: set}}));
            edit(&mut s, broken);
            let found = issues(&mut s, json!({"profile": "Rule"}));
            assert_eq!(found.len(), 1, "{rule} {params}: {found:?}");
            assert_eq!([&found[0]["category"], &found[0]["rule"], &found[0]["severity"]], [category, rule, severity]);
        }
        edit(&mut s, fine);
        assert_eq!(issues(&mut s, json!({"profile": "Rule"})), Vec::<Value>::new(), "{rule} {params}");
    }
}

/// Adds a copy of the first page's spread, without items, at the end.
fn add_page(d: &mut Document) {
    let mut spread = (*d.spreads[0]).clone();
    spread.items = Default::default();
    spread.id = SpreadId(d.alloc());
    for page in &mut spread.pages {
        page.id = PageId(d.alloc());
    }
    d.spreads.push(Arc::new(spread));
}

fn resize(d: &mut Document, width: f64, height: f64) {
    for spread in &mut d.spreads {
        for page in &mut Arc::make_mut(spread).pages {
            (page.width, page.height) = (width, height);
        }
    }
}

/// Two spot inks of one colour are one issue, not one for each of them.
#[test]
fn duplicate_spots_are_reported_once() {
    let mut s = new(json!({}));
    let spot = |name: &str| json!({"name": name, "spot": true, "color": {"c": 0, "m": 100, "y": 80, "k": 0}});
    run(&mut s, "swatch.create", spot("Brand"));
    let count = |s: &mut Session| kinds(s, json!({"profile": "[Print Ready]"})).iter().filter(|k| *k == "duplicateSpot").count();
    assert_eq!(count(&mut s), 0);
    run(&mut s, "swatch.create", spot("Logo"));
    assert_eq!(count(&mut s), 1);
    assert!(!kinds(&mut s, json!({"profile": "[Basic]"})).contains(&"duplicateSpot".to_owned()), "[Basic] leaves them out");
    run(&mut s, "swatch.create", json!({"name": "LOGO", "spot": true, "color": {"c": 50, "m": 0, "y": 0, "k": 0}}));
    let names =
        issues(&mut s, json!({"profile": "[Print Ready]"})).iter().filter(|i| i["message"].as_str().unwrap().contains("names differ only")).count();
    assert_eq!(names, 1, "inks alike in name but not in colour are not said to look the same");
}

/// A stroke is measured as it prints: scaled with its object, in the direction scaled down most.
#[test]
fn thin_strokes_are_measured_as_they_print() {
    let mut s = new(json!({}));
    profile(&mut s, "Rule", &json!({"objects": {"strokeWeight": {"on": true, "minPt": 0.25}}}));
    let id = ItemId(run(&mut s, "frame.create", json!({"rect": [100, 20, 110, 30]}))["id"].as_u64().unwrap());
    let mut thin = |weight: f64, xf: Affine| {
        edit(&mut s, |d| {
            let it = d.item_mut(id).unwrap();
            (it.stroke.swatch, it.stroke.weight, it.xf) = ("[Black]".into(), weight, xf);
        });
        !issues(&mut s, json!({"profile": "Rule"})).is_empty()
    };
    assert!(thin(0.2, Affine::IDENTITY));
    assert!(!thin(0.25, Affine::rotate(0.3)), "at the limit");
    assert!(!thin(0.2, Affine::scale(2.0)));
    assert!(thin(1.0, Affine::scale_non_uniform(0.1, 10.0)), "lines across the narrow direction print at a tenth");
    assert!(!thin(0.0, Affine::IDENTITY), "a hairline is asked for as such");
}

/// An object counts wherever it is drawn: in the text of a frame, of a table cell or of a note, in a
/// group there, and in the text of a frame that is itself in text. It is on the page of the frame on
/// the spread, and out of the check with any frame around it. A table cell's graphic counts for the
/// frame that shows the table.
#[test]
fn objects_in_text_are_checked_as_those_on_the_page() {
    type Host = fn(&mut Document, StoryId, AnchoredObject);
    let hosts: [(&str, Host); 3] = [
        ("body", |d, sid, o| d.story_mut(sid).unwrap().insert_object(0, o)),
        ("cell", |d, sid, o| {
            let mut table = Table::new(1, 1, 1, 0, 0, 200.0);
            table.cells[0].text.insert_object(0, o);
            d.story_mut(sid).unwrap().insert_table(0, table);
        }),
        ("note", |d, sid, o| {
            let story = d.story_mut(sid).unwrap();
            story.insert_note(4, "Note", ParaFormat::default());
            Arc::make_mut(&mut story.notes[0]).text.insert_object(0, o);
        }),
    ];
    let rules = json!({"objects": {"strokeWeight": {"on": true, "minPt": 0.25}}, "images": {"highResolution": {"on": true, "maxPpi": 200}}});
    for (host, insert) in hosts {
        let mut s = new(json!({"width": 400, "height": 600, "pages": 2, "facingPages": false}));
        profile(&mut s, "Rule", &rules);
        let text = |s: &mut Session, rect: [f64; 4]| run(s, "frame.create", json!({"spread": 1, "rect": rect, "content": "text", "text": "Body"}));
        let outer = text(&mut s, [50.0, 50.0, 350.0, 350.0]);
        let inner = text(&mut s, [0.0, 0.0, 200.0, 200.0]);
        let image = place_image(&mut s, 400, (10.0, 10.0), 36.0);
        edit(&mut s, |d| {
            let mut take = |id: ItemId| {
                let at = d.find(id).unwrap().spread;
                let item = d.item(id).unwrap().clone();
                d.spread_mut(at).unwrap().items.retain(|i| i.id != id);
                AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 })
            };
            let mut image = take(image);
            (image.item.stroke.swatch, image.item.stroke.weight) = ("[Black]".into(), 0.1);
            let inner_frame = take(ItemId(inner["id"].as_u64().unwrap()));
            insert(d, StoryId(inner["story"].as_u64().unwrap()), image);
            d.story_mut(StoryId(outer["story"].as_u64().unwrap())).unwrap().insert_object(0, inner_frame);
        });
        let mut found = issues(&mut s, json!({"profile": "Rule"}));
        found.sort_by_key(|i| i["kind"].to_string());
        let seen: Vec<_> = found.iter().map(|i| (i["kind"].as_str().unwrap(), i["page"].as_u64())).collect();
        assert_eq!(seen, [("highResolution", Some(1)), ("thinStroke", Some(1))], "{host}: {found:?}");
        edit(&mut s, |d| {
            let story = d.story_mut(StoryId(outer["story"].as_u64().unwrap())).unwrap();
            Arc::make_mut(&mut story.objects[0]).item.nonprinting = true;
        });
        let printing = json!({"profile": "Rule", "includeNonPrinting": false});
        assert_eq!(kinds(&mut s, printing), Vec::<String>::new(), "{host}: in the text of a nonprinting frame");
    }

    let mut s = new(json!({}));
    profile(&mut s, "Rule", &rules);
    let frame = run(&mut s, "frame.create", json!({"rect": [50, 50, 350, 350], "content": "text", "text": "Body"}));
    let image = place_image(&mut s, 400, (60.0, 400.0), 36.0);
    edit(&mut s, |d| {
        let graphic = in_a_cell(d, image);
        d.spreads.iter_mut().for_each(|sp| Arc::make_mut(sp).items.retain(|i| i.id != image));
        let mut table = Table::new(1, 1, 1, 0, 0, 200.0);
        table.cells[0].graphic = Some(graphic);
        d.story_mut(StoryId(frame["story"].as_u64().unwrap())).unwrap().insert_table(0, table);
    });
    let found = issues(&mut s, json!({"profile": "Rule"}));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((&found[0]["kind"], &found[0]["item"]), (&json!("highResolution"), &frame["id"]), "a graphic cell");
}

/// A number given for one check applies as given, beyond the range a profile keeps and whatever the
/// profile's other limits; one that makes no sense is refused, and so is any parameter of the wrong
/// type.
#[test]
fn numbers_given_to_a_check_apply_as_given() {
    let mut s = new(json!({}));
    // 5000 ppi, above every range.
    place_image(&mut s, 500, (72.0, 72.0), 7.2);
    let has = |s: &mut Session, params: Value, kind: &str| kinds(s, params).iter().any(|k| k == kind);
    assert!(has(&mut s, json!({"minPpi": 5001}), "lowResolution"));
    assert!(!has(&mut s, json!({"minPpi": 4999}), "lowResolution"));
    profile(&mut s, "Rule", &json!({"images": {"highResolution": {"on": true}}}));
    let both = kinds(&mut s, json!({"profile": "Rule", "minPpi": 5001}));
    assert_eq!(both, ["lowResolution", "highResolution"], "the profile's own limit still applies");
    assert!(issues(&mut s, json!({"rowLimit": 1_000_000})).len() == issues(&mut s, json!({})).len());
    for bad in [
        json!({"minPpi": -1}),
        json!({"minPpi": "300"}),
        json!({"inkLimit": -1}),
        json!({"rowLimit": -1}),
        json!({"rowLimit": 1.5}),
        json!({"profile": 5}),
        json!({"layers": "some"}),
        json!({"includeNonPrinting": 1}),
        json!({"pages": 3}),
    ] {
        assert!(s.execute("preflight.run", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("preflight.profile", &json!({"name": ["[Basic]"]})).is_err());
}

/// An object against the edge of the page is on it, lines and strokes that reach in included; one
/// clear of the page is on the pasteboard.
#[test]
fn an_object_against_the_page_edge_is_on_the_page() {
    let mut s = new(json!({"width": 400, "height": 600, "facingPages": false}));
    profile(&mut s, "Rule", &json!({"objects": {"strokeWeight": {"on": true, "minPt": 5}}}));
    let id = ItemId(run(&mut s, "frame.create", json!({"rect": [50, 50, 150, 90]}))["id"].as_u64().unwrap());
    let line = |a: (f64, f64), b: (f64, f64)| designcraft_geom::shapes::line(a.into(), b.into());
    let frame = |x0: f64, y0: f64| designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(x0, y0, x0 + 40.0, y0 + 40.0));
    for (path, weight, on, what) in [
        (line((50.0, 0.0), (150.0, 0.0)), 0.1, true, "a line along the top"),
        (line((400.0, 50.0), (400.0, 90.0)), 0.1, true, "a line along the right side"),
        (line((400.0, 600.0), (400.0, 600.0)), 0.1, true, "a point in the corner"),
        (frame(400.0, 50.0), 0.1, true, "a frame that touches the side"),
        (frame(401.0, 50.0), 4.0, true, "a frame whose stroke reaches in"),
        (frame(401.0, 50.0), 0.1, false, "a frame beside the page"),
        (line((50.0, 610.0), (150.0, 610.0)), 4.0, false, "a line below the page"),
    ] {
        edit(&mut s, |d| {
            let it = d.item_mut(id).unwrap();
            (it.path, it.xf) = (path, Affine::IDENTITY);
            (it.stroke.swatch, it.stroke.weight, it.stroke.align) = ("[Black]".into(), weight, StrokeAlign::Center);
        });
        assert_eq!(!issues(&mut s, json!({"profile": "Rule", "pasteboard": false})).is_empty(), on, "{what}");
    }
}

/// A cross-reference is reported once its destination is deleted, at the frame that shows it.
#[test]
fn cross_references_without_a_destination_are_reported() {
    let mut s = new(json!({}));
    profile(&mut s, "Rule", &json!({"text": {"crossReferences": {"on": true}}}));
    let text =
        |s: &mut Session, y: f64, text: &str| run(s, "frame.create", json!({"rect": [72, y, 400, y + 100.0], "content": "text", "text": text}));
    let heading = text(&mut s, 72.0, "Results");
    let refers = text(&mut s, 300.0, "See ");
    run(&mut s, "text.select", json!({"story": refers["story"], "anchor": 4, "focus": 4}));
    run(&mut s, "xref.insert", json!({"paragraph": "Results"}));
    assert_eq!(issues(&mut s, json!({"profile": "Rule"})), Vec::<Value>::new());
    let end = s.doc().unwrap().doc.item(ItemId(heading["id"].as_u64().unwrap())).and_then(|it| it.text_frame()).map(|t| t.story).unwrap();
    let end = s.doc().unwrap().doc.story(end).unwrap().text.len();
    run(&mut s, "text.select", json!({"story": heading["story"], "anchor": 0, "focus": end}));
    run(&mut s, "text.delete", json!({}));
    let found = issues(&mut s, json!({"profile": "Rule"}));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((&found[0]["item"], &found[0]["page"]), (&refers["id"], &json!(0)));
}

/// One in a table cell or a note goes with the frame that shows it: listed for its page only, and
/// not at all on a parent page no page uses.
#[test]
fn a_cross_reference_in_a_cell_or_a_note_goes_with_its_frame() {
    fn unresolved(story: &mut Story) {
        story.insert_xref(0, CrossRef { target: 0, format: String::new(), text: Some("x".into()), page: None });
    }
    fn cell(story: &mut Story, inside: fn(&mut Story)) {
        let mut table = Table::new(1, 2, 2, 0, 0, 200.0);
        inside(&mut table.cells[3].text);
        story.insert_table(0, table);
    }
    fn note(story: &mut Story, inside: fn(&mut Story)) {
        story.insert_note(0, "Note", ParaFormat::default());
        inside(&mut Arc::make_mut(&mut story.notes[0]).text);
    }
    let hosts: [(&str, fn(&mut Story)); 3] =
        [("cell", |s| cell(s, unresolved)), ("note", |s| note(s, unresolved)), ("cell of a note", |s| note(s, |s| cell(s, unresolved)))];
    for (host, put) in hosts {
        let mut s = new(json!({"pages": 2, "facingPages": false}));
        profile(&mut s, "Rule", &json!({"text": {"crossReferences": {"on": true}}}));
        run(&mut s, "layout.parents.new", json!({}));
        let mut check = |spread: Value| {
            let frame = run(&mut s, "frame.create", json!({"spread": spread, "rect": [72, 72, 400, 400], "content": "text", "text": "Body"}));
            edit(&mut s, |d| put(d.story_mut(StoryId(frame["story"].as_u64().unwrap())).unwrap()));
            let found = [json!({}), json!({"pages": "1"}), json!({"pages": "2"})].map(|mut params| {
                params["profile"] = json!("Rule");
                issues(&mut s, params)
            });
            assert!(found[0].iter().all(|i| i["item"] == frame["id"] && i["page"] == 1), "{host}: {found:?}");
            found.map(|issues| issues.len())
        };
        assert_eq!(check(json!({"kind": "parent", "index": 1})), [0, 0, 0], "{host} on an unused parent page");
        assert_eq!(check(json!(1)), [1, 0, 1], "{host}");
    }
}

/// A page is blank when nothing reaches it: not an object that comes over from the facing page,
/// and not a parent page's object, unless the page hides those.
#[test]
fn blank_pages_have_nothing_on_them() {
    let mut s = new(json!({"pages": 3, "facingPages": true, "width": 400, "height": 600}));
    profile(&mut s, "Rule", &json!({"document": {"blankPages": {"on": true}}}));
    let blank = |s: &mut Session| -> Vec<u64> { issues(s, json!({"profile": "Rule"})).iter().map(|i| i["page"].as_u64().unwrap()).collect() };
    assert_eq!(blank(&mut s), [0, 1, 2]);
    // Pages 2 and 3 are one spread: the frame starts on the left page and ends on the right one.
    run(&mut s, "frame.create", json!({"spread": 1, "rect": [300, 100, 500, 200]}));
    assert_eq!(blank(&mut s), [0]);
    run(&mut s, "frame.create", json!({"spread": {"kind": "parent", "index": 0}, "rect": [450, 700, 500, 750]}));
    assert_eq!(blank(&mut s), [0], "an object below the parent page shows on no page");
    edit(&mut s, |d| {
        let mut item = d.spreads[1].items[0].as_ref().clone();
        item.id = ItemId(d.alloc());
        // On the right-hand parent page, which the first page is based on.
        item.xf = Affine::translate((200.0, 0.0));
        Arc::make_mut(&mut d.parents[0]).items.push(Arc::new(item));
    });
    assert_eq!(blank(&mut s), Vec::<u64>::new());
    edit(&mut s, |d| Arc::make_mut(&mut d.spreads[0]).pages[0].show_parent_items = false);
    assert_eq!(blank(&mut s), [0]);
}

/// The options let in, one after the other, objects on nonprinting and hidden layers, nonprinting
/// objects and objects on the pasteboard; a group counts for what is in it, and an issue that
/// names no object is always there.
#[test]
fn the_scope_decides_which_objects_are_checked() {
    let mut s = new(json!({"width": 400, "height": 600, "facingPages": false}));
    let frame = |s: &mut Session, y: f64| {
        ItemId(run(s, "frame.create", json!({"rect": [50, y, 150, y + 40.0], "content": "text", "text": ""}))["id"].as_u64().unwrap())
    };
    let shown = frame(&mut s, 50.0);
    let [on_nonprinting_layer, on_hidden_layer] = ["Guides", "Hidden"].map(|name| {
        run(&mut s, "layer.new", json!({"name": name}));
        frame(&mut s, 100.0)
    });
    let nonprinting = frame(&mut s, 200.0);
    let below_the_page = frame(&mut s, 700.0);
    edit(&mut s, |d| {
        let base = d.item(shown).unwrap().layer;
        for layer in &mut d.layers {
            layer.visible = layer.name != "Hidden";
            layer.printable = layer.name != "Guides";
        }
        for id in [nonprinting, below_the_page] {
            d.item_mut(id).unwrap().layer = base;
        }
    });
    let marker = run(&mut s, "frame.create", json!({"rect": [200, 200, 210, 210]}))["id"].clone();
    edit(&mut s, |d| d.item_mut(ItemId(marker.as_u64().unwrap())).unwrap().layer = d.item(shown).unwrap().layer);
    let group = run(&mut s, "object.group", json!({"ids": [nonprinting.0, marker]}))["id"].as_u64().unwrap();
    edit(&mut s, |d| d.item_mut(ItemId(group)).unwrap().nonprinting = true);
    run(&mut s, "swatch.create", json!({"name": "Screen", "color": [10, 20, 200]}));

    let empty = |found: &[Value]| {
        let mut ids: Vec<u64> = found.iter().filter(|i| i["kind"] == "emptyText").map(|i| i["item"].as_u64().unwrap()).collect();
        ids.sort_unstable();
        ids
    };
    let all = [shown, on_nonprinting_layer, on_hidden_layer, nonprinting, below_the_page].map(|id| id.0);
    assert_eq!(empty(&issues(&mut s, json!({}))), all, "every object until the options say otherwise");
    let mut expected = vec![shown];
    for (params, added) in [
        (json!({"layers": "visibleAndPrintable", "includeNonPrinting": false, "pasteboard": false}), None),
        (json!({"layers": "visible"}), Some(on_nonprinting_layer)),
        (json!({"layers": "all"}), Some(on_hidden_layer)),
        (json!({"includeNonPrinting": true}), Some(nonprinting)),
        (json!({"pasteboard": true}), Some(below_the_page)),
    ] {
        run(&mut s, "preflight.options", params.clone());
        expected.extend(added);
        let found = issues(&mut s, json!({}));
        let mut wanted: Vec<u64> = expected.iter().map(|id| id.0).collect();
        wanted.sort_unstable();
        assert_eq!(empty(&found), wanted, "{params}");
        assert!(found.iter().any(|i| i["kind"] == "rgbColor"), "{params}: an issue without an object stays");
    }
}

/// Opens the active document's bytes as a document of its own, as another machine would.
fn reopen(s: &mut Session) {
    let bytes = run(s, "file.serialize", json!({}))["base64"].clone();
    run(s, "file.openBytes", json!({"name": "Again.designcraft", "base64": bytes}));
}

fn used(s: &mut Session) -> Value {
    run(s, "preflight.profile", json!({}))["name"].clone()
}

/// How a document opens is the options' business and never reaches the file: opened, edited, saved
/// and opened again under either policy, it still has the profile and switch chosen for it.
#[test]
fn opening_a_document_does_not_change_what_it_keeps() {
    let mut s = new(json!({}));
    for name in ["House", "Proof", "Chosen"] {
        profile(&mut s, name, &json!({}));
    }
    run(&mut s, "preflight.options", json!({"workingProfile": "House"}));
    run(&mut s, "preflight.embed", json!({"name": "Proof"}));
    run(&mut s, "preflight.setProfile", json!({"name": "Chosen"}));
    run(&mut s, "preflight.setOn", json!({"on": true}));
    for (on_open, expected) in [("useWorking", "House"), ("useEmbedded", "Proof")] {
        run(&mut s, "preflight.options", json!({"onOpen": on_open, "enableForAll": false}));
        reopen(&mut s);
        assert_eq!(used(&mut s), expected, "{on_open}");
        assert!(!s.doc().unwrap().is_dirty(), "{on_open}: opening is no change");
        run(&mut s, "frame.create", json!({"rect": [10, 10, 50, 50]}));
        reopen(&mut s);
        let kept = &s.doc().unwrap().doc.preflight_state;
        assert_eq!((kept.profile.as_deref(), kept.on), (Some("Chosen"), Some(true)), "{on_open}");
    }
}

/// The working profile is the user's, whatever the document keeps under its name; a profile chosen
/// for the document is the document's own first.
#[test]
fn the_working_profile_is_not_the_documents_copy() {
    let mut s = new(json!({}));
    profile(&mut s, "House", &json!({}));
    run(&mut s, "preflight.options", json!({"workingProfile": "House", "onOpen": "useWorking"}));
    run(&mut s, "preflight.embed", json!({"name": "House"}));
    let source = |s: &mut Session| run(s, "preflight.profile", json!({}))["source"].clone();
    reopen(&mut s);
    assert_eq!(source(&mut s), "user");
    run(&mut s, "preflight.setProfile", json!({"name": "House"}));
    assert_eq!(source(&mut s), "document");
    run(&mut s, "preflight.setProfile", json!({"name": null}));
    assert_eq!(source(&mut s), "user");
}

/// Choosing a profile is no undo step and no unsaved change; a document that never had a choice
/// made writes nothing about it.
#[test]
fn a_choice_is_neither_undone_nor_unsaved() {
    let mut s = new(json!({}));
    run(&mut s, "frame.create", json!({"rect": [10, 10, 50, 50]}));
    reopen(&mut s);
    assert!(s.doc().unwrap().doc.preflight_state.is_empty());
    let steps = s.doc().unwrap().history.undo.len();
    run(&mut s, "preflight.setProfile", json!({"name": "[Print Ready]"}));
    run(&mut s, "preflight.setOn", json!({"on": false}));
    assert_eq!((s.doc().unwrap().is_dirty(), s.doc().unwrap().history.undo.len()), (false, steps));
    run(&mut s, "frame.create", json!({"rect": [10, 10, 50, 50]}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((used(&mut s), s.doc().unwrap().preflight.on), (json!("[Print Ready]"), false));
    run(&mut s, "file.serialize", json!({}));
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.execute("preflight.setProfile", &json!({"name": "Nowhere"})).is_err());
    assert_eq!(used(&mut s), "[Print Ready]");
}

/// A document keeps one profile. It wins over the user's of that name, goes with the file, and is
/// replaced only when asked to be, in one undo step. One this version can't read, which a newer one may
/// have written, is never replaced; removing it makes room.
#[test]
fn a_document_keeps_one_profile() {
    let mut s = new(json!({}));
    for name in ["Proof", "Other"] {
        profile(&mut s, name, &json!({}));
    }
    let held = |s: &Session| -> Vec<String> { s.doc().unwrap().doc.presets.get("preflight").iter().map(|e| e.name.clone()).collect() };
    run(&mut s, "preflight.setProfile", json!({"name": "Proof"}));
    run(&mut s, "preflight.embed", json!({}));
    let e = s.execute("preflight.embed", &json!({"name": "Other"})).unwrap_err().to_string();
    assert!(e.contains("Proof"), "names the one it has: {e}");
    assert!(s.execute("preflight.embed", &json!({"name": "[Basic]", "replace": true})).is_err(), "built-ins are not embedded");
    assert!(s.execute("preset.embed", &json!({"kind": "preflight", "name": "Other"})).is_err(), "nor is a second by the general command");
    assert_eq!(held(&s), ["Proof"]);
    run(&mut s, "preflight.embed", json!({"name": "Other", "replace": true}));
    assert_eq!(held(&s), ["Other"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(held(&s), ["Proof"], "one step");
    let newer = json!({"links": {"missing": {"severity": "notice"}}});
    edit(&mut s, |d| d.presets.0.get_mut("preflight").unwrap()[0].settings = newer.clone());
    for name in ["Other", "Proof"] {
        for (id, params) in
            [("preflight.embed", json!({"name": name, "replace": true})), ("preset.embed", json!({"kind": "preflight", "name": name}))]
        {
            assert!(s.execute(id, &params).is_err(), "{id} {name}");
            assert_eq!(s.doc().unwrap().doc.presets.get("preflight")[0].settings, newer, "{id} {name}");
        }
    }
    let e = s.execute("preflight.embed", &json!({"name": "Other", "replace": true})).unwrap_err().to_string();
    assert!(e.contains("Proof") && e.contains("can't be read"), "says which one and why: {e}");
    run(&mut s, "preflight.unembed", json!({}));
    run(&mut s, "preflight.embed", json!({"name": "Proof"}));
    run(&mut s, "preset.delete", json!({"kind": "preflight", "names": ["Proof"]}));
    reopen(&mut s);
    assert_eq!(run(&mut s, "preflight.profile", json!({}))["source"], "document", "the copy went with the file");
}

/// The profile in use follows the embedded one through its removal, replacement and renaming,
/// whichever command does it, and back through undo and redo, saved in between or not. A profile
/// removed on purpose stays out of use when the user makes one of that name later.
#[test]
fn undo_and_redo_bring_the_profile_in_use_along() {
    for (step, params, after) in [
        ("preflight.unembed", json!({}), "[Basic]"),
        ("preset.unembed", json!({"kind": "preflight", "name": "proof"}), "[Basic]"),
        ("preset.delete", json!({"kind": "preflight", "names": ["Proof"], "source": "document"}), "[Basic]"),
        ("preflight.embed", json!({"name": "Other", "replace": true}), "Other"),
        ("preset.rename", json!({"kind": "preflight", "name": "Proof", "newName": "Final", "source": "document"}), "Final"),
    ] {
        let mut s = new(json!({}));
        for name in ["Proof", "Other"] {
            profile(&mut s, name, &json!({}));
        }
        run(&mut s, "preflight.setProfile", json!({"name": "Proof"}));
        run(&mut s, "preflight.embed", json!({}));
        run(&mut s, "preset.delete", json!({"kind": "preflight", "names": ["Proof"]}));
        run(&mut s, step, params);
        for _ in 0..2 {
            let now = run(&mut s, "preflight.profile", json!({}));
            assert_eq!((&now["name"], &now["missing"]), (&json!(after), &Value::Null), "{step}");
            run(&mut s, "file.serialize", json!({}));
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(used(&mut s), "Proof", "{step}: undone");
            run(&mut s, "edit.redo", json!({}));
        }
        profile(&mut s, "Proof", &json!({}));
        assert_eq!(used(&mut s), after, "{step}: a new profile of the old name");
    }
}

/// The document goes on with its own profile when that is renamed or replaced, also while the user has one of its old name.
#[test]
fn a_renamed_or_replaced_embedded_profile_goes_before_the_users_of_its_old_name() {
    for (step, params, after) in [
        ("preset.rename", json!({"kind": "preflight", "name": "Proof", "newName": "Final", "source": "document"}), "Final"),
        ("preflight.embed", json!({"name": "Other", "replace": true}), "Other"),
    ] {
        let mut s = new(json!({}));
        for name in ["Proof", "Other"] {
            profile(&mut s, name, &json!({}));
        }
        run(&mut s, "preflight.setProfile", json!({"name": "Proof"}));
        run(&mut s, "preflight.embed", json!({}));
        run(&mut s, step, params);
        let now = run(&mut s, "preflight.profile", json!({}));
        assert_eq!((&now["name"], &now["source"]), (&json!(after), &json!("document")), "{step}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(used(&mut s), "Proof", "{step}: undone");
    }
}

/// A chosen profile that is deleted leaves its name in the document: the working profile stands in
/// and the answer says so. A deleted working profile gives way to [Basic].
#[test]
fn a_deleted_profile_falls_back_to_the_working_one() {
    let mut s = new(json!({}));
    for name in ["House", "Gone"] {
        profile(&mut s, name, &json!({}));
    }
    run(&mut s, "preflight.options", json!({"workingProfile": "House"}));
    run(&mut s, "preflight.setProfile", json!({"name": "Gone"}));
    run(&mut s, "preset.rename", json!({"kind": "preflight", "name": "Gone", "newName": "Going"}));
    assert_eq!(used(&mut s), "Going", "a renamed profile stays chosen");
    run(&mut s, "preset.delete", json!({"kind": "preflight", "names": ["Going"]}));
    let now = run(&mut s, "preflight.profile", json!({}));
    assert_eq!((&now["name"], &now["missing"]), (&json!("House"), &json!("Going")));
    run(&mut s, "preset.delete", json!({"kind": "preflight", "names": ["House"]}));
    assert_eq!(used(&mut s), "[Basic]");
    assert_eq!(run(&mut s, "preflight.options", json!({}))["workingProfile"], "[Basic]");
}

/// New documents get a copy of the working profile when the options ask for it, as part of being
/// made: nothing to undo or save.
#[test]
fn new_documents_embed_a_user_working_profile() {
    let mut s = new(json!({}));
    profile(&mut s, "House", &json!({}));
    for (working, kept) in [("[Print Ready]", 0), ("House", 1)] {
        run(&mut s, "preflight.options", json!({"workingProfile": working, "embedWorking": true}));
        run(&mut s, "file.new", json!({}));
        let st = s.doc().unwrap();
        assert_eq!((st.doc.presets.get("preflight").len(), st.is_dirty(), st.history.undo.len()), (kept, false, 0), "{working}");
        assert_eq!(used(&mut s), working);
    }
}

/// A profile file puts values out of range in range, keeps limits that belong together in order
/// and drops what it doesn't know; one with a value of the wrong type is refused whole.
#[test]
fn profile_files_are_clamped_or_refused() {
    let mut s = Session::new();
    let import = |s: &mut Session, fields: Value| {
        let mut file = json!({"format": "preflight", "version": 1});
        file.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        s.execute("preset.import", &json!({"base64": base64_encode(file.to_string().as_bytes()), "name": "P.json", "onConflict": "replace"}))
    };
    let odd = json!({
        "images": {"lowResolution": {"minPpi": 99999}, "highResolution": {"on": true, "maxPpi": 5}},
        "document": {"pageCount": {"min": 30, "max": 4}, "volume": {"on": true}}, "smell": {},
    });
    import(&mut s, odd).unwrap();
    let rules = run(&mut s, "preflight.profile", json!({"name": "P"}))["rules"].clone();
    let table = run(&mut s, "preflight.rules", json!({}));
    let top = table.as_array().unwrap().iter().find(|r| r["id"] == "lowResolution").unwrap()["params"][0]["max"].as_f64();
    let number = |category: &str, rule: &str, id: &str| rules[category][rule][id].as_f64();
    assert_eq!(number("images", "lowResolution", "minPpi"), top);
    assert!(number("images", "highResolution", "maxPpi") >= top);
    assert!(number("document", "pageCount", "max") >= number("document", "pageCount", "min"));
    assert!(rules["document"].get("volume").is_none());

    let screen = json!({"images": {"lowResolution": {"on": false}, "highResolution": {"on": true, "maxPpi": 100}}});
    import(&mut s, screen).unwrap();
    let kept = run(&mut s, "preflight.profile", json!({"name": "P"}))["rules"]["images"]["highResolution"]["maxPpi"].as_f64();
    assert_eq!(kept, Some(100.0), "the lowest resolution is not checked, so it is no bound");

    let before = run(&mut s, "preset.list", json!({"kind": "preflight", "settings": true}));
    for bad in [
        json!({"links": {"missing": {"severity": "fatal"}}}),
        json!({"links": {"missing": {"on": "yes"}}}),
        json!({"links": {"missing": true}}),
        json!({"links": []}),
        json!({"images": {"lowResolution": {"minPpi": "high"}}}),
        json!({"document": {"pageCount": {"min": 1.5}}}),
        json!({"document": {"pageSize": {"sizes": [{"width": 100}]}}}),
        json!({"document": {"pageSize": {"sizes": vec![json!({"width": 100, "height": 100}); 5000]}}}),
        json!({"color": {"blendSpace": {"require": "lab"}}}),
        json!({"description": 4}),
    ] {
        assert!(import(&mut s, bad.clone()).is_err(), "{}", bad.to_string().chars().take(80).collect::<String>());
    }
    assert_eq!(run(&mut s, "preset.list", json!({"kind": "preflight", "settings": true})), before);
}

/// The document's own profile that this version can't read is said to be that, not missing: the user's
/// profile of that name or the working one stands in, and the document keeps it.
#[test]
fn an_embedded_profile_that_cannot_be_read_is_named_as_such() {
    let mut s = new(json!({}));
    let newer = json!({"links": {"missing": {"severity": "notice"}}});
    edit(&mut s, |d| {
        d.presets.0.insert("preflight".into(), vec![PresetEntry { name: "House".into(), settings: newer.clone() }]);
    });
    reopen(&mut s);
    let e = s.execute("preflight.setProfile", &json!({"name": "House"})).unwrap_err().to_string();
    assert!(e.contains("can't be read"), "{e}");
    for name in ["[Basic]", "House"] {
        for now in [run(&mut s, "preflight.profile", json!({})), run(&mut s, "preflight.run", json!({}))["profile"].clone()] {
            assert_eq!((&now["name"], &now["unreadable"], &now["missing"]), (&json!(name), &json!("House"), &Value::Null));
        }
        profile(&mut s, "House", &json!({}));
    }
    reopen(&mut s);
    assert_eq!(s.doc().unwrap().doc.presets.get("preflight")[0].settings, newer);
}

/// Replacing the embedded profile leaves what else an older file carries, unreadable entries too.
#[test]
fn a_replaced_profile_leaves_the_other_entries() {
    let mut s = new(json!({}));
    profile(&mut s, "Mine", &json!({}));
    let entry = |name: &str, settings: Value| PresetEntry { name: name.into(), settings };
    let newer = entry("B", json!({"links": 5}));
    edit(&mut s, |d| {
        d.presets.0.insert("preflight".into(), vec![entry("A", json!({})), newer.clone()]);
    });
    run(&mut s, "preflight.embed", json!({"name": "Mine", "replace": true}));
    let held = s.doc().unwrap().doc.presets.get("preflight");
    assert_eq!((held.len(), held[0].name.as_str(), &held[1]), (2, "Mine", &newer));
}

/// A document made from another is checked as that one is, also when the choice was never saved.
#[test]
fn a_document_made_from_another_takes_its_live_choice() {
    for (id, params) in [("data.merge", json!({})), ("edit.history.newDocument", json!({"index": 0}))] {
        let mut s = new(json!({}));
        run(&mut s, "preflight.options", json!({"onOpen": "useWorking"}));
        let text = run(&mut s, "frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello "}));
        run(&mut s, "data.source.select", json!({"bytes": base64_encode(b"Name\nAda\nGrace\n"), "name": "people.csv"}));
        run(&mut s, "text.select", json!({"story": text["story"], "anchor": 6, "focus": 6}));
        run(&mut s, "data.placeholder.add", json!({"field": "Name"}));
        run(&mut s, "preflight.setProfile", json!({"name": "[Print Ready]"}));
        run(&mut s, "preflight.setOn", json!({"on": false}));
        let template = s.doc().unwrap().uid;
        run(&mut s, id, params);
        assert_ne!(s.doc().unwrap().uid, template, "{id}: a document of its own");
        assert_eq!((used(&mut s), s.doc().unwrap().preflight.on), (json!("[Print Ready]"), false), "{id}");
    }
}

/// Preflight settings a newer version wrote cost neither the other preferences nor the document;
/// the command that sets preferences still refuses them.
#[test]
fn unknown_preflight_settings_lose_only_themselves() {
    let mut s = new(json!({}));
    let mut prefs = serde_json::to_value(&s.prefs).unwrap();
    prefs["scaleStrokes"] = json!(!s.prefs.scale_strokes);
    prefs["preflight"]["onOpen"] = json!("askEachTime");
    prefs["preflight"]["pasteboard"] = json!(!s.prefs.preflight.pasteboard);
    let read: designcraft_engine::Prefs = serde_json::from_value(prefs).unwrap();
    assert_ne!(read.scale_strokes, s.prefs.scale_strokes);
    assert_ne!(read.preflight.pasteboard, s.prefs.preflight.pasteboard, "the options beside it stay");
    assert!(s.execute("prefs.set", &json!({"preflight": {"onOpen": "askEachTime"}})).is_err());
    for limit in [json!(0), json!(10_001), json!(2.5)] {
        assert!(s.execute("prefs.set", &json!({"preflight": {"rowLimit": limit}})).is_err(), "{limit}");
    }
    for limit in [json!(10_000), json!(null)] {
        assert_eq!(run(&mut s, "prefs.set", json!({"preflight": {"rowLimit": limit}}))["preflight"]["rowLimit"], limit);
    }
    let mut prefs = serde_json::to_value(&s.prefs).unwrap();
    prefs["preflight"]["rowLimit"] = json!(0);
    prefs["preflight"]["pasteboard"] = json!(false);
    let read: designcraft_engine::Prefs = serde_json::from_value(prefs).unwrap();
    assert!(!read.preflight.pasteboard, "a file with a limit out of range is read");
    let mut doc = serde_json::to_value(&*s.doc().unwrap().doc).unwrap();
    doc["preflightState"] = json!({"on": "yes", "profile": "House"});
    let state = serde_json::from_value::<Document>(doc).unwrap().preflight_state;
    assert_eq!((state.on, state.profile.as_deref()), (None, Some("House")));
}

/// A save as IDML would leave the embedded profile out, so it asks first.
#[test]
fn an_embedded_profile_counts_as_lost_in_idml() {
    let mut s = new(json!({}));
    let lost = |s: &mut Session| run(s, "file.idmlLosses", json!({}))["presets"].as_u64().unwrap();
    assert_eq!(lost(&mut s), 0);
    profile(&mut s, "Proof", &json!({}));
    run(&mut s, "preflight.embed", json!({"name": "Proof"}));
    assert_eq!(lost(&mut s), 1);
}

/// How many issues of `kind` a check with the profile "Rule" lists.
fn count(s: &mut Session, mut params: Value, kind: &str) -> usize {
    params["profile"] = json!("Rule");
    kinds(s, params).iter().filter(|k| *k == kind).count()
}

/// A frame on `spread` turned into a line from `a` to `b`.
fn line(s: &mut Session, spread: usize, a: (f64, f64), b: (f64, f64), swatch: &str, weight: f64) {
    let id = ItemId(run(s, "frame.create", json!({"spread": spread, "rect": [50, 50, 150, 90]}))["id"].as_u64().unwrap());
    edit(s, |d| {
        let it = d.item_mut(id).unwrap();
        it.xf = designcraft_geom::Affine::IDENTITY;
        it.path = designcraft_geom::shapes::line(a.into(), b.into());
        (it.stroke.swatch, it.stroke.weight) = (swatch.into(), weight);
    });
}

/// Data merge copies a story with its table ids, so the records' tables share one: each still has a graphic
/// of its own on a page of its own.
#[test]
fn the_cell_graphic_of_every_merged_record_is_checked() {
    let mut s = new(json!({"width": 400, "height": 600, "facingPages": false}));
    profile(&mut s, "Rule", &json!({"images": {"highResolution": {"on": true, "maxPpi": 200}}}));
    let text = run(&mut s, "frame.create", json!({"rect": [50, 50, 350, 350], "content": "text", "text": "Hello "}));
    let story = StoryId(text["story"].as_u64().unwrap());
    run(&mut s, "data.source.select", json!({"bytes": base64_encode(b"Name\nAda\nGrace\n"), "name": "people.csv"}));
    run(&mut s, "text.select", json!({"story": story.0, "anchor": 6, "focus": 6}));
    run(&mut s, "data.placeholder.add", json!({"field": "Name"}));
    run(&mut s, "selection.set", json!({"ids": []}));
    let png = designcraft_render::Rendered { width: 400, height: 400, pixels: vec![200; 400 * 400 * 4] }.to_png();
    let placed = run(&mut s, "file.place", json!({"base64": base64_encode(&png), "name": "photo.png", "x": 60, "y": 400, "width": 36}));
    let image = ItemId(placed["id"].as_u64().unwrap());
    edit(&mut s, |d| {
        let graphic = in_a_cell(d, image);
        d.spreads.iter_mut().for_each(|sp| Arc::make_mut(sp).items.retain(|i| i.id != image));
        let mut table = Table::new(d.alloc(), 1, 1, 0, 0, 200.0);
        table.cells[0].graphic = Some(graphic);
        let st = d.story_mut(story).unwrap();
        let end = st.text.len();
        st.insert_table(end, table);
    });
    assert_eq!(count(&mut s, json!({}), "highResolution"), 1, "the template");
    run(&mut s, "data.merge", json!({}));
    assert_eq!(s.doc().unwrap().doc.page_count(), 2);
    assert_eq!(count(&mut s, json!({}), "highResolution"), 2, "one for each record");
    assert_eq!(count(&mut s, json!({"pages": "2"}), "highResolution"), 1, "page 2");
}

/// A line along the top of a spread is on both of its pages.
#[test]
fn a_line_along_the_top_of_a_spread_is_listed_for_both_pages() {
    let mut s = new(json!({"facingPages": true, "pages": 4, "width": 612, "height": 792}));
    profile(&mut s, "Rule", &json!({"objects": {"strokeWeight": {"on": true, "minPt": 5}}}));
    line(&mut s, 1, (0.0, 0.0), (1224.0, 0.0), "[Black]", 4.0);
    let found = ["1", "2", "3", "4"].map(|page| count(&mut s, json!({"pages": page}), "thinStroke"));
    assert_eq!(found, [0, 1, 1, 0]);
}

/// Strokes that reach into the page do so in a group too.
#[test]
fn a_grouped_object_whose_stroke_reaches_the_page_is_in_scope() {
    let mut s = new(json!({"width": 400, "height": 600, "facingPages": false}));
    profile(&mut s, "Rule", &json!({"objects": {"strokeWeight": {"on": true, "minPt": 5}}}));
    for y in [50.0, 150.0] {
        line(&mut s, 0, (401.0, y), (401.0, y + 40.0), "[Black]", 4.0);
    }
    assert_eq!(count(&mut s, json!({"pasteboard": false}), "thinStroke"), 2, "on their own");
    let ids: Vec<u64> = s.doc().unwrap().doc.spreads[0].items.iter().map(|i| i.id.0).collect();
    run(&mut s, "object.group", json!({"ids": ids}));
    assert_eq!(count(&mut s, json!({"pasteboard": false}), "thinStroke"), 2, "grouped");
}

/// One warning per language, on a frame the check looks at if one shows the language, whatever else has text in it and in
/// whichever order it was made. Each cross-reference without a destination is reported on such a frame too.
#[test]
fn a_hyphenation_warning_is_of_text_the_check_looks_at() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Text {
        Frame,
        Cell,
        /// One paragraph that goes on in a second frame.
        Long,
        /// A word too wide for its frame, broken into a second one, with a format change before the break.
        BrokenWord,
        /// A table over two frames, with text in its repeated header row only.
        Header,
    }
    impl Text {
        /// Whether it starts with a cross-reference; in the others that would be in the first frame only.
        fn has_reference(self) -> bool {
            matches!(self, Text::Frame | Text::Cell | Text::Header)
        }
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Place {
        Page,
        Pasteboard,
        UnusedParent,
        /// From the pasteboard to the page.
        IntoPage,
        /// From the left parent page, which no page shows, to the right one.
        IntoShownParent,
    }
    const WORDS: &str = "donaudampfschiff und ein ";
    /// Puts German text in `place`. Returns the frames of it that a check without the pasteboard, and one with it, looks at.
    fn german(s: &mut Session, text: Text, place: Place) -> (Vec<Value>, Vec<Value>) {
        let parent = |index: usize| json!({"kind": "parent", "index": index});
        let long = match text {
            Text::Long => WORDS.repeat(30),
            Text::BrokenWord => "donaudampfschifffahrtsgesellschaft und ein".into(),
            _ => WORDS.to_owned(),
        };
        // The spread and left edge of the first frame.
        let (spread, x) = match place {
            Place::Page => (json!(0), 50),
            Place::Pasteboard | Place::IntoPage => (json!(0), 450),
            Place::UnusedParent => (parent(1), 50),
            Place::IntoShownParent => (parent(0), 50),
        };
        // The table's header and one of its two body rows fit.
        let rect = if text == Text::Header {
            json!([x, 50, x + 300, 102])
        } else if text == Text::BrokenWord {
            json!([x, 50, x + 60, 66])
        } else {
            json!([x, 50, x + 300, 80])
        };
        let typed = if matches!(text, Text::Cell | Text::Header) { "" } else { &long };
        let first = run(s, "frame.create", json!({"spread": spread, "rect": rect, "content": "text", "text": typed}));
        let story = StoryId(first["story"].as_u64().unwrap());
        let german = |story: &mut Story| {
            if text.has_reference() {
                story.insert_xref(0, CrossRef { target: 0, format: String::new(), text: Some("x".into()), page: None });
            }
            story.format_chars(0..story.len(), |f| f.over.language = Some("German".into()));
            story.paras[0].para.hyphenate = Some(true);
        };
        if text == Text::Cell {
            run(s, "text.select", json!({"story": first["story"], "anchor": 0, "focus": 0}));
            run(s, "table.insert", json!({"rows": 1, "cols": 1}));
        }
        edit(s, |d| {
            let story = d.story_mut(story).unwrap();
            if text == Text::Header {
                let mut table = Table::new(1, 2, 1, 1, 0, 200.0);
                for row in &mut table.rows {
                    (row.height, row.mode) = (20.0, designcraft_doc::RowHeightMode::Exactly);
                }
                table.cells[0].text.insert(0, &long);
                german(&mut table.cells[0].text);
                story.insert_table(0, table);
            } else if text == Text::Cell {
                let cell = &mut Arc::make_mut(story.tables.values_mut().next().unwrap()).cells[0].text;
                cell.insert(0, &long);
                german(cell);
            } else {
                german(story);
            }
            if text == Text::BrokenWord {
                story.format_chars(0..3, |f| f.over.tracking = Some(1.0));
            }
        });
        let first = first["id"].clone();
        let next = match place {
            Place::IntoPage => run(s, "frame.create", json!({"spread": 0, "rect": [50, 230, 350, 480], "content": "text", "text": ""})),
            Place::IntoShownParent => {
                run(s, "frame.create", json!({"spread": parent(0), "rect": [450, 50, 750, 480], "content": "text", "text": ""}))
            }
            Place::Page => return (vec![first.clone()], vec![first]),
            Place::Pasteboard => return (vec![], vec![first]),
            Place::UnusedParent => return (vec![], vec![]),
        }["id"]
            .clone();
        run(s, "text.thread", json!({"from": first, "to": next}));
        let all = if place == Place::IntoPage { vec![first, next.clone()] } else { vec![next.clone()] };
        (vec![next], all)
    }
    let kinds = [
        (Text::Frame, Place::Page),
        (Text::Frame, Place::Pasteboard),
        (Text::Frame, Place::UnusedParent),
        (Text::Cell, Place::Page),
        (Text::Cell, Place::Pasteboard),
        (Text::Cell, Place::UnusedParent),
        (Text::Long, Place::IntoPage),
        (Text::Long, Place::IntoShownParent),
        (Text::BrokenWord, Place::IntoPage),
        (Text::BrokenWord, Place::IntoShownParent),
        (Text::Header, Place::IntoPage),
        (Text::Header, Place::IntoShownParent),
    ];
    let alone = kinds.iter().map(|k| vec![*k]);
    let pairs = kinds.iter().flat_map(|a| kinds.iter().filter(move |b| *b != a).map(move |b| vec![*a, *b]));
    for made in alone.chain(pairs) {
        let mut s = new(json!({"pages": 1, "facingPages": true, "width": 400, "height": 500}));
        run(&mut s, "layout.parents.new", json!({}));
        profile(&mut s, "Rule", &json!({"text": {"crossReferences": {"on": true}, "hyphenation": {"on": true}}}));
        let looked_at: Vec<_> = made.iter().map(|(text, place)| (*text, german(&mut s, *text, *place))).collect();
        for pasteboard in [false, true] {
            let texts: Vec<_> = looked_at.iter().map(|(text, (inside, all))| (*text, if pasteboard { all } else { inside })).collect();
            let found = issues(&mut s, json!({"profile": "Rule", "pasteboard": pasteboard}));
            let on = |kind: &str| -> Vec<&Value> { found.iter().filter(|i| i["kind"] == kind).map(|i| &i["item"]).collect() };
            let frames: Vec<&Value> = texts.iter().flat_map(|(_, frames)| frames.iter()).collect();
            let context = format!("{made:?}, pasteboard {pasteboard}, one of {frames:?}: {found:?}");
            let languages = on("hyphenationUnavailable");
            assert!(languages.len() == usize::from(!frames.is_empty()) && languages.iter().all(|i| frames.contains(i)), "{context}");
            let references = on("unresolvedCrossRef");
            let expected: Vec<_> = texts.iter().filter(|(text, frames)| text.has_reference() && !frames.is_empty()).collect();
            assert_eq!(references.len(), expected.len(), "{context}");
            assert!(expected.iter().all(|(_, frames)| references.iter().any(|i| frames.contains(i))), "{context}");
        }
    }
}

#[test]
fn an_issue_in_an_anchored_frame_has_the_page_of_the_frame_that_shows_it() {
    let mut s = new(json!({"pages": 2, "facingPages": false}));
    let on = json!({"on": true});
    profile(&mut s, "Rule", &json!({"text": {"crossReferences": on, "hyphenation": on, "missingGlyphs": on}}));
    let text = "donaudampfschiff und ein \u{10fffd}";
    let mut frame = |rect: Value, text: &str| run(&mut s, "frame.create", json!({"spread": 1, "rect": rect, "content": "text", "text": text}));
    let host = frame(json!([72, 72, 400, 400]), "Body text");
    let held = frame(json!([72, 500, 372, 560]), text);
    run(&mut s, "text.select", json!({"story": held["story"], "anchor": 0, "focus": text.len()}));
    run(&mut s, "type.char", json!({"attrs": {"language": "German"}}));
    run(&mut s, "type.para", json!({"hyphenate": true}));
    edit(&mut s, |d| {
        let gone = CrossRef { target: 0, format: String::new(), text: Some("x".into()), page: None };
        d.story_mut(StoryId(held["story"].as_u64().unwrap())).unwrap().insert_xref(0, gone);
    });
    run(&mut s, "anchored.insert", json!({"ids": [held["id"]], "story": host["story"], "pos": 4}));
    let found = issues(&mut s, json!({"profile": "Rule"}));
    for kind in ["unresolvedCrossRef", "hyphenationUnavailable", "missingGlyphs"] {
        assert!(found.iter().any(|i| i["kind"] == kind), "{kind}: {found:?}");
    }
    assert!(found.iter().all(|i| i["item"] == held["id"] && i["page"] == 1), "{found:?}");
}
