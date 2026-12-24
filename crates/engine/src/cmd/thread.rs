//! Threading text frames: thread a frame after another (their stories merge), break a thread,
//! take a frame out of its thread. The Selection tool's loaded text cursor runs these.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use designcraft_doc::{
    AutoSize, ColumnsKind, Content, Document, Item, ItemId, ItemLoc, ParaFormat, Selection, Shape, SpreadRef, StoryId, TextDirection, TextFrame,
    WrapMode,
};
use designcraft_geom::{Affine, Rect, shapes};
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, cmd, has_doc, id_param, rect_param, spread_param, str_param};
use crate::{Result, Session};

/// Pages Shift-click autoflow may add before it gives up.
const AUTOFLOW_MAX_PAGES: usize = 2000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "text.thread",
            "Thread Text Frames",
            [],
            None,
            "{from?, to?, rect?: [x0,y0,x1,y1] (spread coords), spread?, autoflow?: bool} — threads frame `to` right after frame `from` (between `from` and the frame that followed it, if any). `to` is an empty frame or a text frame nothing threads into yet; its text joins the end of the story. Give `rect` in place of `from` or `to` to thread a new text frame made there on `spread`: `{from, rect}` adds it after `from`, `{rect, to}` in front of `to`. autoflow: then thread a frame per column on the pages that follow, adding pages at the end of the document until the story fits. Selects the frame that joined the thread. → {story, from, to, overset, pagesAdded}",
            has_doc,
            thread
        ),
        cmd!(
            "text.unthread",
            "Break Thread",
            [],
            None,
            "{frame?, side?: after|before} — breaks the thread after (or before) `frame` (default: the selected text frame). The frames from the break on stay threaded to each other but become empty; the text stays in the story, overset if the earlier frames can't hold it",
            has_doc,
            unthread
        ),
        cmd!(
            "text.removeFromThread",
            "Remove Frame from Thread",
            [],
            None,
            "{frame?} — takes `frame` (default: the selected text frame) out of its thread: the frames before and after it join up and keep the text, `frame` stays empty",
            has_doc,
            remove_from_thread
        ),
        cmd!(
            "object.splitColumns",
            "Split Text Frame into Columns",
            ["Object"],
            None,
            "{id? | ids?} — splits each multi-column text frame into threaded single-column text frames, one per column (default: the selected text frames, or the frames holding the text caret or selection) → {frames, created, skipped?}",
            can_split_columns,
            split_columns
        ),
    ]
}

/// `frame` param, or the first selected text frame.
fn frame_param(s: &Session, p: &Value, cmd: &str) -> Result<ItemId> {
    let st = s.doc()?;
    let id = id_param(p, "frame")
        .or_else(|| st.selection.items.iter().copied().find(|i| st.doc.item(*i).is_some_and(|it| it.is_text_frame())))
        .ok_or_else(|| bad(cmd, "no text frame given or selected"))?;
    if !st.doc.item(id).is_some_and(|it| it.is_text_frame()) {
        return Err(bad(cmd, format!("{id} is not a text frame")));
    }
    check_editable(&st.doc, id, cmd)?;
    Ok(id)
}

fn check_editable(d: &Document, id: ItemId, cmd: &str) -> Result<()> {
    let it = d.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
    if it.locked || d.layer(it.layer).is_some_and(|l| l.locked) {
        return Err(bad(cmd, format!("{id} is locked or on a locked layer")));
    }
    Ok(())
}

/// A rect param made safe for a frame: finite, ordered, at least half a point each way.
fn frame_rect(p: &Value) -> Result<Option<Rect>> {
    let Some(r) = rect_param(p, "rect") else { return Ok(None) };
    if ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) {
        return Err(bad("text.thread", "rect must be finite"));
    }
    let (x0, x1) = (r.x0.min(r.x1), r.x0.max(r.x1));
    let (y0, y1) = (r.y0.min(r.y1), r.y0.max(r.y1));
    Ok(Some(Rect::new(x0, y0, x1.max(x0 + 0.5), y1.max(y0 + 0.5))))
}

fn thread(s: &mut Session, p: &Value) -> Result<Value> {
    let (from, to, rect) = (id_param(p, "from"), id_param(p, "to"), frame_rect(p)?);
    let sr = spread_param(p, "text.thread")?;
    let autoflow = bool_or(p, "autoflow", false);
    let layer = s.doc()?.active_layer;
    s.edit(|d, sel| {
        let mut new_frame = || -> Result<ItemId> {
            let r = rect.ok_or_else(|| bad("text.thread", "give two of from, to and rect"))?;
            if d.layer(layer).is_none_or(|l| l.locked || !l.visible) {
                return Err(bad("text.thread", "the active layer is locked or hidden"));
            }
            let para = ParaFormat { style: d.styles.default_paragraph.clone(), ..Default::default() };
            Ok(d.add_text_frame(sr, r, layer, "", para)?.0)
        };
        let (from, to, joined) = match (from, to) {
            (Some(f), Some(t)) if rect.is_none() => (f, t, t),
            (Some(f), None) => {
                let t = new_frame()?;
                (f, t, t)
            }
            (None, Some(t)) => {
                let f = new_frame()?;
                (f, t, f)
            }
            _ => return Err(bad("text.thread", "give two of from, to and rect")),
        };
        d.check_thread(from, to)?;
        d.thread_keeping_story(from, to)?;
        let sid = d.item(from).and_then(|i| i.text_frame()).map(|t| t.story).ok_or_else(|| bad("text.thread", "threading lost the story"))?;
        let pages = if autoflow { super::place_text_autoflow(d, sid, AUTOFLOW_MAX_PAGES, "text.thread", false)? } else { 0 };
        *sel = Selection::items(vec![joined]);
        Ok(json!({"story": sid.0, "from": from.0, "to": to.0, "overset": overset(d, sid), "pagesAdded": pages}))
    })
}

fn overset(d: &Document, sid: StoryId) -> bool {
    designcraft_compose::compose_story(d, sid, &Default::default()).overset_at.is_some()
}

fn unthread(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "text.unthread";
    let frame = frame_param(s, p, CMD)?;
    let d0 = &s.doc()?.doc;
    let at = match str_param(p, "side").unwrap_or("after") {
        "after" => d0.next_frame(frame).map(|_| frame).ok_or_else(|| bad(CMD, format!("no frame follows {frame} in its thread")))?,
        "before" => d0.prev_frame(frame).ok_or_else(|| bad(CMD, format!("no frame comes before {frame} in its thread")))?,
        other => return Err(bad(CMD, format!("unknown side `{other}` (after, before)"))),
    };
    check_editable(d0, at, CMD)?;
    if let Some(next) = d0.next_frame(at) {
        check_editable(d0, next, CMD)?;
    }
    s.edit(|d, _| {
        d.unthread_after(at)?;
        let sid = d.item(at).and_then(|i| i.text_frame()).map(|t| t.story).ok_or_else(|| bad(CMD, "no story"))?;
        Ok(json!({"story": sid.0, "overset": overset(d, sid)}))
    })
}

fn remove_from_thread(s: &mut Session, p: &Value) -> Result<Value> {
    let frame = frame_param(s, p, "text.removeFromThread")?;
    let d = &s.doc()?.doc;
    for neighbour in [d.prev_frame(frame), d.next_frame(frame)].into_iter().flatten() {
        check_editable(d, neighbour, "text.removeFromThread")?;
    }
    s.edit(|d, _| {
        d.remove_from_thread(frame)?;
        Ok(json!({}))
    })
}

const CANT_SPLIT_COLUMNS_SELECTION: &str = "select a multi-column text frame";

fn can_split_columns(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    let st = s.doc().map_err(|e| e.to_string())?;
    let ids = super::text_frame_options_frames(s);
    if ids.is_empty() {
        return Err(super::NOTHING_SELECTED.into());
    }
    plan_split_targets(&st.doc, &ids).map(|_| ()).map_err(|rej| match rej {
        SplitRejection::Refuse(msg) => msg,
        SplitRejection::Skip(_) => CANT_SPLIT_COLUMNS_SELECTION.into(),
    })
}

/// Checks `object.splitColumns` enablement and plans explicit `id`/`ids` targets so invalid
/// named targets fail before `Session::execute` settles an open tool gesture, and selection
/// refusals never block valid named targets.
pub(crate) fn check_split_columns(s: &Session, p: &Value) -> Result<()> {
    const ID: &str = "object.splitColumns";
    has_doc(s).map_err(|e| crate::EngineError::Disabled(ID.into(), e))?;
    if p.get("ids").is_none() && p.get("id").is_none() {
        return can_split_columns(s).map_err(|e| crate::EngineError::Disabled(ID.into(), e));
    }
    let (raw_ids, _) = parse_split_targets(s, p)?;
    if raw_ids.is_empty() {
        return Err(bad(ID, super::NOTHING_SELECTED));
    }
    let st = s.doc()?;
    plan_split_targets(&st.doc, &raw_ids).map(|_| ()).map_err(|rej| bad(ID, rej.into_message()))
}

