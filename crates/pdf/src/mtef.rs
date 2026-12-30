//! Extract MathType (MTEF) payloads from PDF metadata, streams, or comments.

use std::collections::HashSet;
use std::io::Read as _;

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::content::UntypedIter;
use craft_pdf::syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream, String as PdfString};

/// Maximum decoded stream size inspected for MTEF (4 MiB).
const MAX_STREAM_BYTES: usize = 4 * 1024 * 1024;
/// Maximum decoded bytes across one extraction (32 MiB).
const MAX_SCAN_BYTES: usize = 32 * 1024 * 1024;
/// Maximum PDF input size inspected for MTEF (8 MiB).
const MAX_PDF_BYTES: usize = 8 * 1024 * 1024;
/// Maximum PDF objects scanned so adversarial files cannot stall extraction.
const MAX_OBJECTS_SCANNED: usize = 4096;
/// Maximum page `/Contents` streams read.
const MAX_CONTENTS_STREAMS: usize = 64;
/// Maximum Form XObject nesting depth.
const MAX_XOBJECT_DEPTH: usize = 16;
/// How many `Parent` links are followed to find a page's inherited resources.
const MAX_PAGE_TREE_DEPTH: usize = 16;

/// Extract raw MTEF bytes or a `MathType!MTEF!...` text block from a PDF file for `page` (0-based).
///
/// For multi-page PDFs, restricts extraction to the selected page's content/resource streams so
/// equations on other pages are never confused with it. For single-page PDFs, also checks
/// document-level metadata, embedded MathType/MTEF streams, and uncompressed comments.
pub fn extract_mtef_payload(bytes: &[u8], page: usize) -> Option<Vec<u8>> {
    if bytes.len() > MAX_PDF_BYTES {
        return None;
    }
    if let Ok(pdf) = Pdf::new(bytes.to_vec()) {
        match extract_from_parsed_pdf(&pdf, page) {
            Ok(Some(found)) => return Some(found),
            // What was not read might say otherwise, so no fallback may guess.
            Err(Aborted) => return None,
            Ok(None) => {}
        }
        // Raw-byte fallback is only safe for single-page (or page-less) PDFs at page 0;
        // multi-page PDFs must never leak another page's equation into the selected page.
        if pdf.pages().len() > 1 || page > 0 {
            return None;
        }
    } else if page > 0 {
        return None;
    }
    // Fallback: scan raw PDF bytes for an uncompressed `MathType!MTEF!` block.
    find_mathtype_text(bytes)
}

/// The scan stopped before it had read everything it was meant to.
struct Aborted;

/// A payload, or `None` once everything was read without finding one.
type Scan = Result<Option<Vec<u8>>, Aborted>;

/// The decoded bytes left to one extraction, shared by every stream it reads, so many small
/// compressible streams cannot multiply the per-stream cap.
struct Budget(usize);

impl Budget {
    /// Decode `stream` to at most `cap` bytes. Failed streams still pay for what they inflated.
    fn decode(&mut self, stream: &Stream<'_>, cap: usize) -> Result<Vec<u8>, DecodeError> {
        let (decoded, used) = decode_counted(stream, cap.min(self.0));
        self.0 = self.0.saturating_sub(used);
        decoded
    }
}

fn extract_from_parsed_pdf(pdf: &Pdf, page: usize) -> Scan {
    let mut budget = Budget(MAX_SCAN_BYTES);
    let pages = pdf.pages();
    if let Some(pg) = pages.get(page) {
        let found = scan_page_for_mtef(pdf, pg.raw(), &mut budget)?;
        if found.is_some() || pages.len() > 1 {
            return Ok(found);
        }
    } else if !pages.is_empty() {
        return Ok(None);
    }

    let xref = pdf.xref();
    if let Some(catalog) = xref.get::<Dict<'_>>(xref.root_id())
        && let Some(meta) = catalog.get::<Stream<'_>>(b"Metadata")
        && let Ok(decoded) = budget.decode(&meta, MAX_STREAM_BYTES)
        && let Some(found) = find_mathtype_text(&decoded)
    {
        return Ok(Some(found));
    }

    scan_pdf_objects(pdf, &mut budget)
}

