//! Editing a text wrap's outline (Text Wrap panel › Contour Type › User-Modified Path). The anchor
//! commands (`path.moveAnchors`, `path.addAnchor`, `path.deleteAnchor`, `path.deletePoints`) take
//! `wrap: true` to act on it; `object.textWrapPath` reads it or sets it whole. The first edit
//! stores the outline the wrap resolves to, offsets included, as the wrap's custom boundary
//! (`TextWrap::path`) and edits that; choosing a contour type or another mode or changing the
//! offsets drops it, and deleting its last points turns the wrap off.

use designcraft_doc::{Document, ItemId, Selection, WrapMode};
use designcraft_geom::{Affine, PathData, SubPath};
use serde_json::{Value, json};

use super::object::{anchor_from, path_editable};
use super::{CommandSpec, bad, bool_or, cmd, has_doc};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "object.textWrapPath",
        "Text Wrap Outline",
        [],
        None,
        "{id, content?: bool (prefer the placed graphic's wrap; default the frame's, or the graphic's when only it wraps), path?: [{anchors: [{p, in?, out?}], closed?: bool}] (spread coords) | null} — without path, reports the outline the wrap follows → {custom: bool (a user-modified path), mode, subpaths: [{closed, anchors: [{p, in, out}]}]} (spread coords; anchor indices as the anchor commands with `wrap: true` take them); a path sets it as the wrap's user-modified outline; null drops it, so the wrap follows its contour type again",
        has_doc,
        text_wrap_path
    )]
}

/// The `wrap` parameter of the anchor commands: `Some(content)` when they act on the item's text
/// wrap outline (`content` prefers the placed graphic's wrap), None for the item's own path.
pub(super) fn wrap_param(p: &Value, cmd: &str) -> Result<Option<bool>> {
    match p.get("wrap") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(bool_or(p, "content", false))),
        Some(_) => Err(bad(cmd, "`wrap` must be a boolean")),
    }
}

/// The wrap of `id` the anchor commands edit (see [`designcraft_doc::Item::wrap_edit_target`]):
/// whether it is the placed graphic's, the transform from the item's parent space to the spread,
/// and the one from the wrap's space to the spread.
fn wrap_target(d: &Document, id: ItemId, content: bool, cmd: &str) -> Result<(bool, Affine, Affine)> {
    let loc = d.find(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
    let it = d.item_at(&loc).ok_or(designcraft_doc::DocError::NoItem(id))?;
    let target = it.wrap_edit_target(content).ok_or_else(|| bad(cmd, "the object has no text wrap"))?;
    let graphic = if target { it.graphic().map(|g| g.xf).unwrap_or_default() } else { Affine::IDENTITY };
    let parent = d.parent_xf(&loc);
    Ok((target, parent, parent * it.xf * graphic))
}

/// The wrap outline of `id` to edit, stored as its custom boundary on the first edit, with the
/// spread → outline transform. A bounding-box wrap whose outline is seeded from the object (it had
/// no stored boundary) becomes a contour wrap: it now follows a shape of its own. One that already
/// holds a boundary keeps its mode.
pub(super) fn wrap_path_mut<'a>(d: &'a mut Document, id: ItemId, content: bool, cmd: &str) -> Result<(&'a mut PathData, Affine)> {
    path_editable(d, id, cmd)?;
    let (target, parent, m) = wrap_target(d, id, content, cmd)?;
    let it = d.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
    let seed = match it.wrap_of(target).path {
        Some(_) => None,
        None => Some(designcraft_compose::wrap_edit_path(d, it, parent, target).ok_or_else(|| bad(cmd, "the text wrap has no outline to edit"))?),
    };
    let w = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?.wrap_of_mut(target);
    if let Some(p) = seed {
        w.path = Some(Box::new(p));
        if w.mode == WrapMode::BoundingBox {
            w.mode = WrapMode::Contour;
        }
    }
    // An edited outline is the user's, also when it came stored with a traced contour type.
    w.user_modified = true;
    let path = w.path.as_deref_mut().ok_or_else(|| bad(cmd, "the text wrap has no outline to edit"))?;
    Ok((path, m.inverse()))
}

