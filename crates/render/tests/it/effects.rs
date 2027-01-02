//! Golden images for the soft object effects (drop shadow, outer glow, inner shadow, feather),
//! plus property checks and a multithreaded == single-threaded check.
//!
//! Goldens live in `tests/golden/*.png` and are compared with a tolerance (antialiasing and blur
//! rounding may differ by a few levels between SIMD levels). Regenerate them after an intended
//! change with `DESIGNCRAFT_BLESS=1 cargo test -p designcraft-render --test it effects::`.

use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, Fill, Item, ItemId, ParaFormat, Shape, SpreadRef};
use designcraft_geom::{Affine, Rect, Vec2, shapes};
use designcraft_render::{Placed, RenderOptions, Rendered, Renderer};

const SIZE: u32 = 160;

fn doc() -> Document {
    Document::new(&NewDocument { width: 160.0, height: 160.0, facing_pages: false, ..Default::default() })
}

fn rect_item(d: &mut Document, r: Rect, swatch: &str) -> ItemId {
    let id = ItemId(d.alloc());
    let lid = d.default_layer();
    let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(r));
    it.fill = Fill::swatch(swatch);
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    id
}

fn render_with(d: &Document, threads: u16) -> Rendered {
    let mut r = Renderer::new();
    r.threads = threads;
    let opts = RenderOptions { background: Some([255, 255, 255, 255]), ..Default::default() };
    r.render(d, &Cache::new(), &[Placed { spread: SpreadRef::Doc(0), xf: Affine::translate(Vec2::ZERO) }], (SIZE, SIZE), Affine::IDENTITY, &opts)
}

fn render(d: &Document) -> Rendered {
    render_with(d, 0)
}

fn lum(p: [u8; 4]) -> u32 {
    p[0] as u32 + p[1] as u32 + p[2] as u32
}

const WHITE: u32 = 765;

/// Tolerant comparison with `tests/golden/{name}.png` (written when missing or when blessing).
fn golden(name: &str, img: &Rendered) {
    let path = format!("{}/tests/golden/{name}.png", env!("CARGO_MANIFEST_DIR"));
    let bless = std::env::var_os("DESIGNCRAFT_BLESS").is_some();
    let Ok(bytes) = std::fs::read(&path).map_err(|_| ()).and_then(|b| if bless { Err(()) } else { Ok(b) }) else {
        std::fs::create_dir_all(format!("{}/tests/golden", env!("CARGO_MANIFEST_DIR"))).unwrap();
        std::fs::write(&path, img.to_png()).unwrap();
        eprintln!("wrote golden {path}");
        return;
    };
    let want = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!((want.width(), want.height()), (img.width, img.height), "{name}: size");
    let got = img.to_straight();
    let (mut bad, mut sum, mut worst) = (0usize, 0u64, 0u8);
    for (a, b) in got.as_chunks::<4>().0.iter().zip(want.as_raw().as_chunks::<4>().0) {
        let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        sum += d as u64;
        worst = worst.max(d);
        if d > 8 {
            bad += 1;
        }
    }
    let n = (img.width * img.height) as usize;
    let mean = sum as f64 / n as f64;
    if bad * 200 > n || mean > 1.0 {
        let out = std::env::temp_dir().join(format!("designcraft-golden-{name}.png"));
        let _ = std::fs::write(&out, img.to_png());
        panic!("{name}: {bad} pixels differ by > 8 (worst {worst}, mean {mean:.2}); got {}", out.display());
    }
}

fn shadow_doc(spread: f64) -> Document {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(30.0, 30.0, 100.0, 100.0), "C=100 M=0 Y=0 K=0");
    let ds = &mut d.item_mut(id).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.distance = 12.0;
    ds.angle = 135.0;
    ds.size = 10.0;
    ds.spread = spread;
    ds.opacity = 0.8;
    d
}

#[test]
fn drop_shadow_is_soft_offset_and_under_the_object() {
    let img = render(&shadow_doc(0.0));
    golden("drop-shadow", &img);
    // The object is unchanged on top.
    let c = img.pixel(60, 60);
    assert!(c[0] < 60 && c[2] > 200, "object on top: {c:?}");
    // Below-right is shadowed, above-left is not.
    assert!(lum(img.pixel(104, 70)) < 500, "shadow below-right: {:?}", img.pixel(104, 70));
    assert_eq!(lum(img.pixel(22, 22)), WHITE);
    // Soft: the shadow fades out gradually past its hard edge (100 + 8.5 offset).
    let row: Vec<u32> = (104..130).map(|x| lum(img.pixel(x, 80))).collect();
    let mid = row.iter().filter(|&&v| v > 60 && v < 700).count();
    assert!(mid >= 6, "gradual falloff: {row:?}");
    assert!(row.windows(2).all(|w| w[1] + 2 >= w[0]), "monotonic: {row:?}");
}

#[test]
fn drop_shadow_spread_hardens_and_grows() {
    let soft = render(&shadow_doc(0.0));
    let hard = render(&shadow_doc(100.0));
    golden("drop-shadow-spread", &hard);
    // Full spread: no blur, the silhouette grows by `size` → solid well past the offset edge.
    let x = 100 + 8 + 6;
    assert!(lum(hard.pixel(x, 80)) < lum(soft.pixel(x, 80)), "spread grows the shadow");
    assert_eq!(lum(hard.pixel(126, 80)), WHITE, "hard edge");
}

#[test]
fn drop_shadow_of_text_follows_the_glyphs() {
    let mut d = doc();
    let lid = d.default_layer();
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 150.0, 150.0), lid, "Shadow", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..6, |f| f.over.size = Some(40.0));
    let ds = &mut d.item_mut(fid).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.angle = 135.0;
    ds.distance = 4.0;
    ds.size = 3.0;
    let img = render(&d);
    golden("drop-shadow-text", &img);
    // No frame-shaped shadow: the bottom-right of the (unfilled) frame is clear.
    assert_eq!(lum(img.pixel(140, 140)), WHITE);
}

