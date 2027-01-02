use super::*;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Fill, ParaFormat};

#[test]
fn eps_source_decodes_like_its_preview() {
    let source = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 20 10\n%%EOF\n";
    let mut tiff = Vec::new();
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 128])))
        .write_to(&mut std::io::Cursor::new(&mut tiff), image::ImageFormat::Tiff)
        .unwrap();
    let mut dos = vec![0xC5, 0xD0, 0xD3, 0xC6];
    for value in [30usize, source.len(), 0, 0, 30 + source.len(), tiff.len()] {
        dos.extend((value as u32).to_le_bytes());
    }
    dos.extend([0xFF, 0xFF]);
    dos.extend_from_slice(source);
    dos.extend_from_slice(&tiff);
    for source in [source.as_slice(), dos.as_slice()] {
        let proxy = designcraft_images::eps_proxy(source).unwrap().0;
        let actual = decode_pixmap(source).unwrap();
        let expected = decode_pixmap(&proxy).unwrap();
        assert_eq!((actual.width(), actual.height()), (expected.width(), expected.height()));
        assert_eq!(actual.data(), expected.data());
        assert_eq!(image_size(source), image_size(&proxy));
        assert_eq!(image_mime(source), "application/postscript");
    }
    let corrupt = b"%!PS-Adobe-3.0 EPSF-3.0\nno bounding box\n";
    assert!(decode_pixmap(corrupt).is_none());
    assert!(image_size(corrupt).is_none());
}

#[test]
fn decoded_images_are_premultiplied_for_every_alpha() {
    // Column x holds colour value x, row y holds alpha y.
    let img = image::RgbaImage::from_fn(256, 256, |x, y| image::Rgba([x as u8, 255 - x as u8, (x / 2) as u8, y as u8]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img.clone()).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let pm = decode_pixmap(&png).unwrap();
    assert_eq!((pm.width(), pm.height()), (256, 256));
    for (p, q) in img.pixels().zip(pm.data()) {
        let m = |c: u8| ((c as u16 * p[3] as u16 + 127) / 255) as u8;
        assert_eq!([q.r, q.g, q.b, q.a], [m(p[0]), m(p[1]), m(p[2]), p[3]], "{p:?}");
    }
}

#[test]
fn premultiplied_pixels_reuse_the_decoded_buffer() {
    use vello_cpu::color::PremulRgba8;
    let expected =
        [PremulRgba8 { r: 10, g: 20, b: 30, a: 255 }, PremulRgba8 { r: 100, g: 50, b: 25, a: 128 }, PremulRgba8 { r: 0, g: 0, b: 0, a: 0 }];
    let px = vec![10, 20, 30, 255, 200, 100, 50, 128, 1, 2, 3, 0];
    let ptr = px.as_ptr() as usize;
    let out = decode::premultiply(px);
    assert_eq!(out.as_ptr() as usize, ptr);
    assert_eq!(out, expected);
    // A capacity that is not a whole number of pixels is copied.
    let mut px = Vec::with_capacity(13);
    px.extend([10, 20, 30, 255, 200, 100, 50, 128, 1, 2, 3, 0]);
    assert_eq!(decode::premultiply(px), expected);
}

#[test]
fn footnote_vector_objects_are_painted() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape, SpreadRef};
    let mut d = Document::new(&NewDocument::default());
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 20.0, 300.0, 300.0), d.default_layer(), "Body", ParaFormat::default()).unwrap();
    let mut item =
        Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 12.0, 12.0)));
    item.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    // Open contours with a fill are implicitly closed for painting. A single
    // open contour must not hide the whole compound glyph.
    item.path.subpaths[0].closed = false;
    let story = d.story_mut(sid).unwrap();
    story.insert_note(4, "", ParaFormat::default());
    Arc::make_mut(&mut story.notes[0]).text.insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
    let cache = Cache::new();
    let cs = cache.get(&d, sid, None);
    let note = &cs.frames[0].notes[0];
    let object = &note.text.frames[0].objects[0];
    let centre = note.origin + object.origin.to_vec2() + designcraft_geom::Vec2::new(6.0, 6.0);
    let image = Renderer::new().render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let pixel = image.pixel(centre.x as u32, centre.y as u32);
    assert!(pixel[0] < 80 && pixel[1] < 80 && pixel[2] < 80, "{pixel:?}");
}

/// `Rendered` has public fields: a buffer that doesn't match the stated size used to panic
/// in `to_png`.
/// A canvas 65535 pixels wide (any render wider than that was clamped to it) panicked inside
/// vello_cpu when it snapped the width up to its tiles; a huge page export now declines.
#[test]
fn very_wide_renders_do_not_panic() {
    let doc = Document::new(&NewDocument::default());
    let cache = Cache::new();
    let mut r = Renderer::new();
    let img = r.render(&doc, &cache, &[], (70_000, 4), Affine::IDENTITY, &RenderOptions::default());
    assert_eq!(img.width, MAX_SIDE);
    let page = [Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }];
    let opts = RenderOptions { background: Some([255, 255, 255, 255]), ..Default::default() };
    let img = r.render(&doc, &cache, &page, (70_000, 64), Affine::scale(120.0), &opts);
    assert_eq!(img.width, MAX_SIDE);
    assert!(r.render_page(&doc, &cache, 0, 500.0, true, &RenderOptions::default()).is_none());
}

#[test]
fn to_png_survives_a_mismatched_buffer() {
    let short = Rendered { width: 4, height: 4, pixels: vec![255; 10] };
    let png = short.to_png();
    assert_eq!(image::load_from_memory(&png).map(|i| (i.width(), i.height())).ok(), Some((4, 4)));
    assert!(Rendered { width: 0, height: 0, pixels: vec![] }.to_png().len() < 1024);
}

/// Page PNG export must not leave a 1px fringe: `(width×scale).round()` can disagree with
/// `scale` so the page edge lands between pixels and AA blends into transparent void (a grey line).
#[test]
fn page_png_export_has_no_edge_fringe_on_fractional_page_sizes() {
    let mm = 72.0 / 25.4;
    // A4 in mm → non-integer points; at scale 2 the rounded pixel size ≠ width*scale.
    let mut d = Document::new(&NewDocument { width: 210.0 * mm, height: 297.0 * mm, facing_pages: false, ..Default::default() });
    let page = d.spreads[0].pages[0].bounds();
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut box_ = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(page));
    box_.fill = Fill::swatch("C=0 M=100 Y=0 K=0");
    d.insert_item(SpreadRef::Doc(0), box_, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 2.0, false, &RenderOptions::default()).unwrap();
    let ink = |p: [u8; 4]| p[0] > 180 && p[1] < 80 && p[2] > 100;
    let center = img.pixel(img.width / 2, img.height / 2);
    let matches_center = |p: [u8; 4]| p[3] == 255 && p[..3].iter().zip(center[..3].iter()).all(|(a, b)| a.abs_diff(*b) <= 4);
    // Interior and every border pixel must be solid ink — not a light AA fringe against void.
    for (x, y) in [
        (0, 0),
        (img.width - 1, 0),
        (0, img.height - 1),
        (img.width - 1, img.height - 1),
        (img.width / 2, 0),
        (img.width / 2, img.height - 1),
        (0, img.height / 2),
        (img.width - 1, img.height / 2),
        (img.width / 2, img.height / 2),
    ] {
        let p = img.pixel(x, y);
        assert!(ink(p) && matches_center(p), "fringe at ({x},{y}): {p:?} size={}×{}", img.width, img.height);
    }
}

#[test]
fn to_png_parity_color_alpha_no_icc_no_phys_and_zero_guard() {
    let rendered = Rendered {
        width: 2,
        height: 2,
        pixels: vec![
            128, 64, 0, 128, // premultiplied half-alpha -> straight [255, 128, 0, 128]
            10, 20, 30, 255, // opaque
            0, 0, 0, 0, // transparent
            255, 0, 0, 255, // opaque red
        ],
    };
    let png = rendered.to_png();
    let decoded = craft_image_codecs::decode(&png).expect("valid PNG");
    assert_eq!(decoded.dimensions(), (2, 2));
    assert_eq!(decoded.layout(), craft_image_codecs::ChannelLayout::Rgba);
    assert_eq!(decoded.sample_type(), craft_image_codecs::SampleType::U8);
    assert_eq!(decoded.icc, None);
    assert_eq!(decoded.meta.dpi, None);
    assert_eq!(designcraft_images::raster_resolution(&png), None);
    assert_eq!(decoded.data(), &[255, 128, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0, 255, 0, 0, 255]);

    assert!(Rendered { width: 0, height: 0, pixels: vec![] }.to_png().is_empty());
    assert!(Rendered { width: 0, height: 4, pixels: vec![] }.to_png().is_empty());
    assert!(Rendered { width: 4, height: 0, pixels: vec![] }.to_png().is_empty());
}

#[test]
fn to_jpeg_parity_white_backdrop_quality_no_icc_no_density_and_guards() {
    let rendered = Rendered {
        width: 2,
        height: 2,
        pixels: vec![
            128, 0, 0, 128, // premultiplied half-alpha red over white -> ~[255, 127, 127]
            0, 0, 0, 0, // transparent -> white [255, 255, 255]
            10, 20, 30, 255, // opaque dark
            0, 255, 0, 255, // opaque green
        ],
    };
    let jpeg = rendered.to_jpeg(95);
    let decoded = craft_image_codecs::decode(&jpeg).expect("valid JPEG");
    assert_eq!(decoded.dimensions(), (2, 2));
    assert_eq!(decoded.layout(), craft_image_codecs::ChannelLayout::Rgb);
    assert_eq!(decoded.sample_type(), craft_image_codecs::SampleType::U8);
    assert_eq!(decoded.icc, None);
    assert_eq!(decoded.meta.dpi, None);
    assert_eq!(designcraft_images::raster_resolution(&jpeg), None);

    // Quality clamping (0 -> 1, 200 -> 100) produces valid JPEGs and respects quality ordering.
    let low = rendered.to_jpeg(0);
    let high = rendered.to_jpeg(200);
    assert_eq!(craft_image_codecs::decode(&low).expect("clamped low").dimensions(), (2, 2));
    assert_eq!(craft_image_codecs::decode(&high).expect("clamped high").dimensions(), (2, 2));

    // Mismatched short buffer survives like to_png, and zero dimensions return empty.
    let short = Rendered { width: 4, height: 4, pixels: vec![255; 10] }.to_jpeg(90);
    assert_eq!(craft_image_codecs::decode(&short).expect("short buffer").dimensions(), (4, 4));
    assert!(Rendered { width: 0, height: 0, pixels: vec![] }.to_jpeg(90).is_empty());
    assert!(Rendered { width: 0, height: 4, pixels: vec![] }.to_jpeg(90).is_empty());
    assert!(Rendered { width: 4, height: 0, pixels: vec![] }.to_jpeg(90).is_empty());
}

