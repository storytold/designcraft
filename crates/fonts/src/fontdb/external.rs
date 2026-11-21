//! Explicit native-host font inputs, shared by documents in this process.

use super::{FontDb, PoisonError};
use std::path::Path;

impl FontDb {
    /// Load a flat external font directory without installing or copying its files.
    /// Uses the bounded document-font reader; rejects skipped files and symlinks
    /// escaping the selected directory. Call before opening/composing documents.
    /// The host's `allow` check vets the directory and each file before filesystem
    /// access, just as for document fonts. Document fonts still take precedence.
    pub fn load_external_fonts(&self, folder: &Path, allow: &dyn Fn(&Path) -> Result<(), String>) -> Result<usize, String> {
        allow(folder)?;
        let root = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
        allow(&root)?;
        if !root.is_dir() {
            return Err(format!("{}: not a font directory", root.display()));
        }
        let loaded = self.load_document_fonts(&root, &|path| {
            allow(path)?;
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            allow(&path)?;
            if path.starts_with(&root) { Ok(()) } else { Err("font path is outside the selected directory".into()) }
        });
        let own = self.scopes.write().unwrap_or_else(PoisonError::into_inner).remove(&loaded.scope);
        if !loaded.skipped.is_empty() {
            return Err(format!("{}: {}", root.display(), loaded.skipped.join("; ")));
        }
        let mut shared = self.faces.write().unwrap_or_else(PoisonError::into_inner);
        let mut added = 0;
        for face in own.iter().flat_map(|faces| faces.iter()) {
            if !super::names::has_face(&shared, &face.family, &face.style) {
                shared.push(face.clone());
                added += 1;
            }
        }
        Ok(added)
    }
}
