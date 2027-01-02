//! Equations from IDML in a session: they draw, open for editing with their LaTeX, and go back out.

use designcraft_doc::{Item, StoryId};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const RATIO: &str = r#"<math xmlns="http://www.w3.org/1998/Math/MathML" mathsize="18pt"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"#;
const BOXED: &str = r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><menclose notation="box"><mi>a</mi></menclose></math>"#;

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

/// A 40 × 40 pt frame at `x`, 100 whose drawing is black in its left half: half of it is `ex`
/// sized as MathJax writes, so only a drawing scaled to the frame fills it.
fn math_frame(id: &str, x: f64, mathml: &str) -> String {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="2ex" height="2ex" viewBox="0 -1000 1000 1000"><defs><path id="g" d="M0 0H500V1000H0Z"/></defs><g fill="currentColor" transform="scale(1,-1)"><use xlink:href="#g"/></g></svg>"##;
    let drawing = json!({"height": 20.5, "svg_str": svg}).to_string();
    let points: String = [(0, 0), (0, 40), (40, 40), (40, 0)].iter().map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}"/>"#)).collect();
    format!(
        r#"<Rectangle Self="{id}" ItemTransform="1 0 0 1 {x} 100"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{points}</PathPointArray></GeometryPathType></PathGeometry></Properties><MathObject Self="{id}m" IsMathMLObject="true" AppliedMathMLFontSize="18" MathMLDescription="{}" MathmlSvgData="{}"/></Rectangle>"#,
        escape(mathml),
        escape(&drawing)
    )
}

fn open(items: &str, text: &str) -> (Session, Value) {
    let mut s = Session::new();
    let idml = designcraft_idml::base64_encode(&package(items, text));
    let result = s.execute("file.openIdml", &json!({"base64": idml, "name": "eq.idml"})).unwrap();
    (s, result)
}

