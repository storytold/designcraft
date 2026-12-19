//! DesignCraft objects to and from craft-objects, the Craft apps' shared clipboard payload.
//!
//! Coordinates: nodes, `bounds` and `page` are in the points of the source page the copied objects
//! are on (the page of their spread they overlap most), x from that page's left edge and y from its
//! top (design 3.2). A paste reads the nodes back into a clipping whose origin is 0, the x Paste
//! measures from on the destination (its spine, or the left edge of single-sided pages), so a
//! VectorCraft artboard or a DesignCraft page pastes at the same offset from the destination's
//! spine or left edge.
//!
//! [`write`] makes the payload, [`read`] the clipping; [`text`] converts text frames and stories,
//! [`table`] tables.

use super::ClipSnapshot;

mod read;
mod table;
mod text;
mod write;

#[cfg(test)]
mod table_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_tests;

/// The payload for `snap`'s objects. `cache` lays out their text (text frames carry their
/// outlines as a fallback) and is only read.
pub fn to_objects(snap: &ClipSnapshot, cache: &designcraft_compose::Cache) -> craft_objects::Payload {
    write::payload(snap, cache)
}

/// The payload for a copy of `table` alone, a table of story `host` of `doc`: one root table node
/// at the table's place on its page as `cache` lays it out, with a rendered PNG as its fallback.
pub fn table_to_objects(
    doc: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    host: designcraft_doc::StoryId,
    table: &designcraft_doc::Table,
) -> craft_objects::Payload {
    write::table_payload(doc, cache, host, table)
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