fn scan_pdf_objects(pdf: &Pdf, budget: &mut Budget) -> Scan {
    for (scanned, obj) in pdf.objects().into_iter().enumerate() {
        if scanned >= MAX_OBJECTS_SCANNED || budget.0 == 0 {
            return Err(Aborted);
        }
        let found = match obj {
            // Unsupported, broken and oversized streams are skipped.
            Object::Stream(stream) => budget.decode(&stream, MAX_STREAM_BYTES).ok().and_then(match_mtef),
            Object::Dict(dict) => scan_dict_strings(&dict),
            _ => None,
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    if budget.0 == 0 { Err(Aborted) } else { Ok(None) }
}

fn is_single_flate_filter(dict: &Dict<'_>) -> bool {
    if dict.contains_key(b"DecodeParms") {
        return false;
    }
    if let Some(name) = dict.get::<Name<'_>>(b"Filter") {
        return name.as_ref() == b"FlateDecode";
    }
    if let Some(arr) = dict.get::<Array<'_>>(b"Filter") {
        let mut iter = arr.iter::<Name<'_>>();
        return iter.next().is_some_and(|n| n.as_ref() == b"FlateDecode") && iter.next().is_none();
    }
    false
}

enum DecodeError {
    BudgetExceeded,
    UnsupportedOrInvalid,
}

/// Decode `stream` to at most `max_bytes`, also returning the bytes produced, even on failure.
fn decode_counted(stream: &Stream<'_>, max_bytes: usize) -> (Result<Vec<u8>, DecodeError>, usize) {
    let dict = stream.dict();
    let raw = stream.raw_data();
    if !dict.contains_key(b"Filter") {
        return if raw.len() <= max_bytes { (Ok(raw.to_vec()), raw.len()) } else { (Err(DecodeError::BudgetExceeded), max_bytes + 1) };
    }
    if is_single_flate_filter(dict) {
        let mut out = Vec::new();
        let mut dec = flate2::read::ZlibDecoder::new(raw.as_ref());
        let read = (&mut dec).take((max_bytes + 1) as u64).read_to_end(&mut out);
        // `total_out` also covers bytes from the call that reported an error.
        let used = out.len().max(usize::try_from(dec.total_out()).unwrap_or(usize::MAX)).min(max_bytes + 1);
        let result = match read {
            Err(_) => Err(DecodeError::UnsupportedOrInvalid),
            Ok(_) if out.len() > max_bytes => Err(DecodeError::BudgetExceeded),
            Ok(_) => Ok(out),
        };
        return (result, used);
    }
    // Skip streams with /DecodeParms or other/chained filters so unbounded decompression cannot occur.
    (Err(DecodeError::UnsupportedOrInvalid), 0)
}

/// The MTEF payload held by a decoded stream, if it is one.
fn match_mtef(decoded: Vec<u8>) -> Option<Vec<u8>> {
    if let Some(found) = find_mathtype_text(&decoded) {
        return Some(found);
    }
    looks_like_ole_mtef(&decoded).then_some(decoded)
}

/// Keep `decoded`'s MTEF payload in `found`, unless an earlier stream already gave one.
fn note_mtef(decoded: &[u8], found: &mut Option<Vec<u8>>) {
    if found.is_none() {
        *found = find_mathtype_text(decoded).or_else(|| looks_like_ole_mtef(decoded).then(|| decoded.to_vec()));
    }
}

/// The page's equation payload, given only once every `Contents` stream and invoked Form has been
/// read: a scan that cannot finish aborts, whatever it found on the way.
fn scan_page_for_mtef(pdf: &Pdf, page_dict: &Dict<'_>, budget: &mut Budget) -> Scan {
    let mut found = None;
    let mut content_buf = Vec::new();
    if let Some(stream) = page_dict.get::<Stream<'_>>(b"Contents") {
        content_buf = budget.decode(&stream, MAX_STREAM_BYTES).map_err(|_| Aborted)?;
        note_mtef(&content_buf, &mut found);
    } else if let Some(arr) = page_dict.get::<Array<'_>>(b"Contents") {
        let listed = arr.raw_iter().take(MAX_CONTENTS_STREAMS + 1).count();
        let mut read = 0;
        let mut remaining = MAX_STREAM_BYTES;
        for item in arr.iter::<Stream<'_>>().take(MAX_CONTENTS_STREAMS) {
            // A stream that cannot be decoded leaves a gap: joining its neighbours could pair a
            // `Do` with a name it never followed, so give up instead.
            let decoded = budget.decode(&item, remaining).map_err(|_| Aborted)?;
            read += 1;
            note_mtef(&decoded, &mut found);
            // Only a line break ends a `%` comment left open by the previous stream.
            let is_eol = |b: &u8| matches!(b, b'\n' | b'\r');
            let needs_sep = !decoded.is_empty() && content_buf.last().is_some_and(|b| !is_eol(b)) && !decoded.first().is_some_and(is_eol);
            remaining = remaining.checked_sub(decoded.len() + usize::from(needs_sep)).ok_or(Aborted)?;
            if needs_sep {
                content_buf.push(b'\n');
            }
            content_buf.extend_from_slice(&decoded);
        }
        // Too many streams, or an entry that is no stream.
        if read != listed {
            return Err(Aborted);
        }
    } else if page_dict.contains_key(b"Contents") {
        return Err(Aborted);
    }
    if content_buf.is_empty() {
        return Ok(found);
    }
    let Some(resources) = resolve_page_resources(pdf, page_dict)? else {
        return Ok(found);
    };
    let mut seen = HashSet::new();
    scan_content_for_mtef(&content_buf, &resources, 0, &mut seen, budget, &mut found)?;
    Ok(found)
}