/// After points of `id`'s wrap outline were deleted: an outline left with none turns the wrap
/// off, as there is nothing left for the text to go around.
pub(super) fn wrap_off_when_empty(d: &mut Document, id: ItemId, content: bool, sel: &mut Selection) {
    let same = super::anchors::selected_wrap_is_edited(d, id, content, sel.content);
    let Some(it) = d.item_mut(id) else { return };
    let Some(target) = it.wrap_edit_target(content) else { return };
    let w = it.wrap_of_mut(target);
    if w.path.as_ref().is_some_and(|p| p.subpaths.is_empty()) {
        w.mode = WrapMode::None;
        w.clear_path();
        if same {
            sel.wrap_anchors.retain(|a| a.0 != id);
        }
    }
}

/// The points of `points` (item, subpath, anchor) on the current outline of their item's text
/// wrap (the one [`designcraft_doc::Item::wrap_edit_target`] names for `content`), once each.
pub(super) fn live_wrap_anchors(
    d: &Document,
    points: impl IntoIterator<Item = (ItemId, usize, usize)>,
    content: bool,
) -> Vec<(ItemId, usize, usize)> {
    let mut out: Vec<(ItemId, usize, usize)> = Vec::new();
    let mut paths: Vec<(ItemId, Option<PathData>)> = Vec::new();
    for a in points {
        if !paths.iter().any(|(i, _)| *i == a.0) {
            let path = d.find(a.0).and_then(|loc| {
                let it = d.item_at(&loc)?;
                designcraft_compose::wrap_edit_path(d, it, d.parent_xf(&loc), it.wrap_edit_target(content)?)
            });
            paths.push((a.0, path));
        }
        let exists = paths
            .iter()
            .find(|(i, _)| *i == a.0)
            .and_then(|(_, p)| p.as_ref())
            .is_some_and(|p| p.subpaths.get(a.1).is_some_and(|sp| a.2 < sp.anchors.len()));
        if exists && !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// Errors unless every point and handle of `path` is finite.
pub(super) fn ensure_finite(path: &PathData, cmd: &str) -> Result<()> {
    let finite = path.subpaths.iter().flat_map(|sp| &sp.anchors).all(|a| [a.p, a.h_in, a.h_out].iter().all(|q| q.x.is_finite() && q.y.is_finite()));
    if finite { Ok(()) } else { Err(bad(cmd, "the outline's coordinates overflow in the wrap's space")) }
}

fn point_json(p: designcraft_geom::Point) -> Value {
    json!([p.x, p.y])
}

fn text_wrap_path(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.textWrapPath";
    let id = super::id_param(p, "id").ok_or_else(|| bad(ID, "missing id"))?;
    let content = bool_or(p, "content", false);
    match p.get("path") {
        None => {
            let d = &s.doc()?.doc;
            let (target, parent, m) = wrap_target(d, id, content, ID)?;
            let it = d.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
            let w = it.wrap_of(target);
            let path = designcraft_compose::wrap_edit_path(d, it, parent, target).unwrap_or_default();
            let subpaths: Vec<Value> = path
                .subpaths
                .iter()
                .map(|sp| {
                    let anchors: Vec<Value> = sp
                        .anchors
                        .iter()
                        .map(|a| json!({"p": point_json(m * a.p), "in": point_json(m * a.h_in), "out": point_json(m * a.h_out)}))
                        .collect();
                    json!({"closed": sp.closed, "anchors": anchors})
                })
                .collect();
            Ok(json!({"custom": w.user_modified, "mode": w.mode, "subpaths": subpaths}))
        }
        Some(Value::Null) => s.edit(|d, sel| {
            path_editable(d, id, ID)?;
            let (target, ..) = wrap_target(d, id, content, ID)?;
            let same = super::anchors::selected_wrap_is_edited(d, id, content, sel.content);
            d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?.wrap_of_mut(target).clear_path();
            if same {
                sel.wrap_anchors.retain(|a| a.0 != id);
            }
            Ok(json!({}))
        }),
        Some(Value::Array(list)) => {
            let mut subpaths = Vec::new();
            for sp in list {
                let anchors = sp.get("anchors").and_then(Value::as_array).ok_or_else(|| bad(ID, "each subpath has an `anchors` list"))?;
                let anchors: Option<Vec<_>> = anchors.iter().map(anchor_from).collect();
                let anchors = anchors.ok_or_else(|| bad(ID, "each anchor is {p: [x, y], in?, out?}"))?;
                if anchors.iter().any(|a| ![a.p, a.h_in, a.h_out].iter().all(|q| q.x.is_finite() && q.y.is_finite())) {
                    return Err(bad(ID, "anchor coordinates must be finite numbers"));
                }
                let closed = bool_or(sp, "closed", true);
                if anchors.len() < if closed { 3 } else { 2 } {
                    return Err(bad(ID, "a subpath needs two points, or three when closed"));
                }
                subpaths.push(SubPath::new(anchors, closed));
            }
            if subpaths.is_empty() {
                return Err(bad(ID, "the outline needs a subpath"));
            }
            s.edit(|d, sel| {
                path_editable(d, id, ID)?;
                let (target, _, m) = wrap_target(d, id, content, ID)?;
                let same = super::anchors::selected_wrap_is_edited(d, id, content, sel.content);
                let w = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?.wrap_of_mut(target);
                // The inverse of a tiny-scale parent is large: finite spread points can overflow in it.
                let path = PathData::new(subpaths).transformed(m.inverse());
                ensure_finite(&path, ID)?;
                w.path = Some(Box::new(path));
                w.user_modified = true;
                if w.mode == WrapMode::BoundingBox {
                    w.mode = WrapMode::Contour;
                }
                if same {
                    sel.wrap_anchors.retain(|a| a.0 != id);
                }
                Ok(json!({}))
            })
        }
        Some(_) => Err(bad(ID, "`path` is a list of subpaths or null")),
    }
}

#[cfg(test)]
mod tests {
    use designcraft_doc::{ItemId, WrapMode};
    use serde_json::{Value, json};

    use crate::Session;

    /// A text frame full of words with a rectangle over its right part, wrapped around its
    /// bounding box: the text keeps to the left of it.
    fn wrapped() -> (Session, u64, designcraft_doc::StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let t = s.execute("frame.create", &json!({"rect": [36, 36, 336, 336], "content": "text", "text": "word ".repeat(400)})).unwrap();
        let story = designcraft_doc::StoryId(t["story"].as_u64().unwrap());
        let id = s.execute("frame.create", &json!({"rect": [200, 36, 400, 336], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.textWrap", &json!({"ids": [id], "mode": "boundingBox"})).unwrap();
        (s, id, story)
    }

    fn outline(s: &mut Session, id: u64) -> Value {
        s.execute("object.textWrapPath", &json!({"id": id})).unwrap()
    }

    fn anchor_count(v: &Value) -> usize {
        v["subpaths"].as_array().unwrap().iter().map(|sp| sp["anchors"].as_array().unwrap().len()).sum()
    }

    /// The right end of the longest line.
    fn widest_line(s: &Session, story: designcraft_doc::StoryId) -> f64 {
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, story, &Default::default());
        cs.frames.iter().flat_map(|f| &f.lines).map(|l| l.x1).fold(f64::MIN, f64::max)
    }

    #[test]
    fn moving_wrap_outline_points_lets_the_text_in_and_makes_a_user_modified_path() {
        let (mut s, id, story) = wrapped();
        let before = widest_line(&s, story);
        let o = outline(&mut s, id);
        assert_eq!(o["custom"], false);
        // The outline's left side moves right: the lines get longer.
        let left: Vec<Value> = o["subpaths"][0]["anchors"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(_, a)| a["p"][0].as_f64().unwrap() < 300.0)
            .map(|(i, _)| json!([0, i]))
            .collect();
        assert_eq!(left.len(), 2);
        let frame_path = s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.clone();
        s.execute("path.moveAnchors", &json!({"id": id, "anchors": left, "dx": 60, "dy": 0, "wrap": true})).unwrap();
        assert!(widest_line(&s, story) > before + 30.0, "{before} → {}", widest_line(&s, story));
        let it = s.doc().unwrap().doc.item(ItemId(id)).unwrap().clone();
        assert_eq!(it.path, frame_path, "the frame keeps its own path");
        assert_eq!(outline(&mut s, id)["custom"], true);
        assert_eq!(it.wrap.mode, WrapMode::Contour, "it follows a shape of its own now");
        // One undo step takes the edit back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(outline(&mut s, id)["custom"], false);
        s.execute("edit.redo", &json!({})).unwrap();
        // Choosing a contour type rebuilds the outline from the object.
        s.execute("object.textWrap", &json!({"ids": [id], "contour": "graphicFrame"})).unwrap();
        assert_eq!(outline(&mut s, id)["custom"], false);
        assert!((widest_line(&s, story) - before).abs() < 1.0);
    }

    /// The spread bounds of the wrap outline `id` shows.
    fn shown_outline_bounds(s: &Session, id: u64) -> designcraft_geom::Rect {
        let d = &s.doc().unwrap().doc;
        let loc = d.find(ItemId(id)).unwrap();
        let rings = designcraft_compose::wrap_outline(d, d.item_at(&loc).unwrap(), d.parent_xf(&loc));
        let mut pts = rings.iter().flatten();
        let p0 = *pts.next().expect("an outline");
        pts.fold(designcraft_geom::Rect::from_points(p0, p0), |r, &p| r.union_pt(p))
    }

    #[test]
    fn the_first_edit_of_a_turned_and_scaled_wrap_keeps_the_outline_it_showed() {
        let (mut s, id, story) = wrapped();
        s.execute("object.textWrap", &json!({"ids": [id], "offset": [4, 8, 12, 16]})).unwrap();
        // Turned 30° and doubled about its centre: the bounding box wrap stays upright on the
        // spread, with its offsets in spread points.
        s.edit(|d, _| {
            let loc = d.find(ItemId(id)).unwrap();
            let it = d.item_mut_at(&loc).unwrap();
            let c = it.path.transformed(it.xf).bounds().unwrap().center().to_vec2();
            let turn = designcraft_geom::Affine::rotate(30f64.to_radians()) * designcraft_geom::Affine::scale(2.0);
            it.xf = designcraft_geom::Affine::translate(c) * turn * designcraft_geom::Affine::translate(-c) * it.xf;
            Ok(())
        })
        .unwrap();
        let before = shown_outline_bounds(&s, id);
        let lines = widest_line(&s, story);
        s.execute("path.moveAnchors", &json!({"id": id, "anchors": [[0, 0]], "dx": 0, "dy": 0, "wrap": true})).unwrap();
        assert_eq!(outline(&mut s, id)["custom"], true);
        let after = shown_outline_bounds(&s, id);
        let gap = [before.x0 - after.x0, before.y0 - after.y0, before.x1 - after.x1, before.y1 - after.y1];
        assert!(gap.iter().all(|g| g.abs() < 0.5), "{before:?} → {after:?}");
        assert!((widest_line(&s, story) - lines).abs() < 1.0);
    }

    #[test]
    fn wrap_outline_coordinates_that_overflow_under_a_tiny_scale_are_refused() {
        let (mut s, id, _) = wrapped();
        s.edit(|d, _| {
            let loc = d.find(ItemId(id)).unwrap();
            d.item_mut_at(&loc).unwrap().xf = designcraft_geom::Affine::scale(1e-4);
            Ok(())
        })
        .unwrap();
        let before = outline(&mut s, id);
        let huge = json!([{"closed": true, "anchors": [{"p": [1e308, 0]}, {"p": [1e308, 1]}, {"p": [0, 1]}]}]);
        assert!(s.execute("object.textWrapPath", &json!({"id": id, "path": huge})).is_err());
        assert_eq!(outline(&mut s, id), before);
        s.execute("path.moveAnchors", &json!({"id": id, "anchors": [[0, 0]], "dx": 0, "dy": 0, "wrap": true})).unwrap();
        assert!(s.execute("path.moveAnchors", &json!({"id": id, "anchors": [[0, 0]], "dx": 1e308, "dy": 0, "wrap": true})).is_err());
    }

    #[test]
    fn wrap_outline_points_are_added_and_deleted_without_touching_the_object() {
        let (mut s, id, _) = wrapped();
        s.execute("object.textWrap", &json!({"ids": [id], "offset": 6})).unwrap();
        let n = anchor_count(&outline(&mut s, id));
        // The outline's top edge runs 6 pt above the frame's.
        s.execute("path.addAnchor", &json!({"id": id, "at": [300, 30], "wrap": true})).unwrap();
        assert_eq!(anchor_count(&outline(&mut s, id)), n + 1);
        assert!(s.execute("path.addAnchor", &json!({"id": id, "at": [300, 36], "wrap": true})).is_err(), "on the frame, not the outline");
        s.execute("path.deleteAnchor", &json!({"id": id, "subpath": 0, "anchor": 0, "wrap": true})).unwrap();
        assert_eq!(anchor_count(&outline(&mut s, id)), n);
        // Selected outline points: Delete takes the points, not the object.
        s.execute("selection.set", &json!({"ids": [id], "wrapAnchors": [[id, 0, 0]]})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert_eq!(anchor_count(&outline(&mut s, id)), n - 1);
        let it = s.doc().unwrap().doc.item(ItemId(id)).cloned().expect("the object stays");
        assert_eq!(it.path.anchor_count(), 4);
    }

    #[test]
    fn deleting_every_wrap_outline_point_turns_the_wrap_off() {
        let (mut s, id, story) = wrapped();
        let before = widest_line(&s, story);
        let n = anchor_count(&outline(&mut s, id));
        let all: Vec<Value> = (0..n).map(|i| json!([id, 0, i])).collect();
        s.execute("selection.set", &json!({"ids": [id], "wrapAnchors": all})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        let w = s.doc().unwrap().doc.item(ItemId(id)).expect("the object stays").wrap.clone();
        assert_eq!((w.mode, w.path), (WrapMode::None, None));
        assert!(widest_line(&s, story) > before + 30.0, "the text runs under the object");
    }

    #[test]
    fn delete_after_the_wrap_changes_under_selected_outline_points_never_fails() {
        // New offsets rebuild the outline: Delete removes the object, not points of the new one.
        let (mut s, id, _) = wrapped();
        s.execute("path.moveAnchors", &json!({"id": id, "anchors": [[0, 0]], "dx": 10, "dy": 0, "wrap": true})).unwrap();
        s.execute("selection.set", &json!({"ids": [id], "wrapAnchors": [[id, 0, 0]]})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [id], "offset": 6})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.item(ItemId(id)).is_none(), "the object goes");
        s.execute("edit.undo", &json!({})).unwrap();
        // The wrap turned off: Delete removes the object.
        s.execute("selection.set", &json!({"ids": [id], "wrapAnchors": [[id, 0, 0]]})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [id], "mode": "none"})).unwrap();
        s.execute("edit.clear", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.item(ItemId(id)).is_none(), "the object goes");
    }
}
