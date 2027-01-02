use super::target::{clamp_selection, column_width, count, edit_table, in_cell, para_direction, para_indents, target};
use super::{CellAddr, Result, RowHeightMode, RowKind, Selection, Session, Table, TextSel, Value, bad, compose, json, ok, str_param};

/// The most body rows, columns, and header or footer rows `table.insert` makes (the Insert Table
/// dialog's limits too).
pub const MAX_BODY_ROWS: u64 = 500;
pub const MAX_COLUMNS: u64 = 200;
pub const MAX_HEADER_FOOTER_ROWS: u64 = 100;
/// The most cells `table.convertFromText` makes: as many as the largest table `table.insert`
/// makes, however the rows and columns divide them (a long list can make a long table).
pub const MAX_CONVERTED_CELLS: u64 = MAX_BODY_ROWS * MAX_COLUMNS;

/// A command's `tableStyle`, resolved with the cell styles it names: `null` is [Basic Table], and
/// an absent one is the document's default table style, or [Basic Table] when that names no
/// existing style. None when the document holds no [Basic Table] (a new table's look). Anything
/// but an existing style's name is an error.
fn table_style_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<(designcraft_doc::TableStyle, Vec<designcraft_doc::CellStyle>)>> {
    table_style_in(&s.doc()?.doc, p, cmd)
}

/// [`table_style_param`] in `doc`.
fn table_style_in(
    doc: &designcraft_doc::Document,
    p: &Value,
    cmd: &str,
) -> Result<Option<(designcraft_doc::TableStyle, Vec<designcraft_doc::CellStyle>)>> {
    let styles = &doc.styles;
    let exists = |name: &str| styles.table.iter().any(|x| x.name == name);
    let basic = designcraft_doc::BASIC_TABLE;
    let name = match p.get("tableStyle") {
        None => {
            let default = styles.default_table.as_str();
            if default.is_empty() || !exists(default) { basic } else { default }
        }
        Some(Value::Null) => basic,
        Some(Value::String(n)) => n.as_str(),
        Some(_) => return Err(bad(cmd, "`tableStyle` must be a table style's name")),
    };
    if !exists(name) {
        return if name == basic { Ok(None) } else { Err(bad(cmd, format!("no table style `{name}`"))) };
    }
    Ok(Some((styles.resolve_table_style(name), styles.cell.clone())))
}

/// The least row height of the table `table.insert` with parameters `p` makes in `doc`, with `header` and `footer`
/// rows and `cols` columns: the largest top plus bottom cell inset with one line of the cell's paragraph style, under
/// the table style the table takes, and the cell's first baseline minimum, so a frame drawn for the table can be made
/// tall enough for its rows. A drawn frame's cells start on the paragraph style of the new frame's first paragraph: the
/// default text frame object style's paragraph style when it sets one, else the default paragraph style; a cell style
/// with a paragraph style puts its cells on that.
pub fn insert_row_height(doc: &designcraft_doc::Document, p: &Value, header: usize, footer: usize, cols: usize) -> f64 {
    // Region styles differ by row kind and by first, middle or last column only, so a table with
    // at most one row of each kind and three columns holds every cell look of the full one.
    let mut table = Table::new(0, 1, cols.clamp(1, 3), header.min(1), footer.min(1), 100.0);
    // `frame.create` restyles the new frame's text with its object style, and the cells copy the caret's paragraph.
    let base = doc
        .styles
        .object_style(&doc.styles.default_text_frame)
        .and_then(|os| os.paragraph_style.clone())
        .unwrap_or_else(|| doc.styles.default_paragraph.clone());
    for c in &mut table.cells {
        if let Some(para) = c.text.paras.first_mut() {
            para.style = base.clone();
        }
    }
    // A style `table.insert` refuses makes no table; the default cell's insets stand in.
    if let Ok(Some((ts, cells))) = table_style_in(doc, p, "table.insert") {
        ts.apply_to(&mut table, &cells);
    }
    let line = |style: &str| {
        let (pp, cp) = doc.styles.resolve_para_style(style);
        let leading = match cp.leading {
            designcraft_doc::Leading::Auto => cp.size * pp.auto_leading,
            designcraft_doc::Leading::Points(v) => v,
        };
        leading.max(cp.size)
    };
    table
        .cells
        .iter()
        .map(|c| {
            let style = c.text.paras.first().map_or(doc.styles.default_paragraph.as_str(), |para| para.style.as_str());
            // A first baseline minimum moves the line down from its own first baseline by at
            // most the minimum.
            c.insets[0] + c.insets[2] + line(style) + c.first_baseline_min.max(0.0)
        })
        .fold(0.0, f64::max)
}

