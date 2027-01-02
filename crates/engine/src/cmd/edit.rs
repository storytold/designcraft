//! Edit menu: undo/redo, selection, clear, clipboard.

use std::sync::Arc;

use designcraft_doc::{CellRange, CopiedTables, ItemId, Selection, SpreadRef, TABLE_ANCHOR, TextSel};
use serde_json::{Value, json};

use super::table::landing::{Copied, TableLanding};
use super::{CommandSpec, bool_or, cmd, has_doc, has_selection, ids_param, ok};
use crate::{Result, Session};

/// `anchors` of `selection.set`: the points that exist, once each.
fn anchors_param(doc: &designcraft_doc::Document, p: &Value) -> Vec<(ItemId, usize, usize)> {
    let mut out: Vec<(ItemId, usize, usize)> = Vec::new();
    for v in p.get("anchors").and_then(Value::as_array).into_iter().flatten() {
        let n = |i: usize| v.get(i).and_then(Value::as_u64);
        let (Some(id), Some(si), Some(ai)) = (n(0), n(1), n(2)) else { continue };
        let (Ok(si), Ok(ai)) = (usize::try_from(si), usize::try_from(ai)) else { continue };
        let a = (ItemId(id), si, ai);
        if doc.item(a.0).is_some_and(|it| it.path.subpaths.get(si).is_some_and(|sp| ai < sp.anchors.len())) && !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// `wrapAnchors` of `selection.set`: the points of the items' text wrap outlines (the wrap
/// [`designcraft_doc::Item::wrap_edit_target`] names for `content`) that exist, once each.
fn wrap_anchors_param(doc: &designcraft_doc::Document, p: &Value, content: bool) -> Vec<(ItemId, usize, usize)> {
    let points = p.get("wrapAnchors").and_then(Value::as_array).into_iter().flatten().filter_map(|v| {
        let n = |i: usize| v.get(i).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
        Some((ItemId(v.get(0)?.as_u64()?), n(1)?, n(2)?))
    });
    super::wrap_path::live_wrap_anchors(doc, points, content)
}

fn can_undo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| !d.history.undo.is_empty()).map(|_| ()).ok_or_else(|| "nothing to undo".into())
}
fn can_redo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| !d.history.redo.is_empty()).map(|_| ()).ok_or_else(|| "nothing to redo".into())
}
/// Paste Into needs one selected graphic or empty frame. The system clipboard may hold objects
/// from another app or process, which the caller reads only when the command runs, so the
/// clipboard itself isn't checked (as for Paste).
fn has_paste_into_target(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or_else(|| "no document open".to_string())?;
    let [id] = st.selection.items.as_slice() else { return Err("select one frame to paste into".into()) };
    match st.doc.find(*id).and_then(|loc| st.doc.item_at(&loc)) {
        Some(it) if !it.is_group() && !it.is_text_frame() => Ok(()),
        _ => Err("paste into a graphic or empty frame (not a group or text frame)".into()),
    }
}

fn has_selection_or_text(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|st| clipboard_text(st).is_some() || cells_copy::selected_range(st).is_some()) {
        return Ok(());
    }
    has_selection(s)
}

/// Copy's enablement: [`has_selection_or_text`], or whole rows or columns of a table.
fn has_copy_source(s: &Session) -> std::result::Result<(), String> {
    if s.active().and_then(copied_tracks_sel).is_some() {
        return Ok(());
    }
    has_selection_or_text(s)
}

/// The selected cells when they are whole rows or whole columns of a table but not every cell
/// (that is a table copy, [`clipboard_text`]), with which of the two they are and the first and
/// last track. A text range beside them (a drag from one cell into another keeps the first cell's)
/// does not count: the cells are what is selected.
fn copied_tracks_sel(st: &crate::DocState) -> Option<(designcraft_doc::TableSel, crate::clipboard::TrackKind, usize, usize)> {
    use crate::clipboard::TrackKind;
    let cells = st.selection.cells?;
    let table = st.doc.story(cells.story)?.find_table(cells.table)?;
    let (nr, nc) = (table.nrows(), table.ncols());
    let r = cells.range;
    if r.r1 >= nr || r.c1 >= nc {
        return None;
    }
    let rows = r.c0 == 0 && r.c1 + 1 == nc;
    let cols = r.r0 == 0 && r.r1 + 1 == nr;
    match (rows, cols) {
        (true, false) => Some((cells, TrackKind::Rows, r.r0, r.r1)),
        (false, true) => Some((cells, TrackKind::Columns, r.c0, r.c1)),
        _ => None,
    }
}

/// Copy the selected whole rows or columns for Table › Paste Before/After. Returns their text,
/// tab between cells and newline between rows (for the system clipboard).
fn track_copy(st: &crate::DocState) -> Option<crate::clipboard::TrackCopy> {
    let (cells, kind, lo, hi) = copied_tracks_sel(st)?;
    let table = st.doc.story(cells.story)?.find_table(cells.table)?;
    let cols = kind == crate::clipboard::TrackKind::Columns;
    let part = table.extract_tracks(cols, lo, hi);
    let regions = st.doc.styles.region_names(table, table.track_range(cols, lo, hi - lo + 1));
    let source = track_source(&st.doc, &part);
    Some(crate::clipboard::TrackCopy { kind, table: Arc::new(part), source: Arc::new(source), regions: Arc::new(regions) })
}

fn copy_tracks(s: &mut Session) -> Result<Option<String>> {
    let Some(copy) = track_copy(s.doc()?) else { return Ok(None) };
    let text = copy.table.text_with("\t", "\n");
    s.copied_tracks = Some(copy);
    s.text_clipboard = None;
    s.copied_table = None;
    s.clipboard = None;
    Ok(Some(text))
}

/// A frameless story holding only `table` (no anchor): what the text paste's adoption walks.
fn track_slice(table: designcraft_doc::Table) -> designcraft_doc::Story {
    let mut slice = designcraft_doc::Story::new(designcraft_doc::StoryId(0));
    slice.tables.insert(table.id, Arc::new(table));
    slice
}

/// What pasting the cells of `table` (tracks copied from `doc`) needs from `doc`: see
/// [`text_source`].
pub(crate) fn track_source(doc: &designcraft_doc::Document, table: &designcraft_doc::Table) -> designcraft_doc::Document {
    text_source(doc, &track_slice(table.clone()))
}

/// Copied tracks `table` pasted into `d`: their cells' content adopted as a text paste's is
/// ([`adopt_text`]), so graphics, anchored objects, styles and swatches come over with fresh ids.
/// Also returns `src`'s styles with their swatches named as here, which the cells come from.
pub(crate) fn adopt_tracks(
    d: &mut designcraft_doc::Document,
    table: designcraft_doc::Table,
    src: &designcraft_doc::Document,
) -> Result<(designcraft_doc::Table, Arc<designcraft_doc::Styles>)> {
    let id = table.id;
    let mut slice = track_slice(table);
    let from = adopt_text(d, &mut slice, src, CopiedTables::Cells)?;
    let table = slice.tables.remove(&id).map(Arc::unwrap_or_clone).unwrap_or_else(|| designcraft_doc::Table::new(id, 1, 1, 0, 0, 0.0));
    Ok((table, from))
}

/// The text Copy and Cut take: the selected text or, with every cell of a table selected (Table ›
/// Select › Table), the table's anchor, with the paragraph's separator when the paragraph holds
/// only the anchor. A selected table is copied and cut as a text selection of its anchor is: in
/// the story's text, or in the parent cell's story for a nested table. With cells selected the
/// cells count, not a text range beside them (a drag from one cell into another keeps the first
/// cell's); a range of some cells is [`cells_copy`]'s.
fn clipboard_text(st: &crate::DocState) -> Option<TextSel> {
    let sel = &st.selection;
    let Some(cells) = sel.cells else { return sel.text.filter(|t| !t.is_caret()) };
    let story = st.doc.story(cells.story)?;
    let table = story.find_table(cells.table)?;
    let every_cell = CellRange::new(0, 0, table.nrows().checked_sub(1)?, table.ncols().checked_sub(1)?);
    if cells.range != every_cell {
        return None;
    }
    let host = story.table_host(cells.table)?;
    let anchor = host.table_anchor(cells.table)?;
    let mut focus = anchor + TABLE_ANCHOR.len_utf8();
    if host.lone_table(host.para_at(anchor)).is_some() && host.text[focus..].starts_with('\n') {
        focus += 1;
    }
    let cell = story.table_parent(cells.table)?;
    Some(TextSel { story: cells.story, anchor, focus, frame: sel.text.and_then(|t| t.frame), cell })
}

/// Plain text of a story slice: markers and anchored objects dropped, footnote text omitted.
fn plain(st: &designcraft_doc::Story) -> String {
    designcraft_doc::without_markers(&st.text).map(|c| if c == '\u{2028}' { '\n' } else { c }).collect()
}

/// Copy the selected text with its formatting, or the selected cell range as a table of its own.
/// Returns its plain text (for the system clipboard).
fn copy_text(s: &mut Session) -> Result<Option<String>> {
    if let Some((text, _)) = cells_copy::copy_cells(s)? {
        // Whole rows or columns are also kept for Table › Paste Before/After.
        s.copied_tracks = s.active().and_then(track_copy);
        return Ok(Some(text));
    }
    let st = s.doc()?;
    let Some(t) = clipboard_text(st) else { return Ok(None) };
    let Some(story) = st.doc.text_story(t.story, t.cell) else { return Ok(None) };
    let slice = story.extract(t.range());
    // A selection of only markers (a footnote's or endnote's reference, a page number marker) has no plain text. The
    // system clipboard still needs some, or Paste never comes back to paste this copy: U+FFFC (object replacement
    // character).
    let lone = lone_table(&slice);
    // A table on its own gives other apps its cells, as a copy of a cell range does: its plain
    // text holds only the anchor marker.
    let text = lone
        .as_deref()
        .map(cells_copy::tabbed_text)
        .filter(|t| !t.is_empty())
        .or_else(|| Some(plain(&slice)).filter(|t| !t.is_empty() || slice.text.is_empty()))
        .unwrap_or_else(|| '\u{FFFC}'.to_string());
    // Anchored text frames take their stories along, and graphics their files.
    let source = text_source(&st.doc, &slice);
    let slice = Arc::new(slice);
    s.copied_table = lone.filter(|_| t.cell.is_none()).map(|table| crate::clipboard::TableCopy {
        slice: slice.clone(),
        doc: st.doc.clone(),
        story: t.story,
        regions: Arc::new(st.doc.styles.region_names(&table, table.track_range(false, 0, table.nrows()))),
        table,
        cut_out: false,
    });
    s.text_clipboard = Some((slice, text.clone(), Arc::new(source)));
    s.copied_tracks = None;
    Ok(Some(text))
}

/// The table a copied slice holds when it is exactly that table: its anchor's paragraph, with or
/// without the paragraph's separator.
fn lone_table(slice: &designcraft_doc::Story) -> Option<Arc<designcraft_doc::Table>> {
    let one_paragraph = slice.text.find('\n').is_none_or(|i| i + 1 == slice.text.len());
    slice.lone_table(0).filter(|_| one_paragraph).cloned()
}

/// What pasting `slice` (text copied from `doc`) needs from `doc`, also in another document: the
/// stories its anchored text frames show (and theirs) and the graphics it and those stories
/// place. Nothing on spreads.
fn text_source(doc: &designcraft_doc::Document, slice: &designcraft_doc::Story) -> designcraft_doc::Document {
    let mut d = doc.clone();
    d.stories = doc.anchored_stories(slice).into_iter().collect();
    let used: std::collections::HashSet<designcraft_doc::AssetId> =
        std::iter::once(slice).chain(d.stories.values().map(|st| &**st)).flat_map(designcraft_doc::story_asset_refs).collect();
    d.assets.retain(|id, _| used.contains(id));
    for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
        Arc::make_mut(sp).items.clear();
    }
    d
}

/// Copied text `slice` pasted into `d`: the graphics it places (from `src`, its
/// [`text_source`]) under `d`'s ids, since `src`'s may name other files in another document;
/// fresh ids for its anchored items and copies of the stories its anchored text frames show; the
/// styles, swatches and text variables it names that `d` lacks. Its tables land on the styles
/// here, its own ones as `top` says. Returns `src`'s styles with their swatches named as here:
/// what cells of `slice` that the caller settles come from.
pub(crate) fn adopt_text(
    d: &mut designcraft_doc::Document,
    slice: &mut designcraft_doc::Story,
    src: &designcraft_doc::Document,
    top: CopiedTables,
) -> Result<Arc<designcraft_doc::Styles>> {
    let refs: std::collections::BTreeSet<designcraft_doc::AssetId> = designcraft_doc::story_asset_refs(slice).into_iter().collect();
    let mut map = std::collections::HashMap::new();
    for a in refs {
        // A graphic missing there stays missing: a fresh id, not one that may name a file here.
        let here = d.adopt_asset(src, a).unwrap_or_else(|| designcraft_doc::AssetId(d.alloc()));
        if here != a {
            map.insert(a, here);
        }
    }
    designcraft_doc::remap_story_assets(slice, &map);
    let landing = TableLanding::begin(d, src, &Copied { slice: Some(slice), ..Default::default() });
    d.adopt_anchored_from(slice, src);
    let mut adopted = d.adopt_text_styles_and_swatches(src, slice)?;
    super::style::drop_adopted_taken_shortcuts(d, &adopted);
    let stories: Vec<designcraft_doc::StoryId> = d.anchored_stories(slice).into_keys().collect();
    Ok(landing.settle(d, &mut adopted, Some((slice, top)), stories))
}

/// The region style names the cells of `slice` had where they were copied from, when it is the
/// session's copy of a cell range cut out of a table.
pub(crate) fn cut_out_regions(s: &Session, slice: &Arc<designcraft_doc::Story>) -> Option<Arc<Vec<Vec<String>>>> {
    s.copied_table.as_ref().filter(|c| c.cut_out && Arc::ptr_eq(&c.slice, slice)).map(|c| c.regions.clone())
}

/// How the tables of a copied slice land when it pastes as text ([`cut_out_regions`]).
pub(crate) fn copied_tables(cut_out: &Option<Arc<Vec<Vec<String>>>>) -> CopiedTables<'_> {
    cut_out.as_deref().map_or(CopiedTables::Whole, |regions| CopiedTables::CutOut(regions))
}

