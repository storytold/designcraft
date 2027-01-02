use designcraft_color::swatch::{ColorType, SwatchValue};
use designcraft_color::{Color, Swatch};
use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, Fill, Item, ItemId, ParaFormat, SpreadRef};
use designcraft_geom::Rect;

use crate::*;

pub(crate) fn doc_with_text(text: &str) -> Document {
    let mut d = Document::new(&NewDocument { pages: 2, ..NewDocument::default() });
    let lid = d.default_layer();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 576.0, 300.0), lid, text, ParaFormat::default()).unwrap();
    d
}

fn add_box(d: &mut Document, r: Rect, swatch: &str) {
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut b = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
    b.fill = Fill::swatch(swatch);
    d.insert_item(SpreadRef::Doc(0), b, None).unwrap();
}

fn uncompressed(d: &Document, opts: PdfOptions) -> String {
    let bytes = export_pdf(d, &Cache::new(), &PdfOptions { compress: false, ..opts }).expect("export");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Text of every page through hayro's interpreter (glyph → Unicode via ToUnicode / ActualText).
pub(crate) fn extract_text(bytes: &[u8]) -> Vec<String> {
    use craft_pdf::syntax::Pdf;
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };
    struct Ex(String);
    impl Device<'_> for Ex {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &Paint<'_>, _: &PathDrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, g: &Glyph<'_>, _: kurbo::Affine, _: kurbo::Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
            match g.as_unicode() {
                Some(hayro_cmap::BfString::Char(c)) => self.0.push(c),
                Some(hayro_cmap::BfString::String(s)) => self.0.push_str(&s),
                None => self.0.push('\u{FFFD}'),
            }
        }
        fn draw_image(&mut self, _: Image<'_, '_>, _: kurbo::Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }
    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    let cache = InterpreterCache::new();
    pdf.pages()
        .iter()
        .map(|page| {
            let mut ctx =
                Context::new(kurbo::Affine::IDENTITY, kurbo::Rect::new(0.0, 0.0, 1.0, 1.0), &cache, pdf.xref(), InterpreterSettings::default());
            let mut ex = Ex(String::new());
            interpret_page(page, &mut ctx, &mut ex);
            ex.0
        })
        .collect()
}

#[test]
fn exports_valid_pdf_with_one_page_per_page() {
    let d = doc_with_text("Hello DesignCraft");
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.7"));
    let pdf = craft_pdf::syntax::Pdf::new(bytes.clone()).expect("parse");
    assert_eq!(pdf.pages().len(), 2);
}

#[test]
fn discretionary_hyphen_pdf_text_follows_visible_breaks() {
    let text = "Wir möchten uns ganz besonders herzlich bei folgenden Personen bedanken, die auf unterschied\u{ad}lichste Weise zur Entstehung dieses Lehrbuches beigetragen haben:";
    for composer in [designcraft_doc::Composer::SingleLine, designcraft_doc::Composer::Paragraph] {
        for (width, expected) in [(430.0, "unterschied-lichste"), (540.0, "unterschiedlichste")] {
            let mut d = Document::new(&NewDocument::default());
            let lid = d.default_layer();
            let para = designcraft_doc::ParaAttrs { composer: Some(composer), hyphenate: Some(false), ..Default::default() };
            let (_, sid) = d
                .add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 36.0 + width, 400.0), lid, text, ParaFormat { para, ..Default::default() })
                .unwrap();
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(9.5));
            for tagged in [false, true] {
                let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged, ..Default::default() }).unwrap();
                let extracted = extract_text(&bytes).concat();
                assert!(extracted.contains(expected), "{composer:?}, width={width}, tagged={tagged}: {extracted:?}");
                assert!(!extracted.contains('\u{ad}'));
            }
        }
    }
}

#[test]
fn text_is_real_text() {
    let d = doc_with_text("Hello DesignCraft — efficient affine");
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("/FontFile2") || s.contains("/FontFile3"), "font embedded");
    assert!(s.contains("/ToUnicode"));
    assert!(s.contains(")Tj") || s.contains("]TJ"), "text operators");
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    let text = extract_text(&bytes);
    let flat: String = text[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("Hello"), "{flat}");
    assert!(text[0].contains("DesignCraft"), "{text:?}");
    assert!(text[0].contains("efficient") && text[0].contains("affine"), "ligatures map back: {text:?}");
}

#[test]
fn colours_keep_their_space() {
    let mut d = doc_with_text("x");
    add_box(&mut d, Rect::new(36.0, 400.0, 136.0, 500.0), "C=100 M=0 Y=0 K=0");
    d.swatches.push(Swatch::color("Brand Red", Color::rgb(0.9, 0.1, 0.1)));
    add_box(&mut d, Rect::new(200.0, 400.0, 300.0, 500.0), "Brand Red");
    d.swatches.push(Swatch {
        name: "PANTONE Test".into(),
        value: SwatchValue::Color { color: Color::cmyk(0.0, 0.5, 1.0, 0.0), color_type: ColorType::Spot },
        locked: false,
        named: true,
        hidden: false,
    });
    add_box(&mut d, Rect::new(320.0, 400.0, 420.0, 500.0), "PANTONE Test");
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("1 0 0 0 k"), "DeviceCMYK fill");
    assert!(s.contains(" rg"), "DeviceRGB fill");
    assert!(s.contains("/Separation") && s.contains("/PANTONE#20Test"), "spot as Separation");
}

/// [Paper] went into print PDFs as `1 1 1 rg`, DeviceRGB white.
#[test]
fn paper_prints_as_no_ink() {
    let mut d = doc_with_text("x");
    add_box(&mut d, Rect::new(36.0, 400.0, 136.0, 500.0), "[Paper]");
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("0 0 0 0 k"), "CMYK, no ink");
    assert!(!s.contains("1 1 1 rg"), "no RGB white");
    // A web document keeps the paper colour.
    d.settings.intent = designcraft_doc::Intent::Web;
    assert!(uncompressed(&d, PdfOptions::default()).contains("1 1 1 rg"));
    // PDF/X has a CMYK output intent whatever the document's intent.
    assert!(!uncompressed(&d, PdfOptions { standard: Standard::PdfX4, ..Default::default() }).contains("1 1 1 rg"));
}

#[test]
fn boxes_bleed_and_marks() {
    let mut d = doc_with_text("x");
    d.settings.bleed = [9.0; 4];
    let s = uncompressed(&d, PdfOptions { bleed: true, ..Default::default() });
    assert!(s.contains("/TrimBox[9 9 621 801]"), "{}", &s[..s.len().min(4000)]);
    assert!(s.contains("/MediaBox[0 0 630 810]"));
    assert!(s.contains("/BleedBox[0 0 630 810]"));
    let s = uncompressed(&d, PdfOptions { bleed: true, marks: Marks::ALL, pages: Some(vec![1]), ..Default::default() });
    // margin = max(offset 6, bleed 9) + 18 = 27
    assert!(s.contains("/MediaBox[0 0 666 846]"), "marks area");
    assert!(s.contains("/All"), "registration colour");
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { marks: Marks::ALL, pages: Some(vec![1]), ..Default::default() }).unwrap();
    let t = extract_text(&bytes);
    assert_eq!(t.len(), 1);
    assert!(t[0].contains("Page 2"), "{t:?}");
}

/// Marks and Bleeds › Use Document Bleed Settings off: the export's own top, bottom, inside and
/// outside bleed, inside and outside following the page side.
#[test]
fn own_bleed_amounts_follow_the_page_side() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: true, ..NewDocument::default() });
    d.settings.bleed = [9.0; 4];
    let own = |page| PdfOptions { bleed: true, bleed_override: Some([1.0, 2.0, 3.0, 4.0]), pages: Some(vec![page]), ..Default::default() };
    // Page 1 is a right page: inside on the left.
    let s = uncompressed(&d, own(0));
    assert!(s.contains("/MediaBox[0 0 619 795]"), "{}", &s[..s.len().min(3000)]);
    assert!(s.contains("/TrimBox[3 2 615 794]"));
    // Page 2 is a left page: outside on the left.
    let s = uncompressed(&d, own(1));
    assert!(s.contains("/TrimBox[4 2 616 794]"));
    // Without `bleed` the amounts are not used.
    let s = uncompressed(&d, PdfOptions { bleed_override: Some([1.0, 2.0, 3.0, 4.0]), pages: Some(vec![0]), ..Default::default() });
    assert!(s.contains("/MediaBox[0 0 612 792]"));
    // Hostile amounts count as no bleed.
    let s = uncompressed(
        &d,
        PdfOptions { bleed: true, bleed_override: Some([f64::NAN, -5.0, f64::INFINITY, 0.0]), pages: Some(vec![0]), ..Default::default() },
    );
    assert!(s.contains("/MediaBox[0 0 612 792]"));
}

/// Include Slug Area: the media box takes in the slug and what lies in it prints; the bleed box
/// stays the bleed.
#[test]
fn slug_area_widens_the_media_box_and_prints() {
    let mut d = doc_with_text("x");
    d.settings.bleed = [9.0; 4];
    d.settings.slug = [20.0, 30.0, 20.0, 20.0];
    d.swatches.push(Swatch {
        name: "Slug Ink".into(),
        value: SwatchValue::Color { color: Color::cmyk(0.0, 0.5, 1.0, 0.0), color_type: ColorType::Spot },
        locked: false,
        named: true,
        hidden: false,
    });
    // A job note in the slug, outside the bleed.
    add_box(&mut d, Rect::new(-19.0, 805.0, 100.0, 815.0), "Slug Ink");
    let with_slug = PdfOptions { bleed: true, slug: Slug::Document, pages: Some(vec![0]), ..Default::default() };
    let s = uncompressed(&d, with_slug.clone());
    assert!(s.contains("/MediaBox[0 0 652 842]"), "{}", &s[..s.len().min(3000)]);
    assert!(s.contains("/TrimBox[20 30 632 822]"));
    assert!(s.contains("/BleedBox[11 21 641 831]"));
    assert!(s.contains("/Slug#20Ink"), "the slug's content prints");
    let s = uncompressed(&d, PdfOptions { slug: Slug::Off, ..with_slug.clone() });
    assert!(s.contains("/MediaBox[0 0 630 810]"));
    assert!(!s.contains("/Slug#20Ink"), "without the slug area it is cut off");
    // Printer's marks reach 27 pt: past the slug on three sides, not at the bottom.
    let s = uncompressed(&d, PdfOptions { marks: Marks::ALL, ..with_slug });
    assert!(s.contains("/MediaBox[0 0 666 849]"));
}

#[test]
fn spreads_and_ranges() {
    let mut d = Document::new(&NewDocument { pages: 4, facing_pages: true, ..NewDocument::default() });
    let _ = &mut d;
    let n = d.page_count();
    assert_eq!(n, 4);
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { spreads: true, ..Default::default() }).unwrap();
    let pages = craft_pdf::syntax::Pdf::new(bytes).unwrap().pages().len();
    assert_eq!(pages, d.spreads.len());
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { pages: Some(vec![1, 2]), ..Default::default() }).unwrap();
    assert_eq!(craft_pdf::syntax::Pdf::new(bytes).unwrap().pages().len(), 2);
    assert_eq!(export_pdf(&d, &Cache::new(), &PdfOptions { pages: Some(vec![9]), ..Default::default() }), Err(PdfError::BadPage(10)));
}

#[test]
fn pdfx4_xmp_has_metadata_date_and_version_id() {
    let d = doc_with_text("Print me");
    let opts = PdfOptions { standard: Standard::PdfX4, created: Some(1_700_000_000), ..Default::default() };
    let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    let text = String::from_utf8_lossy(&r.bytes).to_string();
    assert!(text.contains("<xmp:MetadataDate>2023-11-14T22:13:20Z</xmp:MetadataDate>"), "metadata date");
    assert!(text.contains("<xmpMM:VersionID>1</xmpMM:VersionID>"), "version id");
    assert!(crate::check_pdfx4(&r.bytes).is_empty());
    // Without the two entries the check says so.
    let stripped = text.replace("xmp:MetadataDate", "xmp:Other").replace("xmpMM:VersionID", "xmpMM:Other");
    assert_eq!(crate::check_pdfx4(stripped.as_bytes()).iter().filter(|i| i.contains("xmp")).count(), 2);
}

#[test]
fn standards() {
    let d = doc_with_text("Archive me");
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfA2b, created: Some(1_700_000_000), ..Default::default() });
    let r = r.expect("PDF/A-2b export");
    assert!(String::from_utf8_lossy(&r.bytes).contains("pdfaid"));
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfX4, ..Default::default() }).unwrap();
    assert!(r.bytes.starts_with(b"%PDF-1.6"));
    // Output intent, identification and checks all in place; the update still reads.
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(crate::check_pdfx4(&r.bytes).is_empty());
    // The default working CMYK space is the built-in Coated FOGRA39.
    let intent = crate::print_tests::output_intent(&r.bytes).expect("output intent");
    assert_eq!((intent.identifier.as_str(), intent.condition.as_str()), ("FOGRA39", "Coated FOGRA39 (fitted, craft-cms)"));
    // A plain export fails the checks; both read with the same pages.
    let plain = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert_eq!(
        craft_pdf::syntax::Pdf::new(r.bytes.clone()).unwrap().pages().len(),
        craft_pdf::syntax::Pdf::new(plain.clone()).unwrap().pages().len()
    );
    assert!(crate::check_pdfx4(&plain).len() >= 3);
    assert_eq!(Standard::parse("PDF/X-4"), Some(Standard::PdfX4));
    assert_eq!(Standard::parse("pdfa-2b"), Some(Standard::PdfA2b));
}

#[test]
fn table_gradient_fill_exports_a_shading() {
    let mut d = Document::new(&NewDocument::default());
    let mut gradient = designcraft_color::Gradient::default();
    gradient.stops[0].color = Color::rgb(1.0, 0.0, 0.0);
    gradient.stops[1].color = Color::rgb(0.0, 0.0, 1.0);
    d.swatches.push(Swatch { name: "Table gradient".into(), value: SwatchValue::Gradient { gradient }, locked: false, named: true, hidden: false });
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 300.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(1, 1, 2, 0, 0, 200.0);
    t.rows[0].height = 40.0;
    t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    for cell in &mut t.cells {
        cell.fill = "Table gradient".into();
    }
    d.story_mut(sid).unwrap().insert_table(0, t);
    let pdf = uncompressed(&d, PdfOptions::default());
    assert!(pdf.contains("/ShadingType 2") || pdf.contains("/ShadingType2"), "table fill must export a linear gradient");
}

/// A table edge's dashed stroke carries no dash array of its own, so matching the raw pattern
/// exported it solid while the renderer dashed it -- the PDF disagreed with the screen (#1467,
/// noted in review). The edge goes through `StrokeType::dashes` like every other stroke.
#[test]
fn a_dashed_table_edge_exports_dashed() {
    let table = |kind: designcraft_doc::StrokeType| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        let mut t = designcraft_doc::Table::new(1, 1, 2, 0, 0, 200.0);
        t.rows[0].height = 40.0;
        t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
        t.options.border.weight = 2.0;
        t.options.border.kind = kind;
        d.story_mut(sid).unwrap().insert_table(0, t);
        uncompressed(&d, PdfOptions::default())
    };
    // `d` is the PDF dash operator; krilla writes it `[a b]0 d`, with no space before the phase.
    let ops = |pdf: &str| pdf.replace("]0 d", "] 0 d");

    // Dashed with no pattern of its own: three weights on, two off, as the renderer draws it.
    let dashed = ops(&table(designcraft_doc::StrokeType::Dashed { pattern: vec![] }));
    assert!(dashed.contains("] 0 d"), "a dashed edge exports a dash array");
    assert!(dashed.contains("[6 4] 0 d"), "three weights on, two off at weight 2");

    // A solid edge still writes no dash array, so the check above means something.
    assert!(!ops(&table(designcraft_doc::StrokeType::Solid)).contains("] 0 d"), "a solid edge exports none");
}

#[test]
fn tables_export_cell_text() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "Before", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(9, 2, 2, 1, 0, 300.0);
    t.cell_mut(0, 0).unwrap().text.insert(0, "Ink");
    t.cell_mut(0, 0).unwrap().fill = "C=100 M=0 Y=0 K=0".into();
    t.cell_mut(1, 1).unwrap().text.insert(0, "Plum");
    t.cell_mut(2, 0).unwrap().text.insert(0, "Sunset");
    d.story_mut(sid).unwrap().insert_table(6, t);
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    let text = extract_text(&bytes).concat();
    for w in ["Before", "Ink", "Plum", "Sunset"] {
        assert!(text.contains(w), "{w} missing from {text:?}");
    }
}

#[test]
fn cell_diagonal_lines_export_in_front_of_or_behind_the_cell_text() {
    let export = |lines, in_front| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "", ParaFormat::default()).unwrap();
        let mut t = designcraft_doc::Table::new(9, 1, 1, 0, 0, 200.0);
        let cell = t.cell_mut(0, 0).unwrap();
        cell.text.insert(0, "Ink");
        let stroke = designcraft_doc::CellStroke { weight: 3.0, ..Default::default() };
        cell.diagonal = designcraft_doc::CellDiagonal { lines, stroke, in_front };
        d.story_mut(sid).unwrap().insert_table(0, t);
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
        // The table's edges are 1 pt; the diagonals are the 3 pt strokes.
        paint_order(&bytes).into_iter().filter(|(op, w)| op.ends_with("text") || *w == 3.0).map(|(op, _)| op).collect::<Vec<_>>()
    };
    use designcraft_doc::DiagonalLines;
    let (text, line) = ("fill text".to_string(), "stroke path".to_string());
    assert_eq!(export(DiagonalLines::None, true), [text.clone(), text.clone(), text.clone()]);
    assert_eq!(export(DiagonalLines::Crossed, true), [text.clone(), text.clone(), text.clone(), line.clone(), line.clone()], "Diagonal In Front");
    assert_eq!(export(DiagonalLines::TopLeft, false), [line.clone(), text.clone(), text.clone(), text.clone()], "Content In Front");
}

#[test]
fn drop_cap_text_extracts_in_order() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let para = designcraft_doc::ParaAttrs { drop_cap_lines: Some(3), drop_cap_chars: Some(2), ..Default::default() };
    let text = "Drop caps read in order with the rest of the paragraph, which runs on for a few lines beside the enlarged letters.";
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 236.0, 300.0), lid, text, ParaFormat { para, ..Default::default() }).unwrap();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    let flat: String = extract_text(&bytes)[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.starts_with("Drop caps read in order"), "{flat}");
}

/// A 4×2 CMYK TIFF: the left half 100% K (text in a scan), the right half C0 M100 Y100 K0.
fn cmyk_tiff() -> (Vec<u8>, Vec<u8>) {
    let (k, red) = ([0u8, 0, 0, 255], [0u8, 255, 255, 0]);
    let px: Vec<u8> = (0..2).flat_map(|_| [k, k, red, red]).flatten().collect();
    let mut b = Vec::new();
    tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut b)).unwrap().write_image::<tiff::encoder::colortype::CMYK8>(4, 2, &px).unwrap();
    (b, px)
}

/// A one-row 8-bit grey Photoshop file holding `row`, with a linear grey profile (one that moves
/// the values for display), marked v2.1 so every PDF version takes it.
pub(crate) fn grey_psd_with_profile(row: &[u8]) -> Vec<u8> {
    let mut profile = craft_cms::Profile::gray(craft_cms::math::D50, craft_cms::Curve::gamma(1.0).unwrap()).unwrap().to_bytes().to_vec();
    profile[8..10].copy_from_slice(&[2, 0x10]);
    let mut resource = b"8BIM".to_vec();
    resource.extend(1039u16.to_be_bytes()); // ICC profile
    resource.extend([0, 0]); // empty name
    resource.extend(u32::try_from(profile.len()).unwrap().to_be_bytes());
    resource.extend(profile.iter());
    if resource.len() % 2 == 1 {
        resource.push(0);
    }
    let mut b = Vec::new();
    b.extend(b"8BPS");
    b.extend(1u16.to_be_bytes());
    b.extend([0u8; 6]);
    b.extend(1u16.to_be_bytes()); // channels
    b.extend(1u32.to_be_bytes()); // height
    b.extend(u32::try_from(row.len()).unwrap().to_be_bytes()); // width
    b.extend(8u16.to_be_bytes());
    b.extend(1u16.to_be_bytes()); // grayscale
    b.extend(0u32.to_be_bytes()); // colour mode data
    b.extend(u32::try_from(resource.len()).unwrap().to_be_bytes());
    b.extend(resource);
    b.extend(0u32.to_be_bytes()); // layers
    b.extend(0u16.to_be_bytes()); // raw
    b.extend(row);
    b
}

/// A black `side`² 1-bit grey PNG: well under 1 MB, it decodes to `side`² bytes.
pub(crate) fn blank_png(side: u32) -> Vec<u8> {
    use std::io::Write;
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend(kind);
        out.extend(data);
        out.extend(crc.sum().to_be_bytes());
    };
    let row = vec![0u8; 1 + side.div_ceil(8) as usize];
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    for _ in 0..side {
        z.write_all(&row).unwrap();
    }
    let mut ihdr = [side.to_be_bytes(), side.to_be_bytes()].concat();
    ihdr.extend([1, 0, 0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z.finish().unwrap());
    chunk(&mut png, b"IEND", &[]);
    png
}

pub(crate) fn place(d: &mut Document, data: Vec<u8>, px: (u32, u32)) {
    place_at(d, data, px, designcraft_geom::Affine::translate((72.0, 72.0)) * designcraft_geom::Affine::scale(50.0));
}

/// `place` with the graphic's transform in its frame.
fn place_at(d: &mut Document, data: Vec<u8>, px: (u32, u32), xf: designcraft_geom::Affine) {
    let asset = designcraft_doc::AssetId(d.alloc());
    let mime = designcraft_images::mime(&data).into();
    d.assets.insert(
        asset,
        std::sync::Arc::new(designcraft_doc::Asset {
            id: asset,
            name: "scan.tif".into(),
            mime,
            data: data.into(),
            pixels: Some(px),
            ..Default::default()
        }),
    );
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(72.0, 72.0, 272.0, 172.0)));
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size: (px.0 as f64, px.1 as f64),
        xf,
        clip: None,
        auto_fit: designcraft_doc::Fitting::FillProportionally,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
}

/// A placed image whose linked file wasn't found has no data: the warning says it is missing,
/// not that it could not be decoded.
#[test]
fn a_missing_linked_image_is_reported_as_missing() {
    let mut d = doc_with_text("still here");
    place(&mut d, Vec::new(), (64, 64));
    if let Some(a) = d.assets.values_mut().next() {
        std::sync::Arc::make_mut(a).link = Some("/gone/curtains.jpeg".into());
    }
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("is missing (/gone/curtains.jpeg) and was skipped")), "{:?}", r.warnings);
    assert!(!r.warnings.iter().any(|w| w.contains("could not be decoded")), "{:?}", r.warnings);
}

/// krilla reads PNG, GIF and WebP lazily, so a damaged one passed the exporter's "does it decode"
/// check and failed the whole export when the PDF was written ("PDF writer error: … unexpected
/// end of file"). A cut-off download must be skipped with a warning, as a damaged TIFF is.
#[test]
fn a_cut_off_image_is_skipped_not_fatal() {
    let px = image::RgbaImage::from_fn(64, 64, |x, y| image::Rgba([(x * 37 + y * 11) as u8, (x * 5) as u8, (y * 91) as u8, 255]));
    for format in [image::ImageFormat::Png, image::ImageFormat::Gif, image::ImageFormat::WebP] {
        let mut whole = Vec::new();
        px.write_to(&mut std::io::Cursor::new(&mut whole), format).unwrap();
        let cut = whole[..whole.len() * 9 / 10].to_vec();
        let mut d = doc_with_text("still here");
        place(&mut d, cut, (64, 64));
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert!(r.warnings.iter().any(|w| w.contains("could not be decoded and was skipped")), "{format:?}: {:?}", r.warnings);
        assert!(image_xobjects(&r.bytes).is_empty(), "{format:?}");
        assert!(extract_text(&r.bytes).concat().contains("still"), "{format:?}: the rest of the page is exported");
        // The undamaged file still goes in.
        let mut d = doc_with_text("x");
        place(&mut d, whole, (64, 64));
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap();
        assert!(r.warnings.is_empty(), "{format:?}: {:?}", r.warnings);
        assert_eq!(image_xobjects(&r.bytes).len(), 1, "{format:?}");
    }
}

