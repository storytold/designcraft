//! Placed files: every placement of one file shares an asset.

use std::cell::Cell;

use designcraft_doc::{AssetId, Content, PdfCrop};

use super::*;

const PHOTO: &str = "file:/photos/wedding%20day/couple.jpg";

/// A graphic frame at `x` showing `image` (an `<Image>` element) with `crop` on every side.
fn frame(n: usize, x: f64, crop: f64, image: &str) -> String {
    format!(
        r#"<Rectangle Self="r{n}" ItemLayer="L1" ItemTransform="1 0 0 1 {x} 0" ContentType="GraphicType">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 30"/><PathPointType Anchor="40 30"/><PathPointType Anchor="40 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <FrameFittingOption TopCrop="{crop}" LeftCrop="{crop}" BottomCrop="{crop}" RightCrop="{crop}"/>
      {image}
    </Rectangle>"#
    )
}

fn image(n: usize, uri: &str, contents: Option<&[u8]>) -> String {
    let contents = contents.map(|c| format!("<Contents><![CDATA[{}]]></Contents>", base64_encode(c))).unwrap_or_default();
    format!(
        r#"<Image Self="im{n}" ItemTransform="1 0 0 1 {n} 0">
        <Properties>{contents}<GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties>
        <Link Self="lk{n}" LinkResourceURI="{uri}" LinkResourceFormat="$ID/JPEG" StoredState="Normal"/>
      </Image>"#
    )
}

/// A graphic frame showing `insert.pdf` (a `<PDF>` element) at page `PageNumber` (1-based),
/// cropped to `crop` (`PDFCrop`).
fn pdf_frame(n: usize, x: f64, page: u32, crop: &str) -> String {
    format!(
        r#"<Rectangle Self="r{n}" ItemLayer="L1" ItemTransform="1 0 0 1 {x} 0" ContentType="GraphicType">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 30"/><PathPointType Anchor="40 30"/><PathPointType Anchor="40 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <PDF Self="im{n}" ItemTransform="1 0 0 1 {n} 0">
        <Properties><GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties>
        <Link Self="lk{n}" LinkResourceURI="file:/art/insert.pdf" LinkResourceFormat="$ID/PDF" StoredState="Normal"/>
        <PDFAttribute PageNumber="{page}" PDFCrop="{crop}" TransparentBackground="true"/>
      </PDF>
    </Rectangle>"#
    )
}

fn package(frames: &[String]) -> Vec<u8> {
    let spread = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Spread Self="sp1" PageCount="1" ItemTransform="1 0 0 1 0 0">
    <Page Self="p1" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 0"/>
    {}
  </Spread>
</idPkg:Spread>"#,
        frames.join("\n")
    );
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", STORY),
    ])
}

