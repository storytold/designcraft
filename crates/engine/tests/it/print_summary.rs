//! `file.printSummary` describes the job `file.print` sends.

use designcraft_engine::Session;
use serde_json::{Value, json};

fn value(summary: &Value, group: &str, key: &str) -> String {
    let groups = summary["groups"].as_array().unwrap();
    let group = groups.iter().find(|g| g["id"] == group).unwrap_or_else(|| panic!("no group {group}: {summary}"));
    let line = group["lines"].as_array().unwrap().iter().find(|l| l["key"] == key).unwrap_or_else(|| panic!("no line {key}: {summary}"));
    line["value"].as_str().unwrap().to_owned()
}

/// The summary's printer, copies and page count are the dry run's for every range, sequence and layout choice, and what
/// one refuses the other refuses with the same words.
#[test]
fn the_summary_and_the_dry_run_agree() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 6, "facingPages": true})).unwrap();
    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    let pages =
        [json!({}), json!({"pages": "2-4"}), json!({"pages": [5, 1]}), json!({"layouts": ["Wide"]}), json!({"layouts": [], "separateJobs": true})];
    let mut refused = 0;
    for base in pages.into_iter().chain([json!({"pages": "99"}), json!({"layouts": ["Nope"]}), json!({"duplex": "sideways"})]) {
        for (spreads, sequence) in [(false, "all"), (false, "odd"), (false, "even"), (true, "all"), (true, "odd")] {
            let mut p = base.clone();
            for (key, v) in [("printer", json!("Office")), ("copies", json!(3)), ("spreads", json!(spreads)), ("sequence", json!(sequence))] {
                p[key] = v;
            }
            let summary = s.execute("file.printSummary", &p);
            p["dryRun"] = json!(true);
            match (summary, s.execute("file.print", &p)) {
                (Ok(summary), Ok(job)) => {
                    let count = value(&summary, "general", "pages");
                    assert_eq!(count.split(' ').next().unwrap(), job["pages"].to_string(), "{p}");
                    assert_eq!(value(&summary, "printer", "printer"), job["printer"].as_str().unwrap());
                    assert_eq!(value(&summary, "general", "copies"), job["copies"].to_string());
                }
                (Err(summary), Err(job)) => {
                    refused += 1;
                    assert_eq!(summary.to_string(), job.to_string(), "{p}");
                }
                (summary, job) => panic!("{p}: the summary says {summary:?}, the job {job:?}"),
            }
        }
    }
    assert!(refused > 0);
}

/// The colour lines are the job's: the same mode, profile and refusals as the dry run, and its warnings.
#[test]
fn the_summary_names_the_colors_the_job_prints_in() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let press = designcraft_color::cms::GENERIC_CMYK;
    for (p, mode) in [
        (json!({"grayscale": true}), "Composite Gray"),
        (json!({"colorMode": "rgb"}), "Composite RGB"),
        (json!({"colorMode": "cmyk", "textAsBlack": true}), "Composite CMYK"),
        (json!({"colorMode": "cmyk", "colorManagement": {"profile": press}}), "Composite CMYK"),
    ] {
        let summary = s.execute("file.printSummary", &p).unwrap();
        let mut dry = p.clone();
        dry["dryRun"] = json!(true);
        let job = s.execute("file.print", &dry).unwrap();
        assert_eq!(value(&summary, "output", "colorMode"), mode);
        if let Some(profile) = job["colour"]["destination"].as_str() {
            assert_eq!(value(&summary, "colorManagement", "printerProfile"), profile, "{p}");
        }
        for warning in summary["warnings"].as_array().unwrap() {
            assert!(job["warnings"].as_array().unwrap().contains(warning), "{warning} of {p}");
        }
        assert!(!summary["warnings"].as_array().unwrap().is_empty(), "converting twice is warned of: {p}");
    }
    for refused in [json!({"colorMode": "cmyk", "standard": "a2b"}), json!({"colorManagement": {"profile": press}})] {
        let mut dry = refused.clone();
        dry["dryRun"] = json!(true);
        let (summary, job) = (s.execute("file.printSummary", &refused).unwrap_err(), s.execute("file.print", &dry).unwrap_err());
        assert_eq!(summary.to_string(), job.to_string());
    }
}

