//! Separations, the proof, Simulate Overprint and film through `file.print`, and which plates a
//! page prints against a separate model.

use craft_prepress::{Alternate, Ink, InkSet, Spot};
use designcraft_color::swatch::{ColorType, Swatch, SwatchValue};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, OutputKind};
use designcraft_pdf::page_sheets;
use serde_json::{Value, json};

use super::super::run::{print_with, print_within};
use super::plates::PagePlates;
use super::{Film, Separation, page_resolution};
use crate::Session;
use crate::cmd::export::{effective_params, options_for};

/// Page size in points.
const PAGE: (f64, f64) = (180.0, 120.0);

/// A session with `pages` single pages and a spot ink Gold.
fn session(pages: usize) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": PAGE.0, "height": PAGE.1, "pages": pages, "facingPages": false})).unwrap();
    swatch(&mut s, "Gold", [0, 20, 80, 10], true);
    s
}

fn swatch(s: &mut Session, name: &str, [c, m, y, k]: [u8; 4], spot: bool) {
    s.execute("swatch.create", &json!({"name": name, "spot": spot, "color": {"c": c, "m": m, "y": y, "k": k}})).unwrap();
}

/// A rectangle on page 1 filled with `swatch`.
fn fill(s: &mut Session, rect: [f64; 4], swatch: &str) -> Value {
    let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": swatch, "ids": [id]})).unwrap();
    id
}

const CYAN: (f64, f64) = (30.0, 30.0);
const BLACK: (f64, f64) = (90.0, 30.0);
const GOLD: (f64, f64) = (30.0, 90.0);
const MAGENTA: (f64, f64) = (90.0, 90.0);
const PAPER: (f64, f64) = (150.0, 60.0);

/// Cyan, black, Gold and a magenta tint, each on a square of its own around its point; no yellow.
fn four_inks() -> Session {
    four_inks_and(0)
}

/// [`four_inks`] with `more` empty pages after it.
fn four_inks_and(more: usize) -> Session {
    let mut s = session(1 + more);
    swatch(&mut s, "C", [100, 0, 0, 0], false);
    swatch(&mut s, "K", [0, 0, 0, 100], false);
    swatch(&mut s, "M40", [0, 40, 0, 0], false);
    for ((x, y), name) in [(CYAN, "C"), (BLACK, "K"), (GOLD, "Gold"), (MAGENTA, "M40")] {
        fill(&mut s, [x - 20.0, y - 20.0, x + 20.0, y + 20.0], name);
    }
    s
}

/// The PDF a job with `params` sends, and its result.
fn printed(s: &mut Session, params: Value) -> (Vec<u8>, Value) {
    let mut sent = Vec::new();
    let result = print_with(s, &params, |pdf, _| {
        sent.push(pdf.to_vec());
        Ok(String::new())
    })
    .unwrap();
    assert_eq!(sent.len(), 1, "{result}");
    (sent.remove(0), result)
}

fn refusal(s: &mut Session, params: Value) -> String {
    print_with(s, &params, |_, _| panic!("sent")).expect_err(&params.to_string()).to_string()
}

/// Page `page` of `pdf` at two pixels a point.
struct Seen(Vec<u8>);

impl Seen {
    fn new(pdf: &[u8], page: usize) -> Self {
        let pages = designcraft_render::PrintPages::open(pdf).unwrap();
        assert_eq!(pages.sizes()[page], PAGE, "a printed page keeps the size of its source");
        Self(pages.render_rgb(page, (PAGE.0 as u32 * 2, PAGE.1 as u32 * 2)).unwrap())
    }

    fn at(&self, (x, y): (f64, f64)) -> [u8; 3] {
        let at = ((y * 2.0) as usize * (PAGE.0 as usize * 2) + (x * 2.0) as usize) * 3;
        [self.0[at], self.0[at + 1], self.0[at + 2]]
    }

    fn dark(&self, at: (f64, f64)) -> bool {
        self.at(at).iter().all(|v| *v < 60)
    }

    fn paper(&self, at: (f64, f64)) -> bool {
        self.at(at).iter().all(|v| *v > 250)
    }
}

/// The inks of page `page` of `result`'s plates.
fn plates(result: &Value, page: usize) -> Vec<&str> {
    result["separations"]["pages"][page]["plates"].as_array().unwrap().iter().map(|plate| plate["ink"].as_str().unwrap()).collect()
}

fn mentions(result: &Value, text: &str) -> bool {
    result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains(text))
}

/// Color bars print on the plates of their own inks and make a plate of an otherwise empty page; registration marks print on
/// every process plate.
#[test]
fn marks_print_on_their_plates() {
    let job = |marks: Value| json!({"colorMode": "separations", "plateResolution": 150, "marks": marks});
    let mut s = session(1);
    assert!(refusal(&mut s, job(json!(false))).contains("no page has ink"));
    let (_, bars) = printed(&mut s, job(json!({"colorBars": true})));
    assert_eq!(plates(&bars, 0), ["Cyan", "Magenta", "Yellow", "Black"]);
    let (_, targets) = printed(&mut s, job(json!({"registration": true})));
    for ink in ["Cyan", "Magenta", "Yellow", "Black"] {
        assert!(plates(&targets, 0).contains(&ink), "{ink}: {targets}");
    }
}

/// S01 to S04.
#[test]
fn each_ink_prints_on_a_grey_page_of_its_own_unless_the_job_or_the_document_leaves_it_out() {
    let mut s = four_inks();
    let before = s.doc().unwrap().doc.clone();
    let job = json!({"colorMode": "separations", "plateResolution": 150});
    let with = |key: &str, value: Value| {
        let mut p = job.clone();
        p[key] = value;
        p
    };
    let (pdf, result) = printed(&mut s, job.clone());
    assert_eq!(plates(&result, 0), ["Cyan", "Magenta", "Black", "Gold"]);
    assert_eq!((&result["pages"], &result["separations"]["pages"][0]["skippedBlank"]), (&json!(4), &json!(1)), "{result}");
    for (page, ink) in [CYAN, MAGENTA, BLACK, GOLD].into_iter().enumerate() {
        let seen = Seen::new(&pdf, page);
        for at in [CYAN, MAGENTA, BLACK, GOLD, PAPER] {
            assert_eq!(seen.paper(at), at != ink, "page {page} at {at:?}: {:?}", seen.at(at));
        }
        assert_eq!(seen.dark(ink), ink != MAGENTA, "a tint is lighter than a solid");
    }

    // A dry run says the same and sends nothing.
    let dry = s.execute("file.print", &with("dryRun", json!(true))).unwrap();
    assert_eq!((&dry["separations"], &dry["submissions"]), (&result["separations"], &json!([])));

    let without_black = printed(&mut s, with("inks", json!([{"ink": "black", "print": false}]))).1;
    assert_eq!(plates(&without_black, 0), ["Cyan", "Magenta", "Gold"]);
    let (pdf, process) = printed(&mut s, with("allSpotsToProcess", json!(true)));
    assert_eq!(plates(&process, 0), ["Cyan", "Magenta", "Yellow", "Black"]);
    assert!(!Seen::new(&pdf, 2).paper(GOLD), "Gold's yellow is on the yellow plate");
    assert_eq!(*s.doc().unwrap().doc, *before, "a job changes nothing in the document");

    s.execute("ink.options", &json!({"ink": "Gold", "print": false})).unwrap();
    assert_eq!(plates(&printed(&mut s, job.clone()).1, 0), ["Cyan", "Magenta", "Black"]);
    assert_eq!(plates(&printed(&mut s, with("inks", json!([{"ink": "Gold", "print": true}]))).1, 0), ["Cyan", "Magenta", "Black", "Gold"]);
    let none: Vec<Value> = ["Cyan", "Magenta", "Yellow", "Black"].map(|ink| json!({"ink": ink, "print": false})).into();
    assert!(refusal(&mut s, with("inks", json!(none))).contains("no page has ink"));
}

