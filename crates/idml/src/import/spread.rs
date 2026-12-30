use designcraft_doc::PageLabel;

use super::frame::{fit_columns, margins_of};
use super::{
    Affine, Arc, Columns, Content, Guide, HashMap, HashSet, Importer, Item, ItemId, Margins, Orientation, Page, PageId, PageSide, ParentInfo, Point,
    Rect, Spread, SpreadId, names,
};

/// View › Rotate Spread from a `Spread` element's `ItemTransform`: quarter turns clockwise on
/// screen (IDML y points down, so `0 1 -1 0` is one clockwise turn). The spread's items and
/// pages stay in unrotated spread coordinates, so only the rotation part is read. Anything other
/// than an exact quarter turn (identity, scale, other angles, malformed numbers) is no rotation.
fn spread_view_rotation(s: Option<&str>) -> u8 {
    let parsed: std::result::Result<Vec<f64>, _> = s.unwrap_or("").split_whitespace().take(7).map(str::parse::<f64>).collect();
    let Some([a, b, c, d, _, _]) = parsed.ok().and_then(|v| <[f64; 6]>::try_from(v).ok()) else { return 0 };
    let is = |x: f64, y: f64| (x - y).abs() < 1e-6;
    let quarter = |m: [f64; 4]| is(a, m[0]) && is(b, m[1]) && is(c, m[2]) && is(d, m[3]);
    if quarter([0.0, 1.0, -1.0, 0.0]) {
        1
    } else if quarter([-1.0, 0.0, 0.0, -1.0]) {
        2
    } else if quarter([0.0, -1.0, 1.0, 0.0]) {
        3
    } else {
        0
    }
}

impl<'r> Importer<'r> {
    // ---------- spreads and items ----------

    /// Ruler guides of a `<Page>` (its `<Guide>` children), `page` its rectangle in our spread
    /// coordinates. A guide's Location is measured from the ruler origin: the spread's top left, the
    /// page's, or the spine. Fit to Page off: the guide crosses the spread.
    fn guides_of(&self, p: &craft_idml::model::Page, page: Rect, spine: f64) -> Vec<Guide> {
        p.guides()
            .filter_map(|g| {
                let at = g.location().filter(|v| v.is_finite() && v.abs() < 1e7)?;
                let orientation = if g.horizontal() { Orientation::Horizontal } else { Orientation::Vertical };
                let position = match (orientation, self.settings.ruler_origin) {
                    (Orientation::Horizontal, designcraft_doc::RulerOrigin::Page) => page.y0 + at,
                    (Orientation::Horizontal, _) => at,
                    (Orientation::Vertical, designcraft_doc::RulerOrigin::Page) => page.x0 + at,
                    (Orientation::Vertical, designcraft_doc::RulerOrigin::Spine) => spine + at,
                    (Orientation::Vertical, designcraft_doc::RulerOrigin::Spread) => at,
                };
                Some(Guide {
                    orientation,
                    position,
                    spread: !g.fit_to_page(),
                    locked: g.locked(),
                    layer: g.item_layer().and_then(|l| self.layer_ids.get(l)).copied(),
                    liquid: g.liquid(),
                })
            })
            .collect()
    }

    /// The page rectangles of a spread element, in IDML spread coordinates.
    fn page_rects(&self, spread: &craft_idml::model::Spread) -> Vec<(Rect, craft_idml::model::Page)> {
        let mut pages: Vec<(Rect, craft_idml::model::Page)> = Vec::new();
        for p in spread.pages() {
            let gb = p.geometric_bounds().unwrap_or([0.0, 0.0, self.settings.page_height, self.settings.page_width]);
            let [t, l, bt, r] = gb;
            let xf = Affine::new(p.item_transform());
            let a = xf * Point::new(l, t);
            let c = xf * Point::new(r, bt);
            pages.push((Rect::from_points(a, c), p.clone()));
        }
        pages
    }