/// The `rect` of `table.insert`: absent, or four finite numbers, normalized so x0 < x1 and
/// y0 < y1, at least 1 pt each way.
fn rect_arg(p: &Value) -> Result<Option<[f64; 4]>> {
    let Some(v) = p.get("rect").filter(|v| !v.is_null()) else { return Ok(None) };
    let n: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(|x| x.as_f64().filter(|f| f.is_finite())).collect());
    let Some([a, b, c, d]) = n.and_then(|n| <[f64; 4]>::try_from(n).ok()) else {
        return Err(bad("table.insert", "`rect` must be [x0, y0, x1, y1] in points"));
    };
    let r = [a.min(c), b.min(d), a.max(c), b.max(d)];
    if !(r[2] - r[0]).is_finite() || !(r[3] - r[1]).is_finite() {
        return Err(bad("table.insert", "`rect` must be [x0, y0, x1, y1] in points"));
    }
    if r[2] - r[0] < 1.0 || r[3] - r[1] < 1.0 {
        return Err(bad("table.insert", "`rect` must be at least 1 pt wide and high"));
    }
    Ok(Some(r))
}

/// Where `table.insert` at `t` puts the table: the selected text it replaces, or for a caret at
/// another table's captioned edge, the point past that caption, so the caption stays next to its
/// table.
fn insert_range(s: &Session, t: &TextSel) -> std::ops::Range<usize> {
    let r = t.range();
    if !r.is_empty() {
        return r;
    }
    let at = s.active().and_then(|st| st.doc.text_story(t.story, t.cell)).map_or(r.start, |st| st.table_insert_point(r.start));
    at..at
}

/// The first column's width and the text area's height of text frame `frame` (inside its insets).
fn frame_inner(s: &Session, story: designcraft_doc::StoryId, frame: u64) -> Option<(f64, f64)> {
    let st = s.active()?;
    let spec = compose::frame_specs(&st.doc, story).into_iter().find(|x| x.id.0 == frame)?;
    Some((spec.columns().first()?.width(), spec.area.height()))
}

/// Type on a path sets one line along the path, so a table can't go in a story with no other frame.
fn refuse_path(s: &Session, t: &TextSel, cmd: &str) -> Result<()> {
    if crate::cmd::edit::story_on_path(&s.doc()?.doc, t.story) {
        return Err(bad(cmd, "a table can't be placed in text on a path"));
    }
    Ok(())
}

/// `t` with the frame that takes a table set at it: a caret on a path is moved to the story's next
/// frame that holds tables, or the last one when none follows, so the table's width fits there.
fn in_table_frame(s: &Session, t: &TextSel) -> TextSel {
    let specs = s.active().map(|st| compose::frame_specs(&st.doc, t.story)).unwrap_or_default();
    let at = t.frame.and_then(|f| specs.iter().position(|x| x.id == f)).unwrap_or(0);
    let holds = |x: &&compose::FrameSpec| x.opts.holds_tables();
    let frame = specs.iter().skip(at).find(holds).or_else(|| specs.iter().rfind(holds)).map(|x| x.id);
    TextSel { frame: frame.or(t.frame), ..*t }
}

/// The default width of a new table: in a table cell, the cell's content width (the columns it
/// spans less its left and right insets), at least `cols` minimum tracks wide; elsewhere
/// [`super::target::insert_width`].
fn insert_width(s: &Session, t: &TextSel, cols: usize) -> f64 {
    let Some(c) = t.cell.filter(|c| c.footnote_id().is_none()) else { return super::target::insert_width(s, &in_table_frame(s, t), cols) };
    let cell_width = s.doc().ok().and_then(|d| d.doc.story(t.story)).and_then(|st| st.find_table(c.table)).and_then(|tb| {
        let cell = tb.cell(c.row, c.col)?;
        let span = (cell.col_span.max(1) as usize).min(tb.columns.len().saturating_sub(c.col));
        let across: f64 = tb.columns.iter().skip(c.col).take(span).map(|col| col.width).sum();
        Some((across - cell.insets[1] - cell.insets[3]).max(cols as f64 * super::MIN_TRACK))
    });
    cell_width.unwrap_or_else(|| super::target::insert_width(s, t, cols))
}

