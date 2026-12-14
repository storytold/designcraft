//! Outlines of curves (`PCvD` node lists), parametric shapes (`Shpe` objects) and compounds, in
//! node space.

use std::collections::HashMap;

use crate::model::{Affine, Path, Point, Reader, Rect, SubPath};
use crate::stream::{ObjId, Tag, Value};

/// Nodes per curve object.
const MAX_NODES: usize = 4_000_000;
/// A shared-object stream is bounded, but a compound graph can expand exponentially. Count
/// each visit and each curve record / generated contour / transformed segment across the whole
/// outline, including repeated references. Match the document reader's nesting limit.
const MAX_OUTLINE_DEPTH: usize = 128;
const MAX_OUTLINE_VISITS: usize = 100_000;

struct OutlineBudget {
    active: Vec<ObjId>,
    visits: usize,
    work: usize,
    failed: bool,
    /// Whether what the document's other outlines left, not one outline's own limits, bounds this one.
    document: bool,
}

/// The warning when an outline would take more than the document's outlines may still use.
const DOCUMENT_LIMIT: &str = "outlines beyond the geometry one document may hold (left out)";

impl OutlineBudget {
    fn fail(&mut self, r: &mut Reader, warning: &'static str) -> Option<()> {
        if !self.failed {
            r.warn(warning);
        }
        self.failed = true;
        None
    }

    fn spend(&mut self, r: &mut Reader, work: usize) -> Option<()> {
        if work > self.work {
            return self.fail(r, if self.document { DOCUMENT_LIMIT } else { "compound outlines exceeding the geometry work limit" });
        }
        self.work -= work;
        Some(())
    }

    fn path(&mut self, r: &mut Reader, path: &Path) -> Option<()> {
        for subpath in &path.subpaths {
            self.spend(r, 1)?;
            self.spend(r, subpath.segments.len())?;
        }
        Some(())
    }
}

/// The node-space outline of a curve, shape or compound node, and whether it fills even-odd.
/// Instances (master-page or symbol copies) take the geometry of their master.
///
/// What it takes comes out of the document's geometry budget: many nodes can share one large
/// curve, and each expands and keeps all of it.
pub(crate) fn outline(r: &mut Reader, id: ObjId, class: Tag, world: Affine) -> Option<(Path, bool)> {
    let available = r.budget.geometry;
    let (work, visits) = (MAX_NODES.min(available), MAX_OUTLINE_VISITS.min(available));
    let document = work < MAX_NODES || visits < MAX_OUTLINE_VISITS;
    let mut budget = OutlineBudget { active: Vec::new(), visits, work, failed: false, document };
    let result = bounded_outline(r, id, class, world, &mut budget);
    // Work and visits are counted apart within one outline, but both come out of what the
    // document has left: an outline that fits each limit alone may not fit both together.
    let used = (work - budget.work).saturating_add(visits - budget.visits);
    let Some(left) = available.checked_sub(used) else {
        r.budget.geometry = 0;
        if !budget.failed {
            r.warn(DOCUMENT_LIMIT);
        }
        return None;
    };
    r.budget.geometry = left;
    result
}

fn bounded_outline(r: &mut Reader, id: ObjId, class: Tag, world: Affine, budget: &mut OutlineBudget) -> Option<(Path, bool)> {
    if budget.active.contains(&id) {
        budget.fail(r, "a compound outline that contains itself")?;
    }
    if budget.active.len() >= MAX_OUTLINE_DEPTH {
        budget.fail(r, "compound outlines nested deeper than 128 levels")?;
    }
    if budget.visits == 0 {
        let warning = if budget.document { DOCUMENT_LIMIT } else { "compound outlines exceeding the operand visit limit" };
        budget.fail(r, warning)?;
    }
    budget.visits -= 1;
    budget.active.push(id);
    let result = outline_inner(r, id, class, world, budget);
    // The popped value is our own stack marker, and is no longer needed.
    let _ = budget.active.pop();
    result
}

