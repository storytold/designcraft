//! File › Print: the pages go to a printer through the system print spooler (craft-print), as PDF.

use serde_json::{Value, json};

use super::str_param;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

#[cfg(not(target_arch = "wasm32"))]
mod grayscale;

const MAX_DRIVER_OPTIONS: usize = 400;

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
            query "file.printerOptions",
            "Printer Options",
            [],
            None,
            "{printer: name} → {printer, options: [{key, label, group, default, choices: [{value, label}]}]} (CUPS PPD job options; empty on other platforms)",
            super::always,
            printer_options
        ),
        cmd!(
            noundo "file.print",
            "Print…",
            ["File"],
            Some("Cmd+P"),
            "{printer?, copies?: 1, collate?: true, duplex?: \"default\"|\"off\"|\"longEdge\"|\"shortEdge\", scaling?: \"shrinkToFit\"|\"exact\", grayscale?: false (convert pages to Rec.709 gray and request monochrome), media?: a paper key from file.printerMedia for the selected CUPS queue, sequence?: \"all\"|\"odd\"|\"even\" (1-based page positions; cannot be combined with `spreads`), reverseOrder?: false, driverOptions?: {ppdKey: value} (CUPS PPD options; refused on non-CUPS backends), pages?: \"1-3,5\", pageNumbering?: absolute|section (as file.exportPdf; the Print dialog sends section unless absolute page numbers are on), layouts?: [layout names] (their pages; instead of `pages`), separateJobs?: bool (a print job per layout, titled after it), dryRun?: bool (export and preview submission without printing or grayscale conversion), preset?: name (a built-in PDF preset, as file.exportPdf), useDocumentSettings?: bool (the print settings stored with the document, see document.outputSettings, under the keys given here; not with preset), …the PDF settings of file.exportPdf (the PDF it writes is what prints)} → {printer, copies, pages, command, bytes, warnings, jobs, submissions: [{title, receipt}]}; skippedHidden: how many pages on hidden spreads were left out, when there are any",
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

fn printer_options(_s: &mut Session, p: &Value) -> Result<Value> {
    let printer = str_param(p, "printer")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("file.printerOptions", "`printer` must be a non-empty printer name"))?;
    let options: Vec<Value> = craft_print::printer_options(printer)
        .into_iter()
        .map(|opt| {
            let choices: Vec<Value> = opt.choices.into_iter().map(|(value, label)| json!({"value": value, "label": label})).collect();
            json!({
                "key": opt.key,
                "label": opt.label,
                "group": opt.group,
                "default": opt.default,
                "choices": choices,
            })
        })
        .collect();
    Ok(json!({"printer": printer, "options": options}))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageSequence {
    All,
    Odd,
    Even,
}

impl PageSequence {
    fn matches(self, zero_based_page: usize) -> bool {
        match self {
            Self::All => true,
            Self::Odd => zero_based_page.is_multiple_of(2),
            Self::Even => !zero_based_page.is_multiple_of(2),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Odd => "odd",
            Self::Even => "even",
        }
    }
}

pub(crate) struct PageOrder {
    sequence: PageSequence,
    reverse_order: bool,
}

pub(super) fn bool_opt(id: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(id, format!("`{key}` must be a boolean"))),
    }
}

/// Validates a CUPS PPD option through `craft-print`'s own `lp_args` filter so the keyword
/// grammar stays in one place (`craft-print`'s `is_ppd_keyword` is private).
fn craft_print_accepts_driver_option(base_args: &[String], key: &str, value: &str) -> bool {
    let probe = craft_print::Job { options: vec![(key.to_string(), value.to_string())], ..craft_print::Job::default() };
    let expected = format!("{key}={value}");
    let base_count = base_args.iter().filter(|arg| *arg == &expected).count();
    let probe_count = craft_print::lp_args(&probe).into_iter().filter(|arg| arg == &expected).count();
    probe_count > base_count
}