fn package(items: &str, text: &str) -> Vec<u8> {
    use std::io::Write;
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="20.2" Self="d">
<DocumentPreference PageWidth="400" PageHeight="400" FacingPages="false"/>
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange PointSize="20">{text}</CharacterStyleRange></ParagraphStyleRange></Story>
<Spread Self="sp1" ItemTransform="1 0 0 1 0 0"><Page Self="p1" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>{items}
<TextFrame Self="t1" ParentStory="s1" PreviousTextFrame="n" NextTextFrame="n" ItemTransform="1 0 0 1 0 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="20 200"/><PathPointType Anchor="20 380"/><PathPointType Anchor="380 380"/><PathPointType Anchor="380 200"/></PathPointArray></GeometryPathType></PathGeometry></Properties></TextFrame></Spread>
</Document>"#
    );
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(b"application/vnd.adobe.indesign-idml-package").unwrap();
    w.start_file("designmap.xml", stored).unwrap();
    w.write_all(designmap.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

/// The equations on the page, then those in the text.
fn equations(s: &Session) -> Vec<Item> {
    let d = &s.doc().unwrap().doc;
    let on_page = d.spreads.iter().flat_map(|sp| sp.items.iter()).filter(|i| i.graphic().is_some()).map(|i| (**i).clone());
    let in_text = d.stories.values().flat_map(|st| st.objects.iter()).map(|o| o.item.clone());
    on_page.chain(in_text).collect()
}

/// Dark pixels in `r` (page points), of all of its pixels.
fn darkness(s: &Session, r: Rect) -> f64 {
    let mut renderer = designcraft_render::Renderer::new();
    renderer.threads = 0;
    let img = renderer.render_page(&s.doc().unwrap().doc, &s.cache, 0, 2.0, false, &Default::default()).unwrap();
    let pixels: Vec<bool> = (r.x0 as u32 * 2..r.x1 as u32 * 2)
        .flat_map(|x| (r.y0 as u32 * 2..r.y1 as u32 * 2).map(move |y| (x, y)))
        .map(|(x, y)| img.pixel(x, y)[0] < 128)
        .collect();
    pixels.iter().filter(|d| **d).count() as f64 / pixels.len() as f64
}

#[test]
fn math_objects_draw_over_their_whole_frame_on_the_page_and_in_text() {
    let (s, _) = open(&math_frame("e1", 100.0, RATIO), &format!("<Content>in </Content>{}", math_frame("e2", 0.0, RATIO)));
    assert_eq!(equations(&s).len(), 2);
    assert!(darkness(&s, Rect::new(101.0, 101.0, 119.0, 139.0)) > 0.95, "the left half of the frame");
    assert!(darkness(&s, Rect::new(121.0, 101.0, 139.0, 139.0)) < 0.05, "the right half");
    // The inline one sits in the text frame's first line: half of its 40 × 40 pt is black.
    let black = darkness(&s, Rect::new(20.0, 195.0, 120.0, 260.0)) * 100.0 * 65.0;
    assert!(black > 780.0 && black < 1000.0, "{black} square points");
}

#[test]
fn a_math_object_opens_for_editing_and_keeps_its_mathml_until_then() {
    let (mut s, _) = open(&math_frame("e1", 100.0, RATIO), "<Content>x</Content>");
    let id = equations(&s)[0].id;
    let equation = crate::math::equation(&s.doc().unwrap().doc, id);
    assert_eq!(equation, Some((r"\frac{a}{b}".to_string(), 18.0)));
    let export = |s: &mut Session| {
        let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
        designcraft_idml::import_idml(&designcraft_idml::base64_decode(&b64)).unwrap()
    };
    let mathml = |d: &designcraft_doc::Document| d.assets.values().find_map(|a| a.equation().map(|e| e.mathml.clone()));
    assert_eq!(mathml(&export(&mut s)).as_deref(), Some(RATIO));

    s.execute("math.insert", &json!({"id": id.0, "latex": r"\frac{a}{c}", "size": 18})).unwrap();
    let edited = &s.doc().unwrap().doc;
    assert_eq!(crate::math::equation(edited, id), Some((r"\frac{a}{c}".to_string(), 18.0)));
    assert_eq!(edited.item(id).unwrap().alt_text, r"\frac{a}{c}");
    assert_eq!(mathml(&export(&mut s)), None, "the old MathML is not the edited equation's");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(mathml(&export(&mut s)).as_deref(), Some(RATIO));
}

/// The native format keeps the MathML, and a relinked drawing is no equation any more.
#[test]
fn the_mathml_is_saved_with_the_document() {
    let (s, _) = open(&math_frame("e1", 100.0, RATIO), "<Content>x</Content>");
    let mut asset = (**s.doc().unwrap().doc.assets.values().next().unwrap()).clone();
    let json = serde_json::to_string(&asset).unwrap();
    let back: designcraft_doc::Asset = serde_json::from_str(&json).unwrap();
    assert_eq!(back.equation().map(|e| e.mathml.as_str()), Some(RATIO));
    asset.set_link(Some("/art/other.svg".into()), None);
    asset.set_link(None, None);
    assert_eq!(asset.equation(), None);
}

#[test]
fn an_equation_outside_the_subset_draws_but_is_not_offered_for_editing() {
    let (s, result) = open(&math_frame("e1", 100.0, BOXED), "<Content>x</Content>");
    let item = &equations(&s)[0];
    assert_eq!(crate::math::equation(&s.doc().unwrap().doc, item.id), None);
    assert!(darkness(&s, Rect::new(101.0, 101.0, 119.0, 139.0)) > 0.95);
    assert!(result["warnings"].to_string().contains("menclose"), "{result}");
}

/// The example of #1332: MathML tagged in a story.
#[test]
fn tagged_mathml_in_a_story_becomes_an_inline_equation() {
    let tagged = format!(
        r#"<Content>The ratio </Content><XMLElement Self="x1" MarkupTag="XMLTag/math"><Content>{}</Content></XMLElement><Content> is positive.</Content>"#,
        escape(r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"#)
    );
    let (s, _) = open("", &tagged);
    let d = &s.doc().unwrap().doc;
    let story: &designcraft_doc::Story = d.stories.values().next().unwrap();
    assert_ne!(story.id, StoryId(0));
    assert_eq!(story.text, format!("The ratio {} is positive.", designcraft_doc::OBJECT_MARK));
    // The item `math.insert` makes at the type size of the text.
    let found = equations(&s);
    let [item] = found.as_slice() else { panic!("{found:?}") };
    let (svg, size) = crate::math::to_svg(r"\frac{a}{b}", 20.0);
    assert_eq!((item.name.as_str(), item.alt_text.as_str()), ("Math", r"\frac{a}{b}"));
    assert_eq!(item.graphic().unwrap().size, size);
    assert_eq!(d.assets[&item.graphic().unwrap().asset].data.load().unwrap().as_slice(), svg.as_slice());
}

fn tagged(mathml: &str) -> String {
    format!(r#"<XMLElement Self="x1" MarkupTag="XMLTag/math"><Content>{}</Content></XMLElement>"#, escape(mathml))
}

/// Packaging links the placed files to copies; an equation stays embedded in both documents, as a
/// link would lose its MathML.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_package_keeps_the_mathml_of_its_equations() {
    let (mut s, _) = open(&math_frame("e1", 100.0, BOXED), &tagged(RATIO));
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("package");
    let packed = s.execute("file.package", &json!({"dir": out, "idml": true, "pdf": false})).unwrap();
    let mathml = |d: &designcraft_doc::Document| {
        let mut all: Vec<String> = d.assets.values().filter_map(|a| a.equation().map(|e| e.mathml.clone())).collect();
        all.sort();
        all
    };
    let open_copy = |extension: &str| {
        let files = packed["files"].as_array().unwrap();
        let path = files.iter().filter_map(Value::as_str).find(|f| f.ends_with(extension)).unwrap();
        let mut copy = Session::new();
        copy.execute("file.open", &json!({"path": path})).unwrap();
        mathml(&copy.doc().unwrap().doc)
    };
    let kept = mathml(&s.doc().unwrap().doc);
    assert_eq!(kept.len(), 2);
    assert_eq!(open_copy(".designcraft"), kept);
    assert_eq!(open_copy(".idml"), kept);
}

/// Placing a page says which of its equations stayed text, whether the file's links are embedded
/// or kept.
#[test]
fn placing_a_page_reports_the_equations_that_stay_text() {
    let idml = designcraft_idml::base64_encode(&package("", &tagged(BOXED)));
    for embed in [true, false] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let placed = s.execute("file.place", &json!({"base64": idml, "name": "eq.idml", "embed": embed})).unwrap();
        assert!(placed["warnings"].to_string().contains("menclose"), "embed {embed}: {placed}");
    }
}

/// An equation in text is edited where it is, at its own size, and the old MathML goes.
#[test]
fn an_inline_equation_is_edited_in_place() {
    // In the text itself, and inside a group anchored in it.
    let grouped = format!(r#"<Group Self="g1" ItemTransform="1 0 0 1 0 0">{}</Group>"#, math_frame("e1", 0.0, RATIO));
    for (inline, size) in [(tagged(RATIO), 20.0), (grouped, 18.0)] {
        let (mut s, _) = open("", &format!("<Content>in </Content>{inline}<Content> text</Content>"));
        let inline = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.anchored_items().into_iter().find(|(_, i)| i.graphic().is_some()).map(|(_, i)| i.clone()).unwrap()
        };
        let text = |s: &Session| s.doc().unwrap().doc.stories.values().map(|st| st.text.clone()).collect::<String>();
        let (before, words) = (inline(&s), text(&s));
        assert_eq!(crate::math::equation(&s.doc().unwrap().doc, before.id), Some((r"\frac{a}{b}".to_string(), size)));

        let latex = r"\frac{a}{b+c}";
        s.execute("math.insert", &json!({"id": before.id.0, "latex": latex})).unwrap();
        let after = inline(&s);
        assert_eq!((after.id, after.alt_text.as_str(), text(&s)), (before.id, latex, words));
        let d = &s.doc().unwrap().doc;
        let asset = &d.assets[&after.graphic().unwrap().asset];
        assert_eq!(asset.data.load().unwrap().as_slice(), crate::math::to_svg(latex, size).0.as_slice());
        assert_eq!(asset.equation(), None);
        assert_eq!(after.graphic().unwrap().size, after.path.bounds().map(|b| (b.width(), b.height())).unwrap());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(inline(&s), before);
    }
}

/// A document whose story tagged `story` holds what `xml` has for it.
fn import_xml(story: &str) -> (Session, Value) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Old", "caret": false})).unwrap();
    s.execute("xml.tag", &json!({"tag": "story", "ids": [f["id"]]})).unwrap();
    s.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": 3})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Large", "chars": {"size": 30}})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Large"})).unwrap();
    let xml = format!(r#"<Root xmlns:m="http://www.w3.org/1998/Math/MathML"><story>{story}</story></Root>"#);
    let result = s.execute("file.importXml", &json!({"text": xml})).unwrap();
    assert_eq!(result["placed"], 1);
    (s, result)
}

