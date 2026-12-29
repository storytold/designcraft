use designcraft_color::cms::{ADOBE_RGB, GENERIC_CMYK, SRGB};
use designcraft_doc::OutputKind;
use designcraft_pdf::{ColorConversion, DOCUMENT_CMYK};
use serde_json::{Value, json};

use super::{ColorPlan, DOUBLE_CONVERSION, IDLE_DESTINATION, STANDARD_LOST};
use crate::Session;
use crate::cmd::export::effective_params;

/// One choice of every colour key; `None` leaves the key out.
#[derive(Clone, Copy, Debug)]
struct Keys {
    mode: Option<&'static str>,
    grayscale: Option<bool>,
    standard: Option<&'static str>,
    handling: Option<&'static str>,
    profile: Option<&'static str>,
    preserve_cmyk: Option<bool>,
}

impl Keys {
    fn json(self) -> Value {
        let mut p = json!({
            "colorMode": self.mode, "grayscale": self.grayscale, "standard": self.standard,
            "colorManagement": {"handling": self.handling, "profile": self.profile, "preserveCmyk": self.preserve_cmyk},
        });
        let given = |v: &mut Value| v.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        given(&mut p["colorManagement"]);
        if p["colorManagement"] == json!({}) {
            p["colorManagement"] = Value::Null;
        }
        given(&mut p);
        p
    }
}

fn combinations(standards: &[Option<&'static str>], profiles: &[Option<&'static str>]) -> Vec<Keys> {
    let mut out = Vec::new();
    for mode in [None, Some("unchanged"), Some("gray"), Some("rgb"), Some("cmyk")] {
        for grayscale in [None, Some(false), Some(true)] {
            for &standard in standards {
                for handling in [None, Some("app"), Some("printer")] {
                    for &profile in profiles {
                        for preserve_cmyk in [None, Some(true)] {
                            out.push(Keys { mode, grayscale, standard, handling, profile, preserve_cmyk });
                        }
                    }
                }
            }
        }
    }
    out
}

type Printed = (&'static str, Option<(ColorConversion, &'static str)>);

/// What a job with exactly these keys prints, from a table of what is allowed; `None`: refused.
fn model(k: Keys) -> Option<Printed> {
    use ColorConversion::{Destination, PreserveNumbers};
    // (`colorMode`, `grayscale`) → the mode.
    let mode = match (k.mode, k.grayscale == Some(true)) {
        (None | Some("gray"), true) | (Some("gray"), false) => "gray",
        (None | Some("unchanged"), false) => "unchanged",
        (Some("rgb"), false) => "rgb",
        (Some("cmyk"), false) => "cmyk",
        _ => return None,
    };
    // PDF/A turns every colour into RGB and PDF/X-1a into CMYK, which leaves the printer nothing to determine.
    if mode == "unchanged" && matches!(k.standard, Some("a2b" | "x1a")) && k.handling == Some("printer") {
        return None;
    }
    let refused_standard = [("cmyk", "a2b"), ("rgb", "x4"), ("rgb", "x1a")];
    if refused_standard.iter().any(|&(m, s)| m == mode && Some(s) == k.standard) {
        return None;
    }
    // mode, profile, preserve CMYK → what the PDF is converted into.
    let preserve = k.preserve_cmyk == Some(true);
    let printed = match (mode, k.profile, preserve) {
        ("unchanged" | "gray", None, _) => None,
        ("rgb", None | Some(SRGB), _) => Some((Destination, SRGB)),
        ("cmyk", None, false) => Some((Destination, DOCUMENT_CMYK)),
        ("cmyk", None, true) => Some((PreserveNumbers, DOCUMENT_CMYK)),
        ("cmyk", Some(GENERIC_CMYK), false) => Some((Destination, GENERIC_CMYK)),
        ("cmyk", Some(GENERIC_CMYK), true) => Some((PreserveNumbers, GENERIC_CMYK)),
        _ => return None,
    };
    // The printer's own conversion takes neither a profile nor a preserve choice.
    (k.handling != Some("printer") || (k.profile.is_none() && !preserve)).then_some((mode, printed))
}

