//! Placed PDF pages lose the isolated transparency group the embedding gives every one of them
//! when nothing in the page needs it.
//!
//! krilla embeds a placed page through hayro-write as a Form XObject that always carries
//! `/Group <</S /Transparency /I true …>>`, whether or not the source page has one. Isolation only
//! changes the picture when the page's content blends with what is under it: a blend mode other than
//! Normal, a soft mask, overprint (which would leave the inks of the layout below in place), or a
//! knockout group. Without those the page draws the same, but PDFKit on
//! iPhone and iPad shows a page placed more than once upside down, misplaced or not at all while it
//! has the group. So a placed page keeps its group only when its content blends.
//!
//! A placed page is recognised as a Form XObject with a `/Matrix` and an isolated transparency
//! group: krilla's own Form XObjects (opacity, blend and soft-mask groups) have no `/Matrix`. The forms
//! inside it are the source's own artwork and stay as they are: one may be drawn with a blend mode set
//! outside it, which its group applies to the whole of it.
//! In a knockout group the placed page has to stay one object: without a group of its own, each of its marks would
//! knock out the ones before it. So a page drawn in one, there or elsewhere too, keeps its group.
//! Anything that can't be checked within the limits keeps its group.

use std::collections::{BTreeMap, HashSet};

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Dict, Name, Object, ObjectIdentifier, Stream};

use crate::optional_content::{append_with, edited_with, has_entry};
use crate::{PdfError, Result};

/// Nesting depth of resources (forms in forms, patterns, soft masks) that is followed.
const MAX_DEPTH: usize = 32;
/// Resource dictionaries looked at in all; a file past this keeps every group.
const MAX_SCOPES: usize = 20_000;

fn damaged() -> PdfError {
    PdfError::Write("the exported PDF could not be checked for placed-page groups".into())
}

fn encrypted() -> PdfError {
    PdfError::Write("an encrypted PDF cannot be updated".into())
}

/// `bytes` with the transparency group taken off every placed page whose content doesn't blend
/// with what is under it, as an incremental update. Unchanged when there is none.
pub(crate) fn drop_needless_groups(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let pdf = Pdf::new(bytes.clone()).map_err(|_| damaged())?;
    let mut walk = Walk { changes: BTreeMap::new(), kept: HashSet::new(), seen: HashSet::new(), scopes: 0, cut_short: false };
    for page in pdf.pages().iter() {
        if let Some(res) = page_resources(&pdf, page.raw()) {
            walk.resources(&res, false, 0);
        }
    }
    walk.changes.retain(|id, _| !walk.kept.contains(id));
    // What was not reached could draw one of these pages in a knockout group.
    if walk.changes.is_empty() || walk.cut_short {
        return Ok(bytes);
    }
    let ordered: Vec<(ObjectIdentifier, Vec<u8>)> = walk.changes.into_iter().collect();
    append_with(&bytes, &ordered, None, damaged, encrypted)
}

/// A page's resources: its own, or the nearest ancestor's.
fn page_resources<'a>(pdf: &'a Pdf, page: &Dict<'a>) -> Option<Dict<'a>> {
    if has_entry(page, b"Resources") {
        return page.get::<Dict<'a>>(b"Resources");
    }
    let mut parent = page.get_ref(b"Parent");
    let mut seen = HashSet::new();
    for _ in 0..MAX_DEPTH {
        let id: ObjectIdentifier = parent?.into();
        if !seen.insert(id) {
            return None;
        }
        let dict = pdf.xref().get::<Dict<'a>>(id)?;
        if has_entry(&dict, b"Resources") {
            return dict.get::<Dict<'a>>(b"Resources");
        }
        parent = dict.get_ref(b"Parent");
    }
    None
}

struct Walk {
    changes: BTreeMap<ObjectIdentifier, Vec<u8>>,
    /// Placed pages drawn in a knockout group.
    kept: HashSet<ObjectIdentifier>,
    /// The forms looked at, in a knockout group (`true`) and outside one.
    seen: HashSet<(ObjectIdentifier, bool)>,
    scopes: usize,
    /// Forms nested deeper than the limit were left out.
    cut_short: bool,
}

impl Walk {
    /// Every Form XObject drawn from `res`, and the forms inside krilla's own. `knockout`: `res` belongs to a knockout
    /// group, or to something drawn in one.
    fn resources<'a>(&mut self, res: &Dict<'a>, knockout: bool, depth: usize) {
        if depth >= MAX_DEPTH {
            self.cut_short = true;
            return;
        }
        let Some(xobjects) = res.get::<Dict<'a>>(b"XObject") else { return };
        for key in xobjects.keys() {
            let Some(form) = xobjects.get::<Stream<'a>>(key.as_ref()) else { continue };
            if form.dict().get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Form") || !self.seen.insert((form.obj_id(), knockout)) {
                continue;
            }
            if is_placed_page(form.dict()) {
                if knockout {
                    self.kept.insert(form.obj_id());
                    continue;
                }
                let mut budget = Budget { seen: HashSet::new(), scopes: &mut self.scopes };
                if !budget.blends_stream(&form, 0) {
                    self.drop_group(&form);
                }
            } else if let Some(inner) = form.dict().get::<Dict<'a>>(b"Resources") {
                self.resources(&inner, knockout || knocks_out(form.dict()), depth + 1);
            }
        }
    }

    /// Rewrite `form` without its `/Group`, keeping its data as it is.
    fn drop_group(&mut self, form: &Stream<'_>) {
        let raw = form.raw_data();
        let len = raw.len().to_string();
        let Ok(dict) = edited_with(form.dict(), &[(b"Group", b""), (b"Length", len.as_bytes())], damaged) else { return };
        let mut body = dict;
        body.extend_from_slice(b"\nstream\n");
        body.extend_from_slice(&raw);
        body.extend_from_slice(b"\nendstream");
        self.changes.insert(form.obj_id(), body);
    }
}