/// The page's `Resources`, its own or inherited. `Ok(None)` only when the `Parent` chain ends
/// without any.
fn resolve_page_resources<'a>(pdf: &'a Pdf, page_dict: &Dict<'a>) -> Result<Option<Dict<'a>>, Aborted> {
    if let Some(res) = page_dict.get::<Dict<'_>>(b"Resources") {
        return Ok(Some(res));
    }
    let mut node = page_dict.clone();
    let mut seen_parents = HashSet::new();
    for _ in 0..MAX_PAGE_TREE_DEPTH {
        if !node.contains_key(b"Parent") {
            return Ok(None);
        }
        let parent_id: ObjectIdentifier = node.get_ref(b"Parent").ok_or(Aborted)?.into();
        if !seen_parents.insert(parent_id) {
            return Err(Aborted);
        }
        node = pdf.xref().get::<Dict<'_>>(parent_id).ok_or(Aborted)?;
        if let Some(res) = node.get::<Dict<'_>>(b"Resources") {
            return Ok(Some(res));
        }
    }
    if node.contains_key(b"Parent") { Err(Aborted) } else { Ok(None) }
}

/// Read every Form `data` invokes, keeping the first equation payload in `found`.
fn scan_content_for_mtef(
    data: &[u8],
    resources: &Dict<'_>,
    depth: usize,
    seen: &mut HashSet<usize>,
    budget: &mut Budget,
    found: &mut Option<Vec<u8>>,
) -> Result<(), Aborted> {
    if depth >= MAX_XOBJECT_DEPTH {
        return Err(Aborted);
    }
    let Some(xobjs) = resources.get::<Dict<'_>>(b"XObject") else {
        return Ok(());
    };
    let mut ops = UntypedIter::new(data);
    while let Some(op) = ops.next() {
        let operator: &[u8] = op.operator;
        if operator != b"Do" {
            continue;
        }
        let Some(name) = op.operands().last().cloned().and_then(Object::into_name) else {
            continue;
        };
        let Some(stream) = xobjs.get::<Stream<'_>>(name.as_ref()) else {
            continue;
        };
        let subtype = stream.dict().get::<Name<'_>>(b"Subtype");
        if subtype.as_ref().is_some_and(|n| n.as_ref() == b"Image") {
            continue;
        }
        let ptr = stream.raw_data().as_ptr() as usize;
        if !seen.insert(ptr) {
            continue;
        }
        let decoded = budget.decode(&stream, MAX_STREAM_BYTES).map_err(|_| Aborted)?;
        note_mtef(&decoded, found);
        // Nothing is left to read what follows, so the scan cannot finish.
        if budget.0 == 0 {
            return Err(Aborted);
        }
        if subtype.is_some_and(|n| n.as_ref() == b"Form") {
            let form_res = stream.dict().get::<Dict<'_>>(b"Resources");
            let next_res = form_res.as_ref().unwrap_or(resources);
            scan_content_for_mtef(&decoded, next_res, depth + 1, seen, budget, found)?;
        }
    }
    Ok(())
}

fn scan_dict_strings(dict: &Dict<'_>) -> Option<Vec<u8>> {
    for (key, _) in dict.entries() {
        let k = key.as_ref();
        if let Some(s) = dict.get::<PdfString<'_>>(k)
            && let Some(found) = find_mathtype_text(s.as_bytes())
        {
            return Some(found);
        }
        if let Some(arr) = dict.get::<Array<'_>>(k)
            && let Some(found) = scan_array_strings(&arr)
        {
            return Some(found);
        }
    }
    None
}

fn scan_array_strings(arr: &Array<'_>) -> Option<Vec<u8>> {
    for item in arr.iter::<Object<'_>>().take(64) {
        if let Object::String(s) = item
            && let Some(found) = find_mathtype_text(s.as_bytes())
        {
            return Some(found);
        }
    }
    None
}

