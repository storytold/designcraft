//! Optimistic protection against overwriting a document changed by another local session.
//! Verification runs after staging, before atomic persistence. It is not a cross-process lock:
//! a writer racing verification or the final flush/rename can still win the remaining window.
use crate::{DocState, EngineError, Result};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[derive(Clone, Debug)]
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
    pub(crate) fn save(source: &DocState, path: &str, bytes: &[u8]) -> Result<(Self, bool)> {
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
        Ok((Self { path: target.path, hash: Sha256::digest(bytes).into() }, own))
    }

    fn verify(&self, path: &str) -> std::result::Result<(), String> {
        let matches =
            crate::io::file_matches_for_write(path, &self.hash).map_err(|e| unverifiable(path, &format!("cannot verify the file on disk: {e}")))?;
        if matches { Ok(()) } else { Err(conflict(path, "the file contents no longer match the recorded disk version")) }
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
        // Canonical names distinguish existing files even in a case-sensitive directory.
        return false;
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
