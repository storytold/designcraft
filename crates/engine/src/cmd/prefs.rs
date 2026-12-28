//! Preferences: the application's (`prefs.set`, kept by the session) and the ones InDesign stores
//! with the document (`document.preferences`: units, keyboard increment, grids, guide colours).

use designcraft_doc::DocSettings;
use serde_json::{Map, Value};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::Result;

/// Document settings that Preferences edits (Document Setup edits the rest).
pub const DOC_KEYS: &[&str] = &[
    "horizontalUnits",
    "verticalUnits",
    "keyboardIncrement",
    "kerningIncrement",
    "baselineGrid",
    "grid",
    "pasteboard",
    "marginColor",
    "columnColor",
    "bleedColor",
    "slugColor",
    "advancedType",
    "overprintBlack",
    "glyphFallback",
    "flexibleWordSpacing",
    "rulerOrigin",
    "composeUsing",
];

/// The `DOC_KEYS` that `Prefs::document_defaults` keeps for new documents: all but the five
/// `DefaultUnits` owns, which keep their own storage so `prefs.json` stays readable by earlier
/// builds.
pub const DOCUMENT_DEFAULT_KEYS: &[&str] = &[
    "baselineGrid",
    "grid",
    "pasteboard",
    "marginColor",
    "columnColor",
    "bleedColor",
    "slugColor",
    "advancedType",
    "overprintBlack",
    "glyphFallback",
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "edit.transparencyBlendSpace",
            "Transparency Blend Space",
            ["Edit", "Transparency Blend Space"],
            None,
            "{space: cmyk|rgb} — the colour space transparency is composited in for output",
            has_doc,
            |s, p| {
                let space: designcraft_doc::BlendSpace = p
                    .get("space")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .ok_or_else(|| bad("edit.transparencyBlendSpace", "`space`: cmyk or rgb"))?;
                s.edit(|d, _| {
                    d.settings.blend_space = space;
                    Ok(serde_json::json!({"space": space}))
                })
            }
        ),
        cmd!(
            noundo "prefs.set",
            "Preferences",
            [],
            None,
            "{showHiddenCharacters?, typographersQuotes?, polygonSides?, starInset?, scaleStrokes?, dimensionsIncludeStroke?, transformationsAreTotals?, absolutePageNumbers?, highlightHj?, highlightKeeps?, highlightCustomTracking?, highlightSubstitutedFonts?, richBlackOutput?, favoriteFonts?: [family], recentFonts?: [family], showFontNamesInEnglish?, smartTextReflow?, autocorrect?, autocorrectList?: [[word, correction]], showAddedText?, showNoteAnchors?, cjkFeatures?: bool|null (CJK-only menu items and dialogs shown; null follows the interface language), rtlFeatures?: bool|null (right-to-left controls shown; null follows the interface language), linkTextFiles? (Create Links When Placing Text and Spreadsheet Files), relinkPreservesDimensions? (a relinked graphic keeps its box; off: its scale), relinkFolder?: original|recent|document (where relink pickers start), findMissingLinks?: auto|ask|off (on open), checkLinksOnOpen?, recoveryMinutes?, recentFilesMax?: 0–100, saveFormat?: designcraft|idml (Save documents as), defaultUnits?: {horizontalUnits?, verticalUnits?, rulerOrigin?, keyboardIncrement? (pt), kerningIncrement? (1/1000 em)} (Units & Increments of new documents), clipboardPaste?: formatted|textOnly (content from other applications pastes with its formatting or as plain text), documentDefaults?: {baselineGrid?, grid?, pasteboard?, marginColor?, columnColor?, bleedColor?, slugColor?, advancedType?, overprintBlack?, glyphFallback?} (what new documents start with, in document.preferences form; objects merge one level deep; null restores the factory value)} → all application preferences",
            super::always,
            |s, p| {
                // The enum preferences get a message naming their values, not serde's.
                let one_of = |key: &str, values: &[&str]| p.get(key).is_none_or(|v| v.as_str().is_some_and(|v| values.contains(&v)));
                if !one_of("relinkFolder", &["original", "recent", "document"]) {
                    return Err(bad("prefs.set", "relinkFolder must be original, recent or document"));
                }
                if !one_of("findMissingLinks", &["auto", "ask", "off"]) {
                    return Err(bad("prefs.set", "findMissingLinks must be auto, ask or off"));
                }
                // `documentDefaults` is absent from the serialized prefs while empty, and its
                // `null`s remove keys, so `merge` doesn't take it.
                let mut p = p.clone();
                let given = p.as_object_mut().and_then(|o| o.remove("documentDefaults"));
                let cur = serde_json::to_value(&s.prefs).map_err(|e| bad("prefs.set", e.to_string()))?;
                let new = merge("prefs.set", cur, &p, None)?;
                let mut prefs: crate::Prefs = serde_json::from_value(new).map_err(|e| bad("prefs.set", e.to_string()))?;
                prefs.default_units.check().map_err(|e| bad("prefs.set", e))?;
                if let Some(given) = given {
                    prefs.document_defaults = set_document_defaults(&prefs.document_defaults, &given)?;
                }
                s.prefs = prefs;
                s.prefs.trim_recent_files();
                serde_json::to_value(&s.prefs).map_err(|e| bad("prefs.set", e.to_string()))
            }
        ),
        cmd!(
            query "prefs.documentDefaults",
            "New Document Defaults",
            [],
            None,
            "{} → the settings a new document starts with (Preferences with no document open), every document.preferences key",
            super::always,
            |s, _| {
                // Starting in the default horizontal units lets `DefaultUnits::apply` give the
                // vertical ones too, as `file.new` without a preset or units does.
                let mut st = DocSettings { horizontal_units: s.prefs.default_units.horizontal_units, ..Default::default() };
                s.prefs.apply_new_document(&mut st, false);
                let all = serde_json::to_value(&st).map_err(|e| bad("prefs.documentDefaults", e.to_string()))?;
                let mut out: Map<String, Value> = all
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| DOC_KEYS.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                // The save leaves out the default, `both`; as in `document.preferences`, the
                // response always names it. Compose Using is chosen per document, so it is not
                // among the `DOCUMENT_DEFAULT_KEYS` and every new document starts with `both`.
                out.insert("composeUsing".into(), serde_json::to_value(st.compose_using).unwrap_or_default());
                Ok(Value::Object(out))
            }
        ),
        cmd!(
            "document.preferences",
            "Document Preferences",
            [],
            None,
            "{horizontalUnits?, verticalUnits?: points|picas|inches|millimeters|…, keyboardIncrement? (pt), kerningIncrement? (1/1000 em: Alt+Left/Right in text), baselineGrid?: {start, increment, relativeTo, color, viewThreshold}, grid?: {horizontal, vertical, subdivisions, color, inBack}, pasteboard?: [h, v], marginColor?, columnColor?, bleedColor?, slugColor?: [r, g, b], advancedType?: {superscriptSize, superscriptPosition, subscriptSize, subscriptPosition} (%), overprintBlack?, glyphFallback? (draw characters the font lacks from fallback fonts; off: as the font's missing-glyph box), flexibleWordSpacing? (justified lines may squeeze word spaces below the Minimum when the alternative is a much looser line, as InDesign does; off: never below the Minimum), rulerOrigin?: spread|page|spine (what rulers and X/Y measure from, with the zero point), composeUsing?: userDictionary|document|both (the hyphenation exceptions that compose the document: the user dictionaries', the document's, or both with the document's entry first)} → those settings",
            has_doc,
            |s, p| {
                let settings = &s.doc()?.doc.settings;
                let mut cur = serde_json::to_value(settings).map_err(|e| bad("document.preferences", e.to_string()))?;
                // The save leaves out the default, `both`; the command always names it.
                if let Some(o) = cur.as_object_mut() {
                    o.insert("composeUsing".into(), serde_json::to_value(settings.compose_using).unwrap_or_default());
                }
                let new = merge("document.preferences", cur, p, Some(DOC_KEYS))?;
                let settings = serde_json::from_value(new.clone()).map_err(|e| bad("document.preferences", e.to_string()))?;
                if p.as_object().is_some_and(|o| !o.is_empty()) {
                    s.edit(|d, _| {
                        d.settings = settings;
                        Ok(Value::Null)
                    })?;
                }
                let out: Map<String, Value> = new
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| DOC_KEYS.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                Ok(Value::Object(out))
            }
        ),
    ]
}

