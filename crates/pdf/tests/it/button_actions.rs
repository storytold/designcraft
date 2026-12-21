//! Button actions in PDF: an interactive export writes them as event actions on push-button
//! fields; PDF/X keeps one link per button.
use craft_pdf::syntax::Pdf;
use designcraft_compose::Cache;
use designcraft_doc::{
    ActionEntry, Button, ButtonAction, ButtonEvent, Document, EventActions, Item, ItemId, Shape, SpreadRef, VisibilityTarget, Zoom,
    build::NewDocument,
};
use designcraft_geom::{Rect, shapes};
use designcraft_pdf::{ExportReport, PdfOptions, Standard, export_pdf_with_report};

/// A two-page document with button "Go" on page 1 and a second button "Note" that starts hidden.
/// With `zoom`, "Go" has release actions [Go To Page 2 at `zoom`, Go To URL] and a roll-over
/// show/hide that shows "Note"; without, it has none.
fn document(zoom: Option<Zoom>) -> Document {
    let mut d = Document::new(&NewDocument { pages: 2, ..NewDocument::default() });
    let lid = d.default_layer();
    let (go, note) = (ItemId(d.alloc()), ItemId(d.alloc()));
    let on = |action| ActionEntry { action, enabled: true };
    let events = match zoom {
        Some(zoom) => vec![
            EventActions {
                event: ButtonEvent::ReleaseOrTap,
                actions: vec![on(ButtonAction::GoToPage { page: 1, zoom }), on(ButtonAction::GoToUrl { url: "https://example.com/go".into() })],
            },
            EventActions {
                event: ButtonEvent::RollOver,
                actions: vec![on(ButtonAction::ShowHide { targets: vec![VisibilityTarget { id: note, show: true }] })],
            },
        ],
        None => Vec::new(),
    };
    for (id, name, r, events, hidden) in
        [(go, "Go", Rect::new(72.0, 72.0, 200.0, 120.0), events, false), (note, "Note", Rect::new(72.0, 200.0, 200.0, 248.0), Vec::new(), true)]
    {
        let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(r));
        it.name = name.into();
        it.button = Some(Button { events });
        it.hidden_until_triggered = hidden;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
    d
}

fn export(d: &Document, opts: PdfOptions) -> (ExportReport, String) {
    let report = export_pdf_with_report(d, &Cache::new(), &PdfOptions { compress: false, created: Some(1_700_000_000), ..opts }).expect("export");
    let text = String::from_utf8_lossy(&report.bytes).into_owned();
    (report, text)
}

#[test]
fn button_actions_are_event_actions_in_interactive_pdf_and_a_link_in_pdfx() {
    let interactive = || PdfOptions { media: true, ..PdfOptions::default() };
    let d = document(Some(Zoom::FitWidth));
    let (report, text) = export(&d, interactive());
    let (_, plain) = export(&document(None), interactive());
    assert!(text.matches("/AA").count() > plain.matches("/AA").count(), "the actions add event dictionaries");
    assert!(text.contains("/Next"), "the URL action follows the page action");
    assert!(text.contains("/SetOCGState") && text.contains("dc-show:"), "show/hide turns the target's layer on");
    assert_eq!(Pdf::new(report.bytes.clone()).expect("reads").pages().len(), d.page_count(), "the page tree still reads");
    assert!(text.contains("/FitH"), "a fit-width page action fits the width");
    let (_, inherit) = export(&document(Some(Zoom::Inherit)), interactive());
    assert!(!inherit.contains("/FitH"), "an inherit-zoom page action sets no fit");

    let (x4, x4_text) = export(&d, PdfOptions { standard: Standard::PdfX4, media: true, ..PdfOptions::default() });
    assert!(x4_text.contains("/Link") && !x4_text.contains("/AA"), "PDF/X-4 keeps a link, no event actions");
    assert!(x4.warnings.iter().any(|w| w.contains("button actions")), "the left-out actions are reported: {:?}", x4.warnings);
}

