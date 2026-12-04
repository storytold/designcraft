//! File › Print: the pages go to a printer through the system print spooler (craft-print), as PDF.

use serde_json::{Value, json};

#[cfg(not(target_arch = "wasm32"))]
use super::str_param;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

#[cfg(not(target_arch = "wasm32"))]
mod grayscale;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.printers", "Printers", [], None, "{} → {printers: [names], default}", super::always, |_, _| Ok(printers())),
        #[cfg(unix)]
        cmd!(query "file.printerMedia", "Printer Paper Sizes", [], None, "{printer} → {sizes: [{key, label}], default}", super::always, |_, p| {
            let printer = str_param(p, "printer").ok_or_else(|| bad("file.printerMedia", "choose a printer"))?;
            let catalog = craft_print::cups::media_catalog(printer);
            Ok(json!({"sizes": catalog.sizes.iter().map(|size| json!({"key": size.key, "label": size.label})).collect::<Vec<_>>(), "default": catalog.default}))
        }),
        cmd!(
            noundo "file.print",
            "Print…",
            ["File"],
            Some("Cmd+P"),
            "{printer?, copies?: 1, collate?: true, duplex?: \"default\" | \"one-sided\" | \"long-edge\" | \"short-edge\", grayscale?: false (convert pages to Rec.709 gray and request monochrome), media?: a paper key from file.printerMedia for the selected CUPS queue, pages?: \"1-3,5\", layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), dryRun?: bool (export and preview submission without printing or grayscale conversion), …the PDF settings of file.exportPdf} → {printer, copies, pages, command, bytes, warnings, jobs, submissions: [{title, receipt}]}",
            has_doc,
            print
        ),
    ]
}

fn printers() -> Value {
    let printers = craft_print::printer_queues();
    let default = printers.iter().find(|p| p.default).map(|p| p.name.clone());
    let names: Vec<_> = printers.into_iter().map(|p| p.name).collect();
    json!({"printers": names, "default": default})
}

fn print(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        super::export::options(p, s.doc()?.doc.page_count())?;
        Err(bad("file.print", "printing isn't available on the web: export a PDF and print it"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    print_with(s, p, craft_print::submit)
}

/// Reads the spooler's choices without looking up printers or exporting the document.
#[cfg(not(target_arch = "wasm32"))]
pub fn job_options(p: &Value) -> Result<craft_print::Job> {
    let duplex = match p.get("duplex") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_str() {
            Some("default") => None,
            Some("one-sided") => Some(craft_print::Duplex::Off),
            Some("long-edge") => Some(craft_print::Duplex::LongEdge),
            Some("short-edge") => Some(craft_print::Duplex::ShortEdge),
            _ => return Err(bad("file.print", "`duplex` must be default, one-sided, long-edge or short-edge")),
        },
    };
    let flag = |name: &str, default| match p.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| bad("file.print", format!("`{name}` must be a boolean"))),
    };
    let mut job = craft_print::Job {
        printer: str_param(p, "printer").map(str::to_string),
        copies: p.get("copies").and_then(Value::as_u64).unwrap_or(1).clamp(1, 999) as u32,
        collate: flag("collate", true)?,
        duplex,
        grayscale: flag("grayscale", false)?,
        scaling: craft_print::Scaling::ShrinkToFit,
        ..craft_print::Job::default()
    };
    if let Some(media) = p.get("media").filter(|value| !value.is_null()) {
        let media = media.as_str().ok_or_else(|| bad("file.print", "`media` must be a paper key"))?;
        if !cfg!(unix) {
            return Err(bad("file.print", "explicit paper keys require a CUPS queue"));
        }
        if job.printer.as_deref().is_none_or(|name| name.trim().is_empty()) || media.is_empty() {
            return Err(bad("file.print", "choose a printer and one of its paper keys"));
        }
        job.options.push(("media".into(), media.into()));
    }
    Ok(job)
}