fn printed(p: &Value) -> Option<Printed> {
    let plan = ColorPlan::parse("file.print", p).ok()?;
    let destination = |d: &str| [SRGB, DOCUMENT_CMYK, GENERIC_CMYK].into_iter().find(|k| *k == d).expect("a destination of the table");
    let output = super::mode_output(plan.mode, plan.profile.as_deref(), plan.preserve);
    Some((plan.mode.id(), output.map(|output| (output.conversion, destination(&output.destination)))))
}

#[test]
fn every_combination_prints_or_is_refused_as_the_table_says() {
    let standards = [None, Some("none"), Some("x4"), Some("x1a"), Some("a2b")];
    let profiles = [None, Some(SRGB), Some(ADOBE_RGB), Some(GENERIC_CMYK), Some("No Such Profile")];
    for k in combinations(&standards, &profiles) {
        assert_eq!(printed(&k.json()), model(k), "{k:?}");
    }
}

/// What the job `p` writes: its mode, and the conversion and destination in its `output`.
fn job(p: &Value) -> Option<(String, String, String)> {
    let plan = ColorPlan::parse("file.print", p).ok()?;
    let applied = plan.apply(p);
    let member = |key: &str| applied["output"][key].as_str().unwrap_or_default().to_owned();
    Some((plan.mode.id().to_owned(), member("conversion"), member("destination")))
}

/// One set of the keys that say what the colours convert into; `None` leaves a key out.
#[derive(Clone, Debug, Default)]
struct Choice {
    mode: Option<Value>,
    grayscale: Option<Value>,
    conversion: Option<Value>,
    destination: Option<Value>,
    handling: Option<Value>,
}

impl Choice {
    fn json(&self) -> Value {
        let mut p = json!({});
        for (key, value) in [("colorMode", &self.mode), ("grayscale", &self.grayscale)] {
            if let Some(v) = value {
                p[key] = v.clone();
            }
        }
        for (key, value) in [("conversion", &self.conversion), ("destination", &self.destination)] {
            if let Some(v) = value {
                p["output"][key] = v.clone();
            }
        }
        if let Some(v) = &self.handling {
            p["colorManagement"]["handling"] = v.clone();
        }
        p
    }

    /// Every `output` with one of `conversions` and one of `destinations`, beside these modes.
    fn with_outputs(&self, conversions: &[Option<Value>], destinations: &[Option<Value>]) -> Vec<Self> {
        let pairs = conversions.iter().flat_map(|c| destinations.iter().map(move |d| (c.clone(), d.clone())));
        pairs.map(|(conversion, destination)| Self { conversion, destination, ..self.clone() }).collect()
    }
}