/// Paste text at the insertion point: the formatted copy when the system clipboard still holds
/// what was copied here (or `formatted` is forced), else plain text in the insertion format.
/// With `formatted`, objects copied last paste as anchored objects when `text` is absent (the
/// system clipboard still holds their copy); other text was copied in another app since. Copied
/// objects paste as anchored objects in story text or a text cell (a graphic cell refuses them),
/// and as their stories' text in footnote text. Anchored objects and formatted text follow the
/// colour policy as on the page (`p`: the `edit.paste` params, see [`clip_in_profiles`]).
fn paste_text(s: &mut Session, p: &Value, text: Option<String>, formatted: bool) -> Result<Value> {
    let t = s.doc()?.selection.text.ok_or_else(|| super::bad("edit.paste", "no insertion point"))?;
    if super::table::is_graphic_cell(&s.doc()?.doc, t.story, t.cell) {
        return Err(super::bad("edit.paste", super::table::GRAPHIC_CELL_HOLDS_NO_TEXT));
    }
    let clip = s.text_clipboard.clone();
    let own = formatted && clip.is_none() && s.clipboard.is_some() && text.is_none();
    let from = copy_from(s);
    if own
        && t.cell.is_none_or(|c| c.footnote_id().is_none())
        && let Some(items) = s.clipboard.as_ref().map(|c| c.doc.clone())
        && items.spreads.first().is_some_and(|sp| !sp.items.is_empty())
    {
        let items = match clip_in_profiles(s, p, items, "edit.paste")? {
            Ok(items) => items,
            Err(question) => return Ok(question),
        };
        let list: Vec<designcraft_doc::Item> = items.spreads.first().map(|sp| sp.items.iter().map(|i| (**i).clone()).collect()).unwrap_or_default();
        if !list.is_empty() {
            // A graphic cell hides its text, so objects anchored there would not show.
            let graphic_cell = t.cell.is_some_and(|c| {
                s.doc()
                    .ok()
                    .and_then(|st| st.doc.story(t.story)?.find_table(c.table)?.cell(c.row, c.col).map(|x| x.graphic.is_some()))
                    .unwrap_or(false)
            });
            if graphic_cell {
                return Err(super::bad("edit.paste", "this cell holds a graphic; convert it to a text cell first"));
            }
            let mut copy = super::object::CopiedFieldNames::from_source(super::object::clip_source(s));
            return s.edit(|d, sel| {
                let st = d.text_story_mut(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
                let r = t.range();
                let del = r.start.min(st.len())..r.end.min(st.len());
                st.delete(del.clone());
                if t.cell.is_none() {
                    d.adjust_text_ranges(t.story, del, 0);
                }
                // Fresh ids, story and asset copies for every paste, as on the page.
                let mut stories = std::collections::HashMap::new();
                let mut ids = std::collections::HashMap::new();
                let landing = TableLanding::begin(d, &items, &Copied { items: list.iter().collect(), ..Default::default() });
                let mut fresh = list.clone();
                if !super::object::renumber_items(d, &items, &mut fresh, &mut stories, &mut ids, from) {
                    return Err(designcraft_doc::DocError::Invalid("items nest too deeply to copy".into()).into());
                }
                for item in &mut fresh {
                    if d.layer(item.layer).is_none() {
                        item.layer = d.default_layer();
                    }
                }
                super::object::retarget_copied_xrefs(d, &items, &stories);
                // Objects from another document keep their colours here too (#1743).
                let mut adopted = d.adopt_item_styles_and_swatches(&items, &mut fresh)?;
                super::style::drop_adopted_taken_shortcuts(d, &adopted);
                landing.settle(d, &mut adopted, None, stories.values().copied());
                let copies = fresh.clone();
                let end = super::anchored::anchor_items(d, t.story, t.cell, r.start, fresh, &Default::default())?;
                // Once anchored, the copies can take their retargeted button actions.
                super::object::retarget_pasted_buttons(d, &items, &copies, &ids, &stories, &mut copy);
                sel.text = Some(designcraft_doc::TextSel { anchor: end, focus: end, ..t });
                // A caret, as after a text paste: Delete must not clear a cell selected before.
                sel.cells = None;
                Ok(super::object::with_dropped_actions(json!({"pos": end, "anchored": list.len()}), &copy))
            });
        }
    }
    let use_clip = formatted && clip.as_ref().is_some_and(|(_, p, _)| text.as_ref().is_none_or(|x| x.replace("\r\n", "\n") == *p));
    // Footnotes, endnotes, editorial notes and cross-references cannot be pasted into cells or
    // footnotes, and tables cannot be pasted into footnotes.
    if use_clip && let Some((slice, _, source)) = clip {
        let cut_out = cut_out_regions(s, &slice);
        let slice = match t.cell {
            Some(c) => strip_objects(&slice, c.footnote_id().is_some()),
            None => (*slice).clone(),
        };
        let (slice, source) = match text_clip_in_profiles(s, p, slice, &source)? {
            Ok(clip) => clip,
            Err(question) => return Ok(question),
        };
        return paste_slice(s, t, slice, &source, copied_tables(&cut_out));
    }
    // A text copy with no plain text (a footnote or endnote reference alone) puts U+FFFC on the
    // system clipboard as its stand-in. Without formatting there is no text to paste (#4146).
    let stand_in = clip.as_ref().is_some_and(|(slice, p, _)| plain(slice).is_empty() && p == "\u{FFFC}");
    if !formatted && stand_in && text.as_deref().is_none_or(|t| t == "\u{FFFC}") {
        return Err(super::bad("edit.paste", "the clipboard holds no text"));
    }
    let text = if own { s.clipboard.as_ref().and_then(|c| copy_formats::copied_text(&c.doc)) } else { text };
    let text = text.or_else(|| clip.map(|(_, p, _)| p)).ok_or_else(|| super::bad("edit.paste", "clipboard is empty"))?;
    let text = outside_text(&text)?;
    s.execute("text.insert", &json!({"text": text, "raw": true}))
}

/// Formatted text `slice` (copied from `source`, its [`text_source`]) pasted at the insertion
/// point `t`, replacing the selected text; `tables` says how its tables were copied.
fn paste_slice(
    s: &mut Session,
    t: TextSel,
    mut slice: designcraft_doc::Story,
    source: &designcraft_doc::Document,
    tables: CopiedTables,
) -> Result<Value> {
    let tables_as_text = slice_for_story(&s.doc()?.doc, t.story, &mut slice);
    check_paste_depth(&s.doc()?.doc, t.story, t.cell, &slice, "edit.paste")?;
    s.edit(|d, sel| {
        adopt_text(d, &mut slice, source, tables)?;
        let (end, r, at, slice_len, before) = {
            let st = d.text_story_mut(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
            let r = t.range();
            let r = r.start.min(st.len())..r.end.min(st.len());
            st.delete(r.clone());
            // The tables still anchored once the selection is gone: a deleted table's id may
            // be handed to a pasted one.
            let before = anchored_table_ids(st);
            let caret = st.paras.get(st.para_at(r.start)).cloned().unwrap_or_default();
            // At a table's captioned edge the paste goes past the caption, in paragraphs of its
            // own, so the caption stays next to its table.
            let at = st.table_insert_point(r.start);
            let (past_before, past_after) = (at < r.start, at > r.start);
            let caption = past_before.then(|| st.paras.get(st.para_at(at)).cloned()).flatten();
            let padded_last = pad_end_tables(&mut slice, &caret, past_after, past_before);
            let mut end = st.insert_story(at, &slice);
            if let Some(caption) = caption {
                // The paste's first paragraph takes the format the caret's paragraph gives it,
                // and the caption's first paragraph keeps its own.
                let first = st.para_at(at);
                if let Some(p) = st.paras.get_mut(first) {
                    *p = designcraft_doc::ParaFormat { table: p.table, caption_of: None, ..caret.clone() };
                }
                let rest = st.para_at(end);
                if let Some(p) = st.paras.get_mut(rest) {
                    *p = caption;
                }
                // The caret ends with the pasted text, before the return that ends it.
                if padded_last {
                    end = end.saturating_sub(1);
                }
            }
            // A paste that ends with a table's paragraph (a copied table or cell range takes the
            // separator along) leaves the caret after that table, in its paragraph, so the table
            // commands act on the pasted table rather than on what follows it.
            let pasted = st.text.get(at..end).unwrap_or_default();
            if pasted.strip_suffix('\n').is_some_and(|t| t.ends_with(TABLE_ANCHOR)) && st.table_at(end - 1).is_some() {
                end -= 1;
            }
            (end, r, at, slice.text.len(), before)
        };
        if t.cell.is_none() {
            if at == r.start {
                d.adjust_text_ranges(t.story, r, slice_len);
            } else {
                d.adjust_text_ranges(t.story, r, 0);
                d.adjust_text_ranges(t.story, at..at, slice_len);
            }
        }
        fresh_pasted_tables(d, t.story, t.cell, &before)?;
        sel.text = Some(designcraft_doc::TextSel { anchor: end, focus: end, ..t });
        // The paste went in at the caret, as typing does: the cells are no longer selected, so the
        // next Backspace edits text instead of clearing them.
        sel.cells = None;
        let mut result = json!({"pos": end, "formatted": true});
        if t.cell.is_none() && !slice.tables.is_empty() {
            let new = d.story(t.story).map(|st| &anchored_table_ids(st) - &before).unwrap_or_default();
            if let Some(warning) = tables_past_paths_warning(d, t.story, new) {
                result["warnings"] = json!([warning]);
            }
        }
        report_tables_as_text(&mut result, tables_as_text);
        Ok(result)
    })
}

/// Paste at the insertion point with another application's HTML flavour beside the text: markup
/// holding a table pastes as formatted text (tables, merged cells, emphasis); other markup leaves
/// the plain text to paste as [`paste_text`] does, with a warning for the link addresses and the
/// `data:` images the markup held that plain text leaves out (images it only points to are dropped
/// by the HTML reader without a trace). Markup that can't be imported (its tables hold
/// more cells than one import builds) leaves the plain text too, with a warning. The HTML is not
/// read in a table cell, for the text copied here (it pastes as copied) or with Clipboard Handling
/// set to text only.
fn paste_text_or_html(s: &mut Session, p: &Value, text: Option<&str>, html: Option<&str>) -> Result<Value> {
    let t = s.doc()?.selection.text.ok_or_else(|| super::bad("edit.paste", "no insertion point"))?;
    let own = s.text_clipboard.as_ref().is_some_and(|(_, p, _)| text.is_none_or(|x| x.replace("\r\n", "\n") == *p));
    let html = html.filter(|_| t.cell.is_none() && !own && s.prefs.paste_from_other_apps == crate::PasteFrom::Formatted);
    let Some(html) = html else { return paste_text(s, p, text.map(str::to_string), true) };
    let imp = match designcraft_textimport::import_html(html) {
        Ok(imp) => imp,
        Err(e) => {
            use designcraft_textimport::ImportError::{Corrupt, TooLarge, Unsupported};
            let (TooLarge(reason) | Corrupt(reason) | Unsupported(reason)) = e;
            let mut r = paste_text(s, p, text.map(str::to_string), true)?;
            if r.is_null() {
                r = json!({});
            }
            add_warnings(&mut r, &[format!("the copied formatting could not be read ({reason}); pasted as text")]);
            return Ok(r);
        }
    };
    if imp.story.tables.is_empty() {
        let mut r = paste_text(s, p, text.map(str::to_string), true)?;
        add_warnings(&mut r, &imp.warnings);
        return Ok(r);
    }
    paste_imported(s, t, imp)
}

/// An imported story pasted at the insertion point `t` as formatted text: the styles it names that
/// the document lacks come with it, as for text copied from another document.
fn paste_imported(s: &mut Session, t: TextSel, imp: designcraft_textimport::Imported) -> Result<Value> {
    let mut source = designcraft_doc::Document::clone(&s.doc()?.doc);
    let styles = source.styles_mut();
    // Imported tables were never styled. Without table and cell styles in their source, the ones
    // here give their cells and options everything the import leaves unset.
    styles.table.clear();
    styles.cell.clear();
    for st in &imp.para_styles {
        if styles.para(&st.name).is_none() {
            styles.paragraph.push(designcraft_doc::ParagraphStyle {
                name: st.name.clone(),
                based_on: st.based_on.clone().or_else(|| Some(designcraft_doc::story::BASIC_PARAGRAPH.into())),
                next_style: None,
                para: st.para.clone(),
                chars: st.chars.clone(),
                shortcut: String::new(),
            });
        }
    }
    for st in &imp.char_styles {
        if styles.char_style(&st.name).is_none() {
            styles.character.push(designcraft_doc::CharacterStyle {
                name: st.name.clone(),
                based_on: st.based_on.clone(),
                chars: st.chars.clone(),
                shortcut: String::new(),
            });
        }
    }
    let mut r = paste_slice(s, t, imp.story, &source, CopiedTables::Whole)?;
    add_warnings(&mut r, &imp.warnings);
    Ok(r)
}

/// Add `new` to the warnings of a paste's result; a paste that did nothing (null) takes none.
fn add_warnings(result: &mut Value, new: &[String]) {
    if !new.is_empty()
        && let Some(o) = result.as_object_mut()
        && let Some(warnings) = o.entry("warnings").or_insert_with(|| json!([])).as_array_mut()
    {
        warnings.extend(new.iter().map(|w| json!(w)));
    }
}

/// Refuse a paste of `slice` into story `story` or its cell `cell` that would nest a table deeper
/// than [`designcraft_doc::MAX_TABLE_NESTING`]: the destination cell's own depth (0 for story
/// text) plus the depth of the slice's tables. Footnote text takes no tables, so it needs no
/// check. Checked before anything changes, so a refused paste leaves the document as it was.
pub(crate) fn check_paste_depth(
    doc: &designcraft_doc::Document,
    story: designcraft_doc::StoryId,
    cell: Option<designcraft_doc::CellAddr>,
    slice: &designcraft_doc::Story,
    cmd: &str,
) -> Result<()> {
    if cell.is_some_and(|c| c.footnote_id().is_some()) {
        return Ok(());
    }
    let deep = slice.table_tree_depth();
    if deep == 0 {
        return Ok(());
    }
    let depth = match cell {
        Some(c) => doc.story(story).and_then(|st| st.table_depth(c.table)).unwrap_or(0),
        None => 0,
    };
    if depth + deep > designcraft_doc::MAX_TABLE_NESTING {
        return Err(super::bad(cmd, "tables nest at most 8 deep"));
    }
    Ok(())
}

/// The ids of the tables anchored in `st`'s own text: taken before text is inserted (and after
/// any text it replaces is deleted), the set [`fresh_pasted_tables`] keeps.
pub(crate) fn anchored_table_ids(st: &designcraft_doc::Story) -> std::collections::HashSet<u64> {
    st.paras.iter().filter_map(|p| p.table).collect()
}

/// Give the tables an insert (a paste, a dropped piece of text) put into story `sid` or its cell
/// `cell` (those not in `before`), and the tables nested in them, ids from
/// [`designcraft_doc::Document::alloc`] that are free in the whole story's tree. `insert_story`
/// only sees the receiving story, so in a cell the ids it gives can repeat a table elsewhere in
/// the tree (the outer table, its other cells), and anywhere they can repeat a table of another
/// story.
pub(crate) fn fresh_pasted_tables(
    d: &mut designcraft_doc::Document,
    sid: designcraft_doc::StoryId,
    cell: Option<designcraft_doc::CellAddr>,
    before: &std::collections::HashSet<u64>,
) -> Result<()> {
    let st = d.text_story_mut(sid, cell).ok_or(designcraft_doc::DocError::NoStory(sid))?;
    let new: Vec<u64> = st.tables.keys().filter(|id| !before.contains(id)).copied().collect();
    if new.is_empty() {
        return Ok(());
    }
    // Out of the tree while they are renumbered, so the free-id check below sees only the rest.
    let mut moved: Vec<(u64, Arc<designcraft_doc::Table>)> = new.iter().filter_map(|id| Some((*id, st.tables.remove(id)?))).collect();
    let mut alloc = || loop {
        let id = d.alloc();
        if d.story(sid).is_none_or(|st| st.find_table(id).is_none()) {
            break id;
        }
    };
    let mut ids = std::collections::HashMap::new();
    for (old, table) in &mut moved {
        let tm = Arc::make_mut(table);
        tm.id = alloc();
        for c in &mut tm.cells {
            c.text.fresh_table_ids(&mut alloc);
        }
        ids.insert(*old, tm.id);
    }
    let st = d.text_story_mut(sid, cell).ok_or(designcraft_doc::DocError::NoStory(sid))?;
    for (_, table) in moved {
        st.tables.insert(table.id, table);
    }
    for p in &mut st.paras {
        if let Some(&id) = p.table.and_then(|id| ids.get(&id)) {
            p.table = Some(id);
        }
        // Caption paragraphs follow their table to its new id.
        if let Some(&id) = p.caption_of.and_then(|id| ids.get(&id)) {
            p.caption_of = Some(id);
        }
    }
    Ok(())
}

/// Copied text `slice` and its [`text_source`] as Paste puts them into the active document: the
/// source's colours follow the colour policy as an object copy's do ([`clip_in_profiles`]), and
/// `Err` holds the question when Paste asks first. The slice goes through the conversion as a
/// story of the source, so a converted unnamed swatch's new name reaches the text that uses it.
fn text_clip_in_profiles(
    s: &mut Session,
    p: &Value,
    slice: designcraft_doc::Story,
    source: &Arc<designcraft_doc::Document>,
) -> Result<std::result::Result<(designcraft_doc::Story, Arc<designcraft_doc::Document>), Value>> {
    let mut doc = (**source).clone();
    let sid = designcraft_doc::StoryId(doc.alloc());
    doc.stories.insert(sid, Arc::new(slice.clone()));
    let doc = Arc::new(doc);
    Ok(match clip_in_profiles(s, p, doc.clone(), "edit.paste")? {
        Err(question) => Err(question),
        Ok(out) if Arc::ptr_eq(&out, &doc) => Ok((slice, source.clone())),
        Ok(out) => {
            let mut out = Arc::unwrap_or_clone(out);
            let slice = out.stories.remove(&sid).map_or(slice, Arc::unwrap_or_clone);
            Ok((slice, Arc::new(out)))
        }
    })
}

/// `slice` made ready to paste at a caret in a paragraph formatted `caret`. The paste merges the
/// slice's first and last paragraphs into the caret's paragraph, and a table paragraph shows only
/// its table, so a table there gets an empty paragraph before or after it. So does a caption of a
/// table in the slice, which would otherwise lose its format or take in the caret's text. The one
/// after takes the caret paragraph's format, which the text after the caret keeps, without its
/// caption link: the paste reads a slice's `caption_of` as a table id of the slice. `open` and
/// `close` start and end the paste with a paragraph of its own whatever it holds (a paste moved
/// past a table's caption). Returns whether a paragraph was added after the slice.
fn pad_end_tables(slice: &mut designcraft_doc::Story, caret: &designcraft_doc::ParaFormat, open: bool, close: bool) -> bool {
    // At a table's own paragraph the story's table fix-up already gives each table its paragraph;
    // a caption still needs its own.
    let at_table = caret.table.is_some();
    let tables = &slice.tables;
    let own = |p: &designcraft_doc::ParaFormat| (!at_table && p.table.is_some()) || p.caption_of.is_some_and(|id| tables.contains_key(&id));
    let some = !slice.text.is_empty();
    let pad_first = slice.paras.first().is_some_and(own) || (open && some && !slice.text.starts_with('\n'));
    let pad_last = slice.paras.last().is_some_and(own) || (close && some && !slice.text.ends_with('\n'));
    let plain = designcraft_doc::ParaFormat { table: None, caption_of: None, ..caret.clone() };
    if pad_first {
        slice.text.insert(0, '\n');
        slice.paras.insert(0, plain.clone());
        if let Some(first) = slice.chars.first_mut() {
            first.len += 1;
        }
    }
    if pad_last {
        slice.text.push('\n');
        slice.paras.push(plain);
        if let Some(last) = slice.chars.last_mut() {
            last.len += 1;
        }
    }
    pad_last
}

/// Text from the system clipboard as story text: no leading byte-order mark (some applications
/// put one first), the line ends of [`super::story_line_ends`], and none of the private-use
/// characters (U+E000–U+E1FF) that stories use as markers for breaks, footnotes, tables and
/// variables, since a stray one would be read as a marker without its payload.
pub(crate) fn outside_text(text: &str) -> Result<String> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let text: String = super::story_line_ends(text).chars().filter(|c| !designcraft_doc::is_story_marker(*c)).collect();
    if text.is_empty() { Err(super::bad("edit.paste", "the clipboard holds no text")) } else { Ok(text) }
}

/// Pasted text with no insertion point: a new text frame holding it, as wide as the first column
/// of the page's margin area and as tall as the text (at most the margin area's height), centred
/// on `at` (spread coordinates) or else on the margin area. The frame ends up selected. With
/// `slice` (the text copied here, with its [`text_source`]), the frame's story is that formatted
/// copy, its colours following the colour policy ([`text_clip_in_profiles`]).
fn paste_text_frame(
    s: &mut Session,
    p: &Value,
    text: &str,
    slice: Option<(&Arc<designcraft_doc::Story>, &Arc<designcraft_doc::Document>)>,
) -> Result<Value> {
    use designcraft_geom::{Point, Rect, shapes};
    const LIMIT: f64 = 1.0e5;
    let cut_out = slice.and_then(|(sl, _)| cut_out_regions(s, sl));
    let slice = match slice {
        Some((sl, source)) => match text_clip_in_profiles(s, p, (**sl).clone(), source)? {
            Ok(clip) => Some(clip),
            Err(question) => return Ok(question),
        },
        None => None,
    };
    let sr = super::spread_param(p, "edit.paste")?;
    let at = super::point_param(p, "at")
        .filter(|a| a.x.is_finite() && a.y.is_finite())
        .map(|a| Point::new(a.x.clamp(-LIMIT, LIMIT), a.y.clamp(-LIMIT, LIMIT)));
    let lid = s.doc()?.active_layer;
    let cache = s.cache.clone();
    let text = if slice.is_some() { String::new() } else { outside_text(text)? };
    s.edit(|d, sel| {
        let sp = d.spread(sr).ok_or_else(|| super::bad("edit.paste", "no such spread"))?;
        let page = at.and_then(|a| sp.page_at_x(a.x)).and_then(|i| sp.pages.get(i)).or_else(|| sp.pages.first());
        let page = page.ok_or_else(|| super::bad("edit.paste", "the spread has no pages"))?;
        let margins = page.margin_rect();
        let column = page.column_rects().first().copied().unwrap_or(margins);
        let w = column.width().max(12.0);
        let max_h = margins.height().max(12.0);
        let c = at.unwrap_or(Point::new(column.center().x, margins.center().y));
        let rect = |h: f64| Rect::new(c.x - w / 2.0, c.y - h / 2.0, c.x + w / 2.0, c.y + h / 2.0);
        // The first paragraph's caption link names a table of the copied story; it is set below.
        let para = match slice.as_ref().and_then(|(sl, _)| sl.paras.first()) {
            Some(pf) => designcraft_doc::ParaFormat { table: None, caption_of: None, ..pf.clone() },
            None => designcraft_doc::ParaFormat { style: d.styles.default_paragraph.clone(), ..Default::default() },
        };
        let (id, sid) = d.add_text_frame(sr, rect(max_h), lid, &text, para)?;
        if let Some((mut sl, source)) = slice {
            adopt_text(d, &mut sl, &source, copied_tables(&cut_out))?;
            let st = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
            st.insert_story(0, &sl);
            // A first paragraph that captions a pasted table follows that table to its new id. Into
            // an empty story the pasted paragraphs keep their indices.
            let pasted = sl.paras.first().and_then(|p| p.caption_of).and_then(|old| {
                let k = sl.paras.iter().position(|p| p.table == Some(old))?;
                st.paras.get(k)?.table
            });
            if let (Some(new), Some(p)) = (pasted, st.paras.first_mut()) {
                p.caption_of = Some(new);
            }
        }
        // Shrink to the composed text unless it already fills the frame.
        let composed = cache.get(d, sid, None);
        if !composed.is_overset()
            && let Some(ft) = composed.frame(id)
        {
            let inset = d.item(id).and_then(|i| i.text_frame()).map_or(0.0, |tf| tf.options.inset[0] + tf.options.inset[2]);
            let h = (ft.content_height + inset + 0.5).clamp(12.0, max_h);
            if h.is_finite()
                && h < max_h
                && let Some(it) = d.item_mut(id)
            {
                it.path = shapes::rectangle(rect(h));
                // Keep the full height if the last line no longer fits.
                if cache.get(d, sid, None).is_overset()
                    && let Some(it) = d.item_mut(id)
                {
                    it.path = shapes::rectangle(rect(max_h));
                }
            }
        }
        *sel = Selection::items(vec![id]);
        Ok(json!({"id": id.0, "story": sid.0}))
    })
}

/// What paste and place say when type on a path takes `n` tables as their text.
pub(crate) fn tables_as_text_warning(n: usize) -> String {
    format!("text on a path can't hold a table; {n} table(s) converted to text")
}

/// `slice` made fit to go into story `sid` of `doc`: a story only on paths can't hold a table
/// ([`story_on_path`]), so there its tables become their text. Every insert of a story slice into a story goes through this.
/// Returns how many tables became text; the operation reports that as `tablesAsText` with
/// [`tables_as_text_warning`].
pub(crate) fn slice_for_story(doc: &designcraft_doc::Document, sid: designcraft_doc::StoryId, slice: &mut designcraft_doc::Story) -> usize {
    if story_on_path(doc, sid) { slice.tables_to_text().len() } else { 0 }
}

/// `result` with the `tablesAsText` count and its warning, when `n` tables became text.
pub(crate) fn report_tables_as_text(result: &mut Value, n: usize) {
    if n > 0 {
        result["tablesAsText"] = json!(n);
        result["warnings"] = json!([tables_as_text_warning(n)]);
    }
}

/// What a command that puts the tables `new` into `story` says when some of them don't show: they
/// come after everything the story's frames that hold tables have room for, and only type on a path
/// follows.
pub(crate) fn tables_past_paths_warning(
    doc: &designcraft_doc::Document,
    story: designcraft_doc::StoryId,
    new: impl IntoIterator<Item = u64>,
) -> Option<String> {
    let last = *doc.story(story)?.frames.last()?;
    if doc.item(last).or_else(|| doc.anchored_item(last))?.text_frame()?.options.holds_tables() {
        return None;
    }
    let cs = designcraft_compose::compose_story(doc, story, &Default::default());
    let shows = |id: &u64| cs.frames.iter().any(|f| f.tables.iter().any(|t| t.table == *id));
    let n = new.into_iter().filter(|id| !shows(id)).count();
    (n > 0).then(|| {
        format!("{n} table(s) and the text after don't show: only text on a path follows here, which can't hold a table. Add or enlarge a text frame")
    })
}

/// Whether every frame of `story` is type on a path, so none can hold a table
/// ([`designcraft_doc::TextFrameOptions::holds_tables`]). A story without a frame may still get one.
pub(crate) fn story_on_path(doc: &designcraft_doc::Document, story: designcraft_doc::StoryId) -> bool {
    doc.story(story).is_some_and(|st| {
        let mut frames = st.frames.iter().filter_map(|&id| doc.item(id).or_else(|| doc.anchored_item(id))?.text_frame()).peekable();
        frames.peek().is_some() && !frames.any(|tf| tf.options.holds_tables())
    })
}

/// `st` without the markers a cell or footnote can't hold: footnotes, endnotes, editorial notes
/// and cross-references, and with `tables` (footnote text) tables too.
pub(crate) fn strip_objects(st: &designcraft_doc::Story, tables: bool) -> designcraft_doc::Story {
    let mut out = st.clone();
    let marks: &[char] = &[
        designcraft_doc::FOOTNOTE_REF,
        designcraft_doc::ENDNOTE_REF,
        designcraft_doc::NOTE_MARK,
        designcraft_doc::XREF_MARK,
        designcraft_doc::TABLE_ANCHOR,
    ];
    // TABLE_ANCHOR is last, so cells drop it from the list.
    let marks = if tables { marks } else { &marks[..marks.len() - 1] };
    while let Some(i) = out.text.find(marks) {
        let n = out.text[i..].chars().next().map_or(1, char::len_utf8);
        out.delete(i..i + n);
    }
    out
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "edit.undo", "Undo", ["Edit"], Some("Cmd+Z"), "{}", can_undo, |s, _| {
            let label = super::history::undo_once(s)?;
            Ok(json!({"undone": label}))
        }),
        cmd!(noundo "edit.redo", "Redo", ["Edit"], Some("Cmd+Shift+Z"), "{}", can_redo, |s, _| {
            let label = super::history::redo_once(s)?;
            Ok(json!({"redone": label}))
        }),
        cmd!(noundo "selection.set", "Select", [], None, "{ids: [id], add?: bool, content?: bool, anchors?: [[id, subpath, index]] (Direct Selection: the selected anchor points; their paths are selected too), wrapAnchors?: [[id, subpath, index]] (Direct Selection: the selected points of the objects' text wrap outlines, as object.textWrapPath lists them; the objects are selected too)}", has_doc, |s, p| {
            let mut ids = ids_param(p, "ids").unwrap_or_default();
            let add = bool_or(p, "add", false);
            let content = bool_or(p, "content", false);
            let st = s.doc_mut()?;
            let anchors = anchors_param(&st.doc, p);
            let wrap_anchors = wrap_anchors_param(&st.doc, p, if add { st.selection.content } else { content });
            for (id, _, _) in anchors.iter().chain(&wrap_anchors) {
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
            let ids: Vec<ItemId> = ids.into_iter().filter(|i| st.doc.item(*i).is_some()).collect();
            if add {
                // Adding objects (no points) leaves no live points: Delete would otherwise remove
                // the stale points instead of the objects.
                if anchors.is_empty() && wrap_anchors.is_empty() {
                    st.selection.anchors.clear();
                    st.selection.wrap_anchors.clear();
                }
                for i in ids {
                    if !st.selection.items.contains(&i) {
                        st.selection.items.push(i);
                    }
                }
                for a in anchors {
                    if !st.selection.anchors.contains(&a) {
                        st.selection.anchors.push(a);
                    }
                }
                for a in wrap_anchors {
                    if !st.selection.wrap_anchors.contains(&a) {
                        st.selection.wrap_anchors.push(a);
                    }
                }
            } else {
                st.selection = Selection { items: ids, content, anchors, wrap_anchors, ..Default::default() };
            }
            st.selection.text = None;
            st.selection.cells = None;
            st.selection.anchored = None;
            st.bump_revision();
            ok()
        }),
        cmd!(noundo "selection.toggle", "Toggle Selection", [], None, "{id}", has_doc, |s, p| {
            let id = super::id_param(p, "id").ok_or_else(|| super::bad("selection.toggle", "missing id"))?;
            let st = s.doc_mut()?;
            st.selection.text = None;
            st.selection.cells = None;
            st.selection.anchored = None;
            if let Some(i) = st.selection.items.iter().position(|x| *x == id) {
                st.selection.items.remove(i);
                // Its points go with it: arrow keys and Delete act on the selected points.
                st.selection.anchors.retain(|a| a.0 != id);
                st.selection.wrap_anchors.retain(|a| a.0 != id);
                // A key object needs another object to align to it.
                if st.selection.key == Some(id) || st.selection.items.len() < 2 {
                    st.selection.key = None;
                }
            } else {
                st.selection.items.push(id);
                st.selection.anchors.clear();
                st.selection.wrap_anchors.clear();
            }
            st.bump_revision();
            ok()
        }),
        cmd!(noundo "selection.key", "Key Object", [], None, "{id} — make a selected item the key object for Align; the current key object drops the key", has_doc, |s, p| {
            let id = super::id_param(p, "id").ok_or_else(|| super::bad("selection.key", "missing id"))?;
            let st = s.doc_mut()?;
            if !st.selection.items.contains(&id) {
                return Err(super::bad("selection.key", "the key object must be selected"));
            }
            if st.selection.items.len() < 2 {
                return Err(super::bad("selection.key", "a key object needs at least two selected objects"));
            }
            st.selection.key = if st.selection.key == Some(id) { None } else { Some(id) };
            st.bump_revision();
            ok()
        }),
        cmd!(noundo "edit.selectAll", "Select All", ["Edit"], Some("Cmd+A"), "{} — all items on the active spreads (in a window, not those on hidden spreads it doesn't show), or all text in the story", has_doc, |s, _| {
            let hidden = s.lays_out_hidden();
            let st = s.doc_mut()?;
            if let Some(t) = st.selection.text {
                let len = st.doc.text_story(t.story, t.cell).map(|x| x.len()).unwrap_or(0);
                st.selection.text = Some(designcraft_doc::TextSel { anchor: 0, focus: len, ..t });
            } else {
                let mut ids = Vec::new();
                let parents = st.editing_parents;
                let refs: Vec<SpreadRef> = st.doc.spread_refs().filter(|r| matches!(r, SpreadRef::Parent(_)) == parents && st.lays_out(*r, hidden)).collect();
                for r in refs {
                    if let Some(sp) = st.doc.spread(r) {
                        for it in &sp.items {
                            let locked = it.locked || st.doc.layer(it.layer).is_some_and(|l| l.locked || !l.visible);
                            if !locked && !it.hidden {
                                ids.push(it.id);
                            }
                        }
                    }
                }
                st.selection = Selection::items(ids);
            }
            st.bump_revision();
            ok()
        }),
        cmd!(noundo "edit.deselectAll", "Deselect All", ["Edit"], Some("Cmd+Shift+A"), "{}", has_doc, |s, _| {
            let st = s.doc_mut()?;
            st.selection = Selection::default();
            st.bump_revision();
            ok()
        }),
        cmd!(
            "edit.clear",
            "Clear",
            ["Edit"],
            Some("Delete"),
            "{ids?} — delete selected items (or the selected text, points or ruler guides); selected table cells are emptied (table.clearCells)",
            has_doc,
            |s, p| {
                // Selected table cells are emptied.
                if s.doc()?.selection.cells.is_some() && p.get("ids").is_none() {
                    return super::table::clear_cells(s, &json!({}));
                }
                if s.doc()?.selection.text.is_some() && p.get("ids").is_none() {
                    return super::text::delete_selection(s);
                }
                // A selected anchored object leaves the text.
                if p.get("ids").is_none()
                    && let Some(a) = s.doc()?.selection.anchored
                {
                    return super::anchored::delete(s, a);
                }
                if p.get("ids").is_none() && s.doc()?.selection.items.is_empty() && !s.doc()?.selection.guides.is_empty() {
                    return s.execute("guide.delete", &json!({}));
                }
                // Points selected with Direct Selection: they go, not their paths (as InDesign).
                if p.get("ids").is_none() && !s.doc()?.selection.anchors.is_empty() {
                    return s.execute("path.deletePoints", &json!({}));
                }
                // Text wrap outline points still on their outlines; none left (the wrap was turned
                // off or rebuilt since), the objects go.
                if p.get("ids").is_none() && !s.doc()?.selection.wrap_anchors.is_empty() {
                    let st = s.doc()?;
                    let content = st.selection.content;
                    let live = super::wrap_path::live_wrap_anchors(&st.doc, st.selection.wrap_anchors.iter().copied(), content);
                    if !live.is_empty() {
                        let points: Vec<Value> = live.iter().map(|(i, si, ai)| json!([i.0, si, ai])).collect();
                        return s.execute("path.deletePoints", &json!({"points": points, "wrap": true, "content": content}));
                    }
                    s.doc_mut()?.selection.wrap_anchors.clear();
                }
                let ids = super::targets(s, p)?;
                // With a placed graphic itself selected (Direct Selection), only the graphic goes: its
                // frame stays, empty and selected (as in InDesign). Other items are deleted.
                let content = s.doc()?.selection.content && p.get("ids").is_none();
                s.edit(|d, sel| {
                    let mut kept = Vec::new();
                    for id in &ids {
                        if let Some(it) = d.item_mut(*id).filter(|it| content && matches!(it.content, designcraft_doc::Content::Graphic(_))) {
                            it.content = designcraft_doc::Content::Unassigned;
                            kept.push(*id);
                        } else {
                            let _ = d.remove_item(*id);
                        }
                    }
                    *sel = Selection::items(kept);
                    Ok(json!({"deleted": ids.len()}))
                })
            }
        ),
        cmd!(
            noundo "edit.copy",
            "Copy",
            ["Edit"],
            Some("Cmd+C"),
            "{} → {text} when text is selected (with formatting, footnotes, markers) or cells are (TAB between cells, LF between rows); whole rows or columns of a table are also kept for Table › Paste Before/After",
            has_copy_source,
            |s, _| {
                if let Some(text) = copy_text(s)? {
                    return Ok(json!({"text": text}));
                }
                if let Some(text) = copy_tracks(s)? {
                    return Ok(json!({"text": text}));
                }
                copy_items(s)?;
                s.text_clipboard = None;
                s.copied_table = None;
                s.copied_tracks = None;
                ok()
            }
        ),
        cmd!(
            "edit.cut",
            "Cut",
            ["Edit"],
            Some("Cmd+X"),
            "{} → {text} when text or cells are selected; cut cells are emptied, their rows and columns stay",
            has_selection_or_text,
            |s, p| {
                // Each kind of Cut copies, then removes: one that fails leaves the clipboard as it was.
                let before = (s.clipboard.clone(), s.text_clipboard.clone(), s.copied_table.clone(), s.copied_tracks.clone());
                let result = cut(s, p);
                if result.is_err() {
                    (s.clipboard, s.text_clipboard, s.copied_table, s.copied_tracks) = before;
                }
                result
            }
        ),
        cmd!(
            "edit.pasteWithoutFormatting",
            "Paste without Formatting",
            ["Edit"],
            Some("Cmd+Shift+V"),
            "{text?} — plain text at the insertion point, in the format there; fills table cells as edit.paste with plainText does",
            super::has_text,
            |s, p| {
                let text = super::str_param(p, "text");
                if let Some(r) = cells::paste_cells(s, text, false)? {
                    return Ok(r);
                }
                paste_text(s, p, text.map(str::to_string), false)
            }
        ),
        cmd!(
            "edit.paste",
            "Paste",
            ["Edit"],
            Some("Cmd+V"),
            "{inPlace?: bool, spread?: index (0), text?: clipboard text (formatted when it is the text copied here), plainText?: bool (false; true uses destination formatting for supplied text and ignores html), html?: the system clipboard's HTML (another application's copy; at an insertion point outside table cells, markup holding a table pastes as formatted text with that table, else `text` pastes, with a warning when the markup's tables hold more than 250,000 cells together; links paste as their text, with a warning; images embedded in the markup as data: addresses are left out, with a warning, and images it only points to are left out without one; ignored with clipboardPaste textOnly and with cells selected), at?: [x, y] (spread coordinates of a new text frame's center), askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert}}. The desktop app can supply system clipboard text. If the engine receives no text, it pastes from the session clipboard according to the selection. With plainText false, null or an empty string supplies no text. With plainText true, supplied text must be a nonempty string. With no insertion point, text becomes a new text frame. Copied objects and formatted text whose colour profiles differ from this document's follow the colour policy or `profiles`; with askProfiles and Ask When Pasting on, nothing is pasted and the result is {profileQuestion: {rgb?, cmyk?: {from, to}}}. With cells selected, tab-separated text or copied cells fill the cells from the top-left selected cell; refused when the table is too small. Text fills rows by lines and columns by TABs, each cell keeping its formatting; an insertion point in a cell counts as that cell selected when the text holds a TAB. Cells or a table copied here replace the selected cells from the top-left one, with their fill, strokes and cell style; the target's merges stay. With an insertion point in a cell and no cells selected, a copied table or copied cells are nested in that cell as a table (tables nest at most 8 deep). With plainText true and text supplied, copied cells or a copied table paste as that text. Result for a cell paste: {cells, rows, cols, skipped, warnings?}; for objects: {ids, droppedActions?: button actions the copies lost because what they act on stayed in the other document}",
            // The system clipboard may hold text from another app, so Paste is always available.
            has_doc,
            |s, p| {
                let plain = match p.get("plainText") {
                    None => false,
                    Some(value) => value.as_bool().ok_or_else(|| super::bad("edit.paste", "plainText must be a boolean"))?,
                };
                let text = p
                    .get("text")
                    .filter(|value| plain || !value.is_null())
                    .map(|value| value.as_str().ok_or_else(|| super::bad("edit.paste", "clipboard text must be a string")))
                    .transpose()?;
                if plain && text == Some("") {
                    return Err(super::bad("edit.paste", "clipboard text must not be empty"));
                }
                let text = text.filter(|text| !text.is_empty());
                let formatted = !plain || text.is_none();
                // With cells selected the grid comes from the plain text.
                if let Some(r) = cells::paste_cells(s, text, formatted)? {
                    return Ok(r);
                }
                if s.doc()?.selection.text.is_some() {
                    if !formatted {
                        return paste_text(s, p, text.map(str::to_string), false);
                    }
                    return paste_text_or_html(s, p, text, super::str_param(p, "html").filter(|h| !plain && !h.is_empty()));
                }
                // No text: the system clipboard still holds the object copy (the caller leaves it out then).
                if let Some(text) = text {
                    // What our own text copy put on the clipboard keeps its formatting.
                    let clip = s.text_clipboard.clone().filter(|(_, copied, _)| !plain && text.replace("\r\n", "\n") == *copied);
                    return paste_text_frame(s, p, text, clip.as_ref().map(|(slice, _, source)| (slice, source)));
                }
                let Some(crate::clipboard::ClipSnapshot { doc: clip, origin: from, .. }) = s.clipboard.clone() else {
                    return Err(super::bad("edit.paste", "clipboard is empty"));
                };
                let clip = match clip_in_profiles(s, p, clip, "edit.paste")? {
                    Ok(clip) => clip,
                    Err(question) => return Ok(question),
                };
                let off = if bool_or(p, "inPlace", false) { 0.0 } else { 12.0 };
                let to = super::spread_param(p, "edit.paste")?;
                let ids: Vec<ItemId> = clip.spreads.first().map(|sp| sp.items.iter().map(|i| i.id).collect()).unwrap_or_default();
                let copied_from = copy_from(s);
                let mut copy = super::object::CopiedFieldNames::from_source(super::object::clip_source(s));
                s.edit(|d, sel| {
                    // The same place on another spread is the same distance from its spine or left edge.
                    let dx = d.spread(to).map_or(0.0, |sp| paste_origin(sp) - from);
                    let at = designcraft_geom::Vec2::new(dx + off, off);
                    let new = super::object::duplicate_from_sharing_names_across(d, &clip, &ids, to, at, &mut copy, copied_from)?;
                    *sel = Selection::items(new.clone());
                    Ok(super::object::with_dropped_actions(json!({"ids": new.iter().map(|i| i.0).collect::<Vec<_>>()}), &copy))
                })
            }
        ),
        cmd!(
            "edit.pasteInto",
            "Paste Into",
            ["Edit"],
            Some("Cmd+Alt+V"),
            "{id?, askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert}} — the copied objects become the content of the selected frame (or `id`), clipped by it; colour profiles as edit.paste",
            has_paste_into_target,
            paste_into
        ),
        cmd!(
            "edit.pasteInPlace",
            "Paste in Place",
            ["Edit"],
            Some("Cmd+Alt+Shift+V"),
            "{spread?: index (0), text?: nonempty clipboard text at a caret, plainText?: bool (false; true uses destination formatting for supplied text), askProfiles?: bool, profiles?: {rgb?, cmyk?: keep|convert}} — at an insertion point or with cells selected, pastes as edit.paste does; colour profiles as edit.paste",
            has_doc,
            |s, p| {
                let text = p.get("text");
                if text.is_some_and(|value| !value.is_string()) {
                    return Err(super::bad("edit.pasteInPlace", "clipboard text must be a string"));
                }
                if text.and_then(Value::as_str) == Some("") {
                    return Err(super::bad("edit.pasteInPlace", "clipboard text must not be empty"));
                }
                if text.is_some() && s.doc()?.selection.text.is_none() {
                    return Err(super::bad("edit.pasteInPlace", "clipboard text requires a text insertion point"));
                }
                let mut params = json!({"inPlace": true, "spread": p.get("spread")});
                for key in ["text", "plainText", "askProfiles", "profiles"] {
                    if let Some(value) = p.get(key) {
                        params[key] = value.clone();
                    }
                }
                s.execute("edit.paste", &params)
            }
        ),
        cmd!("edit.duplicate", "Duplicate", ["Edit"], Some("Cmd+Alt+Shift+D"), "{}", has_selection, |s, _| s
            .execute("transform.move", &json!({"dx": 12.0, "dy": 12.0, "copy": true}))),
        // Live previews (a panel slider being dragged): the change shows on the page, and only
        // `edit.commitPreview` makes it one undo step.
        cmd!(
            query "edit.preview",
            "Preview Change",
            [],
            None,
            "{label, command, params?} — run `command` on the document as it was before the preview began, replacing the last preview; the first call opens a preview named `label` (the undo step's name)",
            has_doc,
            preview
        ),
        cmd!(query "edit.commitPreview", "Commit Preview", [], None, "{} — the open preview becomes one undo step", has_doc, |s, _| {
            s.commit_interaction()?;
            ok()
        }),
        cmd!(query "edit.cancelPreview", "Cancel Preview", [], None, "{} — the document goes back to how it was before the preview", has_doc, |s, _| {
            s.cancel_interaction();
            ok()
        }),
    ]
}

