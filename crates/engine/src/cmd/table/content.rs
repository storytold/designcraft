use designcraft_doc::Fitting;

use super::selection::cell_at;
use super::target::{clamp_selection, edit_table, target};
use super::{CellAddr, CellRange, Result, Selection, Session, TableSel, TextSel, Value, bad, json};

pub(super) fn drop_cells(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.dropCells";
    let frame = crate::cmd::id_param(p, "frame").ok_or_else(|| bad(ID, "`frame` required"))?;
    let pt = |k: &str| -> Result<designcraft_geom::Point> {
        let a = p.get(k).and_then(Value::as_array).ok_or_else(|| bad(ID, format!("`{k}` required")))?;
        Ok(designcraft_geom::Point::new(a.first().and_then(Value::as_f64).unwrap_or(0.0), a.get(1).and_then(Value::as_f64).unwrap_or(0.0)))
    };
    let (from, to) = (pt("from")?, pt("to")?);
    let copy = crate::cmd::bool_or(p, "copy", false);
    let sel = s.doc()?.selection.cells;
    let hit_from = cell_at(s, frame, from);
    let hit_to = cell_at(s, frame, to);
    if let (Some(ts), Some((sid, tid, fr, fc)), Some((_, tid2, tr, tc))) = (sel, hit_from, hit_to)
        && ts.story == sid
        && ts.table == tid
        && tid2 == tid
        && s.doc()?.doc.story(sid).and_then(|st| st.find_table(tid)).is_some_and(|t| t.selected_owners(ts.range).binary_search(&(fr, fc)).is_ok())
    {
        let (nr, nc) = {
            let t = s.doc()?.doc.story(sid).and_then(|st| st.find_table(tid)).ok_or_else(|| bad(ID, "no table"))?;
            (t.nrows(), t.ncols())
        };
        let r = ts.range;
        let rows = r.c0 == 0 && r.c1 + 1 == nc;
        let cols = r.r0 == 0 && r.r1 + 1 == nr;
        if rows || cols {
            let (lo, hi, target) = if rows { (r.r0, r.r1, tr) } else { (r.c0, r.c1, tc) };
            if target >= lo && target <= hi {
                return Ok(if copy { json!({"copied": 0}) } else { json!({"moved": 0}) });
            }
            if copy {
                return copy_tracks(s, ts, rows, lo, hi, target);
            }
            let n = hi - lo + 1;
            let r2 = s.edit(|d, selm| {
                let styles = std::sync::Arc::clone(&d.styles);
                let t = d.story_mut(sid).and_then(|st| st.find_table_mut(tid)).ok_or_else(|| bad(ID, "no table"))?;
                let mv = |t: &mut designcraft_doc::Table, a: usize, b: usize| if rows { t.move_row(a, b) } else { t.move_col(a, b) };
                let new_lo = styles.keep_region_styles(t, |t| -> Result<usize> {
                    Ok(if target > hi {
                        for _ in 0..n {
                            mv(t, lo, target).map_err(|e| bad(ID, e))?;
                        }
                        target + 1 - n
                    } else {
                        for k in 0..n {
                            mv(t, lo + k, target + k).map_err(|e| bad(ID, e))?;
                        }
                        target
                    })
                })?;
                let range =
                    if rows { CellRange::new(new_lo, r.c0, new_lo + n - 1, r.c1) } else { CellRange::new(r.r0, new_lo, r.r1, new_lo + n - 1) };
                selm.cells = Some(TableSel { range, ..ts });
                Ok(json!({"moved": n, "to": new_lo}))
            })?;
            return Ok(r2);
        }
    }
    // Not a row/column drag: select text from the press to the release.
    s.execute("text.placeCaret", &json!({"frame": frame.0, "point": [from.x, from.y]}))?;
    s.execute("text.extendTo", &json!({"frame": frame.0, "point": [to.x, to.y]}))
}

