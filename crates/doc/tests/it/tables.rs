//! Table and cell style levels.

use designcraft_doc::{CellStyle, NO_TABLE_STYLE, Styles, Table, TableStyle, restyle_table_cells};

fn filled(name: &str, fill: &str) -> CellStyle {
    CellStyle { name: name.into(), fill: Some(fill.into()), ..CellStyle::default() }
}

/// Region precedence: header and footer rows beat the left and right columns, which beat the
/// body rows. The cell in both the header row and the left column takes the header style.
#[test]
fn a_header_cell_in_the_left_column_takes_the_header_style() {
    let mut styles = Styles::default();
    styles.cell.extend([filled("Head", "Head Fill"), filled("Side", "Side Fill"), filled("Body", "Body Fill")]);
    styles.table.push(TableStyle {
        name: "Data".into(),
        header: Some("Head".into()),
        left_column: Some("Side".into()),
        body: Some("Body".into()),
        ..TableStyle::default()
    });
    let mut t = Table::new(1, 2, 3, 1, 0, 300.0);
    let (old, new) = (styles.table_style_named(NO_TABLE_STYLE), styles.table_style_named("Data"));
    assert!(restyle_table_cells(&mut t, &styles.cell, &old, &styles.cell, &new, true, false));

    let cell = |r, c| t.cell(r, c).unwrap();
    assert_eq!((cell(0, 0).fill.as_str(), cell(0, 0).style.as_str()), ("Head Fill", "Head"), "the header row wins over the column");
    assert_eq!(cell(1, 0).fill, "Side Fill", "below the header, the column wins over the body");
    assert_eq!(cell(1, 1).fill, "Body Fill");
}