/// The marks and bleed lines say what the job draws: whose bleed and slug it is, and how far the bleed pushes the marks; the
/// warning about a missing bleed goes with a bleed of the job's own.
#[test]
fn the_summary_says_which_marks_bleed_and_slug_print() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"units": "points"})).unwrap();
    let read = |s: &mut Session, p: Value| s.execute("file.printSummary", &p).unwrap();
    let no_bleed = |summary: &Value| summary["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("no bleed"));
    let line = |summary: &Value, key: &str| value(summary, "marksAndBleed", key);

    let bare = read(&mut s, json!({"marks": {"crop": true}}));
    assert_eq!((line(&bare, "marksCrop"), line(&bare, "bleed"), line(&bare, "slug")), ("On".into(), "Off".into(), "Off".into()));
    assert!(no_bleed(&bare));

    let own = read(&mut s, json!({"marks": {"crop": true, "registration": true, "offset": 6}, "bleed": [9, 3, 3, 3], "slug": true}));
    assert_eq!((line(&own, "marksRegistration"), line(&own, "ownBleed")), ("On".into(), "Top 9 pt, Bottom 3 pt, Inside 3 pt, Outside 3 pt".into()));
    assert_ne!(line(&own, "slug"), "Off");
    assert!(line(&own, "marksOffset").contains("raised to 9 pt"), "{}", line(&own, "marksOffset"));
    assert!(!no_bleed(&own));

    // A page that no PDF page can hold is refused, as the job is.
    s.execute("file.new", &json!({"width": 13_500, "height": 500})).unwrap();
    let wide = json!({"marks": {"crop": true, "offset": 720}});
    let refused = s.execute("file.printSummary", &wide).unwrap_err().to_string();
    assert!(refused.contains("larger than 200 in"), "{refused}");
    assert_eq!(refused, s.execute("file.print", &json!({"marks": wide["marks"], "dryRun": true})).unwrap_err().to_string());
}

/// The summary makes every check the job's PDF makes, in the same words, and names the flattener the job resolves to.
#[test]
fn the_summary_checks_what_the_pdf_checks() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for (key, value, flattener) in [
        ("flatten", json!("nope"), None),
        ("flatten", json!(5), None),
        ("flatten", json!([]), None),
        ("flatten", json!({"lineArtPpi": "x"}), None),
        ("view", json!("nope"), None),
        ("pageLayout", json!("nope"), None),
        ("flatten", json!(false), Some("None")),
        ("flatten", json!("HIGH"), Some("High Resolution")),
        ("flatten", json!(150), Some("150 ppi")),
        ("flatten", json!(true), Some("300 ppi")),
    ] {
        let mut p = json!({});
        p[key] = value;
        let summary = s.execute("file.printSummary", &p);
        p["dryRun"] = json!(true);
        match (summary, s.execute("file.print", &p), flattener) {
            (Ok(summary), Ok(_), Some(name)) => assert_eq!(self::value(&summary, "advanced", "flatten"), name, "{p}"),
            (Err(summary), Err(job), None) => assert_eq!(summary.to_string(), job.to_string(), "{p}"),
            (summary, job, _) => panic!("{p}: the summary says {summary:?}, the job {job:?}"),
        }
    }
}

/// Settings the dialog has no control for are named: a stored output resolution also where nothing uses it, and page groups.
#[test]
fn settings_without_a_control_are_named() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 8})).unwrap();
    let settings = json!({"outputResolution": 300, "pagesPerJob": 5});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings})).unwrap();
    let summary = s.execute("file.printSummary", &json!({"useDocumentSettings": true})).unwrap();
    assert_eq!((value(&summary, "graphics", "outputResolution").as_str(), value(&summary, "advanced", "pagesPerJob").as_str()), ("300 dpi", "5"));
}

