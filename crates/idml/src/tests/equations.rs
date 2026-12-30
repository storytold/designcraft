//! Equations: `MathObject` (InDesign 20 and later), SVGs marked as equations, and MathML tagged
//! in the text.

use designcraft_doc::{Asset, EquationSource, Item};

use super::*;

/// The shape of MathJax's output: `ex` sizes, glyphs as reused paths.
const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="2ex" height="4ex" viewBox="0 -750 500 1000"><defs><path id="g" d="M0 0H400V700H0Z"/></defs><g fill="currentColor" transform="scale(1,-1)"><use xlink:href="#g"/></g></svg>"##;
/// With what a rewrite would lose: a line break, an entity, quotes, an odd attribute.
const MATHML: &str =
    "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" mathsize=\"15pt\">\n\t<mfrac id='a-1'><mi>a</mi><mrow><mo>&lt;</mo></mrow></mfrac></math>";

fn escape(s: &str) -> String {
    let mut out = String::new();
    crate::xml::escape_into(&mut out, s, true);
    out
}

fn svg_json() -> String {
    format!(r#"{{"height":37.5,"svg_str":{}}}"#, serde_json::to_string(DRAWING).unwrap())
}

fn math_object(mathml: &str, json: &str) -> String {
    format!(
        r#"<MathObject Self="mo" IsMathMLObject="true" AppliedMathMLFontSize="15.5" AppliedMathMLRgbColor="0 0 0" TintValue="80" MathMLDescription="{}" MathmlSvgData="{}"><Properties><AppliedMathMLSwatch type="enumeration">Nothing</AppliedMathMLSwatch></Properties></MathObject>"#,
        escape(mathml),
        escape(json)
    )
}

/// A 40 × 30 frame with its top left at 5, -30 in its own space, holding `content`.
fn frame(content: &str) -> String {
    format!(
        r#"<Rectangle Self="eq" ItemLayer="L1" ItemTransform="1 0 0 1 100 100" ContentType="Unassigned">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="5 -30"/><PathPointType Anchor="5 0"/><PathPointType Anchor="45 0"/><PathPointType Anchor="45 -30"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      {content}
    </Rectangle>"#
    )
}

fn package(items: &str, story: &str) -> Vec<u8> {
    let spread = SPREAD.replace("</Spread>", &format!("{items}</Spread>"));
    let story = STORY.replace("<Content>bold</Content>", story);
    assert!(items.is_empty() || spread != SPREAD);
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", &story),
    ])
}

/// Imported with a typesetter that knows every equation without a `menclose`; its LaTeX is the
/// MathML it was given and the size.
fn import(bytes: &[u8]) -> Imported {
    let typeset = |mathml: &str, size: f64| {
        if mathml.contains("menclose") {
            return Err("the element menclose".to_string());
        }
        Ok(TypesetEquation { latex: format!("{mathml} at {size}"), svg: b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(), size: (20.0, 10.0) })
    };
    import_idml_linked(bytes, &|_| None, &Default::default(), &|_, _, _| None, Some(&typeset), &|_, _| {}).unwrap()
}

/// The equations on the pages and in the text.
fn equations(d: &Document) -> Vec<(Item, Asset)> {
    let mut out = Vec::new();
    for it in d.placed_items() {
        if let Some(a) = it.graphic().and_then(|g| d.assets.get(&g.asset)).filter(|a| a.mime == "image/svg+xml") {
            out.push((it.clone(), (**a).clone()));
        }
    }
    out
}

fn source(a: &Asset) -> &EquationSource {
    a.equation().unwrap()
}

#[test]
fn a_math_object_shows_its_drawing_in_its_frame() {
    let object = frame(&math_object(MATHML, &svg_json()));
    let inline = format!("<Content>bold</Content>{object}");
    for (bytes, place) in [(package(&object, "<Content>bold</Content>"), "frame"), (package("", &inline), "inline")] {
        let d = import_idml(&bytes).unwrap();
        let found = equations(&d);
        let [(item, asset)] = found.as_slice() else { panic!("{place}: {found:?}") };
        assert_eq!(asset.data.load().unwrap().as_slice(), DRAWING.as_bytes(), "{place}");
        // The drawing spans the frame, whatever size it states for itself.
        let g = item.graphic().unwrap();
        let drawn = g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
        assert_eq!(drawn, Rect::new(5.0, -30.0, 45.0, 0.0), "{place}");
        let eq = source(asset);
        assert_eq!((eq.mathml.as_str(), eq.font_size, eq.tint, eq.drawing_height), (MATHML, Some(15.5), Some(80.0), Some(37.5)), "{place}");
        assert_eq!((eq.rgb.as_deref(), &eq.swatch, eq.placed_svg), (Some("0 0 0"), &None, false), "{place}");
        assert_eq!(d.stories.values().map(|s| s.objects.len()).sum::<usize>(), usize::from(place == "inline"));
    }
}