#[test]
fn outer_glow_surrounds_the_object() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(50.0, 50.0, 110.0, 110.0), "[Black]");
    let g = &mut d.item_mut(id).unwrap().effects.outer_glow;
    g.on = true;
    g.size = 12.0;
    g.color = "C=0 M=100 Y=0 K=0".into();
    g.opacity = 1.0;
    // Normal, so the glow shows on the white page (screened, magenta on white is white).
    g.mode = designcraft_color::BlendMode::Normal;
    let img = render(&d);
    golden("outer-glow", &img);
    for (x, y) in [(46, 80), (114, 80), (80, 46), (80, 114)] {
        let p = img.pixel(x, y);
        assert!(p[1] < 200 && p[0] > p[1] + 40, "magenta glow at {x},{y}: {p:?}");
    }
    assert_eq!(lum(img.pixel(10, 10)), WHITE);
}

/// An effect's blend mode works on what's behind it: a glow screened onto a dark backdrop
/// lightens it in the glow's colour, where Normal paints the glow's colour over it.
#[test]
fn outer_glow_blends_with_its_mode() {
    let glow = |mode| {
        let mut d = doc();
        rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "C=100 M=90 Y=10 K=0");
        let id = rect_item(&mut d, Rect::new(50.0, 50.0, 110.0, 110.0), "[Black]");
        let g = &mut d.item_mut(id).unwrap().effects.outer_glow;
        g.on = true;
        g.size = 12.0;
        g.color = "C=0 M=0 Y=100 K=0".into();
        g.opacity = 1.0;
        g.mode = mode;
        render(&d)
    };
    let screen = glow(designcraft_color::BlendMode::Screen);
    let normal = glow(designcraft_color::BlendMode::Normal);
    let backdrop = screen.pixel(10, 10);
    let (s, n) = (screen.pixel(46, 80), normal.pixel(46, 80));
    // Screen only lightens: every channel at least the backdrop's, and the navy shows through
    // (blue stays high), where Normal paints yellow (blue drops).
    assert!(s.iter().zip(backdrop).take(3).all(|(a, b)| *a + 2 >= b), "screen lightens: {s:?} over {backdrop:?}");
    assert!(s[2] > n[2] + 25, "screen keeps the backdrop's blue: {s:?} vs normal {n:?}");
}

/// A screened glow over blank paper shows in its colour: it blends with the objects below, and
/// the paper is not one of them.
#[test]
fn screened_outer_glow_shows_on_blank_paper() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(50.0, 50.0, 110.0, 110.0), "[Black]");
    let g = &mut d.item_mut(id).unwrap().effects.outer_glow;
    g.on = true;
    g.size = 12.0;
    g.color = "C=0 M=0 Y=100 K=0".into();
    g.opacity = 1.0;
    g.mode = designcraft_color::BlendMode::Screen;
    let img = render(&d);
    let p = img.pixel(46, 80);
    assert!(p[2] < 200 && p[0] > p[2] + 40, "yellow glow beside the item: {p:?}");
}

#[test]
fn inner_shadow_darkens_inside_the_lit_edge() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(30.0, 30.0, 130.0, 130.0), "C=0 M=0 Y=100 K=0");
    let s = &mut d.item_mut(id).unwrap().effects.inner_shadow;
    s.on = true;
    s.angle = 135.0;
    s.distance = 8.0;
    s.size = 8.0;
    s.opacity = 1.0;
    let img = render(&d);
    golden("inner-shadow", &img);
    // Light from the top-left: the shadow sits inside the top-left edges.
    assert!(lum(img.pixel(33, 80)) + 100 < lum(img.pixel(126, 80)), "{:?} vs {:?}", img.pixel(33, 80), img.pixel(126, 80));
    assert!(lum(img.pixel(80, 33)) + 100 < lum(img.pixel(80, 126)));
    // Nothing outside the shape.
    assert_eq!(lum(img.pixel(26, 80)), WHITE);
}

#[test]
fn feather_fades_the_edge_inward() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(30.0, 30.0, 130.0, 130.0), "[Black]");
    d.item_mut(id).unwrap().effects.feather = 16.0;
    let img = render(&d);
    golden("feather", &img);
    d.item_mut(id).unwrap().effects.feather = 0.0;
    let solid = lum(render(&d).pixel(80, 80));
    let edge = lum(img.pixel(30, 80));
    let mid = lum(img.pixel(38, 80));
    let inside = lum(img.pixel(80, 80));
    assert!(edge > 600, "nearly transparent at the path: {edge}");
    assert!(mid > solid + 60 && mid < 650, "half way: {mid}");
    assert!(inside <= solid + 6, "solid inside: {inside} vs {solid}");
    assert_eq!(lum(img.pixel(27, 80)), WHITE, "nothing outside");
}

#[test]
fn shadow_of_an_object_outside_the_view_still_reaches_it() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(-60.0, 40.0, -2.0, 120.0), "[Paper]");
    let ds = &mut d.item_mut(id).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.angle = 180.0;
    ds.distance = 20.0;
    ds.size = 2.0;
    ds.opacity = 1.0;
    let img = render(&d);
    assert!(lum(img.pixel(8, 80)) < 200, "{:?}", img.pixel(8, 80));
}

/// Points 70..90 of the page at 8 px a point (400% on a 2x screen), where a wide blur is drawn
/// offscreen at a lower resolution.
fn render_zoomed(d: &Document) -> Rendered {
    let mut r = Renderer::new();
    let opts = RenderOptions { background: Some([255, 255, 255, 255]), ..Default::default() };
    let view = Affine::scale(8.0) * Affine::translate(Vec2::new(-70.0, -70.0));
    r.render(d, &Cache::new(), &[Placed { spread: SpreadRef::Doc(0), xf: Affine::translate(Vec2::ZERO) }], (SIZE, SIZE), view, &opts)
}

