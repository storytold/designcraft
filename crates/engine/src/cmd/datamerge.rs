//! Data merge commands: one linked table, placeholders, preview, and a new merged document.
//!
//! `data.merge` used to duplicate pages inside the template. It now leaves the template and its
//! undo stack alone and appends a new document.

mod fill;
mod parse;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use designcraft_doc::{
    DataField, DataFieldKind, DataSource, Delimiter, DelimiterOrigin, Document, ItemId, MergeOptions, Page, Placeholder, PlaceholderAnchor,
    PlaceholderRole, Selection, SourceStatus, SpreadRef, StoryId,
};
use designcraft_geom::{Rect, Vec2};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, id_param, ok, str_param};
use crate::{DocState, Result, Session};
use fill::{FillReport, ImageCache, Maps, MissingImage, Sources, copy_item, fill_row, identity_map};
pub(crate) use parse::relative_between;
use parse::{Table, TileInput, select_records, status_of, table_from_bytes, table_from_grid, table_from_objects, tile};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use parse::fingerprint_from;
pub(crate) use parse::fingerprint_of;

pub(crate) fn fingerprint_from_path(path: &str) -> Option<designcraft_doc::Fingerprint> {
    fingerprint_of(Path::new(path))
}

const PARENT_WARNING: &str = "A parent-page placeholder was left unfilled.";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "data.source.select",
            "Select Data Source…",
            [],
            None,
            "{path | bytes|base64, name, delimiter?: comma|tab|semicolon, sheet?} → {fields, records, warnings}",
            has_doc,
            source_select
        ),
        cmd!("data.source.update", "Update Data Source", [], None, "{} → re-read the linked file", has_doc, source_update),
        cmd!("data.source.remove", "Remove Data Source", [], None, "{} → drop the source; placeholders stay", has_doc, source_remove),
        cmd!(
            query "data.fields",
            "Data Fields",
            [],
            None,
            "{csv? | rows? | path? | bytes? | base64?, name?, delimiter?, sheet?} → [{name, kind, uses}]; no params reads the linked source and does not attach one",
            has_doc,
            fields_cmd
        ),
        cmd!(
            "data.placeholder.add",
            "Insert Field",
            [],
            None,
            "{field, role?: text|image|qr|hyperlink, story?, at?, end?, item?} → {id}; an image field at a text insertion point merges as an inline image; with the insertion point in a table cell or a note → {cell: true, marker} (a typed marker, not an anchored placeholder; an image field there is an error unless role is text)",
            has_doc,
            placeholder_add
        ),
        cmd!("data.placeholder.remove", "Remove Field", [], None, "{id}", has_doc, placeholder_remove),
        cmd!(
            "data.options",
            "Data Merge Options",
            [],
            None,
            "{records?, one?, range?, perPage?, arrange?, insets?, columnSpacing?, rowSpacing?, fitting?, center?, linkImages?, limit?}",
            has_doc,
            options_cmd
        ),
        cmd!(query "data.preview", "Preview Record", [], None, "{record?: n} → fill the template with that record (session only)", has_doc, preview_cmd),
        cmd!(noundo "data.preview.stop", "Stop Preview", [], None, "{} → restore the unfilled template", has_doc, |_s, _| ok()),
        cmd!(
            "data.merge",
            "Create Merged Document…",
            [],
            None,
            "{csv? | rows? | path? | bytes? | base64?, name?, delimiter?, sheet?, records?, one?, range?, perPage?, arrange?, insets?, columnSpacing?, rowSpacing?, fitting?, center?, linkImages?, limit?, spread?: removed (passing it is an error)} → {records, pages, missingImages, oversetStories, warnings}",
            has_doc,
            merge_cmd
        ),
    ]
}

fn source_select(s: &mut Session, p: &Value) -> Result<Value> {
    let (mut source, report) = read_source(p).map_err(|e| bad("data.source.select", e))?;
    s.edit(move |d, _| {
        source.id = d.data_merge.sources.first().map(|src| src.id).unwrap_or_else(|| d.alloc());
        d.data_merge.sources.clear();
        d.data_merge.sources.push(source);
        Ok(report)
    })
}

/// Where a data source's file is, resolved against the document's file (`document`); `None` when
/// it has none or the path may not be followed ([`crate::io::document_path`]).
fn source_file(src: &DataSource, document: Option<&Path>) -> Option<PathBuf> {
    crate::io::document_path(src.path.as_deref()?, document).ok()
}

fn source_update(s: &mut Session, _p: &Value) -> Result<Value> {
    let (path, name, delimiter, resniff, sheet) = {
        let st = s.doc()?;
        let src = st.doc.data_merge.sources.first().ok_or_else(|| bad("data.source.update", "select a data source"))?;
        let path = src.path.clone().ok_or_else(|| bad("data.source.update", "this source has no file to update"))?;
        let at =
            crate::io::document_path(&path, st.path.as_deref().map(Path::new)).map_err(|why| bad("data.source.update", format!("{path}: {why}")))?;
        let resniff = src.delimiter_origin == DelimiterOrigin::Legacy
            && src.delimiter == Delimiter::Comma
            && src.fields.len() == 1
            && src.fields.first().is_some_and(|f| f.name.contains(['\t', ';']))
            && !fill::doc_references_any_field(&st.doc, &src.fields);
        let delimiter = if resniff { None } else { Some(src.delimiter) };
        (at.to_string_lossy().into_owned(), src.name.clone(), delimiter, resniff, src.sheet.clone())
    };
    let bytes = read_path(&path).map_err(|e| bad("data.source.update", e))?;
    let table = parse_file(&bytes, &name, delimiter, sheet.as_deref()).map_err(|e| bad("data.source.update", e))?;
    let report = json!({
        "fields": field_pairs(&table.fields),
        "records": table.rows.len(),
        "warnings": table.warnings.clone(),
    });
    s.edit(move |d, _| {
        let src = d.data_merge.sources.first_mut().ok_or_else(|| bad("data.source.update", "select a data source"))?;
        src.fields = table.fields;
        src.rows = table.rows;
        src.warnings = table.warnings;
        src.delimiter = table.delimiter;
        if resniff {
            src.delimiter_origin = DelimiterOrigin::Detected;
        }
        src.fingerprint = fingerprint_of(Path::new(&path));
        src.status = SourceStatus::Ok;
        Ok(report)
    })
}