/// `base` with `entries` (`document.preferences` keys among `DOCUMENT_DEFAULT_KEYS`) merged in as
/// `document.preferences` merges them. The one check new-document defaults go through: when
/// `prefs.set` takes them, when a new document gets them and when `prefs.json` is loaded.
pub(crate) fn merged_settings(base: &DocSettings, entries: &Map<String, Value>) -> std::result::Result<DocSettings, String> {
    let cur = serde_json::to_value(base).map_err(|e| e.to_string())?;
    let new = merge("prefs.set", cur, &Value::Object(entries.clone()), Some(DOCUMENT_DEFAULT_KEYS)).map_err(|e| match e {
        crate::EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    })?;
    let settings: DocSettings = serde_json::from_value(new).map_err(|e| e.to_string())?;
    // A spacing of 0 or less would draw grid lines without end in every new document.
    for (key, v) in [
        ("grid.horizontal", settings.grid.horizontal),
        ("grid.vertical", settings.grid.vertical),
        ("baselineGrid.increment", settings.baseline_grid.increment),
    ] {
        if !(v.is_finite() && v > 0.0) {
            return Err(format!("{key} must be more than 0"));
        }
    }
    Ok(settings)
}

/// `stored` with `prefs.set`'s `documentDefaults` applied: objects merge one level deep into the
/// stored or factory value, `null` removes a key, and keys left at the factory value are dropped.
fn set_document_defaults(stored: &Map<String, Value>, given: &Value) -> Result<Map<String, Value>> {
    let Some(given) = given.as_object() else {
        return Err(bad("prefs.set", "`documentDefaults` must be an object of document preferences"));
    };
    if let Some(k) = given.keys().find(|k| !DOCUMENT_DEFAULT_KEYS.contains(&k.as_str())) {
        return Err(bad("prefs.set", format!("unknown preference documentDefaults.{k}")));
    }
    let refuse = |e: String| bad("prefs.set", format!("documentDefaults: {e}"));
    let mut kept = stored.clone();
    let mut changes = Map::new();
    for (k, v) in given {
        if v.is_null() {
            kept.remove(k);
        } else {
            changes.insert(k.clone(), v.clone());
        }
    }
    let factory = DocSettings::default();
    let settings = merged_settings(&merged_settings(&factory, &kept).map_err(refuse)?, &changes).map_err(refuse)?;
    // Compared in serialized form, so a value matches the factory's however it was written
    // (`72` or `72.0`).
    let (Value::Object(now), Value::Object(fresh)) =
        (serde_json::to_value(&settings).map_err(|e| refuse(e.to_string()))?, serde_json::to_value(&factory).map_err(|e| refuse(e.to_string()))?)
    else {
        return Ok(Map::new());
    };
    Ok(now.into_iter().filter(|(k, v)| DOCUMENT_DEFAULT_KEYS.contains(&k.as_str()) && fresh.get(k) != Some(v)).collect())
}

