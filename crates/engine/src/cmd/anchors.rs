//! Anchor-point editing (the Pen tool group): Add Anchor Point, Delete Anchor Point and Convert
//! Direction Point, and the Pathfinder panel's Join Path and Convert Point. Positions are in spread
//! coordinates; anchors are `(subpath, index)`.

use designcraft_doc::{Document, ItemId, Shape};
use designcraft_geom::{Affine, Anchor, AnchorKind, Point};
use serde_json::{Value, json};

use super::object::path_editable;
use super::wrap_path::{wrap_off_when_empty, wrap_param, wrap_path_mut};
use super::{CommandSpec, bad, cmd, has_doc, has_selection, point_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "path.addAnchor",
            "Add Anchor Point",
            [],
            None,
            "{id, at: [x,y] (spread coords; the nearest point on the path), tolerance?: pt (default 4), wrap?: bool (on the object's text wrap outline instead), content?: bool (with wrap: prefer the placed graphic's wrap)} → {subpath, anchor}",
            has_doc,
            add_anchor
        ),
        cmd!(
            "path.deleteAnchor",
            "Delete Anchor Point",
            [],
            None,
            "{id, subpath, anchor, wrap?: bool (a point of the object's text wrap outline instead), content?: bool (with wrap: prefer the placed graphic's wrap)} — removes the point (and the object when no path is left; a wrap outline with no point left turns the wrap off)",
            has_doc,
            delete_anchor
        ),
        cmd!(
            "path.convertAnchor",
            "Convert Direction Point",
            [],
            None,
            "{id, subpath, anchor, to?: [x,y] (spread coords: drag out symmetric handles to there), corner?: bool} — without `to`, a smooth point becomes a corner and a corner gets smooth handles",
            has_doc,
            convert_anchor
        ),
        cmd!(
            "path.erase",
            "Erase",
            [],
            None,
            "{id, points: [[x,y], …] (spread coords: the Erase tool's drag), tolerance?: pt (default 4)} — removes the stretch of path the drag ran along",
            has_doc,
            |s, p| erase_or_smooth(s, p, false)
        ),
        cmd!(
            "path.smooth",
            "Smooth",
            [],
            None,
            "{id, points: [[x,y], …] (spread coords), tolerance?: pt (default 4)} — re-fits the stretch the drag ran along with fewer, smoother anchors",
            has_doc,
            |s, p| erase_or_smooth(s, p, true)
        ),
        cmd!(
            "path.join",
            "Join",
            ["Object", "Paths"],
            None,
            "{ids?} — one open path: closes it; two open paths: joins them where their ends are nearest (coincident ends become one point) into the first, and removes the second → {id}",
            has_selection,
            join_paths
        ),
        cmd!(
            "path.deletePoints",
            "Delete Points",
            [],
            None,
            "{points?: [[id, subpath, index]], wrap?: bool (points of the objects' text wrap outlines), content?: bool (with wrap: prefer the placed graphic's wrap; default: whether the selection is the frame's content)} — the Direct Selection tool's selected points by default (its selected wrap outline points when no path point is selected), in one undo step (Properties › Quick Actions › Delete Point(s)); a subpath left with one point goes, and an object with none is removed → {deleted, removed: [id]}",
            has_doc,
            delete_points
        ),
        cmd!(
            "path.convertPoints",
            "Convert Point",
            [],
            None,
            "{kind: plain|corner|smooth|symmetrical, ids?} — the Direct Selection tool's selected points, or every point of the selected paths: plain (no direction handles), corner (independent handles), smooth (collinear handles), symmetrical (collinear, equal length) → {converted}",
            has_selection,
            convert_points
        ),
    ]
}

/// The first open subpath (two anchors or more) of an item.
fn first_open_subpath(d: &Document, id: ItemId) -> Option<usize> {
    d.item(id).and_then(|it| it.path.subpaths.iter().position(|sp| !sp.closed && sp.anchors.len() > 1))
}

/// Close every open subpath of one path.
fn close_open_subpaths(d: &mut Document, id: ItemId) -> Result<Value> {
    let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
    let mut closed = 0;
    for sp in it.path.subpaths.iter_mut().filter(|sp| !sp.closed && sp.anchors.len() > 1) {
        sp.closed = true;
        closed += 1;
    }
    if closed == 0 {
        return Err(bad("path.join", "the path is already closed"));
    }
    as_path(&mut it.shape);
    Ok(json!({"id": id.0, "closed": closed}))
}