/// A button anchored in text that starts hidden, shown by a button on the page, and a button on a
/// parent page: each either goes into the interactive PDF (the anchored one behind its show/hide
/// group, the parent one as a field) or the PDF issues list its actions.
#[test]
fn an_anchored_hidden_until_triggered_button_is_hidden_or_reported() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ExportTarget, ParaFormat, button_issues};
    let mut d = Document::new(&NewDocument { pages: 2, ..NewDocument::default() });
    let lid = d.default_layer();
    let (_, host) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 300.0, 400.0, 500.0), lid, "Host text", ParaFormat::default()).unwrap();
    let on = |action| ActionEntry { action, enabled: true };
    let release = |actions| vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions }];
    let (pop, go, back) = (ItemId(d.alloc()), ItemId(d.alloc()), ItemId(d.alloc()));

    let mut it = Item::new(pop, lid, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 30.0)));
    it.name = "Pop".into();
    it.button = Some(Button { events: release(vec![on(ButtonAction::GoToUrl { url: "https://example.com/pop".into() })]) });
    it.hidden_until_triggered = true;
    d.story_mut(host).unwrap().insert_object(0, AnchoredObject::new(it, AnchorPosition::Inline { y_offset: 0.0 }));

    let mut it = Item::new(go, lid, Shape::Rectangle, shapes::rectangle(Rect::new(72.0, 72.0, 200.0, 120.0)));
    it.name = "Go".into();
    it.button = Some(Button { events: release(vec![on(ButtonAction::ShowHide { targets: vec![VisibilityTarget { id: pop, show: true }] })]) });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();

    let mut it = Item::new(back, lid, Shape::Rectangle, shapes::rectangle(Rect::new(72.0, 600.0, 200.0, 640.0)));
    it.name = "Back".into();
    it.button = Some(Button { events: release(vec![on(ButtonAction::GoToFirstPage { zoom: Zoom::Inherit })]) });
    d.insert_item(SpreadRef::Parent(0), it, None).unwrap();
    assert!(d.anchored_item(pop).is_some() && d.parents.first().is_some_and(|p| p.items.iter().any(|i| i.id == back)), "the setup places them");

    let (_, text) = export(&d, PdfOptions { media: true, ..PdfOptions::default() });
    let issues = button_issues(&d, ExportTarget::Pdf);
    let reported = |id: ItemId, kind: &str| issues.iter().any(|i| i.id == id && i.kind == kind);
    let pop_hidden = text.contains(&format!("dc-show:{pop}"));
    assert!(pop_hidden || reported(go, "showHide"), "the show/hide of an anchored button is written or reported: {issues:?}");
    assert!(pop_hidden || reported(pop, "goToUrl"), "the anchored button is in the PDF, hidden, or its actions are reported: {issues:?}");
    assert!(text.contains("(Back)") || reported(back, "goToFirstPage"), "the parent-page button is in the PDF or reported: {issues:?}");
}

/// Where the hidden-until-triggered button "Pop" sits in a [`hidden_until_triggered_case`] document.
#[derive(Clone, Copy, Debug)]
enum PopIn {
    /// Anchored in a frame on page 1.
    Text,
    /// On the parent page page 1 shows.
    ParentPage,
    /// In a hidden, or else nonprinting, group anchored in text.
    AnchoredGroup { hidden: bool },
    /// In state `state` of a two-state object anchored in text, whose first state shows.
    AnchoredState { state: usize },
    /// Anchored at the end of a long text that fills a short frame on page 1 and runs on to a
    /// frame on page 2, or with `threaded: false` is overset.
    TextEnd { threaded: bool },
    /// In the second state of a frame on the parent page that holds two states (a frame draws all
    /// the states it holds).
    ParentFrameState,
    /// Anchored in a frame inside a multi-state object on page 1 that itself starts hidden.
    TextInHiddenObject,
}

