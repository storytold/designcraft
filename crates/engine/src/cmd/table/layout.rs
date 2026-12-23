//! `table.layout`: where the composed table is drawn, read from the story's composition (the
//! same fragments the renderer paints).

use std::collections::HashMap;

use designcraft_compose::{PlacedCell, TableFrag};
use designcraft_doc::{CellStroke, Document, SpreadRef};
use designcraft_geom::{Affine, Rect, Vec2};

use super::selection::frame_on_spread;
use super::target::target;
use super::{Result, Session, Value, bad, json};

const EPS: f64 = 1e-6;

pub(super) fn layout(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.layout";
    let g = target(s, p, ID)?;
    let st = s.doc()?;
    let doc = &st.doc;
    let t = doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let (nr, nc) = (t.nrows(), t.ncols());
    let (h, f) = (t.header_rows(), t.footer_rows());
    let kind = |r: usize| match r {
        r if r < h => "header",
        r if r >= nr.saturating_sub(f) => "footer",
        _ => "body",
    };
    let cs = s.cache.get(doc, g.story, None);
    let mut placed = vec![false; nr];
    let (mut rows, mut cells) = (Vec::new(), Vec::new());
    for ft in &cs.frames {
        // A nested table's fragments sit in its container cell's text; `place` maps them into
        // the frame.
        let frags = designcraft_compose::placed_table_frags_repeat(ft, g.table);
        if frags.is_empty() {
            continue;
        }
        let on = frame_on_spread(doc, &s.cache, g.story, ft.frame).map(|(spread, xf)| OnPage { doc, spread, xf });
        for (frag, place, _, in_repeat) in frags {
            let at = |r: Rect| on.as_ref().map_or((None, Value::Null), |o| o.place(place.transform_rect_bbox(r)));
            // Story order within the fragment: from top to bottom, repeated copies included.
            let mut fr: Vec<(usize, f64, f64, bool)> =
                frag.rows.iter().map(|&(r, a, b)| (r, a, b, false)).chain(frag.repeated_rows.iter().map(|&(r, a, b)| (r, a, b, true))).collect();
            fr.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (r, top, bottom, repeated) in fr {
                let repeated = repeated || in_repeat;
                if let Some(slot) = placed.get_mut(r).filter(|_| !repeated) {
                    *slot = true;
                }
                let (page, rect) = at(Rect::new(frag.rect.x0, top, frag.rect.x1, bottom));
                rows.push(
                    json!({"row": r, "kind": kind(r), "repeated": repeated, "frame": ft.frame.0, "page": page, "column": frag.column, "rect": rect}),
                );
            }
            let strokes = StrokeIndex::new(frag);
            for c in &frag.cells {
                let (row_span, col_span) = t
                    .cell(c.row, c.col)
                    .map_or((1, 1), |x| ((x.row_span.max(1) as usize).min(nr - c.row), (x.col_span.max(1) as usize).min(nc - c.col)));
                let (page, rect) = at(c.rect);
                cells.push(json!({
                    "row": c.row, "col": c.col, "rowSpan": row_span, "colSpan": col_span, "repeated": c.repeated || in_repeat,
                    "frame": ft.frame.0, "page": page, "rect": rect, "overset": c.overset, "clipped": graphic_clipped(c),
                    "fill": c.fill.as_ref().map(|(color, tint)| json!({"color": color, "tint": tint})),
                    "edges": {
                        "top": strokes.side(c.rect.y0, (c.rect.x0, c.rect.x1), true, &at),
                        "left": strokes.side(c.rect.x0, (c.rect.y0, c.rect.y1), false, &at),
                        "bottom": strokes.side(c.rect.y1, (c.rect.x0, c.rect.x1), true, &at),
                        "right": strokes.side(c.rect.x1, (c.rect.y0, c.rect.y1), false, &at),
                    },
                }));
            }
        }
    }
    let overset: Vec<usize> = (0..nr).filter(|&r| !placed[r]).collect();
    Ok(json!({"story": g.story.0, "table": g.table, "rows": rows, "cells": cells, "overset": overset}))
}

/// A frame's inner space placed on its spread.
struct OnPage<'a> {
    doc: &'a Document,
    spread: SpreadRef,
    xf: Affine,
}

impl OnPage<'_> {
    /// The document page (0-based; none on a parent page) under the centre of `r`, and `r`'s
    /// bounding box in that page's coordinates as [x, y, w, h].
    fn place(&self, r: Rect) -> (Option<usize>, Value) {
        let b = self.xf.transform_rect_bbox(r);
        let Some(sp) = self.doc.spread(self.spread) else { return (None, Value::Null) };
        let local = sp.page_at_x(b.center().x);
        let x = local.and_then(|i| sp.pages.get(i)).map_or(0.0, |pg| pg.x);
        let page = match self.spread {
            SpreadRef::Doc(si) => local.map(|i| self.doc.first_page_of_spread(si) + i),
            SpreadRef::Parent(_) => None,
        };
        let b = b - Vec2::new(x, 0.0);
        (page, json!([b.x0, b.y0, b.width(), b.height()]))
    }
}

