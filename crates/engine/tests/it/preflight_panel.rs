//! What the Preflight panel shows and the output commands ask of a preflight: the help for each
//! kind of issue, the page range, the row limit, the reports and the `preflight` key.

use designcraft_engine::Session;
use designcraft_engine::cmd::preflight::info::info_of;
use designcraft_engine::preflight_profile::RULES;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A frame of text; `rect` too small for `text` leaves some of it overset.
fn text_frame(s: &mut Session, rect: Value, text: &str) -> Value {
    run(s, "frame.create", json!({"rect": rect, "content": "text", "text": text}))["id"].clone()
}

/// A document with one error (overset text) and one warning (an empty text frame). Returns the
/// overset frame.
fn one_error_one_warning(s: &mut Session) -> Value {
    run(s, "file.new", json!({"pages": 1}));
    text_frame(s, json!([72, 400, 200, 500]), "");
    text_frame(s, json!([72, 72, 200, 100]), &"more words than fit ".repeat(20))
}

/// A folder for one test's files, emptied first.
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("dc-preflight-panel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn every_kind_of_issue_has_its_help() {
    for kind in RULES.iter().flat_map(|r| r.kinds) {
        assert!(info_of(kind).is_some_and(|i| !i.why.is_empty() && !i.fix.is_empty()), "{kind}");
    }
}

#[test]
fn the_preflight_key_warns_about_errors_or_stops_the_output() {
    let mut s = Session::new();
    let overset = one_error_one_warning(&mut s);
    let dir = folder("gate");
    let (pdf, package) = (dir.join("out.pdf"), dir.join("package"));
    let preflight_warnings = |r: &Value| r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().starts_with("Preflight")).count();
    let export = |s: &mut Session, gate: Value| s.execute("file.exportPdf", &json!({"path": pdf.to_string_lossy(), "preflight": gate}));

    assert!(export(&mut s, json!("maybe")).unwrap_err().to_string().contains("off, warn or block"));
    let refused = export(&mut s, json!("block")).unwrap_err().to_string();
    assert!(refused.contains("found 1 error (profile [Basic])"), "{refused}");
    let packed = s.execute("file.package", &json!({"dir": package.to_string_lossy(), "preflight": "block"}));
    assert!(packed.is_err());
    assert!(s.execute("file.print", &json!({"dryRun": true, "preflight": "block"})).is_err());
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "a refused output writes nothing");

    let warned = export(&mut s, json!("warn")).unwrap();
    assert_eq!(preflight_warnings(&warned), 1);
    assert!(warned["warnings"].to_string().contains("Preflight: 1 error, 1 warning (profile [Basic])"), "{warned}");
    assert_eq!(preflight_warnings(&export(&mut s, Value::Null).unwrap()), 0, "no check without the key");

    // Only the warning is left.
    run(&mut s, "selection.set", json!({"ids": [overset]}));
    run(&mut s, "edit.clear", json!({}));
    export(&mut s, json!("block")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The issues of `kind` in a result of `preflight.run`.
fn of_kind(r: &Value, kind: &str) -> Vec<Value> {
    r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == kind).cloned().collect()
}

fn select_text(s: &mut Session, story: &Value, from: usize, to: usize) {
    run(s, "text.select", json!({"story": story, "anchor": from, "focus": to}));
}

/// Text that is not on a page is in none of the other rules: what a frame has no room for, and
/// what a condition hides.
#[test]
fn text_that_does_not_show_is_not_examined() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1}));
    // No font has the last character of the first story, whose end is overset.
    let long = format!("{}\u{F0B00}", "words that do not fit ".repeat(30));
    text_frame(&mut s, json!([72, 72, 200, 100]), &long);
    let shown = "Shown. ";
    let text = format!("{shown}\u{F0B01} in a font nobody has");
    let story = run(&mut s, "frame.create", json!({"rect": [72, 200, 500, 300], "content": "text", "text": text}))["story"].clone();
    select_text(&mut s, &story, shown.len(), text.len());
    run(&mut s, "type.char", json!({"attrs": {"fontFamily": "Not Installed Anywhere", "fill": "[Registration]"}}));
    run(&mut s, "condition.new", json!({"name": "Draft"}));
    run(&mut s, "condition.apply", json!({"name": "Draft"}));

    let kinds = ["missingGlyphs", "missingFont", "registrationUsed"];
    let found = |s: &mut Session| {
        let r = run(s, "preflight.run", json!({"profile": "[Print Ready]"}));
        assert_eq!(of_kind(&r, "overset").len(), 1, "{r}");
        kinds.map(|k| of_kind(&r, k).len())
    };
    assert_eq!(found(&mut s), [1, 1, 1], "the condition is visible");
    run(&mut s, "condition.options", json!({"name": "Draft", "visible": false}));
    assert_eq!(found(&mut s), [0, 0, 0], "the condition is hidden");
}

/// A parent page's text is set anew on each page: what has no room beside the stand-ins for the
/// section markers fits on a page whose markers are empty, so every rule about text looks at it.
#[test]
fn text_that_fits_on_the_pages_of_a_parent_page_is_examined() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1, "facingPages": false}));
    let markers = "\u{E001}".repeat(8);
    let text = format!("{markers} word");
    let parent = json!({"kind": "parent", "index": 0});
    let frame = run(&mut s, "frame.create", json!({"spread": parent, "rect": [72, 72, 192, 90], "content": "text", "text": text}));
    select_text(&mut s, &frame["story"], markers.len() + 1, text.len());
    let word = json!({"fontFamily": "Not Installed Anywhere", "kenten": true, "kentenFill": "[Paper]", "kentenOverprintFill": "on"});
    run(&mut s, "type.char", json!({"attrs": word}));
    let story = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
    let st = s.doc_mut().unwrap();
    let gone = designcraft_doc::CrossRef { target: 0, format: String::new(), text: Some("x".into()), page: None };
    std::sync::Arc::make_mut(&mut st.doc).story_mut(story).unwrap().insert_xref(text.len(), gone);
    st.bump_revision();
    let rules = json!({"text": {"crossReferences": {"on": true}}});
    run(&mut s, "preset.save", json!({"kind": "preflight", "name": "References", "settings": rules}));

    let r = run(&mut s, "preflight.run", json!({"profile": "References"}));
    assert_eq!(of_kind(&r, "overset").len(), 1, "without a page there is no room: {r}");
    assert_eq!(of_kind(&r, "missingFont").len(), 1, "{r}");
    for kind in ["whiteOverprint", "unresolvedCrossRef"] {
        let found = of_kind(&r, kind);
        assert!(found.len() == 1 && found[0]["item"] == frame["id"], "{kind}: {r}");
    }
}

