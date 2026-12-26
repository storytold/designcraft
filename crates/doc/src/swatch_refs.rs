//! Every place a document names a swatch: renaming a swatch makes them follow the new name, and
//! objects and text (with its tables and notes) pasted from another document bring the swatches
//! they name.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

use designcraft_color::{Swatch, SwatchValue};

use crate::attrs::{CharAttrs, ParaAttrs};
use crate::item::{Fill, Item, Stroke, TextFrameOptions};
use crate::story::Story;
use crate::styles::{AltFillsAttrs, AltStrokesAttrs, CellStrokeAttrs};
use crate::table::{AltFills, AltStrokes, Cell, CellStroke, Table, TableOptions};
use crate::{Document, ItemId, vars};

/// The paragraph and character styles a paste or copy from another document brought in, by name,
/// and the hidden swatches that came in under new names, as the name in the source → the name here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdoptedStyles {
    pub paragraph: BTreeSet<String>,
    pub character: BTreeSet<String>,
    pub swatches: std::collections::BTreeMap<String, String>,
}

impl AdoptedStyles {
    /// The styles `styles` of the source, their cell and table styles naming the hidden swatches
    /// that came in under new names by those: what copied tables, which name them so too, are
    /// compared with.
    pub fn source_styles(&self, styles: &Arc<crate::styles::Styles>) -> Arc<crate::styles::Styles> {
        let mut out = Arc::clone(styles);
        if !self.swatches.is_empty() {
            let rename = |v: &mut String| {
                if let Some(new) = self.swatches.get(v.as_str()) {
                    *v = new.clone();
                }
            };
            let n = Names { visit: &rename };
            let own = Arc::make_mut(&mut out);
            own.cell.iter_mut().for_each(|c| n.cell_style(c));
            own.table.iter_mut().for_each(|t| n.table_style(t));
        }
        out
    }
}

/// How deep into groups the walks here go: past it a hostile document's nesting is left alone
/// rather than exhausting the stack.
const MAX_ITEM_DEPTH: u32 = 64;

/// The stories of the text frames in `it` and its members, as deep as [`Names::item`] goes, so the
/// text that is visited belongs to the frames that are.
fn frame_stories(it: &Item, depth: u32, out: &mut BTreeSet<crate::StoryId>) {
    if depth > MAX_ITEM_DEPTH {
        return;
    }
    if let Some(tf) = it.text_frame() {
        out.insert(tf.story);
    }
    for k in it.children() {
        frame_stories(k, depth + 1, out);
    }
}

/// Collect, as `n` sees them, the swatch names in story `st` and the texts inside it (its table
/// cells, footnotes and endnotes, and theirs), and into `frames` the stories of the text frames
/// anchored in any of them. `st` is borrowed from the document and nothing of it is changed. What
/// is visited is a copy: the story's own text and runs (its tables and notes are shared, not
/// deep-copied, and left out of the copy), and each table's options and each cell, whose text is
/// copied again when it is walked in turn. So a 250 000-cell table is never copied as a whole,
/// but the text of every cell is copied twice.
fn collect_names(n: &Names, st: &Story, depth: u32, frames: &mut BTreeSet<crate::StoryId>) {
    if depth > MAX_ITEM_DEPTH {
        return;
    }
    let mut own = st.clone();
    own.tables.clear();
    own.notes.clear();
    own.endnotes.clear();
    n.story(&mut own);
    for o in &st.objects {
        frame_stories(&o.item, 0, frames);
    }
    for t in st.tables.values() {
        n.table_options(&mut t.options.clone());
        for c in &t.cells {
            n.cell(&mut c.clone());
            collect_names(n, &c.text, depth + 1, frames);
        }
    }
    for note in st.notes.iter().chain(&st.endnotes) {
        collect_names(n, &note.text, depth + 1, frames);
    }
}

/// Visits every swatch name in what it walks, as `visit` (which may change it) says.
struct Names<'a> {
    visit: &'a dyn Fn(&mut String),
}

