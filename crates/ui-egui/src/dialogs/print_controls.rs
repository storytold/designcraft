//! Shared queue and job controls, inside DesignCraft's document print form.

use super::{Dialog, print_job_params};
use crate::DesignApp;
use craft_print::ui::{Destination, Duplex, PrintPanel, Printer, Settings};
use craft_ui_widgets::contract::Bind;
use egui::Ui;
use serde_json::{Value, json};

pub(super) fn show(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let default = d.fields.get("defaultPrinter").and_then(Value::as_str);
    let printers: Vec<_> = d
        .fields
        .get("printers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| Printer::new(name).is_default(default == Some(name)))
        .collect();
    let job = designcraft_engine::cmd::print_job_options(&print_job_params(d)).unwrap_or_default();
    let mut settings = Settings::default();
    settings.destination = Destination::Printer(d.s("printer"));
    settings.copies = job.copies;
    settings.collate = job.collate;
    settings.grayscale = job.grayscale;
    settings.duplex = job.duplex.map(|duplex| match duplex {
        craft_print::Duplex::Off => Duplex::Off,
        craft_print::Duplex::LongEdge => Duplex::LongEdge,
        craft_print::Duplex::ShortEdge => Duplex::ShortEdge,
    });

    let before = settings.clone();
    let panel = PrintPanel::new(Bind::bound(&mut settings), &printers).show(ui);
    if let Some(Destination::Printer(printer)) = panel.printer_chosen {
        d.fields.insert("printer".into(), json!(printer));
    }
    if settings.copies != before.copies {
        d.fields.insert("copies".into(), json!(settings.copies));
    }
    if settings.collate != before.collate {
        d.fields.insert("collate".into(), json!(settings.collate));
    }
    if settings.grayscale != before.grayscale {
        d.fields.insert("grayscale".into(), json!(settings.grayscale));
    }
    if settings.duplex != before.duplex {
        let value = match settings.duplex {
            Some(Duplex::Off) => "one-sided",
            Some(Duplex::LongEdge) => "long-edge",
            Some(Duplex::ShortEdge) => "short-edge",
            _ => "default",
        };
        d.fields.insert("duplex".into(), json!(value));
    }
    if panel.refresh {
        refresh(app, d);
    }
}

fn refresh(app: &mut DesignApp, d: &mut Dialog) {
    match app.session.execute("file.printers", &json!({})) {
        Ok(queues) => {
            let current = d.s("printer");
            let names = queues["printers"].as_array();
            if !names.is_some_and(|names| names.iter().any(|name| name.as_str() == Some(current.as_str()))) {
                let selected = queues["default"].as_str().or_else(|| queues["printers"][0].as_str()).unwrap_or_default();
                d.fields.insert("printer".into(), json!(selected));
            }
            d.fields.insert("defaultPrinter".into(), queues["default"].clone());
            d.fields.insert("printers".into(), queues["printers"].clone());
        }
        Err(error) => {
            let error = error.to_string();
            d.fields.insert("status".into(), json!(error));
            app.status(error);
        }
    }
}
