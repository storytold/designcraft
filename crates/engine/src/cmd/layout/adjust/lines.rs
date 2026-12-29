//! The lines of a page along one axis (page edges, bleed, margins, columns, ruler guides) and
//! where a change of the page takes the edges of objects. Plain numbers, no document types.

/// Lengths and distances below this, in points, count as none.
pub(crate) const SAME: f64 = 1e-6;

/// An edge or a guide this near a page edge, in points, is on it. Page sizes are rounded: A4 is
/// 595.276 pt wide in the list of sizes, 210 mm are 595.2756 pt.
const ON_PAGE_EDGE: f64 = 0.01;

/// Whether an edge or a guide at `x` is on the page edge at `edge`.
pub(crate) fn on_page_edge(x: f64, edge: f64) -> bool {
    (x - edge).abs() <= ON_PAGE_EDGE
}

/// No object is made smaller than this along an axis, in points.
pub(crate) const MIN_SIZE: f64 = 0.01;

/// What a line is. An edge equally far from two lines keeps to the kind that comes first here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LineKind {
    RulerGuide,
    Column,
    Margin,
    Bleed,
    PageEdge,
}

/// Which edge of an object or of a column: the left or top one, or the right or bottom one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Low,
    High,
}

/// A line before and after the change, in spread coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Line {
    pub kind: LineKind,
    /// For a column's edge, which edge it is.
    pub side: Option<Side>,
    pub old: f64,
    pub new: f64,
}

/// Each column's low and high edge, in order.
type Columns = Vec<(f64, f64)>;

/// A page along one axis, each pair low then high, in spread coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageAxis {
    pub page: (f64, f64),
    pub bleed: (f64, f64),
    pub margin: (f64, f64),
    /// Each column's edges; none along the vertical axis.
    pub columns: Columns,
}

impl PageAxis {
    /// Whether the margins leave a box inside the page.
    pub fn margins_fit(&self) -> bool {
        let (m, p) = (self.margin, self.page);
        m.1 - m.0 > SAME && m.0 >= p.0 - SAME && m.1 <= p.1 + SAME
    }

    /// The columns when they lie in order inside the margins. Gutters wider than the margin box
    /// push columns out of it, and such columns give no lines.
    fn usable_columns(&self) -> &[(f64, f64)] {
        let mut at = self.margin.0 - SAME;
        for &(a, b) in &self.columns {
            if a < at - SAME || b < a {
                return &[];
            }
            at = b;
        }
        if at <= self.margin.1 + SAME { &self.columns } else { &[] }
    }
}

/// Where the lines of a page went along one axis.
#[derive(Clone, Debug)]
pub(crate) struct AxisMap {
    /// Page, bleed, margin and column lines in order along the axis, old and new.
    lines: Vec<Line>,
    /// The two edges of the page.
    edges: Option<[Line; 2]>,
    /// The columns before and after a change of their number. Their edges are not in `lines`:
    /// they don't correspond one to one.
    recount: Option<(Columns, Columns)>,
}

/// A line found near an edge.
#[derive(Clone, Copy, Debug)]
struct Hit {
    /// The edge's new place: the line's, plus the distance the edge had from it.
    to: f64,
    /// Set when the line is an edge of one of the columns whose number changes.
    column: Option<ColumnEdge>,
}

#[derive(Clone, Copy, Debug)]
struct ColumnEdge {
    index: usize,
    side: Side,
    /// How far from it the object's edge was.
    offset: f64,
}

