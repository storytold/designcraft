//! Every place styles, objects and text name a stroke style of their document (Object › Stroke
//! Styles): what comes from another document brings the ones it is drawn with.

use std::collections::BTreeSet;

use crate::Document;
use crate::attrs::ParaAttrs;
use crate::item::{Item, StrokeStyleDef, StrokeType};
use crate::story::Story;
use crate::styles::{CellStrokeAttrs, CellStyle, ObjectStyle, Styles, TableStyle};
use crate::swatch_refs::MAX_ITEM_DEPTH;
use crate::table::{AltStrokes, Table};

/// The names of the stroke styles that what was added is drawn with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StrokeStyleNames(BTreeSet<String>);

impl StrokeStyleNames {
    fn kind(&mut self, kind: &StrokeType) {
        if let StrokeType::Style { name } = kind
            && !self.0.contains(name)
        {
            self.0.insert(name.clone());
        }
    }

    fn edge(&mut self, e: &CellStrokeAttrs) {
        e.kind.iter().for_each(|k| self.kind(k));
    }

    /// A paragraph's rules and border.
    pub fn para(&mut self, p: &ParaAttrs) {
        p.rule_above.iter().chain(&p.rule_below).map(|r| &r.kind).chain(&p.border_type).for_each(|k| self.kind(k));
    }

    /// An object style's stroke.
    pub fn object_style(&mut self, o: &ObjectStyle) {
        o.stroke.iter().for_each(|s| self.kind(&s.kind));
    }

    /// A cell style's edges.
    pub fn cell_style(&mut self, c: &CellStyle) {
        c.stroke.iter().for_each(|s| self.kind(&s.kind));
        c.strokes.iter().for_each(|e| self.edge(e));
    }

    /// A table style's border and alternating strokes.
    pub fn table_style(&mut self, t: &TableStyle) {
        t.border.iter().for_each(|s| self.kind(&s.kind));
        t.borders.iter().for_each(|e| self.edge(e));
        for s in [&t.row_strokes, &t.column_strokes] {
            self.edge(&s.first_stroke);
            self.edge(&s.next_stroke);
        }
    }

    /// The stroke of `it` and of its members.
    pub(crate) fn item(&mut self, it: &Item, depth: u32) {
        if depth > MAX_ITEM_DEPTH {
            return;
        }
        self.kind(&it.stroke.kind);
        for k in it.children() {
            self.item(k, depth + 1);
        }
    }

    /// The paragraphs, tables and anchored objects of `st` and of the texts inside it (its table
    /// cells, footnotes and endnotes). The stories its anchored text frames show are not visited.
    pub(crate) fn story(&mut self, st: &Story, depth: u32) {
        if depth > MAX_ITEM_DEPTH {
            return;
        }
        st.paras.iter().for_each(|p| self.para(&p.para));
        st.objects.iter().for_each(|o| self.item(&o.item, 0));
        for t in st.tables.values() {
            self.table(t);
            t.cells.iter().for_each(|c| self.story(&c.text, depth + 1));
        }
        for note in st.notes.iter().chain(&st.endnotes) {
            self.story(&note.text, depth + 1);
        }
    }

    /// A table's borders and alternating strokes, and its cells' edges and diagonals.
    fn table(&mut self, t: &Table) {
        let o = &t.options;
        self.kind(&o.border.kind);
        o.borders.iter().flatten().for_each(|s| self.kind(&s.kind));
        for AltStrokes { first_stroke, next_stroke, .. } in o.row_strokes.iter().chain(&o.column_strokes) {
            self.kind(&first_stroke.kind);
            self.kind(&next_stroke.kind);
        }
        for c in &t.cells {
            c.strokes.iter().chain([&c.diagonal.stroke]).for_each(|s| self.kind(&s.kind));
        }
    }
}

impl Document {
    /// The stroke styles of `src` among `used` that this document has none of that name for, in
    /// `src`'s order. One this document has keeps its definition, as a style or a named swatch does.
    pub fn missing_stroke_styles(&self, src: &Document, used: &StrokeStyleNames) -> Vec<StrokeStyleDef> {
        let mut seen = BTreeSet::new();
        let has = |n: &str| self.stroke_styles.iter().any(|s| s.name == n);
        src.stroke_styles.iter().filter(|s| used.0.contains(&s.name) && !has(&s.name) && seen.insert(s.name.as_str())).cloned().collect()
    }

    /// Bring from `src` the stroke styles that the object styles added since `before` name and this
    /// document lacks.
    pub fn adopt_stroke_styles_of_object_styles_since(&mut self, src: &Document, before: &Styles) {
        let mut used = StrokeStyleNames::default();
        self.styles.object.iter().filter(|s| before.object_style(&s.name).is_none()).for_each(|s| used.object_style(s));
        let missing = self.missing_stroke_styles(src, &used);
        self.stroke_styles.extend(missing);
    }
}