/// `cur` with the keys of `p` replaced (objects merged one level deep); unknown keys are errors.
fn merge(cmd: &str, mut cur: Value, p: &Value, allowed: Option<&[&str]>) -> Result<Value> {
    let (Some(c), Some(new)) = (cur.as_object_mut(), p.as_object()) else { return Ok(cur) };
    for (k, v) in new {
        if !c.contains_key(k) || allowed.is_some_and(|a| !a.contains(&k.as_str())) {
            return Err(bad(cmd, format!("unknown preference {k}")));
        }
        match (c.get_mut(k), v) {
            (Some(Value::Object(old)), Value::Object(v)) => {
                for (k2, v2) in v {
                    if !old.is_empty() && !old.contains_key(k2) {
                        return Err(bad(cmd, format!("unknown preference {k}.{k2}")));
                    }
                    old.insert(k2.clone(), v2.clone());
                }
            }
            _ => {
                c.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(cur)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn application_and_document_preferences() {
        let mut s = Session::new();
        let r = s.execute("prefs.set", &json!({"scaleStrokes": false})).unwrap();
        assert_eq!(r["scaleStrokes"], false);
        assert!(!s.prefs.scale_strokes);
        assert_eq!(r["showFontNamesInEnglish"], false, "native CJK font names by default");
        s.execute("prefs.set", &json!({"showFontNamesInEnglish": true})).unwrap();
        assert!(s.prefs.show_font_names_in_english);
        assert!(s.execute("prefs.set", &json!({"nope": 1})).is_err());
        assert!(s.execute("prefs.set", &json!({"defaultUnits": {"horizontalUnit": "inches"}})).is_err());
        s.execute("file.new", &json!({})).unwrap();
        let r = s
            .execute("document.preferences", &json!({"horizontalUnits": "millimeters", "keyboardIncrement": 2.5, "grid": {"subdivisions": 4}}))
            .unwrap();
        assert_eq!(r["horizontalUnits"], "millimeters");
        let st = &s.doc().unwrap().doc.settings;
        assert_eq!(st.horizontal_units, designcraft_geom::Unit::Millimeters);
        assert_eq!(st.keyboard_increment, 2.5);
        assert_eq!(st.grid.subdivisions, 4);
        assert_eq!(st.grid.horizontal, 72.0, "the rest of the grid is kept");
        assert!(s.execute("document.preferences", &json!({"pageWidth": 100})).is_err(), "Document Setup's, not Preferences'");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.horizontal_units, designcraft_geom::Unit::Picas);
    }

    /// Units & Increments set with no document open are what new documents start with, as in
    /// InDesign: a reader who works in inches sets them once, not in every file.
    #[test]
    fn default_units_are_what_new_documents_start_with() {
        use designcraft_geom::Unit;
        let mut s = Session::new();
        let r = s
            .execute(
                "prefs.set",
                &json!({"defaultUnits": {"horizontalUnits": "inches", "verticalUnits": "inches", "keyboardIncrement": 0.5, "rulerOrigin": "page"}}),
            )
            .unwrap();
        assert_eq!(r["defaultUnits"]["horizontalUnits"], "inches");
        assert_eq!(r["defaultUnits"]["kerningIncrement"], 20.0, "the rest kept");
        s.execute("file.new", &json!({})).unwrap();
        let st = s.doc().unwrap().doc.settings.clone();
        assert_eq!((st.horizontal_units, st.vertical_units), (Unit::Inches, Unit::Inches));
        assert_eq!((st.keyboard_increment, st.ruler_origin), (0.5, designcraft_doc::RulerOrigin::Page));
        assert!(!s.doc().unwrap().is_dirty(), "made so, not edited");
        // Inches across, millimetres down: New Document's units (the horizontal ones) keep the
        // vertical preference; other units picked there set both rulers.
        s.execute("prefs.set", &json!({"defaultUnits": {"verticalUnits": "millimeters"}})).unwrap();
        s.execute("file.new", &json!({"units": "inches"})).unwrap();
        let st = s.doc().unwrap().doc.settings.clone();
        assert_eq!((st.horizontal_units, st.vertical_units), (Unit::Inches, Unit::Millimeters));
        s.execute("file.new", &json!({"units": "points"})).unwrap();
        let st = s.doc().unwrap().doc.settings.clone();
        assert_eq!((st.horizontal_units, st.vertical_units), (Unit::Points, Unit::Points));
        // A preset keeps its own units, both of them, even when the default horizontal units are
        // the preset's.
        s.execute("prefs.set", &json!({"defaultUnits": {"horizontalUnits": "millimeters", "verticalUnits": "inches"}})).unwrap();
        s.execute("file.new", &json!({"preset": "A4"})).unwrap();
        let st = s.doc().unwrap().doc.settings.clone();
        assert_eq!((st.horizontal_units, st.vertical_units), (Unit::Millimeters, Unit::Millimeters));
        assert_eq!(st.keyboard_increment, 0.5, "the increments still apply");
        s.execute("prefs.set", &json!({"defaultUnits": {"horizontalUnits": "inches", "verticalUnits": "millimeters"}})).unwrap();
        // New Document opens with them; bad values are refused and change nothing.
        assert_eq!(s.default_new_document().units, Unit::Inches);
        for bad in [json!({"horizontalUnits": "furlongs"}), json!({"keyboardIncrement": 0}), json!({"kerningIncrement": -5})] {
            assert!(s.execute("prefs.set", &json!({"defaultUnits": bad})).is_err(), "{bad}");
        }
        assert_eq!(s.prefs.default_units.keyboard_increment, 0.5);
        // Kept with the application preferences.
        let saved: crate::Prefs = serde_json::from_slice(&serde_json::to_vec(&s.prefs).unwrap()).unwrap();
        assert_eq!(saved.default_units, s.prefs.default_units);
    }

    /// Grids, guide colours and the rest set with no document open are what new documents start
    /// with, preset ones too; documents already open keep their own.
    #[test]
    fn document_defaults_are_what_new_documents_start_with() {
        let factory = designcraft_doc::DocSettings::default();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let subdivisions = factory.grid.subdivisions + 3;
        let margin = factory.margin_color.map(|c| 255 - c);
        s.execute("prefs.set", &json!({"documentDefaults": {"grid": {"subdivisions": subdivisions}, "marginColor": margin}})).unwrap();
        let q = s.execute("prefs.documentDefaults", &json!({})).unwrap();
        assert_eq!((&q["grid"]["subdivisions"], &q["marginColor"]), (&json!(subdivisions), &json!(margin)));
        assert_eq!(q["horizontalUnits"], serde_json::to_value(s.prefs.default_units.horizontal_units).unwrap(), "units from defaultUnits");
        for p in [json!({}), json!({"preset": "A4"})] {
            s.execute("file.new", &p).unwrap();
            let st = &s.doc().unwrap().doc.settings;
            assert_ne!((st.grid.subdivisions, st.margin_color), (factory.grid.subdivisions, factory.margin_color), "{p}");
            assert_eq!((st.grid.subdivisions, st.margin_color), (subdivisions, margin), "{p}");
            assert_eq!(st.grid.horizontal, factory.grid.horizontal, "the rest of the grid is the factory's");
            assert!(!s.doc().unwrap().is_dirty(), "made so, not edited");
        }
        let first = &s.docs[0].doc.settings;
        assert_eq!((first.grid.subdivisions, first.margin_color), (factory.grid.subdivisions, factory.margin_color));
    }

    /// A refused `prefs.set` changes nothing, however much of it was good.
    #[test]
    fn refused_document_defaults_change_nothing() {
        let factory = designcraft_doc::DocSettings::default();
        let mut s = Session::new();
        s.execute("prefs.set", &json!({"documentDefaults": {"grid": {"subdivisions": factory.grid.subdivisions + 2}}})).unwrap();
        let before = s.execute("prefs.set", &json!({})).unwrap();
        let unknown = s.execute("prefs.set", &json!({"documentDefaults": {"nope": 1}})).unwrap_err().to_string();
        assert!(unknown.contains("documentDefaults.nope"), "{unknown}");
        for bad in [
            json!({"documentDefaults": {"horizontalUnits": "inches"}}),
            json!({"documentDefaults": {"grid": {"nope": 1}}}),
            json!({"scaleStrokes": false, "documentDefaults": {"marginColor": "red"}}),
            json!({"documentDefaults": {"grid": {"subdivisions": "many"}}}),
            json!({"documentDefaults": {"overprintBlack": !factory.overprint_black}, "defaultUnits": {"keyboardIncrement": 0}}),
            json!({"documentDefaults": {"grid": {"horizontal": 0}}}),
            json!({"documentDefaults": 3}),
        ] {
            assert!(s.execute("prefs.set", &bad).is_err(), "{bad}");
            assert_eq!(s.execute("prefs.set", &json!({})).unwrap(), before, "{bad}");
        }
    }

    /// Only values that differ from the factory settings are kept: `null` and a factory value
    /// both leave nothing, and `prefs.json` gets no `documentDefaults`.
    #[test]
    fn document_defaults_keep_only_changes() {
        let factory = designcraft_doc::DocSettings::default();
        let mut s = Session::new();
        let (subdivisions, overprint) = (factory.grid.subdivisions, factory.overprint_black);
        s.execute("prefs.set", &json!({"documentDefaults": {"grid": {"subdivisions": subdivisions + 2}, "overprintBlack": !overprint}})).unwrap();
        assert_eq!(s.prefs.document_defaults.len(), 2);
        let back = json!({"grid": {"subdivisions": subdivisions}, "overprintBlack": null, "pasteboard": factory.pasteboard});
        let r = s.execute("prefs.set", &json!({"documentDefaults": back})).unwrap();
        assert!(s.prefs.document_defaults.is_empty(), "{:?}", s.prefs.document_defaults);
        assert!(r.get("documentDefaults").is_none());
    }

    /// A `prefs.json` with bad new-document defaults loads; only the bad entries are lost.
    #[test]
    fn hostile_document_defaults_lose_only_themselves() {
        let subdivisions = designcraft_doc::DocSettings::default().grid.subdivisions + 2;
        let file = json!({"scaleStrokes": false, "documentDefaults": {"nope": 1, "marginColor": "red", "grid": {"subdivisions": subdivisions}}});
        let mut prefs: crate::Prefs = serde_json::from_slice(&serde_json::to_vec(&file).unwrap()).unwrap();
        prefs.sanitize();
        assert_eq!(prefs.document_defaults.keys().collect::<Vec<_>>(), ["grid"]);
        assert!(!prefs.scale_strokes, "the rest of the file is kept");
        let mut st = designcraft_doc::DocSettings::default();
        prefs.apply_new_document(&mut st, false);
        assert_eq!(st.grid.subdivisions, subdivisions);
        let file = json!({"scaleStrokes": false, "documentDefaults": null});
        let prefs: crate::Prefs = serde_json::from_slice(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(prefs.document_defaults.is_empty() && !prefs.scale_strokes, "a documentDefaults that isn't an object loses only itself");
    }
}

#[cfg(test)]
mod advanced_type_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn advanced_type_sizes_superscripts() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "x2"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": r["story"], "anchor": 1, "focus": 2})).unwrap();
        s.execute("type.char", &json!({"position": "superscript"})).unwrap();
        let glyph = |s: &Session| {
            let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
            let g = cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap().clone();
            let base = cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap().clone();
            (g.sy / base.sy, base.y - g.y)
        };
        let (k, rise) = glyph(&s);
        assert!((k - 0.583).abs() < 1e-3, "{k}");
        s.execute("document.preferences", &json!({"advancedType": {"superscriptSize": 80, "superscriptPosition": 50}})).unwrap();
        let (k2, rise2) = glyph(&s);
        assert!((k2 - 0.8).abs() < 1e-3, "{k2}");
        assert!(rise2 > rise, "{rise} → {rise2}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!((glyph(&s).0 - 0.583).abs() < 1e-3);
    }
}

#[cfg(test)]
mod advanced_type_idml_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn advanced_type_round_trips_through_idml() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("document.preferences", &json!({"advancedType": {"subscriptPosition": 12.5}})).unwrap();
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        assert_eq!(back.settings.advanced_type.subscript_position, 12.5);
        assert_eq!(back.settings.advanced_type.superscript_size, 58.3);
    }
}

