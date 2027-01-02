//! The rules about the document as a whole and its pages: blend space, duplicate spot inks,
//! cross-references, page size and count, blank pages, bleed and slug. And thin strokes.

use std::collections::{BTreeSet, HashSet};

use designcraft_compose::Cache;
use designcraft_doc::xref::XREF_MARK;
use designcraft_doc::{BlendSpace, Document, Item, ItemId, Page, SpreadRef};
use designcraft_geom::{Affine, Rect, Vec2};
use designcraft_pdf::inks::DuplicateReason;

use super::overset::Shown;
use super::{Issue, white_overprint};
use crate::preflight_profile::{PreflightProfile, Rule, Size};

/// Measurements this close, in points, are the same: transforms and unit conversions round.
const SAME: f64 = 1e-6;

/// The issues of these rules that are on in `profile`, thin strokes aside ([`thin_stroke`]).
pub(super) fn check(
    locs: &super::Locator,
    cache: &Cache,
    shown: &Shown,
    profile: &PreflightProfile,
    stays: &dyn Fn(&mut Vec<Issue>),
    out: &mut Vec<Issue>,
) {
    let d = locs.d;
    if profile.on(Rule::BlendSpace) {
        out.extend(blend_space(d, profile));
    }
    if profile.on(Rule::DuplicateSpots) {
        duplicate_spots(d, out);
    }
    if profile.on(Rule::CrossReferences) {
        cross_references(locs, cache, shown, stays, out);
    }
    if profile.on(Rule::PageSize) {
        out.extend(d.pages().filter_map(|(at, _, page)| page_size(page, at, profile)));
    }
    if profile.on(Rule::PageCount) {
        out.extend(page_count(d, profile));
    }
    if profile.on(Rule::BlankPages) {
        blank_pages(d, out);
    }
    for (rule, kind, name, sides) in [(Rule::Bleed, "bleed", "Bleed", d.settings.bleed), (Rule::Slug, "slug", "Slug", d.settings.slug)] {
        if profile.on(rule) {
            out.extend(margin(rule, kind, name, sides, profile.number(rule, "minPt")));
        }
    }
}

fn blend_space(d: &Document, profile: &PreflightProfile) -> Option<Issue> {
    let (id, label) = match d.settings.blend_space {
        BlendSpace::Cmyk => ("cmyk", "CMYK"),
        BlendSpace::Rgb => ("rgb", "RGB"),
    };
    let required = profile.choice(Rule::BlendSpace, "require");
    let message = || format!("The transparency blend space is {label}, not {}", required.to_uppercase());
    (id != required).then(|| Issue::new(Rule::BlendSpace, "blendSpace", message(), None, None))
}

fn duplicate_spots(d: &Document, out: &mut Vec<Issue>) {
    let spot = |w: &&designcraft_color::Swatch| {
        matches!(w.value, designcraft_color::SwatchValue::Color { color_type: designcraft_color::ColorType::Spot, .. })
    };
    // Listing the inks converts their colours, for nothing when no two can be alike.
    if d.swatches.iter().filter(spot).count() < 2 {
        return;
    }
    let mut told = BTreeSet::new();
    for ink in designcraft_pdf::inks::ink_list(d) {
        for other in ink.duplicates {
            let pair = if ink.name <= other.name { (ink.name.clone(), other.name) } else { (other.name, ink.name.clone()) };
            if told.insert(pair.clone()) {
                let alike = match other.reason {
                    DuplicateReason::SameName => "their names differ only in case or spaces",
                    DuplicateReason::SameColor => "look the same",
                };
                let message = format!("Spot inks {} and {} print as separate plates but {alike}", pair.0, pair.1);
                out.push(Issue::new(Rule::DuplicateSpots, "duplicateSpot", message, None, None));
            }
        }
    }
}

/// Cross-references without a destination, in any text that shows (footnotes and cells included).
fn cross_references(locs: &super::Locator, cache: &Cache, text: &Shown, stays: &dyn Fn(&mut Vec<Issue>), out: &mut Vec<Issue>) {
    let d = locs.d;
    let mut anchors = HashSet::new();
    let mut any = false;
    crate::cmd::fonts::for_each_story(d, &mut |story| {
        anchors.extend(story.anchors.iter().map(|a| a.id));
        any |= !story.xrefs.is_empty();
    });
    if !any {
        return;
    }
    crate::cmd::fonts::for_each_story(d, &mut |story| {
        let gone: Vec<usize> =
            story.xrefs.iter().enumerate().filter(|(_, x)| x.target == 0 || !anchors.contains(&x.target)).map(|(k, _)| k).collect();
        let Some(end) = text.end(story).filter(|_| !gone.is_empty()) else { return };
        let visible = d.visible_spans(story);
        let shown = text.frames(d, cache, story);
        let marks: Vec<usize> = story.text.match_indices(XREF_MARK).map(|(at, _)| at).collect();
        for at in gone.into_iter().filter_map(|k| marks.get(k)).filter(|at| **at < end && visible.iter().any(|r| r.contains(*at))) {
            let frames = if story.frames.is_empty() {
                text.hosts(d, cache, story)
            } else {
                white_overprint::frames_showing(story, &shown, *at..*at + XREF_MARK.len_utf8())
            };
            // One issue, of a frame whose issue stays.
            let mut issues: Vec<Issue> = frames.into_iter().map(|item| unresolved(locs, cache, item)).collect();
            if issues.len() > 1 {
                stays(&mut issues);
            }
            out.extend(issues.into_iter().next());
        }
    });
}

