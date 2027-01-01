//! The paper keys of `file.print`: what the job sends, asks the queue for, refuses and keeps.

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, RulerOrigin};
use designcraft_geom::Rect;
use designcraft_pdf::PdfOptions;
use hayro_syntax::object::Rect as PdfRect;
use serde_json::{Value, json};

use super::super::run::print_with;
use super::super::selection::visible_jobs;
use super::super::separation::Film;
use super::super::{PageOrder, groups};
use super::stock::{Answer, Printer, answer_of};
use super::*;
use crate::Session;
use crate::cmd::export;

fn session(width: f64, height: f64, pages: usize) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": width, "height": height, "pages": pages, "facingPages": false})).unwrap();
    s
}

/// The PDFs a job with `params` sends and its result.
fn printed(s: &mut Session, params: &Value) -> (Vec<Vec<u8>>, Value) {
    let mut sent = Vec::new();
    let result = print_with(s, params, |pdf, _| {
        sent.push(pdf.to_vec());
        Ok(String::new())
    });
    (sent, result.unwrap_or_else(|why| panic!("{why}: {params}")))
}

fn refusal(s: &mut Session, params: &Value) -> String {
    print_with(s, params, |_, _| panic!("sent: {params}")).expect_err(&params.to_string()).to_string()
}

/// Width and height of each page of `pdf`.
fn sizes(pdf: &[u8]) -> Vec<[f64; 2]> {
    let parsed = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
    let size = |page: &hayro_syntax::page::Page<'_>| {
        let media = page.raw().get::<PdfRect>(b"MediaBox".as_slice()).unwrap();
        [media.x1 - media.x0, media.y1 - media.y0]
    };
    parsed.pages().iter().map(size).collect()
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}

fn warned(result: &Value, text: &str) -> bool {
    result["warnings"].as_array().unwrap().iter().any(|warning| warning.as_str().unwrap().contains(text))
}

/// The job `p` of the document of `s` as it goes to `printer`: the size of each sheet, how the printer is told to scale them,
/// the warnings, and the paper the job asks for.
fn made(s: &Session, p: &Value, printer: Printer) -> (Vec<[f64; 2]>, craft_print::Scaling, Vec<String>, Vec<String>) {
    let keys = SheetKeys::parse("file.print", p).unwrap();
    let doc = &s.doc().unwrap().doc;
    let sheets = Sheets::of_printer("file.print", p, &keys, Some(printer)).unwrap().unwrap();
    let opts = PdfOptions::default();
    let mut pdf = designcraft_pdf::export_pdf_with_report(doc, &designcraft_compose::Cache::new(), &opts).unwrap();
    let mut job = craft_print::Job { printer: Some("Office".into()), scaling: craft_print::Scaling::ShrinkToFit, ..Default::default() };
    sheets.make((&**doc, &opts, Film::default()), None, &mut pdf, &mut job).unwrap();
    (sizes(&pdf.bytes), job.scaling, pdf.warnings, craft_print::lp_args(&job))
}

/// A printer that has every paper, under the key "Paper", with these margins on each.
fn has_all(margins: Option<[f64; 4]>) -> Printer {
    Box::new(move |_, _| Ok(Answer { told: true, key: Some("Paper".into()), margins, unlisted: false }))
}

fn about_margins(warnings: &[String]) -> bool {
    warnings.iter().any(|warning| warning == MARGINS_UNKNOWN)
}

/// A queue with three papers, legal among them.
#[cfg(unix)]
const OFFICE: &str = "*DefaultPageSize: Letter
*PageSize Letter/US Letter: \"\"
*PageSize Legal/US Legal: \"\"
*PageSize A4/A4: \"\"
*PaperDimension Letter/US Letter: \"612 792\"
*PaperDimension LegalSmall/Legal, small margins: \"612 1008\"
*PaperDimension Legal/US Legal: \"612 1008\"
*PaperDimension A4/A4: \"595 842\"
";

/// The queue's key for a paper: its own name for it before another form of the size, a custom size where it takes one.
#[cfg(unix)]
#[test]
fn the_queue_is_asked_for_its_own_paper() {
    use super::stock::offered;
    let catalog = craft_print::cups::parse_ppd_media(OFFICE);
    let ask = |name: &str, size: [f64; 2], media: Option<&str>| offered("file.print", &catalog, name, size, media).map_err(|e| e.to_string());
    let (legal, a4) = ([612.0, 1008.0], [595.28, 841.89]);
    assert_eq!(ask("Legal", legal, None), Ok(Some("Legal".into())));
    assert_eq!(ask("Custom", [1008.0, 612.0], None), Ok(Some("LegalSmall".into())), "another name finds the size, either way round");
    assert_eq!(ask("A4", a4, None), Ok(Some("A4".into())), "a PPD rounds to whole points");
    assert_eq!(ask("A4", a4, Some("A4")), Ok(Some("A4".into())));
    assert!(ask("A4", a4, Some("Legal")).unwrap_err().contains("`media` and `paper` name different sizes"));
    assert!(ask("A4", a4, Some("Nope")).unwrap_err().contains("does not advertise"));
    assert!(ask("Tabloid", [792.0, 1224.0], None).unwrap_err().contains("the printer does not offer Tabloid"));
    let silent = craft_print::cups::MediaCatalog::default();
    assert_eq!(offered("file.print", &silent, "Tabloid", [792.0, 1224.0], None).unwrap(), None);
    let roll =
        format!("{OFFICE}*VariablePaperSize: True\n*ParamCustomPageSize Width: 1 points 100 700\n*ParamCustomPageSize Height: 2 points 100 5000\n");
    let roll = craft_print::cups::parse_ppd_media(&roll);
    assert_eq!(offered("file.print", &roll, "a custom paper", [3000.0, 300.0], None).unwrap().unwrap(), "Custom.300x3000");
}

