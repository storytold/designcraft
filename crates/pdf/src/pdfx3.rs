//! PDF/X-3:2002 (ISO 15930-3): the page content of PDF/X-1a, identified as PDF/X-3.
//!
//! PDF/X-3 allows everything PDF/X-1a does and adds colour with an ICC profile, which this export
//! never needs: craft-prepress has converted the colour to the output condition. What differs is
//! the identification and the PDF version, 1.3 instead of 1.4. The flattened file has nothing PDF
//! 1.3 lacks (no transparency, object streams or JBIG2 images), so the version is only its header.
//!
//! The output intent is PDF/X-1a's too: a registered printing condition (Coated FOGRA39, the
//! default) is named without a profile, which PDF/X-3 allows as every color is in that condition;
//! any other condition keeps its ICC v2 profile in the file.

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Array, Dict, Name, Object, Stream, String as PdfString};

use crate::PdfError;
use crate::pdfx1a::PageGraphics;
use crate::transitions::{Xref, find, object};

/// What PDF/X-3:2002 writes as `GTS_PDFXVersion`.
const X3_VERSION: &[u8] = b"PDF/X-3:2002";
/// The entry in the document information as PDF/X-1a:2003 and as PDF/X-3:2002 write it: the same
/// length, so the file is edited in place and its cross-reference table stays right. The key is
/// part of it: a title can hold the version's name.
const X1_INFO: &[u8] = b"/GTS_PDFXVersion(PDF/X-1:2003)";
const X3_INFO: &[u8] = b"/GTS_PDFXVersion(PDF/X-3:2002)";
/// The same in the XMP, whatever the namespace prefix. (XMP text can't hold a bare `>` here: the
/// writers escape it.)
const X1_XMP: &[u8] = b"GTS_PDFXVersion>PDF/X-1:2003</";
const X3_XMP: &[u8] = b"GTS_PDFXVersion>PDF/X-3:2002</";
/// PDF/X-3 has no conformance level. Its entry's place holds the application's name, which
/// craft-prepress doesn't write.
const X1_CONFORMANCE: &[u8] = b"/GTS_PDFXConformance(PDF/X-1a:2003)";
const X3_CREATOR: &[u8] = b"/Creator(DesignCraft)              ";
const X1_CONFORMANCE_XMP: &[u8] = b"<pdfx:GTS_PDFXConformance>PDF/X-1a:2003</pdfx:GTS_PDFXConformance>";

/// The PDF/X-3:2002 file for `pdf`, the PDF/X-4 print file: flattened and checked as PDF/X-1a,
/// then identified as PDF/X-3.
pub(crate) fn flatten_x3(pdf: &[u8], dpi: f32, pages: &[PageGraphics], warnings: &mut Vec<String>) -> crate::Result<Vec<u8>> {
    let (bytes, findings) = craft_prepress::pdfx1a::flatten_x1a(pdf, dpi, pages).map_err(|e| PdfError::Write(in_x3_words(&e)))?;
    warnings.extend(findings.iter().map(|w| in_x3_words(w)));
    identify(bytes).ok_or_else(|| PdfError::Write("PDF/X-3: the flattened file couldn't be identified as PDF/X-3:2002".into()))
}

/// PDF/X-3:2002 checks on an exported file (empty = passes them): PDF 1.3 or lower, without image
/// compression newer than that, identified as PDF/X-3:2002 without a conformance level, and
/// otherwise what [`crate::check_pdfx1a`] checks. That is stricter than the standard in one point:
/// color with an ICC profile, which PDF/X-3 allows and this exporter never writes, is reported too.
pub fn check_pdfx3(pdf: &[u8]) -> Vec<String> {
    let mut issues = Vec::new();
    if !pdf.starts_with(b"%PDF-1.") || pdf.get(7).is_none_or(|v| !(b'0'..=b'3').contains(v)) {
        issues.push("the PDF version must be 1.3 or lower".into());
    }
    let file = Pdf::new(pdf.to_vec()).ok();
    let info = file.as_ref().and_then(|f| f.info());
    let version = info.as_ref().and_then(|i| i.get::<PdfString<'_>>(b"GTS_PDFXVersion"));
    if version.is_none_or(|v| v.as_bytes() != X3_VERSION) {
        issues.push("the document information doesn't name PDF/X-3:2002".into());
    }
    if info.is_some_and(|i| i.contains_key(b"GTS_PDFXConformance")) {
        issues.push("the document information names a conformance level, which PDF/X-3 doesn't have".into());
    }
    issues.extend(file.iter().flat_map(newer_image_filters).map(|filter| format!("an image uses {filter}, which PDF 1.3 doesn't have")));
    // PDF/X-1a's own identification and version aren't PDF/X-3's: those two are checked above.
    let identification = |i: &String| i.starts_with("the document information doesn't name ") || i.starts_with("the PDF version must be ");
    issues.extend(crate::check_pdfx1a(pdf).into_iter().filter(|i| !identification(i)).map(|i| in_x3_words(&i)));
    issues
}

/// The image compressions in `file` that PDF 1.3 lacks: JBIG2 (PDF 1.4) and JPEG 2000 (PDF 1.5).
fn newer_image_filters(file: &Pdf) -> Vec<&'static str> {
    let mut found = Vec::new();
    for object in file.objects() {
        let Object::Stream(stream) = object else { continue };
        let dict = stream.dict();
        if dict.get::<Name<'_>>(b"Subtype").is_none_or(|s| s.as_ref() != b"Image") {
            continue;
        }
        let one = dict.get::<Name<'_>>(b"Filter");
        let several = dict.get::<Array<'_>>(b"Filter");
        let filters: Vec<Name<'_>> = one.into_iter().chain(several.iter().flat_map(|a| a.iter::<Name<'_>>())).collect();
        for newer in ["JBIG2Decode", "JPXDecode"] {
            if !found.contains(&newer) && filters.iter().any(|f| f.as_ref() == newer.as_bytes()) {
                found.push(newer);
            }
        }
    }
    found
}

