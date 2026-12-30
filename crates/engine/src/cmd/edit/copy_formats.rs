//! What Copy of objects puts on the system clipboard for other processes: DesignCraft's own
//! flavour (another DesignCraft pastes the objects exactly), craft-objects (the other Craft apps),
//! a PDF of the objects on a page cropped to them (vector apps), a PNG picture of them (raster
//! apps), and their stories' text when they hold any. A text copy of exactly one table, or of a
//! selected cell range, also puts the table on it as craft-objects ([`copied_table`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use designcraft_compose::Cache;
use designcraft_doc::{Document, SpreadRef, StoryId, Table};
use designcraft_geom::{Affine, Rect};

use crate::Session;
use crate::clipboard::{ClipSnapshot, objects};

/// The system clipboard's formats for one copy, best first: DesignCraft's own flavour
/// ([`PRIVATE_MIME`](crate::clipboard::PRIVATE_MIME)), craft-objects, PDF, PNG, text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipboardFormats {
    pub private: Option<Vec<u8>>,
    pub objects: Option<Vec<u8>>,
    pub pdf: Option<Vec<u8>>,
    pub png: Option<Vec<u8>>,
    pub text: Option<String>,
}

/// The objects the last copy took, with what rendering them needs. It can move to another
/// thread, where [`formats`](Self::formats) makes the clipboard formats without the session.
pub struct CopiedObjects {
    clip: Arc<ClipSnapshot>,
    cache: Arc<Cache>,
}

/// The objects the last copy took; `None` when the last copy was text or nothing was copied.
pub fn copied_objects(s: &Session) -> Option<CopiedObjects> {
    if s.text_clipboard.is_some() {
        return None;
    }
    Some(CopiedObjects { clip: Arc::new(s.clipboard.clone()?), cache: s.cache.clone() })
}

impl CopiedObjects {
    /// The copy itself: what Paste takes while the system clipboard still holds this copy.
    pub fn snapshot(&self) -> Arc<ClipSnapshot> {
        self.clip.clone()
    }

    /// The copied text frames' stories, one paragraph each; `None` when none has text.
    pub fn text(&self) -> Option<String> {
        copied_text(&self.clip.doc)
    }

    /// Every flavour. Rendering takes a while for many objects or large ones. A flavour whose
    /// making fails (also by a panic) is left out; the others still go. Once `stop` is set, the
    /// flavours not yet made are left out too.
    pub fn formats(&self, stop: &AtomicBool) -> ClipboardFormats {
        // Compositions made here stay here: the session's cache is only read.
        let cache = Cache::over(self.cache.clone());
        let doc = &self.clip.doc;
        let unless_stopped = |flavour: &str, make: &dyn Fn() -> Option<Vec<u8>>| {
            if stop.load(Ordering::Relaxed) { None } else { guarded(flavour, make) }
        };
        ClipboardFormats {
            objects: unless_stopped("craft-objects", &|| {
                craft_objects::bundle::encode(&objects::to_objects(&self.clip, &cache), &craft_objects::Limits::DEFAULT)
                    .map_err(|e| log::warn!("the copied objects' craft-objects flavour: {e}"))
                    .ok()
            }),
            pdf: unless_stopped("PDF", &|| pdf(doc, &cache)),
            png: unless_stopped("PNG", &|| png(doc, &cache)),
            ..ClipboardFormats::unrendered(&self.clip)
        }
    }
}

/// A text copy that is exactly one table, or a selected cell range cut out as a table, with what
/// making its flavours needs. Like [`CopiedObjects`] it can move to another thread.
pub struct CopiedTable {
    doc: Arc<Document>,
    story: StoryId,
    table: Arc<Table>,
    cache: Arc<Cache>,
    text: String,
    /// `table` is a cell range cut out of the table of the same id in `doc`.
    cut_out: bool,
}

/// The table the last copy took when it was a text selection of exactly one table in a story
/// (its anchor's paragraph, with or without the separator) or a selected cell range; `None` for
/// any other copy.
pub fn copied_table(s: &Session) -> Option<CopiedTable> {
    let (slice, text, _) = s.text_clipboard.as_ref()?;
    let copy = s.copied_table.as_ref().filter(|c| Arc::ptr_eq(&c.slice, slice))?;
    Some(CopiedTable {
        doc: copy.doc.clone(),
        story: copy.story,
        table: copy.table.clone(),
        cache: s.cache.clone(),
        text: text.clone(),
        cut_out: copy.cut_out,
    })
}

