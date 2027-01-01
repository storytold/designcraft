//! The Print dialog's preview against `file.printLayout`, and in the dialog.

use super::super::super::table_layout_kit as kit;
use super::*;
use designcraft_engine::Session;
use designcraft_engine::cmd::PrintPaper;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

type Harness = egui_kittest::Harness<'static, DesignApp>;

/// A session with six facing pages of `width` × 400 points and a bleed of 9 points.
fn session(width: f64) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": width, "height": 400, "pages": 6, "facingPages": true})).unwrap();
    s.edit(|d, _| {
        d.settings.bleed = [9.0; 4];
        Ok(())
    })
    .unwrap();
    s
}

/// The layout of `params` on `paper`, and its model.
fn laid_out(s: &mut Session, mut params: Value, paper: Option<PrintPaper>) -> (Value, PreviewModel) {
    if let Some(paper) = &paper {
        params["paperSize"] = json!([paper.width, paper.height]);
        params["imageable"] = json!(paper.margins);
    }
    let layout = s.execute("file.printLayout", &params).unwrap();
    let source = Source { doc: (0, 0), params, paper: PaperDraft { paper, ..Default::default() }, language: "en".into() };
    let model = PreviewModel::new(&layout, &source, Unit::Points);
    (layout, model)
}

fn letter(margin: f64) -> Option<PrintPaper> {
    Some(PrintPaper { width: 612.0, height: 792.0, label: Some("Letter".into()), margins: Some([margin; 4]) })
}

