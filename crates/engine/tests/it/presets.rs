//! The preset store: presets older builds kept in the preferences, the names user presets may
//! take, preset files, import conflicts, and presets kept in documents.
use std::sync::Arc;

use craft_host::{MemorySections, SectionStore};
use craft_settings::presets::PRESETS_SECTION;
use designcraft_doc::build::NewDocument;
use designcraft_engine::cmd::export_batch::ExportJob;
use designcraft_engine::presets::testing::Travelling;
use designcraft_engine::presets::{self, Place, PresetKind, Source};
use designcraft_engine::{Prefs, Session};
use serde_json::{Value, json};

/// A session on `store` with the preferences `prefs`, migrated as the shells start one.
fn start(store: &Arc<MemorySections>, prefs: &Value) -> Session {
    let mut s = Session::new();
    s.set_preset_place(Place::Sections(store.clone()));
    s.prefs = serde_json::from_value(prefs.clone()).unwrap();
    presets::migrate_legacy(&mut s);
    s
}

fn user_presets(s: &Session) -> usize {
    presets::saved::<NewDocument>(s).len() + presets::saved::<ExportJob>(s).len()
}

/// Presets an older build kept in prefs.json move into the store and work by name, a name the
/// store refuses under a name it allows that the old commands still find by the old name; the old
/// lists are written back as they were, so the older build still has its presets. Moving them
/// happens once: a later start brings back no preset deleted since and replaces no preset edited
/// since, also when an older build rewrote prefs.json without the keys it doesn't know. The default
/// document preset makes `file.new`'s documents and is kept with the presets.
#[test]
fn legacy_presets_move_into_the_store_once_and_stay_for_older_builds() {
    let legacy = json!({
        "documentPresets": [
            {"title": "Flyer", "width": 400, "height": 600, "pages": 3, "facingPages": false},
            {"title": "[Poster]", "width": 400, "height": 600, "pages": 1, "facingPages": false},
            {"title": "NUL.old", "width": 500, "height": 300, "pages": 1, "facingPages": false},
            {"title": "Q1/Q2", "width": 310, "height": 410, "pages": 1, "facingPages": false},
            {"title": "Q1:Q2", "width": 320, "height": 420, "pages": 1, "facingPages": false},
        ],
        "exportPresets": [{"name": "Client", "job": {"versions": [{"name": "Web", "format": "png"}]}}],
    });
    let store = Arc::new(MemorySections::default());
    let mut s = start(&store, &legacy);
    let entries = |key: &str| legacy[key].as_array().map_or(0, Vec::len);
    assert_eq!(user_presets(&s), entries("documentPresets") + entries("exportPresets"), "every legacy preset moves");

    s.execute("file.new", &json!({"preset": "flyer"})).unwrap();
    let flyer = s.prefs.document_presets[0].clone();
    let d = &s.doc().unwrap().doc;
    assert_eq!((d.settings.page_width, d.settings.page_height, d.page_count()), (flyer.width, flyer.height, flyer.pages));
    let files = s.execute("file.exportBatch", &json!({"preset": "CLIENT", "dryRun": true})).unwrap();
    let paths: Vec<&str> = files["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(!paths.is_empty() && paths.iter().all(|p| p.ends_with(".png")), "{paths:?}");

    // The old commands still take the names they took, also ones the store spells another way.
    let page = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        (d.settings.page_width, d.settings.page_height)
    };
    for (i, old) in ["[Poster]", "NUL.old"].into_iter().enumerate() {
        s.execute("file.new", &json!({"preset": old})).unwrap_or_else(|e| panic!("{old}: {e}"));
        let p = &s.prefs.document_presets[i + 1];
        assert_eq!(page(&s), (p.width, p.height), "{old}");
    }
    let report = json!({"name": "Q4: Report", "width": 300, "height": 500});
    run(&mut s, "file.savePreset", report.clone());
    run(&mut s, "file.new", json!({"preset": "Q4: Report"}));
    assert_eq!(page(&s), (report["width"].as_f64().unwrap(), report["height"].as_f64().unwrap()));

    // Old names that differ only in characters a file name can't hold each find and delete their own preset, and an
    // old name never replaces a preset saved under the spelling the store would give it.
    let sizes: Vec<(f64, f64)> = s.prefs.document_presets[3..5].iter().map(|p| (p.width, p.height)).collect();
    for (old, size) in ["Q1/Q2", "Q1:Q2"].into_iter().zip(&sizes) {
        run(&mut s, "file.new", json!({"preset": old}));
        assert_eq!(page(&s), *size, "{old}");
    }
    let mine = json!({"name": "Q3-Q4", "width": 200, "height": 210});
    run(&mut s, "file.savePreset", mine.clone());
    let before = user_presets(&s);
    for _ in 0..2 {
        run(&mut s, "file.savePreset", json!({"name": "Q3:Q4", "width": 250, "height": 260}));
    }
    assert_eq!(user_presets(&s), before + 1, "saving under the old name again replaces its own preset");
    run(&mut s, "file.new", json!({"preset": "Q3-Q4"}));
    assert_eq!(page(&s), (mine["width"].as_f64().unwrap(), mine["height"].as_f64().unwrap()), "kept");
    run(&mut s, "file.new", json!({"preset": "Q3:Q4"}));
    assert_eq!(page(&s), (250.0, 260.0));
    let left = user_presets(&s) - 1;
    run(&mut s, "file.deletePreset", json!({"name": "Q1:Q2"}));
    assert_eq!(user_presets(&s), left, "one preset deleted");
    assert!(s.execute("file.new", &json!({"preset": "Q1:Q2"})).is_err());
    run(&mut s, "file.new", json!({"preset": "Q1/Q2"}));
    assert_eq!(page(&s), sizes[0], "the other old name's preset stays");

    // `file.new` without a preset makes the default preset's document; a later start still has it.
    let factory = NewDocument::default();
    run(&mut s, "file.new", json!({}));
    assert_eq!(page(&s), (factory.width, factory.height));
    run(&mut s, "preset.setDefault", json!({"kind": "document", "name": "flyer"}));
    run(&mut s, "file.new", json!({}));
    assert_ne!(page(&s), (factory.width, factory.height), "the default preset's page size");
    assert_eq!(page(&s), (flyer.width, flyer.height));
    let again = start(&store, &serde_json::to_value(&s.prefs).unwrap());
    assert_eq!(presets::default::<NewDocument>(&again).map(|(name, _)| name), Some("Flyer".to_owned()));

    let read = serde_json::to_value(serde_json::from_value::<Prefs>(legacy.clone()).unwrap()).unwrap();
    let written = serde_json::to_value(&s.prefs).unwrap();
    for key in ["documentPresets", "exportPresets"] {
        assert_eq!(written[key], read[key], "{key} is kept for older builds");
    }

    // Edit one migrated preset and delete the other, then start again from what was written.
    s.execute("file.saveExportPreset", &json!({"name": "Client", "job": {"versions": [{"name": "Print", "format": "jpeg"}]}})).unwrap();
    s.execute("file.deletePreset", &json!({"name": "Flyer"})).unwrap();
    let after = user_presets(&s);
    let edited = presets::get::<ExportJob>(&s, "Client").unwrap();
    let written = serde_json::to_value(&s.prefs).unwrap();

    let s = start(&store, &written);
    assert_eq!(user_presets(&s), after, "a second start adds nothing");
    assert!(presets::get::<NewDocument>(&s, "Flyer").is_none(), "a deleted preset stays deleted");

    let s = start(&store, &legacy);
    assert_eq!(presets::get::<ExportJob>(&s, "Client"), Some(edited), "an edited preset is not replaced by its legacy copy");
    assert!(presets::get::<NewDocument>(&s, "Flyer").is_none(), "a deleted preset stays deleted without the new keys");
}

