//! The attributes a cell or table style can set, by the names commands report, and the
//! comparison of a style with a cell or table (what it sets, where they differ).

use serde::{Deserialize, Serialize};

use super::{AltFillsAttrs, AltStrokesAttrs, CellStrokeAttrs, CellStyle, TableStyle};
use crate::table::{AltFills, AltStrokes, Cell, CellStroke, Table, TableOptions};

/// A cell style attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CellAttr {
    Fill,
    FillTint,
    InsetTop,
    InsetLeft,
    InsetBottom,
    InsetRight,
    Vj,
    FirstBaseline,
    FirstBaselineMin,
    StrokeTop,
    StrokeLeft,
    StrokeBottom,
    StrokeRight,
    ParagraphStyle,
}

impl CellAttr {
    pub const ALL: [CellAttr; 14] = [
        CellAttr::Fill,
        CellAttr::FillTint,
        CellAttr::InsetTop,
        CellAttr::InsetLeft,
        CellAttr::InsetBottom,
        CellAttr::InsetRight,
        CellAttr::Vj,
        CellAttr::FirstBaseline,
        CellAttr::FirstBaselineMin,
        CellAttr::StrokeTop,
        CellAttr::StrokeLeft,
        CellAttr::StrokeBottom,
        CellAttr::StrokeRight,
        CellAttr::ParagraphStyle,
    ];

    /// The JSON name.
    pub fn name(self) -> &'static str {
        match self {
            CellAttr::Fill => "fill",
            CellAttr::FillTint => "fillTint",
            CellAttr::InsetTop => "insetTop",
            CellAttr::InsetLeft => "insetLeft",
            CellAttr::InsetBottom => "insetBottom",
            CellAttr::InsetRight => "insetRight",
            CellAttr::Vj => "vj",
            CellAttr::FirstBaseline => "firstBaseline",
            CellAttr::FirstBaselineMin => "firstBaselineMin",
            CellAttr::StrokeTop => "strokeTop",
            CellAttr::StrokeLeft => "strokeLeft",
            CellAttr::StrokeBottom => "strokeBottom",
            CellAttr::StrokeRight => "strokeRight",
            CellAttr::ParagraphStyle => "paragraphStyle",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == s)
    }
}

/// A table style attribute (the table options a table style sets).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TableAttr {
    BorderTop,
    BorderLeft,
    BorderBottom,
    BorderRight,
    RowFills,
    ColumnFills,
    RowStrokes,
    ColumnStrokes,
    SpaceBefore,
    SpaceAfter,
}

impl TableAttr {
    pub const ALL: [TableAttr; 10] = [
        TableAttr::BorderTop,
        TableAttr::BorderLeft,
        TableAttr::BorderBottom,
        TableAttr::BorderRight,
        TableAttr::RowFills,
        TableAttr::ColumnFills,
        TableAttr::RowStrokes,
        TableAttr::ColumnStrokes,
        TableAttr::SpaceBefore,
        TableAttr::SpaceAfter,
    ];

    /// The JSON name.
    pub fn name(self) -> &'static str {
        match self {
            TableAttr::BorderTop => "borderTop",
            TableAttr::BorderLeft => "borderLeft",
            TableAttr::BorderBottom => "borderBottom",
            TableAttr::BorderRight => "borderRight",
            TableAttr::RowFills => "rowFills",
            TableAttr::ColumnFills => "columnFills",
            TableAttr::RowStrokes => "rowStrokes",
            TableAttr::ColumnStrokes => "columnStrokes",
            TableAttr::SpaceBefore => "spaceBefore",
            TableAttr::SpaceAfter => "spaceAfter",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == s)
    }
}

impl CellAttr {
    /// The side (top, left, bottom, right) of an inset or stroke attribute.
    fn side(self) -> usize {
        match self {
            CellAttr::InsetLeft | CellAttr::StrokeLeft => 1,
            CellAttr::InsetBottom | CellAttr::StrokeBottom => 2,
            CellAttr::InsetRight | CellAttr::StrokeRight => 3,
            _ => 0,
        }
    }
}