fn parse_split_targets(s: &Session, p: &Value) -> Result<(Vec<ItemId>, bool)> {
    const ID: &str = "object.splitColumns";
    Ok(match (p.get("ids"), p.get("id")) {
        (Some(v), _) => (
            v.as_array()
                .and_then(|a| a.iter().map(|x| x.as_u64().map(ItemId)).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad(ID, format!("ids must be a list of object ids, not {v}")))?,
            false,
        ),
        (None, Some(v)) => (vec![v.as_u64().map(ItemId).ok_or_else(|| bad(ID, format!("id must be an object id, not {v}")))?], false),
        (None, None) => (super::text_frame_options_frames(s), true),
    })
}

/// Reason a candidate item was not split: `Skip` for items that aren't multi-column text frames
/// (ignored when mixed with splittable frames in a selection), `Refuse` for multi-column frames
/// that cannot be edited or split.
enum SplitRejection {
    Skip(String),
    Refuse(String),
}

impl SplitRejection {
    fn into_message(self) -> String {
        match self {
            Self::Skip(msg) | Self::Refuse(msg) => msg,
        }
    }
}

type SplitPlan = (Vec<(ItemId, Vec<Rect>)>, Vec<(ItemId, String)>);

/// Plans a split for every unique id in `ids`. Any `Refuse` fails the whole call; `Skip` items are
/// tolerated and returned alongside the plans unless nothing is left to split.
fn plan_split_targets(d: &Document, ids: &[ItemId]) -> std::result::Result<SplitPlan, SplitRejection> {
    let mut seen = HashSet::new();
    let mut plans: Vec<(ItemId, Vec<Rect>)> = Vec::new();
    let mut skipped: Vec<(ItemId, String)> = Vec::new();
    for &id in ids {
        if !seen.insert(id) {
            continue;
        }
        match plan_split_frame(d, id) {
            Ok(rects) => plans.push((id, rects)),
            Err(SplitRejection::Refuse(msg)) => return Err(SplitRejection::Refuse(msg)),
            Err(SplitRejection::Skip(msg)) => skipped.push((id, msg)),
        }
    }
    if plans.is_empty() {
        return Err(SplitRejection::Skip(skipped.into_iter().next().map(|(_, msg)| msg).unwrap_or_else(|| CANT_SPLIT_COLUMNS_SELECTION.into())));
    }
    check_split_page_ownership(d, &plans).map_err(SplitRejection::Refuse)?;
    Ok((plans, skipped))
}

/// Refuses splits that would move a parent item or local override (or the top-level ancestor group
/// that carries its page ownership) onto another page of a multi-page spread.
fn check_split_page_ownership(d: &Document, plans: &[(ItemId, Vec<Rect>)]) -> std::result::Result<(), String> {
    let planned_rects: HashMap<ItemId, &[Rect]> = plans.iter().map(|(id, rects)| (*id, rects.as_slice())).collect();
    let mut checked_groups: HashSet<(SpreadRef, usize)> = HashSet::new();
    for (id, rects) in plans {
        let Some(loc) = d.find(*id) else { continue };
        let Some(sp) = d.spread(loc.spread) else { continue };
        if sp.pages.len() <= 1 {
            continue;
        }
        let Some(&top_idx) = loc.path.first() else { continue };
        let Some(top) = sp.items.get(top_idx) else { continue };
        let is_parent = matches!(loc.spread, SpreadRef::Parent(_));
        if !is_parent && top.overrides.is_none() {
            continue;
        }
        let orig_page = sp.page_at_x(top.bounds().center().x);
        if loc.path.len() == 1 {
            if rects.iter().any(|&r| sp.page_at_x(top.xf.transform_rect_bbox(r).center().x) != orig_page) {
                return Err(if is_parent {
                    format!("cannot split parent frame {id} across facing parent pages")
                } else {
                    format!("cannot split overridden frame {id} across facing pages")
                });
            }
        } else if checked_groups.insert((loc.spread, top_idx)) {
            let after_bounds = group_bounds_after_splits(top, &planned_rects).unwrap_or(Rect::ZERO);
            if sp.page_at_x(after_bounds.center().x) != orig_page {
                return Err(if is_parent {
                    format!("cannot split text frame {id} because its parent group would move to another page")
                } else {
                    format!("cannot split text frame {id} because its overridden group would move to another page")
                });
            }
        }
    }
    Ok(())
}

/// Spread-space bounding box of `top` after replacing any planned leaf frames inside it with their
/// split column rects. Mirrors [`Item::bounds_under`] without cloning the group.
fn group_bounds_after_splits(top: &Item, plans: &HashMap<ItemId, &[Rect]>) -> Option<Rect> {
    let mut stack: Vec<(&Item, Affine)> = vec![(top, Affine::IDENTITY)];
    let mut acc: Option<Rect> = None;
    while let Some((it, outer)) = stack.pop() {
        let xf = outer * it.xf;
        if it.is_group() {
            stack.extend(it.children().iter().map(|c| (c.as_ref(), xf)));
        } else if let Some(rects) = plans.get(&it.id) {
            for &r in *rects {
                let b = xf.transform_rect_bbox(r);
                acc = Some(acc.map_or(b, |have| have.union(b)));
            }
        } else if let Some(b) = it.path.transformed(xf).bounds() {
            acc = Some(acc.map_or(b, |have| have.union(b)));
        }
    }
    acc
}

/// Validates `id` and computes its single-column inner-space rects in reading (thread) order.
fn plan_split_frame(d: &Document, id: ItemId) -> std::result::Result<Vec<Rect>, SplitRejection> {
    let Some(loc) = d.find(id) else {
        return match d.anchored_item(id) {
            Some(it) if it.text_frame().is_some_and(|tf| tf.options.path.is_none() && tf.options.columns > 1) => {
                Err(SplitRejection::Refuse(format!("cannot split anchored text frame {id}")))
            }
            Some(_) => Err(SplitRejection::Skip(format!("cannot split anchored object {id}"))),
            None => Err(SplitRejection::Refuse(format!("no object with id {id}"))),
        };
    };
    let Some(item) = d.item_at(&loc) else {
        return Err(SplitRejection::Refuse(format!("no object with id {id}")));
    };
    let Some(tf) = item.text_frame() else {
        return Err(SplitRejection::Skip(format!("{id} is not a text frame")));
    };
    if tf.options.path.is_some() {
        return Err(SplitRejection::Skip(format!("cannot split type on a path ({id})")));
    }
    let n = tf.options.columns.clamp(1, designcraft_doc::page::MAX_COLUMNS);
    if n < 2 {
        return Err(SplitRejection::Skip(format!("frame {id} has only 1 column")));
    }
    if item.shape != Shape::Rectangle || designcraft_compose::FrameOutline::of_item(item, 0.0).is_some() {
        return Err(SplitRejection::Refuse(format!("cannot split a non-rectangular text frame ({id})")));
    }
    if tf.options.auto_size != AutoSize::Off {
        return Err(SplitRejection::Refuse(format!("cannot split an auto-sizing text frame ({id})")));
    }
    let mut parent_xf = Affine::IDENTITY;
    let mut top_layer = item.layer;
    if let Some(sp) = d.spread(loc.spread) {
        let Some(mut cur) = sp.items.get(loc.path[0]) else {
            return Err(SplitRejection::Refuse(format!("no object with id {id}")));
        };
        top_layer = cur.layer;
        for (depth, &child_idx) in loc.path[1..].iter().enumerate() {
            if cur.locked || d.layer(cur.layer).is_some_and(|l| l.locked) {
                return Err(SplitRejection::Refuse(format!("{id} is inside a locked group or on a locked layer")));
            }
            if depth + 2 == loc.path.len() {
                // Object states keep one child per state name; inserting sibling frames would corrupt them.
                if !cur.states.is_empty() {
                    return Err(SplitRejection::Refuse(format!("cannot split a text frame that is an object state ({id})")));
                }
                // Flex layout containers arrange their direct children automatically, overriding column placement.
                if cur.flex.is_some() {
                    return Err(SplitRejection::Refuse(format!("cannot split a text frame inside a flex layout ({id})")));
                }
            }
            parent_xf *= cur.xf;
            let Some(next) = cur.children().get(child_idx) else {
                return Err(SplitRejection::Refuse(format!("no object with id {id}")));
            };
            cur = next;
        }
    }
    if item.locked || d.layer(item.layer).is_some_and(|l| l.locked) {
        return Err(SplitRejection::Refuse(format!("{id} is locked or on a locked layer")));
    }
    if !item.geometry_is_finite() {
        return Err(SplitRejection::Refuse(format!("frame {id} has non-finite geometry")));
    }
    if !d.story(tf.story).is_some_and(|st| st.frames.contains(&id)) {
        return Err(SplitRejection::Refuse(format!("frame {id} is missing from its story")));
    }
    let (rects, cols) = split_column_rects(d, item, tf).map_err(SplitRejection::Refuse)?;
    if let Some(sp) = d.spread(loc.spread) {
        // A frame never wraps its own text; refuse a split whose sibling frames would wrap each other.
        if !tf.options.ignore_wrap && siblings_wrap_each_other(d, sp, top_layer, parent_xf, item, &rects, &cols) {
            return Err(SplitRejection::Refuse(format!("cannot split text frame {id} because its text wrap would overlap its split columns")));
        }
    }
    Ok(rects)
}

