//! Embedded EXIF, IPTC-IIM, and XMP metadata extraction for placed images via `craft-metadata`.

use std::collections::HashSet;

use designcraft_doc::ImageMetadata;

const MAX_IPTC_DATASETS: usize = 4096;
const MAX_IPTC_HEADLINE_BYTES: usize = 64 * 1024;

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn decode_iptc_text(data: &[u8], utf8: bool) -> Option<String> {
    if data.len() > MAX_IPTC_HEADLINE_BYTES {
        return None;
    }
    let decoded = match std::str::from_utf8(data) {
        Ok(s) => s.to_owned(),
        Err(_) if utf8 => String::from_utf8_lossy(data).into_owned(),
        Err(_) => data.iter().map(|&c| char::from(c)).collect(),
    };
    let trimmed = decoded.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Bounded fallback for IPTC-IIM dataset `2:105` (Headline), which the pinned `craft-metadata`
/// parser ignores. Preserves `1:90` (`ESC % G`) UTF-8 signalling with Latin-1 fallback.
fn iptc_headline(bytes: &[u8]) -> Option<String> {
    let mut utf8 = false;
    let mut i = 0usize;
    for _ in 0..MAX_IPTC_DATASETS {
        let header = bytes.get(i..i.checked_add(5)?)?;
        if header[0] != 0x1c {
            break;
        }
        let (rec, ds) = (header[1], header[2]);
        let raw_size = u16::from_be_bytes([header[3], header[4]]) as usize;
        let mut at = i.checked_add(5)?;
        let size = if raw_size & 0x8000 != 0 {
            let n = raw_size & 0x7fff;
            if n == 0 || n > 4 {
                break;
            }
            let len_end = at.checked_add(n)?;
            let len_bytes = bytes.get(at..len_end)?;
            at = len_end;
            len_bytes.iter().fold(0usize, |acc, &b| (acc << 8) | usize::from(b))
        } else {
            raw_size
        };
        let end = at.checked_add(size)?;
        let data = bytes.get(at..end)?;
        match (rec, ds) {
            (1, 90) => utf8 = data == b"\x1b%G",
            (2, 105) => {
                if let Some(headline) = decode_iptc_text(data, utf8) {
                    return Some(headline);
                }
            }
            _ => {}
        }
        i = end;
    }
    None
}

/// Extract embedded EXIF, IPTC-IIM, and XMP descriptive metadata from image bytes
/// (JPEG, PNG, WebP, TIFF, and other containers supported by `craft-metadata`).
///
/// Missing or malformed metadata blocks degrade gracefully to empty fields (`None` when
/// no metadata fields are present).
pub fn extract_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    let embedded = craft_metadata::embedded(bytes);
    if embedded.exif.is_none() && embedded.xmp.is_none() && embedded.iptc.is_none() {
        return None;
    }
    let m = craft_metadata::from_embedded(&embedded);
    let xmp = craft_metadata::embedded_xmp(&embedded).unwrap_or_else(|err| err.standard.map(|x| *x));
    let headline = xmp
        .as_ref()
        .and_then(|x| x.properties.get("photoshop:Headline"))
        .and_then(|vals| vals.iter().find_map(|v| non_empty(Some(v.clone()))))
        .or_else(|| embedded.iptc.as_deref().and_then(iptc_headline));
    let mut seen = HashSet::new();
    let keywords: Vec<String> = m
        .keywords
        .into_iter()
        .filter_map(|k| {
            let trimmed = k.trim();
            (!trimmed.is_empty() && seen.insert(trimmed.to_owned())).then(|| trimmed.to_owned())
        })
        .collect();
    let meta = ImageMetadata {
        title: non_empty(m.title),
        creator: non_empty(m.artist),
        description: non_empty(m.caption),
        headline,
        copyright: non_empty(m.copyright),
        date_created: m.capture_time.map(|d| d.to_iso()),
        keywords,
    };
    (!meta.is_empty()).then_some(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let len = (payload.len() + 2) as u16;
        let mut out = Vec::with_capacity(payload.len() + 4);
        out.extend_from_slice(&[0xff, marker]);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn iptc_ds(buf: &mut Vec<u8>, rec: u8, ds: u8, data: &[u8]) {
        buf.extend_from_slice(&[0x1c, rec, ds]);
        buf.extend_from_slice(&(data.len() as u16).to_be_bytes());
        buf.extend_from_slice(data);
    }

    fn app13_iptc(iptc: &[u8]) -> Vec<u8> {
        let mut payload = b"Photoshop 3.0\0".to_vec();
        payload.extend_from_slice(b"8BIM");
        payload.extend_from_slice(&0x0404u16.to_be_bytes());
        payload.extend_from_slice(&[0, 0]); // empty Pascal name padded to even
        payload.extend_from_slice(&(iptc.len() as u32).to_be_bytes());
        payload.extend_from_slice(iptc);
        if iptc.len() % 2 == 1 {
            payload.push(0);
        }
        jpeg_segment(0xed, &payload)
    }

    fn png_crc(kind: &[u8; 4], data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in kind.iter().chain(data) {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 12);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&png_crc(kind, data).to_be_bytes());
        out
    }

    fn inject_png_chunks(png: &[u8], chunks: &[Vec<u8>]) -> Vec<u8> {
        // Insert right before the 12-byte IEND chunk at the tail.
        let split = png.len() - 12;
        let mut out = Vec::with_capacity(png.len() + chunks.iter().map(Vec::len).sum::<usize>());
        out.extend_from_slice(&png[..split]);
        for c in chunks {
            out.extend_from_slice(c);
        }
        out.extend_from_slice(&png[split..]);
        out
    }

    fn webp_with_chunks(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for (fourcc, data) in chunks {
            body.extend_from_slice(*fourcc);
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    const SAMPLE_XMP: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    photoshop:Headline="Harbour Sunrise"
    photoshop:DateCreated="2025-07-14T06:15:00+02:00">
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">Morning Boats</rdf:li></rdf:Alt></dc:title>
   <dc:creator><rdf:Seq><rdf:li>Ada Lovelace</rdf:li></rdf:Seq></dc:creator>
   <dc:description><rdf:Alt><rdf:li xml:lang="x-default">Fishing boats leaving the harbour.</rdf:li></rdf:Alt></dc:description>
   <dc:rights><rdf:Alt><rdf:li xml:lang="x-default">© 2025 Ada Lovelace</rdf:li></rdf:Alt></dc:rights>
   <dc:subject><rdf:Bag><rdf:li>harbour</rdf:li><rdf:li>sunrise</rdf:li><rdf:li>harbour</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    #[test]
    fn extracts_exif_iptc_and_xmp_from_jpeg_with_precedence() {
        let exif_bytes = craft_metadata::write_exif(&craft_metadata::Metadata {
            artist: Some("EXIF Artist".into()),
            copyright: Some("EXIF Copyright".into()),
            caption: Some("EXIF Description".into()),
            capture_time: craft_metadata::DateTime::parse_exif("2024:06:01 13:45:59"),
            ..Default::default()
        });
        let mut exif_payload = b"Exif\0\0".to_vec();
        exif_payload.extend_from_slice(&exif_bytes);

        let mut iptc = Vec::new();
        iptc_ds(&mut iptc, 1, 90, b"\x1b%G");
        iptc_ds(&mut iptc, 2, 5, b"IPTC Title");
        iptc_ds(&mut iptc, 2, 25, b"coastal");
        iptc_ds(&mut iptc, 2, 80, b"IPTC Author");
        iptc_ds(&mut iptc, 2, 105, b"IPTC Headline");

        // EXIF + IPTC only: IPTC fills Title, Headline, and Keywords without clobbering EXIF Artist.
        let mut jpeg_exif_iptc = vec![0xff, 0xd8];
        jpeg_exif_iptc.extend_from_slice(&jpeg_segment(0xe1, &exif_payload));
        jpeg_exif_iptc.extend_from_slice(&app13_iptc(&iptc));
        jpeg_exif_iptc.extend_from_slice(&[0xff, 0xd9]);

        let m = extract_metadata(&jpeg_exif_iptc).expect("EXIF+IPTC metadata");
        assert_eq!(m.creator.as_deref(), Some("EXIF Artist"));
        assert_eq!(m.copyright.as_deref(), Some("EXIF Copyright"));
        assert_eq!(m.description.as_deref(), Some("EXIF Description"));
        assert_eq!(m.title.as_deref(), Some("IPTC Title"));
        assert_eq!(m.date_created.as_deref(), Some("2024-06-01T13:45:59"));
        assert_eq!(m.keywords, vec!["coastal"]);
        assert_eq!(m.headline.as_deref(), Some("IPTC Headline"));

        // Adding XMP overrides user fields including Headline.
        let mut xmp_payload = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        xmp_payload.extend_from_slice(SAMPLE_XMP.as_bytes());
        let mut jpeg_all = vec![0xff, 0xd8];
        jpeg_all.extend_from_slice(&jpeg_segment(0xe1, &exif_payload));
        jpeg_all.extend_from_slice(&app13_iptc(&iptc));
        jpeg_all.extend_from_slice(&jpeg_segment(0xe1, &xmp_payload));
        jpeg_all.extend_from_slice(&[0xff, 0xd9]);

        let m = extract_metadata(&jpeg_all).expect("JPEG XMP metadata");
        assert_eq!(m.title.as_deref(), Some("Morning Boats"));
        assert_eq!(m.creator.as_deref(), Some("Ada Lovelace"));
        assert_eq!(m.description.as_deref(), Some("Fishing boats leaving the harbour."));
        assert_eq!(m.headline.as_deref(), Some("Harbour Sunrise"));
        assert_eq!(m.copyright.as_deref(), Some("© 2025 Ada Lovelace"));
        // EXIF capture_time takes precedence over XMP DateCreated when both are present.
        assert_eq!(m.date_created.as_deref(), Some("2024-06-01T13:45:59"));
        assert_eq!(m.keywords, vec!["harbour", "sunrise"]);

        // XMP-only JPEG supplies DateCreated from photoshop:DateCreated.
        let mut jpeg_xmp_only = vec![0xff, 0xd8];
        jpeg_xmp_only.extend_from_slice(&jpeg_segment(0xe1, &xmp_payload));
        jpeg_xmp_only.extend_from_slice(&[0xff, 0xd9]);
        let m = extract_metadata(&jpeg_xmp_only).expect("JPEG XMP-only metadata");
        assert_eq!(m.date_created.as_deref(), Some("2025-07-14T06:15:00+02:00"));
    }

    #[test]
    fn extracts_iptc_only_headline_with_latin1_extended_and_malformed_bounds() {
        let jpeg_with_iptc = |iptc: &[u8]| {
            let mut out = vec![0xff, 0xd8];
            out.extend_from_slice(&app13_iptc(iptc));
            out.extend_from_slice(&[0xff, 0xd9]);
            out
        };

        // IPTC-only JPEG with dataset 2:105 only.
        let mut plain = Vec::new();
        iptc_ds(&mut plain, 2, 105, b"News headline");
        let m = extract_metadata(&jpeg_with_iptc(&plain)).expect("IPTC-only headline");
        assert_eq!(m, ImageMetadata { headline: Some("News headline".into()), ..Default::default() });

        // Latin-1 fallback when 1:90 UTF-8 marker is absent, trimming trailing NUL.
        let mut latin1 = Vec::new();
        iptc_ds(&mut latin1, 2, 105, b"Caf\xe9 Headline\0");
        assert_eq!(extract_metadata(&jpeg_with_iptc(&latin1)).and_then(|m| m.headline).as_deref(), Some("Café Headline"));

        // Extended-length IPTC dataset (size bit 15 set, 2-byte length).
        let mut ext = vec![0x1c, 2, 105, 0x80, 0x02, 0x00, 0x04];
        ext.extend_from_slice(b"News");
        assert_eq!(extract_metadata(&jpeg_with_iptc(&ext)).and_then(|m| m.headline).as_deref(), Some("News"));

        // Hostile / malformed / unbounded extended-length IPTC streams degrade safely to None.
        for hostile in [
            &[0x1c, 2, 105, 0x80, 0x00][..],
            &[0x1c, 2, 105, 0x80, 0x05, 0, 0, 0, 0, 1],
            &[0x1c, 2, 105, 0x80, 0x04, 0xff, 0xff, 0xff, 0xff],
            &[0x1c, 2, 105, 0x00, 0x10, b'a', b'b'],
        ] {
            assert_eq!(iptc_headline(hostile), None);
        }
    }

    #[test]
    fn extracts_exif_and_xmp_from_png_webp_and_tiff() {
        let exif = craft_metadata::write_exif(&craft_metadata::Metadata {
            artist: Some("Grace Hopper".into()),
            copyright: Some("Public Domain".into()),
            caption: Some("Test frame".into()),
            capture_time: craft_metadata::DateTime::parse_exif("2023:03:15 09:00:00"),
            ..Default::default()
        });

        // TIFF: the EXIF block itself is a valid TIFF stream.
        let tiff_meta = extract_metadata(&exif).expect("TIFF metadata");
        assert_eq!(tiff_meta.creator.as_deref(), Some("Grace Hopper"));
        assert_eq!(tiff_meta.copyright.as_deref(), Some("Public Domain"));
        assert_eq!(tiff_meta.description.as_deref(), Some("Test frame"));
        assert_eq!(tiff_meta.date_created.as_deref(), Some("2023-03-15T09:00:00"));

        // PNG: eXIf + iTXt XMP chunks.
        let base_png = crate::png_from_rgba(1, 1, vec![0, 0, 0, 255]).unwrap();
        assert_eq!(extract_metadata(&base_png), None, "plain PNG has no metadata");
        let mut itxt = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
        itxt.extend_from_slice(SAMPLE_XMP.as_bytes());
        let png = inject_png_chunks(&base_png, &[png_chunk(b"eXIf", &exif), png_chunk(b"iTXt", &itxt)]);
        let png_meta = extract_metadata(&png).expect("PNG metadata");
        assert_eq!(png_meta.headline.as_deref(), Some("Harbour Sunrise"));
        assert_eq!(png_meta.creator.as_deref(), Some("Ada Lovelace"));

        // WebP: RIFF EXIF + XMP chunks.
        let webp = webp_with_chunks(&[(b"EXIF", &exif), (b"XMP ", SAMPLE_XMP.as_bytes())]);
        let webp_meta = extract_metadata(&webp).expect("WebP metadata");
        assert_eq!(webp_meta.headline.as_deref(), Some("Harbour Sunrise"));
        assert_eq!(webp_meta.title.as_deref(), Some("Morning Boats"));
    }

    #[test]
    fn missing_or_malformed_metadata_degrades_gracefully() {
        let mut bad_xmp_jpeg = vec![0xff, 0xd8];
        let mut bad_xmp = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        bad_xmp.extend_from_slice(b"<x:xmpmeta><unclosed");
        bad_xmp_jpeg.extend_from_slice(&jpeg_segment(0xe1, &bad_xmp));
        bad_xmp_jpeg.extend_from_slice(&jpeg_segment(0xe1, b"Exif\0\0not-a-tiff"));
        bad_xmp_jpeg.extend_from_slice(&app13_iptc(&[0x1c, 2, 5, 0xff, 0xff]));
        bad_xmp_jpeg.extend_from_slice(&[0xff, 0xd9]);

        for hostile in [
            &[][..],
            b"not an image",
            &[0xff, 0xd8, 0xff, 0xe1, 0x00],
            &bad_xmp_jpeg,
            b"RIFF\x10\x00\x00\x00WEBPEXIF\xff\xff\x00\x00",
            b"II*\0\xff\xff\xff\xff",
        ] {
            assert_eq!(extract_metadata(hostile), None);
        }
    }
}
