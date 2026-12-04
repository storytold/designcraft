//! Frame grids as commands: Object › Frame Type, Object › Frame Grid Options and Edit › Apply Grid
//! Format (the interface shows them with CJK features only), and `frame.create {grid}`.
//!
//! The grid belongs to the story (see [`designcraft_doc::framegrid`]), so a command on one frame
//! of a thread acts on every frame of it, as in InDesign.

use designcraft_doc::cjk::CharacterAlignment;
use designcraft_doc::framegrid::{LineAlignment, MAX_GRID_COUNT};
use designcraft_doc::{Align, CharAttrs, Document, FrameGrid, GridAlign, Item, ItemId, Shape, StoryId};
use designcraft_geom::{Affine, Rect, shapes};
use serde_json::{Value, json};

use super::text::{Target, apply_char_attrs, format_targets};
use super::{CommandSpec, bad, cmd, has_doc, has_selection, has_text_or_frames, str_param, targets};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "object.frameType",
            "Frame Type",
            [],
            None,
            "{type: text|grid, ids?} — Object › Frame Type: the stories of the selected (or given) text frames become frame grids, with the document's frame grid (a story that is one keeps its grid), or text frames. The text keeps its format: Apply Grid Format sets it from the grid",
            has_selection,
            frame_type
        ),
        cmd!(
            "object.frameGridOptions",
            "Frame Grid Options…",
            [],
            None,
            "{size?, hScale?, vScale? (1 = 100 %), charAki?, lineAki?, font?: family|null, fontStyle?: string|null, lineAlignment?: leftOrTopAlign|centerAlign|rightOrBottomAlign|leftOrTopJustify|centerJustify|rightOrBottomJustify|fullJustify, gridAlignment?: none|baseline|emTop|emCenter|emBottom|icfTop|icfBottom, characterAlignment?: baseline|emTop|emCenter|emBottom|icfTop|icfBottom, chars?, lines? (whole cells: the named frames take that many characters per line and lines), columns? (1..40), gutter? (pt; each column keeps its characters per line), ids?} → {grids} — the grid of the selected (or given) frame grids' stories. Text in the grid's format follows the change; text set otherwise keeps its own",
            has_selection,
            frame_grid_options
        ),
        cmd!(
            query "object.frameGridInfo",
            "Frame Grid Info",
            [],
            None,
            "{ids?} → {grids: [{id, story, vertical, grid, chars?, lines?, columns?, gutter?, charPitch?, linePitch?, size?: [w, h]}]} — the frame grids among the selected (or given) frames; a rectangular frame has its cell counts, columns and the pitch of its characters and lines",
            has_doc,
            frame_grid_info
        ),
        cmd!(
            "type.applyGridFormat",
            "Apply Grid Format",
            [],
            Some("Cmd+Alt+E"),
            "{} — the selected text, or the stories of the selected frames, takes its frame grid's format: font, size and scales; the paragraphs its line alignment, grid alignment and character alignment, grid tracking and 100 % auto leading. Text outside a frame grid is left as it is",
            has_text_or_frames,
            apply_grid_format
        ),
    ]
}

/// The keys of a grid in command parameters (`FrameGrid`'s own names).
const GRID_KEYS: [&str; 10] =
    ["size", "hScale", "vScale", "charAki", "lineAki", "font", "fontStyle", "lineAlignment", "gridAlignment", "characterAlignment"];

/// `base` with the grid keys of `p`, validated and brought into range. `gridAlignment: "none"`
/// leaves the lines off the grid.
pub(crate) fn grid_with(base: &FrameGrid, p: &Value, id: &str) -> Result<FrameGrid> {
    let mut v = serde_json::to_value(base).map_err(|e| bad(id, e.to_string()))?;
    if let (Some(o), Some(m)) = (v.as_object_mut(), p.as_object()) {
        for k in GRID_KEYS {
            if let Some(x) = m.get(k) {
                let x = if k == "gridAlignment" && x.as_str() == Some("none") { Value::Null } else { x.clone() };
                o.insert(k.into(), x);
            }
        }
    }
    let g: FrameGrid = serde_json::from_value(v).map_err(|e| bad(id, e.to_string()))?;
    Ok(g.sanitized())
}