#[test]
fn a_wide_feather_keeps_the_object_sharp_at_high_zoom() {
    let mut d = doc();
    // A huge yellow frame holding a small black square (pt 78..82, px 64..96 when zoomed).
    let id = rect_item(&mut d, Rect::new(-5000.0, -5000.0, 5160.0, 5160.0), "C=0 M=0 Y=100 K=0");
    let kid = Item {
        fill: Fill::swatch("[Black]"),
        ..Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(78.0, 78.0, 82.0, 82.0)))
    };
    d.item_mut(id).unwrap().content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(kid)] };
    let plain = render_zoomed(&d);
    // 3σ of a 1,000 pt feather is 6,000 px here, so its mask is drawn at about 1/6 resolution.
    d.item_mut(id).unwrap().effects.feather = 1000.0;
    let img = render_zoomed(&d);
    let worst = plain.pixels.iter().zip(&img.pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst <= 4, "the inside of a feathered object matches the object: max channel difference {worst}");
}

#[test]
fn a_wide_inner_effect_stays_inside_the_shape_at_high_zoom() {
    let mut d = doc();
    // A black backdrop shows a screened glow; white paper shows a shadow.
    let backdrop = rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "[Black]");
    // The shape's right edge is at pt 80, px 80 when zoomed.
    let id = rect_item(&mut d, Rect::new(-2000.0, -2000.0, 80.0, 2160.0), "C=100 M=0 Y=0 K=0");
    for glow in [false, true] {
        d.item_mut(backdrop).unwrap().fill = Fill::swatch(if glow { "[Black]" } else { "[None]" });
        let plain = render_zoomed(&d);
        let e = &mut d.item_mut(id).unwrap().effects;
        // 3σ is 24,000 px, so the effect is drawn at about 1/23 resolution.
        if glow {
            e.inner_glow.on = true;
            e.inner_glow.size = 2000.0;
            e.inner_glow.opacity = 1.0;
        } else {
            e.inner_shadow.on = true;
            e.inner_shadow.color = "[Black]".into();
            e.inner_shadow.distance = 0.0;
            e.inner_shadow.size = 2000.0;
            e.inner_shadow.opacity = 1.0;
        }
        let img = render_zoomed(&d);
        assert_ne!(lum(img.pixel(78, 80)), lum(plain.pixel(78, 80)), "glow {glow}: the effect shows inside the edge");
        for x in 81..110 {
            assert_eq!(lum(img.pixel(x, 80)), lum(plain.pixel(x, 80)), "glow {glow}: nothing outside the edge at x {x}");
        }
        let e = &mut d.item_mut(id).unwrap().effects;
        e.inner_glow.on = false;
        e.inner_shadow.on = false;
    }
}

/// Multithreaded contexts draw effects offscreen; the result must match single-threaded.
#[test]
fn multithreaded_effects_match_single_threaded() {
    let mut docs = vec![shadow_doc(0.0), shadow_doc(40.0)];
    let mut d = doc();
    rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "C=0 M=30 Y=60 K=0");
    let id = rect_item(&mut d, Rect::new(30.0, 30.0, 130.0, 130.0), "C=100 M=0 Y=0 K=0");
    {
        let it = d.item_mut(id).unwrap();
        it.effects.feather = 10.0;
        it.effects.inner_shadow.on = true;
        it.effects.outer_glow.on = true;
        it.effects.drop_shadow.on = true;
        it.opacity = 0.8;
    }
    docs.push(d);
    for (i, d) in docs.iter().enumerate() {
        let a = render_with(d, 0);
        let b = render_with(d, 3);
        let worst = a.pixels.iter().zip(&b.pixels).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        assert!(worst <= 4, "case {i}: max channel difference {worst}");
    }
}

/// A frame (30..130) holding a pasted-in black square that overhangs it (Edit › Paste Into).
fn pasted_into(d: &mut Document) -> ItemId {
    let id = rect_item(d, Rect::new(30.0, 30.0, 130.0, 130.0), "[None]");
    let kid = Item {
        fill: Fill::swatch("[Black]"),
        ..Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 160.0, 160.0)))
    };
    d.item_mut(id).unwrap().content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(kid)] };
    assert!(d.item(id).unwrap().has_nested_items());
    id
}

#[test]
fn effects_apply_to_a_frame_with_pasted_in_items() {
    let mut d = doc();
    let id = pasted_into(&mut d);
    let plain = render(&d);
    let black = lum(plain.pixel(80, 80));
    assert!(black < 200 && lum(plain.pixel(31, 80)) <= black + 6, "the content fills the frame: {:?} {:?}", plain.pixel(31, 80), plain.pixel(80, 80));
    assert_eq!(lum(plain.pixel(27, 80)), WHITE, "clipped by the frame");
    // Basic Feather fades the frame's edge, content and all.
    d.item_mut(id).unwrap().effects.feather = 16.0;
    let img = render(&d);
    assert!(lum(img.pixel(30, 80)) > 600, "nearly transparent at the path: {:?}", img.pixel(30, 80));
    assert!(lum(img.pixel(80, 80)) <= black + 6, "solid inside");
    assert_eq!(lum(img.pixel(27, 80)), WHITE, "still clipped");
    // Inner Glow: white screened in from the edges.
    d.item_mut(id).unwrap().effects.feather = 0.0;
    let g = &mut d.item_mut(id).unwrap().effects.inner_glow;
    g.on = true;
    g.size = 12.0;
    g.opacity = 1.0;
    let img = render(&d);
    assert!(lum(img.pixel(32, 80)) > black + 150, "lit at the edge: {:?}", img.pixel(32, 80));
    assert!(lum(img.pixel(80, 80)) <= black + 6, "dark in the middle");
    // Drop shadow: cast by the content's silhouette, outside the frame.
    d.item_mut(id).unwrap().effects.inner_glow.on = false;
    let ds = &mut d.item_mut(id).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.angle = 180.0;
    ds.global_light = false;
    ds.distance = 12.0;
    ds.size = 0.0;
    ds.opacity = 1.0;
    let img = render(&d);
    assert!(lum(img.pixel(136, 80)) < 300, "the shadow to the right: {:?}", img.pixel(136, 80));
}