/// A two-page document (single pages) holding "Pop", a button that starts hidden until
/// triggered, where `place` says.
fn hidden_until_triggered_case(place: PopIn) -> Document {
    use designcraft_doc::{AnchorPosition, AnchoredObject, Content, ParaFormat};
    use std::sync::Arc;
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..NewDocument::default() });
    let lid = d.default_layer();
    let item = |d: &mut Document, name: &str, r: Rect| {
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(r));
        it.name = name.into();
        it
    };
    let mut pop = item(&mut d, "Pop", Rect::new(0.0, 0.0, 60.0, 30.0));
    pop.button = Some(Button { events: Vec::new() });
    pop.hidden_until_triggered = true;
    let group = |d: &mut Document, shape: Shape, items: Vec<Item>| {
        let mut g = item(d, "Holder", Rect::new(0.0, 0.0, 60.0, 30.0));
        g.shape = shape;
        g.content = Content::Group { items: items.into_iter().map(Arc::new).collect() };
        g
    };
    let states = |d: &mut Document, shape: Shape, pop: Item, state: usize| {
        let other = item(d, "Other", Rect::new(0.0, 0.0, 60.0, 30.0));
        let mut g = group(d, shape, vec![other, pop]);
        g.states = vec!["One".into(), "Two".into()];
        g.active_state = 1 - state;
        g
    };
    let page = |d: &Document, i: usize| d.spreads[i].pages[0].bounds();
    let (p0, p1) = (page(&d, 0), page(&d, 1));
    let frame = |r: Rect| Rect::new(p0.x0 + r.x0, p0.y0 + r.y0, p0.x0 + r.x1, p0.y0 + r.y1);
    let anchor = |d: &mut Document, it: Item| {
        let (_, host) =
            d.add_text_frame(SpreadRef::Doc(0), frame(Rect::new(72.0, 300.0, 400.0, 500.0)), lid, "Host text", ParaFormat::default()).unwrap();
        d.story_mut(host).unwrap().insert_object(0, AnchoredObject::new(it, AnchorPosition::Inline { y_offset: 0.0 }));
    };
    // On the parent page that page 1 shows, every item in `it` at one place on it.
    let on_parent = |d: &mut Document, mut it: Item| {
        let (ppi, ppage) = d.shown_parent_pages(SpreadRef::Doc(0), 0).into_iter().last().expect("page 1 shows a parent page");
        let pb = d.parents[ppi].pages[ppage].bounds();
        let path = shapes::rectangle(Rect::new(pb.x0 + 72.0, pb.y0 + 600.0, pb.x0 + 200.0, pb.y0 + 640.0));
        if let Some(children) = it.children_mut() {
            for c in children {
                Arc::make_mut(c).path = path.clone();
            }
        }
        it.path = path;
        d.insert_item(SpreadRef::Parent(ppi), it, None).unwrap();
    };
    match place {
        PopIn::Text => anchor(&mut d, pop),
        PopIn::ParentPage => on_parent(&mut d, pop),
        PopIn::AnchoredGroup { hidden } => {
            let mut g = group(&mut d, Shape::Group, vec![pop]);
            g.hidden = hidden;
            g.nonprinting = !hidden;
            anchor(&mut d, g);
        }
        PopIn::AnchoredState { state } => {
            let g = states(&mut d, Shape::Group, pop, state);
            anchor(&mut d, g);
        }
        PopIn::TextEnd { threaded } => {
            let text = "Words that wrap over many lines. ".repeat(60);
            let (first, host) =
                d.add_text_frame(SpreadRef::Doc(0), frame(Rect::new(72.0, 72.0, 400.0, 120.0)), lid, &text, ParaFormat::default()).unwrap();
            if threaded {
                let r = Rect::new(p1.x0 + 72.0, p1.y0 + 72.0, p1.x0 + 400.0, p1.y0 + 700.0);
                let (next, _) = d.add_text_frame(SpreadRef::Doc(1), r, lid, "", ParaFormat::default()).unwrap();
                d.thread(first, next).unwrap();
            }
            let end = d.story(host).unwrap().text.len();
            d.story_mut(host).unwrap().insert_object(end, AnchoredObject::new(pop, AnchorPosition::Inline { y_offset: 0.0 }));
        }
        PopIn::ParentFrameState => {
            let g = states(&mut d, Shape::Rectangle, pop, 1);
            on_parent(&mut d, g);
        }
        PopIn::TextInHiddenObject => {
            let (host_frame, host) =
                d.add_text_frame(SpreadRef::Doc(0), frame(Rect::new(72.0, 300.0, 400.0, 500.0)), lid, "Host text", ParaFormat::default()).unwrap();
            d.story_mut(host).unwrap().insert_object(0, AnchoredObject::new(pop, AnchorPosition::Inline { y_offset: 0.0 }));
            let host_frame = d.take_item(host_frame).unwrap();
            let mut g = group(&mut d, Shape::Group, vec![(*host_frame).clone()]);
            g.states = vec!["One".into()];
            g.hidden_until_triggered = true;
            d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
        }
    }
    d
}

