//! The PDF of a job's sheets of paper, each with the parts of the job's pages [`plan_sheets`](super::plan_sheets) put on it.

use std::sync::Arc;

use super::super::common::{tf, to_path};
use super::super::krilla::color::luma;
use super::super::krilla::pdf::{Pdf, PdfDocument};
use super::super::{FillRule, Metadata, PageSettings, PdfError, Result, Size, Stroke, Writer, krilla, write};
use super::plan::{Cell, PageBox, SheetPlan};
use designcraft_geom::kurbo::Shape as _;

/// The weight in points of the line around a thumbnail.
const OUTLINE: f32 = 0.25;

/// The sheets of `plan` in a PDF titled `title`. `pages` are the pages of `pdf` as they were planned with. Each is carried
/// over as it is, vectors and pictures alike, and written once, however many sheets show a part of it; its links and form
/// fields are not.
pub fn export_sheets(pdf: Vec<u8>, pages: &[PageBox], plan: &SheetPlan, title: &str) -> Result<Vec<u8>> {
    write::guard(|| {
        if plan.sheets.is_empty() {
            return Err(PdfError::NoPages);
        }
        let variant = crate::optional_content::prepare(&Arc::new(pdf), None)?;
        let source = Pdf::new(variant.data).map_err(|e| PdfError::Write(format!("{e:?}")))?;
        let count = source.pages().len();
        if count != pages.len() {
            return Err(PdfError::Write(format!("{} pages were planned and the PDF has {count}", pages.len())));
        }
        let source = PdfDocument::new(Arc::new(source));
        let metadata = Metadata { creator: "DesignCraft".into(), producer: "DesignCraft".into(), title: Some(title.into()), ..Default::default() };
        let mut writer = Writer::new(krilla::SerializeSettings::default(), metadata);
        let out = writer.document_mut();
        for sheet in &plan.sheets {
            let size = Size::from_wh(sheet.size[0] as f32, sheet.size[1] as f32).ok_or(PdfError::NoPages)?;
            let mut page = out.start_page_with(PageSettings::new(size));
            let mut surface = page.surface();
            for cell in &sheet.cells {
                let shown = pages.get(cell.page).ok_or(PdfError::BadPage(cell.page.saturating_add(1)))?;
                draw(&mut surface, &source, shown, cell)?;
            }
            surface.finish();
            page.finish();
        }
        let bytes = writer.finish().map_err(PdfError::from)?;
        if variant.has_optional_content { crate::optional_content::register(&bytes) } else { Ok(bytes) }
    })
}

fn draw(surface: &mut krilla::surface::Surface<'_>, source: &PdfDocument, page: &PageBox, cell: &Cell) -> Result<()> {
    let size = Size::from_wh(page.size[0] as f32, page.size[1] as f32).ok_or(PdfError::NoPages)?;
    // The clip is on the sheet, the matrix leads there from the page.
    let Some(clip) = to_path(&cell.clip.to_path(0.1)) else { return Ok(()) };
    surface.push_clip_path(&clip, &FillRule::NonZero);
    surface.push_transform(&tf(cell.matrix));
    surface.draw_pdf_page(source, size, cell.page);
    surface.pop();
    surface.pop();
    if let Some(outline) = cell.outline.and_then(|outline| to_path(&outline.to_path(0.1))) {
        surface.set_fill(None);
        surface.set_stroke(Some(Stroke { paint: luma::Color::new(0).into(), width: OUTLINE, ..Default::default() }));
        surface.draw_path(&outline);
        surface.set_stroke(None);
    }
    Ok(())
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "write_tests.rs"]
mod tests;