#[test]
fn lost_table_rows_are_named_alike_by_preflight_and_the_export() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1}));
    let story = run(&mut s, "frame.create", json!({"rect": [50, 50, 300, 150], "content": "text", "text": ""}))["story"].clone();
    select_text(&mut s, &story, 0, 0);
    run(&mut s, "table.insert", json!({"rows": 7, "cols": 2}));
    run(&mut s, "table.setRowHeight", json!({"rows": [0, 6], "height": 19, "mode": "atLeast"}));
    let r = run(&mut s, "preflight.run", json!({}));
    let message = of_kind(&r, "overset")[0]["message"].as_str().unwrap().to_owned();
    assert!(message.starts_with("Overset table: ") && message.contains("of 7") && !message.contains("character"), "{message}");
    let r = run(&mut s, "file.exportPdf", json!({}));
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains(&message)), "{message}: {r}");
}

#[test]
fn registration_is_reported_once_per_object_but_for_thin_strokes() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 2, "facingPages": false}));
    let frame = |s: &mut Session, p: Value| run(s, "frame.create", p)["id"].clone();
    let filled = frame(&mut s, json!({"rect": [72, 72, 172, 172]}));
    run(&mut s, "object.fill", json!({"swatch": "[Registration]", "ids": [filled]}));
    let stroked = frame(&mut s, json!({"rect": [72, 200, 172, 300]}));
    run(&mut s, "object.stroke", json!({"swatch": "[Registration]", "weight": 0.25, "ids": [stroked]}));
    let plain = frame(&mut s, json!({"rect": [72, 320, 172, 420]}));
    run(&mut s, "object.fill", json!({"swatch": "[Black]", "ids": [plain]}));
    let text = run(&mut s, "frame.create", json!({"rect": [72, 440, 300, 500], "content": "text", "text": "Marks"}));
    select_text(&mut s, &text["story"], 0, 5);
    run(&mut s, "type.char", json!({"attrs": {"fill": "[Registration]"}}));
    let parent = frame(&mut s, json!({"spread": {"kind": "parent", "index": 0}, "rect": [300, 72, 400, 172]}));
    run(&mut s, "object.fill", json!({"swatch": "[Registration]", "ids": [parent]}));

    let items = |s: &mut Session| {
        let r = run(s, "preflight.run", json!({}));
        let mut ids: Vec<u64> = of_kind(&r, "registrationUsed").iter().map(|i| i["item"].as_u64().unwrap()).collect();
        ids.sort_unstable();
        ids
    };
    let expect = |ids: &[&Value]| {
        let mut ids: Vec<u64> = ids.iter().map(|i| i.as_u64().unwrap()).collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(items(&mut s), expect(&[]), "[Basic] leaves it out");
    let mut with = |name: &str, rule: Value| {
        run(&mut s, "preset.save", json!({"kind": "preflight", "name": name, "settings": {"color": {"registration": rule}}}));
        run(&mut s, "preflight.setProfile", json!({"name": name}));
        items(&mut s)
    };
    assert_eq!(with("Marks", json!({"on": true})), expect(&[&filled, &stroked, &text["id"], &parent]));
    assert_eq!(with("Marks by hand", json!({"on": true, "strokeAllowedUpTo": 0.5})), expect(&[&filled, &text["id"], &parent]));
}

/// The document one case of [`registration_is_found_wherever_it_paints`] changes: a text frame of
/// two columns, a dashed object and a greyscale image.
struct Paint<'a> {
    d: &'a mut designcraft_doc::Document,
    frame: designcraft_doc::ItemId,
    dashed: designcraft_doc::ItemId,
    image: designcraft_doc::ItemId,
    story: designcraft_doc::StoryId,
    /// The swatch to paint with.
    swatch: String,
}

impl Paint<'_> {
    fn chars(&mut self, f: impl Fn(&mut designcraft_doc::CharAttrs, &str)) {
        let swatch = self.swatch.clone();
        let story = self.d.story_mut(self.story).unwrap();
        story.format_chars(0..5, |run| f(&mut run.over, &swatch));
    }
    fn para(&mut self, f: impl FnOnce(&mut designcraft_doc::ParaAttrs, &str)) {
        let swatch = self.swatch.clone();
        f(&mut self.d.story_mut(self.story).unwrap().paras[0].para, &swatch);
    }
    fn dashed(&mut self, f: impl FnOnce(&mut designcraft_doc::Item, &str)) {
        let swatch = self.swatch.clone();
        f(self.d.item_mut(self.dashed).unwrap(), &swatch);
    }
    /// Turns on a drop shadow in the swatch on one level of `item`.
    fn shadow(&mut self, item: designcraft_doc::ItemId, level: designcraft_doc::Level) {
        let it = self.d.item_mut(item).unwrap();
        let mut transparency = it.transparency(level).unwrap();
        transparency.effects.drop_shadow.on = true;
        transparency.effects.drop_shadow.color = self.swatch.clone();
        assert!(it.set_transparency(level, transparency));
    }
    /// Puts a table of two rows and columns, changed by `f`, in the text.
    fn table(&mut self, f: impl FnOnce(&mut designcraft_doc::Table, &str)) {
        let mut table = designcraft_doc::Table::new(1, 2, 2, 0, 0, 100.0);
        f(&mut table, &self.swatch);
        self.d.story_mut(self.story).unwrap().insert_table(0, table);
    }
    fn cell_stroke(&self) -> designcraft_doc::CellStroke {
        designcraft_doc::CellStroke { weight: 2.0, color: self.swatch.clone(), ..Default::default() }
    }
}

