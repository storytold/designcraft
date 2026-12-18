//! Special Characters panel: the special characters of the Type menu in three sections (Special Characters, White
//! Space, Break Characters). The hidden ones are drawn as Show Hidden Characters draws them. A list shows each
//! character with its name next to it; a grid shows the characters alone and the name of the selected one in the line
//! under it. Click selects a character; double-click (or Enter on a focused one) inserts it at the text cursor.

use designcraft_compose::hidden::{BreakKind, FixedSpace as F, MarkKind};
use designcraft_doc::story;
use egui::{Align2, FontId, Rect, Sense, vec2};
use serde_json::json;

use craft_ui_widgets::contract::Show as _;
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::style::TypeRole;

use crate::DesignApp;
use crate::canvas::hidden_marks::paint_sample;
use crate::theme::Tokens;

/// The side of a grid cell, and of the sample in a list row.
const CELL: f32 = 36.0;
const ROW: f32 = 40.0;
/// The height kept under the characters for the info line, the hint and the room below them.
const FOOTER: f32 = 56.0;

/// The command that switches the view: `{view: "list" | "grid"}`. The panel menu's rows run it.
pub const VIEW_COMMAND: &str = "window.specialCharactersView";

/// The panel menu's rows: List and Grid, as commands on the framework's board.
pub fn menu_rows() -> Vec<craft_ui_widgets::menu::PanelRow> {
    use craft_keymap::CommandRef;
    use craft_ui_widgets::menu::PanelRow;
    ["list", "grid"].map(|view| PanelRow::Command(CommandRef::with_params(VIEW_COMMAND, json!({ "view": view })))).into()
}

/// The command definitions for the board, labelled in `lang`, and which of them is checked: the current view.
pub fn view_defs(lang: &str) -> Vec<craft_keymap::CommandDef> {
    use craft_keymap::{CommandDef, CommandKind, CommandRef, Dispatch, Scope};
    [("list", "List"), ("grid", "Grid")]
        .map(|(view, label)| {
            CommandDef::new(CommandRef::with_params(VIEW_COMMAND, json!({ "view": view })), crate::i18n::tr(lang, label), Scope::app())
                .with_kind(CommandKind::Radio { group: Some("specialCharactersView".into()) })
                .with_dispatch(Dispatch::App)
        })
        .into()
}

/// The view a fired command asks for, as the `grid` flag.
pub fn view_is_grid(params: &serde_json::Value) -> Option<bool> {
    match params.get("view").and_then(serde_json::Value::as_str)? {
        "list" => Some(false),
        "grid" => Some(true),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Special,
    WhiteSpace,
    Break,
}

impl Section {
    const ALL: [Section; 3] = [Section::Special, Section::WhiteSpace, Section::Break];

    fn title(self) -> &'static str {
        match self {
            Section::Special => "Special Characters",
            Section::WhiteSpace => "White Space",
            Section::Break => "Break Characters",
        }
    }
}

