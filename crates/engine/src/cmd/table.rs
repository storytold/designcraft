//! Table menu: create, convert, insert/delete rows and columns, merge, cell/row/column options,
//! table options and cell selection.
//!
//! Commands target the table at the text selection (a caret in a cell or next to a table anchor),
//! the selected cells, or an explicit `{story, table}`; `rows: [a, b]` / `cols: [a, b]` (or `row` /
//! `col`) narrow the cell range (default: the selected cells, else the caret's cell, else the
//! whole table).

use designcraft_compose as compose;
use designcraft_doc::story::floor_char_boundary;
use designcraft_doc::{
    AltFills, CellAddr, CellRange, CellStroke, DiagonalLines, Document, RowHeightMode, RowKind, Selection, StoryId, StrokeType, Table, TableSel,
    TextSel, VerticalJustification,
};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, f64_or, has_doc, has_text, ok, str_param, table_story};
use crate::{Result, Session};

mod caption;
mod cell;
mod clear;
mod content;
mod layout;
mod navigate;
mod options;
mod paste;
mod redefine;
mod registry;
mod selection;
mod sizing;
mod structure;
mod style_overrides;
mod styles;
mod target;
mod tracks;

pub(crate) use cell::check_stroke_edges;
pub(crate) use clear::clear_cells;
pub(crate) use content::{cell_graphic, fit_in_cell};
pub(crate) use navigate::{Arrow, extend_cells, leave_cell};
pub(crate) use options::overset_owners;
pub use registry::specs;
pub(crate) use selection::{GRAPHIC_CELL_HOLDS_NO_TEXT, is_graphic_cell, one_selected_cell_to_text, step_cell};
pub(crate) use sizing::composed_row_heights;
pub(crate) use sizing::start_caret_row;
pub use sizing::{MAX_TRACK, MIN_TRACK};
pub use structure::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_CONVERTED_CELLS, MAX_HEADER_FOOTER_ROWS, insert_row_height};
pub(crate) use styles::{
    change_document_tables, check_no_loop, check_renames_no_loop, delete_cell_style, delete_table_style, rename_cell_style, rename_table_style,
};
pub(crate) use tracks::gesture_change;
pub use tracks::{TableGesture, duplicated_tracks, selected_table_size};