impl TableAttr {
    /// The side (top, left, bottom, right) of a border attribute.
    fn side(self) -> usize {
        match self {
            TableAttr::BorderLeft => 1,
            TableAttr::BorderBottom => 2,
            TableAttr::BorderRight => 3,
            _ => 0,
        }
    }
}

const TOLERANCE: f64 = 1e-6;

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOLERANCE
}

fn same_tint(a: f32, b: f32) -> bool {
    same(f64::from(a), f64::from(b))
}

fn same_stroke(a: &CellStroke, b: &CellStroke) -> bool {
    same(a.weight, b.weight)
        && a.color == b.color
        && same_tint(a.tint, b.tint)
        && a.kind == b.kind
        && a.gap_color == b.gap_color
        && same_tint(a.gap_tint, b.gap_tint)
}

fn same_fills(a: &Option<AltFills>, b: &Option<AltFills>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.first == b.first
                && a.first_color == b.first_color
                && same_tint(a.first_tint, b.first_tint)
                && a.next == b.next
                && a.next_color == b.next_color
                && same_tint(a.next_tint, b.next_tint)
                && a.skip_first == b.skip_first
                && a.skip_last == b.skip_last
        }
        _ => false,
    }
}

fn same_alt_strokes(a: &Option<AltStrokes>, b: &Option<AltStrokes>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.first == b.first
                && a.next == b.next
                && same_stroke(&a.first_stroke, &b.first_stroke)
                && same_stroke(&a.next_stroke, &b.next_stroke)
                && a.skip_first == b.skip_first
                && a.skip_last == b.skip_last
        }
        _ => false,
    }
}

/// Whether applying `attrs` changes `stroke`. Attributes `attrs` leaves unset keep the stroke's
/// own values, so only the set ones are compared.
fn edge_differs(attrs: &CellStrokeAttrs, stroke: &CellStroke) -> bool {
    let mut want = stroke.clone();
    attrs.apply_to(&mut want);
    !same_stroke(&want, stroke)
}

fn is_stroke(a: CellAttr) -> bool {
    matches!(a, CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight)
}

/// The stroke attributes `edge` sets go back to `blank`'s on edge `i` of `cell`. The cell's other
/// attributes on the edge stay, and the edge stays formatted while any of them differ from `blank`'s.
fn reset_edge(edge: &CellStrokeAttrs, cell: &mut Cell, i: usize, blank: &Cell) {
    edge.taken_from(&blank.strokes[i]).apply_to(&mut cell.strokes[i]);
    if same_stroke(&cell.strokes[i], &blank.strokes[i]) {
        cell.border_overrides[i] = blank.border_overrides[i];
        cell.stroke_defined[i] = blank.stroke_defined[i];
        cell.stroke_priorities[i] = blank.stroke_priorities[i];
    }
}

/// The paragraph style all of `cell`'s paragraphs use, when they share one.
fn uniform_paragraph_style(cell: &Cell) -> Option<&str> {
    let (first, rest) = cell.text.paras.split_first()?;
    rest.iter().all(|p| p.style == first.style).then_some(first.style.as_str())
}

impl CellStrokeAttrs {
    /// The attributes set here, holding the values of `stroke`.
    fn taken_from(&self, stroke: &CellStroke) -> Self {
        Self {
            weight: self.weight.map(|_| stroke.weight),
            color: self.color.as_ref().map(|_| stroke.color.clone()),
            tint: self.tint.map(|_| stroke.tint),
            kind: self.kind.as_ref().map(|_| stroke.kind.clone()),
            gap_color: self.gap_color.as_ref().map(|_| stroke.gap_color.clone()),
            gap_tint: self.gap_tint.map(|_| stroke.gap_tint),
        }
    }

    /// The attributes set here whose value `stroke` doesn't hold.
    fn differing_from(&self, stroke: &CellStroke) -> Self {
        Self {
            weight: self.weight.filter(|&v| !same(v, stroke.weight)),
            color: self.color.clone().filter(|v| *v != stroke.color),
            tint: self.tint.filter(|&v| !same_tint(v, stroke.tint)),
            kind: self.kind.clone().filter(|v| *v != stroke.kind),
            gap_color: self.gap_color.clone().filter(|v| *v != stroke.gap_color),
            gap_tint: self.gap_tint.filter(|&v| !same_tint(v, stroke.gap_tint)),
        }
    }