/// Each place a swatch name can paint, with what the message says of it.
const PAINTS: &[(&str, &str, fn(&mut Paint))] = &[
    ("fill", "fill", |p| p.dashed(|it, s| it.fill = designcraft_doc::Fill::swatch(s))),
    ("stroke", "stroke", |p| p.dashed(|it, s| it.stroke.swatch = s.into())),
    ("stroke gap", "stroke gap", |p| p.dashed(|it, s| it.stroke.gap_swatch = s.into())),
    ("image", "image color", |p| {
        let fill = designcraft_doc::Fill::swatch(&p.swatch);
        let designcraft_doc::Content::Graphic(g) = &mut p.d.item_mut(p.image).unwrap().content else { panic!("an image") };
        g.fill = fill;
    }),
    ("shadow of the object", "effect color", |p| p.shadow(p.dashed, designcraft_doc::Level::Object)),
    ("shadow of the fill", "effect color", |p| {
        p.dashed(|it, _| it.fill = designcraft_doc::Fill::swatch("[Black]"));
        p.shadow(p.dashed, designcraft_doc::Level::Fill);
    }),
    ("shadow of the stroke", "effect color", |p| p.shadow(p.dashed, designcraft_doc::Level::Stroke)),
    ("shadow of the text", "effect color", |p| p.shadow(p.frame, designcraft_doc::Level::Text)),
    ("shadow of the graphic", "effect color", |p| p.shadow(p.image, designcraft_doc::Level::Graphic)),
    ("bevel shadow", "effect color", |p| {
        p.dashed(|it, s| {
            it.effects.bevel.on = true;
            it.effects.bevel.shadow = s.into();
        });
    }),
    ("column rule", "rule, shading or border", |p| {
        let swatch = p.swatch.clone();
        let options = &mut p.d.item_mut(p.frame).unwrap().text_frame_mut().unwrap().options;
        options.column_rule = true;
        options.column_rule_color = swatch;
    }),
    ("text stroke", "text color", |p| p.chars(|c, s| c.stroke = Some(s.into()))),
    ("underline", "underline or strikethrough", |p| {
        p.chars(|c, s| (c.underline, c.underline_color) = (Some(true), Some(s.into())));
    }),
    ("strikethrough", "underline or strikethrough", |p| {
        p.chars(|c, s| (c.strikethrough, c.strikethrough_color) = (Some(true), Some(s.into())));
    }),
    ("underline of text without ink", "underline or strikethrough", |p| {
        p.chars(|c, s| {
            (c.fill, c.fill_tint, c.underline) = (Some(s.into()), Some(0.0), Some(true));
            (c.underline_color, c.underline_tint) = (Some(s.into()), Some(1.0));
        });
    }),
    ("underlined space", "underline or strikethrough", |p| {
        let swatch = p.swatch.clone();
        p.d.story_mut(p.story).unwrap().format_chars(5..6, |run| (run.over.fill, run.over.underline) = (Some(swatch.clone()), Some(true)));
    }),
    ("underlined text", "text color", |p| p.chars(|c, s| (c.fill, c.underline) = (Some(s.into()), Some(true)))),
    ("ruby", "ruby color", |p| p.chars(|c, s| (c.ruby, c.ruby_fill) = (Some("ruby".into()), Some(s.into())))),
    ("kenten", "kenten color", |p| p.chars(|c, s| (c.kenten, c.kenten_fill) = (Some(true), Some(s.into())))),
    ("rule above", "rule, shading or border", |p| {
        p.para(|a, s| a.rule_above = Some(designcraft_doc::Rule { on: true, weight: 2.0, color: s.into(), ..Default::default() }));
    }),
    ("shading", "rule, shading or border", |p| {
        p.para(|a, s| (a.shading_on, a.shading_color) = (Some(true), Some(s.into())));
    }),
    ("border", "rule, shading or border", |p| p.para(|a, s| (a.border_on, a.border_color) = (Some(true), Some(s.into())))),
    ("bullet style", "text color", |p| {
        let mut style = p.d.styles.character[0].clone();
        (style.name, style.chars.fill) = ("Marks".into(), Some(p.swatch.clone()));
        p.d.styles_mut().character.push(style);
        p.para(|a, _| (a.list_type, a.bullet_char_style) = (Some(designcraft_doc::ListType::Bullets), Some("Marks".into())));
    }),
    ("cell fill", "table cell fill", |p| p.table(|t, s| t.cells[0].fill = s.into())),
    ("alternating fill", "table cell fill", |p| {
        p.table(|t, s| {
            let fills = designcraft_doc::AltFills { first: 1, first_color: s.into(), first_tint: 1.0, next: 1, ..Default::default() };
            t.options.alt_rows = Some(fills);
        });
    }),
    ("cell stroke", "table stroke", |p| {
        let stroke = p.cell_stroke();
        p.table(|t, _| (t.cells[0].strokes, t.cells[0].stroke_defined) = (std::array::from_fn(|_| stroke.clone()), [true; 4]));
    }),
    ("table border", "table stroke", |p| {
        let stroke = p.cell_stroke();
        p.table(|t, _| t.options.border = stroke);
    }),
    ("text of a nested table", "text color", |p| {
        let swatch = p.swatch.clone();
        p.table(|t, _| {
            let mut inner = designcraft_doc::Table::new(2, 1, 1, 0, 0, 40.0);
            inner.cells[0].text.insert(0, "Cell");
            inner.cells[0].text.format_chars(0..4, |run| run.over.fill = Some(swatch.clone()));
            t.cells[0].text.insert_table(0, inner);
        });
    }),
    ("tab leader", "text color", |p| {
        let swatch = p.swatch.clone();
        p.para(|a, _| {
            a.tabs = Some(vec![designcraft_doc::TabStop { position: 150.0, align: Default::default(), leader: ".".into(), align_on: String::new() }]);
        });
        let story = p.d.story_mut(p.story).unwrap();
        story.insert(0, "\t");
        story.format_chars(0..1, |run| run.over.fill = Some(swatch.clone()));
    }),
    ("ruby in the colour of text at 0%", "ruby color", |p| {
        p.chars(|c, s| (c.ruby, c.fill, c.fill_tint, c.ruby_fill_tint) = (Some("ruby".into()), Some(s.into()), Some(0.0), Some(Some(1.0))));
    }),
    ("footnote text", "text color", |p| {
        let swatch = p.swatch.clone();
        let story = p.d.story_mut(p.story).unwrap();
        story.insert_note(5, "Note", designcraft_doc::ParaFormat::default());
        let note = std::sync::Arc::make_mut(&mut story.notes[0]);
        let end = note.text.len();
        note.text.format_chars(0..end, |run| run.over.fill = Some(swatch.clone()));
    }),
    ("footnote rule", "rule, shading or border", |p| {
        p.d.footnote_options.rule.color = p.swatch.clone();
        p.d.story_mut(p.story).unwrap().insert_note(5, "Note", designcraft_doc::ParaFormat::default());
    }),
];

/// The messages of the [Registration] issues once `paint` has changed the document. `swatches` are
/// added to it, and the last one, or [Registration] without any, is painted with.
fn painted(swatches: &[designcraft_doc::color::Swatch], paint: fn(&mut Paint)) -> Vec<String> {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1}));
    let dashed = run(&mut s, "frame.create", json!({"rect": [72, 500, 172, 600]}))["id"].clone();
    run(&mut s, "object.stroke", json!({"swatch": "[Black]", "weight": 4, "type": {"kind": "dashed", "pattern": [6, 6]}, "ids": [dashed]}));
    // Long enough to reach the second column.
    let text = "Words that run on. ".repeat(60);
    let frame = run(&mut s, "frame.create", json!({"rect": [72, 72, 472, 372], "content": "text", "text": text}));
    run(&mut s, "selection.set", json!({"ids": []}));
    let mut grey = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_fn(8, 8, |x, _| image::Luma([x as u8 * 30])).write_to(&mut grey, image::ImageFormat::Png).unwrap();
    let grey = designcraft_engine::cmd::base64_encode(grey.get_ref());
    let image = run(&mut s, "file.place", json!({"base64": grey, "name": "grey.png", "x": 300, "y": 500, "width": 72}))["id"].clone();
    let id = |v: &Value| designcraft_doc::ItemId(v.as_u64().unwrap());
    let st = s.doc_mut().unwrap();
    let d = std::sync::Arc::make_mut(&mut st.doc);
    d.item_mut(id(&frame["id"])).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.swatches.extend(swatches.iter().cloned());
    let swatch = swatches.last().map_or_else(|| "[Registration]".into(), |s| s.name.clone());
    let story = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
    paint(&mut Paint { d, frame: id(&frame["id"]), dashed: id(&dashed), image: id(&image), story, swatch });
    st.bump_revision();
    let r = run(&mut s, "preflight.run", json!({"profile": "[Print Ready]"}));
    of_kind(&r, "registrationUsed").iter().map(|i| i["message"].as_str().unwrap().to_owned()).collect()
}

