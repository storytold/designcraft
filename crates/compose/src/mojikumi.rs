//! Mojikumi boundary widths. The same values feed line selection and placement.
use crate::shape::Glyph;
use designcraft_doc::{
    Styles,
    mojikumi::{self as rules, Aki, Rules},
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    pub active: bool,
    /// Shaped body width before tracking and manual character spacing.
    pub body: f64,
    pub blank_before: f64,
    pub blank_after: f64,
    /// Desired internal gap attached to this glyph's advance.
    pub gap: f64,
    pub stretch: f64,
    pub shrink: f64,
    pub priority: u8,
    pub discrete: bool,
    /// Width changes when this glyph starts / ends a line.
    pub start: f64,
    pub end: f64,
    pub end_aki: Aki,
    pub start_aki: Aki,
    pub at_start: bool,
    pub explicit_before: bool,
    pub explicit_after: bool,
    /// Grid tracking ([`grid_track`]): what the glyph's em grows by.
    pub grid_aki: f64,
    /// Grid tracking: how far a mark moved back to stay on its base. Taken back when a line break
    /// parts the two and the mark is at the start of a line ([`edges`]).
    pub to_base: f64,
}

fn eligible(g: &Glyph) -> bool {
    g.adv > 0.0
        && !g.locked_advance
        && !g.ch.is_control()
        && (!g.ch.is_whitespace() || g.ch == '\u{3000}')
        && !matches!(g.ch, '\u{e000}'..='\u{e1ff}')
}
fn em(g: &Glyph) -> f64 {
    // A tate-chu-yoko group's em: its glyphs may be narrowed to fit it.
    if let Some([_, _, em]) = g.tcy {
        return em + g.moji.grid_aki;
    }
    // Actual scaled em, including vertical and composite-font scaling, grown by grid tracking.
    g.face.units_per_em() * if g.upright { g.sy } else { g.sx } + g.moji.grid_aki
}

/// The shaped clusters of `glyphs`, as index ranges: boundaries belong to clusters, not to
/// individual glyphs. A tate-chu-yoko group is one cluster ([`crate::shape::collapse_tcy`] sets a
/// run of marked glyphs as one group).
fn clusters(glyphs: &[Glyph]) -> Vec<(usize, usize)> {
    let mut clusters = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let byte = glyphs[start].byte;
        let tcy = glyphs[start].tcy.is_some();
        let mut end = start + 1;
        while end < glyphs.len() && (glyphs[end].byte == byte || (tcy && glyphs[end].tcy.is_some())) {
            end += 1;
        }
        clusters.push((start, end));
        start = end;
    }
    clusters
}

/// A glyph shaped without a width: a mark on its base. Its advance says nothing of that, since it
/// carries the tracking after its cluster and, with that, the letter spacing.
fn is_mark(g: &Glyph) -> bool {
    g.moji.body == 0.0
}

/// A glyph's own width in its advance: without the tracking after it, the paragraph's desired
/// letter spacing `letter_space` (a share of the space width, as [`crate::apply_desired_spacing`]
/// adds it) and the mojikumi aki [`apply`] put after it, which are room between characters and no
/// part of the one grid tracking grows.
fn own_width(g: &Glyph, letter_space: f64) -> f64 {
    if is_mark(g) {
        return 0.0;
    }
    let spacing = if g.is_space() { 0.0 } else { letter_space * g.space };
    (g.adv - g.track - spacing - g.moji.gap).max(0.0)
}

/// A character grid tracking grows: one set full-width. InDesign (observed black-box) grows kana,
/// ideographs, full-width forms and the symbols a Japanese face sets full-width (※ … ① ★ ○ → Ⅱ),
/// and leaves Latin letters, half-width kana and the dash U+2014. The symbols here are the ones
/// mojikumi sets as ideographs, the leaders and the arrows.
fn grid_tracked(c: char) -> bool {
    crate::upright_in_vertical(c) || rules::class(c) == IDEOGRAPH || matches!(c, '…' | '‥' | '\u{2190}'..='\u{2193}')
}

