use super::{Image, Metadata, PageSettings, PdfError, Result, Size, Writer, krilla, write};

/// A grayscale PDF page in points and an 8-bit luma raster in top-to-bottom order.
pub struct GrayPage {
    pub points: (f32, f32),
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

/// Assemble neutral page images into a print PDF. Pull rasters in page order and stop at the first error.
pub fn gray_pdf(pages: impl IntoIterator<Item = Result<GrayPage>>, title: &str) -> Result<Vec<u8>> {
    write::guard(|| {
        let metadata = Metadata { creator: "DesignCraft".into(), producer: "DesignCraft".into(), title: Some(title.into()), ..Default::default() };
        let mut writer = Writer::new(krilla::SerializeSettings::default(), metadata);
        let mut pages = pages.into_iter().peekable();
        if pages.peek().is_none() {
            return Err(PdfError::NoPages);
        }
        for page in pages {
            let GrayPage { points: (width, height), size: (w, h), pixels } = page?;
            if w == 0 || h == 0 || (w as usize).checked_mul(h as usize) != Some(pixels.len()) {
                return Err(PdfError::Write("a gray page's pixels do not match its size".into()));
            }
            let size = Size::from_wh(width, height).ok_or(PdfError::NoPages)?;
            // Equal sRGB channels give neutral output in the queue's PDF filters and viewers.
            let rgba = pixels.into_iter().flat_map(|v| [v, v, v, 255]).collect();
            let mut page = writer.document_mut().start_page_with(PageSettings::new(size));
            let mut surface = page.surface();
            surface.draw_image(Image::from_rgba8(rgba, w, h), size);
            surface.finish();
            page.finish();
        }
        writer.finish().map_err(PdfError::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gray_pdf_needs_at_least_one_page() {
        let none: Vec<Result<GrayPage>> = Vec::new();
        assert!(matches!(gray_pdf(none, "Empty"), Err(PdfError::NoPages)));
    }

    #[test]
    fn a_gray_page_whose_pixels_do_not_match_its_size_is_refused() {
        let short = GrayPage { points: (10.0, 10.0), size: (2, 2), pixels: vec![0; 3] };
        assert!(matches!(gray_pdf([Ok(short)], "Short"), Err(PdfError::Write(_))));
        let no_width = GrayPage { points: (10.0, 10.0), size: (0, 2), pixels: Vec::new() };
        assert!(matches!(gray_pdf([Ok(no_width)], "No width"), Err(PdfError::Write(_))));
    }
}
