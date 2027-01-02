//! The text patcher: stories whose text changed.

use std::collections::BTreeMap;
use std::ops::Range;

use designcraft_doc::{INDEX_MARK, StoryId};

use crate::overlay::{TextEdit, part_text, patch_story};

use super::Failed;
use super::parts::{Parts, story_parts};

/// Character differences a multi-edit comparison works out before the whole span counts as one edit.
const MAX_DIFFERENCES: usize = 1_000;

const ALIGNS: [Align; 3] = [Align::Front, Align::Back, Align::Pieces];

/// A story whose text changed.
pub(super) struct TextChange<'a> {
    /// The story's `Self` in the original package.
    pub name: &'a str,
    pub id: StoryId,
    pub old: &'a str,
    pub new: &'a str,
}

/// Which of the stories with these ids come out as wanted when the original is read with the
/// given story parts changed.
type Right<'a> = dyn Fn(&Parts, &[StoryId]) -> Vec<StoryId> + 'a;

/// How a try reads the changes: the same way for every story, or each story its own way.
#[derive(Clone, Copy)]
enum Reading {
    All(Align),
    Each,
}

/// The ways to patch `changes` into the story parts of `original`, one for each distinct reading of
/// where the text changed, each made when it is asked for.
pub(super) fn attempts<'a>(
    original: &[u8],
    changes: &'a [TextChange<'a>],
    right: &'a Right<'a>,
) -> Result<impl Iterator<Item = Result<Parts, Failed>> + 'a, Failed> {
    let parts = story_parts(original, &changes.iter().map(|c| c.name).collect()).map_err(Failed::Package)?;
    let changes = changes.iter().map(|c| in_the_part(c, parts.get(c.name))).collect::<Result<Vec<_>, _>>()?;
    let mut tried: Vec<Vec<Vec<TextEdit>>> = Vec::new();
    Ok([Reading::All(Align::Front), Reading::All(Align::Back), Reading::All(Align::Pieces), Reading::Each].into_iter().filter_map(move |reading| {
        let edits: Vec<Vec<TextEdit>> = match reading {
            Reading::All(align) => changes.iter().map(|c| text_edits(c.old, c.new, align)).collect(),
            Reading::Each => each_its_own(&parts, &changes, right)?,
        };
        if tried.contains(&edits) {
            return None;
        }
        tried.push(edits.clone());
        Some(patch(&parts, &changes, &edits))
    }))
}

/// For each of several changes, the edits of the first reading that gives its story as wanted:
/// where typed text goes among equal characters decides the format it takes, so one story may need
/// what another can't have.
///
/// A story's text reads the same whatever is patched into the others, so each reading is tried on
/// all the stories still without one at once: reading the whole package for each story would take
/// work that grows with the square of their number. The result is read back as a whole afterwards.
fn each_its_own(parts: &BTreeMap<String, (String, Vec<u8>)>, changes: &[TextChange], right: &Right) -> Option<Vec<Vec<TextEdit>>> {
    if changes.len() < 2 {
        return None;
    }
    let mut chosen: BTreeMap<StoryId, Vec<TextEdit>> = BTreeMap::new();
    for align in ALIGNS {
        let (mut patched, mut tried) = (Parts::new(), BTreeMap::new());
        for change in changes.iter().filter(|c| !chosen.contains_key(&c.id)) {
            let edits = text_edits(change.old, change.new, align);
            // A story this reading can't be patched into leaves the others to be tried.
            if let Ok(part) = patch(parts, std::slice::from_ref(change), std::slice::from_ref(&edits)) {
                patched.extend(part);
                tried.insert(change.id, edits);
            }
        }
        if tried.is_empty() {
            continue;
        }
        let ids: Vec<StoryId> = tried.keys().copied().collect();
        for id in right(&patched, &ids) {
            if let Some(edits) = tried.remove(&id) {
                chosen.insert(id, edits);
            }
        }
    }
    changes.iter().map(|c| chosen.remove(&c.id)).collect()
}

/// `change` with its texts as the story's part has them. Import places the index cross-references
/// (See, See also) that the package keeps on topics, not in text, as markers at the start of the
/// first story with text: they are in the document's text but in no part, so the edits of the part
/// count without them.
fn in_the_part<'a>(change: &TextChange<'a>, part: Option<&(String, Vec<u8>)>) -> Result<TextChange<'a>, Failed> {
    let leading = |text: &str| text.chars().take_while(|&c| c == INDEX_MARK).count();
    let in_part = part.and_then(|(_, xml)| part_text(xml).ok()).map_or(0, |text| leading(&text));
    let placed = leading(change.old).saturating_sub(in_part);
    if leading(change.new) < placed {
        let name = change.name;
        return Err(Failed::ForGood(format!("story {name}: its text changed in front of index cross-references that import places at its start")));
    }
    let cut = placed * INDEX_MARK.len_utf8();
    let (old, new) = (change.old.get(cut..).unwrap_or_default(), change.new.get(cut..).unwrap_or_default());
    Ok(TextChange { name: change.name, id: change.id, old, new })
}