/// Every place a swatch can paint is looked at, and [Registration] counts through a tint and a
/// gradient stop too.
#[test]
fn registration_is_found_wherever_it_paints() {
    use designcraft_doc::color::{Color, Gradient, GradientStop, Swatch, SwatchValue};
    for (case, part, paint) in PAINTS {
        let found = painted(&[], *paint);
        assert!(found.len() == 1 && found[0].contains(&format!("as the {part} of")), "{case}: {found:?}");
    }
    let swatch = |name: &str, value| Swatch { value, ..Swatch::color(name, Color::BLACK) };
    let tint = swatch("Light marks", SwatchValue::Tint { base: "[Registration]".into(), tint: 0.5 });
    let stop = |name: &str| GradientStop { swatch: Some(name.into()), ..GradientStop::new(1.0, Color::BLACK) };
    let gradient = |name: &str| {
        let gradient = Gradient { stops: vec![GradientStop::new(0.0, Color::WHITE), stop(name)], ..Gradient::default() };
        swatch("Fade", SwatchValue::Gradient { gradient })
    };
    let (_, _, fill) = PAINTS[0];
    assert_eq!(painted(std::slice::from_ref(&tint), fill).len(), 1, "a tint");
    assert_eq!(painted(&[gradient("[Registration]")], fill).len(), 1, "a gradient stop");
    assert_eq!(painted(&[tint, gradient("Light marks")], fill).len(), 1, "a gradient stop in a tint");
    assert!(painted(&[gradient("[Black]")], fill).is_empty(), "a gradient without it");
}

/// A swatch that is named but not painted with is no issue: an effect or a bar that is off, the gap
/// of a solid stroke, a colour in a style nothing uses.
#[test]
fn registration_that_paints_nothing_is_not_reported() {
    let unused: &[(&str, fn(&mut Paint))] = &[
        ("effect off", |p| p.dashed(|it, s| it.effects.drop_shadow.color = s.into())),
        ("shadow of a fill that isn't there", |p| p.shadow(p.dashed, designcraft_doc::Level::Fill)),
        ("no underline", |p| p.chars(|c, s| c.underline_color = Some(s.into()))),
        ("gap of a solid stroke", |p| {
            p.dashed(|it, s| {
                it.stroke.kind = designcraft_doc::StrokeType::Solid;
                it.stroke.gap_swatch = s.into();
            });
        }),
        ("unused style", |p| {
            let mut style = p.d.styles.character[0].clone();
            (style.name, style.chars.fill) = ("Marks".into(), Some(p.swatch.clone()));
            p.d.styles_mut().character.push(style);
        }),
    ];
    for (case, paint) in unused {
        assert_eq!(painted(&[], *paint), Vec::<String>::new(), "{case}");
    }
}