/// Join the open subpaths of two paths at their nearest ends, into the first path.
fn join_open_pair(d: &mut Document, sel: &mut designcraft_doc::Selection, a: ItemId, b: ItemId) -> Result<Value> {
    let (Some(sa), Some(sb)) = (first_open_subpath(d, a), first_open_subpath(d, b)) else {
        return Err(bad("path.join", "select two open paths"));
    };
    // b's path in a's space.
    let inv_a = to_inner(d, a).ok_or(designcraft_doc::DocError::NoItem(a))?;
    let xf_b = to_inner(d, b).ok_or(designcraft_doc::DocError::NoItem(b))?.inverse();
    let m = inv_a * xf_b;
    let mut pb = d.item(b).and_then(|it| it.path.subpaths.get(sb).cloned()).ok_or(designcraft_doc::DocError::NoItem(b))?;
    for an in &mut pb.anchors {
        *an = Anchor { p: m * an.p, h_in: m * an.h_in, h_out: m * an.h_out, kind: an.kind };
    }
    let ita = d.item_mut(a).ok_or(designcraft_doc::DocError::NoItem(a))?;
    let pa = ita.path.subpaths.get_mut(sa).ok_or_else(|| bad("path.join", "no such subpath"))?;
    // The pair of ends nearest each other; then a's end meets b's start.
    let ends = |sp: &designcraft_geom::SubPath| (sp.anchors.first().map(|x| x.p), sp.anchors.last().map(|x| x.p));
    let ((Some(a0), Some(a1)), (Some(b0), Some(b1))) = (ends(pa), ends(&pb)) else {
        return Err(bad("path.join", "select two open paths"));
    };
    let pairs = [(a1, b0, false, false), (a1, b1, false, true), (a0, b0, true, false), (a0, b1, true, true)];
    let Some(&(_, _, rev_a, rev_b)) = pairs.iter().min_by(|x, y| (x.0 - x.1).hypot().total_cmp(&(y.0 - y.1).hypot())) else {
        return Err(bad("path.join", "select two open paths"));
    };
    if rev_a {
        pa.reverse();
    }
    if rev_b {
        pb.reverse();
    }
    let mut rest = pb.anchors.into_iter();
    if let Some(first) = rest.next() {
        match pa.anchors.last_mut() {
            Some(last) if (last.p - first.p).hypot() < 0.01 => *last = Anchor::with_handles(last.p, last.h_in, first.h_out),
            _ => pa.anchors.push(first),
        }
    }
    pa.anchors.extend(rest);
    as_path(&mut ita.shape);
    d.remove_item(b)?;
    *sel = designcraft_doc::Selection::items(vec![a]);
    Ok(json!({"id": a.0}))
}

/// Join Path: close one open path, or join two open paths at their nearest ends.
fn join_paths(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = super::targets(s, p)?;
    s.edit(|d, sel| {
        let paths: Vec<ItemId> = ids.iter().copied().filter(|id| d.item(*id).is_some_and(|it| !it.is_group() && it.text_frame().is_none())).collect();
        let ids: Vec<ItemId> = paths.iter().copied().filter(|id| path_editable(d, *id, "path.join").is_ok()).collect();
        // A request for two paths never falls back to closing the one that is editable.
        if ids.len() < paths.len().min(2) {
            for id in &paths {
                path_editable(d, *id, "path.join")?;
            }
        }
        match ids.as_slice() {
            [id] => close_open_subpaths(d, *id),
            [a, b] => join_open_pair(d, sel, *a, *b),
            _ => Err(bad("path.join", "select one or two open paths")),
        }
    })
}

/// Delete Point(s): removes the given points, or the ones selected with Direct Selection.
fn delete_points(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "path.deletePoints";
    let points: Vec<(ItemId, usize, usize)> = match p.get("points") {
        Some(v) => serde_json::from_value::<Vec<(u64, usize, usize)>>(v.clone())
            .map_err(|e| bad(ID, format!("points: [[id, subpath, index], …] ({e})")))?
            .into_iter()
            .map(|(id, si, ai)| (ItemId(id), si, ai))
            .collect(),
        None => s.doc()?.selection.anchors.clone(),
    };
    // Text wrap outline points: given with `wrap`, or the selected ones when no path point is.
    let mut wrap = wrap_param(p, ID)?;
    // Selected wrap outline points are points of the wrap the selection's content flag names.
    if wrap.is_some() && p.get("content").is_none() {
        wrap = Some(s.doc()?.selection.content);
    }
    let points = match (p.get("points"), wrap) {
        (None, None) if points.is_empty() => {
            let st = s.doc()?;
            wrap = Some(st.selection.content);
            st.selection.wrap_anchors.clone()
        }
        (None, Some(_)) => s.doc()?.selection.wrap_anchors.clone(),
        _ => points,
    };
    if points.is_empty() {
        return Err(bad(ID, "no points selected"));
    }
    if let Some(content) = wrap {
        return delete_wrap_points(s, groups_by_subpath(points), content);
    }
    let groups = groups_by_subpath(points);
    s.edit(|d, sel| {
        let (mut deleted, mut removed) = (0usize, Vec::new());
        for ((id, si), ais) in groups {
            if d.item(id).is_none() {
                continue;
            }
            path_editable(d, id, ID)?;
            let Some(it) = d.item_mut(id) else { continue };
            let Some(sp) = it.path.subpaths.get_mut(si) else { continue };
            for ai in ais.into_iter().rev() {
                if ai < sp.anchors.len() {
                    sp.anchors.remove(ai);
                    deleted += 1;
                }
            }
            // A subpath needs two points (three to stay closed).
            let (left, closed) = (sp.anchors.len(), sp.closed);
            let mut opened = false;
            if left < 2 {
                it.path.subpaths.remove(si);
            } else if closed && left < 3 {
                sp.closed = false;
                opened = true;
            }
            if opened {
                unwrap_open_path_brackets(it);
            }
            as_path(&mut it.shape);
            if it.path.subpaths.is_empty() {
                d.remove_item(id)?;
                sel.items.retain(|i| *i != id);
                removed.push(id.0);
            }
        }
        sel.anchors.clear();
        Ok(json!({"deleted": deleted, "removed": removed}))
    })
}

/// Each subpath's points, ordered from the last subpath back, so deleting them from the last
/// point back keeps the indices still to delete in their place.
fn groups_by_subpath(points: Vec<(ItemId, usize, usize)>) -> Vec<((ItemId, usize), Vec<usize>)> {
    let mut groups: Vec<((ItemId, usize), Vec<usize>)> = Vec::new();
    for (id, si, ai) in points {
        match groups.iter_mut().find(|(k, _)| *k == (id, si)) {
            Some((_, v)) => v.push(ai),
            None => groups.push(((id, si), vec![ai])),
        }
    }
    groups.sort_by_key(|((id, si), _)| std::cmp::Reverse((id.0, *si)));
    for (_, ais) in &mut groups {
        ais.sort_unstable();
        ais.dedup();
    }
    groups
}

