//! CMYK print output: the serialization settings (the working CMYK space's profile as the output
//! intent, CMYK blending), the XMP dates PDF/X-4 requires, written as an incremental update of
//! krilla's PDF 1.6 output, and a check of the PDF/X-4 requirements this exporter is responsible
//! for.

use std::collections::{HashMap, HashSet};

use craft_pdf::syntax::content::UntypedIter;
use craft_pdf::syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use craft_pdf::syntax::page::Resources;
use craft_pdf::syntax::reader::ReaderExt;

use craft_pdf::write::WriteError;
use craft_pdf::write::backend as krilla;
use craft_pdf::write::print::{self, PrintColor};

use crate::default_cmyk::{MAX_SCAN_STREAMS, ResourceLayer, resource_layer};
use crate::transitions::{Xref, find, int_after, object, rfind};

mod fonts;

/// [`print_settings_and_profile_with`] without the ICC bytes, kept for tests.
#[cfg(test)]
pub(crate) fn print_settings_with(cms: &designcraft_color::cms::Cms, intent: bool) -> crate::Result<(krilla::SerializeSettings, Option<String>)> {
    let (settings, _, warning) = print_settings_and_profile_with(cms, intent)?;
    Ok((settings, warning))
}

/// The serialization settings for CMYK print output: DeviceCMYK and CMYK blending groups in the
/// CMYK space of `cms`, the document's (Coated FOGRA39 when it has none or its profile can't be
/// written), together with the validated ICC profile bytes actually used. With `intent` (PDF/X),
/// that space is also the `GTS_PDFX` output intent, with `/Trapped /False`. The third value is a
/// warning when its profile was replaced.
pub(crate) fn print_settings_and_profile_with(
    cms: &designcraft_color::cms::Cms,
    intent: bool,
) -> crate::Result<(krilla::SerializeSettings, Vec<u8>, Option<String>)> {
    let write = |color: PrintColor<'_>| if intent { print::settings(color) } else { print::cmyk_blending(color.profile) };
    let fogra39 = || {
        let profile = craft_cms::builtin::COATED_FOGRA39_ICC;
        Ok::<_, crate::PdfError>((write(PrintColor::fogra39(profile))?, profile.to_vec()))
    };
    let Ok(space) = cms.output_intent() else {
        let (settings, icc) = fogra39()?;
        return Ok((settings, icc, None));
    };
    let registered = space.identifier != "Custom";
    let color = PrintColor {
        profile: &space.icc,
        condition_identifier: space.identifier,
        condition: Some(&space.condition),
        registry_name: registered.then_some("http://www.color.org"),
        info: Some(&space.condition),
    };
    match write(color) {
        Ok(settings) => Ok((settings, space.icc.into_owned(), None)),
        Err(WriteError::InvalidProfile) => {
            let (settings, icc) = fogra39()?;
            Ok((settings, icc, Some(format!("the CMYK working space `{}` couldn't be written to the PDF; Coated FOGRA39 was used", space.condition))))
        }
        Err(e) => Err(e.into()),
    }
}

/// The CMYK profile [`print_settings_with`] writes as the output intent for `cms`: the working
/// space's, else Coated FOGRA39 (also when `replaced`: its warning said the working space's
/// profile couldn't be written).
pub(crate) fn output_profile(cms: &designcraft_color::cms::Cms, replaced: bool) -> std::borrow::Cow<'static, [u8]> {
    match cms.output_intent() {
        Ok(space) if !replaced => space.icc,
        _ => std::borrow::Cow::Borrowed(craft_cms::builtin::COATED_FOGRA39_ICC),
    }
}