/// #2451: a landscape page on legal paper is sent as a landscape legal sheet with the queue's key for legal, and isn't
/// shrunk to letter.
#[test]
fn a_landscape_page_on_legal_paper_is_sent_as_legal() {
    let mut s = session(792.0, 612.0, 1);
    let p = json!({"printer": "Office", "paper": {"size": "legal"}, "orientation": "landscape", "scaling": "exact"});
    let printer: Printer = Box::new(|name, size| {
        assert_eq!((name, size), ("Legal", [612.0, 1008.0]));
        Ok(Answer { told: true, key: Some("Legal".into()), margins: Some([18.0, 12.0, 18.0, 12.0]), unlisted: false })
    });
    let (sheets, _, _, command) = made(&s, &p, printer);
    assert!(near(sheets[0], [1008.0, 612.0]) && sheets.len() == 1);
    assert!(command.contains(&"media=Legal".to_owned()) && command.contains(&"print-scaling=none".to_owned()), "{command:?}");
    // The same job, for a queue nobody can name a paper to: the sheet is legal, and the result says so.
    let (sent, result) = printed(&mut s, &json!({"paper": {"size": "legal"}, "orientation": "landscape"}));
    assert!(near(sizes(&sent[0])[0], [1008.0, 612.0]));
    assert_eq!(result["paper"], json!({"name": "Legal", "width": 1008.0, "height": 612.0, "orientation": "landscape"}));
    assert_eq!(warned(&result, "can't be told the paper"), cfg!(unix), "{result}");
}

/// Every way a job goes on named, custom and default paper, with the printer's margins known, unknown and none: pages the
/// printer must not fit again are fitted here to what it reaches; pages fitted on paper whose margins nobody knows are left to
/// the printer; all others keep their size, with a warning when the margins aren't known.
#[test]
fn nothing_is_cut_by_unknown_margins_without_a_word() {
    use craft_print::Scaling;
    let s = session(612.0, 792.0, 2);
    let papers = [
        json!({"size": "letter"}),
        json!({"size": "custom", "width": 500, "height": 700}),
        json!({"size": "custom"}),
        json!({"size": "custom", "height": 400, "transverse": true}),
    ];
    let fitted = [json!({}), json!({"orientation": "landscape"}), json!({"thumbnails": {"perSheet": 4}})];
    let tiled = json!({"scale": {"width": 200, "height": 200}, "tile": {"mode": "auto"}});
    let sized = [json!({"scaling": "exact"}), json!({"scale": {"width": 50}}), tiled];
    for paper in &papers {
        for (way, fits) in fitted.iter().map(|way| (way, true)).chain(sized.iter().map(|way| (way, false))) {
            let mut p = way.clone();
            p["paper"] = paper.clone();
            for margins in [None, Some([0.0; 4]), Some([18.0, 12.0, 15.0, 36.0])] {
                let (_, scaling, warnings, _) = made(&s, &p, has_all(margins));
                assert_eq!(scaling, if fits && margins.is_none() { Scaling::ShrinkToFit } else { Scaling::Exact }, "{p} {margins:?}");
                assert_eq!(about_margins(&warnings), !fits && margins.is_none(), "{p} {margins:?}: {warnings:?}");
            }
            // A printer that doesn't list the paper may lack it, and would fit the pages on another: only a job that keeps its
            // size is refused then.
            let unlisted: Printer = Box::new(|_, _| Ok(Answer { told: true, unlisted: true, ..Answer::default() }));
            let (_, scaling, warnings, _) = made(&s, &p, unlisted);
            assert!(scaling == Scaling::Exact && about_margins(&warnings), "{p}: {warnings:?}");
        }
    }
}

