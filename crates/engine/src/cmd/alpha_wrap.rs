//! Text Wrap › Contour › Alpha Channel, Detect Edges and Image Path: the outline of a placed
//! raster's visible pixels, of its pixels darker than its light background, or a path saved in it.
//!
//! The outline is read once per image, kind and threshold, in the image's pixel space, and kept on
//! the document ([`designcraft_doc::AlphaOutline`]). Composition maps it through the graphic's
//! current transform, so it follows the image when it is moved, scaled or refitted.
use std::collections::BTreeSet;
use std::sync::Arc;

use designcraft_doc::{AlphaOutline, AssetData, AssetId, Document, Item, OutlineKind, PathFallback};
use designcraft_geom::{BezPath, PathData, Point};

/// Images larger than this many pixels aren't traced (their contour follows the frame).
const MAX_PIXELS: u64 = 40_000_000;
/// The finest grid an outline is traced on; coarser grids when the outline would be too long.
const MAX_GRID: u32 = 256;
/// Boundary edges an outline may have.
const MAX_EDGES: usize = 1 << 16;
/// The area (square pixels) below which a saved path's closed subpath encloses nothing to wrap.
const MIN_PATH_AREA: f64 = 1e-6;

/// Trace the outlines new Alpha Channel, Detect Edges and Image Path contours need and drop the
/// ones nothing uses. Cheap when nothing changed: tracing happens only for an image, kind and
/// threshold not seen before.
pub(crate) fn sync(doc: &mut Document) {
    if doc.assets.is_empty() && doc.alpha_outlines.is_empty() {
        return;
    }
    let wanted = wanted(doc);
    if wanted.is_empty() && doc.alpha_outlines.is_empty() {
        return;
    }
    // An outline traced from data the asset no longer has (relinked or updated) is traced again,
    // and so is one of an image's edges traced under other colour settings.
    let assets = &doc.assets;
    let colour = designcraft_color::cms::generation();
    doc.alpha_outlines.retain(|o| {
        wanted.contains(&(o.asset, o.kind.clone(), o.threshold))
            && assets.get(&o.asset).is_some_and(|a| o.traced_from(&a.data))
            && (o.kind != OutlineKind::Edges || o.colour == colour)
    });
    let traced: BTreeSet<(AssetId, &OutlineKind, u8)> = doc.alpha_outlines.iter().map(|o| (o.asset, &o.kind, o.threshold)).collect();
    let mut new = Vec::new();
    for (asset, kind, threshold) in wanted {
        if traced.contains(&(asset, &kind, threshold)) {
            continue;
        }
        let key = Key { asset, kind, threshold };
        let Some(a) = doc.assets.get(&asset).filter(|a| a.is_raster()) else { continue };
        // An image with no outline (unreadable, too large) is remembered as an empty
        // one, so later edits don't decode it again; the contour is then the frame's.
        // A linked image's original is not read here (a document opens without reading its
        // links): its preview is traced, scaled to the original's size; with no preview, the
        // image has no outline yet and is traced once its bytes are resident.
        // A preview has no saved paths: an Image Path waits for the original.
        let o = if a.data.is_linked() && a.data.resident().is_none() {
            if matches!(key.kind, OutlineKind::Path(_)) {
                continue;
            }
            let Some(proxy) = a.proxy.as_ref().and_then(|p| Some((p.data.load().ok()?, a.pixels?))) else { continue };
            trace_bytes(&proxy.0, a.data.key(), Some(proxy.1), &key).unwrap_or_else(|| no_outline(a.data.key(), &key))
        } else {
            trace(&a.data, &key).unwrap_or_else(|| no_outline(a.data.key(), &key))
        };
        new.push(Arc::new(o));
    }
    // `Document::alpha_outline` finds an outline by binary search.
    if !new.is_empty() {
        doc.alpha_outlines.extend(new);
        doc.alpha_outlines.sort_by(|a, b| (a.asset, &a.kind, a.threshold).cmp(&(b.asset, &b.kind, b.threshold)));
    }
}

/// The outlines the document's contour wraps follow: image, kind and threshold.
fn wanted(doc: &Document) -> BTreeSet<(AssetId, OutlineKind, u8)> {
    let mut wanted: BTreeSet<(AssetId, OutlineKind, u8)> = BTreeSet::new();
    // Every frame, in groups and Paste Into containers too, with the wrap set on the frame or on
    // its placed graphic (Direct Selection sets the graphic's).
    let mut want = |it: &Item| {
        let Some(g) = it.graphic() else { return };
        for w in [&it.wrap, &g.wrap] {
            if let Some((kind, threshold)) = w.traced() {
                wanted.insert((g.asset, kind, threshold));
            }
        }
    };
    for sp in doc.spreads.iter().chain(doc.parents.iter()) {
        sp.items.for_each_with_flag(designcraft_doc::ItemFlags::ALPHA_WRAP, |top| {
            top.walk(&mut want);
        });
    }
    // Objects anchored in text wrap the lines after their anchor; anchored_items lists their
    // children too.
    if doc.has_anchored_items() {
        for (_, it) in doc.anchored_items() {
            want(it);
        }
    }
    wanted
}

/// Whether [`sync`] would read an outline it couldn't before: a linked image a wrap needs, with
/// no outline yet, whose bytes have since been loaded (for drawing it).
pub(crate) fn pending(doc: &Document) -> bool {
    if doc.assets.is_empty() {
        return false;
    }
    wanted(doc).iter().any(|(asset, kind, threshold)| {
        doc.alpha_outline(*asset, kind, *threshold).is_none()
            && doc.assets.get(asset).is_some_and(|a| a.is_raster() && a.data.is_linked() && a.data.resident().is_some())
    })
}

/// What an outline is traced for: the image, what the outline follows, and the threshold.
#[derive(Clone)]
pub(crate) struct Key {
    pub asset: AssetId,
    pub kind: OutlineKind,
    pub threshold: u8,
}

/// The empty outline standing for an image `trace` found none in: zero-size, which composition
/// takes as no outline, and dropped like a traced one when the asset's data changes.
fn no_outline(source: designcraft_doc::SourceKey, key: &Key) -> AlphaOutline {
    AlphaOutline {
        asset: key.asset,
        kind: key.kind.clone(),
        threshold: key.threshold,
        colour: if key.kind == OutlineKind::Edges { designcraft_color::cms::generation() } else { 0 },
        paths: Vec::new(),
        clipping: None,
        fallback: None,
        width: 0,
        height: 0,
        outer: Default::default(),
        holes: Default::default(),
        source,
        serial: AlphaOutline::next_serial(),
    }
}

