//! Separator candidates and bounded composed-glyph AABBs; these are not pixel measurements.

use designcraft_doc::{Arrowhead, Content, Item, Shape as ItemShape, StrokeAlign};
use designcraft_geom::{Affine, Rect, Shape};
use serde::Serialize;

use super::finite;

#[derive(Clone, Serialize)]
pub(super) struct Separator {
    pub orientation: &'static str,
    pub centerline_pt: [[f64; 2]; 2],
    pub paint_bounds_pt: [f64; 4],
    pub thickness_pt: f64,
    pub source: &'static str,
    pub status: &'static str,
    pub edge: Option<&'static str>,
}

impl Separator {
    pub fn translate(&mut self, x: f64) {
        for point in &mut self.centerline_pt {
            point[0] -= x;
        }
        self.paint_bounds_pt[0] -= x;
        self.paint_bounds_pt[2] -= x;
    }
}

#[derive(Clone, Serialize)]
pub(super) struct GraphicDisplay {
    pub source_asset_pixels: Option<[u32; 2]>,
    pub source_asset_pixel_provenance: &'static str,
    pub pdf_embedded_pixels: Option<[u32; 2]>,
    pub frame_bounds_pt: [f64; 4],
    pub drawn_polygon_pt: Vec<[f64; 2]>,
    pub drawn_bounds_pt: [f64; 4],
    pub visible_polygon_pt: Option<Vec<[f64; 2]>>,
    pub visible_bounds_pt: Option<[f64; 4]>,
    pub status: &'static str,
    pub reason: &'static str,
}

impl GraphicDisplay {
    pub fn translate(&mut self, x: f64) {
        for r in [&mut self.frame_bounds_pt, &mut self.drawn_bounds_pt] {
            r[0] -= x;
            r[2] -= x;
        }
        if let Some(r) = &mut self.visible_bounds_pt {
            r[0] -= x;
            r[2] -= x;
        }
        for p in self.drawn_polygon_pt.iter_mut().chain(self.visible_polygon_pt.iter_mut().flatten()) {
            p[0] -= x;
        }
    }
}

pub(super) fn graphic_display(doc: &designcraft_doc::Document, item: &Item, xf: Affine, grouped: bool) -> Result<Option<GraphicDisplay>, String> {
    let Some(g) = item.graphic() else { return Ok(None) };
    finite(&[g.size.0, g.size.1])?;
    let image_xf = xf * g.xf;
    finite(&image_xf.as_coeffs())?;
    let quad: Vec<[f64; 2]> = [(0.0, 0.0), (g.size.0, 0.0), (g.size.0, g.size.1), (0.0, g.size.1)]
        .into_iter()
        .map(|(x, y)| {
            let p = image_xf * designcraft_geom::Point::new(x, y);
            [p.x, p.y]
        })
        .collect();
    for p in &quad {
        finite(p)?;
    }
    let frame = xf.transform_rect_bbox(item.inner_bounds());
    let drawn = image_xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1));
    let [a, b, c, d, _, _] = xf.as_coeffs();
    let axis = (b.abs() < 1e-9 && c.abs() < 1e-9) || (a.abs() < 1e-9 && d.abs() < 1e-9);
    let supported = !grouped
        && axis
        && item.shape == ItemShape::Rectangle
        && rectangular_path(item)
        && item.corners.is_none()
        && g.clip.is_none()
        && item.opacity == 1.0
        && g.size.0 > 0.0
        && g.size.1 > 0.0;
    let visible = if supported { Some(clip_to_rect(quad.clone(), frame)?) } else { None };
    let visible_bounds = visible.as_ref().filter(|p| !p.is_empty()).map(|points| {
        [
            points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min),
            points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min),
            points.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max),
            points.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max),
        ]
    });
    Ok(Some(GraphicDisplay {
        source_asset_pixels: doc.assets.get(&g.asset).and_then(|a| a.pixels).map(|(w, h)| [w, h]),
        source_asset_pixel_provenance: "imported asset metadata; not a PDF image or decoded-file verification",
        pdf_embedded_pixels: None,
        frame_bounds_pt: [frame.x0, frame.y0, frame.x1, frame.y1],
        drawn_polygon_pt: quad,
        drawn_bounds_pt: [drawn.x0, drawn.y0, drawn.x1, drawn.y1],
        visible_polygon_pt: visible,
        visible_bounds_pt: visible_bounds,
        status: if !supported {
            "unmeasured"
        } else if visible_bounds.is_none() {
            "clipped_out"
        } else {
            "measured_rectangular_frame_clip"
        },
        reason: if supported {
            "geometric display footprint; alpha/ink occupancy and asset availability require rendering"
        } else {
            "grouped, rotated/nonrectangular frame, custom image clip, opacity or invalid natural size"
        },
    }))
}

