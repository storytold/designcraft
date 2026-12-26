//! Conditional text through IDML: each condition's `Self` id and the `AppliedConditions` lists
//! that name it.

use designcraft_doc::Condition;

use super::*;

/// A document whose one story reads "Shown text. Secret text.", with "Secret text." tagged with
/// the hidden conditions `names`, and a footnote whose text is tagged the same way.
fn tagged(names: &[&str]) -> Document {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Shown text. Secret text.", ParaFormat::default()).unwrap();
    let list: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    for n in names {
        d.conditions.push(Condition { name: n.to_string(), color: [200, 40, 40], visible: false });
    }
    let s = d.story_mut(sid).unwrap();
    s.format_chars(12..24, |f| f.over.conditions = Some(list.clone()));
    s.insert_note(4, "Secret note.", ParaFormat::default());
    std::sync::Arc::make_mut(&mut s.notes[0]).text.format_chars(0..12, |f| f.over.conditions = Some(list.clone()));
    d.check().unwrap();
    d
}

/// The conditions on the body text's runs and on the footnote text's runs.
fn conditions_on_text(d: &Document) -> (Vec<Option<Vec<String>>>, Vec<Option<Vec<String>>>) {
    let st = d.stories.values().find(|st| st.text.contains("Secret")).unwrap();
    let body = st.runs().map(|(_, f)| f.over.conditions.clone()).collect();
    let note = st.notes[0].text.runs().map(|(_, f)| f.over.conditions.clone()).collect();
    (body, note)
}

/// Out to IDML and back: the conditions come back as they were, and the body and footnote text
/// carry exactly the conditions `names` they were tagged with.
fn assert_round_trip(names: &[&str]) {
    let d = tagged(names);
    let bytes = export_idml(&d);
    let back = import_idml(&bytes).unwrap();
    assert_eq!(back.conditions, d.conditions, "the conditions themselves come back");
    let want = Some(names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
    let (body, note) = conditions_on_text(&back);
    assert!(body.contains(&want), "the hidden text keeps its conditions {names:?}: {body:?}");
    assert!(note.contains(&want), "the hidden footnote text keeps its conditions {names:?}: {note:?}");
    // Each condition's id is one token of a reference list, and the text refers to that id.
    let map = zip_text(&bytes, "designmap.xml");
    let stories = zip_text(&bytes, "Stories/");
    let map = crate::xml::parse(map.as_bytes()).unwrap();
    for n in names {
        let cond = map.find_all("Condition").find(|e| e.get("Name") == Some(n)).unwrap();
        let id = cond.get("Self").unwrap();
        assert!(!id.chars().any(char::is_whitespace), "the id of {n:?} has no whitespace: {id:?}");
        assert!(stories.contains(id), "the text refers to {n:?} by its id {id:?}");
    }
}

#[test]
fn a_condition_whose_name_has_a_space_stays_on_its_text() {
    assert_round_trip(&["Print Only"]);
}

#[test]
fn two_conditions_on_one_run_both_stay() {
    assert_round_trip(&["Print Only", "Draft"]);
}

#[test]
fn condition_names_with_escaped_and_non_ascii_characters_stay_on_their_text() {
    assert_round_trip(&["50% off", "Note: web", "Überprüfung läuft", "版 一\u{3000}二", "tab\there", "no\u{a0}break"]);
}

#[test]
fn names_that_escape_alike_stay_apart() {
    assert_round_trip(&["Print Only", "Print%20Only", "Print%2520Only"]);
    // Each tagged on its own run: every run gets its own condition back.
    let names = ["Print Only", "Print%20Only"];
    let mut d = tagged(&names);
    let sid = *d.stories.keys().next().unwrap();
    let s = d.story_mut(sid).unwrap();
    s.format_chars(0..11, |f| f.over.conditions = Some(vec![names[0].into()]));
    s.format_chars(12..24, |f| f.over.conditions = Some(vec![names[1].into()]));
    let back = import_idml(&export_idml(&d)).unwrap();
    let (body, _) = conditions_on_text(&back);
    for n in names {
        assert!(body.contains(&Some(vec![n.to_string()])), "a run keeps {n:?} alone: {body:?}");
    }
}

/// Files written before this change, and by other apps, name conditions by whatever `Self` id
/// they chose; the text's references are looked up by that id.
#[test]
fn reads_condition_ids_written_by_other_apps() {
    let map = DESIGNMAP.replace(
        r#"<idPkg:Story src"#,
        r#"<Condition Self="Condition/Draft" Name="Draft" Visible="false"/>
  <Condition Self="u9c" Name="Print Only" Visible="true"/>
  <idPkg:Story src"#,
    );
    let story = STORY.replacen(
        r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#,
        r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" AppliedConditions="Condition/Draft u9c">"#,
        1,
    );
    let d = import_idml(&zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]))
    .unwrap();
    assert_eq!(d.conditions.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Draft", "Print Only"]);
    let st = d.stories.values().next().unwrap();
    assert_eq!(st.char_format_at(0).over.conditions, Some(vec!["Draft".to_string(), "Print Only".to_string()]));
}
