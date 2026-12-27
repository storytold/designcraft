//! Window › Output › Flattener Preview: what the canvas highlights from the transparency
//! flattener, the preset it follows, and what the flattener does to the spread in view. The
//! highlight is worked out from the document each time the canvas draws, so it is always current.

use designcraft_engine::flattener::preset_ppi;
use serde_json::{Value, json};

use crate::DesignApp;
use crate::i18n::tr;
use crate::state::FlattenerHighlight as H;

const ID: &str = "view.flattenerPreview";

/// The presets with their English names.
const PRESET_NAMES: [(&str, &str); 3] = [("high", "High Resolution"), ("medium", "Medium Resolution"), ("low", "Low Resolution")];

/// The preset the preview follows: the panel's choice, else the one PDF export uses, else Medium
/// Resolution.
pub(crate) fn preset(app: &DesignApp) -> &str {
    if !app.ui.flattener_preset.is_empty() {
        return &app.ui.flattener_preset;
    }
    let export = app.ui.pdf_export.resolved_flatten(&app.ui.flattener);
    if preset_ppi(export).is_some() { export } else { "medium" }
}

/// The resolution of [`preset`].
pub(crate) fn ppi(app: &DesignApp) -> f64 {
    preset_ppi(preset(app)).unwrap_or(150.0)
}

/// The flattener preview of document spread `si` at `ppi`, worked out once for each version of
/// the document and kept in `ctx` (the canvas and the panel ask for it every frame).
pub(crate) fn spread_preview(
    ctx: &egui::Context,
    doc: &std::sync::Arc<designcraft_doc::Document>,
    si: usize,
    ppi: f64,
) -> std::sync::Arc<designcraft_engine::flattener::SpreadPreview> {
    type Kept = (std::sync::Weak<designcraft_doc::Document>, std::sync::Arc<designcraft_engine::flattener::SpreadPreview>);
    let id = egui::Id::unique(("flattener_preview", si, ppi.to_bits()));
    // The weak reference keeps the document's allocation, so another document can't take its address.
    if let Some((kept, p)) = ctx.data(|d| d.get_temp::<Kept>(id))
        && kept.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, doc))
    {
        return p;
    }
    let p = std::sync::Arc::new(designcraft_engine::flattener::preview_spread(doc, si, ppi));
    ctx.data_mut(|d| d.insert_temp::<Kept>(id, (std::sync::Arc::downgrade(doc), p.clone())));
    p
}

/// `view.flattenerPreview`: `highlight` and `preset` set what the canvas highlights and the
/// preset it follows; `on` alone (or nothing) turns the highlight of objects that involve
/// transparency on or off, keeping another highlight that is already on.
pub(crate) fn run(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let on = match given("on") {
        Some(v) => Some(v.as_bool().ok_or_else(|| format!("{ID}: `on` is true or false, not {v}"))?),
        None => None,
    };
    let preset = match given("preset") {
        Some(v) => Some(v.as_str().filter(|n| preset_ppi(n).is_some()).ok_or_else(|| format!("{ID}: unknown preset {v} (high, medium, low)"))?),
        None => None,
    };
    let highlight = match given("highlight") {
        Some(v) => {
            Some(v.as_str().and_then(H::parse).ok_or_else(|| format!("{ID}: unknown highlight {v} (none, transparent, affected, rasterized)"))?)
        }
        None => None,
    };
    if on == Some(false) && highlight.is_some_and(|h| h != H::None) {
        return Err(format!("{ID}: `on: false` with a highlight other than none"));
    }
    if let Some(name) = preset {
        app.ui.flattener_preset = name.to_owned();
    }
    let now = app.ui.flattener_highlight;
    app.ui.flattener_highlight = match highlight {
        Some(h) => h,
        None if preset.is_some() && on.is_none() => now,
        None => match on.unwrap_or(now == H::None) {
            false => H::None,
            true if now == H::None => H::Transparent,
            true => now,
        },
    };
    Ok(json!({
        "on": app.ui.flattener_highlight != H::None,
        "highlight": app.ui.flattener_highlight.key(),
        "preset": self::preset(app),
        "ppi": ppi(app),
    }))
}

/// What the highlight shows, in a line under the choices.
fn describe(mode: H) -> &'static str {
    match mode {
        H::None => "Pick what to highlight on the canvas.",
        H::Transparent => "Objects that use opacity, blending, effects or knockout.",
        H::Affected => "Objects that PDF export draws into the flattener's images: the transparent objects and what lies under them.",
        H::Rasterized => "Areas that PDF export turns into images.",
    }
}

/// What the flattener does to the spread in view.
fn summary(app: &DesignApp, ctx: &egui::Context, lang: &str) -> Option<String> {
    let Some(designcraft_doc::SpreadRef::Doc(si)) = crate::canvas::current_spread(app) else { return None };
    let doc = &app.session.active()?.doc;
    let ppi = ppi(app);
    let p = spread_preview(ctx, doc, si, ppi);
    let ppi = format!("{ppi:.0}");
    Some(if p.whole {
        tr(lang, "Each page of this spread becomes one image at {ppi} ppi: parent items on it involve transparency.").replace("{ppi}", &ppi)
    } else if p.is_empty() {
        tr(lang, "Nothing on this spread is rasterized.").to_owned()
    } else {
        tr(lang, "On this spread: rasterized areas: {areas} (at {ppi} ppi); affected objects: {objects}.")
            .replace("{areas}", &p.regions.len().to_string())
            .replace("{ppi}", &ppi)
            .replace("{objects}", &p.affected_objects().to_string())
    })
}

