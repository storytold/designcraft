//! The PDF a print job sends in its colours, and what the command reports of them.

use std::sync::Arc;

use designcraft_color::Color;
use designcraft_doc::Document;
use designcraft_pdf::{ColorConversion, PdfOptions, Standard};
use serde_json::{Value, json};

use super::super::paper::SheetKeys;
use super::{ColorMode, ColorPlan, PageColors, Pictures, with_all_spots};
use crate::{Result, Session};

impl ColorPlan {
    /// The black text is drawn in with these PDF options, if any: the K ink, or RGB black where the
    /// pages end up RGB or grey, as colours or as pictures. K alone shows there as a dark grey. PDF/X-1a
    /// holds no RGB, so pages rendered from it have the text in all four inks, the darkest it can hold;
    /// no press prints them. Pages made from plates take the K ink always, which prints on one plate and
    /// overprints.
    fn text_black(&self, opts: &PdfOptions) -> Option<Color> {
        let black = match (self.sent.pictures, &self.sent.pages) {
            _ if self.from_plates => Color::cmyk(0.0, 0.0, 0.0, 1.0),
            (Some(_), _) if opts.standard == Standard::PdfX1a => Color::cmyk(1.0, 1.0, 1.0, 1.0),
            (Some(_), _) | (None, PageColors::Srgb) => Color::rgb(0.0, 0.0, 0.0),
            (None, _) => Color::cmyk(0.0, 0.0, 0.0, 1.0),
        };
        self.text_as_black.then_some(black)
    }

    /// `doc` with the inks this job prints. A composite device has no spot plates: spots print as
    /// process colour in Composite CMYK, except where the pages are made from their plates.
    pub(crate) fn document(&self, doc: &Arc<Document>) -> Arc<Document> {
        with_all_spots(doc, self.composite_cmyk() || self.all_spots(doc))
    }

    /// The job's PDF of `doc` for params `p` ([`Self::apply`]'s), with `ink_name_room` for the names of its plates' inks
    /// ([`PdfOptions::ink_name_room`](designcraft_pdf::PdfOptions)). Guides have no plate to print on.
    pub(crate) fn export(&self, s: &Session, doc: &Arc<Document>, p: &Value, ink_name_room: f64) -> Result<designcraft_pdf::ExportReport> {
        let doc = self.document(doc);
        // Pages drawn onto sheets leave their form fields behind, so the frames show their text themselves.
        let on_sheets = SheetKeys::parse("file.print", p)?.active();
        crate::cmd::export::pdf_report_with(s, &doc, &s.cache, p, |opts| {
            opts.text_black = self.text_black(opts);
            opts.form_fields = !on_sheets;
            opts.field_text = self.sent.pictures.is_some();
            opts.ink_shadows = self.from_plates;
            opts.ink_name_room = ink_name_room;
            if self.mode == ColorMode::Separations {
                opts.guides = Default::default();
            }
        })
    }

    /// The job's colours as `file.print` reports them: `writtenAs`, what the sent file's colours are
    /// written as, with the profile they are in (`destination`, null for the document's own colours and
    /// for grey) and whether they were converted into it.
    pub(crate) fn describe(&self, doc: &Document) -> Value {
        let written_as = match (self.sent.pictures, &self.sent.pages) {
            (Some(Pictures::Gray), _) => "grayPictures",
            (Some(Pictures::Rgb | Pictures::Proof), _) => "rgbPictures",
            (Some(Pictures::Cmyk), _) => "cmykPictures",
            (Some(Pictures::Plates), _) => "plates",
            (None, PageColors::Document) => "document",
            (None, PageColors::Srgb) => "srgb",
            (None, PageColors::Cmyk(_)) => "cmyk",
        };
        let destination = self.sent.profile(doc);
        let conversion = match (&destination, self.sent.preserved) {
            (None, _) => ColorConversion::None,
            (Some(_), Some(_)) => ColorConversion::PreserveNumbers,
            (Some(_), None) => ColorConversion::Destination,
        };
        json!({
            "mode": self.mode.id(),
            "handling": self.handling.id(),
            "writtenAs": written_as,
            "destination": destination,
            "conversion": conversion.id(),
            "textAsBlack": self.text_as_black,
        })
    }
}