/// A custom size is laid out for the margins the printer has on it: automatic sides hold them as well, as long as the printer
/// has paper that large, and they stop growing.
#[test]
fn a_custom_size_is_laid_out_for_the_margins_the_printer_has_on_it() {
    let s = session(600.0, 800.0, 1);
    let edges = [18.0, 12.0, 15.0, 36.0];
    let automatic = json!({"paper": {"size": "custom"}, "scaling": "exact"});
    // The sheet, and what is cut: with the margins known a page is cut by them, or not at all.
    let (sheets, _, warnings, _) = made(&s, &automatic, has_all(Some(edges)));
    assert!(near(sheets[0], [633.0, 848.0]) && warnings.is_empty(), "{sheets:?} {warnings:?}");
    let fixed = json!({"paper": {"size": "custom", "width": 600, "height": 800}, "scaling": "exact"});
    let (sheets, _, warnings, _) = made(&s, &fixed, has_all(Some(edges)));
    assert!(near(sheets[0], [600.0, 800.0]) && warnings[0].contains("left, right, top and bottom sides are cut off"), "{warnings:?}");
    let tiled = json!({"paper": {"size": "custom", "width": 600, "height": 800}, "scaling": "exact", "tile": {"mode": "auto"}});
    assert_eq!(made(&s, &tiled, has_all(Some([0.0; 4]))).0.len(), 1);
    assert_eq!(made(&s, &tiled, has_all(Some(edges))).0.len(), 4, "each sheet shows less than the page");

    // The printer has the pages' own size and nothing larger: the sides stay, and the margins are taken from them.
    let own_size = |larger: fn() -> crate::Result<Answer>| -> Printer {
        Box::new(move |_, size| {
            let own = Answer { told: true, key: Some("Own".into()), margins: Some(edges), unlisted: false };
            if near(size, [600.0, 800.0]) { Ok(own) } else { larger() }
        })
    };
    let refused: fn() -> crate::Result<Answer> = || Err(crate::cmd::bad("file.print", "the printer does not offer it"));
    let unlisted: fn() -> crate::Result<Answer> = || Ok(Answer { told: true, unlisted: true, ..Answer::default() });
    for larger in [refused, unlisted] {
        let (sheets, _, warnings, command) = made(&s, &automatic, own_size(larger));
        assert!(near(sheets[0], [600.0, 800.0]) && warnings[0].contains("cut off"), "{sheets:?} {warnings:?}");
        assert!(command.contains(&"media=Own".to_owned()), "{command:?}");
    }
    // It cuts the larger size from a roll and doesn't say what it reaches of it.
    let roll = own_size(|| Ok(Answer { told: true, key: Some("Roll".into()), ..Answer::default() }));
    let (sheets, _, warnings, command) = made(&s, &automatic, roll);
    assert!(near(sheets[0], [633.0, 848.0]) && about_margins(&warnings), "{sheets:?} {warnings:?}");
    assert!(command.contains(&"media=Roll".to_owned()), "{command:?}");

    // Margins that grow with the sheet have no size they fit: the job is still made.
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    let growing: Printer = Box::new(move |_, size| {
        count.set(count.get() + 1);
        Ok(Answer { told: true, key: Some("Paper".into()), margins: Some([size[0] / 4.0, 0.0, size[0] / 4.0, 0.0]), unlisted: false })
    });
    let (sheets, ..) = made(&s, &automatic, growing);
    assert!(near(sheets[0], [600.0, 800.0]) && asked.get() < 10, "{sheets:?} {}", asked.get());
    // Margins the job gives are the ones used.
    let mut given = automatic.clone();
    given["imageable"] = json!([1, 2, 3, 4]);
    assert!(near(made(&s, &given, has_all(Some(edges))).0[0], [604.0, 806.0]));
}

/// The margins of a paper that is listed lying on its side are turned with it, and another size has none of them.
#[test]
fn the_margins_of_a_paper_listed_on_its_side_are_turned() {
    use crate::cmd::PrintPaper;
    let [left, top, right, bottom] = [10.0, 20.0, 30.0, 40.0];
    let on = |listed: [f64; 2], size: [f64; 2]| {
        PrintPaper { width: listed[0], height: listed[1], label: None, margins: Some([left, top, right, bottom]) }.margins_on(size)
    };
    let (upright, lying) = ([612.0, 1008.0], [1008.0, 612.0]);
    assert_eq!(on([612.5, 1007.5], upright), Some([left, top, right, bottom]));
    // A landscape sheet on that paper lies as it is listed, so its margins are the listed ones again.
    let turned = on(lying, upright).unwrap();
    assert_eq!(turned, [top, right, bottom, left]);
    assert_eq!(designcraft_pdf::sheets::turned_margins(turned, true), [left, top, right, bottom]);
    assert_eq!(on(upright, lying), Some([bottom, left, top, right]));
    assert_eq!(on([595.0, 842.0], upright), None);
}

/// What a Windows driver's list says of a sheet: the widest margins of the forms of its size, whichever way they are listed,
/// none when one of them has none, and that the size isn't listed.
#[test]
fn a_windows_printer_is_read_from_its_list_of_papers() {
    use craft_print::{WindowsPaper, WindowsPaperCatalog};
    let paper = |width: u32, height: u32, margins: Option<[f64; 4]>| WindowsPaper { key: String::new(), name: String::new(), width, height, margins };
    let points = |mm: [f64; 4]| mm.map(|mm| mm * 72.0 / 25.4);
    let close = |a: Option<[f64; 4]>, b: [f64; 4]| a.is_some_and(|a| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9));
    let (a4, a3) = ([595.276, 841.89], [841.89, 1190.55]);
    // craft-print lists left, bottom, right and top.
    let mut catalog = WindowsPaperCatalog { default_key: None, papers: vec![paper(210_000, 297_000, Some([1.0, 2.0, 3.0, 4.0]))] };
    let answer = answer_of(Some(&catalog), a4);
    assert!(answer.told && !answer.unlisted && close(answer.margins, points([1.0, 4.0, 3.0, 2.0])), "{answer:?}");
    catalog.papers.push(paper(210_100, 297_000, Some([5.0, 0.0, 0.0, 0.0])));
    assert!(close(answer_of(Some(&catalog), a4).margins, points([5.0, 4.0, 3.0, 2.0])));
    let missing = answer_of(Some(&catalog), a3);
    assert!(missing.unlisted && missing.margins.is_none());
    catalog.papers.push(paper(297_000, 210_000, None));
    let unknown = answer_of(Some(&catalog), a4);
    assert!(!unknown.unlisted && unknown.margins.is_none());
    assert!(answer_of(None, a4).unlisted, "a driver that lists nothing");
}