/// PDF/X-1a names its CMYK in an ICC v2 profile or by a registered condition. The summary refuses any other CMYK as the job
/// does, whether it is the document's, the printer profile or the destination of the stored conversion.
#[test]
fn the_summary_refuses_the_cmyk_that_pdf_x1a_cannot_name() {
    use designcraft_color::cms::{COATED_FOGRA39, DocProfile, GENERIC_CMYK};
    let into = |name: &str| json!({"conversion": "destination", "destination": name});
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 100, "height": 100})).unwrap();
    s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap();
    for own in [COATED_FOGRA39, GENERIC_CMYK] {
        s.edit(|d, _| {
            d.color_profiles.cmyk = Some(DocProfile { name: own.into(), asset: None });
            Ok(())
        })
        .unwrap();
        for (mut p, cmyk) in [
            (json!({}), own),
            (json!({"asBitmap": true, "bitmapResolution": 72}), own),
            (json!({"colorMode": "gray"}), own),
            (json!({"colorMode": "cmyk"}), own),
            (json!({"colorMode": "cmyk", "colorManagement": {"profile": COATED_FOGRA39}}), COATED_FOGRA39),
            (json!({"colorMode": "cmyk", "colorManagement": {"profile": GENERIC_CMYK}}), GENERIC_CMYK),
            (json!({"output": into(COATED_FOGRA39)}), COATED_FOGRA39),
            (json!({"output": into(GENERIC_CMYK)}), GENERIC_CMYK),
        ] {
            for standard in ["none", "x4", "x1a"] {
                p["standard"] = json!(standard);
                let summary = s.execute("file.printSummary", &p).map(|_| ()).map_err(|e| e.to_string());
                let mut dry = p.clone();
                dry["dryRun"] = json!(true);
                let job = s.execute("file.print", &dry).map(|_| ()).map_err(|e| e.to_string());
                assert_eq!(summary, job, "{p} in {own}");
                let refused = standard == "x1a" && cmyk == GENERIC_CMYK;
                assert_eq!(summary.is_err(), refused, "{p} in {own}: {summary:?}");
                assert!(summary.err().is_none_or(|why| why.contains(GENERIC_CMYK) && why.contains("ICC v2")), "{p}");
            }
        }
    }
}

/// A value that is a name says so, so an interface leaves a printer called "None" alone.
#[test]
fn names_are_told_from_our_words() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let named = |s: &mut Session, p: Value| {
        let summary = s.execute("file.printSummary", &p).unwrap();
        let line = summary["groups"][0]["lines"][0].clone();
        (line["value"].as_str().unwrap().to_owned(), line["name"] == json!(true))
    };
    assert_eq!(named(&mut s, json!({"printer": "None"})), ("None".to_owned(), true));
    assert!(!named(&mut s, json!({})).1, "our words for no printer");
}

/// The number of sheets is the job's, or it is left out and the summary says why: over how many sheets a page is tiled depends
/// on margins only the printer or the caller knows.
#[test]
fn the_summary_counts_sheets_only_when_it_can() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 1190.55, "height": 1683.78, "pages": 3})).unwrap();
    let count = |summary: &Value| {
        let setup = summary["groups"].as_array().unwrap().iter().find(|group| group["id"] == "setup").unwrap();
        let line = setup["lines"].as_array().unwrap().iter().find(|line| line["key"] == "sheets");
        line.map(|line| line["value"].as_str().unwrap().to_owned())
    };
    let mut counts = Vec::new();
    for (mut p, known) in [
        (json!({"paper": {"size": "a4"}, "tile": {"mode": "auto"}, "scaling": "exact"}), false),
        (json!({"paper": {"size": "a4"}, "tile": {"mode": "autoJustified"}, "scaling": "exact"}), false),
        (json!({"paper": {"size": "a4"}, "tile": {"mode": "auto"}, "scaling": "exact", "imageable": [0, 0, 0, 0]}), true),
        (json!({"paper": {"size": "a4"}, "tile": {"mode": "auto"}, "scaling": "exact", "imageable": [18, 18, 18, 18]}), true),
        (json!({"paper": {"size": "custom", "width": 595}, "tile": {"mode": "auto"}, "scaling": "exact"}), false),
        (json!({"tile": {"mode": "auto"}, "scaling": "exact"}), false),
        (json!({"tile": {"mode": "auto"}, "scaling": "exact", "paperSize": [595, 842], "imageable": [18, 18, 18, 18]}), true),
        (json!({"paper": {"size": "a4"}, "tile": {"mode": "manual"}, "scaling": "exact"}), true),
        (json!({"paper": {"size": "a4"}}), true),
        (json!({"paper": {"size": "custom"}, "scaling": "exact"}), true),
        (json!({"paper": {"size": "a4"}, "thumbnails": {"perSheet": 2}}), true),
    ] {
        p["printer"] = json!("Office");
        let summary = s.execute("file.printSummary", &p).unwrap();
        let warnings = summary["warnings"].as_array().unwrap();
        let explained = warnings.iter().any(|w| w.as_str().unwrap().contains("The number of sheets of paper isn't given"));
        assert_eq!((count(&summary).is_some(), explained), (known, !known), "{p}: {summary}");
        if known {
            p["dryRun"] = json!(true);
            assert_eq!(count(&summary).unwrap(), s.execute("file.print", &p).unwrap()["sheets"].to_string(), "{p}");
            counts.push(count(&summary).unwrap());
        }
    }
    assert_ne!(counts[0], counts[1], "the margins count");
}