fn source_remove(s: &mut Session, _p: &Value) -> Result<Value> {
    s.edit(|d, _| {
        d.data_merge.sources.clear();
        ok()
    })
}

fn fields_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    if payload_present(p) {
        let (table, _) = load_inline(p).map_err(|e| bad("data.fields", e))?;
        return Ok(fields_json(&table.fields, |_| 0));
    }
    let st = s.doc()?;
    let Some(src) = st.doc.data_merge.sources.first() else {
        return Ok(json!([]));
    };
    let doc = st.preview_stash.as_deref().unwrap_or(st.doc.as_ref());
    let placeholders = &doc.data_merge.placeholders;
    let mut marker_counts = std::collections::HashMap::<String, usize>::new();
    for (story_id, story) in &doc.stories {
        // The generated endnote frame repeats note text already counted in its owning story.
        if Some(*story_id) == doc.endnote_story {
            continue;
        }
        for (start, end, name) in fill::find_markers(&story.text) {
            // A bound placeholder already accounts for its marker in the usage count.
            let covered = placeholders.iter().any(|ph| {
                matches!((&ph.role, &ph.anchor), (PlaceholderRole::Text | PlaceholderRole::Image, PlaceholderAnchor::Text { story, start: a, end: b })
                    if story == story_id && start < *b && end > *a)
            });
            if !covered {
                *marker_counts.entry(name).or_default() += 1;
            }
        }
        fill::count_nested_markers(story, &mut marker_counts, 0);
    }
    Ok(fields_json(&src.fields, |name| placeholders.iter().filter(|ph| ph.field == name).count() + marker_counts.get(name).copied().unwrap_or(0)))
}

fn placeholder_add(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "field").ok_or_else(|| bad("data.placeholder.add", "missing `field`"))?.to_string();
    s.edit(|d, sel| add_placeholder(d, sel, p, &name))
}

fn placeholder_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p.get("id").and_then(Value::as_u64).ok_or_else(|| bad("data.placeholder.remove", "missing `id`"))?;
    s.edit(move |d, _| {
        let Some(ph) = d.data_merge.placeholders.iter().find(|ph| ph.id == id).cloned() else {
            return Err(bad("data.placeholder.remove", "no placeholder"));
        };
        if let PlaceholderAnchor::Text { story, start, end } = ph.anchor {
            let marker = format!("<<{}>>", ph.field);
            let matches = d.story(story).and_then(|st| st.text.get(start..end)).is_some_and(|t| t == marker);
            if matches {
                if let Some(st) = d.story_mut(story) {
                    let end = end.min(st.text.len());
                    let start = start.min(end);
                    st.replace(start..end, "");
                }
                d.adjust_text_ranges(story, start..end, 0);
            }
        }
        d.data_merge.placeholders.retain(|ph| ph.id != id);
        ok()
    })
}

fn options_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    s.edit(|d, _| {
        apply_options(&mut d.data_merge.options, p).map_err(|e| bad("data.options", e))?;
        validate(&d.data_merge.options).map_err(|e| bad("data.options", e))?;
        serde_json::to_value(&d.data_merge.options).map_err(|e| bad("data.options", e.to_string()))
    })
}

fn preview_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc_mut()?;
    let source = st.doc.data_merge.sources.first().cloned().ok_or_else(|| bad("data.preview", "select a data source"))?;
    if source.rows.is_empty() {
        return Err(bad("data.preview", "no records"));
    }
    let max = source.rows.len() as u64;
    let record = p.get("record").and_then(Value::as_u64).unwrap_or(1).clamp(1, max);
    let base = if let Some(stash) = &st.preview_stash {
        stash.clone()
    } else {
        let current = st.doc.clone();
        st.preview_stash = Some(current.clone());
        current
    };
    let mut doc = (*base).clone();
    let options = doc.data_merge.options.clone();
    let maps = identity_map(&doc);
    let row = source.rows.get((record as usize).saturating_sub(1)).cloned().unwrap_or_default();
    let data_dir = source_file(&source, st.path.as_deref().map(Path::new)).as_deref().and_then(Path::parent).map(Path::to_path_buf);
    let doc_dir = st.path.as_deref().and_then(parent_dir);
    let images = ImageCache::default();
    let sources = Sources { options: &options, data_dir: data_dir.as_deref(), doc_dir: doc_dir.as_deref(), images: &images };
    fill_row(&mut doc, &source.fields, &row, record as u32, &maps, &sources);
    // An image the record placed gets its Alpha Channel outline, as an edit's would.
    crate::cmd::alpha_wrap::sync(&mut doc);
    st.doc = Arc::new(doc);
    st.preview_record = Some(record as u32);
    st.bump_revision();
    Ok(json!({"record": record}))
}