/// An empty `ContentType="GraphicType"` placeholder with an object style of its own is still a
/// graphic frame: a selection click inside it selects it, not the objects behind.
#[test]
fn an_empty_graphic_placeholder_with_its_own_object_style_is_picked_by_its_area() {
    let frames = vec![
        frame(1, 0.0, 0.0, "").replace(r#"ContentType="GraphicType""#, r#"ContentType="GraphicType" AppliedObjectStyle="ObjectStyle/Placeholder""#),
        frame(2, 100.0, 0.0, "").replace(r#"ContentType="GraphicType""#, r#"ContentType="Unassigned""#),
    ];
    let d = import_idml(&package(&frames)).unwrap();
    let at = |x| designcraft_geom::Point::new(x, 15.0);
    let pick = |x| d.pick_stack(designcraft_doc::SpreadRef::Doc(0), at(x), 2.0, &[]).next();
    assert!(pick(20.0).is_some(), "a click inside the empty graphic placeholder picks it");
    assert_eq!(pick(120.0), None, "a click inside an unassigned frame passes through");
}

#[test]
fn nested_graphic_layers_preserve_hierarchy_on_roundtrip() {
    let option = r#"<GraphicLayerOption UpdateLinkOption="KeepOverrides">
      <GraphicLayer Self="a" Id="1" Name="Group"><GraphicLayer Self="b" Id="2" Name="Nested" OriginalVisibility="true" CurrentVisibility="false"/></GraphicLayer>
      <GraphicLayer Self="c" Id="3" Name="Sibling"/>
    </GraphicLayerOption>"#;
    let image = image(1, PHOTO, None).replace("</Image>", &format!("{option}</Image>"));
    let d = import_idml(&package(&[frame(1, 0.0, 0.0, &image)])).unwrap();
    let options = |d: &Document| d.spreads[0].items[0].graphic().unwrap().layer_options.clone().unwrap();
    let expected = options(&d);
    assert_eq!(expected.layers.len(), 3);
    assert_eq!(expected.parents, [None, Some(0), None]);
    assert!(expected.has_visibility_overrides());
    let reopened = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(options(&reopened), expected);
}

#[test]
fn graphic_layer_options_survive_for_each_placement_of_a_shared_asset() {
    let option = |n: usize, visible: &str| {
        format!(
            r#"<GraphicLayerOption UpdateLinkOption="KeepOverrides"><GraphicLayer Self="gl{n}" Id="7" Name="Synthetic layer" OriginalVisibility="true" CurrentVisibility="{visible}" Locked="true" HasPrintState="true" PrintState="false"/></GraphicLayerOption>"#
        )
    };
    let frames = ["false", "true"]
        .into_iter()
        .enumerate()
        .map(|(i, visible)| {
            let n = i + 1;
            frame(n, i as f64 * 100.0, 0.0, &image(n, PHOTO, None).replace("</Image>", &format!("{}</Image>", option(n, visible))))
        })
        .collect::<Vec<_>>();
    let reads = Cell::new(0);
    let loaded = import_idml_report_with_previews(
        &package(&frames),
        &|_| {
            reads.set(reads.get() + 1);
            Some(vec![42; 16])
        },
        &Default::default(),
    )
    .unwrap();
    assert_eq!(reads.get(), 1);
    assert_eq!(loaded.document.assets.len(), 1, "layer choices belong to placements, not shared image bytes");
    let out = export_idml(&loaded.document);
    let spreads = zip_text(&out, "Spreads/");
    assert_eq!(spreads.matches("<GraphicLayer ").count(), 2, "both placements must retain their independent layer choices");
    assert!(spreads.contains("CurrentVisibility=\"false\""));
    assert!(spreads.contains("CurrentVisibility=\"true\""));
    assert_eq!(spreads.matches("UpdateLinkOption=\"KeepOverrides\"").count(), 2);
    assert_eq!(spreads.matches("PrintState=\"false\"").count(), 2);
    assert!(loaded.warnings.iter().any(|w| w.contains("layer visibility")));
    let reopened = import_idml(&out).unwrap();
    let options = |d: &Document| {
        d.spreads[0]
            .items
            .iter()
            .filter_map(|i| match &i.content {
                Content::Graphic(g) => g.layer_options.clone(),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(options(&loaded.document), options(&reopened));
    let twice = zip_text(&export_idml(&reopened), "Spreads/");
    assert_eq!(twice.matches("<GraphicLayer ").count(), 2);
}

#[test]
fn import_idml_linked_converts_each_resolved_link_before_reading_the_next() {
    let frames = [frame(1, 0.0, 0.0, &image(1, PHOTO, None)), frame(2, 100.0, 0.0, &image(2, "file:///tmp/second.png", None))];
    let reads = std::cell::Cell::new(0usize);
    let links_seen = std::cell::RefCell::new(Vec::new());
    let imported = import_idml_linked(
        &package(&frames),
        &|uri| {
            let n = reads.get();
            assert_eq!(links_seen.borrow().len(), n, "prior link must be handed off before reading {uri}");
            reads.set(n + 1);
            Some(vec![uri.len() as u8; 16])
        },
        &Default::default(),
        &|_, _, _| None,
        &|_, asset| {
            let link = asset.link.clone().unwrap_or_default();
            links_seen.borrow_mut().push(link.clone());
            let source =
                designcraft_doc::LinkedSource { path: link, relative: None, document: None, len: asset.data.len(), fingerprint: None, hash: None };
            asset.data = designcraft_doc::AssetData::linked(source);
            asset.storage = designcraft_doc::Storage::Linked;
        },
    )
    .unwrap();
    assert_eq!((reads.get(), links_seen.borrow().len(), imported.document.assets.len()), (2, 2, 2));
    assert!(imported.document.assets.values().all(|a| a.storage == designcraft_doc::Storage::Linked && a.data.embedded_bytes().is_none()));
}

/// A file the reader finds and can't use (it answers with no bytes): its graphics keep the link,
/// a bare name too, and hold no data. They share an asset, which has the preview any one of them
/// stores.
#[test]
fn graphics_of_a_file_that_cannot_be_used_keep_their_link_and_share_a_preview() {
    let png = designcraft_images::png_from_rgba(4, 3, vec![255; 48]).unwrap();
    let preview = std::sync::Arc::new(png);
    for (uri, link) in [(PHOTO, "/photos/wedding day/couple.jpg"), ("couple.jpg", "couple.jpg")] {
        let frames = [frame(1, 0.0, 0.0, &image(1, uri, None)), frame(2, 100.0, 0.0, &image(2, uri, None))];
        for holder in ["im1", "im2"] {
            let previews = std::collections::HashMap::from([(holder.to_string(), std::sync::Arc::clone(&preview))]);
            let d = import_idml_report_with_previews(&package(&frames), &|_| Some(Vec::new()), &previews).unwrap().document;
            assert_eq!(d.assets.len(), 1, "{uri}, {holder}");
            let a = d.assets.values().next().unwrap();
            assert_eq!(a.link.as_deref(), Some(link), "{uri}, {holder}");
            assert!(a.data.is_empty(), "{uri}, {holder}");
            assert_eq!(a.proxy.as_ref().and_then(|p| p.data.embedded_bytes()), Some(&preview), "{uri}, {holder}");
        }
    }
}

#[test]
fn malformed_native_graphic_layer_parents_cannot_cycle_or_overflow_xml_depth() {
    let mut d = import_idml(&package(&[frame(1, 0.0, 0.0, &image(1, PHOTO, None))])).unwrap();
    let Content::Graphic(g) = &mut std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut d.spreads[0]).items[0]).content else {
        panic!("graphic")
    };
    let mut options = designcraft_doc::GraphicLayerOptions::default();
    for i in 0..300usize {
        options.layers.push(std::collections::BTreeMap::from([("Name".into(), format!("Layer {i}"))]));
        options.parents.push(Some(i.saturating_sub(1)));
    }
    options.parents[1] = Some(usize::MAX);
    g.layer_options = Some(Box::new(options));
    let reopened = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(reopened.spreads[0].items[0].graphic().unwrap().layer_options.as_ref().unwrap().layers.len(), 300);
}

#[test]
fn closed_graphic_layer_subtrees_cannot_reorder_native_layers() {
    let mut d = import_idml(&package(&[frame(1, 0.0, 0.0, &image(1, PHOTO, None))])).unwrap();
    let Content::Graphic(g) = &mut std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut d.spreads[0]).items[0]).content else {
        panic!("graphic")
    };
    g.layer_options = Some(Box::new(designcraft_doc::GraphicLayerOptions {
        layers: ["A", "B", "C", "D"].into_iter().map(|name| std::collections::BTreeMap::from([("Name".into(), name.into())])).collect(),
        parents: vec![None, None, Some(0), Some(2)],
        ..Default::default()
    }));
    let reopened = import_idml(&export_idml(&d)).unwrap();
    let options = reopened.spreads[0].items[0].graphic().unwrap().layer_options.as_ref().unwrap();
    assert_eq!(options.layers.iter().map(|a| a["Name"].as_str()).collect::<Vec<_>>(), ["A", "B", "C", "D"]);
    assert_eq!(options.parents, [None, None, None, Some(2)]);
}

#[test]
fn graphic_layer_attributes_from_native_data_cannot_inject_xml_or_self_ids() {
    let mut d = import_idml(&package(&[frame(1, 0.0, 0.0, &image(1, PHOTO, None))])).unwrap();
    let Content::Graphic(g) = &mut std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut d.spreads[0]).items[0]).content else {
        panic!("graphic")
    };
    let attributes = std::collections::BTreeMap::from([
        ("Name".into(), "A < B & C".into()),
        ("Self".into(), "injected-id".into()),
        ("xmlns".into(), "urn:injected".into()),
        ("bad\" injected=\"true".into(), "invalid".into()),
    ]);
    g.layer_options =
        Some(Box::new(designcraft_doc::GraphicLayerOptions { attributes: attributes.clone(), layers: vec![attributes], ..Default::default() }));
    let out = export_idml(&d);
    let xml = zip_text(&out, "Spreads/");
    assert!(!xml.contains("injected-id") && !xml.contains("injected=") && !xml.contains("urn:injected"));
    let back = import_idml(&out).unwrap();
    let Content::Graphic(g) = &back.spreads[0].items[0].content else { panic!("graphic") };
    assert_eq!(g.layer_options.as_ref().unwrap().layers[0]["Name"], "A < B & C");
}

