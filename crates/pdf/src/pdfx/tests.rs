use craft_pdf::write::backend as krilla;
use std::sync::Arc;

use craft_pdf::syntax::object::{Name, Object};
use designcraft_color::{Color, Swatch};
use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Asset, AssetId, Content, Document, Fill, Fitting, Graphic, Item, ItemId, Shape, SpreadRef};
use designcraft_geom::{Affine, Rect};
use image::{ExtendedColorType, ImageEncoder};

use crate::{ExportReport, PdfOptions, Standard, check_pdfx4, export_pdf_with_report};

pub(super) fn place(d: &mut Document, name: &str, data: Vec<u8>, size: (f64, f64), at: (f64, f64)) {
    let asset = AssetId(d.alloc());
    let mime = designcraft_images::mime(&data).into();
    let pixels = designcraft_images::pixel_size(&data);
    d.assets.insert(asset, Arc::new(Asset { id: asset, name: name.into(), mime, data: data.into(), pixels, ..Default::default() }));
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let r = Rect::new(at.0, at.1, at.0 + 100.0, at.1 + 50.0);
    let mut it = Item::new(id, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
    it.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size,
        xf: Affine::translate(at) * Affine::scale(100.0 / size.0),
        clip: None,
        auto_fit: Fitting::FillProportionally,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
}

fn add_box(d: &mut Document, r: Rect, swatch: &str) {
    let lid = d.default_layer();
    let mut b = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
    b.fill = Fill::swatch(swatch);
    d.insert_item(SpreadRef::Doc(0), b, None).unwrap();
}

/// A 4 × 2 PNG: red RGB or mid grey, optionally carrying an ICC profile.
fn png(gray: bool, icc: Option<Vec<u8>>) -> Vec<u8> {
    let mut b = Vec::new();
    let mut enc = image::codecs::png::PngEncoder::new(&mut b);
    if let Some(p) = icc {
        enc.set_icc_profile(p).unwrap();
    }
    let (px, ty) = if gray { (vec![128u8; 8], ExtendedColorType::L8) } else { ([255u8, 0, 0].repeat(8), ExtendedColorType::Rgb8) };
    enc.write_image(&px, 4, 2, ty).unwrap();
    b
}

/// The header of an ICC v2.1 RGB display profile: what a PDF writer reads to tag an image
/// `/ICCBased` (the check looks at the colour space, not at the profile's tables).
fn rgb_icc() -> Vec<u8> {
    let mut p = vec![0u8; 132];
    p[..4].copy_from_slice(&132u32.to_be_bytes());
    p[8] = 2;
    p[9] = 0x10;
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(b"RGB ");
    p[20..24].copy_from_slice(b"XYZ ");
    p[36..40].copy_from_slice(b"acsp");
    p
}

/// A 4 × 2 CMYK image (100% K) as krilla writes it.
#[derive(Clone, Hash)]
struct CmykImage(Vec<u8>);

impl krilla::image::CustomImage for CmykImage {
    fn color_channel(&self) -> &[u8] {
        &self.0
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        None
    }
    fn bits_per_component(&self) -> krilla::image::BitsPerComponent {
        krilla::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        (4, 2)
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }
    fn color_space(&self) -> krilla::image::ImageColorspace {
        krilla::image::ImageColorspace::Cmyk
    }
}

/// A one-page PDF 1.6 holding a CMYK image, as another app would hand over a placed graphic.
fn pdf_with_cmyk_image() -> Vec<u8> {
    pdf_with_image(krilla::image::Image::from_custom(CmykImage([0u8, 0, 0, 255].repeat(8)), false).unwrap())
}

/// A one-page PDF 1.6 holding `img`.
fn pdf_with_image(img: krilla::image::Image) -> Vec<u8> {
    let configuration = krilla::configure::ConfigurationBuilder::new().with_version(krilla::configure::PdfVersion::Pdf16).finish().unwrap();
    let mut pdf = krilla::Document::new_with(krilla::SerializeSettings { configuration, ..Default::default() });
    let size = krilla::geom::Size::from_wh(100.0, 50.0).unwrap();
    let mut page = pdf.start_page_with(krilla::page::PageSettings::new(size));
    let mut s = page.surface();
    s.draw_image(img, size);
    s.finish();
    page.finish();
    pdf.finish().unwrap()
}

pub(super) fn x4(d: &Document) -> ExportReport {
    export_pdf_with_report(d, &Cache::new(), &PdfOptions { standard: Standard::PdfX4, ..Default::default() }).unwrap()
}

/// The `/ColorSpace` of every image XObject: a name, or `[` for an array (ICCBased, Indexed…).
fn image_spaces(bytes: &[u8]) -> Vec<String> {
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).unwrap();
    let mut out: Vec<String> = pdf
        .objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>(b"Subtype").is_some_and(|n| n.as_str() == "Image") && s.dict().get::<bool>(b"ImageMask").is_none())
        .filter_map(|s| match s.dict().get::<Object>(b"ColorSpace")? {
            Object::Name(n) => Some(n.as_str().to_string()),
            Object::Array(a) => a.iter::<Name>().next().map(|n| format!("[{}", n.as_str())),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// A DeviceRGB image under the CMYK output intent is reported. A placed PDF carries its
/// images into the export unchanged.
#[test]
fn device_rgb_image_is_flagged() {
    let mut d = Document::new(&NewDocument::default());
    let photo = krilla::image::Image::from_png(png(false, None).into(), false).unwrap();
    place(&mut d, "photo.pdf", pdf_with_image(photo), (100.0, 50.0), (72.0, 72.0));
    let r = x4(&d);
    assert_eq!(image_spaces(&r.bytes), ["DeviceRGB"]);
    let rgb: Vec<&String> = r.warnings.iter().filter(|w| w.contains("RGB")).collect();
    assert_eq!(rgb.len(), 1, "{:?}", r.warnings);
    assert!(rgb[0].starts_with("PDF/X-4: an RGB image (object ") && rgb[0].contains("4 × 2 px) on page 1:"), "{}", rgb[0]);
    // Without a PDF/X output intent there is nothing to check RGB against.
    let plain = export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert!(!check_pdfx4(&plain.bytes).iter().any(|i| i.contains("RGB")));
}

/// CMYK and grey are the output intent's own values and ICC-tagged RGB is colour-managed:
/// none of them is flagged, whether placed directly or inside a placed PDF.
#[test]
fn cmyk_grey_and_icc_rgb_pass() {
    let mut d = Document::new(&NewDocument::default());
    add_box(&mut d, Rect::new(36.0, 400.0, 136.0, 500.0), "C=100 M=0 Y=0 K=0");
    place(&mut d, "grey.png", png(true, None), (4.0, 2.0), (72.0, 72.0));
    place(&mut d, "tagged.png", png(false, Some(rgb_icc())), (4.0, 2.0), (72.0, 172.0));
    place(&mut d, "logo.pdf", pdf_with_cmyk_image(), (100.0, 50.0), (72.0, 272.0));
    let r = x4(&d);
    assert_eq!(image_spaces(&r.bytes), ["DeviceCMYK", "DeviceGray", "[ICCBased"]);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

/// RGB swatches paint in DeviceRGB.
#[test]
fn device_rgb_fills_are_flagged() {
    let mut d = Document::new(&NewDocument { pages: 2, ..NewDocument::default() });
    d.swatches.push(Swatch::color("Brand Red", Color::rgb(0.9, 0.1, 0.1)));
    add_box(&mut d, Rect::new(36.0, 400.0, 136.0, 500.0), "Brand Red");
    let r = x4(&d);
    assert_eq!(r.warnings, ["PDF/X-4: RGB fills or strokes on page 1: under a CMYK output intent RGB needs an ICC profile"]);
}

/// A minimal PDF with a CMYK (N 4) PDF/X output intent and one page with `entries` (its
/// resources, a group…) and `content`.
fn tiny_pdf(entries: &str, content: &str) -> Vec<u8> {
    tiny_pdf_with(entries, content, "<</N 3/Length 0>>\nstream\n\nendstream")
}

/// [`tiny_pdf`] with `extra` as object 6 (an RGB profile in [`tiny_pdf`]).
pub(super) fn tiny_pdf_with(entries: &str, content: &str, extra: &str) -> Vec<u8> {
    let objects = [
        "<</Type/Catalog/Pages 2 0 R/OutputIntents[<</Type/OutputIntent/S/GTS_PDFX/DestOutputProfile 4 0 R>>]>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]{entries}/Contents 5 0 R>>"),
        "<</N 4/Length 0>>\nstream\n\nendstream".to_string(),
        format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
        extra.to_string(),
    ];
    let mut out = b"%PDF-1.6\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

/// A metadata object whose only `stream` is the one inside `endstream` is refused, not a slice panic.
#[test]
fn metadata_with_only_endstream_does_not_panic() {
    let objects = ["<</Type/Catalog/Pages 2 0 R/Metadata 3 0 R>>", "<</Type/Pages/Kids[]/Count 0>>", "<</Type/Metadata>>endstream"];
    let mut out = b"%PDF-1.6\n".to_vec();
    for (i, o) in objects.iter().enumerate() {
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    out.extend_from_slice(b"trailer\n<</Size 4/Root 1 0 R>>\nstartxref\n0\n%%EOF\n");
    assert!(super::make_pdfx4(&out, None).is_none());
}

/// DeviceRGB is allowed when a `DefaultRGB` colour space makes it colour-managed.
#[test]
fn default_rgb_makes_device_rgb_managed() {
    let rgb = |i: &String| i.contains("RGB");
    let content = "1 0 0 rg 0 0 10 10 re f /DeviceRGB CS 0 0 1 SC 0 0 m 10 10 l S";
    let bare = check_pdfx4(&tiny_pdf("/Resources<<>>", content));
    assert_eq!(bare.iter().filter(|i| rgb(i)).count(), 1, "{bare:?}");
    let managed = check_pdfx4(&tiny_pdf("/Resources<</ColorSpace<</DefaultRGB[/ICCBased 6 0 R]>>>>", content));
    assert!(!managed.iter().any(rgb), "{managed:?}");
    // CMYK and grey need no default space.
    let cmyk = check_pdfx4(&tiny_pdf("/Resources<<>>", "0 0 0 1 k 0 0 10 10 re f 0.5 G 0 0 m 10 10 l S"));
    assert!(!cmyk.iter().any(rgb), "{cmyk:?}");
}

/// Every font that draws visible text must be embedded (#909): a base-14 font with no font
/// file, a CID font whose descendant has none, and one drawn from inside a form are reported;
/// an embedded font, an unused one and invisible text (render mode 3, as in OCR layers) are not.
#[test]
fn unembedded_fonts_are_flagged() {
    let fonts = |entries: &str, content: &str| -> Vec<String> {
        check_pdfx4(&tiny_pdf(entries, content)).into_iter().filter(|i| i.contains("font")).collect()
    };
    let helvetica = "/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>";
    assert_eq!(
        fonts(helvetica, "BT /F1 24 Tf 20 50 Td (Base14 text) Tj ET"),
        ["the font Helvetica isn't embedded (page 1): PDF/X-4 needs every font used for visible text embedded"]
    );
    assert!(fonts(helvetica, "BT /F1 24 Tf 3 Tr 20 50 Td (OCR) Tj ET").is_empty(), "invisible text needs no embedded font");
    assert!(fonts(helvetica, "0 0 0 1 k 0 0 10 10 re f").is_empty(), "an unused font is not reported");
    let restored = fonts(helvetica, "BT /F1 24 Tf q 3 Tr Q 20 50 Td (shown) Tj ET");
    assert_eq!(restored.len(), 1, "Q restores the visible render mode: {restored:?}");

    let embedded = "/Resources<</Font<</F1<</Type/Font/Subtype/TrueType/BaseFont/ABCDEF+Arial/FontDescriptor<</Type/FontDescriptor/FontName/ABCDEF+Arial/FontFile2 6 0 R>>>>>>>>";
    assert!(fonts(embedded, "BT /F1 12 Tf (x) Tj ET").is_empty());
    let cid = "/Resources<</Font<</F1<</Type/Font/Subtype/Type0/BaseFont/KozMin/Encoding/Identity-H/DescendantFonts[<</Type/Font/Subtype/CIDFontType0/BaseFont/KozMin/FontDescriptor<</Type/FontDescriptor/FontName/KozMin>>>>]>>>>>>";
    assert_eq!(fonts(cid, "BT /F1 12 Tf <0001> Tj ET").len(), 1);
    let cid_embedded = cid.replace("/FontName/KozMin>>", "/FontName/KozMin/FontFile3 6 0 R>>");
    assert!(fonts(&cid_embedded, "BT /F1 12 Tf <0001> Tj ET").is_empty());

    let draw = "BT /T 9 Tf (in a form) Tj ET";
    let form = format!(
        "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<</Font<</T<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>>>>>/Length {}>>\nstream\n{draw}\nendstream",
        draw.len()
    );
    let pdf = tiny_pdf_with("/Resources<</XObject<</X1 6 0 R>>>>", "/X1 Do", &form);
    let issues: Vec<String> = check_pdfx4(&pdf).into_iter().filter(|i| i.contains("font")).collect();
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].starts_with("the font Times-Roman isn't embedded"), "{issues:?}");
}

/// A placed PDF that draws with an unembedded font: the PDF/X-4 export warns about it (#909).
#[test]
fn placed_pdf_with_an_unembedded_font_is_reported() {
    let mut d = Document::new(&NewDocument::default());
    let placed = tiny_pdf(
        "/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>>>>>",
        "BT /F1 24 Tf 0 0 0 1 k 20 50 Td (Base14 text) Tj ET",
    );
    place(&mut d, "helvetica.pdf", placed, (100.0, 100.0), (72.0, 72.0));
    let r = x4(&d);
    assert!(r.warnings.iter().any(|w| w.starts_with("PDF/X-4: the font Helvetica isn't embedded (page 1)")), "{:?}", r.warnings);
}

#[test]
fn unembedded_fonts_are_reported_by_every_text_show_operator() {
    let entries = "/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>";
    for show in ["(x) Tj", "[(x) 20 (y)] TJ", "(x) '", "0 0 (x) \""] {
        let pdf = tiny_pdf(entries, &format!("BT /F1 12 Tf {show} ET"));
        let issues = check_pdfx4(&pdf);
        assert_eq!(issues.iter().filter(|i| i.contains("isn't embedded")).count(), 1, "{show}: {issues:?}");
    }
}

#[test]
fn unembedded_fonts_in_forms_inherit_and_restore_text_state() {
    let entries = "/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>/XObject<</X1 6 0 R>>>>";
    let draw = "BT (inherited font) Tj /F1 10 Tf 3 Tr ET";
    let form = format!("<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Length {}>>\nstream\n{draw}\nendstream", draw.len());
    for (content, count) in [
        ("/F1 12 Tf /X1 Do", 1),
        ("/F1 12 Tf 3 Tr /X1 Do", 0),
        ("/F1 12 Tf 3 Tr /X1 Do 0 Tr /X1 Do", 1),
        ("/F1 12 Tf /X1 Do BT (still visible) Tj ET", 1),
    ] {
        let pdf = tiny_pdf_with(entries, content, &form);
        let issues = check_pdfx4(&pdf);
        assert_eq!(issues.iter().filter(|i| i.contains("isn't embedded")).count(), count, "{content}: {issues:?}");
    }
}

#[test]
fn unembedded_fonts_in_recursive_forms_are_bounded() {
    let draw = "BT /F1 12 Tf (x) Tj ET /X1 Do";
    let form = format!(
        "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>/XObject<</X1 6 0 R>>>>/Length {}>>\nstream\n{draw}\nendstream",
        draw.len()
    );
    let pdf = tiny_pdf_with("/Resources<</XObject<</X1 6 0 R>>>>", "/X1 Do", &form);
    let issues = check_pdfx4(&pdf);
    assert_eq!(issues.iter().filter(|i| i.contains("isn't embedded")).count(), 1, "{issues:?}");
}

#[test]
fn unembedded_fonts_are_reported_after_form_text_state_is_restored() {
    let entries = "/Resources<</Font<</F1<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>/XObject<</X1 6 0 R>>>>";
    let draw = "BT /F2 10 Tf 3 Tr (hidden) Tj ET";
    let form = format!(
        "<</Type/XObject/Subtype/Form/BBox[0 0 100 100]/Resources<</Font<</F2<</Type/Font/Subtype/Type1/BaseFont/Times-Roman>>>>>>/Length {}>>\nstream\n{draw}\nendstream",
        draw.len()
    );
    let pdf = tiny_pdf_with(entries, "/F1 12 Tf /X1 Do BT (visible) Tj ET", &form);
    let issues: Vec<String> = check_pdfx4(&pdf).into_iter().filter(|i| i.contains("isn't embedded")).collect();
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].starts_with("the font Helvetica isn't embedded"), "{issues:?}");
}