impl AxisMap {
    /// The map from `old` to `new`, or `None` when the margins no longer leave a box although
    /// they did before. Margins that already left none give no lines, and neither does a bleed of
    /// zero: what ends at the page edge there doesn't bleed, and stays there when a bleed is set.
    pub fn new(old: &PageAxis, new: &PageAxis) -> Option<AxisMap> {
        let margins = old.margins_fit();
        if margins && !new.margins_fit() {
            return None;
        }
        let line = |kind, side, old, new| Line { kind, side, old, new };
        // A negative bleed or a margin a rounding error outside the page would put the lines out
        // of order, so each line is held to the ones outside it.
        let (op, np) = (old.page, new.page);
        let edges = [line(LineKind::PageEdge, None, op.0, np.0), line(LineKind::PageEdge, None, op.1, np.1)];
        let mut lines = Vec::new();
        if op.0 - old.bleed.0 > SAME {
            lines.push(line(LineKind::Bleed, None, old.bleed.0, new.bleed.0.min(np.0)));
        }
        lines.push(edges[0]);
        let mut recount = None;
        if margins {
            let om = (old.margin.0.max(op.0), old.margin.1.min(op.1));
            let nm = (new.margin.0.max(np.0), new.margin.1.min(np.1));
            let (a, b) = (old.usable_columns(), new.usable_columns());
            lines.push(line(LineKind::Margin, None, om.0, nm.0));
            if a.len() == b.len() {
                let into = |v: f64, m: (f64, f64)| v.max(m.0).min(m.1);
                for (o, n) in a.iter().zip(b) {
                    lines.push(line(LineKind::Column, Some(Side::Low), into(o.0, om), into(n.0, nm)));
                    lines.push(line(LineKind::Column, Some(Side::High), into(o.1, om), into(n.1, nm)));
                }
            } else if a.len() > 1 && !b.is_empty() {
                // A page of one column shows no column guides: what fills it keeps to the margins.
                recount = Some((a.to_vec(), b.to_vec()));
            }
            lines.push(line(LineKind::Margin, None, om.1, nm.1));
        }
        lines.push(edges[1]);
        if old.bleed.1 - op.1 > SAME {
            lines.push(line(LineKind::Bleed, None, old.bleed.1, new.bleed.1.max(np.1)));
        }
        let finite = |l: &Line| l.old.is_finite() && l.new.is_finite();
        lines.retain(finite);
        Some(AxisMap { lines, edges: edges.iter().all(finite).then_some(edges), recount })
    }

    /// The map of a page that only moved by `by`.
    pub fn moved(by: f64) -> AxisMap {
        AxisMap { lines: vec![Line { kind: LineKind::PageEdge, side: None, old: 0.0, new: by }], edges: None, recount: None }
    }

    /// Where `x` goes: on a line with it, between two lines in proportion, and outside the
    /// outermost line at its distance from it.
    pub fn at(&self, x: f64) -> f64 {
        if let Some(hit) = pick(x, None, SAME, self.lines.iter().map(|l| candidate(x, l))) {
            return hit.to;
        }
        let i = self.lines.partition_point(|l| l.old <= x);
        match (i.checked_sub(1).and_then(|i| self.lines.get(i)), self.lines.get(i)) {
            // Both are more than `SAME` from `x`, so the division is safe.
            (Some(a), Some(b)) => a.new + (x - a.old) * (b.new - a.new) / (b.old - a.old),
            (Some(l), None) | (None, Some(l)) => x + (l.new - l.old),
            (None, None) => x,
        }
    }

    /// Where a ruler guide at `x` goes: as [`at`](Self::at), but one on a page edge stays on it,
    /// also where a margin or the bleed was, as far off it as before.
    pub fn guide_at(&self, x: f64) -> f64 {
        let on_edge = self.edges.iter().flatten().find(|l| on_page_edge(x, l.old));
        on_edge.map_or_else(|| self.at(x), |l| l.new + (x - l.old))
    }

    /// The columns an object spanning old columns `first..=last` spans now: it starts in the
    /// column the same way along and keeps its number of columns, as far as there are that many.
    fn recounted(old: usize, new: usize, first: usize, last: usize) -> (usize, usize) {
        let span = (last - first + 1).min(new);
        let start = (first * new / old).min(new - span);
        (start, start + span - 1)
    }
}

fn column_edge(columns: &[(f64, f64)], i: usize, side: Side) -> f64 {
    columns.get(i).map_or(0.0, |c| if side == Side::Low { c.0 } else { c.1 })
}

/// A line as [`pick`] judges it: its old place, kind and side, and where `x` goes if it is picked.
type Candidate = (f64, LineKind, Option<Side>, Hit);

fn candidate(x: f64, l: &Line) -> Candidate {
    (l.old, l.kind, l.side, Hit { to: l.new + (x - l.old), column: None })
}

