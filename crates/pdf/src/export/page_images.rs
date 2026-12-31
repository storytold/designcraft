//! Print PDFs whose pages are pictures: one opaque 8-bit raster filling each page.

use std::sync::Arc;

use super::krilla::image::{BitsPerComponent, CustomImage, ImageColorspace};
use super::{Image, Metadata, PageSettings, PdfError, Result, Size, Writer, krilla, write};

/// One page of a picture PDF: its size in points and its pixels, top row first. `samples` holds
/// the interleaved 8-bit components of `space` (device colour).
pub(super) struct PageImage {
    pub(super) points: (f32, f32),
    pub(super) size: (u32, u32),
    pub(super) space: ImageColorspace,
    pub(super) samples: Vec<u8>,
}

#[derive(Clone, Hash)]
struct Opaque {
    size: (u32, u32),
    space: ImageColorspace,
    samples: Arc<Vec<u8>>,
}

impl CustomImage for Opaque {
    fn color_channel(&self) -> &[u8] {
        &self.samples
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        None
    }
    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }
    fn color_space(&self) -> ImageColorspace {
        self.space
    }
}

/// Assemble page images into a print PDF. Pull rasters in page order and stop at the first error.
pub(super) fn page_images_pdf(pages: impl IntoIterator<Item = Result<PageImage>>, title: &str) -> Result<Vec<u8>> {
    write::guard(|| {
        let metadata = Metadata { creator: "DesignCraft".into(), producer: "DesignCraft".into(), title: Some(title.into()), ..Default::default() };
        let mut writer = Writer::new(krilla::SerializeSettings::default(), metadata);
        let mut pages = pages.into_iter().peekable();
        if pages.peek().is_none() {
            return Err(PdfError::NoPages);
        }
        for page in pages {
            let PageImage { points: (width, height), size, space, samples } = page?;
            if size.0 == 0 || size.1 == 0 {
                return Err(PdfError::Write("a page image has no pixels".into()));
            }
            let points = Size::from_wh(width, height).ok_or(PdfError::NoPages)?;
            // `from_custom` refuses samples that do not match the size.
            let image = Image::from_custom(Opaque { size, space, samples: Arc::new(samples) }, false)
                .map_err(|e| PdfError::Write(format!("a page image can't be written: {e}")))?;
            let mut page = writer.document_mut().start_page_with(PageSettings::new(points));
            let mut surface = page.surface();
            surface.draw_image(image, points);
            surface.finish();
            page.finish();
        }
        writer.finish().map_err(PdfError::from)
    })
}