/// An RGB blending space on the page group and an RGB inline image are device RGB too.
#[test]
fn rgb_groups_and_inline_images_are_flagged() {
    let group = check_pdfx4(&tiny_pdf("/Resources<<>>/Group<</S/Transparency/CS/DeviceRGB>>", "0 0 0 1 k"));
    assert!(
        group.iter().any(|i| i == "a transparency group blending in RGB on page 1: under a CMYK output intent RGB needs an ICC profile"),
        "{group:?}"
    );
    let inline = check_pdfx4(&tiny_pdf("/Resources<<>>", "q BI /W 1 /H 1 /CS /RGB /BPC 8 /F /AHx ID ff0000> EI Q"));
    assert!(inline.iter().any(|i| i.starts_with("an RGB inline image on page 1")), "{inline:?}");
    let grey = check_pdfx4(&tiny_pdf("/Resources<<>>", "q BI /W 1 /H 1 /CS /G /BPC 8 /F /AHx ID 80> EI Q"));
    assert!(!grey.iter().any(|i| i.contains("RGB")), "{grey:?}");
}

/// A 4 × 2 RGB image in every raster path the exporter has, none with a profile. Each has
/// its own colour, so no two share an image XObject.
fn rgb_rasters() -> Vec<(&'static str, Vec<u8>)> {
    let px = |c: [u8; 3]| c.repeat(8);
    let encode = |f: &dyn Fn(&mut Vec<u8>)| {
        let mut b = Vec::new();
        f(&mut b);
        b
    };
    let jpeg = encode(&|b| image::codecs::jpeg::JpegEncoder::new(b).write_image(&px([0, 0, 255]), 4, 2, ExtendedColorType::Rgb8).unwrap());
    let gif = encode(&|b| image::codecs::gif::GifEncoder::new(b).encode(&[0u8, 255, 0, 255].repeat(8), 4, 2, ExtendedColorType::Rgba8).unwrap());
    let webp = encode(&|b| image::codecs::webp::WebPEncoder::new_lossless(b).write_image(&px([255, 255, 0]), 4, 2, ExtendedColorType::Rgb8).unwrap());
    let tiff = encode(&|b| {
        image::codecs::tiff::TiffEncoder::new(std::io::Cursor::new(b)).write_image(&px([0, 255, 255]), 4, 2, ExtendedColorType::Rgb8).unwrap()
    });
    vec![("photo.png", png(false, None)), ("photo.jpg", jpeg), ("photo.gif", gif), ("photo.webp", webp), ("photo.tif", tiff)]
}

