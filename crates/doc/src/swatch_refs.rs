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
use crate::{Document, ItemId};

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
            n.o(&mut c.fill);
            if let Some(s) = &mut c.stroke {
                n.cell_stroke(s);
            }
            for s in &mut c.strokes {
                n.stroke_attrs(s);
            }
        }
        for t in &mut styles.table {
            if let Some(b) = &mut t.border {
                n.cell_stroke(b);
            }
            for b in &mut t.borders {
                n.stroke_attrs(b);
            }
            if let Some(f) = &mut t.alt_rows {
                n.alt_fills(f);
            }
            n.alt_fill_attrs(&mut t.row_fills);
            n.alt_fill_attrs(&mut t.column_fills);
            n.alt_stroke_attrs(&mut t.row_strokes);
            n.alt_stroke_attrs(&mut t.column_strokes);
        }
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

    /// What [`Self::item`] visits after its fill, stroke and effects.
    fn item_rest(&self, it: &mut Item, depth: u32) {
        if let Some(tf) = it.text_frame_mut() {
            self.frame(&mut tf.options);
        }
        // The swatch a greyscale or bitmap image is coloured with (#2306).
        if let crate::item::Content::Graphic(g) = &mut it.content {
            self.fill(&mut g.fill);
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
            self.fill(&mut g.fill);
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
    /// styles, new-object defaults, page items (fills, strokes, gaps, effects, column rules, the
    /// swatch an image is coloured with), text, kenten and ruby colours, rules, shading, borders
    /// and border gaps, tables (with stroke gaps, diagonal lines and cell images), footnotes,
    /// gradient stops, endnotes and the footnote rule. The swatch itself is renamed by the caller.
    pub fn rename_swatch_refs(&mut self, from: &str, to: &str) {
        if from == to {
            return;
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
    /// lacks: the paragraph and character styles of the text in their frames (with the styles
    /// those are based on), and the swatches named in their fills, strokes and effects, in the
    /// text, tables and anchored objects of their frames, in the adopted styles, and the swatches
    /// those are built from (a tint's base, a gradient's stop swatches). A style or a visible
    /// swatch whose name this document already shows keeps this document's definition. A hidden
    /// swatch whose name collides with another definition (or a visible swatch whose name collides
    /// with a hidden swatch of another definition here) comes in under a free name, and the pasted
    /// references follow it, so the pasted objects keep their own colours; a visible swatch whose
    /// definition matches a hidden one here makes that swatch visible in the Swatches panel.
    pub fn adopt_styles_and_swatches(&mut self, src: &Document, items: &[ItemId]) {
        let ids: Vec<ItemId> = items.iter().copied().filter(|id| self.item(*id).is_some()).collect();
        let mut copies: Vec<Item> = ids.iter().filter_map(|id| self.item(*id).cloned()).collect();
        if self.adopt_names(src, &mut copies, None) {
            for (id, copy) in ids.iter().zip(copies) {
                if let Some(it) = self.item_mut(*id) {
                    *it = copy;
                }
            }
        }
    }

    /// [`Document::adopt_styles_and_swatches`] for `items` given as values: objects about to be
    /// anchored in text, which [`Document::item`] doesn't find. Their frames' stories are this
    /// document's.
    pub fn adopt_item_styles_and_swatches(&mut self, src: &Document, items: &mut [Item]) {
        self.adopt_names(src, items, None);
    }

    /// [`Document::adopt_styles_and_swatches`] for text `slice` copied from `src`, about to be
    /// pasted into a story of this document. The stories of its anchored frames are this
    /// document's.
    pub fn adopt_text_styles_and_swatches(&mut self, src: &Document, slice: &mut Story) {
        self.adopt_names(src, &mut [], Some(slice));
    }

    /// The adoption for pasted `items` and text `slice`; true when a swatch came in under a new
    /// name and `items` changed.
    fn adopt_names(&mut self, src: &Document, items: &mut [Item], slice: Option<&mut Story>) -> bool {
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
        }
        let (pushed, renamed) = self.adopt_swatches(src, used.into_inner());
        let changed = !renamed.is_empty();
        if changed {
            let rename = |v: &mut String| {
                if let Some(new) = renamed.get(v.as_str()) {
                    *v = new.clone();
                }
            };
            let r = Names { visit: &rename };
            for w in self.swatches.iter_mut().filter(|w| pushed.contains(&w.name)) {
                match &mut w.value {
                    SwatchValue::Tint { base, .. } => r.s(base),
                    SwatchValue::Gradient { gradient } => gradient.stops.iter_mut().for_each(|s| r.o(&mut s.swatch)),
                    _ => {}
                }
            }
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
        if !pushed.is_empty() {
            self.refresh_gradient_stops();
        }
        changed
    }

    /// Add or unhide the swatches in `used` (and the swatches they depend on) from `src`,
    /// returning `(pushed, renamed)` where `pushed` names only swatches newly added to `self`.
    fn adopt_swatches(&mut self, src: &Document, used: BTreeSet<String>) -> (BTreeSet<String>, std::collections::BTreeMap<String, String>) {
        let mut plan = SwatchAdoption {
            dst: self,
            src,
            needed: BTreeSet::new(),
            renamed: std::collections::BTreeMap::new(),
            unhide: std::collections::BTreeMap::new(),
            visiting: BTreeSet::new(),
            decided: BTreeSet::new(),
        };
        for name in &used {
            plan.decide(name);
        }
        let SwatchAdoption { needed, renamed, unhide, .. } = plan;
        // In `src`'s order, so they line up in the Swatches panel as they did there.
        let mut pushed = BTreeSet::new();
        for w in &src.swatches {
            if let Some(new) = renamed.get(&w.name) {
                if self.swatch(new).is_none() {
                    self.swatches.push(Swatch { name: new.clone(), ..w.clone() });
                    pushed.insert(new.clone());
                }
            } else if needed.contains(&w.name) && self.swatch(&w.name).is_none() {
                self.swatches.push(w.clone());
                pushed.insert(w.name.clone());
            }
        }
        if !unhide.is_empty() {
            for w in &mut self.swatches {
                if let Some(&named) = unhide.get(&w.name) {
                    w.hidden = false;
                    w.named |= named;
                }
            }
        }
        (pushed, renamed)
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

/// Bottom-up planner for [`Document::adopt_swatches`]: resolves base/stop swatches before any
/// composite swatch that names them so visibility and collision checks compare effective values.
struct SwatchAdoption<'a> {
    dst: &'a Document,
    src: &'a Document,
    needed: BTreeSet<String>,
    renamed: std::collections::BTreeMap<String, String>,
    unhide: std::collections::BTreeMap<String, bool>,
    visiting: BTreeSet<String>,
    decided: BTreeSet<String>,
}

impl SwatchAdoption<'_> {
    fn decide(&mut self, root: &str) {
        let mut stack = vec![(root.to_string(), false)];
        while let Some((name, expanded)) = stack.pop() {
            if !expanded {
                if self.decided.contains(&name) {
                    continue;
                }
                let Some(w) = self.src.swatch(&name) else {
                    self.decided.insert(name);
                    continue;
                };
                let here = self.dst.swatch(&name);
                // A visible swatch the destination already shows keeps its definition (and its own bases).
                if here.is_some_and(|h| !h.hidden) && !w.hidden {
                    self.decided.insert(name);
                    continue;
                }
                if !self.visiting.insert(name.clone()) {
                    continue;
                }
                stack.push((name, true));
                match &w.value {
                    SwatchValue::Tint { base, .. } => stack.push((base.clone(), false)),
                    SwatchValue::Gradient { gradient } => {
                        for stop in gradient.stops.iter().rev() {
                            if let Some(s) = &stop.swatch {
                                stack.push((s.clone(), false));
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(w) = self.src.swatch(&name) {
                if let Some(here) = self.dst.swatch(&name) {
                    let effective = self.effective_value(&w.value);
                    if here.value == effective {
                        if here.hidden && !w.hidden {
                            self.unhide.insert(name.clone(), w.named);
                        }
                    } else if let Some(existing) =
                        self.dst.swatches.iter().find(|s| s.hidden == w.hidden && s.value == effective && is_numbered_copy(&s.name, &name))
                    {
                        self.renamed.insert(name.clone(), existing.name.clone());
                    } else {
                        let taken = |n: &str| self.dst.swatch(n).is_some() || self.renamed.values().any(|r| r == n) || self.src.swatch(n).is_some();
                        let free = crate::styles::Styles::unique_name(taken, &name);
                        self.renamed.insert(name.clone(), free);
                    }
                } else {
                    self.needed.insert(name.clone());
                }
            }
            self.visiting.remove(&name);
            self.decided.insert(name);
        }
    }

    fn effective_value(&self, value: &SwatchValue) -> SwatchValue {
        match value {
            SwatchValue::Tint { base, tint } => {
                SwatchValue::Tint { base: self.renamed.get(base.as_str()).cloned().unwrap_or_else(|| base.clone()), tint: *tint }
            }
            SwatchValue::Gradient { gradient } => {
                let mut gradient = gradient.clone();
                for stop in &mut gradient.stops {
                    if let Some(s) = stop.swatch.as_mut() {
                        if let Some(new) = self.renamed.get(s.as_str()) {
                            *s = new.clone();
                        }
                        if designcraft_color::swatch::resolve_gradient(&self.dst.swatches, s).is_none()
                            && let Some(c) = self.dst.resolve_color(s, 1.0)
                        {
                            stop.color = c;
                        }
                    }
                }
                SwatchValue::Gradient { gradient }
            }
            other => other.clone(),
        }
    }
}

/// Whether `candidate` is a numbered copy of `base` as [`crate::styles::Styles::unique_name`]
/// makes them (`"{base} 2"`, `"{base} 3"`, …).
fn is_numbered_copy(candidate: &str, base: &str) -> bool {
    candidate
        .strip_prefix(base)
        .and_then(|s| s.strip_prefix(' '))
        .is_some_and(|n| !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<usize>().is_ok_and(|k| k >= 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_color::{Color, ColorType};

    fn color_swatch(name: &str, color: Color, hidden: bool) -> Swatch {
        Swatch { name: name.into(), value: SwatchValue::Color { color, color_type: ColorType::Process }, locked: false, named: !hidden, hidden }
    }

    fn tint_swatch(name: &str, base: &str, tint: f32, hidden: bool) -> Swatch {
        Swatch { name: name.into(), value: SwatchValue::Tint { base: base.into(), tint }, locked: false, named: !hidden, hidden }
    }

    fn item_with_fill(d: &mut Document, swatch: &str) -> Item {
        let mut it = Item::new(ItemId(d.alloc()), d.default_layer(), crate::Shape::Rectangle, designcraft_geom::PathData::default());
        it.fill.swatch = swatch.into();
        it
    }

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

    #[test]
    fn tint_whose_base_is_renamed_is_adopted_under_new_name_and_reused_on_repeat() {
        let red = Color::rgb(1.0, 0.0, 0.0);
        let blue = Color::rgb(0.0, 0.0, 1.0);
        let mut src = Document::new(&crate::build::NewDocument::default());
        src.swatches.push(color_swatch("Base", red, false));
        src.swatches.push(tint_swatch("Half", "Base", 0.5, false));

        let mut dst = Document::new(&crate::build::NewDocument::default());
        dst.swatches.push(color_swatch("Base", blue, true));
        dst.swatches.push(tint_swatch("Half", "Base", 0.5, true));

        let mut pasted = vec![item_with_fill(&mut dst, "Half")];
        dst.adopt_item_styles_and_swatches(&src, &mut pasted);

        // Destination's hidden tint and blue base stay hidden and untouched.
        assert!(dst.swatch("Half").unwrap().hidden);
        assert!(dst.swatch("Base").unwrap().hidden);
        assert_eq!(dst.resolve_color("Base", 1.0), Some(blue));

        // Pasted tint and its red base come in under visible free names and stay linked.
        let adopted_tint = pasted[0].fill.swatch.clone();
        assert_ne!(adopted_tint, "Half");
        let SwatchValue::Tint { base, tint } = &dst.swatch(&adopted_tint).unwrap().value else {
            panic!("expected tint swatch");
        };
        assert_ne!(base, "Base");
        assert!((tint - 0.5).abs() < 1e-6);
        assert!(!dst.swatch(&adopted_tint).unwrap().hidden);
        assert!(!dst.swatch(base).unwrap().hidden);
        assert_eq!(dst.resolve_color(&adopted_tint, 1.0), src.resolve_color("Half", 1.0));

        // A second adoption reuses both renamed swatches instead of adding another pair.
        let count_after_first = dst.swatches.len();
        let mut pasted_again = vec![item_with_fill(&mut dst, "Half")];
        dst.adopt_item_styles_and_swatches(&src, &mut pasted_again);
        assert_eq!(dst.swatches.len(), count_after_first);
        assert_eq!(pasted_again[0].fill.swatch, adopted_tint);
    }

    #[test]
    fn matching_tint_unhides_without_renaming_and_visible_tint_leaves_hidden_base_alone() {
        let red = Color::rgb(1.0, 0.0, 0.0);
        let blue = Color::rgb(0.0, 0.0, 1.0);
        let mut src = Document::new(&crate::build::NewDocument::default());
        src.swatches.push(color_swatch("Base", red, false));
        src.swatches.push(tint_swatch("Half", "Base", 0.5, false));

        // Matching base + matching tint: both unhide, nothing is renamed.
        let mut dst = Document::new(&crate::build::NewDocument::default());
        dst.swatches.push(color_swatch("Base", red, true));
        dst.swatches.push(tint_swatch("Half", "Base", 0.5, true));
        let before = dst.swatches.len();
        let mut pasted = vec![item_with_fill(&mut dst, "Half")];
        dst.adopt_item_styles_and_swatches(&src, &mut pasted);
        assert_eq!(dst.swatches.len(), before);
        assert_eq!(pasted[0].fill.swatch, "Half");
        assert!(!dst.swatch("Half").unwrap().hidden);
        assert!(!dst.swatch("Base").unwrap().hidden);

        // Destination already shows visible "Half": destination wins and does not create an unused "Base 2".
        let mut dst_vis = Document::new(&crate::build::NewDocument::default());
        dst_vis.swatches.push(color_swatch("Base", blue, true));
        dst_vis.swatches.push(tint_swatch("Half", "Base", 0.5, false));
        let before_vis = dst_vis.swatches.len();
        let mut pasted_vis = vec![item_with_fill(&mut dst_vis, "Half")];
        dst_vis.adopt_item_styles_and_swatches(&src, &mut pasted_vis);
        assert_eq!(dst_vis.swatches.len(), before_vis);
        assert_eq!(pasted_vis[0].fill.swatch, "Half");
        assert_eq!(dst_vis.resolve_color("Half", 1.0), Some(Color::rgb(0.5, 0.5, 1.0)));
    }

    #[test]
    fn adopts_tint_dependency_chain_deeper_than_64_links() {
        let mut src = Document::new(&crate::build::NewDocument::default());
        src.swatches.push(color_swatch("Base", Color::rgb(1.0, 0.0, 0.0), false));
        let mut prev = "Base".to_string();
        for i in 0..70 {
            let name = format!("T{i}");
            src.swatches.push(tint_swatch(&name, &prev, 0.9, false));
            prev = name;
        }
        let mut dst = Document::new(&crate::build::NewDocument::default());
        let mut pasted = vec![item_with_fill(&mut dst, &prev)];
        dst.adopt_item_styles_and_swatches(&src, &mut pasted);
        assert!(dst.swatch("Base").is_some(), "base swatch beyond 64 links must be adopted");
        assert!(dst.swatch(&prev).is_some(), "root tint swatch must be adopted");
    }
}