#[test]
fn inner_glow_mode_and_technique() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(30.0, 30.0, 130.0, 130.0), "[Paper]");
    let g = &mut d.item_mut(id).unwrap().effects.inner_glow;
    g.on = true;
    g.color = "[Black]".into();
    g.opacity = 1.0;
    g.size = 20.0;
    // Screen (the default) can't darken white paper; Multiply can.
    let screen = render(&d);
    assert!(lum(screen.pixel(32, 80)) > 740, "{:?}", screen.pixel(32, 80));
    d.item_mut(id).unwrap().effects.inner_glow.mode = designcraft_color::BlendMode::Multiply;
    let soft = render(&d);
    assert!(lum(soft.pixel(32, 80)) + 150 < lum(screen.pixel(32, 80)), "a dark edge: {:?}", soft.pixel(32, 80));
    // Precise keeps the glow nearer the edge than Softer.
    d.item_mut(id).unwrap().effects.inner_glow.technique = designcraft_doc::GlowTechnique::Precise;
    let precise = render(&d);
    assert!(lum(precise.pixel(42, 80)) > lum(soft.pixel(42, 80)) + 30, "{:?} vs {:?}", precise.pixel(42, 80), soft.pixel(42, 80));
}

#[test]
fn feather_choke_and_corners() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(30.0, 30.0, 130.0, 130.0), "[Black]");
    d.item_mut(id).unwrap().effects.feather = 16.0;
    let diffused = render(&d);
    golden("feather", &diffused);
    // Choke: half the width stays opaque, so the fade is shorter.
    d.item_mut(id).unwrap().effects.feather_options.choke = 50.0;
    let choked = render(&d);
    assert!(lum(choked.pixel(38, 80)) + 60 < lum(diffused.pixel(38, 80)), "{:?} vs {:?}", choked.pixel(38, 80), diffused.pixel(38, 80));
    assert!(lum(choked.pixel(30, 80)) > 500, "still transparent at the path");
    // Sharp corners keep more of the corner than Rounded ones (past the fade, near the corner).
    d.item_mut(id).unwrap().effects.feather_options = designcraft_doc::FeatherOptions { choke: 0.0, corners: designcraft_doc::FeatherCorners::Sharp };
    let sharp = render(&d);
    d.item_mut(id).unwrap().effects.feather_options.corners = designcraft_doc::FeatherCorners::Rounded;
    let rounded = render(&d);
    assert!(lum(sharp.pixel(41, 41)) + 20 < lum(rounded.pixel(41, 41)), "{:?} vs {:?}", sharp.pixel(41, 41), rounded.pixel(41, 41));
}

/// A 160 × 160 pt frame without fill at (0, 0) holding a 16 × 16 px image, 10 pt a pixel, that
/// is transparent apart from a black square in its middle (pt 60..100).
fn transparent_image_frame(d: &mut Document) -> ItemId {
    use image::ImageEncoder;
    let px: Vec<u8> =
        (0..16 * 16).flat_map(|i| if (6..10).contains(&(i % 16)) && (6..10).contains(&(i / 16)) { [0, 0, 0, 255] } else { [0, 0, 0, 0] }).collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(std::io::Cursor::new(&mut png)).write_image(&px, 16, 16, image::ExtendedColorType::Rgba8).unwrap();
    let aid = designcraft_doc::AssetId(d.alloc());
    d.assets.insert(
        aid,
        std::sync::Arc::new(designcraft_doc::Asset {
            page: 0,
            id: aid,
            name: "a".into(),
            mime: "image/png".into(),
            link: None,
            data: designcraft_doc::AssetData::embedded(png),
            pixels: Some((16, 16)),
            ..Default::default()
        }),
    );
    let id = rect_item(d, Rect::new(0.0, 0.0, 160.0, 160.0), "[None]");
    d.item_mut(id).unwrap().content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: aid,
        size: (160.0, 160.0),
        xf: Affine::IDENTITY,
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Fill::none(),
        color: None,
    });
    id
}

/// Spread grows the shadow of what an image paints, not of its frame: the transparent rest of
/// the image casts nothing, in single- and multithreaded rendering alike.
#[test]
fn spread_grows_what_an_image_paints_not_its_frame() {
    let mut d = doc();
    let id = transparent_image_frame(&mut d);
    let ds = &mut d.item_mut(id).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    ds.distance = 0.0;
    ds.size = 20.0;
    ds.spread = 100.0;
    ds.opacity = 1.0;
    for threads in [0, 3] {
        let img = render_with(&d, threads);
        assert!(lum(img.pixel(110, 80)) < 100, "{threads} threads: the square's shadow grows past it: {:?}", img.pixel(110, 80));
        for (x, y) in [(5, 80), (150, 80), (80, 5), (80, 155), (5, 5)] {
            assert_eq!(lum(img.pixel(x, y)), WHITE, "{threads} threads: no shadow along the frame at ({x}, {y})");
        }
    }
}