/// A given member over the stored one: null takes it out, a missing one leaves it.
fn member(stored: &Option<Value>, given: &Option<Value>) -> String {
    given.as_ref().or(stored.as_ref()).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The rule, worked out by itself: the mode, conversion and destination of a job that gives `given` over `stored`;
/// `None` when it is refused.
fn rule(stored: &Choice, given: &Choice) -> Option<(String, String, String)> {
    // Blank is the same as not given.
    let given = &Choice { destination: given.destination.clone().filter(|v| v != ""), ..given.clone() };
    let gray = given.grayscale == Some(json!(true));
    let stored_mode = match (&stored.mode, &stored.grayscale) {
        (Some(mode), _) => mode.as_str().unwrap(),
        (None, Some(Value::Bool(true))) => "gray",
        _ => "unchanged",
    };
    let converts = |mode: &str| matches!(mode, "rgb" | "cmyk");
    let named = given.mode.as_ref().and_then(Value::as_str);
    let mode = match named {
        Some(mode) if gray && mode != "gray" => return None,
        Some(mode) => mode,
        None if gray => "gray",
        None if given.mode.is_some() => "unchanged",
        // Only a conversion replaces a stored mode, and grey switched off is grey no more.
        None if converts(stored_mode) && given.conversion.as_ref().is_some_and(|v| !v.is_null()) => "unchanged",
        None if stored_mode == "gray" && given.grayscale.is_some() => "unchanged",
        None => stored_mode,
    };
    if !converts(mode) {
        let conversion = member(&stored.conversion, &given.conversion);
        // The printer can't determine what is converted already.
        let refused = conversion == "destination" && member(&stored.handling, &given.handling) == "printer";
        return (!refused).then(|| (mode.to_owned(), conversion, member(&stored.destination, &given.destination)));
    }
    // A mode the job names replaces the stored conversion; what is left says it twice.
    let nothing = Choice::default();
    let left = if named.is_some() { &nothing } else { stored };
    let twice = member(&left.conversion, &given.conversion) == "destination" || !member(&left.destination, &given.destination).is_empty();
    (!twice).then(|| (mode.to_owned(), "destination".to_owned(), if mode == "rgb" { SRGB } else { DOCUMENT_CMYK }.to_owned()))
}

/// `colorMode`, `grayscale` and `output`'s conversion are one choice. Every way a job can give it over every way it can be
/// stored: for printing against [`rule`], for a booklet that refuses what printing refuses, and for Export PDF, which has
/// no colour mode and keeps its own `output` whatever print keys stand beside it.
#[test]
fn a_jobs_own_choice_wins_over_the_stored_one() {
    let some = |values: &[Value]| -> Vec<Option<Value>> { std::iter::once(None).chain(values.iter().cloned().map(Some)).collect() };
    let destinations = some(&[json!(""), json!(GENERIC_CMYK)]);
    let mut modes = vec![Choice { grayscale: Some(json!(true)), ..Default::default() }];
    modes.extend(
        some(&[json!("unchanged"), json!("gray"), json!("rgb"), json!("cmyk")]).into_iter().map(|mode| Choice { mode, ..Default::default() }),
    );
    let stored: Vec<Choice> = modes.iter().flat_map(|m| m.with_outputs(&some(&[json!("none"), json!("destination")]), &destinations)).collect();
    let mut given = Vec::new();
    for mode in some(&[Value::Null, json!("unchanged"), json!("gray"), json!("rgb"), json!("cmyk")]) {
        for grayscale in some(&[Value::Null, json!(false), json!(true)]) {
            let modes = Choice { mode: mode.clone(), grayscale, ..Default::default() };
            given.extend(modes.with_outputs(&some(&[Value::Null, json!("none"), json!("destination")]), &destinations));
        }
    }
    let over = |given: &Choice| {
        let mut p = given.json();
        p["useDocumentSettings"] = json!(true);
        p
    };
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for stored in &stored {
        let set = s.execute("document.outputSettings", &json!({"kind": "print", "settings": stored.json()}));
        assert_eq!(set.is_ok(), rule(&Choice::default(), stored).is_some(), "stored exactly when it prints: {stored:?}");
        if set.is_err() {
            continue;
        }
        for given in &given {
            let expected = rule(stored, given);
            let printed = effective_params(&s, "file.print", OutputKind::Print, &over(given)).ok().and_then(|p| job(&p));
            assert_eq!(printed, expected, "{given:?} over {stored:?}");
            if given.mode.is_none() && given.grayscale.is_none() {
                match (s.execute("file.bookletPlan", &over(given)), expected) {
                    (Ok(_), Some(_)) => {}
                    (Err(e), None) => {
                        let e = e.to_string();
                        assert!(e.contains("`output.destination`") && e.contains("`colorMode`"), "both keys are named: {e}");
                        assert!(!e.contains("colorManagement"), "a booklet takes no printer profile: {e}");
                    }
                    (booklet, _) => panic!("a booklet with {given:?} over {stored:?}: {booklet:?}"),
                }
            }
        }
    }
    let outputs = Choice::default().with_outputs(&some(&[json!("none"), json!("destination")]), &destinations);
    for stored in &outputs {
        s.execute("document.outputSettings", &json!({"kind": "pdfExport", "settings": stored.json()})).unwrap();
        for given in &given {
            let p = effective_params(&s, "file.exportPdf", OutputKind::PdfExport, &over(given)).unwrap();
            let kept = |key: &str| p["output"][key].as_str().unwrap_or_default().to_owned();
            let expected = (member(&stored.conversion, &given.conversion), member(&stored.destination, &given.destination));
            assert_eq!((kept("conversion"), kept("destination")), expected, "{given:?} over {stored:?}");
        }
    }
    let p = json!({"preset": "Screen and Email", "colorMode": "cmyk"});
    let exported = effective_params(&s, "file.exportPdf", OutputKind::PdfExport, &p).unwrap();
    assert_eq!(exported["output"]["destination"], SRGB, "colorMode is no Export PDF key");
    let printed = effective_params(&s, "file.print", OutputKind::Print, &p).unwrap();
    assert_eq!(job(&printed), rule(&Choice::default(), &Choice { mode: Some(json!("cmyk")), ..Default::default() }));
}

/// The value of the line `key` in a summary's Color Management group.
fn color_management<'a>(summary: &'a Value, key: &str) -> Option<&'a str> {
    let group = summary["groups"].as_array().unwrap().iter().find(|g| g["id"] == "colorManagement")?;
    group["lines"].as_array().unwrap().iter().find(|l| l["key"] == key)?["value"].as_str()
}

