//! Path operations from the Object and Type menus: Make / Release Compound Path, Create Outlines,
//! and the Scissors tool's split.

use std::sync::Arc;

use designcraft_doc::{Content, Document, Fill, Item, ItemId, Selection, Shape, SpreadRef, Stroke};
use designcraft_geom::{Affine, BezPath, PathData, Shape as _, SubPath};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_selection, point_param, targets};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "object.makeCompoundPath",
            "Make Compound Path",
            ["Object", "Paths"],
            Some("Cmd+8"),
            "{ids?} — one path from the selected paths (the backmost object's look); paths inside others become holes → {id}",
            has_selection,
            make_compound
        ),
        cmd!(
            "object.releaseCompoundPath",
            "Release Compound Path",
            ["Object", "Paths"],
            Some("Cmd+Alt+Shift+8"),
            "{ids?} — each subpath becomes its own object → {ids}",
            has_selection,
            release_compound
        ),
        cmd!(
            "type.createOutlines",
            "Create Outlines",
            ["Type"],
            Some("Cmd+Shift+O"),
            "{ids?} — text frames become compound paths of their glyphs (one per line and text colour, grouped when several, so Ungroup separates the lines) → {ids}",
            has_selection,
            create_outlines
        ),
        cmd!(
            "object.pathfinder",
            "Pathfinder",
            ["Object", "Pathfinder"],
            None,
            "{op: add|subtract|intersect|exclude|minusBack, ids?} — combine the selected shapes into one, which keeps the frontmost object's look and content (a placed graphic stays in it); Subtract keeps the backmost → {id}",
            has_selection,
            pathfinder
        ),
        cmd!(
            "object.gradientFeather",
            "Gradient Feather",
            ["Object", "Effects"],
            None,
            "{on?: true, radial?, angle?, start?: opacity 0–100 (100), end?: (0), from?: [x,y], to?: [x,y] (spread coords: the Gradient Feather tool's drag), ids?}",
            has_selection,
            gradient_feather
        ),
        cmd!(
            "path.split",
            "Split Path",
            [],
            None,
            "{id, at: [x,y] (spread coords; the nearest point on the path)} — Scissors: an open path becomes two, a closed one opens there → {ids}",
            has_selection,
            split_path
        ),
    ]
}

/// Item → spread transform.
fn spread_xf(d: &Document, id: ItemId) -> Option<(SpreadRef, Affine)> {
    let loc = d.find(id)?;
    Some((loc.spread, d.parent_xf(&loc) * d.item_at(&loc)?.xf))
}

/// Containment tests `orient_holes` makes at most (after the bounding-box filter). A compound path
/// of thousands of nested contours would otherwise take quadratic time; past this the command is
/// refused rather than leave later subpaths with the wrong direction.
const MAX_HOLE_TESTS: usize = 4_000_000;

/// Orient subpaths so those nested an odd number of times run against the others: with the
/// non-zero rule they become holes.
fn orient_holes(path: &mut PathData, command: &str) -> Result<()> {
    orient_holes_within(path, command, MAX_HOLE_TESTS)
}

fn orient_holes_within(path: &mut PathData, command: &str, max_tests: usize) -> Result<()> {
    let beziers: Vec<BezPath> = path.subpaths.iter().map(|s| PathData::single(s.clone()).to_bezpath()).collect();
    // A point outside a contour's box is outside the contour: most pairs are skipped without a winding count.
    let boxes: Vec<_> = beziers.iter().map(BezPath::bounding_box).collect();
    let n = path.subpaths.len();
    let mut tests = 0usize;
    for (i, sp) in path.subpaths.iter_mut().enumerate() {
        let Some(p) = sp.anchors.first().map(|a| a.p) else { continue };
        let mut depth = 0;
        for j in (0..n).filter(|&j| j != i && boxes[j].inflate(1e-6, 1e-6).contains(p)) {
            tests += 1;
            if tests > max_tests {
                return Err(bad(command, "too many nested contours to tell holes from fills"));
            }
            depth += usize::from(designcraft_geom::hit::fill_contains(&beziers[j], designcraft_geom::FillRule::NonZero, p));
        }
        let cw = sp.area() > 0.0;
        if cw == (depth % 2 == 1) {
            sp.reverse();
        }
    }
    Ok(())
}

