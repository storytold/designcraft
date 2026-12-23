use super::cell::{get_cell_diagonal, get_cell_options, get_cell_stroke, set_cell};
use super::clear::clear_cells;
use super::content::{drop_cells, place_graphic, sort_rows};
use super::layout::layout;
use super::navigate::{extend_selection, move_to_cell, select_cell};
use super::options::{get, options};
use super::paste::{has_track_copy, paste_after, paste_before};
use super::redefine::{can_redefine_cell, can_redefine_table, cell_redefine, table_redefine};
use super::selection::{go_to_row, has_header_columns, has_section_rows, move_rc, select, step_cell, toggle_selection};
use super::sizing::{distribute_cols, distribute_rows, resize_border, resize_table, set_col_width, set_keep_options, set_row_height};
use super::structure::{
    can_convert_cols, can_convert_rows, convert_cols, convert_from_text, convert_rows, convert_to_text, delete_cols, delete_rows, delete_table,
    insert, insert_col, insert_row, merge, split, unmerge,
};
use super::style_overrides::{cell_break_link, cell_clear_overrides, cell_clear_undefined, style_overrides, table_break_link, table_clear_overrides};
use super::styles::{
    cell_style_apply, cell_style_create, cell_style_delete, cell_style_duplicate, cell_style_edit, set_default, table_style_apply,
    table_style_create, table_style_delete, table_style_duplicate, table_style_edit,
};
use super::target::{edit_table, in_cell, in_table, in_table_or_ids, target};
use super::tracks::drag_tracks;
use super::{CommandSpec, RowKind, cmd, has_doc, has_text, json, ok};

pub fn specs() -> Vec<CommandSpec> {
    let mut v = style_specs();
    v.extend(table_specs());
    v
}

