//! Find Missing Links: missing graphics looked for by name in folder trees (the document's
//! folder and the folders of its other links by default), each relinked to the first file that
//! holds its bytes (`links.findMissing`). [`search_missing`] only reads files and takes owned
//! data, so the app runs it on a thread of its own after opening a document, then hands what it
//! found to `links.findMissing {found}`.

use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
use craft_docpath::links::{FileInfo, FolderEntry, LinkFiles, LinkIdentity, SystemLinkFiles};
use designcraft_doc::AssetId;
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;

#[cfg(not(target_arch = "wasm32"))]
use super::{ImageChecks, image_status, put_relinked, relinked_file, same_recorded_file, size, sought_missing, stored_file_name};
use crate::{Result, Session};

/// The most default search folders: the document's folder and the folders of its OK links.
const MAX_DEFAULT_ROOTS: usize = 8;

/// The most files indexed in each folder tree `links.findMissing` searches.
pub const FILES_PER_ROOT: usize = 20_000;

/// A missing graphic to look for, copied out of the document so a thread can search for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingLink {
    /// The graphic.
    pub asset: AssetId,
    /// Its stored link (the path it was placed from).
    pub stored: String,
    /// The size in bytes of the file it was read from, when recorded.
    pub size: Option<u64>,
    /// The content hash of the bytes it was read from (`sha256:…`), when recorded.
    pub hash: Option<String>,
}

/// What [`search_missing`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissingSearch {
    /// Each graphic found, with the file that holds its bytes.
    pub found: Vec<(AssetId, PathBuf)>,
    /// The graphics no file was found for, in the order they were given.
    pub not_found: Vec<AssetId>,
    /// A folder tree held more files than the limit, so part of it wasn't searched.
    pub truncated: bool,
}

/// Where Find Missing Links looks by default: the folder of the document at `doc_path` (its whole
/// tree), then `ok_link_dirs` (the folders of the document's links that are OK, in link order),
/// each once, at most 8 in all. An unsaved document (`None`) has nowhere to look.
pub fn default_search_roots(doc_path: Option<&Path>, ok_link_dirs: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let Some(folder) = doc_path.and_then(Path::parent) else { return Vec::new() };
    let mut roots = vec![folder.to_path_buf()];
    for dir in ok_link_dirs {
        if roots.len() >= MAX_DEFAULT_ROOTS {
            break;
        }
        if !dir.as_os_str().is_empty() && !roots.contains(&dir) {
            roots.push(dir);
        }
    }
    roots
}

/// Looks for each of `links` in the folder trees `roots`, indexing at most `limit` files in each:
/// a file counts when its whole name is the link's file name (any case), it is a regular file
/// this session may read, its size is the recorded `size`, and its bytes have the recorded `hash`
/// (read only for files of the right size). A link with neither is found by name alone (IDML
/// imports and older documents record none). The first file that passes wins, roots in order,
/// then craft-docpath's `rank` order. A root this session may not read is skipped. A link whose
/// file name isn't a plain name (on Unix, `a\b.png` is one file's name, never `b.png` in a folder
/// `a`) is not looked for. `cancelled` is asked between folders and between files; once it says
/// yes, the links not yet found are reported not found.
///
/// Reads files and takes no document: run it on a thread. Desktop only; on the web nothing is
/// found.
pub fn search_missing(links: &[MissingLink], roots: &[PathBuf], limit: usize, cancelled: &dyn Fn() -> bool) -> MissingSearch {
    let mut out = MissingSearch::default();
    #[cfg(not(target_arch = "wasm32"))]
    search_roots(links, roots, limit, cancelled, &mut out);
    #[cfg(target_arch = "wasm32")]
    let _ = (roots, limit, cancelled);
    out.not_found = links.iter().map(|l| l.asset).filter(|a| !out.found.iter().any(|(f, _)| f == a)).collect();
    out
}