/// A group's drop shadow and outer glow are cast by its objects together, offset as set.
#[test]
fn a_groups_drop_shadow_is_cast_by_its_objects() {
    let mut d = doc();
    let lid = d.default_layer();
    let kid = |d: &mut Document, r: Rect| {
        std::sync::Arc::new(Item {
            fill: Fill::swatch("C=100 M=0 Y=0 K=0"),
            ..Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(r))
        })
    };
    let items = vec![kid(&mut d, Rect::new(20.0, 20.0, 60.0, 60.0)), kid(&mut d, Rect::new(90.0, 20.0, 130.0, 60.0))];
    let gid = ItemId(d.alloc());
    let mut g = Item::new(gid, lid, Shape::Group, shapes::rectangle(Rect::new(20.0, 20.0, 130.0, 60.0)));
    g.content = designcraft_doc::Content::Group { items };
    d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
    let plain = render(&d);
    let ds = &mut d.item_mut(gid).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    // Straight down by 40 pt, hard.
    ds.angle = 90.0;
    ds.distance = 40.0;
    ds.size = 0.0;
    ds.opacity = 1.0;
    for threads in [0, 3] {
        let img = render_with(&d, threads);
        assert_eq!(lum(plain.pixel(40, 80)), WHITE);
        assert!(lum(img.pixel(40, 80)) < 120, "{threads} threads: under the first object: {:?}", img.pixel(40, 80));
        assert!(lum(img.pixel(110, 80)) < 120, "{threads} threads: under the second object: {:?}", img.pixel(110, 80));
        assert_eq!(lum(img.pixel(75, 80)), WHITE, "{threads} threads: not between them");
        assert_eq!(img.pixel(40, 40), plain.pixel(40, 40), "{threads} threads: the objects stay on top");
    }
    let e = &mut d.item_mut(gid).unwrap().effects;
    e.drop_shadow.on = false;
    e.outer_glow = designcraft_doc::OuterGlow { on: true, color: "[Black]".into(), opacity: 1.0, size: 10.0, spread: 100.0, ..Default::default() };
    let img = render(&d);
    assert!(lum(img.pixel(65, 40)) < 120, "the glow surrounds the objects: {:?}", img.pixel(65, 40));
    assert_eq!(lum(img.pixel(75, 40)), WHITE, "and stops {} pt from them", 10);
}

/// A knockout group's shadow is cast by what the group paints: an object that knocks out the one
/// behind it takes that one's shadow away too.
#[test]
fn a_knockout_groups_shadow_follows_what_it_paints() {
    let mut d = doc();
    let lid = d.default_layer();
    let r = Rect::new(20.0, 20.0, 60.0, 60.0);
    let kid = |d: &mut Document, opacity: f32| {
        std::sync::Arc::new(Item {
            fill: Fill::swatch("C=100 M=0 Y=0 K=0"),
            opacity,
            ..Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(r))
        })
    };
    let items = vec![kid(&mut d, 1.0), kid(&mut d, 0.0)];
    let gid = ItemId(d.alloc());
    let mut g = Item::new(gid, lid, Shape::Group, shapes::rectangle(r));
    g.content = designcraft_doc::Content::Group { items };
    d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
    let ds = &mut d.item_mut(gid).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    ds.angle = 90.0;
    ds.distance = 40.0;
    // A size above 0 with a Spread above 0 is a growth, which takes the grown silhouette.
    ds.size = 4.0;
    ds.opacity = 1.0;
    let img = render(&d);
    assert!(lum(img.pixel(40, 80)) < 120, "a plain group casts its first object's shadow: {:?}", img.pixel(40, 80));
    d.item_mut(gid).unwrap().knockout = true;
    for spread in [0.0, 50.0] {
        d.item_mut(gid).unwrap().effects.drop_shadow.spread = spread;
        for threads in [0, 3] {
            let img = render_with(&d, threads);
            assert_eq!(lum(img.pixel(40, 40)), WHITE, "the group paints nothing");
            assert_eq!(lum(img.pixel(40, 80)), WHITE, "spread {spread}, {threads} threads: and casts no shadow: {:?}", img.pixel(40, 80));
        }
    }
}

/// Knockout acts between a group's objects only: an object knocking out what is behind it leaves
/// the group's own shadow there.
#[test]
fn a_knockout_groups_objects_leave_its_shadow_alone() {
    let mut d = doc();
    let lid = d.default_layer();
    let kid = |d: &mut Document, r: Rect, opacity: f32| {
        std::sync::Arc::new(Item {
            fill: Fill::swatch("C=100 M=0 Y=0 K=0"),
            opacity,
            ..Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(r))
        })
    };
    // The opaque object's shadow falls 40 pt down, on 20..60 × 60..100; the transparent one covers
    // its right half from 70 down.
    let items = vec![kid(&mut d, Rect::new(20.0, 20.0, 60.0, 60.0), 1.0), kid(&mut d, Rect::new(40.0, 70.0, 80.0, 110.0), 0.0)];
    let gid = ItemId(d.alloc());
    let mut g = Item::new(gid, lid, Shape::Group, shapes::rectangle(Rect::new(20.0, 20.0, 80.0, 110.0)));
    g.content = designcraft_doc::Content::Group { items };
    g.knockout = true;
    d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
    for (size, spread) in [(0.0, 0.0), (4.0, 100.0)] {
        let ds = &mut d.item_mut(gid).unwrap().effects.drop_shadow;
        ds.on = true;
        ds.color = "[Black]".into();
        ds.angle = 90.0;
        ds.distance = 40.0;
        ds.size = size;
        ds.spread = spread;
        ds.opacity = 1.0;
        for threads in [0, 3] {
            let img = render_with(&d, threads);
            let at = |x, y| lum(img.pixel(x, y));
            assert!(at(30, 80) < 120, "size {size}, {threads} threads: the shadow beside the transparent object: {:?}", img.pixel(30, 80));
            assert!(at(50, 80) < 120, "size {size}, {threads} threads: the shadow under the transparent object stays: {:?}", img.pixel(50, 80));
            assert_eq!(at(75, 105), WHITE, "size {size}, {threads} threads: the transparent object paints nothing");
            assert_ne!(at(40, 40), WHITE, "the opaque object is drawn");
        }
    }
}

