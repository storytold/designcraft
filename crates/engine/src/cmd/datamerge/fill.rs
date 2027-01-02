//! Fill one data-merge record into a document, and copy template items for later records.
//!
//! Placeholders are addressed through an id map so each record's copy can be filled from the
//! unfilled template. A placeholder whose frame or story is not in the map is left as it is.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use designcraft_doc::{
    AnchorPosition, AnchoredObject, Asset, AssetId, Content, DataField, DataFieldKind, Fill, Fitting, Graphic, Hyperlink, HyperlinkDest,
    HyperlinkSource, Item, ItemId, MergeOptions, OBJECT_MARK, PlaceholderAnchor, PlaceholderRole, Shape, SpreadRef, Story, StoryId,
};
use designcraft_geom::{Affine, Rect, Vec2, shapes};

use super::parse::image_candidates;
use crate::EngineError;

#[derive(Clone, Debug, Default)]
pub struct Maps {
    pub items: HashMap<ItemId, ItemId>,
    pub stories: HashMap<StoryId, StoryId>,
    /// Each source text frame's place in its story's thread, for the stories copied so far.
    source_ranks: HashMap<ItemId, usize>,
    /// The same place, by the id of the frame's copy.
    frame_ranks: HashMap<ItemId, usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MissingImage {
    pub record: u32,
    pub field: String,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct FillReport {
    pub missing: Vec<MissingImage>,
    pub warnings: Vec<String>,
}

/// Document-spread items and their stories, each mapped to itself.
pub fn identity_map(doc: &designcraft_doc::Document) -> Maps {
    let mut maps = Maps::default();
    for sp in &doc.spreads {
        for it in &sp.items {
            it.walk(&mut |i| {
                maps.items.insert(i.id, i.id);
                if let Content::Text(tf) = &i.content {
                    maps.stories.insert(tf.story, tf.story);
                }
            });
        }
    }
    maps
}

/// Deep-copy one top-level item. Children stay in their own space; only this item is translated.
pub fn copy_item(
    dst: &mut designcraft_doc::Document,
    src: &designcraft_doc::Document,
    it: &Item,
    to: SpreadRef,
    off: Vec2,
    maps: &mut Maps,
) -> Result<(), EngineError> {
    let mut copy = it.clone();
    copy.xf = Affine::translate(off) * copy.xf;
    renumber(dst, src, &mut copy, maps);
    if dst.layer(copy.layer).is_none() {
        copy.layer = dst.default_layer();
    }
    dst.insert_item(to, copy, None)?;
    Ok(())
}

fn renumber(dst: &mut designcraft_doc::Document, src: &designcraft_doc::Document, it: &mut Item, maps: &mut Maps) {
    renumber_in(dst, src, it, maps, true);
}

/// `adopt` is false inside a story copy, whose asset references the copy has already adopted.
fn renumber_in(dst: &mut designcraft_doc::Document, src: &designcraft_doc::Document, it: &mut Item, maps: &mut Maps, adopt: bool) {
    let old = it.id;
    let new_id = ItemId(dst.alloc());
    maps.items.insert(old, new_id);
    it.id = new_id;
    if adopt
        && let Some(m) = it.media.as_mut()
        && let Some(p) = m.poster
    {
        m.poster = dst.adopt_asset(src, p).or(Some(p));
    }
    match &mut it.content {
        Content::Text(tf) => {
            let new_sid = if let Some(n) = maps.stories.get(&tf.story) {
                *n
            } else {
                let n = StoryId(dst.alloc());
                let mut st = src.story(tf.story).cloned().unwrap_or_else(|| Story::new(n));
                st.id = n;
                let mut assets = HashMap::new();
                for a in designcraft_doc::story_asset_refs(&st) {
                    if let Some(na) = dst.adopt_asset(src, a)
                        && na != a
                    {
                        assets.insert(a, na);
                    }
                }
                designcraft_doc::remap_story_assets(&mut st, &assets);
                maps.source_ranks.extend(st.frames.iter().enumerate().map(|(i, f)| (*f, i)));
                st.frames.clear();
                // Mapped first: the map is the seen-set that stops story recursion.
                maps.stories.insert(tf.story, n);
                renumber_anchored(dst, src, &mut st, maps);
                dst.stories.insert(n, Arc::new(st));
                n
            };
            tf.story = new_sid;
            // Frames are copied in page and nesting order, which can differ from the thread order:
            // each copy goes where its source frame is in the source story's thread.
            let rank = maps.source_ranks.get(&old).copied().unwrap_or(usize::MAX);
            maps.frame_ranks.insert(new_id, rank);
            if let Some(st) = dst.story_mut(new_sid) {
                let at = st.frames.partition_point(|f| maps.frame_ranks.get(f).is_some_and(|r| *r <= rank));
                st.frames.insert(at, new_id);
            }
        }
        Content::Graphic(g) => {
            if adopt && let Some(a) = dst.adopt_asset(src, g.asset) {
                g.asset = a;
            }
        }
        Content::Group { items } => {
            for child in items.iter_mut() {
                renumber_in(dst, src, Arc::make_mut(child), maps, adopt);
            }
        }
        Content::Unassigned => {}
    }
}

/// Fresh ids for the objects anchored in story copy `st`, its table cells, footnotes and endnotes, and
/// the cells and notes inside those at any depth (#1522). The texts are walked with a stack, so a deeply
/// nested file can't exhaust the call stack.
fn renumber_anchored(dst: &mut designcraft_doc::Document, src: &designcraft_doc::Document, st: &mut Story, maps: &mut Maps) {
    let mut ids = HashMap::new();
    let mut texts = vec![&mut *st];
    while let Some(t) = texts.pop() {
        let Story { objects, tables, notes, endnotes, .. } = t;
        for o in objects.iter_mut() {
            let obj = Arc::make_mut(o);
            let old = obj.item.id;
            renumber_in(dst, src, &mut obj.item, maps, false);
            ids.insert(old, obj.item.id);
        }
        for table in tables.values_mut() {
            texts.extend(Arc::make_mut(table).cells.iter_mut().map(|c| &mut c.text));
        }
        texts.extend(notes.iter_mut().chain(endnotes.iter_mut()).map(|n| &mut Arc::make_mut(n).text));
    }
    let mut texts = vec![st];
    while let Some(text) = texts.pop() {
        let Story { objects, tables, notes, endnotes, .. } = text;
        for object in objects {
            let object = Arc::make_mut(object);
            object.caption_id = object.caption_id.and_then(|id| ids.get(&id).copied());
        }
        for table in tables.values_mut() {
            texts.extend(Arc::make_mut(table).cells.iter_mut().map(|cell| &mut cell.text));
        }
        texts.extend(notes.iter_mut().chain(endnotes.iter_mut()).map(|note| &mut Arc::make_mut(note).text));
    }
}

struct Rep {
    story: StoryId,
    start: usize,
    end: usize,
    text: String,
    /// An inline image that takes the range's place; `text` is then its object mark.
    object: Option<AnchoredObject>,
    /// The record's cell is blank. An image that is not found has no `text` either, but is not blank.
    blank: bool,
}

/// An image field at a text range: the placed image goes into the text in the marker's place.
struct InlineImage {
    story: StoryId,
    start: usize,
    end: usize,
    field: String,
}

/// Where `fill_row` looks for linked images: the merge options and the two search folders.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub options: &'a MergeOptions,
    pub data_dir: Option<&'a Path>,
    pub doc_dir: Option<&'a Path>,
    /// Images this merge has already read, by the path they resolved to.
    ///
    /// Every record used to stat and read its image again, so a 100,000-row sheet naming the same
    /// file read it 100,000 times -- up to 256 MiB each, around 25 TB of I/O for one merge
    /// (#1595). Shared by `&`, so the cache is behind a `RefCell`.
    pub images: &'a ImageCache,
}

/// Image files read during one merge: the bytes by path, and the total read so far.
#[derive(Default)]
pub struct ImageCache {
    inner: std::cell::RefCell<ImageCacheInner>,
}

#[derive(Default)]
struct ImageCacheInner {
    files: std::collections::HashMap<PathBuf, designcraft_doc::AssetData>,
    bytes: usize,
}

/// Bytes of distinct image files one merge keeps. Past this the cache stops growing and files are
/// read as before, so a merge over many large images is slow rather than out of memory.
const MAX_CACHED_IMAGE_BYTES: usize = 256 << 20;

impl ImageCache {
    /// The bytes of `path`, reading it once per merge. `read` is called only on a miss.
    fn get_or_read(&self, path: &Path, read: impl FnOnce() -> Option<Vec<u8>>) -> Option<designcraft_doc::AssetData> {
        if let Some(found) = self.inner.borrow().files.get(path) {
            return Some(found.clone());
        }
        let bytes = read()?;
        let len = bytes.len();
        let bytes = designcraft_doc::AssetData::embedded(bytes);
        let mut inner = self.inner.borrow_mut();
        if inner.bytes.saturating_add(len) <= MAX_CACHED_IMAGE_BYTES {
            inner.bytes = inner.bytes.saturating_add(len);
            inner.files.insert(path.to_path_buf(), bytes.clone());
        }
        Some(bytes)
    }
}

/// Replacements and hyperlinks collected while walking the placeholders of one record.
#[derive(Default)]
struct Pending {
    reps: Vec<Rep>,
    images: Vec<InlineImage>,
    links: Vec<(PlaceholderAnchor, HyperlinkDest, String)>,
    parent: bool,
    report: FillReport,
}

/// Fill `row` (0-based) into the items `maps` points at. `record` is the 1-based source row.
pub fn fill_row(
    doc: &mut designcraft_doc::Document,
    fields: &[DataField],
    row: &[String],
    record: u32,
    maps: &Maps,
    sources: &Sources,
) -> FillReport {
    let mut pending = Pending::default();
    let placeholders = doc.data_merge.placeholders.clone();
    for ph in &placeholders {
        if !fields.iter().any(|f| f.name == ph.field) {
            continue;
        }
        let cell = cell_of(fields, row, &ph.field);
        match &ph.anchor {
            PlaceholderAnchor::Text { story, start, end } => plan_text(doc, maps, ph, (*story, *start, *end), cell, &mut pending),
            PlaceholderAnchor::Item { .. } => plan_item(doc, maps, ph, cell, record, sources, &mut pending),
        }
    }
    let Pending { mut reps, mut images, mut links, parent, mut report } = pending;
    typed_reps(doc, fields, row, maps, &placeholders, &mut reps, &mut images);
    for InlineImage { story, start, end, field } in images {
        let cell = cell_of(fields, row, &field);
        let object = inline_image(doc, story, &field, cell, record, sources, &mut report);
        let text = if object.is_some() { OBJECT_MARK.to_string() } else { String::new() };
        reps.push(Rep { story, start, end, text, object, blank: is_blank(cell) });
    }
    let drop_blank = sources.options.remove_blank_lines;
    if drop_blank {
        drop_blank_paras(doc, &mut reps, &mut links);
    }
    apply_reps(doc, &reps);
    fill_nested_markers(doc, fields, row, maps, drop_blank);
    for (anchor, dest, field) in links {
        let anchor = match anchor {
            PlaceholderAnchor::Text { story, start, end } => {
                let (start, end) = adjust_range(story, start, end, &reps);
                PlaceholderAnchor::Text { story, start, end }
            }
            other => other,
        };
        if !create_link(doc, anchor, dest) {
            report.warnings.push(format!("Record {record}, field {field}: the hyperlink could not be created."));
        }
    }
    if parent {
        report.warnings.push("A parent-page placeholder was left unfilled.".into());
    }
    report
}

fn plan_text(
    doc: &designcraft_doc::Document,
    maps: &Maps,
    ph: &designcraft_doc::Placeholder,
    (story, start, end): (StoryId, usize, usize),
    cell: &str,
    pending: &mut Pending,
) {
    let Some(&mapped) = maps.stories.get(&story) else {
        if anchor_is_parent(doc, &ph.anchor) {
            pending.parent = true;
        }
        return;
    };
    match ph.role {
        PlaceholderRole::Text => {
            pending.reps.push(Rep { story: mapped, start, end, text: merged_text(cell).into_owned(), object: None, blank: is_blank(cell) });
        }
        PlaceholderRole::Image => pending.images.push(InlineImage { story: mapped, start, end, field: ph.field.clone() }),
        PlaceholderRole::Hyperlink => {
            if let Some(dest) = classify_link(cell) {
                pending.links.push((PlaceholderAnchor::Text { story: mapped, start, end }, dest, ph.field.clone()));
            }
        }
        PlaceholderRole::Qr => {}
    }
}

fn plan_item(
    doc: &mut designcraft_doc::Document,
    maps: &Maps,
    ph: &designcraft_doc::Placeholder,
    cell: &str,
    record: u32,
    sources: &Sources,
    pending: &mut Pending,
) {
    let PlaceholderAnchor::Item { id } = &ph.anchor else { return };
    let Some(&mapped) = maps.items.get(id) else {
        if anchor_is_parent(doc, &ph.anchor) {
            pending.parent = true;
        }
        return;
    };
    match ph.role {
        PlaceholderRole::Image => place_image(doc, mapped, &ph.field, cell, record, sources, &mut pending.report),
        PlaceholderRole::Qr => place_qr(doc, mapped, &ph.field, cell, record, &mut pending.report),
        PlaceholderRole::Hyperlink => {
            if let Some(dest) = classify_link(cell) {
                pending.links.push((PlaceholderAnchor::Item { id: mapped }, dest, ph.field.clone()));
            }
        }
        PlaceholderRole::Text => {}
    }
}

fn typed_reps(
    doc: &designcraft_doc::Document,
    fields: &[DataField],
    row: &[String],
    maps: &Maps,
    placeholders: &[designcraft_doc::Placeholder],
    reps: &mut Vec<Rep>,
    images: &mut Vec<InlineImage>,
) {
    let mut stories: Vec<(StoryId, StoryId)> = maps.stories.iter().map(|(a, b)| (*a, *b)).collect();
    stories.sort_by_key(|(a, _)| a.0);
    stories.dedup();
    for (original, mapped) in stories {
        let Some(st) = doc.story(mapped) else { continue };
        let covers: Vec<(usize, usize)> = placeholders
            .iter()
            .filter_map(|ph| match (&ph.role, &ph.anchor) {
                (PlaceholderRole::Text | PlaceholderRole::Image, PlaceholderAnchor::Text { story, start, end }) if *story == original => {
                    Some((*start, *end))
                }
                _ => None,
            })
            .collect();
        for (start, end, name) in find_markers(&st.text) {
            if covers.iter().any(|(a, b)| start < *b && end > *a) {
                continue;
            }
            let Some(field) = fields.iter().find(|f| f.name == name) else { continue };
            if field.kind == DataFieldKind::Image {
                images.push(InlineImage { story: mapped, start, end, field: name });
                continue;
            }
            let cell = cell_of(fields, row, &name);
            reps.push(Rep { story: mapped, start, end, text: merged_text(cell).into_owned(), object: None, blank: is_blank(cell) });
        }
    }
}

/// How deep the merge follows texts inside texts (a table in a cell of a table, a note in a cell).
/// Documents don't come anywhere near it; a file that goes deeper is filled down to here instead of
/// exhausting the stack.
pub(super) const MAX_NESTED_DEPTH: usize = 32;

/// The `<<Field>>` markers in the table cells, footnotes and endnotes of the stories being filled.
/// Those texts are stories inside their story, which no placeholder can name and `typed_reps`
/// doesn't read, so a field in a table was left as its marker (#2315). A story, table or note is
/// copied only when something inside it holds a marker of a known field.
fn fill_nested_markers(doc: &mut designcraft_doc::Document, fields: &[DataField], row: &[String], maps: &Maps, drop_blank: bool) {
    let mut mapped: Vec<StoryId> = maps.stories.values().copied().collect();
    mapped.sort();
    mapped.dedup();
    for sid in mapped {
        if !doc.story(sid).is_some_and(|st| inner_has(st, fields, 0)) {
            continue;
        }
        let Some(st) = doc.story_mut(sid) else { continue };
        fill_inner(st, fields, row, drop_blank, 0);
    }
}

/// Whether `doc` has any anchored placeholder or typed `<<Field>>` marker (including inside
/// tables, footnotes, and endnotes) matching a field in `fields`.
pub(super) fn doc_references_any_field(doc: &designcraft_doc::Document, fields: &[DataField]) -> bool {
    doc.data_merge.placeholders.iter().any(|ph| fields.iter().any(|f| f.name == ph.field))
        || doc.stories.values().any(|st| own_has(st, fields) || inner_has(st, fields, 0))
}

/// Whether `st`'s own text holds a marker of a known field.
fn own_has(st: &Story, fields: &[DataField]) -> bool {
    find_markers(&st.text).iter().any(|(_, _, name)| fields.iter().any(|f| f.name == *name))
}

/// Whether a text inside `st` (a table cell, footnote or endnote, or one inside those), not `st`'s
/// own text, holds a marker of a known field.
fn inner_has(st: &Story, fields: &[DataField], depth: usize) -> bool {
    if depth >= MAX_NESTED_DEPTH {
        return false;
    }
    let holds = |t: &Story| own_has(t, fields) || inner_has(t, fields, depth + 1);
    st.tables.values().any(|t| t.cells.iter().any(|c| holds(&c.text))) || st.notes.iter().chain(&st.endnotes).any(|n| holds(&n.text))
}

/// Fill the known fields' markers in the texts inside `st`, not in its own text.
fn fill_inner(st: &mut Story, fields: &[DataField], row: &[String], drop_blank: bool, depth: usize) {
    if depth >= MAX_NESTED_DEPTH {
        return;
    }
    let holds = |t: &Story| own_has(t, fields) || inner_has(t, fields, depth + 1);
    for t in st.tables.values_mut() {
        if t.cells.iter().any(|c| holds(&c.text)) {
            for c in &mut Arc::make_mut(t).cells {
                fill_own(&mut c.text, fields, row, drop_blank);
                fill_inner(&mut c.text, fields, row, drop_blank, depth + 1);
            }
        }
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if holds(&n.text) {
            let n = Arc::make_mut(n);
            fill_own(&mut n.text, fields, row, drop_blank);
            fill_inner(&mut n.text, fields, row, drop_blank, depth + 1);
        }
    }
}

/// Count markers in nested text to match the merge's depth limit.
pub(super) fn count_nested_markers(st: &Story, counts: &mut HashMap<String, usize>, depth: usize) {
    if depth >= MAX_NESTED_DEPTH {
        return;
    }
    let mut count = |inner: &Story| {
        for (_, _, name) in find_markers(&inner.text) {
            *counts.entry(name).or_default() += 1;
        }
        count_nested_markers(inner, counts, depth + 1);
    };
    for table in st.tables.values() {
        for cell in &table.cells {
            count(&cell.text);
        }
    }
    for note in st.notes.iter().chain(st.endnotes.iter()) {
        count(&note.text);
    }
}
/// Replace the markers of known fields in `st`'s own text with the record's values. With
/// `drop_blank`, the paragraphs the record leaves blank are taken out first.
fn fill_own(st: &mut Story, fields: &[DataField], row: &[String], drop_blank: bool) {
    let known = |st: &Story| -> Vec<(usize, usize, String)> {
        find_markers(&st.text).into_iter().filter(|(_, _, name)| fields.iter().any(|f| f.name == *name)).collect()
    };
    let mut found = known(st);
    if drop_blank {
        let spans = found.iter().map(|(start, end, name)| (*start..*end, is_blank(cell_of(fields, row, name)))).collect();
        if !cut_blank_paras(st, spans).is_empty() {
            found = known(st);
        }
    }
    for (start, end, name) in found.into_iter().rev() {
        st.replace(start..end, &merged_text(cell_of(fields, row, &name)));
    }
}

/// A story uses LF as its paragraph separator. Keep the line breaks without inserting CR glyphs.
fn merged_text(cell: &str) -> Cow<'_, str> {
    if cell.contains('\r') { Cow::Owned(cell.replace("\r\n", "\n").replace('\r', "\n")) } else { Cow::Borrowed(cell) }
}

