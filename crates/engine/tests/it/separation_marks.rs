//! What `ink.separations` marks for swatches entered at, just under and just over a threshold, read
//! from the plates the print PDF makes of them.
use designcraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A square per color, side by side, each filled with a swatch of that CMYK.
fn squares(colors: &[[u32; 4]]) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    for (i, [c, m, y, k]) in colors.iter().enumerate() {
        let name = format!("Ink {i}");
        run(&mut s, "swatch.create", json!({"name": name, "color": {"c": c, "m": m, "y": y, "k": k}}));
        let x = 72 + 100 * i;
        let id = run(&mut s, "frame.create", json!({"rect": [x, 72, x + 60, 132]}))["id"].clone();
        run(&mut s, "object.fill", json!({"swatch": name, "ids": [id]}));
    }
    s
}

/// Which squares `key` (`inkLimit` or `richBlack`) marks at `percent`.
fn marked(s: &mut Session, key: &str, percent: f64) -> Vec<usize> {
    let r = run(s, "ink.separations", json!({"dpi": 72, (key): percent}));
    let mark = if key == "inkLimit" { "overLimit" } else { "richBlack" };
    let regions = r[mark]["regions"].as_array().unwrap_or_else(|| panic!("{r}"));
    let mut found: Vec<usize> = regions.iter().map(|r| ((r["x"].as_f64().unwrap() - 72.0) / 100.0).round() as usize).collect();
    found.sort_unstable();
    found
}

/// 95% and 75% are held as 94.9% and 74.9%, and 50% as 50.2%.
#[test]
fn a_swatch_at_a_threshold_counts_as_it_was_entered() {
    let mut s = squares(&[[60, 40, 40, 95], [60, 40, 40, 93], [60, 40, 40, 75], [0, 0, 0, 100]]);
    assert_eq!(marked(&mut s, "richBlack", 95.0), [0], "from 95%");
    assert_eq!(marked(&mut s, "richBlack", 75.0), [0, 1, 2], "from 75%");
    let mut s = squares(&[[100, 100, 50, 50], [100, 100, 51, 51], [75, 75, 75, 76], [75, 75, 75, 75]]);
    assert_eq!(marked(&mut s, "inkLimit", 300.0), [1, 2]);
}

#[test]
fn the_ends_of_the_ranges_are_taken_and_past_them_refused() {
    let mut s = squares(&[[100, 100, 100, 100], [10, 0, 0, 0]]);
    assert_eq!([0.0, 400.0, 1e9, 1e300].map(|limit| marked(&mut s, "inkLimit", limit).len()), [2, 0, 0, 0]);
    assert_eq!([50.0, 100.0].map(|start| marked(&mut s, "richBlack", start).len()), [1, 1]);
    for bad in [json!({"inkLimit": -0.5}), json!({"richBlack": 49.9}), json!({"richBlack": 100.1}), json!({"richBlack": true})] {
        assert!(s.execute("ink.separations", &bad).is_err(), "{bad}");
    }
}

/// Black overprinting a spot, with no Cyan, Magenta or Yellow under it, is no rich black; its total counts both inks.
#[test]
fn black_over_a_spot_alone_is_not_rich() {
    let mut s = squares(&[]);
    run(&mut s, "swatch.create", json!({"name": "Gold", "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 10}}));
    for swatch in ["Gold", "[Black]"] {
        let id = run(&mut s, "frame.create", json!({"rect": [72, 72, 132, 132]}))["id"].clone();
        run(&mut s, "object.fill", json!({"swatch": swatch, "ids": [id]}));
        run(&mut s, "object.attributes", json!({"overprintFill": true, "ids": [id]}));
    }
    assert!(marked(&mut s, "richBlack", 50.0).is_empty());
    assert_eq!(marked(&mut s, "inkLimit", 150.0), [0], "both inks lie there");
}
