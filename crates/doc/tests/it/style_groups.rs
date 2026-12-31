//! Style groups: the tree the style panels draw.

use designcraft_doc::{CharacterStyle, StyleKind, Styles};

/// A style in `A/B` and a stored empty group `A/C` give one group `A` holding both `B` (with the
/// style) and `C` (with none); built-in styles stay at the root.
#[test]
fn group_tree_nests_groups_and_keeps_empty_ones() {
    let mut styles = Styles::default();
    styles.character.push(CharacterStyle { name: "A/B/x".into(), based_on: None, chars: Default::default(), shortcut: String::new() });
    styles.groups.add(StyleKind::Character, "A/C");

    let root = styles.group_tree(StyleKind::Character);
    assert!(root.styles.iter().all(|n| StyleKind::Character.is_builtin(n)), "only built-ins at the root: {:?}", root.styles);
    let [a] = root.groups.as_slice() else { panic!("one top-level group: {root:?}") };
    let sub: Vec<&str> = a.groups.iter().map(|g| g.path.as_str()).collect();
    assert_eq!(sub, ["A/B", "A/C"]);
    assert_eq!(a.groups[0].styles, ["A/B/x"]);
    assert!(a.groups[1].styles.is_empty() && a.groups[1].groups.is_empty());
    assert!(a.styles.is_empty());
}
