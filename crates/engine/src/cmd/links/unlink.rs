//! `links.unlink` (a graphic or text file stops following its file) and `links.summary` (what is
//! missing or modified, for the warnings before output and on open).

use std::path::Path;
use std::sync::Arc;

use designcraft_doc::{Asset, AssetData, AssetId, Content, Document, ItemId, PdfCrop, Storage};
use serde_json::{Value, json};

use super::{ImageChecks, LinkSelector, embed, file_name, image_status, link_selector, session_rows};
use crate::cmd::bad;
use crate::{Result, Session};

const ID: &str = "links.unlink";

/// `links.unlink {asset | item | story}`: the graphic's bytes become the document's own, with no
/// file behind them; a linked text story stops following its file (as `links.embed {story}`).
pub(super) fn unlink(s: &mut Session, p: &Value) -> Result<Value> {
    // The placement asked for, if any, and the asset it shows (or the one asked for).
    let (item, aid) = match link_selector(p, ID)? {
        LinkSelector::Story(sid) => {
            let path = s.doc()?.doc.story(sid).ok_or_else(|| bad(ID, "no such story"))?.file_link.as_ref().map(|l| l.path.clone());
            let path = path.ok_or_else(|| bad(ID, "the story isn't linked to a file"))?;
            embed(s, &json!({"story": sid.0}))?;
            return Ok(json!({"name": file_name(&path)}));
        }
        LinkSelector::Asset(aid) => (None, aid),
        LinkSelector::Item(iid) => {
            let it = super::placed_item(&s.doc()?.doc, iid, ID)?;
            (Some(iid), it.graphic().ok_or_else(|| bad(ID, "item is not a placed graphic"))?.asset)
        }
    };
    // Built before the edit: a graphic that can't be unlinked leaves the document as it was.
    let mut images = std::mem::take(&mut s.link_checks.images);
    let built = (|| {
        let st = s.doc()?;
        let a = st.doc.assets.get(&aid).ok_or_else(|| bad(ID, "no such graphic"))?;
        let (fresh, warning) = unlinked(a, st.path.as_deref().map(Path::new), &mut images)?;
        Ok::<_, crate::EngineError>((fresh, warning, st.doc.asset_ref_count(aid) == Some(1)))
    })();
    s.link_checks.images = images;
    let (fresh, warning, only_use) = built?;
    let name = fresh.name.clone();
    let r = s.edit(|d, _| {
        let asset = match item {
            Some(iid) => own_asset(d, iid, aid, fresh, only_use)?,
            None => {
                d.assets.insert(aid, Arc::new(fresh));
                aid
            }
        };
        let mut out = json!({"name": name, "asset": asset.0});
        if let Some(w) = warning {
            out["warning"] = Value::String(w);
        }
        Ok(out)
    })?;
    s.link_checks.images.clear();
    designcraft_doc::asset_data::links_changed();
    Ok(r)
}

/// Give placement `iid`, which shows asset `aid`, the asset `fresh` (built from `aid`): in place of
/// `aid` when it is the only use (`only_use`), else as a copy of its own (another id), so the
/// other placements keep `aid`. → the placement's asset. Fails, changing nothing, when the
/// placement no longer shows `aid`.
fn own_asset(d: &mut Document, iid: ItemId, aid: AssetId, mut fresh: Asset, only_use: bool) -> Result<AssetId> {
    let current = d.item(iid).and_then(|it| it.graphic()).map(|g| g.asset).ok_or_else(|| bad(ID, "item is not a placed graphic"))?;
    if current != aid {
        return Err(bad(ID, "placed graphic changed before unlink"));
    }
    if only_use {
        d.assets.insert(aid, Arc::new(fresh));
        return Ok(aid);
    }
    fresh.id = AssetId(d.alloc());
    let own = d.add_asset(fresh);
    let it = d.item_mut(iid).ok_or_else(|| bad(ID, "no such item"))?;
    let Content::Graphic(g) = &mut it.content else { return Err(bad(ID, "item is not a placed graphic")) };
    g.asset = own;
    Ok(own)
}

/// `a` with no link: the bytes it has become embedded, and its link record (paths, size and time,
/// hash) is cleared. A linked graphic whose file is missing keeps its preview instead, with a
/// warning saying so. → the asset and the warning.
fn unlinked(a: &Asset, document: Option<&Path>, images: &mut ImageChecks) -> Result<(Asset, Option<String>)> {
    let mut out = a.clone();
    let mut warning = None;
    // An embedded graphic with a link and no bytes (an IDML link that was never read) is missing.
    if a.storage == Storage::Embedded && !(a.link.is_some() && a.data.is_empty()) {
        if a.link.is_none() {
            return Err(bad(ID, format!("{} isn't linked", a.name)));
        }
        // Embedded or auto-embedded: the document's copy stays, whatever the file is now.
    } else if image_status(a, document, images, None).0 == "missing" {
        let proxy = a.proxy.as_ref().ok_or_else(|| bad(ID, format!("{}: the file is missing and has no preview; relink it first", a.name)))?;
        let bytes = proxy.data.load().map_err(|_| bad(ID, format!("{}: the file is missing and has no preview; relink it first", a.name)))?;
        out.data = AssetData::embedded_under(proxy.data.key(), bytes);
        out.mime = proxy.mime.clone();
        out.pixels = Some(proxy.pixels);
        // The preview is a bitmap of the page shown: nothing of a placed PDF's page or crop applies.
        out.page = 0;
        out.pdf_crop = PdfCrop::default();
        out.pdf_box = None;
        out.pdf_recorded_box = None;
        warning = Some(format!("{}: the file is missing, so its preview (at most 1024 px) is kept in the document", a.name));
    } else {
        // The bytes placed, not a modified file's newer ones.
        let bytes = match a.data.resident() {
            Some(bytes) => bytes,
            None => a.data.load().map_err(|e| bad(ID, format!("{}: {e}; update or relink it, then unlink it", a.name)))?,
        };
        // The same bytes: what was decoded from them stays usable.
        out.data = AssetData::embedded_under(a.data.key(), bytes);
    }
    out.clear_link();
    out.storage = Storage::Embedded;
    out.proxy = None;
    Ok((out, warning))
}

/// `links.summary {}`: the graphics whose files are missing and the graphics and text files that
/// changed, by the statuses of `links.list`, and how many are still being checked. An
/// auto-embedded graphic whose file is missing isn't listed: the document has its bytes.
pub(super) fn summary(s: &mut Session, _: &Value) -> Result<Value> {
    let rows = session_rows(s)?;
    let mut missing = Vec::new();
    let mut modified = Vec::new();
    let mut checking = 0usize;
    for row in &rows {
        let name = row.get("name").cloned().unwrap_or(Value::Null);
        let auto_embedded = row.get("autoEmbedded").and_then(Value::as_bool) == Some(true);
        match (row.get("status").and_then(Value::as_str), row.get("asset"), row.get("story")) {
            (Some("checking"), ..) => checking += 1,
            (Some("missing"), Some(asset), _) if !auto_embedded => missing.push(json!({"asset": asset, "name": name})),
            (Some("modified"), Some(asset), _) => modified.push(json!({"asset": asset, "name": name})),
            (Some("modified"), None, Some(story)) => modified.push(json!({"story": story, "name": name})),
            _ => {}
        }
    }
    Ok(json!({"missing": missing, "modified": modified, "checking": checking}))
}