#[test]
fn proof_view_simulates_the_target() {
    use designcraft_color::cms::{ProofSetup, ProofTarget};
    let red = |a: u8| Rendered { width: 1, height: 1, pixels: vec![a, 0, 0, a] };
    let mut img = red(255);
    proof_view(&mut img, &ProofSetup { target: ProofTarget::Protanopia, ..Default::default() });
    assert!(img.pixels[1] > 40, "protanopia turns pure red olive: {:?}", img.pixels);
    let mut img = red(255);
    proof_view(&mut img, &ProofSetup { target: ProofTarget::MonitorRgb, ..Default::default() });
    assert!(img.pixels[0] > 245 && img.pixels[1] < 10, "monitor RGB is no simulation: {:?}", img.pixels);
    // Transparent pixels stay transparent; premultiplication is kept.
    let mut img = Rendered { width: 2, height: 1, pixels: vec![0, 0, 0, 0, 100, 0, 0, 128] };
    proof_view(&mut img, &ProofSetup { target: ProofTarget::WorkingCmyk, ..Default::default() });
    assert_eq!(&img.pixels[..4], &[0, 0, 0, 0]);
    assert!(img.pixels[4] <= 128 && img.pixels[7] == 128);
}

#[test]
fn renders_page_with_text_and_fill() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 576.0, 300.0), lid, "Hello DesignCraft", ParaFormat::default()).unwrap();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut box_ = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(36.0, 400.0, 136.0, 500.0)));
    box_.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
    d.insert_item(SpreadRef::Doc(0), box_, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    assert_eq!((img.width, img.height), (612, 792));
    // Paper is white, the box is cyan-ish, text drew some dark pixels.
    assert_eq!(img.pixel(300, 700), [255, 255, 255, 255]);
    let c = img.pixel(80, 450);
    assert!(c[0] < 80 && c[2] > 150, "{c:?}");
    let dark = (36..300).flat_map(|x| (36..60).map(move |y| (x, y))).filter(|&(x, y)| img.pixel(x, y)[0] < 100).count();
    assert!(dark > 50, "text pixels: {dark}");
    let _ = fid;
    assert!(r.stats.glyphs >= 15);
}

/// A greeked line occupies the whole composed text span, not just its first glyph in reading order.
#[test]
fn greeked_lines_span_the_text_in_both_directions() {
    use designcraft_doc::{Align, ParaAttrs, TextDirection};
    let scale = 0.5;
    for (text, direction, align) in
        [("abcdefghijklm", TextDirection::LeftToRight, Align::Left), ("אבגדהוזחטיכלמ", TextDirection::RightToLeft, Align::Right)]
    {
        let mut d = Document::new(&NewDocument::default());
        let para = ParaAttrs { direction: Some(direction), align: Some(align), ..Default::default() };
        let (_, sid) = d
            .add_text_frame(
                SpreadRef::Doc(0),
                Rect::new(36.0, 36.0, 576.0, 200.0),
                d.default_layer(),
                text,
                ParaFormat { para, ..Default::default() },
            )
            .unwrap();
        let cache = Cache::new();
        let cs = cache.get(&d, sid, None);
        let line = &cs.frames[0].lines[0];
        let left = line.glyphs.iter().map(|g| g.x).fold(f64::INFINITY, f64::min);
        let span = (line.end_x - left) * scale;
        assert!(span > 12.0, "{direction:?}: the fixture needs a visible line");
        let opts = RenderOptions { greek_below_px: 100.0, ..Default::default() };
        let img = Renderer::new().render_page(&d, &cache, 0, scale, false, &opts).unwrap();
        let ink_columns = (0..img.width).filter(|&x| (0..img.height).any(|y| img.pixel(x, y)[0] < 245)).count() as f64;
        assert!(ink_columns >= span * 0.8 && ink_columns <= span * 1.2, "{direction:?}: {ink_columns} px of a {span} px line");
    }
}

/// An inside-aligned stroke is the stroke of the path inset by half its weight: a band from the
/// edge inwards, its rounded corners concentric with the frame's.
#[test]
fn inside_strokes_are_inset_by_half_the_weight() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 300.0, 300.0)));
    it.stroke = designcraft_doc::Stroke {
        swatch: designcraft_color::swatch::BLACK.into(),
        weight: 10.0,
        align: designcraft_doc::StrokeAlign::Inside,
        ..Default::default()
    };
    it.corners = designcraft_geom::corners::CornerOptions::uniform(designcraft_geom::corners::CornerShape::Rounded, 20.0);
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let ink = |x: u32, y: u32| img.pixel(x, y)[0] < 64;
    let paper = |x: u32, y: u32| img.pixel(x, y)[0] > 192;
    // Straight edges: ink from the edge to 10 pt inside, nothing outside.
    assert!(paper(97, 200) && ink(101, 200) && ink(108, 200) && paper(112, 200));
    assert!(ink(298, 200) && paper(302, 200) && paper(288, 200));
    // Rounded corner centred at (120, 120): ink between radii 10 and 20, paper outside the arc
    // and inside the band.
    assert!(paper(103, 103) && ink(108, 108) && paper(114, 114));
}

#[test]
fn arrowheads_draw_at_line_ends() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let path = designcraft_geom::shapes::line(designcraft_geom::Point::new(100.0, 400.0), designcraft_geom::Point::new(400.0, 400.0));
    let mut line = Item::new(id, lid, designcraft_doc::Shape::GraphicLine, path);
    line.stroke = designcraft_doc::Stroke {
        swatch: designcraft_color::swatch::BLACK.into(),
        weight: 2.0,
        end: designcraft_doc::Arrowhead::TriangleWide,
        ..Default::default()
    };
    d.insert_item(SpreadRef::Doc(0), line, None).unwrap();
    // A dashed line with a gap colour: the gaps are painted.
    let id = designcraft_doc::ItemId(d.alloc());
    let path = designcraft_geom::shapes::line(designcraft_geom::Point::new(100.0, 500.0), designcraft_geom::Point::new(400.0, 500.0));
    let mut dashed = Item::new(id, lid, designcraft_doc::Shape::GraphicLine, path);
    dashed.stroke = designcraft_doc::Stroke {
        swatch: designcraft_color::swatch::BLACK.into(),
        weight: 4.0,
        kind: designcraft_doc::StrokeType::Dashed { pattern: vec![12.0, 4.0] },
        gap_swatch: "C=100 M=0 Y=0 K=0".into(),
        ..Default::default()
    };
    d.insert_item(SpreadRef::Doc(0), dashed, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    // The head is 6.4 × weight wide: ink 4 pt above the line near the tip, none at the start.
    assert!(img.pixel(393, 396)[0] < 128, "{:?}", img.pixel(393, 396));
    assert_eq!(img.pixel(105, 396), [255, 255, 255, 255]);
    // Nothing past the tip.
    assert_eq!(img.pixel(403, 400), [255, 255, 255, 255]);
    let (dash, gap) = (img.pixel(106, 500), img.pixel(114, 500));
    assert!(dash[0] < 80 && dash[2] < 80, "dash {dash:?}");
    assert!(gap[0] < 80 && gap[2] > 150, "gap {gap:?}");
}

#[test]
fn overprint_preview_mixes_inks() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    for (sw, op) in [("C=0 M=0 Y=100 K=0", false), ("C=0 M=100 Y=0 K=0", true)] {
        let id = designcraft_doc::ItemId(d.alloc());
        let mut it =
            Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
        it.fill = Fill { overprint: op, ..Fill::swatch(sw) };
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let px = |on: bool, r: &mut Renderer| {
        r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions { overprint_preview: on, ..Default::default() }).unwrap().pixel(150, 150)
    };
    let off = px(false, &mut r);
    let on = px(true, &mut r);
    assert!(off[2] > 100, "magenta knocks out: {off:?}");
    assert!(on[2] < 60 && on[0] > 180, "magenta over yellow → red: {on:?}");
}

#[test]
fn cmyk_blend_space_shows_transparent_spreads_in_cmyk() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(designcraft_color::swatch::Swatch::color("Green", designcraft_color::Color::rgb8(0, 255, 0)));
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
    it.fill = Fill::swatch("Green");
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let px = |d: &Document, r: &mut Renderer| {
        r.render_page(d, &cache, 0, 1.0, false, &RenderOptions { blend_space_view: true, ..Default::default() }).unwrap().pixel(150, 150)
    };
    // No transparency on the spread: shown as is.
    assert_eq!(px(&d, &mut r)[1], 255);
    // With transparency in a CMYK blend space the bright green leaves the RGB gamut's edge.
    d.item_mut(id).unwrap().opacity = 0.99;
    let cmyk = px(&d, &mut r);
    assert!(cmyk[0] > 20 || cmyk[1] < 240, "{cmyk:?}");
    d.settings.blend_space = designcraft_doc::BlendSpace::Rgb;
    let rgb = px(&d, &mut r);
    assert!(rgb[1] > 245 && rgb[0] < 10, "{rgb:?}");
}

#[test]
fn blend_modes_blend_in_cmyk_on_screen_in_a_cmyk_blend_space() {
    // A lilac (RGB) rectangle, and a 100% K one over its lower half and the paper below it,
    // in Color Dodge: in CMYK the black clears the lilac's inks (white), over the paper it
    // shows as it is; in RGB, dodging with black changes nothing.
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(designcraft_color::swatch::Swatch::color("Lilac", designcraft_color::Color::rgb8(171, 154, 227)));
    let lid = d.default_layer();
    let rect = |d: &mut Document, r: Rect, fill: &str| {
        let id = designcraft_doc::ItemId(d.alloc());
        let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        it.fill = Fill::swatch(fill);
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        id
    };
    rect(&mut d, Rect::new(100.0, 100.0, 300.0, 200.0), "Lilac");
    let black = rect(&mut d, Rect::new(150.0, 150.0, 250.0, 250.0), designcraft_color::swatch::BLACK);
    d.item_mut(black).unwrap().blend = DcBlend::ColorDodge;
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let px = |d: &Document, r: &mut Renderer, x: u32, y: u32| {
        r.render_page(d, &cache, 0, 1.0, false, &RenderOptions { blend_space_view: true, ..Default::default() }).unwrap().pixel(x, y)
    };
    let over_lilac = px(&d, &mut r, 200, 175);
    assert!(over_lilac[..3].iter().all(|v| *v > 235), "dodged to white: {over_lilac:?}");
    let over_paper = px(&d, &mut r, 200, 225);
    assert!(over_paper[..3].iter().all(|v| *v < 90), "black as it is: {over_paper:?}");
    let lilac = px(&d, &mut r, 120, 150);
    assert!(lilac[2] > lilac[1] + 25, "the lilac beside it: {lilac:?}");
    // Inside a group, the group's blend mode.
    let g = designcraft_doc::ItemId(d.alloc());
    let it = d.remove_item(black).unwrap();
    let mut grp = Item::new(g, lid, designcraft_doc::Shape::Group, Default::default());
    let mut inner = (*it).clone();
    inner.blend = DcBlend::Normal;
    grp.content = Content::Group { items: vec![Arc::new(inner)] };
    grp.blend = DcBlend::ColorDodge;
    d.insert_item(SpreadRef::Doc(0), grp, None).unwrap();
    let grouped = px(&d, &mut r, 200, 175);
    assert!(grouped[..3].iter().all(|v| *v > 235), "{grouped:?}");
    // An RGB blend space: still lilac under the black (lightened a little: [Black] shows as a
    // dark grey in RGB).
    d.settings.blend_space = designcraft_doc::BlendSpace::Rgb;
    let rgb = px(&d, &mut r, 200, 175);
    assert!(rgb[2] > rgb[1] + 25 && rgb[1] < 220, "{rgb:?}");
}