/// Finish krilla's PDF/X-4 output with the XMP entries PDF/X-4 requires and krilla doesn't write:
/// `xmp:MetadataDate` and `xmpMM:VersionID`, as an incremental update. `date` (Unix seconds, UTC)
/// is the metadata date; `None` (no clock, as on wasm) writes the epoch. `None` back when the
/// file isn't the simple kind this understands (a classic cross-reference table, uncompressed
/// XMP).
pub fn make_pdfx4(pdf: &[u8], date: Option<i64>) -> Option<Vec<u8>> {
    let t_at = rfind(pdf, b"trailer")?;
    let trailer = String::from_utf8_lossy(pdf.get(t_at..)?).to_string();
    let size = int_after(&trailer, "/Size")?;
    let root = int_after(&trailer, "/Root")?;
    let prev = int_after(&trailer, "startxref")?;
    let info = int_after(&trailer, "/Info").map(|i| format!("/Info {i} 0 R")).unwrap_or_default();
    let id = trailer.find("/ID").and_then(|i| trailer.get(i..)?.find(']').and_then(|j| trailer.get(i..i + j + 1)).map(str::to_string));
    let xref = Xref::read(pdf)?;
    let cat = String::from_utf8_lossy(pdf.get(object(pdf, &xref, root)?)?).to_string();
    let meta = int_after(&cat, "/Metadata")?;
    let body = pdf.get(object(pdf, &xref, meta)?)?;
    let s0 = find(body, b"stream", 0)? + b"stream".len();
    let s0 = s0 + body.get(s0..)?.iter().take_while(|c| **c == b'\r' || **c == b'\n').count();
    let s1 = rfind(body, b"endstream")?;
    let xml = String::from_utf8_lossy(body.get(s0..s1)?).trim_end().to_string();
    let dict = String::from_utf8_lossy(body.get(..find(body, b"stream", 0)?)?).to_string();
    if dict.contains("/Filter") || !xml.contains("</rdf:RDF>") {
        return None;
    }
    let (y, mo, d, h, mi, se) = crate::export::civil(date.unwrap_or(0));
    let stamp = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{se:02}Z");
    let dates = format!(
        "<rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\">\
         <xmp:MetadataDate>{stamp}</xmp:MetadataDate><xmpMM:VersionID>1</xmpMM:VersionID></rdf:Description>"
    );
    let xml = xml.replacen("</rdf:RDF>", &format!("{dates}</rdf:RDF>"), 1);
    let dict = {
        let i = dict.find("/Length")?;
        let rest = dict.get(i + 7..)?.trim_start();
        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        format!("{}/Length {}{}", dict.get(..i)?, xml.len(), rest.get(end..)?)
    };
    let mut out = pdf.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let at = out.len();
    out.extend_from_slice(format!("{meta} 0 obj\n").as_bytes());
    out.extend_from_slice(dict.trim().as_bytes());
    out.extend_from_slice(b"\nstream\n");
    out.extend_from_slice(xml.as_bytes());
    out.extend_from_slice(b"\nendstream\nendobj\n");
    let xref_at = out.len();
    let id = id.unwrap_or_default();
    out.extend_from_slice(
        format!("xref\n{meta} 1\n{at:010} 00000 n\r\ntrailer\n<</Size {size}/Root {root} 0 R{info}{id}/Prev {prev}>>\nstartxref\n{xref_at}\n%%EOF\n")
            .as_bytes(),
    );
    Some(out)
}

/// Whether a transparency group dictionary still names DeviceRGB as its blending space.
pub fn has_rgb_groups(pdf: &[u8]) -> bool {
    pdf.windows(b"/CS/DeviceRGB".len()).enumerate().any(|(i, w)| {
        w == b"/CS/DeviceRGB" && pdf.get(i.saturating_sub(64)..i).is_some_and(|before| before.windows(15).any(|b| b == b"/S/Transparency"))
    })
}

// Scan the remaining literal names without converting large binary streams to UTF-8.
fn has_literal_name(mut bytes: &[u8], name: &[u8]) -> bool {
    use std::io::BufRead;
    while let Ok(1..) = bytes.skip_until(b'/') {
        if bytes.starts_with(name) {
            return true;
        }
    }
    false
}