pub(super) fn find_markers(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    // The next `>>` at or after the `<<` being looked at: found once, kept until passed, so the
    // text is scanned once however many `<<` it holds (not again from every one of them).
    let mut close: Option<usize> = Some(0);
    while i < text.len() {
        if text[i..].starts_with("<<") {
            if close.is_some_and(|c| c < i + 2) {
                close = text[i + 2..].find(">>").map(|rel| i + 2 + rel);
            }
            let Some(c) = close else { break };
            let name = &text[i + 2..c];
            if !name.is_empty() && !name.contains(['<', '>', '\n']) {
                let end = c + 2;
                out.push((i, end, name.to_string()));
                i = end;
                continue;
            }
        }
        i += text[i..].chars().next().map(char::len_utf8).unwrap_or(1);
    }
    out
}

fn apply_reps(doc: &mut designcraft_doc::Document, reps: &[Rep]) {
    let mut stories: Vec<StoryId> = reps.iter().map(|r| r.story).collect();
    stories.sort();
    stories.dedup();
    for sid in stories {
        let mut mine: Vec<&Rep> = reps.iter().filter(|r| r.story == sid).collect();
        mine.sort_by_key(|r| std::cmp::Reverse(r.start));
        let Some(st) = doc.story_mut(sid) else { continue };
        for r in mine {
            if r.start <= r.end && r.end <= st.text.len() {
                st.replace(r.start..r.end, &r.text);
                // The replacement made a blank object for its mark; the image takes that slot.
                if let Some(obj) = &r.object
                    && st.text.get(r.start..).is_some_and(|t| t.starts_with(OBJECT_MARK))
                {
                    let k = st.text[..r.start].matches(OBJECT_MARK).count();
                    if let Some(slot) = st.objects.get_mut(k) {
                        *slot = Arc::new(obj.clone());
                    }
                }
            }
        }
    }
}