/// A raster past the RGBA budget is skipped with a warning, also when images are recompressed (#1586).
#[test]
fn an_image_past_the_decode_budget_is_skipped_with_a_warning() {
    let side = 16_385;
    let mut d = doc_with_text("still here");
    place(&mut d, blank_png(side), (side, side));
    for compress_images in [false, true] {
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compress_images, ..Default::default() }).unwrap();
        assert!(r.warnings.iter().any(|w| w.contains("could not be decoded and was skipped")), "compress_images {compress_images}: {:?}", r.warnings);
        assert!(image_xobjects(&r.bytes).is_empty(), "compress_images {compress_images}");
    }
}

/// Every image XObject in a PDF: its /ColorSpace name (`?` when not a name) and decoded samples.
pub(crate) fn image_xobjects(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    use craft_pdf::syntax::object::Name;
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).expect("parse");
    pdf.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
        .map(|s| {
            let cs = s.dict().get::<Name>("ColorSpace").map_or("?".to_string(), |n| n.as_str().to_string());
            (cs, s.decoded().expect("decode").into_owned())
        })
        .collect()
}

/// A placed CMYK TIFF went into PDFs as DeviceRGB (#35): 100% K became RGB black, which the
/// press separates as four-colour black.
#[test]
fn cmyk_tiff_keeps_its_inks() {
    let (tif, px) = cmyk_tiff();
    let mut d = doc_with_text("x");
    place(&mut d, tif, (4, 2));
    for standard in [Standard::None, Standard::PdfX4] {
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard, ..Default::default() }).unwrap();
        assert!(r.warnings.is_empty(), "{standard:?}: {:?}", r.warnings);
        let images = image_xobjects(&r.bytes);
        assert_eq!(images, vec![("DeviceCMYK".to_string(), px.clone())], "{standard:?}");
        assert_eq!(images[0].1[..4], [0, 0, 0, 255], "K only");
    }
}

/// A placed greyscale TIFF went into PDFs as DeviceRGB, unlike a greyscale PNG or JPEG (#1426):
/// a page holding only a black-and-white scan declared colour.
#[test]
fn grey_tiff_exports_as_device_gray() {
    let px: Vec<u8> = vec![0, 64, 128, 255, 255, 128, 64, 0];
    let mut tif = Vec::new();
    tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut tif)).unwrap().write_image::<tiff::encoder::colortype::Gray8>(4, 2, &px).unwrap();
    let mut d = doc_with_text("x");
    place(&mut d, tif, (4, 2));
    for standard in [Standard::None, Standard::PdfX4] {
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard, ..Default::default() }).unwrap();
        assert!(r.warnings.is_empty(), "{standard:?}: {:?}", r.warnings);
        assert_eq!(image_xobjects(&r.bytes), vec![("DeviceGray".to_string(), px.clone())], "{standard:?}");
    }
    // Recompressed, it stays a grey JPEG.
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compress_images: true, compress: false, ..Default::default() }).unwrap();
    let s = String::from_utf8_lossy(&r.bytes);
    assert!(s.contains("/DCTDecode") && s.contains("/DeviceGray") && !s.contains("/DeviceRGB"), "a grey JPEG");
}

/// An 8×8 raster encoded as `fmt`; `alpha` gives it a transparent corner.
fn raster(fmt: image::ImageFormat, alpha: bool) -> Vec<u8> {
    let img =
        image::RgbaImage::from_fn(8, 8, |x, y| image::Rgba([(x * 30) as u8, (y * 30) as u8, 128, if alpha && x == 0 && y == 0 { 0 } else { 255 }]));
    let img = if fmt == image::ImageFormat::Jpeg {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(img).to_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(img)
    };
    let mut b = std::io::Cursor::new(Vec::new());
    img.write_to(&mut b, fmt).unwrap();
    b.into_inner()
}

/// Each image XObject's /Interpolate value (`None` when absent).
fn interpolate_flags(bytes: &[u8]) -> Vec<Option<bool>> {
    use craft_pdf::syntax::object::Name;
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).expect("parse");
    pdf.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
        .map(|s| s.dict().get::<bool>("Interpolate"))
        .collect()
}

/// PDF/A-2b rejected placed PNG, JPEG, GIF and WebP images (#71): they were written with
/// /Interpolate true, which PDF/A forbids. Ordinary exports keep interpolation.
#[test]
fn archival_exports_keep_placed_images_without_interpolation() {
    use image::ImageFormat as F;
    let mut d = doc_with_text("x");
    for (fmt, alpha) in [(F::Png, true), (F::Png, false), (F::Jpeg, false), (F::Gif, true), (F::WebP, true)] {
        place(&mut d, raster(fmt, alpha), (8, 8));
    }
    for compress_images in [false, true] {
        let opts = PdfOptions { compress_images, created: Some(1_700_000_000), ..Default::default() };
        let a = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfA2b, ..opts.clone() });
        let a = a.unwrap_or_else(|e| panic!("PDF/A-2b with images (compress {compress_images}): {e:?}"));
        let flags = interpolate_flags(&a.bytes);
        assert!(flags.len() >= 5, "every placed image is in the PDF/A file: {flags:?}");
        assert!(flags.iter().all(|f| *f != Some(true)), "{flags:?}");
        let plain = export_pdf(&d, &Cache::new(), &opts).unwrap();
        let flags = interpolate_flags(&plain);
        assert!(flags.len() >= 5, "{flags:?}");
        assert!(flags.contains(&Some(true)), "ordinary exports interpolate: {flags:?}");
    }
}

/// What a page draws: each glyph (its text and outline bounds) and each filled path's bounds.
fn drawn(bytes: &[u8]) -> (Vec<(String, kurbo::Point)>, Vec<kurbo::Rect>) {
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };
    use kurbo::Shape as _;
    #[derive(Default)]
    struct Rec(Vec<(String, kurbo::Point)>, Vec<kurbo::Rect>);
    impl Device<'_> for Rec {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, p: &kurbo::BezPath, xf: kurbo::Affine, _: &Paint<'_>, _: &PathDrawMode) {
            self.1.push((xf * p.clone()).bounding_box());
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, g: &Glyph<'_>, xf: kurbo::Affine, glyph_xf: kurbo::Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
            let text = match g.as_unicode() {
                Some(hayro_cmap::BfString::Char(c)) => c.to_string(),
                Some(hayro_cmap::BfString::String(s)) => s,
                None => String::new(),
            };
            self.0.push((text, xf * glyph_xf * kurbo::Point::ORIGIN));
        }
        fn draw_image(&mut self, _: Image<'_, '_>, _: kurbo::Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).expect("parse");
    let cache = InterpreterCache::new();
    let page = &pdf.pages()[0];
    let mut ctx = Context::new(kurbo::Affine::IDENTITY, kurbo::Rect::new(0.0, 0.0, 1.0, 1.0), &cache, pdf.xref(), InterpreterSettings::default());
    let mut rec = Rec::default();
    interpret_page(page, &mut ctx, &mut rec);
    (rec.0, rec.1)
}

/// The page's paint operations in order: `fill`/`stroke` + ` text`/` path` and the stroke width.
fn paint_order(bytes: &[u8]) -> Vec<(String, f32)> {
    paint_events(bytes, false)
}

/// [`paint_order`], with transparency groups when `groups`: `group` (and its opacity) and
/// `end group`.
fn paint_events(bytes: &[u8], groups: bool) -> Vec<(String, f32)> {
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };
    #[derive(Default)]
    struct Rec(Vec<(String, f32)>, bool);
    impl Device<'_> for Rec {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &Paint<'_>, m: &PathDrawMode) {
            self.0.push(match m {
                PathDrawMode::Fill(_) => ("fill path".into(), 0.0),
                PathDrawMode::Stroke(p) => ("stroke path".into(), p.line_width),
            });
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, opacity: f32, _: Option<SoftMask<'_>>, _: BlendMode) {
            if self.1 {
                self.0.push(("group".into(), opacity));
            }
        }
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: kurbo::Affine, _: kurbo::Affine, _: &Paint<'_>, m: &GlyphDrawMode) {
            self.0.push(match m {
                GlyphDrawMode::Fill => ("fill text".into(), 0.0),
                GlyphDrawMode::Stroke(p) => ("stroke text".into(), p.line_width),
                GlyphDrawMode::Invisible => ("invisible text".into(), 0.0),
                GlyphDrawMode::Clip => ("clip text".into(), 0.0),
            });
        }
        fn draw_image(&mut self, _: Image<'_, '_>, _: kurbo::Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {
            if self.1 {
                self.0.push(("end group".into(), 0.0));
            }
        }
    }
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).expect("parse");
    let cache = InterpreterCache::new();
    let page = &pdf.pages()[0];
    let mut ctx = Context::new(kurbo::Affine::IDENTITY, kurbo::Rect::new(0.0, 0.0, 1.0, 1.0), &cache, pdf.xref(), InterpreterSettings::default());
    let mut rec = Rec(Vec::new(), groups);
    interpret_page(page, &mut ctx, &mut rec);
    rec.0
}

#[test]
fn stroke_behind_fill_strokes_the_run_before_filling_it() {
    let export = |behind: bool| {
        let mut d = doc_with_text("I");
        let sid = *d.stories.keys().next().unwrap();
        d.story_mut(sid).unwrap().format_chars(0..1, |f| {
            f.over.stroke = Some(designcraft_color::swatch::BLACK.into());
            f.over.stroke_weight = Some(4.0);
            f.over.stroke_behind_fill = Some(behind);
        });
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
        let ops: Vec<(String, f32)> = paint_order(&bytes).into_iter().filter(|(op, w)| op.ends_with("text") || *w > 0.0).collect();
        (ops, extract_text(&bytes)[0].clone())
    };
    let (over, _) = export(false);
    assert_eq!(over, [("fill text".to_string(), 0.0), ("stroke text".to_string(), 4.0)]);
    let (behind, text) = export(true);
    assert_eq!(behind, [("stroke path".to_string(), 8.0), ("fill text".to_string(), 0.0)], "the double-width stroke goes first");
    assert_eq!(text.trim(), "I", "the text is not duplicated");
}

#[test]
fn pdfa_leaves_out_form_fields_added_after_validation() {
    let mut d = doc_with_text("Archive me");
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut b = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(36.0, 400.0, 200.0, 430.0)));
    b.form_field = Some(designcraft_doc::FormField {
        kind: designcraft_doc::FieldKind::TextField,
        name: "name".into(),
        value: String::new(),
        options: Vec::new(),
        multiline: false,
        required: false,
        font_size: 0.0,
    });
    d.insert_item(SpreadRef::Doc(0), b, None).unwrap();
    let plain = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(String::from_utf8_lossy(&plain).contains("/AcroForm"), "control: a plain export has the field");
    let opts = PdfOptions { standard: Standard::PdfA2b, created: Some(1_700_000_000), ..Default::default() };
    let a = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    let text = String::from_utf8_lossy(&a.bytes).to_string();
    assert!(text.contains("pdfaid"));
    assert!(!text.contains("/AcroForm") && !text.contains("NeedAppearances"), "PDF/A must not get the form update");
    assert!(a.warnings.iter().any(|w| w.contains("PDF/A-2b") && w.contains("left out")), "{:?}", a.warnings);
}

/// A text frame converted to a form field kept drawing its text into the page, under the field's
/// opaque widget: hidden in a viewer, but still in the file for anyone who moves the field or
/// extracts the text (#2810). Where the fields are left out (PDF/X), the text is all there is.
#[test]
fn a_form_fields_frame_text_is_not_hidden_under_its_widget() {
    let mut d = doc_with_a_text_field();
    let lid = d.default_layer();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 80.0), lid, "Visible label", ParaFormat::default()).unwrap();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("/AcroForm"), "the field is exported");
    let text = extract_text(&bytes).concat();
    assert!(text.contains("Visible label"), "other text stays: {text:?}");
    assert!(!text.contains("private"), "the field's frame text must not be in the PDF: {text:?}");
    let opts = PdfOptions { standard: Standard::PdfX4, created: Some(1_700_000_000), ..Default::default() };
    let x4 = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    assert!(extract_text(&x4.bytes).concat().contains("my private text"), "without the field, the text is drawn");
    // Pages for another PDF have no fields either.
    let page = export_pdf(&d, &Cache::new(), &PdfOptions { form_fields: false, ..Default::default() }).unwrap();
    assert!(!String::from_utf8_lossy(&page).contains("/AcroForm") && extract_text(&page).concat().contains("my private text"));
}

/// A page with a text frame converted to a text field holding "my private text".
fn doc_with_a_text_field() -> Document {
    let mut d = Document::new(&NewDocument { pages: 1, ..NewDocument::default() });
    let lid = d.default_layer();
    let (id, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 100.0, 300.0, 140.0), lid, "my private text", ParaFormat::default()).unwrap();
    d.item_mut(id).unwrap().form_field = Some(designcraft_doc::FormField {
        kind: designcraft_doc::FieldKind::TextField,
        name: "name".into(),
        value: String::new(),
        options: Vec::new(),
        multiline: false,
        required: false,
        font_size: 0.0,
    });
    d
}

/// Whether the fields themselves can't be added or only the actions of a button beside them, the
/// export says the fields are missing and draws their text.
#[test]
fn a_field_that_cannot_be_added_keeps_its_frame_text() {
    use crate::forms::unreadable_tests::{unreadable, unreadable_for_buttons};
    use designcraft_doc::{Button, ButtonAction, ButtonEvent, Item, ItemId, Shape};
    let fields = doc_with_a_text_field();
    let mut with_button = fields.clone();
    let rect = designcraft_geom::shapes::rectangle(Rect::new(36.0, 200.0, 136.0, 240.0));
    let mut button = Item::new(ItemId(with_button.alloc()), with_button.default_layer(), Shape::Rectangle, rect);
    button.button = Some(Button::single(ButtonEvent::ReleaseOrTap, ButtonAction::GoToUrl { url: "https://example.com/go".into() }));
    with_button.insert_item(SpreadRef::Doc(0), button, None).unwrap();
    // As when the written file's structure isn't the kind each insertion reads.
    for (d, fault, buttons) in [(&fields, unreadable as fn() -> _, false), (&with_button, unreadable_for_buttons, true)] {
        let report = {
            let _fault = fault();
            export_pdf_with_report(d, &Cache::new(), &PdfOptions { media: buttons, ..PdfOptions::default() }).unwrap()
        };
        let warned = |what: &str| report.warnings.iter().any(|w| w.starts_with(what) && w.contains("couldn't be added"));
        assert!(warned("form fields"), "{:?}", report.warnings);
        assert_eq!(warned("button actions"), buttons, "{:?}", report.warnings);
        assert!(!String::from_utf8_lossy(&report.bytes).contains("/AcroForm"), "no field to hide under");
        let text = extract_text(&report.bytes).concat();
        assert!(text.contains("my private text"), "the frame's text is drawn when its field can't be: {text:?}");
    }
}

#[test]
fn a_booklet_keeps_a_field_frames_text() {
    // A booklet adds no form fields, so the text is the only thing showing the field.
    let d = doc_with_a_text_field();
    let report = export_booklet(&d, &Cache::new(), &BookletOptions::default()).unwrap();
    assert!(!String::from_utf8_lossy(&report.bytes).contains("/AcroForm"), "a booklet adds no fields");
    let text = extract_text(&report.bytes).concat();
    assert!(text.contains("my private text"), "{text:?}");
}

#[test]
fn missing_glyphs_print_as_the_fonts_notdef() {
    // Source Serif 4 lacks 語: its .notdef box is drawn as a path, not as a .notdef glyph
    // (which PDF/A and PDF/UA forbid).
    let boxes = |paths: &[kurbo::Rect]| paths.iter().filter(|r| r.width() > 1.0 && r.width() < 12.0 && r.height() > 3.0 && r.height() < 12.0).count();
    let d = doc_with_text("a語b");
    assert!(!d.settings.glyph_fallback);
    let (glyphs, paths) = drawn(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap());
    assert_eq!(glyphs.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["a", "b"], "{glyphs:?}");
    assert_eq!(boxes(&paths), 1, "{paths:?}");
    let a = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfA2b, ..Default::default() });
    assert!(a.is_ok(), "PDF/A takes the box: {:?}", a.err());
    // A font whose .notdef is empty prints nothing there, as InDesign exports it.
    const FAMILY: &str = "DC Test PDF Empty Notdef";
    let font = designcraft_fonts::testing::font_mapping(FAMILY, &[('a', 'a'), ('b', 'b')]).unwrap();
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::with_empty_notdef(font).unwrap());
    let mut d = doc_with_text("a語b");
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().format_chars(0.."a語b".len(), |f| f.over.font_family = Some(FAMILY.into()));
    let (glyphs, paths) = drawn(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap());
    assert_eq!(glyphs.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["a", "b"], "{glyphs:?}");
    assert_eq!(boxes(&paths), 0, "{paths:?}");
    // The empty .notdef still takes its advance: `b` stays where the layout puts it.
    let cs = designcraft_compose::compose_story(&d, sid, &designcraft_compose::ComposeOptions::default());
    let line = &cs.frames[0].lines[0];
    let x = |c: char| line.glyphs.iter().find(|g| g.rendered_char == c).unwrap().x;
    let notdef = line.glyphs.iter().find(|g| g.gid == 0).unwrap();
    assert!(notdef.adv > 0.0 && x('b') - x('a') > notdef.adv, "the .notdef has an advance");
    let pdf_gap = glyphs[1].1.x - glyphs[0].1.x;
    assert!((pdf_gap - (x('b') - x('a'))).abs() < 0.01, "pdf {pdf_gap}, layout {}", x('b') - x('a'));
}

#[test]
fn exports_embedded_text_from_footnotes() {
    use designcraft_doc::{AnchorPosition, AnchoredObject};
    use std::sync::Arc;
    let mut d = doc_with_text("Body");
    let body = *d.stories.keys().next().unwrap();
    let (fid, _) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), d.default_layer(), "Embedded", ParaFormat::default()).unwrap();
    let item = d.item(fid).unwrap().clone();
    d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
    let story = d.story_mut(body).unwrap();
    story.insert_note(4, "Note", ParaFormat::default());
    Arc::make_mut(&mut story.notes[0]).text.insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
    d.check().unwrap();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    let text = extract_text(&bytes).join("");
    assert!(text.contains("Embedded"), "{text}");
}

#[test]
fn fills_open_contours_without_changing_strokes() {
    let mut d = Document::new(&NewDocument::default());
    add_box(&mut d, Rect::new(40.0, 50.0, 62.0, 67.0), designcraft_color::swatch::BLACK);
    let id = d.spreads[0].items[0].id;
    d.item_mut(id).unwrap().path.subpaths[0].closed = false;
    let (_, paths) = drawn(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap());
    assert!(paths.iter().any(|r| (r.width() - 22.0).abs() < 0.01 && (r.height() - 17.0).abs() < 0.01), "{paths:?}");
}

/// Anchor, at byte `at` of `host` (at most its end), a 300 pt wide text frame `h` high (above the
/// line) showing a new story with `text`; returns that story.
fn anchor_text_frame(d: &mut Document, host: designcraft_doc::StoryId, at: usize, text: &str, h: f64) -> designcraft_doc::StoryId {
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, h), d.default_layer(), text, ParaFormat::default()).unwrap();
    let it = d.item(fid).unwrap().clone();
    d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
    let above = designcraft_doc::AnchorPosition::AboveLine { align: Default::default(), space_before: 0.0, space_after: 0.0 };
    d.story_mut(host).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(it, above));
    sid
}

/// The structure tree as text: each element as `Tag(…)` around its children, marked content as
/// the text it shows on the first page.
fn structure(bytes: &[u8]) -> String {
    use hayro_interpret::font::Glyph;
    use hayro_interpret::hayro_syntax::Pdf;
    use hayro_interpret::hayro_syntax::object::{Dict, Name, Object};
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };
    #[derive(Default)]
    struct Marked {
        open: Vec<Option<i32>>,
        text: std::collections::HashMap<i32, String>,
    }
    impl Device<'_> for Marked {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &Paint<'_>, _: &PathDrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, g: &Glyph<'_>, _: kurbo::Affine, _: kurbo::Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
            let Some(id) = self.open.iter().rev().find_map(|m| *m) else { return };
            let t = self.text.entry(id).or_default();
            match g.as_unicode() {
                Some(hayro_cmap::BfString::Char(c)) => t.push(c),
                Some(hayro_cmap::BfString::String(s)) => t.push_str(&s),
                None => t.push('\u{FFFD}'),
            }
        }
        fn draw_image(&mut self, _: Image<'_, '_>, _: kurbo::Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
        fn begin_marked_content(&mut self, _: &[u8], mcid: Option<i32>) {
            self.open.push(mcid);
        }
        fn end_marked_content(&mut self) {
            self.open.pop();
        }
    }
    fn walk(o: Object<'_>, m: &Marked, out: &mut String) {
        match o {
            Object::Number(n) => out.push_str(m.text.get(&(n.as_i64() as i32)).map_or("", String::as_str)),
            Object::Array(a) => a.iter::<Object<'_>>().for_each(|k| walk(k, m, out)),
            Object::Dict(d) => match (d.get::<i32>(b"MCID"), d.get::<Name<'_>>(b"S")) {
                (Some(id), _) => out.push_str(m.text.get(&id).map_or("", String::as_str)),
                (None, Some(s)) => {
                    out.push_str(s.as_str());
                    out.push('(');
                    if let Some(k) = d.get::<Object<'_>>(b"K") {
                        walk(k, m, out);
                    }
                    out.push(')');
                }
                _ => {}
            },
            _ => {}
        }
    }
    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(kurbo::Affine::IDENTITY, kurbo::Rect::new(0.0, 0.0, 1.0, 1.0), &cache, pdf.xref(), InterpreterSettings::default());
    let mut m = Marked::default();
    interpret_page(&pdf.pages()[0], &mut ctx, &mut m);
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).expect("catalog");
    let root = catalog.get::<Dict<'_>>(b"StructTreeRoot").expect("structure tree");
    let mut out = String::new();
    walk(root.get::<Object<'_>>(b"K").expect("elements"), &m, &mut out);
    out
}

#[test]
fn anchored_text_frames_are_tagged_as_stories_of_their_own() {
    let mut d = doc_with_text("Host words");
    let host = d.spreads[0].items[0].text_frame().unwrap().story;
    let inner = anchor_text_frame(&mut d, host, usize::MAX, "Inner words", 120.0);
    anchor_text_frame(&mut d, inner, usize::MAX, "Deeper words", 40.0);
    d.check().unwrap();
    let text = extract_text(&export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap());
    assert!(text[0].contains("Host") && text[0].contains("Inner") && text[0].contains("Deeper"), "{text:?}");
    // A paragraph element per story: the anchored text isn't marked content of its host's paragraph.
    let s = uncompressed(&d, PdfOptions { tagged: true, ..Default::default() });
    assert_eq!(s.matches("/Type/StructElem/S/P/").count(), 3, "{s}");
}

/// A screen reader reads an anchored text frame's story where it is anchored, not after all of
/// its host's text.
#[test]
fn anchored_text_frames_are_read_at_their_anchors() {
    let mut d = doc_with_text("Before after\nNext paragraph");
    let host = d.spreads[0].items[0].text_frame().unwrap().story;
    let inner = anchor_text_frame(&mut d, host, "Before ".len(), "Inner words", 120.0);
    anchor_text_frame(&mut d, inner, "Inner ".len(), "Deeper words", 40.0);
    d.check().unwrap();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    // Inside the paragraph that holds the anchor, between the text before and after it.
    let tree = structure(&bytes).split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(tree, "Document(P(Before P(Inner P(Deeper words)words)after)P(Next paragraph))");
}

/// A page with text frames, one per `(top, text)`, drawn in that order; returns each frame and its story.
fn text_frames(frames: &[(f64, &str)]) -> (Document, Vec<(ItemId, designcraft_doc::StoryId)>) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let ids = frames
        .iter()
        .map(|&(top, text)| d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, top, 576.0, top + 60.0), lid, text, ParaFormat::default()).unwrap())
        .collect();
    (d, ids)
}