/// Of the lines within `zone` of `x`, the one an edge on `side` keeps to: the nearest; of equally
/// near ones the first kind, then a column edge on the same side.
fn pick(x: f64, side: Option<Side>, zone: f64, lines: impl Iterator<Item = Candidate>) -> Option<Hit> {
    let mut best: Option<(f64, (LineKind, bool), Hit)> = None;
    for (at, kind, line_side, hit) in lines {
        let d = (x - at).abs();
        if d.is_nan() || d > zone + SAME {
            continue;
        }
        let rank = (kind, line_side.is_some() && side.is_some() && line_side != side);
        let better = best.is_none_or(|(bd, br, _)| if (d - bd).abs() > SAME { d < bd } else { rank < br });
        if better {
            best = Some((d, rank, hit));
        }
    }
    best.map(|(_, _, hit)| hit)
}

/// What surrounds one edge of an object: the lines of the page it is on, and the ruler guides there.
#[derive(Clone, Copy)]
pub(crate) struct Near<'a> {
    pub map: &'a AxisMap,
    pub guides: &'a [Line],
}

impl Near<'_> {
    fn hit(&self, x: f64, side: Side, zone: f64) -> Option<Hit> {
        let fixed = self.map.lines.iter().chain(self.guides).map(|l| candidate(x, l));
        let recounted = self.map.recount.iter().flat_map(|(old, new)| {
            old.iter().enumerate().flat_map(move |(index, c)| {
                let (i, _) = AxisMap::recounted(old.len(), new.len(), index, index);
                [(c.0, Side::Low), (c.1, Side::High)].map(|(at, side)| {
                    let offset = x - at;
                    let hit = Hit { to: column_edge(new, i, side) + offset, column: Some(ColumnEdge { index, side, offset }) };
                    (at, LineKind::Column, Some(side), hit)
                })
            })
        });
        pick(x, Some(side), zone, fixed.chain(recounted))
    }
}

/// An object along one axis after the change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    pub lo: f64,
    pub hi: f64,
    /// Which edges keep to a line.
    pub held: (bool, bool),
}

impl Span {
    /// This span for an object `size` long before, unless it is too short: then the object keeps
    /// its size, with its held edge in place, or else its centre.
    pub fn at_least_minimum(self, size: f64) -> Span {
        if size >= MIN_SIZE && self.hi - self.lo >= MIN_SIZE {
            return self;
        }
        let (lo, hi) = match self.held {
            (true, false) => (self.lo, self.lo + size),
            (false, true) => (self.hi - size, self.hi),
            _ => around((self.lo + self.hi) / 2.0, size),
        };
        Span { lo, hi, ..self }
    }
}

fn around(centre: f64, size: f64) -> (f64, f64) {
    (centre - size / 2.0, centre + size / 2.0)
}

/// How an object is placed along one axis. Its edges can lie over different pages of a spread, so
/// each has its own surroundings.
pub(crate) struct AxisRule<'a> {
    pub low: Near<'a>,
    pub high: Near<'a>,
    /// How near a line an edge must be to keep to it.
    pub zone: f64,
}

impl AxisRule<'_> {
    pub fn place(&self, lo: f64, hi: f64) -> Span {
        let size = hi - lo;
        let (a, b) = (self.low.hit(lo, Side::Low, self.zone), self.high.hit(hi, Side::High, self.zone));
        let (mut to_lo, mut to_hi) = (a.map(|h| h.to), b.map(|h| h.to));
        // An object that starts at the start of one column and ends at the end of another.
        if let (Some(first), Some(last)) = (a.and_then(|h| h.column), b.and_then(|h| h.column))
            && (first.side, last.side) == (Side::Low, Side::High)
            && first.index <= last.index
            && std::ptr::eq(self.low.map, self.high.map)
            && let Some((old, new)) = &self.low.map.recount
        {
            let (i, j) = AxisMap::recounted(old.len(), new.len(), first.index, last.index);
            to_lo = Some(column_edge(new, i, Side::Low) + first.offset);
            to_hi = Some(column_edge(new, j, Side::High) + last.offset);
        }
        // What fills the page goes on filling it, whatever other lines were at its edges.
        if let (Some([first, _]), Some([_, last])) = (&self.low.map.edges, &self.high.map.edges)
            && on_page_edge(lo, first.old)
            && on_page_edge(hi, last.old)
        {
            to_lo = Some(first.new + (lo - first.old));
            to_hi = Some(last.new + (hi - last.old));
        }
        let held = (to_lo.is_some(), to_hi.is_some());
        let (lo, hi) = (to_lo.unwrap_or_else(|| self.low.map.at(lo)), to_hi.unwrap_or_else(|| self.high.map.at(hi)));
        Span { lo, hi, held }.at_least_minimum(size)
    }
}
