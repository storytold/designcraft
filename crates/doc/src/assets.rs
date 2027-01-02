//! Placed files (assets): one asset per distinct file, the assets a document uses, and the
//! compaction a save applies (duplicates merged, unused assets left out).
//!
//! An asset holds what is shared by every placement of a file (bytes, link, type, the PDF page
//! and crop shown); each placement's frame data (transform, crop, fitting) lives on its [`Graphic`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::BuildHasher;
use std::sync::Arc;

use designcraft_geom::Rect;

use crate::story::Story;
use crate::{Asset, AssetId, AssetRole, Cell, Column, Content, Document, Fingerprint, Graphic, Item, Row, RowHeightMode, Storage};

/// Nesting limit for groups, anchored objects, table cells and notes. A document nested deeper
/// is treated as using every asset, so nothing it references is merged away or pruned.
const MAX_DEPTH: usize = 64;

fn item_layer_options(it: &Item, depth: usize, overrides_only: bool) -> bool {
    depth > MAX_DEPTH
        || it.graphic().is_some_and(|g| g.layer_options.as_ref().is_some_and(|o| !overrides_only || o.has_visibility_overrides()))
        || it.children().iter().any(|child| item_layer_options(child, depth + 1, overrides_only))
}

fn story_layer_options(st: &Story, depth: usize, overrides_only: bool) -> bool {
    depth > MAX_DEPTH
        || st.objects.iter().any(|object| item_layer_options(&object.item, depth + 1, overrides_only))
        || st.tables.values().flat_map(|table| &table.cells).any(|cell| {
            cell.graphic.as_ref().is_some_and(|g| g.layer_options.as_ref().is_some_and(|o| !overrides_only || o.has_visibility_overrides()))
                || story_layer_options(&cell.text, depth + 1, overrides_only)
        })
        || st.notes.iter().chain(&st.endnotes).any(|note| story_layer_options(&note.text, depth + 1, overrides_only))
}

fn item_any(it: &Item, depth: usize, f: &impl Fn(&Item) -> bool) -> bool {
    depth > MAX_DEPTH || f(it) || it.children().iter().any(|child| item_any(child, depth + 1, f))
}

fn story_any(st: &Story, depth: usize, f: &impl Fn(&Item) -> bool) -> bool {
    depth > MAX_DEPTH
        || st.objects.iter().any(|object| item_any(&object.item, depth + 1, f))
        || st.tables.values().flat_map(|table| &table.cells).any(|cell| story_any(&cell.text, depth + 1, f))
        || st.notes.iter().chain(&st.endnotes).any(|note| story_any(&note.text, depth + 1, f))
}

impl Document {
    /// Whether saving needs a reader that retains per-placement graphic layer settings.
    /// Exceeding the traversal budget conservatively requires the newer format.
    pub fn has_graphic_layer_options(&self) -> bool {
        self.spreads.iter().chain(&self.parents).flat_map(|spread| &spread.items).any(|item| item_layer_options(item, 0, false))
            || self.stories.values().any(|story| story_layer_options(story, 0, false))
    }

    /// Whether any placed PDF, on document or parent spreads, in groups or anchored, explicitly
    /// shows every layer (an override with an empty hidden list). Older readers would take that
    /// for "use the file's defaults". Exceeding the traversal budget conservatively says yes.
    pub fn has_explicit_all_on_pdf_layers(&self) -> bool {
        let all_on = |it: &Item| it.pdf_layer_override && it.pdf_hidden_layers.is_empty();
        self.spreads.iter().chain(&self.parents).flat_map(|spread| &spread.items).any(|item| item_any(item, 0, &all_on))
            || self.stories.values().any(|story| story_any(story, 0, &all_on))
    }

    /// Whether any placed PDF, on document or parent spreads, in groups or anchored, has an
    /// Object Layer Options choice (hidden layers or explicit all-on). Exceeding the traversal
    /// budget conservatively says yes.
    pub fn has_pdf_layer_overrides(&self) -> bool {
        let chosen = |it: &Item| it.has_pdf_layer_override();
        self.spreads.iter().chain(&self.parents).flat_map(|spread| &spread.items).any(|item| item_any(item, 0, &chosen))
            || self.stories.values().any(|story| story_any(story, 0, &chosen))
    }

    /// Includes parent items, anchored objects, graphic cells and nested notes.
    pub fn has_graphic_layer_visibility_overrides(&self) -> bool {
        self.spreads.iter().chain(&self.parents).flat_map(|spread| &spread.items).any(|item| item_layer_options(item, 0, true))
            || self.stories.values().any(|story| story_layer_options(story, 0, true))
    }
}

/// The weight, in points, of the lines a placeholder is drawn with.
pub const PLACEHOLDER_WEIGHT: f64 = 0.25;

/// The two diagonals of `r`: what a placeholder shows in place of a graphic.
pub fn crossbar(r: Rect) -> designcraft_geom::BezPath {
    let mut path = designcraft_geom::BezPath::new();
    path.move_to((r.x0, r.y0));
    path.line_to((r.x1, r.y1));
    path.move_to((r.x1, r.y0));
    path.line_to((r.x0, r.y1));
    path
}

impl Document {
    /// Whether graphic `g` is drawn as a crossed frame instead of its file.
    pub fn is_placeholder(&self, g: &Graphic) -> bool {
        self.assets.get(&g.asset).is_some_and(|a| a.role == AssetRole::Placeholder)
    }