/// Pages sent as pictures lose the PDF standard, whatever makes the pictures. The Summary and the job both say so, exactly
/// then, and the job counts it among what its settings do.
#[test]
fn a_standard_lost_to_pictures_is_said() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 100, "height": 100})).unwrap();
    let mut lost = Vec::new();
    for standard in [Value::Null, json!("none"), json!("x1a"), json!("x4"), json!("a2b")] {
        for mode in ["unchanged", "gray", "rgb", "cmyk"] {
            for bitmap in [false, true] {
                let mut p = json!({"standard": standard, "colorMode": mode, "asBitmap": bitmap, "bitmapResolution": 72});
                let summary = s.execute("file.printSummary", &p);
                p["dryRun"] = json!(true);
                let job = s.execute("file.print", &p);
                let (Ok(summary), Ok(job)) = (&summary, &job) else {
                    assert!(summary.is_err() && job.is_err(), "{p}: {summary:?}, {job:?}");
                    continue;
                };
                let expected = (mode == "gray" || bitmap) && standard.as_str().is_some_and(|name| name != "none");
                for warnings in [&summary["warnings"], &job["warnings"], &job["settingWarnings"]] {
                    let times = warnings.as_array().unwrap().iter().filter(|w| *w == STANDARD_LOST).count();
                    assert_eq!(times, usize::from(expected), "{p}: {warnings}");
                }
                if expected {
                    lost.push((mode, bitmap));
                }
            }
        }
    }
    assert!(lost.contains(&("gray", false)) && lost.contains(&("unchanged", true)), "{lost:?}");
}

