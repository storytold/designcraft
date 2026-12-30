//! The hostile-input sweep: packages built to take the importer down. Each is read on a 2 MiB
//! stack, a thread's default, in the debug build where frames are largest; an overflow aborts
//! the whole test run.

use super::*;

fn import_on_a_small_stack(idml: Vec<u8>) -> Result<Imported> {
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    thread.spawn(move || import_idml_report(&idml, &|_| None)).unwrap().join().unwrap()
}

/// `core` inside `n` copies of `open` … `close`.
fn nest(open: &str, close: &str, n: usize, core: &str) -> String {
    format!("{}{core}{}", open.repeat(n), close.repeat(n))
}

const RANGE: &str = "<CharacterStyleRange><Content>deepest</Content></CharacterStyleRange>";
const TABLE: (&str, &str) = (
    r#"<Table BodyRowCount="1" ColumnCount="1"><Row Name="0"/><Column Name="0"/><Cell Name="0:0"><ParagraphStyleRange><CharacterStyleRange>"#,
    "</CharacterStyleRange></ParagraphStyleRange></Cell></Table>",
);
const FOOTNOTE: (&str, &str) = ("<Footnote><ParagraphStyleRange><CharacterStyleRange>", "</CharacterStyleRange></ParagraphStyleRange></Footnote>");

fn tables(n: usize, core: &str) -> String {
    nest(TABLE.0, TABLE.1, n, core)
}

fn footnotes(n: usize, core: &str) -> String {
    nest(FOOTNOTE.0, FOOTNOTE.1, n, core)
}

/// The fixture with `inner` in a character range at the end of its story.
fn in_story(inner: &str) -> Vec<u8> {
    let end = "</Story>\n</idPkg:Story>";
    assert!(STORY.contains(end));
    fixture_with_story(
        &STORY.replace(end, &format!("<ParagraphStyleRange><CharacterStyleRange>{inner}</CharacterStyleRange></ParagraphStyleRange>{end}")),
    )
}