/// A spot under an opacity or a soft shadow keeps its plate. The flattener makes a process-colour
/// picture of it, and the job says so.
#[test]
fn a_spot_with_an_effect_stays_on_its_plate_unless_the_job_flattens() {
    let mut s = session(1);
    let sheer = fill(&mut s, [10.0, 10.0, 50.0, 50.0], "Gold");
    s.execute("object.opacity", &json!({"ids": [sheer], "opacity": 0.5})).unwrap();
    let shaded = fill(&mut s, [10.0, 70.0, 50.0, 110.0], "Gold");
    s.execute("object.dropShadow", &json!({"ids": [shaded], "on": true})).unwrap();
    let mut job = json!({"colorMode": "separations", "plateResolution": 150});
    let (pdf, result) = printed(&mut s, job.clone());
    assert_eq!(plates(&result, 0), ["Black", "Gold"], "the shadow is black: {result}");
    let gold = Seen::new(&pdf, 1);
    let [sheer, shaded] = [CYAN, GOLD].map(|at| gold.at(at)[0]);
    assert!(shaded < 10 && (100..160).contains(&sheer), "the solid and half of it: {shaded} {sheer}");

    job["flatten"] = json!("high");
    let (_, result) = printed(&mut s, job);
    assert!(!plates(&result, 0).contains(&"Gold") && mentions(&result, "spot inks in them print as process"), "{result}");
}

/// S05, S06, S16.
#[test]
fn flip_and_negative_turn_plates_and_grey_pages_and_a_blank_page_prints_nothing() {
    let mut s = session(2);
    swatch(&mut s, "K", [0, 0, 0, 100], false);
    fill(&mut s, [0.0, 0.0, 60.0, 40.0], "K");
    let corners = [(30.0, 20.0), (150.0, 20.0), (30.0, 100.0), (150.0, 100.0)];
    for mode in ["separations", "gray"] {
        for (at, flip) in ["none", "horizontal", "vertical", "both"].into_iter().enumerate() {
            let [positive, negative] = [false, true].map(|negative| {
                let (pdf, result) = printed(&mut s, json!({"colorMode": mode, "plateResolution": 150, "flip": flip, "negative": negative}));
                if mode == "separations" {
                    assert_eq!(result["pages"], 1, "only page 1's black plate has ink");
                    assert!(mentions(&result, "page 2 has no ink on any printing plate"), "{result}");
                }
                Seen::new(&pdf, 0)
            });
            for (corner, point) in corners.into_iter().enumerate() {
                let (shown, turned) = (positive.at(point), negative.at(point));
                assert!(if corner == at { positive.dark(point) } else { positive.paper(point) }, "{mode} {flip}: {point:?} {shown:?}");
                // K alone is a dark grey on a grey page, so its negative isn't white.
                assert!(
                    shown.iter().zip(turned).all(|(v, n)| (255 - v).abs_diff(n) <= 1),
                    "{mode} {flip}: {point:?} {shown:?} turns into {turned:?}"
                );
            }
        }
    }
}

/// The share of a square around `at` that is dark on page `page` of `pdf`, at 600 dpi.
fn inked(pdf: &[u8], page: usize, (x, y): (f64, f64)) -> (f64, Vec<u8>) {
    let scale = 600.0 / 72.0;
    let (width, height) = ((PAGE.0 * scale) as u32, (PAGE.1 * scale) as u32);
    let pixels = designcraft_render::PrintPages::open(pdf).unwrap().render_rgb(page, (width, height)).unwrap();
    let mut cut = Vec::new();
    for row in ((y - 15.0) * scale) as usize..((y + 15.0) * scale) as usize {
        for column in ((x - 15.0) * scale) as usize..((x + 15.0) * scale) as usize {
            cut.push(pixels[(row * width as usize + column) * 3]);
        }
    }
    (cut.iter().map(|v| 1.0 - f64::from(*v) / 255.0).sum::<f64>() / cut.len() as f64, cut)
}

/// Each plate says after the page information which ink it is, a negative one too; a proof, which has every ink, doesn't.
#[test]
fn each_plate_names_its_ink() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 200, "pages": 1, "facingPages": false})).unwrap();
    for (at, (name, ink, spot)) in [("K", [0, 0, 0, 100], false), ("Gold", [0, 20, 60, 20], true)].into_iter().enumerate() {
        swatch(&mut s, name, ink, spot);
        fill(&mut s, [at as f64 * 100.0, 10.0, at as f64 * 100.0 + 50.0, 50.0], name);
    }
    let mut after = |output: &str, negative: bool| {
        let job = json!({
            "colorMode": "separations", "separationsOutput": output, "negative": negative, "plateResolution": 300, "marks": {"pageInfo": true},
        });
        let layout = s.execute("file.printLayout", &job).unwrap();
        let info: Vec<f64> = layout["sheets"][0]["markShapes"]["info"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let [width, height] = ["width", "height"].map(|side| layout["paper"][side].as_f64().unwrap());
        let (pdf, result) = printed(&mut s, job);
        let pages = designcraft_render::PrintPages::open(&pdf).unwrap();
        let (columns, rows) = ((width * 4.0) as u32, (height * 4.0) as u32);
        let of_page = |page: u64| {
            let pixels = pages.render_rgb(page as usize, (columns, rows)).unwrap();
            let paper = if negative { 0 } else { 255_u8 };
            let line = (info[1] * 4.0) as usize..((info[1] + info[3]) * 4.0) as usize;
            let end = ((info[0] + info[2] + 1.0) * 4.0) as usize..columns as usize;
            line.flat_map(|y| end.clone().map(move |x| (x, y)))
                .map(|(x, y)| pixels[(y * columns as usize + x) * 3].abs_diff(paper) > 60)
                .collect::<Vec<bool>>()
        };
        (0..result["pages"].as_u64().unwrap()).map(of_page).collect::<Vec<_>>()
    };
    for negative in [false, true] {
        let plates = after("plates", negative);
        // The page information prints on every plate, so none of the four process inks and the spot ink is blank.
        assert_eq!(plates.len(), 5);
        assert!(plates.iter().all(|plate| plate.contains(&true)), "each has a name");
        assert!((1..5).all(|at| !plates[..at].contains(&plates[at])), "each has a name of its own");
    }
    assert!(after("proof", false).iter().all(|page| !page.contains(&true)));
}