/// Every label, warning and refusal about conversion says what the file holds, whether the mode or `output` converts it:
/// the Summary, whose warnings are the job's, and the plan of a printed booklet, for every handling, mode and `output`,
/// stored and given.
#[test]
fn labels_and_warnings_say_what_the_file_holds() {
    let some = |values: &[Value]| -> Vec<Option<Value>> { std::iter::once(None).chain(values.iter().cloned().map(Some)).collect() };
    let sets = |modes: &[Option<Value>], handlings: &[Option<Value>], conversions: &[Option<Value>], destinations: &[Option<Value>]| -> Vec<Choice> {
        let beside =
            modes.iter().flat_map(|mode| handlings.iter().map(move |h| Choice { mode: mode.clone(), handling: h.clone(), ..Default::default() }));
        beside.flat_map(|c| c.with_outputs(conversions, destinations)).collect()
    };
    let press = json!(GENERIC_CMYK);
    let into = some(&[json!("destination")]);
    let stored = sets(&some(&[json!("gray"), json!("rgb"), json!("cmyk")]), &some(&[json!("printer")]), &into, &some(std::slice::from_ref(&press)));
    let given = sets(
        &some(&[Value::Null, json!("unchanged"), json!("gray"), json!("cmyk")]),
        &some(&[json!("app"), json!("printer")]),
        &some(&[json!("none"), json!("destination")]),
        &some(&[json!(""), press]),
    );
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for stored in &stored {
        let set = s.execute("document.outputSettings", &json!({"kind": "print", "settings": stored.json()}));
        assert_eq!(set.is_ok(), rule(&Choice::default(), stored).is_some(), "stored exactly when it prints: {stored:?}");
        if set.is_err() {
            continue;
        }
        for given in &given {
            let mut p = given.json();
            p["useDocumentSettings"] = json!(true);
            let what = format!("{given:?} over {stored:?}");
            let summary = s.execute("file.printSummary", &p);
            let expected = rule(stored, given);
            assert_eq!(summary.is_ok(), expected.is_some(), "{what}: {summary:?}");
            if let (Ok(summary), Some((mode, conversion, destination))) = (summary, expected) {
                let converted = conversion == "destination";
                let by_printer = member(&stored.handling, &given.handling) == "printer";
                let warned = |w: &str| summary["warnings"].as_array().unwrap().iter().any(|said| said == w);
                assert_eq!(warned(DOUBLE_CONVERSION), !by_printer && (converted || mode == "gray"), "{what}: {summary}");
                assert_eq!(warned(IDLE_DESTINATION), !converted && !destination.is_empty(), "{what}: {summary}");
                let handling = if by_printer { "Let Printer Determine Colors" } else { "Let DesignCraft Determine Colors" };
                assert_eq!(color_management(&summary, "colorHandling"), Some(handling), "{what}: {summary}");
                assert_eq!(color_management(&summary, "printerProfile").is_some(), converted && mode != "gray", "{what}: {summary}");
                assert_eq!(color_management(&summary, "pictures").is_some(), mode == "gray", "{what}: {summary}");
                let output = summary["groups"].as_array().unwrap().iter().find(|g| g["id"] == "output").unwrap();
                let unchanged = output["lines"][0]["value"] == "Composite Leave Unchanged";
                assert_eq!(unchanged, mode == "unchanged" && !converted, "{what}: {summary}");
            }
            // A booklet takes no mode that converts and no handling: it leaves the stored ones out.
            if given.mode.is_none() && given.handling.is_none() {
                p["print"] = json!(true);
                let own = |c: &Choice| Choice { handling: None, ..c.clone() };
                let converts = |mode: &str, conversion: &str| mode == "gray" || (mode == "unchanged" && conversion == "destination");
                let expected = rule(&own(stored), &own(given)).map(|(mode, conversion, _)| converts(&mode, &conversion));
                let plan = s.execute("file.bookletPlan", &p).ok();
                let warned = plan.map(|plan| plan["conflicts"].as_array().unwrap().iter().any(|c| c["message"] == DOUBLE_CONVERSION));
                assert_eq!(warned, expected, "a printed booklet with {what}");
            }
        }
    }
    // The job itself says it too.
    let output = json!({"conversion": "destination", "destination": GENERIC_CMYK});
    let job = s.execute("file.print", &json!({"output": output, "dryRun": true})).unwrap();
    assert!(job["warnings"].as_array().unwrap().iter().any(|w| w == DOUBLE_CONVERSION), "{job}");
}