/// Refuse a table insertion point in a cell the new table can't go into.
fn check_insert_cell(s: &Session, t: &TextSel) -> Result<()> {
    let Some(c) = t.cell else { return Ok(()) };
    if c.footnote_id().is_some() {
        return Err(bad("table.insert", "tables can't be placed in footnotes"));
    }
    let story = s.doc()?.doc.story(t.story).ok_or_else(|| bad("table.insert", "no story"))?;
    let depth = story.table_depth(c.table).ok_or_else(|| bad("table.insert", format!("no table {}", c.table)))?;
    if depth >= designcraft_doc::MAX_TABLE_NESTING {
        return Err(bad("table.insert", "tables nest at most 8 deep"));
    }
    if story.find_table(c.table).and_then(|tb| tb.cell(c.row, c.col)).is_some_and(|x| x.graphic.is_some()) {
        return Err(bad("table.insert", "this cell holds a graphic; convert it to a text cell first"));
    }
    Ok(())
}

/// A drawn table's rows share its frame's inner height `h`: each is At Least an equal share
/// (heights include the cell insets), and never less than its cells' top and bottom insets
/// (from the table style) plus 3 pt.
fn share_drawn_height(table: &mut Table, h: f64) {
    let nc = table.ncols();
    let share = h / table.nrows().max(1) as f64;
    for (r, row) in table.rows.iter_mut().enumerate() {
        let insets = table.cells.iter().skip(r * nc).take(nc).map(|c| c.insets[0] + c.insets[2]).fold(0.0, f64::max);
        row.height = share.max(insets + 3.0);
        row.mode = RowHeightMode::AtLeast;
    }
}