/// One colour model's answer to a profile question (`profiles` of `file.open` and `edit.paste`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileChoice {
    Keep,
    Convert,
    /// Open only.
    Discard,
}

/// The `profiles` param, `{rgb?, cmyk?: keep|convert|discard}` (`discard` only when
/// `discard`): the choice for RGB and for CMYK, `None` where the param leaves the model out.
pub(crate) fn profile_choices(p: &Value, command: &str, discard: bool) -> Result<[Option<ProfileChoice>; 2]> {
    let mut out = [None; 2];
    let Some(v) = p.get("profiles").filter(|v| !v.is_null()) else { return Ok(out) };
    let o = v.as_object().ok_or_else(|| super::bad(command, "`profiles` must be an object: {rgb?, cmyk?}"))?;
    let allowed = if discard { "keep, convert or discard" } else { "keep or convert" };
    for (key, v) in o {
        let i = match key.as_str() {
            "rgb" => 0,
            "cmyk" => 1,
            _ => return Err(super::bad(command, format!("unknown colour model `{key}` in `profiles` (rgb or cmyk)"))),
        };
        out[i] = match v.as_str() {
            Some("keep") => Some(ProfileChoice::Keep),
            Some("convert") => Some(ProfileChoice::Convert),
            Some("discard") if discard => Some(ProfileChoice::Discard),
            _ => return Err(super::bad(command, format!("`profiles.{key}` must be {allowed}"))),
        };
    }
    Ok(out)
}