/// Whether a cell has nothing to show: it is empty or only white space, line breaks included.
fn is_blank(cell: &str) -> bool {
    cell.chars().all(char::is_whitespace)
}

/// Neighbouring paragraphs taken out of a text, in the offsets of the text before any cut.
struct Cut {
    /// From the start of the first paragraph to the end of the last, without its return.
    paras: Range<usize>,
    /// What was deleted: `paras` with the return after it, or the one before it at the end of the text.
    deleted: Range<usize>,
}

/// Take the paragraphs this record leaves blank out of the stories before they are filled: the
/// replacements, the links and the document's hyperlinks all hold the template's offsets here.
fn drop_blank_paras(doc: &mut designcraft_doc::Document, reps: &mut Vec<Rep>, links: &mut Vec<(PlaceholderAnchor, HyperlinkDest, String)>) {
    let mut stories: Vec<StoryId> = reps.iter().filter(|r| r.blank).map(|r| r.story).collect();
    stories.sort();
    stories.dedup();
    // The first record fills the template's own stories, and the later records still read the
    // template's offsets from the placeholders: those must not move with the first record's text.
    let placeholders = std::mem::take(&mut doc.data_merge.placeholders);
    for sid in stories {
        let Some(st) = doc.story_mut(sid) else { continue };
        let fields = reps.iter().filter(|r| r.story == sid).map(|r| (r.start..r.end, r.blank)).collect();
        // Last first, so the offsets before each cut still hold.
        for Cut { paras, deleted } in cut_blank_paras(st, fields).into_iter().rev() {
            doc.adjust_text_ranges(sid, deleted.clone(), 0);
            reps.retain(|r| r.story != sid || r.start < paras.start || r.end > paras.end);
            for r in reps.iter_mut().filter(|r| r.story == sid && r.start >= deleted.end) {
                r.start = r.start.saturating_sub(deleted.len());
                r.end = r.end.saturating_sub(deleted.len());
            }
            links.retain_mut(|(anchor, _, _)| {
                let PlaceholderAnchor::Text { story, start, end } = anchor else { return true };
                if *story != sid {
                    return true;
                }
                // A link over nothing but dropped text goes with it.
                let Some(moved) = designcraft_doc::Document::remap_range(deleted.clone(), 0, *start, *end) else { return false };
                (*start, *end) = moved;
                true
            });
        }
    }
    doc.data_merge.placeholders = placeholders;
}