/// A Form XObject made from a placed page: a `/Matrix` and an isolated transparency group.
fn is_placed_page(form: &Dict<'_>) -> bool {
    let Some(group) = form.get::<Dict<'_>>(b"Group") else { return false };
    has_entry(form, b"Matrix") && group.get::<Name<'_>>(b"S").as_deref() == Some(b"Transparency") && group.get::<bool>(b"I") == Some(true)
}

/// Whether a Form XObject is a knockout group.
fn knocks_out(form: &Dict<'_>) -> bool {
    form.get::<Dict<'_>>(b"Group").is_some_and(|group| group.get::<bool>(b"K") == Some(true))
}

/// Bounded search for anything that blends with the backdrop.
struct Budget<'b> {
    seen: HashSet<ObjectIdentifier>,
    scopes: &'b mut usize,
}

impl Budget<'_> {
    /// Whether `stream`'s content (and what it draws) could blend with what is under it; true
    /// when that can't be told within the limits, so the group stays.
    fn blends_stream(&mut self, stream: &Stream<'_>, depth: usize) -> bool {
        if !self.seen.insert(stream.obj_id()) {
            return false;
        }
        let dict = stream.dict();
        // A knockout group inside changes how its own objects combine.
        if knocks_out(dict) {
            return true;
        }
        match dict.get::<Dict<'_>>(b"Resources") {
            Some(res) => self.blends(&res, depth),
            // Without resources of its own a form uses those of what draws it: scanned already for a form inside the
            // placed page, not for the placed page itself.
            None => depth == 0,
        }
    }

    fn blends(&mut self, res: &Dict<'_>, depth: usize) -> bool {
        *self.scopes += 1;
        if depth >= MAX_DEPTH || *self.scopes > MAX_SCOPES {
            return true;
        }
        let state_blends = |gs: &Dict<'_>| blend_mode_blends(gs) || soft_mask(gs) || overprints(gs);
        // A shading pattern paints with a graphics state of its own, and the glyphs of a Type 3 font draw from the
        // font's resources.
        let mut shadings = members(res, b"Pattern").into_iter().filter_map(|pattern| pattern.get::<Dict<'_>>(b"ExtGState"));
        if members(res, b"ExtGState").iter().any(state_blends) || shadings.any(|gs| state_blends(&gs)) {
            return true;
        }
        for font in members(res, b"Font") {
            if font.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Type3")
                && font.get::<Dict<'_>>(b"Resources").is_some_and(|inner| self.blends(&inner, depth + 1))
            {
                return true;
            }
        }
        for kind in [b"XObject".as_slice(), b"Pattern"] {
            let Some(children) = res.get::<Dict<'_>>(kind) else { continue };
            for key in children.keys() {
                if let Some(child) = children.get::<Stream<'_>>(key.as_ref())
                    && child.dict().get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Image")
                    && self.blends_stream(&child, depth + 1)
                {
                    return true;
                }
            }
        }
        false
    }
}

/// The dictionaries in entry `kind` of the resources `res`.
fn members<'a>(res: &Dict<'a>, kind: &[u8]) -> Vec<Dict<'a>> {
    let Some(entry) = res.get::<Dict<'a>>(kind) else { return Vec::new() };
    entry.keys().filter_map(|key| entry.get::<Dict<'a>>(key.as_ref())).collect()
}

/// A `/BM` other than Normal (or its old name Compatible); an array counts as blending.
fn blend_mode_blends(gs: &Dict<'_>) -> bool {
    if !has_entry(gs, b"BM") {
        return false;
    }
    match gs.get::<Name<'_>>(b"BM") {
        Some(name) => !matches!(name.as_ref(), b"Normal" | b"Compatible"),
        None => !matches!(gs.get::<Object<'_>>(b"BM"), Some(Object::Null(_))),
    }
}

/// Overprint for fills or strokes. In an isolated group it stays among the page's own marks.
fn overprints(gs: &Dict<'_>) -> bool {
    gs.get::<bool>(b"OP") == Some(true) || gs.get::<bool>(b"op") == Some(true)
}

/// A soft mask other than `/None`.
fn soft_mask(gs: &Dict<'_>) -> bool {
    has_entry(gs, b"SMask") && gs.get::<Name<'_>>(b"SMask").as_deref() != Some(b"None")
}

#[cfg(test)]
mod tests;