fn merge_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("spread").is_some() {
        return Err(bad("data.merge", "the spread parameter has been removed"));
    }
    let (table, mut warnings, data_dir, doc_dir, options, selected, src, linked_status) = {
        let st = s.doc()?;
        let (table, status_warnings, data_dir, linked_status) = if payload_present(p) {
            let (table, dir) = load_inline(p).map_err(|e| bad("data.merge", e))?;
            (table, Vec::new(), dir, None)
        } else {
            let (table, warnings, dir, status) = linked_table(&st.doc, st.path.as_deref().map(Path::new)).map_err(|e| bad("data.merge", e))?;
            (table, warnings, dir, Some(status))
        };
        let mut options = st.doc.data_merge.options.clone();
        apply_options(&mut options, p).map_err(|e| bad("data.merge", e))?;
        validate(&options).map_err(|e| bad("data.merge", e))?;
        let selected =
            select_records(table.rows.len(), &options.records, options.one, &options.range, options.limit).map_err(|e| bad("data.merge", e))?;
        if options.per_page == "multiple" && st.doc.page_count() != 1 {
            return Err(bad("data.merge", "multiple records on a page need a document with one page"));
        }
        let doc_dir = st.path.as_deref().and_then(parent_dir);
        let src = (*st.doc).clone();
        (table, status_warnings, data_dir, doc_dir, options, selected, src, linked_status)
    };
    warnings.extend(table.warnings.iter().cloned());
    let mut merged = src.clone();
    let mut missing = Vec::new();
    let images = ImageCache::default();
    let sources = Sources { options: &options, data_dir: data_dir.as_deref(), doc_dir: doc_dir.as_deref(), images: &images };
    let mut sink = Sink { warnings: &mut warnings, missing: &mut missing, parent: false };
    if options.per_page == "multiple" {
        tile_records(&mut merged, &src, &table, &selected, &sources, &mut sink)?;
    } else {
        copy_records(&mut merged, &src, &table, &selected, &sources, &mut sink)?;
    }
    // Status is written only after every error return. The new document then becomes active,
    // so this template edit does not push an undo step. The fingerprint stays the last read.
    if let Some(status) = linked_status {
        remember_source_status(s, status);
    }
    merged.data_merge.sources.clear();
    merged.data_merge.placeholders.clear();
    merged.title = format!("{} merged", src.title);
    let pages = merged.page_count();
    // The merged images' Alpha Channel outlines first: the overset count composes with them.
    crate::cmd::alpha_wrap::sync(&mut merged);
    let overset = overset_count(&merged);
    let records = selected.len();
    let missing_json: Vec<Value> = missing.iter().map(|m| json!({"record": m.record, "field": m.field, "path": m.path})).collect();
    // Checked as its template is, saved or not.
    let preflight = s.doc()?.preflight.clone();
    s.add_document(DocState::new(merged, None));
    s.doc_mut()?.preflight.copy_from(&preflight);
    // The merged document opens on its first spread: left to the fresh default view, the canvas
    // centres wherever that view puts it, which lands past spread 0 on a multi-spread result
    // (#3049).
    s.ui_requests.push(crate::UiRequest::View { params: json!({"showSpread": designcraft_doc::SpreadRef::Doc(0)}) });
    Ok(json!({
        "records": records,
        "pages": pages,
        "missingImages": missing_json,
        "oversetStories": overset,
        "warnings": warnings,
    }))
}

/// Pages a merge may make in all, checked before any is built.
const MAX_MERGED_PAGES: usize = 1_000_000;

fn copy_records(dst: &mut Document, src: &Document, table: &Table, selected: &[usize], sources: &Sources, sink: &mut Sink) -> Result<()> {
    if let Some(&idx) = selected.first() {
        let maps = identity_map(dst);
        fill_at(dst, table, idx, sources, &maps, sink);
    }
    let rest = selected.len().saturating_sub(1);
    if rest == 0 {
        return Ok(());
    }
    // The pages of every further record in one insertion (one repagination, not one per record),
    // then each copy goes onto its own.
    let n = src.page_count().max(1);
    let first_new = dst.page_count();
    let total = n
        .checked_mul(rest)
        .filter(|t| t.saturating_add(first_new) <= MAX_MERGED_PAGES)
        .ok_or_else(|| bad("data.merge", format!("the merge would make more than {MAX_MERGED_PAGES} pages")))?;
    let parent = src.page(0).and_then(|p| p.parent);
    let owners = dst.page_owners();
    let new = dst.insert_pages_owned(&owners, Some(first_new.saturating_sub(1)), total, parent)?;
    let first_new = dst.page_positions(&new).first().copied().unwrap_or(first_new);
    // Pages that don't shuffle: each record has the spreads of the template.
    let groups: Vec<_> =
        new.chunks(n).flat_map(|record| src.copy_groups(&record.iter().enumerate().map(|(i, id)| (i, *id)).collect::<Vec<_>>())).collect();
    dst.group_copies(&owners, &groups);
    // Every record hides the pages the template hides.
    let hidden = src.hidden_pages();
    let copies: Vec<usize> = (0..rest).flat_map(|k| hidden.iter().map(move |i| (first_new + k * n).saturating_add(*i))).collect();
    dst.hide_pages(&owners, &copies);
    let dst_starts = spread_starts(dst);
    let src_starts = spread_starts(src);
    for (k, &idx) in selected.iter().skip(1).enumerate() {
        let maps = append_copy(dst, src, first_new + k * n, &dst_starts, &src_starts)?;
        fill_at(dst, table, idx, sources, &maps, sink);
    }
    // The guides last: they hold the template's coordinates, and a page that moves while a later
    // page settles to its size would carry them along.
    for k in 0..rest {
        for i in 0..n {
            if let Some(pg) = src.page(i) {
                assign_guides(dst, loc_of(dst, &dst_starts, (first_new + k * n).saturating_add(i)), pg);
            }
        }
    }
    Ok(())
}

/// Absolute index of each spread's first page: page lookups by search rather than by walking the spreads.
fn spread_starts(d: &Document) -> Vec<usize> {
    let mut n = 0;
    d.spreads
        .iter()
        .map(|s| {
            let at = n;
            n += s.pages.len();
            at
        })
        .collect()
}

/// (spread, page in spread) of absolute page `abs`, as [`Document::page_loc`] says, given `starts`.
fn loc_of(d: &Document, starts: &[usize], abs: usize) -> Option<(usize, usize)> {
    let si = starts.partition_point(|&s| s <= abs).checked_sub(1)?;
    let pi = abs - starts.get(si)?;
    (pi < d.spreads.get(si)?.pages.len()).then_some((si, pi))
}