/// The grid `frame.create {grid}` asks for: `true` for the document's, an object for the
/// document's with those keys; `None` without the parameter (or `false`).
pub(crate) fn grid_param(s: &Session, p: &Value, id: &str) -> Result<Option<FrameGrid>> {
    let base = &s.doc()?.doc.settings.frame_grid;
    match p.get("grid") {
        None | Some(Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(base.sanitized())),
        Some(g @ Value::Object(_)) => grid_with(base, g, id).map(Some),
        Some(_) => Err(bad(id, "grid is true or a grid's settings")),
    }
}

/// A new frame grid `g` that names no font takes the CJK font a reader of `language` (default: the
/// interface's) sets text in, with its first style, when one is available: text typed in the grid
/// is then not set in the document's Latin font. No language (no interface, none asked for) leaves
/// the grid as it is.
pub(crate) fn default_font(s: &Session, g: &mut FrameGrid, language: Option<&str>) -> Result<()> {
    let language = language.unwrap_or(&s.interface_language);
    if g.font.is_some() || language.is_empty() {
        return Ok(());
    }
    let db = designcraft_fonts::FontDb::global().scoped(s.doc()?.doc.font_scope);
    if let Some(family) = db.cjk_text_family(language) {
        g.font_style = db.styles(&family).into_iter().next();
        g.font = Some(family);
    }
    Ok(())
}

/// The kinsoku set and the mojikumi set a new frame grid's paragraphs start with for a reader of
/// `language` (a BCP 47 tag; default: the interface's): those of the language's typesetting, so
/// punctuation closes up and a line is taken in, pushed out or hung by the paragraph's kinsoku
/// settings from the first character. A new Japanese InDesign document has both on its text
/// (observed black-box); ours has neither, and a frame grid without them leaves every bracket and
/// comma a full cell. Japanese for a language that is not CJK, as [`default_font`] tries Japanese
/// first; Korean has no mojikumi set. None without a language (CLI, MCP).
pub(crate) fn default_composition(s: &Session, language: Option<&str>) -> Option<(&'static str, &'static str)> {
    let language = language.unwrap_or(&s.interface_language);
    if language.is_empty() {
        return None;
    }
    Some(match language.split('-').next() {
        Some("ko") => ("KoreanKinsoku", ""),
        Some("zh") if language.starts_with("zh-Hant") => ("TraditionalChineseKinsoku", "TradChineseDefault"),
        Some("zh") => ("SimplifiedChineseKinsoku", "SimpChineseDefault"),
        _ => ("HardKinsoku", "LineEndAllOneHalfEmEnum"),
    })
}

/// [`default_composition`] on the paragraphs of `t`: each set where the paragraph has none, so a
/// paragraph style that names its own keeps them.
pub(crate) fn set_composition(d: &mut Document, t: &Target, (kinsoku, mojikumi): (&str, &str)) {
    let styles = d.styles.clone();
    let Some(st) = d.story_mut(t.story) else { return };
    st.format_paras(t.range.clone(), |pf| {
        let (has, _) = styles.resolve_para(pf);
        if has.kinsoku.is_none() {
            pf.para.kinsoku = designcraft_doc::cjk::Kinsoku::named(kinsoku).map(Some);
        }
        if has.mojikumi.is_empty() && !mojikumi.is_empty() {
            pf.para.mojikumi = Some(mojikumi.into());
        }
    });
}

/// The stories of the selected (or given) text frames, each once.
fn frame_stories(s: &Session, p: &Value) -> Result<Vec<(ItemId, StoryId)>> {
    let d = &s.doc()?.doc;
    let mut out: Vec<(ItemId, StoryId)> = Vec::new();
    for id in targets(s, p)? {
        if let Some(tf) = d.item(id).and_then(|i| i.text_frame())
            && !out.iter().any(|(_, sid)| *sid == tf.story)
        {
            out.push((id, tf.story));
        }
    }
    Ok(out)
}

