//! Shared queue and job controls, inside DesignCraft's document print form.

use super::{Dialog, print_job_params};
use crate::DesignApp;
use craft_print::ui::{Destination, DriverControls, Duplex, PrintPanel, Printer, Settings};
use craft_ui_widgets::contract::{Bind, Props as _};
use egui::Ui;
use serde_json::{Value, json};

/// Native driver data may contain private options. It stays out of dialog JSON and Debug text.
#[cfg(windows)]
#[derive(Clone, Default)]
pub(super) struct DriverDraft {
    requested: bool,
    pub(super) settings: Option<craft_print::DriverSettings>,
}

#[cfg(windows)]
impl std::fmt::Debug for DriverDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverDraft").field("configured", &self.settings.is_some()).finish_non_exhaustive()
    }
}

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
    let driver = if craft_print::HAS_DRIVER_SETTINGS_DIALOG { DriverControls::Properties } else { DriverControls::None };
    let panel = PrintPanel::new(Bind::bound(&mut settings), &printers).driver(driver).show(ui);
    if let Some(Destination::Printer(printer)) = panel.printer_chosen {
        d.fields.insert("printer".into(), json!(printer));
        #[cfg(windows)]
        {
            d.print_driver.settings = None;
        }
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
    #[cfg(windows)]
    if panel.settings_clicked {
        d.print_driver.requested = true;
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
                #[cfg(windows)]
                {
                    d.print_driver.settings = None;
                }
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

/// Open the dialog outside the egui layout pass, owned by the native window.
#[cfg(windows)]
pub(crate) fn show_driver_dialog(app: &mut DesignApp, parent: Option<isize>) {
    let Some(dialog) = app.ui.dialog.as_mut().filter(|dialog| dialog.id == "print") else { return };
    if !std::mem::take(&mut dialog.print_driver.requested) {
        return;
    }
    let result = (|| {
        let mut job = designcraft_engine::cmd::print_job_options(&print_job_params(dialog)).map_err(|error| error.to_string())?;
        let Some(printer) = job.printer.as_deref() else { return Ok(false) };
        job.driver_settings = dialog.print_driver.settings.clone().filter(|settings| settings.printer() == printer);
        let changed = craft_print::driver_settings_dialog(&mut job, parent).map_err(|error| error.to_string())?;
        if changed {
            dialog.print_driver.settings = job.driver_settings;
        }
        Ok::<bool, String>(changed)
    })();
    match result {
        Ok(true) => {
            dialog.fields.remove("status");
        }
        Ok(false) => {}
        Err(error) => {
            dialog.fields.insert("status".into(), json!(error));
            app.status(error);
        }
    }
}