pub(super) fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let rect = rect_arg(p)?;
    let caret = s.doc()?.selection.text;
    if rect.is_none() {
        match caret {
            None => return Err(bad("table.insert", "place the insertion point in a text frame, or give `rect` to draw the table's frame")),
            Some(t) => {
                check_insert_cell(s, &t)?;
                refuse_path(s, &t, "table.insert")?;
            }
        }
    }
    // A size that is given but is not one a table can have used to be corrected in silence:
    // `{"rows": 0}` made a table with one row, `-1` and `1.5` made the default four, and 10000
    // was capped at 500. Named `given` rather than `count`, which this module already imports
    // for the repeat count of a row or column insert.
    let given = |key: &str, alt: Option<&str>, default: u64, range: std::ops::RangeInclusive<u64>| -> Result<usize> {
        let v = p.get(key).or_else(|| alt.and_then(|a| p.get(a))).filter(|v| !v.is_null());
        match v {
            None => Ok(default as usize),
            Some(v) => match v.as_u64().filter(|n| range.contains(n)) {
                Some(n) => Ok(n as usize),
                None => Err(bad("table.insert", format!("{key} {v}: {} to {}", range.start(), range.end()))),
            },
        }
    };
    let rows = given("rows", None, 4, 1..=MAX_BODY_ROWS)?;
    let cols = given("cols", Some("columns"), 4, 1..=MAX_COLUMNS)?;
    let header = given("headerRows", None, 0, 0..=MAX_HEADER_FOOTER_ROWS)?;
    let footer = given("footerRows", None, 0, 0..=MAX_HEADER_FOOTER_ROWS)?;
    let header_cols = given("headerColumns", None, 0, 0..=cols as u64 - 1)?;
    let header_side = match p.get("headerColumnsSide").filter(|v| !v.is_null()) {
        None => designcraft_doc::HeaderSide::Left,
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad("table.insert", "`headerColumnsSide` must be left or right"))?,
    };
    let style = table_style_param(s, p, "table.insert")?;
    let explicit_dir = match p.get("direction") {
        None | Some(Value::Null) => None,
        Some(Value::String(dir)) => match dir.as_str() {
            "leftToRight" => Some(designcraft_doc::TextDirection::LeftToRight),
            "rightToLeft" => Some(designcraft_doc::TextDirection::RightToLeft),
            other => return Err(bad("table.insert", format!("unknown direction {other:?}"))),
        },
        Some(other) => return Err(bad("table.insert", format!("direction {other}: leftToRight or rightToLeft"))),
    };
    // With `rect`, everything is checked before the frame is made, so a refusal leaves no frame.
    // The frame and the table are one undo step: a command run by an undoable one is part of it.
    let (t, at, width, area_height, frame) = match rect {
        Some(r) => {
            let sr = crate::cmd::spread_param(p, "table.insert")?;
            if s.doc()?.doc.spread(sr).is_none() {
                return Err(bad("table.insert", "no such spread"));
            }
            let mut fp = json!({"rect": r, "content": "text", "caret": true});
            if let Some(sp) = p.get("spread").filter(|v| !v.is_null()) {
                fp["spread"] = sp.clone();
            }
            // Only `table.insert` stays in the journal, so a replay makes the frame once.
            let journal = s.journal.len();
            let made = s.execute("frame.create", &fp);
            s.journal.truncate(journal);
            let made = made?;
            let (Some(fid), Some(sid)) = (made["id"].as_u64(), made["story"].as_u64()) else {
                return Err(bad("table.insert", "the table's frame was not made"));
            };
            let story = designcraft_doc::StoryId(sid);
            let (w, h) = frame_inner(s, story, fid).unwrap_or((r[2] - r[0], r[3] - r[1]));
            let t = TextSel { story, anchor: 0, focus: 0, frame: Some(designcraft_doc::ItemId(fid)), cell: None };
            // Composition sets the table inside the new paragraph's indents.
            let w = (w - para_indents(s, &t)).max(3.0 * cols as f64);
            (t, insert_range(s, &t), w, Some(h), Some(fid))
        }
        None => {
            let Some(t) = caret else { return Err(bad("table.insert", "no insertion point")) };
            let at = insert_range(s, &t);
            // The table's paragraph is split from the one at the insertion point, and composition
            // sets the table inside that paragraph's indents.
            let width =
                p.get("width").and_then(Value::as_f64).unwrap_or_else(|| insert_width(s, &TextSel { anchor: at.start, focus: at.start, ..t }, cols));
            (t, at, width, None, None)
        }
    };
    s.edit(|d, sel| {
        // A table pasted without a document to allocate from may hold an id past the allocator.
        let id = loop {
            let id = d.alloc();
            if d.story(t.story).is_none_or(|st| st.find_table(id).is_none()) {
                break id;
            }
        };
        let mut table = Table::new(id, rows, cols, header, footer, width);
        table.options.direction = explicit_dir.unwrap_or_else(|| para_direction(d, t.story, t.cell, t.range().start));
        table.options.header_cols = u32::try_from(header_cols.min(table.ncols().saturating_sub(1))).unwrap_or(0);
        table.options.header_cols_side = header_side;
        let st = d.text_story_mut(t.story, t.cell).ok_or_else(|| bad("table.insert", "no story"))?;
        // Cells start with the paragraph format at the caret.
        let pf = st.paras[st.para_at(t.range().start)].clone();
        let cf = st.char_format_at(t.range().start).clone();
        for c in &mut table.cells {
            c.text.paras[0] = designcraft_doc::ParaFormat { table: None, caption_of: None, ..pf.clone() };
            c.text.chars[0].format = cf.clone();
        }
        if let Some((ts, cells)) = &style {
            ts.apply_to(&mut table, cells);
        }
        if let Some(h) = area_height {
            share_drawn_height(&mut table, h);
        }
        let r = at.clone();
        let len0 = st.len();
        st.delete(r.clone());
        st.insert_table(r.start, table);
        let ins_len = st.len().saturating_sub(len0.saturating_sub(r.len()));
        // Text ranges (conditions, hyperlinks, bookmarks) index story text, not cell text.
        if t.cell.is_none() {
            d.adjust_text_ranges(t.story, r, ins_len);
        }
        *sel = Selection::text(TextSel { story: t.story, anchor: 0, focus: 0, frame: t.frame, cell: Some(CellAddr { table: id, row: 0, col: 0 }) });
        let parent = t.cell.map(|c| json!({"table": c.table, "row": c.row, "col": c.col}));
        let mut out = json!({"story": t.story.0, "table": id, "parent": parent});
        if t.cell.is_none()
            && let Some(warning) = crate::cmd::edit::tables_past_paths_warning(d, t.story, [id])
        {
            out["warnings"] = json!([warning]);
        }
        if let Some(f) = frame {
            out["frame"] = json!(f);
        }
        Ok(out)
    })
}