/// An interactive export warns about a button that starts hidden until triggered exactly when it
/// draws the button visible: on a parent page, anchored in text, or in a state a frame draws with
/// the rest; not when the PDF doesn't draw it, or draws it inside an object that starts hidden.
#[test]
fn the_pdf_warns_about_exactly_the_hidden_until_triggered_buttons_it_draws_visible() {
    let rows: [(&str, PopIn, Option<Vec<usize>>, bool); 11] = [
        ("anchored in text on a drawn page", PopIn::Text, None, true),
        ("on a parent page", PopIn::ParentPage, None, true),
        ("in a hidden anchored group", PopIn::AnchoredGroup { hidden: true }, None, false),
        ("in a nonprinting anchored group", PopIn::AnchoredGroup { hidden: false }, None, false),
        ("in an anchored object's state that doesn't show", PopIn::AnchoredState { state: 1 }, None, false),
        ("in an anchored object's state that shows", PopIn::AnchoredState { state: 0 }, None, true),
        ("anchored in text that runs on to page 2, every page exported", PopIn::TextEnd { threaded: true }, None, true),
        ("anchored in text that runs on to page 2, page 1 exported", PopIn::TextEnd { threaded: true }, Some(vec![0]), false),
        ("anchored in overset text", PopIn::TextEnd { threaded: false }, None, false),
        ("in a parent-page frame's second state", PopIn::ParentFrameState, None, true),
        ("anchored in a frame inside an object that starts hidden", PopIn::TextInHiddenObject, None, false),
    ];
    let mut wrong = Vec::new();
    for (label, place, pages, warns) in rows {
        let d = hidden_until_triggered_case(place);
        let (report, _) = export(&d, PdfOptions { media: true, pages, ..PdfOptions::default() });
        let warned = report.warnings.iter().any(|w| w.contains("\"Pop\"") && w.contains("hidden until triggered"));
        if warned != warns {
            wrong.push(format!("{label}: warned {warned}, expected {warns}: {:?}", report.warnings));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A Show/Hide with one target gone is skipped whole, as the preview skips it and as the export
/// warning says.
#[test]
fn a_show_hide_with_a_gone_target_is_not_written() {
    use designcraft_doc::{ExportTarget, IssueReason, button_issues};
    let with_targets = |gone: bool| {
        let mut d = document(None);
        let note = d.spreads[0].items.iter().find(|i| i.name == "Note").unwrap().id;
        let go = d.spreads[0].items.iter().find(|i| i.name == "Go").unwrap().id;
        let mut targets = vec![VisibilityTarget { id: note, show: true }];
        if gone {
            targets.push(VisibilityTarget { id: ItemId(d.alloc()), show: true });
        }
        let actions = vec![ActionEntry::new(ButtonAction::ShowHide { targets })];
        d.update_placed_items(
            |it| it.id == go,
            |it| it.button = Some(Button { events: vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions: actions.clone() }] }),
        );
        (d, go)
    };
    let interactive = || PdfOptions { media: true, ..PdfOptions::default() };
    let (whole, _) = with_targets(false);
    let (part, go) = with_targets(true);
    let (_, written) = export(&whole, interactive());
    let (report, skipped) = export(&part, interactive());
    assert!(written.contains("/SetOCGState"), "with its target there the Show/Hide is written");
    assert!(!skipped.contains("/SetOCGState"), "with one target gone the Show/Hide is skipped whole, as in the preview");
    assert!(report.warnings.iter().any(|w| w.contains("\"Note\"")), "Note is then never shown, and the export says so: {:?}", report.warnings);
    assert!(button_issues(&part, ExportTarget::Pdf).iter().any(|i| i.id == go && i.kind == "showHide" && i.reason == IssueReason::Broken));
}

/// Next and Previous Page from the last and the first page have no page to go to; the PDF writes
/// nothing for them, and its issues say so.
#[test]
fn a_page_step_past_either_end_is_reported() {
    use designcraft_doc::{ExportTarget, IssueReason, button_issues};
    let mut d = document(None);
    let go = d.spreads[0].items.iter().find(|i| i.name == "Go").unwrap().id;
    let actions = vec![
        ActionEntry::new(ButtonAction::GoToPreviousPage { zoom: Zoom::Inherit }),
        ActionEntry::new(ButtonAction::GoToNextPage { zoom: Zoom::Inherit }),
    ];
    d.update_placed_items(
        |it| it.id == go,
        |it| it.button = Some(Button { events: vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions: actions.clone() }] }),
    );
    assert_eq!(d.page_of_item(go), Some(0), "Go is on the first of two pages");
    let broken = |d: &Document| -> Vec<&'static str> {
        button_issues(d, ExportTarget::Pdf).into_iter().filter(|i| i.id == go && i.reason == IssueReason::Broken).map(|i| i.kind).collect()
    };
    assert_eq!(broken(&d), ["goToPreviousPage"], "Previous Page on the first page goes nowhere; Next Page goes to page 2");
}

