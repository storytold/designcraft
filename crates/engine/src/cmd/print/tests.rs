//! `file.print` up to the spooler boundary.

use serde_json::{Value, json};

use super::run::{print_with, print_with_backend};
use crate::{Result, Session};

#[test]
fn print_builds_the_spool_command() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4})).unwrap();
    let r = s.execute("file.print", &json!({"printer": "Office", "copies": 2, "pages": "2-3", "dryRun": true})).unwrap();
    assert_eq!(r["pages"], 2);
    assert_eq!(r["submissions"], json!([]));
    let command: Vec<&str> = r["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    if craft_print::backend() == Some(craft_print::Backend::Cups) {
        assert_eq!(&command[..5], ["lp", "-d", "Office", "-n", "2"]);
        assert!(command.contains(&"print-scaling=auto-fit"));
        assert!(!command.iter().any(|a| a.starts_with("sides=")));
    } else {
        assert_eq!(
            command,
            ["xps-print", "printer=Office", "copies=2", "collate=true", "duplex=(queue default)", "scaling=shrink-to-fit", "color=(driver default)"]
        );
    }
    assert!(r["bytes"].as_u64().unwrap() > 500);
    assert!(s.execute("file.print", &json!({"pages": "9", "dryRun": true})).is_err());
    assert!(s.execute("file.printers", &json!({})).unwrap()["printers"].is_array());
}

#[test]
fn print_forwards_job_options_and_driver_options() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4})).unwrap();
    let params = json!({
        "printer": "Press",
        "copies": 3,
        "collate": false,
        "duplex": "shortEdge",
        "scaling": "exact",
        "grayscale": true,
        "marks": {"crop": true, "bleed": false, "pageInfo": true, "weight": 0.5, "offset": 8.0},
        "bleed": true
    });
    let r = print_with(&mut s, &params, |pdf, job| {
        assert!(pdf.starts_with(b"%PDF-"));
        assert_eq!(job.printer.as_deref(), Some("Press"));
        assert_eq!(job.copies, 3);
        assert!(!job.collate);
        assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge));
        assert_eq!(job.scaling, craft_print::Scaling::Exact);
        assert!(job.grayscale);
        assert!(job.options.is_empty());
        Ok("ok".into())
    })
    .unwrap();
    let command: Vec<&str> = r["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    if craft_print::backend() == Some(craft_print::Backend::Cups) {
        assert!(command.contains(&"collate=false"));
        assert!(command.contains(&"sides=two-sided-short-edge"));
        assert!(command.contains(&"fit-to-page=false"));
        assert!(command.contains(&"print-color-mode=monochrome"));
    } else {
        assert!(command.contains(&"collate=false"));
        assert!(command.contains(&"duplex=short-edge"));
        assert!(command.contains(&"scaling=exact"));
        assert!(command.contains(&"color=grayscale"));
    }

    // CUPS PPD options forward through `job.options` into `lp_args` on CUPS backends.
    let cups_params = json!({
        "printer": "Press",
        "driverOptions": {"InputSlot": "Tray2", "MediaType": "Glossy"}
    });
    let mut captured_lp = Vec::new();
    print_with_backend(&mut s, &cups_params, Some(craft_print::Backend::Cups), |_pdf, job| {
        assert_eq!(job.options, vec![("InputSlot".to_string(), "Tray2".to_string()), ("MediaType".to_string(), "Glossy".to_string())]);
        captured_lp = craft_print::lp_args(job);
        Ok("ok".into())
    })
    .unwrap();
    assert!(captured_lp.iter().any(|a| a == "InputSlot=Tray2"));
    assert!(captured_lp.iter().any(|a| a == "MediaType=Glossy"));
}

#[test]
fn print_refuses_driver_options_on_non_cups_backends() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let with_ppd = json!({"printer": "Office", "driverOptions": {"InputSlot": "Tray2"}});
    for backend in [Some(craft_print::Backend::WindowsPdf), None] {
        let err = print_with_backend(&mut s, &with_ppd, backend, |_, _| panic!("non-CUPS backend must refuse driverOptions before submission"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("CUPS"), "expected explicit CUPS-only error, got: {err}");

        // Ordinary jobs (omitted or empty `driverOptions`) remain accepted.
        for ordinary in [
            json!({"printer": "Office", "copies": 2, "collate": false, "duplex": "longEdge", "scaling": "exact", "grayscale": true}),
            json!({"printer": "Office", "driverOptions": {}}),
        ] {
            let r = print_with_backend(&mut s, &ordinary, backend, |_pdf, job| {
                assert!(job.options.is_empty());
                Ok("ok".into())
            })
            .unwrap();
            assert_eq!(r["pages"], 2);
        }
    }
}

#[test]
fn print_filters_sequence_and_reverses_page_order() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
    // Give each page a distinct size so the emitted PDF MediaBox order proves the sequence.
    s.edit(|d, _| {
        for (i, height) in [200.0, 300.0, 400.0, 500.0].into_iter().enumerate() {
            std::sync::Arc::make_mut(&mut d.spreads[i]).pages[0].height = height;
        }
        Ok(Value::Null)
    })
    .unwrap();
    let mut heights = Vec::new();
    let r = print_with(&mut s, &json!({"sequence": "even", "reverseOrder": true}), |pdf, _| {
        heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
        Ok("ok".into())
    })
    .unwrap();
    assert_eq!(r["pages"], 2);
    assert_eq!(heights, [500, 300], "even pages (2, 4) reversed to [4, 2]");

    heights.clear();
    let r = print_with(&mut s, &json!({"pages": "1-3", "sequence": "odd"}), |pdf, _| {
        heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
        Ok("ok".into())
    })
    .unwrap();
    assert_eq!(r["pages"], 2);
    assert_eq!(heights, [200, 400], "odd pages in 1-3 are [1, 3]");
}