/// Whether splitting `item` into `rects` (with text areas `cols`) would cause any split sibling's
/// text wrap to exclude another sibling's text area.
fn siblings_wrap_each_other(
    d: &Document,
    sp: &designcraft_doc::Spread,
    top_layer: designcraft_doc::LayerId,
    parent_xf: Affine,
    item: &Item,
    rects: &[Rect],
    cols: &[Rect],
) -> bool {
    if item.hidden || item.wrap.mode == WrapMode::None || d.layer(top_layer).is_some_and(|l| !l.wraps_text()) {
        return false;
    }
    let full_xf = parent_xf * item.xf;
    let inv = full_xf.inverse();
    if !inv.as_coeffs().iter().all(|v| v.is_finite()) {
        return false;
    }
    let left_page = |x: f64| sp.page_at_x(x).and_then(|pi| sp.pages.get(pi)).is_some_and(|p| p.side == designcraft_doc::PageSide::Left);
    let mut probe = item.clone();
    probe.wrap.clear_path();
    for (i, &frame_rect) in rects.iter().enumerate() {
        probe.path = shapes::rectangle(frame_rect);
        let left = left_page(parent_xf.transform_rect_bbox(probe.bounds()).center().x);
        let ex = designcraft_compose::exclusion(d, &probe, full_xf, inv, left);
        if ex.mode == WrapMode::None || !ex.rect.is_finite() {
            continue;
        }
        let r = ex.rect;
        if cols.iter().enumerate().any(|(j, a)| j != i && r.x0 < a.x1 && r.x1 > a.x0 && r.y0 < a.y1 && r.y1 > a.y0) {
            return true;
        }
    }
    false
}

/// Inner-space `(frame_rects, column_text_areas)` for each column of `item` in reading (thread)
/// order: left to right for horizontal LTR, right to left for horizontal RTL, top to bottom for
/// vertical stories. Each column is computed over `item.text_area()` (as composition does) and
/// grown back by the frame's inset and inside stroke so every split frame's text area matches its
/// original column.
fn split_column_rects(d: &Document, item: &Item, tf: &TextFrame) -> std::result::Result<(Vec<Rect>, Vec<Rect>), String> {
    let n = tf.options.columns.clamp(1, designcraft_doc::page::MAX_COLUMNS);
    if !tf.options.inset.iter().all(|v| v.is_finite()) {
        return Err(format!("frame {} has non-finite inset", item.id));
    }
    let a = item.text_area();
    if ![a.x0, a.y0, a.x1, a.y1].iter().all(|v| v.is_finite()) {
        return Err(format!("frame {} has non-finite bounds", item.id));
    }
    let gutter = if tf.options.gutter.is_finite() && tf.options.gutter >= 0.0 { tf.options.gutter } else { 0.0 };
    let fixed_width = tf.options.columns_kind == ColumnsKind::FixedWidth && tf.options.column_width.is_finite() && tf.options.column_width > 0.0;
    let vertical = d.frame_vertical(item);
    let mut cols = if vertical {
        let h = if fixed_width { tf.options.column_width } else { (a.height() - gutter * f64::from(n - 1)) / f64::from(n) };
        if !h.is_finite() || h <= 0.0 || a.width() <= 0.0 {
            return Err(format!("frame {} is too short to split its columns", item.id));
        }
        (0..n as usize)
            .map(|i| {
                let y0 = a.y0 + i as f64 * (h + gutter);
                Rect::new(a.x0, y0, a.x1, y0 + h)
            })
            .collect::<Vec<_>>()
    } else if fixed_width {
        let w = tf.options.column_width;
        if !w.is_finite() || w <= 0.0 || a.height() <= 0.0 {
            return Err(format!("frame {} is too narrow to split its columns", item.id));
        }
        (0..n as usize)
            .map(|i| {
                let x0 = a.x0 + i as f64 * (w + gutter);
                Rect::new(x0, a.y0, x0 + w, a.y1)
            })
            .collect::<Vec<_>>()
    } else {
        let w = (a.width() - gutter * f64::from(n - 1)) / f64::from(n);
        if !w.is_finite() || w <= 0.0 || a.height() <= 0.0 {
            return Err(format!("frame {} is too narrow to split its columns", item.id));
        }
        designcraft_doc::page::column_rects(a, n, gutter)
    };
    if !vertical && d.story(tf.story).is_some_and(|st| st.direction == TextDirection::RightToLeft) {
        cols.reverse();
    }
    let stroke_in = item.stroke_inside();
    let [top, left, bottom, right] = tf.options.inset.map(|v| v + stroke_in);
    let rects: Vec<Rect> = cols.iter().map(|c| Rect::new(c.x0 - left, c.y0 - top, c.x1 + right, c.y1 + bottom)).collect();
    if rects.iter().any(|c| ![c.x0, c.y0, c.x1, c.y1].iter().all(|v| v.is_finite()) || c.width() <= 0.0 || c.height() <= 0.0) {
        return Err(format!("frame {} cannot be split into valid column rects", item.id));
    }
    Ok((rects, cols))
}

