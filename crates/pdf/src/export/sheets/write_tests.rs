//! The written sheets as they look when drawn: vector pages and page pictures, cut, scaled, turned and tiled.

use super::super::plan::{CustomPaper, Orient, Paper, Position, ScaleMode, SheetSetup, Tile, plan_sheets};
use super::*;
use crate::{GrayPage, Mirror, RasterBudget, RasterPdf, RasterRows, RasterSpace, gray_pdf};
use designcraft_geom::Rect;

/// The page every test prints, 40 × 60 points: the greys of its four quarters, along the rows.
const QUARTERS: [u8; 4] = [0, 60, 120, 180];
const SIZE: [f64; 2] = [40.0, 60.0];

fn page_box() -> PageBox {
    let whole = Rect::new(0.0, 0.0, SIZE[0], SIZE[1]);
    PageBox { size: SIZE, trim: whole, printed: whole, flip: [false; 2], zero: [0.0; 2] }
}

/// The page as the picture Print as Bitmap makes.
fn picture() -> Vec<u8> {
    gray_pdf([Ok(GrayPage { points: (40.0, 60.0), size: (2, 2), pixels: QUARTERS.to_vec() })], "Picture").unwrap()
}

/// The page as a plate.
fn plate() -> Vec<u8> {
    let mut rows = RasterRows::new(2, RasterSpace::Gray, &RasterBudget::new(1 << 20)).unwrap();
    rows.push(&QUARTERS).unwrap();
    let mut pdf = RasterPdf::default();
    pdf.page((SIZE[0], SIZE[1]), rows, Mirror::default(), None).unwrap();
    pdf.finish("Plate").unwrap()
}