/// The decoded `/ICCBased` profile of every image XObject that has one.
fn image_profiles(bytes: &[u8]) -> Vec<Vec<u8>> {
    let pdf = craft_pdf::syntax::Pdf::new(bytes.to_vec()).unwrap();
    pdf.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>(b"Subtype").is_some_and(|n| n.as_str() == "Image"))
        .filter_map(|s| match s.dict().get::<craft_pdf::syntax::object::Array>(b"ColorSpace")?.iter::<Object>().nth(1)? {
            Object::Stream(p) => Some(p.decoded().ok()?.into_owned()),
            _ => None,
        })
        .collect()
}

/// PDF/X-4 wrote placed RGB images as DeviceRGB under the CMYK output intent, and only warned.
/// Each raster path now tags them with sRGB, re-encoded as JPEG or not. A plain export keeps
/// DeviceRGB.
#[test]
fn rgb_images_carry_srgb_in_pdfx4() {
    let mut d = Document::new(&NewDocument::default());
    for (i, (name, data)) in rgb_rasters().into_iter().enumerate() {
        place(&mut d, name, data, (4.0, 2.0), (72.0, 72.0 + 60.0 * i as f64));
    }
    for compress_images in [false, true] {
        let opts = PdfOptions { standard: Standard::PdfX4, compress_images, ..Default::default() };
        let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
        assert!(r.warnings.is_empty(), "compress_images {compress_images}: {:?}", r.warnings);
        assert_eq!(image_spaces(&r.bytes), ["[ICCBased"; 5], "compress_images {compress_images}");
        let profiles = image_profiles(&r.bytes);
        assert_eq!(profiles.len(), 5);
        assert!(profiles.iter().all(|p| p == crate::export::SRGB_ICC), "every image carries the sRGB profile");
    }
    let plain = export_pdf_with_report(&d, &Cache::new(), &PdfOptions::default()).unwrap();
    assert_eq!(image_spaces(&plain.bytes), ["DeviceRGB"; 5]);
}

/// An image's own profile and a grey image are left as they are in PDF/X-4.
#[test]
fn own_profiles_and_grey_stay() {
    let mut d = Document::new(&NewDocument::default());
    place(&mut d, "grey.png", png(true, None), (4.0, 2.0), (72.0, 72.0));
    place(&mut d, "tagged.png", png(false, Some(rgb_icc())), (4.0, 2.0), (72.0, 172.0));
    place(&mut d, "tagged.jpg", encode_with_icc(craft_image_codecs::Format::Jpeg, false, [0, 128, 255, 255], rgb_icc()), (4.0, 2.0), (72.0, 272.0));
    let r = x4(&d);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(image_spaces(&r.bytes), ["DeviceGray", "[ICCBased", "[ICCBased"]);
    assert_eq!(image_profiles(&r.bytes), [rgb_icc(), rgb_icc()]);
}

/// A profiled image that Compression writes as JPEG keeps its profile outside PDF/X-4, as it
/// does lossless.
#[test]
fn jpeg_compression_keeps_the_image_profile() {
    let mut d = Document::new(&NewDocument::default());
    place(&mut d, "tagged.png", png(false, Some(rgb_icc())), (4.0, 2.0), (72.0, 72.0));
    let jpeg = crate::CompressionSettings {
        color: crate::ImageCompression { compression: crate::ImageCodec::Jpeg, ..Default::default() },
        ..Default::default()
    };
    for (compression, dct) in [(crate::CompressionSettings::default(), false), (jpeg, true)] {
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compression, compress: false, ..Default::default() }).unwrap();
        assert_eq!(String::from_utf8_lossy(&r.bytes).contains("/DCTDecode"), dct);
        assert_eq!(image_spaces(&r.bytes), ["[ICCBased"], "JPEG: {dct}");
        assert_eq!(image_profiles(&r.bytes), [rgb_icc()], "JPEG: {dct}");
    }
}

/// Encode a 4 × 2 RGB or RGBA image with `icc` embedded in `format`.
fn encode_with_icc(format: craft_image_codecs::Format, rgba: bool, color: [u8; 4], icc: Vec<u8>) -> Vec<u8> {
    let (layout, pixels) = if rgba {
        (craft_image_codecs::ChannelLayout::Rgba, color.repeat(8))
    } else {
        (craft_image_codecs::ChannelLayout::Rgb, [color[0], color[1], color[2]].repeat(8))
    };
    let img = craft_image_codecs::Image::from_raw(4, 2, layout, craft_image_codecs::SampleType::U8, pixels).unwrap().with_icc(Some(icc));
    let opts = craft_image_codecs::EncodeOptions { embed_icc: true, ..Default::default() };
    craft_image_codecs::encode(&img, format, &opts).unwrap()
}