    /// A copy for output in which every placed graphic, on spreads and parents, in groups, cells
    /// and text, is drawn as its frame with crossed diagonals. The frames lose their opacity,
    /// blend modes, effects and layer choices, which would act on the graphic; their fill stays.
    /// Nothing text composes against changes: the frames keep their size, stroke, wrap and clipping
    /// path, and the assets their bytes. Pictures the output made itself stay pictures.
    pub fn with_placeholder_graphics(&self) -> Document {
        let mut out = self.clone();
        for asset in out.assets.values_mut().filter(|a| a.role == AssetRole::File) {
            Arc::make_mut(asset).role = AssetRole::Placeholder;
        }
        let files: BTreeSet<AssetId> = out.assets.values().filter(|a| a.role == AssetRole::Placeholder).map(|a| a.id).collect();
        out.update_placed_items(
            |it| it.graphic().is_some_and(|g| files.contains(&g.asset)),
            |it| {
                it.opacity = 1.0;
                it.blend = Default::default();
                it.effects = Default::default();
                *it.levels = Default::default();
                it.isolate = false;
                it.knockout = false;
                it.pdf_hidden_layers.clear();
                it.pdf_layer_override = false;
                if let Content::Graphic(g) = &mut it.content {
                    *g.transparency = Default::default();
                    g.layer_options = None;
                }
            },
        );
        out
    }
}

impl Asset {
    /// Link the asset to another file, or to none (embedded). The size and time kept with a link
    /// ([`Asset::link_fingerprint`]) never outlive it: `loaded` is the new file's when `data` was
    /// read from it, and `None` when it wasn't (a copy of the bytes, a file found again by name).
    pub fn set_link(&mut self, link: Option<String>, loaded: Option<Fingerprint>) {
        self.link_fingerprint = loaded.filter(|_| link.is_some());
        self.link = link;
    }

    /// Whether `other` holds the same file: the same type, PDF page and crop (with the crop's
    /// recorded box), link, bytes and following of the file ([`Asset::auto_embedded`]). Files at
    /// different paths stay apart even with identical bytes, since each can be updated or
    /// relinked on its own; so do a graphic that follows its file and one embedded by choice.
    /// Files without a link stay apart when their names differ: the name is all that tells them
    /// apart. Assets without bytes (a link that couldn't be read) are the same only when they link
    /// to the same path.
    pub fn same_file(&self, other: &Asset) -> bool {
        if self.mime != other.mime || self.page != other.page || self.pdf_crop != other.pdf_crop {
            return false;
        }
        if self.auto_embedded != other.auto_embedded {
            return false;
        }
        // Each placement was sized against its own recorded box: one asset per box.
        if self.pdf_recorded_box != other.pdf_recorded_box {
            return false;
        }
        if self.link != other.link || self.unlinked_name() != other.unlinked_name() {
            return false;
        }
        match (self.data.is_empty(), other.data.is_empty()) {
            (false, false) => self.same_bytes(other),
            (true, true) => self.link.is_some(),
            _ => false,
        }
    }

    /// The name, when it identifies the file: a linked file is identified by its path.
    fn unlinked_name(&self) -> Option<&str> {
        self.link.is_none().then_some(self.name.as_str())
    }

    /// The same bytes: the same version, or equal embedded bytes. Linked bytes aren't read here.
    fn same_bytes(&self, other: &Asset) -> bool {
        if self.data.key() == other.data.key() {
            return true;
        }
        match (self.data.embedded_bytes(), other.data.embedded_bytes()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || (a.len() == b.len() && **a == **b),
            _ => false,
        }
    }

    /// A hash that is equal for assets with [`Asset::same_bytes`].
    fn bytes_hash(&self, state: &std::collections::hash_map::RandomState) -> u64 {
        match self.data.embedded_bytes() {
            Some(b) => state.hash_one(b.as_slice()),
            None => state.hash_one(self.data.key()),
        }
    }
}

/// The asset in `assets` holding the same file as `asset`.
pub fn find_same_asset(assets: &BTreeMap<AssetId, Arc<Asset>>, asset: &Asset) -> Option<AssetId> {
    assets.values().find(|a| a.same_file(asset)).map(|a| a.id)
}

/// Add `asset` to `assets` unless they already hold the same file; returns the id placements
/// should reference. A new asset with the bytes of an existing one shares its buffer.
///
/// This scans `assets`; an importer adding many files uses an [`AssetIndex`] instead.
pub fn insert_asset(assets: &mut BTreeMap<AssetId, Arc<Asset>>, mut asset: Asset) -> AssetId {
    // An empty, unlinked asset never holds the same file as another: nothing to search for.
    if (!asset.data.is_empty() || asset.link.is_some())
        && let Some(id) = find_same_asset(assets, &asset)
    {
        return id;
    }
    if !asset.data.is_empty()
        && let Some(a) = assets.values().find(|a| a.same_bytes(&asset))
    {
        asset.data = a.data.clone();
    }
    let id = asset.id;
    assets.insert(id, Arc::new(asset));
    id
}

/// A lookup of the assets added through it, by content, so that adding many files (an import)
/// costs time in proportion to their number rather than its square. It only knows the assets
/// it inserted: use one index per asset map, and add every asset through it.
#[derive(Debug, Default)]
pub struct AssetIndex {
    fingerprint: std::collections::hash_map::RandomState,
    /// Candidates for [`Asset::same_file`]: (bytes fingerprint, type, page, link, unlinked name).
    files: HashMap<(u64, String, u32, Option<String>, Option<String>), Vec<AssetId>>,
    /// One asset per distinct non-empty byte content, for buffer sharing.
    bytes: HashMap<u64, Vec<AssetId>>,
}