/// The fixture with `inner` at the end of its spread.
fn in_spread(inner: &str) -> Vec<u8> {
    assert!(SPREAD.contains("</Spread>"));
    let spread = SPREAD.replace("</Spread>", &format!("{inner}</Spread>"));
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

fn in_styles(inner: &str) -> Vec<u8> {
    assert!(STYLES.contains("<RootParagraphStyleGroup"));
    fixture_with_styles(&STYLES.replacen("<RootParagraphStyleGroup", &format!("{inner}<RootParagraphStyleGroup"), 1))
}

/// A crash found with the IDML patcher: the importer recursed through nested elements, notes and
/// tables until a thread's stack ran out. What is nested too deeply is now left out, and said so.
#[test]
fn deep_nesting_is_dropped_with_a_warning_instead_of_overflowing_the_stack() {
    // Up to the XML parser's 256 levels, past which the whole part is refused (below).
    let group = |n| nest("<Group>", "</Group>", n, "<Rectangle/>");
    let pasted = |n| nest("<Rectangle>", "</Rectangle>", n, "<Rectangle/>");
    let wrapped = |tag: &str, n| nest(&format!("<{tag}>"), &format!("</{tag}>"), n, RANGE);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("Change", in_story(&nest(r#"<Change ChangeType="InsertedText">"#, "</Change>", 240, RANGE))),
        ("XMLElement", in_story(&wrapped("XMLElement", 240))),
        ("HyperlinkTextSource", in_story(&wrapped("HyperlinkTextSource", 240))),
        ("CharacterStyleRange", in_story(&wrapped("CharacterStyleRange", 240))),
        ("ParagraphStyleRange", in_story(&wrapped("ParagraphStyleRange", 240))),
        ("Unheard", in_story(&wrapped("Unheard", 240))),
        ("Footnote", in_story(&footnotes(80, RANGE))),
        ("EndnoteRange", in_story(&nest(r#"<EndnoteRange Self="r">"#, "</EndnoteRange>", 80, RANGE))),
        ("Table", in_story(&tables(60, RANGE))),
        ("Table", in_story(&nest(&format!("{}{}", TABLE.0, FOOTNOTE.0), &format!("{}{}", FOOTNOTE.1, TABLE.1), 30, RANGE))),
        ("Group", in_spread(&group(250))),
        ("Rectangle", in_spread(&pasted(250))),
        ("Group", in_story(&group(240))),
        ("Rectangle", in_story(&pasted(240))),
        // The most stack a package can still ask for: every limit used up on one path.
        ("Rectangle", in_story(&tables(8, &pasted(200)))),
        ("Group", in_story(&footnotes(8, &group(200)))),
        ("XMLElement", in_story(&tables(8, &wrapped("XMLElement", 200)))),
        ("Rectangle", in_story(&nest("<XMLElement>", "</XMLElement>", 40, &tables(8, &pasted(150))))),
        ("ParagraphStyleGroup", in_styles(&nest(r#"<ParagraphStyleGroup Name="g">"#, "</ParagraphStyleGroup>", 240, ""))),
        ("Deeper", in_spread(&format!("<Rectangle><Properties>{}</Properties></Rectangle>", nest("<Deeper>", "</Deeper>", 240, "")))),
        // A layer tree's allowance is only for one that is where a graphic keeps it.
        ("GraphicLayer", in_story(&wrapped("GraphicLayer", 240))),
    ];
    for (i, (dropped, idml)) in cases.into_iter().enumerate() {
        let imported = import_on_a_small_stack(idml).unwrap_or_else(|e| panic!("case {i} ({dropped}): {e}"));
        let warned = imported.warnings.iter().any(|w| w.contains("nested too deeply") && w.contains(dropped));
        assert!(warned, "case {i} ({dropped}): {:?}", imported.warnings);
    }
    // A graphic's layer tree may go to the parser's budget, here under all the rest.
    let layers = nest("<GraphicLayer>", "</GraphicLayer>", 170, "");
    let placed = format!("<Rectangle><Image><GraphicLayerOption>{layers}</GraphicLayerOption></Image></Rectangle>");
    let imported = import_on_a_small_stack(in_story(&tables(8, &nest("<Rectangle>", "</Rectangle>", 30, &placed)))).unwrap();
    assert!(!imported.warnings.iter().any(|w| w.contains("nested too deeply")), "{:?}", imported.warnings);
    for idml in [in_story(&wrapped("XMLElement", 100_000)), in_spread(&group(100_000)), in_story(&tables(100_000, RANGE))] {
        assert!(import_on_a_small_stack(idml).is_err(), "past the parser's budget");
    }
}

/// Nesting well past what layouts use comes in whole, and without a warning about it.
#[test]
fn ordinary_nesting_imports_whole() {
    fn table_depth(story: &designcraft_doc::Story) -> usize {
        story.tables.values().flat_map(|t| &t.cells).map(|c| 1 + table_depth(&c.text)).max().unwrap_or(0)
    }
    fn has_text(story: &designcraft_doc::Story, text: &str) -> bool {
        story.text.contains(text) || story.tables.values().flat_map(|t| &t.cells).any(|c| has_text(&c.text, text))
    }
    fn group_depth(item: &designcraft_doc::Item) -> usize {
        item.children().iter().map(|c| 1 + group_depth(c)).max().unwrap_or(0)
    }
    // Tables four deep inside twenty levels of XML tags.
    let imported = import_on_a_small_stack(in_story(&nest("<XMLElement>", "</XMLElement>", 20, &tables(4, RANGE)))).unwrap();
    assert!(!imported.warnings.iter().any(|w| w.contains("nested too deeply")), "{:?}", imported.warnings);
    let story = &imported.document.stories[&imported.story_ids["s1"]];
    assert_eq!(table_depth(story), 4);
    assert!(has_text(story, "deepest"));
    // Twenty groups inside one another.
    let imported = import_on_a_small_stack(in_spread(&nest("<Group>", "</Group>", 20, "<Rectangle/>"))).unwrap();
    assert!(!imported.warnings.iter().any(|w| w.contains("nested too deeply")), "{:?}", imported.warnings);
    assert_eq!(imported.document.spreads[0].items.iter().map(|i| group_depth(i)).max(), Some(20));
}

/// An image profile name that is empty, far too long or holds control characters, and an
/// intent nobody spells, import without a setting and without a panic.
#[test]
fn hostile_image_colour_settings_import_without_a_setting() {
    let placed = |n: usize, intent: &str, profile: &str| {
        format!(
            r#"<Rectangle Self="hr{n}" ItemTransform="1 0 0 1 0 0" ContentType="GraphicType"><Image Self="him{n}" ImageRenderingIntent="{intent}"><Properties><Profile type="string">{profile}</Profile><GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties></Image></Rectangle>"#
        )
    };
    let graphics = |d: &Document| d.spreads.iter().flat_map(|s| &s.items).filter_map(|i| i.graphic().cloned()).collect::<Vec<_>>();
    let before = graphics(&import_on_a_small_stack(in_spread("")).unwrap().document).len();
    let long = "P".repeat(10_000);
    for (case, frame) in [
        ("empty", placed(1, "UseColorSettings", "")),
        ("overlong", placed(2, "UseColorSettings", &long)),
        ("control characters", placed(3, "UseColorSettings", "Coated\tFOGRA39")),
        ("unknown intent", placed(4, &"Perceptual".repeat(1_000), "$ID/None")),
    ] {
        let imported = import_on_a_small_stack(in_spread(&frame)).unwrap_or_else(|e| panic!("{case}: {e}"));
        let graphics = graphics(&imported.document);
        assert!(graphics.len() > before, "{case}: the image is kept");
        assert!(graphics.iter().all(|g| g.color.is_none()), "{case}");
    }
}

/// The fixture with `inks` among its graphic resources.
fn with_inks(inks: &str) -> Vec<u8> {
    let graphic = GRAPHIC.replace("</idPkg:Graphic>", &format!("{inks}</idPkg:Graphic>"));
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", &graphic),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ])
}

#[test]
fn malformed_ink_neutral_densities_are_ignored() {
    for bad in ["NaN", "-1", "1e9", "", "inf", "abc", "0", "11"] {
        let inks = format!(
            r#"<Ink Self="Ink/Brand" Name="Brand" NeutralDensity="{bad}"/><Ink Self="Ink/$ID/Process Cyan" Name="$ID/Process Cyan" NeutralDensity="{bad}"/>"#
        );
        let imported = import_on_a_small_stack(with_inks(&inks)).unwrap();
        assert!(imported.document.inks.inks.is_empty(), "NeutralDensity {bad:?} was kept: {:?}", imported.document.inks);
    }
}

/// Opacity that isn't a number or lies outside 0–100 % in a level's `BlendingSetting` is dropped
/// or clamped: the fill level stays a finite opacity in 0–1.
#[test]
fn out_of_range_level_opacity_is_clamped_or_dropped() {
    let rect = |name: &str, opacity: &str| {
        format!(
            r#"<Rectangle Self="{name}" Name="{name}"><FillTransparencySetting><BlendingSetting Opacity="{opacity}"/></FillTransparencySetting></Rectangle>"#
        )
    };
    let spread = [rect("nan", "NaN"), rect("negative", "-50"), rect("huge", "1e9")].concat();
    let imported = import_on_a_small_stack(in_spread(&spread)).unwrap();
    let fill = |name: &str| {
        let it =
            imported.document.spreads.iter().flat_map(|s| s.items.iter()).find(|i| i.name == name).unwrap_or_else(|| panic!("{name} not imported"));
        it.levels.fill.opacity
    };
    for name in ["nan", "negative", "huge"] {
        assert!(fill(name).is_finite() && (0.0..=1.0).contains(&fill(name)), "{name}: {}", fill(name));
    }
    assert!(fill("negative") < fill("huge"));
}