/// (asset, crop, transform) of each graphic, left to right.
fn placements(d: &Document) -> Vec<(AssetId, [f64; 4], designcraft_geom::Affine)> {
    let mut out: Vec<(f64, AssetId, [f64; 4], designcraft_geom::Affine)> = d.spreads[0]
        .items
        .iter()
        .filter_map(|i| match &i.content {
            Content::Graphic(g) => Some((i.xf.translation().x, g.asset, g.crop, g.xf)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, a, c, x)| (a, c, x)).collect()
}

#[test]
fn one_file_placed_several_times_imports_as_one_asset() {
    let bytes = vec![42u8; 300];
    let reads = Cell::new(0);
    let reader = |p: &str| {
        reads.set(reads.get() + 1);
        p.ends_with("couple.jpg").then(|| bytes.clone())
    };
    // Three placements linking the file, and one embedding the same bytes under another path:
    // that one keeps its own asset and path.
    let frames = vec![
        frame(1, 0.0, 1.0, &image(1, PHOTO, None)),
        frame(2, 100.0, 2.0, &image(2, PHOTO, None)),
        frame(3, 200.0, 3.0, &image(3, PHOTO, None)),
        frame(4, 300.0, 4.0, &image(4, "file:/elsewhere/copy.jpg", Some(&bytes))),
    ];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    assert_eq!(reads.get(), 1, "the linked file is read once");
    assert_eq!(d.assets.len(), 2);
    let p = placements(&d);
    assert_eq!(p.iter().map(|(_, c, _)| c[0]).collect::<Vec<_>>(), vec![1.0, 2.0, 3.0, 4.0]);
    let link = |id| d.assets.get(id).and_then(|a| a.link.as_deref());
    let links: Vec<_> = p.iter().map(|(id, _, _)| link(id)).collect();
    assert_eq!(links[..3], [Some("/photos/wedding day/couple.jpg"); 3]);
    assert_eq!(links[3], Some("/elsewhere/copy.jpg"));
    assert!(p[..3].iter().all(|(id, _, _)| *id == p[0].0));

    // Exported linked or embedded, the round trip keeps the two assets and each placement's crop
    // and transform.
    for embed_images in [false, true] {
        let out = export_idml_with(&d, &ExportOptions { embed_images, ..Default::default() });
        let back = import_idml_with(&out, &reader).unwrap();
        assert_eq!(back.assets.len(), 2, "embed_images: {embed_images}");
        let q = placements(&back);
        assert_eq!(q.len(), 4);
        for ((_, c0, x0), (_, c1, x1)) in p.iter().zip(&q) {
            assert_eq!(c0, c1);
            assert!(x0.as_coeffs().iter().zip(x1.as_coeffs()).all(|(a, b)| (a - b).abs() < 1e-6), "{x0:?} {x1:?}");
        }
    }
}

/// An `<SVG>` placement linking `uri`, whose GraphicBounds are `bounds` (left top right bottom).
fn svg(n: usize, uri: &str, bounds: [f64; 4]) -> String {
    let [l, t, r, b] = bounds;
    format!(
        r#"<SVG Self="sv{n}" ItemTransform="1 0 0 1 0 0">
        <Properties><GraphicBounds Left="{l}" Top="{t}" Right="{r}" Bottom="{b}"/></Properties>
        <Link Self="lk{n}" LinkResourceURI="{uri}" LinkResourceFormat="$ID/SVG" StoredState="Normal"/>
      </SVG>"#
    )
}

#[test]
fn placed_svg_with_only_a_viewbox_keeps_its_viewbox_size() {
    const OVERHANG: &str =
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><line x1="-10" y1="50" x2="0" y2="50" stroke="#000"/></svg>"##;
    const SIZED: &str =
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100"><rect width="200" height="100"/></svg>"#;
    let reader = |p: &str| match p {
        "/art/overhang.svg" => Some(OVERHANG.as_bytes().to_vec()),
        "/art/sized.svg" => Some(SIZED.as_bytes().to_vec()),
        "/art/bom.svg" => Some(format!("\u{feff}{OVERHANG}").into_bytes()),
        "/art/junk.svg" => Some(OVERHANG.replace("0 0 200 100", "0 0 junk 200 100").into_bytes()),
        "/art/nested.svg" => Some(format!("<html>{OVERHANG}</html>").into_bytes()),
        _ => None,
    };
    // GraphicBounds are the art's bounds: 211 wide for the overhanging one, placed twice (the second
    // reuses the first's asset); a sized SVG is still stretched onto its bounds. A file that starts
    // with a UTF-8 byte order mark keeps its viewBox size too. A viewBox with a value that is not a
    // number gives no size, so its bounds size it, as they do when the root is not an `svg` element.
    let frames = vec![
        frame(1, 0.0, 0.0, &svg(1, "file:/art/overhang.svg", [-11.0, 0.0, 200.0, 100.0])),
        frame(2, 100.0, 0.0, &svg(2, "file:/art/overhang.svg", [-11.0, 0.0, 200.0, 100.0])),
        frame(3, 200.0, 0.0, &svg(3, "file:/art/sized.svg", [-10.0, 0.0, 200.0, 100.0])),
        frame(4, 300.0, 0.0, &svg(4, "file:/art/bom.svg", [-11.0, 0.0, 200.0, 100.0])),
        frame(5, 400.0, 0.0, &svg(5, "file:/art/junk.svg", [-10.0, 0.0, 200.0, 100.0])),
        frame(6, 500.0, 0.0, &svg(6, "file:/art/nested.svg", [-10.0, 0.0, 200.0, 100.0])),
    ];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    let mut gs: Vec<_> = d.spreads[0]
        .items
        .iter()
        .filter_map(|i| match &i.content {
            Content::Graphic(g) => Some((i.xf.translation().x, g.size, g.xf.translation().x)),
            _ => None,
        })
        .collect();
    gs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let got: Vec<_> = gs.into_iter().map(|(_, size, x)| (size, x)).collect();
    assert_eq!(
        got,
        vec![
            ((200.0, 100.0), -11.0),
            ((200.0, 100.0), -11.0),
            ((210.0, 100.0), -10.0),
            ((200.0, 100.0), -11.0),
            ((210.0, 100.0), -10.0),
            ((210.0, 100.0), -10.0)
        ]
    );
}

/// `PDFAttribute/@PageNumber` (1-based) is read into `Asset.page` (0-based), and the same file at
/// different pages stays apart (#905).
#[test]
fn a_pdf_placement_reads_its_page_number() {
    let bytes = b"%PDF-1.7\n% fixture".to_vec();
    let reader = |p: &str| p.ends_with("insert.pdf").then(|| bytes.clone());
    let frames = vec![pdf_frame(1, 0.0, 2, "CropMedia"), pdf_frame(2, 100.0, 1, "CropMedia"), pdf_frame(3, 200.0, 2, "CropMedia")];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    let p = placements(&d);
    let page = |id| d.assets.get(&id).map(|a| a.page);
    assert_eq!(page(p[0].0), Some(1), "PageNumber=\"2\" is the second page, stored 0-based");
    assert_eq!(page(p[1].0), Some(0), "PageNumber=\"1\" is the first page");
    assert_eq!(p[0].0, p[2].0, "the same file at the same page shares one asset");
    assert_ne!(p[0].0, p[1].0, "the same file at another page is another asset");

    // Exported (linked or embedded), every placement writes its page and crop, page 1 included,
    // and both survive the round trip.
    for embed_images in [false, true] {
        let out = export_idml_with(&d, &ExportOptions { embed_images, ..Default::default() });
        let spreads = super::zip_text(&out, "Spreads/");
        assert_eq!(spreads.matches(r#"PDFCrop="CropMedia""#).count(), 3, "{spreads}");
        assert!(spreads.contains(r#"PageNumber="1""#) && spreads.contains(r#"PageNumber="2""#), "{spreads}");
        let back = import_idml_with(&out, &reader).unwrap();
        let shown: Vec<_> = placements(&back).iter().map(|(id, _, _)| back.assets.get(id).map(|a| (a.page, a.pdf_crop))).collect();
        let (first, second) = (Some((0, PdfCrop::Media)), Some((1, PdfCrop::Media)));
        assert_eq!(shown, vec![second, first, second], "embed_images: {embed_images}");
    }
}

/// Two crops of one linked PDF page are two assets, so each frame keeps its own crop; the same
/// page and crop placed again shares an asset, and the file is read once per page and crop.
#[test]
fn a_pdf_page_placed_with_two_crops_imports_as_two_assets() {
    let bytes = b"%PDF-1.7\n% fixture".to_vec();
    let reads = Cell::new(0);
    let reader = |p: &str| {
        reads.set(reads.get() + 1);
        p.ends_with("insert.pdf").then(|| bytes.clone())
    };
    let frames = vec![pdf_frame(1, 0.0, 1, "CropTrim"), pdf_frame(2, 100.0, 1, "CropMedia"), pdf_frame(3, 200.0, 1, "CropTrim")];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    let p = placements(&d);
    let crop = |id| d.assets.get(&id).map(|a| (a.page, a.pdf_crop));
    assert_eq!(crop(p[0].0), Some((0, PdfCrop::Trim)));
    assert_eq!(crop(p[1].0), Some((0, PdfCrop::Media)));
    assert_ne!(p[0].0, p[1].0, "another crop of the same page is another asset");
    assert_eq!(p[0].0, p[2].0, "the same page and crop share one asset");
    assert_eq!(d.assets.len(), 2);
    assert_eq!(reads.get(), 2);
}

/// A graphic frame showing page 1 of `insert.pdf` cropped to its bounding box, which InDesign
/// recorded as `b` (`GraphicBounds`: x0, y0, x1, y1 in the page's user space). The box's corner
/// sits at `n`, 0 in the frame.
fn content_pdf_frame(n: usize, x: f64, b: [f64; 4]) -> String {
    let [l, t, r, bottom] = b;
    format!(
        r#"<Rectangle Self="r{n}" ItemLayer="L1" ItemTransform="1 0 0 1 {x} 0" ContentType="GraphicType">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 30"/><PathPointType Anchor="40 30"/><PathPointType Anchor="40 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <PDF Self="im{n}" ItemTransform="1 0 0 1 {} {}">
        <Properties><GraphicBounds Left="{l}" Top="{t}" Right="{r}" Bottom="{bottom}"/></Properties>
        <Link Self="lk{n}" LinkResourceURI="file:/art/insert.pdf" LinkResourceFormat="$ID/PDF" StoredState="Normal"/>
        <PDFAttribute PageNumber="1" PDFCrop="CropContentVisibleLayers" TransparentBackground="true"/>
      </PDF>
    </Rectangle>"#,
        n as f64 - l,
        -t
    )
}

/// Each placement of a Bounding Box crop was sized against the box recorded with it. Two boxes
/// for one linked page are two assets, also after a save's compaction; the same box shares one.
/// Export writes each box back as its `GraphicBounds`, with the transform to match, so reading
/// the package again keeps the boxes and where each graphic sits.
#[test]
fn bounding_box_crops_recorded_with_different_boxes_keep_their_own_assets() {
    let bytes = b"%PDF-1.7\n% fixture".to_vec();
    let reader = |p: &str| p.ends_with("insert.pdf").then(|| bytes.clone());
    let (a, b) = ([90.0, 522.0, 130.0, 552.0], [80.0, 512.0, 120.0, 542.0]);
    let frames = vec![content_pdf_frame(1, 0.0, a), content_pdf_frame(2, 100.0, b), content_pdf_frame(3, 200.0, a)];
    let mut d = import_idml_with(&package(&frames), &reader).unwrap();
    let recorded = |d: &Document, id| d.assets.get(&id).and_then(|x| x.pdf_recorded_box);
    let p = placements(&d);
    assert_eq!([recorded(&d, p[0].0), recorded(&d, p[1].0)], [Some(a), Some(b)]);
    assert_ne!(p[0].0, p[1].0, "another recorded box is another asset");
    assert_eq!(p[0].0, p[2].0, "the same box shares one asset");
    d.compact_assets();
    assert_eq!(d.assets.len(), 2, "compaction keeps the two boxes apart");

    let out = export_idml_with(&d, &ExportOptions { embed_images: false, ..Default::default() });
    let spread = super::zip_text(&out, "Spreads/");
    for bounds in
        [r#"<GraphicBounds Left="90" Top="522" Right="130" Bottom="552"/>"#, r#"<GraphicBounds Left="80" Top="512" Right="120" Bottom="542"/>"#]
    {
        assert!(spread.contains(bounds), "{bounds} in {spread}");
    }
    let back = import_idml_with(&out, &reader).unwrap();
    assert_eq!(back.assets.len(), 2);
    let q = placements(&back);
    assert_eq!(q.len(), 3);
    for ((i0, _, x0), (i1, _, x1)) in p.iter().zip(&q) {
        assert_eq!(recorded(&d, *i0), recorded(&back, *i1));
        assert!(x0.as_coeffs().iter().zip(x1.as_coeffs()).all(|(a, b)| (a - b).abs() < 1e-9), "{x0:?} {x1:?}");
    }
}

/// The swatch applied to a placed image (`<Image FillColor FillTint>`) colours a greyscale or
/// bitmap image in InDesign (#1094). Black at 100%, InDesign's own value for an image nobody
/// coloured, and None leave the image as it is, like a missing attribute.
#[test]
fn the_swatch_applied_to_an_image_is_kept() {
    let bytes = vec![42u8; 300];
    let reader = |p: &str| p.ends_with("couple.jpg").then(|| bytes.clone());
    let coloured = |n: usize, attrs: &str| image(n, PHOTO, None).replacen(&format!(r#"Self="im{n}""#), &format!(r#"Self="im{n}" {attrs}"#), 1);
    let frames = vec![
        frame(1, 0.0, 0.0, &coloured(1, r#"FillColor="Color/Brand" FillTint="50""#)),
        frame(2, 100.0, 0.0, &coloured(2, r#"FillColor="Color/Black" FillTint="-1""#)),
        frame(3, 200.0, 0.0, &coloured(3, r#"FillColor="Swatch/None""#)),
        frame(4, 300.0, 0.0, &image(4, PHOTO, None)),
        frame(5, 400.0, 0.0, &coloured(5, r#"FillColor="Color/u9""#)),
        frame(6, 500.0, 0.0, &coloured(6, r#"FillColor="Color/Black" FillTint="40""#)),
    ];
    let fills = |d: &Document| {
        let mut v: Vec<(f64, (String, f32))> = d.spreads[0]
            .items
            .iter()
            .filter_map(|i| match &i.content {
                Content::Graphic(g) => Some((i.xf.translation().x, (g.fill.swatch.clone(), g.fill.tint))),
                _ => None,
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, f)| f).collect::<Vec<_>>()
    };
    let none = || (designcraft_color::swatch::NONE.to_string(), 1.0);
    let want = vec![
        ("Brand".to_string(), 0.5),
        none(),
        none(),
        none(),
        ("C=10 M=20 Y=30 K=40".to_string(), 1.0),
        (designcraft_color::swatch::BLACK.to_string(), 0.4),
    ];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    assert_eq!(fills(&d), want);

    let out = export_idml_with(&d, &ExportOptions::default());
    let spreads = zip_text(&out, "Spreads/");
    let images: Vec<&str> = spreads.split("<Image ").skip(1).map(|s| s.split('>').next().unwrap_or("")).collect();
    assert_eq!(images.len(), 6);
    // Only an image with a swatch says so; none of them gets an invented `Swatch/None`.
    assert_eq!(images.iter().filter(|e| e.contains("FillColor=")).count(), 3, "{images:?}");
    assert!(images.iter().any(|e| e.contains(r#"FillColor="Color/Brand""#) && e.contains(r#"FillTint="50""#)), "{images:?}");
    assert!(!images.iter().any(|e| e.contains("Swatch/None")), "{images:?}");
    assert_eq!(fills(&import_idml_with(&out, &reader).unwrap()), want);
}

/// Past the embedded-image limit an export still succeeds: the images that no longer fit are
/// written as links, and each is named in a warning.
#[test]
fn export_past_the_embed_limit_warns_for_each_image_written_as_a_link() {
    let bytes = vec![42u8; 300];
    let reader = |p: &str| p.ends_with("couple.jpg").then(|| bytes.clone());
    let frames = vec![
        frame(1, 0.0, 1.0, &image(1, PHOTO, None)),
        frame(2, 100.0, 2.0, &image(2, PHOTO, None)),
        frame(3, 200.0, 3.0, &image(3, PHOTO, None)),
        frame(4, 300.0, 4.0, &image(4, "file:/elsewhere/copy.jpg", Some(&bytes))),
    ];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    let opts = ExportOptions { embed_images: true, ..Default::default() };
    // Four placements of 300 bytes each; the limit holds two.
    let (out, warnings) = crate::export::export_with_limit(&d, &opts, 700);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings.iter().all(|w| w.contains("written as a link")), "{warnings:?}");
    assert_eq!(import_idml_with(&out, &reader).unwrap().assets.len(), 2);
    assert!(crate::export::export_with_limit(&d, &opts, 1200).1.is_empty());
}

/// An image with no link of its own is embedded even past the limit: it has no other home, and
/// dropping its data would lose it.
#[test]
fn an_unlinked_image_is_embedded_past_the_embed_limit() {
    let bytes = vec![42u8; 300];
    let reader = |p: &str| p.ends_with("couple.jpg").then(|| bytes.clone());
    let frames = vec![frame(1, 0.0, 1.0, &image(1, PHOTO, None)), frame(2, 100.0, 2.0, &image(2, PHOTO, None))];
    let mut d = import_idml_with(&package(&frames), &reader).unwrap();
    for a in d.assets.values_mut() {
        std::sync::Arc::make_mut(a).link = None;
    }
    let (out, warnings) = crate::export::export_with_limit(&d, &ExportOptions { embed_images: true, ..Default::default() }, 100);
    assert!(warnings.is_empty(), "{warnings:?}");
    let back = import_idml_with(&out, &|_: &str| None).unwrap();
    assert!(!back.assets.is_empty() && back.assets.values().all(|a| a.data.load().unwrap().as_slice() == bytes.as_slice()));
}

/// A PDF-compatible Illustrator file (a PDF with Illustrator private data, as `.ai` files are
/// saved by default) is a PDF: it keeps the placed crop, so a content crop sizes it as InDesign does.
#[test]
fn a_pdf_compatible_illustrator_file_keeps_its_pdf_crop() {
    let bytes = b"%PDF-1.6\n1 0 obj << /AIPrivateData1 2 0 R >> endobj\n% fixture".to_vec();
    let reader = |p: &str| p.ends_with("insert.pdf").then(|| bytes.clone());
    let d = import_idml_with(&package(&[pdf_frame(1, 0.0, 1, "CropContentVisibleLayers")]), &reader).unwrap();
    let p = placements(&d);
    let a = d.assets.get(&p[0].0).unwrap();
    assert_eq!(a.mime, "application/pdf");
    assert_eq!(a.pdf_crop, PdfCrop::ContentVisible);
    assert!(a.content_box_pending(), "the content box is found from the PDF after import");
}

/// A placeable WMF holding one META_STRETCHDIB record of a 2×1 24-bit DIB (red, then blue).
fn wmf_with_bitmap() -> Vec<u8> {
    let mut dib = Vec::new();
    for v in [40u32, 2, 1] {
        dib.extend_from_slice(&v.to_le_bytes());
    }
    dib.extend_from_slice(&[1, 0, 24, 0]);
    dib.extend_from_slice(&[0; 24]);
    dib.extend_from_slice(&[0, 0, 255, 255, 0, 0, 0, 0]);
    let mut w = vec![0xD7, 0xCD, 0xC6, 0x9A];
    w.extend_from_slice(&[0; 18]);
    w.extend_from_slice(&[1, 0, 9, 0, 0, 3]);
    w.extend_from_slice(&[0; 12]);
    let words = (6 + 22 + dib.len()) / 2;
    w.extend_from_slice(&u32::try_from(words).unwrap().to_le_bytes());
    w.extend_from_slice(&0x0F43u16.to_le_bytes());
    w.extend_from_slice(&0x00CC_0020u32.to_le_bytes()); // SRCCOPY
    w.extend_from_slice(&[0; 18]);
    w.extend_from_slice(&dib);
    w.extend_from_slice(&[3, 0, 0, 0, 0, 0]);
    w
}

/// A screenshot pasted into InDesign from the Windows clipboard is an embedded `<WMF>`: it draws
/// the bitmap it holds (#2829), where it used to import as bytes nothing could decode.
#[test]
fn an_embedded_wmf_draws_its_bitmap() {
    let contents = format!("<Contents><![CDATA[{}]]></Contents>", base64_encode(&wmf_with_bitmap()));
    let wmf = format!(
        r#"<WMF Self="wm1" ItemTransform="0.62 0 0 0.6 0 0">
        <Properties>{contents}<GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties>
      </WMF>"#
    );
    let d = import_idml_with(&package(&[frame(1, 0.0, 0.0, &wmf)]), &|_: &str| None).unwrap();
    let Some(Content::Graphic(g)) = d.spreads[0].items.first().map(|i| &i.content) else { panic!("no graphic") };
    let asset = &d.assets[&g.asset];
    assert_eq!((asset.mime.as_str(), asset.pixels), ("image/bmp", Some((2, 1))));
    let rgba = designcraft_images::decode_rgba(asset.data.embedded_bytes().unwrap()).expect("the WMF's bitmap decodes");
    assert_eq!((rgba.get_pixel(0, 0).0, rgba.get_pixel(1, 0).0), ([255, 0, 0, 255], [0, 0, 255, 255]));
    assert_eq!(g.size, (40.0, 30.0));
}

/// Object › Image Color Settings (`ImageRenderingIntent`, `<Properties><Profile>`): an intent and
/// a named profile come in and go back out; `UseColorSettings`, `$ID/None` and `$ID/Embedded`
/// without an intent are no setting, and an image without a setting writes neither. Use
/// Document Default isn't written: a save reports it as a loss.
#[test]
fn image_colour_settings_survive_a_round_trip() {
    use designcraft_color::cms::Intent;
    use designcraft_doc::{ImageColor, ImageProfile};
    const FOGRA: &str = "Coated FOGRA39 (ISO 12647-2:2004)";
    let bytes = vec![42u8; 300];
    let reader = |p: &str| p.ends_with("couple.jpg").then(|| bytes.clone());
    let set = |n: usize, intent: &str, profile: &str| {
        image(n, PHOTO, None).replacen(&format!(r#"Self="im{n}""#), &format!(r#"Self="im{n}" ImageRenderingIntent="{intent}""#), 1).replacen(
            "<Properties>",
            &format!(r#"<Properties><Profile type="string">{profile}</Profile>"#),
            1,
        )
    };
    let frames = vec![
        frame(1, 0.0, 0.0, &set(1, "Perceptual", FOGRA)),
        frame(2, 100.0, 0.0, &set(2, "UseColorSettings", "$ID/None")),
        frame(3, 200.0, 0.0, &set(3, "AbsoluteColorimetric", "$ID/Embedded")),
        frame(4, 300.0, 0.0, &image(4, PHOTO, None)),
        frame(5, 400.0, 0.0, &set(5, "UseColorSettings", "$ID/Embedded")),
    ];
    let colors = |d: &Document| {
        let mut v: Vec<(f64, Option<ImageColor>)> =
            d.spreads[0].items.iter().filter_map(|i| i.graphic().map(|g| (i.xf.translation().x, g.color.clone()))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, c)| c).collect::<Vec<_>>()
    };
    let want = vec![
        Some(ImageColor { profile: ImageProfile::Named(FOGRA.to_string()), intent: Some(Intent::Perceptual) }),
        None,
        Some(ImageColor { profile: ImageProfile::Embedded, intent: Some(Intent::AbsoluteColorimetric) }),
        None,
        None,
    ];
    let d = import_idml_with(&package(&frames), &reader).unwrap();
    assert_eq!(colors(&d), want);
    assert!(!crate::unwritten(&d).color_profiles);

    let out = export_idml_with(&d, &ExportOptions::default());
    let spreads = zip_text(&out, "Spreads/");
    let images: Vec<&str> = spreads.split("<Image ").skip(1).map(|s| s.split('>').next().unwrap_or("")).collect();
    assert_eq!(images.len(), 5);
    assert_eq!(images.iter().filter(|e| e.contains("ImageRenderingIntent=")).count(), 2, "{images:?}");
    assert_eq!(spreads.matches("<Profile").count(), 1, "{spreads}");
    assert!(spreads.contains(&format!(r#"<Profile type="string">{FOGRA}</Profile>"#)), "{spreads}");
    assert_eq!(colors(&import_idml_with(&out, &reader).unwrap()), want);

    let mut d = d;
    for it in &mut std::sync::Arc::make_mut(&mut d.spreads[0]).items {
        if let Content::Graphic(g) = &mut std::sync::Arc::make_mut(it).content {
            g.color = Some(ImageColor { profile: ImageProfile::DocumentDefault, intent: None });
        }
    }
    assert!(crate::unwritten(&d).color_profiles, "Use Document Default is an IDML loss");
    let (_, warnings) = export_idml_report(&d, &ExportOptions::default());
    assert!(warnings.iter().any(|w| w.contains("Use Document Default")), "{warnings:?}");
}

/// A graphic cell is no item, yet its Use Document Default setting is lost on export too.
#[test]
fn a_graphic_cell_using_the_document_default_profile_is_an_unwritten_loss() {
    use designcraft_doc::{Fitting, Graphic, ImageColor, ImageProfile, Story, StoryId, Table};
    let mut d = Document::new(&NewDocument::default());
    assert!(!crate::unwritten(&d).color_profiles);
    let mut story = Story::new(StoryId(900));
    story.insert_table(0, Table::new(901, 1, 1, 0, 0, 100.0));
    let graphic = Graphic {
        layer_options: None,
        asset: AssetId(1),
        size: (10.0, 10.0),
        xf: designcraft_geom::Affine::IDENTITY,
        auto_fit: Fitting::None,
        fit_align: 0,
        crop: [0.0; 4],
        wrap: Default::default(),
        clip: None,
        fill: Default::default(),
        color: Some(ImageColor { profile: ImageProfile::DocumentDefault, intent: None }),
        transparency: Default::default(),
    };
    std::sync::Arc::make_mut(story.tables.get_mut(&901).unwrap()).cells[0].graphic = Some(graphic);
    d.stories.insert(StoryId(900), std::sync::Arc::new(story));
    assert!(crate::unwritten(&d).color_profiles);
}