    /// The attributes set here that `other` doesn't set.
    fn without(&self, other: &Self) -> Self {
        Self {
            weight: self.weight.filter(|_| other.weight.is_none()),
            color: self.color.clone().filter(|_| other.color.is_none()),
            tint: self.tint.filter(|_| other.tint.is_none()),
            kind: self.kind.clone().filter(|_| other.kind.is_none()),
            gap_color: self.gap_color.clone().filter(|_| other.gap_color.is_none()),
            gap_tint: self.gap_tint.filter(|_| other.gap_tint.is_none()),
        }
    }
}

impl AltFillsAttrs {
    /// The attributes set here, holding the values of `fills`. No fills reads as zero counts for
    /// both runs, so applying the result gives no fills again.
    fn taken_from(&self, fills: &Option<AltFills>) -> Self {
        let Some(fills) = fills else {
            let off = AltFills { first: 0, next: 0, ..AltFills::default() };
            return Self { first: Some(0), next: Some(0), ..self.taken_from(&Some(off)) };
        };
        // The table's look as a style holds it (a first count of 0 with a second run becomes the same look with the
        // first run set).
        let v = AltFillsAttrs::from_table_fills(fills);
        // When the first run was set to keep the look, a style that sets any part of that run takes all of it.
        let first_run = self.first.is_some() || self.first_color.is_some() || self.first_tint.is_some();
        let promoted = first_run && fills.first == 0 && fills.next > 0;
        Self {
            first: if promoted { v.first } else { self.first.and(v.first) },
            first_color: if promoted { v.first_color } else { self.first_color.as_ref().and(v.first_color) },
            first_tint: if promoted { v.first_tint } else { self.first_tint.and(v.first_tint) },
            next: self.next.and(v.next),
            next_color: self.next_color.as_ref().and(v.next_color),
            next_tint: self.next_tint.and(v.next_tint),
            skip_first: self.skip_first.and(v.skip_first),
            skip_last: self.skip_last.and(v.skip_last),
        }
    }

    /// The attributes set here go back to those of no fills, the others stay; a pattern whose
    /// runs both end at zero is no fills.
    fn reset(&self, fills: &mut Option<AltFills>) {
        if fills.is_none() {
            return;
        }
        let off = Some(AltFills { first: 0, next: 0, ..AltFills::default() });
        self.taken_from(&off).apply_to(fills);
    }
}

impl AltStrokesAttrs {
    /// The attributes set here, holding the values of `strokes` (none reads as zero counts).
    fn taken_from(&self, strokes: &Option<AltStrokes>) -> Self {
        let off = AltStrokes::default();
        let v = strokes.as_ref().unwrap_or(&off);
        Self {
            first: self.first.map(|_| v.first),
            next: self.next.map(|_| v.next),
            first_stroke: self.first_stroke.taken_from(&v.first_stroke),
            next_stroke: self.next_stroke.taken_from(&v.next_stroke),
            skip_first: self.skip_first.map(|_| v.skip_first),
            skip_last: self.skip_last.map(|_| v.skip_last),
        }
    }

    /// The attributes set here go back to those of no strokes, the others stay; a pattern left
    /// equal to no strokes is none.
    fn reset(&self, strokes: &mut Option<AltStrokes>) {
        if strokes.is_none() {
            return;
        }
        let off = Some(AltStrokes::default());
        self.taken_from(&off).apply_to(strokes);
        if same_alt_strokes(strokes, &off) {
            *strokes = None;
        }
    }
}

impl CellStyle {
    /// The inset this style sets on side `i`: a per-side value over the uniform `insets`.
    fn inset(&self, i: usize) -> Option<f64> {
        self.inset_overrides[i].or(self.insets.map(|v| v[i]))
    }

    /// The stroke attributes this style sets on edge `i`: the edge's own over the uniform `stroke`.
    fn edge(&self, i: usize) -> CellStrokeAttrs {
        let mut out = self.stroke.as_ref().map(CellStrokeAttrs::from_stroke).unwrap_or_default();
        out.merge(&self.strokes[i]);
        out
    }