/// PDF/X-4 checks on an exported file: what's missing or not allowed, device RGB under the CMYK
/// output intent included (empty = passes these checks).
pub fn check_pdfx4(pdf: &[u8]) -> Vec<String> {
    let mut issues = Vec::new();
    let file = craft_pdf::syntax::Pdf::new(pdf.to_vec()).ok();
    if !pdf.starts_with(b"%PDF-1.") || pdf.get(7).is_none_or(|v| *v > b'6') {
        issues.push("the PDF version must be 1.6 or lower".into());
    }
    let intents = file.as_ref().map(pdfx_intents).unwrap_or_default();
    if intents.is_empty() {
        issues.push("no PDF/X output intent".into());
    }
    if !intents.iter().any(|oi| oi.get::<Stream<'_>>(b"DestOutputProfile").is_some()) {
        issues.push("the output intent has no destination profile".into());
    }
    if file.as_ref().and_then(|f| info_text(pdf, f, b"GTS_PDFXVersion")).as_deref() != Some("PDF/X-4") {
        issues.push("the document information doesn't name PDF/X-4".into());
    }
    let xmp = file.as_ref().and_then(xmp_metadata);
    let property = |name: &str| xmp.as_ref().and_then(|x| xmp_property(x, name));
    if property("pdfxid:GTS_PDFXVersion").as_deref() != Some("PDF/X-4") {
        issues.push("the XMP metadata doesn't name PDF/X-4".into());
    }
    if property("xmp:MetadataDate").is_none() {
        issues.push("the XMP metadata has no xmp:MetadataDate".into());
    }
    if property("xmpMM:VersionID").is_none() {
        issues.push("the XMP metadata has no xmpMM:VersionID".into());
    }
    let (interpolation, type3, content) = content_issues(file.as_ref());
    if interpolation {
        issues.push("an image asks for interpolation".into());
    }
    if crate::optional_content::trailer_encryption(pdf).unwrap_or_else(|| has_literal_name(pdf, b"Encrypt")) {
        issues.push("the file is encrypted".into());
    }
    // Each page's own dictionary, read as an object: counting `/Type/Page` and `/TrimBox` in the
    // bytes found no page at all when the pages were in object streams, or written with a space
    // after `/Type`, and passed a page without one (#2943). A TrimBox or an ArtBox will do (ISO
    // 15930-7); neither is inherited. A box counts only as a rectangle: `/TrimBox null` is no box,
    // nor is an array of five numbers.
    let without_trim = match file.as_ref() {
        Some(f) => f.pages().iter().filter(|p| !is_rect(p.raw(), b"TrimBox") && !is_rect(p.raw(), b"ArtBox")).count(),
        None => {
            let text = String::from_utf8_lossy(pdf);
            let pages = text.matches("/Type/Page/").count() + text.matches("/Type/Page>").count();
            pages.saturating_sub(text.matches("/TrimBox").count())
        }
    };
    if without_trim > 0 {
        issues.push("every page needs a trim box".into());
    }
    if type3 || has_literal_name(pdf, b"Subtype/Type3") {
        issues.push("Type 3 fonts aren't allowed".into());
    }
    if let Some(f) = file.as_ref() {
        issues.extend(box_nesting(f));
    }
    issues.extend(content);
    if let Some(f) = file.as_ref() {
        issues.extend(fonts::unembedded_fonts(f));
    }
    issues
}