/// The model holds what the layout lists: each page of a spread in its box, the count, the bleed, every mark, and an overflow
/// exactly when the layout has one.
#[test]
fn the_model_holds_what_the_layout_lists() {
    let mut s = session(400.0);
    let (mut spreads_seen, mut overflowed) = (0, 0);
    for (spreads, bleed, scaling) in [(false, false, "exact"), (true, false, "exact"), (true, true, "shrinkToFit"), (true, true, "exact")] {
        for number in 1..=4 {
            let marks = json!({"crop": bleed, "bleed": bleed, "registration": bleed, "colorBars": bleed, "pageInfo": bleed});
            let params = json!({"spreads": spreads, "bleed": bleed, "scaling": scaling, "marks": marks, "previewSheet": number});
            let (layout, model) = laid_out(&mut s, params, letter(12.0));
            let listed = &layout["sheets"][0];
            assert_eq!(model.pages.len(), listed["pageBoxes"].as_array().unwrap().len(), "{layout}");
            let printed = rect(&listed["trim"]).unwrap().expand(0.01);
            assert!(model.pages.iter().all(|page| printed.contains_rect(page.at)), "{layout}");
            assert_eq!(model.count, layout["sheetCount"], "{layout}");
            assert_eq!(model.bleed.is_some(), bleed, "{layout}");
            let shapes = &listed["markShapes"];
            let lists = |key: &str| shapes[key].as_array().map_or(0, Vec::len);
            let marks = &model.marks;
            assert_eq!([marks.lines.len(), marks.circles.len(), marks.bars.len()], ["lines", "circles", "bars"].map(lists), "{layout}");
            assert_eq!((marks.bars.is_empty(), marks.info.is_none()), (!bleed, !bleed), "{layout}");
            // A spread is wider than tall, so it lies across the paper.
            let corner = if model.pages.len() == 2 { pos2(780.0, 600.0) } else { pos2(600.0, 780.0) };
            assert_eq!(model.printable.unwrap(), Rect::from_min_max(pos2(12.0, 12.0), corner));
            let warned = layout["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).find(|text| PRINT_OVERFLOW_WARNINGS.contains(text));
            assert_eq!(model.fit.unwrap().news(), warned.unwrap_or("The page fits"), "{layout}");
            assert_eq!(model.overflow.is_empty(), warned.is_none(), "{layout}");
            spreads_seen += usize::from(model.pages.len() == 2);
            overflowed += usize::from(warned.is_some());
        }
    }
    assert!(spreads_seen > 0 && overflowed > 0, "{spreads_seen} {overflowed}");
}

/// The pictures are of the pages the sheet names, also when parent pages print, which stand after the document's own.
#[test]
fn the_pictures_are_of_the_pages_that_print() {
    let mut s = session(400.0);
    for params in [json!({"reverseOrder": true}), json!({"parentPages": true}), json!({"parentPages": true, "spreads": true, "nonPrinting": true})] {
        let doc = print_drawn_document(&s.active().unwrap().doc, &params).unwrap();
        let drawn = Drawn { from: Default::default(), doc, version: 0 };
        let (layout, model) = laid_out(&mut s, params, None);
        assert!(!model.pages.is_empty(), "{layout}");
        for page in &model.pages {
            assert_eq!(drawn.doc.page_name(drawn.page(page.position)), page.name, "{layout}");
        }
    }
}

/// Another PDF standard draws the pages again: in a document for the web it decides whether the color of [Paper] shows.
#[test]
fn the_pictures_follow_the_standard() {
    let mut app = kit::app(1, false);
    app.run("file.new", json!({"pages": 1, "facingPages": false, "intent": "web"})).unwrap();
    app.run("swatch.options", json!({"name": "[Paper]", "color": "#ffd999"})).unwrap();
    let st = app.session.active().unwrap();
    let doc = (st.uid, st.revision);
    let paper = |d: &Document| format!("{:?}", d.swatches.iter().find(|s| s.name == "[Paper]").unwrap().value);
    let mut preview = Preview::default();
    let mut seen = Vec::new();
    for standard in ["none", "x4", "none"] {
        let source = Source { doc, params: json!({"standard": standard}), paper: PaperDraft::default(), language: "en".into() };
        preview.draw_from(&app, &source);
        seen.push(paper(&preview.drawn.as_ref().unwrap().doc));
    }
    assert!(seen[0] != seen[1] && seen[0] == seen[2], "{seen:?}");
}

/// The rows give the page at its own size beside the scale it prints at, the paper only when it is known, and each warning.
#[test]
fn the_rows_say_what_the_sheet_shows() {
    // Wider than Letter paper with its marks, also across it.
    let mut s = session(792.0);
    let value = |model: &PreviewModel, label: &str| model.rows.iter().find(|(name, _)| name == label).map(|(_, value)| value.clone());
    let marked = json!({"bleed": true, "marks": {"crop": true}});
    let (_, model) = laid_out(&mut s, marked.clone(), letter(12.0));
    assert_eq!(value(&model, "Page").unwrap(), "792 pt × 400 pt");
    assert_ne!(value(&model, "Scale").unwrap(), "100%");
    assert_eq!(value(&model, "Bleed").unwrap(), "9 pt");
    assert_ne!(value(&model, "Marks").unwrap(), "None");
    assert!(value(&model, "Paper").unwrap().starts_with("Letter"));
    assert_eq!(value(&model, "Warning:"), None);
    assert!(model.readout.contains("Letter") && model.readout.contains("Composite"), "{}", model.readout);

    // Without shrinking, the marks miss the paper: a row and the readout say so, and no note.
    let mut exact = marked;
    exact["scaling"] = json!("exact");
    let (_, model) = laid_out(&mut s, exact, letter(12.0));
    assert_eq!(value(&model, "Scale").unwrap(), "100%");
    assert!(value(&model, "Warning:").unwrap().contains("do not fit"));
    assert!(model.readout.starts_with("Does not fit the paper"), "{}", model.readout);
    assert!(model.notes.is_empty(), "{:?}", model.notes);

    let (_, model) = laid_out(&mut s, json!({}), None);
    assert_eq!((value(&model, "Paper"), value(&model, "Printable area"), value(&model, "Bleed").unwrap()), (None, None, "None".to_owned()));
    assert!(value(&model, "Warning:").unwrap().contains("not known") && model.notes.len() == 1, "{:?}", model.notes);
}

/// Whether the sheet fits is said only where it is known: not without a paper, while the printer has yet to answer, or of a
/// tile. A page that is on the paper and misses the printable area alone doesn't miss the paper.
#[test]
fn what_is_said_of_the_fit() {
    let mut s = session(612.0);
    let mut fit = |more: Value, paper: Option<PrintPaper>, waiting: bool| {
        let mut params = json!({"scaling": "exact"});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        if let Some(paper) = &paper {
            params["paperSize"] = json!([paper.width, paper.height]);
            params["imageable"] = json!(paper.margins);
        }
        let layout = s.execute("file.printLayout", &params).unwrap();
        let source = Source { doc: (0, 0), params, paper: PaperDraft { paper, waiting, ..Default::default() }, language: "en".into() };
        PreviewModel::new(&layout, &source, Unit::Points)
    };
    let small = || Some(PrintPaper { width: 300.0, height: 300.0, label: None, margins: None });
    // Paper of the size of the page.
    let same = |margin: f64| Some(PrintPaper { width: 612.0, height: 400.0, label: None, margins: Some([margin; 4]) });
    let cases = [
        (json!({}), same(0.0), Some(Fit::Fits)),
        (json!({}), same(12.0), Some(Fit::OffPrintable)),
        (json!({"position": "topLeft"}), same(0.0), Some(Fit::Fits)),
        (json!({"position": "topLeft"}), same(12.0), Some(Fit::OffPaper)),
        (json!({}), small(), Some(Fit::OffPaper)),
        (json!({"scale": {"width": 50, "height": 50}, "scaling": null}), same(12.0), Some(Fit::Fits)),
        (json!({"tile": {"mode": "auto"}}), small(), None),
        (json!({"tile": {"mode": "manual"}}), small(), None),
        (json!({}), None, None),
        (json!({"marks": true}), None, None),
    ];
    for (more, paper, expected) in cases {
        let model = fit(more.clone(), paper.clone(), false);
        assert_eq!(model.fit, expected, "{more} {paper:?}");
        assert_eq!(model.readout.starts_with(expected.and_then(Fit::sign).unwrap_or("?")), !matches!(expected, None | Some(Fit::Fits)), "{more}");
        assert_eq!(fit(more, paper, true).fit, None, "the printer has yet to answer");
    }
}

/// A change is said once, a second one right after it only when the pause is over, and one that is undone meanwhile not at
/// all.
#[test]
fn announcements_keep_their_distance() {
    let mut said = Said::default();
    let (fits, off) = (Fit::Fits, Fit::OffPaper);
    assert_eq!(said.news(0.0, 3, fits), News::None, "the first sheet, which fits, is no news");
    assert_eq!(said.news(0.1, 3, off), News::Now { sheet: false, fit: true });
    assert_eq!(said.news(0.2, 3, off), News::None);
    assert!(matches!(said.news(0.3, 4, off), News::Later(wait) if wait > 0.0));
    assert_eq!(said.news(0.4, 3, off), News::None, "back where it was");
    assert!(matches!(said.news(0.5, 4, fits), News::Later(_)));
    assert_eq!(said.news(1.0, 4, fits), News::Now { sheet: true, fit: true });
    // Another range starts over at a sheet nobody stepped to.
    said.sheet = None;
    assert_eq!(said.news(2.0, 1, fits), News::None);
}

/// Whether a node of the dialog has `text` in its name or value.
fn says(h: &Harness, text: &str) -> bool {
    let has = |node: &egui_kittest::Node<'_>| {
        let node = node.accesskit_node();
        node.label().is_some_and(|name| name.contains(text)) || node.value().is_some_and(|value| value.contains(text))
    };
    h.query_all(egui_kittest::kittest::By::new()).any(|node| has(&node))
}