/// craft-prepress names PDF/X-1a in its messages.
fn in_x3_words(message: &str) -> String {
    message.replace("PDF/X-1a (PDF 1.4)", "PDF/X-3 (PDF 1.3)").replace("PDF/X-1a", "PDF/X-3")
}

/// `bytes` (a PDF/X-1a:2003 file of one revision) as PDF/X-3:2002; `None` when it isn't one.
fn identify(mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    let (info, metadata, creator) = {
        let file = Pdf::new(bytes.clone()).ok()?;
        let number = |n: i32| usize::try_from(n).ok();
        let info = file.info()?;
        let creator = info.contains_key(b"Creator");
        let info = info.obj_id().and_then(|id| number(id.obj_number))?;
        let xref = file.xref();
        let catalog = xref.get::<Dict<'_>>(xref.root_id())?;
        (info, catalog.get_ref(b"Metadata").and_then(|r| number(r.obj_number)), creator)
    };
    let table = Xref::read(&bytes)?;
    // Only where the objects start: a title that says `endobj` would end them early.
    let info = object(&bytes, &table, info)?.start;
    let metadata = metadata.and_then(|id| object(&bytes, &table, id)).and_then(|m| Some(m.start..find(&bytes, b"</rdf:RDF>", m.start)?));
    if !bytes.starts_with(b"%PDF-1.4") {
        return None;
    }
    bytes.get_mut(..8)?.copy_from_slice(b"%PDF-1.3");
    let info = bytes.get_mut(info..)?;
    overwrite(info, X1_INFO, X3_INFO)?;
    if creator {
        blank(info, X1_CONFORMANCE)?
    } else {
        overwrite(info, X1_CONFORMANCE, X3_CREATOR)?
    }
    // A file without the XMP identification is identified by its document information alone.
    if let Some(xmp) = metadata.and_then(|range| bytes.get_mut(range)) {
        // Named twice there, under the PDF/X-4 and the older PDF/X namespace.
        while overwrite(xmp, X1_XMP, X3_XMP).is_some() {}
        let _ = blank(xmp, X1_CONFORMANCE_XMP);
    }
    identified(&bytes).then_some(bytes)
}

/// Whether a reader finds the PDF/X-3 identification, and no conformance level, in `bytes`, and
/// nothing else in the XMP.
fn identified(bytes: &[u8]) -> bool {
    let Ok(file) = Pdf::new(bytes.to_vec()) else { return false };
    let Some(info) = file.info() else { return false };
    let xref = file.xref();
    let xmp = xref.get::<Dict<'_>>(xref.root_id()).and_then(|c| c.get::<Stream<'_>>(b"Metadata")).and_then(|m| m.decoded().ok());
    if xmp.is_some_and(|x| [X1_XMP, X1_CONFORMANCE_XMP].iter().any(|old| find(&x, old, 0).is_some())) {
        return false;
    }
    info.get::<PdfString<'_>>(b"GTS_PDFXVersion").is_some_and(|v| v.as_bytes() == X3_VERSION) && !info.contains_key(b"GTS_PDFXConformance")
}

/// Writes `new` over the first `old` in `bytes`, both the same length.
fn overwrite(bytes: &mut [u8], old: &[u8], new: &[u8]) -> Option<()> {
    let at = find(bytes, old, 0)?;
    let target = bytes.get_mut(at..at + old.len()).filter(|t| t.len() == new.len())?;
    target.copy_from_slice(new);
    Some(())
}

/// Writes spaces over the first `old` in `bytes`.
fn blank(bytes: &mut [u8], old: &[u8]) -> Option<()> {
    let at = find(bytes, old, 0)?;
    bytes.get_mut(at..at + old.len())?.fill(b' ');
    Some(())
}