#[test]
fn knockout_group_hides_its_own_objects() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut kids = Vec::new();
    for (sw, x) in [("C=0 M=0 Y=100 K=0", 100.0), ("C=0 M=100 Y=0 K=0", 150.0)] {
        let id = designcraft_doc::ItemId(d.alloc());
        let mut it =
            Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(x, 100.0, x + 100.0, 200.0)));
        it.fill = Fill::swatch(sw);
        it.opacity = 0.5;
        kids.push(std::sync::Arc::new(it));
    }
    let gid = designcraft_doc::ItemId(d.alloc());
    let mut g = Item::new(gid, lid, designcraft_doc::Shape::Group, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 250.0, 200.0)));
    g.content = designcraft_doc::Content::Group { items: kids };
    d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let overlap = |d: &Document, r: &mut Renderer| r.render_page(d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap().pixel(175, 150);
    let plain = overlap(&d, &mut r);
    d.item_mut(gid).unwrap().knockout = true;
    let ko = overlap(&d, &mut r);
    let magenta_only = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap().pixel(225, 150);
    assert_ne!(plain, ko, "{plain:?} {ko:?}");
    for c in 0..3 {
        assert!((ko[c] as i32 - magenta_only[c] as i32).abs() <= 3, "the overlap shows magenta alone: {ko:?} vs {magenta_only:?}");
    }
}

#[test]
fn black_overprints_only_with_the_preference() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    for (sw, r) in
        [("C=100 M=0 Y=0 K=0", Rect::new(100.0, 100.0, 200.0, 200.0)), (designcraft_color::swatch::BLACK, Rect::new(150.0, 100.0, 250.0, 200.0))]
    {
        let id = designcraft_doc::ItemId(d.alloc());
        let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        it.fill = Fill::swatch(sw);
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let o = RenderOptions { overprint_preview: true, ..Default::default() };
    let on = r.render_page(&d, &cache, 0, 1.0, false, &o).unwrap().pixel(175, 150);
    let alone = r.render_page(&d, &cache, 0, 1.0, false, &o).unwrap().pixel(225, 150);
    d.settings.overprint_black = false;
    let off = r.render_page(&d, &cache, 0, 1.0, false, &o).unwrap().pixel(175, 150);
    assert_eq!(off, alone, "knocks out: black alone");
    assert_ne!(on, alone, "overprints: the cyan shows through");
}

#[test]
fn appearance_of_black_on_screen() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
    it.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let px = |rich: bool, r: &mut Renderer| {
        r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions { rich_black: rich, ..Default::default() }).unwrap().pixel(150, 150)
    };
    assert!(px(false, &mut r)[0] > 20, "accurate: a dark grey");
    assert_eq!(px(true, &mut r)[..3], [0, 0, 0]);
}

#[test]
fn display_performance_fast_draws_grey_boxes() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    // A 4×4 red PNG placed at 100,100 (100×100 pt).
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let aid = designcraft_doc::AssetId(d.alloc());
    d.assets.insert(
        aid,
        Arc::new(designcraft_doc::Asset {
            id: aid,
            name: "red.png".into(),
            mime: "image/png".into(),
            data: designcraft_doc::AssetData::embedded(png),
            pixels: Some((4, 4)),
            ..Default::default()
        }),
    );
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: aid,
        size: (100.0, 100.0),
        xf: Affine::translate((100.0, 100.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let px = |q: DisplayQuality, r: &mut Renderer| {
        r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions { quality: q, ..Default::default() }).unwrap().pixel(150, 150)
    };
    assert_eq!(px(DisplayQuality::High, &mut r)[..3], [255, 0, 0]);
    assert_eq!(px(DisplayQuality::Typical, &mut r)[..3], [255, 0, 0]);
    assert_eq!(px(DisplayQuality::Fast, &mut r)[..3], [178, 178, 178]);
}

#[test]
fn clipping_path_hides_the_image_outside_it() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let aid = designcraft_doc::AssetId(d.alloc());
    d.assets.insert(
        aid,
        Arc::new(designcraft_doc::Asset {
            page: 0,
            id: aid,
            name: "red.png".into(),
            mime: "image/png".into(),
            link: None,
            data: designcraft_doc::AssetData::embedded(png),
            pixels: Some((4, 4)),
            ..Default::default()
        }),
    );
    // A 100 pt image at 100,100 clipped by a triangle with its apex at the top middle.
    let triangle = designcraft_geom::PathData::single(designcraft_geom::path::SubPath::polyline(
        &[designcraft_geom::Point::new(0.0, 100.0), designcraft_geom::Point::new(50.0, 0.0), designcraft_geom::Point::new(100.0, 100.0)],
        true,
    ));
    let mut clip = designcraft_doc::ClippingPath::new(designcraft_doc::ClippingKind::PhotoshopPath, triangle);
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: aid,
        size: (100.0, 100.0),
        xf: Affine::translate((100.0, 100.0)),
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        clip: Some(Arc::new(clip.clone())),
        fill: Default::default(),
        color: None,
    });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let page = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    assert_eq!(page.pixel(150, 170)[..3], [255, 0, 0], "inside the triangle");
    assert_eq!(page.pixel(110, 110)[..3], [255, 255, 255], "inside the frame, outside the triangle: paper");
    // Inverted: the corners show and the triangle is paper.
    clip.invert = true;
    if let Some(designcraft_doc::Content::Graphic(g)) = d.item_mut(id).map(|it| &mut it.content) {
        g.clip = Some(Arc::new(clip));
    }
    let cache = Cache::new();
    let page = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    assert_eq!(page.pixel(150, 170)[..3], [255, 255, 255]);
    assert_eq!(page.pixel(110, 110)[..3], [255, 0, 0]);
}

#[test]
fn missing_fonts_are_highlighted_on_screen_only() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 100.0), lid, "Missing font", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..12, |f| f.over.font_family = Some("No Such Family".into()));
    let cache = Cache::new();
    let cs = cache.get(&d, sid, None);
    assert!(cs.styles.iter().any(|s| s.missing_font));
    let l = &cs.frames[0].lines[0];
    // A point inside the line box but between glyph strokes: the space after "Missing".
    let g = l.glyphs.iter().find(|g| g.byte == 7).unwrap();
    let (x, y) = ((g.x + g.adv / 2.0) as u32, (l.baseline - l.ascent * 0.5) as u32);
    let mut r = Renderer::new();
    r.threads = 0;
    let plain = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let shown = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions { highlight_missing_fonts: true, ..Default::default() }).unwrap();
    assert_eq!(plain.pixel(x, y)[1], 255, "no highlight in output");
    let p = shown.pixel(x, y);
    assert!(p[0] > 240 && p[1] < 200, "pink on screen: {p:?}");
}

#[test]
fn table_edges_paint_gap_colour_between_dashes_and_stripes() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(1, 1, 1, 0, 0, 200.0);
    t.rows[0].height = 60.0;
    t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    let gap = |kind| designcraft_doc::CellStroke { weight: 8.0, kind, gap_color: "C=100 M=0 Y=0 K=0".into(), ..Default::default() };
    let cell = t.cell_mut(0, 0).unwrap();
    cell.strokes[0] = gap(designcraft_doc::StrokeType::Dashed { pattern: vec![12.0, 6.0] });
    cell.strokes[2] = gap(designcraft_doc::StrokeType::ThickThin);
    cell.border_overrides = [true; 4];
    cell.stroke_defined = [true; 4];
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cache = Cache::new();
    let rect = cache.get(&d, sid, None).frames[0].tables[0].cell(0, 0).unwrap().rect;
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let ink = |p: [u8; 4]| p[0] < 80 && p[2] < 80;
    let cyan = |p: [u8; 4]| p[0] < 80 && p[2] > 150;
    let y = rect.y0.round() as u32;
    let (dash, space) = (img.pixel((rect.x0 + 6.0) as u32, y), img.pixel((rect.x0 + 15.0) as u32, y));
    assert!(ink(dash), "dash {dash:?}");
    assert!(cyan(space), "gap {space:?}");
    let column: Vec<_> = (rect.y1 as u32 - 5..=rect.y1 as u32 + 5).map(|y| img.pixel(rect.center().x as u32, y)).collect();
    assert!(column.iter().any(|p| ink(*p)) && column.iter().any(|p| cyan(*p)), "stripes and gap: {column:?}");
}

#[test]
fn cell_diagonal_lines_draw_in_front_of_or_behind_the_cell_text() {
    let render = |lines, in_front| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "", ParaFormat::default()).unwrap();
        let mut t = designcraft_doc::Table::new(1, 1, 1, 0, 0, 200.0);
        t.rows[0].height = 60.0;
        t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
        let cell = t.cell_mut(0, 0).unwrap();
        cell.text.insert(0, "WWWWWWWWWWWWWWWWWWWW");
        cell.text.format_chars(0..20, |f| f.over.size = Some(30.0));
        let stroke = designcraft_doc::CellStroke { weight: 6.0, color: "C=100 M=0 Y=0 K=0".into(), ..Default::default() };
        cell.diagonal = designcraft_doc::CellDiagonal { lines, stroke, in_front };
        d.story_mut(sid).unwrap().insert_table(0, t);
        let cache = Cache::new();
        let rect = cache.get(&d, sid, None).frames[0].tables[0].cell(0, 0).unwrap().rect;
        let mut r = Renderer::new();
        r.threads = 0;
        let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
        let cyan = |p: [u8; 4]| p[0] < 80 && p[2] > 150;
        let inside = |x: f64, y: f64| x > rect.x0 + 4.0 && x < rect.x1 - 4.0 && y > rect.y0 + 4.0 && y < rect.y1 - 4.0;
        let count = |a: (f64, f64), b: (f64, f64)| {
            (0..=200)
                .map(|i| (a.0 + (b.0 - a.0) * i as f64 / 200.0, a.1 + (b.1 - a.1) * i as f64 / 200.0))
                .filter(|&(x, y)| inside(x, y) && cyan(img.pixel(x as u32, y as u32)))
                .count()
        };
        let down = count((rect.x0, rect.y0), (rect.x1, rect.y1));
        let up = count((rect.x1, rect.y0), (rect.x0, rect.y1));
        // Just past the corner, outside the cell.
        let outside = img.pixel((rect.x1 + 2.0) as u32, (rect.y1 + 2.0) as u32);
        (down, up, cyan(outside))
    };
    use designcraft_doc::DiagonalLines;
    assert_eq!(render(DiagonalLines::None, true), (0, 0, false));
    let (down, up, outside) = render(DiagonalLines::Crossed, true);
    assert!(down > 150 && up > 150 && !outside, "crossed: {down} {up} {outside}");
    let (down, up, _) = render(DiagonalLines::TopLeft, true);
    // The other diagonal meets this one only where they cross, near the middle.
    assert!(down > 150 && up < 40, "top left to bottom right: {down} {up}");
    let (down, up, _) = render(DiagonalLines::TopRight, true);
    assert!(down < 40 && up > 150, "top right to bottom left: {down} {up}");
    // The text covers part of the line drawn behind it.
    let (behind, _, _) = render(DiagonalLines::TopLeft, false);
    let (front, _, _) = render(DiagonalLines::TopLeft, true);
    assert!(behind + 10 < front, "content in front: {behind} vs {front}");
}