fn set(h: &mut Harness, key: &str, value: Value) {
    h.state_mut().ui.dialog.as_mut().unwrap().set_field(key, value);
    kit::steps(h, 3);
}

/// The pager steps through the job's sheets, another range starts at its first one, and a range that is refused shows the
/// reason in place of the sheet until it is right again.
#[test]
fn the_pager_and_a_refused_range() {
    let mut app = kit::app(6, true);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    assert!(says(&h, "sheet 1 of 6: page 1"));
    set(&mut h, "spreads", json!(true));
    assert!(says(&h, "sheet 1 of 4: page 1"));
    kit::click(&mut h, &[Role::Button], "Next", 0);
    kit::click(&mut h, &[Role::Button], "Next", 0);
    assert!(says(&h, "sheet 3 of 4: pages 4–5"));
    assert_eq!(kit::draft(&h).fields[SHEET], 3);

    set(&mut h, "range", json!("range"));
    set(&mut h, "pages", json!("4-6"));
    assert!(says(&h, "sheet 1 of 2: pages 4–5"), "a new range starts at its first sheet");
    set(&mut h, "pages", json!("99"));
    assert!(says(&h, "No preview:") && !says(&h, "sheet 1 of"));
    set(&mut h, "pages", json!("2"));
    assert!(!says(&h, "No preview:") && says(&h, "sheet 1 of 1"));

    set(&mut h, SHEET, json!(50));
    assert_eq!(kit::draft(&h).fields[SHEET], 1, "a sheet past the last one is the last one");
}