/// The page drawn with fills.
fn vectors() -> Vec<u8> {
    let mut writer = Writer::new(krilla::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::new(Size::from_wh(40.0, 60.0).unwrap()));
    let mut surface = page.surface();
    for (at, grey) in QUARTERS.into_iter().enumerate() {
        let (x, y) = ((at % 2) as f64 * 20.0, (at / 2) as f64 * 30.0);
        let quarter = to_path(&Rect::new(x, y, x + 20.0, y + 30.0).to_path(0.1)).unwrap();
        surface.set_fill(Some(krilla::paint::Fill { paint: luma::Color::new(grey).into(), ..Default::default() }));
        surface.draw_path(&quarter);
    }
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

/// The grey of sheet `index` of `pdf` at a point, and the sheet's size.
fn drawn(pdf: &[u8], index: usize) -> (impl Fn(f64, f64) -> u8 + use<>, (f32, f32)) {
    let doc = craft_pdf::open_slice(pdf, None).unwrap();
    let page = doc.pages().get(index).unwrap();
    let options = craft_pdf::raster::Options { scale: [4.0, 4.0], background: [255; 4], ..Default::default() };
    let picture = craft_pdf::raster::render(page, &craft_pdf::raster::RenderCache::new(), &Default::default(), &options).unwrap();
    let (bytes, size) = (picture.bytes().to_vec(), page.render_dimensions());
    let width = (size.0 * 4.0) as usize;
    (move |x: f64, y: f64| bytes[((y * 4.0) as usize * width + (x * 4.0) as usize) * 4], size)
}

/// Where each sheet shows which quarter: the plan says where a quarter's middle comes out, and there the sheet has its grey;
/// a point outside the page is blank.
#[test]
fn every_kind_of_page_is_drawn_where_the_plan_puts_it() {
    let full = ScaleMode::Percent { width: 100.0, height: 100.0 };
    let letterlike = Paper::Size([70.0, 100.0]);
    let custom = CustomPaper { offset: 6.0, gap: 10.0, transverse: true, ..Default::default() };
    let setups = [
        SheetSetup { paper: letterlike.clone(), ..Default::default() },
        SheetSetup { paper: letterlike.clone(), orientation: Orient::ReverseLandscape, ..Default::default() },
        SheetSetup {
            paper: letterlike.clone(),
            scale: ScaleMode::Percent { width: 150.0, height: 50.0 },
            position: Position::TopLeft,
            ..Default::default()
        },
        SheetSetup { paper: Paper::Custom(custom), scale: full, ..Default::default() },
        SheetSetup { paper: Paper::Size([30.0, 40.0]), scale: full, tile: Tile::Auto { overlap: 5.0 }, ..Default::default() },
        SheetSetup { paper: Paper::Size([30.0, 40.0]), scale: full, tile: Tile::Justified { overlap: 5.0 }, ..Default::default() },
        SheetSetup { paper: letterlike, thumbnails: Some(4), ..Default::default() },
    ];
    for (kind, pdf) in [("picture", picture()), ("plate", plate()), ("vectors", vectors())] {
        for setup in &setups {
            let plan = plan_sheets(&[page_box()], setup).unwrap();
            let sheets = export_sheets(pdf.clone(), &[page_box()], &plan, "Sheets").unwrap();
            let mut seen = [false; 4];
            for (index, sheet) in plan.sheets.iter().enumerate() {
                let context = format!("sheet {index} of the {kind} with {setup:?}");
                let (grey, size) = drawn(&sheets, index);
                assert!((f64::from(size.0) - sheet.size[0]).abs() < 0.01 && (f64::from(size.1) - sheet.size[1]).abs() < 0.01, "{context}");
                let cell = &sheet.cells[0];
                for (at, expected) in QUARTERS.into_iter().enumerate() {
                    let middle = ((at % 2) as f64 * 20.0 + 10.0, (at / 2) as f64 * 30.0 + 15.0);
                    let on = cell.matrix * designcraft_geom::Point::from(middle);
                    if cell.clip.inflate(-1.0, -1.0).contains(on) {
                        assert!(grey(on.x, on.y).abs_diff(expected) < 4, "quarter {at}: {context}");
                        seen[at] = true;
                    }
                }
                // Just beyond each corner of the page the sheet is blank, where there is sheet.
                for beyond in [(-2.0, -2.0), (42.0, 62.0)] {
                    let on = cell.matrix * designcraft_geom::Point::from(beyond);
                    if on.x > 0.5 && on.y > 0.5 && on.x < sheet.size[0] - 0.5 && on.y < sheet.size[1] - 0.5 {
                        assert_eq!(grey(on.x, on.y), 255, "{context}");
                    }
                }
            }
            assert_eq!(seen, [true; 4], "every quarter shows on some sheet: the {kind} with {setup:?}");
        }
    }
}

/// A page tiled over many sheets is in the file once.
#[test]
fn tiles_share_one_copy_of_the_page() {
    let size = |tile, paper| {
        let scale = ScaleMode::Percent { width: 100.0, height: 100.0 };
        let plan = plan_sheets(&[page_box()], &SheetSetup { paper: Paper::Size(paper), scale, tile, ..Default::default() }).unwrap();
        (export_sheets(noise(), &[page_box()], &plan, "Tiles").unwrap().len(), plan.sheets.len())
    };
    let (one, _) = size(Tile::Off, [40.0, 60.0]);
    let (many, sheets) = size(Tile::Auto { overlap: 0.0 }, [10.0, 10.0]);
    assert_eq!(sheets, 24);
    assert!(many < one * 2, "{many} bytes for {sheets} sheets, {one} for one");
}

/// A picture of the page that doesn't compress.
fn noise() -> Vec<u8> {
    let mut state = 1u32;
    let pixels = (0..200 * 300).map(|_| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    });
    gray_pdf([Ok(GrayPage { points: (40.0, 60.0), size: (200, 300), pixels: pixels.collect() })], "Noise").unwrap()
}

/// A plan for other pages than the PDF has is refused.
#[test]
fn a_plan_for_other_pages_is_refused() {
    let plan = plan_sheets(&[page_box(), page_box()], &SheetSetup::default()).unwrap();
    assert!(matches!(export_sheets(picture(), &[page_box(), page_box()], &plan, "Two"), Err(PdfError::Write(_))));
    assert_eq!(export_sheets(picture(), &[], &SheetPlan::default(), "None"), Err(PdfError::NoPages));
}