#[test]
fn degenerate_dash_patterns_draw_solid_and_fill_types_close_table_corners() {
    let fine = designcraft_doc::StrokeType::Dashed { pattern: vec![1e-6, 1e-6] };
    // Expanding these would take ~10^8 dashes per edge.
    assert!(crate::EdgeLine::of(&fine, 4.0, 200.0).stroke(4.0).dash_pattern.is_empty());
    assert!(crate::EdgeLine::of(&designcraft_doc::StrokeType::Dotted, 1e-6, 200.0).stroke(1e-6).dash_pattern.is_empty());
    assert!(!crate::EdgeLine::of(&designcraft_doc::StrokeType::Dashed { pattern: vec![3.0, 2.0] }, 1.0, 200.0).stroke(1.0).dash_pattern.is_empty());
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(fid).unwrap().stroke = designcraft_doc::Stroke { weight: 2.0, kind: fine.clone(), ..Default::default() };
    let mut t = designcraft_doc::Table::new(1, 2, 2, 0, 0, 200.0);
    for row in &mut t.rows {
        row.height = 60.0;
        row.mode = designcraft_doc::RowHeightMode::Exactly;
    }
    let stroke = |kind| designcraft_doc::CellStroke { weight: 8.0, kind, gap_color: "C=100 M=0 Y=0 K=0".into(), ..Default::default() };
    for cell in &mut t.cells {
        cell.strokes = std::array::from_fn(|_| stroke(designcraft_doc::StrokeType::ThickThin));
        cell.border_overrides = [true; 4];
        cell.stroke_defined = [true; 4];
    }
    if let Some(cell) = t.cell_mut(1, 0) {
        cell.strokes[2] = stroke(fine);
    }
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cache = Cache::new();
    let frag = cache.get(&d, sid, None).frames[0].tables[0].clone();
    let (top, bottom) = (frag.cell(0, 0).unwrap().rect, frag.cell(1, 0).unwrap().rect);
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let ink = |p: [u8; 4]| p[0] < 80;
    let solid: Vec<_> = (2..10).map(|i| img.pixel((bottom.x0 + 20.0 + i as f64 * 0.5) as u32, bottom.y1.round() as u32)).collect();
    assert!(solid.iter().all(|p| ink(*p)), "the degenerate dashed edge draws solid: {solid:?}");
    // Outside the table's top-left corner, inside both edges' reach.
    let corner = img.pixel((top.x0 - 3.0) as u32, (top.y0 - 3.0) as u32);
    assert!(ink(corner), "corner closed: {corner:?}");
    let edge = frag.strokes.iter().find(|s| s.a == designcraft_geom::Point::new(top.x0, top.y0) && s.a.y == s.b.y).unwrap();
    let (a, b) = frag.corner_capped(edge);
    assert_eq!((a, b), (designcraft_geom::Point::new(top.x0 - 4.0, top.y0), edge.b), "only table corners extend");
}

#[test]
fn table_gradient_fill_is_continuous_across_cells() {
    let mut d = Document::new(&NewDocument::default());
    let mut gradient = designcraft_color::Gradient::default();
    gradient.stops[0].color = designcraft_color::Color::rgb(1.0, 0.0, 0.0);
    gradient.stops[1].color = designcraft_color::Color::rgb(0.0, 0.0, 1.0);
    d.swatches.push(designcraft_color::Swatch {
        name: "Table gradient".into(),
        value: designcraft_color::SwatchValue::Gradient { gradient },
        locked: false,
        named: true,
        hidden: false,
    });
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 300.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(1, 1, 2, 0, 0, 200.0);
    t.rows[0].height = 40.0;
    t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    for cell in &mut t.cells {
        cell.fill = "Table gradient".into();
    }
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cache = Cache::new();
    let rect = cache.get(&d, sid, None).frames[0].tables[0].rect;
    let mut renderer = Renderer::new();
    renderer.threads = 0;
    let img = renderer.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let y = rect.center().y as u32;
    let a = img.pixel((rect.x0 + 20.0) as u32, y);
    let b = img.pixel((rect.x1 - 20.0) as u32, y);
    assert!(i16::from(a[0]) - i16::from(a[2]) > 80, "red end: {a:?}");
    assert!(i16::from(b[2]) - i16::from(b[0]) > 80, "blue end: {b:?}");
    let left = img.pixel((rect.center().x - 2.0) as u32, y);
    let right = img.pixel((rect.center().x + 2.0) as u32, y);
    assert!((i16::from(left[0]) - i16::from(right[0])).abs() < 20, "no gradient restart between cells");
}

#[test]
fn a_cell_gradient_follows_its_angle() {
    let mut d = Document::new(&NewDocument::default());
    let mut gradient = designcraft_color::Gradient::default();
    gradient.stops[0].color = designcraft_color::Color::rgb(1.0, 0.0, 0.0);
    gradient.stops[1].color = designcraft_color::Color::rgb(0.0, 0.0, 1.0);
    d.swatches.push(designcraft_color::Swatch {
        name: "Cell gradient".into(),
        value: designcraft_color::SwatchValue::Gradient { gradient },
        locked: false,
        named: true,
        hidden: false,
    });
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 300.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(1, 1, 1, 0, 0, 200.0);
    t.rows[0].height = 120.0;
    t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    for cell in &mut t.cells {
        cell.fill = "Cell gradient".into();
        cell.gradient_angle = Some(90.0);
    }
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cache = Cache::new();
    let rect = cache.get(&d, sid, None).frames[0].tables[0].rect;
    let mut renderer = Renderer::new();
    renderer.threads = 0;
    let img = renderer.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let px = |x: f64, y: f64| img.pixel(x as u32, y as u32);
    let change = |a: [u8; 4], b: [u8; 4]| (0..3).map(|i| (i16::from(a[i]) - i16::from(b[i])).abs()).sum::<i16>();
    let c = rect.center();
    let vertical = change(px(c.x, rect.y0 + 10.0), px(c.x, rect.y1 - 10.0));
    let horizontal = change(px(rect.x0 + 10.0, c.y), px(rect.x1 - 10.0, c.y));
    assert!(vertical > horizontal, "at 90° the colour runs top to bottom: vertical {vertical}, horizontal {horizontal}");
}

#[test]
fn renders_tables() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(5, 3, 3, 1, 0, 300.0);
    for c in 0..3 {
        let cell = t.cell_mut(0, c).unwrap();
        cell.fill = "C=100 M=0 Y=0 K=0".into();
        cell.text.insert(0, "Head");
        t.cell_mut(2, c).unwrap().text.insert(0, "WWWWWWWW");
    }
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cache = Cache::new();
    let cs = cache.get(&d, sid, None);
    let tf = &cs.frames[0].tables[0];
    let head = tf.cell(0, 1).unwrap().rect;
    let body = tf.cell(2, 0).unwrap().rect;
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    // Header fill (cyan) near the right edge of the middle header cell.
    let c = img.pixel((head.x1 - 3.0) as u32, (head.y0 + 3.0) as u32);
    assert!(c[0] < 80 && c[2] > 150, "{c:?}");
    // The table border (black) on the left edge.
    let e = img.pixel(body.x0.round() as u32, body.center().y as u32);
    assert!(e[0] < 200, "{e:?}");
    // Cell text drew dark pixels inside the body cell.
    let dark = ((body.x0 + 5.0) as u32..(body.x1 - 2.0) as u32)
        .flat_map(|x| ((body.y0 + 2.0) as u32..(body.y1 - 2.0) as u32).map(move |y| (x, y)))
        .filter(|&(x, y)| img.pixel(x, y)[0] < 100)
        .count();
    assert!(dark > 30, "cell text pixels: {dark}");
}

#[test]
fn a_nested_table_is_clipped_to_its_cell() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 400.0), lid, "", ParaFormat::default()).unwrap();
    // A nested table twice as wide as its cell, filled cyan; its right half lies over the
    // empty, white neighbour of the outer table.
    let mut inner = designcraft_doc::Table::new(78, 1, 2, 0, 0, 180.0);
    for c in 0..2 {
        let cell = inner.cell_mut(0, c).unwrap();
        cell.fill = "C=100 M=0 Y=0 K=0".into();
        cell.text.insert(0, "a");
    }
    let mut outer = designcraft_doc::Table::new(77, 1, 2, 0, 0, 200.0);
    outer.cell_mut(0, 0).unwrap().text.insert_table(0, inner);
    d.story_mut(sid).unwrap().insert_table(0, outer);
    let cache = Cache::new();
    let cs = cache.get(&d, sid, None);
    let frag = &cs.frames[0].tables[0];
    let container = frag.cell(0, 0).unwrap();
    let nested = &container.text.frames[0].tables[0];
    let centre = |c: usize| nested.cell(0, c).unwrap().rect.center() + container.origin.to_vec2();
    let (shown, hidden) = (centre(0), centre(1));
    assert!(hidden.x > container.rect.x1, "the nested table must overflow its cell");
    assert!(frag.cell(0, 1).unwrap().rect.contains(hidden));
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let cyan = |p: [u8; 4]| p[0] < 80 && p[2] > 150;
    assert!(cyan(img.pixel(shown.x as u32, shown.y as u32)), "the part inside the cell is drawn");
    let beyond = img.pixel(hidden.x as u32, hidden.y as u32);
    assert!(!cyan(beyond) && beyond[0] > 200, "nothing paints right of the container cell: {beyond:?}");
}

#[test]
fn clip_contents_hides_text_past_the_cell_edge() {
    // An unbreakable word wider than its cell overhangs into the empty cell to its right.
    let ink_past_edge = |clip: bool| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        let mut t = designcraft_doc::Table::new(1, 1, 2, 0, 0, 300.0);
        t.columns[0].width = 60.0;
        t.columns[1].width = 200.0;
        let cell = t.cell_mut(0, 0).unwrap();
        cell.text.insert(0, "WWWWWWWWWWWW");
        let len = cell.text.len();
        cell.text.format_chars(0..len, |f| f.over.no_break = Some(true));
        cell.clip_text = clip;
        d.story_mut(sid).unwrap().insert_table(0, t);
        let cache = Cache::new();
        let next = cache.get(&d, sid, None).frames[0].tables[0].cell(0, 1).unwrap().rect;
        let mut r = Renderer::new();
        r.threads = 0;
        let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
        // Inside the next cell, clear of the edge strokes.
        ((next.x0 + 3.0) as u32..(next.x1 - 3.0) as u32)
            .flat_map(|x| ((next.y0 + 2.0) as u32..(next.y1 - 2.0) as u32).map(move |y| (x, y)))
            .filter(|&(x, y)| img.pixel(x, y)[0] < 128)
            .count()
    };
    assert!(ink_past_edge(false) > 0, "the word overhangs its cell");
    assert_eq!(ink_past_edge(true), 0, "Clip Contents to Cell hides the overhang");
}