/// A stored profile goes with the mode and the handling it was stored for, and `output.destination` doesn't stand in for it.
#[test]
fn a_stored_profile_goes_with_its_mode() {
    let press = json!({"colorMode": "cmyk", "colorManagement": {"profile": GENERIC_CMYK, "preserveCmyk": true}});
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": press})).unwrap();
    for (mut given, expected) in [
        (json!({}), Some(("cmyk", "preserveNumbers", GENERIC_CMYK))),
        (json!({"colorMode": "cmyk"}), Some(("cmyk", "preserveNumbers", GENERIC_CMYK))),
        (json!({"colorMode": "rgb"}), Some(("rgb", "destination", SRGB))),
        (json!({"grayscale": true}), Some(("gray", "", ""))),
        (json!({"colorManagement": {"handling": "printer"}}), Some(("cmyk", "destination", DOCUMENT_CMYK))),
        (json!({"output": {"conversion": "destination"}}), Some(("unchanged", "destination", ""))),
        (json!({"output": {"destination": GENERIC_CMYK}}), None),
        (json!({"colorManagement": {"profile": SRGB}}), None),
    ] {
        given["useDocumentSettings"] = json!(true);
        let printed = effective_params(&s, "file.print", OutputKind::Print, &given).ok().and_then(|p| job(&p));
        let expected = expected.map(|(mode, conversion, destination)| (mode.to_owned(), conversion.to_owned(), destination.to_owned()));
        assert_eq!(printed, expected, "{given}");
    }
    let refusal = s.execute("file.bookletPlan", &json!({"print": true, "colorMode": "rgb"})).unwrap_err().to_string();
    assert!(refusal.contains("booklets"), "a mode given to the booklet itself: {refusal}");
}

/// Stored settings printing refuses stop a booklet only where it uses them: the others it leaves out, and says so.
#[test]
fn a_booklet_leaves_out_stored_settings_that_only_printing_refuses() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4})).unwrap();
    for (settings, names, booklet, printed_booklet) in [
        (json!({"standard": "a2b", "colorManagement": {"handling": "printer"}}), "`standard`", true, true),
        (json!({"standard": "x1a", "colorManagement": {"handling": "printer"}, "marks": true}), "`colorManagement`", true, true),
        (json!({"duplex": "sideways"}), "`duplex`", true, false),
    ] {
        let stored = designcraft_doc::OutputParams(settings.as_object().unwrap().clone());
        s.edit(|d, _| {
            d.settings.output.set(OutputKind::Print, Some(stored));
            Ok(())
        })
        .unwrap();
        assert!(s.execute("file.printSummary", &json!({"useDocumentSettings": true})).is_err(), "{settings}");
        for (print, plans) in [(false, booklet), (true, printed_booklet)] {
            let plan = s.execute("file.bookletPlan", &json!({"useDocumentSettings": true, "print": print}));
            assert_eq!(plan.is_ok(), plans, "{settings}, print {print}: {plan:?}");
            let Ok(plan) = plan else { continue };
            let left_out = |c: &Value| c["code"] == "optionIgnored" && c["message"].as_str().unwrap().contains(names);
            assert!(plan["conflicts"].as_array().unwrap().iter().any(left_out), "{settings}, print {print}: {plan}");
        }
    }
}

/// `output` is checked as given, not as the mode rewrites it: what can't print can't be stored either.
#[test]
fn a_converting_mode_hides_no_bad_output() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for (output, says) in [
        (json!("sRGB"), "bad `output`"),
        (json!({"destination": "No Such Profile"}), "No Such Profile"),
        (json!({"conversion": "sideways"}), "output.conversion"),
        (json!({"trapped": true}), "trapped"),
        (json!({"conversion": "destination"}), "`colorMode` `rgb`"),
    ] {
        let settings = json!({"colorMode": "rgb", "output": output});
        let stored = s.execute("document.outputSettings", &json!({"kind": "print", "settings": settings})).unwrap_err().to_string();
        let mut dry = settings.clone();
        dry["dryRun"] = json!(true);
        let printed = s.execute("file.print", &dry).unwrap_err().to_string();
        assert!(stored.contains(says) && printed.contains(says), "{settings}: {stored} / {printed}");
    }
}
