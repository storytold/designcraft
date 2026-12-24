//! Ranked hyphenation exceptions (`~`, `~~`, `~~~`) in composition, and the paragraph limits
//! applied to exception breaks.

use super::*;

const WORD: &str = "internationalization";

/// Where the lines of `text` composed `width` points wide cut `WORD`: each hyphenated or plain
/// line end strictly inside it, as (chars into the word, hyphenated).
fn cuts(text: &str, width: f64, para: ParaAttrs, exceptions: &[&str]) -> Vec<(usize, bool)> {
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 2000.0), para);
    d.hyphenation_exceptions = exceptions.iter().map(|e| (*e).to_owned()).collect();
    let ws = text.find(WORD).unwrap_or_default();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    all_lines(&cs).iter().filter(|l| l.range.end > ws && l.range.end < ws + WORD.len()).map(|l| (l.range.end - ws, l.hyphenated)).collect()
}

/// With a rank-1 and a rank-3 point that both fit, the Paragraph Composer takes the rank-1 one,
/// whichever comes first: across measures it never takes the poorer point while the better one
/// is open, and at some measure the ranks alone decide.
#[test]
fn paragraph_composer_prefers_the_better_ranked_break() {
    let text = format!("set the {WORD} of words in a story");
    let (p, q) = (5, 7);
    let (p_best, q_best) = (["inter~na~~~tionalization"], ["inter~~~na~tionalization"]);
    let mut decided = false;
    for width in (40..=160).step_by(2).map(f64::from) {
        let a = cuts(&text, width, ParaAttrs::default(), &p_best);
        let b = cuts(&text, width, ParaAttrs::default(), &q_best);
        // At very narrow measures a line can end at both points; the poorer one winning means it
        // is used while the better one is not.
        let a_poorer = a.contains(&(q, true)) && !a.contains(&(p, true));
        let b_poorer = b.contains(&(p, true)) && !b.contains(&(q, true));
        assert!(!(a_poorer && b_poorer), "at {width} pt the poorer point won both times: {a:?} {b:?}");
        decided |= a.contains(&(p, true)) && b.contains(&(q, true));
    }
    assert!(decided, "no measure where both points fit and the rank chose between them");
}

/// A word wider than the measure whose only break is rank 3 is hyphenated there rather than
/// split by an emergency break.
#[test]
fn a_poor_ranked_break_beats_an_emergency_break() {
    let text = format!("{WORD} is a long word");
    let point = 11;
    // The word's natural widths: whole, up to the point, and after it.
    let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 600.0, 400.0), ParaAttrs { hyphenate: Some(false), ..Default::default() });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyphs = &all_lines(&cs)[0].glyphs;
    let right = |byte: usize| glyphs.iter().filter(|g| g.byte <= byte).map(|g| g.x + g.adv).fold(f64::MIN, f64::max);
    let left = glyphs.iter().map(|g| g.x).fold(f64::MAX, f64::min);
    let (head, whole) = (right(point - 1) - left, right(WORD.len() - 1) - left);
    let tail = whole - head;
    // Room for the head and its hyphen, and for the tail, but not for the whole word.
    let widths: Vec<f64> = ((head.max(tail) + 8.0).ceil() as i32..(whole - 1.0).floor() as i32).map(f64::from).collect();
    assert!(!widths.is_empty(), "head {head}, tail {tail}, whole {whole}");
    for width in widths {
        let c = cuts(&text, width, ParaAttrs::default(), &["internation~~~alization"]);
        assert_eq!(c, [(point, true)], "at {width} pt");
    }
}

/// Single-tilde exceptions at exactly the pattern points of every word compose like no
/// exceptions: pattern points and rank-1 exception points weigh the same, so a document without
/// ranked exceptions keeps its line breaks.
#[test]
fn rank_one_exceptions_at_the_pattern_points_keep_the_line_breaks() {
    let exceptions: Vec<String> = LOREM
        .split(|c: char| !c.is_alphabetic())
        .filter_map(|w| {
            let (pts, _) = hyphen::word_breaks_in(w, hyphen::Lang::English);
            (!pts.is_empty()).then(|| {
                let mut e = String::new();
                for (i, c) in w.chars().enumerate() {
                    if pts.contains(&i) {
                        e.push('~');
                    }
                    e.push(c);
                }
                e
            })
        })
        .collect();
    let mut hyphenated = false;
    for width in [90.0, 120.0, 150.0] {
        let para = ParaAttrs { align: Some(Align::LeftJustified), ..Default::default() };
        let lines = |exceptions: &[String]| {
            let (mut d, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, width, 2000.0), para.clone());
            d.hyphenation_exceptions = exceptions.to_vec();
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            all_lines(&cs).iter().map(|l| (l.range.clone(), l.hyphenated)).collect::<Vec<_>>()
        };
        let plain = lines(&[]);
        hyphenated |= plain.iter().any(|l| l.1);
        assert_eq!(lines(&exceptions), plain, "at {width} pt");
    }
    assert!(hyphenated, "the paragraph hyphenates somewhere, so the comparison means something");
}

/// An exception break closer to the word's start than Letters After First allows is not used.
#[test]
fn exception_breaks_obey_letters_after_first() {
    let text = format!("a {WORD}");
    let after_first = |n: u32| ParaAttrs { hyph_after_first: Some(n), hyph_last_word: Some(true), ..Default::default() };
    let at_two = (2, true);
    assert!(cuts(&text, 100.0, after_first(2), &["in~ternationalization"]).contains(&at_two), "the break is used when allowed");
    assert!(!cuts(&text, 100.0, after_first(3), &["in~ternationalization"]).contains(&at_two), "but not inside the limit");
}
