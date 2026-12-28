//! Adjust Layout checked against a small model of its own, on generated documents.
//!
//! The model reads the pages before and after a command, lists each page's lines as (kind, old,
//! new) and searches that list for every edge. It shares no code with the adjustment. Where the
//! rules leave a result open the model says so (`None`, [`Near::Unsure`], [`Fills::Open`],
//! [`Tally::open`]) and only the fixed properties are checked: one scale and translation for an
//! object, no shear, hidden and locked objects left alone, pasteboard objects off the pages, one
//! undo step.

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Content, Document, Guide, Item, ItemId, Layer, LayerId, Margins, Orientation, PageId, PageSide, Shape, StoryId};
use designcraft_geom::{Affine, PathData, Point, Rect, shapes};
use serde_json::{Value, json};

use crate::{DocState, Session};

/// Coordinates are at most a few thousand points, so rounding stays far below this.
const TOLERANCE: f64 = 1e-6;
/// Distances this close are equal: a column edge is a quotient, not an exact number.
const EQUAL: f64 = 1e-9;
/// Between [`EQUAL`] and this the rules don't say which side of a limit a value is on.
const VAGUE: f64 = 1e-5;
/// The smallest size an adjustment gives an object (rule 12).
const LEAST: f64 = 0.01;
/// What is this near a page edge is on it: page sizes are rounded.
const ON_EDGE: f64 = 0.01;
/// How far apart two roundings of one page size are.
const HAIR: f64 = 0.0004;
/// Just within [`ON_EDGE`] and just outside it.
const WITHIN: f64 = 0.008;
const OUTSIDE: f64 = 0.012;
/// How near a line an edge must be to keep to it (rule 2).
const ZONE: f64 = 3.0;

// ---- The generator ----

/// Xorshift: the same cases on every run.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut r = Rng((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            r.step();
        }
        r
    }
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.step() >> 16) % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    /// A quarter point between `lo` and `hi`: sums and differences of these are exact.
    fn grid(&mut self, lo: f64, hi: f64) -> f64 {
        lo + 0.25 * self.below(((hi - lo).max(0.0) * 4.0) as usize + 1) as f64
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

// ---- The model: pages and their lines ----

#[derive(Clone, Copy, Debug)]
struct Axis {
    size: f64,
    bleed: (f64, f64),
    margin: (f64, f64),
}

impl Axis {
    /// The margins leave a box.
    fn boxed(&self) -> bool {
        self.margin.0 + self.margin.1 < self.size - TOLERANCE
    }
}

/// A page guide, measured from the page's origin.
#[derive(Clone, Copy, Debug)]
struct Ruler {
    axis: usize,
    at: f64,
    /// Locked itself, or on a locked or Lock Guides layer.
    locked: bool,
}

#[derive(Clone, Debug)]
struct Geo {
    id: PageId,
    spread: usize,
    x: f64,
    axes: [Axis; 2],
    /// Left and right edges from the page's origin; none when the margins leave no box.
    columns: Vec<(f64, f64)>,
    rulers: Vec<Ruler>,
}

impl Geo {
    /// The page with its bleed, in spread coordinates.
    fn bled(&self) -> Rect {
        let [h, v] = self.axes;
        Rect::new(self.x - h.bleed.0, -v.bleed.0, self.x + h.size + h.bleed.1, v.size + v.bleed.1)
    }
    /// Where this axis has lines, from the page's origin.
    fn spots(&self, axis: usize) -> Vec<f64> {
        let a = self.axes[axis];
        let mut out = vec![-a.bleed.0, 0.0, a.size, a.size + a.bleed.1];
        if a.boxed() {
            out.extend([a.margin.0, a.size - a.margin.1]);
        }
        if axis == 0 {
            out.extend(self.columns.iter().flat_map(|c| [c.0, c.1]));
        }
        out.extend(self.rulers.iter().filter(|r| r.axis == axis).map(|r| r.at));
        out
    }
}

/// The document's pages, in order.
fn geos(d: &Document) -> Vec<Geo> {
    let [top, bottom, inside, outside] = d.settings.bleed;
    let mut out = Vec::new();
    for (spread, sp) in d.spreads.iter().enumerate() {
        for p in &sp.pages {
            let m = p.margins;
            let left = p.side == PageSide::Left;
            let across = Axis {
                size: p.width,
                bleed: if left { (outside, inside) } else { (inside, outside) },
                margin: if left { (m.outside, m.inside) } else { (m.inside, m.outside) },
            };
            let down = Axis { size: p.height, bleed: (top, bottom), margin: (m.top, m.bottom) };
            let mut columns = Vec::new();
            if across.boxed() {
                let n = f64::from(p.columns.count);
                let w = (across.size - across.margin.0 - across.margin.1 - p.columns.gutter * (n - 1.0)) / n;
                for i in 0..p.columns.count {
                    let x = across.margin.0 + f64::from(i) * (w + p.columns.gutter);
                    columns.push((x, x + w));
                }
            }
            let rulers = p
                .guides
                .iter()
                .map(|g| {
                    let vertical = g.orientation == Orientation::Vertical;
                    Ruler {
                        axis: usize::from(!vertical),
                        at: if vertical { g.position - p.x } else { g.position },
                        locked: g.locked || d.layers.iter().any(|l| Some(l.id) == g.layer && (l.locked || l.lock_guides)),
                    }
                })
                .collect();
            out.push(Geo { id: p.id, spread, x: p.x, axes: [across, down], columns, rulers });
        }
    }
    out
}

/// In order of preference where lines coincide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Guide,
    Column,
    Margin,
    Bleed,
    PageEdge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Lo,
    Hi,
}

#[derive(Clone, Copy, Debug)]
struct Line {
    kind: Kind,
    side: Side,
    /// Which column, for column edges.
    column: usize,
    old: f64,
    new: f64,
}

impl Line {
    fn new(kind: Kind, side: Side, old: f64, new: f64) -> Self {
        Line { kind, side, column: 0, old, new }
    }
    fn shift(&self) -> f64 {
        self.new - self.old
    }
}

/// One axis of a page: its lines, from the page's origin.
#[derive(Clone, Debug)]
struct Table {
    /// The page's origin before and after.
    origin: (f64, f64),
    /// The page's size before and after.
    size: (f64, f64),
    lines: Vec<Line>,
    /// The lines the map M goes through (rule 8), in order.
    knots: Vec<(f64, f64)>,
    /// The column counts, when they differ.
    recount: Option<(usize, usize)>,
    new_columns: Vec<(f64, f64)>,
}

/// The column that takes the place of column `j` of `n` among `m` (rule 18).
fn recounted(j: usize, n: usize, m: usize) -> usize {
    (j * m / n).min(m - 1)
}

fn table(old: &Geo, new: &Geo, axis: usize, ignore_locks: bool) -> Table {
    let (o, n) = (old.axes[axis], new.axes[axis]);
    // A bleed of zero is no line.
    let mut lines = Vec::new();
    if o.bleed.0 > 0.0 {
        lines.push(Line::new(Kind::Bleed, Side::Lo, -o.bleed.0, -n.bleed.0));
    }
    lines.push(Line::new(Kind::PageEdge, Side::Lo, 0.0, 0.0));
    let mut replaced = Vec::new();
    let mut recount = None;
    if o.boxed() {
        lines.push(Line::new(Kind::Margin, Side::Lo, o.margin.0, n.margin.0));
        let (from, to) = (old.columns.len(), new.columns.len());
        // One column has no guides of its own.
        if axis == 0 && from > 1 && to > 0 {
            if from != to {
                recount = Some((from, to));
            }
            for (j, c) in old.columns.iter().enumerate() {
                let target = new.columns[recounted(j, from, to)];
                let edges = [
                    Line { column: j, ..Line::new(Kind::Column, Side::Lo, c.0, target.0) },
                    Line { column: j, ..Line::new(Kind::Column, Side::Hi, c.1, target.1) },
                ];
                if from == to { lines.extend(edges) } else { replaced.extend(edges) }
            }
        }
        lines.push(Line::new(Kind::Margin, Side::Hi, o.size - o.margin.1, n.size - n.margin.1));
    }
    lines.push(Line::new(Kind::PageEdge, Side::Hi, o.size, n.size));
    if o.bleed.1 > 0.0 {
        lines.push(Line::new(Kind::Bleed, Side::Hi, o.size + o.bleed.1, n.size + n.bleed.1));
    }
    let knots = lines.iter().map(|l| (l.old, l.new)).collect();
    lines.extend(replaced);
    let origin = if axis == 0 { (old.x, new.x) } else { (0.0, 0.0) };
    let mut t = Table { origin, size: (o.size, n.size), lines, knots, recount, new_columns: new.columns.clone() };
    let mut guides = Vec::new();
    for (was, is) in old.rulers.iter().zip(&new.rulers).filter(|(was, _)| was.axis == axis) {
        // The guides are checked on their own; where the model can't tell, objects go by where
        // the guide went.
        guides.push(Line::new(Kind::Guide, Side::Lo, was.at, ruler_target(&t, was, ignore_locks).unwrap_or(is.at)));
    }
    t.lines.extend(guides);
    t
}

