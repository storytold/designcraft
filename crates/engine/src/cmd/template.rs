//! Export a blank, single-page template from a copy of the current document.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use designcraft_doc::{Content, Document, Item, ItemId, StoryId};
use designcraft_geom::{Affine, Rect};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{EngineError, Result, Session};

const COMMAND: &str = "file.exportTemplate";
const MAX_ITEMS: usize = 50_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(query "file.exportTemplate", "Export Blank Page Template", [], None,
        "{page: 0-based document page index, pageNumber?: printed page number (1–99999), keepStories?: [story ids for independently verified fixed text], keepGraphics?: [item ids], path?} — export a single-page IDML copy with document-page story text and photographs cleared; keep native frame/style/parent settings and explicitly retained content; source document is not changed. Refuses page extraction that changes intersecting frame geometry. Returns counts, warnings and {path} or {base64}",
        has_doc, export_template)]
}

fn keep_ids(p: &Value, field: &str) -> Result<HashSet<u64>> {
    let Some(value) = p.get(field) else { return Ok(HashSet::new()) };
    let list = value.as_array().filter(|v| v.len() <= MAX_ITEMS).ok_or_else(|| bad(COMMAND, format!("{field}: expected at most {MAX_ITEMS} ids")))?;
    list.iter().map(|v| v.as_u64().ok_or_else(|| bad(COMMAND, format!("{field}: expected unsigned ids")))).collect()
}

fn leaves<'a>(roots: &'a [Arc<Item>], visited: &mut usize) -> Result<Vec<(&'a Item, Rect, Rect)>> {
    if roots.len() > MAX_ITEMS {
        return Err(bad(COMMAND, "too many template items"));
    }
    let mut pending: Vec<_> = roots.iter().map(|i| (&**i, Affine::IDENTITY, 0usize)).collect();
    let mut result = Vec::new();
    while let Some((item, parent, depth)) = pending.pop() {
        *visited = visited.saturating_add(1);
        if *visited > MAX_ITEMS || depth >= 64 {
            return Err(bad(COMMAND, "template item/depth budget exceeded"));
        }
        let xf = parent * item.xf;
        if !xf.as_coeffs().iter().all(|v| v.is_finite()) {
            return Err(bad(COMMAND, "invalid template transform"));
        }
        if item.is_group() {
            if pending.len().saturating_add(item.children().len()) > MAX_ITEMS {
                return Err(bad(COMMAND, "too many nested template items"));
            }
            pending.extend(item.children().iter().map(|c| (&**c, xf, depth + 1)));
        } else {
            let b = xf.transform_rect_bbox(item.inner_bounds());
            if ![b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()) {
                return Err(bad(COMMAND, "invalid template bounds"));
            }
            let pad = if item.stroke.is_none() { 0.0 } else { item.stroke.extent() };
            let paint = xf.transform_rect_bbox(item.inner_bounds().inflate(pad, pad));
            if ![paint.x0, paint.y0, paint.x1, paint.y1].iter().all(|v| v.is_finite()) {
                return Err(bad(COMMAND, "invalid template painted bounds"));
            }
            result.push((item, b, paint));
        }
    }
    Ok(result)
}

fn page_bounds(doc: &Document, page: usize) -> Result<BTreeMap<ItemId, [f64; 4]>> {
    let (si, pi) = doc.page_loc(page).ok_or_else(|| bad(COMMAND, "no such source page"))?;
    let spread = doc.spreads.get(si).ok_or_else(|| bad(COMMAND, "no such spread"))?;
    let pg = spread.pages.get(pi).ok_or_else(|| bad(COMMAND, "no such page in spread"))?;
    let mut visited = 0;
    Ok(leaves(&spread.items, &mut visited)?
        .into_iter()
        .filter(|(_, _, paint)| paint.intersect(pg.bounds()).area() > 0.0)
        .map(|(item, b, _)| (item.id, [b.x0 - pg.x, b.y0, b.x1 - pg.x, b.y1]))
        .collect())
}