/// Delete Point(s) on text wrap outlines: the objects stay, an outline left with no point turns
/// its wrap off.
fn delete_wrap_points(s: &mut Session, groups: Vec<((ItemId, usize), Vec<usize>)>, content: bool) -> Result<Value> {
    const ID: &str = "path.deletePoints";
    s.edit(|d, sel| {
        let mut deleted = 0usize;
        for ((id, si), ais) in groups {
            if d.item(id).is_none() {
                continue;
            }
            // Points that aren't there leave the wrap as it was (not stored, not user-modified).
            let before = d.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?.clone();
            let (path, _) = wrap_path_mut(d, id, content, ID)?;
            let mut here = 0usize;
            if let Some(sp) = path.subpaths.get_mut(si) {
                for ai in ais.into_iter().rev() {
                    if ai < sp.anchors.len() {
                        sp.anchors.remove(ai);
                        here += 1;
                    }
                }
            }
            if here == 0 {
                if let Some(it) = d.item_mut(id) {
                    *it = before;
                }
                continue;
            }
            deleted += here;
            let Some(sp) = path.subpaths.get_mut(si) else { continue };
            let (left, closed) = (sp.anchors.len(), sp.closed);
            if left < 2 {
                path.subpaths.remove(si);
            } else if closed && left < 3 {
                sp.closed = false;
            }
            wrap_off_when_empty(d, id, content, sel);
        }
        sel.wrap_anchors.clear();
        Ok(json!({"deleted": deleted, "removed": []}))
    })
}

/// Convert Point: the selected points (or every point of the selected paths) to a point type.
fn convert_points(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = super::str_param(p, "kind").unwrap_or("plain").to_string();
    if !matches!(kind.as_str(), "plain" | "corner" | "smooth" | "symmetrical") {
        return Err(bad("path.convertPoints", format!("unknown kind `{kind}`")));
    }
    let mut points: Vec<(ItemId, usize, usize)> = if p.get("ids").is_none() { s.doc()?.selection.anchors.clone() } else { Vec::new() };
    if points.is_empty() {
        for id in super::targets(s, p)? {
            if let Some(it) = s.doc()?.doc.item(id) {
                points.extend(it.path.anchors().map(|(si, ai, _)| (id, si, ai)));
            }
        }
    }
    s.edit(|d, _| {
        let mut converted = 0;
        let mut refused = None;
        for (id, si, ai) in &points {
            if d.item(*id).is_none_or(|it| it.is_group()) {
                continue;
            }
            if let Err(e) = path_editable(d, *id, "path.convertPoints") {
                refused.get_or_insert(e);
                continue;
            }
            let Some(it) = d.item_mut(*id) else { continue };
            let Some(sp) = it.path.subpaths.get_mut(*si) else { continue };
            let Some(a) = sp.anchors.get(*ai).copied() else { continue };
            let auto = smooth_auto(&sp.anchors, *ai, sp.closed);
            // The handles: the point's own, or ones worked out from its neighbours.
            let (h_in, h_out) = if a.has_in() || a.has_out() { (a.h_in, a.h_out) } else { (auto.h_in, auto.h_out) };
            let new = match kind.as_str() {
                "plain" => Anchor::corner(a.p),
                "corner" => Anchor { p: a.p, h_in, h_out, kind: AnchorKind::Corner },
                _ => {
                    let dir = if (h_out - h_in).hypot() > 1e-9 { h_out - h_in } else { auto.h_out - auto.h_in };
                    let len = dir.hypot();
                    if len < 1e-9 {
                        a
                    } else {
                        let u = dir / len;
                        let (li, lo) = ((a.p - h_in).hypot(), (h_out - a.p).hypot());
                        let (li, lo) = if kind == "symmetrical" { ((li + lo) / 2.0, (li + lo) / 2.0) } else { (li, lo) };
                        Anchor { p: a.p, h_in: a.p - u * li, h_out: a.p + u * lo, kind: AnchorKind::Smooth }
                    }
                }
            };
            if let Some(slot) = sp.anchors.get_mut(*ai) {
                *slot = new;
                converted += 1;
            }
            as_path(&mut it.shape);
        }
        if let (0, Some(e)) = (converted, refused) {
            return Err(e);
        }
        Ok(json!({"converted": converted}))
    })
}

/// Most samples of a drag that Erase / Smooth look at.
const MAX_DRAG_SAMPLES: usize = 4096;