/// In a PDF of spreads without fields, Next Page on the right page of the last spread goes
/// nowhere and is reported: no link is written for it, and the left-out warning counts the
/// button's other action.
#[test]
fn a_reported_page_step_is_not_kept_as_a_link() {
    use designcraft_doc::{ExportTarget, IssueReason, button_issues};
    let mut d = Document::new(&NewDocument { pages: 3, ..NewDocument::default() });
    let lid = d.default_layer();
    assert_eq!(d.spreads.len(), 2, "facing pages: page 1 alone, then pages 2 and 3");
    let right = d.spreads[1].pages[1].bounds();
    let (go, note) = (ItemId(d.alloc()), ItemId(d.alloc()));
    let actions = vec![
        ActionEntry::new(ButtonAction::GoToNextPage { zoom: Zoom::Inherit }),
        ActionEntry::new(ButtonAction::ShowHide { targets: vec![VisibilityTarget { id: note, show: true }] }),
    ];
    for (id, name, y, events) in
        [(go, "Go", 72.0, vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions }]), (note, "Note", 200.0, Vec::new())]
    {
        let mut it =
            Item::new(id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(right.x0 + 72.0, right.y0 + y, right.x0 + 200.0, right.y0 + y + 48.0)));
        it.name = name.into();
        it.button = Some(Button { events });
        d.insert_item(SpreadRef::Doc(1), it, None).unwrap();
    }
    assert_eq!(d.page_of_item(go), Some(2), "Go is on the last page");
    let issues = button_issues(&d, ExportTarget::Pdf);
    assert!(
        issues.iter().any(|i| i.id == go && i.kind == "goToNextPage" && i.reason == IssueReason::Broken),
        "Next Page from the last page is broken: {issues:?}"
    );
    let (report, text) = export(&d, PdfOptions { standard: Standard::PdfX4, spreads: true, media: true, ..PdfOptions::default() });
    assert!(!text.contains("/Link"), "the reported Next Page is not written as a link, and the Show/Hide can't be one");
    assert!(report.warnings.iter().any(|w| w.contains("button actions were left out")), "the Show/Hide is counted: {:?}", report.warnings);
}