/// Copy `src`'s pages and items onto the pages of `dst` from absolute page `start`.
fn append_copy(dst: &mut Document, src: &Document, start: usize, dst_starts: &[usize], src_starts: &[usize]) -> Result<Maps> {
    let n = src.page_count().max(1);
    for i in 0..n {
        if let Some(pg) = src.page(i).cloned() {
            assign_page(dst, loc_of(dst, dst_starts, start.saturating_add(i)), &pg);
        }
    }
    let mut maps = Maps::default();
    for (spi, sp) in src.spreads.iter().enumerate() {
        for it in &sp.items {
            let pi = sp.page_at_x(it.bounds().center().x).unwrap_or(0);
            let abs = src_starts.get(spi).copied().unwrap_or(0).saturating_add(pi);
            let dest_abs = start.saturating_add(abs);
            let Some((dsi, dpi)) = loc_of(dst, dst_starts, dest_abs) else { continue };
            let src_x = src.page(abs).map(|p| p.x).unwrap_or(0.0);
            let dst_x = dst.spreads.get(dsi).and_then(|s| s.pages.get(dpi)).map(|p| p.x).unwrap_or(0.0);
            copy_item(dst, src, it, SpreadRef::Doc(dsi), Vec2::new(dst_x - src_x, 0.0), &mut maps)?;
        }
    }
    relink_record(dst, src, &maps);
    Ok(maps)
}

fn tile_records(dst: &mut Document, src: &Document, table: &Table, selected: &[usize], sources: &Sources, sink: &mut Sink) -> Result<()> {
    let options = sources.options;
    let (block, ids) = block_of(src);
    let (width, height) = src.page(0).map(|p| (p.width, p.height)).unwrap_or((612.0, 792.0));
    let plan = tile(&TileInput {
        block,
        page_width: width,
        page_height: height,
        insets: options.insets,
        column_spacing: options.column_spacing,
        row_spacing: options.row_spacing,
        rows_first: options.arrange != "columns",
        count: selected.len(),
    });
    if plan.one_per_page {
        sink.warnings.push("Only one record fits on the page, so each record has its own page.".into());
    }
    // Where the pages of the plan are; its first is the template's.
    let mut pages = vec![0];
    if plan.pages > 1 {
        let parent = src.page(0).and_then(|p| p.parent);
        let template = src.page(0).cloned();
        let owners = dst.page_owners();
        let new = dst.insert_pages_owned(&owners, Some(0), plan.pages.saturating_sub(1), parent)?;
        pages.extend(dst.page_positions(&new));
        if src.spreads.first().is_some_and(|sp| sp.hidden) {
            dst.hide_pages(&owners, pages.get(1..).unwrap_or_default());
        }
        if let Some(pg) = template {
            let starts = spread_starts(dst);
            for &i in pages.iter().skip(1) {
                assign_page(dst, loc_of(dst, &starts, i), &pg);
            }
            for &i in pages.iter().skip(1) {
                assign_guides(dst, loc_of(dst, &starts, i), &pg);
            }
        }
    }
    let starts = spread_starts(dst);
    // With facing pages a page sits left or right in its spread, so each copy also moves by
    // where its page is in its spread.
    let src_x = src.page(0).map(|p| p.x).unwrap_or(0.0);
    for hit in plan.hits {
        let Some(&idx) = selected.get(hit.index) else { continue };
        if hit.index == 0 && hit.page == 0 && hit.col == 0 && hit.row == 0 {
            let maps = identity_map(dst);
            fill_at(dst, table, idx, sources, &maps, sink);
            continue;
        }
        let Some((dsi, dpi)) = pages.get(hit.page).and_then(|page| loc_of(dst, &starts, *page)) else { continue };
        let dst_x = dst.spreads.get(dsi).and_then(|s| s.pages.get(dpi)).map(|p| p.x).unwrap_or(0.0);
        let mut maps = Maps::default();
        for id in &ids {
            let Some(it) = src.item(*id) else { continue };
            copy_item(dst, src, it, SpreadRef::Doc(dsi), Vec2::new(hit.dx + dst_x - src_x, hit.dy), &mut maps)?;
        }
        relink_record(dst, src, &maps);
        fill_at(dst, table, idx, sources, &maps, sink);
    }
    Ok(())
}

/// Connect one record's copies as a duplicate's are: they get copies of the template's hyperlinks, and their links,
/// cross-references and button actions point at the record's own copies of the anchors and objects they name. A page, or
/// an anchor or object the record didn't copy, stays named. Call it before the record is filled: the copied links hold
/// the template's offsets, and anchors are paired with their copies by order in the unfilled text.
fn relink_record(dst: &mut Document, src: &Document, maps: &Maps) {
    use crate::cmd::object::{CopyFrom, copied_anchors, copy_hyperlinks, retarget_buttons_of_copies, retarget_copied_xrefs};
    let anchors = copied_anchors(dst, src, &maps.stories);
    retarget_copied_xrefs(dst, src, &maps.stories);
    retarget_buttons_of_copies(dst, src, &maps.items, &maps.stories, &anchors);
    copy_hyperlinks(dst, src, &maps.items, &maps.stories, &anchors, CopyFrom::SameDocument);
}

fn fill_at(doc: &mut Document, table: &Table, idx: usize, sources: &Sources, maps: &Maps, sink: &mut Sink) {
    let Some(row) = table.rows.get(idx) else { return };
    let report = fill_row(doc, &table.fields, row, (idx as u32).saturating_add(1), maps, sources);
    sink.absorb(report);
}

/// Warnings and missing images collected across every record, with the parent-page warning kept to one.
struct Sink<'a> {
    warnings: &'a mut Vec<String>,
    missing: &'a mut Vec<MissingImage>,
    parent: bool,
}

impl Sink<'_> {
    fn absorb(&mut self, report: FillReport) {
        for w in report.warnings {
            if w == PARENT_WARNING {
                if self.parent {
                    continue;
                }
                self.parent = true;
            }
            self.warnings.push(w);
        }
        self.missing.extend(report.missing);
    }
}

