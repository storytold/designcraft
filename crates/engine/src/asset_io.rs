//! Reading linked files' bytes for the document model ([`designcraft_doc::asset_data`]): the
//! [`Loader`] every [`crate::Session`] installs. Files are read through [`crate::io`] (the
//! automation roots of the loading thread apply) and only ever yield the bytes the link record
//! names: other bytes at the path are [`Unavailable::Modified`] and are never handed out.
//!
//! The web build installs no loader: its linked assets are [`Unavailable::NoLoader`].

use std::path::{Path, PathBuf};

use designcraft_doc::asset_data::{Loaded, Loader, MAX_LINKED_BYTES};
use designcraft_doc::{Fingerprint, LinkedSource, Unavailable};

/// Read linked files with [`FileLoader`] in this process (on the web: nothing to install).
pub fn install() {
    #[cfg(not(target_arch = "wasm32"))]
    designcraft_doc::asset_data::install_loader(std::sync::Arc::new(FileLoader));
}

/// The engine's [`Loader`]: [`read_linked`].
pub struct FileLoader;

impl Loader for FileLoader {
    fn load(&self, source: &LinkedSource, trusted: Option<Fingerprint>) -> Result<Loaded, Unavailable> {
        read_linked(source, trusted)
    }

    fn load_current(&self, source: &LinkedSource) -> Result<Vec<u8>, Unavailable> {
        read_current(source)
    }

    fn holds(&self, source: &LinkedSource, trusted: Option<Fingerprint>, kept: &[u8]) -> Result<Option<Fingerprint>, Unavailable> {
        still_holds(source, trusted, kept)
    }

    fn permits(&self, source: &LinkedSource) -> bool {
        let paths = candidates(source);
        // No candidate to read: the unconfined result (missing) stands.
        paths.is_empty() || paths.iter().any(|path| crate::file_access::check_read(path).is_ok())
    }

    fn permits_from(&self, source: &LinkedSource, from: Option<&Path>) -> bool {
        match from {
            Some(path) => crate::file_access::check_read(path).is_ok(),
            None => self.permits(source),
        }
    }

    fn scope(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        crate::file_access::current().hash(&mut h);
        h.finish()
    }
}

/// Whether a candidate file ([`candidates`]) still holds `kept`, the bytes read for `source`
/// earlier ([`Loader::holds`]): one of `source.len` bytes with the recorded or `trusted`
/// fingerprint (nothing is read), else one whose content hash is `source.hash`, or without a
/// hash whose bytes are `kept`. → the fingerprint of a file that was read to tell.
pub fn still_holds(source: &LinkedSource, trusted: Option<Fingerprint>, kept: &[u8]) -> Result<Option<Fingerprint>, Unavailable> {
    let mut seen = false;
    let mut denied = false;
    for path in candidates(source) {
        let meta = match candidate_metadata(&path) {
            Ok(m) => m,
            Err(Miss::Denied) => {
                denied = true;
                continue;
            }
            Err(_) => continue,
        };
        seen = true;
        let found = fingerprint_from(&meta);
        if found.size != source.len {
            continue;
        }
        if has_time(&found) && (Some(found) == source.fingerprint || Some(found) == trusted) {
            return Ok(None);
        }
        let bytes = match crate::io::read_capped(&path, source.len) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                denied = true;
                continue;
            }
            Err(_) => continue,
        };
        let same = match &source.hash {
            Some(hash) => *hash == content_hash(&bytes),
            None => bytes == kept,
        };
        if same {
            return Ok(has_time(&found).then_some(found));
        }
    }
    if denied {
        return Err(Unavailable::Denied);
    }
    Err(if seen { Unavailable::Modified } else { Unavailable::Missing })
}

/// The bytes of the first candidate file that exists, whatever they are (no fingerprint or hash
/// check): what an export uses for a link whose file has changed.
pub fn read_current(source: &LinkedSource) -> Result<Vec<u8>, Unavailable> {
    let mut denied = false;
    for path in candidates(source) {
        let meta = match candidate_metadata(&path) {
            Ok(m) => m,
            Err(Miss::Denied) => {
                denied = true;
                continue;
            }
            Err(_) => continue,
        };
        if meta.len() > MAX_LINKED_BYTES {
            return Err(Unavailable::TooLarge);
        }
        match crate::io::read_capped(&path, MAX_LINKED_BYTES) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => denied = true,
            Err(_) => {}
        }
    }
    Err(if denied { Unavailable::Denied } else { Unavailable::Missing })
}