#[test]
fn a_report_has_every_issue_and_the_help_once_per_kind() {
    let mut s = Session::new();
    one_error_one_warning(&mut s);
    for i in 0..30 {
        text_frame(&mut s, json!([300 + i, 72, 320 + i, 100]), "");
    }
    let r = run(&mut s, "preflight.run", json!({"rowLimit": 25}));
    assert_eq!(of_kind(&r, "emptyText").len(), 25);
    assert_eq!(r["capped"], json!([{"kind": "emptyText", "total": 31, "shown": 25}]));
    assert_eq!(r["warnings"], 31, "the counts are of what was found");

    let dir = folder("report");
    let write = |s: &mut Session, name: &str| {
        let path = dir.join(name);
        run(s, "preflight.report", json!({"path": path.to_string_lossy()}));
        std::fs::read(path).unwrap()
    };
    let text = String::from_utf8(write(&mut s, "check.txt")).unwrap();
    assert_eq!(text.matches("Warning, page 1: Empty text frame").count(), 31);
    assert_eq!(text.matches(info_of("emptyText").unwrap().why).count(), 1);
    let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part} in {text}"));
    let order = ["Preflight report", "Profile: [Basic]", "Statistics", "Text (32)", "Overset text (1)", "This report lists"].map(at);
    assert!(order.is_sorted(), "{order:?}");
    assert!(write(&mut s, "check.pdf").starts_with(b"%PDF"));

    let gone = dir.join("no such folder").join("check.txt");
    let e = s.execute("preflight.report", &json!({"path": gone.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("no such folder"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pseudo-random numbers, the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// An object of a generated document with one issue, as the test knows it.
struct Known {
    kind: &'static str,
    item: u64,
    /// The pages it is on: its page, or those that show the parent page it is on. None on the
    /// pasteboard.
    pages: Vec<usize>,
    /// On pages that hide parent objects only.
    hidden_on: Vec<usize>,
    on_parent: bool,
    layer: usize,
    /// Set to nonprinting, or hidden.
    nonprinting: bool,
    pasteboard: bool,
}

/// Page ranges, the scope and the row limit together, against a filter written from the rules
/// alone: over documents with objects on pages, parent pages, hidden and nonprinting layers and
/// the pasteboard.
#[test]
fn page_range_scope_and_row_limit_match_an_independent_filter() {
    const PAGES: usize = 7;
    for seed in 0..12 {
        let mut rnd = Random(seed);
        let mut s = Session::new();
        run(&mut s, "file.new", json!({"pages": PAGES, "facingPages": false, "width": 400, "height": 400}));
        run(&mut s, "layout.parents.new", json!({}));
        let rules = json!({"objects": {"strokeWeight": {"on": true}}, "color": {"registration": {"on": true}}});
        run(&mut s, "preset.save", json!({"kind": "preflight", "name": "With strokes", "settings": rules}));
        run(&mut s, "preflight.setProfile", json!({"name": "With strokes"}));
        let layers = generated_layers(&mut s);
        let mut known = generated_objects(&mut s, &mut rnd, PAGES, &layers);
        generated_parents(&mut s, &mut rnd, &mut known);
        for _ in 0..12 {
            let named: Vec<usize> = (0..PAGES).filter(|_| rnd.one_in(3)).collect();
            let range = named.iter().rev().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
            let layer_scope = rnd.below(3);
            let (nonprinting, pasteboard, limit) = (rnd.one_in(2), rnd.one_in(2), 1 + rnd.below(4));
            let r = run(
                &mut s,
                "preflight.run",
                json!({"pages": range, "rowLimit": limit, "includeNonPrinting": nonprinting, "pasteboard": pasteboard,
                    "layers": (["all", "visible", "visibleAndPrintable"][layer_scope])}),
            );
            // Layer 1 is hidden and layer 2 doesn't print.
            let in_scope = |k: &&Known| {
                // [Registration] counts where it prints, whatever else the scope takes in.
                if k.kind == "registrationUsed" && (k.layer != 0 || k.nonprinting || k.pasteboard || k.pages.is_empty()) {
                    return false;
                }
                (layer_scope == 0 || k.layer != 1)
                    && (layer_scope != 2 || k.layer != 2)
                    && (nonprinting || !k.nonprinting)
                    && (pasteboard || !k.pasteboard)
                    && (!k.on_parent || !k.pages.is_empty() || (nonprinting && !k.hidden_on.is_empty()))
            };
            let on = |k: &&Known| {
                let pages = if k.pages.is_empty() { &k.hidden_on } else { &k.pages };
                named.is_empty() || pages.iter().any(|p| named.contains(p))
            };
            let scoped: Vec<&Known> = known.iter().filter(in_scope).collect();
            let listed: Vec<&Known> = scoped.iter().copied().filter(on).collect();
            let says = format!("seed {seed}, pages {range:?}, {layer_scope} {nonprinting} {pasteboard} {limit}: {r}");
            if !named.is_empty() {
                assert_eq!(r["outOfRange"], scoped.len() - listed.len(), "{says}");
            }
            for kind in ["emptyText", "registrationUsed", "thinStroke"] {
                // By page, objects of parent pages last; the messages are alike, so then by id.
                let mut rows: Vec<(bool, usize, u64)> = listed
                    .iter()
                    .filter(|k| k.kind == kind)
                    .map(|k| (k.on_parent, if k.on_parent { 0 } else { k.pages.first().copied().unwrap_or(0) }, k.item))
                    .collect();
                rows.sort_unstable();
                let capped = r["capped"].as_array().unwrap().iter().find(|c| c["kind"] == kind);
                assert_eq!(capped.map(|c| c["total"].as_u64().unwrap() as usize), (rows.len() > limit).then_some(rows.len()), "{kind}, {says}");
                rows.truncate(limit);
                let mut expected: Vec<u64> = rows.iter().map(|r| r.2).collect();
                let mut got: Vec<u64> = of_kind(&r, kind).iter().map(|i| i["item"].as_u64().unwrap()).collect();
                expected.sort_unstable();
                got.sort_unstable();
                assert_eq!(got, expected, "{kind}, {says}");
            }
        }
    }
}

/// The document's layer, a hidden one and one that doesn't print.
fn generated_layers(s: &mut Session) -> Vec<designcraft_doc::LayerId> {
    run(s, "layer.new", json!({}));
    run(s, "layer.new", json!({}));
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.layers[1].visible = false;
    d.layers[2].printable = false;
    d.layers.iter().map(|l| l.id).collect()
}

/// Empty text frames, thin strokes and objects filled with [Registration] on the pages, the pasteboard and the
/// two parent pages. `pages` of one on a parent page is that parent's index until
/// [`generated_parents`] sets it.
fn generated_objects(s: &mut Session, rnd: &mut Random, pages: usize, layers: &[designcraft_doc::LayerId]) -> Vec<Known> {
    let mut known = Vec::new();
    for n in 0..14 {
        let on_parent = rnd.one_in(3);
        let at = if on_parent { rnd.below(2) } else { rnd.below(pages) };
        let spread = if on_parent { json!({"kind": "parent", "index": at}) } else { json!(at) };
        let pasteboard = !on_parent && rnd.one_in(5);
        let x = if pasteboard { 500 } else { 20 };
        // An empty text frame on a parent page is no issue.
        let kind = ["registrationUsed", "thinStroke", "emptyText"][rnd.below(if on_parent { 2 } else { 3 })];
        let mut p = json!({"spread": spread, "rect": [x, 20 + n * 20, x + 60, 35 + n * 20]});
        if kind == "emptyText" {
            p["content"] = json!("text");
            p["text"] = json!("");
        }
        let id = run(s, "frame.create", p)["id"].as_u64().unwrap();
        match kind {
            "registrationUsed" => run(s, "object.fill", json!({"swatch": "[Registration]", "ids": [id]})),
            "thinStroke" => run(s, "object.stroke", json!({"swatch": "[Black]", "weight": 0.1, "ids": [id]})),
            _ => Value::Null,
        };
        let (layer, nonprinting) = (rnd.below(3), rnd.one_in(4));
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let it = d.item_mut(designcraft_doc::ItemId(id)).unwrap();
        it.layer = layers[layer];
        if rnd.one_in(2) {
            it.hidden = nonprinting;
        } else {
            it.nonprinting = nonprinting;
        }
        known.push(Known { kind, item: id, pages: vec![at], hidden_on: vec![], on_parent, layer, nonprinting, pasteboard });
    }
    known
}

/// Bases each page on a parent page or none and lets some hide the parent objects, in the
/// document and in `known`.
fn generated_parents(s: &mut Session, rnd: &mut Random, known: &mut [Known]) {
    let st = s.doc_mut().unwrap();
    let d = std::sync::Arc::make_mut(&mut st.doc);
    let parents: Vec<_> = d.parents.iter().map(|p| p.id).collect();
    // By parent: the pages that show it and those that hide it.
    let mut based = vec![(vec![], vec![]); parents.len()];
    for (at, sp) in d.spreads.iter_mut().enumerate() {
        let page = &mut std::sync::Arc::make_mut(sp).pages[0];
        let parent = rnd.below(3);
        page.parent = parents.get(parent).copied();
        page.show_parent_items = !rnd.one_in(3);
        if let Some((shown, hidden)) = based.get_mut(parent) {
            if page.show_parent_items { shown.push(at) } else { hidden.push(at) }
        }
    }
    st.bump_revision();
    for k in known.iter_mut().filter(|k| k.on_parent) {
        (k.pages, k.hidden_on) = based[k.pages[0]].clone();
    }
}

/// A table that loses rows says which, whatever header and footer rows repeat: they are on the
/// page and are not among the lost ones. Cut in one frame and over two, after the first body row
/// and before the last.
#[test]
fn lost_table_rows_are_named_with_header_and_footer_rows() {
    const BODY: usize = 5;
    const ROW: f64 = 20.0;
    for (header, footer) in [(0, 0), (1, 0), (0, 1), (2, 1)] {
        for shown in [&[1_usize][..], &[4], &[2, 1], &[2, 2]] {
            let mut s = Session::new();
            run(&mut s, "file.new", json!({"pages": 1, "width": 700, "height": 700}));
            let frames: Vec<Value> = shown
                .iter()
                .enumerate()
                .map(|(i, body)| {
                    let (x, height) = (50 + 300 * i, (header + body + footer) as f64 * ROW + 12.0);
                    run(&mut s, "frame.create", json!({"rect": [x, 50, x + 250, 50.0 + height], "content": "text", "text": ""}))
                })
                .collect();
            let st = s.doc_mut().unwrap();
            let d = std::sync::Arc::make_mut(&mut st.doc);
            let id = |v: &Value| designcraft_doc::ItemId(v["id"].as_u64().unwrap());
            for pair in frames.windows(2) {
                d.thread(id(&pair[0]), id(&pair[1])).unwrap();
            }
            let mut table = designcraft_doc::Table::new(1, BODY, 2, header, footer, 200.0);
            for row in &mut table.rows {
                (row.height, row.mode) = (ROW, designcraft_doc::RowHeightMode::Exactly);
            }
            let story = designcraft_doc::StoryId(frames[0]["story"].as_u64().unwrap());
            d.story_mut(story).unwrap().insert_table(0, table);
            st.bump_revision();

            let (first, last) = (header + shown.iter().sum::<usize>() + 1, header + BODY);
            let rows = header + BODY + footer;
            let lost = if first == last {
                format!("Overset table: row {first} of {rows} does not fit")
            } else {
                format!("Overset table: rows {first} to {last} of {rows} do not fit")
            };
            let case = format!("{header} header, {footer} footer rows, {shown:?} body rows shown");
            let r = run(&mut s, "preflight.run", json!({}));
            assert_eq!(of_kind(&r, "overset")[0]["message"], json!(lost), "{case}");
            let r = run(&mut s, "file.exportPdf", json!({}));
            assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains(&lost)), "{case}: {r}");
        }
    }
}

/// Swatches a crafted file makes of each other: a gradient that names itself in every stop, a ring
/// of them, and layers that all name every swatch of the layer below. The check ends, and still
/// finds the ones that lead to [Registration].
#[test]
fn swatches_made_of_each_other_are_followed_once() {
    use designcraft_doc::color::{Color, Gradient, GradientStop, Swatch, SwatchValue};
    let gradient = |name: &str, stops: &[String]| {
        let stop = |s: &String| GradientStop { swatch: Some(s.clone()), ..GradientStop::new(0.5, Color::BLACK) };
        let gradient = Gradient { stops: stops.iter().map(stop).collect(), ..Gradient::default() };
        Swatch { value: SwatchValue::Gradient { gradient }, ..Swatch::color(name, Color::BLACK) }
    };
    let itself = vec![gradient("Loop", &vec!["Loop".to_owned(); 100])];
    let ring: Vec<Swatch> = (0..50).map(|i| gradient(&format!("Ring {i}"), &vec![format!("Ring {}", (i + 1) % 50); 50])).collect();
    let layer = |n: usize| (0..20).map(|i| format!("Layer {n} {i}")).collect::<Vec<_>>();
    let layers = |bottom: &str| -> Vec<Swatch> {
        let below = |n: usize| if n == 0 { vec![bottom.to_owned()] } else { layer(n - 1) };
        (0..20).flat_map(|n| layer(n).into_iter().map(move |name| (name, n))).map(|(name, n)| gradient(&name, &below(n))).collect()
    };
    let cases = [("itself", itself, 0), ("ring", ring, 0), ("layers", layers("[Black]"), 0), ("layers over it", layers("[Registration]"), 1)];
    for (case, swatches, expected) in cases {
        let (tx, rx) = std::sync::mpsc::channel();
        // A walk that does not end leaves its thread behind instead of the test.
        std::thread::spawn(move || {
            let (_, _, fill) = PAINTS[0];
            let _ = tx.send(painted(&swatches, fill).len());
        });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(30)), Ok(expected), "{case}");
    }
}