fn find_mathtype_text(bytes: &[u8]) -> Option<Vec<u8>> {
    let needle = b"MathType!MTEF!";
    let start = bytes.windows(needle.len()).position(|w| w == needle)?;
    let tail = &bytes[start..];
    // Bound the extracted text block to 1 MiB.
    let capped = &tail[..tail.len().min(1024 * 1024)];
    // Stop at `MathType!End!MTEF!` if present, else return the capped slice for the MTEF text decoder.
    let end_marker = b"MathType!End!MTEF!";
    let end = capped.windows(end_marker.len()).position(|w| w == end_marker).map(|p| p + end_marker.len()).unwrap_or(capped.len());
    Some(capped[..end].to_vec())
}

fn looks_like_mtef_binary(bytes: &[u8]) -> bool {
    // MTEF v5 header: version=5, platform=0|1, product=0|1, followed by app key (e.g. DSMT).
    bytes.len() >= 8 && bytes[0] == 5 && bytes[1] <= 1 && bytes[2] <= 1
}

fn looks_like_ole_mtef(bytes: &[u8]) -> bool {
    // OLE Equation Native 28-byte header: cbHdr == 28 (0x1c, 0x00) followed by MTEF v5 header.
    bytes.len() >= 36 && bytes[0] == 28 && bytes[1] == 0 && looks_like_mtef_binary(&bytes[28..])
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn build_pdf(objects: &[Vec<u8>], root_id: usize) -> Vec<u8> {
        let mut pdf = Vec::from(&b"%PDF-1.4\n"[..]);
        let mut offsets = Vec::with_capacity(objects.len() + 1);
        offsets.push(0usize);
        for (idx, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", idx + 1).as_bytes());
            pdf.extend_from_slice(body);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref_pos = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for off in offsets.iter().skip(1) {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root {root_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n", objects.len() + 1).as_bytes());
        pdf
    }

    fn flate_stream(dict_extra: &str, payload: &[u8]) -> Vec<u8> {
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(payload).unwrap();
        let compressed = enc.finish().unwrap();
        let mut out = format!("<< {dict_extra} /Filter /FlateDecode /Length {} >>\nstream\n", compressed.len()).into_bytes();
        out.extend_from_slice(&compressed);
        out.extend_from_slice(b"\nendstream");
        out
    }

    #[test]
    fn extracts_flatedecode_and_rejects_bomb() {
        let payload = b"%MathType!MTEF!2!1!+-\n%feaahqart1!\n%MathType!End!MTEF!\n";
        let pdf = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R >>".to_vec(),
                flate_stream("", payload),
            ],
            1,
        );
        let extracted = extract_mtef_payload(&pdf, 0).expect("flate stream");
        assert!(extracted.starts_with(b"MathType!MTEF!"));

        // A compressed stream expanding past MAX_STREAM_BYTES must be rejected cleanly.
        let bomb_raw = vec![b'A'; MAX_STREAM_BYTES + 1024];
        let bomb_pdf = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R >>".to_vec(),
                flate_stream("", &bomb_raw),
            ],
            1,
        );
        assert!(extract_mtef_payload(&bomb_pdf, 0).is_none());
    }

    #[test]
    fn extracts_from_metadata_nested_form_xobject_and_ole_stream() {
        // 1. Catalog /Metadata stream
        let meta = b"<x:xmpmeta><dc:description>MathType!MTEF!2!1!+-\nfeaahqart1!\nMathType!End!MTEF!</dc:description></x:xmpmeta>";
        let pdf_meta = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
                flate_stream("/Type /Metadata /Subtype /XML", meta),
            ],
            1,
        );
        assert!(extract_mtef_payload(&pdf_meta, 0).is_some());

        // 2. Nested Form XObject (/Page -> /Fm1 Do -> /Fm2 Do)
        let pdf_nested = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 6 0 R /Resources << /XObject << /Fm1 4 0 R >> >> >>".to_vec(),
                b"<< /Type /XObject /Subtype /Form /BBox [0 0 60 24] /Resources << /XObject << /Fm2 5 0 R >> >> /Length 8 >>\nstream\n/Fm2 Do\n\nendstream"
                    .to_vec(),
                flate_stream("/Type /XObject /Subtype /Form /BBox [0 0 60 24]", b"%MathType!MTEF!2!1!+-\n%feaahqart1!\n"),
                b"<< /Length 8 >>\nstream\n/Fm1 Do\n\nendstream".to_vec(),
            ],
            1,
        );
        assert!(extract_mtef_payload(&pdf_nested, 0).is_some());

        // 3. OLE Equation Native 28-byte header + MTEF v5
        let mut ole = vec![0u8; 28];
        ole[0] = 28;
        ole.extend_from_slice(&[5, 1, 1, 7, 0, b'D', b'S', b'M', b'T', 0, 0]);
        let pdf_ole = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R >>".to_vec(),
                flate_stream("", &ole),
            ],
            1,
        );
        assert_eq!(extract_mtef_payload(&pdf_ole, 0), Some(ole));
    }

    #[test]
    fn multipage_pdf_isolates_selected_page() {
        let p1 = b"%MathType!MTEF!2!1!+-\n%aaaa!\n";
        let p2 = b"%MathType!MTEF!2!1!+-\n%bbbb!\n";
        let pdf = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 3 /Kids [3 0 R 4 0 R 5 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 6 0 R >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 7 0 R >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
                flate_stream("", p1),
                flate_stream("", p2),
            ],
            1,
        );
        assert!(extract_mtef_payload(&pdf, 0).unwrap().windows(4).any(|w| w == b"aaaa"));
        assert!(extract_mtef_payload(&pdf, 1).unwrap().windows(4).any(|w| w == b"bbbb"));
        assert!(extract_mtef_payload(&pdf, 2).is_none());
        assert!(extract_mtef_payload(&pdf, 99).is_none());
    }

    #[test]
    fn multipage_shared_and_inherited_resources_only_scan_invoked_forms() {
        let eq_p1 = b"%MathType!MTEF!2!1!+-\n%aaaa!\n";
        // Pages 1 and 2 inherit /Resources from /Pages (obj 2), which contains /Fm1 (obj 5).
        // Only Page 1 invokes `/Fm1 Do`; Page 2 draws nothing and must return None.
        let pdf = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] /Resources << /XObject << /Fm1 5 0 R >> >> >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 6 0 R >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 7 0 R >>".to_vec(),
                flate_stream("/Type /XObject /Subtype /Form /BBox [0 0 60 24]", eq_p1),
                b"<< /Length 8 >>\nstream\n/Fm1 Do\n\nendstream".to_vec(),
                b"<< /Length 0 >>\nstream\n\nendstream".to_vec(),
            ],
            1,
        );
        assert!(extract_mtef_payload(&pdf, 0).unwrap().windows(4).any(|w| w == b"aaaa"));
        assert!(extract_mtef_payload(&pdf, 1).is_none());
    }

    #[test]
    fn contents_array_preserves_split_do_and_enforces_aggregate_budget() {
        // 1. `/Fm1` at end of stream 1 and `Do` at start of stream 2 must still resolve `/Fm1`.
        let eq = b"%MathType!MTEF!2!1!+-\n%split!\n";
        let pdf_split = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents [5 0 R 6 0 R] /Resources << /XObject << /Fm1 7 0 R >> >> >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
                b"<< /Length 4 >>\nstream\n/Fm1\nendstream".to_vec(),
                b"<< /Length 2 >>\nstream\nDo\nendstream".to_vec(),
                flate_stream("/Type /XObject /Subtype /Form /BBox [0 0 60 24]", eq),
            ],
            1,
        );
        assert!(extract_mtef_payload(&pdf_split, 0).unwrap().windows(5).any(|w| w == b"split"));
        assert!(extract_mtef_payload(&pdf_split, 1).is_none());

        // 2. Two `/Contents` streams whose individual sizes are <= MAX_STREAM_BYTES but whose
        //    aggregate decoded size exceeds MAX_STREAM_BYTES must abort and return None.
        let half_plus = vec![b' '; (MAX_STREAM_BYTES / 2) + 1024];
        let mut second = vec![b' '; (MAX_STREAM_BYTES / 2) + 1024];
        second.extend_from_slice(b"/Fm1 Do");
        let pdf_over_budget = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents [5 0 R 6 0 R] /Resources << /XObject << /Fm1 7 0 R >> >> >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
                flate_stream("", &half_plus),
                flate_stream("", &second),
                flate_stream("/Type /XObject /Subtype /Form /BBox [0 0 60 24]", eq),
            ],
            1,
        );
        assert!(extract_mtef_payload(&pdf_over_budget, 0).is_none());
    }

    const EQ_FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 60 24]";

    fn plain_stream(dict_extra: &str, payload: &[u8]) -> Vec<u8> {
        let mut out = format!("<< {dict_extra} /Length {} >>\nstream\n", payload.len()).into_bytes();
        out.extend_from_slice(payload);
        out.extend_from_slice(b"\nendstream");
        out
    }

    /// Two pages; page 1 has `contents` (objects 6 onwards) and `/Fm1` (object 5) holding an equation.
    fn two_page_pdf(contents: Vec<Vec<u8>>) -> Vec<u8> {
        let refs: Vec<String> = (0..contents.len()).map(|i| format!("{} 0 R", i + 6)).collect();
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents [{}] /Resources << /XObject << /Fm1 5 0 R >> >> >>",
                refs.join(" ")
            )
            .into_bytes(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
            flate_stream(EQ_FORM, b"%MathType!MTEF!2!1!+-\n%form!\n"),
        ];
        objects.extend(contents);
        build_pdf(&objects, 1)
    }

    /// One blank page, then `fillers`, then an equation stream no page refers to.
    fn filler_pdf(filler: &[u8], fillers: usize) -> Vec<u8> {
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
        ];
        objects.extend(std::iter::repeat_n(filler.to_vec(), fillers));
        objects.push(flate_stream("", b"%MathType!MTEF!2!1!+-\n%last!\n"));
        build_pdf(&objects, 1)
    }

    #[test]
    fn object_scan_shares_one_decoded_byte_budget() {
        let filler = flate_stream("", &vec![0u8; MAX_STREAM_BYTES]);
        let fit = MAX_SCAN_BYTES / MAX_STREAM_BYTES;
        assert!(extract_mtef_payload(&filler_pdf(&filler, fit - 1), 0).is_some());
        assert!(extract_mtef_payload(&filler_pdf(&filler, fit), 0).is_none());
    }

    #[test]
    fn object_scan_budget_counts_streams_that_fail_part_way() {
        // A wrong Adler-32 trailer: the whole stream inflates, then decoding fails.
        let mut filler = flate_stream("", &vec![0u8; MAX_STREAM_BYTES]);
        let check = filler.len() - b"\nendstream".len() - 1;
        filler[check] ^= 0xff;
        let fit = MAX_SCAN_BYTES / MAX_STREAM_BYTES;
        // Unsupported or broken streams are still skipped while budget remains.
        assert!(extract_mtef_payload(&filler_pdf(&filler, 1), 0).is_some());
        assert!(extract_mtef_payload(&filler_pdf(&filler, fit + 1), 0).is_none());
    }

    #[test]
    fn contents_comment_does_not_swallow_the_next_stream() {
        for second in [&b"/Fm1 Do"[..], b" /Fm1 Do"] {
            let pdf = two_page_pdf(vec![plain_stream("", b"q Q % note"), plain_stream("", second)]);
            assert!(extract_mtef_payload(&pdf, 0).is_some(), "second stream {second:?}");
        }
    }

    #[test]
    fn contents_separator_is_charged_only_when_inserted() {
        let mut first = vec![b' '; MAX_STREAM_BYTES - 1];
        let tail = first.len() - b"/Fm1 Do".len();
        first[tail..].copy_from_slice(b"/Fm1 Do");
        let pdf = two_page_pdf(vec![flate_stream("", &first), plain_stream("", b"\n")]);
        assert!(extract_mtef_payload(&pdf, 0).is_some());
    }

    #[test]
    fn undecodable_contents_stream_never_joins_its_neighbours() {
        // The complete content is `/Fm1 MP /Actual Do`: `/Fm1` is never invoked.
        let pdf = two_page_pdf(vec![
            plain_stream("", b"/Fm1 "),
            plain_stream("/Filter /ASCIIHexDecode", b"4D50202F41637475616C20>"),
            plain_stream("", b"Do"),
        ]);
        assert!(extract_mtef_payload(&pdf, 0).is_none());
    }

    const TEXT: &[u8] = b"%MathType!MTEF!2!1!+-\n%raw!\n";

    /// One page with `contents` (objects 5 onwards), then an equation stream (object 4) no page refers to.
    fn one_page_pdf(contents: Vec<Vec<u8>>) -> Vec<u8> {
        let refs: Vec<String> = (0..contents.len()).map(|i| format!("{} 0 R", i + 5)).collect();
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents [{}] >>", refs.join(" ")).into_bytes(),
            flate_stream("", b"%MathType!MTEF!2!1!+-\n%orphan!\n"),
        ];
        objects.extend(contents);
        build_pdf(&objects, 1)
    }

    /// One page invoking the Forms `forms` in order.
    fn forms_pdf(forms: Vec<Vec<u8>>) -> Vec<u8> {
        forms_pdf_with("", forms, None)
    }

    /// [`forms_pdf`] with `catalog` added to the document catalog, and `extra` as the object after
    /// the last Form, which the page does not invoke.
    fn forms_pdf_with(catalog: &str, forms: Vec<Vec<u8>>, extra: Option<Vec<u8>>) -> Vec<u8> {
        let names: String = (0..forms.len()).map(|i| format!("/F{i} {} 0 R ", i + 5)).collect();
        let invoke: String = (0..forms.len()).map(|i| format!("/F{i} Do\n")).collect();
        let mut objects = vec![
            format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R /Resources << /XObject << {names}>> >> >>").into_bytes(),
            plain_stream("", invoke.as_bytes()),
        ];
        objects.extend(forms);
        objects.extend(extra);
        build_pdf(&objects, 1)
    }

    #[test]
    fn invoked_forms_share_the_decoded_byte_budget() {
        let filler = flate_stream(EQ_FORM, &vec![0u8; MAX_STREAM_BYTES]);
        let fit = MAX_SCAN_BYTES / MAX_STREAM_BYTES;
        let pdf = |fillers: usize| {
            let mut forms = vec![filler.clone(); fillers];
            forms.push(flate_stream(EQ_FORM, TEXT));
            forms_pdf(forms)
        };
        assert!(extract_mtef_payload(&pdf(fit - 2), 0).is_some());
        assert!(extract_mtef_payload(&pdf(fit), 0).is_none());
    }

    #[test]
    fn a_form_that_spends_the_budget_exactly_aborts_the_scan() {
        let fit = MAX_SCAN_BYTES / MAX_STREAM_BYTES;
        // The page's own `/Fn Do` lines are paid for from the same budget.
        let contents = fit * "/F0 Do\n".len();
        let pdf = |spare: usize| {
            let mut forms = vec![flate_stream(EQ_FORM, &vec![0u8; MAX_STREAM_BYTES]); fit - 1];
            forms.push(flate_stream(EQ_FORM, &vec![0u8; MAX_STREAM_BYTES - contents - spare]));
            let catalog = format!("/Metadata {} 0 R", forms.len() + 5);
            forms_pdf_with(&catalog, forms, Some(flate_stream("", TEXT)))
        };
        let page_scan = |bytes: Vec<u8>| {
            let pdf = Pdf::new(bytes).expect("test PDF");
            scan_page_for_mtef(&pdf, pdf.pages()[0].raw(), &mut Budget(MAX_SCAN_BYTES))
        };
        assert!(page_scan(pdf(0)).is_err(), "spent budget");
        assert!(extract_mtef_payload(&pdf(0), 0).is_none());
        // Control: with room left the scan finishes and the metadata is read.
        assert!(matches!(page_scan(pdf(1024)), Ok(None)));
        assert!(extract_mtef_payload(&pdf(1024), 0).is_some());
    }

    #[test]
    fn an_undecodable_invoked_form_stops_the_scan() {
        let bad = plain_stream(&format!("{EQ_FORM} /Filter /ASCIIHexDecode"), b"20>");
        let pdf = forms_pdf(vec![bad, flate_stream(EQ_FORM, TEXT)]);
        assert!(extract_mtef_payload(&pdf, 0).is_none());
    }

    #[test]
    fn a_spent_budget_stops_the_object_scan_before_later_dictionaries() {
        let filler = flate_stream("", &vec![0u8; MAX_STREAM_BYTES]);
        let pdf = |fillers: usize| {
            let mut objects = vec![
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
            ];
            objects.extend(std::iter::repeat_n(filler.clone(), fillers));
            objects.push(b"<< /Title (MathType!MTEF!2!1!+-) >>".to_vec());
            build_pdf(&objects, 1)
        };
        let fit = MAX_SCAN_BYTES / MAX_STREAM_BYTES;
        assert!(extract_mtef_payload(&pdf(fit - 1), 0).is_some());
        assert!(extract_mtef_payload(&pdf(fit), 0).is_none());
    }

    #[test]
    fn an_aborted_page_scan_never_reaches_the_fallbacks() {
        let hex = plain_stream("/Filter /ASCIIHexDecode", b"20>");
        assert!(extract_mtef_payload(&one_page_pdf(vec![hex]), 0).is_none(), "undecodable stream in an array");
        let single = build_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R >>".to_vec(),
                plain_stream("/Filter /ASCIIHexDecode", b"20>"),
                flate_stream("", TEXT),
            ],
            1,
        );
        assert!(extract_mtef_payload(&single, 0).is_none(), "undecodable single stream");
        let many = vec![plain_stream("", b"q Q"); MAX_CONTENTS_STREAMS + 1];
        assert!(extract_mtef_payload(&one_page_pdf(many), 0).is_none(), "more streams than are read");
        // Control: a page read to its end still falls back.
        assert!(extract_mtef_payload(&one_page_pdf(vec![plain_stream("", b"q Q")]), 0).is_some());
    }

    #[test]
    fn a_truncated_object_scan_never_reaches_the_raw_bytes() {
        let with_comment = |mut pdf: Vec<u8>| {
            pdf.extend_from_slice(TEXT);
            pdf
        };
        let pdf = |fillers: Vec<Vec<u8>>| {
            let mut objects = vec![
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] >>".to_vec(),
            ];
            objects.extend(fillers);
            with_comment(build_pdf(&objects, 1))
        };
        // Control: a plain no-match still searches the raw bytes.
        assert!(extract_mtef_payload(&pdf(vec![]), 0).is_some());
        let big = flate_stream("", &vec![0u8; MAX_STREAM_BYTES]);
        assert!(extract_mtef_payload(&pdf(vec![big; MAX_SCAN_BYTES / MAX_STREAM_BYTES + 1]), 0).is_none(), "byte budget");
        assert!(extract_mtef_payload(&pdf(vec![b"<< >>".to_vec(); MAX_OBJECTS_SCANNED]), 0).is_none(), "object cap");
    }

    #[test]
    fn an_equation_is_returned_only_once_the_whole_page_is_scanned() {
        const LZW: &str = "/Subtype /Form /Filter /LZWDecode";
        let good = flate_stream(EQ_FORM, b"q Q\n");
        let bad = plain_stream(LZW, b"????");
        // In a Form, ahead of another Form.
        assert!(extract_mtef_payload(&forms_pdf(vec![flate_stream(EQ_FORM, TEXT), good]), 0).is_some());
        assert_eq!(extract_mtef_payload(&forms_pdf(vec![flate_stream(EQ_FORM, TEXT), bad.clone()]), 0), None);
        // In the page contents, ahead of a Form it invokes.
        let page = |form: Vec<u8>| {
            build_pdf(
                &[
                    b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                    b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 24] /Contents 4 0 R /Resources << /XObject << /F0 5 0 R >> >> >>".to_vec(),
                    plain_stream("", &[TEXT, b"/F0 Do\n"].concat()),
                    form,
                ],
                1,
            )
        };
        assert!(extract_mtef_payload(&page(flate_stream(EQ_FORM, b"q Q\n")), 0).is_some());
        assert_eq!(extract_mtef_payload(&page(bad), 0), None);
        // In one Contents stream, ahead of another.
        let second = |s: Vec<u8>| one_page_pdf(vec![plain_stream("", TEXT), s]);
        assert!(extract_mtef_payload(&second(plain_stream("", b"q Q\n")), 0).is_some());
        assert_eq!(extract_mtef_payload(&second(plain_stream("/Filter /LZWDecode", b"????")), 0), None);
    }

    #[test]
    fn a_broken_parent_chain_aborts_the_scan() {
        // A page with no `Resources` of its own; `parents` are objects 5 onwards.
        let pdf = |parents: Vec<String>| {
            let mut objects = vec![
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
                b"<< /Type /Page /Parent 5 0 R /MediaBox [0 0 60 24] /Contents 4 0 R >>".to_vec(),
                plain_stream("", TEXT),
            ];
            objects.extend(parents.into_iter().map(String::into_bytes));
            build_pdf(&objects, 1)
        };
        let chain = |n: usize| {
            let mut v: Vec<String> = (0..n - 1).map(|i| format!("<< /Parent {} 0 R >>", i + 6)).collect();
            v.push("<< >>".to_string());
            v
        };
        assert!(extract_mtef_payload(&pdf(chain(1)), 0).is_some(), "the chain ends");
        assert!(extract_mtef_payload(&pdf(chain(MAX_XOBJECT_DEPTH)), 0).is_some(), "the chain ends at the limit");
        for (name, parents) in [
            ("repeated", vec!["<< /Parent 5 0 R >>".to_string()]),
            ("unreadable", vec!["<< /Parent 99 0 R >>".to_string()]),
            ("missing", vec![]),
            ("too deep", chain(MAX_XOBJECT_DEPTH + 1)),
        ] {
            assert_eq!(extract_mtef_payload(&pdf(parents), 0), None, "{name}");
        }
    }
}