/// A scale without a known paper: the sheet has the size the page prints at, and the job says the paper isn't known. Fitted
/// pages lose nothing there.
#[test]
fn a_scaled_page_on_unknown_paper_keeps_its_edges() {
    let mut s = session(300.0, 400.0, 1);
    let (sent, result) = printed(&mut s, &json!({"scale": {"width": 200, "height": 150}}));
    assert!(near(sizes(&sent[0])[0], [600.0, 600.0]) && warned(&result, "paper size is not known"), "{result}");
    assert!(!warned(&result, "cut off") && !warned(&result, MARGINS_UNKNOWN), "{result}");
    let layout = s.execute("file.printLayout", &json!({"scale": {"width": 200, "height": 150}})).unwrap();
    assert_eq!((&layout["paper"]["width"], layout["warnings"].as_array().unwrap().len()), (&json!(600.0), 1), "{layout}");
    let (_, result) = printed(&mut s, &json!({"orientation": "landscape"}));
    assert!(!warned(&result, "paper size is not known"), "{result}");
}

/// Tiles on both sides of the paper can't be joined: the job, its layout and its summary say so where a page is tiled.
#[test]
fn two_sided_tiles_are_warned_of() {
    let mut s = session(612.0, 792.0, 1);
    for (tile, paper, duplex, says) in [
        ("auto", "a6", "longEdge", true),
        ("autoJustified", "a6", "shortEdge", true),
        ("manual", "a6", "longEdge", true),
        ("auto", "a6", "off", false),
        ("auto", "a6", "default", false),
        ("off", "a6", "longEdge", false),
        ("auto", "tabloid", "longEdge", false),
    ] {
        let p = json!({"paper": {"size": paper}, "scaling": "exact", "tile": {"mode": tile}, "duplex": duplex});
        let (_, job) = printed(&mut s, &p);
        let [layout, summary] = ["file.printLayout", "file.printSummary"].map(|id| s.execute(id, &p).unwrap());
        for result in [&job, &layout, &summary] {
            assert_eq!(warned(result, "both sides of the paper"), says, "{p}: {result}");
        }
        // Nobody has asked a printer, which on Windows the job itself does.
        for result in [&layout, &summary].into_iter().chain(cfg!(unix).then_some(&job)) {
            assert!(warned(result, MARGINS_UNKNOWN), "{p}: {result}");
        }
    }
}

/// Without a key that needs sheets the job is the one it was: the same bytes, scaling and no paper.
#[test]
fn a_job_without_paper_keys_stays_as_it_is() {
    let mut s = session(300.0, 200.0, 2);
    let plain = json!({"created": 0});
    let (before, result) = printed(&mut s, &plain);
    assert_eq!((&result["paper"], &result["sheets"]), (&Value::Null, &json!(2)));
    for idle in [
        json!({"paper": {"size": "default"}, "orientation": "auto", "tile": {"mode": "off"}}),
        json!({"position": "topLeft"}),
        json!({"scaling": "shrinkToFit", "tileZeroPoint": [5, 5]}),
    ] {
        let mut p = plain.clone();
        p.as_object_mut().unwrap().extend(idle.as_object().unwrap().clone());
        let (sent, result) = printed(&mut s, &p);
        assert!(sent == before, "{p}");
        assert_eq!(warned(&result, "`position` has no effect with scale to fit"), idle.get("position").is_some(), "{result}");
    }
}