/// Grid tracking in a frame grid (InDesign, observed black-box): each full-width CJK character's
/// em grows by the grid's character aki `aki`, and its advance by the same share of it (a
/// half-width bracket by half), with the glyph centred in the room. A tate-chu-yoko group is one
/// character: its em grows once and its glyphs stay about one centre. Run after the desired
/// spacing `letter_space` is in the advances and before [`apply`], so the mojikumi aki is measured
/// in the grown em too (a 3 pt kana–Latin aki at 12 pt becomes 3.5 with a 2 pt aki);
/// [`grid_edges`] after it.
pub fn grid_track(glyphs: &mut [Glyph], aki: f64, letter_space: f64) {
    if !aki.is_finite() || aki == 0.0 {
        return;
    }
    for (start, end) in clusters(glyphs) {
        let cluster = &mut glyphs[start..end];
        if let Some([_, _, unit]) = cluster[0].tcy {
            if !(unit > 0.0 && unit.is_finite() && cluster.iter().any(eligible)) {
                continue;
            }
            // The group takes the room once, each glyph its advance's share of it (they share the
            // em equally, and letter spacing can leave them unequal), and every glyph ends up
            // moved by the same half of it: they turn about one centre, which stays in the middle
            // of the cell.
            // A negative aki may close cells up, never turn an advance backwards: not the em's,
            // and not what spacing has left of the group's advance, nor of any glyph's in it.
            let advance: f64 = cluster.iter().map(|g| g.adv).sum();
            let aki = aki.max(-0.9 * unit.min(advance.max(0.0)));
            let weight: f64 = cluster.iter().map(|g| g.adv.max(0.0)).sum();
            let n = cluster.len() as f64;
            let mut before = 0.0;
            for g in cluster.iter_mut() {
                let share = if weight > 0.0 { aki * g.adv.max(0.0) / weight } else { aki / n };
                g.moji.grid_aki = aki;
                g.adv += share;
                g.dx += aki / 2.0 - before;
                before += share;
            }
            cluster[0].moji.body += aki;
            continue;
        }
        for i in 0..cluster.len() {
            let g = &mut cluster[i];
            let unit = em(g);
            if !(eligible(g) && !is_mark(g) && grid_tracked(g.ch) && unit > 0.0 && unit.is_finite()) {
                continue;
            }
            // A negative aki may close cells up, never turn an advance backwards: not the em's,
            // and not what tracking has left of the advance: the character's with its marks' (the
            // last of them carries the tracking), and its own, which is what grows. The em grows
            // by what the width does.
            let own = own_width(g, letter_space);
            let advance = g.adv.min(g.adv + cluster[i + 1..].iter().take_while(|m| is_mark(m)).map(|m| m.adv).sum::<f64>());
            let g = &mut cluster[i];
            let least = -0.9 * unit.min(if own > 0.0 { advance.max(0.0) * unit / own } else { 0.0 });
            let aki = aki.max(least);
            let extra = aki * own / unit;
            if !extra.is_finite() {
                continue;
            }
            g.moji.grid_aki = aki;
            g.adv += extra;
            g.dx += extra / 2.0;
            g.moji.body += extra;
            // The marks on it stay on it, and are measured in its em where they carry the
            // cluster's boundary ([`apply`] puts the trailing gap on the cluster's last glyph).
            for mark in cluster[i + 1..].iter_mut().take_while(|m| is_mark(m)) {
                mark.dx -= extra / 2.0;
                mark.moji.to_base = extra / 2.0;
                mark.moji.grid_aki = aki;
            }
        }
    }
}