/// Delete the paragraphs of `st` that hold at least one of `fields` (its range, and whether its
/// value is blank), none of them with a value, and only white space beside them. Neighbours go in
/// one deletion, and the paragraphs that stay keep their formats. Returns the cuts in text order.
fn cut_blank_paras(st: &mut Story, mut fields: Vec<(Range<usize>, bool)>) -> Vec<Cut> {
    let text = st.text.as_str();
    fields.retain(|(r, _)| text.get(r.clone()).is_some());
    fields.sort_by_key(|(r, _)| (r.start, r.end));
    let mut fields = fields.into_iter().peekable();
    let mut runs: Vec<Range<usize>> = Vec::new();
    // Whether each paragraph of the story goes.
    let mut dropped: Vec<bool> = Vec::with_capacity(st.paras.len());
    let (mut start, mut at) = (0, 0);
    let (mut has_field, mut blank, mut inner_returns) = (false, true, 0);
    loop {
        let gap_end = fields.peek().map_or(text.len(), |(r, _)| r.start.max(at));
        let gap = text.get(at..gap_end).unwrap_or_default();
        let (beside, rest) = gap.split_once('\n').map_or((gap, None), |(a, b)| (a, Some(b)));
        blank &= is_blank(beside);
        if rest.is_none()
            && let Some((r, empty)) = fields.next()
        {
            has_field = true;
            blank &= empty;
            // A column name can hold a line break, and so can its marker: that is one template paragraph.
            inner_returns += text.get(at..r.end).map_or(0, |t| t.matches('\n').count());
            at = at.max(r.end);
            continue;
        }
        let end = at.saturating_add(beside.len());
        let goes = has_field && blank;
        dropped.extend(std::iter::repeat_n(goes, inner_returns + 1));
        if goes {
            match runs.last_mut() {
                Some(last) if last.end.saturating_add(1) == start => last.end = end,
                _ => runs.push(start..end),
            }
        }
        if rest.is_none() {
            break;
        }
        at = end.saturating_add(1);
        start = at;
        (has_field, blank, inner_returns) = (false, true, 0);
    }
    if runs.is_empty() {
        return Vec::new();
    }
    let len = text.len();
    let cuts: Vec<Cut> = runs
        .into_iter()
        .map(|paras| {
            // The run's own return goes with it, so the paragraph before keeps its return as it is
            // formatted. At the end of the text there is none: the one before goes instead.
            let deleted = if paras.end < len { paras.start..paras.end.saturating_add(1) } else { paras.start.saturating_sub(1)..paras.end };
            Cut { paras, deleted }
        })
        .collect();
    // A deletion gives the paragraph after it the format of the first one deleted: put back their own.
    let kept = st.paras.iter().zip(&dropped).filter(|(_, goes)| !**goes).map(|(p, _)| p.clone()).collect();
    for cut in cuts.iter().rev() {
        st.delete(cut.deleted.clone());
    }
    st.set_para_formats(kept);
    cuts
}