impl Names<'_> {
    /// Rename the swatch references in every paragraph, character, object, cell and table style.
    fn styles(&self, styles: &mut crate::styles::Styles) {
        let n = self;
        for p in &mut styles.paragraph {
            n.para(&mut p.para);
            n.chars(&mut p.chars);
        }
        for c in &mut styles.character {
            n.chars(&mut c.chars);
        }
        for o in &mut styles.object {
            if let Some(f) = &mut o.fill {
                n.fill(f);
            }
            if let Some(s) = &mut o.stroke {
                n.stroke(s);
            }
            if let Some(tf) = &mut o.text_frame {
                n.frame(tf);
            }
            if let Some(e) = &mut o.effects {
                n.effects(e);
            }
        }
        for c in &mut styles.cell {
            n.cell_style(c);
        }
        for t in &mut styles.table {
            n.table_style(t);
        }
    }

    fn cell_style(&self, c: &mut crate::styles::CellStyle) {
        self.o(&mut c.fill);
        if let Some(s) = &mut c.stroke {
            self.cell_stroke(s);
        }
        for s in &mut c.strokes {
            self.stroke_attrs(s);
        }
    }

    fn table_style(&self, t: &mut crate::styles::TableStyle) {
        if let Some(b) = &mut t.border {
            self.cell_stroke(b);
        }
        for b in &mut t.borders {
            self.stroke_attrs(b);
        }
        if let Some(f) = &mut t.alt_rows {
            self.alt_fills(f);
        }
        self.alt_fill_attrs(&mut t.row_fills);
        self.alt_fill_attrs(&mut t.column_fills);
        self.alt_stroke_attrs(&mut t.row_strokes);
        self.alt_stroke_attrs(&mut t.column_strokes);
    }

    fn s(&self, v: &mut String) {
        (self.visit)(v);
    }
    fn o(&self, v: &mut Option<String>) {
        if let Some(v) = v {
            self.s(v);
        }
    }
    fn fill(&self, f: &mut Fill) {
        self.s(&mut f.swatch);
    }
    fn stroke(&self, s: &mut Stroke) {
        self.s(&mut s.swatch);
        self.s(&mut s.gap_swatch);
    }
    fn frame(&self, o: &mut TextFrameOptions) {
        self.s(&mut o.column_rule_color);
    }
    fn chars(&self, c: &mut CharAttrs) {
        for v in [
            &mut c.fill,
            &mut c.stroke,
            &mut c.underline_color,
            &mut c.strikethrough_color,
            &mut c.kenten_fill,
            &mut c.kenten_stroke,
            &mut c.ruby_fill,
            &mut c.ruby_stroke,
        ] {
            self.o(v);
        }
    }
    fn para(&self, p: &mut ParaAttrs) {
        for r in [&mut p.rule_above, &mut p.rule_below].into_iter().flatten() {
            self.s(&mut r.color);
            self.s(&mut r.gap_color);
        }
        self.o(&mut p.shading_color);
        self.o(&mut p.border_color);
        self.o(&mut p.border_gap_color);
    }
    fn cell_stroke(&self, s: &mut CellStroke) {
        self.s(&mut s.color);
        self.s(&mut s.gap_color);
    }
    fn alt_fills(&self, f: &mut AltFills) {
        self.s(&mut f.first_color);
        self.s(&mut f.next_color);
    }
    fn alt_strokes(&self, s: &mut AltStrokes) {
        self.cell_stroke(&mut s.first_stroke);
        self.cell_stroke(&mut s.next_stroke);
    }
    fn stroke_attrs(&self, s: &mut CellStrokeAttrs) {
        self.o(&mut s.color);
        self.o(&mut s.gap_color);
    }
    fn alt_fill_attrs(&self, f: &mut AltFillsAttrs) {
        self.o(&mut f.first_color);
        self.o(&mut f.next_color);
    }
    fn alt_stroke_attrs(&self, s: &mut AltStrokesAttrs) {
        self.stroke_attrs(&mut s.first_stroke);
        self.stroke_attrs(&mut s.next_stroke);
    }
    /// An item and everything inside it (group members). Depth-bounded for hostile documents.
    fn item(&self, it: &mut Item, depth: u32) {
        if depth > MAX_ITEM_DEPTH {
            return;
        }
        self.fill(&mut it.fill);
        self.stroke(&mut it.stroke);
        self.effects(&mut it.effects);
        for level in [&mut it.levels.fill, &mut it.levels.stroke, &mut it.levels.text] {
            self.effects(&mut level.effects);
        }
        self.item_rest(it, depth);
    }

    fn effects(&self, e: &mut crate::item::Effects) {
        for c in [
            &mut e.drop_shadow.color,
            &mut e.inner_shadow.color,
            &mut e.outer_glow.color,
            &mut e.inner_glow.color,
            &mut e.satin.color,
            &mut e.bevel.highlight,
            &mut e.bevel.shadow,
        ] {
            self.s(c);
        }
    }

    /// The swatch a greyscale or bitmap image is coloured with (#2306), and its level's effects.
    fn graphic(&self, g: &mut crate::item::Graphic) {
        self.fill(&mut g.fill);
        self.effects(&mut g.transparency.effects);
    }

    /// What [`Self::item`] visits after its fill, stroke and the effects of its own levels.
    fn item_rest(&self, it: &mut Item, depth: u32) {
        if let Some(tf) = it.text_frame_mut() {
            self.frame(&mut tf.options);
        }
        if let crate::item::Content::Graphic(g) = &mut it.content {
            self.graphic(g);
        }
        if let Some(kids) = it.children_mut() {
            for k in kids {
                self.item(Arc::make_mut(k), depth + 1);
            }
        }
    }
    fn table(&self, t: &mut Table) {
        self.table_options(&mut t.options);
        for c in &mut t.cells {
            self.cell(c);
        }
    }
    /// A table's own borders, alternating fills and strokes.
    fn table_options(&self, o: &mut TableOptions) {
        self.cell_stroke(&mut o.border);
        for b in o.borders.iter_mut().flatten() {
            self.cell_stroke(b);
        }
        for f in [&mut o.alt_rows, &mut o.alt_cols].into_iter().flatten() {
            self.alt_fills(f);
        }
        for s in [&mut o.row_strokes, &mut o.column_strokes].into_iter().flatten() {
            self.alt_strokes(s);
        }
    }
    /// One cell's fill, strokes and image (its text is visited separately).
    fn cell(&self, c: &mut Cell) {
        self.s(&mut c.fill);
        for s in &mut c.strokes {
            self.cell_stroke(s);
        }
        self.cell_stroke(&mut c.diagonal.stroke);
        if let Some(g) = &mut c.graphic {
            self.graphic(g);
        }
    }
    /// One story's own text, objects and tables (cell and note text are visited separately).
    fn story(&self, st: &mut Story) {
        for f in &mut st.paras {
            self.para(&mut f.para);
            self.chars(&mut f.chars);
        }
        for r in &mut st.chars {
            self.chars(&mut r.format.over);
        }
        for o in &mut st.objects {
            self.item(&mut Arc::make_mut(o).item, 0);
        }
        for t in st.tables.values_mut() {
            self.table(Arc::make_mut(t));
        }
        st.rev = st.rev.wrapping_add(1);
    }
}