/// Erase / Smooth: the stretch of one subpath touched by the drag.
fn erase_or_smooth(s: &mut Session, p: &Value, smooth: bool) -> Result<Value> {
    let cmd = if smooth { "path.smooth" } else { "path.erase" };
    let id = super::id_param(p, "id").ok_or_else(|| bad(cmd, "missing id"))?;
    let tol = p.get("tolerance").and_then(Value::as_f64).unwrap_or(4.0);
    let mut pts: Vec<Point> = p
        .get("points")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| Some(Point::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?))).collect())
        .unwrap_or_default();
    // Each sample is a search of every segment: repeated samples add nothing, and a drag has no use
    // for more than MAX_DRAG_SAMPLES (evenly thinned, the first and last kept). Whether the drag
    // touched the path is decided on every distinct sample, though: see below.
    let mut seen = std::collections::HashSet::new();
    pts.retain(|q| seen.insert((q.x.to_bits(), q.y.to_bits())));
    let thinned: Vec<Point> = if pts.len() > MAX_DRAG_SAMPLES {
        let (n, last) = (pts.len(), pts.last().copied());
        (0..MAX_DRAG_SAMPLES).filter_map(|i| pts.get((i as u64 * n as u64 / MAX_DRAG_SAMPLES as u64) as usize).copied()).chain(last).collect()
    } else {
        Vec::new()
    };
    s.edit(|d, sel| {
        path_editable(d, id, cmd)?;
        let inv = to_inner(d, id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let scale = inv.determinant().abs().sqrt().max(1e-9);
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        // Where the drag touched the path, per subpath.
        let hits_of = |set: &[Point]| -> Vec<(usize, usize, f64)> {
            let mut hits = Vec::new();
            for q in set {
                if let Some((si, seg, t, _, dist)) = it.path.nearest(inv * *q)
                    && dist <= tol * scale
                {
                    hits.push((si, seg, t));
                }
            }
            hits
        };
        // A long drag is searched thinned; only when that finds nothing are all its samples, so a
        // touch the thinning skipped over still counts and a long drag is never refused for it.
        let mut hits = hits_of(if thinned.is_empty() { &pts } else { &thinned });
        if hits.is_empty() && !thinned.is_empty() {
            hits = hits_of(&pts);
        }
        // The subpath with the most hits (the last of equals), counted in one pass.
        let mut counts = vec![0usize; it.path.subpaths.len()];
        for h in &hits {
            if let Some(n) = counts.get_mut(h.0) {
                *n += 1;
            }
        }
        let Some((si, _)) = counts.iter().copied().enumerate().filter(|(_, n)| *n > 0).max_by_key(|(_, n)| *n) else {
            return Err(bad(cmd, "the drag didn't touch the path"));
        };
        let on: Vec<(usize, f64)> = hits.iter().filter(|h| h.0 == si).map(|h| (h.1, h.2)).collect();
        let k = |a: &(usize, f64)| a.0 as f64 + a.1;
        let (Some(&a), Some(&b)) = (on.iter().min_by(|x, y| k(x).total_cmp(&k(y))), on.iter().max_by(|x, y| k(x).total_cmp(&k(y)))) else {
            return Err(bad(cmd, "the drag didn't touch the path"));
        };
        let sp = it.path.subpaths[si].clone();
        // The subpath list changes under the stored point indices: they would name other points.
        sel.anchors.retain(|a| a.0 != id);
        if smooth {
            it.path.subpaths[si] = designcraft_geom::edit_path::smooth(&sp, a, b, tol * scale);
        } else {
            let parts = designcraft_geom::edit_path::erase(&sp, a, b);
            it.path.subpaths.remove(si);
            for (k, part) in parts.into_iter().enumerate() {
                it.path.subpaths.insert(si + k, part);
            }
        }
        as_path(&mut it.shape);
        if it.path.subpaths.is_empty() {
            d.remove_item(id)?;
            return Ok(json!({"deleted": true}));
        }
        Ok(json!({"subpaths": it.path.subpaths.len()}))
    })
}

/// Spread → item-space transform of `id`.
fn to_inner(d: &Document, id: ItemId) -> Option<Affine> {
    let loc = d.find(id)?;
    Some((d.parent_xf(&loc) * d.item_at(&loc)?.xf).inverse())
}

fn anchor_param(p: &Value, cmd: &str) -> Result<(ItemId, usize, usize)> {
    let id = super::id_param(p, "id").ok_or_else(|| bad(cmd, "missing id"))?;
    let si = p.get("subpath").and_then(Value::as_u64).unwrap_or(0) as usize;
    let ai = p.get("anchor").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "missing anchor"))? as usize;
    Ok((id, si, ai))
}

/// Editing points makes a drawn rectangle/ellipse/polygon an ordinary path.
fn as_path(shape: &mut Shape) {
    if matches!(shape, Shape::Rectangle | Shape::Oval | Shape::Polygon) {
        *shape = Shape::Path;
    }
}

/// Whether the selected wrap points (`sel_content` names their wrap as `content` names the edit's)
/// are on the wrap of `id` being edited, not on its other wrap.
pub(super) fn selected_wrap_is_edited(d: &designcraft_doc::Document, id: ItemId, content: bool, sel_content: bool) -> bool {
    d.item(id).is_some_and(|it| it.wrap_edit_target(content) == it.wrap_edit_target(sel_content))
}

fn add_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    let id = super::id_param(p, "id").ok_or_else(|| bad("path.addAnchor", "missing id"))?;
    let at = point_param(p, "at").ok_or_else(|| bad("path.addAnchor", "missing at"))?;
    let tol = p.get("tolerance").and_then(Value::as_f64).unwrap_or(4.0);
    let wrap = wrap_param(p, "path.addAnchor")?;
    s.edit(|d, sel| {
        let mut other_wrap = Vec::new();
        let (path, inv, picked) = match wrap {
            Some(content) => {
                let same = selected_wrap_is_edited(d, id, content, sel.content);
                let (path, inv) = wrap_path_mut(d, id, content, "path.addAnchor")?;
                (path, inv, if same { &mut sel.wrap_anchors } else { &mut other_wrap })
            }
            None => {
                path_editable(d, id, "path.addAnchor")?;
                let inv = to_inner(d, id).ok_or(designcraft_doc::DocError::NoItem(id))?;
                let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
                as_path(&mut it.shape);
                (&mut it.path, inv, &mut sel.anchors)
            }
        };
        let q = inv * at;
        // Tolerance is in spread units; the item space may be scaled, and not evenly. A wrap's
        // nearest point is found on the outline as it lies on the spread, as the tools measure it;
        // segment and parameter carry over to the outline's own space.
        let (si, seg, t, within) = if wrap.is_some() {
            let (si, seg, t, _, dist) = path.transformed(inv.inverse()).nearest(at).ok_or_else(|| bad("path.addAnchor", "the object has no path"))?;
            (si, seg, t, dist <= tol)
        } else {
            let (si, seg, t, _, dist) = path.nearest(q).ok_or_else(|| bad("path.addAnchor", "the object has no path"))?;
            (si, seg, t, dist <= tol * inv.determinant().abs().sqrt().max(1e-9))
        };
        if !within {
            return Err(bad("path.addAnchor", "not on the path"));
        }
        let t = t.clamp(1e-4, 1.0 - 1e-4);
        let ai = path.subpaths[si].insert_anchor(seg, t);
        // Selected points after the new one move up an index, so they stay the same points.
        for a in picked.iter_mut().filter(|a| a.0 == id && a.1 == si && a.2 >= ai) {
            a.2 += 1;
        }
        Ok(json!({"subpath": si, "anchor": ai}))
    })
}