fn make_compound(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    if ids.len() < 2 {
        return Err(bad("object.makeCompoundPath", "select two or more paths"));
    }
    s.edit(|d, sel| {
        // Back to front within the spread.
        let (sr, _) = spread_xf(d, ids[0]).ok_or(designcraft_doc::DocError::NoItem(ids[0]))?;
        let order: Vec<ItemId> = d.spread(sr).map(|sp| sp.items.iter().map(|i| i.id).filter(|i| ids.contains(i)).collect()).unwrap_or_default();
        let base_id = *order.first().ok_or_else(|| bad("object.makeCompoundPath", "the paths must be on one spread"))?;
        let (_, base_xf) = spread_xf(d, base_id).ok_or(designcraft_doc::DocError::NoItem(base_id))?;
        let to_base = base_xf.inverse();
        let mut subpaths: Vec<SubPath> = d.item(base_id).map(|i| i.path.subpaths.clone()).unwrap_or_default();
        for id in order.iter().skip(1) {
            let Some((_, xf)) = spread_xf(d, *id) else { continue };
            let Some(it) = d.item(*id) else { continue };
            if matches!(it.content, Content::Group { .. }) {
                continue;
            }
            subpaths.extend(it.path.transformed(to_base * xf).subpaths);
            d.remove_item(*id)?;
        }
        let it = d.item_mut(base_id).ok_or(designcraft_doc::DocError::NoItem(base_id))?;
        it.path = PathData::new(subpaths);
        orient_holes(&mut it.path, "object.makeCompoundPath")?;
        it.shape = Shape::Path;
        *sel = Selection::items(vec![base_id]);
        Ok(json!({"id": base_id.0}))
    })
}

fn pathfinder(s: &mut Session, p: &Value) -> Result<Value> {
    use designcraft_geom::pathfinder::{Op, combine};
    let op_s = super::str_param(p, "op").unwrap_or("add");
    let op = Op::parse(op_s).ok_or_else(|| bad("object.pathfinder", format!("unknown op `{op_s}`")))?;
    let ids = targets(s, p)?;
    if ids.len() < 2 {
        return Err(bad("object.pathfinder", "select two or more shapes"));
    }
    s.edit(|d, sel| {
        let (sr, _) = spread_xf(d, ids[0]).ok_or(designcraft_doc::DocError::NoItem(ids[0]))?;
        let order: Vec<ItemId> = d
            .spread(sr)
            .map(|sp| {
                sp.items
                    .iter()
                    .filter(|i| ids.contains(&i.id) && !matches!(i.content, Content::Group { .. } | Content::Text(_)))
                    .map(|i| i.id)
                    .collect()
            })
            .unwrap_or_default();
        if order.len() < 2 {
            return Err(bad("object.pathfinder", "select two or more shapes on one spread (not text frames or groups)"));
        }
        // InDesign: the result takes the frontmost object's look and content (a photo placed over
        // shapes shows through their intersection); Subtract keeps the backmost, the front cuts it.
        let keep = if op == Op::Subtract { order[0] } else { order[order.len() - 1] };
        let shapes: Vec<PathData> =
            order.iter().filter_map(|id| spread_xf(d, *id).and_then(|(_, xf)| Some(d.item(*id)?.path.transformed(xf)))).collect();
        let result = combine(op, &shapes).map_err(|e| bad("object.pathfinder", e.to_string()))?;
        let (_, kxf) = spread_xf(d, keep).ok_or(designcraft_doc::DocError::NoItem(keep))?;
        for id in &order {
            if *id != keep {
                d.remove_item(*id)?;
            }
        }
        let it = d.item_mut(keep).ok_or(designcraft_doc::DocError::NoItem(keep))?;
        it.path = result.transformed(kxf.inverse());
        orient_holes(&mut it.path, "object.pathfinder")?;
        it.shape = Shape::Path;
        it.corners = Default::default();
        *sel = Selection::items(vec![keep]);
        Ok(json!({"id": keep.0}))
    })
}

fn gradient_feather(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let p = p.clone();
    s.edit(|d, _| {
        for id in &ids {
            let Some((_, xf)) = spread_xf(d, *id) else { continue };
            let Some(it) = d.item_mut(*id) else { continue };
            let gf = &mut it.effects.gradient_feather;
            gf.on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
            if let Some(v) = p.get("radial").and_then(Value::as_bool) {
                gf.radial = v;
            }
            if let Some(v) = p.get("angle").and_then(Value::as_f64) {
                gf.angle = v;
                gf.vector = None;
            }
            if let Some(v) = p.get("start").and_then(Value::as_f64) {
                gf.start = (v / 100.0).clamp(0.0, 1.0) as f32;
            }
            if let Some(v) = p.get("end").and_then(Value::as_f64) {
                gf.end = (v / 100.0).clamp(0.0, 1.0) as f32;
            }
            if let (Some(a), Some(b)) = (point_param(&p, "from"), point_param(&p, "to")) {
                let inv = xf.inverse();
                let (a, b) = (inv * a, inv * b);
                if (b - a).hypot() > 1e-6 {
                    gf.vector = Some([a.x, a.y, b.x, b.y]);
                }
            }
            it.effects = it.effects.clone().sanitized().map_err(|m| bad("object.gradientFeather", m))?;
        }
        Ok(json!({"changed": ids.len()}))
    })
}