/// Every page whose sides are whole pixels gets them all, so that its rows aren't stretched: the picture of a page
/// is as large as the page at the resolution of its plates.
#[test]
fn a_plate_has_every_row_of_its_page() {
    for ((width, height), dpi) in [((264.0, 216.0), 150), ((36.0, 792.0), 300), ((183.0, 27.0), 600)] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": width, "height": height, "pages": 1, "facingPages": false})).unwrap();
        swatch(&mut s, "K", [0, 0, 0, 100], false);
        fill(&mut s, [0.0, 0.0, width, height], "K");
        let (pdf, _) = printed(&mut s, json!({"colorMode": "separations", "plateResolution": dpi}));
        let pixels = |side: f64| (side * f64::from(dpi) / 72.0).round() as u32;
        let size = format!("/Width {}/Height {}/", pixels(width), pixels(height));
        assert!(pdf.windows(size.len()).any(|part| part == size.as_bytes()), "{width} by {height} pt at {dpi} dpi: no {size}");
    }
}

/// The lines of the Summary for `params`, by key.
fn summary(s: &mut Session, params: &Value) -> std::collections::HashMap<String, String> {
    let summary = s.execute("file.printSummary", params).unwrap();
    let lines = summary["groups"].as_array().unwrap().iter().flat_map(|group| group["lines"].as_array().unwrap());
    lines.map(|line| (line["key"].as_str().unwrap().to_owned(), line["value"].as_str().unwrap().to_owned())).collect()
}

/// Plates come from a PDF with the document's inks: a setting that makes it RGB is refused beside them, and gives way when it was
/// stored and the job asks for plates.
#[test]
fn nothing_makes_the_pdf_rgb_before_its_plates_are_made() {
    let mut s = four_inks();
    let srgb = json!({"conversion": "destination", "destination": designcraft_color::cms::SRGB});
    for (params, keys) in [
        (json!({"colorMode": "separations", "output": srgb}), ["`colorMode`", "`output.destination`"]),
        (json!({"colorMode": "separations", "separationsOutput": "proof", "output": srgb}), ["`colorMode`", "`output.destination`"]),
        (json!({"colorMode": "separations", "standard": "a2b"}), ["`colorMode`", "`standard`"]),
        (json!({"colorMode": "gray", "simulateOverprint": true, "output": srgb}), ["`simulateOverprint`", "`output.destination`"]),
        (json!({"colorMode": "rgb", "simulateOverprint": true, "standard": "a2b"}), ["`simulateOverprint`", "`standard`"]),
    ] {
        let why = refusal(&mut s, params.clone());
        assert!(keys.iter().all(|key| why.contains(key)), "{params}: {why}");
    }
    let inks = ["Cyan", "Magenta", "Black", "Gold"];
    // PDF/X leaves the conversion out by itself.
    let x4 = json!({"colorMode": "separations", "plateResolution": 150, "output": srgb, "standard": "x4"});
    assert_eq!(plates(&printed(&mut s, x4).1, 0), inks);

    for stored in [json!({"output": srgb}), json!({"standard": "a2b"}), json!({"colorMode": "gray", "output": srgb})] {
        s.execute("document.outputSettings", &json!({"kind": "print", "settings": stored})).unwrap();
        let result = printed(&mut s, json!({"useDocumentSettings": true, "colorMode": "separations", "plateResolution": 150})).1;
        assert_eq!(plates(&result, 0), inks, "{stored}");
        assert!(mentions(&result, "saved conversion to RGB or PDF/A is left out"), "{result}");
        let composite = printed(&mut s, json!({"useDocumentSettings": true})).1;
        assert!(!mentions(&composite, "is left out"), "{stored} prints as stored: {composite}");
    }
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": {"colorMode": "separations"}})).unwrap();
    assert!(refusal(&mut s, json!({"useDocumentSettings": true, "output": srgb})).contains("`output.destination`"));
}

/// What the job sets counts only for inks that print a plate: not for one that is off, converted or missing.
#[test]
fn values_of_inks_without_a_plate_have_no_effect() {
    let mut s = four_inks();
    for params in [
        json!({"allSpotsToProcess": true, "inks": [{"ink": "Gold", "frequency": 400}]}),
        json!({"inks": [{"ink": "Black", "print": false, "frequency": 400}]}),
        json!({"inks": [{"ink": "Missing", "frequency": 400, "angle": 10}]}),
        json!({"separationsOutput": "proof", "inks": [{"ink": "Black", "frequency": 400}]}),
    ] {
        let mut job = params.clone();
        job["colorMode"] = json!("separations");
        job["dryRun"] = json!(true);
        s.execute("file.print", &job).unwrap_or_else(|e| panic!("{params}: {e}"));
    }
    let missing = json!({"colorMode": "separations", "dryRun": true, "inks": [{"ink": "Missing", "frequency": 85, "angle": 10}]});
    let lines = summary(&mut s, &missing);
    assert!(lines["separations"].starts_with("5 plates"), "{lines:?}");
    assert_eq!(lines["screening"], "Default");
    let page = s.execute("file.print", &missing).unwrap()["separations"]["pages"][0].clone();
    assert_eq!((&page["skippedBlank"], &page["blank"]), (&json!(1), &json!(["Yellow"])));
}

/// The refusals of a job by the commands that lay it out, sum it up and print it.
fn refused_by_all(s: &mut Session, params: &Value) -> Vec<String> {
    let mut said: Vec<String> =
        ["file.printLayout", "file.printSummary"].map(|id| s.execute(id, params).expect_err(id).to_string()).into_iter().collect();
    said.push(refusal(s, params.clone()));
    said
}

/// The Summary says when the job converts all spot inks or keeps them, wherever that changes what prints.
#[test]
fn the_summary_names_all_spots_to_process_where_it_counts() {
    let mut s = four_inks();
    for (mode, counts) in [
        (json!({}), true),
        (json!({"colorMode": "gray"}), true),
        (json!({"colorMode": "rgb"}), true),
        (json!({"colorMode": "cmyk"}), false),
        (json!({"colorMode": "cmyk", "simulateOverprint": true, "plateResolution": 150}), true),
        (json!({"colorMode": "separations"}), true),
    ] {
        assert!(!summary(&mut s, &mode).contains_key("allSpotsToProcess"), "{mode}: the document's setting is its own");
        for (on, says) in [(true, "On"), (false, "Off")] {
            let mut job = mode.clone();
            job["allSpotsToProcess"] = json!(on);
            assert_eq!(summary(&mut s, &job).get("allSpotsToProcess").map(String::as_str), counts.then_some(says), "{job}");
        }
    }
    let mut size = |on: bool| printed(&mut s, json!({"allSpotsToProcess": on})).0.len();
    assert_ne!(size(true), size(false), "Leave Unchanged keeps the spot ink or not");
}

/// A job that can't print whatever is on its pages is refused before they are made, by every command in the same words.
#[test]
fn plates_that_cannot_print_are_refused_in_advance() {
    let mut s = four_inks();
    let off = |proof: &str| {
        let inks: Vec<Value> = ["Cyan", "Magenta", "Yellow", "Black", "Gold"].map(|ink| json!({"ink": ink, "print": false})).into();
        json!({"colorMode": "separations", "separationsOutput": proof, "inks": inks})
    };
    for output in ["plates", "proof"] {
        assert!(refused_by_all(&mut s, &off(output)).iter().all(|why| why.contains("no page has ink on a plate that prints")), "{output}");
    }
    // Page 2 is too wide for the resolution asked for.
    let mut s = four_inks_and(1);
    s.edit(|d, _| {
        let page = &mut std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0];
        (page.width, page.height) = (2200.0, 60.0);
        Ok(Value::Null)
    })
    .unwrap();
    let screened = |ink: &str| json!({"colorMode": "separations", "inks": [{"ink": ink, "frequency": 200}]});
    let said = refused_by_all(&mut s, &screened("Black"));
    assert!(said.iter().all(|why| why.contains("page 2: `inks.frequency` of Black") && why.contains("coarser screen")), "{said:?}");
    // Gold isn't on that page, so its screen is no reason.
    let mut job = screened("Gold");
    job["marks"] = json!({"colorBars": true});
    let result = printed(&mut s, job.clone()).1;
    let reached = result["separations"]["pages"][1]["dpi"].as_f64().unwrap();
    let sheets = page_sheets(&s.doc().unwrap().doc, &options_for("file.print", &job, 2).unwrap()).unwrap();
    let media = sheets[1].media;
    let foreseen = page_resolution([media.width(), media.height()], 600.0);
    assert!(foreseen < 400.0 && (foreseen - reached).abs() < 0.1, "{foreseen} and {reached} dpi: as craft-prepress lowers it");
}

