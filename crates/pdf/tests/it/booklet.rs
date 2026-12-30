//! Print Booklet's plan against a model of the finished job: the printed sheets are folded, nested
//! and read through, and the pages must come out in order.

use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::{Document, Fill, Item, ItemId, Shape, SpreadRef, build::NewDocument};
use designcraft_geom::{Rect, shapes};
use designcraft_pdf::{
    Binding, BookletKind, BookletOptions, BookletPlan, BookletSpread, ConflictCode, Face, Marks, PdfError, PdfOptions, plan_booklet,
};

const WIDTH: f64 = 100.0;

/// A document whose pages with an index in `inked` hold a black box.
fn document(pages: usize, facing_pages: bool, right_to_left: bool, inked: impl Fn(usize) -> bool) -> Document {
    let new = NewDocument { width: WIDTH, height: 150.0, pages, facing_pages, right_to_left_binding: right_to_left, ..Default::default() };
    let mut doc = Document::new(&new);
    for abs in (0..pages).filter(|p| inked(*p)) {
        let (si, pi) = doc.page_loc(abs).unwrap();
        let x = doc.spreads[si].pages[pi].x;
        let box_ = shapes::rectangle(Rect::new(x + 10.0, 10.0, x + 30.0, 40.0));
        let mut item = Item::new(ItemId(doc.alloc()), doc.default_layer(), Shape::Rectangle, box_);
        item.fill = Fill::swatch("[Black]");
        doc.insert_item(SpreadRef::Doc(si), item, None).unwrap();
    }
    doc
}

/// The pages a reader meets turning through part `part`: each signature's sheets nested as printed
/// and folded, one signature after another; one-sided spreads in turn.
fn read_through(plan: &BookletPlan, part: usize, binding: Binding) -> Vec<Option<usize>> {
    let spreads: Vec<&BookletSpread> = plan.spreads.iter().filter(|sp| sp.part == part).collect();
    // The leaf the reader has turned to lies on the far side of the fold from the spine's cover.
    let (first, second) = if binding == Binding::Left { (0, 1) } else { (1, 0) };
    let mut read = Vec::new();
    for signature in spreads.chunk_by(|a, b| a.face.is_some() && a.signature == b.signature) {
        if signature[0].face.is_none() {
            let mut row = signature[0].cells.clone();
            if binding == Binding::Right {
                row.reverse();
            }
            read.extend(row);
            continue;
        }
        let mut inner_half = Vec::new();
        for sheet in signature.chunks(2) {
            let [front, back] = sheet else { panic!("a sheet without its back") };
            assert_eq!((front.face, back.face, front.sheet), (Some(Face::Front), Some(Face::Back), back.sheet));
            read.extend([front.cells[second], back.cells[first]]);
            inner_half.splice(0..0, [back.cells[second], front.cells[first]]);
        }
        read.extend(inner_half);
    }
    read
}

