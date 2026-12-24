#[cfg(not(target_arch = "wasm32"))]
use super::EngineError;
use super::bytes::{base64_encode, from_bytes, to_bytes};
use super::place::read_source;
use super::{ItemId, Rect, Result, Selection, Session, Value, bad, json, str_param};

/// The selection as `.designcraft` snippet bytes.
pub(crate) fn snippet_bytes(s: &mut Session) -> Result<Vec<u8>> {
    to_bytes(&snippet_doc(s)?)
}

/// The selection as a snippet's document. A snippet can be placed from anywhere, so its button actions name files by
/// their absolute paths.
fn snippet_doc(s: &Session) -> Result<designcraft_doc::Document> {
    let d = crate::cmd::edit::clip_doc(s)?;
    let folder = s.doc()?.path.as_deref().and_then(|p| std::path::absolute(p).ok()).and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    Ok(folder.and_then(|dir| crate::cmd::buttons::rebase_files(&d, &dir, None)).unwrap_or(d))
}

pub(super) fn snippet_export(s: &mut Session, p: &Value) -> Result<Value> {
    let d = snippet_doc(s)?;
    let bytes = to_bytes(&d)?;
    match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            crate::io::write_file(path, &bytes).map_err(EngineError::Other)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "items": d.spreads.first().map(|s| s.items.len()).unwrap_or(0)}))
        }
        None => Ok(json!({"base64": base64_encode(&bytes), "bytes": bytes.len()})),
    }
}

pub(crate) fn snippet_place(s: &mut Session, p: &Value) -> Result<Value> {
    let src = from_bytes(&read_source(p)?.bytes)?;
    let ids: Vec<ItemId> = src.spreads.first().map(|sp| sp.items.iter().map(|i| i.id).collect()).unwrap_or_default();
    if ids.is_empty() {
        return Err(bad("snippet.place", "the snippet is empty"));
    }
    let ids = crate::cmd::object::by_layer(&src, ids);
    let layer = s.doc()?.active_layer;
    let sr = crate::cmd::spread_param(p, "snippet.place")?;
    let bounds = ids.iter().filter_map(|i| src.item(*i).map(|it| it.bounds())).reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO);
    let off = match (p.get("x").and_then(Value::as_f64), p.get("y").and_then(Value::as_f64)) {
        (Some(x), Some(y)) => designcraft_geom::Vec2::new(x - bounds.x0, y - bounds.y0),
        _ => designcraft_geom::Vec2::ZERO,
    };
    // A snippet is no saved document: its button actions keep only targets inside it, and name other files as this
    // document stores them.
    let source = crate::cmd::object::CopySource::other(&src, None, s.doc()?.path.as_deref());
    s.edit(|d, sel| {
        // Bring over styles and swatches the snippet uses that this document lacks.
        for sw in &src.swatches {
            if d.swatch(&sw.name).is_none() {
                d.swatches.push(sw.clone());
            }
        }
        let missing_p: Vec<_> = src.styles.paragraph.iter().filter(|ps| d.styles.para(&ps.name).is_none()).cloned().collect();
        let missing_c: Vec<_> = src.styles.character.iter().filter(|cs| d.styles.char_style(&cs.name).is_none()).cloned().collect();
        if !missing_p.is_empty() || !missing_c.is_empty() {
            let st = d.styles_mut();
            st.paragraph.extend(missing_p);
            st.character.extend(missing_c);
        }
        let entries: Vec<_> = ids.iter().map(|&id| (id, sr, off)).collect();
        let mut op = crate::cmd::object::CopiedFieldNames::from_source(source);
        let from = crate::cmd::object::CopyFrom::OtherDocument;
        let new = crate::cmd::object::duplicate_from_other_across(d, &src, &entries, &mut op, from)?.items;
        crate::cmd::object::put_on_layer(d, &new, layer);
        *sel = Selection::items(new.clone());
        Ok(crate::cmd::object::with_dropped_actions(json!({"ids": new.iter().map(|i| i.0).collect::<Vec<_>>()}), &op))
    })
}
