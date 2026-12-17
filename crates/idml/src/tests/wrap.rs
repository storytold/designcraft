use super::*;

const NS: &str = r#"xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="14.0""#;

fn wrap_pref(mode: &str, offset: f64) -> String {
    format!(
        r#"<TextWrapPreference Inverse="false" ApplyToMasterPageOnly="false" TextWrapSide="BothSides" TextWrapMode="{mode}"><Properties><TextWrapOffset Top="{offset}" Left="{offset}" Bottom="{offset}" Right="{offset}"/></Properties></TextWrapPreference>"#
    )
}

fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let pts: String = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)]
        .iter()
        .map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#))
        .collect();
    format!(
        r#"<Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties>"#
    )
}

/// A page with a text frame (50, 60)–(370, 540) and a 100 pt square image frame at (160, 150)
/// over it; the image (60 px scaled to fill the frame) and its frame carry the given wraps.
fn wrap_doc(frame_wrap: &str, image_wrap: &str) -> Document {
    let lorem =
        "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. ".repeat(12);
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document {NS} Self="d" StoryList="s1" Name="wrap.indd"><idPkg:Graphic src="Resources/Graphic.xml"/><idPkg:Styles src="Resources/Styles.xml"/><idPkg:Preferences src="Resources/Preferences.xml"/><Layer Self="L1" Name="Layer 1" Visible="true" Locked="false"/><idPkg:Spread src="Spreads/Spread_sp1.xml"/><idPkg:Story src="Stories/Story_s1.xml"/></Document>"#
    );
    let prefs = format!(r#"<idPkg:Preferences {NS}><DocumentPreference PageWidth="400" PageHeight="600" FacingPages="false"/></idPkg:Preferences>"#);
    let spread = format!(
        r#"<idPkg:Spread {NS}><Spread Self="sp1" PageCount="1" ItemTransform="1 0 0 1 0 0"><Page Self="p1" GeometricBounds="0 0 600 400" ItemTransform="1 0 0 1 0 -300"/>
<TextFrame Self="t1" ParentStory="s1" PreviousTextFrame="n" NextTextFrame="n" ItemLayer="L1" ItemTransform="1 0 0 1 0 -300">{}<TextFramePreference FirstBaselineOffset="LeadingOffset"/></TextFrame>
<Rectangle Self="r1" ItemLayer="L1" ContentType="GraphicType" ItemTransform="1 0 0 1 0 -300">{}{frame_wrap}<Image Self="im1" ItemTransform="1.6667 0 0 1.6667 160 150"><Properties><GraphicBounds Left="0" Top="0" Right="60" Bottom="60"/></Properties>{image_wrap}<Link Self="lk1" LinkResourceURI="file:C:/elsewhere/square.png" LinkResourceFormat="$ID/Portable Network Graphics (PNG)" StoredState="Normal"/></Image></Rectangle>
</Spread></idPkg:Spread>"#,
        rect_path(50.0, 60.0, 370.0, 540.0),
        rect_path(160.0, 150.0, 260.0, 250.0)
    );
    let story = format!(
        r#"<idPkg:Story {NS}><Story Self="s1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{lorem}</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#
    );
    let bytes = zip_files(&[
        ("designmap.xml", &designmap),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", &prefs),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", &story),
    ]);
    import_idml_with(&bytes, &|_| None).unwrap()
}

/// Each composed line as (x0, x1, baseline), rounded to 0.01 pt.
fn lines(d: &Document) -> Vec<(i64, i64, i64)> {
    let sid = *d.stories.keys().next().unwrap();
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    let r = |v: f64| (v * 100.0).round() as i64;
    cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| (r(l.x0), r(l.x1), r(l.baseline))).collect()
}

#[test]
fn wrap_on_a_placed_graphic_wraps_text_like_a_wrap_on_its_frame() {
    let none = wrap_pref("None", 0.0);
    let bbox = wrap_pref("BoundingBoxTextWrap", 6.0);
    let on_image = wrap_doc(&none, &bbox);
    let on_frame = wrap_doc(&bbox, &none);
    let unwrapped = wrap_doc(&none, &none);
    let frame = &on_image.spreads[0].items[1];
    assert_eq!(frame.wrap.mode, designcraft_doc::WrapMode::None);
    let g = frame.graphic().unwrap();
    assert_eq!((g.wrap.mode, g.wrap.offsets), (designcraft_doc::WrapMode::BoundingBox, [6.0; 4]));
    // The image fills its frame, so both wraps make the same obstacle.
    let wrapped = lines(&on_image);
    assert_eq!(wrapped, lines(&on_frame));
    let plain = lines(&unwrapped);
    assert_ne!(wrapped, plain);
    let full = plain[0].1 - plain[0].0;
    assert!(wrapped.iter().any(|l| l.1 - l.0 < full / 2), "some lines run beside the image: {wrapped:?}");
}