fn block_of(doc: &Document) -> (Rect, Vec<ItemId>) {
    let Some(page) = doc.page(0) else {
        return (Rect::ZERO, Vec::new());
    };
    let pb = page.bounds();
    let mut block: Option<Rect> = None;
    let mut ids = Vec::new();
    for sp in &doc.spreads {
        for it in &sp.items {
            let b = it.bounds();
            if b.x0 < pb.x1 && b.x1 > pb.x0 && b.y0 < pb.y1 && b.y1 > pb.y0 {
                ids.push(it.id);
                block = Some(match block {
                    Some(u) => u.union(b),
                    None => b,
                });
            }
        }
    }
    (block.unwrap_or(Rect::ZERO), ids)
}

fn assign_page(dst: &mut Document, loc: Option<(usize, usize)>, from: &Page) {
    let Some((si, pi)) = loc else { return };
    let Some(sp) = dst.spreads.get_mut(si) else { return };
    let sp = Arc::make_mut(sp);
    let Some(p) = sp.pages.get_mut(pi) else { return };
    let size_changed = (p.width - from.width).abs() > 0.01 || (p.height - from.height).abs() > 0.01;
    p.parent = from.parent;
    p.margins = from.margins;
    p.columns = p.columns_from(from);
    p.local_margins = from.local_margins;
    p.trap_preset = from.trap_preset.clone();
    p.color_label.clone_from(&from.color_label);
    p.width = from.width;
    p.height = from.height;
    if size_changed {
        sp.relayout();
    }
}

fn assign_guides(dst: &mut Document, loc: Option<(usize, usize)>, from: &Page) {
    let Some((si, pi)) = loc else { return };
    let Some(sp) = dst.spreads.get_mut(si) else { return };
    if let Some(p) = Arc::make_mut(sp).pages.get_mut(pi) {
        p.guides = from.guides.clone();
    }
}

fn overset_count(doc: &Document) -> usize {
    doc.stories
        .keys()
        .filter(|sid| designcraft_compose::compose_story(doc, **sid, &designcraft_compose::ComposeOptions::default()).is_overset())
        .count()
}

fn add_placeholder(d: &mut Document, sel: &mut Selection, p: &Value, name: &str) -> Result<Value> {
    let (source_id, field) = {
        let source = d.data_merge.sources.first().ok_or_else(|| bad("data.placeholder.add", "select a data source"))?;
        let field =
            source.fields.iter().find(|f| f.name == name).cloned().ok_or_else(|| bad("data.placeholder.add", format!("unknown field \"{name}\"")))?;
        (source.id, field)
    };
    let role_param = str_param(p, "role");
    let explicit_item = id_param(p, "item");
    let explicit_story = p.get("story").is_some();
    let use_item = if explicit_item.is_some() {
        true
    } else if explicit_story || role_param == Some("text") {
        false
    } else if role_param == Some("qr") {
        // A QR role with the insertion point in text is refused below rather than bound to a
        // selected frame the caret is not in.
        sel.text.is_none()
    } else if role_param == Some("image") {
        // An image role with the insertion point in text places an inline image there.
        sel.text.is_none()
    } else {
        sel.text.is_none() && !sel.items.is_empty()
    };
    let role = if let Some(s) = role_param {
        PlaceholderRole::parse(s).ok_or_else(|| bad("data.placeholder.add", format!("unknown role \"{s}\"")))?
    } else if use_item {
        match field.kind {
            DataFieldKind::Image => PlaceholderRole::Image,
            DataFieldKind::Qr => PlaceholderRole::Qr,
            DataFieldKind::Text => return Err(bad("data.placeholder.add", "say which role to use on this frame")),
        }
    } else if field.kind == DataFieldKind::Image {
        // An image field at the insertion point places the image inline in the text.
        PlaceholderRole::Image
    } else if field.kind == DataFieldKind::Qr {
        // A QR field at the insertion point is refused below: QR codes bind to a frame.
        PlaceholderRole::Qr
    } else {
        PlaceholderRole::Text
    };
    let anchor = if use_item {
        if matches!(role, PlaceholderRole::Text) {
            return Err(bad("data.placeholder.add", "text placeholders go in a story"));
        }
        let item = explicit_item.or_else(|| sel.items.first().copied()).ok_or_else(|| bad("data.placeholder.add", "select text or a frame"))?;
        if d.item(item).is_none() {
            return Err(bad("data.placeholder.add", format!("no object with id {}", item.0)));
        }
        if matches!(role, PlaceholderRole::Image | PlaceholderRole::Qr)
            && let Some(it) = d.item_mut(item)
        {
            it.label = format!("<<{name}>>");
        }
        PlaceholderAnchor::Item { id: item }
    } else {
        if role == PlaceholderRole::Qr {
            return Err(bad("data.placeholder.add", "qr placeholders bind to a frame"));
        }
        // The insertion point is in a table cell or a footnote: the field goes into that text as
        // its marker, which the merge fills as it fills a typed one. Such a text is a story of its
        // own that a placeholder can't name, and the selection's offsets are its own, so they used
        // to put the marker in the table's story instead (#2315).
        if !explicit_story
            && let Some(t) = sel.text
            && let Some(pressed) = t.cell
        {
            // The merge fills such a text with the record's value as text, so an image there
            // would merge as its path.
            if role == PlaceholderRole::Image {
                return Err(bad(
                    "data.placeholder.add",
                    "an image field can't go in a table cell or a note; bind it to a frame, or insert it with role text to merge its path",
                ));
            }
            if role != PlaceholderRole::Text {
                return Err(bad("data.placeholder.add", "a hyperlink field can't go in a table cell or a note; insert it as text"));
            }
            // The merge finds a marker by its name, so a name that can't be read back out of one
            // would stay a marker: say so rather than insert it.
            if name.is_empty() || name.contains(['<', '>', '\n']) {
                return Err(bad(
                    "data.placeholder.add",
                    format!("the field \"{name}\" can't be inserted in a table cell or a note: its name holds < > or a line break"),
                ));
            }
            // A position a merged cell covers is the merged cell's: the field goes where it shows.
            let cell = d.story(t.story).and_then(|st| st.find_table(pressed.table)).map_or(pressed, |tab| {
                let (row, col) = tab.owner(pressed.row, pressed.col);
                designcraft_doc::CellAddr { row, col, ..pressed }
            });
            let marker = format!("<<{name}>>");
            let st = d.text_story_mut(t.story, Some(cell)).ok_or_else(|| bad("data.placeholder.add", "no table cell there"))?;
            let at = if cell == pressed { t.range().start.min(st.text.len()) } else { st.text.len() };
            let at = designcraft_doc::floor_char_boundary(&st.text, at);
            st.replace(at..at, &marker);
            // The caret goes after the field, in that text, as after typing; a cell selection
            // would have the next keystroke replace the whole cell, field and all.
            let end = at + marker.len();
            sel.cells = None;
            sel.text = Some(designcraft_doc::TextSel { anchor: end, focus: end, cell: Some(cell), ..t });
            return Ok(json!({"cell": true, "marker": marker}));
        }
        let (story, at, end) = text_target(p, sel).ok_or_else(|| bad("data.placeholder.add", "select text or a frame"))?;
        if d.story(story).is_none() {
            return Err(bad("data.placeholder.add", "no story"));
        }
        if matches!(role, PlaceholderRole::Text | PlaceholderRole::Image) {
            let marker = format!("<<{name}>>");
            let at = {
                let text = d.story(story).map(|st| st.text.clone()).unwrap_or_default();
                designcraft_doc::floor_char_boundary(&text, at.min(text.len()))
            };
            if let Some(st) = d.story_mut(story) {
                st.replace(at..at, &marker);
            }
            d.adjust_text_ranges(story, at..at, marker.len());
            // The caret moves past the field, as after typing, so the next field goes after it.
            if let Some(t) = sel.text.as_mut().filter(|t| t.story == story && t.cell.is_none()) {
                let shift = |pos: usize| if pos >= at { pos + marker.len() } else { pos };
                (t.anchor, t.focus) = (shift(t.anchor), shift(t.focus));
            }
            PlaceholderAnchor::Text { story, start: at, end: at.saturating_add(marker.len()) }
        } else {
            let text = d.story(story).map(|st| st.text.clone()).unwrap_or_default();
            let start = designcraft_doc::floor_char_boundary(&text, at.min(text.len()));
            let end = designcraft_doc::floor_char_boundary(&text, end.min(text.len())).max(start);
            PlaceholderAnchor::Text { story, start, end }
        }
    };
    let id = d.alloc();
    d.data_merge.placeholders.push(Placeholder { id, source_id, field: name.to_string(), role, anchor });
    Ok(json!({"id": id}))
}