fn struct_element(tag: &str, parent: u64, content: designcraft_doc::XmlContent, children: Vec<u64>) -> designcraft_doc::XmlElement {
    designcraft_doc::XmlElement { tag: tag.into(), parent, content, children, ..Default::default() }
}

fn tagged_structure(d: &Document) -> String {
    let bytes = export_pdf(d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    structure(&bytes)
}

/// The tagged PDF reads stories in the stored structure order, not the page order, and an Article
/// element wraps what it holds.
#[test]
fn tagged_pdf_follows_the_stored_structure_order() {
    use designcraft_doc::XmlContent;
    let (mut d, ids) = text_frames(&[(36.0, "Upper words"), (300.0, "Lower words")]);
    for &(fid, _) in &ids {
        d.item_mut(fid).unwrap().xml_tag = "Body".into();
    }
    let (upper, lower) = (ids[0].1, ids[1].1);
    d.xml.elements.insert(1, struct_element("Article", 0, XmlContent::None, vec![2, 3]));
    d.xml.elements.insert(2, struct_element("Body", 1, XmlContent::Story { story: lower }, Vec::new()));
    d.xml.elements.insert(3, struct_element("Body", 1, XmlContent::Story { story: upper }, Vec::new()));
    d.xml.root_children = vec![1];
    let tree = tagged_structure(&d);
    let art = tree.find("Art(").expect("an Art element");
    let (lower_at, upper_at) = (tree.find("Lower").expect("lower story"), tree.find("Upper").expect("upper story"));
    assert!(art < lower_at && lower_at < upper_at, "{tree}");
}

/// An Artifact-tagged graphic is decoration, not a figure; a Story-tagged frame is a section; a
/// Figure-tagged group is a figure; a shape with a user tag is not.
#[test]
fn artifact_and_story_tags_in_tagged_pdf() {
    let (mut d, ids) = text_frames(&[(36.0, "Story words")]);
    place(&mut d, blank_png(8), (8, 8));
    assert!(tagged_structure(&d).contains("Figure("), "an untagged graphic is a figure");
    let graphic = d.spreads[0].items.iter().find(|i| matches!(i.content, designcraft_doc::Content::Graphic(_))).unwrap().id;
    d.item_mut(graphic).unwrap().xml_tag = "Artifact".into();
    d.item_mut(ids[0].0).unwrap().xml_tag = "Story".into();
    let tree = tagged_structure(&d);
    assert!(!tree.contains("Figure("), "{tree}");
    let sect = tree.find("Sect(").expect("a Sect element");
    assert!(tree.find("Story").is_some_and(|at| at > sect), "{tree}");
    // A group of plain shapes tagged Figure (as Add Untagged Items tags groups) is a figure.
    use designcraft_doc::{Content, Shape};
    let lid = d.default_layer();
    let shape = |d: &mut Document, r: Rect| Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
    let (a, b) = (shape(&mut d, Rect::new(100.0, 400.0, 200.0, 460.0)), shape(&mut d, Rect::new(300.0, 400.0, 400.0, 460.0)));
    let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
    group.content = Content::Group { items: vec![std::sync::Arc::new(a), std::sync::Arc::new(b)] };
    group.xml_tag = "Figure".into();
    d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    let tree = tagged_structure(&d);
    assert!(tree.contains("Figure("), "a tagged group is a figure: {tree}");
    // A plain shape with a user tag stays decoration.
    let figures = tree.matches("Figure(").count();
    let mut note = shape(&mut d, Rect::new(100.0, 500.0, 200.0, 560.0));
    note.xml_tag = "Note".into();
    d.insert_item(SpreadRef::Doc(0), note, None).unwrap();
    let tree = tagged_structure(&d);
    assert_eq!(tree.matches("Figure(").count(), figures, "a user-tagged shape adds no figure: {tree}");
}

/// A paragraph style mapped to the preset `H2` gives an `H2`; an untagged story is still in the
/// tree, after the structured content, though it is drawn first.
#[test]
fn preset_heading_map_and_untagged_stories_in_tagged_pdf() {
    let (mut d, ids) = text_frames(&[(300.0, "Loose words"), (36.0, "Heading words")]);
    let (heading_frame, heading_story) = ids[1];
    d.item_mut(heading_frame).unwrap().xml_tag = "Body".into();
    d.styles_mut().paragraph.push(designcraft_doc::ParagraphStyle {
        name: "Title".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    });
    d.story_mut(heading_story).unwrap().paras[0].style = "Title".into();
    d.xml.style_map.push(("Title".into(), "H2".into()));
    let tree = tagged_structure(&d);
    let h2 = tree.find("H2(").expect("an H2 element");
    let (heading_at, loose_at) = (tree.find("Heading").expect("heading story"), tree.find("Loose").expect("untagged story"));
    assert!(h2 < heading_at && heading_at < loose_at, "{tree}");
}

/// A plain group only gathers objects: a screen reader still reads the text of a frame in it.
#[test]
fn untagged_groups_keep_their_text_in_the_structure_tree() {
    use designcraft_doc::{Content, Shape};
    let mut d = doc_with_text("Grouped words");
    let frame = d.spreads[0].items[0].id;
    let frame = d.take_item(frame).unwrap();
    let lid = d.default_layer();
    let shape = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(36.0, 320.0, 200.0, 400.0)));
    let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
    group.content = Content::Group { items: vec![frame, std::sync::Arc::new(shape)] };
    d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    d.check().unwrap();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    let tree = structure(&bytes);
    assert!(tree.contains("P(") && tree.contains("Grouped"), "{tree}");
}

/// `/ListNumbering` values of every `/L` structure element in reading order.
fn list_numberings(bytes: &[u8]) -> Vec<String> {
    use hayro_interpret::hayro_syntax::Pdf;
    use hayro_interpret::hayro_syntax::object::{Dict, Name, Object};

    fn attr_numbering(d: &Dict<'_>) -> Option<String> {
        let extract = |attr: &Dict<'_>| attr.get::<Name<'_>>(b"ListNumbering").map(|n| n.as_str().to_string());
        match d.get::<Object<'_>>(b"A")? {
            Object::Dict(attr) => extract(&attr),
            Object::Array(arr) => arr.iter::<Dict<'_>>().find_map(|attr| extract(&attr)),
            _ => None,
        }
    }

    fn walk(o: Object<'_>, out: &mut Vec<String>) {
        match o {
            Object::Array(a) => a.iter::<Object<'_>>().for_each(|k| walk(k, out)),
            Object::Dict(d) => {
                if d.get::<Name<'_>>(b"S").is_some_and(|s| s.as_str() == "L") {
                    out.push(attr_numbering(&d).unwrap_or_default());
                }
                if let Some(k) = d.get::<Object<'_>>(b"K") {
                    walk(k, out);
                }
            }
            _ => {}
        }
    }

    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).expect("catalog");
    let root = catalog.get::<Dict<'_>>(b"StructTreeRoot").expect("structure tree");
    let mut out = Vec::new();
    walk(root.get::<Object<'_>>(b"K").expect("elements"), &mut out);
    out
}

#[test]
fn a_numbered_paragraph_mapped_to_a_heading_is_a_heading_not_list_content() {
    let mut d = doc_with_text("Alpha\nBeta");
    d.styles_mut().paragraph.push(designcraft_doc::ParagraphStyle {
        name: "Title".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    });
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.format_paras(0..st.len(), |f| f.para.list_type = Some(designcraft_doc::ListType::Numbers));
    st.paras[0].style = "Title".into();
    d.xml.style_map.push(("Title".into(), "H2".into()));
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    let tree = structure(&bytes);
    let (h2, list) = (tree.find("H2(").expect("an H2 element"), tree.find("L(").expect("the rest stays a list"));
    assert!(h2 < list && tree[h2..list].contains("Alpha") && tree[list..].contains("Beta") && !tree[list..].contains("Alpha"), "{tree}");
}

#[test]
fn tagged_bulleted_and_two_level_numbered_lists() {
    use designcraft_doc::{ListType, NumberStyle, ParaAttrs};

    // Bulleted list with default tab separator, then non-tab space separator (label & body stay split).
    for (sep, want) in [
        (None, "Document(L(LI(Lbl(•)LBody(Alpha))LI(Lbl(•)LBody(Beta))))"),
        (Some(" "), "Document(L(LI(Lbl(• )LBody(Alpha))LI(Lbl(• )LBody(Beta))))"),
    ] {
        let mut d = doc_with_text("Alpha\nBeta");
        let sid = *d.stories.keys().next().unwrap();
        let st = d.story_mut(sid).unwrap();
        st.format_paras(0..st.len(), |f| {
            f.para.list_type = Some(ListType::Bullets);
            f.para.list_separator = sep.map(str::to_string);
        });
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
        assert_eq!(structure(&bytes), want, "sep={sep:?}");
        assert_eq!(list_numberings(&bytes), ["Disc"], "sep={sep:?}");
    }

    for (bullet, want_num) in [("◦", "Circle"), ("▪", "Square"), ("–", "None")] {
        let mut d = doc_with_text("One");
        let sid = *d.stories.keys().next().unwrap();
        let st = d.story_mut(sid).unwrap();
        st.format_paras(0..st.len(), |f| {
            f.para.list_type = Some(ListType::Bullets);
            f.para.bullet_char = Some(bullet.into());
        });
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
        assert_eq!(list_numberings(&bytes), [want_num], "bullet={bullet}");
    }

    // Two-level numbered list: nested level sits as an L inside the parent item's LBody.
    let mut d = doc_with_text("First\nSub one\nSub two\nSecond");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    for (p, (level, style)) in
        st.paras.iter_mut().zip([(1, NumberStyle::Arabic), (2, NumberStyle::LowerLetters), (2, NumberStyle::LowerLetters), (1, NumberStyle::Arabic)])
    {
        p.para = ParaAttrs {
            list_type: Some(ListType::Numbers),
            list_level: Some(level),
            number_style: Some(style),
            number_expression: Some("^#.^t".into()),
            ..Default::default()
        };
    }
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(
        structure(&bytes),
        "Document(L(LI(Lbl(1.)LBody(FirstL(LI(Lbl(a.)LBody(Sub one))LI(Lbl(b.)LBody(Sub two)))))LI(Lbl(2.)LBody(Second))))"
    );
    assert_eq!(list_numberings(&bytes), ["Decimal", "LowerAlpha"]);

    for (style, want_num) in
        [(NumberStyle::UpperRoman, "UpperRoman"), (NumberStyle::LowerRoman, "LowerRoman"), (NumberStyle::UpperLetters, "UpperAlpha")]
    {
        let mut d = doc_with_text("One");
        let sid = *d.stories.keys().next().unwrap();
        let st = d.story_mut(sid).unwrap();
        st.format_paras(0..st.len(), |f| {
            f.para.list_type = Some(ListType::Numbers);
            f.para.number_style = Some(style);
        });
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
        assert_eq!(list_numberings(&bytes), [want_num], "style={style:?}");
    }
}

#[test]
fn tagged_export_tag_li_and_numbered_headings() {
    use designcraft_doc::{ExportTag, ListType, ParagraphStyle};

    // Export Tag `li` on plain paragraphs produces L/LI/LBody with /ListNumbering /None and no empty Lbl.
    let mut d = doc_with_text("One\nTwo");
    d.styles_mut().paragraph.push(ParagraphStyle {
        name: "ListItem".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    });
    d.styles_mut().export_tags.insert("p:ListItem".into(), ExportTag { tag: "li".into(), ..Default::default() });
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    for p in &mut st.paras {
        p.style = "ListItem".into();
    }
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&bytes), "Document(L(LI(LBody(One))LI(LBody(Two))))");
    assert_eq!(list_numberings(&bytes), ["None"]);

    // Numbered heading keeps its heading tag and keeps its number inside H1.
    let mut d = doc_with_text("Chapter");
    d.styles_mut().paragraph.push(ParagraphStyle {
        name: "NumHeading".into(),
        based_on: None,
        next_style: None,
        para: designcraft_doc::ParaAttrs { list_type: Some(ListType::Numbers), ..Default::default() },
        chars: Default::default(),
        shortcut: String::new(),
    });
    d.styles_mut().export_tags.insert("p:NumHeading".into(), ExportTag { tag: "h1".into(), ..Default::default() });
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().paras[0].style = "NumHeading".into();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&bytes), "Document(H1(1.Chapter))");
    assert!(list_numberings(&bytes).is_empty());
}

#[test]
fn tagged_list_boundaries_nesting_and_embedded_content() {
    use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, ListType, ParaAttrs};

    // Bullet list followed by numbered list produces two separate L elements.
    let mut d = doc_with_text("Bullet\nNumber");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.paras[0].para.list_type = Some(ListType::Bullets);
    st.paras[1].para.list_type = Some(ListType::Numbers);
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&bytes), "Document(L(LI(Lbl(•)LBody(Bullet)))L(LI(Lbl(1.)LBody(Number))))");
    assert_eq!(list_numberings(&bytes), ["Disc", "Decimal"]);

    // Named lists A then B, and a restarted list (`start_at = 1`), open distinct L elements.
    let mut d = doc_with_text("A1\nB1\nR1\nR2");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.paras[0].para = ParaAttrs { list_type: Some(ListType::Numbers), list_name: Some("A".into()), ..Default::default() };
    st.paras[1].para = ParaAttrs { list_type: Some(ListType::Numbers), list_name: Some("B".into()), ..Default::default() };
    st.paras[2].para = ParaAttrs { list_type: Some(ListType::Numbers), list_name: Some("B".into()), start_at: Some(Some(1)), ..Default::default() };
    st.paras[3].para = ParaAttrs { list_type: Some(ListType::Numbers), list_name: Some("B".into()), ..Default::default() };
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&bytes), "Document(L(LI(Lbl(1.)LBody(A1)))L(LI(Lbl(1.)LBody(B1)))L(LI(Lbl(1.)LBody(R1))LI(Lbl(2.)LBody(R2))))");

    // Non-1 explicit restart (`start_at = 10`) splits into a new L, while ordinary continuation (`start_at = None`) stays in the same L.
    let mut d = doc_with_text("First\nSecond\nTenth\nEleventh");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.format_paras(0..st.len(), |f| f.para.list_type = Some(ListType::Numbers));
    st.paras[2].para.start_at = Some(Some(10));
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(
        structure(&bytes),
        "Document(L(LI(Lbl(1.)LBody(First))LI(Lbl(2.)LBody(Second)))L(LI(Lbl(10.)LBody(Tenth))LI(Lbl(11.)LBody(Eleventh))))"
    );
    assert_eq!(list_numberings(&bytes), ["Decimal", "Decimal"]);

    // A blank non-list paragraph splits a list into two Ls (the numbering carries on: 1., 2.), whereas a blank list paragraph keeps one L.
    let mut d = doc_with_text("One\n\nTwo");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.paras[0].para.list_type = Some(ListType::Numbers);
    st.paras[2].para.list_type = Some(ListType::Numbers);
    let split = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&split), "Document(L(LI(Lbl(1.)LBody(One)))L(LI(Lbl(2.)LBody(Two))))");
    d.story_mut(sid).unwrap().paras[1].para.list_type = Some(ListType::Numbers);
    let kept = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&kept), "Document(L(LI(Lbl(1.)LBody(One))LI(Lbl(2.)LBody(Two))))");

    // An intervening visible table splits a list (whether its anchor paragraph has list_type None or inherits one),
    // while a deleted table paragraph does not.
    let mut d = doc_with_text("One\nTwo");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.format_paras(0..st.len(), |f| f.para.list_type = Some(ListType::Bullets));
    let t = designcraft_doc::Table::new(1, 1, 1, 0, 0, 200.0);
    let anchor = st.insert_table("One".len(), t);
    let inherited = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&inherited), "Document(L(LI(Lbl(•)LBody(One)))L(LI(Lbl(•)LBody(Two))))");
    assert_eq!(list_numberings(&inherited), ["Disc", "Disc"]);
    d.story_mut(sid).unwrap().paras[1].para.list_type = Some(ListType::None);
    let non_list = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&non_list), "Document(L(LI(Lbl(•)LBody(One)))L(LI(Lbl(•)LBody(Two))))");
    assert_eq!(list_numberings(&non_list), ["Disc", "Disc"]);
    d.story_mut(sid).unwrap().format_chars(anchor..anchor + designcraft_doc::TABLE_ANCHOR.len_utf8() + 1, |f| {
        f.over.change = Some(designcraft_doc::ChangeMark::Deleted);
    });
    let deleted = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&deleted), "Document(L(LI(Lbl(•)LBody(One))LI(Lbl(•)LBody(Two))))");
    assert_eq!(list_numberings(&deleted), ["Disc"]);

    // An intervening non-list column-break paragraph splits a numbered list into two L elements; the numbering carries on.
    let mut d = doc_with_text(&format!("One\n{}\nTwo", designcraft_doc::story::COLUMN_BREAK));
    let fid = d.spreads[0].items[0].id;
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.paras[0].para.list_type = Some(ListType::Numbers);
    st.paras[2].para.list_type = Some(ListType::Numbers);
    let col_break = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&col_break), "Document(L(LI(Lbl(1.)LBody(One)))L(LI(Lbl(2.)LBody(Two))))");
    assert_eq!(list_numberings(&col_break), ["Decimal", "Decimal"]);

    // A tracked-deleted blank paragraph keeps numbering continuous (1., 2.) and stays in one L.
    let mut d = doc_with_text("One\n\nTwo");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.paras[0].para.list_type = Some(ListType::Numbers);
    st.paras[2].para.list_type = Some(ListType::Numbers);
    st.format_chars(4..5, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
    let deleted_blank = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&deleted_blank), "Document(L(LI(Lbl(1.)LBody(One))LI(Lbl(2.)LBody(Two))))");
    assert_eq!(list_numberings(&deleted_blank), ["Decimal"]);

    // A non-list paragraph whose text is tracked-deleted without deleting its return splits the list into two Ls; the numbering carries on.
    let mut d = doc_with_text("One\nGone\nTwo");
    let sid = *d.stories.keys().next().unwrap();
    let st = d.story_mut(sid).unwrap();
    st.paras[0].para.list_type = Some(ListType::Numbers);
    st.paras[2].para.list_type = Some(ListType::Numbers);
    st.format_chars(4..8, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
    let deleted_text = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&deleted_text), "Document(L(LI(Lbl(1.)LBody(One)))L(LI(Lbl(2.)LBody(Two))))");
    assert_eq!(list_numberings(&deleted_text), ["Decimal", "Decimal"]);

    // Level jump 1 -> 3 -> 2 -> 1 keeps every nested L inside the previous LI's LBody.
    let mut d = doc_with_text("Top\nDeep\nMid\nBack");
    let sid = *d.stories.keys().next().unwrap();
    for (p, lvl) in d.story_mut(sid).unwrap().paras.iter_mut().zip([1, 3, 2, 1]) {
        p.para = ParaAttrs { list_type: Some(ListType::Numbers), list_level: Some(lvl), ..Default::default() };
    }
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&bytes), "Document(L(LI(Lbl(1.)LBody(TopL(LI(Lbl(1.)LBody(Deep)))L(LI(Lbl(1.)LBody(Mid)))))LI(Lbl(2.)LBody(Back))))");

    // Starting at level 2 then dropping to level 1 closes the level 2 list at the document root.
    let mut d = doc_with_text("Sub\nMain");
    let sid = *d.stories.keys().next().unwrap();
    for (p, lvl) in d.story_mut(sid).unwrap().paras.iter_mut().zip([2, 1]) {
        p.para = ParaAttrs { list_type: Some(ListType::Bullets), list_level: Some(lvl), ..Default::default() };
    }
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    assert_eq!(structure(&bytes), "Document(L(LI(Lbl(•)LBody(Sub)))L(LI(Lbl(•)LBody(Main))))");

    // Anchored text frame at byte 0 and link annotation go inside LBody, leaving only the bullet in Lbl.
    let mut d = doc_with_text("Before visit after");
    let host = *d.stories.keys().next().unwrap();
    d.story_mut(host).unwrap().format_paras(0.."Before visit after".len(), |f| {
        f.para.list_type = Some(ListType::Bullets);
        f.para.list_separator = Some(" ".into());
    });
    anchor_text_frame(&mut d, host, 0, "Anchored", 40.0);
    // `anchor_text_frame` shifted text by the anchor mark.
    let visit_at = d.story(host).unwrap().text.find("visit").unwrap();
    d.hyperlinks.push(Hyperlink {
        id: 1,
        name: "visit".into(),
        source: HyperlinkSource::Text { story: host, start: visit_at, end: visit_at + "visit".len() },
        dest: HyperlinkDest::Url("https://example.com".into()),
        visible: false,
    });
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    // `OBJECT_MARK` at byte 0 emits a carrier space glyph before the anchored frame.
    assert_eq!(structure(&bytes), "Document(L(LI(Lbl(• )LBody( P(Anchored)Before visit afterLink()))))");
}

#[test]
fn column_rules_are_drawn() {
    let rules = |on: bool| {
        let mut d = doc_with_text("Column text");
        let fid = d.stories.values().next().unwrap().frames[0];
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.columns = 3;
        o.gutter = 12.0;
        o.inset = [0.0; 4];
        o.column_rule = on;
        o.column_rule_weight = 2.0;
        // The rules run from the top line's ascent to the bottom line's descent, not the 264 pt
        // of the columns.
        let sid = *d.stories.keys().next().unwrap();
        let cs = designcraft_compose::compose_story(&d, sid, &designcraft_compose::ComposeOptions::default());
        let line = &cs.frames[0].lines[0];
        let depth = line.ascent + line.descent;
        assert!(cs.frames[0].lines.len() == 1 && depth < 264.0 - 1.0, "{depth}");
        let (_, paths) = drawn(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap());
        paths.into_iter().filter(|r| (r.width() - 2.0).abs() < 0.01 && (r.height() - depth).abs() < 0.01).map(|r| r.center().x).collect::<Vec<_>>()
    };
    // 540 pt wide in three columns with 12 pt gutters: columns of 172 pt from x 36.
    let xs = rules(true);
    assert_eq!(xs.len(), 2, "{xs:?}");
    assert!((xs[0] - 214.0).abs() < 0.01 && (xs[1] - 398.0).abs() < 0.01, "{xs:?}");
    assert!(rules(false).is_empty());
}

#[test]
fn small_caps_and_small_cap_figures_extract_as_typed() {
    // Source Sans 3 substitutes letters and figures under `smcp` / `c2sc` (`one` → `one.s`),
    // in typed text, in a page number and in a list label alike (each with its own figures, so
    // one's mapping can't stand in for another's).
    use designcraft_doc::{Capitalization, ListType, story::PAGE_NUMBER};
    for caps in [Capitalization::SmallCaps, Capitalization::OpenTypeAllSmallCaps] {
        let text = format!("Abc 234 x{PAGE_NUMBER}\nItem");
        let mut d = doc_with_text(&text);
        let sid = *d.stories.keys().next().unwrap();
        let st = d.story_mut(sid).unwrap();
        st.format_paras(0..text.len(), |f| {
            f.chars.font_family = Some("Source Sans 3".into());
            f.chars.capitalization = Some(caps);
        });
        st.format_paras(text.len() - 1..text.len(), |f| {
            f.para.list_type = Some(ListType::Numbers);
            f.para.start_at = Some(Some(5));
        });
        let got = extract_text(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap()).concat();
        assert!(!got.contains('\u{FFFD}'), "{caps:?}: {got:?}");
        assert_eq!(got.split_whitespace().collect::<Vec<_>>(), ["Abc", "234", "x15.Item"], "{caps:?}: {got:?}");
    }
    // All small caps draws `A` and `a` with one glyph, which one ToUnicode entry can't cover: the
    // second spelling goes out as ActualText (which this extractor doesn't read).
    let mut d = doc_with_text("Aa");
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().format_chars(0..2, |f| {
        f.over.font_family = Some("Source Sans 3".into());
        f.over.capitalization = Some(Capitalization::OpenTypeAllSmallCaps);
    });
    assert!(uncompressed(&d, PdfOptions::default()).contains("/ActualText"));
}

#[test]
fn ordinary_lowercase_keeps_its_source_when_case_forms_share_a_glyph() {
    const FAMILY: &str = "DC Test PDF Shared Case Glyph";
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_mapping(FAMILY, &[('a', 'A'), ('A', 'A')]).unwrap());
    let mut d = doc_with_text("a");
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.font_family = Some(FAMILY.into()));
    for tagged in [false, true] {
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged, ..Default::default() }).unwrap();
        assert_eq!(extract_text(&bytes)[0], "a", "ordinary text is not All Caps, tagged={tagged}");
    }
}