fn style_specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "style.cell.create",
            "New Cell Style…",
            [],
            None,
            "{name (trimmed; not empty and not in brackets as built-in styles are), fromSelection?: bool (the target cell's look), shortcut?: chord such as \"Cmd+Alt+1\" | \"\" (a chord belongs to one style of any kind), fill?: swatch, tint?: 0..1, insets?: n|[t,l,b,r]|{top?, left?, bottom?, right?} (0..1000 pt), vj?: top|center|bottom|justify, firstBaseline?: ascent|capHeight|leading|xHeight|fixed|emboxHeight, firstBaselineMin?: pt, stroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?} (all four edges; values as table.setCell's stroke), strokes?: {top?, left?, bottom?, right?} (each a stroke as stroke, over the default edge, or null to leave that edge out of the style; a dropped edge of a uniform stroke keeps the other three), paragraphStyle?, basedOn?: cell style name, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} → {name} — null for an attribute (an inset side included) leaves it out of the style",
            has_doc,
            |s, p| cell_style_create(s, p)
        ),
        cmd!(
            "style.cell.apply",
            "Apply Cell Style",
            [],
            None,
            "{name, clearOverrides?: bool, story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} — the target cells (the whole table when the cursor is in it); clearOverrides clears the cells' own values of the attributes the old or new style defines (they take the new style's value, or a new cell's where it leaves one open)",
            in_table,
            cell_style_apply
        ),
        cmd!(
            "style.cell.edit",
            "Cell Style Options…",
            [],
            None,
            "{name, rename?: new name (every use follows), basedOn?: a cell style that doesn't descend from this one, shortcut?: chord | \"\", fill?, tint?: 0..1, insets?: n|[t,l,b,r]|{top?, left?, bottom?, right?} (0..1000 pt), vj?: top|center|bottom|justify, firstBaseline?, firstBaselineMin?, stroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, strokes?: {top?, left?, bottom?, right?} (each a stroke as stroke, over the default edge, or null to leave that edge out of the style; a dropped edge of a uniform stroke keeps the other three), paragraphStyle?} → {name} — null removes an attribute (an inset side included); cells using the style follow (a rename or shortcut alone leaves their overrides); [None] can't be edited",
            has_doc,
            cell_style_edit
        ),
        cmd!(
            "style.cell.duplicate",
            "Duplicate Cell Style",
            [],
            None,
            "{name, to?: name of the copy (default \"<name> copy\"; made unique)} → {name}",
            has_doc,
            cell_style_duplicate
        ),
        cmd!(
            "style.cell.delete",
            "Delete Cell Style",
            [],
            None,
            "{name, replaceWith?: cell style (default [None], which keeps the cells' look), preserveFormatting?: bool (default true; read only with [None]: false returns the attributes the style set and a cell did not override to what the region styles its table style still gives it set, else to a new cell's values, paragraph styles kept)} — its cells, the table styles naming it and the styles based on it take the replacement; the styles based on it, and a replacement based on it, keep their look: each holds what it inherited and a new cell's values for what its new parent adds, and the cells on them stay as they are",
            has_doc,
            cell_style_delete
        ),
        cmd!(
            "style.table.create",
            "New Table Style…",
            [],
            None,
            "{name (trimmed; not empty and not in brackets as built-in styles are), basedOn?: table style name, header?, body?, footer?, leftColumn?, rightColumn?: cell style names, border?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, borders?: {top?, left?, bottom?, right?} (each a stroke as border, over the default edge, or null to leave that edge out of the style), altRows?, altCols?: {first, firstColor, firstTint?, next, nextColor, nextTint?, skipFirst?, skipLast?} (tints clamp to 0..1), rowStrokes?, columnStrokes?: {first, next, firstStroke?, nextStroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, skipFirst?, skipLast?}, spaceBefore?, spaceAfter?: pt (clamped to -1000..1000), shortcut?: chord text such as \"Cmd+Alt+1\" (a chord another style holds is refused; \"\" clears), fromSelection?: bool (the style starts from the target table's borders, fills, strokes and spacing), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target table; default: the selection)} → {name} — null for border, altRows, altCols, rowStrokes, columnStrokes, spaceBefore, spaceAfter or a region leaves it out of the style",
            has_doc,
            table_style_create
        ),
        cmd!(
            "style.table.apply",
            "Apply Table Style",
            [],
            None,
            "{name, clearOverrides?: bool, clearCellStyles?: bool, story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} — clearOverrides clears the table's and cells' own values of the options and attributes the old or new styles define (they take the new styles' values, or a new table's or cell's where they leave one open); clearCellStyles drops directly applied cell styles",
            in_table,
            table_style_apply
        ),
        cmd!(
            "style.table.edit",
            "Table Style Options…",
            [],
            None,
            "{name, rename?: new name (every use follows), basedOn?: a table style that doesn't descend from this one, header?, body?, footer?, leftColumn?, rightColumn?: cell style names, headerSameAsBody?, footerSameAsBody?, leftColumnSameAsBody?, rightColumnSameAsBody?: bool (the region takes the body's cell style), border?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, borders?: {top?, left?, bottom?, right?} (each a stroke as border, over the default edge, or null to leave that edge out of the style), altRows?, altCols?: {first, firstColor, firstTint?, next, nextColor, nextTint?, skipFirst?, skipLast?} (tints clamp to 0..1), rowStrokes?, columnStrokes?: {first, next, firstStroke?, nextStroke?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, skipFirst?, skipLast?}, spaceBefore?, spaceAfter?: pt (clamped to -1000..1000), shortcut?: chord text such as \"Cmd+Alt+1\" (a chord another style holds is refused; \"\" clears)} → {name} — null removes an attribute from the style; tables using the style follow (a rename or shortcut alone leaves their overrides)",
            has_doc,
            table_style_edit
        ),
        cmd!(
            "style.table.duplicate",
            "Duplicate Table Style",
            [],
            None,
            "{name, to?: name of the copy (default \"<name> copy\"; made unique)} → {name}",
            has_doc,
            table_style_duplicate
        ),
        cmd!(
            "style.table.delete",
            "Delete Table Style",
            [],
            None,
            "{name, replaceWith?: table style (default [Basic Table], which keeps the tables' look), preserveFormatting?: bool (default true; read only with [Basic Table]: false returns the options the style set and a table did not override to a new table's values, and strips the region cell styles it gave cells the same way)} — its tables and the styles based on it take the replacement; the styles based on it, and a replacement based on it, keep their look: each holds what it inherited and a new table's values for what its new parent adds, and the tables on them stay as they are → null, or {warnings: [text], lostLook} (as style.delete gives them) when a linked spreadsheet's table takes its look from it",
            has_doc,
            table_style_delete
        ),
        cmd!(
            "style.table.setDefault",
            "Set Default Table Style",
            [],
            None,
            "{name: a table style ([Basic Table] resets)} → {name} — the style table.insert and table.convertFromText apply when they name none",
            has_doc,
            set_default
        ),
        cmd!(
            "style.cell.redefine",
            "Redefine Cell Style",
            [],
            None,
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {name, attrs: [attribute names]} — the style of the first target cell takes that cell's values for the attributes it sets and the cell overrides (the paragraph style only when all the cell's paragraphs share one); cells using it or a style based on it take those attributes and keep their own others",
            can_redefine_cell,
            cell_redefine
        ),
        cmd!(
            "style.table.redefine",
            "Redefine Table Style",
            [],
            None,
            "{story?, table?} → {name, attrs: [attribute names]} — the target table's style ([Basic Table] for a table with none) takes the table's values for the options it sets and the table overrides; tables using it or a style based on it take those options and keep their cells and other options",
            can_redefine_table,
            table_redefine
        ),
        cmd!(
            "style.cell.clearOverrides",
            "Clear Overrides",
            [],
            None,
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n changed} — each target cell takes its styles' values for every attribute they define (direct style over the table style's region styles); an edited edge is cleared in the cell across it too; nothing to clear leaves no undo step",
            in_table,
            cell_clear_overrides
        ),
        cmd!(
            "style.table.clearOverrides",
            "Clear Overrides",
            [],
            None,
            "{story?, table?} → {changed: bool} — the target table takes its style's values for every option the style defines; cells are not touched; nothing to clear leaves no undo step",
            in_table,
            table_clear_overrides
        ),
        cmd!(
            "style.cell.clearUndefined",
            "Clear Attributes Not Defined By Style",
            [],
            None,
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n changed} — every attribute but the paragraph style that none of a target cell's styles defines takes a new cell's value; an edited edge is reset in the cell across it too; nothing to reset leaves no undo step",
            in_table,
            cell_clear_undefined
        ),
        cmd!(
            "style.cell.breakLink",
            "Break Link to Style",
            [],
            None,
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n} — target cells keep their look, lose their cell style and no longer follow the table style's region styles; error when no target cell has a cell style",
            in_table,
            cell_break_link
        ),
        cmd!(
            "style.table.breakLink",
            "Break Link to Style",
            [],
            None,
            "{story?, table?} → {} — the target table keeps its look and takes [No table style], so edits of its old style no longer reach it; error when it already has none",
            in_table,
            table_break_link
        ),
        cmd!(
            query "table.styleOverrides",
            "Table Style Overrides",
            [],
            None,
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {table: {style, overrides: [table option names]}, cells: {style: name | \"(Mixed)\", direct: whether `style` was applied to the cells themselves and not given by the table style | \"(Mixed)\", region: winning region style | null, overrides: [cell attribute names]}} — cell overrides are the union over the target cells; both lists in vocabulary order",
            in_table,
            style_overrides
        ),
    ]
}