#[test]
fn print_rejects_invalid_options_before_spooling() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let too_long = "a".repeat(65);
    for bad_params in [
        json!({"duplex": "flip"}),
        json!({"duplex": 1}),
        json!({"scaling": "stretch"}),
        json!({"collate": "yes"}),
        json!({"grayscale": 1}),
        json!({"sequence": "prime"}),
        json!({"sequence": "even"}),
        json!({"reverseOrder": "true"}),
        json!({"driverOptions": ["Tray1"]}),
        json!({"driverOptions": {"InputSlot": 2}}),
        json!({"driverOptions": {"bad key": "Tray1"}}),
        json!({"driverOptions": {"": "Tray1"}}),
        json!({"driverOptions": {"InputSlot": ""}}),
        json!({"driverOptions": {"AP_D_InputSlot": ""}}),
        json!({"driverOptions": {"InputSlot": too_long}}),
        json!({"driverOptions": {"InputSlot": "Tray=1"}}),
        json!({"driverOptions": {"Duplex": "DuplexNoTumble"}}),
        json!({"driverOptions": {"pagesize": "A4"}}),
        json!({"driverOptions": {"media": "A4"}}),
        json!({"driverOptions": {"InputSlot": "Tray1", "inputslot": "Tray2"}}),
    ] {
        let res =
            print_with_backend(&mut s, &bad_params, Some(craft_print::Backend::Cups), |_, _| panic!("invalid params must not spool: {bad_params}"));
        assert!(res.is_err(), "expected error for {bad_params}");
    }
    assert!(s.execute("file.printerOptions", &json!({})).is_err());
    assert!(s.execute("file.printerOptions", &json!({"printer": "  "})).is_err());
    let opts = s.execute("file.printerOptions", &json!({"printer": "NoSuchPrinter_Test"})).unwrap();
    assert_eq!(opts["printer"], "NoSuchPrinter_Test");
    assert!(opts["options"].is_array());
}

#[test]
fn print_submits_the_selected_export_and_reports_refusal() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4})).unwrap();
    // A fixed creation date: both exports would otherwise take the clock's second.
    let params = json!({"printer": "Office (east)", "copies": 2, "collate": false, "duplex": "shortEdge",
        "pages": "2-3", "marks": true, "bleed": true, "created": 1_700_000_000});
    let expected = crate::cmd::export::pdf_export(&s, &params).unwrap().bytes;
    let r = print_with(&mut s, &params, |pdf, job| {
        // The production export options and full bytes reach the shared spooler boundary.
        assert_eq!(pdf, expected);
        assert!(pdf.starts_with(b"%PDF-"));
        assert_eq!(job.printer.as_deref(), Some("Office (east)"));
        assert_eq!(job.copies, 2);
        assert!(!job.collate);
        assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge));
        assert!(!job.grayscale);
        assert_eq!(job.scaling, craft_print::Scaling::ShrinkToFit);
        assert!(!job.title.is_empty());
        Ok("request id is Office-1".into())
    })
    .unwrap();
    assert_eq!(r["pages"], 2);
    assert_eq!(r["submissions"].as_array().unwrap().len(), 1);
    assert_eq!(r["submissions"][0]["receipt"], "request id is Office-1");
    let refusal = print_with(&mut s, &params, |_, _| Err(craft_print::Error::Spool("printer offline".into()))).unwrap_err();
    assert!(refusal.to_string().contains("printer offline"));
    print_with(&mut s, &json!({"dryRun": true}), |_, _| panic!("dry runs must not spool")).unwrap();
    assert!(print_with(&mut s, &json!({"pages": "9"}), |_, _| panic!("invalid ranges must not spool")).is_err());
    assert!(print_with(&mut s, &json!({"created": "today"}), |_, _| panic!("an invalid date must not spool")).is_err());
    assert!(print_with(&mut s, &json!({"duplex": "both"}), |_, _| panic!("an invalid duplex mode must not spool")).is_err());
    assert!(print_with(&mut s, &json!({"grayscale": "yes"}), |_, _| panic!("an invalid color mode must not spool")).is_err());
}

#[test]
fn grayscale_spools_neutral_art_and_keeps_the_driver_hint() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 1})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [10, 10, 160, 100]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    for grayscale in [false, true] {
        print_with(&mut s, &json!({"grayscale": grayscale}), |pdf, job| {
            assert_eq!(job.grayscale, grayscale);
            assert_eq!(designcraft_render::pdf_page_sizes(pdf).unwrap(), [(180.0, 120.0)]);
            let page = designcraft_render::render_pdf_page_checked(pdf, 0, 200).unwrap();
            let art = page.data().iter().filter(|p| p.a == 255 && p.r < 220);
            assert!(art.clone().count() > 400, "the printed swatch is visible");
            assert_eq!(art.clone().all(|p| p.r == p.g && p.g == p.b), grayscale);
            Ok("request id is Office-1".into())
        })
        .unwrap();
    }
}

/// File › Print spools the PDF that File › Export PDF writes with the same settings: soft
/// effects as images, CMYK print color, the same warnings.
#[test]
fn print_spools_what_export_pdf_writes() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": 8, "size": 6})).unwrap();
    let params = json!({"standard": "x4", "created": 1_700_000_000});
    let exported = s.execute("file.exportPdf", &params).unwrap();
    let mut printed = Vec::new();
    let r = print_with(&mut s, &params, |pdf, _| {
        printed = pdf.to_vec();
        Ok("request id is Office-1".into())
    })
    .unwrap();
    assert_eq!(r["warnings"], exported["warnings"]);
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("soft effects")), "{r}");
    let exported = crate::cmd::file::base64_decode(exported["base64"].as_str().unwrap());
    assert!(printed == exported, "File › Print spools Export PDF's bytes");
}

#[cfg(windows)]
#[test]
fn driver_properties_are_used_once_and_only_for_the_chosen_queue() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    // A DEVMODE header with a fixed size and no vendor data. The test stops at the spooler boundary.
    let mut bytes = vec![0; 220];
    bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
    let dev_mode = craft_print::rgb::DevMode::from_bytes(bytes).unwrap();
    let settings = craft_print::DriverSettings::new("Office", dev_mode);
    let chosen = json!({"printer": "Office", "pages": "2"});
    s.stage_print_driver_settings(Some(settings.clone()));
    // The responsive print worker owns a document snapshot, while the UI clears its slot.
    let mut worker = Session::new();
    worker.add_document(s.doc().unwrap().clone());
    s.stage_print_driver_settings(None);
    let printed = print_with(&mut worker, &chosen, |_, job| {
        assert_eq!(job.driver_settings.as_ref(), Some(&settings));
        Ok(String::new())
    })
    .unwrap();
    assert_eq!(printed["pages"], 1);
    print_with(&mut worker, &chosen, |_, job| {
        assert!(job.driver_settings.is_none(), "a second command must not inherit the first job's settings");
        Ok(String::new())
    })
    .unwrap();

    s.stage_print_driver_settings(Some(settings.clone()));
    print_with(&mut s, &json!({"printer": "Other office"}), |_, job| {
        assert!(job.driver_settings.is_none(), "the settings belong to another queue");
        Ok(String::new())
    })
    .unwrap();

    s.stage_print_driver_settings(Some(settings));
    assert!(print_with(&mut s, &json!({"duplex": "bad"}), |_, _| panic!("the invalid job must not spool")).is_err());
    assert!(s.doc().unwrap().staged_print_driver_settings.0.is_none(), "even an early refusal consumes the staged settings");
}