/// Page boxes that don't nest as PDF/X requires (#2947, #2948): the CropBox and the BleedBox within the MediaBox,
/// the TrimBox and ArtBox within the BleedBox (else the MediaBox), and within the CropBox, which
/// is the visible page (the MediaBox when there is none). Each problem is named once, however
/// many pages have it. The MediaBox and CropBox are the page's own or inherited ones.
fn box_nesting(file: &craft_pdf::syntax::Pdf) -> Vec<String> {
    use craft_pdf::syntax::object::Rect;
    let mut found: Vec<String> = Vec::new();
    let mut add = |what: String| {
        if !found.contains(&what) {
            found.push(what);
        }
    };
    for page in file.pages().iter() {
        // Within a hundredth of a point: writers round box coordinates differently. Boxes are in
        // the page's user units, `/UserUnit` points each (at least 1).
        let e = 0.01 / f64::from(page.user_unit());
        let inside =
            |inner: &Rect, outer: &Rect| inner.x0 >= outer.x0 - e && inner.y0 >= outer.y0 - e && inner.x1 <= outer.x1 + e && inner.y1 <= outer.y1 + e;
        let (media, crop) = (page.media_box(), page.crop_box());
        let raw = page.raw();
        // A box counts only as the trim check counts it, an array of exactly four numbers.
        let bleed = raw.get::<Rect>(b"BleedBox").filter(|_| is_rect(raw, b"BleedBox"));
        if let Some(b) = &bleed
            && !inside(b, &media)
        {
            add("the bleed box extends past the media box".into());
        }
        if !inside(&crop, &media) {
            add("the crop box extends past the media box".into());
        }
        for (name, key) in [("trim", &b"TrimBox"[..]), ("art", &b"ArtBox"[..])] {
            let Some(r) = raw.get::<Rect>(key).filter(|_| is_rect(raw, key)) else { continue };
            if !inside(&r, &media) {
                add(format!("the {name} box extends past the media box"));
            }
            if let Some(b) = &bleed
                && !inside(&r, b)
            {
                add(format!("the {name} box extends past the bleed box"));
            }
            // The part of the box on the media is what the CropBox may cut into; past the media
            // is said above. Without a CropBox of its own the page's is its MediaBox, which cuts nothing.
            let on_media = Rect { x0: r.x0.max(media.x0), y0: r.y0.max(media.y0), x1: r.x1.min(media.x1), y1: r.y1.min(media.y1) };
            // A box wholly off the media, beyond the same hundredth of a point, has no part on it to cut.
            let off_media = r.x0 > media.x1 + e || r.x1 < media.x0 - e || r.y0 > media.y1 + e || r.y1 < media.y0 - e;
            if !off_media && !inside(&on_media, &crop) {
                add(format!("the crop box cuts into the {name} box"));
            }
        }
    }
    found
}

/// Whether `key` in a page dictionary is a rectangle: an array of exactly four numbers (a
/// reference to one will do). `Rect` alone reads the first four and ignores any more.
fn is_rect(page: &craft_pdf::syntax::object::Dict<'_>, key: &[u8]) -> bool {
    use craft_pdf::syntax::object::{Array, Rect};
    page.get::<Array<'_>>(key).is_some_and(|a| a.raw_iter().count() == 4 && a.iter::<f64>().count() == 4) && page.get::<Rect>(key).is_some()
}

/// The document information's `GTS_PDFXVersion` (`PDF/X-4`, `PDF/X-1:2003`, …), read as an
/// object. Returns `Ok(None)` for a readable PDF with no declaration, and an error for an unreadable PDF.
pub fn pdfx_version(pdf: &[u8]) -> Result<Option<String>, &'static str> {
    let file = craft_pdf::syntax::Pdf::new(pdf.to_vec()).map_err(|_| "invalid or unreadable PDF")?;
    if file.pages().is_empty() {
        return Err("invalid PDF: no readable pages");
    }
    Ok(info_text(pdf, &file, b"GTS_PDFXVersion"))
}

/// The XMP namespaces the PDF/X-4 check reads, by URI, with the prefixes it names them by.
const XMP_NAMESPACES: &[(&str, &str)] =
    &[("pdfxid", "http://www.npes.org/pdfx/ns/id/"), ("xmp", "http://ns.adobe.com/xap/1.0/"), ("xmpMM", "http://ns.adobe.com/xap/1.0/mm/")];

/// The catalog's XMP metadata packet as XML, its names in [`XMP_NAMESPACES`] given those
/// prefixes whatever prefix the packet binds them to and wherever it declares them. Read
/// strictly: a packet that isn't well-formed (an undefined entity included) names nothing.
fn xmp_metadata(file: &craft_pdf::syntax::Pdf) -> Option<craft_xml::El> {
    let xref = file.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id())?;
    let data = catalog.get::<Stream<'_>>(b"Metadata")?.decoded().ok()?;
    let names = craft_xml::Canonical::new(XMP_NAMESPACES);
    craft_xml::Options::canonical(&names).strict().parse(&data).ok()
}

/// The value of the XMP property `name` (`prefix:local`, a prefix of [`XMP_NAMESPACES`]),
/// trimmed: written as an element, or as an attribute (the shorthand on `rdf:Description`).
fn xmp_property(xmp: &craft_xml::El, name: &str) -> Option<String> {
    std::iter::once(xmp)
        .chain(xmp.descendants())
        .find_map(|el| if el.name == name { Some(el.text().trim().to_string()) } else { el.attr(name).map(|v| v.trim().to_string()) })
}