/// Removes anchor `ai` of subpath `si` of `path`, and the subpath when it is left with fewer than
/// two points. The selected points `picked` of item `id` follow. Whether the subpath went.
fn remove_anchor(path: &mut designcraft_geom::PathData, picked: &mut Vec<(ItemId, usize, usize)>, id: ItemId, si: usize, ai: usize) -> Result<bool> {
    let sp = path.subpaths.get_mut(si).ok_or_else(|| bad("path.deleteAnchor", "no such subpath"))?;
    if ai >= sp.anchors.len() {
        return Err(bad("path.deleteAnchor", "no such anchor"));
    }
    sp.anchors.remove(ai);
    // A subpath needs two points (three to stay closed).
    let removed_subpath = sp.anchors.len() < 2;
    if removed_subpath {
        path.subpaths.remove(si);
    } else if sp.closed && sp.anchors.len() < 3 {
        sp.closed = false;
    }
    // The deleted point leaves the selection; the selected points after it (or the subpaths
    // after a removed one) move down an index.
    picked.retain(|a| !(a.0 == id && a.1 == si && (a.2 == ai || removed_subpath)));
    for a in picked.iter_mut().filter(|a| a.0 == id) {
        if removed_subpath && a.1 > si {
            a.1 -= 1;
        } else if !removed_subpath && a.1 == si && a.2 > ai {
            a.2 -= 1;
        }
    }
    Ok(removed_subpath)
}

/// When deleting anchors opens a closed path carrying wrapped path text (`end < start`),
/// drop the wrapped end bracket so the text runs to the end of the now-open path instead of
/// collapsing to zero width.
fn unwrap_open_path_brackets(it: &mut designcraft_doc::Item) {
    let warp = designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), false);
    if !warp.is_closed()
        && let Some(pt) = it.text_frame_mut().and_then(|tf| tf.options.path.as_mut())
        && pt.end.is_some_and(|e| e < pt.start)
    {
        pt.end = None;
    }
}

fn delete_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    let (id, si, ai) = anchor_param(p, "path.deleteAnchor")?;
    let wrap = wrap_param(p, "path.deleteAnchor")?;
    s.edit(|d, sel| {
        if let Some(content) = wrap {
            let same = selected_wrap_is_edited(d, id, content, sel.content);
            let (path, _) = wrap_path_mut(d, id, content, "path.deleteAnchor")?;
            let mut other_wrap = Vec::new();
            remove_anchor(path, if same { &mut sel.wrap_anchors } else { &mut other_wrap }, id, si, ai)?;
            wrap_off_when_empty(d, id, content, sel);
            return Ok(json!({"deleted": false}));
        }
        path_editable(d, id, "path.deleteAnchor")?;
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let was_closed = it.path.subpaths.get(si).is_some_and(|sp| sp.closed);
        let removed_subpath = remove_anchor(&mut it.path, &mut sel.anchors, id, si, ai)?;
        if !removed_subpath && was_closed && it.path.subpaths.get(si).is_some_and(|sp| !sp.closed) {
            unwrap_open_path_brackets(it);
        }
        as_path(&mut it.shape);
        if it.path.subpaths.is_empty() {
            d.remove_item(id)?;
            sel.items.retain(|i| *i != id);
            sel.anchors.retain(|a| a.0 != id);
            return Ok(json!({"deleted": true}));
        }
        Ok(json!({"deleted": false}))
    })
}

fn convert_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    let (id, si, ai) = anchor_param(p, "path.convertAnchor")?;
    let to = point_param(p, "to");
    let corner = p.get("corner").and_then(Value::as_bool);
    s.edit(|d, _| {
        path_editable(d, id, "path.convertAnchor")?;
        let inv = to_inner(d, id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let sp = it.path.subpaths.get_mut(si).ok_or_else(|| bad("path.convertAnchor", "no such subpath"))?;
        let n = sp.anchors.len();
        if ai >= n {
            return Err(bad("path.convertAnchor", "no such anchor"));
        }
        let closed = sp.closed;
        let a = sp.anchors[ai];
        let has_handles = a.has_in() || a.has_out();
        let new = match (to, corner) {
            (Some(t), _) => Anchor::smooth(a.p, inv * t),
            (None, Some(true)) => Anchor::corner(a.p),
            (None, Some(false)) => smooth_auto(&sp.anchors, ai, closed),
            (None, None) if has_handles => Anchor::corner(a.p),
            (None, None) => smooth_auto(&sp.anchors, ai, closed),
        };
        sp.anchors[ai] = new;
        as_path(&mut it.shape);
        Ok(json!({"kind": if new.kind == AnchorKind::Smooth { "smooth" } else { "corner" }}))
    })
}

