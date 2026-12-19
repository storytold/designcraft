//! Table and cell style commands refuse junk params, and a refused command changes nothing.
use designcraft_engine::Session;
use serde_json::json;

#[test]
fn style_commands_refuse_junk_params() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Roomy", "fill": "[Black]", "insets": 4})).unwrap();
    let before = s.doc().unwrap().doc.styles.clone();
    // Each refused edit also asks to remove the fill, which must not happen either.
    for (cmd, p) in [
        ("style.cell.edit", json!({"name": "Roomy", "fill": null, "insets": {"top": null, "bogus": 1}})),
        ("style.cell.edit", json!({"name": "Roomy", "fill": null, "shortcut": 12})),
        ("style.sort", json!({"kind": 5})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        assert!(s.doc().unwrap().doc.styles == before, "{cmd} {p} changed the styles");
    }
}