fn clip_to_rect(mut points: Vec<[f64; 2]>, rect: Rect) -> Result<Vec<[f64; 2]>, String> {
    for (axis, limit, less) in [(0, rect.x0, false), (0, rect.x1, true), (1, rect.y0, false), (1, rect.y1, true)] {
        let Some(mut previous) = points.last().copied() else { break };
        let inside = |p: [f64; 2]| if less { p[axis] <= limit } else { p[axis] >= limit };
        let mut out = Vec::new();
        for current in points {
            if inside(current) != inside(previous) {
                let t = (limit - previous[axis]) / (current[axis] - previous[axis]);
                let p = [previous[0] + t * (current[0] - previous[0]), previous[1] + t * (current[1] - previous[1])];
                finite(&p)?;
                out.push(p);
            }
            if inside(current) {
                out.push(current);
            }
            if out.len() > 32 {
                return Err("analysis: clipped image polygon limit exceeded".into());
            }
            previous = current;
        }
        points = out;
    }
    if let Some(first) = points.first() {
        let r = points.iter().fold(Rect::new(first[0], first[1], first[0], first[1]), |r, p| r.union_pt((p[0], p[1])));
        if r.area() <= 0.0 {
            points.clear();
        }
    }
    Ok(points)
}

fn rectangular_path(item: &Item) -> bool {
    let [path] = item.path.subpaths.as_slice() else { return false };
    if !path.closed || path.anchors.len() != 4 {
        return false;
    }
    let r = item.inner_bounds();
    let corners = path.anchors.iter().enumerate().all(|(i, a)| {
        a.h_in == a.p
            && a.h_out == a.p
            && ((a.p.x - r.x0).abs() < 1e-6 || (a.p.x - r.x1).abs() < 1e-6)
            && ((a.p.y - r.y0).abs() < 1e-6 || (a.p.y - r.y1).abs() < 1e-6)
            && path.anchors.iter().enumerate().all(|(j, b)| i == j || a.p != b.p)
    });
    corners && path.anchors.iter().zip(path.anchors.iter().cycle().skip(1)).take(4).all(|(a, b)| a.p.x == b.p.x || a.p.y == b.p.y)
}