fn adjust_range(story: StoryId, start: usize, end: usize, reps: &[Rep]) -> (usize, usize) {
    let mut mine: Vec<&Rep> = reps.iter().filter(|r| r.story == story).collect();
    mine.sort_by_key(|r| r.start);
    let mut s = start;
    let mut e = end;
    for r in mine {
        let old = r.end.saturating_sub(r.start);
        let new = r.text.len();
        let delta = new as isize - old as isize;
        if r.end <= start {
            s = add_delta(s, delta);
            e = add_delta(e, delta);
        } else if r.start == start && r.end == end {
            e = s.saturating_add(new);
        } else if r.start >= end {
        } else if r.end <= end {
            e = add_delta(e, delta);
        }
    }
    (s, e)
}

pub fn add_delta(pos: usize, delta: isize) -> usize {
    if delta >= 0 { pos.saturating_add(delta as usize) } else { pos.saturating_sub(delta.unsigned_abs()) }
}

fn create_link(doc: &mut designcraft_doc::Document, anchor: PlaceholderAnchor, dest: HyperlinkDest) -> bool {
    let source = match anchor {
        PlaceholderAnchor::Item { id } => {
            if doc.item(id).is_none() {
                return false;
            }
            HyperlinkSource::Item { id }
        }
        PlaceholderAnchor::Text { story, start, end } => {
            let Some(st) = doc.story(story) else { return false };
            if start > end || end > st.text.len() {
                return false;
            }
            HyperlinkSource::Text { story, start, end }
        }
    };
    let id = doc.alloc();
    let name = dest.label();
    doc.hyperlinks.push(Hyperlink { id, name, source, dest, visible: false });
    true
}