/// `table.dropCells {copy}`: copies of whole tracks `lo..=hi` (rows when `rows`) go before track
/// `target` when it comes before them, else after it, and become the selection. Their cells are
/// adopted as pasted text is, so anchored objects, graphics and nested tables get fresh ids.
fn copy_tracks(s: &mut Session, ts: TableSel, rows: bool, lo: usize, hi: usize, target: usize) -> Result<Value> {
    const ID: &str = "table.dropCells";
    let doc = s.doc()?.doc.clone();
    let t = doc.story(ts.story).and_then(|st| st.find_table(ts.table)).ok_or_else(|| bad(ID, "no table"))?;
    if t.merged_cross_tracks(!rows, lo, hi) {
        return Err(bad(ID, "unmerge the cells that cross the selection's edge first"));
    }
    let part = t.extract_tracks(!rows, lo, hi);
    let regions = doc.styles.region_names(t, t.track_range(!rows, lo, hi - lo + 1));
    let source = crate::cmd::edit::track_source(&doc, &part);
    let at = if target < lo { target } else { target + 1 };
    let frame = s.doc()?.selection.text.filter(|t| t.story == ts.story).and_then(|t| t.frame);
    s.edit(|d, selm| {
        let (mut part, from) = crate::cmd::edit::adopt_tracks(d, part, &source)?;
        let chains = from.copied_chains(&regions, &part.cells);
        d.fresh_cell_table_ids(ts.story, &mut part);
        let styles = std::sync::Arc::clone(&d.styles);
        let t = d.story_mut(ts.story).and_then(|st| st.find_table_mut(ts.table)).ok_or_else(|| bad(ID, "no table"))?;
        let n = styles
            .keep_region_styles_inserting(t, &mut part, &chains, |t, part| t.insert_track_table(!rows, at, target, part, false))
            .map_err(|e| bad(ID, e))?;
        // The copies become the selection, with the caret in their first cell: rows inserted
        // above would otherwise leave the caret's row number naming a different row.
        let range = t.track_range(!rows, at, n);
        let (row, col) = t.owner(range.r0, range.c0);
        *selm = Selection {
            cells: Some(TableSel { range, ..ts }),
            text: Some(TextSel { story: ts.story, anchor: 0, focus: 0, frame, cell: Some(CellAddr { table: ts.table, row, col }) }),
            ..Default::default()
        };
        Ok(json!({"copied": n, "to": at}))
    })
}