/// Fills `out.found` and `out.truncated` ([`search_missing`]).
#[cfg(not(target_arch = "wasm32"))]
fn search_roots(links: &[MissingLink], roots: &[PathBuf], limit: usize, cancelled: &dyn Fn() -> bool, out: &mut MissingSearch) {
    use craft_docpath::links::{Candidate, CandidateProblem, Link, LinkSearch, MatchCriteria, SearchEnd, SearchUpdate};

    // Each searchable link with its plain file name; the others are never found.
    let mut left: Vec<(&MissingLink, &str)> = links
        .iter()
        .filter_map(|l| {
            let name = stored_file_name(&l.stored);
            (!name.is_empty() && !name.contains(['/', '\\'])).then_some((l, name))
        })
        .collect();
    let criteria = MatchCriteria { file_name: true, extension: true, same_file: false };
    for root in roots {
        if left.is_empty() || cancelled() {
            break;
        }
        if crate::file_access::check_read(root).is_err() {
            continue;
        }
        let search = LinkSearch { root: root.clone(), exact_names: true, criteria, limit };
        let wanted: Vec<Link<usize>> = left
            .iter()
            .enumerate()
            .map(|(i, (_, name))| Link { key: i, name: String::new(), stored: (*name).to_string(), identity: None, page: None, embedded: false })
            .collect();
        let checker = |link: &Link<usize>, mut c: Candidate| {
            if !c.ok {
                return c;
            }
            if let Some(why) = left.get(link.key).and_then(|(m, _)| refusal(m, &c)) {
                c.ok = false;
                c.score = c.score.saturating_sub(1);
                c.problems.push(CandidateProblem::Other(why));
            }
            c
        };
        let mut hits: Vec<Option<PathBuf>> = vec![None; left.len()];
        let end = search.run(&wanted, &CheckedLinkFiles, &checker, cancelled, &mut |update| {
            // Each link's hits come best first: the first that passes wins.
            if let SearchUpdate::Hit(hit) = update
                && hit.candidate.ok
                && let Some(slot) = hits.get_mut(hit.link)
                && slot.is_none()
            {
                *slot = Some(hit.candidate.path);
            }
        });
        out.truncated |= matches!(end, SearchEnd::Truncated { .. });
        let mut i = 0;
        left.retain(|(m, _)| {
            let hit = hits[i].take();
            i += 1;
            match hit {
                Some(path) => {
                    out.found.push((m.asset, path));
                    false
                }
                None => true,
            }
        });
        if matches!(end, SearchEnd::Cancelled) {
            break;
        }
    }
}

/// The file system as the search sees it: a folder, file or symbolic link target outside the
/// automation read roots is not there, so nothing outside them is listed or read, not even to
/// identify a candidate the checker would then refuse.
#[cfg(not(target_arch = "wasm32"))]
struct CheckedLinkFiles;

#[cfg(not(target_arch = "wasm32"))]
impl LinkFiles for CheckedLinkFiles {
    fn stat(&self, path: &Path) -> Option<FileInfo> {
        crate::file_access::check_read(path).ok()?;
        SystemLinkFiles.stat(path)
    }

    fn identity(&self, path: &Path) -> std::io::Result<LinkIdentity> {
        crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
        SystemLinkFiles.identity(path)
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<FolderEntry>> {
        crate::file_access::check_read(dir).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
        SystemLinkFiles.list(dir)
    }
}

/// Why the file of `c`, which has `m`'s file name, can't stand for `m`'s: outside the automation
/// read roots, another size, or other bytes than the recorded hash. `None` when it may.
#[cfg(not(target_arch = "wasm32"))]
fn refusal(m: &MissingLink, c: &craft_docpath::links::Candidate) -> Option<String> {
    if let Err(e) = crate::file_access::check_read(&c.path) {
        return Some(e);
    }
    let found = c.identity.as_ref().map(|i| i.size);
    if let (Some(want), Some(got)) = (m.size, found)
        && want != got
    {
        return Some(format!("{got} bytes, not {want}"));
    }
    let hash = m.hash.as_ref()?;
    let cap = designcraft_doc::asset_data::MAX_LINKED_BYTES;
    match crate::io::read_capped(&c.path, cap) {
        Ok(bytes) if bytes.len() as u64 <= cap && crate::asset_io::content_hash(&bytes) == *hash => None,
        Ok(_) => Some("other contents".to_string()),
        Err(e) => Some(e.to_string()),
    }
}

/// `links.findMissing`: relinks the missing graphics to the files a search finds (in `dirs`, by
/// default near the document) or the UI's background search found (`found`), in one undo step.
#[cfg(target_arch = "wasm32")]
pub(super) fn find_missing(_: &mut Session, _: &Value) -> Result<Value> {
    Err(super::bad("links.findMissing", "the web version can't search folders; use Relink to Folder…"))
}

/// `links.findMissing`: relinks the missing graphics to the files a search finds (in `dirs`, by
/// default near the document) or the UI's background search found (`found`), in one undo step.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn find_missing(s: &mut Session, p: &Value) -> Result<Value> {
    // The checks are lent to the search and always put back, whichever way it returns.
    let mut images = std::mem::take(&mut s.link_checks.images);
    let r = find_missing_with(s, p, &mut images);
    s.link_checks.images = images;
    r
}

