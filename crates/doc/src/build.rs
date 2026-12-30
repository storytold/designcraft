//! Creating documents (File → New → Document), presets, and page/spread structure edits
//! (insert/delete/move pages, repagination into spreads, parents).

use std::collections::{BTreeMap, HashMap};
use std::{collections::HashSet, sync::Arc};

use designcraft_geom::{Affine, Unit, units};
use serde::{Deserialize, Serialize};

use crate::ids::{ItemId, LayerId, PageId, SpreadId};
use crate::item::Item;
use crate::page::{Columns, Guide, Margins, Orientation, Page, PageSide, ParentInfo, Section, Spread};
use crate::page_moves::set_side;
use crate::styles::Styles;
use crate::{DataMerge, DocError, DocSettings, Document, Intent, LAYER_COLORS, Layer, PageOwners, ParaFormat, Result, SpreadRef};

/// Maximum number of pages in a spread, of the document or a parent.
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

/// Take the objects off `sp` into `out`, each with its page and placed relative to it.
pub(crate) fn lift_items(sp: &mut Spread, owners: &PageOwners, out: &mut Vec<(PageId, Arc<Item>)>) {
    for mut it in std::mem::take(&mut sp.items) {
        let Some((id, x)) = owners.page_on(sp, &it).and_then(|i| sp.pages.get(i)).map(|p| (p.id, p.x)) else { continue };
        let m = Arc::make_mut(&mut it);
        m.xf = Affine::translate((-x, 0.0)) * m.xf;
        out.push((id, it));
    }
}