    fn sets(&self, a: CellAttr) -> bool {
        match a {
            CellAttr::Fill => self.fill.is_some(),
            CellAttr::FillTint => self.fill_tint.is_some(),
            CellAttr::InsetTop | CellAttr::InsetLeft | CellAttr::InsetBottom | CellAttr::InsetRight => self.inset(a.side()).is_some(),
            CellAttr::Vj => self.vj.is_some(),
            CellAttr::FirstBaseline => self.first_baseline.is_some(),
            CellAttr::FirstBaselineMin => self.first_baseline_min.is_some(),
            CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight => !self.edge(a.side()).is_empty(),
            CellAttr::ParagraphStyle => self.paragraph_style.is_some(),
        }
    }

    fn differs_in(&self, a: CellAttr, cell: &Cell) -> bool {
        match a {
            CellAttr::Fill => self.fill.as_ref().is_some_and(|v| *v != cell.fill),
            CellAttr::FillTint => self.fill_tint.is_some_and(|v| !same_tint(v, cell.fill_tint)),
            CellAttr::InsetTop | CellAttr::InsetLeft | CellAttr::InsetBottom | CellAttr::InsetRight => {
                let i = a.side();
                self.inset(i).is_some_and(|v| !same(v, cell.insets[i]))
            }
            CellAttr::Vj => self.vj.is_some_and(|v| v != cell.vj),
            CellAttr::FirstBaseline => self.first_baseline.is_some_and(|v| v != cell.first_baseline),
            CellAttr::FirstBaselineMin => self.first_baseline_min.is_some_and(|v| !same(v, cell.first_baseline_min)),
            CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight => {
                let i = a.side();
                edge_differs(&self.edge(i), &cell.strokes[i])
            }
            CellAttr::ParagraphStyle => self.paragraph_style.as_ref().is_some_and(|ps| cell.text.paras.iter().any(|p| p.style != *ps)),
        }
    }

    /// The attributes this style sets (call it on a resolved style to include inherited ones).
    pub fn defined(&self) -> Vec<CellAttr> {
        CellAttr::ALL.into_iter().filter(|&a| self.sets(a)).collect()
    }

    /// The attributes this style sets where `cell` holds another value than [`Self::apply_to`]
    /// would write.
    pub fn differs(&self, cell: &Cell) -> Vec<CellAttr> {
        CellAttr::ALL.into_iter().filter(|&a| self.differs_in(a, cell)).collect()
    }

    /// The attributes of [`Self::differs`] that Redefine can take from `cell`: the paragraph
    /// style only when all the cell's paragraphs share one, since no single style removes a
    /// mixed override.
    pub fn redefinable(&self, cell: &Cell) -> Vec<CellAttr> {
        let mut out = self.differs(cell);
        if uniform_paragraph_style(cell).is_none() {
            out.retain(|&a| a != CellAttr::ParagraphStyle);
        }
        out
    }

    /// [`Self::apply_to`] restricted to `attrs`; the cell keeps its style name.
    pub fn apply_only(&self, cell: &mut Cell, attrs: &[CellAttr]) {
        for &a in attrs {
            match a {
                CellAttr::Fill => {
                    if let Some(v) = &self.fill {
                        cell.fill = v.clone();
                    }
                }
                CellAttr::FillTint => {
                    if let Some(v) = self.fill_tint {
                        cell.fill_tint = v;
                    }
                }
                CellAttr::InsetTop | CellAttr::InsetLeft | CellAttr::InsetBottom | CellAttr::InsetRight => {
                    let i = a.side();
                    if let Some(v) = self.inset(i) {
                        cell.insets[i] = v;
                    }
                }
                CellAttr::Vj => {
                    if let Some(v) = self.vj {
                        cell.vj = v;
                    }
                }
                CellAttr::FirstBaseline => {
                    if let Some(v) = self.first_baseline {
                        cell.first_baseline = v;
                    }
                }
                CellAttr::FirstBaselineMin => {
                    if let Some(v) = self.first_baseline_min {
                        cell.first_baseline_min = v;
                    }
                }
                CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight => {
                    let i = a.side();
                    let edge = self.edge(i);
                    if !edge.is_empty() {
                        edge.apply_to(&mut cell.strokes[i]);
                        cell.border_overrides[i] = true;
                        cell.stroke_defined[i] = true;
                    }
                }
                CellAttr::ParagraphStyle => {
                    if let Some(ps) = &self.paragraph_style {
                        for p in &mut cell.text.paras {
                            p.style = ps.clone();
                        }
                        cell.text.rev = cell.text.rev.wrapping_add(1);
                    }
                }
            }
        }
    }