/// Plates of one page on both sides of a sheet are no film: the job, its layout and its summary say so.
#[test]
fn two_sided_plates_are_warned_of() {
    let mut s = four_inks();
    let black: Vec<Value> = ["Cyan", "Magenta", "Yellow", "Gold"].map(|ink| json!({"ink": ink, "print": false})).into();
    for (given, says) in [
        (json!({"duplex": "longEdge"}), true),
        (json!({"duplex": "shortEdge", "paper": {"size": "a4"}}), true),
        (json!({"duplex": "off"}), false),
        (json!({"duplex": "longEdge", "separationsOutput": "proof"}), false),
        (json!({"duplex": "longEdge", "inks": black}), false),
        (json!({"duplex": "longEdge", "colorMode": "rgb"}), false),
    ] {
        let mut job = given.clone();
        if job["colorMode"].is_null() {
            job["colorMode"] = json!("separations");
        }
        job["plateResolution"] = json!(150);
        let result = printed(&mut s, job.clone()).1;
        for result in [&s.execute("file.printLayout", &job).unwrap(), &s.execute("file.printSummary", &job).unwrap(), &result] {
            assert_eq!(mentions(result, "both sides of the paper"), says, "{given}: {result}");
        }
        assert_eq!(result["settingWarnings"].to_string().contains("both sides of the paper"), says, "{given}");
    }
}

/// With ink on every plate, the Summary's sheets are the ones that print.
#[test]
fn the_summary_counts_a_sheet_for_each_plate() {
    let mut s = four_inks();
    for (job, sheets) in [
        (json!({"allSpotsToProcess": true}), 4),
        (json!({"allSpotsToProcess": true, "inks": [{"ink": "Cyan", "print": false}]}), 3),
        (json!({"separationsOutput": "proof"}), 1),
    ] {
        let mut job = job.clone();
        job["colorMode"] = json!("separations");
        job["paper"] = json!({"size": "a4"});
        job["dryRun"] = json!(true);
        let result = s.execute("file.print", &job).unwrap();
        assert_eq!(result["sheets"], sheets, "{job}: {result}");
        assert_eq!(summary(&mut s, &job)["sheets"], sheets.to_string(), "{job}");
    }
}