/// With Spread, the shadow keeps the ink a text frame's glyphs paint outside the frame: here
/// descenders below a frame whose first baseline sits on its bottom edge.
#[test]
fn spread_keeps_the_shadow_of_glyphs_overhanging_their_frame() {
    let text = |shadow: bool| {
        let mut d = doc();
        let lid = d.default_layer();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 20.0, 140.0, 40.0), lid, "gyp", ParaFormat::default()).unwrap();
        let it = d.item_mut(fid).unwrap();
        let tf = it.text_frame_mut().unwrap();
        tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        tf.options.first_baseline_min = 20.0;
        if shadow {
            let ds = &mut it.effects.drop_shadow;
            ds.on = true;
            ds.color = "[Black]".into();
            ds.distance = 0.0;
            ds.size = 6.0;
            ds.spread = 100.0;
            ds.opacity = 1.0;
        }
        d.story_mut(sid).unwrap().format_chars(0..3, |f| {
            f.over.font_family = Some("Source Serif 4".into());
            f.over.size = Some(40.0);
        });
        d
    };
    let ink = |img: &Rendered, y: u32| (0..SIZE).any(|x| lum(img.pixel(x, y)) < 384);
    let plain = render(&text(false));
    let bottom = (0..SIZE).rev().find(|&y| ink(&plain, y)).expect("the glyphs are drawn");
    assert!(bottom > 45, "the descenders reach below the frame (40 pt): {bottom}");
    let d = text(true);
    for threads in [0, 3] {
        let img = render_with(&d, threads);
        assert!(ink(&img, bottom + 3), "{threads} threads: the shadow grows past the descenders");
    }
}

/// The Text level's inner glow follows the glyphs past their frame: descenders that hang far
/// below the frame's bottom edge get the glow on their edges too.
#[test]
fn a_text_level_inner_glow_reaches_glyphs_overhanging_their_frame() {
    let text = |glow: bool| {
        let mut d = doc();
        let lid = d.default_layer();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 60.0, 150.0, 80.0), lid, "gyp", ParaFormat::default()).unwrap();
        let it = d.item_mut(fid).unwrap();
        let tf = it.text_frame_mut().unwrap();
        tf.options.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        tf.options.first_baseline_min = 20.0;
        let g = &mut it.levels.text.effects.inner_glow;
        g.on = glow;
        g.size = 2.0;
        g.opacity = 1.0;
        d.story_mut(sid).unwrap().format_chars(0..3, |f| {
            f.over.font_family = Some("Source Serif 4".into());
            f.over.size = Some(70.0);
        });
        d
    };
    let ink = |img: &Rendered, y: u32| (0..SIZE).any(|x| lum(img.pixel(x, y)) < 384);
    let plain = render(&text(false));
    // Well past the frame's bottom (80 pt) and the few points of slack round it.
    let far = 92;
    assert!(ink(&plain, far), "the descenders reach well below the frame");
    let d = text(true);
    for threads in [0, 3] {
        let img = render_with(&d, threads);
        let lit = (far..SIZE).any(|y| (0..SIZE).any(|x| lum(img.pixel(x, y)) > lum(plain.pixel(x, y)) + 60));
        assert!(lit, "{threads} threads: the inner glow lightens the overhanging descenders");
    }
}

/// A group of rectangles (spread space, cyan) on the first spread.
fn group_of(d: &mut Document, rects: &[Rect]) -> ItemId {
    let lid = d.default_layer();
    let items = rects
        .iter()
        .map(|r| {
            std::sync::Arc::new(Item {
                fill: Fill::swatch("C=100 M=0 Y=0 K=0"),
                ..Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(*r))
            })
        })
        .collect();
    let gid = ItemId(d.alloc());
    let bounds = rects.iter().fold(rects[0], |a, r| a.union(*r));
    let mut g = Item::new(gid, lid, Shape::Group, shapes::rectangle(bounds));
    g.content = designcraft_doc::Content::Group { items };
    d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
    gid
}

/// With Spread, the blur of an object just outside the view reaches into it as it does without
/// Spread, in single- and multithreaded rendering alike.
#[test]
fn spread_shadow_of_an_object_outside_the_view_blurs_in() {
    let mut d = doc();
    let id = rect_item(&mut d, Rect::new(-60.0, 60.0, -20.0, 100.0), "[Black]");
    let ds = &mut d.item_mut(id).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    ds.distance = 0.0;
    ds.size = 60.0;
    ds.opacity = 1.0;
    for threads in [0, 3] {
        d.item_mut(id).unwrap().effects.drop_shadow.spread = 0.0;
        let without = lum(render_with(&d, threads).pixel(0, 80));
        d.item_mut(id).unwrap().effects.drop_shadow.spread = 10.0;
        let with = lum(render_with(&d, threads).pixel(0, 80));
        assert!(without < WHITE - 50, "{threads} threads: the blur reaches in: {without}");
        assert!(with < WHITE - 50 && with <= without + 5, "{threads} threads: with Spread too, and no lighter: {with} against {without}");
    }
}