#[test]
fn wrap_on_a_placed_graphic_follows_its_crop_and_round_trips() {
    let none = wrap_pref("None", 0.0);
    let d = wrap_doc(&none, &wrap_pref("BoundingBoxTextWrap", 6.0));
    // Exported on the image element, not on the frame.
    let back = import_idml(&export_idml(&d)).unwrap();
    let f = back.spreads[0].items.iter().find(|i| i.graphic().is_some()).unwrap();
    assert_eq!(f.wrap.mode, designcraft_doc::WrapMode::None);
    assert_eq!(f.graphic().unwrap().wrap, d.spreads[0].items[1].graphic().unwrap().wrap);
    // Moved half out of the bottom of its frame, the image wraps only the part the frame shows.
    let mut moved = d.clone();
    let sp = std::sync::Arc::make_mut(&mut moved.spreads[0]);
    let fr = std::sync::Arc::make_mut(&mut sp.items[1]);
    if let designcraft_doc::Content::Graphic(g) = &mut fr.content {
        g.xf = designcraft_geom::Affine::translate((0.0, 50.0)) * g.xf;
    }
    let fr = &moved.spreads[0].items[1];
    let g = fr.graphic().unwrap();
    let image = fr.xf.transform_rect_bbox(g.xf.transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1)));
    // In the text frame's inner space, where lines are.
    let inv = moved.spreads[0].items[0].xf.inverse();
    let shown = inv.transform_rect_bbox(fr.bounds().intersect(image));
    let image = inv.transform_rect_bbox(image);
    let sid = *moved.stories.keys().next().unwrap();
    let cs = designcraft_compose::compose_story(&moved, sid, &Default::default());
    let beside: Vec<_> = cs.frames[0].lines.iter().filter(|l| l.baseline > shown.y0 && l.baseline - l.ascent < shown.y1).collect();
    assert!(!beside.is_empty());
    for l in &beside {
        assert!(l.x1 <= shown.x0 - 6.0 + 0.01 || l.x0 >= shown.x1 + 6.0 - 0.01, "{:?} vs {shown:?}", (l.x0, l.x1));
    }
    // Full lines resume below the shown part (plus the offset), not below the whole image.
    let full = cs.frames[0].lines.iter().find(|l| l.baseline - l.ascent > shown.y1 + 6.0).unwrap();
    assert!(full.x1 - full.x0 > 300.0 && full.baseline < image.y1, "{:?} vs {image:?}", (full.x0, full.x1, full.baseline));
}