fn split_columns(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.splitColumns";
    let (raw_ids, from_selection) = parse_split_targets(s, p)?;
    if raw_ids.is_empty() {
        return Err(bad(ID, super::NOTHING_SELECTED));
    }
    let (plans, skipped) = {
        let st = s.doc()?;
        plan_split_targets(&st.doc, &raw_ids).map_err(|rej| bad(ID, rej.into_message()))?
    };
    let (result, touched_primary) = s.edit(|d, sel| {
        let mut all_frames: Vec<ItemId> = Vec::new();
        let mut created: Vec<ItemId> = Vec::new();
        let mut expanded: HashMap<ItemId, Vec<ItemId>> = HashMap::new();
        let mut touched_primary = false;
        for (fid, rects) in &plans {
            // Re-locate on each step because earlier splits on the same spread/group shift sibling indices.
            let loc = d.find(*fid).ok_or(designcraft_doc::DocError::NoItem(*fid))?;
            let orig = d.item_at(&loc).ok_or(designcraft_doc::DocError::NoItem(*fid))?.clone();
            let orig_tf = orig.text_frame().ok_or(designcraft_doc::DocError::NoItem(*fid))?;
            let story_id = orig_tf.story;
            touched_primary |= d.settings.primary_story == Some(story_id);
            let mut single_opts = orig_tf.options.clone();
            single_opts.columns = 1;
            single_opts.columns_kind = ColumnsKind::FixedNumber;
            let (&first_rect, rest_rects) = rects.split_first().ok_or_else(|| bad(ID, "no columns to split"))?;
            let new_ids: Vec<ItemId> = (0..rest_rects.len()).map(|_| ItemId(d.alloc())).collect();
            {
                let it = d.item_mut_at(&loc).ok_or(designcraft_doc::DocError::NoItem(*fid))?;
                it.shape = Shape::Rectangle;
                it.path = shapes::rectangle(first_rect);
                it.wrap.clear_path();
                if let Some(tf) = it.text_frame_mut() {
                    tf.options = single_opts.clone();
                }
            }
            let new_items: Vec<Item> = new_ids
                .iter()
                .zip(rest_rects)
                .map(|(&new_id, &rect)| {
                    let mut copy = orig.clone();
                    copy.id = new_id;
                    copy.shape = Shape::Rectangle;
                    copy.path = shapes::rectangle(rect);
                    copy.wrap.clear_path();
                    copy.live_caption = None;
                    copy.form_field = None;
                    copy.button = None;
                    copy.media = None;
                    copy.flex = None;
                    copy.states.clear();
                    copy.active_state = 0;
                    copy.content = Content::Text(TextFrame { story: story_id, options: single_opts.clone() });
                    copy
                })
                .collect();
            if loc.path.len() == 1 {
                let insert_at = loc.path[0] + 1;
                for (k, item) in new_items.into_iter().enumerate() {
                    d.insert_item(loc.spread, item, Some(insert_at + k))?;
                }
                // Any document or parent page that already overrode this parent frame must also hide
                // its new sibling columns so they don't appear behind the page's overridden copy.
                if matches!(loc.spread, SpreadRef::Parent(_)) {
                    for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                        if sp.pages.iter().all(|pg| !pg.overridden.contains(fid)) {
                            continue;
                        }
                        for pg in &mut Arc::make_mut(sp).pages {
                            if pg.overridden.contains(fid) {
                                pg.overridden.extend(new_ids.iter().copied());
                            }
                        }
                    }
                }
            } else {
                let parent_loc = ItemLoc { spread: loc.spread, path: loc.path[..loc.path.len() - 1].to_vec() };
                let insert_at = loc.path.last().copied().ok_or(designcraft_doc::DocError::NoItem(*fid))? + 1;
                let parent = d.item_mut_at(&parent_loc).ok_or(designcraft_doc::DocError::NoItem(*fid))?;
                let kids = parent.children_mut().ok_or(designcraft_doc::DocError::NoItem(*fid))?;
                for (k, item) in new_items.into_iter().enumerate() {
                    let idx = (insert_at + k).min(kids.len());
                    kids.insert(idx, Arc::new(item));
                }
            }
            {
                let st = d.story_mut(story_id).ok_or(designcraft_doc::DocError::NoStory(story_id))?;
                let pos = st.frames.iter().position(|f| *f == *fid).ok_or(designcraft_doc::DocError::NoItem(*fid))?;
                for (k, &nid) in new_ids.iter().enumerate() {
                    st.frames.insert(pos + 1 + k, nid);
                }
                st.rev = st.rev.wrapping_add(1);
            }
            let mut group = Vec::with_capacity(1 + new_ids.len());
            group.push(*fid);
            group.extend_from_slice(&new_ids);
            all_frames.extend_from_slice(&group);
            created.extend_from_slice(&new_ids);
            expanded.insert(*fid, group);
        }
        if from_selection {
            if !(sel.text.is_some() && sel.items.is_empty()) {
                let mut next_items = Vec::with_capacity(sel.items.len() + created.len());
                for id in &sel.items {
                    if let Some(group) = expanded.get(id) {
                        next_items.extend_from_slice(group);
                    } else {
                        next_items.push(*id);
                    }
                }
                *sel = Selection::items(next_items);
            }
        } else {
            *sel = Selection::items(all_frames.clone());
        }
        let mut out = json!({
            "frames": all_frames.iter().map(|id| id.0).collect::<Vec<_>>(),
            "created": created.iter().map(|id| id.0).collect::<Vec<_>>(),
        });
        if !skipped.is_empty() {
            out["skipped"] = json!(skipped.iter().map(|(id, reason)| json!({"id": id.0, "reason": reason})).collect::<Vec<_>>());
        }
        Ok((out, touched_primary))
    })?;
    // Keep Smart Text Reflow from pruning an empty trailing page whose primary frame was just split.
    if touched_primary && let Ok(st) = s.doc_mut() {
        let held = st.doc.clone();
        st.reflow_holds.push(held);
        if st.reflow_holds.len() > st.history.limit.max(1) {
            st.reflow_holds.remove(0);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        s
    }

    fn text_frame(s: &mut Session, rect: [f64; 4], text: &str) -> (u64, u64) {
        let r = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text, "caret": false})).unwrap();
        (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap())
    }

    fn story(s: &mut Session, frame: u64) -> serde_json::Value {
        s.execute("story.get", &json!({"frame": frame})).unwrap()
    }

    fn frames(s: &mut Session, frame: u64) -> Vec<u64> {
        story(s, frame)["frames"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect()
    }

    const LONG: &str = "Threaded text keeps flowing from one frame into the next one. ";

    #[test]
    fn thread_into_an_empty_frame_and_undo() {
        let mut s = session();
        let (a, sid) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], &LONG.repeat(10));
        let b = s.execute("frame.create", &json!({"rect": [72, 300, 200, 400], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        assert!(!story(&mut s, a)["overset"].is_null(), "the first frame is overset");
        let r = s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        assert_eq!(r["story"].as_u64(), Some(sid));
        assert_eq!(frames(&mut s, a), [a, b]);
        let d = &s.doc().unwrap().doc;
        assert!(d.item(designcraft_doc::ItemId(b)).unwrap().is_text_frame());
        assert_eq!(s.doc().unwrap().selection.items, [designcraft_doc::ItemId(b)]);
        // The text now reaches the second frame.
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, designcraft_doc::StoryId(sid), &Default::default());
        assert!(cs.frames.iter().any(|f| f.frame.0 == b && !f.range.is_empty()), "text flows into the new frame");
        s.doc().unwrap().doc.check().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(frames(&mut s, a), [a]);
        assert!(!s.doc().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().is_text_frame());
    }

    #[test]
    fn thread_into_a_text_frame_merges_its_story() {
        let mut s = session();
        let (a, sa) = text_frame(&mut s, [72.0, 72.0, 200.0, 200.0], "First");
        let (b, sb) = text_frame(&mut s, [72.0, 300.0, 200.0, 400.0], "Second");
        s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        let st = story(&mut s, b);
        assert_eq!(st["id"].as_u64(), Some(sa));
        assert_eq!(st["text"], "First\nSecond");
        assert!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sb)).is_none());
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn thread_into_the_middle_of_a_thread() {
        let mut s = session();
        let (a, _) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], &LONG.repeat(8));
        let (c, _) = text_frame(&mut s, [72.0, 500.0, 200.0, 600.0], "");
        s.execute("text.thread", &json!({"from": a, "to": c})).unwrap();
        let (b, _) = text_frame(&mut s, [72.0, 300.0, 200.0, 400.0], "");
        s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        assert_eq!(frames(&mut s, a), [a, b, c]);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn bad_threads_are_errors_and_change_nothing() {
        let mut s = session();
        let (a, _) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], "a");
        let (b, _) = text_frame(&mut s, [72.0, 300.0, 200.0, 400.0], "b");
        let (x, _) = text_frame(&mut s, [300.0, 72.0, 400.0, 120.0], "x");
        let (y, _) = text_frame(&mut s, [300.0, 300.0, 400.0, 400.0], "y");
        let g = s.execute("line.create", &json!({"a": [300, 500], "b": [400, 600]})).unwrap()["id"].as_u64().unwrap();
        let group = {
            let p = s.execute("frame.create", &json!({"rect": [500, 500, 550, 550], "content": "unassigned"})).unwrap()["id"].clone();
            let q = s.execute("frame.create", &json!({"rect": [560, 500, 600, 550], "content": "unassigned"})).unwrap()["id"].clone();
            s.execute("selection.set", &json!({"ids": [p, q]})).unwrap();
            s.execute("object.group", &json!({})).unwrap();
            s.doc().unwrap().selection.items[0].0
        };
        s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        s.execute("text.thread", &json!({"from": x, "to": y})).unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        let doc = s.doc().unwrap().doc.clone();
        for p in [
            json!({"from": a, "to": a}),
            json!({"from": a, "to": g}),
            json!({"from": g, "to": a}),
            json!({"from": a, "to": group}),
            // Earlier in the same thread.
            json!({"from": b, "to": a}),
            // Text already flows into y from x.
            json!({"from": a, "to": y}),
            json!({"from": a, "to": 999_999}),
            json!({"from": a}),
            json!({"from": a, "to": b, "rect": [0, 0, 10, 10]}),
            json!({"rect": [0, 0, 10, 10]}),
            json!({"from": a, "rect": [0, 0, 10, 10], "spread": 99}),
            json!({"from": "a", "to": [1]}),
            json!([1, 2]),
        ] {
            assert!(s.execute("text.thread", &p).is_err(), "{p}");
        }
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        assert_eq!(*s.doc().unwrap().doc, *doc);
    }

    #[test]
    fn locked_frames_and_layers_refuse_threads() {
        let mut s = session();
        let (a, _) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], &LONG.repeat(8));
        let (b, _) = text_frame(&mut s, [72.0, 300.0, 200.0, 400.0], "");
        let layer = s.doc().unwrap().active_layer.0;
        let undo = s.doc().unwrap().history.undo.len();
        s.execute("object.lock", &json!({"ids": [b]})).unwrap();
        assert!(s.execute("text.thread", &json!({"from": a, "to": b})).is_err(), "locked frame");
        assert!(s.execute("text.thread", &json!({"from": b, "to": a})).is_err(), "locked frame");
        s.execute("edit.undo", &json!({})).unwrap();
        for (set, rect) in [(json!({"locked": true}), false), (json!({"locked": true}), true), (json!({"visible": false}), true)] {
            let mut p = json!({"id": layer});
            p.as_object_mut().unwrap().extend(set.as_object().unwrap().clone());
            s.execute("layer.set", &p).unwrap();
            let t = if rect { json!({"from": a, "rect": [300, 300, 400, 400]}) } else { json!({"from": a, "to": b}) };
            assert!(s.execute("text.thread", &t).is_err(), "{p} {t}");
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        assert_eq!(frames(&mut s, a), [a]);
    }

    #[test]
    fn thread_a_new_frame_after_or_in_front() {
        let mut s = session();
        let (a, sa) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], &LONG.repeat(8));
        let r = s.execute("text.thread", &json!({"from": a, "rect": [72, 300, 200, 400]})).unwrap();
        let n = r["to"].as_u64().unwrap();
        assert_eq!(frames(&mut s, a), [a, n]);
        assert_eq!(s.doc().unwrap().selection.items, [designcraft_doc::ItemId(n)]);
        let b = s.doc().unwrap().doc.item(designcraft_doc::ItemId(n)).unwrap().bounds();
        assert_eq!(b, Rect::new(72.0, 300.0, 200.0, 400.0));
        // In front of the first frame: the story keeps its id and text.
        let r = s.execute("text.thread", &json!({"rect": [300, 72, 400, 120], "to": a})).unwrap();
        let m = r["from"].as_u64().unwrap();
        assert_eq!(r["story"].as_u64(), Some(sa));
        assert_eq!(frames(&mut s, a), [m, a, n]);
        assert_eq!(story(&mut s, a)["text"], LONG.repeat(8));
        s.doc().unwrap().doc.check().unwrap();
        // One undo step each.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(frames(&mut s, a), [a, n]);
    }

    use designcraft_geom::Rect;

    #[test]
    fn thread_with_autoflow_adds_pages_until_the_text_fits() {
        let mut s = session();
        let (a, _) = text_frame(&mut s, [72.0, 72.0, 300.0, 200.0], &LONG.repeat(300));
        let r = s.execute("text.thread", &json!({"from": a, "rect": [72, 300, 300, 700], "autoflow": true})).unwrap();
        assert_eq!(r["overset"], false);
        assert!(r["pagesAdded"].as_u64().unwrap() >= 1, "{r}");
        assert!(frames(&mut s, a).len() >= 3);
        s.doc().unwrap().doc.check().unwrap();
        // One undo removes the frames and the pages.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(frames(&mut s, a), [a]);
        assert_eq!(s.doc().unwrap().doc.page_count(), 2);
    }

    #[test]
    fn autoflow_from_a_parent_frame_is_an_error() {
        let mut s = session();
        let parent = json!({"kind": "parent", "index": 0});
        let r = s.execute(
            "frame.create",
            &json!({"rect": [72, 72, 300, 200], "content": "text", "text": LONG.repeat(300), "caret": false, "spread": parent}),
        );
        let a = r.unwrap()["id"].as_u64().unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        let doc = s.doc().unwrap().doc.clone();
        let e = s.execute("text.thread", &json!({"from": a, "rect": [72, 300, 300, 700], "spread": parent, "autoflow": true})).unwrap_err();
        assert!(e.to_string().contains("text.thread"), "{e}");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        assert_eq!(*s.doc().unwrap().doc, *doc);
        assert_eq!(s.doc().unwrap().doc.page_count(), 2);
    }

    #[test]
    fn unthread_after_and_before() {
        let mut s = session();
        let text = LONG.repeat(12);
        let (a, sa) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], &text);
        let (b, _) = text_frame(&mut s, [72.0, 200.0, 200.0, 250.0], "");
        let (c, _) = text_frame(&mut s, [72.0, 300.0, 200.0, 350.0], "");
        s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        s.execute("text.thread", &json!({"from": b, "to": c})).unwrap();
        // Break after the first frame: b and c stay threaded to each other, empty.
        let r = s.execute("text.unthread", &json!({"frame": a})).unwrap();
        assert_eq!(r["story"].as_u64(), Some(sa));
        assert_eq!(r["overset"], true);
        assert_eq!(frames(&mut s, a), [a]);
        assert_eq!(story(&mut s, a)["text"], text);
        assert_eq!(frames(&mut s, b), [b, c]);
        assert_eq!(story(&mut s, b)["text"], "");
        s.doc().unwrap().doc.check().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(frames(&mut s, a), [a, b, c]);
        // Break before the last frame, with the frame selected.
        s.execute("selection.set", &json!({"ids": [c]})).unwrap();
        s.execute("text.unthread", &json!({"side": "before"})).unwrap();
        assert_eq!(frames(&mut s, a), [a, b]);
        assert_eq!(frames(&mut s, c), [c]);
        // Nothing to break.
        assert!(s.execute("text.unthread", &json!({"frame": b})).is_err());
        assert!(s.execute("text.unthread", &json!({"frame": a, "side": "before"})).is_err());
        assert!(s.execute("text.unthread", &json!({"frame": a, "side": "sideways"})).is_err());
        assert!(s.execute("text.unthread", &json!({"frame": 999_999})).is_err());
    }

    #[test]
    fn deleting_or_removing_a_threaded_frame_keeps_the_text_flowing() {
        let mut s = session();
        let text = LONG.repeat(12);
        let (a, _) = text_frame(&mut s, [72.0, 72.0, 200.0, 120.0], &text);
        let (b, _) = text_frame(&mut s, [72.0, 200.0, 200.0, 250.0], "");
        let (c, _) = text_frame(&mut s, [72.0, 300.0, 200.0, 350.0], "");
        s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        s.execute("text.thread", &json!({"from": b, "to": c})).unwrap();
        s.execute("text.removeFromThread", &json!({"frame": b})).unwrap();
        assert_eq!(frames(&mut s, a), [a, c]);
        assert_eq!(story(&mut s, a)["text"], text);
        assert_eq!(story(&mut s, b)["text"], "");
        assert!(s.execute("text.removeFromThread", &json!({"frame": b})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.clear", &json!({"ids": [b]})).unwrap();
        assert_eq!(frames(&mut s, a), [a, c]);
        assert_eq!(story(&mut s, a)["text"], text);
        s.doc().unwrap().doc.check().unwrap();
    }

    fn assert_rect_close(got: Rect, want: Rect, msg: &str) {
        assert!(
            (got.x0 - want.x0).abs() < 1e-9 && (got.y0 - want.y0).abs() < 1e-9 && (got.x1 - want.x1).abs() < 1e-9 && (got.y1 - want.y1).abs() < 1e-9,
            "{msg}: got {got:?}, want {want:?}"
        );
    }

    #[test]
    fn split_columns_creates_threaded_single_column_frames_matching_columns_and_undoes() {
        let mut s = session();
        let text = LONG.repeat(24);
        let (f, sid) = text_frame(&mut s, [72.0, 72.0, 456.0, 272.0], &text);
        s.execute("object.fill", &json!({"ids": [f], "swatch": "[Paper]"})).unwrap();
        s.execute("object.stroke", &json!({"ids": [f], "swatch": "[Black]", "weight": 2.0})).unwrap();
        s.execute(
            "object.textFrameOptions",
            &json!({"ids": [f], "columns": 3, "gutter": 12.0, "inset": [4.0, 6.0, 4.0, 6.0], "verticalJustification": "center"}),
        )
        .unwrap();
        s.execute("selection.set", &json!({"ids": [f]})).unwrap();

        let before_doc = s.doc().unwrap().doc.clone();
        let before_cs = designcraft_compose::compose_story(&before_doc, designcraft_doc::StoryId(sid), &Default::default());
        let before_cols = before_cs.frame(designcraft_doc::ItemId(f)).unwrap().columns.clone();
        assert_eq!(before_cols.len(), 3);

        let r = s.execute("object.splitColumns", &json!({})).unwrap();
        let out: Vec<u64> = r["frames"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        let created: Vec<u64> = r["created"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], f);
        assert_eq!(created, &out[1..]);
        assert!(r.get("skipped").is_none());
        assert_eq!(frames(&mut s, f), out);
        assert_eq!(story(&mut s, f)["text"], text);

        let st = s.doc().unwrap();
        assert_eq!(st.selection.items, out.iter().copied().map(designcraft_doc::ItemId).collect::<Vec<_>>());
        st.doc.check().unwrap();

        // Each resulting frame is single-column, preserves styling, and its text area and composed column match before_cols.
        let after_cs = designcraft_compose::compose_story(&st.doc, designcraft_doc::StoryId(sid), &Default::default());
        let rects: Vec<Rect> = out.iter().map(|&id| st.doc.item(designcraft_doc::ItemId(id)).unwrap().inner_bounds()).collect();
        for (i, &id) in out.iter().enumerate() {
            let it = st.doc.item(designcraft_doc::ItemId(id)).unwrap();
            let tf = it.text_frame().unwrap();
            assert_eq!(tf.options.columns, 1);
            assert_eq!(tf.options.columns_kind, designcraft_doc::ColumnsKind::FixedNumber);
            assert_eq!(tf.options.vertical_justification, designcraft_doc::VerticalJustification::Center);
            assert_eq!(it.stroke.weight, 2.0);
            assert_eq!(rects[i].y0, 72.0);
            assert_eq!(rects[i].y1, 272.0);
            assert_rect_close(it.text_area(), before_cols[i], "text_area matches original column");
            let ft = after_cs.frame(designcraft_doc::ItemId(id)).unwrap();
            assert_eq!(ft.columns.len(), 1);
            assert_rect_close(ft.columns[0], before_cols[i], "composed column matches original column");
            assert!(!ft.range.is_empty(), "text flows into every split frame");
        }
        assert!((rects[0].x0 - 72.0).abs() < 1e-9);
        assert!((rects[2].x1 - 456.0).abs() < 1e-9);

        // One undo step restores the original 3-column frame and selection.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(frames(&mut s, f), [f]);
        assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().text_frame().unwrap().options.columns, 3);
        assert_eq!(s.doc().unwrap().selection.items, [designcraft_doc::ItemId(f)]);
        assert_eq!(*s.doc().unwrap().doc, *before_doc);
    }

    #[test]
    fn split_columns_splices_into_existing_thread_and_preserves_z_order() {
        let mut s = session();
        let (a, _) = text_frame(&mut s, [36.0, 36.0, 200.0, 120.0], &LONG.repeat(20));
        let (b, _) = text_frame(&mut s, [36.0, 140.0, 348.0, 260.0], "");
        let (c, _) = text_frame(&mut s, [36.0, 280.0, 200.0, 360.0], "");
        s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
        s.execute("text.thread", &json!({"from": b, "to": c})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [b], "columns": 3, "gutter": 12.0})).unwrap();

        let r = s.execute("object.splitColumns", &json!({"id": b})).unwrap();
        let created: Vec<u64> = r["created"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(created.len(), 2);
        assert_eq!(frames(&mut s, a), [a, b, created[0], created[1], c]);

        // Z-order: the new frames sit directly after b and before c.
        let spread_ids: Vec<u64> = s.doc().unwrap().doc.spreads[0].items.iter().map(|i| i.id.0).collect();
        assert_eq!(spread_ids, [a, b, created[0], created[1], c]);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn split_columns_orders_rtl_right_to_left_and_vertical_top_to_bottom() {
        let mut s = session();
        let (rtl_f, rtl_sid) = text_frame(&mut s, [50.0, 50.0, 350.0, 200.0], "مرحبا بالعالم");
        s.execute("story.setDirection", &json!({"frame": rtl_f, "direction": "rightToLeft"})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [rtl_f], "columns": 3, "gutter": 15.0, "inset": [4.0, 5.0, 4.0, 5.0]})).unwrap();
        let before_rtl = designcraft_compose::compose_story(&s.doc().unwrap().doc, designcraft_doc::StoryId(rtl_sid), &Default::default())
            .frame(designcraft_doc::ItemId(rtl_f))
            .unwrap()
            .columns
            .clone();
        let r = s.execute("object.splitColumns", &json!({"id": rtl_f})).unwrap();
        let rtl_ids: Vec<u64> = r["frames"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(frames(&mut s, rtl_f), rtl_ids);
        let d = &s.doc().unwrap().doc;
        let xs: Vec<f64> = rtl_ids.iter().map(|&id| d.item(designcraft_doc::ItemId(id)).unwrap().text_area().x0).collect();
        assert!(xs[0] > xs[1] && xs[1] > xs[2], "RTL thread must proceed right to left: {xs:?}");
        for (i, &id) in rtl_ids.iter().enumerate() {
            assert_rect_close(d.item(designcraft_doc::ItemId(id)).unwrap().text_area(), before_rtl[i], "RTL column text_area");
        }
        d.check().unwrap();

        let (vert_f, _) = text_frame(&mut s, [50.0, 250.0, 250.0, 560.0], "縦書きテキスト");
        s.execute(
            "object.textFrameOptions",
            &json!({"ids": [vert_f], "vertical": true, "columns": 2, "gutter": 10.0, "inset": [6.0, 4.0, 6.0, 4.0]}),
        )
        .unwrap();
        let orig_area = s.doc().unwrap().doc.item(designcraft_doc::ItemId(vert_f)).unwrap().text_area();
        let r = s.execute("object.splitColumns", &json!({"id": vert_f})).unwrap();
        let vert_ids: Vec<u64> = r["frames"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(frames(&mut s, vert_f), vert_ids);
        let d = &s.doc().unwrap().doc;
        let a0 = d.item(designcraft_doc::ItemId(vert_ids[0])).unwrap().text_area();
        let a1 = d.item(designcraft_doc::ItemId(vert_ids[1])).unwrap().text_area();
        assert_eq!((a0.x0, a0.x1), (orig_area.x0, orig_area.x1));
        assert_eq!((a1.x0, a1.x1), (orig_area.x0, orig_area.x1));
        assert!((a0.y0 - orig_area.y0).abs() < 1e-9);
        assert!((a1.y1 - orig_area.y1).abs() < 1e-9);
        assert!((a1.y0 - a0.y1 - 10.0).abs() < 1e-9, "vertical text areas stack top to bottom with exact gutter");
        assert!((a0.height() - a1.height()).abs() < 1e-9);
        d.check().unwrap();
    }

    #[test]
    fn split_columns_handles_fixed_width_rotation_groups_parents_caret_and_mixed_selection() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        // FixedWidth + inset + rotation.
        let (rot, rot_sid) = text_frame(&mut s, [100.0, 100.0, 400.0, 250.0], "Rotated fixed-width columns");
        s.execute(
            "object.textFrameOptions",
            &json!({"ids": [rot], "columns": 2, "columnsKind": "fixedWidth", "columnWidth": 80.0, "gutter": 12.0, "inset": [4.0, 8.0, 4.0, 8.0]}),
        )
        .unwrap();
        s.execute("transform.rotate", &json!({"ids": [rot], "angle": 30.0})).unwrap();
        let before_rot_cols = designcraft_compose::compose_story(&s.doc().unwrap().doc, designcraft_doc::StoryId(rot_sid), &Default::default())
            .frame(designcraft_doc::ItemId(rot))
            .unwrap()
            .columns
            .clone();
        let expected_xf = s.doc().unwrap().doc.item(designcraft_doc::ItemId(rot)).unwrap().xf;
        let r = s.execute("object.splitColumns", &json!({"ids": [rot, rot]})).unwrap();
        let split_rot: Vec<u64> = r["frames"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(split_rot.len(), 2, "duplicate ids are split once");
        for (i, &id) in split_rot.iter().enumerate() {
            let it = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap();
            assert_eq!(it.xf, expected_xf, "rotation transform preserved");
            assert_rect_close(it.text_area(), before_rot_cols[i], "fixed-width column text_area preserved with inset");
            assert!((it.text_area().width() - 80.0).abs() < 1e-9);
            assert_eq!(it.text_frame().unwrap().options.columns_kind, designcraft_doc::ColumnsKind::FixedNumber);
        }

        // Frame inside a group stays inside the group with its new sibling.
        let (gf, _) = text_frame(&mut s, [40.0, 300.0, 240.0, 400.0], "Grouped");
        let rect = s.execute("frame.create", &json!({"rect": [260, 300, 320, 400], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [gf], "columns": 2, "gutter": 10.0})).unwrap();
        let group_id = s.execute("object.group", &json!({"ids": [gf, rect]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("object.splitColumns", &json!({"id": gf})).unwrap();
        let gf_new = r["created"][0].as_u64().unwrap();
        let kids: Vec<u64> = s.doc().unwrap().doc.item(designcraft_doc::ItemId(group_id)).unwrap().children().iter().map(|c| c.id.0).collect();
        assert_eq!(kids, [gf, gf_new, rect]);

        // Frame on a parent spread overridden on page 2: splitting the local override preserves
        // override membership on every split column so Remove All Local Overrides removes them all,
        // and splitting the parent frame keeps its new sibling hidden on page 2.
        let parent = json!({"kind": "parent", "index": 0});
        let pf =
            s.execute("frame.create", &json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Header", "spread": parent})).unwrap()["id"]
                .as_u64()
                .unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [pf], "columns": 2, "gutter": 12.0})).unwrap();
        let ov_id = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap()["ids"][0].as_u64().unwrap();
        let ov_split = s.execute("object.splitColumns", &json!({"id": ov_id})).unwrap();
        let ov_new = ov_split["created"][0].as_u64().unwrap();
        assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(ov_id)).unwrap().overrides, Some(designcraft_doc::ItemId(pf)));
        assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(ov_new)).unwrap().overrides, Some(designcraft_doc::ItemId(pf)));
        let removed = s.execute("layout.removeOverrides", &json!({"page": 1})).unwrap();
        assert_eq!(removed["removed"].as_u64(), Some(2));
        assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(ov_id)).is_none());
        assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(ov_new)).is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();

        let r = s.execute("object.splitColumns", &json!({"id": pf})).unwrap();
        let pf_new = r["created"][0].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.find(designcraft_doc::ItemId(pf_new)).unwrap().spread, designcraft_doc::SpreadRef::Parent(0));
        let (si2, pi2) = d.page_loc(1).unwrap();
        let hidden_p2 = d.overridden_parent_items(designcraft_doc::SpreadRef::Doc(si2), pi2);
        assert!(hidden_p2.contains(&designcraft_doc::ItemId(pf)) && hidden_p2.contains(&designcraft_doc::ItemId(pf_new)));
        let (si4, pi4) = d.page_loc(3).unwrap();
        let hidden_p4 = d.overridden_parent_items(designcraft_doc::SpreadRef::Doc(si4), pi4);
        assert!(!hidden_p4.contains(&designcraft_doc::ItemId(pf_new)), "un-overridden page still shows new parent column");

        // Caret inside a multi-column frame splits it and keeps the caret in the story.
        let (cf, csid) = text_frame(&mut s, [40.0, 440.0, 340.0, 540.0], "Caret story text");
        s.execute("object.textFrameOptions", &json!({"ids": [cf], "columns": 2, "gutter": 12.0})).unwrap();
        s.execute("text.select", &json!({"story": csid, "anchor": 5, "focus": 5})).unwrap();
        let r = s.execute("object.splitColumns", &json!({})).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 2);
        let text_sel = s.doc().unwrap().selection.text.expect("caret preserved");
        assert_eq!(text_sel.story, designcraft_doc::StoryId(csid));
        assert_eq!((text_sel.anchor, text_sel.focus), (5, 5));

        // Mixed object selection splits the multi-column frame, keeps the other item selected, and reports skipped ids.
        let (mf, _) = text_frame(&mut s, [40.0, 560.0, 340.0, 660.0], "Mixed");
        let other = s.execute("frame.create", &json!({"rect": [360, 560, 420, 660], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [mf], "columns": 2, "gutter": 12.0})).unwrap();
        s.execute("selection.set", &json!({"ids": [other, mf]})).unwrap();
        let r = s.execute("object.splitColumns", &json!({})).unwrap();
        let mf_new = r["created"][0].as_u64().unwrap();
        assert_eq!(r["skipped"].as_array().unwrap().len(), 1);
        assert_eq!(r["skipped"][0]["id"].as_u64(), Some(other));
        assert_eq!(s.doc().unwrap().selection.items, [designcraft_doc::ItemId(other), designcraft_doc::ItemId(mf), designcraft_doc::ItemId(mf_new)]);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn split_columns_refuses_invalid_targets_without_changing_document() {
        let mut s = session();
        let (one_col, _) = text_frame(&mut s, [36.0, 36.0, 200.0, 120.0], "Single");
        let (multi, _) = text_frame(&mut s, [36.0, 140.0, 200.0, 220.0], "Multi");
        s.execute("object.textFrameOptions", &json!({"ids": [multi], "columns": 2, "gutter": 12.0})).unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [220, 36, 300, 120], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let (narrow, _) = text_frame(&mut s, [220.0, 140.0, 260.0, 220.0], "Too narrow");
        s.execute("object.textFrameOptions", &json!({"ids": [narrow], "columns": 3, "gutter": 30.0})).unwrap();
        let oval = s
            .execute("frame.create", &json!({"rect": [320, 36, 520, 136], "shape": "ellipse", "content": "text", "text": "Oval", "caret": false}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [oval], "columns": 2, "gutter": 12.0})).unwrap();
        let (auto_f, _) = text_frame(&mut s, [320.0, 140.0, 520.0, 220.0], "Auto-size");
        s.execute(
            "object.textFrameOptions",
            &json!({"ids": [auto_f], "columns": 2, "gutter": 12.0, "autoSize": "widthOnly", "useMinimumWidth": true, "minimumWidth": 300.0}),
        )
        .unwrap();
        let (flex_child, _) = text_frame(&mut s, [36.0, 240.0, 200.0, 320.0], "In flex");
        s.execute("object.textFrameOptions", &json!({"ids": [flex_child], "columns": 2, "gutter": 12.0})).unwrap();
        s.execute("selection.set", &json!({"ids": [flex_child]})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        let (path_tf, _) = text_frame(&mut s, [220.0, 240.0, 380.0, 320.0], "On a path");
        {
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let tf = d.item_mut(designcraft_doc::ItemId(path_tf)).unwrap().text_frame_mut().unwrap();
            tf.options.columns = 2;
            tf.options.path = Some(designcraft_doc::PathType::default());
        }

        // Nested group whose intermediate group sits on a locked layer.
        let (nested_tf, _) = text_frame(&mut s, [36.0, 360.0, 200.0, 440.0], "Nested");
        let nested_peer = s.execute("frame.create", &json!({"rect": [210, 360, 250, 440], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let outer_peer = s.execute("frame.create", &json!({"rect": [260, 360, 300, 440], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [nested_tf], "columns": 2, "gutter": 12.0})).unwrap();
        let inner_group = s.execute("object.group", &json!({"ids": [nested_tf, nested_peer]})).unwrap()["id"].as_u64().unwrap();
        let locked_layer = s.execute("layer.new", &json!({"name": "Locked Intermediate"})).unwrap()["id"].as_u64().unwrap();
        {
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            d.item_mut(designcraft_doc::ItemId(inner_group)).unwrap().layer = designcraft_doc::LayerId(locked_layer);
        }
        s.execute("object.group", &json!({"ids": [inner_group, outer_peer]})).unwrap();
        s.execute("layer.set", &json!({"id": locked_layer, "locked": true})).unwrap();

        // Parent frame straddling the spine of a facing parent spread would move a column onto the other page.
        let spine_parent = s
            .execute(
                "frame.create",
                &json!({"rect": [400, 36, 800, 120], "content": "text", "text": "Across spine", "caret": false, "spread": {"kind": "parent", "index": 0}}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [spine_parent], "columns": 2, "gutter": 12.0})).unwrap();

        // Wrapping frame whose inset exceeds the gutter would make split siblings wrap each other's text.
        let (wrap_overlap, _) = text_frame(&mut s, [320.0, 360.0, 520.0, 460.0], "Wrapping");
        s.execute("object.fill", &json!({"ids": [wrap_overlap], "swatch": "[Paper]"})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [wrap_overlap], "columns": 2, "gutter": 12.0, "inset": [0.0, 20.0, 0.0, 20.0]})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [wrap_overlap], "mode": "boundingBox"})).unwrap();

        s.execute("edit.deselectAll", &json!({})).unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        let doc = s.doc().unwrap().doc.clone();

        for p in [
            json!({}),
            json!({"id": one_col}),
            json!({"id": rect}),
            json!({"id": path_tf}),
            json!({"id": narrow}),
            json!({"id": oval}),
            json!({"id": auto_f}),
            json!({"id": flex_child}),
            json!({"id": nested_tf}),
            json!({"id": spine_parent}),
            json!({"id": wrap_overlap}),
            json!({"id": 999_999}),
            json!({"ids": []}),
            json!({"ids": "bad"}),
        ] {
            assert!(s.execute("object.splitColumns", &p).is_err(), "{p}");
        }

        // Enablement matches execution: selecting a valid frame alongside a refused frame disables the command,
        // while an explicit `id` targeting a valid frame still runs.
        s.execute("selection.set", &json!({"ids": [multi, narrow]})).unwrap();
        assert!(!s.commands().into_iter().find(|c| c.id == "object.splitColumns").unwrap().enabled);
        assert!(s.execute("object.splitColumns", &json!({})).is_err());
        s.execute("object.splitColumns", &json!({"id": multi})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();

        // Locked frame and locked layer.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        s.execute("object.lock", &json!({"ids": [multi]})).unwrap();
        assert!(s.execute("object.splitColumns", &json!({"id": multi})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();

        let layer = s.doc().unwrap().doc.item(designcraft_doc::ItemId(multi)).unwrap().layer.0;
        s.execute("layer.set", &json!({"id": layer, "locked": true})).unwrap();
        assert!(s.execute("object.splitColumns", &json!({"id": multi})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();

        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        assert_eq!(*s.doc().unwrap().doc, *doc);
    }

    #[test]
    fn split_columns_keeps_empty_primary_frame_page_under_smart_text_reflow() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "primaryTextFrame": true, "columns": 2, "gutter": 12.0})).unwrap();
        assert!(s.prefs.smart_text_reflow);
        let sid = s.doc().unwrap().doc.settings.primary_story.unwrap();
        let primary_frames = s.doc().unwrap().doc.story(sid).unwrap().frames.clone();
        assert_eq!(primary_frames.len(), 2);
        let page2_frame = primary_frames[1].0;

        let r = s.execute("object.splitColumns", &json!({"id": page2_frame})).unwrap();
        let out: Vec<u64> = r["frames"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(out.len(), 2);
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page_count(), 2, "splitting the last page's empty primary frame must not prune the page");
        for &id in &out {
            assert!(d.item(designcraft_doc::ItemId(id)).is_some(), "returned frame {id} must survive reflow");
        }
        d.check().unwrap();

        // Unrelated later edits to the primary story still trigger Smart Text Reflow normally.
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": "a"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 1, "subsequent edit still prunes the empty trailing page");
    }

    #[test]
    fn split_columns_guards_facing_page_ownership_for_overrides_and_parent_groups() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        let parent = json!({"kind": "parent", "index": 0});

        // 1. A local override spanning the spine of a facing document spread (pages 1 & 2, spine at x=612):
        // splitting would place column 2's center on page 2, breaking layout.removeOverrides on page 1.
        let spine_pf = s
            .execute(
                "frame.create",
                &json!({"rect": [400, 36, 800, 120], "content": "text", "text": "Across spine", "caret": false, "spread": parent}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [spine_pf], "columns": 2, "gutter": 12.0})).unwrap();
        let spine_ov = s.execute("layout.overrideParentItems", &json!({"page": 1})).unwrap()["ids"][0].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [spine_ov]})).unwrap();
        assert!(!s.commands().into_iter().find(|c| c.id == "object.splitColumns").unwrap().enabled);
        let doc_before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.splitColumns", &json!({"id": spine_ov})).is_err());
        assert_eq!(*s.doc().unwrap().doc, *doc_before);

        // Moving the same local override wholly onto page 1 makes the split eligible again.
        s.execute("transform.move", &json!({"ids": [spine_ov], "dx": -364.0, "dy": 0.0})).unwrap();
        assert!(s.commands().into_iter().find(|c| c.id == "object.splitColumns").unwrap().enabled);
        let split_ok = s.execute("object.splitColumns", &json!({"id": spine_ov})).unwrap();
        assert_eq!(split_ok["frames"].as_array().unwrap().len(), 2);
        let removed = s.execute("layout.removeOverrides", &json!({"page": 1})).unwrap();
        assert_eq!(removed["removed"].as_u64(), Some(2));

        // 2. A text frame nested inside a top-level group on a facing parent spread: shrinking its
        // fixed-width columns would shift the group's union center from the right parent page to the left.
        let nested_tf = s
            .execute("frame.create", &json!({"rect": [450, 150, 850, 230], "content": "text", "text": "Nested", "caret": false, "spread": parent}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let nested_peer = s.execute("frame.create", &json!({"rect": [580, 150, 600, 230], "content": "unassigned", "spread": parent})).unwrap()["id"]
            .as_u64()
            .unwrap();
        {
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let tf = d.item_mut(designcraft_doc::ItemId(nested_tf)).unwrap().text_frame_mut().unwrap();
            tf.options.columns = 2;
            tf.options.columns_kind = designcraft_doc::ColumnsKind::FixedWidth;
            tf.options.column_width = 80.0;
            tf.options.gutter = 12.0;
        }
        let parent_group = s.execute("object.group", &json!({"ids": [nested_tf, nested_peer]})).unwrap()["id"].as_u64().unwrap();
        assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(parent_group)).unwrap().bounds().center().x > 612.0);
        s.execute("selection.set", &json!({"ids": [nested_tf]})).unwrap();
        assert!(!s.commands().into_iter().find(|c| c.id == "object.splitColumns").unwrap().enabled);
        assert!(s.execute("object.splitColumns", &json!({"id": nested_tf})).is_err());

        // 3. Overriding that same parent group onto page 2 (right page of facing spread 1): splitting
        // its nested text frame must also be refused so the overridden group does not cross onto page 1.
        let ov_group = s.execute("layout.overrideParentItems", &json!({"page": 2, "ids": [parent_group]})).unwrap()["ids"][0].as_u64().unwrap();
        let ov_nested_tf =
            s.doc().unwrap().doc.item(designcraft_doc::ItemId(ov_group)).unwrap().children().iter().find(|c| c.is_text_frame()).unwrap().id.0;
        assert!(s.execute("object.splitColumns", &json!({"id": ov_nested_tf})).is_err());

        // 4. A nested text frame inside a parent group that stays on its parent page remains eligible.
        let safe_tf = s
            .execute(
                "frame.create",
                &json!({"rect": [36, 260, 300, 340], "content": "text", "text": "Safe nested", "caret": false, "spread": parent}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let safe_peer = s.execute("frame.create", &json!({"rect": [310, 260, 340, 340], "content": "unassigned", "spread": parent})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [safe_tf], "columns": 2, "gutter": 12.0})).unwrap();
        let safe_group = s.execute("object.group", &json!({"ids": [safe_tf, safe_peer]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("object.splitColumns", &json!({"id": safe_tf})).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 2);
        assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(safe_group)).unwrap().bounds().center().x < 612.0);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn split_columns_preserves_refusal_reasons_and_keeps_open_tool_gesture() {
        use designcraft_tools::Action;

        let mut s = session();
        let (one_col, _) = text_frame(&mut s, [36.0, 36.0, 200.0, 120.0], "Single");
        let (multi, _) = text_frame(&mut s, [36.0, 140.0, 240.0, 220.0], "Multi");
        s.execute("object.textFrameOptions", &json!({"ids": [multi], "columns": 2, "gutter": 12.0})).unwrap();
        let (auto_f, _) = text_frame(&mut s, [260.0, 140.0, 460.0, 220.0], "Auto-size");
        s.execute(
            "object.textFrameOptions",
            &json!({"ids": [auto_f], "columns": 2, "gutter": 12.0, "autoSize": "widthOnly", "useMinimumWidth": true, "minimumWidth": 300.0}),
        )
        .unwrap();

        // Single-column selection reports the generic multi-column instruction.
        s.execute("selection.set", &json!({"ids": [one_col]})).unwrap();
        let info = s.commands().into_iter().find(|c| c.id == "object.splitColumns").unwrap();
        assert!(!info.enabled);
        assert_eq!(info.disabled_reason.as_deref(), Some(super::CANT_SPLIT_COLUMNS_SELECTION));

        // Auto-sizing multi-column selection preserves the specific refusal reason in metadata and execution,
        // while an explicit valid target still runs.
        s.execute("selection.set", &json!({"ids": [auto_f]})).unwrap();
        let info = s.commands().into_iter().find(|c| c.id == "object.splitColumns").unwrap();
        assert!(!info.enabled);
        let reason = info.disabled_reason.unwrap();
        assert!(reason.contains("auto-sizing"), "expected auto-sizing reason, got: {reason}");
        let err = s.execute("object.splitColumns", &json!({})).unwrap_err().to_string();
        assert!(err.contains("auto-sizing"), "expected auto-sizing error, got: {err}");
        s.execute("object.splitColumns", &json!({"id": multi})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();

        // A refused explicit split during an open tool move gesture leaves the gesture open so Cancel reverts it,
        // whether a single-column or multi-column frame is selected.
        for selected in [one_col, multi] {
            s.execute("selection.set", &json!({"ids": [selected]})).unwrap();
            let orig_bounds = s.doc().unwrap().doc.item(designcraft_doc::ItemId(selected)).unwrap().bounds();
            let undo_before = s.doc().unwrap().history.undo.len();
            s.run_actions(vec![
                Action::Begin("Move".into()),
                Action::Preview("transform.move".into(), json!({"ids": [selected], "dx": 40.0, "dy": 10.0})),
            ])
            .unwrap();
            assert!(s.execute("object.splitColumns", &json!({"id": one_col})).is_err());
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
            s.run_actions(vec![Action::Cancel]).unwrap();
            assert_eq!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(selected)).unwrap().bounds(), orig_bounds);
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
        }

        // A valid explicit split during an open move gesture settles the move as its own undo step first.
        s.execute("selection.set", &json!({"ids": [one_col]})).unwrap();
        let orig_one = s.doc().unwrap().doc.item(designcraft_doc::ItemId(one_col)).unwrap().bounds();
        let undo_before = s.doc().unwrap().history.undo.len();
        s.run_actions(vec![Action::Begin("Move".into()), Action::Preview("transform.move".into(), json!({"ids": [one_col], "dx": 25.0, "dy": 0.0}))])
            .unwrap();
        let r = s.execute("object.splitColumns", &json!({"id": multi})).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 2);
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 2);
        assert_ne!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(one_col)).unwrap().bounds(), orig_one);
    }
}
