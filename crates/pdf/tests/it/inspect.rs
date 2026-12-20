//! `designcraft_pdf::inspect` reads an export back: which strokes overprint, and the clip around a
//! frame whose graphic is larger than the frame.
use crate::image_fixtures::cmyk_tiff;
use designcraft_compose::Cache;
use designcraft_doc::{Asset, AssetId, Content, Document, Fitting, Graphic, Item, ItemId, Shape, SpreadRef, Stroke, build::NewDocument};
use designcraft_geom::{Affine, Rect, shapes};
use designcraft_pdf::inspect::{PageRect, inspect};
use designcraft_pdf::{PdfOptions, export_pdf_with_report};

const CYAN: &str = "C=100 M=0 Y=0 K=0";

fn stroked_box(d: &mut Document, r: Rect, overprint: bool) {
    let mut item = Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, shapes::rectangle(r));
    item.stroke = Stroke { swatch: CYAN.into(), tint: 1.0, weight: 2.0, overprint, ..Stroke::none() };
    d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
}

/// A frame at `frame` holding a 2×1 px image drawn 200 × 100 pt from the frame's corner, so it
/// reaches past the frame's right and bottom edges.
fn clipped_graphic(d: &mut Document, frame: Rect) {
    let asset = AssetId(d.alloc());
    let data = cmyk_tiff(None, false);
    d.assets.insert(
        asset,
        std::sync::Arc::new(Asset {
            id: asset,
            name: "inks.tif".into(),
            mime: designcraft_images::mime(&data).into(),
            data: data.into(),
            pixels: Some((2, 1)),
            ..Default::default()
        }),
    );
    let mut item = Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, shapes::rectangle(frame));
    item.content = Content::Graphic(Graphic {
        layer_options: None,
        asset,
        size: (2.0, 1.0),
        xf: Affine::translate((frame.x0, frame.y0)) * Affine::scale(100.0),
        clip: None,
        auto_fit: Fitting::None,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
    });
    d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
}

fn inside(inner: PageRect, outer: Rect) -> bool {
    let eps = 0.5;
    inner[0] >= outer.x0 - eps && inner[1] >= outer.y0 - eps && inner[0] + inner[2] <= outer.x1 + eps && inner[1] + inner[3] <= outer.y1 + eps
}

fn overlaps(a: PageRect, b: Rect) -> bool {
    a[0] < b.x1 && b.x0 < a[0] + a[2] && a[1] < b.y1 && b.y0 < a[1] + a[3]
}

#[test]
fn the_reader_tells_overprinting_strokes_apart_and_finds_a_frames_clip() {
    let mut d = Document::new(&NewDocument { width: 300.0, height: 300.0, facing_pages: false, ..Default::default() });
    let (plain, over, frame) = (Rect::new(20.0, 20.0, 80.0, 80.0), Rect::new(120.0, 20.0, 180.0, 80.0), Rect::new(20.0, 150.0, 120.0, 200.0));
    stroked_box(&mut d, plain, false);
    stroked_box(&mut d, over, true);
    clipped_graphic(&mut d, frame);
    for compress in [false, true] {
        let report = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compress, ..Default::default() }).unwrap();
        let pages = inspect(&report.bytes, None).unwrap();
        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        let strokes_over = |r: Rect| page.paths.iter().filter(|p| p.stroke && overlaps(p.rect, r)).map(|p| p.overprint_stroke).collect::<Vec<_>>();
        let (plain_op, over_op) = (strokes_over(plain), strokes_over(over));
        assert!(!plain_op.is_empty() && plain_op.iter().all(|o| !o), "the plain box's stroke doesn't overprint: {page:?}");
        assert!(!over_op.is_empty() && over_op.iter().all(|o| *o), "the other box's stroke overprints: {page:?}");
        // The image reaches past the frame; a clip inside the frame (and inside nothing smaller
        // than the image) keeps it there.
        assert!(page.clips.iter().any(|c| inside(*c, frame) && c[2] > 0.5 * frame.width()), "a clip lies inside the frame: {:?}", page.clips);
        assert!(!page.clips.iter().any(|c| inside(*c, plain) || inside(*c, over)), "nothing clips the stroked boxes: {:?}", page.clips);
    }
}
