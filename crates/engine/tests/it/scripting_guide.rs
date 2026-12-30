//! The scripts in the user guide `docs/user/guides/scripting.md` run as written, so a renamed
//! command or parameter breaks this test instead of a reader's script.

use designcraft_engine::{Session, check_params, script};

const GUIDE: &str = include_str!("../../../../docs/user/guides/scripting.md");

/// A 2 × 3 px PNG: taller than wide, so a placed copy's height follows from its width.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 3, 8, 2, 0, 0, 0, 54, 136, 73, 214, 0, 0, 0, 16, 73, 68, 65,
    84, 120, 156, 99, 248, 207, 192, 0, 68, 12, 40, 20, 0, 68, 208, 5, 251, 164, 207, 222, 128, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

/// The guide's ```text blocks, in order: each one is a script.
fn scripts(md: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<String> = None;
    for line in md.lines() {
        match (&mut open, line.trim()) {
            (None, "```text") => open = Some(String::new()),
            (Some(_), "```") => out.extend(open.take()),
            (Some(body), _) => {
                body.push_str(line);
                body.push('\n');
            }
            (None, _) => {}
        }
    }
    out
}

#[test]
fn the_scripts_in_the_scripting_guide_run() {
    let dir = std::env::temp_dir().join(format!("designcraft-scripting-guide-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("art")).unwrap();
    for n in 1..=3 {
        std::fs::write(dir.join(format!("art/page-00{n}.png")), PNG).unwrap();
    }
    let art = format!("{}/art/", dir.display().to_string().replace('\\', "/"));
    let blocks = scripts(GUIDE);
    assert!(blocks.len() >= 3, "the guide's examples are ```text blocks");

    // As the guide runs them: each script on the document the one before it left open.
    let mut s = Session::new();
    for text in &blocks {
        let steps = script::parse(&text.replace("art/", &art)).unwrap();
        for step in &steps {
            check_params(&step.command, &step.params).unwrap_or_else(|e| panic!("{}: {e}", step.command));
        }
        let report = s.run_script(&steps);
        assert!(report.failed.is_none(), "{:?}\nin:\n{text}", report.failed);
    }

    // The last example puts one image on each of the first pages, as wide as its page.
    let doc = &s.doc().unwrap().doc;
    for spread in &doc.spreads[..3] {
        let page = spread.pages[0].bounds();
        let images: Vec<_> = spread.items.iter().filter(|i| i.graphic().is_some()).collect();
        assert_eq!(images.len(), 1, "one image on each page");
        let b = images[0].bounds();
        assert!((b.x0 - page.x0).abs() < 1e-6 && (b.width() - page.width()).abs() < 1e-6, "{b:?} spans {page:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