/// The map M (rule 8). `None` at lines that coincided and went different ways.
fn through(knots: &[(f64, f64)], x: f64) -> Option<f64> {
    let mut near = knots.iter().filter(|k| (k.0 - x).abs() < VAGUE).map(|k| k.1 - k.0);
    if let Some(first) = near.next()
        && near.any(|shift| (shift - first).abs() > EQUAL)
    {
        return None;
    }
    let (first, last) = (knots.first()?, knots.last()?);
    if x <= first.0 {
        return Some(x + first.1 - first.0);
    }
    if x >= last.0 {
        return Some(x + last.1 - last.0);
    }
    knots
        .windows(2)
        .find(|w| w[0].0 <= x && x <= w[1].0 && w[1].0 - w[0].0 > EQUAL)
        .map(|w| w[0].1 + (x - w[0].0) * (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
}

/// Whether something `by` away from a page edge is on it. `None`: too close to the limit to say.
fn on_page_edge(by: f64) -> Option<bool> {
    let by = by.abs();
    ((by - ON_EDGE).abs() > VAGUE).then_some(by < ON_EDGE)
}

/// Where a ruler guide goes on its page (rule 11). A locked one stays, unless locks are ignored.
fn ruler_target(t: &Table, r: &Ruler, ignore_locks: bool) -> Option<f64> {
    if r.locked && !ignore_locks {
        return Some(r.at);
    }
    // A guide on a page edge stays on it, as far off it as it was.
    for (old, new) in [(0.0, 0.0), t.size] {
        if on_page_edge(r.at - old)? {
            return Some(new + (r.at - old));
        }
    }
    let on = |l: &&Line| l.kind != Kind::Guide && (l.old - r.at).abs() <= EQUAL;
    let lines: Vec<&Line> = t.lines.iter().filter(on).filter(|l| t.recount.is_none() || l.kind != Kind::Column).collect();
    let Some(kind) = lines.iter().map(|l| l.kind).min() else {
        // A guide on a column edge that has no successor: rules 11 and 18 disagree.
        let on_column = t.lines.iter().any(|l| l.kind == Kind::Column && (l.old - r.at).abs() < VAGUE);
        return if on_column && t.recount.is_some() { None } else { through(&t.knots, r.at) };
    };
    let mut shifts = lines.iter().filter(|l| l.kind == kind).map(|l| l.shift());
    let first = shifts.next()?;
    shifts.all(|s| (s - first).abs() <= EQUAL).then_some(r.at + first)
}

enum Near {
    Free,
    On(Line),
    /// The rules don't decide which line, or whether any.
    Unsure,
}

/// The line an object's edge on `side` keeps to (rule 10).
fn nearest(lines: &[Line], x: f64, side: Side) -> Near {
    let mut within = Vec::new();
    for l in lines {
        let d = (x - l.old).abs();
        if d <= ZONE + EQUAL {
            within.push((d, *l));
        } else if d < ZONE + VAGUE {
            return Near::Unsure;
        }
    }
    if within.is_empty() {
        return Near::Free;
    }
    let best = within.iter().map(|(d, _)| *d).fold(f64::INFINITY, f64::min);
    let rank = |l: &Line| (l.kind, l.kind == Kind::Column && l.side != side);
    let tied: Vec<Line> = within.iter().filter(|(d, _)| *d <= best + EQUAL).map(|(_, l)| *l).collect();
    let Some(top) = tied.iter().min_by_key(|l| rank(l)).copied() else { return Near::Unsure };
    let other_way = |l: &Line| (l.shift() - top.shift()).abs() > EQUAL;
    if tied.iter().any(|l| rank(l) == rank(&top) && other_way(l))
        || within.iter().any(|(d, l)| *d > best + EQUAL && *d < best + VAGUE && other_way(l))
    {
        return Near::Unsure;
    }
    Near::On(top)
}

#[derive(Clone, Copy, Debug)]
struct Placed {
    lo: f64,
    hi: f64,
    /// Which edges keep to a line.
    on: (bool, bool),
    /// The size was too small to take (rule 12).
    collapsed: bool,
}

/// Whether an object has both edges of an axis on page edges.
enum Fills {
    No,
    /// It does, and keeps them there: where they go.
    At(f64, f64),
    /// Too close to the limit to say.
    Open,
}

/// An object with both edges on the two edges of a page, or on the outer ones of pages side by side,
/// keeps them there, each as far off its page edge as it was, also when the pages change places.
/// `pages`: the edges of each page before and after, from left to right as they were before.
fn fills(at: (f64, f64), pages: &[[(f64, f64); 2]]) -> Fills {
    let mut open = false;
    for (i, [first, _]) in pages.iter().enumerate() {
        for (j, [last, _]) in pages.iter().enumerate().skip(i) {
            let off = (at.0 - first.0, at.1 - last.1);
            match (on_page_edge(off.0), on_page_edge(off.1)) {
                (Some(true), Some(true)) => {
                    let now = pages[i..=j].iter().map(|[_, now]| *now);
                    let (lo, hi) = now.fold((f64::INFINITY, f64::NEG_INFINITY), |a, b| (a.0.min(b.0), a.1.max(b.1)));
                    return Fills::At(lo + off.0, hi + off.1);
                }
                (Some(false), _) | (_, Some(false)) => {}
                _ => open = true,
            }
        }
    }
    if open { Fills::Open } else { Fills::No }
}

/// The map M of a page, in spread coordinates.
fn mapped(t: &Table, x: f64) -> Option<f64> {
    through(&t.knots, x - t.origin.0).map(|v| v + t.origin.1)
}

/// The new edges of an extent, and which of them keep to a line.
type Edges = (Option<f64>, Option<f64>, (bool, bool));

/// Where rules 10 and 18 put the edges of an extent. An edge without an answer is `None` in it.
fn aligned(at: (f64, f64), edges: [&Table; 2]) -> Option<Edges> {
    let near = [nearest(&edges[0].lines, at.0 - edges[0].origin.0, Side::Lo), nearest(&edges[1].lines, at.1 - edges[1].origin.0, Side::Hi)];
    let along = |t: &Table, n: &Near, x: f64| match n {
        Near::Unsure => None,
        Near::Free => mapped(t, x),
        Near::On(l) => Some(x - t.origin.0 + l.shift() + t.origin.1),
    };
    if near.iter().any(|n| matches!(n, Near::Unsure)) {
        return None;
    }
    let on = (matches!(near[0], Near::On(_)), matches!(near[1], Near::On(_)));
    let (mut lo, mut hi) = (along(edges[0], &near[0], at.0), along(edges[1], &near[1], at.1));
    if let [Near::On(p), Near::On(q)] = &near
        && p.kind == Kind::Column
        && q.kind == Kind::Column
        && (edges[0].recount.is_some() || edges[1].recount.is_some())
    {
        let t = edges[0];
        let one_page = t.origin == edges[1].origin;
        if !(one_page && p.column == q.column && p.side == q.side) {
            // An object across whole columns keeps its number of columns. Any other pair of column
            // edges, and a span that no longer fits from its new column, is left open.
            if !one_page || p.side != Side::Lo || q.side != Side::Hi || q.column < p.column {
                return None;
            }
            let (n, m) = t.recount?;
            let first = recounted(p.column, n, m);
            let span = (q.column - p.column + 1).min(m);
            if first + span > m {
                return None;
            }
            lo = Some(at.0 - t.origin.0 - p.old + t.new_columns[first].0 + t.origin.1);
            hi = Some(at.1 - t.origin.0 - q.old + t.new_columns[first + span - 1].1 + t.origin.1);
        }
    }
    Some((lo, hi, on))
}

/// Where rules 10, 12 and 18 put an extent `at`, in spread coordinates. `edges` are the tables its
/// two edges go by, when the rules say which; `centre` is its page's.
fn place(at: (f64, f64), fills: &Fills, edges: [Option<&Table>; 2], centre: &Table) -> Option<Placed> {
    let (lo, hi, on) = match *fills {
        Fills::Open => return None,
        Fills::At(lo, hi) => (Some(lo), Some(hi), (true, true)),
        Fills::No => aligned(at, [edges[0]?, edges[1]?])?,
    };
    let size = at.1 - at.0;
    let middle = (at.0 + at.1) / 2.0;
    if size < LEAST {
        let lo = match on {
            (true, true) if (lo? - (hi? - size)).abs() > EQUAL => return None,
            (true, _) => lo?,
            (false, true) => hi? - size,
            (false, false) => mapped(centre, middle)? - size / 2.0,
        };
        return Some(Placed { lo, hi: lo + size, on, collapsed: false });
    }
    let (lo, hi) = (lo?, hi?);
    if (hi - lo - LEAST).abs() < VAGUE {
        return None;
    }
    if hi - lo > LEAST {
        return Some(Placed { lo, hi, on, collapsed: false });
    }
    let (lo, hi) = match on {
        (true, false) => (lo, lo + size),
        (false, true) => (hi - size, hi),
        _ => {
            let c = (lo + hi) / 2.0;
            if on == (false, false) && (mapped(centre, middle)? - c).abs() > EQUAL {
                return None;
            }
            (c - size / 2.0, c + size / 2.0)
        }
    };
    Some(Placed { lo, hi, on, collapsed: true })
}

// ---- Comparing a document before and after ----

/// An object that isn't a group: the points of its outline in spread coordinates.
struct Leaf {
    name: String,
    locked: bool,
    points: Vec<Point>,
}

fn leaves(it: &Item) -> Vec<Leaf> {
    fn collect(it: &Item, outer: Affine, locked: bool, out: &mut Vec<Leaf>) {
        let xf = outer * it.xf;
        if it.is_group() {
            for c in it.children() {
                collect(c, xf, locked || c.locked, out);
            }
        } else {
            let points = it.path.subpaths.iter().flat_map(|s| &s.anchors).flat_map(|a| [xf * a.p, xf * a.h_in, xf * a.h_out]).collect();
            out.push(Leaf { name: it.name.clone(), locked, points });
        }
    }
    let mut out = Vec::new();
    collect(it, Affine::IDENTITY, false, &mut out);
    out
}

/// The box around the points. The generated shapes' handles lie inside it.
fn hull<'a>(points: impl Iterator<Item = &'a Point>) -> Rect {
    let start = Rect::new(f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    points.fold(start, |r, p| Rect { x0: r.x0.min(p.x), y0: r.y0.min(p.y), x1: r.x1.max(p.x), y1: r.y1.max(p.y) })
}

/// `a` lies over `b` by more than `by` on both axes. A line has no thickness and still counts.
fn over(a: Rect, b: Rect, by: f64) -> bool {
    a.x0 < b.x1 - by && a.x1 > b.x0 + by && a.y0 < b.y1 - by && a.y1 > b.y0 + by
}

fn apart(a: Rect, b: Rect, by: f64) -> bool {
    a.x0 > b.x1 + by || a.x1 < b.x0 - by || a.y0 > b.y1 + by || a.y1 < b.y0 - by
}

fn shifted(was: &Leaf, is: &Leaf, dx: f64, dy: f64) -> bool {
    was.points.iter().zip(&is.points).all(|(a, b)| (a.x + dx - b.x).abs() < TOLERANCE && (a.y + dy - b.y).abs() < TOLERANCE)
}

/// The scale and translation that take every `old` value to its `new` one.
fn fit(old: &[f64], new: &[f64]) -> Option<(f64, f64)> {
    let lo = (0..old.len()).min_by(|a, b| old[*a].total_cmp(&old[*b]))?;
    let hi = (0..old.len()).max_by(|a, b| old[*a].total_cmp(&old[*b]))?;
    let span = old[hi] - old[lo];
    let s = if span < TOLERANCE { 1.0 } else { (new[hi] - new[lo]) / span };
    let t = new[lo] - s * old[lo];
    old.iter().zip(new).all(|(o, n)| (s * o + t - n).abs() < TOLERANCE).then_some((s, t))
}

fn same_lines(a: &Geo, b: &Geo) -> bool {
    let near = |x: (f64, f64), y: (f64, f64)| (x.0 - y.0).abs() < EQUAL && (x.1 - y.1).abs() < EQUAL;
    (0..2).all(|k| {
        let (o, n) = (a.axes[k], b.axes[k]);
        (o.size - n.size).abs() < EQUAL && near(o.bleed, n.bleed) && (!o.boxed() || near(o.margin, n.margin))
    }) && (a.columns.len() < 2 || a.columns.len() == b.columns.len() && a.columns.iter().zip(&b.columns).all(|(x, y)| near(*x, *y)))
}

/// Whether the command changed anything about the page: its size, bleed, margins or columns.
fn touched(a: &Geo, b: &Geo) -> bool {
    let near = |x: (f64, f64), y: (f64, f64)| (x.0 - y.0).abs() < EQUAL && (x.1 - y.1).abs() < EQUAL;
    let moved = |(o, n): (&Axis, &Axis)| (o.size - n.size).abs() >= EQUAL || !near(o.bleed, n.bleed) || !near(o.margin, n.margin);
    a.axes.iter().zip(&b.axes).any(moved) || a.columns.len() != b.columns.len() || a.columns.iter().zip(&b.columns).any(|(x, y)| !near(*x, *y))
}

/// How many the model is sure of, and how many more it can't decide.
#[derive(Clone, Copy, Debug, Default)]
struct Tally {
    sure: u64,
    open: u64,
}

impl Tally {
    fn add(&mut self, found: Option<bool>, n: u64) {
        match found {
            Some(true) => self.sure += n,
            Some(false) => {}
            None => self.open += n,
        }
    }
    fn allows(&self, n: u64) -> bool {
        n >= self.sure && n <= self.sure + self.open
    }
}

/// How many locked objects a group holds, each counted with what is in it.
fn locked_members(it: &Item) -> u64 {
    it.children().iter().map(|c| if c.locked { 1 } else { locked_members(c) }).sum()
}

/// What the size of text follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fonts {
    Kept,
    PageSize,
    MarginBox,
}

impl Fonts {
    fn asked(cmd: &str, params: &Value) -> Self {
        match (params["adjustFontSize"].as_bool(), cmd) {
            (Some(true), "layout.marginsAndColumns") => Fonts::MarginBox,
            (Some(true), _) => Fonts::PageSize,
            _ => Fonts::Kept,
        }
    }
    /// The factor for text on a page: the root of the change in area.
    fn factor(self, old: &Geo, new: &Geo) -> f64 {
        let area = |g: &Geo| -> f64 {
            let sides = g.axes.map(|a| if self == Fonts::MarginBox { a.size - a.margin.0 - a.margin.1 } else { a.size });
            sides[0] * sides[1]
        };
        if self == Fonts::Kept { 1.0 } else { (area(new) / area(old)).sqrt() }
    }
}

/// The sizes of a story of one paragraph, run by run.
fn text_sizes(d: &Document, story: StoryId) -> Vec<f64> {
    let Some(st) = d.story(story) else { return Vec::new() };
    let Some(para) = st.paras.first() else { return Vec::new() };
    let (_, base) = d.styles.resolve_para(para);
    st.runs().filter(|(r, _)| !r.is_empty()).map(|(_, f)| d.styles.resolve_char(&base, f).size).collect()
}

struct Check<'a> {
    before: &'a Document,
    after: &'a Document,
    ignore_locks: bool,
    fonts: Fonts,
    old: Vec<Geo>,
    /// The same pages after the command, in the order of `old`.
    new: Vec<Geo>,
    tables: Vec<[Table; 2]>,
    /// Pages whose lines went elsewhere: what is on the others only follows its page.
    changed: Vec<bool>,
    /// Pages the command changed in any way: what is left alone on them is counted.
    touched: Vec<bool>,
    /// Every top-level object after the command and its spread.
    now: HashMap<ItemId, (usize, Arc<Item>)>,
    /// Extents the model placed.
    exact: usize,
    cleared: Tally,
    moved: Tally,
    resized: Tally,
    scaled_text: Tally,
    kept_hidden: Tally,
    kept_locked: Tally,
}

