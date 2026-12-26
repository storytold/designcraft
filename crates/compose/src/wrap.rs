//! Text wrap around anchored objects.
//!
//! Page items wrap text through [`crate::frame_specs`]. An anchored object's position is known
//! only once its story is composed, so its wrap is applied afterwards:
//!
//! - **Other stories.** A story whose frames share a spread with another story's wrapping
//!   anchored objects is composed with those objects as obstacles, where the other story's own
//!   composition places them ([`neighbours`], [`compose_among`]). That composition doesn't
//!   include obstacles from further stories, so two stories whose anchored objects wrap each
//!   other's text don't depend on each other in a cycle.
//! - **Its own story.** An anchored object wraps the lines of its own story that come after the
//!   line holding its anchor; that line and the lines before it are never wrapped by it. An inline
//!   object lowered below its baseline (a negative Y offset) can reach into the lines after it: its
//!   wrap keeps them clear, as the other positions' wraps do (#3729). The story
//!   is composed again with the objects where the previous pass placed them until they stop
//!   moving. An object's wrap can push the anchors of the objects after it, so a chain of n such
//!   objects needs n + 1 more compositions: the k-th pass places the (k + 1)-th object where the
//!   wraps before it leave its anchor, and the last pass wraps around the last object. The story
//!   is composed at most that many more times (at least [`MIN_PASSES`]), and never more than
//!   [`MAX_PASSES`].

use designcraft_doc::{AnchoredObject, Document, Item, OBJECT_MARK, PageSide, SpreadRef, Story, StoryId};
use designcraft_geom::Affine;

use crate::reuse::{Reuse, Trace};
use crate::{ComposeOptions, ComposedStory, Exclusion, FrameSpec};

/// Most extra compositions of a story with its own anchored objects' wrap, however many objects
/// it has; a layout that keeps moving its objects (keep options, vertical justification) stops
/// sooner, after one per object and one more (but never fewer than [`MIN_PASSES`]).
pub(crate) const MAX_PASSES: usize = 64;

/// Fewest extra compositions allowed before giving up on a layout that keeps moving: a single
/// object that keep options or vertical justification move still gets the room it had before.
const MIN_PASSES: usize = 4;
// `clamp` needs min <= max.
const _: () = assert!(MIN_PASSES <= MAX_PASSES);

/// How far an obstacle may move between passes and still count as settled (points).
const SETTLED: f64 = 0.01;

/// A wrapping anchored object where its story's composition placed it.
#[derive(Clone, Debug)]
pub(crate) struct Obstacle<'a> {
    spread: SpreadRef,
    item: &'a Item,
    /// The object's parent space → spread space.
    xf: Affine,
    /// Story byte of the anchor, for obstacles in their own story.
    anchor: Option<usize>,
    /// Baseline of the line holding the anchor, for obstacles in their own story.
    anchor_baseline: Option<f64>,
}

/// The wrap may be set on the frame or on its placed graphic (Direct Selection).
fn wraps(o: &AnchoredObject) -> bool {
    o.item.has_wrap() && !o.item.hidden
}

/// Does `story` have an anchored object whose wrap can push text?
pub fn has_wrapping_objects(story: &Story) -> bool {
    story.objects.iter().any(|o| wraps(o))
}

/// Stories other than `sid` with wrapping anchored objects and a frame on a spread with one of
/// `sid`'s frames (in story id order).
pub fn neighbours(doc: &Document, sid: StoryId) -> Vec<StoryId> {
    let mut candidates: Vec<StoryId> = doc.stories.iter().filter(|(id, st)| **id != sid && has_wrapping_objects(st)).map(|(id, _)| *id).collect();
    if candidates.is_empty() {
        return candidates;
    }
    let spreads = story_spreads(doc, sid);
    candidates.retain(|c| story_spreads(doc, *c).iter().any(|s| spreads.contains(s)));
    candidates.sort_by_key(|c| c.0);
    candidates
}

/// Stories other than `sid` that `sid`'s wrapping anchored objects can push aside: those with a
/// frame on a spread with one of `sid`'s frames.
pub fn wrapped_by(doc: &Document, sid: StoryId) -> Vec<StoryId> {
    if !doc.story(sid).is_some_and(has_wrapping_objects) {
        return Vec::new();
    }
    let spreads = story_spreads(doc, sid);
    let mut out: Vec<StoryId> =
        doc.stories.keys().filter(|id| **id != sid && story_spreads(doc, **id).iter().any(|s| spreads.contains(s))).copied().collect();
    out.sort_by_key(|c| c.0);
    out
}