impl Document {
    /// Give gradient stops that name a color swatch that swatch's current color, after a
    /// swatch edit. Stops whose swatch is gone or isn't a color keep the color they have.
    pub fn refresh_gradient_stops(&mut self) {
        let mut fresh: Vec<(usize, usize, designcraft_color::Color)> = Vec::new();
        for (wi, w) in self.swatches.iter().enumerate() {
            let SwatchValue::Gradient { gradient } = &w.value else { continue };
            for (si, stop) in gradient.stops.iter().enumerate() {
                let Some(name) = &stop.swatch else { continue };
                if designcraft_color::swatch::resolve_gradient(&self.swatches, name).is_some() {
                    continue;
                }
                if let Some(c) = self.resolve_color(name, 1.0)
                    && c != stop.color
                {
                    fresh.push((wi, si, c));
                }
            }
        }
        for (wi, si, c) in fresh {
            if let Some(SwatchValue::Gradient { gradient }) = self.swatches.get_mut(wi).map(|w| &mut w.value)
                && let Some(stop) = gradient.stops.get_mut(si)
            {
                stop.color = c;
            }
        }
    }

    /// Turn gradient stops that name swatch `name` into plain colors (the swatch is being
    /// deleted); each keeps the color it shows.
    pub fn forget_gradient_stop_swatch(&mut self, name: &str) {
        for w in &mut self.swatches {
            let SwatchValue::Gradient { gradient } = &mut w.value else { continue };
            for stop in &mut gradient.stops {
                if stop.swatch.as_deref() == Some(name) {
                    stop.swatch = None;
                }
            }
        }
    }

