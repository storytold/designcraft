use super::cell::{get_cell_diagonal, get_cell_stroke, set_cell};
use super::content::{drop_cells, place_graphic, sort_rows};
use super::options::{get, options};
use super::redefine::{can_redefine_cell, can_redefine_table, cell_redefine, table_redefine};
use super::selection::{go_to_row, move_rc, select, step_cell, toggle_selection};
use super::sizing::{distribute_cols, distribute_rows, resize_border, set_col_width, set_row_height};
use super::structure::{
    can_convert_rows, convert_from_text, convert_rows, convert_to_text, delete_cols, delete_rows, delete_table, insert, insert_col, insert_row,
    merge, split, unmerge,
};
use super::style_overrides::{cell_break_link, cell_clear_overrides, cell_clear_undefined, style_overrides, table_break_link, table_clear_overrides};
use super::styles::{
    cell_style_apply, cell_style_create, cell_style_delete, cell_style_duplicate, cell_style_edit, set_default, table_style_apply,
    table_style_create, table_style_delete, table_style_duplicate, table_style_edit,
};
use super::target::{edit_table, in_cell, in_table, in_table_or_ids, target};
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
            "{name, replaceWith?: cell style (default [None], which keeps the cells' look), preserveFormatting?: bool (default true; read only with [None]: false returns the attributes the style set and a cell did not override to a new cell's values, paragraph styles kept)} — its cells, the table styles naming it and the styles based on it take the replacement",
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
            "{name, replaceWith?: table style (default [Basic Table], which keeps the tables' look), preserveFormatting?: bool (default true; read only with [Basic Table]: false returns the options the style set and a table did not override to a new table's values, and strips the region cell styles it gave cells the same way)} — its tables and the styles based on it take the replacement",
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
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n changed} — each target cell takes its styles' values for every attribute they define (direct style over the table style's region styles); nothing to clear leaves no undo step",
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
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {cells: n changed} — every attribute but the paragraph style that none of a target cell's styles defines takes a new cell's value; nothing to reset leaves no undo step",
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
            "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?} → {table: {style, overrides: [table option names]}, cells: {style: name | \"(Mixed)\", region: winning region style | null, overrides: [cell attribute names]}} — cell overrides are the union over the target cells; both lists in vocabulary order",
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
            "{rows?: body rows (4, at most 500), cols? | columns? (4, at most 200), headerRows? (0), footerRows? (0, each at most 100), tableStyle?: name | null ([Basic Table]; absent: the default table style), width?, direction?: leftToRight|rightToLeft (default: the direction of the paragraph at the insertion point)} — at the text insertion point, styled in the same step",
            has_text,
            insert
        ),
        cmd!(
            "table.convertFromText",
            "Convert Text to Table",
            ["Table"],
            None,
            "{columnSeparator?: tab|comma|paragraph|text (tab), rowSeparator?: paragraph|tab|comma|text (paragraph), columns?: number of columns when both separators are the same (1, at most 200), tableStyle?: name | null ([Basic Table]; absent: the default table style), width?: table width (default: the column)} — the selected paragraphs become a table, as InDesign's Convert Text to Table; the words tab, comma and paragraph name those separators, any other text is the separator itself",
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
            None,
            "{where?: above|below, count? (1), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_row(s, p, None)
        ),
        cmd!(
            "table.insertRowAbove",
            "Insert Row Above",
            ["Table", "Insert"],
            None,
            "{count?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_row(s, p, Some(true))
        ),
        cmd!(
            "table.insertRowBelow",
            "Insert Row Below",
            ["Table", "Insert"],
            None,
            "{count?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_row(s, p, Some(false))
        ),
        cmd!(
            "table.insertColumn",
            "Insert Column",
            [],
            None,
            "{where?: left|right, count? (1), width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_col(s, p, None)
        ),
        cmd!(
            "table.insertColumnLeft",
            "Insert Column Left",
            ["Table", "Insert"],
            None,
            "{count?, width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            |s, p| insert_col(s, p, Some(true))
        ),
        cmd!(
            "table.insertColumnRight",
            "Insert Column Right",
            ["Table", "Insert"],
            None,
            "{count?, width?, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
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
            "{frame, from: [x, y], to: [x, y]} — selected whole rows (or columns) dragged from `from` move to the row (column) at `to`; otherwise a text drag",
            has_doc,
            drop_cells
        ),
        cmd!(
            "table.placeGraphic",
            "Convert Cell to Graphic Cell",
            ["Table"],
            None,
            "{path? | base64?, name?: with base64, embed? (keep the bytes in the document; default: an image from a path links to its file), fit?: proportional|fill (default proportional), story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — an image in the target cell (its text is kept but hidden)",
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
            "{column?: 0-based (default: the target cell's), descending?: bool, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — body rows by that column's text (numbers numerically)",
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
            "{fill?: swatch, tint?: 0..1, insets?: n | [t,l,b,r], vj? | verticalJustification?: top|center|bottom|justify, firstBaseline?: ascent|capHeight|leading|xHeight|fixed|emboxHeight, firstBaselineMin?: pt, rotation?: 0|90|180|270 (Cell Options › Text › Rotation; kept and written back to IDML, composed horizontally for now), text?, stroke?: {weight?, color?: swatch, tint?: 0..1, type?: solid|dashed|dotted|thickThin|thinThick|thinThin|thickThick|thinThickThin|thickThinThick|wavy|hashed | {kind:…}, gapColor?: swatch, gapTint?: 0..1, edges?: name | [names] (all|outer|inner|top|left|bottom|right|innerHorizontal|innerVertical; default all)}, diagonal?: {lines?: none|topLeft|topRight|crossed (Cell Options › Diagonal Lines: top left to bottom right, top right to bottom left, or both), weight?, color?, tint?, type?, gapColor?, gapTint? (as stroke), inFront?: bool (true: Diagonal In Front, false: Content In Front)}, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)} — top/left/bottom/right are the target range's outer sides, innerHorizontal/innerVertical the lines between its rows/columns",
            in_table,
            set_cell
        ),
        cmd!(
            query "table.getCellStroke",
            "Get Cell Stroke",
            [],
            None,
            "{story?, table?, rows?, cols?, edges?} → {weight, color, tint, type, gapColor, gapTint, fill, fillTint, edges: count} of the chosen edges of the target cells; a value that differs between them is null",
            in_table_or_ids,
            get_cell_stroke
        ),
        cmd!(
            query "table.getCellDiagonal",
            "Get Cell Diagonal Lines",
            [],
            None,
            "{story?, table?, rows?, cols?} → {lines, weight, color, tint, type, gapColor, gapTint, inFront} of the target cells' diagonal lines (a value that differs between them is null), with story, table, rows: [a, b] and cols: [a, b] naming the target cells",
            in_table_or_ids,
            get_cell_diagonal
        ),
        cmd!(
            "table.setRowHeight",
            "Row Height",
            [],
            None,
            "{height, mode?: atLeast|exactly, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
            in_table,
            set_row_height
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
            "{story?, table?, frame?, axis: column|row, index, delta? | size?, keepTableSize?: bool} — moves the border after column/row `index` by `delta` (or makes that column/row `size` wide/high); later columns/rows move along. The last index is the table's end/bottom edge. keepTableSize: on an inner border the next column/row gives or takes the change; on the edge all columns/rows scale proportionally. A dragged row becomes At Least. Refuses a locked `frame`",
            in_table_or_ids,
            resize_border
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
            "{direction?: leftToRight|rightToLeft, border?: {weight?, color?, tint?, type?, gapColor?, gapTint?}, spaceBefore?, spaceAfter?, headerRows?, footerRows?, repeatHeader?, repeatFooter?, altRows?: {first, firstColor, firstTint, next, nextColor, nextTint, skipFirst, skipLast} | null, altCols?: … | null, story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}",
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
        cmd!(noundo "table.select", "Select Cells", [], None, "{story?, table?, frame?, rows?: [a,b] | row?, cols?: [a,b] | col?, what?: cell|row|column|table}", in_table_or_ids, select),
        cmd!(noundo "table.selectTable", "Select Table", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", in_table, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("table")))
        }),
        cmd!(noundo "table.selectRow", "Select Row", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", in_table, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("row")))
        }),
        cmd!(noundo "table.selectColumn", "Select Column", ["Table", "Select"], None, "{story?, table?, rows?: [a, b] | row?, cols?: [a, b] | col? (the target cells; default: the selection)}", in_table, |s, p| {
            select(s, &crate::cmd::with_param(p, "what", json!("column")))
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
            "{} — Esc in a table, as InDesign: the insertion point or text in a cell selects that cell; selected cells select the text of the first one",
            in_cell,
            |s, _| toggle_selection(s)
        ),
        cmd!(query "table.get", "Get Table", [], None, "{story?, table?, rows?: [a,b] | row?, cols?: [a,b] | col?, cells?: bool (false leaves out the cells)} → rows, columns, cells (text, spans, fill), options. Supplied `story` and `table` values must be nonnegative integer IDs. When a table ID occurs in multiple stories, supply `story` with `table`.", in_table_or_ids, get),
    ]
}