#[test]
fn every_booklet_reads_in_order_once_folded() {
    const FULL: usize = 37;
    let kinds = [
        (BookletKind::SaddleStitch, None, 4),
        (BookletKind::PerfectBound, Some(4), 4),
        (BookletKind::PerfectBound, Some(8), 8),
        (BookletKind::PerfectBound, None, 16),
        (BookletKind::TwoUpConsecutive, None, 2),
        (BookletKind::ThreeUpConsecutive, None, 3),
        (BookletKind::FourUpConsecutive, None, 4),
    ];
    type Inked = fn(usize) -> bool;
    let inks: [Inked; 4] = [|_| true, |_| false, |p| p % 3 != 1, |p| p >= 5];
    for (ink, right_to_left) in inks.into_iter().flat_map(|ink| [(ink, false), (ink, true)]) {
        let doc = document(FULL, true, right_to_left, ink);
        let binding = if right_to_left { Binding::Right } else { Binding::Left };
        for (kind, signature_size, fill) in kinds {
            for count in [1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 20, 33, FULL] {
                // Out of order, so positions aren't page numbers.
                let pages: Vec<usize> = (0..count).map(|i| (i * 5) % FULL).collect();
                for (print_blank_pages, print_blank_spreads) in [(true, true), (true, false), (false, true), (false, false)] {
                    let case = format!("{kind:?} {signature_size:?} {binding:?} {count} pages, blanks {print_blank_pages} {print_blank_spreads}");
                    let opts = BookletOptions {
                        kind,
                        signature_size,
                        // The second imposition starts over: its order must not depend on the first.
                        parts: Some(vec![pages.clone(), vec![], (0..count).collect()]),
                        print_blank_pages,
                        print_blank_spreads,
                        ..Default::default()
                    };
                    let plan = plan_booklet(&doc, &Cache::new(), &opts).unwrap();
                    let kept = |pages: Vec<usize>| pages.into_iter().filter(|p| print_blank_pages || ink(*p)).collect::<Vec<_>>();
                    let selected: Vec<_> = [pages.clone(), (0..count).collect()].map(kept).into_iter().filter(|p| !p.is_empty()).collect();
                    assert_eq!(plan.refusal().is_some(), selected.is_empty(), "{case}");
                    assert_eq!(plan.parts.iter().map(|p| p.pages.clone()).collect::<Vec<_>>(), selected, "{case}");
                    for (i, pages) in selected.iter().enumerate() {
                        let read = read_through(&plan, i, binding);
                        if print_blank_spreads {
                            let padded: Vec<_> = (0..pages.len().next_multiple_of(fill)).map(|p| pages.get(p).copied()).collect();
                            assert_eq!(read, padded, "{case}");
                        } else {
                            assert_eq!(&read.into_iter().flatten().collect::<Vec<_>>(), pages, "{case}");
                            let of_part = plan.spreads.iter().filter(|sp| sp.part == i).collect::<Vec<_>>();
                            let sides = if of_part[0].face.is_some() { 2 } else { 1 };
                            assert!(of_part.chunks(sides).all(|sheet| sheet.iter().any(|sp| sp.cells.iter().any(Option::is_some))), "{case}");
                        }
                    }
                }
            }
        }
    }
}

/// Folding `sheets` nested sheets pushes the inner ones out by the creep in equal steps: the space
/// between the two pages of a side shrinks by that much from the outermost sheet to the innermost.
#[test]
fn creep_closes_the_gap_in_equal_steps_toward_the_innermost_sheet() {
    let doc = document(40, true, false, |_| false);
    let kinds = [(BookletKind::SaddleStitch, None, 0.0), (BookletKind::PerfectBound, Some(16), 30.0), (BookletKind::PerfectBound, Some(8), 30.0)];
    for (kind, signature_size, space_between) in kinds {
        for (creep, binding) in [-24.0, 0.0, 24.0].into_iter().flat_map(|c| [(c, Binding::Left), (c, Binding::Right)]) {
            let opts = BookletOptions { kind, signature_size, space_between, creep, binding: Some(binding), ..Default::default() };
            let plan = plan_booklet(&doc, &Cache::new(), &opts).unwrap();
            assert!(plan.refusal().is_none());
            let part = &plan.parts[0];
            let sheets = signature_size.unwrap_or(40) / 4;
            for sp in &plan.spreads {
                let (left, right) = (sp.rects[0], sp.rects[1]);
                // The sheet that stays put is the outermost for negative creep, the innermost for positive.
                let from_fixed = if creep < 0.0 { sp.sheet as f64 } else { sp.sheet as f64 - (sheets - 1) as f64 };
                let expected = space_between - from_fixed * creep.abs() / (sheets - 1) as f64;
                assert!((right.x0 - left.x1 - expected).abs() < 1e-6, "{kind:?} {creep} sheet {}: {left:?} {right:?}", sp.sheet);
                assert!((left.x0 - (part.sheet_size.0 - right.x1)).abs() < 1e-6, "both pages move alike");
                assert!(left.x0 > -1e-6 && right.x1 < part.sheet_size.0 + 1e-6, "automatic margins hold the pages moved outward");
            }
        }
    }
}