#[test]
fn a_convertible_equation_gets_its_latex_and_another_keeps_its_drawing() {
    let imported = import(&package(&frame(&math_object(MATHML, &svg_json())), "<Content>x</Content>"));
    let found = equations(&imported.document);
    assert_eq!(found[0].0.alt_text, format!("{MATHML} at 15.5"));
    assert_eq!(found[0].1.data.load().unwrap().as_slice(), DRAWING.as_bytes(), "InDesign's drawing stays until it is edited");
    assert!(imported.warnings.iter().all(|w| !w.contains("equation")), "{:?}", imported.warnings);

    // The file's own alt text wins.
    let alt = r#"<ObjectExportOption AltTextSourceType="SourceCustom" CustomAltText="a ratio"/>"#;
    let imported = import(&package(&frame(&format!("{alt}{}", math_object(MATHML, &svg_json()))), "<Content>x</Content>"));
    assert_eq!(equations(&imported.document)[0].0.alt_text, "a ratio");

    let boxed = "<math><menclose/></math>";
    let imported = import(&package(&frame(&math_object(boxed, &svg_json())), "<Content>x</Content>"));
    let (item, asset) = &equations(&imported.document)[0];
    assert_eq!((item.alt_text.as_str(), source(asset).mathml.as_str()), ("", boxed));
    assert_eq!(asset.data.load().unwrap().as_slice(), DRAWING.as_bytes());
    assert!(imported.warnings.iter().any(|w| w.contains("the element menclose")), "{:?}", imported.warnings);
}

/// A drawing that can't be read is made again from the MathML; without that the MathML is still
/// kept, and the import says the equation doesn't show.
#[test]
fn an_unreadable_drawing_is_typeset_again() {
    for json in ["", "{", r#"{"height":3}"#, r#"{"svg_str":"not a drawing"}"#, r#"[1]"#] {
        let bytes = package(&frame(&math_object(MATHML, json)), "<Content>x</Content>");
        let imported = import(&bytes);
        let (item, asset) = &equations(&imported.document)[0];
        assert!(asset.data.load().unwrap().starts_with(b"<svg"), "{json}");
        // Its own size, at the frame's top left.
        assert_eq!(item.graphic().unwrap().size, (20.0, 10.0), "{json}");

        let plain = import_idml_report(&bytes, &|_| None).unwrap();
        let (_, asset) = &equations(&plain.document)[0];
        assert_eq!(source(asset).mathml, MATHML, "{json}");
        assert!(plain.warnings.iter().any(|w| w.contains("equation") && w.contains("mo")), "{json}: {:?}", plain.warnings);
    }
}