fn outline_inner(r: &mut Reader, id: ObjId, class: Tag, world: Affine, budget: &mut OutlineBudget) -> Option<(Path, bool)> {
    let s = r.s;
    match &class.0.to_be_bytes() {
        b"PCrv" | b"TxtC" => {
            let crvs = s.obj(id, b"Crvs").or_else(|| s.obj(id, b"MCrM").and_then(|m| s.obj(m, b"Crvs")))?;
            let path = curves(r, crvs, budget)?;
            budget.path(r, &path)?;
            let multi = path.subpaths.len() > 1;
            Some((path, multi))
        }
        b"Comp" => {
            // One path of all the operands' contours in the compound's space, filled even-odd: this
            // matches add and subtract operands in every public sample; a true union of overlapping
            // added operands would differ, and is reported.
            let mut path = Path::default();
            let mut extents = Vec::new();
            for c in s.objs(id, b"Chld") {
                let local = s.floats::<6>(c, b"Xfrm").map(Affine::from_xfrm).unwrap_or(Affine::IDENTITY);
                let class = s.class(c)?;
                if s.enumeration(c, b"ComO").is_some_and(|(op, _)| op != 0 && op != 2) {
                    r.warn("compound shapes that intersect or exclude (imported as add)");
                }
                let child_world = local.then(world);
                if !child_world.is_finite() {
                    budget.fail(r, "a compound operand with an invalid transform")?;
                }
                if let Some((mut p, _)) = bounded_outline(r, c, class, child_world, budget) {
                    // Charge before transforming or extending. Transform the owned path in place
                    // so nested compounds do not make an additional copy of every contour.
                    budget.path(r, &p)?;
                    for subpath in &mut p.subpaths {
                        subpath.start = local.apply(subpath.start);
                        for segment in &mut subpath.segments {
                            *segment = segment.map(|point| local.apply(point));
                        }
                    }
                    extents.extend(extent(&p));
                    path.subpaths.extend(p.subpaths);
                } else if budget.failed {
                    // Never present a partial compound as complete after a cycle or budget limit.
                    return None;
                } else {
                    r.warn("compound shapes with a part that could not be read (imported without it)");
                }
            }
            if partly_overlap(&extents) {
                r.warn("compound shapes whose parts overlap (where they overlap, filled even-odd)");
            }
            Some((path, true))
        }
        _ => {
            let (shape, box_owner) = match s.obj(id, b"Shpe") {
                Some(sh) => (sh, id),
                None => {
                    let master = s.obj(id, b"ShpM")?;
                    (s.obj(master, b"Shpe")?, master)
                }
            };
            let b = s.floats::<4>(box_owner, b"ShpB")?;
            let path = crate::shapes::shape(r, shape, b, world)?;
            budget.path(r, &path)?;
            Some((path, false))
        }
    }
}

/// `PCvD.Data`: positional `[u8, u32 count, then per subpath: bool closed, 18-byte records]`.
/// A record is (f64 x, f64 y, u8 kind, u8 role): role 0 is an anchor, 1 the out-handle of the
/// anchor before it, 2 the in-handle of the anchor after it. A closed subpath repeats its first
/// anchor at the end. `CnrD` live corners are rounded on the stored polyline.
fn curves(r: &mut Reader, crvs: ObjId, budget: &mut OutlineBudget) -> Option<Path> {
    let s = r.s;
    let data = s.obj(crvs, b"Data")?;
    let mut fields = s.positional(data);
    fields.next()?;
    let count = match fields.next()? {
        Value::UInt(n) => usize::try_from(*n).ok()?,
        _ => return None,
    };
    budget.spend(r, count)?;
    let corners = s.obj(crvs, b"CnrD").and_then(|c| corner_radii(s.positional(c).collect())).unwrap_or_default();
    // Indexed once, so each anchor finds its radius without going through all of them.
    let corners = corner_index(r, &corners, budget)?;
    let mut path = Path::default();
    let mut seen = 0usize;
    for index in 0..count {
        let closed = match fields.next()? {
            Value::Bool(b) => *b,
            _ => return None,
        };
        let Value::Array(records) = fields.next()? else { return None };
        seen = seen.checked_add(records.len())?;
        if seen > MAX_NODES {
            budget.fail(r, "curves with more than four million nodes")?;
        }
        budget.spend(r, records.len())?;
        let anchors = anchors(records)?;
        let radii = if index == 0 { corners.as_ref() } else { None };
        if let Some(sp) = subpath(&anchors, closed, radii) {
            path.subpaths.push(sp);
        }
    }
    if corners.is_some() && count > 1 {
        r.warn("rounded corners on curves with several subpaths (only the first is rounded)");
    }
    Some(path)
}