/// An isolated group's objects stay apart from each other, not its effect from the page: a Screen
/// glow blends with what is behind the group whether the group isolates its objects or not.
#[test]
fn an_isolated_groups_glow_blends_with_the_page() {
    let mut d = doc();
    rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "C=100 M=0 Y=0 K=0");
    let gid = group_of(&mut d, &[Rect::new(60.0, 60.0, 100.0, 100.0)]);
    d.item_mut(gid).unwrap().effects.outer_glow =
        designcraft_doc::OuterGlow { on: true, color: "C=0 M=0 Y=100 K=0".into(), opacity: 1.0, size: 20.0, spread: 100.0, ..Default::default() };
    let open = render(&d).pixel(50, 80);
    let behind = render(&{
        let mut e = d.clone();
        e.item_mut(gid).unwrap().effects.outer_glow.on = false;
        e
    })
    .pixel(50, 80);
    assert_ne!(open, behind, "the glow shows");
    for (isolate, knockout) in [(true, false), (false, true)] {
        let g = d.item_mut(gid).unwrap();
        g.isolate = isolate;
        g.knockout = knockout;
        let img = render(&d);
        for c in 0..4 {
            assert!(img.pixel(50, 80)[c].abs_diff(open[c]) <= 2, "isolate {isolate}, knockout {knockout}: {:?} against {open:?}", img.pixel(50, 80));
        }
    }
}

/// An object faded out by its feather paints nothing, so it casts no part of its group's shadow.
#[test]
fn a_group_member_faded_out_casts_no_shadow() {
    let mut d = doc();
    let gid = group_of(&mut d, &[Rect::new(20.0, 20.0, 60.0, 60.0), Rect::new(90.0, 20.0, 130.0, 60.0)]);
    let g = d.item_mut(gid).unwrap();
    let designcraft_doc::Content::Group { items } = &mut g.content else { unreachable!() };
    let faded = std::sync::Arc::make_mut(&mut items[1]);
    faded.effects.gradient_feather = designcraft_doc::GradientFeather { on: true, start: 0.0, end: 0.0, ..Default::default() };
    let ds = &mut g.effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    ds.angle = 90.0;
    ds.distance = 40.0;
    ds.size = 0.0;
    ds.opacity = 1.0;
    for threads in [0, 3] {
        let img = render_with(&d, threads);
        assert_eq!(lum(img.pixel(110, 40)), WHITE, "{threads} threads: the faded object paints nothing");
        assert!(lum(img.pixel(40, 80)) < 120, "{threads} threads: the other object casts its shadow: {:?}", img.pixel(40, 80));
        assert_eq!(lum(img.pixel(110, 80)), WHITE, "{threads} threads: the faded one casts none");
    }
}

/// A knockout group's object the render skips clears nothing, in the group or in its shadow.
#[test]
fn a_knockout_group_object_the_render_skips_clears_nothing() {
    let mut d = doc();
    let gid = group_of(&mut d, &[Rect::new(20.0, 20.0, 60.0, 60.0), Rect::new(20.0, 20.0, 60.0, 60.0)]);
    let g = d.item_mut(gid).unwrap();
    g.knockout = true;
    let ds = &mut g.effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    ds.angle = 90.0;
    ds.distance = 40.0;
    ds.size = 0.0;
    ds.opacity = 1.0;
    let designcraft_doc::Content::Group { items } = &g.content else { unreachable!() };
    let skipped = items[1].id;
    let mut r = Renderer::new();
    let opts = RenderOptions { background: Some([255, 255, 255, 255]), hidden: vec![skipped], ..Default::default() };
    let placed = [Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }];
    let img = r.render(&d, &Cache::new(), &placed, (SIZE, SIZE), Affine::IDENTITY, &opts);
    assert_ne!(lum(img.pixel(40, 40)), WHITE, "the first object is drawn");
    assert!(lum(img.pixel(40, 80)) < 120, "and casts its shadow: {:?}", img.pixel(40, 80));
}

/// A group's shadow and glow draw its objects again; the frame counts each once.
#[test]
fn a_groups_shadow_does_not_count_its_objects_again() {
    let mut d = doc();
    let gid = group_of(&mut d, &[Rect::new(20.0, 20.0, 60.0, 60.0), Rect::new(90.0, 20.0, 130.0, 60.0)]);
    let count = |d: &Document| {
        let mut r = Renderer::new();
        let opts = RenderOptions { background: Some([255, 255, 255, 255]), ..Default::default() };
        r.render(d, &Cache::new(), &[Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }], (SIZE, SIZE), Affine::IDENTITY, &opts);
        r.stats.items
    };
    let plain = count(&d);
    let ds = &mut d.item_mut(gid).unwrap().effects.drop_shadow;
    ds.on = true;
    ds.color = "[Black]".into();
    ds.distance = 10.0;
    ds.size = 4.0;
    ds.spread = 50.0;
    ds.opacity = 1.0;
    assert_eq!(count(&d), plain);
}

/// The midpoint of a gradient feather's last stop is where the opacity is halfway: with 87 the
/// ramp keeps the band opaque for most of its length, then drops.
#[test]
fn a_gradient_feather_midpoint_shapes_the_ramp() {
    let build = |midpoint: f32| {
        let mut d = doc();
        rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "[Black]");
        let band = rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "[Paper]");
        d.item_mut(band).unwrap().effects.gradient_feather = designcraft_doc::GradientFeather {
            on: true,
            start: 1.0,
            end: 0.0,
            midpoint,
            vector: Some([80.0, 160.0, 80.0, 0.0]),
            ..Default::default()
        };
        render(&d)
    };
    let (straight, bent) = (build(0.5), build(0.87));
    // Black is 30 here: half white over it is about 142.
    let half = bent.pixel(80, 21)[0];
    assert!(half.abs_diff(142) <= 14, "50% white at 87% along: {half}");
    let mid = bent.pixel(80, 80)[0];
    assert!(mid > 230, "clearly whiter than linear at 50%: {mid}");
    assert!(straight.pixel(80, 80)[0].abs_diff(142) <= 14, "midpoint 50 stays linear: {}", straight.pixel(80, 80)[0]);
}