    /// The attributes of `attrs` go back to a new cell's values; the cell keeps its style name.
    /// On a stroke edge only the stroke attributes this style sets go back, so the cell's own
    /// others stay, and the edge stays formatted while any of them differ from a new cell's.
    pub fn reset_only(&self, cell: &mut Cell, attrs: &[CellAttr]) {
        let blank = Cell::default();
        for &a in attrs {
            match a {
                CellAttr::Fill => cell.fill = blank.fill.clone(),
                CellAttr::FillTint => cell.fill_tint = blank.fill_tint,
                CellAttr::InsetTop | CellAttr::InsetLeft | CellAttr::InsetBottom | CellAttr::InsetRight => {
                    let i = a.side();
                    cell.insets[i] = blank.insets[i];
                }
                CellAttr::Vj => cell.vj = blank.vj,
                CellAttr::FirstBaseline => cell.first_baseline = blank.first_baseline,
                CellAttr::FirstBaselineMin => cell.first_baseline_min = blank.first_baseline_min,
                CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight => {
                    reset_edge(&self.edge(a.side()), cell, a.side(), &blank);
                }
                CellAttr::ParagraphStyle => {}
            }
        }
    }

    /// Deleting the styles of `chain` (resolved, in the order they were applied) with their
    /// formatting: what they set goes back to a new cell's values, except where `cell` overrides
    /// the value the chain gave it; the cell keeps its style name. Overrides count against the
    /// chain's winning values before anything is reset, so a lower style whose value equals the
    /// cell's own doesn't reset what the cell set over a higher one. A stroke edge goes field by
    /// field: the fields the cell overrides stay and the edge's other fields the chain sets reset.
    pub fn reset_chain(chain: &[CellStyle], cell: &mut Cell) {
        let mut effective = CellStyle::default();
        for style in chain {
            effective.merge(style);
        }
        let mut overridden = effective.differs(cell);
        // A fill is its colour and tint together: a cell that overrides either keeps both, so a
        // hand-set tint never ends up on a colour the strip took away (or the reverse).
        let fill = [CellAttr::Fill, CellAttr::FillTint];
        if fill.iter().any(|a| overridden.contains(a)) {
            for a in fill {
                if !overridden.contains(&a) {
                    overridden.push(a);
                }
            }
        }
        let kept: [CellStrokeAttrs; 4] = std::array::from_fn(|i| effective.edge(i).differing_from(&cell.strokes[i]));
        let blank = Cell::default();
        for style in chain {
            let attrs: Vec<_> = style.defined().into_iter().filter(|&a| !is_stroke(a) && !overridden.contains(&a)).collect();
            style.reset_only(cell, &attrs);
            for (i, kept) in kept.iter().enumerate() {
                let edge = style.edge(i).without(kept);
                if !edge.is_empty() {
                    reset_edge(&edge, cell, i, &blank);
                }
            }
        }
    }

    /// Redefine: for each of `attrs`, this style's own value takes `cell`'s, for what `resolved`
    /// (this style resolved through its based-on chain) sets. An inherited attribute becomes the
    /// style's own; an attribute `resolved` does not set is not added.
    pub fn redefine_from(&mut self, resolved: &CellStyle, cell: &Cell, attrs: &[CellAttr]) {
        for &a in attrs.iter().filter(|&&a| resolved.sets(a)) {
            match a {
                CellAttr::Fill => self.fill = Some(cell.fill.clone()),
                CellAttr::FillTint => self.fill_tint = Some(cell.fill_tint),
                CellAttr::InsetTop | CellAttr::InsetLeft | CellAttr::InsetBottom | CellAttr::InsetRight => {
                    let i = a.side();
                    self.inset_overrides[i] = Some(cell.insets[i]);
                }
                CellAttr::Vj => self.vj = Some(cell.vj),
                CellAttr::FirstBaseline => self.first_baseline = Some(cell.first_baseline),
                CellAttr::FirstBaselineMin => self.first_baseline_min = Some(cell.first_baseline_min),
                CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight => {
                    let i = a.side();
                    let taken = resolved.edge(i).taken_from(&cell.strokes[i]);
                    self.strokes[i].merge(&taken);
                }
                CellAttr::ParagraphStyle => {
                    if let Some(ps) = uniform_paragraph_style(cell) {
                        self.paragraph_style = Some(ps.to_owned());
                    }
                }
            }
        }
    }
}

