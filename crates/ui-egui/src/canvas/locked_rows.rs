//! Repeated header and footer rows of a table that continues across frames are locked: the Type
//! tool shows the not-allowed cursor over them with a tooltip saying where the row is edited. A
//! text cursor in a row hidden by Skip First or Skip Last shows no caret, and the status bar says
//! why.

use designcraft_doc::{CellAddr, StoryId};
use designcraft_tools::Cursor;
use egui::Pos2;

use super::Xf;
use crate::DesignApp;

/// `c`, the tool's cursor at screen point `p`, as the lock over a repeated row: a text cursor
/// there becomes the not-allowed cursor and the canvas response gets the lock text as its
/// tooltip (after egui's usual hover delay). Other cursors pass through.
pub(super) fn lock_cursor(app: &DesignApp, resp: &egui::Response, xf: &Xf, p: Pos2, c: Cursor) -> Cursor {
    if c != Cursor::Text {
        return c;
    }
    let Some(text) = app.session.repeated_row_at(xf.to_canvas(p), xf.zoom) else { return c };
    resp.clone().on_hover_text_at_pointer(crate::i18n::tr(&app.ui.language, text));
    Cursor::NotAllowed
}

/// Puts "This row is hidden by Skip First" (or Skip Last) in the status bar once, when the text
/// cursor moves into such a row, and says it through the live region. The same row of another
/// document, or the same row hidden for the other reason, is a new note.
pub(super) fn note_hidden_row(app: &mut DesignApp, ctx: &egui::Context) {
    let id = egui::Id::unique("canvas_hidden_row").with(app.pane);
    let note = app.session.hidden_row_note();
    let doc = app.session.active().map(|st| st.uid);
    let at = note.zip(doc).map(|((story, c, text), doc)| (doc, story, c, text));
    let last: Option<(u64, StoryId, CellAddr, &'static str)> = ctx.data(|d| d.get_temp(id)).flatten();
    if at == last {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, at));
    if let Some((_, _, text)) = note {
        let text = crate::i18n::tr(&app.ui.language, text).to_string();
        app.status_announced(text);
    }
}
