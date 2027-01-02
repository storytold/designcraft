//! Paragraphs laid again because a line went to a frame on another page than its page numbers
//! were shaped for (`PageRelays`).

use super::*;

/// Words of several lengths, with a page number in place of every `every`th.
fn numbered_words(words: usize, every: usize) -> String {
    let word = |i: usize| if i.is_multiple_of(every) { story::PAGE_NUMBER.to_string() } else { format!("w{}rd", "o".repeat(1 + i * 3 % 5)) };
    (0..words).map(word).collect::<Vec<_>>().join(" ")
}

/// `text` composed in frames 90 wide, one for each page name and height, and how many paragraphs
/// that shaped.
fn compose_pages(text: &str, align: Align, pages: &[(&str, f64)]) -> (ComposedStory, usize) {
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 126.0, 136.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_paras(0..text.len(), |p| p.para.align = Some(align));
    let frame = frame_specs(&d, sid).remove(0);
    let specs: Vec<FrameSpec> = (1u64 << 40..)
        .zip(pages)
        .map(|(id, (name, height))| FrameSpec {
            id: ItemId(id),
            area: Rect::new(36.0, 36.0, 126.0, 36.0 + height),
            page_name: Some((*name).into()),
            ..frame.clone()
        })
        .collect();
    reuse::SHAPED.with(|n| n.set(0));
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    assert!(!cs.is_overset());
    (cs, reuse::SHAPED.with(|n| n.get()))
}

/// What each line shows, by frame.
fn shown(cs: &ComposedStory) -> Vec<Vec<String>> {
    let line = |l: &Line| l.glyphs.iter().filter(|g| g.visible).map(|g| g.rendered_char).collect();
    cs.frames.iter().map(|f| f.lines.iter().map(line).collect()).collect()
}

/// Stories whose first paragraph never settles: the next page's number is narrower, so a line
/// that goes on to that page comes back from it once its numbers are set for it. In the second,
/// the page names go through many others before they come round.
fn swinging() -> [(String, Align, Vec<(&'static str, f64)>); 2] {
    [
        (numbered_words(45, 3), Align::Left, vec![("viii", 52.0), ("ix", 1e5)]),
        (numbered_words(150, 1), Align::LeftJustified, vec![("viii", 38.0), ("ix", 38.0), ("x", 38.0), ("xi", 38.0), ("xii", 1e5)]),
    ]
}

/// A paragraph that never settles was laid again twice for every paragraph of the story, each
/// time with work for the whole story (#3700).
#[test]
fn a_paragraph_whose_page_numbers_swing_is_laid_again_as_often_in_a_long_story() {
    for (body, align, pages) in swinging() {
        let again = |following: usize| {
            let text = format!("{body}{}", "\nPlain.".repeat(following));
            compose_pages(&text, align, &pages).1 - (1 + following)
        };
        let alone = again(0);
        assert!(alone > 0, "{pages:?}: no line went to another page");
        for following in [100, 400] {
            assert_eq!(again(following), alone, "{pages:?}: re-lays with {following} paragraphs below");
        }
    }
}

/// What a paragraph that never settles keeps does not depend on the run or on the text below it.
#[test]
fn a_paragraph_whose_page_numbers_swing_keeps_the_same_lines() {
    for (body, align, pages) in swinging() {
        let lines = |following: usize| {
            let (cs, _) = compose_pages(&format!("{body}{}", "\nPlain.".repeat(following)), align, &pages);
            let of_body = |f: &FrameText| f.lines.iter().filter(|l| l.para == 0).map(|l| format!("{:?}", (&l.range, &l.glyphs))).collect::<Vec<_>>();
            cs.frames.iter().map(of_body).collect::<Vec<_>>()
        };
        let first = lines(1);
        assert!(first == lines(1), "{pages:?}: another run");
        for following in [2, 3, 50] {
            assert!(first == lines(following), "{pages:?}: with {following} paragraphs below");
        }
    }
}

/// Each of many paragraphs that run on to another page is laid again for it: the lines are those of
/// a story with the numbers typed in.
#[test]
fn every_paragraph_that_runs_on_shows_the_page_its_lines_are_on() {
    let body = numbered_words(40, 3);
    let names: Vec<String> = (8..200).map(|n| n.to_string()).collect();
    let pages: Vec<(&str, f64)> = names.iter().map(|n| (n.as_str(), 100.0)).collect();
    let text = vec![body.as_str(); 30].join("\n");
    let (cs, shaped) = compose_pages(&text, Align::Left, &pages);
    let crossing = (0..30).filter(|&p| cs.frames.iter().filter(|f| f.lines.iter().any(|l| l.para == p)).count() > 1).count();
    assert!(crossing > 20, "{crossing} paragraphs run on");
    assert!(shaped >= 30 + crossing, "{shaped} paragraphs shaped");
    // Type each page's number over the markers set on it.
    let mut typed = text.clone();
    let markers: Vec<(usize, &str)> = cs
        .frames
        .iter()
        .zip(&pages)
        .flat_map(|(f, (name, _))| f.lines.iter().map(move |l| (l, *name)))
        .flat_map(|(l, name)| text[l.range.clone()].match_indices(story::PAGE_NUMBER).map(move |(i, _)| (l.range.start + i, name)))
        .collect();
    assert_eq!(markers.len(), text.matches(story::PAGE_NUMBER).count());
    for (at, name) in markers.into_iter().rev() {
        typed.replace_range(at..at + story::PAGE_NUMBER.len_utf8(), name);
    }
    let (plain, shaped) = compose_pages(&typed, Align::Left, &pages);
    assert_eq!(shaped, 30, "nothing is laid again");
    assert_eq!(shown(&cs), shown(&plain));
}

/// A paragraph that never settles used up the re-lays of the whole story, and the paragraphs below
/// it showed the page they start on throughout (#3700).
#[test]
fn a_paragraph_whose_page_numbers_swing_leaves_re_lays_for_those_below_it() {
    let body = numbered_words(40, 3);
    let (first, align, mut pages) = swinging()[0].clone();
    pages[1].1 = 400.0;
    pages.push(("100", 1e5));
    let text = format!("{first}\n{body}\n{body}\n{body}");
    let (cs, _) = compose_pages(&text, align, &pages);
    let markers = |f: usize| {
        let glyphs = cs.frames[f].lines.iter().filter(|l| l.para > 0).flat_map(|l| &l.glyphs);
        glyphs.filter(|g| g.visible && text[g.byte..].starts_with(story::PAGE_NUMBER)).map(|g| g.rendered_char).collect::<String>()
    };
    let (second, third) = (markers(1), markers(2));
    assert!(!second.is_empty() && second.replace("ix", "").is_empty(), "{second}");
    assert!(!third.is_empty() && third.replace("100", "").is_empty(), "{third}");
}
