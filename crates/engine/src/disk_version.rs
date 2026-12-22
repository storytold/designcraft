//! Optimistic protection against overwriting a document changed by another local session.
//! Verification runs after staging, before atomic persistence. It is not a cross-process lock:
//! a writer racing verification or the final flush/rename can still win the remaining window.
use crate::{DocState, EngineError, Result};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::SystemTime;

/// A version of a file, told apart from others without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    /// `None` when there is no file at `path` that this session may read.
    pub(crate) fn of(path: &str) -> Option<Self> {
        crate::io::file_metadata(path).map(|m| Self::from(&m))
    }

    /// The file at `path` that `bytes` were just written to. `None` when it no longer has their length. Another
    /// writer between the write and this look can still be missed, as the module says of its own check.
    pub(crate) fn written(path: &str, bytes: &[u8]) -> Option<Self> {
        Self::of(path).filter(|stamp| stamp.len == bytes.len() as u64)
    }
}

impl From<&crate::io::Metadata> for FileStamp {
    fn from(m: &crate::io::Metadata) -> Self {
        FileStamp { len: m.len(), modified: m.modified().ok() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(crate) struct DiskVersion {
    path: PathBuf,
    hash: [u8; 32],
}

impl DiskVersion {
    /// Record the bytes actually read, including when parsing/installing them happens later.
    pub(crate) fn read(path: &str, bytes: &[u8]) -> Result<Self> {
        let resolved = crate::io::canonicalize(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        Ok(Self { path: resolved, hash: Sha256::digest(bytes).into() })
    }

    /// An explicitly different Save As/Copy destination keeps the existing replacement policy.
    /// An own-file alias must pass the same check as an ordinary Save.
    fn save(source: &DocState, path: &str, bytes: &[u8]) -> Result<(Self, bool)> {
        let target = crate::io::write_target(path).map_err(EngineError::Other)?;
        let own = source.path.as_deref() == Some(path)
            || source.disk_version.as_ref().is_some_and(|v| {
                v.path == target.path || crate::io::write_target(&v.path).is_ok_and(|original| same_destination(&original, &target))
            })
            || source.path.as_deref().and_then(|p| crate::io::write_target(p).ok()).is_some_and(|original| same_destination(&original, &target));
        let expected = if own {
            Some(source.disk_version.as_ref().ok_or_else(|| EngineError::Other(unverifiable(path, "this document has no verified disk version")))?)
        } else {
            None
        };
        crate::io::write_file_checked(path, bytes, || match expected {
            Some(previous) => previous.verify(path),
            None => Ok(()),
        })
        .map_err(EngineError::Other)?;
        let written = Self { path: target.path, hash: Sha256::digest(bytes).into() };
        // Replacing a hard link can separate the alias from the original. A copy or export
        // then leaves the original's baseline in place, even though the alias needed checking.
        let refresh = expected.is_some_and(|previous| previous.same_file_as(&written));
        Ok((written, refresh))
    }

    pub(crate) fn refresh_after_write(&mut self, written: &Self) {
        if self.same_file_as(written) {
            self.hash = written.hash;
        }
    }

    fn same_file_as(&self, written: &Self) -> bool {
        self.path == written.path
            || crate::io::write_target(&self.path)
                .ok()
                .zip(crate::io::write_target(&written.path).ok())
                .is_some_and(|(original, target)| crate::io::same_existing_write_file(&original, &target))
    }

    /// Whether the file at `path` still holds the bytes this version recorded.
    pub(crate) fn check_unchanged(&self, path: &str) -> Result<()> {
        self.verify(path).map_err(EngineError::Other)
    }

    fn verify(&self, path: &str) -> std::result::Result<(), String> {
        let matches =
            crate::io::file_matches_for_write(path, &self.hash).map_err(|e| unverifiable(path, &format!("cannot verify the file on disk: {e}")))?;
        if matches { Ok(()) } else { Err(conflict(path, "the file contents no longer match the recorded disk version")) }
    }
}

impl crate::Session {
    pub(crate) fn write_document_disk_version(&mut self, path: &str, bytes: &[u8]) -> Result<(DiskVersion, bool)> {
        let document = self.doc()?;
        let uid = document.uid;
        let (written, refresh) = DiskVersion::save(document, path, bytes)?;
        self.guard_record_disk_write(uid, &written);
        Ok((written, refresh))
    }
}

fn unverifiable(path: &str, reason: &str) -> String {
    format!("diskVersionUnavailable: {path}: {reason}. Save As with a different path to keep this document without replacing an unverified file.")
}

fn conflict(path: &str, reason: &str) -> String {
    format!("onDiskChanged: {path}: {reason}. Reopen or Revert to load the disk version, or use Save As with a different path to keep this document.")
}

fn same_destination(original: &crate::io::WriteTarget, target: &crate::io::WriteTarget) -> bool {
    if original.path == target.path {
        return true;
    }
    if original.existed || target.existed {
        return crate::io::same_existing_write_file(original, target);
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        // With both names absent we cannot learn their stored case. Do not let a case-only
        // Save As silently recreate a deleted own file. Existing distinct names above retain
        // their case-sensitive behavior; this ambiguous absent case is refused conservatively.
        if original.path.parent() == target.path.parent()
            && let (Some(a), Some(b)) = (original.path.file_name(), target.path.file_name())
        {
            return caseless::canonical_caseless_match_str(&a.to_string_lossy(), &b.to_string_lossy());
        }
    }
    false
}