impl TableStyle {
    /// The border attributes this style sets on side `i`: the side's own over the uniform `border`.
    fn border_edge(&self, i: usize) -> CellStrokeAttrs {
        let mut out = self.border.as_ref().map(CellStrokeAttrs::from_stroke).unwrap_or_default();
        out.merge(&self.borders[i]);
        out
    }

    /// The row fill attributes this style sets: `row_fills` over the complete `alt_rows`.
    pub(super) fn row_fill_attrs(&self) -> AltFillsAttrs {
        let mut out = self.alt_rows.as_ref().map(AltFillsAttrs::from_fills).unwrap_or_default();
        out.merge(&self.row_fills);
        out
    }

    fn sets(&self, a: TableAttr) -> bool {
        match a {
            TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight => !self.border_edge(a.side()).is_empty(),
            TableAttr::RowFills => !self.row_fill_attrs().is_empty(),
            TableAttr::ColumnFills => !self.column_fills.is_empty(),
            TableAttr::RowStrokes => !self.row_strokes.is_empty(),
            TableAttr::ColumnStrokes => !self.column_strokes.is_empty(),
            TableAttr::SpaceBefore => self.space_before.is_some(),
            TableAttr::SpaceAfter => self.space_after.is_some(),
        }
    }

    fn differs_in(&self, a: TableAttr, t: &Table) -> bool {
        let o = &t.options;
        match a {
            TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight => {
                let i = a.side();
                edge_differs(&self.border_edge(i), o.border_for(i))
            }
            TableAttr::RowFills | TableAttr::ColumnFills => {
                let (attrs, have) =
                    if a == TableAttr::RowFills { (self.row_fill_attrs(), &o.alt_rows) } else { (self.column_fills.clone(), &o.alt_cols) };
                let mut want = have.clone();
                attrs.apply_to(&mut want);
                !same_fills(&want, have)
            }
            TableAttr::RowStrokes | TableAttr::ColumnStrokes => {
                let (attrs, have) =
                    if a == TableAttr::RowStrokes { (&self.row_strokes, &o.row_strokes) } else { (&self.column_strokes, &o.column_strokes) };
                let mut want = have.clone();
                attrs.apply_to(&mut want);
                !same_alt_strokes(&want, have)
            }
            TableAttr::SpaceBefore => self.space_before.is_some_and(|v| !same(v, o.space_before)),
            TableAttr::SpaceAfter => self.space_after.is_some_and(|v| !same(v, o.space_after)),
        }
    }

    /// The table attributes this style sets (call it on a resolved style to include inherited ones).
    pub fn defined(&self) -> Vec<TableAttr> {
        TableAttr::ALL.into_iter().filter(|&a| self.sets(a)).collect()
    }

    /// The table attributes this style sets where `t` holds another value than
    /// [`Self::apply_to`] would write. Region cell styles are compared per cell, with
    /// [`CellStyle::differs`].
    pub fn differs(&self, t: &Table) -> Vec<TableAttr> {
        TableAttr::ALL.into_iter().filter(|&a| self.differs_in(a, t)).collect()
    }