/// Placed RGB/RGBA images with an embedded sRGB profile whose ICC version PDF 1.6 / krilla drops
/// (v2.4, v4.2, v4.3, v4.4) or a mismatched profile must still be written as `/ICCBased` in
/// PDF/X-4 rather than falling back to `/DeviceRGB` (#3341).
#[test]
fn embedded_srgb_icc_past_pdf16_stays_iccbased_in_pdfx4() {
    let srgb_v44 = {
        let mut p = craft_cms::Builtin::Srgb.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        p[8] = 4;
        p[9] = 0x40;
        p
    };
    let srgb_v24 = {
        let mut p = crate::export::SRGB_ICC.to_vec();
        p[8] = 2;
        p[9] = 0x40;
        p
    };
    let mut wrong_space = rgb_icc();
    wrong_space[16..20].copy_from_slice(b"GRAY");

    let mut d = Document::new(&NewDocument::default());
    let cases = [
        ("srgb-v44.jpg", encode_with_icc(craft_image_codecs::Format::Jpeg, false, [200, 40, 20, 255], srgb_v44.clone())),
        ("srgb-v24.jpg", encode_with_icc(craft_image_codecs::Format::Jpeg, false, [20, 200, 40, 255], srgb_v24.clone())),
        ("srgb-v44.png", encode_with_icc(craft_image_codecs::Format::Png, false, [40, 20, 200, 255], srgb_v44.clone())),
        ("srgb-v44-alpha.png", encode_with_icc(craft_image_codecs::Format::Png, true, [200, 180, 20, 128], srgb_v44.clone())),
        ("srgb-v44.webp", encode_with_icc(craft_image_codecs::Format::WebP, false, [20, 180, 200, 255], srgb_v44)),
        ("wrong-icc.jpg", encode_with_icc(craft_image_codecs::Format::Jpeg, false, [180, 20, 180, 255], wrong_space.clone())),
        ("wrong-icc.png", encode_with_icc(craft_image_codecs::Format::Png, false, [120, 90, 60, 255], wrong_space)),
    ];
    for (i, (name, data)) in cases.into_iter().enumerate() {
        place(&mut d, name, data, (4.0, 2.0), (72.0, 72.0 + 40.0 * i as f64));
    }

    for compress_images in [false, true] {
        let opts = PdfOptions { standard: Standard::PdfX4, compress_images, ..Default::default() };
        let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
        assert!(r.warnings.is_empty(), "compress_images {compress_images}: {:?}", r.warnings);
        assert!(check_pdfx4(&r.bytes).is_empty(), "compress_images {compress_images}: {:?}", check_pdfx4(&r.bytes));
        // 7 colour images (all ICCBased) + 1 DeviceGray SMask for the RGBA PNG.
        let mut expected = vec!["DeviceGray".to_string()];
        expected.extend(std::iter::repeat_n("[ICCBased".to_string(), 7));
        expected.sort();
        assert_eq!(image_spaces(&r.bytes), expected, "compress_images {compress_images}");
        let profiles = image_profiles(&r.bytes);
        assert_eq!(profiles.len(), 7, "compress_images {compress_images}");
        assert!(profiles.iter().all(|p| p == crate::export::SRGB_ICC), "fallback profile is sRGB v2.1");
    }

    // sRGB v4.4 JPEG keeps DCTDecode passthrough without re-encoding.
    let mut single = Document::new(&NewDocument::default());
    let jpg = encode_with_icc(craft_image_codecs::Format::Jpeg, false, [200, 40, 20, 255], srgb_v24);
    place(&mut single, "srgb-v24.jpg", jpg, (4.0, 2.0), (72.0, 72.0));
    let r = x4(&single);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(String::from_utf8_lossy(&r.bytes).contains("/DCTDecode"), "sRGB JPEG keeps DCTDecode passthrough");
}

/// A wide-gamut RGB image whose embedded ICC version PDF 1.6 / krilla drops (e.g. Display P3 v4.3)
/// is converted to sRGB pixels before being tagged with sRGB v2.1, so colours are not shifted.
#[test]
fn embedded_wide_gamut_icc_past_pdf16_converts_to_srgb_in_pdfx4() {
    let p3 = craft_cms::Builtin::DisplayP3.profile().clone().with_encoded_bytes().to_bytes().to_vec();
    let src_color = [60, 200, 60, 255];
    let p3_png = encode_with_icc(craft_image_codecs::Format::Png, false, src_color, p3.clone());
    let p3_jpg = encode_with_icc(craft_image_codecs::Format::Jpeg, false, src_color, p3);
    let expected_srgb = designcraft_images::decode_rgba(&p3_png).unwrap().get_pixel(0, 0).0;
    // Sanity: Display P3 green shifts noticeably when converted to sRGB.
    assert!(expected_srgb[0].abs_diff(src_color[0]) > 10 || expected_srgb[1].abs_diff(src_color[1]) > 5);

    for (name, bytes) in [("p3.png", p3_png), ("p3.jpg", p3_jpg)] {
        let mut d = Document::new(&NewDocument::default());
        place(&mut d, name, bytes, (4.0, 2.0), (72.0, 72.0));
        for compress_images in [false, true] {
            let opts = PdfOptions { standard: Standard::PdfX4, compress_images, ..Default::default() };
            let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
            assert!(r.warnings.is_empty(), "{name} compress={compress_images}: {:?}", r.warnings);
            assert_eq!(image_spaces(&r.bytes), ["[ICCBased"], "{name} compress={compress_images}");
            assert_eq!(image_profiles(&r.bytes), [crate::export::SRGB_ICC], "{name} compress={compress_images}");
            // Decode the written image stream (either raw RGB8 or JPEG) and verify sRGB conversion.
            let pdf = craft_pdf::syntax::Pdf::new(r.bytes).unwrap();
            let stream = pdf
                .objects()
                .into_iter()
                .filter_map(|o| o.into_stream())
                .find(|s| s.dict().get::<Name>(b"Subtype").is_some_and(|n| n.as_str() == "Image"))
                .unwrap();
            let px = if stream.dict().get::<Name>(b"Filter").is_some_and(|f| f.as_str() == "DCTDecode") {
                let raw_jpg = stream.raw_data();
                let dec = craft_image_codecs::decode(&raw_jpg).unwrap().to_rgba8();
                [dec[0], dec[1], dec[2]]
            } else {
                let raw = stream.decoded().unwrap();
                [raw[0], raw[1], raw[2]]
            };
            for ch in 0..3 {
                assert!(
                    px[ch].abs_diff(expected_srgb[ch]) <= 4,
                    "{name} compress={compress_images} channel {ch}: got {px:?}, expected ~{:?} (unconverted {src_color:?})",
                    &expected_srgb[..3]
                );
            }
        }
    }
}

/// An RGB profile that parses as RGB but lacks a usable source transform (no matrix/TRC or AToB
/// tags) keeps display preview's best-effort fallback, but PDF/X-4 export must not tag its
/// unconverted samples as sRGB on JPEG, lossless PNG, or recompressed PNG.
#[test]
fn embedded_unconvertible_rgb_icc_is_not_tagged_as_srgb_in_pdfx4() {
    let mut unconvertible_v43 = rgb_icc();
    unconvertible_v43[8] = 4;
    unconvertible_v43[9] = 0x30;
    let parsed = craft_cms::Profile::parse(&unconvertible_v43).unwrap();
    assert_eq!(parsed.color_space, craft_cms::ColorSpace::Rgb);
    assert!(parsed.device_to_pcs(craft_cms::Intent::RelativeColorimetric).is_err());

    let src_color = [60, 200, 60, 255];
    let jpg = encode_with_icc(craft_image_codecs::Format::Jpeg, false, src_color, unconvertible_v43.clone());
    let png_bytes = encode_with_icc(craft_image_codecs::Format::Png, false, src_color, unconvertible_v43);
    // Display preview retains best-effort fallback when conversion is unavailable.
    assert_eq!(designcraft_images::decode_rgba(&png_bytes).unwrap().get_pixel(0, 0).0, src_color);
    assert!(designcraft_images::decode_rgba(&jpg).is_some());

    for (name, bytes) in [("no-lut.jpg", jpg), ("no-lut.png", png_bytes)] {
        let mut d = Document::new(&NewDocument::default());
        place(&mut d, name, bytes, (4.0, 2.0), (72.0, 72.0));
        for compress_images in [false, true] {
            let opts = PdfOptions { standard: Standard::PdfX4, compress_images, ..Default::default() };
            let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
            assert!(image_spaces(&r.bytes).is_empty(), "{name} compress={compress_images}: unconverted image was emitted");
            assert!(r.warnings.iter().any(|w| w.contains(name)), "{name} compress={compress_images}: expected skip warning, got {:?}", r.warnings);
            assert!(check_pdfx4(&r.bytes).is_empty(), "{name} compress={compress_images}: {:?}", check_pdfx4(&r.bytes));
        }
    }
}