    /// Point every reference to swatch `from` at `to`: tints based on it, colour groups, inks,
    /// styles, new-object defaults, page items (fills, strokes, gaps, effects on every level, column
    /// rules, the swatch an image is coloured with), text, kenten and ruby colours, rules, shading, borders
    /// and border gaps, tables (with stroke gaps, diagonal lines and cell images), footnotes,
    /// gradient stops, endnotes and the footnote rule. The swatch itself is renamed by the caller.
    pub fn rename_swatch_refs(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        // The renamed ink's settings replace any kept under the new name (a placed graphic's ink).
        if self.inks.inks.iter().any(|s| s.name == from) && !crate::is_process_ink(from) && !crate::is_process_ink(to) {
            self.inks.inks.retain(|s| s.name != to);
        }
        let rename = |v: &mut String| {
            if v == from {
                *v = to.to_string();
            }
        };
        let n = Names { visit: &rename };
        for w in &mut self.swatches {
            match &mut w.value {
                SwatchValue::Tint { base, .. } => n.s(base),
                SwatchValue::Gradient { gradient } => {
                    for stop in &mut gradient.stops {
                        n.o(&mut stop.swatch);
                    }
                }
                _ => {}
            }
        }
        for g in &mut self.color_groups {
            for w in &mut g.swatches {
                n.s(w);
            }
        }
        for w in &mut self.inks.to_process {
            n.s(w);
        }
        for (a, b) in &mut self.inks.aliases {
            n.s(a);
            n.s(b);
        }
        // A spot renamed to a process name prints on that process plate: its own settings go.
        if crate::is_process_ink(to) && !crate::is_process_ink(from) {
            self.inks.inks.retain(|s| s.name != from);
        }
        for ink in &mut self.inks.inks {
            if !crate::is_process_ink(&ink.name) {
                n.s(&mut ink.name);
            }
        }
        n.s(&mut self.footnote_options.rule.color);
        n.s(&mut self.settings.new_object.fill);
        n.s(&mut self.settings.new_object.stroke);
        n.s(&mut self.settings.new_object.gap_swatch);
        n.styles(self.styles_mut());
        for sp in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            for it in &mut Arc::make_mut(sp).items {
                n.item(Arc::make_mut(it), 0);
            }
        }
        for sid in self.stories.keys().copied().collect::<Vec<_>>() {
            if let Some(story) = self.story_mut(sid) {
                story.for_each_text_mut(&mut |st| n.story(st));
                for e in &mut story.endnotes {
                    Arc::make_mut(e).text.for_each_text_mut(&mut |st| n.story(st));
                }
            }
        }
    }

    /// Copy from `src` what `items` of this document (pasted from `src`) name and this document
    /// lacks: the paragraph and character styles of the text in their frames (with the styles those
    /// are based on), and the swatches named in their fills, strokes and effects (on every level), as
    /// their images' colour, in the text, tables and anchored objects of their frames, in the adopted
    /// styles, and the swatches those are built from (a tint's base, a gradient's stop swatches). A
    /// style or a visible swatch whose name this document has keeps this document's definition. A
    /// hidden swatch (an unnamed colour or gradient a paste made) whose name this document has with
    /// another definition comes in under a free name, and the pasted references follow it, so the
    /// pasted objects keep their own colours. Text variables come as [`Document::adopt_variables`]
    /// says, and their instances in the pasted text follow them; a document full of variables is an
    /// error. The conditions of the text and of the adopted styles come as
    /// [`Document::adopt_conditions`] says: one that text here already carries without a definition
    /// comes shown. `before`: the styles this document had before the copy brought any, those of its
    /// tables included. Returns the names of the paragraph and character styles that came in, whose
    /// shortcuts are as `src` had them.
    pub fn adopt_styles_and_swatches(&mut self, src: &Document, items: &[ItemId], before: &crate::Styles) -> Result<AdoptedStyles, crate::DocError> {
        let ids: Vec<ItemId> = items.iter().copied().filter(|id| self.item(*id).is_some()).collect();
        let mut copies: Vec<Item> = ids.iter().filter_map(|id| self.item(*id).cloned()).collect();
        let (changed, adopted) = self.adopt_names(src, &mut copies, None, before)?;
        if changed {
            for (id, copy) in ids.iter().zip(copies) {
                if let Some(it) = self.item_mut(*id) {
                    *it = copy;
                }
            }
        }
        Ok(adopted)
    }

    /// [`Document::adopt_styles_and_swatches`] for `items` given as values: objects about to be
    /// anchored in text, which [`Document::item`] doesn't find. Their frames' stories are this
    /// document's.
    pub fn adopt_item_styles_and_swatches(
        &mut self,
        src: &Document,
        items: &mut [Item],
        before: &crate::Styles,
    ) -> Result<AdoptedStyles, crate::DocError> {
        Ok(self.adopt_names(src, items, None, before)?.1)
    }

    /// [`Document::adopt_styles_and_swatches`] for text `slice` copied from `src`, about to be
    /// pasted into a story of this document. The stories of its anchored frames are this
    /// document's.
    pub fn adopt_text_styles_and_swatches(
        &mut self,
        src: &Document,
        slice: &mut Story,
        before: &crate::Styles,
    ) -> Result<AdoptedStyles, crate::DocError> {
        Ok(self.adopt_names(src, &mut [], Some(slice), before)?.1)
    }

    /// The adoption for pasted `items` and text `slice`: true when a hidden swatch came in under a
    /// new name and `items` changed, and the styles adopted.
    fn adopt_names(
        &mut self,
        src: &Document,
        items: &mut [Item],
        mut slice: Option<&mut Story>,
        before: &crate::Styles,
    ) -> Result<(bool, AdoptedStyles), crate::DocError> {
        let used = RefCell::new(BTreeSet::new());
        let collect = |v: &mut String| {
            used.borrow_mut().insert(v.clone());
        };
        let n = Names { visit: &collect };
        let mut stories = BTreeSet::new();
        for it in items.iter() {
            frame_stories(it, 0, &mut stories);
            // A copy: collecting changes nothing, but the walk takes what it visits mutably.
            n.item(&mut it.clone(), 0);
        }
        let (mut paras, mut chars) = (BTreeSet::new(), BTreeSet::new());
        if let Some(st) = slice.as_deref() {
            collect_names(&n, st, 0, &mut stories);
            style_names(st, 0, &mut paras, &mut chars);
        }
        // Text frames anchored in those stories bring their own stories' text too.
        let mut todo: Vec<crate::StoryId> = stories.iter().copied().collect();
        let mut seen = stories;
        while let Some(sid) = todo.pop() {
            let Some(st) = self.story(sid) else { continue };
            let mut inner = BTreeSet::new();
            collect_names(&n, st, 0, &mut inner);
            style_names(st, 0, &mut paras, &mut chars);
            todo.extend(inner.into_iter().filter(|s| seen.insert(*s)));
        }
        let mut variables = BTreeSet::new();
        for st in slice.as_deref().into_iter().chain(seen.iter().filter_map(|sid| self.story(*sid))) {
            vars::used_variables(st, 0, &mut variables);
        }
        let own = self.text_variables.len();
        let renumbered = self.adopt_variables(src, &variables)?;
        if !renumbered.is_empty() {
            if let Some(st) = slice.as_deref_mut() {
                vars::renumber_variables(st, &renumbered, 0);
            }
            for sid in &seen {
                if let Some(st) = self.story_mut(*sid) {
                    vars::renumber_variables(st, &renumbered, 0);
                }
            }
        }
        // A running header shows text of the style it names.
        for v in self.text_variables.iter().skip(own) {
            if let vars::VarKind::RunningHeader { style, character, .. } = &v.kind {
                if *character { &mut chars } else { &mut paras }.insert(style.clone());
            }
        }
        let mut conditions = BTreeSet::new();
        for st in slice.as_deref().into_iter().chain(seen.iter().filter_map(|sid| self.story(*sid))) {
            condition_names(st, 0, &mut conditions);
        }
        let adopted = self.adopt_styles(src, paras, chars);
        {
            let styles = self.styles.clone();
            for p in styles.paragraph.iter().filter(|p| adopted.0.contains(&p.name)) {
                n.para(&mut p.para.clone());
                n.chars(&mut p.chars.clone());
            }
            for c in styles.character.iter().filter(|c| adopted.1.contains(&c.name)) {
                n.chars(&mut c.chars.clone());
            }
            // Those of every style that came with the copy, its tables' too.
            for p in styles.paragraph.iter().filter(|p| before.para(&p.name).is_none()) {
                conditions.extend(p.chars.conditions.iter().flatten().cloned());
            }
            for c in styles.character.iter().filter(|c| before.char_style(&c.name).is_none()) {
                conditions.extend(c.chars.conditions.iter().flatten().cloned());
            }
        }
        self.adopt_conditions(src, &conditions, &|sid| seen.contains(&sid), before);
        // The swatches those are built from, from `src`.
        let mut renamed = std::collections::BTreeMap::new();
        let added = self.take_swatches(src, used.into_inner(), &mut renamed);
        let changed = !renamed.is_empty();
        if changed {
            let rename = |v: &mut String| {
                if let Some(new) = renamed.get(v.as_str()) {
                    *v = new.clone();
                }
            };
            let r = Names { visit: &rename };
            for it in items.iter_mut() {
                r.item(it, 0);
            }
            if let Some(st) = slice {
                st.for_each_text_mut(&mut |t| r.story(t));
                for e in &mut st.endnotes {
                    Arc::make_mut(e).text.for_each_text_mut(&mut |t| r.story(t));
                }
            }
            for sid in &seen {
                if let Some(story) = self.story_mut(*sid) {
                    story.for_each_text_mut(&mut |t| r.story(t));
                    for e in &mut story.endnotes {
                        Arc::make_mut(e).text.for_each_text_mut(&mut |t| r.story(t));
                    }
                }
            }
            let styles = self.styles_mut();
            for p in styles.paragraph.iter_mut().filter(|p| adopted.0.contains(&p.name)) {
                r.para(&mut p.para);
                r.chars(&mut p.chars);
            }
            for c in styles.character.iter_mut().filter(|c| adopted.1.contains(&c.name)) {
                r.chars(&mut c.chars);
            }
        }
        // An adopted gradient's stops show this document's colour for a swatch it already had.
        if added > 0 {
            self.refresh_gradient_stops();
        }
        Ok((changed, AdoptedStyles { paragraph: adopted.0, character: adopted.1, swatches: renamed }))
    }

    /// The conditions `names` that `src` defines and this document does not, with their visibility:
    /// text under them stays hidden where it is hidden in `src`. A condition whose name this document
    /// has keeps this document's definition. A name that text of this document already carries
    /// without a definition (`pasted` tells the stories that came with this paste, which don't
    /// count) or that the styles `before` the paste use comes in shown, as that text shows today:
    /// `src` doesn't get to hide it.
    pub fn adopt_conditions(&mut self, src: &Document, names: &BTreeSet<String>, pasted: &dyn Fn(crate::StoryId) -> bool, before: &crate::Styles) {
        let missing = |d: &Document, c: &&crate::Condition| names.contains(&c.name) && !d.conditions.iter().any(|x| x.name == c.name);
        if !src.conditions.iter().any(|c| missing(self, &c)) {
            return;
        }
        let mut own = BTreeSet::new();
        for (sid, st) in self.stories.iter() {
            if !pasted(*sid) {
                condition_names(st, 0, &mut own);
            }
        }
        own.extend(before.paragraph.iter().flat_map(|p| p.chars.conditions.iter().flatten().cloned()));
        own.extend(before.character.iter().flat_map(|c| c.chars.conditions.iter().flatten().cloned()));
        for c in &src.conditions {
            if missing(self, &c) {
                self.conditions.push(crate::Condition { visible: c.visible || own.contains(&c.name), ..c.clone() });
            }
        }
    }

    /// Drop the conditions added since this document had `had` that none of its text and none of
    /// its paragraph and character styles carries: [`Document::adopt_conditions`] brought them for
    /// copied text that was then left out of the paste.
    pub fn drop_unused_conditions_since(&mut self, had: &[crate::Condition]) {
        let added = |c: &crate::Condition| !had.iter().any(|h| h.name == c.name);
        if !self.conditions.iter().any(added) {
            return;
        }
        let mut used = BTreeSet::new();
        for st in self.stories.values() {
            condition_names(st, 0, &mut used);
        }
        used.extend(self.styles.paragraph.iter().flat_map(|p| p.chars.conditions.iter().flatten().cloned()));
        used.extend(self.styles.character.iter().flat_map(|c| c.chars.conditions.iter().flatten().cloned()));
        self.conditions.retain(|c| !added(c) || used.contains(&c.name));
    }

    /// Bring from `src` the swatches that the styles added since `before` name (styles brought
    /// from `src` for a paste), and give those styles the new names of the hidden swatches that
    /// came under one: the paste's (`adopted`) and those only the styles name, which are added to
    /// `adopted`. So the styles name the copied swatches, never this document's of the same name.
    pub fn adopt_swatches_of_styles_since(&mut self, src: &Document, before: &crate::styles::Styles, adopted: &mut AdoptedStyles) {
        let mut since = (*self.styles).clone();
        since.paragraph.retain(|s| before.para(&s.name).is_none());
        since.character.retain(|s| before.char_style(&s.name).is_none());
        since.object.retain(|s| before.object_style(&s.name).is_none());
        since.cell.retain(|s| !before.cell.iter().any(|b| b.name == s.name));
        since.table.retain(|s| !before.table.iter().any(|b| b.name == s.name));
        let used = RefCell::new(BTreeSet::new());
        let collect = |v: &mut String| {
            used.borrow_mut().insert(v.clone());
        };
        // Collecting changes nothing, but the walk takes what it visits mutably.
        Names { visit: &collect }.styles(&mut since);
        let renamed = &mut adopted.swatches;
        let added = self.take_swatches(src, used.into_inner(), renamed);
        if !renamed.is_empty() {
            let rename = |v: &mut String| {
                if let Some(new) = renamed.get(v.as_str()) {
                    *v = new.clone();
                }
            };
            let n = Names { visit: &rename };
            let styles = self.styles_mut();
            for p in styles.paragraph.iter_mut().filter(|s| before.para(&s.name).is_none()) {
                n.para(&mut p.para);
                n.chars(&mut p.chars);
            }
            for c in styles.character.iter_mut().filter(|s| before.char_style(&s.name).is_none()) {
                n.chars(&mut c.chars);
            }
            for c in styles.cell.iter_mut().filter(|s| !before.cell.iter().any(|b| b.name == s.name)) {
                n.cell_style(c);
            }
            for t in styles.table.iter_mut().filter(|s| !before.table.iter().any(|b| b.name == s.name)) {
                n.table_style(t);
            }
        }
        // An adopted gradient's stops show this document's colour for a swatch it already had.
        if added > 0 {
            self.refresh_gradient_stops();
        }
    }

    /// Copy from `src` the swatches in `used`, with the swatches they are built from (a tint's
    /// base, a gradient's stop swatches), in `src`'s order so they line up in the Swatches panel
    /// as they did there. One this document lacks comes as it is. A hidden one this document has
    /// with another value comes under a free name, added to `renamed` (name there → name here),
    /// which may already hold renames from the same source; those are kept, not added again. The
    /// added swatches' own references follow `renamed`. Returns how many were added.
    fn take_swatches(&mut self, src: &Document, used: BTreeSet<String>, renamed: &mut std::collections::BTreeMap<String, String>) -> usize {
        let mut needed = BTreeSet::new();
        let mut fresh = BTreeSet::new();
        let mut todo: Vec<String> = used.into_iter().collect();
        while let Some(name) = todo.pop() {
            let Some(w) = src.swatch(&name) else { continue };
            if let Some(here) = self.swatch(&name) {
                if !w.hidden || here.value == w.value || renamed.contains_key(&name) {
                    continue;
                }
                let taken = |n: &str| self.swatch(n).is_some() || renamed.values().any(|r| r == n) || src.swatch(n).is_some();
                let free = crate::styles::Styles::unique_name(taken, &name);
                renamed.insert(name.clone(), free);
                fresh.insert(name.clone());
            } else if !needed.insert(name.clone()) {
                continue;
            }
            match &w.value {
                SwatchValue::Tint { base, .. } => todo.push(base.clone()),
                SwatchValue::Gradient { gradient } => todo.extend(gradient.stops.iter().filter_map(|s| s.swatch.clone())),
                _ => {}
            }
        }
        let mut added = BTreeSet::new();
        for w in &src.swatches {
            if let Some(new) = renamed.get(&w.name).filter(|_| fresh.contains(&w.name)) {
                self.swatches.push(Swatch { name: new.clone(), ..w.clone() });
                added.insert(new.clone());
            } else if needed.contains(&w.name) && self.swatch(&w.name).is_none() {
                self.swatches.push(w.clone());
                added.insert(w.name.clone());
            }
        }
        if !renamed.is_empty() {
            let rename = |v: &mut String| {
                if let Some(new) = renamed.get(v.as_str()) {
                    *v = new.clone();
                }
            };
            let r = Names { visit: &rename };
            for w in self.swatches.iter_mut().filter(|w| added.contains(&w.name)) {
                match &mut w.value {
                    SwatchValue::Tint { base, .. } => r.s(base),
                    SwatchValue::Gradient { gradient } => gradient.stops.iter_mut().for_each(|s| r.o(&mut s.swatch)),
                    _ => {}
                }
            }
        }
        added.len()
    }

    /// Copy from `src` the swatches that this document's styles name and its styles `before` did
    /// not (the styles that came from `src` since), which this document lacks, with the swatches
    /// those are built from. Returns how many were added.
    pub fn adopt_style_swatches(&mut self, src: &Document, before: &crate::styles::Styles) -> usize {
        // The styles that came in, by kind and name; collecting changes nothing, but the walk
        // takes what it visits mutably.
        let mut added = (*self.styles).clone();
        added.paragraph.retain(|s| before.para(&s.name).is_none());
        added.character.retain(|s| before.char_style(&s.name).is_none());
        added.object.retain(|s| before.object_style(&s.name).is_none());
        added.cell.retain(|s| !before.cell.iter().any(|b| b.name == s.name));
        added.table.retain(|s| !before.table.iter().any(|b| b.name == s.name));
        let used = RefCell::new(BTreeSet::new());
        let collect = |v: &mut String| {
            used.borrow_mut().insert(v.clone());
        };
        Names { visit: &collect }.styles(&mut added);
        let n = self.adopt_named(&src.swatches, used.into_inner());
        // Gradients that came with the styles show this document's colours for their stops.
        self.refresh_gradient_stops();
        n
    }

    /// Copy from `src` the swatches in `used` that this document lacks, with the swatches they are
    /// built from (a tint's base, a gradient's stop swatches), in `src`'s order so they line up in
    /// the Swatches panel as they did there. Returns how many were added.
    fn adopt_named(&mut self, src: &[Swatch], used: BTreeSet<String>) -> usize {
        let find = |name: &str| src.iter().find(|w| w.name == name);
        let mut needed = BTreeSet::new();
        let mut todo: Vec<String> = used.into_iter().collect();
        while let Some(name) = todo.pop() {
            if self.swatch(&name).is_some() || !needed.insert(name.clone()) {
                continue;
            }
            match find(&name).map(|w| &w.value) {
                Some(SwatchValue::Tint { base, .. }) => todo.push(base.clone()),
                Some(SwatchValue::Gradient { gradient }) => todo.extend(gradient.stops.iter().filter_map(|s| s.swatch.clone())),
                _ => {}
            }
        }
        let mut added = 0;
        for w in src {
            if needed.contains(&w.name) && self.swatch(&w.name).is_none() {
                self.swatches.push(w.clone());
                added += 1;
            }
        }
        // An adopted gradient's stops show this document's colour for a swatch it already had.
        if added > 0 {
            self.refresh_gradient_stops();
        }
        added
    }

    /// Copy from `src` the paragraph styles `paras` and character styles `chars` this document
    /// lacks, with the styles they are based on and the character styles a paragraph style's drop
    /// cap, nested and GREP styles apply. Returns the names adopted (paragraph, character).
    fn adopt_styles(&mut self, src: &Document, paras: BTreeSet<String>, chars: BTreeSet<String>) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut adopted = (BTreeSet::new(), BTreeSet::new());
        let mut todo: Vec<String> = paras.into_iter().collect();
        let mut char_todo: Vec<String> = chars.into_iter().collect();
        while let Some(name) = todo.pop() {
            if self.styles.para(&name).is_some() || adopted.0.contains(&name) {
                continue;
            }
            let Some(s) = src.styles.para(&name) else { continue };
            todo.extend(s.based_on.clone());
            char_todo.extend(para_char_styles(&s.para));
            self.styles_mut().paragraph.push(s.clone());
            adopted.0.insert(name);
        }
        while let Some(name) = char_todo.pop() {
            if self.styles.char_style(&name).is_some() || adopted.1.contains(&name) {
                continue;
            }
            let Some(s) = src.styles.char_style(&name) else { continue };
            char_todo.extend(s.based_on.clone());
            self.styles_mut().character.push(s.clone());
            adopted.1.insert(name);
        }
        adopted
    }
}