/// The clipping `clip` as Paste puts it into the active document: unchanged, or with the colours
/// of each model whose profile differs from the document's converted into the document's space
/// when the colour policy (or `profiles`) says Convert. `Err` holds the answer when Paste asks
/// first (`askProfiles` with Ask When Pasting on): `{profileQuestion: {rgb?, cmyk?: {from,
/// to}}}`, nothing pasted. Only a model the copy is tagged in can differ: content from other
/// applications, and from documents without their own profile, carries none.
fn clip_in_profiles(
    s: &mut Session,
    p: &Value,
    clip: Arc<designcraft_doc::Document>,
    command: &str,
) -> Result<std::result::Result<Arc<designcraft_doc::Document>, Value>> {
    use designcraft_color::cms::{self, Policy, ProfileKind};
    let choices = profile_choices(p, command, false)?;
    let working = cms::working();
    if !working.enabled || clip.color_profiles.is_empty() {
        return Ok(Ok(clip));
    }
    // A copy from another DesignCraft may name a profile only its own bytes hold.
    crate::colormgmt::register_unrecorded(&clip);
    let target = s.doc()?.doc.color_profiles.clone();
    let (to, _) = working.for_document(&target);
    let ask = bool_or(p, "askProfiles", false) && working.ask_paste_mismatch;
    let mut convert = crate::colormgmt::Models::default();
    let mut question = serde_json::Map::new();
    let models = [
        (ProfileKind::Rgb, "rgb", &clip.color_profiles.rgb, &to.rgb, working.rgb_policy, &mut convert.rgb),
        (ProfileKind::Cmyk, "cmyk", &clip.color_profiles.cmyk, &to.cmyk, working.cmyk_policy, &mut convert.cmyk),
    ];
    for (i, (kind, id, tag, space, policy, converts)) in models.into_iter().enumerate() {
        // An untagged model, or a tag no profile has, takes the document's space as it is.
        let Some(from) = tag.as_ref().map(|t| &t.name).filter(|n| cms::same_profile(kind, n, space) == Some(false)) else { continue };
        match choices[i] {
            Some(c) => *converts = c == ProfileChoice::Convert,
            None if ask => {
                question.insert(id.into(), json!({"from": from, "to": space}));
            }
            None => *converts = policy == Policy::Convert,
        }
    }
    if !question.is_empty() {
        return Ok(Err(json!({"profileQuestion": question})));
    }
    if convert == crate::colormgmt::Models::default() {
        return Ok(Ok(clip));
    }
    let mut copy = (*clip).clone();
    crate::colormgmt::convert_document_colors(&mut copy, &cms::for_document(&clip.color_profiles), &cms::for_document(&target), convert);
    Ok(Ok(Arc::new(copy)))
}