/// Every image constructor asked for interpolation, which PDF/X-4 and PDF/A forbid: PDF/A
/// exports with a placed image failed (#71). Plain exports keep it.
#[test]
fn no_interpolation_in_pdfx4_or_pdfa() {
    let mut d = Document::new(&NewDocument::default());
    for (i, (name, data)) in rgb_rasters().into_iter().enumerate() {
        place(&mut d, name, data, (4.0, 2.0), (72.0, 72.0 + 60.0 * i as f64));
    }
    let interpolated = |b: &[u8]| String::from_utf8_lossy(b).matches("/Interpolate true").count();
    for compress_images in [false, true] {
        for standard in [Standard::PdfX4, Standard::PdfA2b] {
            let opts = PdfOptions { standard, compress_images, ..Default::default() };
            let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap_or_else(|e| panic!("{standard:?}: {e:?}"));
            assert_eq!(interpolated(&r.bytes), 0, "{standard:?}, compress_images {compress_images}");
        }
        let plain = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { compress_images, ..Default::default() }).unwrap();
        // The TIFF goes through the decoded fallback, which never asked for interpolation,
        // unless it is re-encoded as JPEG.
        assert_eq!(interpolated(&plain.bytes), if compress_images { 5 } else { 4 }, "compress_images {compress_images}");
        assert!(check_pdfx4(&plain.bytes).iter().any(|i| i == "an image asks for interpolation"));
    }
    let tif = cmyk_tiff();
    let mut c = Document::new(&NewDocument::default());
    place(&mut c, "scan.tif", tif, (4.0, 2.0), (72.0, 72.0));
    assert_eq!(interpolated(&x4(&c).bytes), 0, "CMYK TIFF");
}

/// A 4 × 2 CMYK TIFF, 100% K.
fn cmyk_tiff() -> Vec<u8> {
    let mut b = Vec::new();
    tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut b))
        .unwrap()
        .write_image::<tiff::encoder::colortype::CMYK8>(4, 2, &[0u8, 0, 0, 255].repeat(8))
        .unwrap();
    b
}