/// Keys that rule each other out, unknown names and numbers out of range send nothing and say why.
#[test]
fn wrong_paper_keys_are_refused() {
    let mut s = session(841.89, 1190.55, 1);
    let exact = |tile: Value| json!({"paper": {"size": "letter"}, "scaling": "exact", "tile": tile});
    for (p, says) in [
        (json!({"paper": {"size": "foolscap"}}), "unknown paper `foolscap` (letter, legal"),
        (json!({"paper": "letter"}), "`paper` is an object"),
        (json!({"paper": {"size": "a4", "colour": 1}}), "unknown `paper.colour`"),
        (json!({"paper": {"size": "a4", "offset": 5}}), "`paper.offset` applies to a custom size only"),
        (json!({"paper": {"size": "custom", "width": 5}}), "`paper.width` must be between 7.2 and 14400 pt"),
        (json!({"paper": {"size": "custom", "height": 99999}}), "`paper.height` must be between 7.2 and 14400 pt"),
        (json!({"paper": {"size": "custom", "height": "tall"}}), "`paper.height` must be between"),
        (json!({"paper": {"size": "custom", "width": 300, "offset": 301}}), "`paper.offset` must be between 0 and 300 pt"),
        (json!({"paper": {"size": "custom", "gap": -1}}), "`paper.gap` must be between 0"),
        (json!({"orientation": "sideways"}), "`orientation` is one of auto, portrait"),
        (json!({"position": 3}), "`position` is one of center"),
        (json!({"scale": {"width": 0}}), "`scale.width` must be between 1 and 1000 percent"),
        (json!({"scale": {"height": 1001}}), "`scale.height` must be between 1 and 1000 percent"),
        (json!({"scale": {"width": 50}, "scaling": "shrinkToFit"}), "exclude each other"),
        (json!({"paper": {"size": "letter"}, "tile": {"mode": "auto"}}), "`tile` needs `scaling` \"exact\" or `scale`"),
        (json!({"scaling": "exact", "tile": {"mode": "auto"}}), "`tile` needs a paper size"),
        (exact(json!({"mode": "auto", "overlap": 400})), "less than half the shorter side of the tile"),
        (exact(json!({"mode": "auto", "overlap": -1})), "`tile.overlap` must be between 0"),
        (exact(json!({"mode": "spiral"})), "`tile.mode` is one of off, auto, autoJustified, manual"),
        (json!({"paper": {"size": "us-business-card"}, "scale": {"width": 1000, "height": 1000}, "tile": {"mode": "auto"}}), "the limit is 1024"),
        (json!({"tileZeroPoint": [1]}), "`tileZeroPoint` must be [x, y]"),
        (json!({"tileZeroPoint": [1, 1e300]}), "`tileZeroPoint` must be [x, y]"),
        (json!({"thumbnails": {"perSheet": 3}}), "must be one of 2, 4, 6, 9, 12, 16, 20, 25"),
        (json!({"thumbnails": {}}), "must be one of 2, 4"),
        // `file.exportPdf` has a key of the same name, a switch.
        (json!({"thumbnails": true}), "`thumbnails` prints several small pages on each sheet: {\"perSheet\": how many}, not true"),
        (json!({"thumbnails": false}), "`thumbnails` prints several small pages on each sheet"),
        (json!({"thumbnails": 4}), "`thumbnails` prints several small pages on each sheet"),
        (json!({"thumbnails": {"perSheet": 4, "columns": 2}}), "unknown `thumbnails.columns`"),
        (json!({"paper": {"size": "custom", "width": 300, "offset": 300}}), "`paper.offset` leaves no room"),
        (
            json!({"paper": {"size": "custom", "width": 300, "offset": 300}, "scaling": "exact", "tile": {"mode": "auto"}}),
            "`paper.offset` leaves no room",
        ),
        (json!({"thumbnails": {"perSheet": 4}, "scale": {"width": 50}}), "can't be combined with `scale` or `tile`"),
        (json!({"thumbnails": {"perSheet": 4}, "scaling": "exact", "tile": {"mode": "manual"}}), "can't be combined with `scale` or `tile`"),
        (json!({"thumbnails": {"perSheet": 4}, "colorMode": "separations"}), "each plate needs a sheet of its own"),
    ] {
        let refused = refusal(&mut s, &p);
        assert!(refused.contains(says), "{p}: {refused}");
        let mut dry = p.clone();
        dry["dryRun"] = json!(true);
        assert_eq!(s.execute("file.print", &dry).unwrap_err().to_string(), refused, "{p}");
    }
}

/// Thumbnails leave marks and bleed out and say so; each job of a split one holds whole sheets; and a book read from the
/// right fills its sheets from there.
#[test]
fn thumbnails_of_a_long_document() {
    let mut s = session(612.0, 792.0, 10);
    s.edit(|d, _| {
        d.settings.bleed = [9.0; 4];
        d.settings.right_to_left_binding = true;
        Ok(Value::Null)
    })
    .unwrap();
    let mut p = json!({"thumbnails": {"perSheet": 4}, "paper": {"size": "letter"}, "marks": true, "bleed": true});
    let (sent, result) = printed(&mut s, &p);
    assert_eq!((sent.len(), &result["pages"], &result["sheets"]), (1, &json!(10), &json!(3)));
    assert!(warned(&result, "aren't printed with thumbnails"), "{result}");
    p["previewSheet"] = json!(3);
    let layout = s.execute("file.printLayout", &p).unwrap();
    let sheet = &layout["sheets"][0];
    assert_eq!((&sheet["pages"], &sheet["positions"]), (&json!(["9", "10"]), &json!([9, 10])));
    let [first, second] = [0, 1].map(|at| sheet["thumbnails"][at][0].as_f64().unwrap());
    assert!(first > second, "{sheet}");
    p["pagesPerJob"] = json!(5);
    let (sent, result) = printed(&mut s, &p);
    assert_eq!((sent.len(), &result["sheets"]), (3, &json!(3)));
    assert_eq!(s.execute("file.printLayout", &p).unwrap()["sheetCount"], 3);
}

/// On how many sides of paper each job of `p` goes.
fn sides(s: &Session, p: &Value) -> Vec<usize> {
    split(s, p).into_iter().map(|(sides, _)| sides).collect()
}