pub(super) fn separator(item: &Item, xf: Affine) -> Result<Option<Separator>, String> {
    if !matches!(item.content, Content::Unassigned) || item.opacity <= 0.0 {
        return Ok(None);
    }
    finite(&[item.stroke.weight, f64::from(item.opacity)])?;
    let raw = xf.transform_rect_bbox(item.inner_bounds());
    let (w, h) = (raw.width(), raw.height());
    let straight = if let [path] = item.path.subpaths.as_slice() {
        if path.closed || path.anchors.len() != 2 || item.stroke.is_none() {
            false
        } else {
            let points = path.anchors.iter().flat_map(|a| [a.p, a.h_in, a.h_out]).map(|p| xf * p).collect::<Vec<_>>();
            for p in &points {
                finite(&[p.x, p.y])?;
            }
            // The source bounds include controls; a bowed curve is not an axis-aligned rule.
            let endpoints = [xf * path.anchors[0].p, xf * path.anchors[1].p];
            let line = Rect::from_points(endpoints[0], endpoints[1]);
            points.iter().all(|p| p.x >= line.x0 - 0.01 && p.x <= line.x1 + 0.01 && p.y >= line.y0 - 0.01 && p.y <= line.y1 + 0.01)
                && ((w >= 12.0 && h <= 0.05) || (h >= 12.0 && w <= 0.05))
        }
    } else {
        false
    };
    let [a, b, c, d, _, _] = xf.as_coeffs();
    let axis_aligned = (b.abs() <= 1e-9 && c.abs() <= 1e-9) || (a.abs() <= 1e-9 && d.abs() <= 1e-9);
    let thin_rectangle = item.shape == ItemShape::Rectangle
        && rectangular_path(item)
        && (!item.fill.is_none() || !item.stroke.is_none())
        && item.corners.is_none()
        && axis_aligned
        && w.min(h) > 0.0
        && w.min(h) <= 3.0
        && w.max(h) >= 12.0
        && w.max(h) >= w.min(h) * 10.0;
    if (!straight && !thin_rectangle) || item.stroke.start != Arrowhead::None || item.stroke.end != Arrowhead::None {
        return Ok(None);
    }
    let pad = if item.stroke.is_none() {
        0.0
    } else if straight {
        item.stroke.weight / 2.0
    } else {
        match item.stroke.align {
            StrokeAlign::Center => item.stroke.weight / 2.0,
            StrokeAlign::Outside => item.stroke.weight,
            StrokeAlign::Inside => 0.0,
        }
    };
    let painted = xf.transform_rect_bbox(item.inner_bounds().inflate(pad, pad));
    let paint_bounds_pt = [painted.x0, painted.y0, painted.x1, painted.y1];
    finite(&paint_bounds_pt)?;
    let horizontal = w >= h;
    let centerline_pt = if horizontal {
        [[raw.x0, (raw.y0 + raw.y1) / 2.0], [raw.x1, (raw.y0 + raw.y1) / 2.0]]
    } else {
        [[(raw.x0 + raw.x1) / 2.0, raw.y0], [(raw.x0 + raw.x1) / 2.0, raw.y1]]
    };
    Ok(Some(Separator {
        orientation: if horizontal { "horizontal" } else { "vertical" },
        centerline_pt,
        paint_bounds_pt,
        thickness_pt: if horizontal { painted.height() } else { painted.width() },
        source: if straight {
            "straight_stroked_path"
        } else if !item.fill.is_none() {
            "thin_filled_rectangle"
        } else {
            "thin_stroked_rectangle"
        },
        status: "separator_candidate",
        edge: None,
    }))
}