/// The outline of the pixels of `data` more opaque than the threshold (an image with no
/// transparency gives its rectangle), of those darker than 255 minus the threshold over white
/// (Edges), or the saved path the key names (Path). None for an image that can't be read or is
/// too large to trace.
pub(crate) fn trace(data: &AssetData, key: &Key) -> Option<AlphaOutline> {
    let bytes = data.load();
    if let OutlineKind::Path(name) = &key.kind {
        return Some(match bytes {
            Ok(b) => path_outline(&b, data.key(), key, name),
            Err(e) => AlphaOutline { fallback: Some(PathFallback::Unreadable(e.to_string())), ..no_outline(data.key(), key) },
        });
    }
    trace_bytes(&bytes.ok()?, data.key(), None, key)
}

/// The outline of the path saved in `bytes` under `name` (empty: the clipping path, else the
/// first path), in pixels. When there is none to follow, the empty outline that says why.
fn path_outline(bytes: &[u8], source: designcraft_doc::SourceKey, key: &Key, name: &str) -> AlphaOutline {
    let mut o = no_outline(source, key);
    let (paths, clipping) = match designcraft_images::saved_paths(bytes) {
        Ok(p) => p,
        Err(e) => {
            o.fallback = Some(PathFallback::Unreadable(e));
            return o;
        }
    };
    o.paths = paths.iter().map(|p| p.name.clone()).collect();
    o.clipping = clipping;
    let chosen = if name.is_empty() { clipping.or(Some(0)) } else { paths.iter().position(|p| p.name == name) };
    let Some(path) = chosen.and_then(|i| paths.get(i)) else {
        o.fallback = Some(if paths.is_empty() { PathFallback::NoPaths } else { PathFallback::NoPathNamed(name.to_owned()) });
        return o;
    };
    let Some((w, h)) = designcraft_images::pixel_size(bytes).filter(|&(w, h)| w > 0 && h > 0) else {
        o.fallback = Some(PathFallback::Unreadable("the image's size can't be read".into()));
        return o;
    };
    // Knots are fractions of the image as stored; the size, and the picture, are upright.
    let (sx, sy) = (f64::from(w), f64::from(h));
    let orientation = designcraft_images::orientation(bytes);
    let pt = |knot: (f64, f64)| {
        let (x, y) = upright_fraction(orientation, knot);
        Point::new(x * sx, y * sy)
    };
    let mut p = BezPath::new();
    for sub in path.subpaths.iter().filter(|s| s.closed) {
        let Some((first, rest)) = sub.knots.split_first() else { continue };
        let mut ring = BezPath::new();
        ring.move_to(pt(first.anchor));
        let mut prev = first;
        for k in rest.iter().chain(std::iter::once(first)) {
            ring.curve_to(pt(prev.post), pt(k.pre), pt(k.anchor));
            prev = k;
        }
        ring.close_path();
        // Each closed subpath blocks text on its own: all are wound one way, as traced outer
        // boundaries are, so one drawn the other way doesn't cancel the one it overlaps. A
        // subpath that encloses nothing (one knot, or knots on a line) is left out.
        let area = designcraft_geom::kurbo::Shape::area(&ring);
        if area.abs() < MIN_PATH_AREA {
            continue;
        }
        p.extend(if area < 0.0 { ring.reverse_subpaths() } else { ring });
    }
    if p.elements().is_empty() {
        o.fallback = Some(PathFallback::NotClosed(path.name.clone()));
        return o;
    }
    if p.elements().len() > designcraft_geom::offset::MAX_INPUT_ELEMENTS {
        o.fallback = Some(PathFallback::TooComplex(path.name.clone()));
        return o;
    }
    o.width = w;
    o.height = h;
    o.outer = PathData::from_bezpath(&p);
    o
}

/// Where a point given in fractions of the stored image lies on the upright one, in fractions of
/// its sides, for an EXIF/TIFF `orientation` (1–8; 5–8 swap the sides).
fn upright_fraction(orientation: u16, (x, y): (f64, f64)) -> (f64, f64) {
    match orientation {
        2 => (1.0 - x, y),
        3 => (1.0 - x, 1.0 - y),
        4 => (x, 1.0 - y),
        5 => (y, x),
        6 => (1.0 - y, x),
        7 => (1.0 - y, 1.0 - x),
        8 => (y, 1.0 - x),
        _ => (x, y),
    }
}

/// [`trace`] of encoded `bytes` standing for the data under `source`. With `size`, the outline
/// is scaled to an image of that size (a preview traced for the original it stands for).
fn trace_bytes(bytes: &[u8], source: designcraft_doc::SourceKey, size: Option<(u32, u32)>, key: &Key) -> Option<AlphaOutline> {
    let Key { asset, threshold, .. } = *key;
    let edges = key.kind == OutlineKind::Edges;
    // Read before decoding: settings changed during the decode retrace at the next sync.
    let colour = if edges { designcraft_color::cms::generation() } else { 0 };
    let (w, h) = designcraft_images::pixel_size(bytes)?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let img = designcraft_images::decode_rgba(bytes)?;
    if img.width() != w || img.height() != h {
        return None;
    }
    let mut grid = MAX_GRID;
    // The previous grid's mask: a grid half as fine is made from it without reading the pixels again.
    let mut finer: Option<(Vec<bool>, u32, u32)> = None;
    while grid >= 16 {
        let (cols, rows) = (w.min(grid), h.min(grid));
        let mask = match finer.as_ref().and_then(|(m, fc, fr)| coarsen(m, *fc, *fr, cols, rows)) {
            Some(m) => m,
            None => occupancy(img.as_raw(), w, h, cols, rows, |px| if edges { is_dark(px, threshold) } else { px[3] > threshold }),
        };
        // Composition follows an outline of at most MAX_CONTOUR_POINTS path elements (holes
        // included, for Include Inside Edges): a ring of k points is k + 1 elements with its close.
        let fits = |outer: &[Vec<(i32, i32)>], holes: &[Vec<(i32, i32)>]| {
            outer.iter().chain(holes).map(|r| r.len() + 1).sum::<usize>() <= designcraft_compose::MAX_CONTOUR_POINTS
        };
        if let Some((outer, holes)) = rings(&mask, cols as usize, rows as usize).filter(|(o, h)| fits(o, h)) {
            let (tw, th) = size.filter(|&(a, b)| a > 0 && b > 0).unwrap_or((w, h));
            let (sx, sy) = (f64::from(tw) / f64::from(cols), f64::from(th) / f64::from(rows));
            let path = |rings: &[Vec<(i32, i32)>]| {
                let mut p = BezPath::new();
                for ring in rings {
                    let mut pts = ring.iter().map(|&(x, y)| Point::new(f64::from(x) * sx, f64::from(y) * sy));
                    let Some(first) = pts.next() else { continue };
                    p.move_to(first);
                    for q in pts {
                        p.line_to(q);
                    }
                    p.close_path();
                }
                PathData::from_bezpath(&p)
            };
            let serial = AlphaOutline::next_serial();
            return Some(AlphaOutline {
                asset,
                kind: key.kind.clone(),
                threshold,
                width: tw,
                height: th,
                outer: path(&outer),
                holes: path(&holes),
                source,
                colour,
                paths: Vec::new(),
                clipping: None,
                fallback: None,
                serial,
            });
        }
        finer = Some((mask, cols, rows));
        grid /= 2;
    }
    None
}