/// The issue of a cross-reference that frame `item` shows; `None` in unplaced text.
fn unresolved(locs: &super::Locator, cache: &Cache, item: Option<ItemId>) -> Issue {
    let page = item.and_then(|id| super::shown_page(locs, cache, id));
    let message = "Unresolved cross-reference: its destination is not in the document".into();
    Issue::new(Rule::CrossReferences, "unresolvedCrossRef", message, item, page)
}

/// Page `at` when its size is none of the allowed ones, or it is turned the other way. A square
/// page has either orientation.
fn page_size(page: &Page, at: usize, profile: &PreflightProfile) -> Option<Issue> {
    let (w, h) = (page.width, page.height);
    let tolerance = profile.number(Rule::PageSize, "tolerance") + SAME;
    let near = |a: f64, b: f64| (a - b).abs() <= tolerance;
    let fits = |s: &Size| (near(w, s.width) && near(h, s.height)) || (near(w, s.height) && near(h, s.width));
    let sizes = profile.sizes(Rule::PageSize, "sizes");
    let why = match profile.choice(Rule::PageSize, "orientation") {
        _ if !sizes.is_empty() && !sizes.iter().any(fits) => "not an allowed page size",
        "portrait" if w > h + SAME => "not portrait",
        "landscape" if h > w + SAME => "not landscape",
        _ => return None,
    };
    Some(Issue::new(Rule::PageSize, "pageSize", format!("Page size {} × {} pt: {why}", points(w), points(h)), None, Some(at)))
}

/// `v` points to two decimals, without trailing zeros.
fn points(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn page_count(d: &Document, profile: &PreflightProfile) -> Option<Issue> {
    let n = d.page_count();
    let limit = |id| profile.count(Rule::PageCount, id).map(|v| v as usize);
    let odd = n % 2 == 1;
    let why = match (limit("min"), limit("max"), profile.choice(Rule::PageCount, "parity")) {
        (Some(min), _, _) if n < min => format!("at least {min} needed"),
        (_, Some(max), _) if n > max => format!("at most {max} allowed"),
        (_, _, "even") if odd => "an even number needed".into(),
        (_, _, "odd") if !odd => "an odd number needed".into(),
        _ => return None,
    };
    Some(Issue::new(Rule::PageCount, "pageCount", format!("Page count {n}: {why}"), None, None))
}

/// Pages no object reaches into, neither of the spread nor of the parent pages it shows.
fn blank_pages(d: &Document, out: &mut Vec<Issue>) {
    let mut at = 0;
    for (si, sp) in d.spreads.iter().enumerate() {
        for (pi, page) in sp.pages.iter().enumerate() {
            let area = page.bounds();
            let own = sp.items.iter().any(|it| reaches_into(it.bounds(), area));
            let shown =
                || d.shown_parent_items(SpreadRef::Doc(si), pi).into_iter().any(|p| reaches_into(p.item.bounds() + Vec2::new(p.dx, 0.0), area));
            if !own && !shown() {
                out.push(Issue::new(Rule::BlankPages, "blankPage", "Blank page".into(), None, Some(at)));
            }
            at += 1;
        }
    }
}

/// Whether `a` covers some of `page`. One that only lies against an edge, as an object of the
/// facing page can, doesn't; a line along the edge, which has no width to be on one side, does.
fn reaches_into(a: Rect, page: Rect) -> bool {
    let axis = |a0: f64, a1: f64, p0: f64, p1: f64| if a1 > a0 { a1 > p0 && a0 < p1 } else { a1 >= p0 && a0 <= p1 };
    axis(a.x0, a.x1, page.x0, page.x1) && axis(a.y0, a.y1, page.y0, page.y1)
}

/// Bleed or slug (`sides`: top, bottom, inside, outside) narrower than `min` points on a side.
fn margin(rule: Rule, kind: &'static str, name: &str, sides: [f64; 4], min: f64) -> Option<Issue> {
    let short: Vec<String> = ["top", "bottom", "inside", "outside"]
        .iter()
        .zip(sides)
        .filter(|(_, v)| *v < min - SAME)
        .map(|(side, v)| format!("{side} {} pt", points(v)))
        .collect();
    let message = || format!("{name} under {} pt: {}", points(min), short.join(", "));
    (!short.is_empty()).then(|| Issue::new(rule, kind, message(), None, None))
}

/// A visible stroke that prints thinner than the profile allows; `xf` takes the item's
/// coordinates to the spread's. Output scales the pen with the item, so under uneven scaling its
/// thinnest lines count. A weight of 0 is a hairline asked for as such.
pub(super) fn thin_stroke(it: &Item, xf: Affine, page: Option<usize>, profile: &PreflightProfile) -> Option<Issue> {
    if it.stroke.is_none() || it.stroke.weight <= 0.0 {
        return None;
    }
    let min = profile.number(Rule::StrokeWeight, "minPt");
    let weight = it.stroke.weight * scales(xf).0;
    let message = || format!("Stroke of {} pt (< {min} pt)", (weight * 1000.0).round() / 1000.0);
    (weight < min - SAME).then(|| Issue::new(Rule::StrokeWeight, "thinStroke", message(), Some(it.id), page))
}

/// The least and the most a length is scaled by under `xf`, over every direction: its singular
/// values.
pub(super) fn scales(xf: Affine) -> (f64, f64) {
    let [a, b, c, d, _, _] = xf.as_coeffs();
    let sum = a * a + b * b + c * c + d * d;
    let det = xf.determinant();
    // `sum` and the root are close for a very uneven scale: dividing by the larger value keeps the digits.
    let largest = ((sum + (sum * sum - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt();
    (if largest > 0.0 { det.abs() / largest } else { 0.0 }, largest)
}
