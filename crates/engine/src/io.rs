//! Reading and writing the files a command names by path.
//!
//! Every such read and write goes through this module, so the automation roots
//! ([`crate::file_access`]) are checked in one place. A command module that called `std::fs`
//! itself would bypass them: a test in `file_access` keeps that from happening.
//!
//! A path the roots refuse reads as a file that isn't there where the caller only asks whether
//! it is ([`is_file`], [`is_dir`], [`exists`], [`metadata`]), and as the roots' own message where
//! it asks for the bytes.

pub use craft_docpath::Refused;
pub use std::fs::Metadata;
use std::path::{Path, PathBuf};

/// The path to open for a path stored in a document (a link, a data source, a book chapter),
/// resolved against `document`, the path of the file it came from, when there is one.
///
/// Paths to other computers (other than the document's own network share), devices and URLs are
/// refused, and so is a result that isn't absolute: without a document, a relative path would
/// depend on the working directory, and a Windows path names no file on other platforms. A
/// refused path is never handed to the file system; callers treat it as a missing file.
pub fn document_path(stored: &str, document: Option<&Path>) -> Result<PathBuf, Refused> {
    let document = document.map(|d| std::path::absolute(d).unwrap_or_else(|_| d.to_path_buf()));
    craft_docpath::resolve_absolute(stored, document.as_deref())
}

/// [`document_path`] for a path stored in a file inside `folder` (a data file's image names).
pub fn folder_path(stored: &str, folder: &Path) -> Result<PathBuf, Refused> {
    // Resolved against a document in the folder: only the document's folder is used.
    document_path(stored, Some(&folder.join("-")))
}