#[test]
fn all_caps_extracts_complete_display_text_when_glyphs_are_reused() {
    // The second paragraph reuses the first paragraph's uppercase glyphs for lowercase source
    // letters. Per-letter ActualText inside the structure span made poppler truncate it to `FE`.
    let first = "THE SPRING ISSUE · NO. 01";
    let second = "Feature · Design";
    let mut d = doc_with_text(first);
    let lid = d.default_layer();
    let (_, second_story) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 120.0, 576.0, 180.0), lid, second, ParaFormat::default()).unwrap();
    let first_story = *d.stories.keys().next().unwrap();
    for (sid, len) in [(first_story, first.len()), (second_story, second.len())] {
        d.story_mut(sid).unwrap().format_paras(0..len, |f| {
            f.chars.font_family = Some("Source Sans 3".into());
            f.chars.font_style = Some("Semibold".into());
            f.chars.size = Some(9.0);
            f.chars.capitalization = Some(designcraft_doc::Capitalization::AllCaps);
            f.chars.tracking = Some(160.0);
        });
    }
    for tagged in [false, true] {
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, tagged, ..Default::default() }).unwrap();
        let text = extract_text(&bytes)[0].clone();
        assert!(text.contains("THE SPRING ISSUE · NO. 01"), "tagged={tagged}: {text}");
        assert!(text.contains("FEATURE · DESIGN"), "tagged={tagged}: {text}");
        let raw = String::from_utf8_lossy(&bytes);
        assert!(!raw.contains("/ActualText"), "display capitalization needs no alternate spelling, tagged={tagged}");
    }
}

#[test]
fn all_caps_sharp_s_extracts_as_the_drawn_s_without_actual_text() {
    // Compose draws `ß` as a single `S`; the PDF text must match, or the `S` glyph gets nested ActualText.
    let text = "Straße";
    let mut d = doc_with_text(text);
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().format_paras(0..text.len(), |f| {
        f.chars.font_family = Some("Source Sans 3".into());
        f.chars.capitalization = Some(designcraft_doc::Capitalization::AllCaps);
    });
    for tagged in [false, true] {
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, tagged, ..Default::default() }).unwrap();
        assert_eq!(extract_text(&bytes)[0].trim(), "STRASE", "tagged={tagged}");
        let raw = String::from_utf8_lossy(&bytes);
        assert!(!raw.contains("/ActualText"), "tagged={tagged}");
    }
}

#[test]
fn all_caps_and_ordinary_text_keep_complete_structure_with_a_shared_glyph() {
    const FAMILY: &str = "DC Test PDF Shared Case Tagged";
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_mapping(FAMILY, &[('a', 'A'), ('A', 'A')]).unwrap());
    for ordinary_first in [true, false] {
        let mut d = doc_with_text("a");
        let first_story = *d.stories.keys().next().unwrap();
        let (_, second_story) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 120.0, 576.0, 180.0), d.default_layer(), "a", ParaFormat::default()).unwrap();
        for (sid, all_caps) in [(first_story, !ordinary_first), (second_story, ordinary_first)] {
            d.story_mut(sid).unwrap().format_chars(0..1, |f| {
                f.over.font_family = Some(FAMILY.into());
                f.over.capitalization = all_caps.then_some(designcraft_doc::Capitalization::AllCaps);
            });
        }
        let first = designcraft_compose::compose_story(&d, first_story, &Default::default());
        let second = designcraft_compose::compose_story(&d, second_story, &Default::default());
        assert_eq!(first.frames[0].lines[0].glyphs[0].gid, second.frames[0].lines[0].glyphs[0].gid);
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, tagged: true, ..Default::default() }).unwrap();
        let expected = if ordinary_first { "aA" } else { "Aa" };
        assert_eq!(extract_text(&bytes)[0].split_whitespace().collect::<String>(), expected, "ordinary_first={ordinary_first}");
        let raw = String::from_utf8_lossy(&bytes);
        assert!(!raw.contains("/ActualText"), "each spelling has its own ToUnicode map, ordinary_first={ordinary_first}: {raw}");
    }
}

#[test]
fn all_caps_uses_display_text_when_opentype_substitutes_an_alternate_glyph() {
    // `c2sc` maps the capital to a small-cap alternate, not the cmap-default capital glyph.
    // The ordinary capital establishes that alternate's Unicode mapping before All Caps reuses it.
    let mut d = doc_with_text("A");
    let first_story = *d.stories.keys().next().unwrap();
    let (_, second_story) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 120.0, 576.0, 180.0), d.default_layer(), "a", ParaFormat::default()).unwrap();
    d.story_mut(first_story).unwrap().format_chars(0..1, |f| {
        f.over.font_family = Some("Source Sans 3".into());
        f.over.otf_features = Some(vec!["c2sc".into()]);
    });
    d.story_mut(second_story).unwrap().format_chars(0..1, |f| {
        f.over.font_family = Some("Source Sans 3".into());
        f.over.otf_features = Some(vec!["c2sc".into()]);
        f.over.capitalization = Some(designcraft_doc::Capitalization::AllCaps);
    });
    let first = designcraft_compose::compose_story(&d, first_story, &Default::default());
    let second = designcraft_compose::compose_story(&d, second_story, &Default::default());
    let first_gid = first.frames[0].lines[0].glyphs[0].gid;
    let second_gid = second.frames[0].lines[0].glyphs[0].gid;
    assert_eq!(first_gid, second_gid, "the fixture must share the small-cap alternate");

    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, tagged: true, ..Default::default() }).unwrap();
    assert_eq!(extract_text(&bytes)[0].split_whitespace().collect::<String>(), "AA");
    let raw = String::from_utf8_lossy(&bytes);
    assert!(!raw.contains("/ActualText"), "All Caps and the ordinary capital share one displayed spelling: {raw}");
}

/// Links and buttons from an imported document still go through the export allowlist.
#[test]
fn link_annotation_export_refuses_non_web_schemes() {
    use designcraft_doc::{Button, ButtonAction, ButtonEvent, Hyperlink, HyperlinkDest, HyperlinkSource, Shape};
    use designcraft_geom::shapes::rectangle;

    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let safe = ItemId(d.alloc());
    let mut safe_item = Item::new(safe, lid, Shape::Rectangle, rectangle(Rect::new(72.0, 72.0, 200.0, 120.0)));
    safe_item.button = Some(Button::single(ButtonEvent::ReleaseOrTap, ButtonAction::GoToUrl { url: "https://example.com/button".into() }));
    d.insert_item(SpreadRef::Doc(0), safe_item, None).unwrap();
    let unsafe_id = ItemId(d.alloc());
    let mut unsafe_item = Item::new(unsafe_id, lid, Shape::Rectangle, rectangle(Rect::new(72.0, 200.0, 200.0, 248.0)));
    unsafe_item.button = Some(Button::single(ButtonEvent::ReleaseOrTap, ButtonAction::GoToUrl { url: "file:///etc/passwd".into() }));
    d.insert_item(SpreadRef::Doc(0), unsafe_item, None).unwrap();
    d.hyperlinks.push(Hyperlink {
        id: 1,
        name: "bad".into(),
        source: HyperlinkSource::Item { id: safe },
        dest: HyperlinkDest::Url("javascript:alert(1)".into()),
        visible: false,
    });
    d.hyperlinks.push(Hyperlink {
        id: 2,
        name: "good".into(),
        source: HyperlinkSource::Item { id: safe },
        dest: HyperlinkDest::Url("https://example.com/link".into()),
        visible: false,
    });
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("https://example.com/button") && s.contains("https://example.com/link"), "safe links export: {s}");
    assert!(!s.contains("file:///etc/passwd"), "a file URL is not exported: {s}");
    assert!(!s.contains("javascript:"), "a javascript URL is not exported: {s}");
}

/// A non-breaking hyphen the font lacks is drawn as its hyphen-minus, but the PDF's text keeps the
/// original character, in body text and in a list label (a bullet) alike.
#[test]
fn a_substituted_non_breaking_hyphen_keeps_its_text() {
    use designcraft_doc::ListType;
    const FAMILY: &str = "DC Test PDF No NB Hyphen";
    let font = designcraft_fonts::testing::font_mapping(FAMILY, &[('1', '1'), ('K', 'K'), ('-', '-'), (' ', ' ')]).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let text = "1\u{2011}K";
    let mut d = doc_with_text(text);
    let sid = *d.stories.keys().next().unwrap();
    d.story_mut(sid).unwrap().format_paras(0..text.len(), |f| {
        f.chars.font_family = Some(FAMILY.into());
        f.para.list_type = Some(ListType::Bullets);
        f.para.bullet_char = Some("\u{2011}".into());
    });
    let got = extract_text(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap()).concat();
    assert_eq!(got.split_whitespace().collect::<String>(), "\u{2011}1\u{2011}K", "{got:?}");
}

/// Each page's annotations: the URI of the link (empty for none) and the rectangle (empty for
/// none), so an annotation with neither still counts.
fn page_links(bytes: Vec<u8>) -> Vec<Vec<(String, Vec<f32>)>> {
    use craft_pdf::syntax::object::{Array, Dict};
    let pdf = craft_pdf::syntax::Pdf::new(bytes).expect("parse");
    pdf.pages()
        .iter()
        .map(|page| {
            let Some(annots) = page.raw().get::<Array>(b"Annots") else { return Vec::new() };
            annots
                .iter::<Dict>()
                .map(|a| {
                    let uri = a.get::<Dict>(b"A").and_then(|a| a.get::<craft_pdf::syntax::object::String>(b"URI"));
                    let uri = uri.map(|u| String::from_utf8_lossy(u.as_bytes()).into_owned()).unwrap_or_default();
                    (uri, a.get::<Array>(b"Rect").map(|r| r.iter::<f32>().collect()).unwrap_or_default())
                })
                .collect()
        })
        .collect()
}

/// A multi-state object draws only its active state, so only a link in that state goes into
/// the PDF: a link in another state would be a clickable area over nothing (#2913 review).
#[test]
fn only_the_active_state_of_a_multi_state_object_links() {
    use designcraft_doc::{Content, Hyperlink, HyperlinkDest, HyperlinkSource, Shape};
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..NewDocument::default() });
    let lid = d.default_layer();
    let state = |d: &mut Document, r: Rect| Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
    let (a, b) = (state(&mut d, Rect::new(100.0, 100.0, 200.0, 160.0)), state(&mut d, Rect::new(300.0, 100.0, 400.0, 160.0)));
    let (aid, bid) = (a.id, b.id);
    let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
    group.content = Content::Group { items: vec![std::sync::Arc::new(a), std::sync::Arc::new(b)] };
    group.states = vec!["A".into(), "B".into()];
    let gid = group.id;
    d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    for (id, name, item) in [(1, "a", aid), (2, "b", bid)] {
        d.hyperlinks.push(Hyperlink {
            id,
            name: name.into(),
            source: HyperlinkSource::Item { id: item },
            dest: HyperlinkDest::Url(format!("https://example.com/{name}")),
            visible: false,
        });
    }
    let links = |d: &Document| page_links(export_pdf(d, &Cache::new(), &PdfOptions::default()).unwrap()).concat();
    // Each state links over itself: y 100 to 160 from the top of a 792 pt page.
    let a = ("https://example.com/a".to_owned(), vec![100.0, 632.0, 200.0, 692.0]);
    let b = ("https://example.com/b".to_owned(), vec![300.0, 632.0, 400.0, 692.0]);
    assert_eq!(links(&d), [a], "state A shows");
    d.item_mut(gid).unwrap().active_state = 1;
    assert_eq!(links(&d), [b], "state B shows");
}

/// A hyperlink on a parent page's item or text links on every page that shows it, where it is
/// drawn there; a page that hides its parent items has no link, nor has a hidden or nonprinting
/// parent item, which the PDF does not draw (#2910).
#[test]
fn links_on_a_parent_page_link_on_its_pages() {
    use designcraft_doc::story::PAGE_NUMBER;
    use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, Shape};
    let mut d = Document::new(&NewDocument { pages: 12, facing_pages: false, ..NewDocument::default() });
    let lid = d.default_layer();
    let rect = |r: Rect| designcraft_geom::shapes::rectangle(r);
    let box_id = ItemId(d.alloc());
    d.insert_item(SpreadRef::Parent(0), Item::new(box_id, lid, Shape::Rectangle, rect(Rect::new(100.0, 100.0, 200.0, 160.0))), None).unwrap();
    let hidden_id = ItemId(d.alloc());
    let mut hidden = Item::new(hidden_id, lid, Shape::Rectangle, rect(Rect::new(300.0, 100.0, 400.0, 160.0)));
    hidden.hidden = true;
    d.insert_item(SpreadRef::Parent(0), hidden, None).unwrap();
    let unprinted_id = ItemId(d.alloc());
    let mut unprinted = Item::new(unprinted_id, lid, Shape::Rectangle, rect(Rect::new(300.0, 200.0, 400.0, 260.0)));
    unprinted.nonprinting = true;
    d.insert_item(SpreadRef::Parent(0), unprinted, None).unwrap();
    let folio = format!("{PAGE_NUMBER} Folio");
    let (_, sid) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(36.0, 700.0, 300.0, 740.0), lid, &folio, ParaFormat::default()).unwrap();
    let word = folio.len() - 5;
    for (id, name, source) in [
        (1, "box", HyperlinkSource::Item { id: box_id }),
        (2, "folio", HyperlinkSource::Text { story: sid, start: word, end: folio.len() }),
        (3, "hidden", HyperlinkSource::Item { id: hidden_id }),
        (4, "nonprinting", HyperlinkSource::Item { id: unprinted_id }),
    ] {
        d.hyperlinks.push(Hyperlink {
            id,
            name: name.into(),
            source,
            dest: HyperlinkDest::Url(format!("https://example.com/{name}")),
            visible: false,
        });
    }
    std::sync::Arc::make_mut(&mut d.spreads[1]).pages[0].show_parent_items = false;
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    let pages = page_links(bytes);
    assert_eq!(pages.len(), 12);
    assert!(pages[1].is_empty(), "page 2 hides its parent items: {:?}", pages[1]);
    let mut starts = Vec::new();
    for (i, links) in pages.iter().enumerate().filter(|(i, _)| *i != 1) {
        let uris: Vec<&str> = links.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(
            uris,
            ["https://example.com/box", "https://example.com/folio"],
            "page {}: one of each, none for the hidden or nonprinting box",
            i + 1
        );
        // On a spread of its own, the box links where it is drawn: x 100 to 200, y 100 to 160 from
        // the top of a 792 pt page.
        assert_eq!(links[0].1, [100.0, 632.0, 200.0, 692.0], "page {}", i + 1);
        // The word is on the line at the frame's top (y 700 down), after the page's number.
        let r = &links[1].1;
        assert!(r[0] > 36.0 && r[3] <= 92.5 && r[3] > 52.0, "page {}: {r:?}", i + 1);
        starts.push((i + 1, r[0]));
    }
    // Each page's own number: one digit up to page 9, two from page 10, so the word starts
    // further right on pages 10 to 12.
    let near = starts.iter().map(|s| s.1).fold(f32::MAX, f32::min);
    let far: Vec<usize> = starts.iter().filter(|s| s.1 > near + 3.0).map(|s| s.0).collect();
    assert_eq!(far, [10, 11, 12], "{starts:?}");
}

/// A clipping path on a placed image becomes a clip in the page content, inside the frame's.
#[test]
fn clipping_path_clips_the_image() {
    let png = |d: &mut Document| {
        let mut b = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png)
            .unwrap();
        place(d, b, (4, 4));
    };
    let clips = |s: &str| s.lines().filter(|l| matches!(l.trim(), "W" | "W*")).count();
    let mut d = doc_with_text("x");
    png(&mut d);
    let plain = uncompressed(&d, PdfOptions::default());
    let id = d.spreads[0].items.iter().find(|i| i.graphic().is_some()).unwrap().id;
    let triangle = designcraft_geom::PathData::single(designcraft_geom::path::SubPath::polyline(
        &[designcraft_geom::Point::new(0.0, 4.0), designcraft_geom::Point::new(2.0, 0.0), designcraft_geom::Point::new(4.0, 4.0)],
        true,
    ));
    let mut clip = designcraft_doc::ClippingPath::new(designcraft_doc::ClippingKind::DetectEdges, triangle);
    let set = |d: &mut Document, c: &designcraft_doc::ClippingPath| {
        if let Some(designcraft_doc::Content::Graphic(g)) = d.item_mut(id).map(|it| &mut it.content) {
            g.clip = Some(std::sync::Arc::new(c.clone()));
        }
    };
    set(&mut d, &clip);
    let clipped = uncompressed(&d, PdfOptions::default());
    assert_eq!(clips(&clipped), clips(&plain) + 1, "{clipped}");
    // The triangle's apex: graphic (2, 0) → page (172, 72) → PDF y = page height − 72.
    let apex_y = d.spreads[0].pages[0].height - 72.0;
    assert!(clipped.contains(&format!("172 {apex_y} l")), "{clipped}");
    clip.invert = true;
    set(&mut d, &clip);
    assert!(uncompressed(&d, PdfOptions::default()).lines().any(|l| l.trim() == "W*"), "an inverted clip is even-odd");
}

/// A page whose parent B is based on A carries A's items, then B's.
#[test]
fn based_on_parent_items_export_base_first() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..NewDocument::default() });
    d.swatches.push(Swatch::color("Base Cyan", Color::cmyk(1.0, 0.0, 0.0, 0.0)));
    d.swatches.push(Swatch::color("Parent Magenta", Color::cmyk(0.0, 1.0, 0.0, 0.0)));
    let a = d.parents[0].id;
    let b = d.add_parent("B", "Opening", 1, 12.0, designcraft_doc::Margins::uniform(36.0));
    std::sync::Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(a);
    d.apply_parent(&[0], Some(b)).unwrap();
    let lid = d.default_layer();
    for (pi, swatch, r) in [(0, "Base Cyan", Rect::new(36.0, 36.0, 136.0, 136.0)), (1, "Parent Magenta", Rect::new(200.0, 36.0, 300.0, 136.0))] {
        let mut it = Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        it.fill = Fill::swatch(swatch);
        d.insert_item(SpreadRef::Parent(pi), it, None).unwrap();
    }
    let s = uncompressed(&d, PdfOptions::default());
    let (cyan, magenta) = (s.find("1 0 0 0 k"), s.find("0 1 0 0 k"));
    assert!(cyan.is_some() && magenta.is_some(), "both parents' items are on the page");
    assert!(cyan < magenta, "the base parent's item is drawn first");
}

/// Parent B based on A, used by a page: an A item that B's page overrides, and every A item once
/// B's page hides its parent's items, stays out of the PDF; B's own item is exported.
#[test]
fn base_items_a_parent_page_overrides_or_hides_do_not_export() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..NewDocument::default() });
    d.swatches.push(Swatch::color("Base Cyan", Color::cmyk(1.0, 0.0, 0.0, 0.0)));
    d.swatches.push(Swatch::color("Parent Magenta", Color::cmyk(0.0, 1.0, 0.0, 0.0)));
    let a = d.parents[0].id;
    let b = d.add_parent("B", "Opening", 1, 12.0, designcraft_doc::Margins::uniform(36.0));
    std::sync::Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(a);
    d.apply_parent(&[0], Some(b)).unwrap();
    let lid = d.default_layer();
    let mut ids = Vec::new();
    for (pi, swatch, r) in [(0, "Base Cyan", Rect::new(36.0, 36.0, 136.0, 136.0)), (1, "Parent Magenta", Rect::new(200.0, 36.0, 300.0, 136.0))] {
        let mut it = Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        it.fill = Fill::swatch(swatch);
        ids.push(it.id);
        d.insert_item(SpreadRef::Parent(pi), it, None).unwrap();
    }
    // A valid one-page PDF with B's magenta item and without A's cyan one.
    let check = |d: &Document, why: &str| {
        let bytes = export_pdf(d, &Cache::new(), &PdfOptions { compress: false, ..PdfOptions::default() }).expect("export");
        let pdf = craft_pdf::syntax::Pdf::new(bytes.clone()).expect("a valid PDF");
        assert_eq!(pdf.pages().len(), 1, "{why}");
        let s = String::from_utf8_lossy(&bytes);
        assert!(!s.contains("1 0 0 0 k") && s.contains("0 1 0 0 k"), "{why}");
    };
    std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].overridden.push(ids[0]);
    check(&d, "B overrides A's item");
    std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].overridden.clear();
    std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].show_parent_items = false;
    check(&d, "B hides A's items");
}

/// Form fields and buttons that don't print stay out of the PDF: inside a hidden group, on a
/// hidden or non-printing layer, or non-printing themselves (#726).
#[test]
fn only_printed_fields_and_buttons_export() {
    use designcraft_doc::{Button, ButtonAction, ButtonEvent, Content, FieldKind, FormField, LayerId, Shape};
    use designcraft_geom::shapes::rectangle;
    fn control(d: &mut Document, layer: LayerId, y: f64, name: &str, button: bool) -> Item {
        let r = Rect::new(if button { 300.0 } else { 72.0 }, y, if button { 400.0 } else { 250.0 }, y + 24.0);
        let mut it = Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, rectangle(r));
        if button {
            let url = format!("https://example.com/{name}");
            it.button = Some(Button::single(ButtonEvent::ReleaseOrTap, ButtonAction::GoToUrl { url }));
        } else {
            it.form_field = Some(FormField {
                kind: FieldKind::TextField,
                name: name.into(),
                value: String::new(),
                options: Vec::new(),
                multiline: false,
                required: false,
                font_size: 0.0,
            });
        }
        it
    }
    let export = |unprinted: bool| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        for b in [false, true] {
            let it = control(&mut d, lid, 72.0, "shown", b);
            d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        }
        if unprinted {
            let mut layers = Vec::new();
            for (visible, printable) in [(false, true), (true, false)] {
                let mut l = d.layers[0].clone();
                l.id = LayerId(d.alloc());
                l.visible = visible;
                l.printable = printable;
                d.layers.push(l.clone());
                layers.push(l.id);
            }
            for (i, layer) in layers.into_iter().enumerate() {
                for b in [false, true] {
                    let it = control(&mut d, layer, 120.0 + 48.0 * i as f64, &format!("unprinted-layer-{i}"), b);
                    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
                }
            }
            for b in [false, true] {
                let mut it = control(&mut d, lid, 240.0, "unprinted-item", b);
                it.nonprinting = true;
                d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
            }
            let children: Vec<_> = [false, true].map(|b| std::sync::Arc::new(control(&mut d, lid, 288.0, "unprinted-group", b))).into();
            let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Group, rectangle(Rect::new(72.0, 288.0, 400.0, 312.0)));
            group.content = Content::Group { items: children };
            group.hidden = true;
            d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        }
        uncompressed(&d, PdfOptions::default())
    };
    let (shown, all) = (export(false), export(true));
    assert_eq!(all.matches("/Subtype/Widget").count(), 1, "one field");
    assert!(all.contains("(shown)") && !all.contains("unprinted"), "only the shown field and button");
    assert_eq!(all.matches("/Link").count(), shown.matches("/Link").count(), "only the shown button");
}

#[test]
fn form_field_border_follows_the_item_stroke() {
    use designcraft_doc::{FieldKind, FormField, Shape, Stroke};
    use designcraft_geom::shapes::rectangle;
    let export = |stroke: Stroke| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, rectangle(Rect::new(72.0, 72.0, 250.0, 96.0)));
        it.stroke = stroke;
        it.form_field = Some(FormField {
            kind: FieldKind::TextField,
            name: "name".into(),
            value: String::new(),
            options: Vec::new(),
            multiline: false,
            required: false,
            font_size: 0.0,
        });
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        uncompressed(&d, PdfOptions::default())
    };
    let none = export(Stroke { weight: 0.0, swatch: designcraft_color::swatch::NONE.into(), ..Stroke::default() });
    assert!(none.contains("/Subtype/Widget"));
    assert!(none.contains("/BS<</W 0>>"), "no border width");
    assert!(!none.contains("/BC"), "no border colour");
    let stroked = export(Stroke { weight: 1.0, ..Stroke::default() });
    assert!(stroked.contains("/BS<</W 1"), "border width");
    assert!(stroked.contains("/BC"), "border colour");
}