impl PageOrder {
    pub(crate) fn parse(id: &str, p: &Value, spreads: bool) -> Result<Self> {
        let sequence = match p.get("sequence") {
            None | Some(Value::Null) => PageSequence::All,
            Some(Value::String(s)) => match s.as_str() {
                "all" => PageSequence::All,
                "odd" => PageSequence::Odd,
                "even" => PageSequence::Even,
                _ => return Err(bad(id, format!("unknown `sequence` `{s}` (all, odd, even)"))),
            },
            Some(_) => return Err(bad(id, "`sequence` must be a string (all, odd, even)")),
        };
        if spreads && sequence != PageSequence::All {
            return Err(bad(id, format!("`sequence` \"{}\" cannot be combined with `spreads`", sequence.label())));
        }
        let reverse_order = bool_opt(id, p, "reverseOrder", false)?;
        Ok(Self { sequence, reverse_order })
    }

    fn apply(&self, base: Option<&[usize]>, page_count: usize) -> Result<Option<Vec<usize>>> {
        if base.is_none() && self.sequence == PageSequence::All && !self.reverse_order {
            return Ok(None);
        }
        let mut pages: Vec<usize> = match base {
            Some(list) => list.iter().copied().filter(|&p| self.sequence.matches(p)).collect(),
            None => (0..page_count).filter(|&p| self.sequence.matches(p)).collect(),
        };
        if pages.is_empty() {
            return Err(bad("file.print", format!("no pages match `sequence` \"{}\"", self.sequence.label())));
        }
        if self.reverse_order {
            pages.reverse();
        }
        Ok(Some(pages))
    }
}

/// The job `p` asks for, as `id` (`file.print` or `file.printBooklet`) was asked.
pub(crate) fn build_job(id: &str, p: &Value, title: String, backend: Option<craft_print::Backend>) -> Result<craft_print::Job> {
    let copies = match p.get("copies") {
        None | Some(Value::Null) => 1,
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| n as u64))
            .ok_or_else(|| bad(id, format!("`copies` must be a whole number, not {v}")))?
            .clamp(1, 999) as u32,
    };
    let collate = bool_opt(id, p, "collate", true)?;
    // The booklet's `duplex` takes `auto` too; it has been made a concrete value by now, so only the list says so.
    let duplex_values = if id == "file.printBooklet" { "default, auto, off, longEdge, shortEdge" } else { "default, off, longEdge, shortEdge" };
    let duplex = match p.get("duplex") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.as_str() {
            "default" => None,
            "off" => Some(craft_print::Duplex::Off),
            "longEdge" => Some(craft_print::Duplex::LongEdge),
            "shortEdge" => Some(craft_print::Duplex::ShortEdge),
            _ => return Err(bad(id, format!("unknown `duplex` `{s}` ({duplex_values})"))),
        },
        Some(_) => return Err(bad(id, format!("`duplex` must be a string ({duplex_values})"))),
    };
    let scaling = match p.get("scaling") {
        None | Some(Value::Null) => craft_print::Scaling::ShrinkToFit,
        Some(Value::String(s)) => match s.as_str() {
            "shrinkToFit" => craft_print::Scaling::ShrinkToFit,
            "exact" => craft_print::Scaling::Exact,
            _ => return Err(bad(id, format!("unknown `scaling` `{s}` (shrinkToFit, exact)"))),
        },
        Some(_) => return Err(bad(id, "`scaling` must be a string (shrinkToFit, exact)")),
    };
    let grayscale = bool_opt(id, p, "grayscale", false)?;
    let mut options = match p.get("driverOptions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) => {
            if map.len() > MAX_DRIVER_OPTIONS {
                return Err(bad(id, format!("too many `driverOptions` (max {MAX_DRIVER_OPTIONS})")));
            }
            if !map.is_empty() && backend != Some(craft_print::Backend::Cups) {
                return Err(bad(id, "`driverOptions` (CUPS PPD options) is only supported on CUPS backends"));
            }
            let base_args = if map.is_empty() { Vec::new() } else { craft_print::lp_args(&craft_print::Job::default()) };
            let mut opts: Vec<(String, String)> = Vec::with_capacity(map.len());
            for (key, value) in map {
                let Some(val) = value.as_str() else {
                    return Err(bad(id, format!("`driverOptions.{key}` must be a string")));
                };
                if craft_print::HANDLED_OPTIONS.iter().any(|h| h.eq_ignore_ascii_case(key)) {
                    return Err(bad(id, format!("`driverOptions` cannot set `{key}` (use the dedicated print option instead)")));
                }
                if key.eq_ignore_ascii_case("media") {
                    return Err(bad(id, "`driverOptions` cannot set `media` (use the `media` paper option instead)"));
                }
                if opts.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(key)) {
                    return Err(bad(id, format!("duplicate `driverOptions` key `{key}`")));
                }
                if !craft_print_accepts_driver_option(&base_args, key, val) {
                    return Err(bad(id, format!("invalid PPD option `{key}={val}`")));
                }
                opts.push((key.clone(), val.to_string()));
            }
            opts
        }
        Some(_) => return Err(bad(id, "`driverOptions` must be an object of PPD keyword strings")),
    };
    let printer = str_param(p, "printer").map(str::to_string);
    if let Some(media) = p.get("media").filter(|value| !value.is_null()) {
        let media = media.as_str().ok_or_else(|| bad(id, "`media` must be a paper key"))?;
        if backend != Some(craft_print::Backend::Cups) {
            return Err(bad(id, "explicit paper keys require a CUPS queue"));
        }
        if printer.as_deref().is_none_or(|name| name.trim().is_empty()) || media.is_empty() {
            return Err(bad(id, "choose a printer and one of its paper keys"));
        }
        options.push(("media".into(), media.into()));
    }
    Ok(craft_print::Job { printer, copies, collate, duplex, scaling, grayscale, title, options, ..craft_print::Job::default() })
}

