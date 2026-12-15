//! Hidden Characters panel: the characters that are not visible on the page (spaces, breaks, tabs,
//! hyphens, joiners and markers), each drawn as Show Hidden Characters draws it. Click selects a
//! character and fills the info line; double-click (or Enter on a focused cell) inserts it at the
//! text cursor, as the Glyphs panel does with a click.

use designcraft_compose::hidden::{BreakKind, FixedSpace as F, MarkKind};
use designcraft_doc::story;
use egui::{Sense, vec2};
use serde_json::json;

use crate::DesignApp;
use crate::canvas::hidden_marks::paint_sample;
use crate::theme::Tokens;

const CELL: f32 = 36.0;

/// One hidden character: how it is drawn, its name and its character. A marker is put in the text by its own
/// command (an index entry, an anchored object), so the panel shows it and does not insert it.
struct Entry {
    ch: char,
    name: &'static str,
    kind: MarkKind,
    insertable: bool,
}

fn entry(ch: char, name: &'static str, kind: MarkKind) -> Entry {
    Entry { ch, name, kind, insertable: true }
}

fn marker(ch: char, name: &'static str, kind: MarkKind) -> Entry {
    Entry { ch, name, kind, insertable: false }
}

/// Every hidden character the canvas marks, in the order of the Insert Special Character menus: spaces, hyphens and
/// joiners, tabs and breaks, then markers.
fn entries() -> Vec<Entry> {
    use MarkKind::*;
    vec![
        entry(' ', "Word Space", Dot),
        entry('\u{2003}', "Em Space", FixedSpace(F::Em)),
        entry('\u{2002}', "En Space", FixedSpace(F::En)),
        entry('\u{3000}', "Ideographic Space", FixedSpace(F::Ideographic)),
        entry('\u{2004}', "Third Space", FixedSpace(F::Third)),
        entry('\u{2005}', "Quarter Space", FixedSpace(F::Quarter)),
        entry('\u{2006}', "Sixth Space", FixedSpace(F::Sixth)),
        entry('\u{2009}', "Thin Space", FixedSpace(F::Thin)),
        entry('\u{200A}', "Hair Space", FixedSpace(F::Hair)),
        entry('\u{2007}', "Figure Space", FixedSpace(F::Figure)),
        entry('\u{2008}', "Punctuation Space", FixedSpace(F::Punctuation)),
        entry('\u{2001}', "Flush Space", FixedSpace(F::Flush)),
        entry('\u{A0}', "Nonbreaking Space", Caret { dot: false }),
        entry('\u{202F}', "Nonbreaking Space (Fixed Width)", Caret { dot: true }),
        entry('\u{2011}', "Nonbreaking Hyphen", HyphenBar),
        entry(designcraft_compose::shape::SOFT_HYPHEN, "Discretionary Hyphen", DiscretionaryHyphen),
        entry('\u{200B}', "Zero Width Space", DottedLine),
        entry('\u{200C}', "Zero Width Non-Joiner", NonJoiner),
        entry('\t', "Tab", Tab),
        entry(story::RIGHT_INDENT_TAB, "Right Indent Tab", RightIndentTab),
        entry(story::INDENT_HERE, "Indent to Here", IndentHere),
        entry(story::FORCED_LINE_BREAK, "Forced Line Break", ForcedBreak),
        entry('\n', "Paragraph Break", Pilcrow),
        entry(story::COLUMN_BREAK, "Column Break", Break(BreakKind::Column)),
        entry(story::FRAME_BREAK, "Frame Break", Break(BreakKind::Frame)),
        entry(story::PAGE_BREAK, "Page Break", Break(BreakKind::Page)),
        entry(story::ODD_PAGE_BREAK, "Odd Page Break", Break(BreakKind::OddPage)),
        entry(story::EVEN_PAGE_BREAK, "Even Page Break", Break(BreakKind::EvenPage)),
        marker(designcraft_doc::OBJECT_MARK, "Anchored Object Marker", Anchored),
        marker(designcraft_doc::INDEX_MARK, "Index Marker", Index),
        marker(designcraft_doc::ANCHOR_MARK, "Destination Marker", Destination),
        marker(designcraft_doc::NOTE_MARK, "Note Marker", Note),
        marker(story::TABLE_ANCHOR, "Table Anchor", TableAnchor),
        marker(designcraft_compose::shape::HIDDEN, "Hidden Conditional Text", Hidden),
    ]
}

