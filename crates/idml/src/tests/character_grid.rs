//! Frame grids (character grids): a story with `FrameType="FrameGridType"` and its
//! `GridDataInformation`, written the way InDesign writes them (observed black-box).

use designcraft_doc::FrameGrid;
use designcraft_doc::cjk::CharacterAlignment as A;
use designcraft_doc::framegrid::LineAlignment as L;

use super::*;

const NS: &str = r#"xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="20.4""#;

/// A one-frame document whose story has the frame type `frame_type` and `grid` after its
/// `StoryPreference`.
fn grid_doc(frame_type: &str, grid: &str) -> Document {
    grid_doc_with(frame_type, grid, "")
}

/// [`grid_doc`] with `prefs` added to its preferences.
fn grid_doc_with(frame_type: &str, grid: &str, prefs: &str) -> Document {
    grid_doc_in(frame_type, grid, prefs, "")
}

/// [`grid_doc_with`] with `map` added to its designmap.
fn grid_doc_in(frame_type: &str, grid: &str, prefs: &str, map: &str) -> Document {
    import_idml_with(&grid_package(frame_type, grid, prefs, map, 1), &|_| None).unwrap()
}

/// The package of [`grid_doc_in`], with `stories` stories like its one; the frame holds the first.
fn grid_package(frame_type: &str, grid: &str, prefs: &str, map: &str, stories: usize) -> Vec<u8> {
    let ids: Vec<String> = (1..=stories).map(|i| format!("s{i}")).collect();
    let parts: Vec<String> = ids.iter().map(|id| format!("Stories/Story_{id}.xml")).collect();
    let list = ids.join(" ");
    let includes: String = parts.iter().map(|p| format!(r#"<idPkg:Story src="{p}"/>"#)).collect();
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document {NS} Self="d" StoryList="{list}" Name="grid.indd"><idPkg:Graphic src="Resources/Graphic.xml"/><idPkg:Styles src="Resources/Styles.xml"/><idPkg:Preferences src="Resources/Preferences.xml"/><Layer Self="L1" Name="Layer 1" Visible="true" Locked="false"/><idPkg:Spread src="Spreads/Spread_sp1.xml"/>{includes}{map}</Document>"#
    );
    let prefs =
        format!(r#"<idPkg:Preferences {NS}><DocumentPreference PageWidth="400" PageHeight="600" FacingPages="false"/>{prefs}</idPkg:Preferences>"#);
    let pts: String = [(50.0, 0.0), (50.0, 300.0), (250.0, 300.0), (250.0, 0.0)]
        .iter()
        .map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#))
        .collect();
    let spread = format!(
        r#"<idPkg:Spread {NS}><Spread Self="sp1" PageCount="1" ItemTransform="1 0 0 1 0 0"><Page Self="p1" GeometricBounds="0 0 600 400" ItemTransform="1 0 0 1 0 -300"/>
<TextFrame Self="t1" ParentStory="s1" PreviousTextFrame="n" NextTextFrame="n" ItemLayer="L1" ItemTransform="1 0 0 1 0 -300"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties></TextFrame>
</Spread></idPkg:Spread>"#
    );
    let story = |id: &str| {
        format!(
            r#"<idPkg:Story {NS}><Story Self="{id}"><StoryPreference OpticalMarginAlignment="false" OpticalMarginSize="12" FrameType="{frame_type}" StoryOrientation="Horizontal" StoryDirection="LeftToRightDirection"/>{grid}<InCopyExportOption IncludeGraphicProxies="true" IncludeAllResources="false"/><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>原稿用紙</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#
        )
    };
    let stories: Vec<String> = ids.iter().map(|id| story(id)).collect();
    let mut files = vec![
        ("designmap.xml", designmap.as_str()),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", prefs.as_str()),
        ("Spreads/Spread_sp1.xml", spread.as_str()),
    ];
    files.extend(parts.iter().map(String::as_str).zip(stories.iter().map(String::as_str)));
    zip_files(&files)
}

const GRID: &str = r#"<GridDataInformation FontStyle="W3" PointSize="10" CharacterAki="1" LineAki="5" HorizontalScale="90" VerticalScale="110" LineAlignment="CenterLineJustify" GridAlignment="AlignEmTop" CharacterAlignment="AlignICFBottom"><Properties><AppliedFont type="string">Test Mincho</AppliedFont></Properties></GridDataInformation>"#;

fn grid_of(d: &Document) -> Option<FrameGrid> {
    d.stories.values().next().unwrap().frame_grid.clone()
}

fn story_xml(d: &Document) -> String {
    zip_text(&export_idml(d), "Stories/")
}

#[test]
fn a_frame_grid_story_imports_with_its_grid_and_format() {
    let g = grid_of(&grid_doc("FrameGridType", GRID)).expect("a frame grid");
    assert_eq!((g.size, g.char_aki, g.line_aki), (10.0, 1.0, 5.0));
    assert!((g.h_scale - 0.9).abs() < 1e-9 && (g.v_scale - 1.1).abs() < 1e-9, "{g:?}");
    assert_eq!((g.format.font.as_deref(), g.format.font_style.as_deref()), (Some("Test Mincho"), Some("W3")));
    assert_eq!((g.format.line_alignment, g.format.grid_alignment, g.format.character_alignment), (L::CenterJustify, Some(A::EmTop), A::IcfBottom));
}

#[test]
fn only_a_frame_grid_story_has_a_grid() {
    // InDesign writes a grid for plain text stories too; it is the frame grid's only when the
    // story is one.
    assert_eq!(grid_of(&grid_doc("TextFrameType", GRID)), None);
    // A frame grid story without one takes the defaults; Grid Alignment None is kept.
    assert_eq!(grid_of(&grid_doc("FrameGridType", "")), Some(FrameGrid::default()));
    let none = grid_of(&grid_doc("FrameGridType", r#"<GridDataInformation GridAlignment="None"/>"#)).unwrap();
    assert_eq!(none.format.grid_alignment, None);
}

#[test]
fn hostile_grids_import_in_range() {
    let g = grid_of(&grid_doc(
        "FrameGridType",
        r#"<GridDataInformation PointSize="NaN" CharacterAki="-1e300" LineAki="1e300" HorizontalScale="0" VerticalScale="-5" LineAlignment="Sideways" GridAlignment="Sideways" CharacterAlignment="Up" FontStyle="$ID/Nothing"/>"#,
    ))
    .unwrap();
    assert_eq!(g, g.sanitized());
    assert!(g.row_pitch(false) > 0.0 && g.row_pitch(true) > 0.0, "{g:?}");
    assert_eq!((g.format.line_alignment, g.format.character_alignment), (L::default(), A::EmCenter), "unknown values keep the defaults");
    assert_eq!((g.format.grid_alignment, g.format.font_style.as_deref()), (FrameGrid::default().format.grid_alignment, None), "{g:?}");
}

#[test]
fn a_frame_grid_round_trips() {
    let d = grid_doc("FrameGridType", GRID);
    let xml = story_xml(&d);
    assert!(xml.contains(r#"FrameType="FrameGridType""#), "{xml}");
    assert!(
        xml.contains(r#"<GridDataInformation FontStyle="W3" PointSize="10" CharacterAki="1" LineAki="5" HorizontalScale="90" VerticalScale="110" LineAlignment="CenterLineJustify" GridAlignment="AlignEmTop" CharacterAlignment="AlignICFBottom">"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<AppliedFont type="string">Test Mincho</AppliedFont>"#), "{xml}");
    assert_eq!(grid_of(&import_idml(&export_idml(&d)).unwrap()), grid_of(&d));
    // Every line alignment and Grid Alignment None come back.
    for line in L::ALL {
        let mut d = grid_doc("FrameGridType", GRID);
        let sid = *d.stories.keys().next().unwrap();
        let st = d.story_mut(sid).unwrap();
        let g = st.frame_grid.as_mut().unwrap();
        (g.format.line_alignment, g.format.grid_alignment) = (line, None);
        assert_eq!(grid_of(&import_idml(&export_idml(&d)).unwrap()), grid_of(&d), "{line:?}");
    }
}

#[test]
fn a_plain_story_stays_a_text_frame_story() {
    let xml = story_xml(&grid_doc("TextFrameType", GRID));
    assert!(xml.contains(r#"FrameType="TextFrameType""#) && !xml.contains("GridDataInformation"), "{xml}");
}

#[test]
fn the_documents_frame_grid_round_trips() {
    // InDesign's default: 13Q cells with a 0.75 em line aki (and view fields this doesn't keep).
    let prefs = r#"<StoryGridDataInformation FontStyle="R" PointSize="9.21259842519685" CharacterAki="0" LineAki="6.909448818897637" HorizontalScale="100" VerticalScale="100" LineAlignment="LeftOrTopLineJustify" GridAlignment="AlignEmCenter" CharacterAlignment="AlignEmCenter" GridView="GridViewEnum" CharacterCountLocation="BottomAlign" CharacterCountSize="9.21259842519685"><Properties><AppliedFont type="string">Test Mincho</AppliedFont></Properties></StoryGridDataInformation>"#;
    let d = grid_doc_with("TextFrameType", "", prefs);
    let g = &d.settings.frame_grid;
    assert!((g.size - 9.212_598).abs() < 1e-5 && (g.line_aki - 6.909_449).abs() < 1e-5, "{g:?}");
    assert_eq!(
        (g.format.font.as_deref(), g.format.font_style.as_deref(), g.format.grid_alignment),
        (Some("Test Mincho"), Some("R"), Some(A::EmCenter))
    );
    let xml = zip_text(&export_idml(&d), "Resources/Preferences.xml");
    assert!(xml.contains("<StoryGridDataInformation FontStyle=\"R\""), "{xml}");
    // Lengths come back to the 9 decimals IDML numbers are written with; a second export is the same.
    let back = import_idml(&export_idml(&d)).unwrap();
    let h = &back.settings.frame_grid;
    assert!((h.size - g.size).abs() < 1e-6 && (h.line_aki - g.line_aki).abs() < 1e-6, "{h:?}");
    assert_eq!(h.format, g.format);
    assert_eq!(zip_text(&export_idml(&back), "Resources/Preferences.xml"), xml);
    // Without one, the document keeps ours.
    assert_eq!(*grid_doc("TextFrameType", "").settings.frame_grid, FrameGrid::default());
}

/// A grid's font is a font like the text's: a composite font is a reference to it, and any other
/// is listed in the package's fonts (noted in review).
#[test]
fn a_grids_font_is_a_composite_font_or_a_listed_one() {
    let plain = r#"<AppliedFont type="string">Test Mincho</AppliedFont>"#;
    let reference = r#"<AppliedFont type="object">CompositeFont/opaque%3a17</AppliedFont>"#;
    assert!(GRID.contains(plain));
    let composite = r#"<CompositeFont Self="CompositeFont/opaque%3a17" Name="Mixed"><CompositeFontEntry Name="Base" FontStyle="Regular"><Properties><AppliedFont type="string">Source Serif 4</AppliedFont></Properties></CompositeFontEntry></CompositeFont>"#;
    let documents = |grid: &str| grid.replace("GridDataInformation", "StoryGridDataInformation");
    let story_grid = GRID.replace(plain, reference);
    let d = grid_doc_in("FrameGridType", &story_grid, &documents(&story_grid), composite);
    let mixed = &d.styles.composite_fonts[0];
    for g in [&grid_of(&d).unwrap(), &*d.settings.frame_grid] {
        assert_eq!(d.styles.composite_font(g.format.font.as_deref().unwrap()), Some(mixed), "{g:?}");
    }
    let out = export_idml(&d);
    for part in ["Stories/", "Resources/Preferences.xml"] {
        let xml = zip_text(&out, part);
        assert!(xml.contains(r#"<AppliedFont type="object">CompositeFont/Mixed</AppliedFont>"#), "{part}: {xml}");
    }
    let back = import_idml(&out).unwrap();
    assert_eq!((grid_of(&back), &back.settings.frame_grid), (grid_of(&d), &d.settings.frame_grid));

    // A font only a grid names, the story's or the document's.
    let own = |family: &str| GRID.replace("Test Mincho", family);
    let d = grid_doc_with("FrameGridType", &own("Story Grid Only"), &documents(&own("Document Grid Only")));
    let fonts = zip_text(&export_idml(&d), "Resources/Fonts.xml");
    assert!(fonts.contains("Story Grid Only") && fonts.contains("Document Grid Only"), "{fonts}");
}

/// A composite font's name is written once and every grid that refers to it holds a copy, so a file
/// chooses how much is copied; past a budget the grids are read without it (noted in review).
#[test]
fn the_grids_of_a_file_copy_a_composite_fonts_name_only_within_a_budget() {
    let reference = r#"<AppliedFont type="object">CompositeFont/c</AppliedFont>"#;
    let grid = GRID.replace(r#"<AppliedFont type="string">Test Mincho</AppliedFont>"#, reference);
    let import = |name: &str, stories: usize| {
        let composite = format!(r#"<CompositeFont Self="CompositeFont/c" Name="{name}"/>"#);
        crate::import_idml_report(&grid_package("FrameGridType", &grid, "", &composite, stories), &|_| None).unwrap()
    };
    let with_font =
        |r: &crate::Imported| r.document.stories.values().filter(|s| s.frame_grid.as_ref().is_some_and(|g| g.format.font.is_some())).count();
    let warned = |r: &crate::Imported| r.warnings.iter().filter(|w| w.contains("composite font")).count();

    // A grid holds the name as the reference to its font. One a quarter of the budget fits four
    // times and no more; a byte longer, and the fourth is over.
    let quarter = crate::import::MAX_GRID_FONT_BYTES / 4 - "CompositeFont/".len();
    let name = "n".repeat(quarter);
    let full = import(&name, 4);
    assert_eq!((with_font(&full), warned(&full)), (4, 0), "{:?}", full.warnings);
    let over = import(&name, 5);
    assert_eq!((with_font(&over), warned(&over)), (4, 1), "{:?}", over.warnings);
    let many = import(&format!("{name}n"), 40);
    assert_eq!(with_font(&many), 3, "the fourth copy is over");
    assert_eq!(warned(&many), 1, "said once: {:?}", many.warnings);
    // The grids past the budget are still grids, without a font of their own.
    assert_eq!(many.document.stories.values().filter(|s| s.frame_grid.is_some()).count(), 40);
}