#[test]
fn print_paper_key_needs_a_named_cups_queue_that_offers_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    // A paper key is only for a CUPS queue, and the queue must be named.
    let not_cups = print_with_backend(&mut s, &json!({"printer": "Office", "media": "A4"}), None, |_, _| {
        panic!("a paper key must not spool on a non-CUPS backend")
    });
    assert!(not_cups.is_err());
    for params in [json!({"media": "A4"}), json!({"printer": "NoSuchPrinter_Test", "media": ""})] {
        let res = print_with_backend(&mut s, &params, Some(craft_print::Backend::Cups), |_, _| {
            panic!("a paper key without a named queue must not spool: {params}")
        });
        assert!(res.is_err(), "expected error for {params}");
    }
    #[cfg(unix)]
    {
        // The queue has to advertise the key: this name is not a queue, so it advertises none.
        assert!(s.execute("file.printerMedia", &json!({})).is_err());
        let sizes = s.execute("file.printerMedia", &json!({"printer": "NoSuchPrinter_Test"})).unwrap();
        assert!(sizes["sizes"].is_array());
        let res = print_with_backend(&mut s, &json!({"printer": "NoSuchPrinter_Test", "media": "A4"}), Some(craft_print::Backend::Cups), |_, _| {
            panic!("a paper the queue does not advertise must not spool")
        });
        assert!(res.is_err());
    }
}

#[test]
fn print_layouts_together_or_as_a_job_each() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false, "title": "Mag"})).unwrap();
    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    let mut sent = Vec::new();
    let r = print_with(&mut s, &json!({"layouts": ["Wide"]}), |pdf, job| {
        sent.push((designcraft_render::pdf_page_count(pdf), job.title.clone()));
        Ok(String::new())
    })
    .unwrap();
    assert_eq!(r["pages"], 2);
    assert_eq!(sent, [(Some(2), "Mag".to_string())]);
    sent.clear();
    let r = print_with(&mut s, &json!({"layouts": [], "separateJobs": true}), |pdf, job| {
        sent.push((designcraft_render::pdf_page_count(pdf), job.title.clone()));
        Ok(String::new())
    })
    .unwrap();
    assert_eq!(r["jobs"], json!(["Mag - Layout 1", "Mag - Wide"]));
    assert_eq!(sent, [(Some(2), "Mag - Layout 1".to_string()), (Some(2), "Mag - Wide".to_string())]);
    let mut calls = 0;
    let partial = print_with(&mut s, &json!({"layouts": [], "separateJobs": true}), |_, _| {
        calls += 1;
        if calls == 1 { Ok("job-1".into()) } else { Err(craft_print::Error::Spool("driver disconnected".into())) }
    })
    .unwrap_err();
    assert!(partial.to_string().contains("acknowledged 1 of 2 jobs"));
    assert!(partial.to_string().contains("driver disconnected"));
    assert!(print_with(&mut s, &json!({"layouts": ["Nope"]}), |_, _| panic!("unknown layouts must not spool")).is_err());
    assert!(print_with(&mut s, &json!({"layouts": "Wide"}), |_, _| panic!("bad layouts must not spool")).is_err());
}

/// Pages on hidden spreads aren't printed, a layout of nothing else sends no job, and a print of nothing else is refused.
#[test]
fn pages_on_hidden_spreads_are_not_printed() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false, "title": "Mag"})).unwrap();
    let hide = |s: &mut Session, pages: &[usize]| s.execute("layout.spreadVisibility", &json!({"pages": pages, "hidden": true})).unwrap();
    hide(&mut s, &[2]);
    let print = |s: &mut Session, p: Value| {
        let mut sent = Vec::new();
        let r = print_with(s, &p, |pdf, job| {
            sent.push((designcraft_render::pdf_page_count(pdf), job.title.clone()));
            Ok(String::new())
        });
        (r, sent)
    };
    for (p, pages, skipped) in [
        (json!({}), 2, json!(1)),
        (json!({"pages": "2-3"}), 1, json!(1)),
        (json!({"pages": "1"}), 1, Value::Null),
        (json!({"reverseOrder": true}), 2, json!(1)),
    ] {
        let (r, sent) = print(&mut s, p.clone());
        let r = r.unwrap();
        assert_eq!((&r["pages"], &r["skippedHidden"]), (&json!(pages), &skipped), "{p}");
        assert_eq!(sent, [(Some(pages), "Mag".to_string())], "{p}");
    }
    let (r, sent) = print(&mut s, json!({"pages": "2"}));
    assert!(r.unwrap_err().to_string().contains("hidden spread") && sent.is_empty());

    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    s.execute("layout.spreadVisibility", &json!({"pages": [2, 5], "hidden": false})).unwrap();
    hide(&mut s, &[4, 5, 6]);
    let (r, sent) = print(&mut s, json!({"layouts": [], "separateJobs": true}));
    assert_eq!(r.unwrap()["skippedHidden"], 3);
    assert_eq!(sent, [(Some(3), "Mag - Layout 1".to_string())]);
}