#[test]
fn extreme_page_selection_is_a_page_error_without_overflow() {
    let doc = doc_with_text("Bounded page selection");
    let opts = PdfOptions { pages: Some(vec![usize::MAX]), ..Default::default() };
    assert_eq!(export_pdf(&doc, &Cache::new(), &opts), Err(PdfError::BadPage(usize::MAX)));
}

#[test]
fn empty_and_populated_export_metadata_preserve_key_presence() {
    let mut d = Document::new(&NewDocument::default());
    d.title.clear();
    let s = uncompressed(&d, PdfOptions::default());
    for key in ["/Title", "/Author", "<dc:title>", "<dc:creator>"] {
        assert!(!s.contains(key), "unexpected empty metadata {key}");
    }
    d.title = "Synthetic title".into();
    let s = uncompressed(&d, PdfOptions { author: Some("Test author".into()), created: Some(1_700_000_000), ..Default::default() });
    for key in ["/Title", "/Author", "/CreationDate", "<dc:title>", "<dc:creator>"] {
        assert!(s.contains(key), "missing populated metadata {key}");
    }
    assert!(s.contains("Synthetic title") && s.contains("Test author"));
}

#[test]
fn viewer_title_follows_the_effective_nonblank_metadata_title() {
    use craft_pdf::syntax::{
        Pdf,
        object::{Dict, Stream},
    };

    for (document, file_info, override_title, expected) in [
        ("Document title", "", None, Some("Document title")),
        ("File name", "File Info title", None, Some("File Info title")),
        ("File name", "File Info title", Some("Export title"), Some("Export title")),
        ("", "", Some("Export title"), Some("Export title")),
        ("", "", None, None),
        (" \t\n", "\u{2003}", None, None),
        ("File name", "File Info title", Some(""), None),
        ("File name", "File Info title", Some(" \t\u{2003}"), None),
    ] {
        for tagged in [false, true] {
            let mut d = doc_with_text("A tagged paragraph");
            d.title = document.into();
            d.file_info.document_title = file_info.into();
            let opts = PdfOptions { tagged, title: override_title.map(str::to_owned), created: Some(1_700_000_000), ..Default::default() };
            let bytes = export_pdf(&d, &Cache::new(), &opts).unwrap();
            let pdf = Pdf::new(bytes.clone()).unwrap();
            let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).unwrap();
            let display = catalog.get::<Dict<'_>>(b"ViewerPreferences").and_then(|p| p.get::<bool>(b"DisplayDocTitle"));
            assert_eq!(display == Some(true), expected.is_some(), "{document:?}, {file_info:?}, {override_title:?}, tagged={tagged}");
            if let Some(title) = expected {
                assert_eq!(crate::pdfx::info_text(&bytes, &pdf, b"Title").as_deref(), Some(title));
                let xmp = catalog.get::<Stream<'_>>(b"Metadata").unwrap().decoded().unwrap().into_owned();
                let xmp = String::from_utf8(xmp).unwrap();
                assert!(xmp.contains("<dc:title>") && xmp.contains(title));
            }
            assert_eq!(catalog.contains_key(b"StructTreeRoot"), tagged);
            if tagged {
                assert_eq!(catalog.get::<Dict<'_>>(b"MarkInfo").unwrap().get::<bool>(b"Marked"), Some(true));
            }
            assert_eq!(pdf.pages().len(), 2);
        }
    }
}

#[test]
fn displaying_the_title_preserves_existing_viewer_and_catalog_entries() {
    use craft_pdf::syntax::{
        Pdf,
        object::{Dict, Name},
    };

    let mut d = doc_with_text("Keep the structure tree");
    d.title.clear();
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged: true, ..Default::default() }).unwrap();
    let parsed = Pdf::new(bytes.clone()).unwrap();
    let root = parsed.xref().root_id();
    let catalog = parsed.xref().get::<Dict<'_>>(root).unwrap();
    let catalog = crate::optional_content::edited(
        &catalog,
        &[(b"ViewerPreferences", b"<</HideToolbar true/Direction/R2L/DisplayDocTitle false>>"), (b"PageMode", b"/FullScreen")],
    )
    .unwrap();
    let bytes = crate::optional_content::append(&bytes, &[(root, catalog)], root).unwrap();
    let bytes = crate::transitions::display_document_title(&bytes).unwrap();
    let pdf = Pdf::new(bytes.clone()).unwrap();
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).unwrap();
    let preferences = catalog.get::<Dict<'_>>(b"ViewerPreferences").unwrap();
    assert_eq!(preferences.get::<bool>(b"DisplayDocTitle"), Some(true));
    assert_eq!(preferences.get::<bool>(b"HideToolbar"), Some(true));
    assert_eq!(preferences.get::<Name<'_>>(b"Direction").unwrap().as_ref(), b"R2L");
    assert_eq!(catalog.get::<Name<'_>>(b"PageMode").unwrap().as_ref(), b"FullScreen");
    assert!(catalog.get::<Dict<'_>>(b"StructTreeRoot").is_some());
    assert!(catalog.get::<Dict<'_>>(b"Pages").is_some());
    assert_eq!(pdf.pages().len(), 2);
    assert_eq!(crate::transitions::display_document_title(&bytes).unwrap(), bytes, "already enabled: no update needed");
}

#[test]
fn titled_standard_exports_keep_metadata_and_output_intents() {
    use craft_pdf::syntax::{
        Pdf,
        object::{Array, Dict, Stream},
    };

    let mut d = Document::new(&NewDocument::default());
    d.file_info.document_title = "Standard export title".into();
    for standard in [Standard::PdfX4, Standard::PdfX1a, Standard::PdfA2b] {
        let opts = PdfOptions { standard, created: Some(1_700_000_000), ..Default::default() };
        let bytes = export_pdf(&d, &Cache::new(), &opts).unwrap();
        let pdf = Pdf::new(bytes.clone()).unwrap();
        let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).unwrap();
        assert_eq!(catalog.get::<Dict<'_>>(b"ViewerPreferences").unwrap().get::<bool>(b"DisplayDocTitle"), Some(true), "{standard:?}");
        assert_eq!(crate::pdfx::info_text(&bytes, &pdf, b"Title").as_deref(), Some("Standard export title"), "{standard:?}");
        assert!(catalog.get::<Stream<'_>>(b"Metadata").is_some());
        assert_eq!(pdf.pages().len(), 1);
        if standard.is_pdfx() {
            assert!(catalog.get::<Array<'_>>(b"OutputIntents").is_some());
            let issues = if standard == Standard::PdfX4 { check_pdfx4(&bytes) } else { check_pdfx1a(&bytes) };
            assert!(issues.is_empty(), "{standard:?}: {issues:?}");
        }
    }
}

/// File › File Info goes into the PDF's document information and XMP; the export options' title
/// and author replace File Info's, and PDF/X-4 and Print Booklet keep them.
#[test]
fn file_info_is_written_into_the_pdf_metadata() {
    let mut d = doc_with_text("Body");
    d.title = "flyer-v3".into();
    d.file_info.document_title = "Spring Catalog".into();
    d.file_info.author = "Ana Ruiz".into();
    d.file_info.description = "Shoes for the spring season".into();
    d.file_info.keywords = vec!["spring".into(), "shoes".into()];
    let s = uncompressed(&d, PdfOptions::default());
    for want in ["/Title(Spring Catalog)", "/Author(Ana Ruiz)", "/Subject(Shoes for the spring season)", "/Keywords(spring, shoes)"] {
        assert!(s.contains(want), "missing {want}");
    }
    for want in ["<dc:title>", "<dc:creator>", "<dc:description>", "spring, shoes</pdf:Keywords>"] {
        assert!(s.contains(want), "XMP missing {want}");
    }
    assert!(!s.contains("flyer-v3"), "the document's name is not the title");
    let s = uncompressed(&d, PdfOptions { title: Some("Proof".into()), author: Some("Studio".into()), ..Default::default() });
    assert!(s.contains("/Title(Proof)") && s.contains("/Author(Studio)") && !s.contains("Ana Ruiz"), "the options win");
    let s = uncompressed(&d, PdfOptions { standard: Standard::PdfX4, ..Default::default() });
    assert!(s.contains("GTS_PDFXVersion"), "PDF/X-4");
    let booklet = export_booklet(&d, &Cache::new(), &BookletOptions::default()).unwrap();
    let b = String::from_utf8_lossy(&booklet.bytes);
    for (name, s) in [("PDF/X-4", s.as_str()), ("Print Booklet", &*b)] {
        for want in ["/Title(Spring Catalog)", "/Author(Ana Ruiz)", "/Subject(Shoes for the spring season)", "/Keywords(spring, shoes)"] {
            assert!(s.contains(want), "{name} missing {want}");
        }
        assert!(s.contains("<dc:description>") && s.contains("spring, shoes</pdf:Keywords>"), "{name} XMP");
    }
}

/// A swatch applied to a placed greyscale image colours it (#1094): the image's darkness is the
/// coverage of the swatch, so a spot swatch prints on its own plate. A colour image, or a swatch
/// that no longer exists, exports as the image itself.
#[test]
fn a_swatch_colours_a_greyscale_image() {
    let encode = |px: &[u8], ct: image::ExtendedColorType| {
        let mut b = Vec::new();
        image::ImageEncoder::write_image(image::codecs::png::PngEncoder::new(&mut b), px, 3, 1, ct).unwrap();
        b
    };
    let grey = encode(&[0, 64, 255], image::ExtendedColorType::L8);
    let rgb = encode(&[0, 0, 0, 200, 40, 40, 255, 255, 255], image::ExtendedColorType::Rgb8);
    let export = |file: &[u8], swatch: Option<&str>| {
        let mut d = doc_with_text("x");
        d.swatches.push(Swatch {
            name: "PANTONE Test".into(),
            value: SwatchValue::Color { color: Color::cmyk(0.0, 0.5, 1.0, 0.0), color_type: ColorType::Spot },
            locked: false,
            named: true,
            hidden: false,
        });
        place(&mut d, file.to_vec(), (3, 1));
        if let Some(sw) = swatch {
            let id = d.spreads[0].items.last().unwrap().id;
            if let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content {
                g.fill = Fill::swatch(sw);
            }
        }
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..Default::default() }).unwrap();
        (String::from_utf8_lossy(&bytes).into_owned(), image_xobjects(&bytes))
    };
    let (plain, plain_images) = export(&grey, None);
    assert!(!plain.contains("PANTONE#20Test"), "the spot is used by nothing else");
    let (s, images) = export(&grey, Some("PANTONE Test"));
    assert!(s.contains("/Separation") && s.contains("/PANTONE#20Test"), "the image prints on the spot plate");
    // The swatch is painted through the image's coverage: black is full ink, white none.
    assert!(images.contains(&("DeviceGray".to_string(), vec![255, 191, 0])), "{images:?}");

    let (gone, gone_images) = export(&grey, Some("Gone"));
    assert_eq!(gone_images, plain_images, "a deleted swatch: the image as it is");
    assert!(!gone.contains("/SMask"), "nothing painted through it");
    let (s, _) = export(&rgb, Some("PANTONE Test"));
    assert!(!s.contains("PANTONE#20Test"), "a colour image keeps its colours");
}

/// A 1-bit (bitmap mode) TIFF with no colour applied (`Fill::none()`) exports with transparent
/// white pixels and black ink, not as an opaque white image or JPEG (#3379).
#[test]
fn uncoloured_one_bit_tiff_exports_with_transparent_white() {
    // 1-bit WhiteIsZero TIFF, 8×1: first 4 pixels white (0), last 4 pixels black (1).
    let entries: [(u16, u16, u32); 8] = [(256, 3, 8), (257, 3, 1), (258, 3, 1), (259, 3, 1), (262, 3, 0), (273, 4, 8), (278, 3, 1), (279, 4, 1)];
    let mut tiff = b"II*\0".to_vec();
    tiff.extend(10u32.to_le_bytes());
    tiff.extend([0b0000_1111u8, 0]);
    tiff.extend(u16::try_from(entries.len()).unwrap().to_le_bytes());
    for (tag, kind, value) in entries {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        if kind == 3 {
            tiff.extend(u16::try_from(value).unwrap().to_le_bytes());
            tiff.extend([0, 0]);
        } else {
            tiff.extend(value.to_le_bytes());
        }
    }
    tiff.extend(0u32.to_le_bytes());

    let mut d = doc_with_text("underneath");
    place(&mut d, tiff, (8, 1));
    let expected_mask = vec![0, 0, 0, 0, 255, 255, 255, 255];

    for (standard, compress_images) in [(Standard::None, false), (Standard::None, true), (Standard::PdfX4, false), (Standard::PdfA2b, false)] {
        let opts = PdfOptions { standard, compress_images, compress: false, created: Some(1_700_000_000), ..Default::default() };
        let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap_or_else(|e| panic!("{standard:?} compress={compress_images}: {e}"));
        if standard != Standard::PdfA2b {
            assert!(r.warnings.is_empty(), "{standard:?} compress={compress_images}: {:?}", r.warnings);
        }
        let s = String::from_utf8_lossy(&r.bytes);
        assert!(s.contains("/SMask"), "{standard:?} compress={compress_images}: white pixels must be masked transparent");
        assert!(!s.contains("/DCTDecode"), "{standard:?} compress={compress_images}: 1-bit bitmap must not become opaque JPEG");
        let xobjects = image_xobjects(&r.bytes);
        assert_eq!(xobjects.len(), 1, "{standard:?} compress={compress_images}: {xobjects:?}");
        if standard != Standard::PdfA2b {
            assert_eq!(xobjects[0].0, "DeviceGray", "{standard:?} compress={compress_images}");
        }
        assert_eq!(xobjects[0].1, expected_mask, "{standard:?} compress={compress_images}: coverage mask has 0 for white and 255 for black");
    }
    // PDF/X-1a flattens the 1-bit bitmap's transparency cleanly with no transparency left.
    let x1a = export_pdf_with_report(
        &d,
        &Cache::new(),
        &PdfOptions { standard: Standard::PdfX1a, compress: false, created: Some(1_700_000_000), ..Default::default() },
    )
    .expect("PDF/X-1a export succeeds");
    assert!(!String::from_utf8_lossy(&x1a.bytes).contains("/SMask"), "PDF/X-1a flattens soft masks");
}

/// An inline object is painted under its frame's text, as InDesign draws it: a picture whose
/// frame reaches down into the next line (a negative Y offset) doesn't hide that line.
#[test]
fn inline_objects_are_painted_under_the_text() {
    use designcraft_doc::{AnchorPosition, AnchoredObject};
    let mut d = doc_with_text("A\nWWWW");
    let sid = *d.stories.keys().next().unwrap();
    let mut item = Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 200.0, 30.0)),
    );
    item.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    d.story_mut(sid).unwrap().insert_object(1, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: -20.0 }));
    let order = paint_order(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap());
    let first_text = order.iter().position(|(op, _)| op.ends_with("text")).unwrap();
    let the_box = order.iter().position(|(op, _)| op == "fill path").unwrap();
    assert!(the_box < first_text, "{order:?}");
}

/// An anchored object is painted as part of its host frame, as the screen renderer paints it:
/// inside the frame's transparency group (so a half-transparent frame shows its inline picture
/// half-transparent too), after the frame's fill and before its text and stroke.
#[test]
fn inline_objects_share_their_frames_transparency() {
    use designcraft_doc::{AnchorPosition, AnchoredObject};
    let mut d = doc_with_text("A\nWWWW");
    let sid = *d.stories.keys().next().unwrap();
    let fid = d.stories[&sid].frames[0];
    {
        let host = d.item_mut(fid).unwrap();
        host.opacity = 0.5;
        host.fill = Fill::swatch(designcraft_color::swatch::PAPER);
        host.stroke.weight = 3.0;
        host.stroke.swatch = designcraft_color::swatch::BLACK.into();
    }
    let mut item = Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 200.0, 30.0)),
    );
    item.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    d.story_mut(sid).unwrap().insert_object(1, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: -20.0 }));
    let ev = paint_events(&export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap(), true);
    let at = |op: &str| ev.iter().position(|(o, _)| o == op).unwrap_or_else(|| panic!("no {op}: {ev:?}"));
    let group = ev.iter().position(|(o, a)| o == "group" && (*a - 0.5).abs() < 1e-3).unwrap_or_else(|| panic!("no half-opacity group: {ev:?}"));
    let end = group + ev[group..].iter().position(|(o, _)| o == "end group").unwrap();
    // Fills in order: the frame's, then the anchored box's.
    let fills: Vec<usize> = ev.iter().enumerate().filter(|(_, (o, _))| o == "fill path").map(|(i, _)| i).collect();
    assert!(fills.len() >= 2, "{ev:?}");
    let the_box = fills[1];
    assert!(group < the_box && the_box < end, "the box is inside the frame's group: {ev:?}");
    assert!(the_box < at("fill text") && at("fill text") < at("stroke path") && at("stroke path") < end, "{ev:?}");
}

/// The export asks for each story's composition once per page it is shown on: a parent page's
/// page number still reads its own page everywhere, and a story threaded across pages shows each
/// frame's own lines.
#[test]
fn each_page_shows_its_own_composition() {
    use designcraft_doc::story::PAGE_NUMBER;
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let lid = d.default_layer();
    d.add_text_frame(SpreadRef::Parent(0), Rect::new(36.0, 700.0, 300.0, 740.0), lid, &format!("Folio{PAGE_NUMBER}"), ParaFormat::default()).unwrap();
    let (first, _) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 56.0), lid, "Alpha\nBravo\nCharlie", ParaFormat::default()).unwrap();
    let mut prev = first;
    for si in 1..3 {
        let id = ItemId(d.alloc());
        let it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(36.0, 36.0, 300.0, 56.0)));
        d.insert_item(SpreadRef::Doc(si), it, None).unwrap();
        d.thread(prev, id).unwrap();
        prev = id;
    }
    let cache = Cache::new();
    let opts = PdfOptions { created: Some(0), ..PdfOptions::default() };
    let bytes = export_pdf(&d, &cache, &opts).unwrap();
    // Parent items first, then the page's own.
    assert_eq!(extract_text(&bytes), ["Folio1Alpha", "Folio2Bravo", "Folio3Charlie"]);
    assert_eq!(export_pdf(&d, &cache, &opts).unwrap(), bytes, "a warm cache exports the same bytes");
}

/// A parent page that overrode an item of its base and deleted the override hides that item on
/// the pages that use it. The canvas hid it but PDF export, which looked only at the page's own
/// overrides, still drew it (#1469).
#[test]
fn an_item_a_parent_overrode_and_deleted_is_not_exported() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let a = d.parents[0].id;
    let margins = d.parents[0].pages[0].margins;
    let b = d.add_parent("B", "Parent", 1, 0.0, margins);
    let box_id = ItemId(d.alloc());
    let rect = Rect::new(100.0, 100.0, 200.0, 160.0);
    let mut it = Item::new(box_id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(rect));
    it.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    d.insert_item(SpreadRef::Parent(0), it, None).unwrap();
    std::sync::Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(a);
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].parent = Some(b);
    let has_box = |d: &Document| {
        let (_, paths) = drawn(&export_pdf(d, &Cache::new(), &PdfOptions::default()).unwrap());
        paths.iter().any(|r| (r.width() - rect.width()).abs() < 0.5 && (r.height() - rect.height()).abs() < 0.5)
    };
    assert!(has_box(&d), "the page exports parent A's box through parent B");
    std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].overridden.push(box_id);
    assert!(!has_box(&d), "removed on B, so the page using B exports no box");
}

/// Width, height and filter of each image XObject (soft masks aside).
fn image_dicts(bytes: &[u8]) -> Vec<(i32, i32, String)> {
    use craft_pdf::syntax::object::Name;
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).expect("parse");
    let mut out: Vec<(i32, i32, String)> = pdf
        .objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image") && s.dict().get::<Name>("SMask").is_none())
        .map(|s| {
            let d = s.dict();
            (
                d.get::<i32>("Width").unwrap_or(-1),
                d.get::<i32>("Height").unwrap_or(-1),
                d.get::<Name>("Filter").map_or("none".into(), |n| n.as_str().to_string()),
            )
        })
        .collect();
    out.sort();
    out
}

fn compressed(d: &Document, compression: CompressionSettings) -> Vec<(i32, i32, String)> {
    image_dicts(&export_pdf(d, &Cache::new(), &PdfOptions { compression, ..Default::default() }).unwrap())
}

fn colour(c: ImageCompression) -> CompressionSettings {
    CompressionSettings { color: c, ..Default::default() }
}

/// Bicubic downsampling to `to` ppi above `above`, then JPEG at `quality` or ZIP.
fn class(to: f64, above: f64, quality: Option<JpegQuality>) -> ImageCompression {
    ImageCompression { downsample: Downsample::Bicubic, ppi: to, above_ppi: above, ..quality.map_or_else(lossless, jpeg) }
}

/// Every pixel, ZIP.
fn lossless() -> ImageCompression {
    ImageCompression { compression: ImageCodec::Zip, ..Default::default() }
}

/// Every pixel, JPEG at `quality`.
fn jpeg(quality: JpegQuality) -> ImageCompression {
    ImageCompression { compression: ImageCodec::Jpeg, quality, ..Default::default() }
}

fn mono(to: f64, above: f64) -> MonoCompression {
    MonoCompression { downsample: Downsample::Bicubic, ppi: to, above_ppi: above, ..Default::default() }
}

fn grey_png(f: impl Fn(u32) -> u8) -> Vec<u8> {
    let img = image::GrayImage::from_fn(8, 8, |x, _| image::Luma([f(x)]));
    let mut b = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
    b
}

/// An 8×8 baseline JPEG of four channels, each one flat `values` (as stored), with Adobe's
/// APP14 marker when `adobe` is a transform (0 = CMYK stored inverted).
fn cmyk_jpeg(values: [u8; 4], adobe: Option<u8>) -> Vec<u8> {
    fn seg(j: &mut Vec<u8>, marker: u8, body: &[u8]) {
        j.extend([0xFF, marker]);
        j.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        j.extend(body);
    }
    const DC_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    let mut j = vec![0xFF, 0xD8];
    if let Some(t) = adobe {
        seg(&mut j, 0xEE, &[b"Adobe".as_slice(), &[0, 100, 0, 0, 0, 0, t]].concat());
    }
    seg(&mut j, 0xDB, &[[0u8].as_slice(), &[1u8; 64]].concat());
    seg(&mut j, 0xC0, &[8, 0, 8, 0, 8, 4, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0]);
    seg(&mut j, 0xC4, &[[0x00u8].as_slice(), &DC_BITS, &(0u8..12).collect::<Vec<_>>()].concat());
    let mut ac_bits = [0u8; 16];
    ac_bits[0] = 1; // one code, "0": end of block
    seg(&mut j, 0xC4, &[[0x10u8].as_slice(), &ac_bits, &[0x00]].concat());
    seg(&mut j, 0xDA, &[4, 1, 0, 2, 0, 3, 0, 4, 0, 0, 63, 0]);
    // Canonical DC codes for categories 0..11.
    let mut codes = Vec::new();
    let mut code = 0u32;
    for (len, &n) in (1..=16u32).zip(&DC_BITS) {
        for _ in 0..n {
            codes.push((code, len));
            code += 1;
        }
        code <<= 1;
    }
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |v: u32, n: u32| bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    for v in values {
        // DC of a flat block is 8 × the level-shifted sample (quantiser 1).
        let diff = (i32::from(v) - 128) * 8;
        let cat = 32 - diff.unsigned_abs().leading_zeros();
        let (c, len) = codes[cat as usize];
        put(c, len);
        let extra = if diff >= 0 { diff } else { diff - 1 } & ((1 << cat) - 1);
        put(extra as u32, cat);
        put(0, 1);
    }
    while !bits.len().is_multiple_of(8) {
        bits.push(true);
    }
    for byte in bits.chunks(8).map(|b| b.iter().fold(0u8, |acc, &x| acc << 1 | u8::from(x))) {
        j.push(byte);
        if byte == 0xFF {
            j.push(0);
        }
    }
    j.extend([0xFF, 0xD9]);
    j
}