fn story_spreads(doc: &Document, sid: StoryId) -> Vec<SpreadRef> {
    let mut out = Vec::new();
    for f in doc.story(sid).map(|s| s.frames.as_slice()).unwrap_or_default() {
        if let Some(loc) = doc.find(*f)
            && !out.contains(&loc.spread)
        {
            out.push(loc.spread);
        }
    }
    out
}

/// The wrapping anchored objects `cs` (a composition of `story`) places. `own`: obstacles for the
/// story itself (anchors recorded).
pub(crate) fn obstacles<'a>(doc: &Document, story: &'a Story, cs: &ComposedStory, own: bool) -> Vec<Obstacle<'a>> {
    let mut out = Vec::new();
    if !has_wrapping_objects(story) {
        return out;
    }
    let anchors: Vec<usize> = story.text.match_indices(OBJECT_MARK).map(|(i, _)| i).collect();
    for ft in cs.frames.iter().filter(|ft| !ft.objects.is_empty()) {
        let Some(loc) = doc.find(ft.frame) else { continue };
        let Some(frame) = doc.item_at(&loc) else { continue };
        // A hidden frame's objects push nothing aside. A hidden layer's keep wrapping text unless
        // the layer suppresses their wrap, like page items ([`crate::layer_wraps_text`]). A frame
        // in a group is on the group's layer, as it is drawn ([`crate::shown_layer`]).
        if frame.hidden || !crate::layer_wraps_text(doc, crate::shown_layer(doc, &loc).unwrap_or(frame.layer)) {
            continue;
        }
        let fxf = doc.parent_xf(&loc) * doc.text_xf(frame);
        for o in &ft.objects {
            let Some(obj) = story.objects.get(o.index).filter(|obj| wraps(obj)) else { continue };
            let xf = fxf * Affine::translate(o.origin.to_vec2());
            if !xf.transform_rect_bbox(obj.item.bounds()).is_finite() {
                continue;
            }
            let anchor = if own {
                let Some(&a) = anchors.get(o.index) else { continue };
                Some(a)
            } else {
                None
            };
            let anchor_baseline = anchor.and_then(|_| ft.lines.get(o.line)).map(|l| l.baseline);
            out.push(Obstacle { spread: loc.spread, item: &obj.item, xf, anchor, anchor_baseline });
        }
    }
    out
}

/// The exclusions `obs` add to each of `specs` (frames that ignore wrap, type on a path and
/// frames the obstacle doesn't reach get none). They are built as for page items
/// ([`crate::wrap_obstacles`]): sides, contours, custom boundaries, the wrap of a graphic inside.
pub(crate) fn exclusions(doc: &Document, specs: &[FrameSpec], obs: &[Obstacle]) -> Vec<Vec<Exclusion>> {
    let mut out = vec![Vec::new(); specs.len()];
    if obs.is_empty() {
        return out;
    }
    for (spec, ex) in specs.iter().zip(&mut out) {
        if spec.opts.ignore_wrap || spec.opts.path.is_some() {
            continue;
        }
        let Some(loc) = doc.find(spec.id) else { continue };
        let Some(item) = doc.item_at(&loc) else { continue };
        let inv = (doc.parent_xf(&loc) * doc.text_xf(item)).inverse();
        let sp = doc.spread(loc.spread);
        let left = |x: f64| sp.and_then(|sp| sp.page_at_x(x).and_then(|pi| sp.pages.get(pi))).is_some_and(|p| p.side == PageSide::Left);
        let a = spec.area;
        for ob in obs.iter().filter(|o| o.spread == loc.spread) {
            let mut found = Vec::new();
            crate::wrap_obstacles(doc, ob.item, ob.xf, inv, spec.id, &left, 0, &mut found);
            for mut e in found {
                let r = e.rect;
                if r.is_finite() && r.x0 < a.x1 && r.x1 > a.x0 && r.y0 < a.y1 && r.y1 > a.y0 {
                    e.after = ob.anchor;
                    e.anchor_baseline = ob.anchor_baseline;
                    ex.push(e);
                }
            }
        }
    }
    out
}

