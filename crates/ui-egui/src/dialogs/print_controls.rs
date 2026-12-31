//! Shared queue and job controls, inside DesignCraft's document print form.

use super::{Dialog, print_job_params};
use crate::DesignApp;
use craft_print::ui::{Destination, DriverControls, Duplex, PrintPanel, Printer, Settings};
use craft_ui_widgets::contract::Bind;
use egui::Ui;
use serde_json::{Value, json};

#[cfg(unix)]
type MediaResponse = std::sync::Arc<std::sync::Mutex<std::sync::mpsc::Receiver<craft_print::cups::MediaCatalog>>>;

/// A catalog lookup belongs to one queue and may outlive the frame that started it.
#[cfg(unix)]
#[derive(Clone, Debug, Default)]
pub(super) struct PaperDraft {
    printer: String,
    response: Option<MediaResponse>,
    catalog: craft_print::cups::MediaCatalog,
}

/// Native driver data may contain private options. It stays out of dialog JSON and Debug text.
#[cfg(windows)]
#[derive(Clone, Default)]
pub(super) struct DriverDraft {
    requested: bool,
    pub(super) settings: Option<craft_print::DriverSettings>,
    pub(super) error: Option<String>,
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
            d.forget_printer_driver();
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
            Some(Duplex::Off) => "off",
            Some(Duplex::LongEdge) => "longEdge",
            Some(Duplex::ShortEdge) => "shortEdge",
            _ => "default",
        };
        d.fields.insert("duplex".into(), json!(value));
    }
    if panel.refresh {
        refresh(app, d);
    }
    #[cfg(unix)]
    show_paper(app, ui, d, panel.refresh);
    #[cfg(windows)]
    if panel.settings_clicked {
        d.print_driver.requested = true;
    }
}