/// Compression: an image above its class's threshold is bicubic-downsampled to the class's
/// resolution; a JPEG quality makes DCT streams; a JPEG that isn't downsampled is passed through.
#[test]
fn compression_downsamples_per_class_and_sets_jpeg_quality() {
    // `place` scales 50×: 8 px over 400 pt = 1.44 ppi.
    let mut d = doc_with_text("x");
    place(&mut d, raster(image::ImageFormat::Png, false), (8, 8));
    // Above 1.2 ppi → down to 0.72 ppi = 4×4, lossless.
    assert_eq!(compressed(&d, colour(class(0.72, 1.2, None))), [(4, 4, "FlateDecode".into())]);
    // Under the threshold every pixel stays.
    assert_eq!(compressed(&d, colour(class(0.72, 2.0, None))), [(8, 8, "FlateDecode".into())]);
    // Average and subsample shrink it as bicubic does; no downsampling keeps every pixel.
    for downsample in [Downsample::Average, Downsample::Subsample] {
        assert_eq!(compressed(&d, colour(ImageCompression { downsample, ..class(0.72, 1.2, None) })), [(4, 4, "FlateDecode".into())]);
    }
    assert_eq!(compressed(&d, colour(ImageCompression { downsample: Downsample::None, ..class(0.72, 1.2, None) })), [(8, 8, "FlateDecode".into())]);
    // A quality makes a JPEG, downsampled or not.
    assert_eq!(compressed(&d, colour(class(0.72, 1.2, Some(JpegQuality::Medium)))), [(4, 4, "DCTDecode".into())]);
    assert_eq!(compressed(&d, colour(jpeg(JpegQuality::Medium))), [(8, 8, "DCTDecode".into())]);
    assert_eq!(compressed(&d, CompressionSettings::default()), [(8, 8, "FlateDecode".into())]);

    // A placed JPEG is passed through unless downsampled.
    let mut j = doc_with_text("x");
    let bytes = raster(image::ImageFormat::Jpeg, false);
    place(&mut j, bytes.clone(), (8, 8));
    let pdf = export_pdf(&j, &Cache::new(), &PdfOptions { compression: colour(jpeg(JpegQuality::Minimum)), ..Default::default() }).unwrap();
    assert!(pdf.windows(bytes.len()).any(|w| w == bytes.as_slice()), "the JPEG's own bytes");
    assert_eq!(compressed(&j, colour(class(0.72, 1.2, Some(JpegQuality::Medium)))), [(4, 4, "DCTDecode".into())]);

    // A CMYK TIFF is downsampled too and stays CMYK: lossless without a quality, a CMYK JPEG
    // with one.
    let (tif, _) = cmyk_tiff();
    let mut c = doc_with_text("x");
    place(&mut c, tif, (4, 2));
    let pdf = export_pdf(&c, &Cache::new(), &PdfOptions { compression: colour(class(0.72, 1.2, None)), ..Default::default() }).unwrap();
    assert_eq!(image_dicts(&pdf), [(2, 1, "FlateDecode".into())]);
    assert_eq!(image_xobjects(&pdf)[0].0, "DeviceCMYK");
    let pdf = export_pdf(&c, &Cache::new(), &PdfOptions { compression: colour(class(0.72, 1.2, Some(JpegQuality::Medium))), ..Default::default() })
        .unwrap();
    assert_eq!(image_dicts(&pdf), [(2, 1, "DCTDecode".into())]);

    // A CMYK JPEG keeps its inks: passed through unless downsampled, and then a CMYK JPEG again.
    let cmyk = cmyk_jpeg([0, 255, 255, 255], Some(0));
    let mut k = doc_with_text("x");
    place(&mut k, cmyk.clone(), (8, 8));
    let pdf = export_pdf(&k, &Cache::new(), &PdfOptions { compression: colour(class(0.72, 2.0, Some(JpegQuality::Medium))), ..Default::default() })
        .unwrap();
    assert!(pdf.windows(cmyk.len()).any(|w| w == cmyk.as_slice()), "the CMYK JPEG's own bytes");
    let opts = PdfOptions { compression: colour(class(0.72, 1.2, Some(JpegQuality::Medium))), ..Default::default() };
    assert_eq!(image_dicts(&export_pdf(&k, &Cache::new(), &opts).unwrap()), [(4, 4, "DCTDecode".into())]);
    assert!(uncompressed(&k, opts).contains("/ColorSpace/DeviceCMYK"));
}

/// A CMYK JPEG without an APP14 marker stores its inks as they are, so it is not passed through
/// to be inverted: its samples go in unchanged, with Image Color Settings too (#4990).
#[test]
fn an_unmarked_cmyk_jpeg_keeps_its_inks() {
    let inks = [26, 242, 230, 0];
    let unmarked = cmyk_jpeg(inks, None);
    let mut d = doc_with_text("x");
    place(&mut d, unmarked, (8, 8));
    let id = d.spreads[0].items.iter().find(|i| i.graphic().is_some()).unwrap().id;
    for intent in [None, Some(designcraft_color::cms::Intent::Perceptual)] {
        if let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content {
            g.color = intent.map(|i| designcraft_doc::ImageColor { intent: Some(i), ..Default::default() });
        }
        for standard in [Standard::None, Standard::PdfX4] {
            let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { standard, ..Default::default() }).unwrap();
            assert_eq!(image_dicts(&bytes), [(8, 8, "FlateDecode".into())], "{standard:?}, {intent:?}");
            assert_eq!(image_xobjects(&bytes), [("DeviceCMYK".to_string(), inks.repeat(64))], "{standard:?}, {intent:?}");
        }
    }
    // With the marker, the file's own bytes are still passed through.
    let marked = cmyk_jpeg(inks, Some(0));
    let mut d = doc_with_text("x");
    place(&mut d, marked.clone(), (8, 8));
    let pdf = export_pdf(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(pdf.windows(marked.len()).any(|w| w == marked.as_slice()));
}

/// The grey class governs grey images; monochrome ones take the monochrome class and are never
/// JPEG.
#[test]
fn compression_grey_and_monochrome_classes() {
    let mut g = doc_with_text("x");
    place(&mut g, grey_png(|x| if x < 4 { 40 } else { 200 }), (8, 8));
    let images = CompressionSettings { gray: class(0.72, 1.2, Some(JpegQuality::Medium)), ..Default::default() };
    assert_eq!(compressed(&g, images), [(4, 4, "DCTDecode".into())]);
    // The colour class leaves it alone.
    assert_eq!(compressed(&g, colour(class(0.72, 1.2, Some(JpegQuality::Medium)))), [(8, 8, "FlateDecode".into())]);

    let mut m = doc_with_text("x");
    place(&mut m, grey_png(|x| if x < 4 { 0 } else { 255 }), (8, 8));
    let images = CompressionSettings { gray: class(0.72, 1.2, Some(JpegQuality::Medium)), mono: mono(0.36, 1.2), ..Default::default() };
    assert_eq!(compressed(&m, images), [(2, 2, "FlateDecode".into())]);
    // Monochrome follows its own class even when the grey one would downsample it.
    let images = CompressionSettings { gray: class(0.72, 1.2, Some(JpegQuality::Medium)), mono: MonoCompression::default(), ..Default::default() };
    assert_eq!(compressed(&m, images), [(8, 8, "FlateDecode".into())]);

    // A grey JPEG the grey class doesn't downsample is decoded only to tell whether it is
    // monochrome (the monochrome class would downsample it); it is not, so it goes in as it is,
    // never a second lossy generation.
    let img = image::GrayImage::from_fn(8, 8, |x, y| image::Luma([(x * 30 + y * 3) as u8]));
    let mut jpg = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
    let mut j = doc_with_text("x");
    place(&mut j, jpg.clone(), (8, 8));
    let compression = CompressionSettings { gray: jpeg(JpegQuality::Minimum), mono: mono(0.36, 1.2), ..Default::default() };
    let pdf = export_pdf(&j, &Cache::new(), &PdfOptions { compression, ..Default::default() }).unwrap();
    assert!(pdf.windows(jpg.len()).any(|w| w == jpg.as_slice()), "the grey JPEG's own bytes");
}

/// The effective resolution follows the placed width: a graphic squeezed vertically only is not
/// downsampled more than its width says (the geometric mean of the scales would).
#[test]
fn compression_effective_resolution_follows_the_placed_width() {
    let mut d = doc_with_text("x");
    // 50× wide (1.44 ppi), 5× high: the mean scale (~15.8×) would make it 4.6 ppi.
    let xf = designcraft_geom::Affine::translate((72.0, 72.0)) * designcraft_geom::Affine::scale_non_uniform(50.0, 5.0);
    place_at(&mut d, raster(image::ImageFormat::Png, false), (8, 8), xf);
    assert_eq!(compressed(&d, colour(class(0.72, 2.0, None))), [(8, 8, "FlateDecode".into())]);
    assert_eq!(compressed(&d, colour(class(0.72, 1.2, None))), [(4, 4, "FlateDecode".into())]);
}

/// A raster that is only a table cell's graphic is measured like any other placement, so
/// compression downsampling applies to it (#4331).
#[test]
fn compression_downsamples_table_cell_graphics() {
    use designcraft_doc::Graphic;
    use designcraft_geom::Affine;
    // `visible`: the scale of the same asset in a nested cell whose text cell draws it.
    let build = |visible: Option<f64>| -> Document {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        let asset = designcraft_doc::AssetId(d.alloc());
        let data = raster(image::ImageFormat::Png, false);
        let mime = designcraft_images::mime(&data).into();
        d.assets.insert(
            asset,
            std::sync::Arc::new(designcraft_doc::Asset {
                id: asset,
                name: "cell.png".into(),
                mime,
                data: data.into(),
                pixels: Some((8, 8)),
                ..Default::default()
            }),
        );
        let graphic = |scale: f64| Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset,
            size: (8.0, 8.0),
            xf: Affine::scale(scale),
            clip: None,
            auto_fit: designcraft_doc::Fitting::FitProportionally,
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        };
        let mut t = designcraft_doc::Table::new(1, 2, 1, 0, 0, 200.0);
        for row in &mut t.rows {
            row.height = 100.0;
            row.mode = designcraft_doc::RowHeightMode::Exactly;
        }
        // A graphic cell does not draw its text, so a wider graphic in a nested table must not
        // count as a placement.
        let mut nested = designcraft_doc::Table::new(2, 1, 1, 0, 0, 1600.0);
        nested.rows[0].height = 40.0;
        nested.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
        nested.cell_mut(0, 0).unwrap().graphic = Some(graphic(200.0));
        {
            let cell = t.cell_mut(0, 0).unwrap();
            cell.graphic = Some(graphic(50.0));
            cell.text.insert_table(0, nested);
        }
        if let Some(scale) = visible {
            // The second row's cell has no graphic, so its text draws a nested table: the graphic
            // in that table is a visible nested placement of the same asset.
            let mut shown = designcraft_doc::Table::new(3, 1, 1, 0, 0, 1000.0);
            shown.rows[0].height = 20.0;
            shown.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
            shown.cell_mut(0, 0).unwrap().graphic = Some(graphic(scale));
            t.cell_mut(1, 0).unwrap().text.insert_table(0, shown);
        }
        d.story_mut(sid).unwrap().insert_table(0, t);
        d
    };
    // 8 px over 400 pt at 0.72 ppi: downsampled to 4×4 (without a placed width it stays 8×8,
    // and the hidden 200× nested graphic, 1600 pt, would keep it at 8×8 if it counted).
    assert_eq!(compressed(&build(None), colour(class(0.72, 1.2, None))), [(4, 4, "FlateDecode".into())]);
    // The visible nested placement at 56× is 448 pt wide, the largest drawn placement (the 50×
    // cell graphic is 400 pt; the hidden 200× one is not drawn). 8 px over 448 pt is 1.29 ppi,
    // above 1.2, downsampled to 5×5: the larger drawn width controls the size.
    assert_eq!(compressed(&build(Some(56.0)), colour(class(0.72, 1.2, None))), [(5, 5, "FlateDecode".into())]);
}

/// A greyscale image coloured by a swatch is downsampled as it would be without the swatch: its
/// coverage gets the grey class's size. A bitmap image (coloured black by default) follows the
/// monochrome class and stays lossless.
#[test]
fn compression_downsamples_images_coloured_by_a_swatch() {
    let grey = grey_png(|x| (x * 30) as u8);
    let gray = CompressionSettings { gray: class(0.72, 1.2, None), ..Default::default() };
    let mut plain = doc_with_text("x");
    place(&mut plain, grey.clone(), (8, 8));
    let alone = compressed(&plain, gray.clone());
    assert!(alone[0].0 < 8, "{alone:?}");
    let mut d = doc_with_text("x");
    d.swatches.push(Swatch {
        name: "PANTONE Test".into(),
        value: SwatchValue::Color { color: Color::cmyk(1.0, 0.5, 0.0, 0.0), color_type: ColorType::Spot },
        locked: false,
        named: true,
        hidden: false,
    });
    place(&mut d, grey, (8, 8));
    let id = d.spreads[0].items.last().unwrap().id;
    if let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content {
        g.fill = Fill::swatch("PANTONE Test");
    }
    assert_eq!(compressed(&d, gray), alone);

    let mut d = doc_with_text("x");
    place(&mut d, blank_png(8), (8, 8));
    let full = compressed(&d, CompressionSettings::default());
    let smaller = compressed(&d, CompressionSettings { mono: mono(0.72, 1.2), ..Default::default() });
    assert!(smaller[0].0 < full[0].0 && smaller[0].2 != "DCTDecode", "{full:?} {smaller:?}");
}

/// Two placements of one file share one embedded image, downsampled for the wider one, so
/// neither placement falls below the class's resolution.
#[test]
fn compression_shared_file_keeps_its_widest_placement_above_the_target() {
    use designcraft_geom::Affine;
    let bytes = raster(image::ImageFormat::Png, false);
    let images = colour(class(0.72, 1.2, None));
    // 1.44 ppi (downsampled on its own) and 4× wider, 0.36 ppi (never downsampled on its own).
    let narrow = Affine::translate((72.0, 72.0)) * Affine::scale(50.0);
    let wide = Affine::translate((72.0, 72.0)) * Affine::scale(200.0);
    let only = |xf: Affine| {
        let mut d = doc_with_text("x");
        place_at(&mut d, bytes.clone(), (8, 8), xf);
        compressed(&d, images.clone())
    };
    let (narrow_alone, wide_alone) = (only(narrow), only(wide));
    assert!(narrow_alone[0].0 < wide_alone[0].0, "the narrow placement alone is downsampled: {narrow_alone:?} {wide_alone:?}");
    for wide_first in [true, false] {
        let mut d = doc_with_text("x");
        let order = if wide_first { [wide, narrow] } else { [narrow, wide] };
        for xf in order {
            place_at(&mut d, bytes.clone(), (8, 8), xf);
        }
        assert_eq!(compressed(&d, images.clone()), wide_alone, "wide first: {wide_first}");
    }
}

/// Only the placements the export draws decide the downsampling. A drawn copy at 1.44 ppi is
/// downsampled on its own; a 4× wider copy keeps the shared image at full size where it is drawn,
/// and leaves the drawn copy as it is alone where it isn't: hidden, nonprinting, on a hidden or
/// nonprinting layer, in an inactive state, overridden on the pages that show its parent page, or
/// on a page the export leaves out.
#[test]
fn compression_counts_only_the_placements_drawn() {
    use designcraft_doc::{Content, Shape};
    use designcraft_geom::Affine;
    let bytes = raster(image::ImageFormat::Png, false);
    let images = colour(class(0.72, 1.2, None));
    let export = |d: &Document, pages: Option<Vec<usize>>| {
        image_dicts(&export_pdf(d, &Cache::new(), &PdfOptions { compression: images.clone(), pages, ..Default::default() }).unwrap())
    };
    let base = || {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..NewDocument::default() });
        place_at(&mut d, bytes.clone(), (8, 8), Affine::translate((72.0, 72.0)) * Affine::scale(50.0));
        d
    };
    // The base with the wide copy, changed by `change`.
    let with_wide = |change: &dyn Fn(&mut Document, ItemId)| {
        let mut d = base();
        place_at(&mut d, bytes.clone(), (8, 8), Affine::translate((72.0, 72.0)) * Affine::scale(200.0));
        let id = d.spreads[0].items.last().unwrap().id;
        change(&mut d, id);
        d
    };
    let take = |d: &mut Document, id: ItemId| {
        let it = d.item(id).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != id);
        it
    };
    let layer = |d: &mut Document, id: ItemId, visible: bool, printable: bool| {
        let mut l = d.layers[0].clone();
        l.id = designcraft_doc::LayerId(d.alloc());
        (l.visible, l.printable) = (visible, printable);
        let lid = l.id;
        d.layers.push(l);
        d.item_mut(id).unwrap().layer = lid;
    };
    let in_state = |d: &mut Document, id: ItemId, active: usize| {
        let it = take(d, id);
        let lid = d.default_layer();
        let other = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(72.0, 72.0, 172.0, 172.0)));
        let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
        group.content = Content::Group { items: vec![std::sync::Arc::new(it), std::sync::Arc::new(other)] };
        group.states = vec!["A".into(), "B".into()];
        group.active_state = active;
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
    };
    let on_parent = |d: &mut Document, id: ItemId, overridden: bool| {
        let it = take(d, id);
        d.insert_item(SpreadRef::Parent(0), it, None).unwrap();
        if overridden {
            for sp in &mut d.spreads {
                std::sync::Arc::make_mut(sp).pages[0].overridden.push(id);
            }
        }
    };
    let on_page_two = |d: &mut Document, id: ItemId| {
        let it = take(d, id);
        d.insert_item(SpreadRef::Doc(1), it, None).unwrap();
    };

    let alone = export(&base(), None);
    let drawn = export(&with_wide(&|_, _| {}), None);
    assert!(drawn[0].0 > alone[0].0, "a drawn wide copy keeps it larger: {drawn:?} {alone:?}");
    // Each setup draws the wide copy when it is shown.
    assert_eq!(export(&with_wide(&|d, id| in_state(d, id, 0)), None), drawn, "active state");
    assert_eq!(export(&with_wide(&|d, id| on_parent(d, id, false)), None), drawn, "parent page item");
    assert_eq!(export(&with_wide(&on_page_two), None), drawn, "page 2 exported");
    let hidden: [(&str, &dyn Fn(&mut Document, ItemId)); 6] = [
        ("hidden", &|d, id| d.item_mut(id).unwrap().hidden = true),
        ("nonprinting", &|d, id| d.item_mut(id).unwrap().nonprinting = true),
        ("hidden layer", &|d, id| layer(d, id, false, true)),
        ("nonprinting layer", &|d, id| layer(d, id, true, false)),
        ("inactive state", &|d, id| in_state(d, id, 1)),
        ("overridden parent item", &|d, id| on_parent(d, id, true)),
    ];
    for (name, change) in hidden {
        assert_eq!(export(&with_wide(change), None), alone, "{name}");
    }
    assert_eq!(export(&with_wide(&on_page_two), Some(vec![0])), alone, "page 2 left out");
}

/// An object anchored in text is measured under its host frame's transform, as it is drawn: in a
/// host shrunk to half its size, the image's effective resolution doubles and passes the class's
/// threshold.
#[test]
fn compression_measures_anchored_objects_under_their_host() {
    use designcraft_geom::Affine;
    let mut d = doc_with_text("x");
    // 8 px over 100 pt: 5.76 ppi.
    place_at(&mut d, raster(image::ImageFormat::Png, false), (8, 8), Affine::scale(12.5));
    let it = d.spreads[0].items.last().unwrap().clone();
    d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != it.id);
    let host = d.spreads[0].items[0].id;
    let story = d.item(host).unwrap().text_frame().unwrap().story;
    let above = designcraft_doc::AnchorPosition::AboveLine { align: Default::default(), space_before: 0.0, space_after: 0.0 };
    d.story_mut(story).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new((*it).clone(), above));
    let images = colour(class(2.0, 6.0, None));
    let full = compressed(&d, images.clone());
    assert_eq!(full.len(), 1, "the anchored image is drawn: {full:?}");
    d.item_mut(host).unwrap().xf = Affine::translate((36.0, 36.0)) * Affine::scale(0.5) * Affine::translate((-36.0, -36.0));
    let shrunk = compressed(&d, images);
    assert!(shrunk[0].0 < full[0].0, "{shrunk:?} narrower than {full:?}");
}

/// The grey and monochrome classes follow the pixels, whatever the file's colour type: RGB,
/// GIF and PSD files whose pixels are all neutral take the grey class, and pure black and white
/// the monochrome one, which is never JPEG.
#[test]
fn compression_classes_follow_the_pixels() {
    let encoded = |img: image::DynamicImage, fmt: image::ImageFormat| {
        let mut b = std::io::Cursor::new(Vec::new());
        img.write_to(&mut b, fmt).unwrap();
        b.into_inner()
    };
    let rgb = |f: fn(u32) -> u8| image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(8, 8, |x, _| image::Rgb([f(x); 3])));
    let grey_psd = |values: [u8; 2]| {
        let mut b = Vec::new();
        b.extend(b"8BPS");
        b.extend(1u16.to_be_bytes());
        b.extend([0u8; 6]);
        b.extend(1u16.to_be_bytes()); // channels
        b.extend(1u32.to_be_bytes()); // height
        b.extend(2u32.to_be_bytes()); // width
        b.extend(8u16.to_be_bytes());
        b.extend(1u16.to_be_bytes()); // grayscale
        b.extend([0u8; 12]);
        b.extend(0u16.to_be_bytes());
        b.extend(values);
        b
    };
    let ramp = |x: u32| (x * 30) as u8;
    let black_white = |x: u32| if x < 4 { 0 } else { 255 };
    // Colour JPEG; the grey class lossless.
    let colour_jpeg = CompressionSettings { color: jpeg(JpegQuality::Medium), gray: lossless(), ..Default::default() };
    // Colour and grey JPEG.
    let both_jpeg = CompressionSettings { color: jpeg(JpegQuality::Medium), gray: jpeg(JpegQuality::Medium), ..Default::default() };
    let filters = |data: Vec<u8>, px: (u32, u32), images: CompressionSettings| {
        let mut d = doc_with_text("x");
        place(&mut d, data, px);
        compressed(&d, images).into_iter().map(|(.., f)| f).collect::<Vec<_>>()
    };
    let neutral = [(encoded(rgb(ramp), image::ImageFormat::Png), (8, 8)), (grey_psd([40, 200]), (2, 1))];
    for (data, px) in neutral {
        assert_eq!(filters(data.clone(), px, colour_jpeg.clone()), ["FlateDecode"], "neutral pixels: the grey class, lossless");
        assert_eq!(filters(data, px, both_jpeg.clone()), ["DCTDecode"], "neutral pixels: the grey class, JPEG");
    }
    let mono = [
        (encoded(rgb(black_white), image::ImageFormat::Png), (8, 8)),
        (encoded(rgb(black_white), image::ImageFormat::Gif), (8, 8)),
        (encoded(rgb(black_white), image::ImageFormat::Bmp), (8, 8)),
        (grey_psd([0, 255]), (2, 1)),
    ];
    for (data, px) in mono {
        assert_eq!(filters(data, px, both_jpeg.clone()), ["FlateDecode"], "black and white: the monochrome class, never JPEG");
    }
    // Colour pixels still take the colour class.
    assert_eq!(filters(raster(image::ImageFormat::Png, false), (8, 8), colour_jpeg), ["DCTDecode"]);
}

/// A raster whose header gives it no height exports (skipped with a warning) under a class that
/// downsamples, instead of failing the export.
#[test]
fn compression_survives_a_raster_with_no_height() {
    let psd = {
        let mut b = Vec::new();
        b.extend(b"8BPS");
        b.extend(1u16.to_be_bytes());
        b.extend([0u8; 6]);
        b.extend(3u16.to_be_bytes());
        b.extend(0u32.to_be_bytes()); // height
        b.extend(2u32.to_be_bytes()); // width
        b.extend(8u16.to_be_bytes());
        b.extend(3u16.to_be_bytes());
        b.extend([0u8; 12]);
        b.extend(0u16.to_be_bytes());
        b
    };
    let mut d = doc_with_text("x");
    place(&mut d, psd, (2, 1));
    let opts = PdfOptions { compression: colour(class(0.72, 1.2, None)), ..Default::default() };
    assert!(export_pdf_with_report(&d, &Cache::new(), &opts).is_ok());
}