#[cfg(windows)]
impl Session {
    /// Attaches settings returned by the native dialog to the next `file.print` command.
    /// The command consumes the settings on every result and uses them only for the chosen queue.
    /// The host clears the staging slot if it does not dispatch the command.
    pub fn stage_print_driver_settings(&mut self, settings: Option<craft_print::DriverSettings>) {
        if let Some(active) = self.active_mut() {
            active.staged_print_driver_settings.0 = settings;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn print_with(
    s: &mut Session,
    p: &Value,
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    #[cfg(windows)]
    let driver_settings = s.active_mut().and_then(|active| active.staged_print_driver_settings.0.take());
    let job = job_options(p)?;
    #[cfg(unix)]
    if let Some((_, requested)) = job.options.iter().find(|(key, _)| key == "media")
        && let Some(printer) = &job.printer
        && !craft_print::cups::media_catalog(printer).sizes.iter().any(|paper| paper.key == *requested)
    {
        return Err(bad("file.print", "the selected printer does not advertise this paper"));
    }
    #[cfg(windows)]
    let job = {
        let driver_settings = driver_settings.filter(|settings| job.printer.as_deref() == Some(settings.printer()));
        craft_print::Job { driver_settings, ..job }
    };
    let d = &s.doc()?.doc;
    let opts = super::export::options(p, d.page_count())?;
    // Layouts: their pages, in one job or a job each (`None`: the pages `p` names).
    let jobs: Vec<(String, Option<Vec<usize>>)> = match p.get("layouts") {
        None | Some(Value::Null) => vec![(d.title.clone(), None)],
        Some(v) => {
            let names: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad("file.print", "`layouts` is a list of layout names"))?;
            let groups = super::export_batch::layout_pages("file.print", d, &names)?;
            if p.get("separateJobs").and_then(Value::as_bool).unwrap_or(false) {
                groups.into_iter().map(|(name, pages)| (format!("{} - {name}", d.title), Some(pages))).collect()
            } else {
                vec![(d.title.clone(), Some(groups.into_iter().flat_map(|(_, p)| p).collect()))]
            }
        }
    };
    let dry = p.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
    let mut out = Value::Null;
    let (mut total_pages, mut total_bytes) = (0usize, 0usize);
    let (mut titles, mut warnings) = (Vec::new(), Vec::<String>::new());
    // Every job's PDF first, so a failing one sends nothing.
    let mut ready = Vec::new();
    for (title, pages) in jobs {
        let job = craft_print::Job { title: title.clone(), ..job.clone() };
        // The PDF that Export PDF writes with these settings, on the job's pages.
        let mut params = p.clone();
        if let (Some(pages), Some(o)) = (&pages, params.as_object_mut()) {
            o.insert("pages".into(), json!(pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>()));
        }
        let mut pdf = super::export::pdf_export(s, &params)?;
        if job.grayscale && !dry {
            pdf.bytes = grayscale::convert(&pdf.bytes, &title).map_err(|error| bad("file.print", error.to_string()))?;
        }
        let command = craft_print::command_preview(&job).map_err(|e| bad("file.print", e.to_string()))?;
        total_pages += pages.as_ref().or(opts.pages.as_ref()).map_or(d.page_count(), Vec::len);
        total_bytes += pdf.bytes.len();
        for w in pdf.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        out = json!({"printer": job.printer, "copies": job.copies, "command": command});
        titles.push(title);
        ready.push((pdf.bytes, job));
    }
    let mut submissions = Vec::new();
    if !dry {
        for (pdf, job) in &ready {
            match submit(pdf, job) {
                Ok(receipt) => submissions.push(json!({"title": job.title, "receipt": receipt})),
                Err(error) if submissions.is_empty() => return Err(bad("file.print", error.to_string())),
                Err(error) => {
                    return Err(bad(
                        "file.print",
                        format!("The spooler acknowledged {} of {} jobs before an error: {error}", submissions.len(), ready.len()),
                    ));
                }
            }
        }
    }
    out["pages"] = json!(total_pages);
    out["bytes"] = json!(total_bytes);
    out["warnings"] = json!(warnings);
    out["jobs"] = json!(titles);
    out["submissions"] = json!(submissions);
    Ok(out)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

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
                [
                    "xps-print",
                    "printer=Office",
                    "copies=2",
                    "collate=true",
                    "duplex=(queue default)",
                    "scaling=shrink-to-fit",
                    "color=(driver default)"
                ]
            );
        }
        assert!(r["bytes"].as_u64().unwrap() > 500);
        assert!(s.execute("file.print", &json!({"pages": "9", "dryRun": true})).is_err());
        assert!(s.execute("file.printers", &json!({})).unwrap()["printers"].is_array());
    }

    #[test]
    fn print_submits_the_selected_export_and_reports_refusal() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        // A fixed creation date: both exports would otherwise take the clock's second.
        let params = json!({"printer": "Office (east)", "copies": 2, "collate": false, "duplex": "short-edge",
            "pages": "2-3", "marks": true, "bleed": true, "created": 1_700_000_000});
        let expected = super::super::export::pdf_export(&s, &params).unwrap().bytes;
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
        let params = json!({"standard": "x4"});
        // The creation date is in whole seconds: an attempt can straddle a second boundary.
        let mut matched = false;
        for _ in 0..3 {
            let exported = s.execute("file.exportPdf", &params).unwrap();
            let mut printed = Vec::new();
            let r = print_with(&mut s, &params, |pdf, _| {
                printed = pdf.to_vec();
                Ok("request id is Office-1".into())
            })
            .unwrap();
            assert_eq!(r["warnings"], exported["warnings"]);
            assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("soft effects")), "{r}");
            if printed == super::super::file::base64_decode(exported["base64"].as_str().unwrap()) {
                matched = true;
                break;
            }
        }
        assert!(matched, "File › Print spools Export PDF's bytes");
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
}