pub(super) fn place_graphic(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.placeGraphic";
    let g = target(s, p, ID)?;
    let source = crate::cmd::file::read_source(p)?;
    let bytes = &source.bytes;
    let ((pw, ph), (nw, nh), svg_warning) = if designcraft_images::is_svg(bytes) {
        let ((nw, nh), usage) =
            designcraft_images::svg_natural_size_with_usage(bytes).ok_or_else(|| bad(ID, designcraft_render::unreadable_reason(bytes)))?;
        ((nw.round().max(1.0) as u32, nh.round().max(1.0) as u32), (nw, nh), crate::cmd::file::omitted_svg_warning(&source.name, &usage))
    } else {
        let (pw, ph) = designcraft_render::image_size(bytes).ok_or_else(|| bad(ID, designcraft_render::unreadable_reason(bytes)))?;
        let (nw, nh) = designcraft_render::natural_size(bytes, 0).ok_or_else(|| bad(ID, "invalid image dimensions"))?;
        ((pw, ph), (nw, nh), None)
    };
    let fit = match p.get("fit").and_then(Value::as_str) {
        Some("fill") => Fitting::FillProportionally,
        Some("none") => Fitting::None,
        _ => Fitting::FitProportionally,
    };
    // Compute fitting before the edit: a small EPS can overflow in a huge cell.
    let t = s.doc()?.doc.story(g.story).and_then(|st| st.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let (r, c) = t.owner(g.range.r0, g.range.c0);
    let xf = fit_in_cell(t, (r, c), (nw, nh), fit, ID)?;
    let mut asset = designcraft_doc::Asset {
        name: source.name.clone(),
        mime: designcraft_render::image_mime(bytes).to_string(),
        pixels: Some((pw, ph)),
        ..Default::default()
    };
    // The colour policy applies as it does to file.place.
    let color = crate::cmd::file::policy_color(bytes);
    let pending = source.give(&mut asset, crate::cmd::file::document_of(s).as_deref());
    let mut placed = s.edit(|d, sel| {
        let fresh = designcraft_doc::AssetId(d.alloc());
        let aid = d.add_asset(designcraft_doc::Asset { id: fresh, ..asset });
        let st = d.story_mut(g.story).ok_or_else(|| bad(ID, "no story"))?;
        let t = st.find_table_mut(g.table).ok_or_else(|| bad(ID, "no table"))?;
        let cell = t.cell_mut(r, c).ok_or_else(|| bad(ID, format!("no cell {r},{c}")))?;
        cell.graphic = Some(designcraft_doc::Graphic { color, ..cell_graphic(aid, (nw, nh), xf, fit) });
        clamp_selection(d, sel);
        Ok(json!({"asset": aid.0, "row": r, "col": c}))
    })?;
    if let Some(warning) = svg_warning {
        placed["warnings"] = json!([warning]);
    }
    crate::cmd::file::prepare_placed(s, pending);
    Ok(placed)
}

/// The transform that places a picture of natural size `natural` in the graphic content box of the
/// cell at `at` of `t` with `fit`. In rows that grow (At Least) both fits scale it to the box's
/// width; in a fixed row it fits or fills the box, centred, and `Fitting::None` keeps its size.
/// Refuses a cell span the table doesn't have and a placement that would overflow (a small EPS in
/// a huge cell).
pub(crate) fn fit_in_cell(
    t: &designcraft_doc::Table,
    at: (usize, usize),
    natural: (f64, f64),
    fit: Fitting,
    cmd: &str,
) -> Result<designcraft_geom::Affine> {
    let ((r, c), (nw, nh)) = (at, natural);
    let cell = t.cell(r, c).ok_or_else(|| bad(cmd, "no cell"))?;
    let (rs, cs) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
    let w: f64 = t.columns.get(c..c.saturating_add(cs).min(t.ncols())).ok_or_else(|| bad(cmd, "invalid cell span"))?.iter().map(|x| x.width).sum();
    let rows = t.rows.get(r..r.saturating_add(rs).min(t.nrows())).ok_or_else(|| bad(cmd, "invalid cell span"))?;
    let ins = cell.graphic_box_insets();
    let bw = (w - ins[1] - ins[3]).max(1.0);
    let (k, bh, centred) = if rows.iter().all(|x| x.mode == designcraft_doc::RowHeightMode::AtLeast) {
        // The row grows to the image, so both fits scale it to the content-box width.
        let k = if fit == Fitting::None { 1.0 } else { bw / nw };
        (k, nh * k, false)
    } else {
        // A fixed row: fit the image to the box its stored row heights leave.
        let bh = (rows.iter().map(|x| x.height).sum::<f64>() - ins[0] - ins[2]).max(1.0);
        let k = match fit {
            Fitting::FillProportionally => (bw / nw).max(bh / nh),
            Fitting::None => 1.0,
            _ => (bw / nw).min(bh / nh),
        };
        (k, bh, fit != Fitting::None)
    };
    let at = if centred { ((bw - nw * k) / 2.0, (bh - nh * k) / 2.0) } else { (0.0, 0.0) };
    let xf = designcraft_geom::Affine::translate(at) * designcraft_geom::Affine::scale(k);
    crate::cmd::file::validate_placement((nw, nh), designcraft_geom::Rect::new(0.0, 0.0, bw, bh), xf, cmd)?;
    Ok(xf)
}

/// A cell graphic showing `asset` at `xf` from [`fit_in_cell`], with the fitting it was placed with.
pub(crate) fn cell_graphic(
    asset: designcraft_doc::AssetId,
    natural: (f64, f64),
    xf: designcraft_geom::Affine,
    fit: Fitting,
) -> designcraft_doc::Graphic {
    designcraft_doc::Graphic {
        layer_options: None,
        asset,
        size: natural,
        xf,
        clip: None,
        auto_fit: fit,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        transparency: Default::default(),
        color: None,
    }
}

pub(super) fn sort_rows(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.sortRows";
    let g = target(s, p, ID)?;
    let col = sort_column(p, "column")?.unwrap_or(g.range.c0);
    let desc = p.get("descending").and_then(Value::as_bool).unwrap_or(false);
    let then = sort_column(p, "thenBy")?.map(|c| (c, p.get("thenDescending").and_then(Value::as_bool).unwrap_or(false)));
    let range = g.range;
    {
        let t = s.doc()?.doc.story(g.story).and_then(|st| st.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
        let (nr, nc) = (t.nrows(), t.ncols());
        if let Some(c) = std::iter::once(col).chain(then.map(|(c, _)| c)).find(|&c| c >= nc) {
            return Err(bad(ID, format!("no column {c}")));
        }
        let (h, body_end) = (t.header_rows(), nr.saturating_sub(t.footer_rows()));
        let (lo, hi) = sort_scope(h, body_end, range.r0, range.r1);
        // One body row or none is already in order: nothing to edit, so no undo step.
        if hi < lo + 1 {
            return Ok(json!({"sorted": body_end.saturating_sub(h)}));
        }
    }
    edit_table(s, &g, ID, |t| {
        let (nr, nc) = (t.nrows(), t.ncols());
        let (h, f) = (t.header_rows(), t.footer_rows());
        let (lo, hi) = sort_scope(h, nr.saturating_sub(f), range.r0, range.r1);
        let spans_into = |r: usize, span: u32| r <= hi && r + span as usize > lo;
        if (0..nr).any(|r| (0..nc).any(|c| t.cell(r, c).is_some_and(|x| x.row_span > 1 && spans_into(r, x.row_span)))) {
            return Err(bad(ID, "unmerge cells that span rows first"));
        }
        let owners = t.owners();
        let key = |r: usize, c: usize| {
            let (orow, ocol) = owners.get(r * nc + c).copied().unwrap_or((r, c));
            SortKey::of(t.cell(orow, ocol).map_or("", |x| x.text.text.as_str()))
        };
        let mut order: Vec<(usize, SortKey, Option<SortKey>)> = (lo..=hi).map(|r| (r, key(r, col), then.map(|(c, _)| key(r, c)))).collect();
        // `sort_by` is stable: rows with equal keys keep their order.
        order.sort_by(|a, b| {
            let first = a.1.cmp_in(&b.1, desc);
            match (&a.2, &b.2, then) {
                (Some(x), Some(y), Some((_, then_desc))) => first.then_with(|| x.cmp_in(y, then_desc)),
                _ => first,
            }
        });
        let rows = t.rows.clone();
        let cells = t.cells.clone();
        for (k, (src, _, _)) in order.iter().enumerate() {
            let dst = lo + k;
            t.rows[dst] = rows[*src].clone();
            t.cells[dst * nc..(dst + 1) * nc].clone_from_slice(&cells[src * nc..(src + 1) * nc]);
        }
        Ok(json!({"sorted": order.len()}))
    })
}

/// The column number in `key`, if given (`null` counts as not given, as the Sort dialog's Then By None sends it).
fn sort_column(p: &Value, key: &str) -> Result<Option<usize>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|c| usize::try_from(c).ok())
            .map(Some)
            .ok_or_else(|| bad("table.sortRows", format!("`{key}` must be a column number"))),
    }
}

