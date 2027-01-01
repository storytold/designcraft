//! Trap presets assigned to pages: assignments follow their pages through every page operation, a
//! sheet is cut among its pages without gaps, and a name the document lacks falls back to
//! `[Default]` until its preset arrives.
use std::sync::Arc;

use designcraft_engine::Session;
use designcraft_engine::cmd::{base64_encode, file_bytes};
use designcraft_engine::trapping::{self, DEFAULT, NO_TRAP};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn document(pages: usize, facing: bool, presets: &[&str]) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": pages, "facingPages": facing}));
    for name in presets {
        run(&mut s, "trap.presetSave", json!({"name": name}));
    }
    s
}

fn steps(s: &Session) -> usize {
    s.doc().unwrap().history.undo.len()
}

/// Each page's assigned preset.
fn assigned(s: &mut Session) -> Vec<Option<String>> {
    let rows = run(s, "trap.assignments", json!({}));
    rows.as_array().unwrap().iter().map(|r| r["preset"].as_str().map(str::to_owned)).collect()
}

/// A small generator: the same cases in every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    /// Range text over pages 1 to `n`, with the 0-based pages it names; `None` when it must be refused.
    fn range(&mut self, n: usize) -> (String, Option<Vec<bool>>) {
        let mut named = Some(vec![false; n]);
        let mut parts = Vec::new();
        for _ in 0..1 + self.below(3) {
            let (a, b) = (1 + self.below(n), 1 + self.below(n));
            // `first` and `last` as typed: some ranges run past the document or backwards.
            let (text, first, last) = match self.below(8) {
                0 | 1 => (format!("{a}"), a, a),
                2 | 3 => (format!("{} - {}", a.min(b), a.max(b)), a.min(b), a.max(b)),
                4 => (format!("{a}-"), a, n),
                5 => (format!("-{b}"), 1, b),
                6 if a != b => (format!("{}-{}", a.max(b), a.min(b)), a.max(b), a.min(b)),
                _ => (format!("{}", n + a), n + a, n + a),
            };
            parts.push(text);
            if first > last || last > n {
                named = None;
            } else if let Some(named) = &mut named {
                named[first - 1..last].fill(true);
            }
        }
        (parts.join([",", ", ", " , "][self.below(3)]), named)
    }
}

/// Random assignments, page operations, renames, deletions and undos, against a plain list with one
/// entry per page.
#[test]
fn assignments_follow_their_pages_through_random_edits() {
    for seed in 0..60 {
        let mut dice = Dice(seed);
        let facing = seed % 2 == 0;
        let mut s = document(1 + dice.below(7), facing, &["Coated", "Web"]);
        let mut presets = ["Coated".to_owned(), "Web".to_owned()];
        let mut pages: Vec<Option<String>> = vec![None; s.doc().unwrap().doc.page_count()];
        let mut history = Vec::new();
        for at in 0..25 {
            let (n, before, undo) = (pages.len(), (pages.clone(), presets.clone()), steps(&s));
            let mut stepped = true;
            match dice.below(9) {
                0..=2 => {
                    let preset = [presets[0].as_str(), &presets[1], DEFAULT, NO_TRAP][dice.below(4)].to_owned();
                    let (text, named) = dice.range(n);
                    let done = s.execute("trap.assign", &json!({"preset": preset.to_uppercase(), "pages": text}));
                    assert_eq!(done.is_ok(), named.is_some(), "seed {seed} step {at}: {text} of {n}: {done:?}");
                    for (page, _) in pages.iter_mut().zip(named.unwrap_or_default()).filter(|(_, named)| *named) {
                        *page = (preset != DEFAULT).then(|| preset.clone());
                    }
                    stepped = pages != before.0;
                }
                3 => {
                    let (after, count) = (dice.below(n), 1 + dice.below(3));
                    run(&mut s, "layout.pages.insert", json!({"after": after, "count": count}));
                    pages.splice(after + 1..after + 1, vec![None; count]);
                }
                4 if n > 1 => {
                    let gone = dice.below(n);
                    run(&mut s, "layout.pages.delete", json!({"pages": [gone]}));
                    pages.remove(gone);
                }
                5 if n > 1 => {
                    let from = dice.below(n);
                    let to = (from + 1 + dice.below(n - 1)) % n;
                    run(&mut s, "layout.pages.move", json!({"from": from, "to": to}));
                    let page = pages.remove(from);
                    pages.insert(to, page);
                }
                6 => {
                    // Facing pages: the first page stands alone, then pairs.
                    let page = dice.below(n);
                    let (spread, first) = if facing { (page.div_ceil(2), if page == 0 { 0 } else { (page - 1) / 2 * 2 + 1 }) } else { (page, page) };
                    let end = if facing && first > 0 { (first + 2).min(n) } else { first + 1 };
                    run(&mut s, "layout.pages.duplicateSpread", json!({"spread": spread}));
                    let copy = pages[first..end].to_vec();
                    pages.splice(end..end, copy);
                }
                7 => {
                    let which = dice.below(2);
                    let to = format!("Preset {seed}.{at}");
                    run(&mut s, "trap.presetSave", json!({"name": presets[which], "newName": to}));
                    for page in pages.iter_mut().filter(|p| p.as_ref() == Some(&presets[which])) {
                        *page = Some(to.clone());
                    }
                    presets[which] = to;
                }
                _ => {
                    stepped = false;
                    if let Some(last) = history.pop() {
                        run(&mut s, "edit.undo", json!({}));
                        (pages, presets) = last;
                        assert_eq!(assigned(&mut s), pages, "seed {seed} step {at}: undone");
                        continue;
                    }
                }
            }
            assert_eq!(assigned(&mut s), pages, "seed {seed} step {at}");
            assert_eq!(steps(&s) - undo, usize::from(stepped), "seed {seed} step {at}: undo steps");
            if stepped {
                history.push(before);
            }
        }
    }
}