pub(super) fn border_edges(item: &Item, xf: Affine) -> Result<Vec<Separator>, String> {
    if item.shape != ItemShape::Rectangle || !rectangular_path(item) || item.stroke.is_none() || !item.corners.is_none() || item.opacity <= 0.0 {
        return Ok(Vec::new());
    }
    let [a, b, c, d, _, _] = xf.as_coeffs();
    if !((b.abs() <= 1e-9 && c.abs() <= 1e-9) || (a.abs() <= 1e-9 && d.abs() <= 1e-9)) {
        return Ok(Vec::new());
    }
    finite(&[item.stroke.weight])?;
    let r = xf.transform_rect_bbox(item.inner_bounds());
    if r.width().min(r.height()) <= 3.0 {
        return Ok(Vec::new());
    }
    let (wx, wy) = (item.stroke.weight * (a.abs() + c.abs()), item.stroke.weight * (b.abs() + d.abs()));
    let (outside, inside) = match item.stroke.align {
        StrokeAlign::Center => (0.5, 0.5),
        StrokeAlign::Outside => (1.0, 0.0),
        StrokeAlign::Inside => (0.0, 1.0),
    };
    let mut result = Vec::new();
    for (edge, horizontal, points, paint) in [
        ("top", true, [[r.x0, r.y0], [r.x1, r.y0]], [r.x0, r.y0 - wy * outside, r.x1, r.y0 + wy * inside]),
        ("bottom", true, [[r.x0, r.y1], [r.x1, r.y1]], [r.x0, r.y1 - wy * inside, r.x1, r.y1 + wy * outside]),
        ("left", false, [[r.x0, r.y0], [r.x0, r.y1]], [r.x0 - wx * outside, r.y0, r.x0 + wx * inside, r.y1]),
        ("right", false, [[r.x1, r.y0], [r.x1, r.y1]], [r.x1 - wx * inside, r.y0, r.x1 + wx * outside, r.y1]),
    ] {
        finite(&paint)?;
        result.push(Separator {
            orientation: if horizontal { "horizontal" } else { "vertical" },
            centerline_pt: points,
            paint_bounds_pt: paint,
            thickness_pt: if horizontal { wy } else { wx },
            source: "rectangular_frame_border",
            status: "border_candidate",
            edge: Some(edge),
        });
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct InkBudget {
    glyphs: usize,
    elements: usize,
    boxes: usize,
}

pub(super) fn ink_boxes(
    cs: &designcraft_compose::ComposedStory,
    frame: &designcraft_compose::FrameText,
    budget: &mut InkBudget,
) -> Result<(Vec<[f64; 4]>, bool), String> {
    let mut boxes = Vec::new();
    let mut complete = frame.tables.is_empty();
    let db = designcraft_fonts::FontDb::global();
    for line in &frame.lines {
        for glyph in &line.glyphs {
            if budget.glyphs >= 200_000 || budget.boxes >= 100_000 || budget.elements >= 2_000_000 {
                return Ok((boxes, false));
            }
            budget.glyphs += 1;
            if !glyph.visible {
                continue;
            }
            let style = cs.styles.get(glyph.style as usize).ok_or("analysis: invalid composed style")?;
            complete &= style.ruby.is_none() && style.kenten_mark.is_none();
            if style.fill == designcraft_color::swatch::NONE && style.stroke == designcraft_color::swatch::NONE {
                continue;
            }
            finite(&[glyph.x, glyph.y, glyph.sx, glyph.sy, line.baseline, style.skew, style.stroke_weight])?;
            let outline = db.outline(&glyph.face, glyph.gid);
            budget.elements = budget.elements.checked_add(outline.elements().len()).ok_or("analysis: glyph outline budget overflow")?;
            if budget.elements > 2_000_000 {
                return Ok((boxes, false));
            }
            if outline.elements().is_empty() {
                continue;
            }
            let skew = Affine::new([1.0, 0.0, -style.skew.to_radians().tan(), 1.0, 0.0, 0.0]);
            let mut xf = Affine::translate((glyph.x, line.baseline + glyph.y)) * skew * Affine::scale_non_uniform(glyph.sx, glyph.sy);
            if let Some(shatai) = style.shatai_xf(glyph, line.baseline) {
                xf = shatai * xf;
            }
            if frame.vertical
                && let Some(turn) = glyph.vertical_xf(line.baseline)
            {
                xf = turn * xf;
            }
            finite(&xf.as_coeffs())?;
            let stroke = if style.stroke == designcraft_color::swatch::NONE { 0.0 } else { style.stroke_weight.max(0.0) };
            let rect = xf.transform_rect_bbox(outline.bounding_box()).inflate(stroke, stroke);
            let bounds = [rect.x0, rect.y0, rect.x1, rect.y1];
            finite(&bounds)?;
            boxes.push(bounds);
            budget.boxes += 1;
        }
    }
    Ok((boxes, complete))
}
