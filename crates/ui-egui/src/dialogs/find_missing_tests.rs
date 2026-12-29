use std::path::Path;

use serde_json::json;

use super::*;

/// A PNG of noise, too large to be auto-embedded, so placing it from disk links it.
fn noisy_png(seed: u32) -> Vec<u8> {
    let mut x = seed;
    let pixels = (0..200 * 150)
        .flat_map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [_, r, g, b] = x.to_le_bytes();
            [r, g, b, 255]
        })
        .collect();
    designcraft_render::Rendered { width: 200, height: 150, pixels }.to_png()
}

fn row_keys(app: &DesignApp) -> Vec<u64> {
    let mut keys: Vec<u64> = app.find_missing.as_ref().map(|host| host.dialog.rows().iter().map(|row| row.link.key).collect()).unwrap_or_default();
    keys.sort_unstable();
    keys
}

/// A Link request relinks that graphic and removes its row; the graphic still missing keeps its row.
#[test]
fn a_link_request_relinks_that_graphic_and_removes_its_row() {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("dc-find-missing-{}-{nonce}", std::process::id()));
    let moved = dir.join("moved");
    std::fs::create_dir_all(&moved).unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "Moved links"})).unwrap();
    for (i, name) in ["a.png", "b.png"].into_iter().enumerate() {
        let path = dir.join(name);
        std::fs::write(&path, noisy_png(i as u32 + 1)).unwrap();
        app.run("file.place", json!({"path": path.to_string_lossy(), "x": 40, "y": 40 + 220 * i, "width": 100})).unwrap();
    }
    let link_of = |app: &DesignApp, asset: u64| {
        app.session.active().unwrap().doc.assets.get(&designcraft_doc::AssetId(asset)).and_then(|a| a.link.clone()).unwrap_or_default()
    };
    let asset_of = |app: &DesignApp, name: &str| {
        app.session.active().unwrap().doc.assets.values().find(|a| a.link.as_deref().is_some_and(|l| l.ends_with(name))).map(|a| a.id.0).unwrap()
    };
    let (a, b) = (asset_of(&app, "a.png"), asset_of(&app, "b.png"));
    std::fs::rename(dir.join("a.png"), moved.join("a.png")).unwrap();
    std::fs::remove_file(dir.join("b.png")).unwrap();
    // Only the chosen graphic relinks.
    app.ui.relink_search_folder = false;

    open(&mut app).unwrap();
    let mut both = vec![a, b];
    both.sort_unstable();
    assert_eq!(row_keys(&app), both, "a row per missing graphic");

    act(&mut app, Action::Link { asset: a, path: moved.join("a.png") }, None);
    assert_eq!(row_keys(&app), vec![b], "the relinked graphic's row is gone, the missing one's stays");
    assert!(Path::new(&link_of(&app, a)).ends_with("moved/a.png"), "the graphic links to the chosen file");
    assert!(Path::new(&link_of(&app, b)).ends_with("b.png"), "the other graphic is unchanged");
    std::fs::remove_dir_all(dir).ok();
}