/// How a character is drawn: as the canvas marks it, as the character itself, or as a short label for one that has
/// no shape of its own (generated text).
enum Look {
    Mark(MarkKind),
    Glyph,
    Label(&'static str),
}

/// One character: its section, name and look. A marker is put in the text by its own command (an index entry, an
/// anchored object), so the panel shows it and does not insert it.
struct Entry {
    section: Section,
    ch: char,
    name: &'static str,
    look: Look,
    insertable: bool,
}

fn entry(section: Section, ch: char, name: &'static str, look: Look) -> Entry {
    Entry { section, ch, name, look, insertable: true }
}

fn marker(ch: char, name: &'static str, kind: MarkKind) -> Entry {
    Entry { section: Section::Special, ch, name, look: Look::Mark(kind), insertable: false }
}

/// The characters of the Type menu's Insert Special Character, Insert White Space and Insert Break Character menus,
/// in sections. The Special Characters section starts with the menu's symbols and page-number markers, then the hyphens,
/// dashes and quotation marks, then the characters the canvas marks. The White Space section is not in the menu's
/// order: the word space, the em and en spaces, the ideographic space, then the thin fractions of an em (third to hair),
/// the figure, punctuation and flush spaces, and last the nonbreaking and zero-width spaces.
fn entries() -> Vec<Entry> {
    use Look::{Glyph, Label, Mark};
    use MarkKind::*;
    use Section::{Break as B, Special as S, WhiteSpace as W};
    vec![
        entry(S, '\u{2022}', "Bullet Character", Glyph),
        entry(S, '\u{a9}', "Copyright Symbol", Glyph),
        entry(S, '\u{2026}', "Ellipsis", Glyph),
        entry(S, '\u{b6}', "Paragraph Symbol", Glyph),
        entry(S, '\u{ae}', "Registered Trademark Symbol", Glyph),
        entry(S, '\u{a7}', "Section Symbol", Glyph),
        entry(S, '\u{2122}', "Trademark Symbol", Glyph),
        entry(S, story::PAGE_NUMBER, "Current Page Number", Label("#")),
        entry(S, story::NEXT_PAGE_NUMBER, "Next Page Number", Label("#+1")),
        entry(S, story::PREV_PAGE_NUMBER, "Previous Page Number", Label("#\u{2212}1")),
        entry(S, story::SECTION_MARKER, "Section Marker", Label("Sec")),
        entry(S, '\u{2014}', "Em Dash", Glyph),
        entry(S, '\u{2013}', "En Dash", Glyph),
        entry(S, designcraft_compose::shape::SOFT_HYPHEN, "Discretionary Hyphen", Mark(DiscretionaryHyphen)),
        entry(S, '\u{2011}', "Nonbreaking Hyphen", Mark(HyphenBar)),
        entry(S, '\u{201c}', "Double Left Quotation Marks", Glyph),
        entry(S, '\u{201d}', "Double Right Quotation Marks", Glyph),
        entry(S, '\u{2018}', "Single Left Quotation Mark", Glyph),
        entry(S, '\u{2019}', "Single Right Quotation Mark", Glyph),
        entry(S, '"', "Straight Double Quotation Marks", Glyph),
        entry(S, '\'', "Straight Single Quotation Mark (Apostrophe)", Glyph),
        entry(S, '\t', "Tab", Mark(Tab)),
        entry(S, story::RIGHT_INDENT_TAB, "Right Indent Tab", Mark(RightIndentTab)),
        entry(S, story::INDENT_HERE, "Indent to Here", Mark(IndentHere)),
        entry(S, '\u{200E}', "Left-to-Right Mark", Mark(LeftToRightMark)),
        entry(S, '\u{200F}', "Right-to-Left Mark", Mark(RightToLeftMark)),
        entry(S, '\u{200C}', "Zero Width Non-Joiner", Mark(NonJoiner)),
        marker(designcraft_doc::OBJECT_MARK, "Anchored Object Marker", Anchored),
        marker(designcraft_doc::INDEX_MARK, "Index Marker", Index),
        marker(designcraft_doc::ANCHOR_MARK, "Destination Marker", Destination),
        marker(designcraft_doc::NOTE_MARK, "Note Marker", Note),
        marker(story::TABLE_ANCHOR, "Table Anchor", TableAnchor),
        marker(designcraft_compose::shape::HIDDEN, "Hidden Conditional Text", Hidden),
        entry(W, ' ', "Word Space", Mark(Dot)),
        entry(W, '\u{2003}', "Em Space", Mark(FixedSpace(F::Em))),
        entry(W, '\u{2002}', "En Space", Mark(FixedSpace(F::En))),
        entry(W, '\u{3000}', "Ideographic Space", Mark(FixedSpace(F::Ideographic))),
        entry(W, '\u{2004}', "Third Space", Mark(FixedSpace(F::Third))),
        entry(W, '\u{2005}', "Quarter Space", Mark(FixedSpace(F::Quarter))),
        entry(W, '\u{2006}', "Sixth Space", Mark(FixedSpace(F::Sixth))),
        entry(W, '\u{2009}', "Thin Space", Mark(FixedSpace(F::Thin))),
        entry(W, '\u{200A}', "Hair Space", Mark(FixedSpace(F::Hair))),
        entry(W, '\u{2007}', "Figure Space", Mark(FixedSpace(F::Figure))),
        entry(W, '\u{2008}', "Punctuation Space", Mark(FixedSpace(F::Punctuation))),
        entry(W, '\u{2001}', "Flush Space", Mark(FixedSpace(F::Flush))),
        entry(W, '\u{A0}', "Nonbreaking Space", Mark(Caret { dot: false })),
        entry(W, '\u{202F}', "Nonbreaking Space (Fixed Width)", Mark(Caret { dot: true })),
        entry(W, '\u{200B}', "Zero Width Space", Mark(DottedLine)),
        entry(B, story::COLUMN_BREAK, "Column Break", Mark(Break(BreakKind::Column))),
        entry(B, story::FRAME_BREAK, "Frame Break", Mark(Break(BreakKind::Frame))),
        entry(B, story::PAGE_BREAK, "Page Break", Mark(Break(BreakKind::Page))),
        entry(B, story::ODD_PAGE_BREAK, "Odd Page Break", Mark(Break(BreakKind::OddPage))),
        entry(B, story::EVEN_PAGE_BREAK, "Even Page Break", Mark(Break(BreakKind::EvenPage))),
        entry(B, '\n', "Paragraph Return", Mark(Pilcrow)),
        entry(B, story::FORCED_LINE_BREAK, "Forced Line Break", Mark(ForcedBreak)),
    ]
}

/// "Name — U+0041": the info line and a cell's accessible name.
fn label(language: &str, e: &Entry) -> String {
    crate::i18n::tr(language, "{name} — U+{code}")
        .replace("{name}", crate::i18n::tr(language, e.name))
        .replace("{code}", &format!("{:04X}", e.ch as u32))
}

/// The info line for the selected entry, or the hint when none is selected.
fn info_line(language: &str, selected: Option<&Entry>) -> String {
    let Some(e) = selected else {
        return crate::i18n::tr(language, "Select a character to see its name and code point").to_owned();
    };
    let line = label(language, e);
    if e.insertable { line } else { format!("{line} — {}", crate::i18n::tr(language, "inserted by its own command")) }
}

/// Draw `e` centred in `cell`.
fn paint_entry(painter: &egui::Painter, cell: Rect, e: &Entry, color: egui::Color32) {
    match &e.look {
        Look::Mark(kind) => paint_sample(painter, cell, kind, color),
        Look::Glyph => {
            painter.text(cell.center(), Align2::CENTER_CENTER, e.ch.to_string(), FontId::proportional(cell.height() * 0.55), color);
        }
        Look::Label(text) => {
            painter.text(cell.center(), Align2::CENTER_CENTER, text, FontId::proportional(cell.height() * 0.3), color);
        }
    }
}

/// What a pass over the panel did: the character selected, and the one to insert.
struct Pass {
    selected: Option<char>,
    insert: Option<char>,
}

/// Where the panel notes the cell that has keyboard focus, for [`cell_has_focus`].
fn focused_cell_id() -> egui::Id {
    egui::Id::unique("special_characters_focused_cell")
}

/// True while a cell of the panel has keyboard focus. The canvas may run before the panel draws, so it asks this to
/// leave the keys (Enter inserts the character) to the cell instead of reading them as typing in the story.
pub(crate) fn cell_has_focus(ctx: &egui::Context) -> bool {
    let noted = ctx.data(|d| d.get_temp::<egui::Id>(focused_cell_id()));
    noted.is_some() && ctx.memory(|m| m.focused()) == noted
}

/// One interactive cell over `rect`: its character is selected by a click and inserted by a double-click or Enter.
fn interact(ui: &mut egui::Ui, id: egui::Id, rect: Rect, lang: &str, e: &Entry, pass: &mut Pass) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, id, Sense::click());
    if resp.gained_focus() {
        // A cell reached by the keyboard comes into view.
        resp.scroll_to_me(None);
    }
    let name = label(lang, e);
    let is_selected = pass.selected == Some(e.ch);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_selected, name.clone()));
    let resp = resp.on_hover_text(name);
    if is_selected {
        ui.painter().rect_filled(rect, 0.0, t.row_selected);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, t.hover);
    }
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(focused_cell_id(), resp.id));
        ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    }
    if resp.clicked() {
        pass.selected = Some(e.ch);
    }
    // The Enter is taken here, so a reader that runs after the panel does not also see it; the canvas, which may run
    // before, skips its keys while a cell has focus.
    let enter = resp.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    if (resp.double_clicked() || enter) && e.insertable {
        pass.selected = Some(e.ch);
        pass.insert = Some(e.ch);
    }
    resp
}