/// While a field can't be read the pager steps through the sheets of the last settings that could be, and the sheet stays
/// when the field is right again.
#[test]
fn the_pager_steps_while_a_field_is_unreadable() {
    let mut app = kit::app(6, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    set(&mut h, "paperSize", json!("custom"));
    set(&mut h, "paperWidth", json!("wide"));
    kit::click(&mut h, &[Role::Button], "Next", 0);
    assert!(says(&h, "sheet 2 of 6: page 2"));
    kit::click(&mut h, &[Role::Button], "Next", 0);
    assert!(says(&h, "sheet 3 of 6: page 3"));
    set(&mut h, "paperWidth", json!("900 pt"));
    assert!(says(&h, "sheet 3 of 6: page 3"));
    // Other pages chosen meanwhile start at their first sheet once they are shown.
    set(&mut h, "paperWidth", json!("wide"));
    set(&mut h, "reverseOrder", json!(true));
    assert!(says(&h, "sheet 3 of 6: page 3"));
    set(&mut h, "paperWidth", json!("900 pt"));
    assert!(says(&h, "sheet 1 of 6: page 6"));
}

/// The preview follows an edit of the document under the open dialog, shows no sheet over another document, and is back with
/// its own one.
#[test]
fn the_preview_follows_its_own_document() {
    let mut app = kit::app(3, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    assert!(says(&h, "sheet 1 of 3"));
    h.state_mut().session.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
    kit::steps(&mut h, 3);
    assert!(says(&h, "sheet 1 of 4"));

    let own = h.state().session.active_index();
    h.state_mut().session.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    kit::steps(&mut h, 3);
    assert!(!says(&h, "sheet 1 of"), "neither document's sheets");
    h.state_mut().session.set_active(own.unwrap());
    kit::steps(&mut h, 3);
    assert!(says(&h, "sheet 1 of 4"));
}

/// Tiles need the printer's paper. Until it has named one, and when it can't say, the preview says that, and not that the job
/// is refused; what is wrong with the job on any paper is said all the same.
#[cfg(unix)]
#[test]
fn a_paper_not_yet_known_is_no_refusal() {
    use crate::dialogs::print_controls::{Papers, QueueDraft};
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let (queue, answer) = QueueDraft::asked("Office");
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("printers".into(), json!(["Office"]));
    d.set_field("printer", json!("Office"));
    d.print_queue = queue;
    let mut h = kit::harness(app);
    assert!(says(&h, "sheet 1 of 1"));
    set(&mut h, "tile", json!("auto"));
    assert!(says(&h, "Asking the printer") && !says(&h, "No preview:"));
    set(&mut h, "range", json!("range"));
    set(&mut h, "pages", json!("99"));
    assert!(says(&h, "No preview:") && says(&h, "99") && !says(&h, "needs a paper size"));
    set(&mut h, "pages", json!("1"));
    assert!(says(&h, "Asking the printer"));

    let mut papers = Papers::default();
    papers.add("Small", (300.0, 400.0));
    answer.send(Some(papers)).unwrap();
    kit::steps(&mut h, 3);
    assert!(says(&h, "Small · ") && !says(&h, "sheet 1 of 1:"), "the page takes several sheets");

    // A queue that can't be asked, then one that has answered and names no paper, for which Print refuses the tiles.
    let (queue, answer) = QueueDraft::asked("Office");
    answer.send(None).unwrap();
    h.state_mut().ui.dialog.as_mut().unwrap().print_queue = queue;
    kit::steps(&mut h, 3);
    assert!(says(&h, "The paper size is not known") && !says(&h, "No preview:"));
    h.state_mut().ui.dialog.as_mut().unwrap().print_queue = QueueDraft::answered("Office", Vec::new());
    kit::steps(&mut h, 3);
    assert!(says(&h, "No preview:") && says(&h, "needs a paper size"));
}

/// A sheet that stops fitting the printer's paper, and one that fits again, is announced once each, in the words of the
/// layout's warning; a paper that isn't known any more is no news.
#[cfg(unix)]
#[test]
fn a_sheet_that_does_not_fit_is_announced() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let size = app.session.active().unwrap().doc.page(0).map(|page| (page.width, page.height)).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    d.fields.insert("printers".into(), json!(["Office"]));
    d.set_field("printer", json!("Office"));
    d.fields.insert("scaling".into(), json!("exact"));
    d.print_queue = crate::dialogs::print_controls::QueueDraft::answered("Office", Vec::new()).offering("Own", size, [0.0; 4]);
    let mut h = kit::harness(app);
    let heard = |h: &mut Harness, marks: bool| {
        let _ = craft_ui::runtime::frame::take_output(&h.ctx);
        h.state_mut().ui.dialog.as_mut().unwrap().set_field("marksCrop", json!(marks));
        let mut out: Vec<String> = Vec::new();
        for _ in 0..8 {
            kit::steps(h, 1);
            out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        }
        out
    };
    assert!(says(&h, "Own · Composite"));
    assert_eq!(heard(&mut h, true), ["The page, bleed or marks do not fit the paper"]);
    assert!(says(&h, "Does not fit the paper · Own"));
    // Without a paper nothing is known, and the marks go unsaid.
    let queue = crate::dialogs::print_controls::QueueDraft::answered("Office", Vec::new());
    h.state_mut().ui.dialog.as_mut().unwrap().print_queue = queue.clone();
    assert_eq!(heard(&mut h, false), Vec::<String>::new());
    // The paper is back, with edges the printer can't print on.
    h.state_mut().ui.dialog.as_mut().unwrap().print_queue = queue.offering("Own", size, [12.0; 4]);
    assert_eq!(heard(&mut h, false), ["Part of the page falls outside the printable area"]);
    let queue = crate::dialogs::print_controls::QueueDraft::answered("Office", Vec::new()).offering("Own", size, [0.0; 4]);
    h.state_mut().ui.dialog.as_mut().unwrap().print_queue = queue;
    assert_eq!(heard(&mut h, false), ["The page fits"]);
}

fn picture(h: &Harness) -> Option<(Rect, String)> {
    h.query_all_by_label_contains("Preview:").next().map(|node| (node.rect(), node.accesskit_node().label().unwrap_or_default()))
}

/// The percentage the picture says it is zoomed to.
fn zoom(h: &Harness) -> Option<f32> {
    let (_, said) = picture(h)?;
    said.rsplit_once("Zoom ")?.1.trim_end_matches('%').parse().ok()
}

/// The buttons under the picture show the views, a click on it changes nothing, and a screen reader hears what each says.
#[test]
fn the_views_are_reached_by_their_buttons() {
    let mut app = kit::app(2, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    set(&mut h, "paperSize", json!("paper:a4"));
    let view = |h: &Harness| View::named(&kit::draft(h).s(VIEW));
    let (at, said) = picture(&h).unwrap();
    assert!(said.contains("sheet 1 of 2"), "{said}");
    kit::click_at(&mut h, at.center());
    assert_eq!((view(&h), picture(&h)), (View::Standard, Some((at, said))));
    kit::click(&mut h, &[Role::RadioButton], "Text", 0);
    assert_eq!(view(&h), View::Text);
    assert!(picture(&h).is_none() && says(&h, "Output mode: "));
    kit::click(&mut h, &[Role::RadioButton], "Paper", 0);
    let (at, said) = picture(&h).unwrap();
    assert!(said.contains(&format_measure(841.89, kit::draft(&h).unit)), "{said}");
    kit::click_at(&mut h, at.center());
    assert_eq!(view(&h), View::Paper);
}

/// The picture zooms by its buttons, by a pinch and by the wheel with Cmd or Ctrl, and says how far. The zoom stays from sheet
/// to sheet and ends with another view or paper. Where there is no picture to zoom, the buttons are out of use.
#[test]
fn the_picture_zooms() {
    let mut app = kit::app(3, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    set(&mut h, "paperSize", json!("paper:a4"));
    const BUTTON: &[Role] = &[Role::Button];
    const NAMES: [&str; 3] = ["Zoom Out", "Zoom In", "Show Whole Sheet"];
    let off = |h: &Harness| NAMES.map(|name| kit::disabled(h, BUTTON, name, 0));
    assert_eq!((zoom(&h), off(&h)), (None, [true, false, true]));
    kit::click(&mut h, BUTTON, "Zoom In", 0);
    let once = zoom(&h).unwrap();
    assert_eq!(off(&h), [false; 3]);
    kit::click(&mut h, BUTTON, "Zoom In", 0);
    let twice = zoom(&h).unwrap();
    assert!(twice > once, "{once} {twice}");

    kit::click(&mut h, BUTTON, "Next", 0);
    assert!(says(&h, "sheet 2 of 3") && zoom(&h) == Some(twice), "{:?}", picture(&h));
    set(&mut h, "orientation", json!("landscape"));
    assert_eq!(zoom(&h), None, "the paper lies across");

    let over = picture(&h).unwrap().0.center();
    kit::event(&mut h, egui::Event::PointerMoved(over));
    kit::event(&mut h, egui::Event::Zoom(2.0));
    let pinched = zoom(&h).unwrap();
    // A plain turn of the wheel moves the picture and leaves its size.
    let wheel = |modifiers| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 40.0),
        phase: egui::TouchPhase::Move,
        modifiers,
        source: egui::MouseWheelSource::Unknown,
    };
    kit::event(&mut h, wheel(Modifiers::NONE));
    kit::steps(&mut h, 3);
    assert_eq!(zoom(&h), Some(pinched));
    kit::event(&mut h, wheel(Modifiers::COMMAND));
    kit::steps(&mut h, 3);
    assert!(zoom(&h).unwrap() > pinched, "{pinched} {:?}", zoom(&h));

    kit::click(&mut h, BUTTON, "Show Whole Sheet", 0);
    assert_eq!((zoom(&h), off(&h)), (None, [true, false, true]));
    kit::click(&mut h, BUTTON, "Zoom In", 0);
    kit::click(&mut h, &[Role::RadioButton], "Text", 0);
    assert_eq!(off(&h), [true; 3]);
    kit::click(&mut h, &[Role::RadioButton], "Paper", 0);
    assert_eq!((zoom(&h), off(&h)), (None, [true, false, true]));
    kit::click(&mut h, BUTTON, "Zoom In", 0);
    assert!(zoom(&h).is_some());
    set(&mut h, "range", json!("range"));
    set(&mut h, "pages", json!("99"));
    assert!(says(&h, "No preview:") && off(&h) == [true; 3]);
}

/// Another paper ends the zoom, also where the job then has fewer sheets than the number shown. The pager doesn't, although the
/// next page may lie on paper of another size.
#[test]
fn a_zoom_ends_with_another_paper_and_not_with_another_sheet() {
    const BUTTON: &[Role] = &[Role::Button];
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    set(&mut h, "paperSize", json!("paper:a5"));
    set(&mut h, "scaling", json!("exact"));
    set(&mut h, "tile", json!("auto"));
    kit::click(&mut h, BUTTON, "Next", 0);
    kit::click(&mut h, BUTTON, "Zoom In", 0);
    assert!(says(&h, "sheet 2 of") && zoom(&h).is_some(), "{:?}", picture(&h));
    set(&mut h, "paperSize", json!("paper:a3"));
    assert!(says(&h, "sheet 1 of 1") && zoom(&h).is_none(), "{:?}", picture(&h));

    let mut app = kit::app(2, false);
    app.run("layout.pageSize", json!({"pages": [2], "width": 700, "height": 300})).unwrap();
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    // No paper is known, so each sheet is as large as its page; on a known one, the second lies across.
    for paper in ["", "paper:a4"] {
        set(&mut h, SHEET, json!(1));
        set(&mut h, "paperSize", json!(paper));
        kit::click(&mut h, BUTTON, "Show Whole Sheet", 0);
        kit::click(&mut h, BUTTON, "Zoom In", 0);
        assert!(zoom(&h).is_some());
        kit::click(&mut h, BUTTON, "Next", 0);
        assert!(says(&h, "sheet 2 of 2") && zoom(&h).is_some(), "{paper:?}: {:?}", picture(&h));
    }
}

/// Enter and Space, pressed again and again on any button under the picture or on Refresh, never print: at its limit the button
/// keeps the focus and is announced as out of use.
#[test]
fn a_button_at_its_limit_keeps_the_keyboard() {
    let mut app = kit::app(3, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    set(&mut h, "paperSize", json!("paper:a4"));
    for (name, way_back) in
        [("Zoom In", "Show Whole Sheet"), ("Zoom Out", "Zoom In"), ("Show Whole Sheet", "Zoom In"), ("Next", "Previous"), ("Previous", "Next")]
    {
        for key in [egui::Key::Enter, egui::Key::Space] {
            while !kit::disabled(&h, &[Role::Button], way_back, 0) {
                kit::click(&mut h, &[Role::Button], way_back, 0);
            }
            h.query_all_by_label(name).find(|node| node.accesskit_node().role() == Role::Button).unwrap().focus();
            kit::steps(&mut h, 3);
            for _ in 0..16 {
                kit::key(&mut h, key, Modifiers::NONE);
            }
            assert!(h.state().ui.dialog.is_some() && kit::journal(&h, "file.print").is_empty(), "{key:?} on {name} prints nothing");
            assert!(kit::disabled(&h, &[Role::Button], name, 0), "{key:?} takes {name} to its limit");
            let on = h.query_all_by(|node| node.is_focused()).next().and_then(|node| node.accesskit_node().label());
            assert_eq!(on.as_deref(), Some(name), "the focus stays");
        }
    }
    // Refresh is out of use while the search it started runs, here one that gets no answer.
    h.query_all_by_label("Refresh").next().unwrap().focus();
    kit::steps(&mut h, 3);
    let (_open, answer) = std::sync::mpsc::channel();
    h.state_mut().ui.dialog.as_mut().unwrap().print_printers.list =
        crate::dialogs::print_controls::Lookup::Waiting(std::sync::Arc::new(std::sync::Mutex::new(answer)), None);
    kit::steps(&mut h, 2);
    assert!(kit::disabled(&h, &[Role::Button], "Refresh", 0));
    for _ in 0..3 {
        kit::key(&mut h, egui::Key::Enter, Modifiers::NONE);
    }
    assert!(h.state().ui.dialog.is_some() && kit::journal(&h, "file.print").is_empty(), "Enter on Refresh prints nothing");
}

/// Tab reaches the zoomed picture and leaves it, and the arrow keys move it meanwhile.
#[test]
fn the_keyboard_reaches_the_zoomed_picture_and_leaves_it() {
    let mut app = kit::app(1, false);
    crate::dialogs::open_print(&mut app);
    let mut h = kit::harness(app);
    kit::click(&mut h, &[Role::Button], "Zoom In", 0);
    let on = |h: &Harness| h.query_all_by_label_contains("Preview:").next().is_some_and(|node| node.accesskit_node().is_focused());
    let mut stops = Vec::new();
    for _ in 0..60 {
        kit::key(&mut h, egui::Key::Tab, Modifiers::NONE);
        stops.push(on(&h));
        if on(&h) {
            kit::key(&mut h, egui::Key::ArrowDown, Modifiers::NONE);
            assert!(on(&h), "an arrow key moves the picture, not the focus");
        }
    }
    let times = stops.iter().filter(|on| **on).count();
    assert!(times > 0 && times < stops.len() / 2, "{stops:?}");
}

/// A zoom keeps what is under the pointer there, no way leads past the sheet, and zooming out ends with the whole sheet.
#[test]
fn a_zoom_stays_on_the_sheet() {
    let room = Rect::from_min_size(pos2(50.0, 80.0), vec2(192.0, 192.0));
    for area in [Rect::from_min_size(Pos2::ZERO, vec2(612.0, 792.0)), Rect::from_min_max(pos2(-300.0, 0.0), pos2(14400.0, 90.0))] {
        let frame = view::Frame { area, room };
        let under = |zoom: Zoom, at: Pos2| frame.placed(zoom).on_paper(Rect::from_min_max(at, at)).min;
        let at = room.center() + vec2(20.0, 1.0);
        let zoom = frame.zoomed(Zoom::default(), 3.0, at);
        // Along the longer side the sheet fills the room from the first step on.
        let along = usize::from(area.height() > area.width());
        let moved = (under(zoom, at)[along] - under(Zoom::default(), at)[along]) * frame.placed(zoom).scale;
        assert!(moved.abs() < 0.1, "{area}: {moved}");
        for way in [vec2(1e6, 1e6), vec2(-1e6, -1e6)] {
            let end = frame.moved(zoom, way);
            let shown = frame.placed(end).rect(area);
            for axis in 0..2 {
                let fills = shown.min[axis] <= room.min[axis] + 0.5 && shown.max[axis] >= room.max[axis] - 0.5;
                let centered = (shown.center()[axis] - room.center()[axis]).abs() < 0.5;
                assert!(fills || (centered && shown.size()[axis] <= room.size()[axis]), "{area} {shown}");
            }
            let back = frame.placed(frame.moved(end, -way.normalized() * 10.0)).rect(area);
            assert!((back.min[along] - shown.min[along]).abs() > 1.0, "the way back starts at once");
        }
        let most = frame.zoomed(zoom, 1e6, at);
        assert_eq!(frame.placed(frame.zoomed(most, 2.0, at)).scale, frame.placed(most).scale);
        assert_eq!(frame.zoomed(most, 1e-6, at), Zoom::default());
    }
}

/// A page that is turned or flipped on the sheet: what is seen of the sheet is the part of the page that is drawn there.
#[test]
fn the_part_of_a_turned_page() {
    let mut s = session(400.0);
    let (_, mut model) = laid_out(&mut s, json!({}), letter(12.0));
    let at = Rect::from_min_size(pos2(100.0, 200.0), vec2(400.0, 400.0));
    // The upper left quarter of where the page lies.
    let seen = Rect::from_min_size(at.min, at.size() / 2.0);
    let quarter = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(0.5, 0.5));
    let cases = [
        (0, (false, false), quarter(0.0, 0.0)),
        (1, (false, false), quarter(0.0, 0.5)),
        (2, (false, false), quarter(0.5, 0.5)),
        (3, (false, false), quarter(0.5, 0.0)),
        (0, (true, false), quarter(0.5, 0.0)),
        (0, (false, true), quarter(0.0, 0.5)),
        (1, (true, false), quarter(0.5, 0.5)),
    ];
    for (quarters, flipped, part) in cases {
        (model.quarters, model.flipped) = (quarters, flipped);
        let found = OnSheet::new(at, &model).of_page(seen);
        assert!(found.min.distance(part.min) < 1e-3 && found.max.distance(part.max) < 1e-3, "{quarters} {flipped:?}: {found}");
    }
}

/// The pictures are as sharp as the screen along both sides of a page, also where its width and its height print at different
/// scales and where it lies across. A page that is stretched far takes no more than so many pixels.
#[test]
fn the_pictures_are_sharp_along_both_sides() {
    const PIXELS: f32 = 2.0;
    let mut app = kit::app(1, false);
    app.run("layout.pageSize", json!({"pages": [1], "width": 150, "height": 900})).unwrap();
    crate::dialogs::open_print(&mut app);
    let mut d = app.ui.dialog.take().unwrap();
    let ctx = egui::Context::default();
    app.install_framework(&ctx);
    crate::theme::install_fonts(&ctx, "en");
    crate::theme::apply(&ctx, &crate::theme::default_tokens());
    let mut failed = Vec::new();
    for (width, height) in [(100, 100), (30, 30), (1000, 100), (100, 1000), (250, 50), (1000, 1)] {
        for orientation in ["portrait", "landscape"] {
            for zoomed in [false, true] {
                for (key, value) in [
                    ("paperSize", json!("paper:a4")),
                    ("scaling", json!("exact")),
                    ("constrain", json!(false)),
                    ("scaleWidth", json!(width)),
                    ("scaleHeight", json!(height)),
                    ("orientation", json!(orientation)),
                ] {
                    d.set_field(key, value);
                }
                let mut preview = Preview::default();
                let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
                loop {
                    if zoomed && let Some((_, model)) = &preview.shown {
                        let area = Rect::from_min_size(Pos2::ZERO, model.paper);
                        let frame = view::Frame { area, room: Rect::from_min_size(Pos2::ZERO, Vec2::splat(192.0)) };
                        preview.zoom = frame.zoomed(Zoom::default(), 3.0, frame.room.center());
                    }
                    let mut raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 800.0))),
                        max_texture_side: Some(8192),
                        ..Default::default()
                    };
                    raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(PIXELS);
                    let (pictures, seen) = (preview.ready.len(), preview.seen);
                    ctx.run_ui(raw, |ui| {
                        let ctx = ui.ctx().clone();
                        preview.update_in(&mut app, &ctx, &mut d);
                        preview.show(ui, "en", None);
                        preview.take_from(&ctx, &mut d);
                    })
                    .textures_delta
                    .clear();
                    if pictures > 0 && seen == preview.seen && preview.pictures.at_rest() {
                        break;
                    }
                    assert!(std::time::Instant::now() < end, "{width} × {height} {orientation}: the pictures are never drawn");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                let (_, model) = preview.shown.as_ref().unwrap();
                let (page, shown) = (&model.pages[0], &preview.ready[0]);
                let PagePicture::Ready(whole) = shown.whole else { panic!("{:?}", shown.whole) };
                let size = |texture| ctx.tex_manager().read().meta(texture).map(|meta| meta.size).unwrap();
                let unit = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                let mut parts: Vec<(Rect, [usize; 2])> = shown.tiles.iter().map(|tile| (tile.part, size(tile.texture))).collect();
                let taken: usize = parts.iter().map(|(_, [w, h])| w * h).sum();
                if parts.is_empty() {
                    parts.push((unit, size(whole)));
                }
                // The page's width runs down on a sheet that lies across.
                let on_sheet = if model.quarters % 2 == 1 { vec2(page.at.height(), page.at.width()) } else { page.at.size() };
                let needed = if zoomed { preview.seen.map(|seen| seen.pixels) } else { preview.pixels }.unwrap();
                let least = parts.iter().flat_map(|(part, [w, h])| [*w as f32 / part.width() / on_sheet.x, *h as f32 / part.height() / on_sheet.y]);
                let sharp = least.fold(f32::INFINITY, f32::min) / needed;
                let case = format!("{width} × {height} {orientation}, zoomed {zoomed}");
                // Past the limit a picture may be less sharp.
                let limited = height == 1;
                if !limited && sharp < 0.97 {
                    failed.push(format!("{case}: {sharp} of the pixels the screen has"));
                }
                assert!(taken <= 64 * 512 * 512, "{case}: {} tiles take {taken} pixels", shown.tiles.len());
                assert!((width, height) != (30, 30) || zoomed || shown.tiles.is_empty(), "{case}: one picture is enough");
            }
        }
    }
    assert!(failed.is_empty(), "blurred:\n{}", failed.join("\n"));
}
