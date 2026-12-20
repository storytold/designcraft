//! Redefine Style: a cell or table style takes the formatting in which its source cell or table
//! differs from it, and every cell or table using the style follows, keeping its overrides.

use std::sync::Arc;

use designcraft_doc::{BASIC_TABLE, CellAttr, CellChain, CellStyle, NO_CELL_STYLE, NO_TABLE_STYLE, TableAttr, TableStyle};

use super::styles::{Follow, follow_styles};
use super::target::{in_table, target};
use super::{Result, Session, Table, Value, bad, json};

const CELL: &str = "style.cell.redefine";
const TABLE: &str = "style.table.redefine";

/// The name of the style `t` uses: no name is [Basic Table].
fn style_name(t: &Table) -> &str {
    if t.style.is_empty() { BASIC_TABLE } else { &t.style }
}

/// The cell style the target's first owner cell takes its formatting from (its direct style,
/// else its winning region style), redefined from that cell, and the attributes that changed.
fn cell_plan(s: &Session, p: &Value) -> Result<(CellStyle, Vec<CellAttr>)> {
    let g = target(s, p, CELL)?;
    let d = &s.doc()?.doc;
    let t = d.story(g.story).and_then(|st| st.tables.get(&g.table)).ok_or_else(|| bad(CELL, "no table"))?;
    let (r, c) = t.selected_owners(g.range).into_iter().next().ok_or_else(|| bad(CELL, "no cell"))?;
    let cell = t.cell(r, c).ok_or_else(|| bad(CELL, "no cell"))?;
    // An imported cell can follow its region style with an empty `style`, so the chain names it.
    let chain = CellChain::of_cell(&d.styles, t, r, c);
    let name = chain.direct.as_deref().or(chain.region()).unwrap_or_default();
    let Some(own) = d.styles.cell.iter().find(|cs| !name.is_empty() && cs.name == name && cs.name != NO_CELL_STYLE) else {
        return Err(bad(CELL, "the cell has no cell style to redefine"));
    };
    let resolved = designcraft_doc::resolve_cell_style(&d.styles.cell, &own.name);
    let attrs = resolved.redefinable(cell);
    if attrs.is_empty() {
        if resolved.differs(cell).is_empty() {
            return Err(bad(CELL, "the cell matches its style; nothing to redefine"));
        }
        return Err(bad(CELL, "the cell's paragraphs use different paragraph styles; nothing to redefine"));
    }
    let mut own = own.clone();
    own.redefine_from(&resolved, cell, &attrs);
    Ok((own, attrs))
}

/// The table style the target table uses, redefined from that table, and the attributes that
/// changed. A table with no style ("") is on [Basic Table]; one on [No table style] has a broken
/// link and nothing to redefine.
fn table_plan(s: &Session, p: &Value) -> Result<(TableStyle, Vec<TableAttr>)> {
    let g = target(s, p, TABLE)?;
    let d = &s.doc()?.doc;
    let t = d.story(g.story).and_then(|st| st.tables.get(&g.table)).ok_or_else(|| bad(TABLE, "no table"))?;
    let name = style_name(t);
    let Some(own) = d.styles.table.iter().find(|ts| name != NO_TABLE_STYLE && ts.name == name) else {
        return Err(bad(TABLE, "the table has no table style to redefine"));
    };
    let resolved = d.styles.resolve_table_style(name);
    let attrs = resolved.differs(t);
    if attrs.is_empty() {
        return Err(bad(TABLE, "the table matches its style; nothing to redefine"));
    }
    let mut own = own.clone();
    own.redefine_from(&resolved, t, &attrs);
    Ok((own, attrs))
}

pub(super) fn can_redefine_cell(s: &Session) -> std::result::Result<(), String> {
    in_table(s)?;
    cell_plan(s, &Value::Null).map(|_| ()).map_err(|e| e.to_string())
}

pub(super) fn can_redefine_table(s: &Session) -> std::result::Result<(), String> {
    in_table(s)?;
    table_plan(s, &Value::Null).map(|_| ()).map_err(|e| e.to_string())
}

/// `style.cell.redefine`: the style of the target's first owner cell takes that cell's values
/// for the attributes it sets and the cell overrides; cells using it or a style based on it follow,
/// so the source cell ends with no overrides of them and other cells keep theirs.
pub(super) fn cell_redefine(s: &mut Session, p: &Value) -> Result<Value> {
    let (style, attrs) = cell_plan(s, p)?;
    s.edit(|d, _| {
        let name = style.name.clone();
        let before = Arc::clone(&d.styles);
        let slot = d.styles_mut().cell.iter_mut().find(|cs| cs.name == name).ok_or_else(|| bad(CELL, format!("no cell style `{name}`")))?;
        *slot = style;
        follow_styles(d, &before, Follow::default());
        Ok(json!({"name": name, "attrs": attrs}))
    })
}

/// `style.table.redefine`: the target table's style takes the table's values for the options it
/// sets and the table overrides; tables using it or a style based on it follow, keeping their
/// overrides.
pub(super) fn table_redefine(s: &mut Session, p: &Value) -> Result<Value> {
    let (style, attrs) = table_plan(s, p)?;
    s.edit(|d, _| {
        let name = style.name.clone();
        let before = Arc::clone(&d.styles);
        let slot = d.styles_mut().table.iter_mut().find(|ts| ts.name == name).ok_or_else(|| bad(TABLE, format!("no table style `{name}`")))?;
        *slot = style;
        follow_styles(d, &before, Follow::default());
        Ok(json!({"name": name, "attrs": attrs}))
    })
}