/// A placed PDF's spot ink is one of the job's inks: listed, screened with the others and switched off alone.
#[test]
fn a_placed_graphics_spot_ink_is_listed_and_set_like_the_others() {
    let mut other = session(1);
    fill(&mut other, [0.0, 0.0, PAGE.0, PAGE.1], "Gold");
    let pdf = crate::cmd::export::pdf_export(&other, &json!({})).unwrap().bytes;
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": PAGE.0, "height": PAGE.1, "pages": 1, "facingPages": false})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [0, 0, PAGE.0, PAGE.1], "content": "graphic"})).unwrap()["id"].clone();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&pdf), "name": "gold.pdf", "frame": frame})).unwrap();

    let listed = s.execute("file.printInks", &json!({})).unwrap()["inks"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((&listed["name"], &listed["kind"], &listed["plate"]), (&json!("Gold"), &json!("other"), &json!("Gold")));
    let job = |ink: Value| json!({"colorMode": "separations", "dryRun": true, "inks": [ink]});
    let result = s.execute("file.print", &job(json!({"ink": "Gold", "frequency": 60}))).unwrap();
    let plate = &result["separations"]["pages"][0]["plates"][0];
    assert_eq!((&plate["ink"], &plate["screened"]), (&json!("Gold"), &json!(true)), "{result}");
    assert!(refusal(&mut s, job(json!({"ink": "Gold", "print": false}))).contains("no page has ink"));

    // The placed page goes in as it is, so the ink keeps its plate whatever converts or moves the document's spots.
    let all = |s: &mut Session| {
        s.execute("file.printInks", &json!({"allSpotsToProcess": true})).unwrap()["inks"].as_array().unwrap().last().unwrap().clone()
    };
    assert_eq!(all(&mut s)["plate"], "Gold");
    s.execute("swatch.create", &json!({"name": "Gold", "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 0}})).unwrap();
    assert_eq!((&all(&mut s)["kind"], &all(&mut s)["plate"]), (&json!("spot"), &json!("Gold")));
    let mut job = job(json!({"ink": "Gold", "frequency": 60}));
    let said = |answer: &Value| answer["warnings"].as_array().unwrap().iter().any(|line| line.as_str().unwrap().contains("Spot inks of placed PDFs"));
    let plain = s.execute("file.print", &job).unwrap();
    assert!(!said(&plain), "{plain}");
    job["allSpotsToProcess"] = json!(true);
    let result = s.execute("file.print", &job).unwrap();
    let plate = &result["separations"]["pages"][0]["plates"][0];
    assert_eq!((&plate["ink"], &plate["screened"]), (&json!("Gold"), &json!(true)), "{result}");
    assert!(said(&result), "{result}");
    assert!(said(&s.execute("file.printSummary", &job).unwrap()));
}

/// A page of 100 pt with a cyan area on layer Shown and one in the spot ink Varnish on layer Extra, with `config` as the
/// file's own state of the layers and `trailer` added to its trailer.
fn layered_pdf(config: &str, trailer: &str) -> Vec<u8> {
    let content = "/OC /a BDC 1 0 0 0 k 0 0 50 100 re f EMC /OC /b BDC /CS0 cs 1 scn 50 0 50 100 re f EMC";
    let varnish = "[/Separation/Varnish/DeviceCMYK<</FunctionType 2/Domain[0 1]/C0[0 0 0 0]/C1[0 1 0 0]/N 1>>]";
    let objects = [
        format!("<</Type/Catalog/Pages 2 0 R/OCProperties<</OCGs[5 0 R 6 0 R]/D<<{config}/OFF[6 0 R]>>>>>>"),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
        format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Properties<</a 5 0 R/b 6 0 R>>/ColorSpace<</CS0{varnish}>>>>/Contents 4 0 R>>"
        ),
        format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
        "<</Type/OCG/Name(Shown)>>".to_owned(),
        "<</Type/OCG/Name(Extra)>>".to_owned(),
    ];
    let (mut out, mut table) = ("%PDF-1.5\n".to_owned(), "0000000000 65535 f\r\n".to_owned());
    for (at, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n\r\n", out.len()));
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", at + 1));
    }
    let start = out.len();
    out.push_str(&format!("xref\n0 {0}\n{table}trailer\n<</Size {0}/Root 1 0 R{trailer}>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

/// The ink list, the refusals and the warnings know the inks of the layers each placement shows, as the pages do.
#[test]
fn a_placed_pdfs_inks_are_those_of_the_layers_it_shows() {
    let (file, chosen) = (json!({"useDefaults": true}), |hidden: Value| json!({"useDefaults": false, "hidden": hidden}));
    for (first, second, prints) in [
        (&file, None, false),
        (&chosen(json!([])), None, true),
        (&chosen(json!(["Extra"])), None, false),
        (&chosen(json!(["Shown"])), None, true),
        // The same file twice: one placement that shows the ink is enough.
        (&file, Some(chosen(json!([]))), true),
        (&chosen(json!([])), Some(file.clone()), true),
    ] {
        let case = format!("{first} {second:?}");
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 100, "pages": 1, "facingPages": false})).unwrap();
        for (x, choice) in std::iter::once(first).chain(second.as_ref()).enumerate() {
            let place = json!({"base64": crate::cmd::base64_encode(&layered_pdf("", "")), "name": "layers.pdf", "x": 100 * x, "y": 0});
            let id = s.execute("file.place", &place).unwrap()["id"].clone();
            let mut options = choice.clone();
            options["ids"] = json!([id]);
            s.execute("object.layerOptions", &options).unwrap();
        }
        let listed = s.execute("file.printInks", &json!({})).unwrap()["inks"].to_string().contains("Varnish");
        assert_eq!(listed, prints, "{case}");
        let off = |inks: &[&str]| -> Value { inks.iter().map(|ink| json!({"ink": ink, "print": false})).collect() };
        let job = |inks: Value| json!({"colorMode": "separations", "plateResolution": 150, "duplex": "longEdge", "inks": inks});
        let only_varnish = job(off(&["Cyan", "Magenta", "Yellow", "Black"]));
        if prints {
            assert_eq!(plates(&printed(&mut s, only_varnish.clone()).1, 0), ["Varnish"], "{case}");
            for id in ["file.printLayout", "file.printSummary"] {
                s.execute(id, &only_varnish).unwrap();
            }
        } else {
            assert!(refused_by_all(&mut s, &only_varnish).iter().all(|why| why.contains("no page has ink")), "{case}");
        }
        let with_cyan = printed(&mut s, job(off(&["Magenta", "Yellow", "Black"]))).1;
        assert_eq!(mentions(&with_cyan, "both sides of the paper"), prints, "{case}: {with_cyan}");
    }
}

/// Where a placed graphic can be.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Page,
    Group,
    Anchored,
    Parent,
    Cell,
}

/// Moves the only object of page 1 to `place`.
fn put(d: &mut Document, place: Place) {
    use std::sync::Arc;
    let item = Arc::make_mut(&mut d.spreads[0]).items.pop().unwrap();
    let (id, layer) = (designcraft_doc::ItemId(d.alloc()), d.default_layer());
    let page = designcraft_doc::SpreadRef::Doc(0);
    match place {
        Place::Page => Arc::make_mut(&mut d.spreads[0]).items.push(item),
        Place::Parent => Arc::make_mut(&mut d.parents[0]).items.push(item),
        Place::Group => {
            let mut group = designcraft_doc::Item::new(id, layer, designcraft_doc::Shape::Rectangle, item.path.clone());
            group.content = designcraft_doc::Content::Group { items: vec![item] };
            Arc::make_mut(&mut d.spreads[0]).items.push(Arc::new(group));
        }
        Place::Anchored | Place::Cell => {
            let area = designcraft_geom::Rect::new(0.0, 0.0, 200.0, 200.0);
            let (_, story) = d.add_text_frame(page, area, layer, "Body", Default::default()).unwrap();
            let story = d.story_mut(story).unwrap();
            if place == Place::Anchored {
                let item = Arc::unwrap_or_clone(item);
                story.insert_object(0, designcraft_doc::AnchoredObject { item, position: Default::default(), caption_id: None });
            } else {
                let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 120.0);
                table.rows[0].height = 120.0;
                table.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
                table.cell_mut(0, 0).unwrap().graphic = item.graphic().cloned();
                story.insert_table(0, table);
            }
        }
    }
}

/// Whichever way a layer choice reaches a placed PDF, and wherever the PDF is, the ink list names the spot ink exactly when
/// the pages have it, and a job of that ink alone is refused exactly when they don't.
#[test]
fn every_layer_choice_lists_the_inks_the_pages_have() {
    // The layers an InDesign document kept, each with its state in the file and the one chosen.
    type Kept = &'static [(&'static str, &'static str, &'static str)];
    const SHOWS: Kept = &[("Shown", "true", "true"), ("Extra", "false", "true")];
    const HIDES: Kept = &[("Shown", "true", "false"), ("Extra", "false", "false")];
    const OF_ANOTHER_FILE: Kept = &[("Elsewhere", "false", "true")];
    let choices: [(Option<&[&str]>, Kept, bool); 8] = [
        (None, &[], false),
        (None, SHOWS, true),
        (None, HIDES, false),
        (None, OF_ANOTHER_FILE, false),
        (Some(&[]), &[], true),
        (Some(&["Extra"]), &[], false),
        // The placement's own choice counts before the one it kept.
        (Some(&["Extra"]), SHOWS, false),
        (Some(&[]), HIDES, true),
    ];
    let intact = layered_pdf("", "");
    // The export can't read the state of the layers and shows them all. It can't set them either: a file that says it is
    // encrypted can't be added to, though this one opens.
    let unsettable = layered_pdf("/BaseState/Unchanged", "/Encrypt 9 0 R");
    let mut cases = Vec::new();
    for place in [Place::Page, Place::Group, Place::Anchored, Place::Parent, Place::Cell] {
        // A cell's graphic has no choice of its own.
        let of_place = || choices.iter().filter(move |(own, ..)| own.is_none() || place != Place::Cell);
        cases.extend(of_place().map(|&(own, kept, prints)| (&intact, place, own, kept, prints)));
        cases.extend(of_place().filter(|(own, ..)| own.is_none()).map(|&(own, kept, _)| (&unsettable, place, own, kept, true)));
    }
    let mut wrong = Vec::new();
    for (pdf, place, own, kept, prints) in cases {
        let case = format!("{place:?}, own {own:?}, kept {kept:?}, intact {}", *pdf == intact);
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200, "pages": 1, "facingPages": false})).unwrap();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(pdf), "name": "layers.pdf", "x": 0, "y": 0})).unwrap();
        s.edit(|d, _| {
            let item = std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut d.spreads[0]).items[0]);
            item.pdf_layer_override = own.is_some();
            item.pdf_hidden_layers = own.unwrap_or_default().iter().map(|&name| name.to_owned()).collect();
            let designcraft_doc::Content::Graphic(graphic) = &mut item.content else { panic!("a placed graphic") };
            let layer = |&(name, original, current): &(&str, &str, &str)| {
                [("Name", name), ("OriginalVisibility", original), ("CurrentVisibility", current)].map(|(k, v)| (k.to_owned(), v.to_owned())).into()
            };
            let options = || designcraft_doc::GraphicLayerOptions { layers: kept.iter().map(layer).collect(), ..Default::default() };
            graphic.layer_options = (!kept.is_empty()).then(|| Box::new(options()));
            put(d, place);
            Ok(Value::Null)
        })
        .unwrap();
        let listed = s.execute("file.printInks", &json!({})).unwrap()["inks"].to_string().contains("Varnish");
        if listed != prints {
            wrong.push(case);
            continue;
        }
        let off: Vec<Value> = ["Cyan", "Magenta", "Yellow", "Black"].map(|ink| json!({"ink": ink, "print": false})).into();
        let job = json!({"colorMode": "separations", "plateResolution": 150, "inks": off});
        if prints {
            assert_eq!(plates(&printed(&mut s, job).1, 0), ["Varnish"], "{case}");
        } else {
            // The pages have none either: with every ink printing, the only plate is cyan's, or there is none.
            assert!(refused_by_all(&mut s, &job).iter().all(|why| why.contains("no page has ink")), "{case}");
            let all = print_with(&mut s, &json!({"colorMode": "separations", "plateResolution": 150}), |_, _| Ok(String::new()));
            let made = all.map_or_else(|_| Vec::new(), |result| plates(&result, 0).into_iter().map(str::to_owned).collect());
            assert!(!made.contains(&"Varnish".to_owned()), "{case}: {made:?}");
        }
    }
    assert!(wrong.is_empty(), "the ink list is wrong for {wrong:#?}");
}

