//! What a composed text frame paints and where, for [`BlankCheck`]: the marks `Exporter::frame_text`
//! draws, each as a box that holds it.

use super::blank::{inks, meets, within};
use super::*;
use designcraft_compose::{ComposedStory, FrameText, Line, PlacedCell, PlacedGlyph, StrokeSeg};

/// Whether `ft` paints in `shown` through `xf` (text space → the space of `shown`): paragraph
/// shading, borders and rules, column and footnote rules, underlines and strikethroughs, glyphs,
/// tables and footnotes. Its tables show only in `tables`, which the cell holding the frame clips.
/// Anchored objects are items, which this leaves to the caller.
pub(super) fn frame_marks(doc: &Document, cs: &ComposedStory, ft: &FrameText, xf: Affine, shown: &[Rect], tables: &[Rect]) -> bool {
    if shown.is_empty() {
        return false;
    }
    let on = |r: Rect| meets(xf.transform_rect_bbox(r), shown);
    let deco = |d: &designcraft_compose::Deco| !d.nonprinting && inks(&d.color) && on(d.path.as_ref().map_or(d.rect, |p| p.bounding_box()));
    let ruled = |under: bool| crate::text::text_rules(cs, ft, under).iter().any(|(rule, r)| inks(&rule.color) && on(*r));
    ft.decos.iter().any(deco)
        || ruled(true)
        || ruled(false)
        || ft.lines.iter().any(|line| line.glyphs.iter().filter_map(|g| glyph_box(cs, ft, line, g)).any(on))
        || ft.tables.iter().any(|t| {
            t.strokes.iter().any(|seg| edge_box(seg).is_some_and(|r| meets(xf.transform_rect_bbox(r), tables)))
                || t.cells.iter().any(|cell| cell_marks(doc, cell, xf, tables))
        })
        || ft.notes.iter().any(|note| {
            let at = xf * Affine::translate(note.origin.to_vec2());
            note.text.frames.first().is_some_and(|text| frame_marks(doc, &note.text, text, at, shown, shown))
        })
}

/// Whether a table cell paints its fill, a diagonal, its graphic or its text in `shown`.
fn cell_marks(doc: &Document, cell: &PlacedCell, xf: Affine, shown: &[Rect]) -> bool {
    let outline = xf.transform_rect_bbox(cell.rect);
    let filled = cell.fill.as_ref().is_some_and(|(swatch, _)| inks(swatch));
    // Diagonals are clipped to the cell.
    if (filled || cell.diagonals.iter().any(|seg| edge_box(seg).is_some())) && meets(outline, shown) {
        return true;
    }
    let contents = if cell.clip_contents { within(shown, outline) } else { shown.to_vec() };
    if let Some(g) = &cell.graphic {
        let placed = Affine::translate(cell.clip.origin().to_vec2()) * g.xf;
        let picture = placed.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
        // A placeholder draws the outline of its box.
        return meets(xf.transform_rect_bbox(picture.union(cell.clip.inflate(1.0, 1.0))), &contents);
    }
    let Some(text) = cell.text.frames.first() else { return false };
    // The tables nested in a cell show only inside it.
    frame_marks(doc, &cell.text, text, xf * cell.text_xf(), &contents, &within(&contents, outline))
}

/// The box around a cell edge or diagonal, a straight line whose caps, stripes or waves stay within
/// twice its weight; `None` when it paints nothing.
fn edge_box(seg: &StrokeSeg) -> Option<Rect> {
    let st = &seg.stroke;
    let pad = 2.0 * st.weight;
    (inks(&st.color) && st.weight > 0.0).then(|| Rect::from_points(seg.a, seg.b).inflate(pad, pad))
}

/// The box around glyph `g` as `Exporter::run` paints it, in text space; `None` when it leaves no
/// mark: a control character, a space, or text without fill and stroke.
fn glyph_box(cs: &ComposedStory, ft: &FrameText, line: &Line, g: &PlacedGlyph) -> Option<Rect> {
    let st = cs.styles.get(g.style as usize)?;
    let stroke = if inks(&st.stroke) && st.stroke_weight > 0.0 { st.stroke_weight } else { 0.0 };
    if !g.visible || g.sx <= 0.0 || g.sy <= 0.0 || (stroke == 0.0 && !inks(&st.fill)) {
        return None;
    }
    let db = designcraft_fonts::FontDb::global();
    // A missing glyph the font leaves empty prints as nothing.
    if g.gid == 0 && db.missing_box(&g.face).is_some() {
        return None;
    }
    let outline = db.outline(&g.face, g.gid);
    // In font units, y down.
    let ink = if !outline.elements().is_empty() {
        outline.bounding_box()
    } else if unseen(g.rendered_char) {
        return None;
    } else {
        // A glyph without an outline may be a picture (emoji): its advance by its em box, and an em around.
        let em = g.face.upem;
        Rect::new(0.0, -em, g.face.advance(g.gid).max(em), em).inflate(em, em)
    };
    let ink = (Affine::scale(g.sy) * ink.to_path(0.1)).bounding_box().inflate(stroke, stroke);
    let skew = if st.skew != 0.0 { Affine::new([1.0, 0.0, -st.skew.to_radians().tan(), 1.0, 0.0, 0.0]) } else { Affine::IDENTITY };
    let origin = Affine::translate((g.x, line.baseline + g.y)) * skew * Affine::scale_non_uniform(g.sx / g.sy, 1.0);
    let turn = if ft.vertical { g.vertical_xf(line.baseline) } else { None };
    let turned = turn.unwrap_or(Affine::IDENTITY) * st.shatai_xf(g, line.baseline).unwrap_or(Affine::IDENTITY);
    Some((turned * origin).transform_rect_bbox(ink))
}

/// Whether a character whose glyph has no outline is meant to show nothing: white space, a marker,
/// or an invisible format character.
fn unseen(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || designcraft_doc::is_story_marker(c)
        || matches!(c,
            '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{E0000}'..='\u{E0FFF}')
}