/// The room a frame grid's cells take in rectangular text frame `it`, as the composer sets its text:
/// one column's length along the lines, the depth across them, the columns and their gutter, and
/// whether the text is vertical (lines down, rows leftwards). `None` for other frames, which keep
/// their shape.
fn cell_room(d: &Document, it: &Item) -> Option<(f64, f64, u32, f64, bool)> {
    let tf = it.text_frame().filter(|tf| it.shape == Shape::Rectangle && tf.options.path.is_none())?;
    let a = it.text_area();
    let vertical = d.frame_vertical(it);
    let (along, across) = if vertical { (a.height(), a.width()) } else { (a.width(), a.height()) };
    let columns = tf.options.columns.max(1);
    let gutter = if tf.options.gutter.is_finite() { tf.options.gutter.max(0.0) } else { 0.0 };
    let column = (along - f64::from(columns - 1) * gutter) / f64::from(columns);
    Some((column, across, columns, gutter, vertical))
}

/// Resize the frames of story `sid` to whole cells of grid `new`, as InDesign does: to what fits of
/// `old`'s cells (or of `new`'s, for a frame becoming a frame grid), rounded down, so changing the
/// grid keeps each frame's characters per line and lines. A horizontal frame keeps its top-left
/// corner, a vertical one its top-right, where its text starts.
pub(crate) fn fit_story_frames(d: &mut Document, sid: StoryId, old: Option<&FrameGrid>, new: &FrameGrid) {
    let frames = d.story(sid).map(|st| st.frames.clone()).unwrap_or_default();
    for id in frames {
        let Some((column, across, _, _, vertical)) = d.item(id).and_then(|it| cell_room(d, it)) else { continue };
        let (chars, lines) = old.unwrap_or(new).counts(column, across, vertical);
        set_cells(d, id, new, chars, lines);
    }
}

/// Rectangular frame `id` takes `chars` cells of `g` along each column's lines and `lines` rows,
/// keeping the corner its text starts at.
fn set_cells(d: &mut Document, id: ItemId, g: &FrameGrid, chars: u32, lines: u32) {
    let Some(it) = d.item(id) else { return };
    let Some((column, across, columns, gutter, vertical)) = cell_room(d, it) else { return };
    let (cells, rows) = g.extent(chars, lines, vertical);
    let along = f64::from(columns) * cells + f64::from(columns - 1) * gutter;
    let total = f64::from(columns) * column + f64::from(columns - 1) * gutter;
    let (grow_along, grow_across) = (along - total, rows - across);
    let (dw, dh) = if vertical { (grow_across, grow_along) } else { (grow_along, grow_across) };
    let r = it.inner_bounds();
    let to = if vertical { Rect::new(r.x0 - dw, r.y0, r.x1, r.y1 + dh) } else { Rect::new(r.x0, r.y0, r.x1 + dw, r.y1 + dh) };
    if [to.x0, to.y0, to.x1, to.y1].iter().all(|v| v.is_finite())
        && let Some(it) = d.item_mut(id)
    {
        it.path = shapes::rectangle(to);
    }
}

