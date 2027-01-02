//! What an object copy holds and how it travels: the snapshot a copy keeps for paste in this
//! process, DesignCraft's own clipboard flavour for paste in another DesignCraft, and the
//! craft-objects payload for paste in another Craft app ([`objects`]).

use std::sync::Arc;

use designcraft_doc::Document;

pub mod objects;

/// One object copy: the clipping (a document whose spread 0 holds copies of the copied items, in
/// spread coordinates, with the stories, swatches, styles and assets they use, and the source
/// document's colour profiles for Paste's colour policy) and the x Paste measures their distance
/// from (the spine, or the left edge of single-sided pages).
#[derive(Clone, Debug)]
pub struct ClipSnapshot {
    pub doc: Arc<Document>,
    pub origin: f64,
    /// The document the copy was made in, as `(uid, identity epoch)` of its state: Paste there keeps the copied
    /// hyperlinks' page and anchor destinations, which mean something only in that document. `None` for a copy read
    /// from the system clipboard, which another process or app may have made.
    pub source: Option<(u64, u64)>,
    /// Marks a copy made in a DesignCraft process ([`new_copy_mark`]), so the process knows its own copy again
    /// when it comes back as the private flavour (a clipboard manager may have taken the clipboard over);
    /// `None` for a clipping from elsewhere.
    pub copy: Option<u64>,
}