/// The catalog's `GTS_PDFX` output intents, read as objects (whitespace and object streams
/// don't matter).
pub(crate) fn pdfx_intents<'a>(file: &'a craft_pdf::syntax::Pdf) -> Vec<Dict<'a>> {
    let xref = file.xref();
    let Some(catalog) = xref.get::<Dict<'_>>(xref.root_id()) else { return Vec::new() };
    let Some(intents) = catalog.get::<Array<'_>>(b"OutputIntents") else { return Vec::new() };
    intents.iter::<Dict<'_>>().filter(|oi| oi.get::<Name<'_>>(b"S").is_some_and(|s| s.as_ref() == b"GTS_PDFX")).collect()
}

/// The text entry `key` of the document information dictionary, trimmed: the `/Info` of the
/// newest trailer that has one (classic or cross-reference stream, following `/Prev` a bounded
/// number of times), else of the last `trailer` keyword in the file.
pub(crate) fn info_text(pdf: &[u8], file: &craft_pdf::syntax::Pdf, key: &[u8]) -> Option<String> {
    let lookup = |trailer: &Dict<'_>| -> Option<String> {
        let info = match trailer.get_ref(b"Info") {
            Some(r) => file.xref().get::<Dict<'_>>(r.into())?,
            None => trailer.get::<Dict<'_>>(b"Info")?,
        };
        let value = info.get::<craft_pdf::syntax::object::String<'_>>(key)?;
        Some(String::from_utf8_lossy(value.as_bytes()).trim().to_string())
    };
    let tail = pdf.get(rfind(pdf, b"startxref")?..).unwrap_or_default();
    let mut offset = int_after(&String::from_utf8_lossy(tail), "startxref");
    let mut seen = HashSet::new();
    for _ in 0..32 {
        let Some(at) = offset.filter(|at| seen.insert(*at)) else { break };
        let Some(trailer) = crate::optional_content::trailer_at(pdf, at) else { break };
        if trailer.contains_key(b"Info") {
            return lookup(&trailer);
        }
        offset = trailer.get::<usize>(b"Prev");
    }
    // A damaged cross-reference offset: the dictionary after the last `trailer` keyword.
    let at = rfind(pdf, b"trailer")? + b"trailer".len();
    let mut reader = craft_pdf::syntax::reader::Reader::new(pdf.get(at..)?);
    reader.skip_white_spaces_and_comments();
    lookup(&reader.read_without_context::<Dict<'_>>()?)
}

/// Device-dependent RGB under a CMYK output intent. PDF/X-4 (ISO 15930-7) lets RGB in only when
/// it is colour-managed: ICCBased RGB, or DeviceRGB remapped by a `DefaultRGB` colour space in the
/// resources. DeviceCMYK and DeviceGray are the output intent's own device values, so they stay.
/// This walks every page's content, the images, forms, patterns, shadings and soft masks it uses,
/// and the transparency groups, and reports each kind of device RGB it finds with the pages it is
/// on. Check image interpolation during the same walk, even without a CMYK intent.
fn content_issues(file: Option<&craft_pdf::syntax::Pdf>) -> (bool, bool, Vec<String>) {
    let Some(file) = file else {
        return (false, false, vec!["the file couldn't be read to check its colour spaces".into()]);
    };
    let mut interpolation = false;
    let mut type3 = false;
    let mut depth_limited = false;
    let mut context_limited = false;
    let check_rgb = cmyk_output_intent(file);
    let mut found: Vec<(String, Vec<usize>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (i, page) in file.pages().iter().enumerate() {
        let mut scan = RgbScan::default();
        let res = page.resources();
        if let Some(group) = page.raw().get::<Dict<'_>>(b"Group") {
            scan.group(&group, res);
        }
        if let Some(content) = page.page_stream() {
            scan.content(content, res, 0, 0);
        }
        interpolation |= scan.interpolation;
        type3 |= scan.type3;
        context_limited |= scan.context_limited;
        depth_limited |= !scan.unresolved_forms.is_empty();
        if !check_rgb {
            continue;
        }
        for what in scan.found {
            match at.get(&what).and_then(|k| found.get_mut(*k)) {
                Some((_, pages)) => pages.push(i + 1),
                None => {
                    at.insert(what.clone(), found.len());
                    found.push((what, vec![i + 1]));
                }
            }
        }
    }
    let mut issues: Vec<String> = found
        .into_iter()
        .map(|(what, pages)| {
            let list: Vec<String> = pages.iter().take(10).map(ToString::to_string).collect();
            let more = if pages.len() > 10 { ", …" } else { "" };
            let s = if pages.len() == 1 { "" } else { "s" };
            format!("{what} on page{s} {}{more}: under a CMYK output intent RGB needs an ICC profile", list.join(", "))
        })
        .collect();
    if depth_limited {
        issues.push("PDF/X-4 image interpolation checks are incomplete because nested forms exceeded the scan depth limit".into());
    }
    if context_limited {
        issues.push("PDF/X-4 colour and image interpolation checks are incomplete because too many form resource contexts were used".into());
    }
    (interpolation, type3, issues)
}