struct Anchor {
    p: Point,
    inh: Option<Point>,
    out: Option<Point>,
    /// Index of the anchor's record (live corners refer to records).
    record: usize,
}

fn record(v: &Value) -> Option<(Point, u8)> {
    let Value::Bytes(b) = v else { return None };
    if b.len() != 18 {
        return None;
    }
    let x = f64::from_le_bytes(b.get(0..8)?.try_into().ok()?);
    let y = f64::from_le_bytes(b.get(8..16)?.try_into().ok()?);
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some((Point { x, y }, *b.get(17)?))
}

fn anchors(records: &[Value]) -> Option<Vec<Anchor>> {
    let mut out: Vec<Anchor> = Vec::with_capacity(records.len() / 3 + 1);
    let mut pending_in = None;
    for (i, v) in records.iter().enumerate() {
        let (p, role) = record(v)?;
        match role {
            0 => {
                out.push(Anchor { p, inh: pending_in.take(), out: None, record: i });
            }
            1 => {
                // A leading out-handle without an anchor is edit state only.
                if let Some(a) = out.last_mut() {
                    a.out = Some(p);
                }
            }
            2 => pending_in = Some(p),
            _ => return None,
        }
    }
    Some(out)
}

/// The bounding box of a path's points (its control points included), if it has any.
fn extent(path: &Path) -> Option<Rect> {
    let mut points = path.subpaths.iter().flat_map(|s| std::iter::once(s.start).chain(s.segments.iter().flatten().copied()));
    let first = points.next()?;
    let start = Rect { x0: first.x, y0: first.y, x1: first.x, y1: first.y };
    Some(points.fold(start, |b, p| Rect { x0: b.x0.min(p.x), y0: b.y0.min(p.y), x1: b.x1.max(p.x), y1: b.y1.max(p.y) }))
}

/// Pairs of a compound's operands compared for overlap, at most (a million: more than a thousand
/// operands are checked in full).
const MAX_OVERLAP_CHECKS: usize = 1 << 20;

/// Whether two of the compound's operands overlap without one lying inside the other. Even-odd
/// filling is exact for apart operands and for holes inside another (subtract); where added
/// operands overlap it leaves out what a union fills. Judged by their boxes, so it can also report
/// operands that only come close.
fn partly_overlap(extents: &[Rect]) -> bool {
    let inside = |a: &Rect, b: &Rect| a.x0 >= b.x0 && a.y0 >= b.y0 && a.x1 <= b.x1 && a.y1 <= b.y1;
    let apart = |a: &Rect, b: &Rect| a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0;
    let mut checks = 0usize;
    for (i, a) in extents.iter().enumerate() {
        for b in extents.iter().skip(i + 1) {
            checks += 1;
            if checks > MAX_OVERLAP_CHECKS {
                return false;
            }
            if !apart(a, b) && !inside(a, b) && !inside(b, a) {
                return true;
            }
        }
    }
    false
}

/// The largest radius of each corner by its record index; `None` if there are none.
fn corner_index(r: &mut Reader, radii: &[(usize, f64)], budget: &mut OutlineBudget) -> Option<Option<HashMap<usize, f64>>> {
    if radii.is_empty() {
        return Some(None);
    }
    budget.spend(r, radii.len())?;
    let mut index = HashMap::with_capacity(radii.len());
    for &(record, radius) in radii {
        let r = index.entry(record).or_insert(0.0f64);
        *r = r.max(radius);
    }
    Some(Some(index))
}

fn subpath(anchors: &[Anchor], closed: bool, radii: Option<&HashMap<usize, f64>>) -> Option<SubPath> {
    let first = anchors.first()?;
    if let Some(radii) = radii {
        let corner = |a: &Anchor| radii.get(&a.record).copied().unwrap_or(0.0);
        let polyline = anchors.iter().all(|a| a.inh.is_none_or(|h| h == a.p) && a.out.is_none_or(|h| h == a.p));
        if polyline {
            let mut pts: Vec<(Point, f64)> = anchors.iter().map(|a| (a.p, corner(a))).collect();
            // A closed subpath repeats its first anchor; its radius may be on either copy.
            if closed
                && pts.len() > 1
                && pts.first().map(|p| p.0) == pts.last().map(|p| p.0)
                && let Some((_, r)) = pts.pop()
                && let Some(f) = pts.first_mut()
            {
                f.1 = f.1.max(r);
            }
            return Some(crate::shapes::fillet(&pts, closed));
        }
    }
    let segments = anchors
        .windows(2)
        .filter_map(|w| {
            let [a, b] = w else { return None };
            Some([a.out.unwrap_or(a.p), b.inh.unwrap_or(b.p), b.p])
        })
        .collect();
    Some(SubPath { start: first.p, segments, closed })
}

