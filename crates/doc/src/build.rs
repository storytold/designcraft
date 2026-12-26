//! Creating documents (File → New → Document), presets, and page/spread structure edits
//! (insert/delete/move pages, repagination into spreads, parents).

use std::collections::{BTreeMap, HashMap};
use std::{collections::HashSet, sync::Arc};

use designcraft_geom::{Affine, Unit, units};
use serde::{Deserialize, Serialize};

use crate::ids::{ItemId, LayerId, PageId, SpreadId};
use crate::item::Item;
use crate::page::{Columns, Guide, Margins, Orientation, Page, PageSide, ParentInfo, Section, Spread};
use crate::styles::Styles;
use crate::{DataMerge, DocError, DocSettings, Document, Intent, LAYER_COLORS, Layer, ParaFormat, Result, SpreadRef};

/// Maximum number of pages in a single parent spread (document spreads are not limited by it).
pub const MAX_SPREAD_PAGES: usize = 10;

/// Assign `PageSide` to each page of a parent spread for `facing` and `rtl` binding.
fn assign_parent_sides(pages: &mut [Page], facing: bool, rtl: bool) {
    if !facing || pages.len() <= 1 {
        for p in pages {
            p.side = PageSide::Single;
        }
        return;
    }
    if pages.len() == 2 {
        pages[0].side = if rtl { PageSide::Right } else { PageSide::Left };
        pages[1].side = if rtl { PageSide::Left } else { PageSide::Right };
        return;
    }
    // The visually left half is Left. A right-to-left bound spread lists its pages right to left,
    // so its Right pages come first (as with a pair: `Spread::relayout` lays that order out).
    let (left, count) = (pages.len() / 2, pages.len());
    for (i, p) in pages.iter_mut().enumerate() {
        p.side = match (rtl, i < left, i < count - left) {
            (false, true, _) => PageSide::Left,
            (false, false, _) => PageSide::Right,
            (true, _, true) => PageSide::Right,
            (true, _, false) => PageSide::Left,
        };
    }
}

/// A New Document preset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub name: &'static str,
    pub intent: Intent,
    pub width: f64,
    pub height: f64,
    pub units: Unit,
}

const MM: f64 = units::PT_PER_MM;

pub const PRESETS: &[Preset] = &[
    Preset { name: "Letter", intent: Intent::Print, width: 612.0, height: 792.0, units: Unit::Picas },
    Preset { name: "Legal", intent: Intent::Print, width: 612.0, height: 1008.0, units: Unit::Picas },
    Preset { name: "Tabloid", intent: Intent::Print, width: 792.0, height: 1224.0, units: Unit::Picas },
    Preset { name: "Letter - Half", intent: Intent::Print, width: 396.0, height: 612.0, units: Unit::Picas },
    Preset { name: "A0", intent: Intent::Print, width: 841.0 * MM, height: 1189.0 * MM, units: Unit::Millimeters },
    Preset { name: "A1", intent: Intent::Print, width: 594.0 * MM, height: 841.0 * MM, units: Unit::Millimeters },
    Preset { name: "A2", intent: Intent::Print, width: 420.0 * MM, height: 594.0 * MM, units: Unit::Millimeters },
    Preset { name: "A3", intent: Intent::Print, width: 297.0 * MM, height: 420.0 * MM, units: Unit::Millimeters },
    Preset { name: "A4", intent: Intent::Print, width: 210.0 * MM, height: 297.0 * MM, units: Unit::Millimeters },
    Preset { name: "A5", intent: Intent::Print, width: 148.0 * MM, height: 210.0 * MM, units: Unit::Millimeters },
    Preset { name: "A6", intent: Intent::Print, width: 105.0 * MM, height: 148.0 * MM, units: Unit::Millimeters },
    Preset { name: "B5", intent: Intent::Print, width: 176.0 * MM, height: 250.0 * MM, units: Unit::Millimeters },
    // Common Japanese print and paper sizes (JIS B6 and the publishing and postal sizes): 文庫
    // 105×148 mm, 新書 103×182, 四六判 127×188, 菊判 152×227, AB判 210×257, ハガキ 100×148,
    // 往復ハガキ 148×200, B6 (JIS) 128×182 and 名刺 91×55 mm. B6 here is JIS B6 (128×182 mm), not
    // ISO B6 (125×176 mm); 文庫 is 105×148 mm, the same size as A6.
    Preset { name: "Bunko (105 × 148 mm)", intent: Intent::Print, width: 105.0 * MM, height: 148.0 * MM, units: Unit::Millimeters },
    Preset { name: "Shinsho (103 × 182 mm)", intent: Intent::Print, width: 103.0 * MM, height: 182.0 * MM, units: Unit::Millimeters },
    Preset { name: "Shiroku (127 × 188 mm)", intent: Intent::Print, width: 127.0 * MM, height: 188.0 * MM, units: Unit::Millimeters },
    Preset { name: "Kiku (152 × 227 mm)", intent: Intent::Print, width: 152.0 * MM, height: 227.0 * MM, units: Unit::Millimeters },
    Preset { name: "AB (210 × 257 mm)", intent: Intent::Print, width: 210.0 * MM, height: 257.0 * MM, units: Unit::Millimeters },
    Preset { name: "Japanese Postcard (100 × 148 mm)", intent: Intent::Print, width: 100.0 * MM, height: 148.0 * MM, units: Unit::Millimeters },
    Preset {
        name: "Japanese Double Postcard (148 × 200 mm)",
        intent: Intent::Print,
        width: 148.0 * MM,
        height: 200.0 * MM,
        units: Unit::Millimeters,
    },
    Preset { name: "B6 (JIS 128 × 182 mm)", intent: Intent::Print, width: 128.0 * MM, height: 182.0 * MM, units: Unit::Millimeters },
    Preset { name: "Japanese Business Card (91 × 55 mm)", intent: Intent::Print, width: 91.0 * MM, height: 55.0 * MM, units: Unit::Millimeters },
    Preset { name: "Business Card", intent: Intent::Print, width: 252.0, height: 144.0, units: Unit::Picas },
    Preset { name: "Postcard", intent: Intent::Print, width: 432.0, height: 288.0, units: Unit::Picas },
    Preset { name: "Web 1920 × 1080", intent: Intent::Web, width: 1920.0, height: 1080.0, units: Unit::Pixels },
    Preset { name: "Web 1366 × 768", intent: Intent::Web, width: 1366.0, height: 768.0, units: Unit::Pixels },
    Preset { name: "Web 1024 × 768", intent: Intent::Web, width: 1024.0, height: 768.0, units: Unit::Pixels },
    Preset { name: "Mobile 1080 × 1920", intent: Intent::Mobile, width: 1080.0, height: 1920.0, units: Unit::Pixels },
    Preset { name: "Mobile 390 × 844", intent: Intent::Mobile, width: 390.0, height: 844.0, units: Unit::Pixels },
    Preset { name: "Tablet 1024 × 1366", intent: Intent::Mobile, width: 1024.0, height: 1366.0, units: Unit::Pixels },
];

/// File → New → Document parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewDocument {
    pub title: String,
    pub intent: Intent,
    pub width: f64,
    pub height: f64,
    pub pages: usize,
    pub start_page: u32,
    pub facing_pages: bool,
    /// Binding: Right to Left (page 1 a left page, spreads laid out right to left), as Document
    /// Setup sets it later.
    pub right_to_left_binding: bool,
    pub primary_text_frame: bool,
    pub columns: u32,
    pub gutter: f64,
    pub margins: Margins,
    pub bleed: [f64; 4],
    pub slug: [f64; 4],
    pub units: Unit,
}

impl Default for NewDocument {
    fn default() -> Self {
        NewDocument {
            title: "Untitled-1".into(),
            intent: Intent::Print,
            width: 612.0,
            height: 792.0,
            pages: 1,
            start_page: 1,
            facing_pages: true,
            right_to_left_binding: false,
            primary_text_frame: false,
            columns: 1,
            gutter: 12.0,
            margins: Margins::uniform(36.0),
            bleed: [0.0; 4],
            slug: [0.0; 4],
            units: Unit::Picas,
        }
    }
}

impl NewDocument {
    pub fn from_preset(name: &str) -> Option<Self> {
        let p = PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name))?;
        let web = p.intent != Intent::Print;
        Some(NewDocument {
            intent: p.intent,
            width: p.width,
            height: p.height,
            units: p.units,
            facing_pages: !web,
            margins: if p.units == Unit::Millimeters { Margins::uniform(12.7 * MM) } else { Margins::uniform(36.0) },
            ..Default::default()
        })
    }
}

impl Document {
    /// Build a new document.
    pub fn new(nd: &NewDocument) -> Document {
        let clean = |v: f64| if v.is_finite() { v.max(0.0) } else { 36.0 };
        let default_margins = Margins {
            top: clean(nd.margins.top),
            bottom: clean(nd.margins.bottom),
            inside: clean(nd.margins.inside),
            outside: clean(nd.margins.outside),
        };
        let default_columns = Columns {
            count: nd.columns.clamp(1, crate::MAX_COLUMNS),
            gutter: if nd.gutter.is_finite() { nd.gutter.max(0.0) } else { Columns::default().gutter },
            positions: None,
        };
        let (cols, gutter) = (default_columns.count, default_columns.gutter);
        let settings = DocSettings {
            intent: nd.intent,
            page_width: nd.width,
            page_height: nd.height,
            facing_pages: nd.facing_pages,
            right_to_left_binding: nd.right_to_left_binding,
            primary_text_frame: nd.primary_text_frame,
            bleed: nd.bleed,
            slug: nd.slug,
            margins: Some(default_margins),
            columns: Some(default_columns),
            horizontal_units: nd.units,
            vertical_units: nd.units,
            blend_space: if nd.intent == Intent::Print { crate::BlendSpace::Cmyk } else { crate::BlendSpace::Rgb },
            glyph_fallback: false,
            ..Default::default()
        };
        let mut d = Document {
            title: nd.title.clone(),
            file_info: Default::default(),
            settings,
            spreads: vec![],
            parents: vec![],
            layers: vec![],
            stories: crate::StoryMap::new(),
            styles: Arc::new(Styles::default()),
            swatches: designcraft_color::default_swatches(),
            color_groups: vec![],
            conditions: vec![],
            inks: Default::default(),
            color_profiles: Default::default(),
            stroke_styles: vec![],
            presets: Default::default(),
            articles: vec![],
            xml: Default::default(),
            endnote_options: Default::default(),
            endnote_story: None,
            sections: vec![Section {
                start: 0,
                start_number: Some(nd.start_page.max(1)),
                style: Default::default(),
                prefix: String::new(),
                marker: String::new(),
                include_prefix: false,
                layout: None,
            }],
            assets: BTreeMap::new(),
            hyperlinks: vec![],
            data_merge: DataMerge::default(),
            bookmarks: vec![],
            user_words: vec![],
            removed_words: vec![],
            hyphenation_exceptions: vec![],
            dictionaries: Default::default(),
            tocs: vec![],
            toc_styles: vec![],
            text_variables: crate::vars::defaults(),
            footnote_options: Default::default(),
            xref_formats: crate::xref::default_formats(),
            index: None,
            created: crate::vars::now(),
            modified: 0,
            next_id: 0,
            id_floor: Default::default(),
            cell_style_direct: true,
            font_scope: 0,
            alpha_outlines: Vec::new(),
        };
        let lid = LayerId(d.alloc());
        d.layers.push(Layer {
            id: lid,
            name: "Layer 1".into(),
            color: LAYER_COLORS[0].1,
            visible: true,
            locked: false,
            printable: true,
            show_guides: true,
            lock_guides: false,
            suppress_wrap_when_hidden: false,
        });
        // A-Parent.
        let parent_id = d.add_parent("A", "Parent", cols, gutter, default_margins);
        // Document pages.
        let pages: Vec<Page> = (0..nd.pages.max(1)).map(|_| d.make_page(Some(parent_id), cols, gutter, default_margins)).collect();
        d.spreads = vec![Arc::new(Spread { id: SpreadId(d.alloc()), pages, items: crate::ItemList::new(), parent: None, allow_shuffle: true })];
        d.repaginate();
        if nd.primary_text_frame {
            d.add_primary_frames(cols, gutter);
        }
        d
    }