impl CopiedTable {
    /// The copy's text and the table alone as craft-objects, placed where it is laid out, with a
    /// rendered PNG as its fallback. Rendering takes a while for a large table. A paste at the
    /// caret in this process takes the session's text clipboard instead, which keeps everything.
    /// A cut-out cell range is placed where its source table starts; when none of it lays out
    /// there, only the text goes.
    pub fn formats(&self) -> ClipboardFormats {
        // Compositions made here stay here: the session's cache is only read.
        let cache = Cache::over(self.cache.clone());
        ClipboardFormats {
            objects: guarded("craft-objects", || {
                let doc = if self.cut_out { self.cut_out_in_place(&cache)? } else { self.doc.clone() };
                craft_objects::bundle::encode(&objects::table_to_objects(&doc, &cache, self.story, &self.table), &craft_objects::Limits::DEFAULT)
                    .map_err(|e| log::warn!("the copied table's craft-objects flavour: {e}"))
                    .ok()
            }),
            text: Some(self.text.clone()),
            ..Default::default()
        }
    }

    /// The document with the cut-out in its source table's place, so it lays out where that table
    /// starts, with its own rows' heights (the craft-objects table takes them from the layout of
    /// the table of its id). `None` when none of it lays out there.
    fn cut_out_in_place(&self, cache: &Cache) -> Option<Arc<Document>> {
        let mut doc = (*self.doc).clone();
        // A nested table's host is its container cell's text.
        let host = doc.story_mut(self.story)?.table_host_mut(self.table.id)?;
        host.tables.insert(self.table.id, self.table.clone());
        let laid_out = cache.get(&doc, self.story, None).frames.iter().any(|f| !designcraft_compose::placed_table_frags(f, self.table.id).is_empty());
        laid_out.then(|| Arc::new(doc))
    }
}

impl ClipboardFormats {
    /// The flavours made without composing or rendering: DesignCraft's own and the text. Quick
    /// enough for the UI thread, so Copy writes them at once and the rendered ones follow.
    pub fn unrendered(clip: &ClipSnapshot) -> Self {
        ClipboardFormats {
            private: guarded("DesignCraft's own flavour", || crate::clipboard::encode_private(clip)),
            text: guarded("text", || copied_text(&clip.doc)),
            ..Default::default()
        }
    }
}

/// `make` one flavour; a panic in it leaves that flavour out.
fn guarded<T>(flavour: &str, make: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)).unwrap_or_else(|_| {
        log::warn!("the copied objects' {flavour} failed");
        None
    })
}

/// Plain text of the copied text frames' stories (the clipping's spread 0), `None` when none has
/// text.
pub(super) fn copied_text(clip: &Document) -> Option<String> {
    let mut stories = Vec::new();
    for it in clip.spreads.first().into_iter().flat_map(|sp| sp.items.iter()) {
        it.walk(&mut |i| {
            if let Some(tf) = i.text_frame()
                && !stories.contains(&tf.story)
            {
                stories.push(tf.story);
            }
        });
    }
    let text = stories.iter().filter_map(|id| clip.story(*id)).map(super::plain).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    Some(text).filter(|t| !t.is_empty())
}

/// The visible bounds of the copied items (spread 0's); `None` with nothing copied or no area.
fn copied_bounds(clip: &Document) -> Option<Rect> {
    clip.spreads.first()?.items.iter().map(|it| it.visible_bounds()).reduce(|a, b| a.union(b)).filter(|b| b.width() > 0.0 && b.height() > 0.0)
}

/// The clipping as a one-page document: the page is the copied items' visible bounds, and the
/// items are moved onto it. No parent page, so only the copied items show.
fn cropped(clip: &Document) -> Option<Document> {
    let bounds = copied_bounds(clip)?;
    let first = clip.spreads.first()?;
    let source = first.pages.first()?;
    let page = designcraft_doc::Page {
        x: 0.0,
        width: bounds.width(),
        height: bounds.height(),
        parent: None,
        side: designcraft_doc::PageSide::Single,
        overridden: Vec::new(),
        guides: Vec::new(),
        transition: None,
        view_rotation: 0,
        liquid: Default::default(),
        ..source.clone()
    };
    let to_page = Affine::translate(-bounds.origin().to_vec2());
    let items: Vec<Arc<designcraft_doc::Item>> =
        first.items.iter().map(|it| Arc::new(designcraft_doc::Item { xf: to_page * it.xf, ..(**it).clone() })).collect();
    let spread = designcraft_doc::Spread { pages: vec![page], items: items.into(), parent: None, hidden: false, ..(**first).clone() };
    let mut d = clip.clone();
    d.spreads = vec![Arc::new(spread)];
    // A page destination counts pages of the document the copy came from, and the cropped page is the only page here:
    // the link would go to the cropped page itself. An anchor destination resolves on it, as the anchor's text is on it.
    d.hyperlinks.retain(|h| !matches!(h.dest, designcraft_doc::HyperlinkDest::Page(_)));
    Some(d)
}