#[test]
fn print_spreads_rejects_odd_even_sequence_and_counts_sheets() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
    // Give each spread a distinct height so the emitted PDF proves both sheet count and spread order.
    s.edit(|d, _| {
        for (i, height) in [200.0, 300.0, 400.0].into_iter().enumerate() {
            for page in &mut std::sync::Arc::make_mut(&mut d.spreads[i]).pages {
                page.height = height;
            }
        }
        Ok(Value::Null)
    })
    .unwrap();

    for seq in ["odd", "even"] {
        let err = print_with(&mut s, &json!({"spreads": true, "sequence": seq}), |_, _| panic!("odd/even sequence with spreads must not spool"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("spreads") && err.contains("sequence"), "expected spreads+sequence error, got: {err}");
    }

    let mut heights = Vec::new();
    let r = print_with(&mut s, &json!({"spreads": true}), |pdf, _| {
        heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
        Ok("ok".into())
    })
    .unwrap();
    assert_eq!(r["pages"], 3, "4 facing pages print as 3 spreads");
    assert_eq!(heights, [200, 300, 400]);

    heights.clear();
    let r = print_with(&mut s, &json!({"pages": "2-3", "spreads": true}), |pdf, _| {
        heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
        Ok("ok".into())
    })
    .unwrap();
    assert_eq!(r["pages"], 1, "facing pages 2-3 print as 1 spread");
    assert_eq!(heights, [300]);

    heights.clear();
    let r = print_with(&mut s, &json!({"spreads": true, "reverseOrder": true}), |pdf, _| {
        heights = designcraft_render::pdf_page_sizes(pdf).unwrap().into_iter().map(|(_, h)| h.round() as i32).collect();
        Ok("ok".into())
    })
    .unwrap();
    assert_eq!(r["pages"], 3);
    assert_eq!(heights, [400, 300, 200], "reversed spreads keep spread order");
}

/// A page with a cyan box.
fn colored_page() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 180, "height": 120, "pages": 1})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [10, 10, 160, 50]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    s
}

/// `colorMode: "gray"` is the older `grayscale: true`, and each composite mode asks the driver for
/// colour while unchanged colours leave the queue's own choice alone.
#[test]
fn color_modes_print_their_pages_and_ask_the_driver() {
    let mut s = colored_page();
    let created = 1_700_000_000;
    let mut sent = |params: Value| {
        let mut pages = Vec::new();
        let mut request = None;
        let r = print_with(&mut s, &params, |pdf, job| {
            pages = pdf.to_vec();
            request = job.output_color();
            Ok("ok".into())
        })
        .unwrap();
        (pages, request, r)
    };
    let (gray, request, r) = sent(json!({"colorMode": "gray", "created": created}));
    assert_eq!(request, Some(craft_print::OutputColor::Monochrome));
    assert_eq!(r["colour"]["mode"], "gray");
    let page = designcraft_render::render_pdf_page_checked(&gray, 0, 200).unwrap();
    assert!(page.data().iter().all(|p| p.r == p.g && p.g == p.b));
    assert!(page.data().iter().filter(|p| p.a == 255 && p.r > 0 && p.r < 220).count() > 400, "the cyan box is there, in grey");
    let (old, request, _) = sent(json!({"grayscale": true, "created": created}));
    assert_eq!(request, Some(craft_print::OutputColor::Monochrome));
    let old = designcraft_render::render_pdf_page_checked(&old, 0, 200).unwrap();
    assert!(page.data().iter().map(|p| p.r).eq(old.data().iter().map(|p| p.r)), "both forms print the same page");

    let (unset, request, r) = sent(json!({"created": created}));
    assert_eq!((request, &r["colour"]["mode"], &r["colour"]["destination"]), (None, &json!("unchanged"), &Value::Null));
    assert!(unset == sent(json!({"colorMode": "unchanged", "created": created})).0);

    for (mode, destination) in [("rgb", designcraft_color::cms::SRGB), ("cmyk", designcraft_color::cms::GENERIC_CMYK)] {
        let params = json!({"colorMode": mode, "colorManagement": {"profile": destination}, "created": created});
        let (pdf, request, r) = sent(params);
        assert_eq!(request, Some(craft_print::OutputColor::Color), "{mode}");
        assert_eq!(r["colour"]["destination"], destination);
        assert_ne!(pdf, unset, "{mode} converts");
        let twice = r["warnings"].as_array().unwrap().iter().filter(|w| *w == super::color::DOUBLE_CONVERSION).count();
        assert_eq!(twice, 1, "the driver warning once: {r}");
    }
    let (_, _, r) = sent(json!({"colorMode": "cmyk", "colorManagement": {"handling": "printer"}}));
    assert!(!r["warnings"].as_array().unwrap().iter().any(|w| w == super::color::DOUBLE_CONVERSION), "{r}");
}

/// A refused colour setting sends nothing and leaves the document as it was.
#[test]
fn refused_colors_send_nothing() {
    let mut s = colored_page();
    let before = s.doc().unwrap().doc.clone();
    for (params, says) in [
        (json!({"colorMode": "inRipSeparations"}), "In-RIP separations aren't available"),
        (json!({"colorMode": "rgb", "grayscale": true}), "disagree"),
        (json!({"colorMode": "gray", "colorManagement": {"profile": "X"}}), "needs `colorMode` rgb or cmyk"),
        (json!({"colorMode": "rgb", "colorManagement": {"profile": designcraft_color::cms::GENERIC_CMYK}}), "is a CMYK profile"),
        (json!({"colorMode": "cmyk", "colorManagement": {"profile": designcraft_color::cms::SRGB}}), "isn't a CMYK profile"),
        (json!({"colorMode": "cmyk", "colorManagement": {"profile": "Nope"}}), "isn't a profile the colour settings know"),
        (json!({"colorMode": "cmyk", "standard": "a2b"}), "PDF/A"),
        (json!({"colorMode": "rgb", "standard": "x4"}), "PDF/X"),
        (json!({"colorMode": "cmyk", "colorManagement": {"intent": "perceptual"}}), "unknown `colorManagement.intent`"),
        (json!({"colorMode": "cmyk", "output": "sRGB"}), "bad `output`"),
    ] {
        let refusal = print_with(&mut s, &params, |_, _| panic!("{params} must not spool")).unwrap_err().to_string();
        assert!(refusal.contains(says), "{params}: {refusal}");
    }
    assert_eq!(s.doc().unwrap().doc, before);
}