/// The Summary reads the standard as the job does, whatever name it is stored under, and says what PDF/X-1a is flattened
/// at when no flattener is chosen.
#[test]
fn the_summary_names_the_standard_the_file_has() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for (standard, name, flattener) in [
        ("PDF/X-4", "PDF/X-4", "None"),
        ("pdfx4", "PDF/X-4", "None"),
        ("PDF/A-2b", "PDF/A-2b", "None"),
        ("PDF/X-1a:2003", "PDF/X-1a:2003", "300 ppi"),
        ("x1a", "PDF/X-1a:2003", "300 ppi"),
        ("none", "None", "None"),
    ] {
        let summary = s.execute("file.printSummary", &json!({"standard": standard})).unwrap();
        assert_eq!(
            (value(&summary, "output", "standard").as_str(), value(&summary, "advanced", "flatten").as_str()),
            (name, flattener),
            "{standard}"
        );
    }
    let summary = s.execute("file.printSummary", &json!({"standard": "x1a", "flatten": "low"})).unwrap();
    assert_eq!(value(&summary, "advanced", "flatten"), "Low Resolution");
}

/// Flattener settings that don't change the output are said, by the job, the Summary and Export PDF alike.
#[test]
fn flattener_settings_without_effect_are_said() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for (flatten, said) in [
        (json!({"lineArtPpi": 1200, "gradientPpi": 72}), true),
        (json!({"lineArtPpi": 1200}), true),
        (json!({"rasterVectorBalance": 100}), true),
        (json!({"outlineText": true}), true),
        (json!({"outlineStrokes": true}), true),
        (json!({"clipComplexRegions": false}), true),
        (json!({"gradientPpi": 72}), false),
        (json!({"gradientPpi": 300, "lineArtPpi": 300, "outlineText": false}), false),
        (json!("high"), false),
        (json!(300), false),
        (json!(null), false),
    ] {
        let params = json!({"flatten": flatten});
        for (command, params) in
            [("file.print", json!({"flatten": flatten, "dryRun": true})), ("file.printSummary", params.clone()), ("file.exportPdf", params.clone())]
        {
            let warnings = s.execute(command, &params).unwrap()["warnings"].to_string();
            assert_eq!(warnings.contains("`gradientPpi`"), said, "{command} {params}: {warnings}");
        }
    }
}

/// Runs `command` with `p`, a print as a dry run.
fn run(s: &mut Session, command: &str, p: &Value) -> Result<Value, String> {
    let mut p = p.clone();
    if command == "file.print" && p.get("dryRun").is_none_or(Value::is_null) {
        p["dryRun"] = json!(true);
    }
    s.execute(command, &p).map_err(|e| e.to_string())
}

const PRINTS: [&str; 3] = ["file.print", "file.printLayout", "file.printSummary"];

