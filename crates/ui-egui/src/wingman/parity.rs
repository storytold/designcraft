use super::*;
use std::collections::BTreeSet;

#[test]
fn command_index_matches_the_advertised_host_contract() {
    let mut host = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(host.tools().iter().all(|tool| !tool.writes()), "Home has no edit target");
    host.run("file.new", json!({})).unwrap();
    let tools = host.tools();
    let names: BTreeSet<_> = tools.iter().map(Tool::name).collect();
    assert_eq!(tools.len(), names.len(), "duplicate Wingman tool");
    let index = include_str!("../../../../docs/wingman-commands.md");
    let documented: BTreeSet<_> = index.lines().filter_map(|line| line.strip_prefix("| `")?.split_once("` |").map(|(name, _)| name)).collect();
    assert_eq!(names, documented, "update the command index with the editor contract");
    for tool in &tools {
        let access = if tool.writes() { "Edit" } else { "Read" };
        let entry = format!("| `{}` | {access}", tool.name());
        assert!(
            index.lines().any(|line| line.strip_prefix(&entry).is_some_and(|tail| tail.starts_with(" |") || tail.starts_with(" · "))),
            "wrong access for {}",
            tool.name()
        );
    }
    for (name, writes) in [("read_design_command", false), ("edit_design_command", true)] {
        assert_eq!(tools.iter().find(|tool| tool.name() == name).map(Tool::writes), Some(writes), "{name} access");
    }
}