/// An object filled with [Registration] at `rect`.
fn marked(s: &mut Session, rect: Value) -> Value {
    let id = run(s, "frame.create", json!({"rect": rect}))["id"].clone();
    run(s, "object.fill", json!({"swatch": "[Registration]", "ids": [id]}));
    id
}

fn registration(s: &mut Session, mut p: Value) -> usize {
    p["profile"] = json!("[Print Ready]");
    of_kind(&run(s, "preflight.run", p), "registrationUsed").len()
}

/// [Registration] is reported where the PDF export paints it, whatever the scope takes in: not on
/// a hidden object or in a hidden group, in a state that doesn't show, on a group itself, on the
/// pasteboard, or at 0%.
#[test]
fn registration_that_the_export_does_not_draw_is_not_reported() {
    let cases: &[(&str, fn(&mut Session))] = &[
        ("hidden", |s| {
            let id = marked(s, json!([72, 72, 172, 172]));
            run(s, "object.hide", json!({"ids": [id]}));
        }),
        ("in a hidden group", |s| {
            let (a, b) = (marked(s, json!([72, 72, 172, 172])), marked(s, json!([200, 72, 300, 172])));
            let group = run(s, "object.group", json!({"ids": [a, b]}))["id"].clone();
            run(s, "object.hide", json!({"ids": [group]}));
        }),
        ("a state that is not shown", |s| {
            let plain = run(s, "frame.create", json!({"rect": [72, 72, 172, 172]}))["id"].clone();
            let marked = marked(s, json!([72, 72, 172, 172]));
            // The active state is the first, the back object.
            run(s, "states.create", json!({"ids": [plain, marked]}));
        }),
        ("a group's own fill", |s| {
            let a = run(s, "frame.create", json!({"rect": [72, 72, 172, 172]}))["id"].clone();
            let b = run(s, "frame.create", json!({"rect": [200, 72, 300, 172]}))["id"].clone();
            let group = run(s, "object.group", json!({"ids": [a, b]}))["id"].clone();
            run(s, "object.fill", json!({"swatch": "[Registration]", "ids": [group]}));
        }),
        ("on the pasteboard", |s| {
            marked(s, json!([900, 72, 1000, 172]));
        }),
        ("beside a parent page", |s| {
            let parent = json!({"kind": "parent", "index": 0});
            let id = run(s, "frame.create", json!({"spread": parent, "rect": [1300, 72, 1400, 172]}))["id"].clone();
            run(s, "object.fill", json!({"swatch": "[Registration]", "ids": [id]}));
        }),
        ("at 0%", |s| {
            let id = marked(s, json!([72, 72, 172, 172]));
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            d.item_mut(designcraft_doc::ItemId(id.as_u64().unwrap())).unwrap().fill.tint = 0.0;
        }),
    ];
    for (case, make) in cases {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({"pages": 1}));
        make(&mut s);
        for (layers, more) in [("visibleAndPrintable", false), ("all", true)] {
            let scope = json!({"layers": layers, "includeNonPrinting": more, "pasteboard": more});
            assert_eq!(registration(&mut s, scope), 0, "{case}, {layers}");
        }
    }
}