/// Without room for the outward pages the plan says what is lost; one sheet has no creep.
#[test]
fn creep_that_is_cut_off_or_has_no_effect_is_said() {
    let doc = document(16, true, false, |_| false);
    let codes = |creep: f64, margins: Option<[f64; 4]>, pages: usize| -> Vec<ConflictCode> {
        let opts = BookletOptions { creep, margins, parts: Some(vec![(0..pages).collect()]), ..Default::default() };
        plan_booklet(&doc, &Cache::new(), &opts).unwrap().conflicts.iter().map(|c| c.code).collect()
    };
    assert!(codes(24.0, None, 16).is_empty());
    assert!(codes(24.0, Some([0.0, 0.0, 12.0, 12.0]), 16).is_empty());
    assert_eq!(codes(24.0, Some([0.0, 0.0, 12.0, 5.0]), 16), [ConflictCode::CreepClipped]);
    assert!(codes(-24.0, Some([0.0; 4]), 16).is_empty());
    assert_eq!(codes(24.0, Some([0.0; 4]), 4), [ConflictCode::CreepNeedsSheets]);
    // 200 pt is where the innermost pages, 100 pt wide, are past the fold altogether.
    assert!(codes(-199.0, None, 16).is_empty());
    assert_eq!(codes(-200.0, None, 16), [ConflictCode::SpaceBelowCreep]);
}

/// Marks and the pages moved outward share the margin: it is as wide as the wider of the two.
#[test]
fn marks_and_outward_pages_share_the_margin() {
    let doc = document(16, true, false, |_| false);
    let left = |crop: bool, creep: f64, margins: Option<[f64; 4]>| {
        let marks = Marks { crop, offset: 10.0, ..Marks::NONE };
        let opts = BookletOptions { creep, margins, pdf: PdfOptions { marks, ..Default::default() }, ..Default::default() };
        let plan = plan_booklet(&doc, &Cache::new(), &opts).unwrap();
        (plan.parts[0].margins[2], plan.conflicts.iter().map(|c| c.code).collect::<Vec<_>>())
    };
    let (marks, creep) = (left(true, 0.0, None).0, left(false, 40.0, None).0);
    assert!(marks > creep && creep > 0.0);
    assert_eq!(left(true, 40.0, None).0, marks, "the marks' margin holds the pages");
    assert_eq!(left(true, 2.0 * marks + 40.0, None).0, marks + 20.0, "pages past the marks widen it");
    let cut = left(true, 40.0, Some([marks, marks, creep + 1.0, marks])).1;
    assert_eq!(cut, [ConflictCode::MarksClipped], "the pages still fit");
}

/// A sheet longer than a PDF page can be is a refusal of its part.
#[test]
fn sheets_past_the_longest_pdf_page_are_refused() {
    let doc = document(4, true, false, |_| true);
    let codes = |space_between: f64, paper: Option<(f64, f64)>| -> Vec<ConflictCode> {
        let opts = BookletOptions { kind: BookletKind::TwoUpConsecutive, space_between, paper, ..Default::default() };
        plan_booklet(&doc, &Cache::new(), &opts).unwrap().conflicts.iter().map(|c| c.code).collect()
    };
    assert!(codes(14_400.0 - 2.0 * WIDTH, None).is_empty());
    assert_eq!(codes(14_401.0 - 2.0 * WIDTH, None), [ConflictCode::SheetTooLarge]);
    assert_eq!(codes(14_400.0, Some((500.0, 500.0))), [ConflictCode::SpreadScaled], "on paper it is scaled");
    assert_eq!(codes(0.0, Some((500.0, 14_401.0))), [ConflictCode::SheetTooLarge]);
}