/// A placed PSD (read by `designcraft_images`, not by `image`) exports under Compression: as it
/// is, as JPEG, or downsampled, without warnings.
#[test]
fn psd_exports_through_compression() {
    let psd = {
        let mut b = Vec::new();
        b.extend(b"8BPS");
        b.extend(1u16.to_be_bytes());
        b.extend([0u8; 6]);
        b.extend(3u16.to_be_bytes()); // channels
        b.extend(1u32.to_be_bytes()); // height
        b.extend(2u32.to_be_bytes()); // width
        b.extend(8u16.to_be_bytes());
        b.extend(3u16.to_be_bytes()); // RGB
        b.extend([0u8; 12]); // colour mode data, image resources, layers
        b.extend(0u16.to_be_bytes()); // raw
        b.extend([255, 0, 0, 255, 0, 0]);
        b
    };
    let mut d = doc_with_text("x");
    place(&mut d, psd, (2, 1));
    let export = |color: ImageCompression| {
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compression: colour(color), ..Default::default() }).unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        image_dicts(&r.bytes)
    };
    assert_eq!(export(lossless()), [(2, 1, "FlateDecode".into())]);
    assert_eq!(export(jpeg(JpegQuality::Medium)), [(2, 1, "DCTDecode".into())]);
    // 2 px over 100 pt = 1.44 ppi; above 1.2 → down to 0.72 ppi = 1×1.
    assert_eq!(export(class(0.72, 1.2, None)), [(1, 1, "FlateDecode".into())]);
}

/// Compress Images left a greyscale photo coloured by a swatch, as catalogues place them, at full
/// size and lossless: the swatch is painted through the photo's coverage, which went in as a
/// Flate image of every pixel whatever the option said. The coverage follows the grey class's
/// codec as the photo would: JPEG for `jpeg`, and for `auto` with Compress Images; `zip` stays
/// lossless.
#[test]
fn compressed_images_include_greyscale_tiffs_coloured_by_a_swatch() {
    let px: Vec<u8> = (0..32u32).flat_map(|y| (0..64u32).map(move |x| ((x * 7 + y * 3) % 256) as u8)).collect();
    let mut tif = Vec::new();
    tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut tif))
        .unwrap()
        .with_compression(tiff::encoder::Compression::Lzw)
        .write_image::<tiff::encoder::colortype::Gray8>(64, 32, &px)
        .unwrap();
    let gray = |compression| CompressionSettings { gray: ImageCompression { compression, ..Default::default() }, ..Default::default() };
    for (compress_images, compression, dct) in [
        (true, gray(ImageCodec::Auto), true),
        (false, gray(ImageCodec::Auto), false),
        (false, gray(ImageCodec::Jpeg), true),
        (true, gray(ImageCodec::Zip), false),
    ] {
        let mut d = doc_with_text("x");
        d.swatches.push(Swatch {
            name: "PANTONE Test".into(),
            value: SwatchValue::Color { color: Color::cmyk(1.0, 0.5, 0.0, 0.0), color_type: ColorType::Spot },
            locked: false,
            named: true,
            hidden: false,
        });
        place(&mut d, tif.clone(), (64, 32));
        let id = d.spreads[0].items.last().unwrap().id;
        if let designcraft_doc::Content::Graphic(g) = &mut d.item_mut(id).unwrap().content {
            g.fill = Fill::swatch("PANTONE Test");
        }
        let opts = PdfOptions { compress_images, compression, compress: false, ..Default::default() };
        let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let s = String::from_utf8_lossy(&r.bytes);
        assert!(s.contains("/PANTONE#20Test"), "still on the spot plate");
        assert_eq!(s.contains("/DCTDecode"), dct, "compress_images {compress_images}, {:?}", opts.compression.gray.compression);
    }
}

/// `image` with an EXIF block whose only tag is Orientation `o`: an APP1 segment for a JPEG, an
/// eXIf chunk for a PNG.
fn with_orientation(image: &[u8], o: u16) -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
    tiff.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0]);
    tiff.extend(o.to_le_bytes());
    tiff.extend([0; 6]);
    if image.starts_with(b"\xFF\xD8") {
        let mut seg = vec![0xFF, 0xE1];
        seg.extend(((tiff.len() + 8) as u16).to_be_bytes());
        seg.extend(b"Exif\0\0");
        seg.extend(&tiff);
        return [&image[..2], &seg, &image[2..]].concat();
    }
    let mut crc = flate2::Crc::new();
    crc.update(b"eXIf");
    crc.update(&tiff);
    let mut chunk = (tiff.len() as u32).to_be_bytes().to_vec();
    chunk.extend(b"eXIf");
    chunk.extend(&tiff);
    chunk.extend(crc.sum().to_be_bytes());
    // After the signature and IHDR.
    [&image[..33], &chunk, &image[33..]].concat()
}

/// Each raster image the page draws: its RGB pixels and the transform from its pixel space (x
/// right, y down from the top left) to the page.
fn drawn_images(bytes: &[u8]) -> Vec<(image::RgbImage, kurbo::Affine)> {
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, ImageData, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };
    #[derive(Default)]
    struct Rec(Vec<(image::RgbImage, kurbo::Affine)>);
    impl Device<'_> for Rec {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &Paint<'_>, _: &PathDrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: kurbo::Affine, _: kurbo::Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, image: Image<'_, '_>, transform: kurbo::Affine) {
            let Image::Raster(raster) = image else { return };
            raster.with_rgba(
                |data, _| {
                    let (w, h, rgb) = match data {
                        ImageData::Rgb(d) => (d.width, d.height, d.data),
                        ImageData::Luma(d) => (d.width, d.height, d.data.iter().flat_map(|v| [*v; 3]).collect()),
                    };
                    self.0.push((image::RgbImage::from_raw(w, h, rgb).expect("w × h × 3"), transform));
                },
                None,
            );
        }
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).expect("parse");
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(kurbo::Affine::IDENTITY, kurbo::Rect::new(0.0, 0.0, 1.0, 1.0), &cache, pdf.xref(), InterpreterSettings::default());
    let mut rec = Rec::default();
    interpret_page(&pdf.pages()[0], &mut ctx, &mut rec);
    rec.0
}

/// A photo whose EXIF orientation turns it (a phone photo, or one rotated in Windows Explorer)
/// shows upright in its frame on the canvas, but went into PDFs as its stored pixels, stretched
/// into the upright frame (#3212): a JPEG, PNG or WebP passed through as it is must be drawn
/// upright too.
#[test]
fn photos_with_an_exif_orientation_export_upright() {
    // Four quadrants of distinct colours tell all eight orientations apart.
    const COLOURS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 0, 0]];
    let nearest = |p: [u8; 3]| (0..4).min_by_key(|&i| COLOURS[i].iter().zip(p).map(|(a, b)| u32::from(a.abs_diff(b))).sum::<u32>()).unwrap();
    let (w, h) = (32, 16);
    let stored = image::RgbImage::from_fn(w, h, |x, y| image::Rgb(COLOURS[usize::from(x >= w / 2) + 2 * usize::from(y >= h / 2)]));
    for fmt in [image::ImageFormat::Jpeg, image::ImageFormat::Png] {
        let mut plain = std::io::Cursor::new(Vec::new());
        stored.write_to(&mut plain, fmt).unwrap();
        for o in 2..=8u16 {
            let file = with_orientation(plain.get_ref(), o);
            assert_eq!(designcraft_images::orientation(&file), o, "{fmt:?} {o}");
            // What the canvas shows, and the same pixels stored upright, which export as they are.
            let upright = designcraft_images::decode_rgba(&file).unwrap();
            let size = upright.dimensions();
            assert_eq!(size, if o >= 5 { (h, w) } else { (w, h) }, "{fmt:?} {o}");
            let reference = designcraft_images::png_from_rgba(size.0, size.1, upright.clone().into_raw()).unwrap();
            let mut d = doc_with_text("x");
            place(&mut d, file, size);
            place(&mut d, reference, size);
            for compress_images in [false, true] {
                let at = format!("{fmt:?}, orientation {o}, compress images {compress_images}");
                let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compress_images, ..Default::default() }).unwrap();
                assert!(r.warnings.is_empty(), "{at}: {:?}", r.warnings);
                let [(photo, photo_xf), (_, reference_xf)] = &drawn_images(&r.bytes)[..] else { panic!("{at}: two images") };
                // From the reference's pixels to the photo's, through the page.
                let to_photo = photo_xf.inverse() * *reference_xf;
                let (pw, ph) = (f64::from(photo.width()), f64::from(photo.height()));
                // The photo fills the reference's box: neither stretched nor skewed out of it.
                for (x, y) in [(0, 0), (size.0, 0), (0, size.1), (size.0, size.1)] {
                    let p = to_photo * kurbo::Point::new(f64::from(x), f64::from(y));
                    let on = |v: f64, end: f64| v.abs() < 1e-3 || (v - end).abs() < 1e-3;
                    assert!(on(p.x, pw) && on(p.y, ph), "{at}: corner ({x}, {y}) lands at {p:?} of a {pw} × {ph} image");
                }
                // Each quadrant of the frame shows what the canvas shows there.
                for (fx, fy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let (ux, uy) = (f64::from(size.0) * fx, f64::from(size.1) * fy);
                    let p = to_photo * kurbo::Point::new(ux, uy);
                    let got = nearest(photo.get_pixel(p.x as u32, p.y as u32).0);
                    let px = upright.get_pixel(ux as u32, uy as u32).0;
                    let want = nearest([px[0], px[1], px[2]]);
                    assert_eq!(COLOURS[got], COLOURS[want], "{at}: at ({fx}, {fy}) of the frame");
                }
            }
        }
    }
}

/// A minimal CMYK Photoshop file, 2×1: 100 % K, then 100 % C (channels stored inverted).
fn tiny_cmyk_psd() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(b"8BPS");
    b.extend(1u16.to_be_bytes());
    b.extend([0u8; 6]);
    b.extend(4u16.to_be_bytes()); // channels
    b.extend(1u32.to_be_bytes()); // height
    b.extend(2u32.to_be_bytes()); // width
    b.extend(8u16.to_be_bytes());
    b.extend(4u16.to_be_bytes()); // CMYK
    b.extend([0u8; 12]); // colour mode data, image resources, layers
    b.extend(0u16.to_be_bytes()); // raw
    b.extend([255, 0, 255, 255, 255, 255, 0, 255]); // C, M, Y, K planes
    b
}

/// A CMYK Photoshop file keeps its inks (100 % K stays K only) instead of going through RGB;
/// PDF/A gets it as RGB.
#[test]
fn cmyk_psd_keeps_its_inks() {
    let mut d = doc_with_text("x");
    place(&mut d, tiny_cmyk_psd(), (2, 1));
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(image_xobjects(&r.bytes), [("DeviceCMYK".to_string(), vec![0, 0, 0, 255, 255, 0, 0, 0])]);
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfA2b, ..Default::default() }).unwrap();
    assert_ne!(image_xobjects(&r.bytes)[0].0, "DeviceCMYK");
    // A header with no height is skipped with a warning, converted, downsampled or not.
    let mut empty = tiny_cmyk_psd();
    empty[14..18].copy_from_slice(&0u32.to_be_bytes());
    let mut d = doc_with_text("x");
    place(&mut d, empty, (2, 1));
    let opts = PdfOptions {
        compression: colour(class(0.72, 1.2, Some(JpegQuality::Medium))),
        output: convert(ColorConversion::Destination, Some(designcraft_color::cms::GENERIC_CMYK)),
        ..Default::default()
    };
    let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    assert!(image_xobjects(&r.bytes).is_empty() && r.warnings.iter().any(|w| w.contains("could not be decoded")), "{:?}", r.warnings);
}

fn convert(conversion: ColorConversion, destination: Option<&str>) -> OutputSettings {
    OutputSettings { conversion, destination: destination.unwrap_or_default().into(), ..Default::default() }
}

/// Output › Convert to Destination: RGB swatches and RGB rasters become CMYK; CMYK and grey
/// keep their numbers in their own space; PDF/A stays RGB; an unknown destination is an error.
#[test]
fn color_conversion_to_destination_makes_cmyk() {
    let to_dest = convert(ColorConversion::Destination, None);
    let mut d = doc_with_text("x");
    d.swatches.push(Swatch::color("Web Red", Color::rgb(1.0, 0.0, 0.0)));
    add_box(&mut d, Rect::new(36.0, 36.0, 136.0, 136.0), "Web Red");
    add_box(&mut d, Rect::new(36.0, 200.0, 136.0, 300.0), "[Black]");
    let plain = uncompressed(&d, PdfOptions::default());
    assert!(plain.contains("1 0 0 rg"), "RGB stays RGB without conversion");
    let s = uncompressed(&d, PdfOptions { output: to_dest.clone(), ..Default::default() });
    // No RGB fill or stroke operator anywhere in the content.
    assert!(!s.split_ascii_whitespace().any(|t| t == "rg" || t == "RG"), "no RGB colour left:\n{}", &s[..s.len().min(2500)]);
    assert!(s.contains("0 0 0 1 k"), "black keeps its numbers");

    // An RGB PNG becomes a DeviceCMYK image; a grey one stays grey.
    let mut d = doc_with_text("x");
    place(&mut d, raster(image::ImageFormat::Png, false), (8, 8));
    let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { output: to_dest.clone(), ..Default::default() }).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(image_xobjects(&r.bytes)[0].0, "DeviceCMYK");
    let a2b = PdfOptions { output: to_dest.clone(), standard: Standard::PdfA2b, ..Default::default() };
    let r = export_pdf_with_report(&d, &Cache::new(), &a2b).unwrap();
    assert_ne!(image_xobjects(&r.bytes)[0].0, "DeviceCMYK", "PDF/A stays RGB");
    assert!(r.warnings.iter().any(|w| w.contains("PDF/A: Output colour conversion was left out")), "{:?}", r.warnings);
    // A placed RGB JPEG is converted too, not passed through.
    let mut j = doc_with_text("x");
    place(&mut j, raster(image::ImageFormat::Jpeg, false), (8, 8));
    let s = uncompressed(&j, PdfOptions { output: to_dest.clone(), ..Default::default() });
    assert!(s.contains("/ColorSpace/DeviceCMYK") && !s.contains("DeviceRGB"), "{}", &s[..s.len().min(3000)]);
    let mut g = doc_with_text("x");
    place(&mut g, grey_png(|x| if x < 4 { 40 } else { 200 }), (8, 8));
    let r = export_pdf_with_report(&g, &Cache::new(), &PdfOptions { output: to_dest, ..Default::default() }).unwrap();
    assert_eq!(image_xobjects(&r.bytes)[0].0, "DeviceGray");

    let bad = convert(ColorConversion::PreserveNumbers, Some("No Such Profile"));
    assert!(export_pdf(&g, &Cache::new(), &PdfOptions { output: bad, ..Default::default() }).is_err());
}

/// Output into sRGB (the Screen and Email preset): CMYK and spot swatches, a gradient from grey to
/// a spot stop and a CMYK TIFF are written as RGB, without a mixed-space warning, so the file has no DeviceCMYK, no ink and no
/// `/DefaultCMYK`, even in a document that blends in CMYK, and in PDF/A too, with `[Registration]`.
/// Without the conversion the same document carries them, and PDF/X leaves the sRGB destination out.
#[test]
fn srgb_output_writes_no_cmyk_and_no_cmyk_profile() {
    let gold = Color::cmyk(0.0, 0.3, 1.0, 0.0);
    let mut d = doc_with_text("x");
    d.settings.blend_space = designcraft_doc::BlendSpace::Cmyk;
    d.swatches.push(Swatch::color("Ink", Color::cmyk(0.6, 0.3, 0.1, 0.05)));
    d.swatches.push(Swatch {
        name: "Gold".into(),
        value: SwatchValue::Color { color: gold, color_type: ColorType::Spot },
        locked: false,
        named: true,
        hidden: false,
    });
    let mut gradient = designcraft_color::Gradient::default();
    gradient.stops[0].color = Color::Gray { k: 0.8 };
    gradient.stops[1].color = gold;
    gradient.stops[1].swatch = Some("Gold".into());
    d.swatches.push(Swatch { name: "Blend".into(), value: SwatchValue::Gradient { gradient }, locked: false, named: true, hidden: false });
    add_box(&mut d, Rect::new(36.0, 36.0, 136.0, 136.0), "Ink");
    add_box(&mut d, Rect::new(36.0, 200.0, 136.0, 300.0), "Gold");
    add_box(&mut d, Rect::new(200.0, 36.0, 300.0, 136.0), "Blend");
    add_box(&mut d, Rect::new(200.0, 200.0, 300.0, 300.0), designcraft_color::swatch::REGISTRATION);
    place(&mut d, cmyk_tiff().0, (4, 2));
    let inks = |bytes: &[u8]| {
        let s = String::from_utf8_lossy(bytes);
        (crate::default_cmyk::uses_device_cmyk(bytes).unwrap(), s.contains("/DefaultCMYK"), s.contains("/Separation") || s.contains("/DeviceN"))
    };

    let srgb =
        PdfOptions { output: convert(ColorConversion::Destination, Some(designcraft_color::cms::SRGB)), compress: false, ..Default::default() };
    let report = export_pdf_with_report(&d, &Cache::new(), &srgb).unwrap();
    assert!(!report.warnings.iter().any(|w| w.contains("mixed color spaces")), "{:?}", report.warnings);
    let screen = report.bytes;
    assert_eq!(inks(&screen), (false, false, false), "DeviceCMYK, /DefaultCMYK, an ink");
    let print = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..Default::default() }).unwrap();
    assert_eq!(inks(&print), (true, true, true), "DeviceCMYK, /DefaultCMYK, an ink");
    assert!(screen.len() * 4 < print.len(), "without the CMYK profile the file is far smaller: {} vs {}", screen.len(), print.len());

    let a2b = export_pdf(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfA2b, ..srgb.clone() }).unwrap();
    assert_eq!(inks(&a2b), (false, false, false), "PDF/A: DeviceCMYK, /DefaultCMYK, an ink");

    let x4 = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfX4, ..srgb }).unwrap();
    assert!(inks(&x4.bytes).0, "PDF/X stays CMYK");
    assert!(x4.warnings.iter().any(|w| w.contains("sRGB destination was left out")), "{:?}", x4.warnings);
}

/// Into another destination than the working CMYK, Convert to Destination moves CMYK colours
/// and CMYK images; Preserve Numbers keeps them. The PDF/X-4 output intent names the destination.
#[test]
fn convert_and_preserve_numbers_differ_and_the_output_intent_is_the_destination() {
    let other = designcraft_color::cms::GENERIC_CMYK;
    let mut d = doc_with_text("x");
    d.swatches.push(Swatch::color("Ink", Color::cmyk(0.6, 0.3, 0.1, 0.05)));
    add_box(&mut d, Rect::new(36.0, 36.0, 136.0, 136.0), "Ink");
    let (tif, inks) = cmyk_tiff();
    place(&mut d, tif, (4, 2));
    let export = |conversion| {
        let opts = PdfOptions { output: convert(conversion, Some(other)), compress: false, ..Default::default() };
        let bytes = export_pdf(&d, &Cache::new(), &opts).unwrap();
        (String::from_utf8_lossy(&bytes).into_owned(), image_xobjects(&bytes))
    };
    let (plain, plain_images) = export(ColorConversion::None);
    let (kept, kept_images) = export(ColorConversion::PreserveNumbers);
    let (moved, moved_images) = export(ColorConversion::Destination);
    let fill = |s: &str| s.lines().find(|l| l.ends_with(" k")).map(str::to_string);
    assert_eq!(fill(&kept), fill(&plain), "Preserve Numbers keeps the swatch's numbers");
    assert_ne!(fill(&moved), fill(&plain), "Convert to Destination converts them");
    assert_eq!(plain_images[0].1, inks);
    assert_eq!(kept_images[0], ("DeviceCMYK".to_string(), inks.clone()));
    assert_eq!(moved_images[0].0, "DeviceCMYK");
    assert_ne!(moved_images[0].1, inks);

    // PDF/X-4: the output intent is the destination when converting, else the working CMYK.
    let x4 = |output: OutputSettings| {
        let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { standard: Standard::PdfX4, output, ..Default::default() }).unwrap();
        crate::print_tests::output_intent(&bytes).expect("output intent")
    };
    let names = |i: &crate::print_tests::Intent| format!("{} / {}", i.identifier, i.condition);
    let (dest, working) = (x4(convert(ColorConversion::PreserveNumbers, Some(other))), x4(OutputSettings::default()));
    assert!(names(&dest).contains("Generic CMYK"), "{}", names(&dest));
    assert!(!names(&working).contains("Generic CMYK"), "{}", names(&working));
    assert_ne!(dest.profile, working.profile, "the destination's own profile");
}

/// With an Image Quality, CMYK rasters go in as CMYK JPEG (Adobe-inverted, with a Decode array):
/// a CMYK TIFF, and an RGB raster converted to the destination. Without one they stay lossless.
#[test]
fn cmyk_rasters_with_a_quality_are_cmyk_jpeg() {
    let (tif, _) = cmyk_tiff();
    let mut c = doc_with_text("x");
    place(&mut c, tif, (4, 2));
    let lossless = uncompressed(&c, PdfOptions { compression: colour(class(0.72, 1.2, None)), ..Default::default() });
    assert!(lossless.contains("/ColorSpace/DeviceCMYK") && !lossless.contains("/DCTDecode"));
    let cmyk_jpeg = |s: &str| s.contains("/Filter/DCTDecode") && s.contains("/ColorSpace/DeviceCMYK") && s.contains("/Decode[1 0 1 0 1 0 1 0]");
    let s = uncompressed(&c, PdfOptions { compression: colour(class(0.72, 1.2, Some(JpegQuality::Medium))), ..Default::default() });
    assert!(cmyk_jpeg(&s), "{}", &s[..s.len().min(3000)]);
    // The legacy switch alone never makes a CMYK raster JPEG.
    assert!(!uncompressed(&c, PdfOptions { compress_images: true, ..Default::default() }).contains("/DCTDecode"));

    let mut d = doc_with_text("x");
    place(&mut d, raster(image::ImageFormat::Png, false), (8, 8));
    let opts = PdfOptions { output: convert(ColorConversion::Destination, None), compression: colour(jpeg(JpegQuality::High)), ..Default::default() };
    let s = uncompressed(&d, opts);
    assert!(cmyk_jpeg(&s), "{}", &s[..s.len().min(3000)]);
    // Converted, the legacy switch alone doesn't make it JPEG either.
    let s = uncompressed(&d, PdfOptions { output: convert(ColorConversion::Destination, None), compress_images: true, ..Default::default() });
    assert!(s.contains("/ColorSpace/DeviceCMYK") && !s.contains("/DCTDecode"), "{}", &s[..s.len().min(3000)]);
}

/// With codec `auto` a JPEG source stays JPEG when it is converted into the destination or
/// downsampled, RGB or CMYK; a PNG source stays lossless.
#[test]
fn auto_keeps_a_converted_or_downsampled_jpeg_a_jpeg() {
    let auto = |downsample: Downsample| {
        colour(ImageCompression { downsample, ppi: 0.72, above_ppi: 1.2, compression: ImageCodec::Auto, ..Default::default() })
    };
    let dct = |s: &str| s.contains("/Filter/DCTDecode") && s.contains("/ColorSpace/DeviceCMYK");
    let mut rgb = doc_with_text("x");
    place(&mut rgb, raster(image::ImageFormat::Jpeg, false), (8, 8));
    let opts = PdfOptions { output: convert(ColorConversion::Destination, None), compression: auto(Downsample::None), ..Default::default() };
    let s = uncompressed(&rgb, opts);
    assert!(dct(&s), "converted RGB JPEG: {}", &s[..s.len().min(3000)]);

    let mut cmyk = doc_with_text("x");
    place(&mut cmyk, cmyk_jpeg([0, 255, 255, 255], Some(0)), (8, 8));
    let s = uncompressed(&cmyk, PdfOptions { compression: auto(Downsample::Bicubic), ..Default::default() });
    assert!(dct(&s), "downsampled CMYK JPEG: {}", &s[..s.len().min(3000)]);

    let mut png = doc_with_text("x");
    place(&mut png, raster(image::ImageFormat::Png, false), (8, 8));
    let opts = PdfOptions { output: convert(ColorConversion::Destination, None), compression: auto(Downsample::None), ..Default::default() };
    assert!(!uncompressed(&png, opts).contains("/DCTDecode"), "a PNG source is not made lossy by auto");
}