/// A one-page PDF (612 x 792 pt) that draws `content`.
fn one_page_pdf(content: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

/// A print page drawn in tiles is the page drawn at once: every tile holds a mark of its own shade and size, and lines
/// cross the seams, at sizes the tiles don't divide.
#[test]
fn a_print_page_in_tiles_is_the_page_drawn_at_once() {
    let mut content = String::from("0 0 1 RG 3 w 0 0 m 612 792 l S 1 0 0 RG 0 400 m 612 380 l S\n");
    for (i, (x, y)) in (0..8).flat_map(|row| (0..7).map(move |column| (column, row))).enumerate() {
        let shade = i as f64 / 56.0;
        content += &format!("{shade} {} 0.5 rg {} {} {} {} re f\n", 1.0 - shade, x * 90 + 7, y * 100 + 9, 20 + i, 15 + 2 * (i % 11));
    }
    let pages = crate::PrintPages::open(&one_page_pdf(&content)).unwrap();
    for size in [(612, 792), (901, 777)] {
        let whole = pages.render_tiles(0, size, 4096).unwrap();
        for tile in [100, 256] {
            let tiled = pages.render_tiles(0, size, tile).unwrap();
            assert_eq!(tiled.len(), whole.len());
            // Edge pixels may round differently.
            let off = tiled.iter().zip(&whole).filter(|(a, b)| a.abs_diff(**b) > 24).count();
            assert_eq!(off, 0, "{size:?} in tiles of {tile}");
        }
    }
}

/// A Bounding Box crop is the exact extent of what the page draws, strokes included, found
/// without rasterizing the page: PDF export of a document that places a complex illustration
/// cropped that way spent seconds rendering it just to measure it.
#[test]
fn content_crop_box_is_measured_without_rendering_the_page() {
    // A filled rectangle 100..300 x 532..592 (PDF y up) and a 10 pt horizontal line at
    // y 100 from x 400 to 500, butt capped. Clipped away: a rectangle off to the left.
    let pdf = one_page_pdf("0 0 0 rg 100 532 200 60 re f 10 w 400 100 m 500 100 l S q 0 0 50 50 re W n 100 0 10 10 re f Q");
    let before = PDF_RENDERS.with(std::cell::Cell::get);
    let (frac, size) = pdf_crop_box(&pdf, 0, designcraft_doc::PdfCrop::ContentVisible).unwrap();
    assert_eq!(PDF_RENDERS.with(std::cell::Cell::get), before, "the page was rasterized");
    let want = [100.0 / 612.0, 200.0 / 792.0, 500.0 / 612.0, 697.0 / 792.0];
    assert!(frac.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{frac:?} vs {want:?}");
    assert!((size.0 - 400.0).abs() < 1e-3 && (size.1 - 497.0).abs() < 1e-3, "{size:?}");
}

/// In InDesign, removing an inherited item from a parent page means overriding it there and
/// deleting the override: the parent's page keeps the item in its override list with no copy
/// of its own. The pages that use that parent still drew the base's item — a signature block
/// from parent B over the notice text of every page using parent E (#1469).
#[test]
fn an_item_a_parent_overrode_and_deleted_is_gone_from_the_pages_that_use_it() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    // Parent A: a black box. Parent B: based on A, nothing of its own.
    let a = d.parents[0].id;
    let margins = d.parents[0].pages[0].margins;
    let b = d.add_parent("B", "Parent", 1, 0.0, margins);
    let box_id = designcraft_doc::ItemId(d.alloc());
    let rect = Rect::new(100.0, 100.0, 200.0, 160.0);
    let mut it = Item::new(box_id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(rect));
    it.fill = designcraft_doc::Fill::swatch(designcraft_color::swatch::BLACK);
    d.insert_item(SpreadRef::Parent(0), it, None).unwrap();
    {
        let bp = std::sync::Arc::make_mut(&mut d.parents[1]);
        bp.parent.as_mut().unwrap().based_on = Some(a);
    }
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].parent = Some(b);
    let ink = |d: &Document, r: &mut Renderer| {
        let img = r.render_page(d, &Cache::new(), 0, 1.0, false, &RenderOptions::default()).unwrap();
        img.pixel(rect.center().x as u32, rect.center().y as u32)[0] < 64
    };
    let mut r = Renderer::new();
    r.threads = 0;
    assert!(ink(&d, &mut r), "the page shows parent A's box through parent B");

    // B overrides the box and the override is deleted: B's page keeps it in its override list.
    std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].overridden.push(box_id);
    let mut r = Renderer::new();
    r.threads = 0;
    assert!(!ink(&d, &mut r), "the box is removed on B, so the page using B does not show it");

    // Removing the override on B brings it back, which is how InDesign's Remove All Local
    // Overrides behaves.
    std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].overridden.clear();
    let mut r = Renderer::new();
    r.threads = 0;
    assert!(ink(&d, &mut r), "the box shows again");
}

/// An inline object is painted under its frame's text, as InDesign draws it: a picture
/// whose frame reaches down into the next line (a negative Y offset) doesn't hide that line.
#[test]
fn inline_objects_are_painted_under_the_text() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape, SpreadRef};
    let mut d = Document::new(&NewDocument::default());
    let (fid, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 20.0, 300.0, 300.0), d.default_layer(), "A\nWWWW", ParaFormat::default()).unwrap();
    let mut item =
        Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 250.0, 60.0)));
    item.fill = Fill::swatch(designcraft_color::swatch::PAPER);
    d.story_mut(sid).unwrap().insert_object(1, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: -40.0 }));
    let cache = Cache::new();
    let cs = cache.get(&d, sid, None);
    let (ft, obj) = (&cs.frames[0], &cs.frames[0].objects[0]);
    let l = ft.lines.iter().find(|l| l.range.start > 1).unwrap();
    // The second line lies inside the white box.
    assert!(obj.origin.y + obj.size.1 > l.baseline && obj.origin.y < l.baseline - l.ascent, "{:?} {}", obj.origin, l.baseline);
    let m = d.text_xf(d.item(fid).unwrap());
    let image = Renderer::new().render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let (a, b) = (m * designcraft_geom::Point::new(l.x0, l.baseline - l.ascent), m * designcraft_geom::Point::new(l.end_x, l.baseline));
    let dark =
        (a.y as u32..b.y as u32).flat_map(|y| (a.x as u32..b.x as u32).map(move |x| (x, y))).filter(|&(x, y)| image.pixel(x, y)[0] < 100).count();
    assert!(dark > 20, "the line's glyphs show over the box: {dark} dark pixels");
}

#[test]
fn dotted_strokes_draw_every_dot() {
    // A 4 pt dotted line 96 pt long: dots every 8 pt, 13 of them.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let path = designcraft_geom::shapes::line(designcraft_geom::Point::new(100.0, 400.0), designcraft_geom::Point::new(196.0, 400.0));
    let mut line = Item::new(id, lid, designcraft_doc::Shape::GraphicLine, path);
    line.stroke = designcraft_doc::Stroke {
        swatch: designcraft_color::swatch::BLACK.into(),
        weight: 4.0,
        kind: designcraft_doc::StrokeType::Dotted,
        ..Default::default()
    };
    d.insert_item(SpreadRef::Doc(0), line, None).unwrap();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    for i in 0..13 {
        let x = 100 + i * 8;
        assert!(img.pixel(x, 400)[0] < 128, "dot {i} at x={x}: {:?}", img.pixel(x, 400));
        if i < 12 {
            assert_eq!(img.pixel(x + 4, 400), [255, 255, 255, 255], "gap after dot {i}");
        }
    }
    // Table and paragraph rules: one round dot per period.
    let stroke = crate::EdgeLine::of(&designcraft_doc::StrokeType::Dotted, 4.0, 96.0).stroke(4.0);
    let edge = kurbo::Line::new((0.0, 0.0), (96.0, 0.0));
    let outline = kurbo::stroke(kurbo::Shape::path_elements(&edge, 0.01), &stroke, &kurbo::StrokeOpts::default(), 0.01);
    let dots = outline.elements().iter().filter(|e| matches!(e, kurbo::PathEl::MoveTo(_))).count();
    assert_eq!(dots, 13);
}

/// An IDML `StrokeStyle/$ID/Dashed` names no dash array, and `type: "dashed"` on a cell
/// stroke sets none either, so the stroke drew **solid** — a dashed rule came back solid from
/// an IDML round trip (#1467). With no pattern of its own it draws three weights on, two off,
/// which is what a dashed paragraph border and a cell stroke already resolved to.
#[test]
fn a_dashed_stroke_without_a_pattern_draws_dashed() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut line = |y: f64, kind: designcraft_doc::StrokeType| {
        let id = designcraft_doc::ItemId(d.alloc());
        let path = designcraft_geom::shapes::line(designcraft_geom::Point::new(100.0, y), designcraft_geom::Point::new(400.0, y));
        let mut it = Item::new(id, lid, designcraft_doc::Shape::GraphicLine, path);
        it.stroke = designcraft_doc::Stroke { swatch: designcraft_color::swatch::BLACK.into(), weight: 2.0, kind, ..Default::default() };
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    };
    // Weight 2, so the dashes are 6 pt on and 4 pt off from x = 100.
    line(200.0, designcraft_doc::StrokeType::Dashed { pattern: vec![] });
    line(300.0, designcraft_doc::StrokeType::Dashed { pattern: vec![6.0, 4.0] });
    line(400.0, designcraft_doc::StrokeType::Solid);
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let ink = |x: u32, y: u32| img.pixel(x, y)[0] < 64;
    let paper = |x: u32, y: u32| img.pixel(x, y)[0] > 192;
    for y in [200, 300] {
        assert!(ink(102, y), "{y}: the first dash");
        assert!(paper(108, y), "{y}: the first gap");
        assert!(ink(112, y), "{y}: the second dash");
        assert!(paper(118, y), "{y}: the second gap");
    }
    // The solid line has no gaps, which is how the dashed ones looked before.
    assert!(ink(102, 400) && ink(108, 400) && ink(112, 400) && ink(118, 400));
}