/// The pages of a spread, wherever they stand (touching, apart, over each other, listed from the
/// right), get parts that cover the sheet from edge to edge, each once, and a page clear of the
/// others lies in its own part.
#[test]
fn a_sheet_is_cut_among_its_pages_without_gaps() {
    let mut dice = Dice(7);
    for case in 0..200 {
        let s = document(5, false, &[]);
        let bleed: [f64; 4] = std::array::from_fn(|_| dice.below(3) as f64 * 9.0);
        let slug: [f64; 4] = std::array::from_fn(|_| dice.below(3) as f64 * 20.0);
        let mut doc = (*s.doc().unwrap().doc).clone();
        (doc.settings.bleed, doc.settings.slug) = (bleed, slug);
        let mut pages: Vec<_> = doc.spreads.iter().take(1 + dice.below(4)).flat_map(|sp| sp.pages.clone()).collect();
        for page in &mut pages {
            page.width = 50.0 + dice.below(4) as f64 * 100.0;
            page.x = dice.below(12) as f64 * 75.0;
        }
        Arc::make_mut(&mut doc.spreads[0]).pages = pages.clone();
        let areas = trapping::sheet_areas(&doc, 0);
        let sheet = trapping::sheet_rect(&doc.settings, &doc.spreads[0]);
        let trim = doc.spreads[0].bounds();
        assert!(sheet.x0 <= trim.x0 && sheet.x1 >= trim.x1 && sheet.y0 <= trim.y0 && sheet.y1 >= trim.y1, "case {case}");
        assert_eq!((areas[0].rect.x0, areas[areas.len() - 1].rect.x1), (sheet.x0, sheet.x1), "case {case}");
        assert!(areas.windows(2).all(|w| w[0].rect.x1 == w[1].rect.x0), "case {case}: {areas:?}");
        assert!(areas.iter().all(|a| a.rect.width() >= 0.0 && (a.rect.y0, a.rect.y1) == (sheet.y0, sheet.y1)), "case {case}");
        let mut order: Vec<usize> = areas.iter().map(|a| a.page).collect();
        order.sort_unstable();
        assert_eq!(order, (1..=pages.len()).collect::<Vec<_>>(), "case {case}: each page has one part");
        for (i, page) in pages.iter().enumerate() {
            let b = page.bounds();
            let clear = pages.iter().enumerate().all(|(j, other)| i == j || other.x >= b.x1 || other.bounds().x1 <= b.x0);
            let area = areas.iter().find(|a| a.page == i + 1).unwrap().rect;
            assert!(!clear || (area.x0 <= b.x0 && area.x1 >= b.x1), "case {case}: page {} at {b:?} in {area:?}", i + 1);
        }
    }
}