/// `edit.cut`: the selected cells, text or objects, copied and then removed.
fn cut(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(text) = cells_copy::cut_cells(s)? {
        s.copied_tracks = None;
        return Ok(json!({"text": text}));
    }
    // A selected table is cut as its anchor's text, which leaves the caret where it was.
    if let Some(t) = s.active().and_then(clipboard_text) {
        s.doc_mut()?.selection = Selection { text: Some(t), ..Default::default() };
    }
    if let Some(text) = copy_text(s)? {
        super::text::delete_selection(s)?;
        return Ok(json!({"text": text}));
    }
    copy_items(s)?;
    // The whole objects are on the clipboard, so the whole objects go, not just selected points.
    let result = if p.get("ids").is_none() {
        let ids: Vec<u64> = s.doc()?.selection.items.iter().map(|i| i.0).collect();
        s.execute("edit.clear", &json!({"ids": ids}))
    } else {
        s.execute("edit.clear", p)
    }?;
    // Only a successful object Cut replaces the earlier formatted text copy.
    s.text_clipboard = None;
    s.copied_table = None;
    s.copied_tracks = None;
    Ok(result)
}

/// Put the selected items on the clipboard, with the x Paste measures them from on their spread.
fn copy_items(s: &mut Session) -> Result<()> {
    let clip = clip_doc(s)?;
    let st = s.doc()?;
    let spread = st.selection.items.iter().find_map(|id| st.doc.find(*id)).and_then(|loc| st.doc.spread(loc.spread));
    let origin = spread.map_or(0.0, paste_origin);
    let source = Some((st.uid, st.identity_epoch));
    let clip = Arc::new(clip);
    let copy = crate::clipboard::new_copy_mark();
    s.clip_origin = Some(crate::clipboard::ClipOrigin::new(&clip, copy, st, super::object::anchor_names(&st.doc)));
    s.clipboard = Some(crate::clipboard::ClipSnapshot { doc: clip, origin, source, copy: Some(copy) });
    Ok(())
}

/// Where the objects on the clipboard come from, for the document Paste is in: the document they were copied in keeps
/// their hyperlinks' page and anchor destinations, another one (or a copy read from the system clipboard) does not.
fn copy_from(s: &Session) -> super::object::CopyFrom {
    let here = s.active().map(|st| (st.uid, st.identity_epoch));
    match s.clipboard.as_ref().and_then(|c| c.source) {
        Some(source) if Some(source) == here => super::object::CopyFrom::SameDocument,
        _ => super::object::CopyFrom::OtherDocument,
    }
}

/// The x a pasted object keeps its distance from: the spine, or the left edge of single-sided
/// pages, which have none.
fn paste_origin(sp: &designcraft_doc::Spread) -> f64 {
    if sp.pages.iter().all(|p| p.side == designcraft_doc::PageSide::Single) { sp.bounds().x0 } else { sp.spine_x() }
}

/// `edit.preview`: open the preview (unless one of the same name is open) and show `command` on it.
fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    let label = super::str_param(p, "label").filter(|l| !l.is_empty()).ok_or_else(|| super::bad("edit.preview", "missing label"))?;
    let command = super::str_param(p, "command").ok_or_else(|| super::bad("edit.preview", "missing command"))?;
    // Only an edit can be previewed: a query, undo or another preview command would not be one undo step.
    if !super::find_command(command).is_some_and(|c| c.undoable) {
        return Err(super::bad("edit.preview", format!("{command} is not an edit that can be previewed")));
    }
    let params = p.get("params").cloned().unwrap_or_else(|| json!({}));
    let opened = match s.doc()?.interaction.as_ref().map(|i| i.label.as_str()) {
        None => {
            s.begin_interaction(label)?;
            true
        }
        Some(open) if open == label => false,
        // A tool's drag (or another preview) is in progress: leave it alone.
        Some(open) => return Err(super::bad("edit.preview", format!("{open} is in progress"))),
    };
    if let Err(e) = s.preview(command, params) {
        // A preview this call opened must not stay open: later edits would get no undo step.
        if opened {
            s.cancel_interaction();
        }
        return Err(e);
    }
    ok()
}

/// A document holding copies of the selected items (and their stories) on spread 0.
pub(crate) fn clip_doc(s: &Session) -> Result<designcraft_doc::Document> {
    let st = s.doc()?;
    let mut d = (*st.doc).clone();
    // An object selected twice, or together with the group or frame that holds it, is copied once:
    // a document holds each id once.
    let located: Vec<(ItemId, designcraft_doc::ItemLoc)> = st.selection.items.iter().filter_map(|id| Some((*id, st.doc.find(*id)?))).collect();
    let mut keep: Vec<ItemId> = Vec::new();
    for (id, loc) in &located {
        let held = located.iter().any(|(_, o)| o.spread == loc.spread && o.path.len() < loc.path.len() && loc.path.starts_with(&o.path));
        if !held && !keep.contains(id) {
            keep.push(*id);
        }
    }
    // Gather the selected items (in their spread coordinates, nested ones too) into spread 0.
    let mut items = Vec::new();
    for id in &keep {
        let (Some(it), Some(loc)) = (st.doc.item(*id), st.doc.find(*id)) else { continue };
        let parent = st.doc.parent_xf(&loc);
        items.push(Arc::new(match &it.content {
            designcraft_doc::Content::Graphic(g) if st.selection.content => graphic_alone(it, g, parent),
            _ => designcraft_doc::Item { xf: parent * it.xf, ..it.clone() },
        }));
    }
    for sp in d.spreads.iter_mut() {
        Arc::make_mut(sp).items.clear();
    }
    // Kept frames (including inside groups).
    let mut frames = std::collections::HashSet::new();
    for it in &items {
        it.walk(&mut |i| {
            if let designcraft_doc::Content::Text(_) = &i.content {
                frames.insert(i.id);
            }
        });
    }
    // Spread 0 takes the pages of the spread the selection is on, so the items' spread
    // coordinates are measured against the pages they sat on (Paste in Place, the craft-objects page).
    let source = keep.iter().find_map(|id| st.doc.find(*id)).and_then(|loc| st.doc.spread(loc.spread)).map(|sp| sp.pages.clone());
    if let Some(sp) = d.spreads.first_mut() {
        let sp = Arc::make_mut(sp);
        sp.items = items.into();
        if let Some(pages) = source {
            sp.pages = pages;
        }
    }
    // A text frame anchored in a copied frame's text (as IDML import makes them) is in its host's
    // story, not among the items: keep it, and the ones anchored in its text in turn, or the copy
    // pointed at a story the clipping didn't have and pasted the anchored frame empty.
    let mut kept: std::collections::HashSet<designcraft_doc::StoryId> =
        d.stories.iter().filter(|(_, st)| st.frames.iter().any(|f| frames.contains(f))).map(|(id, _)| *id).collect();
    // Nothing to scan when no story is kept (a copied graphic).
    while !kept.is_empty() {
        let mut found = Vec::new();
        // Every anchored item once, group members included: `anchored_items` lists them.
        for (owner, it) in d.anchored_items() {
            if !kept.contains(&owner) {
                continue;
            }
            if let designcraft_doc::Content::Text(tf) = &it.content {
                found.push((it.id, tf.story));
            }
        }
        let before = kept.len();
        for (frame, story) in found {
            frames.insert(frame);
            kept.insert(story);
        }
        // Each pass keeps at least one more story or stops: there are finitely many.
        if kept.len() == before {
            break;
        }
    }
    // Parent spreads aren't part of a clipping; stories keep only the copied frames.
    for p in d.parents.iter_mut() {
        Arc::make_mut(p).items.clear();
    }
    d.stories.retain(|_, st| st.frames.iter().any(|f| frames.contains(f)));
    for st in d.stories.values_mut() {
        Arc::make_mut(st).frames.retain(|f| frames.contains(f));
    }
    // Graphics on the items and in the kept stories (anchored objects, graphic cells, notes), and
    // the ICC bytes of the colour profiles the clipping keeps for Paste's colour policy.
    let assets = d.used_assets();
    d.assets.retain(|k, _| assets.contains(k));
    // The hyperlinks of the copied objects and text come along; a paste copies them with their sources.
    let mut copied = std::collections::HashSet::new();
    for it in d.spreads.iter().flat_map(|sp| sp.items.iter()) {
        it.walk(&mut |i| {
            copied.insert(i.id);
        });
    }
    copied.extend(d.anchored_items().iter().map(|(_, it)| it.id));
    d.hyperlinks.retain(|h| match &h.source {
        designcraft_doc::HyperlinkSource::Item { id } => copied.contains(id),
        designcraft_doc::HyperlinkSource::Text { story, .. } => d.stories.contains_key(story),
    });
    d.bookmarks.clear();
    Ok(d)
}