/// The ink list and the refusals go by a linked PDF as it is on disk now, whatever was there when they last looked.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_pdfs_inks_are_those_of_the_file_on_disk() {
    use crate::asset_io::{content_hash, fingerprint_from};
    use designcraft_doc::{AssetData, LinkedSource, Storage};
    // What the file holds: the PDF it was placed with, without the spot ink; one that shows the ink; one of the same size with
    // the ink Coating instead; or no file.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum File {
        Placed,
        Changed,
        ChangedAgain,
        Missing,
    }
    use File::{Changed, ChangedAgain, Missing, Placed};
    let (placed, changed) = (layered_pdf("", ""), layered_pdf("/BaseState/Unchanged", ""));
    let again = String::from_utf8(changed.clone()).unwrap().replace("Varnish", "Coating").into_bytes();
    let dir = std::env::temp_dir().join(format!("dc-print-linked-inks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("layers.pdf");
    // Every change from one state to another, and each state as the first.
    for order in [
        vec![Placed, Changed, ChangedAgain, Changed, Placed, Missing, Placed],
        vec![Missing, Changed, Missing, Placed, Changed],
        vec![Changed, Missing, Changed, Placed],
    ] {
        // The type the file had when it was placed can be another: the export goes by what it holds.
        for mime in ["application/pdf", "application/illustrator", "image/tiff"] {
            std::fs::write(&file, &placed).unwrap();
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 100, "height": 100, "pages": 1, "facingPages": false})).unwrap();
            s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&placed), "name": "layers.pdf", "x": 0, "y": 0})).unwrap();
            let state = s.doc_mut().unwrap();
            let asset = std::sync::Arc::make_mut(std::sync::Arc::make_mut(&mut state.doc).assets.values_mut().next().unwrap());
            asset.link = Some(file.to_string_lossy().into_owned());
            asset.link_fingerprint = Some(fingerprint_from(&std::fs::metadata(&file).unwrap()));
            asset.link_hash = Some(content_hash(&placed));
            asset.storage = Storage::Linked;
            asset.data = AssetData::linked(LinkedSource::of(asset, None).unwrap());
            asset.mime = mime.into();
            for (step, holds) in order.iter().enumerate() {
                match holds {
                    Placed => std::fs::write(&file, &placed).unwrap(),
                    Changed => std::fs::write(&file, &changed).unwrap(),
                    ChangedAgain => std::fs::write(&file, &again).unwrap(),
                    Missing => std::fs::remove_file(&file).unwrap(),
                }
                let case = format!("{mime}, step {step} of {order:?}");
                let ink = match holds {
                    Changed => Some("Varnish"),
                    ChangedAgain => Some("Coating"),
                    Placed | Missing => None,
                };
                let mut listed = || {
                    let inks = s.execute("file.printInks", &json!({})).unwrap()["inks"].as_array().unwrap().clone();
                    inks.iter().map(|ink| ink["name"].as_str().unwrap().to_owned()).skip(4).collect::<Vec<_>>()
                };
                assert_eq!(listed(), Vec::from_iter(ink), "{case}");
                // The dialog asks on every frame: a file that stays as it is isn't read again.
                if *holds != Missing {
                    let reads = super::placed::READS.get();
                    listed();
                    assert_eq!(super::placed::READS.get(), reads, "{case}");
                }
                let off: Vec<Value> = ["Cyan", "Magenta", "Yellow", "Black"].map(|ink| json!({"ink": ink, "print": false})).into();
                let job = json!({"colorMode": "separations", "plateResolution": 150, "inks": off});
                if let Some(ink) = ink {
                    assert_eq!(plates(&printed(&mut s, job).1, 0), [ink], "{case}");
                } else {
                    assert!(refused_by_all(&mut s, &job).iter().all(|why| why.contains("no page has ink")), "{case}");
                }
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every kind of picture page counts towards one limit over all jobs. The page that would pass it is named, nothing is
/// sent, and a dry run stops there too where it makes the pages.
#[test]
fn a_print_stops_at_the_page_whose_pictures_pass_the_limit() {
    let mut s = session(1);
    // A picture that doesn't compress, on both pages.
    let mut state = 1_u32;
    let noise = image::RgbImage::from_fn(180, 120, |_, _| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([(state >> 24) as u8, (state >> 16) as u8, (state >> 8) as u8])
    });
    let mut png = Vec::new();
    noise.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [0, 0, PAGE.0, PAGE.1], "content": "graphic"})).unwrap()["id"].clone();
    s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "noise.png", "frame": frame})).unwrap();
    s.execute("object.fit", &json!({"ids": [frame], "mode": "fitContentToFrame"})).unwrap();
    s.execute("layout.pages.duplicateSpread", &json!({"spread": 0})).unwrap();
    for (what, help, dry_makes_pages) in [
        (json!({"colorMode": "separations", "plateResolution": 150}), "fewer inks", true),
        (json!({"colorMode": "separations", "plateResolution": 150, "separationsOutput": "proof"}), "`plateResolution`", true),
        (json!({"colorMode": "rgb", "plateResolution": 150, "simulateOverprint": true}), "`plateResolution`", true),
        (json!({"asBitmap": true, "bitmapResolution": 72}), "`bitmapResolution`", true),
        (json!({"colorMode": "gray"}), "fewer pages", false),
    ] {
        let mut sent = 0;
        let mut within = |limit: usize, more: Value| {
            let mut p = what.clone();
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            print_within(&mut s, &p, craft_print::backend(), limit, |_, _| {
                sent += 1;
                Ok(String::new())
            })
        };
        let bytes = within(usize::MAX, json!({})).unwrap()["bytes"].as_u64().unwrap() as usize;
        assert!(within(bytes * 2, json!({})).is_ok(), "{what}");
        for jobs in [json!({}), json!({"pagesPerJob": 1})] {
            let refused = within(bytes * 3 / 4, jobs).unwrap_err().to_string();
            assert!(refused.contains("page 2:") && refused.contains(help) && !refused.contains("jobs"), "{what}: {refused}");
        }
        assert_eq!(within(bytes * 3 / 4, json!({"dryRun": true})).is_err(), dry_makes_pages, "{what}");
        assert_eq!(sent, 2, "only the two whole prints are sent: {what}");
    }
}