/// The `cols` × `rows` mask made from a `fc` × `fr` one, when each side has the same number of
/// cells or twice as many (a pixel's coarse cell is then its fine cell, or half of it). None
/// otherwise: the pixels are read again.
fn coarsen(mask: &[bool], fc: u32, fr: u32, cols: u32, rows: u32) -> Option<Vec<bool>> {
    let step = |fine: u32, coarse: u32| match fine {
        f if f == coarse => Some(1),
        f if u64::from(f) == 2 * u64::from(coarse) => Some(2),
        _ => None,
    };
    let (sx, sy) = (step(fc, cols)?, step(fr, rows)?);
    let (fc, cols) = (fc as usize, cols as usize);
    let mut out = vec![false; cols * rows as usize];
    for (i, _) in mask.iter().enumerate().filter(|(_, v)| **v) {
        let (x, y) = (i % fc, i / fc);
        if let Some(c) = out.get_mut(y / sy * cols + x / sx) {
            *c = true;
        }
    }
    Some(out)
}

/// Whether the RGBA pixel `px`, shown over white, is darker than 255 − `threshold` (Detect Edges:
/// the image is what stands out from a light background).
fn is_dark(px: &[u8; 4], threshold: u8) -> bool {
    let a = u32::from(px[3]);
    // Luma (BT.601, weights out of 1000) over white, scaled by 255 × 1000.
    let luma = 299 * u32::from(px[0]) + 587 * u32::from(px[1]) + 114 * u32::from(px[2]);
    let over_white = a * luma + (255 - a) * 255 * 1000;
    over_white < u32::from(255 - threshold) * 255 * 1000
}

/// Which cells of a `cols` × `rows` grid hold a pixel of the `w` × `h` RGBA image `rgba` that
/// counts as the image (`inside`; a cell is visible when any of its pixels is).
fn occupancy(rgba: &[u8], w: u32, h: u32, cols: u32, rows: u32, inside: impl Fn(&[u8; 4]) -> bool) -> Vec<bool> {
    let mut mask = vec![false; (cols as usize) * (rows as usize)];
    // A pixel's cell is (x * cols / w, y * rows / h). Along a row the column is counted up as x
    // passes each cell's edge (cols <= w, so at most one edge per pixel) instead of divided out.
    for (y, row) in rgba.chunks_exact(w as usize * 4).take(h as usize).enumerate() {
        let base = (y as u64 * u64::from(rows) / u64::from(h)) as usize * cols as usize;
        let (mut gx, mut acc, mut edge) = (0usize, 0u64, u64::from(w));
        for px in row.as_chunks::<4>().0 {
            if acc >= edge {
                gx += 1;
                edge += u64::from(w);
            }
            acc += u64::from(cols);
            if inside(px)
                && let Some(c) = mask.get_mut(base + gx)
            {
                *c = true;
            }
        }
    }
    mask
}