/// On how many sides of paper each job of `p` goes, and how many pages it holds.
fn split(s: &Session, p: &Value) -> Vec<(usize, usize)> {
    let (doc, keys) = (&s.doc().unwrap().doc, SheetKeys::parse("file.print", p).unwrap());
    let opts = export::options_for("file.print", p, doc.page_count()).unwrap();
    let order = PageOrder::parse("file.print", p, opts.spreads).unwrap();
    let sheets = Sheets::find("file.print", p, &keys, Ask::Nobody, None).unwrap();
    let per_job = groups::pages_per_job("file.print", p).unwrap();
    let sharing = groups::Sharing { keys: &keys, sheets: sheets.as_ref(), opts: &opts, film: Film::default() };
    let jobs = visible_jobs(doc, &s.cache, p, &opts, &order).unwrap().list;
    let split = jobs.into_iter().flat_map(|(title, pages)| sharing.split(doc, title, pages, per_job));
    let on_paper = |pages| {
        let opts = PdfOptions { pages, ..opts.clone() };
        match &sheets {
            Some(sheets) => sheets.lay_out(doc, &opts, Film::default(), None).unwrap().plan.sheets.len(),
            None => designcraft_pdf::page_sheets(doc, &opts).unwrap().len(),
        }
    };
    split.map(|(_, pages)| (on_paper(pages.clone()), pages.map_or(doc.page_count(), |pages| pages.len()))).collect()
}