/// The XMP states the trapping state as the document information does.
#[test]
fn xmp_states_trapped() {
    let r = x4(&Document::new(&NewDocument::default()));
    let pdf = craft_pdf::syntax::Pdf::new(r.bytes.clone()).unwrap();
    let xref = pdf.xref();
    let catalog = xref.get::<craft_pdf::syntax::object::Dict>(xref.root_id()).unwrap();
    let xmp = catalog.get::<craft_pdf::syntax::object::Stream>(b"Metadata").unwrap().decoded().unwrap().into_owned();
    let xmp = String::from_utf8_lossy(&xmp);
    assert!(xmp.contains("xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"") && xmp.contains("<pdf:Trapped>False</pdf:Trapped>"), "{xmp}");
    assert!(String::from_utf8_lossy(&r.bytes).contains("/Trapped/False"));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

/// `objects` (from 1) as a PDF 1.6 file with a classic cross-reference table and `trailer`.
fn assemble_x4(objects: &[&str], trailer: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.6\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n{trailer}\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    out
}

const NO_INTENT: &str = "no PDF/X output intent";
const NO_INFO: &str = "the document information doesn't name PDF/X-4";

/// The output intent and the document information are read as objects: whitespace between
/// tokens (as qpdf and Ghostscript write them) doesn't hide them.
#[test]
fn x4_checks_ignore_whitespace_between_tokens() {
    let pdf = assemble_x4(
        &[
            "<< /Type /Catalog /Pages 2 0 R /OutputIntents [ << /Type /OutputIntent /S /GTS_PDFX /DestOutputProfile 4 0 R >> ] >>",
            "<< /Type /Pages /Kids [ 3 0 R ] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 100 100 ] /TrimBox [ 0 0 100 100 ] >>",
            "<< /N 4 /Length 0 >>\nstream\n\nendstream",
            "<< /GTS_PDFXVersion (PDF/X-4) /Trapped /False >>",
        ],
        "<< /Size 6 /Root 1 0 R /Info 5 0 R >>",
    );
    let issues = check_pdfx4(&pdf);
    assert!(!issues.iter().any(|i| i == NO_INTENT || i == NO_INFO), "{issues:?}");
    // Without them, both are still reported.
    let bare = assemble_x4(
        &[
            "<< /Type /Catalog /Pages 2 0 R /OutputIntents [ << /Type /OutputIntent /S /GTS_PDFA1 >> ] >>",
            "<< /Type /Pages /Kids [ 3 0 R ] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 100 100 ] /TrimBox [ 0 0 100 100 ] >>",
            "<< /N 4 /Length 0 >>\nstream\n\nendstream",
            "<< /Title (/S/GTS_PDFX /GTS_PDFXVersion(PDF/X-4)) /GTS_PDFXVersion (PDF/X-3:2002) >>",
        ],
        "<< /Size 6 /Root 1 0 R /Info 5 0 R >>",
    );
    let issues = check_pdfx4(&bare);
    assert!(issues.iter().any(|i| i == NO_INTENT) && issues.iter().any(|i| i == NO_INFO), "{issues:?}");
}

const NO_XMP_VERSION: &str = "the XMP metadata doesn't name PDF/X-4";
const NO_XMP_DATE: &str = "the XMP metadata has no xmp:MetadataDate";
const PDFXID: &str = "http://www.npes.org/pdfx/ns/id/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";

/// The PDF/X-4 issues of a file whose catalog metadata is an XMP packet holding `description`.
fn xmp_issues(description: &str) -> Vec<String> {
    let packet = format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{description}</rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    );
    let metadata = format!("<</Type/Metadata/Subtype/XML/Length {}>>\nstream\n{packet}\nendstream", packet.len());
    check_pdfx4(&assemble_x4(
        &["<</Type/Catalog/Pages 2 0 R/Metadata 3 0 R>>", "<</Type/Pages/Kids[]/Count 0>>", &metadata],
        "<</Size 4/Root 1 0 R>>",
    ))
}

/// The XMP's PDF/X version and metadata date are found by namespace URI (#3144): declared on the
/// property itself, bound to another prefix, or written as attributes of `rdf:Description`.
#[test]
fn xmp_properties_are_found_by_namespace_whatever_the_prefix_or_form() {
    let date = "2026-01-02T03:04:05Z";
    let packets = [
        format!(
            "<rdf:Description rdf:about=\"\"><pdfxid:GTS_PDFXVersion xmlns:pdfxid=\"{PDFXID}\">PDF/X-4</pdfxid:GTS_PDFXVersion>\
             <xmp:MetadataDate xmlns:xmp=\"{XMP}\">{date}</xmp:MetadataDate></rdf:Description>"
        ),
        format!(
            "<rdf:Description rdf:about=\"\" xmlns:x4=\"{PDFXID}\" xmlns:meta=\"{XMP}\">\
             <x4:GTS_PDFXVersion>PDF/X-4</x4:GTS_PDFXVersion><meta:MetadataDate>{date}</meta:MetadataDate></rdf:Description>"
        ),
        format!(
            "<rdf:Description rdf:about=\"\" xmlns:pdfxid=\"{PDFXID}\" xmlns:xmp=\"{XMP}\" \
             pdfxid:GTS_PDFXVersion=\"PDF/X-4\" xmp:MetadataDate=\"{date}\"/>"
        ),
    ];
    for packet in packets {
        let issues = xmp_issues(&packet);
        assert!(!issues.iter().any(|i| i == NO_XMP_VERSION || i == NO_XMP_DATE), "{packet}: {issues:?}");
    }
}

/// A packet that names another PDF/X version, lacks the properties, uses their prefixes for
/// other namespaces, or isn't well-formed still fails.
#[test]
fn xmp_without_a_pdfx4_version_or_metadata_date_fails() {
    let packets = [
        format!(
            "<rdf:Description rdf:about=\"\" xmlns:pdfxid=\"{PDFXID}\"><pdfxid:GTS_PDFXVersion>PDF/X-1a:2003</pdfxid:GTS_PDFXVersion></rdf:Description>"
        ),
        "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:format>application/pdf</dc:format></rdf:Description>"
            .to_string(),
        "<rdf:Description rdf:about=\"\" xmlns:pdfxid=\"http://example.com/other/\" xmlns:xmp=\"http://example.com/xap/\">\
         <pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion><xmp:MetadataDate>2026-01-02T03:04:05Z</xmp:MetadataDate></rdf:Description>"
            .to_string(),
        // An undefined entity isn't dropped to make `PDF/X-4`.
        format!(
            "<rdf:Description rdf:about=\"\" xmlns:pdfxid=\"{PDFXID}\" xmlns:xmp=\"{XMP}\">\
             <pdfxid:GTS_PDFXVersion>PDF/X-&bogus;4</pdfxid:GTS_PDFXVersion><xmp:MetadataDate>2026-01-02T03:04:05Z</xmp:MetadataDate></rdf:Description>"
        ),
    ];
    for packet in packets {
        let issues = xmp_issues(&packet);
        assert!(issues.iter().any(|i| i == NO_XMP_VERSION) && issues.iter().any(|i| i == NO_XMP_DATE), "{packet}: {issues:?}");
    }
}

/// The output intent and the document information are found inside a compressed object stream,
/// through a cross-reference stream.
#[test]
fn x4_checks_read_object_streams() {
    let plain = [
        "<</Type/Catalog/Pages 2 0 R/OutputIntents[7 0 R]>>",
        "<</Type/Pages/Kids[3 0 R]/Count 1>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/TrimBox[0 0 100 100]>>",
        "<</N 4/Length 0>>\nstream\n\nendstream",
    ];
    let (info, intent) = ("<</GTS_PDFXVersion(PDF/X-4)/Trapped/False>>", "<</Type/OutputIntent/S/GTS_PDFX/DestOutputProfile 4 0 R>>");
    let mut out = b"%PDF-1.6\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in plain.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    // Object 5 is free; 6 and 7 live in object stream 8.
    let header = format!("6 0 7 {} ", info.len() + 1);
    let body = format!("{header}{info} {intent}");
    let objstm = out.len();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut z, body.as_bytes()).unwrap();
    let packed = z.finish().unwrap();
    out.extend_from_slice(
        format!("8 0 obj\n<</Type/ObjStm/N 2/First {}/Filter/FlateDecode/Length {}>>\nstream\n", header.len(), packed.len()).as_bytes(),
    );
    out.extend_from_slice(&packed);
    out.extend_from_slice(b"\nendstream\nendobj\n");
    let xref = out.len();
    let mut rows = Vec::new();
    let mut row = |kind: u8, field: usize, idx: u16| {
        rows.push(kind);
        rows.extend_from_slice(&u32::try_from(field).unwrap().to_be_bytes());
        rows.extend_from_slice(&idx.to_be_bytes());
    };
    row(0, 0, 65535);
    for off in &offsets {
        row(1, *off, 0);
    }
    row(0, 0, 0);
    row(2, 8, 0);
    row(2, 8, 1);
    row(1, objstm, 0);
    row(1, xref, 0);
    out.extend_from_slice(format!("9 0 obj\n<</Type/XRef/Size 10/W[1 4 2]/Root 1 0 R/Info 6 0 R/Length {}>>\nstream\n", rows.len()).as_bytes());
    out.extend_from_slice(&rows);
    out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    let issues = check_pdfx4(&out);
    assert!(!issues.iter().any(|i| i == NO_INTENT || i == NO_INFO), "{issues:?}");
}

/// #2947, #2948: the page boxes nest as PDF/X requires. The CropBox and the BleedBox lie within the MediaBox, the
/// TrimBox (or ArtBox) within the BleedBox and the MediaBox, and the CropBox, the visible page,
/// doesn't cut into the TrimBox. Boxes that agree to a hundredth of a point pass.
#[test]
fn page_boxes_must_nest() {
    let boxes = |entries: &str| -> Vec<String> {
        check_pdfx4(&tiny_pdf(entries, "")).into_iter().filter(|i| i.contains(" box") && !i.starts_with("every page")).collect()
    };
    // tiny_pdf's MediaBox is [0 0 100 100].
    assert_eq!(boxes("/BleedBox[0 0 100 100]/TrimBox[9 9 91 91]"), Vec::<String>::new());
    assert_eq!(boxes("/TrimBox[0 0 100.004 100]"), Vec::<String>::new(), "within a hundredth of a point");
    assert_eq!(boxes("/CropBox[0 0 100 100]/TrimBox[9 9 91 91]"), Vec::<String>::new());
    assert_eq!(boxes("/CropBox[30 30 60 60]/TrimBox[9 9 91 91]"), ["the crop box cuts into the trim box"]);
    assert_eq!(boxes("/CropBox[-10 -10 110 110]/TrimBox[9 9 91 91]"), ["the crop box extends past the media box"]);
    // A box past the media on one side can still be cut by the CropBox on another.
    assert_eq!(
        boxes("/CropBox[10 0 100 100]/TrimBox[5 0 105 100]"),
        ["the trim box extends past the media box", "the crop box cuts into the trim box"]
    );
    // A box wholly off the media is past it, and has nothing on it for the CropBox to cut.
    assert_eq!(boxes("/CropBox[0 0 90 100]/TrimBox[110 10 120 90]"), ["the trim box extends past the media box"]);
    // A box just past the media edge, within the hundredth of a point, is on it and can be cut.
    assert_eq!(boxes("/CropBox[0 0 90 100]/TrimBox[100.002 10 100.008 90]"), ["the crop box cuts into the trim box"]);
    // The hundredth of a point is in points: with /UserUnit 10 a user unit is ten of them.
    assert_eq!(boxes("/UserUnit 10/TrimBox[0 0 100.0005 100]"), Vec::<String>::new());
    assert_eq!(boxes("/UserUnit 10/TrimBox[0 0 100.005 100]"), ["the trim box extends past the media box"]);
    assert_eq!(boxes("/TrimBox[0 0 300 400]"), ["the trim box extends past the media box"]);
    assert_eq!(boxes("/BleedBox[0 0 300 400]/TrimBox[9 9 91 91]"), ["the bleed box extends past the media box"]);
    assert_eq!(boxes("/BleedBox[10 10 90 90]/TrimBox[9 9 91 91]"), ["the trim box extends past the bleed box"]);
    assert_eq!(boxes("/ArtBox[-5 0 50 50]"), ["the art box extends past the media box"]);
}

/// #3646: the nesting check counts a box as the trim check does. A box of five numbers is no
/// box, so a page with one is told it needs a trim box and nothing about where that box lies.
#[test]
fn boxes_that_are_not_rectangles_are_not_nested() {
    let issues = check_pdfx4(&tiny_pdf("/BleedBox[0 0 300 300 1]/TrimBox[0 0 300 300 1]", ""));
    assert!(issues.iter().any(|i| i == "every page needs a trim box"), "{issues:?}");
    assert!(!issues.iter().any(|i| i.contains("extends past") || i.contains("cuts into")), "{issues:?}");
}

/// A one-page PDF whose page dictionary (with `entries`) is in an object stream, found through a
/// cross-reference stream: as writers that use `/ObjStm` save it.
fn object_stream_pdf(entries: &str) -> Vec<u8> {
    // Spaced as many writers space it: the bytes then hold no `/Type/Page/`, as a compressed
    // object stream wouldn't either.
    let page = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] {entries} >>");
    let head = "3 0 ";
    let objstm = format!("<</Type/ObjStm/N 1/First {}/Length {}>>\nstream\n{head}{page}\nendstream", head.len(), head.len() + page.len() + 1);
    let mut out = b"%PDF-1.6\n".to_vec();
    let mut offsets = Vec::new();
    for (n, body) in [(1, "<</Type/Catalog/Pages 2 0 R>>".to_string()), (2, "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string()), (4, objstm)] {
        offsets.push((n, out.len()));
        out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    let xref_at = out.len();
    // W [1 4 2]: type, offset or object stream number, generation or index.
    let row = |t: u8, a: u32, b: u16| -> Vec<u8> { [vec![t], a.to_be_bytes().to_vec(), b.to_be_bytes().to_vec()].concat() };
    let at = |n: u32| offsets.iter().find(|(m, _)| *m == n).map_or(0, |(_, o)| *o as u32);
    let data = [row(0, 0, 65535), row(1, at(1), 0), row(1, at(2), 0), row(2, 4, 0), row(1, at(4), 0), row(1, xref_at as u32, 0)].concat();
    out.extend_from_slice(format!("5 0 obj\n<</Type/XRef/Size 6/W[1 4 2]/Root 1 0 R/Length {}>>\nstream\n", data.len()).as_bytes());
    out.extend_from_slice(&data);
    out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{xref_at}\n%%EOF\n").as_bytes());
    out
}

/// #2943: the trim check reads each page as an object, so a page with neither a TrimBox nor an
/// ArtBox fails wherever its dictionary is, an object stream included. A TrimBox or an ArtBox
/// passes.
#[test]
fn a_page_without_a_trim_box_fails_wherever_it_is_stored() {
    let trim = |pdf: &[u8]| check_pdfx4(pdf).iter().any(|i| i == "every page needs a trim box");
    assert_eq!(craft_pdf::syntax::Pdf::new(object_stream_pdf("").to_vec()).map(|p| p.pages().len()).ok(), Some(1), "the fixture reads");
    assert!(trim(&object_stream_pdf("")), "in an object stream");
    assert!(!trim(&object_stream_pdf("/TrimBox[5 5 95 95]")));
    assert!(!trim(&object_stream_pdf("/ArtBox[5 5 95 95]")), "an ArtBox will do");
    assert!(trim(&object_stream_pdf("/ArtBox null")), "a null box is no box");
    assert!(trim(&tiny_pdf("/TrimBox null", "")), "a null box is no box");
    assert!(trim(&tiny_pdf("/TrimBox 5", "")), "nor is a number");
    assert!(trim(&tiny_pdf("/TrimBox[5 5 95 95 100]", "")), "nor five numbers");
    assert!(trim(&tiny_pdf("/TrimBox[5 5 95 /x]", "")), "nor three numbers and a name");
    assert!(trim(&tiny_pdf("", "")));
    assert!(!trim(&tiny_pdf("/TrimBox[5 5 95 95]", "")));
}

#[test]
fn interpolation_is_an_image_setting_even_with_comments_or_inline_abbreviations() {
    let flagged = |pdf: &[u8]| check_pdfx4(pdf).iter().any(|issue| issue.contains("interpolation"));
    let image = tiny_pdf_with(
        "/Resources<</XObject<</Im 6 0 R>>>>",
        "/Im Do",
        "<</Subtype /Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Interpolate % comment\n true/Length 1>>\nstream\nx\nendstream",
    );
    assert!(flagged(&image));
    let inline = tiny_pdf("/Resources<<>>", "q BI /W 1 /H 1 /CS /G /BPC 8 /I true /F /AHx ID 80> EI Q");
    assert!(flagged(&inline));
    assert!(!flagged(&tiny_pdf("/Resources<<>>", "% /Interpolate true\nq Q")));
}

#[test]
fn interpolation_is_checked_in_type3_glyphs() {
    let text = "BT /Glyphs 12 Tf (a) Tj ET";
    let glyph = "10 0 d0 /Im Do";
    for interpolate in [false, true] {
        let pdf = assemble_x4(
            &[
                "<</Type/Catalog/Pages 2 0 R>>",
                "<</Type/Pages/Kids[3 0 R]/Count 1>>",
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Font<</Glyphs 5 0 R>>>>/Contents 4 0 R>>",
                &format!("<</Length {}>>\nstream\n{text}\nendstream", text.len()),
                "<</Type/Font/Subtype /Type3/FontBBox[0 0 10 10]/FontMatrix[0.1 0 0 0.1 0 0]/CharProcs<</a 6 0 R>>/Encoding<</Differences[97/a]>>/FirstChar 97/LastChar 97/Widths[10]/Resources<</XObject<</Im 7 0 R>>>>>>",
                &format!("<</Length {}>>\nstream\n{glyph}\nendstream", glyph.len()),
                &format!(
                    "<</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Interpolate {interpolate}/Length 1>>\nstream\nx\nendstream"
                ),
            ],
            "<</Size 8/Root 1 0 R>>",
        );
        let issues = check_pdfx4(&pdf);
        assert!(issues.iter().any(|issue| issue.contains("Type 3 fonts")));
        assert_eq!(issues.iter().any(|issue| issue.contains("asks for interpolation")), interpolate);
    }
}

#[test]
fn interpolation_revisits_shared_form_at_shallower_glyph_depth() {
    let prefix = super::MAX_DEPTH - 3;
    let first_branch = prefix + 5;
    let form = |resources: &str, content: &str| {
        format!("<</Subtype/Form/BBox[0 0 10 10]/Resources<<{resources}>>/Length {}>>\nstream\n{content}\nendstream", content.len())
    };
    let glyph_text = "BT /Glyphs 12 Tf (a) Tj ET";
    for (branches, found) in [("/Deep Do".into(), false), (format!("/Deep Do {glyph_text}"), true), (format!("{glyph_text} /Deep Do"), true)] {
        // Generate both paths from scratch. Two form resource layers on the deep path
        // match the font and glyph layers on the shallow path, which adds only one
        // level of scan depth before the shared form.
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Count 1/Kids[3 0 R]>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</Next 5 0 R>>>>/Contents 4 0 R>>".into(),
            "<</Length 8>>\nstream\n/Next Do\nendstream".into(),
        ];
        for id in 5..first_branch - 1 {
            objects.push(form(&format!("/XObject<</Next {} 0 R>>", id + 1), "/Next Do"));
        }
        let deep = first_branch;
        let inner = deep + 1;
        let font = inner + 1;
        let glyph = font + 1;
        let shared = glyph + 1;
        let leaf = shared + 1;
        let image = leaf + 1;
        let outer_resources = format!("/XObject<</Next {inner} 0 R>>");
        let inner_resources = format!("/XObject<</Shared {shared} 0 R>>");
        let glyph_content = "10 0 d0 /Shared Do";
        objects.extend([
            form(&format!("/XObject<</Deep {deep} 0 R>>/Font<</Glyphs {font} 0 R>>"), &branches),
            form(&outer_resources, "/Next Do"),
            form(&inner_resources, "/Shared Do"),
            format!("<</Type/Font/Subtype/Type3/FontBBox[0 0 10 10]/FontMatrix[0.1 0 0 0.1 0 0]/CharProcs<</a {glyph} 0 R>>/Encoding<</Differences[97/a]>>/FirstChar 97/LastChar 97/Widths[10]/Resources<<{outer_resources}>>>>"),
            format!("<</Resources<<{inner_resources}>>/Length {}>>\nstream\n{glyph_content}\nendstream", glyph_content.len()),
            form(&format!("/XObject<</Leaf {leaf} 0 R>>"), "/Leaf Do"),
            form(&format!("/XObject<</Im {image} 0 R>>"), "/Im Do"),
            "<</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Interpolate true/Length 1>>\nstream\nx\nendstream".into(),
        ]);
        let pdf = assemble_x4(&objects.iter().map(String::as_str).collect::<Vec<_>>(), &format!("<</Size {}/Root 1 0 R>>", objects.len() + 1));
        let issues = check_pdfx4(&pdf);
        assert_eq!(issues.iter().any(|issue| issue.contains("asks for interpolation")), found, "{branches}: {issues:?}");
        assert_eq!(issues.iter().any(|issue| issue.contains("interpolation") && issue.contains("incomplete")), !found, "{branches}: {issues:?}");
    }
}

#[test]
fn encryption_is_a_trailer_entry_not_page_text() {
    let encrypted = |pdf: &[u8]| check_pdfx4(pdf).iter().any(|issue| issue.contains("encrypted"));
    assert!(!encrypted(&tiny_pdf("/Resources<<>>", "% /Encrypt\nq Q")));
    let objects = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Count 0/Kids[]>>", "<<>>"];
    assert!(!encrypted(&assemble_x4(&objects, "<</Size 4/Root 1 0 R/Encrypt null>>")));
    assert!(encrypted(&assemble_x4(&objects, "<</Size 4/Root 1 0 R/Encrypt 3 0 R>>")));
}

#[test]
fn destination_profile_must_resolve_to_a_stream() {
    for (profile, missing) in [("null", true), ("99 0 R", true), ("<</N 4>>", true), ("4 0 R", false)] {
        let pdf = assemble_x4(
            &[
                &format!("<</Type/Catalog/Pages 2 0 R/OutputIntents[<</S/GTS_PDFX/DestOutputProfile {profile}>>]>>"),
                "<</Type/Pages/Kids[3 0 R]/Count 1>>",
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]>>",
                "<</N 4/Length 3>>\nstream\nicc\nendstream",
            ],
            "<</Size 5/Root 1 0 R>>",
        );
        assert_eq!(check_pdfx4(&pdf).iter().any(|issue| issue.contains("no destination profile")), missing, "{profile}");
    }
}