/// A start that moves only some legacy presets leaves the rest to the next start, which moves only those: a preset
/// moved and deleted in between stays deleted, also when the legacy list holds its name twice.
#[test]
fn a_retried_migration_brings_back_no_deleted_preset() {
    let legacy = json!({"documentPresets": [
        {"title": "Flyer", "width": 400, "height": 600, "pages": 3, "facingPages": false},
        {"title": "Flyer", "width": 410, "height": 610, "pages": 1, "facingPages": false},
        {"title": "Poster", "width": 500, "height": 700, "pages": 1, "facingPages": false},
    ]});
    let dir = tempfile::tempdir().unwrap();
    let start_in = |dir: &std::path::Path| {
        let mut s = Session::new();
        s.set_preset_place(Place::Folder(Some(dir.to_owned())));
        s.prefs = serde_json::from_value(legacy.clone()).unwrap();
        presets::migrate_legacy(&mut s);
        s
    };
    // A folder where Poster's file goes: its write fails.
    let blocked = dir.path().join("presets").join(NewDocument::ID).join("Poster.json");
    std::fs::create_dir_all(&blocked).unwrap();
    let mut s = start_in(dir.path());
    assert!(presets::get::<NewDocument>(&s, "Flyer").is_some() && presets::get::<NewDocument>(&s, "Poster").is_none());
    run(&mut s, "preset.delete", json!({"kind": "document", "names": ["Flyer"]}));
    let kept = presets::get::<NewDocument>(&s, "Flyer 2");
    assert!(kept.is_some(), "the second `Flyer` moves under another name");

    std::fs::remove_dir(&blocked).unwrap();
    let s = start_in(dir.path());
    assert!(presets::get::<NewDocument>(&s, "Poster").is_some(), "the preset that failed moves on the next start");
    assert!(presets::get::<NewDocument>(&s, "Flyer").is_none(), "a deleted preset stays deleted");
    assert_eq!(presets::get::<NewDocument>(&s, "Flyer 2"), kept);
}