/// Whatever is on the sides of the paper, a split job takes the sheets the whole one does: no side is filled only in part
/// because of the split, and a job before the last ends on a front only where tiles leave no back to end on near the limit.
#[test]
fn a_split_job_parts_no_sheet_of_paper() {
    // On A5 at full size the pages take these numbers of sheets.
    let tiles = [3, 1, 2, 1, 3, 1, 1];
    let document = |turned: bool, facing: bool| {
        let mut s = Session::new();
        let pages = if facing { 2 * tiles.len() - 1 } else { tiles.len() };
        s.execute("file.new", &json!({"width": 400, "height": 500, "pages": pages, "facingPages": facing})).unwrap();
        s.edit(|d, _| {
            for (at, spread) in d.spreads.iter_mut().enumerate() {
                for page in &mut std::sync::Arc::make_mut(spread).pages {
                    page.height = 400.0 * tiles[at] as f64 + 50.0;
                    if turned && at % 3 == 1 {
                        (page.width, page.height) = (900.0, 300.0);
                    }
                }
            }
            Ok(Value::Null)
        })
        .unwrap();
        for spread in [0, 1, 3, 4, 6] {
            let id = s.execute("frame.create", &json!({"spread": spread, "rect": [20, 20, 120, 120]})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        }
        s
    };
    let tiled = json!({"paper": {"size": "a5"}, "imageable": [9, 9, 9, 9], "scaling": "exact", "tile": {"mode": "auto"}});
    let roll = json!({"paper": {"size": "custom", "height": 500}, "orientation": "landscape", "scaling": "exact", "tile": {"mode": "auto"}});
    let thumbnails = |count: u8| json!({"paper": {"size": "a4"}, "thumbnails": {"perSheet": count}});
    let orders = [
        json!({}),
        json!({"reverseOrder": true}),
        json!({"sequence": "odd"}),
        json!({"pages": "2-6"}),
        json!({"printBlankPages": false}),
        json!({"copies": 2, "collate": false}),
    ];
    for (turned, spreads) in [(false, false), (true, false), (false, true)] {
        let mut s = document(turned, spreads);
        for way in [json!({}), thumbnails(2), thumbnails(4), tiled.clone(), roll.clone()] {
            for (order, duplex) in orders.iter().flat_map(|order| [(order, "off"), (order, if turned { "shortEdge" } else { "longEdge" })]) {
                let mut p = way.clone();
                p["duplex"] = json!(duplex);
                p.as_object_mut().unwrap().extend(order.as_object().unwrap().clone());
                if spreads {
                    // Odd and even go by pages.
                    (p["spreads"], p["sequence"]) = (json!(true), json!("all"));
                }
                let whole: usize = sides(&s, &p).iter().sum();
                for limit in 1..=4 {
                    p["pagesPerJob"] = json!(limit);
                    let split = split(&s, &p);
                    let jobs: Vec<usize> = split.iter().map(|(sides, _)| *sides).collect();
                    let context = format!("{split:?} of {whole} for {p}, turned {turned}");
                    for (at, _) in jobs.iter().rev().skip(1).rev().enumerate().filter(|(_, sides)| duplex != "off" && *sides % 2 == 1) {
                        // No job that ends within four pages of this one's end would have made the sides even.
                        let near = split[at + 1..].iter().scan(0, |past, (sides, pages)| {
                            *past += pages;
                            (*past <= 4).then_some(sides)
                        });
                        assert!(!way["tile"].is_null() && near.into_iter().all(|sides| sides % 2 == 0), "{context}");
                    }
                    // The first page of a job says how its sheets stand and an automatic side holds its largest page, so pages of
                    // several widths can take other tiles in a split job.
                    if way["tile"].is_null() || !(turned || spreads) {
                        assert_eq!(jobs.iter().sum::<usize>(), whole, "{context}");
                    }
                    let layout = s.execute("file.printLayout", &p).unwrap();
                    assert_eq!(layout["sheetCount"], jobs.iter().sum::<usize>(), "{context}");
                    let summary = s.execute("file.printSummary", &p).unwrap();
                    let listed = summary["groups"].as_array().unwrap().iter().flat_map(|group| group["lines"].as_array().unwrap());
                    let sheets = listed.filter(|line| line["key"] == "sheets").filter_map(|line| line["value"].as_str()?.parse::<usize>().ok());
                    assert!(sheets.into_iter().all(|sheets| layout["sheetCount"] == sheets), "{context}: {summary}");
                    // Making the PDFs takes long, so few are made.
                    if limit == 1 && duplex == "longEdge" && !spreads && *order == json!({}) {
                        let sent: Vec<usize> = printed(&mut s, &p).0.iter().map(|pdf| sizes(pdf).len()).collect();
                        assert_eq!(sent, jobs, "{context}");
                    }
                }
            }
        }
    }
}

/// A page on an odd number of sides moves every page after it to the other side of the paper. The job is split all the same,
/// with a blank back at the end of a job, as it is when the jobs asked for would take more sheets than a job can have.
#[test]
fn a_job_is_split_where_no_page_ends_on_a_back() {
    let (one, two) = (|n: usize| vec![1usize; n], |n: usize| vec![2usize; n]);
    for (tiles, limit) in [
        ([one(1), two(40)].concat(), 5),
        ([vec![3], two(10), one(1), two(10)].concat(), 5),
        ([two(12), one(1), two(12)].concat(), 1),
        ([one(1), vec![4; 2600]].concat(), 100),
        (vec![16; 700], 999),
    ] {
        let mut s = session(400.0, 500.0, tiles.len());
        s.edit(|d, _| {
            for (spread, tiles) in d.spreads.iter_mut().zip(&tiles) {
                std::sync::Arc::make_mut(spread).pages[0].height = 500.0 * *tiles as f64 - 80.0;
            }
            Ok(Value::Null)
        })
        .unwrap();
        let p = json!({"paper": {"size": "custom", "width": 400, "height": 500}, "imageable": [0, 0, 0, 0], "scaling": "exact",
            "duplex": "longEdge", "tile": {"mode": "auto"}, "pagesPerJob": limit});
        let context = format!("{:?}… at {limit}", &tiles[..4]);
        let (sides, pages): (Vec<usize>, Vec<usize>) = split(&s, &p).into_iter().unzip();
        assert_eq!(sides.iter().sum::<usize>(), tiles.iter().sum::<usize>(), "{context}: every tile prints");
        assert_eq!(pages.iter().sum::<usize>(), tiles.len(), "{context}: every page prints once");
        assert!(pages.iter().all(|pages| *pages <= limit + 4), "{context}: {pages:?}");
        assert!(sides.iter().all(|sides| *sides <= 10_240), "{context}: {sides:?}");
        // One job in two at most ends on a front: the blank back sets the pages after it right.
        assert!(sides.iter().filter(|sides| *sides % 2 == 1).count() <= 2, "{context}: {sides:?}");
        assert_eq!(s.execute("file.printLayout", &p).unwrap()["sheetCount"], sides.iter().sum::<usize>(), "{context}");
    }
}

/// Pages made as pictures go on sheets as the others do: every plate of a page takes as many sheets as the page would, and
/// a page without ink takes none.
#[test]
fn plates_and_pictures_are_tiled_too() {
    let mut s = session(400.0, 300.0, 3);
    let id = s.execute("frame.create", &json!({"rect": [20, 20, 380, 280]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
    let tiled = json!({"paper": {"size": "a6"}, "orientation": "landscape", "scaling": "exact", "tile": {"mode": "auto"}, "pages": "1"});
    let (_, plain) = printed(&mut s, &tiled);
    assert_eq!(plain["sheets"], 2, "{plain}");
    for look in [
        json!({"colorMode": "separations", "plateResolution": 150}),
        json!({"colorMode": "separations", "plateResolution": 150, "separationsOutput": "proof"}),
        json!({"colorMode": "rgb", "simulateOverprint": true, "plateResolution": 150}),
        json!({"asBitmap": true, "bitmapResolution": 72}),
    ] {
        let mut p = tiled.clone();
        p.as_object_mut().unwrap().extend(look.as_object().unwrap().clone());
        let (sent, result) = printed(&mut s, &p);
        assert_eq!(result["sheets"].as_u64().unwrap(), result["pages"].as_u64().unwrap() * 2, "{result}");
        assert!(sizes(&sent[0]).iter().all(|size| near(*size, [419.528, 297.638])), "{result}");
    }
    let blank = json!({"colorMode": "separations", "plateResolution": 150, "paper": {"size": "a6"}, "pages": "2-3"});
    assert!(refusal(&mut s, &blank).contains("no page has ink on a plate that prints"));
}

/// The settings a document keeps come back, the ones of one job are refused, and a job's own key takes the place of the
/// stored ones it rules out.
#[test]
fn stored_paper_settings_give_way_to_the_jobs() {
    let mut s = session(612.0, 792.0, 2);
    let settings = json!({
        "paper": {"size": "custom", "width": 700, "offset": 20}, "orientation": "landscape", "position": "topLeft",
        "scale": {"width": 80, "height": 90}, "tile": {"mode": "auto", "overlap": 10},
    });
    let store = |s: &mut Session, settings: &Value| s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings}));
    store(&mut s, &settings).unwrap();
    assert_eq!(s.execute("document.outputSettings", &json!({"kind": "print"})).unwrap()["settings"], settings);
    for (key, value) in [("tileZeroPoint", json!([1, 2])), ("media", json!("A4")), ("paperSize", json!([10, 10])), ("imageable", json!([1, 1, 1, 1]))]
    {
        assert!(store(&mut s, &json!({key: value})).unwrap_err().to_string().contains("chosen per job"), "{key}");
    }
    assert!(store(&mut s, &json!({"scale": {"width": 5000}})).is_err());
    for given in [
        json!({}),
        json!({"scaling": "shrinkToFit"}),
        json!({"scaling": "exact"}),
        json!({"paper": {"size": "a4"}}),
        json!({"thumbnails": {"perSheet": 2}}),
        json!({"tile": {"mode": "manual"}}),
        json!({"tile": null, "position": null}),
    ] {
        let mut p = given.clone();
        p["useDocumentSettings"] = json!(true);
        printed(&mut s, &p);
    }
    store(&mut s, &json!({"scaling": "shrinkToFit", "thumbnails": {"perSheet": 4}})).unwrap();
    for given in [json!({"scale": {"width": 50, "height": 50}}), json!({"colorMode": "gray"}), json!({"paper": {"size": "a3"}})] {
        let mut p = given.clone();
        p["useDocumentSettings"] = json!(true);
        printed(&mut s, &p);
    }
    // Thumbnails stay beside every setting the job could print them with, and only then.
    let separations = |output: &str| json!({"colorMode": "separations", "separationsOutput": output, "plateResolution": 150});
    let on_one_sheet = json!({"colorMode": "unchanged", "thumbnails": {"perSheet": 2}});
    for (stored, given, together) in [
        (on_one_sheet.clone(), separations("proof"), true),
        (on_one_sheet.clone(), separations("plates"), false),
        (on_one_sheet, json!({"colorMode": "separations"}), false),
        (separations("proof"), json!({}), true),
        (separations("proof"), json!({"colorMode": "separations"}), true),
        (separations("proof"), json!({"separationsOutput": "plates"}), false),
        (separations("proof"), json!({"separationsOutput": null}), false),
        (separations("proof"), json!({"colorMode": "gray"}), true),
        (separations("plates"), json!({"separationsOutput": "proof", "thumbnails": {"perSheet": 2}}), true),
    ] {
        let mut stored = stored.clone();
        if stored["separationsOutput"] != "plates" {
            stored["thumbnails"] = json!({"perSheet": 2});
        }
        store(&mut s, &stored).unwrap();
        let mut p = given.clone();
        p["useDocumentSettings"] = json!(true);
        let layout = s.execute("file.printLayout", &p).unwrap_or_else(|why| panic!("{why}: {given} over {stored}"));
        let pages = layout["sheets"][0]["positions"].as_array().unwrap().len();
        assert_eq!(pages > 1, together, "{given} over {stored}: {layout}");
    }
    // A booklet has a paper and an orientation of its own.
    store(&mut s, &settings).unwrap();
    let booklet = s.execute("file.bookletPlan", &json!({"useDocumentSettings": true, "paper": "A4"}));
    assert!(booklet.is_ok(), "{booklet:?}");
}

/// The tile of Tile › Manual starts where the rulers have their zero, on each page the same when pages print one by one.
#[test]
fn the_manual_tile_starts_at_the_rulers_zero() {
    let mut d = Document::new(&NewDocument { width: 600.0, height: 800.0, pages: 3, facing_pages: true, ..Default::default() });
    let spread = d.spreads[1].bounds();
    let pages: Vec<Rect> = d.spreads[1].pages.iter().map(|page| page.bounds()).collect();
    let mut starts = |origin, zero: [f64; 2]| {
        d.settings.ruler_origin = origin;
        d.settings.zero_point = zero;
        [spread, pages[0], pages[1]].map(|trim| tile_zero_point(&d, 1, trim))
    };
    assert_eq!(starts(RulerOrigin::Spread, [200.0, 300.0]), [[200.0, 300.0]; 3]);
    assert_eq!(starts(RulerOrigin::Spread, [700.0, 0.0]), [[700.0, 0.0], [100.0, 0.0], [100.0, 0.0]]);
    assert_eq!(starts(RulerOrigin::Page, [50.0, 60.0])[1..], [[50.0, 60.0]; 2]);
    assert_eq!(starts(RulerOrigin::Spine, [0.0, 0.0]), [[600.0, 0.0], [0.0, 0.0], [0.0, 0.0]]);
}

/// The named papers have ids that `paper.size` takes.
#[test]
fn every_listed_paper_can_be_named() {
    let mut s = session(100.0, 100.0, 1);
    let listed = s.execute("file.paperSizes", &json!({})).unwrap();
    let mut ids = std::collections::HashSet::new();
    for size in listed["sizes"].as_array().unwrap() {
        let id = size["id"].as_str().unwrap();
        assert!(ids.insert(id.to_owned()), "{id} twice");
        let layout = s.execute("file.printLayout", &json!({"paper": {"size": id}, "orientation": "portrait"})).unwrap();
        assert_eq!((&layout["paper"]["width"], &layout["paper"]["label"]), (&size["width"], &size["name"]), "{id}");
    }
    assert!(ids.contains("letter") && ids.contains("legal-half") && ids.contains("a4"));
}