/// An image file named by a cell: where it was found, its bytes, its pixel size and its natural size.
struct LoadedImage {
    path: PathBuf,
    bytes: designcraft_doc::AssetData,
    pixels: (u32, u32),
    natural: (f64, f64),
}

/// The first candidate for `cell` that reads and decodes; `None` when none does.
fn load_image(cell: &str, sources: &Sources) -> Option<LoadedImage> {
    let Sources { data_dir, doc_dir, images, .. } = *sources;
    let cands = image_candidates(cell, data_dir, doc_dir);
    cands.iter().find_map(|p| {
        // Read once per merge: many records naming one file is the normal case, and reading it
        // per record is the amplification (#1595).
        let bytes = images.get_or_read(p, || {
            // Refuse huge files before reading them; a too-large image counts as missing.
            let len = crate::io::metadata(p).ok()?.len();
            if len == 0 || len > super::MAX_IMAGE_FILE_BYTES {
                return None;
            }
            crate::io::read_file(p).ok().filter(|b| !b.is_empty())
        })?;
        // A file that does not decode leaves the search going, so a valid image at a later
        // candidate is still found.
        let raw = bytes.embedded_bytes()?;
        let (pixels, natural) = designcraft_render::image_size(raw).zip(designcraft_render::natural_size(raw, 0))?;
        Some(LoadedImage { path: p.clone(), bytes, pixels, natural })
    })
}

fn report_missing(report: &mut FillReport, record: u32, field: &str, cell: &str) {
    report.missing.push(MissingImage { record, field: field.to_string(), path: cell.to_string() });
    report.warnings.push(format!("Record {record}, field {field}: missing image {cell}."));
}

/// The colour setting a merged image gets from the placement colour policy, as for an ordinary placement.
fn merged_image_color(image: &LoadedImage) -> Option<designcraft_doc::ImageColor> {
    super::super::file::policy_color(image.bytes.embedded_bytes()?)
}

/// Add `image` to the document as a new asset, linked to its file when the options say so.
fn add_image_asset(doc: &mut designcraft_doc::Document, image: LoadedImage, field: &str, options: &MergeOptions) -> AssetId {
    let fresh = AssetId(doc.alloc());
    let name = image.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| field.to_string());
    let link = options.link_images.then(|| image.path.to_string_lossy().into_owned());
    doc.add_asset(Asset {
        id: fresh,
        name,
        mime: designcraft_render::image_mime(image.bytes.embedded_bytes().map_or(&[][..], |b| b.as_slice())).to_string(),
        link,
        // The cached buffer is shared with every other record naming this file, rather than
        // copied per record (#1595).
        data: image.bytes,
        pixels: Some(image.pixels),
        ..Default::default()
    })
}

/// The image `cell` names, as an inline object for the text of `story`. It comes in at its
/// natural size, scaled down to fit the smallest text column of the story's frames (never scaled up).
fn inline_image(
    doc: &mut designcraft_doc::Document,
    story: StoryId,
    field: &str,
    cell: &str,
    record: u32,
    sources: &Sources,
    report: &mut FillReport,
) -> Option<AnchoredObject> {
    let Some(image) = load_image(cell, sources) else {
        report_missing(report, record, field, cell);
        return None;
    };
    let (nw, nh) = image.natural;
    let frame = doc.story(story).and_then(|st| st.frames.first().copied()).and_then(|id| doc.item(id));
    let layer = frame.map_or_else(|| doc.default_layer(), |it| it.layer);
    // The marker may flow into any of the story's frames: fit the smallest column among them.
    let fit = designcraft_compose::frame_specs(doc, story)
        .iter()
        .flat_map(|f| f.columns())
        .map(|b| (b.width() / nw).min(b.height() / nh))
        .reduce(f64::min)
        .unwrap_or(1.0);
    let k = if fit.is_finite() && fit > 0.0 { fit.min(1.0) } else { 1.0 };
    let rect = Rect::new(0.0, 0.0, nw * k, nh * k);
    let xf = Affine::scale(k);
    if super::super::file::validate_placement((nw, nh), rect, xf, "data.merge").is_err() {
        report.missing.push(MissingImage { record, field: field.to_string(), path: cell.to_string() });
        report.warnings.push(format!("Record {record}, field {field}: image {cell} exceeds finite geometry limits."));
        return None;
    }
    let color = merged_image_color(&image);
    let asset = add_image_asset(doc, image, field, sources.options);
    let mut it = Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, shapes::rectangle(rect));
    it.object_style = doc.styles.default_graphic_frame.clone();
    if let Some(os) = doc.styles.object_style(&it.object_style) {
        os.apply_to(&mut it);
    }
    it.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size: (nw, nh),
        xf,
        auto_fit: Fitting::None,
        fit_align: 0,
        crop: [0.0; 4],
        wrap: Default::default(),
        clip: None,
        fill: Default::default(),
        color,
    });
    Some(AnchoredObject::new(it, AnchorPosition::default()))
}