#[cfg(unix)]
fn show_paper(app: &DesignApp, ui: &mut Ui, dialog: &mut Dialog, refresh: bool) {
    let printer = dialog.s("printer");
    let draft = &mut dialog.print_paper;
    let changed = draft.printer != printer;
    if changed || refresh {
        if changed && !draft.printer.is_empty() {
            dialog.fields.remove("media");
        }
        draft.printer.clone_from(&printer);
        draft.catalog = Default::default();
        draft.response = None;
        if !printer.is_empty() {
            let (send, receive) = std::sync::mpsc::channel();
            let repaint = ui.ctx().clone();
            if std::thread::Builder::new()
                .name("print-media".into())
                .spawn(move || {
                    let _ = send.send(craft_print::cups::media_catalog(&printer));
                    repaint.request_repaint();
                })
                .is_ok()
            {
                draft.response = Some(std::sync::Arc::new(std::sync::Mutex::new(receive)));
            }
        }
    }
    if let Some(result) = draft.response.as_ref().and_then(|response| response.lock().ok().map(|response| response.try_recv())) {
        match result {
            Ok(catalog) => {
                draft.catalog = catalog;
                draft.response = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => draft.response = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    if draft.catalog.sizes.is_empty() {
        return;
    }

    let translate = |text| crate::i18n::tr(&app.ui.language, text).to_owned();
    let mut choices = vec![(String::new(), translate("Printer default"))];
    choices.extend(draft.catalog.sizes.iter().map(|size| (size.key.clone(), size.label.clone())));
    let label = translate("Paper Size");
    let selected = dialog.s("media");
    if !choices.iter().any(|(key, _)| *key == selected) {
        dialog.fields.remove("media");
    }
    let selected = dialog.s("media");
    super::frame_forms::field(ui, &label, "print_media", |ui| {
        if let Some(choice) = super::find_forms::picker(ui, "print_media", &label, &selected, &choices, false) {
            if choice.is_empty() {
                dialog.fields.remove("media");
            } else {
                dialog.fields.insert("media".into(), json!(choice));
            }
        }
    });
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
                    d.forget_printer_driver();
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
    if let Err(error) = apply_driver_properties(dialog, |job| craft_print::driver_settings_dialog_choices(job, parent)) {
        dialog.fields.insert("status".into(), json!(error));
        app.status(error);
    }
}

#[cfg(windows)]
fn apply_driver_properties(
    dialog: &mut Dialog,
    properties: impl FnOnce(&mut craft_print::Job) -> Result<Option<craft_print::DriverChoices>, craft_print::Error>,
) -> Result<(), String> {
    let mut job = designcraft_engine::cmd::print_job_options(&print_job_params(dialog)).map_err(|error| error.to_string())?;
    let Some(printer) = job.printer.as_deref() else { return Ok(()) };
    job.driver_settings = dialog.print_driver.settings.clone().filter(|settings| settings.printer() == printer);
    match properties(&mut job) {
        Ok(Some(choices)) => {
            if let Some(grayscale) = choices.grayscale {
                dialog.fields.insert("grayscale".into(), json!(grayscale));
            }
            if let Some(binding) = choices.duplex {
                let value = match binding {
                    craft_print::Duplex::Off => "off",
                    craft_print::Duplex::LongEdge => "longEdge",
                    craft_print::Duplex::ShortEdge => "shortEdge",
                };
                dialog.fields.insert("duplex".into(), json!(value));
            }
            dialog.print_driver.settings = job.driver_settings;
            dialog.print_driver.error = None;
            dialog.fields.remove("status");
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(error) => {
            let error = error.to_string();
            dialog.fields.insert("status".into(), json!(error));
            dialog.print_driver.error = Some(error.clone());
            Err(error)
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use craft_print::{DriverChoices, DriverSettings};

    fn mode() -> craft_print::rgb::DevMode {
        let mut bytes = vec![0; 224];
        bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
        bytes[70..72].copy_from_slice(&4u16.to_le_bytes());
        bytes[220..].copy_from_slice(&[1, 2, 3, 4]);
        craft_print::rgb::DevMode::from_bytes(bytes).unwrap()
    }

    #[test]
    fn driver_properties_keep_choices_and_private_settings_on_the_selected_job() {
        let mut d = Dialog::new("print", json!({"printer":"Office","duplex":"longEdge","grayscale":false}));
        let accepted = DriverSettings::new("Office", mode());
        apply_driver_properties(&mut d, |job| {
            assert_eq!(job.printer.as_deref(), Some("Office"));
            job.driver_settings = Some(accepted.clone());
            Ok(Some(DriverChoices { grayscale: Some(true), duplex: Some(craft_print::Duplex::ShortEdge) }))
        })
        .unwrap();
        apply_driver_properties(&mut d, |job| {
            assert!(job.grayscale);
            assert_eq!(job.duplex, Some(craft_print::Duplex::ShortEdge));
            assert_eq!(job.driver_settings, Some(accepted.clone()));
            Ok(None)
        })
        .unwrap();
        assert_eq!(d.print_driver.settings, Some(accepted));
        assert_eq!(d.s("duplex"), "shortEdge");
        assert!(d.b("grayscale"));
        d.set_field("printer", json!("Second"));
        assert!(d.print_driver.settings.is_none());
    }

    #[test]
    fn driver_properties_refusal_keeps_print_open_until_retry_or_queue_switch() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let mut d = Dialog::new("print", json!({"printer":"Office","pages":"1-2"}));
        let fail = |_: &mut craft_print::Job| Err(craft_print::Error::Spool("driver settings unavailable".into()));
        let why = apply_driver_properties(&mut d, fail).unwrap_err();
        apply_driver_properties(&mut d, |_| Ok(None)).unwrap();
        app.ui.dialog = Some(d);
        assert_eq!(crate::dialogs::confirm(&mut app).unwrap_err(), why);
        let d = app.ui.dialog.as_mut().unwrap();
        assert_eq!(d.s("pages"), "1-2");
        assert_eq!(d.s("status"), why);
        apply_driver_properties(d, |job| {
            job.driver_settings = Some(DriverSettings::new("Office", mode()));
            Ok(Some(DriverChoices::default()))
        })
        .unwrap();
        assert!(d.print_driver.error.is_none());
        assert_eq!(d.print_driver.settings.as_ref().unwrap().printer(), "Office");
        assert!(apply_driver_properties(d, fail).is_err());
        d.set_field("printer", json!("Second"));
        assert!(d.print_driver.error.is_none() && d.print_driver.settings.is_none());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Runs `body` inside one egui pass, with a UI the way the dialog gets one.
    fn with_ui(body: impl FnOnce(&mut Ui)) {
        let ctx = egui::Context::default();
        let mut body = Some(body);
        let mut out = ctx.run_ui(egui::RawInput::default(), |root| {
            egui::CentralPanel::default().show(root, |ui| {
                if let Some(body) = body.take() {
                    body(ui);
                }
            });
        });
        // Nothing uploads these textures in a test. egui's TexturesDelta asserts
        // on drop unless it is empty, so clear it the way the other UI tests do.
        out.textures_delta.clear();
    }

    #[test]
    fn a_new_queue_drops_the_paper_picked_for_the_old_one() {
        let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let mut d = Dialog::new("print", json!({"printer": "New queue", "media": "A4"}));
        d.print_paper.printer = "Old queue".into();
        with_ui(|ui| show_paper(&app, ui, &mut d, false));
        assert!(d.fields.get("media").is_none());
        assert_eq!(d.print_paper.printer, "New queue");
    }

    #[test]
    fn a_queue_the_system_does_not_know_is_replaced() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let mut d = Dialog::new("print", json!({"printer": "No such queue"}));
        refresh(&mut app, &mut d);
        assert_ne!(d.s("printer"), "No such queue");
        assert!(d.fields.contains_key("printers"));
    }
}
