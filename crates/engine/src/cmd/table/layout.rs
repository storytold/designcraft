//! `table.layout`: where the composed table is drawn, read from the story's composition (the
//! same fragments the renderer paints).

use designcraft_compose::{PlacedCell, StrokeSeg, TableFrag};
use designcraft_doc::{CellStroke, Document, SpreadRef};
use designcraft_geom::{Affine, Point, Rect, Vec2};

use super::selection::frame_on_spread;
use super::target::target;
use super::{Result, Session, Value, bad, json};

const EPS: f64 = 1e-6;

pub(super) fn layout(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.layout";
    let g = target(s, p, ID)?;
    let st = s.doc()?;
    let doc = &st.doc;
    let t = doc.story(g.story).and_then(|x| x.tables.get(&g.table)).ok_or_else(|| bad(ID, "no table"))?;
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
        let frags: Vec<&TableFrag> = ft.tables.iter().filter(|x| x.table == g.table).collect();
        if frags.is_empty() {
            continue;
        }
        let on = frame_on_spread(doc, &s.cache, g.story, ft.frame).map(|(spread, xf)| OnPage { doc, spread, xf });
        let at = |r: Rect| on.as_ref().map_or((None, Value::Null), |o| o.place(r));
        for frag in frags {
            // Story order within the fragment: from top to bottom, repeated copies included.
            let mut fr: Vec<(usize, f64, f64, bool)> =
                frag.rows.iter().map(|&(r, a, b)| (r, a, b, false)).chain(frag.repeated_rows.iter().map(|&(r, a, b)| (r, a, b, true))).collect();
            fr.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (r, top, bottom, repeated) in fr {
                if let Some(slot) = placed.get_mut(r).filter(|_| !repeated) {
                    *slot = true;
                }
                let (page, rect) = at(Rect::new(frag.rect.x0, top, frag.rect.x1, bottom));
                rows.push(
                    json!({"row": r, "kind": kind(r), "repeated": repeated, "frame": ft.frame.0, "page": page, "column": frag.column, "rect": rect}),
                );
            }
            for c in &frag.cells {
                let (row_span, col_span) = t
                    .cell(c.row, c.col)
                    .map_or((1, 1), |x| ((x.row_span.max(1) as usize).min(nr - c.row), (x.col_span.max(1) as usize).min(nc - c.col)));
                let (page, rect) = at(c.rect);
                cells.push(json!({
                    "row": c.row, "col": c.col, "rowSpan": row_span, "colSpan": col_span, "repeated": c.repeated,
                    "frame": ft.frame.0, "page": page, "rect": rect, "overset": c.overset, "clipped": graphic_clipped(c),
                    "fill": c.fill.as_ref().map(|(color, tint)| json!({"color": color, "tint": tint})),
                    "edges": {
                        "top": side(frag, c.rect.y0, (c.rect.x0, c.rect.x1), true, &at),
                        "left": side(frag, c.rect.x0, (c.rect.y0, c.rect.y1), false, &at),
                        "bottom": side(frag, c.rect.y1, (c.rect.x0, c.rect.x1), true, &at),
                        "right": side(frag, c.rect.x1, (c.rect.y0, c.rect.y1), false, &at),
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

/// The strokes the fragment draws along one cell side: the side lies on `at` (y for a horizontal
/// side, x for a vertical one) and spans `span`. Null when none is drawn; one stroke when a single
/// stroke covers what is drawn there; else each stroke with the stretch it covers on the page
/// (`rect`, placed by `place`).
fn side(frag: &TableFrag, at: f64, span: (f64, f64), horizontal: bool, place: &dyn Fn(Rect) -> (Option<usize>, Value)) -> Value {
    let along = |p: Point| if horizontal { (p.y, p.x) } else { (p.x, p.y) };
    let mut hits: Vec<(f64, f64, &CellStroke)> = frag
        .strokes
        .iter()
        .filter_map(|s: &StrokeSeg| {
            let ((a_at, a), (b_at, b)) = (along(s.a), along(s.b));
            if (a_at - at).abs() > EPS || (b_at - at).abs() > EPS {
                return None;
            }
            let (from, to) = (a.min(b).max(span.0), a.max(b).min(span.1));
            (to - from > EPS).then_some((from, to, &s.stroke))
        })
        .collect();
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    match hits.as_slice() {
        [] => Value::Null,
        [(.., first), rest @ ..] if rest.iter().all(|(.., s)| s == first) => stroke_json(first),
        _ => hits
            .iter()
            .map(|(from, to, s)| {
                let mut v = stroke_json(s);
                let line = if horizontal { Rect::new(*from, at, *to, at) } else { Rect::new(at, *from, at, *to) };
                v["rect"] = place(line).1;
                v
            })
            .collect(),
    }
}

/// A stroke with the keys `table.getCellStroke` reports.
fn stroke_json(e: &CellStroke) -> Value {
    json!({"weight": e.weight, "color": e.color, "tint": e.tint, "type": e.kind, "gapColor": e.gap_color, "gapTint": e.gap_tint})
}