#[test]
fn interpolation_reports_incomplete_checks_when_nested_forms_exceed_the_limit() {
    // A generated chain of forms, with one interpolated grey image at the bottom.
    let limit = super::MAX_DEPTH;
    // At one past the limit the last form is skipped unless the page also draws
    // it directly. Both paint orders must give the same preflight result.
    for (depth, content, leaf_resources, found, complete) in [
        (limit, "/X Do", None, true, true),
        (limit + 1, "/X Do", None, false, false),
        (limit + 1, "/X Do /Leaf Do", None, true, true),
        (limit + 1, "/Leaf Do /X Do", None, true, true),
        // Drawing the leaf directly cannot resolve a skipped parent.
        (limit + 2, "/X Do /Leaf Do", None, true, false),
        // The leaf inherits /Im from the last parent. The page has no /Im,
        // so the direct call cannot vouch for the skipped image.
        (limit + 1, "/X Do /Leaf Do", Some(""), false, false),
        (limit + 1, "/Leaf Do /X Do", Some(""), false, false),
        // A resources dictionary can still fall back to the caller for a missing name.
        (limit + 1, "/X Do /Leaf Do", Some("/Resources<<>>"), false, false),
        (limit + 1, "/Leaf Do /X Do", Some("/Resources<<>>"), false, false),
        (limit + 1, "/X Do /Leaf Do", Some("/Resources<</XObject<</Other 5 0 R>>>>"), false, false),
        (limit + 1, "/Leaf Do /X Do", Some("/Resources<</XObject<</Other 5 0 R>>>>"), false, false),
    ] {
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Count 1/Kids[3 0 R]>>".into(),
            format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</X 5 0 R/Leaf {} 0 R>>>>/Contents 4 0 R>>", depth + 4),
            format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
        ];
        for i in 0..depth {
            objects.push(format!("<</Subtype/Form/BBox[0 0 10 10]/Resources<</XObject<</X {} 0 R>>>>/Length 5>>\nstream\n/X Do\nendstream", i + 6));
        }
        if let Some(resources) = leaf_resources {
            objects[depth + 2] = format!(
                "<</Subtype/Form/BBox[0 0 10 10]/Resources<</XObject<</X {} 0 R/Im {} 0 R>>>>/Length 5>>\nstream\n/X Do\nendstream",
                depth + 4,
                depth + 5
            );
            objects[depth + 3] = format!("<</Subtype/Form/BBox[0 0 10 10]{resources}/Length 6>>\nstream\n/Im Do\nendstream");
        }
        objects.push(
            "<</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Interpolate true/Length 1>>\nstream\nx\nendstream".into(),
        );
        let pdf = assemble_x4(&objects.iter().map(String::as_str).collect::<Vec<_>>(), &format!("<</Size {}/Root 1 0 R>>", objects.len() + 1));
        let issues = check_pdfx4(&pdf);
        assert_eq!(issues.iter().any(|i| i.contains("asks for interpolation")), found, "{content}: {issues:?}");
        assert_eq!(issues.iter().any(|i| i.contains("interpolation") && i.contains("incomplete")), !complete, "{content}: {issues:?}");
    }
}