/// `CnrD`: positional `[u8, i32[] record indices, f64[] radii, u8[] types]`.
fn corner_radii(fields: Vec<&Value>) -> Option<Vec<(usize, f64)>> {
    let (Some(Value::Array(idx)), Some(Value::Array(rad))) = (fields.get(1), fields.get(2)) else { return None };
    Some(
        idx.iter()
            .zip(rad)
            .filter_map(|(i, r)| match (i, r) {
                (Value::Int(i), Value::Float(r)) if r.is_finite() && *r > 0.0 => Some((usize::try_from(*i).ok()?, *r)),
                _ => None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::synth::{self, F, Method, tag};

    /// Many nodes sharing one large outline each pay for expanding it, out of one budget for the
    /// whole document: a document can't multiply its geometry by linking one curve many times.
    #[test]
    fn outlines_share_one_budget_for_the_whole_document() {
        let star = F::Def(
            100,
            vec![Tag::of(b"ShpN")],
            vec![
                (tag(b"ShpB"), F::F64s(vec![0.0, 0.0, 10.0, 20.0])),
                (tag(b"Shpe"), F::Def(101, vec![tag(b"ShSt")], vec![(tag(b"Pnts"), F::I32(100))])),
            ],
        );
        let data = synth::stream(&[(tag(b"Defs"), F::Shared(vec![star]))]);
        let bytes = synth::container(&[("doc.dat", &data, Method::Zlib)], None);
        let mut archive = crate::Archive::open(&bytes, crate::Limits::default()).unwrap();
        let doc = archive.read("doc.dat").unwrap();
        let s = crate::stream::parse(&doc).unwrap();
        let node = s.objects.iter().position(|o| o.class == Tag::of(b"ShpN")).unwrap();
        let mut r = Reader::new(&s, &mut archive, Affine::IDENTITY, 0);
        let outline = |r: &mut Reader| super::outline(r, node, Tag::of(b"ShpN"), Affine::IDENTITY);

        let (path, _) = outline(&mut r).unwrap();
        let cost = crate::model::Budget::FULL.geometry - r.budget.geometry;
        assert!(cost > path.subpaths[0].segments.len(), "an outline pays at least for its segments ({cost})");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);

        // Room for three more copies, not four.
        r.budget.geometry = 3 * cost + cost / 2;
        for _ in 0..3 {
            assert!(outline(&mut r).is_some());
        }
        assert!(outline(&mut r).is_none(), "the fourth copy is over the document's budget");
        assert!(r.warnings.contains_key(DOCUMENT_LIMIT), "{:?}", r.warnings);
        assert!(outline(&mut r).is_none());

        // An outline's work and its visits come out of one remainder: exactly its cost fits,
        // one less does not, though its work or its visits alone would.
        let mut fits = |left: usize| {
            let mut r = Reader::new(&s, &mut archive, Affine::IDENTITY, 0);
            r.budget.geometry = left;
            (outline(&mut r).is_some(), r.budget.geometry)
        };
        assert_eq!(fits(cost), (true, 0));
        assert_eq!(fits(cost - 1), (false, 0));
    }

    /// The outline of a compound of `operands` (each an ellipse's box, or `None` for a part
    /// without one), and the warnings reading it gave.
    fn compound(operands: &[Option<[f64; 4]>]) -> (usize, Vec<String>) {
        let parts = operands
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let mut fields = vec![(tag(b"Shpe"), F::Obj(tag(b"ShpE"), vec![]))];
                if let Some(b) = b {
                    fields.push((tag(b"ShpB"), F::F64s(b.to_vec())));
                }
                F::Def(200 + i as u32, vec![tag(b"ShpN")], fields)
            })
            .collect();
        let comp = F::Def(100, vec![tag(b"Comp")], vec![(tag(b"Chld"), F::Shared(parts))]);
        let stream = synth::stream(&[(tag(b"Defs"), F::Shared(vec![comp]))]);
        let bytes = synth::container(&[("doc.dat", &stream, Method::Zlib)], None);
        let mut archive = crate::Archive::open(&bytes, crate::Limits::default()).unwrap();
        let doc = archive.read("doc.dat").unwrap();
        let s = crate::stream::parse(&doc).unwrap();
        let node = s.objects.iter().position(|o| o.class == Tag::of(b"Comp")).unwrap();
        let mut r = Reader::new(&s, &mut archive, Affine::IDENTITY, 0);
        let (path, even_odd) = super::outline(&mut r, node, Tag::of(b"Comp"), Affine::IDENTITY).unwrap();
        assert!(even_odd);
        (path.subpaths.len(), r.warnings.into_keys().collect())
    }

    /// Even-odd filling is what a compound of apart parts, or with holes inside a part, draws;
    /// overlapping parts are filled where they overlap by a union, so that is said. A part that
    /// can't be read is said too, instead of the rest passing for the whole compound.
    #[test]
    fn compounds_report_overlapping_and_unreadable_parts() {
        let overlap = "compound shapes whose parts overlap (where they overlap, filled even-odd)";
        let unreadable = "compound shapes with a part that could not be read (imported without it)";
        let apart = compound(&[Some([0.0, 0.0, 10.0, 10.0]), Some([20.0, 0.0, 30.0, 10.0])]);
        assert_eq!(apart, (2, vec![]));
        let hole = compound(&[Some([0.0, 0.0, 30.0, 30.0]), Some([10.0, 10.0, 20.0, 20.0])]);
        assert_eq!(hole, (2, vec![]));
        let crossing = compound(&[Some([0.0, 0.0, 20.0, 20.0]), Some([10.0, 10.0, 30.0, 30.0])]);
        assert_eq!(crossing, (2, vec![overlap.to_string()]));
        let missing = compound(&[Some([0.0, 0.0, 10.0, 10.0]), None]);
        assert_eq!(missing, (1, vec![unreadable.to_string()]));
    }

    /// A polyline with a radius on every corner finds each corner's radius at once, instead of
    /// going through all the radii for every anchor (60,000 of each took minutes).
    #[test]
    fn many_rounded_corners_cost_what_they_hold() {
        const N: usize = 60_000;
        let record = |i: usize| {
            let mut b = Vec::with_capacity(18);
            b.extend((i as f64 * 10.0).to_le_bytes());
            b.extend((if i.is_multiple_of(2) { 0.0f64 } else { 10.0 }).to_le_bytes());
            b.extend([0, 0]);
            b
        };
        let array = |code: u8, items: Vec<Vec<u8>>| {
            let mut b = vec![0x80 | code];
            b.extend((items.len() as u32).to_le_bytes());
            items.into_iter().for_each(|i| b.extend(i));
            F::Raw(b)
        };
        let data = F::Pos(vec![F::U8(0), F::U32(1), F::Bool(false), F::Records(18, (0..N).map(record).collect())]);
        let corners = F::Pos(vec![
            F::U8(0),
            array(0x07, (0..N).map(|i| (i as i32).to_le_bytes().to_vec()).collect()),
            array(0x0a, (0..N).map(|_| 1.0f64.to_le_bytes().to_vec()).collect()),
            array(0x01, (0..N).map(|_| vec![0]).collect()),
        ]);
        let curve = F::Def(100, vec![tag(b"PCrv")], vec![(tag(b"Crvs"), F::Obj(tag(b"PCvD"), vec![(tag(b"Data"), data), (tag(b"CnrD"), corners)]))]);
        let stream = synth::stream(&[(tag(b"Defs"), F::Shared(vec![curve]))]);
        let bytes = synth::container(&[("doc.dat", &stream, Method::Zlib)], None);
        let mut archive = crate::Archive::open(&bytes, crate::Limits::default()).unwrap();
        let doc = archive.read("doc.dat").unwrap();
        let s = crate::stream::parse(&doc).unwrap();
        let node = s.objects.iter().position(|o| o.class == Tag::of(b"PCrv")).unwrap();
        let mut r = Reader::new(&s, &mut archive, Affine::IDENTITY, 0);

        let started = std::time::Instant::now();
        let (path, _) = super::outline(&mut r, node, Tag::of(b"PCrv"), Affine::IDENTITY).unwrap();
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        // Every inner corner is rounded: a line and an arc for each.
        assert!(path.subpaths[0].segments.len() > N, "{}", path.subpaths[0].segments.len());
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }
}