/// A Convert Text to Table / Convert Table to Text separator: `tab`, `comma`, `paragraph` or the
/// separator's own text (InDesign's fields take any characters).
fn separator(p: &Value, key: &str, default: &str, cmd: &str) -> Result<String> {
    let sep = match p.get(key) {
        None | Some(Value::Null) => return Ok(default.to_string()),
        Some(Value::String(s)) => match s.as_str() {
            "tab" => "\t",
            "comma" => ",",
            "paragraph" => "\n",
            other => other,
        },
        Some(_) => "",
    };
    if sep.is_empty() {
        return Err(bad(cmd, format!("`{key}` must be tab, comma, paragraph or the separator's characters")));
    }
    Ok(sep.to_string())
}

/// The byte ranges in `text` of the pieces `sep` cuts `within` into.
fn pieces<'a>(text: &'a str, within: std::ops::Range<usize>, sep: &'a str) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let mut at = within.start;
    text[within].split(sep).map(move |piece| {
        let start = at;
        at += piece.len() + sep.len();
        start..start + piece.len()
    })
}

/// `range` of `text` without the white space around it.
fn trimmed(text: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let rest = text[range.clone()].trim_start();
    let start = range.end - rest.len();
    start..start + rest.trim_end().len()
}

pub(super) fn convert_from_text(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.convertFromText";
    let t = s.doc()?.selection.text.ok_or_else(|| bad(ID, "no text selected"))?;
    if t.cell.is_some() {
        return Err(bad(ID, "select text outside tables"));
    }
    refuse_path(s, &t, ID)?;
    let (col_sep, row_sep) = (separator(p, "columnSeparator", "\t", ID)?, separator(p, "rowSeparator", "\n", ID)?);
    // With one separator for both, InDesign fills rows of Number of Columns cells.
    let per_row = match p.get("columns") {
        None | Some(Value::Null) => 1,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_COLUMNS).contains(n))
            .ok_or_else(|| bad(ID, format!("`columns` must be a whole number from 1 to {MAX_COLUMNS}")))? as usize,
    };
    let style = table_style_param(s, p, ID)?;
    let width = p.get("width").and_then(Value::as_f64).unwrap_or_else(|| column_width(s, &in_table_frame(s, &t)));
    s.edit(|d, sel| {
        let id = d.alloc();
        let direction = para_direction(d, t.story, None, t.range().start);
        let st = d.story_mut(t.story).ok_or_else(|| bad("table.convertFromText", "no story"))?;
        let ranges = st.para_ranges();
        let (pa, pb) = (st.para_at(t.range().start), st.para_at(t.range().end));
        if (pa..=pb).any(|i| st.paras[i].table.is_some()) {
            return Err(bad("table.convertFromText", "the selection contains a table"));
        }
        let (a, b) = (ranges[pa].start, ranges[pb].end);
        let text = st.text.as_str();
        // Where each cell's text is in the story, row by row.
        let slices: Vec<Vec<std::ops::Range<usize>>> = if col_sep == row_sep {
            let cells: Vec<_> = pieces(text, a..b, &col_sep).map(|c| trimmed(text, c)).collect();
            cells.chunks(per_row).map(<[_]>::to_vec).collect()
        } else {
            pieces(text, a..b, &row_sep).map(|row| pieces(text, row, &col_sep).map(|c| trimmed(text, c)).collect()).collect()
        };
        let data: Vec<Vec<String>> = slices.iter().map(|row| row.iter().map(|c| text[c.clone()].to_string()).collect()).collect();
        // The table is as wide as its widest row; refuse what no table here could hold.
        let cols = data.iter().map(Vec::len).max().unwrap_or(1) as u64;
        if cols > MAX_COLUMNS {
            return Err(bad(ID, format!("the text makes {cols} columns; a table has at most {MAX_COLUMNS}")));
        }
        if cols * data.len() as u64 > MAX_CONVERTED_CELLS {
            return Err(bad(ID, format!("the text makes more than {MAX_CONVERTED_CELLS} cells")));
        }
        // `Table::new` would clamp the shape and drop the rows past it, with their text.
        let (rows, _) = designcraft_doc::clamped_size(data.len(), cols as usize);
        if rows < data.len() {
            return Err(bad(ID, format!("the text makes {} rows; a table of {cols} columns has at most {rows}", data.len())));
        }
        let pf = st.paras[pa].clone();
        let cf = st.format_after(a).clone();
        let mut table = Table::from_strings(id, &data, width, &pf, &cf);
        table.options.direction = direction;
        table.adopt_runs(st, &slices);
        if let Some((ts, cells)) = &style {
            ts.apply_to(&mut table, cells);
        }
        let len0 = st.len();
        st.delete(a..b);
        let anchor = st.insert_table(a, table);
        let ins_len = st.len().saturating_sub(len0.saturating_sub(b - a));
        d.adjust_text_ranges(t.story, a..b, ins_len);
        *sel = Selection::text(TextSel::caret(t.story, anchor));
        let mut out = json!({"table": id, "rows": data.len()});
        if let Some(warning) = crate::cmd::edit::tables_past_paths_warning(d, t.story, [id]) {
            out["warnings"] = json!([warning]);
        }
        Ok(out)
    })
}