fn grid(ui: &mut egui::Ui, id: egui::Id, lang: &str, items: &[&Entry], pass: &mut Pass) {
    let t = Tokens::get(ui.ctx());
    let cols = (((ui.available_width() - 14.0) / CELL).floor() as usize).max(1);
    let rows = items.len().div_ceil(cols);
    let (area, _) = ui.allocate_exact_size(vec2(cols as f32 * CELL, rows as f32 * CELL), Sense::hover());
    ui.painter().rect_filled(area, 0.0, t.input);
    for (i, e) in items.iter().enumerate() {
        let cell = Rect::from_min_size(area.min + vec2((i % cols) as f32 * CELL, (i / cols) as f32 * CELL), vec2(CELL, CELL));
        interact(ui, id.with(e.ch as u32), cell, lang, e, pass);
        paint_entry(ui.painter(), cell, e, t.text_strong);
        ui.painter().rect_stroke(cell, 0.0, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    }
}

fn list(ui: &mut egui::Ui, id: egui::Id, lang: &str, items: &[&Entry], pass: &mut Pass) {
    let t = Tokens::get(ui.ctx());
    let (name_font, code_font) = (egui::TextStyle::Body.resolve(ui.style()), egui::TextStyle::Small.resolve(ui.style()));
    for e in items {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let selected = pass.selected == Some(e.ch);
        interact(ui, id.with(e.ch as u32), row, lang, e, pass);
        let sample = Rect::from_min_size(row.min + vec2(2.0, (ROW - CELL) / 2.0), vec2(CELL, CELL));
        paint_entry(ui.painter(), sample, e, t.text_strong);
        let x = sample.max.x + 8.0;
        let name = crate::i18n::tr(lang, e.name);
        let code = format!("U+{:04X}", e.ch as u32);
        let (name_at, detail_at) = (row.min.y + ROW * 0.36, row.min.y + ROW * 0.72);
        ui.painter().text(egui::pos2(x, name_at), Align2::LEFT_CENTER, name, name_font.clone(), t.text);
        let detail = if e.insertable { code } else { format!("{code} — {}", crate::i18n::tr(lang, "inserted by its own command")) };
        // The dim colour is too faint on the selected row's fill.
        let detail_color = if selected { t.text_strong } else { t.text_dim };
        ui.painter().text(egui::pos2(x, detail_at), Align2::LEFT_CENTER, detail, code_font.clone(), detail_color);
        ui.painter().hline(row.x_range(), row.max.y, egui::Stroke::new(1.0, t.border));
    }
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let lang = app.ui.language.clone();
    let id = egui::Id::unique("special_characters_panel");
    let as_grid = app.ui.special_characters_grid;
    let mut pass = Pass { selected: ui.data(|d| d.get_temp::<Option<char>>(id)).flatten(), insert: None };
    let entries = entries();

    // The characters fill the panel's height; the info line and the hint stay under them.
    let room = ui.available_height();
    let height = if room.is_finite() { (room - FOOTER).max(120.0) } else { 360.0 };
    egui::ScrollArea::vertical().id_salt("special_characters_scroll").max_height(height).auto_shrink([false, false]).show(ui, |ui| {
        for section in Section::ALL {
            let items: Vec<&Entry> = entries.iter().filter(|e| e.section == section).collect();
            Text::new(crate::i18n::tr(&lang, section.title()).to_owned()).role(TypeRole::BodyStrong).show(ui);
            if as_grid {
                grid(ui, id, &lang, &items, &mut pass);
            } else {
                list(ui, id, &lang, &items, &mut pass);
            }
            ui.add_space(6.0);
        }
    });

    if as_grid {
        let current = pass.selected.and_then(|c| entries.iter().find(|e| e.ch == c));
        let info = Text::new(info_line(&lang, current)).show(ui);
        // A change of the selected character is announced.
        ui.ctx().accesskit_node_builder(info.id, |b| b.set_live(egui::accesskit::Live::Polite));
    }
    Text::new(crate::i18n::tr(&lang, "Click to select, double-click to insert at the text cursor").to_owned())
        .role(TypeRole::Caption)
        .shade(Shade::Muted)
        .show(ui);
    ui.add_space(8.0);

    if let Some(c) = pass.insert
        && let Err(e) = app.run("text.insert", json!({"text": c.to_string(), "raw": true}))
    {
        app.status_error("Special Characters", e);
    }
    ui.data_mut(|d| d.insert_temp(id, pass.selected));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character the canvas marks as hidden has a place in the panel, so a new mark is not missed.
    #[test]
    fn lists_every_character_the_canvas_marks() {
        let listed: Vec<char> = entries().iter().map(|e| e.ch).collect();
        for c in (0..0x3100u32).chain(0xE000..0xE020).filter_map(char::from_u32) {
            if let Some(kind) = designcraft_compose::hidden::mark_for(c) {
                assert!(
                    listed.contains(&c) || matches!(kind, MarkKind::StoryEnd | MarkKind::Tint),
                    "U+{:04X} ({kind:?}) is not in the Special Characters panel",
                    c as u32
                );
            }
        }
    }
}