/// After [`apply`]: a grid-tracked character starting or ending a line gives back, on that side,
/// half of what grid tracking added to its width as mojikumi set it (a bracket set half-width
/// gives back half as much), so the line's first and last glyphs sit on its edges (on the first
/// and last cell when the text is at the grid's size), as InDesign sets them.
///
/// The halves are a cluster's: the start is on its first glyph and the end on its last, where
/// [`edges`] reads them. A mark after its base has the end as well as the base, since the breaker
/// fits a line glyph by glyph and either may be the one it measures the line's end with.
pub fn grid_edges(glyphs: &mut [Glyph], letter_space: f64) {
    for (start, end) in clusters(glyphs) {
        if glyphs[start].tcy.is_some() {
            let own = glyphs[start].moji.grid_aki;
            glyphs[start].moji.start -= own / 2.0;
            glyphs[end - 1].moji.end -= own / 2.0;
            continue;
        }
        // What grid tracking added to glyph `i`'s width; a mark has its base's em and no width
        // of its own.
        let own = |i: usize| {
            let g = &glyphs[i];
            let unit = em(g);
            let own = own_width(g, letter_space) * g.moji.grid_aki / unit;
            (g.moji.grid_aki != 0.0 && unit > 0.0 && !is_mark(g) && own.is_finite()).then_some(own)
        };
        // The cluster's first grown glyph has the half that falls before a line, its last the
        // half after one.
        let first = (start..end).find_map(own);
        let last = (start..end).rev().find_map(|i| own(i).map(|o| (i, o)));
        if let Some(first) = first {
            glyphs[start].moji.start -= first / 2.0;
        }
        if let Some((i, last)) = last {
            glyphs[i..end].iter_mut().for_each(|g| g.moji.end -= last / 2.0);
        }
    }
}
/// The character class a glyph is spaced as. A tate-chu-yoko group is one ideograph, whatever
/// it holds (InDesign, observed: no aki between an ideograph and the digits of a group, and the
/// aki an ideograph takes before roman text after one).
fn spaced_as(g: &Glyph) -> i16 {
    if g.tcy.is_some() { IDEOGRAPH } else { rules::class(g.rendered_char) }
}
/// The class of an ideograph ([`rules::class`]).
const IDEOGRAPH: i16 = 12;

pub fn apply(glyphs: &mut [Glyph], styles: &Styles, name: &str) {
    let Ok(Some(table)) = Rules::resolve(styles, name) else { return };
    // In particular the advance carrying a following gap must come after all attached marks.
    let clusters = clusters(glyphs);
    for &(start, end) in &clusters {
        let cluster = &mut glyphs[start..end];
        if !cluster.iter().any(eligible) {
            continue;
        }
        let class = spaced_as(&cluster[0]);
        let unit = em(&cluster[0]);
        let body: f64 = cluster.iter().map(|g| g.moji.body).sum();
        for g in cluster.iter_mut() {
            g.moji.active = true;
        }
        // Tracking must not make a proportional or half-width glyph appear to
        // contain a removable half-em body. Shaping features already affect body.
        if body >= unit * 0.8 {
            let before = if cluster[0].moji.explicit_before { 0.0 } else { rules::leading(class) * unit };
            let after = if cluster[0].moji.explicit_after { 0.0 } else { rules::trailing(class) * unit };
            let trim = before + after;
            if let Some(owner) = cluster.iter().position(|g| g.adv >= trim) {
                cluster[0].moji.blank_before = before / unit.max(1e-9);
                cluster[end - start - 1].moji.blank_after = after / unit.max(1e-9);
                cluster[owner].adv -= trim;
                for (i, g) in cluster.iter_mut().enumerate() {
                    g.dx += if i > owner { trim - before } else { -before };
                }
            }
        }
        let head = &mut cluster[0];
        head.moji.start_aki = table.pair_with_bodies(if start == 0 { 23 } else { 22 }, class, 0.0, head.moji.blank_before);
        head.moji.start = if head.moji.explicit_before { 0.0 } else { head.moji.start_aki.desired * unit };
    }
    for (index, &(start, end)) in clusters.iter().enumerate() {
        if !glyphs[start].moji.active {
            continue;
        }
        let class = spaced_as(&glyphs[start]);
        let unit = em(&glyphs[start]);
        let mut gap = Aki::default();
        if let Some(&(next, _)) = clusters.get(index + 1)
            && glyphs[next].moji.active
            && !glyphs[end - 1].moji.explicit_after
            && !glyphs[next].moji.explicit_before
        {
            gap = table.pair_with_bodies(class, spaced_as(&glyphs[next]), glyphs[end - 1].moji.blank_after, glyphs[next].moji.blank_before);
        }
        let width: f64 = glyphs[start..end].iter().map(|g| g.adv).sum();
        let g = &mut glyphs[end - 1];
        g.moji.end_aki = table.pair_with_bodies(class, 22, g.moji.blank_after, 0.0);
        let desired = (gap.desired * unit).max(-width);
        g.moji.gap = desired;
        g.moji.stretch = (gap.max * unit - desired).max(0.0);
        g.moji.shrink = (desired - gap.min * unit).max(0.0).min(width + desired);
        g.moji.priority = gap.priority;
        g.moji.discrete = gap.discrete;
        g.moji.end = if g.moji.explicit_after { 0.0 } else { g.moji.end_aki.desired * unit } - desired;
        g.adv += desired;
    }
}