fn text_target(p: &Value, sel: &Selection) -> Option<(StoryId, usize, usize)> {
    if let Some(n) = p.get("story").and_then(Value::as_u64) {
        let at = p.get("at").and_then(Value::as_u64).unwrap_or(0) as usize;
        let end = p.get("end").and_then(Value::as_u64).map(|v| v as usize).unwrap_or(at);
        return Some((StoryId(n), at, end.max(at)));
    }
    sel.text.map(|t| {
        let r = t.range();
        (t.story, r.start, r.end)
    })
}

/// After an edit, drop a text placeholder whose marker is gone unless the story still has exactly
/// one copy of it, and drop an item placeholder whose frame is gone.
pub(crate) fn sync_placeholders(doc: &mut Document) {
    if doc.data_merge.placeholders.is_empty() {
        return;
    }
    let old = std::mem::take(&mut doc.data_merge.placeholders);
    let mut keep = Vec::with_capacity(old.len());
    for mut ph in old {
        match ph.anchor.clone() {
            PlaceholderAnchor::Item { id } => {
                if doc.item(id).is_some() {
                    keep.push(ph);
                }
            }
            PlaceholderAnchor::Text { story, start, end } => {
                let text = doc.story(story).map(|st| st.text.clone()).unwrap_or_default();
                if !matches!(ph.role, PlaceholderRole::Text | PlaceholderRole::Image) {
                    if start <= end && end <= text.len() {
                        keep.push(ph);
                    }
                    continue;
                }
                let marker = format!("<<{}>>", ph.field);
                if text.get(start..end) == Some(marker.as_str()) {
                    keep.push(ph);
                    continue;
                }
                let found = marker_ranges(&text, &marker);
                if found.len() == 1
                    && let Some(&(s, e)) = found.first()
                {
                    ph.anchor = PlaceholderAnchor::Text { story, start: s, end: e };
                    keep.push(ph);
                }
            }
        }
    }
    doc.data_merge.placeholders = keep;
}

fn marker_ranges(text: &str, marker: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if marker.is_empty() {
        return out;
    }
    let mut i = 0;
    while i < text.len() {
        if text[i..].starts_with(marker) {
            let end = i.saturating_add(marker.len());
            out.push((i, end));
            i = end;
            continue;
        }
        i = i.saturating_add(text[i..].chars().next().map(char::len_utf8).unwrap_or(1));
    }
    out
}

/// Refresh `relative_path` from the document file's folder.
pub(crate) fn refresh_relative_paths(doc: &mut Document, doc_path: &Path) {
    let Some(dir) = doc_path.parent().filter(|p| !p.as_os_str().is_empty()) else { return };
    for src in &mut doc.data_merge.sources {
        if let Some(path) = src.path.clone() {
            src.relative_path = Some(relative_between(dir, Path::new(&path)));
        }
    }
}