/// A resized frame grid takes whole cells, as InDesign's does (observed black-box): frame `id`,
/// whose box in its own space was `before`, takes along each axis the resize changed the cells
/// that hold its new size where it grew (rounded up), and what fits of them where it shrank
/// (rounded down). A side the resize left in place stays there, so the frame grows and shrinks
/// cell by cell under the handle being dragged; with neither side kept, the frame stays centred.
pub(crate) fn snap_resized(d: &mut Document, id: ItemId, before: Rect) {
    const SAME: f64 = 1e-6;
    let Some(it) = d.item(id) else { return };
    let grid = it.text_frame().and_then(|tf| d.story(tf.story)).and_then(|st| st.frame_grid.as_ref());
    let Some(g) = grid.map(FrameGrid::sanitized) else { return };
    let Some((column, across, columns, _, vertical)) = cell_room(d, it) else { return };
    let r = it.inner_bounds();
    let (wider, taller) = (r.width() > before.width() + SAME, r.height() > before.height() + SAME);
    let grew = if vertical { (taller, wider) } else { (wider, taller) };
    let (chars, lines) = g.resized_counts(column, across, vertical, grew);
    let (cells, rows) = g.extent(chars, lines, vertical);
    let (grow_along, grow_across) = (f64::from(columns) * (cells - column), rows - across);
    let (dw, dh) = if vertical { (grow_across, grow_along) } else { (grow_along, grow_across) };
    let axis = |b: (f64, f64), r: (f64, f64), grow: f64| {
        let (start, end) = ((r.0 - b.0).abs() <= SAME, (r.1 - b.1).abs() <= SAME);
        match (start, end) {
            (true, true) => r,
            (false, true) => (r.0 - grow, r.1),
            (true, false) => (r.0, r.1 + grow),
            (false, false) => (r.0 - grow / 2.0, r.1 + grow / 2.0),
        }
    };
    let (x, y) = (axis((before.x0, before.x1), (r.x0, r.x1), dw), axis((before.y0, before.y1), (r.y0, r.y1), dh));
    let to = Rect::new(x.0, y.0, x.1, y.1);
    if [to.x0, to.y0, to.x1, to.y1].iter().all(|v| v.is_finite())
        && to.width() > 0.0
        && to.height() > 0.0
        && r.width() > 0.0
        && r.height() > 0.0
        && let Some(it) = d.item_mut(id)
    {
        let m = Affine::translate((to.x0, to.y0))
            * Affine::scale_non_uniform(to.width() / r.width(), to.height() / r.height())
            * Affine::translate((-r.x0, -r.y0));
        super::object::bake(it, m);
    }
}

/// The text of story `sid` that is in grid `old`'s format follows it to `new`'s: a character whose
/// size, scale, font or character alignment is the old grid's takes the new grid's, and a paragraph
/// whose alignment or grid alignment is the old grid's takes the new one's. Text set otherwise (a
/// heading at its own size, a centred paragraph) keeps what it has.
fn follow_grid(d: &mut Document, sid: StoryId, old: &FrameGrid, new: &FrameGrid) {
    let (from, to) = (grid_char_format(old), grid_char_format(new));
    if from == to && old.line_alignment == new.line_alignment && old.grid_alignment == new.grid_alignment {
        return;
    }
    let Some(st) = d.story_mut(sid) else { return };
    let chars = |o: &mut CharAttrs| {
        if o.size == from.size {
            o.size = to.size;
        }
        if o.h_scale == from.h_scale {
            o.h_scale = to.h_scale;
        }
        if o.v_scale == from.v_scale {
            o.v_scale = to.v_scale;
        }
        if o.character_alignment == from.character_alignment {
            o.character_alignment = to.character_alignment;
        }
        if o.font_family == from.font_family {
            o.font_family.clone_from(&to.font_family);
        }
        if o.font_style == from.font_style {
            o.font_style.clone_from(&to.font_style);
        }
    };
    let all = 0..st.text.len();
    if st.is_empty() {
        // An empty story: its one (empty) run is the format typing takes.
        if let Some(run) = st.chars.first_mut() {
            chars(&mut run.format.over);
        }
    } else {
        st.format_chars(all.clone(), |f| chars(&mut f.over));
    }
    let aligned = |g: &FrameGrid| {
        (
            Some(if g.grid_alignment.is_some() { GridAlign::AllLines } else { GridAlign::None }),
            Some(g.grid_alignment.unwrap_or(CharacterAlignment::Baseline)),
        )
    };
    st.format_paras(all, |pf| {
        let a = &mut pf.para;
        if a.align == Some(paragraph_align(old.line_alignment)) {
            a.align = Some(paragraph_align(new.line_alignment));
        }
        if (a.grid_align, a.grid_reference) == aligned(old) {
            (a.grid_align, a.grid_reference) = aligned(new);
        }
    });
    st.rev = st.rev.wrapping_add(1);
}

fn set_grid(d: &mut Document, sid: StoryId, grid: Option<FrameGrid>) {
    if let Some(st) = d.story_mut(sid)
        && st.frame_grid != grid
    {
        st.frame_grid = grid;
        st.rev = st.rev.wrapping_add(1);
    }
}