/// The size the image cache budgets for a decode is the size the decode has: a PDF page by the
/// pixels it is rasterized at, not by its size in points.
#[test]
fn decode_size_estimates_match_the_decodes() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(30, 20, image::Rgba([1, 2, 3, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let pdf = one_page_pdf("0 0 1 rg 0 0 100 100 re f");
    for bytes in [&png, &pdf] {
        let pm = decode_pixmap_page(bytes, 0).unwrap();
        assert_eq!(decode::decoded_bytes(bytes, 0), pm.width() as usize * pm.height() as usize * 16 / 3);
    }
    assert_eq!(decode::decoded_bytes(b"not an image", 0), 0);
    // An EPS drawn from its PostScript is budgeted at no less than it takes.
    let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 50\n%%EndComments\n0 0 1 setrgbcolor 0 0 100 50 rectfill\n%%EOF\n";
    let pm = decode_pixmap_page(eps, 0).unwrap();
    let drawn = pm.width() as usize * pm.height() as usize * 16 / 3;
    assert!(drawn > 200 * 100 * 16 / 3, "drawn above 2 pixels per point: {}×{}", pm.width(), pm.height());
    assert!(decode::decoded_bytes(eps, 0) >= drawn);
    // A wide EPS whose PostScript isn't drawn keeps its placeholder, clamped to 4000 pixels on
    // each side: it is budgeted at no less than that.
    let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 10000 4000\n%%EndComments\n0 0 moveto 10 10 lineto stroke\n%%EOF\n";
    let pm = decode_pixmap_page(eps, 0).unwrap();
    assert_eq!((pm.width(), pm.height()), (4000, 4000));
    let px = pm.width() as usize * pm.height() as usize;
    assert!(decode::decoded_bytes(eps, 0) >= px * 16 / 3);
    assert!(decode::decode_sizes(eps, 0).1 >= px * 8);
}

#[test]
fn images_in_view_are_decoded_together_before_drawing() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    // Place a 4×4 PNG of one red value in `r`; returns its encoded bytes.
    let place = |d: &mut Document, r: Rect, red: u8, hidden: bool| {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([red, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let data = designcraft_doc::AssetData::embedded(png);
        let aid = designcraft_doc::AssetId(d.alloc());
        let asset = designcraft_doc::Asset {
            id: aid,
            name: "red.png".into(),
            mime: "image/png".into(),
            data: data.clone(),
            pixels: Some((4, 4)),
            ..Default::default()
        };
        d.assets.insert(aid, Arc::new(asset));
        let mut it = Item::new(designcraft_doc::ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        it.hidden = hidden;
        it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (r.width(), r.height()),
            xf: Affine::translate((r.x0, r.y0)),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        data
    };
    let shown: Vec<_> =
        (0..3).map(|i| place(&mut d, Rect::new(20.0 + 90.0 * i as f64, 20.0, 100.0 + 90.0 * i as f64, 100.0), 200 + i as u8, false)).collect();
    let hidden = place(&mut d, Rect::new(20.0, 150.0, 100.0, 230.0), 10, true);
    let outside = place(&mut d, Rect::new(400.0, 600.0, 500.0, 700.0), 20, false);
    // Scaled 4 times, a 10 point stroke reaches 40 points out: from 320 to the left of the view's
    // edge at 300. The render draws this image, so it is decoded ahead too.
    let stretched = place(&mut d, Rect::new(0.0, 0.0, 20.0, 20.0), 30, false);
    let sid = d.spread(SpreadRef::Doc(0)).unwrap().items.last().unwrap().id;
    let it = d.item_mut(sid).unwrap();
    it.xf = Affine::translate((320.0, 20.0)) * Affine::scale(4.0);
    it.stroke = designcraft_doc::Stroke { swatch: designcraft_color::swatch::BLACK.into(), weight: 10.0, ..Default::default() };
    // Decodes logged from here on with these images' keys are theirs.
    let since = images::DECODED_ON.lock().unwrap().len();
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let placed = [Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }];
    let img = r.render(&d, &cache, &placed, (300, 300), Affine::IDENTITY, &RenderOptions { background: Some([255; 4]), ..Default::default() });
    for i in 0..3u8 {
        assert_eq!(img.pixel(60 + 90 * u32::from(i), 60)[..3], [200 + i, 0, 0], "image {i} drawn");
    }
    let me = std::thread::current().id();
    let decoded_on = |data: &designcraft_doc::AssetData| -> Vec<std::thread::ThreadId> {
        let id = data.key();
        images::DECODED_ON.lock().unwrap().iter().skip(since).filter(|(a, _)| *a == id).map(|(_, t)| *t).collect()
    };
    for (i, data) in shown.iter().enumerate() {
        let on = decoded_on(data);
        assert_eq!(on.len(), 1, "image {i} decoded once");
        assert_ne!(on[0], me, "image {i} decoded ahead, off the render thread");
    }
    let on = decoded_on(&stretched);
    assert!(on.len() == 1 && on[0] != me, "a scaled image whose stroke reaches the view is decoded ahead: {on:?}");
    assert!(decoded_on(&hidden).is_empty(), "a hidden image is not decoded");
    assert!(decoded_on(&outside).is_empty(), "an image out of view is not decoded");
}

/// Spreads stacked on the canvas: an item reaching above its page must not paint over the
/// spread above (that spread is drawn first), only over its own pasteboard (#2406).
#[test]
fn an_item_above_its_page_stays_off_the_spread_above() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..NewDocument::default() });
    assert_eq!(d.spreads.len(), 2);
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut box_ = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, -150.0, 300.0, 100.0)));
    box_.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
    d.insert_item(SpreadRef::Doc(1), box_, None).unwrap();
    let gap = 72.0;
    let placed = [
        Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY },
        Placed { spread: SpreadRef::Doc(1), xf: Affine::translate(Vec2::new(0.0, 792.0 + gap)) },
    ];
    let mut r = Renderer::new();
    r.threads = 0;
    let opts = RenderOptions { background: Some([128, 128, 128, 255]), ..RenderOptions::default() };
    let img = r.render(&d, &Cache::new(), &placed, (612, 1700), Affine::IDENTITY, &opts);
    // Spread 0's paper near its bottom edge stays paper.
    assert_eq!(img.pixel(200, 770), [255, 255, 255, 255]);
    // Spread 1's own page and the pasteboard just above it still show the box.
    let on_page = img.pixel(200, 792 + 72 + 50);
    assert!(on_page[0] < 80 && on_page[2] > 150, "{on_page:?}");
    let on_pasteboard = img.pixel(200, 792 + 72 - 20);
    assert!(on_pasteboard[0] < 80 && on_pasteboard[2] > 150, "{on_pasteboard:?}");
}

/// The same with facing pages: the lone right page and the lone left page that follows it touch
/// at the spine (x = 0) without overlapping, and the band must still apply (#2406).
#[test]
fn an_item_above_its_page_stays_off_a_spread_that_touches_at_the_spine() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: true, ..NewDocument::default() });
    assert_eq!(d.spreads.len(), 2);
    // Placed on the spine as the canvas does: spread 0 at canvas x 0..612, spread 1 at -612..0.
    assert_eq!((d.spreads[0].spine_x(), d.spreads[1].spine_x()), (0.0, 612.0));
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut box_ = Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, -150.0, 800.0, 100.0)));
    box_.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
    d.insert_item(SpreadRef::Doc(1), box_, None).unwrap();
    let gap = 72.0;
    let placed = [
        Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY },
        Placed { spread: SpreadRef::Doc(1), xf: Affine::translate(Vec2::new(-612.0, 792.0 + gap)) },
    ];
    let mut r = Renderer::new();
    r.threads = 0;
    let opts = RenderOptions { background: Some([128, 128, 128, 255]), ..RenderOptions::default() };
    // The view shifts the canvas so that x -612..612 is on screen.
    let img = r.render(&d, &Cache::new(), &placed, (1224, 1700), Affine::translate(Vec2::new(612.0, 0.0)), &opts);
    // Spread 0's paper near its bottom edge stays paper, also across the spine.
    assert_eq!(img.pixel(612 + 100, 770), [255, 255, 255, 255]);
    assert_eq!(img.pixel(612 - 100, 770), [128, 128, 128, 255]);
    // Spread 1's own page and the pasteboard just above it still show the box.
    let on_page = img.pixel(612 - 100, 792 + 72 + 50);
    assert!(on_page[0] < 80 && on_page[2] > 150, "{on_page:?}");
    let on_pasteboard = img.pixel(612 + 100, 792 + 72 - 20);
    assert!(on_pasteboard[0] < 80 && on_pasteboard[2] > 150, "{on_pasteboard:?}");
}

/// Per-spread pasteboard clips (`RenderOptions::spread_clips`) keep each spread's items inside
/// its own pasteboard rectangle (including asymmetric enlarged pasteboards and items more than
/// 2000 pt past the page) without bleeding onto neighbours (#4071).
#[test]
fn spread_clips_isolate_each_spread_and_allow_enlarged_pasteboards() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..NewDocument::default() });
    let lid = d.default_layer();
    // Spread 0 has a tall cyan box reaching well past its base bottom pasteboard (792 + 72 = 864).
    let id0 = designcraft_doc::ItemId(d.alloc());
    let mut tall =
        Item::new(id0, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 750.0, 300.0, 1050.0)));
    tall.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
    d.insert_item(SpreadRef::Doc(0), tall, None).unwrap();
    let placed = [
        Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY },
        Placed { spread: SpreadRef::Doc(1), xf: Affine::translate(Vec2::new(0.0, 792.0 + 144.0)) },
    ];
    let mut r = Renderer::new();
    r.threads = 0;
    let opts = RenderOptions {
        background: Some([128, 128, 128, 255]),
        spread_clips: vec![
            (SpreadRef::Doc(0), Rect::new(-612.0, -72.0, 1224.0, 864.0)),
            (SpreadRef::Doc(1), Rect::new(-612.0, 864.0, 1224.0, 1800.0)),
        ],
        ..RenderOptions::default()
    };
    let img = r.render(&d, &Cache::new(), &placed, (612, 1200), Affine::IDENTITY, &opts);
    // Inside spread 0's bottom pasteboard: cyan box is visible.
    let inside = img.pixel(200, 840);
    assert!(inside[0] < 80 && inside[2] > 150, "inside spread 0 pasteboard: {inside:?}");
    // Below spread 0's pasteboard boundary (y 864) the box is clipped: at y 880 spread 1's own
    // pasteboard (its page starts at 936) and at y 960 its page look like the pixels beside them,
    // where the box never reaches.
    assert_eq!(img.pixel(200, 880), img.pixel(500, 880), "clipped in spread 1 pasteboard");
    assert_eq!(img.pixel(200, 960), img.pixel(500, 960), "clipped on spread 1 paper");

    // An enlarged pasteboard whose clip ends 2458 pt below the page (792) must not be culled by the old
    // 2000 pt margin.
    let id_far = designcraft_doc::ItemId(d.alloc());
    let mut far =
        Item::new(id_far, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(100.0, 3100.0, 300.0, 3200.0)));
    far.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
    d.insert_item(SpreadRef::Doc(0), far, None).unwrap();
    let opts_far = RenderOptions {
        background: Some([128, 128, 128, 255]),
        spread_clips: vec![(SpreadRef::Doc(0), Rect::new(-612.0, -72.0, 1224.0, 3250.0))],
        ..RenderOptions::default()
    };
    let img_far = r.render(&d, &Cache::new(), &placed[..1], (400, 300), Affine::translate(Vec2::new(0.0, -3000.0)), &opts_far);
    let seen = img_far.pixel(200, 150);
    assert!(seen[0] < 80 && seen[2] > 150, "item in enlarged pasteboard > 2000 pt away is rendered: {seen:?}");
}

/// A group paints its members wherever it is drawn: a member whose own layer is hidden still shows, which is why a
/// swatch dropped on it colours it. The control hides the member itself, which does not paint.
#[test]
fn a_group_paints_a_member_whose_own_layer_is_hidden() {
    let render = |member_hidden: bool| {
        let mut d = Document::new(&NewDocument::default());
        let base = d.default_layer();
        let hidden = designcraft_doc::LayerId(d.alloc());
        d.layers.push(designcraft_doc::Layer {
            id: hidden,
            name: "Hidden".into(),
            color: [255, 0, 0],
            visible: false,
            locked: false,
            printable: true,
            show_guides: true,
            lock_guides: false,
            suppress_wrap_when_hidden: false,
        });
        let path = designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 300.0, 300.0));
        let mut member = Item::new(designcraft_doc::ItemId(d.alloc()), hidden, designcraft_doc::Shape::Rectangle, path);
        member.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
        member.hidden = member_hidden;
        let mut group = Item::new(designcraft_doc::ItemId(d.alloc()), base, designcraft_doc::Shape::Group, designcraft_geom::PathData::default());
        group.content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(member)] };
        d.insert_item(designcraft_doc::SpreadRef::Doc(0), group, None).unwrap();
        assert!(d.layer(base).is_some_and(|l| l.visible), "the group's own layer is visible");
        let cache = Cache::new();
        let mut r = Renderer::new();
        r.threads = 0;
        let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
        let w = img.width as usize;
        let i = (200 * w + 200) * 4;
        (img.pixels[i], img.pixels[i + 1], img.pixels[i + 2])
    };
    let (r, g, b) = render(false);
    assert!(b > 180 && r < 60 && g > 100, "the member on a hidden layer paints through its group, in its cyan: {r} {g} {b}");
    let (r, g, b) = render(true);
    assert!(r > 230 && g > 230 && b > 230, "the control, a hidden member, paints nothing (paper): {r} {g} {b}");
    // The layer flag itself is what the group ignores: a top-level item on the same hidden layer is not painted.
    let mut d = Document::new(&NewDocument::default());
    let base = d.default_layer();
    let hidden = designcraft_doc::LayerId(d.alloc());
    d.layers.push(designcraft_doc::Layer {
        id: hidden,
        name: "Hidden".into(),
        color: [255, 0, 0],
        visible: false,
        locked: false,
        printable: true,
        show_guides: true,
        lock_guides: false,
        suppress_wrap_when_hidden: false,
    });
    let mut loose = Item::new(
        designcraft_doc::ItemId(d.alloc()),
        hidden,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(100.0, 100.0, 300.0, 300.0)),
    );
    loose.fill = Fill::swatch("C=100 M=0 Y=0 K=0");
    d.insert_item(designcraft_doc::SpreadRef::Doc(0), loose, None).unwrap();
    assert!(d.layer(base).is_some_and(|l| l.visible));
    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    let i = (200 * img.width as usize + 200) * 4;
    let (r, g, b) = (img.pixels[i], img.pixels[i + 1], img.pixels[i + 2]);
    assert!(r > 230 && g > 230 && b > 230, "a top-level item on a hidden layer paints nothing, so the flag works: {r} {g} {b}");
}