impl<'a> Check<'a> {
    fn new(before: &'a Document, after: &'a Document, ignore_locks: bool, fonts: Fonts) -> Result<Self, String> {
        let old = geos(before);
        let mut by_id: HashMap<PageId, Geo> = geos(after).into_iter().map(|g| (g.id, g)).collect();
        let new: Vec<Geo> = old.iter().filter_map(|g| by_id.remove(&g.id)).collect();
        if new.len() != old.len() || !by_id.is_empty() || old.iter().zip(&new).any(|(a, b)| a.rulers.len() != b.rulers.len()) {
            return Err("pages or guides came or went".into());
        }
        let tables = old.iter().zip(&new).map(|(a, b)| [table(a, b, 0, ignore_locks), table(a, b, 1, ignore_locks)]).collect();
        let changed = old.iter().zip(&new).map(|(a, b)| !same_lines(a, b)).collect();
        let touched = old.iter().zip(&new).map(|(a, b)| touched(a, b)).collect();
        let now = after.spreads.iter().enumerate().flat_map(|(si, sp)| sp.items.iter().map(move |it| (it.id, (si, it.clone())))).collect();
        Ok(Check {
            before,
            after,
            ignore_locks,
            fonts,
            old,
            new,
            tables,
            changed,
            touched,
            now,
            exact: 0,
            cleared: Tally::default(),
            moved: Tally::default(),
            resized: Tally::default(),
            scaled_text: Tally::default(),
            kept_hidden: Tally::default(),
            kept_locked: Tally::default(),
        })
    }

    /// The pages of spread `si` before the command.
    fn pages_of(&self, si: usize) -> Vec<usize> {
        (0..self.old.len()).filter(|&i| self.old[i].spread == si).collect()
    }

    /// The page an object with its centre at `x` belongs to; `None` close to where two meet.
    fn owner(&self, si: usize, x: f64) -> Option<usize> {
        let gap = |i: usize| (self.old[i].x - x).max(x - self.old[i].x - self.old[i].axes[0].size).max(0.0);
        let mut pages = self.pages_of(si);
        pages.sort_by(|a, b| gap(*a).total_cmp(&gap(*b)));
        let clear = pages.get(1).is_none_or(|&second| gap(second) - gap(pages[0]) >= 0.5);
        pages.first().copied().filter(|_| clear)
    }

    fn edge_table(&self, page: usize, x: f64, side: Side) -> Option<&Table> {
        self.edge_page(page, x, side).map(|i| &self.tables[i][0])
    }

    /// Whether `x` is over page `i` and its bleed, or on one of its edges.
    fn at_page(&self, i: usize, x: f64) -> Option<bool> {
        let (g, bled) = (&self.old[i], self.old[i].bled());
        if x >= bled.x0 - EQUAL && x <= bled.x1 + EQUAL {
            return Some(true);
        }
        Some(on_page_edge(x - g.x)? || on_page_edge(x - g.x - g.axes[0].size)?)
    }

    /// The page an upright edge at `x` goes by: its object's, when it is over that or on one of its
    /// edges. Else, where two pages touch, the one on the object's side; elsewhere the page it is
    /// over or the nearest one, in the middle of a gap the one to the right. The page of the left
    /// edge, the object's own and that of the right edge stand in this order before and after: a page
    /// that breaks it, or doesn't stay beside the object's, gives way to the object's own.
    fn edge_page(&self, page: usize, x: f64, side: Side) -> Option<usize> {
        let pages = self.pages_of(self.old[page].spread);
        if !pages.iter().any(|&i| i != page && self.new[i].spread == self.new[page].spread) || self.at_page(page, x)? {
            return Some(page);
        }
        let found = self.page_beside(&pages, x, side)?;
        let ahead = |g: &[Geo]| if side == Side::Lo { g[page].x - g[found].x } else { g[found].x - g[page].x };
        if self.new[found].spread != self.new[page].spread || ahead(&self.old) < 0.0 || ahead(&self.new) < 0.0 {
            return Some(page);
        }
        // Beyond the bleed of an outer page that isn't the object's the rules say nothing.
        let ends = |i: usize| (self.old[i].x, self.old[i].x + self.old[i].axes[0].size);
        let outside = pages.iter().all(|&i| x < ends(i).0) || pages.iter().all(|&i| x > ends(i).1);
        if found != page && outside && !self.at_page(found, x)? { None } else { Some(found) }
    }