/// A placed graphic on its own, as InDesign copies one selected with Direct Selection: a frame of
/// the whole graphic's bounds (uncropped), where the graphic sits on the spread (`parent` is the
/// frame's parent transform), without the frame's fill, stroke or effects.
fn graphic_alone(frame: &designcraft_doc::Item, g: &designcraft_doc::Graphic, parent: designcraft_geom::Affine) -> designcraft_doc::Item {
    let r = designcraft_geom::Rect::new(0.0, 0.0, g.size.0, g.size.1);
    let mut it = designcraft_doc::Item::new(frame.id, frame.layer, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
    it.xf = parent * frame.xf * g.xf;
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        xf: designcraft_geom::Affine::IDENTITY,
        auto_fit: designcraft_doc::Fitting::None,
        crop: [0.0; 4],
        ..g.clone()
    });
    it
}

mod cells;
mod cells_copy;
mod copy_formats;
pub(crate) use copy_formats::spread_png;
pub use copy_formats::{ClipboardFormats, CopiedObjects, CopiedTable, copied_objects, copied_table};

#[cfg(test)]
mod cells_paste_tests;
#[cfg(test)]
mod object_cut_clipboard_tests;
#[cfg(test)]
mod text_clipboard_tests;

fn paste_into(s: &mut Session, p: &Value) -> Result<Value> {
    use super::object::RemoveKeep;
    if p.get("text").is_some() {
        return Err(super::bad("edit.pasteInto", "Paste Into requires clipboard objects"));
    }
    if p.get("id").is_some_and(|id| id.as_u64().is_none()) {
        return Err(super::bad("edit.pasteInto", "`id` must be a non-negative integer"));
    }
    let clip = s.clipboard.as_ref().map(|c| c.doc.clone()).ok_or_else(|| super::bad("edit.pasteInto", "the clipboard holds no objects"))?;
    let target = match super::id_param(p, "id") {
        Some(id) => id,
        None => {
            let st = s.doc()?;
            match st.selection.items.as_slice() {
                [one] => *one,
                _ => return Err(super::bad("edit.pasteInto", "select one frame to paste into")),
            }
        }
    };
    let ids: Vec<ItemId> = clip.spreads.first().map(|sp| sp.items.iter().map(|i| i.id).collect()).unwrap_or_default();
    if ids.is_empty() {
        return Err(super::bad("edit.pasteInto", "the clipboard holds no objects"));
    }
    let clip = match clip_in_profiles(s, p, clip, "edit.pasteInto")? {
        Ok(clip) => clip,
        Err(question) => return Ok(question),
    };
    let copied_from = copy_from(s);
    let mut copy = super::object::CopiedFieldNames::from_source(super::object::clip_source(s));
    s.edit(|d, sel| {
        let loc = d.find(target).ok_or(designcraft_doc::DocError::NoItem(target))?;
        let frame = d.item_at(&loc).ok_or(designcraft_doc::DocError::NoItem(target))?.clone();
        if frame.is_group() || frame.is_text_frame() {
            return Err(super::bad("edit.pasteInto", "paste into a graphic or empty frame (not a group or text frame)"));
        }
        let world = d.parent_xf(&loc) * frame.xf;
        // Copies on the frame's spread (stories and images come along), then nested in the frame.
        let at = designcraft_geom::Vec2::ZERO;
        let new = super::object::duplicate_from_sharing_names_across(d, &clip, &ids, loc.spread, at, &mut copy, copied_from)?;
        let mut kids = Vec::new();
        for id in &new {
            kids.push(d.remove_item_keep_story(*id)?);
        }
        // Centre the content on the frame when it doesn't overlap it (like InDesign).
        let fb = frame.bounds();
        let cb = kids.iter().map(|k| k.bounds()).reduce(|a, b| a.union(b)).unwrap_or(fb);
        let shift = if cb.intersect(fb).area() > 0.0 { designcraft_geom::Vec2::ZERO } else { fb.center().to_vec2() - cb.center().to_vec2() };
        let inv = world.inverse();
        let kids: Vec<Arc<designcraft_doc::Item>> = kids
            .into_iter()
            .map(|mut k| {
                k.xf = inv * designcraft_geom::Affine::translate(shift) * k.xf;
                Arc::new(k)
            })
            .collect();
        let it = d.item_mut(target).ok_or(designcraft_doc::DocError::NoItem(target))?;
        it.content = designcraft_doc::Content::Group { items: kids };
        *sel = Selection::items(vec![target]);
        Ok(super::object::with_dropped_actions(json!({"id": target.0, "items": new.len()}), &copy))
    })
}

#[cfg(test)]
mod paste_into_tests {
    use super::*;

