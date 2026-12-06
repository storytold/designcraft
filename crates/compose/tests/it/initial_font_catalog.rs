use std::sync::{Arc, mpsc};
use std::time::Duration;

use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, SpreadRef};
use designcraft_fonts::{FALLBACK_FAMILY, FontDb, FontSource};
use designcraft_geom::Rect;

/// This integration binary owns a fresh global database; other font tests cannot complete
/// its initial scan first. All font bytes are synthesized from the bundled OFL test font.
#[test]
fn cached_composition_retries_the_style_after_initial_catalog_publication() {
    let db = FontDb::global();
    let dir = std::env::temp_dir().join(format!("designcraft-initial-compose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = designcraft_fonts::testing::font_with_names(
        &[(1, FALLBACK_FAMILY), (2, "Catalog Only"), (16, FALLBACK_FAMILY), (17, "Catalog Only")],
        &['X'],
    )
    .unwrap();
    let bytes = designcraft_fonts::testing::with_empty_glyph(bytes, 'X').unwrap();
    std::fs::write(dir.join("Later.ttf"), &bytes).unwrap();
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 700.0), layer, "XXX", ParaFormat::default()).unwrap();
    doc.story_mut(sid).unwrap().format_chars(0..3, |f| {
        f.over.font_family = Some(FALLBACK_FAMILY.into());
        f.over.font_style = Some("Catalog Only".into());
    });
    let doc = Arc::new(doc);
    let base = Arc::new(Cache::new());
    let reader = Cache::over(base.clone());
    let (before, xrefs, running) = db
        .during_initial_catalog(vec![dir.clone()], || {
            let (tx, rx) = mpsc::channel();
            let (worker_doc, cache) = (doc.clone(), base.clone());
            let worker = std::thread::spawn(move || tx.send(cache.get(&worker_doc, sid, None)).unwrap());
            // A timeout detects waiting on scan completion, rather than measuring speed.
            let before = rx.recv_timeout(Duration::from_secs(5)).expect("composition must not wait for the initial font scan");
            worker.join().unwrap();
            let glyphs: Vec<_> = before.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).collect();
            assert!(!glyphs.is_empty());
            assert!(glyphs.iter().all(|g| g.face.get().style != "Catalog Only"));
            assert!(Arc::ptr_eq(&before, &base.get(&doc, sid, None)), "unchanged input is cached while the scan is held");
            assert!(Arc::ptr_eq(&before, &reader.get(&doc, sid, None)), "the reader uses the initial fallback too");
            (before, base.xref_index(&doc), base.running_index(&doc))
        })
        .expect("this binary must start with an uninitialized catalog");
    assert!(db.system_fonts_cataloged());
    assert!(base.composed_for(&doc, sid).is_none(), "an old fallback must no longer count as the document's current composition");
    for cache in [&reader, &*base] {
        assert!(!Arc::ptr_eq(&xrefs, &cache.xref_index(&doc)), "cross-reference pages must follow recomposed text");
        assert!(!Arc::ptr_eq(&running, &cache.running_index(&doc)), "running headers must follow recomposed text");
        let after = cache.get(&doc, sid, None);
        assert!(!Arc::ptr_eq(&before, &after), "scan completion must invalidate fallback compositions, including base-cache entries");
        let glyphs: Vec<_> = after.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).collect();
        assert!(!glyphs.is_empty());
        for glyph in glyphs {
            assert_eq!(glyph.face.get().style, "Catalog Only");
            assert_eq!(glyph.face.get().data(), bytes);
            assert!(matches!(glyph.face.get().source, FontSource::Installed(_)));
        }
        assert_eq!(before.styles, after.styles, "this upgrade changes the face, not the run style");
        for (a, b) in before.frames.iter().flat_map(|f| &f.lines).zip(after.frames.iter().flat_map(|f| &f.lines)) {
            assert_eq!((a.range.clone(), a.baseline, a.x0, a.end_x), (b.range.clone(), b.baseline, b.x0, b.end_x));
            for (g, h) in a.glyphs.iter().zip(&b.glyphs) {
                assert_eq!((g.gid, g.style, g.x, g.y, g.adv), (h.gid, h.style, h.x, h.y, h.adv));
                assert_ne!(g.face, h.face, "the fixture must exercise distinct stable face identities");
            }
        }
        assert_eq!(Cache::changed_frames(&before, &after), doc.story(sid).unwrap().frames, "face-only changes still need repainting");
        assert!(Cache::changed_frames(&after, &after).is_empty(), "an unchanged face does not damage the frame");
        assert!(Arc::ptr_eq(&after, &cache.get(&doc, sid, None)), "the completed-catalog composition remains cached");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