/// The character styles paragraph attributes `p` apply: drop cap, nested, line and GREP styles.
fn para_char_styles(p: &ParaAttrs) -> Vec<String> {
    let mut v: Vec<String> = p.drop_cap_style.iter().cloned().collect();
    v.extend(p.nested_styles.iter().flatten().map(|s| s.style.clone()));
    v.extend(p.nested_line_styles.iter().flatten().map(|s| s.style.clone()));
    v.extend(p.grep_styles.iter().flatten().map(|s| s.style.clone()));
    v.retain(|s| !s.is_empty());
    v
}

/// Collect the paragraph and character style names story `st` and the texts inside it (table
/// cells, footnotes, endnotes) use.
fn style_names(st: &Story, depth: u32, paras: &mut BTreeSet<String>, chars: &mut BTreeSet<String>) {
    if depth > MAX_ITEM_DEPTH {
        return;
    }
    for p in &st.paras {
        paras.insert(p.style.clone());
        chars.extend(para_char_styles(&p.para));
    }
    chars.extend(st.chars.iter().map(|r| r.format.style.clone()));
    for t in st.tables.values() {
        for c in &t.cells {
            style_names(&c.text, depth + 1, paras, chars);
        }
    }
    for note in st.notes.iter().chain(&st.endnotes) {
        style_names(&note.text, depth + 1, paras, chars);
    }
}

