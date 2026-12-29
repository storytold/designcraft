//! Framework forms of Menu Customization, Import Options, Spreadsheet Import Options, Place Contact Sheet and Place
//! PDF. They edit the drafts the native bodies edit; OK and Cancel go through the host's `confirm` and `cancel`, so the
//! placed files, the document and its undo steps are what the native windows made.

use super::Dialog;
use super::find_forms::picker;
use super::frame_forms::{captioned, check, field, message, select, text, text_chars};
use super::framework::Form;
use crate::DesignApp;
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Entry, Gap, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::focus::Initial;
use craft_ui_widgets::style::TypeRole;
use craft_ui_widgets::text::NumberField;
use egui::Ui;
use serde_json::{Value, json};

/// Menu Customization: which menu items show.
pub(crate) const MENUS: Form = Form::new(menus);
/// Import Options: styles and formatting of a file placed into text.
/// It opens wide enough that the row of three style choices has room beside its right edge.
pub(crate) const IMPORT_OPTIONS: Form = Form::new(import_options).width(520.0).opens_at_width();
/// Spreadsheet Import Options: the worksheet, cells and look of a workbook placed into text. The Sheet picker takes the
/// first focus: the file's sheet is the first choice to make.
pub(crate) const SPREADSHEET_IMPORT_OPTIONS: Form = Form::new(spreadsheet_import_options).width(480.0).initial_focus(Initial::First);
/// Place Contact Sheet: images on new pages.
pub(crate) const CONTACT_SHEET: Form = Form::new(contact_sheet);
/// Place PDF: the page and the crop of a PDF.
pub(crate) const PDF_IMPORT: Form = Form::new(pdf_import);

fn line(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).sizing(Sizing::FillWidth).show(ui);
}

fn heading(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).role(TypeRole::BodyStrong).show(ui);
}

// ---------------------------------------------------------------------------------------------------------------------
// Menu Customization