/// S08, S10.
#[test]
fn an_ink_with_a_frequency_prints_as_dots_of_its_tint() {
    let mut s = session(1);
    swatch(&mut s, "Tints", [40, 0, 40, 40], false);
    fill(&mut s, [10.0, 10.0, 50.0, 50.0], "Tints");
    let screens = json!([{"ink": "Cyan", "frequency": 60, "angle": 465}, {"ink": "Black", "frequency": 60}]);
    let job = json!({"colorMode": "separations", "inks": screens});
    let (pdf, result) = printed(&mut s, job.clone());
    let reported = &result["separations"]["pages"][0]["plates"];
    assert_eq!(reported[0], json!({"ink": "Cyan", "screened": true, "frequency": 60.0, "angle": 105.0}));
    assert_eq!(reported[1], json!({"ink": "Yellow", "screened": false}));
    let [cyan, yellow, black] = [0, 1, 2].map(|page| inked(&pdf, page, (30.0, 30.0)));
    for (ink, (share, _)) in [("cyan", &cyan), ("yellow", &yellow), ("black", &black)] {
        assert!((share - 0.4).abs() < 0.06, "{ink}: {share}");
    }
    let extreme = |cut: &[u8]| cut.iter().filter(|v| **v < 10 || **v > 245).count() * 2 > cut.len();
    assert!(extreme(&cyan.1) && extreme(&black.1) && !extreme(&yellow.1), "dots of full ink, and a flat tint");
    assert!(cyan.1 != black.1, "the angles differ");
    assert!(printed(&mut s, job).0 == pdf, "the same screens give the same plates");

    let screened = |lpi: f64| json!({"colorMode": "separations", "dryRun": true, "inks": [{"ink": "Cyan", "frequency": lpi}]});
    assert!(refusal(&mut s, screened(400.0)).contains("`inks.frequency` of Cyan: 400 lpi is too high for 600 dpi"));
    assert!(refusal(&mut s, screened(5.0)).contains("from 10 to 400"));
    assert!(mentions(&s.execute("file.print", &screened(200.0)).unwrap(), "fewer than 17 grey levels"));
    // Twelve inches across is more than the renderer draws at 2400 dpi.
    s.execute("file.new", &json!({"width": 864, "height": 36, "pages": 1, "facingPages": false})).unwrap();
    swatch(&mut s, "K", [0, 0, 0, 100], false);
    fill(&mut s, [0.0, 0.0, 36.0, 36.0], "K");
    let wide = json!({"colorMode": "separations", "plateResolution": 2400, "dryRun": true, "inks": [{"ink": "Black", "frequency": 200}]});
    let result = s.execute("file.print", &wide).unwrap();
    assert!(result["separations"]["pages"][0]["dpi"].as_f64().unwrap() < 700.0, "{result}");
    assert!(mentions(&result, "not the 2400 dpi asked for") && mentions(&result, "fewer than 17 grey levels"), "{result}");
}

/// S11: a cyan square under a black one that overprints it.
#[test]
fn simulate_overprint_mixes_the_inks_that_overprint() {
    let mut s = session(1);
    swatch(&mut s, "C", [100, 0, 0, 0], false);
    swatch(&mut s, "K50", [0, 0, 0, 50], false);
    fill(&mut s, [10.0, 10.0, 110.0, 110.0], "C");
    let over = fill(&mut s, [60.0, 10.0, 170.0, 110.0], "K50");
    s.execute("object.attributes", &json!({"overprintFill": true, "ids": [over]})).unwrap();
    let (both, alone) = ((85.0, 60.0), (150.0, 60.0));
    for mode in ["rgb", "cmyk", "gray"] {
        let seen = |s: &mut Session, on: bool| {
            let (pdf, result) = printed(s, json!({"colorMode": mode, "simulateOverprint": on, "plateResolution": 150}));
            assert_eq!(mentions(&result, "Simulate Overprint: pages are printed as pictures"), on);
            let seen = Seen::new(&pdf, 0);
            [seen.at(both), seen.at(alone)].map(|rgb| rgb.iter().map(|v| i32::from(*v)).sum::<i32>())
        };
        let [mixed, black] = seen(&mut s, true);
        assert!(mixed < black - 60, "{mode}: {mixed} over cyan, {black} alone");
        // RGB pages have no overprint: the upper colour covers the lower one.
        if mode == "rgb" {
            let [mixed, black] = seen(&mut s, false);
            assert!(mixed.abs_diff(black) < 15, "{mixed} over cyan, {black} alone");
        }
    }
    for (params, why) in [
        (json!({"simulateOverprint": true}), "other than Leave Unchanged"),
        (json!({"simulateOverprint": true, "colorMode": "separations"}), "separations keep overprint on the plates"),
        (json!({"simulateOverprint": true, "colorMode": "rgb", "asBitmap": true}), "already bitmaps"),
    ] {
        assert!(refusal(&mut s, params).contains(why), "{why}");
    }
}

/// Black text and line art stay on the black ink in the document's own CMYK, and spots print as
/// the CMYK of their colour.
#[test]
fn simulate_overprint_in_the_documents_cmyk_keeps_its_numbers() {
    let mut s = four_inks();
    let (pdf, result) = printed(&mut s, json!({"colorMode": "cmyk", "simulateOverprint": true, "plateResolution": 150}));
    assert_eq!(result["colour"]["conversion"], "destination", "{result}");
    let plates = craft_prepress::plates(&pdf, 0, 72.0, &Default::default()).unwrap();
    let tints = |(x, y): (f64, f64)| [0, 1, 2, 3].map(|ink: usize| plates.planes[ink][y as usize * plates.width as usize + x as usize]);
    assert_eq!((tints(BLACK), tints(CYAN), tints(PAPER)), ([0, 0, 0, 255], [255, 0, 0, 0], [0; 4]));
    let [_, _, yellow, black] = tints(GOLD);
    assert!(yellow > 120 && black < 120, "Gold is mostly yellow: {:?}", tints(GOLD));
}

/// S12, S07, S13.
#[test]
fn a_proof_shows_the_plates_that_print_in_their_colours() {
    let mut s = four_inks();
    let job = |inks: Value| json!({"colorMode": "separations", "separationsOutput": "proof", "plateResolution": 150, "inks": inks});
    let (pdf, result) = printed(&mut s, job(json!([{"ink": "Black", "print": false}])));
    assert_eq!((&result["pages"], &result["proof"]), (&json!(1), &json!(true)), "{result}");
    let seen = Seen::new(&pdf, 0);
    let ([r, _, b], [gr, _, gb]) = (seen.at(CYAN), seen.at(GOLD));
    assert!(
        b > r.saturating_add(80) && gr > gb.saturating_add(60) && seen.paper(BLACK),
        "{:?} {:?} {:?}",
        seen.at(CYAN),
        seen.at(GOLD),
        seen.at(BLACK)
    );
    assert!(!Seen::new(&printed(&mut s, job(json!(null))).0, 0).paper(BLACK));

    for (params, why) in [
        (json!({"colorMode": "rgb", "flip": "horizontal"}), "apply to Composite Gray and separations"),
        (json!({"colorMode": "cmyk", "negative": true}), "apply to Composite Gray and separations"),
        (json!({"colorMode": "separations", "separationsOutput": "proof", "flip": "both"}), "not to a proof"),
        (json!({"colorMode": "inRipSeparations"}), "In-RIP separations aren't available"),
        (json!({"colorMode": "separations", "asBitmap": true}), "already bitmaps"),
        (json!({"inks": [{"ink": "cyan"}, {"ink": "Cyan"}]}), "twice"),
        (json!({"inks": [{"ink": "Gold", "tint": 5}]}), "unknown `inks` setting"),
    ] {
        assert!(refusal(&mut s, params).contains(why), "{why}");
    }
}