fn place_image(doc: &mut designcraft_doc::Document, item: ItemId, field: &str, cell: &str, record: u32, sources: &Sources, report: &mut FillReport) {
    let options = sources.options;
    let Some(image) = load_image(cell, sources) else {
        if let Some(it) = doc.item_mut(item) {
            it.content = Content::Unassigned;
        }
        report_missing(report, record, field, cell);
        return;
    };
    let (nw, nh) = image.natural;
    // A graphic the placeholder already shows passes on its graphic-level transparency.
    let Some((inner, transparency)) = doc.item(item).map(|it| (it.inner_bounds(), it.graphic().map(|g| g.transparency.clone()).unwrap_or_default()))
    else {
        report.warnings.push(format!("Record {record}, field {field}: missing image {cell}."));
        report.missing.push(MissingImage { record, field: field.to_string(), path: cell.to_string() });
        return;
    };
    let mode = fitting_of(&options.fitting);
    let mut g = Graphic {
        transparency,
        layer_options: None,
        asset: AssetId(0),
        size: (nw, nh),
        xf: Affine::translate((inner.x0, inner.y0)),
        auto_fit: mode,
        fit_align: 0,
        crop: [0.0; 4],
        wrap: Default::default(),
        clip: None,
        fill: Default::default(),
        color: merged_image_color(&image),
    };
    if let Some(xf) = g.fitted(inner, mode) {
        g.xf = xf;
    }
    if options.center && nw > 0.0 && nh > 0.0 {
        let bb = g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, nw, nh));
        let c = inner.center();
        let m = bb.center();
        g.xf = Affine::translate((c.x - m.x, c.y - m.y)) * g.xf;
    }
    // Reject geometry that cannot be represented before an asset is allocated for it.
    if super::super::file::validate_placement((nw, nh), inner, g.xf, "data.merge").is_err() {
        if let Some(it) = doc.item_mut(item) {
            it.content = Content::Unassigned;
        }
        report.missing.push(MissingImage { record, field: field.to_string(), path: cell.to_string() });
        report.warnings.push(format!("Record {record}, field {field}: image {cell} exceeds finite geometry limits."));
        return;
    }
    g.asset = add_image_asset(doc, image, field, options);
    if let Some(it) = doc.item_mut(item) {
        it.content = Content::Graphic(g);
    }
}

fn place_qr(doc: &mut designcraft_doc::Document, item: ItemId, field: &str, cell: &str, record: u32, report: &mut FillReport) {
    if cell.is_empty() {
        report.warnings.push(format!("Record {record}, field {field}: the QR cell is empty."));
        return;
    }
    let Some(it) = doc.item(item).cloned() else {
        report.warnings.push(format!("Record {record}, field {field}: the QR content does not fit."));
        return;
    };
    let Some(path) = designcraft_geom::qr::qr_path(cell, it.inner_bounds()) else {
        report.warnings.push(format!("Record {record}, field {field}: the QR content does not fit."));
        return;
    };
    let id = ItemId(doc.alloc());
    let mut code = Item::new(id, it.layer, Shape::Path, path);
    code.fill = Fill::swatch(designcraft_color::swatch::BLACK);
    code.alt_text = format!("QR code: {cell}");
    if let Some(frame) = doc.item_mut(item) {
        frame.content = Content::Group { items: vec![Arc::new(code)] };
    }
}

fn fitting_of(s: &str) -> Fitting {
    match s {
        "fillProportionally" => Fitting::FillProportionally,
        "fitContentToFrame" => Fitting::FitContentToFrame,
        "none" => Fitting::None,
        _ => Fitting::FitProportionally,
    }
}

fn classify_link(cell: &str) -> Option<HyperlinkDest> {
    let value = cell.trim();
    if value.is_empty() {
        return None;
    }
    // An explicit scheme must be a web or mail one; `javascript:`, `file:` and the like stay text.
    if let Some((scheme, _)) = value.split_once(':') {
        let is_scheme = scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if is_scheme {
            let scheme = scheme.to_ascii_lowercase();
            return matches!(scheme.as_str(), "http" | "https" | "ftp" | "mailto").then(|| HyperlinkDest::Url(value.to_string()));
        }
    }
    if value.contains("://") || value.chars().any(char::is_whitespace) {
        return Some(HyperlinkDest::Url(value.to_string()));
    }
    if value.matches('@').count() == 1 && !value.contains(':') {
        return Some(HyperlinkDest::Email(value.to_string()));
    }
    Some(HyperlinkDest::Url(value.to_string()))
}