/// A start that can't record which legacy presets it moved leaves none it could bring back: whatever it leaves and
/// the user deletes stays deleted after the next start, which moves the rest. Unix only: permissions are how the test
/// makes the record unwritable, and root writes through them, so under root the test returns.
#[cfg(unix)]
#[test]
fn a_migration_that_cannot_record_its_moves_brings_back_no_deleted_preset() {
    use std::os::unix::fs::PermissionsExt;
    let legacy = json!({"documentPresets": [
        {"title": "Flyer", "width": 400, "height": 600, "pages": 3, "facingPages": false},
        {"title": "Poster", "width": 500, "height": 700, "pages": 1, "facingPages": false},
    ]});
    let dir = tempfile::tempdir().unwrap();
    let start_in = |dir: &std::path::Path| {
        let mut s = Session::new();
        s.set_preset_place(Place::Folder(Some(dir.to_owned())));
        s.prefs = serde_json::from_value(legacy.clone()).unwrap();
        presets::migrate_legacy(&mut s);
        s
    };
    // The preset files can be written, the files beside them (the record among them) can't.
    let presets_dir = dir.path().join("presets");
    std::fs::create_dir_all(presets_dir.join(NewDocument::ID)).unwrap();
    let set_mode = |mode| std::fs::set_permissions(&presets_dir, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o555);
    if std::fs::write(presets_dir.join("probe"), "").is_ok() {
        eprintln!("running as root: read-only folders are writable, nothing to test");
        set_mode(0o755);
        return;
    }
    let mut s = start_in(dir.path());
    set_mode(0o755);
    let left: Vec<String> = presets::saved::<NewDocument>(&s).into_iter().map(|(name, _)| name).collect();
    if !left.is_empty() {
        run(&mut s, "preset.delete", json!({"kind": "document", "names": left}));
    }

    let s = start_in(dir.path());
    for name in ["Flyer", "Poster"] {
        let deleted = left.iter().any(|l| l == name);
        assert_eq!(presets::get::<NewDocument>(&s, name).is_some(), !deleted, "`{name}`, deleted after the first start: {deleted}");
    }
}