fn table_specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "table.insert",
            "Create Table",
            [],
            // InDesign's Cmd+Alt+Shift+T opens the Insert Table dialog (`app.insertTableDialog`).
            None,
            "{rows?: body rows (4, at most 500), cols? | columns? (4, at most 200), headerRows? (0), footerRows? (0, each at most 100), headerColumns? (0 to columns - 1), headerColumnsSide?: left|right, tableStyle?: name | null ([Basic Table]; absent: the default table style), width? (default: the text column less the paragraph's indents), direction?: leftToRight|rightToLeft (default: the direction of the paragraph at the insertion point), rect?: [x0, y0, x1, y1] in spread coordinates, spread? (0)} — at the text insertion point, styled in the same step; in a table cell the table nests in that cell (at most 8 deep); with `rect`, in a new text frame that the table fills (no insertion point needed, `width` ignored, the result adds `frame`) → {story, table, parent: {table, row, col} | null, warnings?: [text] when the table doesn't show}",
            has_doc,
            insert
        ),
        cmd!(
            "table.convertFromText",
            "Convert Text to Table",
            ["Table"],
            None,
            "{columnSeparator?: tab|comma|paragraph|text (tab), rowSeparator?: paragraph|tab|comma|text (paragraph), columns?: number of columns when both separators are the same (1, at most 200), tableStyle?: name | null ([Basic Table]; absent: the default table style), width?: table width (default: the column)} — the selected paragraphs become a table, as InDesign's Convert Text to Table; the words tab, comma and paragraph name those separators, any other text is the separator itself → {table, rows, warnings?: [text] when the table doesn't show}",
            has_text,
            convert_from_text
        ),
        cmd!(
            "table.convertToText",
            "Convert Table to Text",
            ["Table"],
            None,
            "{columnSeparator?: tab|comma|paragraph|text (tab), rowSeparator?: paragraph|tab|comma|text (paragraph), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the table becomes its cells' text, as InDesign's Convert Table to Text",
            in_table,
            convert_to_text
        ),
        cmd!(
            "table.insertRow",
            "Insert Row",
            [],
            Some("Cmd+9"),
            "{where?: above|below, count? (1; a whole number from 1 to 10000, the row limit), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_row(s, p, None)
        ),
        cmd!(
            "table.insertRowAbove",
            "Insert Row Above",
            ["Table", "Insert"],
            None,
            "{count? (1; a whole number from 1 to 10000, the row limit), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_row(s, p, Some(true))
        ),
        cmd!(
            "table.insertRowBelow",
            "Insert Row Below",
            ["Table", "Insert"],
            None,
            "{count? (1; a whole number from 1 to 10000, the row limit), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_row(s, p, Some(false))
        ),
        cmd!(
            "table.insertColumn",
            "Insert Column",
            [],
            Some("Cmd+Alt+9"),
            "{where?: left|right, count? (1; a whole number from 1 to 1000, the column limit), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_col(s, p, None)
        ),
        cmd!(
            "table.insertColumnLeft",
            "Insert Column Left",
            ["Table", "Insert"],
            None,
            "{count? (1; a whole number from 1 to 1000, the column limit), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_col(s, p, Some(true))
        ),
        cmd!(
            "table.insertColumnRight",
            "Insert Column Right",
            ["Table", "Insert"],
            None,
            "{count? (1; a whole number from 1 to 1000, the column limit), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_col(s, p, Some(false))
        ),
        cmd!(
            "table.deleteRow",
            "Delete Row",
            ["Table", "Delete"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the rows of the target cells",
            in_table,
            delete_rows
        ),
        cmd!(
            "table.deleteColumn",
            "Delete Column",
            ["Table", "Delete"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the columns of the target cells",
            in_table,
            delete_cols
        ),
        cmd!(
            "table.delete",
            "Delete Table",
            ["Table", "Delete"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            delete_table
        ),
        cmd!(
            "table.merge",
            "Merge Cells",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — merge the target cell range",
            in_table,
            merge
        ),
        cmd!(
            "table.dropCells",
            "Drag Rows or Columns",
            [],
            None,
            "{frame, from: [x, y], to: [x, y], copy?: bool (false)} — selected whole rows (or columns) dragged from `from` move to the row (column) at `to`, or with `copy` their copies go before it (when it comes before them) or after it → {moved, to} | {copied, to}; otherwise a text drag",
            has_doc,
            drop_cells
        ),
        cmd!(
            "table.pasteBefore",
            "Paste Before",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target; default: the selection)} — the rows or columns copied with Edit › Copy go in before the target's first row or column: as columns onto whole columns, as rows onto whole rows, else as copied → {pasted, kind: rows|columns, turned}",
            has_track_copy,
            paste_before
        ),
        cmd!(
            "table.pasteAfter",
            "Paste After",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target; default: the selection)} — the rows or columns copied with Edit › Copy go in after the target's last row or column: as columns onto whole columns, as rows onto whole rows, else as copied → {pasted, kind: rows|columns, turned}",
            has_track_copy,
            paste_after
        ),
        cmd!(
            "table.placeGraphic",
            "Convert Cell to Graphic Cell",
            ["Table"],
            None,
            "{path? | base64?, name?: with base64, embed? (keep the bytes in the document; default: an image from a path links to its file), fit?: proportional|fill|none (default proportional; when every row the cell spans is At Least, proportional and fill scale the image to the cell's width and the row grows to it; in a fixed-height row they fit or fill the cell; none places it at 100 % at the top left), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — an image in the target cell (its text is kept but hidden)",
            in_table,
            place_graphic
        ),
        cmd!(
            "table.textCell",
            "Convert Cell to Text Cell",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — drop the target cells' graphics",
            in_table,
            |s, p| {
                let g = target(s, p, "table.textCell")?;
                edit_table(s, &g, "table.textCell", |t| {
                    for (r, c) in t.selected_owners(g.range) {
                        if let Some(cell) = t.cell_mut(r, c) {
                            cell.graphic = None;
                        }
                    }
                    ok()
                })
            }
        ),
        cmd!(
            "table.moveRow",
            "Move Row",
            [],
            None,
            "{from?, to, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} (0-based; from defaults to the target row) — like dragging a row",
            in_table,
            |s, p| move_rc(s, p, true)
        ),
        cmd!(
            "table.moveColumn",
            "Move Column",
            [],
            None,
            "{from?, to, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} (0-based; from defaults to the target column)",
            in_table,
            |s, p| move_rc(s, p, false)
        ),
        cmd!(
            "table.sortRows",
            "Sort",
            ["Table"],
            None,
            "{column?: 0-based (default: the target cell's), descending?: bool, thenBy?: 0-based column (second key for rows the first leaves equal; null: none), thenDescending?: bool, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — sorts the body rows inside the target rows when they are two or more, else all body rows; numbers by value, then text (case-insensitive), then empty cells last → {sorted: n}",
            in_table,
            sort_rows
        ),
        cmd!(
            "table.unmerge",
            "Unmerge Cells",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            unmerge
        ),
        cmd!(
            "table.splitHorizontally",
            "Split Cell Horizontally",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — each target cell becomes two, one above the other",
            in_table,
            |s, p| split(s, p, true)
        ),
        cmd!(
            "table.splitVertically",
            "Split Cell Vertically",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — each target cell becomes two, side by side",
            in_table,
            |s, p| split(s, p, false)
        ),
        cmd!(
            "table.setCell",
            "Cell Options",
            [],
            None,
            "{fill?: swatch, tint?: 0..1, fillOverprint?: bool, insets?: n | [t,l,b,r] | {top?, left?, bottom?, right?} (0..8640; an object sets only the sides it names), graphicInsets?: n | [t,l,b,r] | {top?, left?, bottom?, right?} | null (a graphic cell's content-box insets; null follows insets), clipText?: bool, clipGraphic?: bool (Clip Contents to Cell for text and graphic cells), vj? | verticalJustification?: top|center|bottom|justify, paragraphSpacingLimit?: pt 0..8640, firstBaseline?: ascent|capHeight|leading|xHeight|fixed|emboxHeight, firstBaselineMin?: pt, rotation?: 0|90|180|270 (Cell Options › Text › Rotation, clockwise), text?, stroke?: {weight?, color?: swatch, tint?: 0..1, type?: solid|dashed|dotted|thickThin|thinThick|thinThin|thickThick|thinThickThin|thickThinThick|wavy|hashed | {kind:…}, gapColor?: swatch, gapTint?: 0..1, overprint?: bool, gapOverprint?: bool, edges?: name | [names] (all|outer|inner|top|left|bottom|right|innerHorizontal|innerVertical; default all)}, diagonal?: {lines?: none|topLeft|topRight|crossed (Cell Options › Diagonal Lines: top left to bottom right, top right to bottom left, or both), weight?, color?, tint?, type?, gapColor?, gapTint?, overprint?, gapOverprint? (as stroke), inFront?: bool (true: Diagonal In Front, false: Content In Front)}, rowOptions?: {height?: 0..10000, mode?: atLeast|exactly, maxHeight?: 0..10000, keepWithNext?: bool, start?: anywhere|nextColumn|nextFrame|nextPage|nextOddPage|nextEvenPage (a table in a story's text, not one nested in a cell: there only anywhere)} (the target rows), columnOptions?: {width?: 3..10000} (the target columns), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — top/left/bottom/right are the target range's outer sides, innerHorizontal/innerVertical the lines between its rows/columns; one undo step",
            in_table_or_ids,
            set_cell
        ),
        cmd!(
            query "table.getCellStroke",
            "Get Cell Stroke",
            [],
            None,
            "{story?, table?, rows?, cols?, edges?} → {weight, color, tint, type, gapColor, gapTint, overprint, gapOverprint, fill, fillTint, edges: count} of the chosen edges of the target cells; a value that differs between them is null",
            in_table_or_ids,
            get_cell_stroke
        ),
        cmd!(
            query "table.getCellDiagonal",
            "Get Cell Diagonal Lines",
            [],
            None,
            "{story?, table?, rows?, cols?} → {lines, weight, color, tint, type, gapColor, gapTint, overprint, gapOverprint, inFront} of the target cells' diagonal lines (a value that differs between them is null), with story, table, rows: [a, b] and cols: [a, b] naming the target cells",
            in_table_or_ids,
            get_cell_diagonal
        ),
        cmd!(
            query "table.getCellOptions",
            "Get Cell Options",
            [],
            None,
            "{story?, table?, rows?, cols?} → {insets: [t,l,b,r], graphicInsets: [t,l,b,r] (a graphic cell's content-box insets: the text insets where none are set), vj, paragraphSpacingLimit, firstBaseline, firstBaselineMin, rotation, clipText, clipGraphic, fill, fillTint, fillOverprint, graphicCells: count, rowHeight, rowMode, maxHeight, keepWithNext, start, columnWidth, overset: count of target cells that are overset} of the target cells, their rows and their columns (a value that differs between them is null, each inset side on its own), with story, table, rows: [a, b] and cols: [a, b] naming the target cells",
            in_table_or_ids,
            get_cell_options
        ),
        cmd!(
            "table.setRowHeight",
            "Row Height",
            [],
            None,
            "{height?, mode?: atLeast|exactly, maxHeight?: 0..10000 (the most an At Least row grows to), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection); at least one of height, mode, maxHeight}",
            in_table,
            set_row_height
        ),
        cmd!(
            "table.setKeepOptions",
            "Keep Options",
            [],
            None,
            "{start?: anywhere|nextColumn|nextFrame|nextPage|nextOddPage|nextEvenPage, keepWithNext?: bool, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} → {rows, changed, skipped (header and footer rows), merged (rows inside cells merged across rows that Start Row skips: they move with the row above), start? (the Start Row set, when it changed a row)} — Start Row and Keep with Next Row of the target body rows; Start Row applies to a table in a story's text, not one nested in a cell (there only anywhere, which clears a stored start)",
            in_table,
            set_keep_options
        ),
        cmd!(
            "table.setColumnWidth",
            "Column Width",
            [],
            None,
            "{width, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            set_col_width
        ),
        cmd!(
            "table.resizeBorder",
            "Resize Row or Column",
            [],
            None,
            "{story?, table?, frame?, axis: column|row, index, delta? | size?, keepTableSize?: bool} — moves the border after column/row `index` by `delta` (or makes that column/row `size` wide/high); later columns/rows move along. The last index is the table's end/bottom edge. keepTableSize: on an inner border the next column/row gives or takes the change; on the edge all columns/rows scale proportionally. A dragged row becomes At Least. In a table with fitToFrame, column `delta` and `size` are widths as drawn, a column border always moves between its two columns, and the end edge is an error. Refuses a locked `frame`",
            in_table_or_ids,
            resize_border
        ),
        cmd!(
            "table.dragTracks",
            "Add or Remove Rows or Columns",
            [],
            None,
            "{story?, table?, frame?, axis: column|row, index, delta} — the Alt-drag of the border after column/row `index` (logical columns) by `delta` points, toward the end or bottom positive. A delta of 3 or more adds one column/row of that size after `index` (a row keeps its mode); 1.5 times the track or more adds round(delta ÷ size) copies of it. A negative delta on the end or bottom edge removes the trailing columns/rows whose middle lies past the moved edge; one column and one body row stay, header rows are never removed. New tracks are formatted like `index`. In a table with fitToFrame, column `delta` is a width as drawn, and the columns then scale to fill the frame again. Refuses a locked `frame` → {added: n} | {removed: n}",
            in_table_or_ids,
            drag_tracks
        ),
        cmd!(
            "table.resizeTable",
            "Resize Table",
            [],
            None,
            "{story?, table?, frame?, width? | dx?, height? | dy?, proportional?: bool} → {width, height} (the stored totals) — scales the whole table: columns to `width` points in all (or by `dx`), rows' laid-out heights to `height` (or by `dy`); give at least one, `dx`/`dy` win over `width`/`height`. proportional: both use the factor further from 1. No column or row goes below 3 pt or above 10000 pt, and a row keeps its height mode. In a table with fitToFrame only the rows scale, and `width` or `dx` is an error. Refuses a table laid out in more than one frame or column, and a locked `frame`",
            in_table_or_ids,
            resize_table
        ),
        cmd!(
            "table.distributeColumns",
            "Distribute Columns Evenly",
            ["Table"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            distribute_cols
        ),
        cmd!(
            "table.distributeRows",
            "Distribute Rows Evenly",
            ["Table"],
            None,
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} — equal fixed heights preserving the selected rows' composed total height; may overset cell text; unmerge row-spanning cells first",
            in_table,
            distribute_rows
        ),
        cmd!(
            "table.options",
            "Table Options",
            [],
            None,
            "{direction?: leftToRight|rightToLeft, border?: {weight?, color?, tint?, type?, gapColor?, gapTint?} (each side keeps the properties left out), spaceBefore?, spaceAfter? (-1000 to 1000 pt), bodyRows? (1-500, or up to the current count when larger: added or removed at the end of the body), columns? (1-200, or up to the current count when larger: added or removed at the logical end), headerRows?, footerRows? (0-100: raising adds blank rows at the top or bottom, lowering turns the rows next to the body into body rows), repeatHeader?, repeatFooter? (false: shown once), headerBreak?, footerBreak?: everyColumn|oncePerFrame|oncePerPage, skipFirstHeader?, skipLastFooter?, headerColumns? (0 to columns - 1), headerColumnsSide?: left|right, strokeOrder?: bestJoins|rowsInFront|columnsInFront|legacy, fitToFrame?: bool (default false: the columns keep the widths set; true: they scale in proportion to fill the text column and follow its width; the returned options leave it out while it is off), caption?: {paragraphs?: 0-20, position?: before|after, style?: paragraph style name for added paragraphs}, altRows?: {first, firstColor, firstTint, next, nextColor, nextTint, skipFirst, skipLast} | null, altCols?: … | null, rowStrokes?: {first?, next?, firstStroke?: {weight?, type?, color?, tint?, gapColor?, gapTint?}, nextStroke?: {…}, skipFirst?, skipLast?} | null (absent fields keep the current pattern), columnStrokes?: … | null, preserveLocal?: bool | {altRows?, altCols?, rowStrokes?, columnStrokes?, border?: bool} (default true; false clears the cells' own fills and edges where altRows, altCols, rowStrokes, columnStrokes or border, given non-null, govern; the object decides per pattern, a missing key true), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            options
        ),
        cmd!(
            "table.convertRowsToHeader",
            "To Header",
            ["Table", "Convert Rows"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the target rows, at the top of the table or right after its header rows",
            |s| can_convert_rows(s, RowKind::Header),
            |s, p| convert_rows(s, p, RowKind::Header)
        ),
        cmd!(
            "table.convertRowsToBody",
            "To Body",
            ["Table", "Convert Rows"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the target header rows next to the body, footer rows next to it, or both",
            |s| can_convert_rows(s, RowKind::Body),
            |s, p| convert_rows(s, p, RowKind::Body)
        ),
        cmd!(
            "table.convertRowsToFooter",
            "To Footer",
            ["Table", "Convert Rows"],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — the target rows, at the bottom of the table or right before its footer rows",
            |s| can_convert_rows(s, RowKind::Footer),
            |s, p| convert_rows(s, p, RowKind::Footer)
        ),
        cmd!(
            "table.convertColumnsToHeader",
            "To Header Columns",
            ["Table", "Convert Rows"],
            None,
            "{story?, table?, cols?: [a, b] | col?, rows?: [a, b] | row? (the target cells; default: the selection)} → {headerColumns, side} — the target columns, at the left or right edge of the table or next to its header columns",
            can_convert_cols,
            convert_cols
        ),
        cmd!(noundo "table.select", "Select Cells", [], None, "{story?, table?, frame?, rows?: [a,b] | row?, cols?: [a,b] | col?, what?: cell|row|column|table|header|body|footer|headerColumns (header, body, footer: all rows of that section; headerColumns: all rows of the header columns)}", in_table_or_ids, select),
        cmd!(noundo "table.selectCell", "Select Cell", ["Table", "Select"], Some("Cmd+/"), "{} → {story, table, range}: selects the cell with the caret (a merged cell as one); with several cells selected, the anchor cell", in_cell, |s, _| select_cell(s)),
        cmd!(
            noundo "table.moveToCell",
            "Move to Cell",
            [],
            None,
            "{to: firstInRow|lastInRow|firstInColumn|lastInColumn|firstRowInFrame|lastRowInFrame} → {row, col, frame}: puts the caret at the start of that cell of the current row, column or frame (header and footer rows repeated in a frame are not counted)",
            in_cell,
            move_to_cell
        ),
        cmd!(
            noundo "table.extendSelection",
            "Extend Cell Selection",
            [],
            None,
            "{dir: left|right|up|down} → {range}: moves the selected range's corner opposite the anchor cell one cell that way (with no cells selected, starts from the current cell)",
            in_cell,
            extend_selection
        ),
        cmd!(
            "table.clearCells",
            "Clear Cells",
            [],
            None,
            "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selected cells, else the caret's cell, else the table at the caret)} → {cleared: n}: empties each target cell's text, keeping its formatting, and turns graphic cells into empty text cells; rows and columns stay",
            in_table,
            clear_cells
        ),
        cmd!(noundo "table.selectTable", "Select Table", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", in_table, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("table")))
        }),
        cmd!(noundo "table.selectRow", "Select Row", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", in_table, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("row")))
        }),
        cmd!(noundo "table.selectColumn", "Select Column", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", in_table, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("column")))
        }),
        cmd!(noundo "table.selectHeaderRows", "Header Rows", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", |s| has_section_rows(s, "header"), |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("header")))
        }),
        cmd!(noundo "table.selectBodyRows", "Body Rows", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", |s| has_section_rows(s, "body"), |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("body")))
        }),
        cmd!(noundo "table.selectFooterRows", "Footer Rows", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", |s| has_section_rows(s, "footer"), |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("footer")))
        }),
        cmd!(noundo "table.selectHeaderColumns", "Header Columns", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", has_header_columns, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("headerColumns")))
        }),
        cmd!(
            noundo "table.goToRow",
            "Go to Row…",
            ["Table"],
            None,
            "{row: number (from 1, counted within the section), section?: header|body|footer (default: body), story?, table?}: selects the row → {story, table, range, page: the document page showing the row (from 1), spread: {kind: doc|parent, index} of the spread showing it, rowBounds: [x0, y0, x1, y1] of the row on that spread; each null when the row is overset, and page on a parent spread}",
            in_table_or_ids,
            go_to_row
        ),
        cmd!(noundo "table.nextCell", "Next Cell", [], None, "{}", in_cell, |s, _| step_cell(s, true)),
        cmd!(noundo "table.prevCell", "Previous Cell", [], None, "{}", in_cell, |s, _| step_cell(s, false)),
        cmd!(
            noundo "table.toggleSelection",
            "Toggle Text and Cell Selection",
            [],
            None,
            "{} — Esc in a table: the insertion point or text in a cell selects that cell; selected cells select the text of the first one; a graphic cell stays selected as a cell",
            in_cell,
            |s, _| toggle_selection(s)
        ),
        cmd!(query "table.get", "Get Table", [], None, "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?, cells?: bool (false leaves out the cells)} → rows, columns, headerRows, footerRows, bodyRows, headerColumns, headerColumnsSide, cells (text, spans, fill, style, direct: true when `style` was applied to the cell itself and not given by its table style, unlinked: true when the cell's link to its styles is broken, tables: ids of the tables anchored in the cell), options, caption: {position, paragraphs: [{index, text}]}, parent ({table, row, col} of the cell holding a nested table, else null), oversetCells: [[row, col], …] (owner cells whose contents don't fit, from the composed table). Supplied `story` and `table` values must be nonnegative integer IDs. When a table ID occurs in multiple stories, supply `story` with `table`.", in_table_or_ids, get),
        cmd!(query "table.layout", "Get Table Layout", [], None, "{story?, table?} → rows: [{row, kind: header|body|footer, repeated (a repeated header or footer copy), frame, page (document page, from 0; null on a parent page), column (text column in the frame), rect}] in story order; cells: [{row, col, rowSpan, colSpan, repeated, frame, page, rect, overset (the text doesn't fit), clipped (a graphic reaches past the cell's inset box), fill: {color, tint} | null, edges: {top, left, bottom, right}}]; overset: indices of the rows not placed. Read from the composition, as drawn: fills after alternating fills, edges after styles, alternating strokes and overrides. A side is null when nothing is drawn on it, one stroke {weight, color, tint, type, gapColor, gapTint}, or else a list of the drawn stretches, each a stroke with its `page` and `rect` (part of the side is drawn, or its neighbours draw different strokes). Each rect is [x, y, w, h] in points on its page (a rotated frame gives the bounding box); `page` and `rect` are null in a frame no spread places (an anchored frame whose host frame doesn't show it).", in_table_or_ids, layout),
    ]
}