/// Whether the file's PDF/X output intent has a four-channel (CMYK) destination profile.
pub(crate) fn cmyk_output_intent(file: &craft_pdf::syntax::Pdf) -> bool {
    pdfx_intents(file).iter().any(|oi| oi.get::<Stream<'_>>(b"DestOutputProfile").and_then(|p| p.dict().get::<i32>(b"N")) == Some(4))
}

/// Whether a colour space is device RGB: `/DeviceRGB` (`/RGB` in inline images), or an
/// `/Indexed` space over it.
fn is_device_rgb(cs: &Object<'_>) -> bool {
    match cs {
        Object::Name(n) => matches!(n.as_ref(), b"DeviceRGB" | b"RGB"),
        Object::Array(a) => {
            let mut items = a.iter::<Object<'_>>();
            match items.next() {
                Some(Object::Name(n)) if matches!(n.as_ref(), b"Indexed" | b"I") => {
                    // The base space is a name or a (non-indexed) array; no deeper nesting.
                    matches!(items.next(), Some(Object::Name(b)) if matches!(b.as_ref(), b"DeviceRGB" | b"RGB"))
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// How deep forms, patterns and soft masks may nest before the walk stops.
pub(crate) const MAX_DEPTH: usize = 16;

/// What one page uses in device RGB, in the order found.
#[derive(Default)]
struct RgbScan<'a> {
    // Interpolation matters independently of the output intent and DefaultRGB.
    interpolation: bool,
    type3: bool,
    /// Forms skipped at the depth limit and not yet scanned by a shorter path on this page.
    unresolved_forms: HashSet<ObjectIdentifier>,
    /// Only forms whose image lookups are independent of their caller can clear a depth cutoff.
    self_contained: HashSet<ObjectIdentifier>,
    /// What was found, in the order found; `known` is the same as a set.
    found: Vec<String>,
    known: HashSet<String>,
    /// Intern each resource layer with its parent once on entry to a stream.
    scopes: HashMap<(usize, ResourceLayer<'a>), usize>,
    forms: HashSet<(ObjectIdentifier, usize, usize)>,
    active: HashSet<ObjectIdentifier>,
    context_limited: bool,
    seen: HashSet<ObjectIdentifier>,
}

impl<'a> RgbScan<'a> {
    fn add(&mut self, what: String) {
        if self.known.insert(what.clone()) {
            self.found.push(what);
        }
    }

    /// `DefaultRGB` in scope makes DeviceRGB colour-managed.
    fn managed(res: &Resources<'a>) -> bool {
        res.get_color_space(&Name::new_unescaped(b"DefaultRGB")).is_some()
    }

    fn scope(&mut self, res: &Resources<'a>, parent: usize) -> usize {
        let next = self.scopes.len() + 1;
        *self.scopes.entry((parent, resource_layer(res))).or_insert(next)
    }

    /// A content stream (a page's or a form's) with its resources.
    /// Returns whether every possible image source was resolved without the caller.
    fn content(&mut self, data: &[u8], res: &Resources<'a>, depth: usize, parent_scope: usize) -> bool {
        // Zero is the root. Repeated Do calls hash just the form ID, scope number and depth.
        let scope = self.scope(res, parent_scope);
        let mut local = true;
        let mut checked_fonts = HashSet::new();
        let managed = Self::managed(res);
        let mut ops = UntypedIter::new(data);
        while let Some(op) = ops.next() {
            let operator: &[u8] = op.operator;
            let last = op.operands().last().cloned();
            let name = || last.clone().and_then(Object::into_name);
            match operator {
                b"rg" | b"RG" if !managed => self.add("RGB fills or strokes".into()),
                b"cs" | b"CS" if !managed => {
                    let rgb = name().is_some_and(|n| n.as_ref() == b"DeviceRGB" || res.get_color_space(&n).is_some_and(|cs| is_device_rgb(&cs)));
                    if rgb {
                        self.add("RGB fills or strokes".into());
                    }
                }
                b"sh" => {
                    if let Some(sh) = name().and_then(|n| res.get_shading(&n)) {
                        self.shading(sh, managed);
                    }
                }
                b"scn" | b"SCN" => {
                    if let Some(p) = name().and_then(|n| {
                        res.patterns.get::<Object<'_>>(n.as_ref()).or_else(|| {
                            local = false;
                            res.parent()?.get_pattern(&n)
                        })
                    }) {
                        match p {
                            Object::Stream(s) => local &= self.form(&s, res, depth, scope),
                            Object::Dict(d) => {
                                if let Some(sh) = d.get::<Object<'_>>(b"Shading") {
                                    self.shading(sh, managed);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                b"gs" => {
                    let state = name().and_then(|n| {
                        res.ext_g_states.get::<Dict<'_>>(n.as_ref()).or_else(|| {
                            local = false;
                            res.parent()?.get_ext_g_state(&n)
                        })
                    });
                    let mask = state.and_then(|gs| gs.get::<Dict<'_>>(b"SMask"));
                    if let Some(form) = mask.and_then(|m| m.get::<Stream<'_>>(b"G")) {
                        local &= self.form(&form, res, depth, scope);
                    }
                }
                b"Do" => {
                    if let Some(xo) = name().and_then(|n| {
                        res.x_objects.get::<Stream<'_>>(n.as_ref()).or_else(|| {
                            local = false;
                            res.parent()?.get_x_object(&n)
                        })
                    }) {
                        match xo.dict().get::<Name<'_>>(b"Subtype").as_deref() {
                            Some(b"Image") => self.image(&xo, managed),
                            Some(b"Form") => local &= self.form(&xo, res, depth, scope),
                            _ => {}
                        }
                    }
                }
                b"BI" | b"EI" => {
                    if let Some(Object::Stream(img)) = last {
                        self.interpolation |= img.dict().get::<bool>(b"I").or_else(|| img.dict().get::<bool>(b"Interpolate")) == Some(true);
                        if !managed {
                            self.inline_image(&img, res);
                        }
                    }
                }
                b"Tf" => {
                    if let Some(font) = op.operands().next().cloned().and_then(Object::into_name)
                        && checked_fonts.insert(font.clone())
                    {
                        let dict = res.fonts.get::<Dict<'a>>(font.as_ref()).or_else(|| {
                            local = false;
                            res.parent()?.get_font(&font)
                        });
                        if let Some(dict) = dict
                            && dict.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Type3")
                        {
                            self.type3 = true;
                            local &= self.glyphs(&dict, res, depth, scope);
                        }
                    }
                }
                _ => {}
            }
        }
        local
    }

    /// Check all glyphs of a selected Type 3 font, as the CMYK scan does.
    fn glyphs(&mut self, font: &Dict<'a>, parent: &Resources<'a>, depth: usize, scope: usize) -> bool {
        let Some(procs) = font.get::<Dict<'a>>(b"CharProcs") else {
            return true;
        };
        let res = Resources::from_parent(font.get::<Dict<'a>>(b"Resources").unwrap_or_default(), parent.clone());
        let scope = self.scope(&res, scope);
        let mut local = true;
        for name in procs.keys() {
            if self.context_limited {
                return false;
            }
            if let Some(glyph) = procs.get::<Stream<'a>>(name.as_ref()) {
                local &= self.form(&glyph, &res, depth, scope);
            }
        }
        local
    }

    /// An inline image (`BI … EI`) in an RGB space, named directly or through the resources.
    fn inline_image(&mut self, img: &Stream<'_>, res: &Resources<'a>) {
        let cs = img.dict().get::<Object<'_>>(b"CS").or_else(|| img.dict().get::<Object<'_>>(b"ColorSpace"));
        let cs = match cs {
            Some(Object::Name(n)) if !matches!(n.as_ref(), b"DeviceRGB" | b"RGB" | b"G" | b"DeviceGray" | b"CMYK" | b"DeviceCMYK") => {
                res.get_color_space(&n)
            }
            cs => cs,
        };
        if cs.is_some_and(|cs| is_device_rgb(&cs)) {
            self.add("an RGB inline image".into());
        }
    }

    fn image(&mut self, img: &Stream<'_>, managed: bool) {
        self.interpolation |= img.dict().get::<bool>(b"Interpolate") == Some(true);
        for key in [b"SMask".as_slice(), b"Mask"] {
            if let Some(mask) = img.dict().get::<Stream<'_>>(key) {
                self.interpolation |= mask.dict().get::<bool>(b"Interpolate") == Some(true);
            }
        }
        let id = img.obj_id();
        if managed || !self.seen.insert(id) || img.dict().get::<bool>(b"ImageMask") == Some(true) {
            return;
        }
        if img.dict().get::<Object<'_>>(b"ColorSpace").is_some_and(|cs| is_device_rgb(&cs)) {
            let (w, h) = (img.dict().get::<i32>(b"Width").unwrap_or(0), img.dict().get::<i32>(b"Height").unwrap_or(0));
            self.add(format!("an RGB image (object {}, {w} × {h} px)", id.obj_number));
        }
    }

    /// A form XObject (placed PDF page, group, soft mask): its group, then its content.
    fn form(&mut self, form: &Stream<'a>, parent: &Resources<'a>, depth: usize, scope: usize) -> bool {
        let id = form.obj_id();
        if self.active.contains(&id) || self.context_limited {
            return false;
        }
        // Even a nonempty Resources dictionary may inherit a missing name. Only a
        // complete local scan on a shorter path can rule out a missed image here.
        if depth >= MAX_DEPTH {
            if !self.self_contained.contains(&id) {
                self.unresolved_forms.insert(id);
            }
            return false;
        }
        // A shallower visit can reach children that a deeper visit had to skip.
        let key = (id, scope, depth);
        if self.forms.contains(&key) {
            return self.self_contained.contains(&id);
        }
        if self.forms.len() >= MAX_SCAN_STREAMS {
            self.context_limited = true;
            return false;
        }
        self.forms.insert(key);
        let res = Resources::from_parent(form.dict().get::<Dict<'_>>(b"Resources").unwrap_or_default(), parent.clone());
        if let Some(group) = form.dict().get::<Dict<'_>>(b"Group") {
            self.group(&group, &res);
        }
        if let Ok(data) = form.decoded() {
            self.active.insert(id);
            let local = self.content(&data, &res, depth + 1, scope);
            self.active.remove(&id);
            if local {
                self.self_contained.insert(id);
                self.unresolved_forms.remove(&id);
            }
        }
        self.self_contained.contains(&id)
    }

    fn group(&mut self, group: &Dict<'_>, res: &Resources<'a>) {
        if !Self::managed(res) && group.get::<Object<'_>>(b"CS").is_some_and(|cs| is_device_rgb(&cs)) {
            self.add("a transparency group blending in RGB".into());
        }
    }

    /// A shading dictionary or stream (gradients).
    fn shading(&mut self, sh: Object<'_>, managed: bool) {
        let dict = match sh {
            Object::Dict(d) => d,
            Object::Stream(s) => s.dict().clone(),
            _ => return,
        };
        if !managed && dict.get::<Object<'_>>(b"ColorSpace").is_some_and(|cs| is_device_rgb(&cs)) {
            self.add("RGB gradients".into());
        }
    }
}

#[cfg(test)]
mod tests;