#[cfg(test)]
mod highlight_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn hj_violations_and_custom_tracking_are_highlighted_on_screen() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // A narrow justified column of long words: loose lines.
        let r = s
            .execute("frame.create", &json!({"rect": [72, 72, 172, 400], "content": "text", "text": "Incomprehensibilities notwithstanding characteristically uncharacteristically a b"}))
            .unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 3})).unwrap();
        s.execute("type.para", &json!({"align": "fullyJustified"})).unwrap();
        s.execute("type.char", &json!({"tracking": 50})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, None);
        assert!(cs.frames[0].lines.iter().any(|l| l.hj > 0), "some line breaks the word-spacing limits");
        assert!(cs.styles.iter().any(|st| st.custom_tracking));
        let render = |hj: bool, tr: bool| {
            let mut r = designcraft_render::Renderer::new();
            r.threads = 0;
            let o = designcraft_render::RenderOptions { highlight_hj: hj, highlight_custom_tracking: tr, ..Default::default() };
            r.render_page(&d, &s.cache, 0, 1.0, false, &o).unwrap()
        };
        let plain = render(false, false);
        let lit = render(true, true);
        let count = |img: &designcraft_render::Rendered, pred: &dyn Fn([u8; 4]) -> bool| {
            (72..172).flat_map(|x| (72..400).map(move |y| (x, y))).filter(|&(x, y)| pred(img.pixel(x, y))).count()
        };
        let yellow = |p: [u8; 4]| p[0] > 240 && p[1] > 200 && p[2] < 190;
        let green = |p: [u8; 4]| p[1] > 220 && p[0] < 200 && p[2] < 200;
        assert_eq!(count(&plain, &yellow), 0);
        assert!(count(&lit, &yellow) > 50, "H&J shading");
        assert!(count(&lit, &green) > 10, "custom tracking shading");
    }
}