/// A level is its own layer inside the object: a fill level at 0 % shows what is behind the frame
/// while the stroke still draws; at 100 % the fill covers it.
#[test]
fn a_clear_fill_level_shows_whats_behind_and_keeps_the_stroke() {
    let frame = |fill_opacity: f32| {
        let mut d = doc();
        d.swatches.push(designcraft_color::swatch::Swatch::color("Red", designcraft_color::Color::rgb8(255, 0, 0)));
        d.swatches.push(designcraft_color::swatch::Swatch::color("Blue", designcraft_color::Color::rgb8(0, 0, 255)));
        rect_item(&mut d, Rect::new(0.0, 0.0, 160.0, 160.0), "Blue");
        let id = rect_item(&mut d, Rect::new(40.0, 40.0, 120.0, 120.0), "Red");
        let it = d.item_mut(id).unwrap();
        it.stroke = designcraft_doc::Stroke { swatch: "[Black]".into(), weight: 6.0, ..Default::default() };
        it.levels.fill.opacity = fill_opacity;
        render(&d)
    };
    let (clear, solid) = (frame(0.0), frame(1.0));
    let (c, s) = (clear.pixel(80, 80), solid.pixel(80, 80));
    assert!(c[2] > c[0] + 100, "blue shows through the clear fill: {c:?}");
    assert!(s[0] > s[2] + 100, "the opaque fill is red: {s:?}");
    // The stroke runs along x = 40 in both.
    for p in [clear.pixel(40, 80), solid.pixel(40, 80)] {
        assert!(lum(p) < 150, "stroke drawn: {p:?}");
    }
}

/// The Text level's shadow is cast by the glyphs alone: it darkens the page beside them, not the
/// frame's empty part or round its filled box.
#[test]
fn a_text_level_shadow_follows_the_glyphs_not_the_frame() {
    let text = |shadow: bool| {
        let mut d = doc();
        let lid = d.default_layer();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(10.0, 10.0, 150.0, 150.0), lid, "Shadow", ParaFormat::default()).unwrap();
        d.story_mut(sid).unwrap().format_chars(0..6, |f| f.over.size = Some(40.0));
        let it = d.item_mut(fid).unwrap();
        it.fill = Fill::swatch(designcraft_color::swatch::PAPER);
        if shadow {
            let ds = &mut it.levels.text.effects.drop_shadow;
            ds.on = true;
            ds.angle = 135.0;
            ds.distance = 4.0;
            ds.size = 3.0;
        }
        render(&d)
    };
    let (plain, shadowed) = (text(false), text(true));
    let mut beside = 0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (a, b) = (lum(plain.pixel(x, y)), lum(shadowed.pixel(x, y)));
            if a == WHITE && b + 30 < a {
                beside += 1;
                // The one line of 40 pt text sits at the top of the frame.
                assert!(y < 80, "shadow away from the glyphs at {x},{y}");
            }
        }
    }
    assert!(beside > 0, "the glyphs cast a shadow");
}

/// A red square whose Fill level has an inner shadow (or not), on white.
fn fill_level_shadow(fill: Fill, shadow: bool) -> Rendered {
    let mut d = doc();
    d.swatches.push(designcraft_color::swatch::Swatch::color("Red", designcraft_color::Color::rgb8(255, 0, 0)));
    let id = rect_item(&mut d, Rect::new(40.0, 40.0, 120.0, 120.0), "Red");
    let it = d.item_mut(id).unwrap();
    it.fill = fill;
    let s = &mut it.levels.fill.effects.inner_shadow;
    s.on = shadow;
    s.distance = 8.0;
    s.size = 8.0;
    render(&d)
}

/// The Fill level's inner shadow darkens the inside of the shape and nothing outside it.
#[test]
fn a_fill_level_inner_shadow_stays_inside_the_shape() {
    let red = || Fill::swatch("Red");
    let (plain, shadowed) = (fill_level_shadow(red(), false), fill_level_shadow(red(), true));
    let mut inside = 0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (a, b) = (lum(plain.pixel(x, y)), lum(shadowed.pixel(x, y)));
            let outside = !(38..=122).contains(&x) || !(38..=122).contains(&y);
            if outside {
                assert!(a.abs_diff(b) < 30, "inner shadow painted outside the fill at {x},{y}");
            } else if b + 30 < a {
                inside += 1;
            }
        }
    }
    assert!(inside > 0, "the inner shadow darkens the fill");
}

/// A frame without a fill draws nothing for its Fill level's effects.
#[test]
fn a_fill_level_inner_shadow_without_a_fill_paints_nothing() {
    let (plain, shadowed) = (fill_level_shadow(Fill::none(), false), fill_level_shadow(Fill::none(), true));
    for y in 0..SIZE {
        for x in 0..SIZE {
            assert_eq!(lum(shadowed.pixel(x, y)), lum(plain.pixel(x, y)), "Fill-level effect painted without a fill at {x},{y}");
        }
    }
}

/// An open line's Stroke level takes inner effects: a light inner glow lightens the black stroke's
/// band, and only there.
#[test]
fn an_open_paths_stroke_level_inner_glow_lightens_the_stroke() {
    let line = |glow: bool| {
        let mut d = doc();
        let id = ItemId(d.alloc());
        let path = shapes::line(designcraft_geom::Point::new(20.0, 80.0), designcraft_geom::Point::new(140.0, 80.0));
        let mut it = Item::new(id, d.default_layer(), Shape::GraphicLine, path);
        it.stroke = designcraft_doc::Stroke { swatch: designcraft_color::swatch::BLACK.into(), weight: 16.0, ..Default::default() };
        it.levels.stroke.effects.inner_glow.on = glow;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        render(&d)
    };
    let (plain, glowing) = (line(false), line(true));
    let mut lit = 0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (a, b) = (lum(plain.pixel(x, y)), lum(glowing.pixel(x, y)));
            if b > a + 30 {
                lit += 1;
                assert!((70..=90).contains(&y) && (18..=142).contains(&x), "glow away from the stroke at {x},{y}");
            }
        }
    }
    assert!(lit > 0, "the inner glow lightens the stroke");
}