/// The rows Sort reorders, `lo..=hi`: the body rows (`body_start..body_end`) inside the target rows `r0..=r1` when they
/// are two or more, else every body row. `hi < lo + 1` when there are fewer than two.
fn sort_scope(body_start: usize, body_end: usize, r0: usize, r1: usize) -> (usize, usize) {
    let last = body_end.saturating_sub(1);
    let (a, b) = (r0.max(body_start), r1.min(last));
    if b > a { (a, b) } else { (body_start, last) }
}

/// One cell's sort key: its trimmed text read as a number, as text, or empty.
#[derive(Debug, PartialEq)]
enum SortKey {
    Number(f64),
    Text(String),
    Empty,
}

impl SortKey {
    fn of(text: &str) -> SortKey {
        let text = text.trim();
        if text.is_empty() {
            return SortKey::Empty;
        }
        let plain = text.replace(',', "");
        if is_decimal(&plain)
            && let Ok(n) = plain.parse::<f64>()
        {
            return SortKey::Number(n);
        }
        SortKey::Text(text.to_lowercase())
    }

    /// Numbers by value, then text, then empty cells; descending reverses numbers and text and keeps empty cells last.
    /// A total order, so sorting with it never panics.
    fn cmp_in(&self, other: &SortKey, descending: bool) -> std::cmp::Ordering {
        use SortKey::{Empty, Number, Text};
        use std::cmp::Ordering::{Equal, Greater, Less};
        let o = match (self, other) {
            (Empty, Empty) => return Equal,
            (Empty, _) => return Greater,
            (_, Empty) => return Less,
            (Number(a), Number(b)) => a.total_cmp(b),
            (Number(_), Text(_)) => Less,
            (Text(_), Number(_)) => Greater,
            (Text(a), Text(b)) => a.cmp(b),
        };
        if descending { o.reverse() } else { o }
    }
}