    /// The page of the spread an edge at `x` is on or nearest to; `None` too close to call.
    fn page_beside(&self, pages: &[usize], x: f64, side: Side) -> Option<usize> {
        let ends = |i: usize| (self.old[i].x, self.old[i].x + self.old[i].axes[0].size);
        for &left in pages {
            for &right in pages {
                if left != right && (ends(left).1 - ends(right).0).abs() <= EQUAL && on_page_edge(x - ends(left).1)? {
                    return Some(if side == Side::Hi { left } else { right });
                }
            }
        }
        let away = |i: usize| (ends(i).0 - x).max(x - ends(i).1).max(0.0);
        let least = pages.iter().map(|&i| away(i)).fold(f64::INFINITY, f64::min);
        if pages.iter().any(|&i| away(i) > least + EQUAL && away(i) < least + VAGUE) {
            return None;
        }
        pages.iter().copied().filter(|&i| away(i) <= least + EQUAL).max_by(|&a, &b| ends(a).0.total_cmp(&ends(b).0))
    }

    /// The pages stand in another order in their spread.
    fn turned(&self, si: usize) -> bool {
        let pages = self.pages_of(si);
        let before = |g: &[Geo], a: usize, b: usize| g[a].spread == g[b].spread && g[a].x < g[b].x;
        pages.iter().any(|&a| pages.iter().any(|&b| before(&self.old, a, b) && before(&self.new, b, a)))
    }

    /// Whether an object of `page` fills a run of pages across, or the run and the bleed at an end of
    /// the spread, and where that is once the run is no longer whole or in order: over the pages of
    /// it that are on the spread of `page`, into the bleed only where no other page lies beyond.
    fn fills_parted(&self, page: usize, at: (f64, f64)) -> Fills {
        let across = |g: &[Geo], spread: usize| {
            let mut pages: Vec<usize> = (0..g.len()).filter(|&i| g[i].spread == spread).collect();
            pages.sort_by(|&a, &b| g[a].x.total_cmp(&g[b].x));
            pages
        };
        let (old, new) = (across(&self.old, self.old[page].spread), across(&self.new, self.new[page].spread));
        let end = |g: &Geo| g.x + g.axes[0].size;
        // The page edge first, then the edge of the bleed: each before and after.
        let went = |x: f64, lines: [Option<(f64, f64)>; 2]| -> Option<Option<f64>> {
            for (was, is) in lines.into_iter().flatten() {
                if on_page_edge(x - was)? {
                    return Some(Some(is + (x - was)));
                }
            }
            Some(None)
        };
        let mut open = false;
        for i in 0..old.len() {
            for j in i..old.len() {
                let run = &old[i..=j];
                let kept: Vec<usize> = new.iter().copied().filter(|p| run.contains(p)).collect();
                if !run.contains(&page) || kept == run {
                    continue;
                }
                let (left, right) = (kept[0], kept[kept.len() - 1]);
                let (first, last) = (&self.old[run[0]], &self.old[run[run.len() - 1]]);
                let (l, r) = (&self.new[left], &self.new[right]);
                let low_bleed = (first.bled().x0, if new.first() == Some(&left) { l.bled().x0 } else { l.x });
                let high_bleed = (last.bled().x1, if new.last() == Some(&right) { r.bled().x1 } else { end(r) });
                let low = [Some((first.x, l.x)), (i == 0).then_some(low_bleed)];
                let high = [Some((end(last), end(r))), (j == old.len() - 1).then_some(high_bleed)];
                match (went(at.0, low), went(at.1, high)) {
                    (Some(Some(lo)), Some(Some(hi))) => return Fills::At(lo, hi),
                    (Some(None), _) | (_, Some(None)) => {}
                    _ => open = true,
                }
            }
        }
        if open { Fills::Open } else { Fills::No }
    }

    /// Whether one of `pages` is the page of an object or one that an upright edge of it lies over:
    /// a change of any of them moves it. So does a page under it that changed and pushed them apart,
    /// and so does a run of pages it fills that is split or put in another order.
    fn reached(&self, pages: &[bool], page: usize, from: Rect) -> Option<bool> {
        if pages[page] {
            return Some(true);
        }
        let mut open = false;
        match self.fills_parted(page, (from.x0, from.x1)) {
            Fills::At(..) => return Some(true),
            Fills::Open => return None,
            Fills::No => {}
        }
        let went = |i: usize| self.new[i].x - self.old[i].x;
        let spread = self.pages_of(self.old[page].spread);
        let under = |i: usize| self.old[i].x < from.x1 && self.old[i].x + self.old[i].axes[0].size > from.x0;
        let pushed = spread.iter().any(|&i| pages[i] && under(i));
        for (x, side) in [(from.x0, Side::Lo), (from.x1, Side::Hi)] {
            match self.edge_page(page, x, side) {
                Some(i) if pages[i] || (pushed && (went(i) - went(page)).abs() > TOLERANCE) => return Some(true),
                Some(_) => {}
                None => open = true,
            }
        }
        let any = spread.iter().any(|&i| pages[i]);
        if open && any { None } else { Some(false) }
    }

    /// The edges, before and after, of the pages an object of `page` can fill along an axis: its own,
    /// and across also the ones that stay beside it.
    fn page_edges(&self, page: usize, axis: usize) -> Vec<[(f64, f64); 2]> {
        let edges = |i: usize| [&self.old[i], &self.new[i]].map(|g| if axis == 0 { (g.x, g.x + g.axes[0].size) } else { (0.0, g.axes[1].size) });
        if axis == 1 {
            return vec![edges(page)];
        }
        let beside = |i: &usize| self.new[*i].spread == self.new[page].spread;
        let mut pages: Vec<usize> = self.pages_of(self.old[page].spread).into_iter().filter(beside).collect();
        pages.sort_by(|&a, &b| self.old[a].x.total_cmp(&self.old[b].x));
        pages.into_iter().map(edges).collect()
    }

