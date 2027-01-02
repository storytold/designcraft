use std::io::Write;

use designcraft_color::{Color, Swatch, SwatchValue};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{CharAttrs, Document, Fill, ParaFormat, Shape, SpreadRef, story as st};
use designcraft_geom::{Rect, shapes};

use super::*;

mod assets;
mod clipping;
mod conditions;
mod decorations;
mod facing_ltr;
mod frame_grid;
mod hostile;
mod index_sort;
mod liquid_guides;
mod object_styles;
mod override_pairs;
mod rtl_binding;
mod spread_rotation;
mod variables;
mod wrap;

fn zip_files(files: &[(&str, &str)]) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(MIMETYPE.as_bytes()).unwrap();
    for (n, c) in files {
        w.start_file(*n, SimpleFileOptions::default()).unwrap();
        w.write_all(c.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn zip_files_plain() -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.start_file("document.json", SimpleFileOptions::default()).unwrap();
    w.write_all(b"{}").unwrap();
    w.finish().unwrap().into_inner()
}

/// The text of every part of the package `bytes` whose name starts with `prefix`.
fn zip_text(bytes: &[u8], prefix: &str) -> String {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        if f.name().unwrap().starts_with(prefix) {
            f.read_to_string(&mut out).unwrap();
        }
    }
    out
}

/// A hand-written, minimal IDML document: one facing-pages spread with a right page, a
/// threaded story across two frames, a tint and a grouped paragraph style.
const DESIGNMAP: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<?aid style="50" type="document" readerVersion="6.0" featureSet="257" product="16.0(1)" ?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0" Self="d" StoryList="s1" Name="Fixture.indd">
  <idPkg:Graphic src="Resources/Graphic.xml"/>
  <idPkg:Styles src="Resources/Styles.xml"/>
  <idPkg:Preferences src="Resources/Preferences.xml"/>
  <Layer Self="L1" Name="Art" Visible="true" Locked="false"><Properties><LayerColor type="enumeration">Red</LayerColor></Properties></Layer>
  <idPkg:MasterSpread src="MasterSpreads/MasterSpread_m1.xml"/>
  <idPkg:Spread src="Spreads/Spread_sp1.xml"/>
  <Section Self="sec" Length="2" ContinueNumbering="false" PageNumberStart="5" PageStart="p1" SectionPrefix="" Marker="">
    <Properties><PageNumberStyle type="enumeration">LowerRoman</PageNumberStyle></Properties>
  </Section>
  <idPkg:Story src="Stories/Story_s1.xml"/>
</Document>"#;

const GRAPHIC: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Graphic xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Color Self="Color/Black" Model="Process" Space="CMYK" ColorValue="0 0 0 100" Name="Black"/>
  <Color Self="Color/Brand" Model="Spot" Space="RGB" ColorValue="255 0 0" Name="Brand" Visible="true"/>
  <Color Self="Color/u9" Model="Process" Space="CMYK" ColorValue="10 20 30 40" Name="$ID/" Visible="false"/>
  <Tint Self="Tint/Brand 50%25" BaseColor="Color/Brand" TintValue="50" Name="Brand 50%"/>
  <Swatch Self="Swatch/None" Name="None"/>
  <Gradient Self="Gradient/Fade" Type="Radial" Name="Fade">
    <GradientStop Self="g0" StopColor="Color/Brand" Location="0"/>
    <GradientStop Self="g1" StopColor="Color/u9" Location="100" Midpoint="30"/>
  </Gradient>
</idPkg:Graphic>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <RootCharacterStyleGroup Self="rc">
    <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
    <CharacterStyle Self="CharacterStyle/Strong" Name="Strong" FontStyle="Bold">
      <Properties><BasedOn type="string">$ID/[No character style]</BasedOn></Properties>
    </CharacterStyle>
  </RootCharacterStyleGroup>
  <RootParagraphStyleGroup Self="rp">
    <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12">
      <Properties><AppliedFont type="string">Source Serif 4</AppliedFont><Leading type="enumeration">Auto</Leading></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/$ID/NormalParagraphStyle" Name="$ID/NormalParagraphStyle">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyleGroup Self="ParagraphStyleGroup/Text" Name="Text">
      <ParagraphStyle Self="ParagraphStyle/Text%3aBody" Name="Text:Body" PointSize="10" Justification="LeftJustified" SpaceAfter="4">
        <Properties><BasedOn type="object">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn><Leading type="unit">13</Leading></Properties>
      </ParagraphStyle>
    </ParagraphStyleGroup>
  </RootParagraphStyleGroup>
  <RootObjectStyleGroup Self="ro">
    <ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]"/>
    <ObjectStyle Self="ObjectStyle/$ID/[Normal Graphics Frame]" Name="$ID/[Normal Graphics Frame]" EnableStroke="true" StrokeColor="Color/Black" StrokeWeight="1"/>
  </RootObjectStyleGroup>
</idPkg:Styles>"#;

const PREFS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <DocumentPreference PageWidth="500" PageHeight="700" FacingPages="true" DocumentBleedTopOffset="9"/>
  <MarginPreference ColumnCount="2" ColumnGutter="10" Top="20" Bottom="30" Left="40" Right="50"/>
</idPkg:Preferences>"#;

const MASTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:MasterSpread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <MasterSpread Self="m1" Name="A-Parent" NamePrefix="A" BaseName="Parent" PageCount="2">
    <Page Self="mp1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350"/>
    <Page Self="mp2" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>
    <Rectangle Self="mr" ItemLayer="L1" ItemTransform="1 0 0 1 0 0" FillColor="Color/u9">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="-480 -330" LeftDirection="-480 -330" RightDirection="-480 -330"/>
        <PathPointType Anchor="-480 -300" LeftDirection="-480 -300" RightDirection="-480 -300"/>
        <PathPointType Anchor="-400 -300" LeftDirection="-400 -300" RightDirection="-400 -300"/>
        <PathPointType Anchor="-400 -330" LeftDirection="-400 -330" RightDirection="-400 -330"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
    </Rectangle>
  </MasterSpread>
</idPkg:MasterSpread>"#;

const SPREAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Spread Self="sp1" PageCount="2" ItemTransform="1 0 0 1 0 0">
    <Page Self="p1" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350">
      <MarginPreference ColumnCount="3" ColumnGutter="12" Top="10" Bottom="10" Left="20" Right="30"/>
    </Page>
    <Page Self="p2" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>
    <TextFrame Self="t1" ParentStory="s1" PreviousTextFrame="n" NextTextFrame="t2" ItemLayer="L1" ItemTransform="1 0 0 1 -450 -300" FillColor="Tint/Brand 50%25">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
        <PathPointType Anchor="0 200" LeftDirection="0 200" RightDirection="0 200"/>
        <PathPointType Anchor="300 200" LeftDirection="300 200" RightDirection="300 200"/>
        <PathPointType Anchor="300 0" LeftDirection="300 0" RightDirection="300 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <TextFramePreference TextColumnCount="2" TextColumnGutter="8"><Properties><InsetSpacing type="list"><ListItem type="unit">1</ListItem><ListItem type="unit">2</ListItem><ListItem type="unit">3</ListItem><ListItem type="unit">4</ListItem></InsetSpacing></Properties></TextFramePreference>
      <UnknownThing Foo="bar"><Nested/></UnknownThing>
    </TextFrame>
    <TextFrame Self="t2" ParentStory="s1" PreviousTextFrame="t1" NextTextFrame="n" ItemLayer="L1" ItemTransform="1 0 0 1 50 -300">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/><PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
    </TextFrame>
    <Group Self="g" ItemTransform="1 0 0 1 10 20">
      <Oval Self="o" ItemTransform="1 0 0 1 0 0" FillColor="Gradient/Fade" StrokeWeight="2" StrokeColor="Color/Brand">
        <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
          <PathPointType Anchor="0 0"/><PathPointType Anchor="0 50"/><PathPointType Anchor="50 50"/><PathPointType Anchor="50 0"/>
        </PathPointArray></GeometryPathType></PathGeometry></Properties>
      </Oval>
    </Group>
    <Rectangle Self="img" ItemLayer="L1" ItemTransform="1 0 0 1 100 100" ContentType="GraphicType" AppliedObjectStyle="ObjectStyle/$ID/[Normal Graphics Frame]">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 30"/><PathPointType Anchor="40 30"/><PathPointType Anchor="40 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <Image Self="im" ItemTransform="1 0 0 1 0 0">
        <Properties><GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties>
        <Link Self="lk" LinkResourceURI="file:/definitely/missing%20dir/photo.jpg" LinkResourceFormat="$ID/JPEG" StoredState="Normal"/>
      </Image>
    </Rectangle>
  </Spread>
</idPkg:Spread>"#;

const STORY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Text%3aBody">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>Hello &amp; </Content>
      </CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Strong" PointSize="14">
        <Content>bold</Content>
        <Br/>
      </CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle" Justification="CenterAlign">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>Page <?ACE 18?>	end</Content>
      </CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" ParagraphBreakType="NextFrame"><Br/></CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>after</Content></CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;

fn fixture() -> Vec<u8> {
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ])
}

#[test]
fn placed_image_import_preserves_only_active_custom_alt_text() {
    // Add export options to the image frame in the existing synthetic IDML spread.
    for (options, expected) in [
        (
            r#"<ObjectExportOption AltTextSourceType="SourceCustom" CustomAltText="Cyan &amp; red shapes" ActualTextSourceType="SourceCustom" CustomActualText="Actual text"/>"#,
            "Cyan & red shapes",
        ),
        (r#"<ObjectExportOption AltTextSourceType="SourceDecorativeImage" CustomAltText="Stale alt text"/>"#, ""),
        (r#"<ObjectExportOption AltTextSourceType="SourceXMLStructure" CustomAltText="Stale alt text"/>"#, ""),
        (r#"<ObjectExportOption AltTextSourceType="SourceXMPAltText" CustomAltText="Stale alt text"/>"#, ""),
        (r#"<ObjectExportOption AltTextSourceType="SourceCustom" ActualTextSourceType="SourceCustom" CustomActualText="Actual text"/>"#, ""),
        (r#"<ObjectExportOption AltTextSourceType="SourceCustom" CustomAltText="$ID/"/>"#, ""),
        ("", ""),
    ] {
        let spread = SPREAD.replace(r#"<Image Self="im""#, &format!(r#"{options}<Image Self="im""#));
        let idml = zip_files(&[
            ("designmap.xml", DESIGNMAP),
            ("Resources/Graphic.xml", GRAPHIC),
            ("Resources/Styles.xml", STYLES),
            ("Resources/Preferences.xml", PREFS),
            ("MasterSpreads/MasterSpread_m1.xml", MASTER),
            ("Spreads/Spread_sp1.xml", &spread),
            ("Stories/Story_s1.xml", STORY),
        ]);
        let document = import_idml(&idml).unwrap();
        let frame = document.spreads[0].items.iter().find(|item| item.graphic().is_some()).unwrap();
        assert_eq!(document.assets[&frame.graphic().unwrap().asset].link.as_deref(), Some("/definitely/missing dir/photo.jpg"));
        assert_eq!(frame.alt_text, expected, "{options}");
    }
}

fn fixture_with_story(story: &str) -> Vec<u8> {
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ])
}

fn fixture_with_styles(styles: &str) -> Vec<u8> {
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ])
}

/// Paragraph styles `Body` (based on the root) and `Loose` (no BasedOn), both with `attrs`.
fn keep_styles(attrs: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <RootParagraphStyleGroup Self="rp">
    <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12"/>
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" {attrs}>
      <Properties><BasedOn type="object">ParagraphStyle/$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Loose" Name="Loose" {attrs}/>
  </RootParagraphStyleGroup>
</idPkg:Styles>"#
    )
}

/// Keep Lines Together whose mode no style sets is InDesign's default: at start/end of paragraph.
/// An explicit mode still wins.
#[test]
fn keep_lines_mode_defaults_to_start_and_end() {
    let keep = r#"KeepLinesTogether="true" KeepFirstLines="2" KeepLastLines="2""#;
    for (attrs, all) in [(keep.to_string(), false), (format!(r#"{keep} KeepAllLinesTogether="true""#), true)] {
        let d = import_idml_with(&fixture_with_styles(&keep_styles(&attrs)), &|_| None).unwrap();
        for name in ["Body", "Loose"] {
            let (pp, _) = d.styles.resolve_para_style(name);
            assert_eq!((pp.keep_lines_together, pp.keep_all_lines, pp.keep_first, pp.keep_last), (true, all, 2, 2), "{name}: {attrs}");
        }
    }
}

type Resolved = (designcraft_doc::ParaProps, designcraft_doc::CharProps);

/// (IDML attribute, InDesign's default as IDML writes it, another value, the resolved field,
/// its value for InDesign's default, its value for the other value).
type AttrRow = (&'static str, &'static str, &'static str, fn(&Resolved) -> String, String, String);

macro_rules! attr_rows {
    ($($attr:literal: $default:literal => $dv:expr, $other:literal => $ov:expr, |$r:ident| $field:expr;)*) => {
        vec![$(($attr, $default, $other, (|$r: &Resolved| format!("{:?}", $field)) as fn(&Resolved) -> String, format!("{:?}", $dv), format!("{:?}", $ov)),)*]
    };
}

/// InDesign's defaults for a new document's [No Paragraph Style], for every paragraph and
/// character attribute the importer reads (except the font family: see below).
fn indesign_text_defaults() -> Vec<AttrRow> {
    use designcraft_doc::{Align, Capitalization, Composer, Digits, GridAlign, Leading, ListType, Position, StartParagraph, TextDirection};
    attr_rows! {
        "Justification": "LeftAlign" => Align::Left, "CenterAlign" => Align::Center, |r| r.0.align;
        "ParagraphDirection": "LeftToRightDirection" => TextDirection::LeftToRight, "RightToLeftDirection" => TextDirection::RightToLeft, |r| r.0.direction;
        "LeftIndent": "0" => 0.0, "6" => 6.0, |r| r.0.left_indent;
        "RightIndent": "0" => 0.0, "6" => 6.0, |r| r.0.right_indent;
        "FirstLineIndent": "0" => 0.0, "6" => 6.0, |r| r.0.first_line_indent;
        "LastLineIndent": "0" => 0.0, "6" => 6.0, |r| r.0.last_line_indent;
        "SpaceBefore": "0" => 0.0, "6" => 6.0, |r| r.0.space_before;
        "SpaceAfter": "0" => 0.0, "6" => 6.0, |r| r.0.space_after;
        "DropCapLines": "0" => 0, "3" => 3, |r| r.0.drop_cap_lines;
        "DropCapCharacters": "0" => 0, "1" => 1, |r| r.0.drop_cap_chars;
        "DropcapDetail": "1" => (true, false), "2" => (false, true), |r| (r.0.drop_cap_align_left, r.0.drop_cap_scale_descenders);
        "GridAlignment": "None" => GridAlign::None, "AlignToBaseline" => GridAlign::AllLines, |r| r.0.grid_align;
        "Composer": "HL Composer" => (Composer::Paragraph, false), "HL Single Optyca" => (Composer::SingleLine, true), |r| (r.0.composer, r.0.world_ready);
        "Hyphenation": "true" => true, "false" => false, |r| r.0.hyphenate;
        "HyphenateWordsLongerThan": "5" => 5, "7" => 7, |r| r.0.hyph_min_word;
        "HyphenateAfterFirst": "2" => 2, "3" => 3, |r| r.0.hyph_after_first;
        "HyphenateBeforeLast": "2" => 2, "3" => 3, |r| r.0.hyph_before_last;
        "HyphenateLadderLimit": "3" => 3, "0" => 0, |r| r.0.hyph_limit;
        "HyphenationZone": "36" => 36.0, "18" => 18.0, |r| r.0.hyph_zone;
        "HyphenateCapitalizedWords": "true" => true, "false" => false, |r| r.0.hyph_capitalized;
        "IgnoreEdgeAlignment": "false" => false, "true" => true, |r| r.0.ignore_optical_margin;
        "HyphenateLastWord": "true" => true, "false" => false, |r| r.0.hyph_last_word;
        "HyphenateAcrossColumns": "true" => true, "false" => false, |r| r.0.hyph_across_column;
        "HyphenWeight": "5" => 0.5, "9" => 0.9, |r| r.0.hyph_weight;
        "MinimumWordSpacing": "80" => 0.8, "70" => 0.7, |r| r.0.word_space_min;
        "DesiredWordSpacing": "100" => 1.0, "90" => 0.9, |r| r.0.word_space_desired;
        "MaximumWordSpacing": "133" => 1.33, "150" => 1.5, |r| r.0.word_space_max;
        "MinimumLetterSpacing": "0" => 0.0, "-5" => -0.05, |r| r.0.letter_space_min;
        "DesiredLetterSpacing": "0" => 0.0, "1" => 0.01, |r| r.0.letter_space_desired;
        "MaximumLetterSpacing": "0" => 0.0, "5" => 0.05, |r| r.0.letter_space_max;
        "MinimumGlyphScaling": "100" => 1.0, "97" => 0.97, |r| r.0.glyph_scale_min;
        "DesiredGlyphScaling": "100" => 1.0, "101" => 1.01, |r| r.0.glyph_scale_desired;
        "MaximumGlyphScaling": "100" => 1.0, "103" => 1.03, |r| r.0.glyph_scale_max;
        "AutoLeading": "120" => 1.2, "100" => 1.0, |r| r.0.auto_leading;
        "SingleWordJustification": "FullyJustified" => Align::FullyJustified, "LeftAlign" => Align::Left, |r| r.0.single_word_justify;
        "KeepWithNext": "0" => 0, "1" => 1, |r| r.0.keep_with_next;
        "KeepWithPrevious": "false" => false, "true" => true, |r| r.0.keep_with_previous;
        "KeepLinesTogether": "false" => false, "true" => true, |r| r.0.keep_lines_together;
        "KeepAllLinesTogether": "false" => false, "true" => true, |r| r.0.keep_all_lines;
        "KeepFirstLines": "2" => 2, "3" => 3, |r| r.0.keep_first;
        "KeepLastLines": "2" => 2, "3" => 3, |r| r.0.keep_last;
        "StartParagraph": "Anywhere" => StartParagraph::Anywhere, "NextColumn" => StartParagraph::NextColumn, |r| r.0.start_paragraph;
        "BulletsAndNumberingListType": "NoList" => ListType::None, "BulletList" => ListType::Bullets, |r| r.0.list_type;
        "BalanceRaggedLines": "NoBalancing" => false, "FullyBalanced" => true, |r| r.0.balance_ragged;
        "Kashidas": "DefaultKashidas" => true, "KashidasOff" => false, |r| r.0.kashidas;
        "RuleAbove": "false" => false, "true" => true, |r| r.0.rule_above.on;
        "RuleAboveColor": "Text Color" => designcraft_doc::TEXT_COLOR, "Color/Black" => "[Black]", |r| r.0.rule_above.color;
        "RuleAboveTint": "-1" => 1.0f32, "50" => 0.5f32, |r| r.0.rule_above.tint;
        "RuleBelow": "false" => false, "true" => true, |r| r.0.rule_below.on;
        "RuleBelowColor": "Text Color" => designcraft_doc::TEXT_COLOR, "Color/Black" => "[Black]", |r| r.0.rule_below.color;
        "RuleBelowTint": "-1" => 1.0f32, "50" => 0.5f32, |r| r.0.rule_below.tint;
        "RuleBelowType": "StrokeStyle/$ID/Solid" => designcraft_doc::StrokeType::Solid, "StrokeStyle/$ID/Wavy" => designcraft_doc::StrokeType::Wavy, |r| r.0.rule_below.kind;
        "RuleBelowGapColor": "Swatch/None" => "[None]", "Color/Black" => "[Black]", |r| r.0.rule_below.gap_color;
        "RuleBelowGapTint": "-1" => 1.0f32, "50" => 0.5f32, |r| r.0.rule_below.gap_tint;
        "KeepRuleAboveInFrame": "false" => false, "true" => true, |r| r.0.rule_above.keep_in_frame;
        "ParagraphShadingOn": "false" => false, "true" => true, |r| r.0.shading_on;
        "ParagraphShadingColor": "Color/Black" => "[Black]", "Swatch/None" => "[None]", |r| r.0.shading_color;
        "ParagraphShadingTint": "20" => 0.2f32, "50" => 0.5f32, |r| r.0.shading_tint;
        "ParagraphBorderOn": "false" => false, "true" => true, |r| r.0.border_on;
        "ParagraphBorderColor": "Color/Black" => "[Black]", "Swatch/None" => "[None]", |r| r.0.border_color;
        "ParagraphBorderTint": "-1" => 1.0f32, "50" => 0.5f32, |r| r.0.border_tint;
        "ParagraphShadingOverprint": "false" => false, "true" => true, |r| r.0.shading_overprint;
        "ParagraphBorderOverprint": "false" => false, "true" => true, |r| r.0.border_overprint;
        "ParagraphBorderGapOverprint": "false" => false, "true" => true, |r| r.0.border_gap_overprint;
        "FontStyle": "Regular" => "Regular", "Bold" => "Bold", |r| r.1.font_style;
        "PointSize": "12" => 12.0, "9" => 9.0, |r| r.1.size;
        "Leading": "Auto" => Leading::Auto, "14" => Leading::Points(14.0), |r| r.1.leading;
        "KerningMethod": "$ID/Metrics" => designcraft_doc::Kerning::Metrics, "$ID/Optical" => designcraft_doc::Kerning::Optical, |r| r.1.kerning;
        "Tracking": "0" => 0.0, "20" => 20.0, |r| r.1.tracking;
        "HorizontalScale": "100" => 1.0, "90" => 0.9, |r| r.1.h_scale;
        "VerticalScale": "100" => 1.0, "90" => 0.9, |r| r.1.v_scale;
        "BaselineShift": "0" => 0.0, "2" => 2.0, |r| r.1.baseline_shift;
        "Skew": "0" => 0.0, "10" => 10.0, |r| r.1.skew;
        "FillColor": "Color/Black" => "[Black]", "Swatch/None" => "[None]", |r| r.1.fill;
        "FillTint": "-1" => 1.0, "50" => 0.5, |r| r.1.fill_tint;
        "StrokeColor": "Swatch/None" => "[None]", "Color/Black" => "[Black]", |r| r.1.stroke;
        "StrokeTint": "-1" => 1.0, "50" => 0.5, |r| r.1.stroke_tint;
        "StrokeWeight": "1" => 1.0, "2" => 2.0, |r| r.1.stroke_weight;
        "Capitalization": "Normal" => Capitalization::Normal, "AllCaps" => Capitalization::AllCaps, |r| r.1.capitalization;
        "Position": "Normal" => Position::Normal, "Superscript" => Position::Superscript, |r| r.1.position;
        "Underline": "false" => false, "true" => true, |r| r.1.underline;
        "StrikeThru": "false" => false, "true" => true, |r| r.1.strikethrough;
        "UnderlineTint": "-1" => 1.0f32, "50" => 0.5f32, |r| r.1.underline_tint;
        "StrikeThruTint": "-1" => 1.0f32, "50" => 0.5f32, |r| r.1.strikethrough_tint;
        "Ligatures": "true" => true, "false" => false, |r| r.1.ligatures;
        "NoBreak": "false" => false, "true" => true, |r| r.1.no_break;
        "OTFContextualAlternate": "true" => true, "false" => false, |r| designcraft_doc::otf::is_on(&r.1.otf_features, "calt");
        "DigitsType": "DefaultDigits" => Digits::Default, "ArabicDigits" => Digits::Arabic, |r| r.1.digits;
        "AppliedLanguage": "$ID/English: USA" => "English: USA", "$ID/German: 2006 Reform" => "German: 2006 Reform", |r| r.1.language;
    }
}

/// [No paragraph style] with `root` attributes and `Body`, based on it, with `body` attributes.
fn text_styles(root: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <RootParagraphStyleGroup Self="rp">
    <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" {root}/>
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" {body}>
      <Properties><BasedOn type="object">ParagraphStyle/$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>
</idPkg:Styles>"#
    )
}

fn resolve_body(root: &str, body: &str) -> Resolved {
    let d = import_idml_with(&fixture_with_styles(&text_styles(root, body)), &|_| None).unwrap();
    d.styles.resolve_para_style("Body")
}

/// Text attributes an IDML file leaves unset are InDesign's defaults; written ones win, and a
/// file that writes every default (as InDesign's own exports do) imports the same.
#[test]
fn absent_text_attributes_take_indesign_defaults() {
    let rows = indesign_text_defaults();
    let all = |pick: fn(&AttrRow) -> &str| rows.iter().map(|r| format!(r#"{}="{}""#, r.0, pick(r))).collect::<Vec<_>>().join(" ");
    let (defaults, others) = (all(|r| r.1), all(|r| r.2));
    let omitted = resolve_body("", "");
    let written = resolve_body(&defaults, "");
    for (attr, _, _, field, want, _) in &rows {
        assert_eq!(field(&omitted), *want, "{attr} omitted");
        assert_eq!(field(&written), *want, "{attr} written as InDesign's default");
    }
    assert_eq!(omitted, written);
    for (root, body) in [(others.as_str(), ""), ("", others.as_str())] {
        let r = resolve_body(root, body);
        for (attr, _, _, field, _, want) in &rows {
            assert_eq!(field(&r), *want, "{attr} written on the {}", if root.is_empty() { "style" } else { "root" });
        }
    }
    // Product difference: InDesign's default face isn't available, so unset fonts are DesignCraft's.
    assert_eq!(omitted.1.font_family, designcraft_doc::CharProps::default().font_family);
}

/// A tint of -1 is the colour's own tint (100 %): written on a style, it replaces its parent's.
/// Tints are never negative or above 100 %.
#[test]
fn minus_one_tint_is_the_colours_own() {
    let tints = |v: &str| {
        ["UnderlineTint", "StrikeThruTint", "FillTint", "StrokeTint", "ParagraphShadingTint", "ParagraphBorderTint", "RuleAboveTint", "RuleBelowTint"]
            .map(|k| format!(r#"{k}="{v}""#))
            .join(" ")
            + r#" RuleAbove="true" RuleBelow="true""#
    };
    for (body, want) in [("-1", 1.0), ("150", 1.0)] {
        let r = resolve_body(&tints("50"), &tints(body));
        let got = [
            r.1.underline_tint,
            r.1.strikethrough_tint,
            r.1.fill_tint,
            r.1.stroke_tint,
            r.0.shading_tint,
            r.0.border_tint,
            r.0.rule_above.tint,
            r.0.rule_below.tint,
        ];
        assert_eq!(got, [want; 8], "{body}");
    }
    // Footnote rules, table fills and strokes, cell fills.
    let prefs = PREFS.replace("</idPkg:Preferences>", r#"<FootnoteOption RuleTint="-1"/></idPkg:Preferences>"#);
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Table Self="tb" StartRowFillCount="1" StartRowFillTint="-1" EndRowFillTint="-1" TopBorderStrokeTint="-1">
<Row Self="r0" Name="0"/><Column Self="c0" Name="0"/><Cell Self="ce" Name="0:0" FillColor="Color/Black" FillTint="-1" TopEdgeStrokeTint="-1"/></Table></CharacterStyleRange></ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let d = import_idml_with(
        &zip_files(&[
            ("designmap.xml", DESIGNMAP),
            ("Resources/Graphic.xml", GRAPHIC),
            ("Resources/Styles.xml", STYLES),
            ("Resources/Preferences.xml", &prefs),
            ("MasterSpreads/MasterSpread_m1.xml", MASTER),
            ("Spreads/Spread_sp1.xml", SPREAD),
            ("Stories/Story_s1.xml", story),
        ]),
        &|_| None,
    )
    .unwrap();
    assert_eq!(d.footnote_options.rule.tint, 1.0);
    let t = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    let alt = t.options.alt_rows.as_ref().unwrap();
    assert_eq!((alt.first_tint, alt.next_tint, t.options.border.tint), (1.0, 1.0, 1.0));
    let c = t.cell(0, 0).unwrap();
    assert_eq!((c.fill_tint, c.strokes[0].tint), (1.0, 1.0));
}

/// Rules in Text Color take the colour of the paragraph's text; they round-trip as Text Color.
#[test]
fn text_color_rules_round_trip() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let rule = designcraft_doc::Rule { on: true, ..Default::default() };
    assert_eq!(rule.color, designcraft_doc::TEXT_COLOR);
    let para = designcraft_doc::ParaAttrs {
        rule_above: Some(rule.clone()),
        rule_below: Some(designcraft_doc::Rule { color: "[Black]".into(), ..rule }),
        kashidas: Some(false),
        ..Default::default()
    };
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Ruled", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().paras[0].para = para.clone();
    let bytes = export_idml(&d);
    let story = zip_text(&bytes, "Stories/");
    assert!(story.contains(r#"<RuleAboveColor type="string">Text Color</RuleAboveColor>"#), "{story}");
    assert!(story.contains(r#"Kashidas="KashidasOff""#), "{story}");
    let back = import_idml(&bytes).unwrap();
    let p = &back.stories.values().find(|s| s.text == "Ruled").unwrap().paras[0];
    assert_eq!((p.para.rule_above.as_ref(), p.para.rule_below.as_ref()), (para.rule_above.as_ref(), para.rule_below.as_ref()));
    assert_eq!(p.para.kashidas, Some(false));
}

fn optical_story(pref: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <StoryPreference {pref} StoryOrientation="Horizontal" StoryDirection="LeftToRightDirection"/>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>“Hung” here.</Content><Br/></CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body" IgnoreEdgeAlignment="true">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>“Flush” here.</Content></CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#
    )
}

/// Story ▸ Optical Margin Alignment and its size, and Ignore Optical Margin on paragraphs and
/// paragraph styles, survive import and export.
#[test]
fn story_optical_margin_round_trips() {
    let story = |d: &Document| d.stories.values().find(|s| s.text.starts_with("“Hung”")).cloned().unwrap();
    let d = import_idml_with(&fixture_with_story(&optical_story(r#"OpticalMarginAlignment="true" OpticalMarginSize="18""#)), &|_| None).unwrap();
    let s = story(&d);
    assert_eq!(s.optical_margin, designcraft_doc::OpticalMargin { on: true, size: 18.0 });
    assert_eq!((s.paras[0].para.ignore_optical_margin, s.paras[1].para.ignore_optical_margin), (None, Some(true)));
    let bytes = export_idml(&d);
    let text = zip_text(&bytes, "Stories/");
    assert!(text.contains(r#"OpticalMarginAlignment="true" OpticalMarginSize="18""#), "{text}");
    assert!(text.contains(r#"IgnoreEdgeAlignment="true""#), "{text}");
    let back = story(&import_idml(&bytes).unwrap());
    assert_eq!(back.optical_margin, s.optical_margin);
    assert_eq!(back.paras[1].para.ignore_optical_margin, Some(true));
    // Sizes outside InDesign's range are clamped; malformed ones and an absent preference are the default.
    for (pref, want) in [
        (r#"OpticalMarginAlignment="true" OpticalMarginSize="1e9""#, (true, 1296.0)),
        (r#"OpticalMarginAlignment="true" OpticalMarginSize="0""#, (true, 0.1)),
        (r#"OpticalMarginAlignment="true" OpticalMarginSize="NaN""#, (true, 12.0)),
        (r#"OpticalMarginAlignment="false""#, (false, 12.0)),
    ] {
        let d = import_idml_with(&fixture_with_story(&optical_story(pref)), &|_| None).unwrap();
        let om = story(&d).optical_margin;
        assert_eq!((om.on, om.size), want, "{pref}");
    }
    // On a paragraph style.
    let d = import_idml_with(&fixture_with_styles(&keep_styles(r#"IgnoreEdgeAlignment="true""#)), &|_| None).unwrap();
    assert!(d.styles.resolve_para_style("Body").0.ignore_optical_margin);
    let styles = zip_text(&export_idml(&d), "Resources/Styles.xml");
    assert!(styles.contains(r#"IgnoreEdgeAlignment="true""#), "{styles}");
}

/// `[Basic Paragraph]` is InDesign's `$ID/NormalParagraphStyle`, both ways.
#[test]
fn basic_paragraph_is_normal_paragraph_style() {
    let d = import_idml_with(&fixture(), &|_| None).unwrap();
    let basic = d.styles.para(st::BASIC_PARAGRAPH).unwrap();
    assert_eq!(basic.based_on.as_deref(), Some(designcraft_doc::NO_PARA_STYLE));
    assert_eq!(d.styles.para("Text/Body").unwrap().based_on.as_deref(), Some(st::BASIC_PARAGRAPH));
    let s = d.stories.values().find(|s| s.text.starts_with("Hello")).unwrap();
    assert_eq!(s.paras[1].style, st::BASIC_PARAGRAPH);
    assert!(d.styles.paragraph.iter().all(|p| !p.name.contains("NormalParagraphStyle")));
    let bytes = export_idml(&d);
    let styles = zip_text(&bytes, "Resources/Styles.xml");
    assert!(styles.contains(r#"Self="ParagraphStyle/$ID/NormalParagraphStyle" Name="$ID/NormalParagraphStyle""#), "{styles}");
    assert!(zip_text(&bytes, "Stories/").contains(r#"AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle""#));
    let back = import_idml(&bytes).unwrap();
    assert_eq!(back.styles.paragraph.iter().filter(|p| p.name == st::BASIC_PARAGRAPH).count(), 1);
}

/// Like InDesign, the export carries the document's default story preference, which IDML readers expect.
#[test]
fn export_writes_the_document_story_preference() {
    let d = import_idml_with(&fixture(), &|_| None).unwrap();
    let prefs = zip_text(&export_idml(&d), "Resources/Preferences.xml");
    assert!(prefs.contains(r#"<StoryPreference OpticalMarginAlignment="false" OpticalMarginSize="12" FrameType="TextFrameType" StoryOrientation="Horizontal" StoryDirection="LeftToRightDirection"/>"#), "{prefs}");
}

/// Page items, frames, tables and preferences an IDML file leaves unset are InDesign's defaults
/// for a new document.
#[test]
fn absent_item_and_document_attributes_take_indesign_defaults() {
    use designcraft_doc::{Cap, FirstBaseline, Join, StrokeAlign, VerticalJustification};
    use designcraft_geom::corners::CornerShape;
    let path = |x: f64| {
        let pts: String = [(x, 0.0), (x, 50.0), (x + 50.0, 50.0), (x + 50.0, 0.0)]
            .iter()
            .map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#))
            .collect();
        format!(
            r#"<Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties>"#
        )
    };
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0" Self="d">
<NumberingList Self="NumberingList/Steps" Name="Steps"/>
<RootTableStyleGroup Self="rts"><TableStyle Self="TableStyle/Banded" Name="Banded" StartRowFillCount="1"/></RootTableStyleGroup>
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Table Self="tb" StartRowFillCount="1" StartColumnFillCount="2"><Row Self="r0" Name="0"/><Column Self="c0" Name="0"/><Cell Self="ce" Name="0:0"/></Table></CharacterStyleRange></ParagraphStyleRange></Story>
<Spread Self="sp1"><Page Self="p1"/>
<Rectangle Self="plain">{}</Rectangle>
<Rectangle Self="round" TopLeftCornerOption="RoundedCorner" TopRightCornerOption="RoundedCorner" BottomLeftCornerOption="RoundedCorner" BottomRightCornerOption="RoundedCorner">{}</Rectangle>
<Rectangle Self="legacy" CornerOption="RoundedCorner">{}</Rectangle>
<Rectangle Self="sized" TopLeftCornerOption="RoundedCorner" TopLeftCornerRadius="5">{}</Rectangle>
<TextFrame Self="tf" ParentStory="s1">{}</TextFrame>
</Spread>
</Document>"#,
        path(0.0),
        path(100.0),
        path(200.0),
        path(300.0),
        path(400.0)
    );
    let d = import_idml_with(&zip_files(&[("designmap.xml", &designmap)]), &|_| None).unwrap();
    // Document Setup, margins and columns, grids, Advanced Type, transparency, black.
    let s = &d.settings;
    assert_eq!((s.page_width, s.page_height, s.facing_pages, s.intent), (612.0, 792.0, true, designcraft_doc::Intent::Print));
    assert_eq!((s.bleed, s.slug), ([0.0; 4], [0.0; 4]));
    let page = &d.spreads[0].pages[0];
    assert_eq!((page.margins.top, page.margins.bottom, page.margins.inside, page.margins.outside), (36.0, 36.0, 36.0, 36.0));
    assert_eq!((page.columns.count, page.columns.gutter), (1, 12.0));
    assert_eq!((s.baseline_grid.start, s.baseline_grid.increment, s.baseline_grid.view_threshold), (36.0, 12.0, 0.75));
    assert_eq!((s.grid.horizontal, s.grid.vertical, s.grid.subdivisions, s.grid.in_back), (72.0, 72.0, 8, true));
    let a = &s.advanced_type;
    assert_eq!((a.superscript_size, a.superscript_position, a.subscript_size, a.subscript_position), (58.3, 33.3, 58.3, 33.3));
    assert_eq!((s.blend_space, s.overprint_black, s.keyboard_increment), (designcraft_doc::BlendSpace::Cmyk, true, 1.0));
    // Fill, stroke, transparency, wrap and corners of a frame with no attributes.
    let item = |n: usize| d.spreads[0].items[n].clone();
    let plain = item(0);
    assert!(plain.fill.is_none() && plain.stroke.is_none());
    let st = &plain.stroke;
    assert_eq!((st.weight, st.miter_limit, st.cap, st.join, st.align), (1.0, 4.0, Cap::Butt, Join::Miter, StrokeAlign::Center));
    assert_eq!((plain.opacity, plain.blend, plain.wrap.mode), (1.0, designcraft_color::BlendMode::Normal, designcraft_doc::WrapMode::None));
    assert!(plain.corners.is_none());
    // A corner shape without a size: 12 pt.
    for n in [1, 2] {
        assert_eq!(item(n).corners.corners.map(|c| (c.shape, c.size)), [(CornerShape::Rounded, 12.0); 4], "item {n}");
    }
    assert_eq!(item(3).corners.corners[0].size, 5.0);
    // Text Frame Options.
    let tf = item(4);
    let o = &tf.text_frame().unwrap().options;
    assert_eq!((o.columns, o.gutter, o.inset, o.balance_columns, o.ignore_wrap), (1, 12.0, [0.0; 4], false, false));
    assert_eq!((o.vertical_justification, o.first_baseline, o.first_baseline_min), (VerticalJustification::Top, FirstBaseline::Ascent, 0.0));
    assert_eq!((o.auto_size, o.auto_size_ref), (designcraft_doc::AutoSize::Off, 4), "auto-size from the centre");
    // Numbered lists don't continue across stories.
    assert_eq!(d.settings.lists, vec![designcraft_doc::NumberedList { name: "Steps".into(), continue_across_stories: false }]);
    // Table and cell options.
    let t = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!((t.options.space_before, t.options.space_after, t.options.repeat_header), (4.0, -4.0, true));
    assert_eq!((t.options.border.weight, t.options.border.color.as_str()), (1.0, "[Black]"));
    assert_eq!((t.rows[0].mode, t.rows[0].height), (designcraft_doc::RowHeightMode::AtLeast, 3.0));
    // Alternating fills: the first rows or columns Black 20 %, the next None.
    let fills = |a: &designcraft_doc::AltFills| (a.first_color.clone(), a.first_tint, a.next_color.clone(), a.next_tint, a.next);
    let want = ("[Black]".to_string(), 0.2f32, "[None]".to_string(), 1.0f32, 1);
    assert_eq!(fills(t.options.alt_rows.as_ref().unwrap()), want);
    let cols = t.options.alt_cols.as_ref().unwrap();
    assert_eq!((fills(cols), cols.first), (want.clone(), 2));
    let banded = d.styles.table.iter().find(|s| s.name == "Banded").unwrap();
    let mut bt = designcraft_doc::Table::new(0, 1, 1, 0, 0, 100.0);
    d.styles.resolve_table_style(&banded.name).apply_to(&mut bt, &d.styles.cell);
    assert_eq!(fills(bt.options.alt_rows.as_ref().unwrap()), want);
    let c = t.cell(0, 0).unwrap();
    assert_eq!((c.insets, c.vj, c.fill.as_str()), ([4.0; 4], VerticalJustification::Top, "[None]"));
    for e in &c.strokes {
        assert_eq!((e.weight, e.color.as_str(), e.tint, &e.kind), (1.0, "[Black]", 1.0, &designcraft_doc::StrokeType::Solid));
    }
}

/// #2615: a text frame whose path is a slightly slanted rectangle (here its top and bottom drop
/// 2.09 pt across 207.75 pt) is imported as a rectangle with the slant in its transform. Its text
/// starts at the column edge and a heading that fits stays on one line, instead of the sloped top
/// edge cutting the first lines as in a shaped frame.
#[test]
fn slightly_slanted_text_frame_sets_its_text_in_the_rectangle() {
    let corners = [(-136.5, -74.69600535168195), (-136.5, 93.6875), (71.24999999999999, 91.6022553516819), (71.24999999999999, -76.78125000000001)];
    let pts: String =
        corners.iter().map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#)).collect();
    let body = "Body text follows the heading and fills a few more lines of the frame so that the story has more than one paragraph.";
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0" Self="d">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Content>Results at a glance</Content><Br/><Content>{body}</Content></CharacterStyleRange></ParagraphStyleRange></Story>
<Spread Self="sp1"><Page Self="p1"/>
<TextFrame Self="tf" ParentStory="s1" ItemTransform="1 0 0 1 300 300" GradientFillLength="100" GradientFillStart="-100 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties></TextFrame>
</Spread>
</Document>"#
    );
    let d = import_idml_with(&zip_files(&[("designmap.xml", &designmap)]), &|_| None).unwrap();
    let it = &d.spreads[0].items[0];
    // The frame is where InDesign drew it: its corners on the spread are unchanged.
    let anchors = &it.path.subpaths[0].anchors;
    for (a, &(x, y)) in anchors.iter().zip(&corners) {
        let p = it.xf * a.p;
        assert!((p.x - (x + 300.0)).abs() < 1e-9 && (p.y - (y + 300.0)).abs() < 1e-9, "{p:?} vs {x} {y}");
    }
    // An explicit gradient vector moves with the path: it is still where InDesign put it.
    let [x0, y0, x1, y1] = it.fill.gradient_vector.expect("gradient vector");
    for ((x, y), (ex, ey)) in [(x0, y0), (x1, y1)].into_iter().zip([(-100.0, 0.0), (0.0, 0.0)]) {
        let p = it.xf * designcraft_geom::Point::new(x, y);
        assert!((p.x - (ex + 300.0)).abs() < 1e-9 && (p.y - (ey + 300.0)).abs() < 1e-9, "{p:?} vs {ex} {ey}");
    }
    let sid = it.text_frame().unwrap().story;
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    let lines: Vec<_> = cs.frames[0].lines.iter().collect();
    assert!(lines.len() >= 3, "{} lines", lines.len());
    let area = it.text_area();
    assert!((lines[0].x0 - area.x0).abs() < 1e-9 && (lines[0].x1 - area.x1).abs() < 1e-9, "first line {}..{} in {area:?}", lines[0].x0, lines[0].x1);
    assert_eq!(lines.iter().filter(|l| l.para == 0).count(), 1, "the heading fits on one line");
    assert!(lines.iter().all(|l| (l.x0 - area.x0).abs() < 1e-9), "every line starts at the column edge");
}

/// #2615: a linear gradient (fill and stroke) on a slanted text frame keeps the colour it had in
/// the frame's original space at points off its axis. Mapping only the vector's endpoints back
/// would tilt the parameter field: here the frame's sides lean 8 pt over its 300 pt height, and
/// the spread point (300, 300) is half-way along the gradient.
#[test]
fn a_slanted_text_frames_gradient_keeps_its_parameter_off_the_axis() {
    let corners = [(246.0, 0.0), (254.0, 300.0), (354.0, 300.0), (346.0, 0.0)];
    let pts: String =
        corners.iter().map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#)).collect();
    let graphic = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Graphic xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
<Color Self="Color/From" Model="Process" Space="CMYK" ColorValue="0 0 0 0" Name="From"/>
<Color Self="Color/To" Model="Process" Space="CMYK" ColorValue="0 0 0 100" Name="To"/>
<Gradient Self="Gradient/Ramp" Type="Linear" Name="Ramp">
<GradientStop Self="g0" StopColor="Color/From" Location="0"/>
<GradientStop Self="g1" StopColor="Color/To" Location="100"/>
</Gradient>
</idPkg:Graphic>"#;
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0" Self="d">
<idPkg:Graphic src="Resources/Graphic.xml"/>
<Spread Self="sp1"><Page Self="p1"/>
<TextFrame Self="tf" ItemTransform="1 0 0 1 0 0" FillColor="Gradient/Ramp" StrokeColor="Gradient/Ramp" StrokeWeight="2" GradientFillStart="250 150" GradientFillLength="100" GradientStrokeStart="250 150" GradientStrokeLength="100"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties></TextFrame>
</Spread>
</Document>"#
    );
    let d = import_idml_with(&zip_files(&[("designmap.xml", &designmap), ("Resources/Graphic.xml", graphic)]), &|_| None).unwrap();
    let it = &d.spreads[0].items[0];
    // The frame is unslanted: its path is the rectangle, the slant is in its transform, and its
    // corners on the spread are where InDesign drew them.
    let rect = [(250.0, 0.0), (250.0, 300.0), (350.0, 300.0), (350.0, 0.0)];
    for (a, (&(x, y), &(ex, ey))) in it.path.subpaths[0].anchors.iter().zip(rect.iter().zip(&corners)) {
        assert!((a.p.x - x).abs() < 1e-9 && (a.p.y - y).abs() < 1e-9, "path {:?} vs {x} {y}", a.p);
        let p = it.xf * a.p;
        assert!((p.x - ex).abs() < 1e-9 && (p.y - ey).abs() < 1e-9, "corner {p:?} vs {ex} {ey}");
    }
    // The parameter along each gradient at an off-axis spread point is the one it had before the
    // frame was unslanted: (250, 150) to (350, 150), so x = 275 is a quarter and x = 300 a half.
    let param = |v: [f64; 4], p: designcraft_geom::Point| {
        let d = designcraft_geom::Point::new(v[2], v[3]) - designcraft_geom::Point::new(v[0], v[1]);
        (p - designcraft_geom::Point::new(v[0], v[1])).dot(d) / d.hypot2()
    };
    for (x, want) in [(275.0, 0.25), (300.0, 0.5)] {
        let p = it.xf.inverse() * designcraft_geom::Point::new(x, 300.0);
        for (what, v) in [("fill", it.fill.gradient_vector), ("stroke", it.stroke.gradient_vector)] {
            let v = v.unwrap_or_else(|| panic!("{what} gradient vector"));
            let got = param(v, p);
            assert!((got - want).abs() < 1e-9, "{what} at x = {x}: {got} instead of {want}");
        }
    }
}

/// InDesign: a break character ends its paragraph (`<Br/>` with a ParagraphBreakType closes the
/// range); the text after it is a paragraph with its own style, set on the next page of the
/// break's parity.
const ODD_PAGE_BREAK_STORY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Text%3aBody">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Body</Content></CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" ParagraphBreakType="NextOddPage"><Br/></CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle" Justification="CenterAlign">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>1</Content></CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;

#[test]
fn odd_page_break_ends_its_paragraph_and_keeps_its_parity() {
    let mut d = import_idml_with(&fixture_with_story(ODD_PAGE_BREAK_STORY), &|_| None).unwrap();
    let sid = *d.stories.keys().next().unwrap();
    let story = &d.stories[&sid];
    assert_eq!(story.text, format!("Body{}\n1", st::ODD_PAGE_BREAK));
    assert_eq!(story.paras.len(), 2);
    assert_eq!(story.paras[0].style, "Text/Body");
    assert_eq!(story.paras[1].style, st::BASIC_PARAGRAPH);
    assert_eq!(story.paras[1].para.align, Some(designcraft_doc::Align::Center));
    // Export writes the break as the paragraph's one `Br`; importing that gives the same story.
    let back = import_idml(&export_idml(&d)).unwrap();
    let again = back.stories.values().next().unwrap();
    assert_eq!(again.text, story.text);
    assert_eq!(again.paras, story.paras);
    // The fixture's frames are on pages v and vi: the next odd page after v has no frame.
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    assert_eq!(cs.frames[0].lines.len(), 1, "no empty line after the break");
    assert!(cs.frames[1].lines.is_empty());
    assert_eq!(cs.overset_at, Some(story.text.len() - 1));
    // Numbered from 4, the second frame is on page 5: "1" starts there.
    d.sections[0].start_number = Some(4);
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    assert_eq!(cs.overset_at, None);
    assert_eq!(cs.frames[1].lines.iter().map(|l| l.para).collect::<Vec<_>>(), vec![1]);
}

/// A section numbered in Kanji: page names, the folio a page-number marker draws, and a round trip.
#[test]
fn kanji_page_numbers() {
    let designmap = DESIGNMAP.replace(">LowerRoman<", ">Kanji<");
    let bytes = zip_files(&[
        ("designmap.xml", &designmap),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let mut d = import_idml(&bytes).unwrap();
    assert_eq!(d.sections[0].style, designcraft_doc::NumberStyle::Kanji);
    assert_eq!((d.page_name(0), d.page_name(1)), ("五".to_string(), "六".to_string()));
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.sections[0].style, designcraft_doc::NumberStyle::Kanji);
    assert_eq!(back.page_name(1), "六");

    // The marker draws the same glyphs as the page name typed in its place.
    let sid = *d.stories.keys().next().unwrap();
    let at = d.story(sid).unwrap().text.find(st::PAGE_NUMBER).unwrap();
    let marker = |d: &Document| {
        let cs = designcraft_compose::compose_story(d, sid, &Default::default());
        cs.frames
            .iter()
            .enumerate()
            .find_map(|(fi, f)| {
                let gids: Vec<u32> = f.lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.byte == at).map(|g| g.gid).collect();
                (!gids.is_empty()).then_some((fi, gids))
            })
            .unwrap()
    };
    let (frame, folio) = marker(&d);
    let name = d.page_name(frame);
    assert_eq!(name.len(), st::PAGE_NUMBER.len_utf8(), "same byte length keeps the story's ranges");
    let story = d.story_mut(sid).unwrap();
    story.text.replace_range(at..at + name.len(), &name);
    assert_eq!(marker(&d), (frame, folio));
}

#[test]
fn imports_hand_written_fixture() {
    let d = import_idml_with(&fixture(), &|_| None).unwrap();
    assert_fixture_settings_and_pages(&d);
    assert_fixture_sections_and_layers(&d);
    assert_fixture_swatches(&d);
    assert_fixture_styles(&d);
    assert_fixture_text(&d);
    assert_fixture_items(&d);
}

#[test]
fn color_and_tint_export_preserves_decimal_values_and_round_trips() {
    for (cmyk, tint) in [("0 85 90 5", "40"), ("0 85.125 90 5", "40.125"), ("0 85 90 5", "0"), ("0 85 90 5", "100")] {
        let rgb = "17 127.125 255";
        let graphic = GRAPHIC
            .replace("10 20 30 40", cmyk)
            .replace("255 0 0", rgb)
            .replace(r#"Name="$ID/" Visible="false""#, r#"Name="Process Ink" Visible="true""#)
            .replace(r#"TintValue="50""#, &format!(r#"TintValue="{tint}""#));
        let spread = SPREAD.replace(r#"FillColor="Tint/Brand 50%25""#, &format!(r#"FillColor="Tint/Brand 50%25" FillTint="{tint}""#));
        let input = zip_files(&[
            ("designmap.xml", DESIGNMAP),
            ("Resources/Graphic.xml", &graphic),
            ("Resources/Styles.xml", STYLES),
            ("Resources/Preferences.xml", PREFS),
            ("MasterSpreads/MasterSpread_m1.xml", MASTER),
            ("Spreads/Spread_sp1.xml", &spread),
            ("Stories/Story_s1.xml", STORY),
        ]);
        let original = import_idml_with(&input, &|_| None).unwrap();
        let output = export_idml(&original);
        let graphics = zip_text(&output, "Resources/Graphic.xml");
        for attr in [format!(r#"ColorValue="{cmyk}""#), format!(r#"ColorValue="{rgb}""#), format!(r#"TintValue="{tint}""#)] {
            assert!(graphics.contains(&attr), "missing {attr}");
        }
        assert!(zip_text(&output, "Spreads/").contains(&format!(r#"FillTint="{tint}""#)));
        let back = import_idml_with(&output, &|_| None).unwrap();
        for name in ["Process Ink", "Brand", "Brand 50%"] {
            assert_eq!(back.swatch(name).unwrap().value, original.swatch(name).unwrap().value);
        }
        for doc in [&original, &back] {
            let frame = doc.stories.values().next().unwrap().frames[0];
            let fill = &doc.item(frame).unwrap().fill;
            assert_eq!(fill.swatch, "Brand 50%");
            assert_eq!(fill.tint, (tint.parse::<f64>().unwrap() / 100.0) as f32);
        }
    }
}

#[test]
fn ink_density_and_print_flag_round_trip() {
    let inks = r#"<Ink Self="Ink/Brand" Name="Brand" NeutralDensity="0.9" PrintInk="false"/>
<Ink Self="Ink/$ID/Process Cyan" Name="$ID/Process Cyan" NeutralDensity="0.610" PrintInk="true"/>
<Ink Self="Ink/$ID/Process Black" Name="$ID/Process Black" NeutralDensity="1.2"/>
<Ink Self="Ink/Unlisted" Name="Unlisted" NeutralDensity="2.5"/>"#;
    let graphic = GRAPHIC.replace("</idPkg:Graphic>", &format!("{inks}</idPkg:Graphic>"));
    let input = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", &graphic),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let original = import_idml_with(&input, &|_| None).unwrap();
    let check = |d: &Document| {
        let brand = d.inks.settings("Brand").unwrap();
        assert_eq!((brand.neutral_density, brand.print), (Some(0.9), false));
        assert_eq!(d.inks.settings("Black").unwrap().neutral_density, Some(1.2));
        assert!(d.inks.settings("Cyan").is_none(), "a density equal to the default is not stored");
    };
    check(&original);
    assert_eq!(original.inks.settings("Unlisted").unwrap().neutral_density, Some(2.5));
    let (output, warnings) = export_idml_report(&original, &ExportOptions::default());
    let graphics = zip_text(&output, "Resources/Graphic.xml");
    assert!(graphics.contains(r#"NeutralDensity="0.9""#) && graphics.contains(r#"NeutralDensity="1.2""#), "{graphics}");
    assert_eq!(graphics.matches(r#"PrintInk="false""#).count(), 1);
    assert!(!graphics.contains("Unlisted"));
    assert!(warnings.iter().any(|w| w.starts_with("1 ink setting(s) for inks without a swatch")), "{warnings:?}");
    check(&import_idml_with(&output, &|_| None).unwrap());
}

fn assert_fixture_settings_and_pages(d: &Document) {
    assert_eq!(d.title, "Fixture");
    assert!(d.settings.facing_pages);
    assert_eq!((d.settings.page_width, d.settings.page_height), (500.0, 700.0));
    assert_eq!(d.settings.bleed[0], 9.0);
    assert_eq!(d.page_count(), 2);
    let sp = &d.spreads[0];
    assert_eq!(sp.pages[0].side, designcraft_doc::PageSide::Left);
    assert_eq!(sp.pages[1].side, designcraft_doc::PageSide::Right);
    assert_eq!(sp.pages[1].x, 500.0);
    assert_eq!(sp.pages[0].margins.inside, 20.0);
    assert_eq!(sp.pages[0].columns.count, 3);
    assert_eq!(sp.pages[1].columns.count, 2, "falls back to the default margin preference");
    assert_eq!(sp.pages[0].parent, Some(d.parents[0].id));
    let info = d.parents[0].parent.as_ref().unwrap();
    assert_eq!((info.prefix.as_str(), info.name.as_str()), ("A", "Parent"));
}

fn assert_fixture_sections_and_layers(d: &Document) {
    // Sections.
    assert_eq!(d.page_name(0), "v");
    assert_eq!(d.page_name(1), "vi");
    // Layers.
    assert_eq!(d.layers[0].name, "Art");
    assert_eq!(d.layers[0].color, [255, 0, 0]);
}

fn assert_fixture_swatches(d: &Document) {
    // Swatches.
    assert!(matches!(d.swatch("Brand").unwrap().value, SwatchValue::Color { color_type: designcraft_color::ColorType::Spot, .. }));
    assert!(matches!(&d.swatch("Brand 50%").unwrap().value, SwatchValue::Tint { base, tint } if base == "Brand" && *tint == 0.5));
    let SwatchValue::Gradient { gradient } = &d.swatch("Fade").unwrap().value else { panic!("gradient") };
    assert_eq!(gradient.kind, designcraft_color::GradientKind::Radial);
    assert_eq!(gradient.stops[1].color, Color::cmyk(0.1, 0.2, 0.3, 0.4));
    assert!((gradient.stops[0].midpoint - 0.3).abs() < 1e-6);
    assert_eq!(gradient.stops[0].swatch.as_deref(), Some("Brand"), "a stop on a swatch keeps it");
    assert_eq!(gradient.stops[1].swatch, None, "an unnamed color stays plain");
    // The parent rectangle used an unnamed colour → value-named swatch.
    let mr = &d.parents[0].items[0];
    assert_eq!(mr.fill.swatch, "C=10 M=20 Y=30 K=40");
    assert_eq!(mr.bounds(), Rect::new(20.0, 20.0, 100.0, 50.0));
}

fn assert_fixture_styles(d: &Document) {
    // Styles.
    let body = d.styles.para("Text/Body").expect("grouped style");
    assert_eq!(body.based_on.as_deref(), Some(st::BASIC_PARAGRAPH));
    assert_eq!(body.chars.size, Some(10.0));
    assert_eq!(body.chars.leading, Some(designcraft_doc::Leading::Points(13.0)));
    assert_eq!(body.para.align, Some(designcraft_doc::Align::LeftJustified));
    assert_eq!(d.styles.char_style("Strong").unwrap().chars.font_style.as_deref(), Some("Bold"));
}

fn assert_fixture_text(d: &Document) {
    // Frames, threads, text.
    let story = d.stories.values().next().unwrap();
    assert_eq!(story.text, format!("Hello & bold\nPage {}\tend{}\nafter", st::PAGE_NUMBER, st::FRAME_BREAK));
    assert_eq!(story.paras.len(), 3);
    assert_eq!(story.paras[0].style, "Text/Body");
    assert_eq!(story.paras[1].style, st::BASIC_PARAGRAPH);
    assert_eq!(story.paras[1].para.align, Some(designcraft_doc::Align::Center));
    let bold = story.runs().find(|(r, _)| story.text[r.clone()].starts_with("bold")).unwrap().1;
    assert_eq!(bold.style, "Strong");
    assert_eq!(bold.over.size, Some(14.0));
    assert_eq!(story.frames.len(), 2);
    let f1 = d.item(story.frames[0]).unwrap();
    assert_eq!(f1.bounds(), Rect::new(50.0, 50.0, 350.0, 250.0));
    assert_eq!(f1.fill.swatch, "Brand 50%");
    let o = &f1.text_frame().unwrap().options;
    assert_eq!((o.columns, o.gutter, o.inset), (2, 8.0, [1.0, 2.0, 3.0, 4.0]));
    assert_eq!(d.item(story.frames[1]).unwrap().bounds(), Rect::new(550.0, 50.0, 650.0, 150.0));
}

fn assert_fixture_items(d: &Document) {
    let sp = &d.spreads[0];
    // Group child keeps its own transform relative to the group.
    let g = sp.items.iter().find(|i| i.shape == Shape::Group).unwrap();
    assert_eq!(g.bounds(), Rect::new(510.0, 370.0, 560.0, 420.0));
    let oval = &g.children()[0];
    assert_eq!(oval.fill.swatch, "Fade");
    assert_eq!((oval.stroke.swatch.as_str(), oval.stroke.weight), ("Brand", 2.0));
    // Linked image with a missing file: link recorded, no data; stroke from the object style.
    let img = sp.items.iter().find(|i| i.graphic().is_some()).unwrap();
    assert_eq!(img.stroke.swatch, "[Black]");
    let a = &d.assets[&img.graphic().unwrap().asset];
    assert_eq!(a.link.as_deref(), Some("/definitely/missing dir/photo.jpg"));
    assert!(a.data.is_empty());
    assert_eq!(a.mime, "image/jpeg");
    assert_eq!(a.name, "photo.jpg");
}

/// Hand-written inset encodings, independent of the exporter's four-item list.
fn inset_fixture_zip(preference: &str, object_styles: &str) -> Vec<u8> {
    let designmap = format!(
        r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <RootObjectStyleGroup Self="ro">{object_styles}</RootObjectStyleGroup>
          <idPkg:Spread src="Spreads/Spread_s.xml"/>
        </Document>"#
    );
    let spread = format!(
        r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="s">
            <Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/>
            <TextFrame Self="f" AppliedObjectStyle="ObjectStyle/Padded">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
                <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              {preference}
            </TextFrame>
          </Spread>
        </idPkg:Spread>"#
    );
    zip_files(&[("designmap.xml", &designmap), ("Spreads/Spread_s.xml", &spread)])
}

fn inset_fixture(preference: &str, object_styles: &str) -> Document {
    import_idml(&inset_fixture_zip(preference, object_styles)).unwrap()
}

fn frame_inset(d: &Document) -> [f64; 4] {
    d.spreads[0].items[0].text_frame().unwrap().options.inset
}

fn inset_list(values: &[&str]) -> String {
    let items = values.iter().map(|v| format!(r#"<ListItem type="unit">{v}</ListItem>"#)).collect::<String>();
    format!(r#"<Properties><InsetSpacing type="list">{items}</InsetSpacing></Properties>"#)
}

#[test]
fn imports_scalar_inset_properties_like_lists_and_attributes() {
    let scalar =
        inset_fixture(r#"<TextFramePreference><Properties><InsetSpacing type="unit"> 9 </InsetSpacing></Properties></TextFramePreference>"#, "");
    let list = inset_fixture(&format!("<TextFramePreference>{}</TextFramePreference>", inset_list(&["9"; 4])), "");
    let attribute = inset_fixture(r#"<TextFramePreference InsetSpacing="9"/>"#, "");
    let untyped = inset_fixture(r#"<TextFramePreference><Properties><InsetSpacing>9</InsetSpacing></Properties></TextFramePreference>"#, "");
    assert_eq!(frame_inset(&scalar), [9.0; 4]);
    assert_eq!(frame_inset(&scalar), frame_inset(&list));
    assert_eq!(frame_inset(&scalar), frame_inset(&attribute));
    assert_eq!(frame_inset(&scalar), frame_inset(&untyped));
    assert_eq!(scalar.spreads[0].items[0].text_area(), Rect::new(9.0, 9.0, 91.0, 91.0));
    let round_trip = import_idml(&export_idml(&scalar)).unwrap();
    assert_eq!(frame_inset(&round_trip), [9.0; 4]);
}

#[test]
fn inset_property_keeps_precedence_over_attribute() {
    for (property, expected) in [
        (r#"<Properties><InsetSpacing type="unit">9</InsetSpacing></Properties>"#.to_string(), [9.0; 4]),
        (inset_list(&["1", "2", "3", "4"]), [1.0, 2.0, 3.0, 4.0]),
        (inset_list(&["1", "2", "3"]), [0.0; 4]),
        (r#"<Properties><InsetSpacing type="unit">invalid</InsetSpacing></Properties>"#.to_string(), [0.0; 4]),
    ] {
        let d = inset_fixture(&format!(r#"<TextFramePreference InsetSpacing="42">{property}</TextFramePreference>"#), "");
        assert_eq!(frame_inset(&d), expected, "{property}");
    }
}

#[test]
fn inset_spacing_rejects_malformed_and_nonfinite_values() {
    let mut preferences = vec![
        String::new(),
        "<TextFramePreference/>".to_string(),
        r#"<TextFramePreference><Properties><InsetSpacing type="list">9</InsetSpacing></Properties></TextFramePreference>"#.to_string(),
        r#"<TextFramePreference><Properties><InsetSpacing type="unit"><Other>9</Other></InsetSpacing></Properties></TextFramePreference>"#
            .to_string(),
    ];
    for value in ["", "invalid", "NaN", "inf", "-inf", "1e309"] {
        preferences.push(format!(r#"<TextFramePreference InsetSpacing="{value}"/>"#));
        preferences
            .push(format!(r#"<TextFramePreference><Properties><InsetSpacing type="unit">{value}</InsetSpacing></Properties></TextFramePreference>"#));
        preferences.push(format!("<TextFramePreference>{}</TextFramePreference>", inset_list(&["1", value, "3", "4"])));
    }
    for values in [&[][..], &["9"][..], &["1", "2", "3"][..], &["1", "2", "3", "4", "5"][..], &["1", "bad", "2", "3", "4"][..]] {
        preferences.push(format!("<TextFramePreference>{}</TextFramePreference>", inset_list(values)));
    }
    preferences.push(format!("<TextFramePreference>{}</TextFramePreference>", inset_list(&["1", "<Other>2</Other>", "3", "4"])));
    for preference in preferences {
        assert_eq!(frame_inset(&inset_fixture(&preference, "")), [0.0; 4], "{preference}");
    }
}

#[test]
fn inset_spacing_preserves_finite_signed_values_and_edge_order() {
    for value in ["0", "-2.5", " 4.5 "] {
        let expected = [value.trim().parse::<f64>().unwrap(); 4];
        for preference in [
            format!(r#"<TextFramePreference InsetSpacing="{value}"/>"#),
            format!(r#"<TextFramePreference><Properties><InsetSpacing type="unit">{value}</InsetSpacing></Properties></TextFramePreference>"#),
            format!("<TextFramePreference>{}</TextFramePreference>", inset_list(&[value; 4])),
        ] {
            assert_eq!(frame_inset(&inset_fixture(&preference, "")), expected, "{preference}");
        }
    }
    let d = inset_fixture(&format!("<TextFramePreference>{}</TextFramePreference>", inset_list(&["1", "-2", "3.5", "4"])), "");
    assert_eq!(frame_inset(&d), [1.0, -2.0, 3.5, 4.0], "top, left, bottom, right");
}

#[test]
fn imports_scalar_insets_in_object_style_without_replacing_frame_override() {
    let styles = r#"<ObjectStyle Self="ObjectStyle/Padded" Name="Padded" EnableTextFrameGeneralOptions="true">
      <TextFramePreference><Properties><InsetSpacing type="unit">9</InsetSpacing></Properties></TextFramePreference>
    </ObjectStyle>"#;
    let d = inset_fixture(r#"<TextFramePreference InsetSpacing="3"/>"#, styles);
    assert_eq!(d.styles.object.iter().find(|s| s.name == "Padded").unwrap().text_frame.as_ref().unwrap().inset, [9.0; 4]);
    assert_eq!(frame_inset(&d), [3.0; 4]);
}

/// A one-page spread part `Self` with one rectangle.
fn one_frame_spread(id: &str) -> String {
    format!(
        r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="{id}">
            <Page Self="{id}p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/>
            <Rectangle Self="{id}r" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="10 10"/><PathPointType Anchor="10 50"/>
                <PathPointType Anchor="50 50"/><PathPointType Anchor="50 10"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
            </Rectangle>
          </Spread>
        </idPkg:Spread>"#
    )
}

/// Writers differ in how a designmap `src` spells its part: percent-encoded, another case,
/// backslashes, a leading `./`. Those resolve; a part absent from the package is a warning that
/// names it, not silently dropped objects.
#[test]
fn designmap_parts_match_leniently_and_missing_ones_are_reported() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Spread src="Spreads/Spread_u1a%20b.xml"/>
          <idPkg:Spread src="./spreads\SPREAD_u2.xml"/>
          <idPkg:Spread src="Spreads/Spread_gone.xml"/>
        </Document>"#;
    let zip = zip_files(&[
        ("designmap.xml", designmap),
        ("Spreads/Spread_u1a b.xml", &one_frame_spread("u1")),
        ("Spreads/Spread_u2.xml", &one_frame_spread("u2")),
    ]);
    let r = import_idml_report(&zip, &|_| None).unwrap();
    assert_eq!(r.document.spreads.len(), 2, "both lenient spellings resolve");
    assert!(r.document.spreads.iter().all(|sp| sp.items.len() == 1), "the spreads keep their frames");
    assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    assert!(r.warnings[0].contains("Spreads/Spread_gone.xml"), "{:?}", r.warnings);

    // With every spread part missing the import fails, and the error names the part.
    let only_missing = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Spread src="Spreads/Spread_gone.xml"/>
        </Document>"#;
    let err = import_idml(&zip_files(&[("designmap.xml", only_missing)])).unwrap_err();
    assert!(err.to_string().contains("Spreads/Spread_gone.xml"), "{err}");
}

#[test]
fn percent_decode_keeps_malformed_escapes() {
    assert_eq!(import::percent_decode("a%20b%2"), "a b%2");
    assert_eq!(import::percent_decode("%é%zz"), "%é%zz");
    assert_eq!(import::uri_to_path("file:///C:/a%20b"), "C:/a b");
    assert_eq!(import::uri_to_path("file:/a%bé"), "/a%bé");
}

#[test]
fn rejects_non_idml() {
    assert!(import_idml(b"not a zip").is_err());
    let z = zip_files(&[("hello.txt", "x")]);
    assert!(matches!(import_idml(&z), Err(IdmlError::NotIdml(_))));
}

fn small_doc() -> Document {
    let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
    d.swatches.push(Swatch::color("Brand", Color::rgb(1.0, 0.0, 0.0)));
    d.swatches.push(Swatch {
        name: "Brand 30".into(),
        value: SwatchValue::Tint { base: "Brand".into(), tint: 0.3 },
        locked: false,
        named: true,
        hidden: false,
    });
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 300.0, 200.0), lid, "One\ttwo\nThree", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(700.0, 40.0, 900.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(f1, f2).unwrap();
    if let Some(s) = d.story_mut(sid) {
        s.format_chars(0..3, |f| f.over = CharAttrs { size: Some(20.0), fill: Some("Brand".into()), ..Default::default() });
        let end = s.len();
        s.insert(end, &format!(" {}\n", st::COLUMN_BREAK));
    }
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = designcraft_doc::Item::new(id, lid, Shape::Oval, shapes::ellipse(Rect::new(650.0, 300.0, 750.0, 380.0)));
    it.fill = Fill::swatch("Brand 30");
    it.xf = designcraft_geom::Affine::rotate_about(0.3, designcraft_geom::Point::new(700.0, 340.0));
    it.opacity = 0.5;
    d.insert_item(SpreadRef::Doc(1), it, None).unwrap();
    d
}

#[test]
fn round_trips_small_document() {
    let d = small_doc();
    let bytes = export_idml(&d);
    // The mimetype is the first, stored entry.
    assert_eq!(&bytes[30..38], b"mimetype");
    assert_eq!(&bytes[38..38 + MIMETYPE.len()], MIMETYPE.as_bytes());
    assert!(is_idml(&bytes));
    assert!(!is_idml(&zip_files_plain()));
    let back = import_idml(&bytes).unwrap();
    assert_eq!(back.page_count(), d.page_count());
    assert_eq!(back.spreads.len(), d.spreads.len());
    for (a, b) in d.spreads.iter().zip(&back.spreads) {
        for (pa, pb) in a.pages.iter().zip(&b.pages) {
            assert!((pa.x - pb.x).abs() < 0.01 && pa.side == pb.side);
        }
        assert_eq!(a.items.len(), b.items.len());
        for (ia, ib) in a.items.iter().zip(&b.items) {
            let (ra, rb) = (ia.bounds(), ib.bounds());
            assert!((ra.x0 - rb.x0).abs() < 0.01 && (ra.y1 - rb.y1).abs() < 0.01, "{ra:?} vs {rb:?}");
        }
    }
    let sa: Vec<&str> = d.stories.values().map(|s| s.text.as_str()).collect();
    let sb: Vec<&str> = back.stories.values().map(|s| s.text.as_str()).collect();
    assert_eq!(sa, sb);
    let s = back.stories.values().next().unwrap();
    assert_eq!(s.frames.len(), 2);
    assert_eq!(s.runs().next().unwrap().1.over.size, Some(20.0));
    assert_eq!(s.runs().next().unwrap().1.over.fill.as_deref(), Some("Brand"));
    let oval = back.spreads[1].items.iter().find(|i| i.shape == Shape::Oval).unwrap();
    assert_eq!(oval.fill.swatch, "Brand 30");
    assert!((oval.opacity - 0.5).abs() < 1e-6);
    assert!(back.swatch("Brand 30").is_some());
}

#[test]
fn page_colour_labels_round_trip_and_an_own_none_becomes_the_parents() {
    use designcraft_doc::PageLabel;
    let mut d = small_doc();
    std::sync::Arc::make_mut(&mut d.parents[0]).parent.as_mut().unwrap().color_label = PageLabel::named("Dark Green");
    let labels = [PageLabel::named("Red"), Some(PageLabel::None), None];
    assert!(d.page_count() >= labels.len());
    for (abs, l) in labels.iter().enumerate() {
        let (si, pi) = d.page_loc(abs).unwrap();
        std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].color_label = l.clone();
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    let own = |abs: usize| back.page(abs).unwrap().color_label.clone();
    assert_eq!([own(0), own(1), own(2)], [PageLabel::named("Red"), None, None]);
    assert_eq!(back.parents[0].parent.as_ref().unwrap().color_label, PageLabel::named("Dark Green"));
}

#[test]
fn a_page_colour_outside_the_label_table_is_reported_once_and_sets_no_label() {
    let labelled = |first: &str, second: &str| {
        let color = |name: &str| format!(r#"<Properties><PageColor type="enumeration">{name}</PageColor></Properties>"#);
        let spread = SPREAD
            .replace(r#"ItemTransform="1 0 0 1 -500 -350">"#, &format!(r#"ItemTransform="1 0 0 1 -500 -350">{}"#, color(first)))
            .replace(r#"ItemTransform="1 0 0 1 0 -350"/>"#, &format!(r#"ItemTransform="1 0 0 1 0 -350">{}</Page>"#, color(second)));
        let zip = zip_files(&[
            ("designmap.xml", DESIGNMAP),
            ("Resources/Graphic.xml", GRAPHIC),
            ("Resources/Styles.xml", STYLES),
            ("Resources/Preferences.xml", PREFS),
            ("Spreads/Spread_sp1.xml", &spread),
            ("Stories/Story_s1.xml", STORY),
        ]);
        let r = import_idml_report(&zip, &|_| None).unwrap();
        let labels: Vec<_> = r.document.spreads[0].pages.iter().map(|p| p.color_label.clone()).collect();
        (labels, r.warnings.iter().filter(|w| w.contains("colour label")).count())
    };
    assert_eq!(labelled("Pink", "Pink"), (vec![None, None], 1));
    assert_eq!(labelled("Red", "UseMasterColor"), (vec![designcraft_doc::PageLabel::named("Red"), None], 0));
}

#[test]
fn gradient_stops_keep_their_swatches_through_a_round_trip() {
    use designcraft_color::{ColorType, Gradient, GradientKind, GradientStop};
    let mut d = Document::new(&NewDocument::default());
    let gold = Color::cmyk(0.0, 0.3, 0.9, 0.1);
    d.swatches.push(Swatch { value: SwatchValue::Color { color: gold, color_type: ColorType::Spot }, ..Swatch::color("Gold", gold) });
    d.swatches.push(Swatch { value: SwatchValue::Tint { base: "Gold".into(), tint: 0.4 }, ..Swatch::color("Gold 40%", gold) });
    let on = |offset: f32, name: &str| GradientStop {
        swatch: Some(name.into()),
        ..GradientStop::new(offset, designcraft_color::swatch::resolve(&d.swatches, name, 1.0).unwrap())
    };
    let stops = vec![on(0.0, "Gold"), on(0.3, "Gold 40%"), GradientStop::new(0.6, Color::cmyk(0.5, 0.0, 0.0, 0.0)), on(1.0, "[Paper]")];
    d.swatches.push(Swatch {
        value: SwatchValue::Gradient { gradient: Gradient { kind: GradientKind::Linear, stops } },
        ..Swatch::color("Gold fade", gold)
    });
    let back = import_idml(&export_idml(&d)).unwrap();
    let SwatchValue::Gradient { gradient } = &back.swatch("Gold fade").unwrap().value else { panic!("gradient") };
    let names: Vec<Option<&str>> = gradient.stops.iter().map(|s| s.swatch.as_deref()).collect();
    assert_eq!(names, [Some("Gold"), Some("Gold 40%"), None, Some("[Paper]")]);
    assert_eq!(gradient.stops[2].color, Color::cmyk(0.5, 0.0, 0.0, 0.0));
}

#[test]
fn round_trips_overridden_parent_items() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let lid = d.default_layer();
    let (ppi, ppage) = d.parent_page_for(0).unwrap();
    let px = d.parents[ppi].pages[ppage].x;
    let pid = designcraft_doc::ItemId(d.alloc());
    let frame = designcraft_doc::Item::new(pid, lid, Shape::Rectangle, shapes::rectangle(Rect::new(px + 40.0, 40.0, px + 200.0, 120.0)));
    d.insert_item(SpreadRef::Parent(ppi), frame.clone(), None).unwrap();
    // What layout.overrideParentItems leaves behind: a linked local copy, and the parent item listed on the page.
    let mut copy = frame;
    copy.id = designcraft_doc::ItemId(d.alloc());
    copy.xf = designcraft_geom::Affine::translate((d.spreads[0].pages[0].x - px, 0.0)) * copy.xf;
    copy.overrides = Some(pid);
    d.insert_item(SpreadRef::Doc(0), copy, None).unwrap();
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].overridden.push(pid);

    let back = import_idml(&export_idml(&d)).unwrap();
    let parent_ids: Vec<_> = back.parents[ppi].items.iter().map(|i| i.id).collect();
    assert_eq!(parent_ids.len(), 1);
    let page = &back.spreads[0].pages[0];
    assert_eq!(page.overridden, parent_ids);
    let local: Vec<_> = back.spreads[0].items.iter().collect();
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].overrides, Some(parent_ids[0]));
    // Rendering skips overridden parent items, so page 1 shows only the local copy.
    let shown_parent = back.parents[ppi].items.iter().filter(|i| !page.overridden.contains(&i.id)).count();
    assert_eq!(shown_parent + local.len(), 1);
}

/// #2896: InDesign reads a page's `OverrideList` two ids at a time, the parent item and then the
/// item that overrides it; a list of parent items alone crashed InDesign when it opened the file.
/// Each overridden parent item is paired with its local copy on that page, and one whose
/// override was deleted with n in the copy slot, as InDesign writes it.
#[test]
fn override_lists_pair_each_parent_item_with_its_override() {
    // Page 1 on a spread of its own, pages 2 and 3 facing.
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let lid = d.default_layer();
    let (ppi, ppage) = d.parent_page_for(0).unwrap();
    let px = d.parents[ppi].pages[ppage].x;
    let parent = |d: &mut Document, y: f64| {
        let id = designcraft_doc::ItemId(d.alloc());
        let mut item = designcraft_doc::Item::new(id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(px + 40.0, y, px + 200.0, y + 60.0)));
        item.name = format!("parent-{y}");
        d.insert_item(SpreadRef::Parent(ppi), item.clone(), None).unwrap();
        item
    };
    let (kept, deleted) = (parent(&mut d, 40.0), parent(&mut d, 200.0));
    // Each page overrides the first parent item with a copy of its own; page 1 also overrides the
    // second and deleted its copy.
    // The facing spread lists page 3's copy before page 2's, so a page that took the first copy
    // on the spread instead of its own would get the other page's.
    let mut copies = vec![String::new(); 3];
    for (si, pi) in [(0, 0), (1, 1), (1, 0)] {
        let mut copy = kept.clone();
        copy.id = designcraft_doc::ItemId(d.alloc());
        copy.xf = designcraft_geom::Affine::translate((d.spreads[si].pages[pi].x - px, 0.0)) * copy.xf;
        copy.overrides = Some(kept.id);
        copy.name = format!("copy-{}", si + pi + 1);
        copies[si + pi] = format!("u{:x}", copy.id.0);
        d.insert_item(SpreadRef::Doc(si), copy, None).unwrap();
        std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].overridden.push(kept.id);
    }
    std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].overridden.push(deleted.id);

    let bytes = export_idml(&d);
    let (masters, spreads) = (zip_text(&bytes, "MasterSpreads/"), zip_text(&bytes, "Spreads/"));
    let lists: Vec<Vec<String>> = spreads
        .split("<Page ")
        .skip(1)
        .filter_map(|page| page.split("OverrideList=\"").nth(1)?.split('"').next().map(|l| l.split_whitespace().map(str::to_owned).collect()))
        .collect();
    assert_eq!(lists.iter().map(Vec::len).collect::<Vec<_>>(), [4, 2, 2], "pairs: {lists:?}");
    // The element whose Self is `id` (its start tag).
    let element = |xml: &str, id: &str| xml.split('<').find(|e| e.contains(&format!("Self=\"{id}\""))).map(str::to_owned);
    for list in &lists {
        for pair in list.chunks(2) {
            assert!(element(&masters, &pair[0]).is_some(), "{} is a parent item: {list:?}", pair[0]);
        }
    }
    // Each page pairs the first parent item with its own copy, which names it as the item it
    // overrides.
    for ((list, copy), page) in lists.iter().zip(&copies).zip(1..) {
        assert_eq!(&list[1], copy, "page {page}: {lists:?}");
        let e = element(&spreads, copy).unwrap_or_else(|| panic!("page {page}: {copy} is an item on the spread"));
        assert!(e.contains(&format!("OverriddenPageItem=\"{}\"", list[0])), "page {page}: {e}");
    }
    // A deleted override uses InDesign's sentinel, not an unresolved copy id.
    assert_eq!(lists[0][3], "n");

    // Read back, each page lists its parent items, as before.
    let back = import_idml(&bytes).unwrap();
    let ids: Vec<_> = back.parents[ppi].items.iter().map(|i| i.id).collect();
    assert_eq!(back.spreads[0].pages[0].overridden, ids);
    assert_eq!(back.spreads[1].pages[0].overridden, ids[..1]);
    assert_eq!(back.spreads[1].pages[1].overridden, ids[..1]);
    assert_eq!(override_pairs::exported_pairs(&export_idml(&back)), override_pairs::exported_pairs(&bytes), "parent/copy pairs survive reallocation");
}

/// #2896: a copy inside a group is paired on the page under its own centre, not the group's, and a
/// copy nested deeper than 64 groups is still paired with its parent item.
#[test]
fn override_lists_pair_nested_copies_on_their_own_pages() {
    use designcraft_doc::{Content, Item, ItemId};
    use designcraft_geom::Affine;
    use std::sync::Arc;
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let lid = d.default_layer();
    let (ppi, _) = d.parent_page_for(0).unwrap();
    let parent = |d: &mut Document, y: f64| {
        let item = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, y, 200.0, y + 60.0)));
        d.insert_item(SpreadRef::Parent(ppi), item.clone(), None).unwrap();
        item
    };
    let (kept, deep) = (parent(&mut d, 40.0), parent(&mut d, 200.0));
    let copy = |d: &mut Document, of: &Item, r: Rect| {
        let mut c = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(r));
        c.overrides = Some(of.id);
        c
    };
    let group = |d: &mut Document, items: Vec<Item>, xf: Affine| {
        let mut g = Item::new(ItemId(d.alloc()), lid, Shape::Group, Default::default());
        g.content = Content::Group { items: items.into_iter().map(Arc::new).collect() };
        g.xf = xf;
        g
    };
    let (left, right) = (d.spreads[1].pages[0].clone(), d.spreads[1].pages[1].clone());
    assert!(left.x + left.width <= right.x + 1e-9, "page 2 is left of page 3");
    // One group holds page 3's small copy first and page 2's wide one, so its centre is on page 2.
    // The group is moved 300 pt right and its items drawn 300 pt left of where they show, so a page
    // read from an item's own coordinates, not through its group, would be wrong.
    let shift = 300.0;
    let to_left = Affine::translate((left.x + shift, 0.0));
    let on_right = copy(&mut d, &kept, Rect::new(right.x - left.x - shift + 10.0, 40.0, right.x - left.x - shift + 40.0, 80.0));
    let on_left = copy(&mut d, &kept, Rect::new(10.0 - shift, 40.0, left.width - 10.0 - shift, 80.0));
    let (right_id, left_id) = (format!("u{:x}", on_right.id.0), format!("u{:x}", on_left.id.0));
    let g = group(&mut d, vec![on_right, on_left], to_left);
    assert!(g.bounds().center().x < left.x + left.width, "the group's centre is on page 2");
    d.insert_item(SpreadRef::Doc(1), g, None).unwrap();
    // Page 3 also overrides the second parent item with a copy 70 groups deep.
    let mut nested = copy(&mut d, &deep, Rect::new(right.x + 10.0, 200.0, right.x + 100.0, 260.0));
    let deep_id = format!("u{:x}", nested.id.0);
    for _ in 0..70 {
        nested = group(&mut d, vec![nested], Affine::IDENTITY);
    }
    d.insert_item(SpreadRef::Doc(1), nested, None).unwrap();
    let sp = Arc::make_mut(&mut d.spreads[1]);
    sp.pages[0].overridden.push(kept.id);
    sp.pages[1].overridden.extend([kept.id, deep.id]);

    let spreads = zip_text(&export_idml(&d), "Spreads/");
    // Each page's OverrideList, from its start tag.
    let lists: Vec<Vec<String>> = spreads
        .split("<Page ")
        .skip(1)
        .map(|page| {
            let tag = page.split('>').next().unwrap_or_default();
            tag.split("OverrideList=\"").nth(1).and_then(|l| l.split('"').next()).unwrap_or_default().split_whitespace().map(str::to_owned).collect()
        })
        .collect();
    let (k, dp) = (format!("u{:x}", kept.id.0), format!("u{:x}", deep.id.0));
    assert_eq!(lists, [vec![], vec![k.clone(), left_id], vec![k, right_id, dp, deep_id]]);
}

/// A page overriding 20,000 parent items, each with its copy: every parent item pairs with its own
/// copy, in order, and the export takes about a second (#2940 review asked about the cost of the
/// search for each entry at this size).
#[test]
fn many_overrides_pair_with_their_own_copies() {
    use designcraft_doc::{Item, ItemId};
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let lid = d.default_layer();
    let (ppi, _) = d.parent_page_for(0).unwrap();
    let n = 20_000;
    let mut copies = Vec::with_capacity(n);
    for i in 0..n {
        let y = (i % 500) as f64;
        let parent = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, y, 60.0, y + 1.0)));
        let mut copy = parent.clone();
        copy.id = ItemId(d.alloc());
        copy.overrides = Some(parent.id);
        copies.push((format!("u{:x}", parent.id.0), format!("u{:x}", copy.id.0)));
        std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].overridden.push(parent.id);
        std::sync::Arc::make_mut(&mut d.parents[ppi]).items.push(std::sync::Arc::new(parent));
        std::sync::Arc::make_mut(&mut d.spreads[0]).items.push(std::sync::Arc::new(copy));
    }
    let spreads = zip_text(&export_idml(&d), "Spreads/");
    let list = spreads.split("OverrideList=\"").nth(1).and_then(|l| l.split('"').next()).unwrap_or_default();
    let ids: Vec<&str> = list.split_whitespace().collect();
    assert_eq!(ids.len(), 2 * n);
    assert!(ids.chunks(2).zip(&copies).all(|(pair, (p, c))| pair[0] == p && pair[1] == c), "each parent item pairs with its own copy");
}

#[test]
fn uri_and_base64_helpers() {
    assert_eq!(import::uri_to_path("file:/a%20b/c.png"), "/a b/c.png");
    assert_eq!(import::uri_to_path("file:///C:/x/y.jpg"), "C:/x/y.jpg");
    assert_eq!(import::uri_to_path("file://localhost/a/b.png"), "/a/b.png");
    assert_eq!(import::uri_to_path("file://C:/x/y.jpg"), "C:/x/y.jpg");
    // Another computer stays one: a network path, not a folder named after it.
    assert_eq!(import::uri_to_path("file://192.0.2.1/s/x%20y.png"), "//192.0.2.1/s/x y.png");
    assert_eq!(export::path_to_uri("/a b/c.png"), "file:/a%20b/c.png");
    let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
    assert_eq!(base64_decode(&base64_encode(&data)), data);
}

#[test]
fn round_trips_tables() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(Swatch::color("Brand", Color::rgb(1.0, 0.0, 0.0)));
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Intro\nOutro", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(d.alloc(), 3, 3, 1, 0, 300.0);
    t.cell_mut(0, 0).unwrap().text.insert(0, "Head");
    t.cell_mut(0, 0).unwrap().fill = "Brand".into();
    t.cell_mut(1, 2).unwrap().text.insert(0, "Body\nTwo");
    t.cell_mut(2, 1).unwrap().vj = designcraft_doc::VerticalJustification::Center;
    t.rows[2].mode = designcraft_doc::RowHeightMode::Exactly;
    t.rows[2].height = 30.0;
    t.rows[1].keep_with_next = true;
    t.rows[2].start = designcraft_doc::StartParagraph::NextColumn;
    t.columns[0].width = 50.0;
    t.merge(designcraft_doc::CellRange::new(2, 1, 3, 2)).unwrap();
    t.options.alt_rows = Some(designcraft_doc::AltFills { first: 1, first_color: "Brand".into(), first_tint: 0.2, ..Default::default() });
    d.story_mut(sid).unwrap().insert_table(5, t.clone());
    d.check().unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    let s = back.stories.values().next().unwrap();
    assert_eq!(s.text, format!("Intro\n{}\nOutro", st::TABLE_ANCHOR));
    let bt = s.tables.values().next().unwrap();
    assert_eq!((bt.nrows(), bt.ncols(), bt.header_rows()), (4, 3, 1));
    assert_eq!(bt.cell(0, 0).unwrap().text.text, "Head");
    assert_eq!(bt.cell(0, 0).unwrap().fill, "Brand");
    assert_eq!(bt.cell(1, 2).unwrap().text.text, "Body\nTwo");
    assert_eq!(bt.cell(2, 1).unwrap().vj, designcraft_doc::VerticalJustification::Center);
    assert_eq!((bt.cell(2, 1).unwrap().row_span, bt.cell(2, 1).unwrap().col_span), (2, 2));
    assert_eq!(bt.rows[2].mode, designcraft_doc::RowHeightMode::Exactly);
    assert!((bt.rows[2].height - 30.0).abs() < 1e-6);
    assert!(bt.rows[1].keep_with_next && !bt.rows[2].keep_with_next);
    assert_eq!((bt.rows[1].start, bt.rows[2].start), (designcraft_doc::StartParagraph::Anywhere, designcraft_doc::StartParagraph::NextColumn));
    assert!((bt.columns[0].width - 50.0).abs() < 1e-6);
    assert_eq!(bt.options.alt_rows.as_ref().map(|a| a.first_color.as_str()), Some("Brand"));
}

/// Cell Options: overprints, clipping, graphic insets, diagonal lines and a row's maximum
/// survive export and import, and cells and rows that set none come back with the defaults.
#[test]
fn cell_options_round_trip() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(Swatch::color("Brand", Color::rgb(1.0, 0.0, 0.0)));
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(d.alloc(), 2, 2, 0, 0, 200.0);
    {
        let c = t.cell_mut(0, 0).unwrap();
        c.text.insert(0, "Set");
        c.fill = "Brand".into();
        c.fill_overprint = true;
        c.clip_text = true;
        c.clip_graphic = false;
        c.graphic_insets = Some([1.0, 2.0, 3.0, 4.0]);
        c.strokes[0] = designcraft_doc::CellStroke {
            weight: 2.0,
            kind: designcraft_doc::StrokeType::ThickThin,
            gap_color: "Brand".into(),
            overprint: true,
            gap_overprint: true,
            ..Default::default()
        };
        c.strokes[2].overprint = true;
        c.diagonal = designcraft_doc::CellDiagonal {
            lines: designcraft_doc::DiagonalLines::Crossed,
            stroke: designcraft_doc::CellStroke {
                weight: 1.5,
                color: "Brand".into(),
                tint: 0.5,
                kind: designcraft_doc::StrokeType::Dotted,
                overprint: true,
                ..Default::default()
            },
            in_front: false,
        };
    }
    t.cell_mut(1, 0).unwrap().diagonal.lines = designcraft_doc::DiagonalLines::TopRight;
    t.rows[0].max_height = 120.0;
    d.story_mut(sid).unwrap().insert_table(0, t);
    let back = import_idml(&export_idml(&d)).unwrap();
    let get = |doc: &Document| doc.stories.values().flat_map(|s| s.tables.values()).next().unwrap().clone();
    let (sent, got) = (get(&d), get(&back));
    let options = |c: &designcraft_doc::Cell| {
        let overprints = c.strokes.clone().map(|s| (s.overprint, s.gap_overprint));
        (c.fill_overprint, c.clip_text, c.clip_graphic, c.graphic_insets, overprints, c.diagonal.clone())
    };
    for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        assert_eq!(options(got.cell(r, c).unwrap()), options(sent.cell(r, c).unwrap()), "cell {r},{c}");
    }
    assert_eq!(got.rows.iter().map(|r| r.max_height).collect::<Vec<_>>(), sent.rows.iter().map(|r| r.max_height).collect::<Vec<_>>());
}

/// A cell's gradient angle survives export and import; a cell without one gets none.
#[test]
fn a_cell_gradient_angle_round_trips() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(Swatch {
        name: "Ramp".into(),
        value: SwatchValue::Gradient { gradient: designcraft_color::Gradient::default() },
        locked: false,
        named: true,
        hidden: false,
    });
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(d.alloc(), 1, 2, 0, 0, 200.0);
    for c in &mut t.cells {
        c.fill = "Ramp".into();
    }
    t.cell_mut(0, 0).unwrap().gradient_angle = Some(90.0);
    d.story_mut(sid).unwrap().insert_table(0, t);
    let back = import_idml(&export_idml(&d)).unwrap();
    let angles = |doc: &Document| {
        let t = doc.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        [t.cell(0, 0).unwrap().gradient_angle, t.cell(0, 1).unwrap().gradient_angle]
    };
    assert_eq!(angles(&back), angles(&d));
}

/// Hostile values for the Cell Options attributes come in as the defaults or inside their ranges.
#[test]
fn cell_option_attributes_clamp_or_default() {
    let row = |name: usize, max: &str| format!(r#"<Row Name="{name}" MinimumHeight="12" MaximumHeight="{max}"/>"#);
    let maxima = ["inf", "-5", "1e300", "abc"];
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange>
<Table HeaderRowCount="0" FooterRowCount="0">
  {}
  <Column Name="0" SingleColumnWidth="60"/>
  <Cell Name="0:0" ParagraphSpacingLimit="NaN" GraphicTopInset="-1" GraphicLeftInset="1e300" TextBottomInset="5">
    <ParagraphStyleRange><CharacterStyleRange><Content>A</Content></CharacterStyleRange></ParagraphStyleRange>
  </Cell>
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#,
        maxima.iter().enumerate().map(|(i, m)| row(i, m)).collect::<String>()
    );
    let d = import_idml(&fixture_with_story(&story)).unwrap();
    d.check().unwrap();
    let t = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    for (row, given) in t.rows.iter().zip(maxima) {
        assert!((0.0..=10_000.0).contains(&row.max_height), "MaximumHeight={given} gave {}", row.max_height);
    }
    assert_eq!(t.rows[0].max_height, designcraft_doc::DEFAULT_MAX_ROW_HEIGHT, "inf");
    assert_eq!(t.rows[3].max_height, designcraft_doc::DEFAULT_MAX_ROW_HEIGHT, "abc");
    let cell = t.cell(0, 0).unwrap();
    assert_eq!(cell.paragraph_spacing_limit, designcraft_doc::Cell::default().paragraph_spacing_limit, "NaN");
    let insets = cell.graphic_insets.expect("graphic insets given");
    assert!(insets.iter().all(|v| (0.0..=8640.0).contains(v)), "{insets:?}");
    assert_eq!(insets[2], cell.insets[2], "a side the file leaves out follows the text inset");
}

#[test]
fn imports_and_round_trips_explicit_cell_border_overrides() {
    // Hand-written IDML: the outer cell edge may explicitly suppress or replace the
    // table border. An absent/zero priority keeps the table border's precedence.
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange>
<Table HeaderRowCount="0" FooterRowCount="0" TopBorderStrokeWeight="2">
  <Row Name="0" MinimumHeight="24"/>
  <Column Name="0" SingleColumnWidth="60"/><Column Name="1" SingleColumnWidth="60"/>
  <Cell Name="0:0" TopEdgeStrokeColor="Swatch/None" TopEdgeStrokePriority="1"
        LeftEdgeStrokeColor="Color/Brand" LeftEdgeStrokeWeight="3" LeftEdgeStrokePriority="2"
        BottomEdgeStrokeWeight="0" BottomEdgeStrokePriority="0" RightEdgeStrokeColor="Swatch/None">
    <ParagraphStyleRange><CharacterStyleRange><Content>A</Content></CharacterStyleRange></ParagraphStyleRange>
  </Cell>
  <Cell Name="1:0"><ParagraphStyleRange><CharacterStyleRange><Content>B</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
    let d = import_idml(&fixture_with_story(story)).unwrap();
    d.check().unwrap();
    let table = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    let cell = table.cell(0, 0).unwrap();
    assert_eq!(cell.border_overrides, [true, true, false, false]);
    assert!(!cell.strokes[0].is_visible(), "explicit None is retained");
    assert_eq!(cell.strokes[1].color, "Brand");
    assert_eq!(cell.strokes[1].weight, 3.0);
    assert_eq!(table.options.border.weight, 2.0);
    assert_eq!(table.cell(0, 1).unwrap().border_overrides, [false; 4]);

    let back = import_idml(&export_idml(&d)).unwrap();
    let roundtrip = back.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!(roundtrip.cell(0, 0).unwrap().border_overrides, cell.border_overrides);
    assert_eq!(roundtrip.cell(0, 0).unwrap().strokes, cell.strokes);
    assert_eq!(roundtrip.cell(0, 1).unwrap().border_overrides, [false; 4]);
}

#[test]
fn explicitly_hidden_cell_edges_hide_the_default_table_border() {
    // No table border or table style is given, and every cell edge is explicitly hidden (issue #1623):
    // the first cell by weight 0, the second by the None swatch.
    let cell = |name: &str, attr: &str, value: &str| {
        format!(
            r#"<Cell Name="{name}" LeftEdge{attr}="{value}" RightEdge{attr}="{value}" TopEdge{attr}="{value}" BottomEdge{attr}="{value}">
    <ParagraphStyleRange><CharacterStyleRange><Content>X</Content></CharacterStyleRange></ParagraphStyleRange></Cell>"#
        )
    };
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange>
<Table HeaderRowCount="0" FooterRowCount="0">
  <Row Name="0" MinimumHeight="24"/>
  <Column Name="0" SingleColumnWidth="60"/><Column Name="1" SingleColumnWidth="60"/>
  {}{}
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#,
        cell("0:0", "StrokeWeight", "0"),
        cell("1:0", "StrokeColor", "Swatch/None")
    );
    let d = import_idml(&fixture_with_story(&story)).unwrap();
    d.check().unwrap();
    let table = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    for c in 0..2 {
        assert_eq!(table.cell(0, c).unwrap().border_overrides, [true; 4], "cell {c} suppresses the table border");
    }
}

#[test]
fn round_trips_footnotes_and_options() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Body text here.", ParaFormat::default()).unwrap();
    {
        let s = d.story_mut(sid).unwrap();
        s.insert_note(4, "First note.", ParaFormat::default());
        s.insert_note(9, "Second\nnote.", ParaFormat::default());
    }
    d.footnote_options.style = designcraft_doc::NumberStyle::LowerRoman;
    d.footnote_options.restart = designcraft_doc::notes::NoteRestart::Page;
    d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Both;
    d.footnote_options.prefix = "[".into();
    d.footnote_options.rule.width = 100.0;
    d.footnote_options.space_before = 4.0;
    d.check().unwrap();
    let bytes = export_idml(&d);
    let back = import_idml(&bytes).unwrap();
    back.check().unwrap();
    let s = back.stories.values().next().unwrap();
    assert_eq!(s.text, d.story(sid).unwrap().text);
    assert_eq!(s.notes.len(), 2);
    assert_eq!(s.notes[0].text.text, "First note.");
    assert_eq!(s.notes[1].text.text, "Second\nnote.");
    assert_eq!(back.footnote_options, d.footnote_options);
}

/// IDML has no endnote structure written yet, so each endnote reference keeps its number as
/// superscript text: the place of the endnote isn't lost (#2753).
#[test]
fn exports_endnote_reference_numbers() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "One here, two there.", ParaFormat::default()).unwrap();
    {
        let s = d.story_mut(sid).unwrap();
        s.insert_endnote(8, "First endnote.", ParaFormat::default()).unwrap();
        let at = s.text.find(" there").unwrap() + " there".len();
        s.insert_endnote(at, "Second endnote.", ParaFormat::default()).unwrap();
    }
    d.endnote_options.start_at = 4;
    d.endnote_options.prefix = "[".into();
    d.endnote_options.suffix = "]".into();
    d.check().unwrap();
    let bytes = export_idml(&d);
    let xml = zip_text(&bytes, "Stories/");
    assert!(xml.contains("<Content>[4]</Content>"), "first reference number: {xml}");
    assert!(xml.contains("<Content>[5]</Content>"), "second reference number: {xml}");
    let back = import_idml(&bytes).unwrap();
    back.check().unwrap();
    let s = back.stories.values().find(|s| s.text.contains("One here")).unwrap();
    assert_eq!(s.text, "One here[4], two there[5].");
    let at = s.text.find("[4]").unwrap();
    assert_eq!(s.char_format_at(at + 1).over.position, Some(designcraft_doc::Position::Superscript));
    assert_eq!(s.char_format_at(0).over.position, None);
}

/// The structure InDesign writes: the footnote in its own superscript range, its text starting
/// with the number marker and the separator.
#[test]
fn imports_indesign_style_footnote() {
    let story = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
<Story Self="s1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Body text with a</Content></CharacterStyleRange>
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" Position="Superscript"><Footnote>
<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>&#x9;A source note.</Content></CharacterStyleRange></ParagraphStyleRange>
</Footnote></CharacterStyleRange>
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content> note here.</Content></CharacterStyleRange>
</ParagraphStyleRange></Story></idPkg:Story>"#;
    let d = import_idml(&fixture_with_story(story)).unwrap();
    d.check().unwrap();
    let s = d.stories.values().find(|s| !s.notes.is_empty()).expect("story with a footnote");
    assert_eq!(s.text, format!("Body text with a{} note here.", designcraft_doc::FOOTNOTE_REF));
    assert_eq!(s.notes[0].text.text, "A source note.");
    // One run: the reference takes its position from the options, not an override.
    assert_eq!(s.chars.len(), 1);
}

#[test]
fn round_trips_cross_references() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Results: found\nSee .", ParaFormat::default()).unwrap();
    let target = d.paragraph_anchor(sid, 0).unwrap();
    let at = d.story(sid).unwrap().text.find(" .").unwrap() + 1;
    d.story_mut(sid).unwrap().insert_xref(at, designcraft_doc::CrossRef { target, format: "Paragraph Text".into(), ..Default::default() });
    d.xref_formats.push(designcraft_doc::XrefFormat {
        name: "Mine".into(),
        definition: "(<partialPara delim=\":\" includeDelim=\"true\" />, p. <pageNum />)".into(),
    });
    d.check().unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    let s = back.stories.values().next().unwrap();
    assert_eq!(s.text, d.story(sid).unwrap().text);
    assert_eq!(s.xrefs.len(), 1);
    assert_eq!(s.xrefs[0].format, "Paragraph Text");
    assert_eq!(s.xrefs[0].text, None, "generated text reads back as generated");
    let (tsid, tpos) = back.find_anchor(s.xrefs[0].target).expect("target resolves");
    assert_eq!((tsid, tpos), (s.id, 0));
    let mine = back.xref_format("Mine").unwrap();
    assert_eq!(mine.definition, d.xref_format("Mine").unwrap().definition);
    assert_eq!(back.xref_formats.len(), d.xref_formats.len());
}

/// A cross-reference source sits either inside a character range (holding the text directly) or at
/// paragraph level around a range. Both give the generated text the paragraph's and the range's
/// attributes, so both set the same text at the same width.
#[test]
fn cross_reference_source_nesting_keeps_formatting() {
    let story = |body: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
<Story Self="s1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle" PointSize="11">{body}</ParagraphStyleRange></Story></idPkg:Story>"#
        )
    };
    const CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" Tracking="200">"#;
    let inside = story(&format!(
        r#"{CSR}<Content>See section </Content><CrossReferenceSource Self="x1" AppliedFormat="n"><Content>11.</Content></CrossReferenceSource><Content>, then a few more words to wrap.</Content></CharacterStyleRange>"#
    ));
    let around = story(&format!(
        r#"{CSR}<Content>See section </Content></CharacterStyleRange><CrossReferenceSource Self="x1" AppliedFormat="n">{CSR}<Content>11.</Content></CharacterStyleRange></CrossReferenceSource>{CSR}<Content>, then a few more words to wrap.</Content></CharacterStyleRange>"#
    ));
    let compose = |xml: &str| {
        let d = import_idml(&fixture_with_story(xml)).unwrap();
        d.check().unwrap();
        let s = d.stories.values().find(|s| !s.xrefs.is_empty()).expect("story with a cross-reference").clone();
        let cs = designcraft_compose::compose_story(&d, s.id, &Default::default());
        let glyphs: Vec<_> = cs.frames.iter().flat_map(|f| &f.lines).flat_map(|l| l.glyphs.iter().map(move |g| (g.byte, g.x, l.baseline))).collect();
        (s, glyphs)
    };
    let (a, ga) = compose(&inside);
    let (b, gb) = compose(&around);
    assert!(ga.len() > a.text.chars().count() / 2, "the story composes");
    assert_eq!(a.text, b.text);
    assert_eq!(a.chars, b.chars);
    assert_eq!(a.chars.len(), 1, "the generated text shares its neighbours' format");
    assert_eq!(a.chars[0].format.over.tracking, Some(200.0));
    assert_eq!(a.chars[0].format.over.size, Some(11.0));
    assert_eq!(ga, gb);
}

/// Three review findings about hyperlinks whose text is not in a story of the document.
///
/// A table cell's and a footnote's story are built under the `StoryId(0)` placeholder, so a link
/// recorded against one names a story nothing can look up, with offsets into text that is not
/// there. Those links are dropped, and the report says where they were rather than claiming
/// their source was not a run of text. And the index's topic cross-references go in at the start
/// of the first story with text *after* the ranges were recorded, so a range in that story has
/// to move along with them or the link covers the wrong words.
#[test]
fn links_whose_text_is_not_in_a_document_story_are_dropped_and_the_rest_still_fit() {
    const LINKS: &str = r#"
  <HyperlinkPageDestination Self="hpd1" Name="Plate" DestinationPage="p2" ViewSetting="FitPage"/>
  <HyperlinkURLDestination Self="hud1" Name="Site" DestinationURL="https://example.com/" Hidden="false"/>
  <Hyperlink Self="h1" Name="To the plate" Source="hts1" Visible="true" DestinationUniqueKey="1">
    <Properties><Destination type="object">hpd1</Destination></Properties>
  </Hyperlink>
  <Hyperlink Self="h2" Name="From a cell" Source="hts_cell" Visible="true" DestinationUniqueKey="2">
    <Properties><Destination type="object">hud1</Destination></Properties>
  </Hyperlink>
  <Hyperlink Self="h3" Name="Into a cell" Source="hts1b" Visible="true" DestinationUniqueKey="3">
    <Properties><Destination type="object">htd_cell</Destination></Properties>
  </Hyperlink>
  <Index Self="ix">
    <Topic Self="b" Name="Beta"/>
    <Topic Self="a" Name="Alpha"><CrossReference Self="see" ReferencedTopic="b" CrossReferenceType="See"/></Topic>
  </Index>
"#;
    // The story holds the two links whose text is its own, and a table whose cell holds a
    // hyperlink source and a hyperlink text destination.
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>See </Content>
      </CharacterStyleRange>
      <HyperlinkTextSource Self="hts1" Name="To the plate" Hidden="false">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
          <Content>the plate</Content>
        </CharacterStyleRange>
      </HyperlinkTextSource>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content> overleaf and </Content>
      </CharacterStyleRange>
      <HyperlinkTextSource Self="hts1b" Name="Into a cell" Hidden="false">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
          <Content>in the table</Content>
        </CharacterStyleRange>
      </HyperlinkTextSource>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>.</Content>
        <Table Self="tb1" HeaderRowCount="0" FooterRowCount="0">
          <Row Name="0" MinimumHeight="24"/>
          <Column Name="0" SingleColumnWidth="60"/>
          <Cell Name="0:0" AppliedCellStyle="CellStyle/$ID/[None]">
            <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
              <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
                <Content>Cell </Content>
              </CharacterStyleRange>
              <HyperlinkTextSource Self="hts_cell" Name="From a cell" Hidden="false">
                <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
                  <Content>link</Content>
                </CharacterStyleRange>
              </HyperlinkTextSource>
              <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
                <HyperlinkTextDestination Self="htd_cell" Name="Cell caption"/>
                <Content> here</Content>
              </CharacterStyleRange>
            </ParagraphStyleRange>
          </Cell>
        </Table>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
    let map = DESIGNMAP.replace("</Document>", &format!("{LINKS}</Document>"));
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ]);
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    let d = r.document;
    d.check().unwrap();

    use designcraft_doc::HyperlinkSource as S;
    // Only the link whose text is in a story of the document survives.
    assert_eq!(d.hyperlinks.len(), 1, "{:?}", d.hyperlinks);
    let S::Text { story, start, end } = d.hyperlinks[0].source else { panic!("{:?}", d.hyperlinks[0].source) };
    let text = &d.story(story).expect("the link names a story the document has").text;

    // And its range still covers its own words after the index markers went in at the start.
    assert_eq!(text.get(start..end), Some("the plate"), "the link covers the text it came from, in {text:?}");

    // The two that cannot be represented say where they were, rather than that their source was
    // not a run of text -- it was, just not in a story of the document.
    let cell: Vec<&String> = r.warnings.iter().filter(|w| w.contains("table cell or a footnote")).collect();
    assert_eq!(cell.len(), 2, "both are reported: {:?}", r.warnings);
    assert!(cell.iter().any(|w| w.contains("From a cell") && w.contains("its source is text")), "{cell:?}");
    assert!(cell.iter().any(|w| w.contains("Into a cell") && w.contains("it leads to text")), "{cell:?}");
    assert!(!r.warnings.iter().any(|w| w.contains("is not a page item or a run of text")), "{:?}", r.warnings);
}
/// IDML carries a hyperlink as a source element, a destination element and a `Hyperlink` that
/// joins them. Only `CrossReferenceSource` was mapped, so an image frame linked to a photo and a
/// run of text linked to a page were dropped on import, although both are native here
/// (`hyperlink.create`) and both export to PDF (#1446).
#[test]
fn page_item_and_text_hyperlinks_survive_import() {
    // `img` is the Rectangle of the spread fixture; `p2` its second page.
    const LINKS: &str = r#"
  <HyperlinkURLDestination Self="hud1" Name="Photo" DestinationURL="https://example.com/photo.jpg" Hidden="false"/>
  <HyperlinkURLDestination Self="hud2" Name="Mail" DestinationURL="mailto:studio@example.com" Hidden="false"/>
  <HyperlinkPageDestination Self="hpd1" Name="Plate" DestinationPage="p2" ViewSetting="FitPage"/>
  <HyperlinkPageItemSource Self="hpis1" Name="img" SourcePageItem="img" Hidden="false"/>
  <HyperlinkPageItemSource Self="hpis2" Name="o" SourcePageItem="o" Hidden="false"/>
  <Hyperlink Self="h1" Name="Photo link" Source="hpis1" Visible="true" DestinationUniqueKey="1">
    <Properties><Destination type="object">hud1</Destination></Properties>
  </Hyperlink>
  <Hyperlink Self="h2" Name="Write to us" Source="hpis2" Visible="true" DestinationUniqueKey="2">
    <Properties><Destination type="object">hud2</Destination></Properties>
  </Hyperlink>
  <Hyperlink Self="h3" Name="To the plate" Source="hts1" Visible="true" DestinationUniqueKey="3">
    <Properties><Destination type="object">hpd1</Destination></Properties>
  </Hyperlink>
  <Hyperlink Self="h4" Name="Nothing" Source="hpis9" Visible="true" DestinationUniqueKey="4">
    <Properties><Destination type="object">hud1</Destination></Properties>
  </Hyperlink>
  <HyperlinkExternalPageDestination Self="hepd1" Name="Another file" DestinationPath="elsewhere.indd" DestinationPageIndex="2"/>
  <HyperlinkPageItemSource Self="hpis4" Name="g" SourcePageItem="g" Hidden="false"/>
  <Hyperlink Self="h6" Name="Out of the file" Source="hpis4" Visible="true" DestinationUniqueKey="6">
    <Properties><Destination type="object">hepd1</Destination></Properties>
  </Hyperlink>
  <HyperlinkPageItemSource Self="hpis3" Name="t1" SourcePageItem="t1" Hidden="false"/>
  <Hyperlink Self="h5" Name="To the caption" Source="hpis3" Visible="true" DestinationUniqueKey="5">
    <Properties><Destination type="object">htd1</Destination></Properties>
  </Hyperlink>
"#;
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>See </Content>
      </CharacterStyleRange>
      <HyperlinkTextSource Self="hts1" Name="To the plate" Hidden="false">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
          <Content>the plate</Content>
        </CharacterStyleRange>
      </HyperlinkTextSource>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content> overleaf, </Content>
        <HyperlinkTextDestination Self="htd1" Name="Plate caption"/>
        <Content>here.</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
    let map = DESIGNMAP.replace("</Document>", &format!("{LINKS}</Document>"));
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ]);
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    let d = r.document;
    d.check().unwrap();

    use designcraft_doc::{HyperlinkDest as D, HyperlinkSource as S};
    assert_eq!(d.hyperlinks.len(), 4, "three page items and one text run: {:?}", d.hyperlinks);

    // The image frame links to a URL. Its source is the item the IDML named, not any item.
    let photo = d.hyperlinks.iter().find(|h| h.name == "Photo link").expect("the page-item link");
    let S::Item { id } = photo.source else { panic!("a page item source: {:?}", photo.source) };
    assert_eq!(d.item(id).map(|i| i.id), Some(id), "the source item is in the document");
    assert_eq!(photo.dest, D::Url("https://example.com/photo.jpg".into()));

    // A `mailto:` URL destination is an email link, as `hyperlink.create` makes one.
    let mail = d.hyperlinks.iter().find(|h| h.name == "Write to us").expect("the mail link");
    assert_eq!(mail.dest, D::Email("studio@example.com".into()));

    // The text source covers the text it wrapped, and the page destination is that page's index.
    let plate = d.hyperlinks.iter().find(|h| h.name == "To the plate").expect("the text link");
    let S::Text { story: sid, start, end } = plate.source else { panic!("a text source: {:?}", plate.source) };
    let text = &d.story(sid).unwrap().text;
    assert_eq!(&text[start..end], "the plate", "the source is the text the element wrapped");
    assert_eq!(plate.dest, D::Page(1), "`p2` is the second page");

    // A text destination is a text anchor, which a link can point at since #1555: the page it
    // leads to is wherever that text has landed, so the link follows its target as text reflows.
    let caption = d.hyperlinks.iter().find(|h| h.name == "To the caption").expect("the anchor link");
    let D::Anchor(aid) = caption.dest else { panic!("an anchor destination: {:?}", caption.dest) };
    let (asid, apos) = d.find_anchor(aid).expect("the anchor resolves");
    assert_eq!(&d.story(asid).unwrap().text[..apos], "See the plate overleaf, ", "the anchor is where the element stood");

    // A `Hyperlink` whose source is not in the file is dropped, not guessed at, and the import
    // report says so rather than letting it go missing silently.
    assert!(!d.hyperlinks.iter().any(|h| h.name == "Nothing"), "a link with no source is not imported");
    assert!(
        r.warnings.iter().any(|w| w.contains("hyperlink Nothing") && w.contains("hpis9") && w.contains("dropped")),
        "the report names the link it dropped: {:?}",
        r.warnings
    );

    // A destination kind this importer does not read is reported as that, not as missing: a link
    // into another document is something InDesign writes and we have nowhere to put yet.
    assert!(!d.hyperlinks.iter().any(|h| h.name == "Out of the file"), "an external-page link is not imported");
    assert!(
        r.warnings.iter().any(|w| w.contains("hyperlink Out of the file") && w.contains("HyperlinkExternalPageDestination")),
        "the report says which kind it could not read: {:?}",
        r.warnings
    );
}

/// The other direction of #1446: a document's own hyperlinks are written to IDML and read back.
/// Export wrote none of them, so a link made here (or imported from an InDesign file) was lost
/// the moment the document went out as IDML.
#[test]
fn round_trips_page_item_and_text_hyperlinks() {
    use designcraft_doc::{Hyperlink, HyperlinkDest as D, HyperlinkSource as S};

    let mut d = Document::new(&NewDocument { pages: 2, ..NewDocument::default() });
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "See the plate overleaf.", ParaFormat::default()).unwrap();
    let photo = designcraft_doc::ItemId(d.alloc());
    let frame = designcraft_doc::Item::new(photo, lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, 420.0, 200.0, 500.0)));
    d.insert_item(SpreadRef::Doc(0), frame, None).unwrap();
    let caption = d.paragraph_anchor(sid, 0).unwrap();

    // One of each kind a link can have: a frame to a URL, a frame to an email address, a frame to
    // a text anchor, and a run of text to a page.
    let at = d.story(sid).unwrap().text.find("the plate").unwrap();
    for (name, source, dest) in [
        ("Photo", S::Item { id: photo }, D::Url("https://example.com/photo.jpg".into())),
        ("Studio", S::Item { id: photo }, D::Email("studio@example.com".into())),
        ("Caption", S::Item { id: photo }, D::Anchor(caption)),
        ("Plate", S::Text { story: sid, start: at, end: at + "the plate".len() }, D::Page(1)),
    ] {
        let id = d.alloc();
        d.hyperlinks.push(Hyperlink { id, name: name.into(), source, dest, visible: false });
    }
    d.check().unwrap();

    let idml = export_idml(&d);
    let back = import_idml(&idml).unwrap();
    back.check().unwrap();

    let named = |n: &str| back.hyperlinks.iter().find(|h| h.name == n).unwrap_or_else(|| panic!("{n} came back: {:?}", back.hyperlinks));
    assert_eq!(back.hyperlinks.len(), 4, "every link came back: {:?}", back.hyperlinks);
    assert_eq!(named("Photo").dest, D::Url("https://example.com/photo.jpg".into()));
    assert_eq!(named("Studio").dest, D::Email("studio@example.com".into()), "an email link is not written as a bare URL");
    assert_eq!(named("Plate").dest, D::Page(1), "the page destination is the same page");

    // The frame links point at the frame, which has a new id on the way through.
    let S::Item { id } = named("Photo").source else { panic!("a page item source: {:?}", named("Photo").source) };
    assert!(back.item(id).is_some(), "the source frame is in the document");
    assert_eq!(back.item(id).map(|i| i.shape), Some(Shape::Rectangle), "and it is the frame the link was on");

    // The text link covers the same words, and the anchor link resolves to the same paragraph.
    let S::Text { story, start, end } = named("Plate").source else { panic!("a text source: {:?}", named("Plate").source) };
    assert_eq!(&back.story(story).unwrap().text[start..end], "the plate");
    let D::Anchor(a) = named("Caption").dest else { panic!("an anchor destination: {:?}", named("Caption").dest) };
    assert_eq!(back.find_anchor(a).map(|(_, pos)| pos), Some(0), "the anchor is the paragraph it was on");

    // One destination element per URL, however many links lead to it.
    let text = zip_text(&idml, "designmap.xml");
    assert_eq!(text.matches("<HyperlinkURLDestination").count(), 2, "one for the photo and one for the mailto: {text}");
    assert_eq!(text.matches("mailto:studio@example.com").count(), 1);

    // Every `Self` names one element. Three links sit on `photo`, so there are three source
    // elements and they cannot share a `Self`; the page destination is written once however
    // many links lead to it, as the URL destinations are (noted in review).
    let selfs: Vec<&str> = text.match_indices("Self=\"").map(|(i, _)| &text[i + 6..][..text[i + 6..].find('"').unwrap_or(0)]).collect();
    let mut seen = std::collections::HashSet::new();
    let repeated: Vec<&&str> = selfs.iter().filter(|s| !seen.insert(**s)).collect();
    assert!(repeated.is_empty(), "no Self is written twice, but these are: {repeated:?}");
    assert_eq!(text.matches("<HyperlinkPageItemSource").count(), 3, "one per link on the frame: {text}");
    assert_eq!(text.matches("<HyperlinkPageDestination").count(), 1, "one for the page, not one per link to it: {text}");

    // `Visible="true"` has InDesign draw a box round the link, and none of these links asked for one.
    let tags: Vec<&str> = text.split("<Hyperlink ").skip(1).filter_map(|t| t.split('>').next()).collect();
    assert!(!tags.is_empty() && tags.iter().all(|t| t.contains(r#"Visible="false""#)), "{tags:?}");
}

/// `Visible="true"` has InDesign draw a box round a link. A file's own choice is kept, and a
/// link that never asked for the box does not get one.
#[test]
fn hyperlink_visibility_survives_the_round_trip() {
    use designcraft_doc::{Hyperlink, HyperlinkDest as D, HyperlinkSource as S};
    let mut d = Document::new(&NewDocument::default());
    let photo = designcraft_doc::ItemId(d.alloc());
    let frame = designcraft_doc::Item::new(photo, d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(40.0, 40.0, 200.0, 120.0)));
    d.insert_item(SpreadRef::Doc(0), frame, None).unwrap();
    for (name, visible) in [("Boxed", true), ("Plain", false)] {
        let id = d.alloc();
        d.hyperlinks.push(Hyperlink { id, name: name.into(), source: S::Item { id: photo }, dest: D::Url("https://example.com".into()), visible });
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    let mut got: Vec<(&str, bool)> = back.hyperlinks.iter().map(|h| (h.name.as_str(), h.visible)).collect();
    got.sort_unstable();
    assert_eq!(got, [("Boxed", true), ("Plain", false)]);
}

/// A link to an anchor whose text has been deleted names no element, so writing it put a
/// `Hyperlink` in the file whose `Destination` points at nothing: import only warns, and
/// InDesign may refuse the file. The anchor is resolved first, as the page destination's page is
/// (noted in review of #1446).
#[test]
fn a_link_to_an_anchor_the_document_no_longer_has_is_not_written() {
    use designcraft_doc::{Hyperlink, HyperlinkDest as D, HyperlinkSource as S};

    let mut d = Document::new(&NewDocument { pages: 2, ..NewDocument::default() });
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "See the plate overleaf.", ParaFormat::default()).unwrap();
    let photo = designcraft_doc::ItemId(d.alloc());
    let frame = designcraft_doc::Item::new(photo, lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, 420.0, 200.0, 500.0)));
    d.insert_item(SpreadRef::Doc(0), frame, None).unwrap();

    // An anchor id the document has never had, alongside a link that is fine.
    for (name, dest) in [("Dangling", D::Anchor(999_999)), ("Fine", D::Page(1))] {
        let id = d.alloc();
        d.hyperlinks.push(Hyperlink { id, name: name.into(), source: S::Item { id: photo }, dest, visible: false });
    }
    assert!(d.find_anchor(999_999).is_none(), "the document really has no such anchor");
    d.check().unwrap();

    let idml = export_idml(&d);
    let text = zip_text(&idml, "designmap.xml");
    assert!(!text.contains("Dangling"), "the dangling link is not written: {text}");
    assert_eq!(text.matches("<Hyperlink ").count(), 1, "only the link that leads somewhere: {text}");

    let back = import_idml(&idml).unwrap();
    back.check().unwrap();
    assert_eq!(back.hyperlinks.len(), 1, "{:?}", back.hyperlinks);
    assert_eq!(back.hyperlinks[0].name, "Fine");
    let _ = sid;
}

/// A `HyperlinkTextSource` nests inside a `ParagraphStyleRange`, so a link whose text crosses a
/// paragraph cannot be one element: it is written as one source per paragraph, and each piece
/// comes back as a link of its own. Pinned so the behaviour is a decision and not a surprise, and
/// so it is clear what has to change if IDML ever lets one source span paragraphs (#1446).
#[test]
fn a_hyperlink_across_a_paragraph_is_written_as_one_source_per_paragraph() {
    use designcraft_doc::{Hyperlink, HyperlinkDest as D, HyperlinkSource as S};

    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "first line\nsecond line", ParaFormat::default()).unwrap();
    let text = d.story(sid).unwrap().text.clone();
    let (start, end) = (text.find("line").unwrap(), text.find("second").unwrap() + "second".len());
    let id = d.alloc();
    d.hyperlinks.push(Hyperlink {
        id,
        name: "Across".into(),
        source: S::Text { story: sid, start, end },
        dest: D::Url("https://example.com/".into()),
        visible: false,
    });
    d.check().unwrap();

    let idml = export_idml(&d);
    assert_eq!(zip_text(&idml, "Stories/").matches("<HyperlinkTextSource").count(), 2, "one source in each paragraph");

    let back = import_idml(&idml).unwrap();
    back.check().unwrap();
    let across: Vec<_> = back.hyperlinks.iter().filter(|h| h.name == "Across").collect();
    assert_eq!(across.len(), 2, "each piece is a link of its own: {:?}", back.hyperlinks);
    let piece = |h: &Hyperlink| {
        let S::Text { story, start, end } = h.source else { panic!("a text source: {:?}", h.source) };
        back.story(story).unwrap().text[start..end].to_string()
    };
    let mut pieces: Vec<String> = across.iter().map(|h| piece(h)).collect();
    pieces.sort();
    // The first piece keeps the paragraph break, because the link's range covered it: the break
    // is the last character of its paragraph, so the source that wraps that paragraph's text
    // wraps the break with it. Between them the pieces cover exactly what the link covered.
    assert_eq!(pieces, vec!["line\n".to_string(), "second".to_string()], "between them they cover the text the link was on");
    assert_eq!(pieces.concat(), d.story(sid).unwrap().text[start..end], "and nothing of it is lost or added");
    assert!(across.iter().all(|h| h.dest == D::Url("https://example.com/".into())), "both pieces lead where the link led");
}

/// A link from a frame anchored in text is kept, but PDF export finds a link's frame among the
/// spreads' items, where an anchored frame is not: the import report says the PDF will not have it,
/// rather than the link going missing from the PDF without a word.
#[test]
fn a_link_from_an_anchored_frame_is_kept_and_reported() {
    const LINKS: &str = r#"
  <HyperlinkURLDestination Self="hud1" Name="Photo" DestinationURL="https://example.com/photo.jpg" Hidden="false"/>
  <HyperlinkPageItemSource Self="hpis1" Name="thumb" SourcePageItem="inl" Hidden="false"/>
  <HyperlinkPageItemSource Self="hpis2" Name="img" SourcePageItem="img" Hidden="false"/>
  <Hyperlink Self="h1" Name="Thumbnail link" Source="hpis1" Visible="true" DestinationUniqueKey="1">
    <Properties><Destination type="object">hud1</Destination></Properties>
  </Hyperlink>
  <Hyperlink Self="h2" Name="Frame link" Source="hpis2" Visible="true" DestinationUniqueKey="2">
    <Properties><Destination type="object">hud1</Destination></Properties>
  </Hyperlink>
"#;
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>See </Content>
        <Rectangle Self="inl" ItemTransform="1 0 0 1 0 0">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <AnchoredObjectSetting AnchoredPosition="InlinePosition"/>
        </Rectangle>
        <Content> here.</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
    let map = DESIGNMAP.replace("</Document>", &format!("{LINKS}</Document>"));
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ]);
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    let d = r.document;
    d.check().unwrap();
    assert!(d.hyperlinks.iter().any(|h| h.name == "Thumbnail link"), "the link is kept: {:?}", d.hyperlinks);
    let anchored: Vec<&String> = r.warnings.iter().filter(|w| w.contains("anchored in text")).collect();
    assert_eq!(anchored.len(), 1, "one report, for the anchored frame's link: {:?}", r.warnings);
    assert!(anchored[0].contains("hyperlink Thumbnail link"), "{anchored:?}");
}

#[test]
fn round_trips_index_references() {
    use designcraft_doc::index::IndexRange;
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d
        .add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Kerning adjusts pairs.\nMore.", ParaFormat::default())
        .unwrap();
    {
        let s = d.story_mut(sid).unwrap();
        s.insert_index_ref(
            0,
            designcraft_doc::IndexRef { topics: vec!["Type".into(), "Kerning".into()], sort: vec![], range: IndexRange::CurrentPage },
        );
        s.insert_index_ref(5, designcraft_doc::IndexRef { topics: vec!["Pairs".into()], sort: vec![], range: IndexRange::NextParagraphs(2) });
        s.insert_index_ref(9, designcraft_doc::IndexRef { topics: vec!["Spacing".into()], sort: vec![], range: IndexRange::See("Type".into()) });
    }
    d.check().unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    let s = back.stories.values().next().unwrap();
    let mut got: Vec<(Vec<String>, IndexRange)> = s.index_refs.iter().map(|r| (r.topics.clone(), r.range.clone())).collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        got,
        [
            (vec!["Pairs".to_string()], IndexRange::NextParagraphs(2)),
            (vec!["Spacing".to_string()], IndexRange::See("Type".into())),
            (vec!["Type".to_string(), "Kerning".to_string()], IndexRange::CurrentPage),
        ]
    );
    // The text survives; page references keep their places (See references, which InDesign keeps
    // on topics rather than in text, come back at the story start).
    assert_eq!(s.text.replace(designcraft_doc::INDEX_MARK, ""), "Kerning adjusts pairs.\nMore.");
    assert!(s.text.starts_with(&format!("{0}{0}Ke{0}rning", designcraft_doc::INDEX_MARK)), "{:?}", s.text);
}

/// A literal private-use character in a story's text is not one of our marks: read as one, it takes
/// the entry of the real mark that follows it.
#[test]
fn literal_marker_characters_are_left_out_of_story_text() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Alpha beta.", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().insert_index_ref(6, designcraft_doc::IndexRef { topics: vec!["Beta".into()], ..Default::default() });
    let clean = export_idml(&d);
    let name = zip::ZipArchive::new(std::io::Cursor::new(&clean))
        .unwrap()
        .file_names()
        .filter_map(|n| n.ok())
        .find(|n| n.starts_with("Stories/"))
        .unwrap()
        .to_string();
    let literal = rewrite_part(&clean, &name, |t| t.replace("Alpha ", "Al\u{E00D}ph\u{E00E}a "));
    let want = import_idml_report(&clean, &|_| None).unwrap();
    let got = import_idml_report(&literal, &|_| None).unwrap();
    got.document.check().unwrap();
    let story = |d: &Document| d.stories.values().next().unwrap().clone();
    let (want_story, got_story) = (story(&want.document), story(&got.document));
    assert_eq!(got_story.text, want_story.text);
    assert_eq!(got_story.index_refs, want_story.index_refs);
    assert!(got_story.objects.is_empty());
    assert!(got.warnings.len() > want.warnings.len(), "{:?}", got.warnings);
}

#[test]
fn round_trips_anchored_objects() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, anchored::AnchorAlign};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Inline here.\nAbove.", ParaFormat::default()).unwrap();
    let mut a =
        designcraft_doc::Item::new(designcraft_doc::ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 16.0)));
    a.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    let b = designcraft_doc::Item::new(designcraft_doc::ItemId(d.alloc()), lid, Shape::Oval, shapes::ellipse(Rect::new(0.0, 0.0, 60.0, 30.0)));
    {
        let s = d.story_mut(sid).unwrap();
        s.insert_object(7, AnchoredObject::new(a, AnchorPosition::Inline { y_offset: 2.0 }));
        let at = s.text.find("Above").unwrap();
        s.insert_object(at, AnchoredObject::new(b, AnchorPosition::AboveLine { align: AnchorAlign::Center, space_before: 3.0, space_after: 4.0 }));
    }
    d.check().unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    let s = back.stories.values().find(|s| !s.objects.is_empty()).unwrap();
    assert_eq!(s.text, d.story(sid).unwrap().text);
    assert_eq!(s.objects.len(), 2);
    let (w, h) = s.objects[0].size();
    assert!((w - 20.0).abs() < 1e-6 && (h - 16.0).abs() < 1e-6);
    assert_eq!(s.objects[0].position, AnchorPosition::Inline { y_offset: 2.0 });
    assert_eq!(s.objects[0].item.fill.swatch, designcraft_color::swatch::BLACK);
    assert_eq!(s.objects[1].item.shape, Shape::Oval);
    assert_eq!(s.objects[1].position, AnchorPosition::AboveLine { align: AnchorAlign::Center, space_before: 3.0, space_after: 4.0 });
}

/// Anchored settings an item leaves unset come from its object style chain, attribute by attribute.
#[test]
fn anchored_objects_take_unset_settings_from_object_styles() {
    use designcraft_doc::{AnchorPosition, anchored::AnchorRelative as R};
    let styles = STYLES.replace(
        r#"<ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]"/>"#,
        r#"<ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]">
          <AnchoredObjectSetting AnchoredPosition="InlinePosition" SpineRelative="false" LockPosition="false" PinPosition="true"
            AnchorPoint="BottomRightAnchor" HorizontalAlignment="LeftAlign" HorizontalReferencePoint="TextFrame"
            VerticalAlignment="BottomAlign" VerticalReferencePoint="LineBaseline" AnchorXoffset="0" AnchorYoffset="0" AnchorSpaceAbove="0"/>
        </ObjectStyle>
        <ObjectStyle Self="ObjectStyle/Side" Name="Side"><AnchoredObjectSetting HorizontalReferencePoint="PageMargins" PinPosition="false"/></ObjectStyle>
        <ObjectStyle Self="ObjectStyle/Note" Name="Note"><Properties><BasedOn type="object">ObjectStyle/Side</BasedOn></Properties></ObjectStyle>"#,
    );
    let rect = |style: &str, setting: &str| {
        format!(
            r#"<Rectangle Self="r{style}" AppliedObjectStyle="ObjectStyle/{style}" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <AnchoredObjectSetting AnchoredPosition="Anchored" {setting}/>
            </Rectangle>"#
        )
    };
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
          <ParagraphStyleRange><CharacterStyleRange><Content>a</Content>{}{}{}</CharacterStyleRange></ParagraphStyleRange>
        </Story></idPkg:Story>"#,
        rect("$ID/[None]", r#"AnchorXoffset="5" AnchorYoffset="-3""#),
        rect("$ID/[None]", r#"AnchorPoint="TopLeftAnchor" VerticalReferencePoint="PageEdge""#),
        rect("Note", r#"AnchorXoffset="2""#),
    );
    let d = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    let s = d.stories.values().find(|s| !s.objects.is_empty()).unwrap();
    let custom = |x_relative, y_relative, x_offset, y_offset, object_point, keep_within_column| AnchorPosition::Custom {
        x_relative,
        y_relative,
        x_offset,
        y_offset,
        object_point,
        ref_point: 6,
        keep_within_column,
        spine_relative: false,
    };
    let positions: Vec<_> = s.objects.iter().map(|o| o.position.clone()).collect();
    assert_eq!(
        positions,
        [
            custom(R::TextFrame, R::Anchor, -5.0, -3.0, 8, true),
            custom(R::TextFrame, R::PageEdge, 0.0, 0.0, 0, true),
            custom(R::PageMargin, R::Anchor, -2.0, 0.0, 8, false),
        ]
    );
}

/// Relative to Spine comes from the object style chain like the other anchored settings, an
/// item's own setting wins, and export writes it back.
#[test]
fn anchored_spine_relative_comes_from_object_styles_and_round_trips() {
    use designcraft_doc::AnchorPosition;
    let styles = STYLES.replace(
        r#"<ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]"/>"#,
        r#"<ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]"/>
        <ObjectStyle Self="ObjectStyle/Side" Name="Side"><AnchoredObjectSetting SpineRelative="true"/></ObjectStyle>
        <ObjectStyle Self="ObjectStyle/Note" Name="Note"><Properties><BasedOn type="object">ObjectStyle/Side</BasedOn></Properties></ObjectStyle>"#,
    );
    let rect = |style: &str, setting: &str| {
        format!(
            r#"<Rectangle Self="r{style}" AppliedObjectStyle="ObjectStyle/{style}" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <AnchoredObjectSetting AnchoredPosition="Anchored" {setting}/>
            </Rectangle>"#
        )
    };
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
          <ParagraphStyleRange><CharacterStyleRange><Content>a</Content>{}{}{}</CharacterStyleRange></ParagraphStyleRange>
        </Story></idPkg:Story>"#,
        rect("Note", ""),
        rect("Note", r#"SpineRelative="false""#),
        rect("$ID/[None]", ""),
    );
    let spine = |d: &Document| -> Vec<bool> {
        let s = d.stories.values().find(|s| !s.objects.is_empty()).unwrap();
        s.objects.iter().map(|o| matches!(o.position, AnchorPosition::Custom { spine_relative: true, .. })).collect()
    };
    let d = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    assert_eq!(spine(&d), [true, false, false]);
    assert_eq!(spine(&import_idml(&export_idml(&d)).unwrap()), [true, false, false]);
}

/// IDML measures a left-aligned anchored object's X offset leftwards; the document model and
/// composition measure every X offset rightwards.
#[test]
fn left_aligned_anchored_x_offsets_flip_at_the_idml_boundary() {
    use designcraft_doc::AnchorPosition;
    let rect = |id: &str, align: &str, x: &str| {
        format!(
            r#"<Rectangle Self="{id}" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <AnchoredObjectSetting AnchoredPosition="Anchored" AnchorPoint="TopLeftAnchor" HorizontalReferencePoint="TextFrame"
                HorizontalAlignment="{align}" VerticalAlignment="TopAlign" VerticalReferencePoint="PageEdge" AnchorXoffset="{x}" AnchorYoffset="0"/>
            </Rectangle>"#
        )
    };
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
          <ParagraphStyleRange><CharacterStyleRange><Content>a</Content>{}{}{}</CharacterStyleRange></ParagraphStyleRange>
        </Story></idPkg:Story>"#,
        rect("left", "LeftAlign", "-108"),
        rect("zero", "LeftAlign", "0"),
        rect("center", "CenterAlign", "116"),
    );
    let d = import_idml(&fixture_with_story(&story)).unwrap();
    let x_offsets = |d: &Document| -> Vec<f64> {
        let s = d.stories.values().find(|s| !s.objects.is_empty()).unwrap();
        s.objects.iter().map(|o| if let AnchorPosition::Custom { x_offset, .. } = o.position { x_offset } else { f64::NAN }).collect()
    };
    assert_eq!(x_offsets(&d), [108.0, 0.0, 116.0]);
    // The left-aligned object lands 108 pt right of the reference point.
    let sid = d.stories.iter().find(|(_, s)| !s.objects.is_empty()).map(|(id, _)| *id).unwrap();
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    let placed: Vec<_> = cs.frames.iter().flat_map(|f| &f.objects).collect();
    let x = |i: usize| placed.iter().find(|o| o.index == i).unwrap().origin.x;
    assert!((x(0) - x(1) - 108.0).abs() < 1e-6, "{} {}", x(0), x(1));
    // Export writes the original IDML values back.
    let bytes = export_idml(&d);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut stories = String::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        if f.name().unwrap().starts_with("Stories/") {
            std::io::Read::read_to_string(&mut f, &mut stories).unwrap();
        }
    }
    for v in [r#"AnchorXoffset="-108""#, r#"AnchorXoffset="0""#, r#"AnchorXoffset="116""#] {
        assert!(stories.contains(v), "{v} missing");
    }
    assert_eq!(x_offsets(&import_idml(&export_idml(&d)).unwrap()), [108.0, 0.0, 116.0]);
}

#[test]
fn round_trips_frames_with_pasted_in_items() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let inner = designcraft_doc::Item::new(designcraft_doc::ItemId(d.alloc()), lid, Shape::Oval, shapes::ellipse(Rect::new(0.0, 0.0, 300.0, 300.0)));
    let mut frame = designcraft_doc::Item::new(
        designcraft_doc::ItemId(d.alloc()),
        lid,
        Shape::Rectangle,
        shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)),
    );
    frame.content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(inner)] };
    d.insert_item(SpreadRef::Doc(0), frame, None).unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    let f = &back.spreads[0].items[0];
    assert_eq!(f.shape, Shape::Rectangle);
    assert!(f.has_nested_items(), "{:?}", f.content);
    assert_eq!(f.children()[0].shape, Shape::Oval);
    let b = f.bounds();
    assert!((b.x0 - 100.0).abs() < 0.01 && (b.x1 - 200.0).abs() < 0.01, "{b:?}");
}

#[test]
fn vertical_story_orientation_round_trips() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (a, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 200.0, 400.0), lid, "縦書き", ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(300.0, 72.0, 428.0, 400.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(450.0, 72.0, 550.0, 400.0), lid, "横", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().vertical = true;
    // Orientation and column direction are separate settings of the story.
    d.story_mut(sid).unwrap().direction = designcraft_doc::TextDirection::RightToLeft;
    let back = import_idml(&export_idml(&d)).unwrap();
    use designcraft_doc::TextDirection::{LeftToRight, RightToLeft};
    let directions: Vec<_> = back.stories.values().map(|s| (s.frames.len(), s.vertical, s.direction)).collect();
    assert!(directions.contains(&(2, true, RightToLeft)) && directions.contains(&(1, false, LeftToRight)), "{directions:?}");
    let frames: Vec<bool> = back.spreads[0].items.iter().map(|i| back.frame_vertical(i)).collect();
    assert_eq!(frames, [true, true, false]);
}

#[test]
fn cjk_character_attributes_import_from_independent_xml_and_round_trip() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" BunriKinshi="true" Rensuuji="false" TreatIdeographicSpaceAsSpace="true">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" LeadingAki="0.25" TrailingAki="-1" Tsume="20" Jidori="4" LeadingModel="LeadingModelCenter" CharacterAlignment="AlignEmCenter" KentenKind="KentenWhiteCircle"><Content>甲乙</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    let st = doc.stories.values().find(|s| s.text.contains("甲乙")).unwrap();
    let a = &st.runs().next().unwrap().1.over;
    assert_eq!(a.leading_aki, Some(Some(0.25)));
    assert_eq!(a.trailing_aki, Some(None));
    assert_eq!(a.jidori, Some(4));
    assert_eq!(a.tsume, Some(0.2));
    assert_eq!(a.kenten_character.as_deref(), Some("○"));
    assert_eq!(a.leading_model, Some(designcraft_doc::cjk::LeadingModel::Center));
    assert_eq!(st.paras[0].para.bunri_kinshi, Some(true));
    assert_eq!(st.paras[0].para.rensuuji, Some(false));
    let back = import_idml(&export_idml(&doc)).unwrap();
    let st2 = back.stories.values().find(|s| s.text.contains("甲乙")).unwrap();
    let b = &st2.runs().next().unwrap().1.over;
    assert_eq!(a.leading_aki, b.leading_aki);
    assert_eq!(a.trailing_aki, b.trailing_aki);
    assert_eq!(a.kenten_character, b.kenten_character);
    assert_eq!(a.leading_model, b.leading_model);
}

#[test]
fn kenten_off_with_a_custom_mark_stays_off_after_a_round_trip() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" KentenKind="None" KentenCustomCharacter="★"><Content>甲乙</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    let back = import_idml(&export_idml(&doc)).unwrap();
    for d in [&doc, &back] {
        let st = d.stories.values().find(|s| s.text.contains("甲乙")).unwrap();
        let a = &st.runs().next().unwrap().1.over;
        assert_eq!((a.kenten, a.kenten_character.as_deref()), (Some(false), Some("★")));
    }
}

#[test]
fn composers_import_by_kind_and_round_trip() {
    use designcraft_doc::Composer as C;
    let para = |composer: &str, text: &str| {
        format!(
            r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" Composer="{composer}"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{text}</Content><Br /></CharacterStyleRange></ParagraphStyleRange>"#
        )
    };
    let cases = [
        ("HL Composer", C::Paragraph),
        ("HL Single Optyca", C::SingleLine),
        ("HL Composer Optyca", C::Paragraph),
        ("HL Composer J", C::Japanese),
        ("$ID/HL Single J", C::JapaneseSingleLine),
    ];
    let body: String = cases.iter().enumerate().map(|(i, (name, _))| para(name, &format!("p{i}"))).collect();
    let story =
        format!(r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">{body}</Story></idPkg:Story>"#);
    let doc = import_idml(&fixture_with_story(&story)).unwrap();
    let back = import_idml(&export_idml(&doc)).unwrap();
    for d in [&doc, &back] {
        let st = d.stories.values().find(|s| s.text.contains("p0")).unwrap();
        let got: Vec<_> = st.paras.iter().take(cases.len()).map(|p| p.para.composer).collect();
        assert_eq!(got, cases.iter().map(|(_, c)| Some(*c)).collect::<Vec<_>>());
    }
}

/// InDesign's Paragraph and Single-line Composers ("HL Composer", "HL Single") aren't World-Ready;
/// the World-Ready ones end in "Optyca". Both come in and go back out.
#[test]
fn world_ready_composers_import_and_round_trip() {
    let doc_with = |composer: &str| {
        let story = format!(
            r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" Composer="{composer}">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>text</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#
        );
        import_idml(&fixture_with_story(&story)).unwrap()
    };
    let attrs = |doc: &Document| {
        let st = doc.stories.values().find(|s| s.text.contains("text")).unwrap();
        (st.paras[0].para.composer, st.paras[0].para.world_ready)
    };
    use designcraft_doc::Composer;
    for (name, want) in [
        ("HL Composer", (Composer::Paragraph, false)),
        ("HL Single", (Composer::SingleLine, false)),
        ("HL Composer Optyca", (Composer::Paragraph, true)),
        ("HL Single Optyca", (Composer::SingleLine, true)),
    ] {
        let doc = doc_with(name);
        assert_eq!(attrs(&doc), (Some(want.0), Some(want.1)), "{name}");
        let back = import_idml(&export_idml(&doc)).unwrap();
        assert_eq!(attrs(&back), (Some(want.0), Some(want.1)), "{name} round trip");
    }
}

/// A Japanese composer with World-Ready off writes "HL Composer J", which reads back World-Ready:
/// the Japanese composers are always World-Ready (`ParaProps::is_world_ready`), so the paragraph
/// sets the same before and after the round trip.
#[test]
fn a_japanese_composer_round_trips_as_world_ready() {
    use designcraft_doc::{Composer, ParaAttrs};
    for composer in [Composer::Japanese, Composer::JapaneseSingleLine] {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let format =
            ParaFormat { para: ParaAttrs { composer: Some(composer), world_ready: Some(false), ..Default::default() }, ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 100.0), lid, "text", format).unwrap();
        let props = |doc: &Document| {
            let st = doc.stories.values().find(|s| s.text.contains("text")).unwrap();
            doc.styles.resolve_para(&st.paras[0]).0
        };
        let before = props(&d);
        let back = import_idml(&export_idml(&d)).unwrap();
        let after = props(&back);
        assert_eq!((after.composer, after.is_world_ready()), (before.composer, before.is_world_ready()), "{composer:?}");
        assert!(after.is_world_ready());
    }
}

/// A paragraph that only turns World-Ready off keeps its style's composer: the one Composer name
/// it writes takes the composer from the style.
#[test]
fn world_ready_alone_keeps_the_styles_composer() {
    use designcraft_doc::{Composer, ParaAttrs, ParagraphStyle};
    let mut d = Document::new(&NewDocument::default());
    let para = ParaAttrs { composer: Some(Composer::SingleLine), ..Default::default() };
    let style = ParagraphStyle { name: "Single".into(), based_on: None, next_style: None, para, chars: Default::default(), shortcut: String::new() };
    d.styles_mut().paragraph.push(style);
    let lid = d.default_layer();
    let format = ParaFormat { style: "Single".into(), para: ParaAttrs { world_ready: Some(false), ..Default::default() }, ..Default::default() };
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 100.0), lid, "text", format).unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    let st = back.stories.values().find(|s| s.text.contains("text")).unwrap();
    let style = back.styles.resolve_para_style(&st.paras[0].style).0;
    let para = &st.paras[0].para;
    assert_eq!((para.composer.unwrap_or(style.composer), para.world_ready.unwrap_or(style.world_ready)), (Composer::SingleLine, false));
}

#[test]
fn text_stroke_alignment_imports_as_stroke_behind_fill_and_round_trips() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" StrokeColor="Color/Black" StrokeWeight="2" StrokeAlignment="OutsideAlignment"><Content>Behind</Content></CharacterStyleRange>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" StrokeColor="Color/Black" StrokeAlignment="CenterAlignment"><Content>Over</Content></CharacterStyleRange>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Plain</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let flags = |d: &Document| -> Vec<(String, Option<bool>)> {
        let st = d.stories.values().find(|s| s.text.contains("Behind")).unwrap();
        st.runs().map(|(r, f)| (st.text[r].to_string(), f.over.stroke_behind_fill)).filter(|(t, _)| !t.trim().is_empty()).collect()
    };
    let want = vec![("Behind".to_string(), Some(true)), ("Over".to_string(), Some(false)), ("Plain".to_string(), None)];
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    assert_eq!(flags(&doc), want);
    let back = import_idml(&export_idml(&doc)).unwrap();
    assert_eq!(flags(&back), want);
}

#[test]
fn warichu_imports_from_idml_and_round_trips() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" Warichu="true" WarichuLines="3" WarichuSize="40" WarichuLineSpacing="1" WarichuAlignment="Left" WarichuCharsBeforeBreak="2" WarichuCharsAfterBreak="2"><Content>注釈</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    let st = doc.stories.values().find(|s| s.text.contains("注釈")).unwrap();
    let a = &st.runs().next().unwrap().1.over;
    assert_eq!(a.warichu, Some(true));
    assert_eq!(a.warichu_lines, Some(3));
    assert_eq!(a.warichu_size, Some(40.0));
    assert_eq!(a.warichu_line_spacing, Some(1.0));
    assert_eq!(a.warichu_alignment, Some(designcraft_doc::cjk::WarichuAlignment::Left));
    assert_eq!(a.warichu_chars_before_break, Some(2));
    assert_eq!(a.warichu_chars_after_break, Some(2));
    let back = import_idml(&export_idml(&doc)).unwrap();
    let b = &back.stories.values().find(|s| s.text.contains("注釈")).unwrap().runs().next().unwrap().1.over;
    assert_eq!(a.warichu, b.warichu);
    assert_eq!(a.warichu_lines, b.warichu_lines);
    assert_eq!(a.warichu_size, b.warichu_size);
    assert_eq!(a.warichu_alignment, b.warichu_alignment);
    assert_eq!(a.warichu_chars_before_break, b.warichu_chars_before_break);
    assert_eq!(a.warichu_chars_after_break, b.warichu_chars_after_break);
}

#[test]
fn automatic_kerning_does_not_import_inactive_numeric_values() {
    for (attributes, expected) in [
        (r#"KerningMethod="$ID/Optical" KerningValue="1e+11""#, Some(designcraft_doc::Kerning::Optical)),
        (r#"KerningMethod="$ID/Metrics" KerningValue="0""#, Some(designcraft_doc::Kerning::Metrics)),
        (r#"KerningValue="-40""#, Some(designcraft_doc::Kerning::Manual(-40.0))),
        (r#"KerningValue="1e+11""#, None),
    ] {
        let story = format!(
            r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
        <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" {attributes}><Content>甲乙</Content></CharacterStyleRange>
        </ParagraphStyleRange></Story></idPkg:Story>"#
        );
        let d = import_idml(&fixture_with_story(&story)).unwrap();
        let s = d.stories.values().find(|s| s.text.contains("甲乙")).unwrap();
        assert_eq!(s.runs().next().unwrap().1.over.kerning, expected, "{attributes}");
    }
}

#[test]
fn cjk_composite_fonts_and_custom_kinsoku_are_document_resources() {
    let map = DESIGNMAP.replace("</Document>", r#"
      <KinsokuTable Self="KinsokuTable/Test" Name="Test" CantBeginLineChars="乙" CantEndLineChars="甲" CantBeSeparatedChars="—" HangingPunctuationChars="。"/>
      <CompositeFont Self="CompositeFont/Mixed" Name="Mixed"><CompositeFontEntry Self="cf1" Name="Base" FontStyle="Regular"><Properties><AppliedFont type="string">Source Serif 4</AppliedFont></Properties></CompositeFontEntry>
      <CompositeFontEntry Self="cf2" Name="Digits" CustomCharacters="0123456789" FontStyle="Regular" RelativeSize="80" BaselineShift="10"><Properties><AppliedFont type="string">$ID/Source Sans 3</AppliedFont></Properties></CompositeFontEntry></CompositeFont>
    </Document>"#);
    let story = STORY.replace("<ParagraphStyleRange ", "<ParagraphStyleRange KinsokuSet=\"KinsokuTable/Test\" ");
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let f = &d.styles.composite_fonts[0];
    assert_eq!(f.entry('1').unwrap().family, "Source Sans 3");
    assert_eq!(f.entry('甲').unwrap().family, "Source Serif 4");
    assert_eq!(f.entry('1').unwrap().relative_size, 0.8);
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.composite_fonts, d.styles.composite_fonts);
    assert!(
        back.stories.values().flat_map(|s| &s.paras).any(|p| p.para.kinsoku.as_ref().and_then(Option::as_ref).is_some_and(|k| k.no_start == "乙"))
    );
}

#[test]
fn cjk_unsupported_mojikumi_is_preserved_instead_of_silently_dropped() {
    let map = DESIGNMAP.replace("</Document>", r#"<MojikumiTable Self="MojikumiTable/Spacing" Name="Spacing" BasedOnMojikumiSet="SimpChineseDefault"><Properties><OverrideMojikumiAkiList>
    <OverrideMojikumiAkiType TargetMojikumiClass="1" SideMojikumiClass="23" SideIsAfterTarget="false" Minimum="-0.1" Desired="0.25" Maximum="0.5" CompressionPriority="3" AkiDoesNotFloat="true"/>
    </OverrideMojikumiAkiList></Properties></MojikumiTable></Document>"#);
    let story =
        STORY.replace("<ParagraphStyleRange ", "<ParagraphStyleRange Mojikumi=\"MojikumiTable/Spacing\" KinsokuType=\"KinsokuPushOutFirst\" ");
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let t = &d.styles.mojikumi_tables[0];
    assert_eq!(t.overrides[0].minimum, -0.1);
    assert!(t.overrides[0].does_not_float);
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.mojikumi_tables, d.styles.mojikumi_tables);
    assert!(back.stories.values().flat_map(|s| &s.paras).any(|p| p.para.mojikumi.as_deref() == Some("MojikumiTable/Spacing")));
}

#[test]
fn cjk_mojikumi_overrides_and_priority_round_trip() {
    let map = DESIGNMAP.replace("</Document>", r#"<MojikumiTable Self="uMojikumi1" Name="Spacing" BasedOnMojikumiSet="SimpChineseDefault"><Properties><OverrideMojikumiAkiList>
    <OverrideMojikumiAkiType TargetMojikumiClass="1" SideMojikumiClass="23" SideIsAfterTarget="false" Minimum="-0.1" Desired="0.25" Maximum="0.5" CompressionPriority="3" AkiDoesNotFloat="true"/>
    </OverrideMojikumiAkiList></Properties></MojikumiTable></Document>"#);
    let story = STORY.replace("<ParagraphStyleRange ", "<ParagraphStyleRange Mojikumi=\"uMojikumi1\" KinsokuType=\"KinsokuPushOutFirst\" ");
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let t = &d.styles.mojikumi_tables[0];
    assert_eq!(t.overrides[0].minimum, -0.1);
    assert!(t.overrides[0].does_not_float);
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.mojikumi_tables, d.styles.mojikumi_tables);
    assert!(back.stories.values().flat_map(|s| &s.paras).any(|p| p.para.mojikumi.as_deref() == Some("MojikumiTable/Spacing")));
}

/// A custom table with no `BasedOnMojikumiSet` keeps its own rows on the
/// default half-em set, and the attribute stays absent on export.
#[test]
fn cjk_mojikumi_table_without_base_set_applies_its_rows() {
    let map = DESIGNMAP.replace("</Document>", r#"<MojikumiTable Self="uMojikumi2" Name="Baseless"><Properties><OverrideMojikumiAkiList>
    <OverrideMojikumiAkiType TargetMojikumiClass="12" SideMojikumiClass="18" SideIsAfterTarget="true" Minimum="0.25" Desired="0.75" Maximum="1" CompressionPriority="2" AkiDoesNotFloat="false"/>
    </OverrideMojikumiAkiList></Properties></MojikumiTable></Document>"#);
    let story = STORY.replace("<ParagraphStyleRange ", "<ParagraphStyleRange Mojikumi=\"uMojikumi2\" ");
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let name = d.stories.values().flat_map(|s| &s.paras).find_map(|p| p.para.mojikumi.clone()).unwrap();
    assert_eq!(name, "MojikumiTable/Baseless");
    let rules = designcraft_doc::mojikumi::Rules::resolve(&d.styles, &name).unwrap().unwrap();
    assert!(rules.assumed_base());
    let pair = rules.pair(12, 18);
    assert_eq!((pair.min, pair.desired, pair.max, pair.priority), (0.25, 0.75, 1.0, 2));
    // Pairs the table does not list use the half-em set: no blank at line start.
    assert_eq!(rules.pair(22, designcraft_doc::mojikumi::class('（')).desired, 0.0);
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.mojikumi_tables, d.styles.mojikumi_tables);
}

/// `BasedOnMojikumiSet="Nothing"` names no base set: the table resolves as one
/// without the attribute, and the value survives export.
#[test]
fn cjk_mojikumi_table_based_on_nothing_matches_a_table_without_base_set() {
    let row = r#"<OverrideMojikumiAkiType TargetMojikumiClass="12" SideMojikumiClass="18" SideIsAfterTarget="true" Minimum="0.25" Desired="0.75" Maximum="1" CompressionPriority="2" AkiDoesNotFloat="false"/>"#;
    let map = DESIGNMAP.replace("</Document>", &format!(r#"<MojikumiTable Self="uMojikumi2" Name="Baseless"><Properties><OverrideMojikumiAkiList>{row}</OverrideMojikumiAkiList></Properties></MojikumiTable>
    <MojikumiTable Self="uMojikumi3" Name="NoBase" BasedOnMojikumiSet="Nothing"><Properties><OverrideMojikumiAkiList>{row}</OverrideMojikumiAkiList></Properties></MojikumiTable></Document>"#));
    let story = STORY.replace("<ParagraphStyleRange ", "<ParagraphStyleRange Mojikumi=\"uMojikumi3\" ");
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let name = d.stories.values().flat_map(|s| &s.paras).find_map(|p| p.para.mojikumi.clone()).unwrap();
    assert_eq!(name, "MojikumiTable/NoBase");
    let nothing = designcraft_doc::mojikumi::Rules::resolve(&d.styles, &name).unwrap().unwrap();
    let missing = designcraft_doc::mojikumi::Rules::resolve(&d.styles, "MojikumiTable/Baseless").unwrap().unwrap();
    assert!(nothing.assumed_base());
    let close = designcraft_doc::mojikumi::class('。');
    for (l, r) in [(12, 18), (22, designcraft_doc::mojikumi::class('（')), (close, 22), (close, 12)] {
        let (a, b) = (missing.pair(l, r), nothing.pair(l, r));
        assert_eq!((a.min, a.desired, a.max, a.priority), (b.min, b.desired, b.max, b.priority), "{l}/{r}");
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.mojikumi_tables, d.styles.mojikumi_tables);
    assert_eq!(back.styles.mojikumi_tables[1].based_on, "Nothing");
}

/// The built-in `LineEndAllOneEmEnum` set applies directly and as a custom
/// table's base: closing punctuation at line end keeps its full em.
#[test]
fn cjk_mojikumi_line_end_all_one_em_set_applies_and_round_trips() {
    let map = DESIGNMAP.replace("</Document>", r#"<MojikumiTable Self="uMojikumi4" Name="OneEm" BasedOnMojikumiSet="LineEndAllOneEmEnum"><Properties><OverrideMojikumiAkiList>
    <OverrideMojikumiAkiType TargetMojikumiClass="12" SideMojikumiClass="18" SideIsAfterTarget="true" Minimum="0.25" Desired="0.75" Maximum="1" CompressionPriority="2" AkiDoesNotFloat="false"/>
    </OverrideMojikumiAkiList></Properties></MojikumiTable></Document>"#);
    let story = STORY.replacen("<ParagraphStyleRange ", "<ParagraphStyleRange Mojikumi=\"$ID/LineEndAllOneEmEnum\" ", 1);
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let name = d.stories.values().flat_map(|s| &s.paras).find_map(|p| p.para.mojikumi.clone()).unwrap();
    let close = designcraft_doc::mojikumi::class('。');
    for name in [name.as_str(), "MojikumiTable/OneEm"] {
        let rules = designcraft_doc::mojikumi::Rules::resolve(&d.styles, name).unwrap().unwrap();
        assert!(!rules.assumed_base(), "{name}");
        assert_eq!(rules.pair(close, 22).desired, 0.5, "{name}");
        assert_eq!(rules.pair(22, designcraft_doc::mojikumi::class('（')).desired, 0.0, "{name}");
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.mojikumi_tables, d.styles.mojikumi_tables);
    let back_name = back.stories.values().flat_map(|s| &s.paras).find_map(|p| p.para.mojikumi.clone()).unwrap();
    assert_eq!(back_name, name);
}

#[test]
fn arabic_controls_import_independent_xml_and_round_trip() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" ParagraphDirection="RightToLeftDirection" Kashidas="KashidasOff" ParagraphJustification="NaskhJustification" ParagraphKashidaWidth="2">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" CharacterDirection="LeftToRightDirection" Kashidas="KashidasOff" DiacriticPosition="OpentypePosition" XOffsetDiacritic="150" YOffsetDiacritic="-100" PositionalForm="Medial"><Properties><DigitsType type="enumeration">FarsiDigits</DigitsType></Properties><Content>بَ123</Content></CharacterStyleRange>
    </ParagraphStyleRange></Story></idPkg:Story>"#;
    let d = import_idml(&fixture_with_story(story)).unwrap();
    let st = d.stories.values().find(|s| s.text.contains('ب')).unwrap();
    assert_eq!(st.paras[0].para.kashidas, Some(false));
    assert_eq!(st.paras[0].para.arabic_justification.as_deref(), Some("NaskhJustification"));
    let a = &st.runs().next().unwrap().1.over;
    assert_eq!(a.character_direction, Some(designcraft_doc::arabic::CharacterDirection::LeftToRight));
    assert_eq!(a.allow_kashidas, Some(false));
    assert_eq!(a.diacritic_x_offset, Some(150.0));
    assert_eq!(a.diacritic_y_offset, Some(-100.0));
    assert_eq!(a.digits, Some(designcraft_doc::Digits::Farsi));
    let back = import_idml(&export_idml(&d)).unwrap();
    let b = back.stories.values().find(|s| s.text.contains('ب')).unwrap();
    let attrs = &b.runs().next().unwrap().1.over;
    assert_eq!(attrs.character_direction, a.character_direction);
    assert_eq!(attrs.diacritic_x_offset, a.diacritic_x_offset);
    assert_eq!(attrs.diacritic_y_offset, a.diacritic_y_offset);
    assert_eq!(attrs.allow_kashidas, a.allow_kashidas);
    assert_eq!(attrs.positional_form, a.positional_form);
    assert_eq!(b.paras[0].para.paragraph_kashida_width, Some(Some(2.0)));
}

#[test]
fn arabic_story_and_table_directions_survive_idml_export() {
    let mut d = Document::new(&NewDocument::default());
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 300.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let st = d.story_mut(sid).unwrap();
    st.direction = designcraft_doc::TextDirection::RightToLeft;
    let mut t = designcraft_doc::Table::new(42, 1, 2, 0, 0, 200.0);
    t.options.direction = designcraft_doc::TextDirection::RightToLeft;
    st.insert_table(0, t);
    let back = import_idml(&export_idml(&d)).unwrap();
    let st = back.stories.values().find(|st| !st.tables.is_empty()).unwrap();
    assert_eq!(st.direction, designcraft_doc::TextDirection::RightToLeft);
    assert_eq!(st.tables.values().next().unwrap().options.direction, designcraft_doc::TextDirection::RightToLeft);
}

/// IDML has no attribute for a drop cap's character style: it is the nested style list's leading
/// "through 1 Dropcap" entry, read into the drop cap style and written back from it.
#[test]
fn drop_caps_import_and_round_trip() {
    // A style with a drop cap and its character style; a paragraph overriding both locally.
    let opener = r#"<ParagraphStyle Self="ParagraphStyle/Opener" Name="Opener" DropCapCharacters="1" DropCapLines="3">
        <Properties><AllNestedStyles type="list"><ListItem type="record">
          <AppliedCharacterStyle type="object">CharacterStyle/Strong</AppliedCharacterStyle><Delimiter type="enumeration">Dropcap</Delimiter>
          <Repetition type="long">1</Repetition><Inclusive type="boolean">true</Inclusive></ListItem></AllNestedStyles></Properties>
      </ParagraphStyle>
    </RootParagraphStyleGroup>"#;
    let styles = STYLES.replace("</RootParagraphStyleGroup>", opener);
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Opener" DropCapCharacters="2" DropCapLines="2">
      <Properties><AllNestedStyles type="list"><ListItem type="record">
        <AppliedCharacterStyle type="object">CharacterStyle/$ID/[No character style]</AppliedCharacterStyle><Delimiter type="enumeration">Dropcap</Delimiter>
        <Repetition type="long">1</Repetition><Inclusive type="boolean">true</Inclusive></ListItem></AllNestedStyles></Properties>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Once upon a time</Content></CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ]);
    let check = |d: &Document| {
        let st = d.styles.para("Opener").unwrap();
        assert_eq!((st.para.drop_cap_chars, st.para.drop_cap_lines), (Some(1), Some(3)));
        assert_eq!(st.para.drop_cap_style.as_deref(), Some("Strong"));
        assert_eq!(st.para.nested_styles, Some(vec![designcraft_doc::NestedStyle::drop_cap("Strong")]), "one entry, not duplicated");
        let p = &d.stories.values().find(|s| s.text.starts_with("Once")).unwrap().paras[0];
        assert_eq!((p.para.drop_cap_chars, p.para.drop_cap_lines), (Some(2), Some(2)));
        assert_eq!(p.para.drop_cap_style.as_deref(), Some(st::NO_CHAR_STYLE));
    };
    let d = import_idml_with(&bytes, &|_| None).unwrap();
    check(&d);
    let bytes = export_idml(&d);
    assert!(!zip_text(&bytes, "").contains("DropCapStyle"), "not an IDML attribute");
    check(&import_idml(&bytes).unwrap());
    // A drop cap style set without nested styles is written as one; Align Left Edge and Scale for
    // Descenders as DropcapDetail.
    let mut d = d;
    if let Some(s) = d.styles_mut().para_mut("Opener") {
        s.para.nested_styles = None;
        s.para.drop_cap_align_left = Some(false);
        s.para.drop_cap_scale_descenders = Some(true);
    }
    let bytes = export_idml(&d);
    assert!(!zip_text(&bytes, "").contains("DropCapStyle"));
    assert!(zip_text(&bytes, "Resources/Styles.xml").contains(r#"DropcapDetail="2""#));
    let back = import_idml(&bytes).unwrap();
    let st = back.styles.para("Opener").unwrap();
    assert_eq!((st.para.drop_cap_chars, st.para.drop_cap_lines, st.para.drop_cap_style.as_deref()), (Some(1), Some(3), Some("Strong")));
    assert_eq!((st.para.drop_cap_align_left, st.para.drop_cap_scale_descenders), (Some(false), Some(true)));
    assert_eq!(st.para.nested_styles, Some(vec![designcraft_doc::NestedStyle::drop_cap("Strong")]));
}

/// InDesign stores a paragraph style's line styles as `AllLineStyles` (each item with a `RepeatLast`,
/// -1 for a style and the number of styles for a Repeat entry), not the `AllNestedLineStyles` the
/// model reads: they are read from there, a Repeat entry is left out, and the export writes them back
/// under InDesign's name.
#[test]
fn line_styles_are_read_and_written_under_indesigns_name() {
    let lines = r#"<ParagraphStyle Self="ParagraphStyle/Lines" Name="Lines">
        <Properties><AllLineStyles type="list">
          <ListItem type="record"><AppliedCharacterStyle type="object">CharacterStyle/Strong</AppliedCharacterStyle><LineCount type="long">2</LineCount><RepeatLast type="long">-1</RepeatLast></ListItem>
          <ListItem type="record"><AppliedCharacterStyle type="object">CharacterStyle/$ID/[No character style]</AppliedCharacterStyle><LineCount type="long">1</LineCount><RepeatLast type="long">1</RepeatLast></ListItem>
        </AllLineStyles></Properties>
      </ParagraphStyle>
    </RootParagraphStyleGroup>"#;
    let styles = STYLES.replace("</RootParagraphStyleGroup>", lines);
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
    ]);
    let d = import_idml_with(&bytes, &|_| None).unwrap();
    let want = Some(vec![designcraft_doc::NestedLineStyle { style: "Strong".into(), lines: 2 }]);
    assert_eq!(d.styles.para("Lines").unwrap().para.nested_line_styles, want);
    let out = export_idml(&d);
    let xml = zip_text(&out, "Resources/Styles.xml");
    assert!(xml.contains("<AllLineStyles") && xml.contains("RepeatLast"), "{xml}");
    assert!(!xml.contains("AllNestedLineStyles"), "{xml}");
    assert_eq!(import_idml(&out).unwrap().styles.para("Lines").unwrap().para.nested_line_styles, want);
}

/// IDML styles and stories with an `Opener` style whose drop cap style is `Strong`, plus `styles`
/// (more paragraph styles) and `paras` (the story's paragraph ranges). `WORDS` in them stands for
/// a nested style list of `Strong` through 1 word.
fn drop_cap_fixture(styles: &str, paras: &str) -> Vec<u8> {
    let nested = |style: &str, delim: &str| {
        format!(
            r#"<AllNestedStyles type="list"><ListItem type="record"><AppliedCharacterStyle type="object">CharacterStyle/{style}</AppliedCharacterStyle><Delimiter type="enumeration">{delim}</Delimiter><Repetition type="long">1</Repetition><Inclusive type="boolean">true</Inclusive></ListItem></AllNestedStyles>"#
        )
    };
    let words = nested("Strong", "AnyWord");
    let opener = format!(
        r#"<ParagraphStyle Self="ParagraphStyle/Opener" Name="Opener" DropCapCharacters="1" DropCapLines="3"><Properties>{}</Properties></ParagraphStyle>
    {}
    </RootParagraphStyleGroup>"#,
        nested("Strong", "Dropcap"),
        styles.replace("WORDS", &words)
    );
    let styles = STYLES.replace("</RootParagraphStyleGroup>", &opener);
    let story = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">{}</Story>
</idPkg:Story>"#,
        paras.replace("WORDS", &words)
    );
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ])
}

/// Nested styles through an em or en space keep their delimiter (#3735). InDesign names them
/// `EmSpace` and `EnSpace`; the reader knew only `EmSpaces` and `EnSpaces`, so a running header
/// styled through the em space after its title was styled word by word instead.
#[test]
fn nested_styles_through_an_em_or_en_space_keep_their_delimiter() {
    use designcraft_doc::{NestedStyle, NestedUntil};
    let entry = |delim: &str| {
        format!(
            r#"<ListItem type="record"><AppliedCharacterStyle type="object">CharacterStyle/Strong</AppliedCharacterStyle><Delimiter type="enumeration">{delim}</Delimiter><Repetition type="long">1</Repetition><Inclusive type="boolean">true</Inclusive></ListItem>"#
        )
    };
    let list = |delims: &[&str]| format!(r#"<AllNestedStyles type="list">{}</AllNestedStyles>"#, delims.iter().map(|d| entry(d)).collect::<String>());
    // The singular is InDesign's; the plural is what DesignCraft wrote before.
    let styles = format!(
        r#"<ParagraphStyle Self="ParagraphStyle/Folio" Name="Folio"><Properties>{}</Properties></ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Older" Name="Older"><Properties>{}</Properties></ParagraphStyle>"#,
        list(&["EmSpace", "EnSpace"]),
        list(&["EmSpaces", "EnSpaces"])
    );
    let paras = r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Folio">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Title</Content></CharacterStyleRange>
    </ParagraphStyleRange>"#;
    let through = |until: NestedUntil| NestedStyle { style: "Strong".into(), through: true, count: 1, until };
    let expected = Some(vec![through(NestedUntil::EmSpace), through(NestedUntil::EnSpace)]);
    let d = import_idml_with(&drop_cap_fixture(&styles, paras), &|_| None).unwrap();
    let nested = |d: &Document, name: &str| d.styles.para(name).unwrap().para.nested_styles.clone();
    assert_eq!(nested(&d, "Folio"), expected, "not one word each");
    assert_eq!(nested(&d, "Older"), expected);
    // Written back under InDesign's names.
    let bytes = export_idml(&d);
    let xml = zip_text(&bytes, "Resources/Styles.xml");
    for delim in ["EmSpace", "EnSpace"] {
        assert!(xml.contains(&format!(r#"<Delimiter type="enumeration">{delim}</Delimiter>"#)), "{delim}");
    }
    assert!(!xml.contains("EmSpaces") && !xml.contains("EnSpaces"));
    assert_eq!(nested(&import_idml(&bytes).unwrap(), "Folio"), expected);
}

/// A nested style list replaces the inherited one, drop cap style entry included: a style or
/// paragraph with a list of its own and no Dropcap entry has no drop cap style.
#[test]
fn own_nested_styles_clear_an_inherited_drop_cap_style() {
    let styles = r#"<ParagraphStyle Self="ParagraphStyle/Child" Name="Child"><Properties><BasedOn type="object">ParagraphStyle/Opener</BasedOn>WORDS</Properties></ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Plain" Name="Plain"><Properties>WORDS</Properties></ParagraphStyle>"#;
    let paras = r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Opener"><Properties>WORDS</Properties>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Cleared</Content><Br/></CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Opener">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Inherited</Content></CharacterStyleRange>
    </ParagraphStyleRange>"#;
    let d = import_idml_with(&drop_cap_fixture(styles, paras), &|_| None).unwrap();
    let cap = |name: &str| d.styles.para(name).unwrap().para.drop_cap_style.clone();
    assert_eq!(cap("Opener").as_deref(), Some("Strong"));
    assert_eq!(cap("Child").as_deref(), Some(st::NO_CHAR_STYLE), "its own list replaces Opener's");
    assert_eq!(cap("Plain"), None, "nothing to clear");
    let story = d.stories.values().find(|s| s.text.starts_with("Cleared")).unwrap();
    assert_eq!(story.paras[0].para.drop_cap_style.as_deref(), Some(st::NO_CHAR_STYLE));
    assert_eq!(story.paras[1].para.drop_cap_style, None);
    assert_eq!(d.styles.resolve_para(&story.paras[1]).0.drop_cap_style, "Strong");
}

/// Paragraphs in table cells and footnotes are cleared like story paragraphs.
#[test]
fn own_nested_styles_clear_an_inherited_drop_cap_style_in_cells_and_notes() {
    let opener = |text: &str| {
        format!(
            r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Opener"><Properties>WORDS</Properties><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{text}</Content></CharacterStyleRange></ParagraphStyleRange>"#
        )
    };
    let paras = format!(
        r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
<Content>Body</Content><Footnote>{}</Footnote>
<Table HeaderRowCount="0" FooterRowCount="0"><Row Name="0" MinimumHeight="24"/><Column Name="0" SingleColumnWidth="60"/><Cell Name="0:0">{}</Cell></Table>
</CharacterStyleRange></ParagraphStyleRange>"#,
        opener("Note"),
        opener("Cell")
    );
    let d = import_idml_with(&drop_cap_fixture("", &paras), &|_| None).unwrap();
    let story = d.stories.values().find(|s| !s.notes.is_empty()).expect("story with a footnote");
    let note = &story.notes[0].text;
    assert_eq!(note.paras[0].para.drop_cap_style.as_deref(), Some(st::NO_CHAR_STYLE), "{:?}", note.text);
    let cell = &story.tables.values().next().expect("a table").cell(0, 0).unwrap().text;
    assert_eq!(cell.paras[0].para.drop_cap_style.as_deref(), Some(st::NO_CHAR_STYLE), "{:?}", cell.text);
}

/// A paragraph that clears its style's drop cap style without nested styles of its own round-trips:
/// it is written with the style's list, the Dropcap entry set to [None].
#[test]
fn a_cleared_drop_cap_style_round_trips() {
    let paras = r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Opener">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Once upon a time</Content></CharacterStyleRange>
    </ParagraphStyleRange>"#;
    let mut d = import_idml_with(&drop_cap_fixture("", paras), &|_| None).unwrap();
    let sid = *d.stories.keys().next().unwrap();
    let clear = |d: &mut Document| d.story_mut(sid).unwrap().paras[0].para.drop_cap_style = Some(st::NO_CHAR_STYLE.into());
    let resolved = |d: &Document| {
        let st = d.stories.values().find(|s| s.text.starts_with("Once")).unwrap();
        d.styles.resolve_para(&st.paras[0]).0
    };
    clear(&mut d);
    let back = import_idml(&export_idml(&d)).unwrap();
    let pp = resolved(&back);
    assert_eq!(pp.drop_cap_style, st::NO_CHAR_STYLE);
    assert_eq!(pp.nested_styles, vec![designcraft_doc::NestedStyle::drop_cap(st::NO_CHAR_STYLE)]);
    // The style's drop cap style without nested styles: the paragraph is written with an empty
    // list, which clears it on import.
    if let Some(s) = d.styles_mut().para_mut("Opener") {
        s.para.nested_styles = None;
    }
    assert_eq!(resolved(&d).drop_cap_style, st::NO_CHAR_STYLE);
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.styles.para("Opener").unwrap().para.drop_cap_style.as_deref(), Some("Strong"));
    let pp = resolved(&back);
    assert_eq!(pp.drop_cap_style, st::NO_CHAR_STYLE);
    assert!(pp.nested_styles.iter().all(|ns| ns.style != "Strong"), "{:?}", pp.nested_styles);
}

/// Frames take the corners and Text Frame Options they don't write from their object style chain,
/// then `[None]`. Per-corner attributes win over the legacy all-corners pair, at each level; a
/// corner shape without a radius takes the chain's radius.
#[test]
fn frames_inherit_object_style_corners_and_text_frame_options() {
    use designcraft_doc::{AutoSize, FirstBaseline, VerticalJustification};
    use designcraft_geom::corners::CornerShape as C;
    // Anchors in the order top-left, bottom-left, bottom-right, top-right.
    let path = |x: f64| {
        let pts: String = [(x, 0.0), (x, 50.0), (x + 50.0, 50.0), (x + 50.0, 0.0)]
            .iter()
            .map(|(x, y)| format!(r#"<PathPointType Anchor="{x} {y}" LeftDirection="{x} {y}" RightDirection="{x} {y}"/>"#))
            .collect();
        format!(
            r#"<Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{pts}</PathPointArray></GeometryPathType></PathGeometry></Properties>"#
        )
    };
    let corners = |opt: &str, r: &str| {
        ["TopLeft", "TopRight", "BottomLeft", "BottomRight"].map(|n| format!(r#"{n}CornerOption="{opt}" {n}CornerRadius="{r}""#)).join(" ")
    };
    let inset = |v: f64| {
        format!(
            r#"<Properties><InsetSpacing type="list">{}</InsetSpacing></Properties>"#,
            r#"<ListItem type="unit">V</ListItem>"#.replace('V', &v.to_string()).repeat(4)
        )
    };
    let designmap = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="20.2" Self="d">
<RootObjectStyleGroup Self="ro">
  <ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]" {none}>
    <TextFramePreference TextColumnCount="1" TextColumnGutter="12" AutoSizingReferencePoint="CenterPoint" AutoSizingType="Off"/>
  </ObjectStyle>
  <ObjectStyle Self="ObjectStyle/Rounded" Name="Rounded" TopLeftCornerOption="RoundedCorner" TopRightCornerOption="RoundedCorner" BottomLeftCornerOption="RoundedCorner" BottomRightCornerOption="RoundedCorner" TopLeftCornerRadius="6">
    <Properties><BasedOn type="object">ObjectStyle/$ID/[None]</BasedOn></Properties>
    <TextFramePreference TextColumnCount="2" TextColumnGutter="18" VerticalJustification="CenterAlign" FirstBaselineOffset="LeadingOffset" MinimumFirstBaselineOffset="4" IgnoreWrap="true" AutoSizingType="HeightOnly">{inset}</TextFramePreference>
  </ObjectStyle>
  <ObjectStyle Self="ObjectStyle/Child" Name="Child" TopRightCornerOption="BevelCorner">
    <Properties><BasedOn type="object">ObjectStyle/Rounded</BasedOn></Properties>
  </ObjectStyle>
</RootObjectStyleGroup>
<Story Self="s1"/>
<Spread Self="sp1"><Page Self="p1"/>
<TextFrame Self="tf" ParentStory="s1" AppliedObjectStyle="ObjectStyle/Child" BottomRightCornerOption="InverseRoundedCorner" BottomRightCornerRadius="11.34">{p0}<TextFramePreference TextColumnCount="3"/></TextFrame>
<Rectangle Self="legacy" AppliedObjectStyle="ObjectStyle/Rounded" CornerOption="BevelCorner" CornerRadius="5" TopLeftCornerOption="InsetCorner">{p1}</Rectangle>
<Rectangle Self="one" TopRightCornerOption="RoundedCorner" TopRightCornerRadius="11.34">{p2}</Rectangle>
<Rectangle Self="plain" AppliedObjectStyle="ObjectStyle/Rounded">{p3}</Rectangle>
</Spread>
</Document>"#,
        none = corners("None", "12"),
        inset = inset(3.0),
        p0 = path(0.0),
        p1 = path(100.0),
        p2 = path(200.0),
        p3 = path(300.0),
    );
    let d = import_idml_with(&zip_files(&[("designmap.xml", &designmap)]), &|_| None).unwrap();
    let item = |n: usize| d.spreads[0].items[n].clone();
    // Path order: top-left, bottom-left, bottom-right, top-right.
    let shapes = |n: usize| item(n).corners.corners.map(|c| (c.shape, c.size));
    assert_eq!(shapes(0), [(C::Rounded, 6.0), (C::Rounded, 12.0), (C::InverseRounded, 11.34), (C::Bevel, 12.0)]);
    assert_eq!(shapes(1), [(C::Inset, 5.0), (C::Bevel, 5.0), (C::Bevel, 5.0), (C::Bevel, 5.0)]);
    assert!(item(2).corners.corners.iter().enumerate().all(|(i, c)| (c.shape == C::Rounded) == (i == 3)));
    assert_eq!(item(2).corners.corners[3].size, 11.34);
    assert_eq!(shapes(3), [(C::Rounded, 6.0), (C::Rounded, 12.0), (C::Rounded, 12.0), (C::Rounded, 12.0)]);
    let tf = item(0);
    let o = &tf.text_frame().unwrap().options;
    assert_eq!((o.columns, o.gutter, o.inset), (3, 18.0, [3.0; 4]));
    assert_eq!((o.vertical_justification, o.first_baseline, o.first_baseline_min), (VerticalJustification::Center, FirstBaseline::Leading, 4.0));
    assert_eq!((o.ignore_wrap, o.auto_size, o.auto_size_ref), (true, AutoSize::HeightOnly, 4));
}

/// InDesign's designmap lists layers back to front; `Document::layers[0]` is the front layer.
#[test]
fn layers_import_and_export_in_stacking_order() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
      <Layer Self="L1" Name="Background"/>
      <Layer Self="L2" Name="Content"/>
      <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
      <Spread Self="s">
        <Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/>
        <Rectangle Self="r" ItemLayer="L1">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
            <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
        </Rectangle>
      </Spread>
    </idPkg:Spread>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread)])).unwrap();
    let names = |d: &Document| d.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&d), ["Content", "Background"]);
    assert_eq!(d.spreads[0].items[0].layer, d.layers[1].id, "the rectangle stays on Background");

    let bytes = export_idml(&d);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let mut map = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("designmap.xml").unwrap(), &mut map).unwrap();
    let (bg, content) = (map.find(r#"Name="Background""#).unwrap(), map.find(r#"Name="Content""#).unwrap());
    assert!(bg < content, "designmap lists the back layer first");
    let back = import_idml(&bytes).unwrap();
    assert_eq!(names(&back), ["Content", "Background"]);
    assert_eq!(back.spreads[0].items[0].layer, back.layers[1].id);
}

/// A character style based on one whose name ends in a space ("arabic purple ") inherits from
/// it: the reference was trimmed, the base went missing and its font and colour with it.
#[test]
fn based_on_a_style_name_ending_in_a_space() {
    let styles = STYLES.replace(
        r#"<CharacterStyle Self="CharacterStyle/Strong" Name="Strong" FontStyle="Bold">"#,
        r#"<CharacterStyle Self="CharacterStyle/purple " Name="purple " FillColor="Color/Brand">
      <Properties><AppliedFont type="string">Source Sans 3</AppliedFont></Properties>
    </CharacterStyle>
    <CharacterStyle Self="CharacterStyle/purple 23 pt " Name="purple 23 pt " PointSize="23">
      <Properties><BasedOn type="object">CharacterStyle/purple </BasedOn></Properties>
    </CharacterStyle>
    <CharacterStyle Self="CharacterStyle/Strong" Name="Strong" FontStyle="Bold">"#,
    );
    let story = STORY.replace("CharacterStyle/Strong", "CharacterStyle/purple 23 pt ");
    let pkg = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml(&pkg).unwrap();
    let st = d.styles.character.iter().find(|c| c.name == "purple 23 pt ").expect("the derived style");
    assert_eq!(st.based_on.as_deref(), Some("purple "));
    let sid = *d.stories.keys().next().unwrap();
    let story = d.story(sid).unwrap();
    let at = story.text.find("bold").unwrap();
    let (_, base) = d.styles.resolve_para(&story.paras[0]);
    let props = d.styles.resolve_char(&base, story.char_format_at(at + 1));
    assert_eq!(props.font_family, "Source Sans 3");
    let fill = d.styles.char_style_attrs("purple ").fill.expect("the base style's colour");
    assert_eq!(props.fill, fill);
}

/// A BasedOn on lines of its own (an indented file) that names a style whose name ends in a
/// space: only the line breaks and indentation around the reference go, not the name's space.
#[test]
fn based_on_on_lines_of_its_own_keeps_a_trailing_space() {
    let styles = STYLES.replace(
        r#"<CharacterStyle Self="CharacterStyle/Strong" Name="Strong" FontStyle="Bold">"#,
        &[
            r#"<CharacterStyle Self="CharacterStyle/purple " Name="purple " FillColor="Color/Brand"/>"#,
            r#"<CharacterStyle Self="CharacterStyle/purple 23 pt " Name="purple 23 pt " PointSize="23">"#,
            "<Properties><BasedOn type=\"object\">\n        CharacterStyle/purple \n      </BasedOn></Properties>",
            r#"</CharacterStyle><CharacterStyle Self="CharacterStyle/Strong" Name="Strong" FontStyle="Bold">"#,
        ]
        .concat(),
    );
    let pkg = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let d = import_idml(&pkg).unwrap();
    let st = d.styles.character.iter().find(|c| c.name == "purple 23 pt ").expect("the derived style");
    assert_eq!(st.based_on.as_deref(), Some("purple "));
    assert!(d.styles.char_style_attrs("purple 23 pt ").fill.is_some(), "the base style's colour");
}

/// Layer Options › Lock Guides is IDML's `LockGuides`: read, and written back (it was always
/// written as false).
#[test]
fn layer_lock_guides_round_trips() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
      <Layer Self="L1" Name="Grid" LockGuides="true" ShowGuides="true"/>
      <Layer Self="L2" Name="Art"/>
      <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
      <Spread Self="s"><Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/></Spread>
    </idPkg:Spread>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread)])).unwrap();
    let lock = |d: &Document, name: &str| d.layers.iter().find(|l| l.name == name).unwrap().lock_guides;
    assert!(lock(&d, "Grid") && !lock(&d, "Art"));
    let back = import_idml(&export_idml(&d)).unwrap();
    assert!(lock(&back, "Grid") && !lock(&back, "Art"));
}

/// Synthetic forward references: both a body anchor and a footnote anchor own
/// a group containing a text frame whose story is serialized later.
#[test]
fn round_trips_anchored_text_frames_in_body_and_footnotes() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, Content, Item, ItemId};
    use std::sync::Arc;
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (_, body) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 20.0, 400.0, 600.0), layer, "Body", ParaFormat::default()).unwrap();
    d.story_mut(body).unwrap().insert_note(4, "Note", ParaFormat::default());
    for in_note in [false, true] {
        let (frame, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 60.0, 30.0), layer, "Symbol", ParaFormat::default()).unwrap();
        let child = d.item(frame).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != frame);
        let mut group = Item::new(ItemId(d.alloc()), layer, Shape::Group, Default::default());
        group.content = Content::Group { items: vec![Arc::new(child)] };
        let anchor = AnchoredObject::new(group, AnchorPosition::Inline { y_offset: 2.0 });
        let story = d.story_mut(body).unwrap();
        if in_note {
            Arc::make_mut(&mut story.notes[0]).text.insert_object(0, anchor);
        } else {
            story.insert_object(0, anchor);
        }
    }
    d.check().unwrap();
    for _ in 0..2 {
        d = import_idml(&export_idml(&d)).unwrap();
        d.check().unwrap();
        assert_eq!(d.stories.len(), 3);
        let body = d.stories.values().find(|s| !s.notes.is_empty()).unwrap();
        assert_eq!(body.notes.len(), 1);
        assert_eq!(body.objects.len(), 1);
        assert_eq!(body.notes[0].text.objects.len(), 1);
        let children: Vec<_> = d.anchored_items().into_iter().filter(|(_, i)| i.text_frame().is_some()).collect();
        assert_eq!(children.len(), 2);
        for (_, item) in children {
            let story = d.story(item.text_frame().unwrap().story).unwrap();
            assert_eq!(story.text, "Symbol");
            assert_eq!(story.frames, vec![item.id]);
        }
    }
}

#[test]
fn composite_references_resolve_by_identity_and_export_as_objects() {
    let map = DESIGNMAP.replace("</Document>", r#"
      <CompositeFont Self="CompositeFont/opaque%3a17" Name="Mixed%3a literal">
        <CompositeFontEntry Name="Base" FontStyle="$ID/Regular"><Properties><AppliedFont type="string">Source Serif 4</AppliedFont></Properties></CompositeFontEntry>
        <CompositeFontEntry Name="Digits" CustomCharacters="0123456789" FontStyle="$ID/Bold" RelativeSize="80" HorizontalScale="90" VerticalScale="110" BaselineShift="5" ScaleOption="false"><Properties><AppliedFont type="string">Source Sans 3</AppliedFont></Properties></CompositeFontEntry>
      </CompositeFont></Document>"#);
    let styles = STYLES
        .replace("<AppliedFont type=\"string\">Source Serif 4</AppliedFont>", "<AppliedFont type=\"object\">CompositeFont/opaque%3a17</AppliedFont>");
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Content>A1</Content><Footnote><ParagraphStyleRange><CharacterStyleRange><Content>B2</Content></CharacterStyleRange></ParagraphStyleRange></Footnote></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Styles.xml", &styles),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ]);
    let d = import_idml(&bytes).unwrap();
    let f = &d.styles.composite_fonts[0];
    assert_eq!(f.name, "Mixed%3a literal", "display names are not encoded identifiers");
    let body = d.stories.values().find(|s| !s.notes.is_empty()).unwrap();
    for text in [body.as_ref(), &body.notes[0].text] {
        let (_, base) = d.styles.resolve_para(&text.paras[0]);
        let p = d.styles.resolve_char(&base, &text.chars[0].format);
        assert_eq!(d.styles.composite_font(&p.font_family), Some(f));
    }
    let output = export_idml(&d);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&output)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("Resources/Styles.xml").unwrap(), &mut xml).unwrap();
    assert!(xml.contains("<AppliedFont type=\"object\">CompositeFont/Mixed%253a literal</AppliedFont>"), "{xml}");
    let back = import_idml(&output).unwrap();
    assert_eq!(back.styles.composite_fonts, d.styles.composite_fonts);
}

#[test]
fn malformed_mojikumi_rows_are_not_silently_coerced() {
    let good = r#"<OverrideMojikumiAkiType TargetMojikumiClass="12" SideMojikumiClass="18" SideIsAfterTarget="true" Minimum="0" Desired="0.25" Maximum="0.5" CompressionPriority="3" AkiDoesNotFloat="false"/>"#;
    for (key, value) in [
        ("TargetMojikumiClass", "12.9"),
        ("SideMojikumiClass", "65536"),
        ("Minimum", "NaN"),
        ("Desired", "oops"),
        ("Minimum", "0.4"),
        ("Maximum", "0.1"),
        ("Maximum", "101"),
        ("CompressionPriority", "10"),
        ("AkiDoesNotFloat", "maybe"),
    ] {
        let mut row = crate::xml::parse(good.as_bytes()).unwrap();
        row.set(key, value);
        let mut xml = String::new();
        row.write(&mut xml, 0);
        let map = DESIGNMAP.replace("</Document>", &format!("<MojikumiTable Name=\"Bad\" BasedOnMojikumiSet=\"SimpChineseDefault\"><Properties><OverrideMojikumiAkiList>{xml}</OverrideMojikumiAkiList></Properties></MojikumiTable></Document>"));
        let bytes = zip_files(&[
            ("designmap.xml", &map),
            ("Resources/Graphic.xml", GRAPHIC),
            ("Resources/Styles.xml", STYLES),
            ("Resources/Preferences.xml", PREFS),
            ("MasterSpreads/MasterSpread_m1.xml", MASTER),
            ("Spreads/Spread_sp1.xml", SPREAD),
            ("Stories/Story_s1.xml", STORY),
        ]);
        if matches!((key, value), ("Minimum", "0.4") | ("Maximum", "0.1" | "101") | ("CompressionPriority", "10")) {
            // Finite, representable rules survive import even if composition
            // cannot apply them. The resolver supplies a diagnostic instead.
            let document = import_idml(&bytes).unwrap();
            document.check().unwrap();
            assert!(designcraft_doc::mojikumi::Rules::resolve(&document.styles, "MojikumiTable/Bad").is_err());
            let restored = import_idml(&export_idml(&document)).unwrap();
            assert_eq!(restored.styles.mojikumi_tables, document.styles.mojikumi_tables);
        } else {
            let err = import_idml(&bytes).unwrap_err().to_string();
            assert!(err.contains("Mojikumi"), "{key}={value}: {err}");
        }
    }
}

#[test]
fn imports_column_rules_from_frames_and_object_styles() {
    let rule = r#"ColumnRuleOverride="true" ColumnRuleStrokeWidth="2.5" ColumnRuleStrokeColor="Color/Black" ColumnRuleStrokeTint="40"
        ColumnRuleStrokeType="StrokeStyle/$ID/Solid" ColumnRuleOverprintOverride="false" ColumnRuleOffset="-3" ColumnRuleTopInset="6"
        ColumnRuleBottomInset="9" ColumnRuleInsetChainOverride="false""#;
    let styles = format!(
        r#"<ObjectStyle Self="ObjectStyle/Padded" Name="Padded" EnableTextFrameGeneralOptions="true"><TextFramePreference TextColumnCount="2" {rule}/></ObjectStyle>"#
    );
    let d = inset_fixture(&format!(r#"<TextFramePreference TextColumnCount="3" {rule}/>"#), &styles);
    let style = d.styles.object.iter().find(|s| s.name == "Padded").unwrap().text_frame.clone().unwrap();
    for o in [d.spreads[0].items[0].text_frame().unwrap().options.clone(), style] {
        assert!(o.column_rule, "{o:?}");
        assert_eq!(o.column_rule_weight, 2.5);
        assert_eq!(o.column_rule_color, designcraft_color::swatch::BLACK);
        assert!((o.column_rule_tint - 0.4).abs() < 1e-6);
        assert_eq!((o.column_rule_offset, o.column_rule_top_inset, o.column_rule_bottom_inset), (-3.0, 6.0, 9.0));
    }
    // Absent attributes: no rule, InDesign's defaults.
    let d = inset_fixture(r#"<TextFramePreference TextColumnCount="3"/>"#, "");
    assert_eq!(d.spreads[0].items[0].text_frame().unwrap().options, designcraft_doc::TextFrameOptions { columns: 3, ..Default::default() });
}

#[test]
fn column_rules_round_trip() {
    let mut d = small_doc();
    let fid = d.spreads[0].items[0].id;
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.columns = 2;
    o.column_rule = true;
    o.column_rule_weight = 0.75;
    o.column_rule_color = "Brand".into();
    o.column_rule_tint = 0.5;
    o.column_rule_offset = 1.5;
    o.column_rule_top_inset = 4.0;
    o.column_rule_bottom_inset = 2.0;
    let want = o.clone();
    let bytes = export_idml(&d);
    let back = import_idml(&bytes).unwrap();
    let got = back.spreads[0].items.iter().find_map(|i| i.text_frame().filter(|t| t.options.column_rule)).unwrap().options.clone();
    assert_eq!(got, want);
    // Frames without a rule stay without one.
    let plain = export_idml(&small_doc());
    let back = import_idml(&plain).unwrap();
    assert!(back.spreads.iter().flat_map(|s| &s.items).filter_map(|i| i.text_frame()).all(|t| !t.options.column_rule));
}
/// Fully synthetic style-only table, including sparse based-on attributes and local overrides.
const CASCADE_STYLES: &str = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<RootCellStyleGroup>
  <CellStyle Self="CellStyle/$ID/[None]" Name="$ID/[None]"/>
  <CellStyle Self="cs-base" Name="Base" FillColor="Color/Brand" FillTint="25"
    TopInset="2" LeftInset="3" BottomInset="4" RightInset="5" VerticalJustification="CenterAlign"
    TopEdgeStrokeWeight="2" TopEdgeStrokeColor="Color/Brand" TopEdgeStrokeTint="40" TopEdgeStrokeType="StrokeStyle/$ID/Dashed"
    LeftEdgeStrokeWeight="3" BottomEdgeStrokeWeight="4" RightEdgeStrokeWeight="5"
    AppliedParagraphStyle="ParagraphStyle/CellParagraph"/>
  <CellStyle Self="cs-body" Name="Body" FillTint="50"><Properties><BasedOn type="object">cs-base</BasedOn></Properties></CellStyle>
  <CellStyle Self="cs-left" Name="Left" FillColor="Color/Black" LeftEdgeStrokeWeight="0"><Properties><BasedOn type="object">cs-body</BasedOn></Properties></CellStyle>
  <CellStyle Self="cs-header" Name="Header" FillColor="Color/Paper" BottomEdgeStrokeColor="Color/Brand" BottomEdgeStrokeWeight="6">
    <Properties><BasedOn type="object">cs-body</BasedOn></Properties>
  </CellStyle>
  <CellStyle Self="cs-explicit" Name="Explicit" FillColor="Color/Brand" FillTint="75" TopInset="0"
    TopEdgeStrokeColor="Swatch/None" RightEdgeStrokeTint="30"/>
</RootCellStyleGroup>
<RootParagraphStyleGroup><ParagraphStyle Self="ParagraphStyle/CellParagraph" Name="CellParagraph" PointSize="9"/></RootParagraphStyleGroup>
<RootTableStyleGroup>
  <TableStyle Self="TableStyle/$ID/[No table style]" Name="$ID/[No table style]"
    TopBorderStrokeWeight="7" LeftBorderStrokeWeight="8" BottomBorderStrokeWeight="9" RightBorderStrokeWeight="10"
    StartRowFillCount="0" StartRowFillColor="Color/Brand" StartRowFillTint="20" EndRowFillCount="0" EndRowFillColor="Swatch/None"
    HeaderRegionSameAsBodyRegion="true" FooterRegionSameAsBodyRegion="true"
    LeftColumnRegionSameAsBodyRegion="true" RightColumnRegionSameAsBodyRegion="true"/>
  <TableStyle Self="ts-base" Name="BaseTable" BodyRegionCellStyle="cs-body" HeaderRegionCellStyle="cs-header"
    LeftColumnRegionCellStyle="cs-left" HeaderRegionSameAsBodyRegion="false" LeftColumnRegionSameAsBodyRegion="false">
    <Properties><BasedOn type="string">$ID/[No table style]</BasedOn></Properties>
  </TableStyle>
  <TableStyle Self="ts-child" Name="Table" SpaceBefore="12" StartRowFillCount="1" EndRowFillCount="1">
    <Properties><BasedOn type="object">ts-base</BasedOn></Properties>
  </TableStyle>
  <TableStyle Self="TableStyle/$ID/[Basic Table]" Name="$ID/[Basic Table]" SpaceAfter="17">
    <Properties><BasedOn type="object">ts-child</BasedOn></Properties>
  </TableStyle>
</RootTableStyleGroup></idPkg:Styles>"#;

const CASCADE_STORY: &str = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Table AppliedTableStyle="ts-child" HeaderRowCount="1" SpaceBefore="19" RightBorderStrokeColor="Color/Brand">
<Row Name="0" MinimumHeight="24"/><Row Name="1" MinimumHeight="24"/>
<Column Name="0" SingleColumnWidth="60"/><Column Name="1" SingleColumnWidth="60"/><Column Name="2" SingleColumnWidth="60"/>
<Cell Name="0:0" AppliedCellStyle="CellStyle/$ID/[None]"><ParagraphStyleRange><CharacterStyleRange><Content>Header left</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="1:0" AppliedCellStyle="cs-explicit"><ParagraphStyleRange><CharacterStyleRange><Content>Explicit</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="2:0" AppliedCellStyle="cs-explicit" FillColor="Swatch/None" FillTint="0" LeftInset="0" VerticalJustification="BottomAlign"
  TopEdgeStrokeWeight="0" RightEdgeStrokeColor="Swatch/None" RightEdgeStrokePriority="7">
  <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange><Content>Local</Content></CharacterStyleRange></ParagraphStyleRange>
</Cell>
<Cell Name="0:1" AppliedCellStyle="CellStyle/$ID/[None]"><ParagraphStyleRange><CharacterStyleRange><Content>Left</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="1:1"><ParagraphStyleRange><CharacterStyleRange><Content>Body</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="2:1"><ParagraphStyleRange><CharacterStyleRange><Content>Body right</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;

fn fixture_with_table_styles(styles: &str, story: &str) -> Vec<u8> {
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ])
}

#[test]
fn table_style_cascade_preserves_sparse_edges_and_local_overrides() {
    let d = import_idml(&fixture_with_table_styles(CASCADE_STYLES, CASCADE_STORY)).unwrap();
    d.check().unwrap();
    let table = first_table(&d);
    assert_cascade_table_options(table);
    assert_cascade_header_cell(table);
    assert_cascade_explicit_cell(table);
    assert_cascade_local_cell(table);
    assert_cascade_body_cells(table);
    assert_cascade_round_trip(&d, table);
}

fn first_table(doc: &Document) -> &designcraft_doc::Table {
    doc.stories.values().flat_map(|s| s.tables.values()).next().unwrap()
}

fn assert_cascade_table_options(table: &designcraft_doc::Table) {
    assert_eq!((table.nrows(), table.ncols()), (2, 3));
    assert_eq!(table.style, "Table");
    assert_eq!(table.options.space_before, 19.0);
    assert_eq!(std::array::from_fn::<_, 4, _>(|i| table.options.border_for(i).weight), [7.0, 8.0, 9.0, 10.0]);
    assert_eq!(table.options.border_for(3).color, "Brand");
    let fills = table.options.alt_rows.as_ref().unwrap();
    assert_eq!((fills.first, fills.next, fills.first_tint), (1, 1, 0.2));
    assert_eq!(fills.first_color, "Brand");
}

fn assert_cascade_header_cell(table: &designcraft_doc::Table) {
    let header = table.cell(0, 0).unwrap();
    assert_eq!(header.fill, designcraft_color::swatch::PAPER, "header takes precedence over left region");
    assert!(header.direct_style().is_none(), "a table region does not become AppliedCellStyle");
    assert_eq!(header.style, "Header", "the cell has the name of its region's style");
    assert_eq!(header.insets, [2.0, 3.0, 4.0, 5.0]);
    assert_eq!(header.vj, designcraft_doc::VerticalJustification::Center);
    assert_eq!(header.text.paras[0].style, "CellParagraph");
    assert_eq!(header.strokes[0].weight, 2.0);
    assert_eq!(header.strokes[0].tint, 0.4);
    assert_ne!(header.strokes[0].kind, designcraft_doc::StrokeType::Solid);
    assert_eq!(header.strokes[2].weight, 6.0);
    assert_eq!(header.border_overrides, [true; 4]);
    assert_eq!(header.stroke_defined, [true; 4]);
    assert_eq!(header.stroke_priorities, [0; 4]);
}

fn assert_cascade_explicit_cell(table: &designcraft_doc::Table) {
    let explicit = table.cell(0, 1).unwrap();
    assert_eq!(explicit.fill, "Brand");
    assert_eq!(explicit.fill_tint, 0.75);
    assert_eq!(explicit.insets, [0.0, 3.0, 4.0, 5.0]);
    assert_eq!(explicit.strokes[0].weight, 2.0, "color-only override inherits weight");
    assert_eq!(explicit.strokes[0].color, designcraft_color::swatch::NONE);
    assert_eq!(explicit.strokes[3].weight, 5.0);
    assert_eq!(explicit.strokes[3].tint, 0.3);
}

fn assert_cascade_local_cell(table: &designcraft_doc::Table) {
    let local = table.cell(0, 2).unwrap();
    assert_eq!(local.fill, designcraft_color::swatch::NONE);
    assert_eq!(local.fill_tint, 0.0);
    assert_eq!(local.insets[1], 0.0);
    assert_eq!(local.vj, designcraft_doc::VerticalJustification::Bottom);
    assert_eq!(local.strokes[0].weight, 0.0);
    assert_eq!(local.strokes[3].color, designcraft_color::swatch::NONE);
    assert_eq!(local.stroke_priorities, [0, 0, 0, 7]);
    assert_eq!(local.text.paras[0].style, st::BASIC_PARAGRAPH, "explicit paragraph style wins");
}

fn assert_cascade_body_cells(table: &designcraft_doc::Table) {
    assert_eq!(table.cell(1, 0).unwrap().fill, designcraft_color::swatch::BLACK);
    assert_eq!(table.cell(1, 0).unwrap().strokes[1].weight, 0.0);
    assert_eq!(table.cell(1, 1).unwrap().fill_tint, 0.5);
    assert_eq!(table.cell(1, 2).unwrap().fill, "Brand");
}

fn assert_cascade_round_trip(d: &Document, table: &designcraft_doc::Table) {
    let back = import_idml(&export_idml(d)).unwrap();
    let roundtrip = first_table(&back);
    for (before, after) in table.cells.iter().zip(&roundtrip.cells) {
        assert_eq!(after.strokes, before.strokes);
        assert_eq!(after.border_overrides, before.border_overrides);
        assert_eq!(after.stroke_priorities, before.stroke_priorities);
        assert_eq!(after.style, before.style);
        assert_eq!(after.fill, before.fill);
        assert_eq!(after.insets, before.insets);
    }
    for i in 0..4 {
        assert_eq!(roundtrip.options.border_for(i), table.options.border_for(i));
    }
    let style = back.styles.cell.iter().find(|s| s.name == "Explicit").unwrap();
    assert_eq!(style.strokes[0].weight, None, "style export keeps absence distinct from zero");
    assert_eq!(style.strokes[0].color.as_deref(), Some(designcraft_color::swatch::NONE));
    assert_eq!(back.styles.table.iter().find(|s| s.name == "Table").unwrap().based_on.as_deref(), Some("BaseTable"));
}

#[test]
fn table_style_same_as_body_flags_and_editable_basic_table_are_inherited() {
    let styles = CASCADE_STYLES.replace(
        "Name=\"Table\" SpaceBefore",
        "Name=\"Table\" HeaderRegionSameAsBodyRegion=\"true\" LeftColumnRegionSameAsBodyRegion=\"true\" SpaceBefore",
    );
    let story = CASCADE_STORY.replace("AppliedTableStyle=\"ts-child\"", "AppliedTableStyle=\"TableStyle/$ID/[Basic Table]\"");
    let d = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    let table = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert!(table.style.is_empty());
    assert_eq!(table.options.space_after, 17.0);
    assert_eq!(table.cell(0, 0).unwrap().fill, "Brand");
    assert_eq!(table.cell(0, 0).unwrap().strokes[2].weight, 4.0);
    assert_eq!(table.cell(1, 0).unwrap().fill, "Brand");
    assert_eq!(table.cell(1, 0).unwrap().strokes[1].weight, 3.0);
}

#[test]
fn table_style_cycles_and_missing_bases_terminate_without_losing_nearest_values() {
    let styles = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<RootCellStyleGroup>
<CellStyle Self="CellStyle/A" Name="A" TopEdgeStrokeWeight="0"><Properties><BasedOn type="object">CellStyle/B</BasedOn></Properties></CellStyle>
<CellStyle Self="CellStyle/B" Name="B" TopEdgeStrokeColor="Color/Brand"><Properties><BasedOn type="object">CellStyle/A</BasedOn></Properties></CellStyle>
<CellStyle Self="CellStyle/Missing" Name="Missing" LeftInset="0"><Properties><BasedOn type="object">CellStyle/Unknown</BasedOn></Properties></CellStyle>
</RootCellStyleGroup><RootTableStyleGroup>
<TableStyle Self="ts-child" Name="A" BodyRegionCellStyle="CellStyle/A"><Properties><BasedOn type="object">TableStyle/B</BasedOn></Properties></TableStyle>
<TableStyle Self="TableStyle/B" Name="B" SpaceAfter="20"><Properties><BasedOn type="object">ts-child</BasedOn></Properties></TableStyle>
</RootTableStyleGroup></idPkg:Styles>"#;
    let d = import_idml(&fixture_with_table_styles(styles, CASCADE_STORY)).unwrap();
    let table = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!(table.options.space_after, 20.0);
    assert_eq!(table.cell(1, 1).unwrap().strokes[0].weight, 0.0);
    assert_eq!(table.cell(1, 1).unwrap().strokes[0].color, "Brand");
    let missing = designcraft_doc::resolve_cell_style(&d.styles.cell, "Missing");
    assert_eq!(missing.inset_overrides[1], Some(0.0));
}

#[test]
fn table_local_alternating_fill_off_survives_named_style_roundtrip() {
    let styles = CASCADE_STYLES.replace(
        "Name=\"Table\" SpaceBefore",
        "Name=\"Table\" StartColumnFillCount=\"1\" EndColumnFillCount=\"1\" StartColumnFillColor=\"Color/Brand\" SpaceBefore",
    );
    let story = CASCADE_STORY.replace("HeaderRowCount=\"1\"", "HeaderRowCount=\"1\" StartRowFillCount=\"0\" StartColumnFillCount=\"0\"");
    let document = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    for document in [&document, &import_idml(&export_idml(&document)).unwrap()] {
        let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        assert!(table.options.alt_rows.is_none());
        assert!(table.options.alt_cols.is_none());
    }
}

#[test]
fn table_local_fill_counts_enable_inherited_disabled_pattern_colors() {
    let story =
        CASCADE_STORY.replace("AppliedTableStyle=\"ts-child\"", "AppliedTableStyle=\"ts-base\" StartRowFillCount=\"1\" EndRowFillCount=\"1\"");
    let document = import_idml(&fixture_with_table_styles(CASCADE_STYLES, &story)).unwrap();
    let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    let fills = table.options.alt_rows.as_ref().unwrap();
    assert_eq!((fills.first, fills.next), (1, 1));
    assert_eq!(fills.first_color, "Brand");
    assert_eq!(fills.first_tint, 0.2);
}

#[test]
fn table_absent_and_explicit_default_edges_remain_distinct_on_idml_roundtrip() {
    let story = CASCADE_STORY
        .replace("AppliedTableStyle=\"ts-child\"", "AppliedTableStyle=\"Missing\"")
        .replace("Name=\"1:1\"", "Name=\"1:1\" TopEdgeStrokeWeight=\"1\" TopEdgeStrokePriority=\"0\"");
    let document = import_idml(&fixture_with_table_styles(STYLES, &story)).unwrap();
    for document in [&document, &import_idml(&export_idml(&document)).unwrap()] {
        let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        assert_eq!(table.cell(1, 0).unwrap().stroke_defined, [false; 4]);
        assert_eq!(table.cell(1, 1).unwrap().stroke_defined, [true, false, false, false]);
        assert_eq!(table.cell(1, 1).unwrap().border_overrides, [false; 4]);
        assert_eq!(table.cell(1, 1).unwrap().stroke_priorities, [0; 4]);
    }
}

#[test]
fn multiline_table_and_cell_style_bases_resolve() {
    let styles = CASCADE_STYLES.replace(">cs-base</BasedOn>", ">\n  cs-base \n</BasedOn>").replace(">ts-base</BasedOn>", ">\n ts-base \n</BasedOn>");
    let document = import_idml(&fixture_with_table_styles(&styles, CASCADE_STORY)).unwrap();
    let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!(table.cell(1, 1).unwrap().strokes[0].weight, 2.0);
    assert_eq!(table.options.border_for(0).weight, 7.0);
}

#[test]
fn legacy_native_documents_export_both_builtin_table_styles_when_missing() {
    let story = CASCADE_STORY.replace("AppliedTableStyle=\"ts-child\"", "AppliedTableStyle=\"TableStyle/$ID/[Basic Table]\"");
    let mut document = import_idml(&fixture_with_story(&story)).unwrap();
    document.styles_mut().table.clear();
    let bytes = export_idml(&document);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut styles = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("Resources/Styles.xml").unwrap(), &mut styles).unwrap();
    assert_eq!(styles.matches("Self=\"TableStyle/$ID/[Basic Table]\"").count(), 1);
    assert_eq!(styles.matches("Self=\"TableStyle/$ID/[No table style]\"").count(), 1);
    let back = import_idml(&bytes).unwrap();
    assert!(back.styles.table.iter().any(|s| s.name == designcraft_doc::BASIC_TABLE));
}

#[test]
fn hostile_table_spans_are_clamped_before_arithmetic() {
    let story = CASCADE_STORY.replace("Name=\"1:1\"", "Name=\"1:1\" RowSpan=\"inf\" ColumnSpan=\"inf\"");
    let document = import_idml(&fixture_with_table_styles(CASCADE_STYLES, &story)).unwrap();
    document.check().unwrap();
    let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!(table.cell(1, 1).unwrap().row_span, 1);
    assert_eq!(table.cell(1, 1).unwrap().col_span, 2);
}

/// Spans are read as numbers: a fraction rounds down, a span past the table (even one too large for
/// 32 bits) reaches its edge, and anything under 1 or not a number spans one cell.
#[test]
fn numeric_table_spans_round_down_and_stop_at_the_table_edge() {
    for (raw, rows, cols) in
        [("1.5", 1, 1), ("2.5", 2, 2), ("4000000000", 2, 3), ("1e300", 2, 3), ("0", 1, 1), ("-3", 1, 1), ("NaN", 1, 1), ("x", 1, 1)]
    {
        let story = CASCADE_STORY.replace("Name=\"0:0\"", &format!("Name=\"0:0\" RowSpan=\"{raw}\" ColumnSpan=\"{raw}\""));
        let document = import_idml(&fixture_with_table_styles(CASCADE_STYLES, &story)).unwrap();
        document.check().unwrap();
        let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        let cell = table.cell(0, 0).unwrap();
        assert_eq!((cell.row_span, cell.col_span), (rows, cols), "{raw}");
    }
}

#[test]
fn signed_idml_edge_priorities_roundtrip_without_clamping() {
    let story = CASCADE_STORY.replace(
        "Name=\"1:1\"",
        "Name=\"1:1\" TopEdgeStrokePriority=\"-5\" LeftEdgeStrokePriority=\"-2147483648\" RightEdgeStrokePriority=\"2147483647\"",
    );
    let document = import_idml(&fixture_with_table_styles(CASCADE_STYLES, &story)).unwrap();
    for document in [&document, &import_idml(&export_idml(&document)).unwrap()] {
        let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        assert_eq!(table.cell(1, 1).unwrap().stroke_priorities, [-5, i32::MIN, 0, i32::MAX]);
    }
}

#[test]
fn alternating_table_strokes_inherit_and_roundtrip_without_flattening_cell_edges() {
    let styles = CASCADE_STYLES.replace(
        "Name=\"BaseTable\"",
        "Name=\"BaseTable\" StartRowStrokeCount=\"1\" EndRowStrokeCount=\"1\" StartRowStrokeWeight=\"0\" EndRowStrokeWeight=\"0\" StartRowStrokeColor=\"Color/Paper\" EndRowStrokeColor=\"Color/Brand\" StartColumnStrokeCount=\"2\" EndColumnStrokeCount=\"1\" StartColumnStrokeWeight=\"1\" EndColumnStrokeWeight=\"2\" EndColumnLineStyle=\"StrokeStyle/$ID/Dotted\" SkipFirstAlternatingStrokeColumns=\"1\"",
    ).replace("Name=\"Table\"", "Name=\"Table\" StartRowStrokeTint=\"25\"");
    let story = CASCADE_STORY.replace("HeaderRowCount=\"1\"", "HeaderRowCount=\"1\" EndRowStrokeColor=\"Swatch/None\"");
    let document = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    let before = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    let row = before.options.row_strokes.as_ref().unwrap();
    assert_eq!((row.first, row.next), (1, 1));
    assert_eq!(row.first_stroke.tint, 0.25);
    assert_eq!(row.first_stroke.color, designcraft_color::swatch::PAPER);
    assert_eq!(row.next_stroke.color, designcraft_color::swatch::NONE);
    assert!(!row.stroke_for(0, 2).unwrap().is_visible() && !row.stroke_for(1, 2).unwrap().is_visible(), "both runs import as invisible strokes");
    let column = before.options.column_strokes.as_ref().unwrap();
    assert_eq!((column.first, column.next, column.skip_first), (2, 1, 1));
    assert_eq!(column.next_stroke.kind, designcraft_doc::StrokeType::Dotted);
    assert!(column.stroke_for(0, 4).is_none() && column.stroke_for(3, 4).is_some(), "the skipped first column line is left to the cells");
    assert_eq!(before.cell(0, 0).unwrap().strokes[2].weight, 6.0, "cell styles remain higher-precedence edges");
    let back = import_idml(&export_idml(&document)).unwrap();
    let after = back.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!(after.options.row_strokes, before.options.row_strokes);
    assert_eq!(after.options.column_strokes, before.options.column_strokes);
    let style = back.styles.table.iter().find(|s| s.name == "Table").unwrap();
    assert_eq!(style.row_strokes.first_stroke.weight, None);
    assert_eq!(style.row_strokes.first_stroke.tint, Some(0.25));
}

#[test]
fn alternating_table_strokes_local_off_overrides_named_style_on_roundtrip() {
    let styles = CASCADE_STYLES.replace(
        "Name=\"Table\"",
        "Name=\"Table\" StartRowStrokeCount=\"1\" EndRowStrokeCount=\"1\" StartColumnStrokeCount=\"1\" EndColumnStrokeCount=\"1\"",
    );
    let story = CASCADE_STORY.replace(
        "HeaderRowCount=\"1\"",
        "HeaderRowCount=\"1\" StartRowStrokeCount=\"0\" EndRowStrokeCount=\"0\" StartRowStrokeWeight=\"4\" EndRowStrokeColor=\"Color/Brand\" StartColumnStrokeCount=\"0\" EndColumnStrokeCount=\"0\" SkipFirstAlternatingStrokeColumns=\"3\" EndColumnLineStyle=\"StrokeStyle/$ID/Dotted\"",
    );
    let document = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    for document in [&document, &import_idml(&export_idml(&document)).unwrap()] {
        let table = document.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        let row = table.options.row_strokes.as_ref().unwrap();
        let column = table.options.column_strokes.as_ref().unwrap();
        assert_eq!((row.first, row.next, column.first, column.next), (0, 0, 0, 0));
        assert!(row.stroke_for(0, 4).is_none() && column.stroke_for(3, 4).is_none(), "zero-count patterns govern no line");
        assert_eq!(row.first_stroke.weight, 4.0);
        assert_eq!(row.next_stroke.color, "Brand");
        assert_eq!(column.skip_first, 3);
        assert_eq!(column.next_stroke.kind, designcraft_doc::StrokeType::Dotted);
    }
}

#[test]
fn complete_uniform_native_style_fields_keep_legacy_identity_on_idml_roundtrip() {
    let mut document = import_idml(&fixture()).unwrap();
    let stroke = designcraft_doc::CellStroke { weight: 3.0, tint: 0.5, ..Default::default() };
    document.styles_mut().cell.push(designcraft_doc::CellStyle {
        name: "Uniform".into(),
        insets: Some([5.0; 4]),
        stroke: Some(stroke.clone()),
        ..Default::default()
    });
    document.styles_mut().table.push(designcraft_doc::TableStyle { name: "Uniform".into(), border: Some(stroke.clone()), ..Default::default() });
    let back = import_idml(&export_idml(&document)).unwrap();
    let cell = back.styles.cell.iter().find(|s| s.name == "Uniform").unwrap();
    assert_eq!(cell.insets, Some([5.0; 4]));
    assert_eq!(cell.stroke.as_ref(), Some(&stroke));
    assert!(cell.strokes.iter().all(designcraft_doc::CellStrokeAttrs::is_empty));
    let table = back.styles.table.iter().find(|s| s.name == "Uniform").unwrap();
    assert_eq!(table.border.as_ref(), Some(&stroke));
    assert!(table.borders.iter().all(designcraft_doc::CellStrokeAttrs::is_empty));
}

/// Cell style edges, table style borders and table style alternating strokes keep their overprint flags.
#[test]
fn style_stroke_overprints_round_trip() {
    use designcraft_doc::CellStrokeAttrs;
    let mut document = import_idml(&fixture()).unwrap();
    let mut cell = designcraft_doc::CellStyle { name: "EdgeOverprint".into(), ..Default::default() };
    cell.strokes[0] = CellStrokeAttrs { weight: Some(2.0), overprint: Some(true), ..Default::default() };
    document.styles_mut().cell.push(cell);
    let mut table = designcraft_doc::TableStyle { name: "BorderOverprint".into(), ..Default::default() };
    table.borders[3] = CellStrokeAttrs { weight: Some(1.0), gap_overprint: Some(true), ..Default::default() };
    table.row_strokes.first = Some(1);
    table.row_strokes.first_stroke = CellStrokeAttrs { weight: Some(1.0), overprint: Some(true), ..Default::default() };
    document.styles_mut().table.push(table);
    let back = import_idml(&export_idml(&document)).unwrap();
    let cell = back.styles.cell.iter().find(|s| s.name == "EdgeOverprint").unwrap();
    assert_eq!((cell.strokes[0].overprint, cell.strokes[1].overprint), (Some(true), None));
    let table = back.styles.table.iter().find(|s| s.name == "BorderOverprint").unwrap();
    assert_eq!((table.borders[3].gap_overprint, table.borders[0].gap_overprint), (Some(true), None));
    assert_eq!((table.row_strokes.first_stroke.overprint, table.column_strokes.first_stroke.overprint), (Some(true), None));
}

/// A style's own uniform stroke with overprint off still turns off an overprint its parent sets, when one side
/// differs so import can't rebuild the uniform stroke.
#[test]
fn uniform_stroke_overprint_off_overrides_the_parent_style() {
    use designcraft_doc::{CellStroke, CellStrokeAttrs};
    let mut document = import_idml(&fixture()).unwrap();
    let on = CellStrokeAttrs { weight: Some(1.0), overprint: Some(true), gap_overprint: Some(true), ..Default::default() };
    let thick = CellStrokeAttrs { weight: Some(4.0), ..Default::default() };
    let mut parent = designcraft_doc::CellStyle { name: "OverprintParent".into(), ..Default::default() };
    parent.strokes[2] = on.clone();
    let mut child = designcraft_doc::CellStyle {
        name: "OverprintChild".into(),
        based_on: Some("OverprintParent".into()),
        stroke: Some(CellStroke::default()),
        ..Default::default()
    };
    child.strokes[0] = thick.clone();
    document.styles_mut().cell.extend([parent, child]);
    let mut parent = designcraft_doc::TableStyle { name: "BorderParent".into(), ..Default::default() };
    parent.borders[2] = on;
    let mut child = designcraft_doc::TableStyle {
        name: "BorderChild".into(),
        based_on: Some("BorderParent".into()),
        border: Some(CellStroke::default()),
        ..Default::default()
    };
    child.borders[0] = thick;
    document.styles_mut().table.extend([parent, child]);
    let back = import_idml(&export_idml(&document)).unwrap();
    let cell = designcraft_doc::resolve_cell_style(&back.styles.cell, "OverprintChild");
    assert_eq!((cell.strokes[2].overprint, cell.strokes[2].gap_overprint), (Some(false), Some(false)));
    let table = back.styles.resolve_table_style("BorderChild");
    assert_eq!((table.borders[2].overprint, table.borders[2].gap_overprint), (Some(false), Some(false)));
}

/// A cell's own edge with overprint off keeps it off after a round trip, though its cell style turns it on.
#[test]
fn a_cell_edge_s_overprint_off_overrides_its_cell_style() {
    use designcraft_doc::{CellStroke, CellStrokeAttrs};
    let mut d = Document::new(&NewDocument::default());
    let mut style = designcraft_doc::CellStyle { name: "Overprinting".into(), ..Default::default() };
    style.strokes[0] = CellStrokeAttrs { weight: Some(2.0), overprint: Some(true), gap_overprint: Some(true), ..Default::default() };
    d.styles_mut().cell.push(style);
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 200.0);
    let c = t.cell_mut(0, 0).unwrap();
    c.set_style("Overprinting", true);
    c.strokes[0] = CellStroke { weight: 2.0, ..Default::default() };
    c.stroke_defined[0] = true;
    d.story_mut(sid).unwrap().insert_table(0, t);
    let back = import_idml(&export_idml(&d)).unwrap();
    let cell = back.stories.values().flat_map(|s| s.tables.values()).next().unwrap().cell(0, 0).unwrap().clone();
    assert_eq!(cell.style, "Overprinting", "the cell keeps its style");
    assert!(!cell.strokes[0].overprint && !cell.strokes[0].gap_overprint, "{:?}", cell.strokes[0]);
}

#[test]
fn table_style_row_fills_overlay_legacy_alt_rows_on_idml_roundtrip() {
    let mut document = import_idml(&fixture()).unwrap();
    document.styles_mut().table.push(designcraft_doc::TableStyle {
        name: "RowFillsOverlay".into(),
        alt_rows: Some(designcraft_doc::AltFills {
            first: 2,
            first_color: designcraft_color::swatch::PAPER.into(),
            first_tint: 0.25,
            next: 3,
            next_color: designcraft_color::swatch::BLACK.into(),
            next_tint: 0.5,
            skip_first: 0,
            skip_last: 0,
        }),
        row_fills: designcraft_doc::AltFillsAttrs {
            first: Some(0),
            first_color: Some(designcraft_color::swatch::BLACK.into()),
            first_tint: Some(0.8),
            next: Some(1),
            next_color: Some(designcraft_color::swatch::PAPER.into()),
            next_tint: Some(0.1),
            skip_first: Some(1),
            skip_last: Some(2),
        },
        ..Default::default()
    });
    let back = import_idml(&export_idml(&document)).unwrap();
    let table = back.styles.table.iter().find(|s| s.name == "RowFillsOverlay").unwrap();
    assert_eq!(table.row_fills.first, Some(0));
    assert_eq!(table.row_fills.first_color.as_deref(), Some(designcraft_color::swatch::BLACK));
    assert!((table.row_fills.first_tint.unwrap() - 0.8).abs() < 1e-4);
    assert_eq!(table.row_fills.next, Some(1));
    assert_eq!(table.row_fills.next_color.as_deref(), Some(designcraft_color::swatch::PAPER));
    assert!((table.row_fills.next_tint.unwrap() - 0.1).abs() < 1e-4);
    assert_eq!(table.row_fills.skip_first, Some(1));
    assert_eq!(table.row_fills.skip_last, Some(2));
}

#[test]
fn split_columns_import_and_round_trip() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" SpanColumnType="SplitColumns" SplitColumnInsideGutter="27" SplitColumnOutsideGutter="4.5">
        <Properties><SpanSplitColumnCount type="short">3</SpanSplitColumnCount></Properties>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Split list</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    let para = |d: &Document| d.stories.values().find(|s| s.text.contains("Split list")).unwrap().paras[0].para.clone();
    let a = para(&doc);
    assert_eq!(a.span_columns, Some(designcraft_doc::SpanColumns::Split(3)));
    assert_eq!(a.split_inside_gutter, Some(27.0));
    assert_eq!(a.split_outside_gutter, Some(4.5));
    let b = para(&import_idml(&export_idml(&doc)).unwrap());
    assert_eq!((b.span_columns, b.split_inside_gutter, b.split_outside_gutter), (a.span_columns, a.split_inside_gutter, a.split_outside_gutter));
}

#[test]
fn paragraph_border_shading_span_and_list_options_import_and_round_trip() {
    use designcraft_doc::{BoxBottom, BoxTop, BoxWidth, Cap, Join, ListAlign, StrokeType};
    use designcraft_geom::corners::{Corner, CornerShape};
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" ParagraphBorderOn="true"
        ParagraphBorderStrokeEndCap="RoundEndCap" ParagraphBorderStrokeEndJoin="BevelEndJoin"
        ParagraphBorderTopLeftCornerOption="RoundedCorner" ParagraphBorderTopLeftCornerRadius="6"
        ParagraphBorderTopRightCornerOption="BevelCorner" ParagraphBorderTopRightCornerRadius="4"
        ParagraphBorderBottomRightCornerOption="None" ParagraphBorderBottomRightCornerRadius="12"
        ParagraphBorderBottomLeftCornerOption="InsetCorner" ParagraphBorderBottomLeftCornerRadius="3"
        ParagraphBorderWidth="TextWidth" ParagraphBorderTopOrigin="EmBoxTopOrigin" ParagraphBorderBottomOrigin="EmBoxBottomOrigin"
        ParagraphBorderDisplayIfSplits="true" MergeConsecutiveParaBorders="false" ParagraphBorderGapTint="50"
        ParagraphShadingOn="true" ParagraphShadingTopLeftCornerOption="RoundedCorner" ParagraphShadingTopLeftCornerRadius="8"
        ParagraphShadingTopRightCornerOption="RoundedCorner" ParagraphShadingTopRightCornerRadius="8"
        ParagraphShadingWidth="TextWidth" ParagraphShadingTopOrigin="BaselineTopOrigin" ParagraphShadingBottomOrigin="BaselineBottomOrigin"
        ParagraphShadingClipToFrame="true" ParagraphShadingSuppressPrinting="true"
        SpanColumnType="SpanColumns" SpanColumnMinSpaceBefore="6" SpanColumnMinSpaceAfter="9"
        BulletsAndNumberingListType="NumberedList" NumberingLevel="2" NumberingAlignment="RightAlign" BulletsAlignment="CenterAlign"
        NumberingApplyRestartPolicy="false">
        <Properties>
          <ParagraphBorderType type="object">StrokeStyle/$ID/Dashed</ParagraphBorderType>
          <ParagraphBorderGapColor type="object">Swatch/None</ParagraphBorderGapColor>
          <SpanSplitColumnCount type="enumeration">All</SpanSplitColumnCount>
          <NumberingRestartPolicies RestartPolicy="SpecificPreviousLevel" LowerLevel="1" UpperLevel="1"/>
          <BulletsFont type="string">Courier New</BulletsFont>
          <BulletsFontStyle type="string">Bold</BulletsFontStyle>
        </Properties>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Boxed</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    let para = |d: &Document| d.stories.values().find(|s| s.text.contains("Boxed")).unwrap().paras[0].para.clone();
    let a = para(&doc);
    let corner = |shape, size| Corner { shape, size };
    assert_eq!(a.border_type, Some(StrokeType::Dashed { pattern: vec![] }));
    assert_eq!((a.border_cap, a.border_join), (Some(Cap::Round), Some(Join::Bevel)));
    assert_eq!(
        a.border_corners,
        Some([corner(CornerShape::Rounded, 6.0), corner(CornerShape::Bevel, 4.0), corner(CornerShape::None, 12.0), corner(CornerShape::Inset, 3.0)])
    );
    assert_eq!((a.border_width, a.border_top, a.border_bottom), (Some(BoxWidth::Text), Some(BoxTop::EmBox), Some(BoxBottom::EmBox)));
    assert_eq!((a.border_display_if_splits, a.border_merge, a.border_gap_tint), (Some(true), Some(false), Some(0.5)));
    assert!(a.border_gap_color.is_some());
    assert_eq!(a.shading_corners.map(|c| c[1]), Some(corner(CornerShape::Rounded, 8.0)));
    assert_eq!((a.shading_width, a.shading_top, a.shading_bottom), (Some(BoxWidth::Text), Some(BoxTop::Baseline), Some(BoxBottom::Baseline)));
    assert_eq!((a.shading_clip, a.shading_nonprinting), (Some(true), Some(true)));
    assert_eq!((a.span_space_before, a.span_space_after), (Some(6.0), Some(9.0)));
    assert_eq!((a.list_level, a.number_align, a.bullet_align), (Some(2), Some(ListAlign::Right), Some(ListAlign::Center)));
    assert_eq!((a.restart_numbers, a.restart_after_level), (Some(false), Some(1)));
    assert_eq!((a.bullet_font.as_deref(), a.bullet_font_style.as_deref()), (Some("Courier New"), Some("Bold")));
    let b = para(&import_idml(&export_idml(&doc)).unwrap());
    let pick = |p: &designcraft_doc::ParaAttrs| {
        let border = (&p.border_type, p.border_cap, p.border_join, p.border_corners, p.border_width, p.border_top, p.border_bottom);
        let more = (p.border_display_if_splits, p.border_merge, &p.border_gap_color, p.border_gap_tint);
        let shading = (p.shading_corners, p.shading_width, p.shading_top, p.shading_bottom, p.shading_clip, p.shading_nonprinting);
        let list = (p.span_space_before, p.span_space_after, p.list_level, p.number_align, p.bullet_align, p.restart_numbers);
        format!("{:?}", (border, more, shading, list, p.restart_after_level, &p.bullet_font, &p.bullet_font_style))
    };
    assert_eq!(pick(&b), pick(&a), "the attributes survive export and import");
}

#[test]
fn list_numbering_format_expression_and_bullet_import_and_round_trip() {
    let styles = STYLES.replace(
        "    </ParagraphStyleGroup>",
        r#"      <ParagraphStyle Self="ParagraphStyle/Text%3aHead" Name="Text:Head" BulletsAndNumberingListType="NumberedList" NumberingExpression="^#.^t">
        <Properties><NumberingFormat type="string">A, B, C, D...</NumberingFormat></Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Text%3aTable" Name="Text:Table" BulletsAndNumberingListType="NumberedList" NumberingExpression="Tabel ^#^t">
        <Properties><NumberingFormat type="string">001, 002, 003...</NumberingFormat></Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Text%3aKanji" Name="Text:Kanji" BulletsAndNumberingListType="NumberedList">
        <Properties><NumberingFormat type="string">一, 二, 三, 四...</NumberingFormat></Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Text%3aPoint" Name="Text:Point" BulletsAndNumberingListType="BulletList" BulletsTextAfter="^&gt;">
        <Properties><BulletChar BulletCharacterType="UnicodeOnly" BulletCharacterValue="9632"/></Properties>
      </ParagraphStyle>
    </ParagraphStyleGroup>"#,
    );
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let check = |d: &Document| {
        let (head, _) = d.styles.resolve_para_style("Text/Head");
        assert_eq!(head.number_style, designcraft_doc::NumberStyle::UpperLetters);
        assert_eq!(head.number_label(2), "B.\t");
        let (table, _) = d.styles.resolve_para_style("Text/Table");
        assert_eq!(table.number_label(7), "Tabel 007\t");
        let (kanji, _) = d.styles.resolve_para_style("Text/Kanji");
        assert_eq!(kanji.number_style, designcraft_doc::NumberStyle::Kanji);
        let (point, _) = d.styles.resolve_para_style("Text/Point");
        assert_eq!(point.bullet_label(), "\u{25A0}\u{2002}");
    };
    let d = import_idml(&bytes).unwrap();
    check(&d);
    check(&import_idml(&export_idml(&d)).unwrap());
}

/// A bullet InDesign stores as a glyph of a symbol font (`GlyphWithFont`, a Webdings arrow) is
/// the character that draws that glyph; without the font it is not left as `•` in a font that
/// has no `•`, an empty box (#2620).
#[test]
fn glyph_with_font_bullet_maps_to_its_character_or_falls_back_to_the_text_font() {
    let styles = STYLES.replace(
        "    </ParagraphStyleGroup>",
        r#"      <ParagraphStyle Self="ParagraphStyle/Arrow" Name="Arrow" BulletsAndNumberingListType="BulletList">
        <Properties>
          <BulletChar BulletCharacterType="GlyphWithFont" BulletCharacterValue="23"/>
          <BulletsFont type="string">$ID/Webdings</BulletsFont>
          <BulletsFontStyle type="string">Regular</BulletsFontStyle>
        </Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Arrow2" Name="Arrow2">
        <Properties>
          <BasedOn type="object">ParagraphStyle/Arrow</BasedOn>
          <BulletChar BulletCharacterType="GlyphWithFont" BulletCharacterValue="24"/>
        </Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Arrow3" Name="Arrow3">
        <Properties>
          <BasedOn type="object">ParagraphStyle/Arrow</BasedOn>
          <BulletsFont type="string">Arial</BulletsFont>
        </Properties>
      </ParagraphStyle>
    </ParagraphStyleGroup>"#,
    );
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let bullet = |d: &Document, name: &str| {
        let (p, _) = d.styles.resolve_para_style(name);
        (p.bullet_char, p.bullet_font, p.bullet_font_style)
    };
    let webdings = |c: &str| (c.to_string(), "Webdings".to_string(), "Regular".to_string());

    // Webdings available: glyph 23 is drawn by `4`. The base names it as InDesign can, with
    // its `$ID/` prefix, which Arrow2 inherits.
    let asked = std::cell::RefCell::new(Vec::new());
    let fonts = |family: &str, style: &str, gid: u32| {
        asked.borrow_mut().push((family.to_string(), style.to_string(), gid));
        match (family, gid) {
            ("Webdings", 23) => Some('4'),
            ("Webdings", 24) => Some('5'),
            ("Arial", 23) => Some('x'),
            _ => None,
        }
    };
    let r = crate::import_idml_report_with_fonts(&bytes, &|_| None, &std::collections::HashMap::new(), &fonts).unwrap();
    assert_eq!(bullet(&r.document, "Arrow"), webdings("4"));
    // A style that names no bullet font inherits the font; its own glyph is drawn in it.
    assert_eq!(bullet(&r.document, "Arrow2"), webdings("5"));
    // A style that names a bullet font but no bullet character inherits the glyph, and InDesign
    // draws that glyph in the font this style names.
    assert_eq!(bullet(&r.document, "Arrow3"), ("x".to_string(), "Arial".to_string(), "Regular".to_string()));
    assert_eq!(
        asked.borrow().as_slice(),
        [
            ("Webdings".to_string(), "Regular".to_string(), 23),
            ("Webdings".to_string(), "Regular".to_string(), 24),
            ("Arial".to_string(), "Regular".to_string(), 23)
        ],
        "each glyph is asked once"
    );
    assert!(!r.warnings.iter().any(|w| w.contains("bullet")), "{:?}", r.warnings);

    // No font of the file is available: `•` in the text font, and the report says so once.
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    let text_font = ("\u{2022}".to_string(), String::new(), String::new());
    assert_eq!(bullet(&r.document, "Arrow"), text_font);
    assert_eq!(bullet(&r.document, "Arrow2"), text_font);
    assert_eq!(bullet(&r.document, "Arrow3"), text_font);
    let warned: Vec<&String> = r.warnings.iter().filter(|w| w.contains("bullet glyph 23 of Webdings Regular")).collect();
    assert_eq!(warned.len(), 1, "{:?}", r.warnings);
    let warned: Vec<&String> = r.warnings.iter().filter(|w| w.contains("bullet glyph 23 of Arial Regular")).collect();
    assert_eq!(warned.len(), 1, "{:?}", r.warnings);

    // Only the derived style's glyph is found: the base style falls back to the text font, but
    // the derived one is drawn in the font its glyph was found in.
    let only_second = |_: &str, _: &str, gid: u32| (gid == 24).then_some('5');
    let r = crate::import_idml_report_with_fonts(&bytes, &|_| None, &std::collections::HashMap::new(), &only_second).unwrap();
    assert_eq!(bullet(&r.document, "Arrow"), text_font);
    assert_eq!(bullet(&r.document, "Arrow2"), webdings("5"));
    assert_eq!(bullet(&r.document, "Arrow3"), text_font);
}

/// A style based on a glyph bullet whose own bullet is Unicode keeps the bullet font it inherits,
/// even when the base's glyph can't be read and the base falls back to the text font. A glyph
/// bullet whose font is the text font (`$ID/`) becomes `•` with a warning, not the base's
/// character in the text font. The warnings are also kept per style (#2620).
#[test]
fn styles_based_on_a_glyph_bullet_keep_their_own_bullet_and_font() {
    let styles = STYLES.replace(
        "    </ParagraphStyleGroup>",
        r#"      <ParagraphStyle Self="ParagraphStyle/Arrow" Name="Arrow" BulletsAndNumberingListType="BulletList">
        <Properties>
          <BulletChar BulletCharacterType="GlyphWithFont" BulletCharacterValue="23"/>
          <BulletsFont type="string">Webdings</BulletsFont>
          <BulletsFontStyle type="string">Regular</BulletsFontStyle>
        </Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Dingbat" Name="Dingbat">
        <Properties>
          <BasedOn type="object">ParagraphStyle/Arrow</BasedOn>
          <BulletChar BulletCharacterType="UnicodeOnly" BulletCharacterValue="56"/>
        </Properties>
      </ParagraphStyle>
      <ParagraphStyle Self="ParagraphStyle/Plain" Name="Plain">
        <Properties>
          <BasedOn type="object">ParagraphStyle/Arrow</BasedOn>
          <BulletChar BulletCharacterType="GlyphWithFont" BulletCharacterValue="24"/>
          <BulletsFont type="string">$ID/</BulletsFont>
        </Properties>
      </ParagraphStyle>
    </ParagraphStyleGroup>"#,
    );
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let bullet = |d: &Document, name: &str| {
        let (p, _) = d.styles.resolve_para_style(name);
        (p.bullet_char, p.bullet_font, p.bullet_font_style)
    };
    let text_font = ("\u{2022}".to_string(), String::new(), String::new());
    let dingbat = ("8".to_string(), "Webdings".to_string(), "Regular".to_string());

    // Webdings available: the base resolves, the Unicode bullet is drawn in Webdings, and the
    // glyph whose font is the text font is not the base's `4`.
    let fonts = |family: &str, _: &str, gid: u32| (family == "Webdings" && gid == 23).then_some('4');
    let r = crate::import_idml_report_with_fonts(&bytes, &|_| None, &std::collections::HashMap::new(), &fonts).unwrap();
    assert_eq!(bullet(&r.document, "Dingbat"), dingbat);
    assert_eq!(bullet(&r.document, "Plain"), text_font);
    assert!(r.warnings.iter().any(|w| w.contains("bullet glyph 24")), "{:?}", r.warnings);
    assert!(r.style_warnings.contains_key("Plain") && !r.style_warnings.contains_key("Arrow"), "{:?}", r.style_warnings);

    // No fonts: the base falls back to the text font, the Unicode bullet based on it does not.
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    assert_eq!(bullet(&r.document, "Arrow"), text_font);
    assert_eq!(bullet(&r.document, "Dingbat"), dingbat);
    assert!(r.style_warnings.contains_key("Arrow") && !r.style_warnings.contains_key("Dingbat"), "{:?}", r.style_warnings);
}

/// The items of a group, and those pasted into a frame, carry no ItemLayer in IDML: they sit on
/// the group's or the frame's layer, not on the front layer (which may be hidden or locked and
/// took their wrap and editing with it).
#[test]
fn group_children_sit_on_the_groups_layer() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
      <Layer Self="L1" Name="Background"/>
      <Layer Self="L2" Name="Hidden" Visible="false" Locked="true"/>
      <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let rect = |me: &str| {
        format!(
            r#"<Rectangle Self="{me}"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties></Rectangle>"#
        )
    };
    let spread = format!(
        r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Spread Self="s">
        <Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/>
        <Group Self="g" ItemLayer="L1" ItemTransform="1 0 0 1 0 0">{}<Group Self="g2" ItemTransform="1 0 0 1 0 0">{}</Group></Group>
        {}
        </Spread></idPkg:Spread>"#,
        rect("a"),
        rect("b"),
        // A frame with an item pasted into it.
        rect("f").replace(r#"Self="f""#, r#"Self="f" ItemLayer="L1""#).replace("</Rectangle>", &format!("{}</Rectangle>", rect("c")))
    );
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", &spread)])).unwrap();
    let background = d.layers.iter().find(|l| l.name == "Background").unwrap().id;
    let items = &d.spreads[0].items;
    assert!(items.len() == 2 && items[1].shape == Shape::Rectangle && items[1].has_nested_items(), "{items:?}");
    let mut layers = Vec::new();
    for it in items {
        it.walk(&mut |i| layers.push(i.layer));
    }
    assert_eq!(layers.len(), 6);
    assert!(layers.iter().all(|l| *l == background), "{layers:?}");
}

/// InDesign can write `AppliedFont` with its `$ID/` prefix (`$ID/Source Serif 4`). The text is
/// set in that family instead of counting as a missing font drawn in the fallback.
#[test]
fn applied_font_with_an_id_prefix_names_the_family() {
    let styles = STYLES.replace(">Source Serif 4</AppliedFont>", ">$ID/Source Serif 4</AppliedFont>");
    let story = STORY.replace(
        r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Strong" PointSize="14">"#,
        r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Strong" PointSize="14"><Properties><AppliedFont type="string">$ID/Source Serif 4</AppliedFont></Properties>"#,
    );
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);
    let d = import_idml_with(&bytes, &|_| None).unwrap();
    let fonts: Vec<&str> = d.styles.paragraph.iter().filter_map(|s| s.chars.font_family.as_deref()).collect();
    assert!(!fonts.is_empty() && fonts.iter().all(|f| *f == "Source Serif 4"), "{fonts:?}");
    let (sid, story) = d.stories.iter().next().unwrap();
    let bold = story.runs().find(|(r, _)| story.text[r.clone()].starts_with("bold")).unwrap().1;
    assert_eq!(bold.over.font_family.as_deref(), Some("Source Serif 4"));
    // The bundled family draws the text (an unknown family would fall back to Source Sans 3).
    let cs = designcraft_compose::compose_story(&d, *sid, &Default::default());
    let first_para = story.text.find('\n').unwrap();
    let families: Vec<&str> = cs
        .frames
        .iter()
        .flat_map(|f| &f.lines)
        .flat_map(|l| &l.glyphs)
        .filter(|g| g.visible && g.len > 0 && g.byte < first_para)
        .map(|g| g.face.get().family.as_str())
        .collect();
    assert!(!families.is_empty() && families.iter().all(|f| *f == "Source Serif 4"), "{families:?}");
}

#[test]
fn list_tab_position_round_trips_as_a_tab_stop() {
    use designcraft_doc::{ListType, ParaAttrs, ParagraphStyle, TabAlign, TabStop};
    let stop = |position, align| TabStop { position, align, leader: String::new(), align_on: String::new() };
    let mut d = Document::new(&NewDocument::default());
    std::sync::Arc::make_mut(&mut d.styles).paragraph.push(ParagraphStyle {
        name: "List".into(),
        based_on: None,
        next_style: None,
        para: ParaAttrs { list_type: Some(ListType::Bullets), list_tab: Some(Some(24.0)), ..Default::default() },
        chars: CharAttrs::default(),
        shortcut: String::new(),
    });
    let local = ParaAttrs {
        list_type: Some(ListType::Bullets),
        list_tab: Some(Some(36.0)),
        tabs: Some(vec![stop(100.0, TabAlign::Right)]),
        ..Default::default()
    };
    let ended = ParaAttrs { list_type: Some(ListType::None), ..Default::default() };
    let lid = d.default_layer();
    for (i, (text, style, para)) in
        [("Local\tx", "", local), ("Styled\ty", "List", ParaAttrs::default()), ("Ended\tz", "List", ended)].into_iter().enumerate()
    {
        let pf = ParaFormat { style: if style.is_empty() { ParaFormat::default().style } else { style.into() }, para, ..Default::default() };
        let y = 40.0 + 100.0 * i as f64;
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, y, 300.0, y + 80.0), lid, text, pf).unwrap();
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    let tabs = |prefix: &str| {
        let s = back.stories.values().find(|s| s.text.starts_with(prefix)).unwrap();
        back.styles.resolve_para(&s.paras[0]).0.tabs
    };
    assert_eq!(tabs("Local"), vec![stop(36.0, TabAlign::Left), stop(100.0, TabAlign::Right)]);
    assert_eq!(tabs("Styled"), vec![stop(24.0, TabAlign::Left)]);
    assert_eq!(tabs("Ended"), vec![], "a paragraph that ends the list has no list tab stop");
}

#[test]
fn round_trips_the_zero_point_and_ruler_origin() {
    let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
    d.settings.zero_point = [36.0, 18.5];
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.settings.zero_point, [36.0, 18.5]);
    for origin in [designcraft_doc::RulerOrigin::Page, designcraft_doc::RulerOrigin::Spine, designcraft_doc::RulerOrigin::Spread] {
        d.settings.ruler_origin = origin;
        assert_eq!(import_idml(&export_idml(&d)).unwrap().settings.ruler_origin, origin);
    }
    // A hostile ZeroPoint lands on the pasteboard; a malformed one is ignored.
    let fixture = |zp: &str| {
        let designmap = format!(
            r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d" ZeroPoint="{zp}">
              <idPkg:Spread src="Spreads/Spread_s.xml"/>
            </Document>"#
        );
        let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
              <Spread Self="s"><Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/></Spread>
            </idPkg:Spread>"#;
        import_idml(&zip_files(&[("designmap.xml", &designmap), ("Spreads/Spread_s.xml", spread)])).unwrap()
    };
    let [x, y] = fixture("1e300 -1e300").settings.zero_point;
    assert!(x.is_finite() && y.is_finite() && x < 1e4 && y > -1e4, "{x} {y}");
    assert_eq!(fixture("12").settings.zero_point, [0.0, 0.0]);
    assert_eq!(fixture("NaN 4").settings.zero_point, [0.0, 0.0]);
}

/// Q is `Q` in IDML, as InDesign writes it (`U` is another unit). Units DesignCraft lacks are
/// read as points, and the import report says so.
#[test]
fn ruler_units_in_q_and_ha_round_trip_and_unknown_units_are_reported() {
    use designcraft_geom::Unit;
    let mut d = Document::new(&NewDocument::default());
    for (h, v) in [(Unit::Q, Unit::Ha), (Unit::Ha, Unit::Q), (Unit::Millimeters, Unit::Points)] {
        (d.settings.horizontal_units, d.settings.vertical_units) = (h, v);
        let bytes = export_idml(&d);
        let back = import_idml(&bytes).unwrap();
        assert_eq!((back.settings.horizontal_units, back.settings.vertical_units), (h, v));
    }
    d.settings.horizontal_units = Unit::Q;
    let prefs = zip_text(&export_idml(&d), "Resources/Preferences.xml");
    assert!(prefs.contains(r#"HorizontalMeasurementUnits="Q""#), "{prefs}");

    let prefs =
        PREFS.replace("<MarginPreference", r#"<ViewPreference HorizontalMeasurementUnits="U" VerticalMeasurementUnits="Q"/><MarginPreference"#);
    let zip = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", &prefs),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let r = import_idml_report(&zip, &|_| None).unwrap();
    assert_eq!((r.document.settings.horizontal_units, r.document.settings.vertical_units), (Unit::Points, Unit::Q));
    assert!(r.warnings.iter().any(|w| w.contains("horizontal ruler units `U`")), "{:?}", r.warnings);
}

#[test]
fn round_trips_shuffle_and_hidden_spreads() {
    use std::sync::Arc;

    let mut d = Document::new(&NewDocument { pages: 5, ..Default::default() });
    d.settings.shuffle_pages = false;
    Arc::make_mut(&mut d.spreads[1]).allow_shuffle = false;
    Arc::make_mut(&mut d.spreads[2]).hidden = true;
    let flags = |d: &Document| (d.settings.shuffle_pages, d.spreads.iter().map(|sp| (sp.allow_shuffle, sp.hidden)).collect::<Vec<_>>());
    assert_eq!(flags(&import_idml(&export_idml(&d)).unwrap()), flags(&d));
    // A file that hides every spread opens with all of them shown, and says so.
    d.spreads.iter_mut().for_each(|sp| Arc::make_mut(sp).hidden = true);
    let r = import_idml_report(&export_idml(&d), &|_| None).unwrap();
    assert!(r.document.spreads.iter().all(|sp| !sp.hidden));
    assert!(r.warnings.iter().any(|w| w.contains("Every spread was hidden")), "{:?}", r.warnings);
}

#[test]
fn round_trips_lock_column_guides() {
    let mut d = Document::new(&NewDocument::default());
    assert!(zip_text(&export_idml(&d), "Resources/Preferences.xml").contains(r#"ColumnGuideLocked="true""#));
    assert!(import_idml(&export_idml(&d)).unwrap().settings.column_guides_locked);
    d.settings.column_guides_locked = false;
    let bytes = export_idml(&d);
    let prefs = zip_text(&bytes, "Resources/Preferences.xml");
    assert!(prefs.contains(r#"ColumnGuideLocked="false""#), "{prefs}");
    assert!(!import_idml(&bytes).unwrap().settings.column_guides_locked);
}

#[test]
fn kenten_shatai_and_grid_settings_import_and_round_trip() {
    use designcraft_doc::cjk::CharacterAlignment;
    use designcraft_doc::cjk_settings::{AdornmentOverprint, KentenAlignment, KentenKind, KentenPosition};
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" AutoTcy="3" AutoTcyIncludeRoman="true" RotateSingleByteCharacters="true" AllowArbitraryHyphenation="true" GridAlignment="AlignEmCenter" GridAlignFirstLineOnly="true" GridGyoudori="2" ParagraphGyoudori="true">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" KentenKind="KentenSmallBlackCircle" KentenFontSize="6" KentenXScale="80" KentenYScale="120" KentenPlacement="1.5" KentenPosition="BelowLeft" KentenAlignment="AlignKentenLeft" KentenCharacterSet="CharacterInput" KentenTint="50" KentenStrokeTint="-1" KentenWeight="0.5" KentenOverprintFill="OverprintOn" KentenOverprintStroke="Auto" ShataiMagnification="20" ShataiDegreeAngle="6000" ShataiAdjustRotation="true" ShataiAdjustTsume="false"><Properties><KentenFont type="string">$ID/</KentenFont><KentenFontStyle type="enumeration">Nothing</KentenFontStyle><KentenFillColor type="string">Text Color</KentenFillColor></Properties><Content>甲乙</Content></CharacterStyleRange>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" KentenKind="Custom" KentenCustomCharacter="★"><Content>丙</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let doc = import_idml(&fixture_with_story(story)).unwrap();
    let st = doc.stories.values().find(|s| s.text.contains("甲乙")).unwrap();
    let runs: Vec<CharAttrs> = st.runs().map(|(_, f)| f.over.clone()).collect();
    let a = &runs[0];
    assert_eq!((a.kenten, a.kenten_kind, a.kenten_character.as_deref()), (Some(true), Some(KentenKind::SmallBlackCircle), Some("\u{2022}")));
    assert_eq!((a.kenten_size, a.kenten_x_scale, a.kenten_y_scale, a.kenten_distance), (Some(Some(6.0)), Some(0.8), Some(1.2), Some(1.5)));
    assert_eq!((a.kenten_position, a.kenten_alignment), (Some(KentenPosition::BelowLeft), Some(KentenAlignment::Start)));
    assert_eq!((a.kenten_font.as_deref(), a.kenten_font_style.as_deref(), a.kenten_fill.as_deref()), (Some(""), Some(""), Some("")));
    assert_eq!((a.kenten_fill_tint, a.kenten_stroke_tint, a.kenten_stroke_weight), (Some(Some(0.5)), Some(None), Some(Some(0.5))));
    assert_eq!((a.kenten_overprint_fill, a.kenten_overprint_stroke), (Some(AdornmentOverprint::On), Some(AdornmentOverprint::Auto)));
    assert_eq!(a.kenten_character_set.as_deref(), Some("CharacterInput"));
    assert_eq!(
        (a.shatai_magnification, a.shatai_angle, a.shatai_adjust_rotation, a.shatai_adjust_tsume),
        (Some(20.0), Some(60.0), Some(true), Some(false))
    );
    let custom = runs.iter().find(|r| r.kenten_kind == Some(KentenKind::Custom)).unwrap();
    assert_eq!(custom.kenten_character.as_deref(), Some("★"));
    let p = &st.paras[0].para;
    assert_eq!((p.auto_tcy, p.auto_tcy_include_roman, p.rotate_roman, p.roman_word_break), (Some(3), Some(true), Some(true), Some(true)));
    assert_eq!((p.grid_align, p.grid_reference), (Some(designcraft_doc::GridAlign::FirstLineOnly), Some(CharacterAlignment::EmCenter)));
    assert_eq!((p.grid_gyoudori, p.paragraph_gyoudori), (Some(2), Some(true)));

    let back = import_idml(&export_idml(&doc)).unwrap();
    let st2 = back.stories.values().find(|s| s.text.contains("甲乙")).unwrap();
    let runs2: Vec<CharAttrs> = st2.runs().map(|(_, f)| f.over.clone()).collect();
    for (a, b) in runs.iter().zip(&runs2) {
        assert_eq!((a.kenten, a.kenten_kind, &a.kenten_character), (b.kenten, b.kenten_kind, &b.kenten_character));
        assert_eq!(
            (a.kenten_size, a.kenten_x_scale, a.kenten_y_scale, a.kenten_distance),
            (b.kenten_size, b.kenten_x_scale, b.kenten_y_scale, b.kenten_distance)
        );
        assert_eq!(
            (a.kenten_position, a.kenten_alignment, &a.kenten_character_set),
            (b.kenten_position, b.kenten_alignment, &b.kenten_character_set)
        );
        assert_eq!((&a.kenten_font, &a.kenten_font_style, &a.kenten_fill), (&b.kenten_font, &b.kenten_font_style, &b.kenten_fill));
        assert_eq!(
            (a.kenten_fill_tint, a.kenten_stroke_tint, a.kenten_stroke_weight),
            (b.kenten_fill_tint, b.kenten_stroke_tint, b.kenten_stroke_weight)
        );
        assert_eq!((a.kenten_overprint_fill, a.kenten_overprint_stroke), (b.kenten_overprint_fill, b.kenten_overprint_stroke));
        assert_eq!(
            (a.shatai_magnification, a.shatai_angle, a.shatai_adjust_rotation, a.shatai_adjust_tsume),
            (b.shatai_magnification, b.shatai_angle, b.shatai_adjust_rotation, b.shatai_adjust_tsume)
        );
    }
    let p2 = &st2.paras[0].para;
    assert_eq!(
        (p.auto_tcy, p.auto_tcy_include_roman, p.rotate_roman, p.roman_word_break),
        (p2.auto_tcy, p2.auto_tcy_include_roman, p2.rotate_roman, p2.roman_word_break)
    );
    assert_eq!(
        (p.grid_align, p.grid_reference, p.grid_gyoudori, p.paragraph_gyoudori),
        (p2.grid_align, p2.grid_reference, p2.grid_gyoudori, p2.paragraph_gyoudori)
    );
}

#[test]
fn ruby_settings_import_from_idml_and_round_trip() {
    // InDesign's names: RubyFlag is a number, colours and fonts are properties.
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" RubyFlag="1" RubyString="かん　じ" RubyType="PerCharacterRuby" RubyAlignment="RubyCenter" RubyPosition="BelowLeft" RubyYOffset="-1.4173228" RubyFontSize="-1" RubyXScale="90" RubyParentOverhangAmount="RubyOverhangNoLimit" RubyParentSpacing="RubyParentBothSides" RubyAutoAlign="false" RubyAutoScaling="true" RubyParentScalingPercent="40" RubyAutoTcyDigits="2" RubyTint="-1" RubyOverprintFill="Auto"><Properties><RubyFont type="string">$ID/</RubyFont><RubyFontStyle type="enumeration">Nothing</RubyFontStyle><RubyFill type="string">Text Color</RubyFill></Properties><Content>漢字</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let imported = import_idml(&fixture_with_story(story)).unwrap();
    assert_imported_ruby_settings(&imported);

    let doc = ruby_round_trip_document();
    let back = import_idml(&export_idml(&doc)).unwrap();
    assert_ruby_round_trip(&doc, &back);
}

fn assert_imported_ruby_settings(doc: &Document) {
    use designcraft_doc::cjk_settings::AdornmentOverprint;
    use designcraft_doc::ruby::{RubyAlignment, RubyOverhang, RubyParentSpacing, RubyPosition, RubyType};
    let a = doc.stories.values().find(|s| s.text.contains("漢字")).unwrap().runs().next().unwrap().1.over.clone();
    assert_eq!(a.ruby.as_deref(), Some("かん　じ"));
    assert_eq!(a.ruby_type, Some(RubyType::PerCharacter));
    assert_eq!(a.ruby_alignment, Some(RubyAlignment::Center));
    assert_eq!(a.ruby_position, Some(RubyPosition::BelowLeft));
    assert_eq!(a.ruby_y_offset, Some(-1.4173228));
    assert_eq!(a.ruby_font_size, Some(None));
    assert_eq!(a.ruby_x_scale, Some(0.9));
    assert_eq!(a.ruby_overhang_amount, Some(RubyOverhang::NoLimit));
    assert_eq!(a.ruby_parent_spacing, Some(RubyParentSpacing::BothSides));
    assert_eq!((a.ruby_auto_align, a.ruby_auto_scaling, a.ruby_scaling_min), (Some(false), Some(true), Some(0.4)));
    assert_eq!(a.ruby_auto_tcy_digits, Some(2));
    assert_eq!((a.ruby_font.as_deref(), a.ruby_font_style.as_deref(), a.ruby_fill.as_deref()), (Some(""), Some(""), Some("")));
    assert_eq!((a.ruby_fill_tint, a.ruby_overprint_fill), (Some(None), Some(AdornmentOverprint::Auto)));
}

fn ruby_round_trip_document() -> Document {
    use designcraft_doc::cjk_settings::AdornmentOverprint;
    use designcraft_doc::ruby::{RubyAlignment, RubyOverhang, RubyParentSpacing, RubyPosition, RubyType};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 300.0, 200.0), lid, "漢字", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0.."漢字".len(), |f| {
        let o = &mut f.over;
        o.ruby = Some("かん　じ".into());
        o.ruby_type = Some(RubyType::PerCharacter);
        o.ruby_alignment = Some(RubyAlignment::OneAki);
        o.ruby_position = Some(RubyPosition::BelowLeft);
        o.ruby_x_offset = Some(1.5);
        o.ruby_y_offset = Some(-1.25);
        o.ruby_font = Some("Source Sans 3".into());
        o.ruby_font_style = Some("Bold".into());
        o.ruby_font_size = Some(Some(7.0));
        o.ruby_x_scale = Some(0.9);
        o.ruby_y_scale = Some(1.1);
        o.ruby_open_type_pro = Some(false);
        o.ruby_auto_tcy_digits = Some(3);
        o.ruby_auto_tcy_include_roman = Some(true);
        o.ruby_auto_tcy_auto_scale = Some(false);
        o.ruby_overhang = Some(true);
        o.ruby_overhang_amount = Some(RubyOverhang::HalfChar);
        o.ruby_parent_spacing = Some(RubyParentSpacing::EqualAki);
        o.ruby_auto_align = Some(false);
        o.ruby_auto_scaling = Some(true);
        o.ruby_scaling_min = Some(0.5);
        o.ruby_fill = Some("[Black]".into());
        o.ruby_fill_tint = Some(Some(0.5));
        o.ruby_stroke = Some(String::new());
        o.ruby_stroke_tint = Some(None);
        o.ruby_stroke_weight = Some(Some(0.25));
        o.ruby_overprint_fill = Some(AdornmentOverprint::On);
        o.ruby_overprint_stroke = Some(AdornmentOverprint::Off);
    });
    d
}

fn assert_ruby_round_trip(d: &Document, back: &Document) {
    let a = d.stories.values().find(|s| s.text.contains("漢字")).unwrap().runs().next().unwrap().1.over.clone();
    let b = back.stories.values().find(|s| s.text.contains("漢字")).unwrap().runs().next().unwrap().1.over.clone();
    macro_rules! same {
        ($($f:ident),*) => { $( assert_eq!(a.$f, b.$f, stringify!($f)); )* };
    }
    same!(
        ruby,
        ruby_type,
        ruby_alignment,
        ruby_position,
        ruby_x_offset,
        ruby_y_offset,
        ruby_font,
        ruby_font_style,
        ruby_font_size,
        ruby_x_scale,
        ruby_y_scale,
        ruby_open_type_pro,
        ruby_auto_tcy_digits,
        ruby_auto_tcy_include_roman,
        ruby_auto_tcy_auto_scale,
        ruby_overhang,
        ruby_overhang_amount,
        ruby_parent_spacing,
        ruby_auto_align,
        ruby_auto_scaling,
        ruby_scaling_min,
        ruby_fill,
        ruby_fill_tint,
        ruby_stroke,
        ruby_stroke_tint,
        ruby_stroke_weight,
        ruby_overprint_fill,
        ruby_overprint_stroke
    );
}

/// A ruby tint is written as the percentage it is, as the other text tints are: 0.85 widened to
/// f64 before scaling came out as 85.000002384.
#[test]
fn ruby_tints_export_without_float_noise() {
    let mut d = ruby_round_trip_document();
    let sid = *d.stories.iter().find(|(_, s)| s.text.contains("漢字")).unwrap().0;
    d.story_mut(sid).unwrap().format_chars(0.."漢字".len(), |f| {
        f.over.ruby_fill_tint = Some(Some(0.85));
        f.over.ruby_stroke_tint = Some(Some(0.4));
    });
    let stories = zip_text(&export_idml(&d), "Stories/");
    assert!(stories.contains(r#"RubyTint="85""#) && stories.contains(r#"RubyStrokeTint="40""#), "{stories}");
    let back = import_idml_with(&export_idml(&d), &|_| None).unwrap();
    assert_ruby_round_trip(&d, &back);
}

/// A file's tab list is sanitized as the Tabs commands check theirs: a hostile one imports
/// within the limits instead of failing the import.
#[test]
fn hostile_tab_lists_import_within_the_limits() {
    let item = |position: &str, leader: &str| {
        format!(
            r#"<ListItem type="record"><Alignment type="enumeration">LeftAlign</Alignment><AlignmentCharacter type="string">.</AlignmentCharacter><Leader type="string">{leader}</Leader><Position type="unit">{position}</Position></ListItem>"#
        )
    };
    let mut items: String = (0..500).rev().map(|i| item(&(i * 3).to_string(), "")).collect();
    items.push_str(&item("NaN", ""));
    items.push_str(&item("1e300", "0123456789"));
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <Properties><TabList type="list">{items}</TabList></Properties>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Many tabs</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#
    );
    let report = import_idml_report(&fixture_with_story(&story), &|_| None).unwrap();
    assert!(report.warnings.iter().any(|w| w.starts_with("tab lists repaired to fit the limits") && w.ends_with("): 1")), "{:?}", report.warnings);
    let doc = report.document;
    let tabs = doc.stories.values().find(|s| s.text.contains("Many tabs")).unwrap().paras[0].para.tabs.clone().unwrap();
    assert_eq!(tabs.len(), designcraft_doc::MAX_TAB_STOPS);
    assert!(tabs.iter().all(|t| t.position.is_finite() && t.leader.chars().count() <= designcraft_doc::MAX_TAB_LEADER));
    assert!(tabs.windows(2).all(|w| w[0].position < w[1].position), "sorted");
    assert_eq!((tabs[0].position, tabs[99].position), (0.0, 297.0), "the first stops by position");
    // A list within the limits, unsorted and with a char stop on `.`, imports without a warning.
    let fine = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <Properties><TabList type="list">{}{}<ListItem type="record"><Alignment type="enumeration">CharacterAlign</Alignment><AlignmentCharacter type="string">.</AlignmentCharacter><Leader type="string"></Leader><Position type="unit">40</Position></ListItem></TabList></Properties>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Few tabs</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#,
        item("90", "."),
        item("12", "")
    );
    let report = import_idml_report(&fixture_with_story(&fine), &|_| None).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn cell_edge_gap_colours_and_tints_import_and_round_trip_per_edge() {
    let styles = CASCADE_STYLES.replace(
        r#"TopEdgeStrokeType="StrokeStyle/$ID/Dashed""#,
        r#"TopEdgeStrokeType="StrokeStyle/$ID/Dashed" TopEdgeStrokeGapColor="Color/Paper" TopEdgeStrokeGapTint="60" BottomEdgeStrokeGapColor="Color/Brand""#,
    );
    let story = CASCADE_STORY.replace(
        r#"<Cell Name="1:1">"#,
        r#"<Cell Name="1:1" LeftEdgeStrokeType="StrokeStyle/$ID/Dotted" LeftEdgeStrokeGapColor="Color/Brand" LeftEdgeStrokeGapTint="30" RightEdgeStrokeGapColor="Color/Paper">"#,
    );
    let gaps = |d: &Document| {
        let base = d.styles.cell.iter().find(|s| s.name == "Base").unwrap().strokes.clone();
        let table = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
        let cell = table.cell(1, 1).unwrap().strokes.clone();
        (base.map(|e| (e.gap_color, e.gap_tint)), cell.map(|e| (e.gap_color, e.gap_tint)))
    };
    let d = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    d.check().unwrap();
    let (style, cell) = gaps(&d);
    assert_eq!(style[0], (Some("[Paper]".to_string()), Some(0.6)));
    assert_eq!(style[2], (Some("Brand".to_string()), None));
    assert_eq!((style[1].clone(), style[3].clone()), ((None, None), (None, None)));
    assert_eq!(cell[1], ("Brand".to_string(), 0.3), "left");
    assert_eq!(cell[3], ("[Paper]".to_string(), 1.0), "right");
    assert_eq!(cell[0].0, "[Paper]", "the Base style's top gap colour reaches the cell");
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(gaps(&back), (style, cell));
}

#[test]
fn em_box_first_baseline_offset_round_trips() {
    use designcraft_doc::FirstBaseline;
    let first = |d: &Document| d.spreads[0].items[0].text_frame().unwrap().options.first_baseline;
    let d = inset_fixture(r#"<TextFramePreference FirstBaselineOffset="EmboxHeight"/>"#, "");
    assert_eq!(first(&d), FirstBaseline::EmboxHeight);
    assert_eq!(first(&import_idml(&export_idml(&d)).unwrap()), FirstBaseline::EmboxHeight);
    let unknown = inset_fixture(r#"<TextFramePreference FirstBaselineOffset="SomethingElse"/>"#, "");
    assert_eq!(first(&unknown), FirstBaseline::Ascent);
}

/// The fixture with Object Export Options on its graphic frame (before its image) and its oval,
/// written the way InDesign writes them: every option, `$ID/` for an empty string, and a
/// `Properties` child.
fn export_options_fixture(graphic: &str, oval: &str) -> Vec<u8> {
    let options = |attrs: &str| {
        format!(
            r#"<ObjectExportOption {attrs} ActualTextSourceType="SourceXMLStructure" CustomActualText="$ID/" ImageConversionType="JPEG" ImageAlignment="AlignLeft" UseImagePageBreak="false" EpubType="$ID/"><Properties><AltMetadataProperty NamespacePrefix="$ID/" PropertyPath="$ID/"/></Properties></ObjectExportOption>"#
        )
    };
    let oval_tag = r#"<Oval Self="o" ItemTransform="1 0 0 1 0 0" FillColor="Gradient/Fade" StrokeWeight="2" StrokeColor="Color/Brand">"#;
    let spread = SPREAD
        .replace(r#"<Image Self="im""#, &format!(r#"{}<Image Self="im""#, options(graphic)))
        .replace(oval_tag, &format!("{oval_tag}{}", options(oval)));
    assert!(spread.matches("ObjectExportOption ").count() == 2);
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

/// Each item's alt text and whether it is decorative (an artifact).
fn alt_texts(d: &Document) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    fn walk<'a>(items: impl IntoIterator<Item = &'a std::sync::Arc<designcraft_doc::Item>>, out: &mut Vec<(String, bool)>) {
        for it in items {
            out.push((it.alt_text.clone(), it.export_options.artifact));
            if let designcraft_doc::Content::Group { items } = &it.content {
                walk(items, out);
            }
        }
    }
    for sp in &d.spreads {
        walk(&sp.items, &mut out);
    }
    out
}

/// Alt text typed in InDesign, and a decorative image, come in from IDML and go back out (#2974).
#[test]
fn alt_text_and_decorative_images_round_trip_through_idml() {
    let bytes = export_options_fixture(
        r#"AltTextSourceType="SourceCustom" CustomAltText="Drawing of a gnome &amp; a page." ApplyTagType="TagFromStructure""#,
        r#"AltTextSourceType="SourceDecorativeImage" CustomAltText="$ID/" ApplyTagType="TagArtifact""#,
    );
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    assert!(r.warnings.iter().all(|w| !w.contains("alt text")), "{:?}", r.warnings);
    let d = r.document;
    let mut got = alt_texts(&d);
    got.retain(|(t, a)| !t.is_empty() || *a);
    got.sort();
    assert_eq!(got, [(String::new(), true), ("Drawing of a gnome & a page.".to_string(), false)]);
    let mut back = alt_texts(&import_idml(&export_idml(&d)).unwrap());
    back.retain(|(t, a)| !t.is_empty() || *a);
    back.sort();
    assert_eq!(back, got);
}

/// InDesign's empty string (`$ID/`) is no alt text, and the default source (XML structure) gives
/// none; alt text InDesign takes from an image's metadata isn't read, and a warning says so.
#[test]
fn alt_text_idml_never_reads_id_slash_and_warns_for_metadata() {
    let bytes = export_options_fixture(
        r#"AltTextSourceType="SourceCustom" CustomAltText="$ID/" ApplyTagType="TagFromStructure""#,
        r#"AltTextSourceType="SourceXMPDescription" CustomAltText="stale" ApplyTagType="TagFromStructure""#,
    );
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    assert!(alt_texts(&r.document).iter().all(|(t, a)| t.is_empty() && !a), "{:?}", alt_texts(&r.document));
    let warned: Vec<_> = r.warnings.iter().filter(|w| w.contains("alt text")).collect();
    assert_eq!(warned.len(), 1, "{:?}", r.warnings);
    assert!(warned[0].contains("SourceXMPDescription"), "{warned:?}");
    let structure = export_options_fixture(r#"AltTextSourceType="SourceXMLStructure" CustomAltText="$ID/""#, r#"CustomAltText="$ID/""#);
    let r = import_idml_report(&structure, &|_| None).unwrap();
    assert!(r.warnings.iter().all(|w| !w.contains("alt text")), "{:?}", r.warnings);
}

/// An image anchored in text keeps its alt text through IDML too.
#[test]
fn an_anchored_image_keeps_its_alt_text_through_idml() {
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>See </Content>
        <Rectangle Self="inl" ItemTransform="1 0 0 1 0 0">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <AnchoredObjectSetting AnchoredPosition="InlinePosition"/>
          <ObjectExportOption AltTextSourceType="SourceCustom" CustomAltText="A small map" ApplyTagType="TagFromStructure"/>
        </Rectangle>
        <Content> here.</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
    let alt = |d: &Document| -> Vec<String> { d.stories.values().flat_map(|s| s.objects.iter().map(|o| o.item.alt_text.clone())).collect() };
    let d = import_idml(&fixture_with_story(story)).unwrap();
    assert_eq!(alt(&d), ["A small map"]);
    assert_eq!(alt(&import_idml(&export_idml(&d)).unwrap()), ["A small map"]);
}

/// A document without alt text or decorative items is written without Object Export Options, as
/// before; one with them gets InDesign's form.
#[test]
fn object_export_options_are_written_only_where_set() {
    let d = import_idml(&fixture()).unwrap();
    assert!(!zip_text(&export_idml(&d), "Spreads/").contains("ObjectExportOption"));
    let mut d = d;
    let id = d.spreads[0].items.iter().find(|i| i.graphic().is_some()).unwrap().id;
    d.item_mut(id).unwrap().alt_text = "A harbour".into();
    let spread = zip_text(&export_idml(&d), "Spreads/");
    assert!(
        spread.contains(r#"<ObjectExportOption AltTextSourceType="SourceCustom" CustomAltText="A harbour" ApplyTagType="TagFromStructure"/>"#),
        "{spread}"
    );
}

#[test]
fn imports_and_round_trips_text_wrap_side_and_contour_type() {
    let wrap = r#"<TextWrapPreference TextWrapMode="Contour" TextWrapSide="LeftSide"><ContourOption ContourType="BoundingBox" IncludeInsideEdges="false"/></TextWrapPreference><Image Self="im""#;
    let spread = SPREAD.replace(r#"<Image Self="im""#, wrap);
    assert_ne!(spread, SPREAD);
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let mut d = import_idml(&bytes).unwrap();
    let id = d.spreads[0].items.iter().find(|i| i.graphic().is_some()).unwrap().id;
    let w = d.item(id).unwrap().wrap.clone();
    assert_eq!(
        (w.mode, w.side, w.contour),
        (designcraft_doc::WrapMode::Contour, designcraft_doc::WrapSide::LeftSide, designcraft_doc::ContourType::BoundingBox)
    );
    // The IDML round trip preserves the wrap side and the Detect Edges contour type.
    d.item_mut(id).unwrap().wrap.side = designcraft_doc::WrapSide::AwayFromSpine;
    d.item_mut(id).unwrap().wrap.contour = designcraft_doc::ContourType::DetectEdges;
    let back = import_idml(&export_idml(&d)).unwrap();
    let w = back.spreads[0].items.iter().find(|i| i.graphic().is_some()).unwrap().wrap.clone();
    assert_eq!((w.side, w.contour), (designcraft_doc::WrapSide::AwayFromSpine, designcraft_doc::ContourType::DetectEdges));
}

fn feather_fixture_zip(transparency: &str) -> Vec<u8> {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Spread src="Spreads/Spread_s.xml"/>
        </Document>"#;
    let rect = |id: &str, inner: &str| {
        format!(
            r#"<Rectangle Self="{id}" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
                <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              {inner}
            </Rectangle>"#
        )
    };
    let spread = format!(
        r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="s">
            <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
            {}{}
          </Spread>
        </idPkg:Spread>"#,
        rect("a", transparency),
        rect("b", "")
    );
    zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", &spread)])
}

fn feather_fixture(transparency: &str) -> Document {
    import_idml(&feather_fixture_zip(transparency)).unwrap()
}

#[test]
fn imports_gradient_and_directional_feathers() {
    let d = feather_fixture(
        r#"<TransparencySetting>
             <GradientFeatherSetting Applied="true" Type="Linear" Angle="0" Length="50" GradientStart="10 20">
               <OpacityGradientStop Self="s0" Opacity="90" Location="20"/>
               <OpacityGradientStop Self="s2" Opacity="10" Location="80" Midpoint="40"/>
               <OpacityGradientStop Self="s1" Opacity="55" Location="50" Midpoint="50"/>
             </GradientFeatherSetting>
             <DirectionalFeatherSetting Applied="true" LeftWidth="3" RightWidth="4" TopWidth="5" BottomWidth="6" Angle="0" Noise="0" ChokeAmount="0"/>
           </TransparencySetting>"#,
    );
    let items = &d.spreads[0].items;
    let gf = &items[0].effects.gradient_feather;
    assert!(gf.on && !gf.radial);
    assert!((gf.start - 0.9).abs() < 1e-6 && (gf.end - 0.1).abs() < 1e-6, "{gf:?}");
    let v = gf.vector.unwrap();
    for (a, b) in v.iter().zip([20.0, 20.0, 50.0, 20.0]) {
        assert!((a - b).abs() < 1e-9, "{v:?}");
    }
    let df = &items[0].effects.directional_feather;
    assert!(df.on);
    assert_eq!(df.widths, [5.0, 3.0, 6.0, 4.0]);
    assert_eq!(items[1].effects, designcraft_doc::Effects::default());

    // Not applied: the settings stay off.
    let off = feather_fixture(
        r#"<TransparencySetting>
             <GradientFeatherSetting Applied="false" Length="50" GradientStart="10 20"/>
             <DirectionalFeatherSetting Applied="false" LeftWidth="3"/>
           </TransparencySetting>"#,
    );
    assert_eq!(off.spreads[0].items[0].effects, designcraft_doc::Effects::default());
}

#[test]
fn gradient_and_directional_feathers_round_trip() {
    use designcraft_doc::{DirectionalFeather, GradientFeather, Item, ItemId};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let add = |d: &mut Document, effects: designcraft_doc::Effects| {
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, 40.0, 140.0, 120.0)));
        it.effects = effects;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    };
    let linear = designcraft_doc::Effects {
        gradient_feather: GradientFeather { on: true, radial: false, angle: 0.0, start: 0.75, end: 0.25, vector: Some([50.0, 60.0, 110.0, 60.0]) },
        directional_feather: DirectionalFeather { on: true, widths: [1.0, 2.0, 3.0, 4.0] },
        ..Default::default()
    };
    let radial = designcraft_doc::Effects {
        gradient_feather: GradientFeather { on: true, radial: true, angle: 30.0, start: 0.0, end: 1.0, vector: None },
        ..Default::default()
    };
    add(&mut d, linear.clone());
    add(&mut d, radial.clone());
    add(&mut d, designcraft_doc::Effects::default());
    let back = import_idml(&export_idml(&d)).unwrap();
    let effects: Vec<_> = back.spreads[0].items.iter().map(|i| i.effects.clone()).collect();
    assert_eq!(effects, [linear, radial, designcraft_doc::Effects::default()]);
}

#[test]
fn drop_shadow_without_blend_mode_keeps_normal_for_legacy_exports_and_multiply_for_indesign() {
    use designcraft_color::BlendMode;
    use designcraft_doc::{DropShadow, Effects, Item, ItemId, ObjectStyle};
    use std::io::Read;

    // 1. Legacy DesignCraft export: real export_idml package with DropShadowSetting/@BlendMode
    // stripped (as earlier DesignCraft versions wrote it, with DesignCraft's metadata.xml lacking
    // xmp:CreatorTool). Reopening must keep Normal so existing documents do not change appearance.
    let mut doc = Document::new(&NewDocument::default());
    let lid = doc.default_layer();
    let shadow = Effects { drop_shadow: DropShadow { on: true, size: 6.0, ..Default::default() }, ..Default::default() };
    doc.styles_mut().object.push(ObjectStyle { name: "LegacyShadow".into(), effects: Some(shadow.clone()), ..Default::default() });
    let mut it = Item::new(ItemId(doc.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(20.0, 20.0, 120.0, 100.0)));
    it.effects = shadow;
    doc.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let exported = export_idml(&doc);
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&exported)).unwrap();
    let mut stripped_parts: Vec<(String, String)> = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        if name == "mimetype" {
            continue;
        }
        let mut text = String::new();
        f.read_to_string(&mut text).unwrap();
        let text = text.replace(r#" BlendMode="Multiply""#, "").replace(r#" BlendMode="Normal""#, "");
        stripped_parts.push((name, text));
    }
    let refs: Vec<(&str, &str)> = stripped_parts.iter().map(|(n, c)| (n.as_str(), c.as_str())).collect();
    let legacy = import_idml(&zip_files(&refs)).unwrap();
    assert_eq!(legacy.spreads[0].items[0].effects.drop_shadow.mode, BlendMode::Normal, "legacy DesignCraft item drop shadow stays Normal");
    let legacy_style = legacy.styles.object.iter().find(|s| s.name == "LegacyShadow").unwrap().effects.as_ref().unwrap();
    assert_eq!(legacy_style.drop_shadow.mode, BlendMode::Normal, "legacy DesignCraft style drop shadow stays Normal");
    // Re-saving makes Normal explicit and keeps it on reopen.
    let legacy_reopened = import_idml(&export_idml(&legacy)).unwrap();
    assert_eq!(legacy_reopened.spreads[0].items[0].effects.drop_shadow.mode, BlendMode::Normal);

    // 2. InDesign file omitting DropShadowSetting/@BlendMode (both element and attribute forms of
    // xmp:CreatorTool): defaults to Multiply on items and object styles, while explicit Normal is
    // still honored and Multiply survives re-export + reopen.
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Styles src="Resources/Styles.xml"/>
          <idPkg:Spread src="Spreads/Spread_s.xml"/>
        </Document>"#;
    let styles = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <RootObjectStyleGroup Self="ro">
            <ObjectStyle Self="ObjectStyle/InDesignShadow" Name="InDesignShadow">
              <TransparencySetting><DropShadowSetting Mode="Drop" Size="4"/></TransparencySetting>
              <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
            </ObjectStyle>
          </RootObjectStyleGroup>
        </idPkg:Styles>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="s">
            <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
            <Rectangle Self="a" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
                <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <TransparencySetting><DropShadowSetting Mode="Drop" Size="4"/></TransparencySetting>
            </Rectangle>
            <Rectangle Self="b" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
                <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <TransparencySetting><DropShadowSetting Mode="Drop" Size="4" BlendMode="Normal"/></TransparencySetting>
            </Rectangle>
          </Spread>
        </idPkg:Spread>"#;
    for xmp in [
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"><xmp:CreatorTool>Adobe InDesign 20.5 (Macintosh)</xmp:CreatorTool></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:CreatorTool="Adobe InDesign 20.5 (Windows)"/></rdf:RDF></x:xmpmeta>"#,
    ] {
        let indd = import_idml(&zip_files(&[
            ("designmap.xml", designmap),
            ("META-INF/metadata.xml", xmp),
            ("Resources/Styles.xml", styles),
            ("Spreads/Spread_s.xml", spread),
        ]))
        .unwrap();
        assert_eq!(indd.spreads[0].items[0].effects.drop_shadow.mode, BlendMode::Multiply, "InDesign omits its default Multiply");
        assert_eq!(indd.spreads[0].items[1].effects.drop_shadow.mode, BlendMode::Normal, "explicit Normal overrides InDesign default");
        let style = indd.styles.object.iter().find(|s| s.name == "InDesignShadow").unwrap().effects.as_ref().unwrap();
        assert_eq!(style.drop_shadow.mode, BlendMode::Multiply, "InDesign object style omits its default Multiply");
        let reopened = import_idml(&export_idml(&indd)).unwrap();
        assert_eq!(reopened.spreads[0].items[0].effects.drop_shadow.mode, BlendMode::Multiply);
        assert_eq!(reopened.spreads[0].items[1].effects.drop_shadow.mode, BlendMode::Normal);
    }
}

fn assert_drop_shadow_extra(ds: &designcraft_doc::DropShadow, expected: (f64, bool, bool, bool)) {
    assert_eq!((ds.noise, ds.knocked_out, ds.global_light, ds.honor_other_effects), expected);
}

fn assert_drop_shadow_xml_attrs(ds_el: &xml::El, noise: &str, knocked_out: &str, global_light: &str, honor: &str) {
    assert_eq!(ds_el.get("Noise"), Some(noise));
    assert_eq!(ds_el.get("KnockedOut"), Some(knocked_out));
    assert_eq!(ds_el.get("UseGlobalLight"), Some(global_light));
    assert_eq!(ds_el.get("HonorOtherEffects"), Some(honor));
}

#[test]
fn drop_shadow_noise_knocked_out_global_light_and_honor_other_effects_round_trip() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="8.0">
        <idPkg:Preferences src="Resources/Preferences.xml"/>
        <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let prefs = r#"<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <TransparencyPreference BlendingSpace="RGB" GlobalLightAngle="45"/>
    </idPkg:Preferences>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <Spread Self="s">
          <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
          <Rectangle Self="r_custom" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 0 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" BlendMode="Multiply" Opacity="75" XOffset="12" YOffset="12" Size="10" EffectColor="Color/Black" Spread="0" Noise="12.5" KnockedOut="false" UseGlobalLight="true" HonorOtherEffects="true"/>
            </TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_issue" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 60 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" BlendMode="Multiply" Opacity="75" XOffset="12" YOffset="12" Size="10" EffectColor="Color/Black" Spread="0" Noise="0" KnockedOut="true" UseGlobalLight="false" HonorOtherEffects="false"/>
            </TransparencySetting>
          </Rectangle>
        </Spread>
    </idPkg:Spread>"#;
    let zip = zip_files(&[("designmap.xml", designmap), ("Resources/Preferences.xml", prefs), ("Spreads/Spread_s.xml", spread)]);
    let doc = import_idml(&zip).unwrap();
    assert_eq!(doc.settings.global_light, 45.0);

    let custom = &doc.spreads[0].items[0].effects.drop_shadow;
    assert_drop_shadow_extra(custom, (12.5, false, true, true));
    assert_eq!(doc.light_angle(custom.angle, custom.global_light), 45.0);
    assert_drop_shadow_extra(&doc.spreads[0].items[1].effects.drop_shadow, (0.0, true, false, false));

    let exported = export_idml(&doc);
    let prefs_root = xml::parse(zip_text(&exported, "Resources/Preferences.xml").as_bytes()).unwrap();
    assert_eq!(prefs_root.find("TransparencyPreference").and_then(|e| e.num("GlobalLightAngle")), Some(45.0));

    let spread_root = xml::parse(zip_text(&exported, "Spreads/").as_bytes()).unwrap();
    let rects: Vec<_> = spread_root.find("Spread").unwrap().find_all("Rectangle").collect();
    let ds0 = rects[0].find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap();
    assert_drop_shadow_xml_attrs(ds0, "12.5", "false", "true", "true");
    let expected_x = -custom.distance * 45.0_f64.to_radians().cos();
    let expected_y = custom.distance * 45.0_f64.to_radians().sin();
    assert!((ds0.num("XOffset").unwrap() - expected_x).abs() < 1e-6);
    assert!((ds0.num("YOffset").unwrap() - expected_y).abs() < 1e-6);

    let ds1 = rects[1].find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap();
    assert_drop_shadow_xml_attrs(ds1, "0", "true", "false", "false");

    let reopened = import_idml(&exported).unwrap();
    assert_eq!(reopened.settings.global_light, 45.0);
    let custom2 = &reopened.spreads[0].items[0].effects.drop_shadow;
    assert_drop_shadow_extra(custom2, (12.5, false, true, true));
    assert_eq!(reopened.light_angle(custom2.angle, custom2.global_light), 45.0);
    assert_drop_shadow_extra(&reopened.spreads[0].items[1].effects.drop_shadow, (0.0, true, false, false));
}

#[test]
fn drop_shadow_extra_attrs_inherit_and_override_from_object_style() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="8.0">
        <idPkg:Styles src="Resources/Styles.xml"/>
        <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let styles = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <RootObjectStyleGroup Self="root">
          <ObjectStyle Self="ObjectStyle/StyledShadow" Name="StyledShadow">
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" Size="8" Noise="25" KnockedOut="false" UseGlobalLight="true" HonorOtherEffects="true"/>
            </TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/ChildShadow" Name="ChildShadow" BasedOn="ObjectStyle/StyledShadow">
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" Size="8"/>
            </TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
        </RootObjectStyleGroup>
    </idPkg:Styles>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <Spread Self="s">
          <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
          <Rectangle Self="r_inherited" AppliedObjectStyle="ObjectStyle/StyledShadow" ItemTransform="1 0 0 1 0 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
          </Rectangle>
          <Rectangle Self="r_overridden" AppliedObjectStyle="ObjectStyle/StyledShadow" ItemTransform="1 0 0 1 60 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" Noise="5" KnockedOut="true" UseGlobalLight="false" HonorOtherEffects="false"/>
            </TransparencySetting>
          </Rectangle>
        </Spread>
    </idPkg:Spread>"#;
    let zip = zip_files(&[("designmap.xml", designmap), ("Resources/Styles.xml", styles), ("Spreads/Spread_s.xml", spread)]);
    let doc = import_idml(&zip).unwrap();

    assert_drop_shadow_extra(&doc.spreads[0].items[0].effects.drop_shadow, (25.0, false, true, true));
    assert_drop_shadow_extra(&doc.spreads[0].items[1].effects.drop_shadow, (5.0, true, false, false));
    let style = &doc.styles.object.iter().find(|s| s.name == "StyledShadow").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert_drop_shadow_extra(style, (25.0, false, true, true));
    let child_style = &doc.styles.object.iter().find(|s| s.name == "ChildShadow").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert_drop_shadow_extra(child_style, (25.0, false, true, true));
    assert_eq!(child_style.size, 8.0);

    let exported = export_idml(&doc);
    let spread_root = xml::parse(zip_text(&exported, "Spreads/").as_bytes()).unwrap();
    let rects: Vec<_> = spread_root.find("Spread").unwrap().find_all("Rectangle").collect();
    assert_drop_shadow_xml_attrs(rects[0].find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap(), "25", "false", "true", "true");
    assert_drop_shadow_xml_attrs(rects[1].find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap(), "5", "true", "false", "false");

    let styles_root = xml::parse(zip_text(&exported, "Resources/Styles.xml").as_bytes()).unwrap();
    let styled_shadow =
        styles_root.find("RootObjectStyleGroup").unwrap().find_all("ObjectStyle").find(|s| s.get("Name") == Some("StyledShadow")).unwrap();
    assert_drop_shadow_xml_attrs(
        styled_shadow.find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap(),
        "25",
        "false",
        "true",
        "true",
    );

    let reopened = import_idml(&exported).unwrap();
    assert_drop_shadow_extra(&reopened.spreads[0].items[0].effects.drop_shadow, (25.0, false, true, true));
    assert_drop_shadow_extra(&reopened.spreads[0].items[1].effects.drop_shadow, (5.0, true, false, false));
    let style2 = &reopened.styles.object.iter().find(|s| s.name == "StyledShadow").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert_drop_shadow_extra(style2, (25.0, false, true, true));
    let child_style2 = &reopened.styles.object.iter().find(|s| s.name == "ChildShadow").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert_drop_shadow_extra(child_style2, (25.0, false, true, true));
    assert_eq!(child_style2.size, 8.0);
}

#[test]
fn dormant_drop_shadow_extra_attrs_round_trip_on_items_and_object_styles() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="8.0">
        <idPkg:Styles src="Resources/Styles.xml"/>
        <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let styles = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <RootObjectStyleGroup Self="root">
          <ObjectStyle Self="ObjectStyle/DormantShadow" Name="DormantShadow">
            <TransparencySetting>
              <DropShadowSetting Mode="None" Noise="18" KnockedOut="false" UseGlobalLight="true" HonorOtherEffects="true"/>
            </TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
        </RootObjectStyleGroup>
    </idPkg:Styles>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <Spread Self="s">
          <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
          <Rectangle Self="r_dormant" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 0 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="None" Noise="12.5" KnockedOut="false" UseGlobalLight="true" HonorOtherEffects="true"/>
            </TransparencySetting>
          </Rectangle>
        </Spread>
    </idPkg:Spread>"#;
    let zip = zip_files(&[("designmap.xml", designmap), ("Resources/Styles.xml", styles), ("Spreads/Spread_s.xml", spread)]);
    let doc = import_idml(&zip).unwrap();

    let item_ds = &doc.spreads[0].items[0].effects.drop_shadow;
    assert!(!item_ds.on);
    assert_drop_shadow_extra(item_ds, (12.5, false, true, true));

    let style_ds = &doc.styles.object.iter().find(|s| s.name == "DormantShadow").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert!(!style_ds.on);
    assert_drop_shadow_extra(style_ds, (18.0, false, true, true));

    let exported = export_idml(&doc);
    let spread_root = xml::parse(zip_text(&exported, "Spreads/").as_bytes()).unwrap();
    let item_ds_el =
        spread_root.find("Spread").unwrap().find("Rectangle").unwrap().find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap();
    assert_eq!(item_ds_el.get("Mode"), Some("None"));
    assert_drop_shadow_xml_attrs(item_ds_el, "12.5", "false", "true", "true");

    let styles_root = xml::parse(zip_text(&exported, "Resources/Styles.xml").as_bytes()).unwrap();
    let style_el =
        styles_root.find("RootObjectStyleGroup").unwrap().find_all("ObjectStyle").find(|s| s.get("Name") == Some("DormantShadow")).unwrap();
    let style_ds_el = style_el.find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap();
    assert_eq!(style_ds_el.get("Mode"), Some("None"));
    assert_drop_shadow_xml_attrs(style_ds_el, "18", "false", "true", "true");

    let reopened = import_idml(&exported).unwrap();
    let item_ds2 = &reopened.spreads[0].items[0].effects.drop_shadow;
    assert!(!item_ds2.on);
    assert_drop_shadow_extra(item_ds2, (12.5, false, true, true));
    let style_ds2 = &reopened.styles.object.iter().find(|s| s.name == "DormantShadow").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert!(!style_ds2.on);
    assert_drop_shadow_extra(style_ds2, (18.0, false, true, true));
}

#[test]
fn drop_shadow_local_angle_survives_use_global_light_round_trip() {
    let mut doc = small_doc();
    doc.settings.global_light = 45.0;
    std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut doc.spreads[0]).items[0]).effects.drop_shadow =
        designcraft_doc::DropShadow { on: true, angle: 210.0, distance: 10.0, global_light: true, ..Default::default() };
    let styles = std::sync::Arc::make_mut(&mut doc.styles);
    styles.object.push(designcraft_doc::ObjectStyle {
        name: "GlobalLightStyle".into(),
        based_on: None,
        effects: Some(designcraft_doc::Effects {
            drop_shadow: designcraft_doc::DropShadow { on: true, angle: 300.0, distance: 8.0, global_light: true, ..Default::default() },
            ..Default::default()
        }),
        ..Default::default()
    });

    let exported = export_idml(&doc);
    let spread_root = xml::parse(zip_text(&exported, "Spreads/").as_bytes()).unwrap();
    let ds_el =
        spread_root.find("Spread").unwrap().find("TextFrame").unwrap().find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap();
    let expected_x = -10.0 * 45.0_f64.to_radians().cos();
    let expected_y = 10.0 * 45.0_f64.to_radians().sin();
    assert!((ds_el.num("XOffset").unwrap() - expected_x).abs() < 1e-6);
    assert!((ds_el.num("YOffset").unwrap() - expected_y).abs() < 1e-6);

    let styles_root = xml::parse(zip_text(&exported, "Resources/Styles.xml").as_bytes()).unwrap();
    let style_el =
        styles_root.find("RootObjectStyleGroup").unwrap().find_all("ObjectStyle").find(|s| s.get("Name") == Some("GlobalLightStyle")).unwrap();
    let style_ds_el = style_el.find("TransparencySetting").unwrap().find("DropShadowSetting").unwrap();
    let style_expected_x = -8.0 * 45.0_f64.to_radians().cos();
    let style_expected_y = 8.0 * 45.0_f64.to_radians().sin();
    assert!((style_ds_el.num("XOffset").unwrap() - style_expected_x).abs() < 1e-6);
    assert!((style_ds_el.num("YOffset").unwrap() - style_expected_y).abs() < 1e-6);

    let reopened = import_idml(&exported).unwrap();
    let item_ds = &reopened.spreads[0].items[0].effects.drop_shadow;
    assert!(item_ds.global_light);
    assert!((item_ds.angle - 210.0).abs() < 1e-6, "got {}", item_ds.angle);
    assert_eq!(reopened.light_angle(item_ds.angle, item_ds.global_light), 45.0);

    let style_ds = &reopened.styles.object.iter().find(|s| s.name == "GlobalLightStyle").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert!(style_ds.global_light);
    assert!((style_ds.angle - 300.0).abs() < 1e-6, "got {}", style_ds.angle);
    assert_eq!(reopened.light_angle(style_ds.angle, style_ds.global_light), 45.0);
}

#[test]
fn dormant_zero_distance_drop_shadow_angle_survives_round_trip() {
    let mut doc = small_doc();
    std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut doc.spreads[0]).items[0]).effects.drop_shadow =
        designcraft_doc::DropShadow { on: false, angle: 45.0, distance: 0.0, global_light: false, ..Default::default() };
    let styles = std::sync::Arc::make_mut(&mut doc.styles);
    styles.object.push(designcraft_doc::ObjectStyle {
        name: "DormantZeroDistanceStyle".into(),
        based_on: None,
        effects: Some(designcraft_doc::Effects {
            drop_shadow: designcraft_doc::DropShadow { on: false, angle: 45.0, distance: 0.0, global_light: false, ..Default::default() },
            ..Default::default()
        }),
        ..Default::default()
    });

    let exported = export_idml(&doc);
    let reopened = import_idml(&exported).unwrap();

    let item_ds = &reopened.spreads[0].items[0].effects.drop_shadow;
    assert!(!item_ds.on);
    assert!(!item_ds.global_light);
    assert!(item_ds.distance.abs() <= 1e-9, "got {}", item_ds.distance);
    assert!((item_ds.angle - 45.0).abs() < 1e-6, "got {}", item_ds.angle);

    let style_ds = &reopened.styles.object.iter().find(|s| s.name == "DormantZeroDistanceStyle").unwrap().effects.as_ref().unwrap().drop_shadow;
    assert!(!style_ds.on);
    assert!(!style_ds.global_light);
    assert!(style_ds.distance.abs() <= 1e-9, "got {}", style_ds.distance);
    assert!((style_ds.angle - 45.0).abs() < 1e-6, "got {}", style_ds.angle);
}

#[test]
fn disabled_style_drop_shadow_does_not_leak_local_angle_label() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="8.0">
        <idPkg:Preferences src="Resources/Preferences.xml"/>
        <idPkg:Styles src="Resources/Styles.xml"/>
        <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let prefs = r#"<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <TransparencyPreference GlobalLightAngle="120"/>
    </idPkg:Preferences>"#;
    let styles = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <RootObjectStyleGroup Self="root">
          <ObjectStyle Self="ObjectStyle/DisabledShadow" Name="DisabledShadow">
            <Properties>
              <Label>
                <KeyValuePair Key="designcraft.dropShadowLocalAngle" Value="25"/>
              </Label>
            </Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="None" UseGlobalLight="true"/>
            </TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="false"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/EnabledShadow" Name="EnabledShadow">
            <Properties>
              <Label>
                <KeyValuePair Key="designcraft.dropShadowLocalAngle" Value="25"/>
              </Label>
            </Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" XOffset="-7" YOffset="0" UseGlobalLight="true"/>
            </TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
        </RootObjectStyleGroup>
    </idPkg:Styles>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <Spread Self="s">
          <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
          <Rectangle Self="r_disabled_style" AppliedObjectStyle="ObjectStyle/DisabledShadow" ItemTransform="1 0 0 1 0 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" XOffset="-7" YOffset="0" UseGlobalLight="true"/>
            </TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_disabled_style_own_label" AppliedObjectStyle="ObjectStyle/DisabledShadow" ItemTransform="1 0 0 1 60 0">
            <Properties>
              <PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
                <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
                <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
              </PathPointArray></GeometryPathType></PathGeometry>
              <Label>
                <KeyValuePair Key="designcraft.dropShadowLocalAngle" Value="65"/>
              </Label>
            </Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" XOffset="-7" YOffset="0" UseGlobalLight="true"/>
            </TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_enabled_style" AppliedObjectStyle="ObjectStyle/EnabledShadow" ItemTransform="1 0 0 1 120 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
          </Rectangle>
        </Spread>
    </idPkg:Spread>"#;
    let zip = zip_files(&[
        ("designmap.xml", designmap),
        ("Resources/Preferences.xml", prefs),
        ("Resources/Styles.xml", styles),
        ("Spreads/Spread_s.xml", spread),
    ]);
    let doc = import_idml(&zip).unwrap();

    let item0 = &doc.spreads[0].items[0].effects.drop_shadow;
    assert!(item0.on);
    assert!(item0.global_light);
    assert!((item0.angle - 0.0).abs() < 1e-6, "disabled style leaked local angle: {}", item0.angle);

    let item1 = &doc.spreads[0].items[1].effects.drop_shadow;
    assert!(item1.on);
    assert!(item1.global_light);
    assert!((item1.angle - 65.0).abs() < 1e-6, "item own label lost: {}", item1.angle);

    let item2 = &doc.spreads[0].items[2].effects.drop_shadow;
    assert!(item2.on);
    assert!(item2.global_light);
    assert!((item2.angle - 25.0).abs() < 1e-6, "enabled style label not inherited: {}", item2.angle);
}

#[test]
fn dormant_drop_shadow_standard_fields_round_trip_on_items_and_object_styles() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="8.0">
        <idPkg:Graphic src="Resources/Graphic.xml"/>
        <idPkg:Styles src="Resources/Styles.xml"/>
        <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let graphic = r#"<idPkg:Graphic xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <Color Self="Color/Red" Name="Red" Model="Process" Space="RGB" ColorValue="255 0 0"/>
    </idPkg:Graphic>"#;
    let styles = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <RootObjectStyleGroup Self="root">
          <ObjectStyle Self="ObjectStyle/DormantSize" Name="DormantSize">
            <TransparencySetting><DropShadowSetting Mode="None" Size="14"/></TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/DormantOffset" Name="DormantOffset">
            <TransparencySetting><DropShadowSetting Mode="None" XOffset="10" YOffset="0"/></TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/DormantColor" Name="DormantColor">
            <TransparencySetting><DropShadowSetting Mode="None" EffectColor="Color/Red"/></TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/DormantOpacity" Name="DormantOpacity">
            <TransparencySetting><DropShadowSetting Mode="None" Opacity="40"/></TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/DormantSpread" Name="DormantSpread">
            <TransparencySetting><DropShadowSetting Mode="None" Spread="15"/></TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/DormantBlend" Name="DormantBlend">
            <TransparencySetting><DropShadowSetting Mode="None" BlendMode="Screen"/></TransparencySetting>
            <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
          </ObjectStyle>
          <ObjectStyle Self="ObjectStyle/DormantDefault" Name="DormantDefault">
            <TransparencySetting><DropShadowSetting Mode="None"/></TransparencySetting>
          </ObjectStyle>
        </RootObjectStyleGroup>
    </idPkg:Styles>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
        <Spread Self="s">
          <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
          <Rectangle Self="r_size" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 0 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting><DropShadowSetting Mode="None" Size="14"/></TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_offset" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 60 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting><DropShadowSetting Mode="None" XOffset="10" YOffset="0"/></TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_color" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 120 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting><DropShadowSetting Mode="None" EffectColor="Color/Red"/></TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_opacity" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 180 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting><DropShadowSetting Mode="None" Opacity="40"/></TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_spread" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 240 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting><DropShadowSetting Mode="None" Spread="15"/></TransparencySetting>
          </Rectangle>
          <Rectangle Self="r_blend" AppliedObjectStyle="ObjectStyle/$ID/[None]" ItemTransform="1 0 0 1 300 0">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/>
              <PathPointType Anchor="50 0" LeftDirection="50 0" RightDirection="50 0"/>
              <PathPointType Anchor="50 50" LeftDirection="50 50" RightDirection="50 50"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <TransparencySetting><DropShadowSetting Mode="None" BlendMode="Screen"/></TransparencySetting>
          </Rectangle>
        </Spread>
    </idPkg:Spread>"#;
    let zip = zip_files(&[
        ("designmap.xml", designmap),
        ("Resources/Graphic.xml", graphic),
        ("Resources/Styles.xml", styles),
        ("Spreads/Spread_s.xml", spread),
    ]);
    let doc = import_idml(&zip).unwrap();
    assert!(doc.styles.object.iter().find(|s| s.name == "DormantDefault").unwrap().effects.is_none());

    let exported = export_idml(&doc);
    let reopened = import_idml(&exported).unwrap();

    let assert_cases = |d: &designcraft_doc::Document| {
        let items = &d.spreads[0].items;
        let style_ds = |name: &str| &d.styles.object.iter().find(|s| s.name == name).unwrap().effects.as_ref().unwrap().drop_shadow;
        for ds in [&items[0].effects.drop_shadow, style_ds("DormantSize")] {
            assert!(!ds.on);
            assert!((ds.size - 14.0).abs() < 1e-6);
        }
        for ds in [&items[1].effects.drop_shadow, style_ds("DormantOffset")] {
            assert!(!ds.on);
            assert!((ds.distance - 10.0).abs() < 1e-6);
            assert!((ds.angle - 180.0).abs() < 1e-6);
        }
        for ds in [&items[2].effects.drop_shadow, style_ds("DormantColor")] {
            assert!(!ds.on);
            assert_eq!(ds.color, "Red");
        }
        for ds in [&items[3].effects.drop_shadow, style_ds("DormantOpacity")] {
            assert!(!ds.on);
            assert!((ds.opacity - 0.4).abs() < 1e-6);
        }
        for ds in [&items[4].effects.drop_shadow, style_ds("DormantSpread")] {
            assert!(!ds.on);
            assert!((ds.spread - 15.0).abs() < 1e-6);
        }
        for ds in [&items[5].effects.drop_shadow, style_ds("DormantBlend")] {
            assert!(!ds.on);
            assert_eq!(ds.mode, designcraft_color::BlendMode::Screen);
        }
    };
    assert_cases(&doc);
    assert_cases(&reopened);
}

#[test]
fn imports_shadows_glows_bevel_and_satin_with_indesign_defaults() {
    // Each setting as InDesign writes it: only the values that differ from its defaults.
    let d = feather_fixture(
        r#"<TransparencySetting>
             <InnerShadowSetting Applied="true" Size="8" Distance="7"/>
             <OuterGlowSetting Applied="true" EffectColor="n" Spread="43" Size="22.677"/>
             <InnerGlowSetting Applied="true" Size="15" Spread="25" Source="CenterSourced"/>
             <BevelAndEmbossSetting Applied="true" Size="10"/>
             <SatinSetting Applied="true" Size="15"/>
           </TransparencySetting>"#,
    );
    let fx = &d.spreads[0].items[0].effects;
    let def = designcraft_doc::Effects::default();
    assert!(fx.inner_shadow.on && fx.outer_glow.on && fx.inner_glow.on && fx.bevel.on && fx.satin.on, "{fx:?}");
    assert!(fx.outer_glow.size > def.outer_glow.size && fx.outer_glow.spread > def.outer_glow.spread, "{:?}", fx.outer_glow);
    assert_eq!(fx.outer_glow.color, def.outer_glow.color);
    assert_eq!(fx.inner_glow.choke, 25.0);
    assert!(fx.inner_glow.center);
    assert!(fx.inner_shadow.size > def.inner_shadow.size && fx.satin.size > def.satin.size && fx.bevel.size > def.bevel.size);
    // What the file leaves out takes the defaults.
    assert_eq!((fx.inner_shadow.mode, fx.outer_glow.mode, &fx.satin.color), (def.inner_shadow.mode, def.outer_glow.mode, &def.satin.color));
    assert_eq!(d.spreads[0].items[1].effects, def);

    let off =
        feather_fixture(r#"<TransparencySetting><SatinSetting Applied="false" Size="15"/><OuterGlowSetting Applied="false"/></TransparencySetting>"#);
    assert_eq!(off.spreads[0].items[0].effects, def);

    let rep = import_idml_report(
        &feather_fixture_zip(r#"<TransparencySetting><BevelAndEmbossSetting Applied="true" Style="Emboss" Size="10"/></TransparencySetting>"#),
        &|_| None,
    )
    .unwrap();
    assert!(rep.document.spreads[0].items[0].effects.bevel.on);
    assert!(rep.warnings.iter().any(|w| w.contains("Emboss") && w.contains("Bevel")), "{:?}", rep.warnings);

    // A satin blend mode or outer glow technique the model can't keep is reported, not dropped silently.
    let warnings = |satin: &str, glow: &str| {
        let t = format!(
            r#"<TransparencySetting><OuterGlowSetting Applied="true" Technique="{glow}"/><SatinSetting Applied="true" BlendMode="{satin}"/></TransparencySetting>"#
        );
        let rep = import_idml_report(&feather_fixture_zip(&t), &|_| None).unwrap();
        let fx = &rep.document.spreads[0].items[0].effects;
        assert!(fx.outer_glow.on && fx.satin.on, "{fx:?}");
        rep.warnings
    };
    let w = warnings("Screen", "Precise");
    assert!(w.iter().any(|w| w.contains("Satin") && w.contains("Screen")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("Outer Glow") && w.contains("Precise")), "{w:?}");
    let w = warnings("Multiply", "Softer");
    assert!(!w.iter().any(|w| w.contains("Satin") || w.contains("Outer Glow")), "{w:?}");

    // Non-default Bevel highlight/shadow blend modes and nonzero Soften warn; defaults do not.
    let bevel_warnings = |hi: &str, sh: &str, soften: &str| {
        let t = format!(
            r#"<TransparencySetting><BevelAndEmbossSetting Applied="true" Style="InnerBevel" HighlightBlendMode="{hi}" ShadowBlendMode="{sh}" Soften="{soften}"/></TransparencySetting>"#
        );
        let rep = import_idml_report(&feather_fixture_zip(&t), &|_| None).unwrap();
        assert!(rep.document.spreads[0].items[0].effects.bevel.on);
        rep.warnings
    };
    let w = bevel_warnings("Multiply", "Screen", "4");
    assert!(w.iter().any(|w| w.contains("Bevel") && w.contains("highlight") && w.contains("Multiply")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("Bevel") && w.contains("shadow") && w.contains("Screen")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("Bevel") && w.contains("soften")), "{w:?}");
    let w = bevel_warnings("Screen", "Multiply", "0");
    assert!(!w.iter().any(|w| w.contains("Bevel")), "{w:?}");
}

#[test]
fn shadows_glows_bevel_and_satin_round_trip() {
    use designcraft_doc::{Bevel, GlowTechnique, InnerGlow, InnerShadow, Item, ItemId, OuterGlow, Satin};
    let mut d = Document::new(&NewDocument::default());
    d.settings.global_light = 45.0;
    let lid = d.default_layer();
    let effects = designcraft_doc::Effects {
        inner_shadow: InnerShadow { on: true, distance: 3.0, size: 8.0, choke: 20.0, angle: 120.0, global_light: true, ..Default::default() },
        outer_glow: OuterGlow { on: true, size: 22.5, spread: 43.0, opacity: 0.5, ..Default::default() },
        inner_glow: InnerGlow { on: true, size: 15.0, choke: 25.0, center: true, technique: GlowTechnique::Precise, ..Default::default() },
        bevel: Bevel { on: true, size: 10.0, depth: 250.0, angle: 120.0, global_light: true, ..Default::default() },
        satin: Satin { on: true, size: 15.0, invert: true, ..Default::default() },
        ..Default::default()
    };
    let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, 40.0, 140.0, 120.0)));
    it.effects = effects.clone();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    let mut expected = effects;
    expected.inner_shadow.angle = 45.0;
    expected.inner_shadow.global_light = false;
    expected.bevel.angle = 45.0;
    expected.bevel.global_light = false;
    assert_eq!(back.spreads[0].items[0].effects, expected);
}

#[test]
fn imports_global_light_for_inner_shadow_and_bevel() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Preferences src="Resources/Preferences.xml"/>
          <idPkg:Spread src="Spreads/Spread_s.xml"/>
        </Document>"#;
    let prefs = r#"<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <TransparencyPreference BlendingSpace="RGB" GlobalLightAngle="45"/>
        </idPkg:Preferences>"#;
    let rect = |id: &str, inner: &str| {
        format!(
            r#"<Rectangle Self="{id}" ItemTransform="1 0 0 1 0 0">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
                <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <TransparencySetting>{inner}</TransparencySetting>
            </Rectangle>"#
        )
    };
    let spread = format!(
        r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="s">
            <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
            {}{}{}
          </Spread>
        </idPkg:Spread>"#,
        rect(
            "global",
            r#"<InnerShadowSetting Applied="true" UseGlobalLight="true" Angle="120"/>
               <BevelAndEmbossSetting Applied="true" UseGlobalLight="true" Angle="120"/>"#,
        ),
        rect(
            "local",
            r#"<InnerShadowSetting Applied="true" UseGlobalLight="false" Angle="120"/>
               <BevelAndEmbossSetting Applied="true" UseGlobalLight="false" Angle="35"/>"#,
        ),
        rect(
            "default_flag",
            r#"<InnerShadowSetting Applied="true" Angle="120"/>
               <BevelAndEmbossSetting Applied="true" Angle="120"/>"#,
        ),
    );
    let zip = zip_files(&[("designmap.xml", designmap), ("Resources/Preferences.xml", prefs), ("Spreads/Spread_s.xml", &spread)]);
    let d = import_idml(&zip).unwrap();
    assert_eq!(d.settings.global_light, 45.0);
    let global_fx = &d.spreads[0].items[0].effects;
    assert_eq!(global_fx.inner_shadow.angle, 45.0);
    assert!(!global_fx.inner_shadow.global_light);
    assert_eq!(global_fx.bevel.angle, 45.0);
    assert!(!global_fx.bevel.global_light);
    let local_fx = &d.spreads[0].items[1].effects;
    assert_eq!(local_fx.inner_shadow.angle, 120.0);
    assert!(!local_fx.inner_shadow.global_light);
    assert_eq!(local_fx.bevel.angle, 35.0);
    assert!(!local_fx.bevel.global_light);
    let default_fx = &d.spreads[0].items[2].effects;
    assert_eq!(default_fx.inner_shadow.angle, 120.0);
    assert_eq!(default_fx.bevel.angle, 45.0);
    assert!(!default_fx.bevel.global_light);
}

#[test]
fn object_style_warns_when_five_effects_are_dropped() {
    use designcraft_doc::{Effects, ObjectStyle, OuterGlow};
    let styles = r#"
      <ObjectStyle Self="ObjectStyle/Enabled" Name="Enabled">
        <TransparencySetting><InnerShadowSetting Applied="true" Size="8"/></TransparencySetting>
        <ObjectStyleObjectEffectsCategorySettings EnableInnerShadow="true"/>
      </ObjectStyle>
      <ObjectStyle Self="ObjectStyle/Disabled" Name="Disabled">
        <TransparencySetting><InnerShadowSetting Applied="true" Size="8"/></TransparencySetting>
        <ObjectStyleObjectEffectsCategorySettings EnableInnerShadow="false"/>
      </ObjectStyle>"#;
    let rep = import_idml_report(&inset_fixture_zip("", styles), &|_| None).unwrap();
    assert!(rep.warnings.iter().any(|w| w.contains("Enabled") && w.contains("Inner Shadow")), "{:?}", rep.warnings);
    assert!(!rep.warnings.iter().any(|w| w.contains("Disabled")), "{:?}", rep.warnings);

    let mut d = Document::new(&NewDocument::default());
    let effects = Effects { outer_glow: OuterGlow { on: true, ..Default::default() }, ..Default::default() };
    d.styles_mut().object.push(ObjectStyle { name: "GlowStyle".into(), effects: Some(effects), ..Default::default() });
    let (_, export_warnings) = export_idml_report(&d, &ExportOptions::default());
    assert!(export_warnings.iter().any(|w| w.contains("GlowStyle") && w.contains("Outer Glow")), "{export_warnings:?}");
}

/// One single-column text frame at (0, 0)-(300, 200) on page 1, beside a 100 pt wide rectangle
/// with a bounding-box wrap and `wrap_props` inside its `TextWrapPreference/Properties`.
fn custom_wrap_fixture(wrap_props: &str) -> Vec<u8> {
    let rect = |w: f64, h: f64| {
        format!(
            r#"<PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="0 0"/><PathPointType Anchor="0 {h}"/><PathPointType Anchor="{w} {h}"/><PathPointType Anchor="{w} 0"/></PathPointArray></GeometryPathType></PathGeometry>"#
        )
    };
    let spread = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Spread Self="sp1" PageCount="2" ItemTransform="1 0 0 1 0 0">
    <Page Self="p1" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350"/>
    <Page Self="p2" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>
    <TextFrame Self="t1" ParentStory="s1" PreviousTextFrame="n" NextTextFrame="n" ItemLayer="L1" ItemTransform="1 0 0 1 -450 -300">
      <Properties>{frame}</Properties>
    </TextFrame>
    <Rectangle Self="w" ItemLayer="L1" ItemTransform="1 0 0 1 -450 -300">
      <Properties>{obj}</Properties>
      <TextWrapPreference TextWrapMode="BoundingBoxTextWrap" TextWrapSide="BothSides"><Properties>{wrap_props}<TextWrapOffset Top="0" Left="0" Bottom="0" Right="0"/></Properties></TextWrapPreference>
    </Rectangle>
  </Spread>
</idPkg:Spread>"#,
        frame = rect(300.0, 200.0),
        obj = rect(100.0, 200.0),
    );
    let words = "wrap ".repeat(120);
    let story = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{words}</Content></CharacterStyleRange></ParagraphStyleRange></Story>
</idPkg:Story>"#
    );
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

/// The custom boundary: 40 pt wide, the full height of the 100 pt wide rectangle.
const NARROW_WRAP_PATH: &str = r#"<PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="0 0" LeftDirection="0 0" RightDirection="0 0"/><PathPointType Anchor="0 200" LeftDirection="0 200" RightDirection="0 200"/><PathPointType Anchor="40 200" LeftDirection="40 200" RightDirection="40 200"/><PathPointType Anchor="40 0" LeftDirection="40 0" RightDirection="40 0"/></PathPointArray></GeometryPathType></PathGeometry>"#;

fn wrapping_item(d: &Document) -> &designcraft_doc::Item {
    d.spreads[0].items.iter().find(|i| i.wrap.mode != designcraft_doc::WrapMode::None).unwrap()
}

/// Leftmost line start in the frame.
fn first_line_x(d: &Document) -> f64 {
    let sid = *d.stories.keys().next().unwrap();
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    assert!(cs.frames[0].lines.len() > 3);
    cs.frames[0].lines.iter().map(|l| l.x0).fold(f64::INFINITY, f64::min)
}

#[test]
fn custom_wrap_boundary_imports_composes_and_round_trips() {
    let plain = import_idml_with(&custom_wrap_fixture(""), &|_| None).unwrap();
    assert_eq!(wrapping_item(&plain).wrap.path, None);
    assert!(first_line_x(&plain) >= 100.0 - 1e-6, "the frame's bounds push text to x = 100");

    let d = import_idml_with(&custom_wrap_fixture(NARROW_WRAP_PATH), &|_| None).unwrap();
    let path = wrapping_item(&d).wrap.path.clone().unwrap();
    assert_eq!(path.bounds(), Some(Rect::new(0.0, 0.0, 40.0, 200.0)));
    let x = first_line_x(&d);
    assert!((40.0 - 1e-6..100.0).contains(&x), "lines start at the custom boundary's edge, not the frame's: {x}");

    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(wrapping_item(&back).wrap.path, Some(path));
}

#[test]
fn hostile_custom_wrap_boundary_is_dropped() {
    let nan = NARROW_WRAP_PATH.replacen(r#"Anchor="40 200""#, r#"Anchor="NaN 200""#, 1);
    let inf = NARROW_WRAP_PATH.replacen(r#"Anchor="40 200""#, r#"Anchor="inf 200""#, 1);
    let huge = format!(
        r#"<PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>{}</PathPointArray></GeometryPathType></PathGeometry>"#,
        r#"<PathPointType Anchor="1 1"/>"#.repeat(50_000)
    );
    let empty = r#"<PathGeometry><GeometryPathType PathOpen="false"><PathPointArray/></GeometryPathType></PathGeometry>"#;
    for props in [nan.as_str(), inf.as_str(), huge.as_str(), empty] {
        let d = import_idml_with(&custom_wrap_fixture(props), &|_| None).unwrap();
        let it = wrapping_item(&d);
        assert_eq!(it.wrap.mode, designcraft_doc::WrapMode::BoundingBox);
        assert_eq!(it.wrap.path, None);
        assert!(first_line_x(&d) >= 100.0 - 1e-6);
    }
}

/// A family name keeps its spaces ("Minion Pro " is a font of its own) and `FontStyle="Nothing"`
/// leaves the style to the paragraph, also after an export.
#[test]
fn applied_font_keeps_spaces_and_font_style_nothing_inherits() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
        <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Text%3aBody" FontStyle="Bold">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" FontStyle="Nothing"><Properties><AppliedFont type="string">DC Space </AppliedFont></Properties><Content>Spaced</Content></CharacterStyleRange>
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" FontStyle="$ID/Nothing"><Content> plain</Content></CharacterStyleRange>
        </ParagraphStyleRange></Story></idPkg:Story>"#;
    let check = |d: &Document| {
        let s = d.stories.values().find(|s| s.text.contains("Spaced")).unwrap();
        let (_, base) = d.styles.resolve_para(&s.paras[0]);
        let runs: Vec<_> = s.runs().map(|(_, f)| f.clone()).collect();
        assert_eq!(runs[0].over.font_family.as_deref(), Some("DC Space "));
        for f in &runs {
            assert_eq!(d.styles.resolve_char(&base, f).font_style, "Bold", "the enclosing range's style");
        }
    };
    let d = import_idml(&fixture_with_story(story)).unwrap();
    check(&d);
    check(&import_idml(&export_idml(&d)).unwrap());
}

fn tracked_story(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">{body}</Story>
</idPkg:Story>"#
    )
}

const CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#;

#[test]
fn tracked_deleted_text_takes_no_room_and_round_trips() {
    let psr = r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">"#;
    let kwn = r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle" KeepWithNext="2">"#;
    let tracked = tracked_story(&format!(
        r#"{psr}{CSR}<Content>The first paragraph keeps a </Content><Change Self="c1" ChangeType="DeletedText"><Content>deleted </Content></Change><Content>word.</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
{kwn}{CSR}<Change Self="c2" ChangeType="DeletedText"><Br/></Change></CharacterStyleRange></ParagraphStyleRange>
{psr}{CSR}<Change Self="c3" ChangeType="InsertedText"><Content>New </Content></Change><Content>second paragraph.</Content></CharacterStyleRange></ParagraphStyleRange>"#
    ));
    let plain = tracked_story(&format!(
        r#"{psr}{CSR}<Content>The first paragraph keeps a word.</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
{psr}{CSR}<Content>New second paragraph.</Content></CharacterStyleRange></ParagraphStyleRange>"#
    ));
    let lines = |d: &Document| {
        let sid = *d.stories.keys().next().unwrap();
        let cs = designcraft_compose::compose_story(d, sid, &Default::default());
        cs.frames.iter().flat_map(|f| f.lines.iter().map(|l| (l.baseline, l.x0, l.end_x))).collect::<Vec<_>>()
    };
    let d = import_idml_with(&fixture_with_story(&tracked), &|_| None).unwrap();
    let story = d.stories.values().next().unwrap();
    assert_eq!(story.text, "The first paragraph keeps a deleted word.\n\nNew second paragraph.");
    let marks = |s: &designcraft_doc::Story| s.runs().map(|(r, f)| (s.text[r].to_string(), f.over.change)).collect::<Vec<_>>();
    use designcraft_doc::ChangeMark::{Deleted, Inserted};
    let want = vec![
        ("The first paragraph keeps a ".to_string(), None),
        ("deleted ".to_string(), Some(Deleted)),
        ("word.\n".to_string(), None),
        ("\n".to_string(), Some(Deleted)),
        ("New ".to_string(), Some(Inserted)),
        ("second paragraph.".to_string(), None),
    ];
    assert_eq!(marks(story), want);
    let reference = import_idml_with(&fixture_with_story(&plain), &|_| None).unwrap();
    let expected = lines(&reference);
    assert!(expected.len() >= 2);
    assert_eq!(lines(&d), expected);
    // Export writes the changes back as `Change` elements.
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(marks(back.stories.values().next().unwrap()), want);
}

#[test]
fn same_para_style_spacing_imports_and_round_trips() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" SameParaStyleSpacing="0">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Gap</Content><Br/></CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]" SameParaStyleSpacing="Nothing">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Ignore</Content></CharacterStyleRange>
    </ParagraphStyleRange></Story></idPkg:Story>"#;
    let d = import_idml(&fixture_with_story(story)).unwrap();
    let st = d.stories.values().find(|s| s.text.contains("Gap")).unwrap();
    assert_eq!(st.paras[0].para.same_para_style_spacing, Some(Some(0.0)));
    // Ignore is an explicit "off", not an unset value.
    assert_eq!(st.paras[1].para.same_para_style_spacing, Some(None));
    let back = import_idml(&export_idml(&d)).unwrap();
    let b = back.stories.values().find(|s| s.text.contains("Gap")).unwrap();
    assert_eq!(b.paras[0].para.same_para_style_spacing, Some(Some(0.0)));
    // The explicit Ignore survives the round trip too.
    assert_eq!(b.paras[1].para.same_para_style_spacing, Some(None));
}

/// SameParaStyleSpacing set as a `Properties` element on the based-on style (`Normal`) reaches
/// the headings: consecutive headings sit one leading apart. SetIgnore keeps the usual spacing.
#[test]
fn same_para_style_spacing_from_a_based_on_style_element_closes_the_gap() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <RootCharacterStyleGroup Self="rc">
    <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
  </RootCharacterStyleGroup>
  <RootParagraphStyleGroup Self="rp">
    <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12">
      <Properties><AppliedFont type="string">Source Serif 4</AppliedFont><Leading type="unit">13</Leading></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/$ID/NormalParagraphStyle" Name="$ID/NormalParagraphStyle">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn><SameParaStyleSpacing type="unit">0</SameParaStyleSpacing></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Heading" Name="Heading" SpaceBefore="18" SpaceAfter="4.5">
      <Properties><BasedOn type="object">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Loose" Name="Loose" SpaceBefore="18" SpaceAfter="4.5">
      <Properties><BasedOn type="object">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn><SameParaStyleSpacing type="enumeration">SetIgnore</SameParaStyleSpacing></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>
</idPkg:Styles>"#;
    let para = |style: &str, text: &str| {
        format!(
            r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/{style}"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>{text}</Content><Br/></CharacterStyleRange></ParagraphStyleRange>"#
        )
    };
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">{}{}{}{}</Story></idPkg:Story>"#,
        para("Heading", "One"),
        para("Heading", "Two"),
        para("Loose", "Three"),
        para("Loose", "Four")
    );
    let d = import_idml(&fixture_with_table_styles(styles, &story)).unwrap();
    let sid = d.stories.iter().find(|(_, s)| s.text.contains("One")).map(|(id, _)| *id).unwrap();
    let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
    let baseline = |para: usize| cs.frames[0].lines.iter().find(|l| l.para == para).unwrap().baseline;
    assert!((baseline(1) - baseline(0) - 13.0).abs() < 1e-6, "{} {}", baseline(0), baseline(1));
    assert!((baseline(3) - baseline(2) - 13.0 - 4.5 - 18.0).abs() < 1e-6, "{} {}", baseline(2), baseline(3));
}

/// Composed lines (baseline, left, right) of the only story.
fn story_lines(d: &Document) -> Vec<(f64, f64, f64)> {
    let sid = *d.stories.keys().next().unwrap();
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    cs.frames.iter().flat_map(|f| f.lines.iter().map(|l| (l.baseline, l.x0, l.end_x))).collect()
}

const PSR: &str = r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">"#;

/// Lays out like the same story without the deleted paragraph.
fn assert_deleted_para_takes_no_room(deleted: &str, deleted_text: &str) {
    let tracked = tracked_story(&format!(
        r#"{PSR}{CSR}<Content>First live paragraph.</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
{deleted}
{PSR}{CSR}<Content>Second live paragraph.</Content></CharacterStyleRange></ParagraphStyleRange>"#
    ));
    let plain = tracked_story(&format!(
        r#"{PSR}{CSR}<Content>First live paragraph.</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
{PSR}{CSR}<Content>Second live paragraph.</Content></CharacterStyleRange></ParagraphStyleRange>"#
    ));
    let d = import_idml_with(&fixture_with_story(&tracked), &|_| None).unwrap();
    let story = d.stories.values().next().unwrap();
    let marks: Vec<_> = story.runs().map(|(r, f)| (story.text[r].to_string(), f.over.change)).collect();
    let want = vec![
        ("First live paragraph.\n".to_string(), None),
        (deleted_text.to_string(), Some(designcraft_doc::ChangeMark::Deleted)),
        ("Second live paragraph.".to_string(), None),
    ];
    assert_eq!(marks, want);
    let expected = story_lines(&import_idml_with(&fixture_with_story(&plain), &|_| None).unwrap());
    assert_eq!(expected.len(), 2);
    assert_eq!(story_lines(&d), expected);
}

#[test]
fn tracked_deleted_paragraph_range_stays_deleted() {
    assert_deleted_para_takes_no_room(
        &format!(
            r#"<Change Self="c1" ChangeType="DeletedText">{PSR}{CSR}<Content>Deleted text</Content><Br/></CharacterStyleRange></ParagraphStyleRange></Change>"#
        ),
        "Deleted text\n",
    );
}

#[test]
fn tracked_deleted_frame_break_does_not_break() {
    let fb = "\u{E003}";
    let nf = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" ParagraphBreakType="NextFrame">"#;
    // The change around the paragraph range.
    assert_deleted_para_takes_no_room(
        &format!(
            r#"<Change Self="c1" ChangeType="DeletedText">{PSR}{CSR}<Content>Gone</Content></CharacterStyleRange>{nf}<Br/></CharacterStyleRange></ParagraphStyleRange></Change>"#
        ),
        &format!("Gone{fb}\n"),
    );
    // The change inside the character range.
    assert_deleted_para_takes_no_room(
        &format!(
            r#"{PSR}{nf}<Change Self="c1" ChangeType="DeletedText"><Content>Gone</Content><Br/></Change></CharacterStyleRange></ParagraphStyleRange>"#
        ),
        &format!("Gone{fb}\n"),
    );
}

#[test]
fn live_frame_break_before_deleted_paragraph_still_breaks() {
    let nf = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" ParagraphBreakType="NextFrame">"#;
    let first =
        format!(r#"{PSR}{CSR}<Content>First live paragraph.</Content></CharacterStyleRange>{nf}<Br/></CharacterStyleRange></ParagraphStyleRange>"#);
    let second = format!(r#"{PSR}{CSR}<Content>Second live paragraph.</Content></CharacterStyleRange></ParagraphStyleRange>"#);
    let deleted = format!(
        r#"<Change Self="c1" ChangeType="DeletedText">{PSR}{CSR}<Content>Gone</Content><Br/></CharacterStyleRange></ParagraphStyleRange></Change>"#
    );
    let import = |body: String| import_idml_with(&fixture_with_story(&tracked_story(&body)), &|_| None).unwrap();
    let reference = import(format!("{first}\n{second}"));
    let sid = *reference.stories.keys().next().unwrap();
    let per_frame: Vec<usize> =
        designcraft_compose::compose_story(&reference, sid, &Default::default()).frames.iter().map(|f| f.lines.len()).collect();
    assert!(per_frame.first() == Some(&1) && per_frame.get(1).is_some_and(|n| *n > 0), "the break sends the second paragraph on");
    let expected = story_lines(&reference);
    assert_eq!(story_lines(&import(format!("{first}\n{deleted}\n{second}"))), expected);
}

#[test]
fn vertical_balance_columns_balances_the_imported_frame() {
    let text = "Balanced columns end at about the same depth when the story ends in the frame. ".repeat(4);
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Spread src="Spreads/Spread_s.xml"/>
          <idPkg:Story src="Stories/Story_s1.xml"/>
        </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="s">
            <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
            <TextFrame Self="f" ParentStory="s1">
              <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                <PathPointType Anchor="0 0"/><PathPointType Anchor="0 150"/>
                <PathPointType Anchor="300 150"/><PathPointType Anchor="300 0"/>
              </PathPointArray></GeometryPathType></PathGeometry></Properties>
              <TextFramePreference TextColumnCount="2" TextColumnGutter="12" VerticalBalanceColumns="true"/>
            </TextFrame>
          </Spread>
        </idPkg:Spread>"#;
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
          <ParagraphStyleRange><CharacterStyleRange><Content>{text}</Content></CharacterStyleRange></ParagraphStyleRange>
        </Story></idPkg:Story>"#
    );
    let mut d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread), ("Stories/Story_s1.xml", &story)])).unwrap();
    let sid = *d.stories.keys().next().unwrap();
    let per_column = |d: &Document| {
        let cs = designcraft_compose::compose_story(d, sid, &Default::default());
        assert!(!cs.is_overset());
        let ft = &cs.frames[0];
        [0, 1].map(|c| ft.lines.iter().filter(|l| l.column == c).count())
    };
    let on = per_column(&d);
    assert!(on[1] > 0 && on[0] - on[1] <= 1, "balanced: {on:?}");
    let fid = d.stories[&sid].frames[0];
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.balance_columns = false;
    let off = per_column(&d);
    assert!(off[0] > off[1] + 1, "unbalanced: {off:?}");
}

#[test]
fn type_on_a_path_keeps_its_start_and_end_brackets() {
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    for end in [Some(250.0), None] {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let id = designcraft_doc::ItemId(d.alloc());
        let line = PathData::single(SubPath::new(vec![Anchor::corner(Point::new(100.0, 300.0)), Anchor::corner(Point::new(500.0, 300.0))], false));
        let mut it = designcraft_doc::Item::new(id, lid, Shape::GraphicLine, line);
        let sid = designcraft_doc::StoryId(d.alloc());
        let mut tf = designcraft_doc::TextFrame { story: sid, options: Default::default() };
        tf.options.path = Some(designcraft_doc::PathType { start: 30.0, end, ..Default::default() });
        it.content = designcraft_doc::Content::Text(tf);
        let mut story = designcraft_doc::Story::with_text(sid, "Along", Default::default());
        story.frames = vec![id];
        d.stories.insert(sid, std::sync::Arc::new(story));
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        let back = import_idml(&export_idml(&d)).unwrap();
        let pt = back.spreads[0].items[0].text_frame().unwrap().options.path.clone().unwrap();
        assert!((pt.start - 30.0).abs() < 1e-6, "{pt:?}");
        assert_eq!(pt.end.map(|e| e.round()), end, "an end bracket at the path's end is no end bracket");
    }
}

/// A `.indd` whose text-on-path the converter writes as a `TextFrame` item (its own
/// `ParentStory` an empty story) with the real text in a nested `TextPath` child: the text
/// must survive import, not be dropped with the empty `ParentStory` (#3522).
#[test]
fn text_on_a_path_written_as_a_text_frame_keeps_its_text() {
    let designmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Story src="Stories/Story_empty.xml"/>
  <idPkg:Story src="Stories/Story_text.xml"/>
  <idPkg:Spread src="Spreads/Spread_s.xml"/>
</Document>"#;
    let spread = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s">
    <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
    <TextFrame Self="f" ParentStory="empty">
      <Properties><PathGeometry><GeometryPathType PathOpen="true"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="300 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <TextPath Self="tp" ParentStory="text" PathAlignment="CenterPathAlignment" StartBracket="12" EndBracket="200"/>
    </TextFrame>
  </Spread>
</idPkg:Spread>"#;
    let empty = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="empty"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"/>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="text"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Along the curve</Content></CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let d = import_idml(&zip_files(&[
        ("designmap.xml", designmap),
        ("Spreads/Spread_s.xml", spread),
        ("Stories/Story_empty.xml", empty),
        ("Stories/Story_text.xml", text),
    ]))
    .unwrap();
    let item = &d.spreads[0].items[0];
    let tf = item.text_frame().expect("the path is a text frame");
    let pt = tf.options.path.as_ref().expect("the text follows the path");
    assert!((pt.start - 12.0).abs() < 1e-6, "{pt:?}");
    assert_eq!(d.stories[&tf.story].text, "Along the curve", "the TextPath's story is kept, not the empty ParentStory");
    assert!(d.stories[&tf.story].frames.contains(&item.id), "the frame is threaded into the path story");
    assert!(d.stories.values().all(|s| !s.text.is_empty()), "the frame's empty own story is not left behind without a frame");
}

/// An anchored frame is read while its host story is parsed, before the frame's own empty
/// story and the path story (listed after the host) are: the path text must still be used,
/// without a warning that body text was dropped.
#[test]
fn anchored_text_on_a_path_listed_before_its_stories_keeps_its_text() {
    let designmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Story src="Stories/Story_host.xml"/>
  <idPkg:Story src="Stories/Story_empty.xml"/>
  <idPkg:Story src="Stories/Story_text.xml"/>
  <idPkg:Spread src="Spreads/Spread_s.xml"/>
</Document>"#;
    let spread = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s">
    <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
    <TextFrame Self="hostframe" ParentStory="host" ItemTransform="1 0 0 1 0 0">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/><PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
    </TextFrame>
  </Spread>
</idPkg:Spread>"#;
    let host = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="host"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
      <Content>See </Content>
      <TextFrame Self="inl" ParentStory="empty" ItemTransform="1 0 0 1 0 0">
        <Properties><PathGeometry><GeometryPathType PathOpen="true"><PathPointArray>
          <PathPointType Anchor="0 0"/><PathPointType Anchor="60 0"/>
        </PathPointArray></GeometryPathType></PathGeometry></Properties>
        <AnchoredObjectSetting AnchoredPosition="InlinePosition"/>
        <TextPath Self="tp" ParentStory="text" PathAlignment="CenterPathAlignment" StartBracket="3"/>
      </TextFrame>
    </CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let empty = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="empty"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"/>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="text"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Along</Content></CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let r = import_idml_report(
        &zip_files(&[
            ("designmap.xml", designmap),
            ("Spreads/Spread_s.xml", spread),
            ("Stories/Story_host.xml", host),
            ("Stories/Story_empty.xml", empty),
            ("Stories/Story_text.xml", text),
        ]),
        &|_| None,
    )
    .unwrap();
    let d = r.document;
    d.check().unwrap();
    let anchored = d.stories.values().flat_map(|s| s.objects.iter()).find(|o| o.item.text_frame().is_some()).expect("the anchored frame");
    let tf = anchored.item.text_frame().unwrap();
    let pt = tf.options.path.as_ref().expect("the anchored frame's text follows the path");
    assert!((pt.start - 3.0).abs() < 1e-6, "{pt:?}");
    assert_eq!(d.stories[&tf.story].text, "Along");
    assert!(!r.warnings.iter().any(|w| w.contains("type on path")), "no false body-text warning: {:?}", r.warnings);
}

/// A TextFrame that has body text in its ParentStory AND a TextPath child: the body
/// text is kept and the path text is dropped with a warning, rather than losing either
/// silently.
#[test]
fn text_frame_with_both_body_and_path_text_keeps_body() {
    let designmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Story src="Stories/Story_body.xml"/>
  <idPkg:Story src="Stories/Story_path.xml"/>
  <idPkg:Spread src="Spreads/Spread_s.xml"/>
</Document>"#;
    let spread = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s">
    <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
    <TextFrame Self="f" ParentStory="body">
      <Properties><PathGeometry><GeometryPathType PathOpen="true"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="300 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <TextPath Self="tp" ParentStory="path" PathAlignment="CenterPathAlignment" StartBracket="12" EndBracket="200"/>
    </TextFrame>
  </Spread>
</idPkg:Spread>"#;
    let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="body"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Body text here</Content></CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let path_text = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="path"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Along the curve</Content></CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let imported = import_idml_report(
        &zip_files(&[
            ("designmap.xml", designmap),
            ("Spreads/Spread_s.xml", spread),
            ("Stories/Story_body.xml", body),
            ("Stories/Story_path.xml", path_text),
        ]),
        &|_| None,
    )
    .unwrap();
    let d = imported.document;
    let warnings = imported.warnings;
    // Body text should be kept
    let item = &d.spreads[0].items[0];
    let tf = item.text_frame().expect("the path is a text frame");
    assert_eq!(d.stories[&tf.story].text, "Body text here", "body text is kept");
    // ...and the frame is threaded into the body story.
    assert!(d.stories[&tf.story].frames.contains(&item.id), "the frame is threaded into the body story");
    // When body text is kept, the path options should NOT be present (path text was dropped)
    assert!(tf.options.path.is_none(), "path options should not be kept when body text is kept");
    // Warning should be in import report
    assert!(warnings.iter().any(|w| w.contains("type on path") && w.contains("dropping path text")), "warns about dropped path text: {:?}", warnings);
}

#[test]
fn type_on_a_path_alignment_names() {
    use designcraft_doc::PathAlign as A;
    for (align, name) in [
        (A::Baseline, "BaselineTextAlignment"),
        (A::Ascender, "AscenderTextAlignment"),
        (A::Descender, "DescenderTextAlignment"),
        (A::Center, "CenterTextAlignment"),
    ] {
        assert_eq!(crate::names::path_align_out(align), name);
        assert_eq!(crate::names::path_align_in(name), Some(align));
        // Older DesignCraft exports.
        assert_eq!(crate::names::path_align_in(&name.replace("TextAlignment", "Alignment")), Some(align));
    }
    let designmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Story src="Stories/Story_path.xml"/>
  <idPkg:Spread src="Spreads/Spread_s.xml"/>
</Document>"#;
    let spread = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s">
    <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
    <Polygon Self="f">
      <Properties><PathGeometry><GeometryPathType PathOpen="true"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="300 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <TextPath Self="tp" ParentStory="path" TextAlignment="SomethingElse"/>
    </Polygon>
  </Spread>
</idPkg:Spread>"#;
    let path_text = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="path"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Along the curve</Content></CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    for (value, align, warns) in [("AscenderTextAlignment", A::Ascender, false), ("SomethingElse", A::Baseline, true)] {
        let spread = spread.replace("SomethingElse", value);
        let imported = import_idml_report(
            &zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread.as_str()), ("Stories/Story_path.xml", path_text)]),
            &|_| None,
        )
        .unwrap();
        let tf = imported.document.spreads[0].items[0].text_frame().expect("the path is a text frame");
        assert_eq!(tf.options.path.as_ref().map(|p| p.align), Some(align));
        assert_eq!(imported.warnings.iter().any(|w| w.contains("unknown alignment")), warns, "{:?}", imported.warnings);
    }
}

/// A TextFrame whose own story holds only a table, with a TextPath child naming another story:
/// the table is body content, so the frame keeps it and the path text is dropped with a warning.
#[test]
fn text_frame_with_only_a_table_and_a_text_path_keeps_the_table() {
    let designmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Story src="Stories/Story_body.xml"/>
  <idPkg:Story src="Stories/Story_path.xml"/>
  <idPkg:Spread src="Spreads/Spread_s.xml"/>
</Document>"#;
    let spread = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s">
    <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
    <TextFrame Self="f" ParentStory="body">
      <Properties><PathGeometry><GeometryPathType PathOpen="true"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="300 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <TextPath Self="tp" ParentStory="path" PathAlignment="CenterPathAlignment" StartBracket="12"/>
    </TextFrame>
  </Spread>
</idPkg:Spread>"#;
    let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="body"><ParagraphStyleRange><CharacterStyleRange><Table Self="tb" StartRowFillCount="1">
    <Row Self="r0" Name="0"/><Column Self="c0" Name="0"/><Cell Self="ce" Name="0:0"/></Table></CharacterStyleRange></ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let path_text = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="path"><ParagraphStyleRange><CharacterStyleRange><Content>Along</Content></CharacterStyleRange></ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let imported = import_idml_report(
        &zip_files(&[
            ("designmap.xml", designmap),
            ("Spreads/Spread_s.xml", spread),
            ("Stories/Story_body.xml", body),
            ("Stories/Story_path.xml", path_text),
        ]),
        &|_| None,
    )
    .unwrap();
    let d = imported.document;
    let item = &d.spreads[0].items[0];
    let tf = item.text_frame().expect("the frame is a text frame");
    let story = &d.stories[&tf.story];
    assert!(!story.tables.is_empty(), "the frame keeps its table");
    assert!(story.frames.contains(&item.id), "the frame is threaded into the body story");
    assert!(tf.options.path.is_none(), "the path text is dropped");
    assert!(imported.warnings.iter().any(|w| w.contains("type on path") && w.contains("dropping path text")), "{:?}", imported.warnings);
}

/// A TextFrame whose TextPath child names the frame's own, non-empty story: the text is
/// set along the path, not in the frame's rectangle, and the frame stays in the thread.
#[test]
fn text_frame_and_text_path_sharing_a_story_keep_the_path() {
    let designmap = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Story src="Stories/Story_text.xml"/>
  <idPkg:Spread src="Spreads/Spread_s.xml"/>
</Document>"#;
    let spread = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s">
    <Page Self="p" GeometricBounds="0 0 400 400" ItemTransform="1 0 0 1 0 0"/>
    <TextFrame Self="f" ParentStory="text">
      <Properties><PathGeometry><GeometryPathType PathOpen="true"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="300 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <TextPath Self="tp" ParentStory="text" PathAlignment="CenterPathAlignment" StartBracket="12" EndBracket="200"/>
    </TextFrame>
  </Spread>
</idPkg:Spread>"#;
    let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Story Self="text"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
    <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Along the curve</Content></CharacterStyleRange>
  </ParagraphStyleRange></Story>
</idPkg:Story>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread), ("Stories/Story_text.xml", text)])).unwrap();
    let item = &d.spreads[0].items[0];
    let tf = item.text_frame().expect("the path is a text frame");
    let pt = tf.options.path.as_ref().expect("the text follows the path");
    assert!((pt.start - 12.0).abs() < 1e-6, "{pt:?}");
    assert_eq!(d.stories[&tf.story].text, "Along the curve", "the shared story is kept");
    assert!(d.stories[&tf.story].frames.contains(&item.id), "the frame is threaded into the shared story");
}

/// Based on Parent travels as the parent pages' `AppliedMaster`; a cycle in a file is broken on
/// import with a warning.
#[test]
fn parent_based_on_round_trips_and_cycles_are_broken() {
    let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
    let a = d.parents[0].id;
    let b = d.add_parent("B", "Opening", 2, 12.0, designcraft_doc::Margins::uniform(36.0));
    d.add_parent("C", "Closing", 2, 12.0, designcraft_doc::Margins::uniform(36.0));
    let set = |d: &mut Document, pi: usize, on| std::sync::Arc::make_mut(&mut d.parents[pi]).parent.as_mut().unwrap().based_on = on;
    set(&mut d, 1, Some(a));
    set(&mut d, 2, Some(b));
    let back = import_idml(&export_idml(&d)).unwrap();
    let base_of = |d: &Document, pi: usize| {
        let b = d.parents[pi].parent.as_ref().unwrap().based_on?;
        d.parents.iter().find(|p| p.id == b).and_then(|p| p.parent.as_ref()).map(|i| i.prefix.clone())
    };
    assert_eq!((base_of(&back, 0), base_of(&back, 1), base_of(&back, 2)), (None, Some("A".into()), Some("B".into())));

    set(&mut d, 0, Some(b));
    let r = import_idml_report(&export_idml(&d), &|_| None).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("A-Parent") && w.contains("cycle")), "{:?}", r.warnings);
    assert_eq!((base_of(&r.document, 0), base_of(&r.document, 1)), (None, Some("A".into())));
}

#[test]
fn object_style_effects_round_trip() {
    use designcraft_doc::{DropShadow, Effects, ObjectStyle};
    let mut d = Document::new(&NewDocument::default());
    let fx = Effects {
        drop_shadow: DropShadow { on: true, distance: 5.0, size: 12.0, opacity: 0.28, ..Default::default() },
        feather: 3.0,
        ..Default::default()
    };
    d.styles_mut().object.push(ObjectStyle { name: "Photo".into(), effects: Some(fx.clone()), ..Default::default() });
    d.styles_mut().object.push(ObjectStyle { name: "Plain".into(), fill: Some(Fill::swatch("Black")), ..Default::default() });
    let rounded = designcraft_geom::corners::CornerOptions::uniform(designcraft_geom::corners::CornerShape::Rounded, 9.0);
    d.styles_mut().object.push(ObjectStyle { name: "Rounded".into(), corners: Some(rounded), ..Default::default() });
    let lid = d.default_layer();
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = designcraft_doc::Item::new(id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(40.0, 40.0, 140.0, 140.0)));
    it.object_style = "Photo".into();
    it.effects = fx.clone();
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    // A frame that turned the style's effects off writes them off, so it doesn't take the style's.
    let id = designcraft_doc::ItemId(d.alloc());
    let mut off = designcraft_doc::Item::new(id, lid, Shape::Rectangle, shapes::rectangle(Rect::new(200.0, 40.0, 300.0, 140.0)));
    off.object_style = "Photo".into();
    d.insert_item(SpreadRef::Doc(0), off, None).unwrap();

    let bytes = export_idml(&d);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let mut spreads = String::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        if f.name().unwrap().starts_with("Spreads/") {
            std::io::Read::read_to_string(&mut f, &mut spreads).unwrap();
        }
    }
    assert!(spreads.contains(r#"<DropShadowSetting Mode="None""#) && spreads.contains(r#"<FeatherSetting Mode="None""#), "{spreads}");
    let back = import_idml(&bytes).unwrap();
    let style = |n: &str| back.styles.object.iter().find(|s| s.name == n).unwrap();
    let got = style("Photo").effects.clone().unwrap();
    let ds = &got.drop_shadow;
    assert!(ds.on && ds.size == 12.0 && (ds.opacity - 0.28).abs() < 1e-6, "{ds:?}");
    assert!((ds.distance - 5.0).abs() < 1e-6 && (ds.angle - DropShadow::default().angle).abs() < 1e-6, "{ds:?}");
    assert_eq!(got.feather, 3.0);
    assert!(style("Plain").effects.is_none());
    // Corner options (Stroke & Corner Options).
    assert_eq!(style("Rounded").corners, Some(rounded));
    assert_eq!(style("Plain").corners, None);
    // The frame's effects are the style's, so it follows later edits of the style.
    let frames: Vec<_> = back.spreads[0].items.iter().filter(|i| i.object_style == "Photo").collect();
    assert_eq!(frames[0].effects, got);
    assert_eq!(frames[1].effects, Effects::default());
}

/// Transparency per level (FND-FX-S17): the stroke, fill and text levels, the graphic level and a
/// group's Isolate Blending and Knockout Group come back from an IDML round trip. The tinted,
/// half-transparent text-frame background is the case from #3124 (matthewyang204).
#[test]
fn transparency_levels_and_knockout_groups_round_trip() {
    use designcraft_color::BlendMode;
    use designcraft_doc::{Content, DropShadow, Effects, GradientFeather, Graphic, Item, ItemId, Transparency};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (text, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 110.0, 50.0), lid, "H", ParaFormat::default()).unwrap();
    let feathered = Effects { gradient_feather: GradientFeather { on: true, ..Default::default() }, ..Default::default() };
    {
        let it = d.item_mut(text).unwrap();
        it.fill = Fill { tint: 0.5, ..Fill::swatch(designcraft_color::swatch::BLACK) };
        it.effects = feathered.clone();
        it.levels.fill = Transparency { opacity: 0.5, blend: BlendMode::Multiply, effects: feathered.clone() };
        it.levels.stroke = Transparency { opacity: 0.3, ..Default::default() };
        it.levels.text = Transparency {
            effects: Effects { drop_shadow: DropShadow { on: true, ..Default::default() }, ..Default::default() },
            ..Default::default()
        };
    }
    let asset = designcraft_doc::AssetId(d.alloc());
    let asset = d.add_asset(designcraft_doc::Asset {
        id: asset,
        name: "tick.png".into(),
        mime: "image/png".into(),
        data: designcraft_doc::AssetData::embedded(vec![1, 2, 3]),
        ..Default::default()
    });
    let mut photo = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(200.0, 10.0, 300.0, 110.0)));
    photo.content = Content::Graphic(Graphic {
        transparency: Box::new(Transparency { opacity: 0.4, blend: BlendMode::Screen, ..Default::default() }),
        layer_options: None,
        asset,
        size: (100.0, 100.0),
        xf: designcraft_geom::Affine::IDENTITY,
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    d.insert_item(SpreadRef::Doc(0), photo, None).unwrap();
    let square = |d: &mut Document, x: f64| {
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(x, 200.0, x + 50.0, 250.0)));
        it.fill = Fill::swatch(designcraft_color::swatch::BLACK);
        std::sync::Arc::new(it)
    };
    let items = vec![square(&mut d, 10.0), square(&mut d, 40.0)];
    let mut group = Item::new(ItemId(d.alloc()), lid, Shape::Group, Default::default());
    group.content = Content::Group { items };
    group.knockout = true;
    group.isolate = true;
    d.insert_item(SpreadRef::Doc(0), group, None).unwrap();

    let bytes = export_idml(&d);
    // The object and fill levels' gradient feather stops keep ids of their own.
    let spreads = zip_text(&bytes, "Spreads/");
    let stops: Vec<&str> = spreads.split("<OpacityGradientStop Self=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
    assert!(stops.len() >= 4, "{spreads}");
    assert!(stops.iter().enumerate().all(|(i, s)| !stops[..i].contains(s)), "{stops:?}");

    let back = import_idml(&bytes).unwrap();
    let items = &back.spreads[0].items;
    let before = d.item(text).unwrap();
    let after = items.iter().find(|i| i.is_text_frame()).unwrap();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    assert!(near(after.levels.fill.opacity, before.levels.fill.opacity) && after.levels.fill.blend == before.levels.fill.blend, "{:?}", after.levels);
    assert!(after.levels.fill.effects.gradient_feather.on && after.effects.gradient_feather.on, "{:?}", after.levels);
    assert!(near(after.levels.stroke.opacity, before.levels.stroke.opacity), "{:?}", after.levels);
    assert!(after.levels.text.effects.drop_shadow.on && near(after.levels.text.opacity, 1.0), "{:?}", after.levels);
    // The fill level's opacity stays apart from the fill's tint and the object's opacity.
    assert!(near(after.fill.tint, before.fill.tint) && near(after.opacity, before.opacity), "{after:?}");
    let graphic = items.iter().find_map(|i| i.graphic()).unwrap();
    assert!(near(graphic.transparency.opacity, 0.4) && graphic.transparency.blend == BlendMode::Screen, "{:?}", graphic.transparency);
    let group = items.iter().find(|i| i.is_group()).unwrap();
    assert!(group.knockout && group.isolate, "{group:?}");
    assert!(group.children().iter().all(|c| !c.knockout && !c.isolate));
}

#[test]
fn object_style_effects_import_by_category_and_based_on() {
    let styles = r#"
      <ObjectStyle Self="ObjectStyle/Base" Name="Base">
        <TransparencySetting>
          <DropShadowSetting Mode="Drop" XOffset="3" YOffset="4" Size="9" Opacity="50"/>
          <FeatherSetting Mode="Standard" Width="6"/>
        </TransparencySetting>
        <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true" EnableFeather="false"/>
      </ObjectStyle>
      <ObjectStyle Self="ObjectStyle/Child" Name="Child">
        <Properties><BasedOn type="object">ObjectStyle/Base</BasedOn></Properties>
        <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true" EnableFeather="true"/>
      </ObjectStyle>
      <ObjectStyle Self="ObjectStyle/Off" Name="Off">
        <TransparencySetting><DropShadowSetting Mode="Drop" Size="9"/></TransparencySetting>
        <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="false" EnableFeather="false"/>
      </ObjectStyle>
      <ObjectStyle Self="ObjectStyle/Loop" Name="Loop">
        <Properties><BasedOn type="object">ObjectStyle/Loop</BasedOn></Properties>
        <ObjectStyleObjectEffectsCategorySettings EnableDropShadow="true"/>
      </ObjectStyle>"#;
    let d = inset_fixture("", styles);
    let fx = |n: &str| d.styles.object.iter().find(|s| s.name == n).unwrap().effects.clone();
    let base = fx("Base").unwrap();
    assert!(base.drop_shadow.on && base.drop_shadow.size == 9.0 && (base.drop_shadow.distance - 5.0).abs() < 1e-9);
    assert_eq!(base.feather, 0.0, "EnableFeather=false");
    assert_eq!(base.drop_shadow.mode, designcraft_color::BlendMode::Normal, "no BlendMode: Normal, as earlier exports rendered");
    let child = fx("Child").unwrap();
    assert_eq!((child.drop_shadow.size, child.feather), (9.0, 6.0), "settings from the BasedOn style");
    assert!(fx("Off").is_none());
    assert!(!fx("Loop").unwrap().drop_shadow.on);
}

#[test]
fn a_strokes_gradient_vector_round_trips() {
    let mut d = designcraft_doc::Document::new(&designcraft_doc::build::NewDocument::default());
    let id = designcraft_doc::ItemId(d.alloc());
    let mut it = designcraft_doc::Item::new(
        id,
        d.default_layer(),
        designcraft_doc::Shape::Path,
        designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(10.0, 10.0, 110.0, 60.0)),
    );
    it.stroke.gradient_vector = Some([10.0, 35.0, 110.0, 35.0]);
    d.insert_item(designcraft_doc::SpreadRef::Doc(0), it, None).unwrap();
    let back = crate::import_idml(&crate::export_idml(&d)).unwrap();
    let v = back.spreads[0].items[0].stroke.gradient_vector.unwrap();
    assert!(v.iter().zip([10.0, 35.0, 110.0, 35.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{v:?}");
}

#[test]
fn feather_choke_and_corners_round_trip() {
    use designcraft_doc::{Effects, FeatherCorners, FeatherOptions, Item, ItemId, ObjectStyle};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let feathers = [(6.0, 40.0, FeatherCorners::Sharp), (4.0, 0.0, FeatherCorners::Rounded), (3.0, 12.5, FeatherCorners::Diffused)];
    let fx = |(w, choke, corners): (f64, f64, FeatherCorners)| Effects {
        feather: w,
        feather_options: FeatherOptions { choke, corners },
        ..Default::default()
    };
    for (i, f) in feathers.into_iter().enumerate() {
        let x = 40.0 + 120.0 * i as f64;
        let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(x, 40.0, x + 100.0, 140.0)));
        it.effects = fx(f);
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
    let styled = fx((5.0, 25.0, FeatherCorners::Rounded));
    d.styles_mut().object.push(ObjectStyle { name: "Soft".into(), effects: Some(styled.clone()), ..Default::default() });
    let back = import_idml(&export_idml(&d)).unwrap();
    let got: Vec<_> = back.spreads[0].items.iter().map(|i| i.effects.clone()).collect();
    assert_eq!(got, feathers.map(fx));
    let style = back.styles.object.iter().find(|s| s.name == "Soft").and_then(|s| s.effects.clone()).unwrap();
    assert_eq!((style.feather, style.feather_options), (styled.feather, styled.feather_options));
}

#[test]
fn style_names_ending_in_a_space_and_partial_rule_overrides_import() {
    // Nested style "Decimals " (a name with a trailing space, as InDesign allows) and a label
    // style that only recolours the rule of the style it is based on.
    let styles = STYLES
        .replace(
            r#"  </RootCharacterStyleGroup>"#,
            r#"    <CharacterStyle Self="CharacterStyle/Decimals " Name="Decimals " Position="Superscript"/>
  </RootCharacterStyleGroup>"#,
        )
        .replace(
            r#"  </RootParagraphStyleGroup>"#,
            r#"    <ParagraphStyle Self="ParagraphStyle/Price" Name="Price">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn>
        <AllNestedStyles type="list"><ListItem type="record"><AppliedCharacterStyle type="object">CharacterStyle/Decimals </AppliedCharacterStyle><Delimiter type="enumeration">AnyCharacter</Delimiter><Repetition type="long">2</Repetition><Inclusive type="boolean">true</Inclusive></ListItem></AllNestedStyles>
      </Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Label white" Name="Label white" RuleAbove="true" RuleAboveLineWeight="16" RuleAboveOffset="-3">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn><RuleAboveColor type="object">Color/Paper</RuleAboveColor></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Label black" Name="Label black">
      <Properties><BasedOn type="object">ParagraphStyle/Label white</BasedOn><RuleAboveColor type="object">Color/Black</RuleAboveColor></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>"#,
        );
    let d = import_idml(&fixture_with_table_styles(&styles, STORY)).unwrap();
    let style = |n: &str| d.styles.paragraph.iter().find(|s| s.name == n).unwrap();
    let nested = style("Price").para.nested_styles.clone().unwrap();
    assert_eq!(nested[0].style, "Decimals ", "the trailing space is part of the name");
    let white = style("Label white").para.rule_above.clone().unwrap();
    let black = style("Label black").para.rule_above.clone().unwrap();
    assert!(black.on, "the rule stays on");
    assert_eq!((black.weight, black.offset), (16.0, -3.0), "weight and offset come from the base style");
    assert_ne!(black.color, white.color, "only the colour is overridden");
}

/// A paragraph style whose `BasedOn` sits on lines of its own (an indented file) takes the
/// rule settings it doesn't set from the style it is based on.
#[test]
fn a_rule_inherits_through_a_based_on_on_lines_of_its_own() {
    let styles = STYLES.replace(
        r#"  </RootParagraphStyleGroup>"#,
        "    <ParagraphStyle Self=\"ParagraphStyle/Base\" Name=\"Base\" RuleAbove=\"true\" RuleAboveLineWeight=\"16\" RuleAboveOffset=\"-3\">
      <Properties><BasedOn type=\"string\">$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self=\"ParagraphStyle/Derived\" Name=\"Derived\">
      <Properties><BasedOn type=\"object\">
        ParagraphStyle/Base
      </BasedOn><RuleAboveColor type=\"object\">Color/Black</RuleAboveColor></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self=\"ParagraphStyle/Spaced\" Name=\"Spaced\">
      <Properties><BasedOn type=\"object\">
        ParagraphStyle/Base 
      </BasedOn><RuleAboveColor type=\"object\">Color/Black</RuleAboveColor></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>",
    );
    let d = import_idml(&fixture_with_table_styles(&styles, STORY)).unwrap();
    // "Spaced" has a space before the line break, and no style is named with that space.
    for name in ["Derived", "Spaced"] {
        let rule = d.styles.paragraph.iter().find(|s| s.name == name).unwrap().para.rule_above.clone().unwrap();
        assert!(rule.on, "{name}: the rule stays on");
        assert_eq!((rule.weight, rule.offset), (16.0, -3.0), "{name}: weight and offset come from the base style");
    }
}

#[test]
fn a_style_setting_only_a_rules_type_gap_or_keep_in_frame_overrides_it() {
    let styles = STYLES.replace(
        r#"  </RootParagraphStyleGroup>"#,
        r#"    <ParagraphStyle Self="ParagraphStyle/Base" Name="Base" RuleBelow="true" RuleBelowLineWeight="3">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Wavy" Name="Wavy" RuleBelowType="StrokeStyle/$ID/Wavy">
      <Properties><BasedOn type="object">ParagraphStyle/Base</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Gap" Name="Gap" RuleBelowGapColor="Color/Black">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Kept" Name="Kept" KeepRuleAboveInFrame="true">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/TextGap" Name="TextGap" RuleBelowGapColor="$ID/Text Color" RuleAboveColor="$ID/Text Color">
      <Properties><BasedOn type="string">$ID/[No paragraph style]</BasedOn><RuleAboveGapColor type="string">Text Color</RuleAboveGapColor></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>"#,
    );
    let d = import_idml(&fixture_with_table_styles(&styles, STORY)).unwrap();
    let style = |n: &str| d.styles.paragraph.iter().find(|s| s.name == n).unwrap().para.clone();
    let wavy = style("Wavy").rule_below.expect("the type alone overrides the rule");
    assert_eq!((wavy.on, wavy.weight, wavy.kind), (true, 3.0, designcraft_doc::StrokeType::Wavy), "the rest from the based-on style");
    let gap = style("Gap").rule_below.expect("the gap colour alone, with no on or weight in the chain");
    assert!(!gap.on && gap.gap_color != designcraft_color::swatch::NONE, "{gap:?}");
    assert!(style("Kept").rule_above.expect("Keep In Frame alone").keep_in_frame);
    // Text Color, in either spelling, for a gap and a rule colour.
    let text = style("TextGap");
    let (below, above) = (text.rule_below.expect("rule below"), text.rule_above.expect("rule above"));
    assert_eq!(below.gap_color, designcraft_doc::TEXT_COLOR);
    assert_eq!((above.gap_color.as_str(), above.color.as_str()), (designcraft_doc::TEXT_COLOR, designcraft_doc::TEXT_COLOR));
    // And it is written back as Text Color, not as no swatch.
    let back = import_idml(&export_idml(&d)).unwrap();
    let below = back.styles.paragraph.iter().find(|s| s.name == "TextGap").unwrap().para.rule_below.clone().unwrap();
    assert_eq!(below.gap_color, designcraft_doc::TEXT_COLOR, "round-trips");
}

#[test]
fn missing_linked_graphics_show_their_preview_and_keep_their_link() {
    // InDesign's preview of the missing photo (a PNG header is all the importer reads: 4 × 3).
    let png: Vec<u8> = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13], b"IHDR", &4u32.to_be_bytes(), &3u32.to_be_bytes()].concat();
    let previews = std::collections::HashMap::from([("im".to_string(), std::sync::Arc::new(png.clone()))]);
    let d = crate::import_idml_report_with_previews(&fixture(), &|_| None, &previews).unwrap().document;
    let img = d.spreads.iter().flat_map(|sp| sp.items.iter()).find(|i| i.graphic().is_some()).unwrap();
    let a = &d.assets[&img.graphic().unwrap().asset];
    assert_eq!(a.data.load().unwrap().as_slice(), png.as_slice(), "the preview shows");
    assert_eq!(a.mime, "image/jpeg", "the link's format, not the preview's");
    assert_eq!(a.link.as_deref(), Some("/definitely/missing dir/photo.jpg"), "relinking still finds the file");
    // Without a preview it stays empty, as before.
    let d = import_idml(&fixture()).unwrap();
    assert!(d.assets.values().all(|a| a.data.is_empty() || a.link.is_none()));
}

#[test]
fn a_preview_keeps_the_links_format_and_pixel_size_and_is_shared() {
    let png: std::sync::Arc<Vec<u8>> =
        std::sync::Arc::new([b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13], b"IHDR", &4u32.to_be_bytes(), &3u32.to_be_bytes()].concat());
    let spread = SPREAD
        .replace(r#"<Image Self="im" ItemTransform="1 0 0 1 0 0">"#, r#"<Image Self="im" ItemTransform="1 0 0 1 0 0" ActualPpi="300 300">"#)
        .replace(
            "  </Spread>",
            r#"    <Rectangle Self="pf" ItemLayer="L1" ItemTransform="1 0 0 1 300 100" ContentType="GraphicType">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
        <PathPointType Anchor="0 0"/><PathPointType Anchor="0 30"/><PathPointType Anchor="40 30"/><PathPointType Anchor="40 0"/>
      </PathPointArray></GeometryPathType></PathGeometry></Properties>
      <PDF Self="pd" ItemTransform="1 0 0 1 0 0">
        <Properties><GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties>
        <Link Self="lp" LinkResourceURI="file:/definitely/missing%20dir/logo.pdf" StoredState="Normal"/>
      </PDF>
    </Rectangle>
  </Spread>"#,
        );
    let idml = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", STORY),
    ]);
    // One preview for both graphics, as indd-utils groups them.
    let previews = std::collections::HashMap::from([("im".to_string(), png.clone()), ("pd".to_string(), png.clone())]);
    let d = crate::import_idml_report_with_previews(&idml, &|_| None, &previews).unwrap().document;
    let asset = |name: &str| d.assets.values().find(|a| a.name == name).unwrap();
    let (photo, logo) = (asset("photo.jpg"), asset("logo.pdf"));
    // 40 × 30 pt at 300 ppi, from the link, not the preview's 4 × 3.
    assert_eq!((photo.mime.as_str(), photo.pixels), ("image/jpeg", Some((167, 125))));
    assert_eq!(logo.mime, "application/pdf", "a placed PDF stays a PDF, for IDML export");
    assert!(
        std::sync::Arc::ptr_eq(photo.data.embedded_bytes().unwrap(), &png) && std::sync::Arc::ptr_eq(logo.data.embedded_bytes().unwrap(), &png),
        "the preview's bytes are not copied"
    );
}

#[test]
fn frame_preference_import_caps_column_count_without_composition() {
    for (raw, expected) in [("4000000000", 216), ("1e300", 216), ("-100", 1), ("0", 1), ("NaN", 1), ("inf", 1), ("-inf", 1)] {
        for attribute in [true, false] {
            let preference = if attribute {
                format!(r#"<TextFramePreference TextColumnCount="{raw}"/>"#)
            } else {
                format!(
                    r#"<TextFramePreference><Properties><TextColumnCount type="number">{raw}</TextColumnCount></Properties></TextFramePreference>"#
                )
            };
            let document = format!(
                r#"<Document><Story Self="s"/><Spread Self="spread"><Page Self="page"/><TextFrame Self="frame" ParentStory="s">{preference}</TextFrame></Spread></Document>"#
            );
            let d = import_idml_with(&zip_files(&[("designmap.xml", &document)]), &|_| None).unwrap();
            let frame = d.spreads[0].items[0].text_frame().unwrap();
            // Inspect imported data only: never compose an unbounded input value.
            assert_eq!(frame.options.columns, expected, "{raw}, attribute={attribute}");
        }
    }
}

#[test]
fn frame_preference_property_color_resolves_for_frames_and_object_styles() {
    let document = r#"<Document>
<Color Self="Color/Near" Model="Process" Space="RGB" ColorValue="255 0 0" Name="Near" Visible="true"/>
<Color Self="Color/Far" Model="Process" Space="RGB" ColorValue="0 0 255" Name="Far" Visible="true"/>
<RootObjectStyleGroup Self="root">
<ObjectStyle Self="ObjectStyle/Base" Name="Base" EnableTextFrameGeneralOptions="true"><TextFramePreference ColumnRuleStrokeColor="Color/Far"/></ObjectStyle>
<ObjectStyle Self="ObjectStyle/Child" Name="Child" EnableTextFrameGeneralOptions="true"><Properties><BasedOn type="object">ObjectStyle/Base</BasedOn></Properties><TextFramePreference><Properties><ColumnRuleStrokeColor type="object">Color/Near</ColumnRuleStrokeColor></Properties></TextFramePreference></ObjectStyle>
</RootObjectStyleGroup>
<Story Self="s"/><Spread Self="spread"><Page Self="page"/>
<TextFrame Self="local" ParentStory="s" AppliedObjectStyle="ObjectStyle/Base"><TextFramePreference><Properties><ColumnRuleStrokeColor type="object">Color/Near</ColumnRuleStrokeColor></Properties></TextFramePreference></TextFrame>
<TextFrame Self="inherited" ParentStory="s" AppliedObjectStyle="ObjectStyle/Child"/>
<TextFrame Self="attribute" ParentStory="s" AppliedObjectStyle="ObjectStyle/Child"><TextFramePreference ColumnRuleStrokeColor="Color/Far"><Properties><ColumnRuleStrokeColor type="object">Color/Near</ColumnRuleStrokeColor></Properties></TextFramePreference></TextFrame>
<TextFrame Self="invalid" ParentStory="s" AppliedObjectStyle="ObjectStyle/Child"><TextFramePreference><Properties><ColumnRuleStrokeColor type="object">missing</ColumnRuleStrokeColor></Properties></TextFramePreference></TextFrame>
</Spread></Document>"#;
    let d = import_idml_with(&zip_files(&[("designmap.xml", document)]), &|_| None).unwrap();
    let colors: Vec<_> = d.spreads[0].items.iter().map(|it| it.text_frame().unwrap().options.column_rule_color.as_str()).collect();
    assert_eq!(colors, vec!["Near", "Near", "Far", designcraft_color::swatch::NONE]);
    assert_eq!(d.styles.object_style("Child").unwrap().text_frame.as_ref().unwrap().column_rule_color, "Near");
}

/// A two-page spread with ruler guides on its pages (and one on the parent), in `origin` ruler
/// coordinates.
fn guides_package(origin: &str) -> Vec<u8> {
    let prefs = PREFS.replace("</idPkg:Preferences>", &format!(r#"<ViewPreference RulerOrigin="{origin}"/></idPkg:Preferences>"#));
    let spread = SPREAD.replace(
        r#"<Page Self="p2" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>"#,
        r#"<Page Self="p2" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350">
      <Guide Self="g1" Orientation="Vertical" Location="40" FitToPage="true" ItemLayer="L1" Locked="true"/>
      <Guide Self="g2" Orientation="Horizontal" Location="100" FitToPage="false"/>
    </Page>"#,
    );
    let master = MASTER.replace(
        r#"<Page Self="mp1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350"/>"#,
        r#"<Page Self="mp1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350"><Guide Self="mg" Orientation="Vertical" Location="84"/></Page>"#,
    );
    zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", &prefs),
        ("MasterSpreads/MasterSpread_m1.xml", &master),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", STORY),
    ])
}

/// Ruler guides come in from IDML (they were dropped): on their page, measured from the ruler
/// origin, with Fit to Page, Locked and their layer; parent pages' too. They go out again.
#[test]
fn ruler_guides_import_and_round_trip() {
    use designcraft_doc::Orientation::{Horizontal, Vertical};
    let guides = |d: &Document| {
        let p = &d.spreads[0].pages[1];
        p.guides.iter().map(|g| (g.orientation, g.position, g.spread, g.locked, g.layer.is_some())).collect::<Vec<_>>()
    };
    // The second page starts at x 500 in our spread coordinates.
    let d = import_idml(&guides_package("PageOrigin")).unwrap();
    assert_eq!(guides(&d), [(Vertical, 540.0, false, true, true), (Horizontal, 100.0, true, false, false)]);
    let d = import_idml(&guides_package("SpineOrigin")).unwrap();
    assert_eq!(guides(&d)[0].1, 540.0, "the spine is the second page's left edge");
    let d = import_idml(&guides_package("SpreadOrigin")).unwrap();
    assert_eq!(guides(&d)[0].1, 40.0);
    assert_eq!(d.parents[0].pages[0].guides.len(), 1, "a parent page's guide");
    assert_eq!(d.parents[0].pages[0].guides[0].position, 84.0);
    // Round trip: written under each page from the document's ruler origin, read back where
    // they were.
    for origin in ["PageOrigin", "SpineOrigin", "SpreadOrigin"] {
        let d = import_idml(&guides_package(origin)).unwrap();
        let back = import_idml(&export_idml(&d)).unwrap();
        assert_eq!(guides(&back), guides(&d), "{origin}");
        assert_eq!(back.parents[0].pages[0].guides.len(), 1);
        assert_eq!(back.parents[0].pages[0].guides[0].position, d.parents[0].pages[0].guides[0].position, "{origin}");
    }
}

/// A package entry nothing in `designmap.xml` refers to is never decompressed: a damaged one
/// (its checksum no longer matches) does not stop the import.
#[test]
fn unreferenced_entries_are_not_read() {
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(MIMETYPE.as_bytes()).unwrap();
    for (n, c) in [
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", STORY),
    ] {
        w.start_file(n, SimpleFileOptions::default()).unwrap();
        w.write_all(c.as_bytes()).unwrap();
    }
    w.start_file("junk/irrelevant.bin", stored).unwrap();
    w.write_all(b"<<payload-of-an-unused-entry>>").unwrap();
    let mut bytes = w.finish().unwrap().into_inner();
    let at = bytes.windows(9).position(|w| w == b"<<payload").unwrap();
    bytes[at] = b'X';
    let d = import_idml(&bytes).unwrap();
    assert_eq!(d.spreads.len(), 1);
}

/// A part that expands past the 512 MiB limit while claiming to hold one byte is refused once the
/// limit is reached, with an error that says so, instead of being read whole into memory.
#[test]
fn oversized_part_is_refused() {
    use zip::write::SimpleFileOptions;
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <idPkg:Story src="Stories/Story_big.xml"/>
        </Document>"#;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.start_file("mimetype", SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
    w.write_all(MIMETYPE.as_bytes()).unwrap();
    w.start_file("designmap.xml", SimpleFileOptions::default()).unwrap();
    w.write_all(designmap.as_bytes()).unwrap();
    w.start_file("Stories/Story_big.xml", SimpleFileOptions::default()).unwrap();
    let chunk = vec![b' '; 1 << 20];
    for _ in 0..512 {
        w.write_all(&chunk).unwrap();
    }
    w.write_all(b" ").unwrap();
    let mut bytes = w.finish().unwrap().into_inner();
    assert!(bytes.len() < 8 << 20, "{}", bytes.len());
    // Claim one byte in the local header and the central directory record (no ZIP64 fields or
    // data descriptors here), so only the bytes actually decompressed can show the part is too big.
    let mut patched = 0;
    for i in 0..bytes.len().saturating_sub(46) {
        let (size_at, len_at, name_at) = match &bytes[i..i + 4] {
            b"PK\x03\x04" => (22, 26, 30),
            b"PK\x01\x02" => (24, 28, 46),
            _ => continue,
        };
        let len = u16::from_le_bytes([bytes[i + len_at], bytes[i + len_at + 1]]) as usize;
        if bytes.get(i + name_at..i + name_at + len) == Some(b"Stories/Story_big.xml".as_slice()) {
            bytes[i + size_at..i + size_at + 4].copy_from_slice(&1u32.to_le_bytes());
            patched += 1;
        }
    }
    assert_eq!(patched, 2);
    let Err(err) = import_idml(&bytes) else { panic!("an oversized part imported") };
    assert!(err.to_string().contains("IDML part"), "{err}");
}

/// A package with more entries than any document needs is refused before any is read.
#[test]
fn too_many_entries_are_refused() {
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(MIMETYPE.as_bytes()).unwrap();
    for i in 0..100_000 {
        w.start_file(format!("junk/{i}"), stored).unwrap();
    }
    let Err(err) = import_idml(&w.finish().unwrap().into_inner()) else { panic!("a package with 100 001 entries imported") };
    assert!(err.to_string().contains("entries"), "{err}");
}

/// A package whose [No paragraph style] carries the space-below leading model
/// (`LeadingModelAkiBelow`, written on every IDML) and applies `composer` in the
/// `<Properties><Composer>` form, with a 32 pt paragraph above a 24 pt one.
fn aki_below_doc(composer: &str) -> Document {
    let styles = STYLES.replace(
        r#"Name="$ID/[No paragraph style]" PointSize="12">
      <Properties>"#,
        &format!(
            r#"Name="$ID/[No paragraph style]" PointSize="12" LeadingModel="LeadingModelAkiBelow">
      <Properties><Composer type="string">{composer}</Composer>"#
        ),
    );
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Story Self="s1">
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" PointSize="32"><Content>Big</Content><Br/></CharacterStyleRange>
      </ParagraphStyleRange>
      <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/[No paragraph style]">
        <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" PointSize="24"><Content>Small</Content></CharacterStyleRange>
      </ParagraphStyleRange></Story></idPkg:Story>"#;
    let pkg = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", &styles),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", story),
    ]);
    import_idml(&pkg).unwrap()
}

/// The distance from the first baseline of [`aki_below_doc`]'s story to the second.
fn second_line_gap(d: &Document) -> f64 {
    let sid = d.stories.values().find(|s| s.text.contains("Big")).unwrap().id;
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    let baselines: Vec<f64> = cs.frames.iter().flat_map(|f| &f.lines).map(|l| l.baseline).collect();
    assert_eq!(baselines.len(), 2, "{baselines:?}");
    baselines[1] - baselines[0]
}

/// The leading model on [No paragraph style] of every IDML takes effect only under the Japanese
/// composers: with the others, a 24 pt paragraph after a 32 pt one sits a Roman 28.8 pt (its auto
/// leading) below it.
#[test]
fn the_default_cjk_leading_model_applies_only_with_a_japanese_composer() {
    for composer in ["$ID/HL Composer", "$ID/HL Single", "$ID/HL Composer Optyca"] {
        let d = aki_below_doc(composer);
        let root = d.styles.para(designcraft_doc::NO_PARA_STYLE).unwrap();
        assert_eq!(root.chars.leading_model, Some(designcraft_doc::cjk::LeadingModel::AkiBelow), "the import keeps the file's model");
        let gap = second_line_gap(&d);
        assert!((gap - 28.8).abs() < 0.01, "{composer}: {gap}");
    }
    for composer in ["$ID/HL Composer J", "$ID/HL Single J"] {
        let gap = second_line_gap(&aki_below_doc(composer));
        assert!(gap > 28.8 + 1.0, "{composer}: the upper line's leading sits below it, not the lower line's ({gap})");
    }
}

/// A Japanese-composer document keeps its composer and leading model through export and
/// reimport, and lays out the same.
#[test]
fn a_japanese_composer_and_its_leading_model_round_trip() {
    use designcraft_doc::Composer as C;
    let d = aki_below_doc("$ID/HL Composer J");
    let back = import_idml(&export_idml(&d)).unwrap();
    for doc in [&d, &back] {
        let root = doc.styles.para(designcraft_doc::NO_PARA_STYLE).unwrap();
        assert_eq!(root.para.composer, Some(C::Japanese));
        assert_eq!(root.chars.leading_model, Some(designcraft_doc::cjk::LeadingModel::AkiBelow));
    }
    assert!((second_line_gap(&d) - second_line_gap(&back)).abs() < 0.01);
}

/// A composite-font metric `Document::check` refuses (zero, NaN, infinity) must
/// not make the whole package fail to open: the entry falls back to a usable value instead.
#[test]
fn unusable_cjk_metrics_do_not_refuse_the_whole_file() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
          <CompositeFont Self="cf" Name="Rubies">
            <CompositeFontEntry Self="e1" Name="Dot" AppliedFont="Myriad Pro" RelativeSize="0"/>
            <CompositeFontEntry Self="e2" Name="Bar" AppliedFont="Myriad Pro" BaselineShift="NaN"/>
            <CompositeFontEntry Self="e3" Name="Tiny" AppliedFont="Myriad Pro" RelativeSize="5e-324" HorizontalScale="5e-324" VerticalScale="5e-324"/>
          </CompositeFont>
          <idPkg:Spread src="Spreads/Spread_s.xml"/>
        </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
          <Spread Self="s"><Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/></Spread>
        </idPkg:Spread>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread)])).unwrap();
    let entries = &d.styles.composite_fonts[0].entries;
    assert_eq!(entries[0].relative_size, 1.0, "an unusable relative size falls back to full size");
    assert_eq!(entries[1].baseline_shift, 0.0, "an unusable shift falls back to none");
    // Positive in the file but zero once read as a fraction.
    assert_eq!((entries[2].relative_size, entries[2].horizontal_scale, entries[2].vertical_scale), (1.0, 1.0, 1.0));
}

mod liquid_page_rules {
    use super::*;
    use designcraft_doc::LiquidRule as R;
    use std::sync::Arc;

    // Literal XML expectations, independent of names.rs and serde spellings.
    const CASES: [(&str, R); 6] = [
        ("Scale", R::Scale),
        ("Off", R::Off),
        ("Recenter", R::ReCenter),
        ("GuideBased", R::GuideBased),
        ("ObjectBased", R::ObjectBased),
        ("UseMaster", R::ControlledByParent),
    ];

    fn fixture(rule: Option<&str>, parent_rule: Option<&str>) -> Vec<u8> {
        let attribute = |value: Option<&str>| value.map(|v| format!(r#" LayoutRule="{v}""#)).unwrap_or_default();
        let (rule, parent_rule) = (attribute(rule), attribute(parent_rule));
        let map = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
  <idPkg:Preferences src="Resources/Preferences.xml"/>
  <idPkg:MasterSpread src="MasterSpreads/A.xml"/>
  <idPkg:MasterSpread src="MasterSpreads/B.xml"/>
  <idPkg:Spread src="Spreads/S.xml"/>
</Document>"#;
        let parent = format!(
            r#"<idPkg:MasterSpread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <MasterSpread Self="ma" NamePrefix="A" BaseName="Base" PageCount="2">
    <Page Self="a1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350"/>
    <Page Self="a2"{parent_rule} GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>
  </MasterSpread>
</idPkg:MasterSpread>"#
        );
        // Based-on belongs to the whole derived master: both pages apply the same master.
        let derived = format!(
            r#"<idPkg:MasterSpread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <MasterSpread Self="mb" NamePrefix="B" BaseName="Derived" PageCount="2">
    <Page Self="b1"{rule} AppliedMaster="ma" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350"/>
    <Page Self="b2" AppliedMaster="ma" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>
  </MasterSpread>
</idPkg:MasterSpread>"#
        );
        let spread = format!(
            r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
  <Spread Self="s" PageCount="2">
    <Page Self="p1" AppliedMaster="ma" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350">
      <MarginPreference ColumnCount="3" ColumnGutter="12" Top="10" Bottom="20" Left="30" Right="40"/>
    </Page>
    <Page Self="p2"{rule} AppliedMaster="ma" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 0 -350"/>
  </Spread>
</idPkg:Spread>"#
        );
        zip_files(&[
            ("designmap.xml", map),
            ("Resources/Preferences.xml", PREFS),
            ("MasterSpreads/A.xml", &parent),
            ("MasterSpreads/B.xml", &derived),
            ("Spreads/S.xml", &spread),
        ])
    }

    #[test]
    fn import_literal_xml() {
        let baseline = import_idml(&fixture(None, None)).unwrap();
        assert_eq!((baseline.spreads.len(), baseline.parents.len()), (1, 2));
        assert!(baseline.spreads.iter().chain(&baseline.parents).all(|sp| sp.pages.len() == 2));
        assert!(baseline.spreads.iter().chain(&baseline.parents).flat_map(|sp| &sp.pages).all(|pg| pg.liquid == R::Off));
        let cases = CASES.into_iter().map(|(literal, rule)| (Some(literal), rule)).chain([
            (None, R::Off),
            (Some("ReCenter"), R::Off),
            (Some("controlledByParent"), R::Off),
            (Some("PreserveExisting"), R::Off),
        ]);
        for (literal, rule) in cases {
            let actual = import_idml(&fixture(literal, Some("Recenter"))).unwrap();
            assert_eq!(actual.spreads[0].pages[1].liquid, rule, "ordinary Page: {literal:?}");
            assert_eq!(actual.parents[1].pages[0].liquid, rule, "master Page: {literal:?}");
            // Same XML without rule attributes supplies the complete allowed-delta oracle.
            let mut expected = baseline.clone();
            Arc::make_mut(&mut expected.spreads[0]).pages[1].liquid = rule;
            Arc::make_mut(&mut expected.parents[1]).pages[0].liquid = rule;
            Arc::make_mut(&mut expected.parents[0]).pages[1].liquid = R::ReCenter;
            // Import assigns a fresh creation timestamp; all other document fields are compared.
            expected.created = actual.created;
            assert_eq!(actual, expected, "{literal:?}: only the three explicit rule fields may change apart from the import timestamp");
            assert_eq!(actual.spreads[0].pages[0].liquid, R::Off, "omitted does not infer inheritance");
            assert_eq!(actual.spreads[0].pages[0].parent, Some(actual.parents[0].id));
            assert_eq!(actual.parents[1].parent.as_ref().unwrap().based_on, Some(actual.parents[0].id));
            assert!(actual.parents.iter().flat_map(|sp| &sp.pages).all(|pg| pg.parent.is_none()));
            if rule == R::ControlledByParent {
                // The right document page resolves to A's right page, not B's controlled page.
                assert_eq!(actual.parent_page_for(1), Some((0, 1)));
                assert_eq!(actual.parents[0].pages[1].liquid, R::ReCenter);
            }
        }
    }

    #[test]
    fn export_and_round_trip() {
        use std::io::Read;

        let baseline = import_idml(&fixture(None, None)).unwrap();
        for (literal, rule) in CASES {
            // Set native enums directly; the literal importer under test does not build this input.
            let mut source = baseline.clone();
            let pages = &mut Arc::make_mut(&mut source.spreads[0]).pages;
            pages[0].parent = None;
            // Without a parent there are no margins to follow, so they aren't local either.
            pages[0].local_margins = false;
            pages[0].liquid = R::ControlledByParent;
            pages[1].liquid = rule;
            Arc::make_mut(&mut source.parents[0]).pages[1].liquid = R::ReCenter;
            Arc::make_mut(&mut source.parents[1]).pages[0].liquid = rule;
            source.check().unwrap();
            let bytes = export_idml(&source);
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            for (directory, tag, spread, rules) in [
                ("Spreads", "Spread", &source.spreads[0], ["UseMaster", literal]),
                ("MasterSpreads", "MasterSpread", &source.parents[0], ["Off", "Recenter"]),
                ("MasterSpreads", "MasterSpread", &source.parents[1], [literal, "Off"]),
            ] {
                let path = format!("{directory}/{tag}_u{:x}.xml", spread.id.0);
                let mut part = Vec::new();
                archive.by_name(&path).unwrap().read_to_end(&mut part).unwrap();
                let root = xml::parse(&part).unwrap();
                let body = root.find(tag).unwrap();
                let pages: Vec<_> = body.find_all("Page").collect();
                assert_eq!(pages.len(), spread.pages.len(), "{path}");
                for (page, expected) in spread.pages.iter().zip(rules) {
                    let id = format!("u{:x}", page.id.0);
                    let matches: Vec<_> = pages.iter().filter(|p| p.get("Self") == Some(id.as_str())).collect();
                    assert_eq!(matches.len(), 1, "{path}: {id}");
                    assert_eq!(matches[0].get("LayoutRule"), Some(expected), "{path}: {id}");
                }
            }
            let actual = import_idml(&bytes).unwrap();
            assert_eq!((actual.spreads.len(), actual.parents.len()), (1, 2));
            assert_eq!(actual.spreads[0].pages[0].parent, None);
            assert_eq!(actual.spreads[0].pages[1].parent, Some(actual.parents[0].id));
            assert_eq!(actual.parent_page_for(1), Some((0, 1)));
            assert!(actual.parents.iter().flat_map(|sp| &sp.pages).all(|pg| pg.parent.is_none()));
            for (index, prefix, name, based_on) in [(0, "A", "Base", None), (1, "B", "Derived", Some(actual.parents[0].id))] {
                let info = actual.parents[index].parent.as_ref().unwrap();
                assert_eq!((&info.prefix[..], &info.name[..], info.based_on), (prefix, name, based_on));
            }
            for (got, want) in actual.spreads.iter().chain(&actual.parents).zip(source.spreads.iter().chain(&source.parents)) {
                assert_eq!(got.pages.len(), want.pages.len());
                for (got, want) in got.pages.iter().zip(&want.pages) {
                    // IDs are allocated afresh; parent associations were checked explicitly above.
                    let mut normalized = got.clone();
                    normalized.id = want.id;
                    normalized.parent = want.parent;
                    assert_eq!(&normalized, want, "{literal}: all other Page fields, including the stored rule");
                }
            }
        }
    }
}

/// A dragged column gutter (InDesign's Custom columns) survives an IDML import, and an even set —
/// which InDesign writes for every page, moved or not — does not pretend to be custom (#1096).
#[test]
fn custom_column_positions_import_and_round_trip() {
    // Page 1 of SPREAD is 500 wide with Left=20 Right=30, so its margin box is 450 wide and
    // starts at x=30. Two columns with gutter 20 split evenly as "0 215 235 450".
    let with = |cols: &str| {
        let spread = SPREAD.replace(
            r#"<MarginPreference ColumnCount="3" ColumnGutter="12" Top="10" Bottom="10" Left="20" Right="30"/>"#,
            &format!(
                r#"<MarginPreference ColumnCount="2" ColumnGutter="20" Top="10" Bottom="10" Left="20" Right="30" ColumnDirection="Horizontal" {cols}/>"#
            ),
        );
        import_idml_with(
            &zip_files(&[
                ("designmap.xml", DESIGNMAP),
                ("Resources/Graphic.xml", GRAPHIC),
                ("Resources/Styles.xml", STYLES),
                ("Resources/Preferences.xml", PREFS),
                ("MasterSpreads/MasterSpread_m1.xml", MASTER),
                ("Spreads/Spread_sp1.xml", &spread),
                ("Stories/Story_s1.xml", STORY),
            ]),
            &|_| None,
        )
        .unwrap()
    };
    let rects = |d: &designcraft_doc::Document| d.spreads[0].pages[0].column_rects().iter().map(|r| (r.x0, r.x1)).collect::<Vec<_>>();

    // Dragged: the gutter sits at 150..170 instead of 215..235, and the columns follow it.
    let d = with(r#"ColumnsPositions="0 150 170 450""#);
    assert_eq!(d.spreads[0].pages[0].columns.positions, Some(vec![0.0, 150.0, 170.0, 450.0]));
    assert_eq!(rects(&d), vec![(30.0, 180.0), (200.0, 480.0)]);

    // The even set is dropped, so a later change of count or gutter is not frozen out. The
    // geometry is the same either way, which is what makes keeping it pointless.
    let even = with(r#"ColumnsPositions="0 215 235 450""#);
    assert_eq!(even.spreads[0].pages[0].columns.positions, None);
    assert_eq!(rects(&even), vec![(30.0, 245.0), (265.0, 480.0)]);
    // Including when InDesign's own arithmetic leaves the last bits different.
    assert_eq!(with(r#"ColumnsPositions="0 215.00000000000003 234.99999999999997 450""#).spreads[0].pages[0].columns.positions, None);

    // Malformed sets are ignored rather than half-read: an odd count, three columns' worth for a
    // count of two, a descending pair, a NaN, a set that stops short of the page's margin box, and
    // a list far longer than any count allows. Each page keeps the even split.
    let huge = format!(r#"ColumnsPositions="{}""#, (0..10_000).map(|i| i.to_string()).collect::<Vec<_>>().join(" "));
    for bad in [
        r#"ColumnsPositions="0 150 170""#,
        r#"ColumnsPositions="0 100 120 200 220 450""#,
        r#"ColumnsPositions="0 150 90 450""#,
        r#"ColumnsPositions="0 x 170 450""#,
        r#"ColumnsPositions="0 NaN 170 450""#,
        r#"ColumnsPositions="0 150 170 400""#,
        r#"ColumnsPositions="""#,
        huge.as_str(),
    ] {
        let d = with(bad);
        assert_eq!(d.spreads[0].pages[0].columns.positions, None, "{}", bad.get(..bad.len().min(60)).unwrap_or(""));
        assert_eq!(rects(&d), rects(&even));
    }

    // And they come back from an export, so the round trip keeps the dragged gutter.
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.spreads[0].pages[0].columns.positions, Some(vec![0.0, 150.0, 170.0, 450.0]));
    assert_eq!(rects(&back), rects(&d));
    // A page nobody dragged still exports the even split, not a frozen copy of it.
    assert_eq!(import_idml(&export_idml(&even)).unwrap().spreads[0].pages[0].columns.positions, None);
}

/// #1096: a ruler guide inside the gutter of a two-column page, written the way InDesign writes
/// it (a `<Page>` child after its `MarginPreference`, with `Properties`/`GuideColor`, `PageIndex`
/// and `GuideZone`), in a document without facing pages. A spread guide sits beside it.
#[test]
fn ruler_guide_in_a_column_gutter_imports_without_facing_pages() {
    use designcraft_doc::Orientation::{Horizontal, Vertical};
    let package = |view: &str| {
        let prefs =
            PREFS.replace(r#"FacingPages="true""#, r#"FacingPages="false""#).replace("</idPkg:Preferences>", &format!("{view}</idPkg:Preferences>"));
        let spread = SPREAD.replace(
            r#"<Page Self="p1" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350">
      <MarginPreference ColumnCount="3" ColumnGutter="12" Top="10" Bottom="10" Left="20" Right="30"/>
    </Page>"#,
            r#"<Page Self="p1" AppliedMaster="m1" GeometricBounds="0 0 700 500" ItemTransform="1 0 0 1 -500 -350" Name="1" OverrideList="">
      <Properties><PageColor type="enumeration">UseMasterColor</PageColor></Properties>
      <MarginPreference ColumnCount="2" ColumnGutter="20" Top="10" Bottom="10" Left="20" Right="30" ColumnDirection="Horizontal" ColumnsPositions="0 150 170 450"/>
      <GridDataInformation FontStyle="Regular" PointSize="12"/>
      <Guide Self="g1" OverriddenPageItemProps="" Orientation="Vertical" Location="180" FitToPage="true" ViewThreshold="0" Locked="false" ItemLayer="L1" PageIndex="0" GuideType="Ruler" GuideZone="0">
        <Properties><GuideColor type="enumeration">Cyan</GuideColor></Properties>
      </Guide>
      <Guide Self="g2" OverriddenPageItemProps="" Orientation="Horizontal" Location="300" FitToPage="false" ViewThreshold="5" Locked="false" ItemLayer="L1" PageIndex="0" GuideType="Ruler" GuideZone="1">
        <Properties><GuideColor type="enumeration">Cyan</GuideColor></Properties>
      </Guide>
    </Page>"#,
        );
        assert_ne!(spread, SPREAD, "the fixture's first page was replaced");
        import_idml(&zip_files(&[
            ("designmap.xml", DESIGNMAP),
            ("Resources/Graphic.xml", GRAPHIC),
            ("Resources/Styles.xml", STYLES),
            ("Resources/Preferences.xml", &prefs),
            ("MasterSpreads/MasterSpread_m1.xml", MASTER),
            ("Spreads/Spread_sp1.xml", &spread),
            ("Stories/Story_s1.xml", STORY),
        ]))
        .unwrap()
    };
    let guides =
        |d: &Document| d.spreads[0].pages[0].guides.iter().map(|g| (g.orientation, g.position, g.spread, g.layer.is_some())).collect::<Vec<_>>();
    // The first page starts at x 0 in our spread coordinates, so the spread's and the page's ruler
    // origins agree; no ViewPreference means InDesign's default, the spread.
    for view in ["", r#"<ViewPreference RulerOrigin="SpreadOrigin"/>"#, r#"<ViewPreference RulerOrigin="PageOrigin"/>"#] {
        let first = package(view);
        assert!(!first.settings.facing_pages);
        assert_eq!(guides(&first), [(Vertical, 180.0, false, true), (Horizontal, 300.0, true, true)], "{view:?}");
        // The guide sits between the page's left margin (20) and right margin (470).
        let m = first.spreads[0].pages[0].margin_rect();
        assert!(m.x0 < 180.0 && 180.0 < m.x1);
        let back = import_idml(&export_idml(&first)).unwrap();
        assert_eq!(guides(&back), guides(&first), "round trip, {view:?}");
    }
}

/// Cell Options › Text › First Baseline, set by a cell style that a table style applies to its body
/// region (cells with `[None]` take it from there) and overridden on one cell.
const FIRST_BASELINE_STYLES: &str = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<RootCellStyleGroup>
  <CellStyle Self="CellStyle/$ID/[None]" Name="$ID/[None]"/>
  <CellStyle Self="cs-cap" Name="Cap" FirstBaselineOffset="CapHeight" MinimumFirstBaselineOffset="2" VerticalJustification="CenterAlign"/>
  <CellStyle Self="cs-cap-child" Name="CapChild" FillTint="50"><Properties><BasedOn type="object">cs-cap</BasedOn></Properties></CellStyle>
</RootCellStyleGroup>
<RootParagraphStyleGroup/>
<RootTableStyleGroup>
  <TableStyle Self="ts" Name="Tbl" BodyRegionCellStyle="cs-cap-child"/>
</RootTableStyleGroup></idPkg:Styles>"#;

const FIRST_BASELINE_STORY: &str = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Table AppliedTableStyle="ts" HeaderRowCount="0">
<Row Name="0" MinimumHeight="20"/>
<Column Name="0" SingleColumnWidth="60"/><Column Name="1" SingleColumnWidth="60"/>
<Cell Name="0:0" AppliedCellStyle="CellStyle/$ID/[None]"><ParagraphStyleRange><CharacterStyleRange><Content>Region</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
<Cell Name="1:0" AppliedCellStyle="CellStyle/$ID/[None]" FirstBaselineOffset="LeadingOffset"><ParagraphStyleRange><CharacterStyleRange><Content>Local</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;

#[test]
fn cell_first_baseline_comes_from_cell_styles_table_regions_and_cells_and_round_trips() {
    use designcraft_doc::FirstBaseline;
    let d = import_idml(&fixture_with_table_styles(FIRST_BASELINE_STYLES, FIRST_BASELINE_STORY)).unwrap();
    d.check().unwrap();
    let style = d.styles.cell.iter().find(|c| c.name == "Cap").unwrap();
    assert_eq!((style.first_baseline, style.first_baseline_min), (Some(FirstBaseline::CapHeight), Some(2.0)));
    let table = d.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    let region = table.cell(0, 0).unwrap();
    assert_eq!((region.first_baseline, region.first_baseline_min), (FirstBaseline::CapHeight, 2.0), "inherited through BasedOn and the body region");
    assert_eq!(table.cell(0, 1).unwrap().first_baseline, FirstBaseline::Leading, "a cell's own attribute wins");
    let back = import_idml(&export_idml(&d)).unwrap();
    let t2 = back.stories.values().flat_map(|s| s.tables.values()).next().unwrap();
    assert_eq!(t2.cell(0, 0).unwrap().first_baseline, FirstBaseline::CapHeight);
    assert_eq!(t2.cell(0, 0).unwrap().first_baseline_min, 2.0);
    assert_eq!(t2.cell(0, 1).unwrap().first_baseline, FirstBaseline::Leading);
    let s2 = back.styles.cell.iter().find(|c| c.name == "Cap").unwrap();
    assert_eq!(s2.first_baseline, Some(FirstBaseline::CapHeight));
}

/// A TOC style as InDesign writes it: `$ID/`-prefixed separator (`^y`, the right indent tab) and entry style.
const TOC_STYLES: &str = r#"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<RootParagraphStyleGroup>
  <ParagraphStyle Self="ParagraphStyle/Heading 1" Name="Heading 1"/>
  <ParagraphStyleGroup Self="psg-toc" Name="TOC">
    <ParagraphStyle Self="ParagraphStyle/TOC%3aTOC body text" Name="TOC:TOC body text" Capitalization="AllCaps"/>
    <ParagraphStyle Self="ParagraphStyle/TOC%3aTOC Header" Name="TOC:TOC Header"/>
  </ParagraphStyleGroup>
</RootParagraphStyleGroup>
<RootCharacterStyleGroup><CharacterStyle Self="CharacterStyle/TOC Page Number" Name="TOC Page Number"/></RootCharacterStyleGroup>
<TOCStyle Self="TOCStyle/$ID/DefaultTOCStyleName" TitleStyle="ParagraphStyle/TOC%3aTOC Header" Title="Table of Contents" Name="$ID/DefaultTOCStyleName">
  <TOCStyleEntry Self="e1" Name="Heading 1" Level="1" PageNumberPosition="AfterEntry" Separator="$ID/^y">
    <Properties><FormatStyle type="object">ParagraphStyle/$ID/TOC%3aTOC body text</FormatStyle>
    <PageNumberStyle type="object">CharacterStyle/TOC Page Number</PageNumberStyle>
    <SeparatorStyle type="string">$ID/[Same Style]</SeparatorStyle></Properties>
  </TOCStyleEntry>
</TOCStyle></idPkg:Styles>"#;

const TOC_STORY: &str = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1" AppliedTOCStyle="TOCStyle/$ID/DefaultTOCStyleName"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/TOC%3aTOC body text"><CharacterStyleRange><Content>Welcome</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;

#[test]
fn toc_style_entries_read_id_prefixed_separators_and_styles() {
    let d = import_idml(&fixture_with_table_styles(TOC_STYLES, TOC_STORY)).unwrap();
    let toc = d.tocs.first().expect("the story's TOC style is imported");
    let entry = toc.entries.iter().find(|e| e.style == "Heading 1").unwrap();
    assert_eq!(entry.separator.as_deref(), Some("\u{E006}"), "right-indent tabs must not become ordinary tab stops");
    assert_eq!(entry.entry_style.as_deref(), Some("TOC/TOC body text"));
    assert_eq!(entry.page_number_style.as_deref(), Some("TOC Page Number"));
    assert_eq!(toc.title_style.as_deref(), Some("TOC/TOC Header"));
}

/// Older exports wrote the one table's own TOC style as `TOCStyle/Table of Contents`, unlabelled: it
/// stays the table's settings, not a saved style.
#[test]
fn toc_style_of_older_exports_is_not_a_saved_style() {
    let styles = TOC_STYLES
        .replace("TOCStyle/$ID/DefaultTOCStyleName", "TOCStyle/Table of Contents")
        .replace(r#"Name="$ID/DefaultTOCStyleName""#, r#"Name="Table of Contents""#);
    let story = TOC_STORY.replace("TOCStyle/$ID/DefaultTOCStyleName", "TOCStyle/Table of Contents");
    let d = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    assert!(d.toc_styles.is_empty());
    assert_eq!(d.tocs.iter().map(|t| t.style.as_deref()).collect::<Vec<_>>(), [None]);
}

/// A TOC style another program saved under the name "Table of Contents" has the id older exports
/// used, but with the default style beside it it is a saved style the table was made from.
#[test]
fn toc_style_named_table_of_contents_beside_the_default_is_a_saved_style() {
    let own = TOC_STYLES
        .replace("TOCStyle/$ID/DefaultTOCStyleName", "TOCStyle/Table of Contents")
        .replace(r#"Name="$ID/DefaultTOCStyleName""#, r#"Name="Table of Contents""#);
    let own = own.split_once("<TOCStyle ").unwrap().1.replace("</idPkg:Styles>", "");
    let styles = TOC_STYLES.replace("</idPkg:Styles>", &format!("<TOCStyle {own}</idPkg:Styles>"));
    let story = TOC_STORY.replace("TOCStyle/$ID/DefaultTOCStyleName", "TOCStyle/Table of Contents");
    let d = import_idml(&fixture_with_table_styles(&styles, &story)).unwrap();
    assert_eq!(d.toc_styles.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Table of Contents"]);
    assert_eq!(d.tocs.iter().map(|t| t.style.as_deref()).collect::<Vec<_>>(), [Some("Table of Contents")]);
}

#[test]
fn toc_style_entries_fall_back_on_malformed_and_unsupported_values() {
    let long = "x".repeat(65);
    let entries = format!(
        r#"<TOCStyleEntry Self="e1" Name="Heading 1" Level="abc" PageNumberPosition="Sideways" Separator="$ID/^q">
    <Properties><FormatStyle type="object">ParagraphStyle/Missing</FormatStyle>
    <PageNumberStyle type="object">CharacterStyle/$ID/[None]</PageNumberStyle>
    <SeparatorStyle type="object">CharacterStyle/Missing</SeparatorStyle></Properties>
  </TOCStyleEntry>
  <TOCStyleEntry Self="e2" Name="TOC:TOC Header" Level="12" Separator="{long}"/>
  <TOCStyleEntry Self="e3" Name="Heading 1" Level="2" Separator="^t"/>
  <TOCStyleEntry Self="e4" Name="" Level="3"/>"#
    );
    let start = TOC_STYLES.find("<TOCStyleEntry").unwrap();
    let end = TOC_STYLES.find("</TOCStyle>").unwrap();
    let styles = format!("{}{entries}\n{}", &TOC_STYLES[..start], &TOC_STYLES[end..])
        .replace(r#"TitleStyle="ParagraphStyle/TOC%3aTOC Header""#, r#"TitleStyle="ParagraphStyle/Missing""#);
    let d = import_idml(&fixture_with_table_styles(&styles, TOC_STORY)).unwrap();
    d.check().unwrap();
    let toc = d.tocs.first().expect("the TOC style is still imported");
    assert_eq!(toc.title_style, None, "a title style the document lacks is dropped");
    assert_eq!(toc.entries.len(), 3, "an entry without a style name is skipped: {:?}", toc.entries);
    let e1 = &toc.entries[0];
    assert_eq!(e1.level, 1, "an unreadable level falls back to 1");
    assert_eq!(e1.page_number, designcraft_doc::TocPageNumber::After, "an unknown page-number position falls back to After");
    assert_eq!(e1.separator.as_deref(), Some("^q"), "an unknown special-character code is kept as written");
    assert_eq!(
        (e1.entry_style.as_deref(), e1.page_number_style.as_deref(), e1.separator_style.as_deref()),
        (None, None, None),
        "undefined and [None] styles are no style"
    );
    let e2 = &toc.entries[1];
    assert_eq!(e2.level, 9, "a level past 9 is clamped");
    assert_eq!(e2.separator, None, "an over-long separator is dropped");
    assert_eq!((toc.entries[2].level, toc.entries[2].separator.as_deref()), (2, None), "a plain tab is the default separator");
}

#[test]
fn toc_style_references_in_indented_properties_resolve() {
    // Property children laid out on their own lines: the whitespace around a reference isn't
    // part of the style name.
    let styles = TOC_STYLES
        .replace(
            ">ParagraphStyle/$ID/TOC%3aTOC body text<",
            ">
      ParagraphStyle/$ID/TOC%3aTOC body text
    <",
        )
        .replace(
            ">CharacterStyle/TOC Page Number<",
            ">
      CharacterStyle/TOC Page Number
    <",
        );
    let d = import_idml(&fixture_with_table_styles(&styles, TOC_STORY)).unwrap();
    let entry = d.tocs[0].entries.iter().find(|e| e.style == "Heading 1").unwrap();
    assert_eq!(entry.entry_style.as_deref(), Some("TOC/TOC body text"));
    assert_eq!(entry.page_number_style.as_deref(), Some("TOC Page Number"));
}

/// A graphic placed in a table cell is written into the cell, not dropped.
#[test]
fn exports_graphic_in_table_cell() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Intro", ParaFormat::default()).unwrap();
    let asset = designcraft_doc::AssetId(d.alloc());
    let id = d.add_asset(designcraft_doc::Asset {
        id: asset,
        name: "tick.png".into(),
        mime: "image/png".into(),
        data: designcraft_doc::AssetData::embedded(vec![1, 2, 3]),
        ..Default::default()
    });
    let mut t = designcraft_doc::Table::new(d.alloc(), 2, 2, 0, 0, 200.0);
    t.cell_mut(1, 0).unwrap().graphic = Some(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: id,
        size: (24.0, 24.0),
        xf: designcraft_geom::Affine::IDENTITY,
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    d.story_mut(sid).unwrap().insert_table(5, t);
    let story = zip_text(&export_idml(&d), "Stories/");
    let cell = story.split("<Cell ").nth(3).unwrap_or_default();
    let cell = cell.split("</Cell>").next().unwrap_or_default();
    assert!(cell.contains("<Image "), "{story}");
    assert!(cell.contains("ClipContentToCell=\"true\""), "{story}");
}

/// Non-finite numbers in colour values, page bounds and item transforms (NaN, infinities and
/// values like 1e300 that overflow `f32`) never reach the model: JSON would write them as null.
#[test]
fn non_finite_number_lists_never_reach_the_model() {
    let graphic = GRAPHIC.replace(r#"ColorValue="255 0 0""#, r#"ColorValue="NaN 1e300 inf""#);
    let spread = SPREAD
        .replace(r#"Self="p2" AppliedMaster="m1" GeometricBounds="0 0 700 500""#, r#"Self="p2" AppliedMaster="m1" GeometricBounds="0 0 NaN 500""#)
        .replace(r#"ItemTransform="1 0 0 1 50 -300""#, r#"ItemTransform="1 0 0 1 inf -300""#);
    let bytes = zip_files(&[
        ("designmap.xml", DESIGNMAP),
        ("Resources/Graphic.xml", &graphic),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", &spread),
        ("Stories/Story_s1.xml", STORY),
    ]);
    let doc = import_idml(&bytes).unwrap();
    for s in &doc.swatches {
        if let SwatchValue::Color { color, .. } | SwatchValue::Paper { color } = &s.value {
            let parts: Vec<f32> = match *color {
                Color::Rgb { r, g, b } => vec![r, g, b],
                Color::Cmyk { c, m, y, k } => vec![c, m, y, k],
                Color::Gray { k } => vec![k],
            };
            assert!(parts.iter().all(|v| v.is_finite()), "swatch {} is not finite: {color:?}", s.name);
        }
    }
    for sp in doc.spreads.iter().chain(&doc.parents) {
        for p in &sp.pages {
            assert!(p.width.is_finite() && p.height.is_finite() && p.x.is_finite(), "page {p:?}");
        }
    }
    assert_eq!(doc.non_finite_item(), None);
}

/// Cell Options › Text › Rotation: quarter turns survive the round trip without a word, and an
/// angle between them is set to the nearest quarter turn, said once for the file (#1468).
#[test]
fn rotated_cell_text_round_trips_and_other_angles_snap_to_a_quarter_turn() {
    let mut d = Document::new(&NewDocument::default());
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 300.0), d.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(7, 1, 3, 0, 0, 300.0);
    t.cell_mut(0, 0).unwrap().rotation = 90.0;
    t.cell_mut(0, 1).unwrap().rotation = 270.0;
    d.story_mut(sid).unwrap().insert_table(0, t);
    let bytes = export_idml(&d);
    let story = zip_text(&bytes, "Stories/");
    assert!(story.contains(r#"RotationAngle="90""#) && story.contains(r#"RotationAngle="270""#), "{story}");

    let back = import_idml_report(&bytes, &|_| None).unwrap();
    let t = back.document.stories.values().find(|st| !st.tables.is_empty()).unwrap().tables.values().next().unwrap().clone();
    assert_eq!((t.cell(0, 0).unwrap().rotation, t.cell(0, 1).unwrap().rotation, t.cell(0, 2).unwrap().rotation), (90.0, 270.0, 0.0));
    assert!(back.warnings.iter().all(|w| !w.contains("quarter turn")), "{:?}", back.warnings);

    // Angles between quarter turns: each goes to the nearest one, and one line says so.
    let mut odd = Document::new(&NewDocument::default());
    let (_, sid) = odd.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 300.0), odd.default_layer(), "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(8, 1, 3, 0, 0, 300.0);
    for (c, angle) in [100.0, 200.0, -100.0].into_iter().enumerate() {
        t.cell_mut(0, c).unwrap().rotation = angle;
    }
    odd.story_mut(sid).unwrap().insert_table(0, t);
    let back = import_idml_report(&export_idml(&odd), &|_| None).unwrap();
    let t = back.document.stories.values().find(|st| !st.tables.is_empty()).unwrap().tables.values().next().unwrap().clone();
    assert_eq!([0, 1, 2].map(|c| t.cell(0, c).unwrap().rotation), [90.0, 180.0, 270.0]);
    let about: Vec<&String> = back.warnings.iter().filter(|w| w.contains("quarter turn")).collect();
    assert_eq!(about.len(), 1, "one line for the file, not one per cell: {:?}", back.warnings);
    assert!(about[0].starts_with("3 table cell(s)"), "{}", about[0]);
}

#[test]
fn style_names_with_a_literal_colon_survive_a_round_trip() {
    use designcraft_doc::styles::{CellStyle, CharacterStyle, ObjectStyle, ParagraphStyle, TableStyle};
    let names = ["Title: Big", "Group/Child: X", "Back\\slash: \\:"];
    let mut d = small_doc();
    for n in names {
        let st = d.styles_mut();
        st.paragraph.push(ParagraphStyle {
            name: n.into(),
            based_on: None,
            next_style: None,
            para: Default::default(),
            chars: Default::default(),
            shortcut: String::new(),
        });
        st.character.push(CharacterStyle { name: n.into(), based_on: None, chars: Default::default(), shortcut: String::new() });
        st.cell.push(CellStyle { name: n.into(), ..Default::default() });
        st.table.push(TableStyle { name: n.into(), ..Default::default() });
        st.object.push(ObjectStyle { name: n.into(), ..Default::default() });
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    for n in names {
        assert!(
            back.styles.paragraph.iter().any(|s| s.name == n),
            "paragraph {n:?}: {:?}",
            back.styles.paragraph.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
        assert!(back.styles.character.iter().any(|s| s.name == n), "character {n:?}");
        assert!(back.styles.cell.iter().any(|s| s.name == n), "cell {n:?}");
        assert!(back.styles.table.iter().any(|s| s.name == n), "table {n:?}");
        assert!(back.styles.object.iter().any(|s| s.name == n), "object {n:?}");
    }
    // A group is still written as an IDML `:` group path.
    assert_eq!(names::style_name_out(names::PARA_BUILTINS, "Group/Child"), "Group:Child");
    for n in names {
        assert_eq!(names::style_name_in(names::PARA_BUILTINS, &names::style_name_out(names::PARA_BUILTINS, n)), n);
    }
}

/// Split Document (EPUB only) comes from the style, or from its EPUB export tag map, and is
/// written back on the style.
#[test]
fn split_document_round_trips() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <RootParagraphStyleGroup Self="rp">
    <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12" SplitDocument="false"/>
    <ParagraphStyle Self="ParagraphStyle/Part" Name="Part" SplitDocument="true"/>
    <ParagraphStyle Self="ParagraphStyle/Chapter" Name="Chapter" SplitDocument="false">
      <StyleExportTagMap Self="uaStyleExportTagMapnEPUB" ExportType="EPUB" ExportTag="h1" ExportClass="" ExportAttributes="" SplitDocument="true" EmitCss="true"/>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" SplitDocument="false"/>
  </RootParagraphStyleGroup>
</idPkg:Styles>"#;
    let d = import_idml_with(&fixture_with_styles(xml), &|_| None).unwrap();
    let split = |d: &designcraft_doc::Document, name: &str| d.styles.export_tag(name, false).is_some_and(|t| t.split);
    assert!(split(&d, "Part") && split(&d, "Chapter") && !split(&d, "Body"));
    let back = import_idml(&export_idml(&d)).unwrap();
    assert!(split(&back, "Part") && split(&back, "Chapter") && !split(&back, "Body"));
}

/// Export Tagging (tag and class) of paragraph and character styles comes from the style's EPUB
/// export tag map, not another export type's, and is written back.
#[test]
fn export_tags_round_trip() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <RootCharacterStyleGroup Self="rc">
    <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
    <CharacterStyle Self="CharacterStyle/Lead" Name="Lead">
      <StyleExportTagMap Self="cs1" ExportType="PDF" ExportTag="Artifact" ExportClass="" ExportAttributes=""/>
      <StyleExportTagMap Self="cs2" ExportType="EPUB" ExportTag="em" ExportClass="lead" ExportAttributes="" SplitDocument="false" EmitCss="true"/>
    </CharacterStyle>
  </RootCharacterStyleGroup>
  <RootParagraphStyleGroup Self="rp">
    <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12"/>
    <ParagraphStyle Self="ParagraphStyle/Chapter" Name="Chapter" SplitDocument="false">
      <StyleExportTagMap Self="ps1" ExportType="PDF" ExportTag="H1" ExportClass="" ExportAttributes=""/>
      <StyleExportTagMap Self="ps2" ExportType="EPUB" ExportTag="h1" ExportClass="title" ExportAttributes="" SplitDocument="false" EmitCss="true"/>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body"/>
  </RootParagraphStyleGroup>
</idPkg:Styles>"#;
    let d = import_idml_with(&fixture_with_styles(xml), &|_| None).unwrap();
    let tag = |d: &designcraft_doc::Document, name: &str, character: bool| {
        d.styles.export_tag(name, character).map(|t| (t.tag.clone(), t.class.clone(), t.split))
    };
    let check = |d: &designcraft_doc::Document| {
        assert_eq!(tag(d, "Chapter", false), Some(("h1".into(), "title".into(), false)));
        assert_eq!(tag(d, "Lead", true), Some(("em".into(), "lead".into(), false)));
        assert_eq!(tag(d, "Body", false), None);
    };
    check(&d);
    check(&import_idml(&export_idml(&d)).unwrap());
}

/// EPUB Export Options › Split Document: off, one style (built in or not) or the styles' export
/// tags, read from the file's `EPubExportPreference` and written back.
#[test]
fn epub_split_document_round_trips() {
    use designcraft_doc::EpubSplit;
    let styles =
        STYLES.replace("</RootParagraphStyleGroup>", r#"<ParagraphStyle Self="ParagraphStyle/Chapter" Name="Chapter"/></RootParagraphStyleGroup>"#);
    assert!(styles.contains("ParagraphStyle/Chapter"), "the fixture has a paragraph style group");
    for (attrs, want) in [
        (r#"BreakDocument="false" ParagraphStyleName="ParagraphStyle/Chapter""#, EpubSplit::Off),
        (r#"BreakDocument="true" ParagraphStyleName="ParagraphStyle/Chapter""#, EpubSplit::Style("Chapter".into())),
        (r#"BreakDocument="true" ParagraphStyleName="ParagraphStyle/Text%3aBody""#, EpubSplit::Style("Text/Body".into())),
        (r#"BreakDocument="true" ParagraphStyleName="$ID/NormalParagraphStyle""#, EpubSplit::Style(designcraft_doc::BASIC_PARAGRAPH.into())),
        (r#"BreakDocument="true" ParagraphStyleName="""#, EpubSplit::ExportTags),
        (r#"BreakDocument="true" ParagraphStyleName="ParagraphStyle/Missing""#, EpubSplit::Off),
    ] {
        let prefs = PREFS.replace("</idPkg:Preferences>", &format!("<EPubExportPreference {attrs}/></idPkg:Preferences>"));
        let file = zip_files(&[
            ("designmap.xml", DESIGNMAP),
            ("Resources/Graphic.xml", GRAPHIC),
            ("Resources/Styles.xml", &styles),
            ("Resources/Preferences.xml", &prefs),
            ("MasterSpreads/MasterSpread_m1.xml", MASTER),
            ("Spreads/Spread_sp1.xml", SPREAD),
            ("Stories/Story_s1.xml", STORY),
        ]);
        let d = import_idml_with(&file, &|_| None).unwrap();
        assert_eq!(d.settings.epub_split, want, "{attrs}");
        assert_eq!(import_idml(&export_idml(&d)).unwrap().settings.epub_split, want, "{attrs}");
    }
}

/// Custom footnote marks, which InDesign has no setting for: export writes its Symbols style and
/// keeps the marks in a document label, which import reads back (a mark naming a character style
/// the file lacks keeps the reference's style alone).
#[test]
fn custom_footnote_marks_round_trip_through_a_document_label() {
    use designcraft_doc::{CustomMarks, MarksAfter, NoteMark};
    let mut d = Document::new(&NewDocument::default());
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: "Music".into(),
        based_on: None,
        chars: Default::default(),
        shortcut: String::new(),
    });
    let marks = CustomMarks {
        marks: vec![NoteMark { text: "\u{266A}".into(), char_style: "Music".into() }, NoteMark { text: "[\"x\"]".into(), ..Default::default() }],
        after: MarksAfter::Counter,
    };
    d.footnote_options.custom_marks = Some(marks.clone());
    let bytes = export_idml(&d);
    let designmap = zip_text(&bytes, "designmap.xml");
    assert!(designmap.contains("designcraft.footnoteMarks"), "the label: {designmap}");
    let prefs = zip_text(&bytes, "Resources/Preferences.xml");
    assert!(prefs.contains(r#"<FootnoteNumberingStyle type="enumeration">Symbols</FootnoteNumberingStyle>"#), "InDesign's nearest style: {prefs}");
    let back = import_idml(&bytes).unwrap();
    assert_eq!(back.footnote_options.custom_marks, Some(marks));
    // Without the character style in the file, the mark stays and takes the reference's style.
    std::sync::Arc::make_mut(&mut d.styles).character.retain(|s| s.name != "Music");
    let back = import_idml(&export_idml(&d)).unwrap();
    let got = back.footnote_options.custom_marks.unwrap();
    assert_eq!(got.marks[0].text, "\u{266A}");
    assert_eq!(got.marks[0].char_style, designcraft_doc::NO_CHAR_STYLE);
    // No custom marks: no label.
    assert!(!zip_text(&export_idml(&Document::new(&NewDocument::default())), "designmap.xml").contains("footnoteMarks"));
}

/// The package `bytes` with part `name` rewritten by `f` (every part of an exported package is text).
fn rewrite_part(bytes: &[u8], name: &str, f: impl Fn(String) -> String) -> Vec<u8> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts = Vec::new();
    for i in 0..z.len() {
        let mut e = z.by_index(i).unwrap();
        let mut text = String::new();
        e.read_to_string(&mut text).unwrap();
        let n = e.name().unwrap().to_string();
        if n != "mimetype" {
            let text = if n == name { f(text) } else { text };
            parts.push((n, text));
        }
    }
    let parts: Vec<(&str, &str)> = parts.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    zip_files(&parts)
}

/// A document with custom footnote marks over numbering style `style`.
fn custom_marks_doc(style: designcraft_doc::NumberStyle) -> Document {
    let mut d = Document::new(&NewDocument::default());
    d.footnote_options.style = style;
    d.footnote_options.custom_marks = Some(designcraft_doc::CustomMarks {
        marks: vec![designcraft_doc::NoteMark { text: "\u{2726}".into(), ..Default::default() }],
        after: designcraft_doc::MarksAfter::Repeat,
    });
    d
}

/// The numbering style under custom marks comes back with them: clearing the marks after a
/// round trip gives the footnotes that style again, not the Symbols written for InDesign.
#[test]
fn custom_footnote_marks_keep_the_style_under_them() {
    let d = custom_marks_doc(designcraft_doc::NumberStyle::LowerRoman);
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.footnote_options.custom_marks, d.footnote_options.custom_marks);
    assert_eq!(back.footnote_options.style, designcraft_doc::NumberStyle::LowerRoman);
}

/// InDesign keeps the label when its numbering style is changed there: the marks then don't
/// come back over the style chosen.
#[test]
fn custom_footnote_marks_count_only_while_the_style_is_symbols() {
    let bytes = export_idml(&custom_marks_doc(designcraft_doc::NumberStyle::Arabic));
    let symbols = r#"<FootnoteNumberingStyle type="enumeration">Symbols</FootnoteNumberingStyle>"#;
    let changed = rewrite_part(&bytes, "Resources/Preferences.xml", |t| {
        assert!(t.contains(symbols));
        t.replace(symbols, r#"<FootnoteNumberingStyle type="enumeration">Arabic</FootnoteNumberingStyle>"#)
    });
    let back = import_idml(&changed).unwrap();
    assert_eq!(back.footnote_options.custom_marks, None);
    assert_eq!(back.footnote_options.style, designcraft_doc::NumberStyle::Arabic);
}

/// A custom marks label past its size cap isn't parsed: a file can't make import build marks
/// of any size before their limits apply.
#[test]
fn an_oversized_footnote_marks_label_is_not_read() {
    let bytes = export_idml(&custom_marks_doc(designcraft_doc::NumberStyle::Arabic));
    let padded = rewrite_part(&bytes, "designmap.xml", |t| {
        assert!(t.contains(r#"Value="{"#));
        // Still valid JSON, only larger than the cap.
        t.replacen(r#"Value="{"#, &format!(r#"Value="{{{}"#, " ".repeat(crate::names::MAX_FOOTNOTE_MARKS_LABEL)), 1)
    });
    assert!(import_idml(&padded).unwrap().footnote_options.custom_marks.is_none());
    // Within the cap the same label is read.
    assert!(import_idml(&bytes).unwrap().footnote_options.custom_marks.is_some());
}

/// The largest marks the limits allow (every mark at its longest, each with a character style of
/// the longest name a mark takes) come back from IDML: the label export writes always fits what
/// import reads.
#[test]
fn the_largest_custom_marks_survive_idml() {
    let mut d = Document::new(&NewDocument::default());
    let name = "\u{1F3B5}".repeat(designcraft_doc::MAX_MARK_STYLE_CHARS);
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: name.clone(),
        based_on: None,
        chars: Default::default(),
        shortcut: String::new(),
    });
    let mark = designcraft_doc::NoteMark { text: "\u{1F3B6}".repeat(designcraft_doc::MAX_MARK_CHARS), char_style: name };
    d.footnote_options.custom_marks =
        Some(designcraft_doc::CustomMarks { marks: vec![mark; designcraft_doc::MAX_CUSTOM_MARKS], after: designcraft_doc::MarksAfter::Repeat });
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(back.footnote_options.custom_marks, d.footnote_options.custom_marks);
}

/// A mark whose character style has a longer name than a mark takes (only a hand-made file can
/// hold one) is written without it, so the label still fits.
#[test]
fn a_mark_style_name_past_the_cap_is_left_out_of_the_label() {
    let mut d = custom_marks_doc(designcraft_doc::NumberStyle::Arabic);
    let name = "s".repeat(designcraft_doc::MAX_MARK_STYLE_CHARS + 1);
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: name.clone(),
        based_on: None,
        chars: Default::default(),
        shortcut: String::new(),
    });
    if let Some(c) = d.footnote_options.custom_marks.as_mut() {
        c.marks[0].char_style = name;
    }
    let back = import_idml(&export_idml(&d)).unwrap();
    let marks = back.footnote_options.custom_marks.unwrap().marks;
    assert_eq!(marks[0].char_style, designcraft_doc::NO_CHAR_STYLE);
}

/// Text typed over a cross-reference's generated text is kept as shown, its page number live
/// (InDesign's cross-reference page number variable, found by its `AssociatedTextVariable`),
/// tracked insertions in and deletions out. The edits survive export and import.
#[test]
fn keeps_edited_cross_reference_text() {
    let story = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
<Story Self="s1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">
<CrossReferenceSource Self="x1" AppliedFormat="n"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Page </Content></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><TextVariableInstance Self="v1" Name="Seitenzahl" ResultText="7" AssociatedTextVariable="dTextVariablen&lt;?AID 001b?&gt;TV XRefPageNumber"/></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>: Bove, Vinny. </Content><Change Self="c1" ChangeType="InsertedText"><Content>"Advent Horizon."</Content></Change><Change Self="c2" ChangeType="DeletedText"><Content> (draft)</Content></Change><Content> 1996.</Content></CharacterStyleRange></CrossReferenceSource>
<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content> and </Content></CharacterStyleRange>
<CrossReferenceSource Self="x2" AppliedFormat="n"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>"Intro" on page </Content><TextVariableInstance Self="v2" Name="&lt;?AID 001b?&gt;TV XRefPageNumber" ResultText="3" AssociatedTextVariable="dTextVariablen&lt;?AID 001b?&gt;TV XRefPageNumber"/></CharacterStyleRange></CrossReferenceSource>
</ParagraphStyleRange></Story></idPkg:Story>"#;
    let d = import_idml(&fixture_with_story(story)).unwrap();
    d.check().unwrap();
    let s = d.stories.values().find(|s| !s.xrefs.is_empty()).expect("story with cross-references");
    assert_eq!(s.xrefs.len(), 2);
    assert_eq!(s.xrefs[0].text.as_deref(), Some("Page <pageNum />: Bove, Vinny. \"Advent Horizon.\" 1996."));
    assert_eq!(s.xrefs[0].page.as_deref(), Some("7"));
    // Its destination is gone: the text and page it last showed.
    assert_eq!(designcraft_compose::xref::xref_text(&d, &s.xrefs[0], None), "Page 7: Bove, Vinny. \"Advent Horizon.\" 1996.");
    assert_eq!(s.xrefs[1].text.as_deref(), Some("\"Intro\" on page <pageNum />"), "with no destination to generate from, the text as shown");
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    let b = back.stories.values().find(|s| !s.xrefs.is_empty()).unwrap();
    assert_eq!(b.xrefs[0].text, s.xrefs[0].text);
    assert_eq!(b.xrefs[0].page, s.xrefs[0].page);
}

/// Saved cross-reference text counts as generated only when it is exactly what its format
/// generates for its destination: text added after it (or anywhere else) is an edit, and kept.
#[test]
fn only_exactly_generated_cross_reference_text_is_regenerated() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Results\nSee", ParaFormat::default()).unwrap();
    let target = d.paragraph_anchor(sid, 0).unwrap();
    d.xref_formats.push(designcraft_doc::XrefFormat { name: "Page".into(), definition: "Page <pageNum />".into() });
    for t in ["Page <pageNum />, revised", "Page <pageNum />", "Seite <pageNum />"] {
        let st = d.story_mut(sid).unwrap();
        let end = st.len();
        st.insert(end, " ");
        let x = designcraft_doc::CrossRef { target, format: "Page".into(), text: Some(t.into()), page: Some("1".into()) };
        st.insert_xref(end + 1, x);
    }
    d.check().unwrap();
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    let s = back.stories.values().find(|s| !s.xrefs.is_empty()).unwrap();
    let got: Vec<Option<&str>> = s.xrefs.iter().map(|x| x.text.as_deref()).collect();
    assert_eq!(got, [Some("Page <pageNum />, revised"), None, Some("Seite <pageNum />")]);
}

/// A story part holding `before`, then the anchored text frame `a1` (120 × 40 pt) with
/// attributes `attrs` (its story reference), then `after`.
fn story_with_anchored_text_frame(before: &str, attrs: &str, after: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0">
  <Story Self="s1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Text%3aBody">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>{before}</Content>
        <TextFrame Self="a1" {attrs} PreviousTextFrame="n" NextTextFrame="n" ItemTransform="1 0 0 1 10 5">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="-10 -45"/><PathPointType Anchor="-10 -5"/><PathPointType Anchor="110 -5"/><PathPointType Anchor="110 -45"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <AnchoredObjectSetting AnchoredPosition="InlinePosition"/>
        </TextFrame>
        <Content>{after}</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#
    )
}

/// An anchored text frame whose ParentStory is unknown or missing gets an empty story threaded to
/// it. The empty story was registered under one key and looked up under another when threading,
/// so the frame was left out of its thread and the import failed ("embedded text frame … not in
/// its story's thread").
#[test]
fn anchored_text_frames_with_unknown_stories_import_with_empty_ones() {
    for attrs in [r#"ParentStory="nope""#, ""] {
        let d = import_idml_with(&fixture_with_story(&story_with_anchored_text_frame("Before ", attrs, " after")), &|_| None).unwrap();
        d.check().unwrap();
        let host = d.stories.values().find(|s| s.text.starts_with("Before")).unwrap();
        let frame = &host.objects[0].item;
        let shown = d.story(frame.text_frame().unwrap().story).unwrap();
        assert!(shown.text.is_empty(), "{attrs}");
        assert_eq!(shown.frames, vec![frame.id], "{attrs}");
    }
}

#[test]
fn hyperlink_visible_accepts_both_spellings_of_true() {
    use crate::import::xsd_true;
    assert!(xsd_true(Some("true")) && xsd_true(Some("1")) && xsd_true(Some(" 1 ")) && xsd_true(Some("true\n")));
    assert!(!xsd_true(Some("false")) && !xsd_true(Some("0")) && !xsd_true(None));
}

#[test]
fn toc_import_retains_book_preference_without_activating_book_scope() {
    use designcraft_doc::TocScope;
    for preference in [None, Some(false), Some(true)] {
        let attribute = preference.map_or(String::new(), |value| format!(" IncludeBookDocuments=\"{value}\""));
        let styles = TOC_STYLES.replace("<TOCStyle Self=", &format!("<TOCStyle{attribute} Self="));
        let doc = import_idml(&fixture_with_table_styles(&styles, TOC_STORY)).unwrap();
        let toc = &doc.tocs[0];
        assert_eq!(toc.scope, TocScope::CurrentDocument);
        assert_eq!(toc.idml_include_book_documents, preference);
        let exported = export_idml(&doc);
        let back = import_idml(&exported).unwrap();
        assert_eq!(back.tocs[0].scope, TocScope::CurrentDocument);
        assert_eq!(back.tocs[0].idml_include_book_documents, Some(preference.unwrap_or(false)));
    }
}

#[test]
fn toc_import_reads_the_book_preference_in_either_xsd_boolean_spelling() {
    for (written, expected) in [("1", true), ("0", false)] {
        let styles = TOC_STYLES.replace("<TOCStyle Self=", &format!("<TOCStyle IncludeBookDocuments=\"{written}\" Self="));
        let doc = import_idml(&fixture_with_table_styles(&styles, TOC_STORY)).unwrap();
        assert_eq!(doc.tocs[0].idml_include_book_documents, Some(expected), "{written}");
    }
}

#[test]
fn drop_shadow_zero_and_near_zero_distance_preserve_angle_on_round_trip() {
    use designcraft_doc::{DropShadow, Item, ItemId};
    for (on, distance) in [(true, 0.0), (false, 1e-8)] {
        let mut d = Document::new(&NewDocument::default());
        let layer = d.default_layer();
        let id = ItemId(d.alloc());
        let mut r = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 80.0)));
        r.effects.drop_shadow = DropShadow { on, distance, angle: 30.0, ..DropShadow::default() };
        d.insert_item(SpreadRef::Doc(0), r, None).unwrap();

        let bytes = export_idml(&d);
        let back = import_idml(&bytes).unwrap();
        let ds = &back.spreads[0].items[0].effects.drop_shadow;
        assert_eq!(ds.on, on, "on={on} distance={distance}");
        assert!((ds.angle - 30.0).abs() < 1e-6, "on={on} distance={distance} got {ds:?}");
    }
}

#[test]
fn table_options_round_trip() {
    let story = r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange><Content>Table 1</Content><Br/></CharacterStyleRange></ParagraphStyleRange>
<ParagraphStyleRange><CharacterStyleRange>
<Table HeaderRowCount="1" FooterRowCount="0" BreakHeaders="OncePerPage" SkipFirstHeader="true" StrokeOrder="RowOnTop"
  NumHeaderColumns="1" CaptionParagraphCount="1" CaptionPosition="BeforeTable">
  <Row Name="0" MinimumHeight="24"/><Row Name="1" MinimumHeight="24"/>
  <Column Name="0" SingleColumnWidth="60"/><Column Name="1" SingleColumnWidth="60"/>
  <Cell Name="0:0"><ParagraphStyleRange><CharacterStyleRange><Content>Head</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
  <Cell Name="1:0"><ParagraphStyleRange><CharacterStyleRange><Content>Value</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
  <Cell Name="0:1"><ParagraphStyleRange><CharacterStyleRange><Content>Row</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
  <Cell Name="1:1"><ParagraphStyleRange><CharacterStyleRange><Content>1</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
    // The options this file sets, and the caption paragraph's text, for one imported document.
    let read = |d: &Document| {
        d.check().unwrap();
        let s = d.stories.values().find(|s| !s.tables.is_empty()).unwrap();
        let (id, t) = s.tables.iter().next().unwrap();
        let o = &t.options;
        let ranges = s.para_ranges();
        let captions: Vec<String> = s
            .paras
            .iter()
            .zip(&ranges)
            .filter(|(p, _)| p.caption_of == Some(*id))
            .map(|(_, r)| s.text[r.clone()].trim_end_matches('\n').to_string())
            .collect();
        let options = (o.header_break, o.footer_break, o.skip_first_header, o.skip_last_footer, o.stroke_order, o.header_cols, o.header_cols_side);
        (options, o.caption_position, captions)
    };
    let d = import_idml(&fixture_with_story(story)).unwrap();
    let (options, position, captions) = read(&d);
    assert_eq!(
        options,
        (
            designcraft_doc::Break::OncePerPage,
            designcraft_doc::Break::EveryColumn,
            true,
            false,
            designcraft_doc::StrokeOrder::RowsInFront,
            1,
            designcraft_doc::HeaderSide::Left
        )
    );
    assert_eq!(position, designcraft_doc::CaptionPosition::Before);
    assert_eq!(captions, ["Table 1"], "the paragraph before the table is its caption");

    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(read(&back), (options, position, captions), "export then import keeps the options and the caption");
}

#[test]
fn a_table_in_a_path_story_imports_as_text() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 100.0), lid, "Along", ParaFormat::default()).unwrap();
    let it = d.item_mut(fid).unwrap();
    it.shape = Shape::Path;
    it.path = shapes::line(designcraft_geom::Point::new(40.0, 80.0), designcraft_geom::Point::new(400.0, 80.0));
    it.text_frame_mut().unwrap().options.path = Some(designcraft_doc::PathType::default());
    // A cell holding an anchored text frame: the frame stays anchored in the text.
    let (inner, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 60.0, 30.0), lid, "Inside", ParaFormat::default()).unwrap();
    let child = d.item(inner).unwrap().clone();
    d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != inner);
    let mut t = designcraft_doc::Table::new(d.alloc(), 1, 2, 0, 0, 100.0);
    t.cell_mut(0, 0).unwrap().text.insert(0, "Left");
    t.cell_mut(0, 0)
        .unwrap()
        .text
        .insert_object(4, designcraft_doc::AnchoredObject::new(child, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 }));
    t.cell_mut(0, 1).unwrap().text.insert(0, "Right");
    // A footnote in a cell keeps its text.
    t.cell_mut(0, 1).unwrap().text.insert_note(5, "Cell note", ParaFormat::default());
    d.story_mut(sid).unwrap().insert_table(5, t);
    d.check().unwrap();
    let r = import_idml_report(&export_idml(&d), &|_| None).unwrap();
    r.document.check().unwrap();
    let path_story = r
        .document
        .spreads
        .iter()
        .flat_map(|sp| sp.items.iter())
        .find_map(|it| it.text_frame().filter(|tf| tf.options.path.is_some()).map(|tf| tf.story))
        .expect("type on a path");
    let story = r.document.story(path_story).unwrap();
    assert!(story.tables.is_empty() && !story.text.contains(st::TABLE_ANCHOR), "{:?}", story.text);
    assert!(story.text.contains("Left") && story.text.contains("Right"), "{:?}", story.text);
    let shows = |o: &std::sync::Arc<designcraft_doc::AnchoredObject>| {
        o.item.text_frame().and_then(|tf| r.document.story(tf.story)).is_some_and(|s| s.text.contains("Inside"))
    };
    assert!(story.objects.iter().any(shows), "{:?}", story.objects);
    assert!(story.notes.iter().any(|n| n.text.text.contains("Cell note")), "{:?}", story.notes);
    let name = r.story_ids.iter().find(|(_, v)| **v == path_story).map(|(k, _)| k.as_str()).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains(name) && w.contains("on a path")), "{:?}", r.warnings);
}

/// Only a story whose every frame is a path has its tables read as text. A link after the table
/// covers the same words either way.
#[test]
fn a_path_storys_tables_stay_when_another_frame_holds_them() {
    use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource};
    // Each frame of the thread: whether it is a path.
    for (thread, stays) in
        [(&[true][..], false), (&[true, true], false), (&[true, false], true), (&[false, true], true), (&[true, false, true], true), (&[false], true)]
    {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let mut frames = Vec::new();
        for (i, path) in thread.iter().enumerate() {
            let y = 40.0 + 200.0 * i as f64;
            let text = if i == 0 { "Before\nafter" } else { "" };
            let (id, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, y, 400.0, y + 150.0), lid, text, ParaFormat::default()).unwrap();
            if *path {
                let it = d.item_mut(id).unwrap();
                it.shape = Shape::Path;
                it.path = shapes::line(designcraft_geom::Point::new(40.0, y), designcraft_geom::Point::new(400.0, y));
                it.text_frame_mut().unwrap().options.path = Some(designcraft_doc::PathType::default());
            }
            if let Some(from) = frames.last() {
                d.thread(*from, id).unwrap();
            }
            frames.push(id);
        }
        let sid = d.item(frames[0]).unwrap().text_frame().unwrap().story;
        let mut inner = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 40.0);
        inner.cell_mut(0, 0).unwrap().text.insert(0, "Nested");
        let mut t = designcraft_doc::Table::new(d.alloc(), 1, 2, 0, 0, 100.0);
        t.cell_mut(0, 0).unwrap().text.insert(0, "Cell");
        t.cell_mut(0, 1).unwrap().text.insert_table(0, inner);
        d.story_mut(sid).unwrap().insert_table("Before\n".len(), t);
        let start = d.story(sid).unwrap().text.find("after").unwrap();
        let id = d.alloc();
        let source = HyperlinkSource::Text { story: sid, start, end: start + "after".len() };
        d.hyperlinks.push(Hyperlink { id, name: "Link".into(), source, dest: HyperlinkDest::Url("https://example.com/".into()), visible: false });
        d.check().unwrap();

        let r = import_idml_report(&export_idml(&d), &|_| None).unwrap();
        r.document.check().unwrap();
        let HyperlinkSource::Text { story, start, end } = r.document.hyperlinks[0].source else { panic!("a text link") };
        let story = r.document.story(story).unwrap();
        assert_eq!(&story.text[start..end], "after", "{thread:?}");
        assert_eq!(story.frames.len(), thread.len(), "{thread:?}");
        let nested = story.tables.values().next().map(|t| t.cell(0, 1).unwrap().text.tables.len());
        assert_eq!(nested, stays.then_some(1), "{thread:?}: {:?}", story.text);
        assert_eq!(r.warnings.iter().any(|w| w.contains("on a path")), !stays, "{thread:?}: {:?}", r.warnings);
        assert!(stays || story.text.contains("Cell") && story.text.contains("Nested"), "{thread:?}: {:?}", story.text);
    }
}

#[test]
fn drop_shadow_use_global_light_without_preference_keeps_offset_angle() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
      <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
      <Spread Self="s">
        <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
        <Rectangle Self="r0" ItemTransform="1 0 0 1 0 0">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
            <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <TransparencySetting>
            <DropShadowSetting Mode="Drop" XOffset="7" YOffset="7" UseGlobalLight="true"/>
          </TransparencySetting>
        </Rectangle>
      </Spread>
    </idPkg:Spread>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread)])).unwrap();
    let ds = &d.spreads[0].items[0].effects.drop_shadow;
    assert!(ds.on);
    assert!(!ds.global_light, "no GlobalLightAngle preference in package, so offset angle wins");
    assert!((ds.angle - 135.0).abs() < 1e-6, "{ds:?}");
}

#[test]
fn fill_drop_shadow_use_global_light_without_preference_keeps_offset_angle() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
      <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
      <Spread Self="s">
        <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
        <Rectangle Self="r0" ItemTransform="1 0 0 1 0 0">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
            <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <FillTransparencySetting>
            <DropShadowSetting Mode="Drop" XOffset="7" YOffset="7" UseGlobalLight="true"/>
          </FillTransparencySetting>
        </Rectangle>
      </Spread>
    </idPkg:Spread>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread)])).unwrap();
    let ds = d.spreads[0].items[0].transparency(designcraft_doc::Level::Fill).unwrap().effects.drop_shadow;
    assert!(ds.on);
    assert!(!ds.global_light, "no GlobalLightAngle preference in package, so offset angle wins");
    assert!((ds.angle - 135.0).abs() < 1e-6, "{ds:?}");
    let xml = zip_text(&export_idml(&d), "Spreads/");
    let root = crate::xml::parse(xml.as_bytes()).unwrap();
    let setting = root.find("Spread").and_then(|s| s.find("Rectangle")).and_then(|r| r.find("FillTransparencySetting"));
    let setting = setting.and_then(|t| t.find("DropShadowSetting")).unwrap();
    for offset in ["XOffset", "YOffset"] {
        assert!((setting.num(offset).unwrap() - 7.0).abs() < 1e-3, "{offset}: {xml}");
    }
}

#[test]
fn graphic_drop_shadow_use_global_light_without_preference_keeps_offset_angle() {
    let designmap = r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d">
      <idPkg:Spread src="Spreads/Spread_s.xml"/>
    </Document>"#;
    let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="19.0">
      <Spread Self="s">
        <Page Self="p" GeometricBounds="0 0 200 200" ItemTransform="1 0 0 1 0 0"/>
        <Rectangle Self="r0" ItemTransform="1 0 0 1 0 0">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/>
            <PathPointType Anchor="100 100"/><PathPointType Anchor="100 0"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <Image Self="im" ItemTransform="1 0 0 1 0 0">
            <Properties><GraphicBounds Left="0" Top="0" Right="40" Bottom="30"/></Properties>
            <TransparencySetting>
              <DropShadowSetting Mode="Drop" XOffset="7" YOffset="7" UseGlobalLight="true"/>
            </TransparencySetting>
            <Link Self="lk" LinkResourceURI="file:/missing/photo.jpg" LinkResourceFormat="$ID/JPEG" StoredState="Normal"/>
          </Image>
        </Rectangle>
      </Spread>
    </idPkg:Spread>"#;
    let d = import_idml(&zip_files(&[("designmap.xml", designmap), ("Spreads/Spread_s.xml", spread)])).unwrap();
    let ds = d.spreads[0].items[0].transparency(designcraft_doc::Level::Graphic).unwrap().effects.drop_shadow;
    assert!(ds.on);
    assert!(!ds.global_light, "no GlobalLightAngle preference in package, so offset angle wins");
    assert!((ds.angle - 135.0).abs() < 1e-6, "{ds:?}");
    let xml = zip_text(&export_idml(&d), "Spreads/");
    let root = crate::xml::parse(xml.as_bytes()).unwrap();
    let image = root.find("Spread").and_then(|s| s.find("Rectangle")).and_then(|r| r.find("Image"));
    let setting = image.and_then(|i| i.find("TransparencySetting")).and_then(|t| t.find("DropShadowSetting")).unwrap();
    for offset in ["XOffset", "YOffset"] {
        assert!((setting.num(offset).unwrap() - 7.0).abs() < 1e-3, "{offset}: {xml}");
    }
}

#[test]
fn table_caption_import_is_bounded_by_the_story_not_the_command_limit() {
    // Editing a caption's text can make it longer than `table.options` makes one.
    let paras: String = (0..25).map(|i| format!("<Content>P{i}</Content><Br/>")).collect();
    for count in ["22", "1e9"] {
        let story = format!(
            r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging">
<Story Self="s1"><ParagraphStyleRange><CharacterStyleRange>{paras}</CharacterStyleRange></ParagraphStyleRange>
<ParagraphStyleRange><CharacterStyleRange>
<Table HeaderRowCount="0" FooterRowCount="0" CaptionParagraphCount="{count}" CaptionPosition="BeforeTable">
  <Row Name="0" MinimumHeight="24"/>
  <Column Name="0" SingleColumnWidth="60"/>
  <Cell Name="0:0"><ParagraphStyleRange><CharacterStyleRange><Content>A</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
</Table></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#
        );
        let d = import_idml(&fixture_with_story(&story)).unwrap();
        d.check().unwrap();
        let s = d.stories.values().find(|s| !s.tables.is_empty()).unwrap();
        let id = *s.tables.keys().next().unwrap();
        let anchor = s.paras.iter().position(|p| p.table == Some(id)).unwrap();
        let caption = s.caption_paras(id);
        if count == "22" {
            assert!(anchor > 22, "the story has more paragraphs before the table than the caption");
            assert_eq!(caption.len(), 22, "every caption paragraph the file names");
        } else {
            assert_eq!(caption, (0..anchor).collect::<Vec<_>>(), "a count past the story's edge claims the paragraphs there are");
        }
    }
}

#[test]
fn export_warns_about_next_and_previous_page_number_markers() {
    let export = |text: &str| {
        let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
        let lid = d.default_layer();
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 300.0, 200.0), lid, text, ParaFormat::default()).unwrap();
        export_idml_report(&d, &ExportOptions::default()).1
    };
    let warnings = export(&format!("Continued on page {}, from page {}", st::NEXT_PAGE_NUMBER, st::PREV_PAGE_NUMBER));
    assert!(warnings.iter().any(|w| w.starts_with("2 next or previous page number marker(s)")), "{warnings:?}");
    let warnings = export(&format!("Page {}", st::PAGE_NUMBER));
    assert!(!warnings.iter().any(|w| w.contains("page number marker")), "{warnings:?}");
}
