//! Relinking the others: after one missing graphic is relinked, the other missing graphics are
//! looked for where that relink says they went, and each one found is relinked in the same edit
//! (`links.relink`'s `findOthers`).

use std::path::Path;
use std::sync::Arc;

use craft_docpath::links::derive_remap;
use designcraft_doc::{Asset, AssetId};

use super::{ImageChecks, folder_candidate, image_status, relinked_file, same_recorded_file, sought_missing, stored_file_name};
use crate::{Result, Session};

/// What the search for the others found: each graphic's replacement with its natural size (for
/// [`super::put_relinked`]), and the names of the graphics that stay missing.
pub(super) struct Others {
    pub(super) found: Vec<(AssetId, Arc<Asset>, (f64, f64))>,
    pub(super) not_found: Vec<String>,
    pub(super) warnings: Vec<(AssetId, String)>,
}

/// The other missing graphics, found after the graphic `relinked` moves to the file at `new_path`;
/// `None` when that graphic isn't missing (a relink of a graphic that was found looks for nothing).
/// Each is relinked to the first file that may stand for its own, in this order:
/// 1. its stored link moved by the folder change the relink implies (craft-docpath's
///    `derive_remap`), so files that moved together with their subfolders are found;
/// 2. a file of its name in the new file's folder (`folder_match`, the Relink to Folder rule).
///
/// Reads the files it finds; nothing changes until the caller's edit puts the results in.
pub(super) fn find_others(s: &mut Session, relinked: AssetId, new_path: &Path) -> Result<Option<Others>> {
    // The checks are lent to the search and always put back, whichever way it returns.
    let mut images = std::mem::take(&mut s.link_checks.images);
    let r = find_others_with(s, relinked, new_path, &mut images);
    s.link_checks.images = images;
    r
}

fn find_others_with(s: &Session, relinked: AssetId, new_path: &Path, images: &mut ImageChecks) -> Result<Option<Others>> {
    let st = s.doc()?;
    let (d, document) = (&st.doc, st.path.as_deref().map(Path::new));
    let mut missing = |a: &Asset| sought_missing(a, image_status(a, document, images, Some(&st.links)).0, document);
    let Some(first) = d.assets.get(&relinked) else { return Ok(None) };
    if !missing(first.as_ref()) {
        return Ok(None);
    }
    // Absolute, as links are stored: a relative path would remap the others against the
    // working folder and then be resolved against the document's.
    let new_path = std::path::absolute(new_path).unwrap_or_else(|_| new_path.to_path_buf());
    let remap = first.link.as_deref().and_then(|old| derive_remap(old, &new_path.to_string_lossy()));
    let folder = new_path.parent();
    let mut others = Others { found: Vec::new(), not_found: Vec::new(), warnings: Vec::new() };
    for a in d.assets.values() {
        if a.id == relinked || !missing(a.as_ref()) {
            continue;
        }
        let Some(link) = a.link.as_deref() else { continue };
        let moved = remap.as_ref().and_then(|r| r.apply(link)).and_then(|p| crate::io::document_path(&p, document).ok());
        let beside = folder.and_then(|f| folder_candidate(stored_file_name(link), f, None)).filter(|b| moved.as_ref() != Some(b));
        match moved.into_iter().chain(beside).find_map(|p| candidate(a, &p, document)) {
            Some((fresh, natural, warning)) => {
                others.found.push((a.id, fresh, natural));
                if let Some(w) = warning {
                    others.warnings.push((a.id, w));
                }
            }
            None => others.not_found.push(a.name.clone()),
        }
    }
    Ok(Some(others))
}

/// `a` relinked to the file at `path`, with its natural size, when that file may stand for `a`'s:
/// a regular file this session may read that holds the bytes or the size `a` recorded
/// ([`same_recorded_file`]; a same-named file with other contents is another graphic).
fn candidate(a: &Asset, path: &Path, document: Option<&Path>) -> Option<(Arc<Asset>, (f64, f64), Option<String>)> {
    crate::file_access::check_read(path).ok()?;
    if !crate::io::is_file(path) {
        return None;
    }
    let (fresh, natural, warning) = relinked_file(a, path, document, false).ok()?;
    same_recorded_file(a, &fresh).then_some((fresh, natural, warning))
}
