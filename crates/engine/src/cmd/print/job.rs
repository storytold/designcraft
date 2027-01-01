//! The spooler job `file.print`'s parameters ask for: copies, collation, two-sided, scaling, grey and driver options.

use serde_json::Value;

use super::color::ColorMode;
use super::separation::asks_for_proof;
use crate::Result;
use crate::cmd::{bad, str_param};

const MAX_DRIVER_OPTIONS: usize = 400;

pub(in crate::cmd) fn bool_opt(id: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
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
    let mode = ColorMode::resolve(id, p)?;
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
    let mut job = craft_print::Job { printer, copies, collate, duplex, scaling, title, options, ..craft_print::Job::default() };
    mode.request(&mut job, asks_for_proof(id, p)?);
    Ok(job)
}

/// The job the Print dialog's fields ask for, without looking up printers or exporting the document.
#[cfg(not(target_arch = "wasm32"))]
pub fn job_options(p: &Value) -> Result<craft_print::Job> {
    build_job("file.print", p, String::new(), craft_print::backend())
}
