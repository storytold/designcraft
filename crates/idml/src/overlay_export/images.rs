//! Add image data without reserializing the surrounding XML. Only handle the ordinary
//! Properties / Link form here. The full writer handles other layouts and large images.
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use craft_xml::Event;

use super::{NotKept, parts};

/// Embed the files read for the given IDML link paths. The original link stays in place.
/// Refuse the whole patch if any of these paths would still require an external file.
pub fn embed_links(package: &[u8], files: &HashMap<&str, Arc<Vec<u8>>>) -> Result<Vec<u8>, NotKept> {
    let refused = || NotKept("embedding linked images requires a new package".into());
    let mut reader = craft_idml::Package::open(package).map_err(|_| refused())?;
    let map = reader.xml("designmap.xml").map_err(|_| refused())?.ok_or_else(refused)?;
    let mut changes = parts::Parts::new();
    // Bound the combined size of the replacement parts, including repeated placements.
    let mut remaining = 64 << 20;
    let sources = map.elements().filter(|e| matches!(e.name.as_str(), "idPkg:Spread" | "idPkg:MasterSpread" | "idPkg:Story"));
    // The merge replaces entries by the archive's own names, which the designmap may write differently.
    for name in parts::entry_names(package, sources.filter_map(|e| e.attr("src")))? {
        let Some(bytes) = reader.part(&name).map_err(|_| refused())? else { continue };
        let xml = std::str::from_utf8(&bytes).map_err(|_| refused())?;
        if let Some(out) = patch(xml, files, remaining).ok_or_else(refused)? {
            remaining -= out.len();
            changes.insert(name, out);
        }
    }
    let bytes = parts::merge(package, &changes)?;
    // Import resolves lenient part names and can also find graphics outside these parts.
    let unresolved = std::cell::Cell::new(false);
    crate::import_idml_with(&bytes, &|link| {
        if files.contains_key(link) {
            unresolved.set(true);
        }
        None
    })
    .map_err(|_| refused())?;
    if unresolved.get() { Err(refused()) } else { Ok(bytes) }
}

#[derive(Default)]
struct Graphic {
    depth: usize,
    properties: Option<usize>,
    contents: bool,
    link: Option<(String, Range<usize>)>,
}

/// None refuses the patch, Some(None) leaves the part untouched.
fn patch(xml: &str, files: &HashMap<&str, Arc<Vec<u8>>>, limit: usize) -> Option<Option<Vec<u8>>> {
    let options = craft_xml::Options::default().strict().with_limits(craft_idml::xml_limits());
    let mut events = options.events(xml.as_bytes());
    let mut depth = 0;
    let mut graphic = None;
    let mut out = Vec::new();
    let mut cursor = 0;
    let mut size = xml.len();
    while let Some(event) = events.next().ok()? {
        let span = events.span();
        match event {
            Event::Start { name, attrs } => {
                depth += 1;
                if matches!(name.as_str(), "Image" | "PDF" | "EPS") {
                    if graphic.is_some() {
                        return None;
                    }
                    graphic = Some(Graphic { depth, ..Default::default() });
                } else if let Some(g) = &mut graphic {
                    match name.as_str() {
                        "Contents" => g.contents = true,
                        "Properties" if depth == g.depth + 1 && g.properties.is_none() && !xml.get(span.clone())?.ends_with("/>") => {
                            g.properties = Some(span.end);
                        }
                        "Link" if depth == g.depth + 1 => {
                            let (_, uri) = attrs.iter().find(|(k, _)| k == "LinkResourceURI")?;
                            g.link = Some((craft_idml::value::uri_to_path(uri), span));
                        }
                        _ => {}
                    }
                }
            }
            Event::End { .. } => {
                depth = depth.checked_sub(1)?;
                let Some(g) = graphic.take_if(|g| g.depth > depth) else { continue };
                let Some((path, link)) = g.link.filter(|_| !g.contents) else { continue };
                let Some(data) = files.get(path.as_str()) else { continue };
                let at = g.properties?;
                let tag = xml.get(link.clone())?;
                let normal = " StoredState=\"Normal\"";
                let state = tag.find(normal)? + link.start;
                // Don't match text inside a single-quoted attribute.
                if tag.contains('\'') || tag.matches(normal).count() != 1 {
                    return None;
                }
                let prefix = "<Contents><![CDATA[";
                let suffix = "]]></Contents>";
                size = size.checked_add(prefix.len() + data.len().div_ceil(3) * 4 + data.len() / 57 + suffix.len() + 2)?;
                if size > limit {
                    return None;
                }
                out.extend_from_slice(xml.get(cursor..at)?.as_bytes());
                out.extend_from_slice(prefix.as_bytes());
                out.extend_from_slice(crate::base64_encode(data).as_bytes());
                out.extend_from_slice(suffix.as_bytes());
                out.extend_from_slice(xml.get(at..state)?.as_bytes());
                out.extend_from_slice(b" StoredState=\"Embedded\"");
                cursor = state + normal.len();
            }
            _ => {}
        }
    }
    if cursor == 0 {
        return Some(None);
    }
    out.extend_from_slice(xml.get(cursor..)?.as_bytes());
    Some(Some(out))
}