/// A note anchor in type on a path gets the same orange mark as in a text frame: at its place
/// along the path and turned with it.
#[test]
fn a_note_in_type_on_a_path_shows_its_marker_along_the_path() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    // A path running straight down the page: the type is turned a quarter turn.
    let (x, y0, y1) = (150.0, 100.0, 500.0);
    let line = designcraft_geom::PathData::single(designcraft_geom::SubPath::new(
        vec![
            designcraft_geom::Anchor::corner(designcraft_geom::Point::new(x, y0)),
            designcraft_geom::Anchor::corner(designcraft_geom::Point::new(x, y1)),
        ],
        false,
    ));
    let mut it = designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::GraphicLine, line);
    let sid = designcraft_doc::StoryId(d.alloc());
    let mut tf = designcraft_doc::TextFrame { story: sid, options: Default::default() };
    tf.options.path = Some(designcraft_doc::PathType::default());
    it.content = designcraft_doc::Content::Text(tf);
    let mut st = designcraft_doc::Story::with_text(sid, "Along the path", ParaFormat::default());
    st.insert(5, &designcraft_doc::NOTE_MARK.to_string());
    st.frames = vec![id];
    assert_eq!(st.editorial.len(), 1, "the anchor has its note");
    d.stories.insert(sid, Arc::new(st));
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();

    let cache = Cache::new();
    let mut r = Renderer::new();
    r.threads = 0;
    let opts = RenderOptions { note_indicators: true, ..Default::default() };
    let img = r.render_page(&d, &cache, 0, 1.0, false, &opts).unwrap();
    let orange = |p: [u8; 4]| p[0] > 220 && (110..180).contains(&p[1]) && p[2] < 90;
    let pts: Vec<(u32, u32)> =
        (0..img.height).flat_map(|py| (0..img.width).map(move |px| (px, py))).filter(|&(px, py)| orange(img.pixel(px, py))).collect();
    assert!(!pts.is_empty(), "the note anchor shows its marker");
    let (xs, ys) = (pts.iter().map(|p| p.0 as f64), pts.iter().map(|p| p.1 as f64));
    let (x_lo, x_hi) = xs.clone().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let (y_lo, y_hi) = ys.clone().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    assert!(x_lo < x + 1.0 && x_hi > x - 1.0, "the marker crosses the path: x {x_lo}..{x_hi}");
    assert!(y_lo > y0 && y_hi < (y0 + y1) / 2.0, "near the anchor, early on the path: y {y_lo}..{y_hi}");
    assert!(x_hi - x_lo > y_hi - y_lo, "turned with the path, across it: {}x{}", x_hi - x_lo, y_hi - y_lo);
    let plain = r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions::default()).unwrap();
    assert!(!pts.iter().any(|&(px, py)| orange(plain.pixel(px, py))), "no marker with the preference off");
}

#[test]
fn anchored_preview_draws_when_its_host_is_outside_the_crop() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape, anchored::AnchorRelative};

    let mut doc = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let layer = doc.default_layer();
    let spread = SpreadRef::Doc(0);
    let (host, story) = doc.add_text_frame(spread, Rect::new(40.0, 40.0, 130.0, 120.0), layer, "", ParaFormat::default()).unwrap();
    let id = ItemId(doc.alloc());
    let mut item = Item::new(id, layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)));
    item.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    let position = AnchorPosition::Custom {
        x_relative: AnchorRelative::TextFrame,
        y_relative: AnchorRelative::TextFrame,
        x_offset: 300.0,
        y_offset: 0.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    doc.story_mut(story).unwrap().insert_object(0, AnchoredObject::new(item.clone(), position));
    let cache = Cache::new();
    let composed = cache.get(&doc, story, None);
    let origin = doc.text_xf(doc.item(host).unwrap()) * composed.frame(host).unwrap().objects[0].origin;
    let view = Affine::translate((-origin.x, -origin.y));
    let spreads = [Placed { spread, xf: Affine::IDENTITY }];
    let mut renderer = Renderer::new();
    let without = renderer.render(&doc, &cache, &spreads, (40, 40), view, &RenderOptions::default());
    item.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 40.0));
    let opts = RenderOptions { anchored_preview: Some((host, std::sync::Arc::new(item))), ..Default::default() };
    let preview = renderer.render(&doc, &cache, &spreads, (40, 40), view, &opts);
    assert_ne!(preview.pixel(10, 10), without.pixel(10, 10));
    assert_eq!(preview.pixel(30, 10), without.pixel(30, 10));
}

#[test]
fn anchored_preview_preserves_overlapping_graphics_from_other_hosts() {
    overlapping_anchored_preview(false, false);
}

#[test]
fn anchored_preview_preserves_overlapping_group_descendants_from_other_hosts() {
    overlapping_anchored_preview(true, false);
}

#[test]
fn anchored_preview_preserves_overlapping_group_shadow_from_other_host() {
    overlapping_anchored_preview(true, true);
}

fn overlapping_anchored_preview(grouped: bool, shadow: bool) {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape, anchored::AnchorRelative};

    let mut doc = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let layer = doc.default_layer();
    let spread = SpreadRef::Doc(0);
    // Both frames are well outside the patch; their custom-positioned graphics overlap.
    let mut add = |color: &str, grouped: bool| {
        let (host, story) = doc.add_text_frame(spread, Rect::new(40.0, 40.0, 130.0, 120.0), layer, "", ParaFormat::default()).unwrap();
        let mut item = Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)));
        item.fill = Fill::swatch(color);
        item.stroke = designcraft_doc::Stroke::none();
        if grouped {
            // Pathless groups with nested transforms: only the leaf or group shadow paints into the crop.
            if shadow {
                item.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 12.0, 40.0));
            }
            item.xf = Affine::translate((-12.0, 0.0));
            let mut inner = Item::new(ItemId(doc.alloc()), layer, Shape::Group, Default::default());
            inner.xf = Affine::translate((12.0, 0.0));
            inner.content = Content::Group { items: vec![Arc::new(item)] };
            item = Item::new(ItemId(doc.alloc()), layer, Shape::Group, Default::default());
            item.content = Content::Group { items: vec![Arc::new(inner)] };
            if shadow {
                item.effects.drop_shadow.on = true;
                item.effects.drop_shadow.angle = 180.0;
                item.effects.drop_shadow.distance = 26.0;
                item.effects.drop_shadow.size = 1.0;
            }
        }
        let position = AnchorPosition::Custom {
            x_relative: AnchorRelative::TextFrame,
            y_relative: AnchorRelative::TextFrame,
            x_offset: 300.0,
            y_offset: 0.0,
            object_point: 0,
            ref_point: 0,
            keep_within_column: false,
            spine_relative: false,
        };
        doc.story_mut(story).unwrap().insert_object(0, AnchoredObject::new(item.clone(), position));
        (host, story, item)
    };
    add(designcraft_color::swatch::BLACK, grouped);
    let (host, story, mut item) = add(designcraft_color::swatch::PAPER, false);
    let cache = Cache::new();
    let composed = cache.get(&doc, story, None);
    let origin = doc.text_xf(doc.item(host).unwrap()) * composed.frame(host).unwrap().objects[0].origin;
    let spreads = [Placed { spread, xf: Affine::IDENTITY }];
    let mut renderer = Renderer::new();
    item.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 40.0));
    let opts = RenderOptions { anchored_preview: Some((host, Arc::new(item))), ..Default::default() };
    let full = renderer.render(&doc, &cache, &spreads, (500, 200), Affine::IDENTITY, &opts);
    // The crop excludes the group's empty path at the placement origin.
    let preview = renderer.render(&doc, &cache, &spreads, (16, 40), Affine::translate((-origin.x - 24.0, -origin.y)), &opts);
    let revealed = full.pixel((origin.x + 30.0) as u32, (origin.y + 10.0) as u32);
    assert_ne!(revealed, full.pixel((origin.x + 10.0) as u32, (origin.y + 10.0) as u32), "the shrink reveals the rear graphic");
    assert_eq!(preview.pixel(6, 10), revealed, "the preview must preserve the graphic from the other host");
}

#[test]
fn anchored_preview_bounds_cover_acute_miter_tips_with_stroke_alignment_and_transform() {
    use designcraft_doc::{ItemId, Shape, StrokeAlign};
    use designcraft_geom::{PathData, Point, Shape as _, SubPath};
    let doc = Document::new(&NewDocument::default());
    // An acute apex (about 32 degrees) remains within the default miter limit.
    let path = PathData::single(SubPath::polyline(&[Point::new(0.0, 35.0), Point::new(10.0, 0.0), Point::new(20.0, 35.0)], true));
    let mut item = Item::new(ItemId(100), doc.default_layer(), Shape::Rectangle, path);
    item.stroke = designcraft_doc::Stroke { weight: 3.0, ..Default::default() };
    let parent = Affine::translate((80.0, 80.0)) * Affine::scale_non_uniform(1.5, 2.0);
    for align in [StrokeAlign::Center, StrokeAlign::Outside] {
        item.stroke.align = align;
        let bounds = preview_item_bounds(&doc, &item, parent);
        let bands = stroke_bands(&doc, &item);
        assert!(!bands.is_empty());
        for band in bands {
            let painted = parent.transform_rect_bbox(band.region.bounding_box());
            assert!(
                bounds.y0 <= painted.y0 && bounds.y1 >= painted.y1 && bounds.x0 <= painted.x0 && bounds.x1 >= painted.x1,
                "{align:?}: preview {bounds:?} must contain painted stroke {painted:?}"
            );
        }
    }
}

