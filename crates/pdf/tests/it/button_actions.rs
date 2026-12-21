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
