//! Update Link of a spreadsheet placed as Formatted on First Import: only the cell texts change.

use designcraft_doc::{Story, Styles, Table};

/// The id of the story's first table, in paragraph order.
pub(super) fn first_table(story: &Story) -> Option<u64> {
    story.paras.iter().filter_map(|p| p.table).find(|id| story.tables.contains_key(id))
}

/// The table of `story` a link refreshes: the one it `recorded`, while the story still holds it,
/// or the story's first table for a link that recorded none (made before links kept it). A table
/// the user added to the story is never the linked one.
pub(super) fn linked_table(story: &Story, recorded: Option<u64>) -> Option<u64> {
    match recorded {
        Some(id) => story.paras.iter().any(|p| p.table == Some(id) && story.tables.contains_key(&id)).then_some(id),
        None => first_table(story),
    }
}

/// Writes the cell texts of `from`'s first table into `story`'s table `id`, matched cell by cell
/// from the top left; each cell keeps its formatting. Rows and columns are added or deleted at the
/// end so the shapes match (added ones copy the last row's or column's formatting, not its
/// picture). Merges stay; a value that lands on a covered cell is left out and counted. Returns
/// the warnings and whether a text the table held was replaced or a row or column deleted, or
/// `None`, with `story` untouched, when `from` has no table or `story` no table `id`: the caller
/// rebuilds the story then. Cells moved into another region by the resize take its region style
/// ([`Styles::keep_region_styles`]).
pub(super) fn refresh(styles: &Styles, story: &mut Story, id: u64, from: &Story) -> Option<(Vec<String>, bool)> {
    let source: &Table = from.tables.get(&first_table(from)?)?;
    let table = story.table_mut(id)?;
    let (rows, cols) = (source.nrows(), source.ncols());
    let (nr, nc) = (table.nrows(), table.ncols());
    styles.keep_region_styles(table, |table| {
        // Surplus rows and columns go first, so the table never holds the old height and the new width at once.
        if nr > rows {
            table.delete_rows(rows, nr - rows);
        }
        if nc > cols {
            table.delete_cols(cols, nc - cols);
        }
        if nr < rows {
            table.insert_rows(nr, rows - nr);
        }
        if nc < cols {
            let width = table.columns.last().map_or(72.0, |c| c.width);
            table.insert_cols(nc, cols - nc, width);
        }
    });
    clear_added(table, nr, nc);
    let (dropped, replaced) = write_texts(table, source, (nr, nc));
    let mut warnings = Vec::new();
    if dropped > 0 {
        warnings.push(format!("{dropped} values fell on merged cells and were left out"));
    }
    Some((warnings, replaced || nr > rows || nc > cols))
}

/// Takes the pictures out of the cells past the first `nr` rows and `nc` columns, which copied
/// them from the row or column they were added after.
fn clear_added(table: &mut Table, nr: usize, nc: usize) {
    let owners = table.owners();
    let width = table.ncols();
    for (i, &(r, c)) in owners.iter().enumerate() {
        if (r >= nr || c >= nc)
            && i == r * width + c
            && let Some(cell) = table.cell_mut(r, c)
        {
            cell.graphic = None;
        }
    }
}

/// Writes `source`'s cell texts into `table`, the same shape. Returns how many values fell on
/// covered cells, and whether a text in the table's first `old` rows and columns (those it had
/// before) changed.
fn write_texts(table: &mut Table, source: &Table, old: (usize, usize)) -> (usize, bool) {
    let owners = table.owners();
    let (rows, width) = (table.nrows().min(source.nrows()), table.ncols().min(source.ncols()));
    let stride = table.ncols();
    let (mut dropped, mut replaced) = (0usize, false);
    for r in 0..rows {
        for c in 0..width {
            let text = source.cell(r, c).map_or("", |x| x.text.text.as_str());
            if owners.get(r * stride + c) != Some(&(r, c)) {
                dropped += usize::from(!text.is_empty());
                continue;
            }
            // A graphic cell holds no text; it keeps its picture.
            let Some(cell) = table.cell_mut(r, c).filter(|x| x.graphic.is_none() && x.text.text != text) else { continue };
            replaced |= r < old.0 && c < old.1 && !cell.text.text.is_empty();
            let mut fresh = cell.blank_like().text;
            fresh.insert(0, text);
            cell.text = fresh;
        }
    }
    (dropped, replaced)
}
