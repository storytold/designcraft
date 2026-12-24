//! Paths saved in a raster image (Photoshop image resources 2000–2997): in a PSD's image
//! resources, a JPEG's APP13 segments or a TIFF's Photoshop tag.

pub use craft_psd::path::{PsdKnot, PsdSubpath, SavedPath};

/// The paths saved in a PSD, JPEG or TIFF image, in file order, and the index among them of the
/// image's clipping path. Other formats have none. Knot coordinates are fractions of the image's
/// width and height. An error (in English) when the image resources can't be read: damaged, or
/// past the readers' size limits. A PSD's resources are read up to the first damaged record, and
/// that is an error only when no path precedes it.
pub fn saved_paths(bytes: &[u8]) -> Result<(Vec<SavedPath>, Option<usize>), String> {
    let wanted = |id: u16| craft_psd::path::SAVED_PATH_IDS.contains(&id) || id == craft_psd::resources::ids::CLIPPING_PATH;
    let resources = if crate::is_psd(bytes) {
        let head = craft_psd::HeadView::from_bytes(bytes).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in head.resources() {
            match r {
                Ok(r) if wanted(r.id) => out.push(r.into_owned()),
                Ok(_) => {}
                // The reader stops at a malformed record: the paths before it are still good, and
                // the damage is an error only when it leaves none.
                Err(e) if out.is_empty() => return Err(e.to_string()),
                Err(_) => break,
            }
        }
        out
    } else if let Some(blocks) = craft_image_codecs::jpeg_photoshop_resources(bytes).map_err(|e| e.to_string())? {
        craft_psd::tiff::resources_from_bytes(&blocks).map_err(|e| e.to_string())?.0
    } else if let (Some(tag), _) = craft_image_codecs::tiff_photoshop_tags(bytes) {
        craft_psd::tiff::resources_from_bytes(tag).map_err(|e| e.to_string())?.0
    } else {
        Vec::new()
    };
    Ok(craft_psd::path::saved_paths(&resources))
}
