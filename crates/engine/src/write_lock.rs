//! A per-file lock that DesignCraft sessions take around a checked write
//! ([`crate::io::write_file_checked`], [`crate::io::replace_checked`]), from before the check
//! through the rename, so one session cannot replace a file between another session's check
//! and its rename.
//!
//! Limits:
//! - The lock covers DesignCraft sessions of one user account on one machine. It does not cover
//!   other programs, or other users on a network share.
//! - Where no lock folder can be made (no `HOME` or `APPDATA`, a read-only disk), the write goes
//!   ahead unlocked.
//! - On the web (`wasm32`) the module is not built.
//!
//! The lock files live in a `locks` folder beside the recovery folder, one per destination,
//! named by the sha256 of its canonical path. They are empty and never deleted: deleting one
//! while another session waits on it would let a third session lock a new file of the same name.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

/// The lock on one destination; dropping it unlocks.
pub(crate) struct WriteLock {
    _file: File,
}

/// Wait for the lock on `path` and hold it; `None` when there is no lock folder to take it in.
pub(crate) fn hold(path: &Path) -> Option<WriteLock> {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(lock_file(path)?).ok()?;
    file.lock().ok()?;
    Some(WriteLock { _file: file })
}

fn lock_file(path: &Path) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let dir = locks_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let mut name = String::with_capacity(64 + 5);
    for b in Sha256::digest(canonical(path)?.as_os_str().as_encoded_bytes()) {
        let _ = write!(name, "{b:02x}");
    }
    name.push_str(".lock");
    Some(dir.join(name))
}

#[cfg(not(test))]
fn locks_dir() -> Option<PathBuf> {
    Some(crate::recovery::default_dir()?.with_file_name("locks"))
}

/// Unit tests write many throwaway files; their locks stay out of the user's data folder.
#[cfg(test)]
fn locks_dir() -> Option<PathBuf> {
    Some(std::env::temp_dir().join("designcraft-test-locks"))
}

/// The destination's canonical path; for a file not created yet, its canonical folder and name,
/// so the first write of a file and every later one take the same lock.
fn canonical(path: &Path) -> Option<PathBuf> {
    if let Ok(found) = std::fs::canonicalize(path) {
        return Some(found);
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    Some(std::fs::canonicalize(parent).ok()?.join(path.file_name()?))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    /// A second checked write of a file waits for the first: it verifies only after the first
    /// one's rename, so it sees the bytes the first one wrote.
    #[test]
    fn a_checked_write_waits_for_another_writer_of_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.designcraft");
        std::fs::write(&path, b"before").unwrap();
        assert!(super::hold(&path).is_some(), "the test needs a lock folder");

        let (in_verify, first_verifying) = mpsc::channel();
        let first = {
            let path = path.clone();
            std::thread::spawn(move || {
                crate::io::write_file_checked(&path, b"first", || {
                    let _ = in_verify.send(());
                    // Long enough for an unlocked second writer to stage and verify meanwhile.
                    std::thread::sleep(Duration::from_millis(300));
                    Ok(())
                })
            })
        };
        first_verifying.recv_timeout(Duration::from_secs(10)).unwrap();
        let second = {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut seen = None;
                let written = crate::io::write_file_checked(&path, b"second", || {
                    seen = std::fs::read(&path).ok();
                    Ok(())
                });
                (written, seen)
            })
        };
        first.join().unwrap().unwrap();
        let (written, seen) = second.join().unwrap();
        written.unwrap();
        assert_eq!(seen.as_deref(), Some(&b"first"[..]), "the second writer verified before the first one's rename");
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
    }
}