/// On open, compare the absolute path with its fingerprint. A missing absolute path is tried
/// again as `relative_path` beside the document. Paths that may not be followed ([`crate::io::document_path`]) are missing.
pub(crate) fn resolve_sources_on_open(doc: &mut Document, doc_path: Option<&Path>) {
    for src in &mut doc.data_merge.sources {
        if let Some(path) = source_file(src, doc_path).filter(|p| crate::io::is_file(p)) {
            src.status = status_of(&path, src.fingerprint);
            continue;
        }
        if let (Some(doc_path), Some(rel)) = (doc_path, src.relative_path.clone())
            && let Some(dir) = doc_path.parent()
            && let Ok(candidate) = crate::io::document_path(&rel, Some(doc_path))
            && crate::io::is_file(&candidate)
        {
            let saved = candidate.to_string_lossy().into_owned();
            src.fingerprint = fingerprint_of(Path::new(&saved));
            src.status = SourceStatus::Ok;
            src.relative_path = Some(relative_between(dir, Path::new(&saved)));
            src.path = Some(saved);
            continue;
        }
        if src.path.is_some() {
            src.status = SourceStatus::Missing;
        }
    }
}

fn read_source(p: &Value) -> std::result::Result<(DataSource, Value), String> {
    let sheet = sheet_param(p);
    let delimiter = delim_param(p)?;
    let (bytes, name, path) = take_file(p)?;
    let table = parse_file(&bytes, &name, delimiter, sheet.as_deref())?;
    let fingerprint = path.as_deref().and_then(|path| fingerprint_of(Path::new(path)));
    let report = json!({
        "fields": field_pairs(&table.fields),
        "records": table.rows.len(),
        "warnings": table.warnings.clone(),
    });
    let source = DataSource {
        id: 0,
        path,
        relative_path: None,
        name,
        delimiter: table.delimiter,
        delimiter_origin: if delimiter.is_some() { DelimiterOrigin::Explicit } else { DelimiterOrigin::Detected },
        sheet,
        fields: table.fields,
        rows: table.rows,
        fingerprint,
        status: SourceStatus::Ok,
        warnings: table.warnings,
    };
    Ok((source, report))
}

fn linked_table(doc: &Document, document: Option<&Path>) -> std::result::Result<(Table, Vec<String>, Option<PathBuf>, SourceStatus), String> {
    let src = doc.data_merge.sources.first().ok_or_else(|| "select a data source or pass csv or rows".to_string())?;
    let mut warnings = Vec::new();
    let status = if let Some(path) = &src.path {
        let status = match crate::io::document_path(path, document) {
            Ok(path) => status_of(&path, src.fingerprint),
            Err(why) => {
                warnings.push(format!("The data file is not read ({why}). This merge used the cached rows."));
                return Ok((cached_table(src), warnings, None, SourceStatus::Missing));
            }
        };
        match status {
            SourceStatus::Modified => warnings.push("The data file changed since it was read. This merge used the cached rows.".into()),
            SourceStatus::Missing => warnings.push("The data file is missing. This merge used the cached rows.".into()),
            SourceStatus::Ok => {}
        }
        status
    } else {
        src.status
    };
    let data_dir = source_file(src, document).as_deref().and_then(Path::parent).map(Path::to_path_buf);
    Ok((cached_table(src), warnings, data_dir, status))
}

fn cached_table(src: &DataSource) -> Table {
    Table { fields: src.fields.clone(), rows: src.rows.clone(), warnings: src.warnings.clone(), delimiter: src.delimiter }
}

fn set_source_status(doc: &mut Document, status: SourceStatus) -> bool {
    let Some(source) = doc.data_merge.sources.first_mut() else {
        return false;
    };
    if source.status == status {
        return false;
    }
    source.status = status;
    true
}

fn remember_source_status(s: &mut Session, status: SourceStatus) {
    let Some(st) = s.active_mut() else { return };
    let mut doc = (*st.doc).clone();
    if !set_source_status(&mut doc, status) {
        return;
    }
    st.doc = Arc::new(doc);
    st.bump_revision();
}

fn load_inline(p: &Value) -> std::result::Result<(Table, Option<PathBuf>), String> {
    if let Some(rows) = p.get("rows") {
        let arr = rows.as_array().ok_or_else(|| "rows must be an array".to_string())?;
        return Ok((table_from_objects(arr)?, None));
    }
    if let Some(csv) = p.get("csv") {
        let text = csv.as_str().ok_or_else(|| "csv must be a string".to_string())?;
        let name = str_param(p, "name").unwrap_or("data.csv");
        return Ok((table_from_bytes(text.as_bytes(), name, delim_param(p)?)?, None));
    }
    let sheet = sheet_param(p);
    let delimiter = delim_param(p)?;
    let (bytes, name, path) = take_file(p)?;
    let dir = path.as_deref().and_then(parent_dir);
    Ok((parse_file(&bytes, &name, delimiter, sheet.as_deref())?, dir))
}

fn payload_present(p: &Value) -> bool {
    p.get("rows").is_some() || p.get("csv").is_some() || p.get("bytes").is_some() || p.get("base64").is_some() || p.get("path").is_some()
}

fn take_file(p: &Value) -> std::result::Result<(Vec<u8>, String, Option<String>), String> {
    if let Some(path) = str_param(p, "path")
        && !path.is_empty()
    {
        let bytes = read_path(path)?;
        let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
        return Ok((bytes, name, Some(path.to_string())));
    }
    let encoded = str_param(p, "bytes").or_else(|| str_param(p, "base64")).ok_or_else(|| "pass path or bytes".to_string())?;
    let name = str_param(p, "name").filter(|s| !s.is_empty()).ok_or_else(|| "missing `name`".to_string())?;
    Ok((super::file::base64_decode(encoded), name.to_string(), None))
}