impl AssetIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`insert_asset`], looking up candidates by fingerprint instead of scanning `assets`.
    /// A fingerprint only selects candidates; equality still compares the actual files.
    pub fn insert_asset(&mut self, assets: &mut BTreeMap<AssetId, Arc<Asset>>, mut asset: Asset) -> AssetId {
        // Empty, unlinked assets never compare equal: don't search for or index them.
        if asset.data.is_empty() && asset.link.is_none() {
            let id = asset.id;
            assets.insert(id, Arc::new(asset));
            return id;
        }
        let hash = asset.bytes_hash(&self.fingerprint);
        let key = (hash, asset.mime.clone(), asset.page, asset.link.clone(), asset.unlinked_name().map(str::to_string));
        if let Some(id) = self.files.get(&key).and_then(|ids| ids.iter().copied().find(|id| assets.get(id).is_some_and(|a| a.same_file(&asset)))) {
            return id;
        }
        if !asset.data.is_empty() {
            let bucket = self.bytes.entry(hash).or_default();
            match bucket.iter().find_map(|id| assets.get(id).filter(|a| a.same_bytes(&asset))) {
                Some(a) => asset.data = a.data.clone(),
                None => bucket.push(asset.id),
            }
        }
        let id = asset.id;
        self.files.entry(key).or_default().push(id);
        assets.insert(id, Arc::new(asset));
        id
    }
}

/// Calls `f` with every asset reference in `it` and its children; false when nesting exceeded
/// [`MAX_DEPTH`] (some references weren't visited).
fn item_refs(it: &Item, f: &mut impl FnMut(AssetId), depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    if let Content::Graphic(g) = &it.content {
        f(g.asset);
    }
    if let Some(p) = it.media.as_ref().and_then(|m| m.poster) {
        f(p);
    }
    // Every child, even after one too deep: its siblings are still visited.
    it.children().iter().fold(true, |complete, c| item_refs(c, f, depth + 1) & complete)
}

/// Asset references in a story's anchored objects, graphic cells and notes (recursively).
fn story_refs(st: &Story, f: &mut impl FnMut(AssetId), depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let mut complete = st.objects.iter().fold(true, |complete, o| item_refs(&o.item, f, depth + 1) & complete);
    for t in st.tables.values() {
        for c in &t.cells {
            if let Some(g) = &c.graphic {
                f(g.asset);
            }
            complete &= story_refs(&c.text, f, depth + 1);
        }
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        complete &= story_refs(&n.text, f, depth + 1);
    }
    complete
}

/// Every asset reference in a story (its anchored objects, graphic cells and notes).
pub fn story_asset_refs(st: &Story) -> Vec<AssetId> {
    let mut out = Vec::new();
    story_refs(st, &mut |a| out.push(a), 0);
    out
}

/// Point a story's references to a key of `map` at its value.
pub fn remap_story_assets(st: &mut Story, map: &HashMap<AssetId, AssetId>) {
    if !map.is_empty() {
        remap_story(st, map, 0);
    }
}

fn item_uses(it: &Item, map: &HashMap<AssetId, AssetId>) -> bool {
    let mut hit = false;
    item_refs(it, &mut |a| hit |= map.contains_key(&a), 0);
    hit
}

fn story_uses(st: &Story, map: &HashMap<AssetId, AssetId>) -> bool {
    let mut hit = false;
    story_refs(st, &mut |a| hit |= map.contains_key(&a), 0);
    hit
}

fn remap_id(id: &mut AssetId, map: &HashMap<AssetId, AssetId>) {
    if let Some(n) = map.get(id) {
        *id = *n;
    }
}

/// Rewrites the references in `it`, copying only the shared items that change.
fn remap_item(it: &mut Arc<Item>, map: &HashMap<AssetId, AssetId>, depth: usize) {
    if depth > MAX_DEPTH || !item_uses(it, map) {
        return;
    }
    remap_item_in(Arc::make_mut(it), map, depth);
}

fn remap_item_in(it: &mut Item, map: &HashMap<AssetId, AssetId>, depth: usize) {
    if let Content::Graphic(g) = &mut it.content {
        remap_id(&mut g.asset, map);
    }
    if let Some(p) = it.media.as_mut().and_then(|m| m.poster.as_mut()) {
        remap_id(p, map);
    }
    if let Some(kids) = it.children_mut() {
        for k in kids {
            remap_item(k, map, depth + 1);
        }
    }
}