/// The job, its layout and its Summary refuse a parameter of the wrong type by its name, and take null for one left out.
#[test]
fn a_parameter_of_the_wrong_type_is_refused_by_name() {
    let values = [("bool", json!(true)), ("number", json!(1)), ("text", json!("yes")), ("list", json!(["x"])), ("object", json!({"x": 1}))];
    let takes: [(&[&str], &[&str]); 9] = [
        (
            &["bool"],
            &[
                "allSpotsToProcess",
                "asBitmap",
                "bookmarksPanel",
                "collate",
                "compressImages",
                "dryRun",
                "fullScreen",
                "grayscale",
                "negative",
                "nonPrinting",
                "printBlankPages",
                "reverseOrder",
                "separateJobs",
                "separateSizes",
                "simulateOverprint",
                "spreads",
                "tagged",
                "textAsBlack",
                "useDocumentSettings",
            ],
        ),
        (
            &["text"],
            &[
                "author",
                "colorMode",
                "duplex",
                "flip",
                "fonts",
                "layers",
                "media",
                "orientation",
                "pageLayout",
                "pageNumbering",
                "position",
                "preflight",
                "preset",
                "printer",
                "scaling",
                "sendData",
                "separationsOutput",
                "sequence",
                "standard",
                "title",
                "view",
            ],
        ),
        (&["number"], &["advanceSeconds", "bitmapResolution", "copies", "created", "outputResolution", "pagesPerJob", "plateResolution"]),
        (&["list"], &["imageable", "inks", "layouts", "paperSize", "tileZeroPoint"]),
        (&["object"], &["colorManagement", "compression", "driverOptions", "output", "paper", "scale", "thumbnails", "tile"]),
        (&["bool", "object"], &["guides", "marks"]),
        (&["bool", "list"], &["parentPages"]),
        (&["bool", "number", "list"], &["bleed", "slug"]),
        (&["bool", "number", "text", "object"], &["flatten"]),
    ];
    let mut cases: Vec<(String, Value)> = vec![
        ("pages".into(), json!({"pages": true})),
        // Parameters that another one leaves without an effect.
        ("paperSize".into(), json!({"paper": {"size": "a4"}, "paperSize": ["wide", "high"]})),
        ("imageable".into(), json!({"paper": {"size": "a4"}, "imageable": ["none", 0, 0, 0]})),
        ("marks.crop".into(), json!({"marks": {"crop": "yes"}})),
        ("guides.rulers".into(), json!({"guides": {"rulers": 1}})),
        ("colorManagement.preserveRgb".into(), json!({"colorManagement": {"preserveRgb": "yes"}})),
        ("compression.color.ppi".into(), json!({"compression": {"color": {"ppi": "fine"}}})),
        ("output.conversion".into(), json!({"output": {"conversion": 5}})),
        ("flatten".into(), json!({"flatten": {"lineArtPpi": "fine"}})),
    ];
    let mut nulls = json!({"pages": null});
    for (types, keys) in takes {
        for key in keys {
            nulls[key] = Value::Null;
            for (_, value) in values.iter().filter(|(ty, _)| !types.contains(ty)) {
                let mut p = json!({});
                p[key] = value.clone();
                if *key == "dryRun" {
                    // A job that no printer gets, whatever is made of `dryRun`.
                    p["pages"] = json!("99");
                }
                cases.push(((*key).to_owned(), p));
            }
        }
    }
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let mut wrong = Vec::new();
    for command in PRINTS {
        for (key, p) in &cases {
            let answer = run(&mut s, command, p);
            if !answer.as_ref().is_err_and(|why| why.contains(&format!("`{key}`"))) {
                wrong.push(format!("{command} {p}: {}", answer.map_or_else(|why| why, |_| "taken".to_owned())));
            }
        }
        let (bare, with_nulls) = (run(&mut s, command, &json!({})).unwrap(), run(&mut s, command, &nulls));
        assert_eq!(with_nulls.map(|answer| answer["warnings"].clone()), Ok(bare["warnings"].clone()), "{command}");
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), cases.len() * PRINTS.len(), wrong.join("\n"));
}

/// Settings of the wrong type that a document has stored count as left out, so the document prints; the job's own are refused.
#[test]
fn stored_settings_of_the_wrong_type_still_print() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3})).unwrap();
    let settings = json!({"spreads": "yes", "compressImages": 1, "tagged": "yes", "standard": 5, "copies": 2});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings})).unwrap();
    for command in PRINTS {
        run(&mut s, command, &json!({"useDocumentSettings": true})).unwrap();
        let why = run(&mut s, command, &json!({"useDocumentSettings": true, "spreads": "yes"})).unwrap_err();
        assert!(why.contains("`spreads`"), "{command}: {why}");
    }
    let job = run(&mut s, "file.print", &json!({"useDocumentSettings": true})).unwrap();
    assert_eq!((&job["pages"], &job["copies"]), (&json!(3), &json!(2)));
}