/// Where table `table` of `story`'s tree is anchored: the cell holding it, or `None` for the
/// story's own text.
fn table_parent(d: &designcraft_doc::Document, story: designcraft_doc::StoryId, table: u64, cmd: &str) -> Result<Option<CellAddr>> {
    d.story(story).and_then(|st| st.table_parent(table)).ok_or_else(|| bad(cmd, format!("no table {table}")))
}

pub(super) fn convert_to_text(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.convertToText")?;
    let col_sep = separator(p, "columnSeparator", "\t", "table.convertToText")?;
    let row_sep = separator(p, "rowSeparator", "\n", "table.convertToText")?;
    s.edit(|d, sel| {
        let parent = table_parent(d, g.story, g.table, "table.convertToText")?;
        let st = d.text_story_mut(g.story, parent).ok_or_else(|| bad("table.convertToText", "no story"))?;
        let (a, n) = st.table_to_text(g.table, &col_sep, &row_sep).ok_or_else(|| bad("table.convertToText", "no anchor"))?;
        if parent.is_none() {
            d.adjust_text_ranges(g.story, a..a + designcraft_doc::TABLE_ANCHOR.len_utf8(), n);
        }
        *sel = Selection::text(TextSel { cell: parent, ..TextSel::caret(g.story, a + n) });
        ok()
    })
}

pub(super) fn delete_table(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.delete")?;
    s.edit(|d, sel| {
        let parent = table_parent(d, g.story, g.table, "table.delete")?;
        let (caption, r, len) = {
            let st = d.text_story_mut(g.story, parent).ok_or_else(|| bad("table.delete", "no story"))?;
            // The caption paragraphs go with the table.
            let caption = super::caption::remove(st, g.table);
            let a = st.table_anchor(g.table).ok_or_else(|| bad("table.delete", "no anchor"))?;
            // Remove the anchor paragraph (with one separator) so no empty paragraph is left behind.
            let end = a + designcraft_doc::TABLE_ANCHOR.len_utf8();
            let r = if &st.text[end..] == "\n" && a > 0 && st.text[..a].ends_with('\n') {
                // Inserted at the end of the story: remove the empty paragraph after it too.
                a - 1..end + 1
            } else if st.text[end..].starts_with('\n') {
                a..end + 1
            } else if a > 0 && st.text[..a].ends_with('\n') {
                a - 1..end
            } else {
                a..end
            };
            st.delete(r.clone());
            (caption, r, st.len())
        };
        if parent.is_none() {
            if let Some(c) = caption {
                d.adjust_text_ranges(g.story, c, 0);
            }
            d.adjust_text_ranges(g.story, r.clone(), 0);
        }
        *sel = Selection::text(TextSel { cell: parent, ..TextSel::caret(g.story, r.start.min(len)) });
        ok()
    })
}