/// `parts` (`Self` → (entry name, bytes)) with each change's `edits` made.
fn patch(parts: &BTreeMap<String, (String, Vec<u8>)>, changes: &[TextChange], edits: &[Vec<TextEdit>]) -> Result<Parts, Failed> {
    let mut patched = Parts::new();
    for (&TextChange { name, .. }, edits) in changes.iter().zip(edits) {
        let Some((part, xml)) = parts.get(name) else { return Err(Failed::ForGood(format!("story {name} has no part in the original package"))) };
        let bytes = patch_story(xml, edits).map_err(|e| Failed::ThisWay(format!("story {name}: {e}")))?;
        patched.insert(part.clone(), bytes);
    }
    Ok(patched)
}

/// How the changed span of a text is found.
#[derive(Clone, Copy)]
pub(super) enum Align {
    /// One edit, taking as much unchanged text before it as there is.
    Front,
    /// One edit, taking as much unchanged text after it as there is.
    Back,
    /// An edit for each separate change.
    Pieces,
}

/// The edits that turn `old` into `new`, in [`patch_story`]'s terms. The two differ.
pub(super) fn text_edits(old: &str, new: &str, align: Align) -> Vec<TextEdit> {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let shorter = a.len().min(b.len());
    let front = |limit: usize| a.iter().zip(&b).take(limit).take_while(|(x, y)| x == y).count();
    let back = |limit: usize| a.iter().rev().zip(b.iter().rev()).take(limit).take_while(|(x, y)| x == y).count();
    let (head, tail) = match align {
        Align::Back => {
            let tail = back(shorter);
            (front(shorter - tail), tail)
        }
        Align::Front | Align::Pieces => {
            let head = front(shorter);
            (head, back(shorter - head))
        }
    };
    let old_span = a.get(head..a.len() - tail).unwrap_or_default();
    let new_span = b.get(head..b.len() - tail).unwrap_or_default();
    let whole = || vec![(0..old_span.len(), 0..new_span.len())];
    let spans = match align {
        Align::Pieces => pieces(old_span, new_span).unwrap_or_else(whole),
        Align::Front | Align::Back => whole(),
    };
    spans
        .into_iter()
        .map(|(was, now)| TextEdit { range: head + was.start..head + was.end, text: new_span.get(now).unwrap_or_default().iter().collect() })
        .collect()
}

/// The separate changed spans of `a` and `b` (Myers' difference algorithm), in order, each as
/// (span of `a`, span of `b`); `None` when they differ in more than [`MAX_DIFFERENCES`] characters.
fn pieces(a: &[char], b: &[char]) -> Option<Vec<(Range<usize>, Range<usize>)>> {
    let (n, m) = (isize::try_from(a.len()).ok()?, isize::try_from(b.len()).ok()?);
    let max = MAX_DIFFERENCES.min(a.len() + b.len()) as isize;
    // `reach[d][(k + d) / 2]`: how far into `a` a path of `d` differences gets on diagonal `k`.
    let mut reach: Vec<Vec<isize>> = Vec::new();
    let at = |row: &[isize], d: isize, k: isize| usize::try_from((k + d) / 2).ok().and_then(|i| row.get(i).copied());
    let down = |row: &[isize], d: isize, k: isize| k == -d || (k != d && at(row, d - 1, k - 1) < at(row, d - 1, k + 1));
    let mut found = None;
    'search: for d in 0..=max {
        let mut row = Vec::new();
        let mut k = -d;
        while k <= d {
            let mut x = match reach.last() {
                None => 0,
                Some(last) if down(last, d, k) => at(last, d - 1, k + 1)?,
                Some(last) => at(last, d - 1, k - 1)? + 1,
            };
            while x < n && x - k < m && a.get(usize::try_from(x).ok()?) == b.get(usize::try_from(x - k).ok()?) {
                x += 1;
            }
            row.push(x);
            if x >= n && x - k >= m {
                found = Some(d);
                reach.push(row);
                break 'search;
            }
            k += 2;
        }
        reach.push(row);
    }
    // Walk back from the end, one difference at a time.
    let (mut x, mut y) = (n, m);
    let mut out: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for d in (1..=found?).rev() {
        let last = reach.get(usize::try_from(d - 1).ok()?)?;
        let k = x - y;
        let inserted = down(last, d, k);
        let from_k = if inserted { k + 1 } else { k - 1 };
        let from_x = at(last, d - 1, from_k)?;
        let from_y = from_x - from_k;
        // The difference itself, before the equal characters that follow it.
        let (to_x, to_y) = if inserted { (from_x, from_y + 1) } else { (from_x + 1, from_y) };
        let was = usize::try_from(from_x).ok()?..usize::try_from(to_x).ok()?;
        let now = usize::try_from(from_y).ok()?..usize::try_from(to_y).ok()?;
        match out.last_mut() {
            // Nothing unchanged between this difference and the one after it: one edit.
            Some((next_was, next_now)) if next_was.start == was.end && next_now.start == now.end => {
                next_was.start = was.start;
                next_now.start = now.start;
            }
            _ => out.push((was, now)),
        }
        (x, y) = (from_x, from_y);
    }
    out.reverse();
    Some(out)
}