/// Text As Black reaches text the PDF writer doesn't draw from the story itself: a table cell, a
/// footnote, and a frame whose soft shadow makes it an image. The art keeps its colour.
#[test]
fn text_as_black_prints_no_colored_text() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 400, "pages": 1})).unwrap();
    s.execute("swatch.create", &json!({"name": "Link", "color": "#0000ff"})).unwrap();
    let frame = |s: &mut Session, y: i32| {
        let r = s.execute("frame.create", &json!({"rect": [20, y, 380, y + 90], "content": "text", "text": "HHHHHHHH"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 8, "focus": 8})).unwrap();
        r["id"].clone()
    };
    frame(&mut s, 10);
    s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 1, "text": "HHHH"})).unwrap();
    frame(&mut s, 110);
    s.execute("footnote.insert", &json!({"text": "HHHH"})).unwrap();
    let shadowed = frame(&mut s, 210);
    s.execute("object.dropShadow", &json!({"ids": [shadowed], "on": true, "distance": 2, "size": 2})).unwrap();
    let art = s.execute("frame.create", &json!({"rect": [20, 320, 380, 380]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [art], "swatch": "C=15 M=100 Y=100 K=0"})).unwrap();
    s.edit(|d, _| {
        for style in &mut d.styles_mut().paragraph {
            style.chars.fill = Some("Link".into());
        }
        Ok(Value::Null)
    })
    .unwrap();
    for mode in ["unchanged", "rgb", "cmyk"] {
        // Blue pixels in each frame's band and red ones in the art, and the dark ones drawn in each band: an undrawn page
        // reads as black too, so only opaque pixels count.
        let mut colored = |black: bool| {
            let (mut seen, mut dark) = ([0usize; 4], [0usize; 4]);
            print_with(&mut s, &json!({"colorMode": mode, "textAsBlack": black}), |pdf, _| {
                let page = designcraft_render::render_pdf_page_checked(pdf, 0, 800).unwrap();
                let width = usize::from(page.width());
                for (i, p) in page.data().iter().enumerate() {
                    let band = [100, 200, 310].iter().filter(|y| i / width >= **y * 2).count();
                    let (r, b) = (i32::from(p.r), i32::from(p.b));
                    seen[band] += usize::from(if band == 3 { r - b > 60 } else { b - r > 60 });
                    dark[band] += usize::from(p.a > 200 && p.r.max(p.g).max(p.b) < 60);
                }
                Ok("ok".into())
            })
            .unwrap();
            (seen, dark)
        };
        let ((plain, plain_dark), (black, black_dark)) = (colored(false), colored(true));
        assert!(plain.iter().all(|n| *n > 0), "{mode}: every frame shows its colour: {plain:?}");
        assert_eq!(black[..3], [0, 0, 0], "{mode}: no text is blue");
        assert!((0..3).all(|band| black_dark[band] > plain_dark[band]), "{mode}: the text is drawn, in black: {plain_dark:?} {black_dark:?}");
        assert_eq!(black[3], plain[3], "{mode}: the art stays");
    }
}

/// The colour `p`'s job prints the middle of the cyan box in.
fn printed_box(s: &mut Session, p: &Value) -> [u8; 3] {
    let mut color = [0; 3];
    print_with(s, p, |pdf, _| {
        let page = designcraft_render::render_pdf_page_checked(pdf, 0, 180).unwrap();
        let px = page.data()[30 * usize::from(page.width()) + 80];
        assert_eq!(px.a, 255, "the box is drawn there: an undrawn page reads as black");
        color = [px.r, px.g, px.b];
        Ok("ok".into())
    })
    .unwrap();
    color
}

/// Preserve RGB Numbers in Composite RGB sends a document's own RGB numbers; without it they convert into sRGB.
#[test]
fn preserved_rgb_numbers_print_as_they_are() {
    let mut s = colored_page();
    s.execute("swatch.create", &json!({"name": "Leaf", "color": "#33cc66"})).unwrap();
    s.edit(|d, _| {
        d.color_profiles.rgb = Some(designcraft_color::cms::DocProfile { name: designcraft_color::cms::ADOBE_RGB.into(), asset: None });
        for spread in &mut d.spreads {
            for item in &mut std::sync::Arc::make_mut(spread).items {
                std::sync::Arc::make_mut(item).fill = designcraft_doc::Fill::swatch("Leaf");
            }
        }
        Ok(Value::Null)
    })
    .unwrap();
    let kept = printed_box(&mut s, &json!({"colorMode": "rgb", "colorManagement": {"preserveRgb": true}}));
    let converted = printed_box(&mut s, &json!({"colorMode": "rgb"}));
    let off = |c: [u8; 3]| c.iter().zip([0x33, 0xcc, 0x66]).map(|(a, b): (&u8, u8)| a.abs_diff(b)).max().unwrap();
    assert!(off(kept) <= 2, "the swatch's numbers: {kept:?}");
    assert!(off(converted) > 8, "converted from Adobe RGB: {converted:?}");
}

/// Text As Black is black wherever the pages end up as RGB or grey. Pages rendered as pictures show why it isn't K alone,
/// which the renderer draws as a dark grey. How dark [Black] is where DesignCraft converts the colours itself isn't checked.
#[test]
fn text_as_black_is_black_in_rgb_and_gray_pages() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 100, "pages": 1})).unwrap();
    s.execute("frame.create", &json!({"rect": [10, 10, 190, 90], "content": "text", "text": "HHHHHHHH"})).unwrap();
    let mut darkest = |mut p: Value, black: bool| {
        p["textAsBlack"] = json!(black);
        let mut darkest = u8::MAX;
        print_with(&mut s, &p, |pdf, _| {
            let page = designcraft_render::render_pdf_page_checked(pdf, 0, 1600).unwrap();
            // On white paper: the page is drawn on nothing, which reads as black.
            darkest = page.data().iter().map(|px| px.r.max(px.g).max(px.b).saturating_add(255 - px.a)).min().unwrap();
            Ok("ok".into())
        })
        .unwrap();
        darkest
    };
    for p in [
        json!({"asBitmap": true}),
        json!({"asBitmap": true, "colorMode": "gray"}),
        json!({"colorMode": "gray"}),
        // Rendered from a file whose own colours are CMYK.
        json!({"asBitmap": true, "output": {"conversion": "destination"}}),
        json!({"asBitmap": true, "standard": "x1a"}),
        json!({"colorMode": "gray", "standard": "x1a"}),
    ] {
        let (ink, black) = (darkest(p.clone(), false), darkest(p.clone(), true));
        assert!(black < 8 && ink > black + 8, "{p}: [Black] prints {ink}, Text As Black {black}");
    }
    for p in [json!({"colorMode": "rgb"}), json!({"output": {"conversion": "destination", "destination": designcraft_color::cms::SRGB}})] {
        let black = darkest(p.clone(), true);
        assert!(black < 8, "{p}: Text As Black prints {black}");
    }
}