/// The sheet (in page-tree order) the first link annotation of an uncompressed PDF goes to.
fn first_link_target(text: &str) -> Option<usize> {
    let after =
        |t: &'_ str, key: &str| -> Option<String> { Some(t.split(key).nth(1)?.trim_start().strip_prefix('[')?.split(']').next()?.to_string()) };
    let refs = |list: &str| -> Vec<String> { list.split('R').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect() };
    let pages = refs(&after(text, "/Kids")?);
    let link = text.split("/Link").nth(1)?;
    // `/Dest [page …]`, or `/Dest n 0 R` naming an object that holds that array.
    let dest = after(link, "/Dest").or_else(|| {
        let obj = link.split("/Dest").nth(1)?.split('R').next()?.trim().to_string();
        after(text, &format!("\n{obj} obj"))
    })?;
    let target = refs(&dest).into_iter().next()?;
    pages.iter().position(|p| *p == target)
}

/// In a PDF of spreads, Next and Previous Page count from the page the button is on, not from the
/// sheet's first page.
#[test]
fn a_page_step_on_the_right_page_of_a_spread_counts_from_that_page() {
    let mut d = Document::new(&NewDocument { pages: 4, ..NewDocument::default() });
    let lid = d.default_layer();
    assert_eq!(d.spreads.len(), 3, "facing pages: page 1, pages 2 and 3, page 4");
    let right = d.spreads[1].pages[1].bounds();
    let go = ItemId(d.alloc());
    let mut it =
        Item::new(go, lid, Shape::Rectangle, shapes::rectangle(Rect::new(right.x0 + 72.0, right.y0 + 72.0, right.x0 + 200.0, right.y0 + 120.0)));
    it.name = "Go".into();
    let actions = vec![ActionEntry::new(ButtonAction::GoToNextPage { zoom: Zoom::Inherit })];
    it.button = Some(Button { events: vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions }] });
    d.insert_item(SpreadRef::Doc(1), it, None).unwrap();
    assert_eq!(d.page_of_item(go), Some(2), "Go is on page 3, the right page of the middle spread");

    let (_, text) = export(&d, PdfOptions { standard: Standard::PdfX4, spreads: true, media: true, ..PdfOptions::default() });
    assert_eq!(first_link_target(&text), Some(2), "Next Page from page 3 goes to page 4, on the last sheet");
}

/// A PDF file specification `/a/b` names volume `a`, which a viewer may take as a network host: a stored path
/// with a root but no drive letter is left out and reported, and relative and drive paths are still written.
#[test]
fn a_file_path_with_a_root_and_no_drive_is_not_written_as_a_file_specification() {
    let mut d = Document::new(&NewDocument { pages: 1, ..NewDocument::default() });
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let on = |action| ActionEntry { action, enabled: true };
    let open = |path: &str| on(ButtonAction::OpenFile { path: path.into() });
    let actions = vec![
        open("/host/share/x.pdf"),
        open("\\host\\share\\run.exe"),
        on(ButtonAction::GoToDestination {
            anchor: 0,
            document: "/host/share/doc.designcraft".into(),
            anchor_name: "Intro".into(),
            zoom: Zoom::Inherit,
        }),
        open("docs/near.pdf"),
        open("C:\\docs\\far.pdf"),
    ];
    let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(72.0, 72.0, 200.0, 120.0)));
    it.name = "Open".into();
    it.button = Some(Button { events: vec![EventActions { event: ButtonEvent::ReleaseOrTap, actions }] });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();

    let (_, text) = export(&d, PdfOptions { media: true, ..PdfOptions::default() });
    assert!(!text.contains("(/host"), "a root-absolute path is written as a file specification");
    assert!(text.contains("(docs/near.pdf)") && text.contains("(/C/docs/far.pdf)"), "relative and drive paths are written");
    let issues = designcraft_doc::button_issues(&d, designcraft_doc::ExportTarget::Pdf);
    assert_eq!(issues.iter().map(|i| i.index).collect::<Vec<_>>(), [0, 1, 2], "the paths left out are reported: {issues:?}");
}