/// The closed boundaries of the visible cells, split into outer boundaries and the boundaries of
/// holes (by winding: each boundary keeps the visible cells on the same side). None when the
/// outline would have more than [`MAX_EDGES`] edges.
#[allow(clippy::type_complexity)]
fn rings(mask: &[bool], cols: usize, rows: usize) -> Option<(Vec<Vec<(i32, i32)>>, Vec<Vec<(i32, i32)>>)> {
    use std::collections::BTreeMap;
    let visible = |x: i32, y: i32| {
        x >= 0 && y >= 0 && (x as usize) < cols && (y as usize) < rows && mask.get(y as usize * cols + x as usize).copied().unwrap_or(false)
    };
    let mut edges: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    let mut count = 0usize;
    for y in 0..rows as i32 {
        for x in 0..cols as i32 {
            if !visible(x, y) {
                continue;
            }
            for (open, a, b) in [
                (!visible(x, y - 1), (x, y), (x + 1, y)),
                (!visible(x + 1, y), (x + 1, y), (x + 1, y + 1)),
                (!visible(x, y + 1), (x + 1, y + 1), (x, y + 1)),
                (!visible(x - 1, y), (x, y + 1), (x, y)),
            ] {
                if open {
                    count += 1;
                    if count > MAX_EDGES {
                        return None;
                    }
                    edges.entry(a).or_default().push(b);
                }
            }
        }
    }
    let (mut outer, mut holes) = (Vec::new(), Vec::new());
    while let Some((&start, _)) = edges.first_key_value() {
        let mut ring = vec![start];
        let mut at = start;
        for _ in 0..=MAX_EDGES {
            let next = edges.get_mut(&at).and_then(Vec::pop)?;
            if edges.get(&at).is_some_and(Vec::is_empty) {
                edges.remove(&at);
            }
            // Drop the middle of straight runs.
            if let [.., a, b] = ring[..]
                && (b.0 - a.0) * (next.1 - b.1) == (b.1 - a.1) * (next.0 - b.0)
            {
                ring.pop();
            }
            if next == start {
                break;
            }
            ring.push(next);
            at = next;
        }
        // Shoelace in y-down space: positive for outer boundaries, negative for holes.
        let area: i64 = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(&(x0, y0), &(x1, y1))| i64::from(x0) * i64::from(y1) - i64::from(x1) * i64::from(y0))
            .sum();
        if ring.len() >= 3 {
            if area > 0 { outer.push(ring) } else { holes.push(ring) }
        }
    }
    Some((outer, holes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::Session;

    const ALPHA: Key = Key { asset: AssetId(1), kind: OutlineKind::Alpha, threshold: 25 };

    fn opaque(px: &[u8; 4]) -> bool {
        px[3] > 25
    }

    /// A 64 × 64 PNG: visible where `on(x, y)`.
    fn png(on: impl Fn(usize, usize) -> bool) -> Vec<u8> {
        png_sized(64, on)
    }

    /// A `size` × `size` PNG: visible where `on(x, y)`.
    fn png_sized(size: usize, on: impl Fn(usize, usize) -> bool) -> Vec<u8> {
        let mut pixels = vec![0; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                let i = (y * size + x) * 4;
                pixels[i] = 120;
                pixels[i + 3] = if on(x, y) { 255 } else { 0 };
            }
        }
        designcraft_render::Rendered { width: size as u32, height: size as u32, pixels }.to_png()
    }

    /// An outline too detailed for composition (here 4,096 separate dots, 20,480 path elements
    /// on the finest grid) is traced on a coarser grid until composition can follow it.
    #[test]
    fn a_fragmented_outline_is_traced_coarser_until_composition_can_follow_it() {
        let dots = png_sized(256, |x, y| x % 4 == 0 && y % 4 == 0);
        let o = trace(&AssetData::embedded(dots), &ALPHA).unwrap();
        let elements = o.outer.to_bezpath().elements().len() + o.holes.to_bezpath().elements().len();
        assert!(elements > 0 && elements <= designcraft_compose::MAX_CONTOUR_POINTS, "{elements} path elements");
    }

    /// An image with no pixel more opaque than the threshold leaves the text alone: with the
    /// frame's contour the caption over it is overset, with Alpha Channel it is set.
    #[test]
    fn an_image_with_nothing_visible_wraps_no_text() {
        let (mut s, image, story) = page(&png(|_, _| false), [150.0, 150.0, 178.0, 178.0]);
        assert!(overset(&s, story), "the frame's contour covers the caption");
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        assert!(!overset(&s, story), "nothing visible: nothing wraps");
        // The same for the wrap set on the placed graphic.
        s.execute("object.textWrap", &json!({"ids": [image], "mode": "none"})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [image], "content": true, "mode": "contour", "contour": "alphaChannel"})).unwrap();
        assert!(!overset(&s, story));
    }

    #[test]
    fn traces_outer_boundaries_and_holes_apart() {
        // A ring: a square with a square hole.
        let data = png(|x, y| (8..56).contains(&x) && (8..56).contains(&y) && !((24..40).contains(&x) && (24..40).contains(&y)));
        let o = trace(&AssetData::embedded(data), &ALPHA).unwrap();
        assert_eq!((o.width, o.height), (64, 64));
        assert_eq!((o.outer.subpaths.len(), o.holes.subpaths.len()), (1, 1));
        let (a, b) = (o.outer.bounds().unwrap(), o.holes.bounds().unwrap());
        assert_eq!((a.x0, a.y0, a.x1, a.y1), (8.0, 8.0, 56.0, 56.0));
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (24.0, 24.0, 40.0, 40.0));
        // An opaque image's outline is its rectangle.
        let o = trace(&AssetData::embedded(png(|_, _| true)), &ALPHA).unwrap();
        let a = o.outer.bounds().unwrap();
        assert_eq!((a.x0, a.y0, a.x1, a.y1, o.holes.subpaths.len()), (0.0, 0.0, 64.0, 64.0, 0));
    }

    /// The cell masks match a pixel-by-pixel count (cell = x * cols / w, y * rows / h), and a
    /// mask half as fine made from the finer one matches the mask read from the pixels.
    #[test]
    fn cell_masks_match_the_pixels_and_coarser_masks_match_the_finer_ones() {
        let (w, h) = (600u32, 300u32);
        // An irregular pattern: visible where a small hash says so.
        let on = |x: u32, y: u32| (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).rotate_left(7).is_multiple_of(7);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                rgba[((y * w + x) * 4 + 3) as usize] = if on(x, y) { 255 } else { 0 };
            }
        }
        for (cols, rows) in [(256, 256), (128, 128), (100, 37), (600, 300)] {
            let mut expect = vec![false; (cols * rows) as usize];
            for y in 0..h {
                for x in 0..w {
                    if on(x, y) {
                        expect[((y * rows / h) * cols + x * cols / w) as usize] = true;
                    }
                }
            }
            assert_eq!(occupancy(&rgba, w, h, cols, rows, opaque), expect, "{cols} x {rows}");
        }
        let fine = occupancy(&rgba, w, h, 256, 256, opaque);
        assert_eq!(coarsen(&fine, 256, 256, 128, 128), Some(occupancy(&rgba, w, h, 128, 128, opaque)));
        // Same count on one side, twice on the other.
        let fine = occupancy(&rgba, w, h, 128, 256, opaque);
        assert_eq!(coarsen(&fine, 128, 256, 128, 128), Some(occupancy(&rgba, w, h, 128, 128, opaque)));
        // Any other ratio is read from the pixels.
        assert_eq!(coarsen(&fine, 128, 256, 100, 128), None);
    }

    #[test]
    fn an_alpha_channel_contour_is_traced_when_set_and_kept_out_of_the_saved_file() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let data = png(|x, _| (16..48).contains(&x));
        let id = s
            .execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&data), "name": "cut.png", "x": 100, "y": 100, "width": 128}))
            .unwrap()["id"]
            .clone();
        assert!(s.doc().unwrap().doc.alpha_outlines.is_empty());
        s.execute("object.textWrap", &json!({"ids": [id], "mode": "contour", "contour": "alphaChannel"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.alpha_outlines.len(), 1);
        // Saved and opened again: traced again on open.
        let bytes = crate::cmd::file::to_bytes(d).unwrap();
        let back = crate::cmd::file::from_bytes(&bytes).unwrap();
        assert!(back.alpha_outlines.is_empty(), "not saved");
        let st = crate::DocState::new(back, None);
        assert_eq!(st.doc.alpha_outlines.len(), 1, "traced on open");
        // Wrap off: the outline goes.
        s.execute("object.textWrap", &json!({"ids": [id], "mode": "none"})).unwrap();
        assert!(s.doc().unwrap().doc.alpha_outlines.is_empty());
    }

    /// An outline is traced once: later edits keep it.
    #[test]
    fn an_outline_is_not_traced_on_every_edit() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let data = png(|_, _| true);
        let id = s
            .execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&data), "name": "solid.png", "x": 100, "y": 100, "width": 128}))
            .unwrap()["id"]
            .clone();
        s.execute("object.textWrap", &json!({"ids": [id], "mode": "contour", "contour": "alphaChannel"})).unwrap();
        let first = s.doc().unwrap().doc.alpha_outlines.clone();
        assert_eq!(first.len(), 1, "remembered");
        s.execute("frame.create", &json!({"rect": [300, 300, 350, 350]})).unwrap();
        let after = &s.doc().unwrap().doc.alpha_outlines;
        assert!(Arc::ptr_eq(&first[0], &after[0]), "kept, not traced again");
    }

    /// An opaque image's Alpha Channel contour is its rectangle, not the frame: moved within its
    /// frame, it leaves the empty part of the frame to the text.
    #[test]
    fn an_opaque_image_wraps_its_rectangle() {
        let (mut s, image, story) = page(&png(|_, _| true), [105.0, 150.0, 125.0, 178.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        assert!(overset(&s, story), "the image covers the caption");
        // The graphic moved 30 pt right within its frame: the frame's left 30 pt are empty.
        s.execute("selection.set", &json!({"ids": [image], "content": true})).unwrap();
        s.execute("transform.move", &json!({"dx": 30, "dy": 0})).unwrap();
        assert!(!overset(&s, story), "the empty part of the frame takes the caption");
    }

    /// Outlines are traced for a wrap set on the placed graphic and for frames inside groups, and
    /// traced again when the image's data changes under the same asset (relink, link update).
    #[test]
    fn graphic_wraps_nested_frames_and_relinked_images_get_outlines() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let place = |s: &mut Session, x: u64| {
            let data = png(|x, _| (16..48).contains(&x));
            s.execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&data), "name": "cut.png", "x": x, "y": 100, "width": 128}))
                .unwrap()["id"]
                .as_u64()
                .unwrap()
        };
        let image = place(&mut s, 100);
        // The wrap on the graphic (Direct Selection), not the frame.
        s.execute("object.textWrap", &json!({"ids": [image], "content": true, "mode": "contour", "contour": "alphaChannel"})).unwrap();
        let frame_wrap = s.doc().unwrap().doc.item(designcraft_doc::ItemId(image)).unwrap().wrap.mode;
        assert_eq!(frame_wrap, designcraft_doc::WrapMode::None, "the frame has no wrap of its own");
        assert_eq!(s.doc().unwrap().doc.alpha_outlines.len(), 1, "traced for the graphic's wrap");
        // In a group with another frame: still traced.
        let other = s.execute("frame.create", &json!({"rect": [300, 100, 350, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.group", &json!({"ids": [image, other]})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.find(designcraft_doc::ItemId(image)).unwrap().path.len() > 1, "the frame is nested");
        assert_eq!(d.alpha_outlines.len(), 1, "a nested frame keeps its outline");
        // A frame placed and grouped before its wrap is set: traced too.
        let second = place(&mut s, 400);
        let other2 = s.execute("frame.create", &json!({"rect": [600, 100, 650, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.group", &json!({"ids": [second, other2]})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [second], "mode": "contour", "contour": "alphaChannel", "threshold": 200})).unwrap();
        assert_eq!(s.doc().unwrap().doc.alpha_outlines.len(), 2);
        // The image data replaced under the same asset, as a relink does: traced again.
        let Some(designcraft_doc::Content::Graphic(g)) = s.doc().unwrap().doc.item(designcraft_doc::ItemId(image)).map(|it| it.content.clone())
        else {
            panic!("a graphic")
        };
        let narrower = AssetData::embedded(png(|x, _| (24..40).contains(&x)));
        s.edit(|d, _| {
            let a = d.assets.get(&g.asset).unwrap();
            let mut a = (**a).clone();
            a.data = narrower.clone();
            d.assets.insert(g.asset, Arc::new(a));
            Ok(())
        })
        .unwrap();
        let d = &s.doc().unwrap().doc;
        let o = d.alpha_outline(g.asset, &OutlineKind::Alpha, designcraft_doc::DEFAULT_ALPHA_THRESHOLD).unwrap();
        assert!(o.traced_from(&narrower));
        let b = o.outer.bounds().unwrap();
        assert_eq!((b.x0, b.x1), (24.0, 40.0), "the new image's outline");
    }

    /// An outline traced after others is still found: a threshold lower than a kept outline's
    /// is traced later and must not hide either outline from the lookup.
    #[test]
    fn outlines_traced_later_are_found_by_image_and_threshold() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let data = png(|x, _| (16..48).contains(&x));
        let image = s
            .execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&data), "name": "cut.png", "x": 100, "y": 100, "width": 128}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textWrap", &json!({"ids": [image], "content": true, "mode": "contour", "contour": "alphaChannel", "threshold": 200}))
            .unwrap();
        s.execute("object.textWrap", &json!({"ids": [image], "mode": "contour", "contour": "alphaChannel"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.alpha_outlines.len(), 2, "one outline for each threshold");
        let Some(g) = d.item(designcraft_doc::ItemId(image)).and_then(|it| it.graphic()) else { panic!("a graphic") };
        for threshold in [designcraft_doc::DEFAULT_ALPHA_THRESHOLD, 200] {
            let o = d.alpha_outline(g.asset, &OutlineKind::Alpha, threshold);
            assert!(o.is_some_and(|o| o.threshold == threshold), "the outline at {threshold} is found");
        }
        assert!(d.alpha_outline(g.asset, &OutlineKind::Alpha, 100).is_none(), "no outline at a threshold nothing uses");
    }

    /// A wrap with the default threshold saves as it did before thresholds were stored; another
    /// threshold is saved.
    #[test]
    fn the_default_threshold_is_left_out_of_a_saved_wrap() {
        let v = serde_json::to_value(designcraft_doc::TextWrap::default()).unwrap();
        assert!(v.get("alphaThreshold").is_none(), "{v}");
        let back: designcraft_doc::TextWrap = serde_json::from_value(v).unwrap();
        assert_eq!(back.alpha_threshold, designcraft_doc::DEFAULT_ALPHA_THRESHOLD);
        let w = designcraft_doc::TextWrap { alpha_threshold: 200, ..Default::default() };
        assert_eq!(serde_json::to_value(w).unwrap()["alphaThreshold"], 200);
    }

    /// A relink that changes only the image data recomposes the text around the new outline.
    #[test]
    fn text_is_composed_again_around_a_relinked_images_outline() {
        let (mut s, image, story) = page(&png(|x, _| x < 32), [180.0, 150.0, 220.0, 178.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        assert!(!overset(&s, story), "the left half is visible: the caption on the right is set");
        let Some(designcraft_doc::Content::Graphic(g)) =
            s.doc().unwrap().doc.item(designcraft_doc::ItemId(image.as_u64().unwrap())).map(|it| it.content.clone())
        else {
            panic!("a graphic")
        };
        let right = AssetData::embedded(png(|x, _| x >= 32));
        s.edit(|d, _| {
            let mut a = (**d.assets.get(&g.asset).unwrap()).clone();
            a.data = right.clone();
            d.assets.insert(g.asset, Arc::new(a));
            Ok(())
        })
        .unwrap();
        assert!(overset(&s, story), "the right half is visible now: it covers the caption");
    }

    /// An image anchored in text keeps its outline: anchored objects wrap the lines after their
    /// anchor, and they are kept in the story, not on the spread.
    #[test]
    fn an_anchored_image_keeps_its_outline() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let data = png(|x, _| (16..48).contains(&x));
        let image = s
            .execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(&data), "name": "cut.png", "x": 100, "y": 100, "width": 128}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("object.textWrap", &json!({"ids": [image], "mode": "contour", "contour": "alphaChannel"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.alpha_outlines.len(), 1);
        let t = s.execute("frame.create", &json!({"rect": [36, 300, 400, 500], "content": "text", "text": "Before after."})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [image], "story": t["story"], "pos": 7})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.anchored_item(designcraft_doc::ItemId(image)).is_some(), "the image is in the text");
        assert_eq!(d.alpha_outlines.len(), 1, "the anchored image keeps its outline");
    }

    /// An image placed 128 pt wide at (100, 100) (2 pt per pixel), its wrap a contour with no
    /// offset, and a caption frame at `caption` with 8 pt "Hi".
    fn page(data: &[u8], caption: [f64; 4]) -> (Session, Value, u64) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let image = s
            .execute("file.place", &json!({"base64": crate::cmd::file::base64_encode(data), "name": "cut.png", "x": 100, "y": 100, "width": 128}))
            .unwrap()["id"]
            .clone();
        let c = s.execute("frame.create", &json!({"rect": caption, "content": "text", "text": "Hi"})).unwrap();
        s.execute("selection.set", &json!({"ids": [c["id"]]})).unwrap();
        s.execute("type.char", &json!({"size": 8})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [image], "mode": "contour", "offset": 0})).unwrap();
        (s, image, c["story"].as_u64().unwrap())
    }

    fn overset(s: &Session, story: u64) -> bool {
        s.cache.get(&s.doc().unwrap().doc, designcraft_doc::StoryId(story), None).is_overset()
    }

    use serde_json::Value;

    /// A caption fits between two legs of a cutout, and the contour follows the image when it's
    /// moved within its frame (it isn't a boundary stored where it was traced).
    #[test]
    fn an_alpha_channel_contour_keeps_gaps_open_and_follows_the_image() {
        // Legs at pixels 8..20 and 44..56: 116..140 and 188..212 on the page.
        let (mut s, image, story) = page(&png(|x, _| (8..20).contains(&x) || (44..56).contains(&x)), [150.0, 120.0, 178.0, 170.0]);
        assert!(overset(&s, story), "the frame's contour covers the gap");
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        assert!(!overset(&s, story), "the gap between the legs stays open");
        // The graphic moved 30 pt right within its frame: its left leg now covers the caption.
        s.execute("selection.set", &json!({"ids": [image], "content": true})).unwrap();
        s.execute("transform.move", &json!({"dx": 30, "dy": 0})).unwrap();
        assert!(overset(&s, story), "the contour moved with the image");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!overset(&s, story));
    }

    /// Opening an IDML grows overset auto-size frames against the image's alpha contour, not the
    /// frame that stands in for it until the outline is traced.
    #[test]
    fn opening_traces_the_contour_before_growing_overset_frames() {
        let (mut s, image, story) = page(&png(|x, _| (8..20).contains(&x) || (44..56).contains(&x)), [150.0, 120.0, 178.0, 170.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        let fid = s.doc().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().frames[0];
        s.edit(|d, _| {
            d.item_mut(fid).and_then(Item::text_frame_mut).unwrap().options.auto_size = designcraft_doc::AutoSize::HeightOnly;
            Ok(())
        })
        .unwrap();
        assert!(!overset(&s, story), "the caption fits in the gap");
        let idml = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].clone();
        s.execute("file.openIdml", &json!({"base64": idml, "name": "cut.idml"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let st = d.stories.values().find(|st| st.text == "Hi").unwrap();
        let height = d.item(st.frames[0]).unwrap().inner_bounds().height();
        assert!((height - 50.0).abs() < 1e-3, "{height}");
    }

    /// Detect Edges follows the dark parts of an opaque image on a white background, where Alpha
    /// Channel sees one opaque rectangle; the two outlines are kept apart.
    #[test]
    fn a_detect_edges_contour_follows_dark_pixels_on_a_light_background() {
        // Dark legs at pixels 8..20 and 44..56 (116..140 and 188..212 on the page), white around.
        let size = 64;
        let mut pixels = vec![255; size * size * 4];
        for (i, px) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if (8..20).contains(&(i % size)) || (44..56).contains(&(i % size)) {
                px[..3].fill(40);
            }
        }
        let data = designcraft_render::Rendered { width: size as u32, height: size as u32, pixels }.to_png();
        let (mut s, image, story) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        assert!(overset(&s, story), "opaque everywhere: the alpha outline covers the gap");
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "detectEdges"})).unwrap();
        assert!(!overset(&s, story), "the white between the legs is left to the text");
        // A caption over the left leg is overset while the leg is wrapped.
        let over_leg = s.execute("frame.create", &json!({"rect": [118, 120, 138, 170], "content": "text", "text": "Hi"})).unwrap();
        s.execute("selection.set", &json!({"ids": [over_leg["id"]]})).unwrap();
        s.execute("type.char", &json!({"size": 8})).unwrap();
        let leg_story = over_leg["story"].as_u64().unwrap();
        assert!(overset(&s, leg_story), "the dark leg covers the caption");
        // A threshold so high that only black counts: nothing is dark enough, nothing wraps.
        s.execute("object.textWrap", &json!({"ids": [image], "threshold": 254})).unwrap();
        let d = &s.doc().unwrap().doc;
        let asset = d.item(designcraft_doc::ItemId(image.as_u64().unwrap())).and_then(|it| it.graphic()).unwrap().asset;
        let o = d.alpha_outline(asset, &OutlineKind::Edges, 254).expect("traced at the new threshold");
        assert!(o.width > 0 && o.outer.subpaths.is_empty(), "no pixel past the threshold: the outline is empty");
        assert!(!overset(&s, leg_story), "no pixel past the threshold: the text over the leg is left alone");
    }

    /// A 64 × 64 white RGB PSD with `paths` saved in it, and `clipping` naming its clipping path.
    /// Each path is closed subpaths, rectangles `[x0, y0, x1, y1]` in fractions of the image,
    /// drawn from (x0, y0) to (x1, y0): x0 > x1 draws one the other way round.
    fn psd_with_paths(paths: &[(&str, &[[f64; 4]])], clipping: Option<&str>) -> Vec<u8> {
        let resource = |res: &mut Vec<u8>, id: u16, name: &str, data: &[u8]| {
            res.extend(b"8BIM");
            res.extend(id.to_be_bytes());
            res.push(name.len() as u8);
            res.extend(name.as_bytes());
            if name.len().is_multiple_of(2) {
                res.push(0);
            }
            res.extend((data.len() as u32).to_be_bytes());
            res.extend(data);
            if !data.len().is_multiple_of(2) {
                res.push(0);
            }
        };
        let mut res = Vec::new();
        for (i, (name, rects)) in paths.iter().enumerate() {
            // Each a closed subpath of four corner knots, the control points on their anchors:
            // records of a selector and 24 bytes, the coordinates 8.24 fixed, y first.
            let mut records = Vec::new();
            for [x0, y0, x1, y1] in rects.iter() {
                let mut length = vec![0u8, 0, 0, 4];
                length.resize(26, 0);
                records.extend(length);
                for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
                    records.extend(2u16.to_be_bytes());
                    for _ in 0..3 {
                        for v in [y, x] {
                            records.extend(((v * 16_777_216.0) as i32).to_be_bytes());
                        }
                    }
                }
            }
            resource(&mut res, 2000 + i as u16, name, &records);
        }
        if let Some(name) = clipping {
            let mut data = vec![name.len() as u8];
            data.extend(name.as_bytes());
            data.extend([0; 4]);
            resource(&mut res, 2999, "", &data);
        }
        let mut b = b"8BPS".to_vec();
        b.extend(1u16.to_be_bytes());
        b.extend([0; 6]);
        b.extend(3u16.to_be_bytes());
        b.extend(64u32.to_be_bytes());
        b.extend(64u32.to_be_bytes());
        b.extend(8u16.to_be_bytes());
        b.extend(3u16.to_be_bytes());
        b.extend(0u32.to_be_bytes());
        b.extend((res.len() as u32).to_be_bytes());
        b.extend(res);
        b.extend(0u32.to_be_bytes());
        // Raw image data: three planes of white.
        b.extend(0u16.to_be_bytes());
        b.resize(b.len() + 3 * 64 * 64, 255);
        b
    }

    /// An Image Path contour follows a path saved in the image: its clipping path unless the
    /// wrap names another. With no path of the name given, it follows the frame and the command
    /// says so.
    #[test]
    fn an_image_path_contour_follows_a_path_saved_in_the_image() {
        // "Leg" covers pixels 8..20 (116..140 on the page), "Wide" the whole image.
        // "Ring" is the whole image with the middle (pixels 24..40) drawn the other way round;
        // "Line" encloses nothing.
        let data = psd_with_paths(
            &[
                ("Wide", &[[0.0, 0.0, 1.0, 1.0]]),
                ("Leg", &[[8.0 / 64.0, 0.0, 20.0 / 64.0, 1.0]]),
                ("Ring", &[[0.0, 0.0, 1.0, 1.0], [40.0 / 64.0, 0.0, 24.0 / 64.0, 1.0]]),
                ("Line", &[[0.5, 0.0, 0.5, 1.0]]),
            ],
            Some("Leg"),
        );
        let (mut s, image, story) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        assert!(overset(&s, story), "the frame's contour covers the caption");
        let r = s.execute("object.textWrap", &json!({"ids": [image], "contour": "photoshopPath"})).unwrap();
        assert!(!overset(&s, story), "the clipping path, the leg, leaves the caption beside it alone");
        assert_eq!(r["warnings"], json!([]));
        let d = &s.doc().unwrap().doc;
        let asset = d.item(designcraft_doc::ItemId(image.as_u64().unwrap())).and_then(|it| it.graphic()).unwrap().asset;
        let o = d.alpha_outline(asset, &OutlineKind::Path(String::new()), 0).expect("the image's paths are read");
        assert_eq!(o.paths, ["Wide", "Leg", "Ring", "Line"]);
        assert!(o.outer.bounds().is_some_and(|b| b.width() < f64::from(o.width) / 2.0), "narrower than the image");
        s.execute("object.textWrap", &json!({"ids": [image], "contourPath": "Wide"})).unwrap();
        assert!(overset(&s, story), "the path named covers the caption");
        s.execute("object.textWrap", &json!({"ids": [image], "contourPath": "Ring"})).unwrap();
        assert!(overset(&s, story), "a subpath drawn the other way round blocks text too");
        let r = s.execute("object.textWrap", &json!({"ids": [image], "contourPath": "Line"})).unwrap();
        assert!(overset(&s, story) && r["warnings"].to_string().contains("Line"), "nothing enclosed: the frame, said why: {r}");
        // No path of that name: the frame, and the command says why.
        s.execute("object.textWrap", &json!({"ids": [image], "contourPath": "Leg"})).unwrap();
        assert!(!overset(&s, story));
        let r = s.execute("object.textWrap", &json!({"ids": [image], "contourPath": "Gone"})).unwrap();
        assert!(overset(&s, story), "the frame's contour again");
        assert!(r["warnings"].to_string().contains("Gone"), "{r}");
    }

    /// The headers of a 64 × 32 grey JPEG (no pixels: a contour reads none) stored with the EXIF
    /// `orientation`, with the saved paths of a PSD made by [`psd_with_paths`].
    fn jpeg_with_paths(orientation: u16, psd: &[u8]) -> Vec<u8> {
        let segment = |out: &mut Vec<u8>, marker: u8, body: &[u8]| {
            out.extend([0xFF, marker]);
            out.extend((body.len() as u16 + 2).to_be_bytes());
            out.extend(body);
        };
        let mut out = vec![0xFF, 0xD8];
        // A TIFF header and one directory entry: Orientation.
        let mut exif = b"Exif\0\0II*\0".to_vec();
        exif.extend(8u32.to_le_bytes());
        exif.extend(1u16.to_le_bytes());
        exif.extend(0x0112u16.to_le_bytes());
        exif.extend(3u16.to_le_bytes());
        exif.extend(1u32.to_le_bytes());
        exif.extend(u32::from(orientation).to_le_bytes());
        exif.extend(0u32.to_le_bytes());
        segment(&mut out, 0xE1, &exif);
        // The PSD's image resources: their length is at 30, they start at 34.
        let len = u32::from_be_bytes([psd[30], psd[31], psd[32], psd[33]]) as usize;
        let mut resources = b"Photoshop 3.0\0".to_vec();
        resources.extend(&psd[34..34 + len]);
        segment(&mut out, 0xED, &resources);
        // The frame header: 8 bits, 32 rows of 64 pixels, one component.
        segment(&mut out, 0xC0, &[8, 0, 32, 0, 64, 1, 1, 0x11, 0]);
        out.extend([0xFF, 0xD9]);
        out
    }

    /// A saved path's knots are fractions of the image as stored: an Image Path contour turns and
    /// mirrors them with the picture, as the EXIF orientation says.
    #[test]
    fn an_image_path_contour_follows_the_exif_orientation() {
        // The left quarter of the top half of the stored image.
        let psd = psd_with_paths(&[("Corner", &[[0.0, 0.0, 0.25, 0.5]])], None);
        let key = Key { asset: AssetId(1), kind: OutlineKind::Path(Default::default()), threshold: 0 };
        for (orientation, size, expected) in [
            (1, (64, 32), (0.0, 0.0, 16.0, 16.0)),
            (2, (64, 32), (48.0, 0.0, 64.0, 16.0)),
            (3, (64, 32), (48.0, 16.0, 64.0, 32.0)),
            (4, (64, 32), (0.0, 16.0, 16.0, 32.0)),
            (5, (32, 64), (0.0, 0.0, 16.0, 16.0)),
            (6, (32, 64), (16.0, 0.0, 32.0, 16.0)),
            (7, (32, 64), (16.0, 48.0, 32.0, 64.0)),
            (8, (32, 64), (0.0, 48.0, 16.0, 64.0)),
        ] {
            let o = trace(&AssetData::embedded(jpeg_with_paths(orientation, &psd)), &key).unwrap();
            assert_eq!((o.width, o.height), size, "orientation {orientation}: {:?}", o.fallback);
            let b = o.outer.bounds().unwrap();
            assert_eq!((b.x0, b.y0, b.x1, b.y1), expected, "orientation {orientation}");
        }
    }

    /// A damaged record after the paths in a PSD's image resources leaves the paths before it
    /// readable.
    #[test]
    fn a_damaged_resource_after_the_saved_paths_keeps_them() {
        let mut data = psd_with_paths(&[("Leg", &[[8.0 / 64.0, 0.0, 20.0 / 64.0, 1.0]])], Some("Leg"));
        // The section's length is at 30, after the 26-byte header and the empty colour mode data.
        let len = u32::from_be_bytes([data[30], data[31], data[32], data[33]]) as usize;
        // A record that claims more data than the section holds.
        let mut junk = b"8BIM".to_vec();
        junk.extend(1005u16.to_be_bytes());
        junk.extend([0, 0]);
        junk.extend(1000u32.to_be_bytes());
        let added = junk.len() as u32;
        data.splice(34 + len..34 + len, junk);
        data[30..34].copy_from_slice(&(len as u32 + added).to_be_bytes());
        let (mut s, image, story) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        let r = s.execute("object.textWrap", &json!({"ids": [image], "contour": "photoshopPath"})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert!(!overset(&s, story), "the leg is followed");
    }

    /// An Image Path contour on a linked image whose bytes aren't in memory (a missing file)
    /// follows the frame, and the command says the image isn't loaded.
    #[test]
    fn an_image_path_on_a_linked_image_that_is_not_loaded_says_so() {
        let data = psd_with_paths(&[("Wide", &[[0.0, 0.0, 1.0, 1.0]])], None);
        let (mut s, image, _) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        let id = designcraft_doc::ItemId(image.as_u64().unwrap());
        let asset = s.doc().unwrap().doc.item(id).and_then(|it| it.graphic()).unwrap().asset;
        let source = designcraft_doc::LinkedSource {
            path: "/nonexistent/missing.psd".into(),
            relative: None,
            document: None,
            len: data.len() as u64,
            fingerprint: None,
            hash: None,
        };
        s.edit(|d, _| {
            let mut a = (**d.assets.get(&asset).unwrap()).clone();
            a.data = AssetData::linked(source.clone());
            d.assets.insert(asset, Arc::new(a));
            Ok(())
        })
        .unwrap();
        let r = s.execute("object.textWrap", &json!({"ids": [image], "contour": "photoshopPath"})).unwrap();
        assert!(r["warnings"].to_string().contains("isn't loaded"), "{r}");
    }

    /// A path name edits only the Image Path wraps of the selection: another object's custom
    /// boundary stays.
    #[test]
    fn a_path_name_keeps_the_custom_boundary_of_a_wrap_that_is_not_an_image_path() {
        let data = psd_with_paths(&[("Wide", &[[0.0, 0.0, 1.0, 1.0]])], None);
        let (mut s, image, _) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "photoshopPath"})).unwrap();
        let other = s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].clone();
        let other_id = designcraft_doc::ItemId(other.as_u64().unwrap());
        let custom = designcraft_geom::PathData::single(designcraft_geom::SubPath::polyline(
            &[Point::new(0.0, 0.0), Point::new(40.0, 0.0), Point::new(0.0, 50.0)],
            true,
        ));
        s.edit(|d, _| {
            if let Some(it) = d.item_mut(other_id) {
                it.wrap.mode = designcraft_doc::WrapMode::Contour;
                it.wrap.path = Some(Box::new(custom.clone()));
            }
            Ok(())
        })
        .unwrap();
        s.execute("object.textWrap", &json!({"ids": [image, other], "contourPath": "Wide"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.item(other_id).unwrap().wrap.path.is_some(), "the other frame keeps its boundary");
        let img = d.item(designcraft_doc::ItemId(image.as_u64().unwrap())).unwrap();
        assert_eq!(&*img.wrap.contour_path, "Wide");
    }

    /// Detect Edges outlines traced under other colour settings are traced again when the
    /// settings change, with no document edit in between.
    #[test]
    fn a_detect_edges_outline_is_traced_again_when_the_colour_settings_change() {
        let data = png(|_, _| true);
        let (mut s, image, _) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "detectEdges"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.alpha_outlines.len(), 1);
        // The settings are process-wide, so tests don't change them: the outline is made to
        // look as if traced under others.
        let st = s.doc_mut().unwrap();
        let mut d = (*st.doc).clone();
        let mut stale = (*d.alpha_outlines[0]).clone();
        stale.colour = u64::MAX;
        d.alpha_outlines = vec![Arc::new(stale)];
        st.doc = Arc::new(d);
        let before = s.doc().unwrap().doc.alpha_outlines.clone();
        s.refresh_outlines();
        let after = &s.doc().unwrap().doc.alpha_outlines;
        assert_eq!(after.len(), 1);
        assert!(!Arc::ptr_eq(&before[0], &after[0]), "traced again under the new settings");
        assert_ne!(after[0].colour, u64::MAX);
    }

    /// Assign Profiles changes the colour context only once the command has run: the Detect
    /// Edges outline is traced again under the new one, in the same call.
    #[test]
    fn assigning_profiles_traces_detect_edges_outlines_again() {
        use designcraft_color::cms;
        let _settings = crate::colormgmt::lock_settings();
        let data = png(|_, _| true);
        let (mut s, image, _) = page(&data, [150.0, 120.0, 178.0, 170.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "detectEdges"})).unwrap();
        let before = s.doc().unwrap().doc.alpha_outlines[0].clone();
        let other = if cms::working().rgb == cms::ADOBE_RGB { cms::SRGB } else { cms::ADOBE_RGB };
        s.execute("color.assignProfiles", &json!({"rgb": other})).unwrap();
        let after = &s.doc().unwrap().doc.alpha_outlines[0];
        assert!(!Arc::ptr_eq(&before, after), "traced again under the document's new profile");
        assert_ne!(after.colour, before.colour);
    }

    /// A hole enclosed by the image stays blocked unless Include Inside Edges is on.
    #[test]
    fn holes_are_blocked_unless_inside_edges_are_included() {
        // A ring: outer 116..212, hole 148..180 on the page.
        let ring = png(|x, y| (8..56).contains(&x) && (8..56).contains(&y) && !((24..40).contains(&x) && (24..40).contains(&y)));
        let (mut s, image, story) = page(&ring, [152.0, 152.0, 176.0, 176.0]);
        s.execute("object.textWrap", &json!({"ids": [image], "contour": "alphaChannel"})).unwrap();
        assert!(overset(&s, story), "the hole is blocked with the ring around it");
        s.execute("object.textWrap", &json!({"ids": [image], "insideEdges": true})).unwrap();
        assert!(!overset(&s, story), "Include Inside Edges lets text into the hole");
        for bad in [json!({"ids": [image], "threshold": 255}), json!({"ids": [image], "insideEdges": 1})] {
            assert!(s.execute("object.textWrap", &bad).is_err());
        }
    }
}