/// The info line for the selected entry, or the hint when none is selected.
fn info_line(language: &str, selected: Option<&Entry>) -> String {
    let Some(e) = selected else {
        return crate::i18n::tr(language, "Select a character to see its name and code point").to_owned();
    };
    let line = crate::i18n::tr(language, "{name} — U+{code}")
        .replace("{name}", crate::i18n::tr(language, e.name))
        .replace("{code}", &format!("{:04X}", e.ch as u32));
    if e.insertable { line } else { format!("{line} — {}", crate::i18n::tr(language, "inserted by its own command")) }
}

/// The accessible name of a cell: the name and the code point.
fn cell_name(language: &str, e: &Entry) -> String {
    crate::i18n::tr(language, "{name} — U+{code}")
        .replace("{name}", crate::i18n::tr(language, e.name))
        .replace("{code}", &format!("{:04X}", e.ch as u32))
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let lang = app.ui.language.clone();
    let t = Tokens::get(ui.ctx());
    let id = egui::Id::new("hidden_characters_panel");
    let mut selected: Option<char> = ui.data(|d| d.get_temp::<Option<char>>(id)).flatten();
    let entries = entries();
    let mut insert: Option<char> = None;

    let cols = (((ui.available_width() - 14.0) / CELL).floor() as usize).max(1);
    let rows = entries.len().div_ceil(cols);
    egui::ScrollArea::vertical().id_salt("hidden_characters_scroll").max_height(320.0).show(ui, |ui| {
        let (area, _) = ui.allocate_exact_size(vec2(cols as f32 * CELL, rows as f32 * CELL), Sense::hover());
        ui.painter().rect_filled(area, 0.0, t.input);
        for (i, e) in entries.iter().enumerate() {
            let cell = egui::Rect::from_min_size(area.min + vec2((i % cols) as f32 * CELL, (i / cols) as f32 * CELL), vec2(CELL, CELL));
            let resp = ui.interact(cell, id.with(i), Sense::click());
            let name = cell_name(&lang, e);
            let is_selected = selected == Some(e.ch);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, is_selected, name.clone()));
            let resp = resp.on_hover_text(name);
            if is_selected {
                ui.painter().rect_filled(cell, 0.0, t.row_selected);
            } else if resp.hovered() {
                ui.painter().rect_filled(cell, 0.0, t.hover);
            }
            paint_sample(ui.painter(), cell, &e.kind, t.text_strong);
            ui.painter().rect_stroke(cell, 0.0, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            if resp.has_focus() {
                ui.painter().rect_stroke(cell, 0.0, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            }
            if resp.clicked() {
                selected = Some(e.ch);
            }
            let enter = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (resp.double_clicked() || enter) && e.insertable {
                selected = Some(e.ch);
                insert = Some(e.ch);
            }
        }
    });

    let current = selected.and_then(|c| entries.iter().find(|e| e.ch == c));
    let info = ui.label(info_line(&lang, current));
    // A change of the selected character is announced.
    ui.ctx().accesskit_node_builder(info.id, |b| b.set_live(egui::accesskit::Live::Polite));
    ui.label(egui::RichText::new(crate::i18n::tr(&lang, "Click to select, double-click to insert at the text cursor")).small().color(t.text_dim));
    ui.add_space(8.0);

    if let Some(c) = insert
        && let Err(e) = app.run("text.insert", json!({"text": c.to_string(), "raw": true}))
    {
        app.status_error("Hidden Characters", e);
    }
    ui.data_mut(|d| d.insert_temp(id, selected));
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
                assert!(listed.contains(&c) || kind == MarkKind::StoryEnd, "U+{:04X} ({kind:?}) is not in the Hidden Characters panel", c as u32);
            }
        }
    }
}