/// Collect the names of the conditions on the text of `st` and of the texts inside it (table cells,
/// footnotes, endnotes).
fn condition_names(st: &Story, depth: u32, names: &mut BTreeSet<String>) {
    if depth > MAX_ITEM_DEPTH {
        return;
    }
    names.extend(st.chars.iter().flat_map(|r| r.format.over.conditions.iter().flatten().cloned()));
    names.extend(st.paras.iter().flat_map(|p| p.chars.conditions.iter().flatten().cloned()));
    for c in st.tables.values().flat_map(|t| &t.cells) {
        condition_names(&c.text, depth + 1, names);
    }
    for note in st.notes.iter().chain(&st.endnotes) {
        condition_names(&note.text, depth + 1, names);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_swatch_refs_updates_new_object_defaults() {
        let mut d = Document::new(&crate::build::NewDocument::default());
        d.settings.new_object.fill = "Gap".into();
        d.settings.new_object.stroke = "Keep".into();
        d.settings.new_object.gap_swatch = "Gap".into();

        d.rename_swatch_refs("Gap", "Renamed Gap");

        assert_eq!(d.settings.new_object.fill, "Renamed Gap");
        assert_eq!(d.settings.new_object.stroke, "Keep");
        assert_eq!(d.settings.new_object.gap_swatch, "Renamed Gap");
    }

    /// An effect names its swatch on the object, fill, stroke, text or graphic level, and on the
    /// graphic level of an image in a table cell: a rename reaches it, and a paste into another
    /// document brings the swatch.
    #[test]
    fn effect_swatches_on_every_level_follow_a_rename_and_a_paste() {
        use crate::item::{Content, Graphic, Level, Transparency};
        use crate::{AssetId, LayerId, Shape, SpreadRef};
        use designcraft_geom::{Affine, Rect, shapes};

        let glow = |name: &str| {
            let mut t = Transparency::default();
            t.effects.outer_glow.on = true;
            t.effects.outer_glow.color = name.into();
            t
        };
        let image = || Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(1),
            size: (10.0, 10.0),
            xf: Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        };
        let with_varnish = || {
            let mut d = Document::new(&Default::default());
            let w = Swatch { name: "Varnish".into(), ..d.swatch("[Black]").unwrap().clone() };
            d.swatches.push(w);
            d
        };
        let rect = Rect::new(0.0, 0.0, 50.0, 50.0);

        for level in Level::ALL {
            let mut d = with_varnish();
            let id = if level == Level::Text {
                d.add_text_frame(SpreadRef::Doc(0), rect, LayerId(1), "Text", Default::default()).unwrap().0
            } else {
                let mut it = Item::new(ItemId(900), LayerId(1), Shape::Rectangle, shapes::rectangle(rect));
                it.content = Content::Graphic(image());
                d.insert_item(SpreadRef::Doc(0), it, None).unwrap()
            };
            assert!(d.item_mut(id).unwrap().set_transparency(level, glow("Varnish")), "{level:?}");

            let mut pasted = [d.item(id).unwrap().clone()];
            let mut other = Document::new(&Default::default());
            other.adopt_item_styles_and_swatches(&d, &mut pasted, &Arc::clone(&other.styles)).unwrap();
            assert!(other.swatch("Varnish").is_some(), "{level:?}: the paste brings the swatch");

            // Where the name is taken by another swatch, a hidden one comes in under a free name.
            let mut source = d.clone();
            source.swatches.iter_mut().find(|w| w.name == "Varnish").unwrap().hidden = true;
            let mut taken = Document::new(&Default::default());
            let paper = Swatch { name: "Varnish".into(), ..taken.swatch("[Paper]").unwrap().clone() };
            taken.swatches.push(paper);
            let mut pasted = [d.item(id).unwrap().clone()];
            let adopted = taken.adopt_item_styles_and_swatches(&source, &mut pasted, &Arc::clone(&taken.styles)).unwrap();
            let color = pasted[0].transparency(level).unwrap().effects.outer_glow.color;
            assert_eq!(Some(&color), adopted.swatches.get("Varnish"), "{level:?}: the pasted effect takes the new name");

            d.rename_swatch_refs("Varnish", "Gloss");
            let after = d.item(id).unwrap().transparency(level).unwrap();
            assert_eq!(after.effects.outer_glow.color, "Gloss", "{level:?}: the effect follows the rename");
        }

        let mut d = with_varnish();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, LayerId(1), "Text", Default::default()).unwrap();
        let mut table = Table::new(1, 1, 1, 0, 0, 20.0);
        table.cells[0].graphic = Some(Graphic { transparency: Box::new(glow("Varnish")), ..image() });
        d.story_mut(sid).unwrap().insert_table(0, table);
        let mut other = Document::new(&Default::default());
        other.adopt_text_styles_and_swatches(&d, &mut d.story(sid).unwrap().clone(), &Arc::clone(&other.styles)).unwrap();
        assert!(other.swatch("Varnish").is_some(), "cell image: the paste brings the swatch");
        d.rename_swatch_refs("Varnish", "Gloss");
        let cell = &d.story(sid).unwrap().tables.values().next().unwrap().cells[0];
        let glow = &cell.graphic.as_ref().unwrap().transparency.effects.outer_glow;
        assert_eq!(glow.color, "Gloss", "cell image: the effect follows the rename");
    }
}