#[test]
fn shared_form_uses_each_callers_image_resources() {
    // The same /Im name in the shared form paints a different image under each parent.
    for content in ["/A Do /B Do", "/B Do /A Do", "/A Do /A Do"] {
        let pdf = assemble_x4(
            &[
                "<</Type/Catalog/Pages 2 0 R/OutputIntents[<</S/GTS_PDFX/DestOutputProfile 4 0 R>>]>>",
                "<</Type/Pages/Count 1/Kids[3 0 R]>>",
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</A 6 0 R/B 7 0 R>>>>/Contents 5 0 R>>",
                "<</N 4/Length 3>>\nstream\nicc\nendstream",
                &format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
                "<</Subtype/Form/BBox[0 0 10 10]/Resources<</XObject<</S 8 0 R/Im 9 0 R>>>>/Length 5>>\nstream\n/S Do\nendstream",
                "<</Subtype/Form/BBox[0 0 10 10]/Resources<</XObject<</S 8 0 R/Im 10 0 R>>>>/Length 5>>\nstream\n/S Do\nendstream",
                "<</Subtype/Form/BBox[0 0 10 10]/Length 6>>\nstream\n/Im Do\nendstream",
                "<</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Length 1>>\nstream\nx\nendstream",
                "<</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceRGB/BitsPerComponent 8/Interpolate true/Length 3>>\nstream\nrgb\nendstream",
            ],
            "<</Size 11/Root 1 0 R>>",
        );
        let issues = check_pdfx4(&pdf);
        let draws_rgb = content.contains("/B");
        assert_eq!(issues.iter().any(|i| i.contains("asks for interpolation")), draws_rgb, "{content}: {issues:?}");
        assert_eq!(issues.iter().any(|i| i.contains("an RGB image")), draws_rgb, "{content}: {issues:?}");
    }
}

#[test]
fn equivalent_form_scopes_do_not_exhaust_the_interpolation_scan() {
    // Two sibling forms at every level share the same two children. Counting each
    // path separately would exhaust the context budget before the page is complete.
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Count 1/Kids[3 0 R]>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</A 5 0 R/B 6 0 R>>>>/Contents 4 0 R>>".into(),
        "<</Length 11>>\nstream\n/A Do /B Do\nendstream".into(),
    ];
    for level in 0..super::MAX_DEPTH {
        let next = objects.len() + 3;
        let (names, draw) = if level + 1 == super::MAX_DEPTH {
            (format!("/Im {next} 0 R"), "/Im Do")
        } else {
            (format!("/A {next} 0 R/B {} 0 R", next + 1), "/A Do /B Do")
        };
        let form = format!("<</Subtype/Form/BBox[0 0 10 10]/Resources<</XObject<<{names}>>>>/Length {}>>\nstream\n{draw}\nendstream", draw.len());
        objects.extend([form.clone(), form]);
    }
    objects
        .push("<</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Interpolate true/Length 1>>\nstream\nx\nendstream".into());
    let bytes = assemble_x4(&objects.iter().map(String::as_str).collect::<Vec<_>>(), &format!("<</Size {}/Root 1 0 R>>", objects.len() + 1));
    let pdf = craft_pdf::syntax::Pdf::new(bytes).unwrap();
    let (interpolation, _, issues) = super::content_issues(Some(&pdf));
    assert!(interpolation);
    assert!(issues.is_empty(), "{issues:?}");
}