/// The panel: the Highlight and Preset choices and what they show.
pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::display::{Shade, Text};
    use craft_ui_widgets::form::Field;
    use craft_ui_widgets::layout_components::Stack;
    use craft_ui_widgets::pickers::Select;
    use craft_ui_widgets::style::TypeRole;

    let lang = app.ui.language.clone();
    let mode = app.ui.flattener_highlight;
    let current_preset = preset(app).to_owned();
    let live = app.ui.pdf_export.resolved_flatten(&app.ui.flattener).is_empty() || matches!(app.ui.pdf_export.standard.as_str(), "x1a" | "x3");
    let summary = (mode != H::None).then(|| summary(app, ui.ctx(), &lang)).flatten();
    // The summary changes away from the focused choice (after a pick, or as the view moves on).
    let said = egui::Id::unique("flattener_summary_said");
    if ui.ctx().data(|d| d.get_temp::<Option<String>>(said)) != Some(summary.clone()) {
        ui.ctx().data_mut(|d| d.insert_temp(said, summary.clone()));
        if let Some(s) = &summary {
            craft_ui_widgets::contract::announce(ui.ctx(), s.as_str(), craft_ui_widgets::contract::Politeness::Polite);
        }
    }
    let export = app.ui.pdf_export.resolved_flatten(&app.ui.flattener).to_owned();
    let other_preset = !live && preset_ppi(&export).is_some() && export != current_preset;
    let note = |ui: &mut egui::Ui, text: &str| {
        Text::new(text.to_owned()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
    };
    let mut run = None;
    Stack::new().id_salt("flattener").fill_width().show(ui, |ui, _| {
        let choice = |ui: &mut egui::Ui, key: &str, label: &str, names: &[(&str, &str)], current: &str| -> Option<String> {
            let label = tr(&lang, label).to_owned();
            let entries: Vec<_> = names.iter().enumerate().map(|(i, (_, name))| Entry::new(i, tr(&lang, name).to_owned())).collect();
            let at = names.iter().position(|(k, _)| *k == current).unwrap_or(0);
            let mut picked = None;
            Field::new(label.clone()).id_salt(("flattener_field", key)).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                let out = Select::new(label.clone(), Bind::given(at), &entries).id_salt(("flattener", key)).show(ui);
                picked = out.events.committed().copied().filter(|i| *i != at).and_then(|i| names.get(i)).map(|(k, _)| (*k).to_owned());
            });
            picked
        };
        let modes: Vec<(&str, &str)> = H::ALL.iter().map(|h| (h.1, h.2)).collect();
        if let Some(h) = choice(ui, "highlight", "Highlight", &modes, mode.key()) {
            run = Some(json!({"highlight": h}));
        }
        if let Some(p) = choice(ui, "preset", "Preset", &PRESET_NAMES, &current_preset) {
            run = Some(json!({"preset": p}));
        }
        note(ui, tr(&lang, describe(mode)));
        if let Some(s) = &summary {
            note(ui, s);
        }
        if live && mode != H::None {
            let text = if app.ui.pdf_export.standard == "x1a" {
                "PDF/X-1a export flattens in its inks instead, so its result can differ."
            } else if app.ui.pdf_export.standard == "x3" {
                "PDF/X-3 export flattens in its inks instead, so its result can differ."
            } else {
                "PDF export keeps transparency with the current settings; this shows what the preset would rasterize."
            };
            note(ui, tr(&lang, text));
        }
        if other_preset && mode != H::None {
            note(ui, tr(&lang, "PDF export uses another preset with the current settings."));
        }
    });
    if let Some(p) = run
        && let Err(e) = app.run(ID, p)
    {
        app.status_error("Flattener Preview", e);
    }
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    use crate::DesignApp;
    use crate::state::FlattenerHighlight as H;

    fn panel(app: DesignApp) -> Harness<'static, DesignApp> {
        let mut h = crate::test_window::builder::<DesignApp>().with_size(egui::vec2(320.0, 600.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let id = egui::Id::unique("test_fonts");
                if ui.data(|d| d.get_temp::<bool>(id)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(id, true));
                    return;
                }
                super::show(app, ui);
            },
            app,
        );
        h.run_steps(3);
        h
    }

    fn pick(h: &mut Harness<'static, DesignApp>, select: &str, option: &str) {
        h.get_by_role_and_label(Role::ComboBox, select).click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListBoxOption, option).click();
        h.run_steps(3);
    }

    /// The panel's choices run `view.flattenerPreview`, so View › Flattener Preview shows what the
    /// panel picked and turns it off; the menu item turns it on again as objects that involve
    /// transparency.
    #[test]
    fn the_panel_and_the_view_menu_drive_one_highlight() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let mut h = panel(app);
        pick(&mut h, "Highlight", "Rasterized Areas");
        pick(&mut h, "Preset", "Low Resolution");
        let app = h.state_mut();
        assert_eq!((app.ui.flattener_highlight, super::ppi(app)), (H::Rasterized, 72.0));
        assert_eq!(crate::menus::checked(app, "view.flattenerPreview", &json!({})), Some(true));
        app.run("view.flattenerPreview", json!({})).unwrap();
        assert_eq!(app.ui.flattener_highlight, H::None);
        let r = app.run("view.flattenerPreview", json!({})).unwrap();
        assert_eq!((app.ui.flattener_highlight, r["highlight"].as_str()), (H::Transparent, Some("transparent")));
        assert!(app.run("view.flattenerPreview", json!({"highlight": "everything"})).is_err());
    }
}
