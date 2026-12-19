use designcraft_engine::Session;
use serde_json::json;

#[test]
fn sort_keeps_built_ins_first_and_orders_the_rest_by_name() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for name in ["beta", "Alpha", "gamma", "zed", "ace"] {
        s.execute("style.cell.create", &json!({"name": name})).unwrap();
    }
    s.execute("style.group", &json!({"kind": "cell", "names": ["zed", "ace"], "group": "Heads"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Delta"})).unwrap();

    let sorted = s.execute("style.sort", &json!({"kind": "cell"})).unwrap();

    let listed = s.execute("style.list", &json!({})).unwrap();
    assert_eq!(sorted["order"], listed["cell"]);
    assert_eq!(listed["cell"], json!(["[None]", "Alpha", "beta", "Delta", "gamma", "Heads/ace", "Heads/zed"]));
}