fn frame_type(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.frameType";
    let grid = match str_param(p, "type") {
        Some("grid") => true,
        Some("text") => false,
        _ => return Err(bad(ID, "type is text or grid")),
    };
    let stories = frame_stories(s, p)?;
    if stories.is_empty() {
        return Err(bad(ID, "no text frame selected"));
    }
    let base = s.doc()?.doc.settings.frame_grid.sanitized();
    s.edit(move |d, _| {
        for (_, sid) in &stories {
            let keep = d.story(*sid).and_then(|st| st.frame_grid.clone());
            // A frame becoming a frame grid fits to whole cells of it.
            if grid && keep.is_none() {
                fit_story_frames(d, *sid, None, &base);
            }
            set_grid(d, *sid, grid.then(|| keep.unwrap_or_else(|| base.clone())));
        }
        Ok(json!({"stories": stories.iter().map(|(_, sid)| sid.0).collect::<Vec<_>>()}))
    })
}

fn frame_grid_options(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.frameGridOptions";
    let d = &s.doc()?.doc;
    // Characters per line and lines, for the frames the command names (not the rest of their threads).
    let count = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64().filter(|n| n.fract() == 0.0 && (1.0..=f64::from(MAX_GRID_COUNT)).contains(n)) {
            Some(n) => Ok(Some(n as u32)),
            None => Err(bad(ID, format!("{k} is a whole number from 1 to {MAX_GRID_COUNT}"))),
        },
    };
    let (chars, lines) = (count("chars")?, count("lines")?);
    let columns = match p.get("columns") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64().filter(|n| n.fract() == 0.0 && (1.0..=40.0).contains(n)) {
            Some(n) => Some(n as u32),
            None => return Err(bad(ID, "columns is a whole number from 1 to 40")),
        },
    };
    let gutter = match p.get("gutter") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64().filter(|n| (0.0..=15552.0).contains(n)) {
            Some(n) => Some(n),
            None => return Err(bad(ID, "gutter is 0 to 15552 pt")),
        },
    };
    let sized = if chars.is_some() || lines.is_some() || columns.is_some() || gutter.is_some() { targets(s, p)? } else { Vec::new() };
    let mut grids = Vec::new();
    for (id, sid) in frame_stories(s, p)? {
        if let Some(g) = d.story(sid).and_then(|st| st.frame_grid.as_ref()) {
            grids.push((id, sid, g.clone(), grid_with(g, p, ID)?));
        }
    }
    if grids.is_empty() {
        return Err(bad(ID, "no frame grid selected"));
    }
    s.edit(move |d, _| {
        let out: Vec<Value> = grids.iter().map(|(id, sid, _, g)| json!({"id": id.0, "story": sid.0, "grid": g})).collect();
        for (_, sid, old, g) in grids {
            // The frames keep their characters per line and lines in the new cells.
            fit_story_frames(d, sid, Some(&old), &g);
            for id in &sized {
                let Some(it) = d.item(*id).filter(|it| it.text_frame().is_some_and(|tf| tf.story == sid)) else { continue };
                let Some((column, across, _, _, vertical)) = cell_room(d, it) else { continue };
                let (now_chars, now_lines) = g.counts(column, across, vertical);
                // New columns keep each column's characters per line: the frame takes the columns' and gutters' width.
                if let Some(tf) = d.item_mut(*id).and_then(Item::text_frame_mut) {
                    tf.options.columns = columns.unwrap_or(tf.options.columns);
                    tf.options.gutter = gutter.unwrap_or(tf.options.gutter);
                }
                set_cells(d, *id, &g, chars.unwrap_or(now_chars), lines.unwrap_or(now_lines));
            }
            follow_grid(d, sid, &old, &g);
            set_grid(d, sid, Some(g));
        }
        Ok(json!({ "grids": out }))
    })
}

