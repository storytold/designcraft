//! Object creation and the Object menu: frames, lines, transforms, arrange, group, lock/hide,
//! fill/stroke, content type, Text Frame Options, corners, fitting, text wrap.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use designcraft_color::BlendMode;
use designcraft_doc::{
    AssetId, Content, Document, Effects, Fill, Guide, GuideSel, Hyperlink, HyperlinkDest, HyperlinkSource, Item, ItemId, ItemLoc, Level, Orientation,
    ParaFormat, Selection, Shape, SpreadRef, Story, StoryId, Stroke, TextFrame, TextFrameOptions, TextSel, Transparency,
    styles::{BASIC_GRAPHICS_FRAME, BASIC_TEXT_FRAME, NO_OBJECT_STYLE},
};
use designcraft_geom::{Affine, Point, Rect, Vec2, shapes};
use serde_json::{Value, json};

use super::table::landing::{Copied, TableLanding};
use super::{
    CommandSpec, bad, bool_or, cmd, f64_or, has_doc, has_selection, has_selection_or_guides, has_text_or_selection, ok, point_param, rect_param,
    spread_param, str_param, targets,
};
use crate::{Result, Session};

/// The heaviest stroke an object takes, in points.
pub(crate) const MAX_STROKE_WEIGHT: f64 = 1000.0;

/// `name` must be a swatch of the document: an unknown name would paint nothing. The error names
/// the swatch it was probably meant to be (`Paper` → `[Paper]`, a different case).
pub(crate) fn known_swatch(doc: &designcraft_doc::Document, name: &str, cmd: &str, key: &str) -> Result<()> {
    if doc.swatch(name).is_some() {
        return Ok(());
    }
    let bare = |n: &str| n.trim().trim_start_matches('[').trim_end_matches(']').to_lowercase();
    let hint = doc.swatches.iter().find(|s| bare(&s.name) == bare(name)).map(|s| format!(" (did you mean `{}`?)", s.name)).unwrap_or_default();
    Err(bad(cmd, format!("{key}: no swatch named `{name}`{hint}; create one with `swatch.create` and use its returned name")))
}

/// The fields of a stroke `type` object must be `kind` and the one its kind takes (`pattern` for
/// dashed, `bands` for stripes, `name` for style). `kind` is the type's own, else `base_kind`.
pub(crate) fn check_stroke_type_fields(v: &Value, base_kind: Option<&str>, cmd: &str) -> Result<()> {
    let Some(fields) = v.as_object() else { return Ok(()) };
    let field = match v.get("kind").and_then(Value::as_str).or(base_kind) {
        Some("dashed") => Some("pattern"),
        Some("stripes") => Some("bands"),
        Some("style") => Some("name"),
        _ => None,
    };
    match fields.keys().find(|key| *key != "kind" && Some(key.as_str()) != field) {
        Some(key) => Err(bad(cmd, format!("type: unknown field `{key}`"))),
        None => Ok(()),
    }
}

/// A stroke type a command may set: a dash pattern as [`StrokeType::valid_dash_pattern`]
/// accepts, 1 to [`MAX_DASH_ENTRIES`](designcraft_doc::MAX_DASH_ENTRIES) stripes that each
/// start at 0 or later, have a width above 0 and end inside the weight, or a stroke style
/// the document defines whose own dash pattern or stripes pass the same checks.
pub(crate) fn check_stroke_kind(doc: &Document, kind: &designcraft_doc::StrokeType, cmd: &str) -> Result<()> {
    use designcraft_doc::StrokeType;
    match kind {
        StrokeType::Dashed { pattern } if !StrokeType::valid_dash_pattern(pattern) => {
            Err(bad(cmd, "type: a dash `pattern` needs 1 to 64 lengths, each 0 or 0.1 to 10000 pt, not all 0"))
        }
        StrokeType::Stripes { bands }
            if bands.is_empty()
                || bands.len() > designcraft_doc::MAX_DASH_ENTRIES
                || !bands
                    .iter()
                    .all(|(start, width)| start.is_finite() && width.is_finite() && *start >= 0.0 && *width > 0.0 && start + width <= 1.0 + 1e-9) =>
        {
            Err(bad(cmd, "type: stripes need 1 to 64 `bands`: [[start, width], …] inside 0–1"))
        }
        StrokeType::Style { name } => match doc.stroke_styles.iter().find(|s| s.name == *name) {
            None => Err(bad(cmd, format!("type: no stroke style `{name}`; create one with `strokeStyle.new`"))),
            // A style naming another style draws solid; only a dash pattern or stripes can fail to draw.
            Some(def) if matches!(def.kind, StrokeType::Style { .. }) => Ok(()),
            Some(def) => check_stroke_kind(doc, &def.kind, cmd)
                .map_err(|_| bad(cmd, format!("type: stroke style `{name}` has a dash pattern or stripes that can't draw"))),
        },
        _ => Ok(()),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "frame.create",
            "Create Frame",
            [],
            None,
            "{spread?: index | {kind: doc|parent, index} (a parent spread: index into `parents` of document.inspect), rect: [x0,y0,x1,y1] (spread coords), shape?: rectangle|ellipse|polygon, content?: graphic|text|unassigned, sides?: 6, starInset?: 0–100 (%), text?: string, caret?: bool, vertical?: bool (text: a new vertical story)}. A graphic frame takes the default graphic frame style; a text frame takes the default text frame style, with its Text Frame General Options and paragraph style",
            has_doc,
            frame_create
        ),
        cmd!("line.create", "Create Line", [], None, "{spread?, a: [x,y], b: [x,y]}", has_doc, line_create),
        cmd!(
            "transform.move",
            "Move",
            ["Object", "Transform"],
            None,
            "{dx, dy, copy?: bool, ids?, toSpread?, content?: bool (move the placed graphic or pasted-in items inside each frame; the frame stays. Default: whether the selection is content, when neither ids nor copy is given)} → {moved, ids: the objects moved (with copy, the copies)}",
            has_selection,
            transform_move
        ),
        cmd!(
            "transform.resize",
            "Resize",
            [],
            None,
            "{from: rect, to: rect, content?: bool (scale content), distribute?: bool (Live Distribute: objects keep their size, their centres spread with the bounds), own?: bool (from and to are in each object's own space, before its rotation: a turned object resizes along its own axes), ids?}",
            has_selection,
            transform_resize
        ),
        cmd!(
            "transform.rotate",
            "Rotate",
            ["Object", "Transform"],
            None,
            "{angle (degrees, CCW), ref?: 0..8 (reference point of the selection bounds, default 4: centre; with one object or group, 4 is the object's own centre, not its bounding box's), ids?}",
            has_selection,
            transform_rotate
        ),
        cmd!("transform.scale", "Scale", ["Object", "Transform"], None, "{sx, sy, ids?} (about the selection centre)", has_selection, |s, p| {
            let sx = f64_or(p, "sx", 1.0);
            let sy = f64_or(p, "sy", sx);
            if sx.abs() < 1e-4 || sy.abs() < 1e-4 {
                return Err(bad("transform.scale", "scale too small"));
            }
            let strokes = s.prefs.scale_strokes;
            let ids = targets(s, p)?;
            if !any_unlocked(s, &ids)? {
                return ok();
            }
            s.edit(|d, _| {
                let c = union_bounds(d, &ids).center();
                let m = Affine::translate(c.to_vec2()) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-c.to_vec2());
                for id in &ids {
                    if !item_unlocked(d, *id) {
                        continue;
                    }
                    scale_object(d, *id, m, (sx * sy).abs().sqrt(), strokes);
                }
                ok()
            })
        }),
        cmd!(
            "transform.again",
            "Transform Again",
            ["Object", "Transform Again"],
            Some("Cmd+Alt+3"),
            "{individually?: bool, sequence?: bool, ids?} — repeat the last transform (or the whole sequence applied to this selection), on the selection as a whole or on each object about its own centre",
            has_selection,
            transform_again
        ),
        cmd!(
            "transform.clear",
            "Clear Transformations",
            ["Object", "Transform"],
            None,
            "{ids?} — remove rotation, shear and scaling (the object keeps its centre)",
            has_selection,
            clear_transformations
        ),
        cmd!(
            "transform.shear",
            "Shear",
            ["Object", "Transform"],
            None,
            "{angle (degrees), axis?: horizontal|vertical (default horizontal: points slide sideways), ref?: 0..8 (reference point of the selection bounds, default 4: centre; with one object or group, 4 is the object's own centre, not its bounding box's), origin?: [x, y] (spread coords: the point that stays, overriding ref; the Free Transform tool passes the middle of the edge across from the dragged handle, or the selection's centre with Alt held), own?: bool (the axis and origin are in each object's own space, for a turned object; without origin, ref is a point of each object's own box), ids?}",
            has_selection,
            |s, p| {
                let a = f64_or(p, "angle", 0.0).clamp(-85.0, 85.0).to_radians().tan();
                let m = match p.get("axis") {
                    None | Some(Value::Null) => Affine::new([1.0, 0.0, a, 1.0, 0.0, 0.0]),
                    Some(Value::String(v)) if v == "horizontal" => Affine::new([1.0, 0.0, a, 1.0, 0.0, 0.0]),
                    Some(Value::String(v)) if v == "vertical" => Affine::new([1.0, a, 0.0, 1.0, 0.0, 0.0]),
                    Some(Value::String(other)) => return Err(bad("transform.shear", format!("unknown axis `{other}`"))),
                    Some(_) => return Err(bad("transform.shear", "axis is horizontal or vertical")),
                };
                match p.get("origin") {
                    None | Some(Value::Null) if bool_or(p, "own", false) => apply_about_own_ref(s, p, m),
                    None | Some(Value::Null) => apply_about_ref(s, p, m),
                    Some(o) => {
                        let o = serde_json::from_value::<[f64; 2]>(o.clone())
                            .ok()
                            .filter(|o| o.iter().all(|v| v.is_finite()))
                            .ok_or_else(|| bad("transform.shear", "origin is [x, y]"))?;
                        let o = Point::new(o[0], o[1]);
                        if bool_or(p, "own", false) { apply_about_own(s, p, o, m) } else { apply_about(s, p, o, m) }
                    }
                }
            }
        ),
        cmd!(
            "object.matchAttributes",
            "Apply Attributes (Eyedropper)",
            [],
            None,
            "{from: id, ids?, target?: fill|stroke} — copy fill, stroke, corners, opacity, effects, wrap; with text selected, no ids or id and no objects selected, the text takes from's fill colour (its stroke colour with target stroke)",
            has_text_or_selection,
            match_attributes
        ),
        cmd!(
            "transform.flip",
            "Flip",
            ["Object", "Transform"],
            None,
            "{axis: horizontal|vertical, ref?: 0..8 (reference point of the selection bounds, default 4: centre; with one object or group, 4 is the object's own centre, not its bounding box's), ids?}",
            has_selection,
            |s, p| {
                let h = str_param(p, "axis") != Some("vertical");
                apply_about_ref(s, p, if h { Affine::scale_non_uniform(-1.0, 1.0) } else { Affine::scale_non_uniform(1.0, -1.0) })
            }
        ),
        cmd!(
            "transform.set",
            "Transform Panel",
            [],
            None,
            "{x?, y? (measured from the rulers' zero point, view.zeroPoint), width?, height?, scaleX? (%), scaleY? (%), rotation? (°), shear? (°), ref?: 0..8, ids?, content?: bool (the placed graphic inside each frame; the frame stays. Default: whether the selection is content, when no ids are given), bounds?: [x0, y0, x1, y1] (content: the graphic's new bounds on the spread, as its handles drag it)} — reference-point based geometry; rotation and shear are absolute (Transformations are Totals decides whether nested objects measure them on the pasteboard)",
            has_selection,
            transform_set
        ),
        cmd!(query "transform.info", "Transform Values", [], None, "{ids?} → {scaleX, scaleY (%), rotation, shear (°), content?: the same for a placed graphic} of the first target", has_selection, transform_info),
        cmd!("object.arrange", "Arrange", ["Object", "Arrange"], None, "{to: front|forward|backward|back, ids?}", has_selection, arrange),
        cmd!("object.bringToFront", "Bring to Front", ["Object", "Arrange"], Some("Cmd+Shift+]"), "{}", has_selection, |s, _| s
            .execute("object.arrange", &json!({"to": "front"}))),
        cmd!("object.bringForward", "Bring Forward", ["Object", "Arrange"], Some("Cmd+]"), "{}", has_selection, |s, _| s
            .execute("object.arrange", &json!({"to": "forward"}))),
        cmd!("object.sendBackward", "Send Backward", ["Object", "Arrange"], Some("Cmd+["), "{}", has_selection, |s, _| s
            .execute("object.arrange", &json!({"to": "backward"}))),
        cmd!("object.sendToBack", "Send to Back", ["Object", "Arrange"], Some("Cmd+Shift+["), "{}", has_selection, |s, _| s
            .execute("object.arrange", &json!({"to": "back"}))),
        cmd!("object.group", "Group", ["Object"], Some("Cmd+G"), "{ids?}", can_group, group),
        cmd!("object.ungroup", "Ungroup", ["Object"], Some("Cmd+Shift+G"), "{ids?}", has_selection, ungroup),
        cmd!("object.lock", "Lock", ["Object"], Some("Cmd+L"), "{ids?}", has_selection, |s, p| set_flag(s, p, |i| i.locked = true, true)),
        cmd!(
            "object.unlockAll",
            "Unlock All on Spread",
            ["Object"],
            Some("Cmd+Alt+L"),
            "{} — the objects it unlocks become the selection, except hidden ones and those on a locked or hidden layer",
            has_doc,
            |s, _| unlock_all(s)
        ),
        cmd!("object.hide", "Hide", ["Object"], Some("Cmd+3"), "{ids?}", has_selection, |s, p| set_flag(s, p, |i| i.hidden = true, true)),
        cmd!("object.showAll", "Show All on Spread", ["Object"], Some("Cmd+Alt+3"), "{}", has_doc, |s, _| show_all(s)),
        cmd!(
            "object.setFlags",
            "Set Visibility / Lock",
            [],
            None,
            "{ids: [id], hidden?: bool, locked?: bool} — Layers panel eye/lock per object",
            has_doc,
            |s, p| {
                let hidden = p.get("hidden").and_then(Value::as_bool);
                let locked = p.get("locked").and_then(Value::as_bool);
                set_flag(
                    s,
                    p,
                    move |i| {
                        if let Some(h) = hidden {
                            i.hidden = h;
                        }
                        if let Some(l) = locked {
                            i.locked = l;
                        }
                    },
                    hidden == Some(true) || locked == Some(true),
                )
            }
        ),
        cmd!(
            "object.fill",
            "Fill",
            [],
            None,
            "{swatch? (a swatch's name, e.g. [Paper]), tint?: 0..1, ids?} — at least one; a tint alone keeps each object's own swatch (the Swatches panel's Tint field). With nothing selected: the fill of new shapes",
            has_doc,
            |s, p| {
                let sw = str_param(p, "swatch").map(str::to_string);
                let tint = match p.get("tint") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(v.as_f64().filter(|t| (0.0..=1.0).contains(t)).ok_or_else(|| bad("object.fill", "`tint` is 0..1"))? as f32),
                };
                match &sw {
                    Some(sw) => known_swatch(&s.doc()?.doc, sw, "object.fill", "swatch")?,
                    None if tint.is_none() => return Err(bad("object.fill", "missing swatch")),
                    None => {}
                }
                if nothing_targeted(s, p)? {
                    return set_new_object(s, |c| {
                        if let Some(sw) = &sw {
                            c.fill = sw.clone();
                            c.fill_tint = 1.0;
                        }
                        c.fill_tint = tint.unwrap_or(c.fill_tint);
                    });
                }
                set_flag(
                    s,
                    p,
                    move |i| match &sw {
                        Some(sw) => i.fill = Fill { swatch: sw.clone(), tint: tint.unwrap_or(1.0), ..i.fill.clone() },
                        None => i.fill.tint = tint.unwrap_or(i.fill.tint),
                    },
                    false,
                )
            }
        ),
        cmd!(
            "object.swapFillStroke",
            "Swap Fill and Stroke",
            [],
            None,
            "{ids?} — each object's fill and stroke colours (and tints) trade places; locked objects stay as they are. With nothing selected: those of new shapes",
            has_doc,
            |s, p| {
                if nothing_targeted(s, p)? {
                    return set_new_object(s, |c| {
                        std::mem::swap(&mut c.fill, &mut c.stroke);
                        std::mem::swap(&mut c.fill_tint, &mut c.stroke_tint);
                        if c.stroke != designcraft_color::swatch::NONE && c.stroke_weight <= 0.0 {
                            c.stroke_weight = Stroke::default().weight;
                        }
                    });
                }
                has_editable_selection(s).map_err(|e| bad("object.swapFillStroke", e))?;
                edit_unlocked(s, p, swap_fill_stroke)
            }
        ),
        cmd!(
            "object.defaultFillStroke",
            "Default Fill and Stroke",
            [],
            None,
            "{ids?} — no fill and a black stroke; locked objects stay as they are. With nothing selected: for new shapes",
            has_doc,
            |s, p| {
                if nothing_targeted(s, p)? {
                    return set_new_object(s, |c| {
                        let d = designcraft_doc::NewObjectColors::default();
                        (c.fill, c.fill_tint, c.stroke, c.stroke_tint) = (d.fill, d.fill_tint, d.stroke, d.stroke_tint);
                        if c.stroke_weight <= 0.0 {
                            c.stroke_weight = d.stroke_weight;
                        }
                    });
                }
                has_editable_selection(s).map_err(|e| bad("object.defaultFillStroke", e))?;
                edit_unlocked(s, p, default_fill_stroke)
            }
        ),
        cmd!(
            "object.stroke",
            "Stroke",
            [],
            None,
            "{swatch?, tint?: 0–1, weight?: 0–1000 pt, align?: center|inside|outside, type?: {kind: solid|dashed|dotted|thickThin|thinThick|thinThin|thickThick|thinThickThin|thickThinThick|wavy|hashed|stripes|style, pattern?: [dash, gap, …] (dashed: required, 1 to 64 lengths in points, each 0 or 0.1 to 10000, not all 0), bands?: [[start, width], …] (stripes: required, 1 to 64 bands as fractions of stroke weight, width above 0, ending inside 0–1), name?: string (style: required, a stroke style of the document)} (other kinds take no extra fields; unknown type fields are errors), cap?: butt|round|projecting, join?: miter|round|bevel, miterLimit?: 1–500, start?, end?: none|simple|simpleWide|triangle|triangleWide|barbed|curved|circle|circleSolid|square|squareSolid|bar, gapSwatch?, gapTint?: 0–1, gapOverprint?: bool, ids?} (a value out of range or not listed is an error). With nothing selected: the stroke of new shapes",
            has_doc,
            |s, p| {
                let kind: Option<designcraft_doc::StrokeType> = p
                    .get("type")
                    .map(|v| {
                        check_stroke_type_fields(v, None, "object.stroke")?;
                        serde_json::from_value(v.clone()).map_err(|e| bad("object.stroke", format!("type: {e}")))
                    })
                    .transpose()?;
                if let Some(kind) = &kind {
                    check_stroke_kind(&s.doc()?.doc, kind, "object.stroke")?;
                }
                for key in ["swatch", "gapSwatch"] {
                    if let Some(name) = p.get(key).and_then(Value::as_str) {
                        known_swatch(&s.doc()?.doc, name, "object.stroke", key)?;
                    }
                }
                // A number out of range or a name the stroke doesn't have is an error, not clamped or skipped.
                let ranged = |key: &str, lo: f64, hi: f64, what: &str| match p.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => match v.as_f64() {
                        Some(x) if x.is_finite() && (lo..=hi).contains(&x) => Ok(Some(x)),
                        _ => Err(bad("object.stroke", format!("{key} must be {what} from {lo} to {hi}, not {v}"))),
                    },
                };
                let tint = ranged("tint", 0.0, 1.0, "a tint")?.map(|t| t as f32);
                let weight = ranged("weight", 0.0, MAX_STROKE_WEIGHT, "a number of points")?;
                let miter_limit = ranged("miterLimit", 1.0, 500.0, "a number")?;
                let gap_tint = ranged("gapTint", 0.0, 1.0, "a tint")?.map(|t| t as f32);
                let gap_overprint = match p.get("gapOverprint") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(v.as_bool().ok_or_else(|| bad("object.stroke", format!("gapOverprint must be true or false, not {v}")))?),
                };
                let align = stroke_choice_param(p, "align", "center, inside or outside")?;
                let cap = stroke_choice_param(p, "cap", "butt, round or projecting")?;
                let join = stroke_choice_param(p, "join", "miter, round or bevel")?;
                let arrowheads = "none, simple, simpleWide, triangle, triangleWide, barbed, curved, circle, circleSolid, square, squareSolid or bar";
                let start = stroke_choice_param(p, "start", arrowheads)?;
                let end = stroke_choice_param(p, "end", arrowheads)?;
                // With nothing selected, the stroke settings become the defaults for new shapes.
                if nothing_targeted(s, p)? {
                    let sw = str_param(p, "swatch").map(str::to_string);
                    let gap_sw = str_param(p, "gapSwatch").map(str::to_string);
                    if sw.is_none()
                        && tint.is_none()
                        && weight.is_none()
                        && miter_limit.is_none()
                        && gap_sw.is_none()
                        && gap_tint.is_none()
                        && gap_overprint.is_none()
                        && kind.is_none()
                        && align.is_none()
                        && cap.is_none()
                        && join.is_none()
                        && start.is_none()
                        && end.is_none()
                    {
                        return Err(bad("object.stroke", super::NOTHING_SELECTED));
                    }
                    let activates_stroke = weight != Some(0.0)
                        && (weight.is_some()
                            || kind.is_some()
                            || align.is_some()
                            || cap.is_some()
                            || join.is_some()
                            || miter_limit.is_some()
                            || start.is_some()
                            || end.is_some());
                    return set_new_object(s, |c| {
                        let mut st = c.to_stroke();
                        if st.swatch == designcraft_color::swatch::NONE && sw.is_none() && activates_stroke {
                            let def = Stroke::default();
                            st.swatch = def.swatch;
                            st.tint = def.tint;
                            if st.weight <= 0.0 {
                                st.weight = def.weight;
                            }
                        }
                        if let Some(sw) = &sw {
                            st.swatch = sw.clone();
                            st.tint = 1.0;
                        }
                        if st.swatch != designcraft_color::swatch::NONE {
                            st.tint = tint.unwrap_or(st.tint);
                        }
                        st.weight = weight.unwrap_or(st.weight);
                        st.miter_limit = miter_limit.unwrap_or(st.miter_limit);
                        if let Some(gap_sw) = &gap_sw {
                            st.gap_swatch = gap_sw.clone();
                        }
                        st.gap_tint = gap_tint.unwrap_or(st.gap_tint);
                        st.gap_overprint = gap_overprint.unwrap_or(st.gap_overprint);
                        if let Some(kind) = &kind {
                            st.kind = kind.clone();
                        }
                        st.align = align.unwrap_or(st.align);
                        st.cap = cap.unwrap_or(st.cap);
                        st.join = join.unwrap_or(st.join);
                        st.start = start.unwrap_or(st.start);
                        st.end = end.unwrap_or(st.end);
                        c.set_stroke(&st);
                    });
                }
                let p2 = p.clone();
                // A tint alone (the Swatches panel's Tint field) recolours strokes, it doesn't add one.
                let tint_only = p.as_object().is_some_and(|o| o.contains_key("tint") && o.keys().all(|k| k == "tint" || k == "ids"));
                set_flag(
                    s,
                    p,
                    move |i| {
                        if tint_only && i.stroke.is_none() {
                            return;
                        }
                        let mut st = if i.stroke.is_none() && p2.get("swatch").is_none() { Stroke::default() } else { i.stroke.clone() };
                        if let Some(v) = p2.get("swatch").and_then(Value::as_str) {
                            st.swatch = v.into();
                        }
                        st.tint = tint.unwrap_or(st.tint);
                        st.weight = weight.unwrap_or(st.weight);
                        st.miter_limit = miter_limit.unwrap_or(st.miter_limit);
                        if let Some(v) = p2.get("gapSwatch").and_then(Value::as_str) {
                            st.gap_swatch = v.into();
                        }
                        st.gap_tint = gap_tint.unwrap_or(st.gap_tint);
                        st.gap_overprint = gap_overprint.unwrap_or(st.gap_overprint);
                        if let Some(kind) = &kind {
                            st.kind = kind.clone();
                        }
                        st.align = align.unwrap_or(st.align);
                        st.cap = cap.unwrap_or(st.cap);
                        st.join = join.unwrap_or(st.join);
                        st.start = start.unwrap_or(st.start);
                        st.end = end.unwrap_or(st.end);
                        i.stroke = st;
                    },
                    false,
                )
            }
        ),
        cmd!(
            "object.opacity",
            "Opacity",
            [],
            None,
            "{opacity?: 0..1 (with neither value, 1), blend?: normal|multiply|… (alone, keeps each level's opacity), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                const ID: &str = "object.opacity";
                // `BlendMode::parse` takes the documented lowercase forms (`multiply`), the panel
                // labels (`Color Burn`) and the serialized names (`Multiply`). An unknown value is
                // an error rather than a silent no-op that still reports `changed` (#260).
                let blend = match p.get("blend") {
                    None | Some(Value::Null) => None,
                    Some(v) => {
                        let raw = v.as_str().ok_or_else(|| bad(ID, "blend must be a string"))?;
                        Some(BlendMode::parse(raw).ok_or_else(|| bad(ID, format!("unknown blend mode `{raw}`")))?)
                    }
                };
                let opacity = match p.get("opacity") {
                    Some(v) if !v.is_null() => Some(f64_or(p, "opacity", 1.0).clamp(0.0, 1.0) as f32),
                    _ if blend.is_some() => None,
                    _ => Some(1.0),
                };
                let (level, ids) = level_targets(s, p, ID)?;
                // Locked objects too: the Properties opacity row edits a locked object's opacity.
                let d = &s.doc()?.doc;
                let changes = level_changes(d, &ids, level, |t| {
                    if let Some(o) = opacity {
                        t.opacity = o;
                    }
                    if let Some(b) = blend {
                        t.blend = b;
                    }
                    Ok(())
                })?;
                write_levels(s, changes, ids.len())
            }
        ),
        cmd!(
            "object.dropShadow",
            "Drop Shadow",
            ["Object", "Effects"],
            Some("Cmd+Alt+M"),
            "{on?: bool, distance?, angle?, globalLight?: bool, opacity?, size?, spread? (%), color? (swatch), mode?: blend mode (multiply…), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let mode = blend_param(p, "object.dropShadow")?;
                let p2 = p.clone();
                set_effects(s, p, "object.dropShadow", move |fx| {
                    let ds = &mut fx.drop_shadow;
                    ds.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!ds.on);
                    ds.distance = f64_or(&p2, "distance", ds.distance);
                    ds.angle = f64_or(&p2, "angle", ds.angle);
                    ds.global_light = p2.get("globalLight").and_then(Value::as_bool).unwrap_or(ds.global_light);
                    ds.opacity = f64_or(&p2, "opacity", ds.opacity as f64) as f32;
                    ds.size = f64_or(&p2, "size", ds.size);
                    ds.spread = f64_or(&p2, "spread", ds.spread);
                    if let Some(c) = str_param(&p2, "color") {
                        ds.color = c.into();
                    }
                    if let Some(m) = mode {
                        ds.mode = m;
                    }
                })
            }
        ),
        cmd!(
            "object.innerShadow",
            "Inner Shadow",
            ["Object", "Effects"],
            None,
            "{on?: bool, distance?, angle?, globalLight?: bool, opacity?, size?, choke? (%), color?, mode?: blend mode, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let mode = blend_param(p, "object.innerShadow")?;
                let p2 = p.clone();
                set_effects(s, p, "object.innerShadow", move |fx| {
                    let e = &mut fx.inner_shadow;
                    e.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!e.on);
                    e.distance = f64_or(&p2, "distance", e.distance);
                    e.angle = f64_or(&p2, "angle", e.angle);
                    e.global_light = p2.get("globalLight").and_then(Value::as_bool).unwrap_or(e.global_light);
                    e.opacity = f64_or(&p2, "opacity", e.opacity as f64) as f32;
                    e.size = f64_or(&p2, "size", e.size);
                    e.choke = f64_or(&p2, "choke", e.choke);
                    if let Some(c) = str_param(&p2, "color") {
                        e.color = c.into();
                    }
                    if let Some(m) = mode {
                        e.mode = m;
                    }
                })
            }
        ),
        cmd!(
            "object.outerGlow",
            "Outer Glow",
            ["Object", "Effects"],
            None,
            "{on?: bool, opacity?, size?, spread? (%), color?, mode?: blend mode (screen…), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let mode = blend_param(p, "object.outerGlow")?;
                let p2 = p.clone();
                set_effects(s, p, "object.outerGlow", move |fx| {
                    let e = &mut fx.outer_glow;
                    e.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!e.on);
                    e.opacity = f64_or(&p2, "opacity", e.opacity as f64) as f32;
                    e.size = f64_or(&p2, "size", e.size);
                    e.spread = f64_or(&p2, "spread", e.spread);
                    if let Some(c) = str_param(&p2, "color") {
                        e.color = c.into();
                    }
                    if let Some(m) = mode {
                        e.mode = m;
                    }
                })
            }
        ),
        cmd!(
            "object.exportOptions",
            "Object Export Options…",
            ["Object"],
            None,
            "{ids?, artifact?: bool (tagged PDF decoration), rasterize?: bool (EPUB/HTML image), align?: left|center|right|\"\", pageBreakBefore?: bool, altText?}",
            has_selection,
            |s, p| {
                let ids = targets(s, p)?;
                let p = p.clone();
                s.edit(|d, _| {
                    for id in &ids {
                        let Some(it) = d.item_mut(*id) else { continue };
                        let e = &mut it.export_options;
                        if let Some(v) = p.get("artifact").and_then(Value::as_bool) {
                            e.artifact = v;
                        }
                        if let Some(v) = p.get("rasterize").and_then(Value::as_bool) {
                            e.rasterize = v;
                        }
                        if let Some(v) = p.get("align").and_then(Value::as_str) {
                            e.align = v.to_string();
                        }
                        if let Some(v) = p.get("pageBreakBefore").and_then(Value::as_bool) {
                            e.page_break_before = v;
                        }
                        if let Some(v) = p.get("altText").and_then(Value::as_str) {
                            it.alt_text = v.to_string();
                        }
                    }
                    Ok(json!({"objects": ids.len()}))
                })
            }
        ),
        cmd!(
            "object.innerGlow",
            "Inner Glow",
            ["Object", "Effects"],
            None,
            "{on?: bool, opacity?, size?, choke? (%), center?: bool (glow from the centre), color?, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let p2 = p.clone();
                set_effects(s, p, "object.innerGlow", move |fx| {
                    let e = &mut fx.inner_glow;
                    e.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!e.on);
                    e.opacity = f64_or(&p2, "opacity", e.opacity as f64) as f32;
                    e.size = f64_or(&p2, "size", e.size);
                    e.choke = f64_or(&p2, "choke", e.choke);
                    e.center = p2.get("center").and_then(Value::as_bool).unwrap_or(e.center);
                    if let Some(c) = str_param(&p2, "color") {
                        e.color = c.into();
                    }
                })
            }
        ),
        cmd!(
            "object.bevel",
            "Bevel and Emboss",
            ["Object", "Effects"],
            None,
            "{on?: bool, size?, depth? (%), angle?, globalLight?: bool, highlight?, highlightOpacity?, shadow?, shadowOpacity?, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let p2 = p.clone();
                set_effects(s, p, "object.bevel", move |fx| {
                    let e = &mut fx.bevel;
                    e.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!e.on);
                    e.size = f64_or(&p2, "size", e.size);
                    e.depth = f64_or(&p2, "depth", e.depth);
                    e.angle = f64_or(&p2, "angle", e.angle);
                    e.global_light = p2.get("globalLight").and_then(Value::as_bool).unwrap_or(e.global_light);
                    e.highlight_opacity = f64_or(&p2, "highlightOpacity", e.highlight_opacity as f64) as f32;
                    e.shadow_opacity = f64_or(&p2, "shadowOpacity", e.shadow_opacity as f64) as f32;
                    if let Some(c) = str_param(&p2, "highlight") {
                        e.highlight = c.into();
                    }
                    if let Some(c) = str_param(&p2, "shadow") {
                        e.shadow = c.into();
                    }
                })
            }
        ),
        cmd!(
            "object.satin",
            "Satin",
            ["Object", "Effects"],
            None,
            "{on?: bool, opacity?, angle?, distance?, size?, invert?: bool, color?, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let p2 = p.clone();
                set_effects(s, p, "object.satin", move |fx| {
                    let e = &mut fx.satin;
                    e.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!e.on);
                    e.opacity = f64_or(&p2, "opacity", e.opacity as f64) as f32;
                    e.angle = f64_or(&p2, "angle", e.angle);
                    e.distance = f64_or(&p2, "distance", e.distance);
                    e.size = f64_or(&p2, "size", e.size);
                    e.invert = p2.get("invert").and_then(Value::as_bool).unwrap_or(e.invert);
                    if let Some(c) = str_param(&p2, "color") {
                        e.color = c.into();
                    }
                })
            }
        ),
        cmd!(
            "object.directionalFeather",
            "Directional Feather",
            ["Object", "Effects"],
            None,
            "{on?: bool, widths?: [top, left, bottom, right] | number, level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let p2 = p.clone();
                set_effects(s, p, "object.directionalFeather", move |fx| {
                    let e = &mut fx.directional_feather;
                    e.on = p2.get("on").and_then(Value::as_bool).unwrap_or(!e.on);
                    match p2.get("widths") {
                        Some(Value::Number(n)) => e.widths = [n.as_f64().unwrap_or(0.0).max(0.0); 4],
                        Some(v @ Value::Array(_)) => {
                            if let Ok(w) = serde_json::from_value::<[f64; 4]>(v.clone()) {
                                e.widths = w.map(|x| x.max(0.0));
                            }
                        }
                        _ => {}
                    }
                    if e.on && e.widths.iter().all(|w| *w <= 0.0) {
                        e.widths = [9.0; 4];
                    }
                })
            }
        ),
        cmd!(
            "object.effects",
            "Effects",
            [],
            None,
            "{effects?: {dropShadow?: {on?, color?, opacity?, angle?, globalLight?, distance?, size?, spread?}, innerShadow?, outerGlow?, innerGlow? {on?, color?, opacity?, size?, choke?, center?, mode? (blend mode: Screen, Multiply, …; Screen by default), technique?: softer|precise}, bevel?, satin?, feather? (width), featherOptions? {choke? (%), corners?: sharp|rounded|diffused}, directionalFeather?, gradientFeather?} (the fields given replace the object's, as the Effects dialog sets them), opacity?: 0..1, blend?, level?: object|fill|stroke|text|graphic (the level effects, opacity and blend go to; with the Type tool and no ids: text), levels?: {object?|fill?|stroke?|text?|graphic?: {effects?, opacity?, blend?}} (several levels at once, each merged as effects, opacity and blend are; not with level or the top-level effects, opacity and blend), globalLight? (the document's global light angle, as an Angle field with Use Global Light sets it), ids?} — every effect at once, one undo step",
            has_selection_or_text,
            effects_all
        ),
        cmd!(
            "object.clearEffects",
            "Clear Effects",
            ["Object", "Effects"],
            None,
            "{level?: object|fill|stroke|text|graphic|all (all: every level loses its effects and becomes Normal 100 %, the Effects panel's Clear All; without level or levels: all with opaque, else the object level, or text with the Type tool and no ids), levels?: [object|fill|stroke|text|graphic…] (several levels at once, one undo step; not with level; a level no target has is skipped), opaque?: bool (the level also becomes Normal 100 %), ids?} — removes a level's effects (the Effects panel's trash button, for every selected level)",
            has_editable_selection_or_text,
            clear_effects
        ),
        cmd!(
            query "object.levels",
            "Effects Levels",
            [],
            None,
            "{content?: bool (the placed graphic, as a Direct Selection of it; default: the selection's), ids?} → {count, available: [level…] (the levels every target has, in Effects panel order), levels: [{level, opacity, blend, effects: [name…], mixed: {opacity, blend, effects}}…] (each level a target has; null where the targets differ)}",
            has_selection_or_text,
            levels_info
        ),
        cmd!(
            "object.feather",
            "Basic Feather",
            ["Object", "Effects"],
            None,
            "{width (0 = off), level?: object|fill|stroke|text|graphic (with the Type tool and no ids: text), ids?}",
            has_selection_or_text,
            |s, p| {
                let w = f64_or(p, "width", 9.0).max(0.0);
                set_effects(s, p, "object.feather", move |fx| fx.feather = w)
            }
        ),
        cmd!("object.content", "Content", ["Object", "Content"], None, "{type: graphic|text|unassigned, ids?}", has_selection, content_type),
        cmd!(
            "object.textFrameOptions",
            "Text Frame Options…",
            ["Object"],
            Some("Cmd+B"),
            "{columns? (1..40), gutter? (pt, 0..15552), inset?: number|[t,l,b,r] (pt, each 0..15552; a list has four sides, null keeps that side), verticalJustification?: top|center|bottom|justify, paragraphSpacingLimit? (pt: Justify adds at most this between paragraphs, the rest between lines), columnsKind?: fixedNumber|fixedWidth|flexibleWidth, columnWidth? (pt, Fixed Width), firstBaseline?: ascent|capHeight|leading|xHeight|emboxHeight|fixed, firstBaselineMin? (pt), autoSize?: off|heightOnly|widthOnly|heightAndWidth|heightAndWidthProportionally, autoSizeReference?: topLeft|topCenter|topRight|leftCenter|center|rightCenter|bottomLeft|bottomCenter|bottomRight (the point that stays put), useMinimumHeight?: bool, minimumHeight? (pt), useMinimumWidth?: bool, minimumWidth? (pt), noLineBreaks?: bool, ignoreWrap?, balanceColumns?, columnRule?: bool, columnRuleWeight? (pt), columnRuleColor? (swatch name), columnRuleTint? (0..1), columnRuleOffset? (pt, horizontal), columnRuleTopInset? (pt), columnRuleBottomInset? (pt), baselineGrid?: {start? (pt), increment? (pt), relativeTo?: page|margin|frame|inset} (the frame's custom baseline grid; fields not given keep the frame's, or come from the document grid; null turns it off), vertical?: bool (sets the story direction of the frames' stories, as Type ▸ Story Direction), ids? (without ids or selected objects: the frame showing the text caret, or every frame holding part of the selected text)}",
            has_selection_or_text,
            text_frame_options
        ),
        cmd!(
            "object.cornerOptions",
            "Corner Options…",
            ["Object"],
            None,
            "{shape: none|rounded|inverseRounded|inset|bevel|fancy, size, corners?: [{shape, size} | null] (4 entries in path order: top-left, top-right, bottom-right, bottom-left; replaces shape and size; null keeps that corner of each object), ids?}",
            has_selection,
            corner_options
        ),
        cmd!(
            "object.textWrap",
            "Text Wrap",
            ["Window"],
            Some("Cmd+Alt+W"),
            "{mode?: none|boundingBox|contour|jumpObject|jumpToNextColumn (boundingBox when absent, unless side, contour, contourPath, insideEdges or threshold is given; null or those: each object's own, unchanged), offset?: number|[t,l,b,r] (a null side keeps each object's own), invert?: bool, side?: bothSides|leftSide|rightSide|towardsSpine|awayFromSpine|largestArea, contour?: boundingBox|graphicFrame|sameAsClipping|alphaChannel|detectEdges|photoshopPath (Image Path: a path saved in a PSD, JPEG or TIFF image), contourPath?: string (photoshopPath: the saved path's name; empty: the image's clipping path, else its first path), insideEdges?: bool (alphaChannel, detectEdges: text may enter transparent or light holes), content?: bool (the placed graphic instead of its frame; default: whether the selection is the frame's content), threshold?: 0..254 (alphaChannel: pixels more opaque count; detectEdges: pixels darker than 255 − threshold over white count; default 25), ids?}; offset or contour drops a custom wrap boundary (imported, or a user-modified path), and so does contourPath on an Image Path wrap (other wraps keep their boundary and path name); another mode drops a user-modified path; returns {changed, warnings}: warnings say why an Image Path contour follows the frame: the linked image isn't loaded, its paths can't be read, it has no saved paths or none of that name, or the path has no closed shape or is too complex to follow",
            has_selection,
            text_wrap
        ),
        cmd!(
            "object.fit",
            "Fitting",
            ["Object", "Fitting"],
            None,
            "{mode: fillProportionally (preserves aspect ratio, covers frame, clips overflow)|fitProportionally (preserves aspect ratio, shows whole image, may leave empty space)|fitContentToFrame (stretches content to frame)|centerContent (keeps current size, positions at fitting alignment)|fitFrameToContent (resizes frame to content), axis?: both|height|width (frame-local sides Fit Frame to Content moves; default both), ref?: 0..8 (reference point 0..=8, row-major from top-left, kept fixed when fitting text frames; default follows vertical justification and the text's alignment), ids?} — a selected anchored graphic supports fitProportionally; locked objects and objects on locked layers are left as they are",
            fit_enabled,
            fit
        ),
        cmd!(
            "object.fittingOptions",
            "Frame Fitting Options…",
            ["Object", "Fitting"],
            None,
            "{autoFit?: bool, fitting?: none|fillProportionally|fitProportionally|fitContentToFrame|centerContent, align?: 0..8 (reference point, 4 = centre), crop?: n | [t, l, b, r] (negative adds space), ids?}",
            has_selection,
            fitting_options
        ),
        cmd!(
            "object.clearFittingOptions",
            "Clear Frame Fitting Options",
            ["Object", "Fitting"],
            None,
            "{ids?} — the frames' fitting options back to the defaults: no auto-fit, no crop amounts, the centre reference point; the content stays where it is",
            has_selection,
            clear_fitting_options
        ),
        cmd!("object.rename", "Rename", [], None, "{id | ids?, name}", has_doc, |s, p| {
            let name = str_param(p, "name").unwrap_or("").to_string();
            set_flag(s, p, move |i| i.name = name.clone(), false)
        }),
        cmd!(
            "edit.stepAndRepeat",
            "Step and Repeat…",
            ["Edit"],
            Some("Cmd+Alt+U"),
            "{count?: 1..1000, dx?, dy?, rows?, columns?, ids?} — copies of the selection (or ids) offset by (dx, dy); a selected ruler guide is copied by `dx` when vertical and by `dy` when horizontal (the other offset is ignored, each distance once so a grid never stacks two copies on one spot, copies stay within 1000000 pt of the spread origin) → {created, guides: [{spread: {kind, index}, page, index}]}; with rows/columns, a grid of at most 1000 cells, and at most 1000 item copies including group contents → {created, ids: the copies}",
            has_selection_or_guides,
            step_and_repeat
        ),
        cmd!("path.create", "Create Path", [], None, "{spread?, anchors: [{p:[x,y], in?:[x,y], out?:[x,y]}], closed?: bool}", has_doc, path_create),
        cmd!(
            "path.appendAnchor",
            "Add Anchor",
            [],
            None,
            "{id, anchor: {p, in?, out?} (spread coords), subpath?: index (default the last), at?: end|start (default end)} — after the subpath's last anchor, or before its first with `at: start`",
            has_doc,
            path_append
        ),
        cmd!(
            "path.setAnchor",
            "Set Anchor",
            [],
            None,
            "{id, subpath?: index (default the last), anchor: index|\"first\"|\"last\", p?, in?, out? (spread coords)} — moves an anchor or its direction lines; with both lines given and collinear it becomes smooth",
            has_doc,
            path_set_anchor
        ),
        cmd!(
            "path.reverse",
            "Reverse Path",
            ["Object", "Paths"],
            None,
            "{ids?, subpath?: index (only that subpath of the first target)} — the anchors run the other way (the end point becomes the start)",
            has_selection,
            path_reverse
        ),
        cmd!("path.close", "Close Path", ["Object", "Paths"], None, "{id, subpath?: index (default every subpath)}", has_doc, path_close),
        cmd!(
            "path.moveAnchors",
            "Move Anchors",
            [],
            None,
            "{id, anchors: [[subpath, index]], dx, dy, handle?: in|out, wrap?: bool, content?: bool} | {points: [[id, subpath, index, dx?, dy?]], dx?, dy?, wrap?: bool, content?: bool} (anchors of several paths, as Direct Selection drags them: one step; a point's own dx, dy win over the shared ones) — spread space; with wrap, the anchors of the objects' text wrap outlines (as object.textWrapPath lists them), which the first edit makes a user-modified path; content prefers a placed graphic's wrap",
            has_doc,
            path_move_anchors
        ),
        cmd!(
            "object.align",
            "Align",
            ["Window", "Object & Layout", "Align"],
            None,
            "{edge: left|hcenter|right|top|vcenter|bottom, to?: selection|keyObject|margins|page|spread (default: keyObject while a key object is set), ids?}",
            has_selection,
            align
        ),
        cmd!(
            "object.distribute",
            "Distribute",
            ["Window", "Object & Layout", "Align"],
            None,
            "{axis: horizontal|vertical, by?: centers|spacing, edge?: top|vcenter|bottom|left|hcenter|right (Distribute Objects: that line of each object; `axis` follows from it), spacing?: points (with edge, the lines this far apart; without edge, the gaps between objects), to?: selection|keyObject|margins|page|spread (default: keyObject while a key object is set), ids?} → without spacing, evenly between the outermost objects, which stay put (the key object moves like any other), or across the margins, page or spread (two objects are enough then); with spacing, from the key object (to: keyObject), which stays put, else from the first object (margins, page and spread then play no part). Locked objects count but stay put; an error when one would have to move to the margins, page or spread, or around the key object",
            has_selection,
            distribute
        ),
        cmd!(
            noundo "tool.polygonSettings",
            "Polygon Settings…",
            [],
            None,
            "{sides?: 3–100, starInset?: 0–100 (%)} → the settings new polygons use",
            super::always,
            |s, p| {
                if let Some(n) = p.get("sides").and_then(Value::as_u64) {
                    s.prefs.polygon_sides = n.clamp(3, 100) as u32;
                }
                if let Some(v) = p.get("starInset").and_then(Value::as_f64) {
                    s.prefs.star_inset = (v / 100.0).clamp(0.0, 1.0);
                }
                Ok(json!({"sides": s.prefs.polygon_sides, "starInset": (s.prefs.star_inset * 100.0).round()}))
            }
        ),
        cmd!(
            "gap.move",
            "Move Gap",
            [],
            None,
            "{at: [x, y] (spread), delta?: pt | dx? | dy?: a drag (the part along the gap's axis counts), spread?} — Gap tool: the gap at `at` between objects (or an object and the page edge) moves by `delta`; the objects on both sides resize → {axis, changed}",
            has_doc,
            gap_move
        ),
        cmd!(
            "frame.grid",
            "Gridify",
            [],
            None,
            "{rect, cols, rows, gutter? (pt, 12), shape?, content?, spread?} — a grid of frames filling `rect` (frame tools: arrow keys while dragging)",
            has_doc,
            |s, p| {
                let rect = rect_param(p, "rect").ok_or_else(|| bad("frame.grid", "missing rect"))?;
                let cols = p.get("cols").and_then(Value::as_u64).unwrap_or(1).clamp(1, 100) as usize;
                let rows = p.get("rows").and_then(Value::as_u64).unwrap_or(1).clamp(1, 100) as usize;
                let gutter = p.get("gutter").and_then(Value::as_f64).unwrap_or(12.0).max(0.0);
                let cw = ((rect.width() - gutter * (cols - 1) as f64) / cols as f64).max(0.5);
                let ch = ((rect.height() - gutter * (rows - 1) as f64) / rows as f64).max(0.5);
                let mut ids = Vec::new();
                for r in 0..rows {
                    for c in 0..cols {
                        let x0 = rect.x0 + c as f64 * (cw + gutter);
                        let y0 = rect.y0 + r as f64 * (ch + gutter);
                        let q = super::with_param(&super::with_param(p, "rect", json!([x0, y0, x0 + cw, y0 + ch])), "caret", json!(false));
                        ids.push(frame_create(s, &q)?["id"].clone());
                    }
                }
                let sel: Vec<ItemId> = ids.iter().filter_map(Value::as_u64).map(ItemId).collect();
                s.doc_mut()?.selection = designcraft_doc::Selection::items(sel);
                Ok(json!({"ids": ids}))
            }
        ),
        cmd!(
            "object.clippingPath",
            "Clipping Path…",
            ["Object", "Clipping Path"],
            None,
            "{type?: alpha|edges (default alpha), threshold?: 0–255 (alpha: opaque above; edges: darker than 255 − threshold counts; default 25), tolerance?: px (2), ids?} — traces the placed graphic and makes the outline the frame (Convert Clipping Path to Frame)",
            has_selection,
            clipping_path
        ),
        cmd!(
            "object.clippingPathOptions",
            "Clipping Path Options…",
            ["Object", "Clipping Path"],
            None,
            "{type?: none, invert?: bool, includeInsideEdges?: bool, ids?} — without type, invert or includeInsideEdges, reports each selected graphic's clipping path ({items: [{id, type: none|detectEdges|alphaChannel|photoshopPath|userModifiedPath, anchors, invert, includeInsideEdges, threshold, tolerance, inset, sourceName}]}); type none removes it, invert shows the graphic outside it instead of inside",
            has_selection,
            clipping_path_options
        ),
        cmd!(
            "object.primaryTextFrame",
            "Primary Text Frame",
            ["Object"],
            None,
            "{on?: bool (default: toggle), ids?} — the selected text frame's story becomes the primary story (Smart Text Reflow adds and removes pages for it)",
            has_selection,
            |s, p| {
                let ids = targets(s, p)?;
                let sid = ids
                    .iter()
                    .find_map(|id| s.doc().ok()?.doc.item(*id)?.text_frame().map(|t| t.story))
                    .ok_or_else(|| bad("object.primaryTextFrame", "select a text frame"))?;
                let cur = s.doc()?.doc.settings.primary_story;
                let on = p.get("on").and_then(Value::as_bool).unwrap_or(cur != Some(sid));
                s.edit(|d, _| {
                    d.settings.primary_story = if on {
                        Some(sid)
                    } else if cur == Some(sid) {
                        None
                    } else {
                        cur
                    };
                    Ok(json!({"primary": on, "story": sid.0}))
                })
            }
        ),
        cmd!(
            "object.attributes",
            "Attributes",
            ["Window", "Output", "Attributes"],
            None,
            "{overprintFill?, overprintStroke?, overprintGap?, nonprinting?: bool, ids?} — Attributes panel",
            has_selection,
            |s, p| {
                let b = |k: &str| p.get(k).and_then(Value::as_bool);
                let (of, os, og, np) = (b("overprintFill"), b("overprintStroke"), b("overprintGap"), b("nonprinting"));
                set_flag(
                    s,
                    p,
                    move |i| {
                        if let Some(v) = of {
                            i.fill.overprint = v;
                        }
                        if let Some(v) = os {
                            i.stroke.overprint = v;
                        }
                        if let Some(v) = og {
                            i.stroke.gap_overprint = v;
                        }
                        if let Some(v) = np {
                            i.nonprinting = v;
                        }
                    },
                    false,
                )
            }
        ),
        cmd!(
            "object.globalLight",
            "Global Light…",
            ["Object", "Effects"],
            None,
            "{angle} — the light angle shared by shadows that use Global Light",
            has_doc,
            |s, p| {
                let a = p.get("angle").and_then(Value::as_f64).ok_or_else(|| bad("object.globalLight", "angle required"))?;
                let a = (a + 180.0).rem_euclid(360.0) - 180.0;
                s.edit(|d, _| {
                    d.settings.global_light = a;
                    Ok(json!({"angle": a}))
                })
            }
        ),
        cmd!(
            "object.label",
            "Script Label",
            ["Window", "Utilities", "Script Label"],
            None,
            "{label, ids?} — free text scripts and agents can find objects by",
            has_selection,
            |s, p| {
                let label = str_param(p, "label").unwrap_or("").to_string();
                set_flag(s, p, move |i| i.label = label.clone(), false)
            }
        ),
        cmd!(
            "object.altText",
            "Object Export Options",
            ["Object"],
            None,
            "{text, ids?} — alternative text for tagged PDF and EPUB",
            has_selection,
            |s, p| {
                let text = str_param(p, "text").unwrap_or("").to_string();
                set_flag(s, p, move |i| i.alt_text = text.clone(), false)
            }
        ),
        cmd!(
            "object.transparencyGroup",
            "Group Transparency",
            [],
            None,
            "{isolate?: bool, knockout?: bool, ids?} — Effects panel: Isolate Blending, Knockout Group",
            has_selection,
            |s, p| {
                let iso = p.get("isolate").and_then(Value::as_bool);
                let ko = p.get("knockout").and_then(Value::as_bool);
                set_flag(
                    s,
                    p,
                    move |i| {
                        if let Some(v) = iso {
                            i.isolate = v;
                        }
                        if let Some(v) = ko {
                            i.knockout = v;
                        }
                    },
                    false,
                )
            }
        ),
        cmd!(query "object.findByLabel", "Find by Script Label", [], None, "{label} → ids of objects whose label is `label`", has_doc, |s, p| {
            let label = str_param(p, "label").unwrap_or("");
            let d = &s.doc()?.doc;
            let mut ids = Vec::new();
            for sp in d.spreads.iter().chain(d.parents.iter()) {
                for it in &sp.items {
                    it.walk(&mut |x| {
                        if x.label == label {
                            ids.push(x.id.0);
                        }
                    });
                }
            }
            Ok(json!({"ids": ids}))
        }),
        cmd!(
            "object.setLayer",
            "Move to Layer",
            [],
            None,
            "{layer, ids?} — a group member moves its whole top-level group",
            has_selection,
            set_layer
        ),
        cmd!(
            "object.reorder",
            "Reorder Objects",
            [],
            None,
            "{ids?, above?: id | below?: id | index?: n (0 = top of the layer), layer?, extract?: bool} — moves the objects (siblings on one spread) in the stacking order: in front of `above` or behind `below` (onto that object's layer), or to `index` in `layer` counted from the top (default: the first object's layer, index 0). Group members stay in their group unless `extract` explicitly moves them from ordinary groups to the spread, preserving spread-space transforms and text stories. Leaves the document (and undo history) alone when nothing would change.",
            has_doc,
            reorder
        ),
    ]
}

/// No objects named and none selected (and no text): fill and stroke go to new shapes.
pub(crate) fn nothing_targeted(s: &Session, p: &Value) -> Result<bool> {
    let st = s.doc()?;
    Ok(p.get("ids").is_none()
        && p.get("id").is_none()
        && st.selection.items.is_empty()
        && st.selection.text.is_none()
        && st.selection.cells.is_none())
}

/// Change the fill and stroke defaults new shapes are drawn with (one undo step).
pub(crate) fn set_new_object(s: &mut Session, f: impl FnOnce(&mut designcraft_doc::NewObjectColors)) -> Result<Value> {
    let current = &s.doc()?.doc.settings.new_object;
    let mut c = current.clone();
    f(&mut c);
    // Defaults that stay as they are record no undo step.
    let changes = c != *current;
    let reply = json!({
        "newObject": {
            "fill": c.fill,
            "fillTint": c.fill_tint,
            "stroke": c.stroke,
            "strokeTint": c.stroke_tint,
            "strokeWeight": c.stroke_weight,
        }
    });
    if changes {
        s.edit(|d, _| {
            d.settings.new_object = c;
            Ok(())
        })?;
    }
    Ok(reply)
}

/// A new shape's fill and stroke: the document's defaults for new objects (a swatch deleted
/// since leaves the shape's own).
fn new_object_colors(d: &designcraft_doc::Document, it: &mut Item) {
    let c = &d.settings.new_object;
    let known = |sw: &str| sw == designcraft_color::swatch::NONE || d.swatches.iter().any(|w| w.name == sw);
    if known(&c.fill) {
        it.fill = Fill { swatch: c.fill.clone(), tint: c.fill_tint, ..it.fill.clone() };
    }
    let mut st = c.to_stroke();
    if !known(&st.swatch) {
        st.swatch = it.stroke.swatch.clone();
        st.tint = it.stroke.tint;
    }
    if !known(&st.gap_swatch) {
        st.gap_swatch = designcraft_color::swatch::NONE.into();
        st.gap_tint = 1.0;
    }
    it.stroke = st;
}

fn frame_create(s: &mut Session, p: &Value) -> Result<Value> {
    let rect = rect_param(p, "rect").ok_or_else(|| bad("frame.create", "missing rect"))?;
    let shape = str_param(p, "shape").unwrap_or("rectangle");
    let content = str_param(p, "content").unwrap_or("graphic");
    let sr = spread_param(p, "frame.create")?;
    let lid = s.doc()?.active_layer;
    let text = super::text_param(p, "text");
    let caret = bool_or(p, "caret", content == "text");
    let vertical = bool_or(p, "vertical", false);
    let sides = p.get("sides").and_then(Value::as_u64).unwrap_or(u64::from(s.prefs.polygon_sides)).clamp(3, 100) as u32;
    let inset = p.get("starInset").and_then(Value::as_f64).map_or(s.prefs.star_inset, |v| v / 100.0).clamp(0.0, 1.0);
    let rect = Rect::new(rect.x0, rect.y0, rect.x1.max(rect.x0 + 0.5), rect.y1.max(rect.y0 + 0.5));
    s.edit(|d, sel| {
        if d.spread(sr).is_none() {
            return Err(bad("frame.create", "no such spread"));
        }
        let (path, sh) = match shape {
            "ellipse" | "oval" => (shapes::ellipse(rect), Shape::Oval),
            "polygon" => (polygon_in(rect, sides, inset), Shape::Polygon),
            _ => (shapes::rectangle(rect), Shape::Rectangle),
        };
        if content == "text" {
            let (id, sid) = d.add_text_frame(sr, rect, lid, &text, ParaFormat { style: d.styles.default_paragraph.clone(), ..Default::default() })?;
            // The default text frame style again on the frame's own shape (its corners follow the
            // shape), and its paragraph styles on the text, as `style.object.apply` gives them.
            let os = d.styles.object_style(&d.styles.default_text_frame).cloned();
            if sh != Shape::Rectangle {
                let reshape = |it: &mut Item| {
                    it.path = path;
                    it.shape = sh;
                    if let Some(os) = &os {
                        os.apply_to(it);
                    }
                };
                if let Some(sp) = d.spread_mut(sr)
                    && let Some(last) = sp.items.last_mut()
                    && last.id == id
                {
                    reshape(Arc::make_mut(last));
                } else if let Some(it) = d.item_mut(id) {
                    reshape(it);
                }
            }
            if let Some(os) = &os
                && os.paragraph_style.is_some()
            {
                let styles = d.styles.clone();
                if let Some(st) = d.story_mut(sid) {
                    os.restyle(&styles, st);
                }
            }
            super::text::set_story_direction(d, &[sid], vertical);
            *sel = if caret {
                Selection::text(TextSel { story: sid, anchor: text.len(), focus: text.len(), frame: Some(id), cell: None })
            } else {
                Selection::items(vec![id])
            };
            return Ok(json!({"id": id.0, "story": sid.0}));
        }
        let id = ItemId(d.alloc());
        let mut it = Item::new(id, lid, sh, path);
        if content == "graphic" {
            it.object_style = d.styles.default_graphic_frame.clone();
            if let Some(os) = d.styles.object_style(&it.object_style) {
                os.apply_to(&mut it);
            }
        } else {
            // Shapes drawn with Rectangle/Ellipse/Polygon get the document's fill and stroke
            // defaults for new objects (no fill and 1 pt black stroke at first).
            it.stroke = Stroke::default();
            new_object_colors(d, &mut it);
        }
        d.insert_item(sr, it, None)?;
        *sel = Selection::items(vec![id]);
        Ok(json!({"id": id.0}))
    })
}

/// A polygon (or, with a star inset, a star with `sides` points) fitted to `r`.
pub(crate) fn polygon_in(r: Rect, sides: u32, inset: f64) -> designcraft_geom::PathData {
    let c = r.center();
    let mut p =
        if inset > 0.0 { shapes::star(Point::ZERO, 1.0, (1.0 - inset).max(0.0), sides, 0.0) } else { shapes::polygon(Point::ZERO, 1.0, sides, 0.0) };
    // Fit the unit polygon's bounds to the rect.
    if let Some(b) = p.bounds() {
        let a = Affine::translate(c.to_vec2())
            * Affine::scale_non_uniform(r.width() / b.width().max(1e-9), r.height() / b.height().max(1e-9))
            * Affine::translate(-b.center().to_vec2());
        p.transform(a);
    }
    p
}

fn line_create(s: &mut Session, p: &Value) -> Result<Value> {
    let a = point_param(p, "a").ok_or_else(|| bad("line.create", "missing a"))?;
    let b = point_param(p, "b").ok_or_else(|| bad("line.create", "missing b"))?;
    let sr = spread_param(p, "line.create")?;
    let lid = s.doc()?.active_layer;
    s.edit(|d, sel| {
        let id = ItemId(d.alloc());
        let mut it = Item::new(id, lid, Shape::GraphicLine, shapes::line(a, b));
        it.stroke = Stroke::default();
        new_object_colors(d, &mut it);
        d.insert_item(sr, it, None)?;
        *sel = Selection::items(vec![id]);
        Ok(json!({"id": id.0}))
    })
}

/// Deep-copy items `ids` from `src` into `dst` spread `to` (fresh ids; text frames get story copies;
/// the styles and swatches they name that `dst` lacks come along, and their tables take the styles of `dst`).
pub fn duplicate_from(dst: &mut Document, src: &Document, ids: &[ItemId], to: SpreadRef, off: Vec2) -> Result<Vec<ItemId>> {
    duplicate_from_across(dst, src, ids, to, off, CopyFrom::SameDocument)
}

/// [`duplicate_from`] for items `src` holds on behalf of the document `from` says: the copies' hyperlinks keep or lose
/// their page and anchor destinations as [`CopyFrom`] says.
pub fn duplicate_from_across(dst: &mut Document, src: &Document, ids: &[ItemId], to: SpreadRef, off: Vec2, from: CopyFrom) -> Result<Vec<ItemId>> {
    duplicate_from_with_story_map(dst, src, ids, to, off, from).map(|c| c.items)
}

/// Where the objects of a copy come from, which decides what their hyperlinks' destinations mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyFrom {
    /// The document the copy lands in: a page or anchor destination still names the same page or anchor, and a link to an
    /// anchor that was copied with it points at the copy's anchor.
    SameDocument,
    /// Another document (a clipboard copy made in one, a placed file or a snippet). A page destination is a page
    /// index of that document and an anchor destination an anchor id of it, so a copy keeps a link only when its
    /// destination is a URL or an address, or an anchor that was copied with it (then pointing at the copy's anchor).
    OtherDocument,
}

/// Deep-copy items `entries` `(id, target_spread, offset)` from `src` into `dst`, sharing one story-ID map
/// so threaded stories and cross-references stay connected across spreads.
pub fn duplicate_from_placed(dst: &mut Document, src: &Document, entries: &[(ItemId, SpreadRef, Vec2)]) -> Result<Vec<ItemId>> {
    duplicate_placed_with_story_map(dst, src, entries, &mut CopiedFieldNames::default(), Links::Copy(CopyFrom::SameDocument)).map(|c| c.items)
}

/// Copy items and retain the complete story-ID map, including stories in nested groups.
pub(super) fn duplicate_from_with_story_map(
    dst: &mut Document,
    src: &Document,
    ids: &[ItemId],
    to: SpreadRef,
    off: Vec2,
    from: CopyFrom,
) -> Result<CopiedItems> {
    let entries: Vec<_> = ids.iter().map(|&id| (id, to, off)).collect();
    duplicate_placed_with_story_map(dst, src, &entries, &mut CopiedFieldNames::default(), Links::Copy(from))
}

/// [`duplicate_from`] for one copy operation made of several calls: `names` carries the form-field names
/// across them, so copied fields that shared a name share their new name in every call.
pub(super) fn duplicate_from_sharing_names(
    dst: &mut Document,
    src: &Document,
    ids: &[ItemId],
    to: SpreadRef,
    off: Vec2,
    names: &mut CopiedFieldNames,
) -> Result<Vec<ItemId>> {
    duplicate_from_sharing_names_across(dst, src, ids, to, off, names, CopyFrom::SameDocument)
}

/// [`duplicate_from_sharing_names`] for items `src` holds on behalf of the document `from` says ([`duplicate_from_across`]).
pub(super) fn duplicate_from_sharing_names_across(
    dst: &mut Document,
    src: &Document,
    ids: &[ItemId],
    to: SpreadRef,
    off: Vec2,
    names: &mut CopiedFieldNames,
    from: CopyFrom,
) -> Result<Vec<ItemId>> {
    let entries: Vec<_> = ids.iter().map(|&id| (id, to, off)).collect();
    duplicate_placed_with_story_map(dst, src, &entries, names, Links::Copy(from)).map(|c| c.items)
}

/// What a copy of items made.
pub(super) struct CopiedItems {
    pub(super) items: Vec<ItemId>,
    /// Each copied story of the source, with its copy.
    pub(super) stories: HashMap<StoryId, StoryId>,
    /// A sentence for each shortcut of a style that came with the copied tables that was not kept.
    pub(super) dropped: Vec<String>,
    /// Each hidden swatch of the source that came under a new name, with its name here.
    pub(super) swatches: std::collections::BTreeMap<String, String>,
}

/// What a copy does with the hyperlinks of the objects and text it copies.
#[derive(Clone, Copy)]
enum Links {
    /// Leave them behind.
    Keep,
    /// Give the copies links of their own ([`copy_hyperlinks`]).
    Copy(CopyFrom),
}

fn duplicate_placed_with_story_map(
    dst: &mut Document,
    src: &Document,
    entries: &[(ItemId, SpreadRef, Vec2)],
    field_names: &mut CopiedFieldNames,
    links: Links,
) -> Result<CopiedItems> {
    let mut out = Vec::new();
    let mut story_map: HashMap<StoryId, StoryId> = HashMap::new();
    let mut item_ids = HashMap::new();
    let mut buttons = Vec::new();
    let items = entries.iter().filter_map(|&(id, ..)| src.item(id)).collect();
    let mut landing = TableLanding::begin(dst, src, &Copied { items, ..Default::default() });
    for &(id, to, off) in entries {
        let Some(it) = src.item(id) else { continue };
        let mut copy = it.clone();
        copy.xf = Affine::translate(off) * copy.xf;
        if !renumber_in(dst, src, &mut copy, &mut story_map, 0, true, &mut item_ids) {
            return Err(designcraft_doc::DocError::Invalid(format!("{id} nests groups or tables too deeply to copy")).into());
        }
        copy.walk(&mut |i| {
            if let Some(b) = &i.button {
                buttons.push((i.id, b.clone()));
            }
        });
        rename_copied_fields(dst, &mut copy, field_names);
        if dst.layer(copy.layer).is_none() {
            copy.layer = dst.default_layer();
        }
        let nid = copy.id;
        dst.insert_item(to, copy, None)?;
        out.push(nid);
    }
    reorder_copied_threads(dst, src, &story_map, &item_ids);
    retarget_copied_xrefs(dst, src, &story_map);
    if let Links::Copy(from) = links {
        let anchors = copied_anchors(dst, src, &story_map);
        copy_hyperlinks(dst, src, &item_ids, &story_map, &anchors, from);
    }
    for new in story_map.values() {
        if let Some(st) = dst.story(*new) {
            story_buttons(st, &mut buttons, 0);
        }
    }
    retarget_copied_buttons(dst, src, &item_ids, &story_map, buttons, &mut field_names.buttons);
    // Objects from another document keep their named swatches (#1743) and text styles; a chord
    // a style here holds stays with it.
    let mut adopted = dst.adopt_styles_and_swatches(src, &out)?;
    super::style::drop_adopted_taken_shortcuts(dst, &adopted);
    let dropped = std::mem::take(&mut landing.dropped);
    landing.settle(dst, &mut adopted, None, story_map.values().copied());
    Ok(CopiedItems { items: out, stories: story_map, dropped, swatches: adopted.swatches })
}

/// Give `dst` copies of the hyperlinks of `src` on the objects `items` maps and in the stories `stories` maps,
/// each with an id of its own and the copy as its source. A destination at an anchor that was copied too (`anchors`
/// gives each such anchor's new id) points at the copy's anchor; other destinations stay. A copy from another document
/// ([`CopyFrom::OtherDocument`]) leaves out a link to a page, or to an anchor that was not copied: those name a page or
/// anchor of the source document, not of `dst`.
pub(crate) fn copy_hyperlinks(
    dst: &mut Document,
    src: &Document,
    items: &HashMap<ItemId, ItemId>,
    stories: &HashMap<StoryId, StoryId>,
    anchors: &HashMap<u64, u64>,
    from: CopyFrom,
) {
    for h in &src.hyperlinks {
        let dest = match (&h.dest, from) {
            (HyperlinkDest::Page(_), CopyFrom::OtherDocument) => continue,
            (HyperlinkDest::Anchor(a), _) => match anchors.get(a) {
                Some(copy) => HyperlinkDest::Anchor(*copy),
                None if from == CopyFrom::OtherDocument => continue,
                None => h.dest.clone(),
            },
            (dest, _) => dest.clone(),
        };
        let source = match &h.source {
            HyperlinkSource::Item { id } => items.get(id).map(|id| HyperlinkSource::Item { id: *id }),
            HyperlinkSource::Text { story, start, end } => {
                stories.get(story).map(|story| HyperlinkSource::Text { story: *story, start: *start, end: *end })
            }
        };
        if let Some(source) = source {
            let id = dst.alloc();
            dst.hyperlinks.push(Hyperlink { id, source, dest, ..h.clone() });
        }
    }
}

/// Give each form field in the copy `it` (and in the groups below it) a name no field of `dst` has, so the copy
/// is a field of its own in the exported PDF: viewers treat fields of one name as one field and fill them together.
/// `names` holds `dst`'s names once read and gains the new ones. Copied fields that shared a name keep sharing one:
/// the new name is chosen once per old name for the whole copy, so fields linked on purpose stay linked.
pub(in crate::cmd) fn rename_copied_fields(dst: &Document, it: &mut Item, names: &mut CopiedFieldNames) {
    fn has_field(it: &Item) -> bool {
        let mut found = false;
        it.walk(&mut |i| found |= i.form_field.is_some());
        found
    }
    fn rename(it: &mut Item, taken: &mut HashSet<String>, renamed: &mut HashMap<String, String>) {
        if let Some(f) = it.form_field.as_mut() {
            let new = match renamed.get(&f.name) {
                Some(new) => new.clone(),
                None => {
                    let new = unique_field_name(&f.name, taken);
                    taken.insert(new.clone());
                    renamed.insert(f.name.clone(), new.clone());
                    new
                }
            };
            f.name = new;
        }
        for c in it.children_mut().into_iter().flatten() {
            rename(Arc::make_mut(c), taken, renamed);
        }
    }
    if !has_field(it) {
        return;
    }
    let taken = names.taken.get_or_insert_with(|| {
        let mut names = HashSet::new();
        for sp in dst.spreads.iter().chain(dst.parents.iter()) {
            for item in &sp.items {
                item.walk(&mut |i| names.extend(i.form_field.as_ref().map(|f| f.name.clone())));
            }
        }
        names
    });
    rename(it, taken, &mut names.renamed);
}

/// What the calls of one copy operation share. The form-field names it works with: `dst`'s own names (read once,
/// when a copy first carries a field, and gaining each new name) and the new name given to each old name. And what
/// the copies' button actions are retargeted from ([`retarget_copied_buttons`]).
#[derive(Default)]
pub(in crate::cmd) struct CopiedFieldNames {
    taken: Option<HashSet<String>>,
    renamed: HashMap<String, String>,
    buttons: CopiedButtons,
}

impl CopiedFieldNames {
    /// For one copy of objects from `source`.
    pub(in crate::cmd) fn from_source(source: CopySource) -> Self {
        CopiedFieldNames { buttons: CopiedButtons { source, ..CopiedButtons::default() }, ..CopiedFieldNames::default() }
    }

    /// How many button actions the copies lost: across documents, those whose objects weren't copied with them,
    /// and destinations in a source document that was never saved.
    pub(in crate::cmd) fn dropped_actions(&self) -> usize {
        self.buttons.dropped
    }
}

/// `result` with `droppedActions` when the copies lost button actions.
pub(in crate::cmd) fn with_dropped_actions(mut result: Value, copy: &CopiedFieldNames) -> Value {
    if let Some(fields) = result.as_object_mut().filter(|_| copy.dropped_actions() > 0) {
        fields.insert("droppedActions".into(), json!(copy.dropped_actions()));
    }
    result
}

/// Where copied objects come from, which decides what their button actions keep.
#[derive(Clone, Debug, Default)]
pub(in crate::cmd) enum CopySource {
    /// The document they are copied into: an object or anchor an action names that wasn't copied stays named.
    #[default]
    SameDocument,
    /// The document they are copied into, saved in another folder since: as [`CopySource::SameDocument`], with the
    /// relative paths to other files, which name them from `from_dir`, rewritten as from another document.
    SavedElsewhere { from_dir: std::path::PathBuf, to_doc: Option<String> },
    /// Another document: an object an action names that wasn't copied is left out of the copy, and a destination
    /// in it becomes one in `document` (the source as a Go To Destination action names it; `None` when it was
    /// never saved), by the name `anchors` gives its anchor. A path to another file, which a relative one names from
    /// `from_dir` (the source's folder; `None` when it was never saved), becomes the one `to_doc`, the file copied
    /// into, stores for that file.
    OtherDocument { document: Option<String>, anchors: HashMap<u64, String>, from_dir: Option<std::path::PathBuf>, to_doc: Option<String> },
}

/// The button side of one copy operation, gathered across its calls: a call may copy one object, and a button
/// copied in one call can name an object a later call copies.
#[derive(Default)]
struct CopiedButtons {
    source: CopySource,
    /// Every item copied so far, original id to copy id.
    items: HashMap<ItemId, ItemId>,
    /// Every text anchor copied so far, original id to copy id.
    anchors: HashMap<u64, u64>,
    /// Each copy that is a button or form field with actions, with the button its original has.
    copies: Vec<(ItemId, designcraft_doc::Button)>,
    /// The actions the latest retargeting left out, over all the copies.
    dropped: usize,
}

impl CopySource {
    /// Objects copied from `src`, another document saved at `path` (`None`: never saved), into the document saved
    /// at `dst_path`.
    pub(in crate::cmd) fn other(src: &Document, path: Option<&str>, dst_path: Option<&str>) -> Self {
        Self::other_with_anchors(anchor_names(src), path, dst_path)
    }

    /// [`CopySource::other`] for a source known by its anchors, id to name.
    fn other_with_anchors(anchors: HashMap<u64, String>, path: Option<&str>, dst_path: Option<&str>) -> Self {
        CopySource::OtherDocument {
            document: path.map(|p| super::buttons::document_ref(p, dst_path)),
            anchors,
            from_dir: path.and_then(|p| std::path::absolute(p).ok()).and_then(|p| p.parent().map(std::path::Path::to_path_buf)),
            to_doc: dst_path.map(str::to_string),
        }
    }
}

/// The text anchors of `doc`, id to name.
pub(in crate::cmd) fn anchor_names(doc: &Document) -> HashMap<u64, String> {
    doc.stories.values().flat_map(|story| story.anchors.iter()).map(|a| (a.id, a.name.clone())).collect()
}

/// [`duplicate_from_placed`] for objects from another document, with all the copy made. Their button actions keep only what was copied with them (see
/// [`CopySource::OtherDocument`]). `op` is the whole operation's ([`CopiedFieldNames::from_source`]): one shared
/// by several calls lets a button copied in one name an object a later one copies, and counts what was left out.
pub(super) fn duplicate_from_other_with_story_map(
    dst: &mut Document,
    src: &Document,
    entries: &[(ItemId, SpreadRef, Vec2)],
    op: &mut CopiedFieldNames,
) -> Result<CopiedItems> {
    duplicate_placed_with_story_map(dst, src, entries, op, Links::Keep)
}

/// [`duplicate_from_other_with_story_map`] for a copy that brings the hyperlinks of its objects and text along as
/// [`CopyFrom`] says (a placed file or a snippet); moving pages to another document leaves theirs behind.
pub(super) fn duplicate_from_other_across(
    dst: &mut Document,
    src: &Document,
    entries: &[(ItemId, SpreadRef, Vec2)],
    op: &mut CopiedFieldNames,
    from: CopyFrom,
) -> Result<CopiedItems> {
    duplicate_placed_with_story_map(dst, src, entries, op, Links::Copy(from))
}

/// Where the objects on the session's clipboard came from. Only the document a copy made in this session was made
/// in, still open and not reverted, is [`CopySource::SameDocument`] ([`CopySource::SavedElsewhere`] after a Save As to
/// another folder); any other, its file opened again or open twice included, is another document, as its ids may have
/// been given to other objects. A copy made in this session names its source by the source's file and anchors as they
/// were at the copy, also when it comes back from the system clipboard
/// ([`ClipOrigin::is_of`](crate::clipboard::ClipOrigin::is_of)). A clipping from another process keeps its document's
/// creation time and title, and an open document with both (the active one first: a file open twice has two) gives its
/// file and anchors; with none, it is a document that was never saved.
pub(in crate::cmd) fn clip_source(s: &Session) -> CopySource {
    let to_doc = s.active().and_then(|a| a.path.as_deref());
    let unknown = || CopySource::other_with_anchors(HashMap::new(), None, to_doc);
    let Some(clip) = &s.clipboard else { return unknown() };
    if let Some(origin) = s.clip_origin.as_ref().filter(|o| o.is_of(clip)) {
        if s.active().is_some_and(|st| st.uid == origin.uid && st.identity_epoch == origin.epoch) {
            let moved = origin.path.as_deref().zip(to_doc).and_then(|(from, to)| super::buttons::folder_left(from.as_ref(), to.as_ref()));
            return match moved {
                Some(from_dir) => CopySource::SavedElsewhere { from_dir, to_doc: to_doc.map(str::to_string) },
                None => CopySource::SameDocument,
            };
        }
        // The clipping's relative paths and anchors are as they were at the copy, even if the source has been saved
        // elsewhere since.
        return CopySource::other_with_anchors(origin.anchors.clone(), origin.path.as_deref(), to_doc);
    }
    let mut matching = s.docs.iter().enumerate().filter(|(_, st)| st.doc.created == clip.doc.created && st.doc.title == clip.doc.title);
    let from = matching.clone().find(|(i, _)| Some(*i) == s.active).or_else(|| matching.next());
    match from {
        Some((_, st)) => CopySource::other(&st.doc, st.path.as_deref(), to_doc),
        None => unknown(),
    }
}

/// The buttons of the objects anchored in `st` (and in its table cells and notes, down to [`MAX_COPY_DEPTH`]
/// levels), each with its id.
fn story_buttons(st: &Story, out: &mut Vec<(ItemId, designcraft_doc::Button)>, depth: usize) {
    for o in &st.objects {
        o.item.walk(&mut |i| {
            if let Some(b) = &i.button {
                out.push((i.id, b.clone()));
            }
        });
    }
    if depth >= MAX_COPY_DEPTH {
        return;
    }
    for t in st.tables.values() {
        for c in &t.cells {
            story_buttons(&c.text, out, depth + 1);
        }
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        story_buttons(&n.text, out, depth + 1);
    }
}

/// Point the button actions of the copies made so far in this operation at the copies of the objects and text
/// anchors they name, after each call: `item_ids` and `stories` are this call's copies, `found` its copied buttons
/// with their actions as the originals have them. What wasn't copied stays named within one document; from another
/// document it is left out (and so is a Show/Hide action left with no object), and a destination becomes one in the
/// source file. Each copy's actions are worked out again from its original's, so a later call can complete them.
fn retarget_copied_buttons(
    dst: &mut Document,
    src: &Document,
    item_ids: &HashMap<ItemId, ItemId>,
    stories: &HashMap<StoryId, StoryId>,
    found: Vec<(ItemId, designcraft_doc::Button)>,
    op: &mut CopiedButtons,
) {
    op.items.extend(item_ids.iter().map(|(old, new)| (*old, *new)));
    op.anchors.extend(copied_anchors(dst, src, stories));
    op.copies.extend(found);
    if op.copies.is_empty() {
        return;
    }
    let mut dropped = 0;
    let mut buttons: HashMap<ItemId, designcraft_doc::Button> = HashMap::new();
    for (copy, original) in &op.copies {
        let mut b = designcraft_doc::Button::default();
        for e in &original.events {
            let mut list = Vec::new();
            for entry in &e.actions {
                match retarget_action(&entry.action, op) {
                    Some(action) => list.push(designcraft_doc::ActionEntry { action, enabled: entry.enabled }),
                    None => dropped += 1,
                }
            }
            b.set_actions(e.event, list);
        }
        buttons.insert(*copy, b);
    }
    op.dropped = dropped;
    dst.update_placed_items(
        |it| buttons.contains_key(&it.id),
        |it| {
            if let Some(b) = buttons.get(&it.id) {
                it.button = Some(b.clone());
            }
        },
    );
}

/// `a` as its copy holds it ([`retarget_copied_buttons`]); `None` when the copy loses it.
fn retarget_action(a: &designcraft_doc::ButtonAction, op: &CopiedButtons) -> Option<designcraft_doc::ButtonAction> {
    use designcraft_doc::{ButtonAction, VisibilityTarget};
    let same_document = matches!(op.source, CopySource::SameDocument | CopySource::SavedElsewhere { .. });
    // An object the action names: its copy, else itself within one document.
    let object = |id: &ItemId| op.items.get(id).copied().or(same_document.then_some(*id));
    // A path to another file, as the file copied into names that file.
    let rebased = |path: &str| match &op.source {
        CopySource::SameDocument => path.to_string(),
        CopySource::OtherDocument { from_dir, to_doc, .. } => super::buttons::incoming_file_ref(path, from_dir.as_deref(), to_doc.as_deref()),
        CopySource::SavedElsewhere { from_dir, to_doc } => super::buttons::incoming_file_ref(path, Some(from_dir), to_doc.as_deref()),
    };
    Some(match a {
        ButtonAction::ShowHide { targets } => {
            let kept: Vec<VisibilityTarget> = targets.iter().filter_map(|t| Some(VisibilityTarget { id: object(&t.id)?, show: t.show })).collect();
            if kept.is_empty() && !targets.is_empty() {
                return None;
            }
            ButtonAction::ShowHide { targets: kept }
        }
        ButtonAction::GoToState { object: o, state } => ButtonAction::GoToState { object: object(o)?, state: *state },
        ButtonAction::GoToNextState { object: o, wrap } => ButtonAction::GoToNextState { object: object(o)?, wrap: *wrap },
        ButtonAction::GoToPreviousState { object: o, wrap } => ButtonAction::GoToPreviousState { object: object(o)?, wrap: *wrap },
        ButtonAction::GoToDestination { anchor, document, anchor_name, zoom } if document.is_empty() => {
            if let Some(copy) = op.anchors.get(anchor) {
                ButtonAction::GoToDestination { anchor: *copy, document: String::new(), anchor_name: anchor_name.clone(), zoom: *zoom }
            } else {
                match &op.source {
                    CopySource::SameDocument | CopySource::SavedElsewhere { .. } => a.clone(),
                    CopySource::OtherDocument { document, anchors, .. } => {
                        let name = anchors.get(anchor).filter(|n| !n.is_empty()).or(Some(anchor_name).filter(|n| !n.is_empty()))?;
                        ButtonAction::GoToDestination { anchor: 0, document: document.clone()?, anchor_name: name.clone(), zoom: *zoom }
                    }
                }
            }
        }
        ButtonAction::GoToDestination { anchor, document, anchor_name, zoom } => {
            ButtonAction::GoToDestination { anchor: *anchor, document: rebased(document), anchor_name: anchor_name.clone(), zoom: *zoom }
        }
        ButtonAction::OpenFile { path } => ButtonAction::OpenFile { path: rebased(path) },
        other => other.clone(),
    })
}

/// `name` when `taken` lacks it, else the next free name that counts on from its trailing number
/// ("Name" → "Name 2", "text_1" → "text_2").
pub(super) fn unique_field_name(name: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(name) {
        return name.to_string();
    }
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &name[stem.len()..];
    let plain = (format!("{} ", name.trim_end()), 2);
    let (mut stem, mut n) = match digits.parse::<u64>().ok().filter(|_| !digits.is_empty()) {
        Some(n) => n.checked_add(1).map_or_else(|| plain.clone(), |n| (stem.to_string(), n)),
        None => plain.clone(),
    };
    loop {
        let candidate = format!("{stem}{n}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        // A counter at u64::MAX continues as "{name} 2", "{name} 3", ...
        (stem, n) = match n.checked_add(1) {
            Some(next) => (stem, next),
            None => plain.clone(),
        };
    }
}

/// Groups, and tables and notes in table cells, nesting deeper than this are not copied: [`renumber`] reports them.
const MAX_COPY_DEPTH: usize = 64;

/// The id to reference in `dst` for asset `id` of `src`. When `src` lacks the asset (a missing graphic), the reference
/// gets a fresh id from `dst`, so it stays missing: `src`'s id may already name, or later be allocated to, another
/// image in `dst`.
fn adopt_or_dangle(dst: &mut Document, src: &Document, id: AssetId) -> AssetId {
    dst.adopt_asset(src, id).unwrap_or_else(|| AssetId(dst.alloc()))
}

/// Give `it` (an item of `src`) fresh ids from `dst`, with copies of its stories and the assets it uses. `stories` maps
/// the stories of `src` copied so far to their copies. After the last call with the same `stories`,
/// [`retarget_copied_xrefs`] points the copies' cross-references at the copied anchors. False when its groups, or the
/// tables and notes in the table cells of its stories, nest deeper than [`MAX_COPY_DEPTH`]: the items and tables below
/// that keep their ids, and the copy must not be used.
#[must_use = "false means the copy is incomplete and must not be inserted"]
pub(crate) fn renumber(dst: &mut Document, src: &Document, it: &mut Item, stories: &mut HashMap<StoryId, StoryId>) -> bool {
    renumber_in(dst, src, it, stories, 0, true, &mut HashMap::new())
}

/// Preserve source thread order after all copied frames have received new ids.
pub(crate) fn reorder_copied_threads(dst: &mut Document, src: &Document, stories: &HashMap<StoryId, StoryId>, ids: &HashMap<ItemId, ItemId>) {
    for (old, new) in stories {
        if let (Some(source), Some(copy)) = (src.story(*old), dst.story_mut(*new)) {
            let frames: Vec<_> = source.frames.iter().filter_map(|id| ids.get(id).copied()).collect();
            if !frames.is_empty() {
                copy.frames = frames;
            }
        }
    }
}

/// Renumber several copied items together so their source thread order can be restored. `ids` gains each
/// original item id with its copy's.
pub(crate) fn renumber_items(
    dst: &mut Document,
    src: &Document,
    items: &mut [Item],
    stories: &mut HashMap<StoryId, StoryId>,
    ids: &mut HashMap<ItemId, ItemId>,
    from: CopyFrom,
) -> bool {
    let mut complete = true;
    for item in items {
        complete &= renumber_in(dst, src, item, stories, 0, true, ids);
    }
    reorder_copied_threads(dst, src, stories, ids);
    let anchors = copied_anchors(dst, src, stories);
    copy_hyperlinks(dst, src, ids, stories, &anchors, from);
    complete
}

/// Point the button actions of objects pasted into text at the copies of what they name, as a paste on the page
/// does ([`retarget_copied_buttons`]). `copies` are the pasted items as [`renumber_items`] left them, now anchored
/// in `dst`; `ids` and `stories` are its maps.
pub(in crate::cmd) fn retarget_pasted_buttons(
    dst: &mut Document,
    src: &Document,
    copies: &[Item],
    ids: &HashMap<ItemId, ItemId>,
    stories: &HashMap<StoryId, StoryId>,
    op: &mut CopiedFieldNames,
) {
    let mut buttons = Vec::new();
    for it in copies {
        it.walk(&mut |i| {
            if let Some(b) = &i.button {
                buttons.push((i.id, b.clone()));
            }
        });
    }
    for new in stories.values() {
        if let Some(st) = dst.story(*new) {
            story_buttons(st, &mut buttons, 0);
        }
    }
    retarget_copied_buttons(dst, src, ids, stories, buttons, &mut op.buttons);
}

/// Point the button actions of the copies one operation made within a document at the copies of what they name
/// ([`retarget_copied_buttons`]), for an operation that gives its copies their ids itself, once after its last copy.
/// `ids` maps every copied item to its copy (anchored objects included), `stories` every copied story, and `anchors`
/// the copied text anchors that a story copy's anchor list doesn't pair by position (those in table cells and notes).
pub(in crate::cmd) fn retarget_buttons_of_copies(
    dst: &mut Document,
    src: &Document,
    ids: &HashMap<ItemId, ItemId>,
    stories: &HashMap<StoryId, StoryId>,
    anchors: &HashMap<u64, u64>,
) {
    let copies: HashSet<ItemId> = ids.values().copied().collect();
    let found: Vec<_> = dst.placed_items().into_iter().filter(|i| copies.contains(&i.id)).filter_map(|i| Some((i.id, i.button.clone()?))).collect();
    let mut op = CopiedButtons { anchors: anchors.clone(), ..CopiedButtons::default() };
    retarget_copied_buttons(dst, src, ids, stories, found, &mut op);
}

/// Point the actions of the buttons `on` at the objects that stand in for the ones they name: `now` maps an object
/// to the one to name instead. An object `now` lacks stays named. A Show/Hide action lists each object once (the
/// later entry wins) and never its own button.
pub(in crate::cmd) fn retarget_buttons(dst: &mut Document, on: &HashSet<ItemId>, now: &HashMap<ItemId, ItemId>) {
    use designcraft_doc::{ButtonAction, VisibilityTarget};
    let op = CopiedButtons { items: now.clone(), ..CopiedButtons::default() };
    let stale = |it: &Item| {
        on.contains(&it.id) && it.button.iter().flat_map(|b| &b.events).flat_map(|e| &e.actions).any(|entry| names_any(&entry.action, now))
    };
    dst.update_placed_items(stale, |it| {
        let own = it.id;
        for entry in it.button.iter_mut().flat_map(|b| &mut b.events).flat_map(|e| &mut e.actions) {
            let Some(mut action) = names_any(&entry.action, now).then(|| retarget_action(&entry.action, &op)).flatten() else { continue };
            if let ButtonAction::ShowHide { targets } = &mut action {
                let mut once: Vec<VisibilityTarget> = Vec::with_capacity(targets.len());
                for t in targets.iter().filter(|t| t.id != own) {
                    once.retain(|o| o.id != t.id);
                    once.push(*t);
                }
                *targets = once;
            }
            entry.action = action;
        }
    });
}

/// Whether `a` names one of the objects `ids` maps.
fn names_any(a: &designcraft_doc::ButtonAction, ids: &HashMap<ItemId, ItemId>) -> bool {
    use designcraft_doc::ButtonAction as A;
    match a {
        A::ShowHide { targets } => targets.iter().any(|t| ids.contains_key(&t.id)),
        A::GoToState { object, .. } | A::GoToNextState { object, .. } | A::GoToPreviousState { object, .. } => ids.contains_key(object),
        _ => false,
    }
}

/// [`renumber`] for an item `depth` groups deep. `adopt` is false inside a story copy, whose asset references the copy
/// has already adopted.
#[must_use = "false means the copy is incomplete and must not be inserted"]
#[allow(clippy::too_many_arguments)]
fn renumber_in(
    dst: &mut Document,
    src: &Document,
    it: &mut Item,
    stories: &mut HashMap<StoryId, StoryId>,
    depth: usize,
    adopt: bool,
    ids: &mut HashMap<ItemId, ItemId>,
) -> bool {
    let old = it.id;
    it.id = ItemId(dst.alloc());
    ids.insert(old, it.id);
    let my_id = it.id;
    if adopt
        && let Some(m) = it.media.as_mut()
        && let Some(p) = m.poster
    {
        m.poster = Some(adopt_or_dangle(dst, src, p));
    }
    match &mut it.content {
        Content::Text(tf) => {
            let mut complete = true;
            let new_sid = match stories.get(&tf.story) {
                Some(n) => *n,
                None => {
                    let n = StoryId(dst.alloc());
                    let mut st = src.story(tf.story).cloned().unwrap_or_else(|| Story::new(n));
                    st.id = n;
                    let marked = renumber_marks(dst, &mut st);
                    let mut assets = HashMap::new();
                    for a in designcraft_doc::story_asset_refs(&st) {
                        let na = adopt_or_dangle(dst, src, a);
                        if na != a {
                            assets.insert(a, na);
                        }
                    }
                    designcraft_doc::remap_story_assets(&mut st, &assets);
                    st.frames.clear();
                    // Mapped first: the map is the seen-set that stops story recursion.
                    stories.insert(tf.story, n);
                    complete = renumber_anchored(dst, src, &mut st, stories, depth + 1, ids) && marked;
                    dst.stories.insert(n, Arc::new(st));
                    n
                }
            };
            tf.story = new_sid;
            if let Some(st) = dst.story_mut(new_sid) {
                st.frames.push(my_id);
            }
            return complete;
        }
        Content::Graphic(g) => {
            if adopt {
                g.asset = adopt_or_dangle(dst, src, g.asset);
            }
        }
        Content::Group { items } => {
            if depth >= MAX_COPY_DEPTH {
                return false;
            }
            let mut complete = true;
            for c in items.iter_mut() {
                complete &= renumber_in(dst, src, Arc::make_mut(c), stories, depth + 1, adopt, ids);
            }
            return complete;
        }
        Content::Unassigned => {}
    }
    true
}

/// Give the text anchors and tables of `st`, a new copy of a story, ids of their own (anchors from the story's id,
/// tables from `dst`), as do the tables in the stories of its table cells and notes down to [`MAX_COPY_DEPTH`] levels.
/// The copy's paragraphs follow its tables. False when tables or notes in table cells nest deeper than
/// [`MAX_COPY_DEPTH`]: the tables below that keep their ids, and the copy must not be used.
#[must_use = "false means the copy is incomplete and must not be inserted"]
fn renumber_marks(dst: &mut Document, st: &mut Story) -> bool {
    let base = st.id.0 << 24;
    for (k, a) in (1..).zip(st.anchors.iter_mut()) {
        Arc::make_mut(a).id = base + k;
    }
    renumber_tables(dst, st, 0)
}

/// Point the cross-references in the story copies in `dst` that `stories` maps at the copies of their destinations
/// where [`renumber`] copied those, in one pass after the last copy. Other cross-references keep their destination.
pub(crate) fn retarget_copied_xrefs(dst: &mut Document, src: &Document, stories: &HashMap<StoryId, StoryId>) {
    let anchors = copied_anchors(dst, src, stories);
    if !anchors.is_empty() {
        retarget_copies(dst, src, stories, &anchors);
    }
}

/// The anchor ids of the stories of `src` that `stories` maps, each to the id of its copy's anchor in `dst`.
fn copied_anchors(dst: &Document, src: &Document, stories: &HashMap<StoryId, StoryId>) -> HashMap<u64, u64> {
    let mut anchors = HashMap::new();
    for (old, new) in stories {
        if let (Some(o), Some(n)) = (src.story(*old), dst.story(*new)) {
            anchors.extend(o.anchors.iter().zip(&n.anchors).map(|(a, b)| (a.id, b.id)));
        }
    }
    anchors
}

/// Point the cross-references in the copies in `dst` that `stories` lists at the anchors `anchors` gives for their
/// targets. Each copy's targets are found again from its original: a new anchor id can be another original's.
fn retarget_copies(dst: &mut Document, src: &Document, stories: &HashMap<StoryId, StoryId>, anchors: &HashMap<u64, u64>) {
    for (old, new) in stories {
        if let (Some(o), Some(copy)) = (src.story(*old), dst.story_mut(*new)) {
            retarget_xrefs(copy, o, anchors, 0);
        }
    }
}

/// Give the tables of `st`, and those in the stories of their cells and of the notes of `st` down to
/// [`MAX_COPY_DEPTH`] levels, new ids from `dst`, each story's in the order of their old ids, and point the stories'
/// paragraphs at them. False when the stories below that depth hold tables or notes.
#[must_use = "false means the copy is incomplete and must not be inserted"]
fn renumber_tables(dst: &mut Document, st: &mut Story, depth: usize) -> bool {
    let mut tables = HashMap::new();
    for (old, mut table) in std::mem::take(&mut st.tables) {
        let id = dst.alloc();
        Arc::make_mut(&mut table).id = id;
        tables.insert(old, id);
        st.tables.insert(id, table);
    }
    for pf in &mut st.paras {
        pf.table = pf.table.map(|t| tables.get(&t).copied().unwrap_or(t));
        pf.caption_of = pf.caption_of.and_then(|t| tables.get(&t).copied());
    }
    if depth >= MAX_COPY_DEPTH {
        // The stories below keep the ids of their tables, so the copy is incomplete when they hold tables or notes.
        let leaf = |s: &Story| s.tables.is_empty() && s.notes.is_empty() && s.endnotes.is_empty();
        return st.tables.values().all(|t| t.cells.iter().all(|c| leaf(&c.text))) && st.notes.iter().chain(&st.endnotes).all(|n| leaf(&n.text));
    }
    let mut complete = true;
    for t in st.tables.values_mut() {
        for c in &mut Arc::make_mut(t).cells {
            complete &= renumber_tables(dst, &mut c.text, depth + 1);
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        complete &= renumber_tables(dst, &mut Arc::make_mut(n).text, depth + 1);
    }
    complete
}

/// Point the cross-references in `copy`, a copy of `orig`, and in the stories of its table cells and notes down to
/// [`MAX_COPY_DEPTH`] levels, at the anchors `map` gives for the targets of the matching references in `orig`.
fn retarget_xrefs(copy: &mut Story, orig: &Story, map: &HashMap<u64, u64>, depth: usize) {
    for (x, o) in copy.xrefs.iter_mut().zip(&orig.xrefs) {
        let target = map.get(&o.target).copied().unwrap_or(o.target);
        if x.target != target {
            Arc::make_mut(x).target = target;
        }
    }
    if depth >= MAX_COPY_DEPTH {
        return;
    }
    // Copied tables have new ids, given in the order of the old ones, so the two maps list them in the same order.
    for (t, o) in copy.tables.values_mut().zip(orig.tables.values()) {
        for (c, oc) in Arc::make_mut(t).cells.iter_mut().zip(&o.cells) {
            retarget_xrefs(&mut c.text, &oc.text, map, depth + 1);
        }
    }
    for (n, o) in copy.notes.iter_mut().zip(&orig.notes).chain(copy.endnotes.iter_mut().zip(&orig.endnotes)) {
        retarget_xrefs(&mut Arc::make_mut(n).text, &o.text, map, depth + 1);
    }
}

/// Fresh ids for the objects anchored in story copy `st`, its table cells, footnotes and endnotes down to
/// [`MAX_COPY_DEPTH`] levels (#1522), each `depth` levels deep. False when one of them nests groups deeper than
/// [`MAX_COPY_DEPTH`], or when the stories below that level hold anchored objects, tables or notes.
#[must_use = "false means the copy is incomplete and must not be inserted"]
fn renumber_anchored(
    dst: &mut Document,
    src: &Document,
    st: &mut Story,
    stories: &mut HashMap<StoryId, StoryId>,
    depth: usize,
    ids: &mut HashMap<ItemId, ItemId>,
) -> bool {
    let complete = renumber_anchored_in(dst, src, st, stories, depth, 0, ids);
    if complete {
        remap_copied_captions(st, ids, 0);
    }
    complete
}

/// Remap explicit captions after every anchored item in the bounded story copy has a fresh id.
fn remap_copied_captions(st: &mut Story, ids: &HashMap<ItemId, ItemId>, level: usize) {
    for o in &mut st.objects {
        let obj = Arc::make_mut(o);
        obj.caption_id = obj.caption_id.and_then(|id| ids.get(&id).copied());
    }
    if level >= MAX_COPY_DEPTH {
        return;
    }
    for t in st.tables.values_mut() {
        for c in &mut Arc::make_mut(t).cells {
            remap_copied_captions(&mut c.text, ids, level + 1);
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        remap_copied_captions(&mut Arc::make_mut(n).text, ids, level + 1);
    }
}

/// [`renumber_anchored`] for a story `level` table cells and notes below the story copy.
#[must_use = "false means the copy is incomplete and must not be inserted"]
#[allow(clippy::too_many_arguments)]
fn renumber_anchored_in(
    dst: &mut Document,
    src: &Document,
    st: &mut Story,
    stories: &mut HashMap<StoryId, StoryId>,
    depth: usize,
    level: usize,
    ids: &mut HashMap<ItemId, ItemId>,
) -> bool {
    let mut complete = true;
    for o in &mut st.objects {
        complete &= renumber_in(dst, src, &mut Arc::make_mut(o).item, stories, depth, false, ids);
    }
    if level >= MAX_COPY_DEPTH {
        let leaf = |s: &Story| s.objects.is_empty() && s.tables.is_empty() && s.notes.is_empty() && s.endnotes.is_empty();
        return complete
            && st.tables.values().all(|t| t.cells.iter().all(|c| leaf(&c.text)))
            && st.notes.iter().chain(&st.endnotes).all(|n| leaf(&n.text));
    }
    for t in st.tables.values_mut() {
        for c in &mut Arc::make_mut(t).cells {
            complete &= renumber_anchored_in(dst, src, &mut c.text, stories, depth, level + 1, ids);
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        complete &= renumber_anchored_in(dst, src, &mut Arc::make_mut(n).text, stories, depth, level + 1, ids);
    }
    complete
}

/// Whether `root` has at least one leaf contributing to its bounds (across all children and
/// states, matching `Item::bounds`) and every such leaf is in `moved` (or descends from an id
/// in `moved`). When true for a Flex Layout child group, moving `moved` rigidly translates the
/// whole child, which Flex Layout will snap back unless the container reorders.
fn all_leaves_covered(root: &Item, moved: &HashSet<ItemId>) -> bool {
    let mut stack = vec![root];
    let mut any = false;
    while let Some(it) = stack.pop() {
        if moved.contains(&it.id) {
            any = true;
            continue;
        }
        if it.is_group() {
            stack.extend(it.children().iter().map(Arc::as_ref));
        } else if it.path.bounds().is_some() {
            return false;
        }
    }
    any
}

fn transform_move(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "transform.move";
    let mut ids = targets(s, p)?;
    let (dx, dy) = (f64_or(p, "dx", 0.0), f64_or(p, "dy", 0.0));
    let copy = bool_or(p, "copy", false);
    let explicit = p.get("ids").is_some() || p.get("id").is_some();
    // Duplicating copies the frame; moving a content selection moves what the frame holds.
    let content = p.get("content").and_then(Value::as_bool).unwrap_or(!explicit && !copy && s.doc()?.selection.content);
    if !copy {
        // A locked object stays where it is, on its own spread; with nothing else to move there is no undo step.
        let doc = &s.doc()?.doc;
        ids.retain(|id| doc.item(*id).is_none_or(|it| !it.locked));
        if ids.is_empty() {
            return Ok(json!({"moved": 0, "ids": []}));
        }
    }
    if content {
        return move_content(s, &ids, Vec2::new(dx, dy));
    }
    let to: Option<SpreadRef> = p.get("toSpread").and_then(|v| serde_json::from_value(v.clone()).ok());
    if !copy && !any_existing_unlocked(s, &ids)? {
        return Ok(json!({"moved": 0, "ids": []}));
    }
    let delta = Vec2::new(dx, dy);
    s.edit(|d, sel| {
        let ids = if copy {
            let src = d.clone();
            let mut new = Vec::new();
            let mut names = CopiedFieldNames::default();
            for id in &ids {
                let sr = d.find(*id).map(|l| l.spread).unwrap_or(SpreadRef::Doc(0));
                new.extend(duplicate_from_sharing_names(d, &src, &[*id], to.unwrap_or(sr), Vec2::ZERO, &mut names)?);
            }
            *sel = Selection::items(new.clone());
            new
        } else {
            ids
        };
        let mut flex_before: HashMap<ItemId, Vec<ItemId>> = HashMap::new();
        let mut flex_orig_xf: HashMap<ItemId, Affine> = HashMap::new();
        let mut flex_orig_bounds: HashMap<ItemId, Rect> = HashMap::new();
        let mut flex_candidates: Vec<(ItemId, ItemId, ItemId)> = Vec::new();
        let mut moved: Vec<u64> = Vec::new();
        for id in &ids {
            let loc = d.find(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            if !copy && is_locked_at(d, &loc) {
                continue;
            }
            if !copy
                && delta.hypot() > 1e-9
                && let Some((flex_child, cid)) = super::flex::ancestor_container(d, *id)
            {
                flex_before
                    .entry(cid)
                    .or_insert_with(|| d.item(cid).map(|c| c.children().iter().map(|ch| ch.id).collect()).unwrap_or_default());
                flex_orig_xf.entry(*id).or_insert_with(|| d.item(*id).map_or(Affine::IDENTITY, |it| it.xf));
                flex_orig_bounds.entry(flex_child).or_insert_with(|| d.item(flex_child).map_or(Rect::ZERO, Item::bounds));
                flex_candidates.push((*id, flex_child, cid));
            }
            if let Some(target) = to
                && !copy
                && loc.spread != target
                && loc.path.len() == 1
            {
                let it = d.remove_item_keep_story(*id)?;
                d.insert_item(target, it, None)?;
            }
            // A nested item moves in its container's space.
            let loc = d.find(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            let v = if delta.hypot() > 1e-9 {
                linear_inverse(d.parent_xf(&loc), delta)
                    .ok_or_else(|| bad(ID, "an object in a group scaled to nothing can't be moved"))?
            } else {
                delta
            };
            let it = d.item_mut(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            if it.locked {
                continue;
            }
            it.xf = Affine::translate(v) * it.xf;
            moved.push(id.0);
        }
        // An object dragged inside a Flex Layout takes the place it was dropped on; covered Flex
        // children whose index and laid-out position didn't change are restored (Flex Layout would
        // put them back) and excluded from `moved`, refusing only when nothing else in the
        // selection moved.
        if !flex_candidates.is_empty() {
            let moved_set: HashSet<ItemId> = moved.iter().copied().map(ItemId).collect();
            let mut seen_children: HashSet<ItemId> = HashSet::new();
            let mut covered_children: Vec<(ItemId, ItemId)> = Vec::new();
            for &(_, flex_child, cid) in &flex_candidates {
                if seen_children.insert(flex_child)
                    && d.item(flex_child).is_some_and(|ch| all_leaves_covered(ch, &moved_set))
                {
                    covered_children.push((flex_child, cid));
                }
            }
            if !covered_children.is_empty() {
                for &(flex_child, _) in &covered_children {
                    super::flex::drop_in_container(d, flex_child);
                }
                let mut laid_out: HashMap<ItemId, Item> = HashMap::new();
                for &(_, cid) in &covered_children {
                    if !laid_out.contains_key(&cid)
                        && let Some(mut c) = d.item(cid).cloned()
                    {
                        designcraft_doc::flex::layout(&mut c);
                        laid_out.insert(cid, c);
                    }
                }
                let unchanged_children: HashSet<ItemId> = covered_children
                    .iter()
                    .filter(|&&(flex_child, cid)| {
                        let before_idx = flex_before.get(&cid).and_then(|v| v.iter().position(|&i| i == flex_child));
                        let after_idx = d.item(cid).and_then(|c| c.children().iter().position(|ch| ch.id == flex_child));
                        let same_pos = flex_orig_bounds.get(&flex_child).is_some_and(|old| {
                            laid_out
                                .get(&cid)
                                .and_then(|c| c.children().iter().find(|ch| ch.id == flex_child))
                                .is_some_and(|ch| {
                                    let b = ch.bounds();
                                    (b.x0 - old.x0).abs() <= 1e-6 && (b.y0 - old.y0).abs() <= 1e-6
                                })
                        });
                        before_idx == after_idx && same_pos
                    })
                    .map(|&(fc, _)| fc)
                    .collect();
                if !unchanged_children.is_empty() {
                    let mut reverted: HashSet<u64> = HashSet::new();
                    for &(id, flex_child, _) in &flex_candidates {
                        if unchanged_children.contains(&flex_child) {
                            if let Some(&old_xf) = flex_orig_xf.get(&id)
                                && let Some(it) = d.item_mut(id)
                            {
                                it.xf = old_xf;
                            }
                            reverted.insert(id.0);
                        }
                    }
                    moved.retain(|id| !reverted.contains(id));
                    if moved.is_empty() {
                        return Err(bad(
                            ID,
                            "objects in a Flex Layout are positioned by their container; drag past another object to reorder or edit the Flex Layout settings",
                        ));
                    }
                }
            }
        }
        let reported = if copy { ids.iter().map(|i| i.0).collect() } else { moved };
        Ok(json!({"moved": reported.len(), "ids": reported}))
    })
}

/// `v` (a spread-space displacement) in the space `m` maps from.
/// `None` when `m` is singular (determinant near zero) or the inverse overflows.
fn linear_inverse(m: Affine, v: Vec2) -> Option<Vec2> {
    let c = m.as_coeffs();
    let lin = Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0]);
    if lin.determinant().abs() < 1e-12 {
        return None;
    }
    let r = lin.inverse() * Point::new(v.x, v.y);
    (r.x.is_finite() && r.y.is_finite()).then(|| r.to_vec2())
}

/// Move what each frame holds — its placed graphic or the items pasted into it — by the
/// spread-space displacement `d`; the frame stays, so the visible part of the content changes.
/// Frames without such content (and groups) move as a whole. Auto-fit stays as it is: the next
/// frame resize refits.
fn move_content(s: &mut Session, ids: &[ItemId], d: Vec2) -> Result<Value> {
    const ID: &str = "transform.move";
    if !any_existing_unlocked(s, ids)? {
        return Ok(json!({"moved": 0, "ids": []}));
    }
    s.edit(|doc, _| {
        let mut moved = Vec::new();
        let mut frame_moved: HashSet<ItemId> = HashSet::new();
        let mut flex_orig_xf: HashMap<ItemId, Affine> = HashMap::new();
        let mut flex_descendants: Vec<(ItemId, ItemId)> = Vec::new();
        let mut saw_flex_blocked = false;
        for id in ids {
            let loc = doc.find(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            if is_locked_at(doc, &loc) {
                continue;
            }
            let parent = doc.parent_xf(&loc);
            let flex_ancestor = super::flex::ancestor_container(doc, *id);
            let it = doc.item_mut(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            let nested = it.has_nested_items();
            let inv = |m: Affine| {
                if d.hypot() > 1e-9 {
                    linear_inverse(m, d).ok_or_else(|| bad(ID, "an object in a group scaled to nothing can't be moved"))
                } else {
                    Ok(d)
                }
            };
            match &mut it.content {
                Content::Graphic(g) => {
                    let inner = inv(parent * it.xf)?;
                    g.xf = Affine::translate(inner) * g.xf;
                }
                Content::Group { items } if nested => {
                    if d.hypot() > 1e-9 && it.flex.is_some() {
                        saw_flex_blocked = true;
                        continue;
                    }
                    let inner = inv(parent * it.xf)?;
                    for c in items.iter_mut() {
                        let c = Arc::make_mut(c);
                        c.xf = Affine::translate(inner) * c.xf;
                    }
                }
                _ => {
                    if d.hypot() > 1e-9
                        && let Some((flex_child, _)) = flex_ancestor
                    {
                        if flex_child == *id {
                            saw_flex_blocked = true;
                            continue;
                        }
                        flex_orig_xf.entry(*id).or_insert(it.xf);
                        flex_descendants.push((*id, flex_child));
                    }
                    let local = inv(parent)?;
                    it.xf = Affine::translate(local) * it.xf;
                    frame_moved.insert(*id);
                }
            }
            moved.push(id.0);
        }
        if d.hypot() > 1e-9 && !flex_descendants.is_empty() {
            let blocked_children: HashSet<ItemId> = flex_descendants
                .iter()
                .filter_map(|&(_, fc)| doc.item(fc).is_some_and(|ch| all_leaves_covered(ch, &frame_moved)).then_some(fc))
                .collect();
            if !blocked_children.is_empty() {
                saw_flex_blocked = true;
                let mut reverted: HashSet<u64> = HashSet::new();
                for &(id, fc) in &flex_descendants {
                    if blocked_children.contains(&fc) {
                        if let Some(&old_xf) = flex_orig_xf.get(&id)
                            && let Some(it) = doc.item_mut(id)
                        {
                            it.xf = old_xf;
                        }
                        reverted.insert(id.0);
                    }
                }
                moved.retain(|id| !reverted.contains(id));
            }
        }
        if moved.is_empty() && saw_flex_blocked {
            return Err(bad(ID, "objects in a Flex Layout are positioned by their container; edit the Flex Layout settings instead"));
        }
        Ok(json!({"moved": moved.len(), "ids": moved}))
    })
}

/// One-axis affine `(scale, from_anchor, to_anchor)` mapping `[f0, f1]` toward `[t0, t1]`.
/// Anchors the unchanged edge (before clamping or flipping) so near-zero clamps never drift it,
/// and leaves an unchanged axis as exact identity.
fn resize_axis_transform(f0: f64, f1: f64, t0: f64, t1: f64) -> (f64, f64, f64) {
    if t0 == f0 && t1 == f1 {
        return (1.0, 0.0, 0.0);
    }
    let old = f1 - f0;
    // A flat source (a horizontal or vertical line) has no size to scale on its flat axis: that axis only moves.
    if old.abs() < 1e-9 {
        return (1.0, f0, t0);
    }
    let raw = (t1 - t0) / old;
    let s = if raw.abs() < 1e-3 { 1e-3f64.copysign(raw) } else { raw };
    if (t1 - f1).abs() <= 1e-9 && (t0 - f0).abs() > 1e-9 {
        (s, f1, t1)
    } else if (t0 - f0).abs() <= 1e-9 && (t1 - f1).abs() > 1e-9 {
        (s, f0, t0)
    } else {
        (s, (f0 + f1) * 0.5, (t0 + t1) * 0.5)
    }
}

fn transform_resize(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let from = super::finite_rect("transform.resize", rect_param(p, "from").ok_or_else(|| bad("transform.resize", "missing from"))?)?;
    let to = super::finite_rect("transform.resize", rect_param(p, "to").ok_or_else(|| bad("transform.resize", "missing to"))?)?;
    let scale_content = bool_or(p, "content", false);
    let distribute = bool_or(p, "distribute", false);
    let (sx, fx, tx) = resize_axis_transform(from.x0, from.x1, to.x0, to.x1);
    let (sy, fy, ty) = resize_axis_transform(from.y0, from.y1, to.y0, to.y1);
    let own = bool_or(p, "own", false);
    let rect_map = Affine::translate((tx, ty)) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-fx, -fy));
    if !rect_map.as_coeffs().iter().all(|v| v.is_finite()) {
        return Err(bad("transform.resize", "the position and size must stay finite numbers"));
    }
    let strokes = s.prefs.scale_strokes;
    s.edit(|d, _| {
        for id in &ids {
            let it = d.item_mut(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            if it.locked {
                continue;
            }
            // In its own space the map applies before the object's transform. An object squashed
            // flat has no own space to read `from` and `to` in: it is left alone.
            let m = if own {
                if it.xf.determinant().abs() <= 1e-12 {
                    continue;
                }
                it.xf * rect_map * it.xf.inverse()
            } else {
                rect_map
            };
            if distribute {
                let c = it.bounds().center();
                it.xf = Affine::translate(m * c - c) * it.xf;
            } else if scale_content {
                scale_object(d, *id, m, (sx * sy).abs().sqrt(), strokes);
            } else if it.flex.is_some() {
                resize_container(it, m);
            } else if it.is_group() || (!own && matches!(it.content, Content::Group { .. })) {
                // A turned frame with pasted-in objects resizes its path below, as any frame:
                // what is inside keeps its size.
                it.xf = m * it.xf;
            } else {
                // Resize the frame's path (in inner space); content keeps its size (InDesign's
                // default) unless the frame auto-fits it.
                let inner = it.xf.inverse() * m * it.xf;
                bake(it, inner);
                refit(it);
            }
        }
        Ok(json!({"resized": ids.len()}))
    })
}

/// Fit a frame's placed graphic to the frame again after the frame's path changed, when the frame
/// has Auto-Fit on.
fn refit(it: &mut Item) {
    let r = it.inner_bounds();
    if let Content::Graphic(g) = &mut it.content
        && let Some(xf) = g.fitted(r, g.auto_fit)
    {
        g.xf = xf;
    }
}

/// A Flex Layout container takes the new box (its objects keep their size; the layout places them),
/// and a side whose length changes becomes Fixed, as dragging a container's handle does in InDesign.
fn resize_container(it: &mut Item, m: Affine) {
    let before = it.inner_bounds();
    let inner = it.xf.inverse() * m * it.xf;
    bake(it, inner);
    let after = it.inner_bounds();
    if let Some(f) = it.flex.as_mut() {
        if (after.width() - before.width()).abs() > 1e-6 {
            f.width = designcraft_doc::FlexSize::Fixed;
        }
        if (after.height() - before.height()).abs() > 1e-6 {
            f.height = designcraft_doc::FlexSize::Fixed;
        }
    }
}

fn union_bounds(d: &Document, ids: &[ItemId]) -> Rect {
    ids.iter().filter_map(|i| d.item(*i)).map(Item::bounds).reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO)
}

/// Transform an item's geometry in its own space: the path, a custom wrap boundary and every
/// gradient vector drawn over it, those of the fill and the stroke and the gradient feathers of all
/// levels. The placed graphic's level is drawn on the frame, so its vector is in this space too.
/// A radial gradient's ellipse proportions follow the scaling.
pub(crate) fn bake(it: &mut Item, inner: Affine) {
    it.path.transform(inner);
    if let Some(w) = &mut it.wrap.path {
        w.transform(inner);
    }
    let graphic = match &mut it.content {
        Content::Graphic(g) => Some(&mut g.transparency.effects.gradient_feather.vector),
        _ => None,
    };
    let levels = &mut *it.levels;
    let own = [
        &mut it.fill.gradient_vector,
        &mut it.stroke.gradient_vector,
        &mut it.effects.gradient_feather.vector,
        &mut levels.fill.effects.gradient_feather.vector,
        &mut levels.stroke.effects.gradient_feather.vector,
        &mut levels.text.effects.gradient_feather.vector,
    ];
    for v in own.into_iter().chain(graphic).flatten() {
        let [x0, y0, x1, y1] = *v;
        let (a, b) = (inner * Point::new(x0, y0), inner * Point::new(x1, y1));
        *v = [a.x, a.y, b.x, b.y];
    }
    // The vector gives the horizontal radius; the ellipse's height must scale with the
    // transform's own.
    let [a, b, c, d, _, _] = inner.as_coeffs();
    let (sx, sy) = (a.hypot(b), c.hypot(d));
    if sx > 1e-9 && sy > 1e-9 {
        for k in [&mut it.fill.radial_aspect, &mut it.stroke.radial_aspect].into_iter().flatten() {
            *k = *k * sy / sx;
        }
    }
}

/// Multiply the stroke weights of an item and everything nested in it.
fn scale_weights(it: &mut Item, k: f64) {
    it.stroke.weight *= k;
    if let Content::Group { items } = &mut it.content {
        for c in items.iter_mut() {
            scale_weights(Arc::make_mut(c), k);
        }
    }
}

/// Scale an item and its content by the spread-space transform `m` (InDesign's "Apply to
/// Content"): paths and placed graphics take the scale into their geometry, so the stroke weight
/// is scaled by `k` (the mean scale factor) only with Scale Strokes on; text frames and groups are
/// transformed as a whole, so with Scale Strokes off their weights are divided by `k` to keep
/// their look.
pub(crate) fn scale_item(it: &mut Item, m: Affine, k: f64, strokes: bool) {
    let inner = it.xf.inverse() * m * it.xf;
    match &mut it.content {
        Content::Unassigned => {
            bake(it, inner);
            if strokes {
                it.stroke.weight *= k;
            }
        }
        Content::Graphic(g) => {
            g.xf = inner * g.xf;
            bake(it, inner);
            if strokes {
                it.stroke.weight *= k;
            }
        }
        Content::Text(_) | Content::Group { .. } => {
            it.xf = m * it.xf;
            if !strokes && k > 1e-9 {
                scale_weights(it, 1.0 / k);
            }
        }
    }
}

/// Scale the object `id` and its content by `m` (see [`scale_item`]); a text frame's text takes the
/// scale as [`scale_text_frame`] sets it.
fn scale_object(d: &mut Document, id: ItemId, m: Affine, k: f64, strokes: bool) {
    if scale_text_frame(d, id, m, k, strokes) {
        return;
    }
    if let Some(it) = d.item_mut(id) {
        scale_item(it, m, k, strokes);
    }
}

/// Scale a text frame as InDesign's default "When Scaling: Apply to Content" does: the frame's
/// path takes the scale, so it shows 100%, and the text is set larger or smaller. The point size,
/// leading, baseline shift, text stroke and underline weights follow the vertical scale, the
/// horizontal scale takes the difference between the two axes, and the indents and paragraph
/// spacing follow their own axes. False (the frame is then transformed as a whole) for a story that
/// runs through other frames, vertical text, text on a path, and a scale that flips or isn't along
/// the frame's own axes.
fn scale_text_frame(d: &mut Document, id: ItemId, m: Affine, k: f64, strokes: bool) -> bool {
    let Some(it) = d.item(id) else { return false };
    let Content::Text(tf) = &it.content else { return false };
    // Path text's start and end are offsets along the path, which a scaled path would leave behind.
    if tf.options.path.is_some() {
        return false;
    }
    let story = tf.story;
    let inner = it.xf.inverse() * m * it.xf;
    let [sx, b, c, sy, _, _] = inner.as_coeffs();
    if b.abs() > 1e-9 || c.abs() > 1e-9 || !(sx > 1e-6 && sy > 1e-6) || !sx.is_finite() || !sy.is_finite() {
        return false;
    }
    let Some(st) = d.story(story) else { return false };
    // Tables, anchored objects and footnotes keep their own sizes, so a frame holding any of them
    // scales as a whole.
    if st.frames.len() != 1 || st.vertical || !st.tables.is_empty() || !st.objects.is_empty() || !st.notes.is_empty() {
        return false;
    }
    // The resolved attributes of every run, split at paragraph ends (a run's size can come from its
    // paragraph's style). Each paragraph keeps its mark.
    let mut runs = Vec::new();
    let mut paras = Vec::new();
    let all: Vec<_> = st.runs().collect();
    for (i, pr) in st.para_ranges().into_iter().enumerate() {
        let Some(pf) = st.paras.get(i) else { break };
        let (pp, base) = d.styles.resolve_para(pf);
        let end = pr.end.saturating_add(1).min(st.text.len());
        // Runs ascend, so the first one reaching into the paragraph is a search away.
        for (r, f) in &all[all.partition_point(|(r, _)| r.end <= pr.start)..] {
            if r.start >= end {
                break;
            }
            let (a, z) = (r.start.max(pr.start), r.end.min(end));
            if a < z {
                runs.push((a..z, d.styles.resolve_char(&base, f)));
            }
        }
        paras.push((i, pp));
    }
    let h = sx / sy;
    let Some(st) = d.story_mut(story) else { return false };
    st.format_pieces(&runs, |f, cp| {
        let o = &mut f.over;
        o.size = Some(cp.size * sy);
        if let designcraft_doc::Leading::Points(v) = cp.leading {
            o.leading = Some(designcraft_doc::Leading::Points(v * sy));
        }
        if cp.baseline_shift != 0.0 {
            o.baseline_shift = Some(cp.baseline_shift * sy);
        }
        if (h - 1.0).abs() > 1e-9 {
            o.h_scale = Some(cp.h_scale * h);
        }
        if cp.stroke != "[None]" {
            o.stroke_weight = Some(cp.stroke_weight * sy);
        }
        for (v, w) in [
            (&mut o.underline_weight, cp.underline_weight),
            (&mut o.underline_offset, cp.underline_offset),
            (&mut o.strikethrough_weight, cp.strikethrough_weight),
            (&mut o.strikethrough_offset, cp.strikethrough_offset),
        ] {
            if let Some(w) = w {
                *v = Some(Some(w * sy));
            }
        }
    });
    for (i, pp) in paras {
        st.format_para(i, |p| {
            let a = &mut p.para;
            for (v, w, s) in [
                (&mut a.left_indent, pp.left_indent, sx),
                (&mut a.right_indent, pp.right_indent, sx),
                (&mut a.first_line_indent, pp.first_line_indent, sx),
                (&mut a.last_line_indent, pp.last_line_indent, sx),
                (&mut a.space_before, pp.space_before, sy),
                (&mut a.space_after, pp.space_after, sy),
            ] {
                if w != 0.0 {
                    *v = Some(w * s);
                }
            }
        });
    }
    let Some(it) = d.item_mut(id) else { return false };
    bake(it, inner);
    if strokes {
        it.stroke.weight *= k;
    }
    true
}

fn transform_again(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let (list, _) = &s.transforms;
    if list.is_empty() {
        return Err(bad("transform.again", "no transform to repeat"));
    }
    let steps: Vec<(String, Value)> = if bool_or(p, "sequence", false) { list.clone() } else { list.last().cloned().into_iter().collect() };
    let mut groups: Vec<Vec<ItemId>> = if bool_or(p, "individually", false) { ids.iter().map(|i| vec![*i]).collect() } else { vec![ids.clone()] };
    // Run the steps directly (no recording, one undo step for the whole repeat). Roll back on
    // error so a failing target (e.g. a Flex Layout child) does not leave earlier targets moved.
    let saved = s.transforms.clone();
    let snap = s.doc().ok().map(|st| (st.doc.clone(), st.selection.clone(), st.revision, Arc::clone(&st.pasteboard_bounds)));
    let run = (|| -> Result<Value> {
        for (cmd, params) in &steps {
            let spec = super::find_command(cmd).ok_or_else(|| bad("transform.again", "unknown transform"))?;
            for g in &groups {
                let q = super::with_param(params, "ids", json!(g.iter().map(|i| i.0).collect::<Vec<_>>()));
                (spec.run)(s, &q)?;
            }
            // Moving a copy selects the copies: later steps (and the next repeat) act on them.
            // When `content` is true, `transform.move` moves content without creating copies.
            if cmd == "transform.move" && bool_or(params, "copy", false) && !bool_or(params, "content", false) {
                groups = vec![s.doc()?.selection.items.clone()];
            }
        }
        Ok(json!({"repeated": steps.len()}))
    })();
    s.transforms = saved;
    if run.is_err()
        && let Some((doc, selection, revision, pasteboard_bounds)) = snap
        && let Ok(st) = s.doc_mut()
    {
        st.doc = doc;
        st.selection = selection;
        st.revision = revision;
        if !Arc::ptr_eq(&st.pasteboard_bounds, &pasteboard_bounds) {
            st.pasteboard_bounds = pasteboard_bounds;
        }
    }
    run
}

fn clear_transformations(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    s.edit(|d, _| {
        for id in &ids {
            let Some(it) = d.item_mut(*id) else { continue };
            if matches!(it.content, Content::Group { .. }) && it.shape == Shape::Group {
                continue;
            }
            let inner = it.inner_bounds().center();
            let c = it.xf * inner;
            it.xf = Affine::translate(c - inner);
        }
        ok()
    })
}

/// Apply `a` to the targets about the `ref` point (0..8, default the centre) of their combined bounds.
fn apply_about_ref(s: &mut Session, p: &Value, a: Affine) -> Result<Value> {
    let ids = targets(s, p)?;
    let rf = p.get("ref").and_then(Value::as_u64).unwrap_or(4).min(8) as usize;
    if !any_unlocked(s, &ids)? {
        return ok();
    }
    s.edit(|d, _| {
        let single = ids.first().copied().filter(|first| ids.iter().all(|id| id == first));
        let c = match (rf, single.and_then(|id| d.item(id))) {
            (4, Some(it)) => it.xf * it.local_bounds().center(),
            _ => designcraft_geom::reference_point(union_bounds(d, &ids), rf),
        };
        let m = Affine::translate(c.to_vec2()) * a * Affine::translate(-c.to_vec2());
        for id in &ids {
            if !item_unlocked(d, *id) {
                continue;
            }
            if let Some(it) = d.item_mut(*id) {
                it.xf = m * it.xf;
            }
        }
        ok()
    })
}

/// Applies `m` (spread coordinates) to each unlocked item, in its parent's space when it sits in a
/// transformed group.
fn apply_in_spread(d: &mut Document, ids: &[ItemId], m: Affine) {
    for id in ids {
        if !item_unlocked(d, *id) {
            continue;
        }
        let parent = d.find(*id).map_or(Affine::IDENTITY, |l| d.parent_xf(&l));
        if parent.determinant().abs() < 1e-12 {
            continue;
        }
        if let Some(it) = d.item_mut(*id) {
            it.xf = parent.inverse() * m * parent * it.xf;
        }
    }
}

fn transform_rotate(s: &mut Session, p: &Value) -> Result<Value> {
    let a = f64_or(p, "angle", 0.0);
    apply_about_ref(s, p, Affine::rotate(-a.to_radians()))
}

/// The transform an item's panel values are measured from: its own (relative to its container)
/// or, with Transformations are Totals, the whole chain to the pasteboard.
fn measured_xf(d: &designcraft_doc::Document, id: ItemId, totals: bool) -> Option<(Affine, Affine)> {
    let loc = d.find(id)?;
    let it = d.item_at(&loc)?;
    let parent = if totals { d.parent_xf(&loc) } else { Affine::IDENTITY };
    Some((parent, parent * it.xf))
}

fn values_json(m: Affine) -> Value {
    let v = designcraft_geom::decompose::decompose(m);
    let r = |x: f64| (x * 1e4).round() / 1e4;
    json!({"scaleX": r(v.scale_x * 100.0), "scaleY": r(v.scale_y * 100.0), "rotation": r(v.rotation), "shear": r(v.shear)})
}

/// Whether `transform.set` / `transform.info` act on the placed graphic in each frame: `content`
/// when given, else whether the selection is content (Direct Selection) when no `ids` or `id` name
/// the targets.
fn content_mode(s: &Session, p: &Value) -> Result<bool> {
    if let Some(c) = p.get("content").and_then(Value::as_bool) {
        return Ok(c);
    }
    let explicit = p.get("ids").is_some() || p.get("id").is_some();
    Ok(!explicit && s.doc()?.selection.content)
}

fn transform_info(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let totals = s.prefs.transformations_are_totals;
    let content = content_mode(s, p)?;
    let d = &s.doc()?.doc;
    let id = *ids.first().ok_or_else(|| bad("transform.info", "nothing selected"))?;
    let (_, m) = measured_xf(d, id, totals).ok_or_else(|| bad("transform.info", "no such object"))?;
    let mut out = values_json(m);
    if let Some(g) = d.item(id).and_then(Item::graphic) {
        let c = values_json(if totals { m * g.xf } else { g.xf });
        // With the graphic selected, its values are the ones the Transform fields show and set.
        if content {
            out = c.clone();
        }
        out["content"] = c;
    }
    Ok(out)
}

/// Absolute rotation / shear / scale from the Transform panel, about the reference point.
fn transform_values(s: &mut Session, p: &Value, ids: &[ItemId], rf: usize) -> Result<Value> {
    let totals = s.prefs.transformations_are_totals;
    let strokes = s.prefs.scale_strokes;
    let get = |k: &str| p.get(k).and_then(Value::as_f64);
    let (rot, shear, sx, sy) = (get("rotation"), get("shear").map(|v| v.clamp(-85.0, 85.0)), get("scaleX"), get("scaleY"));
    if [sx, sy].iter().flatten().any(|v| v.abs() < 0.01) {
        return Err(bad("transform.set", "scale too small"));
    }
    s.edit(|d, _| {
        for id in ids {
            let Some((parent, cur)) = measured_xf(d, *id, totals) else { continue };
            let Some(it) = d.item(*id) else { continue };
            // The reference point, on the pasteboard, then in the measuring space.
            let full = d.find(*id).map_or(Affine::IDENTITY, |l| d.parent_xf(&l));
            let spread_a = designcraft_geom::reference_point(it.transform_bounds_under(full), rf);
            let a = if totals { spread_a } else { full.inverse() * spread_a };
            let v = designcraft_geom::decompose::decompose(cur);
            let mut t = v;
            if let Some(r) = rot {
                t.rotation = r;
            }
            if let Some(k) = shear {
                t.shear = k;
            }
            let lin = |m: Affine| {
                let c = m.as_coeffs();
                Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
            };
            let delta = designcraft_geom::decompose::compose(&t) * lin(cur).inverse();
            // Δ in measuring space about `a`, brought into the item's container space.
            let m = parent.inverse() * Affine::translate(a.to_vec2()) * delta * Affine::translate(-a.to_vec2()) * parent;
            let it = d.item_mut(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
            it.xf = m * it.xf;
            // Scale: relative to what is shown (frames show 100% — their scale lives in the geometry).
            if sx.is_some() || sy.is_some() {
                let (fx, fy) = (sx.map_or(1.0, |x| x / 100.0 / v.scale_x), sy.map_or(1.0, |y| y / 100.0 / v.scale_y));
                let m = Affine::translate(a.to_vec2()) * Affine::scale_non_uniform(fx, fy) * Affine::translate(-a.to_vec2());
                let m = parent.inverse() * m * parent;
                scale_object(d, *id, m, (fx * fy).abs().sqrt(), strokes);
            }
        }
        ok()
    })
}

fn transform_set(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    // Direct Selection of a placed graphic (or `content`): the graphic moves inside its frame.
    if content_mode(s, p)? {
        return transform_content(s, p, &ids);
    }
    if ["rotation", "shear", "scaleX", "scaleY"].iter().any(|k| p.get(*k).is_some()) {
        let rf = p.get("ref").and_then(Value::as_u64).unwrap_or(4) as usize;
        if !["x", "y", "width", "height"].iter().any(|k| p.get(*k).is_some()) {
            return transform_values(s, p, &ids, rf);
        }
        transform_values(s, p, &ids, rf)?;
    }
    let rf = p.get("ref").and_then(Value::as_u64).unwrap_or(0) as usize;
    let with_stroke = s.prefs.dimensions_include_stroke;
    s.edit(|d, _| {
        if !ids.iter().any(|i| d.item(*i).is_some()) {
            return ok();
        }
        // The measured box (with Dimensions Include Stroke Weight, the stroke's outer edge) and
        // the geometry it pads.
        let geom = union_bounds(d, &ids);
        let from = if with_stroke {
            ids.iter().filter_map(|i| d.item(*i)).map(Item::visible_bounds).reduce(|a, b| a.union(b)).unwrap_or(geom)
        } else {
            geom
        };
        let pad = (geom.x0 - from.x0, geom.y0 - from.y0, from.x1 - geom.x1, from.y1 - geom.y1);
        let w = f64_or(p, "width", from.width()).max(0.01);
        let h = f64_or(p, "height", from.height()).max(0.01);
        let anchor = designcraft_geom::reference_point(from, rf);
        // New rect keeping the reference point fixed, then moved so the ref point lands on x/y.
        let fx = [0.0, 0.5, 1.0][rf % 3];
        let fy = [0.0, 0.5, 1.0][(rf / 3).min(2)];
        let mut to = Rect::new(anchor.x - fx * w, anchor.y - fy * h, anchor.x - fx * w + w, anchor.y - fy * h + h);
        // x/y are the reference point's position measured from the rulers' zero point.
        let origin = ids.first().and_then(|i| d.find(*i)).and_then(|l| d.ruler_origin(l.spread, from.center().x)).unwrap_or(Point::ORIGIN);
        if let Some(x) = p.get("x").and_then(Value::as_f64).filter(|v| v.is_finite()) {
            to = to + Vec2::new(x + origin.x - anchor.x, 0.0);
        }
        if let Some(y) = p.get("y").and_then(Value::as_f64).filter(|v| v.is_finite()) {
            to = to + Vec2::new(0.0, y + origin.y - anchor.y);
        }
        let to = Rect::new(to.x0 + pad.0, to.y0 + pad.1, (to.x1 - pad.2).max(to.x0 + pad.0 + 0.01), (to.y1 - pad.3).max(to.y0 + pad.1 + 0.01));
        let m = Affine::translate((to.x0, to.y0))
            * Affine::scale_non_uniform(to.width() / geom.width().max(1e-9), to.height() / geom.height().max(1e-9))
            * Affine::translate((-geom.x0, -geom.y0));
        for id in &ids {
            if let Some(it) = d.item_mut(*id) {
                if it.flex.is_some() {
                    resize_container(it, m);
                } else if matches!(it.content, Content::Group { .. }) {
                    it.xf = m * it.xf;
                } else {
                    let inner = it.xf.inverse() * m * it.xf;
                    bake(it, inner);
                    // A pure move carries the placed graphic along; a resize leaves it at its size
                    // unless the frame auto-fits it.
                    let c = inner.as_coeffs();
                    if let Content::Graphic(g) = &mut it.content
                        && [c[0] - 1.0, c[1], c[2], c[3] - 1.0].iter().all(|v| v.abs() < 1e-9)
                    {
                        g.xf = inner * g.xf;
                    } else {
                        refit(it);
                    }
                }
            }
        }
        ok()
    })
}

/// `transform.set` on the placed graphics of `ids` (the frames stay): rotation, shear and scale are
/// absolute, measured as `transform.info` reports the content (on the pasteboard with
/// Transformations are Totals, else in the frame); x, y, width and height are the graphic's bounds
/// on the page, about the reference point. Frames without a placed graphic are left alone.
fn transform_content(s: &mut Session, p: &Value, ids: &[ItemId]) -> Result<Value> {
    let totals = s.prefs.transformations_are_totals;
    let get = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
    let (rot, shear, sx, sy) = (get("rotation"), get("shear").map(|v| v.clamp(-85.0, 85.0)), get("scaleX"), get("scaleY"));
    let (x, y, w, h) = (get("x"), get("y"), get("width").map(|v| v.max(0.01)), get("height").map(|v| v.max(0.01)));
    let bounds = rect_param(p, "bounds").filter(|r| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()));
    if [sx, sy].iter().flatten().any(|v| v.abs() < 0.01) {
        return Err(bad("transform.set", "scale too small"));
    }
    let rf = p.get("ref").and_then(Value::as_u64).unwrap_or(4).min(8) as usize;
    {
        let d = &s.doc()?.doc;
        if !ids.iter().any(|i| d.item(*i).is_some_and(|it| it.graphic().is_some())) {
            return Err(bad("transform.set", "no placed graphic to transform"));
        }
        // Only locked frames: nothing to change, and no undo step.
        if !ids.iter().any(|i| d.item(*i).is_some_and(|it| it.graphic().is_some() && !it.locked)) {
            return Ok(json!({ "changed": 0 }));
        }
    }
    s.edit(|d, _| {
        let mut changed = 0;
        for id in ids {
            let Some(loc) = d.find(*id) else { continue };
            let full = d.parent_xf(&loc);
            let Some(it) = d.item(*id) else { continue };
            if it.locked {
                continue;
            }
            let Some(g) = it.graphic() else { continue };
            let frame = full * it.xf;
            let rect = Rect::new(0.0, 0.0, g.size.0.max(1e-9), g.size.1.max(1e-9));
            // Rotation, shear and scale in the measuring space (pasteboard or frame).
            let q = if totals { frame } else { Affine::IDENTITY };
            let mut cur = q * g.xf;
            let lin = |m: Affine| {
                let c = m.as_coeffs();
                Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
            };
            if rot.is_some() || shear.is_some() || sx.is_some() || sy.is_some() {
                let a = designcraft_geom::reference_point(cur.transform_rect_bbox(rect), rf).to_vec2();
                let v = designcraft_geom::decompose::decompose(cur);
                let mut t = v;
                if let Some(r) = rot {
                    t.rotation = r;
                }
                if let Some(k) = shear {
                    t.shear = k;
                }
                if let Some(x) = sx {
                    t.scale_x = x / 100.0;
                }
                if let Some(y) = sy {
                    t.scale_y = y / 100.0;
                }
                let delta = designcraft_geom::decompose::compose(&t) * lin(cur).inverse();
                cur = Affine::translate(a) * delta * Affine::translate(-a) * cur;
            }
            let mut gx = q.inverse() * cur;
            // The graphic's bounds dragged on the spread (its content handles): scale and move it so
            // its bounding box becomes `bounds` (normalized; at least 0.01 pt each way).
            if let Some(r) = bounds {
                let to =
                    Rect::new(r.x0.min(r.x1), r.y0.min(r.y1), r.x0.max(r.x1).max(r.x0.min(r.x1) + 0.01), r.y0.max(r.y1).max(r.y0.min(r.y1) + 0.01));
                let b = (frame * gx).transform_rect_bbox(rect);
                let m = Affine::translate((to.x0, to.y0))
                    * Affine::scale_non_uniform(to.width() / b.width().max(1e-9), to.height() / b.height().max(1e-9))
                    * Affine::translate((-b.x0, -b.y0));
                gx = frame.inverse() * m * frame * gx;
            }
            // Position and size: the graphic's bounds on the page.
            if x.is_some() || y.is_some() || w.is_some() || h.is_some() {
                let b = (frame * gx).transform_rect_bbox(rect);
                let a = designcraft_geom::reference_point(b, rf);
                let (fx, fy) = (w.map_or(1.0, |w| w / b.width().max(1e-9)), h.map_or(1.0, |h| h / b.height().max(1e-9)));
                // x/y are measured from the rulers' zero point, as for a frame.
                let o = d.ruler_origin(loc.spread, b.center().x).unwrap_or(Point::ORIGIN);
                let to = Point::new(x.map_or(a.x, |x| x + o.x), y.map_or(a.y, |y| y + o.y));
                let m = Affine::translate(to.to_vec2()) * Affine::scale_non_uniform(fx, fy) * Affine::translate(-a.to_vec2());
                gx = frame.inverse() * m * frame * gx;
            }
            if let Some(Content::Graphic(g)) = d.item_mut(*id).map(|it| &mut it.content) {
                g.xf = gx;
                changed += 1;
            }
        }
        Ok(json!({ "changed": changed }))
    })
}

fn arrange(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let to = str_param(p, "to").unwrap_or("front").to_string();
    s.edit(|d, _| {
        if matches!(to.as_str(), "forward" | "backward") {
            let selected: HashSet<ItemId> = ids.iter().copied().collect();
            let mut positions: Vec<_> = selected
                .iter()
                .filter_map(|id| {
                    let loc = d.find(*id)?;
                    match loc.path.as_slice() {
                        [i] => Some((loc.spread, *i)),
                        _ => None,
                    }
                })
                .collect();
            // Move the leading selected items first, independently of selection/click order.
            // Swapping only with unselected siblings leaves the other selected indices valid.
            positions.sort_by_key(|(_, i)| *i);
            let forward = to == "forward";
            if forward {
                positions.reverse();
            }
            for (spread, i) in positions {
                let Some(sp) = d.spread_mut(spread) else { continue };
                let Some(it) = sp.items.get(i) else { continue };
                let layer = it.layer;
                let sibling = if forward {
                    sp.items.iter().enumerate().skip(i.saturating_add(1)).find(|(_, it)| it.layer == layer)
                } else {
                    sp.items.iter().enumerate().take(i).rev().find(|(_, it)| it.layer == layer)
                };
                if let Some((j, it)) = sibling
                    && !selected.contains(&it.id)
                {
                    // Keep every other layer's slots and relative stacking order untouched.
                    sp.items.swap(i, j);
                }
            }
            return ok();
        }
        for id in &ids {
            let Some(loc) = d.find(*id) else { continue };
            if loc.path.len() != 1 {
                continue;
            }
            let Some(sp) = d.spread_mut(loc.spread) else { continue };
            let i = loc.path[0];
            let n = sp.items.len();
            let it = sp.items.remove(i);
            let j = match to.as_str() {
                "front" => n - 1,
                "back" => 0,
                _ => i.saturating_sub(1),
            };
            sp.items.insert(j, it);
        }
        ok()
    })
}

/// An optional non-negative integer parameter; any other value is an error.
fn opt_u64(p: &Value, cmd: &str, key: &str) -> Result<Option<u64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("{key} must be a non-negative integer"))),
    }
}

/// Mutable handle to either a spread's top-level [`designcraft_doc::ItemList`] or a group's
/// `Vec<Arc<Item>>`.
enum SiblingsMut<'a> {
    Top(&'a mut designcraft_doc::ItemList),
    Group(&'a mut Vec<Arc<Item>>),
}

impl SiblingsMut<'_> {
    fn len(&self) -> usize {
        match self {
            SiblingsMut::Top(l) => l.len(),
            SiblingsMut::Group(v) => v.len(),
        }
    }
    fn get(&self, i: usize) -> Option<&Arc<Item>> {
        match self {
            SiblingsMut::Top(l) => l.get(i),
            SiblingsMut::Group(v) => v.get(i),
        }
    }
    fn remove(&mut self, i: usize) -> Arc<Item> {
        match self {
            SiblingsMut::Top(l) => l.remove(i),
            SiblingsMut::Group(v) => v.remove(i),
        }
    }
    fn insert(&mut self, i: usize, item: Arc<Item>) {
        match self {
            SiblingsMut::Top(l) => l.insert(i, item),
            SiblingsMut::Group(v) => v.insert(i, item),
        }
    }
    fn replace(&mut self, new_items: Vec<Arc<Item>>) {
        match self {
            SiblingsMut::Top(l) => **l = new_items.into(),
            SiblingsMut::Group(v) => **v = new_items,
        }
    }
}

/// The sibling list under the group at `parent` (the spread's top level when empty).
fn siblings_mut<'a>(d: &'a mut Document, r: SpreadRef, parent: &[usize]) -> Option<SiblingsMut<'a>> {
    let sp = d.spread_mut(r)?;
    let Some((&first, rest)) = parent.split_first() else {
        return Some(SiblingsMut::Top(&mut sp.items));
    };
    let mut items = Arc::make_mut(sp.items.get_mut(first)?).children_mut()?;
    for &i in rest {
        items = Arc::make_mut(items.get_mut(i)?).children_mut()?;
    }
    Some(SiblingsMut::Group(items))
}

/// Detach siblings from ordinary groups into their spread. Work on the command's private document copy so a bad
/// destination leaves both the document and history untouched. Pasted-into frames and multi-state objects keep their
/// content: extracting it would change the container's semantics.
fn extract_to_spread(d: &mut Document, ids: &[ItemId]) -> Result<bool> {
    const C: &str = "object.reorder";
    let Some(&first) = ids.first() else {
        return Err(bad(C, "no objects"));
    };
    let loc = d.find(first).ok_or_else(|| bad(C, "no source object"))?;
    let parent = &loc.path[..loc.path.len().saturating_sub(1)];
    for &id in ids {
        let other = d.find(id).ok_or_else(|| bad(C, "no source object"))?;
        if other.spread != loc.spread || other.path.split_last().is_none_or(|(_, path)| path != parent) {
            return Err(bad(C, "the objects must be on one spread and in one group"));
        }
    }
    if parent.is_empty() {
        return Ok(false);
    }
    for depth in 1..=parent.len() {
        let group = d.item_at(&ItemLoc { spread: loc.spread, path: parent[..depth].to_vec() }).ok_or_else(|| bad(C, "no source group"))?;
        if !group.is_group() || !group.states.is_empty() {
            return Err(bad(C, "only members of ordinary groups can be extracted"));
        }
    }
    for &id in ids {
        path_editable(d, id, C)?;
    }
    let world = d.parent_xf(&loc);
    // The caller's selection order need not be stacking order.
    let mut ordered = ids.to_vec();
    ordered.sort_by_key(|id| d.find(*id).map(|l| l.path));
    for id in ordered {
        let mut item = d.take_item(id)?;
        let xf = world * item.xf;
        Arc::make_mut(&mut item).xf = xf;
        d.spread_mut(loc.spread).ok_or_else(|| bad(C, "no source spread"))?.items.push(item);
    }
    Ok(true)
}

fn reorder(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "object.reorder";
    let mut ids = targets(s, p)?;
    let mut seen = HashSet::new();
    ids.retain(|i| seen.insert(*i));
    let Some(&first) = ids.first() else { return Err(bad(C, "no objects")) };
    let above = opt_u64(p, C, "above")?.map(ItemId);
    let below = opt_u64(p, C, "below")?.map(ItemId);
    let index = opt_u64(p, C, "index")?;
    let layer = opt_u64(p, C, "layer")?.map(designcraft_doc::LayerId);
    if [above.is_some(), below.is_some(), index.is_some()].into_iter().filter(|b| *b).count() > 1 {
        return Err(bad(C, "give only one of above, below and index"));
    }
    let target = above.map(|t| (t, true)).or(below.map(|t| (t, false)));
    let mut d = s.doc()?.doc.clone();
    let extracted = if bool_or(p, "extract", false) { extract_to_spread(Arc::make_mut(&mut d), &ids)? } else { false };
    let (spread, parent, new_items) = {
        let no_object = |id: ItemId| bad(C, format!("no object {}", id.0));
        let loc = d.find(first).ok_or_else(|| no_object(first))?;
        let Some((_, parent)) = loc.path.split_last() else { return Err(no_object(first)) };
        let parent = parent.to_vec();
        let sibling = |id: ItemId| d.find(id).is_some_and(|l| l.spread == loc.spread && l.path.split_last().is_some_and(|(_, pp)| pp == parent));
        for id in &ids {
            if d.find(*id).is_none() {
                return Err(no_object(*id));
            }
            if !sibling(*id) {
                return Err(bad(C, "the objects must be on one spread and in one group"));
            }
        }
        let in_group = !parent.is_empty();
        let group_layer = if in_group {
            let g = d.item_at(&designcraft_doc::ItemLoc { spread: loc.spread, path: parent.clone() }).ok_or_else(|| no_object(first))?;
            if !g.states.is_empty() {
                return Err(bad(C, "the states of a multi-state object are reordered in the Object States panel"));
            }
            Some(g.layer)
        } else {
            None
        };
        let own_layer = d.item(first).map(|i| i.layer).ok_or_else(|| no_object(first))?;
        let target_layer = match target {
            Some((t, _)) => {
                if ids.contains(&t) {
                    return Err(bad(C, "an object can't move next to itself"));
                }
                if d.find(t).is_none() {
                    return Err(no_object(t));
                }
                if !sibling(t) {
                    return Err(bad(C, "the target must be on the same spread and in the same group"));
                }
                let tl = d.item(t).map(|i| i.layer).ok_or_else(|| no_object(t))?;
                if layer.is_some_and(|l| l != tl) {
                    return Err(bad(C, "layer differs from the target's layer"));
                }
                if in_group { own_layer } else { tl }
            }
            None => layer.unwrap_or(own_layer),
        };
        if d.layer(target_layer).is_none() {
            return Err(bad(C, "no such layer"));
        }
        if let Some(gl) = group_layer
            && layer.is_some_and(|l| l != gl)
        {
            return Err(bad(C, "group members stay on their group's layer"));
        }
        let items: Vec<Arc<Item>> = match parent.split_first() {
            None => d.spread(loc.spread).map(|sp| sp.items.iter().cloned().collect()).ok_or_else(|| no_object(first))?,
            Some((&top_idx, rest)) => {
                let top = d.spread(loc.spread).and_then(|sp| sp.items.get(top_idx)).ok_or_else(|| no_object(first))?;
                rest.iter()
                    .try_fold(top.children().to_vec(), |items, &i| items.get(i).map(|g| g.children().to_vec()))
                    .ok_or_else(|| no_object(first))?
            }
        };
        // Moved objects keep their relative stacking order.
        let moved: Vec<Arc<Item>> = items.iter().filter(|i| ids.contains(&i.id)).cloned().collect();
        let rest: Vec<Arc<Item>> = items.iter().filter(|i| !ids.contains(&i.id)).cloned().collect();
        let at = match target {
            Some((t, front)) => {
                let i = rest.iter().position(|x| x.id == t).ok_or_else(|| no_object(t))?;
                if front { i + 1 } else { i }
            }
            None => {
                let k = usize::try_from(index.unwrap_or(0)).map_err(|_| bad(C, "index out of range"))?;
                // Positions of the layer's objects (all siblings in a group), topmost first.
                let stack: Vec<usize> = rest.iter().enumerate().filter(|(_, x)| in_group || x.layer == target_layer).map(|(i, _)| i).rev().collect();
                if k > stack.len() {
                    return Err(bad(C, format!("index {k} out of range (0..={})", stack.len())));
                }
                match (stack.get(k), stack.last()) {
                    (Some(&i), _) => i + 1,
                    (None, Some(&backmost)) => backmost,
                    (None, None) => rest.len(),
                }
            }
        };
        let (back, front) = rest.split_at(at.min(rest.len()));
        let moved = moved.into_iter().map(|mut it| {
            if !in_group && it.layer != target_layer {
                set_layer_deep(Arc::make_mut(&mut it), target_layer, 0);
            }
            it
        });
        let new_items: Vec<Arc<Item>> = back.iter().cloned().chain(moved).chain(front.iter().cloned()).collect();
        if !extracted && new_items.iter().zip(items.iter()).all(|(a, b)| a.id == b.id && a.layer == b.layer) {
            return ok();
        }
        (loc.spread, parent, new_items)
    };
    let extracted_doc = extracted.then(|| (*d).clone());
    s.edit(|d, _| {
        if let Some(doc) = extracted_doc {
            *d = doc;
        }
        let mut items = siblings_mut(d, spread, &parent).ok_or_else(|| bad(C, "the objects moved"))?;
        items.replace(new_items);
        ok()
    })
}

/// Sets the layer of `it` and its group members (nesting is bounded).
fn set_layer_deep(it: &mut Item, l: designcraft_doc::LayerId, depth: usize) {
    it.layer = l;
    if depth < 64
        && let Some(kids) = it.children_mut()
    {
        for k in kids {
            set_layer_deep(Arc::make_mut(k), l, depth + 1);
        }
    }
}

/// `object.setLayer`: moves the objects, or the top-level groups of group members, to a layer.
fn set_layer(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "object.setLayer";
    let l = designcraft_doc::LayerId(p.get("layer").and_then(Value::as_u64).ok_or_else(|| bad(C, "missing layer"))?);
    let ids = targets(s, p)?;
    s.edit(|d, _| {
        if d.layer(l).is_none() {
            return Err(bad(C, "no such layer"));
        }
        let mut tops: Vec<ItemId> = Vec::new();
        for id in &ids {
            if let Some(t) = d.top_level_of(*id)
                && !tops.contains(&t)
            {
                tops.push(t);
            }
        }
        for t in &tops {
            if let Some(it) = d.item_mut(*t) {
                set_layer_deep(it, l, 0);
            }
        }
        Ok(json!({"changed": tops.len()}))
    })
}

/// Where a group of `ids` goes: their spread, the path of the group holding them (empty at top
/// level), and their indices in that list, back to front.
struct GroupPlan {
    spread: SpreadRef,
    parent: Vec<usize>,
    indices: Vec<usize>,
}

/// Objects can be grouped when they share a spread and a parent: all top-level, or all in the
/// same group (which then holds the new group). A multi-state object keeps one state per child,
/// so objects inside one stay as they are.
fn group_plan(d: &Document, ids: &[ItemId]) -> std::result::Result<GroupPlan, String> {
    let mut seen = HashSet::new();
    let mut locs = Vec::new();
    for id in ids {
        if seen.insert(*id) {
            locs.push(d.find(*id).ok_or_else(|| format!("no object with id {}", id.0))?);
        }
    }
    if locs.len() < 2 {
        return Err("select at least two objects".into());
    }
    let mut plan: Option<GroupPlan> = None;
    for loc in locs {
        let Some((&i, parent)) = loc.path.split_last() else { return Err("object not found".into()) };
        match &mut plan {
            None => plan = Some(GroupPlan { spread: loc.spread, parent: parent.to_vec(), indices: vec![i] }),
            Some(p) if p.spread == loc.spread && p.parent == parent => p.indices.push(i),
            Some(_) => return Err(GROUP_SAME_LEVEL.into()),
        }
    }
    let Some(mut plan) = plan else { return Err("select at least two objects".into()) };
    if !plan.parent.is_empty() && d.item_at(&ItemLoc { spread: plan.spread, path: plan.parent.clone() }).is_some_and(|g| !g.states.is_empty()) {
        return Err("objects inside a multi-state object can't be grouped".into());
    }
    plan.indices.sort_unstable();
    Ok(plan)
}

const GROUP_SAME_LEVEL: &str = "objects to group must be on the same spread and at the same level (all top-level, or all in the same group)";

/// Menu state of Object › Group: the selection must be groupable.
fn can_group(s: &Session) -> std::result::Result<(), String> {
    has_selection(s)?;
    let st = s.active().ok_or_else(|| "no document open".to_string())?;
    group_plan(&st.doc, &st.selection.items).map(|_| ()).map_err(|_| super::CANT_GROUP_SELECTION.into())
}

fn group(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    s.edit(|d, sel| {
        let plan = group_plan(d, &ids).map_err(|e| bad("object.group", e))?;
        let missing = || bad("object.group", "the objects to group are gone");
        let mut siblings = siblings_mut(d, plan.spread, &plan.parent).ok_or_else(missing)?;
        let (Some(&back), Some(&front)) = (plan.indices.first(), plan.indices.last()) else { return Err(missing()) };
        let layer = siblings.get(back).ok_or_else(missing)?.layer;
        // Keep stacking order: remove front to back, then restore back-to-front order.
        let mut kids = Vec::with_capacity(plan.indices.len());
        for &i in plan.indices.iter().rev() {
            if i >= siblings.len() {
                return Err(missing());
            }
            kids.push(siblings.remove(i));
        }
        kids.reverse();
        let gid = ItemId(d.alloc());
        let mut g = Item::new(gid, layer, Shape::Group, designcraft_geom::PathData::default());
        let at = (front + 1).saturating_sub(kids.len());
        g.content = Content::Group { items: kids };
        let mut siblings = siblings_mut(d, plan.spread, &plan.parent).ok_or_else(missing)?;
        let len = siblings.len();
        siblings.insert(at.min(len), Arc::new(g));
        *sel = Selection::items(vec![gid]);
        Ok(json!({"id": gid.0}))
    })
}

fn ungroup(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    s.edit(|d, sel| {
        let mut out = Vec::new();
        for id in &ids {
            let Some(loc) = d.find(*id) else { continue };
            let Some(g) = d.item(*id).cloned() else { continue };
            // Only groups come apart: a frame holding pasted-into items stays whole, and objects
            // that aren't groups stay selected (as in InDesign).
            let Content::Group { items } = &g.content else {
                out.push(*id);
                continue;
            };
            if !g.is_group() || loc.path.len() != 1 {
                out.push(*id);
                continue;
            }
            let Some(sp) = d.spread_mut(loc.spread) else { continue };
            sp.items.remove(loc.path[0]);
            for (k, c) in items.iter().enumerate() {
                let mut c = (**c).clone();
                c.xf = g.xf * c.xf;
                out.push(c.id);
                sp.items.insert(loc.path[0] + k, Arc::new(c));
            }
        }
        *sel = Selection::items(out);
        ok()
    })
}

fn text_wrap(s: &mut Session, p: &Value) -> Result<Value> {
    use designcraft_doc::{ContourType, WrapMode, WrapSide};
    let side: Option<WrapSide> = match p.get("side") {
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| bad("object.textWrap", "unknown side"))?),
        None => None,
    };
    let contour = match p.get("contour") {
        Some(v) => Some(serde_json::from_value::<ContourType>(v.clone()).map_err(|_| bad("object.textWrap", "unknown contour type"))?),
        None => None,
    };
    let contour_path = match p.get("contourPath") {
        Some(v) => Some(v.as_str().ok_or_else(|| bad("object.textWrap", "contourPath must be a string"))?.to_owned()),
        None => None,
    };
    let inside_edges =
        p.get("insideEdges").map(|v| v.as_bool().ok_or_else(|| bad("object.textWrap", "insideEdges must be a boolean"))).transpose()?;
    let threshold = match p.get("threshold") {
        Some(v) => Some(v.as_u64().filter(|n| *n <= 254).ok_or_else(|| bad("object.textWrap", "threshold must be 0..254"))? as u8),
        None => None,
    };
    let mode: Option<WrapMode> = match p.get("mode") {
        // Null keeps each object's own mode (an edit of the offsets or Invert alone).
        Some(Value::Null) => None,
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| bad("object.textWrap", "unknown mode"))?),
        None if side.is_some() || contour.is_some() || contour_path.is_some() || inside_edges.is_some() || threshold.is_some() => None,
        None => Some(WrapMode::BoundingBox),
    };
    // Per side [top, left, bottom, right]; a null side keeps each object's own offset there, so
    // an edit of one side keeps the others of every object.
    // An array with no number in it changes no offset (and so keeps a custom boundary).
    let off: Option<[Option<f64>; 4]> = match p.get("offset") {
        Some(Value::Number(n)) => Some([n.as_f64(); 4]),
        Some(v) => serde_json::from_value::<[Option<f64>; 4]>(v.clone()).ok().filter(|o| o.iter().any(Option::is_some)),
        None => None,
    };
    let invert = p.get("invert").and_then(Value::as_bool);
    let content = match p.get("content").and_then(Value::as_bool) {
        Some(c) => c,
        None => p.get("ids").is_none() && p.get("id").is_none() && s.doc()?.selection.content,
    };
    // Whether the item's wrap outline may have changed: anything but Invert and Wrap To.
    let apply = move |i: &mut Item| -> bool {
        let plain = i.graphic().is_none();
        let w = match &mut i.content {
            Content::Graphic(g) if content => &mut g.wrap,
            _ => &mut i.wrap,
        };
        let before = w.clone();
        if let Some(m) = mode {
            // An outline edited on the canvas belongs to the mode it was made in: Bounding Box
            // after it is the plain box again. An imported boundary stays.
            if m != w.mode && w.user_modified {
                w.clear_path();
            }
            w.mode = m;
        }
        if let Some(o) = off {
            for (w, v) in w.offsets.iter_mut().zip(o) {
                if let Some(v) = v {
                    *w = v;
                }
            }
        }
        if let Some(v) = invert {
            w.invert = v;
        }
        if let Some(v) = side {
            w.side = v;
        }
        if let Some(c) = contour {
            w.contour = c;
            // Only a placed graphic's Contour wrap draws a box of its own; on any other object the
            // Contour wrap of Bounding Box type would follow the frame's shape, so it goes back to
            // the plain box (what an edited outline replaced).
            if mode.is_none() && plain && c == ContourType::BoundingBox && w.mode == WrapMode::Contour {
                w.mode = WrapMode::BoundingBox;
            }
        }
        if let Some(v) = inside_edges {
            w.inside_edges = v;
        }
        if let Some(v) = threshold {
            w.alpha_threshold = v;
        }
        // A path name concerns only Image Path wraps: the others keep their contour and boundary.
        let image_path = w.contour == ContourType::PhotoshopPath;
        if let Some(v) = &contour_path
            && image_path
        {
            w.contour_path = v.as_str().into();
        }
        // A custom boundary has the offsets built in and replaces the contour, so setting
        // either one rebuilds the wrap from the frame.
        if off.is_some() || contour.is_some() || (contour_path.is_some() && image_path) {
            w.clear_path();
        }
        *w != designcraft_doc::TextWrap { invert: w.invert, side: w.side, ..before }
    };
    let ids = targets(s, p)?;
    s.edit(|d, sel| {
        for id in &ids {
            let same = super::anchors::selected_wrap_is_edited(d, *id, content, sel.content);
            if let Some(it) = d.item_mut(*id)
                && apply(it)
                && same
            {
                // Its selected outline points were points of the outline it had.
                sel.wrap_anchors.retain(|a| a.0 != *id);
            }
        }
        Ok(())
    })?;
    // An Image Path contour with no path to follow wraps around the frame: say so.
    let d = &s.doc()?.doc;
    let mut warnings: Vec<String> = Vec::new();
    for id in &ids {
        let Some(it) = d.item(*id) else { continue };
        let Some(g) = it.graphic() else { continue };
        let w = if content { &g.wrap } else { &it.wrap };
        if let Some(f) = d.image_path_fallback(g.asset, w) {
            let m = f.fill(f.message());
            if !warnings.contains(&m) {
                warnings.push(m);
            }
        }
    }
    Ok(json!({"changed": ids.len(), "warnings": warnings}))
}

fn corner_options(s: &mut Session, p: &Value) -> Result<Value> {
    use designcraft_geom::corners::{Corner, CornerOptions, CornerShape};
    let opts = match p.get("corners") {
        Some(v) => {
            let corners: [Option<Corner>; 4] = serde_json::from_value(v.clone())
                .map_err(|e| bad("object.cornerOptions", format!("corners: four {{shape, size}} or null entries ({e})")))?;
            if corners.iter().flatten().any(|c| !c.size.is_finite() || c.size < 0.0) {
                return Err(bad("object.cornerOptions", "corner sizes must be finite and not negative"));
            }
            corners
        }
        None => {
            let shape = p.get("shape").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(CornerShape::Rounded);
            CornerOptions::uniform(shape, f64_or(p, "size", 12.0)).corners.map(Some)
        }
    };
    // A null corner keeps each object's own.
    set_flag(
        s,
        p,
        move |i| {
            for (c, new) in i.corners.corners.iter_mut().zip(opts) {
                if let Some(new) = new {
                    *c = new;
                }
            }
        },
        false,
    )
}

/// `object.matchAttributes`: the selected objects (or `ids`) take `from`'s appearance. With text
/// or table cells selected and no `ids` or `id` (the Eyedropper from the Type tool), the text takes
/// `from`'s fill colour, or its stroke colour with `target: "stroke"`.
pub(super) fn match_attributes(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.matchAttributes";
    let from = super::id_param(p, "from").ok_or_else(|| bad(ID, "missing from"))?;
    let src = s.doc()?.doc.item(from).cloned().ok_or(designcraft_doc::DocError::NoItem(from))?;
    let st = s.doc()?;
    if p.get("ids").is_none()
        && p.get("id").is_none()
        && st.selection.items.is_empty()
        && (st.selection.text.is_some() || st.selection.cells.is_some())
    {
        let stroke = str_param(p, "target") == Some("stroke");
        let (swatch, tint) = if stroke { (&src.stroke.swatch, src.stroke.tint) } else { (&src.fill.swatch, src.fill.tint) };
        // A stroke of no weight shows nothing to pick up.
        if swatch.is_empty() || (if stroke { src.stroke.is_none() } else { src.fill.is_none() }) {
            return Err(bad(ID, if stroke { "the clicked object has no stroke colour" } else { "the clicked object has no fill colour" }));
        }
        // A shape can still name a deleted swatch; say so here, not as the text command's error.
        if st.doc.swatch(swatch).is_none() {
            let which = if stroke { "stroke" } else { "fill" };
            return Err(bad(ID, format!("the clicked object's {which} swatch `{swatch}` is no longer in the document")));
        }
        let attrs = if stroke { json!({"stroke": swatch, "strokeTint": tint}) } else { json!({"fill": swatch, "fillTint": tint}) };
        return crate::cmd::text::format_chars(s, &attrs);
    }
    set_flag(
        s,
        p,
        move |i| {
            if i.id == src.id {
                return;
            }
            i.fill = src.fill.clone();
            i.stroke = src.stroke.clone();
            i.corners = src.corners;
            i.opacity = src.opacity;
            i.blend = src.blend;
            i.effects = src.effects.clone();
            i.levels.fill = src.levels.fill.clone();
            i.levels.stroke = src.levels.stroke.clone();
            if i.is_text_frame() && src.is_text_frame() {
                i.levels.text = src.levels.text.clone();
            }
        },
        false,
    )
}

/// `patch` merged into `base`: objects field by field (recursively), anything else replaced.
fn merge_json(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                merge_json(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// Keep effect values in their ranges: opacities 0–1, sizes and distances ≥ 0, percentages 0–100.
fn sanitize_effects(e: &mut designcraft_doc::Effects) -> Result<()> {
    const ID: &str = "object.effects";
    let len = |v: &mut f64| -> Result<()> {
        if !v.is_finite() {
            return Err(bad(ID, "values must be finite"));
        }
        *v = v.clamp(0.0, 10_000.0);
        Ok(())
    };
    let pct = |v: &mut f64| -> Result<()> {
        if !v.is_finite() {
            return Err(bad(ID, "values must be finite"));
        }
        *v = v.clamp(0.0, 100.0);
        Ok(())
    };
    let ang = |v: &mut f64| -> Result<()> {
        if !v.is_finite() {
            return Err(bad(ID, "values must be finite"));
        }
        *v = (*v + 180.0).rem_euclid(360.0) - 180.0;
        Ok(())
    };
    let op = |v: &mut f32| -> Result<()> {
        if !v.is_finite() {
            return Err(bad(ID, "values must be finite"));
        }
        *v = v.clamp(0.0, 1.0);
        Ok(())
    };
    let ds = &mut e.drop_shadow;
    op(&mut ds.opacity)?;
    ang(&mut ds.angle)?;
    len(&mut ds.distance)?;
    len(&mut ds.size)?;
    pct(&mut ds.spread)?;
    let is = &mut e.inner_shadow;
    op(&mut is.opacity)?;
    ang(&mut is.angle)?;
    len(&mut is.distance)?;
    len(&mut is.size)?;
    pct(&mut is.choke)?;
    let og = &mut e.outer_glow;
    op(&mut og.opacity)?;
    len(&mut og.size)?;
    pct(&mut og.spread)?;
    let ig = &mut e.inner_glow;
    op(&mut ig.opacity)?;
    len(&mut ig.size)?;
    pct(&mut ig.choke)?;
    let bv = &mut e.bevel;
    len(&mut bv.size)?;
    len(&mut bv.depth)?;
    ang(&mut bv.angle)?;
    op(&mut bv.highlight_opacity)?;
    op(&mut bv.shadow_opacity)?;
    let sa = &mut e.satin;
    op(&mut sa.opacity)?;
    ang(&mut sa.angle)?;
    len(&mut sa.distance)?;
    len(&mut sa.size)?;
    len(&mut e.feather)?;
    pct(&mut e.feather_options.choke)?;
    for w in &mut e.directional_feather.widths {
        len(w)?;
    }
    let gf = &mut e.gradient_feather;
    ang(&mut gf.angle)?;
    op(&mut gf.start)?;
    op(&mut gf.end)?;
    Ok(())
}

/// One level's edit in `object.effects`: an effects patch, merged into the level's effects as the
/// Effects dialog sets them, and the opacity and blend to give the level.
struct LevelPatch {
    effects: Option<Value>,
    opacity: Option<f32>,
    blend: Option<BlendMode>,
}

impl LevelPatch {
    fn read(p: &Value) -> Result<LevelPatch> {
        const ID: &str = "object.effects";
        let effects = match p.get("effects") {
            None | Some(Value::Null) => None,
            Some(v @ Value::Object(_)) => Some(v.clone()),
            Some(_) => return Err(bad(ID, "effects must be an object")),
        };
        let opacity = match p.get("opacity") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_f64().filter(|o| o.is_finite()).ok_or_else(|| bad(ID, "opacity must be a number"))?.clamp(0.0, 1.0) as f32),
        };
        let blend = match p.get("blend") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let raw = v.as_str().ok_or_else(|| bad(ID, "blend must be a string"))?;
                Some(BlendMode::parse(raw).ok_or_else(|| bad(ID, format!("unknown blend mode `{raw}`")))?)
            }
        };
        Ok(LevelPatch { effects, opacity, blend })
    }

    fn is_empty(&self) -> bool {
        self.effects.is_none() && self.opacity.is_none() && self.blend.is_none()
    }

    fn apply(&self, t: &mut Transparency) -> Result<()> {
        if let Some(patch) = &self.effects {
            t.effects = merge_effects(&t.effects, patch)?;
        }
        if let Some(o) = self.opacity {
            t.opacity = o;
        }
        if let Some(b) = self.blend {
            t.blend = b;
        }
        Ok(())
    }
}

/// `effects` with the fields `patch` gives replaced, each value kept in its range.
fn merge_effects(effects: &Effects, patch: &Value) -> Result<Effects> {
    const ID: &str = "object.effects";
    let mut cur = serde_json::to_value(effects).map_err(|e| bad(ID, e.to_string()))?;
    // Default effects are left out of the serialized form; a patch without `mode` would then read
    // the legacy Normal instead of the effect's current (Multiply, Screen) mode.
    for (key, now) in [("innerShadow", serde_json::to_value(&effects.inner_shadow)), ("outerGlow", serde_json::to_value(&effects.outer_glow))] {
        if let (Some(o), Ok(now)) = (cur.as_object_mut(), now) {
            o.entry(key).or_insert(now);
        }
    }
    merge_json(&mut cur, patch);
    let mut fx: Effects = serde_json::from_value(cur).map_err(|e| bad(ID, format!("effects: {e}")))?;
    sanitize_effects(&mut fx)?;
    Ok(fx)
}

fn effects_all(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.effects";
    let top = LevelPatch::read(p)?;
    // The document's global light angle, changed from an Angle field with Use Global Light on.
    let global_light = match p.get("globalLight") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad(ID, "globalLight must be a number"))?),
    };
    let (ids, patches) = match p.get("levels") {
        None | Some(Value::Null) => {
            let (level, ids) = level_targets(s, p, ID)?;
            (ids, vec![(level, top)])
        }
        Some(Value::Object(given)) => {
            if !matches!(p.get("level"), None | Some(Value::Null)) {
                return Err(bad(ID, "give level or levels, not both"));
            }
            if !top.is_empty() {
                return Err(bad(ID, "with levels, give effects, opacity and blend inside each level"));
            }
            let mut patches = Vec::new();
            for (name, v) in given {
                let level = Level::parse(name).ok_or_else(|| bad(ID, format!("unknown level `{name}`")))?;
                // `Fill` and `fill` name one level: two patches would each start from its old value.
                if patches.iter().any(|(l, _)| *l == level) {
                    return Err(bad(ID, format!("level `{}` given twice", level.id())));
                }
                if !v.is_object() {
                    return Err(bad(ID, format!("levels.{name} must be an object")));
                }
                patches.push((level, LevelPatch::read(v)?));
            }
            let ids = level_objects(s, p, ID)?;
            let d = &s.doc()?.doc;
            for (level, _) in &patches {
                with_level(d, &ids, *level, ID)?;
            }
            (ids, patches)
        }
        Some(_) => return Err(bad(ID, "levels must be an object")),
    };
    let d = &s.doc()?.doc;
    let light = global_light.map(|a| (a + 180.0).rem_euclid(360.0) - 180.0).filter(|a| *a != d.settings.global_light);
    let mut changes = Vec::new();
    let mut changed = 0;
    for id in &ids {
        let Some(it) = d.item(*id) else { continue };
        if it.locked {
            continue;
        }
        let mut has_level = false;
        for (level, patch) in &patches {
            let Some(was) = it.transparency(*level) else { continue };
            has_level = true;
            let mut t = was.clone();
            patch.apply(&mut t)?;
            if t != was {
                changes.push((*id, *level, t));
            }
        }
        changed += usize::from(has_level);
    }
    if changes.is_empty() && light.is_none() {
        return Ok(json!({"changed": changed}));
    }
    s.edit(|d, _| {
        if let Some(a) = light {
            d.settings.global_light = a;
        }
        for (id, level, t) in changes {
            if let Some(it) = d.item_mut(id) {
                it.set_transparency(level, t);
            }
        }
        Ok(json!({"changed": changed}))
    })
}

/// Whether `f` would change any of the objects `ids`.
fn changes_any(d: &Document, ids: &[ItemId], f: impl Fn(&mut Item)) -> bool {
    ids.iter().any(|id| {
        d.item(*id).is_some_and(|it| {
            let mut next = it.clone();
            f(&mut next);
            next != *it
        })
    })
}

/// The `level` a transparency command names, or None when it names none.
fn level_param(p: &Value, cmd: &str) -> Result<Option<Level>> {
    match p.get("level") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let raw = v.as_str().ok_or_else(|| bad(cmd, "level must be a string"))?;
            Level::parse(raw).map(Some).ok_or_else(|| bad(cmd, format!("unknown level `{raw}`")))
        }
    }
}

/// A call that names no objects while the Type tool has a caret or selected text and no object is
/// selected: transparency commands then act on the frames showing that text, on their Text level
/// unless the call names another.
fn from_type_tool(s: &Session, p: &Value) -> bool {
    super::ids_param(p, "ids").is_none()
        && super::id_param(p, "id").is_none()
        && s.doc().is_ok_and(|st| st.selection.items.is_empty() && st.selection.text.is_some())
}

/// An error when `ids` is present but not a list of object ids, or `id` is present but not an
/// object id: a malformed selector must not read as absent and fall back to the Type-tool target.
/// An empty `ids` list is valid and names nothing.
fn check_selector(p: &Value, cmd: &str) -> Result<()> {
    if let Some(v) = p.get("ids") {
        if !v.as_array().is_some_and(|a| a.iter().all(|x| x.as_u64().is_some())) {
            return Err(bad(cmd, format!("ids must be a list of object ids, not {v}")));
        }
    } else if let Some(v) = p.get("id")
        && v.as_u64().is_none()
    {
        return Err(bad(cmd, format!("id must be an object id, not {v}")));
    }
    Ok(())
}

/// The objects a transparency command acts on: the named or selected objects, or with the Type
/// tool every frame that shows part of the selected text (a caret: the frame it is drawn in).
fn level_objects(s: &Session, p: &Value, cmd: &str) -> Result<Vec<ItemId>> {
    check_selector(p, cmd)?;
    if from_type_tool(s, p) { Ok(text_frame_options_frames(s)) } else { targets(s, p) }
}

/// The targets among `ids` that have `level`, or the error naming the level when none has it.
fn with_level(d: &Document, ids: &[ItemId], level: Level, cmd: &str) -> Result<Vec<ItemId>> {
    let kept: Vec<ItemId> = ids.iter().copied().filter(|id| d.item(*id).is_some_and(|it| it.transparency(level).is_some())).collect();
    if kept.is_empty() && !ids.is_empty() {
        return Err(bad(cmd, format!("the selection has no {} level", level.label())));
    }
    Ok(kept)
}

/// The level a transparency command acts on (its `level`, else Text from the Type tool, else
/// Object) and the targets that have it.
fn level_targets(s: &Session, p: &Value, cmd: &str) -> Result<(Level, Vec<ItemId>)> {
    check_selector(p, cmd)?;
    let level = level_param(p, cmd)?.unwrap_or(if from_type_tool(s, p) { Level::Text } else { Level::Object });
    let ids = level_objects(s, p, cmd)?;
    let ids = with_level(&s.doc()?.doc, &ids, level, cmd)?;
    Ok((level, ids))
}

/// The new transparency of `level` on each of `ids` that `f` changes.
fn level_changes(
    d: &Document,
    ids: &[ItemId],
    level: Level,
    f: impl Fn(&mut Transparency) -> Result<()>,
) -> Result<Vec<(ItemId, Level, Transparency)>> {
    let mut changes = Vec::new();
    for id in ids {
        let Some(was) = d.item(*id).and_then(|it| it.transparency(level)) else { continue };
        let mut t = was.clone();
        f(&mut t)?;
        if t != was {
            changes.push((*id, level, t));
        }
    }
    Ok(changes)
}

/// Writes `changes` in one edit (one undo step) and reports `changed`. With no changes nothing is
/// written, so no undo step is made.
fn write_levels(s: &mut Session, changes: Vec<(ItemId, Level, Transparency)>, changed: usize) -> Result<Value> {
    if changes.is_empty() {
        return Ok(json!({"changed": changed}));
    }
    s.edit(|d, _| {
        for (id, level, t) in changes {
            if let Some(it) = d.item_mut(id) {
                it.set_transparency(level, t);
            }
        }
        Ok(json!({"changed": changed}))
    })
}

/// `object.clearEffects`: a level's effects go, or each listed level's with `levels`, or with
/// `level: "all"` (or `opaque` and no level) every level's effects go and every level becomes
/// Normal 100 %.
fn clear_effects(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.clearEffects";
    let opaque = bool_or(p, "opaque", false);
    let listed = p.get("levels").filter(|v| !v.is_null());
    let all = listed.is_none()
        && match p.get("level") {
            None | Some(Value::Null) => opaque,
            Some(Value::String(l)) => l.eq_ignore_ascii_case("all"),
            Some(_) => false,
        };
    let (levels, ids) = if all {
        (Level::ALL.to_vec(), level_objects(s, p, ID)?)
    } else if let Some(listed) = listed {
        if p.get("level").is_some_and(|v| !v.is_null()) {
            return Err(bad(ID, "give level or levels, not both"));
        }
        let raw = listed.as_array().ok_or_else(|| bad(ID, "levels must be an array of level names"))?;
        let mut levels = Vec::new();
        for v in raw {
            let level = level_param(&json!({"level": v}), ID)?.ok_or_else(|| bad(ID, "levels must be an array of level names"))?;
            if !levels.contains(&level) {
                levels.push(level);
            }
        }
        let first = *levels.first().ok_or_else(|| bad(ID, "levels must name at least one level"))?;
        let ids = level_objects(s, p, ID)?;
        let d = &s.doc()?.doc;
        // A listed level no target has is skipped; with none of them anywhere, the first one's error.
        if !levels.iter().any(|l| ids.iter().any(|id| d.item(*id).is_some_and(|it| it.transparency(*l).is_some()))) {
            with_level(d, &ids, first, ID)?;
        }
        (levels, ids)
    } else {
        let (level, ids) = level_targets(s, p, ID)?;
        (vec![level], ids)
    };
    let d = &s.doc()?.doc;
    let mut changes = Vec::new();
    let mut changed = 0;
    for id in &ids {
        // Locked objects, in a locked group or on a locked layer too, keep their effects, as with
        // `object.effects`.
        if path_editable(d, *id, ID).is_err() {
            continue;
        }
        let Some(it) = d.item(*id) else { continue };
        let before = changes.len();
        for level in &levels {
            let Some(was) = it.transparency(*level) else { continue };
            let mut t = Transparency { effects: Effects::default(), ..was.clone() };
            if all || opaque {
                t.opacity = 1.0;
                t.blend = BlendMode::Normal;
            }
            if t != was {
                changes.push((*id, *level, t));
            }
        }
        changed += usize::from(changes.len() > before);
    }
    write_levels(s, changes, changed)
}

/// The names of the effects turned on, as the `Effects` fields are called.
fn effect_names(fx: &Effects) -> Vec<&'static str> {
    [
        ("dropShadow", fx.drop_shadow.on),
        ("innerShadow", fx.inner_shadow.on),
        ("outerGlow", fx.outer_glow.on),
        ("innerGlow", fx.inner_glow.on),
        ("bevel", fx.bevel.on),
        ("satin", fx.satin.on),
        ("feather", fx.feather > 0.0),
        ("directionalFeather", fx.directional_feather.on),
        ("gradientFeather", fx.gradient_feather.on),
    ]
    .into_iter()
    .filter_map(|(name, on)| on.then_some(name))
    .collect()
}

/// `object.levels`: each level's opacity, blend and effects across the targets, null where they
/// differ.
fn levels_info(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = level_objects(s, p, "object.levels")?;
    let st = s.doc()?;
    let content = p.get("content").and_then(Value::as_bool).unwrap_or(st.selection.content);
    let items: Vec<&Item> = ids.iter().filter_map(|id| st.doc.item(*id)).collect();
    let mut available: Vec<Level> = items.first().map(|it| it.levels_available(content).to_vec()).unwrap_or_default();
    for it in &items {
        let has = it.levels_available(content);
        available.retain(|l| has.contains(l));
    }
    let levels: Vec<Value> = Level::ALL
        .into_iter()
        .filter_map(|level| {
            let ts: Vec<Transparency> = items.iter().filter_map(|it| it.transparency(level)).collect();
            let first = ts.first()?;
            let (lo, hi) = ts.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), t| (lo.min(t.opacity), hi.max(t.opacity)));
            // Values closer than 0.0005 count as one.
            let opacity_mixed = hi - lo > 0.0005;
            let blend_mixed = ts.iter().any(|t| t.blend != first.blend);
            let names = effect_names(&first.effects);
            let effects_mixed = ts.iter().any(|t| effect_names(&t.effects) != names);
            let opacity = (f64::from(first.opacity) * 10_000.0).round() / 10_000.0;
            Some(json!({
                "level": level.id(),
                "opacity": if opacity_mixed { Value::Null } else { json!(opacity) },
                "blend": if blend_mixed { Value::Null } else { serde_json::to_value(first.blend).unwrap_or(Value::Null) },
                "effects": if effects_mixed { Value::Null } else { json!(names) },
                "mixed": {"opacity": opacity_mixed, "blend": blend_mixed, "effects": effects_mixed},
            }))
        })
        .collect();
    Ok(json!({"count": items.len(), "available": available.iter().map(|l| l.id()).collect::<Vec<_>>(), "levels": levels}))
}

fn set_flag(s: &mut Session, p: &Value, f: impl Fn(&mut Item), deselect: bool) -> Result<Value> {
    let ids = targets(s, p)?;
    if !changes_any(&s.doc()?.doc, &ids, &f) {
        // No undo step for values the objects already have; Lock and Hide still deselect.
        if deselect {
            s.doc_mut()?.selection = Selection::default();
        }
        return Ok(json!({"changed": ids.len()}));
    }
    s.edit(|d, sel| {
        for id in &ids {
            if let Some(it) = d.item_mut(*id) {
                f(it);
            }
        }
        if deselect {
            *sel = Selection::default();
        }
        Ok(json!({"changed": ids.len()}))
    })
}

/// An object a colour command may change: neither it nor its layer is locked.
fn unlocked(d: &Document, it: &Item) -> bool {
    !it.locked && d.layer(it.layer).is_none_or(|l| !l.locked)
}

/// Whether `loc`'s item, an ancestor group, or any of their layers is locked.
fn is_locked_at(d: &Document, loc: &ItemLoc) -> bool {
    let Some((&first, rest)) = loc.path.split_first() else {
        return false;
    };
    let Some(top) = d.spread(loc.spread).and_then(|sp| sp.items.get(first)) else {
        return false;
    };
    if !unlocked(d, top) {
        return true;
    }
    let mut items = top.children();
    for &i in rest {
        let Some(it) = items.get(i) else { break };
        if !unlocked(d, it) {
            return true;
        }
        items = it.children();
    }
    false
}

/// Whether `id` exists and neither it, an ancestor group, nor any of their layers is locked.
fn item_unlocked(d: &Document, id: ItemId) -> bool {
    d.find(id).is_some_and(|loc| !is_locked_at(d, &loc))
}

fn any_unlocked(s: &Session, ids: &[ItemId]) -> Result<bool> {
    let d = &s.doc()?.doc;
    Ok(ids.iter().any(|id| item_unlocked(d, *id)))
}

/// Whether at least one of `ids` is unlocked; returns `NoItem` if any id does not exist.
fn any_existing_unlocked(s: &Session, ids: &[ItemId]) -> Result<bool> {
    let d = &s.doc()?.doc;
    let mut any = false;
    for id in ids {
        let loc = d.find(*id).ok_or(designcraft_doc::DocError::NoItem(*id))?;
        if !is_locked_at(d, &loc) {
            any = true;
        }
    }
    Ok(any)
}

/// Refuses a path edit on `id` when it, a group it sits in, or its layer is locked.
pub(super) fn path_editable(d: &Document, id: ItemId, cmd: &str) -> Result<()> {
    let loc = d.find(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
    if is_locked_at(d, &loc) {
        return Err(bad(cmd, "the path is locked"));
    }
    Ok(())
}

fn has_editable_selection(s: &Session) -> std::result::Result<(), String> {
    has_selection(s)?;
    let st = s.active().ok_or_else(|| super::NOTHING_SELECTED.to_string())?;
    if st.selection.items.iter().any(|id| st.doc.item(*id).is_some_and(|it| unlocked(&st.doc, it))) {
        Ok(())
    } else {
        Err("the selected objects are locked".into())
    }
}

/// [`has_editable_selection`], or with the Type tool a frame showing the text that isn't locked.
fn has_editable_selection_or_text(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| d.selection.items.is_empty() && d.selection.text.is_some()) {
        let frames = text_frame_options_frames(s);
        if !frames.is_empty() {
            let st = s.active().ok_or_else(|| super::NOTHING_SELECTED.to_string())?;
            return if frames.iter().any(|id| st.doc.item(*id).is_some_and(|it| unlocked(&st.doc, it))) {
                Ok(())
            } else {
                Err("the selected objects are locked".into())
            };
        }
    }
    has_editable_selection(s)
}

/// Runs `f` on each unlocked target in one edit (one undo step, or none when nothing changes).
fn edit_unlocked(s: &mut Session, p: &Value, f: impl Fn(&mut Item)) -> Result<Value> {
    let mut ids = targets(s, p)?;
    let doc = &s.doc()?.doc;
    ids.retain(|id| doc.item(*id).is_some_and(|it| unlocked(doc, it)));
    if !changes_any(doc, &ids, &f) {
        return Ok(json!({"changed": ids.len()}));
    }
    s.edit(|d, _| {
        for id in &ids {
            if let Some(it) = d.item_mut(*id) {
                f(it);
            }
        }
        Ok(json!({"changed": ids.len()}))
    })
}

/// A stroke that gets a colour needs a weight to show it.
fn visible_weight(st: &mut Stroke) {
    if st.swatch != designcraft_color::swatch::NONE && st.weight <= 0.0 {
        st.weight = Stroke::default().weight;
    }
}

fn swap_fill_stroke(it: &mut Item) {
    let fill = std::mem::take(&mut it.fill);
    it.fill = Fill { swatch: std::mem::take(&mut it.stroke.swatch), tint: it.stroke.tint, ..fill.clone() };
    it.stroke.swatch = fill.swatch;
    it.stroke.tint = fill.tint;
    visible_weight(&mut it.stroke);
}

fn default_fill_stroke(it: &mut Item) {
    it.fill = Fill { swatch: designcraft_color::swatch::NONE.into(), tint: 1.0, ..it.fill.clone() };
    it.stroke.swatch = designcraft_color::swatch::BLACK.into();
    it.stroke.tint = 1.0;
    visible_weight(&mut it.stroke);
}

/// Edits the effects of the call's level on its targets. A value that isn't a finite number is
/// refused; the others are clamped to their ranges.
fn set_effects(s: &mut Session, p: &Value, cmd: &'static str, f: impl Fn(&mut Effects)) -> Result<Value> {
    let (level, ids) = level_targets(s, p, cmd)?;
    let d = &s.doc()?.doc;
    let changes = level_changes(d, &ids, level, |t| {
        f(&mut t.effects);
        t.effects = std::mem::take(&mut t.effects).sanitized().map_err(|m| bad(cmd, m))?;
        Ok(())
    })?;
    write_levels(s, changes, ids.len())
}

/// `object.unlockAll`: unlocks every top-level object of the spreads being edited and selects those
/// that were locked, as far as they can be selected. With none to select, the selection stays.
fn unlock_all(s: &mut Session) -> Result<Value> {
    let parents = s.doc()?.editing_parents;
    s.edit(|d, sel| {
        let off_limits: Vec<_> = d.layers.iter().filter(|l| l.locked || !l.visible).map(|l| l.id).collect();
        let mut unlocked = Vec::new();
        each_edited_object(d, parents, |it| {
            if it.locked && !it.hidden && !off_limits.contains(&it.layer) {
                unlocked.push(it.id);
            }
            it.locked = false;
        });
        if !unlocked.is_empty() {
            *sel = Selection::items(unlocked);
        }
        ok()
    })
}

/// `object.showAll`: shows every object of the spreads being edited.
fn show_all(s: &mut Session) -> Result<Value> {
    let parents = s.doc()?.editing_parents;
    s.edit(|d, _| {
        each_edited_object(d, parents, |it| it.hidden = false);
        ok()
    })
}

/// Runs `f` on every top-level object of the spreads being edited: the parent spreads while
/// `parents` are edited, otherwise the document spreads (as `edit.selectAll` does).
fn each_edited_object(d: &mut Document, parents: bool, mut f: impl FnMut(&mut Item)) {
    let spreads = if parents { &mut d.parents } else { &mut d.spreads };
    for sp in spreads {
        for it in &mut Arc::make_mut(sp).items {
            f(Arc::make_mut(it));
        }
    }
}

fn content_type(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let t = str_param(p, "type").unwrap_or("unassigned").to_string();
    s.edit(|d, _| {
        for id in &ids {
            let cur = d.item(*id).map(|i| i.content.clone());
            match (t.as_str(), cur) {
                ("text", Some(Content::Unassigned | Content::Graphic(_))) => {
                    let sid = StoryId(d.alloc());
                    let mut st = Story::new(sid);
                    st.direction = d.new_story_direction();
                    st.frames.push(*id);
                    d.stories.insert(sid, Arc::new(st));
                    if let Some(it) = d.item_mut(*id) {
                        it.content = Content::Text(TextFrame { story: sid, options: TextFrameOptions::default() });
                    }
                }
                ("graphic" | "unassigned", Some(Content::Text(tf))) => {
                    let empty = d.story(tf.story).map(|s| s.frames.len() == 1).unwrap_or(true);
                    if let Some(st) = d.story_mut(tf.story) {
                        st.frames.retain(|f| f != id);
                    }
                    if empty {
                        d.stories.remove(&tf.story);
                        d.story_element_to_item(tf.story, *id);
                    }
                    if let Some(it) = d.item_mut(*id) {
                        it.content = Content::Unassigned;
                        it.levels.text = Default::default();
                        // A text frame made a graphic frame shows the empty graphic frame's X,
                        // unless it carries a style of its own.
                        if t == "graphic" && takes_graphic_x(it) {
                            it.object_style = BASIC_GRAPHICS_FRAME.into();
                        }
                        // Unassigned leaves the frame with no X, picked by its outline.
                        if t == "unassigned" {
                            it.graphic_type = false;
                            if it.is_empty_graphic_frame() {
                                it.object_style = NO_OBJECT_STYLE.into();
                            }
                        }
                    }
                }
                ("graphic" | "unassigned", Some(Content::Graphic(_))) if t == "unassigned" => {
                    if let Some(it) = d.item_mut(*id) {
                        it.content = Content::Unassigned;
                        it.graphic_type = false;
                        if it.is_empty_graphic_frame() {
                            it.object_style = NO_OBJECT_STYLE.into();
                        }
                    }
                }
                // An empty frame's content type lives in its object style: the graphic frame's
                // style draws the X and takes clicks across the frame, none leaves only its lines.
                ("unassigned", Some(Content::Unassigned)) => {
                    if let Some(it) = d.item_mut(*id) {
                        it.graphic_type = false;
                        if it.is_empty_graphic_frame() {
                            it.object_style = NO_OBJECT_STYLE.into();
                        }
                    }
                }
                ("graphic", Some(Content::Unassigned)) => {
                    if let Some(it) = d.item_mut(*id).filter(|it| takes_graphic_x(it)) {
                        it.object_style = BASIC_GRAPHICS_FRAME.into();
                    }
                }
                _ => {}
            }
        }
        ok()
    })
}

/// Whether Content › Graphic on an empty frame gives it the empty graphic frame's style (and its X):
/// a closed path, picked across its area, with no style of its own.
fn takes_graphic_x(it: &Item) -> bool {
    it.path.is_closed() && it.path.encloses_area() && [NO_OBJECT_STYLE, BASIC_TEXT_FRAME].contains(&it.object_style.as_str())
}

/// The most columns a text frame takes.
pub(crate) const MAX_FRAME_COLUMNS: u64 = 40;
/// The frames `object.textFrameOptions` changes when the call names none: the selected objects,
/// or with the Type tool the frame that shows the caret or every frame holding part of the
/// selected text.
pub fn text_frame_options_frames(s: &Session) -> Vec<ItemId> {
    let Ok(st) = s.doc() else { return Vec::new() };
    if !st.selection.items.is_empty() {
        return st.selection.items.clone();
    }
    st.selection.text.map(|t| text_selection_frames(s, &t)).unwrap_or_default()
}

/// Text Frame Options act on the selected objects, or with the Type tool on the frames that hold
/// the caret or the selected text. A caret whose story gives no frame leaves nothing to act on.
fn has_selection_or_text(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| d.selection.text.is_some()) && !text_frame_options_frames(s).is_empty() {
        return Ok(());
    }
    has_selection(s)
}

fn text_frame_options(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.textFrameOptions";
    let st = s.doc()?;
    // A call that names its objects acts on those; an empty `ids` names nothing. `ids`, when
    // given, wins over `id`, and a value that is not an object id is an error.
    let ids = match (p.get("ids"), p.get("id")) {
        (Some(v), _) => v
            .as_array()
            .and_then(|a| a.iter().map(|x| x.as_u64().map(ItemId)).collect::<Option<Vec<_>>>())
            .ok_or_else(|| bad(ID, format!("ids must be a list of object ids, not {v}")))?,
        (None, Some(v)) => vec![v.as_u64().map(ItemId).ok_or_else(|| bad(ID, format!("id must be an object id, not {v}")))?],
        (None, None) => text_frame_options_frames(s),
    };
    // With a text caret the command runs before named objects are checked.
    if let Some(gone) = ids.iter().find(|i| st.doc.item(**i).is_none()) {
        return Err(bad(ID, format!("no object with id {}", gone.0)));
    }
    if ids.is_empty() {
        return Err(bad(ID, super::NOTHING_SELECTED));
    }
    let ranged = |key: &str, lo: f64, hi: f64, what: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && (lo..=hi).contains(&x) => Ok(Some(x)),
            _ => Err(bad(ID, format!("{key} must be {what} from {lo} to {hi}, not {v}"))),
        },
    };
    let rule_weight = ranged("columnRuleWeight", 0.0, 1000.0, "a number of points")?;
    let rule_tint = ranged("columnRuleTint", 0.0, 1.0, "a tint")?;
    let rule_offset = ranged("columnRuleOffset", -1440.0, 1440.0, "a number of points")?;
    let rule_top = ranged("columnRuleTopInset", -1440.0, 1440.0, "a number of points")?;
    let rule_bottom = ranged("columnRuleBottomInset", -1440.0, 1440.0, "a number of points")?;
    let min_height = ranged("minimumHeight", 0.0, crate::autosize::MAX_SIDE, "a number of points")?;
    let min_width = ranged("minimumWidth", 0.0, crate::autosize::MAX_SIDE, "a number of points")?;
    let column_width = ranged("columnWidth", 0.0, 15552.0, "a number of points")?;
    let first_baseline_min = ranged("firstBaselineMin", 0.0, 15552.0, "a number of points")?;
    let spacing_limit = ranged("paragraphSpacingLimit", 0.0, 15552.0, "a number of points")?;
    let gutter = ranged("gutter", 0.0, 15552.0, "a number of points")?;
    let columns = match p.get("columns") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| (1..=MAX_FRAME_COLUMNS).contains(n))
                .ok_or_else(|| bad(ID, format!("columns must be a whole number from 1 to {MAX_FRAME_COLUMNS}, not {v}")))? as u32,
        ),
    };
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(v) => Err(bad(ID, format!("{key} must be true or false, not {v}"))),
    };
    let use_min_height = flag("useMinimumHeight")?;
    let use_min_width = flag("useMinimumWidth")?;
    let no_line_breaks = flag("noLineBreaks")?;
    let ignore_wrap = flag("ignoreWrap")?;
    let balance_columns = flag("balanceColumns")?;
    let column_rule = flag("columnRule")?;
    let vertical = flag("vertical")?;
    let inset = frame_inset_param(p)?;
    let vertical_justification: Option<designcraft_doc::VerticalJustification> =
        frame_choice_param(p, "verticalJustification", "top|center|bottom|justify")?;
    let first_baseline: Option<designcraft_doc::FirstBaseline> =
        frame_choice_param(p, "firstBaseline", "ascent|capHeight|leading|xHeight|fixed|emboxHeight")?;
    let auto_size: Option<designcraft_doc::AutoSize> =
        frame_choice_param(p, "autoSize", "off|heightOnly|widthOnly|heightAndWidth|heightAndWidthProportionally")?;
    let columns_kind: Option<designcraft_doc::ColumnsKind> = frame_choice_param(p, "columnsKind", "fixedNumber|fixedWidth|flexibleWidth")?;
    let reference = match p.get("autoSizeReference") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(|n| crate::autosize::REFERENCES.iter().position(|r| *r == n))
                .ok_or_else(|| bad(ID, format!("autoSizeReference must be one of {}, not {v}", crate::autosize::REFERENCES.join("|"))))?
                as u8,
        ),
    };
    // `Some(None)` turns the frame's custom baseline grid off.
    let custom_grid = match p.get("baselineGrid") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Object(g)) => {
            let num = |key: &str, lo: f64, hi: f64| match g.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => match v.as_f64() {
                    Some(x) if x.is_finite() && (lo..=hi).contains(&x) => Ok(Some(x)),
                    _ => Err(bad(ID, format!("baselineGrid.{key} must be a number of points from {lo} to {hi}, not {v}"))),
                },
            };
            let start = num("start", -15552.0, 15552.0)?;
            let increment = num("increment", 0.0, 15552.0)?;
            let relative_to = match g.get("relativeTo") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    v.as_str()
                        .and_then(designcraft_doc::FrameGridRelative::from_name)
                        .ok_or_else(|| bad(ID, format!("baselineGrid.relativeTo must be page|margin|frame|inset, not {v}")))?,
                ),
            };
            Some(Some((start, increment, relative_to)))
        }
        Some(v) => return Err(bad(ID, format!("baselineGrid must be an object or null, not {v}"))),
    };
    // A frame without a custom grid starts from the document's.
    let doc_grid = {
        let g = &st.doc.settings.baseline_grid;
        let relative_to = match g.relative_to {
            designcraft_doc::GridRelative::TopOfPage => designcraft_doc::FrameGridRelative::TopOfPage,
            designcraft_doc::GridRelative::TopMargin => designcraft_doc::FrameGridRelative::TopMargin,
        };
        designcraft_doc::FrameBaselineGrid { start: g.start, increment: g.increment, relative_to }
    };
    let rule_color = match p.get("columnRuleColor") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if st.doc.swatch(c).is_some() => Some(c.clone()),
        Some(v) => return Err(bad(ID, format!("no swatch {v}"))),
    };
    let (before, revision) = (Arc::clone(&st.doc), st.revision);
    let find = s.find_context.take();
    let p = p.clone();
    let edited = s.edit(|d, _| {
        for id in &ids {
            let Some(tf) = d.item_mut(*id).and_then(Item::text_frame_mut) else { continue };
            let o = &mut tf.options;
            if let Some(v) = columns {
                o.columns = v;
            }
            if let Some(v) = gutter {
                o.gutter = v;
            }
            for (side, v) in o.inset.iter_mut().zip(inset.unwrap_or_default()) {
                if let Some(v) = v {
                    *side = v;
                }
            }
            if let Some(v) = vertical_justification {
                o.vertical_justification = v;
            }
            if let Some(v) = first_baseline {
                o.first_baseline = v;
            }
            if let Some(v) = auto_size {
                o.auto_size = v;
            }
            if let Some(v) = columns_kind {
                o.columns_kind = v;
            }
            if let Some(v) = reference {
                o.auto_size_ref = v;
            }
            o.vj_paragraph_spacing_limit = spacing_limit.unwrap_or(o.vj_paragraph_spacing_limit);
            if let Some(v) = use_min_height {
                o.auto_size_use_min_height = v;
            }
            if let Some(v) = min_height {
                o.auto_size_min_height = v;
            }
            if let Some(v) = use_min_width {
                o.auto_size_use_min_width = v;
            }
            if let Some(v) = min_width {
                o.auto_size_min_width = v;
            }
            if let Some(v) = no_line_breaks {
                o.auto_size_no_line_breaks = v;
            }
            if let Some(v) = ignore_wrap {
                o.ignore_wrap = v;
            }
            if let Some(v) = column_width {
                o.column_width = v;
            }
            if let Some(v) = first_baseline_min {
                o.first_baseline_min = v;
            }
            if let Some(v) = balance_columns {
                o.balance_columns = v;
            }
            if let Some(v) = column_rule {
                o.column_rule = v;
            }
            if let Some(w) = rule_weight {
                o.column_rule_weight = w;
            }
            if let Some(c) = &rule_color {
                o.column_rule_color = c.clone();
            }
            if let Some(t) = rule_tint {
                o.column_rule_tint = t as f32;
            }
            if let Some(v) = rule_offset {
                o.column_rule_offset = v;
            }
            if let Some(v) = rule_top {
                o.column_rule_top_inset = v;
            }
            if let Some(v) = rule_bottom {
                o.column_rule_bottom_inset = v;
            }
            apply_custom_frame_grid(o, custom_grid, doc_grid);
            // Fixed Width columns set the frame's width: n columns, the gutters between them and
            // the left and right insets.
            let fixed_width = o.columns_kind == designcraft_doc::ColumnsKind::FixedWidth && o.column_width > 0.0;
            let width = f64::from(o.columns.max(1)) * o.column_width + f64::from(o.columns.max(1) - 1) * o.gutter + o.inset[1] + o.inset[3];
            if fixed_width
                && ["columnsKind", "columnWidth", "columns", "gutter", "inset"].iter().any(|k| p.get(*k).is_some())
                && let Some(r) = d.item(*id).map(Item::inner_bounds)
                && ((r.width() - width).abs() >= 1e-9 || !width.is_finite())
            {
                let r = super::finite_rect("object.textFrameOptions", Rect::new(r.x0, r.y0, r.x0 + width, r.y1))?;
                crate::autosize::resize(d, *id, r);
            }
        }
        // Story direction belongs to the story: every frame of the thread turns.
        if let Some(v) = vertical {
            let stories: Vec<StoryId> = ids.iter().filter_map(|id| d.item(*id).and_then(Item::text_frame).map(|t| t.story)).collect();
            super::text::set_story_direction(d, &stories, v);
        }
        Ok(json!({"changed": ids.len()}))
    });
    let changed = match edited {
        Ok(v) => v,
        Err(e) => {
            s.find_context = find;
            return Err(e);
        }
    };
    // Options the frames already have: the document, its revision and the Find Next scope go back
    // to what they were, which leaves no undo step. Only the frames and their stories are compared.
    let st = s.doc_mut()?;
    let same = ids.iter().all(|id| {
        let (now, was) = (st.doc.item(*id), before.item(*id));
        now == was && now.and_then(Item::text_frame).is_none_or(|t| st.doc.story(t.story) == before.story(t.story))
    });
    if same {
        st.doc = before;
        st.revision = revision;
        s.find_context = find;
        return Ok(json!({"changed": 0}));
    }
    Ok(changed)
}

/// The frames Text Frame Options acts on from the Type tool: the frame that shows the caret, or
/// every frame that holds part of the selected text. Text past the last frame counts as the last
/// frame's.
fn text_selection_frames(s: &Session, t: &TextSel) -> Vec<ItemId> {
    let Ok(st) = s.doc() else { return Vec::new() };
    let Some(story) = st.doc.story(t.story) else { return Vec::new() };
    let last = story.frames.last().copied();
    let cs = s.cache.get(&st.doc, t.story, None);
    // In footnote text or a table cell, `anchor` and `focus` index that text: the frame the caret
    // is drawn in (the placed footnote, or the cell's first non-repeated occurrence), else the
    // frame that shows the footnote reference or the table's anchor character.
    if let Some(c) = t.cell {
        let (drawn, anchor) = match c.footnote_id() {
            Some(id) => (designcraft_compose::find_note(&cs, id).map(|(fi, _)| fi), story.note_anchor(id)),
            None => (
                designcraft_compose::find_cell(&cs, c.table, c.row, c.col).map(|(fi, ..)| fi),
                story.outer_table(c.table).and_then(|o| story.table_anchor(o)),
            ),
        };
        return drawn
            .or_else(|| anchor.and_then(|a| designcraft_compose::caret(&cs, a)).map(|(fi, ..)| fi))
            .and_then(|fi| cs.frames.get(fi))
            .map(|f| f.frame)
            .or_else(|| t.frame.filter(|f| story.frames.contains(f)))
            .or(last)
            .into_iter()
            .collect();
    }
    let r = t.range();
    // The frame the caret at the start is drawn in; the caret's stored frame only when no line
    // holds it.
    let caret_frame = || {
        designcraft_compose::caret(&cs, r.start)
            .and_then(|(fi, ..)| cs.frames.get(fi))
            .map(|f| f.frame)
            .or_else(|| t.frame.filter(|f| story.frames.contains(f) && cs.overset_at.is_none_or(|o| r.start < o)))
    };
    // A frame's range stops before the paragraph return that ends its last line; the return
    // belongs to that frame.
    let end_of = |f: &designcraft_compose::FrameText| f.range.end + usize::from(story.text.as_bytes().get(f.range.end) == Some(&b'\n'));
    let mut frames: Vec<ItemId> = if t.is_caret() {
        caret_frame().into_iter().collect()
    } else {
        cs.frames.iter().filter(|f| f.range.start < r.end && r.start < end_of(f)).map(|f| f.frame).collect()
    };
    // Selected text no frame holds goes with the line before it.
    if frames.is_empty() {
        frames.extend(caret_frame());
    }
    let overset = cs.overset_at.is_some_and(|o| r.end > o);
    if let Some(l) = last
        && (frames.is_empty() || overset)
        && !frames.contains(&l)
    {
        frames.push(l);
    }
    frames
}

/// `object.textFrameOptions` Inset Spacing: one number for every side, or [top, left, bottom,
/// right] with null for a side that keeps its value; each side 0 to 15552 pt.
fn frame_inset_param(p: &Value) -> Result<Option<[Option<f64>; 4]>> {
    const ID: &str = "object.textFrameOptions";
    let side = |v: &Value| match v.as_f64() {
        Some(x) if x.is_finite() && (0.0..=15552.0).contains(&x) => Ok(x),
        _ => Err(bad(ID, format!("inset must be a number of points from 0 to 15552, not {v}"))),
    };
    match p.get("inset") {
        None | Some(Value::Null) => Ok(None),
        Some(v @ Value::Number(_)) => Ok(Some([Some(side(v)?); 4])),
        Some(Value::Array(a)) if a.len() == 4 => {
            let mut sides = [None; 4];
            for (s, v) in sides.iter_mut().zip(a) {
                if !v.is_null() {
                    *s = Some(side(v)?);
                }
            }
            Ok(Some(sides))
        }
        Some(v) => Err(bad(ID, format!("inset must be a number or [top, left, bottom, right], not {v}"))),
    }
}

/// An `object.textFrameOptions` choice: absent or null leaves it, a name outside `names` is an error.
fn frame_choice_param<T: serde::de::DeserializeOwned>(p: &Value, key: &str, names: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            serde_json::from_value(v.clone()).map(Some).map_err(|_| bad("object.textFrameOptions", format!("{key} must be one of {names}, not {v}")))
        }
    }
}

/// An `object.stroke` choice: absent or null leaves it, a name outside `names` is an error.
fn stroke_choice_param<T: serde::de::DeserializeOwned>(p: &Value, key: &str, names: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| bad("object.stroke", format!("{key} must be one of {names}, not {v}"))),
    }
}

fn apply_custom_frame_grid(
    options: &mut TextFrameOptions,
    custom: Option<Option<(Option<f64>, Option<f64>, Option<designcraft_doc::FrameGridRelative>)>>,
    document_grid: designcraft_doc::FrameBaselineGrid,
) {
    match custom {
        Some(Some((start, increment, relative_to))) => {
            let mut grid = options.baseline_grid.unwrap_or(document_grid);
            grid.start = start.unwrap_or(grid.start);
            grid.increment = increment.unwrap_or(grid.increment);
            grid.relative_to = relative_to.unwrap_or(grid.relative_to);
            options.baseline_grid = Some(grid);
        }
        Some(None) => options.baseline_grid = None,
        None => {}
    }
}

fn gap_move(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "gap.move";
    let at = p
        .get("at")
        .and_then(Value::as_array)
        .and_then(|a| Some(Point::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?)))
        .ok_or_else(|| bad(ID, "missing at"))?;
    let sr = spread_param(p, ID)?;
    let gap = s.doc()?.doc.find_gap(sr, at).ok_or_else(|| bad(ID, "no gap there"))?;
    // `delta` along the gap's axis, or a drag (dx, dy) of which the axis part counts.
    let delta = p
        .get("delta")
        .and_then(Value::as_f64)
        .unwrap_or_else(|| p.get(if gap.vertical { "dx" } else { "dy" }).and_then(Value::as_f64).unwrap_or(0.0));
    s.edit(|d, _| {
        let mut n = 0;
        for (ids, is_before) in [(&gap.before, true), (&gap.after, false)] {
            for id in ids {
                let Some(it) = d.item_mut(*id) else { continue };
                let b = it.bounds();
                let mut to = b;
                match (gap.vertical, is_before) {
                    (true, true) => to.x1 = (b.x1 + delta).max(b.x0 + 1.0),
                    (true, false) => to.x0 = (b.x0 + delta).min(b.x1 - 1.0),
                    (false, true) => to.y1 = (b.y1 + delta).max(b.y0 + 1.0),
                    (false, false) => to.y0 = (b.y0 + delta).min(b.y1 - 1.0),
                }
                let m = Affine::translate((to.x0, to.y0))
                    * Affine::scale_non_uniform(to.width() / b.width().max(1e-9), to.height() / b.height().max(1e-9))
                    * Affine::translate((-b.x0, -b.y0));
                if matches!(it.content, Content::Group { .. }) {
                    it.xf = m * it.xf;
                } else {
                    let inner = it.xf.inverse() * m * it.xf;
                    bake(it, inner);
                    if to != b {
                        refit(it);
                    }
                }
                n += 1;
            }
        }
        Ok(json!({"axis": if gap.vertical { "x" } else { "y" }, "changed": n}))
    })
}

/// Clipping Path: trace the graphic (its alpha channel, or edges against a white background) and
/// give the frame that outline.
fn clipping_path(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.clippingPath";
    let ids = targets(s, p)?;
    let edges = match str_param(p, "type").unwrap_or("alpha") {
        "alpha" => false,
        "edges" => true,
        t => return Err(bad(ID, format!("unknown type `{t}` (alpha, edges)"))),
    };
    let threshold = p.get("threshold").and_then(Value::as_f64).unwrap_or(25.0).clamp(0.0, 255.0);
    let tol = p.get("tolerance").and_then(Value::as_f64).unwrap_or(2.0).max(0.1);
    // Trace each graphic (outside the edit: decoding is the slow part).
    let mut paths: Vec<(ItemId, designcraft_geom::PathData)> = Vec::new();
    {
        let d = &s.doc()?.doc;
        for id in &ids {
            let Some(it) = d.item(*id) else { continue };
            let Some(g) = it.graphic() else { continue };
            let Some(asset) = d.assets.get(&g.asset) else { continue };
            let Some(px) = asset.data.load().ok().and_then(|b| designcraft_render::decode_pixmap_page(&b, asset.page)) else { continue };
            // A placed PDF cropped to a box: trace that box, which graphic space spans.
            let px = match designcraft_render::shown_box(asset) {
                // A crop too big to trace is skipped, as a graphic that fails to decode is: tracing
                // the whole page instead would trace something else than the box.
                Some(frac) => match designcraft_render::crop_pixmap(&px, frac) {
                    Some(cropped) => cropped,
                    None => continue,
                },
                None => px,
            };
            let (pw, ph) = (px.width() as usize, px.height() as usize);
            // A grid of at most 400 cells on the long side.
            let step = (pw.max(ph) as f64 / 400.0).max(1.0);
            let (w, h) = (((pw as f64) / step).ceil() as usize, ((ph as f64) / step).ceil() as usize);
            let mask: Vec<bool> = (0..w * h)
                .map(|i| {
                    let (x, y) = (((i % w) as f64 * step) as u16, ((i / w) as f64 * step) as u16);
                    let c = px.sample(x.min(pw as u16 - 1), y.min(ph as u16 - 1));
                    if edges {
                        // Un-premultiply over white: anything darker than the threshold is inside.
                        let a = c.a as f64 / 255.0;
                        let lum = (0.299 * c.r as f64 + 0.587 * c.g as f64 + 0.114 * c.b as f64) + 255.0 * (1.0 - a);
                        lum < 255.0 - threshold
                    } else {
                        c.a as f64 > threshold
                    }
                })
                .collect();
            // The tolerance is in image pixels; the grid cells are `step` pixels.
            let rings = designcraft_geom::trace::trace(&mask, w, h, tol / step, 4.0);
            if rings.is_empty() {
                return Err(bad(ID, "nothing to trace (the image is empty at this threshold)"));
            }
            let (sx, sy) = (g.size.0 / w as f64, g.size.1 / h as f64);
            let subpaths = rings
                .into_iter()
                .map(|r| {
                    let pts: Vec<Point> = r.into_iter().map(|q| g.xf * Point::new(q.x * sx, q.y * sy)).collect();
                    designcraft_geom::path::SubPath::polyline(&pts, true)
                })
                .collect();
            paths.push((*id, designcraft_geom::PathData::new(subpaths)));
        }
    }
    if paths.is_empty() {
        return Err(bad(ID, "select a frame with a placed graphic"));
    }
    s.edit(|d, _| {
        let n = paths.len();
        for (id, path) in paths {
            if let Some(it) = d.item_mut(id) {
                it.path = path;
                it.shape = Shape::Path;
                it.corners = Default::default();
                if let Content::Graphic(g) = &mut it.content {
                    g.auto_fit = designcraft_doc::Fitting::None;
                }
            }
        }
        Ok(json!({"changed": n}))
    })
}

/// Clipping Path Options: report a graphic's clipping path, remove it, or change its options.
fn clipping_path_options(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.clippingPathOptions";
    let ids = targets(s, p)?;
    let remove = match str_param(p, "type") {
        None => false,
        Some("none") => true,
        Some(t) => return Err(bad(ID, format!("type `{t}` can't be set here (only `none`); object.clippingPath traces an outline"))),
    };
    let flag = |key: &str| p.get(key).map(|v| v.as_bool().ok_or_else(|| bad(ID, format!("{key} must be true or false")))).transpose();
    let (invert, inside) = (flag("invert")?, flag("includeInsideEdges")?);
    let graphics: Vec<ItemId> = {
        let d = &s.doc()?.doc;
        ids.into_iter().filter(|id| d.item(*id).and_then(Item::graphic).is_some()).collect()
    };
    if graphics.is_empty() {
        return Err(bad(ID, "select a frame with a placed graphic"));
    }
    if !remove && invert.is_none() && inside.is_none() {
        let d = &s.doc()?.doc;
        let items: Vec<Value> = graphics
            .iter()
            .filter_map(|id| d.item(*id).and_then(Item::graphic).map(|g| (id, g)))
            .map(|(id, g)| match &g.clip {
                None => json!({"id": id.0, "type": "none"}),
                Some(c) => json!({
                    "id": id.0,
                    "type": serde_json::to_value(c.kind).ok(),
                    "anchors": c.path.anchor_count(),
                    "invert": c.invert,
                    "includeInsideEdges": c.include_inside_edges,
                    "threshold": c.threshold,
                    "tolerance": c.tolerance,
                    "inset": c.inset,
                    "sourceName": c.source_name,
                }),
            })
            .collect();
        return Ok(json!({"items": items}));
    }
    s.edit(|d, _| {
        let mut n = 0;
        for id in &graphics {
            let Some(Content::Graphic(g)) = d.item_mut(*id).map(|it| &mut it.content) else { continue };
            if remove {
                n += usize::from(g.clip.take().is_some());
            } else if let Some(c) = &mut g.clip {
                let c = Arc::make_mut(c);
                c.invert = invert.unwrap_or(c.invert);
                c.include_inside_edges = inside.unwrap_or(c.include_inside_edges);
                n += 1;
            }
        }
        Ok(json!({"changed": n}))
    })
}

fn fitting_mode(s: &str) -> Option<designcraft_doc::Fitting> {
    use designcraft_doc::Fitting as F;
    Some(match s {
        "none" => F::None,
        "fillProportionally" => F::FillProportionally,
        "fitProportionally" => F::FitProportionally,
        "fitContentToFrame" => F::FitContentToFrame,
        "centerContent" => F::CenterContent,
        _ => return None,
    })
}

/// Frame Fitting Options: auto-fit, fitting, align from, crop amounts.
fn fitting_options(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.fittingOptions";
    let ids = targets(s, p)?;
    let fitting = match str_param(p, "fitting") {
        Some(f) => Some(fitting_mode(f).ok_or_else(|| bad(ID, format!("unknown fitting `{f}`")))?),
        None => None,
    };
    let auto = p.get("autoFit").and_then(Value::as_bool);
    let align = p.get("align").and_then(Value::as_u64).map(|v| v.min(8) as u8);
    let crop = match p.get("crop") {
        Some(Value::Array(a)) if a.len() == 4 => Some([0, 1, 2, 3].map(|i| a[i].as_f64().unwrap_or(0.0))),
        Some(Value::Number(n)) => Some([n.as_f64().unwrap_or(0.0); 4]),
        Some(v) => return Err(bad(ID, format!("bad `crop`: {v} (n or [t, l, b, r])"))),
        None => None,
    };
    s.edit(|d, _| {
        let mut n = 0;
        for id in &ids {
            let Some(it) = d.item_mut(*id) else { continue };
            let r = it.inner_bounds();
            let Content::Graphic(g) = &mut it.content else { continue };
            if let Some(a) = align {
                g.fit_align = a;
            }
            if let Some(c) = crop {
                g.crop = c;
            }
            let mode = fitting.unwrap_or(g.auto_fit);
            if let Some(a) = auto {
                g.auto_fit = if a {
                    if mode == designcraft_doc::Fitting::None { designcraft_doc::Fitting::FillProportionally } else { mode }
                } else {
                    designcraft_doc::Fitting::None
                };
            } else if fitting.is_some() && g.auto_fit != designcraft_doc::Fitting::None {
                g.auto_fit = mode;
            }
            // Turning Auto-Fit off alone leaves the picture where the user put it.
            let turn_off_only = auto == Some(false) && fitting.is_none() && align.is_none() && crop.is_none();
            if !turn_off_only && let Some(xf) = g.fitted(r, mode) {
                g.xf = xf;
            }
            n += 1;
        }
        Ok(json!({"changed": n}))
    })
}

/// Clear Frame Fitting Options: auto-fit off, no crop, the centre reference point. The content
/// stays where it is, as in InDesign.
fn clear_fitting_options(s: &mut Session, p: &Value) -> Result<Value> {
    // Locked frames (or frames on a locked layer) keep their options, as with Fit; frames whose
    // options are already clear are left out; with nothing to change, no edit (and no empty undo
    // step).
    let doc = &s.doc()?.doc;
    let set = |g: &designcraft_doc::Graphic| g.auto_fit != designcraft_doc::Fitting::None || g.crop != [0.0; 4] || g.fit_align != 4;
    let ids: Vec<ItemId> = targets(s, p)?
        .into_iter()
        .filter(|id| doc.item(*id).is_some_and(|it| unlocked(doc, it) && matches!(&it.content, Content::Graphic(g) if set(g))))
        .collect();
    if ids.is_empty() {
        return Ok(json!({"changed": 0}));
    }
    s.edit(|d, _| {
        let mut n = 0;
        for id in &ids {
            let Some(it) = d.item_mut(*id) else { continue };
            let Content::Graphic(g) = &mut it.content else { continue };
            g.auto_fit = designcraft_doc::Fitting::None;
            g.crop = [0.0; 4];
            g.fit_align = 4;
            n += 1;
        }
        Ok(json!({"changed": n}))
    })
}

fn fit_ref_param(p: &Value) -> Result<Option<usize>> {
    let Some(v) = p.get("ref").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let Some(r) = v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|&n| n <= 8) else {
        return Err(bad("object.fit", "ref must be an integer from 0 to 8"));
    };
    Ok(Some(r))
}

fn fit_enabled(s: &Session) -> std::result::Result<(), String> {
    if s.active().and_then(|st| st.selection.anchored).is_some_and(|anchor| super::anchored::fit_available(s, anchor)) {
        return Ok(());
    }
    has_selection(s)
}

fn fit(s: &mut Session, p: &Value) -> Result<Value> {
    let ref_pt = fit_ref_param(p)?;
    let (height, width) = match str_param(p, "axis").unwrap_or("both") {
        "height" => (true, false),
        "width" => (false, true),
        "both" => (true, true),
        other => return Err(bad("object.fit", format!("unknown axis `{other}`"))),
    };
    let mode = str_param(p, "mode").unwrap_or("fitProportionally").to_string();
    if p.get("ids").is_none_or(Value::is_null)
        && p.get("id").is_none_or(Value::is_null)
        && let Some(anchor) = s.doc()?.selection.anchored
    {
        if mode != "fitProportionally" {
            return Err(bad("object.fit", "anchored images support Fit Content Proportionally"));
        }
        return super::anchored::fit_graphic(s, anchor);
    }
    let doc = &s.doc()?.doc;
    let ids: Vec<_> =
        targets(s, p)?.into_iter().filter(|id| doc.item(*id).is_some_and(|it| !it.locked && doc.layer(it.layer).is_none_or(|l| !l.locked))).collect();
    // Text frames: Fit Frame to Content fits the frame to its composed text.
    let mut text_fits = Vec::new();
    if mode == "fitFrameToContent" {
        let d = s.doc()?.doc.clone();
        for id in &ids {
            if let Some(r) = fitted_text_frame(&d, *id, height, width, ref_pt)? {
                text_fits.push((*id, r));
            }
        }
    }
    s.edit(|d, _| {
        for (id, r) in &text_fits {
            if let Some(it) = d.item_mut(*id) {
                it.path = shapes::rectangle(*r);
            }
        }
        for id in &ids {
            let Some(it) = d.item_mut(*id) else { continue };
            let r = it.inner_bounds();
            let Content::Graphic(g) = &mut it.content else { continue };
            let (nw, nh) = g.size;
            let cur = g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, nw, nh));
            if mode == "fitFrameToContent" {
                it.path = shapes::rectangle(Rect::new(
                    if width { cur.x0 } else { r.x0 },
                    if height { cur.y0 } else { r.y0 },
                    if width { cur.x1 } else { r.x1 },
                    if height { cur.y1 } else { r.y1 },
                ));
                continue;
            }
            let m = fitting_mode(&mode)
                .filter(|m| *m != designcraft_doc::Fitting::None)
                .ok_or_else(|| bad("object.fit", format!("unknown mode `{mode}`")))?;
            if let Some(xf) = g.fitted(r, m) {
                g.xf = xf;
            }
        }
        ok()
    })
}

#[derive(Clone, Copy, PartialEq)]
enum FitSide {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy)]
struct FitAnchors {
    x: FitSide,
    y: FitSide,
}

fn fit_text_anchors(tf: &TextFrame, ref_pt: Option<usize>) -> FitAnchors {
    if let Some(r) = ref_pt {
        let side = |k: usize| match k {
            0 => FitSide::Start,
            1 => FitSide::Center,
            _ => FitSide::End,
        };
        return FitAnchors { x: side(r % 3), y: side(r / 3) };
    }
    let y = match tf.options.vertical_justification {
        designcraft_doc::VerticalJustification::Bottom => FitSide::End,
        designcraft_doc::VerticalJustification::Center => FitSide::Center,
        designcraft_doc::VerticalJustification::Top | designcraft_doc::VerticalJustification::Justify => FitSide::Start,
    };
    FitAnchors { x: FitSide::Start, y }
}

/// The side a width fit without a reference point keeps fixed: the side every line is set
/// against, so centred or right-aligned text stays where it is and the frame closes in around it
/// from both sides or from the left. Mixed or left-aligned text keeps the left edge, and so does a
/// line the compositor set from the left edge of its measure because it doesn't fit there.
fn aligned_side(d: &Document, story: &designcraft_doc::Story, lines: &[designcraft_compose::Line]) -> FitSide {
    use designcraft_doc::Align;
    let side = |l: &designcraft_compose::Line| {
        let Some(pf) = story.paras.get(l.para).filter(|_| !l.pinned_to_start) else { return FitSide::Start };
        match d.styles.resolve_para(pf).0.align {
            Align::Center => FitSide::Center,
            Align::CenterJustified if l.last_in_para => FitSide::Center,
            Align::Right => FitSide::End,
            Align::RightJustified if l.last_in_para => FitSide::End,
            _ => FitSide::Start,
        }
    };
    let mut sides = lines.iter().map(side);
    let first = sides.next().unwrap_or(FitSide::Start);
    if sides.all(|s| s == first) { first } else { FitSide::Start }
}

fn anchored_span(start: f64, end: f64, size: f64, side: FitSide) -> (f64, f64) {
    match side {
        FitSide::Start => (start, start + size),
        FitSide::Center => {
            let mid = (start + end) * 0.5;
            let half = size * 0.5;
            (mid - half, mid + half)
        }
        FitSide::End => (end - size, end),
    }
}

fn rect_with_width(cur: Rect, width: f64, side: FitSide) -> Rect {
    let (x0, x1) = anchored_span(cur.x0, cur.x1, width, side);
    Rect::new(x0, cur.y0, x1, cur.y1)
}

fn rect_with_height(cur: Rect, height: f64, side: FitSide) -> Rect {
    let (y0, y1) = anchored_span(cur.y0, cur.y1, height, side);
    Rect::new(cur.x0, y0, cur.x1, y1)
}

fn line_h_indents(d: &Document, story: &designcraft_doc::Story, para_idx: usize, first_in_para: bool) -> (f64, f64) {
    let (l, r) = line_h_indents_raw(d, story, para_idx, first_in_para);
    (l.max(0.0), r.max(0.0))
}

/// The line's left and right indents as composed, a negative one (a hanging first line) included.
fn line_h_indents_raw(d: &Document, story: &designcraft_doc::Story, para_idx: usize, first_in_para: bool) -> (f64, f64) {
    let Some(pf) = story.paras.get(para_idx) else {
        return (0.0, 0.0);
    };
    let (pp, _) = d.styles.resolve_para(pf);
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let left = finite(pp.left_indent);
    let right = finite(pp.right_indent);
    let first = if first_in_para { finite(pp.first_line_indent) } else { 0.0 };
    if pp.direction == designcraft_doc::TextDirection::RightToLeft { (left, finite(right + first)) } else { (finite(left + first), right) }
}

/// Whether the paragraph's alignment centres this line.
fn line_is_centred(d: &Document, story: &designcraft_doc::Story, l: &designcraft_compose::Line) -> bool {
    use designcraft_doc::Align;
    let Some(pf) = story.paras.get(l.para) else { return false };
    let (pp, _) = d.styles.resolve_para(pf);
    pp.align == Align::Center || pp.align == Align::CenterJustified && l.last_in_para
}

/// How far an overfull centred line hangs out left of its measure (the slot within the indents
/// `ind_l` and `ind_r`): as far as it hangs out on the right. Zero for any other line, also one
/// whose glyphs sit left of the slot for another reason (a negative first-line indent, optical
/// margin alignment) and one set from the start of its measure.
fn centred_overhang(d: &Document, story: &designcraft_doc::Story, l: &designcraft_compose::Line, ind_l: f64, ind_r: f64) -> f64 {
    if l.pinned_to_start || !line_is_centred(d, story, l) {
        return 0.0;
    }
    let left = l.x0 + ind_l - l.glyphs.iter().filter(|g| g.visible).map(|g| g.x - g.dx).fold(f64::INFINITY, f64::min);
    let right = l.end_x - (l.x1 - ind_r);
    let over = left.min(right);
    if over.is_finite() { over.max(0.0) } else { 0.0 }
}

/// The inner rectangle that fits text frame `id` to its text (Fit Frame to Content): the smallest
/// fitting height and column width (`width`, one column only), including insets, keeping `ref_pt`
/// (or, when omitted, the edges implied by vertical justification and the text's alignment) fixed. Overset text
/// grows the frame first. None for frames that aren't horizontal text frames, have no text, or are
/// threaded on to another frame, and for auto-size frames, which already fit their text around
/// their reference point.
fn fitted_text_frame(d: &Document, id: ItemId, height: bool, width: bool, ref_pt: Option<usize>) -> Result<Option<Rect>> {
    let Some(it) = d.item(id) else { return Ok(None) };
    let Some(tf) = it.text_frame() else { return Ok(None) };
    if tf.options.auto_size != designcraft_doc::AutoSize::Off {
        return Ok(None);
    }
    if d.frame_vertical(it) || tf.options.path.is_some() {
        return Ok(None);
    }
    let Some(story) = d.story(tf.story) else { return Ok(None) };
    // The last frame of its thread only: an earlier frame's text runs on.
    if story.frames.last() != Some(&id) {
        return Ok(None);
    }
    let r = it.inner_bounds();
    if !(r.width().is_finite() && r.height().is_finite() && r.width() > 0.0 && r.height() > 0.0) {
        return Err(bad("object.fit", "text frame bounds must be finite and nonempty"));
    }
    // Composition reserves `stroke_inside()` inside every edge before applying the frame's text
    // insets (`Item::text_area()`). Include the same allowance so stroked frames do not overset.
    let stroke_in = it.stroke_inside();
    let edge_inset = |v: f64| {
        let total = if v.is_finite() { v + stroke_in } else { stroke_in };
        if total.is_finite() { total } else { 0.0 }
    };
    let inset_l = edge_inset(tf.options.inset[1]);
    let inset_b = edge_inset(tf.options.inset[2]);
    let inset_r = edge_inset(tf.options.inset[3]);
    let anchors = fit_text_anchors(tf, ref_pt);
    // Bottom and Justify keep the last line's descenders inside the frame, so the fitted frame
    // reaches down to them where the bottom inset doesn't, and the text stays where it was set.
    let descenders_inside =
        matches!(tf.options.vertical_justification, designcraft_doc::VerticalJustification::Bottom | designcraft_doc::VerticalJustification::Justify);
    // Keep trial layouts out of the session cache. Search with the actual columns and frame
    // options: measuring a very tall frame collapses columns and includes vertical alignment's
    // extra space. A fitting trial must compose all the text, regardless of its justification.
    let cache = designcraft_compose::Cache::new();
    let mut trial = d.clone();
    let mut compose = |rect| {
        if let Some(it) = trial.item_mut(id) {
            it.path = shapes::rectangle(rect);
        }
        cache.get(&trial, tf.story, None)
    };
    let initial = compose(r);
    if initial.frame(id).is_none_or(|ft| ft.lines.is_empty()) && !initial.is_overset() {
        return Ok(None);
    }
    let mut out = r;
    // First fit the height at the existing width, then measure the complete text's width.
    // Recheck height after fitting width, since a small width change can change a line break.
    if height {
        out = fit_text_height(out, id, (inset_b, descenders_inside.then_some(stroke_in)), anchors.y, &mut compose)?;
    }
    if width && tf.options.columns <= 1 {
        let cs = compose(out);
        if let Some(ft) = cs.frame(id) {
            let side_x = if ref_pt.is_some() { anchors.x } else { aligned_side(d, story, &ft.lines) };
            let measure_start = !matches!(side_x, FitSide::Start);
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for l in &ft.lines {
                // Tables ignore first_line_indent in composition even when their first fragment is
                // marked first_in_para; applying it here would inflate RTL table widths.
                let first_in_para = l.first_in_para && story.para_table(l.para).is_none();
                let (ind_l, ind_r) = line_h_indents(d, story, l.para, first_in_para);
                // A centred line sits in its slot, which a negative indent moves off the frame's
                // centre by half the indent. Measuring the indent as if it were as positive keeps
                // the frame wide enough for the line to stay inside it, in place. An explicit centre
                // reference point keeps the frame's centre whatever the alignment, so a line that
                // isn't centred measures the indents as set.
                let (span_l, span_r) = if side_x == FitSide::Center && (ref_pt.is_none() || line_is_centred(d, story, l)) {
                    let (raw_l, raw_r) = line_h_indents_raw(d, story, l.para, first_in_para);
                    (raw_l.abs(), raw_r.abs())
                } else {
                    (ind_l, ind_r)
                };
                if l.end_x.is_finite() {
                    // Measured from the frame's own edge, an overfull centred line counts what it
                    // hangs out on the left too.
                    let overhang = if measure_start { 0.0 } else { centred_overhang(d, story, l, ind_l, ind_r) };
                    hi = hi.max(l.end_x + span_r + overhang);
                }
                if measure_start {
                    for g in l.glyphs.iter().filter(|g| g.visible || (g.rendered_char == '\t' && g.adv > 0.0)) {
                        let pen = g.x - g.dx;
                        if pen.is_finite() && g.adv.is_finite() {
                            let edge = pen.min(pen + g.adv);
                            if edge.is_finite() {
                                lo = lo.min(edge - span_l);
                            }
                        }
                    }
                }
            }
            for t in &ft.tables {
                let (ind_l, ind_r) = ft.lines.get(t.line).map_or((0.0, 0.0), |l| line_h_indents(d, story, l.para, false));
                if measure_start && t.rect.x0.is_finite() {
                    lo = lo.min(t.rect.x0 - ind_l);
                }
                if t.rect.x1.is_finite() {
                    hi = hi.max(t.rect.x1 + ind_r);
                }
            }
            // Left-anchored, the frame keeps its left edge, so the span starts there.
            let start = if measure_start && lo.is_finite() { lo - inset_l } else { out.x0 };
            if hi.is_finite() && start.is_finite() {
                let span_w = (hi - start + inset_r + 0.001).max(1.0);
                if span_w.is_finite() {
                    out = rect_with_width(out, span_w, side_x);
                }
            }
        }
        if height {
            out = fit_text_height(out, id, (inset_b, descenders_inside.then_some(stroke_in)), anchors.y, &mut compose)?;
        }
    }
    super::finite_rect("object.fit", out).map(Some)
}

fn fit_text_height(
    rect: Rect,
    id: ItemId,
    (inset_bottom, descenders_inside): (f64, Option<f64>),
    anchor_y: FitSide,
    compose: &mut impl FnMut(Rect) -> Arc<designcraft_compose::ComposedStory>,
) -> Result<Rect> {
    let mut low = 1.0;
    let limit = 20_000.0;
    // A frame is too small when the text is overset or, with the last line's descenders kept
    // inside the frame (`descenders_inside`, holding the stroke's width), when they reach past it.
    let mut too_small = |r: Rect| {
        let cs = compose(r);
        cs.is_overset()
            || descenders_inside.is_some_and(|stroke| {
                cs.frame(id).is_some_and(|ft| {
                    let last = ft.lines.iter().map(|l| l.baseline).reduce(f64::max);
                    let ink = last.map(|b| ft.lines.iter().filter(|l| l.baseline >= b - 1e-6).map(|l| b + l.descent.max(0.0)).fold(b, f64::max));
                    ink.is_some_and(|ink| ink + stroke > r.y1 + 1e-6)
                })
            })
    };
    let mut high = rect.height().clamp(1.0, limit);
    let mut cur = rect_with_height(rect, high, anchor_y);
    while too_small(cur) {
        if high >= limit {
            return Err(bad("object.fit", "text does not fit within the 20,000 pt fitting limit"));
        }
        low = high;
        high = (high * 2.0).min(limit);
        cur = rect_with_height(rect, high, anchor_y);
    }
    // Bounded search, always retaining a verified fitting upper bound.
    for _ in 0..32 {
        if high - low < 0.001 {
            break;
        }
        let mid = low + (high - low) / 2.0;
        let candidate = rect_with_height(rect, mid, anchor_y);
        if too_small(candidate) {
            low = mid;
        } else {
            high = mid;
        }
    }
    cur = rect_with_height(rect, high, anchor_y);
    // A line is set when its baseline is within 0.01 pt of the bottom, so the search stops just
    // short of the lowest baseline. Growing height along `anchor_y` by that residual keeps the
    // pinned edge in place while making the frame fit exactly, even when scaled up.
    let cs = compose(cur);
    let lowest = cs.frame(id).and_then(|ft| ft.lines.iter().map(|l| l.baseline).reduce(f64::max));
    if let Some(extra) = lowest.map(|b| b + inset_bottom - cur.y1).filter(|e| e.is_finite() && *e > 0.0 && *e <= 0.02) {
        cur = rect_with_height(rect, high + extra, anchor_y);
    }
    Ok(cur)
}

pub(crate) trait RemoveKeep {
    fn remove_item_keep_story(&mut self, id: ItemId) -> Result<Item>;
}

/// Detach an item without touching story threads (moving between spreads, grouping).
impl RemoveKeep for Document {
    fn remove_item_keep_story(&mut self, id: ItemId) -> Result<Item> {
        let loc = self.find(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        if loc.path.len() != 1 {
            return Err(bad("object", "nested items can't be detached"));
        }
        let sp = self.spread_mut(loc.spread).ok_or(designcraft_doc::DocError::NoItem(id))?;
        Ok(Arc::unwrap_or_clone(sp.items.remove(loc.path[0])))
    }
}

#[derive(Clone, Copy)]
enum AlignEdge {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

/// Whether `ids` names both a container (group or frame) and an object nested inside it.
fn has_ancestor_and_descendant(d: &Document, ids: &[ItemId]) -> bool {
    let locs: Vec<_> = ids.iter().filter_map(|i| d.find(*i)).collect();
    locs.iter().any(|a| locs.iter().any(|b| a.spread == b.spread && a.path.len() < b.path.len() && b.path.starts_with(&a.path)))
}

/// Bounds of each target item (spread space) and the alignment reference rect.
fn align_reference(d: &Document, ids: &[ItemId], to: &str, key: Option<ItemId>) -> Option<Rect> {
    let bounds: Vec<Rect> = ids.iter().filter_map(|i| distribution_bounds(d, *i)).collect();
    let union = bounds.iter().copied().reduce(|a, b| a.union(b))?;
    let first = ids.first().and_then(|i| d.find(*i))?;
    let sp = d.spread(first.spread)?;
    let page = sp.page_at_x(union.center().x).and_then(|pi| sp.pages.get(pi));
    Some(match to {
        "keyObject" => key.and_then(|k| distribution_bounds(d, k)).unwrap_or(union),
        "margins" => page.map(|p| p.margin_rect()).unwrap_or(union),
        "page" => page.map(|p| p.bounds()).unwrap_or(union),
        "spread" => sp.bounds(),
        _ => union,
    })
}

fn align(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.align";
    let mut ids = targets(s, p)?;
    let mut seen = HashSet::new();
    ids.retain(|i| seen.insert(*i));
    let edge = match str_param(p, "edge").unwrap_or("left") {
        "left" => AlignEdge::Left,
        "hcenter" => AlignEdge::HCenter,
        "right" => AlignEdge::Right,
        "top" => AlignEdge::Top,
        "vcenter" => AlignEdge::VCenter,
        "bottom" => AlignEdge::Bottom,
        other => return Err(bad(ID, format!("unknown edge `{other}`"))),
    };
    // A key object counts only while it is one of several items aligned. With one, InDesign's
    // Align To switches to Key Object, so it is also the default target.
    let key = s.doc()?.selection.key.filter(|k| ids.len() > 1 && ids.contains(k));
    let to = str_param(p, "to").map(str::to_string).unwrap_or_else(|| {
        if key.is_some() {
            "keyObject".into()
        } else if ids.len() > 1 {
            "selection".into()
        } else {
            "page".into()
        }
    });
    let fixed_key = key.filter(|_| to == "keyObject");
    let d = &s.doc()?.doc;
    if has_ancestor_and_descendant(d, &ids) {
        return Err(bad(ID, "a group and an object inside it can't be aligned together"));
    }
    if ids.iter().any(|id| Some(*id) != fixed_key && item_unlocked(d, *id) && super::flex::parent_container(d, *id).is_some()) {
        return Err(bad(ID, "objects in a Flex Layout are positioned by their container; edit the Flex Layout settings instead"));
    }
    let r = align_reference(d, &ids, &to, key).ok_or_else(|| bad(ID, "nothing to align"))?;
    let mut moves = Vec::new();
    for id in &ids {
        if Some(*id) == fixed_key {
            continue;
        }
        let Some(loc) = d.find(*id) else { continue };
        if is_locked_at(d, &loc) {
            continue;
        }
        let Some(b) = distribution_bounds(d, *id) else { continue };
        let delta = match edge {
            AlignEdge::Left => Vec2::new(r.x0 - b.x0, 0.0),
            AlignEdge::HCenter => Vec2::new(r.center().x - b.center().x, 0.0),
            AlignEdge::Right => Vec2::new(r.x1 - b.x1, 0.0),
            AlignEdge::Top => Vec2::new(0.0, r.y0 - b.y0),
            AlignEdge::VCenter => Vec2::new(0.0, r.center().y - b.center().y),
            AlignEdge::Bottom => Vec2::new(0.0, r.y1 - b.y1),
        };
        if delta.hypot() < 1e-9 {
            continue;
        }
        let parent = d.parent_xf(&loc);
        let Some(local) = linear_inverse(parent, delta) else {
            return Err(bad(ID, "an object in a group scaled to nothing can't be moved"));
        };
        moves.push((*id, local));
    }
    if moves.is_empty() {
        return ok();
    }
    s.edit(|d, _| {
        for (id, delta) in &moves {
            if let Some(it) = d.item_mut(*id) {
                it.xf = Affine::translate(*delta) * it.xf;
            }
        }
        ok()
    })
}

/// An effect's `mode` parameter: a blend mode by name ("multiply", "screen", or as saved).
/// An effect's `mode`: `None` when omitted or null, an error when it names no blend mode.
fn blend_param(p: &Value, cmd: &str) -> Result<Option<BlendMode>> {
    match p.get("mode") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .and_then(BlendMode::parse)
            .or_else(|| serde_json::from_value(v.clone()).ok())
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("unknown blend mode {v}"))),
    }
}

fn distribute(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.distribute";
    let mut ids = targets(s, p)?;
    // An object listed twice is placed once.
    let mut seen = std::collections::HashSet::new();
    ids.retain(|i| seen.insert(*i));
    // `spacing` is a number of points for both modes; anything else is an error, not "even".
    let spacing = match p.get("spacing") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(ID, "spacing must be a finite number"))?),
    };
    let (horizontal, how) = match p.get("edge") {
        None | Some(Value::Null) => {
            let horizontal = str_param(p, "axis") != Some("vertical");
            let gaps = str_param(p, "by") == Some("spacing") || spacing.is_some();
            (horizontal, if gaps { Spread::Gaps } else { Spread::Lines(0.5) })
        }
        Some(Value::String(edge)) => match edge.as_str() {
            "left" => (true, Spread::Lines(0.0)),
            "hcenter" => (true, Spread::Lines(0.5)),
            "right" => (true, Spread::Lines(1.0)),
            "top" => (false, Spread::Lines(0.0)),
            "vcenter" => (false, Spread::Lines(0.5)),
            "bottom" => (false, Spread::Lines(1.0)),
            other => return Err(bad(ID, format!("unknown edge `{other}`"))),
        },
        Some(v) => return Err(bad(ID, format!("edge must be left, hcenter, right, top, vcenter or bottom, not {v}"))),
    };
    // As with align: a key object among several objects is the default target.
    let key = s.doc()?.selection.key.filter(|k| ids.len() > 1 && ids.contains(k));
    let to = match p.get("to") {
        None | Some(Value::Null) if key.is_some() => "keyObject",
        None | Some(Value::Null) => "selection",
        Some(Value::String(to)) => match to.as_str() {
            to @ ("selection" | "keyObject" | "margins" | "page" | "spread") => to,
            other => return Err(bad(ID, format!("unknown target `{other}`"))),
        },
        Some(v) => return Err(bad(ID, format!("to must be selection, keyObject, margins, page or spread, not {v}"))),
    };
    let d = &s.doc()?.doc;
    if let Some(missing) = ids.iter().find(|i| d.find(**i).is_none()) {
        return Err(bad(ID, format!("no object {}", missing.0)));
    }
    // Margins, page or spread: without a spacing, the objects fill that range.
    let across = matches!(to, "margins" | "page" | "spread") && spacing.is_none();
    if ids.len() < 2 || (ids.len() < 3 && spacing.is_none() && !across) {
        return Err(bad(ID, "select at least three objects, or two with a spacing or a margins, page or spread target"));
    }
    let range = if across {
        let r = distribution_area(d, &ids, to)
            .ok_or_else(|| bad(ID, "the objects must be on one spread to distribute across its margins, page or spread"))?;
        Some(if horizontal { (r.x0, r.x1) } else { (r.y0, r.y1) })
    } else {
        None
    };
    // A group moves its members with it, so a group and one of its members can't both be placed.
    if has_ancestor_and_descendant(d, &ids) {
        return Err(bad(ID, "a group and an object inside it can't be distributed together"));
    }
    let fixed_key = key.filter(|_| to == "keyObject" && spacing.is_some());
    if ids.iter().any(|id| Some(*id) != fixed_key && item_unlocked(d, *id) && super::flex::parent_container(d, *id).is_some()) {
        return Err(bad(ID, "objects in a Flex Layout are positioned by their container; edit the Flex Layout settings instead"));
    }
    let mut items: Vec<(ItemId, Span)> = ids
        .iter()
        .filter_map(|i| distribution_bounds(d, *i).map(|r| (*i, if horizontal { Span { lo: r.x0, hi: r.x1 } } else { Span { lo: r.y0, hi: r.y1 } })))
        .collect();
    let order = |sp: &Span| match how {
        Spread::Lines(at) => sp.line(at),
        Spread::Gaps => sp.lo,
    };
    items.sort_by(|a, b| order(&a.1).total_cmp(&order(&b.1)));
    // With a spacing and Align to Key Object, the key object stays where it is.
    let anchor = fixed_key.and_then(|k| items.iter().position(|(id, _)| *id == k));
    let spans: Vec<Span> = items.iter().map(|(_, sp)| *sp).collect();
    let deltas = plan_distribution(&spans, how, spacing, range, anchor);
    let moves: Vec<(ItemId, f64)> = items.iter().map(|(id, _)| *id).zip(deltas).collect();
    // Locked objects count in the spacing but stay where they are, as with align, so a locked object between the
    // outermost ones keeps its place and the gaps around it are uneven. Across a range or around the key object a
    // locked object that would have to move is refused instead.
    if (range.is_some() || anchor.is_some()) && moves.iter().any(|(id, delta)| delta.abs() > 1e-9 && path_editable(d, *id, ID).is_err()) {
        return Err(bad(ID, "a locked object would have to move: unlock it, or distribute within the selection"));
    }
    move_along(s, &moves, horizontal)
}

/// An object's extent along the distribution axis.
#[derive(Clone, Copy, Debug)]
struct Span {
    lo: f64,
    hi: f64,
}

impl Span {
    /// The line `at` of the way across: 0 the leading edge, 0.5 the centre, 1 the trailing edge.
    fn line(&self, at: f64) -> f64 {
        self.lo + (self.hi - self.lo) * at
    }
}

/// What Distribute spaces evenly: a line of each object (Distribute Objects) or the gaps between
/// them (Distribute Spacing).
#[derive(Clone, Copy, Debug)]
enum Spread {
    Lines(f64),
    Gaps,
}

/// The displacement of each of `spans`, which are in order along the axis.
/// - With `spacing`, the lines (or gaps) are that far apart, measured from the `anchor` span,
///   which stays put, or else from the first.
/// - Without one, they are even: across `range`, where the first span's leading edge and the last
///   one's trailing edge land on its ends, or else between the first and last spans, which stay.
fn plan_distribution(spans: &[Span], how: Spread, spacing: Option<f64>, range: Option<(f64, f64)>, anchor: Option<usize>) -> Vec<f64> {
    let (Some(first), Some(last)) = (spans.first(), spans.last()) else { return Vec::new() };
    let steps = (spans.len() - 1).max(1) as f64;
    let (lo, hi) = range.unwrap_or((first.lo, last.hi));
    let mut deltas: Vec<f64> = match how {
        Spread::Lines(at) => {
            let (a, b) = (first.line(at) + lo - first.lo, last.line(at) + hi - last.hi);
            let step = spacing.unwrap_or((b - a) / steps);
            spans.iter().enumerate().map(|(k, sp)| a + step * k as f64 - sp.line(at)).collect()
        }
        Spread::Gaps => {
            let total: f64 = spans.iter().map(|sp| sp.hi - sp.lo).sum();
            let gap = spacing.unwrap_or((hi - lo - total) / steps);
            let mut at = lo;
            spans
                .iter()
                .map(|sp| {
                    let delta = at - sp.lo;
                    at += sp.hi - sp.lo + gap;
                    delta
                })
                .collect()
        }
    };
    if let Some(fixed) = anchor.and_then(|k| deltas.get(k).copied()) {
        for d in &mut deltas {
            *d -= fixed;
        }
    }
    deltas
}

/// The margins, page or spread (`to`) under the objects as they sit on the spread, through any groups they are in.
/// `None` when the objects are on more than one spread: there is no one area to share.
fn distribution_area(d: &Document, ids: &[ItemId], to: &str) -> Option<Rect> {
    let union = ids.iter().filter_map(|i| distribution_bounds(d, *i)).reduce(|a, b| a.union(b))?;
    let spread = d.find(*ids.first()?)?.spread;
    if ids.iter().any(|i| d.find(*i).is_some_and(|l| l.spread != spread)) {
        return None;
    }
    let sp = d.spread(spread)?;
    let page = sp.page_at_x(union.center().x).and_then(|pi| sp.pages.get(pi));
    match to {
        "margins" => page.map(|p| p.margin_rect()),
        "page" => page.map(|p| p.bounds()),
        _ => Some(sp.bounds()),
    }
}

/// Selected children are measured in spread space, including their container transforms.
fn distribution_bounds(d: &Document, id: ItemId) -> Option<Rect> {
    let location = d.find(id)?;
    Some(d.item_at(&location)?.bounds_under(d.parent_xf(&location)).unwrap_or(Rect::ZERO))
}

/// Validate all displacements before editing. Locked objects remain references but never move;
/// a selection with no editable displacement must not dirty the document or add an undo step.
fn move_along(s: &mut Session, moves: &[(ItemId, f64)], horizontal: bool) -> Result<Value> {
    if moves.iter().any(|(_, delta)| !delta.is_finite()) {
        return Err(bad("object.distribute", "the spacing puts objects out of range"));
    }
    let document = &s.doc()?.doc;
    let moves: Vec<_> = moves
        .iter()
        .filter_map(|(id, delta)| {
            // Rounding leaves tiny moves when the objects are already distributed: no edit for those.
            if delta.abs() < 1e-9 || path_editable(document, *id, "object.distribute").is_err() {
                return None;
            }
            let location = document.find(*id)?;
            let delta = if horizontal { Vec2::new(*delta, 0.0) } else { Vec2::new(0.0, *delta) };
            let parent = document.parent_xf(&location);
            let Some(local) = linear_inverse(parent, delta) else {
                return Some(Err(bad("object.distribute", "an object in a group scaled to nothing can't be moved")));
            };
            Some(Ok((*id, local)))
        })
        .collect::<Result<Vec<_>>>()?;
    if moves.is_empty() {
        return ok();
    }
    s.edit(|d, _| {
        for (id, delta) in &moves {
            if let Some(it) = d.item_mut(*id) {
                it.xf = Affine::translate(*delta) * it.xf;
            }
        }
        ok()
    })
}

pub(super) fn anchor_from(v: &Value) -> Option<designcraft_geom::Anchor> {
    let pt = |k: &str| -> Option<Point> {
        let a = v.get(k)?.as_array()?;
        Some(Point::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?))
    };
    let p = pt("p")?;
    let h_in = pt("in").unwrap_or(p);
    let h_out = pt("out").unwrap_or(p);
    let smooth = (h_in - p).hypot() > 1e-9 || (h_out - p).hypot() > 1e-9;
    Some(designcraft_geom::Anchor {
        p,
        h_in,
        h_out,
        kind: if smooth { designcraft_geom::AnchorKind::Smooth } else { designcraft_geom::AnchorKind::Corner },
    })
}

fn path_create(s: &mut Session, p: &Value) -> Result<Value> {
    let anchors: Vec<designcraft_geom::Anchor> =
        p.get("anchors").and_then(Value::as_array).map(|a| a.iter().filter_map(anchor_from).collect()).unwrap_or_default();
    if anchors.len() < 2 {
        return Err(bad("path.create", "a path needs at least two anchors"));
    }
    let closed = bool_or(p, "closed", false);
    let sr = spread_param(p, "path.create")?;
    let lid = s.doc()?.active_layer;
    s.edit(|d, sel| {
        let id = ItemId(d.alloc());
        let shape = if anchors.len() == 2 && !closed { Shape::GraphicLine } else { Shape::Path };
        let mut it = Item::new(id, lid, shape, designcraft_geom::PathData::single(designcraft_geom::SubPath::new(anchors, closed)));
        it.stroke = Stroke::default();
        new_object_colors(d, &mut it);
        d.insert_item(sr, it, None)?;
        *sel = Selection::items(vec![id]);
        Ok(json!({"id": id.0}))
    })
}

fn path_append(s: &mut Session, p: &Value) -> Result<Value> {
    let id = super::id_param(p, "id").ok_or_else(|| bad("path.appendAnchor", "missing id"))?;
    let a = p.get("anchor").and_then(anchor_from).ok_or_else(|| bad("path.appendAnchor", "missing anchor"))?;
    // An omitted subpath is the last one; one given must name a subpath (never falls back).
    let subpath = match p.get("subpath") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad("path.appendAnchor", "`subpath` must be a subpath index"))?),
    };
    let at_start = match p.get("at") {
        None => false,
        Some(v) if v.as_str() == Some("end") => false,
        Some(v) if v.as_str() == Some("start") => true,
        Some(_) => return Err(bad("path.appendAnchor", "`at` must be `start` or `end`")),
    };
    s.edit(|d, sel| {
        path_editable(d, id, "path.appendAnchor")?;
        let loc = d.find(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let inv = (d.parent_xf(&loc) * d.item_at(&loc).map(|i| i.xf).unwrap_or_default()).inverse();
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let si = match subpath {
            Some(i) => usize::try_from(i).ok().filter(|i| *i < it.path.subpaths.len()).ok_or_else(|| bad("path.appendAnchor", "no such subpath"))?,
            None => it.path.subpaths.len().checked_sub(1).ok_or_else(|| bad("path.appendAnchor", "empty path"))?,
        };
        let sp = &mut it.path.subpaths[si];
        if sp.closed {
            return Err(bad("path.appendAnchor", "the subpath is closed"));
        }
        if at_start {
            sp.anchors.insert(0, a.transform(inv));
            // The selected points of this sub-path move up one place with the others.
            for a in sel.anchors.iter_mut().filter(|a| a.0 == id && a.1 == si) {
                a.2 += 1;
            }
        } else {
            sp.anchors.push(a.transform(inv));
        }
        if it.shape == Shape::GraphicLine {
            it.shape = Shape::Path;
        }
        ok()
    })
}

fn path_set_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "path.setAnchor";
    let id = super::id_param(p, "id").ok_or_else(|| bad(ID, "missing id"))?;
    let pt = |k: &str| -> Option<Point> {
        let a = p.get(k)?.as_array()?;
        let q = Point::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?);
        (q.x.is_finite() && q.y.is_finite()).then_some(q)
    };
    let (new_p, new_in, new_out) = (pt("p"), pt("in"), pt("out"));
    if new_p.is_none() && new_in.is_none() && new_out.is_none() {
        return Err(bad(ID, "give p, in or out"));
    }
    let subpath = p.get("subpath").and_then(Value::as_u64);
    let which = p.get("anchor").cloned().unwrap_or(Value::Null);
    s.edit(|d, _| {
        path_editable(d, id, ID)?;
        let loc = d.find(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let inv = (d.parent_xf(&loc) * d.item_at(&loc).map(|i| i.xf).unwrap_or_default()).inverse();
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        let sp = match subpath {
            Some(i) => usize::try_from(i).ok().and_then(|i| it.path.subpaths.get_mut(i)),
            None => it.path.subpaths.last_mut(),
        }
        .ok_or_else(|| bad(ID, "no such subpath"))?;
        let n = sp.anchors.len();
        let ai = match &which {
            Value::String(w) if w == "first" => 0,
            Value::String(w) if w == "last" => n.saturating_sub(1),
            v => v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(ID, "anchor: an index, \"first\" or \"last\""))?,
        };
        let a = sp.anchors.get_mut(ai).ok_or_else(|| bad(ID, "no such anchor"))?;
        if let Some(q) = new_p {
            let v = inv * q - a.p;
            a.p += v;
            a.h_in += v;
            a.h_out += v;
        }
        if let Some(q) = new_in {
            a.h_in = inv * q;
        }
        if let Some(q) = new_out {
            a.h_out = inv * q;
        }
        if new_in.is_some() && new_out.is_some() {
            let (i, o) = (a.h_in - a.p, a.h_out - a.p);
            let collinear = (i.x * o.y - i.y * o.x).abs() <= 1e-6 * i.hypot().max(1.0) * o.hypot().max(1.0) && i.dot(o) <= 0.0;
            a.kind = if collinear { designcraft_geom::AnchorKind::Smooth } else { designcraft_geom::AnchorKind::Corner };
        }
        ok()
    })
}

fn path_reverse(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let only = p.get("subpath").and_then(Value::as_u64).map(|i| usize::try_from(i).unwrap_or(usize::MAX));
    if let (Some(i), Some(id)) = (only, ids.first())
        && s.doc()?.doc.item(*id).is_none_or(|it| it.path.subpaths.get(i).is_none())
    {
        return Err(bad("path.reverse", "no such subpath"));
    }
    let ids: Vec<ItemId> = if only.is_some() { ids.into_iter().take(1).collect() } else { ids };
    let doc = &s.doc()?.doc;
    let editable: Vec<ItemId> = ids.iter().copied().filter(|id| path_editable(doc, *id, "path.reverse").is_ok()).collect();
    if editable.is_empty()
        && let Some(id) = ids.first()
    {
        path_editable(doc, *id, "path.reverse")?;
    }
    s.edit(|d, sel| {
        let mut reversed = 0;
        for id in &editable {
            let Some(it) = d.item_mut(*id) else { continue };
            if it.is_group() {
                continue;
            }
            for (i, sp) in it.path.subpaths.iter_mut().enumerate() {
                if only.is_some_and(|o| o != i) {
                    continue;
                }
                // Selected points keep pointing at the same points, now counted from the other end.
                let n = sp.anchors.len();
                for a in sel.anchors.iter_mut().filter(|a| a.0 == *id && a.1 == i && a.2 < n) {
                    a.2 = n - 1 - a.2;
                }
                sp.anchors.reverse();
                for a in &mut sp.anchors {
                    std::mem::swap(&mut a.h_in, &mut a.h_out);
                }
            }
            reversed += 1;
        }
        Ok(json!({"reversed": reversed}))
    })
}

fn path_close(s: &mut Session, p: &Value) -> Result<Value> {
    let id = super::id_param(p, "id").ok_or_else(|| bad("path.close", "missing id"))?;
    let only = p.get("subpath").and_then(Value::as_u64).map(|i| usize::try_from(i).unwrap_or(usize::MAX));
    s.edit(|d, _| {
        path_editable(d, id, "path.close")?;
        let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
        if only.is_some_and(|i| i >= it.path.subpaths.len()) {
            return Err(bad("path.close", "no such subpath"));
        }
        for (i, sp) in it.path.subpaths.iter_mut().enumerate() {
            if only.is_none_or(|o| o == i) {
                sp.closed = true;
            }
        }
        if it.shape == Shape::GraphicLine {
            it.shape = Shape::Path;
        }
        ok()
    })
}

fn path_move_anchors(s: &mut Session, p: &Value) -> Result<Value> {
    // The anchors to move, by path: `points` (several paths) or `id` with `anchors`.
    // Each anchor with its own spread-space movement, when the points give one.
    let mut targets: Vec<(ItemId, Vec<(usize, usize, Option<Vec2>)>)> = Vec::new();
    // A `points` that isn't a list is an error, never the `id` form (which could move another path).
    let points = match p.get("points") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(a),
        Some(_) => return Err(bad("path.moveAnchors", "`points` must be a list of [id, subpath, index, dx?, dy?]")),
    };
    if let Some(points) = points {
        for v in points {
            let n = |i: usize| v.get(i).and_then(Value::as_u64).and_then(|x| usize::try_from(x).ok());
            let (Some(id), Some(si), Some(ai)) = (v.get(0).and_then(Value::as_u64), n(1), n(2)) else {
                return Err(bad("path.moveAnchors", "each point is [id, subpath, index] or [id, subpath, index, dx, dy]"));
            };
            let own = match (v.get(3), v.get(4)) {
                (None, None) => None,
                (Some(x), Some(y)) => match (x.as_f64(), y.as_f64()) {
                    (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some(Vec2::new(x, y)),
                    _ => return Err(bad("path.moveAnchors", "a point's dx and dy are finite numbers")),
                },
                _ => return Err(bad("path.moveAnchors", "a point gives both dx and dy, or neither")),
            };
            match targets.iter_mut().find(|(i, _)| i.0 == id) {
                Some((_, which)) => which.push((si, ai, own)),
                None => targets.push((ItemId(id), vec![(si, ai, own)])),
            }
        }
    } else {
        let id = super::id_param(p, "id").ok_or_else(|| bad("path.moveAnchors", "missing id"))?;
        let which: Vec<(usize, usize)> = p.get("anchors").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        targets.push((id, which.into_iter().map(|(s, a)| (s, a, None)).collect()));
    }
    let d0 = Vec2::new(f64_or(p, "dx", 0.0), f64_or(p, "dy", 0.0));
    let handle = str_param(p, "handle").map(str::to_string);
    let wrap = super::wrap_path::wrap_param(p, "path.moveAnchors")?;
    s.edit(|d, _| {
        for (id, _) in &targets {
            path_editable(d, *id, "path.moveAnchors")?;
        }
        for (id, which) in &targets {
            let id = *id;
            if let Some(content) = wrap {
                // No anchor to move leaves the wrap as it was (not stored, not user-modified).
                let before = d.item(id).ok_or(designcraft_doc::DocError::NoItem(id))?.clone();
                let (path, inv) = super::wrap_path::wrap_path_mut(d, id, content, "path.moveAnchors")?;
                let moved = move_path_anchors(path, which, inv, d0, handle.as_deref());
                super::wrap_path::ensure_finite(path, "path.moveAnchors")?;
                if !moved && let Some(it) = d.item_mut(id) {
                    *it = before;
                }
                continue;
            }
            let loc = d.find(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
            let m = d.parent_xf(&loc) * d.item_at(&loc).map(|i| i.xf).unwrap_or_default();
            let it = d.item_mut(id).ok_or(designcraft_doc::DocError::NoItem(id))?;
            move_path_anchors(&mut it.path, which, m.inverse(), d0, handle.as_deref());
            if it.shape == Shape::Rectangle || it.shape == Shape::Oval || it.shape == Shape::Polygon {
                it.shape = Shape::Path;
            }
        }
        ok()
    })
}

/// Moves anchors `which` of `path` (or their `handle`) by their own spread-space movement, else
/// `d0`; `inv` maps the spread to the path's space. Whether any of the anchors exists.
fn move_path_anchors(
    path: &mut designcraft_geom::PathData,
    which: &[(usize, usize, Option<Vec2>)],
    inv: Affine,
    d0: Vec2,
    handle: Option<&str>,
) -> bool {
    let mut moved = false;
    // Spread-space delta → path-space delta (linear part only).
    let inner = |d: Vec2| (inv * Point::new(d.x, d.y)) - (inv * Point::ZERO);
    for (si, ai, own) in which {
        let dv = inner(own.unwrap_or(d0));
        let Some(a) = path.anchor_mut(*si, *ai) else { continue };
        moved = true;
        match handle {
            Some("in") => {
                a.h_in += dv;
                if a.kind == designcraft_geom::AnchorKind::Smooth {
                    a.h_out = a.p - (a.h_in - a.p);
                }
            }
            Some("out") => {
                a.h_out += dv;
                if a.kind == designcraft_geom::AnchorKind::Smooth {
                    a.h_in = a.p - (a.h_out - a.p);
                }
            }
            _ => a.translate(dv),
        }
    }
    moved
}

const MAX_STEP_REPEAT_COPIES: u64 = 1000;
const MAX_STEP_REPEAT_WORK: usize = 1000;
const MAX_STEP_REPEAT_OFFSET: f64 = 1_000_000_000.0;

fn step_repeat_count(p: &Value, key: &str, default: u64) -> Result<u64> {
    let Some(value) = p.get(key) else { return Ok(default) };
    let count = value.as_u64().ok_or_else(|| bad("edit.stepAndRepeat", format!("`{key}` must be an integer")))?;
    if !(1..=MAX_STEP_REPEAT_COPIES).contains(&count) {
        return Err(bad("edit.stepAndRepeat", format!("`{key}` must be between 1 and {MAX_STEP_REPEAT_COPIES}")));
    }
    Ok(count)
}

fn step_repeat_delta(p: &Value, key: &str, default: f64) -> Result<f64> {
    let Some(value) = p.get(key) else { return Ok(default) };
    let delta = value.as_f64().ok_or_else(|| bad("edit.stepAndRepeat", format!("`{key}` must be a finite number")))?;
    if !delta.is_finite() {
        return Err(bad("edit.stepAndRepeat", format!("`{key}` must be a finite number")));
    }
    Ok(delta)
}

fn checked_step_offset(dx: f64, dy: f64, x: u64, y: u64) -> Result<Vec2> {
    let (x, y) = (x as f64 * dx, y as f64 * dy);
    if !x.is_finite() || !y.is_finite() || x.abs() > MAX_STEP_REPEAT_OFFSET || y.abs() > MAX_STEP_REPEAT_OFFSET {
        return Err(bad("edit.stepAndRepeat", format!("generated offsets must stay between -{MAX_STEP_REPEAT_OFFSET} and {MAX_STEP_REPEAT_OFFSET}")));
    }
    Ok(Vec2::new(x, y))
}

/// Copies the selected ruler guides by `offsets`, moving a vertical guide by the offsets' x and a
/// horizontal one by their y, ignoring the other. A shift already made for a guide is not made again,
/// so grid cells never stack copies. `None` when nothing is selected but objects, so the object path
/// reports it.
fn step_and_repeat_guides(s: &mut Session, offsets: &[Vec2]) -> Result<Option<Value>> {
    let picked = s.doc()?.selection.guides.clone();
    if picked.is_empty() {
        return Ok(None);
    }
    picked
        .len()
        .checked_mul(offsets.len())
        .filter(|work| *work <= MAX_STEP_REPEAT_WORK)
        .ok_or_else(|| bad("edit.stepAndRepeat", format!("a single command may create at most {MAX_STEP_REPEAT_WORK} guides")))?;
    let src = s.doc()?.doc.clone();
    let mut plan = Vec::with_capacity(picked.len());
    for g in &picked {
        let page = src.spread(g.spread).and_then(|sp| sp.pages.get(g.page)).ok_or_else(|| bad("edit.stepAndRepeat", "a selected guide is gone"))?;
        let guide = page.guides.get(g.index).ok_or_else(|| bad("edit.stepAndRepeat", "a selected guide is gone"))?.clone();
        plan.push((*g, guide));
    }
    s.edit(|d, sel| {
        let mut made = Vec::new();
        for (at, guide) in &plan {
            let sp = d.spread_mut(at.spread).ok_or_else(|| bad("edit.stepAndRepeat", "no such spread"))?;
            let pg = sp.pages.get_mut(at.page).ok_or_else(|| bad("edit.stepAndRepeat", "no such page"))?;
            let mut shifts: Vec<f64> = Vec::new();
            for off in offsets {
                let shift = match guide.orientation {
                    Orientation::Horizontal => off.y,
                    Orientation::Vertical => off.x,
                };
                if shift == 0.0 || shifts.contains(&shift) {
                    continue;
                }
                shifts.push(shift);
                let index = pg.guides.len();
                let position = super::guides::guide_position(guide.position + shift, "edit.stepAndRepeat")?;
                pg.guides.push(Guide { position, ..guide.clone() });
                made.push(GuideSel { spread: at.spread, page: at.page, index });
            }
        }
        if made.is_empty() {
            return Err(bad(
                "edit.stepAndRepeat",
                "the offsets do not move the guide along its own axis: a horizontal guide takes `dy`, a vertical one `dx`",
            ));
        }
        let mut all = picked.clone();
        all.extend(made.iter().copied());
        *sel = Selection { guides: all, ..Default::default() };
        let out: Vec<Value> = made.iter().map(|g| json!({"spread": g.spread, "page": g.page, "index": g.index})).collect();
        Ok(json!({"created": out.len(), "guides": out}))
    })
    .map(Some)
}

fn step_repeat_offsets(p: &Value) -> Result<Vec<Vec2>> {
    let (dx, dy) = (step_repeat_delta(p, "dx", 12.0)?, step_repeat_delta(p, "dy", 12.0)?);
    match (p.get("rows"), p.get("columns")) {
        (None, None) => {
            let count = step_repeat_count(p, "count", 1)?;
            (1..=count).map(|k| checked_step_offset(dx, dy, k, k)).collect()
        }
        (Some(_), Some(_)) => {
            let rows = step_repeat_count(p, "rows", 1)?;
            let columns = step_repeat_count(p, "columns", 1)?;
            let cells = rows
                .checked_mul(columns)
                .filter(|count| *count <= MAX_STEP_REPEAT_COPIES)
                .ok_or_else(|| bad("edit.stepAndRepeat", format!("`rows` × `columns` must not exceed {MAX_STEP_REPEAT_COPIES}")))?;
            let capacity = usize::try_from(cells.saturating_sub(1))
                .map_err(|_| bad("edit.stepAndRepeat", "the requested grid is too large for this platform"))?;
            let mut offsets = Vec::with_capacity(capacity);
            for row in 0..rows {
                for column in 0..columns {
                    if row != 0 || column != 0 {
                        offsets.push(checked_step_offset(dx, dy, column, row)?);
                    }
                }
            }
            Ok(offsets)
        }
        _ => Err(bad("edit.stepAndRepeat", "`rows` and `columns` must be provided together")),
    }
}

/// Existing roots to duplicate, with repeated/ancestor-overlapping targets collapsed. Returns an
/// error before cloning the document when the copies (including group descendants) exceed the
/// command's work budget.
fn checked_step_repeat_targets(d: &Document, ids: &[ItemId], copies: usize, max_work: usize) -> Result<Vec<ItemId>> {
    let mut seen = HashSet::new();
    let mut located = Vec::new();
    for id in ids {
        if seen.insert(*id)
            && let Some(loc) = d.find(*id)
        {
            located.push((*id, loc));
        }
    }
    if located.is_empty() {
        return Err(bad("edit.stepAndRepeat", "nothing to repeat"));
    }

    // A selected ancestor already deep-copies its descendants. Keeping a selected child as a
    // second root would duplicate it twice and make the checked work disagree with the real work.
    let roots: Vec<ItemId> = located
        .iter()
        .filter(|(_, loc)| {
            !located.iter().any(|(_, parent)| parent.spread == loc.spread && parent.path.len() < loc.path.len() && loc.path.starts_with(&parent.path))
        })
        .map(|(id, _)| *id)
        .collect();

    let mut expanded = HashSet::new();
    for id in &roots {
        if let Some(item) = d.item(*id) {
            item.walk(&mut |child| {
                expanded.insert(child.id);
            });
        }
    }
    expanded
        .len()
        .checked_mul(copies)
        .filter(|work| *work <= max_work)
        .ok_or_else(|| bad("edit.stepAndRepeat", format!("a single command may create at most {max_work} items, including group contents")))?;
    Ok(roots)
}

fn step_and_repeat(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let offsets = step_repeat_offsets(p)?;
    // No object was named and none is selected: a ruler guide may be, and it repeats across
    // its own line — a horizontal guide only takes `dy`, a vertical one only `dx`.
    if ids.is_empty()
        && p.get("id").is_none()
        && p.get("ids").is_none()
        && let Some(out) = step_and_repeat_guides(s, &offsets)?
    {
        return Ok(out);
    }
    let ids = checked_step_repeat_targets(&s.doc()?.doc, &ids, offsets.len(), MAX_STEP_REPEAT_WORK)?;
    s.edit(|d, sel| {
        let src = d.clone();
        let mut all = ids.clone();
        for off in offsets {
            let mut names = CopiedFieldNames::default();
            for id in &ids {
                let sr = src.find(*id).map(|l| l.spread).unwrap_or(SpreadRef::Doc(0));
                all.extend(duplicate_from_sharing_names(d, &src, &[*id], sr, off, &mut names)?);
            }
        }
        *sel = Selection::items(all.clone());
        let copies: Vec<u64> = all.iter().skip(ids.len()).map(|i| i.0).collect();
        Ok(json!({"created": copies.len(), "ids": copies}))
    })
}

#[cfg(test)]
mod arrange_tests {
    use super::*;

    fn fixture<const N: usize>(layers: [usize; N]) -> (Session, [ItemId; N]) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let first = s.doc().unwrap().doc.default_layer().0;
        let second = s.execute("layer.new", &json!({"name": "Other layer"})).unwrap()["id"].as_u64().unwrap();
        let layer_ids = [first, second];
        let mut ids = [ItemId(0); N];
        for (id, layer) in ids.iter_mut().zip(layers) {
            // Overlap objects within each layer; separate layers spatially for hit testing.
            let x = if layer == 0 { 0 } else { 200 };
            *id = ItemId(s.execute("frame.create", &json!({"rect": [x, 0, x + 100, 100]})).unwrap()["id"].as_u64().unwrap());
            s.execute("object.setLayer", &json!({"ids": [id.0], "layer": layer_ids[layer]})).unwrap();
        }
        (s, ids)
    }

    fn stack(s: &Session) -> Vec<ItemId> {
        s.doc().unwrap().doc.spreads[0].items.iter().map(|it| it.id).collect()
    }

    fn snapshot(s: &Session) -> Value {
        let st = s.doc().unwrap();
        json!({"document": &*st.doc, "selection": &st.selection})
    }

    fn assert_items_unchanged(before: &Document, after: &Document) {
        assert_eq!(serde_json::to_value(&before.layers).unwrap(), serde_json::to_value(&after.layers).unwrap());
        for it in &before.spreads[0].items {
            assert_eq!(serde_json::to_value(it).unwrap(), serde_json::to_value(after.item(it.id).unwrap()).unwrap());
        }
    }

    #[test]
    fn arrange_steps_past_other_layers_change_hit_order_and_undo() {
        for direction in ["forward", "backward"] {
            let (mut s, [a, x, y, b]) = fixture([0, 1, 1, 0]);
            let selected = if direction == "forward" { a } else { b };
            s.execute("selection.set", &json!({"ids": [selected.0]})).unwrap();
            let before = snapshot(&s);
            let doc = s.doc().unwrap().doc.clone();
            let undo_len = s.doc().unwrap().history.undo.len();
            let hit = |s: &Session| s.doc().unwrap().doc.hit_item(0, Point::new(50.0, 50.0), 0.0);
            assert_eq!(hit(&s), Some(b));

            s.execute("object.arrange", &json!({"to": direction})).unwrap();
            assert_eq!(stack(&s), [b, x, y, a], "{direction}");
            assert_eq!(hit(&s), Some(a), "the visible topmost object must change");
            assert_items_unchanged(&doc, &s.doc().unwrap().doc);
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_len + 1);
            assert_eq!(s.doc().unwrap().selection.items, [selected]);
            let after = snapshot(&s);

            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(snapshot(&s), before);
            assert_eq!(hit(&s), Some(b));
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(snapshot(&s), after);
            assert_eq!(hit(&s), Some(a));
        }
    }

    #[test]
    fn arrange_multiple_selection_preserves_order_independent_of_input_order() {
        // Layer 0: a, b, c, d. Layer 1: x, y. Arrays name the original stack indices.
        let cases = [
            ("forward", [0, 2], [4, 1, 0, 3, 2, 5]),  // a,b cross c as a block
            ("backward", [2, 4], [2, 1, 4, 3, 0, 5]), // b,c cross a as a block
            ("forward", [0, 4], [2, 1, 0, 3, 5, 4]),  // separate selected blocks
            ("backward", [2, 5], [2, 1, 0, 3, 5, 4]),
            ("forward", [4, 5], [0, 1, 2, 3, 4, 5]),  // front block is already at its endpoint
            ("backward", [0, 2], [0, 1, 2, 3, 4, 5]), // back block is already at its endpoint
        ];
        for (direction, selected, expected) in cases {
            for reverse in [false, true] {
                let (mut s, ids) = fixture([0, 1, 0, 1, 0, 0]);
                let doc = s.doc().unwrap().doc.clone();
                let mut selected = selected.map(|i| ids[i].0).to_vec();
                if reverse {
                    selected.reverse();
                }
                // Explicit command targets may contain duplicates: an item still moves once.
                selected.push(selected[0]);
                s.execute("object.arrange", &json!({"to": direction, "ids": selected})).unwrap();
                assert_eq!(stack(&s), expected.map(|i| ids[i]), "{direction}, reverse={reverse}");
                assert_items_unchanged(&doc, &s.doc().unwrap().doc);
            }
        }
    }

    #[test]
    fn arrange_same_layer_steps_stop_at_layer_endpoints() {
        let cases = [
            ("forward", vec![1], [0, 2, 1, 3, 4]),
            ("backward", vec![3], [0, 1, 3, 2, 4]),
            ("forward", vec![3], [0, 1, 2, 3, 4]),
            ("backward", vec![1], [0, 1, 2, 3, 4]),
            ("forward", vec![3, 1, 2], [0, 1, 2, 3, 4]),
            ("backward", vec![3, 1, 2], [0, 1, 2, 3, 4]),
        ];
        for (direction, selected, expected) in cases {
            let (mut s, ids) = fixture([1, 0, 0, 0, 1]);
            let selected: Vec<_> = selected.into_iter().map(|i| ids[i].0).collect();
            s.execute("object.arrange", &json!({"to": direction, "ids": selected})).unwrap();
            assert_eq!(stack(&s), expected.map(|i| ids[i]));
        }
        for direction in ["forward", "backward"] {
            let (mut s, [x, a, y]) = fixture([1, 0, 1]);
            s.execute("object.arrange", &json!({"to": direction, "ids": [a.0]})).unwrap();
            assert_eq!(stack(&s), [x, a, y], "only object on its layer");
        }
    }

    #[test]
    fn arrange_selection_on_two_layers_moves_each_layer_independently() {
        for direction in ["forward", "backward"] {
            let (mut s, [a, x, b, y]) = fixture([0, 1, 0, 1]);
            let selected = if direction == "forward" { [x.0, a.0] } else { [b.0, y.0] };
            s.execute("object.arrange", &json!({"to": direction, "ids": selected})).unwrap();
            assert_eq!(stack(&s), [b, y, a, x]);
            let doc = &s.doc().unwrap().doc;
            assert_eq!(doc.hit_item(0, Point::new(50.0, 50.0), 0.0), Some(a));
            assert_eq!(doc.hit_item(0, Point::new(250.0, 50.0), 0.0), Some(x));
        }
    }

    #[test]
    fn arrange_menu_steps_use_same_layer_order() {
        for command in ["object.bringForward", "object.sendBackward"] {
            let (mut s, [a, x, b]) = fixture([0, 1, 0]);
            let selected = if command == "object.bringForward" { a } else { b };
            s.execute("selection.set", &json!({"ids": [selected.0]})).unwrap();
            s.execute(command, &json!({})).unwrap();
            assert_eq!(stack(&s), [b, x, a]);
            assert_eq!(s.doc().unwrap().doc.hit_item(0, Point::new(50.0, 50.0), 0.0), Some(a));
        }
    }
}

#[cfg(test)]
mod step_repeat_tests {
    use super::*;

    #[test]
    fn distribute_respects_locked_layers_and_ancestors_without_an_undo_step() {
        for layer_lock in [false, true] {
            for edge in [true, false] {
                let mut s = Session::new();
                s.execute("file.new", &json!({})).unwrap();
                let a = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap();
                let layer = if layer_lock {
                    let id = s.execute("layer.new", &json!({"name": "Locked art"})).unwrap()["id"].as_u64().unwrap();
                    s.execute("layer.activate", &json!({"id": id})).unwrap();
                    Some(id)
                } else {
                    None
                };
                let b = s.execute("frame.create", &json!({"rect": [0, 20, 10, 30]})).unwrap()["id"].as_u64().unwrap();
                let group = if let Some(layer) = layer {
                    s.execute("layer.set", &json!({"id": layer, "locked": true})).unwrap();
                    None
                } else {
                    let spare = s.execute("frame.create", &json!({"rect": [20, 20, 30, 30]})).unwrap()["id"].as_u64().unwrap();
                    let group = s.execute("object.group", &json!({"ids": [b, spare]})).unwrap()["id"].as_u64().unwrap();
                    s.execute("object.lock", &json!({"ids": [group]})).unwrap();
                    Some(group)
                };
                let before = s.doc().unwrap().doc.clone();
                let undo = s.doc().unwrap().history.undo.len();
                let params = if edge {
                    json!({"ids": [a, b], "edge": "top", "spacing": 50})
                } else {
                    json!({"ids": [a, b], "axis": "vertical", "by": "spacing", "spacing": 50})
                };
                s.execute("object.distribute", &params).unwrap();
                assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "locked targets leave the document untouched");
                assert_eq!(s.doc().unwrap().history.undo.len(), undo);
                if let Some(layer) = layer {
                    s.execute("layer.set", &json!({"id": layer, "locked": false})).unwrap();
                } else {
                    s.execute("object.unlockAll", &json!({})).unwrap();
                    assert!(!s.doc().unwrap().doc.item(ItemId(group.unwrap())).unwrap().locked);
                }
                s.execute("object.distribute", &params).unwrap();
                assert_ne!(s.doc().unwrap().doc.item(ItemId(b)).unwrap().xf, before.item(ItemId(b)).unwrap().xf, "unlocking permits the move");
            }
        }
    }

    #[test]
    fn distribute_edges_measure_and_move_children_in_spread_space() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [0, 20, 10, 30]})).unwrap()["id"].as_u64().unwrap();
        let c = s.execute("frame.create", &json!({"rect": [0, 200, 10, 210]})).unwrap()["id"].as_u64().unwrap();
        let spare = s.execute("frame.create", &json!({"rect": [20, 20, 30, 30]})).unwrap()["id"].as_u64().unwrap();
        let group = s.execute("object.group", &json!({"ids": [b, spare]})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            d.item_mut(ItemId(group)).unwrap().xf = Affine::new([0.0, 2.0, -1.0, 0.0, 150.0, 30.0]);
            Ok(())
        })
        .unwrap();
        let before = s.doc().unwrap().doc.clone();
        let bounds = |s: &Session, id| {
            let d = &s.doc().unwrap().doc;
            let loc = d.find(ItemId(id)).unwrap();
            d.item_at(&loc).unwrap().bounds_under(d.parent_xf(&loc)).unwrap()
        };
        let old = bounds(&s, b);
        assert!(old.y0 > 0.0 && old.y0 < 100.0);
        s.execute("object.distribute", &json!({"ids": [a, b, c], "edge": "top"})).unwrap();
        let moved = bounds(&s, b);
        assert!((moved.y0 - 100.0).abs() < 1e-9, "the middle top is in spread coordinates: {moved:?}");
        assert_eq!((moved.x0, moved.x1), (old.x0, old.x1), "vertical distribution does not move it sideways");
        let undo = s.doc().unwrap().history.undo.len();
        s.execute("object.distribute", &json!({"ids": [a, b, c], "edge": "top"})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), undo, "already distributed: no undo step");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.spreads, before.spreads);
    }

    #[test]
    fn distribute_refuses_what_it_cannot_place() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut frame = |x: f64| s.execute("frame.create", &json!({"rect": [x, 0, x + 10.0, 10]})).unwrap()["id"].as_u64().unwrap();
        let (a, b, c, d) = (frame(0.0), frame(60.0), frame(300.0), frame(80.0));
        let group = s.execute("object.group", &json!({"ids": [b, d]})).unwrap()["id"].as_u64().unwrap();
        let before = s.doc().unwrap().doc.clone();
        let e = s.execute("object.distribute", &json!({"ids": [a, group, b, c], "edge": "left", "spacing": 40})).expect_err("both").to_string();
        assert!(e.contains("inside it"), "{e}");
        // A group scaled to nothing can't carry a child to a place on the spread.
        s.edit(|dd, _| {
            dd.item_mut(ItemId(group)).unwrap().xf = Affine::scale(1e-9);
            Ok(())
        })
        .unwrap();
        let squashed = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.distribute", &json!({"ids": [a, b, c], "edge": "left", "spacing": 40})).is_err());
        assert_eq!(s.doc().unwrap().doc.spreads, squashed.spreads, "nothing moved");
        assert_ne!(before.spreads, squashed.spreads);
    }

    /// Distribute Objects by an edge: the tops evenly between the outermost ones, or a set
    /// distance apart (two objects suffice then); a centre line works the same.
    #[test]
    fn distribute_objects_by_their_edges_or_a_spacing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let ids: Vec<u64> = [(72.0, 72.0, 40.0), (200.0, 90.0, 80.0), (320.0, 300.0, 20.0)]
            .iter()
            .map(|(x, y, h)| s.execute("frame.create", &json!({"rect": [x, y, x + 60.0, y + h]})).unwrap()["id"].as_u64().unwrap())
            .collect();
        let top = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds().y0;
        let mid = |s: &Session, id: u64| {
            let r = s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
            (r.y0 + r.y1) / 2.0
        };
        s.execute("object.distribute", &json!({"edge": "top", "ids": ids})).unwrap();
        assert_eq!([top(&s, ids[0]), top(&s, ids[1]), top(&s, ids[2])], [72.0, 186.0, 300.0], "the tops evenly spaced");
        s.execute("object.distribute", &json!({"edge": "vcenter", "ids": ids})).unwrap();
        let m = [mid(&s, ids[0]), mid(&s, ids[1]), mid(&s, ids[2])];
        assert!((m[1] - m[0] - (m[2] - m[1])).abs() < 1e-9, "the centres evenly spaced: {m:?}");
        s.execute("object.distribute", &json!({"edge": "top", "spacing": 50, "ids": [ids[0], ids[1]]})).unwrap();
        assert_eq!(top(&s, ids[1]) - top(&s, ids[0]), 50.0, "Use Spacing: two objects, 50 pt apart");
        assert!(s.execute("object.distribute", &json!({"edge": "middle", "ids": ids})).is_err());
        let before = s.doc().unwrap().doc.clone();
        for spacing in [json!("50"), json!(true), json!([1])] {
            for edge in [json!("top"), Value::Null] {
                let e = s.execute("object.distribute", &json!({"edge": edge, "spacing": spacing, "ids": ids})).unwrap_err();
                assert!(e.to_string().contains("spacing must be a finite number"), "{e}");
            }
        }
        // An edge that isn't a name, and a spacing too large to add up: errors, nothing moves.
        for edge in [json!(42), json!(true)] {
            assert!(s.execute("object.distribute", &json!({"edge": edge, "ids": ids})).is_err(), "{edge}");
        }
        for edge in [json!("top"), Value::Null] {
            assert!(s.execute("object.distribute", &json!({"edge": edge, "spacing": f64::MAX, "ids": ids})).is_err(), "{edge}");
        }
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing moved");
    }

    /// Distribute with Align To set to the margins: the objects fill the margin box, two are
    /// enough, and a key object with a spacing stays put while the others are spaced from it.
    #[test]
    fn distribute_follows_align_to() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let ids: Vec<u64> = [(100.0, 40.0), (180.0, 20.0), (300.0, 60.0)]
            .iter()
            .map(|(x, w)| s.execute("frame.create", &json!({"rect": [x, 100.0, x + w, 140.0]})).unwrap()["id"].as_u64().unwrap())
            .collect();
        let bounds = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
        let margins = {
            let d = &s.doc().unwrap().doc;
            d.spreads[0].pages[0].margin_rect()
        };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

        // Distribute Spacing across the margins: the outer objects touch them, the gaps are equal.
        s.execute("object.distribute", &json!({"ids": ids, "axis": "horizontal", "by": "spacing", "to": "margins"})).unwrap();
        let b: Vec<_> = ids.iter().map(|id| bounds(&s, *id)).collect();
        assert!(near(b[0].x0, margins.x0) && near(b[2].x1, margins.x1), "the objects span the margins: {b:?} in {margins:?}");
        assert!(near(b[1].x0 - b[0].x1, b[2].x0 - b[1].x1), "equal gaps: {b:?}");

        // Distribute Objects by left edges, two objects, to the page: no third object needed.
        let page = s.doc().unwrap().doc.spreads[0].pages[0].bounds();
        s.execute("object.distribute", &json!({"ids": [ids[0], ids[1]], "edge": "left", "to": "page"})).unwrap();
        assert!(near(bounds(&s, ids[0]).x0, page.x0) && near(bounds(&s, ids[1]).x1, page.x1), "two objects span the page");
        assert!(s.execute("object.distribute", &json!({"ids": [ids[0], ids[1]], "edge": "left"})).is_err(), "two objects need a target or spacing");

        // The middle object is the key: with a 12 pt spacing it keeps its place and the gaps on
        // both sides are 12 pt.
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        s.execute("selection.key", &json!({"id": ids[1]})).unwrap();
        let key_before = bounds(&s, ids[1]);
        s.execute("object.distribute", &json!({"axis": "horizontal", "by": "spacing", "spacing": 12})).unwrap();
        assert_eq!(bounds(&s, ids[1]), key_before, "the key object stays put");
        let mut b: Vec<_> = ids.iter().map(|id| bounds(&s, *id)).collect();
        b.sort_by(|p, q| p.x0.total_cmp(&q.x0));
        assert!(b.windows(2).all(|w| near(w[1].x0 - w[0].x1, 12.0)), "12 pt gaps, spaced from the key: {b:?}");
        assert!(s.execute("object.distribute", &json!({"axis": "horizontal", "to": "column"})).is_err(), "an unknown target is refused");

        // Bad parameters are refused, not defaulted: a `to` that is no string, an unknown id, a repeated id, no ids.
        let before = s.doc().unwrap().doc.clone();
        for params in [
            json!({"ids": ids, "axis": "horizontal", "to": 5}),
            json!({"ids": [ids[0], 99999], "edge": "left", "to": "page"}),
            json!({"ids": [ids[0], ids[0]], "edge": "left", "to": "page"}),
            json!({"ids": [], "edge": "left", "to": "page"}),
            json!({"ids": [99999, ids[0]], "edge": "left", "to": "page"}),
        ] {
            assert!(s.execute("object.distribute", &params).is_err(), "{params} is refused");
        }
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing moved");

        // A locked object that would have to move to the margins: refused, nothing moves.
        s.execute("object.lock", &json!({"ids": [ids[0]]})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.distribute", &json!({"ids": ids, "axis": "horizontal", "by": "spacing", "to": "page"})).is_err());
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing moved");
    }

    /// With nothing selected, fill and stroke set the colours new shapes are drawn with, as
    /// InDesign's document defaults; frames for graphics and text keep theirs.
    #[test]
    fn with_nothing_selected_fill_and_stroke_are_for_new_shapes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let colors = |s: &Session, id: u64| {
            let it = s.doc().unwrap().doc.item(ItemId(id)).unwrap();
            (it.fill.swatch.clone(), it.stroke.swatch.clone(), it.stroke.weight)
        };
        let rect = |s: &mut Session| {
            let id = s.execute("frame.create", &json!({"rect": [72, 72, 144, 144], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
            s.execute("selection.set", &json!({"ids": []})).unwrap();
            id
        };
        // New documents: no fill and a 1 pt black stroke.
        let a = rect(&mut s);
        assert_eq!(colors(&s, a), ("[None]".into(), "[Black]".into(), 1.0));
        // A picked colour and Apply None, with nothing selected.
        let r = s.execute("object.color", &json!({"color": "#7c1315"})).unwrap();
        let red = r["swatch"].as_str().unwrap().to_string();
        s.execute("object.stroke", &json!({"swatch": "[None]"})).unwrap();
        let b = rect(&mut s);
        assert_eq!(colors(&s, b), (red.clone(), "[None]".into(), 1.0), "the next shape has them");
        assert_eq!(colors(&s, a).0, "[None]", "shapes drawn before keep theirs");
        let line = s.execute("line.create", &json!({"a": [0, 0], "b": [100, 0]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(colors(&s, line).1, "[None]");
        // Pen and Pencil paths too.
        let anchors = json!([{"p": [0, 200]}, {"p": [100, 250]}, {"p": [50, 300]}]);
        let path = s.execute("path.create", &json!({"anchors": anchors, "closed": true})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(colors(&s, path), (red.clone(), "[None]".into(), 1.0));
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        // A graphics frame keeps its object style's.
        let g = s.execute("frame.create", &json!({"rect": [200, 72, 300, 144]})).unwrap()["id"].as_u64().unwrap();
        assert_ne!(colors(&s, g).0, red);
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        // Swap and Default.
        s.execute("object.swapFillStroke", &json!({})).unwrap();
        let c = &s.doc().unwrap().doc.settings.new_object;
        assert_eq!((c.fill.as_str(), c.stroke.as_str()), ("[None]", red.as_str()));
        s.execute("object.fill", &json!({"swatch": "[Paper]"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.fill, "[Paper]");
        s.execute("object.defaultFillStroke", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object, designcraft_doc::NewObjectColors::default());
        // One undo step each.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.fill, "[Paper]");
        // With a selection, they still colour it and leave the defaults.
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]"})).unwrap();
        assert_eq!(colors(&s, a).0, "[Black]");
        assert_eq!(s.doc().unwrap().doc.settings.new_object.fill, "[Paper]");
    }

    /// Regression test for #2858: with nothing selected, setting stroke weight and style attributes
    /// updates the document defaults for newly drawn Pencil, Pen, Line, and shape items without
    /// altering existing items.
    #[test]
    fn with_nothing_selected_stroke_defaults_apply_to_pencil_pen_line_and_shapes() {
        use designcraft_doc::{Arrowhead, Cap, Join, StrokeAlign, StrokeType};
        use designcraft_tools::{PointerEvent, PointerKind};

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let existing = s.execute("frame.create", &json!({"rect": [20, 20, 80, 80], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(existing)).unwrap().stroke.weight, 1.0);

        // Deselect all objects and change stroke defaults.
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        let res = s
            .execute(
                "object.stroke",
                &json!({
                    "weight": 6,
                    "cap": "round",
                    "join": "bevel",
                    "align": "inside",
                    "miterLimit": 12,
                    "start": "circle",
                    "end": "triangle",
                    "type": {"kind": "dashed", "pattern": [8.0, 3.0]},
                    "gapSwatch": "[Paper]",
                    "gapTint": 0.5,
                    "gapOverprint": true
                }),
            )
            .unwrap();
        assert_eq!(res["newObject"]["strokeWeight"], 6.0);
        // Existing item is unchanged.
        assert_eq!(s.doc().unwrap().doc.item(ItemId(existing)).unwrap().stroke.weight, 1.0);

        // Draw with the Pencil tool: the created path inherits the 6 pt stroke and all attributes.
        s.set_tool("pencil");
        let v = crate::ViewInfo::at_zoom(1.0);
        s.pointer(&PointerEvent::new(PointerKind::Down, 120.0, 120.0), v).unwrap();
        for i in 1..=20 {
            s.pointer(&PointerEvent::new(PointerKind::Drag, 120.0 + i as f64 * 5.0, 120.0 + (i as f64 * 0.4).sin() * 15.0), v).unwrap();
        }
        s.pointer(&PointerEvent::new(PointerKind::Up, 220.0, 125.0), v).unwrap();
        let pencil_id = *s.doc().unwrap().selection.items.first().expect("pencil stroke should select created path");
        let pencil_stroke = s.doc().unwrap().doc.item(pencil_id).unwrap().stroke.clone();
        assert_eq!(pencil_stroke.weight, 6.0);
        assert_eq!(pencil_stroke.cap, Cap::Round);
        assert_eq!(pencil_stroke.join, Join::Bevel);
        assert_eq!(pencil_stroke.align, StrokeAlign::Inside);
        assert_eq!(pencil_stroke.miter_limit, 12.0);
        assert_eq!(pencil_stroke.start, Arrowhead::Circle);
        assert_eq!(pencil_stroke.end, Arrowhead::Triangle);
        assert_eq!(pencil_stroke.kind, StrokeType::Dashed { pattern: vec![8.0, 3.0] });
        assert_eq!(pencil_stroke.gap_swatch, "[Paper]");
        assert_eq!(pencil_stroke.gap_tint, 0.5);
        assert!(pencil_stroke.gap_overprint);

        // New Pen path, Line, and unassigned shape also inherit the defaults.
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        let pen_id =
            ItemId(s.execute("path.create", &json!({"anchors": [{"p": [0, 0]}, {"p": [50, 20]}, {"p": [100, 0]}]})).unwrap()["id"].as_u64().unwrap());
        let line_id = ItemId(s.execute("line.create", &json!({"a": [0, 0], "b": [100, 0]})).unwrap()["id"].as_u64().unwrap());
        let rect_id = ItemId(s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
        for id in [pen_id, line_id, rect_id] {
            let st = &s.doc().unwrap().doc.item(id).unwrap().stroke;
            assert_eq!(st.weight, 6.0, "{id:?}");
            assert_eq!(st.cap, Cap::Round, "{id:?}");
        }

        // Editing a selected object leaves the document defaults alone.
        s.execute("selection.set", &json!({"ids": [existing]})).unwrap();
        s.execute("object.stroke", &json!({"weight": 2})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(existing)).unwrap().stroke.weight, 2.0);
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke_weight, 6.0);

        // Save/load round-trips the stroke defaults.
        let reloaded = designcraft_format::load(&designcraft_format::save(&s.doc().unwrap().doc).unwrap()).unwrap();
        assert_eq!(reloaded.settings.new_object, s.doc().unwrap().doc.settings.new_object);

        // Undo/redo restores and re-applies default stroke changes.
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        s.execute("object.stroke", &json!({"weight": 9})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke_weight, 9.0);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke_weight, 6.0);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke_weight, 9.0);
    }

    #[test]
    fn with_nothing_selected_stroke_edge_cases_and_validation() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": []})).unwrap();

        // Empty `object.stroke {}` still requires a parameter or selection.
        let err = s.execute("object.stroke", &json!({})).unwrap_err();
        assert!(matches!(err, crate::EngineError::BadParams { .. }));

        // Out-of-range weight with nothing selected is refused without mutating defaults.
        let before = s.doc().unwrap().doc.settings.new_object.clone();
        assert!(s.execute("object.stroke", &json!({"weight": 1500})).is_err());
        assert_eq!(s.doc().unwrap().doc.settings.new_object, before);

        // When default stroke swatch is [None], tint alone does not add a stroke, whereas setting
        // weight activates a [Black] stroke at that weight.
        s.execute("object.stroke", &json!({"swatch": "[None]"})).unwrap();
        s.execute("object.stroke", &json!({"tint": 0.5})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke, "[None]");
        s.execute("object.stroke", &json!({"weight": 4})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke, "[Black]");
        assert_eq!(s.doc().unwrap().doc.settings.new_object.stroke_weight, 4.0);
        s.execute("object.fill", &json!({"swatch": "[Paper]", "tint": 0.5})).unwrap();
        s.execute(
            "object.stroke",
            &json!({"swatch": "[Paper]", "tint": 0.25, "weight": 6, "cap": "round", "type": {"kind": "dashed", "pattern": [8.0, 3.0]}}),
        )
        .unwrap();
        s.execute("object.defaultFillStroke", &json!({})).unwrap();
        let c = &s.doc().unwrap().doc.settings.new_object;
        assert_eq!((c.fill.as_str(), c.fill_tint, c.stroke.as_str(), c.stroke_tint), ("[None]", 1.0, "[Black]", 1.0));
        assert_eq!(c.stroke_weight, 6.0);
        assert_eq!(c.stroke_cap, designcraft_doc::Cap::Round);
        assert_eq!(c.stroke_type, designcraft_doc::StrokeType::Dashed { pattern: vec![8.0, 3.0] });

        // Visible-weight rule: resetting to a black stroke restores a 0 pt default weight to 1 pt
        // while keeping the other stroke attributes intact.
        s.execute("object.stroke", &json!({"weight": 0})).unwrap();
        s.execute("object.defaultFillStroke", &json!({})).unwrap();
        let c = &s.doc().unwrap().doc.settings.new_object;
        assert_eq!(c.stroke_weight, 1.0);
        assert_eq!(c.stroke_cap, designcraft_doc::Cap::Round);
        assert_eq!(c.stroke_type, designcraft_doc::StrokeType::Dashed { pattern: vec![8.0, 3.0] });
    }

    #[test]
    fn restoring_zero_default_stroke_weight_preserves_stroke_style() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": []})).unwrap();

        s.execute(
            "object.stroke",
            &json!({
                "swatch": "[Paper]",
                "tint": 0.5,
                "weight": 6,
                "cap": "round",
                "type": {"kind": "dashed", "pattern": [8.0, 3.0]}
            }),
        )
        .unwrap();
        s.execute("object.stroke", &json!({"weight": 0})).unwrap();
        s.execute("object.stroke", &json!({"weight": 6})).unwrap();

        let c = &s.doc().unwrap().doc.settings.new_object;
        assert_eq!(c.stroke, "[Paper]");
        assert_eq!(c.stroke_tint, 0.5);
        assert_eq!(c.stroke_weight, 6.0);
        assert_eq!(c.stroke_cap, designcraft_doc::Cap::Round);
        assert_eq!(c.stroke_type, designcraft_doc::StrokeType::Dashed { pattern: vec![8.0, 3.0] });

        let shape_id =
            ItemId(s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
        let st = &s.doc().unwrap().doc.item(shape_id).unwrap().stroke;
        assert_eq!(st.swatch, "[Paper]");
        assert_eq!(st.tint, 0.5);
        assert_eq!(st.weight, 6.0);
        assert_eq!(st.cap, designcraft_doc::Cap::Round);
        assert_eq!(st.kind, designcraft_doc::StrokeType::Dashed { pattern: vec![8.0, 3.0] });
    }

    #[test]
    fn gap_only_default_stroke_edits_keep_disabled_stroke_none() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": []})).unwrap();

        s.execute("object.stroke", &json!({"swatch": "[None]"})).unwrap();
        s.execute("object.stroke", &json!({"gapSwatch": "[Paper]"})).unwrap();
        s.execute("object.stroke", &json!({"gapTint": 0.5})).unwrap();
        s.execute("object.stroke", &json!({"gapOverprint": true})).unwrap();

        let c = &s.doc().unwrap().doc.settings.new_object;
        assert_eq!(c.stroke, "[None]");
        assert_eq!(c.gap_swatch, "[Paper]");
        assert_eq!(c.gap_tint, 0.5);
        assert!(c.gap_overprint);

        let shape_id =
            ItemId(s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
        let st = &s.doc().unwrap().doc.item(shape_id).unwrap().stroke;
        assert_eq!(st.swatch, "[None]");
        assert!(st.is_none());
        assert_eq!(st.gap_swatch, "[Paper]");
        assert_eq!(st.gap_tint, 0.5);
        assert!(st.gap_overprint);
    }

    #[test]
    fn tint_edit_at_zero_default_stroke_weight_applies_when_weight_restored() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": []})).unwrap();

        s.execute("object.stroke", &json!({"weight": 0})).unwrap();
        s.execute("object.stroke", &json!({"tint": 0.25})).unwrap();
        let c = &s.doc().unwrap().doc.settings.new_object;
        assert_eq!(c.stroke, "[Black]");
        assert_eq!(c.stroke_tint, 0.25);
        assert_eq!(c.stroke_weight, 0.0);

        s.execute("object.stroke", &json!({"weight": 6})).unwrap();
        let shape_id =
            ItemId(s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
        let st = &s.doc().unwrap().doc.item(shape_id).unwrap().stroke;
        assert_eq!(st.swatch, "[Black]");
        assert_eq!(st.tint, 0.25);
        assert_eq!(st.weight, 6.0);
    }

    #[test]
    fn renaming_default_gap_swatch_applies_to_next_shape() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Gap", "color": "#ff4020"})).unwrap();
        let expected_color = s.doc().unwrap().doc.resolve_color("Gap", 1.0).unwrap();

        s.execute("selection.set", &json!({"ids": []})).unwrap();
        s.execute(
            "object.stroke",
            &json!({
                "type": {"kind": "dashed", "pattern": [6.0, 2.0]},
                "gapSwatch": "Gap"
            }),
        )
        .unwrap();

        s.execute("swatch.options", &json!({"name": "Gap", "to": "Renamed Gap"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.new_object.gap_swatch, "Renamed Gap");

        let shape_id =
            ItemId(s.execute("frame.create", &json!({"rect": [10, 10, 90, 90], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
        let doc = &s.doc().unwrap().doc;
        let st = &doc.item(shape_id).unwrap().stroke;
        assert_eq!(st.gap_swatch, "Renamed Gap");
        assert_eq!(doc.resolve_color(&st.gap_swatch, st.gap_tint), Some(expected_color));
    }

    #[test]
    fn swap_and_default_fill_stroke_are_one_undo_step_per_object() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = |v: Value| ItemId(v["id"].as_u64().unwrap());
        let a = id(s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap());
        let b = id(s.execute("frame.create", &json!({"rect": [20, 0, 30, 10]})).unwrap());
        let locked = id(s.execute("frame.create", &json!({"rect": [40, 0, 50, 10]})).unwrap());
        s.execute("object.fill", &json!({"ids": [a.0], "swatch": "[Paper]", "tint": 0.5})).unwrap();
        s.execute("object.stroke", &json!({"ids": [a.0], "swatch": "[Black]", "weight": 2})).unwrap();
        s.execute("object.fill", &json!({"ids": [b.0, locked.0], "swatch": "[Black]"})).unwrap();
        s.execute("object.stroke", &json!({"ids": [b.0, locked.0], "swatch": "[None]"})).unwrap();
        s.execute("object.lock", &json!({"ids": [locked.0]})).unwrap();
        s.execute("selection.set", &json!({"ids": [a.0, b.0, locked.0]})).unwrap();
        let colors = |s: &Session, i: ItemId| {
            let it = s.doc().unwrap().doc.item(i).unwrap().clone();
            (it.fill.swatch, it.fill.tint, it.stroke.swatch, it.stroke.tint)
        };
        let before = [colors(&s, a), colors(&s, b), colors(&s, locked)];

        assert_eq!(s.execute("object.swapFillStroke", &json!({})).unwrap()["changed"], 2);
        assert_eq!(colors(&s, a), ("[Black]".into(), 1.0, "[Paper]".into(), 0.5));
        assert_eq!(colors(&s, b), ("[None]".into(), 1.0, "[Black]".into(), 1.0));
        assert_eq!(colors(&s, locked), before[2], "a locked object keeps its colours");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!([colors(&s, a), colors(&s, b), colors(&s, locked)], before, "one undo restores both");

        s.execute("object.defaultFillStroke", &json!({})).unwrap();
        for i in [a, b] {
            assert_eq!(colors(&s, i), ("[None]".into(), 1.0, "[Black]".into(), 1.0));
        }
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!([colors(&s, a), colors(&s, b), colors(&s, locked)], before);

        s.execute("selection.set", &json!({"ids": [locked.0]})).unwrap();
        assert!(s.execute("object.swapFillStroke", &json!({})).is_err(), "nothing unlocked to change");
    }

    #[test]
    fn a_selected_guide_repeats_along_its_own_axis() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let positions = |s: &Session, o: Orientation| -> Vec<f64> {
            s.doc().unwrap().doc.spreads[0].pages[0].guides.iter().filter(|g| g.orientation == o).map(|g| g.position).collect()
        };
        s.execute("guide.add", &json!({"orientation": "vertical", "position": 100.0})).unwrap();
        assert_eq!(s.doc().unwrap().selection.guides.len(), 1, "a new guide is selected, as in InDesign");
        let r = s.execute("edit.stepAndRepeat", &json!({"count": 2, "dx": 30.0, "dy": 999.0})).unwrap();
        assert_eq!(r["created"], 2);
        assert_eq!(
            r["guides"][0],
            json!({"spread": {"kind": "doc", "index": 0}, "page": 0, "index": 1}),
            "a copy says which spread, page and index it went into"
        );
        assert_eq!(positions(&s, Orientation::Vertical), vec![100.0, 130.0, 160.0], "a vertical guide takes `dx` and ignores `dy`");
        assert_eq!(s.doc().unwrap().selection.guides.len(), 3, "the guide and its copies stay selected");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(positions(&s, Orientation::Vertical), vec![100.0], "one undo step");

        s.execute("guide.add", &json!({"orientation": "horizontal", "position": 50.0})).unwrap();
        let r = s.execute("edit.stepAndRepeat", &json!({"rows": 2, "columns": 2, "dx": 99.0, "dy": 25.0})).unwrap();
        assert_eq!(r["created"], 1, "cells that only move across the guide, or repeat a shift already made, are skipped");
        assert_eq!(positions(&s, Orientation::Horizontal), vec![50.0, 75.0], "a horizontal guide takes `dy`, each distance once");

        // An offset that does not move the guide at all is refused rather than stacking a copy on it.
        s.execute("guide.add", &json!({"orientation": "vertical", "position": 7.0})).unwrap();
        assert!(s.execute("edit.stepAndRepeat", &json!({"count": 3, "dx": 0.0, "dy": 10.0})).is_err());
        assert_eq!(positions(&s, Orientation::Vertical), vec![100.0, 7.0]);

        // A copy of a spread guide stays a spread guide.
        s.execute("guide.add", &json!({"orientation": "vertical", "position": 5.0, "spreadGuide": true})).unwrap();
        s.execute("edit.stepAndRepeat", &json!({"count": 1, "dx": 5.0})).unwrap();
        let copies: Vec<bool> =
            s.doc().unwrap().doc.spreads[0].pages[0].guides.iter().filter(|g| g.position == 5.0 || g.position == 10.0).map(|g| g.spread).collect();
        assert_eq!(copies, vec![true, true]);

        // Naming objects keeps the object path: a guide selected beside them is left where it is.
        let frame = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap();
        let before = s.doc().unwrap().doc.spreads[0].pages[0].guides.len();
        assert_eq!(s.execute("edit.stepAndRepeat", &json!({"ids": [frame], "count": 1, "dx": 20.0})).unwrap()["created"], 1);
        assert_eq!(s.doc().unwrap().doc.spreads[0].pages[0].guides.len(), before, "the selected guide is untouched");
        s.execute("guide.add", &json!({"orientation": "vertical", "position": 999_990.0})).unwrap();
        let antes = positions(&s, Orientation::Vertical);
        assert!(s.execute("edit.stepAndRepeat", &json!({"count": 2, "dx": 10.0})).is_err(), "a copy past the guide range is refused");
        assert_eq!(positions(&s, Orientation::Vertical), antes, "the first copy fitted and the second did not: neither is left behind");
    }

    #[test]
    fn step_repeat_validates_counts_and_offsets() {
        assert_eq!(step_repeat_offsets(&json!({"count": MAX_STEP_REPEAT_COPIES})).unwrap().len(), MAX_STEP_REPEAT_COPIES as usize);
        assert_eq!(step_repeat_offsets(&json!({"rows": 25, "columns": 40})).unwrap().len(), 999);
        assert!(step_repeat_offsets(&json!({"count": MAX_STEP_REPEAT_COPIES + 1})).is_err());
        assert!(step_repeat_offsets(&json!({"rows": 500, "columns": 3})).is_err());
        assert!(step_repeat_offsets(&json!({"rows": 3})).is_err());
        assert!(step_repeat_offsets(&json!({"count": 2, "dx": f64::MAX})).is_err());
    }

    #[test]
    fn step_repeat_counts_unique_items_and_group_contents() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = ItemId(s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap());
        let b = ItemId(s.execute("frame.create", &json!({"rect": [20, 0, 30, 10]})).unwrap()["id"].as_u64().unwrap());
        let c = ItemId(s.execute("frame.create", &json!({"rect": [40, 0, 50, 10]})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        assert_eq!(checked_step_repeat_targets(d, &[a, a], 2, 2).unwrap(), vec![a]);
        assert!(checked_step_repeat_targets(d, &[a, b, c], 1, 2).is_err());
        assert_eq!(s.execute("edit.stepAndRepeat", &json!({"ids": [a.0, a.0], "count": 1})).unwrap()["created"], 1);

        let group = ItemId(s.execute("object.group", &json!({"ids": [a.0, b.0]})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        assert_eq!(checked_step_repeat_targets(d, &[group, group, a], 1, 3).unwrap(), vec![group]);
        assert!(checked_step_repeat_targets(d, &[group, a], 1, 2).is_err());
        assert_eq!(s.execute("edit.stepAndRepeat", &json!({"ids": [group.0, a.0], "count": 1})).unwrap()["created"], 1);
    }
}

#[cfg(test)]
mod polygon_tests {
    use super::*;

    #[test]
    fn polygon_settings_make_stars() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("tool.polygonSettings", &json!({"sides": 5, "starInset": 50})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "shape": "polygon"})).unwrap()["id"].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        let it = d.item(ItemId(id)).unwrap();
        // A 5-point star has 10 vertices, fitted to the rect.
        assert_eq!(it.path.subpaths[0].anchors.len(), 10);
        let b = it.bounds();
        assert!((b.x0 - 100.0).abs() < 1e-6 && (b.y1 - 200.0).abs() < 1e-6, "{b:?}");
        // Explicit parameters win over the settings.
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 50, 50], "shape": "polygon", "sides": 3, "starInset": 0})).unwrap()["id"]
            .as_u64()
            .unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.subpaths[0].anchors.len(), 3);
    }

    #[test]
    fn polygon_sides_clamp_before_narrowing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("tool.polygonSettings", &json!({"sides": 4294967301u64})).unwrap();
        assert_eq!(r["sides"], 100);
        let r = s.execute("tool.polygonSettings", &json!({"sides": 4294967297u64})).unwrap();
        assert_eq!(r["sides"], 100);
        let id =
            s.execute("frame.create", &json!({"rect": [0, 0, 50, 50], "shape": "polygon", "sides": 4294967301u64, "starInset": 0})).unwrap()["id"]
                .as_u64()
                .unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.subpaths[0].anchors.len(), 100);
    }
}

#[cfg(test)]
mod scale_tests {
    use super::*;

    #[test]
    fn scale_strokes_and_dimensions_with_stroke() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        s.execute("object.stroke", &json!({"weight": 4, "swatch": "[Black]"})).unwrap();
        let weight = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().stroke.weight;
        let bounds = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().bounds();
        s.execute("transform.scale", &json!({"sx": 2.0})).unwrap();
        assert_eq!(weight(&s), 8.0);
        assert_eq!(bounds(&s), Rect::new(50.0, 75.0, 250.0, 175.0));
        s.execute("prefs.set", &json!({"scaleStrokes": false})).unwrap();
        s.execute("transform.scale", &json!({"sx": 0.5})).unwrap();
        assert_eq!(weight(&s), 8.0);
        assert!(s.execute("prefs.set", &json!({"nope": 1})).is_err());
        // Width 108 with an 8 pt centred stroke: the path is 100 wide.
        s.execute("transform.set", &json!({"width": 108})).unwrap();
        assert!((bounds(&s).width() - 100.0).abs() < 1e-9, "{:?}", bounds(&s));
        s.execute("prefs.set", &json!({"dimensionsIncludeStroke": false})).unwrap();
        s.execute("transform.set", &json!({"width": 120})).unwrap();
        assert!((bounds(&s).width() - 120.0).abs() < 1e-9);
    }

    fn text_frame(s: &mut Session, rect: [f64; 4], text: &str) -> (ItemId, StoryId) {
        let r = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap();
        (ItemId(r["id"].as_u64().unwrap()), StoryId(r["story"].as_u64().unwrap()))
    }

    fn props_at(s: &Session, story: StoryId, pos: usize) -> (designcraft_doc::ParaProps, designcraft_doc::CharProps) {
        let d = &s.doc().unwrap().doc;
        let st = d.story(story).unwrap();
        let (pp, base) = d.styles.resolve_para(&st.paras[st.para_at(pos)]);
        (pp, d.styles.resolve_char(&base, st.char_format_at(pos)))
    }

    /// InDesign's default When Scaling: Apply to Content: Cmd+Shift-dragging a text frame's handle
    /// sets the text larger and leaves the frame at 100% (Dansky's Exclude Overlap tutorial, 2:16).
    #[test]
    fn scaling_a_text_frame_scales_its_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let (f, story) = text_frame(&mut s, [100.0, 100.0, 300.0, 200.0], "Learn\nmore");
        s.execute("text.select", &json!({"story": story.0, "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20, "leading": {"kind": "points", "value": 24}, "baselineShift": 2, "tracking": -50}}))
            .unwrap();
        s.execute("type.para", &json!({"attrs": {"leftIndent": 4, "spaceAfter": 6}})).unwrap();
        s.execute("edit.deselectAll", &json!({})).unwrap();
        // The handle drag: from the top-left, twice as wide and high.
        s.execute("transform.resize", &json!({"ids": [f.0], "from": [100, 100, 300, 200], "to": [100, 100, 500, 300], "content": true})).unwrap();
        let (pp, cp) = props_at(&s, story, 0);
        assert_eq!(
            (cp.size, cp.leading, cp.baseline_shift, cp.tracking, cp.h_scale),
            (40.0, designcraft_doc::Leading::Points(48.0), 4.0, -50.0, 1.0)
        );
        assert_eq!((pp.left_indent, pp.space_after), (8.0, 12.0));
        // The second paragraph's size came from the paragraph style: it is set too.
        assert_eq!(props_at(&s, story, 7).1.size, 24.0);
        let it = s.doc().unwrap().doc.item(f).unwrap().clone();
        assert_eq!(it.bounds(), Rect::new(100.0, 100.0, 500.0, 300.0));
        let scale = s.execute("transform.info", &json!({"ids": [f.0]})).unwrap();
        assert_eq!((scale["scaleX"].as_f64(), scale["scaleY"].as_f64()), (Some(100.0), Some(100.0)), "{scale}");
        // Wider than high: the horizontal scale takes the difference.
        s.execute("transform.scale", &json!({"ids": [f.0], "sx": 1.0, "sy": 0.5})).unwrap();
        let (_, cp) = props_at(&s, story, 0);
        assert_eq!((cp.size, cp.h_scale), (20.0, 2.0));
        // The Transform panel's scale fields do the same, and show 100% afterwards.
        s.execute("transform.set", &json!({"ids": [f.0], "scaleX": 50, "scaleY": 50})).unwrap();
        assert_eq!(props_at(&s, story, 0).1.size, 10.0);
        // One undo step.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(props_at(&s, story, 0).1.size, 20.0);
    }

    /// A threaded story, a rotated scale and a flip keep the old behaviour: the frame is
    /// transformed as a whole and the text keeps its size.
    #[test]
    fn threaded_and_flipped_text_frames_scale_as_a_whole() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let (a, story) = text_frame(&mut s, [100.0, 100.0, 200.0, 140.0], "Some threaded text");
        let (b, _) = text_frame(&mut s, [100.0, 200.0, 200.0, 240.0], "");
        s.execute("text.thread", &json!({"from": a.0, "to": b.0})).unwrap();
        s.execute("transform.scale", &json!({"ids": [a.0], "sx": 2.0})).unwrap();
        assert_eq!(props_at(&s, story, 0).1.size, 12.0);
        let (c, story) = text_frame(&mut s, [300.0, 100.0, 400.0, 140.0], "Flip");
        s.execute("transform.scale", &json!({"ids": [c.0], "sx": -1.0, "sy": 1.0})).unwrap();
        assert_eq!(props_at(&s, story, 0).1.size, 12.0);
        assert!(s.doc().unwrap().doc.item(c).unwrap().xf.as_coeffs()[0] < 0.0);
        // A frame holding a table: the table would keep its size while the text grew.
        let (t, story) = text_frame(&mut s, [300.0, 300.0, 500.0, 500.0], "Grid");
        s.execute("text.select", &json!({"story": story.0, "anchor": 4, "focus": 4})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s.execute("transform.scale", &json!({"ids": [t.0], "sx": 2.0})).unwrap();
        assert_eq!(props_at(&s, story, 0).1.size, 12.0);
        assert!((s.doc().unwrap().doc.item(t).unwrap().xf.as_coeffs()[0] - 2.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod gradient_tests {
    use super::*;

    #[test]
    fn gradient_tool_vector_and_unnamed_gradients() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let swatches = |s: &Session| s.doc().unwrap().doc.swatches.len();
        let n = swatches(&s);
        // The default White→Black gradient, dragged from the left edge to the middle.
        let r = s.execute("object.gradient", &json!({"from": [100, 150], "to": [200, 150]})).unwrap();
        assert_eq!(r["kind"], "linear");
        assert_eq!(r["stops"][1]["color"], "#000000");
        assert_eq!(swatches(&s), n + 1, "an unnamed gradient");
        let fill = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().fill.clone();
        assert_eq!(fill(&s).gradient_vector, Some([100.0, 150.0, 200.0, 150.0]));
        // Same gradient again: no new swatch. Reverse / radial: a new unnamed gradient.
        s.execute("object.gradient", &json!({})).unwrap();
        assert_eq!(swatches(&s), n + 1);
        let r = s.execute("object.gradient", &json!({"kind": "radial", "reverse": true})).unwrap();
        assert_eq!(r["kind"], "radial");
        assert_eq!(r["stops"][0]["color"], "#000000");
        let r = s
            .execute(
                "object.gradient",
                &json!({"stops": [{"location": 0, "color": "#ff0000"}, {"location": 60, "color": "#0000ff", "midpoint": 30}]}),
            )
            .unwrap();
        assert_eq!(r["stops"][1]["location"], 60.0);
        assert_eq!(r["stops"][1]["midpoint"], 30.0);
        assert!(s.execute("object.gradient", &json!({"stops": [{"location": 0, "color": "#ff0000"}]})).is_err());
        // Scaling moves the vector with the shape.
        s.execute("transform.scale", &json!({"sx": 2.0})).unwrap();
        assert_eq!(fill(&s).gradient_vector, Some([0.0, 150.0, 200.0, 150.0]));
        // An angle replaces the vector.
        s.execute("object.gradient", &json!({"angle": 90})).unwrap();
        assert_eq!(fill(&s).gradient_vector, None);
        assert_eq!(fill(&s).gradient_angle, Some(90.0));
    }

    /// A pasted SVG radial gradient's ellipse proportions follow the object when it's scaled, and
    /// the Gradient Swatch tool's own vector puts the box's proportions back.
    #[test]
    fn a_pasted_radial_gradients_ellipse_survives_scaling() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        s.execute("object.gradient", &json!({"kind": "radial", "from": [200, 150], "to": [250, 150]})).unwrap();
        let fill = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().fill.clone();
        // A circle on a box of another shape, as a pasted SVG gradient has it.
        let mut f = fill(&s);
        f.radial_aspect = Some(1.0);
        if let Some(it) = Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id) {
            it.fill = f;
        }
        assert_eq!(fill(&s).radial_aspect, Some(1.0));
        // Twice as wide and no taller: the ellipse's height is half its width.
        s.execute("transform.scale", &json!({"ids": [id.0], "sx": 2.0, "sy": 1.0})).unwrap();
        let k = fill(&s).radial_aspect.unwrap_or(0.0);
        assert!((k - 0.5).abs() < 1e-9, "{k}");
        s.execute("object.gradient", &json!({"from": [100, 150], "to": [200, 150]})).unwrap();
        assert_eq!(fill(&s).radial_aspect, None, "the tool's vector stretches with the box");
    }

    #[test]
    fn swatches_dropped_on_stops_keep_their_cmyk() {
        use designcraft_color::Color;
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [100, 100, 300, 200]})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        // LYH Studio episode 6: magenta on the left stop, cyan dropped at 68.636 %, a grey third.
        let r = s
            .execute(
                "object.gradient",
                &json!({"stops": [
                    {"location": 0, "swatch": "C=0 M=100 Y=0 K=0"},
                    {"location": 68.636, "swatch": "C=100 M=0 Y=0 K=0"},
                    {"location": 100, "color": {"gray": 25}}
                ]}),
            )
            .unwrap();
        let d = &s.doc().unwrap().doc;
        let g = designcraft_color::swatch::resolve_gradient(&d.swatches, r["swatch"].as_str().unwrap()).unwrap();
        assert_eq!(d.item(id).unwrap().fill.swatch, r["swatch"].as_str().unwrap());
        assert_eq!(g.stops[0].color, Color::cmyk(0.0, 1.0, 0.0, 0.0));
        assert_eq!(g.stops[1].color, Color::cmyk(1.0, 0.0, 0.0, 0.0));
        assert!((g.stops[1].offset - 0.68636).abs() < 1e-6);
        assert_eq!(g.stops[2].color, Color::gray(0.25));
        // Not a colour: refused, nothing changes.
        for bad in ["[None]", "Missing", r["swatch"].as_str().unwrap()] {
            let p = json!({"stops": [{"location": 0, "swatch": bad}, {"location": 100, "color": "#000000"}]});
            assert!(s.execute("object.gradient", &p).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod reference_point_tests {
    use super::*;

    #[test]
    fn rotate_and_flip_turn_about_the_reference_point() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap());
        let item = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().clone();
        // 90° counterclockwise about the top-left: that corner stays, the frame swings up.
        s.execute("transform.rotate", &json!({"angle": 90, "ref": 0, "ids": [id.0]})).unwrap();
        let it = item(&s);
        assert!((it.xf * Point::new(100.0, 100.0) - Point::new(100.0, 100.0)).hypot() < 1e-9, "{:?}", it.xf);
        let b = it.bounds();
        assert!((b.x0 - 100.0).abs() < 1e-9 && (b.y0 - 0.0).abs() < 1e-9 && (b.x1 - 150.0).abs() < 1e-9 && (b.y1 - 100.0).abs() < 1e-9, "{b:?}");
        // Flip horizontally about the right edge's middle: the frame lands to the right of it.
        s.execute("transform.flip", &json!({"axis": "horizontal", "ref": 5, "ids": [id.0]})).unwrap();
        let b = item(&s).bounds();
        assert!((b.x0 - 150.0).abs() < 1e-9 && (b.x1 - 200.0).abs() < 1e-9 && (b.y0 - 0.0).abs() < 1e-9, "{b:?}");
    }

    #[test]
    fn rotating_uneven_objects_keeps_the_rotation_center_fixed() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let anchors = |s: &Session, id: ItemId| -> Vec<Point> {
            let it = s.doc().unwrap().doc.item(id).unwrap();
            it.path.subpaths.iter().flat_map(|sp| sp.anchors.iter().map(|a| it.xf * a.p)).collect()
        };

        // 3-sided polygon: 12 x 30° rotations return every vertex to its start, and Clear restores it too.
        let tri = ItemId(
            s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "shape": "polygon", "sides": 3, "content": "unassigned"})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let tri_start = anchors(&s, tri);
        let tri_center = Point::new(150.0, 150.0);
        for _ in 0..12 {
            s.execute("transform.rotate", &json!({"angle": 30, "ids": [tri.0]})).unwrap();
            let it = s.doc().unwrap().doc.item(tri).unwrap();
            assert!((it.transform_bounds_under(Affine::IDENTITY).center() - tri_center).hypot() < 1e-9);
        }
        for (got, want) in anchors(&s, tri).iter().zip(&tri_start) {
            assert!((*got - *want).hypot() < 1e-6, "polygon drifted: {got:?} != {want:?}");
        }
        s.execute("transform.rotate", &json!({"angle": 45, "ids": [tri.0]})).unwrap();
        s.execute("transform.clear", &json!({"ids": [tri.0]})).unwrap();
        for (got, want) in anchors(&s, tri).iter().zip(&tri_start) {
            assert!((*got - *want).hypot() < 1e-6, "clear shifted polygon: {got:?} != {want:?}");
        }

        // Irregular L-shaped path: +35°, +55°, -90° returns to the exact starting position.
        let lshape = ItemId(
            s.execute(
                "path.create",
                &json!({
                    "anchors": [
                        {"p": [100, 100]},
                        {"p": [200, 100]},
                        {"p": [200, 120]},
                        {"p": [120, 120]},
                        {"p": [120, 200]},
                        {"p": [100, 200]}
                    ],
                    "closed": true
                }),
            )
            .unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let l_start = anchors(&s, lshape);
        for angle in [35.0, 55.0, -90.0] {
            s.execute("transform.rotate", &json!({"angle": angle, "ids": [lshape.0]})).unwrap();
        }
        for (got, want) in anchors(&s, lshape).iter().zip(&l_start) {
            assert!((*got - *want).hypot() < 1e-6, "path drifted: {got:?} != {want:?}");
        }

        // Uneven group: both transform.rotate and transform.set keep its centre fixed.
        let big = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let small = s.execute("frame.create", &json!({"rect": [200, 100, 220, 120], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let grp = ItemId(s.execute("object.group", &json!({"ids": [big, small]})).unwrap()["id"].as_u64().unwrap());
        let grp_bounds0 = s.doc().unwrap().doc.item(grp).unwrap().bounds();
        let grp_center = grp_bounds0.center();
        for angle in [45.0, 45.0, -90.0] {
            s.execute("transform.rotate", &json!({"angle": angle, "ids": [grp.0]})).unwrap();
            let it = s.doc().unwrap().doc.item(grp).unwrap();
            assert!((it.transform_bounds_under(Affine::IDENTITY).center() - grp_center).hypot() < 1e-9);
        }
        let b = s.doc().unwrap().doc.item(grp).unwrap().bounds();
        assert!((b.x0 - grp_bounds0.x0).abs() < 1e-6 && (b.y0 - grp_bounds0.y0).abs() < 1e-6, "{b:?} != {grp_bounds0:?}");
        for rot in [45.0, 90.0, 0.0] {
            s.execute("transform.set", &json!({"rotation": rot, "ref": 4, "ids": [grp.0]})).unwrap();
            let it = s.doc().unwrap().doc.item(grp).unwrap();
            assert!((it.transform_bounds_under(Affine::IDENTITY).center() - grp_center).hypot() < 1e-9);
        }
        let b = s.doc().unwrap().doc.item(grp).unwrap().bounds();
        assert!((b.x0 - grp_bounds0.x0).abs() < 1e-6 && (b.y0 - grp_bounds0.y0).abs() < 1e-6, "{b:?} != {grp_bounds0:?}");
    }

    #[test]
    fn explicit_edge_reference_and_scale_inverse_stay_accurate_on_rotated_uneven_shapes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let anchors = |s: &Session, id: ItemId| -> Vec<Point> {
            let it = s.doc().unwrap().doc.item(id).unwrap();
            it.path.subpaths.iter().flat_map(|sp| sp.anchors.iter().map(|a| it.xf * a.p)).collect()
        };

        // Right triangle rotated 45° CW: geometric bottom-centre (ref=7) is (50, 50), not the
        // transformed inner-rect bottom (~120.71). Rotating about ref=7 keeps that geometric point fixed.
        let rtri = ItemId(
            s.execute("path.create", &json!({"anchors": [{"p": [0, 0]}, {"p": [100, 0]}, {"p": [0, 100]}], "closed": true})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        s.execute("transform.rotate", &json!({"angle": -45, "ids": [rtri.0]})).unwrap();
        let bottom_before = designcraft_geom::reference_point(s.doc().unwrap().doc.item(rtri).unwrap().bounds(), 7);
        assert!((bottom_before - Point::new(50.0, 50.0)).hypot() < 1e-6, "{bottom_before:?}");
        let xf_before = s.doc().unwrap().doc.item(rtri).unwrap().xf;
        let inner_at_bottom = xf_before.inverse() * bottom_before;
        s.execute("transform.rotate", &json!({"angle": 30, "ref": 7, "ids": [rtri.0]})).unwrap();
        let xf_after = s.doc().unwrap().doc.item(rtri).unwrap().xf;
        assert!(((xf_after * inner_at_bottom) - bottom_before).hypot() < 1e-6, "ref=7 did not stay pinned at geometric bottom-centre");

        // Rotated unassigned triangle: non-uniform and uniform scale/inverse pairs return every vertex
        // to its pre-scale position without drifting when scale_item bakes the path.
        let tri = ItemId(
            s.execute("path.create", &json!({"anchors": [{"p": [50, 0]}, {"p": [100, 100]}, {"p": [0, 100]}], "closed": true})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        s.execute("transform.rotate", &json!({"angle": 45, "ids": [tri.0]})).unwrap();
        let before_scale = anchors(&s, tri);
        for (sx, sy) in [(2.0, 1.0), (0.5, 1.0), (2.0, 2.0), (0.5, 0.5)] {
            s.execute("transform.scale", &json!({"sx": sx, "sy": sy, "ids": [tri.0]})).unwrap();
        }
        for (got, want) in anchors(&s, tri).iter().zip(&before_scale) {
            assert!((*got - *want).hypot() < 1e-6, "scale/inverse drifted: {got:?} != {want:?}");
        }

        // Multi-selection of a rotated triangle enclosed in a square: the geometric outline union
        // follows the square so rotating and reversing restores both objects without drift.
        let inner_tri = ItemId(
            s.execute("path.create", &json!({"anchors": [{"p": [0, 0]}, {"p": [100, 0]}, {"p": [0, 100]}], "closed": true})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let angle = 53.13010235415598_f64;
        s.execute("transform.rotate", &json!({"angle": -angle, "ids": [inner_tri.0]})).unwrap();
        let sq = ItemId(s.execute("frame.create", &json!({"rect": [-25, -90, 125, 60], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap());
        let tri_before = anchors(&s, inner_tri);
        let sq_before = anchors(&s, sq);
        s.execute("transform.rotate", &json!({"angle": -angle, "ids": [inner_tri.0, sq.0]})).unwrap();
        s.execute("transform.rotate", &json!({"angle": angle, "ids": [inner_tri.0, sq.0]})).unwrap();
        for (got, want) in anchors(&s, inner_tri).iter().zip(&tri_before).chain(anchors(&s, sq).iter().zip(&sq_before)) {
            assert!((*got - *want).hypot() < 1e-6, "multi-selection rotated and reversed drifted: {got:?} != {want:?}");
        }
    }
}

#[cfg(test)]
mod again_tests {
    use super::*;

    /// `own`: a turned frame resizes along its own axes: its path grows, its rotation stays.
    #[test]
    fn a_turned_frame_resizes_along_its_own_axes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap());
        s.execute("transform.rotate", &json!({"angle": 30})).unwrap();
        let before = s.doc().unwrap().doc.item(id).unwrap().clone();
        let own = before.inner_bounds();
        let wider = designcraft_geom::Rect::new(own.x0, own.y0, own.x0 + own.width() * 2.0, own.y1);
        let r = |r: designcraft_geom::Rect| json!([r.x0, r.y0, r.x1, r.y1]);
        s.execute("transform.resize", &json!({"from": r(own), "to": r(wider), "own": true})).unwrap();
        let it = s.doc().unwrap().doc.item(id).unwrap().clone();
        assert_eq!(it.xf, before.xf, "the rotation (and position) stay");
        let b = it.inner_bounds();
        assert!((b.width() - own.width() * 2.0).abs() < 1e-6 && (b.height() - own.height()).abs() < 1e-6, "{b:?}");
        // The fixed side stays where it was on the spread.
        let p = designcraft_geom::Point::new;
        assert!(((it.xf * p(b.x0, b.y0)) - (before.xf * p(own.x0, own.y0))).hypot() < 1e-6);
    }

    /// `own` on a turned frame holding pasted-in objects: the frame resizes, they keep their size.
    #[test]
    fn a_turned_frame_with_pasted_in_objects_resizes_its_path_only() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let inside = s.execute("frame.create", &json!({"rect": [120, 110, 160, 140]})).unwrap()["id"].as_u64().unwrap();
        let id = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap());
        s.execute("selection.set", &json!({"ids": [inside]})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
        s.execute("edit.pasteInto", &json!({})).unwrap();
        s.execute("transform.rotate", &json!({"angle": 30})).unwrap();
        let before = s.doc().unwrap().doc.item(id).unwrap().clone();
        let child = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().children().first().unwrap().bounds();
        let child_before = child(&s);
        let own = before.inner_bounds();
        let wider = designcraft_geom::Rect::new(own.x0, own.y0, own.x0 + own.width() * 2.0, own.y1);
        let r = |r: designcraft_geom::Rect| json!([r.x0, r.y0, r.x1, r.y1]);
        s.execute("transform.resize", &json!({"from": r(own), "to": r(wider), "own": true})).unwrap();
        let it = s.doc().unwrap().doc.item(id).unwrap().clone();
        assert_eq!(it.xf, before.xf, "the frame's transform stays");
        assert!((it.inner_bounds().width() - own.width() * 2.0).abs() < 1e-6, "{:?}", it.inner_bounds());
        assert_eq!(child(&s), child_before, "the pasted-in object keeps its size and place");
    }

    #[test]
    fn transform_again_sequence_and_clear() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = ItemId(s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap());
        let b = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().bounds();
        assert!(s.execute("transform.again", &json!({})).is_err());
        s.execute("transform.move", &json!({"dx": 10, "dy": 0})).unwrap();
        s.execute("transform.again", &json!({})).unwrap();
        assert_eq!(b(&s).x0, 120.0);
        s.execute("transform.rotate", &json!({"angle": 90})).unwrap();
        // Sequence: move 10 then rotate 90 again.
        s.execute("transform.again", &json!({"sequence": true})).unwrap();
        // The 100×50 frame is now 180° round from where it started: still 100 wide.
        assert!((b(&s).width() - 100.0).abs() < 1e-6, "{:?}", b(&s));
        // Clear Transformations: 180° in total → upright again, same centre.
        let c = b(&s).center();
        s.execute("transform.clear", &json!({})).unwrap();
        let it = s.doc().unwrap().doc.item(id).unwrap().clone();
        assert_eq!(it.xf.as_coeffs()[..4], [1.0, 0.0, 0.0, 1.0]);
        assert!((it.bounds().center() - c).hypot() < 1e-6);
        assert!((it.bounds().width() - 100.0).abs() < 1e-6);
        // Step and repeat via Transform Again on a moved copy.
        let n = s.doc().unwrap().doc.spreads[0].items.len();
        s.execute("transform.move", &json!({"dx": 0, "dy": 60, "copy": true})).unwrap();
        s.execute("transform.again", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.spreads[0].items.len(), n + 2);
        let ys: Vec<f64> = d.spreads[0].items.iter().skip(n).map(|i| i.bounds().y0.round()).collect();
        assert_eq!(ys[1] - ys[0], 60.0, "{ys:?}");
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn script_label_alt_text_and_group_transparency() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [60, 10, 90, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.label", &json!({"label": "price", "ids": [a, b]})).unwrap();
        s.execute("object.altText", &json!({"text": "A red square", "ids": [a]})).unwrap();
        assert_eq!(s.execute("object.findByLabel", &json!({"label": "price"})).unwrap()["ids"], json!([a, b]));
        assert_eq!(s.execute("object.findByLabel", &json!({"label": "nope"})).unwrap()["ids"], json!([]));
        assert_eq!(s.doc().unwrap().doc.item(ItemId(a)).unwrap().alt_text, "A red square");
        s.execute("object.transparencyGroup", &json!({"knockout": true, "ids": [b]})).unwrap();
        let it = s.doc().unwrap().doc.item(ItemId(b)).unwrap().clone();
        assert!(it.knockout && !it.isolate);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().doc.item(ItemId(b)).unwrap().knockout);
    }
}

#[cfg(test)]
mod light_tests {
    use super::*;

    /// The shadow and glow commands take a blend mode by name.
    #[test]
    fn shadow_and_glow_commands_take_a_blend_mode() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.dropShadow", &json!({"on": true, "mode": "screen", "ids": [id]})).unwrap();
        s.execute("object.innerShadow", &json!({"on": true, "mode": "overlay", "ids": [id]})).unwrap();
        s.execute("object.outerGlow", &json!({"on": true, "mode": "normal", "ids": [id]})).unwrap();
        let fx = s.doc().unwrap().doc.item(ItemId(id)).unwrap().effects.clone();
        assert_eq!(fx.drop_shadow.mode, BlendMode::Screen);
        assert_eq!(fx.inner_shadow.mode, BlendMode::Overlay);
        assert_eq!(fx.outer_glow.mode, BlendMode::Normal);
        let before = s.doc().unwrap().doc.clone();
        for cmd in ["object.dropShadow", "object.innerShadow", "object.outerGlow"] {
            for mode in [json!("multply"), json!(3)] {
                let e = s.execute(cmd, &json!({"on": true, "mode": mode, "ids": [id]})).unwrap_err();
                assert!(e.to_string().contains("unknown blend mode"), "{cmd}: {e}");
            }
        }
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
        s.execute("object.dropShadow", &json!({"mode": null, "ids": [id]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(ItemId(id)).unwrap().effects.drop_shadow.mode, BlendMode::Screen, "null keeps the mode");
    }

    #[test]
    fn global_light_moves_shadows_that_use_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.dropShadow", &json!({"on": true, "angle": 45, "ids": [a]})).unwrap();
        let angle = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let ds = &d.item(ItemId(a)).unwrap().effects.drop_shadow;
            d.light_angle(ds.angle, ds.global_light)
        };
        s.execute("object.globalLight", &json!({"angle": 200})).unwrap();
        assert_eq!(angle(&s), 45.0, "own angle");
        s.execute("object.dropShadow", &json!({"globalLight": true, "on": true, "ids": [a]})).unwrap();
        assert_eq!(angle(&s), -160.0, "normalised to -180..180");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(angle(&s), 45.0);
    }

    /// The Effects dialog's Angle with Use Global Light on changes the global light, with the
    /// effects, in one undo step.
    #[test]
    fn effects_sets_the_global_light_with_the_effects() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [60, 10, 90, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.dropShadow", &json!({"on": true, "globalLight": true, "ids": [b]})).unwrap();
        let before = s.doc().unwrap().doc.settings.global_light;
        s.execute("object.effects", &json!({"ids": [a], "effects": {"dropShadow": {"on": true, "globalLight": true}}, "globalLight": 30})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.settings.global_light, 30.0);
        let other = &d.item(ItemId(b)).unwrap().effects.drop_shadow;
        assert_eq!(d.light_angle(other.angle, other.global_light), 30.0, "every shadow on Global Light follows");
        assert!(s.execute("object.effects", &json!({"ids": [a], "globalLight": "up"})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.global_light, before, "one undo step");
    }
}

#[cfg(test)]
mod transform_values_tests {
    use super::*;

    #[test]
    fn absolute_rotation_shear_and_totals() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap();
        let info = |s: &mut Session, id: u64| s.execute("transform.info", &json!({"ids": [id]})).unwrap();
        let centre = |s: &Session| s.doc().unwrap().doc.item(ItemId(a)).unwrap().bounds().center();
        let c0 = centre(&s);
        s.execute("transform.set", &json!({"rotation": 30, "ids": [a]})).unwrap();
        s.execute("transform.set", &json!({"rotation": 30, "ids": [a]})).unwrap();
        assert_eq!(info(&mut s, a)["rotation"], 30.0, "absolute, not cumulative");
        assert!((centre(&s) - c0).hypot() < 1e-9, "about the centre reference point");
        s.execute("transform.set", &json!({"shear": 20, "ids": [a]})).unwrap();
        let i = info(&mut s, a);
        assert_eq!((i["rotation"].as_f64(), i["shear"].as_f64()), (Some(30.0), Some(20.0)));
        assert_eq!(i["scaleX"], 100.0);
        // Nested: a group rotated 10° around the rotated frame.
        let b = s.execute("frame.create", &json!({"rect": [300, 100, 350, 150]})).unwrap()["id"].as_u64().unwrap();
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.rotate", &json!({"angle": 10, "ids": [g]})).unwrap();
        assert_eq!(info(&mut s, a)["rotation"], 40.0, "totals");
        s.execute("prefs.set", &json!({"transformationsAreTotals": false})).unwrap();
        assert_eq!(info(&mut s, a)["rotation"], 30.0, "relative to the group");
        s.execute("transform.set", &json!({"rotation": 0, "shear": 0, "ids": [a]})).unwrap();
        s.execute("prefs.set", &json!({"transformationsAreTotals": true})).unwrap();
        assert_eq!(info(&mut s, a)["rotation"], 10.0);
        // Scale is relative to what's shown: a frame always shows 100%.
        s.execute("transform.set", &json!({"scaleX": 200, "ids": [b]})).unwrap();
        assert_eq!(info(&mut s, b)["scaleX"], 100.0);
    }
}

#[cfg(test)]
mod attributes_tests {
    use super::*;

    #[test]
    fn attributes_panel_flags() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.attributes", &json!({"overprintFill": true, "overprintGap": true, "nonprinting": true})).unwrap();
        let it = s.doc().unwrap().doc.item(ItemId(a)).unwrap().clone();
        assert!(it.fill.overprint && it.stroke.gap_overprint && it.nonprinting && !it.stroke.overprint);
        // IDML keeps them.
        let bytes = designcraft_idml::export_idml(&s.doc().unwrap().doc);
        let back = designcraft_idml::import_idml(&bytes).unwrap();
        let it = back.spreads.iter().flat_map(|sp| sp.items.iter()).find(|i| i.fill.overprint).expect("overprint fill survives");
        assert!(it.stroke.gap_overprint);
    }
}

#[cfg(test)]
mod fitting_tests {
    use super::*;

    #[test]
    fn inner_glow_bevel_and_satin_change_the_inside() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "C=100 M=0 Y=0 K=0", "ids": [id]})).unwrap();
        let shot = |s: &Session| {
            let d = s.doc().unwrap().doc.clone();
            let mut rr = designcraft_render::Renderer::new();
            rr.threads = 0;
            rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap()
        };
        let plain = shot(&s);
        // Inner glow (paper colour, screened): the edge lightens, the centre doesn't.
        s.execute("object.innerGlow", &json!({"ids": [id], "on": true, "size": 20})).unwrap();
        let g = shot(&s);
        assert!(g.pixel(103, 200)[0] > plain.pixel(103, 200)[0] + 30, "edge lighter");
        assert_eq!(g.pixel(200, 200), plain.pixel(200, 200));
        s.execute("object.innerGlow", &json!({"ids": [id], "on": false})).unwrap();
        // Bevel: lit and shaded sides differ.
        s.execute("object.bevel", &json!({"ids": [id], "on": true, "size": 20, "angle": 120, "globalLight": false})).unwrap();
        let b = shot(&s);
        let (top_left, bottom_right) = (b.pixel(104, 104), b.pixel(296, 296));
        assert!(top_left[1] as i32 > bottom_right[1] as i32 + 30, "{top_left:?} {bottom_right:?}");
        s.execute("object.bevel", &json!({"ids": [id], "on": false})).unwrap();
        // Satin darkens somewhere inside.
        s.execute("object.satin", &json!({"ids": [id], "on": true, "distance": 40, "size": 10})).unwrap();
        let st = shot(&s);
        let darker = (110..290)
            .step_by(10)
            .flat_map(|x| (110..290).step_by(10).map(move |y| (x, y)))
            .any(|(x, y)| (st.pixel(x, y)[1] as i32) < plain.pixel(x, y)[1] as i32 - 30);
        assert!(darker);
        s.execute("object.satin", &json!({"ids": [id], "on": false})).unwrap();
        // Directional feather: only the left edge fades.
        s.execute("object.directionalFeather", &json!({"ids": [id], "on": true, "widths": [0, 40, 0, 0]})).unwrap();
        let df = shot(&s);
        assert!(df.pixel(102, 200)[0] > 200, "left edge faded to paper: {:?}", df.pixel(102, 200));
        assert_eq!(df.pixel(298, 200), plain.pixel(298, 200), "right edge untouched");
        // A knockout group stays vector, as a knockout transparency group.
        let other = s.execute("frame.create", &json!({"rect": [400, 100, 450, 150]})).unwrap()["id"].clone();
        let other2 = s.execute("frame.create", &json!({"rect": [420, 120, 470, 170]})).unwrap()["id"].clone();
        let g = s.execute("object.group", &json!({"ids": [other, other2]})).unwrap()["id"].clone();
        s.execute("object.transparencyGroup", &json!({"ids": [g], "knockout": true})).unwrap();
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("1 object(s)")), "{r}");
        assert!(String::from_utf8_lossy(&super::super::file::base64_decode(r["base64"].as_str().unwrap())).contains("/K true"));
        // PDF export carries effects (as an image of the object).
        let r = s.execute("file.exportPdf", &json!({})).unwrap();
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("soft effects")), "{r}");
        let bytes = super::super::file::base64_decode(r["base64"].as_str().unwrap());
        assert!(String::from_utf8_lossy(&bytes).contains("/Subtype/Image"));
    }

    #[test]
    fn a_flat_line_resizes_along_its_length() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("line.create", &json!({"a": [100, 100], "b": [200, 100]})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.resize", &json!({"ids": [id], "from": [100, 100, 200, 100], "to": [100, 100, 300, 100]})).unwrap();
        let r = s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
        assert!((r.x0 - 100.0).abs() < 1e-9 && (r.x1 - 300.0).abs() < 1e-9 && (r.y0 - 100.0).abs() < 1e-9 && r.height().abs() < 1e-9, "{r:?}");
    }

    #[test]
    fn transform_resize_pins_unchanged_edge_across_clamp_and_flip() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 400, 300], "content": "text", "text": "Bottom anchored"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [id], "verticalJustification": "bottom"})).unwrap();
        let baselines = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(ItemId(id)).unwrap().text_frame().unwrap().story;
            s.cache.get(d, sid, None).frame(ItemId(id)).unwrap().lines.iter().map(|l| l.baseline).collect::<Vec<_>>()
        };
        let before_y = baselines(&s);
        // Dragging the top edge down while keeping room for the text leaves text and y1 fixed.
        s.execute("transform.resize", &json!({"ids": [id], "from": [100, 100, 400, 300], "to": [100, 200, 400, 300]})).unwrap();
        let mid = s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
        assert!((mid.y0 - 200.0).abs() < 1e-9 && (mid.y1 - 300.0).abs() < 1e-9, "{mid:?}");
        assert!((baselines(&s)[0] - before_y[0]).abs() < 1e-9);
        // Dragging near the bottom edge hits the 1e-3 clamp: y1 must stay pinned instead of drifting.
        s.execute("transform.resize", &json!({"ids": [id], "from": [100, 200, 400, 300], "to": [100, 299.99, 400, 300]})).unwrap();
        let tiny = s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
        assert!((tiny.y1 - 300.0).abs() < 1e-9, "bottom edge drifted under clamp: {tiny:?}");
        // Flipping the top edge past the bottom keeps the fixed bottom edge at y = 300.
        s.execute("transform.resize", &json!({"ids": [id], "from": [tiny.x0, tiny.y0, tiny.x1, tiny.y1], "to": [100, 340, 400, 300]})).unwrap();
        let flipped = s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
        assert!((flipped.y0 - 300.0).abs() < 1e-9 && (flipped.y1 - 340.0).abs() < 1e-9, "{flipped:?}");
        // Non-finite or overflowing target bounds are refused without changing the frame.
        assert!(s.execute("transform.resize", &json!({"ids": [id], "from": [100, 300, 400, 340], "to": [100, 1e308, 400, 340]})).is_err());
        assert!(s.execute("transform.resize", &json!({"ids": [id], "from": [100, 300, 400, 340], "to": [100, null, 400, 340]})).is_err());
        assert_eq!(s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds(), flipped);
    }

    #[test]
    fn live_distribute_spreads_objects_without_resizing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 120, 120]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [180, 100, 200, 120]})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.resize", &json!({"ids": [a, b], "from": [100, 100, 200, 120], "to": [100, 100, 300, 120], "distribute": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        let (ra, rb) = (d.item(ItemId(a)).unwrap().bounds(), d.item(ItemId(b)).unwrap().bounds());
        assert!((ra.width() - 20.0).abs() < 1e-9 && (rb.width() - 20.0).abs() < 1e-9, "sizes kept");
        assert!((ra.center().x - 120.0).abs() < 1e-9, "{ra:?}");
        assert!((rb.center().x - 280.0).abs() < 1e-9, "{rb:?}");
    }

    #[test]
    fn frame_fitting_options_align_crop_and_auto_fit() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // A 40×20 pt image placed into a 200×200 frame.
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
        let content = |s: &Session| {
            let it = s.doc().unwrap().doc.item(ItemId(f)).unwrap().clone();
            let Content::Graphic(g) = &it.content else { panic!("graphic") };
            it.xf.transform_rect_bbox(g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1)))
        };
        // Fit proportionally from the top-left: 200 wide, 100 high, against the top.
        s.execute("object.fittingOptions", &json!({"ids": [f], "fitting": "fitProportionally", "align": 0})).unwrap();
        let c = content(&s);
        assert!((c.x0 - 100.0).abs() < 1e-6 && (c.y0 - 100.0).abs() < 1e-6 && (c.width() - 200.0).abs() < 1e-6, "{c:?}");
        // Crop 10 pt on every side and fit again: the content spreads past the frame.
        s.execute("object.fittingOptions", &json!({"ids": [f], "fitting": "fitProportionally", "crop": 10, "align": 4})).unwrap();
        let c = content(&s);
        assert!((c.width() - 220.0).abs() < 1e-6, "{c:?}");
        // Auto-fit: resizing the frame refits the content.
        s.execute("object.fittingOptions", &json!({"ids": [f], "autoFit": true, "fitting": "fillProportionally", "crop": 0})).unwrap();
        s.execute("transform.resize", &json!({"from": [100, 100, 300, 300], "to": [100, 100, 500, 300], "ids": [f]})).unwrap();
        let c = content(&s);
        assert!((c.width() - 400.0).abs() < 1e-6, "fills the wider frame: {c:?}");
        // IDML keeps the options.
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
        let g = back.spreads.iter().flat_map(|sp| sp.items.iter()).find_map(|i| i.graphic().cloned()).unwrap();
        assert_eq!(g.auto_fit, designcraft_doc::Fitting::FillProportionally);
    }

    /// The W and H fields and a moved gap resize a frame as its handles do: with Auto-Fit on, the
    /// picture follows the frame.
    #[test]
    fn auto_fit_follows_the_width_and_height_fields_and_a_moved_gap() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        s.execute("frame.create", &json!({"rect": [100, 520, 700, 620]})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "p.png", "frame": f})).unwrap();
        s.execute("object.fittingOptions", &json!({"ids": [f], "autoFit": true, "fitting": "fillProportionally"})).unwrap();
        // Fill Proportionally: the picture covers the frame and meets it on one axis.
        let fills = |s: &Session| {
            let it = s.doc().unwrap().doc.item(ItemId(f)).unwrap().clone();
            let g = it.graphic().unwrap();
            let (fr, c) = (it.bounds(), it.xf.transform_rect_bbox(g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1))));
            let covers = c.x0 <= fr.x0 + 1e-6 && c.y0 <= fr.y0 + 1e-6 && c.x1 >= fr.x1 - 1e-6 && c.y1 >= fr.y1 - 1e-6;
            let meets = (c.width() - fr.width()).abs() < 1e-6 || (c.height() - fr.height()).abs() < 1e-6;
            covers && meets
        };
        assert!(fills(&s));
        s.execute("transform.set", &json!({"ids": [f], "width": 600, "ref": 0})).unwrap();
        assert!(fills(&s), "after the W field");
        s.execute("transform.set", &json!({"ids": [f], "height": 400, "ref": 0})).unwrap();
        assert!(fills(&s), "after the H field");
        s.execute("gap.move", &json!({"at": [400, 510], "delta": 60})).unwrap();
        assert!(fills(&s), "after moving the gap beside it");
    }

    /// Turning Auto-Fit off by itself keeps a moved picture where it is.
    #[test]
    fn auto_fit_off_alone_keeps_the_picture_position() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "p.png", "frame": f})).unwrap();
        s.execute("object.fittingOptions", &json!({"ids": [f], "autoFit": true, "fitting": "fitProportionally"})).unwrap();
        let xf = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().graphic().unwrap().xf;
        s.edit(|d, _| {
            if let Some(Content::Graphic(g)) = d.item_mut(ItemId(f)).map(|it| &mut it.content) {
                g.xf = designcraft_geom::Affine::translate((7.0, 9.0)) * g.xf;
            }
            Ok(Value::Null)
        })
        .unwrap();
        let moved = xf(&s);
        s.execute("object.fittingOptions", &json!({"ids": [f], "autoFit": false})).unwrap();
        assert_eq!(xf(&s), moved);
    }

    /// Clear Frame Fitting Options puts auto-fit, crop and the reference point back to their
    /// defaults and leaves the picture where it is.
    #[test]
    fn clear_fitting_options_resets_the_frames_options_and_keeps_the_picture() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "p.png", "frame": f})).unwrap();
        s.execute("object.fittingOptions", &json!({"ids": [f], "autoFit": true, "fitting": "fitProportionally", "crop": 10, "align": 0})).unwrap();
        let graphic = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().graphic().unwrap().clone();
        let before = graphic(&s);
        assert_ne!(before.auto_fit, designcraft_doc::Fitting::None);
        s.execute("object.clearFittingOptions", &json!({"ids": [f]})).unwrap();
        let g = graphic(&s);
        assert_eq!(g.auto_fit, designcraft_doc::Fitting::None);
        assert_eq!(g.crop, [0.0; 4]);
        assert_eq!(g.fit_align, 4, "the centre reference point");
        assert_eq!(g.xf, before.xf, "the picture stays where it is");
        let undo = s.doc().unwrap().history.undo.len();
        let r = s.execute("object.clearFittingOptions", &json!({"ids": [f]})).unwrap();
        assert_eq!((r["changed"].as_u64(), s.doc().unwrap().history.undo.len()), (Some(0), undo), "already clear: no change, no step");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(graphic(&s).crop, [10.0; 4], "one undo step");
        s.execute("object.lock", &json!({"ids": [f]})).unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        let r = s.execute("object.clearFittingOptions", &json!({"ids": [f]})).unwrap();
        assert_eq!(r["changed"], 0);
        assert_eq!(graphic(&s).crop, [10.0; 4], "a locked frame keeps its options");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo, "no empty undo step");
    }
}

#[cfg(test)]
mod primary_frame_tests {
    use super::*;

    #[test]
    fn toggle_primary_text_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 300], "content": "text", "text": "x", "caret": false})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("object.primaryTextFrame", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.primary_story.map(|x| x.0), Some(sid));
        s.execute("object.primaryTextFrame", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.settings.primary_story, None, "toggles off");
        let g = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].clone();
        assert!(s.execute("object.primaryTextFrame", &json!({"ids": [g]})).is_err());
    }
}

#[cfg(test)]
mod clipping_tests {
    use super::*;

    #[test]
    fn clipping_path_from_alpha_traces_the_shape() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // 40×40 image: an opaque disc on transparency.
        let mut px = vec![0u8; 40 * 40 * 4];
        for y in 0..40 {
            for x in 0..40 {
                let (dx, dy) = (x as f64 + 0.5 - 20.0, y as f64 + 0.5 - 20.0);
                if (dx * dx + dy * dy).sqrt() < 15.0 {
                    px[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4].copy_from_slice(&[200, 0, 0, 255]);
                }
            }
        }
        let png = designcraft_render::Rendered { width: 40, height: 40, pixels: px }.to_png();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 140, 140]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "disc.png", "frame": f})).unwrap();
        s.execute("object.clippingPath", &json!({"ids": [f], "tolerance": 0.5})).unwrap();
        let it = s.doc().unwrap().doc.item(ItemId(f)).unwrap().clone();
        let b = it.bounds();
        // The disc spans 5..35 of the 40 px image placed at 100..140.
        assert!((b.x0 - 105.0).abs() < 1.5 && (b.x1 - 135.0).abs() < 1.5, "{b:?}");
        assert_eq!(it.shape, Shape::Path);
        assert!(s.execute("object.clippingPath", &json!({"ids": [f], "threshold": 255})).is_err());
    }

    /// A placed PDF whose crop box is too large to trace is skipped, not traced from the whole page.
    #[test]
    fn clipping_path_skips_a_pdf_whose_crop_is_too_large_to_trace() {
        let content = "0 0 0 rg 10 10 50 50 re f";
        let objs = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[-30000 -30000 30000 30000]/CropBox[0 0 100 100]/Contents 4 0 R>>".into(),
            format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
        ];
        let mut bytes = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = bytes.len();
        bytes.extend_from_slice(b"xref\n0 5\n0000000000 65535 f\r\n");
        for at in offsets {
            bytes.extend_from_slice(format!("{at:010} 00000 n\r\n").as_bytes());
        }
        bytes.extend_from_slice(format!("trailer\n<</Size 5/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        let placed = s
            .execute("file.place", &json!({"base64": super::super::file::base64_encode(&bytes), "name": "wide.pdf", "frame": f, "pdfCrop": "media"}));
        assert!(placed.is_ok(), "{placed:?}");
        let before = s.doc().unwrap().doc.item(ItemId(f)).unwrap().shape;
        let e = s.execute("object.clippingPath", &json!({"ids": [f], "type": "alpha"}));
        assert!(e.is_err(), "the graphic is skipped, so there is nothing to trace: {e:?}");
        assert_eq!(s.doc().unwrap().doc.item(ItemId(f)).unwrap().shape, before, "the frame keeps its shape");
    }

    #[test]
    fn clipping_path_options_report_invert_and_remove_the_clip() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![255; 64] }.to_png();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 140, 140]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "white.png", "frame": f})).unwrap();
        let get = |s: &mut Session| s.execute("object.clippingPathOptions", &json!({"ids": [f]})).unwrap()["items"][0].clone();
        assert_eq!(get(&mut s)["type"], "none");
        // As an imported file would carry it.
        let triangle = designcraft_geom::PathData::single(designcraft_geom::path::SubPath::polyline(
            &[Point::new(0.0, 4.0), Point::new(2.0, 0.0), Point::new(4.0, 4.0)],
            true,
        ));
        s.edit(|d, _| {
            if let Some(Content::Graphic(g)) = d.item_mut(ItemId(f)).map(|it| &mut it.content) {
                g.clip = Some(Arc::new(designcraft_doc::ClippingPath::new(designcraft_doc::ClippingKind::PhotoshopPath, triangle)));
            }
            Ok(json!({}))
        })
        .unwrap();
        let c = get(&mut s);
        assert_eq!((c["type"].as_str(), c["anchors"].as_u64(), c["invert"].as_bool()), (Some("photoshopPath"), Some(3), Some(false)));
        s.execute("object.clippingPathOptions", &json!({"ids": [f], "invert": true})).unwrap();
        assert_eq!(get(&mut s)["invert"], true);
        assert_eq!(s.execute("object.clippingPathOptions", &json!({"ids": [f], "type": "none"})).unwrap()["changed"], 1);
        assert_eq!(get(&mut s)["type"], "none");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(get(&mut s)["type"], "photoshopPath");
        assert!(s.execute("object.clippingPathOptions", &json!({"ids": [f], "type": "alphaChannel"})).is_err());
        assert!(s.execute("object.clippingPathOptions", &json!({"ids": [f], "invert": "yes"})).is_err());
    }
}

#[cfg(test)]
mod gap_tests {
    use super::*;

    #[test]
    fn moving_a_gap_resizes_both_sides() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 300]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [220, 100, 320, 300]})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("gap.move", &json!({"at": [210, 200], "delta": 30})).unwrap();
        assert_eq!((r["axis"].as_str(), r["changed"].as_u64()), (Some("x"), Some(2)));
        let bb = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds();
        assert_eq!((bb(&s, a).x1, bb(&s, b).x0), (230.0, 250.0), "the gap moved, its width kept");
        assert_eq!(bb(&s, b).x1, 320.0);
        assert!(s.execute("gap.move", &json!({"at": [150, 200], "delta": 5})).is_err(), "inside an object");
    }
}

#[cfg(test)]
mod line_end_tests {
    use super::*;

    /// "One\rTwo" made one paragraph (the CR stayed in the text) instead of two.
    #[test]
    fn carriage_returns_separate_paragraphs() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "One\rTwo\r\nThree"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let story = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert_eq!(story(&s).text, "One\nTwo\nThree");
        assert_eq!(story(&s).paras.len(), 3);
        // The caret is at the end: typed text gets the same treatment.
        s.execute("text.insert", &json!({"text": "\rFour", "raw": true})).unwrap();
        assert_eq!(story(&s).text, "One\nTwo\nThree\nFour");
        assert_eq!(story(&s).paras.len(), 4);
        // Editing a range or the whole story (scripts written for InDesign end paragraphs with \r).
        s.execute("story.replaceRange", &json!({"story": sid.0, "start": 0, "end": 3, "text": "Zero\rOne"})).unwrap();
        assert_eq!((story(&s).text.as_str(), story(&s).paras.len()), ("Zero\nOne\nTwo\nThree\nFour", 5));
        s.execute("story.setText", &json!({"story": sid.0, "text": "A\r\nB\rC"})).unwrap();
        assert_eq!((story(&s).text.as_str(), story(&s).paras.len()), ("A\nB\nC", 3));
        // Notes, made and edited.
        s.execute("text.select", &json!({"story": sid.0, "anchor": 1})).unwrap();
        let n = s.execute("note.new", &json!({"text": "One\rTwo"})).unwrap();
        let note = |s: &mut Session| s.execute("note.list", &json!({})).unwrap()[0]["text"].clone();
        assert_eq!(note(&mut s), "One\nTwo");
        s.execute("note.edit", &json!({"story": n["story"], "id": n["id"], "text": "Three\r\nFour"})).unwrap();
        assert_eq!(note(&mut s), "Three\nFour");
    }

    /// "One\u{B}Two" kept the vertical tab, drawn as a missing-glyph box, where Word and
    /// PowerPoint text (Chr(11)) means a forced line break.
    #[test]
    fn vertical_tabs_are_forced_line_breaks() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "One\u{B}Two"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let story = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert_eq!((story(&s).text.as_str(), story(&s).paras.len()), ("One\u{2028}Two", 1));
        s.execute("text.insert", &json!({"text": "\u{B}Three", "raw": true})).unwrap();
        assert_eq!((story(&s).text.as_str(), story(&s).paras.len()), ("One\u{2028}Two\u{2028}Three", 1));
        s.execute("story.setText", &json!({"story": sid.0, "text": "A\u{B}B\rC"})).unwrap();
        assert_eq!((story(&s).text.as_str(), story(&s).paras.len()), ("A\u{2028}B\nC", 2));
    }
}

#[cfg(test)]
mod named_target_tests {
    use super::*;

    /// With a text caret (or nothing) selected, a command given `ids` failed
    /// with "command `object.textFrameOptions` is not available right now: nothing selected".
    #[test]
    fn ids_act_without_a_selection() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        assert!(s.doc().unwrap().selection.items.is_empty(), "frame.create leaves a text caret");
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let e = s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap_err().to_string();
        assert!(e.contains("nothing selected"), "{e}");
        s.execute("object.textFrameOptions", &json!({"ids": [r["id"]], "columns": 2})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let columns = |s: &Session| s.doc().unwrap().doc.item(id).and_then(|i| i.text_frame().map(|t| t.options.columns));
        assert_eq!(columns(&s), Some(2));
        s.execute("transform.set", &json!({"id": r["id"], "x": 100, "ref": 0})).unwrap();
        let e = s.execute("object.textFrameOptions", &json!({"ids": [99999], "columns": 1})).unwrap_err().to_string();
        assert!(e.contains("no object with id 99999"), "{e}");
        assert_eq!(columns(&s), Some(2));
        // An empty `ids` names nothing (as `targets` reads it), even beside an `id`.
        let e = s.execute("object.textFrameOptions", &json!({"ids": [], "id": r["id"], "columns": 3})).unwrap_err().to_string();
        assert!(e.contains("nothing selected"), "{e}");
        assert_eq!(columns(&s), Some(2));
        // Commands documented with `ids` honour `id` too.
        assert_eq!(s.execute("conveyor.collect", &json!({"id": r["id"]})).unwrap()["count"], 1);
    }
}

#[cfg(test)]
mod type_tool_frame_options_tests {
    use super::*;
    use designcraft_doc::VerticalJustification;

    /// One story threaded through two frames, with text in both: (first frame, second frame, story).
    fn two_frame_thread(s: &mut Session) -> (ItemId, ItemId, StoryId) {
        s.execute("file.new", &json!({})).unwrap();
        let text = (0..40).map(|i| format!("Line {i} of the threaded story.")).collect::<Vec<_>>().join(" ");
        let a = s.execute("frame.create", &json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [36, 200, 300, 700], "content": "text", "text": ""})).unwrap();
        let (a, b) = (ItemId(a["id"].as_u64().unwrap()), ItemId(b["id"].as_u64().unwrap()));
        s.execute("text.thread", &json!({"from": a.0, "to": b.0})).unwrap();
        let sid = s.doc().unwrap().doc.item(a).and_then(Item::text_frame).unwrap().story;
        (a, b, sid)
    }

    /// The story bytes `frame` shows.
    fn shown(s: &Session, sid: StoryId, frame: ItemId) -> std::ops::Range<usize> {
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
        cs.frame(frame).unwrap().range.clone()
    }

    fn options(s: &Session, id: ItemId) -> TextFrameOptions {
        s.doc().unwrap().doc.item(id).and_then(Item::text_frame).unwrap().options.clone()
    }

    fn undo_steps(s: &Session) -> usize {
        s.doc().unwrap().history.undo.len()
    }

    /// With the Type tool, Text Frame Options change the frame that shows the caret, not every
    /// frame of the story.
    #[test]
    fn a_caret_changes_the_frame_it_is_in() {
        let mut s = Session::new();
        let (a, b, sid) = two_frame_thread(&mut s);
        let (ra, rb) = (shown(&s, sid, a), shown(&s, sid, b));
        assert!(!ra.is_empty() && !rb.is_empty(), "both frames hold text: {ra:?} {rb:?}");
        s.execute("text.select", &json!({"story": sid.0, "anchor": rb.start + 2})).unwrap();
        assert!(s.doc().unwrap().selection.items.is_empty());
        let steps = undo_steps(&s);
        s.execute("object.textFrameOptions", &json!({"columns": 3, "verticalJustification": "center", "inset": 6})).unwrap();
        assert_eq!(
            (options(&s, b).columns, options(&s, b).vertical_justification, options(&s, b).inset),
            (3, VerticalJustification::Center, [6.0; 4])
        );
        assert_eq!((options(&s, a).columns, options(&s, a).vertical_justification), (1, VerticalJustification::Top), "the first frame is left alone");
        assert_eq!(undo_steps(&s), steps + 1, "one undo step");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(options(&s, b).columns, 1);
        // A caret in the first frame changes the first frame.
        s.execute("text.select", &json!({"story": sid.0, "anchor": ra.start + 2})).unwrap();
        s.execute("object.textFrameOptions", &json!({"verticalJustification": "bottom"})).unwrap();
        assert_eq!(
            (options(&s, a).vertical_justification, options(&s, b).vertical_justification),
            (VerticalJustification::Bottom, VerticalJustification::Top)
        );
    }

    /// A caret moved to the start of the second frame keeps the first frame as its stored frame;
    /// the options go to the frame the caret is drawn in.
    #[test]
    fn a_caret_at_a_frame_boundary_changes_the_frame_it_is_drawn_in() {
        let mut s = Session::new();
        let (a, b, sid) = two_frame_thread(&mut s);
        let rb = shown(&s, sid, b);
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
        let drawn = designcraft_compose::caret(&cs, rb.start).and_then(|(fi, ..)| cs.frames.get(fi)).map(|f| f.frame);
        assert_eq!(drawn, Some(b), "the caret at the boundary is drawn in the second frame");
        s.doc_mut().unwrap().selection = Selection::text(TextSel { story: sid, anchor: rb.start, focus: rb.start, frame: Some(a), cell: None });
        s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (1, 2));
    }

    /// Selected text that runs from one frame into the next changes both frames.
    #[test]
    fn selected_text_changes_every_frame_it_runs_through() {
        let mut s = Session::new();
        let (a, b, sid) = two_frame_thread(&mut s);
        let (ra, rb) = (shown(&s, sid, a), shown(&s, sid, b));
        s.execute("text.select", &json!({"story": sid.0, "anchor": ra.end - 3, "focus": rb.start + 3})).unwrap();
        s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (2, 2));
        // Text inside one frame changes that frame only.
        s.execute("text.select", &json!({"story": sid.0, "anchor": rb.start + 1, "focus": rb.start + 6})).unwrap();
        s.execute("object.textFrameOptions", &json!({"columns": 4})).unwrap();
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (2, 4));
    }

    /// A selected paragraph return at the end of the first frame changes the first frame.
    #[test]
    fn a_selected_return_at_the_end_of_a_frame_changes_that_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = (0..40).map(|i| format!("Paragraph {i}")).collect::<Vec<_>>().join("\n");
        let a = s.execute("frame.create", &json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [36, 200, 300, 700], "content": "text", "text": ""})).unwrap();
        let (a, b) = (ItemId(a["id"].as_u64().unwrap()), ItemId(b["id"].as_u64().unwrap()));
        s.execute("text.thread", &json!({"from": a.0, "to": b.0})).unwrap();
        let sid = s.doc().unwrap().doc.item(a).and_then(Item::text_frame).unwrap().story;
        let (ra, rb) = (shown(&s, sid, a), shown(&s, sid, b));
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text.as_bytes()[ra.end], b'\n', "the first frame ends before a return");
        assert_eq!(rb.start, ra.end + 1, "the second frame starts after it");
        s.execute("text.select", &json!({"story": sid.0, "anchor": ra.end, "focus": ra.end + 1})).unwrap();
        s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (2, 1));
        // From that return into the second frame, with the first frame back as it was: both frames.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!((shown(&s, sid, a), shown(&s, sid, b)), (ra.clone(), rb.clone()));
        s.execute("text.select", &json!({"story": sid.0, "anchor": ra.end, "focus": rb.start + 3})).unwrap();
        s.execute("object.textFrameOptions", &json!({"columns": 3})).unwrap();
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (3, 3));
    }

    /// An empty `ids` names no frame, so it does not fall back to the caret's frame.
    #[test]
    fn empty_ids_with_a_caret_is_an_error() {
        let mut s = Session::new();
        let (a, b, sid) = two_frame_thread(&mut s);
        s.execute("text.select", &json!({"story": sid.0, "anchor": 2})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        let e = s.execute("object.textFrameOptions", &json!({"ids": [], "columns": 3})).unwrap_err().to_string();
        assert!(e.contains("nothing selected"), "{e}");
        // An id that is not in the document is refused too.
        let e = s.execute("object.textFrameOptions", &json!({"ids": [99999, b.0], "columns": 3})).unwrap_err().to_string();
        assert!(e.contains("no object with id 99999"), "{e}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (1, 1));
    }

    /// With a text caret and nothing selected, a malformed `ids` or `id` on a transparency command
    /// is an error, not the Type-tool target.
    #[test]
    fn malformed_selector_on_opacity_with_a_caret_is_an_error() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        let f = ItemId(r["id"].as_u64().unwrap());
        assert!(s.doc().unwrap().selection.items.is_empty() && s.doc().unwrap().selection.text.is_some());
        let before = s.doc().unwrap().doc.clone();
        let text_level = |s: &Session| s.doc().unwrap().doc.item(f).and_then(|i| i.transparency(Level::Text));
        let was = text_level(&s);
        for p in [json!({"ids": "bad", "opacity": 0.4}), json!({"ids": [1, "x"], "opacity": 0.4}), json!({"id": "bad", "opacity": 0.4})] {
            let e = s.execute("object.opacity", &p).unwrap_err().to_string();
            assert!(e.contains("must be"), "{p}: {e}");
        }
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
        assert_eq!(text_level(&s), was);
    }

    /// An `ids` that is not a list of object ids is refused, not read as the selected frame or the
    /// caret's frame.
    #[test]
    fn malformed_ids_are_an_error() {
        let mut s = Session::new();
        let (a, b, sid) = two_frame_thread(&mut s);
        s.execute("selection.set", &json!({"ids": [b.0]})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        for p in [json!({"ids": "bad", "columns": 2}), json!({"ids": [b.0, "x"], "columns": 2}), json!({"ids": null, "columns": 2})] {
            let e = s.execute("object.textFrameOptions", &p).unwrap_err().to_string();
            assert!(e.contains("ids must be a list of object ids"), "{p}: {e}");
        }
        s.execute("text.select", &json!({"story": sid.0, "anchor": 2})).unwrap();
        let e = s.execute("object.textFrameOptions", &json!({"ids": "bad", "columns": 2})).unwrap_err().to_string();
        assert!(e.contains("ids must be a list of object ids"), "with a caret: {e}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (1, 1));
    }

    /// Options the frame already has change nothing and add no undo step.
    #[test]
    fn unchanged_options_add_no_undo_step() {
        let mut s = Session::new();
        let (_, b, sid) = two_frame_thread(&mut s);
        let rb = shown(&s, sid, b);
        s.execute("text.select", &json!({"story": sid.0, "anchor": rb.start + 2})).unwrap();
        let steps = undo_steps(&s);
        let (before, revision) = (s.doc().unwrap().doc.clone(), s.doc().unwrap().revision);
        let r = s.execute("object.textFrameOptions", &json!({"columns": 1, "verticalJustification": "top", "inset": 0})).unwrap();
        assert_eq!(r["changed"], 0);
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
        assert_eq!(s.doc().unwrap().revision, revision, "the revision stays");
        assert_eq!(undo_steps(&s), steps);
        // The same holds for selected frames, Fixed Width columns included.
        s.execute("selection.set", &json!({"ids": [b.0]})).unwrap();
        s.execute("object.textFrameOptions", &json!({"gutter": options(&s, b).gutter})).unwrap();
        assert_eq!(undo_steps(&s), steps);
        let fixed = json!({"columnsKind": "fixedWidth", "columnWidth": 100.3, "columns": 2, "gutter": 12.1});
        s.execute("object.textFrameOptions", &fixed).unwrap();
        assert_eq!(undo_steps(&s), steps + 1);
        assert_eq!(s.execute("object.textFrameOptions", &fixed).unwrap()["changed"], 0);
        assert_eq!(undo_steps(&s), steps + 1, "the same Fixed Width options again add no undo step");
    }

    /// A caret in footnote text changes the frame that shows the footnote, with or without a
    /// stored frame on the caret.
    #[test]
    fn a_caret_in_a_footnote_changes_the_frame_that_shows_it() {
        for (in_second, stored) in [(false, None), (true, None), (false, Some(true))] {
            let mut s = Session::new();
            let (a, b, sid) = two_frame_thread(&mut s);
            let r = shown(&s, sid, if in_second { b } else { a });
            s.execute("text.select", &json!({"story": sid.0, "anchor": r.start + 2})).unwrap();
            s.execute("footnote.insert", &json!({"text": "Note."})).unwrap();
            let mut t = s.doc().unwrap().selection.text.unwrap();
            assert!(t.cell.and_then(|c| c.footnote_id()).is_some(), "the caret is in the footnote: {t:?}");
            if let Some(second) = stored {
                t.frame = Some(if second { b } else { a });
                s.doc_mut().unwrap().selection = Selection::text(t);
            }
            s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
            let want = if in_second { (1, 2) } else { (2, 1) };
            assert_eq!((options(&s, a).columns, options(&s, b).columns), want, "footnote in the second frame: {in_second}, stored frame: {stored:?}");
        }
    }

    /// A caret in a table cell changes the frame that shows the cell, with or without a stored
    /// frame on the caret.
    #[test]
    fn a_caret_in_a_table_cell_changes_the_frame_that_shows_it() {
        for (in_second, stored) in [(false, None), (true, None), (false, Some(true))] {
            let mut s = Session::new();
            let (a, b, sid) = two_frame_thread(&mut s);
            let r = shown(&s, sid, if in_second { b } else { a });
            s.execute("text.select", &json!({"story": sid.0, "anchor": r.start + 2})).unwrap();
            s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
            let mut t = s.doc().unwrap().selection.text.unwrap();
            assert!(t.cell.is_some_and(|c| c.footnote_id().is_none()), "the caret is in the cell: {t:?}");
            if let Some(second) = stored {
                t.frame = Some(if second { b } else { a });
                s.doc_mut().unwrap().selection = Selection::text(t);
            }
            s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
            let want = if in_second { (1, 2) } else { (2, 1) };
            assert_eq!((options(&s, a).columns, options(&s, b).columns), want, "table in the second frame: {in_second}, stored frame: {stored:?}");
        }
    }

    /// A caret in a repeated footer row is drawn in the footer's own occurrence at the end of the
    /// table: that frame changes, not the earlier frame that shows a repeat of the footer.
    #[test]
    fn a_caret_in_a_repeated_footer_changes_the_frame_with_the_footer_itself() {
        let mut s = Session::new();
        let (a, b, sid) = two_frame_thread(&mut s);
        let ra = shown(&s, sid, a);
        s.execute("text.select", &json!({"story": sid.0, "anchor": ra.start + 2})).unwrap();
        s.execute("table.insert", &json!({"rows": 15, "cols": 1, "footerRows": 1})).unwrap();
        s.execute("table.options", &json!({"repeatFooter": true})).unwrap();
        let t = s.doc().unwrap().selection.text.unwrap();
        let table = t.cell.unwrap().table;
        let footer = s.doc().unwrap().doc.story(sid).unwrap().tables.get(&table).unwrap().nrows() - 1;
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
        let placed = |f: ItemId| {
            cs.frame(f)
                .unwrap()
                .tables
                .iter()
                .filter(|tf| tf.table == table)
                .filter_map(|tf| tf.cell(footer, 0))
                .map(|c| c.repeated)
                .collect::<Vec<_>>()
        };
        assert_eq!((placed(a), placed(b)), (vec![true], vec![false]), "the footer repeats in the first frame and ends the table in the second");
        s.doc_mut().unwrap().selection =
            Selection::text(TextSel { cell: Some(designcraft_doc::CellAddr { table, row: footer, col: 0 }), anchor: 0, focus: 0, frame: None, ..t });
        s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
        assert_eq!((options(&s, a).columns, options(&s, b).columns), (1, 2));
    }
}

#[cfg(test)]
mod column_rule_tests {
    use super::*;

    #[test]
    fn column_rules_set_validate_undo_and_inspect() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let opts = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.clone();
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columns": 3, "inset": [1, 2, 3, 4]})).unwrap();
        let before = opts(&s);
        // An unknown swatch or a bad weight is an error and changes nothing.
        let e = s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columnRule": true, "columnRuleColor": "Mauve"})).unwrap_err();
        assert!(e.to_string().contains("Mauve"), "{e}");
        assert!(s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columnRuleWeight": -1})).is_err());
        assert!(s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columnRuleTint": 2})).is_err());
        assert!(s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columnRuleTopInset": "x"})).is_err());
        assert_eq!(opts(&s), before);
        s.execute(
            "object.textFrameOptions",
            &json!({"ids": [id.0], "columnRule": true, "columnRuleWeight": 0.5, "columnRuleColor": "C=100 M=0 Y=0 K=0", "columnRuleTint": 0.5,
                "columnRuleOffset": -2, "columnRuleTopInset": 4, "columnRuleBottomInset": 6}),
        )
        .unwrap();
        let o = opts(&s);
        assert!(o.column_rule && o.column_rule_weight == 0.5 && o.column_rule_color == "C=100 M=0 Y=0 K=0");
        assert_eq!(o.inset, [1.0, 2.0, 3.0, 4.0], "untouched options stay");
        assert_eq!((o.column_rule_tint, o.column_rule_offset, o.column_rule_top_inset, o.column_rule_bottom_inset), (0.5, -2.0, 4.0, 6.0));
        let item = s.execute("document.inspect", &json!({})).unwrap()["spreads"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == json!(id.0))
            .cloned()
            .unwrap();
        assert_eq!(
            (&item["columnRule"], &item["columnRuleWeight"], &item["columnRuleColor"]),
            (&json!(true), &json!(0.5), &json!("C=100 M=0 Y=0 K=0"))
        );
        assert_eq!(
            (&item["columnRuleTint"], &item["columnRuleOffset"], &item["columnRuleTopInset"], &item["columnRuleBottomInset"]),
            (&json!(0.5), &json!(-2.0), &json!(4.0), &json!(6.0))
        );
        // One undo step.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(opts(&s), before);
    }

    /// A column count outside 1 to 40 is refused, past `u32::MAX` too (2^32 + 1 must not
    /// wrap to 1 column), and the frame keeps its columns.
    #[test]
    fn column_count_outside_one_to_forty_is_refused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let columns = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.columns;
        for given in [4_294_967_297_u64, u64::MAX, 41, 0] {
            let e = s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columns": given})).expect_err("refused").to_string();
            assert!(e.contains("columns must be a whole number from 1 to 40"), "columns {given}: {e}");
            assert_eq!(columns(&s), 1, "columns {given}");
        }
        for given in [40, 1] {
            s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columns": given})).unwrap();
            assert_eq!(columns(&s), given as u32, "columns {given}");
        }
    }
}

#[cfg(test)]
mod blend_mode_tests {
    use designcraft_color::BlendMode;

    use super::*;

    /// `object.opacity` documents `blend?: normal|multiply|…`, but deserializing the value
    /// against the enum only accepted the PascalCase variant names, so the documented
    /// lowercase forms were silently dropped: the command reported `changed: 1` while the
    /// stored blend stayed as it was (#260).
    #[test]
    fn lowercase_documented_blend_modes_apply() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "unassigned"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let blend = |s: &Session| s.doc().unwrap().doc.item(id).map(|i| i.blend);

        for (given, want) in [
            ("multiply", BlendMode::Multiply),
            ("screen", BlendMode::Screen),
            ("MULTIPLY", BlendMode::Multiply),
            ("Color Burn", BlendMode::ColorBurn),
            ("color-burn", BlendMode::ColorBurn),
            ("soft_light", BlendMode::SoftLight),
            ("normal", BlendMode::Normal),
        ] {
            let out = s.execute("object.opacity", &json!({"opacity": 1, "blend": given})).unwrap();
            assert_eq!(out["changed"], 1, "{given}");
            assert_eq!(blend(&s), Some(want), "blend mode {given:?} must be applied");
        }
    }

    /// The PascalCase names keep working, so the Properties panel's own submissions are
    /// unaffected.
    #[test]
    fn pascal_case_blend_modes_still_apply() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "unassigned"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        s.execute("object.opacity", &json!({"opacity": 0.5, "blend": "Multiply"})).unwrap();
        let it = s.doc().unwrap().doc.item(id).cloned().unwrap();
        assert_eq!(it.blend, BlendMode::Multiply);
        assert!((it.opacity - 0.5).abs() < 1e-6, "opacity must still be set");
    }

    /// A blend mode the command doesn't know is an error, not a silent success that leaves
    /// the previous appearance in place.
    #[test]
    fn an_unknown_blend_mode_is_an_error() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "unassigned"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        s.execute("object.opacity", &json!({"opacity": 1, "blend": "Multiply"})).unwrap();
        let e = s.execute("object.opacity", &json!({"opacity": 1, "blend": "sparkle"})).unwrap_err().to_string();
        assert!(e.contains("sparkle") && e.contains("blend"), "{e}");
        let it = s.doc().unwrap().doc.item(id).cloned().unwrap();
        assert_eq!(it.blend, BlendMode::Multiply, "a rejected value changes nothing");
        assert_eq!(it.opacity, 1.0);
    }
}

#[cfg(test)]
mod reorder_tests {
    use super::*;

    fn frame(s: &mut Session) -> u64 {
        s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap()
    }

    /// Top-level objects of the first spread on `layer`, topmost first.
    fn stack(s: &Session, layer: u64) -> Vec<u64> {
        let d = &s.doc().unwrap().doc;
        d.spreads[0].items.iter().rev().filter(|i| i.layer.0 == layer).map(|i| i.id.0).collect()
    }

    #[test]
    fn reorder_within_and_across_layers_validates_and_undoes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let l1 = s.doc().unwrap().doc.layers[0].id.0;
        let l2 = s.execute("layer.new", &json!({"name": "Art"})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.activate", &json!({"id": l1})).unwrap();
        let (a, b, c) = (frame(&mut s), frame(&mut s), frame(&mut s));
        s.execute("layer.activate", &json!({"id": l2})).unwrap();
        let (x, y) = (frame(&mut s), frame(&mut s));
        assert_eq!(stack(&s, l1), [c, b, a]);
        s.execute("object.reorder", &json!({"ids": [a], "above": c})).unwrap();
        assert_eq!(stack(&s, l1), [a, c, b]);
        s.execute("object.reorder", &json!({"ids": [b], "index": 0})).unwrap();
        assert_eq!(stack(&s, l1), [b, a, c]);
        // To another layer at a position.
        s.execute("object.reorder", &json!({"ids": [a], "layer": l2, "index": 1})).unwrap();
        assert_eq!((stack(&s, l1), stack(&s, l2)), (vec![b, c], vec![y, a, x]));
        s.execute("object.reorder", &json!({"ids": [x, y], "below": c})).unwrap();
        assert_eq!((stack(&s, l1), stack(&s, l2)), (vec![b, c, y, x], vec![a]));
        // Bad input is an error and changes nothing.
        let before = s.doc().unwrap().doc.clone();
        for bad in [
            json!({"ids": [999], "index": 0}),
            json!({"ids": [b], "index": 4}),
            json!({"ids": [b], "above": b}),
            json!({"ids": [b], "above": 999}),
            json!({"ids": [b], "layer": 999}),
            json!({"ids": [b], "layer": l2, "above": c}),
            json!({"ids": [b], "above": c, "index": 0}),
            json!({"ids": [b], "index": "top"}),
            json!({"ids": []}),
        ] {
            assert!(s.execute("object.reorder", &bad).is_err(), "{bad}");
            assert_eq!(*s.doc().unwrap().doc, *before, "{bad}");
        }
        // The bottom of a layer is index = its count.
        s.execute("object.reorder", &json!({"ids": [b], "index": 3})).unwrap();
        assert_eq!(stack(&s, l1), [c, y, x, b]);
        // A reorder that changes nothing adds no undo step.
        let undo = |s: &Session| s.doc().unwrap().history.undo.len();
        let steps = undo(&s);
        s.execute("object.reorder", &json!({"ids": [x], "index": 2})).unwrap();
        s.execute("object.reorder", &json!({"ids": [y], "above": x})).unwrap();
        s.execute("object.reorder", &json!({"ids": [c], "layer": l1, "index": 0})).unwrap();
        assert_eq!(stack(&s, l1), [c, y, x, b]);
        assert_eq!(undo(&s), steps);
        // One undo step per reorder.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(stack(&s, l1), [b, c, y, x]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!((stack(&s, l1), stack(&s, l2)), (vec![b, c], vec![y, a, x]));
    }

    #[test]
    fn extracting_group_members_preserves_spread_geometry_story_and_history() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 20, 100, 80], "content": "text", "text": "Keep me", "caret": false})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let (b, c) = (frame(&mut s), frame(&mut s));
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.rotate", &json!({"ids": [g], "angle": 30})).unwrap();
        s.execute("transform.move", &json!({"ids": [g], "dx": 42, "dy": 17})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        let loc = before.find(ItemId(a)).unwrap();
        let world = before.parent_xf(&loc) * before.item(ItemId(a)).unwrap().xf;
        s.execute("object.reorder", &json!({"ids": [a], "above": c, "extract": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.find(ItemId(a)).unwrap().path.len(), 1);
        assert_eq!(d.item(ItemId(a)).unwrap().xf, world);
        assert_eq!(d.stories, before.stories);
        assert_eq!(d.item(ItemId(g)).unwrap().children().iter().map(|i| i.id.0).collect::<Vec<_>>(), [b]);
        assert_eq!(d.spreads[0].items.iter().map(|i| i.id.0).collect::<Vec<_>>(), [g, c, a]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(*s.doc().unwrap().doc, *before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.find(ItemId(a)).unwrap().path.len(), 1);
    }

    #[test]
    fn extracting_rejects_locked_sources_and_non_spread_targets_atomically() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let (a, b, c) = (frame(&mut s), frame(&mut s), frame(&mut s));
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.reorder", &json!({"ids": [a], "above": b, "extract": true})).is_err());
        assert_eq!(*s.doc().unwrap().doc, *before, "a target inside a group cannot receive an extraction");
        s.edit(|d, _| {
            d.item_mut(ItemId(g)).unwrap().locked = true;
            ok()
        })
        .unwrap();
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.reorder", &json!({"ids": [a], "above": c, "extract": true})).is_err());
        assert_eq!(*s.doc().unwrap().doc, *before, "a locked ancestor cannot lose a child");
    }

    #[test]
    fn group_members_reorder_only_within_their_group() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let (a, b, c) = (frame(&mut s), frame(&mut s), frame(&mut s));
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        let kids = |s: &Session| s.doc().unwrap().doc.item(ItemId(g)).unwrap().children().iter().map(|i| i.id.0).collect::<Vec<_>>();
        assert_eq!(kids(&s), [a, b]);
        s.execute("object.reorder", &json!({"ids": [a], "above": b})).unwrap();
        assert_eq!(kids(&s), [b, a]);
        s.execute("object.reorder", &json!({"ids": [a], "index": 1})).unwrap();
        assert_eq!(kids(&s), [a, b]);
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.reorder", &json!({"ids": [a], "above": c})).is_err(), "out of the group");
        assert!(s.execute("object.reorder", &json!({"ids": [c], "above": a})).is_err(), "into the group");
        assert!(s.execute("object.reorder", &json!({"ids": [a, c], "index": 0})).is_err(), "mixed parents");
        assert_eq!(*s.doc().unwrap().doc, *before);
    }

    #[test]
    fn moving_a_group_member_to_a_layer_moves_its_group() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let (a, b) = (frame(&mut s), frame(&mut s));
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        let art = s.execute("layer.new", &json!({"name": "Art"})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("object.setLayer", &json!({"ids": [a, b], "layer": art})).unwrap();
        assert_eq!(r["changed"], 1, "the group, once");
        let d = &s.doc().unwrap().doc;
        assert!([g, a, b].iter().all(|i| d.item(ItemId(*i)).unwrap().layer.0 == art));
        assert!(s.execute("object.setLayer", &json!({"ids": [a], "layer": 999})).is_err());
    }
}

#[cfg(test)]
mod content_move_tests {
    use super::*;

    /// A session with a 40×20 image placed in a frame at (100, 100)–(300, 300).
    fn placed() -> (Session, ItemId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        s.execute("place.load", &json!({"base64": super::super::base64_encode(&png)})).unwrap();
        s.execute("place.drop", &json!({"frame": f})).unwrap();
        (s, ItemId(f))
    }

    /// Spread bounds of the frame and of its graphic.
    fn boxes(s: &Session, id: ItemId) -> (Rect, Rect) {
        let it = s.doc().unwrap().doc.item(id).unwrap().clone();
        let g = it.graphic().unwrap();
        (it.bounds(), (it.xf * g.xf).transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1)))
    }

    fn near(a: Rect, b: Rect) -> bool {
        [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|d| d.abs() < 1e-6)
    }

    #[test]
    fn content_moves_inside_the_frame_in_one_undo_step() {
        let (mut s, f) = placed();
        let (frame0, g0) = boxes(&s, f);
        s.execute("selection.set", &json!({"ids": [f.0], "content": true})).unwrap();
        s.execute("transform.move", &json!({"dx": 10, "dy": -5})).unwrap();
        let (frame1, g1) = boxes(&s, f);
        assert!(near(frame1, frame0), "the frame stays");
        assert!(near(g1, g0 + Vec2::new(10.0, -5.0)), "{g1:?}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(near(boxes(&s, f).1, g0));
        // Explicit ids with `content` act on the content whatever the selection is.
        s.execute("selection.set", &json!({"ids": [f.0]})).unwrap();
        s.execute("transform.move", &json!({"ids": [f.0], "content": true, "dx": 3})).unwrap();
        assert!(near(boxes(&s, f).0, frame0) && near(boxes(&s, f).1, g0 + Vec2::new(3.0, 0.0)));
        // A frame selection moves frame and content together.
        s.execute("transform.move", &json!({"dx": 4})).unwrap();
        assert!(near(boxes(&s, f).0, frame0 + Vec2::new(4.0, 0.0)) && near(boxes(&s, f).1, g0 + Vec2::new(7.0, 0.0)));
    }

    #[test]
    fn content_moves_on_the_page_axes_in_a_rotated_frame_and_pasted_items_move_too() {
        let (mut s, f) = placed();
        s.execute("transform.rotate", &json!({"ids": [f.0], "angle": 90})).unwrap();
        let (frame0, g0) = boxes(&s, f);
        s.execute("transform.move", &json!({"ids": [f.0], "content": true, "dx": 10})).unwrap();
        let (frame1, g1) = boxes(&s, f);
        assert!(near(frame1, frame0) && near(g1, g0 + Vec2::new(10.0, 0.0)), "{g0:?} → {g1:?}");
        // Items pasted into a frame are its content.
        let a = s.execute("frame.create", &json!({"rect": [400, 100, 420, 120], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [400, 300, 500, 400], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [b]})).unwrap();
        s.execute("edit.pasteInto", &json!({})).unwrap();
        let kids = |s: &Session| {
            let it = s.doc().unwrap().doc.item(ItemId(b)).unwrap().clone();
            (it.bounds(), it.children().iter().map(|c| it.xf.transform_rect_bbox(c.bounds())).collect::<Vec<_>>())
        };
        let (fb0, k0) = kids(&s);
        s.execute("transform.move", &json!({"ids": [b], "content": true, "dx": 5, "dy": 6})).unwrap();
        let (fb1, k1) = kids(&s);
        assert!(near(fb1, fb0) && near(k1[0], k0[0] + Vec2::new(5.0, 6.0)), "{k0:?} → {k1:?}");
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;

    fn frame(s: &mut Session, rect: [f64; 4], spread: usize) -> ItemId {
        ItemId(s.execute("frame.create", &json!({"rect": rect, "spread": spread})).unwrap()["id"].as_u64().unwrap())
    }

    fn group_ids(s: &mut Session, ids: &[ItemId]) -> Result<ItemId> {
        let r = s.execute("object.group", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))?;
        Ok(ItemId(r["id"].as_u64().unwrap()))
    }

    fn children(s: &Session, id: ItemId) -> Vec<ItemId> {
        s.doc().unwrap().doc.item(id).unwrap().children().iter().map(|c| c.id).collect()
    }

    fn world(s: &Session, id: ItemId) -> Affine {
        let d = &s.doc().unwrap().doc;
        let loc = d.find(id).unwrap();
        d.parent_xf(&loc) * d.item(id).unwrap().xf
    }

    fn group_enabled(s: &Session) -> bool {
        super::super::find_command("object.group").unwrap().info(s).enabled
    }

    #[test]
    fn grouping_objects_already_in_a_group_does_not_panic() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = frame(&mut s, [36.0, 36.0, 136.0, 136.0], 0);
        let b = frame(&mut s, [200.0, 36.0, 300.0, 136.0], 0);
        let g = group_ids(&mut s, &[a, b]).unwrap();
        let inner = group_ids(&mut s, &[a, b]).unwrap();
        assert_eq!(children(&s, g), vec![inner]);
        assert_eq!(children(&s, inner), vec![a, b]);

        // The same through the selection, and through Convert to Multi-State Object.
        s.execute("selection.set", &json!({"ids": [a.0, b.0], "content": true})).unwrap();
        assert!(group_enabled(&s));
        let inner2 = ItemId(s.execute("object.group", &json!({})).unwrap()["id"].as_u64().unwrap());
        assert_eq!(children(&s, inner), vec![inner2]);
        let st = ItemId(s.execute("states.create", &json!({"ids": [a.0, b.0]})).unwrap()["id"].as_u64().unwrap());
        assert_eq!(children(&s, inner2), vec![st]);
        assert_eq!(s.doc().unwrap().doc.item(st).unwrap().states.len(), 2);
    }

    #[test]
    fn grouping_siblings_inside_a_group_nests_them_and_undo_restores() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let a = frame(&mut s, [0.0, 0.0, 10.0, 10.0], 0);
        let b = frame(&mut s, [20.0, 0.0, 30.0, 10.0], 0);
        let c = frame(&mut s, [40.0, 0.0, 50.0, 10.0], 0);
        let g = group_ids(&mut s, &[a, b, c]).unwrap();
        s.execute("transform.rotate", &json!({"ids": [g.0], "angle": 30})).unwrap();
        let before = (world(&s, a), world(&s, c));

        let inner = group_ids(&mut s, &[c, a]).unwrap();
        assert_eq!(children(&s, g), vec![b, inner], "the new group takes the frontmost object's place");
        assert_eq!(children(&s, inner), vec![a, c], "stacking order kept");
        assert_eq!((world(&s, a), world(&s, c)), before, "nothing moves");
        assert_eq!(s.doc().unwrap().selection.items, vec![inner]);

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(children(&s, g), vec![a, b, c]);
        assert!(s.doc().unwrap().doc.find(inner).is_none());
    }

    #[test]
    fn grouping_across_levels_or_spreads_is_refused_and_changes_nothing() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let a = frame(&mut s, [0.0, 0.0, 10.0, 10.0], 0);
        let b = frame(&mut s, [20.0, 0.0, 30.0, 10.0], 0);
        let top = frame(&mut s, [40.0, 0.0, 50.0, 10.0], 0);
        let other = frame(&mut s, [0.0, 0.0, 10.0, 10.0], 1);
        let other2 = frame(&mut s, [20.0, 0.0, 30.0, 10.0], 1);
        let g = group_ids(&mut s, &[a, b]).unwrap();
        let doc = s.doc().unwrap().doc.clone();

        for ids in [[a, top], [top, a], [a, other], [top, other], [g, a]] {
            let e = group_ids(&mut s, &ids).unwrap_err().to_string();
            assert!(e.contains("same spread and at the same level"), "{ids:?}: {e}");
            let e = s.execute("states.create", &json!({"ids": [ids[0].0, ids[1].0]})).unwrap_err().to_string();
            assert!(e.contains("same spread and at the same level"), "states.create {ids:?}: {e}");
            assert!(Arc::ptr_eq(&s.doc().unwrap().doc, &doc), "{ids:?} changed the document");
        }
        assert!(group_ids(&mut s, &[a, ItemId(999_999)]).is_err());

        s.execute("selection.set", &json!({"ids": [a.0, other.0], "content": true})).unwrap();
        assert!(!group_enabled(&s), "Group is disabled for objects on different spreads");
        s.execute("selection.set", &json!({"ids": [other.0, other2.0]})).unwrap();
        assert!(group_enabled(&s));
        // Named objects win over a selection that can't be grouped.
        s.execute("selection.set", &json!({"ids": [a.0, other.0], "content": true})).unwrap();
        assert!(group_ids(&mut s, &[other, other2]).is_ok());

        // A multi-state object keeps one state per object.
        let ms = ItemId(s.execute("states.create", &json!({"ids": [g.0]})).unwrap()["id"].as_u64().unwrap());
        assert_eq!(ms, g);
        let e = group_ids(&mut s, &[a, b]).unwrap_err().to_string();
        assert!(e.contains("multi-state"), "{e}");
        assert_eq!(children(&s, g), vec![a, b]);
    }
}

#[cfg(test)]
mod stroke_type_tests {
    use serde_json::json;

    #[test]
    fn malformed_stroke_types_return_bad_params_without_editing() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].clone();
        for (kind, hint) in [
            (json!({"kind": "dashed", "dash": [8, 2.5]}), "dash"),
            (json!({"kind": "zigzag"}), "zigzag"),
            (json!({"kind": "solid", "dash": [8, 2.5]}), "dash"),
            (json!({"kind": "dashed", "pattern": [8, 2.5], "dash": [1, 2]}), "dash"),
            (json!({"kind": "dashed"}), "pattern"),
            (json!({"kind": "dashed", "pattern": "bad"}), "type"),
            (json!({"kind": "stripes", "bands": [[0, "bad"]]}), "type"),
            (json!({"kind": "style"}), "name"),
            (json!({}), "kind"),
            (json!("solid"), "type"),
            (json!(null), "type"),
        ] {
            let before = s.doc().unwrap().doc.clone();
            let error = s.execute("object.stroke", &json!({"ids": [id], "weight": 5, "type": kind})).unwrap_err();
            assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
            assert!(error.to_string().contains(hint), "{kind}: {error}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "{kind}: nothing changed");
        }
    }

    /// A dash pattern, stripes or style name that couldn't draw is refused, with or without a
    /// selection, and the document stays as it was.
    #[test]
    fn stroke_types_that_cannot_draw_are_refused() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].clone();
        for (kind, hint) in [
            (json!({"kind": "dashed", "pattern": [0, 0]}), "pattern"),
            (json!({"kind": "dashed", "pattern": []}), "pattern"),
            (json!({"kind": "dashed", "pattern": [4, -2]}), "pattern"),
            (json!({"kind": "dashed", "pattern": [4, 0.01]}), "pattern"),
            (json!({"kind": "dashed", "pattern": [4, 20_000]}), "pattern"),
            (json!({"kind": "dashed", "pattern": vec![4; 65]}), "pattern"),
            (json!({"kind": "stripes", "bands": []}), "bands"),
            (json!({"kind": "stripes", "bands": [[0.5, 0.7]]}), "bands"),
            (json!({"kind": "stripes", "bands": [[-0.1, 0.5]]}), "bands"),
            (json!({"kind": "stripes", "bands": [[0.2, 0]]}), "bands"),
            (json!({"kind": "stripes", "bands": vec![[0.0, 0.01]; 65]}), "bands"),
            (json!({"kind": "style", "name": "Nope"}), "Nope"),
        ] {
            for ids in [Some(json!([id])), Some(json!([])), None] {
                let mut params = json!({"swatch": "[Black]", "type": kind});
                match &ids {
                    Some(ids) => params["ids"] = ids.clone(),
                    // No ids and nothing selected: the stroke would go to new shapes.
                    None => {
                        s.execute("edit.deselectAll", &json!({})).unwrap();
                    }
                }
                let before = s.doc().unwrap().doc.clone();
                let error = s.execute("object.stroke", &params).unwrap_err();
                assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
                assert!(error.to_string().contains(hint), "{kind} {ids:?}: {error}");
                assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "{kind} {ids:?}: nothing changed");
            }
        }
        s.execute("object.stroke", &json!({"ids": [id], "type": {"kind": "dashed", "pattern": [0, 4, 0.1, 10_000]}})).unwrap();
        s.execute("object.stroke", &json!({"ids": [id], "type": {"kind": "stripes", "bands": [[0, 0.5], [0.5, 0.5]]}})).unwrap();
    }

    /// A stroke style whose stripes or dash pattern can't draw (as a document import may bring in)
    /// is refused by `object.stroke` and by an object style's stroke, and the document stays as it
    /// was; a stroke style that draws is still accepted.
    #[test]
    fn stroke_styles_that_cannot_draw_are_refused() {
        use designcraft_doc::{ItemId, StrokeStyleDef, StrokeType};
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].clone();
        s.edit(|d, _| {
            d.stroke_styles.push(StrokeStyleDef { name: "Empty".into(), kind: StrokeType::Stripes { bands: vec![] } });
            d.stroke_styles.push(StrokeStyleDef { name: "Wide".into(), kind: StrokeType::Stripes { bands: vec![(0.5, 0.7)] } });
            d.stroke_styles.push(StrokeStyleDef { name: "Zeros".into(), kind: StrokeType::Dashed { pattern: vec![0.0, 0.0] } });
            d.stroke_styles.push(StrokeStyleDef { name: "Rails".into(), kind: StrokeType::Stripes { bands: vec![(0.0, 0.3), (0.7, 0.3)] } });
            Ok(())
        })
        .unwrap();
        for name in ["Empty", "Wide", "Zeros"] {
            let kind = json!({"kind": "style", "name": name});
            let before = s.doc().unwrap().doc.clone();
            let error = s.execute("object.stroke", &json!({"ids": [id], "swatch": "[Black]", "type": kind})).unwrap_err();
            assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
            assert!(error.to_string().contains(name), "{name}: {error}");
            let error = s.execute("style.object.create", &json!({"name": format!("S{name}"), "stroke": {"type": kind}})).unwrap_err();
            assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "{name}: nothing changed");
        }
        let rails = json!({"kind": "style", "name": "Rails"});
        s.execute("object.stroke", &json!({"ids": [id], "type": rails})).unwrap();
        s.execute("style.object.create", &json!({"name": "SRails", "stroke": {"type": rails}})).unwrap();
        // A type given to `style.object.create` is checked even when the selected object already has it.
        let item: ItemId = serde_json::from_value(id.clone()).unwrap();
        s.edit(|d, sel| {
            if let Some(it) = d.item_mut(item) {
                it.stroke.kind = StrokeType::Stripes { bands: vec![] };
            }
            sel.items = vec![item];
            Ok(())
        })
        .unwrap();
        let before = s.doc().unwrap().doc.clone();
        let empty = json!({"kind": "stripes", "bands": []});
        let error = s.execute("style.object.create", &json!({"name": "SEmpty", "stroke": {"type": empty}})).unwrap_err();
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "nothing changed");
    }

    #[test]
    fn stroke_types_apply_all_supported_variants() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("strokeStyle.new", &json!({"name": "Rails", "type": "stripes", "bands": [[0, 0.3], [0.7, 0.3]]})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        for kind in [
            json!({"kind": "solid"}),
            json!({"kind": "dashed", "pattern": [8, 2.5]}),
            json!({"kind": "dotted"}),
            json!({"kind": "thickThin"}),
            json!({"kind": "thinThick"}),
            json!({"kind": "thinThin"}),
            json!({"kind": "thickThick"}),
            json!({"kind": "thinThickThin"}),
            json!({"kind": "thickThinThick"}),
            json!({"kind": "wavy"}),
            json!({"kind": "hashed"}),
            json!({"kind": "stripes", "bands": [[0, 0.3], [0.7, 0.3]]}),
            json!({"kind": "style", "name": "Rails"}),
        ] {
            let result = s.execute("object.stroke", &json!({"ids": [id], "type": kind})).unwrap();
            assert_eq!(result["changed"], 1);
            let item = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap();
            assert_eq!(item.stroke.kind, serde_json::from_value::<designcraft_doc::StrokeType>(kind).unwrap());
        }
    }

    /// A tint, weight or miter limit out of range, a gap overprint that isn't true or false, or an
    /// alignment, cap, join or arrowhead name the stroke doesn't have is refused, with or without a
    /// selection, and the document stays as it was. Values at the ends of each range are taken.
    #[test]
    fn stroke_settings_out_of_range_or_unknown_are_refused() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        for (key, value) in [
            ("tint", json!(1.5)),
            ("tint", json!(-0.1)),
            ("tint", json!("half")),
            ("gapTint", json!(2)),
            ("weight", json!(-1)),
            ("weight", json!(1001)),
            ("miterLimit", json!(0.5)),
            ("miterLimit", json!(501)),
            ("gapOverprint", json!("yes")),
            ("align", json!("middle")),
            ("cap", json!("square")),
            ("join", json!("sharp")),
            ("start", json!("arrow")),
            ("end", json!(3)),
        ] {
            for ids in [json!([id]), json!([])] {
                let before = s.doc().unwrap().doc.clone();
                let error = s.execute("object.stroke", &json!({"ids": ids, "swatch": "[Black]", key: value})).unwrap_err();
                assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
                assert!(error.to_string().contains(key), "{key} {value}: {error}");
                assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "{key} {value}: nothing changed");
            }
        }
        let settings = json!({
            "ids": [id], "swatch": "[Black]", "tint": 0, "weight": 1000, "miterLimit": 500, "gapTint": 1, "gapOverprint": true,
            "align": "outside", "cap": "projecting", "join": "bevel", "start": "simpleWide", "end": "bar",
        });
        assert_eq!(s.execute("object.stroke", &settings).unwrap()["changed"], 1);
        let st = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().stroke.clone();
        assert_eq!((st.tint, st.weight, st.miter_limit, st.gap_tint, st.gap_overprint), (0.0, 1000.0, 500.0, 1.0, true));
        assert_eq!(
            (st.align, st.cap, st.join),
            (designcraft_doc::StrokeAlign::Outside, designcraft_doc::Cap::Projecting, designcraft_doc::Join::Bevel)
        );
        assert_eq!((st.start, st.end), (designcraft_doc::Arrowhead::SimpleWide, designcraft_doc::Arrowhead::Bar));
    }
}

#[cfg(test)]
mod swatch_name_tests {
    use serde_json::json;

    #[test]
    fn fills_and_strokes_must_name_a_swatch_and_change_nothing_otherwise() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].clone();
        for (cmd, params, hint) in [
            ("object.fill", json!({"swatch": "Paper", "ids": [id]}), Some("[Paper]")),
            ("object.fill", json!({"swatch": "[black]", "ids": [id]}), Some("[Black]")),
            ("object.fill", json!({"swatch": "Missing Ink", "ids": [id]}), None),
            ("object.stroke", json!({"swatch": "#ff0000", "weight": 4, "ids": [id]}), None),
            ("object.stroke", json!({"gapSwatch": "paper", "ids": [id]}), Some("[Paper]")),
        ] {
            let before = s.doc().unwrap().doc.clone();
            let e = s.execute(cmd, &params).unwrap_err().to_string();
            assert!(e.contains("no swatch named") && e.contains("swatch.create"), "{cmd}: {e}");
            if let Some(h) = hint {
                assert!(e.contains(&format!("did you mean `{h}`")), "{cmd}: {e}");
            }
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc), "{cmd}: nothing changed");
        }
        // Real names, [None] included, still work.
        for sw in ["[Paper]", "[None]", "C=100 M=0 Y=0 K=0"] {
            s.execute("object.fill", &json!({"swatch": sw, "ids": [id]})).unwrap();
            s.execute("object.stroke", &json!({"swatch": sw, "ids": [id]})).unwrap();
        }
    }
}

#[cfg(test)]
mod copy_ids_tests {
    use serde_json::json;

    #[test]
    fn copies_report_their_ids() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        let ids = |r: &serde_json::Value| r["ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect::<Vec<_>>();
        let selected = |s: &crate::Session| s.doc().unwrap().selection.items.iter().map(|i| i.0).collect::<Vec<_>>();
        // Moving reports what moved; copying reports the copies, which are selected.
        assert_eq!(ids(&s.execute("transform.move", &json!({"dx": 5, "dy": 0, "ids": [a]})).unwrap()), [a]);
        assert_eq!(ids(&s.execute("transform.move", &json!({"dx": 5, "dy": 0, "ids": [a], "content": true})).unwrap()), [a]);
        let r = s.execute("transform.move", &json!({"dx": 100, "dy": 0, "copy": true, "ids": [a]})).unwrap();
        let copy = ids(&r);
        assert!(copy.len() == 1 && copy[0] != a && s.doc().unwrap().doc.item(designcraft_doc::ItemId(copy[0])).is_some(), "{r}");
        assert_eq!(selected(&s), copy);
        // Edit › Duplicate.
        let r = s.execute("edit.duplicate", &json!({})).unwrap();
        let dup = ids(&r);
        assert!(dup.len() == 1 && dup[0] != copy[0], "{r}");
        assert_eq!(selected(&s), dup);
        // Step and Repeat: every copy.
        let r = s.execute("edit.stepAndRepeat", &json!({"count": 3, "dx": 0, "dy": 60, "ids": [a]})).unwrap();
        assert_eq!((r["created"].as_u64(), ids(&r).len()), (Some(3), 3), "{r}");
        assert!(ids(&r).iter().all(|i| s.doc().unwrap().doc.item(designcraft_doc::ItemId(*i)).is_some()));
    }

    /// A selected text frame whose story holds a paragraph anchor, a cross-reference to it and a table.
    fn marked_frame(s: &mut crate::Session) -> (u64, designcraft_doc::StoryId) {
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let text = json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Results\nSee "});
        let f = s.execute("frame.create", &text).unwrap()["id"].as_u64().unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 12, "focus": 12})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Results"})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
        s.execute("selection.set", &json!({"ids": [f]})).unwrap();
        (f, sid)
    }

    /// The copy of story `orig` made for item `copy` has a text anchor and a table of its own, and its cross-reference
    /// points at its own anchor. A table command naming the copy's table changes the copy alone.
    fn assert_own_marks(s: &mut crate::Session, orig: designcraft_doc::StoryId, copy: u64) {
        let d = s.doc().unwrap().doc.clone();
        let sid = d.item(designcraft_doc::ItemId(copy)).unwrap().text_frame().unwrap().story;
        assert_ne!(sid, orig);
        let (o, c) = (d.story(orig).unwrap(), d.story(sid).unwrap());
        let (oa, ca) = (o.anchors[0].id, c.anchors[0].id);
        assert_ne!(oa, ca, "the copy's anchor has an id of its own");
        assert_eq!(d.find_anchor(ca).map(|(at, _)| at), Some(sid));
        assert_eq!((o.xrefs[0].target, c.xrefs[0].target), (oa, ca), "each cross-reference points at its own story's anchor");
        let (ot, ct) = (*o.tables.keys().next().unwrap(), *c.tables.keys().next().unwrap());
        assert_ne!(ot, ct, "the copy's table has an id of its own");
        assert_eq!(c.tables[&ct].id, ct);
        assert_eq!(c.paras.iter().filter_map(|pf| pf.table).collect::<Vec<_>>(), [ct], "the copied paragraph holds the copied table");
        d.check().unwrap();
        // The table commands are enabled with the insertion point in a table: here the original's.
        let cell = designcraft_doc::CellAddr { table: ot, row: 0, col: 0 };
        s.edit(|_, sel| {
            sel.text = Some(designcraft_doc::TextSel { story: orig, anchor: 0, focus: 0, frame: None, cell: Some(cell) });
            Ok(())
        })
        .unwrap();
        s.execute("table.insertRow", &json!({"table": ct})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.story(orig).unwrap().tables[&ot].nrows(), 1, "the original table is unchanged");
        assert_eq!(d.story(sid).unwrap().tables[&ct].nrows(), 2);
    }

    #[test]
    fn duplicated_text_gets_anchors_and_tables_of_its_own() {
        let mut s = crate::Session::new();
        let (_, sid) = marked_frame(&mut s);
        let copy = s.execute("edit.duplicate", &json!({})).unwrap()["ids"][0].as_u64().unwrap();
        assert_own_marks(&mut s, sid, copy);
    }

    #[test]
    fn pasted_text_gets_anchors_and_tables_of_its_own() {
        let mut s = crate::Session::new();
        let (_, sid) = marked_frame(&mut s);
        s.execute("edit.copy", &json!({})).unwrap();
        let copy = s.execute("edit.paste", &json!({})).unwrap()["ids"][0].as_u64().unwrap();
        assert_own_marks(&mut s, sid, copy);
    }

    #[test]
    fn duplicated_and_pasted_objects_and_text_keep_their_hyperlinks() {
        use designcraft_doc::{HyperlinkSource, ItemId};
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("hyperlink.create", &json!({"ids": [a], "url": "https://example.com/a"})).unwrap();
        let text = json!({"rect": [72, 200, 400, 300], "content": "text", "text": "Read more here"});
        let t = s.execute("frame.create", &text).unwrap()["id"].as_u64().unwrap();
        let sid = s.doc().unwrap().doc.item(ItemId(t)).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 9})).unwrap();
        s.execute("hyperlink.create", &json!({"url": "https://example.com/more"})).unwrap();
        s.execute("selection.set", &json!({"ids": [a, t]})).unwrap();

        // Each command copies the selection, which is then the copies.
        for commands in [&["edit.duplicate"][..], &["edit.copy", "edit.paste"][..]] {
            let before = s.doc().unwrap().doc.hyperlinks.clone();
            for command in commands {
                s.execute(command, &json!({})).unwrap();
            }
            let st = s.doc().unwrap();
            let d = &st.doc;
            assert_eq!(d.hyperlinks[..before.len()], before[..], "the earlier hyperlinks are unchanged");
            let added = &d.hyperlinks[before.len()..];
            assert_eq!(added.len(), 2, "{commands:?}");
            for id in &st.selection.items {
                let source = match d.item(*id).unwrap().text_frame() {
                    Some(tf) => HyperlinkSource::Text { story: tf.story, start: 5, end: 9 },
                    None => HyperlinkSource::Item { id: *id },
                };
                let original = if matches!(source, HyperlinkSource::Item { .. }) { &before[0] } else { &before[1] };
                assert!(added.iter().any(|h| h.source == source && h.dest == original.dest && h.id != original.id), "{commands:?}");
            }
        }
    }

    #[test]
    fn a_duplicated_link_to_a_copied_anchor_points_at_the_copy() {
        use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, ItemId};
        let mut s = crate::Session::new();
        let (f, sid) = marked_frame(&mut s);
        let anchor = s.doc().unwrap().doc.story(sid).unwrap().anchors[0].id;
        s.edit(|d, _| {
            let id = d.alloc();
            let source = HyperlinkSource::Item { id: ItemId(f) };
            d.hyperlinks.push(Hyperlink { id, name: "own anchor".into(), source, dest: HyperlinkDest::Anchor(anchor), visible: true });
            Ok(json!({}))
        })
        .unwrap();
        let copy = s.execute("edit.duplicate", &json!({})).unwrap()["ids"][0].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        let copied_story = d.item(ItemId(copy)).unwrap().text_frame().unwrap().story;
        let copied_anchor = d.story(copied_story).unwrap().anchors[0].id;
        assert_ne!(copied_anchor, anchor);
        let dests: Vec<_> = d.hyperlinks.iter().map(|h| h.dest.clone()).collect();
        assert_eq!(dests, [HyperlinkDest::Anchor(anchor), HyperlinkDest::Anchor(copied_anchor)]);
    }

    #[test]
    fn hyperlinks_copied_into_another_document_keep_only_destinations_that_still_mean_something() {
        use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, ItemId};
        let mut s = crate::Session::new();
        let (f, sid) = marked_frame(&mut s);
        let anchor = s.doc().unwrap().doc.story(sid).unwrap().anchors[0].id;
        s.execute("hyperlink.create", &json!({"ids": [f], "url": "https://example.com/f"})).unwrap();
        s.edit(|d, _| {
            for (name, dest) in
                [("page", HyperlinkDest::Page(0)), ("own anchor", HyperlinkDest::Anchor(anchor)), ("other anchor", HyperlinkDest::Anchor(anchor + 1))]
            {
                let id = d.alloc();
                d.hyperlinks.push(Hyperlink { id, name: name.into(), source: HyperlinkSource::Item { id: ItemId(f) }, dest, visible: true });
            }
            Ok(json!({}))
        })
        .unwrap();
        let src = s.doc().unwrap().doc.clone();
        let sr = designcraft_doc::SpreadRef::Doc(0);
        let copy = |from, mut dst: designcraft_doc::Document| {
            let new = super::duplicate_from_across(&mut dst, &src, &[ItemId(f)], sr, designcraft_geom::Vec2::ZERO, from).unwrap();
            let copied_story = dst.item(new[0]).unwrap().text_frame().unwrap().story;
            let copied_anchor = dst.story(copied_story).unwrap().anchors[0].id;
            (dst.hyperlinks.iter().map(|h| (h.name.clone(), h.dest.clone())).collect::<Vec<_>>(), copied_anchor)
        };

        // The same document keeps every destination, but for the anchor that came with the copy.
        let (kept, copied_anchor) = copy(super::CopyFrom::SameDocument, (*src).clone());
        let original: Vec<_> = src.hyperlinks.iter().map(|h| (h.name.clone(), h.dest.clone())).collect();
        let mut expected = original.clone();
        for (name, dest) in &mut expected {
            if name == "own anchor" {
                *dest = HyperlinkDest::Anchor(copied_anchor);
            }
        }
        assert_eq!(kept.len(), 2 * original.len());
        assert_eq!(kept[..original.len()], original[..]);
        assert_eq!(kept[original.len()..], expected[..]);

        // Another document gets the link to a URL, and the link to an anchor that came with the copy, pointing at the
        // copy's anchor; a page, or an anchor that did not come, names something of the source document.
        let (kept, copied_anchor) = copy(super::CopyFrom::OtherDocument, designcraft_doc::Document::new(&Default::default()));
        assert_ne!(copied_anchor, anchor);
        let names: Vec<_> = kept.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(kept.contains(&(original[0].0.clone(), original[0].1.clone())), "the URL link is kept: {kept:?}");
        assert!(kept.contains(&("own anchor".to_string(), HyperlinkDest::Anchor(copied_anchor))), "{kept:?}");
    }

    #[test]
    fn paste_keeps_page_links_only_in_the_document_the_copy_was_made_in() {
        use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, ItemId};
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            let id = d.alloc();
            d.hyperlinks.push(Hyperlink {
                id,
                name: "page".into(),
                source: HyperlinkSource::Item { id: ItemId(a) },
                dest: HyperlinkDest::Page(0),
                visible: true,
            });
            Ok(json!({}))
        })
        .unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let pages = |s: &crate::Session| s.doc().unwrap().doc.hyperlinks.iter().filter(|h| h.dest == HyperlinkDest::Page(0)).count();
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(pages(&s), 2, "pasted in the document it was copied in");
        // The clipboard as another document, or another process, left it.
        s.clipboard.as_mut().unwrap().source = None;
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(pages(&s), 2, "pasted in another document");
    }

    #[test]
    fn duplicated_parent_spreads_keep_the_hyperlinks_of_their_objects() {
        use designcraft_doc::HyperlinkSource;
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let parent = json!({"kind": "parent", "index": 0});
        let a = s.execute("frame.create", &json!({"spread": parent, "rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("hyperlink.create", &json!({"ids": [a], "url": "https://example.com/a"})).unwrap();
        let new = s.execute("layout.parents.duplicate", &json!({"parent": "A-Parent"})).unwrap()["id"].as_u64();
        let d = &s.doc().unwrap().doc;
        let copy = d.parents.iter().find(|p| Some(p.id.0) == new).unwrap().items[0].id;
        assert_eq!(d.hyperlinks.len(), 2);
        assert_eq!((&d.hyperlinks[1].source, &d.hyperlinks[1].dest), (&HyperlinkSource::Item { id: copy }, &d.hyperlinks[0].dest));
    }

    #[test]
    fn duplicated_spreads_get_anchors_and_tables_of_their_own() {
        let mut s = crate::Session::new();
        let (f, sid) = marked_frame(&mut s);
        s.execute("layout.pages.duplicateSpread", &json!({"spread": 0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let copy = d.spreads[1].items.iter().find(|i| i.text_frame().is_some()).unwrap().id.0;
        assert_ne!(copy, f);
        assert_own_marks(&mut s, sid, copy);
    }

    #[test]
    fn copied_text_gives_tables_in_its_cells_ids_of_their_own() {
        use std::sync::Arc;

        fn table_ids(st: &designcraft_doc::Story, out: &mut Vec<u64>) {
            for (id, t) in &st.tables {
                out.push(*id);
                for c in &t.cells {
                    table_ids(&c.text, out);
                }
            }
        }
        let cell = |st: &designcraft_doc::Story| st.tables.values().next().unwrap().cells[0].text.clone();
        let mut s = crate::Session::new();
        let (f, sid) = marked_frame(&mut s);
        // The table's first cell holds a table.
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let inner = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 40.0);
        let st = d.story_mut(sid).unwrap();
        let text = &mut Arc::make_mut(st.tables.values_mut().next().unwrap()).cells[0].text;
        text.insert_table(text.len(), inner);
        for copy_cmd in ["edit.duplicate", "edit.paste"] {
            if copy_cmd == "edit.paste" {
                s.execute("selection.set", &json!({"ids": [f]})).unwrap();
                s.execute("edit.copy", &json!({})).unwrap();
            }
            let copy = s.execute(copy_cmd, &json!({})).unwrap()["ids"][0].as_u64().unwrap();
            let d = &s.doc().unwrap().doc;
            let csid = d.item(designcraft_doc::ItemId(copy)).unwrap().text_frame().unwrap().story;
            let (o, c) = (d.story(sid).unwrap(), d.story(csid).unwrap());
            let (oc, cc) = (cell(o), cell(c));
            let (oi, ci) = (*oc.tables.keys().next().unwrap(), *cc.tables.keys().next().unwrap());
            assert_ne!(oi, ci, "{copy_cmd}: the copied cell's table has an id of its own");
            assert_eq!(cc.tables[&ci].id, ci);
            assert_eq!(cc.paras.iter().filter_map(|pf| pf.table).collect::<Vec<_>>(), [ci], "the cell's paragraph holds the copied table");
            let mut ids = Vec::new();
            for st in d.stories.values() {
                table_ids(st, &mut ids);
            }
            let unique: std::collections::HashSet<_> = ids.iter().collect();
            assert_eq!(unique.len(), ids.len(), "{copy_cmd}: no two tables share an id: {ids:?}");
        }
    }

    #[test]
    fn groups_nested_too_deeply_are_not_copied() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = |s: &mut crate::Session| s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        let mut g = frame(&mut s);
        for _ in 0..=super::MAX_COPY_DEPTH {
            let other = frame(&mut s);
            g = s.execute("object.group", &json!({"ids": [g, other]})).unwrap()["id"].as_u64().unwrap();
        }
        let text = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "text", "text": "Host"})).unwrap()["id"].as_u64();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(text.unwrap())).unwrap().text_frame().unwrap().story;
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("transform.move", &json!({"dx": 10, "dy": 0, "copy": true, "ids": [g]})).is_err());
        assert_eq!(s.doc().unwrap().doc, before, "nothing is copied");
        // Nor pasted into text as an anchored object.
        s.execute("selection.set", &json!({"ids": [g]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
        assert!(s.execute("edit.paste", &json!({})).is_err());
        assert_eq!(s.doc().unwrap().doc, before, "nothing is pasted");
    }

    #[test]
    fn tables_nested_too_deeply_in_cells_are_not_copied() {
        use std::sync::Arc;

        // The first cell of the story's table holds `n` tables, each in the first cell of the one before.
        fn nested(n: usize) -> crate::Session {
            let mut s = crate::Session::new();
            let (f, sid) = marked_frame(&mut s);
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let mut chain: Option<designcraft_doc::Table> = None;
            for _ in 0..n {
                let mut t = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 40.0);
                if let Some(inner) = chain.take() {
                    t.cells[0].text.insert_table(0, inner);
                }
                chain = Some(t);
            }
            let st = d.story_mut(sid).unwrap();
            let text = &mut Arc::make_mut(st.tables.values_mut().next().unwrap()).cells[0].text;
            text.insert_table(text.len(), chain.unwrap());
            s.execute("selection.set", &json!({"ids": [f]})).unwrap();
            s
        }
        let mut s = nested(super::MAX_COPY_DEPTH);
        s.execute("edit.duplicate", &json!({})).unwrap();
        let mut s = nested(super::MAX_COPY_DEPTH + 1);
        let before = s.doc().unwrap().doc.clone();
        let e = s.execute("edit.duplicate", &json!({})).unwrap_err().to_string();
        assert!(e.contains("too deeply to copy"), "{e}");
        assert_eq!(s.doc().unwrap().doc, before, "nothing is copied");
        s.execute("edit.copy", &json!({})).unwrap();
        assert!(s.execute("edit.paste", &json!({})).is_err());
        assert_eq!(s.doc().unwrap().doc, before, "nothing is pasted");
    }

    #[test]
    fn objects_anchored_in_cells_nested_too_deeply_are_not_copied() {
        use std::sync::Arc;

        // The first cell of the story's table holds `n` tables, each in the first cell of the one before, and the cell
        // of the innermost one holds an anchored object.
        fn nested(n: usize) -> crate::Session {
            let mut s = crate::Session::new();
            let (f, sid) = marked_frame(&mut s);
            let leaf = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap();
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let item = d.item(designcraft_doc::ItemId(leaf)).cloned().unwrap();
            Arc::make_mut(&mut d.spreads[0]).items.retain(|i| i.id.0 != leaf);
            let mut chain: Option<designcraft_doc::Table> = None;
            for _ in 0..n {
                let mut t = designcraft_doc::Table::new(d.alloc(), 1, 1, 0, 0, 40.0);
                match chain.take() {
                    Some(inner) => {
                        t.cells[0].text.insert_table(0, inner);
                    }
                    None => {
                        t.cells[0].text.insert_object(0, designcraft_doc::AnchoredObject::new(item.clone(), Default::default()));
                    }
                }
                chain = Some(t);
            }
            let st = d.story_mut(sid).unwrap();
            let text = &mut Arc::make_mut(st.tables.values_mut().next().unwrap()).cells[0].text;
            text.insert_table(text.len(), chain.unwrap());
            s.execute("selection.set", &json!({"ids": [f]})).unwrap();
            s
        }
        let mut s = nested(super::MAX_COPY_DEPTH - 1);
        s.execute("edit.duplicate", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.anchored_items().len(), 2, "the anchored object is copied");
        let mut s = nested(super::MAX_COPY_DEPTH);
        let before = s.doc().unwrap().doc.clone();
        let e = s.execute("edit.duplicate", &json!({})).unwrap_err().to_string();
        assert!(e.contains("too deeply to copy"), "{e}");
        assert_eq!(s.doc().unwrap().doc, before, "nothing is copied");
    }

    #[test]
    fn pasted_cross_references_follow_the_pasted_anchors_of_other_stories() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = |s: &mut crate::Session, rect: [f64; 4], text: &str| {
            let id = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap();
            (id, s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().text_frame().unwrap().story)
        };
        // Each story refers to the other, so one of the two is pasted before its destination.
        let (a, first) = frame(&mut s, [72.0, 72.0, 300.0, 200.0], "Methods, see ");
        let (b, second) = frame(&mut s, [72.0, 300.0, 300.0, 400.0], "Results, see ");
        s.execute("text.select", &json!({"story": first.0, "anchor": 13, "focus": 13})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Results"})).unwrap();
        s.execute("text.select", &json!({"story": second.0, "anchor": 13, "focus": 13})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Methods"})).unwrap();
        s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        // Into another document, which holds no anchor of the original's: its stories get other ids.
        s.execute("file.new", &json!({})).unwrap();
        for _ in 0..3 {
            frame(&mut s, [0.0, 0.0, 50.0, 50.0], "");
        }
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        let ids = s.execute("edit.paste", &json!({})).unwrap()["ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect::<Vec<_>>();
        let d = &s.doc().unwrap().doc;
        let story = |id: u64| d.story(d.item(designcraft_doc::ItemId(id)).unwrap().text_frame().unwrap().story).unwrap();
        for (refers, dest) in [(story(ids[0]), story(ids[1])), (story(ids[1]), story(ids[0]))] {
            assert_eq!(refers.xrefs[0].target, dest.anchors[0].id, "the cross-reference points at the pasted destination");
            assert_eq!(d.find_anchor(refers.xrefs[0].target).map(|(at, _)| at), Some(dest.id));
        }
    }

    /// The first copy's new anchor id is the second original's anchor id, as can happen between two documents.
    #[test]
    fn copied_cross_references_keep_their_destination_when_new_ids_repeat_old_ones() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.edit(|d, _| {
            d.next_id += 1000;
            Ok(())
        })
        .unwrap();
        let frame = |s: &mut crate::Session, rect: [f64; 4], text: &str| {
            let id = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap();
            (designcraft_doc::ItemId(id), s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().text_frame().unwrap().story)
        };
        let (a, first) = frame(&mut s, [72.0, 72.0, 300.0, 200.0], "Methods, see ");
        let (b, second) = frame(&mut s, [72.0, 300.0, 300.0, 400.0], "Results");
        s.execute("text.select", &json!({"story": first.0, "anchor": 13, "focus": 13})).unwrap();
        s.execute("xref.insert", &json!({"paragraph": "Methods"})).unwrap();
        s.execute("text.select", &json!({"story": second.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("anchor.create", &json!({"name": "Results"})).unwrap();
        let src = s.doc().unwrap().doc.as_ref().clone();
        assert_eq!(src.story(second).unwrap().anchors[0].id, (second.0 << 24) + 1);
        // The copy of `first` gets story id `second`: one id goes to the frame, the next to its story.
        let mut t = crate::Session::new();
        t.execute("file.new", &json!({})).unwrap();
        let mut dst = t.doc().unwrap().doc.as_ref().clone();
        assert!(dst.next_id < second.0 - 2);
        dst.next_id = second.0 - 2;
        let ids = super::duplicate_from(&mut dst, &src, &[a, b], designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Vec2::ZERO).unwrap();
        let story = |id: designcraft_doc::ItemId| dst.story(dst.item(id).unwrap().text_frame().unwrap().story).unwrap();
        let (one, two) = (story(ids[0]), story(ids[1]));
        assert_eq!(one.id, second);
        assert_eq!(one.xrefs[0].target, one.anchors[0].id, "the copy still refers to its own paragraph");
        assert_ne!(two.anchors[0].id, one.anchors[0].id);
    }
}

#[cfg(test)]
mod tint_alone_tests {
    use serde_json::json;

    #[test]
    fn a_tint_alone_keeps_each_swatch_and_leaves_no_stroke_alone() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [60, 0, 110, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a]})).unwrap();
        s.execute("object.fill", &json!({"swatch": "C=100 M=0 Y=0 K=0", "ids": [b]})).unwrap();
        s.execute("object.stroke", &json!({"swatch": "[None]", "ids": [a, b]})).unwrap();
        // Fill tint on both: each keeps its swatch.
        s.execute("object.fill", &json!({"tint": 0.25, "ids": [a, b]})).unwrap();
        let item = |s: &crate::Session, id: u64| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
        assert_eq!((item(&s, a).fill.swatch.as_str(), item(&s, a).fill.tint), ("[Black]", 0.25));
        assert_eq!((item(&s, b).fill.swatch.as_str(), item(&s, b).fill.tint), ("C=100 M=0 Y=0 K=0", 0.25));
        // A swatch alone is 100%.
        s.execute("object.fill", &json!({"swatch": "[Paper]", "ids": [a]})).unwrap();
        assert_eq!(item(&s, a).fill.tint, 1.0);
        // A stroke tint on no stroke: still no stroke.
        s.execute("object.stroke", &json!({"tint": 0.5, "ids": [a]})).unwrap();
        assert!(item(&s, a).stroke.is_none(), "{:?}", item(&s, a).stroke);
        assert!(s.execute("object.fill", &json!({"ids": [a]})).is_err(), "neither swatch nor tint");
    }
}

#[cfg(test)]
mod content_transform_tests {
    use serde_json::json;

    use crate::Session;

    /// A rotated graphic frame holding a 200 x 100 image, its content selected.
    fn rotated_frame_with_image() -> (Session, u64) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        let png = designcraft_render::Rendered { width: 200, height: 100, pixels: vec![200u8; 200 * 100 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
        s.execute("transform.rotate", &json!({"ids": [f], "angle": -45})).unwrap();
        s.execute("selection.set", &json!({"ids": [f], "content": true})).unwrap();
        (s, f)
    }

    #[test]
    fn content_bounds_resize_the_graphic_and_leave_the_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        let png = designcraft_render::Rendered { width: 200, height: 100, pixels: vec![200u8; 200 * 100 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
        let bounds = |s: &Session| {
            let it = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap().clone();
            let g = it.graphic().unwrap().clone();
            (it.bounds(), (it.xf * g.xf).transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1)))
        };
        let (frame0, _) = bounds(&s);
        // The handles' drag: the image to (20, 40)–(420, 240), one undo step; the frame stays.
        s.execute("transform.set", &json!({"ids": [f], "content": true, "bounds": [20, 40, 420, 240]})).unwrap();
        let (frame1, g1) = bounds(&s);
        assert_eq!(frame1, frame0);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(near(g1.x0, 20.0) && near(g1.y0, 40.0) && near(g1.x1, 420.0) && near(g1.y1, 240.0), "{g1:?}");
        // Dragged past the opposite edge: normalized, never empty.
        s.execute("transform.set", &json!({"ids": [f], "content": true, "bounds": [300, 300, 300, 100]})).unwrap();
        let (_, g2) = bounds(&s);
        assert!(g2.width() > 0.0 && near(g2.y0, 100.0) && near(g2.y1, 300.0), "{g2:?}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(near(bounds(&s).1.x1, 420.0));
    }

    #[test]
    fn rotating_the_content_leaves_the_frame_as_it_is() {
        let (mut s, f) = rotated_frame_with_image();
        let before = s.execute("transform.info", &json!({"ids": [f]})).unwrap();
        assert!((before["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6 && (before["content"]["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6);
        // The tutorial's step: the image straightened inside its tilted frame.
        s.execute("transform.set", &json!({"rotation": 0})).unwrap();
        let after = s.execute("transform.info", &json!({"ids": [f]})).unwrap();
        assert!((after["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6, "the frame stays at -45: {after}");
        assert!(after["content"]["rotation"].as_f64().unwrap().abs() < 1e-6, "the image is upright: {after}");
        // Scale and position act on the image too.
        s.execute("transform.set", &json!({"scaleX": 50, "scaleY": 50})).unwrap();
        let info = s.execute("transform.info", &json!({"ids": [f]})).unwrap();
        assert!((info["content"]["scaleX"].as_f64().unwrap() - 50.0).abs() < 1e-6, "{info}");
        assert!((info["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6);
        // One undo step each.
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let undone = s.execute("transform.info", &json!({"ids": [f]})).unwrap();
        assert!((undone["content"]["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6, "{undone}");
    }

    #[test]
    fn with_the_graphic_selected_transform_info_reports_the_graphic() {
        let (mut s, f) = rotated_frame_with_image();
        s.execute("transform.set", &json!({"rotation": 0})).unwrap();
        // What the Control bar and Properties read: the graphic's 0, not the frame's -45, so a
        // spinner step from it gives 1, not -44.
        let info = s.execute("transform.info", &json!({})).unwrap();
        assert!(info["rotation"].as_f64().unwrap().abs() < 1e-6, "{info}");
        let rot = info["rotation"].as_f64().unwrap() + 1.0;
        s.execute("transform.set", &json!({"rotation": rot})).unwrap();
        let after = s.execute("transform.info", &json!({"ids": [f]})).unwrap();
        assert!((after["content"]["rotation"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{after}");
        assert!((after["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6, "the frame stays: {after}");
        // `id` names the target explicitly, like `ids`: the frame.
        let by_id = s.execute("transform.info", &json!({"id": f})).unwrap();
        assert!((by_id["rotation"].as_f64().unwrap() + 45.0).abs() < 1e-6, "{by_id}");
    }

    #[test]
    fn the_graphic_moves_to_x_and_y_from_the_rulers_zero_point() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        let png = designcraft_render::Rendered { width: 200, height: 100, pixels: vec![200u8; 200 * 100 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&png), "name": "a.png", "frame": f})).unwrap();
        s.execute("view.zeroPoint", &json!({"at": [72, 36]})).unwrap();
        s.execute("selection.set", &json!({"ids": [f], "content": true})).unwrap();
        s.execute("transform.set", &json!({"x": 10, "y": 20, "ref": 0})).unwrap();
        // The graphic's top-left, measured from the zero point (what the Transform fields show).
        let d = &s.doc().unwrap().doc;
        let id = designcraft_doc::ItemId(f);
        let loc = d.find(id).unwrap();
        let it = d.item(id).unwrap();
        let g = it.graphic().unwrap();
        let b = (d.parent_xf(&loc) * it.xf * g.xf).transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1));
        let o = d.ruler_origin(loc.spread, b.center().x).unwrap();
        assert!(o.x > 0.0 && o.y > 0.0, "the zero point moved: {o:?}");
        assert!((b.x0 - o.x - 10.0).abs() < 1e-6 && (b.y0 - o.y - 20.0).abs() < 1e-6, "{b:?} from {o:?}");
        // The frame stays.
        assert!((it.bounds().x0 - 100.0).abs() < 1e-6, "{:?}", it.bounds());
    }

    #[test]
    fn a_locked_frame_records_no_undo_step() {
        let (mut s, f) = rotated_frame_with_image();
        s.execute("object.lock", &json!({"ids": [f]})).unwrap();
        s.execute("selection.set", &json!({"ids": [f], "content": true})).unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        assert_eq!(s.execute("transform.set", &json!({"rotation": 0})).unwrap()["changed"], 0);
        assert_eq!(s.doc().unwrap().history.undo.len(), undo, "no empty undo step");
    }

    #[test]
    fn a_frame_selection_still_transforms_the_frame_and_an_empty_frame_has_no_content() {
        let (mut s, f) = rotated_frame_with_image();
        // `content: false` (or a frame selection) turns frame and image together.
        s.execute("transform.set", &json!({"rotation": 0, "content": false})).unwrap();
        let info = s.execute("transform.info", &json!({"ids": [f]})).unwrap();
        assert!(info["rotation"].as_f64().unwrap().abs() < 1e-6, "{info}");
        let e = s.execute("frame.create", &json!({"rect": [400, 100, 500, 200], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        assert!(s.execute("transform.set", &json!({"ids": [e], "content": true, "rotation": 10})).is_err());
    }
}

#[cfg(test)]
mod fit_text_frame_tests {
    use super::*;

    fn frame(s: &mut Session, rect: [f64; 4], text: &str) -> ItemId {
        let id = ItemId(s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap());
        s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 30}})).unwrap();
        id
    }

    fn bounds(s: &Session, id: ItemId) -> Rect {
        s.doc().unwrap().doc.item(id).unwrap().bounds()
    }

    #[test]
    fn fit_frame_to_content_fits_a_text_frame_to_its_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "INDESIGN");
        // The height only (a top or bottom handle): the width stays.
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ids": [id.0]})).unwrap();
        let h = bounds(&s, id);
        assert!(h.x1 == 500.0 && h.y0 == 100.0 && h.height() > 30.0 && h.height() < 45.0, "{h:?}");
        // Both (a corner handle, or the menu): around the line.
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        assert!(b.x0 == 100.0 && b.width() > 100.0 && b.width() < 250.0, "{b:?}");
        let d = s.doc().unwrap().doc.clone();
        let sid = d.item(id).unwrap().text_frame().unwrap().story;
        let cs = s.cache.get(&d, sid, None);
        assert!(!cs.is_overset(), "still fits");
        // The bottom is on the baseline, so a frame scaled up with its text still fits.
        let baseline = cs.frame(id).unwrap().lines[0].baseline;
        assert!((b.y1 - baseline).abs() < 1e-9, "{b:?} {baseline}");
    }

    #[test]
    fn fit_frame_to_content_closes_in_on_a_centred_title() {
        // The menu, shortcut and buttons pass no reference point: a centred title keeps its place
        // and the frame closes in on it from both sides, so the frame centres the visible text.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Title");
        s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
        let ink = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let cs = s.cache.get(d, sid, None);
            let g = &cs.frame(id).unwrap().lines[0].glyphs;
            (g.first().unwrap().x, g.last().map(|g| g.x + g.adv).unwrap())
        };
        let (l0, r0) = ink(&s);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        let (l1, r1) = ink(&s);
        assert!((l1 - l0).abs() < 0.01 && (r1 - r0).abs() < 0.01, "the title moved: {l0}..{r0} -> {l1}..{r1}");
        assert!(b.x0 > 100.0 && b.x1 < 500.0, "closes in from both sides: {b:?}");
        assert!(((b.x0 + b.x1) * 0.5 - (l1 + r1) * 0.5).abs() < 0.5, "centred on its text: {b:?} {l1}..{r1}");
    }

    #[test]
    fn fit_frame_to_content_keeps_a_centred_line_with_a_negative_first_line_indent_inside() {
        // The line sits half the indent left of the frame's centre, so the frame has to be wide
        // enough for it to stay inside, in place.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Title");
        s.execute("type.para", &json!({"attrs": {"align": "center", "firstLineIndent": -12.0}})).unwrap();
        let ink = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let cs = s.cache.get(d, sid, None);
            let g = &cs.frame(id).unwrap().lines[0].glyphs;
            (g.first().unwrap().x, g.last().map(|g| g.x + g.adv).unwrap())
        };
        let (l0, r0) = ink(&s);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        let (l1, r1) = ink(&s);
        assert!((l1 - l0).abs() < 0.01 && (r1 - r0).abs() < 0.01, "the title moved: {l0}..{r0} -> {l1}..{r1}");
        assert!(b.x0 <= l1 + 0.01 && r1 <= b.x1 + 0.01, "the title sticks out of {b:?}: {l1}..{r1}");
    }

    #[test]
    fn fit_frame_to_content_counts_both_sides_of_an_overfull_centred_line() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let wide = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "INDESIGN");
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [wide.0]})).unwrap();
        let word = bounds(&s, wide).width();
        // The word doesn't fit the 30 pt column: centred, it hangs out on both sides.
        let narrow = frame(&mut s, [100.0, 100.0, 130.0, 300.0], "INDESIGN");
        s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
        s.execute("type.char", &json!({"attrs": {"noBreak": true}})).unwrap();
        // Left edge kept (ref 0): the frame grows right by what the word hangs out on both sides.
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ref": 0, "ids": [narrow.0]})).unwrap();
        let b = bounds(&s, narrow);
        assert!(b.x0 == 100.0 && (b.width() - word).abs() < 0.5, "{b:?} {word}");
    }

    #[test]
    fn fit_frame_to_content_leaves_no_gap_beside_a_negative_first_line_indent() {
        // Regression: glyphs left of the line's slot counted as an overfull centred line's
        // overhang, so the frame kept that much empty width on the right.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let fitted = |s: &mut Session, attrs: Value| {
            let id = frame(s, [100.0, 100.0, 500.0, 300.0], "INDESIGN");
            s.execute("type.para", &json!({ "attrs": attrs })).unwrap();
            s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ref": 0, "ids": [id.0]})).unwrap();
            let d = s.doc().unwrap().doc.clone();
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let end = s.cache.get(&d, sid, None).frame(id).unwrap().lines[0].end_x;
            (bounds(s, id), end)
        };
        let (b, end) = fitted(&mut s, json!({"firstLineIndent": -12.0}));
        assert!(b.x0 == 100.0 && (b.x1 - end).abs() < 0.01, "{b:?}, line ends at {end}");
        // A centred line that fits its measure has no overhang either: as wide as without the indent.
        let (plain, _) = fitted(&mut s, json!({"align": "center"}));
        let (indented, _) = fitted(&mut s, json!({"align": "center", "firstLineIndent": -12.0}));
        assert!((indented.width() - (plain.width() - 6.0)).abs() < 0.01, "{indented:?} {plain:?}");
    }

    #[test]
    fn fit_frame_to_content_grows_a_frame_with_overset_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 300.0, 140.0], "one two three four five six seven eight nine ten eleven twelve");
        let d = s.doc().unwrap().doc.clone();
        let sid = d.item(id).unwrap().text_frame().unwrap().story;
        assert!(s.cache.get(&d, sid, None).is_overset());
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ids": [id.0]})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(!s.cache.get(&d, sid, None).is_overset(), "{:?}", bounds(&s, id));
        assert!(bounds(&s, id).height() > 100.0);
        assert!(s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "diagonal", "ids": [id.0]})).is_err());
    }

    #[test]
    fn fitting_text_keeps_columns_and_vertical_justification() {
        use designcraft_doc::VerticalJustification::{Bottom, Center, Justify, Top};
        for columns in [1, 2] {
            for justification in [Top, Bottom, Center, Justify] {
                let mut s = Session::new();
                s.execute("file.new", &json!({})).unwrap();
                let id = frame(&mut s, [100.0, 100.0, 500.0, 500.0], "one two three four five six seven eight nine ten eleven twelve");
                let options = &mut Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().text_frame_mut().unwrap().options;
                options.columns = columns;
                options.vertical_justification = justification;
                s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height"})).unwrap();
                let d = &s.doc().unwrap().doc;
                let it = d.item(id).unwrap();
                let tf = it.text_frame().unwrap();
                let composed = s.cache.get(d, tf.story, None);
                assert!(!composed.is_overset(), "{columns} {justification:?}");
                assert!(it.bounds().height() < 250.0, "{columns} {justification:?}: {:?}", it.bounds());
                assert_eq!(tf.options.vertical_justification, justification);
                assert_eq!(tf.options.columns, columns);
                if columns == 2 {
                    let ft = composed.frame(id).unwrap();
                    assert!(ft.lines.iter().any(|l| l.column == 1), "both columns stay in use: {ft:?}");
                }
            }
        }
    }

    #[test]
    fn graphic_fitting_obeys_each_axis_and_locked_text_and_graphics_stay_put() {
        for graphic in [false, true] {
            for lock_layer in [false, true] {
                let mut s = Session::new();
                s.execute("file.new", &json!({})).unwrap();
                let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Fit me");
                if graphic {
                    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
                    s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "test.png", "frame": id.0})).unwrap();
                    let it = Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap();
                    let Content::Graphic(g) = &mut it.content else { panic!("graphic") };
                    g.xf = Affine::translate((80.0, 90.0)) * Affine::scale(3.0);
                    let original = it.inner_bounds();
                    s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ids": [id.0]})).unwrap();
                    let fitted = s.doc().unwrap().doc.item(id).unwrap().inner_bounds();
                    assert_eq!(fitted, Rect::new(80.0, original.y0, 200.0, original.y1));
                    Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().path = shapes::rectangle(original);
                    s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ids": [id.0]})).unwrap();
                    assert_eq!(s.doc().unwrap().doc.item(id).unwrap().inner_bounds(), Rect::new(original.x0, 90.0, original.x1, 150.0));
                    Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().path = shapes::rectangle(original);
                }
                let before = bounds(&s, id);
                if lock_layer {
                    let layer = s.doc().unwrap().doc.item(id).unwrap().layer;
                    Arc::make_mut(&mut s.doc_mut().unwrap().doc).layer_mut(layer).unwrap().locked = true;
                } else {
                    Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().locked = true;
                }
                s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [id.0]})).unwrap();
                assert_eq!(bounds(&s, id), before, "graphic={graphic}, layer={lock_layer}");
            }
        }
    }

    #[test]
    fn an_unfittable_frame_returns_an_error_without_changing_any_target() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Fits");
        let b = frame(&mut s, [100.0, 400.0, 500.0, 600.0], "Cannot fit");
        Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(b).unwrap().text_frame_mut().unwrap().options.first_baseline_min = 30_000.0;
        let before = [bounds(&s, a), bounds(&s, b)];
        assert!(s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [a.0, b.0]})).is_err());
        assert_eq!([bounds(&s, a), bounds(&s, b)], before);
    }

    #[test]
    fn bottom_aligned_fit_keeps_bottom_edge_and_text_in_place() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Line one\nLine two");
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "verticalJustification": "bottom"})).unwrap();
        let baselines = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let cs = s.cache.get(d, sid, None);
            (!cs.is_overset(), cs.frame(id).unwrap().lines.iter().map(|l| l.baseline).collect::<Vec<_>>())
        };
        let (ok0, lines0) = baselines(&s);
        assert!(ok0 && lines0.len() == 2);

        // Top-edge double click sends ref = 7 (bottom-center fixed): top edge drops onto the text.
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ref": 7, "ids": [id.0]})).unwrap();
        let b1 = bounds(&s, id);
        let (ok1, lines1) = baselines(&s);
        assert!(ok1 && (b1.y1 - 300.0).abs() < 1e-9 && b1.y0 > 200.0 && b1.x0 == 100.0 && b1.x1 == 500.0, "{b1:?}");
        assert!((lines1[0] - lines0[0]).abs() < 1e-6 && (lines1[1] - lines0[1]).abs() < 1e-6, "{lines0:?} vs {lines1:?}");

        // Without an explicit ref (menu Fit Frame to Content), bottom-aligned frames also keep their bottom edge.
        s.execute("transform.resize", &json!({"ids": [id.0], "from": [b1.x0, b1.y0, b1.x1, b1.y1], "to": [100.0, 100.0, 500.0, 300.0]})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ids": [id.0]})).unwrap();
        let b2 = bounds(&s, id);
        let (ok2, lines2) = baselines(&s);
        assert!(ok2 && (b2.y1 - 300.0).abs() < 1e-9 && (b2.y0 - b1.y0).abs() < 1e-6, "{b2:?} vs {b1:?}");
        assert!((lines2[0] - lines0[0]).abs() < 1e-6 && (lines2[1] - lines0[1]).abs() < 1e-6, "{lines0:?} vs {lines2:?}");

        // Invalid `ref` is rejected without touching the frame.
        for bad_ref in [json!(9), json!(-1), json!("bottom")] {
            assert!(s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ref": bad_ref, "ids": [id.0]})).is_err(), "{bad_ref}");
        }
        assert_eq!(bounds(&s, id), b2);
    }

    #[test]
    fn fit_frame_keeps_anchor_for_overset_corners_center_and_rotation() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // Overset bottom-aligned frame grows upward while bottom edge stays put.
        let id = frame(&mut s, [100.0, 265.0, 500.0, 300.0], "one\ntwo\nthree\nfour");
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "verticalJustification": "bottom"})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ref": 7, "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        let d = s.doc().unwrap().doc.clone();
        let sid = d.item(id).unwrap().text_frame().unwrap().story;
        assert!(!s.cache.get(&d, sid, None).is_overset() && (b.y1 - 300.0).abs() < 1e-9 && b.y0 < 200.0, "{b:?}");

        // Top-left corner double-click (ref = 8) on bottom-aligned text keeps bottom-right fixed.
        let corner = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT");
        s.execute("object.textFrameOptions", &json!({"ids": [corner.0], "verticalJustification": "bottom", "inset": [4, 6, 8, 10]})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "both", "ref": 8, "ids": [corner.0]})).unwrap();
        let cb = bounds(&s, corner);
        assert!((cb.x1 - 500.0).abs() < 1e-9 && (cb.y1 - 300.0).abs() < 1e-9, "bottom-right pinned: {cb:?}");
        assert!(cb.width() < 200.0 && cb.height() < 60.0, "shrunk flush around short line: {cb:?}");
        let d = s.doc().unwrap().doc.clone();
        let it = d.item(corner).unwrap();
        let sid = it.text_frame().unwrap().story;
        let cs = s.cache.get(&d, sid, None);
        assert!(!cs.is_overset());
        // The descenders are deeper than the 8 pt bottom inset, so they end on the frame's bottom edge.
        let line = &cs.frame(corner).unwrap().lines[0];
        assert!(line.descent > 8.0 && (line.baseline + line.descent - cb.y1).abs() < 1e-6, "{line:?} in {cb:?}");

        // Center-justified without ref keeps vertical center and text baselines in place.
        let ctr = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Centered");
        s.execute("object.textFrameOptions", &json!({"ids": [ctr.0], "verticalJustification": "center"})).unwrap();
        let ctr_sid = s.doc().unwrap().doc.item(ctr).unwrap().text_frame().unwrap().story;
        let ctr_y0 = s.cache.get(&s.doc().unwrap().doc, ctr_sid, None).frame(ctr).unwrap().lines[0].baseline;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ids": [ctr.0]})).unwrap();
        let ctr_b = bounds(&s, ctr);
        let ctr_cs = s.cache.get(&s.doc().unwrap().doc, ctr_sid, None);
        assert!(!ctr_cs.is_overset() && (ctr_b.center().y - 200.0).abs() < 1e-6 && ctr_b.height() < 50.0, "{ctr_b:?}");
        let ctr_y1 = ctr_cs.frame(ctr).unwrap().lines[0].baseline;
        assert!((ctr_y1 - ctr_y0).abs() < 1e-3, "center-VJ baseline shifted: {ctr_y0} -> {ctr_y1}");

        // Top and Justify without ref stay anchored to the top edge.
        for vj in ["top", "justify"] {
            let f = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Anchored top\nLine two");
            s.execute("object.textFrameOptions", &json!({"ids": [f.0], "verticalJustification": vj})).unwrap();
            s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ids": [f.0]})).unwrap();
            let fb = bounds(&s, f);
            let f_sid = s.doc().unwrap().doc.item(f).unwrap().text_frame().unwrap().story;
            assert!(!s.cache.get(&s.doc().unwrap().doc, f_sid, None).is_overset());
            assert!((fb.y0 - 100.0).abs() < 1e-9 && fb.height() < 100.0, "{vj}: {fb:?}");
        }

        // Right-aligned text fitted without ref keeps its right edge and place; the frame closes in from the left.
        let right = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT");
        s.execute("type.para", &json!({"attrs": {"align": "right"}})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [right.0], "verticalJustification": "bottom"})).unwrap();
        let right_sid = s.doc().unwrap().doc.item(right).unwrap().text_frame().unwrap().story;
        let glyph_x0 = s.cache.get(&s.doc().unwrap().doc, right_sid, None).frame(right).unwrap().lines[0].glyphs[0].x;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "both", "ids": [right.0]})).unwrap();
        let rb = bounds(&s, right);
        let after_x0 = s.cache.get(&s.doc().unwrap().doc, right_sid, None).frame(right).unwrap().lines[0].glyphs[0].x;
        assert!(
            (rb.x1 - 500.0).abs() < 1e-6 && rb.width() < 200.0 && (after_x0 - glyph_x0).abs() < 0.002,
            "right-aligned text moved: {rb:?}, {glyph_x0} -> {after_x0}"
        );

        // Rotated 90° bottom-aligned frame: fitting keeps its local bottom-center pinned in spread space.
        let rot = frame(&mut s, [200.0, 100.0, 500.0, 300.0], "Rotated bottom");
        s.execute("object.textFrameOptions", &json!({"ids": [rot.0], "verticalJustification": "bottom"})).unwrap();
        s.execute("transform.rotate", &json!({"angle": 90, "ids": [rot.0]})).unwrap();
        let bottom_spread = |s: &Session| {
            let it = s.doc().unwrap().doc.item(rot).unwrap();
            let r = it.inner_bounds();
            it.xf * Point::new(r.center().x, r.y1)
        };
        let p0 = bottom_spread(&s);
        let h0 = s.doc().unwrap().doc.item(rot).unwrap().inner_bounds().height();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ref": 7, "ids": [rot.0]})).unwrap();
        let p1 = bottom_spread(&s);
        let h1 = s.doc().unwrap().doc.item(rot).unwrap().inner_bounds().height();
        assert!(h1 < h0 * 0.5 && (p1 - p0).hypot() < 1e-9, "{p0:?} vs {p1:?}, h: {h0} -> {h1}");
    }

    #[test]
    fn right_and_center_anchored_width_fit_starts_from_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        // Right-aligned bottom-aligned frame [100,100,500,300] fitted with ref=8 (bottom-right fixed)
        // shrinks from the left flush to the text instead of keeping empty space from out.x0.
        let right = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT");
        s.execute("type.para", &json!({"attrs": {"align": "right"}})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [right.0], "verticalJustification": "bottom", "inset": [4, 6, 8, 10]})).unwrap();
        let right_sid = s.doc().unwrap().doc.item(right).unwrap().text_frame().unwrap().story;
        let glyph_x0 = s.cache.get(&s.doc().unwrap().doc, right_sid, None).frame(right).unwrap().lines[0].glyphs[0].x;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "both", "ref": 8, "ids": [right.0]})).unwrap();
        let rb = bounds(&s, right);
        let after_x0 = s.cache.get(&s.doc().unwrap().doc, right_sid, None).frame(right).unwrap().lines[0].glyphs[0].x;
        let cs = s.cache.get(&s.doc().unwrap().doc, right_sid, None);
        assert!(!cs.is_overset());
        assert!((rb.x1 - 500.0).abs() < 1e-9 && (rb.y1 - 300.0).abs() < 1e-9, "{rb:?}");
        assert!(rb.width() < 200.0 && rb.height() < 60.0, "did not shrink flush around right-aligned text: {rb:?}");
        assert!((after_x0 - glyph_x0).abs() < 0.002, "right-aligned text moved: {glyph_x0} -> {after_x0}");
        // The descenders are deeper than the 8 pt bottom inset, so they end on the frame's bottom edge.
        let line = &cs.frame(right).unwrap().lines[0];
        assert!(line.descent > 8.0 && (line.baseline + line.descent - rb.y1).abs() < 1e-6, "{line:?} in {rb:?}");

        // Width-only fit with ref=5 (right edge pinned) shrinks from the left without moving height or glyphs.
        let w_only = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT");
        s.execute("type.para", &json!({"attrs": {"align": "right"}})).unwrap();
        let w_sid = s.doc().unwrap().doc.item(w_only).unwrap().text_frame().unwrap().story;
        let w_x0 = s.cache.get(&s.doc().unwrap().doc, w_sid, None).frame(w_only).unwrap().lines[0].glyphs[0].x;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [w_only.0]})).unwrap();
        let wb = bounds(&s, w_only);
        let w_after = s.cache.get(&s.doc().unwrap().doc, w_sid, None).frame(w_only).unwrap().lines[0].glyphs[0].x;
        assert!(!s.cache.get(&s.doc().unwrap().doc, w_sid, None).is_overset());
        assert!((wb.x1 - 500.0).abs() < 1e-9 && (wb.y0 - 100.0).abs() < 1e-9 && (wb.y1 - 300.0).abs() < 1e-9, "{wb:?}");
        assert!(wb.width() < 200.0 && (w_after - w_x0).abs() < 0.002, "{wb:?}, {w_x0} -> {w_after}");

        // Center-aligned frame fitted around center (ref=4) shrinks symmetrically from both sides.
        let center = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT");
        s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "both", "ref": 4, "ids": [center.0]})).unwrap();
        let cb = bounds(&s, center);
        let c_sid = s.doc().unwrap().doc.item(center).unwrap().text_frame().unwrap().story;
        assert!(!s.cache.get(&s.doc().unwrap().doc, c_sid, None).is_overset());
        assert!((cb.center().x - 300.0).abs() < 1e-6 && (cb.center().y - 200.0).abs() < 1e-6 && cb.width() < 200.0, "{cb:?}");

        // Paragraph indents remain accounted for so left-indented text does not wrap when shrunk.
        let indented = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT");
        s.execute("type.para", &json!({"attrs": {"leftIndent": 20.0, "rightIndent": 15.0}})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "both", "ref": 8, "ids": [indented.0]})).unwrap();
        let ib = bounds(&s, indented);
        let i_sid = s.doc().unwrap().doc.item(indented).unwrap().text_frame().unwrap().story;
        let i_cs = s.cache.get(&s.doc().unwrap().doc, i_sid, None);
        assert!(!i_cs.is_overset() && i_cs.frame(indented).unwrap().lines.len() == 1);
        assert!((ib.x1 - 500.0).abs() < 1e-9 && ib.width() < 250.0, "{ib:?}");

        // Whitespace-only frame (no visible glyphs) falls back cleanly to finite bounds.
        let blank = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "   ");
        s.execute("type.para", &json!({"attrs": {"align": "right"}})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "both", "ref": 8, "ids": [blank.0]})).unwrap();
        let bb = bounds(&s, blank);
        let b_sid = s.doc().unwrap().doc.item(blank).unwrap().text_frame().unwrap().story;
        assert!(bb.is_finite() && (bb.x1 - 500.0).abs() < 1e-9 && !s.cache.get(&s.doc().unwrap().doc, b_sid, None).is_overset(), "{bb:?}");
    }

    #[test]
    fn leading_tab_width_fit_keeps_tab_advance() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        // Left-aligned leading-tab text in a one-line frame with axis="width", ref=5 retains
        // the tab's 36 pt advance so recomposition keeps one line and stays non-overset.
        let tabbed = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "\tSHORT");
        let t_sid = s.doc().unwrap().doc.item(tabbed).unwrap().text_frame().unwrap().story;
        assert!(!s.cache.get(&s.doc().unwrap().doc, t_sid, None).is_overset());
        assert_eq!(s.cache.get(&s.doc().unwrap().doc, t_sid, None).frame(tabbed).unwrap().lines.len(), 1);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [tabbed.0]})).unwrap();
        let tb = bounds(&s, tabbed);
        let t_cs = s.cache.get(&s.doc().unwrap().doc, t_sid, None);
        assert!(!t_cs.is_overset(), "leading tab caused overset after width fit: {tb:?}");
        assert_eq!(t_cs.frame(tabbed).unwrap().lines.len(), 1, "leading tab wrapped after width fit: {tb:?}");
        assert!((tb.x1 - 500.0).abs() < 1e-9 && tb.width() < 250.0, "{tb:?}");

        // Stretchy right-indent tab still allows shrinking down to the visible content width.
        let rtab_text = format!("{}SHORT", designcraft_doc::story::RIGHT_INDENT_TAB);
        let rtab = frame(&mut s, [100.0, 100.0, 500.0, 145.0], &rtab_text);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [rtab.0]})).unwrap();
        let rb = bounds(&s, rtab);
        let r_sid = s.doc().unwrap().doc.item(rtab).unwrap().text_frame().unwrap().story;
        let r_cs = s.cache.get(&s.doc().unwrap().doc, r_sid, None);
        assert!(!r_cs.is_overset() && r_cs.frame(rtab).unwrap().lines.len() == 1);
        assert!((rb.x1 - 500.0).abs() < 1e-9 && rb.width() < 200.0, "{rb:?}");
        assert!(tb.width() > rb.width() + 25.0, "leading tab advance missing: tb={tb:?} vs rb={rb:?}");
    }

    #[test]
    fn left_anchored_width_fit_keeps_right_indent() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        // Left-anchored width fit (e.g. double-clicking the right handle, ref=3) accounts for
        // paragraph right indent so a one-line paragraph does not rewrap or overset.
        let id = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("type.para", &json!({"attrs": {"rightIndent": 24.0}})).unwrap();
        let sid = s.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().story;
        assert!(!s.cache.get(&s.doc().unwrap().doc, sid, None).is_overset());
        assert_eq!(s.cache.get(&s.doc().unwrap().doc, sid, None).frame(id).unwrap().lines.len(), 1);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 3, "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
        assert!(!cs.is_overset(), "right indent caused overset after left-anchored width fit: {b:?}");
        assert_eq!(cs.frame(id).unwrap().lines.len(), 1, "right indent caused rewrap after left-anchored width fit: {b:?}");
        assert!((b.x0 - 100.0).abs() < 1e-9 && b.width() < 300.0, "{b:?}");

        // Baseline-grid aligned bottom-justified text keeps its bottom edge and grid baselines.
        let grid = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Grid line one\nGrid line two");
        s.execute("type.para", &json!({"attrs": {"gridAlign": "allLines"}})).unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [grid.0], "verticalJustification": "bottom"})).unwrap();
        let g_sid = s.doc().unwrap().doc.item(grid).unwrap().text_frame().unwrap().story;
        let before: Vec<f64> = s.cache.get(&s.doc().unwrap().doc, g_sid, None).frame(grid).unwrap().lines.iter().map(|l| l.baseline).collect();
        assert_eq!(before.len(), 2);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "height", "ref": 7, "ids": [grid.0]})).unwrap();
        let gb = bounds(&s, grid);
        let g_cs = s.cache.get(&s.doc().unwrap().doc, g_sid, None);
        let after: Vec<f64> = g_cs.frame(grid).unwrap().lines.iter().map(|l| l.baseline).collect();
        assert!(!g_cs.is_overset() && (gb.y1 - 300.0).abs() < 1e-9 && gb.height() < 120.0, "{gb:?}");
        assert_eq!(after.len(), 2);
        for (a, b) in before.iter().zip(after.iter()) {
            assert!((a - b).abs() < 1e-6, "baseline-grid line shifted: {before:?} -> {after:?}");
        }
    }

    #[test]
    fn fit_frame_to_content_keeps_overfull_centred_and_right_aligned_content_in_place() {
        // An overfull table at any alignment, and an overfull right-aligned word, start at the
        // frame's left edge, so the fit keeps that edge instead of the aligned side.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let left_edge = |s: &Session, id: ItemId| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let cs = s.cache.get(d, sid, None);
            let ft = cs.frame(id).unwrap();
            ft.tables.first().map_or_else(|| ft.lines[0].glyphs.iter().map(|g| g.x - g.dx).fold(f64::INFINITY, f64::min), |t| t.rect.x0)
        };
        for (align, table, text) in
            [("center", true, ""), ("right", true, ""), ("right", false, "PAGELAYOUT"), ("rightJustified", false, "PAGE LAYOUT")]
        {
            let id = frame(&mut s, [100.0, 100.0, 130.0, 300.0], text);
            s.execute("type.para", &json!({"attrs": {"align": align}})).unwrap();
            if table {
                let sid = s.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().story;
                s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
                s.execute("table.insert", &json!({"rows": 1, "cols": 2, "width": 100.0})).unwrap();
            } else {
                s.execute("type.char", &json!({"attrs": {"noBreak": true}})).unwrap();
            }
            let before = left_edge(&s, id);
            s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [id.0]})).unwrap();
            let after = left_edge(&s, id);
            assert!((after - before).abs() < 0.01, "{align} table={table}: moved from {before} to {after}, frame {:?}", bounds(&s, id));
        }
    }

    #[test]
    fn fit_frame_to_content_keeps_an_overfull_centred_line_with_a_leading_tab_in_place() {
        // The line hangs out on both sides of its measure, so the fit keeps its centre.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 130.0, 300.0], "\tPAGELAYOUT");
        s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
        s.execute("type.char", &json!({"attrs": {"noBreak": true}})).unwrap();
        let ink = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let cs = s.cache.get(d, sid, None);
            let g = &cs.frame(id).unwrap().lines[0].glyphs;
            g.iter().filter(|g| g.visible).map(|g| g.x - g.dx).fold(f64::INFINITY, f64::min)
        };
        let before = ink(&s);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "ids": [id.0]})).unwrap();
        let after = ink(&s);
        assert!((after - before).abs() < 0.01, "moved from {before} to {after}, frame {:?}", bounds(&s, id));
    }

    #[test]
    fn fit_frame_to_content_closes_in_on_right_aligned_text_with_optical_margin_alignment() {
        // The final full stop hangs past the frame's right edge on purpose: the line fits.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "Hello.");
        s.execute("type.para", &json!({"attrs": {"align": "right", "opticalMargin": true}})).unwrap();
        let fit = |s: &mut Session| {
            s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ids": [id.0]})).unwrap();
            bounds(s, id)
        };
        let first = fit(&mut s);
        let second = fit(&mut s);
        assert!(first.x1 == 500.0 && first.width() < 400.0, "{first:?}");
        assert!(second.width() <= first.width() + 0.01, "{first:?} -> {second:?}");
    }

    #[test]
    fn fit_frame_to_content_keeps_the_right_edge_of_short_right_aligned_text_with_a_hanging_mark() {
        // The full stop hangs out past the right edge on purpose; the line fits, so the frame
        // closes in on its text and the glyphs stay where they are.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "SHORT.");
        s.execute("type.para", &json!({"attrs": {"align": "right", "opticalMargin": true}})).unwrap();
        let ink = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let sid = d.item(id).unwrap().text_frame().unwrap().story;
            let cs = s.cache.get(d, sid, None);
            let g = &cs.frame(id).unwrap().lines[0].glyphs;
            g.iter().filter(|g| g.visible).map(|g| g.x - g.dx).fold(f64::INFINITY, f64::min)
        };
        let before = ink(&s);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        assert!(b.width() < 300.0, "{b:?}");
        assert!((ink(&s) - before).abs() < 0.01, "moved from {before} to {}, frame {b:?}", ink(&s));
    }

    #[test]
    fn fit_frame_to_content_about_the_centre_keeps_a_centred_line_with_a_hanging_indent_inside() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "PAGELAYOUT");
        s.execute("type.para", &json!({"attrs": {"align": "center", "firstLineIndent": -12.0}})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 4, "ids": [id.0]})).unwrap();
        let b = bounds(&s, id);
        let d = &s.doc().unwrap().doc;
        let sid = d.item(id).unwrap().text_frame().unwrap().story;
        let cs = s.cache.get(d, sid, None);
        let left = cs.frame(id).unwrap().lines[0].glyphs.iter().filter(|g| g.visible).map(|g| g.x - g.dx).fold(f64::INFINITY, f64::min);
        assert!(left >= b.x0 - 0.01, "line starts at {left}, frame {b:?}");
    }

    #[test]
    fn fit_frame_to_content_about_the_centre_measures_a_hanging_indent_as_set() {
        // Left-aligned text with an explicit centre reference point: a negative first-line indent
        // hangs the line out of the frame and adds no width.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let fitted = |s: &mut Session, attrs: Value| {
            let id = frame(s, [100.0, 100.0, 500.0, 300.0], "PAGELAYOUT");
            s.execute("type.para", &json!({ "attrs": attrs })).unwrap();
            s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 4, "ids": [id.0]})).unwrap();
            bounds(s, id)
        };
        let plain = fitted(&mut s, json!({}));
        let hanging = fitted(&mut s, json!({"firstLineIndent": -12.0}));
        assert!(hanging.width() < plain.width() + 0.5, "{hanging:?} {plain:?}");
    }

    #[test]
    fn rtl_table_width_fit_ignores_first_line_indent_while_text_keeps_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        // A 100-pt table in an RTL paragraph with firstLineIndent=24 must not retain 24 pt of
        // unused width when fitted, because the compositor ignores first_line_indent for tables.
        let tbl = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "");
        let t_sid = s.doc().unwrap().doc.item(tbl).unwrap().text_frame().unwrap().story;
        s.execute("type.para", &json!({"attrs": {"direction": "rightToLeft", "firstLineIndent": 24.0}})).unwrap();
        s.execute("text.select", &json!({"story": t_sid.0, "anchor": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 2, "width": 100.0})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [tbl.0]})).unwrap();
        let tb = bounds(&s, tbl);
        let t_cs = s.cache.get(&s.doc().unwrap().doc, t_sid, None);
        assert!(!t_cs.is_overset(), "table overset after width fit: {tb:?}");
        assert!((tb.x1 - 500.0).abs() < 1e-9, "{tb:?}");
        assert!((tb.width() - 100.0).abs() < 0.01, "table fit retained unused first-line indent width: {tb:?}");
        assert!((t_cs.frame(tbl).unwrap().tables[0].rect.width() - 100.0).abs() < 0.01);

        // Paragraph left/right indents still apply to tables, while firstLineIndent is ignored.
        let tbl_ind = frame(&mut s, [100.0, 100.0, 500.0, 300.0], "");
        let ti_sid = s.doc().unwrap().doc.item(tbl_ind).unwrap().text_frame().unwrap().story;
        s.execute("type.para", &json!({"attrs": {"direction": "rightToLeft", "leftIndent": 10.0, "rightIndent": 12.0, "firstLineIndent": 24.0}}))
            .unwrap();
        s.execute("text.select", &json!({"story": ti_sid.0, "anchor": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 2, "width": 100.0})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [tbl_ind.0]})).unwrap();
        let tib = bounds(&s, tbl_ind);
        let ti_cs = s.cache.get(&s.doc().unwrap().doc, ti_sid, None);
        assert!(!ti_cs.is_overset(), "indented table overset after width fit: {tib:?}");
        assert!((tib.x1 - 500.0).abs() < 1e-9, "{tib:?}");
        assert!((tib.width() - 122.0).abs() < 0.01, "table fit should keep left+right indents only: {tib:?}");
        assert!((ti_cs.frame(tbl_ind).unwrap().tables[0].rect.width() - 100.0).abs() < 0.01);

        // Actual RTL text lines still keep first_line_indent so a single-line paragraph does not wrap.
        let plain = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("type.para", &json!({"attrs": {"direction": "rightToLeft"}})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [plain.0]})).unwrap();
        let pb = bounds(&s, plain);

        let rtl_first = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("type.para", &json!({"attrs": {"direction": "rightToLeft", "firstLineIndent": 24.0}})).unwrap();
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [rtl_first.0]})).unwrap();
        let rfb = bounds(&s, rtl_first);
        let rf_sid = s.doc().unwrap().doc.item(rtl_first).unwrap().text_frame().unwrap().story;
        let rf_cs = s.cache.get(&s.doc().unwrap().doc, rf_sid, None);
        assert!(!rf_cs.is_overset() && rf_cs.frame(rtl_first).unwrap().lines.len() == 1, "RTL text wrapped/overset: {rfb:?}");
        assert!((rfb.width() - (pb.width() + 24.0)).abs() < 0.5, "RTL text lost first_line_indent: rfb={rfb:?} vs pb={pb:?}");
    }

    #[test]
    fn stroked_frame_width_fit_preserves_inside_stroke_allowance() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();

        // One-line frame with a 4 pt inside stroke: width fit from the left handle (ref=5) must
        // keep both sides' inside-stroke allowance so recomposition stays one line and non-overset.
        let inside_l = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("object.stroke", &json!({"ids": [inside_l.0], "swatch": "[Black]", "weight": 4.0, "align": "inside"})).unwrap();
        let il_sid = s.doc().unwrap().doc.item(inside_l).unwrap().text_frame().unwrap().story;
        assert!(!s.cache.get(&s.doc().unwrap().doc, il_sid, None).is_overset());
        assert_eq!(s.cache.get(&s.doc().unwrap().doc, il_sid, None).frame(inside_l).unwrap().lines.len(), 1);
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [inside_l.0]})).unwrap();
        let il_b = bounds(&s, inside_l);
        let il_cs = s.cache.get(&s.doc().unwrap().doc, il_sid, None);
        assert!(!il_cs.is_overset(), "4 pt inside stroke caused overset on ref=5 width fit: {il_b:?}");
        assert_eq!(il_cs.frame(inside_l).unwrap().lines.len(), 1, "4 pt inside stroke caused wrap on ref=5 width fit: {il_b:?}");
        assert!((il_b.x1 - 500.0).abs() < 1e-9 && il_b.width() < 250.0, "{il_b:?}");

        // Left-anchored width fit (right handle, ref=3) also keeps the inside-stroke allowance.
        let inside_r = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("object.stroke", &json!({"ids": [inside_r.0], "swatch": "[Black]", "weight": 4.0, "align": "inside"})).unwrap();
        let ir_sid = s.doc().unwrap().doc.item(inside_r).unwrap().text_frame().unwrap().story;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 3, "ids": [inside_r.0]})).unwrap();
        let ir_b = bounds(&s, inside_r);
        let ir_cs = s.cache.get(&s.doc().unwrap().doc, ir_sid, None);
        assert!(!ir_cs.is_overset(), "4 pt inside stroke caused overset on ref=3 width fit: {ir_b:?}");
        assert_eq!(ir_cs.frame(inside_r).unwrap().lines.len(), 1, "4 pt inside stroke caused wrap on ref=3 width fit: {ir_b:?}");
        assert!((ir_b.x0 - 100.0).abs() < 1e-9 && (ir_b.width() - il_b.width()).abs() < 0.01, "ir={ir_b:?} vs il={il_b:?}");

        // Centered 8 pt stroke reaches 4 pt inside (same inner width as 4 pt inside); outside 8 pt
        // reaches 0 pt inside (~8 pt narrower inner rect).
        let centered = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("object.stroke", &json!({"ids": [centered.0], "swatch": "[Black]", "weight": 8.0, "align": "center"})).unwrap();
        let c_sid = s.doc().unwrap().doc.item(centered).unwrap().text_frame().unwrap().story;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [centered.0]})).unwrap();
        let c_inner = s.doc().unwrap().doc.item(centered).unwrap().inner_bounds();
        let c_cs = s.cache.get(&s.doc().unwrap().doc, c_sid, None);
        assert!(!c_cs.is_overset() && c_cs.frame(centered).unwrap().lines.len() == 1, "{c_inner:?}");
        assert!((c_inner.width() - il_b.width()).abs() < 0.01, "centered={c_inner:?} vs inside={il_b:?}");

        let outside = frame(&mut s, [100.0, 100.0, 500.0, 145.0], "Hello world");
        s.execute("object.stroke", &json!({"ids": [outside.0], "swatch": "[Black]", "weight": 8.0, "align": "outside"})).unwrap();
        let o_sid = s.doc().unwrap().doc.item(outside).unwrap().text_frame().unwrap().story;
        s.execute("object.fit", &json!({"mode": "fitFrameToContent", "axis": "width", "ref": 5, "ids": [outside.0]})).unwrap();
        let o_inner = s.doc().unwrap().doc.item(outside).unwrap().inner_bounds();
        let o_cs = s.cache.get(&s.doc().unwrap().doc, o_sid, None);
        assert!(!o_cs.is_overset() && o_cs.frame(outside).unwrap().lines.len() == 1, "{o_inner:?}");
        assert!((il_b.width() - o_inner.width() - 8.0).abs() < 0.01, "inside={il_b:?} vs outside={o_inner:?}");
    }
}

#[cfg(test)]
mod spread_target_tests {
    use super::*;

    #[test]
    fn creating_on_a_parent_spread_and_rejecting_unknown_spreads() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let parent = json!({"kind": "parent", "index": 0});
        let r = s.execute("frame.create", &json!({"spread": parent, "rect": [0, 0, 100, 100]})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        assert_eq!(s.doc().unwrap().doc.find(id).unwrap().spread, SpreadRef::Parent(0));
        s.execute("line.create", &json!({"spread": parent, "a": [0, 0], "b": [50, 50]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.parents[0].items.len(), 2);

        // Each of these used to land on the first body page.
        for bad in
            [json!("A-Parent"), json!("0"), json!(-1), json!(1.5), json!({"kind": "master", "index": 0}), json!({"kind": "parent"}), json!([0])]
        {
            assert!(s.execute("frame.create", &json!({"spread": bad, "rect": [0, 0, 100, 100]})).is_err(), "frame.create spread {bad}");
            assert!(s.execute("line.create", &json!({"spread": bad, "a": [0, 0], "b": [50, 50]})).is_err(), "line.create spread {bad}");
        }
        assert!(s.doc().unwrap().doc.spreads[0].items.is_empty());
        // Null is absent: spread 0 (Paste in Place forwards its optional `spread`).
        let r = s.execute("frame.create", &json!({"spread": null, "rect": [0, 0, 100, 100]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.find(ItemId(r["id"].as_u64().unwrap())).unwrap().spread, SpreadRef::Doc(0));
        s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("edit.pasteInPlace", &json!({})).unwrap();
    }

    #[test]
    fn a_locked_object_is_not_moved_to_another_spread() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let r = s.execute("frame.create", &json!({"spread": 0, "rect": [10, 10, 90, 90]})).unwrap();
        let locked = ItemId(r["id"].as_u64().unwrap());
        s.execute("object.lock", &json!({"ids": [locked.0]})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        let other = json!({"kind": "doc", "index": 1});

        s.execute("transform.move", &json!({"ids": [locked.0], "dx": 5, "dy": 5, "toSpread": other})).unwrap();
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "the document is as it was");
        // A drag within its spread, of the object or of its content, adds no undo step either.
        let undo = s.doc().unwrap().history.undo.len();
        for content in [false, true] {
            s.begin_interaction("Move").unwrap();
            s.preview("transform.move", json!({"ids": [locked.0], "dx": 5, "dy": 5, "content": content})).unwrap();
            s.commit_interaction().unwrap();
            assert_eq!(s.doc().unwrap().history.undo.len(), undo, "content: {content}");
        }

        // Moved together with an unlocked object, only that one changes spread.
        let r = s.execute("frame.create", &json!({"spread": 0, "rect": [100, 10, 180, 90]})).unwrap();
        let free = ItemId(r["id"].as_u64().unwrap());
        let r = s.execute("transform.move", &json!({"ids": [locked.0, free.0], "dx": 5, "dy": 5, "toSpread": other})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [free.0]}));
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.find(locked).unwrap().spread, SpreadRef::Doc(0));
        assert_eq!(d.find(free).unwrap().spread, SpreadRef::Doc(1));
        assert_eq!(d.item(locked), before.item(locked));
    }
}

#[cfg(test)]
mod path_edit_tests {
    use designcraft_doc::ItemId;
    use designcraft_geom::Point;
    use serde_json::json;

    fn session_with_path() -> (crate::Session, u64) {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s
            .execute(
                "path.create",
                &json!({"anchors": [{"p": [100, 100]}, {"p": [200, 100], "in": [170, 80], "out": [230, 120]}, {"p": [300, 200]}]}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        (s, id)
    }

    fn anchors(s: &crate::Session, id: u64) -> Vec<designcraft_geom::Anchor> {
        let d = &s.doc().unwrap().doc;
        let it = d.item(ItemId(id)).unwrap();
        let xf = d.parent_xf(&d.find(ItemId(id)).unwrap()) * it.xf;
        it.path.subpaths[0].anchors.iter().map(|a| a.transform(xf)).collect()
    }

    #[test]
    fn reverse_path_swaps_ends_and_direction_lines() {
        let (mut s, id) = session_with_path();
        s.execute("path.reverse", &json!({"ids": [id]})).unwrap();
        let a = anchors(&s, id);
        assert_eq!(a.iter().map(|a| a.p).collect::<Vec<_>>(), [Point::new(300.0, 200.0), Point::new(200.0, 100.0), Point::new(100.0, 100.0)]);
        assert_eq!((a[1].h_in, a[1].h_out), (Point::new(230.0, 120.0), Point::new(170.0, 80.0)));
        assert!(s.execute("path.reverse", &json!({"ids": [id], "subpath": 3})).is_err());
    }

    #[test]
    fn anchors_go_on_the_named_open_subpath_and_set_anchor_reshapes_one() {
        let (mut s, id) = session_with_path();
        s.execute("path.appendAnchor", &json!({"id": id, "subpath": 0, "anchor": {"p": [400, 250]}})).unwrap();
        assert_eq!(anchors(&s, id).last().unwrap().p, Point::new(400.0, 250.0));
        assert!(s.execute("path.appendAnchor", &json!({"id": id, "subpath": 1, "anchor": {"p": [0, 0]}})).is_err());
        // `at: start` goes before the first anchor (the Pen continuing from a path's start).
        s.execute("path.appendAnchor", &json!({"id": id, "anchor": {"p": [50, 60]}, "at": "start"})).unwrap();
        assert_eq!((anchors(&s, id)[0].p, anchors(&s, id).len()), (Point::new(50.0, 60.0), 5));
        assert!(s.execute("path.appendAnchor", &json!({"id": id, "anchor": {"p": [0, 0]}, "at": "middle"})).is_err());
        // Direction lines on the last anchor: collinear and opposite make it smooth.
        s.execute("path.setAnchor", &json!({"id": id, "anchor": "last", "in": [380, 230], "out": [420, 270]})).unwrap();
        let last = *anchors(&s, id).last().unwrap();
        assert_eq!((last.h_in, last.h_out, last.kind), (Point::new(380.0, 230.0), Point::new(420.0, 270.0), designcraft_geom::AnchorKind::Smooth));
        s.execute("path.setAnchor", &json!({"id": id, "anchor": 0, "p": [90, 110]})).unwrap();
        assert_eq!(anchors(&s, id)[0].p, Point::new(90.0, 110.0));
        assert!(s.execute("path.setAnchor", &json!({"id": id, "anchor": 9, "p": [0, 0]})).is_err());
        assert!(s.execute("path.setAnchor", &json!({"id": id, "anchor": "last"})).is_err(), "nothing to set");
        // Closing one subpath; then it takes no more anchors.
        s.execute("path.close", &json!({"id": id, "subpath": 0})).unwrap();
        assert!(s.execute("path.appendAnchor", &json!({"id": id, "anchor": {"p": [0, 0]}})).is_err());
        assert!(s.execute("path.close", &json!({"id": id, "subpath": 4})).is_err());
    }

    /// Every edit that `path_editable` guards, aimed at the path `id` of `session_with_path`.
    fn path_edits(id: u64) -> Vec<(&'static str, serde_json::Value)> {
        vec![
            ("path.appendAnchor", json!({"id": id, "anchor": {"p": [400, 250]}})),
            ("path.setAnchor", json!({"id": id, "anchor": 0, "p": [90, 110]})),
            ("path.close", json!({"id": id})),
            ("path.moveAnchors", json!({"id": id, "anchors": [[0, 0]], "dx": 10, "dy": 10})),
            ("path.reverse", json!({"ids": [id]})),
            ("path.addAnchor", json!({"id": id, "at": [150, 100]})),
            ("path.deleteAnchor", json!({"id": id, "subpath": 0, "anchor": 0})),
            ("path.convertAnchor", json!({"id": id, "subpath": 0, "anchor": 0})),
            ("path.erase", json!({"id": id, "points": [[120, 100], [180, 100]]})),
            ("path.smooth", json!({"id": id, "points": [[120, 100], [180, 100]]})),
            ("path.split", json!({"id": id, "at": [150, 100]})),
            ("path.join", json!({"ids": [id]})),
            ("path.convertPoints", json!({"ids": [id], "kind": "corner"})),
        ]
    }

    fn assert_no_path_edit(s: &mut crate::Session, id: u64, why: &str) {
        let before = anchors(s, id);
        for (cmd, p) in path_edits(id) {
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {why}");
        }
        assert_eq!(anchors(s, id), before, "{why}");
        assert!(!s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.subpaths[0].closed, "{why}");
    }

    #[test]
    fn path_edits_leave_a_path_on_a_locked_layer_alone() {
        let (mut s, id) = session_with_path();
        let layer = s.doc().unwrap().doc.item(ItemId(id)).unwrap().layer;
        s.execute("layer.set", &json!({"id": layer.0, "locked": true})).unwrap();
        assert_no_path_edit(&mut s, id, "on a locked layer");
    }

    #[test]
    fn joining_two_paths_with_one_on_a_locked_layer_changes_neither() {
        let (mut s, a) = session_with_path();
        let b = s.execute("path.create", &json!({"anchors": [{"p": [300, 200]}, {"p": [400, 300]}]})).unwrap()["id"].as_u64().unwrap();
        let layer = s.execute("layer.new", &json!({"name": "Art"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.setLayer", &json!({"ids": [b], "layer": layer})).unwrap();
        let a_layer = s.doc().unwrap().doc.item(ItemId(a)).unwrap().layer;
        s.execute("layer.set", &json!({"id": a_layer.0, "locked": true})).unwrap();
        let (before_a, before_b) = (anchors(&s, a), anchors(&s, b));
        for ids in [[a, b], [b, a]] {
            assert!(s.execute("path.join", &json!({"ids": ids})).is_err(), "{ids:?}");
        }
        assert_eq!((anchors(&s, a), anchors(&s, b)), (before_a, before_b));
        for id in [a, b] {
            assert!(!s.doc().unwrap().doc.item(ItemId(id)).unwrap().path.subpaths[0].closed, "{id} stays open");
        }
    }

    #[test]
    fn path_edits_leave_a_path_in_a_locked_group_alone() {
        let (mut s, id) = session_with_path();
        let other = s.execute("frame.create", &json!({"rect": [400, 400, 450, 450]})).unwrap()["id"].as_u64().unwrap();
        let group = s.execute("object.group", &json!({"ids": [id, other]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.lock", &json!({"ids": [group]})).unwrap();
        assert!(!s.doc().unwrap().doc.item(ItemId(id)).unwrap().locked, "only the group is locked");
        assert_no_path_edit(&mut s, id, "in a locked group");
    }
}

#[cfg(test)]
mod effects_command_tests {
    use designcraft_doc::ItemId;
    use serde_json::json;

    #[test]
    fn effects_set_together_in_one_undo_step_and_keep_what_is_not_given() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.dropShadow", &json!({"on": true, "distance": 10, "ids": [id]})).unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        let r = s
            .execute(
                "object.effects",
                &json!({"ids": [id], "opacity": 0.5, "blend": "multiply",
                    "effects": {"innerShadow": {"on": true, "angle": 120, "distance": 7, "size": 7}, "dropShadow": {"size": 9}, "feather": 4}}),
            )
            .unwrap();
        assert_eq!(r["changed"], 1);
        let st = s.doc().unwrap();
        assert_eq!(st.history.undo.len(), undo + 1, "one undo step");
        let it = st.doc.item(ItemId(id)).unwrap();
        let e = &it.effects;
        assert!(e.inner_shadow.on && e.inner_shadow.angle == 120.0 && e.inner_shadow.size == 7.0);
        assert_eq!(e.inner_shadow.mode, designcraft_color::BlendMode::Multiply, "a patch without a mode keeps the default");
        assert!(e.drop_shadow.on && e.drop_shadow.distance == 10.0 && e.drop_shadow.size == 9.0, "untouched fields stay");
        assert_eq!((e.feather, it.opacity, it.blend), (4.0, 0.5, designcraft_color::BlendMode::Multiply));
        // Out of range values are kept in range; garbage changes nothing.
        s.execute("object.effects", &json!({"ids": [id], "effects": {"outerGlow": {"on": true, "opacity": 3, "spread": 400, "size": -5}}})).unwrap();
        let og = s.doc().unwrap().doc.item(ItemId(id)).unwrap().effects.outer_glow.clone();
        assert_eq!((og.opacity, og.spread, og.size), (1.0, 100.0, 0.0));
        assert_eq!(og.mode, designcraft_color::BlendMode::Screen);
        let before = s.doc().unwrap().doc.clone();
        for bad in [json!({"effects": {"dropShadow": {"distance": "far"}}}), json!({"effects": 5}), json!({"blend": "loud"}), json!({"opacity": "x"})]
        {
            let mut p = bad.clone();
            p["ids"] = json!([id]);
            assert!(s.execute("object.effects", &p).is_err(), "{bad}");
        }
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    }
}

#[cfg(test)]
mod ungroup_tests {
    use super::*;

    #[test]
    fn ungroup_leaves_frames_with_pasted_in_items_whole() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = |r: Value| ItemId(r["id"].as_u64().unwrap());
        let sq = id(s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap());
        let ell = id(s.execute("frame.create", &json!({"rect": [90, 90, 210, 210], "shape": "ellipse"})).unwrap());
        s.execute("selection.set", &json!({"ids": [sq.0]})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": [ell.0]})).unwrap();
        s.execute("edit.pasteInto", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.item(ell).unwrap().default_label(), "<ellipse>", "named by its shape, not <group>");
        // Ungroup: the frame keeps its content and stays selected.
        s.execute("object.ungroup", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ell).unwrap().has_nested_items());
        assert_eq!(d.spreads[0].items.len(), 1);
        assert_eq!(s.doc().unwrap().selection.items, vec![ell]);
        // A real group with the frame in it still comes apart, the frame whole.
        let other = id(s.execute("frame.create", &json!({"rect": [300, 100, 400, 200]})).unwrap());
        s.execute("selection.set", &json!({"ids": [ell.0, other.0]})).unwrap();
        let g = id(s.execute("object.group", &json!({})).unwrap());
        assert_eq!(s.doc().unwrap().doc.item(g).unwrap().default_label(), "<group>");
        s.execute("object.ungroup", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(g).is_none());
        assert!(d.item(ell).unwrap().has_nested_items());
        assert_eq!(s.doc().unwrap().selection.items.len(), 2);
        d.check().unwrap();
    }
}

#[cfg(test)]
mod fixed_width_tests {
    use super::*;

    #[test]
    fn fixed_width_columns_set_the_frame_width() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let p = json!({"ids": [id.0], "columns": 2, "gutter": 12, "inset": 0, "columnsKind": "fixedWidth", "columnWidth": 120});
        s.execute("object.textFrameOptions", &p).unwrap();
        let b = s.doc().unwrap().doc.item(id).unwrap().inner_bounds();
        assert!((b.width() - (2.0 * 120.0 + 12.0)).abs() < 1e-6, "{b:?}");
        assert!((b.x0 - 36.0).abs() < 1e-6 && (b.height() - 264.0).abs() < 1e-6, "{b:?}");
        // Widths beyond the largest page are refused and change nothing.
        for (k, v) in [("columnWidth", 1e9), ("columnWidth", -1.0), ("firstBaselineMin", 1e9)] {
            assert!(s.execute("object.textFrameOptions", &json!({"ids": [id.0], k: v})).is_err(), "{k} {v}");
        }
        assert!((s.doc().unwrap().doc.item(id).unwrap().inner_bounds().width() - 252.0).abs() < 1e-6);
    }
}

#[cfg(test)]
mod glow_feather_options_tests {
    use serde_json::json;

    #[test]
    fn glow_mode_technique_and_feather_options_are_kept() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute(
            "object.effects",
            &json!({"ids": [id], "effects": {"innerGlow": {"on": true, "mode": "Multiply", "technique": "precise"}, "feather": 4.5, "featherOptions": {"choke": 140, "corners": "sharp"}}}),
        )
        .unwrap();
        let e = s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().effects.clone();
        assert_eq!((e.inner_glow.mode, e.inner_glow.technique), (designcraft_color::BlendMode::Multiply, designcraft_doc::GlowTechnique::Precise));
        assert_eq!((e.feather_options.choke, e.feather_options.corners), (100.0, designcraft_doc::FeatherCorners::Sharp), "choke is a percentage");
        // InDesign's defaults: Screen and Softer; Diffused corners, no choke.
        let d = designcraft_doc::Effects::default();
        assert_eq!((d.inner_glow.mode, d.inner_glow.technique), (designcraft_color::BlendMode::Screen, designcraft_doc::GlowTechnique::Softer));
        assert_eq!((d.feather_options.choke, d.feather_options.corners), (0.0, designcraft_doc::FeatherCorners::Diffused));
    }
}

#[cfg(test)]
mod fill_tint_tests {
    use super::*;

    #[test]
    fn a_tint_alone_keeps_each_objects_own_swatch() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [36, 36, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [136, 36, 200, 100]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [a], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
        s.execute("object.fill", &json!({"ids": [b], "swatch": "C=0 M=100 Y=0 K=0"})).unwrap();
        s.execute("object.fill", &json!({"ids": [a, b], "tint": 0.4})).unwrap();
        let fill_of = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().fill.clone();
        assert_eq!((fill_of(&s, a).swatch.as_str(), fill_of(&s, a).tint), ("C=100 M=0 Y=0 K=0", 0.4));
        assert_eq!((fill_of(&s, b).swatch.as_str(), fill_of(&s, b).tint), ("C=0 M=100 Y=0 K=0", 0.4));
        // A swatch without a tint is at 100 %, as before.
        s.execute("object.fill", &json!({"ids": [a], "swatch": "[Black]"})).unwrap();
        assert_eq!(fill_of(&s, a).tint, 1.0);
        // Neither, or a tint out of range: refused.
        assert!(s.execute("object.fill", &json!({"ids": [a]})).is_err());
        assert!(s.execute("object.fill", &json!({"ids": [a], "tint": 2})).is_err());
        assert!(s.execute("object.fill", &json!({"ids": [a], "tint": "x"})).is_err());
        // A stroke tint alone: stroked objects take it, an object without a stroke keeps none.
        s.execute("object.stroke", &json!({"ids": [a], "swatch": "C=100 M=0 Y=0 K=0", "weight": 2})).unwrap();
        s.execute("object.stroke", &json!({"ids": [b], "swatch": "[None]"})).unwrap();
        s.execute("object.stroke", &json!({"ids": [a, b], "tint": 0.5})).unwrap();
        let stroke_of = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().stroke.clone();
        assert_eq!((stroke_of(&s, a).swatch.as_str(), stroke_of(&s, a).tint, stroke_of(&s, a).weight), ("C=100 M=0 Y=0 K=0", 0.5, 2.0));
        assert!(stroke_of(&s, b).is_none());
    }
}

/// `a` about `origin` (spread coordinates) on every target.
fn apply_about(s: &mut Session, p: &Value, origin: Point, a: Affine) -> Result<Value> {
    let ids = targets(s, p)?;
    if !any_unlocked(s, &ids)? {
        return ok();
    }
    let m = Affine::translate(origin.to_vec2()) * a * Affine::translate(-origin.to_vec2());
    s.edit(|d, _| {
        apply_in_spread(d, &ids, m);
        ok()
    })
}

/// `a` about `origin`, a point in each unlocked target's own space, applied before its transform.
fn apply_about_own(s: &mut Session, p: &Value, origin: Point, a: Affine) -> Result<Value> {
    let ids = targets(s, p)?;
    if !any_unlocked(s, &ids)? {
        return ok();
    }
    let m = Affine::translate(origin.to_vec2()) * a * Affine::translate(-origin.to_vec2());
    s.edit(|d, _| {
        for id in &ids {
            if item_unlocked(d, *id)
                && let Some(it) = d.item_mut(*id)
            {
                it.xf *= m;
            }
        }
        ok()
    })
}

/// `a` along each unlocked target's own axes, about the `ref` point (0..8, default the centre) of
/// its own box, applied before its transform.
fn apply_about_own_ref(s: &mut Session, p: &Value, a: Affine) -> Result<Value> {
    let ids = targets(s, p)?;
    let rf = p.get("ref").and_then(Value::as_u64).unwrap_or(4).min(8) as usize;
    if !any_unlocked(s, &ids)? {
        return ok();
    }
    s.edit(|d, _| {
        for id in &ids {
            if item_unlocked(d, *id)
                && let Some(it) = d.item_mut(*id)
            {
                let c = designcraft_geom::reference_point(it.local_bounds(), rf);
                it.xf *= Affine::translate(c.to_vec2()) * a * Affine::translate(-c.to_vec2());
            }
        }
        ok()
    })
}

#[cfg(test)]
mod shear_origin_tests {
    use designcraft_doc::ItemId;
    use designcraft_geom::{Affine, Point};
    use serde_json::json;

    #[test]
    fn a_shear_about_an_origin_holds_that_point_inside_a_rotated_group() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [250, 100, 300, 150]})).unwrap()["id"].as_u64().unwrap();
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.rotate", &json!({"ids": [g], "angle": 90})).unwrap();
        let full = |s: &crate::Session| {
            let d = &s.doc().unwrap().doc;
            d.parent_xf(&d.find(ItemId(a)).unwrap()) * d.item(ItemId(a)).unwrap().xf
        };
        let before = full(&s);
        assert!(before.as_coeffs()[1].abs() > 0.5, "the group turns the frame: {before:?}");
        // The point that stays, and another, in spread coordinates.
        let origin = before * Point::new(100.0, 150.0);
        let other = before * Point::new(200.0, 100.0);
        s.execute("transform.shear", &json!({"ids": [a], "angle": 20, "origin": [origin.x, origin.y]})).unwrap();
        let after = full(&s);
        let local = |xf: Affine, p: Point| xf.inverse() * p;
        assert!((after * local(before, origin) - origin).hypot() < 1e-6, "the origin stays where it was");
        let moved = after * local(before, other);
        assert!(
            (moved.y - other.y).abs() < 1e-6 && (moved.x - other.x).abs() > 1.0,
            "a horizontal shear slides points sideways on the spread: {other:?} → {moved:?}"
        );
    }

    #[test]
    fn a_shear_about_an_origin_leaves_locked_frames_alone() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 150]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [250, 100, 300, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.lock", &json!({"ids": [b]})).unwrap();
        let xf = |s: &crate::Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().xf;
        let before = (xf(&s, a), xf(&s, b));
        s.execute("transform.shear", &json!({"ids": [a, b], "angle": 20, "origin": [100.0, 150.0]})).unwrap();
        assert_ne!(xf(&s, a), before.0, "the unlocked frame shears");
        assert_eq!(xf(&s, b), before.1, "the locked frame stays");
    }
}

#[cfg(test)]
mod frame_baseline_grid_tests {
    use super::*;
    use designcraft_doc::{FrameBaselineGrid, FrameGridRelative};

    #[test]
    fn text_frame_options_set_a_custom_baseline_grid_relative_to() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let grid = |s: &Session| s.doc().unwrap().doc.item(id).and_then(|i| i.text_frame()).and_then(|t| t.options.baseline_grid);
        // Turning it on with only Relative To takes the document grid's start and increment.
        let doc = s.doc().unwrap().doc.settings.baseline_grid.clone();
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "baselineGrid": {"relativeTo": "frame"}})).unwrap();
        assert_eq!(grid(&s), Some(FrameBaselineGrid { start: doc.start, increment: doc.increment, relative_to: FrameGridRelative::TopOfFrame }));
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "baselineGrid": {"start": 10, "increment": 13, "relativeTo": "inset"}})).unwrap();
        assert_eq!(grid(&s), Some(FrameBaselineGrid { start: 10.0, increment: 13.0, relative_to: FrameGridRelative::TopInset }));
        // Fields not given keep the frame's.
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "baselineGrid": {"relativeTo": "margin"}})).unwrap();
        assert_eq!(grid(&s), Some(FrameBaselineGrid { start: 10.0, increment: 13.0, relative_to: FrameGridRelative::TopMargin }));
        for bad in [json!({"relativeTo": "spine"}), json!({"start": f64::MAX}), json!({"increment": -1}), json!(3)] {
            assert!(s.execute("object.textFrameOptions", &json!({"ids": [id.0], "baselineGrid": bad})).is_err(), "{bad}");
        }
        assert_eq!(grid(&s).map(|g| g.relative_to), Some(FrameGridRelative::TopMargin));
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "baselineGrid": null})).unwrap();
        assert_eq!(grid(&s), None);
    }

    /// A negative or huge inset or gutter, an inset list that isn't four sides, a column count
    /// outside 1 to 40, a switch that isn't true or false, and a vertical justification or first
    /// baseline that isn't one of the names were applied, clamped or skipped without a word. They
    /// are refused and the frame keeps its options.
    #[test]
    fn text_frame_options_refuse_insets_and_names_outside_their_ranges() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Hello"})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        let options = |s: &Session| s.doc().unwrap().doc.item(id).and_then(|i| i.text_frame()).map(|t| t.options.clone()).unwrap();
        let before = options(&s);
        for (params, says) in [
            (json!({"inset": -1}), "inset must be a number of points from 0 to 15552"),
            (json!({"inset": 15553}), "inset must be a number of points from 0 to 15552"),
            (json!({"inset": [1, 2, 3]}), "inset must be a number or [top, left, bottom, right]"),
            (json!({"inset": [1, 2, 3, -4]}), "inset must be a number of points from 0 to 15552"),
            (json!({"inset": [1, "2", 3, 4]}), "inset must be a number of points from 0 to 15552"),
            (json!({"inset": "6pt"}), "inset must be a number or [top, left, bottom, right]"),
            (json!({"verticalJustification": "middle"}), "verticalJustification must be one of top|center|bottom|justify"),
            (json!({"firstBaseline": "baseline"}), "firstBaseline must be one of"),
            (json!({"autoSize": "both"}), "autoSize must be one of"),
            (json!({"columnsKind": "flexible"}), "columnsKind must be one of"),
            (json!({"paragraphSpacingLimit": -1}), "paragraphSpacingLimit must be a number of points from 0 to 15552"),
            (json!({"firstBaselineMin": 20000}), "firstBaselineMin must be a number of points from 0 to 15552"),
            (json!({"gutter": -5}), "gutter must be a number of points from 0 to 15552"),
            (json!({"gutter": 1e300}), "gutter must be a number of points from 0 to 15552"),
            (json!({"gutter": "12pt"}), "gutter must be a number of points from 0 to 15552"),
            (json!({"columns": 99}), "columns must be a whole number from 1 to 40"),
            (json!({"columns": "two"}), "columns must be a whole number from 1 to 40"),
            (json!({"columns": 2.5}), "columns must be a whole number from 1 to 40"),
            (json!({"balanceColumns": "yes"}), "balanceColumns must be true or false"),
            (json!({"ignoreWrap": 1}), "ignoreWrap must be true or false"),
            (json!({"columnRule": "on"}), "columnRule must be true or false"),
            (json!({"noLineBreaks": 0}), "noLineBreaks must be true or false"),
            (json!({"useMinimumHeight": "true"}), "useMinimumHeight must be true or false"),
            (json!({"useMinimumWidth": []}), "useMinimumWidth must be true or false"),
            (json!({"vertical": "yes"}), "vertical must be true or false"),
        ] {
            let mut p = params.clone();
            p["ids"] = json!([id.0]);
            let e = s.execute("object.textFrameOptions", &p).expect_err("refused").to_string();
            assert!(e.contains(says), "{params}: {e}");
            assert_eq!(options(&s), before, "{params}");
        }
        // Values in range apply, the ends included, and null keeps a side.
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "inset": [0, null, 15552, 4.5], "verticalJustification": "bottom"})).unwrap();
        let o = options(&s);
        assert_eq!(o.inset, [0.0, before.inset[1], 15552.0, 4.5]);
        assert_eq!(o.vertical_justification, designcraft_doc::VerticalJustification::Bottom);
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "inset": 6, "firstBaseline": "capHeight"})).unwrap();
        let o = options(&s);
        assert_eq!(o.inset, [6.0; 4]);
        assert_eq!(o.first_baseline, designcraft_doc::FirstBaseline::CapHeight);
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "columns": 3, "gutter": 15552, "balanceColumns": true, "ignoreWrap": true}))
            .unwrap();
        let o = options(&s);
        assert_eq!((o.columns, o.gutter, o.balance_columns, o.ignore_wrap), (3, 15552.0, true, true));
        s.execute("object.textFrameOptions", &json!({"ids": [id.0], "gutter": 0, "balanceColumns": false})).unwrap();
        let o = options(&s);
        assert_eq!((o.gutter, o.balance_columns), (0.0, false));
    }
}

#[cfg(test)]
mod anchored_copy_tests {
    #[test]
    fn duplicating_reversed_threaded_frames_keeps_the_source_thread_order() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let first = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100], "content": "text", "text": "One\nTwo\nThree\nFour"})).unwrap();
        let first_id = ItemId(first["id"].as_u64().unwrap());
        let second = s.execute("frame.create", &json!({"rect": [120, 0, 220, 100], "content": "unassigned"})).unwrap();
        let second_id = ItemId(second["id"].as_u64().unwrap());
        s.execute("text.thread", &json!({"from": first_id.0, "to": second_id.0})).unwrap();
        let src = s.doc().unwrap().doc.clone();
        let mut dst = (*src).clone();
        let copy = duplicate_from(&mut dst, &src, &[second_id, first_id], SpreadRef::Doc(0), Vec2::new(10.0, 10.0)).unwrap();
        assert_eq!(copy.len(), 2);
        let story = dst.item(copy[1]).unwrap().text_frame().unwrap().story;
        assert_eq!(dst.story(story).unwrap().frames, [copy[1], copy[0]], "the copy keeps first → second flow");
        dst.check().unwrap();
    }

    #[test]
    fn pasted_frames_keep_their_source_thread_order() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host =
            s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Before after and more words."})).unwrap();
        let host_sid = designcraft_doc::StoryId(host["story"].as_u64().unwrap());
        let first = s.execute("frame.create", &json!({"rect": [0, 0, 60, 40], "content": "text", "text": "One\nTwo\nThree\nFour"})).unwrap();
        let first_id = ItemId(first["id"].as_u64().unwrap());
        let story = designcraft_doc::StoryId(first["story"].as_u64().unwrap());
        let second = s.execute("frame.create", &json!({"rect": [300, 400, 500, 600], "content": "unassigned"})).unwrap();
        let second_id = ItemId(second["id"].as_u64().unwrap());
        s.execute("text.thread", &json!({"from": first_id.0, "to": second_id.0})).unwrap();
        // Anchor them in the opposite order from their thread: second first, then first.
        s.execute("anchored.insert", &json!({"ids": [second_id.0], "story": host_sid.0, "pos": 0})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [first_id.0], "story": host_sid.0, "pos": 7})).unwrap();
        let len = s.doc().unwrap().doc.story(host_sid).unwrap().len();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": 0, "focus": len})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": host_sid.0, "anchor": len, "focus": len})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        let objects = &d.story(host_sid).unwrap().objects;
        assert_eq!(objects.len(), 4);
        let (second_copy, first_copy) = (&objects[2].item, &objects[3].item);
        let copied = first_copy.text_frame().unwrap().story;
        assert_eq!(second_copy.text_frame().unwrap().story, copied);
        assert_eq!(d.story(copied).unwrap().frames, [first_copy.id, second_copy.id], "source thread order");
        assert_eq!(d.story(story).unwrap().frames, [first_id, second_id]);
        assert_reopens(d);
    }

    #[test]
    fn pasting_reversed_threaded_objects_into_text_preserves_order() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Host"})).unwrap();
        let first = s.execute("frame.create", &json!({"rect": [0, 0, 60, 40], "content": "text", "text": "One"})).unwrap();
        let second = s.execute("frame.create", &json!({"rect": [120, 0, 220, 100], "content": "unassigned"})).unwrap();
        s.execute("text.thread", &json!({"from": first["id"], "to": second["id"]})).unwrap();
        s.execute("selection.set", &json!({"ids": [second["id"], first["id"]]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": host["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        let objects = &d.story(designcraft_doc::StoryId(host["story"].as_u64().unwrap())).unwrap().objects;
        let story = objects[0].item.text_frame().unwrap().story;
        assert_eq!(d.story(story).unwrap().frames, [objects[1].item.id, objects[0].item.id]);
        d.check().unwrap();
    }

    use super::*;
    use designcraft_doc::AnchoredObject;

    /// A text frame with an inline rectangle; returns the frame and the anchored item's id.
    fn frame_with_inline_box(s: &mut Session) -> (ItemId, ItemId) {
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Before after."})).unwrap();
        let frame = ItemId(r["id"].as_u64().unwrap());
        let sid = s.doc().unwrap().doc.item(frame).unwrap().text_frame().unwrap().story;
        let b = s.execute("frame.create", &json!({"rect": [450, 450, 474, 490]})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [b["id"]], "story": sid.0, "pos": 7})).unwrap();
        (frame, s.doc().unwrap().doc.story(sid).unwrap().objects[0].item.id)
    }

    fn assert_reopens(doc: &Document) {
        doc.check().unwrap();
        designcraft_format::load(&designcraft_format::save(doc).unwrap()).unwrap();
    }

    // #1522: the copy kept the anchored object's id, and the saved file no longer opened.
    #[test]
    fn duplicating_a_frame_with_an_anchored_object_saves_a_file_that_reopens() {
        let mut s = Session::new();
        let (frame, anchored) = frame_with_inline_box(&mut s);
        s.execute("transform.move", &json!({"ids": [frame.0], "dx": 10, "dy": 10, "copy": true})).unwrap();
        let doc = &s.doc().unwrap().doc;
        assert_eq!(doc.anchored_items().iter().filter(|(_, i)| i.id == anchored).count(), 1);
        assert_eq!(doc.anchored_items().len(), 2);
        assert_reopens(doc);
    }

    #[test]
    fn pasting_a_frame_with_an_anchored_object_twice_keeps_ids_unique() {
        let mut s = Session::new();
        let (frame, _) = frame_with_inline_box(&mut s);
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let doc = &s.doc().unwrap().doc;
        assert_eq!(doc.anchored_items().len(), 3);
        assert_reopens(doc);
    }

    // IDML import can anchor a text frame; its story is copied too, with the copy in its thread.
    #[test]
    fn an_anchored_text_frame_gets_its_own_story_copy() {
        let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
        let layer = d.default_layer();
        let (host, host_sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 300.0), layer, "Host", ParaFormat::default()).unwrap();
        let (inner, inner_sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 50.0, 50.0), layer, "Inner", ParaFormat::default()).unwrap();
        let item = d.item(inner).unwrap().clone();
        let inner_story = d.stories.get(&inner_sid).unwrap().clone();
        d.remove_item(inner).unwrap();
        d.stories.insert(inner_sid, inner_story);
        d.story_mut(host_sid).unwrap().insert_object(0, AnchoredObject { item, position: Default::default(), caption_id: None });
        d.check().unwrap();
        let src = d.clone();
        let copy = duplicate_from(&mut d, &src, &[host], SpreadRef::Doc(0), Vec2::new(10.0, 10.0)).unwrap();
        let copy_sid = d.item(copy[0]).unwrap().text_frame().unwrap().story;
        let anchored = &d.story(copy_sid).unwrap().objects[0].item;
        assert_ne!(anchored.id, inner);
        let anchored_sid = anchored.text_frame().unwrap().story;
        assert_ne!(anchored_sid, inner_sid);
        assert_eq!(d.story(anchored_sid).unwrap().frames, [anchored.id]);
        assert_eq!(d.story(inner_sid).unwrap().frames, [inner]);
        assert_reopens(&d);
    }

    // Each story refers to an anchor in the story anchored in it, which is copied after it.
    #[test]
    fn cross_references_into_anchored_stories_follow_their_copies() {
        let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
        let layer = d.default_layer();
        let mut frame =
            |text: &str| d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 50.0, 50.0), layer, text, ParaFormat::default()).unwrap();
        let (host, host_sid) = frame("Host ");
        let (inner, inner_sid) = frame("Inner ");
        let (deep, deep_sid) = frame("Deep");
        for (into, (id, sid)) in [(inner_sid, (deep, deep_sid)), (host_sid, (inner, inner_sid))] {
            let target = d.story_mut(sid).unwrap().insert_anchor(0, "Here");
            let st = d.story_mut(into).unwrap();
            st.insert_xref(st.len(), designcraft_doc::CrossRef { target, ..Default::default() });
            let item = d.item(id).unwrap().clone();
            let story = d.stories.get(&sid).unwrap().clone();
            d.remove_item(id).unwrap();
            d.stories.insert(sid, story);
            d.story_mut(into).unwrap().insert_object(0, AnchoredObject { item, position: Default::default(), caption_id: None });
        }
        d.check().unwrap();
        let src = d.clone();
        let copy = duplicate_from(&mut d, &src, &[host], SpreadRef::Doc(0), Vec2::new(10.0, 10.0)).unwrap();
        let anchored = |sid: StoryId| d.story(sid).unwrap().objects[0].item.text_frame().unwrap().story;
        let host_copy = d.item(copy[0]).unwrap().text_frame().unwrap().story;
        let inner_copy = anchored(host_copy);
        let deep_copy = anchored(inner_copy);
        for (refers, dest) in [(host_copy, inner_copy), (inner_copy, deep_copy)] {
            let target = d.story(refers).unwrap().xrefs[0].target;
            assert_eq!(target, d.story(dest).unwrap().anchors[0].id, "the copied cross-reference points at the copied anchor");
            assert_eq!(d.find_anchor(target).map(|(at, _)| at), Some(dest));
        }
        assert_reopens(&d);
    }
}

#[cfg(test)]
mod unlock_on_parent_spread_tests {
    use designcraft_doc::ItemId;
    use serde_json::json;

    use crate::Session;

    fn locked_frame(s: &mut Session, spread: serde_json::Value) -> ItemId {
        let r = s.execute("frame.create", &json!({"spread": spread, "rect": [10, 10, 90, 90]})).unwrap();
        let id = ItemId(r["id"].as_u64().unwrap());
        s.execute("object.lock", &json!({"ids": [id.0]})).unwrap();
        id
    }

    fn locked(s: &Session, id: ItemId) -> bool {
        s.doc().unwrap().doc.item(id).unwrap().locked
    }

    #[test]
    fn unlock_all_and_show_all_act_on_the_spreads_being_edited() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let on_page = locked_frame(&mut s, json!(0));
        let on_parent = locked_frame(&mut s, json!({"kind": "parent", "index": 0}));
        s.execute("object.hide", &json!({"ids": [on_parent.0]})).unwrap();

        s.execute("layout.parents.edit", &json!({"on": true})).unwrap();
        s.execute("object.unlockAll", &json!({})).unwrap();
        s.execute("object.showAll", &json!({})).unwrap();
        assert!(!locked(&s, on_parent), "a parent item unlocks while parents are edited");
        assert!(!s.doc().unwrap().doc.item(on_parent).unwrap().hidden);
        assert!(locked(&s, on_page), "the document pages are not the spreads being edited");

        s.execute("layout.parents.edit", &json!({"on": false})).unwrap();
        s.execute("object.unlockAll", &json!({})).unwrap();
        assert!(!locked(&s, on_page));
    }

    #[test]
    fn unlock_all_selects_what_it_unlocked() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let first_layer = s.doc().unwrap().doc.default_layer().0;
        let [a, b, hidden] = [0; 3].map(|_| locked_frame(&mut s, json!(0)));
        s.execute("object.setFlags", &json!({"ids": [hidden.0], "hidden": true})).unwrap();
        s.execute("layer.new", &json!({"name": "Locked"})).unwrap();
        let on_locked_layer = locked_frame(&mut s, json!(0));
        let layer = s.doc().unwrap().doc.item(on_locked_layer).unwrap().layer;
        s.execute("layer.set", &json!({"id": layer.0, "locked": true})).unwrap();
        s.execute("layer.activate", &json!({"id": first_layer})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 90, 90]})).unwrap()["id"].as_u64().unwrap();

        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.execute("object.unlockAll", &json!({})).unwrap();
        let selected = |s: &Session| s.doc().unwrap().selection.items.clone();
        assert_eq!(selected(&s), [a, b]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(locked(&s, a));
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(selected(&s), [a, b], "the selection comes back with the unlock");
        assert!([a, b, hidden, on_locked_layer].iter().all(|id| !locked(&s, *id)), "all unlocked, the last two can't be selected");

        // Nothing is locked any more: the selection stays.
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.execute("object.unlockAll", &json!({})).unwrap();
        assert_eq!(selected(&s), [ItemId(free)]);
    }

    #[test]
    fn a_parent_item_unlocks_by_id() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let on_parent = locked_frame(&mut s, json!({"kind": "parent", "index": 0}));
        assert!(locked(&s, on_parent));
        s.execute("object.setFlags", &json!({"ids": [on_parent.0], "locked": false})).unwrap();
        assert!(!locked(&s, on_parent));
    }
}

#[cfg(test)]
mod transform_guard_tests {
    use std::sync::Arc;

    use designcraft_doc::ItemId;
    use designcraft_geom::Affine;
    use serde_json::json;

    use crate::Session;

    #[test]
    fn rotate_scale_shear_and_flip_skip_locked_objects() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        let locked = s.execute("frame.create", &json!({"rect": [100, 10, 150, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.lock", &json!({"ids": [locked]})).unwrap();

        let locked_only_before = s.doc().unwrap().doc.clone();
        let undo_before = s.doc().unwrap().history.undo.len();
        for (cmd, params) in [
            ("transform.rotate", json!({"ids": [locked], "angle": 30})),
            ("transform.scale", json!({"ids": [locked], "sx": 1.5, "sy": 1.5})),
            ("transform.shear", json!({"ids": [locked], "angle": 15})),
            ("transform.flip", json!({"ids": [locked], "axis": "horizontal"})),
        ] {
            s.execute(cmd, &params).unwrap();
            assert!(Arc::ptr_eq(&locked_only_before, &s.doc().unwrap().doc), "{cmd} must leave a locked object untouched");
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_before, "{cmd} must not record an empty undo step");
        }

        let locked_item = s.doc().unwrap().doc.item(ItemId(locked)).unwrap().clone();
        for (cmd, params) in [
            ("transform.rotate", json!({"ids": [free, locked], "angle": 30})),
            ("transform.scale", json!({"ids": [free, locked], "sx": 1.5, "sy": 1.5})),
            ("transform.shear", json!({"ids": [free, locked], "angle": 15})),
            ("transform.flip", json!({"ids": [free, locked], "axis": "horizontal"})),
        ] {
            let free_before = s.doc().unwrap().doc.item(ItemId(free)).unwrap().clone();
            s.execute(cmd, &params).unwrap();
            assert_eq!(s.doc().unwrap().doc.item(ItemId(locked)).unwrap(), &locked_item, "{cmd} moved a locked object in a mixed selection");
            assert_ne!(s.doc().unwrap().doc.item(ItemId(free)).unwrap(), &free_before, "{cmd} must still transform the unlocked object");
        }
    }

    #[test]
    fn align_refuses_group_with_member_and_aligns_member_in_spread_space() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [0, 0, 20, 20]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [0, 30, 10, 40]})).unwrap()["id"].as_u64().unwrap();
        let c = s.execute("frame.create", &json!({"rect": [40, 30, 50, 40]})).unwrap()["id"].as_u64().unwrap();
        let group = s.execute("object.group", &json!({"ids": [b, c]})).unwrap()["id"].as_u64().unwrap();
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.align", &json!({"ids": [group, b], "edge": "left"})).is_err());
        assert!(s.execute("object.align", &json!({"ids": [a, group, b], "edge": "left"})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "refused align leaves document unchanged");

        // Aligning a member of a rotated/scaled group moves it accurately in spread space.
        s.edit(|d, _| {
            d.item_mut(ItemId(group)).unwrap().xf = Affine::new([0.0, 2.0, -1.0, 0.0, 150.0, 30.0]);
            Ok(())
        })
        .unwrap();
        let spread_bounds = |s: &Session, id: u64| {
            let d = &s.doc().unwrap().doc;
            let loc = d.find(ItemId(id)).unwrap();
            d.item_at(&loc).unwrap().bounds_under(d.parent_xf(&loc)).unwrap()
        };
        let old = spread_bounds(&s, b);
        s.execute("object.align", &json!({"ids": [a, b], "edge": "top"})).unwrap();
        let moved = spread_bounds(&s, b);
        assert!(moved.y0.abs() < 1e-9, "member top should align to a's top in spread space: {moved:?}");
        assert!((moved.x0 - old.x0).abs() < 1e-9 && (moved.x1 - old.x1).abs() < 1e-9, "vertical align must not shift x");
    }

    #[test]
    fn flex_children_refuse_align_distribute_and_unreordered_moves() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for x in [0.0, 110.0, 220.0] {
            ids.push(s.execute("frame.create", &json!({"rect": [x, 0.0, x + 100.0, 50.0]})).unwrap()["id"].as_u64().unwrap());
        }
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        let container = s.execute("flex.add", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [400, 100, 460, 150]})).unwrap()["id"].as_u64().unwrap();

        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.align", &json!({"ids": [ids[0], ids[1]], "edge": "left"})).is_err());
        assert!(s.execute("object.align", &json!({"ids": [ids[0]], "edge": "right", "to": "page"})).is_err());
        assert!(s.execute("object.distribute", &json!({"ids": ids, "edge": "left", "spacing": 40})).is_err());
        // Small move or moving all children together keeps the same slot, so Flex Layout would put them back.
        assert!(s.execute("transform.move", &json!({"ids": [ids[0]], "dx": 10, "dy": 0})).is_err());
        assert!(s.execute("transform.move", &json!({"ids": ids, "dx": 250, "dy": 0})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "refused flex edits must leave document unchanged");

        // Aligning a free object to a flex child chosen as the stationary key object still works.
        s.execute("selection.set", &json!({"ids": [ids[0], free]})).unwrap();
        s.execute("selection.key", &json!({"id": ids[0]})).unwrap();
        s.execute("object.align", &json!({"edge": "left", "to": "keyObject"})).unwrap();
        assert!(s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0.abs() < 1e-6);

        // Moving the flex container itself still works.
        let container_x = s.doc().unwrap().doc.item(ItemId(container)).unwrap().bounds().x0;
        s.execute("transform.move", &json!({"ids": [container], "dx": 25, "dy": 0})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(container)).unwrap().bounds().x0 - (container_x + 25.0)).abs() < 1e-6);

        // Dragging a child past another child reorders the container and succeeds.
        s.execute("transform.move", &json!({"ids": [ids[0]], "dx": 250, "dy": 0})).unwrap();
        let order: Vec<u64> = s.doc().unwrap().doc.item(ItemId(container)).unwrap().children().iter().map(|c| c.id.0).collect();
        assert_eq!(order, [ids[1], ids[2], ids[0]]);
    }

    #[test]
    fn singular_group_refuses_align_and_move() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 0, 120, 20]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap()["id"].as_u64().unwrap();
        let c = s.execute("frame.create", &json!({"rect": [20, 0, 30, 10]})).unwrap()["id"].as_u64().unwrap();
        let group = s.execute("object.group", &json!({"ids": [b, c]})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            d.item_mut(ItemId(group)).unwrap().xf = Affine::scale(1e-9);
            Ok(())
        })
        .unwrap();
        let squashed = s.doc().unwrap().doc.clone();
        assert!(s.execute("object.align", &json!({"ids": [a, b], "edge": "right"})).is_err());
        assert!(s.execute("transform.move", &json!({"ids": [b], "dx": 20, "dy": 0})).is_err());
        assert!(s.execute("transform.move", &json!({"ids": [b], "dx": 20, "dy": 0, "content": true})).is_err());
        assert!(Arc::ptr_eq(&squashed, &s.doc().unwrap().doc), "refused commands leave squashed group untouched");
    }

    #[test]
    fn move_excludes_skipped_locked_targets_and_avoids_empty_undo() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        let layer = s.execute("layer.new", &json!({"name": "Locked"})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.activate", &json!({"id": layer})).unwrap();
        let layer_locked = s.execute("frame.create", &json!({"rect": [100, 10, 150, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.set", &json!({"id": layer, "locked": true})).unwrap();
        // Seed redo history to verify a no-op locked move does not clear it.
        s.execute("transform.move", &json!({"ids": [free], "dx": 5, "dy": 0})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();

        let before = s.doc().unwrap().doc.clone();
        let undo_before = s.doc().unwrap().history.undo.len();
        let redo_before = s.doc().unwrap().history.redo.len();
        assert!(redo_before > 0);
        for params in [json!({"ids": [layer_locked], "dx": 20, "dy": 0}), json!({"ids": [layer_locked], "dx": 20, "dy": 0, "content": true})] {
            let r = s.execute("transform.move", &params).unwrap();
            assert_eq!(r, json!({"moved": 0, "ids": []}), "{params}");
            assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "all-locked move must not edit the document");
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
            assert_eq!(s.doc().unwrap().history.redo.len(), redo_before);
        }

        let r = s.execute("transform.move", &json!({"ids": [free, layer_locked], "dx": 15, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [free]}));
        assert_eq!(s.doc().unwrap().doc.item(ItemId(layer_locked)).unwrap().bounds().x0, 100.0);
        assert_eq!(s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0, 25.0);
    }

    #[test]
    fn failed_flex_preview_does_not_publish_journal_or_transform_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for x in [0.0, 110.0, 220.0] {
            ids.push(s.execute("frame.create", &json!({"rect": [x, 0.0, x + 100.0, 50.0]})).unwrap()["id"].as_u64().unwrap());
        }
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();
        s.execute("selection.set", &json!({"ids": [ids[0]]})).unwrap();

        let before = s.doc().unwrap().doc.clone();
        let undo_before = s.doc().unwrap().history.undo.len();
        let journal_before = s.journal.len();
        s.begin_interaction("Move").unwrap();
        // First preview reorders; returning to a non-reordering offset is refused and restores start.
        s.preview("transform.move", json!({"ids": [ids[0]], "dx": 250, "dy": 0})).unwrap();
        assert!(s.preview("transform.move", json!({"ids": [ids[0]], "dx": 10, "dy": 0})).is_err());
        s.commit_interaction().unwrap();

        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
        assert_eq!(s.journal.len(), journal_before, "discarded preview must not be journaled on commit");
        assert!(s.execute("transform.again", &json!({"ids": [ids[0]]})).is_err(), "discarded preview must not remain in Transform Again");
    }

    #[test]
    fn transform_again_individually_rolls_back_if_a_later_target_is_refused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [0, 200, 50, 250]})).unwrap()["id"].as_u64().unwrap();
        let a = s.execute("frame.create", &json!({"rect": [0, 0, 100, 50]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [110, 0, 210, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();
        // Record a small move on the free object.
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.execute("transform.move", &json!({"dx": 10, "dy": 0})).unwrap();

        let before = s.doc().unwrap().doc.clone();
        let undo_before = s.doc().unwrap().history.undo.len();
        assert!(s.execute("transform.again", &json!({"individually": true, "ids": [free, a]})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "refused Transform Again Individually must roll back earlier targets");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
    }

    #[test]
    fn mixed_flex_move_moves_free_and_reordered_targets_without_blocking() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut a_ids = Vec::new();
        for x in [0.0, 110.0] {
            a_ids.push(s.execute("frame.create", &json!({"rect": [x, 0.0, x + 100.0, 50.0]})).unwrap()["id"].as_u64().unwrap());
        }
        s.execute("selection.set", &json!({"ids": a_ids})).unwrap();
        let c_a = s.execute("flex.add", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        let mut b_ids = Vec::new();
        for x in [0.0, 500.0] {
            b_ids.push(s.execute("frame.create", &json!({"rect": [x, 100.0, x + 100.0, 150.0]})).unwrap()["id"].as_u64().unwrap());
        }
        s.execute("selection.set", &json!({"ids": b_ids})).unwrap();
        let c_b = s.execute("flex.add", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        let free = s.execute("frame.create", &json!({"rect": [300, 200, 360, 250]})).unwrap()["id"].as_u64().unwrap();
        let locked = s.execute("frame.create", &json!({"rect": [400, 200, 460, 250]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.lock", &json!({"ids": [locked]})).unwrap();

        // Mixed selection with a free object: small move moves the free object while the flex child stays put.
        let child_before = s.doc().unwrap().doc.item(ItemId(a_ids[0])).unwrap().bounds();
        let r = s.execute("transform.move", &json!({"ids": [a_ids[0], free], "dx": 15, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [free]}));
        assert_eq!(s.doc().unwrap().doc.item(ItemId(a_ids[0])).unwrap().bounds(), child_before);
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 315.0).abs() < 1e-6);

        // Drag preview on the mixed selection also succeeds on every pointer step.
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [a_ids[0], free], "dx": 10, "dy": 0})).unwrap();
        s.commit_interaction().unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 325.0).abs() < 1e-6);

        // Moving a flex child with only a locked companion still refuses since nothing can move.
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("transform.move", &json!({"ids": [a_ids[0], locked], "dx": 10, "dy": 0})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));

        // Multiple flex containers: if one reorders while the second keeps its order, succeed and report only the reordered child.
        let b_before = s.doc().unwrap().doc.item(ItemId(b_ids[0])).unwrap().bounds();
        let r = s.execute("transform.move", &json!({"ids": [a_ids[0], b_ids[0]], "dx": 200, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [a_ids[0]]}));
        let order_a: Vec<u64> = s.doc().unwrap().doc.item(ItemId(c_a)).unwrap().children().iter().map(|c| c.id.0).collect();
        let order_b: Vec<u64> = s.doc().unwrap().doc.item(ItemId(c_b)).unwrap().children().iter().map(|c| c.id.0).collect();
        assert_eq!(order_a, [a_ids[1], a_ids[0]]);
        assert_eq!(order_b, b_ids);
        assert_eq!(s.doc().unwrap().doc.item(ItemId(b_ids[0])).unwrap().bounds(), b_before);
    }

    #[test]
    fn failed_preview_in_other_document_keeps_first_documents_transform_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [a], "dx": 25, "dy": 0})).unwrap();

        // Open a second document, start its own interaction, and trigger a failing preview.
        s.execute("file.new", &json!({})).unwrap();
        s.begin_interaction("Move").unwrap();
        assert!(s.preview("transform.move", json!({"ids": [999_999], "dx": 5, "dy": 0})).is_err());
        s.cancel_interaction();

        // Back on document A, committing keeps its Transform Again record intact.
        s.set_active(0);
        s.commit_interaction().unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(a)).unwrap().bounds().x0 - 35.0).abs() < 1e-6);
        s.execute("transform.again", &json!({"ids": [a]})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(a)).unwrap().bounds().x0 - 60.0).abs() < 1e-6);
    }

    #[test]
    fn lock_skipped_transform_does_not_overwrite_transform_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        let layer = s.execute("layer.new", &json!({"name": "Locked"})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.activate", &json!({"id": layer})).unwrap();
        let layer_locked = s.execute("frame.create", &json!({"rect": [100, 10, 150, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("layer.set", &json!({"id": layer, "locked": true})).unwrap();

        // Apply a real move, then attempt a lock-skipped move and rotate.
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.execute("transform.move", &json!({"ids": [free], "dx": 30, "dy": 0})).unwrap();
        s.execute("transform.move", &json!({"ids": [layer_locked], "dx": 200, "dy": 0})).unwrap();
        s.execute("transform.rotate", &json!({"ids": [layer_locked], "angle": 45})).unwrap();

        // Transform Again must still repeat the applied +30 move, not the skipped commands.
        s.execute("transform.again", &json!({"ids": [free]})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 70.0).abs() < 1e-6);
    }

    #[test]
    fn flex_child_group_members_reverted_when_all_moved_but_single_member_moves() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a1 = s.execute("frame.create", &json!({"rect": [0, 0, 40, 50]})).unwrap()["id"].as_u64().unwrap();
        let a2 = s.execute("frame.create", &json!({"rect": [50, 0, 100, 50]})).unwrap()["id"].as_u64().unwrap();
        let g = s.execute("object.group", &json!({"ids": [a1, a2]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [110, 0, 210, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [g, b]})).unwrap();
        let c = s.execute("flex.add", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [300, 200, 360, 250]})).unwrap()["id"].as_u64().unwrap();

        // Moving all visible members of a flex child group without reordering is refused.
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("transform.move", &json!({"ids": [a1, a2], "dx": 15, "dy": 0})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));

        // Moving all members with a free companion moves only the free item; group members revert.
        let a1_before = super::distribution_bounds(&s.doc().unwrap().doc, ItemId(a1)).unwrap();
        let a2_before = super::distribution_bounds(&s.doc().unwrap().doc, ItemId(a2)).unwrap();
        let r = s.execute("transform.move", &json!({"ids": [a1, a2, free], "dx": 15, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [free]}));
        let d = &s.doc().unwrap().doc;
        assert_eq!(super::distribution_bounds(d, ItemId(a1)).unwrap(), a1_before);
        assert_eq!(super::distribution_bounds(d, ItemId(a2)).unwrap(), a2_before);
        assert!((d.item(ItemId(free)).unwrap().bounds().x0 - 315.0).abs() < 1e-6);

        // Moving a single member inside the flex child group still edits its internal geometry.
        let g_width_before = d.item(ItemId(g)).unwrap().bounds().width();
        let r = s.execute("transform.move", &json!({"ids": [a1], "dx": 15, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [a1]}));
        let g_width_after = s.doc().unwrap().doc.item(ItemId(g)).unwrap().bounds().width();
        assert!(g_width_after < g_width_before);

        // Moving all members past a sibling reorders the flex child group inside the container.
        let r = s.execute("transform.move", &json!({"ids": [a1, a2], "dx": 250, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 2, "ids": [a1, a2]}));
        let order: Vec<u64> = s.doc().unwrap().doc.item(ItemId(c)).unwrap().children().iter().map(|ch| ch.id.0).collect();
        assert_eq!(order, [b, g]);

        // Content-mode move on all non-graphic members of the flex child group is refused.
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("transform.move", &json!({"ids": [a1, a2], "dx": 15, "dy": 0, "content": true})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    }

    #[test]
    fn direct_locked_move_during_open_preview_keeps_preview_transform_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        let locked = s.execute("frame.create", &json!({"rect": [100, 10, 150, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.lock", &json!({"ids": [locked]})).unwrap();

        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [free], "dx": 25, "dy": 0})).unwrap();
        let r = s.execute("transform.move", &json!({"ids": [locked], "dx": 10, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 0, "ids": []}));
        s.commit_interaction().unwrap();

        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 35.0).abs() < 1e-6);
        s.execute("transform.again", &json!({"ids": [free]})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 60.0).abs() < 1e-6);
    }

    #[test]
    fn canceling_concurrent_previews_in_two_docs_leaves_neither_in_transform_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        let uid_a = s.doc().unwrap().uid;
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [a], "dx": 25, "dy": 0})).unwrap();

        s.execute("file.new", &json!({})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(a, b);
        s.execute("selection.set", &json!({"ids": [b]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [b], "dx": 5, "dy": 0})).unwrap();

        s.cancel_interaction_of(uid_a);
        s.cancel_interaction();

        assert!(s.execute("transform.again", &json!({"ids": [b]})).is_err());
        s.set_active(0);
        assert!(s.execute("transform.again", &json!({"ids": [a]})).is_err());
    }

    #[test]
    fn transform_again_preserves_implicit_content_mode_in_flex_child() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        let g = s.execute("frame.create", &json!({"rect": [0, 0, 100, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "p.png", "frame": g})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [110, 0, 210, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [g, b]})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        let frame_before = s.doc().unwrap().doc.item(ItemId(g)).unwrap().bounds();
        let gfx_x_before = s.doc().unwrap().doc.item(ItemId(g)).unwrap().graphic().unwrap().xf.translation().x;
        s.execute("selection.set", &json!({"ids": [g], "content": true})).unwrap();
        s.execute("transform.move", &json!({"dx": 10, "dy": 0})).unwrap();
        let gfx_x_after_move = s.doc().unwrap().doc.item(ItemId(g)).unwrap().graphic().unwrap().xf.translation().x;
        assert!((gfx_x_after_move - gfx_x_before - 10.0).abs() < 1e-6);
        assert_eq!(s.doc().unwrap().doc.item(ItemId(g)).unwrap().bounds(), frame_before);

        s.execute("transform.again", &json!({})).unwrap();
        let gfx_x_after_repeat = s.doc().unwrap().doc.item(ItemId(g)).unwrap().graphic().unwrap().xf.translation().x;
        assert!((gfx_x_after_repeat - gfx_x_after_move - 10.0).abs() < 1e-6);
        assert_eq!(s.doc().unwrap().doc.item(ItemId(g)).unwrap().bounds(), frame_before);
    }

    #[test]
    fn flex_child_multistate_group_allows_single_state_move_and_refuses_all_states() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let s0 = s.execute("frame.create", &json!({"rect": [20, 20, 40, 40]})).unwrap()["id"].as_u64().unwrap();
        let s1 = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        let mso = s.execute("states.create", &json!({"ids": [s0, s1]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [110, 0, 210, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [mso, b]})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        let s1_before = super::distribution_bounds(&s.doc().unwrap().doc, ItemId(s1)).unwrap();
        let s0_before = super::distribution_bounds(&s.doc().unwrap().doc, ItemId(s0)).unwrap();
        let r = s.execute("transform.move", &json!({"ids": [s0], "dx": 10, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [s0]}));
        let d = &s.doc().unwrap().doc;
        assert_eq!(super::distribution_bounds(d, ItemId(s1)).unwrap(), s1_before);
        assert!((super::distribution_bounds(d, ItemId(s0)).unwrap().x0 - (s0_before.x0 + 10.0)).abs() < 1e-6);

        let s0_mid = super::distribution_bounds(d, ItemId(s0)).unwrap();
        let r = s.execute("transform.move", &json!({"ids": [s0], "dx": 10, "dy": 0, "content": true})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [s0]}));
        let d = &s.doc().unwrap().doc;
        assert_eq!(super::distribution_bounds(d, ItemId(s1)).unwrap(), s1_before);
        assert!((super::distribution_bounds(d, ItemId(s0)).unwrap().x0 - (s0_mid.x0 + 10.0)).abs() < 1e-6);

        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("transform.move", &json!({"ids": [s0, s1], "dx": 10, "dy": 0})).is_err());
        assert!(s.execute("transform.move", &json!({"ids": [mso], "dx": 10, "dy": 0})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    }

    #[test]
    fn flex_move_excludes_unchanged_index_sibling_from_moved_ids() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for x in [0.0, 110.0, 220.0] {
            ids.push(s.execute("frame.create", &json!({"rect": [x, 0.0, x + 100.0, 50.0]})).unwrap()["id"].as_u64().unwrap());
        }
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        let c = s.execute("flex.add", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        let x2_before = s.doc().unwrap().doc.item(ItemId(ids[2])).unwrap().bounds();
        let r = s.execute("transform.move", &json!({"ids": [ids[0], ids[2]], "dx": 150, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [ids[0]]}));
        let d = &s.doc().unwrap().doc;
        let order: Vec<u64> = d.item(ItemId(c)).unwrap().children().iter().map(|ch| ch.id.0).collect();
        assert_eq!(order, [ids[1], ids[0], ids[2]]);
        assert_eq!(d.item(ItemId(ids[2])).unwrap().bounds(), x2_before);
    }

    #[test]
    fn direct_transform_during_interaction_is_provisional_across_cancel_preview_and_commit() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.execute("transform.move", &json!({"dx": 7, "dy": 0})).unwrap();

        // Cancel discards both the preview and the direct transform run inside the interaction.
        let before_cancel = s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0;
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [free], "dx": 25, "dy": 0})).unwrap();
        s.execute("transform.move", &json!({"ids": [free], "dx": 1, "dy": 0})).unwrap();
        s.cancel_interaction();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - before_cancel).abs() < 1e-6);
        s.execute("transform.again", &json!({"ids": [free]})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - (before_cancel + 7.0)).abs() < 1e-6);

        // A later preview restores the snapshot and discards the earlier provisional direct transform.
        let before_overwrite = s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0;
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [free], "dx": 25, "dy": 0})).unwrap();
        s.execute("transform.move", &json!({"ids": [free], "dx": 1, "dy": 0})).unwrap();
        s.preview("transform.move", json!({"ids": [free], "dx": 50, "dy": 0})).unwrap();
        s.commit_interaction().unwrap();
        let after_overwrite = s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0;
        assert!((after_overwrite - (before_overwrite + 50.0)).abs() < 1e-6);
        // Sequence includes the seeded +7 move; verify repeating on a fresh target applies +7 + 50 (not +58).
        let probe = s.execute("frame.create", &json!({"rect": [10, 100, 60, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("transform.again", &json!({"ids": [probe], "sequence": true})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(probe)).unwrap().bounds().x0 - (10.0 + 7.0 + 50.0)).abs() < 1e-6);

        // Preview followed by direct move and commit preserves chronological order (latest is +1).
        let before_commit = s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0;
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [free], "dx": 25, "dy": 0})).unwrap();
        s.execute("transform.move", &json!({"ids": [free], "dx": 1, "dy": 0})).unwrap();
        s.commit_interaction().unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - (before_commit + 26.0)).abs() < 1e-6);
        s.execute("transform.again", &json!({"ids": [free]})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - (before_commit + 27.0)).abs() < 1e-6);
    }

    #[test]
    fn transform_again_sequence_with_content_and_copy_keeps_explicit_targets() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        let g = s.execute("frame.create", &json!({"rect": [0, 200, 100, 250]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "p.png", "frame": g})).unwrap();
        let f0 = s.execute("frame.create", &json!({"rect": [0, 0, 100, 50]})).unwrap()["id"].as_u64().unwrap();
        let f1 = s.execute("frame.create", &json!({"rect": [110, 0, 210, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [f0, f1]})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        s.execute("selection.set", &json!({"ids": [g]})).unwrap();
        s.execute("transform.move", &json!({"dx": 10, "dy": 0, "content": true, "copy": true})).unwrap();
        s.execute("transform.move", &json!({"dx": 15, "dy": 0})).unwrap();

        let g_frame_before = s.doc().unwrap().doc.item(ItemId(g)).unwrap().bounds();
        let g_gfx_before = s.doc().unwrap().doc.item(ItemId(g)).unwrap().graphic().unwrap().xf.translation().x;
        let f0_before = s.doc().unwrap().doc.item(ItemId(f0)).unwrap().bounds();

        s.execute("selection.set", &json!({"ids": [f0]})).unwrap();
        s.execute("transform.again", &json!({"ids": [g], "sequence": true})).unwrap();

        let d = &s.doc().unwrap().doc;
        assert!((d.item(ItemId(g)).unwrap().graphic().unwrap().xf.translation().x - (g_gfx_before + 10.0)).abs() < 1e-6);
        assert!((d.item(ItemId(g)).unwrap().bounds().x0 - (g_frame_before.x0 + 15.0)).abs() < 1e-6);
        assert_eq!(d.item(ItemId(f0)).unwrap().bounds(), f0_before);
    }

    #[test]
    fn wrapped_flex_move_reports_unchanged_index_sibling_that_moved_to_new_row() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [0, 0, 100, 50]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [110, 0, 310, 50]})).unwrap()["id"].as_u64().unwrap();
        let c = s.execute("frame.create", &json!({"rect": [320, 0, 440, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a, b, c]})).unwrap();
        let container = s.execute("flex.add", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("flex.set", &json!({"direction": "row", "wrap": true, "width": 250, "gapH": 10, "gapV": 10, "justify": "flexStart"})).unwrap();

        let c_before = s.doc().unwrap().doc.item(ItemId(c)).unwrap().bounds();
        let r = s.execute("transform.move", &json!({"ids": [a, c], "dx": 200, "dy": 0})).unwrap();
        assert_eq!(r, json!({"moved": 2, "ids": [a, c]}));
        let d = &s.doc().unwrap().doc;
        let order: Vec<u64> = d.item(ItemId(container)).unwrap().children().iter().map(|ch| ch.id.0).collect();
        assert_eq!(order, [b, a, c]);
        let c_after = d.item(ItemId(c)).unwrap().bounds();
        assert!((c_after.x0 - c_before.x0).abs() > 1e-6 && (c_after.y0 - c_before.y0).abs() > 1e-6);
    }

    #[test]
    fn failed_script_during_interaction_restores_provisional_transforms() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let free = s.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [free]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.preview("transform.move", json!({"ids": [free], "dx": 25, "dy": 0})).unwrap();

        assert!(s.execute("script.run", &json!({"text": "transform.move {\"dx\": 1, \"dy\": 0}\nno.such.command {}"})).is_err());
        s.commit_interaction().unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 35.0).abs() < 1e-6);

        s.execute("transform.again", &json!({"ids": [free]})).unwrap();
        assert!((s.doc().unwrap().doc.item(ItemId(free)).unwrap().bounds().x0 - 60.0).abs() < 1e-6);
    }

    #[test]
    fn mixed_content_move_keeps_graphic_edit_when_flex_frame_is_skipped() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        let gfx = s.execute("frame.create", &json!({"rect": [0, 0, 100, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "p.png", "frame": gfx})).unwrap();
        let empty = s.execute("frame.create", &json!({"rect": [110, 0, 210, 50]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [gfx, empty]})).unwrap();
        s.execute("flex.add", &json!({})).unwrap();
        s.execute("flex.set", &json!({"justify": "flexStart"})).unwrap();

        let gfx_frame_before = s.doc().unwrap().doc.item(ItemId(gfx)).unwrap().bounds();
        let empty_before = s.doc().unwrap().doc.item(ItemId(empty)).unwrap().bounds();
        let gfx_x_before = s.doc().unwrap().doc.item(ItemId(gfx)).unwrap().graphic().unwrap().xf.translation().x;

        let r = s.execute("transform.move", &json!({"ids": [gfx, empty], "dx": 12, "dy": 0, "content": true})).unwrap();
        assert_eq!(r, json!({"moved": 1, "ids": [gfx]}));
        let d = &s.doc().unwrap().doc;
        assert!((d.item(ItemId(gfx)).unwrap().graphic().unwrap().xf.translation().x - (gfx_x_before + 12.0)).abs() < 1e-6);
        assert_eq!(d.item(ItemId(gfx)).unwrap().bounds(), gfx_frame_before);
        assert_eq!(d.item(ItemId(empty)).unwrap().bounds(), empty_before);

        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("transform.move", &json!({"ids": [empty], "dx": 12, "dy": 0, "content": true})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    }
}

#[cfg(test)]
#[path = "object_levels_tests.rs"]
mod levels_tests;
