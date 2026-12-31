//! [`check_colors`], remembered: it prepares the CMYK profile the file would name, which takes about a tenth of a second,
//! and the Print dialog's Summary asks at every repaint.

use std::sync::{Mutex, PoisonError};

use craft_pdf::write;
use designcraft_color::cms::{self, Cms, ColorSettings};
use designcraft_doc::Document;

use super::pipeline::{ColorRequest, color_output};
use crate::{PdfOptions, Result};

/// The most checks remembered.
const REMEMBERED: usize = 8;

/// One check with all it depends on.
struct Checked {
    /// [`cms::generation`]: the same names stand for the same profiles.
    generation: u64,
    settings: ColorSettings,
    request: ColorRequest,
    answer: Result<()>,
}

/// The last checks, oldest first.
struct Checks(Mutex<Vec<Checked>>);

impl Checks {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn check(&self, generation: u64, cms: &Cms, request: ColorRequest) -> Result<()> {
        let list = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |c: &&Checked| c.generation == generation && c.request == request && c.settings == *cms.settings();
        if let Some(known) = list().iter().find(same) {
            return known.answer.clone();
        }
        let answer = write::guard(|| color_output(&request, cms, &mut Vec::new()).map(drop));
        let mut list = list();
        if list.len() >= REMEMBERED {
            list.remove(0);
        }
        list.push(Checked { generation, settings: cms.settings().clone(), request, answer: answer.clone() });
        answer
    }
}

/// Refuses what [`super::export_pdf_with_report`] refuses about the colours of `doc` with `opts`, in the same words, without
/// exporting.
pub fn check_colors(doc: &Document, opts: &PdfOptions) -> Result<()> {
    static CHECKS: Checks = Checks::new();
    // Read before the profiles: an answer from a profile registered meanwhile stands under the older number, which no later
    // check has.
    let generation = cms::generation();
    CHECKS.check(generation, &cms::for_document(&doc.color_profiles), ColorRequest::of(doc, opts))
}

#[cfg(test)]
mod tests {
    use designcraft_doc::{BlendSpace, build::NewDocument};

    use super::*;
    use crate::{ColorConversion, OutputSettings, Standard};

    fn known(checks: &Checks) -> usize {
        checks.0.lock().unwrap().len()
    }

    /// Every check is made once, and again when anything it depends on is another: the standard, the output, the document's
    /// blend space, the colour settings or the profiles.
    #[test]
    fn a_check_is_made_once_for_what_it_depends_on() {
        let checks = Checks::new();
        let fogra39 = Cms::default();
        let generic = Cms::new(&ColorSettings { cmyk: cms::GENERIC_CMYK.into(), ..Default::default() }).unwrap();
        let (mut rgb, mut cmyk) = (Document::new(&NewDocument::default()), Document::new(&NewDocument::default()));
        rgb.settings.blend_space = BlendSpace::Rgb;
        cmyk.settings.blend_space = BlendSpace::Cmyk;
        let plain = PdfOptions::default();
        let x1a = PdfOptions { standard: Standard::PdfX1a, ..Default::default() };
        let into = |destination: &str| PdfOptions {
            output: OutputSettings { conversion: ColorConversion::Destination, destination: destination.into(), ..Default::default() },
            ..Default::default()
        };
        let cases = [
            (1, &fogra39, &rgb, plain.clone(), None),
            (1, &fogra39, &cmyk, plain, None),
            (1, &fogra39, &cmyk, x1a.clone(), None),
            (1, &generic, &cmyk, x1a.clone(), Some("ICC v")),
            (1, &fogra39, &cmyk, into("No Such Press"), Some("No Such Press")),
            (1, &fogra39, &cmyk, into(cms::GENERIC_CMYK), None),
            (2, &fogra39, &cmyk, into(cms::GENERIC_CMYK), None),
        ];
        for (at, (generation, cms, doc, opts, refused)) in cases.iter().enumerate() {
            for _ in 0..2 {
                let answer = checks.check(*generation, cms, ColorRequest::of(doc, opts));
                match (&answer, refused) {
                    (Ok(()), None) => {}
                    (Err(why), Some(says)) => assert!(why.to_string().contains(says), "{at}: {why}"),
                    _ => panic!("{at}: {answer:?}"),
                }
                assert_eq!(known(&checks), at + 1, "case {at} is made once");
            }
        }
        for generation in 3..30 {
            checks.check(generation, &fogra39, ColorRequest::of(&rgb, &x1a)).unwrap();
        }
        assert_eq!(known(&checks), REMEMBERED);
    }

    /// A name that comes to stand for another profile is checked again.
    #[test]
    fn a_profile_registered_later_counts() {
        let name = "Color check press";
        let opts = PdfOptions {
            output: OutputSettings { conversion: ColorConversion::Destination, destination: name.into(), ..Default::default() },
            ..Default::default()
        };
        let doc = Document::new(&NewDocument::default());
        for _ in 0..2 {
            assert!(check_colors(&doc, &opts).unwrap_err().to_string().contains(name));
        }
        cms::register_icc(craft_cms::builtin::COATED_FOGRA39_ICC, Some(name.into())).unwrap();
        check_colors(&doc, &opts).unwrap();
    }
}
