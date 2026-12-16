//! DesignCraft objects to and from craft-objects, the Craft apps' shared clipboard payload.

use super::ClipSnapshot;

/// The payload for `snap`'s objects. `cache` lays out their text (text frames carry their
/// outlines as a fallback) and is only read.
pub fn to_objects(snap: &ClipSnapshot, cache: &designcraft_compose::Cache) -> craft_objects::Payload {
    let _ = (snap, cache);
    craft_objects::Payload::new(craft_objects::model::Generator { app: "DesignCraft".into(), version: env!("CARGO_PKG_VERSION").into() })
}

/// The clipping for a decoded payload, and the report of what the paste could not keep: the
/// decode's report plus what DesignCraft cannot represent.
pub fn from_objects(decoded: craft_objects::Decoded) -> Result<(ClipSnapshot, craft_objects::Report), String> {
    let _ = decoded;
    Err("not yet".into())
}

/// Formatted text for a paste at the caret: the payload's stories as a frameless story slice, its
/// plain text, and the document the slice's styles and swatches come from (what
/// `Session::text_clipboard` holds). `None` when the payload has no text.
pub fn text_from_objects(payload: &craft_objects::Payload) -> Option<crate::clipboard::TextClip> {
    let _ = payload;
    None
}
