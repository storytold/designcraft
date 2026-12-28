//! The rule stand-ins ([`designcraft_doc::Styles::rule_names`]) stay with a style's look.

use designcraft_doc::{GrepStyle, RuleNames};
use serde_json::json;

use crate::Session;

/// `P`, whose GREP rule names `Bold` and applies `Bold (P)`, and `Q` based on it.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for name in ["Bold", "Bold (P)"] {
        s.execute("style.character.create", &json!({"name": name})).unwrap();
    }
    s.execute("style.paragraph.create", &json!({"name": "P"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Q", "basedOn": "P"})).unwrap();
    s.edit(|d, _| {
        let st = d.styles_mut();
        st.para_mut("P").unwrap().para.grep_styles = Some(vec![GrepStyle { style: "Bold".into(), pattern: "b".into() }]);
        let chars = [("Bold".to_string(), "Bold (P)".to_string())].into();
        st.rule_names.insert("P".into(), RuleNames { chars, ..Default::default() });
        Ok(())
    })
    .unwrap();
    s
}

/// The character style the GREP rule of `style` applies.
fn applied(s: &Session, style: &str) -> String {
    s.doc().unwrap().doc.styles.resolve_para_style(style).0.grep_styles[0].style.clone()
}

#[test]
fn deleting_a_parent_with_preserve_formatting_keeps_the_childs_stand_ins() {
    let mut s = session();
    assert_eq!(applied(&s, "Q"), "Bold (P)");
    s.execute("style.delete", &json!({"kind": "paragraph", "name": "P", "replaceWith": designcraft_doc::NO_PARA_STYLE})).unwrap();
    assert_eq!(applied(&s, "Q"), "Bold (P)");
}

#[test]
fn a_copy_of_a_stand_in_is_a_stand_in() {
    let mut s = session();
    s.edit(|d, _| {
        d.styles_mut().stand_ins.insert("Bold (P)".into());
        Ok(())
    })
    .unwrap();
    s.execute("style.duplicate", &json!({"kind": "character", "name": "Bold (P)", "to": "Copy"})).unwrap();
    s.execute("style.duplicate", &json!({"kind": "character", "name": "Bold", "to": "Plain"})).unwrap();
    let stand_ins = &s.doc().unwrap().doc.styles.stand_ins;
    assert!(stand_ins.contains("Copy"), "{stand_ins:?}");
    assert!(!stand_ins.contains("Plain"), "{stand_ins:?}");
}

#[test]
fn a_copied_style_keeps_its_stand_ins() {
    let mut s = session();
    s.execute("style.duplicate", &json!({"kind": "paragraph", "name": "P", "to": "Copy"})).unwrap();
    assert_eq!(applied(&s, "Copy"), applied(&s, "P"));
    assert_eq!(applied(&s, "Copy"), "Bold (P)");
}