impl Document {
    /// Build a new document.
    pub fn new(nd: &NewDocument) -> Document {
        let settings = DocSettings {
            intent: nd.intent,
            page_width: nd.width,
            page_height: nd.height,
            facing_pages: nd.facing_pages,
            right_to_left_binding: nd.right_to_left_binding,
            primary_text_frame: nd.primary_text_frame,
            bleed: nd.bleed,
            slug: nd.slug,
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
        let parent_id = d.add_parent("A", "Parent", nd.columns, nd.gutter, nd.margins);
        // Document pages.
        let pages: Vec<Page> = (0..nd.pages.max(1)).map(|_| d.make_page(Some(parent_id), nd.columns, nd.gutter, nd.margins)).collect();
        d.spreads = vec![Arc::new(Spread {
            id: SpreadId(d.alloc()),
            pages,
            items: crate::ItemList::new(),
            parent: None,
            allow_shuffle: true,
            hidden: false,
        })];
        d.repaginate();
        if nd.primary_text_frame {
            d.add_primary_frames(nd.columns, nd.gutter);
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
            color_label: None,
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
            parent: Some(ParentInfo { prefix: prefix.into(), name: name.into(), based_on: None, color_label: None }),
            allow_shuffle: true,
            hidden: false,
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
                    if sp.page_at_x(item.bounds().center().x).is_some_and(|k| k >= count) {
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
            let item_pages: Vec<Option<usize>> = sp.items.iter().map(|it| sp.page_at_x(it.bounds().center().x)).collect();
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
    /// a left page moves it to the right and the pages after it follow. Pages of hidden spreads stay
    /// hidden, so they never share a spread with visible ones.
    pub fn repaginate(&mut self) {
        self.repaginate_owned(&self.page_owners());
    }

    /// [`Self::repaginate`] as a step of a command that recorded the objects' pages before it
    /// changed any: `owners` says which page each goes with.
    pub fn repaginate_owned(&mut self, owners: &PageOwners) {
        self.repaginate_spreads(owners, None, Vec::new());
    }

    // An insertion can temporarily put a pasteboard guide over a new page. For that
    // spread use the owners recorded before the splice, even if its pages separate.
    pub(crate) fn repaginate_spreads(&mut self, owners: &PageOwners, recorded: Option<SpreadId>, mut guide_owners: Vec<GuideOwner>) {
        let odd: Vec<bool> = self.page_numbers(self.page_count()).into_iter().map(|n| n % 2 == 1).collect();
        // A layout starts a spread of its own.
        let layout_starts: HashSet<usize> = self.sections.iter().filter(|s| s.layout.is_some() && s.start > 0).map(|s| s.start).collect();
        let mut breaks: Vec<bool> = Vec::new();
        // Collect pages with their items (items in page-relative coordinates) and their numbers' parity.
        let mut pages: Vec<(Page, Vec<(usize, Arc<Item>)>)> = Vec::new();
        // Items keep their stacking order, whichever page of the rebuilt spread they are on.
        let mut order = 0;
        let mut parity: Vec<bool> = Vec::new();
        let mut hidden: Vec<bool> = Vec::new();
        let mut kept: Vec<(usize, Arc<Spread>)> = Vec::new();
        // Whether each shuffled page was a left page, to mirror its dragged columns if it moves.
        let mut was_left: BTreeMap<PageId, bool> = BTreeMap::new();
        let mut abs = 0;
        let facing = self.settings.facing_pages;
        for mut sp in self.spreads.drain(..) {
            if !sp.allow_shuffle {
                // A standalone page keeps its side. One without a side (from a spread made without
                // facing pages) takes it from its page number.
                if facing && matches!(sp.pages.as_slice(), [p] if p.side == PageSide::Single) {
                    let right = odd.get(abs).copied().unwrap_or(abs % 2 == 0) != self.settings.right_to_left_binding;
                    if let Some(p) = Arc::make_mut(&mut sp).pages.first_mut() {
                        set_side(p, if right { PageSide::Right } else { PageSide::Left });
                    }
                }
                abs += sp.pages.len();
                kept.push((pages.len(), sp));
                continue;
            }
            for p in &sp.pages {
                parity.push(odd.get(abs).copied().unwrap_or(abs % 2 == 0));
                hidden.push(sp.hidden);
                breaks.push(layout_starts.contains(&abs));
                was_left.insert(p.id, p.side == PageSide::Left);
                abs += 1;
            }
            if recorded != Some(sp.id) {
                record_guides(&sp, &mut guide_owners);
            }
            let mut sp = Arc::unwrap_or_clone(sp);
            let mut per: Vec<Vec<(usize, Arc<Item>)>> = vec![Vec::new(); sp.pages.len()];
            for it in std::mem::take(&mut sp.items) {
                let pi = owners.page_on(&sp, &it).unwrap_or(0);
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
        // Whether the pages of `cur` are hidden.
        let mut cur_hidden = false;
        let flush = |cur: &mut Vec<(Page, Vec<(usize, Arc<Item>)>)>, spreads: &mut Vec<Spread>, id: SpreadId, hidden: bool| {
            if cur.is_empty() {
                return;
            }
            let mut sp = Spread { id, pages: vec![], items: crate::ItemList::new(), parent: None, allow_shuffle: true, hidden };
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
            let page_hidden = hidden.get(i).copied().unwrap_or(false);
            if facing && (boundaries.contains(&i) || page_hidden != cur_hidden) && !cur.is_empty() {
                let id = SpreadId(self.alloc());
                flush(&mut cur, &mut spreads, id, cur_hidden);
            }
            cur_hidden = page_hidden;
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
                let forced = breaks.get(i).copied().unwrap_or(false);
                if (p.side == starts || after_ending || forced) && !cur.is_empty() {
                    let id = SpreadId(self.alloc());
                    flush(&mut cur, &mut spreads, id, cur_hidden);
                }
                cur.push((p, items));
                if cur.len() == 2 || i + 1 == total {
                    let id = SpreadId(self.alloc());
                    flush(&mut cur, &mut spreads, id, cur_hidden);
                }
            } else {
                cur.push((p, items));
                let id = SpreadId(self.alloc());
                flush(&mut cur, &mut spreads, id, cur_hidden);
            }
        }
        if !guide_owners.is_empty() {
            restore_guides(&mut spreads.iter_mut().collect::<Vec<_>>(), &guide_owners);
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
    ///
    /// Between two pages of a spread they go into that spread (after it, when it doesn't shuffle
    /// and would pass [`MAX_SPREAD_PAGES`]). Between two spreads they get spreads of their own next
    /// to one that doesn't shuffle or is hidden, or when the document's pages don't shuffle;
    /// otherwise they shuffle with the pages around them. So they need not start right after
    /// `after`: find them by the ids returned ([`Self::page_positions`]), which follow one another.
    pub fn insert_pages(&mut self, after: Option<usize>, count: usize, parent: Option<SpreadId>) -> Result<Vec<PageId>> {
        self.insert_pages_owned(&self.page_owners(), after, count, parent)
    }

    /// [`Self::insert_pages`] as a step of a command, with the objects' pages before it.
    pub fn insert_pages_owned(&mut self, owners: &PageOwners, after: Option<usize>, count: usize, parent: Option<SpreadId>) -> Result<Vec<PageId>> {
        if count == 0 {
            return Ok(vec![]);
        }
        let mut at = after.map_or(0, |a| a.saturating_add(1).min(self.page_count()));
        if let Some((si, pi)) = self.page_loc(at)
            && pi > 0
            && let Some(sp) = self.spreads.get(si)
            && !sp.allow_shuffle
            && sp.pages.len().saturating_add(count) > MAX_SPREAD_PAGES
        {
            at = at.saturating_sub(pi).saturating_add(sp.pages.len());
        }
        let loc = self.page_loc(at);
        let pages = self.make_inserted_pages(at, count, parent);
        let ids = pages.iter().map(|p| p.id).collect();
        let flows = |si: usize| self.settings.shuffle_pages && self.spreads.get(si).is_some_and(|sp| sp.allow_shuffle && !sp.hidden);
        match loc {
            Some((si, pi)) if pi > 0 || flows(si) => self.put_pages(owners, si, pi, pages),
            Some((si, _)) => self.put_spreads(owners, si, pages),
            None => self.put_spreads(owners, self.spreads.len(), pages),
        }
        Ok(ids)
    }

    /// `count` new pages for position `at`, like the page before it, and the sections after it
    /// moved along. The caller puts them there.
    pub(crate) fn make_inserted_pages(&mut self, at: usize, count: usize, parent: Option<SpreadId>) -> Vec<Page> {
        let n = self.page_count();
        // Sections (and the layouts they start) stay with their first page: the ones after the
        // insertion point move along. Pages inserted after a layout's last page join that layout.
        for sec in &mut self.sections {
            if sec.start >= at && sec.start > 0 {
                sec.start = sec.start.saturating_add(count);
            }
        }
        let template = self.page(at.saturating_sub(1).min(n.saturating_sub(1))).cloned();
        let (cols, gutter, margins) =
            template.as_ref().map(|t| (t.columns.count, t.columns.gutter, t.margins)).unwrap_or((1, 12.0, Margins::uniform(36.0)));
        (0..count)
            .map(|_| {
                let mut p = self.make_page(parent, cols, gutter, margins);
                if let Some(t) = &template {
                    p.width = t.width;
                    p.height = t.height;
                    // Dragged column guides too: the same width and margins keep them valid.
                    // They are taken as for this single page; they are mirrored if the page lands
                    // on a left page.
                    p.columns.positions = p.columns_from(t).positions;
                }
                p
            })
            .collect()
    }

    /// Whether absolute page `abs` holds page items: the ones Delete Pages removes with it
    /// ([`Spread::page_at_x`] of its centre).
    pub fn page_has_items(&self, abs: usize) -> bool {
        let Some((si, pi)) = self.page_loc(abs) else { return false };
        let Some(sp) = self.spreads.get(si) else { return false };
        sp.items.iter().any(|it| sp.page_at_x(it.bounds().center().x) == Some(pi))
    }

    /// Split spread `si` into one spread per page. Each page keeps its side (so its inside and
    /// outside margins still mirror), its objects and its ruler guides, and each new spread stops
    /// shuffling, so adding or moving other pages leaves them alone. The pages of a hidden spread
    /// stay hidden. Returns the index of the first new spread. Objects that are off every page go
    /// with the nearest one.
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
        let hidden = sp.hidden;
        // A spread's transition and view rotation are stored on its first page only: every page
        // keeps them, as the one of a spread of its own.
        let (transition, view_rotation) = (sp.pages[0].transition, sp.pages[0].view_rotation);
        for page in &mut sp.pages {
            page.transition = transition;
            page.view_rotation = view_rotation;
        }
        let mut per: Vec<Vec<Arc<Item>>> = vec![Vec::new(); sp.pages.len()];
        for it in std::mem::take(&mut sp.items) {
            let pi = sp.page_at_x(it.bounds().center().x).unwrap_or(0);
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
            singles.push(Arc::new(Spread { id, pages: vec![page], items: items.into(), parent: None, allow_shuffle: false, hidden }));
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
    /// Page-scoped operations such as snapping and overriding use this list.
    pub fn shown_parent_items(&self, sr: SpreadRef, page: usize) -> Vec<ShownParentItem<'_>> {
        let mut out = Vec::new();
        self.visit_shown_parent_items(sr, page, |_, _, shown| out.push(shown));
        out
    }

    /// Parent artwork drawn behind a whole spread, with its destination page index.
    /// Pages sharing an aligned parent placement keep the whole chain in stacking order:
    /// bases below derived parents, and source order within each placement. The owning
    /// page still determines artwork placement, overrides and text.
    pub fn shown_parent_artwork(&self, sr: SpreadRef) -> Vec<(usize, ShownParentItem<'_>)> {
        let Some(spread) = self.spread(sr) else { return Vec::new() };
        if spread.pages.len() <= 1 {
            return self.shown_parent_items(sr, 0).into_iter().map(|shown| (0, shown)).collect();
        }
        let placement_key = |parent: usize, dx: f64| (parent, if dx == 0.0 { 0 } else { dx.to_bits() });
        let root = |page: usize, linked: &[usize]| {
            let mut r = page;
            while linked[r] != r {
                r = linked[r];
            }
            r
        };
        // A common placement links the destination pages and their visible inheritance chains.
        // Use the placement itself, not whether it happens to have items on both pages.
        let mut linked: Vec<_> = (0..spread.pages.len()).collect();
        let mut first_page = HashMap::new();
        for (page, pg) in spread.pages.iter().enumerate().filter(|(_, pg)| pg.show_parent_items) {
            for (parent, source_page) in self.shown_parent_pages(sr, page) {
                let dx = pg.x - self.parents[parent].pages[source_page].x;
                let other = *first_page.entry(placement_key(parent, dx)).or_insert(page);
                let a = root(page, &linked);
                let b = root(other, &linked);
                linked[a] = b;
            }
        }
        let mut first_slot = HashMap::new();
        let mut groups = HashMap::<usize, Vec<usize>>::new();
        let mut artwork = Vec::new();
        for page in 0..spread.pages.len() {
            let group = root(page, &linked);
            self.visit_shown_parent_items(sr, page, |parent, order, shown| {
                let slot = artwork.len();
                let placement = *first_slot.entry(placement_key(parent, shown.dx)).or_insert(slot);
                groups.entry(group).or_default().push(slot);
                artwork.push(((parent, placement, order), page, shown));
            });
        }
        // Keep independent groups in their original slots. Within a linked group, each
        // placement emits its items in source order, and a base placement must finish before
        // its derived placements start. Among available items, prefer their original slots;
        // unrelated branches must not be reordered just because their depths differ.
        for slots in groups.values() {
            let mut placements: Vec<Vec<usize>> = Vec::new();
            let mut by_placement = HashMap::new();
            let mut by_parent = HashMap::<usize, Vec<usize>>::new();
            for &slot in slots {
                let (parent, placement, _) = artwork[slot].0;
                let node = *by_placement.entry(placement).or_insert_with(|| {
                    let node = placements.len();
                    placements.push(Vec::new());
                    by_parent.entry(parent).or_default().push(node);
                    node
                });
                placements[node].push(slot);
            }
            let mut pending = vec![0; placements.len()];
            let mut dependents = vec![Vec::new(); placements.len()];
            for (node, items) in placements.iter_mut().enumerate() {
                items.sort_by_key(|&slot| artwork[slot].0.2);
                let parent = artwork[items[0]].0.0;
                for base in self.parent_chain(parent).into_iter().filter(|&base| base != parent) {
                    for &before in by_parent.get(&base).into_iter().flatten() {
                        pending[node] += 1;
                        dependents[before].push(node);
                    }
                }
            }
            // The heap compares original slots, not depth. A following item becomes ready
            // only after the preceding source item has been emitted.
            let mut ready = std::collections::BinaryHeap::new();
            let mut next = vec![0; placements.len()];
            for (node, items) in placements.iter().enumerate() {
                if pending[node] == 0 {
                    ready.push(std::cmp::Reverse((items[0], node)));
                }
            }
            let mut ordered = Vec::with_capacity(slots.len());
            while let Some(std::cmp::Reverse((slot, node))) = ready.pop() {
                ordered.push(artwork[slot]);
                next[node] += 1;
                if let Some(&slot) = placements[node].get(next[node]) {
                    ready.push(std::cmp::Reverse((slot, node)));
                } else {
                    for &after in &dependents[node] {
                        pending[after] -= 1;
                        if pending[after] == 0 {
                            ready.push(std::cmp::Reverse((placements[after][0], after)));
                        }
                    }
                }
            }
            // A damaged parent cycle need not have a valid topological order. Keep the
            // original artwork rather than dropping any items in that case.
            if ordered.len() == slots.len() {
                for (&slot, entry) in slots.iter().zip(ordered) {
                    artwork[slot] = entry;
                }
            }
        }
        artwork.into_iter().map(|(_, page, shown)| (page, shown)).collect()
    }

    fn visit_shown_parent_items<'a>(&'a self, sr: SpreadRef, page: usize, mut visit: impl FnMut(usize, usize, ShownParentItem<'a>)) {
        let Some(pg) = self.spread(sr).and_then(|sp| sp.pages.get(page)) else { return };
        if !pg.show_parent_items {
            return;
        }
        let overridden = self.overridden_parent_items(sr, page);
        for (ppi, ppage) in self.shown_parent_pages(sr, page) {
            let Some(parent) = self.parents.get(ppi) else { continue };
            let Some(ppg) = parent.pages.get(ppage) else { continue };
            let dx = pg.x - ppg.x;
            for (order, it) in parent.items.iter().enumerate() {
                // Parent items belong to the parent page they sit on.
                if parent.pages.len() > 1 && parent.page_at_x(it.bounds().center().x) != Some(ppage) {
                    continue;
                }
                if overridden.contains(&it.id) {
                    continue;
                }
                visit(ppi, order, ShownParentItem { item: it, dx });
            }
        }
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

/// A vertical spread guide of a spread being taken apart: where it was
/// stored (page and guide index), the page it lay over, that page's old x and its own position.
pub(crate) struct GuideOwner {
    stored: PageId,
    index: usize,
    owner: PageId,
    owner_x: f64,
    position: f64,
}

pub(crate) fn record_guides(sp: &Spread, guide_owners: &mut Vec<GuideOwner>) {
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
}

pub(crate) fn restore_guides(spreads: &mut [&mut Spread], guide_owners: &[GuideOwner]) {
    // `relayout` saw pages from different old spreads, so it cannot tell which page a spread
    // guide lay over: put each at its owner's shift (its position unchanged when the owner
    // did not move), and onto the owner's page when the two ended in different spreads.
    let places: HashMap<PageId, (usize, usize)> =
        spreads.iter().enumerate().flat_map(|(si, sp)| sp.pages.iter().enumerate().map(move |(pi, p)| (p.id, (si, pi)))).collect();
    let mut moved: Vec<((usize, usize), usize, (usize, usize))> = Vec::new();
    for go in guide_owners {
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
                && x.hidden == y.hidden
                && x.items.len() == y.items.len()
                && x.items.iter().zip(y.items.iter()).all(|(p, q)| same_item(p, q))
        })
}

/// Sections after their starts moved (pages deleted or moved), in page order: of sections that now
/// share a start the last is kept, those past the last of `left` pages go, and when the first
/// layout lost its pages the next one begins the document.
pub(crate) fn settle_sections(sections: Vec<Section>, left: usize) -> Vec<Section> {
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
    fn moving_a_page_out_of_a_kept_spread_carries_the_guide_over_it() {
        let mut d = Document::new(&NewDocument { pages: 5, facing_pages: false, ..Default::default() });
        d.page_to_spread(2, 1).unwrap();
        d.page_to_spread(3, 1).unwrap();
        // Store the guide on the first page of the spread, over its middle page.
        let sp = Arc::make_mut(&mut d.spreads[1]);
        let position = sp.pages[1].x + 100.0;
        sp.pages[0].guides.push(Guide { orientation: Orientation::Vertical, position, spread: true, locked: false, layer: None, liquid: false });

        // With shuffling enabled, repagination separates the pages before the same move.
        let mut shuffled = d.clone();
        Arc::make_mut(&mut shuffled.spreads[1]).allow_shuffle = true;
        shuffled.repaginate();
        shuffled.move_page(2, 4).unwrap();
        d.move_page(2, 4).unwrap();
        let expected = shuffled.page(4).unwrap();
        assert_eq!(expected.guides.len(), 1);
        assert_eq!(d.page(4).unwrap().guides, expected.guides);
        assert!(d.page(1).unwrap().guides.is_empty());
    }

    #[test]
    fn move_page_keeps_a_split_page_alone_with_its_side() {
        let mut d = Document::new(&NewDocument { pages: 5, facing_pages: true, ..Default::default() });
        d.split_spread(1).unwrap();
        let split = Arc::clone(&d.spreads[2]);
        d.move_page(2, 3).unwrap();
        let (si, _) = d.page_loc(3).unwrap();
        let moved = &d.spreads[si];
        assert!(!moved.allow_shuffle);
        assert_eq!(moved.pages.len(), 1);
        assert_eq!(moved.id, split.id);
        assert_eq!((moved.pages[0].id, moved.pages[0].side), (split.pages[0].id, split.pages[0].side));
    }

    #[test]
    fn move_page_stacks_joined_items_in_original_spread_order() {
        let mut d = Document::new(&NewDocument { pages: 4, facing_pages: true, ..Default::default() });
        Arc::make_mut(&mut d.spreads[1]).allow_shuffle = false;
        let layer = d.default_layer();
        let mut ids = Vec::new();
        for si in [1, 2] {
            let p = &d.spreads[si].pages[0];
            let rect = designcraft_geom::Rect::new(p.x + 10.0, 10.0, p.x + p.width + 20.0, 100.0);
            let (id, _) = d.add_text_frame(crate::SpreadRef::Doc(si), rect, layer, "t", Default::default()).unwrap();
            ids.push(id);
        }
        d.pages_to_spread(&[3], 1, Some(1)).unwrap();
        assert_eq!(d.spreads[1].items.iter().map(|it| it.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn move_page_leaves_gap_artwork_with_the_nearer_left_page() {
        let mut d = Document::new(&NewDocument { pages: 5, facing_pages: true, ..Default::default() });
        let sp = Arc::make_mut(&mut d.spreads[1]);
        sp.allow_shuffle = false;
        let left = sp.pages[0].id;
        let edge = sp.pages[0].x + sp.pages[0].width;
        sp.pages[1].x = edge + 100.0;
        let rect = designcraft_geom::Rect::new(edge + 10.0, 10.0, edge + 30.0, 40.0);
        let (id, _) = d.add_text_frame(crate::SpreadRef::Doc(1), rect, d.default_layer(), "t", Default::default()).unwrap();

        d.move_page(2, 4).unwrap();
        let (si, _) = d.page_loc(1).unwrap();
        assert_eq!(d.page(1).unwrap().id, left);
        assert_ne!(si, d.page_loc(4).unwrap().0);
        assert!(d.spreads[si].items.iter().any(|it| it.id == id));
    }

    /// Spreads that don't shuffle hold several pages, so page and spread indices differ. Every
    /// move keeps the pages in the asked order, each spread laid out for the binding and each
    /// object on its page. A gap inside a spread that doesn't shuffle is refused as a move and
    /// taken as a join.
    #[test]
    fn moving_pages_among_multi_page_spreads_moves_that_page_and_its_items() {
        // (pages joined to a spread, spreads that stop shuffling)
        type Layout = (&'static [(usize, usize)], &'static [usize]);
        let layouts: [Layout; 11] = [
            (&[], &[]),
            (&[], &[1]),
            (&[], &[2]),
            (&[], &[3]),
            (&[], &[1, 2]),
            (&[], &[1, 3]),
            (&[], &[1, 2, 3]),
            (&[(2, 1)], &[]),
            (&[(3, 1)], &[]),
            (&[(2, 1), (4, 2)], &[]),
            (&[(2, 1), (4, 1), (5, 2)], &[]),
        ];
        let mut bad = Vec::new();
        for (facing, rtl) in [(false, false), (false, true), (true, false), (true, true)] {
            for (case, (joins, fixed)) in layouts.into_iter().enumerate() {
                let mut d = Document::new(&NewDocument { pages: 7, facing_pages: facing, right_to_left_binding: rtl, ..Default::default() });
                for &(page, spread) in joins {
                    d.page_to_spread(page, spread).unwrap();
                }
                for &si in fixed {
                    if let Some(sp) = d.spreads.get_mut(si) {
                        Arc::make_mut(sp).allow_shuffle = false;
                    }
                }
                let lid = d.default_layer();
                let mut frames = Vec::new();
                for abs in 0..d.page_count() {
                    let (si, pi) = d.page_loc(abs).unwrap();
                    let x = d.spreads[si].pages[pi].x;
                    let r = designcraft_geom::Rect::new(x + 100.0, 100.0, x + 200.0, 200.0);
                    let (id, _) = d.add_text_frame(crate::SpreadRef::Doc(si), r, lid, "t", Default::default()).unwrap();
                    frames.push((id, d.page(abs).unwrap().id));
                }
                let ids = |d: &Document| (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>();
                for from in 0..7 {
                    for to in 0..7 {
                        let at = format!("facing {facing} rtl {rtl} layout {case}: {from} -> {to}");
                        let mut m = d.clone();
                        let gap = to + usize::from(from < to);
                        let inside = d.page_loc(gap).filter(|&(si, pi)| from != to && pi > 0 && !d.spreads[si].allow_shuffle);
                        if let Some((si, pi)) = inside {
                            assert!(m.move_page(from, to).is_err(), "{at}: not refused");
                            assert!(m == d, "{at}: a refused move changed the document");
                            m.pages_to_spread(&[from], si, Some(pi)).unwrap();
                        } else {
                            m.move_page(from, to).unwrap();
                        }
                        let mut want = ids(&d);
                        let page = want.remove(from);
                        want.insert(to, page);
                        if ids(&m) != want {
                            bad.push(format!("{at}: page order"));
                        }
                        let laid = |sp: &Spread| sp.pages.iter().map(|p| (p.id, p.x)).collect::<Vec<_>>();
                        // Spreads the move leaves alone stay as joining the pages laid them out.
                        for sp in m.spreads.iter().filter(|sp| !d.spreads.iter().any(|old| laid(old) == laid(sp))) {
                            // A pair bound right to left reads from the right; other spreads from the left.
                            let reversed = facing && rtl && sp.pages.len() == 2;
                            if !sp.pages.windows(2).all(|w| w[0].x != w[1].x && (w[0].x > w[1].x) == reversed) {
                                bad.push(format!("{at}: x order {:?}", sp.pages.iter().map(|p| p.x).collect::<Vec<_>>()));
                            }
                        }
                        for &(item, page) in &frames {
                            let crate::SpreadRef::Doc(si) = m.find(item).unwrap().spread else { panic!("parent spread") };
                            let left = m.item(item).unwrap().bounds().x0;
                            if !m.spreads[si].pages.iter().any(|p| p.id == page && (left - p.x - 100.0).abs() < 1e-6) {
                                bad.push(format!("{at}: a frame left its page"));
                            }
                        }
                        m.check().unwrap();
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} problems, first {:#?}", bad.len(), &bad[..bad.len().min(12)]);
    }

    #[test]
    fn reordering_a_kept_pair_mirrors_the_dragged_columns_of_pages_that_cross() {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        Arc::make_mut(&mut d.spreads[1]).allow_shuffle = false;
        let p = &mut Arc::make_mut(&mut d.spreads[1]).pages[0];
        p.local_margins = true;
        p.columns = Columns { count: 2, gutter: 12.0, positions: Some(vec![0.0, 100.0, 112.0, 540.0]) };
        let id = d.page(1).map(|p| p.id);
        d.pages_to_spread(&[1], 1, Some(2)).unwrap();
        let p = d.page(2).unwrap();
        assert_eq!((Some(p.id), p.side), (id, PageSide::Right));
        assert_eq!(p.columns.positions.as_deref(), Some(&[0.0, 428.0, 440.0, 540.0][..]));
    }

    #[test]
    fn moving_a_page_into_a_full_spread_is_refused() {
        let mut d = Document::new(&NewDocument { pages: 12, facing_pages: false, ..Default::default() });
        for page in 1..10 {
            d.page_to_spread(page, 0).unwrap();
        }
        let ids = |d: &Document| (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>();
        let before = (ids(&d), d.spreads.len());
        assert!(d.move_page(11, 4).is_err());
        assert_eq!((ids(&d), d.spreads.len()), before);
        // Within the full spread, and out of it, still works.
        d.move_page(0, 9).unwrap();
        d.move_page(0, 11).unwrap();
        d.check().unwrap();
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

    #[test]
    fn aligned_parent_artwork_keeps_the_base_behind_the_derived_parent() {
        let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
        let a = d.parents[0].id;
        let b = d.add_parent("B", "Derived", 1, 12.0, Margins::uniform(36.0));
        base(&mut d, 1, Some(a));
        d.apply_parent(&[1, 2], Some(b)).unwrap();
        let lid = d.default_layer();
        let mut frame = |parent, left, right| {
            d.add_text_frame(SpreadRef::Parent(parent), designcraft_geom::Rect::new(left, 100.0, right, 200.0), lid, "", ParaFormat::default())
                .unwrap()
                .0
        };
        let a_right = frame(0, 600.0, 700.0);
        let a_left = frame(0, 100.0, 300.0);
        let b_left = frame(1, 200.0, 400.0);
        let order = |d: &Document| {
            d.shown_parent_artwork(SpreadRef::Doc(1)).into_iter().map(|(page, shown)| (page, shown.item.id, shown.dx)).collect::<Vec<_>>()
        };
        assert_eq!(order(&d), vec![(1, a_right, 0.0), (0, a_left, 0.0), (0, b_left, 0.0)]);

        Arc::make_mut(&mut d.parents[1]).pages[0].overridden.push(a_left);
        assert_eq!(order(&d), vec![(1, a_right, 0.0), (0, b_left, 0.0)], "overriding one base object does not split the chain");
    }

    #[test]
    fn aligned_parent_artwork_keeps_unrelated_derived_branches_in_page_order() {
        let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
        let a = d.parents[0].id;
        let x = d.add_parent("X", "Intermediate", 1, 0.0, Margins::uniform(36.0));
        let c = d.add_parent("C", "Left", 1, 0.0, Margins::uniform(36.0));
        let b = d.add_parent("B", "Right", 1, 0.0, Margins::uniform(36.0));
        base(&mut d, 1, Some(a));
        base(&mut d, 2, Some(x));
        base(&mut d, 3, Some(a));
        d.apply_parent(&[1], Some(c)).unwrap();
        d.apply_parent(&[2], Some(b)).unwrap();
        let lid = d.default_layer();
        let mut frame = |parent, left, right| {
            d.add_text_frame(SpreadRef::Parent(parent), designcraft_geom::Rect::new(left, 100.0, right, 200.0), lid, "", ParaFormat::default())
                .unwrap()
                .0
        };
        let c_left = frame(2, 460.0, 720.0);
        let b_right = frame(3, 550.0, 850.0);
        let order = |d: &Document| d.shown_parent_artwork(SpreadRef::Doc(1)).into_iter().map(|(_, shown)| shown.item.id).collect::<Vec<_>>();
        assert_eq!(order(&d), vec![c_left, b_right], "a shared empty ancestor does not reorder unrelated overlapping branches");
        let a_right = d
            .add_text_frame(SpreadRef::Parent(0), designcraft_geom::Rect::new(600.0, 100.0, 800.0, 200.0), lid, "", ParaFormat::default())
            .unwrap()
            .0;
        assert_eq!(order(&d), vec![a_right, c_left, b_right], "the common base precedes both derived branches");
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
}