#[test]
fn values_no_booklet_can_have_are_refused() {
    let doc = document(8, true, false, |_| true);
    let bound = || BookletOptions { kind: BookletKind::PerfectBound, space_between: 20.0, ..Default::default() };
    let wide = Marks { offset: 1e300, ..Marks::ALL };
    let mut hostile = vec![
        BookletOptions { creep: 5.0, kind: BookletKind::TwoUpConsecutive, ..Default::default() },
        BookletOptions { signature_size: Some(8), ..Default::default() },
        BookletOptions { bleed_between: 2.0, ..Default::default() },
        BookletOptions { bleed_between: 10.5, ..bound() },
        BookletOptions { pdf: PdfOptions { marks: wide, ..Default::default() }, ..Default::default() },
        // One page too many to impose, and one imposition too many.
        BookletOptions { parts: Some(vec![vec![0; 100_001]]), ..Default::default() },
        BookletOptions { parts: Some(vec![vec![0]; 101]), ..Default::default() },
        // Each imposition is within the limit, all of them together aren't.
        BookletOptions { parts: Some(vec![vec![0; 60_000]; 2]), ..Default::default() },
    ];
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1e300, 1e300] {
        hostile.extend([
            BookletOptions { creep: bad, ..bound() },
            BookletOptions { bleed_between: bad, ..bound() },
            BookletOptions { margins: Some([0.0, 0.0, 0.0, bad]), ..Default::default() },
        ]);
    }
    hostile.extend([f64::NAN, f64::INFINITY, 1e300].map(|bad| BookletOptions { space_between: bad, ..Default::default() }));
    hostile.extend([f64::NAN, f64::INFINITY, 0.0, -5.0].map(|bad| BookletOptions { paper: Some((500.0, bad)), ..Default::default() }));
    hostile.extend([0, 2, 6, 1028, usize::MAX - 3].map(|bad| BookletOptions { signature_size: Some(bad), ..bound() }));
    for opts in hostile {
        assert!(matches!(plan_booklet(&doc, &Cache::new(), &opts), Err(PdfError::Unsupported(_))), "{opts:?}");
    }
    for page in [8, usize::MAX] {
        let opts = BookletOptions { parts: Some(vec![vec![0, page]]), ..Default::default() };
        assert!(matches!(plan_booklet(&doc, &Cache::new(), &opts), Err(PdfError::BadPage(_))));
    }
    let mut empty = document(1, false, false, |_| true);
    empty.spreads.clear();
    assert_eq!(plan_booklet(&empty, &Cache::new(), &BookletOptions::default()).unwrap().refusal().unwrap().code, ConflictCode::NoPages);
}

/// Pages on hidden spreads are taken out before anything else looks at the pages.
#[test]
fn hidden_spreads_are_left_out_of_every_part() {
    let mut doc = document(8, true, false, |_| true);
    // Pages 2 and 3, of another size than the rest.
    let hidden = Arc::make_mut(&mut doc.spreads[1]);
    hidden.hidden = true;
    hidden.pages.iter_mut().for_each(|page| page.height = 90.0);
    let plan = |parts: Option<Vec<Vec<usize>>>| plan_booklet(&doc, &Cache::new(), &BookletOptions { parts, ..Default::default() }).unwrap();
    let whole = plan(None);
    assert!(whole.refusal().is_none(), "hidden pages have no say in the page size");
    assert_eq!((whole.parts[0].pages.clone(), whole.skipped_hidden), (vec![0, 3, 4, 5, 6, 7], 2));
    let some = plan(Some(vec![vec![1, 2], vec![2, 3, 0]]));
    assert_eq!((some.parts.len(), some.parts[0].pages.clone(), some.skipped_hidden), (1, vec![3, 0], 3));
    let none = plan(Some(vec![vec![1], vec![2]]));
    assert!(none.refusal().unwrap().message.contains("hidden spread"));
}