fn menus(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let mut toggled: Vec<(String, bool)> = Vec::new();
    Stack::new().id_salt("menus").fill_width().show(ui, |ui, _| {
        text(ui, d, "query", crate::i18n::tr(&lang, "Search"), true);
        let query = d.s("query").to_lowercase();
        Stack::new().id_salt("menus_items").fill_width().scroll(Scroll::vertical()).room_height(320.0).show(ui, |ui, _| {
            for (menu, label) in crate::menus::all_menu_items()
                .into_iter()
                .filter(|(m, l)| query.is_empty() || m.to_lowercase().contains(&query) || l.to_lowercase().contains(&query))
            {
                let key = crate::menus::menu_key(&menu, &label);
                let visible = !app.ui.hidden_menu_items.contains(&key);
                let caption = format!("{} \u{203a} {}", crate::i18n::tr(&lang, &menu), crate::i18n::tr(&lang, &label));
                let out = Checkbox::new(Bind::given(visible)).label(caption).id_salt(("menus_item", key.clone())).show(ui);
                if let Some(now) = out.events.committed().copied().filter(|now| *now != visible) {
                    toggled.push((key, !now));
                }
            }
        });
    });
    for (item, hidden) in toggled {
        let _ = app.run("window.hideMenuItem", json!({"item": item, "hidden": hidden}));
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Import Options

fn import_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let conflicts: Vec<String> = d
        .fields
        .get("conflicts")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let names: Vec<String> = app.session.active().map(|s| s.doc.styles.paragraph.iter().map(|p| p.name.clone()).collect()).unwrap_or_default();
    let imported: Vec<String> = d
        .fields
        .get("styles")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let options: Vec<(String, String)> =
        std::iter::once((String::new(), tr("(import)"))).chain(names.iter().map(|n| (n.clone(), n.clone()))).collect();
    let resolutions = [("useExisting", "Use Document Style Definition"), ("redefine", "Redefine Document Style"), ("autoRename", "Auto Rename")];
    // The sections stand apart: a bold heading over each, with the room of a section above it.
    Stack::new().id_salt("import_options").fill_width().gap(Gap::Section).show(ui, |ui, _| {
        Stack::new().id_salt("import_options_file").fill_width().show(ui, |ui, _| {
            line(ui, &d.s("path"));
            check(ui, d, "removeStyles", &tr("Remove Styles and Formatting from Text and Tables"), true);
        });
        if d.b("removeStyles") {
            return;
        }
        Stack::new().id_salt("import_options_conflicts").fill_width().show(ui, |ui, _| {
            heading(ui, &tr("Style Name Conflicts"));
            line(
                ui,
                &if conflicts.is_empty() {
                    tr("No conflicts")
                } else {
                    tr("{count} conflict(s): {names}").replace("{count}", &conflicts.len().to_string()).replace("{names}", &conflicts.join(", "))
                },
            );
            let before = d.s("styleConflicts");
            let shown = RadioGroup::new(tr("Style Name Conflicts"), Bind::given(before.clone())).id_salt("import_conflicts").show(ui, |ui, _| {
                Row::new().id_salt("import_conflicts_row").fill_width().show(ui, |ui, _| {
                    for (value, caption) in resolutions {
                        Radio::new(value.to_owned()).label(tr(caption)).id_salt(("import_conflict", value)).show(ui);
                    }
                });
            });
            if let Some(next) = shown.output.events.landed().filter(|next| **next != before).cloned() {
                d.fields.insert("styleConflicts".into(), json!(next));
            }
        });
        Stack::new().id_salt("import_options_mapping").fill_width().show(ui, |ui, _| {
            heading(ui, &tr("Style Mapping"));
            Stack::new().id_salt("import_mapping").fill_width().scroll(Scroll::vertical()).room_height(180.0).show(ui, |ui, _| {
                FieldGroup::new(tr("Style Mapping")).id_salt("import_mapping_fields").show(ui, |ui, _| {
                    for style in &imported {
                        field(ui, style, &format!("map:{style}"), |ui| {
                            let mapped = d.fields.get("map").and_then(|m| m.get(style)).and_then(Value::as_str).unwrap_or("").to_owned();
                            if let Some(next) = picker(ui, &format!("map:{style}"), style, &mapped, &options, false)
                                && let Some(map) = d.fields.get_mut("map").and_then(Value::as_object_mut)
                            {
                                if next.is_empty() {
                                    map.remove(style);
                                } else {
                                    map.insert(style.clone(), json!(next));
                                }
                            }
                        });
                    }
                });
            });
        });
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Spreadsheet Import Options
//
// The draft holds what `place.sheets` said about the workbook (`sheets`, `names`, `canFormat`, `canPictures`,
// `canHidden`) and the choices OK passes to `file.place` as its `sheet` param. `rangeChosen` is set once the user
// typed a Cell Range or picked a range name, and cleared when the Sheet list puts the sheet's used range back.

/// The entries of the `place.sheets` list `list` (`sheets`, `names`) kept in the draft.
fn entries(d: &Dialog, list: &str) -> Vec<Value> {
    d.fields.get(list).and_then(Value::as_array).cloned().unwrap_or_default()
}

/// The used range `place.sheets` gave the worksheet `sheet`, or empty for an empty sheet.
fn used_range(d: &Dialog, sheet: &str) -> String {
    entries(d, "sheets").iter().find(|s| s["name"] == sheet).and_then(|s| s["usedRange"].as_str()).unwrap_or_default().to_owned()
}

/// The range names the workbook lists, as `place.sheets` gave them.
fn range_names(d: &Dialog) -> Vec<String> {
    entries(d, "names").iter().filter_map(|n| n["name"].as_str().map(str::to_owned)).collect()
}

/// Is `range` one of the workbook's range names? Case doesn't matter, as when placing.
pub(crate) fn is_range_name(d: &Dialog, range: &str) -> bool {
    range_names(d).iter().any(|n| n.eq_ignore_ascii_case(range))
}

/// The `range` OK passes for the Cell Range field's `range`: none for an empty field, and none
/// for the chosen sheet's used range the dialog filled in, so the engine's own used range, which
/// takes in the pictures past the cells, applies. A range the user typed or a range name put in
/// goes as it is, even when it equals the used range: its bounds hold.
pub(crate) fn range_param(d: &Dialog, range: &str) -> Value {
    let sheet = d.fields.get("sheet").and_then(Value::as_str).unwrap_or_default();
    let default = !d.b("rangeChosen") && range.eq_ignore_ascii_case(&used_range(d, sheet));
    if range.is_empty() || default { Value::Null } else { Value::String(range.to_owned()) }
}

/// Is `text` a cell or a cell range in A1 form (`A1:G15`, `B3`, `$A$1:$C$9`)? Case and `$` signs don't matter.
pub(crate) fn is_cell_range(text: &str) -> bool {
    fn cell(c: &str) -> bool {
        let letters = c.bytes().take_while(u8::is_ascii_alphabetic).count();
        let digits = &c[letters..];
        (1..=3).contains(&letters) && (1..=7).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0')
    }
    let text = text.replace('$', "");
    let mut parts = text.trim().split(':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), None, None) => cell(a),
        (Some(a), Some(b), None) => cell(a) && cell(b),
        _ => false,
    }
}

/// A range name picked from the Range Names list: its name goes into Cell Range, and a name kept
/// by one sheet chooses that sheet too (the Sheet list's own change, which would put that sheet's
/// used range in Cell Range, happens only when the list itself changes). Placing looks up the
/// chosen sheet's own names first, so a workbook-wide name that sheet also keeps puts its sheet
/// and cells in instead. So does a name a chart sheet keeps: the Sheet list has no chart sheets.
fn pick_name(d: &mut Dialog, entry: &Value) {
    let Some(name) = entry["name"].as_str() else { return };
    d.fields.insert("rangeChosen".into(), json!(true));
    let chosen = d.s("sheet");
    let shadowed = entry["sheet"].is_null()
        && entries(d, "names").iter().any(|n| n["sheet"] == chosen.as_str() && n["name"].as_str().is_some_and(|o| o.eq_ignore_ascii_case(name)));
    let listed = entry["sheet"].as_str().filter(|s| entries(d, "sheets").iter().any(|x| x["name"] == *s));
    let unlisted = entry["sheet"].is_string() && listed.is_none();
    if (shadowed || unlisted)
        && let Some((sheet, cells)) = entry["range"].as_str().and_then(split_range)
    {
        d.fields.insert("sheet".into(), json!(sheet));
        d.fields.insert("range".into(), json!(cells));
        return;
    }
    d.fields.insert("range".into(), json!(name));
    if let Some(sheet) = listed {
        d.fields.insert("sheet".into(), json!(sheet));
    }
}

/// `Sheet1!A1:G15` or `'My Sheet'!A1` (as `place.sheets` gives a name's range): its sheet
/// and cells.
fn split_range(range: &str) -> Option<(String, &str)> {
    let (sheet, cells) = range.rsplit_once('!')?;
    let sheet = sheet.strip_prefix('\'').and_then(|q| q.strip_suffix('\'')).map_or_else(|| sheet.to_owned(), |q| q.replace("''", "'"));
    Some((sheet, cells))
}

fn spreadsheet_import_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let sheets: Vec<(String, String)> = entries(d, "sheets")
        .iter()
        .filter_map(|s| {
            let name = s["name"].as_str()?.to_owned();
            let caption = if s["hidden"] == true { tr("{name} (hidden)").replace("{name}", &name) } else { name.clone() };
            Some((name, caption))
        })
        .collect();
    // A name may be scoped to more than one sheet: the picker keeps them apart by position.
    let names: Vec<Entry<String>> = entries(d, "names")
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some(Entry::new(i.to_string(), format!("{} ({})", n["name"].as_str()?, n["range"].as_str().unwrap_or_default()))))
        .collect();
    let mut styles: Vec<String> = app.session.active().map(|s| s.doc.styles.table.iter().map(|t| t.name.clone()).collect()).unwrap_or_default();
    if !styles.iter().any(|n| n == designcraft_doc::BASIC_TABLE) {
        styles.insert(0, designcraft_doc::BASIC_TABLE.to_owned());
    }
    let styles: Vec<(String, String)> = styles.into_iter().map(|n| (n.clone(), n)).collect();
    let tables = captioned(
        lang,
        &[
            ("formatted", "Formatted Table"),
            ("unformatted", "Unformatted Table"),
            ("tabbedText", "Unformatted Tabbed Text"),
            ("formattedOnce", "Formatted on First Import"),
        ],
    );
    let aligns = captioned(lang, &[("current", "Current Spreadsheet"), ("left", "Left"), ("center", "Center"), ("right", "Right")]);
    let (can_format, can_pictures, can_hidden) = (d.b("canFormat"), d.b("canPictures"), d.b("canHidden"));
    let table = d.s("table");
    Stack::new().id_salt("sheet_import").fill_width().gap(Gap::Section).show(ui, |ui, _| {
        line(ui, &d.s("path"));
        Stack::new().id_salt("sheet_import_options").fill_width().show(ui, |ui, _| {
            heading(ui, &tr("Options"));
            FieldGroup::new(tr("Options")).id_salt("sheet_import_options_fields").show(ui, |ui, _| {
                field(ui, &tr("Sheet"), "sheet", |ui| {
                    let before = d.s("sheet");
                    select(ui, d, "sheet", &tr("Sheet"), &sheets, true);
                    let now = d.s("sheet");
                    if now != before {
                        let range = used_range(d, &now);
                        d.fields.insert("range".into(), json!(range));
                        d.fields.insert("rangeChosen".into(), json!(false));
                    }
                });
                field(ui, &tr("Cell Range"), "range", |ui| {
                    Row::new().id_salt("sheet_import_range_row").show(ui, |ui, _| {
                        let typed = d.s("range");
                        text_chars(ui, d, "range", &tr("Cell Range"), true, 16);
                        if d.s("range") != typed {
                            d.fields.insert("rangeChosen".into(), json!(true));
                        }
                        // A picker button: it shows its own label and only writes the name it was given into the field.
                        let label = tr("Range Names");
                        let picked = Select::new(label.clone(), Bind::given(String::new()), &names)
                            .keeps_name(true)
                            .placeholder(label)
                            .id_salt("sheet_import_names")
                            .enabled(!names.is_empty())
                            .show(ui)
                            .events
                            .committed()
                            .and_then(|i| i.parse::<usize>().ok());
                        if let Some(entry) = picked.and_then(|i| entries(d, "names").into_iter().nth(i)) {
                            pick_name(d, &entry);
                        }
                    });
                });
            });
            check(ui, d, "hidden", &tr("Include Hidden Rows and Columns"), can_hidden);
            if !can_hidden {
                message(ui, &tr("Not available for .ods files"));
            }
        });
        Stack::new().id_salt("sheet_import_formatting").fill_width().show(ui, |ui, _| {
            heading(ui, &tr("Formatting"));
            FieldGroup::new(tr("Formatting")).id_salt("sheet_import_formatting_fields").show(ui, |ui, _| {
                field(ui, &tr("Table"), "table", |ui| select(ui, d, "table", &tr("Table"), &tables, true));
                if !can_format {
                    message(ui, &tr("Cell formatting is not read from .ods files; the table is placed unformatted."));
                }
                field(ui, &tr("Table Style"), "tableStyle", |ui| {
                    select(ui, d, "tableStyle", &tr("Table Style"), &styles, table == "unformatted");
                });
                field(ui, &tr("Cell Alignment"), "align", |ui| {
                    select(ui, d, "align", &tr("Cell Alignment"), &aligns, table != "tabbedText");
                });
                field(ui, &tr("Decimal Places"), "decimals", |ui| decimals(ui, d, &tr("Decimal Places")));
            });
            check(ui, d, "pictures", &tr("Include Pictures in Cells"), can_pictures);
            if !can_pictures {
                message(ui, &tr("Not available for .ods files"));
            }
            check(ui, d, "quotes", &tr("Use Typographer's Quotes"), true);
        });
        // The reason OK refused the choices, or the error placing them gave.
        let status = d.s("status");
        if !status.is_empty() {
            line(ui, &tr(&status));
        }
    });
    None
}

/// Decimal Places: a whole number from 0 to 15; an emptied field keeps numbers as the spreadsheet's General form shows
/// them (`null`).
fn decimals(ui: &mut Ui, d: &mut Dialog, label: &str) {
    let shown = d.n("decimals");
    let out = NumberField::new(label.to_owned(), Bind::given(shown))
        .id_salt("sheet_import_decimals")
        .range(0.0..=f64::from(designcraft_doc::SheetImport::MAX_DECIMALS))
        .step(1.0)
        .snap_typed(true)
        .fixed_decimals(0)
        .commit_decimals(0)
        .show(ui);
    match out.edit.events.committed().copied() {
        Some(Some(n)) if n.is_finite() && Some(n.round()) != shown => {
            d.fields.insert("decimals".into(), json!(n.round().clamp(0.0, f64::from(designcraft_doc::SheetImport::MAX_DECIMALS)) as u64));
        }
        Some(None) if shown.is_some() => {
            d.fields.insert("decimals".into(), Value::Null);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Place Contact Sheet

fn contact_sheet(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    Stack::new().id_salt("contact_sheet").fill_width().show(ui, |ui, _| {
        let status = d.s("status");
        if !status.is_empty() {
            line(ui, &tr(&status));
        }
        line(ui, &tr("Place loaded images on new pages, in file order."));
        FieldGroup::new(tr("Place Contact Sheet")).id_salt("contact_sheet_fields").show(ui, |ui, _| {
            for (caption, key) in [("Columns", "columns"), ("Rows", "rows"), ("Gutter", "gutter"), ("Page margin", "margin")] {
                field(ui, &tr(caption), key, |ui| {
                    // A count or a short measure: it asks for a few characters, not a field's length.
                    text_chars(ui, d, key, &tr(caption), true, 8);
                });
            }
        });
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Place PDF

fn pdf_import(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let crops: Vec<(String, String)> = designcraft_doc::PdfCrop::ALL
        .map(designcraft_doc::PdfCrop::name)
        .into_iter()
        .map(|name| {
            let caption = match name {
                "contentVisible" => "Bounding Box (Visible Layers Only)",
                "contentAll" => "Bounding Box (All Layers)",
                "trim" => "Trim",
                "bleed" => "Bleed",
                "art" => "Art",
                "media" => "Media",
                _ => "Crop",
            };
            (name.to_owned(), tr(caption))
        })
        .collect();
    let artboards = d.b("artboards");
    let replace = d.b("replace");
    let page_label = tr(if artboards { "Artboard (1\u{2013}{count}):" } else { "Page (1\u{2013}{count}):" })
        .replace("{count}", &d.n("pages").unwrap_or(1.0).to_string());
    Stack::new().id_salt("pdf_import").fill_width().show(ui, |ui, _| {
        if !replace {
            line(ui, &if d.b("async") { d.s("name") } else { d.s("path") });
        }
        // The reason OK refused a page, which the native window kept to itself.
        let status = d.s("status");
        if !status.is_empty() {
            line(ui, &tr(&status));
        }
        FieldGroup::new(tr(match (replace, artboards) {
            (true, true) => "Placed Artboard",
            (true, false) => "Placed PDF Page",
            (false, true) => "Place Artboard",
            (false, false) => "Place PDF",
        }))
        .id_salt("pdf_import_fields")
        .show(ui, |ui, _| {
            field(ui, &page_label, "page", |ui| {
                text(ui, d, "page", &page_label, true);
            });
            field(ui, &tr("Crop to:"), "crop", |ui| {
                let current = if d.s("crop").is_empty() { "crop".to_owned() } else { d.s("crop") };
                if let Some(next) = picker(ui, "crop", &tr("Crop to:"), &current, &crops, false) {
                    d.fields.insert("crop".into(), json!(next));
                }
            });
        });
    });
    None
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::{Key, Modifiers, accesskit::Role};
    use egui_kittest::kittest::Queryable;

    const BUTTON: &[Role] = &[Role::Button];
    const CHECK: &[Role] = &[Role::CheckBox];
    const RADIO: &[Role] = &[Role::RadioButton];

    fn open(id: &str, fields: Value) -> egui_kittest::Harness<'static, DesignApp> {
        let mut app = kit::app(1, false);
        app.ui.dialog = Some(Dialog::new(id, fields));
        kit::harness(app)
    }

    /// Regression: unticking a menu item hides it through `window.hideMenuItem`, and the search narrows the list.
    #[test]
    fn menus_search_and_untick_hide_the_item() {
        let (menu, label) = crate::menus::all_menu_items().into_iter().next().expect("the menus have items");
        let mut h = open("menus", json!({}));
        let _ = h.get_by_role_and_label(Role::Dialog, "Menu Customization");
        kit::type_and_commit(&mut h, "Search", 0, &label);
        let name = format!("{menu} \u{203a} {label}");
        kit::click(&mut h, CHECK, &name, 0);
        let key = crate::menus::menu_key(&menu, &label);
        // `window.hideMenuItem` is an interface command: it changes the app's hidden items, not the document's journal.
        assert!(h.state().ui.hidden_menu_items.contains(&key), "unticking hides the item");
        kit::click(&mut h, CHECK, &name, 0);
        assert!(!h.state().ui.hidden_menu_items.contains(&key), "ticking it again shows it");
    }

    fn import_fields() -> Value {
        json!({"path": "/tmp/story.docx", "removeStyles": false, "styleConflicts": "useExisting", "conflicts": ["Body"], "styles": ["Heading 1"], "map": {}})
    }

    /// Regression: Import Options keeps the conflict choice and the style mapping in the same fields, and hides both when
    /// the styles are removed.
    #[test]
    fn import_options_choose_conflicts_and_map_styles() {
        let mut h = open("importOptions", import_fields());
        let _ = h.get_by_role_and_label(Role::Dialog, "Import Options");
        let _ = h.get_by_label("1 conflict(s): Body");
        kit::click(&mut h, RADIO, "Redefine Document Style", 0);
        assert_eq!(kit::draft(&h).s("styleConflicts"), "redefine");
        kit::pick(&mut h, "Heading 1", designcraft_doc::BASIC_PARAGRAPH);
        assert_eq!(kit::draft(&h).fields["map"]["Heading 1"], designcraft_doc::BASIC_PARAGRAPH);
        kit::pick(&mut h, "Heading 1", "(import)");
        assert!(kit::draft(&h).fields["map"].get("Heading 1").is_none(), "(import) takes the mapping away");
        kit::click(&mut h, CHECK, "Remove Styles and Formatting from Text and Tables", 0);
        assert!(kit::draft(&h).b("removeStyles"));
        assert!(h.query_by_label("Style Name Conflicts").is_none(), "the style options go with the choice");
        kit::click(&mut h, BUTTON, "Cancel", 0);
        assert!(h.state().ui.dialog.is_none());
    }

    /// Regression: Place Contact Sheet refuses a columns count that is no whole number, keeps what was typed and says why.
    #[test]
    fn contact_sheet_refuses_a_bad_count_and_keeps_the_dialog() {
        let mut h = open("contactSheet", json!({}));
        let _ = h.get_by_role_and_label(Role::Dialog, "Place Contact Sheet");
        kit::type_and_commit(&mut h, "Columns", 0, "x");
        kit::type_and_commit(&mut h, "Gutter", 0, "9pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        let d = kit::draft(&h);
        assert_eq!((d.id.as_str(), d.s("columns"), d.s("gutter")), ("contactSheet", "x".to_owned(), "9pt".to_owned()));
        let _ = h.get_by_label("Columns must be a whole number");
    }

    /// Regression: Place PDF takes the crop by name, and a page that is not a single number is refused with the reason
    /// while the dialog stays open.
    #[test]
    fn pdf_import_picks_the_crop_and_refuses_a_page_range() {
        let mut h = open("pdfImport", json!({"path": "/tmp/a.pdf", "pages": 3, "page": "1", "crop": "crop"}));
        let _ = h.get_by_role_and_label(Role::Dialog, "Place PDF");
        kit::pick(&mut h, "Crop to:", "Trim");
        assert_eq!(kit::draft(&h).s("crop"), "trim");
        kit::type_and_commit(&mut h, "Page (1\u{2013}3):", 0, "2-3");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert_eq!(kit::draft(&h).id, "pdfImport", "the dialog stays");
        let _ = h.get_by_label("Enter a single page number; one page is placed at a time");
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        assert!(h.state().ui.dialog.is_none(), "Escape cancels");
    }

    /// OK places the workbook into the document the dialog opened on: after a switch to another document it is
    /// refused, the dialog stays, and switching back lets it place.
    #[test]
    fn spreadsheet_import_options_place_only_into_their_own_document() {
        use std::io::Write;
        let content = r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet><table:table table:name="S"><table:table-row><table:table-cell office:value-type="string"><text:p>a</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.start_file("mimetype", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        z.write_all(b"application/vnd.oasis.opendocument.spreadsheet").unwrap();
        z.start_file("content.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(content.as_bytes()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.ods");
        std::fs::write(&path, z.finish().unwrap().into_inner()).unwrap();

        let mut app = kit::app(1, false);
        crate::menus::run_ui(&mut app, "app.placeWithOptions", &json!({"path": path.to_string_lossy()})).unwrap().unwrap();
        let stories = |app: &DesignApp, i: usize| app.session.documents()[i].doc.stories.len();
        let before = (stories(&app, 0), {
            app.run("file.new", json!({})).unwrap();
            stories(&app, 1)
        });
        let other = crate::dialogs::confirm(&mut app);
        assert!(other.is_err() && stories(&app, 1) == before.1, "nothing lands in the other document: {other:?}");
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("spreadsheetImportOptions"), "the dialog stays");
        app.run("file.activate", json!({"index": 0})).unwrap();
        crate::dialogs::confirm(&mut app).unwrap();
        assert!(stories(&app, 0) > before.0, "back on its document, OK places");
    }

    /// A picked range name whose cells equal the sheet's used range keeps its bounds; the used range the dialog filled
    /// in leaves the range to the engine, which takes in the pictures past the cells.
    #[test]
    fn a_picked_range_name_keeps_its_bounds_at_the_used_range() {
        let names = json!([{"name": "Report", "sheet": null, "range": "Main!A1:B2"}, {"name": "Report", "sheet": "Main", "range": "Main!C1:C2"}]);
        let mut d = Dialog::new(
            "spreadsheetImportOptions",
            json!({"sheets": [{"name": "Main", "usedRange": "A1:B2"}], "names": names, "sheet": "Main", "range": "A1:B2"}),
        );
        assert_eq!(range_param(&d, "A1:B2"), Value::Null, "the filled-in used range");
        let entry = entries(&d, "names").swap_remove(0);
        pick_name(&mut d, &entry);
        let range = d.s("range");
        assert_eq!(range_param(&d, &range), json!(range), "the picked name's cells");
    }

    /// A name a chart sheet keeps (not in the Sheet list) puts the worksheet and cells it names in, never the chart
    /// sheet, which placing would refuse.
    #[test]
    fn a_range_name_kept_by_a_chart_sheet_chooses_the_worksheet_it_names() {
        let names = json!([{"name": "Totals", "sheet": "Chart1", "range": "Data!A1:B2"}]);
        let mut d = Dialog::new(
            "spreadsheetImportOptions",
            json!({"sheets": [{"name": "Main", "usedRange": "A1:C3"}, {"name": "Data", "usedRange": "A1:B9"}], "names": names, "sheet": "Main", "range": "A1:C3"}),
        );
        let entry = entries(&d, "names").swap_remove(0);
        pick_name(&mut d, &entry);
        assert_eq!((d.s("sheet"), d.s("range")), ("Data".to_owned(), "A1:B2".to_owned()));
    }
}