/// A parent page's object that only a later, wider page has room for prints there. In a group, with an object that
/// the first page shows, it does too.
#[test]
fn registration_of_a_parent_page_is_found_on_the_page_that_has_room_for_it() {
    for grouped in [false, true] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({"pages": 2, "width": 612, "height": 792, "facingPages": false, "bleed": 0}));
        let parent = json!({"kind": "parent", "index": 0});
        let id = run(&mut s, "frame.create", json!({"spread": parent, "rect": [500, 72, 600, 172]}))["id"].clone();
        run(&mut s, "object.fill", json!({"swatch": "[Registration]", "ids": [id]}));
        if grouped {
            let plain = run(&mut s, "frame.create", json!({"spread": parent, "rect": [50, 72, 150, 172]}))["id"].clone();
            run(&mut s, "object.group", json!({"ids": [plain, id]}));
        }
        assert_eq!(registration(&mut s, json!({})), 1, "both pages show it, grouped: {grouped}");
        run(&mut s, "layout.pageSize", json!({"pages": [1], "width": 300}));
        assert_eq!(registration(&mut s, json!({})), 1, "page 2 still does, grouped: {grouped}");
    }
}

/// The bleed prints, and so does a shadow that falls on the page from an object beside it.
#[test]
fn registration_in_a_shadow_or_the_bleed_is_reported() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1, "width": 612, "height": 792, "bleed": 9}));
    marked(&mut s, json!([-7, 72, -2, 172]));
    assert_eq!(registration(&mut s, json!({})), 1, "the bleed");

    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1, "width": 612, "height": 792, "bleed": 0}));
    let id = run(&mut s, "frame.create", json!({"rect": [-60, 72, -10, 172]}))["id"].clone();
    run(&mut s, "object.fill", json!({"swatch": "[Black]", "ids": [id]}));
    let st = s.doc_mut().unwrap();
    let item = std::sync::Arc::make_mut(&mut st.doc).item_mut(designcraft_doc::ItemId(id.as_u64().unwrap())).unwrap();
    let shadow = &mut item.effects.drop_shadow;
    (shadow.on, shadow.color, shadow.opacity) = (true, "[Registration]".into(), 1.0);
    // The light is at the left, so the shadow falls to the right, 10 pt onto the page.
    (shadow.angle, shadow.global_light, shadow.distance, shadow.size) = (180.0, false, 20.0, 0.0);
    st.bump_revision();
    assert_eq!(registration(&mut s, json!({})), 1, "the shadow");
}

/// An object beside the page prints where its arrowhead, or a shadow or glow of any part of it, reaches the page, and
/// only the color of what reaches it is reported.
#[test]
fn registration_that_reaches_the_page_from_beside_it_is_reported() {
    use designcraft_doc::{Effects, Item, Level};
    const MARKS: &str = "[Registration]";
    /// `it` with `change` made to the effects of its `level`.
    fn with(it: &mut Item, level: Level, change: impl FnOnce(&mut Effects)) {
        let mut transparency = it.transparency(level).unwrap();
        change(&mut transparency.effects);
        assert!(it.set_transparency(level, transparency));
    }
    // The object ends 10 pt from the page; its light is at the left, so a shadow falls toward the page.
    fn shadow(it: &mut Item, level: Level, swatch: &str, distance: f64) {
        with(it, level, |e| {
            let s = &mut e.drop_shadow;
            (s.on, s.color, s.opacity) = (true, swatch.into(), 1.0);
            (s.angle, s.global_light, s.distance, s.size) = (180.0, false, distance, 0.0);
        });
    }
    fn glow(it: &mut Item, swatch: &str, size: f64) {
        with(it, Level::Object, |e| (e.outer_glow.on, e.outer_glow.color, e.outer_glow.size) = (true, swatch.into(), size));
    }
    type Case = (&'static str, Option<&'static str>, fn(&mut Item));
    let cases: &[Case] = &[
        ("no effect", None, |_| {}),
        ("shadow of the fill", Some("effect color"), |it| shadow(it, Level::Fill, MARKS, 20.0)),
        ("shadow of the stroke", Some("effect color"), |it| shadow(it, Level::Stroke, MARKS, 20.0)),
        ("shadow of the text", Some("effect color"), |it| shadow(it, Level::Text, MARKS, 20.0)),
        ("glow", Some("effect color"), |it| glow(it, MARKS, 20.0)),
        ("glow that ends before the page", None, |it| glow(it, MARKS, 2.0)),
        // The fill of the object stays beside the page, whatever its glow does.
        ("black glow around marks", None, |it| {
            it.fill = designcraft_doc::Fill::swatch(MARKS);
            glow(it, "[Black]", 20.0);
        }),
    ];
    let page = |s: &mut Session| run(s, "file.new", json!({"pages": 1, "width": 612, "height": 792, "bleed": 0}));
    for (case, part, change) in cases {
        for grouped in [false, true] {
            let mut s = Session::new();
            page(&mut s);
            let id = run(&mut s, "frame.create", json!({"rect": [-60, 72, -10, 172], "content": "text", "text": "Marks"}))["id"].clone();
            run(&mut s, "object.fill", json!({"swatch": "[Black]", "ids": [id]}));
            run(&mut s, "object.stroke", json!({"swatch": "[Black]", "weight": 1, "ids": [id]}));
            if grouped {
                let other = run(&mut s, "frame.create", json!({"rect": [-120, 72, -80, 172]}))["id"].clone();
                run(&mut s, "object.group", json!({"ids": [id, other]}));
            }
            let st = s.doc_mut().unwrap();
            change(std::sync::Arc::make_mut(&mut st.doc).item_mut(designcraft_doc::ItemId(id.as_u64().unwrap())).unwrap());
            st.bump_revision();
            let found = of_kind(&run(&mut s, "preflight.run", json!({"profile": "[Print Ready]"})), "registrationUsed");
            let said: Vec<String> = found.iter().map(|issue| issue["message"].as_str().unwrap().into()).collect();
            assert_eq!(said.len(), usize::from(part.is_some()), "{case}, grouped {grouped}: {said:?}");
            assert!(part.is_none_or(|part| said[0].contains(part)), "{case}, grouped {grouped}: {said:?}");
        }
    }
    // A line along the page, 10 pt from it: its stroke ends before the page, its arrowhead doesn't.
    for (end, reported) in [("none", 0), ("triangleWide", 1)] {
        let mut s = Session::new();
        page(&mut s);
        let id = run(&mut s, "line.create", json!({"a": [-10, 72], "b": [-10, 172]}))["id"].clone();
        run(&mut s, "object.stroke", json!({"swatch": MARKS, "weight": 8, "end": end, "ids": [id]}));
        assert_eq!(registration(&mut s, json!({})), reported, "{end}");
    }
}

