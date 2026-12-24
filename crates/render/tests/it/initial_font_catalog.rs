use designcraft_compose::Cache;
use designcraft_doc::{BlendSpace, Document, Item, ItemId, ParaFormat, Shape, SpreadRef, build::NewDocument};
use designcraft_fonts::{FALLBACK_FAMILY, FontDb};
use designcraft_geom::{Affine, Rect};
use designcraft_render::{Placed, RenderOptions, Renderer};

#[test]
fn initial_catalog_publication_refreshes_cached_ink_views_and_rgb_text() {
    const CHILD: &str = "DESIGNCRAFT_RENDER_FONT_CATALOG_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "initial_font_catalog::initial_catalog_publication_refreshes_cached_ink_views_and_rgb_text", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let db = FontDb::global();
    let dir = std::env::temp_dir().join(format!("designcraft-render-font-catalog-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Original bundled OFL fixture; only the synthetic name/cmap tables are substituted.
    let bytes = designcraft_fonts::testing::font_with_names(
        &[(1, FALLBACK_FAMILY), (2, "Catalog Only"), (16, FALLBACK_FAMILY), (17, "Catalog Only")],
        &['X'],
    )
    .unwrap();
    let bytes = designcraft_fonts::testing::with_empty_glyph(bytes, 'X').unwrap();
    let file = dir.join("Later.ttf");
    std::fs::write(&file, bytes).unwrap();
    let placed = [Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }];
    let opts = RenderOptions { blend_space_view: true, ..Default::default() };
    let mut views = db
        .during_initial_catalog(vec![dir.clone()], || {
            [BlendSpace::Rgb, BlendSpace::Cmyk]
                .into_iter()
                .map(|space| {
                    let mut doc = Document::new(&NewDocument { width: 160.0, height: 120.0, facing_pages: false, ..Default::default() });
                    doc.settings.blend_space = space;
                    let layer = doc.default_layer();
                    let (_, sid) =
                        doc.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 150.0, 60.0), layer, "XXX", ParaFormat::default()).unwrap();
                    doc.story_mut(sid).unwrap().format_chars(0..3, |f| {
                        f.over.font_family = Some(FALLBACK_FAMILY.into());
                        f.over.font_style = Some("Catalog Only".into());
                    });
                    let mut item = Item::new(
                        ItemId(doc.alloc()),
                        layer,
                        Shape::Rectangle,
                        designcraft_geom::shapes::rectangle(Rect::new(20.0, 70.0, 100.0, 100.0)),
                    );
                    item.fill = designcraft_doc::Fill::swatch("C=100 M=0 Y=0 K=0");
                    item.blend = designcraft_color::BlendMode::Multiply;
                    doc.insert_item(SpreadRef::Doc(0), item, None).unwrap();
                    let cache = Cache::new();
                    let mut renderer = Renderer::new();
                    renderer.threads = 0;
                    let before = renderer.render(&doc, &cache, &placed, (160, 120), Affine::IDENTITY, &opts);
                    assert!(cache.composed_for(&doc, sid).is_some());
                    cache.clear();
                    assert_eq!(renderer.render(&doc, &cache, &placed, (160, 120), Affine::IDENTITY, &opts).pixels, before.pixels);
                    assert_eq!(
                        cache.composed_for(&doc, sid).is_none(),
                        space == BlendSpace::Cmyk,
                        "the CMYK fixture must actually reuse its ink viewport"
                    );
                    (doc, sid, cache, renderer, before.pixels)
                })
                .collect::<Vec<_>>()
        })
        .expect("the subprocess must own initial catalog publication");
    for (doc, sid, cache, renderer, before) in &mut views {
        let after = renderer.render(doc, cache, &placed, (160, 120), Affine::IDENTITY, &opts);
        let composed = cache.composed_for(doc, *sid).expect("a ready catalog must invalidate an old cached ink viewport too");
        let glyphs: Vec<_> = composed.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).collect();
        assert!(!glyphs.is_empty());
        assert!(glyphs.iter().all(|g| g.face.style == "Catalog Only"));
        assert_ne!(after.pixels.as_slice(), before.as_slice(), "the exact face has blank X outlines with the same metrics");
        cache.clear();
        assert_eq!(renderer.render(doc, cache, &placed, (160, 120), Affine::IDENTITY, &opts).pixels, after.pixels);
        assert_eq!(cache.composed_for(doc, *sid).is_none(), doc.settings.blend_space == BlendSpace::Cmyk, "unchanged ready ink views remain cached");
    }
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