fn anchor_is_parent(doc: &designcraft_doc::Document, anchor: &PlaceholderAnchor) -> bool {
    match anchor {
        PlaceholderAnchor::Item { id } => matches!(doc.find(*id).map(|l| l.spread), Some(SpreadRef::Parent(_))),
        PlaceholderAnchor::Text { story, .. } => {
            let Some(st) = doc.story(*story) else { return false };
            !st.frames.is_empty() && st.frames.iter().all(|fid| matches!(doc.find(*fid).map(|l| l.spread), Some(SpreadRef::Parent(_))))
        }
    }
}

fn cell_of<'a>(fields: &[DataField], row: &'a [String], name: &str) -> &'a str {
    fields.iter().position(|f| f.name == name).and_then(|i| row.get(i)).map(String::as_str).unwrap_or("")
}

#[cfg(test)]
mod marker_tests {
    use super::find_markers;

    #[test]
    fn markers_are_found_in_one_pass() {
        let found = find_markers;
        assert_eq!(found("a <<Name>> b <<x>>"), [(2, 10, "Name".to_string()), (13, 18, "x".to_string())]);
        assert_eq!(found("<<>> <<a<b>> <<ok>>"), [(13, 19, "ok".to_string())]);
        assert_eq!(found("<<<<a>>"), [(2, 7, "a".to_string())]);
        // Many `<<` with no `>>` to close them: linear, not a search from each of them.
        let open = "<<".repeat(200_000);
        let t = std::time::Instant::now();
        assert!(found(&open).is_empty());
        assert!(found(&format!("{open}>>")).is_empty(), "a name made of `<` isn't one");
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn only_web_and_mail_schemes_become_links() {
        for ok in ["https://example.com", "HTTP://example.com", "ftp://files.example.com", "mailto:a@example.com", "www.example.com"] {
            assert!(matches!(classify_link(ok), Some(HyperlinkDest::Url(_))), "{ok}");
        }
        assert!(matches!(classify_link("a@example.com"), Some(HyperlinkDest::Email(_))));
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,hi", "vbscript:x", ""] {
            assert!(classify_link(bad).is_none(), "{bad}");
        }
    }
}

#[cfg(test)]
mod image_path_tests {
    use std::path::Path;

    use super::image_candidates;

    /// A merge image field names a file, and a field that names **another computer** must resolve
    /// to nothing: a UNC path is how a hostile data file turns a merge into an outbound SMB
    /// connection, and on Windows that means handing over NTLM credentials. This ran only on
    /// unix, so the refusal was unverified on the one platform where UNC means anything (#1601).
    #[test]
    fn an_image_cell_never_resolves_to_another_computer() {
        let (data, doc) = (Path::new("/work/data"), Path::new("/work/doc"));
        for cell in [r"\\192.0.2.1\share\x.png", "file://192.0.2.1/s/x.png", "//192.0.2.1/s/x.png", "https://example.com/x.png"] {
            assert!(image_candidates(cell, Some(data), Some(doc)).is_empty(), "{cell}");
        }
        // A field naming nothing resolves to nothing, whatever the platform.
        assert!(image_candidates("", Some(data), Some(doc)).is_empty(), "an empty cell");
        assert!(image_candidates("img/x.png", None, None).is_empty(), "not beside the working directory");
    }

    /// The Windows shapes `craft-docpath` refuses, asserted where they have meaning: the extended
    /// UNC prefix, a device namespace path, and a legacy device name (with an extension, since a
    /// reserved name is reserved whatever follows it).
    #[cfg(windows)]
    #[test]
    fn windows_device_and_network_paths_are_refused() {
        let (data, doc) = (Path::new(r"C:\work\data"), Path::new(r"C:\work\doc"));
        for cell in [r"\\?\UNC\192.0.2.1\share\x.png", r"\\.\pipe\x", r"\\?\GLOBALROOT\Device\HarddiskVolume1\x", "CON", "NUL.png"] {
            assert!(image_candidates(cell, Some(data), Some(doc)).is_empty(), "{cell}");
        }
    }

    /// An extended-length path is not one of them: `\\?\C:\x` names a local file, the same one
    /// `C:\x` names, and `craft-docpath`'s own suite classifies it `PathKind::Local`. A data file
    /// could already give the plain spelling, so refusing this one would shut out long paths
    /// without shutting anything out (noted in review).
    #[cfg(windows)]
    #[test]
    fn an_extended_length_drive_path_is_a_local_file() {
        let (data, doc) = (Path::new(r"C:\work\data"), Path::new(r"C:\work\doc"));
        assert!(!image_candidates(r"\\?\C:\secret\x.png", Some(data), Some(doc)).is_empty());
    }

    /// Resolution beside the data and the document, with absolute paths this platform means.
    #[cfg(unix)]
    #[test]
    fn an_image_cell_resolves_beside_the_data_then_the_document() {
        let (data, doc) = (Path::new("/work/data"), Path::new("/work/doc"));
        let found = image_candidates("img/x.png", Some(data), Some(doc));
        assert_eq!(found, [data.join("img").join("x.png"), doc.join("img").join("x.png")]);
    }

    /// A path that starts with one separator is tried as it is, then beside the data file and the
    /// document without the separator. Two separators still name another computer.
    #[cfg(unix)]
    #[test]
    fn a_rooted_image_cell_is_also_tried_beside_the_data_and_the_document() {
        let (data, doc) = (Path::new("/work/data"), Path::new("/work/doc"));
        let found = image_candidates("/img/x.png", Some(data), Some(doc));
        assert_eq!(found, [Path::new("/img/x.png").to_path_buf(), data.join("img").join("x.png"), doc.join("img").join("x.png")]);
        assert!(image_candidates("//192.0.2.1/img/x.png", Some(data), Some(doc)).is_empty());
    }
}
