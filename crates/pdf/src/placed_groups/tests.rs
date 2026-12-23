use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Dict, Name, Stream};

use super::*;
use designcraft_compose::Cache;

use crate::{BookletOptions, PdfOptions, Standard, export_booklet, export_pdf};

fn assemble(objects: &[String]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.5\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let (xref, size) = (bytes.len(), objects.len() + 1);
    bytes.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer\n<</Size {size}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    bytes
}

/// For every Form XObject reachable from the pages (forms in forms too): whether it has a
/// `/Matrix` (a placed page), whether it still has a `/Group`, and its raw data.
fn forms(bytes: &[u8]) -> Vec<(bool, bool, Vec<u8>)> {
    let pdf = Pdf::new(bytes.to_vec()).unwrap();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn walk(res: &Dict<'_>, out: &mut Vec<(bool, bool, Vec<u8>)>, seen: &mut HashSet<ObjectIdentifier>) {
        let Some(xobjects) = res.get::<Dict<'_>>(b"XObject") else { return };
        for key in xobjects.keys() {
            let Some(form) = xobjects.get::<Stream<'_>>(key.as_ref()) else { continue };
            if form.dict().get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Form") || !seen.insert(form.obj_id()) {
                continue;
            }
            out.push((has_entry(form.dict(), b"Matrix"), has_entry(form.dict(), b"Group"), form.raw_data().into_owned()));
            if let Some(inner) = form.dict().get::<Dict<'_>>(b"Resources") {
                walk(&inner, out, seen);
            }
        }
    }
    for page in pdf.pages().iter() {
        if let Some(res) = page_resources(&pdf, page.raw()) {
            walk(&res, &mut out, &mut seen);
        }
    }
    out
}

/// A page drawing a placed-page form `/P` (its ExtGState `gs`) inside a krilla-style opacity
/// wrapper `/W` (isolated group, no `/Matrix`), and the placed form once more on its own.
fn page_with_placed(gs: &str) -> Vec<u8> {
    let placed = "0 0 1 rg 0 0 100 100 re f";
    let wrapper = "/P Do";
    let page = "q /W Do Q q 2 0 0 2 0 0 cm /P Do Q";
    assemble(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Resources<</XObject<</W 5 0 R/P 6 0 R>>>>/Contents 4 0 R>>".into(),
        format!("<</Length {}>>\nstream\n{page}\nendstream", page.len()),
        format!(
            "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Group<</Type/Group/S/Transparency/I true>>/Resources<</XObject<</P 6 0 R>>>>/Length {}>>\nstream\n{wrapper}\nendstream",
            wrapper.len()
        ),
        format!(
            "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Matrix[1 0 0 1 0 0]/Group<</Type/Group/S/Transparency/I true/CS/DeviceRGB>>/Resources<</ExtGState<</G0 <<{gs}>>>>>>/Length {}>>\nstream\n{placed}\nendstream",
            placed.len()
        ),
    ])
}

#[test]
fn a_placed_page_that_does_not_blend_loses_its_group_and_keeps_its_data() {
    for gs in ["/ca 0.5", "/BM/Normal", "/BM/Compatible/CA 1", "/SMask/None"] {
        let bytes = page_with_placed(gs);
        let before = forms(&bytes);
        let after = forms(&drop_needless_groups(bytes).unwrap());
        assert_eq!(after.len(), 2, "{gs}");
        for ((matrix, group, data), (_, before_group, before_data)) in after.iter().zip(&before) {
            assert!(before_group, "{gs}");
            assert_eq!(data, before_data, "the stream data is copied as it was ({gs})");
            // The wrapper (krilla's opacity group, no /Matrix) keeps its group.
            assert_eq!(*group, !matrix, "{gs}");
        }
    }
}

#[test]
fn a_placed_page_that_blends_keeps_its_group() {
    for gs in ["/BM/Multiply", "/BM[/Screen/Normal]", "/SMask<</S/Luminosity/G 6 0 R>>"] {
        let bytes = page_with_placed(gs);
        let after = drop_needless_groups(bytes.clone()).unwrap();
        assert_eq!(after, bytes, "nothing changes ({gs})");
        assert!(forms(&after).iter().all(|(_, group, _)| *group), "{gs}");
    }
}