fn retained_parent_stories(doc: &mut Document) -> Result<HashSet<StoryId>> {
    if doc.parents.len() > 1000 {
        return Err(bad(COMMAND, "too many parent spreads"));
    }
    let mut retained = HashSet::new();
    let mut pending: Vec<_> = doc.spreads.iter().flat_map(|s| &s.pages).filter_map(|p| p.parent.map(|id| (id, 0usize))).collect();
    while let Some((id, depth)) = pending.pop() {
        if !retained.insert(id) {
            continue;
        }
        if depth >= 64 {
            return Err(bad(COMMAND, "parent-page chain exceeds template depth budget"));
        }
        let parent = doc.parents.iter().find(|p| p.id == id).ok_or_else(|| bad(COMMAND, "missing parent spread"))?;
        if let Some(base) = parent.parent.as_ref().and_then(|p| p.based_on) {
            pending.push((base, depth + 1));
        }
    }
    // Use the document operation so removed parent frames also leave their story threads.
    // Merely retaining the parent vector would leave dangling frame ids in unused stories.
    let mut checked = 0;
    for parent in &doc.parents {
        let _ = leaves(&parent.items, &mut checked)?;
    }
    let unused: Vec<_> = doc.parents.iter().filter(|p| !retained.contains(&p.id)).map(|p| p.id).collect();
    for id in unused {
        doc.delete_parent(id)?;
    }
    let mut stories = HashSet::new();
    let mut visited = 0;
    for parent in &doc.parents {
        for (item, _, _) in leaves(&parent.items, &mut visited)? {
            if let Some(tf) = item.text_frame() {
                stories.insert(tf.story);
            }
        }
    }
    Ok(stories)
}