#[test]
fn a_job_in_another_mode_leaves_out_what_was_stored_for_plates() {
    let mut s = session(1);
    let stored = json!({"colorMode": "separations", "flip": "both", "negative": true, "inks": [{"ink": "Gold", "print": false}]});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": stored})).unwrap();
    for (given, film) in [
        (json!({}), true),
        (json!({"colorMode": "gray"}), true),
        (json!({"colorMode": "rgb"}), false),
        (json!({"colorMode": "unchanged"}), false),
        (json!({"separationsOutput": "proof"}), false),
    ] {
        let mut p = given.clone();
        p["useDocumentSettings"] = json!(true);
        let p = effective_params(&s, "file.print", OutputKind::Print, &p).unwrap();
        let settings = Separation::parse("file.print", &p).unwrap_or_else(|e| panic!("{given}: {e}"));
        assert_eq!(settings.film, Film { horizontal: film, vertical: film, negative: film }, "{given}");
    }
}

/// What the document and the job say of one ink, and what the page paints with it.
#[derive(Clone, Copy, Debug)]
struct Case {
    document: bool,
    job: Option<bool>,
    painted: bool,
}

/// Every mix of the flags of the document and the job, spots of their own, converted and aliased, and
/// pages that paint a listed ink or not, against a list worked out ink by ink.
#[test]
fn a_page_prints_the_plates_the_model_says_in_its_order() {
    // Two spots of the document, a placed graphic's ink with settings and one without.
    const SPOTS: [&str; 4] = ["Gold", "Silver", "Logo", "Varnish"];
    const PROCESS: [&str; 4] = ["Cyan", "Magenta", "Yellow", "Black"];
    let cases: Vec<Case> = [true, false]
        .into_iter()
        .flat_map(|document| [None, Some(true), Some(false)].map(|job| (document, job)))
        .flat_map(|(document, job)| [true, false].map(|painted| Case { document, job, painted }))
        .collect();
    let mut state = 1_u32;
    let mut pick = |below: usize| {
        // The Lehmer generator of ISO C++'s minstd_rand.
        state = (u64::from(state) * 48_271 % 2_147_483_647) as u32;
        state as usize % below
    };
    for round in 0..3000 {
        let of = |pick: &mut dyn FnMut(usize) -> usize| cases[pick(cases.len())];
        let process = PROCESS.map(|ink| (ink, of(&mut pick)));
        let spots = SPOTS.map(|ink| (ink, of(&mut pick)));
        // Gold on its own plate, converted, or on Silver's; and all spots converted.
        let (gold, all) = (pick(3), pick(4) == 0);

        let mut doc = Document::new(&NewDocument::default());
        let color = |k| designcraft_color::Color::cmyk(0.0, 0.2, 0.8, k);
        for (at, ink) in SPOTS.into_iter().take(2).enumerate() {
            let value = SwatchValue::Color { color: color(at as f32 / 4.0), color_type: ColorType::Spot };
            doc.swatches.push(Swatch { name: ink.into(), value, locked: false, named: true, hidden: false });
        }
        doc.inks.all_to_process = all;
        match gold {
            1 => doc.inks.to_process.push("Gold".into()),
            2 => doc.inks.aliases.push(("Gold".into(), "Silver".into())),
            _ => {}
        }
        let mut entries = Vec::new();
        for (ink, case) in process.into_iter().chain(spots) {
            // Varnish has no settings in the document.
            if ink != "Varnish" {
                doc.inks.set(ink, |settings| settings.print = case.document);
            }
            if let Some(print) = case.job {
                entries.push(json!({"ink": ink, "print": print}));
            }
        }
        // The order of the job's entries doesn't matter.
        let turn = pick(entries.len().max(1));
        entries.rotate_left(turn);

        // The page as the PDF has it: a spot without a plate of its own isn't an ink there.
        let own = |ink: &str| ink != "Gold" || gold == 0;
        let mut found = InkSet::new();
        let mut painted: Vec<&str> = spots.iter().filter(|(ink, case)| case.painted && !all && own(ink)).map(|(ink, _)| *ink).collect();
        let turn = pick(painted.len().max(1));
        painted.rotate_left(turn);
        for &ink in &painted {
            found.add(Ink::Spot(Spot { name: ink.into(), alternate: Alternate::Lab([50.0, 0.0, 0.0]), solidity: None }));
        }

        let prints = |ink: &str, case: Case| case.job.unwrap_or(case.document || ink == "Varnish");
        let mut expected: Vec<&str> = process.iter().filter(|(ink, case)| prints(ink, *case)).map(|(ink, _)| *ink).collect();
        // Logo is listed when it has settings that differ from the defaults, else it comes after the listed inks, in the order the page paints them.
        let rank = |ink: &str, case: Case| match ink {
            "Gold" | "Silver" => 0,
            "Logo" if !case.document => 1,
            _ => 2 + painted.iter().position(|p| *p == ink).unwrap_or(0),
        };
        let mut on_plates: Vec<(usize, &str)> =
            spots.iter().filter(|(ink, case)| painted.contains(ink) && prints(ink, *case)).map(|(ink, case)| (rank(ink, *case), *ink)).collect();
        on_plates.sort_by_key(|(rank, _)| *rank);
        expected.extend(on_plates.iter().map(|(_, ink)| *ink));

        let settings = Separation::parse("file.print", &json!({"colorMode": "separations", "inks": entries})).unwrap();
        let page = PagePlates::new(&doc, &settings, &settings.inks("file.print", &doc).unwrap(), &found);
        let got: Vec<&str> = page.plates.iter().map(|(_, ink)| ink.name.as_str()).collect();
        assert_eq!(got, expected, "round {round}: {process:?} {spots:?} gold {gold} all {all}");
        for (id, ink) in &page.plates {
            assert_eq!(found.get(*id).unwrap().name(), ink.name, "the plate is that ink's");
        }
    }
}

/// Flips and the negative against each pixel's place worked out by itself.
#[test]
fn film_moves_each_pixel_to_its_mirrored_place() {
    for (width, height) in [(1, 1), (4, 3), (5, 2), (3, 5)] {
        let page: Vec<u8> = (0..width * height).map(|v| v as u8 * 7).collect();
        for bits in 0..8 {
            let film = Film { horizontal: bits & 1 != 0, vertical: bits & 2 != 0, negative: bits & 4 != 0 };
            let mut turned = page.clone();
            film.apply(&mut turned, width);
            for y in 0..height {
                for x in 0..width {
                    let from = (if film.horizontal { width - 1 - x } else { x }, if film.vertical { height - 1 - y } else { y });
                    let v = page[from.1 * width + from.0];
                    assert_eq!(turned[y * width + x], if film.negative { 255 - v } else { v }, "{film:?} {width}×{height} at {x}, {y}");
                }
            }
        }
    }
}