/// Whether a graphic cell's picture reaches past the cell's inset box, which clips it.
fn graphic_clipped(c: &PlacedCell) -> bool {
    c.graphic.as_ref().is_some_and(|g| {
        let b = g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
        b.x0 < -EPS || b.y0 < -EPS || b.x1 > c.clip.width() + EPS || b.y1 > c.clip.height() + EPS
    })
}

type Seg<'a> = (f64, f64, &'a CellStroke);

/// The segments on one grid line: its coordinate across, the segments sorted by start, and the
/// furthest end reached up to each of them. Segments can overlap where a zero-height row puts two
/// boundaries on one line, so ends alone are not sorted.
type GridLine<'a> = (f64, Vec<Seg<'a>>, Vec<f64>);

/// A fragment's stroke segments by the grid line they lie on, so each cell side looks up only its
/// own stretch. Lines
/// are bucketed by [`line_key`]; lines closer than a bucket stay apart inside it.
#[derive(Default)]
struct StrokeIndex<'a> {
    horizontal: HashMap<i64, Vec<GridLine<'a>>>,
    vertical: HashMap<i64, Vec<GridLine<'a>>>,
}

fn line_key(v: f64) -> i64 {
    (v * 1e4).round() as i64
}

/// The grid line at `at`, looked up in its bucket and the buckets on either side, which a line
/// within `EPS` of a bucket edge may have been rounded into.
fn find_line<'m, 'a>(map: &'m HashMap<i64, Vec<GridLine<'a>>>, at: f64) -> Option<&'m GridLine<'a>> {
    let k = line_key(at);
    [k, k - 1, k + 1].iter().filter_map(|k| map.get(k)).flatten().find(|(c, ..)| (c - at).abs() <= EPS)
}

impl<'a> StrokeIndex<'a> {
    fn new(frag: &'a TableFrag) -> Self {
        let mut ix = Self::default();
        for s in &frag.strokes {
            let (map, at, a, b) = if (s.a.y - s.b.y).abs() <= EPS {
                (&mut ix.horizontal, s.a.y, s.a.x, s.b.x)
            } else if (s.a.x - s.b.x).abs() <= EPS {
                (&mut ix.vertical, s.a.x, s.a.y, s.b.y)
            } else {
                continue;
            };
            let bucket = map.entry(line_key(at)).or_default();
            let seg = (a.min(b), a.max(b), &s.stroke);
            match bucket.iter_mut().find(|(c, ..)| (c - at).abs() <= EPS) {
                Some((_, line, _)) => line.push(seg),
                None => bucket.push((at, vec![seg], Vec::new())),
            }
        }
        for (_, line, reach) in ix.horizontal.values_mut().chain(ix.vertical.values_mut()).flatten() {
            line.sort_by(|a, b| a.0.total_cmp(&b.0));
            *reach = line
                .iter()
                .scan(f64::NEG_INFINITY, |m, s| {
                    *m = m.max(s.1);
                    Some(*m)
                })
                .collect();
        }
        ix
    }

    /// The strokes drawn along one cell side: the side lies on `at` (y for a horizontal side, x
    /// for a vertical one) and spans `span`. Null when none is drawn; one stroke when a single
    /// stroke covers the whole side; else each drawn stretch with its stroke, and its `page` and
    /// `rect` (placed by `place`).
    fn side(&self, at: f64, span: (f64, f64), horizontal: bool, place: &dyn Fn(Rect) -> (Option<usize>, Value)) -> Value {
        let map = if horizontal { &self.horizontal } else { &self.vertical };
        let Some((_, line, reach)) = find_line(map, at) else { return Value::Null };
        // Segments before `start` all end before the span; from there on they are sorted by start.
        let start = reach.partition_point(|&m| m <= span.0 + EPS);
        let hits: Vec<Seg> = line[start..]
            .iter()
            .take_while(|s| s.0 < span.1 - EPS)
            .map(|&(a, b, st)| (a.max(span.0), b.min(span.1), st))
            .filter(|(a, b, _)| b - a > EPS)
            .collect();
        let mut reached = span.0;
        let mut gap = false;
        for h in &hits {
            gap |= h.0 > reached + EPS;
            reached = reached.max(h.1);
        }
        let covers = !hits.is_empty() && !gap && reached >= span.1 - EPS;
        match hits.as_slice() {
            [] => Value::Null,
            [(.., first), rest @ ..] if covers && rest.iter().all(|(.., s)| s == first) => stroke_json(first),
            _ => hits
                .iter()
                .map(|&(from, to, s)| {
                    let mut v = stroke_json(s);
                    let line = if horizontal { Rect::new(from, at, to, at) } else { Rect::new(at, from, at, to) };
                    let (page, rect) = place(line);
                    v["page"] = json!(page);
                    v["rect"] = rect;
                    v
                })
                .collect(),
        }
    }
}

/// A stroke with the keys `table.getCellStroke` reports.
fn stroke_json(e: &CellStroke) -> Value {
    json!({"weight": e.weight, "color": e.color, "tint": e.tint, "type": e.kind, "gapColor": e.gap_color, "gapTint": e.gap_tint})
}