#[test]
fn anchored_preview_bounds_cover_stripe_tips_with_non_miter_joins() {
    use designcraft_doc::{ItemId, Join, Shape, StrokeType};
    use designcraft_geom::{PathData, Point, Shape as _, SubPath};
    let doc = Document::new(&NewDocument::default());
    let path = PathData::single(SubPath::polyline(&[Point::new(0.0, 35.0), Point::new(10.0, 0.0), Point::new(20.0, 35.0)], true));
    let mut item = Item::new(ItemId(100), doc.default_layer(), Shape::Rectangle, path);
    item.stroke = designcraft_doc::Stroke { weight: 3.0, kind: StrokeType::Stripes { bands: vec![(0.0, 1.0)] }, ..Default::default() };
    let parent = Affine::translate((80.0, 80.0)) * Affine::scale_non_uniform(1.5, 2.0);
    for join in [Join::Round, Join::Bevel] {
        item.stroke.join = join;
        let bounds = preview_item_bounds(&doc, &item, parent);
        let bands = stroke_bands(&doc, &item);
        assert!(!bands.is_empty());
        for band in bands {
            let painted = parent.transform_rect_bbox(band.region.bounding_box());
            assert!(
                bounds.y0 <= painted.y0 && bounds.y1 >= painted.y1 && bounds.x0 <= painted.x0 && bounds.x1 >= painted.x1,
                "{join:?}: preview {bounds:?} must contain painted stripes {painted:?}"
            );
        }
    }
}

#[test]
fn anchored_preview_bounds_cover_out_of_range_stripe_bands_and_named_styles() {
    use designcraft_doc::{ItemId, Join, Shape, StrokeStyleDef, StrokeType};
    use designcraft_geom::Shape as _;
    let mut doc = Document::new(&NewDocument::default());
    let mut item =
        Item::new(ItemId(100), doc.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)));
    let stripes = StrokeType::Stripes { bands: vec![(-4.0, 0.5), (2.0, 3.0)] };
    doc.stroke_styles.push(StrokeStyleDef { name: "imported".into(), kind: stripes.clone() });
    let parent = Affine::translate((80.0, 80.0)) * Affine::scale_non_uniform(1.5, 2.0);
    for kind in [stripes, StrokeType::Style { name: "imported".into() }] {
        item.stroke = designcraft_doc::Stroke { weight: 3.0, join: Join::Round, kind, ..Default::default() };
        let bounds = preview_item_bounds(&doc, &item, parent);
        let bands = stroke_bands(&doc, &item);
        assert!(!bands.is_empty());
        for band in bands {
            let painted = parent.transform_rect_bbox(band.region.bounding_box());
            assert!(
                bounds.x0 <= painted.x0 && bounds.y0 <= painted.y0 && bounds.x1 >= painted.x1 && bounds.y1 >= painted.y1,
                "preview {bounds:?} must contain imported bands {painted:?}"
            );
        }
    }
}

#[test]
fn anchored_preview_only_replaces_the_selected_host_not_repeated_headers() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape};
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let spread = SpreadRef::Doc(0);
    let (a, story) = doc.add_text_frame(spread, Rect::new(0.0, 0.0, 300.0, 150.0), layer, "", ParaFormat::default()).unwrap();
    let (b, _) = doc.add_text_frame(spread, Rect::new(0.0, 200.0, 300.0, 350.0), layer, "", ParaFormat::default()).unwrap();
    doc.thread(a, b).unwrap();
    let mut table = designcraft_doc::Table::new(77, 9, 2, 1, 0, 300.0);
    for row in 0..table.nrows() {
        for col in 0..table.ncols() {
            if row != 0 || col != 0 {
                table.cell_mut(row, col).unwrap().text.insert(0, "Text");
            }
        }
    }
    let mut item = Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 16.0)));
    item.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    item.stroke = designcraft_doc::Stroke::none();
    table.cell_mut(0, 0).unwrap().text.insert_object(0, AnchoredObject::new(item.clone(), AnchorPosition::Inline { y_offset: 0.0 }));
    doc.story_mut(story).unwrap().insert_table(0, table);
    let cache = Cache::new();
    let cs = cache.get(&doc, story, None);
    let sample = |host, repeated| {
        let cell = cs.frame(host).unwrap().tables[0].cell(0, 0).unwrap();
        assert_eq!(cell.repeated, repeated);
        let object = &cell.text.frames[0].objects[0];
        let p = doc.text_xf(doc.item(host).unwrap()) * cell.text_xf() * (object.origin + Vec2::new(15.0, 8.0));
        (p.x as u32, p.y as u32)
    };
    let (ax, ay) = sample(a, false);
    let (bx, by) = sample(b, true);
    let spreads = [Placed { spread, xf: Affine::IDENTITY }];
    let mut renderer = Renderer::new();
    let original = renderer.render(&doc, &cache, &spreads, (400, 400), Affine::IDENTITY, &RenderOptions::default());
    assert!(original.pixel(ax, ay)[0] < 100 && original.pixel(bx, by)[0] < 100);
    item.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 8.0, 16.0));
    let opts = RenderOptions { anchored_preview: Some((a, Arc::new(item))), ..Default::default() };
    let preview = renderer.render(&doc, &cache, &spreads, (400, 400), Affine::IDENTITY, &opts);
    assert_ne!(preview.pixel(ax, ay), original.pixel(ax, ay), "editable placement changes");
    assert_eq!(preview.pixel(bx, by), original.pixel(bx, by), "repeated placement remains committed");
}

#[test]
fn anchored_preview_preserves_graphic_in_nested_anchored_text_frame() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape, Story, TextFrame, anchored::AnchorRelative};
    let mut doc = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let layer = doc.default_layer();
    let spread = SpreadRef::Doc(0);
    let (rear, rear_story) = doc.add_text_frame(spread, Rect::new(40.0, 40.0, 130.0, 120.0), layer, "", ParaFormat::default()).unwrap();
    let position = |x_offset| AnchorPosition::Custom {
        x_relative: AnchorRelative::TextFrame,
        y_relative: AnchorRelative::TextFrame,
        x_offset,
        y_offset: 0.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    let (nested_id, nested_story) = (ItemId(doc.alloc()), StoryId(doc.alloc()));
    let mut story = Story::with_text(nested_story, "", ParaFormat::default());
    story.frames.push(nested_id);
    let mut graphic = Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)));
    graphic.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    graphic.stroke = designcraft_doc::Stroke::none();
    story.insert_object(0, AnchoredObject::new(graphic, position(200.0)));
    doc.stories.insert(nested_story, Arc::new(story));
    let mut nested = Item::new(nested_id, layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 50.0, 80.0)));
    nested.content = Content::Text(TextFrame { story: nested_story, options: Default::default() });
    let mut group = Item::new(ItemId(doc.alloc()), layer, Shape::Group, Default::default());
    group.content = Content::Group { items: vec![Arc::new(nested)] };
    doc.story_mut(rear_story).unwrap().insert_object(0, AnchoredObject::new(group, position(100.0)));
    let (front, front_story) = doc.add_text_frame(spread, Rect::new(40.0, 40.0, 130.0, 120.0), layer, "", ParaFormat::default()).unwrap();
    let mut dragged = Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)));
    dragged.fill = Fill::swatch(designcraft_color::swatch::PAPER);
    dragged.stroke = designcraft_doc::Stroke::none();
    doc.story_mut(front_story).unwrap().insert_object(0, AnchoredObject::new(dragged.clone(), position(300.0)));
    let cache = Cache::new();
    let root = cache.get(&doc, rear_story, None);
    let outer = &root.frame(rear).unwrap().objects[0];
    let inside = cache.get(&doc, nested_story, None);
    let inner = &inside.frame(nested_id).unwrap().objects[0];
    let origin = doc.text_xf(doc.item(rear).unwrap())
        * Affine::translate(outer.origin.to_vec2())
        * outer.object.item.xf
        * doc.text_xf(doc.anchored_item(nested_id).unwrap())
        * inner.origin;
    dragged.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 40.0));
    let opts = RenderOptions { anchored_preview: Some((front, Arc::new(dragged))), ..Default::default() };
    let spreads = [Placed { spread, xf: Affine::IDENTITY }];
    let mut renderer = Renderer::new();
    let full = renderer.render(&doc, &cache, &spreads, (500, 200), Affine::IDENTITY, &opts);
    let x = origin.x.round() + 30.0;
    let y = origin.y.round() + 10.0;
    let expected = full.pixel(x as u32, y as u32);
    assert!(expected[0] < 100, "full render shows the rear graphic");
    let patch = renderer.render(&doc, &cache, &spreads, (16, 16), Affine::translate((6.0 - x, 6.0 - y)), &opts);
    assert_eq!(patch.pixel(6, 6), expected, "the cropped preview must preserve the nested graphic");
}

#[test]
fn anchored_preview_patch_covers_host_and_ancestor_shadows() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, Shape, anchored::AnchorRelative};
    for grouped in [false, true] {
        let mut doc = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let layer = doc.default_layer();
        let spread = SpreadRef::Doc(0);
        let (host, story) = doc.add_text_frame(spread, Rect::new(40.0, 40.0, 200.0, 180.0), layer, "", ParaFormat::default()).unwrap();
        let mut original =
            Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)));
        original.fill = Fill::swatch(designcraft_color::swatch::BLACK);
        original.stroke = designcraft_doc::Stroke::none();
        let position = AnchorPosition::Custom {
            x_relative: AnchorRelative::TextFrame,
            y_relative: AnchorRelative::TextFrame,
            x_offset: 20.0,
            y_offset: 20.0,
            object_point: 0,
            ref_point: 0,
            keep_within_column: false,
            spine_relative: false,
        };
        doc.story_mut(story).unwrap().insert_object(0, AnchoredObject::new(original.clone(), position));
        let shadow = |it: &mut Item| {
            it.effects.drop_shadow.on = true;
            it.effects.drop_shadow.angle = 180.0;
            it.effects.drop_shadow.distance = 50.0;
            it.effects.drop_shadow.size = 2.0;
        };
        if grouped {
            let child = doc.take_item(host).unwrap();
            let mut group = Item::new(ItemId(doc.alloc()), layer, Shape::Group, Default::default());
            group.content = Content::Group { items: vec![child] };
            shadow(&mut group);
            doc.insert_item(spread, group, None).unwrap();
        } else {
            shadow(doc.item_mut(host).unwrap());
        }
        let cache = Cache::new();
        let composed = cache.get(&doc, story, None);
        let origin = composed.frame(host).unwrap().objects[0].origin;
        let parent = doc.parent_xf(&doc.find(host).unwrap()) * doc.text_xf(doc.item(host).unwrap()) * Affine::translate(origin.to_vec2());
        let mut shrunk = original.clone();
        shrunk.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 12.0, 40.0));
        let item_bounds = preview_item_bounds(&doc, &original, parent).union(preview_item_bounds(&doc, &shrunk, parent));
        let patch = preview_host_bounds(&doc, host, Affine::IDENTITY, item_bounds).inflate(2.0, 2.0);
        let opts = RenderOptions { anchored_preview: Some((host, Arc::new(shrunk))), ..Default::default() };
        let spreads = [Placed { spread, xf: Affine::IDENTITY }];
        let mut renderer = Renderer::new();
        let before = renderer.render(&doc, &cache, &spreads, (300, 240), Affine::IDENTITY, &RenderOptions::default());
        let after = renderer.render(&doc, &cache, &spreads, (300, 240), Affine::IDENTITY, &opts);
        let mut changed_shadow = false;
        for y in 0..before.height {
            for x in 0..before.width {
                let p = designcraft_geom::Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                if before.pixel(x, y)[0].abs_diff(after.pixel(x, y)[0]) > 5 {
                    changed_shadow |= !item_bounds.inflate(2.0, 2.0).contains(p);
                    assert!(patch.contains(p), "grouped={grouped}: changed pixel {p:?} lies outside the patch {patch:?}");
                }
            }
        }
        assert!(changed_shadow, "the fixture must affect the shadow outside the graphic's own bounds");
    }
}