/// Inks entered in fractions that add up to more than the limit are over it, though each rounds down to a whole
/// percentage: 85.5 + 85.5 + 85.5 + 45.5 = 302%.
#[test]
fn an_ink_total_in_fractions_over_the_limit_is_marked() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    run(&mut s, "swatch.create", json!({"name": "Dark", "color": {"c": 85.5, "m": 85.5, "y": 85.5, "k": 45.5}}));
    let id = run(&mut s, "frame.create", json!({"rect": [72, 72, 172, 172]}))["id"].clone();
    run(&mut s, "object.fill", json!({"swatch": "Dark", "ids": [id]}));
    let r = run(&mut s, "ink.separations", json!({"inkLimit": 300}));
    assert!(r["overLimit"]["pixels"].as_u64().unwrap() > 0, "{}", r["overLimit"]);
}

/// An object off the page prints where its stroke reaches the page.
#[test]
fn registration_in_a_stroke_that_reaches_the_page_is_reported() {
    for (weight, reported) in [(4, 0), (12, 1)] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({"pages": 1, "width": 612, "height": 792, "bleed": 0}));
        let id = run(&mut s, "frame.create", json!({"rect": [-60, 72, -4, 172]}))["id"].clone();
        run(&mut s, "object.stroke", json!({"swatch": "[Registration]", "weight": weight, "ids": [id]}));
        assert_eq!(registration(&mut s, json!({})), reported, "{weight} pt");
    }
}

/// An object belongs to each page of its spread that it touches, and its row names one of them.
#[test]
fn an_object_is_listed_for_every_page_it_touches() {
    // On pages 2 and 3, a spread of two 612 pt pages.
    let cases = [([72, 172], "2"), ([700, 800], "3"), ([500, 800], "2 3"), ([400, 700], "2 3")];
    for (x, on) in cases {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({"facingPages": true, "pages": 4, "width": 612, "height": 792}));
        run(&mut s, "frame.create", json!({"spread": 1, "rect": [x[0], 72, x[1], 100], "content": "text", "text": "overflowing words ".repeat(100)}));
        for page in ["1", "2", "3", "4"] {
            let r = run(&mut s, "preflight.run", json!({"pages": page}));
            assert_eq!(of_kind(&r, "overset").len(), usize::from(on.contains(page)), "{x:?}, page {page}: {r}");
        }
    }
}

/// An object anchored in parent page text goes with the parent page: reported when a page shows
/// it, listed for those pages only.
#[test]
fn an_object_anchored_in_parent_page_text_follows_the_parent_page() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 2, "facingPages": false}));
    run(&mut s, "layout.parents.new", json!({}));
    let parent = json!({"kind": "parent", "index": 1});
    let host = run(&mut s, "frame.create", json!({"spread": parent, "rect": [72, 72, 400, 400], "content": "text", "text": "Host"}));
    let id = run(&mut s, "frame.create", json!({"spread": parent, "rect": [420, 72, 440, 92]}))["id"].clone();
    run(&mut s, "object.fill", json!({"swatch": "[Registration]", "ids": [id]}));
    run(&mut s, "anchored.insert", json!({"ids": [id], "story": host["story"], "pos": 0}));
    assert_eq!(registration(&mut s, json!({})), 0, "no page uses the parent page");
    let st = s.doc_mut().unwrap();
    let d = std::sync::Arc::make_mut(&mut st.doc);
    let parent = d.parents[1].id;
    std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0].parent = Some(parent);
    st.bump_revision();
    let r = run(&mut s, "preflight.run", json!({"profile": "[Print Ready]"}));
    let found = of_kind(&r, "registrationUsed");
    assert!(found.len() == 1 && found[0].get("page").is_none(), "{r}");
    assert_eq!([1, 2].map(|page| registration(&mut s, json!({"pages": page.to_string()}))), [0, 1]);
}

/// `preflight` inside `file.package`'s `pdf` is refused before the folder is made; null is none.
#[test]
fn the_preflight_key_is_not_one_of_the_packages_pdf_options() {
    let dir = folder("package-key");
    let out = dir.join("package");
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1}));
    assert!(s.execute("file.package", &json!({"dir": out, "pdf": {"preflight": "warn"}})).is_err());
    assert!(!out.exists());
    run(&mut s, "file.package", json!({"dir": out, "preflight": null, "pdf": {"preflight": null}}));
    assert!(out.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A title with a folder, a line break, direction marks and Arabic gives a whole report and a
/// plain file name. A `path` that is no text is refused, not answered with the bytes.
#[test]
fn a_report_of_an_oddly_named_document_is_whole() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1}));
    text_frame(&mut s, json!([72, 72, 200, 100]), "");
    let title = format!("a/b\n\u{202E}\u{0645}\u{0644}\u{0641} {}", "x".repeat(3000));
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).title = title;
    for format in ["txt", "pdf"] {
        let r = run(&mut s, "preflight.report", json!({"format": format}));
        assert!(!r["base64"].as_str().unwrap().is_empty());
        let name = r["fileName"].as_str().unwrap();
        assert!(!name.contains(['/', '\n']), "{name:?}");
    }
    assert!(s.execute("preflight.report", &json!({"path": 5})).is_err());
}

/// Page numbers and section markers give each page its own room for the text of a parent page.
#[test]
fn parent_text_is_examined_as_far_as_a_page_shows_it() {
    use designcraft_doc::story::SECTION_MARKER;
    let filler = "filler ".repeat(200);
    let marked = format!("{SECTION_MARKER} ");
    // The text before the word, the section marker of each page, and whether a page shows the word.
    let cases: [(&str, &[&str], bool); 6] = [
        ("", &["A"], true),
        (&filler, &["A"], false),
        (&marked, &["A"], true),
        (&marked, &[&filler], false),
        (&marked, &[&filler, "A"], true),
        (&marked, &["A", &filler], true),
    ];
    for (before, markers, shown) in cases {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({"pages": markers.len(), "facingPages": false}));
        for (i, marker) in markers.iter().enumerate() {
            run(&mut s, "layout.section", json!({"page": i + 1, "marker": marker}));
        }
        let text = format!("{before}word");
        let parent = json!({"kind": "parent", "index": 0});
        let frame = run(&mut s, "frame.create", json!({"spread": parent, "rect": [72, 72, 192, 90], "content": "text", "text": text}));
        select_text(&mut s, &frame["story"], before.len(), text.len());
        run(&mut s, "type.char", json!({"attrs": {"kenten": true, "kentenFill": "[Paper]", "kentenOverprintFill": "on"}}));
        let r = run(&mut s, "preflight.run", json!({}));
        assert_eq!(of_kind(&r, "whiteOverprint").len(), usize::from(shown), "{markers:?}: {r}");
    }
}
