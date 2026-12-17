//! DesignCraft objects to and from craft-objects, the Craft apps' shared clipboard payload.
//!
//! Coordinates: nodes are in the copy's spread coordinates moved so that the x Paste measures from
//! (the snapshot's `origin`: the spine, or the left edge of single-sided pages) is 0, y from the
//! spread's top. `bounds` are the copied objects' geometric bounds in that space and `page` is the
//! clipping's spread 0 size. A paste reads the nodes back into a clipping whose origin is 0, so Paste
//! in Place puts them at the same distance from the destination's spine or left edge.
//!
//! [`write`] makes the payload, [`read`] the clipping; [`text`] converts text frames and stories.

use super::ClipSnapshot;

mod read;
mod text;
mod write;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_tests;

/// The payload for `snap`'s objects. `cache` lays out their text (text frames carry their
/// outlines as a fallback) and is only read.
pub fn to_objects(snap: &ClipSnapshot, cache: &designcraft_compose::Cache) -> craft_objects::Payload {
    write::payload(snap, cache)
}

/// The clipping for a decoded payload, and the report of what the paste could not keep: the
/// decode's report plus what DesignCraft cannot represent.
pub fn from_objects(decoded: craft_objects::Decoded) -> Result<(ClipSnapshot, craft_objects::Report), String> {
    read::clipping(decoded)
}

/// Formatted text for a paste at the caret: the payload's stories as a frameless story slice, its
/// plain text, and the document the slice's styles and swatches come from (what
/// `Session::text_clipboard` holds). `None` when the payload has no text.
pub fn text_from_objects(payload: &craft_objects::Payload) -> Option<crate::clipboard::TextClip> {
    text::text_from_objects(payload)
}