#[cfg(not(target_arch = "wasm32"))]
fn find_missing_with(s: &mut Session, p: &Value, images: &mut ImageChecks) -> Result<Value> {
    const CMD: &str = "links.findMissing";
    let bad = |msg: &str| super::bad(CMD, msg);
    let absolute = |p: PathBuf| std::path::absolute(&p).unwrap_or(p);
    let found: Option<Vec<(AssetId, PathBuf)>> = match p.get("found") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let items = v.as_array().ok_or_else(|| bad("found must be [{asset, path}]"))?;
            let hit = |h: &Value| Some((AssetId(h.get("asset")?.as_u64()?), absolute(PathBuf::from(h.get("path")?.as_str()?))));
            Some(items.iter().map(hit).collect::<Option<_>>().ok_or_else(|| bad("found must be [{asset, path}]"))?)
        }
    };
    let dirs: Option<Vec<PathBuf>> = match p.get("dirs") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let items = v.as_array().ok_or_else(|| bad("dirs must be [path]"))?;
            let dirs = items.iter().map(|d| d.as_str().map(PathBuf::from)).collect::<Option<Vec<_>>>().ok_or_else(|| bad("dirs must be [path]"))?;
            for dir in &dirs {
                // Refused outright: a folder outside the automation read roots would only find nothing.
                crate::file_access::check_read(dir).map_err(|e| super::bad(CMD, e))?;
            }
            Some(dirs.into_iter().map(absolute).collect())
        }
    };
    let preserve = size::preserve_param(s, p);
    let st = s.doc()?;
    let (d, document) = (&st.doc, st.path.as_deref().map(Path::new));

    // The missing graphics ([`sought_missing`]: the open check may still say `checking`), and the
    // folders of the OK ones (default search roots).
    let mut missing = Vec::new();
    let mut ok_dirs = Vec::new();
    for a in d.assets.values() {
        let Some(link) = a.link.as_deref() else { continue };
        match image_status(a, document, images, Some(&st.links)).0 {
            status if sought_missing(a, status, document) => missing.push(MissingLink {
                asset: a.id,
                stored: link.to_string(),
                size: a.link_fingerprint.as_ref().map(|f| f.size),
                hash: a.link_hash.clone(),
            }),
            "ok" => ok_dirs.extend(crate::io::document_path(link, document).ok().and_then(|p| p.parent().map(Path::to_path_buf))),
            _ => {}
        }
    }
    let (hits, truncated) = match found {
        // Found by the UI's search: only graphics still missing, files still there and readable.
        Some(found) => {
            let hits = found
                .into_iter()
                .filter(|(aid, path)| {
                    missing.iter().any(|m| m.asset == *aid) && crate::file_access::check_read(path).is_ok() && crate::io::is_file(path)
                })
                .collect();
            (hits, false)
        }
        None => {
            let roots = dirs.unwrap_or_else(|| default_search_roots(document, ok_dirs));
            let r = search_missing(&missing, &roots, FILES_PER_ROOT, &|| false);
            (r.found, r.truncated)
        }
    };

    // Every replacement is loaded before any is put in: a file that can't be loaded is reported
    // and its graphic left as it was; the others still relink, in one edit.
    let mut fresh = Vec::new();
    let mut relinked = Vec::new();
    let mut failed = Vec::new();
    let mut warnings = Vec::new();
    for (aid, path) in hits {
        if fresh.iter().any(|(f, _, _)| *f == aid) {
            continue;
        }
        let Some(a) = d.assets.get(&aid) else { continue };
        match relinked_file(a, &path, document, false) {
            // A file whose bytes or size changed since the search is another graphic.
            Ok((asset, _, _)) if !same_recorded_file(a, &asset) => {}
            Ok((asset, natural, warning)) => {
                if let Some(w) = warning
                    && !warnings.contains(&w)
                {
                    warnings.push(w);
                }
                relinked.push(json!({"asset": aid.0, "name": a.name, "path": path.to_string_lossy()}));
                fresh.push((aid, asset, natural));
            }
            Err(e) => failed.push((aid, json!({"name": a.name, "error": e.to_string()}))),
        }
    }
    let not_found: Vec<&str> = missing
        .iter()
        .filter(|m| !fresh.iter().any(|(f, _, _)| *f == m.asset) && !failed.iter().any(|(f, _)| *f == m.asset))
        .filter_map(|m| d.assets.get(&m.asset).map(|a| a.name.as_str()))
        .collect();
    let mut result = json!({
        "relinked": relinked,
        "notFound": not_found,
        "failed": failed.into_iter().map(|(_, f)| f).collect::<Vec<_>>(),
        "truncated": truncated,
    });
    if !warnings.is_empty() {
        result["warnings"] = json!(warnings);
    }
    if !fresh.is_empty() {
        s.edit(|d, _| put_relinked(d, fresh, preserve, CMD))?;
        images.clear();
        designcraft_doc::asset_data::links_changed();
    }
    Ok(result)
}
