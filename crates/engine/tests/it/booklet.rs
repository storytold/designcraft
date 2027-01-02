//! `file.printBooklet` and its plan `file.bookletPlan`, checked in the plan and in the pages drawn.

use designcraft_engine::Session;
use designcraft_engine::cmd::base64_decode;
use serde_json::{Value, json};

/// A document of `pages` pages of 200 x 300 pt.
fn document(pages: usize, more: Value) -> Session {
    let mut params = json!({"width": 200, "height": 300, "pages": pages, "margins": 0});
    params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let mut s = Session::new();
    s.execute("file.new", &params).unwrap();
    s
}

/// A black box on 1-based page `page`, `x0..x1` from the page's left edge.
fn ink(s: &mut Session, page: usize, x0: f64, x1: f64) {
    let (spread, at) = {
        let doc = &s.doc().unwrap().doc;
        let (si, pi) = doc.page_loc(page - 1).unwrap();
        (si, doc.spreads[si].pages[pi].x)
    };
    let id = s.execute("frame.create", &json!({"spread": spread, "rect": [at + x0, 100, at + x1, 200]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
}

fn plan(s: &mut Session, params: Value) -> Value {
    s.execute("file.bookletPlan", &params).unwrap()
}

fn cells(plan: &Value) -> Value {
    plan["spreads"].as_array().unwrap().iter().map(|sp| sp["cells"].clone()).collect()
}

fn codes(plan: &Value) -> Vec<&str> {
    plan["conflicts"].as_array().unwrap().iter().map(|c| c["code"].as_str().unwrap()).collect()
}

fn refusal(s: &mut Session, params: Value) -> String {
    s.execute("file.printBooklet", &params).expect_err("refused").to_string()
}

/// The booklet's sheets: size in points, and the runs of dark columns at the height of the boxes
/// ([`ink`]), as `(from, to)` in points from the sheet's left edge.
fn sheets(s: &mut Session, params: Value) -> Vec<((f64, f64), Vec<(f64, f64)>)> {
    let r = s.execute("file.printBooklet", &params).unwrap();
    let bytes = base64_decode(r["base64"].as_str().unwrap());
    let sizes = designcraft_render::pdf_page_sizes(&bytes).unwrap();
    assert_eq!(r["sheets"], sizes.len());
    let columns = |(i, (w, h)): (usize, (f64, f64))| {
        let px = designcraft_render::decode_pixmap_page(&bytes, i as u32).unwrap();
        let (pw, ph) = (px.width(), px.height());
        let scale = w / f64::from(pw);
        let dark = |x: u16| {
            let c = px.sample(x, ph / 2);
            c.a > 128 && c.r < 100
        };
        let mut runs: Vec<(f64, f64)> = Vec::new();
        for x in (0..pw).filter(|x| dark(*x)) {
            let at = f64::from(x) * scale;
            match runs.last_mut() {
                Some(run) if at - run.1 < 0.5 => run.1 = at + scale,
                _ => runs.push((at, at + scale)),
            }
        }
        ((w, h), runs)
    };
    sizes.into_iter().enumerate().map(columns).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0
}

/// A booklet holds no form fields: its sheets show the check mark of a check box that is on.
#[test]
fn a_booklet_shows_the_state_of_check_boxes() {
    for (value, marked) in [("", false), ("On", true)] {
        let mut s = document(2, json!({"facingPages": false}));
        let id = s.execute("frame.create", &json!({"rect": [50, 100, 150, 200]})).unwrap()["id"].clone();
        s.execute("form.set", &json!({"ids": [id], "kind": "checkBox", "value": value})).unwrap();
        let drawn = sheets(&mut s, json!({})).iter().any(|(_, runs)| !runs.is_empty());
        assert_eq!(drawn, marked, "{value:?}");
    }
}

#[test]
fn the_plan_is_what_the_booklet_writes() {
    let mut s = document(8, json!({}));
    for page in 1..=8 {
        ink(&mut s, page, 10.0 * page as f64, 10.0 * page as f64 + 5.0);
    }
    let before = s.doc().unwrap().doc.clone();
    for params in [
        json!({}),
        json!({"type": "perfectBound", "signatureSize": 8, "spaceBetween": 30, "creep": -12}),
        json!({"type": "twoUp", "spaceBetween": 7}),
        json!({"type": "threeUpConsecutive", "binding": "right"}),
        json!({"type": "fourUpConsecutive", "paper": "A4"}),
        json!({"creep": 20, "sequence": "even", "reverseOrder": true}),
        json!({"pages": "8; 1-3", "paper": [300, 300], "scaleToFit": false}),
    ] {
        let p = plan(&mut s, params.clone());
        let drawn = sheets(&mut s, params.clone());
        assert_eq!(p["spreads"].as_array().unwrap().len(), drawn.len(), "{params}");
        for (sp, ((w, _), runs)) in p["spreads"].as_array().unwrap().iter().zip(drawn) {
            let part = p["parts"].as_array().unwrap().iter().find(|part| part["part"] == sp["part"]).unwrap();
            assert!(near(part["sheetSize"][0].as_f64().unwrap(), w), "{params}");
            let scale = part["scale"].as_f64().unwrap();
            // Each page's box lies where the plan puts its page.
            let expected: Vec<f64> = sp["cells"]
                .as_array()
                .unwrap()
                .iter()
                .zip(sp["rects"].as_array().unwrap())
                .filter_map(|(cell, rect)| Some(rect[0].as_f64()? + 10.0 * cell.as_f64()? * scale))
                .filter(|x| (0.0..w).contains(x))
                .collect();
            assert_eq!(runs.len(), expected.len(), "{params}: {runs:?} {expected:?}");
            assert!(runs.iter().zip(&expected).all(|(run, x)| near(run.0, *x)), "{params}: {runs:?} {expected:?}");
        }
    }
    assert_eq!(serde_json::to_value(&before).unwrap(), serde_json::to_value(&s.doc().unwrap().doc).unwrap(), "the document is untouched");
}

/// `visible` is what the PDF draws of each page. A sheet side pairs an odd page with an even one, so
/// with only the odd or only the even pages black, the ink on it is one page's.
#[test]
fn the_plan_says_what_is_drawn_of_each_page() {
    for parity in [0usize, 1] {
        let mut s = document(8, json!({}));
        for page in (1..=8).filter(|page| page % 2 == parity) {
            ink(&mut s, page, 0.0, 200.0);
        }
        for params in [
            json!({"creep": -20}),
            json!({"creep": 20, "binding": "right"}),
            json!({"creep": -20, "paper": [300, 300]}),
            json!({"creep": -20, "paper": [300, 300], "scaleToFit": false}),
            // Without margins the pages moved outward are cut, on their own sheet and on a larger paper.
            json!({"creep": 20, "autoMargins": false}),
            json!({"creep": 20, "autoMargins": false, "margins": [5, 5, 5, 5], "paper": [600, 400]}),
            json!({"type": "perfectBound", "signatureSize": 8, "spaceBetween": 30, "creep": -30}),
            json!({"type": "twoUp", "pages": "1-7", "spaceBetween": 7}),
        ] {
            let p = plan(&mut s, params.clone());
            for (sp, ((w, _), runs)) in p["spreads"].as_array().unwrap().iter().zip(sheets(&mut s, params.clone())) {
                let (cells, visible) = (sp["cells"].as_array().unwrap(), sp["visible"].as_array().unwrap());
                assert!(cells.iter().zip(visible).all(|(cell, page)| cell.is_null() == page.is_null()), "{params}");
                let black = cells.iter().zip(visible).find(|(cell, _)| cell.as_u64().is_some_and(|page| page as usize % 2 == parity));
                let Some((_, page)) = black else {
                    assert!(runs.is_empty(), "{params}: {runs:?}");
                    continue;
                };
                let (x, width) = (page[0].as_f64().unwrap(), page[2].as_f64().unwrap());
                let overflows = !sp["overflow"].as_array().unwrap().is_empty();
                assert!(overflows || (x > -0.01 && x + width < w + 0.01), "{params}: {page} is on the sheet");
                assert_eq!(runs.len(), 1, "{params}: {runs:?}");
                assert!(near(runs[0].0, x.max(0.0)) && near(runs[0].1, (x + width).min(w)), "{params}: {runs:?} {page}");
            }
        }
    }
}

#[test]
fn ranges_make_one_or_several_impositions() {
    let mut s = document(28, json!({}));
    s.execute("layout.section", &json!({"page": 11, "startNumber": 1, "prefix": "Sec2"})).unwrap();
    let cover = plan(&mut s, json!({"pages": "1-2, 27-28; 3-26"}));
    assert_eq!(cells(&cover).as_array().unwrap()[..3], [json!([28, 1]), json!([2, 27]), json!([26, 3])]);
    assert_eq!(cover["spreads"].as_array().unwrap().len(), 14);
    assert_eq!(cells(&cover), cells(&plan(&mut s, json!({"pages": ["1-2, 27-28", "", "3-26"]}))));
    assert_eq!(plan(&mut s, json!({"pages": "1-2;;3-4"}))["parts"].as_array().unwrap().len(), 2, "an empty part is skipped");
    assert_eq!(plan(&mut s, json!({"pages": "Sec2:1-Sec2:4", "pageNumbering": "section"}))["parts"][0]["pages"], json!([11, 12, 13, 14]));
    assert_eq!(plan(&mut s, json!({"pages": [16, 3]}))["parts"][0]["pages"], json!([16, 3]));
    for pages in ["30", "7-3"] {
        let whole = refusal(&mut s, json!({"pages": pages}));
        assert!(!whole.contains("part"), "{whole}");
        let second = refusal(&mut s, json!({"pages": format!("1-4; {pages}")}));
        assert!(second.contains("part 2"), "{second}");
    }
    assert_eq!(codes(&plan(&mut s, json!({"pages": ";"}))), ["noPages"]);
    assert!(refusal(&mut s, json!({"pages": ";"})).contains("no pages to impose"));
    assert!(refusal(&mut s, json!({"pages": vec!["1"; 101].join(";")})).contains("too many impositions"));
}

#[test]
fn pages_of_several_sizes_are_refused_only_when_imposed_together() {
    let mut s = document(8, json!({}));
    s.execute("layout.pageSize", &json!({"pages": [5], "width": 250})).unwrap();
    let e = refusal(&mut s, json!({}));
    assert!(e.contains("page 5") && e.contains("250") && e.contains("200"), "{e}");
    let p = plan(&mut s, json!({}));
    assert_eq!(p["conflicts"][0]["level"], "error");
    assert_eq!(codes(&p), ["mixedPageSizes"]);
    let parts = sheets(&mut s, json!({"pages": "1-4; 5"}));
    assert!(near(parts[0].0.0, 400.0) && near(parts[2].0.0, 500.0), "each imposition's sheet follows its pages: {parts:?}");
}

/// Perfect bound pages reach into the gap by the bleed between pages: an object across the spine of
/// two facing pages goes on past each page's edge.
#[test]
fn bleed_between_pages_crosses_into_the_gap() {
    let mut s = document(8, json!({}));
    // Pages 2 and 3 face each other; the box lies 20 pt on page 3 and 6 pt on page 2.
    ink(&mut s, 3, -6.0, 20.0);
    // The box on the printer spread of pages 6 and 3, and on the one of 2 and 7.
    let gap = |s: &mut Session, bleed: f64, creep: f64| {
        let params = json!({"type": "perfectBound", "signatureSize": 8, "spaceBetween": 12, "bleedBetween": bleed, "creep": creep});
        let drawn = sheets(s, params);
        let (on_3, on_2) = (&drawn[2].1, &drawn[1].1);
        assert!(on_3.len() == 1 && on_2.len() == 1, "{drawn:?}");
        (on_3[0].0, on_2[0].1)
    };
    // Page 3 starts at 212 and page 2 ends at 200, with the gap between them.
    for (bleed, from, to) in [(0.0, 212.0, 200.0), (4.0, 208.0, 204.0), (6.0, 206.0, 206.0)] {
        let (start, end) = gap(&mut s, bleed, 0.0);
        assert!(near(start, from) && near(end, to), "{bleed}: {start} {end}");
    }
    // Creep closes the inner sheet's gap: the pages meet in the middle without crossing it.
    assert!(near(gap(&mut s, 6.0, -12.0).0, 206.0));
}

/// Negative creep moves the inner pages of a saddle stitch across the fold: each is cut there, so
/// neither shows on the other's half.
#[test]
fn pages_moved_toward_each_other_stop_at_the_fold() {
    let mut s = document(8, json!({}));
    // On the inner sheet, page 6 is left of the fold at 200 and page 3 right of it; both move 10 pt.
    let inner = json!({"creep": -20});
    ink(&mut s, 6, 170.0, 200.0);
    let left = &sheets(&mut s, inner.clone())[2].1;
    assert!(left.len() == 1 && near(left[0].0, 180.0) && near(left[0].1, 200.0), "{left:?}");
    let mut other = document(8, json!({}));
    ink(&mut other, 3, 0.0, 30.0);
    let right = &sheets(&mut other, inner)[2].1;
    assert!(right.len() == 1 && near(right[0].0, 200.0) && near(right[0].1, 220.0), "{right:?}");
}

/// The marks are in the PDF, in the margins made for them.
#[test]
fn marks_are_drawn_in_the_margins() {
    let mut s = document(4, json!({}));
    let mut margin_ink = |marks: Value| {
        let r = s.execute("file.printBooklet", &json!({"marks": marks, "autoMargins": false, "margins": [40, 40, 40, 40]})).unwrap();
        let px = designcraft_render::decode_pixmap_page(&base64_decode(r["base64"].as_str().unwrap()), 0).unwrap();
        let margin = (40.0 * f64::from(px.width()) / 480.0) as u16;
        let dark = |x: u16, y: u16| px.sample(x, y).a > 128 && px.sample(x, y).r < 100;
        (0..px.height()).map(|y| (0..margin).filter(|x| dark(*x, y)).count()).sum::<usize>()
    };
    assert_eq!(margin_ink(json!(false)), 0);
    assert!(margin_ink(json!({"crop": true, "weight": 2})) > 0);
}

/// An object anchored in the text of one page can lie on the facing one, whose own frames are empty.
#[test]
fn an_anchored_object_on_the_facing_page_keeps_it() {
    let mut s = document(4, json!({}));
    let frame = json!({"spread": 1, "rect": [20, 20, 200, 200], "content": "text", "text": "x"});
    let story = s.execute("frame.create", &frame).unwrap()["story"].clone();
    let object = s.execute("frame.create", &json!({"spread": 1, "rect": [30, 100, 80, 200]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [object]})).unwrap();
    let place = json!({
        "ids": [object], "story": story, "pos": 1, "position": "custom", "xRelative": "pageEdge", "yRelative": "pageEdge",
        "refPoint": 2, "objectPoint": 0, "xOffset": 20, "yOffset": 100
    });
    s.execute("anchored.insert", &place).unwrap();
    let page_3 = json!({"pages": "3", "printBlankPages": false});
    assert!(codes(&plan(&mut s, page_3.clone())).is_empty());
    assert!(!sheets(&mut s, page_3)[0].1.is_empty(), "page 3 shows the object");
}

/// White space that paints keeps its page: rules, boxes, leaders and lines under spaces.
#[test]
fn a_page_of_painted_white_space_is_not_blank() {
    let blank = |text: &str, command: &str, attrs: Value| {
        let mut s = document(1, json!({}));
        let story = s.execute("frame.create", &json!({"rect": [20, 20, 180, 200], "content": "text", "text": text})).unwrap()["story"].clone();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": text.len()})).unwrap();
        s.execute(command, &json!({"attrs": attrs})).unwrap();
        codes(&plan(&mut s, json!({"printBlankPages": false}))) == ["blankPagesDropped", "noPages"]
    };
    for (text, command, attrs) in [
        ("  \t \n ", "type.para", json!({"ruleAbove": {"on": true}})),
        (" ", "type.para", json!({"ruleBelow": {"on": true}})),
        (" ", "type.para", json!({"shadingOn": true})),
        (" ", "type.para", json!({"borderOn": true})),
        ("\t", "type.para", json!({"tabs": [{"position": 100, "leader": "."}]})),
        ("\t", "type.char", json!({"underline": true})),
        ("\t", "type.char", json!({"strikethrough": true})),
    ] {
        assert!(!blank(text, command, attrs.clone()), "{attrs}");
    }
    for (text, command, attrs) in [
        ("  \t \n ", "type.para", json!({"align": "center"})),
        ("   ", "type.para", json!({"tabs": [{"position": 100, "leader": "."}]})),
        ("\t", "type.para", json!({"tabs": [{"position": 100, "leader": " "}]})),
        (" ", "type.para", json!({"shadingOn": true, "shadingNonprinting": true})),
        ("   ", "type.char", json!({"size": 30})),
    ] {
        assert!(blank(text, command, attrs.clone()), "{attrs}");
    }
}

#[test]
fn margins_hold_marks_and_bleed() {
    let mut s = document(8, json!({"bleed": 9}));
    let look = json!({"bleed": true, "marks": {"crop": true, "offset": 12}});
    let with = |more: Value| {
        let mut p = look.clone();
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    let auto = plan(&mut s, look.clone());
    let margins: Vec<f64> = auto["parts"][0]["margins"].as_array().unwrap().iter().map(|m| m.as_f64().unwrap()).collect();
    assert!(margins.iter().all(|m| *m > 12.0), "{margins:?}");
    assert!(near(auto["parts"][0]["sheetSize"][0].as_f64().unwrap(), 400.0 + margins[2] + margins[3]));
    assert!(codes(&auto).is_empty());
    let tight = plan(&mut s, with(json!({"autoMargins": false, "margins": {"top": 4, "bottom": 100, "left": 4}})));
    assert_eq!(codes(&tight), ["marksClipped"; 3], "the bottom has room");
    let bleed_only = plan(&mut s, json!({"bleed": true}));
    assert_eq!(bleed_only["parts"][0]["margins"], json!([9.0, 9.0, 9.0, 9.0]));
    assert_eq!(plan(&mut s, json!({}))["parts"][0]["margins"], json!([0.0, 0.0, 0.0, 0.0]));
}

#[test]
fn a_spread_larger_than_its_paper_is_scaled_or_said_to_overflow() {
    let mut s = document(8, json!({}));
    let fitted = plan(&mut s, json!({"paper": [300, 300], "orientation": "landscape"}));
    assert!(fitted["parts"][0]["scale"].as_f64().unwrap() < 1.0);
    assert_eq!(codes(&fitted), ["spreadScaled"]);
    let cut = plan(&mut s, json!({"paper": [300, 300], "scaleToFit": false}));
    assert_eq!(cut["parts"][0]["scale"], 1.0);
    assert_eq!(codes(&cut), ["spreadOverflow"]);
    assert_eq!(cut["spreads"][0]["overflow"].as_array().unwrap().len(), 2, "left and right of the sheet");
    assert!(codes(&plan(&mut s, json!({"paper": [500, 300]}))).is_empty());
}

#[test]
fn blank_pages_and_blank_sheets_can_be_left_out() {
    let mut s = document(8, json!({}));
    for page in [1, 2, 3, 5, 6, 7, 8] {
        ink(&mut s, page, 20.0, 60.0);
    }
    assert_eq!(cells(&plan(&mut s, json!({})))[3], json!([4, 5]));
    let without = plan(&mut s, json!({"printBlankPages": false}));
    assert_eq!(cells(&without), json!([[null, 1], [2, 8], [7, 3], [5, 6]]));
    assert_eq!(codes(&without), ["blankPagesDropped"]);
    let two = |blank: bool| json!({"type": "perfectBound", "signatureSize": 8, "pages": "1-2", "printBlankSpreads": blank});
    assert_eq!(plan(&mut s, two(true))["spreads"].as_array().unwrap().len(), 4);
    assert_eq!(cells(&plan(&mut s, two(false))), json!([[null, 1], [2, null]]));
    // An imposition of blank pages is skipped; the others keep the numbers they were asked for under.
    let cover = plan(&mut s, json!({"printBlankPages": false, "pages": "4; 1-3"}));
    assert_eq!(codes(&cover), ["blankPagesDropped"]);
    assert_eq!((&cover["parts"][0]["part"], &cover["spreads"][0]["part"]), (&json!(2), &json!(2)));
    assert!(refusal(&mut s, json!({"printBlankPages": false, "pages": "4"})).contains("every page of the range is blank"));
}

#[test]
fn a_negative_gap_is_none() {
    let mut s = document(8, json!({}));
    for kind in ["saddleStitch", "perfectBound", "twoUp", "threeUpConsecutive", "fourUpConsecutive"] {
        for paper in [json!(null), json!("A4")] {
            let with = |space: i32| json!({"type": kind, "spaceBetween": space, "paper": paper});
            assert_eq!(plan(&mut s, with(-12)), plan(&mut s, with(0)), "{kind} on {paper}");
        }
    }
}

#[test]
fn options_that_dont_apply_are_refused_or_said_to_be_ignored() {
    let mut s = document(16, json!({}));
    for (params, says) in [
        (json!({"type": "zigzag"}), "saddleStitch, perfectBound, twoUpConsecutive, threeUpConsecutive, fourUpConsecutive"),
        (json!({"signatureSize": 8}), "doesn't apply to saddleStitch"),
        (json!({"type": "perfectBound", "signatureSize": 6}), "multiple of 4 from 4 to 1024"),
        (json!({"type": "perfectBound", "signatureSize": -4}), "multiple of 4 from 4 to 1024"),
        (json!({"type": "threeUpConsecutive", "creep": 5}), "doesn't apply to threeUpConsecutive"),
        (json!({"bleedBetween": 2}), "doesn't apply to saddleStitch"),
        (json!({"type": "perfectBound", "spaceBetween": 12, "bleedBetween": 7}), "at most half"),
        (json!({"type": "perfectBound", "spaceBetween": 12, "creep": -24}), "at least 24 pt"),
        (json!({"creep": 2000}), "between -1440 and 1440"),
        (json!({"creep": "5"}), "number of points"),
        (json!({"spaceBetween": "5"}), "number of points"),
        (json!({"type": "perfectBound", "spaceBetween": -12, "bleedBetween": 2}), "at most half of `spaceBetween` (0 pt)"),
        (json!({"binding": "up"}), "left, right"),
        (json!({"standard": "x4"}), "doesn't apply to a booklet"),
        (json!({"scaling": "exact"}), "print: true"),
        (json!({"copies": 2}), "print: true"),
        (json!({"margins": {"inside": 3}}), "margins"),
    ] {
        let e = refusal(&mut s, params.clone());
        assert!(e.contains(says), "{params}: {e}");
    }
    assert!(s.execute("file.printBooklet", &json!({"creep": -24})).is_ok(), "saddle stitch needs no gap for creep");
    // Saddle-stitched pages meet at the fold, whatever the gap.
    let gapped = plan(&mut s, json!({"spaceBetween": 18}));
    assert_eq!(codes(&gapped), ["optionIgnored"]);
    assert_eq!(gapped["parts"][0]["sheetSize"], plan(&mut s, json!({}))["parts"][0]["sheetSize"]);
    // A stored setting a booklet can't use is left out; the rest applies.
    let settings = json!({"scaling": "exact", "sequence": "odd"});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings})).unwrap();
    let stored = plan(&mut s, json!({"useDocumentSettings": true}));
    assert_eq!(codes(&stored), ["optionIgnored"]);
    assert!(stored["conflicts"][0]["message"].as_str().unwrap().contains("scaling"));
    assert_eq!(cells(&stored), json!([[16, 1], [14, 3], [12, 5], [10, 7]]), "the front of each sheet");
    for mode in ["rgb", "cmyk"] {
        s.execute("document.outputSettings", &json!({"kind": "print", "settings": {"colorMode": mode}})).unwrap();
        for print in [false, true] {
            let stored = plan(&mut s, json!({"useDocumentSettings": true, "print": print}));
            assert_eq!(codes(&stored), ["optionIgnored"], "{mode} {print}");
            assert!(stored["conflicts"][0]["message"].as_str().unwrap().contains("colorMode"));
            // The mode the booklet leaves out is no conversion beside a destination of its own.
            let output = json!({"destination": designcraft_engine::cmd::DOCUMENT_CMYK});
            let given = plan(&mut s, json!({"useDocumentSettings": true, "print": print, "output": output}));
            assert_eq!(codes(&given), ["optionIgnored", "optionIgnored"], "{mode} {print}: {given}");
        }
    }
}

/// The keys a booklet reads in its own way are its own to judge, also while a stored setting this build refuses is replaced by
/// another key of the job.
#[test]
fn a_booklets_paper_is_not_judged_as_prints() {
    use designcraft_doc::{OutputKind, OutputParams};
    let mut s = document(4, json!({}));
    let stored = json!({"output": {"conversion": "destination", "destination": "Not loaded here"}, "paper": {"size": "letter"}});
    s.edit(|doc, _| {
        doc.settings.output.set(OutputKind::Print, Some(OutputParams(stored.as_object().unwrap().clone())));
        Ok(())
    })
    .unwrap();
    let given = json!({"useDocumentSettings": true, "print": true, "output": {"destination": designcraft_color::cms::SRGB}});
    for (key, own) in [
        ("paper", json!("A4")),
        ("paper", json!([842, 1191])),
        ("orientation", json!("landscape")),
        ("duplex", json!("auto")),
        ("scaleToFit", json!(false)),
    ] {
        let mut p = given.clone();
        p[key] = own;
        let planned = plan(&mut s, p.clone());
        if p["paper"] == "A4" {
            let size = &planned["parts"][0]["sheetSize"];
            assert!(size.to_string().contains("595") && size.to_string().contains("84"), "{planned}");
        }
    }
    // Its wrong values are refused in its own words, and what stays stored is still refused.
    let mut p = given.clone();
    p["paper"] = json!("No such size");
    assert!(refusal(&mut s, p).contains("no paper size `No such size`"));
    assert!(refusal(&mut s, json!({"useDocumentSettings": true, "paper": "A4"})).contains("Not loaded here"));
}

/// A stored setting that nothing accepts any more, or that only printing single pages refuses, doesn't bring a stored
/// colour mode back that the booklet leaves out.
#[test]
fn an_invalid_stored_setting_doesnt_bring_the_stored_color_mode_back() {
    let output = json!({"destination": designcraft_engine::cmd::DOCUMENT_CMYK});
    for (mode, invalid) in [
        ("cmyk", json!({"asBitmap": true})),
        ("cmyk", json!({"colorManagement": {"profile": "Not Installed"}})),
        ("rgb", json!({"colorManagement": {"profile": "Not Installed"}})),
        ("rgb", json!({"sendData": "later"})),
    ] {
        let mut settings = invalid.as_object().unwrap().clone();
        settings.insert("colorMode".into(), json!(mode));
        let mut s = document(4, json!({}));
        // As a file from another version or computer holds them: the command stores no refused settings.
        s.edit(|d, _| {
            d.settings.output.set(designcraft_doc::OutputKind::Print, Some(designcraft_doc::OutputParams(settings.clone())));
            Ok(())
        })
        .unwrap();
        for print in [false, true] {
            let params = json!({"useDocumentSettings": true, "print": print, "output": output});
            let planned = s.execute("file.bookletPlan", &params);
            assert!(planned.is_ok(), "{settings:?} print {print}: {planned:?}");
        }
    }
}

/// The plan refuses what the job would, also a parameter only the job reads.
#[test]
fn the_plan_and_the_job_refuse_the_same_dry_run() {
    let mut s = document(4, json!({}));
    let params = json!({"print": true, "dryRun": "true"});
    let planned = s.execute("file.bookletPlan", &params).expect_err("refused").to_string();
    assert!(planned.contains("dryRun") && refusal(&mut s, params).contains("dryRun"), "{planned}");
    assert!(codes(&plan(&mut s, json!({"print": true, "dryRun": true}))).iter().all(|code| *code != "noPages"));
}