#[test]
fn a_knockout_or_blending_form_inside_the_placed_page_keeps_its_group() {
    let inner_draw = "0 1 0 rg 0 0 10 10 re f";
    let outer = "/I Do";
    let page = "/P Do";
    for (group, gs) in [("/K true", ""), ("", "/ExtGState<</G <</BM/Darken>>>>")] {
        let bytes = assemble(&[
            "<</Type/Catalog/Pages 2 0 R>>".into(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Resources<</XObject<</P 5 0 R>>>>/Contents 4 0 R>>".into(),
            format!("<</Length {}>>\nstream\n{page}\nendstream", page.len()),
            format!(
                "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Matrix[1 0 0 1 0 0]/Group<</S/Transparency/I true>>/Resources<</XObject<</I 6 0 R>>>>/Length {}>>\nstream\n{outer}\nendstream",
                outer.len()
            ),
            format!(
                "<</Type/XObject/Subtype/Form/BBox[0 0 10 10]/Group<</S/Transparency{group}>>/Resources<<{gs}>>/Length {}>>\nstream\n{inner_draw}\nendstream",
                inner_draw.len()
            ),
        ]);
        assert_eq!(drop_needless_groups(bytes.clone()).unwrap(), bytes, "{group}{gs}");
    }
}

/// The source's own forms keep their groups, whatever they look like: this one is drawn with Multiply set outside it.
#[test]
fn a_form_of_the_placed_page_itself_keeps_its_group() {
    let (page, outer, inner) = ("/P Do", "/G gs /I Do", "0 1 0 rg 0 0 10 10 re f");
    for mode in ["Multiply", "Normal"] {
        let group = "/Matrix[1 0 0 1 0 0]/Group<</S/Transparency/I true>>";
        let bytes = assemble(&[
            "<</Type/Catalog/Pages 2 0 R>>".into(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Resources<</XObject<</P 5 0 R>>>>/Contents 4 0 R>>".into(),
            format!("<</Length {}>>\nstream\n{page}\nendstream", page.len()),
            format!(
                "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]{group}/Resources<</ExtGState<</G <</BM/{mode}>>>>/XObject<</I 6 0 R>>>>/Length {}>>\nstream\n{outer}\nendstream",
                outer.len()
            ),
            format!("<</Type/XObject/Subtype/Form/BBox[0 0 10 10]{group}/Resources<<>>/Length {}>>\nstream\n{inner}\nendstream", inner.len()),
        ]);
        let groups: Vec<bool> = forms(&drop_needless_groups(bytes).unwrap()).iter().map(|(_, group, _)| *group).collect();
        assert_eq!(groups, [mode == "Multiply", true], "{mode}: the placed page's, then its form's");
    }
}

/// A placed page whose resources are `resources` (its whole `/Resources` entry, or nothing), drawn once. It writes the
/// glyph `a` of the font `/T`, which draws with the graphics state `/G` (object 6).
fn page_with_resources(resources: &str) -> Vec<u8> {
    let (page, placed) = ("/P Do", "0 0 1 rg 0 0 100 100 re f BT /T 50 Tf (a) Tj ET");
    let glyph = "1 0 d0 /G gs 1 0 0 rg 0 0 1 1 re f";
    assemble(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Resources<</ExtGState<</G <</BM/Multiply>>>>/XObject<</P 5 0 R>>>>/Contents 4 0 R>>".into(),
        format!("<</Length {}>>\nstream\n{page}\nendstream", page.len()),
        format!(
            "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Matrix[1 0 0 1 0 0]/Group<</S/Transparency/I true>>{resources}/Length {}>>\nstream\n{placed}\nendstream",
            placed.len()
        ),
        format!("<</Length {}>>\nstream\n{glyph}\nendstream", glyph.len()),
    ])
}

/// A blend can also come from the graphics state of a shading pattern, from the resources of a Type 3 font, and from the
/// page around a form without resources of its own.
#[test]
fn a_blend_in_a_pattern_a_type_3_font_or_inherited_resources_keeps_the_group() {
    let pattern = |bm: &str| {
        format!(
            "/Resources<</Pattern<</S <</PatternType 2/Shading<</ShadingType 2/ColorSpace/DeviceGray/Coords[0 0 1 1]/Function<</FunctionType 2/Domain[0 1]/N 1>>>>/ExtGState<</BM/{bm}>>>>>>>>"
        )
    };
    let font = |bm: &str| {
        format!(
            "/Resources<</Font<</T <</Type/Font/Subtype/Type3/FontBBox[0 0 1 1]/FontMatrix[1 0 0 1 0 0]/CharProcs<</a 6 0 R>>/Encoding<</Differences[97/a]>>/FirstChar 97/LastChar 97/Widths[1]/Resources<</ExtGState<</G <</BM/{bm}>>>>>>>>>>>>"
        )
    };
    for resources in [pattern("Multiply"), font("Multiply"), String::new()] {
        let bytes = page_with_resources(&resources);
        assert_eq!(drop_needless_groups(bytes.clone()).unwrap(), bytes, "{resources}");
    }
    for resources in [pattern("Normal"), font("Normal"), "/Resources<<>>".into()] {
        let after = forms(&drop_needless_groups(page_with_resources(&resources)).unwrap());
        assert_eq!(after.iter().map(|(_, group, _)| *group).collect::<Vec<_>>(), [false], "{resources}");
    }
}

/// A document with a one-page PDF placed `copies` times.
fn placed_document(source: Vec<u8>, copies: usize) -> designcraft_doc::Document {
    use designcraft_doc::{Asset, AssetId, Content, Document, Graphic, Item, ItemId, Shape, SpreadRef};
    let mut doc = Document::new(&Default::default());
    let asset = AssetId(doc.alloc());
    doc.add_asset(Asset {
        id: asset,
        name: "plan.pdf".into(),
        mime: "application/pdf".into(),
        data: designcraft_doc::AssetData::embedded(source),
        ..Default::default()
    });
    for k in 0..copies {
        let x = 20.0 + 150.0 * k as f64;
        let rect = designcraft_geom::Rect::new(x, 40.0, x + 120.0, 160.0);
        let mut item = Item::new(ItemId(doc.alloc()), doc.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(rect));
        item.content = Content::Graphic(Graphic {
            asset,
            size: (100.0, 100.0),
            xf: designcraft_geom::Affine::translate((x, 40.0)),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            layer_options: None,
        });
        doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    }
    doc
}

fn source(gs: &str) -> Vec<u8> {
    // As CAD PDFs start their pages: y flipped, then lines.
    let content = "q 1 0 0 1 0 100 cm 1 0 0 -1 0 0 cm /G0 gs 1 0 0 RG 2 w 10 10 m 90 90 l S Q";
    assemble(&[
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</ExtGState<</G0 <<{gs}>>>>>>/Contents 4 0 R>>"),
        format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
    ])
}

/// The forms of an exported PDF made from placed pages (they have a /Matrix): whether each keeps
/// its group.
fn placed_groups(bytes: &[u8]) -> Vec<bool> {
    forms(bytes).into_iter().filter(|(matrix, _, _)| *matrix).map(|(_, group, _)| group).collect()
}

#[test]
fn an_exported_placed_page_without_blending_has_no_group() {
    // Three placements of one page share one form.
    let doc = placed_document(source("/CA 1/ca 1"), 3);
    let export = |standard| export_pdf(&doc, &Cache::new(), &PdfOptions { standard, ..Default::default() }).unwrap();
    let booklet = export_booklet(&doc, &Cache::new(), &BookletOptions::default()).unwrap().bytes;
    for (kind, bytes) in [("plain", export(Standard::None)), ("PDF/X-4", export(Standard::PdfX4)), ("booklet", booklet)] {
        let groups = placed_groups(&bytes);
        assert!(!groups.is_empty(), "{kind}: the placed page is a form");
        assert!(groups.iter().all(|g| !g), "{kind}: {groups:?}");
    }
}

#[test]
fn an_exported_placed_page_that_multiplies_keeps_its_group() {
    let doc = placed_document(source("/BM/Multiply"), 2);
    let bytes = export_pdf(&doc, &Cache::new(), &PdfOptions::default()).unwrap();
    let groups = placed_groups(&bytes);
    assert!(!groups.is_empty() && groups.iter().all(|g| *g), "{groups:?}");
}