/// What a sent file holds: the operands of the first page's RGB and CMYK fills, in any colour space of three or four
/// components, and the colour spaces of the file's pictures, with whether all their pixels are neutral.
struct Held {
    rgb: Vec<Vec<f32>>,
    cmyk: Vec<Vec<f32>>,
    pictures: Vec<String>,
    neutral: bool,
}

fn held(pdf: &[u8]) -> Held {
    use hayro_syntax::object::Name;
    let pdf = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
    let content = pdf.pages()[0].page_stream().unwrap().to_vec();
    let text = String::from_utf8_lossy(&content);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut held = Held { rgb: Vec::new(), cmyk: Vec::new(), pictures: Vec::new(), neutral: true };
    for (at, _) in tokens.iter().enumerate().filter(|(_, t)| matches!(**t, "rg" | "k" | "sc" | "scn")) {
        let mut color: Vec<f32> = tokens[..at].iter().rev().map_while(|t| t.parse().ok()).collect();
        color.reverse();
        match color.len() {
            3 => held.rgb.push(color),
            4 => held.cmyk.push(color),
            _ => {}
        }
    }
    let streams = pdf.objects().into_iter().filter_map(|o| o.into_stream());
    for image in streams.filter(|s| s.dict().get::<Name<'_>>(b"Subtype").is_some_and(|n| n.as_str() == "Image")) {
        held.pictures.extend(image.dict().get::<Name<'_>>(b"ColorSpace").map(|n| n.as_str().to_owned()));
        held.neutral &= image.decoded().unwrap().as_chunks::<3>().0.iter().all(|[r, g, b]| r == g && g == b);
    }
    held
}

/// Whether one of `fills` is the colour `of`, to within `off` in each component.
fn holds(fills: &[Vec<f32>], of: &[f32], off: f32) -> bool {
    fills.iter().any(|fill| fill.iter().zip(of).all(|(a, b)| (a - b).abs() <= off))
}

/// The jobs of [`a_job_says_what_its_file_holds`]: the document's RGB and CMYK spaces, a CMYK profile that is not its own, and
/// `standard`, `output`, `colorMode` and `asBitmap`.
type SentCase = (&'static str, &'static str, &'static str, &'static str, Value, &'static str, bool);

fn sent_combinations() -> Vec<SentCase> {
    use designcraft_color::cms::{ADOBE_RGB, COATED_FOGRA39, GENERIC_CMYK, SRGB};
    let into = |conversion: &str, destination: &str| json!({"conversion": conversion, "destination": destination});
    // Every combination in a document of the default spaces; without pictures in one whose RGB and CMYK are others.
    let mut combinations = Vec::new();
    for (own_rgb, own_cmyk, other, modes, bitmaps) in [
        (SRGB, COATED_FOGRA39, GENERIC_CMYK, &["unchanged", "gray", "rgb", "cmyk"][..], &[false, true][..]),
        (ADOBE_RGB, GENERIC_CMYK, COATED_FOGRA39, &["unchanged", "rgb", "cmyk"][..], &[false][..]),
    ] {
        let outputs =
            [Value::Null, into("destination", SRGB), into("preserveNumbers", SRGB), into("destination", other), into("preserveNumbers", other)];
        for standard in ["none", "x4", "x1a", "a2b"] {
            for output in &outputs {
                for &mode in modes {
                    combinations.extend(bitmaps.iter().map(|&bitmap| (own_rgb, own_cmyk, other, standard, output.clone(), mode, bitmap)));
                }
            }
        }
    }
    combinations
}

/// The job's result, the Summary and the refusal to leave the colours to the printer, against `sent`.
fn check_said(s: &mut Session, p: &Value, job: &Value, sent: &super::color::SentColors, what: &str) {
    use super::color::{DOUBLE_CONVERSION, PageColors, Pictures};
    let said = &job["colour"];
    let summary = s.execute("file.printSummary", p).unwrap();
    let group = |id: &str| summary["groups"].as_array().unwrap().iter().find(|g| g["id"] == id).map_or(json!([]), |g| g["lines"].clone());
    let line = |id: &str, key: &str| group(id).as_array().unwrap().iter().find(|l| l["key"] == key).map(|l| l["value"].clone());
    let profile = Some(said["destination"].clone()).filter(|v| sent.pictures.is_none() && !v.is_null());
    assert_eq!(line("colorManagement", "printerProfile"), profile, "{what}: {summary}");
    let pictures = sent.pictures.map(|p| json!(if p == Pictures::Gray { "Gray pictures" } else { "RGB pictures" }));
    assert_eq!(line("colorManagement", "pictures"), pictures, "{what}: {summary}");
    assert_eq!(line("colorManagement", "preserveNumbers"), sent.preserved.map(|kept| json!(kept)), "{what}: {summary}");
    assert_eq!(line("colorManagement", "colorHandling"), Some(json!("Let DesignCraft Determine Colors")), "{what}: {summary}");
    let as_it_is = sent.pictures.is_none() && sent.pages == PageColors::Document;
    assert_eq!(line("output", "colorMode") == Some(json!("Composite Leave Unchanged")), as_it_is, "{what}: {summary}");
    for told in [&summary["warnings"], &job["warnings"]] {
        assert_eq!(told.as_array().unwrap().iter().any(|w| w == DOUBLE_CONVERSION), sent.converted(), "{what}: {told}");
    }
    let mut by_printer = p.clone();
    by_printer["colorManagement"] = json!({"handling": "printer"});
    let left_to_printer = s.execute("file.printSummary", &by_printer);
    assert_eq!(left_to_printer.is_err(), sent.rules_printer_out(), "{what}: {left_to_printer:?}");
}

/// What a job says about its colours is what the file it sends holds: for every standard, conversion, colour mode and Print as
/// Bitmap, the fills and pictures of the sent PDF against [`super::color::SentColors`], and that against the job's result, the
/// Summary's lines and warnings, and whether the printer may be left to determine the colours.
#[test]
fn a_job_says_what_its_file_holds() {
    use super::color::{PageColors, Pictures, print_sent_colors};
    use designcraft_color::cms::{COATED_FOGRA39, Cms, ColorSettings, DocProfile, GENERIC_CMYK, Intent, SRGB};
    use designcraft_color::{Color, Swatch};
    // A colour every profile can print: how one it can't is brought in differs between a profile's table, which the file is
    // converted with, and the press model behind it, which `inks` asks.
    let (rgb, ink) = ([0.6, 0.4, 0.3], [0.6, 0.3, 0.1, 0.05]);
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 100, "height": 100, "pages": 1})).unwrap();
    s.edit(|d, _| {
        d.swatches.push(Swatch::color("Own RGB", Color::rgb(rgb[0], rgb[1], rgb[2])));
        d.swatches.push(Swatch::color("Own CMYK", Color::cmyk(ink[0], ink[1], ink[2], ink[3])));
        Ok(Value::Null)
    })
    .unwrap();
    for (x, swatch) in [(5, "Own RGB"), (55, "Own CMYK")] {
        let id = s.execute("frame.create", &json!({"rect": [x, 5, x + 40, 45]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": swatch})).unwrap();
    }
    s.execute("frame.create", &json!({"rect": [5, 55, 95, 95], "content": "text", "text": "HH"})).unwrap();
    let nearest = |fills: &[Vec<f32>], to: [f32; 4]| {
        fills.iter().map(|fill| fill.iter().zip(to).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)).fold(f32::INFINITY, f32::min)
    };
    let combinations = sent_combinations();
    let mut printed = 0;
    let mut spaces = (SRGB, COATED_FOGRA39);
    for (own_rgb, own_cmyk, other, standard, output, mode, bitmap) in combinations {
        if spaces != (own_rgb, own_cmyk) {
            spaces = (own_rgb, own_cmyk);
            s.edit(|d, _| {
                d.color_profiles.rgb = Some(DocProfile { name: own_rgb.into(), asset: None });
                d.color_profiles.cmyk = Some(DocProfile { name: own_cmyk.into(), asset: None });
                Ok(Value::Null)
            })
            .unwrap();
        }
        // The RGB box in the inks of a profile, with its numbers read in the space `from`.
        let inks = |profile: &str, from: &str| {
            let cms = Cms::new(&ColorSettings { rgb: from.into(), cmyk: profile.into(), ..Default::default() }).unwrap();
            cms.to_cmyk(&Color::rgb(rgb[0], rgb[1], rgb[2]), Intent::RelativeColorimetric)
        };
        let p = json!({"standard": standard, "output": output, "colorMode": mode, "asBitmap": bitmap, "bitmapResolution": 72});
        let mut file = Vec::new();
        let job = print_with(&mut s, &p, |pdf, _| {
            file = pdf.to_vec();
            Ok("ok".into())
        });
        let refused = match mode {
            "rgb" => !output.is_null() || matches!(standard, "x4" | "x1a"),
            "cmyk" => !output.is_null() || standard == "a2b" || bitmap,
            _ => false,
        };
        // PDF/X-1a names its CMYK in an ICC v2 profile, which the generic one isn't.
        let cmyk = if output["destination"] == other { other } else { own_cmyk };
        let refused = refused || (standard == "x1a" && cmyk == GENERIC_CMYK);
        assert_eq!(job.is_err(), refused, "{p}: {job:?}");
        let Ok(job) = job else { continue };
        printed += 1;

        // The function against the file.
        let (sent, held) = (print_sent_colors(&p), held(&file));
        let said = &job["colour"];
        let what = format!("{p}: {sent:?}, {} RGB and {:?} CMYK fills, pictures {:?}", held.rgb.len(), held.cmyk, held.pictures);
        match (sent.pictures, &sent.pages) {
            (Some(pictures), _) => {
                // Grey pages are written as RGB pictures of neutral pixels.
                let (neutral, id, profile) = match pictures {
                    Pictures::Gray => (true, "grayPictures", Value::Null),
                    Pictures::Rgb => (false, "rgbPictures", json!(SRGB)),
                    other => panic!("{what}: no job here is made from plates, {other:?}"),
                };
                assert!(held.rgb.is_empty() && held.cmyk.is_empty() && held.pictures == ["DeviceRGB"] && held.neutral == neutral, "{what}");
                assert_eq!((&said["writtenAs"], &said["destination"]), (&json!(id), &profile), "{what}");
            }
            (None, pages) => {
                assert!(held.pictures.is_empty(), "{what}");
                match pages {
                    PageColors::Document => {
                        assert!(holds(&held.rgb, &rgb, 0.01) && holds(&held.cmyk, &ink, 0.01), "{what}");
                        assert_eq!((&said["writtenAs"], &said["destination"]), (&json!("document"), &Value::Null), "{what}");
                    }
                    PageColors::Srgb => {
                        assert!(held.rgb.len() >= 2 && held.cmyk.is_empty(), "{what}");
                        assert_eq!(holds(&held.rgb, &rgb, 0.01), own_rgb == SRGB || sent.preserved == Some("RGB"), "{what}");
                        assert_eq!((&said["writtenAs"], &said["destination"]), (&json!("srgb"), &json!(SRGB)), "{what}");
                    }
                    PageColors::Cmyk(name) => {
                        let (into, not) = if name == other { (other, own_cmyk) } else { (own_cmyk, other) };
                        // PDF/X-1a without a conversion of its own reads the document's RGB numbers as sRGB.
                        let from = if name == designcraft_pdf::DOCUMENT_CMYK && mode != "cmyk" { SRGB } else { own_rgb };
                        assert!(held.rgb.is_empty() && held.cmyk.len() >= 2, "{what}");
                        let (expected, others) = (inks(into, from), inks(not, from));
                        let near = nearest(&held.cmyk, expected);
                        assert!(near < 0.03 && near < nearest(&held.cmyk, others), "{expected:?} of {into}, not {others:?}: {what}");
                        let kept = holds(&held.cmyk, &ink, 0.01);
                        assert_eq!(kept, into == own_cmyk || sent.preserved == Some("CMYK"), "{what}");
                        assert_eq!((&said["writtenAs"], &said["destination"]), (&json!("cmyk"), &json!(into)), "{what}");
                    }
                }
            }
        }

        check_said(&mut s, &p, &job, &sent, &what);
    }
    assert!(printed >= 80, "many combinations print: {printed}");
}

/// Without colour settings a job sends the file Export PDF writes with the same settings, byte for byte.
#[test]
fn a_plain_print_is_the_exported_file() {
    let mut s = colored_page();
    s.execute("frame.create", &json!({"rect": [10, 60, 160, 110], "content": "text", "text": "Plain"})).unwrap();
    s.edit(|d, _| {
        let mut gradient = designcraft_color::Gradient::default();
        gradient.stops[0].color = designcraft_color::Color::rgb(0.9, 0.2, 0.1);
        gradient.stops[0].midpoint = 0.3;
        for (name, value) in [
            ("Fade", designcraft_color::SwatchValue::Gradient { gradient }),
            (
                "Spot",
                designcraft_color::SwatchValue::Color {
                    color: designcraft_color::Color::cmyk(0.0, 0.5, 1.0, 0.0),
                    color_type: designcraft_color::swatch::ColorType::Spot,
                },
            ),
        ] {
            d.swatches.push(designcraft_color::Swatch { name: name.into(), value, locked: false, named: true, hidden: false });
        }
        Ok(Value::Null)
    })
    .unwrap();
    for (x, swatch) in [(20, "Fade"), (90, "Spot")] {
        let id = s.execute("frame.create", &json!({"rect": [x, 20, x + 50, 40]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": swatch})).unwrap();
    }
    for mut p in [json!({}), json!({"standard": "x4", "bleed": true}), json!({"marks": true, "output": {"conversion": "destination"}})] {
        p["created"] = json!(1_700_000_000);
        let exported = crate::cmd::file::base64_decode(s.execute("file.exportPdf", &p).unwrap()["base64"].as_str().unwrap());
        print_with(&mut s, &p, |pdf, _| {
            assert!(pdf == exported, "{p}");
            Ok("ok".into())
        })
        .unwrap();
    }
}

/// The PDF File › Print spools is missing the same text and has the same boxes as the one
/// File › Export PDF writes, so Print says so too: a dry run is how a script finds out.
#[test]
fn print_warns_about_what_the_pdf_leaves_out() {
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Print Glyph Helper", &['न', 'म']).unwrap());
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
    let text = "First line is visible.\nSecond paragraph does not fit: this sentence carries the legal notice and must not vanish from the PDF without a warning.";
    s.execute("frame.create", &json!({"rect": [20, 20, 280, 60], "content": "text", "text": text})).unwrap();
    s.execute("frame.create", &json!({"rect": [20, 100, 280, 180], "content": "text", "text": "Hello नमन"})).unwrap();
    let about = |r: &Value| -> Vec<String> { r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(str::to_owned)).collect() };

    let r = s.execute("file.print", &json!({"dryRun": true})).unwrap();
    let w = about(&r);
    assert!(w.iter().any(|w| w.contains("not in the export")), "overset text: {w:?}");
    assert!(w.iter().any(|w| w.contains("missing-glyph")), "missing glyphs: {w:?}");
    let exported = s.execute("file.exportPdf", &json!({})).unwrap();
    assert_eq!(about(&r), about(&exported), "Print and Export PDF agree");

    // The pages being printed are the ones reported on: page 2 holds neither frame.
    let r = s.execute("file.print", &json!({"dryRun": true, "pages": "2"})).unwrap();
    assert!(about(&r).is_empty(), "{r}");
}

/// `n` pages with one small frame each, every frame too small for its text.
fn pages_of_overset_frames(n: usize) -> Result<Session> {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 300, "height": 400, "pages": n, "facingPages": false, "margins": 0}))?;
    for page in 0..n {
        let text = "Hello and a long long text that surely does not fit in this tiny frame at all, so it is overset.";
        s.execute("frame.create", &json!({"spread": page, "rect": [10, 10, 120, 26], "content": "text", "text": text}))?;
    }
    Ok(s)
}