#[cfg(test)]
thread_local! {
    static TOUCHED: std::cell::RefCell<Option<Vec<PathBuf>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` and list every path it handed to this module, in order (on this thread).
#[cfg(test)]
pub(crate) fn touched<T>(f: impl FnOnce() -> T) -> (T, Vec<PathBuf>) {
    let previous = TOUCHED.with(|t| t.replace(Some(Vec::new())));
    let out = f();
    let seen = TOUCHED.with(|t| t.replace(previous)).unwrap_or_default();
    (out, seen)
}

fn touch(path: &Path) {
    #[cfg(test)]
    TOUCHED.with(|t| {
        if let Some(seen) = t.borrow_mut().as_mut() {
            seen.push(path.to_path_buf());
        }
    });
    #[cfg(not(test))]
    let _ = path;
}

/// The most a whole file read in one piece ([`read_file`], [`read`], [`read_to_string`]) may
/// hold: the format's own limit on what a document unpacks to. What is opened must be a regular
/// file: a device or a pipe (`/dev/zero`, a FIFO) has no end, and reading it to the end would
/// take all the memory there is.
pub const MAX_FILE_BYTES: u64 = 4 << 30;

/// `File::open` for reading that never blocks in the open or the reads: a FIFO with no writer would
/// otherwise hang the open, and a stream-backed pseudo-file that reports as regular (a tracefs
/// `trace_pipe`) would hang the read. A read that would block is a `WouldBlock` error. Regular
/// files are unaffected by the flag. Elsewhere (Windows, wasm) it is a plain open.
fn open_read(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // `O_NONBLOCK` differs by OS and architecture; std exposes no constant for it.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        const O_NONBLOCK: i32 = if cfg!(any(target_arch = "mips", target_arch = "mips64")) {
            0x80
        } else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
            0x4000
        } else {
            0o4000
        };
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        const O_NONBLOCK: i32 = 0x4; // macOS, iOS and the BSDs
        options.custom_flags(O_NONBLOCK);
    }
    options.open(path)
}

/// The whole of the regular file at `path`, at most [`MAX_FILE_BYTES`] (the path checked already).
fn read_whole(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"));
    }
    let file = open_read(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("longer than {MAX_FILE_BYTES} bytes")));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("longer than {MAX_FILE_BYTES} bytes")));
    }
    Ok(bytes)
}

/// The bytes of the file at `path`, inside the automation read root when there is one.
pub fn read_file(path: impl AsRef<Path>) -> Result<Vec<u8>, String> {
    let path = path.as_ref();
    read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// [`read_file`] with the file system's own error, for callers that tell "missing" from other
/// failures. A refused path is a `PermissionDenied` error carrying the roots' message.
pub fn read(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    read_whole(path)
}

/// [`read`] that stops past `cap` bytes: at most `cap + 1` bytes are read, so a device or a file
/// that grows while it is read can't exhaust memory. The caller compares the length with `cap`.
pub fn read_capped(path: impl AsRef<Path>, cap: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    let mut b = Vec::new();
    open_read(path)?.take(cap.saturating_add(1)).read_to_end(&mut b)?;
    Ok(b)
}

/// [`read_capped`] of a regular file only, for a path that comes out of a document (a linked
/// graphic or text file). The file is opened without waiting and the opened file is checked, so
/// a FIFO or device put in place of the file after a caller looked at its metadata is refused
/// instead of blocking the thread that reads it (a link check's worker) or being read.
pub fn read_regular_capped(path: impl AsRef<Path>, cap: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(O_NONBLOCK);
    }
    let f = options.open(path)?;
    if !f.metadata()?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{}: not a regular file", path.display())));
    }
    let mut b = Vec::new();
    f.take(cap.saturating_add(1)).read_to_end(&mut b)?;
    Ok(b)
}

/// Whether `path` is an application files can be opened in (Edit › Edit With): an application
/// bundle (`.app` folder) on macOS, an `.exe` file on Windows, an executable regular file
/// elsewhere. Links are followed.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_application(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    let Ok(meta) = metadata(path) else { return false };
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    #[cfg(target_os = "macos")]
    return meta.is_dir() && ext.as_deref() == Some("app");
    #[cfg(target_os = "windows")]
    return meta.is_file() && ext.as_deref() == Some("exe");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = ext;
        meta.is_file() && is_executable_mode(&meta)
    }
}

/// Whether the file at `path` is marked executable (any execute bit, on Unix): a system opener
/// such as `xdg-open` may run it whatever its name says. Never on other platforms.
pub fn is_executable(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|m| is_executable_mode(&m))
}

#[cfg(unix)]
fn is_executable_mode(meta: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable_mode(_meta: &Metadata) -> bool {
    false
}

/// `O_NONBLOCK`: opening a FIFO with it returns at once instead of waiting for a writer. On a
/// regular file it changes nothing. (std has no constant for it; these are the platforms' values.)
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = if cfg!(any(target_arch = "mips", target_arch = "mips64")) {
    0x80
} else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
    0x4000
} else {
    0o4000
};
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
const O_NONBLOCK: i32 = 0x4;
#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
const O_NONBLOCK: i32 = 0;

/// The file at `path` opened for reading, inside the automation read root when there is one, for
/// callers that read only part of it. A refused path is a `PermissionDenied` error carrying the
/// roots' message.
pub fn open(path: impl AsRef<Path>) -> std::io::Result<std::fs::File> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    open_read(path)
}

/// The text of the file at `path`, inside the automation read root when there is one.
pub fn read_to_string(path: impl AsRef<Path>) -> Result<String, String> {
    let path = path.as_ref();
    let bytes = read_file(path)?;
    String::from_utf8(bytes).map_err(|_| format!("{}: stream did not contain valid UTF-8", path.display()))
}

/// Make the folder at `path` and the folders above it, inside the automation write root when
/// there is one.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_dir_all(path: impl AsRef<Path>) -> Result<(), String> {
    let path = path.as_ref();
    crate::file_access::check_write(path)?;
    std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write `bytes` to the file at `path`, inside the automation write root when there is one.
pub fn write_file(path: impl AsRef<Path>, bytes: &[u8]) -> Result<(), String> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_write(path)?;
    // Replaced atomically where there is a real file system (see `atomic`).
    #[cfg(not(target_arch = "wasm32"))]
    let written = crate::atomic::write_atomic(path, bytes);
    #[cfg(target_arch = "wasm32")]
    let written = std::fs::write(path, bytes);
    written.map_err(|e| format!("{}: {e}", path.display()))
}

/// Atomically replace the file at `path` with the contents of `staged`, a private temporary file
/// the engine made itself (so it is not checked), inside the automation write root when there is
/// one.
#[cfg(not(target_arch = "wasm32"))]
pub fn replace_with(path: impl AsRef<Path>, staged: impl AsRef<Path>) -> std::io::Result<()> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_write(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    copy_staged(path, staged.as_ref(), || Ok(()))
}

/// [`replace_with`], replacing the file only when `verify` passes. `verify` runs after staging,
/// just before the flush and rename, with the cross-session write lock on `path` held through both
/// (#4290).
#[cfg(not(target_arch = "wasm32"))]
pub fn replace_checked(path: impl AsRef<Path>, staged: impl AsRef<Path>, verify: impl FnOnce() -> Result<(), String>) -> std::io::Result<()> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_write(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    let _lock = write_lock(path);
    copy_staged(path, staged.as_ref(), verify)
}

/// The cross-session write lock on `path`, shared by every DesignCraft process of this user, so a
/// second writer's check runs only after the first has renamed. `None` when it can't be taken
/// (no lock folder, or no file locks on this system): the write then goes ahead unlocked, as
/// `craft_atomic::atomic_write_checked_locked` does.
#[cfg(not(target_arch = "wasm32"))]
fn write_lock(path: &Path) -> Option<craft_atomic::WriteLock> {
    craft_atomic::WriteLock::hold(&locks_dir()?, path).ok()
}

/// Beside the recovery folder; tests keep their locks out of the home folder.
#[cfg(not(target_arch = "wasm32"))]
fn locks_dir() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return Some(std::env::temp_dir().join("designcraft-test-locks"));
    }
    crate::recovery::default_dir().map(|d| d.with_file_name("locks"))
}

#[cfg(not(target_arch = "wasm32"))]
fn copy_staged(path: &Path, staged: &Path, verify: impl FnOnce() -> Result<(), String>) -> std::io::Result<()> {
    let mut input = std::fs::File::open(staged)?;
    crate::atomic::write_atomic_with(path, |file| {
        std::io::copy(&mut input, file)?;
        verify().map_err(std::io::Error::other)
    })
}

/// Could the file at `path` be opened for writing (without truncating it)? Inside the automation
/// write root when there is one.
pub fn writable(path: impl AsRef<Path>) -> std::io::Result<()> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_write(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    std::fs::OpenOptions::new().write(true).open(path).map(drop)
}

/// The canonical form of `path` (links resolved), inside the automation read root when there is
/// one.
pub fn canonicalize(path: impl AsRef<Path>) -> std::io::Result<std::path::PathBuf> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    std::fs::canonicalize(path)
}

/// What the file system says about `path` (links followed), inside the automation read root when
/// there is one. A refused path is a `PermissionDenied` error carrying the roots' message.
pub fn metadata(path: impl AsRef<Path>) -> std::io::Result<Metadata> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    std::fs::metadata(path)
}

/// [`metadata`] of the regular file at `path`: `None` when there is none automation may read.
pub fn file_metadata(path: impl AsRef<Path>) -> Option<Metadata> {
    metadata(path).ok().filter(Metadata::is_file)
}

/// Is there a file at `path` that automation may read?
pub fn is_file(path: impl AsRef<Path>) -> bool {
    file_metadata(path).is_some()
}

/// Is there a folder at `path` that automation may read?
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|m| m.is_dir())
}

/// Is there anything at `path` that automation may read?
pub fn exists(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok()
}

/// The entries of the folder at `path`, inside the automation read root when there is one.
pub fn read_dir(path: impl AsRef<Path>) -> std::io::Result<std::fs::ReadDir> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    std::fs::read_dir(path)
}

/// Canonical destination identity, including whether its name existed during resolution.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct WriteTarget {
    pub path: PathBuf,
    pub existed: bool,
}

/// Check file identity after both paths have passed destination resolution under write authority.
/// On case-folding filesystems, canonical path strings can retain different case spellings.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn same_existing_write_file(original: &WriteTarget, target: &WriteTarget) -> bool {
    if !original.existed || !target.existed {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(&original.path)
            .ok()
            .zip(std::fs::metadata(&target.path).ok())
            .is_some_and(|(original, target)| original.dev() == target.dev() && original.ino() == target.ino())
    }
    #[cfg(windows)]
    {
        same_file::is_same_file(&original.path, &target.path).unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        // Without a supported file-identity API, do not infer aliasing from matching contents.
        false
    }
}

/// Resolve using write authority only. Genuine Save As need not read an existing destination
/// outside the read roots; own-file verification separately requires write authority.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_target(path: impl AsRef<Path>) -> Result<WriteTarget, String> {
    find_write_target(path.as_ref()).map_err(|e| e.to_string())
}

/// [`write_target`], with the kind of error kept: `NotFound` when the folder is missing.
#[cfg(not(target_arch = "wasm32"))]
fn find_write_target(path: &Path) -> std::io::Result<WriteTarget> {
    touch(path);
    crate::file_access::check_write(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    let resolve = || -> std::io::Result<WriteTarget> {
        let resolved = follow_write_links(path)?;
        let path = resolved.as_path();
        match std::fs::canonicalize(path) {
            Ok(found) => Ok(WriteTarget { path: found, existed: true }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
                let name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing file name"))?;
                let parent = std::fs::canonicalize(parent).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        std::io::Error::new(error.kind(), format!("cannot save: the folder {} does not exist", parent.display()))
                    } else {
                        error
                    }
                })?;
                Ok(WriteTarget { path: parent.join(name), existed: false })
            }
            Err(e) => Err(e),
        }
    };
    resolve().map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

/// Match the atomic writer's treatment of a final symbolic link, including a dangling link
/// whose target will be created. Canonicalizing only its parent would mistake that alias for a
/// genuinely different Save As destination. Every hop stays inside the write authority.
#[cfg(not(target_arch = "wasm32"))]
fn follow_write_links(path: &Path) -> std::io::Result<PathBuf> {
    let mut target = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let next = std::fs::read_link(&target)?;
                target = if next.is_relative() { target.parent().unwrap_or_else(|| Path::new(".")).join(next) } else { next };
                crate::file_access::check_write(&target).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
            }
            Ok(_) => return Ok(target),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(target),
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "too many levels of symbolic links"))
}

/// Compare a known document version before replacing a writable destination. This internal
/// check reveals neither file bytes nor its digest and grants no ordinary read authority.
/// Metadata alone cannot detect another writer preserving the size and modification time.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn file_matches_for_write(path: impl AsRef<Path>, expected: &[u8; 32]) -> std::io::Result<bool> {
    let target = find_write_target(path.as_ref())?;
    regular_file_digest(&target.path).map(|actual| actual == *expected)
}

/// Compare the file at `path` with a version this session knows, for a caller that doesn't replace the file itself:
/// with read authority, or with write authority alone where only that is granted. A path that both refuse
/// is `PermissionDenied`, also where nothing is there (a link that leads nowhere).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn file_matches(path: impl AsRef<Path>, expected: &[u8; 32]) -> std::io::Result<bool> {
    let path = path.as_ref();
    match file_digest(path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && crate::file_access::check_write(path).is_ok() => {
            file_matches_for_write(path, expected)
        }
        digest => digest.map(|actual| actual == *expected),
    }
}

/// The sha256 of the regular file at `path`, inside the automation read root when there is one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn file_digest(path: impl AsRef<Path>) -> std::io::Result<[u8; 32]> {
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_read(path).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
    regular_file_digest(path)
}

/// The sha256 of the regular file at `path`, at most [`MAX_FILE_BYTES`] (the path checked already).
#[cfg(not(target_arch = "wasm32"))]
fn regular_file_digest(path: &Path) -> std::io::Result<[u8; 32]> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"));
    }
    let file = open_read(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a bounded regular file"));
    }
    digest_stream(file)
}

/// Hash a bounded stream already opened by its caller.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn digest_stream(input: impl std::io::Read) -> std::io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut input = input.take(MAX_FILE_BYTES + 1);
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = match input.read(&mut buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_FILE_BYTES {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "file grew beyond the read limit"));
        }
        hash.update(&buffer[..n]);
    }
    Ok(hash.finalize().into())
}

/// Stage a document, then verify its known disk version before the atomic writer flushes and
/// replaces it, holding the cross-session write lock through both. A refused check cleans up
/// staging and never replaces the destination.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_file_checked(path: impl AsRef<Path>, bytes: &[u8], verify: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    use std::io::Write;
    let path = path.as_ref();
    touch(path);
    crate::file_access::check_write(path)?;
    let _lock = write_lock(path);
    crate::atomic::write_atomic_with(path, |file| {
        file.write_all(bytes)?;
        verify().map_err(std::io::Error::other)
    })
    .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod read_tests {
    use super::*;

    /// A device has no end: a whole-file read refuses it instead of reading until memory runs out.
    #[cfg(unix)]
    #[test]
    fn whole_file_reads_refuse_devices() {
        let e = read_file("/dev/zero").unwrap_err();
        assert!(e.contains("not a regular file"), "{e}");
        assert!(read("/dev/zero").is_err());
        assert!(read_to_string("/dev/zero").is_err());
        assert!(read_capped("/dev/zero", 16).is_ok_and(|b| b.len() == 17), "a capped read stops by itself");
        assert!(read_file("/dev/null/missing").is_err());
    }

    #[test]
    fn whole_file_reads_read_whole_files() {
        let dir = std::env::temp_dir().join(format!("dc-io-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        std::fs::write(&path, "héllo").unwrap();
        assert_eq!(read_file(&path).unwrap(), "héllo".as_bytes());
        assert_eq!(read_to_string(&path).unwrap(), "héllo");
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(read_to_string(&path).unwrap_err().contains("UTF-8"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A FIFO nobody writes to must not hang a read (the open used to block forever).
    #[test]
    fn fifo_without_a_writer_does_not_block() {
        let dir = std::env::temp_dir().join(format!("dc-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("f");
        if !std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success()) {
            return; // no mkfifo on this host
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let p = fifo.clone();
        std::thread::spawn(move || {
            let capped = read_capped(&p, 9).map_err(|e| e.kind());
            let _ = tx.send((read_whole(&p).is_err(), capped));
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
        // The whole-file read refuses a FIFO. The capped read returns too: empty where a FIFO with
        // no writer reads as ended (Linux, macOS), a `WouldBlock` error where it doesn't (FreeBSD).
        // Either is fine; what it must not do is hang.
        assert!(
            matches!(&got, Ok((true, Ok(bytes))) if bytes.is_empty()) || matches!(&got, Ok((true, Err(std::io::ErrorKind::WouldBlock)))),
            "reads of a FIFO must return, empty or as a would-block error: {got:?}"
        );
    }
}