/// A wrap set on a placed graphic stores its boundary (the contour InDesign traced, which a missing
/// link leaves nothing to trace again) in the graphic's own space: it is kept there, text runs to it
/// through the graphic's transform (so moving or scaling the graphic moves the boundary with it),
/// and it comes back from an export. Measured in InDesign 2026 on a Photoshop image whose opaque part
/// is smaller than its frame: lines stopped at the stored contour, 14 pt before the frame's edge,
/// where DesignCraft let them run on to the frame.
#[test]
fn a_placed_graphics_stored_wrap_boundary_is_read_in_graphic_space() {
    use designcraft_doc::WrapSide;
    // In graphic space (60 x 60, drawn 1.6667 times as large from (160, 150)): x 10 to 40, y 10 to 60.
    let pref = format!(
        r#"<TextWrapPreference Inverse="false" ApplyToMasterPageOnly="false" TextWrapSide="BothSides" TextWrapMode="Contour">{}<ContourOption ContourType="SameAsClipping" IncludeInsideEdges="false"/></TextWrapPreference>"#,
        rect_path(10.0, 10.0, 40.0, 60.0).replace("</Properties>", r#"<TextWrapOffset Top="0" Left="0" Bottom="0" Right="0"/></Properties>"#)
    );
    let mut d = wrap_doc(&wrap_pref("None", 0.0), &pref);
    let b = d.spreads[0].items[1].graphic().unwrap().wrap.path.as_ref().expect("the stored boundary is kept").bounds().unwrap();
    assert!([b.x0 - 10.0, b.y0 - 10.0, b.x1 - 40.0, b.y1 - 60.0].iter().all(|v| v.abs() < 0.01), "kept in graphic space: {b:?}");
    // Text keeps to it through the graphic's transform, not to the frame (160 to 260).
    let want = [160.0 + 10.0 * 1.6667, 150.0 + 10.0 * 1.6667, 160.0 + 40.0 * 1.6667, 150.0 + 60.0 * 1.6667];
    let sid = *d.stories.keys().next().unwrap();
    let exclusion = |d: &Document| {
        let specs = designcraft_compose::frame_specs(d, sid);
        let [ex] = specs[0].exclusions.as_slice() else { panic!("{:?}", specs[0].exclusions) };
        (ex.rect, ex.side)
    };
    let (r, side) = exclusion(&d);
    assert!((r.x0 - want[0]).abs() < 0.05 && (r.x1 - want[2]).abs() < 0.05 && (r.y0 - want[1]).abs() < 0.05, "{r:?}");
    assert_eq!(side, WrapSide::BothSides);
    // It survives an export.
    let back = import_idml(&export_idml(&d)).unwrap();
    let wb =
        back.spreads[0].items.iter().find_map(|i| i.graphic()).unwrap().wrap.path.clone().expect("the boundary is written back").bounds().unwrap();
    assert!([wb.x0 - b.x0, wb.y0 - b.y0, wb.x1 - b.x1, wb.y1 - b.y1].iter().all(|v| v.abs() < 0.01), "{wb:?} vs {b:?}");
    // Moving the graphic (as fitting does) moves the boundary with it.
    let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
    if let designcraft_doc::Content::Graphic(g) = &mut std::sync::Arc::make_mut(&mut sp.items[1]).content {
        g.xf = designcraft_geom::Affine::translate((30.0, 20.0)) * g.xf;
    }
    let (moved, _) = exclusion(&d);
    assert!((moved.x0 - r.x0 - 30.0).abs() < 0.05 && (moved.y0 - r.y0 - 20.0).abs() < 0.05, "{moved:?} vs {r:?}");
}

#[test]
fn contour_wrap_on_a_placed_graphic_follows_its_shown_part_on_one_side() {
    use designcraft_doc::{ContourType, WrapSide};
    let pref = r#"<TextWrapPreference Inverse="false" ApplyToMasterPageOnly="false" TextWrapSide="RightSide" TextWrapMode="Contour"><Properties><TextWrapOffset Top="4" Left="4" Bottom="4" Right="4"/></Properties><ContourOption ContourType="BoundingBox" IncludeInsideEdges="false"/></TextWrapPreference>"#;
    let mut d = wrap_doc(&wrap_pref("None", 0.0), pref);
    let w = d.spreads[0].items[1].graphic().unwrap().wrap.clone();
    assert_eq!((w.side, w.contour), (WrapSide::RightSide, ContourType::BoundingBox));
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.spreads[0].items.iter().find_map(|i| i.graphic()).unwrap().wrap, w);
    // Half of the image below its frame: the contour is the shown half, 4 pt around it.
    let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
    if let designcraft_doc::Content::Graphic(g) = &mut std::sync::Arc::make_mut(&mut sp.items[1]).content {
        g.xf = designcraft_geom::Affine::translate((0.0, 50.0)) * g.xf;
    }
    let sid = *d.stories.keys().next().unwrap();
    let specs = designcraft_compose::frame_specs(&d, sid);
    let [ex] = specs[0].exclusions.as_slice() else { panic!("{:?}", specs[0].exclusions) };
    assert!(ex.contour.is_some());
    assert_eq!(ex.side, WrapSide::RightSide);
    let r = ex.rect;
    assert!([r.x0 - 156.0, r.y0 - 196.0, r.x1 - 264.0, r.y1 - 254.0].iter().all(|v| v.abs() < 0.05), "{r:?}");
    // Text runs only to its right.
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    let beside: Vec<_> = cs.frames[0].lines.iter().filter(|l| l.baseline + l.descent > 196.0 && l.baseline - l.ascent < 254.0).collect();
    assert!(!beside.is_empty());
    for l in beside {
        assert!(l.x0 >= r.x1 - 0.01, "{:?} vs {r:?}", (l.x0, l.x1));
    }
}

/// `$ID/` and an alpha channel's name are no saved path's name: an imported Image Path wrap
/// follows the image's own path, and a wrap left default stays default.
#[test]
fn an_imported_contour_path_name_is_kept_only_for_an_image_path_wrap() {
    use designcraft_doc::ContourType;
    let pref = |contour: &str, name: &str| {
        format!(
            r#"<TextWrapPreference Inverse="false" ApplyToMasterPageOnly="false" TextWrapSide="BothSides" TextWrapMode="Contour"><ContourOption ContourType="{contour}" ContourPathName="{name}" IncludeInsideEdges="false"/></TextWrapPreference>"#
        )
    };
    let wrap_of =
        |contour: &str, name: &str| wrap_doc(&wrap_pref("None", 0.0), &pref(contour, name)).spreads[0].items[1].graphic().unwrap().wrap.clone();
    let placeholder = wrap_of("PhotoshopPath", "$ID/");
    assert_eq!(placeholder.contour, ContourType::PhotoshopPath);
    assert!(placeholder.contour_path.is_empty(), "{:?}", placeholder.contour_path);
    assert_eq!(&*wrap_of("PhotoshopPath", "Leg").contour_path, "Leg");
    assert!(wrap_of("AlphaChannel", "Alpha 1").contour_path.is_empty(), "an alpha channel's name is not a path's");
    // Written back for an Image Path wrap only.
    let mut d = wrap_doc(&wrap_pref("None", 0.0), &pref("PhotoshopPath", "Leg"));
    assert!(zip_text(&export_idml(&d), "Spreads/").contains("ContourPathName=\"Leg\""));
    let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
    if let designcraft_doc::Content::Graphic(g) = &mut std::sync::Arc::make_mut(&mut sp.items[1]).content {
        g.wrap.contour = ContourType::AlphaChannel;
    }
    assert!(!zip_text(&export_idml(&d), "Spreads/").contains("ContourPathName"), "no path name beside another contour type");
}