/// An optional sign, digits, and an optional `.` with digits: `-12`, `1250.5`; not `1e5`, `inf`, `NaN` or `.5`.
fn is_decimal(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (int, frac) = s.split_once('.').map_or((s, None), |(i, f)| (i, Some(f)));
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    digits(int) && frac.is_none_or(digits)
}

#[cfg(test)]
mod sort_tests {
    use serde_json::json;

    use crate::Session;

    fn distribution_session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
        for (row, height) in [(0, 25), (1, 40), (2, 80), (3, 30)] {
            s.execute("table.setRowHeight", &json!({"row": row, "height": height, "mode": "exactly"})).unwrap();
            s.execute("table.setCell", &json!({"row": row, "col": 0, "text": format!("row {row}")})).unwrap();
        }
        s
    }

    fn table(s: &Session) -> designcraft_doc::Table {
        (**s.doc().unwrap().doc.stories.values().flat_map(|st| st.tables.values()).next().unwrap()).clone()
    }

    #[test]
    fn distribute_selected_rows_preserves_height_content_and_undo() {
        let mut s = distribution_session();
        s.execute("table.select", &json!({"rows": [1, 2], "what": "row"})).unwrap();
        let before = table(&s);
        let selection = s.doc().unwrap().selection.cells;
        let result = s.execute("table.distributeRows", &json!({})).unwrap();
        assert_eq!(result, json!({"rows": 2, "height": 60.0}));
        let after = table(&s);
        assert_eq!(after.rows.iter().map(|r| r.height).collect::<Vec<_>>(), [25.0, 60.0, 60.0, 30.0]);
        assert_eq!(after.cells, before.cells);
        assert_eq!(after.rows[0].kind, before.rows[0].kind);
        assert_eq!(s.doc().unwrap().selection.cells, selection);
        let st = s.doc().unwrap();
        let sid = st.doc.stories.values().find(|st| !st.tables.is_empty()).unwrap().id;
        let cs = s.cache.get(&st.doc, sid, None);
        let heights: Vec<_> =
            cs.frames.iter().flat_map(|f| &f.tables).flat_map(|f| &f.cells).filter(|c| c.col == 0).map(|c| c.rect.height()).collect();
        assert_eq!(heights, [25.0, 60.0, 60.0, 30.0]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(table(&s), before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(table(&s), after);
    }

    #[test]
    fn distribution_uses_content_grown_heights_and_explicit_table() {
        let mut s = distribution_session();
        s.execute("table.setRowHeight", &json!({"rows": [1, 2], "height": 3, "mode": "atLeast"})).unwrap();
        s.execute("table.setCell", &json!({"row": 2, "col": 0, "text": "one\ntwo\nthree"})).unwrap();
        let st = s.doc().unwrap();
        let story = st.doc.stories.values().find(|st| !st.tables.is_empty()).unwrap();
        let (sid, tid) = (story.id, *story.tables.keys().next().unwrap());
        let cs = s.cache.get(&st.doc, sid, None);
        let total: f64 = cs
            .frames
            .iter()
            .flat_map(|f| &f.tables)
            .flat_map(|f| &f.cells)
            .filter(|c| c.col == 0 && (1..=2).contains(&c.row))
            .map(|c| c.rect.height())
            .sum();
        let result = s.execute("table.distributeRows", &json!({"story": sid.0, "table": tid, "rows": [1, 2]})).unwrap();
        assert!((result["height"].as_f64().unwrap() * 2.0 - total).abs() < 1e-6);
        assert!(table(&s).rows[1].height > 3.0);
        assert_eq!(table(&s).rows[1].mode, designcraft_doc::RowHeightMode::Exactly);
    }

    #[test]
    fn distribution_keeps_column_spans_and_caret() {
        let mut s = distribution_session();
        s.execute("table.merge", &json!({"rows": [1, 1], "cols": [0, 1]})).unwrap();
        let before = table(&s);
        let caret = s.doc().unwrap().selection.text;
        let result = s.execute("table.distributeRows", &json!({"rows": [2, 1]})).unwrap();
        assert_eq!(result["height"], 60.0);
        assert_eq!(table(&s).cell(1, 0).unwrap().col_span, 2);
        assert_eq!(table(&s).cells, before.cells);
        assert_eq!(s.doc().unwrap().selection.text, caret);
    }

    #[test]
    fn distribution_rejects_merges_and_missing_rows_without_changes() {
        let mut s = distribution_session();
        s.execute("table.merge", &json!({"rows": [1, 2], "cols": [0, 0]})).unwrap();
        let before = table(&s);
        assert!(s.execute("table.distributeRows", &json!({"rows": [1, 2]})).is_err());
        assert_eq!(table(&s), before);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("table.setRowHeight", &json!({"rows": [0, 3], "height": 10000, "mode": "exactly"})).unwrap();
        let before = table(&s);
        assert!(s.execute("table.distributeRows", &json!({"rows": [0, 3]})).is_err());
        assert_eq!(table(&s), before);
        assert!(s.execute("table.distributeRows", &json!({"rows": [0, 99]})).is_err());
        for params in
            [json!({"rows": "all"}), json!({"rows": [0]}), json!({"rows": [-1, 2]}), json!({"row": 1.5}), json!({"table": "bad"}), json!([])]
        {
            assert!(s.execute("table.distributeRows", &params).is_err(), "{params}");
            assert_eq!(table(&s), before);
        }
    }

    #[test]
    fn sort_body_rows_by_a_column() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
        let cells = [("Name", "Qty"), ("pear", "10"), ("Apple", "9"), ("fig", "100")];
        for (r, (a, b)) in cells.iter().enumerate() {
            s.execute("table.setCell", &json!({"rows": [r, r], "cols": [0, 0], "text": a})).unwrap();
            s.execute("table.setCell", &json!({"rows": [r, r], "cols": [1, 1], "text": b})).unwrap();
        }
        let col = |s: &Session, c: usize| -> Vec<String> {
            let d = &s.doc().unwrap().doc;
            let t = d.stories.values().flat_map(|st| st.tables.values()).next().unwrap();
            (0..t.nrows()).map(|r| t.cell(r, c).unwrap().text.text.clone()).collect()
        };
        s.execute("table.sortRows", &json!({"column": 0})).unwrap();
        assert_eq!(col(&s, 0), ["Name", "Apple", "fig", "pear"], "header stays; case-insensitive");
        s.execute("table.sortRows", &json!({"column": 1, "descending": true})).unwrap();
        assert_eq!(col(&s, 1), ["Qty", "100", "10", "9"], "numbers by value");
        s.execute("table.splitVertically", &json!({"rows": [1, 1], "cols": [0, 0]})).unwrap();
        let r = s.execute("table.splitHorizontally", &json!({"rows": [0, 0], "cols": [1, 1]})).unwrap();
        assert_eq!((r["rows"].as_u64(), r["cols"].as_u64()), (Some(5), Some(3)));
    }

    #[test]
    fn graphic_cells_draw_their_image() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        // A red image into the first cell.
        let px: Vec<u8> = (0..40 * 40).flat_map(|_| [255, 0, 0, 255]).collect();
        let png = designcraft_render::Rendered { width: 40, height: 40, pixels: px }.to_png();
        s.execute("table.setCell", &json!({"rows": [0, 0], "cols": [0, 0], "text": ""})).unwrap();
        let g = s.execute("table.placeGraphic", &json!({"base64": crate::cmd::file::base64_encode(&png), "name": "r.png", "fit": "fill"})).unwrap();
        assert_eq!((g["row"].as_u64(), g["col"].as_u64()), (Some(0), Some(0)));
        let d = s.doc().unwrap().doc.clone();
        let st = d.stories.values().find(|st| !st.tables.is_empty()).unwrap();
        let t = st.tables.values().next().unwrap();
        let cs = s.cache.get(&d, st.id, None);
        let cell = cs.frames[0].tables[0].cells.iter().find(|c| c.row == 0 && c.col == 0).unwrap().clone();
        let fx = d.item(cs.frames[0].frame).unwrap().xf;
        let centre = fx * cell.clip.center();
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        let p = img.pixel(centre.x as u32, centre.y as u32);
        assert!(p[0] > 200 && p[1] < 60, "red in the graphic cell: {p:?}");
        assert!(t.cell(0, 0).unwrap().graphic.is_some());
        s.execute("table.textCell", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.stories.values().flat_map(|st| st.tables.values()).all(|t| t.cell(0, 0).unwrap().graphic.is_none()));
    }

    #[test]
    fn move_rows_and_columns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 3, "cols": 2})).unwrap();
        for (r, c, t) in [(0, 0, "a"), (1, 0, "b"), (2, 0, "c"), (0, 1, "x")] {
            s.execute("table.setCell", &json!({"rows": [r, r], "cols": [c, c], "text": t})).unwrap();
        }
        let cell = |s: &Session, r: usize, c: usize| {
            let d = &s.doc().unwrap().doc;
            let t = d.stories.values().flat_map(|st| st.tables.values()).next().unwrap();
            t.cell(r, c).unwrap().text.text.clone()
        };
        // Dragging a selected row onto the last row moves it there.
        let d = s.doc().unwrap().doc.clone();
        let (sid, tid) = d.stories.values().find_map(|st| st.tables.keys().next().map(|k| (st.id, *k))).unwrap();
        let fid = d.stories[&sid].frames[0];
        let cs = s.cache.get(&d, sid, None);
        let cells = &cs.frames[0].tables[0].cells;
        let centre = |r: usize| {
            let c = cells.iter().find(|c| c.row == r && c.col == 0).unwrap().rect.center();
            d.text_xf(d.item(fid).unwrap()) * c
        };
        let (from, to) = (centre(0), centre(2));
        s.execute("table.select", &json!({"story": sid.0, "table": tid, "rows": [0, 0], "what": "row"})).unwrap();
        let r2 = s.execute("table.dropCells", &json!({"frame": fid.0, "from": [from.x, from.y], "to": [to.x, to.y]})).unwrap();
        assert_eq!(r2["moved"], 1);
        assert_eq!([cell(&s, 0, 0), cell(&s, 1, 0), cell(&s, 2, 0)], ["b", "c", "a"]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!([cell(&s, 0, 0), cell(&s, 1, 0), cell(&s, 2, 0)], ["a", "b", "c"]);
        s.execute("table.moveRow", &json!({"from": 0, "to": 2})).unwrap();
        assert_eq!([cell(&s, 0, 0), cell(&s, 1, 0), cell(&s, 2, 0)], ["b", "c", "a"]);
        s.execute("table.moveColumn", &json!({"from": 1, "to": 0})).unwrap();
        assert_eq!((cell(&s, 2, 0), cell(&s, 2, 1)), ("x".to_string(), "a".to_string()));
    }

    #[test]
    fn move_row_cannot_move_a_header_row_out_of_place() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
        assert!(s.execute("table.moveRow", &json!({"from": 0, "to": 2})).is_err());
        s.doc().unwrap().doc.check().unwrap();
        // Dragging the selected header row onto the last body row is refused too.
        let d = s.doc().unwrap().doc.clone();
        let (sid, tid) = d.stories.values().find_map(|st| st.tables.keys().next().map(|k| (st.id, *k))).unwrap();
        let fid = d.stories[&sid].frames[0];
        let cs = s.cache.get(&d, sid, None);
        let cells = &cs.frames[0].tables[0].cells;
        let centre = |r: usize| {
            let c = cells.iter().find(|c| c.row == r && c.col == 0).unwrap().rect.center();
            d.text_xf(d.item(fid).unwrap()) * c
        };
        let (from, to) = (centre(0), centre(2));
        s.execute("table.select", &json!({"story": sid.0, "table": tid, "rows": [0, 0], "what": "row"})).unwrap();
        assert!(s.execute("table.dropCells", &json!({"frame": fid.0, "from": [from.x, from.y], "to": [to.x, to.y]})).is_err());
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn table_options_limits_header_and_footer_rows() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        // The limit `table.insert` has: the table used to grow by as many rows as were asked for.
        s.execute("table.options", &json!({"headerRows": 5000, "footerRows": 5000})).unwrap();
        let t = table(&s);
        assert_eq!((t.header_rows(), t.footer_rows(), t.nrows()), (100, 100, 202), "the two body rows stay");
    }
}