/// A document with thousands of overset frames must not return thousands of warnings: Print and
/// Export PDF list the same first 200 and then one line with the rest, and a document just
/// under the limit is listed whole.
#[test]
fn print_and_export_pdf_cap_the_warnings_alike() {
    let list = |r: &Value| -> Vec<String> { r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_owned()).collect() };
    let mut s = pages_of_overset_frames(250).unwrap();
    let printed = list(&s.execute("file.print", &json!({"dryRun": true})).unwrap());
    let exported = list(&s.execute("file.exportPdf", &json!({})).unwrap());
    assert_eq!(printed.len(), 201, "{:?}", &printed[195..]);
    assert_eq!(printed, exported);
    assert!(printed[..200].iter().all(|w| w.contains("not in the export")));
    assert_eq!(printed[200], "and 50 more warnings");
    // The lines kept are the first ones, in page order.
    assert!(printed[0].starts_with("page 1:") && printed[199].starts_with("page 200:"), "{:?}", (&printed[0], &printed[199]));

    let mut s = pages_of_overset_frames(200).unwrap();
    let printed = list(&s.execute("file.print", &json!({"dryRun": true})).unwrap());
    assert_eq!(printed.len(), 200);
    assert_eq!(printed, list(&s.execute("file.exportPdf", &json!({})).unwrap()));
    assert!(printed.iter().all(|w| w.contains("not in the export")), "no trailer under the cap");
}

/// A warning every job gives is listed once, where the first job put it.
#[test]
fn print_lists_a_warning_every_job_gives_once_in_first_seen_order() {
    let mut s = pages_of_overset_frames(3).unwrap();
    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    let id = s.execute("frame.create", &json!({"spread": 0, "rect": [150, 100, 250, 200]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": 8, "size": 6})).unwrap();
    let r = s.execute("file.print", &json!({"dryRun": true, "standard": "x4", "layouts": [], "separateJobs": true})).unwrap();
    assert_eq!(r["jobs"].as_array().unwrap().len(), 2, "{r}");
    let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert_eq!(w.iter().filter(|w| w.contains("soft effects")).count(), 1, "{w:?}");
    assert!(w[0].contains("soft effects"), "the first job's own warning comes first: {w:?}");
    let (first, second) = (w.iter().position(|w| w.starts_with("page 1:")), w.iter().position(|w| w.starts_with("page 4:")));
    assert!(first.is_some() && second.is_some() && first < second, "each job's lines, in job order: {w:?}");
}