fn frame_grid_info(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let mut grids = Vec::new();
    for id in targets(s, p)? {
        let Some(it) = d.item(id) else { continue };
        let Some(tf) = it.text_frame() else { continue };
        if let Some(g) = d.story(tf.story).and_then(|st| st.frame_grid.as_ref()) {
            let vertical = d.frame_vertical(it);
            let mut info = json!({"id": id.0, "story": tf.story.0, "vertical": vertical, "grid": g});
            // A rectangular frame's cells: the counts, the columns, and the pitch along and across the lines.
            if let Some((column, across, columns, gutter, _)) = cell_room(d, it) {
                let g = g.sanitized();
                let (chars, lines) = g.counts(column, across, vertical);
                let b = it.inner_bounds();
                info["chars"] = json!(chars);
                info["lines"] = json!(lines);
                info["columns"] = json!(columns);
                info["gutter"] = json!(gutter);
                info["charPitch"] = json!(g.cell(vertical).0 + g.char_aki);
                info["linePitch"] = json!(g.row_pitch(vertical));
                info["size"] = json!([b.width(), b.height()]);
            }
            grids.push(info);
        }
    }
    Ok(json!({ "grids": grids }))
}

/// The paragraph alignment a grid's line alignment becomes.
fn paragraph_align(l: LineAlignment) -> Align {
    match l {
        LineAlignment::LeftOrTopAlign => Align::Left,
        LineAlignment::CenterAlign => Align::Center,
        LineAlignment::RightOrBottomAlign => Align::Right,
        LineAlignment::LeftOrTopJustify => Align::LeftJustified,
        LineAlignment::CenterJustify => Align::CenterJustified,
        LineAlignment::RightOrBottomJustify => Align::RightJustified,
        LineAlignment::FullJustify => Align::FullyJustified,
    }
}

/// The character format Apply Grid Format gives text in grid `g` (InDesign, observed black-box):
/// the grid's font (when it names one), size, scales and character alignment.
pub(crate) fn grid_char_format(g: &FrameGrid) -> CharAttrs {
    CharAttrs {
        font_family: g.font.clone(),
        font_style: g.font_style.clone(),
        size: Some(g.size),
        h_scale: Some(g.h_scale),
        v_scale: Some(g.v_scale),
        character_alignment: Some(g.character_alignment),
        ..Default::default()
    }
}

/// The grid format of `g` on the text of `t`: the characters take [`grid_char_format`], the
/// paragraphs the grid's line alignment, its grid alignment on every line (the lines sit on the
/// rows), grid tracking and a leading of the character size.
pub(crate) fn set_grid_format(d: &mut Document, t: &Target, g: &FrameGrid) {
    apply_char_attrs(d, std::slice::from_ref(t), &grid_char_format(g), &[]);
    let Some(st) = d.story_mut(t.story) else { return };
    st.format_paras(t.range.clone(), |pf| {
        let a = &mut pf.para;
        a.align = Some(paragraph_align(g.line_alignment));
        a.grid_align = Some(if g.grid_alignment.is_some() { GridAlign::AllLines } else { GridAlign::None });
        a.grid_reference = Some(g.grid_alignment.unwrap_or(CharacterAlignment::Baseline));
        a.cjk_grid_tracking = Some(true);
        a.auto_leading = Some(1.0);
    });
}

fn apply_grid_format(s: &mut Session, _p: &Value) -> Result<Value> {
    const ID: &str = "type.applyGridFormat";
    let d = &s.doc()?.doc;
    let targets: Vec<(Target, FrameGrid)> = format_targets(s)
        .into_iter()
        .filter(|t| t.cell.is_none())
        .filter_map(|t| d.story(t.story).and_then(|st| st.frame_grid.as_ref()).map(|g| (t, g.sanitized())))
        .collect();
    if targets.is_empty() {
        return Err(bad(ID, "no text in a frame grid selected"));
    }
    s.edit(move |d, _| {
        for (t, g) in &targets {
            set_grid_format(d, t, g);
        }
        Ok(json!({"stories": targets.iter().map(|(t, _)| t.story.0).collect::<Vec<_>>()}))
    })
}

#[cfg(test)]
#[path = "frame_grid_tests.rs"]
mod tests;
