//! The text patcher: stories whose text changed.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::overlay::{TextEdit, patch_story};

use super::parts::{Parts, story_parts};
use super::{Failed, NotKept};

/// Character differences a multi-edit comparison works out before the whole span counts as one edit.
const MAX_DIFFERENCES: usize = 1_000;

/// A story whose text changed.
pub(super) struct TextChange<'a> {
    /// The story's `Self` in the original package.
    pub name: &'a str,
    pub old: &'a str,
    pub new: &'a str,
}

/// The ways to patch `changes` into the story parts of `original`, one for each distinct reading of
/// where the text changed, each made when it is asked for.
pub(super) fn attempts<'a>(original: &[u8], changes: &'a [TextChange<'a>]) -> Result<impl Iterator<Item = Result<Parts, Failed>> + 'a, NotKept> {
    let parts = story_parts(original, &changes.iter().map(|c| c.name).collect())?;
    let mut tried: Vec<Vec<Vec<TextEdit>>> = Vec::new();
    Ok([Align::Front, Align::Back, Align::Pieces].into_iter().filter_map(move |align| {
        let edits: Vec<Vec<TextEdit>> = changes.iter().map(|c| text_edits(c.old, c.new, align)).collect();
        if tried.contains(&edits) {
            return None;
        }
        tried.push(edits.clone());
        Some(patch(&parts, changes, &edits))
    }))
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