pub fn edges(line: &mut [Glyph]) {
    if let Some(g) = line.first_mut() {
        g.moji.at_start = true;
        g.adv += g.moji.start;
        g.dx += g.moji.start;
    }
    // The marks a line break parted from their base start the line where they do without grid
    // tracking.
    for g in line.iter_mut().take_while(|g| is_mark(g)) {
        g.dx += g.moji.to_base;
    }
    if let Some(g) = line.iter_mut().rev().find(|g| !crate::breaker::is_forced(g.ch)) {
        g.adv += g.moji.end;
        // A line-end gap is not the internal gap that happened to follow it.
        let unit = em(g);
        let aki = g.moji.end_aki;
        g.moji.stretch = if g.moji.explicit_after { 0.0 } else { (aki.max - aki.desired).max(0.0) * unit };
        g.moji.shrink = if g.moji.explicit_after { 0.0 } else { (aki.desired - aki.min).max(0.0) * unit };
        g.moji.priority = aki.priority;
        g.moji.discrete = aki.discrete;
    }
}

/// Consume spacing in priority order; discrete rules use an entire endpoint.
/// Returns the residual for ordinary word/letter/glyph justification.
pub fn distribute(line: &mut [Glyph], extra: f64, add: &mut [f64]) -> f64 {
    let mut rem = extra.abs();
    let sign = extra.signum();
    let properties = |g: &Glyph, before: bool| {
        if before {
            let a = g.moji.start_aki;
            let cap = if !g.moji.at_start || g.moji.explicit_before {
                0.0
            } else if sign < 0.0 {
                (a.desired - a.min).max(0.0) * em(g)
            } else {
                (a.max - a.desired).max(0.0) * em(g)
            };
            (a.priority, a.discrete, cap)
        } else {
            (g.moji.priority, g.moji.discrete, if sign < 0.0 { g.moji.shrink } else { g.moji.stretch })
        }
    };
    for priority in 0..=10 {
        if rem <= 1e-9 {
            break;
        }
        // Leading and following continuous gaps participate in one pool.
        // Equal priorities must not depend on whether a gap precedes a glyph.
        let total: f64 = line
            .iter()
            .flat_map(|g| [true, false].map(|before| properties(g, before)))
            .filter(|&(p, discrete, _)| p == priority && !discrete)
            .map(|(_, _, cap)| cap)
            .sum();
        if total > 0.0 {
            let take = rem.min(total);
            for (g, a) in line.iter_mut().zip(add.iter_mut()) {
                for before in [true, false] {
                    let (p, discrete, cap) = properties(g, before);
                    if p == priority && !discrete {
                        let amount = sign * take * cap / total;
                        *a += amount;
                        if before {
                            g.dx += amount;
                        }
                    }
                }
            }
            rem -= take;
        }
        // Never interpolate a non-floating rule. Compression may have to use
        // its entire endpoint even when that leaves a little unused line width;
        // refusing it would contradict the capacity accepted by the breaker.
        for (g, a) in line.iter_mut().zip(add.iter_mut()) {
            for before in [true, false] {
                let (p, discrete, cap) = properties(g, before);
                if rem > 1e-9 && p == priority && discrete && cap > 0.0 && (sign < 0.0 || cap <= rem + 1e-9) {
                    *a += sign * cap;
                    if before {
                        g.dx += sign * cap;
                    }
                    rem -= cap;
                }
            }
        }
    }
    sign * rem
}

/// Replace the final internal gap's elasticity by its line-end elasticity.
pub fn end_elastic(g: &Glyph, justify: bool, shrink: bool) -> [f64; 2] {
    let unit = em(g);
    let a = g.moji.end_aki;
    [
        if justify { (if g.moji.explicit_after { 0.0 } else { (a.max - a.desired).max(0.0) * unit }) - g.moji.stretch } else { 0.0 },
        if shrink { (if g.moji.explicit_after { 0.0 } else { (a.desired - a.min).max(0.0) * unit }) - g.moji.shrink } else { 0.0 },
    ]
}

pub fn start_elastic(g: &Glyph, justify: bool, shrink: bool) -> [f64; 2] {
    let a = g.moji.start_aki;
    if g.moji.explicit_before {
        return [0.0; 2];
    }
    [if justify { (a.max - a.desired).max(0.0) * em(g) } else { 0.0 }, if shrink { (a.desired - a.min).max(0.0) * em(g) } else { 0.0 }]
}