    /// A page's margins and columns, and whether they are local (differ from its parent page's).
    fn page_margins(
        &self,
        p: &craft_idml::model::Page,
        r: &Rect,
        master: bool,
        parent: Option<SpreadId>,
        (side, index): (PageSide, usize),
    ) -> (Margins, Columns, bool) {
        // A document page's margins are local when they differ from its parent page's; a
        // page without its own takes the parent page's.
        let from_parent = if master {
            None
        } else {
            parent
                .and_then(|id| self.parents.iter().find(|sp| sp.id == id))
                .and_then(|sp| sp.pages.get(sp.parent_page_at(side, index)?))
                .map(|q| (q.margins, q.columns.clone()))
        };
        let preference = p.margin_settings();
        let (margins, columns) = match (preference.as_ref(), &from_parent) {
            (Some(m), _) => {
                let (margins, columns) = margins_of(m);
                (margins, fit_columns(columns, &margins, r.width()))
            }
            (None, Some(own)) => own.clone(),
            (None, None) => {
                let (margins, columns) = self.default_margins.clone().unwrap_or((Margins::uniform(36.0), Columns::default()));
                (margins, fit_columns(columns, &margins, r.width()))
            }
        };
        let local_margins = from_parent.is_some_and(|(m, c)| m != margins || c != columns);
        (margins, columns, local_margins)
    }