    /// Nothing but the page's own move happened to these.
    fn followed<'b>(&self, page: usize, spread: usize, mut pairs: impl Iterator<Item = (&'b Leaf, &'b Leaf)>) -> bool {
        spread == self.new[page].spread && pairs.all(|(a, b)| shifted(a, b, self.new[page].x - self.old[page].x, 0.0))
    }

    /// No page moved within its spread or to another one.
    fn pages_stayed(&self) -> bool {
        self.old.iter().zip(&self.new).all(|(a, b)| a.spread == b.spread && a.x == b.x)
    }

    fn same_spreads(&self) -> bool {
        self.old.iter().zip(&self.new).all(|(a, b)| a.spread == b.spread)
    }

    fn guides(&self) -> Result<u64, String> {
        let mut moved = 0;
        for (i, (a, b)) in self.old.iter().zip(&self.new).enumerate() {
            for (was, is) in a.rulers.iter().zip(&b.rulers) {
                if was.axis != is.axis || !is.at.is_finite() {
                    return Err(format!("page {i}: guide {was:?} became {is:?}"));
                }
                if let Some(want) = ruler_target(&self.tables[i][was.axis], was, self.ignore_locks)
                    && (want - is.at).abs() > TOLERANCE
                {
                    return Err(format!("page {i}: guide {was:?} belongs at {want}, is at {}", is.at));
                }
                moved += u64::from((was.at - is.at).abs() > 1e-4);
            }
        }
        Ok(moved)
    }

    fn object(&mut self, si: usize, it: &Item) -> Result<(), String> {
        let Some((spread, after)) = self.now.get(&it.id).cloned() else { return Err("is gone".into()) };
        let (was, is) = (leaves(it), leaves(&after));
        if was.len() != is.len() || was.iter().zip(&is).any(|(a, b)| a.points.len() != b.points.len()) {
            return Err("has other parts".into());
        }
        if is.iter().flat_map(|l| &l.points).any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return Err("isn't finite".into());
        }
        let from = hull(was.iter().flat_map(|l| &l.points));
        let to = hull(is.iter().flat_map(|l| &l.points));
        let layer = self.before.layers.iter().find(|l| l.id == it.layer);
        let hidden = it.hidden || layer.is_some_and(|l| !l.visible);
        let locked = it.locked || layer.is_some_and(|l| l.locked);
        let pages = self.pages_of(si);
        // Rule 20: off the pages as soon as it doesn't reach a page or its bleed, however near.
        let off = pages.iter().all(|&i| apart(from, self.old[i].bled(), VAGUE));
        let on = pages.iter().any(|&i| over(from, self.old[i].bled(), LEAST));
        let page = self.owner(si, from.center().x);

        if hidden {
            // Rule 21: it goes exactly as far as its page, on the pasteboard too.
            let follows = |i: usize| self.followed(i, spread, was.iter().zip(&is));
            let kept = match page {
                Some(i) => follows(i),
                None => pages.iter().any(|&i| follows(i)),
            };
            if !kept {
                return Err(format!("is hidden, went to {to:?} and didn't follow its page {page:?}"));
            }
            if !off {
                let reached = page.filter(|_| on).and_then(|i| self.reached(&self.touched, i, from));
                self.kept_hidden.add(reached, 1);
            }
            return Ok(());
        }
        if off {
            return self.pasteboard(si, spread, from, to, &was, &is);
        }
        let page = page.filter(|_| on);
        let locks = !self.ignore_locks;
        let reached = page.and_then(|i| self.reached(&self.touched, i, from));
        if locks {
            self.kept_locked.add(reached, if locked { 1 } else { locked_members(it) });
        }
        let Some(page) = page else {
            self.moved.add(None, 1);
            self.resized.add(None, 1);
            self.scaled_text.add(None, u64::from(it.is_text_frame()));
            // One that only grazes the pages can also count as on the pasteboard, and locked ones there
            // follow no page.
            if !on {
                self.cleared.add(None, 1);
            }
            return if on {
                self.whatever_its_page(&pages, spread, it, &was, &is, locked && locks)
            } else {
                self.one_scale(it, from, &was, &is).map(|_| ())
            };
        };
        if locked && locks {
            return if self.followed(page, spread, was.iter().zip(&is)) { Ok(()) } else { Err(format!("is locked and went to {to:?}")) };
        }
        self.text(page, it)?;
        if self.reached(&self.changed, page, from) == Some(false) {
            return if self.followed(page, spread, was.iter().zip(&is)) {
                Ok(())
            } else {
                Err(format!("is on an unchanged page and went to {to:?}"))
            };
        }
        if spread != self.new[page].spread {
            return Err(format!("is on spread {spread}, its page on {}", self.new[page].spread));
        }
        self.count_change(page, from, to);
        self.adjusted(page, spread, it, from, &was, &is)
    }

    /// An object of another size counts as resized, any other one elsewhere on its page as moved.
    fn count_change(&mut self, page: usize, from: Rect, to: Rect) {
        let noticed = |by: f64| ((by - 1e-4).abs() > 5e-5).then_some(by > 1e-4);
        let size = noticed((to.width() - from.width()).abs().max((to.height() - from.height()).abs()));
        let across = to.x0 - from.x0 - (self.new[page].x - self.old[page].x);
        let place = noticed(across.abs().max((to.y0 - from.y0).abs()));
        self.resized.add(size, 1);
        let moved = match size {
            Some(true) => Some(false),
            Some(false) => place,
            None => place.filter(|moved| !moved),
        };
        self.moved.add(moved, 1);
    }

    /// Text on `page` follows the size of the page, or of its margin box, when that is asked for.
    fn text(&mut self, page: usize, it: &Item) -> Result<(), String> {
        let Some(frame) = it.text_frame() else { return Ok(()) };
        let by = self.fonts.factor(&self.old[page], &self.new[page]);
        let (was, is) = (text_sizes(self.before, frame.story), text_sizes(self.after, frame.story));
        // Rule 12b: to a tenth of a point.
        let tenth = |b: f64| (b * 10.0 - (b * 10.0).round()).abs() < TOLERANCE;
        let took = |(a, b): (&f64, &f64)| (a * by - b).abs() <= 0.05 + TOLERANCE && (tenth(*b) || a == b);
        if was.is_empty() || was.len() != is.len() || !was.iter().zip(&is).all(took) {
            return Err(format!("holds text of {was:?} pt that became {is:?}, not {by} times as large"));
        }
        self.scaled_text.add(Some(was != is), 1);
        Ok(())
    }

    /// Rule 20: an object off the pages keeps its size, and moves only off a page that reached it.
    fn pasteboard(&mut self, si: usize, spread: usize, from: Rect, to: Rect, was: &[Leaf], is: &[Leaf]) -> Result<(), String> {
        let (dx, dy) = (to.x0 - from.x0, to.y0 - from.y0);
        if !was.iter().zip(is).all(|(a, b)| shifted(a, b, dx, dy)) {
            return Err(format!("is on the pasteboard and changed its shape: {to:?}"));
        }
        let around: Vec<Rect> = self.new.iter().filter(|g| g.spread == spread).map(Geo::bled).collect();
        if let Some(r) = around.iter().find(|r| over(to, **r, TOLERANCE)) {
            return Err(format!("is a pasteboard object at {to:?}, over the page and bleed {r:?}"));
        }
        // Pages that changed spreads carry their pasteboard objects along; by which page is open.
        if !self.same_spreads() {
            return Ok(());
        }
        // The same goes for pages that changed places.
        if self.turned(si) {
            self.cleared.add(None, 1);
            return Ok(());
        }
        if spread != si {
            return Err(format!("went from spread {si} to {spread}"));
        }
        self.cleared.add(Some(dx.abs() > TOLERANCE || dy.abs() > TOLERANCE), 1);
        let reached: Vec<&Rect> = around.iter().filter(|r| over(from, **r, TOLERANCE)).collect();
        let want = match reached[..] {
            [] => (0.0, 0.0),
            [r] if around.len() == 1 => {
                let across = if from.x1 - r.x0 < r.x1 - from.x0 { r.x0 - from.x1 } else { r.x1 - from.x0 };
                let down = if from.y1 - r.y0 < r.y1 - from.y0 { r.y0 - from.y1 } else { r.y1 - from.y0 };
                if (across.abs() - down.abs()).abs() < VAGUE {
                    return Ok(());
                }
                if across.abs() < down.abs() { (across, 0.0) } else { (0.0, down) }
            }
            _ => return Ok(()),
        };
        self.exact += 1;
        if (want.0 - dx).abs() > TOLERANCE || (want.1 - dy).abs() > TOLERANCE {
            return Err(format!("is a pasteboard object that should move by {want:?}, moved by {:?}", (dx, dy)));
        }
        Ok(())
    }

    /// What holds for an object close to where two pages meet, whichever of `pages` it belongs to.
    fn whatever_its_page(&self, pages: &[usize], spread: usize, it: &Item, was: &[Leaf], is: &[Leaf], locked: bool) -> Result<(), String> {
        let stays = |l: &Leaf| locked || self.stays(l);
        if !pages.iter().any(|&i| self.followed(i, spread, was.iter().zip(is).filter(|(a, _)| stays(a)))) {
            return Err("is locked, or holds a locked member, and followed no page".into());
        }
        if locked { Ok(()) } else { self.one_scale(it, hull(was.iter().flat_map(|l| &l.points)), was, is).map(|_| ()) }
    }

    fn stays(&self, l: &Leaf) -> bool {
        l.locked && !self.ignore_locks
    }

    /// The scale and translation of an object along each axis: one for all its free members, with
    /// no shear, in proportion where it keeps its shape.
    fn one_scale(&self, it: &Item, from: Rect, was: &[Leaf], is: &[Leaf]) -> Result<[(f64, f64); 2], String> {
        let stays = |l: &Leaf| self.stays(l);
        let free = |of: &[Leaf], axis: usize| -> Vec<f64> {
            let points = was.iter().zip(of).filter(|(a, _)| !stays(a)).flat_map(|(_, l)| &l.points);
            points.map(|p| if axis == 0 { p.x } else { p.y }).collect()
        };
        let mut scale = [(1.0, 0.0); 2];
        for (axis, s) in scale.iter_mut().enumerate() {
            *s = fit(&free(was, axis), &free(is, axis)).ok_or_else(|| format!("sheared, or its members went apart (axis {axis})"))?;
            if s.0 <= 0.0 {
                return Err(format!("has no size or is inverted: scale {s:?}, axis {axis}"));
            }
        }
        let sizes = [from.width(), from.height()];
        if proportional(it, was) && (scale[0].0 - scale[1].0).abs() * sizes[0].max(sizes[1]) > TOLERANCE {
            return Err(format!("lost its proportions: {} across, {} down", scale[0].0, scale[1].0));
        }
        Ok(scale)
    }

    /// Rules 9 to 12 and 16 to 18, for an object free to follow the lines of `page`.
    fn adjusted(&mut self, page: usize, spread: usize, it: &Item, from: Rect, was: &[Leaf], is: &[Leaf]) -> Result<(), String> {
        if !self.followed(page, spread, was.iter().zip(is).filter(|(a, _)| self.stays(a))) {
            return Err("has a locked member that moved".into());
        }
        let scale = self.one_scale(it, from, was, is)?;
        let proportional = proportional(it, was);
        let extents = [(from.x0, from.x1), (from.y0, from.y1)];
        let sizes = extents.map(|e| e.1 - e.0);
        let down = &self.tables[page][1];
        let across = match self.fills_parted(page, extents[0]) {
            Fills::No => fills(extents[0], &self.page_edges(page, 0)),
            parted => parted,
        };
        let filled = [across, fills(extents[1], &self.page_edges(page, 1))];
        let edges = [(from.x0, Side::Lo), (from.x1, Side::Hi)].map(|(x, side)| self.edge_table(page, x, side));
        let want = [place(extents[0], &filled[0], edges, &self.tables[page][0]), place(extents[1], &filled[1], [Some(down); 2], down)];
        let got = [0, 1].map(|k| (scale[k].0 * extents[k].0 + scale[k].1, scale[k].0 * extents[k].1 + scale[k].1));
        for (axis, (want, (lo, hi))) in want.iter().zip(got).enumerate() {
            let Some(w) = want else { continue };
            let miss = if !proportional {
                (lo - w.lo).abs().max((hi - w.hi).abs())
            } else {
                match w.on {
                    (true, false) => (lo - w.lo).abs(),
                    (false, true) => (hi - w.hi).abs(),
                    (true, true) => ((lo + hi) - (w.lo + w.hi)).abs() / 2.0,
                    (false, false) => 0.0,
                }
            };
            if miss > TOLERANCE {
                return Err(format!("axis {axis}: went to {lo}..{hi}, belongs at {w:?} (proportional: {proportional})"));
            }
        }
        if proportional
            && let [Some(x), Some(y)] = want
            && !x.collapsed
            && !y.collapsed
        {
            let k = ((x.hi - x.lo) / sizes[0]).min((y.hi - y.lo) / sizes[1]);
            if (scale[0].0 - k).abs() * sizes[0].max(sizes[1]) > TOLERANCE {
                return Err(format!("is scaled by {}, the smaller ratio is {k}", scale[0].0));
            }
        }
        self.exact += want.iter().flatten().count();
        Ok(())
    }

    fn report(&self, result: &Value, guides: u64) -> Result<(), String> {
        let count = |key: &str| result["adjusted"][key].as_u64().ok_or_else(|| format!("no count `{key}` in {result}"));
        let (pages, changed) = (count("pages")?, self.changed.iter().filter(|c| **c).count() as u64);
        if pages < changed {
            return Err(format!("reports {pages} pages, at least {changed} were found"));
        }
        for (key, found) in [
            ("moved", self.moved),
            ("resized", self.resized),
            ("scaledText", self.scaled_text),
            ("keptHidden", self.kept_hidden),
            ("keptLocked", self.kept_locked),
        ] {
            let n = count(key)?;
            if !found.allows(n) {
                return Err(format!("reports {key}: {n}, the model finds {found:?}"));
            }
        }
        if self.pages_stayed() && count("guidesMoved")? != guides {
            return Err(format!("reports {} guides moved, {guides} were found", count("guidesMoved")?));
        }
        if self.same_spreads() && !self.cleared.allows(count("pasteboardCleared")?) {
            return Err(format!("reports {} pasteboard objects cleared, the model finds {:?}", count("pasteboardCleared")?, self.cleared));
        }
        Ok(())
    }

    fn all(mut self, result: &Value) -> Result<usize, String> {
        let guides = self.guides()?;
        let before = self.before;
        for (si, sp) in before.spreads.iter().enumerate() {
            for it in &sp.items {
                self.object(si, it).map_err(|e| {
                    let from = hull(leaves(it).iter().flat_map(|l| &l.points));
                    format!("object {:?} `{}` on spread {si}, from {from:?}: {e}", it.id, it.name)
                })?;
            }
        }
        self.report(result, guides)?;
        Ok(self.exact)
    }
}