fn export_template(session: &mut Session, p: &Value) -> Result<Value> {
    let source = &session.doc()?.doc;
    if source.page_count() > 1000 || source.spreads.len() > 1000 || source.parents.len() > 1000 || source.stories.len() > MAX_ITEMS {
        return Err(bad(COMMAND, "source exceeds template page/story budget"));
    }
    if source.stories.values().try_fold(0usize, |n, s| n.checked_add(s.text.len())).is_none_or(|n| n > 16 * 1024 * 1024) {
        return Err(bad(COMMAND, "source exceeds template text budget"));
    }
    // Page removal also walks non-selected spreads. Validate their depth and total work
    // before invoking document operations, including content that will not be exported.
    let mut source_items = 0;
    for spread in source.spreads.iter().chain(&source.parents) {
        let _ = leaves(&spread.items, &mut source_items)?;
    }
    let page = p
        .get("page")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .filter(|v| *v < source.page_count())
        .ok_or_else(|| bad(COMMAND, "page must be a valid 0-based document page index"))?;
    let number = match p.get("pageNumber") {
        None => source.page_number(page),
        Some(value) => value
            .as_u64()
            .filter(|v| (1..=99_999).contains(v))
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| bad(COMMAND, "pageNumber must be 1–99999"))?,
    };
    let keep_stories = keep_ids(p, "keepStories")?;
    let keep_graphics = keep_ids(p, "keepGraphics")?;
    if keep_stories.iter().any(|id| source.story(StoryId(*id)).is_none()) || keep_graphics.iter().any(|id| source.item(ItemId(*id)).is_none()) {
        return Err(bad(COMMAND, "a retained story/item does not exist in the source"));
    }
    let kept_story_hashes: Vec<_> = keep_stories
        .iter()
        .filter_map(|id| {
            source.story(StoryId(*id)).map(|story| json!({"sourceStory": id, "hash": crate::asset_io::content_hash(story.text.as_bytes())}))
        })
        .collect();
    let before = page_bounds(source, page)?;
    let mut doc = (**source).clone();
    let mut section = source.section_of(page).cloned().unwrap_or(designcraft_doc::page::Section {
        start: 0,
        start_number: None,
        style: Default::default(),
        prefix: String::new(),
        marker: String::new(),
        include_prefix: false,
        layout: None,
    });
    section.start = page;
    section.start_number = Some(number);
    doc.sections = vec![section];
    let other_pages: Vec<_> = (0..doc.page_count()).filter(|i| *i != page).collect();
    doc.delete_pages(&other_pages)?;
    let after = page_bounds(&doc, 0)?;
    if before.len() != after.len() || before.iter().any(|(id, b)| after.get(id).is_none_or(|a| a.iter().zip(b).any(|(a, b)| (a - b).abs() > 0.001))) {
        return Err(bad(COMMAND, "page isolation changed frame geometry (possibly a cross-page group); template not exported"));
    }
    let parent_stories = retained_parent_stories(&mut doc)?;
    let stories: Vec<_> = doc.stories.keys().copied().filter(|sid| !parent_stories.contains(sid) && !keep_stories.contains(&sid.0)).collect();
    for id in &stories {
        doc.set_story_text(*id, "")?;
    }
    let mut graphics = HashSet::new();
    let mut visited = 0;
    for spread in &doc.spreads {
        for (item, _, _) in leaves(&spread.items, &mut visited)? {
            if item.graphic().is_some() && !keep_graphics.contains(&item.id.0) {
                graphics.insert(item.id);
            }
        }
    }
    doc.update_items(
        |i| graphics.contains(&i.id),
        |i| {
            i.content = Content::Unassigned;
            i.live_caption = None;
            i.pdf_hidden_layers.clear();
            i.pdf_layer_override = false;
            i.media = None;
        },
    );
    doc.compact_assets();
    doc.check()?;
    let opts = designcraft_idml::ExportOptions { embed_images: true };
    let layer_doc = super::interchange::with_pdf_layer_variants(&doc, true)?;
    let (bytes, mut warnings) = designcraft_idml::export_idml_report(layer_doc.as_ref().unwrap_or(&doc), &opts);
    // Verify the actual exported IDML, including the local ids an agent will see when opening it.
    let reopened = designcraft_idml::import_idml_report(&bytes, &|_| None).map_err(|e| bad(COMMAND, e.to_string()))?;
    let reopened_bounds = page_bounds(&reopened.document, 0)?;
    let mut bindings = Vec::new();
    for (source_id, expected) in &before {
        // This is the IDML writer's canonical Self identifier (export/common.rs::uid).
        let xml_self = format!("u{:x}", source_id.0);
        let local = reopened.item_ids.get(&xml_self).ok_or_else(|| bad(COMMAND, "exported frame could not be reopened"))?;
        let actual = reopened_bounds.get(local).ok_or_else(|| bad(COMMAND, "exported frame no longer intersects the template page"))?;
        if actual.iter().zip(expected).any(|(a, b)| (a - b).abs() > 0.01) {
            return Err(bad(COMMAND, "IDML round trip changed template frame geometry; template not exported"));
        }
        bindings.push(json!({"sourceItem": source_id.0, "idmlSelf": xml_self, "templateItem": local.0, "boundsPt": actual,
            "templateStory": reopened.document.item(*local).and_then(|i| i.text_frame()).map(|t| t.story.0)}));
    }
    warnings.extend(reopened.warnings);
    warnings.push("Template export retains the engine's supported IDML model; full proprietary-feature fidelity is not certified. Parent-page content is retained; document photographs are cleared to empty frames.".into());
    let mut result = json!({"sourcePage": page, "pageNumber": number, "templatePage": 0, "pageCount": doc.page_count(),
        "clearedStories": stories.len(), "clearedGraphics": graphics.len(), "keptStories": keep_stories.len(), "bytes": bytes.len(), "warnings": warnings,
        "templateBindings": bindings, "keptStoryHashes": kept_story_hashes,
        "verified": {"reopened": true, "geometryTolerancePt": 0.01, "sourceDocumentUnchanged": true}});
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
            result["path"] = json!(path);
        }
        None => result["base64"] = json!(super::file::base64_encode(&bytes)),
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