// ---------- rows and columns ----------

pub(super) fn insert_row(s: &mut Session, p: &Value, above: Option<bool>) -> Result<Value> {
    let g = target(s, p, "table.insertRow")?;
    let above = above.unwrap_or(str_param(p, "where") == Some("above"));
    let n = count(p, "table.insertRow", designcraft_doc::MAX_TABLE_ROWS)?;
    // The new rows copy the target's first row above it, its last below it.
    let (at, src) = if above { (g.range.r0, g.range.r0) } else { (g.range.r1 + 1, g.range.r1) };
    edit_table_inserting(s, &g, "table.insertRow", (at, n, true), |t| {
        t.check_growth(n, 0).map_err(|e| bad("table.insertRow", e))?;
        t.insert_rows_from(at, n, src);
        Ok(json!({"rows": t.nrows()}))
    })
}

/// [`edit_table`] for an edit that inserts `n` rows (`rows`) or columns at `at`: selections at or
/// after it follow their cells before they are clamped, so a caret keeps its offset in its own cell.
pub(super) fn edit_table_inserting<T>(
    s: &mut Session,
    g: &super::target::Tgt,
    cmd: &str,
    (at, n, rows): (usize, usize, bool),
    f: impl FnOnce(&mut Table) -> Result<T>,
) -> Result<T> {
    s.edit(|d, sel| {
        let styles = std::sync::Arc::clone(&d.styles);
        let st = d.story_mut(g.story).ok_or_else(|| bad(cmd, "no story"))?;
        let t = st.find_table_mut(g.table).ok_or_else(|| bad(cmd, "no table"))?;
        let r = styles.keep_region_styles(t, f)?;
        shift_selection(sel, g.table, at, n, rows);
        clamp_selection(d, sel);
        Ok(r)
    })
}

/// After inserting rows/columns at `at`, selections at or after it follow their cells.
fn shift_selection(sel: &mut Selection, table: u64, at: usize, n: usize, rows: bool) {
    if let Some(t) = sel.text.as_mut()
        && let Some(c) = t.cell.as_mut()
        && c.table == table
    {
        let v = if rows { &mut c.row } else { &mut c.col };
        if *v >= at {
            *v += n;
        }
    }
    if let Some(ts) = sel.cells.as_mut()
        && ts.table == table
    {
        let (a, b) = if rows { (&mut ts.range.r0, &mut ts.range.r1) } else { (&mut ts.range.c0, &mut ts.range.c1) };
        if *a >= at {
            *a += n;
        }
        if *b >= at {
            *b += n;
        }
    }
}

pub(super) fn insert_col(s: &mut Session, p: &Value, left: Option<bool>) -> Result<Value> {
    let g = target(s, p, "table.insertColumn")?;
    let left = left.unwrap_or(str_param(p, "where") == Some("left"));
    let rtl = s
        .doc()?
        .doc
        .story(g.story)
        .and_then(|st| st.find_table(g.table))
        .is_some_and(|t| t.options.direction == designcraft_doc::TextDirection::RightToLeft);
    let n = count(p, "table.insertColumn", designcraft_doc::MAX_TABLE_COLS)?;
    // In logical order: the new columns copy the target's first column before it, its last after it.
    let (at, src) = if left != rtl { (g.range.c0, g.range.c0) } else { (g.range.c1 + 1, g.range.c1) };
    let width = p.get("width").and_then(Value::as_f64);
    edit_table_inserting(s, &g, "table.insertColumn", (at, n, false), |t| {
        t.check_growth(0, n).map_err(|e| bad("table.insertColumn", e))?;
        let w = width.unwrap_or_else(|| t.columns[src.min(t.ncols() - 1)].width);
        t.insert_cols_from(at, n, w, src);
        Ok(json!({"columns": t.ncols()}))
    })
}