    /// The table options of [`Self::apply_to`] restricted to `attrs`; cells and the table's
    /// style name are left as they are.
    pub fn apply_only(&self, t: &mut Table, attrs: &[TableAttr]) {
        let o = &mut t.options;
        let sides: Vec<usize> = attrs
            .iter()
            .filter(|a| matches!(a, TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight))
            .map(|a| a.side())
            .filter(|&i| !self.border_edge(i).is_empty())
            .collect();
        if !sides.is_empty() {
            let mut borders = std::array::from_fn::<_, 4, _>(|i| o.border_for(i).clone());
            for i in sides {
                self.border_edge(i).apply_to(&mut borders[i]);
            }
            // Keep the legacy uniform accessor representative, as `apply_to` does.
            o.border = borders[0].clone();
            o.borders = borders.map(Some);
        }
        for &a in attrs {
            match a {
                TableAttr::RowFills => self.row_fill_attrs().apply_to(&mut o.alt_rows),
                TableAttr::ColumnFills => self.column_fills.apply_to(&mut o.alt_cols),
                TableAttr::RowStrokes => self.row_strokes.apply_to(&mut o.row_strokes),
                TableAttr::ColumnStrokes => self.column_strokes.apply_to(&mut o.column_strokes),
                TableAttr::SpaceBefore => {
                    if let Some(v) = self.space_before {
                        o.space_before = v;
                    }
                }
                TableAttr::SpaceAfter => {
                    if let Some(v) = self.space_after {
                        o.space_after = v;
                    }
                }
                TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight => {}
            }
        }
    }

    /// The table options of `attrs` go back to a new table's values, field by field: on a border
    /// side or a fill or stroke pattern only the attributes this style sets, so the table's own
    /// others stay. Cells and the table's style name are left as they are.
    pub fn reset_only(&self, t: &mut Table, attrs: &[TableAttr]) {
        let blank = TableOptions::default();
        let o = &mut t.options;
        let sides: Vec<usize> = attrs
            .iter()
            .filter(|a| matches!(a, TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight))
            .map(|a| a.side())
            .collect();
        if !sides.is_empty() {
            let mut borders = std::array::from_fn::<_, 4, _>(|i| o.border_for(i).clone());
            for i in sides {
                self.border_edge(i).taken_from(blank.border_for(i)).apply_to(&mut borders[i]);
            }
            // Keep the legacy uniform accessor representative, as `apply_only` does.
            o.border = borders[0].clone();
            o.borders = borders.map(Some);
        }
        for &a in attrs {
            match a {
                TableAttr::RowFills => self.row_fill_attrs().reset(&mut o.alt_rows),
                TableAttr::ColumnFills => self.column_fills.reset(&mut o.alt_cols),
                TableAttr::RowStrokes => self.row_strokes.reset(&mut o.row_strokes),
                TableAttr::ColumnStrokes => self.column_strokes.reset(&mut o.column_strokes),
                TableAttr::SpaceBefore => o.space_before = blank.space_before,
                TableAttr::SpaceAfter => o.space_after = blank.space_after,
                TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight => {}
            }
        }
    }

    /// Redefine: for each of `attrs`, this style's own value takes `t`'s, for what `resolved`
    /// (this style resolved through its based-on chain) sets. An inherited attribute becomes the
    /// style's own; an attribute `resolved` does not set is not added.
    pub fn redefine_from(&mut self, resolved: &TableStyle, t: &Table, attrs: &[TableAttr]) {
        let o = &t.options;
        for &a in attrs.iter().filter(|&&a| resolved.sets(a)) {
            match a {
                TableAttr::BorderTop | TableAttr::BorderLeft | TableAttr::BorderBottom | TableAttr::BorderRight => {
                    let i = a.side();
                    let taken = resolved.border_edge(i).taken_from(o.border_for(i));
                    self.borders[i].merge(&taken);
                }
                TableAttr::RowFills => {
                    let taken = resolved.row_fill_attrs().taken_from(&o.alt_rows);
                    self.row_fills.merge(&taken);
                }
                TableAttr::ColumnFills => {
                    let taken = resolved.column_fills.taken_from(&o.alt_cols);
                    self.column_fills.merge(&taken);
                }
                TableAttr::RowStrokes => {
                    let taken = resolved.row_strokes.taken_from(&o.row_strokes);
                    self.row_strokes.merge(&taken);
                }
                TableAttr::ColumnStrokes => {
                    let taken = resolved.column_strokes.taken_from(&o.column_strokes);
                    self.column_strokes.merge(&taken);
                }
                TableAttr::SpaceBefore => self.space_before = Some(o.space_before),
                TableAttr::SpaceAfter => self.space_after = Some(o.space_after),
            }
        }
    }
}