/// Refused calls assign nothing and make no undo step.
#[test]
fn a_refused_assignment_changes_nothing() {
    let mut s = document(5, true, &["Coated"]);
    run(&mut s, "trap.assign", json!({"preset": "Coated", "pages": "1-2"}));
    let before = (assigned(&mut s), steps(&s));
    for params in [
        json!({"pages": "1"}),
        json!({"preset": "Nope"}),
        json!({"preset": "x".repeat(100_000)}),
        json!({"preset": "Coated", "pages": ""}),
        json!({"preset": "Coated", "pages": " , "}),
        json!({"preset": "Coated", "pages": "9"}),
        json!({"preset": "Coated", "pages": "4-2"}),
        json!({"preset": "Coated", "pages": "x"}),
        json!({"preset": "Coated", "pages": "3,".repeat(100_000)}),
        json!({"preset": "Coated", "pages": [3]}),
        json!({"preset": "Coated", "pages": "3", "pageNumbering": "roman"}),
    ] {
        assert!(s.execute("trap.assign", &params).is_err(), "{:.80}", params.to_string());
        assert_eq!((assigned(&mut s), steps(&s)), before);
    }
}

/// A page keeps the name of a preset its document lacks, or can't read, through a save, and uses
/// `[Default]` with a warning until the preset arrives. Only assigned pages store anything.
#[test]
fn a_missing_preset_falls_back_until_it_arrives() {
    let mut s = document(3, true, &["Gone", "Later"]);
    run(&mut s, "trap.assign", json!({"preset": "Gone", "pages": "2"}));
    run(&mut s, "trap.assign", json!({"preset": "Later", "pages": "3"}));
    let mut doc = (*s.doc().unwrap().doc).clone();
    let list = doc.presets.0.get_mut("trap").unwrap();
    list.retain(|e| e.name != "Gone");
    list[0].settings = json!({"joinStyle": "made up later"});
    let bytes = file_bytes(&doc).unwrap();

    let mut s = Session::new();
    run(&mut s, "file.openBytes", json!({"base64": base64_encode(&bytes), "name": "Gone.designcraft"}));
    let stored: Vec<bool> =
        s.doc().unwrap().doc.pages().map(|(_, _, page)| serde_json::to_value(page).unwrap().get("trapPreset").is_some()).collect();
    assert_eq!(stored, [false, true, true]);
    let rows = run(&mut s, "trap.assignments", json!({}));
    assert_eq!((&rows[1]["preset"], &rows[1]["effective"], &rows[1]["missing"]), (&json!("Gone"), &json!(DEFAULT), &json!(true)));
    assert_eq!((&rows[2]["effective"], &rows[2]["unreadable"]), (&json!(DEFAULT), &json!(true)));
    assert!(rows[1]["warning"].as_str().unwrap().contains("page 2") && rows[0].get("warning").is_none(), "{rows}");

    run(&mut s, "trap.presetSave", json!({"name": "gone"}));
    let rows = run(&mut s, "trap.assignments", json!({}));
    assert_eq!((&rows[1]["effective"], rows[1].get("warning")), (&json!("gone"), None), "{rows}");
}

/// The active document of `s`, opened anew with the trap presets `entries` added as a damaged or newer
/// file could hold them.
fn reopened(s: &Session, entries: &[(&str, Value)]) -> Session {
    let mut doc = (*s.doc().unwrap().doc).clone();
    for (name, settings) in entries {
        let entry = designcraft_doc::presets::PresetEntry { name: (*name).to_owned(), settings: settings.clone() };
        doc.presets.0.entry("trap".to_owned()).or_default().push(entry);
    }
    let mut s = Session::new();
    run(&mut s, "file.openBytes", json!({"base64": base64_encode(&file_bytes(&doc).unwrap()), "name": "Reopened.designcraft"}));
    s
}

/// Whatever a file stores under a built-in's name, the built-in can be assigned and can replace a
/// deleted preset. What reads the settings of an unreadable `[Default]` is refused, and the pages
/// that use it say so.
#[test]
fn an_unreadable_built_in_can_still_be_given_to_pages() {
    let newer = json!({"joinStyle": "made up later"});
    let mut s = document(3, false, &["Coated"]);
    run(&mut s, "trap.assign", json!({"preset": "Coated"}));
    let mut s = reopened(&s, &[(DEFAULT, newer.clone()), ("[no trap preset]", newer)]);
    run(&mut s, "trap.assign", json!({"preset": DEFAULT, "pages": "2"}));
    run(&mut s, "trap.assign", json!({"preset": NO_TRAP, "pages": "3"}));
    assert_eq!(assigned(&mut s), [Some("Coated".into()), None, Some(NO_TRAP.into())]);
    let rows = run(&mut s, "trap.assignments", json!({}));
    let told: Vec<bool> = rows.as_array().unwrap().iter().map(|r| r["defaultUnreadable"] == true && r["warning"].is_string()).collect();
    assert_eq!(told, [false, true, false], "{rows}");
    for (id, params) in [
        ("trap.presetSave", json!({"name": DEFAULT, "settings": {"step": 20}})),
        ("trap.presetDuplicate", json!({"name": DEFAULT})),
        ("trap.presetSave", json!({"name": "New", "basedOn": DEFAULT})),
    ] {
        assert!(s.execute(id, &params).is_err(), "{id} {params}");
    }
    run(&mut s, "trap.presetDelete", json!({"names": ["Coated"], "replacement": DEFAULT}));
    assert_eq!(assigned(&mut s), [None, None, Some(NO_TRAP.into())]);
}

