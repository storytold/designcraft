//! Text frames and their stories to and from craft-objects.

use craft_objects::model as co;
use designcraft_doc::{Item, TextFrame};
use designcraft_geom::Affine;

use super::read::Reader;
use super::write::Writer;

/// The node for text frame `it`: a text node of its story, with its outlines as a `{nodes}`
/// fallback, in the frame's inner space ([`Writer::framed`] adds the frame's own fill and
/// stroke). The writer sets the common fields (name, visibility, opacity, transform...). `None`
/// writes the frame as a plain path with its fill and stroke.
pub(super) fn write_text(w: &mut Writer, it: &Item, frame: &TextFrame) -> Option<co::Node> {
    let _ = (w, it, frame);
    None
}

/// The text frame for text node `n`, `xf` being the node's transform into its parent's space;
/// the reader sets the common fields. `None` pastes the node's fallback, and the reader reports
/// the text as dropped.
pub(super) fn read_text(r: &mut Reader, n: &co::Node, text: &co::Text, xf: Affine) -> Option<Item> {
    let _ = (r, n, text, xf);
    None
}

/// See [`super::text_from_objects`].
pub(super) fn text_from_objects(payload: &co::Payload) -> Option<crate::clipboard::TextClip> {
    let _ = payload;
    None
}