/// An old name finds only a preset made from it: not a user preset that already had the spelling the store would
/// give it, which a save under the old name leaves alone, and never a user preset when it is a built-in's name. A
/// rename takes the old name along.
#[test]
fn an_old_name_never_reaches_a_preset_it_did_not_make() {
    let store = Arc::new(MemorySections::default());
    let mut s = Session::new();
    s.set_preset_place(Place::Sections(store.clone()));
    let mine = json!({"name": "Q5-Q6", "width": 200, "height": 210});
    run(&mut s, "file.savePreset", mine.clone());
    let legacy = json!({"documentPresets": [
        {"title": "Q5:Q6", "width": 500, "height": 600, "pages": 1, "facingPages": false},
        {"title": "Q7:Q8", "width": 510, "height": 610, "pages": 1, "facingPages": false},
        {"title": "Letter", "width": 520, "height": 620, "pages": 1, "facingPages": false},
    ]});
    let mut s = start(&store, &legacy);
    assert!(s.execute("file.new", &json!({"preset": "Q5:Q6"})).is_err(), "the old name doesn't find the user's preset");
    run(&mut s, "file.savePreset", json!({"name": "Q5:Q6", "width": 250, "height": 260}));
    let page = |s: &mut Session, preset: &str| {
        run(s, "file.new", json!({"preset": preset}));
        let d = &s.doc().unwrap().doc;
        (d.settings.page_width, d.settings.page_height)
    };
    assert_eq!(page(&mut s, "Q5-Q6"), (mine["width"].as_f64().unwrap(), mine["height"].as_f64().unwrap()));

    for (from, to) in [("Q7-Q8", "q7-q8"), ("q7-q8", "Other")] {
        run(&mut s, "preset.rename", json!({"kind": "document", "name": from, "newName": to}));
        assert_eq!(page(&mut s, "Q7:Q8"), (510.0, 610.0), "after a rename to {to}");
    }

    let presets_before = user_presets(&s);
    let builtin = page(&mut s, "Letter");
    assert_ne!(builtin, (520.0, 620.0), "a built-in's name finds the built-in");
    assert!(s.execute("file.savePreset", &json!({"name": "Letter", "width": 530, "height": 630})).is_err());
    assert!(s.execute("file.deletePreset", &json!({"name": "Letter"})).is_err());
    assert_eq!(user_presets(&s), presets_before, "the migrated copy of `Letter` stays");
}

/// Default presets are kept per kind for every window on the same presets: a window changes a default from what the
/// others wrote, so it never erases or replaces a default it didn't know about, and never writes over a defaults file
/// it can't read. When the default can't be kept, a rename or delete of the default preset still happens and says
/// that the default didn't follow.
#[test]
fn defaults_follow_what_other_windows_wrote() {
    let store = Arc::new(MemorySections::default());
    let prefs = serde_json::to_value(Prefs::default()).unwrap();
    let mut a = start(&store, &prefs);
    for name in ["One", "Two"] {
        run(&mut a, "file.savePreset", json!({"name": name, "width": 300, "height": 400}));
    }
    run(&mut a, "preset.setDefault", json!({"kind": "document", "name": "One"}));
    let mut b = start(&store, &prefs);
    run(&mut a, "preset.setDefault", json!({"kind": "document", "name": "Two"}));
    run(&mut b, "preset.delete", json!({"kind": "document", "names": ["One"]}));
    let (job, _) = first_builtin(&mut b, "exportJob");
    run(&mut b, "preset.setDefault", json!({"kind": "exportJob", "name": job}));
    let c = start(&store, &prefs);
    assert_eq!(presets::default::<NewDocument>(&c).map(|(name, _)| name), Some("Two".to_owned()));
    assert_eq!(presets::default::<ExportJob>(&c).map(|(name, _)| name), Some(job));

    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.set_preset_place(Place::Folder(Some(dir.path().to_owned())));
    run(&mut s, "file.savePreset", json!({"name": "One", "width": 300, "height": 400}));
    run(&mut s, "file.saveExportPreset", json!({"name": "Client", "job": {"versions": [{"name": "Web", "format": "png"}]}}));
    let defaults = dir.path().join("presets").join("defaults.json");
    // A defaults file that doesn't read is never written over.
    std::fs::write(&defaults, "{bad").unwrap();
    assert!(s.execute("preset.setDefault", &json!({"kind": "document", "name": "One"})).is_err());
    assert_eq!(std::fs::read_to_string(&defaults).unwrap(), "{bad");
    std::fs::remove_file(&defaults).unwrap();
    run(&mut s, "preset.setDefault", json!({"kind": "document", "name": "One"}));
    run(&mut s, "preset.setDefault", json!({"kind": "exportJob", "name": "Client"}));
    // The defaults file can't be read or replaced.
    std::fs::remove_file(&defaults).unwrap();
    std::fs::create_dir(&defaults).unwrap();
    // The change is made, so it is reported as done, with what failed after it.
    let renamed = s.execute("preset.rename", &json!({"kind": "document", "name": "One", "newName": "Uno"})).expect("renamed");
    assert_eq!(renamed["name"], "Uno");
    assert!(renamed["warning"].as_str().is_some_and(|w| w.contains("default")), "{renamed}");
    assert!(presets::get::<NewDocument>(&s, "Uno").is_some() && presets::get::<NewDocument>(&s, "One").is_none(), "renamed");
    let deleted = s.execute("file.deleteExportPreset", &json!({"name": "Client"})).expect("deleted");
    assert!(deleted["warning"].as_str().is_some_and(|w| w.contains("default")), "{deleted}");
    assert!(presets::get::<ExportJob>(&s, "Client").is_none(), "deleted");
}