/// A mark for a new copy: random, so no other process's copy has it.
pub(crate) fn new_copy_mark() -> u64 {
    use std::hash::BuildHasher;
    static COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::collections::hash_map::RandomState::new().hash_one(COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// Where this session's own object copy came from, kept beside it so Paste can tell a copy from the
/// active document from one from another, even after the source has closed. It belongs to the copy
/// whose clipping `clip` points at, and holds no part of the source document itself.
#[derive(Clone, Debug)]
pub(crate) struct ClipOrigin {
    clip: std::sync::Weak<Document>,
    /// The copy's [`ClipSnapshot::copy`].
    copy: u64,
    /// The source's [`crate::DocState::uid`] and [`crate::DocState::identity_epoch`].
    pub(crate) uid: u64,
    pub(crate) epoch: u64,
    /// The source's file when copied (`None`: never saved).
    pub(crate) path: Option<String>,
    /// The source's text anchors when copied, id to name.
    pub(crate) anchors: std::collections::HashMap<u64, String>,
}

impl ClipOrigin {
    pub(crate) fn new(clip: &Arc<Document>, copy: u64, source: &crate::DocState, anchors: std::collections::HashMap<u64, String>) -> Self {
        ClipOrigin { clip: Arc::downgrade(clip), copy, uid: source.uid, epoch: source.identity_epoch, path: source.path.clone(), anchors }
    }

    /// Whether this is the origin of `snap`: a clone of the copy's snapshot, which shares its clipping, or
    /// the copy decoded from the system clipboard, another allocation with the copy's mark. The weak pointer
    /// keeps the allocation, so no later clipping can take its address.
    pub(crate) fn is_of(&self, snap: &ClipSnapshot) -> bool {
        std::ptr::eq(self.clip.as_ptr(), Arc::as_ptr(&snap.doc)) || snap.copy == Some(self.copy)
    }
}

/// The MIME type of DesignCraft's own clipboard flavour.
pub const PRIVATE_MIME: &str = "application/x-designcraft-clip-v1";

/// The MIME type of the Craft apps' shared object flavour.
pub const OBJECTS_MIME: &str = craft_objects::MIME;

/// The private flavour's first bytes. After them: the origin (f64, little-endian), the length of
/// the clipping's `.designcraft` bytes (u64, little-endian), then those bytes, then [`COPY_MARK`]
/// and the copy's mark (u64, little-endian) when it has one. The length lets a read ignore what
/// follows the document: a Windows read may pad the data with zero bytes, and a reader that
/// predates the mark skips it.
const PRIVATE_MAGIC: &[u8; 8] = b"DCCLIP\x00\x01";

/// What comes before the copy's mark in the private flavour.
const COPY_MARK: &[u8; 8] = b"DCCOPY\x00\x01";

/// DesignCraft's own flavour of `snap`: the clipping as File › Save writes a document, and the
/// origin. `None` when the document can't be written.
pub fn encode_private(snap: &ClipSnapshot) -> Option<Vec<u8>> {
    let doc = crate::cmd::to_bytes(&snap.doc).map_err(|e| log::warn!("the copy's DesignCraft flavour: {e}")).ok()?;
    let mut out = Vec::with_capacity(PRIVATE_MAGIC.len() + 16 + doc.len());
    out.extend_from_slice(PRIVATE_MAGIC);
    out.extend_from_slice(&snap.origin.to_le_bytes());
    out.extend_from_slice(&(doc.len() as u64).to_le_bytes());
    out.extend_from_slice(&doc);
    if let Some(copy) = snap.copy {
        out.extend_from_slice(COPY_MARK);
        out.extend_from_slice(&copy.to_le_bytes());
    }
    Some(out)
}

/// The copy in [`encode_private`]'s bytes. They come from another process, so the document is
/// read and checked as File › Open reads a file.
pub fn decode_private(bytes: &[u8]) -> Result<ClipSnapshot, String> {
    let rest = bytes.strip_prefix(PRIVATE_MAGIC).ok_or("not a DesignCraft clip")?;
    let (origin, rest) = rest.split_first_chunk::<8>().ok_or("the DesignCraft clip is cut short")?;
    let (len, rest) = rest.split_first_chunk::<8>().ok_or("the DesignCraft clip is cut short")?;
    let origin = f64::from_le_bytes(*origin);
    if !origin.is_finite() {
        return Err("the DesignCraft clip's origin is not a number".into());
    }
    let len = usize::try_from(u64::from_le_bytes(*len)).ok().filter(|len| *len <= rest.len()).ok_or("the DesignCraft clip is cut short")?;
    let (doc, rest) = rest.split_at(len);
    let copy = rest.strip_prefix(COPY_MARK).and_then(|mark| mark.first_chunk::<8>()).map(|mark| u64::from_le_bytes(*mark));
    let doc = crate::cmd::from_bytes(doc).map_err(|e| e.to_string())?;
    Ok(ClipSnapshot { doc: Arc::new(doc), origin, source: None, copy })
}

/// The copy in a craft-objects bundle another Craft app wrote, and the names of what the paste
/// could not keep, for people ("gradient shape").
pub fn decode_objects(bytes: &[u8]) -> Result<(ClipSnapshot, Vec<String>), String> {
    let decoded = craft_objects::bundle::decode(bytes, &craft_objects::Limits::DEFAULT).map_err(|e| e.to_string())?;
    let (snap, report) = objects::from_objects(decoded)?;
    Ok((snap, report.dropped().iter().map(|f| f.name().replace('_', " ")).collect()))
}

/// The formatted text in a craft-objects bundle, for a paste at the caret; `None` when the
/// bundle can't be read or holds no text.
pub fn text_from_objects_bundle(bytes: &[u8]) -> Option<TextClip> {
    let decoded = craft_objects::bundle::decode(bytes, &craft_objects::Limits::DEFAULT).map_err(|e| log::warn!("pasted objects: {e}")).ok()?;
    objects::text_from_objects(&decoded.payload)
}

/// Copied text with its formatting: a frameless story slice, its plain text, and the document its
/// styles, swatches and placed graphics come from.
pub type TextClip = (Arc<designcraft_doc::Story>, String, Arc<Document>);

/// The slice of a [`TextClip`] copied in this session and the document it was copied in, as
/// [`ClipSnapshot::source`] names it.
pub(crate) type TextClipOrigin = (std::sync::Weak<designcraft_doc::Story>, (u64, u64));

/// What a copy made in this process leaves with the system clipboard, by which Paste knows the
/// clipboard still holds that copy: an object copy's snapshot, a text copy's slice (the
/// [`TextClip`]'s), or a copy of whole rows or columns (the [`TrackCopy`]'s table).
#[derive(Clone, Debug)]
pub enum OwnCopy {
    Objects(Arc<ClipSnapshot>),
    Text(Arc<designcraft_doc::Story>),
    Tracks(Arc<designcraft_doc::Table>),
}

impl OwnCopy {
    /// Whether both are the same copy.
    pub fn is(&self, other: &OwnCopy) -> bool {
        match (self, other) {
            (OwnCopy::Objects(a), OwnCopy::Objects(b)) => Arc::ptr_eq(a, b),
            (OwnCopy::Text(a), OwnCopy::Text(b)) => Arc::ptr_eq(a, b),
            (OwnCopy::Tracks(a), OwnCopy::Tracks(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A text copy that is exactly one table of a document story: the copied slice (the
/// [`TextClip`]'s, which the copy is of while that clip is the session's), the document as it was
/// at the copy, the story and the table.
#[derive(Clone)]
pub(crate) struct TableCopy {
    pub(crate) slice: Arc<designcraft_doc::Story>,
    pub(crate) doc: Arc<Document>,
    pub(crate) story: designcraft_doc::StoryId,
    pub(crate) table: Arc<designcraft_doc::Table>,
    /// `table` is a selected cell range cut out of the story's table of the same id, not that table.
    pub(crate) cut_out: bool,
    /// The region style names each cell of `table` had where it was copied from, row by row
    /// ([`designcraft_doc::Styles::region_names`]).
    pub(crate) regions: Arc<Vec<Vec<String>>>,
}

/// Whether a [`TrackCopy`] holds rows or columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Rows,
    Columns,
}

/// A copy of whole rows or columns of a table, for Table › Paste Before / Paste After: a table
/// holding only the copied tracks (merged areas cut to them), and what pasting their cells needs
/// from the document they came from (its stories shown by anchored text frames, its graphics,
/// styles and swatches; nothing on spreads).
#[derive(Clone, Debug)]
pub struct TrackCopy {
    pub kind: TrackKind,
    pub table: Arc<designcraft_doc::Table>,
    pub source: Arc<Document>,
    /// The document the copy was made in, as [`ClipSnapshot::source`] names it.
    pub origin: (u64, u64),
    /// The region style names each cell of `table` had where it was copied from, row by row
    /// ([`designcraft_doc::Styles::region_names`]).
    pub regions: Arc<Vec<Vec<String>>>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Session;

    #[test]
    fn the_private_flavour_without_a_whole_copy_mark_reads_as_unmarked() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].clone();
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let snap = s.clipboard.clone().unwrap();
        assert!(snap.copy.is_some(), "a copy made here is marked");
        let marked = encode_private(&snap).expect("the flavour");
        // Cut inside the mark: its tag and half its number.
        let cut = &marked[..marked.len() - 4];
        // As a writer that predates the mark writes it.
        let legacy = encode_private(&ClipSnapshot { copy: None, ..snap.clone() }).expect("the flavour");
        assert!(legacy.len() < marked.len());
        let ids = |d: &Document| d.spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>();
        for bytes in [cut, &legacy[..]] {
            let back = decode_private(bytes).expect("it decodes");
            assert_eq!(back.copy, None);
            assert_eq!(ids(&back.doc), ids(&snap.doc));
        }
    }

    #[test]
    fn the_private_flavour_keeps_the_items_their_story_an_embedded_asset_and_the_origin() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let text = s.execute("frame.create", &json!({"rect": [72, 72, 272, 132], "content": "text", "text": "Copied words"})).unwrap()["id"].clone();
        let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![200; 64] }.to_png();
        let pic =
            s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(&png), "name": "dot.png", "x": 72, "y": 200})).unwrap()["id"].clone();
        s.execute("selection.set", &json!({"ids": [text, pic]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let snap = s.clipboard.clone().unwrap();
        // A Windows read may leave zero bytes after the data.
        let mut bytes = encode_private(&snap).expect("the flavour");
        bytes.extend([0; 7]);
        let back = decode_private(&bytes).expect("it decodes");
        assert_eq!(back.origin, snap.origin);
        let ids = |d: &Document| d.spreads[0].items.iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids(&back.doc), ids(&snap.doc));
        assert!(back.doc.stories.values().any(|st| st.text == "Copied words"), "the story's text");
        let asset = back.doc.assets.values().next().expect("the placed image");
        assert_eq!(asset.data.load().unwrap().as_slice(), png.as_slice(), "the embedded image's bytes");
        assert_eq!(back.copy, snap.copy, "the copy's mark");
        // Cut short inside the document: before the padding and the copy's mark.
        let mark = if snap.copy.is_some() { COPY_MARK.len() + 8 } else { 0 };
        assert!(decode_private(&bytes[..bytes.len() - 7 - mark - 20]).is_err(), "cut short");
        assert!(decode_private(b"DCCLIP").is_err());
    }

    #[test]
    fn the_private_flavour_of_a_copy_from_a_later_spread_pastes_in_place_there() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
        let spread = serde_json::to_value(designcraft_doc::SpreadRef::Doc(1)).unwrap();
        // On the right-hand page of spread 1 (pages 2 and 3).
        let spine = s.doc().unwrap().doc.spreads[1].pages[1].x;
        let rect = [spine + 40.0, 60.0, spine + 140.0, 160.0];
        let id = s.execute("frame.create", &json!({"spread": spread, "rect": rect})).unwrap()["id"].clone();
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let bytes = encode_private(s.clipboard.as_ref().unwrap()).expect("the flavour");

        // Another process: the decoded copy is all it has.
        let mut other = Session::new();
        other.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
        other.clipboard = Some(decode_private(&bytes).expect("it decodes"));
        let ids = other.execute("edit.pasteInPlace", &json!({"spread": spread})).unwrap()["ids"].clone();
        let d = &other.doc().unwrap().doc;
        let it = d.spreads[1].items.iter().find(|i| json!(i.id.0) == ids[0]).expect("pasted on spread 1");
        let b = it.bounds();
        assert!((b.x0 - rect[0]).abs() < 1e-6 && (b.y0 - rect[1]).abs() < 1e-6, "{b:?} for {rect:?}");
    }
}