/// Whether an object keeps its proportions (rules 16 and 17).
fn proportional(it: &Item, was: &[Leaf]) -> bool {
    it.is_group() || was.iter().any(|l| l.name == "turned" || l.name == "oval")
}

// ---- Running commands ----

fn current(s: &Session) -> Arc<Document> {
    s.doc().unwrap().doc.clone()
}

fn same_document(a: &Document, b: &Document) -> bool {
    a.spreads == b.spreads && a.parents == b.parents && a.settings == b.settings
}

/// The command did to the pages what it was asked, so the comparison means something.
fn pages_took(d: &Document, cmd: &str, params: &Value) -> bool {
    let first = usize::from(cmd == "layout.pageSize");
    let margins: Option<Margins> = serde_json::from_value(params["margins"].clone()).ok();
    d.spreads.iter().flat_map(|sp| &sp.pages).enumerate().all(|(i, p)| {
        let chosen = params["pages"].as_array().is_none_or(|a| a.contains(&json!(i + first)));
        let took = |key: &str, v: f64| params[key].as_f64().is_none_or(|want| (want - v).abs() < TOLERANCE);
        !chosen
            || took("width", p.width)
                && took("height", p.height)
                && took("columns", f64::from(p.columns.count))
                && took("gutter", p.columns.gutter)
                && margins.is_none_or(|m| m == p.margins)
    })
}

/// Runs a change, checks every guide and object, and undoes it. `ignore_locks` sends Adjust Locked
/// Content with the commands that have it. Returns how many extents the model placed.
fn run(s: &mut Session, case: &str, cmd: &str, params: &Value, ignore_locks: bool) -> usize {
    let ignore_locks = ignore_locks && cmd != "layout.pageSize";
    let mut params = params.clone();
    if ignore_locks {
        params["adjustLockedContent"] = json!(true);
    }
    let before = current(s);
    let result = s.execute(cmd, &params).unwrap_or_else(|e| panic!("{case}: {cmd} {params} was refused: {e}"));
    let after = current(s);
    assert!(pages_took(&after, cmd, &params), "{case}: {cmd} {params} left the pages {:#?}", geos(&after));
    let fonts = Fonts::asked(cmd, &params);
    let exact = Check::new(&before, &after, ignore_locks, fonts)
        .and_then(|c| c.all(&result))
        .unwrap_or_else(|e| panic!("{case}: {cmd} {params}\n{e}\npages before {:#?}\npages after {:#?}", geos(&before), geos(&after)));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(same_document(&before, &current(s)), "{case}: one undo after {cmd} {params} doesn't restore the document");
    exact
}

// ---- Generated documents ----

const ANGLES: [f64; 5] = [15.0, 30.0, 45.0, -20.0, 77.0];

fn some_margins(rng: &mut Rng) -> Margins {
    let mut one = || if rng.chance(70) { rng.pick(&[0.0, 0.0, 18.0, 36.0, 36.0, 50.25, 72.0]) } else { rng.grid(0.0, 80.0) };
    Margins { top: one(), bottom: one(), inside: one(), outside: one() }
}

/// Top, bottom, inside, outside. Pages that share a spine have no bleed at it: the rules don't say
/// whether a line there would lie over the other page.
fn some_bleed(rng: &mut Rng, facing: bool) -> [f64; 4] {
    let mut one = || rng.pick(&[0.0, 9.0, 9.0, 12.5]);
    [one(), one(), if facing { 0.0 } else { one() }, one()]
}

fn fresh(d: &mut Document) -> u64 {
    d.next_id += 2;
    d.next_id - 1
}

fn add_layer(d: &mut Document, change: impl FnOnce(&mut Layer)) -> LayerId {
    let mut l = d.layers[0].clone();
    l.id = LayerId(fresh(d));
    change(&mut l);
    let id = l.id;
    d.layers.push(l);
    id
}

struct Layers {
    plain: LayerId,
    hidden: LayerId,
    locked: LayerId,
    guides_locked: LayerId,
}

fn shape(d: &mut Document, layer: LayerId, name: &str, shape: Shape, path: PathData) -> Item {
    let mut it = Item::new(ItemId(fresh(d)), layer, shape, path);
    it.name = name.into();
    it
}

fn rect(d: &mut Document, layer: LayerId, r: Rect) -> Item {
    shape(d, layer, "rect", Shape::Rectangle, shapes::rectangle(r))
}

fn group_of(d: &mut Document, layer: LayerId, members: Vec<Item>) -> Item {
    let mut g = shape(d, layer, "group", Shape::Group, PathData::default());
    g.content = Content::Group { items: members.into_iter().map(Arc::new).collect() };
    g
}

/// A group that fills `r` with two plain members at opposite corners. Hidden and locked members lie
/// between them, so its box is the same with or without those.
fn group(rng: &mut Rng, d: &mut Document, layer: LayerId, r: Rect, flags: bool) -> Item {
    let t = if rng.chance(50) { (0.0, 0.0) } else { (rng.grid(-90.0, 90.0), rng.grid(-90.0, 90.0)) };
    let r = Rect::new(r.x0 - t.0, r.y0 - t.1, r.x1 - t.0, r.y1 - t.1);
    let (w, h) = (r.width(), r.height());
    let mut members = vec![
        rect(d, layer, Rect::new(r.x0, r.y0, r.x0 + 0.3 * w, r.y0 + 0.3 * h)),
        rect(d, layer, Rect::new(r.x1 - 0.4 * w, r.y1 - 0.4 * h, r.x1, r.y1)),
    ];
    for _ in 0..rng.below(4) {
        let c = Point::new(r.x0 + w * rng.pick(&[0.35, 0.5, 0.65]), r.y0 + h * rng.pick(&[0.35, 0.5, 0.65]));
        let k = 0.12 * w.min(h);
        let inner = Rect::new(c.x - 0.7 * k, c.y - 0.6 * k, c.x + 0.7 * k, c.y + 0.6 * k);
        let mut m = match rng.below(6) {
            0 => {
                let mut m = shape(d, layer, "turned", Shape::Rectangle, shapes::rectangle(inner));
                m.xf = Affine::rotate_about(rng.pick(&ANGLES).to_radians(), c);
                m
            }
            1 => shape(d, layer, "oval", Shape::Oval, shapes::ellipse(inner)),
            2 => {
                let halves = [Rect::new(inner.x0, inner.y0, c.x, inner.y1), Rect::new(c.x, c.y, inner.x1, inner.y1)];
                let parts = halves.map(|half| rect(d, layer, half));
                group_of(d, layer, parts.into())
            }
            _ => rect(d, layer, inner),
        };
        if flags {
            match rng.below(3) {
                0 => m.hidden = true,
                1 => m.locked = true,
                _ => {}
            }
        }
        members.push(m);
    }
    let mut g = group_of(d, layer, members);
    g.xf = Affine::translate(t);
    g
}

/// The page edge at `at`, or beside it by a hair or about as far as still counts as on it.
fn on_or_by(rng: &mut Rng, at: f64) -> f64 {
    at + rng.pick(&[0.0, 0.0, HAIR, -HAIR, WITHIN, -WITHIN, OUTSIDE, -OUTSIDE])
}

/// Both edges of a page `size` long, from its origin.
fn whole(rng: &mut Rng, size: f64) -> (f64, f64) {
    (on_or_by(rng, 0.0), on_or_by(rng, size))
}

/// A place for an edge, from the page's origin: on a line, at the edge of the snap zone or anywhere.
fn edge(rng: &mut Rng, g: &Geo, axis: usize) -> f64 {
    let a = g.axes[axis];
    if rng.chance(10) {
        let at = rng.pick(&[0.0, a.size]);
        return on_or_by(rng, at);
    }
    if rng.chance(35) {
        return rng.grid(-a.bleed.0, a.size + a.bleed.1);
    }
    let off = rng.pick(&[0.0, 0.0, 0.0, 0.0, ZONE, ZONE - 0.01, ZONE + 0.01, 1.0]);
    let spots = g.spots(axis);
    rng.pick(&spots) + if rng.chance(50) { off } else { -off }
}

/// Two edges at least `least` apart, reaching at least 1 pt into the page.
fn extent(rng: &mut Rng, g: &Geo, axis: usize, least: f64) -> (f64, f64) {
    for _ in 0..50 {
        let (a, b) = (edge(rng, g, axis), edge(rng, g, axis));
        let (lo, mut hi) = (a.min(b), a.max(b));
        if hi - lo < least {
            hi = lo + least + rng.grid(0.0, 60.0);
        }
        if lo < g.axes[axis].size - 1.0 && hi > 1.0 {
            return (lo, hi);
        }
    }
    (10.0, 10.0 + least)
}