/// PDF/A takes no CMYK: a placed CMYK JPEG goes in as RGB, downsampled or not, never as the
/// DeviceCMYK JPEG it is.
#[test]
fn pdf_a_writes_a_cmyk_jpeg_as_rgb() {
    let cmyk = cmyk_jpeg([0, 255, 255, 255], Some(0));
    let mut k = doc_with_text("x");
    place(&mut k, cmyk, (8, 8));
    for compression in [CompressionSettings::default(), colour(class(0.72, 1.2, Some(JpegQuality::Medium)))] {
        let s = uncompressed(&k, PdfOptions { standard: Standard::PdfA2b, compression: compression.clone(), ..Default::default() });
        assert!(s.contains("/Subtype/Image") && !s.contains("DeviceCMYK"), "{compression:?}: {}", &s[..s.len().min(3000)]);
    }
}

/// A gradient's stops are converted into the destination once, as a solid fill of the same
/// colour is: converting the converted stop again would read destination CMYK as working CMYK.
#[test]
fn gradient_stops_convert_into_the_destination_once() {
    let ink = Color::cmyk(0.6, 0.3, 0.1, 0.05);
    let mut gradient = designcraft_color::Gradient::default();
    gradient.stops[0].color = ink;
    gradient.stops[1].color = Color::cmyk(0.0, 0.0, 0.0, 1.0);
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(Swatch::color("Ink", ink));
    d.swatches.push(Swatch { name: "Blend".into(), value: SwatchValue::Gradient { gradient }, locked: false, named: true, hidden: false });
    add_box(&mut d, Rect::new(36.0, 36.0, 136.0, 136.0), "Ink");
    add_box(&mut d, Rect::new(36.0, 200.0, 136.0, 300.0), "Blend");
    let output = convert(ColorConversion::Destination, Some(designcraft_color::cms::GENERIC_CMYK));
    let s = uncompressed(&d, PdfOptions { output, ..Default::default() });
    let numbers = |t: &str| t.split_ascii_whitespace().filter_map(|v| v.parse::<f32>().ok()).collect::<Vec<_>>();
    // The operands of the first `k` (DeviceCMYK fill) operator.
    let tokens: Vec<&str> = s.split_ascii_whitespace().collect();
    let k = tokens.iter().position(|t| *t == "k").expect("a CMYK fill");
    let solid = numbers(&tokens[k.saturating_sub(4)..k].join(" "));
    let stop = s.find("/C0[").and_then(|i| s[i + 4..].split(']').next()).map(numbers).expect("the gradient's first stop");
    assert_eq!((solid.len(), stop.len()), (4, 4), "{solid:?} {stop:?}");
    assert!(solid.iter().zip([0.6, 0.3, 0.1, 0.05]).any(|(a, b)| (a - b).abs() > 0.02), "converted: {solid:?}");
    assert!(solid.iter().zip(&stop).all(|(a, b)| (a - b).abs() < 0.01), "solid {solid:?} vs stop {stop:?}");
}

/// A JPEG that can't be decoded for the Output conversion goes in as it is, with a warning,
/// rather than being left out.
#[test]
fn an_undecodable_jpeg_goes_in_unconverted_with_a_warning() {
    // Its scan names Huffman tables the file doesn't have: the header still reads, the pixels don't.
    let mut jpeg = raster(image::ImageFormat::Jpeg, false);
    let sos = jpeg.windows(2).position(|w| w == [0xFF, 0xDA]).expect("start of scan");
    for i in 0..usize::from(jpeg[sos + 4]) {
        jpeg[sos + 6 + 2 * i] = 0x33;
    }
    assert!(designcraft_images::decode_rgba(&jpeg).is_none());
    let mut d = doc_with_text("x");
    place(&mut d, jpeg, (8, 8));
    let opts = PdfOptions { output: convert(ColorConversion::Destination, None), ..Default::default() };
    let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    assert_eq!(image_dicts(&r.bytes).len(), 1, "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("not converted to the Output destination")), "{:?}", r.warnings);
}

/// A grey Photoshop file, which only `designcraft_images` reads, stays grey in a converting
/// export instead of being separated into four inks.
#[test]
fn a_grey_psd_stays_grey_when_converting() {
    let mut b = Vec::new();
    b.extend(b"8BPS");
    b.extend(1u16.to_be_bytes());
    b.extend([0u8; 6]);
    b.extend(1u16.to_be_bytes()); // channels
    b.extend(1u32.to_be_bytes()); // height
    b.extend(2u32.to_be_bytes()); // width
    b.extend(8u16.to_be_bytes());
    b.extend(1u16.to_be_bytes()); // grayscale
    b.extend([0u8; 12]);
    b.extend(0u16.to_be_bytes());
    b.extend([40, 200]);
    let mut d = doc_with_text("x");
    place(&mut d, b, (2, 1));
    let opts = PdfOptions { output: convert(ColorConversion::Destination, None), ..Default::default() };
    let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    assert_eq!(image_xobjects(&r.bytes).iter().map(|(cs, _)| cs.as_str()).collect::<Vec<_>>(), ["DeviceGray"], "{:?}", r.warnings);
}

/// A grey Photoshop file with a grey profile goes in as ICCBased grey holding its own values, not
/// as DeviceGray holding the sRGB levels its profile converts them to for display.
#[test]
fn a_grey_psd_with_a_profile_keeps_its_values_and_profile() {
    let b = grey_psd_with_profile(&[40, 200]);
    // The profile moves the values for display, so the two readings differ.
    let shown = designcraft_images::decode_rgba(&b).expect("decodes");
    assert_ne!(shown.get_pixel(0, 0)[0], 40, "the profile changes the displayed grey");
    let mut d = doc_with_text("x");
    place(&mut d, b, (2, 1));
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..Default::default() }).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("/ICCBased"), "tagged with its profile");
    let values: Vec<Vec<u8>> = image_xobjects(&bytes).into_iter().map(|(_, v)| v).collect();
    assert_eq!(values, [vec![40, 200]]);
}

/// An SVG image inside a placed SVG that can't be read is left out of the PDF, and the export says so.
#[test]
fn a_placed_svg_that_leaves_out_an_embedded_svg_warns() {
    let export = |inner: &str| {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/><image width="10" height="10" href="data:image/svg+xml;utf8,{inner}"/></svg>"#
        );
        let mut d = doc_with_text("x");
        place(&mut d, svg.into_bytes(), (10, 10));
        export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap().warnings
    };
    let whole = "%3Csvg xmlns='http://www.w3.org/2000/svg' width='4' height='4'%3E%3Crect width='4' height='4'/%3E%3C/svg%3E";
    assert!(!export(whole).iter().any(|w| w.contains("left out")));
    assert!(export("%3Csvg xmlns='http://www.w3.org/2000/svg'%3E%3Crect").iter().any(|w| w.contains("left out")));
}

/// Placed PDF and SVG content keeps its own colours in a converting export, and says so; the
/// media placeholder is drawn in the destination's CMYK.
#[test]
fn converting_exports_warn_about_placed_vectors_and_convert_the_media_placeholder() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#.to_vec();
    let pdf = export_pdf(&doc_with_text("x"), &Cache::new(), &PdfOptions::default()).unwrap();
    let to_dest = convert(ColorConversion::Destination, None);
    for data in [svg, pdf] {
        let mut d = doc_with_text("x");
        place(&mut d, data, (10, 10));
        let warned = |output: OutputSettings| {
            let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { output, ..Default::default() }).unwrap();
            r.warnings.iter().any(|w| w.contains("isn't converted to the Output destination"))
        };
        assert!(warned(to_dest.clone()));
        assert!(!warned(OutputSettings::default()));
    }

    let mut d = doc_with_text("x");
    place(&mut d, b"not a video".to_vec(), (10, 10));
    for asset in d.assets.values_mut() {
        std::sync::Arc::make_mut(asset).mime = "video/mp4".into();
    }
    let rgb = |s: &str| s.split_ascii_whitespace().any(|t| t == "rg");
    assert!(rgb(&uncompressed(&d, PdfOptions::default())), "the placeholder is RGB without a conversion");
    let s = uncompressed(&d, PdfOptions { output: to_dest, ..Default::default() });
    assert!(!rgb(&s), "no RGB left:\n{}", s.chars().take(2500).collect::<String>());
}

#[test]
fn dotted_stroke_uses_three_weight_pitch_and_corner_fit() {
    use designcraft_doc::{Shape, Stroke, StrokeAlign, StrokeType};
    use designcraft_geom::shapes::{ellipse, line, rectangle};

    // Curved path: uniform 3 * weight pitch (2 pt -> [0 6]0 d, round cap 1 J).
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut oval = Item::new(ItemId(d.alloc()), lid, Shape::Oval, ellipse(Rect::new(50.0, 50.0, 150.0, 150.0)));
    oval.stroke = Stroke { weight: 2.0, kind: StrokeType::Dotted, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), oval, None).unwrap();
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("[0 6]0 d"), "expected 3*weight dotted pitch [0 6]0 d in:\n{s}");
    assert!(s.contains("1 J"), "expected round cap 1 J in:\n{s}");
    assert!(!s.contains("[0 4]0 d"), "unexpected 2*weight pitch in:\n{s}");

    // Straight-edged closed rectangle (100 x 40 pt, 3 pt stroke -> base pitch 9 pt):
    // horizontal edges fit 11 intervals (100/11 ~= 9.0909, nudged slightly down), vertical edges fit 4 intervals (40/4 = 10).
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut box_item = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, rectangle(Rect::new(50.0, 50.0, 150.0, 90.0)));
    box_item.stroke = Stroke { weight: 3.0, kind: StrokeType::Dotted, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), box_item, None).unwrap();
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("[0 9.9999"), "expected corner-fitted vertical pitch [0 9.9999...]0 d in:\n{s}");
    assert!(s.contains("[0 9.0908"), "expected corner-fitted horizontal pitch [0 9.0908...]0 d in:\n{s}");

    // Open 100 pt line at 3 pt weight: pitch is nudged slightly below 100/11 so 11 * pitch <= 100
    // and the end dot is always emitted.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut open_line = Item::new(
        ItemId(d.alloc()),
        lid,
        Shape::GraphicLine,
        line(designcraft_geom::Point::new(50.0, 100.0), designcraft_geom::Point::new(150.0, 100.0)),
    );
    open_line.stroke = Stroke { weight: 3.0, kind: StrokeType::Dotted, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), open_line, None).unwrap();
    let s = uncompressed(&d, PdfOptions::default());
    let pitch_str = s.split("1 J[0 ").nth(1).and_then(|rest| rest.split(']').next()).expect("expected dash array on open dotted line");
    let pitch: f64 = pitch_str.parse().expect("numeric pitch");
    assert!(pitch * 11.0 <= 100.0, "end dot must not be dropped by rounding: 11 * {pitch} > 100");

    // Multi-segment flattened curve (segments < 1.5 * weight): falls back to uniform 3 * weight ([0 9]0 d).
    let mut poly = designcraft_geom::BezPath::new();
    let n = 64;
    let r = 20.0;
    for i in 0..n {
        let a = std::f64::consts::TAU * (i as f64) / (n as f64);
        let p = (100.0 + r * a.cos(), 100.0 + r * a.sin());
        if i == 0 {
            poly.move_to(p);
        } else {
            poly.line_to(p);
        }
    }
    poly.close_path();
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut poly_item = Item::new(ItemId(d.alloc()), lid, Shape::Path, designcraft_geom::PathData::from_bezpath(&poly));
    poly_item.stroke = Stroke { weight: 3.0, kind: StrokeType::Dotted, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), poly_item, None).unwrap();
    let s = uncompressed(&d, PdfOptions::default());
    assert!(s.contains("[0 9]0 d"), "flattened curve should keep uniform [0 9]0 d in:\n{s}");

    // Inside/Outside aligned closed rectangle: skips per-segment corner fit and uses uniform [0 9]0 d.
    for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let mut aligned_box = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, rectangle(Rect::new(50.0, 50.0, 150.0, 90.0)));
        aligned_box.stroke = Stroke { weight: 3.0, kind: StrokeType::Dotted, align, ..Default::default() };
        d.insert_item(SpreadRef::Doc(0), aligned_box, None).unwrap();
        let s = uncompressed(&d, PdfOptions::default());
        assert!(s.contains("[0 9]0 d"), "{align:?} dotted rectangle should use uniform [0 9]0 d in:\n{s}");
    }

    // Long path of ordinary weight, thin long path (570 pt @ 0.01 pt), and non-origin short
    // segment (500..500.8 @ 0.25 pt): endpoint nudge stays within dot radius while n * pitch <= f32 len.
    for (x0, x1, weight) in [(0.0_f64, 1000.0_f64, 3.0_f64), (0.0, 570.0, 0.01), (500.0, 500.8, 0.25)] {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let mut seg = Item::new(
            ItemId(d.alloc()),
            lid,
            Shape::GraphicLine,
            line(designcraft_geom::Point::new(x0, 100.0), designcraft_geom::Point::new(x1, 100.0)),
        );
        seg.stroke = Stroke { weight, kind: StrokeType::Dotted, ..Default::default() };
        d.insert_item(SpreadRef::Doc(0), seg, None).unwrap();
        let s = uncompressed(&d, PdfOptions::default());
        let pitch_str = s.split("1 J[0 ").nth(1).and_then(|rest| rest.split(']').next()).expect("expected dash array on dotted line");
        let pitch: f64 = pitch_str.parse().expect("numeric pitch");
        // The uniform fallback (e.g. past the dash period limit) would pass the checks below
        // without exercising the fitted pitch.
        assert!(pitch as f32 != (3.0 * weight) as f32, "({x0}..{x1}, w={weight}) fell back to uniform pitch {pitch}");
        let drawn_len = f64::from(x1 as f32 - x0 as f32);
        let n = (drawn_len / (3.0 * weight)).round().max(1.0);
        assert!(pitch * n <= drawn_len, "end dot dropped for ({x0}..{x1}, w={weight}): {n} * {pitch} > {drawn_len}");
        assert!(
            drawn_len - pitch * n <= 0.5 * weight,
            "end dot displaced beyond radius for ({x0}..{x1}, w={weight}): {} > {}",
            drawn_len - pitch * n,
            0.5 * weight
        );
    }
}

#[test]
fn dotted_rectangle_paints_the_start_corner_once() {
    use designcraft_doc::{Shape, Stroke, StrokeType};
    use designcraft_geom::shapes::rectangle;
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut item = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, rectangle(Rect::new(50.0, 50.0, 150.0, 90.0)));
    item.stroke = Stroke { weight: 3.0, kind: StrokeType::Dotted, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    let s = uncompressed(&d, PdfOptions::default());

    // Where the dots land: every `pitch` along each `[0 pitch]0 d x0 y0 m x1 y1 l` side.
    let mut dots: Vec<(f64, f64)> = Vec::new();
    for side in s.split("1 J[0 ").skip(1) {
        let (pitch, ops) = side.split_once("]0 d ").expect("dash operator");
        let pitch: f64 = pitch.parse().expect("numeric pitch");
        let v: Vec<f64> = ops.split_whitespace().filter_map(|t| t.parse().ok()).take(4).collect();
        let (dx, dy) = (v[2] - v[0], v[3] - v[1]);
        let len = dx.hypot(dy);
        let mut k = 0.0;
        while k * pitch <= len {
            let t = if len > 0.0 { k * pitch / len } else { 0.0 };
            dots.push((v[0] + dx * t, v[1] + dy * t));
            k += 1.0;
        }
    }
    let at_start = dots.iter().filter(|p| (p.0 - 50.0).hypot(p.1 - 50.0) < 1.5).count();
    assert_eq!(at_start, 1, "start corner must hold exactly one dot, got {dots:?}");
    for (i, a) in dots.iter().enumerate() {
        assert!(dots.iter().skip(i + 1).all(|b| (a.0 - b.0).hypot(a.1 - b.1) > 3.0), "overlapping dots at {a:?} in {dots:?}");
    }
}

#[test]
fn dotted_polyline_with_zero_length_trimmed_segment_does_not_hang_or_emit_zero_pitch() {
    use designcraft_doc::{Shape, Stroke, StrokeType};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut poly = designcraft_geom::BezPath::new();
    poly.move_to((500.0, 100.0));
    poly.line_to((500.0 + 1.0 / 32768.0, 100.0));
    poly.line_to((500.0 + 2.0 / 32768.0, 100.0));
    let mut item = Item::new(ItemId(d.alloc()), lid, Shape::Path, designcraft_geom::PathData::from_bezpath(&poly));
    item.stroke = Stroke { weight: 1.0 / 196608.0, kind: StrokeType::Dotted, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    let s = uncompressed(&d, PdfOptions::default());
    assert!(!s.contains("[0 0]"), "zero dash pitch must never be emitted:\n{s}");
    let strokes: Vec<_> = s
        .split("[0 ")
        .skip(1)
        .filter(|chunk| chunk.split(']').next().is_some_and(|p| p.parse::<f64>().is_ok_and(|v| v > 0.0 && v.is_finite())))
        .collect();
    assert_eq!(strokes.len(), 1, "expected the non-zero-length dotted segment to be stroked in:\n{s}");
    for chunk in strokes {
        let pitch_str = chunk.split(']').next().expect("closing dash bracket");
        assert!(chunk.starts_with(&format!("{pitch_str}]0 d")), "expected dash operator in:\n{s}");
        assert!(chunk.split_whitespace().any(|tok| tok == "S"), "expected stroke operator S in:\n{s}");
    }
}

/// A fill level is a transparency group of its own inside the object, and the stroke is drawn
/// outside it at full opacity.
#[test]
fn a_fill_level_gets_its_own_group_and_the_stroke_stays_opaque() {
    use designcraft_doc::{Shape, Stroke};
    use designcraft_geom::shapes::rectangle;
    let export = |fill_opacity: f32| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, rectangle(Rect::new(72.0, 72.0, 216.0, 216.0)));
        it.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
        it.stroke = Stroke { weight: 6.0, ..Stroke::default() };
        it.levels.fill.opacity = fill_opacity;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..PdfOptions::default() }).expect("export")
    };
    let (solid, half) = (export(1.0), export(0.5));
    let ca = |b: &[u8]| String::from_utf8_lossy(b).matches("/ca ").count();
    assert!(ca(&half[..]) > ca(&solid[..]), "the fill level adds an ExtGState with /ca");
    // Each paint with the opacity it is drawn at: the product of the groups around it.
    let painted = |b: &[u8]| {
        let mut stack = vec![1.0f32];
        let mut out = Vec::new();
        for (op, v) in paint_events(b, true) {
            let top = stack.last().copied().unwrap_or(1.0);
            match op.as_str() {
                "group" => stack.push(top * v),
                "end group" => {
                    stack.pop();
                }
                _ => out.push((op, top)),
            }
        }
        out
    };
    let ops = painted(&half[..]);
    assert!(ops.iter().any(|(op, a)| op == "fill path" && *a < 0.9), "the fill is drawn through its level's opacity: {ops:?}");
    let strokes: Vec<f32> = ops.iter().filter(|(op, _)| op == "stroke path").map(|(_, a)| *a).collect();
    assert!(!strokes.is_empty() && strokes.iter().all(|a| *a > 0.999), "the stroke stays opaque: {ops:?}");
}

/// A document's own swatch can have the name Text As Black would give its own: art and text in it print as in a swatch of
/// any other name.
#[test]
fn text_black_spares_a_swatch_of_its_name() {
    let export = |name: &str, black: bool| {
        let mut d = doc_with_text("Link");
        d.swatches.push(Swatch::color(name, Color::rgb(0.1, 0.2, 0.9)));
        for style in &mut d.styles_mut().paragraph {
            style.chars.fill = Some(name.into());
        }
        add_box(&mut d, Rect::new(36.0, 400.0, 136.0, 500.0), name);
        let text_black = black.then_some(Color::cmyk(0.0, 0.0, 0.0, 1.0));
        uncompressed(&d, PdfOptions { text_black, created: Some(0), ..Default::default() })
    };
    let own = export("\u{1}Text As Black", true);
    assert_eq!(own, export("Blue", true));
    assert_ne!(own, export("Blue", false), "the text turns black");
}

/// Text As Black draws coloured and gradient text in black, and leaves [Paper] text, white text
/// and everything that isn't text.
#[test]
fn text_black_changes_only_visible_text() {
    let blue = Color::rgb(0.1, 0.2, 0.9);
    let black = Color::cmyk(0.0, 0.0, 0.0, 1.0);
    let doc = |swatch: &str| {
        let mut d = doc_with_text("Link");
        d.swatches.push(Swatch::color("Blue", blue));
        d.swatches.push(Swatch::color("White", Color::rgb(1.0, 1.0, 1.0)));
        let mut gradient = designcraft_color::Gradient::default();
        gradient.stops[1].color = blue;
        d.swatches.push(Swatch { name: "Fade".into(), value: SwatchValue::Gradient { gradient }, locked: false, named: true, hidden: false });
        for style in &mut d.styles_mut().paragraph {
            style.chars.fill = Some(swatch.into());
        }
        d
    };
    let export = |d: &Document, text_black| {
        let opts = PdfOptions { text_black, created: Some(0), ..Default::default() };
        uncompressed(d, opts)
    };
    for swatch in ["Blue", "Fade"] {
        let d = doc(swatch);
        assert_ne!(export(&d, Some(black)), export(&d, None), "{swatch} text changes");
        // As text set in a plain 100% K swatch, which knocks out as this one does.
        let mut plain = doc("K");
        plain.swatches.push(Swatch::color("K", black));
        assert_eq!(export(&d, Some(black)), export(&plain, None), "{swatch} text is black");
    }
    for swatch in ["White", designcraft_color::swatch::PAPER, designcraft_color::swatch::NONE] {
        let d = doc(swatch);
        assert_eq!(export(&d, Some(black)), export(&d, None), "{swatch} text stays");
    }
    // The art keeps its colour, and the black isn't converted into the destination.
    let mut d = doc("Blue");
    add_box(&mut d, Rect::new(36.0, 400.0, 136.0, 500.0), "Blue");
    let output = convert(ColorConversion::Destination, Some(designcraft_color::cms::GENERIC_CMYK));
    let s = uncompressed(&d, PdfOptions { text_black: Some(black), output, ..Default::default() });
    assert!(s.contains("0 0 0 1 k"), "text in K alone");
    let boxed = uncompressed(&d, PdfOptions { text_black: Some(black), ..Default::default() });
    assert!(boxed.contains(" rg"), "the box is still RGB");
}

/// Into sRGB from another RGB working space, Convert to Destination converts RGB numbers and
/// Preserve Numbers keeps them; CMYK becomes RGB with either.
#[test]
fn rgb_numbers_convert_or_stay_into_srgb() {
    let mut d = doc_with_text("");
    d.swatches.push(Swatch::color("Green", Color::rgb(0.2, 0.8, 0.4)));
    add_box(&mut d, Rect::new(36.0, 36.0, 136.0, 136.0), "Green");
    let adobe = designcraft_color::cms::ColorSettings { rgb: designcraft_color::cms::ADOBE_RGB.into(), ..Default::default() };
    let cms = designcraft_color::cms::Cms::new(&adobe).unwrap();
    let export = |d: &Document, conversion| {
        let opts = PdfOptions { output: convert(conversion, Some(designcraft_color::cms::SRGB)), ..Default::default() };
        crate::export::export_pdf_with_cms(d, &Cache::new(), &opts, &cms).unwrap().bytes
    };
    let fills = |conversion| crate::x1a_tests::rgb_fills(&export(&d, conversion));
    let own = fills(ColorConversion::None);
    assert_eq!(own.len(), 1, "the box is the page's one RGB fill: {own:?}");
    assert_eq!(fills(ColorConversion::PreserveNumbers), own, "the numbers stay");
    let converted = fills(ColorConversion::Destination);
    assert_eq!(converted.len(), 1);
    assert_ne!(converted, own, "the numbers convert");
    d.swatches.push(Swatch::color("Ink", Color::cmyk(0.6, 0.3, 0.1, 0.05)));
    add_box(&mut d, Rect::new(200.0, 36.0, 300.0, 136.0), "Ink");
    assert!(!crate::default_cmyk::uses_device_cmyk(&export(&d, ColorConversion::PreserveNumbers)).unwrap());
}