fn remap_story(st: &mut Story, map: &HashMap<AssetId, AssetId>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for o in &mut st.objects {
        if item_uses(&o.item, map) {
            remap_item_in(&mut Arc::make_mut(o).item, map, depth + 1);
        }
    }
    for t in st.tables.values_mut() {
        if !t.cells.iter().any(|c| c.graphic.as_ref().is_some_and(|g| map.contains_key(&g.asset)) || story_uses(&c.text, map)) {
            continue;
        }
        for c in &mut Arc::make_mut(t).cells {
            if let Some(g) = &mut c.graphic {
                remap_id(&mut g.asset, map);
            }
            remap_story(&mut c.text, map, depth + 1);
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_uses(&n.text, map) {
            remap_story(&mut Arc::make_mut(n).text, map, depth + 1);
        }
    }
}

/// Calls `f` with each graphic of `map`'s keys in `it` and its children, copying only the shared
/// items that change.
fn graphics_item(it: &mut Arc<Item>, map: &HashMap<AssetId, AssetId>, f: &mut dyn FnMut(&mut Graphic, GraphicBox), depth: usize) {
    if depth > MAX_DEPTH || !item_uses(it, map) {
        return;
    }
    graphics_in(Arc::make_mut(it), map, f, depth);
}

fn graphics_in(it: &mut Item, map: &HashMap<AssetId, AssetId>, f: &mut dyn FnMut(&mut Graphic, GraphicBox), depth: usize) {
    let frame = it.inner_bounds();
    if let Content::Graphic(g) = &mut it.content
        && map.contains_key(&g.asset)
    {
        f(g, GraphicBox::Fixed(frame));
    }
    if let Some(kids) = it.children_mut() {
        for k in kids {
            graphics_item(k, map, f, depth + 1);
        }
    }
}

fn graphics_story(st: &mut Story, map: &HashMap<AssetId, AssetId>, f: &mut dyn FnMut(&mut Graphic, GraphicBox), depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for o in &mut st.objects {
        if item_uses(&o.item, map) {
            graphics_in(&mut Arc::make_mut(o).item, map, f, depth + 1);
        }
    }
    for t in st.tables.values_mut() {
        if !t.cells.iter().any(|c| c.graphic.as_ref().is_some_and(|g| map.contains_key(&g.asset)) || story_uses(&c.text, map)) {
            continue;
        }
        let t = Arc::make_mut(t);
        let (rows, columns) = (&t.rows, &t.columns);
        let ncols = columns.len().max(1);
        for (k, c) in t.cells.iter_mut().enumerate() {
            if c.graphic.as_ref().is_some_and(|g| map.contains_key(&g.asset)) {
                let area = cell_box(rows, columns, k / ncols, k % ncols, c);
                if let Some(g) = c.graphic.as_mut() {
                    f(g, area);
                }
            }
            graphics_story(&mut c.text, map, f, depth + 1);
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_uses(&n.text, map) {
            graphics_story(&mut Arc::make_mut(n).text, map, f, depth + 1);
        }
    }
}

/// The content box of the cell at row `r`, column `c`, in its graphic's space: the columns it
/// spans less its graphic insets, from the origin, as Table › Place Graphic fits it. Rows that all
/// grow (At Least) take the picture's depth; otherwise the box is as deep as the rows it spans.
fn cell_box(rows: &[Row], columns: &[Column], r: usize, c: usize, cell: &Cell) -> GraphicBox {
    let w: f64 = columns.iter().skip(c).take(cell.col_span.max(1) as usize).map(|x| x.width).sum();
    let spanned = || rows.iter().skip(r).take(cell.row_span.max(1) as usize);
    let [top, left, bottom, right] = cell.graphic_box_insets();
    let width = (w - left - right).max(1.0);
    if spanned().all(|x| x.mode == RowHeightMode::AtLeast) {
        return GraphicBox::Grows { width };
    }
    let h: f64 = spanned().map(|x| x.height).sum();
    GraphicBox::Fixed(Rect::new(0.0, 0.0, width, (h - top - bottom).max(1.0)))
}

/// The box a placement's transform maps into, as [`Document::graphics_of_mut`] reports it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GraphicBox {
    /// A frame's inner bounds, or a graphic cell's content box in rows of set height.
    Fixed(Rect),
    /// A graphic cell's content box in rows that all grow (At Least): `width` wide, and as deep
    /// as the picture scaled to that width, since the rows grow to it.
    Grows { width: f64 },
}

impl GraphicBox {
    /// The box a picture of natural size `natural` fits: for rows that grow, the content width by
    /// the depth the picture takes at that width, so every fit scales it to the width.
    pub fn for_natural(self, (nw, nh): (f64, f64)) -> Rect {
        match self {
            Self::Fixed(r) => r,
            Self::Grows { width } => Rect::new(0.0, 0.0, width, if nw > 0.0 { nh * width / nw } else { 0.0 }),
        }
    }
}

impl Document {
    /// Add a placed file, reusing the asset of an identical file already in the document;
    /// returns the id to reference.
    pub fn add_asset(&mut self, asset: Asset) -> AssetId {
        insert_asset(&mut self.assets, asset)
    }

    /// Copy asset `id` of `src` into this document (or reuse the identical asset it already
    /// has); returns the id to reference here, `None` when `src` has no such asset.
    pub fn adopt_asset(&mut self, src: &Document, id: AssetId) -> Option<AssetId> {
        let a = src.assets.get(&id)?;
        if let Some(same) = find_same_asset(&self.assets, a) {
            return Some(same);
        }
        let fresh = AssetId(self.alloc());
        Some(self.add_asset(Asset { id: fresh, ..(**a).clone() }))
    }

    /// Calls `f` with every asset reference: graphics on document and parent spreads (in
    /// groups and multi-state objects too), media posters, anchored and inline objects, graphic
    /// table cells and notes. False when nesting exceeded the depth limit.
    fn asset_refs(&self, f: &mut impl FnMut(AssetId)) -> bool {
        let mut complete = true;
        for sp in self.spreads.iter().chain(&self.parents) {
            for it in &sp.items {
                complete &= item_refs(it, f, 0);
            }
        }
        for st in self.stories.values() {
            complete &= story_refs(st, f, 0);
        }
        // ICC bytes of the document's profiles.
        for p in [&self.color_profiles.rgb, &self.color_profiles.cmyk].into_iter().flatten() {
            if let Some(a) = p.asset {
                f(AssetId(a));
            }
        }
        complete
    }

    /// Number of references to one asset across page items, media posters, anchored/inline
    /// objects, table cells and notes. `None` when a hostile/deep document exceeds the traversal
    /// budget, so callers can conservatively avoid assuming the asset has a single owner.
    pub fn asset_ref_count(&self, target: AssetId) -> Option<usize> {
        let mut count = 0;
        self.asset_refs(&mut |a| {
            if a == target {
                count += 1;
            }
        })
        .then_some(count)
    }

    /// The assets something in the document references. When the document nests deeper than
    /// the traversal limit, every asset counts as used.
    pub fn used_assets(&self) -> BTreeSet<AssetId> {
        let mut used = BTreeSet::new();
        if !self.asset_refs(&mut |a| {
            used.insert(a);
        }) {
            return self.assets.keys().copied().collect();
        }
        used
    }

    /// Point every reference to a key of `map` at its value.
    pub fn remap_assets(&mut self, map: &HashMap<AssetId, AssetId>) {
        if map.is_empty() {
            return;
        }
        for sp in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            if sp.items.iter().any(|it| item_uses(it, map)) {
                for it in &mut Arc::make_mut(sp).items {
                    remap_item(it, map, 0);
                }
            }
        }
        for st in self.stories.values_mut() {
            if story_uses(st, map) {
                remap_story(Arc::make_mut(st), map, 0);
            }
        }
        let profiles = &mut self.color_profiles;
        for p in [&mut profiles.rgb, &mut profiles.cmyk].into_iter().flatten() {
            if let Some(to) = p.asset.and_then(|a| map.get(&AssetId(a))) {
                p.asset = Some(to.0);
            }
        }
    }

    /// Calls `f` with every placement of `aids`, on spreads, in anchored objects, table cells and
    /// notes, and the box its transform maps into: its frame's inner bounds, or a graphic cell's
    /// content box. False, changing nothing, when a graphic of `aids` nests deeper than the
    /// traversal limit and couldn't be reached. Nesting that holds none of them doesn't matter.
    pub fn graphics_of_mut(&mut self, aids: &BTreeSet<AssetId>, f: &mut dyn FnMut(&mut Graphic, GraphicBox)) -> bool {
        if aids.is_empty() {
            return true;
        }
        if !self.asset_refs(&mut |_| {}) && self.uses_past_depth_limit(aids) {
            return false;
        }
        let map: HashMap<AssetId, AssetId> = aids.iter().map(|&a| (a, a)).collect();
        for sp in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            if sp.items.iter().any(|it| item_uses(it, &map)) {
                for it in &mut Arc::make_mut(sp).items {
                    graphics_item(it, &map, f, 0);
                }
            }
        }
        for st in self.stories.values_mut() {
            if story_uses(st, &map) {
                graphics_story(Arc::make_mut(st), &map, f, 0);
            }
        }
        true
    }

    /// Drop the layer options (InDesign's Object Layer Options) of every graphic of `aids`: for
    /// files with no layers to choose. False, changing nothing, as [`Self::graphics_of_mut`].
    pub fn drop_layer_options(&mut self, aids: &BTreeSet<AssetId>) -> bool {
        self.graphics_of_mut(aids, &mut |g, _| g.layer_options = None)
    }

    /// Whether a graphic or poster of `aids` sits where the depth-limited traversal doesn't
    /// reach. Walks with a stack of its own, so a hostile nesting can't overflow the call stack.
    fn uses_past_depth_limit(&self, aids: &BTreeSet<AssetId>) -> bool {
        enum Node<'a> {
            Item(&'a Item),
            Story(&'a Story),
        }
        let mut stack: Vec<(Node, usize)> = Vec::new();
        for sp in self.spreads.iter().chain(&self.parents) {
            stack.extend(sp.items.iter().map(|it| (Node::Item(it), 0)));
        }
        stack.extend(self.stories.values().map(|st| (Node::Story(st), 0)));
        while let Some((node, depth)) = stack.pop() {
            let past = depth > MAX_DEPTH;
            match node {
                Node::Item(it) => {
                    if past
                        && (it.graphic().is_some_and(|g| aids.contains(&g.asset))
                            || it.media.as_ref().and_then(|m| m.poster).is_some_and(|p| aids.contains(&p)))
                    {
                        return true;
                    }
                    stack.extend(it.children().iter().map(|c| (Node::Item(c), depth + 1)));
                }
                Node::Story(st) => {
                    stack.extend(st.objects.iter().map(|o| (Node::Item(&o.item), depth + 1)));
                    for c in st.tables.values().flat_map(|t| &t.cells) {
                        if past && c.graphic.as_ref().is_some_and(|g| aids.contains(&g.asset)) {
                            return true;
                        }
                        stack.push((Node::Story(&c.text), depth + 1));
                    }
                    stack.extend(st.notes.iter().chain(&st.endnotes).map(|n| (Node::Story(&n.text), depth + 1)));
                }
            }
        }
        false
    }

    /// Merge assets holding the same file into the first of them (lowest id), rewriting the
    /// references; returns how many assets were removed. One that doesn't hold its picture takes
    /// the preview of a merged one when it has none.
    pub fn merge_duplicate_assets(&mut self) -> usize {
        if !self.asset_refs(&mut |_| {}) {
            return 0;
        }
        let fingerprint = std::collections::hash_map::RandomState::new();
        let mut hashes = HashMap::new();
        let mut reps: HashMap<_, Vec<&Arc<Asset>>> = HashMap::new();
        let mut map = HashMap::new();
        let mut proxies = Vec::new();
        for a in self.assets.values() {
            // Empty, unlinked assets never compare equal. Don't build a quadratic bucket
            // of them, and hash a shared immutable buffer only once per compaction.
            if a.data.is_empty() && a.link.is_none() {
                continue;
            }
            let hash = *hashes.entry(a.data.key()).or_insert_with(|| a.bytes_hash(&fingerprint));
            let bucket = reps.entry((hash, a.mime.as_str(), a.page, a.link.as_deref(), a.unlinked_name())).or_default();
            // A fingerprint only selects candidates; equality still checks the actual file.
            match bucket.iter().find(|r| r.same_file(a)) {
                Some(r) => {
                    map.insert(a.id, r.id);
                    if let Some(proxy) = &a.proxy
                        && r.proxy.is_none()
                        && (r.storage == Storage::Linked || r.data.is_empty())
                    {
                        proxies.push((r.id, proxy.clone()));
                    }
                }
                None => bucket.push(a),
            }
        }
        for (id, proxy) in proxies {
            if let Some(a) = self.assets.get_mut(&id).filter(|a| a.proxy.is_none()) {
                Arc::make_mut(a).proxy = Some(proxy);
            }
        }
        self.remap_assets(&map);
        self.assets.retain(|id, _| !map.contains_key(id));
        map.len()
    }

    /// Merge duplicate assets and drop the ones nothing references (what a saved file holds).
    pub fn compact_assets(&mut self) {
        self.merge_duplicate_assets();
        let used = self.used_assets();
        self.assets.retain(|id, _| used.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Graphic, ItemId, LayerId, Shape, StoryId};
    use designcraft_geom::{Affine, Rect, shapes};

    fn asset(id: u64, data: &[u8]) -> Asset {
        Asset {
            id: AssetId(id),
            name: "p.png".into(),
            mime: "image/png".into(),
            data: crate::AssetData::embedded(data.to_vec()),
            ..Default::default()
        }
    }

    #[test]
    fn equal_size_assets_keep_distinct_contents_and_merge_exact_copies() {
        let mut d = Document::new(&Default::default());
        for id in 1..=256u64 {
            let mut bytes = vec![42; 1024];
            bytes[1016..].copy_from_slice(&id.to_le_bytes());
            d.assets.insert(AssetId(id), Arc::new(asset(id, &bytes)));
            d.assets.insert(AssetId(id + 256), Arc::new(asset(id + 256, &bytes)));
        }
        assert_eq!(d.merge_duplicate_assets(), 256);
        assert_eq!(d.assets.len(), 256);
        for id in 1..=256u64 {
            assert_eq!(d.assets[&AssetId(id)].data.embedded_bytes().unwrap()[1016..], id.to_le_bytes());
        }
    }

    #[test]
    fn compaction_preserves_asset_identity_and_missing_data_rules() {
        let mut d = Document::new(&Default::default());
        let mut cases = vec![asset(1, b"same"), asset(2, b"same"), asset(3, b"same"), asset(4, b"same")];
        cases[1].mime = "application/pdf".into();
        cases[2].page = 1;
        cases[3].link = Some("/linked.png".into());
        cases.extend([asset(5, b""), asset(6, b""), asset(7, b""), asset(8, b"")]);
        cases[6].link = Some("/missing.png".into());
        cases[7].link = Some("/missing.png".into());
        for a in cases {
            d.assets.insert(a.id, Arc::new(a));
        }
        assert_eq!(d.merge_duplicate_assets(), 1);
        assert_eq!(d.assets.keys().copied().collect::<Vec<_>>(), (1..=7).map(AssetId).collect::<Vec<_>>());
    }

    /// A link nothing was read from keeps a preview any of its merged assets had, its own first. A
    /// graphic the document holds needs none, and one linked elsewhere gets none.
    #[test]
    fn merged_assets_keep_the_preview_one_of_them_has() {
        let mut d = Document::new(&Default::default());
        let proxy = |tone: u8| crate::Proxy { mime: "image/png".into(), pixels: (1, 1), data: crate::AssetData::embedded(vec![tone]) };
        let linked = |id, path: &str, data: &[u8], tone: Option<u8>| Asset { link: Some(path.into()), proxy: tone.map(proxy), ..asset(id, data) };
        for a in [
            linked(1, "/bare.png", b"", None),
            linked(2, "/bare.png", b"", Some(2)),
            linked(3, "/own.png", b"", Some(3)),
            linked(4, "/own.png", b"", Some(4)),
            linked(5, "/held.png", b"held", None),
            linked(6, "/held.png", b"held", Some(6)),
            linked(7, "/other.png", b"", None),
        ] {
            d.assets.insert(a.id, Arc::new(a));
        }
        assert_eq!(d.merge_duplicate_assets(), 3);
        let tone = |id| d.assets[&AssetId(id)].proxy.as_ref().and_then(|p| p.data.embedded_bytes()).map(|b| b[0]);
        assert_eq!([1, 3, 5, 7].map(tone), [Some(2), Some(3), None, None]);
        assert!(d.assets[&AssetId(1)].data.is_empty(), "the preview doesn't pass for the file");
    }

    /// Two crops of one PDF page are two assets: merging them would show one crop in both frames.
    #[test]
    fn pdf_assets_with_different_crops_stay_apart() {
        let mut d = Document::new(&Default::default());
        let pdf = |id: u64, pdf_crop: crate::PdfCrop| Asset { mime: "application/pdf".into(), pdf_crop, ..asset(id, b"%PDF-") };
        let crop = d.add_asset(pdf(1, crate::PdfCrop::Crop));
        let trim = d.add_asset(pdf(2, crate::PdfCrop::Trim));
        assert_ne!(crop, trim);
        assert_eq!(d.add_asset(pdf(3, crate::PdfCrop::Trim)), trim);
        assert_eq!(d.merge_duplicate_assets(), 0);
        assert_eq!(d.assets.len(), 2);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    #[ignore = "manual bounded timing comparison; no timing assertion"]
    fn equal_size_assets_timing() {
        for count in [500, 1000, 2000] {
            let mut d = Document::new(&Default::default());
            for id in 1..=count as u64 {
                let mut bytes = vec![42; 8192];
                bytes[8184..].copy_from_slice(&id.to_le_bytes());
                d.assets.insert(AssetId(id), Arc::new(asset(id, &bytes)));
            }
            let start = std::time::Instant::now();
            assert_eq!(d.merge_duplicate_assets(), 0);
            eprintln!("{count} distinct 8 KiB assets: {:?}", start.elapsed());
        }
    }

    fn graphic_item(id: u64, asset: u64, crop: f64) -> Item {
        let mut it = Item::new(ItemId(id), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        it.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(asset),
            size: (10.0, 10.0),
            xf: Affine::translate((crop, 0.0)),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [crop; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        it
    }

    #[test]
    fn identical_files_share_one_asset() {
        let mut d = Document::new(&Default::default());
        let a = d.add_asset(asset(1, b"same"));
        let b = d.add_asset(asset(2, b"same"));
        let c = d.add_asset(asset(3, b"diff"));
        let p = d.add_asset(Asset { page: 1, ..asset(4, b"same") });
        // One PDF page shown with two crop boxes: two assets (the box is the asset's).
        let pdf = |id, pdf_crop| Asset { mime: "application/pdf".into(), pdf_crop, ..asset(id, b"%PDF") };
        let crop = d.add_asset(pdf(9, crate::PdfCrop::Crop));
        let art = d.add_asset(pdf(10, crate::PdfCrop::Art));
        assert_ne!(crop, art);
        assert_eq!(d.add_asset(pdf(11, crate::PdfCrop::Art)), art);
        d.assets.retain(|id, _| ![crop, art].contains(id));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, p);
        assert_eq!(d.assets.len(), 3);
        // Unreadable links match by path only.
        let m1 = d.add_asset(Asset { link: Some("/m/1.png".into()), ..asset(5, b"") });
        let m2 = d.add_asset(Asset { link: Some("/m/2.png".into()), ..asset(6, b"") });
        let m3 = d.add_asset(asset(7, b""));
        let m4 = d.add_asset(asset(8, b""));
        assert_ne!(m1, m2);
        assert_ne!(m3, m4);
    }

    /// The index dedupes exactly as the scan does, and skips empty unlinked assets.
    #[test]
    fn indexed_insert_matches_scanning_insert() {
        let linked = |id, path: &str, data: &[u8]| Asset { link: Some(path.into()), ..asset(id, data) };
        let cases = vec![
            asset(1, b"same"),
            asset(2, b"same"),
            asset(3, b"diff"),
            Asset { page: 1, ..asset(4, b"same") },
            linked(5, "/p/a.png", b"same"),
            linked(6, "/q/b.png", b"same"),
            linked(7, "/p/a.png", b"same"),
            linked(8, "/m/1.png", b""),
            linked(9, "/m/1.png", b""),
            asset(10, b""),
            asset(11, b""),
        ];
        let mut scanned = BTreeMap::new();
        let mut indexed = BTreeMap::new();
        let mut index = AssetIndex::new();
        for a in cases {
            let s = insert_asset(&mut scanned, a.clone());
            let i = index.insert_asset(&mut indexed, a);
            assert_eq!(s, i);
        }
        assert_eq!(scanned.keys().collect::<Vec<_>>(), indexed.keys().collect::<Vec<_>>());
        assert!(
            Arc::ptr_eq(indexed[&AssetId(5)].data.embedded_bytes().unwrap(), indexed[&AssetId(6)].data.embedded_bytes().unwrap()),
            "identical bytes share one buffer"
        );
    }

    /// Many empty unlinked placements (graphics with neither bytes nor a link) insert without
    /// comparing against each other.
    #[test]
    fn many_empty_unlinked_assets_insert_quickly() {
        let mut assets = BTreeMap::new();
        let mut index = AssetIndex::new();
        for id in 1..=200_000u64 {
            assert_eq!(insert_asset(&mut assets, asset(id, b"")), AssetId(id));
        }
        assert_eq!(assets.len(), 200_000);
        let mut indexed = BTreeMap::new();
        for id in 1..=20_000u64 {
            let mut bytes = vec![7; 64];
            bytes[56..].copy_from_slice(&id.to_le_bytes());
            assert_eq!(index.insert_asset(&mut indexed, asset(id, &bytes)), AssetId(id));
        }
        assert_eq!(indexed.len(), 20_000);
    }

    /// Without a link the name is all that tells two copies of a file apart.
    #[test]
    fn unlinked_files_with_different_names_stay_separate_assets() {
        let named = |id, name: &str| Asset { name: name.into(), ..asset(id, b"same") };
        let mut d = Document::new(&Default::default());
        let a = d.add_asset(named(1, "a.svg"));
        let b = d.add_asset(named(2, "b.svg"));
        assert_ne!(a, b);
        assert_eq!(d.add_asset(named(3, "b.svg")), b, "the same file placed again");
        assert_eq!(d.merge_duplicate_assets(), 0);
        assert_eq!(d.assets[&a].name, "a.svg");
        assert_eq!(d.assets[&b].name, "b.svg");
        assert!(
            Arc::ptr_eq(d.assets[&a].data.embedded_bytes().unwrap(), d.assets[&b].data.embedded_bytes().unwrap()),
            "identical bytes share one buffer"
        );

        let mut indexed = BTreeMap::new();
        let mut index = AssetIndex::new();
        assert_eq!(index.insert_asset(&mut indexed, named(1, "a.svg")), AssetId(1));
        assert_eq!(index.insert_asset(&mut indexed, named(2, "b.svg")), AssetId(2));
        assert_eq!(index.insert_asset(&mut indexed, named(3, "b.svg")), AssetId(2));
    }

    #[test]
    fn files_at_different_paths_stay_separate_assets() {
        let mut d = Document::new(&Default::default());
        let linked = |id, path: &str| Asset { link: Some(path.into()), ..asset(id, b"same") };
        let embedded = d.add_asset(asset(1, b"same"));
        let a = d.add_asset(linked(2, "/p/a.png"));
        let b = d.add_asset(linked(3, "/q/b.png"));
        assert_eq!(d.add_asset(linked(4, "/p/a.png")), a, "the same path placed again");
        assert_eq!(d.assets.len(), 3);
        assert!(embedded != a && a != b && embedded != b);
        assert_eq!(d.assets[&embedded].link, None);
        assert_eq!(d.assets[&b].link.as_deref(), Some("/q/b.png"));
        assert!(
            Arc::ptr_eq(d.assets[&a].data.embedded_bytes().unwrap(), d.assets[&b].data.embedded_bytes().unwrap()),
            "identical bytes share one buffer"
        );
    }

    #[test]
    fn compaction_merges_duplicates_and_drops_unused_assets() {
        let mut d = Document::new(&Default::default());
        for (id, data) in [(1, b"one"), (2, b"one"), (3, b"two"), (4, b"old")] {
            d.assets.insert(AssetId(id), Arc::new(asset(id, data)));
        }
        let sp = Arc::make_mut(d.spreads.first_mut().unwrap());
        sp.items.push(Arc::new(graphic_item(10, 1, 1.0)));
        sp.items.push(Arc::new(graphic_item(11, 2, 2.0)));
        // A graphic cell and an anchored object in a story.
        let mut st = Story::new(StoryId(20));
        st.objects.push(Arc::new(crate::AnchoredObject::new(graphic_item(12, 3, 3.0), Default::default())));
        d.stories.insert(StoryId(20), Arc::new(st));
        assert_eq!(d.used_assets(), [1, 2, 3].map(AssetId).into_iter().collect());

        d.compact_assets();
        assert_eq!(d.assets.keys().copied().collect::<Vec<_>>(), vec![AssetId(1), AssetId(3)]);
        let crops: Vec<(AssetId, f64)> = d.spreads[0].items.iter().filter_map(|i| i.graphic().map(|g| (g.asset, g.crop[0]))).collect();
        assert_eq!(crops, vec![(AssetId(1), 1.0), (AssetId(1), 2.0)]);
    }

    /// A group holding `first` nested past [`MAX_DEPTH`] and a shallow graphic of asset 1 after it.
    fn deep_then_shallow(first: u64) -> Document {
        let mut d = Document::new(&Default::default());
        let group = |id: u64, kid: Item| {
            let mut g = Item::new(ItemId(id), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
            g.content = Content::Group { items: vec![Arc::new(kid)] };
            g
        };
        let with_options = |mut it: Item| {
            if let Content::Graphic(g) = &mut it.content {
                g.layer_options = Some(Default::default());
            }
            it
        };
        let mut deep = with_options(graphic_item(100, first, 0.0));
        for k in 0..MAX_DEPTH as u64 + 2 {
            deep = group(200 + k, deep);
        }
        let mut root = group(10, deep);
        root.children_mut().unwrap().push(Arc::new(with_options(graphic_item(11, 1, 0.0))));
        Arc::make_mut(d.spreads.first_mut().unwrap()).items.push(Arc::new(root));
        d
    }

    fn shallow(d: &Document) -> &Graphic {
        d.spreads[0].items[0].children()[1].graphic().unwrap()
    }

    /// A reference nested too deeply to visit doesn't hide its shallow siblings.
    #[test]
    fn a_too_deep_branch_does_not_hide_its_siblings() {
        let mut d = deep_then_shallow(2);
        d.remap_assets(&HashMap::from([(AssetId(1), AssetId(3))]));
        assert_eq!(shallow(&d).asset, AssetId(3));
    }

    /// Layer options that can't all be reached are left as they were, and the caller is told.
    #[test]
    fn dropping_layer_options_past_the_depth_limit_reports_it() {
        let mut d = deep_then_shallow(1);
        assert!(!d.drop_layer_options(&BTreeSet::from([AssetId(1)])));
        assert!(shallow(&d).layer_options.is_some(), "nothing changes when some can't be reached");
    }

    /// A branch too deep to visit that holds another asset doesn't stop the drop.
    #[test]
    fn a_too_deep_branch_of_another_asset_doesnt_stop_dropping() {
        let mut d = deep_then_shallow(2);
        assert!(d.drop_layer_options(&BTreeSet::from([AssetId(1)])));
        assert!(shallow(&d).layer_options.is_none());
    }
}