/// `sha256:` and the hex digits of the SHA-256 of `bytes` ([`designcraft_doc::Asset::link_hash`]).
pub fn content_hash(bytes: &[u8]) -> String {
    use sha2::Digest;
    use std::fmt::Write;
    let digest = sha2::Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Size and modification time (whole seconds) from a file's metadata, as link records store them.
pub fn fingerprint_from(meta: &crate::io::Metadata) -> Fingerprint {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    Fingerprint { size: meta.len(), mtime }
}

/// Whether `f` has a modification time to tell the file by: [`fingerprint_from`] gives 0 where
/// the file system reports none, and two such files of one size would look the same.
pub fn has_time(f: &Fingerprint) -> bool {
    f.mtime != 0
}

/// The files that may hold `source`'s bytes, in the order they are tried: the absolute path,
/// then the relative one resolved against the document. Paths [`crate::io::document_path`]
/// refuses are left out.
pub fn candidates(source: &LinkedSource) -> Vec<PathBuf> {
    let document = source.document.as_deref();
    let mut out: Vec<PathBuf> = crate::io::document_path(&source.path, document).into_iter().collect();
    if let (Some(relative), Some(document)) = (source.relative.as_deref(), document)
        && let Ok(p) = crate::io::document_path(relative, Some(document))
        && !out.contains(&p)
    {
        out.push(p);
    }
    out
}

/// Why one candidate file doesn't serve.
enum Miss {
    Absent,
    Modified,
    TooLarge,
    Denied,
}

/// The bytes of the first candidate file ([`candidates`]) that holds `source`'s bytes: one of
/// `source.len` bytes whose fingerprint is `source.fingerprint` or `trusted`, or whose content
/// hash is `source.hash`. A source that records neither fingerprint nor hash is taken by its
/// size. The fingerprint of a file accepted by its hash is returned with the bytes.
pub fn read_linked(source: &LinkedSource, trusted: Option<Fingerprint>) -> Result<Loaded, Unavailable> {
    if source.len > MAX_LINKED_BYTES {
        return Err(Unavailable::TooLarge);
    }
    let mut worst = Miss::Absent;
    let mut denied = false;
    for path in candidates(source) {
        match read_candidate(&path, source, trusted) {
            Ok(loaded) => return Ok(loaded),
            Err(Miss::Absent) => {}
            Err(Miss::Denied) => denied = true,
            Err(miss @ Miss::TooLarge) => worst = miss,
            Err(Miss::Modified) => {
                if !matches!(worst, Miss::TooLarge) {
                    worst = Miss::Modified;
                }
            }
        }
    }
    if denied {
        return Err(Unavailable::Denied);
    }
    Err(match worst {
        Miss::Absent => Unavailable::Missing,
        Miss::Modified => Unavailable::Modified,
        Miss::TooLarge => Unavailable::TooLarge,
        Miss::Denied => Unavailable::Denied,
    })
}

/// [`crate::io::regular_file_metadata`] of one candidate: `Miss::Denied` when the roots or the
/// file system refuse it, `Miss::Absent` for any other error.
fn candidate_metadata(path: &Path) -> Result<crate::io::Metadata, Miss> {
    match crate::io::regular_file_metadata(path) {
        Ok(m) => Ok(m),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(Miss::Denied),
        Err(_) => Err(Miss::Absent),
    }
}

fn read_candidate(path: &Path, source: &LinkedSource, trusted: Option<Fingerprint>) -> Result<Loaded, Miss> {
    let meta = candidate_metadata(path)?;
    let found = fingerprint_from(&meta);
    if found.size > MAX_LINKED_BYTES {
        return Err(Miss::TooLarge);
    }
    if found.size != source.len {
        return Err(Miss::Modified);
    }
    let known = has_time(&found) && (Some(found) == source.fingerprint || Some(found) == trusted);
    if !known && source.hash.is_none() && source.fingerprint.is_some() {
        // Nothing to tell the bytes by.
        return Err(Miss::Modified);
    }
    // At most one byte past the size: a file that grew since is caught without reading it all.
    let bytes = match crate::io::read_capped(path, source.len) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(Miss::Denied),
        Err(_) => return Err(Miss::Absent),
    };
    if bytes.len() as u64 != source.len {
        return Err(Miss::Modified);
    }
    let from = Some(path.to_path_buf());
    if known {
        return Ok(Loaded { bytes, fingerprint: None, from });
    }
    match &source.hash {
        Some(hash) if *hash != content_hash(&bytes) => Err(Miss::Modified),
        Some(_) => Ok(Loaded { bytes, fingerprint: Some(found), from }),
        None => Ok(Loaded { bytes, fingerprint: None, from }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_doc::AssetData;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("dc-asset-io-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The link record of the file at `path` as it is now.
    fn source_of(path: &Path) -> LinkedSource {
        let bytes = std::fs::read(path).unwrap();
        LinkedSource {
            path: path.to_string_lossy().into_owned(),
            relative: None,
            document: None,
            len: bytes.len() as u64,
            fingerprint: Some(fingerprint_from(&std::fs::metadata(path).unwrap())),
            hash: Some(content_hash(&bytes)),
        }
    }

    /// Set the file's modification time `secs` seconds into the past.
    fn age(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
    }

    #[test]
    fn a_link_outside_the_read_roots_is_denied_not_missing() {
        let dir = Dir::new("denied");
        let path = dir.0.join("a.png");
        std::fs::write(&path, b"original").unwrap();
        let source = source_of(&path);
        let roots = crate::file_access::AutomationRoots::none();
        let refused = crate::file_access::confine(Some(&roots), || read_linked(&source, None));
        assert_eq!(refused.err(), Some(Unavailable::Denied), "the roots refused the link");
        assert!(read_linked(&source, None).is_ok(), "outside the roots the same link reads");
    }

    #[test]
    fn output_uses_an_allowed_relative_file_when_the_absolute_one_is_denied() {
        crate::asset_io::install();
        let dir = Dir::new("mixed-output");
        let allowed = dir.0.join("allowed");
        let denied = dir.0.join("denied");
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&denied).unwrap();
        let original = denied.join("a.png");
        std::fs::write(&original, b"original").unwrap();
        let mut source = source_of(&original);
        source.relative = Some("a.png".into());
        source.document = Some(allowed.join("doc.designcraft"));
        std::fs::write(allowed.join("a.png"), b"changed and longer").unwrap();
        let roots = crate::file_access::AutomationRoots::new(&[allowed.as_path()], &[]).unwrap().unwrap();
        let data = AssetData::linked(source);
        let (bytes, modified) = crate::file_access::confine(Some(&roots), || data.load_for_output()).unwrap();
        assert_eq!((bytes.as_slice(), modified), (b"changed and longer".as_slice(), true));
        let denied_source = source_of(&original);
        let denied = AssetData::linked(denied_source);
        let err = crate::file_access::confine(Some(&crate::file_access::AutomationRoots::none()), || denied.load_for_output()).err();
        assert_eq!(err, Some(Unavailable::Denied), "a wholly denied link keeps its denial");
    }

    #[test]
    fn a_resident_linked_file_is_refused_under_roots_that_do_not_allow_it() {
        install();
        let dir = Dir::new("resident-denied");
        let path = dir.0.join("a.png");
        std::fs::write(&path, b"original").unwrap();
        let data = AssetData::linked(source_of(&path));
        assert!(data.load().is_ok(), "without roots the file reads and stays resident");
        assert!(data.resident().is_some());
        let none = crate::file_access::AutomationRoots::none();
        let (resident, load, output) =
            crate::file_access::confine(Some(&none), || (data.resident(), data.load().err(), data.load_for_output().err()));
        assert!(resident.is_none(), "the resident bytes are not handed out under the roots");
        assert_eq!(load, Some(Unavailable::Denied));
        assert_eq!(output, Some(Unavailable::Denied), "holds keeps the denial for resident bytes");
    }

    /// Cached bytes are permitted by the candidate file they were read from, not by any
    /// candidate of the link that the roots happen to allow.
    #[test]
    fn cached_bytes_follow_the_candidate_they_were_read_from() {
        install();
        let dir = Dir::new("candidate");
        let absolute = dir.0.join("absolute");
        let relative = dir.0.join("relative");
        std::fs::create_dir_all(&absolute).unwrap();
        std::fs::create_dir_all(&relative).unwrap();
        let elsewhere = absolute.join("a.png");
        let nearby = relative.join("a.png");
        std::fs::write(&nearby, b"original").unwrap();
        std::fs::write(&elsewhere, b"changed and longer").unwrap();
        let mut source = source_of(&nearby);
        source.path = elsewhere.to_string_lossy().into_owned();
        source.relative = Some("a.png".into());
        source.document = Some(relative.join("doc.designcraft"));
        let data = AssetData::linked(source);
        let nearby_roots = crate::file_access::AutomationRoots::new(&[relative.as_path()], &[]).unwrap().unwrap();
        let elsewhere_roots = crate::file_access::AutomationRoots::new(&[absolute.as_path()], &[]).unwrap().unwrap();
        let loaded = crate::file_access::confine(Some(&nearby_roots), || data.load());
        assert!(loaded.is_ok(), "the allowed relative copy serves: {:?}", loaded.err());
        assert!(data.resident().is_some(), "the bytes are kept");
        let (readable, cached, resident, err) =
            crate::file_access::confine(Some(&elsewhere_roots), || (data.readable(), data.cached_allowed(), data.resident(), data.load().err()));
        assert!(readable, "an allowed candidate pathname still permits attempting a fresh read");
        assert!(!cached, "the candidate the cached bytes came from is refused");
        assert!(resident.is_none(), "the relative copy is refused now: no cached bytes");
        assert_eq!(err, Some(Unavailable::Denied), "the absolute copy does not authorize bytes read from the relative one");
    }

    /// Cached pixels from a candidate this scope refuses are withheld even when an allowed
    /// candidate pathname exists: the allowed candidate is read first (here it is missing).
    #[test]
    fn cached_pixels_from_a_refused_candidate_are_withheld_when_only_a_missing_candidate_is_allowed() {
        install();
        let dir = Dir::new("pixels");
        let outside = dir.0.join("outside");
        let inside = dir.0.join("inside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&inside).unwrap();
        let far = outside.join("a.png");
        let png = designcraft_render::Rendered { width: 2, height: 2, pixels: [0, 0, 255, 255].repeat(4) }.to_png();
        std::fs::write(&far, &png).unwrap();
        let mut source = source_of(&far);
        source.relative = Some("a.png".into());
        source.document = Some(inside.join("doc.designcraft"));
        let data = AssetData::linked(source);
        let outside_roots = crate::file_access::AutomationRoots::new(&[outside.as_path()], &[]).unwrap().unwrap();
        let inside_roots = crate::file_access::AutomationRoots::new(&[inside.as_path()], &[]).unwrap().unwrap();
        let px = crate::file_access::confine(Some(&outside_roots), || designcraft_render::images::decoded(&data, 0));
        assert!(px.is_some(), "the outside candidate decodes first");
        let (readable, cached, px, mip) = crate::file_access::confine(Some(&inside_roots), || {
            (
                data.readable(),
                data.cached_allowed(),
                designcraft_render::images::decoded(&data, 0),
                designcraft_render::images::mip(&data, 0, 2.0, 1.0),
            )
        });
        assert!(readable, "the missing allowed candidate pathname permits a fresh read attempt");
        assert!(!cached, "the cached pixels came from the refused candidate");
        assert!(px.is_none(), "cached pixels are withheld: the allowed candidate is missing");
        assert!(mip.is_none(), "cached mip levels are withheld too");
        designcraft_doc::asset_data::links_changed();
    }

    /// A link with no candidate file (a Windows-only path on another platform) keeps the
    /// unconfined result: missing, not denied.
    #[test]
    fn a_link_with_no_candidate_keeps_the_unconfined_result() {
        install();
        let source =
            LinkedSource { path: "https://example.invalid/a.png".into(), relative: None, document: None, len: 10, fingerprint: None, hash: None };
        assert!(candidates(&source).is_empty(), "no candidate resolves");
        let data = AssetData::linked(source);
        let none = crate::file_access::AutomationRoots::none();
        let (resident, err) = crate::file_access::confine(Some(&none), || (data.resident(), data.load().err()));
        assert!(resident.is_none());
        assert_eq!(err, Some(Unavailable::Missing), "unconfined, the link is missing");
    }

    /// Cached bytes from a candidate this scope may not read are read again from an allowed
    /// candidate that holds them: the recorded candidate alone does not deny the link.
    #[test]
    fn an_allowed_candidate_serves_when_the_cached_source_is_denied() {
        install();
        let dir = Dir::new("fallback");
        let absolute = dir.0.join("absolute");
        let relative = dir.0.join("relative");
        std::fs::create_dir_all(&absolute).unwrap();
        std::fs::create_dir_all(&relative).unwrap();
        let far = absolute.join("a.png");
        let near = relative.join("a.png");
        std::fs::write(&far, b"original").unwrap();
        std::fs::write(&near, b"original").unwrap();
        let mut source = source_of(&near);
        source.path = far.to_string_lossy().into_owned();
        source.relative = Some("a.png".into());
        source.document = Some(relative.join("doc.designcraft"));
        let nearby_roots = crate::file_access::AutomationRoots::new(&[relative.as_path()], &[]).unwrap().unwrap();
        let far_roots = crate::file_access::AutomationRoots::new(&[absolute.as_path()], &[]).unwrap().unwrap();
        let data = AssetData::linked(source.clone());
        let loaded = crate::file_access::confine(Some(&nearby_roots), || data.load());
        assert!(loaded.is_ok(), "the allowed relative copy serves: {:?}", loaded.err());
        let (resident, bytes) = crate::file_access::confine(Some(&far_roots), || (data.resident(), data.load().map(|b| b.to_vec()).ok()));
        assert!(resident.is_none(), "the relative copy's bytes are not used under these roots");
        assert_eq!(bytes.as_deref(), Some(b"original".as_slice()), "the allowed absolute candidate is read again");
        let (resident, output) =
            crate::file_access::confine(Some(&far_roots), || (data.resident(), data.load_for_output().map(|(b, m)| (b.to_vec(), m)).ok()));
        assert!(resident.is_some(), "bytes now read from the allowed candidate are kept");
        assert_eq!(output, Some((b"original".to_vec(), false)));
    }

    /// A refusal cached for a dangling link is forgotten when the links change (the link target
    /// now lies inside the roots).
    #[cfg(unix)]
    #[test]
    fn a_repaired_link_is_read_after_the_links_change() {
        install();
        let dir = Dir::new("repaired");
        let roots = crate::file_access::AutomationRoots::new(&[dir.0.as_path()], &[]).unwrap().unwrap();
        let link = dir.0.join("link.png");
        let target = dir.0.join("real.png");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let source =
            LinkedSource { path: link.to_string_lossy().into_owned(), relative: None, document: None, len: 8, fingerprint: None, hash: None };
        let data = AssetData::linked(source);
        let (allowed, cached) = crate::file_access::confine(Some(&roots), || (data.readable(), data.readable_cached()));
        assert!(!allowed, "the dangling link is refused");
        assert_eq!(cached, Some(false), "the refusal is remembered for this scope");
        std::fs::write(&target, b"original").unwrap();
        designcraft_doc::asset_data::links_changed();
        let (cached, allowed, bytes) =
            crate::file_access::confine(Some(&roots), || (data.readable_cached(), data.readable(), data.load().ok().map(|b| b.to_vec())));
        assert_eq!(cached, None, "a changed link generation has no stale refusal");
        assert!(allowed, "the repaired link is inside the roots");
        assert_eq!(bytes.as_deref(), Some(b"original".as_slice()));
    }

    #[test]
    fn content_hashes_are_sha256_hex() {
        assert_eq!(content_hash(b"abc"), "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_linked_file_is_read_when_it_holds_the_recorded_bytes() {
        let dir = Dir::new("read");
        let path = dir.0.join("a.png");
        std::fs::write(&path, b"original").unwrap();
        let source = source_of(&path);
        assert_eq!(read_linked(&source, None).ok().map(|l| (l.bytes, l.fingerprint)), Some((b"original".to_vec(), None)));
        // Same bytes, another time: accepted by the hash, and the new fingerprint returned.
        age(&path, 1000);
        let now = fingerprint_from(&std::fs::metadata(&path).unwrap());
        let loaded = read_linked(&source, None).ok().unwrap();
        assert_eq!((loaded.bytes.as_slice(), loaded.fingerprint), (b"original".as_slice(), Some(now)));
        assert!(read_linked(&source, Some(now)).is_ok_and(|l| l.fingerprint.is_none()), "a trusted fingerprint needs no hash");
        let unverifiable = LinkedSource { hash: None, ..source.clone() };
        assert_eq!(read_linked(&unverifiable, None).err(), Some(Unavailable::Modified), "nothing to tell the bytes by");
    }

    #[test]
    fn other_bytes_at_the_path_are_modified_and_a_missing_file_is_missing() {
        let dir = Dir::new("modified");
        let path = dir.0.join("a.png");
        std::fs::write(&path, b"original").unwrap();
        let source = source_of(&path);
        std::fs::write(&path, b"changed!").unwrap();
        age(&path, 1000);
        assert_eq!(read_linked(&source, None).err(), Some(Unavailable::Modified), "same size, other bytes");
        std::fs::write(&path, b"longer than before").unwrap();
        assert_eq!(read_linked(&source, None).err(), Some(Unavailable::Modified), "another size");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read_linked(&source, None).err(), Some(Unavailable::Missing));
        let too_large = LinkedSource { len: MAX_LINKED_BYTES + 1, ..source };
        assert_eq!(read_linked(&too_large, None).err(), Some(Unavailable::TooLarge));
    }

    #[test]
    fn the_relative_path_serves_when_the_absolute_one_does_not() {
        let dir = Dir::new("relative");
        std::fs::create_dir_all(dir.0.join("moved/links")).unwrap();
        let away = dir.0.join("moved/links/a.png");
        std::fs::write(&away, b"original").unwrap();
        let mut source = source_of(&away);
        source.path = dir.0.join("gone/links/a.png").to_string_lossy().into_owned();
        assert_eq!(read_linked(&source, None).err(), Some(Unavailable::Missing));
        source.relative = Some("links/a.png".into());
        source.document = Some(dir.0.join("moved/doc.dcx"));
        assert_eq!(read_linked(&source, None).ok().map(|l| l.bytes), Some(b"original".to_vec()));
        // A changed file at the absolute path doesn't hide the one that holds the bytes.
        std::fs::create_dir_all(dir.0.join("gone/links")).unwrap();
        std::fs::write(dir.0.join("gone/links/a.png"), b"other!!!").unwrap();
        age(&dir.0.join("gone/links/a.png"), 1000);
        assert_eq!(read_linked(&source, None).ok().map(|l| l.bytes), Some(b"original".to_vec()));
    }

    /// A time of 0 is what a file system without times gives: it can't tell two files apart.
    #[test]
    fn a_file_without_a_time_is_told_by_its_hash() {
        let dir = Dir::new("no-time");
        let path = dir.0.join("a.png");
        let at_epoch = |p: &Path| std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        std::fs::write(&path, b"original").unwrap();
        at_epoch(&path);
        let source = source_of(&path);
        assert_eq!(source.fingerprint.map(|f| f.mtime), Some(0));
        std::fs::write(&path, b"changed!").unwrap();
        at_epoch(&path);
        assert_eq!(read_linked(&source, None).err(), Some(Unavailable::Modified));
    }

    /// Through the installed loader and the store: a file changed on disk is never adopted.
    #[test]
    fn asset_data_loads_through_the_installed_loader() {
        install();
        let dir = Dir::new("installed");
        let path = dir.0.join("a.png");
        std::fs::write(&path, b"original").unwrap();
        let data = AssetData::linked(source_of(&path));
        let changed = AssetData::linked(source_of(&path));
        assert_eq!(data.load().ok().map(|b| b.to_vec()), Some(b"original".to_vec()));
        assert!(data.resident().is_some());
        std::fs::write(&path, b"changed!").unwrap();
        age(&path, 1000);
        assert_eq!(data.load().ok().map(|b| b.to_vec()), Some(b"original".to_vec()), "kept bytes are the recorded ones");
        assert_eq!(changed.load().err(), Some(Unavailable::Modified));
        assert!(changed.resident().is_none(), "nothing adopted");
        std::fs::remove_file(&path).unwrap();
        data.evict();
        assert_eq!(data.load().err(), Some(Unavailable::Missing));
    }
}