    #[test]
    fn paste_into_with_an_explicit_frame_ignores_an_insertion_point() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [250, 250, 350, 350]})).unwrap()["id"].as_u64().unwrap();
        let story =
            s.execute("frame.create", &json!({"rect": [72, 400, 300, 480], "content": "text", "text": "target"})).unwrap()["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        s.execute("edit.pasteInto", &json!({"id": frame})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.item(ItemId(frame)).unwrap().has_nested_items(), "the named frame takes the paste");
        assert_eq!(d.story(designcraft_doc::StoryId(story)).unwrap().text, "target", "the text is untouched");
        d.check().unwrap();
    }

    #[test]
    fn paste_into_with_a_malformed_id_is_refused_whatever_is_selected() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [250, 250, 350, 350]})).unwrap()["id"].as_u64().unwrap();
        let story =
            s.execute("frame.create", &json!({"rect": [72, 400, 300, 480], "content": "text", "text": "target"})).unwrap()["story"].as_u64().unwrap();
        for (command, selection) in [("selection.set", json!({"ids": [frame]})), ("text.select", json!({"story": story, "anchor": 0, "focus": 0}))] {
            s.execute(command, &selection).unwrap();
            for id in [json!("12"), json!(12.5), json!(-1), json!(null)] {
                let r = s.execute("edit.pasteInto", &json!({"id": id}));
                assert!(r.is_err(), "{command}, id {id}: {r:?}");
            }
        }
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(designcraft_doc::StoryId(story)).unwrap().text, "target", "the text is untouched");
        assert!(!d.item(ItemId(frame)).unwrap().has_nested_items(), "the selected frame stays empty");
        d.check().unwrap();
    }

    #[test]
    fn paste_into_nests_and_clips() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [a], "swatch": "[Black]"})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [150, 150, 250, 250]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        s.execute("selection.set", &json!({"ids": [frame]})).unwrap();
        s.execute("edit.pasteInto", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.spreads[0].items.len(), 1, "the black square is inside the frame now");
        let f = d.item(ItemId(frame)).unwrap();
        assert!(f.has_nested_items() && !f.is_group());
        assert_eq!(f.bounds(), designcraft_geom::Rect::new(150.0, 150.0, 250.0, 250.0), "bounds stay the frame's");
        // Rendered clipped: black inside the frame, nothing outside it.
        let cache = designcraft_compose::Cache::new();
        let mut r = designcraft_render::Renderer::new();
        let img = r.render_page(&d, &cache, 0, 1.0, false, &Default::default()).unwrap();
        assert!(img.pixel(200, 200)[0] < 90, "{:?}", img.pixel(200, 200));
        assert!(img.pixel(120, 120)[0] > 200, "{:?}", img.pixel(120, 120));
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn a_selected_graphic_copies_and_clears_on_its_own() {
        let dir = std::env::temp_dir().join(format!("dc-graphic-alone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("photo.png");
        std::fs::write(&png, designcraft_render::Rendered { width: 200, height: 100, pixels: vec![40u8; 200 * 100 * 4] }.to_png()).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // A square frame showing the middle of a wide photo (cropped left and right).
        let frame = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"path": png.to_string_lossy(), "frame": frame})).unwrap();
        s.execute("object.fit", &json!({"mode": "fillProportionally", "ids": [frame]})).unwrap();
        s.execute("object.stroke", &json!({"ids": [frame], "swatch": "[Black]", "weight": 4})).unwrap();
        // Direct Selection on the photo, Copy: the whole photo, where it is, without the frame's stroke.
        s.execute("selection.set", &json!({"ids": [frame], "content": true})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let clip = s.clipboard.clone().unwrap().doc;
        let it = &clip.spreads[0].items[0];
        assert!(matches!(&it.content, designcraft_doc::Content::Graphic(g) if g.crop == [0.0; 4]));
        assert_eq!(it.bounds(), designcraft_geom::Rect::new(50.0, 100.0, 250.0, 200.0));
        assert!(it.stroke.weight == 0.0 || it.stroke.swatch == "[None]", "{:?}", it.stroke);
        // Paste Into a shape over it: the photo lands in place, inside the shape.
        let shape = s.execute("frame.create", &json!({"rect": [60, 90, 240, 210], "shape": "ellipse"})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [shape]})).unwrap();
        s.execute("edit.pasteInto", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let kid = d.item(ItemId(shape)).unwrap().children()[0].clone();
        let at = d.parent_xf(&d.find(kid.id).unwrap()) * kid.xf;
        assert!((at * designcraft_geom::Point::new(0.0, 0.0) - designcraft_geom::Point::new(50.0, 100.0)).hypot() < 1e-6);
        assert!((at * designcraft_geom::Point::new(200.0, 100.0) - designcraft_geom::Point::new(250.0, 200.0)).hypot() < 1e-6);
        // Delete with the photo selected: the frame stays, empty.
        s.execute("selection.set", &json!({"ids": [frame], "content": true})).unwrap();
        assert_eq!(s.execute("edit.clear", &json!({})).unwrap()["deleted"], 1);
        let d = s.doc().unwrap().doc.clone();
        assert!(matches!(d.item(ItemId(frame)).unwrap().content, designcraft_doc::Content::Unassigned));
        assert_eq!(s.doc().unwrap().selection, Selection::items(vec![ItemId(frame)]));
        d.check().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod paste_tests {
    use super::*;
    use designcraft_geom::Rect;

    fn pasted(s: &mut Session, id: &str, p: Value) -> (SpreadRef, Rect) {
        let new = ItemId(s.execute(id, &p).unwrap()["ids"][0].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        (d.find(new).unwrap().spread, d.item(new).unwrap().bounds())
    }

    /// Paste and Paste in Place put the objects on the spread they are given (the first without one).
    #[test]
    fn paste_puts_the_objects_on_the_given_spread() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [36, 36, 136, 136]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 2})), (SpreadRef::Doc(2), Rect::new(36.0, 36.0, 136.0, 136.0)));
        assert_eq!(pasted(&mut s, "edit.paste", json!({"spread": 1})), (SpreadRef::Doc(1), Rect::new(48.0, 48.0, 148.0, 148.0)));
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({})).0, SpreadRef::Doc(0));
        // A spread the document doesn't have: an error, and nothing is pasted.
        let before = s.doc().unwrap().doc.clone();
        assert!(s.execute("edit.paste", &json!({"spread": 9})).is_err());
        assert_eq!(s.doc().unwrap().doc, before);
        before.check().unwrap();
    }

    /// With facing pages the first page sits alone, right of the spine. An object keeps its side
    /// of the spine when it is pasted in place on another spread.
    #[test]
    fn paste_in_place_keeps_the_side_of_the_spine() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
        let w = s.doc().unwrap().doc.settings.page_width;
        // On page 3, the right-hand page of the second spread.
        let a = s.execute("frame.create", &json!({"spread": 1, "rect": [w + 36.0, 36, w + 136.0, 136]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.cut", &json!({})).unwrap();
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 0})), (SpreadRef::Doc(0), Rect::new(36.0, 36.0, 136.0, 136.0)));
        // And back from page 1.
        s.execute("edit.cut", &json!({})).unwrap();
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 1})), (SpreadRef::Doc(1), Rect::new(w + 36.0, 36.0, w + 136.0, 136.0)));
        // Page 4 sits alone left of the spine: the object stays right of it, off the page.
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 2})), (SpreadRef::Doc(2), Rect::new(w + 36.0, 36.0, w + 136.0, 136.0)));
    }

    /// A single-sided page has no spine: an object keeps its distance from the page's left edge,
    /// whatever the page widths, and pastes as right-hand content into a facing-pages document.
    #[test]
    fn paste_in_place_from_a_single_sided_page_measures_from_its_left_edge() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [2], "width": 400, "height": 792})).unwrap();
        let a = s.execute("frame.create", &json!({"spread": 1, "rect": [36, 36, 136, 136]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 0})), (SpreadRef::Doc(0), Rect::new(36.0, 36.0, 136.0, 136.0)));
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        let w = s.doc().unwrap().doc.settings.page_width;
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({})), (SpreadRef::Doc(0), Rect::new(36.0, 36.0, 136.0, 136.0)));
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 1})), (SpreadRef::Doc(1), Rect::new(w + 36.0, 36.0, w + 136.0, 136.0)));
    }

    /// A frame with `Host` text and, anchored at its start, a text frame with `Inner`; anchored
    /// in that one's text, if `nested`, another with `Deepest`, as IDML import makes them (the
    /// commands don't anchor text frames). Returns the host frame.
    fn host_with_anchored_text_frames(s: &mut Session, nested: bool) -> ItemId {
        use designcraft_doc::{AnchoredObject, ParaFormat, SpreadRef};
        s.execute("file.new", &json!({})).unwrap();
        let host =
            s.execute("frame.create", &json!({"rect": [36, 36, 400, 400], "content": "text", "text": "Host"})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            let layer = d.default_layer();
            let host_sid = d.item(ItemId(host)).and_then(|i| i.text_frame()).map(|t| t.story).unwrap();
            // Anchor a new text frame holding `text` in story `into`, and give back its story.
            let anchor_frame = |d: &mut designcraft_doc::Document, into: designcraft_doc::StoryId, text: &str| {
                let (id, sid) = d
                    .add_text_frame(SpreadRef::Doc(0), designcraft_geom::Rect::new(0.0, 0.0, 80.0, 40.0), layer, text, ParaFormat::default())
                    .unwrap();
                let item = d.item(id).unwrap().clone();
                let story = d.stories.get(&sid).unwrap().clone();
                d.remove_item(id).unwrap();
                d.stories.insert(sid, story);
                d.story_mut(into).unwrap().insert_object(0, AnchoredObject { item, position: Default::default(), caption_id: None });
                sid
            };
            let inner = anchor_frame(d, host_sid, "Inner");
            if nested {
                anchor_frame(d, inner, "Deepest");
            }
            d.check().unwrap();
            Ok(())
        })
        .unwrap();
        ItemId(host)
    }

    /// The text of every text frame anchored in the story of frame `host` of the active document,
    /// and in theirs, depth first.
    fn anchored_texts(s: &Session, host: ItemId) -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        // Without the marks the text holds for what is anchored in it.
        let text = |x: &designcraft_doc::Story| -> String { designcraft_doc::without_markers(&x.text).collect() };
        let mut out = Vec::new();
        let mut todo = vec![d.item(host).unwrap().text_frame().unwrap().story];
        while let Some(sid) = todo.pop() {
            let Some(st) = d.story(sid) else {
                out.push("<missing story>".into());
                continue;
            };
            for o in &st.objects {
                if let Some(tf) = o.item.text_frame() {
                    out.push(d.story(tf.story).map_or("<missing story>".into(), text));
                    todo.push(tf.story);
                }
            }
        }
        out
    }

    /// A text frame anchored in a copied frame's text keeps its text through copy and paste, into
    /// another document or the same one, and so does one anchored in that. The clipboard used to
    /// keep only the stories of the frames among the copied items, so an anchored frame pasted
    /// empty: its story wasn't on the clipboard and the paste made it an empty one.
    #[test]
    fn a_text_frame_anchored_in_a_copied_frame_keeps_its_text() {
        for nested in [false, true] {
            let mut s = Session::new();
            let host = host_with_anchored_text_frames(&mut s, nested);
            let expected: Vec<String> = if nested { vec!["Inner".into(), "Deepest".into()] } else { vec!["Inner".into()] };
            assert_eq!(anchored_texts(&s, host), expected, "the original");
            s.execute("selection.set", &json!({"ids": [host.0]})).unwrap();
            s.execute("edit.copy", &json!({})).unwrap();
            for other in [true, false] {
                if other {
                    s.execute("file.new", &json!({})).unwrap();
                }
                let pasted = ItemId(s.execute("edit.paste", &json!({})).unwrap()["ids"][0].as_u64().unwrap());
                assert_eq!(anchored_texts(&s, pasted), expected, "nested {nested}, into another document {other}");
                s.doc().unwrap().doc.check().unwrap();
                if other {
                    s.execute("file.close", &json!({})).unwrap();
                }
            }
        }
    }

    /// The same for a text frame inside a group anchored in the copied frame's text, as IDML
    /// import anchors an InDesign group: the group's members are anchored items too.
    #[test]
    fn a_text_frame_in_an_anchored_group_keeps_its_text() {
        use designcraft_doc::{AnchoredObject, Content, Item, ParaFormat, Shape, SpreadRef};
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = ItemId(
            s.execute("frame.create", &json!({"rect": [36, 36, 400, 400], "content": "text", "text": "Host"})).unwrap()["id"].as_u64().unwrap(),
        );
        s.edit(|d, _| {
            let layer = d.default_layer();
            let host_sid = d.item(host).and_then(|i| i.text_frame()).map(|t| t.story).unwrap();
            let (id, sid) = d
                .add_text_frame(SpreadRef::Doc(0), designcraft_geom::Rect::new(0.0, 0.0, 80.0, 40.0), layer, "Grouped", ParaFormat::default())
                .unwrap();
            let child = d.item(id).unwrap().clone();
            let story = d.stories.get(&sid).unwrap().clone();
            d.remove_item(id).unwrap();
            d.stories.insert(sid, story);
            let mut group = Item::new(ItemId(d.alloc()), layer, Shape::Group, Default::default());
            group.content = Content::Group { items: vec![Arc::new(child)] };
            d.story_mut(host_sid).unwrap().insert_object(0, AnchoredObject { item: group, position: Default::default(), caption_id: None });
            d.check().unwrap();
            Ok(())
        })
        .unwrap();
        // The texts of the text frames in the groups anchored in frame `f`'s story.
        let grouped = |s: &Session, f: ItemId| -> Vec<String> {
            let d = &s.doc().unwrap().doc;
            let st = d.story(d.item(f).unwrap().text_frame().unwrap().story).unwrap();
            st.objects
                .iter()
                .flat_map(|o| {
                    o.item
                        .children()
                        .iter()
                        .filter_map(|c| c.text_frame())
                        .map(|tf| d.story(tf.story).map_or("<missing story>".into(), |x| x.text.clone()))
                })
                .collect()
        };
        assert_eq!(grouped(&s, host), ["Grouped"]);
        s.execute("selection.set", &json!({"ids": [host.0]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        let pasted = ItemId(s.execute("edit.paste", &json!({})).unwrap()["ids"][0].as_u64().unwrap());
        assert_eq!(grouped(&s, pasted), ["Grouped"]);
        s.doc().unwrap().doc.check().unwrap();
    }

    /// A copied text frame's clipping holds the files its anchored graphics show.
    #[test]
    fn copied_text_frames_keep_the_graphics_anchored_in_their_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![200u8; 64] }.to_png();
        let placed = s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "a.png", "x": 72, "y": 72})).unwrap();
        let (g, aid) = (ItemId(placed["id"].as_u64().unwrap()), designcraft_doc::AssetId(placed["asset"].as_u64().unwrap()));
        let f = ItemId(s.execute("frame.create", &json!({"rect": [36, 200, 300, 400], "content": "text"})).unwrap()["id"].as_u64().unwrap());
        s.edit(|d, _| {
            let it = d.item(g).cloned().ok_or(designcraft_doc::DocError::NoItem(g))?;
            let sid = d.item(f).and_then(|i| i.text_frame()).map(|t| t.story).ok_or(designcraft_doc::DocError::NoItem(f))?;
            super::super::anchored::anchor_items(d, sid, None, 0, vec![it], &Default::default())?;
            Ok(())
        })
        .unwrap();
        s.execute("selection.set", &json!({"ids": [f.0]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let clip = s.clipboard.clone().unwrap().doc;
        assert_eq!(clip.assets.keys().copied().collect::<Vec<_>>(), [aid]);
    }

    /// A selection can name an object that is gone (here the copy that Undo removed). Copy
    /// measures from the spread of the first selected object that is still there.
    #[test]
    fn copy_measures_from_the_first_selected_object_that_exists() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        let w = s.doc().unwrap().doc.settings.page_width;
        let a = s.execute("frame.create", &json!({"spread": 1, "rect": [w + 36.0, 36, w + 136.0, 136]})).unwrap()["id"].as_u64().unwrap();
        s.execute("selection.set", &json!({"ids": [a]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let gone = s.execute("edit.paste", &json!({"spread": 1})).unwrap()["ids"][0].as_u64().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().selection.items, [ItemId(a)], "Undo restores the selection from before the paste");
        s.doc_mut().unwrap().selection.items = vec![ItemId(gone), ItemId(a)];
        s.execute("edit.copy", &json!({})).unwrap();
        assert_eq!(pasted(&mut s, "edit.pasteInPlace", json!({"spread": 1})), (SpreadRef::Doc(1), Rect::new(w + 36.0, 36.0, w + 136.0, 136.0)));
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    fn text_session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello"})).unwrap();
        let sid = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 5})).unwrap();
        s
    }

    fn size(s: &mut Session) -> f64 {
        s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["size"].as_f64().unwrap()
    }

    fn preview_size(s: &mut Session, v: f64) {
        s.execute("edit.preview", &json!({"label": "Size", "command": "type.char", "params": {"attrs": {"size": v}}})).unwrap();
    }

    #[test]
    fn previews_show_on_the_page_and_commit_as_one_undo_step() {
        let mut s = text_session();
        let (before, undo) = (size(&mut s), s.doc().unwrap().history.undo.len());
        for v in [20.0, 30.0, 40.0] {
            preview_size(&mut s, v);
            assert_eq!(size(&mut s), v, "each preview replaces the last");
        }
        assert_eq!(s.doc().unwrap().history.undo.len(), undo, "no undo step while previewing");
        s.execute("edit.commitPreview", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1);
        assert!(s.doc().unwrap().interaction.is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(size(&mut s), before);
    }

    /// A preview whose command fails closes again, so the next edit is its own undo step.
    #[test]
    fn a_failed_preview_leaves_no_preview_open() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("edit.preview", &json!({"label": "Size", "command": "type.char", "params": {"attrs": {"size": 20}}}));
        assert!(r.is_err(), "nothing selected: type.char fails");
        assert!(s.doc().unwrap().interaction.is_none());
        let steps = s.doc().unwrap().history.undo.len();
        s.execute("frame.create", &json!({"rect": [72, 72, 144, 144]})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), steps + 1);
    }

    #[test]
    fn a_cancelled_preview_leaves_the_document_as_it_was() {
        let mut s = text_session();
        let (before, undo) = (size(&mut s), s.doc().unwrap().history.undo.len());
        preview_size(&mut s, 50.0);
        s.execute("edit.cancelPreview", &json!({})).unwrap();
        assert_eq!(size(&mut s), before);
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        // Committing with nothing open does nothing.
        s.execute("edit.commitPreview", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
    }

    #[test]
    fn only_edits_are_previewed_and_another_interaction_is_left_alone() {
        let mut s = text_session();
        for command in ["edit.preview", "edit.undo", "type.selectionAttrs", "no.such.command"] {
            assert!(s.execute("edit.preview", &json!({"label": "X", "command": command})).is_err(), "{command}");
        }
        assert!(s.execute("edit.preview", &json!({"command": "type.char"})).is_err(), "needs a label");
        s.begin_interaction("Move").unwrap();
        assert!(s.execute("edit.preview", &json!({"label": "Size", "command": "type.char", "params": {"attrs": {"size": 20}}})).is_err());
        assert_eq!(s.doc().unwrap().interaction.as_ref().unwrap().label, "Move");
    }
}

#[cfg(test)]
mod paste_swatch_tests {
    use designcraft_color::{Color, Swatch, SwatchValue};
    use designcraft_doc::ItemId;
    use serde_json::json;

    use crate::Session;

    fn names(s: &Session) -> Vec<String> {
        s.doc().unwrap().doc.swatches.iter().map(|w| w.name.clone()).collect()
    }