/// A preset stored with spaces around its name is the one of that name: it is assigned, counted,
/// renamed with its pages and found by a save, which adds no second one.
#[test]
fn a_stored_name_with_spaces_is_the_same_preset() {
    let s = document(2, false, &[]);
    let mut s = reopened(&s, &[("Coated ", json!({"widthDefault": 1.0}))]);
    run(&mut s, "trap.assign", json!({"preset": "coated", "pages": "1"}));
    run(&mut s, "trap.presetSave", json!({"name": "Coated", "settings": {"step": 20}}));
    let rows = run(&mut s, "trap.presets", json!({}));
    let own: Vec<_> = rows.as_array().unwrap().iter().filter(|r| r["source"] == "document").collect();
    assert_eq!((own.len(), &own[0]["used"], &own[0]["settings"]["widthDefault"]), (1, &json!(1), &json!(1.0)), "{rows}");
    run(&mut s, "trap.presetSave", json!({"name": "Coated", "newName": "Offset"}));
    let rows = run(&mut s, "trap.assignments", json!({}));
    assert_eq!((&rows[0]["effective"], rows[0].get("missing")), (&json!("Offset"), None), "{rows}");
}

/// Pages copied from another document bring the presets they name, except where this document has
/// one of the name.
#[test]
fn pages_from_another_document_bring_their_presets() {
    let mut s = document(2, false, &[]);
    run(&mut s, "trap.presetSave", json!({"name": "Coated", "settings": {"widthDefault": 1}}));
    run(&mut s, "trap.presetSave", json!({"name": "Web", "settings": {"widthDefault": 2}}));
    run(&mut s, "trap.assign", json!({"preset": "Coated", "pages": "1"}));
    run(&mut s, "trap.assign", json!({"preset": "Web", "pages": "2"}));
    run(&mut s, "file.new", json!({"pages": 1}));
    run(&mut s, "trap.presetSave", json!({"name": "Coated", "settings": {"widthDefault": 3}}));
    run(&mut s, "layout.pages.copyFromDocument", json!({"document": 0, "pages": [0, 1]}));
    assert_eq!(assigned(&mut s), [None, Some("Coated".into()), Some("Web".into())]);
    let doc = &s.doc().unwrap().doc;
    let width = |name: &str| trapping::settings(doc, name).unwrap().width_default;
    assert_eq!((width("Coated"), width("Web")), (3.0, 2.0));
}

/// An assignment the pages have already, and a profile the document holds already, change nothing: text that
/// waits for Smart Text Reflow stays as it is, and there is no undo step.
#[test]
fn a_command_that_changes_nothing_adds_no_pages() {
    let mut s = Session::new();
    run(&mut s, "preset.save", json!({"kind": "preflight", "name": "Proof", "settings": {}}));
    run(&mut s, "file.new", json!({"pages": 1, "primaryTextFrame": true}));
    run(&mut s, "preflight.embed", json!({"name": "Proof"}));
    let story = s.doc().unwrap().doc.settings.primary_story.expect("primary story").0;
    run(&mut s, "prefs.set", json!({"smartTextReflow": false}));
    run(&mut s, "text.select", json!({"story": story, "anchor": 0, "focus": 0}));
    run(&mut s, "text.insert", json!({"text": "Words keep coming and the page fills up quickly with them. ".repeat(250)}));
    run(&mut s, "prefs.set", json!({"smartTextReflow": true}));
    let (doc, before) = (s.doc().unwrap().doc.clone(), steps(&s));
    for (id, params) in [("trap.assign", json!({"preset": DEFAULT, "pages": "all"})), ("preflight.embed", json!({"name": "Proof"}))] {
        run(&mut s, id, params);
        assert!(Arc::ptr_eq(&doc, &s.doc().unwrap().doc), "{id}");
        assert_eq!(steps(&s), before, "{id}");
    }
}
