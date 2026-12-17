use designcraft_doc::GraphicLayerOptions;

fn options(layers: &[&[(&str, &str)]]) -> GraphicLayerOptions {
    let layer = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    GraphicLayerOptions { layers: layers.iter().map(|l| layer(l)).collect(), ..Default::default() }
}

fn layer<'a>(name: &'a str, original: &'a str, current: &'a str) -> [(&'a str, &'a str); 3] {
    [("Name", name), ("OriginalVisibility", original), ("CurrentVisibility", current)]
}

#[test]
fn a_choice_that_changes_nothing_keeps_the_defaults() {
    assert_eq!(options(&[&layer("$ID/A", "true", "true"), &layer("$ID/B", "false", "false")]).kept_layer_choice(), None);
    let mut states = options(&[&layer("$ID/A", "true", "true")]);
    states.layers[0].insert("HasViewState".into(), "true".into());
    assert_eq!(states.kept_layer_choice(), None);
    assert!(states.has_visibility_overrides());
}

#[test]
fn a_choice_lists_the_hidden_and_the_named_layers() {
    let choice = options(&[&layer("$ID/A", "true", "false"), &layer("B", "false", "true")]).kept_layer_choice();
    assert_eq!(choice, Some((vec!["A".to_string()], vec!["A".to_string(), "B".to_string()])));
}

#[test]
fn a_choice_that_cannot_be_told_by_name_fails_closed() {
    // A layer without a name can't be hidden or shown by name.
    let unnamed = options(&[&layer("$ID/A", "true", "true"), &[("OriginalVisibility", "true"), ("CurrentVisibility", "false")]]);
    assert_eq!(unnamed.kept_layer_choice(), None);
    // Two layers of one name, one hidden and one shown, would both be hidden.
    let ambiguous = options(&[&layer("$ID/A", "true", "false"), &layer("$ID/A", "true", "true")]);
    assert_eq!(ambiguous.kept_layer_choice(), None);
    // Two layers of one name that agree are one choice.
    let agreeing = options(&[&layer("$ID/A", "true", "false"), &layer("A", "true", "false")]);
    assert_eq!(agreeing.kept_layer_choice(), Some((vec!["A".to_string()], vec!["A".to_string()])));
}