/// A user preset can't take a built-in's name in any case or a name in square brackets; a delete
/// that names a built-in deletes nothing; copies of a name at the length limit stay within it.
#[test]
fn user_presets_keep_clear_of_built_in_names_and_the_name_limit() {
    let mut s = Session::new();
    for kind in presets::kinds() {
        let builtins: Vec<_> = kind.list(&s, true).into_iter().filter(|l| l.source == Source::BuiltIn).collect();
        let builtin = &builtins[0];
        let settings = builtin.settings.clone().unwrap();
        let count = |s: &Session| kind.list(s, false).len();
        let before = count(&s);

        for name in [builtin.name.to_uppercase(), builtin.name.to_lowercase(), "[Mine]".to_owned()] {
            assert!(kind.save(&mut s, "test", &name, &settings, true).is_err(), "{}: `{name}`", kind.id());
        }
        assert_eq!(count(&s), before, "{}", kind.id());

        kind.save(&mut s, "test", "Mine A", &settings, true).unwrap();
        kind.save(&mut s, "test", "Mine B", &settings, true).unwrap();
        let names = ["Mine A".to_owned(), builtin.name.clone(), "Mine B".to_owned()];
        assert!(kind.delete(&mut s, "test", &names, Source::User).is_err(), "{}", kind.id());
        assert_eq!(count(&s), before + 2, "{}: nothing deleted", kind.id());

        let long = "é".repeat(100);
        kind.save(&mut s, "test", &long, &settings, true).unwrap();
        let first = kind.duplicate(&mut s, "test", &long, None, None).unwrap();
        let second = kind.duplicate(&mut s, "test", &long, None, None).unwrap();
        assert_ne!(first, second, "{}", kind.id());
        for copy in [&first, &second] {
            assert!(copy.chars().count() <= long.chars().count(), "{}: `{copy}`", kind.id());
            assert!(kind.get(&s, "test", copy, Some(Source::User)).is_ok(), "{}: `{copy}`", kind.id());
        }
        assert_eq!(count(&s), before + 5, "{}", kind.id());
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Every list of every kind, with settings: what a refused import must leave as it was.
fn every_preset(s: &mut Session) -> Vec<Value> {
    presets::kinds().iter().map(|k| run(s, "preset.list", json!({"kind": k.id(), "settings": true}))).collect()
}

fn first_builtin(s: &mut Session, kind: &str) -> (String, Value) {
    let list = run(s, "preset.list", json!({"kind": kind, "settings": true}));
    let b = list.as_array().unwrap().iter().find(|l| l["source"] == "builtIn").unwrap().clone();
    (b["name"].as_str().unwrap().to_owned(), b["settings"].clone())
}

fn user_settings(s: &mut Session, kind: &str, name: &str) -> Value {
    run(s, "preset.get", json!({"kind": kind, "name": name, "source": "user"}))["settings"].clone()
}

fn count(s: &mut Session, kind: &str) -> usize {
    run(s, "preset.list", json!({"kind": kind})).as_array().unwrap().len()
}

/// A saved preset of every kind comes back from its exported file with the same settings, the
/// file naming its kind; `file.new` and `file.exportBatch` use the imported presets by name.
#[test]
fn every_kind_comes_back_from_its_preset_file() {
    let mut s = Session::new();
    for kind in presets::kinds() {
        let id = kind.id();
        let (_, settings) = first_builtin(&mut s, id);
        run(&mut s, "preset.save", json!({"kind": id, "name": "Round Trip", "settings": settings}));
        let saved = user_settings(&mut s, id, "Round Trip");
        let file = run(&mut s, "preset.export", json!({"kind": id, "name": "round trip"}));
        run(&mut s, "preset.delete", json!({"kind": id, "names": ["Round Trip"]}));
        assert!(s.execute("preset.get", &json!({"kind": id, "name": "Round Trip", "source": "user"})).is_err(), "{id}");

        let r = run(&mut s, "preset.import", json!({"base64": file["base64"], "name": file["fileName"]}));
        assert_eq!(r["kind"], id, "the file names its kind");
        assert_eq!(user_settings(&mut s, id, "Round Trip"), saved, "{id}");
    }

    run(&mut s, "file.new", json!({"preset": "Round Trip"}));
    let saved = user_settings(&mut s, "document", "Round Trip");
    let page_width = s.doc().unwrap().doc.settings.page_width;
    assert_eq!(Some(page_width), saved["width"].as_f64());
    let files = run(&mut s, "file.exportBatch", json!({"preset": "Round Trip", "dryRun": true}));
    assert!(!files["files"].as_array().unwrap().is_empty());
}

/// An imported preset whose name is taken: a second preset by default, the old one replaced with
/// `replace`, left with `skip`; the same settings change nothing. A built-in, a name in square
/// brackets and a preset this build can't read are never taken or replaced.
#[test]
fn imports_resolve_taken_names_by_on_conflict() {
    let kind = "exportJob";
    // A preset a newer build saved, which this build can't read.
    let newer = r#"{"format":"exportJob","version":2,"versions":[]}"#;
    let store = Arc::new(MemorySections::default());
    store.write(PRESETS_SECTION, serde_json::from_value(json!({"exportJob": {"Newer": newer}})).unwrap());
    let newer_text = || serde_json::to_value(store.read(PRESETS_SECTION)).unwrap()[kind]["Newer"].clone();
    let mut s = Session::new();
    s.set_preset_place(Place::Sections(store.clone()));
    let (builtin, a) = first_builtin(&mut s, kind);
    let mut b = a.clone();
    b["combine"] = json!(!a["combine"].as_bool().unwrap_or(false));
    let file = |s: &mut Session, name: &str, settings: &Value| {
        run(s, "preset.save", json!({"kind": kind, "name": "Scratch", "settings": settings}));
        let bytes = run(s, "preset.export", json!({"kind": kind, "name": "Scratch"}))["base64"].clone();
        run(s, "preset.delete", json!({"kind": kind, "names": ["Scratch"]}));
        json!({"kind": kind, "base64": bytes, "name": format!("{name}.json")})
    };
    run(&mut s, "preset.save", json!({"kind": kind, "name": "Mine", "settings": a}));
    let same = file(&mut s, "Mine", &a);
    let other = file(&mut s, "Mine", &b);
    let with = |f: &Value, on: &str| {
        let mut f = f.clone();
        f["onConflict"] = json!(on);
        f
    };
    let a = user_settings(&mut s, kind, "Mine");

    let before = count(&mut s, kind);
    let r = run(&mut s, "preset.import", other.clone());
    assert_eq!(count(&mut s, kind), before + 1, "a second preset by default");
    assert_eq!(user_settings(&mut s, kind, "Mine"), a);
    let copy = r["renamed"][0]["to"].as_str().unwrap();
    assert_ne!(user_settings(&mut s, kind, copy), a);

    let before = count(&mut s, kind);
    run(&mut s, "preset.import", with(&other, "skip"));
    assert_eq!((count(&mut s, kind), user_settings(&mut s, kind, "Mine")), (before, a.clone()), "skip leaves it");

    let r = run(&mut s, "preset.import", with(&same, "replace"));
    assert_eq!(r["unchanged"], json!(["Mine"]), "the same settings change nothing");
    assert_eq!(count(&mut s, kind), before);

    run(&mut s, "preset.import", with(&other, "replace"));
    assert_eq!(count(&mut s, kind), before);
    assert_ne!(user_settings(&mut s, kind, "Mine"), a, "replace changes it");

    let builtin_before = run(&mut s, "preset.get", json!({"kind": kind, "name": builtin, "source": "builtIn"}));
    for name in [builtin.as_str(), "[Mine]", "Newer"] {
        let before = count(&mut s, kind);
        let incoming = with(&file(&mut s, name, &b), "replace");
        let r = run(&mut s, "preset.import", incoming);
        assert_eq!(r["renamed"].as_array().map(Vec::len), Some(1), "{name}: {r}");
        assert_eq!(count(&mut s, kind), before + 1, "{name}");
    }
    assert_eq!(run(&mut s, "preset.get", json!({"kind": kind, "name": builtin, "source": "builtIn"})), builtin_before);
    assert_eq!(run(&mut s, "preset.get", json!({"kind": kind, "name": builtin}))["source"], "builtIn", "no user preset shadows it");
    assert!(s.execute("preset.get", &json!({"kind": kind, "name": "[Mine]", "source": "user"})).is_err());
    assert!(s.execute("preset.save", &json!({"kind": kind, "name": "newer", "settings": b})).is_err(), "a save doesn't replace it either");
    assert!(s.execute("preset.rename", &json!({"kind": kind, "name": "Newer", "newName": "Moved"})).is_err(), "nor a rename");
    assert_eq!(newer_text(), json!(newer), "the newer build's preset is as it was");
}

/// A preset of a travelling kind kept in a document goes with the saved file and comes out of it
/// again; lookups prefer it to the user preset of that name; undo takes it out again.
#[test]
fn presets_kept_in_a_document_travel_with_it() {
    let mut s = Session::new();
    let kind = Travelling::ID;
    run(&mut s, "file.new", json!({}));
    run(&mut s, "preset.save", json!({"kind": kind, "name": "Shared", "settings": {"amount": 2.0, "label": "kept"}}));
    let kept = user_settings(&mut s, kind, "Shared");
    assert!(s.execute("preset.embed", &json!({"kind": "document", "name": "Shared"})).is_err(), "document presets don't travel");
    run(&mut s, "preset.embed", json!({"kind": kind, "name": "shared"}));
    run(&mut s, "preset.save", json!({"kind": kind, "name": "Shared", "settings": {"amount": 3.0}}));

    let found = run(&mut s, "preset.get", json!({"kind": kind, "name": "Shared"}));
    assert_eq!((found["source"].clone(), found["settings"].clone()), (json!("document"), kept.clone()), "the document's preset first");

    let bytes = designcraft_engine::cmd::file_bytes(&s.doc().unwrap().doc).unwrap();
    let base64 = designcraft_engine::cmd::base64_encode(&bytes);
    run(&mut s, "preset.delete", json!({"kind": kind, "names": ["Shared"]}));
    let r = run(&mut s, "preset.import", json!({"kind": kind, "base64": base64, "name": "Shared.designcraft"}));
    assert_eq!(r["added"], json!(["Shared"]), "a document file's presets import");
    assert_eq!(user_settings(&mut s, kind, "Shared"), kept);

    run(&mut s, "edit.undo", json!({}));
    let in_document =
        |s: &mut Session| run(s, "preset.list", json!({"kind": kind})).as_array().unwrap().iter().filter(|l| l["source"] == "document").count();
    assert_eq!(in_document(&mut s), 0, "undo removes it");

    run(&mut s, "file.openBytes", json!({"name": "Shared.designcraft", "base64": base64}));
    assert_eq!(in_document(&mut s), 1, "the reopened document keeps it");
    let found = run(&mut s, "preset.get", json!({"kind": kind, "name": "Shared", "source": "document"}));
    assert_eq!(found["settings"], kept);
}

/// Damaged, foreign and oversized preset files are refused and leave every preset as it was.
#[test]
fn hostile_preset_files_change_nothing() {
    let mut s = Session::new();
    let (_, letter) = first_builtin(&mut s, "document");
    let (_, job) = first_builtin(&mut s, "exportJob");
    run(&mut s, "preset.save", json!({"kind": "document", "name": "Keep", "settings": letter}));
    run(&mut s, "preset.save", json!({"kind": "exportJob", "name": "Job", "settings": job}));
    let export = |s: &mut Session, kind: &str, name: &str| {
        designcraft_engine::cmd::base64_decode(run(s, "preset.export", json!({"kind": kind, "name": name}))["base64"].as_str().unwrap())
    };
    let good = export(&mut s, "document", "Keep");
    let foreign = export(&mut s, "exportJob", "Job");
    let mut newer: Value = serde_json::from_slice(&good).unwrap();
    newer["version"] = json!(2);
    let deep = format!(r#"{{"format":"document","version":1,"x":{}{}}}"#, "[".repeat(10_000), "]".repeat(10_000));
    let big = serde_json::to_vec(&json!({"format": "document", "version": 1, "pad": "a".repeat(1_100_000)})).unwrap();
    let cases: Vec<(&str, Vec<u8>, Option<&str>)> = vec![
        ("truncated.json", good[..good.len() / 2].to_vec(), None),
        ("binary.json", vec![0xff, 0xfe, 0x00, 0x80, 0xc3, 0x28], None),
        ("newer.json", serde_json::to_vec(&newer).unwrap(), None),
        ("job.json", foreign, Some("document")),
        ("deep.json", deep.into_bytes(), None),
        ("big.json", big, None),
        ("bad\u{7}name.json", good.clone(), None),
        (
            "deep-profile.json",
            format!(r#"{{"format":"preflight","version":1,"links":{}{}}}"#, "[".repeat(10_000), "]".repeat(10_000)).into_bytes(),
            None,
        ),
    ];
    let before = every_preset(&mut s);
    for (name, bytes, kind) in cases {
        let mut p = json!({"base64": designcraft_engine::cmd::base64_encode(&bytes), "name": name});
        if let Some(kind) = kind {
            p["kind"] = json!(kind);
        }
        assert!(s.execute("preset.import", &p).is_err(), "{name}");
        assert_eq!(every_preset(&mut s), before, "{name}");
    }
}

/// A preset command that leaves the document alone also leaves alone what is waiting in it: here an
/// overset primary story, for which Smart Text Reflow adds pages with the next edit.
#[test]
fn preset_commands_without_an_edit_leave_the_open_document_alone() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 1, "primaryTextFrame": true}));
    let story = s.doc().unwrap().doc.settings.primary_story.expect("primary story").0;
    run(&mut s, "trap.presetSave", json!({"name": "Mine"}));
    run(&mut s, "prefs.set", json!({"smartTextReflow": false}));
    run(&mut s, "text.select", json!({"story": story, "anchor": 0, "focus": 0}));
    run(&mut s, "text.insert", json!({"text": "Words keep coming and the page fills up quickly with them. ".repeat(250)}));
    run(&mut s, "prefs.set", json!({"smartTextReflow": true}));
    let (_, letter) = first_builtin(&mut s, "document");
    let doc = s.doc().unwrap().doc.clone();
    let file = designcraft_engine::cmd::base64_encode(br#"{"format":"trap","version":1}"#);
    for (id, params) in [
        ("preset.save", json!({"kind": "document", "name": "One", "settings": letter})),
        ("preset.rename", json!({"kind": "document", "name": "One", "newName": "Two"})),
        ("preset.delete", json!({"kind": "document", "names": ["Two"]})),
        ("preset.import", json!({"base64": file, "name": "User.json"})),
        ("trap.presetSave", json!({"name": "Mine", "settings": {}})),
        ("trap.presetLoad", json!({"base64": file, "name": "New.json", "dryRun": true})),
        ("trap.presetReset", json!({})),
    ] {
        run(&mut s, id, params);
        assert!(Arc::ptr_eq(&doc, &s.doc().unwrap().doc), "{id}");
    }
    run(&mut s, "trap.presetSave", json!({"name": "Edited"}));
    assert!(s.doc().unwrap().doc.page_count() > doc.page_count(), "the text was waiting for an edit");
}