    /// Objects pasted into another document keep their colours: the swatches they name come
    /// along, with the base of a tint, and a name the other document has keeps its own colour. Until
    /// now they came without them, and a frame filled with a swatch pasted blank (#1743).
    #[test]
    fn objects_pasted_into_another_document_bring_the_swatches_they_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        for (name, color) in [("Brand", "#e05010"), ("Text Green", "#108040"), ("Shared", "#ff0000"), ("Unused", "#123456"), ("Deep Blue", "#102080")]
        {
            s.execute("swatch.create", &json!({"name": name, "color": color})).unwrap();
        }
        s.edit(|d, _| {
            d.swatches.push(Swatch {
                name: "Deep Blue 40%".into(),
                value: SwatchValue::Tint { base: "Deep Blue".into(), tint: 0.4 },
                locked: false,
                named: true,
                hidden: false,
            });
            Ok(())
        })
        .unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [rect], "swatch": "Brand"})).unwrap();
        s.execute("object.stroke", &json!({"ids": [rect], "swatch": "Deep Blue 40%", "weight": 2})).unwrap();
        let shared = s.execute("frame.create", &json!({"rect": [72, 220, 200, 300]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [shared], "swatch": "Shared"})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [220, 72, 400, 200], "content": "text", "text": "Hello"})).unwrap();
        let (text, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fill": "Text Green"}})).unwrap();
        s.execute("selection.set", &json!({"ids": [rect, shared, text]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();

        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Shared", "color": "#0000ff"})).unwrap();
        let before = names(&s);
        let pasted: Vec<u64> = s.execute("edit.paste", &json!({})).unwrap()["ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        let d = &s.doc().unwrap().doc;
        let added: Vec<String> = names(&s).into_iter().filter(|n| !before.contains(n)).collect();
        assert_eq!(added, ["Brand", "Text Green", "Deep Blue", "Deep Blue 40%"], "the used swatches and the tint's base, in the source's order");
        let it = d.item(ItemId(pasted[0])).unwrap();
        assert_eq!((it.fill.swatch.as_str(), it.stroke.swatch.as_str()), ("Brand", "Deep Blue 40%"));
        assert_eq!(d.resolve_color("Brand", 1.0), Some(Color::rgb(224.0 / 255.0, 80.0 / 255.0, 16.0 / 255.0)), "the source's colour");
        assert_eq!(d.resolve_color("Shared", 1.0), Some(Color::rgb(0.0, 0.0, 1.0)), "a name this document has keeps its colour");
        let story = d.item(ItemId(pasted[2])).unwrap().text_frame().unwrap().story;
        assert!(d.story(story).unwrap().chars.iter().any(|r| r.format.over.fill.as_deref() == Some("Text Green")));
        // One undo step takes the swatches away with the objects.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(names(&s), before);
        // Pasting again within the source document adds nothing.
        s.execute("file.close", &json!({})).unwrap();
        let before = names(&s);
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(names(&s), before);
    }

    /// The same for copied text: pasted into another document's text, or with nothing selected
    /// as a new frame, it brings the swatches it names, with the base of a tint, and a name the
    /// other document has keeps its own colour. Without them the text drew invisible.
    #[test]
    fn text_pasted_into_another_document_brings_the_swatches_it_names() {
        for into_frame in [true, false] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            for (name, color) in [("Leaf", "#2a9d3a"), ("Shared", "#ff0000"), ("Unused", "#123456"), ("Deep Blue", "#102080")] {
                s.execute("swatch.create", &json!({"name": name, "color": color})).unwrap();
            }
            s.edit(|d, _| {
                d.swatches.push(Swatch {
                    name: "Deep Blue 40%".into(),
                    value: SwatchValue::Tint { base: "Deep Blue".into(), tint: 0.4 },
                    locked: false,
                    named: true,
                    hidden: false,
                });
                Ok(())
            })
            .unwrap();
            let sid = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "one two three"})).unwrap()["story"]
                .as_u64()
                .unwrap();
            for (range, swatch) in [([0, 3], "Leaf"), ([4, 7], "Deep Blue 40%"), ([8, 13], "Shared")] {
                s.execute("text.select", &json!({"story": sid, "anchor": range[0], "focus": range[1]})).unwrap();
                s.execute("type.char", &json!({"attrs": {"fill": swatch}})).unwrap();
            }
            s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 13})).unwrap();
            let copied = s.execute("edit.copy", &json!({})).unwrap();

            s.execute("file.new", &json!({})).unwrap();
            s.execute("swatch.create", &json!({"name": "Shared", "color": "#0000ff"})).unwrap();
            let before = names(&s);
            if into_frame {
                s.execute("selection.set", &json!({"ids": []})).unwrap();
                s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap();
            } else {
                let to = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap()["story"]
                    .as_u64()
                    .unwrap();
                s.execute("text.select", &json!({"story": to, "anchor": 0, "focus": 0})).unwrap();
                s.execute("edit.paste", &json!({})).unwrap();
            }
            let d = &s.doc().unwrap().doc;
            let added: Vec<String> = names(&s).into_iter().filter(|n| !before.contains(n)).collect();
            assert_eq!(added, ["Leaf", "Deep Blue", "Deep Blue 40%"], "into a new frame: {into_frame}");
            assert_eq!(d.resolve_color("Shared", 1.0), Some(Color::rgb(0.0, 0.0, 1.0)), "a name this document has keeps its colour");
            assert!(d.stories.values().any(|st| st.chars.iter().any(|r| r.format.over.fill.as_deref() == Some("Deep Blue 40%"))));
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(names(&s), before, "undo takes them away: into a new frame: {into_frame}");
        }
    }

    /// Objects pasted at a text insertion point of another document are anchored there instead
    /// of placed on the page, and they bring their swatches too.
    #[test]
    fn objects_pasted_into_text_of_another_document_bring_their_swatches() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Brand", "color": "#e05010"})).unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [72, 72, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [rect], "swatch": "Brand"})).unwrap();
        s.execute("selection.set", &json!({"ids": [rect]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();

        s.execute("file.new", &json!({})).unwrap();
        let sid =
            s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "ab"})).unwrap()["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 1, "focus": 1})).unwrap();
        let before = names(&s);
        let r = s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(r["anchored"], 1, "{r}");
        let added: Vec<String> = names(&s).into_iter().filter(|n| !before.contains(n)).collect();
        assert_eq!(added, ["Brand"]);
    }

    /// A gradient swatch brought along whose stop names a swatch this document already has
    /// shows this document's colour at that stop, as its own uses of that swatch do.
    #[test]
    fn an_adopted_gradient_shows_this_documents_colour_for_a_shared_stop_swatch() {
        use designcraft_color::{Gradient, GradientKind, GradientStop};
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Shared", "color": "#ff0000"})).unwrap();
        s.edit(|d, _| {
            let shared = GradientStop { swatch: Some("Shared".into()), ..GradientStop::new(0.0, Color::rgb(1.0, 0.0, 0.0)) };
            let gradient = Gradient { kind: GradientKind::Linear, stops: vec![shared, GradientStop::new(1.0, Color::WHITE)] };
            d.swatches.push(Swatch { name: "Sunset".into(), value: SwatchValue::Gradient { gradient }, locked: false, named: true, hidden: false });
            Ok(())
        })
        .unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [rect], "swatch": "Sunset"})).unwrap();
        s.execute("selection.set", &json!({"ids": [rect]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();

        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Shared", "color": "#0000ff"})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        let Some(SwatchValue::Gradient { gradient }) = d.swatch("Sunset").map(|w| &w.value) else { panic!("Sunset came along") };
        assert_eq!(gradient.stops[0].swatch.as_deref(), Some("Shared"));
        assert_eq!(gradient.stops[0].color, Color::rgb(0.0, 0.0, 1.0), "this document's Shared");
    }

    /// A bevel's highlight and shadow name swatches too: pasted into another document they come
    /// along, and renaming one renames it there, as for the other effects.
    #[test]
    fn a_bevels_highlight_and_shadow_swatches_come_along_and_follow_a_rename() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Glint", "color": "#f0e070"})).unwrap();
        s.execute("swatch.create", &json!({"name": "Shade", "color": "#302010"})).unwrap();
        let rect = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            let b = &mut d.item_mut(ItemId(rect)).unwrap().effects.bevel;
            b.highlight = "Glint".into();
            b.shadow = "Shade".into();
            Ok(())
        })
        .unwrap();
        s.execute("swatch.options", &json!({"name": "Glint", "to": "Highlight"})).unwrap();
        let b = &s.doc().unwrap().doc.item(ItemId(rect)).unwrap().effects.bevel;
        assert_eq!((b.highlight.as_str(), b.shadow.as_str()), ("Highlight", "Shade"), "the rename reaches the bevel");
        s.execute("selection.set", &json!({"ids": [rect]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();

        s.execute("file.new", &json!({})).unwrap();
        let before = names(&s);
        s.execute("edit.paste", &json!({})).unwrap();
        let added: Vec<String> = names(&s).into_iter().filter(|n| !before.contains(n)).collect();
        assert_eq!(added, ["Highlight", "Shade"]);
    }

    /// A group selected together with an object in it was copied once whole and once as that object, and the two
    /// copies of the text frame shared one id: the saved document did not open.
    #[test]
    fn a_group_copied_with_one_of_its_members_pastes_once_and_reopens() {
        for (group_first, paste) in [(true, "edit.paste"), (false, "edit.paste"), (true, "edit.pasteInPlace")] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let text = s.execute("frame.create", &json!({"rect": [72, 72, 200, 120], "content": "text", "text": "Hello", "caret": false})).unwrap();
            let shape = s.execute("frame.create", &json!({"rect": [72, 200, 200, 260]})).unwrap();
            let group = s.execute("object.group", &json!({"ids": [text["id"], shape["id"]]})).unwrap();
            let ids = if group_first { [&group["id"], &text["id"]] } else { [&text["id"], &group["id"]] };
            s.execute("selection.set", &json!({"ids": ids})).unwrap();
            s.execute("edit.copy", &json!({})).unwrap();
            s.execute(paste, &json!({})).unwrap();

            let doc = &s.doc().unwrap().doc;
            let pasted = &s.doc().unwrap().selection.items;
            assert_eq!(pasted.len(), 1, "the group, not its member a second time");
            let copy = doc.item(pasted[0]).unwrap();
            let frame = copy.children().iter().find_map(|i| i.text_frame()).unwrap();
            assert_eq!(doc.story(frame.story).unwrap().text, "Hello");
            let reopened = designcraft_format::load(&designcraft_format::save(doc).unwrap()).expect("the saved document opens");
            assert_eq!(reopened, **doc);
        }
    }

    /// Paste brings text swatches along through nested groups and refuses to paste beyond
    /// the existing nesting guard without changing the destination swatches.
    #[test]
    fn nested_frames_bring_their_text_swatches_down_to_the_walks_depth() {
        for (depth, comes) in [(5usize, true), (70, false)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            s.execute("swatch.create", &json!({"name": "Text Green", "color": "#108040"})).unwrap();
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello"})).unwrap();
            let (frame, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
            s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 5})).unwrap();
            s.execute("type.char", &json!({"attrs": {"fill": "Text Green"}})).unwrap();
            // The frame inside `depth` groups, each the only member of the next.
            let top = s
                .edit(|d, _| {
                    let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
                    let at = sp.items.iter().position(|i| i.id == ItemId(frame)).unwrap();
                    let mut inner = (*sp.items.remove(at)).clone();
                    for _ in 0..depth {
                        let mut group = inner.clone();
                        group.id = ItemId(d.alloc());
                        group.content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(inner)] };
                        inner = group;
                    }
                    let top = inner.id.0;
                    std::sync::Arc::make_mut(&mut d.spreads[0]).items.push(std::sync::Arc::new(inner));
                    Ok(top)
                })
                .unwrap();
            s.execute("selection.set", &json!({"ids": [top]})).unwrap();
            s.execute("edit.copy", &json!({})).unwrap();
            s.execute("file.new", &json!({})).unwrap();
            let before = names(&s);
            let paste = s.execute("edit.paste", &json!({}));
            if !comes {
                let err = paste.expect_err("paste must refuse nesting beyond its limit");
                assert!(err.to_string().contains("too deeply to copy"), "{err}");
                assert_eq!(names(&s), before, "refused paste must not add swatches");
                continue;
            }
            paste.unwrap();
            let added: Vec<String> = names(&s).into_iter().filter(|n| !before.contains(n)).collect();
            assert!(added.iter().any(|name| name == "Text Green"), "{depth} groups deep: {added:?}");
        }
    }

    /// A frame duplicated into another document brings the swatches of everything inside its text:
    /// a table cell's fill and text, a footnote's text, and the text of a text frame anchored in it
    /// (text frames can come anchored from a file even though `anchored.insert` refuses them). A
    /// frame pasted through the clipboard brings all of that except the anchored frame's text.
    #[test]
    fn the_texts_inside_a_pasted_frames_story_bring_their_swatches() {
        use designcraft_doc::{AnchorPosition, AnchoredObject, Content, StoryId};
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        for (name, color) in [("Cell Fill", "#e0c000"), ("Cell Text", "#c000e0"), ("Note Text", "#00a0e0"), ("Inner Text", "#e05000")] {
            s.execute("swatch.create", &json!({"name": name, "color": color})).unwrap();
        }
        let host = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Host"})).unwrap();
        let (host_id, host_sid) = (host["id"].as_u64().unwrap(), host["story"].as_u64().unwrap());
        let inner = s.execute("frame.create", &json!({"rect": [450, 72, 550, 150], "content": "text", "text": "Inner"})).unwrap();
        let (inner_id, inner_sid) = (inner["id"].as_u64().unwrap(), inner["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": inner_sid, "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fill": "Inner Text"}})).unwrap();
        s.edit(|d, _| {
            // The inner frame anchored at the start of the host's text.
            let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
            let at = sp.items.iter().position(|i| i.id == ItemId(inner_id)).unwrap();
            let item = (*sp.items.remove(at)).clone();
            assert!(matches!(item.content, Content::Text(_)));
            let st = d.story_mut(StoryId(host_sid)).unwrap();
            st.insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
            // A one-cell table: a filled cell with coloured text.
            let mut t = designcraft_doc::Table::new(9001, 1, 1, 0, 0, 100.0);
            t.cells[0] = designcraft_doc::Cell::with_text("cell", designcraft_doc::ParaFormat::default());
            t.cells[0].fill = "Cell Fill".into();
            let n = t.cells[0].text.len();
            t.cells[0].text.format_chars(0..n, |f| f.over.fill = Some("Cell Text".into()));
            let end = st.len();
            st.insert_table(end, t);
            // A footnote whose text is coloured.
            let end = st.len();
            let id = st.insert_note(end, "note", designcraft_doc::ParaFormat::default()).unwrap();
            let note = std::sync::Arc::make_mut(st.notes.iter_mut().find(|n| n.id == id).unwrap());
            let n = note.text.len();
            note.text.format_chars(0..n, |f| f.over.fill = Some("Note Text".into()));
            Ok(())
        })
        .unwrap();
        // From the whole document, as placing one of its pages or a snippet copies: the anchored
        // frame's story is there to be read.
        let src = s.doc().unwrap().doc.clone();
        let mut dst = designcraft_doc::Document::new(&designcraft_doc::build::NewDocument::default());
        let before: Vec<String> = dst.swatches.iter().map(|w| w.name.clone()).collect();
        super::super::object::duplicate_from(&mut dst, &src, &[ItemId(host_id)], designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Vec2::ZERO)
            .unwrap();
        let mut added: Vec<String> = dst.swatches.iter().map(|w| w.name.clone()).filter(|n| !before.contains(n)).collect();
        added.sort();
        assert_eq!(added, ["Cell Fill", "Cell Text", "Inner Text", "Note Text"]);
        // The clipboard also keeps the stories of anchored frames, so all four names must arrive.
        s.execute("selection.set", &json!({"ids": [host_id]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        let before = names(&s);
        s.execute("edit.paste", &json!({})).unwrap();
        let mut added: Vec<String> = names(&s).into_iter().filter(|n| !before.contains(n)).collect();
        added.sort();
        assert_eq!(added, ["Cell Fill", "Cell Text", "Inner Text", "Note Text"]);
    }
}