/// Smooth handles for a corner: parallel to the line through its neighbours, a third of the way
/// to each.
fn smooth_auto(anchors: &[Anchor], i: usize, closed: bool) -> Anchor {
    let n = anchors.len();
    let p = anchors[i].p;
    let prev = if i > 0 {
        Some(anchors[i - 1].p)
    } else if closed {
        Some(anchors[n - 1].p)
    } else {
        None
    };
    let next = if i + 1 < n {
        Some(anchors[i + 1].p)
    } else if closed {
        Some(anchors[0].p)
    } else {
        None
    };
    let (a, b) = (prev.unwrap_or(p), next.unwrap_or(p));
    let dir = b - a;
    let len = dir.hypot();
    if len < 1e-9 {
        return anchors[i];
    }
    let u = dir / len;
    let (lin, lout) = ((p - a).hypot() / 3.0, (b - p).hypot() / 3.0);
    let lin = if prev.is_some() { lin } else { lout };
    let lout = if next.is_some() { lout } else { lin };
    Anchor { p, h_in: p - u * lin, h_out: p + u * lout, kind: AnchorKind::Smooth }
}

/// The anchor of item `id` nearest to `at` (spread coords), within `tol`.
pub fn anchor_near(d: &Document, id: ItemId, at: Point, tol: f64) -> Option<(usize, usize)> {
    let loc = d.find(id)?;
    let m = d.parent_xf(&loc) * d.item_at(&loc)?.xf;
    d.item(id)?
        .path
        .anchors()
        .map(|(si, ai, a)| (si, ai, ((m * a.p) - at).hypot()))
        .filter(|x| x.2 <= tol)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|x| (x.0, x.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> u64 {
        s.execute("line.create", &json!({"a": a, "b": b})).unwrap()["id"].as_u64().unwrap()
    }

    /// Join Path closes one open path, and joins two open paths at their nearest ends.
    /// `path.moveAnchors` points may each carry their own movement (Direct Selection sends each
    /// point's in its own spread); without one a point takes the shared `dx`, `dy`.
    #[test]
    fn move_anchors_takes_a_movement_per_point() {
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let id = s.execute("frame.create", &serde_json::json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let at = |s: &crate::Session, i: usize| {
            let d = &s.doc().unwrap().doc;
            let it = d.item(designcraft_doc::ItemId(id)).unwrap();
            it.xf * it.path.subpaths[0].anchors[i].p
        };
        let (a0, a1) = (at(&s, 0), at(&s, 1));
        s.execute("path.moveAnchors", &serde_json::json!({"points": [[id, 0, 0, 5, 0], [id, 0, 1]], "dx": 0, "dy": 7})).unwrap();
        assert_eq!(at(&s, 0) - a0, designcraft_geom::Vec2::new(5.0, 0.0), "its own");
        assert_eq!(at(&s, 1) - a1, designcraft_geom::Vec2::new(0.0, 7.0), "the shared one");
        for bad in [serde_json::json!([[id, 0, 0, "x", 1]]), serde_json::json!([[id, 0, 0, 5]])] {
            assert!(s.execute("path.moveAnchors", &serde_json::json!({"points": bad})).is_err(), "{bad}");
        }
    }

    #[test]
    fn join_path_closes_one_path_and_joins_two() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = line(&mut s, [100.0, 100.0], [200.0, 100.0]);
        // b runs back towards a: its end meets a's end at (200, 100).
        let b = line(&mut s, [200.0, 200.0], [200.0, 100.0]);
        let r = s.execute("path.join", &json!({"ids": [a, b]})).unwrap();
        assert_eq!(r["id"], a);
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(b)).is_none());
        let sp = &d.item(ItemId(a)).unwrap().path.subpaths[0];
        assert_eq!(sp.anchors.len(), 3, "the coincident ends become one point");
        assert!(!sp.closed);
        let bb = d.item(ItemId(a)).unwrap().bounds();
        assert!((bb.width() - 100.0).abs() < 0.5 && (bb.height() - 100.0).abs() < 0.5, "{bb:?}");
        // Joining it again closes it.
        s.execute("path.join", &json!({"ids": [a]})).unwrap();
        assert!(s.doc().unwrap().doc.item(ItemId(a)).unwrap().path.subpaths[0].closed);
        assert!(s.execute("path.join", &json!({"ids": [a]})).is_err(), "nothing left to close");
        // Ends apart are joined with a straight segment.
        let c = line(&mut s, [300.0, 300.0], [400.0, 300.0]);
        let e = line(&mut s, [300.0, 400.0], [400.0, 400.0]);
        s.execute("path.join", &json!({"ids": [c, e]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(c)).unwrap().path.subpaths[0].anchors.len(), 4);
    }

    /// Convert Point turns the selected points (or a whole path's) plain, corner, smooth or symmetrical.
    /// Delete Point(s) removes the selected points of several paths in one step; a triangle left
    /// with two points opens, and Undo brings every point back.
    #[test]
    fn delete_points_removes_the_selected_points_of_several_paths() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [200, 72, 300, 172], "shape": "polygon", "sides": 3})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"anchors": [[a, 0, 0], [a, 0, 2], [b, 0, 1]]})).unwrap();
        let r = s.execute("path.deletePoints", &json!({})).unwrap();
        assert_eq!(r["deleted"], 3);
        let d = &s.doc().unwrap().doc;
        let pa = &d.item(ItemId(a)).unwrap().path.subpaths[0];
        assert_eq!(pa.anchors.len(), 2, "two of the square's four points are left");
        assert!(!pa.closed, "two points can't stay closed");
        assert_eq!(d.item(ItemId(b)).unwrap().path.subpaths[0].anchors.len(), 2);
        assert!(s.doc().unwrap().selection.anchors.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.item(ItemId(a)).unwrap().path.subpaths[0].anchors.len(), 4, "one undo step");
        assert_eq!(d.item(ItemId(b)).unwrap().path.subpaths[0].anchors.len(), 3);
        // A line's two points: the line goes.
        let l = s.execute("path.create", &json!({"anchors": [{"p": [72, 300]}, {"p": [172, 300]}]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("path.deletePoints", &json!({"points": [[l, 0, 0]]})).unwrap();
        assert_eq!(r["removed"], json!([l]));
        assert!(s.doc().unwrap().doc.item(ItemId(l)).is_none());
        assert!(s.execute("path.deletePoints", &json!({"points": []})).is_err());
        // Named points need no selected object.
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        assert!(s.doc().unwrap().selection.items.is_empty());
        let r = s.execute("path.deletePoints", &json!({"points": [[b, 0, 0]]})).unwrap();
        assert_eq!(r["deleted"], 1);
        // Edit › Clear with points selected deletes the points, not their paths.
        s.execute("selection.set", &json!({"anchors": [[a, 0, 0]]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(a)).unwrap().path.subpaths[0].anchors.len(), 3, "one point gone, the frame stays");
        // Cut copies whole objects, so it removes whole objects.
        s.execute("selection.set", &json!({"anchors": [[a, 0, 0]]})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.item(ItemId(a)).is_none(), "the cut object is gone");
    }

    /// Shift-adding an object to a point selection drops the points, so Clear deletes the objects.
    #[test]
    fn clear_after_adding_an_object_to_a_point_selection_deletes_objects() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [200, 72, 300, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"anchors": [[a, 0, 0]]})).unwrap();
        s.execute("selection.set", &json!({"ids": [b], "add": true})).unwrap();
        assert!(s.doc().unwrap().selection.anchors.is_empty());
        s.execute("edit.clear", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.item(ItemId(a)).is_none());
        assert!(s.doc().unwrap().doc.item(ItemId(b)).is_none());
    }

    #[test]
    fn convert_point_kinds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap()["id"].as_u64().unwrap();
        let anchor = |s: &Session, i: usize| s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.subpaths[0].anchors[i];
        s.execute("path.convertPoints", &json!({"kind": "smooth", "ids": [id]})).unwrap();
        let a = anchor(&s, 0);
        assert_eq!(a.kind, AnchorKind::Smooth);
        assert!(a.has_in() && a.has_out());
        let (di, dout) = (a.p - a.h_in, a.h_out - a.p);
        assert!((di.x * dout.y - di.y * dout.x).abs() < 1e-6, "collinear handles");
        s.execute("path.convertPoints", &json!({"kind": "symmetrical", "ids": [id]})).unwrap();
        let a = anchor(&s, 1);
        assert!(((a.p - a.h_in).hypot() - (a.h_out - a.p).hypot()).abs() < 1e-6, "equal handles");
        s.execute("path.convertPoints", &json!({"kind": "plain", "ids": [id]})).unwrap();
        let a = anchor(&s, 2);
        assert!(!a.has_in() && !a.has_out() && a.kind == AnchorKind::Corner);
        s.execute("path.convertPoints", &json!({"kind": "corner", "ids": [id]})).unwrap();
        let a = anchor(&s, 2);
        assert!(a.has_in() && a.has_out() && a.kind == AnchorKind::Corner, "a corner point gets independent handles");
        assert!(s.execute("path.convertPoints", &json!({"kind": "nope", "ids": [id]})).is_err());
        assert_eq!(s.doc().unwrap().doc.item(ItemId(id)).unwrap().shape, Shape::Path);
    }

    #[test]
    fn erase_and_smooth_along_a_drag() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let pts: Vec<Value> = (0..=20).map(|i| json!({"p": [100.0 + i as f64 * 20.0, if i % 2 == 0 { 300.0 } else { 306.0 }]})).collect();
        let id = s.execute("path.create", &json!({"anchors": pts})).unwrap()["id"].as_u64().unwrap();
        let n = s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.anchor_count();
        s.execute("selection.set", &json!({"anchors": [[id, 0, 20]]})).unwrap();
        let drag: Vec<Value> = (0..=12).map(|i| json!([150.0 + i as f64 * 20.0, 303.0])).collect();
        s.execute("path.smooth", &json!({"id": id, "points": drag})).unwrap();
        let after = s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.anchor_count();
        assert!(after < n, "{after} < {n}");
        assert!(s.doc().unwrap().selection.anchors.is_empty(), "stored point indices are stale after the path is rebuilt");
        let drag: Vec<Value> = (0..=5).map(|i| json!([200.0 + i as f64 * 20.0, 303.0])).collect();
        let r = s.execute("path.erase", &json!({"id": id, "points": drag})).unwrap();
        assert_eq!(r["subpaths"], 2, "a gap in the middle");
        assert!(s.execute("path.erase", &json!({"id": id, "points": [[100, 600]]})).is_err());
    }

    /// A touch only thinning would skip still counts: a long drag is not refused as missing the path.
    #[test]
    fn a_touch_the_thinning_skips_still_counts() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let pts: Vec<Value> = (0..=20).map(|i| json!({"p": [100.0 + i as f64 * 20.0, 300.0]})).collect();
        let id = s.execute("path.create", &json!({"anchors": pts})).unwrap()["id"].as_u64().unwrap();
        // 6,000 distinct samples far from the path but one, at an index thinning to 4,096 drops.
        let drag: Vec<Value> = (0..6_000).map(|i| if i == 3 { json!([200.0, 300.0]) } else { json!([200.0 + f64::from(i) * 0.01, 900.0]) }).collect();
        assert!(s.execute("path.erase", &json!({"id": id, "points": drag})).is_ok());
    }

    /// A drag of many repeated and many distinct samples is thinned and still erases where it went.
    #[test]
    fn a_drag_with_many_samples_still_erases() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let pts: Vec<Value> = (0..=20).map(|i| json!({"p": [100.0 + i as f64 * 20.0, if i % 2 == 0 { 300.0 } else { 306.0 }]})).collect();
        let id = s.execute("path.create", &json!({"anchors": pts})).unwrap()["id"].as_u64().unwrap();
        // 60,000 samples along the middle of the path, each point repeated.
        let drag: Vec<Value> = (0..60_000).map(|i| json!([200.0 + f64::from(i % 6000) * 0.025, 303.0])).collect();
        let r = s.execute("path.erase", &json!({"id": id, "points": drag})).unwrap();
        assert_eq!(r["subpaths"], 2, "a gap in the middle");
    }

    /// The Direct Selection's selected points stay the same points when the path changes under
    /// them: a point added before them, one of them deleted, the path reversed.
    #[test]
    fn selected_anchors_follow_added_deleted_and_reversed_points() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let point = |s: &Session, a: (usize, usize)| s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.subpaths[a.0].anchors[a.1].p;
        s.execute("selection.set", &json!({"anchors": [[id, 0, 2], [id, 0, 3]]})).unwrap();
        let picked = |s: &Session| s.doc().unwrap().selection.anchors.iter().map(|a| (a.1, a.2)).collect::<Vec<_>>();
        let before: Vec<_> = picked(&s).into_iter().map(|a| point(&s, a)).collect();
        // A point added on the first side, before both.
        let first = point(&s, (0, 0));
        let second = point(&s, (0, 1));
        let mid = [(first.x + second.x) / 2.0, (first.y + second.y) / 2.0];
        s.execute("path.addAnchor", &json!({"id": id, "at": mid})).unwrap();
        assert_eq!(picked(&s).into_iter().map(|a| point(&s, a)).collect::<Vec<_>>(), before, "after an added point");
        // One of them deleted: the other stays selected, the same point.
        let (si, ai) = picked(&s)[0];
        s.execute("path.deleteAnchor", &json!({"id": id, "subpath": si, "anchor": ai})).unwrap();
        assert_eq!(picked(&s).len(), 1);
        assert_eq!(point(&s, picked(&s)[0]), before[1], "after a deleted point");
        // Reversed: still the same point.
        s.execute("path.reverse", &json!({"ids": [id]})).unwrap();
        assert_eq!(point(&s, picked(&s)[0]), before[1], "after reversing");
    }

    #[test]
    fn add_convert_delete_anchor_points() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap());
        let count = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().path.anchor_count();
        assert_eq!(count(&s), 4);
        assert!(s.execute("path.addAnchor", &json!({"id": id.0, "at": [150, 150]})).is_err(), "not on the path");
        let r = s.execute("path.addAnchor", &json!({"id": id.0, "at": [150, 101]})).unwrap();
        assert_eq!(count(&s), 5);
        let ai = r["anchor"].as_u64().unwrap() as usize;
        let d = s.doc().unwrap().doc.clone();
        let it = d.item(id).unwrap();
        assert_eq!(it.shape, Shape::Path);
        assert!((it.path.subpaths[0].anchors[ai].p.y - 100.0).abs() < 1e-6);
        assert_eq!(anchor_near(&d, id, Point::new(150.5, 100.5), 3.0), Some((0, ai)));
        // Drag out handles, then click again to make it a corner.
        s.execute("path.convertAnchor", &json!({"id": id.0, "anchor": ai, "to": [170, 90]})).unwrap();
        let a = s.doc().unwrap().doc.item(id).unwrap().path.subpaths[0].anchors[ai];
        assert_eq!(a.kind, AnchorKind::Smooth);
        assert!((a.h_out - Point::new(170.0, 90.0)).hypot() < 1e-9 && (a.h_in - Point::new(130.0, 110.0)).hypot() < 1e-9);
        assert_eq!(s.execute("path.convertAnchor", &json!({"id": id.0, "anchor": ai})).unwrap()["kind"], "corner");
        assert_eq!(s.execute("path.convertAnchor", &json!({"id": id.0, "anchor": 0})).unwrap()["kind"], "smooth");
        s.execute("path.deleteAnchor", &json!({"id": id.0, "anchor": ai})).unwrap();
        assert_eq!(count(&s), 4);
        // Deleting down to one point removes the object.
        for _ in 0..2 {
            s.execute("path.deleteAnchor", &json!({"id": id.0, "anchor": 0})).unwrap();
        }
        assert!(!s.doc().unwrap().doc.item(id).unwrap().path.is_closed(), "two points can't stay closed");
        let r = s.execute("path.deleteAnchor", &json!({"id": id.0, "anchor": 0})).unwrap();
        assert_eq!(r["deleted"], true);
        assert!(s.doc().unwrap().doc.item(id).is_none());
    }

    #[test]
    fn deleting_anchors_that_open_a_closed_path_unwraps_path_text() {
        for use_delete_points in [false, true] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let id = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap());
            s.execute("path.deleteAnchor", &json!({"id": id.0, "subpath": 0, "anchor": 3})).unwrap();
            s.execute("type.onPath", &json!({"id": id.0, "text": "Wrapped"})).unwrap();
            s.execute("type.pathOptions", &json!({"id": id.0, "start": 50.0, "end": 10.0})).unwrap();
            if use_delete_points {
                s.execute("path.deletePoints", &json!({"points": [[id.0, 0, 2]]})).unwrap();
            } else {
                s.execute("path.deleteAnchor", &json!({"id": id.0, "subpath": 0, "anchor": 2})).unwrap();
            }
            let d = &s.doc().unwrap().doc;
            let it = d.item(id).unwrap();
            assert!(!it.path.is_closed(), "two points open the path");
            let pt = it.text_frame().unwrap().options.path.as_ref().unwrap();
            assert_eq!(pt.end, None, "wrapped end bracket is cleared (use_delete_points={use_delete_points})");
            let warp = designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), pt.flip);
            assert!(warp.span(pt.start, pt.end) > 0.0, "now-open path retains positive span");
        }
    }
}