#[cfg(test)]
mod keep_highlight_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn unkeepable_paragraph_is_flagged() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = "word ".repeat(120);
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 160], "content": "text", "text": text, "caret": false})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [r["id"]], "columns": 2})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let flagged = |s: &Session| s.cache.get(&s.doc().unwrap().doc, sid, None).frames[0].lines.iter().any(|l| l.keep_violation);
        assert!(!flagged(&s), "no keep options, no violation");
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("type.para", &json!({"keepLinesTogether": true, "keepAllLines": true})).unwrap();
        assert!(flagged(&s), "too long to keep together in one column");
    }
}

#[cfg(test)]
mod blend_space_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn blend_space_is_set_and_kept_in_idml() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.blend_space, designcraft_doc::BlendSpace::Cmyk);
        s.execute("edit.transparencyBlendSpace", &json!({"space": "rgb"})).unwrap();
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        assert_eq!(back.settings.blend_space, designcraft_doc::BlendSpace::Rgb);
        assert!(s.execute("edit.transparencyBlendSpace", &json!({"space": "lab"})).is_err());
    }
}

#[cfg(test)]
mod glyph_fallback_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn glyph_fallback_is_an_undoable_document_preference() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(s.execute("document.preferences", &json!({})).unwrap()["glyphFallback"], false, "new documents: off");
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "語"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let gid = |s: &Session| s.cache.get(&s.doc().unwrap().doc, sid, None).frames[0].lines[0].glyphs[0].gid;
        assert_eq!(gid(&s), 0);
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Prefs Helper", &['語']).unwrap());
        assert_eq!(s.execute("document.preferences", &json!({"glyphFallback": true})).unwrap()["glyphFallback"], true);
        assert!(s.doc().unwrap().doc.settings.glyph_fallback);
        assert_ne!(gid(&s), 0, "drawn from a fallback font");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().doc.settings.glyph_fallback);
        assert_eq!(gid(&s), 0);
    }

    #[test]
    fn flexible_word_spacing_is_an_undoable_document_preference_off_for_idml() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(s.execute("document.preferences", &json!({})).unwrap()["flexibleWordSpacing"], false, "new documents: strict");
        assert_eq!(s.execute("document.preferences", &json!({"flexibleWordSpacing": true})).unwrap()["flexibleWordSpacing"], true);
        assert!(s.doc().unwrap().doc.settings.flexible_word_spacing);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().doc.settings.flexible_word_spacing);
        // A document opened from IDML is strict too, though the one exported had the setting on: it's an opt-in.
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.settings.flexible_word_spacing);
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        assert!(!back.settings.flexible_word_spacing);
    }

    #[test]
    fn idml_imports_draw_missing_glyphs_as_boxes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("document.preferences", &json!({"glyphFallback": true})).unwrap();
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        assert!(!back.settings.glyph_fallback, "as InDesign draws them");
    }
}