/// An object on page `g`, in spread coordinates; now and then its edge is over the page beside it.
fn object(rng: &mut Rng, d: &mut Document, layers: &Layers, g: &Geo, beside: Option<&Geo>) -> Item {
    let mut x = if rng.chance(12) { whole(rng, g.axes[0].size) } else { extent(rng, g, 0, 40.0) };
    let y = if rng.chance(12) { whole(rng, g.axes[1].size) } else { extent(rng, g, 1, 40.0) };
    x = (x.0 + g.x, x.1 + g.x);
    if let Some(q) = beside.filter(|_| rng.chance(25)) {
        if rng.chance(30) {
            // From the outer edge of one page to that of the other.
            let (left, right) = if q.x > g.x { (g, q) } else { (q, g) };
            let across = whole(rng, right.x + right.axes[0].size - left.x);
            x = (left.x + across.0, left.x + across.1);
            // Into the bleed on one side: the centre is then on a page also where two are equal.
            if rng.chance(40) {
                x.0 = left.bled().x0;
            }
        } else {
            let far = q.x + edge(rng, q, 0);
            if q.x > g.x { x.1 = far.max(x.0 + 40.0) } else { x.0 = far.min(x.1 - 40.0) }
        }
    }
    let r = Rect::new(x.0, y.0, x.1, y.1);
    let (state, kind) = (rng.below(100), rng.below(100));
    let layer = match state {
        0..=5 => layers.hidden,
        6..=11 => layers.locked,
        _ => layers.plain,
    };
    let mut it = match kind {
        0..=49 => rect(d, layer, r),
        50..=54 => shape(d, layer, "line", Shape::GraphicLine, shapes::line(Point::new(r.x0, r.y0), Point::new(r.x1, r.y0))),
        55..=59 => shape(d, layer, "line", Shape::GraphicLine, shapes::line(Point::new(r.x0, r.y0), Point::new(r.x0, r.y1))),
        60..=71 => {
            // The box around it takes one edge of `r` on each axis.
            let turn = Affine::rotate(rng.pick(&ANGLES).to_radians());
            let own = Rect::new(0.0, 0.0, rng.grid(8.0, 160.0), rng.grid(8.0, 160.0));
            let corners = [(own.x0, own.y0), (own.x1, own.y0), (own.x1, own.y1), (own.x0, own.y1)].map(|c| turn * Point::new(c.0, c.1));
            let b = hull(corners.iter());
            let dx = if rng.chance(50) { r.x0 - b.x0 } else { r.x1 - b.x1 };
            let dy = if rng.chance(50) { r.y0 - b.y0 } else { r.y1 - b.y1 };
            let mut it = shape(d, layer, "turned", Shape::Rectangle, shapes::rectangle(own));
            it.xf = Affine::translate((dx, dy)) * turn;
            it
        }
        72..=81 => shape(d, layer, "oval", Shape::Oval, shapes::ellipse(r)),
        _ => group(rng, d, layer, r, true),
    };
    it.hidden = (12..=19).contains(&state);
    it.locked = (20..=29).contains(&state);
    it
}

/// An object beside, above or below the pages of a spread.
fn note(rng: &mut Rng, d: &mut Document, layers: &Layers, pages: &[Geo]) -> Item {
    let around = pages.iter().map(Geo::bled).reduce(|a, b| a.union(b)).unwrap();
    let gap = rng.pick(&[0.25, 5.0, 20.0, 60.0, 200.0, 500.0]);
    let (w, h) = (rng.grid(10.0, 80.0), rng.grid(10.0, 80.0));
    let (x, y) = (rng.grid(around.x0, around.x1), rng.grid(around.y0, around.y1));
    let (x, y) = match rng.below(4) {
        0 => (around.x0 - gap - w, y),
        1 => (around.x1 + gap, y),
        2 => (x, around.y0 - gap - h),
        _ => (x, around.y1 + gap),
    };
    let r = Rect::new(x, y, x + w, y + h);
    let layer = if rng.chance(10) { layers.locked } else { layers.plain };
    let mut it = match rng.below(6) {
        0 => {
            let (c, k) = (r.center(), 0.35 * w.min(h));
            let mut it = shape(d, layer, "turned", Shape::Rectangle, shapes::rectangle(Rect::new(c.x - k, c.y - k, c.x + k, c.y + k)));
            it.xf = Affine::rotate_about(rng.pick(&ANGLES).to_radians(), c);
            it
        }
        1 => shape(d, layer, "oval", Shape::Oval, shapes::ellipse(r)),
        2 => group(rng, d, layer, r, false),
        _ => rect(d, layer, r),
    };
    match rng.below(8) {
        0 => it.hidden = true,
        1 | 2 => it.locked = true,
        _ => {}
    }
    it
}

fn add(d: &mut Document, spread: usize, it: Item) {
    Arc::make_mut(&mut d.spreads[spread]).items.push(Arc::new(it));
}

/// Gives the left page of the first two-page spread a size of its own: the middle of the spread is
/// then on one of its pages, so an object across both has a page.
fn uneven(rng: &mut Rng, d: &mut Document) {
    let Some(sp) = d.spreads.iter_mut().find(|sp| sp.pages.len() == 2) else { return };
    let sp = Arc::make_mut(sp);
    (sp.pages[0].width, sp.pages[0].height) = (rng.grid(300.0, 900.0), rng.grid(300.0, 900.0));
    sp.relayout();
}

fn fill(rng: &mut Rng, new: &NewDocument, objects: usize) -> Session {
    fill_document(rng, Document::new(new), objects)
}