fn with_exclusions(specs: &[FrameSpec], added: &[Vec<Exclusion>]) -> Vec<FrameSpec> {
    specs
        .iter()
        .zip(added)
        .map(|(s, ex)| {
            let mut s = s.clone();
            s.exclusions.extend(ex.iter().cloned());
            s
        })
        .collect()
}

fn settled(a: &[Vec<Exclusion>], b: &[Vec<Exclusion>]) -> bool {
    let near = |x: &Exclusion, y: &Exclusion| {
        x.mode == y.mode
            && x.after == y.after
            && (x.rect.x0 - y.rect.x0).abs() <= SETTLED
            && (x.rect.y0 - y.rect.y0).abs() <= SETTLED
            && (x.rect.x1 - y.rect.x1).abs() <= SETTLED
            && (x.rect.y1 - y.rect.y1).abs() <= SETTLED
    };
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| near(p, q)))
}

/// Composed [`neighbours`] of `sid`, for passing to [`compose_specs_among`].
pub fn neighbour_compositions(doc: &Document, sid: StoryId) -> Vec<ComposedStory> {
    neighbours(doc, sid).into_iter().map(|o| compose_among(doc, o, &ComposeOptions::default(), &[])).collect()
}

/// Compose `story` into `specs` with the wrapping anchored objects of `others` (from
/// [`neighbour_compositions`]) and of `story` itself, matching [`crate::compose_story`].
pub fn compose_specs_among(doc: &Document, story: &Story, specs: &[FrameSpec], opts: &ComposeOptions, others: &[ComposedStory]) -> ComposedStory {
    let refs: Vec<&ComposedStory> = others.iter().collect();
    compose_specs_among_traced(doc, story, specs.to_vec(), opts, &refs, None).0
}

/// Compose story `sid` with the wrapping anchored objects of `others` (compositions of its
/// [`neighbours`]) and of its own.
pub(crate) fn compose_among(doc: &Document, sid: StoryId, opts: &ComposeOptions, others: &[&ComposedStory]) -> ComposedStory {
    compose_among_traced(doc, sid, opts, others, None).0
}

/// [`compose_among`], also giving the trace for composing the story again after an edit, when
/// the composition leaves one ([`crate::reuse`]). `before` is the story before an edit with its
/// composition among the same `others` and that composition's trace: the paragraphs the edit
/// cannot change are taken from it. A story with wrapping anchored objects of its own is
/// composed whole and leaves no trace.
pub(crate) fn compose_among_traced(
    doc: &Document,
    sid: StoryId,
    opts: &ComposeOptions,
    others: &[&ComposedStory],
    before: Option<Reuse<'_>>,
) -> (ComposedStory, Option<Trace>) {
    let Some(st) = doc.story(sid) else { return (ComposedStory { story: sid, ..Default::default() }, None) };
    let specs = crate::frame_specs_placed(doc, sid, &opts.placed);
    compose_specs_among_traced(doc, st, specs, opts, others, before)
}

fn compose_specs_among_traced(
    doc: &Document,
    st: &Story,
    mut specs: Vec<FrameSpec>,
    opts: &ComposeOptions,
    others: &[&ComposedStory],
    before: Option<Reuse<'_>>,
) -> (ComposedStory, Option<Trace>) {
    if !others.is_empty() {
        let mut obs = Vec::new();
        for cs in others {
            if let Some(other) = doc.story(cs.story) {
                obs.extend(obstacles(doc, other, cs, false));
            }
        }
        let added = exclusions(doc, &specs, &obs);
        if added.iter().any(|e| !e.is_empty()) {
            specs = with_exclusions(&specs, &added);
        }
    }
    if !has_wrapping_objects(st) {
        return crate::compose_traced(doc, st, &specs, opts, before);
    }
    let mut out = crate::compose(doc, st, &specs, opts);
    let own = st.objects.iter().filter(|o| wraps(o)).count();
    let mut prev = vec![Vec::new(); specs.len()];
    for _ in 0..(own + 1).clamp(MIN_PASSES, MAX_PASSES) {
        let added = exclusions(doc, &specs, &obstacles(doc, st, &out, true));
        if settled(&added, &prev) {
            break;
        }
        out = crate::compose(doc, st, &with_exclusions(&specs, &added), opts);
        prev = added;
    }
    (out, None)
}
