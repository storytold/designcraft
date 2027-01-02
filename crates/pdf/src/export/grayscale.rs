use super::krilla::image::ImageColorspace;
use super::page_images::{PageImage, page_images_pdf};
use super::{PdfError, Result};

/// A grayscale PDF page in points and an 8-bit luma raster in top-to-bottom order.
pub struct GrayPage {
    pub points: (f32, f32),
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

/// Assemble neutral page images into a print PDF. Pull rasters in page order and stop at the first error.
pub fn gray_pdf(pages: impl IntoIterator<Item = Result<GrayPage>>, title: &str) -> Result<Vec<u8>> {
    let pages = pages.into_iter().map(|page| {
        let GrayPage { points, size: (w, h), pixels } = page?;
        if w == 0 || h == 0 || (w as usize).checked_mul(h as usize) != Some(pixels.len()) {
            return Err(PdfError::Write("a gray page's pixels do not match its size".into()));
        }
        // Equal sRGB channels give neutral output in the queue's PDF filters and viewers.
        let samples = pixels.into_iter().flat_map(|v| [v, v, v]).collect();
        Ok(PageImage { points, size: (w, h), space: ImageColorspace::Rgb, samples })
    });
    page_images_pdf(pages, title)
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
