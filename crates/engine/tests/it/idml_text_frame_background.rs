//! A text-frame fill opacity affects the background without fading its text.

use designcraft_color::swatch;
use designcraft_compose::Cache;
use designcraft_doc::{CharAttrs, Document, Fill, ParaFormat, SpreadRef, build::NewDocument};
use designcraft_geom::{Affine, Rect};
use designcraft_render::{Placed, RenderOptions, Renderer};

fn tinted_text_frame() -> Document {
    let mut document = Document::new(&NewDocument { width: 120.0, height: 60.0, facing_pages: false, ..Default::default() });
    let (frame, _) = document
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(10.0, 10.0, 110.0, 50.0),
            document.default_layer(),
            "H",
            ParaFormat {
                chars: CharAttrs { font_family: Some("Source Sans 3".into()), size: Some(30.0), fill: Some("[Black]".into()), ..Default::default() },
                ..Default::default()
            },
        )
        .unwrap();
    document.item_mut(frame).unwrap().fill = Fill { swatch: swatch::BLACK.into(), tint: 0.5, opacity: 0.5, ..Fill::none() };
    document
}

#[test]
fn text_frame_fill_opacity_changes_background_without_fading_text() {
    let document = tinted_text_frame();
    let mut renderer = Renderer::new();
    renderer.threads = 0;
    let rendered = renderer.render(
        &document,
        &Cache::new(),
        &[Placed { spread: SpreadRef::Doc(0), xf: Affine::IDENTITY }],
        (120, 60),
        Affine::IDENTITY,
        &RenderOptions { paper: false, ..Default::default() },
    );

    let background = rendered.pixel(100, 30);
    assert!((120..=136).contains(&background[3]), "50% text-frame fill should render at half alpha: {background:?}");
    assert!((140..=170).contains(&background[0]), "swatch tint should independently colour the fill: {background:?}");

    let opaque_text_pixel = (12..48)
        .flat_map(|y| (12..60).map(move |x| (x, y)))
        .map(|(x, y)| rendered.pixel(x, y))
        .find(|p| p[3] >= 250 && p[0] < 100 && p[1] < 100 && p[2] < 100);
    assert!(opaque_text_pixel.is_some(), "text should retain fully opaque glyph pixels");

    let pdf = designcraft_pdf::export_pdf(&document, &Cache::new(), &Default::default()).unwrap();
    let page = designcraft_render::render_pdf_page(&pdf, 0, 120).unwrap();
    let width = usize::from(page.width());
    let pixel = |x: usize, y: usize| page.data()[y * width + x];
    let background_alpha = pixel(100, 30).a;
    assert!((120..=136).contains(&background_alpha), "PDF text-frame fill should retain its alpha: {background_alpha}");
    let opaque_text_pixel =
        (12..48).flat_map(|y| (12..60).map(move |x| (x, y))).map(|(x, y)| pixel(x, y)).find(|p| p.a >= 250 && p.r < 100 && p.g < 100 && p.b < 100);
    assert!(opaque_text_pixel.is_some(), "PDF text should retain fully opaque glyph pixels");
}