fn story_of(s: &Session) -> designcraft_doc::Story {
    s.doc().unwrap().doc.stories.values().find(|st| !st.is_empty()).map(|st| (**st).clone()).unwrap()
}

#[test]
fn xml_import_reads_math_elements_as_inline_equations() {
    let mark = designcraft_doc::OBJECT_MARK;
    let other = r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><msqrt><mi>x</mi></msqrt></math>"#;
    let prefixed = "<m:math><m:msqrt><m:mi>x</m:mi></m:msqrt></m:math>";
    for (xml, text, latex) in [
        (format!("The ratio {RATIO} is positive, {other}."), format!("The ratio {mark} is positive, {mark}."), &[r"\frac{a}{b}", r"\sqrt{x}"][..]),
        (format!("<p>Root {prefixed}</p>{RATIO}<p>end</p>"), format!("Root {mark}\n{mark}\nend"), &[r"\sqrt{x}", r"\frac{a}{b}"][..]),
    ] {
        let (mut s, result) = import_xml(&xml);
        assert_eq!(result["warnings"], json!([]));
        let story = story_of(&s);
        assert_eq!(story.text, text);
        let d = &s.doc().unwrap().doc;
        let found: Vec<(String, f64)> = story.objects.iter().map(|o| crate::math::equation(d, o.item.id).unwrap()).collect();
        let want: Vec<(String, f64)> = latex.iter().map(|l| ((*l).to_string(), 30.0)).collect();
        assert_eq!(found, want, "each in its place, at the size of the text");
        assert!(story.objects.iter().all(|o| o.item.name == "Math" && latex.contains(&o.item.alt_text.as_str())));
        // Its MathML goes out with an IDML copy, and it opens for editing.
        let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
        let back = designcraft_idml::import_idml(&designcraft_idml::base64_decode(&b64)).unwrap();
        let mathml: Vec<&str> = back.assets.values().filter_map(|a| a.equation()).map(|e| e.mathml.as_str()).collect();
        assert!(mathml.len() == 2 && mathml.iter().all(|m| crate::math::mathml::to_latex(m).is_ok()), "{mathml:?}");
        let id = story.objects[0].item.id;
        s.execute("math.insert", &json!({"id": id.0, "latex": "y"})).unwrap();
        assert_eq!(story_of(&s).objects[0].item.alt_text, "y");
    }
}

/// What can't be converted keeps its text, and the result says so, in a few lines however many.
#[test]
fn xml_import_keeps_the_text_of_math_it_cannot_convert() {
    let (s, result) = import_xml(&format!("in {BOXED} text"));
    assert_eq!(story_of(&s).text, "in a text");
    assert!(result["warnings"].to_string().contains("menclose"), "{result}");

    // An entity only a DTD defines would be missing from the equation.
    let (s, result) = import_xml("<m:math><m:mo>&sum;</m:mo><m:mi>n</m:mi></m:math>");
    assert!(story_of(&s).objects.is_empty());
    assert!(result["warnings"].to_string().contains("sum"), "{result}");

    // An element of that name in no namespace is the user's own tag.
    let (s, result) = import_xml("<math>x + y</math>");
    assert_eq!((story_of(&s).text.as_str(), &result["warnings"]), ("x + y", &json!([])));

    let (_, result) = import_xml(&BOXED.repeat(200));
    let lines = result["warnings"].as_array().unwrap().len();
    assert!(lines > 1 && lines < 50, "{lines}");
}
