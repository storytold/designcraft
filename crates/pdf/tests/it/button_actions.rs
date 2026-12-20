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