/// The job the Print dialog's fields ask for, without looking up printers or exporting the document.
#[cfg(not(target_arch = "wasm32"))]
pub fn job_options(p: &Value) -> Result<craft_print::Job> {
    build_job("file.print", p, String::new(), craft_print::backend())
}

fn print(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        let p = &super::export::effective_params(s, "file.print", designcraft_doc::OutputKind::Print, p)?;
        let page_count = s.doc()?.doc.page_count();
        let opts = super::export::options(p, page_count)?;
        let order = PageOrder::parse("file.print", p, opts.spreads)?;
        order.apply(opts.pages.as_deref(), page_count)?;
        let _ = build_job("file.print", p, String::new(), craft_print::backend())?;
        Err(bad("file.print", "printing isn't available on the web: export a PDF and print it"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    print_with(s, p, craft_print::submit)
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
    submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    print_with_backend(s, p, craft_print::backend(), submit)
}

#[cfg(not(target_arch = "wasm32"))]
fn print_with_backend(
    s: &mut Session,
    p: &Value,
    backend: Option<craft_print::Backend>,
    mut submit: impl FnMut(&[u8], &craft_print::Job) -> std::result::Result<String, craft_print::Error>,
) -> Result<Value> {
    #[cfg(windows)]
    let driver_settings = s.active_mut().and_then(|active| active.staged_print_driver_settings.0.take());
    // After the staged settings are taken, so a refused `preset` consumes them too.
    let p = &super::export::effective_params(s, "file.print", designcraft_doc::OutputKind::Print, p)?;
    let d = &s.doc()?.doc;
    let page_count = d.page_count();
    let opts = super::export::options(p, page_count)?;
    let order = PageOrder::parse("file.print", p, opts.spreads)?;
    let base_job = build_job("file.print", p, d.title.clone(), backend)?;
    #[cfg(unix)]
    if let Some((_, requested)) = base_job.options.iter().find(|(key, _)| key == "media")
        && let Some(printer) = &base_job.printer
        && !craft_print::cups::media_catalog(printer).sizes.iter().any(|paper| paper.key == *requested)
    {
        return Err(bad("file.print", "the selected printer does not advertise this paper"));
    }
    #[cfg(windows)]
    let base_job = {
        let driver_settings = driver_settings.filter(|settings| base_job.printer.as_deref() == Some(settings.printer()));
        craft_print::Job { driver_settings, ..base_job }
    };
    // Layouts: their pages, in one job or a job each (`None`: every page). Pages on hidden spreads stay out.
    let skipped;
    let jobs: Vec<(String, Option<Vec<usize>>)> = match p.get("layouts") {
        None | Some(Value::Null) => {
            let (pages, hidden) = super::export::without_hidden("file.print", d, opts.pages)?;
            skipped = hidden;
            vec![(d.title.clone(), pages)]
        }
        Some(v) => {
            let names: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad("file.print", "`layouts` is a list of layout names"))?;
            let groups;
            (groups, skipped) = super::export_batch::shown_layouts("file.print", d, super::export_batch::layout_pages("file.print", d, &names)?)?;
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
    let mut reported = std::collections::HashSet::<String>::new();
    // Every job's PDF first, so a failing one sends nothing.
    let mut ready = Vec::new();
    for (title, pages) in jobs {
        let resolved_pages = order.apply(pages.as_deref(), page_count)?;
        let mut job = craft_print::Job { title: title.clone(), ..base_job.clone() };
        // The PDF that Export PDF writes with these settings, on the job's pages.
        let mut params = p.clone();
        if let (Some(pages), Some(o)) = (&resolved_pages, params.as_object_mut()) {
            o.insert("pages".into(), json!(pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>()));
        }
        let mut pdf = super::export::pdf_export(s, &params)?;
        // The warnings Export PDF gives for it: text left out of the file, missing glyphs.
        pdf.warnings.extend(super::export::content_warnings(d, &s.cache, &params, std::mem::take(&mut pdf.widget_frames))?);
        if job.grayscale && !dry {
            pdf.bytes = grayscale::convert(&pdf.bytes, &title).map_err(|error| bad("file.print", error.to_string()))?;
            // The pages are neutral now: the driver's grayscale request must not make the job refuse.
            job.grey_pages = true;
        }
        let command = craft_print::command_preview(&job).map_err(|e| bad("file.print", e.to_string()))?;
        total_pages += pdf.pages;
        total_bytes += pdf.bytes.len();
        // Each line once, in the order the jobs first gave it.
        for w in pdf.warnings {
            if reported.insert(w.clone()) {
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
    out["warnings"] = json!(super::export::capped(warnings));
    out["jobs"] = json!(titles);
    out["submissions"] = json!(submissions);
    Ok(super::export::with_skipped(out, skipped))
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
            let res = print_with_backend(&mut s, &bad_params, Some(craft_print::Backend::Cups), |_, _| {
                panic!("invalid params must not spool: {bad_params}")
            });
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

    /// File › Print spools the PDF that File › Export PDF writes with the same settings: soft
    /// effects as images, CMYK print color, the same warnings.
    #[test]
    fn print_spools_what_export_pdf_writes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
        s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": 8, "size": 6})).unwrap();
        // A fixed creation date: each export would otherwise take the clock's second.
        let params = json!({"standard": "x4", "created": 0});
        let exported = s.execute("file.exportPdf", &params).unwrap();
        let mut printed = Vec::new();
        let r = print_with(&mut s, &params, |pdf, _| {
            printed = pdf.to_vec();
            Ok("request id is Office-1".into())
        })
        .unwrap();
        assert_eq!(r["warnings"], exported["warnings"]);
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("soft effects")), "{r}");
        let exported = super::super::file::base64_decode(exported["base64"].as_str().unwrap());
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
            let res =
                print_with_backend(&mut s, &json!({"printer": "NoSuchPrinter_Test", "media": "A4"}), Some(craft_print::Backend::Cups), |_, _| {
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
}
