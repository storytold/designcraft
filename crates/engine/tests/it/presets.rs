//! The preset store: presets older builds kept in the preferences, and the names user presets
//! may take.
use std::sync::Arc;

use craft_host::MemorySections;
use designcraft_doc::build::NewDocument;
use designcraft_engine::cmd::export_batch::ExportJob;
use designcraft_engine::presets::{self, Place, Source};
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

/// Presets an older build kept in prefs.json move into the store and work by name; the old lists
/// are written back as they were, so the older build still has its presets. Moving them happens
/// once: a later start brings back no preset deleted since, and a start whose preferences lost the
/// flag (an older build rewrote them) replaces no preset edited since.
#[test]
fn legacy_presets_move_into_the_store_once_and_stay_for_older_builds() {
    let legacy = json!({
        "documentPresets": [{"title": "Flyer", "width": 400, "height": 600, "pages": 3, "facingPages": false}],
        "exportPresets": [{"name": "Client", "job": {"versions": [{"name": "Web", "format": "png"}]}}],
    });
    let store = Arc::new(MemorySections::default());
    let mut s = start(&store, &legacy);

    s.execute("file.new", &json!({"preset": "flyer"})).unwrap();
    let flyer = &s.prefs.document_presets[0];
    let d = &s.doc().unwrap().doc;
    assert_eq!((d.settings.page_width, d.settings.page_height, d.page_count()), (flyer.width, flyer.height, flyer.pages));
    let files = s.execute("file.exportBatch", &json!({"preset": "CLIENT", "dryRun": true})).unwrap();
    let paths: Vec<&str> = files["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(!paths.is_empty() && paths.iter().all(|p| p.ends_with(".png")), "{paths:?}");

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
