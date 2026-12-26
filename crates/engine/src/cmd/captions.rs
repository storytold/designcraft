//! Object › Captions › Generate Static Caption: a text frame beside each selected object, filled
//! from its metadata.

use designcraft_doc::{Document, Item, ItemId, ParaFormat, Selection};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_selection, str_param, targets};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "object.caption",
        "Generate Static Caption",
        ["Object", "Captions"],
        None,
        "{text?: template (default \"{name}\"; variables {name} {path} {altText} {label} {ppi} {dimensions} {format} {title} {creator} {author} {description} {headline} (XMP only) {copyright} {dateCreated} {keywords}), position?: below|above|left|right, offset? (pt, 0), height? (pt, 24), style?: paragraph style, live?: bool (kept current as the source changes), ids?} → {ids}",
        has_selection,
        caption
    )]
}

/// The metadata variables of `it`.
fn variable(d: &Document, it: &Item, xf: designcraft_geom::Affine, name: &str) -> String {
    let g = it.graphic();
    let asset = g.and_then(|g| d.assets.get(&g.asset));
    let meta = asset.and_then(|a| a.metadata.as_ref());
    match name {
        "name" => asset.map(|a| a.name.clone()).unwrap_or_default(),
        "path" => asset.and_then(|a| a.link.clone()).unwrap_or_default(),
        "altText" => it.alt_text.clone(),
        "label" => it.label.clone(),
        "format" => asset.map(|a| a.mime.rsplit('/').next().unwrap_or("").to_uppercase()).unwrap_or_default(),
        "dimensions" => asset.and_then(|a| a.pixels).map(|(w, h)| format!("{w} × {h}")).unwrap_or_default(),
        "ppi" => match (g, asset.and_then(|a| a.pixels)) {
            (Some(g), Some((w, _))) if g.size.0 > 0.0 => {
                let m = (xf * g.xf).as_coeffs();
                let scale = m[0].hypot(m[1]);
                let inches = g.size.0 * scale / 72.0;
                if inches > 0.0 { format!("{}", (w as f64 / inches).round()) } else { String::new() }
            }
            _ => String::new(),
        },
        "title" => meta.and_then(|m| m.title.clone()).unwrap_or_default(),
        "creator" | "author" => meta.and_then(|m| m.creator.clone()).unwrap_or_default(),
        "description" => meta.and_then(|m| m.description.clone()).unwrap_or_default(),
        "headline" => meta.and_then(|m| m.headline.clone()).unwrap_or_default(),
        "copyright" => meta.and_then(|m| m.copyright.clone()).unwrap_or_default(),
        "dateCreated" => meta.and_then(|m| m.date_created.clone()).unwrap_or_default(),
        "keywords" => meta.map(|m| m.keywords.join(", ")).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Drop DesignCraft's private-use story marker range (`U+E000..=U+E1FF`) at the story boundary so
/// external image metadata cannot inject page numbers or document text variables.
fn strip_story_markers(s: String) -> String {
    if s.chars().any(|c| ('\u{E000}'..='\u{E1FF}').contains(&c)) { s.chars().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).collect() } else { s }
}

pub(crate) fn fill(d: &Document, it: &Item, xf: designcraft_geom::Affine, template: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        match rest[i..].find('}') {
            Some(j) => {
                out.push_str(&strip_story_markers(variable(d, it, xf, &rest[i + 1..i + j])));
                rest = &rest[i + j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn caption(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "object.caption";
    let ids = targets(s, p)?;
    let template = str_param(p, "text").unwrap_or("{name}").to_string();
    let pos = str_param(p, "position").unwrap_or("below").to_string();
    if !["below", "above", "left", "right"].contains(&pos.as_str()) {
        return Err(bad(ID, format!("unknown position `{pos}`")));
    }
    let offset = p.get("offset").and_then(Value::as_f64).unwrap_or(0.0);
    let height = p.get("height").and_then(Value::as_f64).unwrap_or(24.0).max(1.0);
    let style = str_param(p, "style").map(str::to_string);
    let live = p.get("live").and_then(Value::as_bool).unwrap_or(false);
    if let Some(st) = &style
        && s.doc()?.doc.styles.para(st).is_none()
    {
        return Err(bad(ID, format!("no paragraph style `{st}`")));
    }
    let lid = s.doc()?.active_layer;
    s.edit(|d, sel| {
        let mut made = Vec::new();
        for id in &ids {
            let Some(loc) = d.find(*id) else { continue };
            let Some(it) = d.item_at(&loc) else { continue };
            let xf = d.parent_xf(&loc) * it.xf;
            let b = xf.transform_rect_bbox(it.inner_bounds());
            let text = fill(d, it, xf, &template);
            let r = match pos.as_str() {
                "above" => Rect::new(b.x0, b.y0 - offset - height, b.x1, b.y0 - offset),
                "left" => Rect::new(b.x0 - offset - 144.0, b.y0, b.x0 - offset, b.y1),
                "right" => Rect::new(b.x1 + offset, b.y0, b.x1 + offset + 144.0, b.y1),
                _ => Rect::new(b.x0, b.y1 + offset, b.x1, b.y1 + offset + height),
            };
            let para = ParaFormat { style: style.clone().unwrap_or_else(|| d.styles.default_paragraph.clone()), ..Default::default() };
            let source = *id;
            let (cid, _) = d.add_text_frame(loc.spread, r, lid, &text, para)?;
            if live && let Some(c) = d.item_mut(cid) {
                c.live_caption = Some(designcraft_doc::LiveCaption { source, template: template.clone() });
            }
            made.push(cid);
        }
        if made.is_empty() {
            return Err(bad(ID, "nothing to caption"));
        }
        *sel = Selection::items(made.clone());
        Ok(json!({"ids": made.iter().map(|i: &ItemId| i.0).collect::<Vec<_>>()}))
    })
}

/// Whether any item on the document spreads or anchored in text, inside groups included, is a
/// live caption: the items [`refresh_live`] visits.
pub(crate) fn has_live(d: &Document) -> bool {
    d.spreads.iter().any(|sp| sp.items.has_any(designcraft_doc::ItemFlags::LIVE_CAPTION))
        || (d.has_anchored_items() && d.anchored_items().iter().any(|(_, it)| it.live_caption.is_some()))
}

/// The item `id` on a document spread or anchored in text, with the transform of its parent
/// groups.
fn source(d: &Document, id: ItemId) -> Option<(&Item, designcraft_geom::Affine)> {
    fn within(it: &Item, id: ItemId, xf: designcraft_geom::Affine) -> Option<(&Item, designcraft_geom::Affine)> {
        if it.id == id {
            return Some((it, xf));
        }
        it.children().iter().find_map(|c| within(c, id, xf * it.xf))
    }
    if let Some(loc) = d.find(id) {
        return d.item_at(&loc).map(|it| (it, d.parent_xf(&loc)));
    }
    // `anchored_items` lists a group before its members, so a member is found through its group.
    d.anchored_items().into_iter().find_map(|(_, it)| within(it, id, designcraft_geom::Affine::IDENTITY))
}

/// Bring live captions up to date with their source objects (the text frame's story is
/// replaced when its text changed; a caption whose source is gone keeps its last text).
pub(crate) fn refresh_live(d: &mut Document) -> bool {
    let mut todo = Vec::new();
    let spread = d.all_items().into_iter().filter_map(|id| d.item(id));
    let anchored = d.has_anchored_items().then(|| d.anchored_items()).into_iter().flatten().map(|(_, it)| it);
    for c in spread.chain(anchored) {
        let (Some(lc), Some(tf)) = (&c.live_caption, c.text_frame()) else { continue };
        let Some((src, parent)) = source(d, lc.source) else { continue };
        let text = fill(d, src, parent * src.xf, &lc.template);
        if d.story(tf.story).is_some_and(|st| st.text != text) {
            todo.push((tf.story, text));
        }
    }
    let changed = !todo.is_empty();
    for (sid, text) in todo {
        if let Some(st) = d.story_mut(sid) {
            let len = st.len();
            st.replace(0..len, &text);
        }
        d.prune_story_text_ranges(sid);
    }
    changed
}

/// Keep a text selection inside its story after `refresh_live` replaced the story's text.
pub(crate) fn clamp_text_selection(d: &Document, sel: &mut Selection) {
    if let Some(ts) = sel.text.as_mut()
        && ts.cell.is_none()
        && let Some(st) = d.story(ts.story)
    {
        ts.anchor = designcraft_doc::floor_char_boundary(&st.text, ts.anchor);
        ts.focus = designcraft_doc::floor_char_boundary(&st.text, ts.focus);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn static_caption_from_metadata() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": "Harbour at dawn", "ids": [a]})).unwrap();
        s.execute("object.label", &json!({"label": "fig-1", "ids": [a]})).unwrap();
        let r = s.execute("object.caption", &json!({"ids": [a], "text": "Figure {label}: {altText}", "offset": 6})).unwrap();
        let cid = designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let c = d.item(cid).unwrap();
        let b = c.bounds();
        assert_eq!((b.x0, b.y0, b.x1), (72.0, 178.0, 272.0));
        let sid = c.text_frame().unwrap().story;
        assert_eq!(d.stories[&sid].text, "Figure fig-1: Harbour at dawn");
        assert!(s.execute("object.caption", &json!({"ids": [a], "position": "sideways"})).is_err());
    }

    #[test]
    fn live_caption_follows_its_source() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": "First", "ids": [a]})).unwrap();
        let r = s.execute("object.caption", &json!({"ids": [a], "text": "Photo: {altText}", "live": true})).unwrap();
        let cid = designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap());
        let text = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.stories[&d.item(cid).unwrap().text_frame().unwrap().story].text.clone()
        };
        assert_eq!(text(&s), "Photo: First");
        s.execute("object.altText", &json!({"text": "Second", "ids": [a]})).unwrap();
        assert_eq!(text(&s), "Photo: Second", "updated with the source");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s), "Photo: First", "one undo step for both");
    }

    #[test]
    fn live_caption_follows_a_committed_gesture() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": "First", "ids": [a]})).unwrap();
        let r = s.execute("object.caption", &json!({"ids": [a], "text": "Photo: {altText}", "live": true})).unwrap();
        let cid = designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap());
        let text = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.stories[&d.item(cid).unwrap().text_frame().unwrap().story].text.clone()
        };
        s.begin_interaction("Alt Text").unwrap();
        s.preview("object.altText", json!({"text": "Second", "ids": [a]})).unwrap();
        let revision = s.doc().unwrap().revision;
        s.commit_interaction().unwrap();
        assert_eq!(text(&s), "Photo: Second", "updated when the gesture commits");
        assert_ne!(s.doc().unwrap().revision, revision, "caches keyed by the revision draw the new caption");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s), "Photo: First", "one undo step for both");
    }

    #[test]
    fn auto_sized_live_caption_fits_a_committed_gesture() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": "First", "ids": [a]})).unwrap();
        let r = s.execute("object.caption", &json!({"ids": [a], "text": "Photo: {altText}", "live": true})).unwrap();
        let cid = r["ids"][0].as_u64().unwrap();
        s.execute("object.textFrameOptions", &json!({"ids": [cid], "autoSize": "heightOnly"})).unwrap();
        let height = |s: &Session| s.doc().unwrap().doc.item(designcraft_doc::ItemId(cid)).unwrap().bounds().height();
        let short = height(&s);
        let long = "A harbour at dawn, with the fishing boats coming in one after another past the lighthouse and the long stone pier";
        s.begin_interaction("Alt Text").unwrap();
        s.preview("object.altText", json!({"text": long, "ids": [a]})).unwrap();
        s.commit_interaction().unwrap();
        assert!(height(&s) > short + 5.0, "the caption frame grows with its text: {short} -> {}", height(&s));
    }

    #[test]
    fn grouped_live_caption_follows_its_source() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"rect": [300, 72, 400, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": "First", "ids": [a]})).unwrap();
        let r = s.execute("object.caption", &json!({"ids": [a], "text": "Photo: {altText}", "live": true})).unwrap();
        let cid = designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap());
        // The only live caption sits inside a group, not at the top of the spread.
        s.execute("object.group", &json!({"ids": [cid.0, b]})).unwrap();
        let text = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.stories[&d.item(cid).unwrap().text_frame().unwrap().story].text.clone()
        };
        s.execute("object.altText", &json!({"text": "Second", "ids": [a]})).unwrap();
        assert_eq!(text(&s), "Photo: Second", "updated by a command");
        s.begin_interaction("Alt Text").unwrap();
        s.preview("object.altText", json!({"text": "Third", "ids": [a]})).unwrap();
        s.commit_interaction().unwrap();
        assert_eq!(text(&s), "Photo: Third", "updated when the gesture commits");
    }

    #[test]
    fn live_caption_follows_an_anchored_source_when_both_are_anchored() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 72, height: 72, pixels: vec![200u8; 72 * 72 * 4] }.to_png();
        let b64 = crate::cmd::file::base64_encode(&png);
        let image =
            s.execute("file.place", &json!({"base64": b64, "name": "photo.png", "x": 300, "y": 300, "width": 72})).unwrap()["id"].as_u64().unwrap();
        let r = s.execute("object.caption", &json!({"ids": [image], "text": "Photo: {ppi}", "live": true})).unwrap();
        let caption = r["ids"][0].as_u64().unwrap();
        let caption_story = s.doc().unwrap().doc.item(designcraft_doc::ItemId(caption)).unwrap().text_frame().unwrap().story;
        let host = s.execute("frame.create", &json!({"rect": [72, 72, 272, 272], "content": "text", "text": "Before after."})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(host)).unwrap().text_frame().unwrap().story;
        s.execute("anchored.insert", &json!({"ids": [image], "story": sid.0, "pos": 6})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [caption], "story": sid.0, "pos": 0})).unwrap();
        let text = |s: &Session| s.doc().unwrap().doc.stories[&caption_story].text.clone();
        let before = text(&s);
        let (index, bounds) = {
            let d = &s.doc().unwrap().doc;
            let objects = &d.story(sid).unwrap().objects;
            let k = objects.iter().position(|o| o.item.id.0 == image).unwrap();
            (k, objects[k].item.bounds())
        };
        let half = [bounds.x0, bounds.y0, bounds.x0 + bounds.width() / 2.0, bounds.y0 + bounds.height() / 2.0];
        s.execute(
            "anchored.resize",
            &json!({"story": sid.0, "index": index, "from": [bounds.x0, bounds.y0, bounds.x1, bounds.y1], "to": half, "content": true}),
        )
        .unwrap();
        assert_ne!(text(&s), before, "the anchored caption follows the anchored image's resolution");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s), before, "one undo step for both");
    }

    /// A session with a live caption reading "Photo: First" and the caret at its end.
    fn caret_at_end_of_live_caption() -> (Session, designcraft_doc::StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.altText", &json!({"text": "First", "ids": [a]})).unwrap();
        let r = s.execute("object.caption", &json!({"ids": [a], "text": "Photo: {altText}", "live": true})).unwrap();
        let cid = designcraft_doc::ItemId(r["ids"][0].as_u64().unwrap());
        let sid = s.doc().unwrap().doc.item(cid).unwrap().text_frame().unwrap().story;
        let len = "Photo: First".len();
        s.execute("text.select", &json!({"story": sid.0, "anchor": len, "focus": len})).unwrap();
        (s, sid)
    }

    fn assert_caret_inside(s: &Session, sid: designcraft_doc::StoryId) {
        let st = s.doc().unwrap();
        let len = st.doc.stories[&sid].text.len();
        let ts = st.selection.text.unwrap();
        assert!(ts.anchor <= len && ts.focus <= len, "caret {}..{} past the end of {len} bytes", ts.anchor, ts.focus);
        assert!(s.ime_text_context().is_some(), "the caret still describes its text");
    }

    #[test]
    fn caret_stays_inside_a_live_caption_that_discards_typing() {
        let (mut s, sid) = caret_at_end_of_live_caption();
        s.execute("text.insert", &json!({"text": " and more"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, "Photo: First");
        assert_caret_inside(&s, sid);
    }

    #[test]
    fn caret_stays_inside_a_live_caption_after_a_committed_gesture() {
        let (mut s, sid) = caret_at_end_of_live_caption();
        s.begin_interaction("Typing").unwrap();
        s.preview("text.insert", json!({"text": " and more"})).unwrap();
        s.commit_interaction().unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, "Photo: First");
        assert_caret_inside(&s, sid);
    }

    fn png_with_xmp(xmp: Option<&str>) -> Vec<u8> {
        let base = designcraft_images::png_from_rgba(2, 2, vec![128; 16]).unwrap();
        let Some(xmp) = xmp else { return base };
        let mut data = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
        data.extend_from_slice(xmp.as_bytes());
        let mut crc = 0xffff_ffffu32;
        for &b in b"iTXt".iter().chain(&data) {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        let mut chunk = Vec::with_capacity(data.len() + 12);
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"iTXt");
        chunk.extend_from_slice(&data);
        chunk.extend_from_slice(&(!crc).to_be_bytes());
        let split = base.len() - 12;
        let mut out = Vec::with_capacity(base.len() + chunk.len());
        out.extend_from_slice(&base[..split]);
        out.extend_from_slice(&chunk);
        out.extend_from_slice(&base[split..]);
        out
    }

    fn xmp_packet(title: &str, headline: &str, creator: &str, desc: &str, rights: &str, date: &str, keywords: &[&str]) -> String {
        let kw: String = keywords.iter().map(|k| format!("<rdf:li>{k}</rdf:li>")).collect();
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" photoshop:Headline="{headline}" photoshop:DateCreated="{date}"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">{title}</rdf:li></rdf:Alt></dc:title><dc:creator><rdf:Seq><rdf:li>{creator}</rdf:li></rdf:Seq></dc:creator><dc:description><rdf:Alt><rdf:li xml:lang="x-default">{desc}</rdf:li></rdf:Alt></dc:description><dc:rights><rdf:Alt><rdf:li xml:lang="x-default">{rights}</rdf:li></rdf:Alt></dc:rights><dc:subject><rdf:Bag>{kw}</rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#
        )
    }

    #[test]
    fn embedded_image_metadata_drives_captions_links_list_relink_and_roundtrip() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let xmp1 = xmp_packet(
            "Harbour Dawn",
            "Morning Catch",
            "Jane Doe",
            "Boats at sunrise",
            "© 2026 Jane Doe",
            "2026-05-01T06:30:00",
            &["harbour", "dawn"],
        );
        let img1 = png_with_xmp(Some(&xmp1));
        let placed = s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&img1), "name": "harbour.png"})).unwrap();
        let id = placed["id"].as_u64().unwrap();
        let aid = placed["asset"].as_u64().unwrap();

        // Static caption resolves all embedded metadata fields and the {author} alias.
        let stat = s
            .execute(
                "object.caption",
                &json!({
                    "ids": [id],
                    "text": "{title} | {headline} | {creator}/{author} | {description} | {copyright} | {dateCreated} | {keywords}"
                }),
            )
            .unwrap();
        let stat_id = designcraft_doc::ItemId(stat["ids"][0].as_u64().unwrap());
        let stat_story = s.doc().unwrap().doc.item(stat_id).unwrap().text_frame().unwrap().story;
        assert_eq!(
            s.doc().unwrap().doc.stories[&stat_story].text,
            "Harbour Dawn | Morning Catch | Jane Doe/Jane Doe | Boats at sunrise | © 2026 Jane Doe | 2026-05-01T06:30:00 | harbour, dawn"
        );

        // links.list exposes the extracted metadata.
        let links = s.execute("links.list", &json!({})).unwrap();
        let row = links.as_array().unwrap().iter().find(|r| r["asset"] == aid).unwrap();
        assert_eq!(row["metadata"]["title"], "Harbour Dawn");
        assert_eq!(row["metadata"]["headline"], "Morning Catch");
        assert_eq!(row["metadata"]["creator"], "Jane Doe");
        assert_eq!(row["metadata"]["description"], "Boats at sunrise");
        assert_eq!(row["metadata"]["copyright"], "© 2026 Jane Doe");
        assert_eq!(row["metadata"]["dateCreated"], "2026-05-01T06:30:00");
        assert_eq!(row["metadata"]["keywords"], json!(["harbour", "dawn"]));

        // Live caption updates automatically when relinked and clears on an image without metadata.
        let live = s.execute("object.caption", &json!({"ids": [id], "text": "{headline}: {creator} ({copyright})", "live": true})).unwrap();
        let live_id = designcraft_doc::ItemId(live["ids"][0].as_u64().unwrap());
        let live_text = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.stories[&d.item(live_id).unwrap().text_frame().unwrap().story].text.clone()
        };
        assert_eq!(live_text(&s), "Morning Catch: Jane Doe (© 2026 Jane Doe)");

        let xmp2 = xmp_packet("Dusk", "Evening Return", "John Roe", "Quiet pier", "CC-BY", "2026-05-02T19:00:00", &[]);
        let img2 = png_with_xmp(Some(&xmp2));
        s.execute("links.relinkFiles", &json!({"asset": aid, "files": [{"name": "dusk.png", "base64": crate::cmd::base64_encode(&img2)}]})).unwrap();
        assert_eq!(live_text(&s), "Evening Return: John Roe (CC-BY)");

        // Native save + reopen preserves embedded metadata.
        let saved = s.execute("file.serialize", &json!({})).unwrap();
        let mut reopened = Session::new();
        reopened.execute("file.openBytes", &json!({"name": "cap.designcraft", "base64": saved["base64"]})).unwrap();
        let reopened_links = reopened.execute("links.list", &json!({})).unwrap();
        let reopened_row = reopened_links.as_array().unwrap().iter().find(|r| r["asset"] == aid).unwrap();
        assert_eq!(reopened_row["metadata"]["headline"], "Evening Return");
        assert_eq!(reopened_row["metadata"]["creator"], "John Roe");

        // Relinking to an image without metadata degrades gracefully to empty fields and omits metadata in links.list.
        let plain = png_with_xmp(None);
        s.execute("links.relinkFiles", &json!({"asset": aid, "files": [{"name": "plain.png", "base64": crate::cmd::base64_encode(&plain)}]}))
            .unwrap();
        assert_eq!(live_text(&s), ":  ()");
        let plain_links = s.execute("links.list", &json!({})).unwrap();
        let plain_row = plain_links.as_array().unwrap().iter().find(|r| r["asset"] == aid).unwrap();
        assert!(plain_row.get("metadata").is_none());

        // Undo restores the previous relink and live caption in one step.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(live_text(&s), "Evening Return: John Roe (CC-BY)");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn modified_linked_image_refreshes_metadata_and_live_caption_on_export_package_and_copy_to() {
        let dir = std::env::temp_dir().join(format!("dc-meta-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let img_path = dir.join("photo.png");

        let v1 = png_with_xmp(Some(&xmp_packet("Dawn", "First Light", "Alice", "Early shot", "© Alice", "2026-05-01T06:00:00", &[])));
        let long_copyright = "© Bob — Extended attribution text long enough to wrap onto multiple lines inside the caption frame";
        let v2 = png_with_xmp(Some(&xmp_packet("Noon", "High Sun", "Bob", "Updated shot", long_copyright, "2026-05-02T12:00:00", &[])));
        std::fs::write(&img_path, &v1).unwrap();

        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let placed = s.execute("file.place", &json!({"path": img_path.to_string_lossy(), "x": 72, "y": 72})).unwrap();
        let id = placed["id"].as_u64().unwrap();
        let aid = placed["asset"].as_u64().unwrap();
        // upstream/main auto-embeds bitmaps <= 48 KiB on place; switch this fixture to Storage::Linked
        // (matching cmd::export::linked_tests::linked_session) to test modified linked files on disk.
        {
            let st = s.doc_mut().unwrap();
            let a = std::sync::Arc::make_mut(std::sync::Arc::make_mut(&mut st.doc).assets.get_mut(&designcraft_doc::AssetId(aid)).unwrap());
            a.storage = designcraft_doc::Storage::Linked;
            a.auto_embedded = false;
            a.link_fingerprint = Some(crate::asset_io::fingerprint_from(&std::fs::metadata(&img_path).unwrap()));
            a.link_hash = Some(crate::asset_io::content_hash(&v1));
            a.data = designcraft_doc::AssetData::linked(designcraft_doc::LinkedSource::of(a, None).unwrap());
        }
        let live = s.execute("object.caption", &json!({"ids": [id], "text": "{creator} ({copyright})", "live": true, "height": 18})).unwrap();
        let live_id = designcraft_doc::ItemId(live["ids"][0].as_u64().unwrap());
        s.execute("object.textFrameOptions", &json!({"ids": [live_id.0], "autoSize": "heightOnly"})).unwrap();
        let live_text = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            d.stories[&d.item(live_id).unwrap().text_frame().unwrap().story].text.clone()
        };
        let live_height = |s: &Session| s.doc().unwrap().doc.item(live_id).unwrap().bounds().height();
        let orig_height = live_height(&s);
        assert_eq!(live_text(&s), "Alice (© Alice)");

        let expected_v2 = format!("Bob ({long_copyright})");

        // Modify the linked image on disk without calling links.update.
        std::fs::write(&img_path, &v2).unwrap();

        // HTML export uses the modified bytes and pairs them with refreshed live captions,
        // without mutating the open document.
        let html = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(html.contains(&expected_v2) && !html.contains("Alice (© Alice)"), "{html}");
        assert_eq!(live_text(&s), "Alice (© Alice)");

        // Reflowable EPUB export also pairs the modified image with refreshed live captions.
        let epub = s.execute("file.exportEpub", &json!({})).unwrap();
        let epub_bytes = crate::cmd::file::base64_decode(epub["base64"].as_str().unwrap());
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub_bytes)).unwrap();
        let mut xhtml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("OEBPS/content.xhtml").unwrap(), &mut xhtml).unwrap();
        assert!(xhtml.contains(&expected_v2) && !xhtml.contains("Alice (© Alice)"), "{xhtml}");

        // Rasterized live captions in EPUB render the refreshed caption pixels, not the stale ones.
        std::fs::write(&img_path, &v1).unwrap();
        s.execute("object.exportOptions", &json!({"ids": [live_id.0], "rasterize": true})).unwrap();
        let epub_r1 = crate::cmd::file::base64_decode(s.execute("file.exportEpub", &json!({})).unwrap()["base64"].as_str().unwrap());
        std::fs::write(&img_path, &v2).unwrap();
        let epub_r2 = crate::cmd::file::base64_decode(s.execute("file.exportEpub", &json!({})).unwrap()["base64"].as_str().unwrap());
        s.execute("edit.undo", &json!({})).unwrap();
        let caption_png = |bytes: Vec<u8>, photo: &[u8]| -> Vec<u8> {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            (0..z.len())
                .find_map(|i| {
                    let mut f = z.by_index(i).ok()?;
                    let name = f.name().ok()?;
                    if name.starts_with("OEBPS/images/") && name.ends_with(".png") {
                        let mut buf = Vec::new();
                        std::io::Read::read_to_end(&mut f, &mut buf).ok()?;
                        (buf != photo).then_some(buf)
                    } else {
                        None
                    }
                })
                .expect("rasterized caption PNG")
        };
        assert_ne!(caption_png(epub_r1, &v1), caption_png(epub_r2, &v2), "rasterized caption reflects modified link");

        // Package writes the modified image alongside refreshed metadata, live captions, and auto-sized height.
        let pkg_dir = dir.join("pkg");
        let pkg = s.execute("file.package", &json!({"dir": pkg_dir.to_string_lossy(), "idml": false, "pdf": false})).unwrap();
        let pkg_doc_path = pkg["files"][0].as_str().unwrap();
        let mut pkg_session = Session::new();
        pkg_session.execute("file.open", &json!({"path": pkg_doc_path})).unwrap();
        let pkg_links = pkg_session.execute("links.list", &json!({})).unwrap();
        let pkg_row = pkg_links.as_array().unwrap().iter().find(|r| r["asset"] == aid).unwrap();
        assert_eq!(pkg_row["metadata"]["creator"], "Bob");
        assert_eq!(pkg_row["metadata"]["copyright"], long_copyright);
        assert_eq!(live_text(&pkg_session), expected_v2);
        assert!(live_height(&pkg_session) > orig_height, "packaged heightOnly caption grew for longer metadata");

        // Copy Link(s) To refreshes metadata and live captions on the open document too.
        let copy_dir = dir.join("copies");
        s.execute("links.copyTo", &json!({"dir": copy_dir.to_string_lossy()})).unwrap();
        let copied_links = s.execute("links.list", &json!({})).unwrap();
        let copied_row = copied_links.as_array().unwrap().iter().find(|r| r["asset"] == aid).unwrap();
        assert_eq!(copied_row["metadata"]["creator"], "Bob");
        assert_eq!(copied_row["metadata"]["copyright"], long_copyright);
        assert_eq!(live_text(&s), expected_v2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_captions_strip_reserved_story_markers() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"title": "SecretDocTitle"})).unwrap();
        let tainted_creator = "Ada\u{E100}\u{E000}Lovelace";
        let xmp = xmp_packet("Title", "Headline", tainted_creator, "Desc", "Rights", "2026-05-01T00:00:00", &[]);
        let img = png_with_xmp(Some(&xmp));
        let placed = s.execute("file.place", &json!({"name": "tainted.png", "base64": crate::cmd::base64_encode(&img)})).unwrap();
        let id = placed["id"].as_u64().unwrap();

        // Metadata values strip U+E000..=U+E1FF markers, while intentional template markers stay intact.
        let cap = s.execute("object.caption", &json!({"ids": [id], "text": "By {creator} (\u{E100})", "live": true})).unwrap();
        let cap_id = designcraft_doc::ItemId(cap["ids"][0].as_u64().unwrap());
        let story_id = s.doc().unwrap().doc.item(cap_id).unwrap().text_frame().unwrap().story;
        assert_eq!(s.doc().unwrap().doc.stories[&story_id].text, "By AdaLovelace (\u{E100})");

        let html = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(html.contains("By AdaLovelace ("), "{html}");
        assert!(!html.contains("AdaSecretDocTitle"), "metadata must not expand document text variables: {html}");
    }
}