#[test]
fn equations_that_look_the_same_stay_apart() {
    let one = frame(&math_object("<math><mi>Σ</mi></math>", &svg_json()));
    let two = frame(&math_object("<math><mo>∑</mo></math>", &svg_json())).replace(r#"Self="eq""#, r#"Self="eq2""#);
    let d = import_idml(&package(&format!("{one}{two}"), "<Content>x</Content>")).unwrap();
    let kept: Vec<String> = equations(&d).iter().map(|(_, a)| source(a).mathml.clone()).collect();
    assert_eq!(kept, ["<math><mi>Σ</mi></math>", "<math><mo>∑</mo></math>"]);
}

fn story_text(d: &Document) -> String {
    d.stories.values().map(|s| s.text.as_str()).collect()
}

#[test]
fn tagged_mathml_in_the_text_becomes_an_inline_equation() {
    let mark = designcraft_doc::OBJECT_MARK;
    // As text in one tagged element, and as elements each tagged with its MathML name.
    let written = r#"<XMLElement Self="x1" MarkupTag="XMLTag/math"><Content>&lt;math>&lt;mi>a&lt;/mi>&lt;/math></Content></XMLElement>"#;
    let nested = r#"<XMLElement Self="x1" MarkupTag="XMLTag/mml%3amath"><XMLAttribute Self="xa" Name="display" Value="block"/><XMLElement Self="x2" MarkupTag="XMLTag/mi"><Content>a</Content></XMLElement></XMLElement>"#;
    for (tagged, latex) in [(written, "<math><mi>a</mi></math> at 14"), (nested, "<math display=\"block\"><mi>a</mi></math> at 14")] {
        let imported = import(&package("", &format!("<Content>ratio </Content>{tagged}<Content> is</Content>")));
        let d = &imported.document;
        assert!(story_text(d).contains(&format!("ratio {mark} is")), "{:?}", story_text(d));
        let (item, asset) = &equations(d)[0];
        assert_eq!((item.alt_text.as_str(), item.name.as_str(), asset.name.as_str()), (latex, "Math", "math.svg"));
        assert_eq!(item.bounds().size(), designcraft_geom::Size::new(20.0, 10.0));
        // Its MathML goes back out and in again.
        let mathml = latex.strip_suffix(" at 14").unwrap();
        assert_eq!((source(asset).mathml.as_str(), source(asset).font_size), (mathml, Some(14.0)));
        let bytes = export_idml(d);
        assert_eq!(exported(&bytes, "Stories/", "MathObject", "MathMLDescription").as_deref(), Some(mathml));
        assert_eq!(source(&equations(&import_idml(&bytes).unwrap())[0].1), source(asset));
    }
}

/// Text that only looks like it, or that can't be converted, is not touched.
#[test]
fn other_tagged_text_stays_text() {
    let boxed = "&lt;math>&lt;menclose/>&lt;/math>";
    for (tagged, text, warned) in [
        (format!(r#"<XMLElement Self="x1" MarkupTag="XMLTag/math"><Content>{boxed}</Content></XMLElement>"#), "<math><menclose/></math>", true),
        (r#"<XMLElement Self="x1" MarkupTag="XMLTag/title"><Content>a title</Content></XMLElement>"#.to_string(), "a title", false),
        ("<Content>&lt;math>&lt;/math></Content>".to_string(), "<math></math>", false),
    ] {
        let imported = import(&package("", &tagged));
        assert!(story_text(&imported.document).contains(text), "{:?}", story_text(&imported.document));
        assert!(equations(&imported.document).is_empty());
        assert_eq!(imported.warnings.iter().any(|w| w.contains("menclose")), warned, "{:?}", imported.warnings);
    }
}

/// The value of `attr` in the first `element` of a package's `prefix` parts, as a parser reads it.
fn exported(bytes: &[u8], prefix: &str, element: &str, attr: &str) -> Option<String> {
    let text = zip_text(bytes, prefix);
    let from = text.find(&format!("<{element} "))?;
    let tag = &text[from..from + text[from..].find('>')?];
    let xml = crate::xml::parse(format!("{}/>", tag.trim_end_matches('/')).as_bytes()).unwrap();
    xml.get(attr).map(str::to_string)
}

#[test]
fn math_objects_round_trip_with_their_mathml_unchanged() {
    let swatch = math_object(MATHML, &svg_json()).replace(r#"type="enumeration">Nothing"#, r#"type="object">Color/Black"#);
    let inline = format!("<Content>x</Content>{}", frame(&math_object(MATHML, &svg_json())));
    let d = import_idml(&package(&frame(&swatch), &inline)).unwrap();
    let bytes = export_idml(&d);
    for part in ["Spreads/", "Stories/"] {
        assert_eq!(exported(&bytes, part, "MathObject", "MathMLDescription").as_deref(), Some(MATHML), "{part}");
    }
    let back = import_idml(&bytes).unwrap();
    let (before, after) = (equations(&d), equations(&back));
    assert_eq!((before.len(), after.len()), (2, 2));
    for ((a, x), (b, y)) in before.iter().zip(&after) {
        assert_eq!((a.bounds(), x.equation(), &x.data), (b.bounds(), y.equation(), &y.data));
    }
    assert_eq!(source(&after[0].1).swatch.as_deref(), Some("[Black]"));
    // Every part says it is of the first version that has the element; without one nothing changes.
    let versions = |bytes: &[u8]| {
        let all = zip_text(bytes, "");
        (all.matches(r#"DOMVersion="16.0""#).count(), all.matches(r#"DOMVersion="20.0""#).count())
    };
    let plain = versions(&export_idml(&import_idml(&fixture()).unwrap()));
    assert_eq!(plain.1, 0);
    assert_eq!(versions(&bytes), (0, plain.0));
}

#[test]
fn an_svg_marked_as_an_equation_round_trips() {
    let svg = format!(
        r#"<SVG Self="sv" IsMathMLObject="true" MathMLDescription="{}" ItemTransform="1 0 0 1 5 -30"><Properties><AppliedMathMLSwatch type="object">Color/Black</AppliedMathMLSwatch><Contents><![CDATA[{}]]></Contents><GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties></SVG>"#,
        escape(MATHML),
        base64_encode(DRAWING.as_bytes())
    );
    let d = import_idml(&package(&frame(&svg), "<Content>x</Content>")).unwrap();
    let found = equations(&d);
    assert!(source(&found[0].1).placed_svg);
    assert_eq!(source(&found[0].1).swatch.as_deref(), Some("[Black]"));
    assert_eq!(source(&found[0].1).mathml, MATHML);
    let bytes = export_idml(&d);
    assert_eq!(exported(&bytes, "Spreads/", "SVG", "IsMathMLObject").as_deref(), Some("true"));
    assert_eq!(equations(&import_idml(&bytes).unwrap())[0].1.equation(), found[0].1.equation());
}

/// A math object has no transform or clipping of its own: a drawing moved inside its frame is
/// written as a placed SVG, where it is, with its MathML.
#[test]
fn a_drawing_moved_inside_its_frame_is_written_as_an_svg() {
    let object = math_object(MATHML, &svg_json()).replace(r#"type="enumeration">Nothing"#, r#"type="object">Color/Black"#);
    let mut d = import_idml(&package(&frame(&object), "<Content>x</Content>")).unwrap();
    let id = equations(&d)[0].0.id;
    let Some(designcraft_doc::Content::Graphic(g)) = d.item_mut(id).map(|i| &mut i.content) else { panic!() };
    g.xf = designcraft_geom::Affine::translate((7.0, 0.0)) * g.xf;
    let xf = g.xf;
    let bytes = export_idml(&d);
    assert!(!zip_text(&bytes, "Spreads/").contains("MathObject"));
    let back = equations(&import_idml(&bytes).unwrap());
    assert_eq!(back[0].0.graphic().unwrap().xf, xf);
    assert_eq!((source(&back[0].1).mathml.as_str(), source(&back[0].1).swatch.as_deref()), (MATHML, Some("[Black]")));
}

/// Tagged MathML can hold whole paragraphs: the breaks between its lines go, the one that ends
/// its paragraph stays, and so does the paragraph's format.
#[test]
fn tagged_mathml_over_paragraphs_keeps_the_paragraph_it_ends() {
    let line = |text: &str| {
        format!(
            r#"<ParagraphStyleRange Justification="CenterAlign"><CharacterStyleRange PointSize="30"><Content>{text}</Content><Br/></CharacterStyleRange></ParagraphStyleRange>"#
        )
    };
    let tagged = format!(r#"<XMLElement Self="x1" MarkupTag="XMLTag/math">{}{}</XMLElement>"#, line("&lt;math>"), line("&lt;mi>a&lt;/mi>&lt;/math>"));
    let story = format!(
        r#"<?xml version="1.0"?><idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">{tagged}<ParagraphStyleRange><CharacterStyleRange><Content>after</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#
    );
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import(&bytes).document;
    let story = d.stories.values().next().unwrap();
    assert_eq!(story.text, format!("{}\nafter", designcraft_doc::OBJECT_MARK));
    assert_eq!(story.objects[0].item.alt_text, "<math>\n<mi>a</mi></math> at 30");
    let align = |i: usize| story.paras[i].para.align;
    assert!(align(0).is_some() && align(0) != align(1), "{:?}", story.paras);
}

/// The break after the MathML can be in a range of its own that sends what follows to the next frame.
#[test]
fn the_break_that_ends_tagged_mathml_keeps_its_kind() {
    let range = |attrs: &str, inner: &str| format!("<CharacterStyleRange {attrs}>{inner}</CharacterStyleRange>");
    let mathml = range(r#"PointSize="30""#, "<Content>&lt;math>&lt;/math></Content>");
    let end = range(r#"ParagraphBreakType="NextFrame""#, "<Br/>");
    let tagged = format!(r#"<XMLElement Self="x1" MarkupTag="XMLTag/math">{mathml}{end}</XMLElement><Content>after</Content>"#);
    let text = story_text(&import(&package("", &tagged)).document);
    let want = format!("{}{}\nafter", designcraft_doc::OBJECT_MARK, designcraft_doc::FRAME_BREAK);
    assert!(text.contains(&want), "{text:?}");
}

/// What can't be converted is said about its own story too, also from a table cell, and there it is
/// named however many equations other stories have.
#[test]
fn equation_warnings_belong_to_their_story() {
    let tagged = r#"<XMLElement Self="x1" MarkupTag="XMLTag/math"><Content>&lt;math>&lt;menclose/>&lt;/math></Content></XMLElement>"#;
    let cell = format!(
        r#"<Table Self="tb" HeaderRowCount="0" FooterRowCount="0" BodyRowCount="1" ColumnCount="1"><Row Self="r0" Name="0"/><Column Self="c0" Name="0"/><Cell Self="ce" Name="0:0" RowSpan="1" ColumnSpan="1"><ParagraphStyleRange><CharacterStyleRange>{tagged}</CharacterStyleRange></ParagraphStyleRange></Cell></Table>"#
    );
    for story in [tagged, &cell] {
        let imported = import(&package("", story));
        let sid = imported.story_ids["s1"];
        assert!(imported.story_warnings[&sid].iter().any(|w| w.contains("menclose")), "{:?}", imported.story_warnings);
        assert!(imported.warnings.iter().any(|w| w.contains("menclose")), "{:?}", imported.warnings);
    }
    // Those on the page are no story's.
    let boxed = frame(&math_object("<math><menclose/></math>", &svg_json()));
    assert!(import(&package(&boxed, "<Content>x</Content>")).story_warnings.is_empty());
    let imported = import(&package("", &tagged.repeat(200)));
    let lines = imported.story_warnings[&imported.story_ids["s1"]].len();
    assert!(lines > 1 && lines < 50, "{lines}");
}

/// A file full of equations that can't be read gets a few lines about them, not one each.
#[test]
fn unreadable_equations_do_not_flood_the_warnings() {
    let many: String =
        (0..200).map(|i| frame(&math_object("<math><menclose/></math>", &svg_json())).replace(r#"Self="eq""#, &format!(r#"Self="eq{i}""#))).collect();
    let imported = import(&package(&many, "<Content>x</Content>"));
    let lines = imported.warnings.iter().filter(|w| w.contains("equation")).count();
    assert!(lines > 1 && lines < 50, "{lines}");
    assert!(imported.warnings.iter().any(|w| w.contains("more equation")));
}

/// White space the MathML doesn't start with says nothing of its size, wherever it stands.
#[test]
fn an_equation_takes_the_size_of_its_own_text() {
    let range = |size: u32, text: &str| format!(r#"<CharacterStyleRange PointSize="{size}"><Content>{text}</Content></CharacterStyleRange>"#);
    let mathml = "&lt;math>&lt;/math>";
    for (before, after) in [(" \t", ""), ("\u{FEFF}", ""), ("", " ")] {
        let ranges = format!("{}{}{}", range(8, before), range(30, mathml), range(8, after));
        let d = import(&package("", &format!(r#"<XMLElement Self="x1" MarkupTag="XMLTag/math">{ranges}</XMLElement>"#))).document;
        assert_eq!(source(&equations(&d)[0].1).font_size, Some(30.0), "{before:?} {after:?}");
    }
}

/// An equation inside several tagged elements is refused once, and one beside another is no
/// reason to refuse the element around both.
#[test]
fn a_wrapped_equation_is_refused_once() {
    let tag = |id: &str, inner: &str| format!(r#"<XMLElement Self="{id}" MarkupTag="XMLTag/wrap">{inner}</XMLElement>"#);
    let boxed = tag("x1", "<Content>&lt;math>&lt;menclose/>&lt;/math></Content>");
    let imported = import(&package("", &tag("x3", &tag("x2", &boxed))));
    let lines: Vec<&String> = imported.warnings.iter().filter(|w| w.contains("MathML")).collect();
    assert!(matches!(lines.as_slice(), [line] if line.contains("x1")), "{lines:?}");
    assert_eq!(story_text(&imported.document).matches("<math><menclose/></math>").count(), 1);
}

/// Renaming the swatch that colours an equation renames it in the file too.
#[test]
fn a_renamed_swatch_stays_the_equations() {
    let object = math_object(MATHML, &svg_json()).replace(r#"type="enumeration">Nothing"#, r#"type="object">Color/Brand"#);
    let mut d = import_idml(&package(&frame(&object), "<Content>x</Content>")).unwrap();
    assert_eq!(source(&equations(&d)[0].1).swatch.as_deref(), Some("Brand"));
    d.swatches.iter_mut().find(|w| w.name == "Brand").unwrap().name = "Sea".into();
    d.rename_swatch_refs("Brand", "Sea");
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(source(&equations(&back)[0].1).swatch.as_deref(), Some("Sea"));
}