fn release_compound(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    s.edit(|d, sel| {
        let mut out = Vec::new();
        for id in &ids {
            let Some(it) = d.item(*id).cloned() else { continue };
            if it.path.subpaths.len() < 2 || matches!(it.content, Content::Group { .. }) {
                out.push(*id);
                continue;
            }
            let (sr, _) = spread_xf(d, *id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            let at = d.spread(sr).and_then(|sp| sp.items.iter().position(|i| i.id == *id));
            for (k, sp) in it.path.subpaths.iter().enumerate() {
                let mut part = it.clone();
                part.path = PathData::single(sp.clone());
                if k == 0 {
                    if let Some(x) = d.item_mut(*id) {
                        x.path = part.path;
                    }
                    out.push(*id);
                    continue;
                }
                part.id = ItemId(d.alloc());
                part.content = Content::Unassigned;
                out.push(part.id);
                d.insert_item(sr, part, at.map(|a| a + k))?;
            }
        }
        *sel = Selection::items(out.clone());
        Ok(json!({"ids": out.iter().map(|i| i.0).collect::<Vec<_>>()}))
    })
}

fn create_outlines(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    s.edit(|d, sel| {
        let mut out = Vec::new();
        for id in &ids {
            let Some(it) = d.item(*id).cloned() else { continue };
            let Content::Text(tf) = &it.content else {
                out.push(*id);
                continue;
            };
            let cs = designcraft_compose::compose_story(d, tf.story, &Default::default());
            let runs = frame_outlines(&cs, &it);
            if runs.is_empty() {
                continue;
            }
            let (sr, _) = spread_xf(d, *id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            let at = d.spread(sr).and_then(|sp| sp.items.iter().position(|i| i.id == *id));
            let text_xf = d.text_xf(&it);
            // Text space → the item's inner space: a vertical frame's quarter turn (#2895).
            let text_local = d.text_local(&it);
            let make = |d: &mut Document, (look, bp): (OutlineLook, BezPath)| {
                let mut o = Item::new(ItemId(d.alloc()), it.layer, Shape::Path, PathData::from_bezpath(&bp));
                o.xf = text_xf;
                o.fill = Fill { swatch: look.fill, tint: look.fill_tint, ..Fill::none() };
                o.stroke = if look.stroke == designcraft_color::swatch::NONE {
                    Stroke::none()
                } else {
                    // A stroke behind the fill lies wholly outside the letters, as an outside-aligned stroke.
                    let align = if look.behind { designcraft_doc::StrokeAlign::Outside } else { designcraft_doc::StrokeAlign::Center };
                    Stroke { swatch: look.stroke, tint: look.stroke_tint, weight: look.stroke_weight, align, ..Stroke::default() }
                };
                o
            };
            let mut parts: Vec<Item> = runs.into_iter().map(|r| make(d, r)).collect();
            d.remove_item(*id)?;
            let new = if parts.len() == 1
                && let Some(one) = parts.pop()
            {
                one
            } else {
                let mut g = Item::new(ItemId(d.alloc()), it.layer, Shape::Group, PathData::default());
                // Each line is in text space: in the group (which has the frame's transform) it
                // takes the frame's text turn, so the columns of vertical text stay columns.
                for p in &mut parts {
                    p.xf = text_local;
                }
                g.xf = it.xf;
                g.content = Content::Group { items: parts.into_iter().map(Arc::new).collect() };
                g
            };
            out.push(new.id);
            d.insert_item(sr, new, at)?;
        }
        *sel = Selection::items(out.clone());
        Ok(json!({"ids": out.iter().map(|i| i.0).collect::<Vec<_>>()}))
    })
}

/// What one compound path of a text frame's outlines is drawn with: its line and text colours.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OutlineLook {
    pub line: usize,
    pub fill: String,
    pub fill_tint: f32,
    pub stroke: String,
    pub stroke_tint: f32,
    pub stroke_weight: f64,
    pub behind: bool,
}

/// The glyph outlines of text frame `it` as `cs` composes it, in the frame's text space
/// ([`Document::text_local`] maps it into the frame's inner space): one compound path per line and
/// text look, as Create Outlines makes them. Type on a path has its glyphs placed along the path.
pub(crate) fn frame_outlines(cs: &designcraft_compose::ComposedStory, it: &Item) -> Vec<(OutlineLook, BezPath)> {
    let Some(ft) = cs.frame(it.id) else { return Vec::new() };
    let Some(pt) = it.text_frame().and_then(|t| t.options.path.as_ref()) else { return line_outlines(cs, ft) };
    let mut runs: Vec<(OutlineLook, BezPath)> = Vec::new();
    for (style, bp) in designcraft_compose::path_glyphs(cs, ft, &it.path.to_bezpath(), pt) {
        add_outline(&mut runs, outline_look(cs, 0, style), &bp);
    }
    runs
}

/// The glyph outlines of the lines of `ft`, a frame of `cs`, in its text space: one compound path
/// per line and text look. A table cell's text is a frame of the cell's own composed story.
pub(crate) fn line_outlines(cs: &designcraft_compose::ComposedStory, ft: &designcraft_compose::FrameText) -> Vec<(OutlineLook, BezPath)> {
    let db = designcraft_fonts::FontDb::global();
    let mut runs: Vec<(OutlineLook, BezPath)> = Vec::new();
    for (li, l) in ft.lines.iter().enumerate() {
        for g in l.glyphs.iter().filter(|g| g.visible) {
            let st = &cs.styles[g.style as usize];
            let outline = db.outline(&g.face, g.gid);
            if outline.elements().is_empty() {
                continue;
            }
            let skew = if st.skew != 0.0 { Affine::new([1.0, 0.0, -st.skew.to_radians().tan(), 1.0, 0.0, 0.0]) } else { Affine::IDENTITY };
            let shatai = st.shatai_xf(g, l.baseline).unwrap_or(Affine::IDENTITY);
            let mut a = shatai * Affine::translate((g.x, l.baseline + g.y)) * skew * Affine::scale_non_uniform(g.sx, g.sy);
            // Upright in vertical text, as the canvas and the PDF export draw it (#2895):
            // without the turn, CJK glyphs lay on their sides along the column.
            if ft.vertical
                && let Some(turn) = g.vertical_xf(l.baseline)
            {
                a = turn * a;
            }
            add_outline(&mut runs, outline_look(cs, li, g.style), &(a * outline.as_ref().clone()));
        }
    }
    runs
}

fn outline_look(cs: &designcraft_compose::ComposedStory, line: usize, style: u32) -> OutlineLook {
    let st = &cs.styles[style as usize];
    OutlineLook {
        line,
        fill: st.fill.clone(),
        fill_tint: st.fill_tint,
        stroke: st.stroke.clone(),
        stroke_tint: st.stroke_tint,
        stroke_weight: st.stroke_weight,
        behind: st.stroke_behind_fill,
    }
}

/// `bp` added to the compound path of `key`, or as a new one.
fn add_outline(runs: &mut Vec<(OutlineLook, BezPath)>, key: OutlineLook, bp: &BezPath) {
    match runs.iter_mut().find(|r| r.0 == key) {
        Some(r) => r.1.extend(bp.elements().iter().copied()),
        None => runs.push((key, bp.clone())),
    }
}

fn split_path(s: &mut Session, p: &Value) -> Result<Value> {
    let id = super::id_param(p, "id").ok_or_else(|| bad("path.split", "missing id"))?;
    let at = point_param(p, "at").ok_or_else(|| bad("path.split", "missing at"))?;
    s.edit(|d, sel| {
        super::object::path_editable(d, id, "path.split")?;
        let (sr, xf) = spread_xf(d, id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let it = d.item(id).cloned().ok_or(designcraft_doc::DocError::NoItem(id))?;
        if !matches!(it.content, Content::Unassigned) {
            return Err(bad("path.split", "only empty paths and frames can be cut"));
        }
        let (si, seg, t, _, _) = it.path.nearest(xf.inverse() * at).ok_or_else(|| bad("path.split", "the object has no path"))?;
        let mut sp = it.path.subpaths[si].clone();
        // Insert an anchor at the cut unless it's (nearly) on one.
        let ai = if t < 1e-3 {
            seg
        } else if t > 1.0 - 1e-3 {
            (seg + 1) % sp.anchors.len()
        } else {
            sp.insert_anchor(seg, t)
        };
        let n = sp.anchors.len();
        let mut pieces: Vec<SubPath> = Vec::new();
        if sp.closed {
            // Open at the cut: it becomes both ends.
            let mut a: Vec<_> = sp.anchors[ai..].iter().chain(sp.anchors[..ai].iter()).copied().collect();
            a.push(sp.anchors[ai]);
            if let Some(f) = a.first_mut() {
                f.h_in = f.p;
            }
            if let Some(l) = a.last_mut() {
                l.h_out = l.p;
            }
            pieces.push(SubPath::new(a, false));
        } else {
            if ai == 0 || ai >= n - 1 {
                return Err(bad("path.split", "that's an end point"));
            }
            let (mut a, mut b) = (sp.anchors[..=ai].to_vec(), sp.anchors[ai..].to_vec());
            if let Some(l) = a.last_mut() {
                l.h_out = l.p;
            }
            if let Some(f) = b.first_mut() {
                f.h_in = f.p;
            }
            pieces.push(SubPath::new(a, false));
            pieces.push(SubPath::new(b, false));
        }
        sp.anchors.clear();
        let mut ids = vec![id];
        let first = pieces.remove(0);
        let it_m = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        it_m.path.subpaths[si] = first;
        it_m.shape = if it_m.shape == Shape::GraphicLine { Shape::GraphicLine } else { Shape::Path };
        for piece in pieces {
            let mut other = it.clone();
            other.id = ItemId(d.alloc());
            other.path = PathData::single(piece);
            other.shape = Shape::Path;
            ids.push(other.id);
            d.insert_item(sr, other, None)?;
        }
        *sel = Selection::items(ids.clone());
        Ok(json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compound_paths_make_holes_and_release() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [150, 150, 250, 250]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [a], "swatch": "[Black]"})).unwrap();
        let r = s.execute("object.makeCompoundPath", &json!({"ids": [a, b]})).unwrap();
        assert_eq!(r["id"], a);
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(b)).is_none());
        let it = d.item(ItemId(a)).unwrap();
        assert_eq!(it.path.subpaths.len(), 2);
        // The inner square is a hole: the centre stays white, the ring is black.
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        assert!(img.pixel(200, 200)[0] > 200, "hole: {:?}", img.pixel(200, 200));
        assert!(img.pixel(120, 200)[0] < 60, "ring: {:?}", img.pixel(120, 200));
        let r = s.execute("object.releaseCompoundPath", &json!({})).unwrap();
        assert_eq!(r["ids"].as_array().unwrap().len(), 2);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn orient_holes_alternates_nested_contours_and_skips_distant_ones() {
        use designcraft_geom::{Rect, shapes::rectangle};
        let mut subs: Vec<SubPath> = Vec::new();
        for k in 0..3 {
            let o = 10.0 * f64::from(k);
            subs.extend(rectangle(Rect::new(o, o, 100.0 - o, 100.0 - o)).subpaths);
        }
        // Thousands of separate contours cost no winding counts (their boxes miss each other).
        for k in 0..3000 {
            let x = 200.0 + 20.0 * f64::from(k);
            subs.extend(rectangle(Rect::new(x, 0.0, x + 10.0, 10.0)).subpaths);
        }
        let mut path = PathData::new(subs);
        orient_holes(&mut path, "test").unwrap();
        let cw: Vec<bool> = path.subpaths.iter().map(|s| s.area() > 0.0).collect();
        assert_eq!(cw[..3], [true, false, true]);
        assert!(cw[3..].iter().all(|c| *c));
    }

    #[test]
    fn orient_holes_refuses_past_its_budget_instead_of_half_orienting() {
        use designcraft_geom::{Rect, shapes::rectangle};
        let mut subs: Vec<SubPath> = Vec::new();
        for k in 0..4 {
            let o = 10.0 * f64::from(k);
            subs.extend(rectangle(Rect::new(o, o, 100.0 - o, 100.0 - o)).subpaths);
        }
        assert!(orient_holes_within(&mut PathData::new(subs.clone()), "test", 3).is_err());
        assert!(orient_holes_within(&mut PathData::new(subs), "test", 100).is_ok());
    }

    #[test]
    fn pathfinder_subtracts_front_from_back() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [200, 100, 400, 300], "shape": "ellipse"})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
        let r = s.execute("object.pathfinder", &json!({"op": "subtract"})).unwrap();
        assert_eq!(r["id"], a);
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(b)).is_none());
        let bb = d.item(ItemId(a)).unwrap().bounds();
        assert!((bb.x1 - 300.0).abs() < 0.5 && (bb.x0 - 100.0).abs() < 0.5, "{bb:?}");
        assert!(s.execute("object.pathfinder", &json!({"op": "nope"})).is_err());
    }

    /// Shapes that cross too often are refused with the reason, not combined until flo_curves
    /// panics (#4565), and the document, its selection and Undo stay as they were.
    #[test]
    fn pathfinder_refuses_shapes_that_cross_too_often_and_changes_nothing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // Two stars of 101 points, almost one over the other; each outline runs from a point to the
        // one opposite.
        let star = |cx: f64, radius: f64| -> Vec<Value> {
            let angle = |k: u32| std::f64::consts::TAU * f64::from(k * 50 % 101) / 101.0;
            (0..101).map(|k| json!({"p": [cx + radius * angle(k).sin(), 200.0 + radius * angle(k).cos()]})).collect()
        };
        let ids = [(200.0, 50.0), (200.7, 55.0)]
            .map(|(cx, radius)| s.execute("path.create", &json!({"anchors": star(cx, radius), "closed": true})).unwrap()["id"].as_u64().unwrap());
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        let state = |s: &Session| {
            let st = s.doc().unwrap();
            (st.doc.clone(), st.selection.items.clone(), st.history.undo.len())
        };
        let (doc, selected, undo) = state(&s);
        for op in ["add", "subtract", "intersect", "exclude", "minusBack"] {
            let refused = s.execute("object.pathfinder", &json!({"op": op})).unwrap_err();
            assert!(matches!(&refused, crate::EngineError::BadParams { msg, .. } if msg.contains("too dense to combine")), "{op}: {refused}");
            let (after, still_selected, steps) = state(&s);
            assert!(Arc::ptr_eq(&after, &doc), "{op}: the document changed");
            assert_eq!((still_selected, steps), (selected.clone(), undo), "{op}");
        }
    }

    /// The result keeps the frontmost object's look (Subtract: the backmost's), as InDesign's.
    #[test]
    fn pathfinder_keeps_the_frontmost_object() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Red", "color": [255, 0, 0]})).unwrap();
        for op in ["add", "intersect", "exclude", "minusBack"] {
            let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
            let b = s.execute("frame.create", &json!({"rect": [200, 100, 400, 300]})).unwrap()["id"].as_u64().unwrap();
            s.execute("object.fill", &json!({"ids": [a], "swatch": "[Black]"})).unwrap();
            s.execute("object.fill", &json!({"ids": [b], "swatch": "Red"})).unwrap();
            let r = s.execute("object.pathfinder", &json!({"op": op, "ids": [a, b]})).unwrap();
            assert_eq!(r["id"], b, "{op}: the front object stays");
            let d = s.doc().unwrap().doc.clone();
            assert!(d.item(ItemId(a)).is_none(), "{op}");
            assert_eq!(d.item(ItemId(b)).unwrap().fill.swatch, "Red", "{op}");
            s.execute("edit.clear", &json!({"ids": [b]})).unwrap();
        }
    }

    /// A photo placed over strips and intersected with them shows through the strips (it was
    /// dropped: the black strips were kept).
    #[test]
    fn pathfinder_intersect_keeps_a_placed_photo_in_front() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 140]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [100, 160, 300, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [a, b], "swatch": "[Black]"})).unwrap();
        let strips = s.execute("object.pathfinder", &json!({"op": "add", "ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        let png = designcraft_render::Rendered { width: 20, height: 20, pixels: [255u8, 255, 255, 255].repeat(400) }.to_png();
        let photo = s.execute("frame.create", &json!({"rect": [80, 80, 320, 220], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": super::super::base64_encode(&png), "name": "white.png", "frame": photo})).unwrap();
        s.execute("object.fit", &json!({"mode": "fillProportionally", "ids": [photo]})).unwrap();
        let r = s.execute("object.pathfinder", &json!({"op": "intersect", "ids": [strips, photo]})).unwrap();
        assert_eq!(r["id"], photo);
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(strips)).is_none());
        let it = d.item(ItemId(photo)).unwrap();
        assert!(matches!(it.content, Content::Graphic(_)), "the photo stays in the result");
        assert_eq!(it.path.subpaths.len(), 2, "cut to the two strips");
        let b = it.bounds();
        assert!((b.x0 - 100.0).abs() < 0.5 && (b.y0 - 100.0).abs() < 0.5 && (b.x1 - 300.0).abs() < 0.5 && (b.y1 - 200.0).abs() < 0.5, "{b:?}");
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        assert!(img.pixel(200, 120)[0] > 230, "the photo (white) shows in a strip: {:?}", img.pixel(200, 120));
    }

    #[test]
    fn gradient_feather_fades_on_screen_and_in_pdf() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        s.execute("object.gradientFeather", &json!({"ids": [id], "from": [100, 150], "to": [300, 150]})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        let (l, m, r) = (img.pixel(105, 150)[0], img.pixel(200, 150)[0], img.pixel(295, 150)[0]);
        assert!(l < 60 && m > l + 40 && r > 220, "fades left to right: {l} {m} {r}");
        let pdf = designcraft_pdf::export_pdf(&d, &s.cache, &Default::default()).unwrap();
        let t = String::from_utf8_lossy(&pdf);
        assert!(t.contains("/SMask") || t.contains("/Luminosity"), "a soft mask");
    }

    #[test]
    fn a_groups_gradient_feather_fades_it_on_screen_and_in_pdf() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 300})).unwrap();
        let mut ids = vec![];
        for rect in [[100, 100, 200, 200], [200, 100, 300, 200]] {
            let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].as_u64().unwrap();
            s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
            ids.push(id);
        }
        let g = s.execute("object.group", &json!({"ids": ids})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.move", &json!({"ids": [g], "dx": 20, "dy": 30})).unwrap();
        // The Gradient Feather tool's drag, then by angle (a group has no path of its own: the
        // gradient spans its objects). The gradient still follows the translated group even
        // though the mask geometry covers the whole output.
        for p in [json!({"ids": [g], "from": [120, 180], "to": [320, 180]}), json!({"ids": [g], "angle": 0})] {
            s.execute("object.gradientFeather", &p).unwrap();
            let d = s.doc().unwrap().doc.clone();
            let mut rr = designcraft_render::Renderer::new();
            rr.threads = 0;
            let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
            let (l, m, r) = (img.pixel(125, 180)[0], img.pixel(220, 180)[0], img.pixel(315, 180)[0]);
            assert!(l < 60 && m > l + 40 && r > 220, "{p}: fades left to right on screen: {l} {m} {r}");
            let pdf = designcraft_pdf::export_pdf(&d, &s.cache, &Default::default()).unwrap();
            let pm = designcraft_render::render_pdf_page(&pdf, 0, 400).unwrap();
            // Over white paper.
            let at = |x: usize, y: usize| {
                let c = pm.data()[y * pm.width() as usize + x];
                c.r as u32 + 255 - c.a as u32
            };
            let (l, m, r) = (at(125, 180), at(220, 180), at(315, 180));
            assert!(l < 60 && m > l + 40 && r > 220, "{p}: fades left to right in PDF: {l} {m} {r}");
        }
    }

    #[test]
    fn group_gradient_feather_keeps_distant_shadows_and_thick_strokes() {
        for shadow in [false, true] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width": 400, "height": 400})).unwrap();
            let mut ids = vec![];
            for rect in [[120, 120, 170, 170], [175, 120, 225, 170]] {
                let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].as_u64().unwrap();
                s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
                if shadow {
                    s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": 180, "angle": 90, "size": 0, "opacity": 1})).unwrap();
                } else {
                    s.execute("object.stroke", &json!({"ids": [id], "swatch": "[Black]", "weight": 180})).unwrap();
                }
                ids.push(id);
            }
            let g = s.execute("object.group", &json!({"ids": ids})).unwrap()["id"].as_u64().unwrap();
            // Translate the group so mask geometry and gradient paint exercise distinct spaces.
            s.execute("transform.move", &json!({"ids": [g], "dx": 30, "dy": 20})).unwrap();
            let point = if shadow { (175, 345) } else { (175, 60) };
            let sample = |s: &Session| {
                let d = &s.doc().unwrap().doc;
                let mut rr = designcraft_render::Renderer::new();
                rr.threads = 0;
                // Zoomed viewport: the mask must extend over every device pixel.
                let img = rr.render_page(d, &s.cache, 0, 2.0, false, &Default::default()).unwrap();
                let screen = img.pixel(point.0 * 2, point.1 * 2)[0];
                let pdf = designcraft_pdf::export_pdf(d, &s.cache, &Default::default()).unwrap();
                let pm = designcraft_render::render_pdf_page(&pdf, 0, 400).unwrap();
                let c = pm.data()[point.1 as usize * pm.width() as usize + point.0 as usize];
                [f32::from(screen), c.r as f32 + 255.0 - c.a as f32]
            };
            let before = sample(&s);
            // The sample lies past either end of the gradient, and outside the old fixed padding.
            s.execute("object.gradientFeather", &json!({"ids": [g], "from": [130, 120], "to": [130, 220], "start": 40, "end": 80})).unwrap();
            let after = sample(&s);
            let opacity = if shadow { 0.8 } else { 0.4 };
            for (kind, (before, after)) in ["screen", "PDF"].into_iter().zip(before.into_iter().zip(after)) {
                assert!(before < 120.0, "{kind}, shadow={shadow}: sample contains the effect before feathering: {before}");
                let expected = 255.0 - (255.0 - before) * opacity;
                assert!(
                    (after - expected).abs() < 16.0,
                    "{kind}, shadow={shadow}: end opacity continues past geometry: {after}, expected {expected}"
                );
            }
        }
    }

    #[test]
    fn create_outlines_turns_text_into_paths() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Outline"})).unwrap();
        let id = r["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        let r = s.execute("type.createOutlines", &json!({})).unwrap();
        let new = ItemId(r["ids"][0].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(id)).is_none());
        let it = d.item(new).unwrap();
        assert_eq!(it.shape, Shape::Path);
        assert!(it.path.subpaths.len() >= 7, "a contour or more per letter: {}", it.path.subpaths.len());
        let b = it.bounds();
        assert!(b.x0 >= 72.0 && b.y0 >= 72.0 && b.x1 < 400.0, "{b:?}");
        assert!(d.stories.is_empty() || !d.stories.values().any(|st| st.frames.contains(&ItemId(id))));
    }

    #[test]
    fn outlines_of_several_lines_ungroup_line_by_line() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "GOOD\nMORNING"})).unwrap();
        let id = r["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        let g = s.execute("type.createOutlines", &json!({})).unwrap()["ids"][0].as_u64().unwrap();
        let d = s.doc().unwrap().doc.clone();
        let group = d.item(ItemId(g)).unwrap();
        assert!(group.is_group(), "a group of the lines");
        let lines: Vec<_> = group.children().iter().map(|c| c.bounds()).collect();
        assert_eq!(lines.len(), 2, "one compound path per line");
        assert!(lines[0].y1 <= lines[1].y0 + 1.0, "GOOD above MORNING: {lines:?}");
        // Ungroup: each line on its own, to space them and make one compound path again.
        s.execute("object.ungroup", &json!({})).unwrap();
        let sel = s.doc().unwrap().selection.items.clone();
        assert_eq!(sel.len(), 2);
        let d = s.doc().unwrap().doc.clone();
        assert!(sel.iter().all(|i| d.item(*i).is_some_and(|it| it.shape == Shape::Path && it.path.subpaths.len() >= 4)));
        s.execute("object.makeCompoundPath", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().selection.items.len(), 1);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn scissors_split_open_and_closed_paths() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let line = s.execute("line.create", &json!({"a": [100, 100], "b": [300, 100]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("path.split", &json!({"id": line, "at": [200, 101]})).unwrap();
        assert_eq!(r["ids"].as_array().unwrap().len(), 2);
        let d = s.doc().unwrap().doc.clone();
        let w: Vec<f64> =
            r["ids"].as_array().unwrap().iter().map(|i| d.item(ItemId(i.as_u64().unwrap())).unwrap().bounds().width().round()).collect();
        assert_eq!(w, [100.0, 100.0]);
        let rect = s.execute("frame.create", &json!({"rect": [100, 200, 200, 300]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("path.split", &json!({"id": rect, "at": [150, 200]})).unwrap();
        assert_eq!(r["ids"].as_array().unwrap().len(), 1);
        let d = s.doc().unwrap().doc.clone();
        let it = d.item(ItemId(rect)).unwrap();
        assert!(!it.path.is_closed());
        assert_eq!(it.path.anchor_count(), 6);
    }

    /// #2895: Create Outlines on vertical text draws the glyphs where the canvas does. Upright
    /// glyphs take their own quarter turn, and a frame of several columns (a group of lines) keeps
    /// the frame's turn: the columns stay columns, read top to bottom.
    #[test]
    fn outlines_of_vertical_text_stay_where_the_text_was_drawn() {
        let family = "DC Test Outline Vertical";
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with(family, &['一', '日']).unwrap());
        for (text, columns) in [("日一", 1), ("日一\n一日", 2)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let id =
                s.execute("frame.create", &json!({"rect": [100, 100, 300, 500], "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap();
            s.execute("selection.set", &json!({"ids": [id]})).unwrap();
            s.execute("type.char", &json!({"fontFamily": family, "fontStyle": "Regular"})).unwrap();
            s.execute("type.storyDirection", &json!({"vertical": true})).unwrap();
            // Where the canvas draws each glyph (render/src/text.rs): the frame's text transform,
            // then each upright glyph's turn, then its place on the line.
            let d = s.doc().unwrap().doc.clone();
            let it = d.item(ItemId(id)).unwrap().clone();
            let story = it.text_frame().unwrap().story;
            let cs = designcraft_compose::compose_story(&d, story, &Default::default());
            let ft = cs.frame(ItemId(id)).unwrap();
            assert!(ft.vertical);
            assert_eq!(ft.lines.len(), columns, "{text}");
            let db = designcraft_fonts::FontDb::global();
            let text_xf = d.text_xf(&it);
            let mut drawn: Option<kurbo::Rect> = None;
            for l in &ft.lines {
                for g in l.glyphs.iter().filter(|g| g.visible) {
                    assert!(g.upright, "{text}: CJK is set upright");
                    let turn = g.vertical_xf(l.baseline).unwrap();
                    let a = text_xf * turn * Affine::translate((g.x, l.baseline + g.y)) * Affine::scale_non_uniform(g.sx, g.sy);
                    let b = (a * db.outline(&g.face, g.gid).as_ref().clone()).bounding_box();
                    drawn = Some(drawn.map_or(b, |r| r.union(b)));
                }
            }
            let drawn = drawn.unwrap();
            let out = ItemId(s.execute("type.createOutlines", &json!({})).unwrap()["ids"][0].as_u64().unwrap());
            let b = s.doc().unwrap().doc.item(out).unwrap().bounds();
            for (got, want) in [(b.x0, drawn.x0), (b.y0, drawn.y0), (b.x1, drawn.x1), (b.y1, drawn.y1)] {
                assert!((got - want).abs() < 0.01, "{text}: outlines {b:?}, drawn {drawn:?}");
            }
        }
    }
}