    /// Primary Text Frame: a margin-sized frame on every page, threaded into one story.
    fn add_primary_frames(&mut self, columns: u32, gutter: f64) {
        let layer = self.default_layer();
        let mut prev: Option<ItemId> = None;
        let mut story = None;
        for page in 0..self.page_count() {
            let Some((si, pi)) = self.page_loc(page) else { continue };
            let r = self.spreads[si].pages[pi].margin_rect();
            let Ok((fid, sid)) = self.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default()) else { continue };
            if let Some(it) = self.item_mut(fid)
                && let Some(tf) = it.text_frame_mut()
            {
                tf.options.columns = columns.max(1);
                tf.options.gutter = gutter;
            }
            match prev {
                Some(p) => {
                    let _ = self.thread(p, fid);
                }
                None => story = Some(sid),
            }
            prev = Some(fid);
        }
        self.settings.primary_story = story;
    }

    fn make_page(&mut self, parent: Option<SpreadId>, columns: u32, gutter: f64, margins: Margins) -> Page {
        Page {
            id: PageId(self.alloc()),
            width: self.settings.page_width,
            height: self.settings.page_height,
            x: 0.0,
            margins,
            columns: Columns { count: columns.max(1), gutter, positions: None },
            local_margins: false,
            parent,
            side: PageSide::Single,
            overridden: vec![],
            guides: vec![],
            show_parent_items: true,
            liquid: Default::default(),
            transition: None,
            view_rotation: 0,
            show_parent_overlay: false,
        }
    }

    /// Add a parent spread (`prefix`-`name`) with the document's default page count and size, and return its id.
    pub fn add_parent(&mut self, prefix: &str, name: &str, columns: u32, gutter: f64, margins: Margins) -> SpreadId {
        let n = if self.settings.facing_pages { 2 } else { 1 };
        let size = (self.settings.page_width, self.settings.page_height);
        self.add_parent_with_pages(prefix, name, n, size, Columns { count: columns.max(1), gutter, positions: None }, margins)
    }

    /// Add a parent spread (`prefix`-`name`) with `pages` pages (clamped to `1..=MAX_SPREAD_PAGES`)
    /// of size `(width, height)` and return its id. Only `columns.count` and `columns.gutter` are
    /// used: custom column positions (`columns.positions`) are not carried over, so a caller that wants
    /// them sets them on the pages afterwards.
    pub fn add_parent_with_pages(
        &mut self,
        prefix: &str,
        name: &str,
        pages: usize,
        size: (f64, f64),
        columns: Columns,
        margins: Margins,
    ) -> SpreadId {
        let n = pages.clamp(1, MAX_SPREAD_PAGES);
        let (width, height) = size;
        let mut spread_pages: Vec<Page> = (0..n)
            .map(|_| {
                let mut pg = self.make_page(None, columns.count, columns.gutter, margins);
                pg.width = width;
                pg.height = height;
                pg
            })
            .collect();
        assign_parent_sides(&mut spread_pages, self.settings.facing_pages, self.settings.right_to_left_binding);
        let id = SpreadId(self.alloc());
        let mut sp = Spread {
            id,
            pages: spread_pages,
            items: crate::ItemList::new(),
            parent: Some(ParentInfo { prefix: prefix.into(), name: name.into(), based_on: None }),
            allow_shuffle: true,
        };
        sp.relayout();
        self.parents.push(Arc::new(sp));
        id
    }

    /// Change the number of pages in parent spread `id` (`1..=MAX_SPREAD_PAGES`).
    /// Growing appends pages matching the last existing page's size, margins and columns; shrinking
    /// removes trailing pages and their items (detaching local overrides that pointed to them).
    /// Surviving items and vertical guides follow their pages across any relayout shift.
    pub fn set_parent_page_count(&mut self, id: SpreadId, count: usize) -> Result<()> {
        if !(1..=MAX_SPREAD_PAGES).contains(&count) {
            return Err(DocError::Invalid(format!("a spread holds 1 to {MAX_SPREAD_PAGES} pages")));
        }
        let index = self.parent_index(id).ok_or_else(|| DocError::Invalid(format!("no parent {id}")))?;
        let old_count = self.parents[index].pages.len();
        if old_count == count {
            return Ok(());
        }
        if count < old_count {
            let mut roots = Vec::new();
            let mut deleted = HashSet::new();
            if let Some(sp) = self.parents.get(index) {
                for item in &sp.items {
                    if sp.owning_page_at_x(item.bounds().center().x).is_some_and(|k| k >= count) {
                        roots.push(item.id);
                        item.walk(&mut |it| {
                            deleted.insert(it.id);
                        });
                    }
                }
            }
            for item in roots {
                self.remove_item(item)?;
            }
            if !deleted.is_empty() {
                self.detach_removed_parent_items(&deleted);
            }
        }

        let keep = old_count.min(count);
        let (old_x, was_left, item_pages, template) = {
            let sp = self.parents.get(index).ok_or_else(|| DocError::Invalid(format!("no parent {id}")))?;
            let old_x: Vec<f64> = sp.pages.iter().take(keep).map(|p| p.x).collect();
            let was_left: Vec<bool> = sp.pages.iter().take(keep).map(|p| p.side == PageSide::Left).collect();
            let item_pages: Vec<Option<usize>> = sp.items.iter().map(|it| sp.owning_page_at_x(it.bounds().center().x)).collect();
            let template = sp.pages.last().cloned();
            (old_x, was_left, item_pages, template)
        };

        let mut added = Vec::with_capacity(count.saturating_sub(old_count));
        for _ in old_count..count {
            let mut pg = match &template {
                Some(src) => {
                    let mut p = self.make_page(None, src.columns.count, src.columns.gutter, src.margins);
                    p.width = src.width;
                    p.height = src.height;
                    p.columns = src.columns.clone();
                    p.side = src.side;
                    p
                }
                None => self.make_page(None, 1, 12.0, Margins::uniform(36.0)),
            };
            pg.local_margins = false;
            added.push(pg);
        }

        let facing = self.settings.facing_pages;
        let rtl = self.settings.right_to_left_binding;
        if let Some(sp) = self.parents.get_mut(index).map(Arc::make_mut) {
            if count < old_count {
                sp.pages.truncate(count);
            } else {
                sp.pages.extend(added);
            }
            assign_parent_sides(&mut sp.pages, facing, rtl);
            for (k, pg) in sp.pages.iter_mut().enumerate() {
                if k < keep {
                    if was_left[k] != (pg.side == PageSide::Left) && pg.columns.positions.is_some() {
                        pg.columns = pg.columns.mirrored(pg.margin_rect().width());
                    }
                } else if let Some(src) = &template {
                    pg.columns = pg.columns_from(src);
                }
            }
            // `relayout` moves the pages' vertical guides with them.
            sp.relayout();
            let shifts: Vec<f64> = sp.pages.iter().take(keep).enumerate().map(|(k, p)| p.x - old_x[k]).collect();
            for (item, page_idx) in sp.items.iter_mut().zip(item_pages) {
                if let Some(dx) = page_idx.and_then(|k| shifts.get(k)).copied().filter(|dx| *dx != 0.0) {
                    let item = Arc::make_mut(item);
                    item.xf = Affine::translate((dx, 0.0)) * item.xf;
                }
            }
        }
        self.sync_parent_margins();
        Ok(())
    }

    /// Add an empty copy of parent `id` after the last parent: the same pages (size, margins, columns,
    /// guides) and base parent, fresh ids, prefix `prefix`. Returns the copy's id and index; the
    /// caller copies the items.
    pub fn duplicate_parent_shell(&mut self, id: SpreadId, prefix: &str) -> Result<(SpreadId, usize)> {
        let src = self.parent_index(id).and_then(|i| self.parents.get(i)).ok_or_else(|| DocError::Invalid(format!("no parent {id}")))?;
        let mut sp = Spread::clone(src);
        sp.items.clear();
        for pg in &mut sp.pages {
            pg.overridden.clear();
        }
        sp.id = SpreadId(self.alloc());
        for k in 0..sp.pages.len() {
            let pid = PageId(self.alloc());
            if let Some(pg) = sp.pages.get_mut(k) {
                pg.id = pid;
            }
        }
        if let Some(info) = sp.parent.as_mut() {
            info.prefix = prefix.into();
        }
        let new = sp.id;
        self.parents.push(Arc::new(sp));
        Ok((new, self.parents.len().saturating_sub(1)))
    }

    /// Delete a parent spread and unapply it wherever it is used. Local overrides survive as
    /// ordinary items; the deleted parent's own items leave their text threads normally.
    pub fn delete_parent(&mut self, id: SpreadId) -> Result<()> {
        let index = self.parent_index(id).ok_or_else(|| DocError::Invalid(format!("no parent {id}")))?;
        let parent = self.parents.get(index).ok_or_else(|| DocError::Invalid(format!("no parent {id}")))?;
        let roots: Vec<_> = parent.items.iter().map(|item| item.id).collect();
        let mut deleted = HashSet::new();
        for item in &parent.items {
            item.walk(&mut |item| {
                deleted.insert(item.id);
            });
        }
        for item in roots {
            self.remove_item(item)?;
        }
        self.parents.remove(index);

        for spread in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            let spread = Arc::make_mut(spread);
            if let Some(parent) = &mut spread.parent
                && parent.based_on == Some(id)
            {
                parent.based_on = None;
            }
            for page in &mut spread.pages {
                if page.parent == Some(id) {
                    page.parent = None;
                }
            }
        }
        self.detach_removed_parent_items(&deleted);
        Ok(())
    }

    /// Drop override records pointing to `deleted` parent items and detach surviving local copies.
    fn detach_removed_parent_items(&mut self, deleted: &HashSet<ItemId>) {
        let mut detached = Vec::new();
        for spread in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            let spread = Arc::make_mut(spread);
            for page in &mut spread.pages {
                page.overridden.retain(|item| !deleted.contains(item));
            }
            for item in &spread.items {
                item.walk(&mut |item| {
                    if item.overrides.is_some_and(|source| deleted.contains(&source)) {
                        detached.push(item.id);
                    }
                });
            }
        }
        for item in detached {
            if let Some(item) = self.item_mut(item) {
                item.overrides = None;
            }
        }
    }

    /// List the pages of each facing parent spread in binding order: left then right, or right
    /// then left when bound right to left. Positions stay, so the parent items keep their pages.
    pub fn order_parent_pages(&mut self) {
        let first = if self.settings.right_to_left_binding { PageSide::Right } else { PageSide::Left };
        for sp in &mut self.parents {
            let pair = matches!(sp.pages.as_slice(), [a, b] if a.side != b.side && a.side != PageSide::Single && b.side != PageSide::Single);
            if pair && sp.pages.first().is_some_and(|p| p.side != first) {
                Arc::make_mut(sp).pages.reverse();
            }
        }
    }

    pub fn parent_index(&self, id: SpreadId) -> Option<usize> {
        self.parents.iter().position(|p| p.id == id)
    }

    /// The next free parent prefix (A, B, C…).
    pub fn next_parent_prefix(&self) -> String {
        for c in 'A'..='Z' {
            let s = c.to_string();
            if !self.parents.iter().any(|p| p.parent.as_ref().is_some_and(|i| i.prefix == s)) {
                return s;
            }
        }
        format!("P{}", self.parents.len() + 1)
    }

    /// Redistribute document pages into spreads (facing: page 1 alone on the right, then pairs).
    /// Items move with the page their centre is on. Spreads with `allow_shuffle == false` are kept.
    /// Facing pages take their side from their page number, as InDesign shuffles them: an odd
    /// number is a right page (a left page bound right to left), so a section that starts at 1 on
    /// a left page moves it to the right and the pages after it follow.
    pub fn repaginate(&mut self) {
        let odd: Vec<bool> = self.page_numbers(self.page_count()).into_iter().map(|n| n % 2 == 1).collect();
        // A layout starts a spread of its own.
        let layout_starts: HashSet<usize> = self.sections.iter().filter(|s| s.layout.is_some() && s.start > 0).map(|s| s.start).collect();
        let mut breaks: Vec<bool> = Vec::new();
        // Collect pages with their items (items in page-relative coordinates) and their numbers' parity.
        let mut pages: Vec<(Page, Vec<(usize, Arc<Item>)>)> = Vec::new();
        // Items keep their stacking order, whichever page of the rebuilt spread they are on.
        let mut order = 0;
        let mut parity: Vec<bool> = Vec::new();
        let mut kept: Vec<(usize, Arc<Spread>)> = Vec::new();
        // Whether each shuffled page was a left page, to mirror its dragged columns if it moves.
        let mut was_left: BTreeMap<PageId, bool> = BTreeMap::new();
        let mut guide_owners: Vec<GuideOwner> = Vec::new();
        let mut abs = 0;
        let facing = self.settings.facing_pages;
        for sp in self.spreads.drain(..) {
            // A lone page split off a spread stays too, with its side, also while a move
            // flattens the document. A lone single-sided page has no side to keep once facing
            // pages are on (it was locked without them), so it shuffles and takes its side from
            // its page number.
            let lone_single = facing && sp.pages.len() == 1 && sp.pages[0].side == PageSide::Single;
            if !sp.allow_shuffle && !lone_single {
                abs += sp.pages.len();
                kept.push((pages.len(), sp));
                continue;
            }
            for p in &sp.pages {
                parity.push(odd.get(abs).copied().unwrap_or(abs % 2 == 0));
                breaks.push(layout_starts.contains(&abs));
                was_left.insert(p.id, p.side == PageSide::Left);
                abs += 1;
            }
            // A spread guide goes with the page it lies over in this spread, which may not be
            // the page that stores it, nor stay in a spread with it.
            for (i, p) in sp.pages.iter().enumerate() {
                for (k, g) in p.guides.iter().enumerate() {
                    if g.spread && g.orientation == Orientation::Vertical {
                        let owner = &sp.pages[sp.page_under_guide(i, g.position)];
                        guide_owners.push(GuideOwner { stored: p.id, index: k, owner: owner.id, owner_x: owner.x, position: g.position });
                    }
                }
            }
            let mut sp = Arc::unwrap_or_clone(sp);
            let mut per: Vec<Vec<(usize, Arc<Item>)>> = vec![Vec::new(); sp.pages.len()];
            for it in std::mem::take(&mut sp.items) {
                let cx = it.bounds().center().x;
                let pi = sp.page_at_x(cx).unwrap_or(0);
                let dx = sp.pages[pi].x;
                let mut it = Arc::unwrap_or_clone(it);
                it.xf = Affine::translate((-dx, 0.0)) * it.xf;
                per[pi].push((order, Arc::new(it)));
                order += 1;
            }
            for (p, items) in sp.pages.into_iter().zip(per) {
                pages.push((p, items));
            }
        }
        let rtl = facing && self.settings.right_to_left_binding;
        let mut spreads: Vec<Spread> = Vec::new();
        let mut cur: Vec<(Page, Vec<(usize, Arc<Item>)>)> = Vec::new();
        let total = pages.len();
        let flush = |cur: &mut Vec<(Page, Vec<(usize, Arc<Item>)>)>, spreads: &mut Vec<Spread>, id: SpreadId| {
            if cur.is_empty() {
                return;
            }
            let mut sp = Spread { id, pages: vec![], items: crate::ItemList::new(), parent: None, allow_shuffle: true };
            let n = cur.len();
            let mut all_items = Vec::new();
            for (i, (mut p, items)) in cur.drain(..).enumerate() {
                p.side = if !facing {
                    PageSide::Single
                } else if n == 1 {
                    // Lone page: right if odd page number position, decided by caller via side preset.
                    p.side
                } else if (i == 0) != rtl {
                    PageSide::Left
                } else {
                    PageSide::Right
                };
                all_items.push(items);
                sp.pages.push(p);
            }
            sp.relayout();
            let mut placed = Vec::new();
            for (p, items) in sp.pages.iter().zip(all_items) {
                for (n, it) in items {
                    let mut it = Arc::unwrap_or_clone(it);
                    it.xf = Affine::translate((p.x, 0.0)) * it.xf;
                    placed.push((n, Arc::new(it)));
                }
            }
            placed.sort_by_key(|(n, _)| *n);
            for (_, it) in placed {
                sp.items.push(it);
            }
            spreads.push(sp);
        };
        // A retained spread goes back between two shuffled pages, so the pages around it never
        // share a spread.
        let boundaries: HashSet<usize> = kept.iter().map(|(at, _)| *at).collect();
        for (i, (mut p, items)) in pages.into_iter().enumerate() {
            if facing && boundaries.contains(&i) && !cur.is_empty() {
                let id = SpreadId(self.alloc());
                flush(&mut cur, &mut spreads, id);
            }
            if facing {
                // A page is a right page when its number is odd (1, 3, 5 …), counting each
                // section from its start number (Document Setup › Start Page # included).
                // Bound right to left, odd pages are left pages and spreads start on the right.
                let odd = parity.get(i).copied().unwrap_or(i % 2 == 0);
                p.side = if odd != rtl { PageSide::Right } else { PageSide::Left };
                let starts = if rtl { PageSide::Right } else { PageSide::Left };
                // A right page closes its spread, so two right pages in a row (a section restart
                // at an even position) never share one.
                let after_ending = cur.last().is_some_and(|(q, _)| q.side != starts);
                let new_layout = breaks.get(i).copied().unwrap_or(false);
                if (p.side == starts || after_ending || new_layout) && !cur.is_empty() {
                    let id = SpreadId(self.alloc());
                    flush(&mut cur, &mut spreads, id);
                }
                cur.push((p, items));
                if cur.len() == 2 || i + 1 == total {
                    let id = SpreadId(self.alloc());
                    flush(&mut cur, &mut spreads, id);
                }
            } else {
                cur.push((p, items));
                let id = SpreadId(self.alloc());
                flush(&mut cur, &mut spreads, id);
            }
        }
        // `relayout` saw pages from different old spreads, so it cannot tell which page a spread
        // guide lay over: put each at its owner's shift (its position unchanged when the owner
        // did not move), and onto the owner's page when the two ended in different spreads.
        let places: HashMap<PageId, (usize, usize)> =
            spreads.iter().enumerate().flat_map(|(si, sp)| sp.pages.iter().enumerate().map(move |(pi, p)| (p.id, (si, pi)))).collect();
        let mut moved: Vec<((usize, usize), usize, (usize, usize))> = Vec::new();
        for go in &guide_owners {
            let (Some(&(ss, sp_i)), Some(&(os, op))) = (places.get(&go.stored), places.get(&go.owner)) else { continue };
            let dx = spreads[os].pages[op].x - go.owner_x;
            spreads[ss].pages[sp_i].guides[go.index].position = go.position + dx;
            if ss != os {
                moved.push(((ss, sp_i), go.index, (os, op)));
            }
        }
        // Take them off the storing pages from the back, so the indices stay good, then keep them
        // in their old order on the owners.
        moved.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut taken: Vec<((usize, usize), usize, Guide)> =
            moved.iter().map(|&(from, k, to)| (to, k, spreads[from.0].pages[from.1].guides.remove(k))).collect();
        taken.reverse();
        for (to, _, g) in taken {
            spreads[to.0].pages[to.1].guides.push(g);
        }
        let mut out: Vec<Arc<Spread>> = spreads.into_iter().map(Arc::new).collect();
        // Re-insert kept (non-shuffling) spreads at roughly their old page positions.
        for (page_pos, sp) in kept.into_iter().rev() {
            let mut n = 0;
            let mut at = out.len();
            for (i, s) in out.iter().enumerate() {
                if n >= page_pos {
                    at = i;
                    break;
                }
                n += s.pages.len();
            }
            out.insert(at, sp);
        }
        self.spreads = out;
        // A page that crosses the spine keeps its inside and outside margins, so its margin box
        // mirrors; its dragged column guides mirror with it, as in InDesign.
        let crossed = |p: &Page| was_left.get(&p.id).is_some_and(|&l| l != (p.side == PageSide::Left)) && p.columns.positions.is_some();
        for sp in &mut self.spreads {
            if !sp.pages.iter().any(crossed) {
                continue;
            }
            for p in &mut Arc::make_mut(sp).pages {
                if crossed(&*p) {
                    p.columns = p.columns.mirrored(p.margin_rect().width());
                }
            }
        }
        // Pages can change sides, and so parent pages.
        self.sync_parent_margins();
    }

    /// [`repaginate`](Self::repaginate), unless the pages are already where it would put them:
    /// then the spreads stay as they were, with their ids and the document's id counter, so
    /// repaginating a document twice is the same as doing it once. Returns whether anything
    /// changed. A page on the wrong side is not "already there", whatever its number.
    pub fn repaginate_if_needed(&mut self) -> bool {
        let before = self.spreads.clone();
        let next_id = self.next_id;
        self.repaginate();
        if same_layout(&before, &self.spreads) {
            self.spreads = before;
            self.next_id = next_id;
            return false;
        }
        true
    }

    /// Insert `count` pages after absolute page `after` (None = at the start), using `parent`.
    pub fn insert_pages(&mut self, after: Option<usize>, count: usize, parent: Option<SpreadId>) -> Result<Vec<PageId>> {
        if count == 0 {
            return Ok(vec![]);
        }
        let n = self.page_count();
        let at = after.map_or(0, |a| a.saturating_add(1).min(n));
        // Sections (and the layouts they start) stay with their first page: the ones after the
        // insertion point move along. Pages inserted after a layout's last page join that layout.
        for sec in &mut self.sections {
            if sec.start >= at && sec.start > 0 {
                sec.start = sec.start.saturating_add(count);
            }
        }
        let template = self.page(at.saturating_sub(1).min(n.saturating_sub(1))).cloned();
        let dm = self.default_margins();
        let use_doc_defaults = parent.is_none()
            && template.as_ref().is_some_and(|t| !t.local_margins && (dm.fits(t.width, t.height) || !t.margins.fits(t.width, t.height)));
        let (cols, gutter, margins, default_positions) = match &template {
            Some(t) if !use_doc_defaults => (t.columns.count, t.columns.gutter, t.margins, None),
            _ => {
                let c = self.default_columns();
                (c.count, c.gutter, dm, c.positions)
            }
        };
        let mut ids = Vec::new();
        let new_pages: Vec<Page> = (0..count)
            .map(|_| {
                let mut p = self.make_page(parent, cols, gutter, margins);
                if let Some(t) = &template {
                    p.width = t.width;
                    p.height = t.height;
                }
                if let Some(t) = template.as_ref().filter(|_| !use_doc_defaults) {
                    // Dragged column guides too: the same width and margins keep them valid.
                    // They are taken as for this single page; repaginating mirrors them if the
                    // page lands on a left page.
                    p.columns.positions = p.columns_from(t).positions;
                    if parent.is_none() {
                        p.local_margins = t.local_margins;
                    }
                } else if let Some(pos) = &default_positions {
                    let c = Columns { count: cols, gutter, positions: Some(pos.clone()) };
                    if c.valid_positions(p.margin_rect().width()).is_some() {
                        p.columns.positions = c.positions;
                    }
                }
                ids.push(p.id);
                p
            })
            .collect();
        // Splice into the spread holding page `at` (or append a new spread), then repaginate. At
        // the start of a spread that doesn't shuffle, the pages go in before it instead.
        let loc = match self.page_loc(at) {
            Some((si, 0)) if !self.spreads[si].allow_shuffle => {
                let id = SpreadId(self.alloc());
                let mut sp = Spread { id, pages: new_pages, items: crate::ItemList::new(), parent: None, allow_shuffle: true };
                sp.relayout();
                self.spreads.insert(si, Arc::new(sp));
                self.repaginate();
                return Ok(ids);
            }
            l => l,
        };
        match loc {
            Some((si, pi)) => {
                let sp = Arc::make_mut(&mut self.spreads[si]);
                let x = sp.pages[pi].x;
                let w: f64 = new_pages.iter().map(|p| p.width).sum();
                // Shift items right of the insertion point.
                for it in &mut sp.items {
                    if it.bounds().center().x >= x {
                        let it = Arc::make_mut(it);
                        it.xf = Affine::translate((w, 0.0)) * it.xf;
                    }
                }
                for (k, p) in new_pages.into_iter().enumerate() {
                    sp.pages.insert(pi + k, p);
                }
                sp.relayout();
            }
            None => {
                let id = SpreadId(self.alloc());
                let mut sp = Spread { id, pages: new_pages, items: crate::ItemList::new(), parent: None, allow_shuffle: true };
                sp.relayout();
                self.spreads.push(Arc::new(sp));
            }
        }
        self.repaginate();
        Ok(ids)
    }

    /// Whether absolute page `abs` holds page items: the ones Delete Pages removes with it
    /// (an item belongs to the page its centre is over).
    pub fn page_has_items(&self, abs: usize) -> bool {
        let Some((si, pi)) = self.page_loc(abs) else { return false };
        let Some(sp) = self.spreads.get(si) else { return false };
        sp.items.iter().any(|it| sp.page_at_x(it.bounds().center().x) == Some(pi))
    }

    /// Delete absolute pages (items whose centre is on a deleted page are deleted too).
    pub fn delete_pages(&mut self, pages: &[usize]) -> Result<()> {
        let mut doomed: Vec<(usize, usize)> = pages.iter().filter_map(|p| self.page_loc(*p)).collect();
        doomed.sort();
        doomed.dedup();
        // The pages it will remove, not the indices it was given: asking for [0, 0, 1, 2] of four
        // pages removes three of them and leaves one, which is allowed.
        if doomed.len() >= self.page_count() {
            return Err(DocError::Invalid("a document needs at least one page".into()));
        }
        let mut remove_items: Vec<ItemId> = Vec::new();
        for &(si, pi) in &doomed {
            let sp = &self.spreads[si];
            for it in &sp.items {
                if sp.page_at_x(it.bounds().center().x) == Some(pi) {
                    remove_items.push(it.id);
                }
            }
        }
        for id in remove_items {
            let _ = self.remove_item(id);
        }
        for &(si, pi) in doomed.iter().rev() {
            let sp = Arc::make_mut(&mut self.spreads[si]);
            let w = sp.pages[pi].width;
            let x = sp.pages[pi].x;
            sp.pages.remove(pi);
            for it in &mut sp.items {
                if it.bounds().center().x >= x + w {
                    let it = Arc::make_mut(it);
                    it.xf = Affine::translate((-w, 0.0)) * it.xf;
                }
            }
            sp.relayout();
        }
        self.spreads.retain(|s| !s.pages.is_empty());
        // Sections follow their pages: a section whose first page is deleted starts at the next
        // page left, unless another section already starts there (or no page is left).
        let mut gone: Vec<usize> = pages.to_vec();
        gone.sort_unstable();
        gone.dedup();
        let left = self.page_count();
        let mut sections = std::mem::take(&mut self.sections);
        for sec in &mut sections {
            let before = gone.partition_point(|g| *g < sec.start);
            sec.start = sec.start.saturating_sub(before);
        }
        self.sections = settle_sections(sections, left);
        self.repaginate();
        Ok(())
    }

    /// Move absolute page `from` so it ends up at index `to` (items travel with it).
    pub fn move_page(&mut self, from: usize, to: usize) -> Result<()> {
        let n = self.page_count();
        if from >= n || to >= n {
            return Err(DocError::NoPage(from.max(to)));
        }
        if from == to {
            return Ok(());
        }
        // Flatten to single-page spreads, reorder, repaginate.
        let facing = self.settings.facing_pages;
        self.settings.facing_pages = false;
        self.repaginate();
        let sp = self.spreads.remove(from);
        self.spreads.insert(to, sp);
        // Sections (and the layouts they start) keep their first page wherever it moved; one whose
        // first page moves away starts at its next page, as when that page is deleted.
        let moved = |i: usize| {
            if from < to && i > from && i <= to {
                i.saturating_sub(1)
            } else if to < from && i >= to && i < from {
                i.saturating_add(1)
            } else {
                i
            }
        };
        let mut sections = std::mem::take(&mut self.sections);
        for sec in sections.iter_mut().filter(|s| s.start > 0) {
            sec.start = if sec.start == from { moved(from.saturating_add(1)) } else { moved(sec.start) };
        }
        sections.sort_by_key(|s| s.start);
        self.sections = settle_sections(sections, n);
        self.settings.facing_pages = facing;
        self.repaginate();
        Ok(())
    }

    /// Whether [`Self::move_pages`] can reorder a multi-page selection in this document.
    /// Multi-page moves flatten to single-page spreads and repaginate, which is unsupported when
    /// any multi-page spread has `allow_shuffle == false`.
    pub fn supports_multi_page_move(&self) -> bool {
        !self.spreads.iter().any(|sp| !sp.allow_shuffle && sp.pages.len() > 1)
    }

    /// Move distinct absolute `pages` (preserving their order relative to one another) to the gap
    /// before `insert_at` (`0..=page_count()`; items travel with their pages).
    pub fn move_pages(&mut self, pages: &[usize], insert_at: usize) -> Result<()> {
        let n = self.page_count();
        if insert_at > n {
            return Err(DocError::NoPage(insert_at));
        }
        let mut moving = Vec::with_capacity(pages.len());
        for &p in pages {
            if p >= n {
                return Err(DocError::NoPage(p));
            }
            moving.push(p);
        }
        moving.sort_unstable();
        moving.dedup();
        let (Some(&first), Some(&last)) = (moving.first(), moving.last()) else {
            return Ok(());
        };
        if last.saturating_sub(first).saturating_add(1) == moving.len() && (first..=last.saturating_add(1)).contains(&insert_at) {
            return Ok(());
        }
        if !self.supports_multi_page_move() {
            return Err(DocError::Invalid("moving pages with a non-shuffling multi-page spread is not supported".into()));
        }
        let dest = insert_at.saturating_sub(moving.partition_point(|&m| m < insert_at));
        let facing = self.settings.facing_pages;
        self.settings.facing_pages = false;
        self.repaginate();
        if self.spreads.len() != n {
            self.settings.facing_pages = facing;
            self.repaginate();
            return Err(DocError::Invalid("cannot reorder spreads while page count differs from spread count".into()));
        }
        let mut taken = Vec::with_capacity(moving.len());
        let mut remaining = Vec::with_capacity(n.saturating_sub(moving.len()));
        for (i, sp) in self.spreads.drain(..).enumerate() {
            if moving.binary_search(&i).is_ok() {
                taken.push(sp);
            } else {
                remaining.push(sp);
            }
        }
        let tail = remaining.split_off(dest.min(remaining.len()));
        self.spreads = remaining;
        self.spreads.extend(taken);
        self.spreads.extend(tail);
        let k = moving.len();
        let new_pos_of = |i: usize| match moving.binary_search(&i) {
            Ok(pos) => dest.saturating_add(pos),
            Err(before) => {
                let rem_idx = i.saturating_sub(before);
                if rem_idx < dest { rem_idx } else { rem_idx.saturating_add(k) }
            }
        };
        let mut sections = std::mem::take(&mut self.sections);
        sections.sort_by_key(|s| s.start);
        let had_zero = sections.first().is_some_and(|s| s.start == 0);
        // Each section anchors within its own pre-move span `start..end`:
        // - its original start if that page stays behind,
        // - otherwise the first staying page still inside this section,
        // - otherwise (all pages of the section moved) its moved start page.
        // Disjoint spans mapped through the bijection `new_pos_of` yield distinct starts in `0..n`,
        // so moving an entire numbered section preserves every section's numbering metadata.
        let starts: Vec<usize> = sections.iter().map(|s| s.start).collect();
        for (idx, sec) in sections.iter_mut().enumerate() {
            let Some(&start) = starts.get(idx) else {
                continue;
            };
            if start >= n {
                continue;
            }
            let end = starts.get(idx.saturating_add(1)..).and_then(|rest| rest.iter().copied().find(|&next| next > start)).unwrap_or(n).min(n);
            let anchor = if moving.binary_search(&start).is_err() {
                start
            } else if let Some(stay) = (start..end).find(|i| moving.binary_search(i).is_err()) {
                stay
            } else {
                start
            };
            sec.start = new_pos_of(anchor);
        }
        if had_zero
            && !sections.iter().any(|s| s.start == 0)
            && let Some(first) = sections.first_mut()
        {
            first.start = 0;
        }
        sections.sort_by_key(|s| s.start);
        self.sections = settle_sections(sections, n);
        self.settings.facing_pages = facing;
        self.repaginate();
        Ok(())
    }

    /// Move absolute page `abs` (with the objects on it) to the end of spread `to`, which stops
    /// shuffling (Layout › Pages: spreads of up to 10 pages).
    pub fn page_to_spread(&mut self, abs: usize, to: usize) -> Result<()> {
        let (si, pi) = self.page_loc(abs).ok_or(DocError::NoPage(abs))?;
        if to >= self.spreads.len() {
            return Err(DocError::Invalid(format!("no spread {to}")));
        }
        if si == to {
            return Ok(());
        }
        if self.spreads[to].pages.len() >= 10 {
            return Err(DocError::Invalid("a spread holds at most 10 pages".into()));
        }
        // Take the page and its objects out of their spread.
        let src = Arc::make_mut(&mut self.spreads[si]);
        let page = src.pages.remove(pi);
        let pb = page.bounds();
        let (moving, staying): (Vec<_>, Vec<_>) = std::mem::take(&mut src.items).into_iter().partition(|it| {
            let c = it.bounds().center();
            c.x >= pb.x0 && c.x < pb.x1
        });
        src.items = staying.into();
        src.relayout();
        // Append to the target; objects keep their place on the page.
        let dst = Arc::make_mut(&mut self.spreads[to]);
        let x = dst.pages.last().map_or(0.0, |p| p.x + p.width);
        let dx = x - page.x;
        dst.pages.push(page);
        dst.relayout();
        dst.allow_shuffle = false;
        for it in moving {
            let mut it = Arc::unwrap_or_clone(it);
            it.xf = Affine::translate((dx, 0.0)) * it.xf;
            dst.items.push(Arc::new(it));
        }
        if self.spreads[si].pages.is_empty() {
            self.spreads.remove(si);
        }
        Ok(())
    }

    /// Split spread `si` into one spread per page. Each page keeps its side (so its inside and
    /// outside margins still mirror), its objects and its ruler guides, and each new spread stops
    /// shuffling, so adding or moving other pages leaves them alone. Returns the index of the
    /// first new spread. Objects that are off every page go with the nearest one.
    pub fn split_spread(&mut self, si: usize) -> Result<usize> {
        let sp = self.spreads.get(si).ok_or_else(|| DocError::Invalid(format!("no spread {si}")))?;
        if sp.pages.len() < 2 {
            return Err(DocError::Invalid(format!("spread {si} is a single page")));
        }
        // A single-sided page picks its parent page by its place in the spread, so splitting
        // one would change the parent page it shows.
        if sp.pages.iter().any(|p| p.side == PageSide::Single) {
            return Err(DocError::Invalid(format!("spread {si} has single-sided pages: only facing pages can be split")));
        }
        let mut sp = Arc::unwrap_or_clone(self.spreads.remove(si));
        // A spread's transition and view rotation are stored on its first page only: every page
        // keeps them, as the one of a spread of its own.
        let (transition, view_rotation) = (sp.pages[0].transition, sp.pages[0].view_rotation);
        for page in &mut sp.pages {
            page.transition = transition;
            page.view_rotation = view_rotation;
        }
        let mut per: Vec<Vec<Arc<Item>>> = vec![Vec::new(); sp.pages.len()];
        for it in std::mem::take(&mut sp.items) {
            let cx = it.bounds().center().x;
            // On a page, else the page nearest to it (the pasteboard and the gaps between pages).
            let gap = |p: &Page| (p.x - cx).max(cx - (p.x + p.width)).max(0.0);
            let pi = (0..sp.pages.len()).min_by(|a, b| gap(&sp.pages[*a]).total_cmp(&gap(&sp.pages[*b]))).unwrap_or(0);
            per[pi].push(it);
        }
        // A spread guide is stored on the spread's first page whatever it crosses: a vertical one goes
        // to the page it is over, a horizontal one crosses every page, so each page gets it.
        let n = sp.pages.len();
        let mut carried: Vec<Vec<Guide>> = vec![Vec::new(); n];
        for pi in 0..n {
            let (spread_guides, own): (Vec<Guide>, Vec<Guide>) = std::mem::take(&mut sp.pages[pi].guides).into_iter().partition(|g| g.spread);
            sp.pages[pi].guides = own;
            for g in spread_guides {
                match g.orientation {
                    Orientation::Vertical => carried[sp.page_at_x(g.position).unwrap_or(pi)].push(g),
                    Orientation::Horizontal => carried.iter_mut().for_each(|c| c.push(g.clone())),
                }
            }
        }
        for (page, more) in sp.pages.iter_mut().zip(carried) {
            page.guides.extend(more);
        }
        let mut singles = Vec::with_capacity(sp.pages.len());
        for (mut page, items) in sp.pages.into_iter().zip(per) {
            let dx = -page.x;
            for g in page.guides.iter_mut().filter(|g| g.orientation == Orientation::Vertical) {
                g.position += dx;
            }
            page.x = 0.0;
            let items: Vec<Arc<Item>> = items
                .into_iter()
                .map(|it| {
                    let mut it = Arc::unwrap_or_clone(it);
                    it.xf = Affine::translate((dx, 0.0)) * it.xf;
                    Arc::new(it)
                })
                .collect();
            let id = SpreadId(self.alloc());
            singles.push(Arc::new(Spread { id, pages: vec![page], items: items.into(), parent: None, allow_shuffle: false }));
        }
        self.spreads.splice(si..si, singles);
        Ok(si)
    }

    /// Apply a parent (None = [None]) to absolute pages.
    pub fn apply_parent(&mut self, pages: &[usize], parent: Option<SpreadId>) -> Result<()> {
        if let Some(p) = parent
            && self.parent_index(p).is_none()
        {
            return Err(DocError::Invalid(format!("no parent {p}")));
        }
        for &abs in pages {
            let (si, pi) = self.page_loc(abs).ok_or(DocError::NoPage(abs))?;
            Arc::make_mut(&mut self.spreads[si]).pages[pi].parent = parent;
        }
        self.sync_parent_margins();
        Ok(())
    }

    /// Parent page (spread index, page index) to show behind document page `abs`.
    pub fn parent_page_for(&self, abs: usize) -> Option<(usize, usize)> {
        self.parent_page_of(self.page(abs)?)
    }

    /// Parent page (spread index, page index) applied to `page`: the page on its side of its
    /// parent spread, or in its place for single-sided pages ([`Spread::parent_page_at`]).
    pub fn parent_page_of(&self, page: &Page) -> Option<(usize, usize)> {
        let pi = self.parent_index(page.parent?)?;
        // A parent spread can come without pages from a file.
        let parent = self.parents.get(pi)?;
        // Only a single-sided page's position matters: look for it only then.
        let index = if page.side == PageSide::Single && parent.pages.len() >= 2 {
            self.spreads.iter().find_map(|s| s.pages.iter().position(|p| p.id == page.id)).unwrap_or(0)
        } else {
            0
        };
        Some((pi, parent.parent_page_at(page.side, index)?))
    }

    /// The parent page applied to `page`.
    pub fn parent_page(&self, page: &Page) -> Option<&Page> {
        let (pi, qi) = self.parent_page_of(page)?;
        self.parents.get(pi)?.pages.get(qi)
    }

    /// Ruler guides `page` shows from its parent page, moved from the parent page's place in its
    /// spread to `page`'s place in its own. They stay stored on the parent page.
    pub fn parent_guides<'a>(&'a self, page: &Page) -> impl Iterator<Item = Guide> + 'a {
        let src = self.parent_page(page);
        let dx = src.map_or(0.0, |q| page.x - q.x);
        src.into_iter().flat_map(|q| q.guides.iter()).map(move |g| {
            let mut g = g.clone();
            if g.orientation == Orientation::Vertical {
                g.position += dx;
            }
            g
        })
    }

    /// Sanitize margins loaded from a legacy page or parent (finite and non-negative).
    fn clean_margins(m: Margins) -> Margins {
        let clean = |v: f64| if v.is_finite() { v.max(0.0) } else { 36.0 };
        Margins { top: clean(m.top), bottom: clean(m.bottom), inside: clean(m.inside), outside: clean(m.outside) }
    }

    /// Pick the source page for legacy document defaults: prefer page 0 if its margins fit the
    /// document dimensions, else A-Parent's first page if its margins fit, else page 0 or A-Parent.
    fn legacy_default_source(&self) -> Option<&Page> {
        let (doc_w, doc_h) = (self.settings.page_width, self.settings.page_height);
        let p0 = self.page(0);
        let a0 = self.parents.first().and_then(|p| p.pages.first());
        if let Some(p) = p0
            && Self::clean_margins(p.margins).fits(doc_w, doc_h)
        {
            return Some(p);
        }
        if let Some(p) = a0
            && Self::clean_margins(p.margins).fits(doc_w, doc_h)
        {
            return Some(p);
        }
        p0.or(a0)
    }

    /// Derive default margins from legacy page/parent values, fitted to the document size.
    fn derived_default_margins(&self) -> Margins {
        let (m, src_w, src_h) = self
            .legacy_default_source()
            .map(|p| (Self::clean_margins(p.margins), p.width, p.height))
            .unwrap_or_else(|| (Margins::uniform(36.0), 0.0, 0.0));
        m.fitted_to(src_w, src_h, self.settings.page_width, self.settings.page_height)
    }

    /// Derive default columns from legacy page/parent values, oriented for right/single pages and
    /// scaled from the source page's margin box width to the document default margin box width.
    fn derived_default_columns(&self, dm: Margins) -> Columns {
        let doc_mw = (self.settings.page_width - dm.inside - dm.outside).max(0.0);
        let mut c = if let Some(p) = self.legacy_default_source() {
            let mut c = Self::right_oriented_columns(p);
            c.scale_positions(p.margin_rect().width(), doc_mw);
            c
        } else {
            Columns::default()
        };
        c.count = c.count.clamp(1, crate::MAX_COLUMNS);
        if !c.gutter.is_finite() || c.gutter < 0.0 {
            c.gutter = Columns::default().gutter;
        }
        c
    }

    /// The document's default margins (set by New Document or Document Setup).
    pub fn default_margins(&self) -> Margins {
        self.settings.margins.unwrap_or_else(|| self.derived_default_margins())
    }

    /// Return `p`'s columns normalized to right/single-page orientation (the convention stored
    /// in `DocSettings.columns`).
    fn right_oriented_columns(p: &Page) -> Columns {
        if p.side == PageSide::Left { p.columns.mirrored(p.margin_rect().width()) } else { p.columns.clone() }
    }

    /// The document's default columns (set by New Document or imported MarginPreference),
    /// stored in right/single-page orientation.
    pub fn default_columns(&self) -> Columns {
        self.settings.columns.clone().unwrap_or_else(|| self.derived_default_columns(self.default_margins()))
    }

    /// Populate document default margins and columns on documents loaded without them (saved
    /// before `DocSettings` stored them), so later parent edits do not rewrite document defaults.
    pub fn init_default_margins(&mut self) {
        match self.settings.margins {
            None => self.settings.margins = Some(self.derived_default_margins()),
            Some(m)
                if [m.top, m.bottom, m.inside, m.outside].iter().all(|v| v.is_finite() && *v >= 0.0)
                    && self.settings.page_width > 1e-6
                    && self.settings.page_height > 1e-6
                    && !m.fits(self.settings.page_width, self.settings.page_height) =>
            {
                let dm = self.derived_default_margins();
                self.settings.margins = Some(dm);
                let doc_mw = (self.settings.page_width - dm.inside - dm.outside).max(0.0);
                if let Some(c) = self.settings.columns.as_mut()
                    && c.valid_positions(doc_mw).is_none()
                {
                    c.positions = None;
                }
            }
            Some(_) => {}
        }
        if self.settings.columns.is_none() {
            let dm = self.default_margins();
            self.settings.columns = Some(self.derived_default_columns(dm));
        }
    }

    /// Give every document page without local margins its parent page's margins and columns.
    pub fn sync_parent_margins(&mut self) {
        for si in 0..self.spreads.len() {
            for pi in 0..self.spreads[si].pages.len() {
                let Some(page) = self.spreads[si].pages.get(pi) else { continue };
                if page.local_margins {
                    continue;
                }
                let Some(src) = self.parent_page(page).filter(|q| !q.same_margins(page)).map(|q| (q.margins, page.columns_from(q))) else {
                    continue;
                };
                if let Some(page) = Arc::make_mut(&mut self.spreads[si]).pages.get_mut(pi) {
                    (page.margins, page.columns) = src;
                }
            }
        }
    }

    /// Ruler guides document page `abs` inherits from its applied parent page (see
    /// [`Document::parent_guides`]).
    pub fn inherited_guides(&self, abs: usize) -> Vec<Guide> {
        self.page(abs).map(|p| self.parent_guides(p).collect()).unwrap_or_default()
    }

    /// Mark document pages whose margins or columns differ from their parent page's as local, so
    /// that a later sync keeps them (documents saved before pages tracked local margins).
    pub fn mark_differing_margins_local(&mut self) {
        for si in 0..self.spreads.len() {
            for pi in 0..self.spreads[si].pages.len() {
                let Some(page) = self.spreads[si].pages.get(pi) else { continue };
                if page.local_margins || self.parent_page(page).is_none_or(|q| q.same_margins(page)) {
                    continue;
                }
                if let Some(page) = Arc::make_mut(&mut self.spreads[si]).pages.get_mut(pi) {
                    page.local_margins = true;
                }
            }
        }
    }

    /// In a document saved by a version whose built-in [Basic Graphics Frame] stroke was 1 pt
    /// [Black] ([`Styles::graphic_frame_stroke_current`] false), changes that stroke to no stroke
    /// when the entire style matches the legacy built-in and no item using the style has that
    /// stroke. Returns whether the stroke changed.
    pub fn drop_legacy_graphic_frame_stroke(&mut self) -> bool {
        if self.styles.graphic_frame_stroke_current {
            return false;
        }
        let legacy = crate::ObjectStyle { name: crate::BASIC_GRAPHICS_FRAME.into(), stroke: Some(crate::Stroke::default()), ..Default::default() };
        let drop = self.styles.object_style(crate::BASIC_GRAPHICS_FRAME) == Some(&legacy)
            && !self.placed_items().iter().any(|it| it.object_style == crate::BASIC_GRAPHICS_FRAME && Some(&it.stroke) == legacy.stroke.as_ref());
        let styles = self.styles_mut();
        styles.graphic_frame_stroke_current = true;
        if drop && let Some(os) = styles.object.iter_mut().find(|os| os.name == crate::BASIC_GRAPHICS_FRAME) {
            os.stroke = Some(crate::Stroke::none());
        }
        drop
    }

    /// Let document pages whose margins and columns match their parent page's follow it again,
    /// after an edit that set every page and parent page alike (Document Setup's margins).
    pub fn unmark_matching_local_margins(&mut self) {
        for si in 0..self.spreads.len() {
            for pi in 0..self.spreads[si].pages.len() {
                let Some(page) = self.spreads[si].pages.get(pi) else { continue };
                if !page.local_margins || !self.parent_page(page).is_some_and(|q| q.same_margins(page)) {
                    continue;
                }
                if let Some(page) = Arc::make_mut(&mut self.spreads[si]).pages.get_mut(pi) {
                    page.local_margins = false;
                }
            }
        }
    }

    /// Parent `pi` and the parents it is based on, base first: `[A, B]` for B based on A.
    /// A dangling id, a repeated parent or [`MAX_PARENT_DEPTH`] ends the walk.
    pub fn parent_chain(&self, pi: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut cur = Some(pi);
        while let Some(i) = cur {
            let Some(ps) = self.parents.get(i) else { break };
            if out.contains(&i) || out.len() >= MAX_PARENT_DEPTH {
                break;
            }
            out.push(i);
            cur = ps.parent.as_ref().and_then(|info| info.based_on).and_then(|b| self.parent_index(b));
        }
        out.reverse();
        out
    }

    /// Parent pages drawn behind page `page` of spread `sr`, back to front, as (parent index,
    /// parent page index). A document page shows its parent and that parent's bases; a parent page
    /// shows the parents its spread is based on. A parent page that hides its own parent's items
    /// (Show Parent Items off) ends the walk: nothing behind it shows through. Whether the page
    /// itself shows parent items is up to the caller ([`Self::shown_parent_items`] checks it).
    pub fn shown_parent_pages(&self, sr: SpreadRef, page: usize) -> Vec<(usize, usize)> {
        let Some(pg) = self.spread(sr).and_then(|sp| sp.pages.get(page)) else { return Vec::new() };
        let chain = match sr {
            SpreadRef::Doc(_) => pg.parent.and_then(|id| self.parent_index(id)).map(|pi| self.parent_chain(pi)).unwrap_or_default(),
            SpreadRef::Parent(pi) => {
                let mut c = self.parent_chain(pi);
                // The spread's own items are not part of what shows behind it.
                if c.last() == Some(&pi) {
                    c.pop();
                }
                c
            }
        };
        // Front to back, so that a parent page hiding its parent's items can end the walk. Each
        // parent page is mapped from the page in front of it (C's right page to B's only page,
        // and that one to A's first), not from the page the walk started on.
        let mut out = Vec::new();
        let (mut side, mut index) = (pg.side, page);
        for i in chain.into_iter().rev() {
            let Some(ps) = self.parents.get(i) else { continue };
            let Some(j) = ps.parent_page_at(side, index) else { continue };
            out.push((i, j));
            let Some(ppg) = ps.pages.get(j) else { continue };
            if !ppg.show_parent_items {
                break;
            }
            (side, index) = (ppg.side, j);
        }
        out.reverse();
        out
    }

    /// The parent items drawn behind page `page` of spread `sr`, back to front: the deepest base
    /// parent's first, each parent's in z-order. They are the items of [`Self::shown_parent_pages`]
    /// on the parent page shown (on a facing parent, the page an item's centre is on), less
    /// [`Self::overridden_parent_items`] (B based on A hides the A items B's page overrides,
    /// wherever B shows). Empty when the page hides parent items.
    /// Drawing, export, hit testing, snapping and overriding all go through this list.
    pub fn shown_parent_items(&self, sr: SpreadRef, page: usize) -> Vec<ShownParentItem<'_>> {
        let Some(pg) = self.spread(sr).and_then(|sp| sp.pages.get(page)) else { return Vec::new() };
        if !pg.show_parent_items {
            return Vec::new();
        }
        let overridden = self.overridden_parent_items(sr, page);
        let mut out = Vec::new();
        for (ppi, ppage) in self.shown_parent_pages(sr, page) {
            let Some(parent) = self.parents.get(ppi) else { continue };
            let Some(ppg) = parent.pages.get(ppage) else { continue };
            let dx = pg.x - ppg.x;
            for it in &parent.items {
                // Parent items belong to the parent page they sit on.
                if parent.pages.len() > 1 && parent.page_at_x(it.bounds().center().x) != Some(ppage) {
                    continue;
                }
                if overridden.contains(&it.id) {
                    continue;
                }
                out.push(ShownParentItem { item: it, dx });
            }
        }
        out
    }

    /// The parent items page `page` of spread `sr` leaves out because they are overridden: the
    /// page's own overrides and those of every parent page in [`Self::shown_parent_pages`]. A
    /// parent page that overrode an item of its base and then deleted the override removed that
    /// item from itself and from every page based on it (#1469). An override always names an item
    /// of a parent further back, so one set covers the chain.
    ///
    /// Everything that works out which parent items a page shows -- drawing, PDF and PPTX export,
    /// hit-testing, snapping, frame edges -- asks this, so they all hide the same items.
    pub fn overridden_parent_items(&self, sr: SpreadRef, page: usize) -> HashSet<ItemId> {
        let Some(pg) = self.spread(sr).and_then(|sp| sp.pages.get(page)) else { return HashSet::new() };
        let behind = self.shown_parent_pages(sr, page).into_iter().filter_map(|(ppi, ppage)| self.parents.get(ppi)?.pages.get(ppage));
        pg.overridden.iter().copied().chain(behind.flat_map(|p| p.overridden.iter().copied())).collect()
    }

    /// Whether basing parent `pi` on `base` would make a `based_on` cycle (or names no parent).
    pub fn parent_base_cycles(&self, pi: usize, base: SpreadId) -> bool {
        let Some(mut cur) = self.parent_index(base) else { return true };
        // Not `parent_chain`: its depth cap would miss a long cycle. Every parent is visited at most once.
        let mut seen = std::collections::HashSet::new();
        loop {
            if cur == pi {
                return true;
            }
            if !seen.insert(cur) || seen.len() > self.parents.len() {
                return false;
            }
            let next = self.parents.get(cur).and_then(|ps| ps.parent.as_ref()).and_then(|info| info.based_on).and_then(|b| self.parent_index(b));
            let Some(n) = next else { return false };
            cur = n;
        }
    }

    /// Clear `based_on` links that name a missing parent or close a cycle (hand-edited or damaged
    /// files). Returns one warning per link cleared.
    pub fn fix_parent_bases(&mut self) -> Vec<String> {
        // One id index and one walk over the `based_on` graph (each parent has at most one base),
        // not an ancestor walk per parent. `parent_index` takes the first of duplicate ids; so does this.
        let mut index = std::collections::HashMap::new();
        for (i, p) in self.parents.iter().enumerate() {
            index.entry(p.id).or_insert(i);
        }
        let n = self.parents.len();
        let base = |i: usize| self.parents.get(i).and_then(|ps| ps.parent.as_ref()).and_then(|info| info.based_on);
        // `clear[pi]`: why the link is cleared. 0 = unvisited, 1 = on the current walk, 2 = done.
        let mut state = vec![0u8; n];
        let mut clear: Vec<Option<&str>> = vec![None; n];
        for start in 0..n {
            let mut path = Vec::new();
            let mut cur = start;
            loop {
                if state[cur] == 2 {
                    break;
                }
                if state[cur] == 1 {
                    // A cycle: breaking its lowest-numbered link is what clearing in order does.
                    let at = path.iter().position(|&x| x == cur).unwrap_or(0);
                    if let Some(&low) = path[at..].iter().min() {
                        clear[low] = Some("makes a cycle");
                    }
                    break;
                }
                state[cur] = 1;
                path.push(cur);
                let Some(b) = base(cur) else { break };
                match index.get(&b) {
                    Some(&next) => cur = next,
                    None => {
                        clear[cur] = Some("names a missing parent");
                        break;
                    }
                }
            }
            for x in path {
                state[x] = 2;
            }
        }
        let mut warnings = Vec::new();
        for (pi, why) in clear.into_iter().enumerate() {
            let Some(why) = why else { continue };
            let label = self.parents.get(pi).and_then(|ps| ps.parent.as_ref()).map(ParentInfo::label).unwrap_or_default();
            if let Some(info) = self.parents.get_mut(pi).map(Arc::make_mut).and_then(|ps| ps.parent.as_mut()) {
                info.based_on = None;
            }
            warnings.push(format!("parent {label}: Based on Parent {why}; it was set to [None]"));
        }
        warnings
    }
}

