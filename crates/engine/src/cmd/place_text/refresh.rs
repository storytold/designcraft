//! Update Link of a spreadsheet placed as Formatted on First Import: only the cell texts change.

use designcraft_doc::{Story, Table};

/// The id of the story's first table, in paragraph order.
fn first_table(story: &Story) -> Option<u64> {
    story.paras.iter().filter_map(|p| p.table).find(|id| story.tables.contains_key(id))
}

/// Writes the cell texts of `from`'s first table into `story`'s first table, matched cell by cell
/// from the top left; each cell keeps its formatting. Rows and columns are added or deleted at the
/// end so the shapes match (added ones copy the last row's or column's formatting). Merges stay;
/// a value that lands on a covered cell is left out and counted. Returns the warnings, or `None`,
/// with `story` untouched, when either story has no table: the caller rebuilds the story then.
pub(super) fn refresh(story: &mut Story, from: &Story) -> Option<Vec<String>> {
    let source: &Table = from.tables.get(&first_table(from)?)?;
    let id = first_table(story)?;
    let table = story.table_mut(id)?;
    let (rows, cols) = (source.nrows(), source.ncols());
    let (nr, nc) = (table.nrows(), table.ncols());
    if nr < rows {
        table.insert_rows(nr, rows - nr);
    } else if nr > rows {
        table.delete_rows(rows, nr - rows);
    }
    if nc < cols {
        let width = table.columns.last().map_or(72.0, |c| c.width);
        table.insert_cols(nc, cols - nc, width);
    } else if nc > cols {
        table.delete_cols(cols, nc - cols);
    }
    let owners = table.owners();
    let width = table.ncols();
    let mut dropped = 0usize;
    for r in 0..rows.min(table.nrows()) {
        for c in 0..cols.min(width) {
            let text = source.cell(r, c).map_or("", |x| x.text.text.as_str());
            if owners.get(r * width + c) != Some(&(r, c)) {
                dropped += usize::from(!text.is_empty());
                continue;
            }
            // A graphic cell holds no text; it keeps its picture.
            let Some(cell) = table.cell_mut(r, c).filter(|x| x.graphic.is_none() && x.text.text != text) else { continue };
            let mut fresh = cell.blank_like().text;
            fresh.insert(0, text);
            cell.text = fresh;
        }
    }
    let mut warnings = Vec::new();
    if dropped > 0 {
        warnings.push(format!("{dropped} values fell on merged cells and were left out"));
    }
    Some(warnings)
}