/// A one-page PDF of the copied objects, the page cropped to them, written as File › Export PDF
/// writes pages: shapes and text stay vectors.
fn pdf(clip: &Document, cache: &Cache) -> Option<Vec<u8>> {
    let page = cropped(clip)?;
    match crate::cmd::print_pdf(&page, cache, &designcraft_pdf::PdfOptions::default(), None) {
        Ok(r) => Some(r.bytes).filter(|b| !b.is_empty()),
        Err(e) => {
            log::warn!("the copied objects' PDF: {e}");
            None
        }
    }
}

/// Pixels per point of [`png`]'s picture: 300 ppi, lowered only to stay within [`png_size`]'s
/// limits, never cropped.
const PNG_SCALE: f64 = 300.0 / 72.0;

/// The picture's size in pixels for items with `bounds`, and the scale: 300 ppi, scaled down to
/// the renderer's longest side and to the pixels DesignCraft's own Paste takes
/// ([`MAX_PASTED_PIXELS`](crate::cmd::MAX_PASTED_PIXELS)).
fn png_size(bounds: Rect) -> Option<(u32, u32, f64)> {
    let (bw, bh) = (bounds.width().max(1.0), bounds.height().max(1.0));
    // A touch under the budget's square root, so rounding the sides up never crosses it.
    let budget = (crate::cmd::MAX_PASTED_PIXELS as f64 / (bw * bh)).sqrt() * 0.999;
    let scale = PNG_SCALE.min(f64::from(designcraft_render::MAX_SIDE) / bw.max(bh)).min(budget);
    let w = (bounds.width() * scale).round().max(1.0) as u32;
    let h = (bounds.height() * scale).round().max(1.0) as u32;
    (u64::from(w) * u64::from(h) <= crate::cmd::MAX_PASTED_PIXELS).then_some((w, h, scale))
}

/// A PNG picture of the copied objects on a transparent background, cropped to their visible
/// bounds wherever they sit on their spread (on a facing page too).
fn png(clip: &Document, cache: &Cache) -> Option<Vec<u8>> {
    spread_png(clip, cache, copied_bounds(clip)?).map(|(png, ..)| png)
}