pub(super) fn delete_rows(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.deleteRow")?;
    let all = s.doc()?.doc.story(g.story).and_then(|x| x.find_table(g.table)).is_some_and(|t| g.range.r0 == 0 && g.range.r1 + 1 >= t.nrows());
    if all {
        return delete_table(s, p);
    }
    edit_table(s, &g, "table.deleteRow", |t| {
        t.delete_rows(g.range.r0, g.range.r1 - g.range.r0 + 1);
        Ok(json!({"rows": t.nrows()}))
    })
}

pub(super) fn delete_cols(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.deleteColumn")?;
    let all = s.doc()?.doc.story(g.story).and_then(|x| x.find_table(g.table)).is_some_and(|t| g.range.c0 == 0 && g.range.c1 + 1 >= t.ncols());
    if all {
        return delete_table(s, p);
    }
    edit_table(s, &g, "table.deleteColumn", |t| {
        t.delete_cols(g.range.c0, g.range.c1 - g.range.c0 + 1);
        Ok(json!({"columns": t.ncols()}))
    })
}

pub(super) fn merge(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.merge")?;
    let r = edit_table(s, &g, "table.merge", |t| {
        t.merge(g.range).map_err(|e| bad("table.merge", e))?;
        Ok(t.expand_range(g.range))
    })?;
    // The caret goes to the merged cell.
    let st = s.doc_mut()?;
    st.selection = Selection::text(TextSel {
        story: g.story,
        anchor: 0,
        focus: 0,
        frame: st.selection.text.and_then(|t| t.frame),
        cell: Some(CellAddr { table: g.table, row: r.r0, col: r.c0 }),
    });
    ok()
}

pub(super) fn split(s: &mut Session, p: &Value, horizontal: bool) -> Result<Value> {
    let g = target(s, p, "table.split")?;
    edit_table(s, &g, "table.split", |t| {
        t.split_cells(g.range, horizontal).map_err(|e| bad("table.split", e))?;
        Ok(json!({"rows": t.nrows(), "cols": t.ncols()}))
    })
}

pub(super) fn unmerge(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.unmerge")?;
    edit_table(s, &g, "table.unmerge", |t| {
        for r in g.range.r0..=g.range.r1 {
            for c in g.range.c0..=g.range.c1 {
                t.unmerge(r, c);
            }
        }
        ok()
    })
}

/// Convert Rows is greyed out unless the selected cells (or the caret's cell) can change kind.
pub(super) fn can_convert_rows(s: &Session, kind: RowKind) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    if st.selection.cells.is_none() {
        in_cell(s)?;
    }
    let g = target(s, &Value::Null, "table.convertRows").map_err(|e| e.to_string())?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or("no table")?;
    t.convert_rows_counts(g.range.r0, g.range.r1, kind).map(|_| ())
}

pub(super) fn convert_rows(s: &mut Session, p: &Value, kind: RowKind) -> Result<Value> {
    const ID: &str = "table.convertRows";
    let g = target(s, p, ID)?;
    edit_table(s, &g, ID, |t| {
        let (h, f) = t.convert_rows_counts(g.range.r0, g.range.r1, kind).map_err(|e| bad(ID, e))?;
        t.set_header_footer(h, f);
        Ok(json!({"headerRows": h, "footerRows": f}))
    })
}

/// To Header Columns is greyed out unless the selected cells (or the caret's cell) are columns
/// that can become header columns.
pub(super) fn can_convert_cols(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    if st.selection.cells.is_none() {
        in_cell(s)?;
    }
    let g = target(s, &Value::Null, "table.convertColumnsToHeader").map_err(|e| e.to_string())?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or("no table")?;
    t.convert_cols_counts(g.range.c0, g.range.c1).map(|_| ())
}

pub(super) fn convert_cols(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.convertColumnsToHeader";
    let g = target(s, p, ID)?;
    edit_table(s, &g, ID, |t| {
        let (n, side) = t.convert_cols_counts(g.range.c0, g.range.c1).map_err(|e| bad(ID, e))?;
        t.options.header_cols = u32::try_from(n).unwrap_or(u32::MAX);
        t.options.header_cols_side = side;
        Ok(json!({"headerColumns": n, "side": side}))
    })
}