/// A parent item drawn behind a page (see [`Document::shown_parent_items`]).
#[derive(Clone, Copy, Debug)]
pub struct ShownParentItem<'a> {
    pub item: &'a Item,
    /// x offset from the item's parent spread to the spread showing it.
    pub dx: f64,
}

/// Deepest `based_on` chain followed.
pub const MAX_PARENT_DEPTH: usize = 64;

/// A vertical spread guide of a spread being taken apart by [`Document::repaginate`]: where it was
/// stored (page and guide index), the page it lay over, that page's old x and its own position.
struct GuideOwner {
    stored: PageId,
    index: usize,
    owner: PageId,
    owner_x: f64,
    position: f64,
}

/// Are `a` and `b` the same spreads laid out the same way, spread ids aside? Pages are compared
/// exactly (side, place, margins, guides). Items are compared by order and, within a rounding
/// error, place: repaginating moves each one out of its page and back, which can leave its last
/// digit different without having moved it.
fn same_layout(a: &[Arc<Spread>], b: &[Arc<Spread>]) -> bool {
    let same_item = |x: &Arc<Item>, y: &Arc<Item>| x.id == y.id && x.xf.as_coeffs().iter().zip(y.xf.as_coeffs()).all(|(p, q)| (p - q).abs() <= 1e-6);
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.pages == y.pages
                && x.parent == y.parent
                && x.allow_shuffle == y.allow_shuffle
                && x.items.len() == y.items.len()
                && x.items.iter().zip(y.items.iter()).all(|(p, q)| same_item(p, q))
        })
}