/// `bounds` of `doc`'s first spread as a PNG on a transparent background, printing items only, at
/// the copy PNG's resolution and limits ([`png_size`]): the PNG, its size in pixels, and the map
/// from the spread into its pixels.
pub(crate) fn spread_png(doc: &Document, cache: &Cache, bounds: Rect) -> Option<(Vec<u8>, (u32, u32), Affine)> {
    let (w, h, scale) = png_size(bounds)?;
    let view = Affine::scale(scale) * Affine::translate(-bounds.origin().to_vec2());
    // No paper: the page's white would hide where the objects are transparent.
    let opts = designcraft_render::RenderOptions { printing_only: true, background: None, paper: false, ..Default::default() };
    let placed = [designcraft_render::Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }];
    let img = designcraft_render::Renderer::new().render(doc, cache, &placed, (w, h), view, &opts);
    let png = img.to_png_as(designcraft_render::ImageColor::Rgb, Some(scale * 72.0)).ok()?;
    Some((png, (w, h), view))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn copy(s: &mut Session, id: &serde_json::Value) -> CopiedObjects {
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        copied_objects(s).expect("objects were copied")
    }

    fn black_square(s: &mut Session, rect: serde_json::Value) -> serde_json::Value {
        let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        id
    }

    fn png_pixels(png: &[u8]) -> image::RgbaImage {
        image::load_from_memory(png).expect("a valid PNG").to_rgba8()
    }

    #[test]
    fn the_pdf_is_one_page_the_size_of_the_copied_items_with_their_shapes_as_vectors() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = black_square(&mut s, json!([100, 150, 140, 210]));
        let pdf = copy(&mut s, &id).formats(&AtomicBool::default()).pdf.expect("a PDF");
        let doc = hayro_syntax::Pdf::new(pdf).expect("a valid PDF");
        let pages = doc.pages();
        assert_eq!(pages.len(), 1);
        let mb = pages[0].media_box();
        let (w, h) = (mb.x1 - mb.x0, mb.y1 - mb.y0);
        assert!((w - 40.0).abs() < 0.01 && (h - 60.0).abs() < 0.01, "{w} x {h}");
        let content = String::from_utf8_lossy(pages[0].page_stream().expect("page content")).into_owned();
        // The square is a filled path, not a picture.
        assert!(content.contains(" re") || content.contains(" l"), "{content}");
        assert!(content.contains('f'), "{content}");
        assert!(!content.contains(" Do"), "no image is drawn: {content}");
    }

    #[test]
    fn the_pdf_keeps_web_links_but_not_page_links_of_the_document_the_copy_came_from() {
        use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, ItemId};
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let id = black_square(&mut s, json!([100, 150, 140, 210]));
        s.execute("hyperlink.create", &json!({"ids": [id], "url": "https://example.com/a"})).unwrap();
        let item = ItemId(id.as_u64().unwrap());
        s.edit(|d, _| {
            let hid = d.alloc();
            d.hyperlinks.push(Hyperlink {
                id: hid,
                name: "page".into(),
                source: HyperlinkSource::Item { id: item },
                dest: HyperlinkDest::Page(0),
                visible: true,
            });
            Ok(json!({}))
        })
        .unwrap();
        let snap = copy(&mut s, &id);
        let clip = cropped(&snap.snapshot().doc).expect("a cropped page");
        assert_eq!(clip.hyperlinks.len(), 1);
        assert!(matches!(clip.hyperlinks[0].dest, HyperlinkDest::Url(_)));
    }

    #[test]
    fn the_pdf_crops_to_a_text_frame_and_keeps_its_text_as_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 272, 132], "content": "text", "text": "Hello"})).unwrap()["id"].clone();
        let formats = copy(&mut s, &id).formats(&AtomicBool::default());
        assert_eq!(formats.text.as_deref(), Some("Hello"));
        let doc = hayro_syntax::Pdf::new(formats.pdf.expect("a PDF")).expect("a valid PDF");
        let pages = doc.pages();
        let mb = pages[0].media_box();
        let (w, h) = (mb.x1 - mb.x0, mb.y1 - mb.y0);
        assert!((w - 200.0).abs() < 0.01 && (h - 60.0).abs() < 0.01, "{w} x {h}");
        let content = String::from_utf8_lossy(pages[0].page_stream().expect("page content")).into_owned();
        assert!(content.contains("Tj") || content.contains("TJ"), "text is shown as text: {content}");
    }

    #[test]
    fn shapes_alone_have_no_text() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = black_square(&mut s, json!([10, 10, 60, 60]));
        assert_eq!(copy(&mut s, &id).text(), None);
        // A text copy afterwards is no object copy.
        let story = s.execute("frame.create", &json!({"rect": [72, 72, 272, 132], "content": "text", "text": "Hello"})).unwrap()["story"].clone();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 5})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        assert!(copied_objects(&s).is_none());
    }

    #[test]
    fn the_png_is_cropped_to_the_items_at_300_ppi_wherever_they_sit_on_their_spread() {
        let mut s = Session::new();
        assert!(copied_objects(&s).is_none(), "nothing copied yet");
        s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
        // On the right-hand page of a facing spread: outside page 0's own rectangle.
        let w = s.doc().unwrap().doc.settings.page_width;
        let id = s.execute("frame.create", &json!({"spread": 1, "rect": [w + 36.0, 36.0, w + 72.0, 72.0]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        let text = s
            .execute("frame.create", &json!({"spread": 1, "rect": [w + 36.0, 100.0, w + 72.0, 136.0], "content": "text", "text": "."}))
            .unwrap()["id"]
            .clone();
        s.execute("selection.set", &json!({"ids": [id, text]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let png = copied_objects(&s).unwrap().formats(&AtomicBool::default()).png.expect("a PNG");
        let (dpi_x, dpi_y) = designcraft_images::raster_resolution(&png).expect("the copy carries its print resolution");
        assert!((dpi_x - 300.0).abs() < 0.05 && (dpi_y - 300.0).abs() < 0.05, "{dpi_x} × {dpi_y}");
        let img = png_pixels(&png);
        let side = (36.0 * PNG_SCALE).round() as u32;
        assert_eq!((img.width(), img.height()), (side, (100.0 * PNG_SCALE).round() as u32));
        let px = img.get_pixel(side / 2, side / 2);
        assert!(px[3] > 200 && px[0] < 50, "the fill shows: {px:?}");
        // The text frame has no fill: no page paper behind it.
        assert_eq!(img.get_pixel(side - 1, img.height() - 1)[3], 0, "transparent where nothing is drawn");
    }

    #[test]
    fn a_text_copy_of_exactly_one_table_gives_other_apps_the_table_where_it_is_laid_out() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let story = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Before"})).unwrap()["story"].clone();
        s.execute("text.select", &json!({"story": story, "anchor": 6, "focus": 6})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        let sid = StoryId(story.as_u64().unwrap());
        let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        let at = text.find(designcraft_doc::TABLE_ANCHOR).expect("the table's anchor");
        let end = (at + designcraft_doc::TABLE_ANCHOR.len_utf8() + 1).min(text.len());
        s.execute("text.select", &json!({"story": story, "anchor": at, "focus": end})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        assert!(copied_objects(&s).is_none(), "a text copy");
        let formats = copied_table(&s).expect("a copy of one table").formats();
        assert!(formats.text.is_some());
        let bytes = formats.objects.expect("a craft-objects flavour");
        let p = craft_objects::bundle::decode(&bytes, &craft_objects::Limits::DEFAULT).expect("decodes").payload;
        assert_eq!(p.nodes.len(), 1, "the table alone");
        assert!(matches!(p.nodes[0].kind, craft_objects::model::NodeKind::Table(_)));
        let Some(craft_objects::model::Fallback::Image { asset, .. }) = &p.nodes[0].fallback else { panic!("a rendered fallback") };
        let png = p.assets.get(*asset).expect("the fallback's asset");
        assert_eq!(png.mime, "image/png");
        assert!(png_pixels(&png.bytes).pixels().any(|px| px[3] > 0), "the table is drawn");
        // Where the frame lays it out: under the line before it, inside the frame.
        let b = p.bounds.expect("bounds");
        assert!(b.y0 > 72.0 && b.x0 >= 72.0 - 1.0 && b.x0 < 400.0, "{b:?}");
        assert!(p.page.is_some());

        // With the text before it, the selection is no table copy.
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": end})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        assert!(copied_table(&s).is_none());
    }

    #[test]
    fn a_table_selected_with_select_table_copies_and_cuts_as_its_anchor_does() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let story = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Before"})).unwrap()["story"].clone();
        s.execute("text.select", &json!({"story": story, "anchor": 6, "focus": 6})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        let sid = StoryId(story.as_u64().unwrap());
        let tables = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().tables.len();
        s.execute("table.selectTable", &json!({})).unwrap();
        s.execute("edit.copy", &json!({})).expect("Copy is available with the table selected");
        let bytes = copied_table(&s).expect("a copy of the table").formats().objects.expect("a craft-objects flavour");
        let p = craft_objects::bundle::decode(&bytes, &craft_objects::Limits::DEFAULT).expect("decodes").payload;
        assert_eq!(p.nodes.len(), 1, "the table alone");
        assert!(matches!(p.nodes[0].kind, craft_objects::model::NodeKind::Table(_)));

        // Cut takes the table out of the story; Paste puts it back.
        s.execute("table.selectTable", &json!({})).unwrap();
        s.execute("edit.cut", &json!({})).expect("Cut is available with the table selected");
        assert_eq!(tables(&s), 0);
        assert!(copied_table(&s).is_some());
        s.execute("edit.paste", &json!({})).unwrap();
        assert_eq!(tables(&s), 1);
    }

    #[test]
    fn a_huge_selection_scales_down_to_the_pixel_budget_instead_of_failing() {
        let (w, h, scale) = png_size(Rect::new(0.0, 0.0, 6000.0, 6000.0)).expect("a size");
        assert!(scale < PNG_SCALE);
        assert!(u64::from(w) * u64::from(h) <= crate::cmd::MAX_PASTED_PIXELS, "{w} x {h}");
        // A long thin one stays within the renderer's longest side.
        let (w, h, _) = png_size(Rect::new(0.0, 0.0, 100_000.0, 10.0)).expect("a size");
        assert!(w <= designcraft_render::MAX_SIDE && h >= 1, "{w} x {h}");
    }
}
