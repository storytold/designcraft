//! What the selection is in, read the same way by every surface that adapts to it (the Control bar's table mode).

use crate::state::ControlBarMode;
use designcraft_doc::StoryId;

/// The table the selection is in: `story` holds table `table` (the innermost one for a nested table), and `cells`
/// says whether cells are selected rather than only the caret placed in a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableContext {
    /// The document's uid and identity epoch: story and table ids repeat across documents.
    pub doc: (u64, u64),
    pub story: StoryId,
    pub table: u64,
    pub cells: bool,
}

/// The table context of the active document's selection: cells selected, or text (caret or range) in a cell that is
/// not footnote text. The tool plays no part, and a caret next to an inline table is not in it. The Page tool's own
/// mode is the Control bar's concern, not this one's. A selection naming a table the document no longer holds is in no
/// table, so the bar falls back to the mode of the rest of the selection.
pub(crate) fn table_context(app: &crate::DesignApp) -> Option<TableContext> {
    let st = app.session.active()?;
    let doc = (st.uid, st.identity_epoch);
    let found = if let Some(cells) = st.selection.cells {
        TableContext { doc, story: cells.story, table: cells.table, cells: true }
    } else {
        let text = st.selection.text?;
        // Footnote text is addressed as a cell too, but isn't in a table.
        let cell = text.cell.filter(|c| c.footnote_id().is_none())?;
        TableContext { doc, story: text.story, table: cell.table, cells: false }
    };
    st.doc.story(found.story)?.find_table(found.table)?;
    Some(found)
}

impl TableContext {
    /// What a mode choice is kept for: this table of this document.
    pub(crate) fn key(&self) -> ((u64, u64), StoryId, u64) {
        (self.doc, self.story, self.table)
    }
}

/// The controls the Control panel shows for the selection: the Page tool's own; in a table, the mode chosen for that
/// table with the mode strip, else table for cells and text for the caret; outside a table, text with the Type tools
/// or a text selection, else object. `ui.inspect`, the panel's menu and its drawing all read it, so they agree.
pub(crate) fn control_bar_mode(app: &crate::DesignApp) -> ControlBarMode {
    if app.session.tool_id() == "page" {
        return ControlBarMode::Page;
    }
    if let Some(t) = table_context(app) {
        let table = match app.ui.control_bar_table_choice {
            Some((key, choice)) if key == t.key() => choice,
            _ => t.cells,
        };
        return if table { ControlBarMode::Table } else { ControlBarMode::Text };
    }
    let text = matches!(app.session.tool_id(), "type" | "verticalType") || app.session.active().is_some_and(|d| d.selection.text.is_some());
    if text { ControlBarMode::Text } else { ControlBarMode::Object }
}

/// Drops the mode chosen for a table once the selection is no longer in that table, so coming back to it, or to
/// another table, starts again from the selection.
pub(crate) fn settle_table_choice(app: &mut crate::DesignApp) {
    let Some((key, _)) = app.ui.control_bar_table_choice else { return };
    if !table_context(app).is_some_and(|t| t.key() == key) {
        app.ui.control_bar_table_choice = None;
    }
}