fn parse_file(bytes: &[u8], name: &str, delimiter: Option<Delimiter>, sheet: Option<&str>) -> std::result::Result<Table, String> {
    if craft_file_formats::detect(name, &[]) == Some(craft_file_formats::Format::LegacyExcel) {
        return Err("legacy Excel .xls/.xlsm workbooks are not supported".into());
    }
    if craft_file_formats::detect(name, bytes) == Some(craft_file_formats::Format::Xlsx) {
        let grid = designcraft_textimport::xlsx_records(bytes, sheet).map_err(|e| e.to_string())?;
        return table_from_grid(grid, Delimiter::Comma);
    }
    table_from_bytes(bytes, name, delimiter)
}

/// Largest data source file read (bytes); bigger files are refused before reading.
pub(crate) const MAX_DATA_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// Largest image file a merge places (bytes); bigger candidates are skipped before reading.
pub(crate) const MAX_IMAGE_FILE_BYTES: u64 = 256 * 1024 * 1024;

fn read_path(path: &str) -> std::result::Result<Vec<u8>, String> {
    read_path_capped(path, MAX_DATA_FILE_BYTES)
}

/// The file at `path`, refused when it is larger than `cap` bytes. The read itself stops past
/// `cap`, so a device or a file that grows while it is read can't exhaust memory.
pub(crate) fn read_path_capped(path: &str, cap: u64) -> std::result::Result<Vec<u8>, String> {
    let too_big = || format!("{path}: the file is larger than {} MiB", cap / (1024 * 1024));
    // The roots' own message when they refuse the path, missing or not.
    crate::file_access::check_read(path)?;
    match crate::io::metadata(path) {
        Ok(m) if m.len() > cap => return Err(too_big()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(format!("{path}: the file is missing")),
        _ => {}
    }
    let b = match crate::io::read_capped(path, cap) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(format!("{path}: the file is missing")),
        Err(e) => return Err(format!("{path}: {e}")),
    };
    if b.len() as u64 > cap {
        return Err(too_big());
    }
    Ok(b)
}

fn parent_dir(path: &str) -> Option<PathBuf> {
    let parent = Path::new(path).parent()?;
    if parent.as_os_str().is_empty() { None } else { Some(parent.to_path_buf()) }
}

fn delim_param(p: &Value) -> std::result::Result<Option<Delimiter>, String> {
    match str_param(p, "delimiter") {
        None => Ok(None),
        Some(s) => Delimiter::parse(s).map(Some).ok_or_else(|| format!("unknown delimiter \"{s}\"")),
    }
}

fn sheet_param(p: &Value) -> Option<String> {
    str_param(p, "sheet").filter(|s| !s.is_empty()).map(str::to_string)
}

fn field_pairs(fields: &[DataField]) -> Vec<Value> {
    fields.iter().map(|f| json!({"name": f.name, "kind": f.kind.as_str()})).collect()
}

fn fields_json(fields: &[DataField], uses: impl Fn(&str) -> usize) -> Value {
    Value::Array(fields.iter().map(|f| json!({"name": f.name, "kind": f.kind.as_str(), "uses": uses(&f.name)})).collect())
}

fn apply_options(opt: &mut MergeOptions, p: &Value) -> std::result::Result<(), String> {
    if let Some(v) = str_param(p, "records") {
        opt.records = v.to_string();
    }
    if let Some(n) = p.get("one").and_then(Value::as_u64) {
        opt.one = u32::try_from(n).map_err(|_| "one is too large".to_string())?;
    } else if p.get("one").is_some() {
        return Err("one must be a record number".into());
    }
    if let Some(v) = str_param(p, "range") {
        opt.range = v.to_string();
    }
    if let Some(v) = str_param(p, "perPage") {
        opt.per_page = v.to_string();
    }
    if let Some(v) = str_param(p, "arrange") {
        opt.arrange = v.to_string();
    }
    if let Some(raw) = p.get("insets") {
        let arr = raw.as_array().ok_or_else(|| "insets need four numbers".to_string())?;
        if arr.len() != 4 {
            return Err("insets need four numbers".into());
        }
        let mut insets = [0.0; 4];
        for (i, v) in arr.iter().enumerate() {
            insets[i] = v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| "insets need four numbers".to_string())?;
        }
        opt.insets = insets;
    }
    if let Some(n) = number_param(p, "columnSpacing")? {
        opt.column_spacing = n;
    }
    if let Some(n) = number_param(p, "rowSpacing")? {
        opt.row_spacing = n;
    }
    if let Some(v) = str_param(p, "fitting") {
        opt.fitting = v.to_string();
    }
    if let Some(v) = p.get("center").and_then(Value::as_bool) {
        opt.center = v;
    }
    if let Some(v) = p.get("linkImages").and_then(Value::as_bool) {
        opt.link_images = v;
    }
    if let Some(v) = p.get("limit") {
        if v.is_null() {
            opt.limit = None;
        } else if let Some(n) = v.as_u64() {
            opt.limit = Some(u32::try_from(n).map_err(|_| "limit is too large".to_string())?);
        } else {
            return Err("limit must be a number".into());
        }
    }
    Ok(())
}

fn number_param(p: &Value, key: &str) -> std::result::Result<Option<f64>, String> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).map(Some).ok_or_else(|| format!("{key} must be a number")),
    }
}

fn validate(opt: &MergeOptions) -> std::result::Result<(), String> {
    if !matches!(opt.records.as_str(), "all" | "one" | "range") {
        return Err(format!("unknown records value \"{}\"", opt.records));
    }
    if !matches!(opt.per_page.as_str(), "single" | "multiple") {
        return Err(format!("unknown perPage value \"{}\"", opt.per_page));
    }
    if !matches!(opt.arrange.as_str(), "rows" | "columns") {
        return Err(format!("unknown arrange value \"{}\"", opt.arrange));
    }
    if !matches!(opt.fitting.as_str(), "fitProportionally" | "fillProportionally" | "fitContentToFrame" | "none") {
        return Err(format!("unknown fitting \"{}\"", opt.fitting));
    }
    if opt.insets.iter().any(|n| !n.is_finite()) || !opt.column_spacing.is_finite() || !opt.row_spacing.is_finite() {
        return Err("spacing and insets must be finite numbers".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