/// Sections after their starts moved (pages deleted or moved), in page order: of sections that now
/// share a start the last is kept, those past the last of `left` pages go, and when the first
/// layout lost its pages the next one begins the document.
fn settle_sections(sections: Vec<Section>, left: usize) -> Vec<Section> {
    let mut kept: Vec<Section> = Vec::with_capacity(sections.len());
    for sec in sections.into_iter().filter(|s| s.start < left) {
        if let Some(last) = kept.last_mut().filter(|l| l.start == sec.start) {
            // A layout's name outlives its first page: it moves onto the section kept.
            let layout = last.layout.take();
            *last = sec;
            if last.layout.is_none() {
                last.layout = layout;
            }
        } else {
            kept.push(sec);
        }
    }
    if let Some(first) = kept.first_mut()
        && first.start != 0
        && first.layout.is_some()
    {
        // The first layout lost its pages: the next one begins the document.
        first.start = 0;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_facing_document_layout() {
        let d = Document::new(&NewDocument { pages: 4, ..Default::default() });
        assert_eq!(d.page_count(), 4);
        // [1] [2 3] [4]
        assert_eq!(d.spreads.iter().map(|s| s.pages.len()).collect::<Vec<_>>(), vec![1, 2, 1]);
        assert_eq!(d.spreads[0].pages[0].side, PageSide::Right);
        assert_eq!(d.spreads[1].pages[0].side, PageSide::Left);
        assert_eq!(d.spreads[1].pages[1].x, 612.0);
        assert_eq!(d.parents.len(), 1);
        assert_eq!(d.parents[0].pages.len(), 2);
        d.check().unwrap();
    }

    /// The earlier built-in 1 pt [Black] stroke of [Basic Graphics Frame] becomes no stroke only in
    /// a document saved before the current built-in value, and only when no item using the style
    /// has that stroke.
    #[test]
    fn legacy_graphic_frame_stroke_is_dropped_only_in_older_documents() {
        use crate::geom::{Rect, shapes};
        use crate::{BASIC_GRAPHICS_FRAME, Shape, Stroke};
        let stroke = |d: &Document| d.styles.object_style(BASIC_GRAPHICS_FRAME).unwrap().stroke.clone();
        let doc = |current: bool| {
            let mut d = Document::new(&NewDocument::default());
            let styles = d.styles_mut();
            styles.graphic_frame_stroke_current = current;
            styles.object.iter_mut().find(|o| o.name == BASIC_GRAPHICS_FRAME).unwrap().stroke = Some(Stroke::default());
            d
        };

        let mut old = doc(false);
        assert!(old.drop_legacy_graphic_frame_stroke());
        assert_eq!((stroke(&old), old.styles.graphic_frame_stroke_current), (Some(Stroke::none()), true));
        assert!(!old.drop_legacy_graphic_frame_stroke(), "once");

        let mut set_now = doc(true);
        assert!(!set_now.drop_legacy_graphic_frame_stroke());
        assert_eq!(stroke(&set_now), Some(Stroke::default()), "a stroke set in the current version stays");

        let mut used = doc(false);
        let id = ItemId(used.alloc());
        let mut it = Item::new(id, used.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        it.object_style = BASIC_GRAPHICS_FRAME.into();
        it.stroke = Stroke::default();
        used.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        assert!(!used.drop_legacy_graphic_frame_stroke());
        assert_eq!((stroke(&used), used.styles.graphic_frame_stroke_current), (Some(Stroke::default()), true), "an item follows the stroke");

        let changes: [fn(&mut crate::ObjectStyle); 8] = [
            |os| os.based_on = Some(crate::NO_OBJECT_STYLE.into()),
            |os| os.fill = Some(crate::Fill::none()),
            |os| os.stroke = Some(Stroke::none()),
            |os| os.paragraph_style = Some(crate::BASIC_PARAGRAPH.into()),
            |os| os.apply_next_style = true,
            |os| os.text_frame = Some(Default::default()),
            |os| os.effects = Some(Default::default()),
            |os| os.corners = Some(Default::default()),
        ];
        for change in changes {
            let mut customized = doc(false);
            let os = customized.styles_mut().object.iter_mut().find(|o| o.name == BASIC_GRAPHICS_FRAME).unwrap();
            change(os);
            let saved = os.clone();
            assert!(!customized.drop_legacy_graphic_frame_stroke(), "{saved:?}");
            assert_eq!(customized.styles.object_style(BASIC_GRAPHICS_FRAME), Some(&saved));
            assert!(customized.styles.graphic_frame_stroke_current);
        }
    }

    fn renumber_from(d: &mut Document, n: u32) {
        d.sections = vec![Section {
            start: 0,
            start_number: Some(n),
            style: Default::default(),
            prefix: String::new(),
            marker: String::new(),
            include_prefix: false,
            layout: None,
        }];
        d.repaginate();
    }

    #[test]
    fn repaginating_keeps_stacking_order_and_moves_guides_with_their_page() {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let lid = d.default_layer();
        let x = d.spreads[1].pages[1].x;
        // The lower item is on the right page, the one over it on the left page.
        let mut add = |left: f64| {
            d.add_text_frame(SpreadRef::Doc(1), designcraft_geom::Rect::new(left, 50.0, left + 200.0, 200.0), lid, "", ParaFormat::default())
                .unwrap()
                .0
        };
        let (under, over) = (add(x - 50.0), add(x - 150.0));
        Arc::make_mut(&mut d.spreads[1]).pages[1].guides.push(Guide {
            orientation: Orientation::Vertical,
            position: x + 50.0,
            spread: false,
            locked: false,
            layer: None,
            liquid: false,
        });
        d.repaginate();
        assert_eq!(d.spreads[1].items.iter().map(|i| i.id).collect::<Vec<_>>(), [under, over]);
        renumber_from(&mut d, 2); // [2 3] [4]: page 3 of the document is alone, at x = 0
        assert_eq!(d.page(2).map(|p| (p.x, p.guides[0].position)), Some((0.0, 50.0)));
    }

    /// A spread guide over the right page of a pair, stored on the left page, goes with the page it
    /// lies over when the pages are regrouped, even when that page lands in another spread.
    #[test]
    fn repaginating_keeps_a_spread_guide_with_the_page_it_lies_over() {
        let guide = |position: f64| Guide { orientation: Orientation::Vertical, position, spread: true, locked: false, layer: None, liquid: false };
        // Pages 1 [2 3] [4 5]: a guide over page 3, stored on page 2.
        let setup = || {
            let mut d = Document::new(&NewDocument { pages: 5, ..Default::default() });
            let over = d.spreads[1].pages[1].x + 100.0;
            Arc::make_mut(&mut d.spreads[1]).pages[0].guides.push(guide(over));
            d
        };
        let offset_on_page = |d: &Document, page: usize| {
            let (si, pi) = d
                .spreads
                .iter()
                .enumerate()
                .find_map(|(si, s)| s.pages.iter().position(|p| p.id == d.page(page).unwrap().id).map(|pi| (si, pi)))
                .unwrap();
            let p = &d.spreads[si].pages[pi];
            let guides: Vec<f64> = d.spreads[si].pages.iter().flat_map(|q| q.guides.iter()).map(|g| g.position - p.x).collect();
            (si, guides)
        };
        assert_eq!(offset_on_page(&setup(), 2).1, [100.0]);
        // Numbering from 2 pairs the pages as [1 2] [3 4] [5]: page 3 leaves page 2's spread.
        let mut d = setup();
        renumber_from(&mut d, 2);
        let (_, guides) = offset_on_page(&d, 2);
        assert_eq!(guides, [100.0]);
        // The pages separated, so the guide is stored on the page it lies over.
        assert_eq!(d.page(2).map(|p| p.guides.len()), Some(1));
        assert_eq!(d.page(1).map(|p| p.guides.len()), Some(0));
        // Inserting a page at the start does not push it onto another page.
        let mut d = setup();
        let moved = d.page(2).unwrap().id;
        d.insert_pages(None, 1, None).unwrap();
        let (_, guides) = offset_on_page(&d, 3);
        assert_eq!(d.page(3).unwrap().id, moved);
        assert_eq!(guides, [100.0]);
    }

    /// A document whose parent spread has no pages passes `check()`; showing the parent behind a
    /// page used to compute index `0 - 1`.
    #[test]
    fn parent_without_pages_is_not_shown() {
        let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
        assert!(d.parent_page_for(0).is_some());
        Arc::make_mut(&mut d.parents[0]).pages.clear();
        d.check().unwrap();
        assert_eq!(d.parent_page_for(0), None);
        assert_eq!(d.parent_page_for(1), None);
    }

    /// Files saved before pages tracked local margins: pages that differ from their parent keep
    /// their margins; the rest follow the parent.
    #[test]
    fn differing_margins_from_older_files_stay_local() {
        let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
        Arc::make_mut(&mut d.spreads[1]).pages[0].margins = Margins::uniform(90.0);
        d.mark_differing_margins_local();
        Arc::make_mut(&mut d.parents[0]).pages.iter_mut().for_each(|p| p.margins = Margins::uniform(12.0));
        d.sync_parent_margins();
        assert_eq!(d.page(0).map(|p| (p.margins.top, p.local_margins)), Some((12.0, false)));
        assert_eq!(d.page(1).map(|p| (p.margins.top, p.local_margins)), Some((90.0, true)));
    }

    /// A single-sided page applying a two-page parent shows the parent's first page.
    #[test]
    fn single_sided_page_shows_first_parent_page() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
        let extra = d.parents[0].pages[0].clone();
        Arc::make_mut(&mut d.parents[0]).pages.push(extra);
        assert_eq!(d.parents[0].pages.len(), 2);
        assert_eq!(d.parent_page_for(0), Some((0, 0)));
        assert_eq!(d.parent_page_for(1), Some((0, 0)));
        Arc::make_mut(&mut d.parents[0]).pages.clear();
        assert_eq!(d.parent_page_for(0), None);
    }

    #[test]
    fn non_facing_one_page_per_spread() {
        let d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..Default::default() });
        assert_eq!(d.spreads.len(), 3);
        assert!(d.spreads.iter().all(|s| s.pages.len() == 1 && s.pages[0].side == PageSide::Single));
    }

    #[test]
    fn insert_and_delete_pages_reshuffle() {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        d.insert_pages(Some(0), 3, d.parents.first().map(|p| p.id)).unwrap();
        assert_eq!(d.page_count(), 4);
        assert_eq!(d.spreads.len(), 3);
        d.delete_pages(&[1, 2]).unwrap();
        assert_eq!(d.page_count(), 2);
        assert_eq!(d.spreads.iter().map(|s| s.pages.len()).collect::<Vec<_>>(), vec![1, 1]);
        assert!(d.delete_pages(&[0, 1]).is_err());
    }

    /// Pages inserted after a page with dragged column guides keep them, as they keep its column
    /// count and gutter; pages that follow a parent take the parent's.
    #[test]
    fn inserted_pages_keep_dragged_columns() {
        let dragged = Columns { count: 2, gutter: 12.0, positions: Some(vec![0.0, 100.0, 130.0, 540.0]) };
        let widths = |p: &Page| p.column_rects().iter().map(|r| r.width()).collect::<Vec<_>>();
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
        let pg = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
        (pg.columns, pg.local_margins) = (dragged.clone(), true);
        d.insert_pages(Some(0), 2, None).unwrap();
        for i in 1..3 {
            let p = d.page(i).unwrap();
            assert_eq!(p.columns, dragged, "page {i}");
            assert_eq!(widths(p), vec![100.0, 410.0], "page {i}");
        }

        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
        Arc::make_mut(&mut d.parents[0]).pages[0].columns = dragged.clone();
        d.sync_parent_margins();
        d.insert_pages(Some(0), 1, d.parents.first().map(|p| p.id)).unwrap();
        assert_eq!(d.page(1).map(widths), Some(vec![100.0, 410.0]));
    }

    /// A right page whose gutter was dragged toward the spine keeps it there when inserting a
    /// page before it makes it a left page: its dragged columns mirror across the margin box.
    #[test]
    fn dragged_columns_mirror_when_a_page_changes_side() {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: true, ..Default::default() });
        let pg = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
        assert_eq!(pg.side, PageSide::Right);
        let w = pg.margin_rect().width();
        (pg.columns, pg.local_margins) = (Columns { count: 2, gutter: 12.0, positions: Some(vec![0.0, 100.0, 112.0, w]) }, true);
        let id = pg.id;
        // How far the gutter's spine-side edge is from the margin on the spine side.
        let from_spine = |p: &Page| {
            let (m, c) = (p.margin_rect(), p.column_rects());
            match p.side {
                PageSide::Left => m.x1 - c[1].x0,
                _ => c[0].x1 - m.x0,
            }
        };
        assert!((from_spine(d.page(0).unwrap()) - 100.0).abs() < 1e-9);

        d.insert_pages(None, 1, None).unwrap();
        let moved = d.page(1).unwrap();
        assert_eq!((moved.id, moved.side), (id, PageSide::Left));
        assert!((from_spine(moved) - 100.0).abs() < 1e-9, "{:?}", moved.column_rects());
        let widths: Vec<f64> = moved.column_rects().iter().map(|r| r.width()).collect();
        assert!((widths[0] - (w - 112.0)).abs() < 1e-9 && (widths[1] - 100.0).abs() < 1e-9, "{widths:?}");
        // The inserted page is a right page like the one it copies: no mirroring.
        assert_eq!(d.page(0).unwrap().columns.positions, Some(vec![0.0, 100.0, 112.0, w]));

        // Moving it back to the right undoes the mirror.
        d.delete_pages(&[0]).unwrap();
        let back = d.page(0).unwrap();
        assert_eq!(back.side, PageSide::Right);
        assert!((from_spine(back) - 100.0).abs() < 1e-9, "{:?}", back.column_rects());
    }

    #[test]
    fn items_travel_with_pages() {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        // Put a frame on page 3 (spread 1, page index 1).
        let lid = d.default_layer();
        let r = designcraft_geom::Rect::new(612.0 + 100.0, 100.0, 612.0 + 200.0, 200.0);
        let (id, _) = d.add_text_frame(crate::SpreadRef::Doc(1), r, lid, "hello", Default::default()).unwrap();
        d.move_page(2, 0).unwrap();
        // The frame's page is now page 1 (spread 0, single right page at x=0).
        let loc = d.find(id).unwrap();
        assert_eq!(loc.spread, crate::SpreadRef::Doc(0));
        let b = d.item(id).unwrap().bounds();
        assert!((b.x0 - 100.0).abs() < 1e-9, "{b:?}");
        d.check().unwrap();
    }

    #[test]
    fn presets_and_parents() {
        let nd = NewDocument::from_preset("A4").unwrap();
        assert!((nd.width - 595.2756).abs() < 1e-3);
        let a0 = NewDocument::from_preset("A0").unwrap();
        assert_eq!((a0.width.round(), a0.height.round()), (2384.0, 3370.0));
        let mut d = Document::new(&nd);
        assert_eq!(d.next_parent_prefix(), "B");
        let b = d.add_parent("B", "Parent", 2, 12.0, Margins::uniform(36.0));
        d.apply_parent(&[0], Some(b)).unwrap();
        assert_eq!(d.parent_page_for(0), Some((1, 1)));
        d.apply_parent(&[0], None).unwrap();
        assert_eq!(d.parent_page_for(0), None);
    }

    /// The Japanese print page sizes: the millimetre dimensions the names give, and the presets
    /// that were here before keep theirs.
    #[test]
    fn japanese_page_presets() {
        for (name, w_mm, h_mm) in [
            ("Bunko (105 × 148 mm)", 105.0, 148.0),
            ("Shinsho (103 × 182 mm)", 103.0, 182.0),
            ("Shiroku (127 × 188 mm)", 127.0, 188.0),
            ("Kiku (152 × 227 mm)", 152.0, 227.0),
            ("AB (210 × 257 mm)", 210.0, 257.0),
            ("Japanese Postcard (100 × 148 mm)", 100.0, 148.0),
            ("Japanese Double Postcard (148 × 200 mm)", 148.0, 200.0),
            ("B6 (JIS 128 × 182 mm)", 128.0, 182.0),
            ("Japanese Business Card (91 × 55 mm)", 91.0, 55.0),
        ] {
            let p = PRESETS.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{name} is a preset"));
            assert_eq!((p.intent, p.units), (Intent::Print, Unit::Millimeters), "{name}");
            // The name promises millimetres; 0.01 mm is the tolerance the presets are held to.
            assert!((p.width - w_mm * MM).abs() < 0.01 * MM, "{name}: width {} pt", p.width);
            assert!((p.height - h_mm * MM).abs() < 0.01 * MM, "{name}: height {} pt", p.height);
            let nd = NewDocument::from_preset(name).unwrap();
            assert_eq!((nd.width, nd.height), (p.width, p.height), "{name}");
            assert_eq!((nd.intent, nd.units), (Intent::Print, Unit::Millimeters), "{name}");
            assert!(nd.facing_pages, "{name} is a print size, so it starts with facing pages");
        }
        // Every preset that was here before is still there, at the size it was.
        for name in [
            "Letter",
            "Legal",
            "Tabloid",
            "Letter - Half",
            "A0",
            "A1",
            "A2",
            "A3",
            "A4",
            "A5",
            "A6",
            "B5",
            "Business Card",
            "Postcard",
            "Web 1920 × 1080",
            "Web 1366 × 768",
            "Web 1024 × 768",
            "Mobile 1080 × 1920",
            "Mobile 390 × 844",
            "Tablet 1024 × 1366",
        ] {
            assert!(NewDocument::from_preset(name).is_some(), "{name} stays a preset");
        }
        let letter = NewDocument::from_preset("Letter").unwrap();
        assert_eq!((letter.width, letter.height), (612.0, 792.0));
        let a4 = NewDocument::from_preset("A4").unwrap();
        assert!((a4.width - 210.0 * MM).abs() < 1e-9 && (a4.height - 297.0 * MM).abs() < 1e-9);
        let b5 = NewDocument::from_preset("B5").unwrap();
        assert!((b5.width - 176.0 * MM).abs() < 1e-9 && (b5.height - 250.0 * MM).abs() < 1e-9);
        let postcard = NewDocument::from_preset("Postcard").unwrap();
        assert_eq!((postcard.width, postcard.height), (432.0, 288.0));
    }

    fn base(d: &mut Document, pi: usize, on: Option<SpreadId>) {
        Arc::make_mut(&mut d.parents[pi]).parent.as_mut().unwrap().based_on = on;
    }

    /// C based on B based on A: pages using C show A, then B, then C; C itself shows A and B.
    #[test]
    fn parent_chain_is_base_first() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
        let a = d.parents[0].id;
        let b = d.add_parent("B", "Parent", 1, 12.0, Margins::uniform(36.0));
        let c = d.add_parent("C", "Parent", 1, 12.0, Margins::uniform(36.0));
        base(&mut d, 1, Some(a));
        base(&mut d, 2, Some(b));
        d.apply_parent(&[1], Some(c)).unwrap();
        assert_eq!(d.parent_chain(2), vec![0, 1, 2]);
        assert_eq!(d.shown_parent_pages(SpreadRef::Doc(1), 0), vec![(0, 0), (1, 0), (2, 0)]);
        assert_eq!(d.shown_parent_pages(SpreadRef::Doc(0), 0), vec![(0, 0)]);
        assert_eq!(d.shown_parent_pages(SpreadRef::Parent(2), 0), vec![(0, 0), (1, 0)]);
        assert!(d.parent_base_cycles(0, c), "A on C closes C → B → A");
        assert!(d.parent_base_cycles(0, a));
        assert!(!d.parent_base_cycles(2, a));
        assert!(d.fix_parent_bases().is_empty());
    }

    /// Facing parents C ← B ← A (C based on B, B on A), one box on each right page. A page using
    /// C shows all three boxes, deepest first. An override on the page or on a parent page in
    /// front of the item hides it, also on a parent spread showing it; a parent page hiding its
    /// parent's items ends the chain; a cycle in `based_on` ends the walk.
    #[test]
    fn nested_parents_show_their_whole_chain() {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let lid = d.default_layer();
        let a = d.parents[0].id;
        let b = d.add_parent("B", "Parent", 1, 0.0, Margins::uniform(36.0));
        let c = d.add_parent("C", "Parent", 1, 0.0, Margins::uniform(36.0));
        base(&mut d, 1, Some(a));
        base(&mut d, 2, Some(b));
        // One box on each parent's right page (x 612–1224), one on A's left page.
        let mut ids = Vec::new();
        for pi in 0..3 {
            let id = ItemId(d.alloc());
            let r = designcraft_geom::Rect::new(700.0, 100.0 + pi as f64 * 50.0, 800.0, 140.0 + pi as f64 * 50.0);
            d.insert_item(SpreadRef::Parent(pi), Item::new(id, lid, crate::Shape::Rectangle, designcraft_geom::shapes::rectangle(r)), None).unwrap();
            ids.push(id);
        }
        let left = ItemId(d.alloc());
        let r = designcraft_geom::Rect::new(100.0, 100.0, 200.0, 140.0);
        d.insert_item(SpreadRef::Parent(0), Item::new(left, lid, crate::Shape::Rectangle, designcraft_geom::shapes::rectangle(r)), None).unwrap();
        // Page 3 is the right page of spread [2 3]; page 1 (a single right page at x 0) uses A.
        d.apply_parent(&[2], Some(c)).unwrap();
        let shown = |d: &Document, sr: SpreadRef, page: usize| -> Vec<ItemId> { d.shown_parent_items(sr, page).iter().map(|s| s.item.id).collect() };
        assert_eq!(d.shown_parent_pages(SpreadRef::Doc(1), 1), vec![(0, 1), (1, 1), (2, 1)]);
        assert_eq!(shown(&d, SpreadRef::Doc(1), 1), ids);
        assert_eq!(shown(&d, SpreadRef::Parent(2), 1), ids[..2]);
        assert_eq!(shown(&d, SpreadRef::Doc(1), 0), vec![left], "the left page shows A's left page");
        let dx: Vec<f64> = d.shown_parent_items(SpreadRef::Doc(0), 0).iter().map(|s| s.dx).collect();
        assert_eq!(dx, vec![-612.0], "page 1 shows A's right page 612 pt to the left");

        // B's right page overrides A's box; the page overrides C's.
        Arc::make_mut(&mut d.parents[1]).pages[1].overridden.push(ids[0]);
        Arc::make_mut(&mut d.spreads[1]).pages[1].overridden.push(ids[2]);
        assert_eq!(shown(&d, SpreadRef::Doc(1), 1), vec![ids[1]]);
        assert_eq!(shown(&d, SpreadRef::Parent(2), 1), vec![ids[1]], "C's spread hides what B overrides");
        assert_eq!(shown(&d, SpreadRef::Doc(0), 0), vec![ids[0]], "A alone is not affected");
        Arc::make_mut(&mut d.parents[1]).pages[1].overridden.clear();
        Arc::make_mut(&mut d.spreads[1]).pages[1].overridden.clear();

        // B's right page hides its parent's items: A's box is gone wherever B shows.
        Arc::make_mut(&mut d.parents[1]).pages[1].show_parent_items = false;
        assert_eq!(d.shown_parent_pages(SpreadRef::Doc(1), 1), vec![(1, 1), (2, 1)]);
        assert_eq!(shown(&d, SpreadRef::Doc(1), 1), ids[1..]);
        assert_eq!(shown(&d, SpreadRef::Parent(2), 1), vec![ids[1]]);
        assert!(shown(&d, SpreadRef::Parent(1), 1).is_empty());
        assert_eq!(shown(&d, SpreadRef::Parent(1), 0), vec![left], "B's left page still shows A's");
        // So does C's: only C's own box is left.
        Arc::make_mut(&mut d.parents[2]).pages[1].show_parent_items = false;
        assert_eq!(d.shown_parent_pages(SpreadRef::Doc(1), 1), vec![(2, 1)]);
        assert_eq!(shown(&d, SpreadRef::Doc(1), 1), vec![ids[2]]);
        // The page hides parent items: nothing.
        Arc::make_mut(&mut d.spreads[1]).pages[1].show_parent_items = false;
        assert!(shown(&d, SpreadRef::Doc(1), 1).is_empty());
        Arc::make_mut(&mut d.spreads[1]).pages[1].show_parent_items = true;
        Arc::make_mut(&mut d.parents[1]).pages[1].show_parent_items = true;
        Arc::make_mut(&mut d.parents[2]).pages[1].show_parent_items = true;

        // A cycle (A based on C, as a damaged file may have it) ends the walk.
        base(&mut d, 0, Some(c));
        assert_eq!(shown(&d, SpreadRef::Doc(1), 1), ids);
    }

    /// Each parent in the chain is mapped from the parent page in front of it: C (two pages) based
    /// on B (one page) based on A (two pages). C's right page shows B's only page, and that one
    /// shows A's first page, not A's right page.
    #[test]
    fn nested_parents_map_each_page_from_the_one_in_front() {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let lid = d.default_layer();
        let a = d.parents[0].id;
        let b = d.add_parent("B", "Parent", 1, 0.0, Margins::uniform(36.0));
        let c = d.add_parent("C", "Parent", 1, 0.0, Margins::uniform(36.0));
        base(&mut d, 1, Some(a));
        base(&mut d, 2, Some(b));
        // B keeps one single-sided page.
        let bs = Arc::make_mut(&mut d.parents[1]);
        bs.pages.truncate(1);
        bs.pages[0].side = PageSide::Single;
        bs.relayout();
        // One box on each of A's pages.
        let mut ids = Vec::new();
        for x in [100.0, 700.0] {
            let id = ItemId(d.alloc());
            let r = designcraft_geom::Rect::new(x, 100.0, x + 100.0, 140.0);
            d.insert_item(SpreadRef::Parent(0), Item::new(id, lid, crate::Shape::Rectangle, designcraft_geom::shapes::rectangle(r)), None).unwrap();
            ids.push(id);
        }
        d.apply_parent(&[2], Some(c)).unwrap();
        assert_eq!(d.shown_parent_pages(SpreadRef::Doc(1), 1), vec![(0, 0), (1, 0), (2, 1)]);
        assert_eq!(d.shown_parent_items(SpreadRef::Doc(1), 1).iter().map(|s| s.item.id).collect::<Vec<_>>(), vec![ids[0]]);
        assert_eq!(d.shown_parent_pages(SpreadRef::Parent(2), 1), vec![(0, 0), (1, 0)]);
        assert_eq!(d.shown_parent_items(SpreadRef::Parent(2), 1).iter().map(|s| s.item.id).collect::<Vec<_>>(), vec![ids[0]]);
    }

    /// A cycle or a dangling base from a file is cleared with a warning; walks stay bounded before that.
    #[test]
    fn fix_parent_bases_breaks_cycles_and_dangling_ids() {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
        let a = d.parents[0].id;
        let b = d.add_parent("B", "Parent", 1, 12.0, Margins::uniform(36.0));
        d.add_parent("C", "Parent", 1, 12.0, Margins::uniform(36.0));
        base(&mut d, 0, Some(b));
        base(&mut d, 1, Some(a));
        base(&mut d, 2, Some(SpreadId(99_999)));
        assert_eq!(d.parent_chain(0), vec![1, 0]);
        assert_eq!(d.parent_chain(2), vec![2]);
        let w = d.fix_parent_bases();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].contains("A-Parent") && w[0].contains("cycle"), "{w:?}");
        assert!(w[1].contains("C-Parent") && w[1].contains("missing"), "{w:?}");
        assert_eq!(d.parents[0].parent.as_ref().unwrap().based_on, None);
        assert_eq!(d.parents[1].parent.as_ref().unwrap().based_on, Some(a));
        assert_eq!(d.parents[2].parent.as_ref().unwrap().based_on, None);
    }

    /// A cycle longer than the drawing depth cap is still found and broken.
    #[test]
    fn fix_parent_bases_breaks_a_long_cycle() {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
        for i in 1..65 {
            d.add_parent(&format!("P{i}"), "Parent", 1, 12.0, Margins::uniform(36.0));
        }
        assert_eq!(d.parents.len(), 65);
        let ids: Vec<SpreadId> = d.parents.iter().map(|p| p.id).collect();
        for i in 0..65 {
            base(&mut d, i, Some(ids[(i + 1) % 65]));
        }
        assert_eq!(d.parent_chain(0).len(), MAX_PARENT_DEPTH);
        let w = d.fix_parent_bases();
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(d.parents[0].parent.as_ref().unwrap().based_on, None);
        assert!((0..65).all(|i| d.parent_base_cycles(i, ids[(i + 1) % 65]) == (i == 0)), "only the cleared link would close it again");
    }

    /// A long acyclic chain is left alone (this was cubic work before); closing it clears one link.
    #[test]
    fn fix_parent_bases_long_chain() {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
        for i in 1..2000 {
            d.add_parent(&format!("P{i}"), "Parent", 1, 12.0, Margins::uniform(36.0));
        }
        let ids: Vec<SpreadId> = d.parents.iter().map(|p| p.id).collect();
        for i in 1..ids.len() {
            base(&mut d, i, Some(ids[i - 1]));
        }
        assert!(d.fix_parent_bases().is_empty());
        base(&mut d, 0, Some(ids[ids.len() - 1]));
        assert_eq!(d.fix_parent_bases().len(), 1);
        assert_eq!(d.parents[0].parent.as_ref().unwrap().based_on, None);
    }

    #[test]
    fn add_parent_with_pages_sets_count_size_and_sides() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: true, ..Default::default() });
        let id = d.add_parent_with_pages("C", "Cover", 3, (500.0, 700.0), Columns::default(), Margins::uniform(36.0));
        let sp = &d.parents[d.parent_index(id).unwrap()];
        assert_eq!(sp.pages.len(), 3);
        assert_eq!(sp.pages.iter().map(|p| p.side).collect::<Vec<_>>(), vec![PageSide::Left, PageSide::Right, PageSide::Right]);
        assert_eq!(
            sp.pages.iter().map(|p| (p.x, p.width, p.height)).collect::<Vec<_>>(),
            vec![(0.0, 500.0, 700.0), (500.0, 500.0, 700.0), (1000.0, 500.0, 700.0)]
        );

        let single = d.add_parent_with_pages("S", "Spine", 1, (40.0, 700.0), Columns::default(), Margins::uniform(12.0));
        let sp = &d.parents[d.parent_index(single).unwrap()];
        assert_eq!(sp.pages.len(), 1);
        assert_eq!(sp.pages[0].side, PageSide::Single);
        assert_eq!((sp.pages[0].width, sp.pages[0].height), (40.0, 700.0));
    }

    #[test]
    fn set_parent_page_count_grows_shrinks_shifts_items_and_detaches_overrides() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: true, right_to_left_binding: true, ..Default::default() });
        let lid = d.default_layer();
        let pid = d.parents[0].id;
        // RTL 2-page parent: pages[0] is Right at x = page_w, pages[1] is Left at x = 0.
        let w = d.settings.page_width;
        assert_eq!(d.parents[0].pages.iter().map(|p| (p.side, p.x)).collect::<Vec<_>>(), vec![(PageSide::Right, w), (PageSide::Left, 0.0)]);

        let keep_id = ItemId(d.alloc());
        let drop_id = ItemId(d.alloc());
        d.insert_item(
            SpreadRef::Parent(0),
            Item::new(
                keep_id,
                lid,
                crate::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(w + 50.0, 40.0, w + 150.0, 120.0)),
            ),
            None,
        )
        .unwrap();
        d.insert_item(
            SpreadRef::Parent(0),
            Item::new(
                drop_id,
                lid,
                crate::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(50.0, 40.0, 150.0, 120.0)),
            ),
            None,
        )
        .unwrap();
        Arc::make_mut(&mut d.parents[0]).pages[0].guides.push(Guide {
            orientation: Orientation::Vertical,
            position: w + 80.0,
            spread: false,
            locked: false,
            layer: None,
            liquid: false,
        });
        // Simulate a local override pointing to drop_id on a document page.
        let ov_id = ItemId(d.alloc());
        let mut ov = Item::new(
            ov_id,
            lid,
            crate::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(50.0, 40.0, 150.0, 120.0)),
        );
        ov.overrides = Some(drop_id);
        d.insert_item(SpreadRef::Doc(0), ov, None).unwrap();
        Arc::make_mut(&mut d.spreads[0]).pages[0].overridden.push(drop_id);

        // Shrink 2 -> 1: pages[1] (Left at x=0) is removed, pages[0] shifts from x=w to x=0 with its item and guide.
        d.set_parent_page_count(pid, 1).unwrap();
        assert_eq!(d.parents[0].pages.len(), 1);
        assert_eq!((d.parents[0].pages[0].side, d.parents[0].pages[0].x), (PageSide::Single, 0.0));
        assert!(d.item(drop_id).is_none());
        assert!((d.item(keep_id).unwrap().bounds().x0 - 50.0).abs() < 1e-6, "surviving item shifts with page");
        assert!((d.parents[0].pages[0].guides[0].position - 80.0).abs() < 1e-6, "vertical guide shifts with page");
        assert!(d.spreads[0].pages[0].overridden.is_empty(), "removed parent item cleared from overridden");
        assert_eq!(d.item(ov_id).unwrap().overrides, None, "local override detached");

        // Grow 1 -> 3: appends pages with matching size and assigns facing sides.
        d.set_parent_page_count(pid, 3).unwrap();
        assert_eq!(d.parents[0].pages.len(), 3);
        assert_eq!(d.parents[0].pages.iter().map(|p| p.side).collect::<Vec<_>>(), vec![PageSide::Right, PageSide::Right, PageSide::Left]);
        assert!(d.set_parent_page_count(pid, 0).is_err());
        assert!(d.set_parent_page_count(pid, MAX_SPREAD_PAGES + 1).is_err());
    }
    /// Going from two pages to three and back keeps each retained page on its side of the others
    /// in a right-to-left facing document, and its items and guides stay at the same place on it.
    #[test]
    fn set_parent_page_count_keeps_right_to_left_order_from_two_to_three_and_back() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: true, right_to_left_binding: true, ..Default::default() });
        let lid = d.default_layer();
        let pid = d.parents[0].id;
        let ids: Vec<PageId> = d.parents[0].pages.iter().map(|p| p.id).collect();
        let w = d.settings.page_width;
        let visual = |d: &Document| {
            let mut v: Vec<(f64, PageId)> = d.parents[0].pages.iter().map(|p| (p.x, p.id)).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
        };
        let before = visual(&d);
        assert_eq!(before, vec![ids[1], ids[0]]);

        let item = ItemId(d.alloc());
        d.insert_item(
            SpreadRef::Parent(0),
            Item::new(
                item,
                lid,
                crate::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(w + 50.0, 40.0, w + 150.0, 120.0)),
            ),
            None,
        )
        .unwrap();
        Arc::make_mut(&mut d.parents[0]).pages[0].guides.push(Guide {
            orientation: Orientation::Vertical,
            position: w + 80.0,
            spread: false,
            locked: false,
            layer: None,
            liquid: false,
        });
        let offsets = |d: &Document| {
            let sp = &d.parents[0];
            let x = sp.pages[0].x;
            (d.item(item).unwrap().bounds().x0 - x, sp.pages[0].guides[0].position - x)
        };
        let start = offsets(&d);

        d.set_parent_page_count(pid, 3).unwrap();
        assert_eq!(d.parents[0].pages.iter().map(|p| p.id).take(2).collect::<Vec<_>>(), ids, "the retained pages stay");
        let grown = visual(&d);
        assert_eq!(&grown[1..], &before[..], "the retained pages keep their order, the new page goes on the left");
        assert_eq!(d.parents[0].pages.iter().map(|p| p.side).collect::<Vec<_>>(), vec![PageSide::Right, PageSide::Right, PageSide::Left]);
        let (a, b) = (offsets(&d), start);
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "item and guide keep their place on the page: {a:?} vs {b:?}");

        d.set_parent_page_count(pid, 2).unwrap();
        assert_eq!(visual(&d), before);
        assert_eq!(d.parents[0].pages.iter().map(|p| p.id).collect::<Vec<_>>(), ids);
        let (a, b) = (offsets(&d), start);
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "back at the start: {a:?} vs {b:?}");
    }

    #[test]
    fn add_parent_with_pages_binds_three_pages_right_to_left() {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: true, right_to_left_binding: true, ..Default::default() });
        let id = d.add_parent_with_pages("C", "Cover", 3, (500.0, 700.0), Columns::default(), Margins::uniform(36.0));
        let sp = &d.parents[d.parent_index(id).unwrap()];
        assert_eq!(
            sp.pages.iter().map(|p| (p.side, p.x)).collect::<Vec<_>>(),
            vec![(PageSide::Right, 1000.0), (PageSide::Right, 500.0), (PageSide::Left, 0.0)]
        );
    }

    #[test]
    fn set_parent_page_count_keeps_items_in_a_gap_between_kept_pages() {
        let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
        let lid = d.default_layer();
        let pid = d.add_parent_with_pages("C", "Gaps", 3, (100.0, 200.0), Columns::default(), Margins::uniform(10.0));
        let index = d.parent_index(pid).unwrap();
        for (k, x) in [0.0, 200.0, 400.0].into_iter().enumerate() {
            let pg = &mut Arc::make_mut(&mut d.parents[index]).pages[k];
            pg.x = x;
        }
        let gap = ItemId(d.alloc());
        let on_last = ItemId(d.alloc());
        for (id, x) in [(gap, 140.0), (on_last, 440.0)] {
            d.insert_item(
                SpreadRef::Parent(index),
                Item::new(
                    id,
                    lid,
                    crate::Shape::Rectangle,
                    designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(x, 20.0, x + 20.0, 60.0)),
                ),
                None,
            )
            .unwrap();
        }
        d.set_parent_page_count(pid, 2).unwrap();
        assert!(d.item(gap).is_some(), "an item between two kept pages stays");
        assert!(d.item(on_last).is_none(), "an item on the dropped page goes");
    }

    #[test]
    fn document_defaults_stay_isolated_from_a_parent_edits_and_validate() {
        let initial_margins = Margins { top: 20.0, bottom: 30.0, inside: 40.0, outside: 50.0 };
        let mut d = Document::new(&NewDocument { pages: 1, columns: 2, gutter: 18.0, margins: initial_margins, ..Default::default() });
        assert_eq!(d.default_margins(), initial_margins);
        assert_eq!(d.default_columns(), Columns { count: 2, gutter: 18.0, positions: None });

        // Modify A-Parent and sync to page 0: document defaults and new [None] pages keep the document's defaults.
        for pg in &mut Arc::make_mut(&mut d.parents[0]).pages {
            pg.margins = Margins::uniform(90.0);
            pg.columns = Columns { count: 4, gutter: 6.0, positions: None };
        }
        d.sync_parent_margins();
        assert_eq!(d.page(0).unwrap().margins, Margins::uniform(90.0));
        assert_eq!(d.default_margins(), initial_margins);
        assert_eq!(d.default_columns(), Columns { count: 2, gutter: 18.0, positions: None });

        d.insert_pages(Some(0), 1, None).unwrap();
        let none_page = d.page(1).unwrap();
        assert_eq!(none_page.parent, None);
        assert_eq!(none_page.margins, initial_margins);
        assert_eq!(none_page.columns, Columns { count: 2, gutter: 18.0, positions: None });

        // Clearing page 0's parent preserves its inherited layout on page 0, while a newly inserted
        // [None] page after it still receives the document's defaults.
        d.apply_parent(&[0], None).unwrap();
        d.insert_pages(Some(0), 1, None).unwrap();
        let after_cleared = d.page(1).unwrap();
        assert_eq!(after_cleared.parent, None);
        assert_eq!(after_cleared.margins, initial_margins);
        assert_eq!(after_cleared.columns, Columns { count: 2, gutter: 18.0, positions: None });

        // Inserting a [None] page after a smaller custom-size page whose own margins fit while
        // document defaults do not keeps the template's usable margin pair instead of collapsing.
        let mut small = Document::new(&NewDocument { pages: 1, width: 500.0, height: 700.0, margins: Margins::uniform(100.0), ..Default::default() });
        for pg in &mut Arc::make_mut(&mut small.parents[0]).pages {
            pg.margins = Margins::uniform(10.0);
        }
        small.sync_parent_margins();
        {
            let pg0 = &mut Arc::make_mut(&mut small.spreads[0]).pages[0];
            pg0.width = 100.0;
            pg0.height = 100.0;
        }
        small.insert_pages(Some(0), 1, None).unwrap();
        let small_none = small.page(1).unwrap();
        assert_eq!(small_none.margins, Margins::uniform(10.0));
        assert!(small_none.margin_rect().width() > 0.0 && small_none.margin_rect().height() > 0.0);

        // Legacy documents without settings.margins/columns capture them once on init_default_margins().
        let mut legacy = Document::new(&NewDocument { pages: 1, margins: Margins::uniform(24.0), columns: 3, gutter: 10.0, ..Default::default() });
        legacy.settings.margins = None;
        legacy.settings.columns = None;
        legacy.init_default_margins();
        for pg in &mut Arc::make_mut(&mut legacy.parents[0]).pages {
            pg.margins = Margins::uniform(80.0);
        }
        legacy.sync_parent_margins();
        assert_eq!(legacy.default_margins(), Margins::uniform(24.0));
        assert_eq!(legacy.default_columns().count, 3);

        // Hostile document defaults fail Document::check().
        let mut bad_margins = d.clone();
        bad_margins.settings.margins = Some(Margins { top: -1.0, bottom: 0.0, inside: 0.0, outside: 0.0 });
        assert!(bad_margins.check().is_err());
        let mut bad_cols = d.clone();
        bad_cols.settings.columns = Some(Columns { count: 0, gutter: 12.0, positions: None });
        assert!(bad_cols.check().is_err());
    }

    #[test]
    fn document_new_applies_sanitized_defaults_to_pages_and_a_parent() {
        let d = Document::new(&NewDocument {
            pages: 1,
            columns: 0,
            gutter: -8.0,
            margins: Margins { top: -5.0, bottom: f64::NAN, inside: -1.0, outside: 24.0 },
            primary_text_frame: true,
            ..Default::default()
        });
        let expected_margins = Margins { top: 0.0, bottom: 36.0, inside: 0.0, outside: 24.0 };
        let expected_columns = Columns { count: 1, gutter: 0.0, positions: None };
        assert_eq!(d.settings.margins, Some(expected_margins));
        assert_eq!(d.settings.columns, Some(expected_columns.clone()));
        assert_eq!(d.parents[0].pages[0].margins, expected_margins);
        assert_eq!(d.parents[0].pages[0].columns, expected_columns);
        assert_eq!(d.page(0).unwrap().margins, expected_margins);
        assert_eq!(d.page(0).unwrap().columns, expected_columns);
        assert!(d.check().is_ok());
    }

    #[test]
    fn legacy_left_first_page_normalizes_default_columns_to_right_orientation() {
        let mut d = Document::new(&NewDocument {
            pages: 1,
            start_page: 2,
            facing_pages: true,
            columns: 2,
            gutter: 12.0,
            margins: Margins::uniform(36.0),
            ..Default::default()
        });
        assert_eq!(d.page(0).unwrap().side, PageSide::Left);
        let mw = d.page(0).unwrap().margin_rect().width();
        let left_positions = vec![0.0, 120.0, 132.0, mw];
        Arc::make_mut(&mut d.spreads[0]).pages[0].columns.positions = Some(left_positions.clone());
        d.settings.columns = None;

        // Right-oriented normalization flips the left-page positions across the margin box.
        let expected_right = Columns { count: 2, gutter: 12.0, positions: Some(left_positions) }.mirrored(mw);
        assert_eq!(d.default_columns(), expected_right);

        d.init_default_margins();
        assert_eq!(d.settings.columns, Some(expected_right.clone()));

        // Inserting a [None] page after page 0 places it on the Right side with right-oriented positions.
        d.insert_pages(Some(0), 1, None).unwrap();
        let right_page = d.page(1).unwrap();
        assert_eq!(right_page.side, PageSide::Right);
        assert_eq!(right_page.columns, expected_right);
    }

    #[test]
    fn insert_pages_preserves_local_flag_across_repeated_insertions_and_applies_empty_doc_positions() {
        let mut d = Document::new(&NewDocument { pages: 1, margins: Margins::uniform(36.0), columns: 1, ..Default::default() });
        {
            let pg0 = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
            pg0.margins = Margins::uniform(60.0);
            pg0.columns = Columns { count: 3, gutter: 10.0, positions: None };
            pg0.local_margins = true;
        }
        d.insert_pages(Some(0), 1, None).unwrap();
        d.insert_pages(Some(1), 1, None).unwrap();
        for idx in [1, 2] {
            let pg = d.page(idx).unwrap();
            assert!(pg.local_margins, "page {idx} should preserve local_margins");
            assert_eq!(pg.margins, Margins::uniform(60.0));
            assert_eq!(pg.columns.count, 3);
        }

        // Inserting into a document with no pages still applies valid custom default positions.
        let mut empty = Document::new(&NewDocument {
            pages: 1,
            width: 500.0,
            margins: Margins::uniform(50.0),
            columns: 2,
            gutter: 12.0,
            facing_pages: false,
            ..Default::default()
        });
        let custom_pos = vec![0.0, 100.0, 112.0, 400.0];
        if let Some(c) = empty.settings.columns.as_mut() {
            c.positions = Some(custom_pos.clone());
        }
        empty.spreads.clear();
        empty.insert_pages(None, 1, None).unwrap();
        assert_eq!(empty.page(0).unwrap().columns.positions.as_deref(), Some(custom_pos.as_slice()));
    }

    #[test]
    fn legacy_oversized_first_page_margins_reconcile_to_document_size() {
        // Subcase A: wide page 0 with local margins exceeding document width falls back to A-Parent's fitting margins.
        let mut with_parent = Document::new(&NewDocument {
            pages: 1,
            width: 612.0,
            height: 792.0,
            margins: Margins::uniform(36.0),
            facing_pages: false,
            ..Default::default()
        });
        {
            let pg0 = &mut Arc::make_mut(&mut with_parent.spreads[0]).pages[0];
            pg0.width = 1200.0;
            pg0.margins = Margins { top: 36.0, bottom: 36.0, inside: 350.0, outside: 350.0 };
            pg0.local_margins = true;
        }
        with_parent.settings.margins = None;
        with_parent.settings.columns = None;
        with_parent.init_default_margins();
        assert_eq!(with_parent.default_margins(), Margins::uniform(36.0));
        assert!(with_parent.check().is_ok());

        // Subcase B: without a fitting parent, page 0's oversized margins scale to fit and keep proportional column positions.
        let mut no_parent = Document::new(&NewDocument {
            pages: 1,
            width: 612.0,
            height: 792.0,
            margins: Margins::uniform(36.0),
            columns: 2,
            gutter: 12.0,
            facing_pages: false,
            ..Default::default()
        });
        {
            let pg0 = &mut Arc::make_mut(&mut no_parent.spreads[0]).pages[0];
            pg0.width = 1200.0;
            pg0.margins = Margins { top: 36.0, bottom: 36.0, inside: 350.0, outside: 350.0 };
            pg0.columns.positions = Some(vec![0.0, 125.0, 137.0, 500.0]);
        }
        no_parent.parents.clear();
        no_parent.settings.margins = None;
        no_parent.settings.columns = None;
        no_parent.init_default_margins();
        let dm = no_parent.default_margins();
        assert!(dm.fits(612.0, 792.0), "fitted defaults must fit document size: {dm:?}");
        assert!(dm.inside + dm.outside < 612.0);
        let doc_mw = 612.0 - dm.inside - dm.outside;
        let pos = no_parent.default_columns().valid_positions(doc_mw).expect("valid scaled default positions").to_vec();
        let expected_guide = 125.0 / 500.0 * doc_mw;
        assert!((pos[1] - expected_guide).abs() < 1e-6, "got {pos:?}, expected guide at {expected_guide}");
    }

    #[test]
    fn legacy_different_width_first_page_normalizes_default_column_positions() {
        let mut d = Document::new(&NewDocument {
            pages: 1,
            width: 612.0,
            height: 792.0,
            margins: Margins::uniform(50.0),
            columns: 2,
            gutter: 12.0,
            facing_pages: false,
            ..Default::default()
        });
        {
            let pg0 = &mut Arc::make_mut(&mut d.spreads[0]).pages[0];
            pg0.width = 500.0;
            pg0.columns.positions = Some(vec![0.0, 100.0, 112.0, 400.0]);
        }
        d.settings.margins = None;
        d.settings.columns = None;

        let expected = [0.0, 128.0, 143.36, 512.0];
        let check_positions = |cols: &Columns| {
            let pos = cols.valid_positions(512.0).expect("valid positions for 512pt doc margin width");
            assert_eq!(pos.len(), expected.len());
            for (got, want) in pos.iter().zip(expected) {
                assert!((got - want).abs() < 1e-6, "got {pos:?}, want {expected:?}");
            }
        };

        check_positions(&d.default_columns());
        d.init_default_margins();
        check_positions(&d.default_columns());

        // Invalid positions on page 0 clear to None instead of being rescaled as valid guides.
        let mut invalid = Document::new(&NewDocument {
            pages: 1,
            width: 612.0,
            height: 792.0,
            margins: Margins::uniform(50.0),
            columns: 2,
            gutter: 12.0,
            facing_pages: false,
            ..Default::default()
        });
        {
            let pg0 = &mut Arc::make_mut(&mut invalid.spreads[0]).pages[0];
            pg0.width = 500.0;
            pg0.columns.positions = Some(vec![0.0, 100.0, 112.0, 999.0]);
        }
        invalid.settings.margins = None;
        invalid.settings.columns = None;
        invalid.init_default_margins();
        assert_eq!(invalid.default_columns().positions, None);
    }

    #[test]
    fn persisted_oversized_default_margins_reconcile_on_init_while_negative_still_fails_check() {
        let mut d = Document::new(&NewDocument {
            pages: 1,
            width: 612.0,
            height: 792.0,
            margins: Margins::uniform(36.0),
            facing_pages: false,
            ..Default::default()
        });
        d.settings.margins = Some(Margins { top: 36.0, bottom: 36.0, inside: 400.0, outside: 400.0 });
        d.init_default_margins();
        assert_eq!(d.default_margins(), Margins::uniform(36.0));
        assert!(d.check().is_ok());

        let mut negative = Document::new(&NewDocument {
            pages: 1,
            width: 612.0,
            height: 792.0,
            margins: Margins::uniform(36.0),
            facing_pages: false,
            ..Default::default()
        });
        negative.settings.margins = Some(Margins { top: -1.0, bottom: 36.0, inside: 36.0, outside: 36.0 });
        negative.init_default_margins();
        assert!(negative.check().is_err());
    }
}