/// Fills a document with guides, `objects` objects on its pages, some around them and a few text
/// frames, and opens it.
fn fill_document(rng: &mut Rng, mut d: Document, objects: usize) -> Session {
    let layers = Layers {
        plain: d.layers[0].id,
        hidden: add_layer(&mut d, |l| l.visible = false),
        locked: add_layer(&mut d, |l| l.locked = true),
        guides_locked: add_layer(&mut d, |l| l.lock_guides = true),
    };
    let bare = geos(&d);
    let mut seen: HashMap<usize, usize> = HashMap::new();
    for g in &bare {
        let index = seen.entry(g.spread).or_default();
        for axis in 0..2 {
            for _ in 0..rng.below(4) {
                let a = g.axes[axis];
                let at = match rng.below(10) {
                    0 | 1 => {
                        let edge = rng.pick(&[0.0, a.size]);
                        on_or_by(rng, edge)
                    }
                    2..=5 => rng.pick(&g.spots(axis)),
                    _ => rng.grid(0.0, a.size),
                };
                let guide = Guide {
                    orientation: if axis == 0 { Orientation::Vertical } else { Orientation::Horizontal },
                    position: if axis == 0 { g.x + at } else { at },
                    spread: false,
                    locked: rng.chance(25),
                    layer: match rng.below(20) {
                        0..=2 => Some(layers.guides_locked),
                        3 | 4 => Some(layers.locked),
                        _ => None,
                    },
                    liquid: false,
                };
                Arc::make_mut(&mut d.spreads[g.spread]).pages[*index].guides.push(guide);
            }
        }
        *index += 1;
    }
    let pages = geos(&d);
    for _ in 0..objects {
        let i = rng.below(pages.len());
        let others: Vec<&Geo> = pages.iter().filter(|q| q.spread == pages[i].spread && q.id != pages[i].id).collect();
        let beside = if others.is_empty() { None } else { Some(rng.pick(&others)) };
        let it = object(rng, &mut d, &layers, &pages[i], beside);
        add(&mut d, pages[i].spread, it);
    }
    for si in 0..d.spreads.len() {
        let here: Vec<Geo> = pages.iter().filter(|g| g.spread == si).cloned().collect();
        for _ in 0..10 {
            let it = note(rng, &mut d, &layers, &here);
            add(&mut d, si, it);
        }
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    for _ in 0..4 {
        let g = &pages[rng.below(pages.len())];
        let (x, y) = (extent(rng, g, 0, 40.0), extent(rng, g, 1, 40.0));
        let rect = [g.x + x.0, y.0, g.x + x.1, y.1];
        s.execute("frame.create", &json!({"spread": g.spread, "rect": rect, "content": "text", "text": "Ab"})).unwrap();
    }
    s
}

fn some_document(rng: &mut Rng, pages: usize, facing: bool) -> NewDocument {
    NewDocument {
        width: rng.grid(300.0, 900.0),
        height: rng.grid(300.0, 900.0),
        pages,
        facing_pages: facing,
        columns: rng.pick(&[1, 1, 2, 3, 4, 5]),
        gutter: rng.pick(&[0.0, 12.0, 12.0, 20.25]),
        margins: some_margins(rng),
        bleed: some_bleed(rng, facing),
        ..Default::default()
    }
}

/// A change of the pages that leaves every page a margin box at least 140 pt wide.
fn change(rng: &mut Rng, pages: usize, facing: bool) -> (&'static str, Value) {
    let mut p = json!({});
    let cmd = rng.pick(&["layout.adjust", "layout.marginsAndColumns", "layout.documentSetup", "layout.pageSize"]);
    if cmd != "layout.pageSize" && rng.chance(35) {
        p["adjustFontSize"] = json!(true);
    }
    if cmd == "layout.marginsAndColumns" {
        p["adjustLayout"] = json!(true);
        if rng.chance(70) {
            p["margins"] = json!(some_margins(rng));
        }
        if rng.chance(50) {
            p["columns"] = json!(1 + rng.below(5));
        }
        if rng.chance(30) {
            p["gutter"] = json!(rng.pick(&[0.0, 6.0, 12.0, 24.0]));
        }
        if pages > 1 && rng.chance(40) {
            p["pages"] = json!([rng.below(pages)]);
        }
        return (cmd, p);
    }
    let sized = rng.below(4);
    if sized != 0 {
        p["width"] = json!(rng.grid(300.0, 900.0));
    }
    if sized != 1 {
        p["height"] = json!(rng.grid(300.0, 900.0));
    }
    if cmd == "layout.pageSize" {
        p["pages"] = json!([1 + rng.below(pages)]);
        p["adjustLayout"] = json!(true);
        return (cmd, p);
    }
    if rng.chance(40) {
        p["margins"] = json!(some_margins(rng));
    } else if cmd == "layout.adjust" && rng.chance(40) {
        p["autoAdjustMargins"] = json!(true);
    }
    if rng.chance(30) {
        p["bleed"] = json!(some_bleed(rng, facing));
    }
    if cmd == "layout.documentSetup" {
        p["adjustLayout"] = json!(true);
        // Another binding makes the two pages of a spread change places.
        if facing && rng.chance(50) {
            p["binding"] = json!(rng.pick(&["leftToRight", "rightToLeft", "rightToLeft"]));
        }
    }
    (cmd, p)
}

// ---- The tests ----

#[test]
fn single_pages_follow_the_model() {
    let mut exact = 0;
    for seed in 0..24 {
        let mut rng = Rng::new(seed);
        let new = some_document(&mut rng, 1, false);
        let mut s = fill(&mut rng, &new, 50);
        for k in 0..4 {
            let (cmd, params) = change(&mut rng, 1, false);
            let ignore_locks = rng.chance(25);
            exact += run(&mut s, &format!("single pages, document {seed}, change {k}"), cmd, &params, ignore_locks);
        }
    }
    assert!(exact > 2000, "the model placed only {exact} extents");
}

#[test]
fn facing_pages_follow_the_model() {
    let mut exact = 0;
    for seed in 100..112 {
        let mut rng = Rng::new(seed);
        let mut d = Document::new(&some_document(&mut rng, 3, true));
        if rng.chance(60) {
            uneven(&mut rng, &mut d);
        }
        let mut s = fill_document(&mut rng, d, 80);
        for k in 0..4 {
            let (cmd, params) = change(&mut rng, 3, true);
            let ignore_locks = rng.chance(25);
            exact += run(&mut s, &format!("facing pages, document {seed}, change {k}"), cmd, &params, ignore_locks);
        }
    }
    assert!(exact > 1500, "the model placed only {exact} extents");
}

/// The binding turned: the two pages of the spread change places.
#[test]
fn pages_that_change_places_follow_the_model() {
    let mut exact = 0;
    for seed in 700..706 {
        let mut rng = Rng::new(seed);
        let mut d = Document::new(&some_document(&mut rng, 3, true));
        if seed % 2 == 0 {
            uneven(&mut rng, &mut d);
        }
        let mut s = fill_document(&mut rng, d, 60);
        for new_margins in [false, true] {
            let mut params = json!({"binding": "rightToLeft", "adjustLayout": true});
            if new_margins {
                params["margins"] = json!(some_margins(&mut rng));
            }
            let ignore_locks = rng.chance(25);
            exact += run(&mut s, &format!("binding turned, document {seed}"), "layout.documentSetup", &params, ignore_locks);
        }
    }
    assert!(exact > 300, "the model placed only {exact} extents");
}

/// Facing pages on and off: pages change spreads, and objects over two pages lose one of them.
#[test]
fn regrouped_pages_keep_their_objects_and_clear_the_pasteboard() {
    for seed in 200..210 {
        let mut rng = Rng::new(seed);
        let facing = seed % 2 == 0;
        // No bleed at the spine, before or after.
        let new = NewDocument { bleed: some_bleed(&mut rng, true), ..some_document(&mut rng, 3, facing) };
        let mut s = fill(&mut rng, &new, 60);
        for k in 0..3 {
            let mut params = json!({"facingPages": !facing, "adjustLayout": true});
            if k > 0 {
                params["margins"] = json!(some_margins(&mut rng));
            }
            let ignore_locks = rng.chance(25);
            run(&mut s, &format!("regrouped pages, document {seed}, change {k}"), "layout.documentSetup", &params, ignore_locks);
        }
    }
}

/// Rule 18, for every count from 1 to 5 to every other, with an object on every run of columns.
#[test]
fn recounted_columns_take_their_objects_along() {
    let mut exact = 0;
    for n in 1..=5u32 {
        let mut rng = Rng::new(300 + u64::from(n));
        let new = NewDocument { width: 640.0, height: 800.0, columns: n, ..some_document(&mut rng, 1, false) };
        let mut s = fill(&mut rng, &new, 30);
        let columns = geos(&current(&s))[0].columns.clone();
        s.edit(|d, _| {
            let layer = d.layers[0].id;
            for (j, first) in columns.iter().enumerate() {
                for (k, last) in columns.iter().enumerate().skip(j) {
                    for off in [0.0, 1.0] {
                        let y = 60.0 * (j + k) as f64 + 100.0;
                        let it = rect(d, layer, Rect::new(first.0 + off, y, last.1 - off, y + 50.0));
                        add(d, 0, it);
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        for m in 1..=5u32 {
            for _ in 0..3 {
                let mut params = json!({"columns": m, "adjustLayout": true});
                if m % 2 == 0 {
                    params["gutter"] = json!(rng.pick(&[6.0, 18.0]));
                }
                exact += run(&mut s, &format!("{n} to {m} columns"), "layout.marginsAndColumns", &params, false);
            }
        }
    }
    assert!(exact > 2000, "the model placed only {exact} extents");
}

/// Margins that left no box before the change are no lines; the page and its bleed still are.
#[test]
fn margins_without_a_box_are_no_lines() {
    let wide = |inside: f64, top: f64| json!({"top": top, "bottom": top, "inside": inside, "outside": inside});
    let mut seed = 400;
    for (inside, top) in [(400.0, 36.0), (36.0, 500.0), (400.0, 500.0)] {
        for facing in [false, true] {
            seed += 1;
            let mut rng = Rng::new(seed);
            let margins = Margins { top, bottom: top, inside, outside: inside };
            let new = NewDocument { width: 600.0, height: 800.0, columns: 1, margins, ..some_document(&mut rng, if facing { 3 } else { 1 }, facing) };
            let mut s = fill(&mut rng, &new, 40);
            let changes = [
                ("layout.marginsAndColumns", json!({"margins": wide(54.0, 72.0), "adjustLayout": true})),
                ("layout.marginsAndColumns", json!({"margins": wide(inside.min(350.0), top.min(450.0)), "adjustLayout": true})),
                ("layout.documentSetup", json!({"width": 900, "height": 1100, "adjustLayout": true})),
                ("layout.adjust", json!({"width": 500, "margins": wide(20.0, 30.0)})),
            ];
            for (cmd, params) in &changes {
                let ignore_locks = rng.chance(25);
                run(&mut s, &format!("margins {inside} across, {top} down, facing {facing}"), cmd, params, ignore_locks);
            }
        }
    }
}

#[test]
fn margins_that_close_the_box_are_refused_and_change_nothing() {
    let across = |v: f64| json!({"top": 36, "bottom": 36, "inside": v, "outside": v});
    let down = |v: f64| json!({"top": v, "bottom": v, "inside": 36, "outside": 36});
    for facing in [false, true] {
        let mut rng = Rng::new(500 + u64::from(facing));
        let new = NewDocument {
            width: 600.0,
            height: 800.0,
            margins: Margins::uniform(36.0),
            ..some_document(&mut rng, if facing { 3 } else { 1 }, facing)
        };
        let mut s = fill(&mut rng, &new, 20);
        let changes = [
            ("layout.marginsAndColumns", json!({"margins": across(301.0), "adjustLayout": true})),
            ("layout.marginsAndColumns", json!({"margins": across(300.0), "adjustLayout": true})),
            ("layout.marginsAndColumns", json!({"margins": down(450.0), "adjustLayout": true})),
            ("layout.marginsAndColumns", json!({"margins": across(500.0), "pages": [0], "adjustLayout": true})),
            ("layout.documentSetup", json!({"width": 60, "adjustLayout": true})),
            ("layout.documentSetup", json!({"height": 60, "adjustLayout": true})),
            ("layout.documentSetup", json!({"margins": 700, "adjustLayout": true})),
            ("layout.adjust", json!({"width": 60})),
            ("layout.adjust", json!({"height": 72})),
            ("layout.adjust", json!({"margins": down(400.0)})),
        ];
        for (cmd, params) in changes {
            let (before, steps) = (current(&s), s.doc().unwrap().history.undo.len());
            let result = s.execute(cmd, &params);
            assert!(result.is_err(), "facing {facing}: {cmd} {params} gave {result:?}");
            assert!(same_document(&before, &current(&s)), "facing {facing}: the refused {cmd} {params} changed the document");
            assert_eq!(s.doc().unwrap().history.undo.len(), steps, "facing {facing}: the refused {cmd} {params} left an undo step");
        }
    }
}

/// One spread of `n` facing pages; `keep`: it doesn't shuffle, so Document Setup leaves it whole;
/// `gaps`: its pages don't touch, as an imported spread can have them.
fn long_spread(rng: &mut Rng, n: usize, sizes_differ: bool, right_to_left: bool, keep: bool, gaps: bool) -> Document {
    let mut d = Document::new(&NewDocument { right_to_left_binding: right_to_left, ..some_document(rng, n, true) });
    let pages: Vec<_> = d.spreads.iter().flat_map(|sp| sp.pages.iter().cloned()).collect();
    d.spreads.truncate(1);
    let sp = Arc::make_mut(&mut d.spreads[0]);
    (sp.pages, sp.allow_shuffle) = (pages, !keep);
    if sizes_differ {
        for p in &mut sp.pages {
            (p.width, p.height) = (rng.grid(300.0, 900.0), rng.grid(300.0, 900.0));
        }
    }
    sp.relayout();
    if gaps {
        let mut by = 0.0;
        for p in &mut sp.pages {
            let x = p.x + by;
            p.move_to(x);
            by += rng.grid(10.0, 90.0);
        }
    }
    d
}

/// Edges where two other pages meet, and pages between those an object ends on.
#[test]
fn spreads_of_three_and_four_pages_follow_the_model() {
    let mut exact = 0;
    for kind in 0..16usize {
        let gaps = kind % 5 == 0;
        let case =
            format!("{} pages, sizes differ {}, right to left {}, kept {}, gaps {gaps}", 3 + kind % 2, kind & 2 != 0, kind & 4 != 0, kind & 8 != 0);
        let mut rng = Rng::new(600 + kind as u64);
        let n = 3 + kind % 2;
        let d = long_spread(&mut rng, n, kind & 2 != 0, kind & 4 != 0, kind & 8 != 0, gaps);
        let mut s = fill_document(&mut rng, d, 70);
        for _ in 0..2 {
            let (cmd, params) = change(&mut rng, n, true);
            let ignore_locks = rng.chance(25);
            exact += run(&mut s, &case, cmd, &params, ignore_locks);
        }
    }
    assert!(exact > 700, "the model placed only {exact} extents");
}