    /// The page's own colour label (`PageColor`). A colour the label table lacks is reported once and
    /// leaves the page without a label of its own.
    fn page_label(&mut self, p: &craft_idml::model::Page) -> Option<PageLabel> {
        let value = p.values.value("PageColor").filter(|v| v != names::PARENT_PAGE_COLOR)?;
        let label = names::page_label_in(&value);
        if label.is_none() {
            // A colour given as numbers has no name to report.
            let shown = if value.chars().all(char::is_alphabetic) { value.as_str() } else { "custom" };
            let warning = format!("the page colour label {shown} is not one DesignCraft has; its pages have no label of their own");
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        label
    }

    pub(super) fn spread_from_model(&mut self, model_spread: &craft_idml::model::Spread, id: SpreadId, master: bool) -> Spread {
        let facing = self.settings.facing_pages;
        // Page rectangles in IDML spread coordinates.
        let pages = self.page_rects(model_spread);
        let min_x = pages.iter().map(|(r, _)| r.x0).fold(f64::INFINITY, f64::min);
        let min_y = pages.iter().map(|(r, _)| r.y0).fold(f64::INFINITY, f64::min);
        let (min_x, min_y) = if min_x.is_finite() { (min_x, min_y) } else { (0.0, 0.0) };
        let shift = Affine::translate((-min_x, -min_y));
        // The spine: between a left and a right page (else the spread's left edge).
        let spine = pages.iter().map(|(r, _)| r.x0 - min_x).filter(|x| *x > 1e-6).fold(f64::INFINITY, f64::min);
        let spine = if spine.is_finite() && facing { spine } else { 0.0 };
        let show = model_spread.show_master_items();
        let first_abs: usize = self.spreads.iter().map(|s| s.pages.len()).sum();
        let view_rotation = if master { 0 } else { spread_view_rotation(model_spread.values.get("ItemTransform")) };
        let mut out_pages = Vec::new();
        for (i, (r, p)) in pages.iter().enumerate() {
            let pid = PageId(self.alloc());
            if let Some(s) = p.self_id()
                && !master
            {
                self.page_index.insert(s.to_string(), first_abs + i);
            }
            let side = if !facing {
                PageSide::Single
            } else if r.x1 <= 1e-6 {
                PageSide::Left
            } else {
                PageSide::Right
            };
            let parent = p.applied_master().and_then(|m| self.parent_ids.get(m)).copied();
            let (margins, columns, local_margins) = self.page_margins(p, r, master, parent, (side, i));
            out_pages.push(Page {
                id: pid,
                width: r.width(),
                height: r.height(),
                x: r.x0 - min_x,
                margins,
                columns,
                local_margins,
                parent,
                side,
                overridden: vec![],
                guides: self.guides_of(p, Rect::new(r.x0 - min_x, r.y0 - min_y, r.x1 - min_x, r.y1 - min_y), spine),
                show_parent_items: show,
                liquid: names::liquid_rule_in(p.layout_rule()),
                transition: None,
                view_rotation: if i == 0 { view_rotation } else { 0 },
                color_label: if master { None } else { self.page_label(p) },
                show_parent_overlay: false,
            });
        }
        let mut items = Vec::new();
        for child in &model_spread.children {
            let item_el = match child {
                craft_idml::model::SpreadChild::Item(item) => crate::xml::from_craft(item.to_el()),
                craft_idml::model::SpreadChild::Other(e) if e.name == "EndnoteTextFrame" => super::item::endnote_frame(e),
                _ => continue,
            };
            if let Some(it) = self.item(&item_el, shift) {
                items.push(Arc::new(it));
            }
        }
        // A parent spread's pairs may name items of a parent imported after it, so the import
        // links them once every parent is read (link_parent_page_overrides).
        if !master {
            self.link_page_overrides(&pages, &mut out_pages, &mut items);
        }
        let parent = if master {
            let prefix = model_spread.parent_prefix();
            let name = model_spread.base_name();
            // A parent spread has one base: its first page's. Pages that disagree lose theirs.
            let applied: Vec<Option<SpreadId>> =
                pages.iter().map(|(_, p)| p.applied_master().and_then(|m| self.parent_ids.get(m)).copied()).collect();
            let label = format!("{prefix}-{name}");
            if applied.windows(2).any(|w| w[0] != w[1]) {
                self.warnings.push(format!("parent {label}: its pages are based on different parents; only the first page's is kept"));
            }
            let based_on = applied.first().copied().flatten();
            if applied.contains(&Some(id)) {
                self.warnings.push(format!("parent {label}: a page names its own parent as its base, which is ignored"));
            }
            let based_on = based_on.filter(|b| *b != id);
            // A parent has one label: its first page's.
            let color_label = pages.first().and_then(|(_, p)| self.page_label(p)).filter(|l| *l != PageLabel::None);
            Some(ParentInfo { prefix, name, based_on, color_label })
        } else {
            None
        };
        let hidden = !master && model_spread.values.boolean("SpreadHidden") == Some(true);
        for p in &mut out_pages {
            if master {
                p.parent = None;
            }
        }
        Spread { id, pages: out_pages, items: items.into(), parent, allow_shuffle: model_spread.allow_shuffle(), hidden }
    }

    /// Override pairs of the parent spread at `index` in `self.parents`, read from `model_spread`.
    /// Run after every parent spread is imported, so a pair whose parent item is on a parent
    /// read later (a base listed after the parent based on it) still resolves. The spread's own
    /// items are taken out while linking, so they never count as parent items of its own pages.
    pub(super) fn link_parent_page_overrides(&mut self, index: usize, model_spread: &craft_idml::model::Spread) {
        let pages = self.page_rects(model_spread);
        if pages.iter().all(|(_, p)| p.override_list().is_empty()) {
            return;
        }
        let Some(sp) = self.parents.get_mut(index) else { return };
        let mut out_pages = std::mem::take(&mut sp.pages);
        let mut items: Vec<Arc<Item>> = std::mem::take(&mut sp.items).into_iter().collect();
        self.link_page_overrides(&pages, &mut out_pages, &mut items);
        let sp = &mut self.parents[index];
        sp.pages = out_pages;
        sp.items = items.into();
    }

    /// Restore parent/copy links from complete page lists, keeping the first conflicting pair.
    fn link_page_overrides(&mut self, pages: &[(Rect, craft_idml::model::Page)], out_pages: &mut [Page], items: &mut [Arc<Item>]) {
        // Spreads without override tokens need neither the parent index nor mutable copy slots.
        if pages.iter().all(|(_, p)| p.override_list().is_empty()) {
            return;
        }
        // Cache the same membership as is_parent_item, and each local item's override slot once.
        // Per-token tree searches are quadratic on pages with thousands of overrides. Explicit
        // stacks also reach copies nested in groups without adding recursive walks.
        let mut parent_items = HashSet::new();
        let mut stack: Vec<_> = self.parents.iter().flat_map(|p| p.items.iter()).collect();
        while let Some(it) = stack.pop() {
            parent_items.insert(it.id);
            stack.extend(it.children());
        }
        let mut copies = HashMap::new();
        let mut stack: Vec<_> = items.iter_mut().collect();
        while let Some(it) = stack.pop() {
            let it = Arc::make_mut(it);
            copies.insert(it.id, &mut it.overrides);
            if let Content::Group { items } = &mut it.content {
                stack.extend(items.iter_mut());
            }
        }
        let mut paired = HashMap::new();
        let mut conflicts = HashSet::new();
        for (pg, (_, p)) in out_pages.iter_mut().zip(pages) {
            let page_name = p.values.name().or_else(|| p.self_id()).unwrap_or("(unnamed)");
            let ov = p.override_list();
            let resolved: Vec<_> = ov.iter().map(|s| self.item_ids.get(*s).copied()).collect();
            pg.overridden = resolved.iter().flatten().copied().filter(|id| parent_items.contains(id)).collect();
            // Old DesignCraft files listed parents only, even in lists of even length. Keep
            // those without warnings; otherwise require (parent, local copy or n) pairs.
            // Items of a kind that is not imported have no ItemId, but they are on the page.
            let unread: Vec<bool> = ov.iter().map(|s| self.unread_item_ids.contains(*s)).collect();
            if resolved.iter().all(|id| id.is_some_and(|id| parent_items.contains(&id)))
                || !ov.len().is_multiple_of(2)
                || !resolved.iter().zip(&unread).step_by(2).all(|(id, unread)| *unread || id.is_some_and(|id| parent_items.contains(&id)))
            {
                continue;
            }
            // A copy that is not imported has nothing to link, and neither has a deleted (n)
            // one. `lost` counts the links that skipping the page would drop.
            let (mut unresolved, mut lost) = (0, 0);
            for i in (0..ov.len()).step_by(2) {
                if ov[i + 1] == "n" || unread[i + 1] {
                    continue;
                }
                match resolved[i + 1].and_then(|id| copies.get(&id)) {
                    None => unresolved += 1,
                    Some(slot) => lost += usize::from(!unread[i] && **slot != resolved[i]),
                }
            }
            if unresolved > 0 {
                // A file written by DesignCraft since #2940 has an unused id for a deleted
                // override; when the page's copies are all linked already, nothing is lost.
                if lost > 0 {
                    self.warnings.push(format!(
                        "page {page_name}: OverrideList has {unresolved} copy ids not found on this spread; its copies are not linked from the list"
                    ));
                }
                continue;
            }
            let mut unread_parents = 0;
            for i in (0..ov.len()).step_by(2) {
                let (parent, copy) = (&ov[i], &ov[i + 1]);
                // InDesign uses n for a deleted override, even if a malformed file has Self=n.
                if *copy == "n" || unread[i + 1] {
                    continue;
                }
                if unread[i] {
                    unread_parents += 1;
                    continue;
                }
                let (Some(parent), Some(copy_id)) = (self.item_ids.get(*parent), self.item_ids.get(*copy)) else { continue };
                let Some(slot) = copies.get_mut(copy_id) else { continue };
                if let Some(first) = paired.get(copy_id) {
                    if first != parent && conflicts.insert(*copy_id) {
                        self.warnings.push(format!("page {page_name}: OverrideList copy {copy} names more than one parent; keeping the first pair"));
                    }
                } else {
                    paired.insert(*copy_id, *parent);
                    **slot = Some(*parent);
                }
            }
            if unread_parents > 0 {
                self.warnings.push(format!(
                    "page {page_name}: OverrideList has {unread_parents} parent items of a kind that is not imported; their copies are not linked"
                ));
            }
        }
    }

    pub(super) fn is_parent_item(&self, id: ItemId) -> bool {
        self.parents.iter().any(|p| {
            p.items.iter().any(|it| {
                let mut found = false;
                it.walk(&mut |i| found |= i.id == id);
                found
            })
        })
    }
}
