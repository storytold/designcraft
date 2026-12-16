//! What an object copy holds and how it travels: the snapshot a copy keeps for paste in this
//! process, DesignCraft's own clipboard flavour for paste in another DesignCraft, and the
//! craft-objects payload for paste in another Craft app ([`objects`]).

use std::sync::Arc;

use designcraft_doc::Document;

pub mod objects;

/// One object copy: the clipping (a document whose spread 0 holds copies of the copied items, in
/// spread coordinates, with the stories, swatches, styles and assets they use) and the x Paste
/// measures their distance from (the spine, or the left edge of single-sided pages).
#[derive(Clone, Debug)]
pub struct ClipSnapshot {
    pub doc: Arc<Document>,
    pub origin: f64,
}

/// The MIME type of DesignCraft's own clipboard flavour.
pub const PRIVATE_MIME: &str = "application/x-designcraft-clip-v1";

/// Copied text with its formatting: a frameless story slice, its plain text, and the document its
/// styles, swatches and placed graphics come from.
pub type TextClip = (Arc<designcraft_doc::Story>, String, Arc<Document>);
