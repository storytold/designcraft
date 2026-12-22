//! Installed fallback faces, read when the interface first paints text that needs them.
//!
//! The interface draws scripts its own fonts and the craft-fonts lack (Hangul, Traditional
//! Chinese, Indic, Southeast Asian, Hebrew, Armenian, Ethiopic…) with installed faces
//! (`theme::SYSTEM_UI_FONTS`). Those files are large (Apple SD Gothic Neo alone is 53 MB) and most
//! sessions never draw a character from most of them, so only the interface language's own CJK
//! face is read when the fonts are installed. [`Watch`], an egui plugin, looks at the text each
//! pass painted: when a character is in the script of a face that hasn't been read, and the fonts
//! installed so far can't draw it (or draw it only with a face that comes later in the fallback
//! order), the face is read, the fonts are installed again and egui redoes the pass before
//! anything is shown. The first frame that shows the text already has its glyphs, unless egui has
//! no pass left to redo in that frame (a frame that already used the passes it allows): then the
//! next frame, which is requested, shows them.
//!
//! A character in no fallback's script that nothing can draw (an arrow or a math sign only an
//! installed face has) is looked up in the faces not read yet, whose character maps are read once
//! without loading the families, and the face that has it is read: so nothing that drew before
//! draws as a box now, and a character no face has (a newer emoji) reads nothing.
//!
//! A character left undrawn while an installed file can't be read isn't settled for good: the
//! files are tried again [`RETRY_AFTER`] seconds later, on the next pass that paints it.

use std::collections::{HashMap, HashSet};

use egui::epaint::{ClippedShape, Shape};
use egui::{FontDefinitions, FontFamily, FontId};

/// What [`plan`] needs to know of a fallback face.
pub(crate) trait Candidate {
    /// Whether `c` is in the script the face is the fallback for.
    fn in_script(&self, c: char) -> bool;
    fn is_read(&self) -> bool;
    /// Whether the face, once read, draws `c`.
    fn covers(&self, c: char) -> bool;
    /// Read the face. Returns whether it added a face to the fonts: false when there is nothing to
    /// read, or when the face's family is already there for another script (`is_read` is true
    /// then, all the same).
    fn read(&self) -> bool;
    /// Whether the face, read or not, draws `c`. A face not read yet is looked up in its character
    /// map, read once without keeping the file.
    fn might_cover(&self, c: char) -> bool;
    /// Whether an installed file of the face couldn't be read, so what it draws isn't known.
    fn unresolved(&self) -> bool;
}

/// How long, in seconds of egui's time, before a font file that couldn't be read is tried again.
const RETRY_AFTER: f64 = 10.0;

/// How the fonts a pass was laid out with draw a character.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    /// A face ahead of the fallbacks draws it, or egui draws nothing for it.
    early: bool,
    /// Some face draws it.
    any: bool,
}

/// Read the fallbacks (in fallback order) the painted character `c` needs, given how the fonts
/// the pass was laid out with draw it, so that the same face draws `c` as when every fallback was
/// read at start-up. Returns whether a face was read.
///
/// - Nothing is read when a face ahead of the fallbacks draws `c`.
/// - Otherwise the first fallback that has `c` draws it: one already read, or one whose script has
///   `c`, which is read (in order, until one has `c`).
/// - A character in no fallback's script (a symbol only an installed face has) is drawn by the
///   first fallback whose character map has it, so the fallbacks not read yet that come before the
///   one already read are looked up in their character maps: the one that has it is read (in
///   order, until one that is read draws it). Nothing is read when none has it (a newer emoji).
fn plan(c: char, drawn: Drawn, fallbacks: &[&dyn Candidate]) -> bool {
    if drawn.early {
        return false;
    }
    let scripted = fallbacks.iter().any(|f| f.in_script(c));
    let mut read_any = false;
    // (a character map looked at may not be that of the face that is read: go on to the next face
    // when the one read doesn't draw `c`)
    for f in fallbacks {
        if f.is_read() {
            if f.covers(c) {
                return read_any;
            }
        } else if f.in_script(c) || (!scripted && f.might_cover(c)) {
            read_any |= f.read();
            if f.covers(c) {
                return read_any;
            }
        }
    }
    read_any
}

/// Whether `c`, after [`plan`], is left undrawn while a fallback can't be read: a later try may
/// draw it.
fn unresolved(c: char, drawn: Drawn, fallbacks: &[&dyn Candidate]) -> bool {
    !drawn.any && fallbacks.iter().any(|f| f.unresolved()) && !fallbacks.iter().any(|f| f.covers(c))
}

/// How `fonts` draws `c` in `family`, `has_glyph` being egui's answer. `late` names the faces that
/// come after the fallbacks' place in a family (the fallbacks themselves, and faces added after
/// them). egui's `has_glyph` answers no for the characters of the face that supplies its
/// replacement glyph (the ◻ of Noto Emoji, or the `?` of the first face in a family without one),
/// so the faces' character maps are asked too.
fn classify(fonts: &FontDefinitions, family: &FontFamily, c: char, has_glyph: bool, late: &[&str]) -> Drawn {
    let Some(stack) = fonts.families.get(family) else { return Drawn { early: true, any: true } };
    let maps = |late_faces: bool| {
        stack
            .iter()
            .filter(|name| late.contains(&name.as_str()) == late_faces)
            .filter_map(|name| fonts.font_data.get(name))
            .any(|data| designcraft_fonts::maps_char(&data.font, data.index, c))
    };
    let (early, later) = (maps(false), maps(true));
    Drawn { early: early || (has_glyph && !later), any: has_glyph || early || later }
}

/// Characters that never need a fallback: ASCII, Latin-1 and Latin Extended-A (which every
/// interface font has), controls, and the thin and narrow no-break spaces (egui draws them as a
/// space of its own width). Other spaces (an ideographic space) are not: egui draws a box for one
/// that no face maps.
fn plain(c: char) -> bool {
    u32::from(c) < 0x180 || c.is_control() || matches!(c, '\u{2009}' | '\u{202f}')
}

/// The characters looked at so far, per font family (families differ in their faces): nothing more
/// to read for them. A bit per character of the Basic Multilingual Plane, a set for the others.
#[derive(Default)]
struct Settled(HashMap<FontFamily, (Vec<u64>, HashSet<char>)>);

impl Settled {
    fn insert(&mut self, family: FontFamily, c: char) {
        let (bits, rest) = self.0.entry(family).or_insert_with(|| (vec![0; 1024], HashSet::new()));
        let cp = u32::from(c);
        match bits.get_mut((cp / 64) as usize) {
            Some(word) => *word |= 1 << (cp % 64),
            None => {
                rest.insert(c);
            }
        }
    }

    #[cfg(test)]
    fn contains(&self, family: &FontFamily, c: char) -> bool {
        self.0.get(family).is_some_and(|entry| settled_in(entry, c))
    }
}

fn settled_in((bits, rest): &(Vec<u64>, HashSet<char>), c: char) -> bool {
    let cp = u32::from(c);
    match bits.get((cp / 64) as usize) {
        Some(word) => word & (1 << (cp % 64)) != 0,
        None => rest.contains(&c),
    }
}

/// The characters (with the font family drawing them) in `shapes` that are not `settled`, each
/// once. Bounded: a pass with more new characters leaves the rest to the next pass, and the
/// second value says so.
fn new_characters(shapes: &[ClippedShape], settled: &Settled) -> (Vec<(char, FontFamily)>, bool) {
    const MAX: usize = 4096;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut stack: Vec<&Shape> = shapes.iter().map(|s| &s.shape).collect();
    while let Some(shape) = stack.pop() {
        match shape {
            Shape::Vec(v) => stack.extend(v.iter()),
            Shape::Text(t) => {
                let job = &t.galley.job;
                if job.text.is_ascii() {
                    continue;
                }
                for section in &job.sections {
                    let Some(text) = job.text.get(section.byte_range.start.0..section.byte_range.end.0) else { continue };
                    let family = &section.format.font_id.family;
                    let done = settled.0.get(family);
                    for c in text.chars().filter(|c| !plain(*c) && !done.is_some_and(|d| settled_in(d, *c))) {
                        if out.len() >= MAX {
                            return (out, true);
                        }
                        if seen.insert((c, family.clone())) {
                            out.push((c, family.clone()));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (out, false)
}

/// The egui plugin that reads the installed fallbacks painted text needs (see the module docs).
/// `theme::install_fonts` adds it and keeps its interface language current.
pub(crate) struct Watch {
    /// The interface language the fonts were installed for (it orders the CJK faces).
    pub(crate) lang: String,
    /// The faces read when painted text needs them, in fallback order, for the language named.
    fallbacks: (String, Vec<crate::theme::LazyFallback>),
    settled: Settled,
    /// When (egui's time) to look at every character again, after a file couldn't be read.
    retry_at: Option<f64>,
    /// When the last read started, to log how long the redone pass took.
    #[cfg(not(target_arch = "wasm32"))]
    started: Option<std::time::Instant>,
}

impl Watch {
    pub(crate) fn new(lang: &str) -> Self {
        Self {
            lang: lang.to_owned(),
            fallbacks: (lang.to_owned(), crate::theme::lazy_fallbacks(lang)),
            settled: Settled::default(),
            retry_at: None,
            #[cfg(not(target_arch = "wasm32"))]
            started: None,
        }
    }

    /// Forget what was looked at, and which files couldn't be read.
    fn start_over(&mut self) {
        self.fallbacks = (self.lang.clone(), crate::theme::lazy_fallbacks(&self.lang));
        self.settled = Settled::default();
        self.retry_at = None;
    }
}

/// Whether a face read so far (another egui context may have read it) isn't in the fonts this
/// context's pass was laid out with.
fn not_installed(ctx: &egui::Context, fallbacks: &[crate::theme::LazyFallback]) -> bool {
    let names: Vec<String> = fallbacks.iter().filter_map(crate::theme::LazyFallback::font_name).collect();
    ctx.fonts_mut(|f| names.iter().any(|name| !f.definitions().font_data.contains_key(name)))
}

impl egui::Plugin for Watch {
    fn debug_name(&self) -> &'static str {
        "designcraft fallback fonts"
    }

    /// A pass a `Grid` or an area's sizing already had redone can still be redone once more for a
    /// face read in it, so its text doesn't show boxes for a frame.
    fn setup(&mut self, ctx: &egui::Context) {
        if let Some(three) = std::num::NonZeroUsize::new(3) {
            ctx.options_mut(|o| o.max_passes = o.max_passes.max(three));
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(started) = self.started.take() {
            log::info!("fonts: the pass redone with the new fallback face took {:.1} ms in all", started.elapsed().as_secs_f64() * 1e3);
        }
        // Until the installed fonts are cataloged nothing can be read: look again once they are
        // (the app installs the fonts again then, and keeps painting).
        if !crate::theme::system_fonts_ready() {
            return;
        }
        let now = ctx.input(|i| i.time);
        // another interface language has other faces, in another order
        if self.fallbacks.0 != self.lang || self.retry_at.is_some_and(|at| now >= at) {
            self.start_over();
        }
        let fallbacks = &self.fallbacks.1;
        if fallbacks.iter().all(|f| f.is_read()) && !not_installed(ctx, fallbacks) {
            return;
        }
        let (chars, more) = new_characters(&output.shapes, &self.settled);
        // A face another egui context read still needs installing here, for text this context
        // already looked at (its characters are settled, so none are new).
        if chars.is_empty() && !not_installed(ctx, fallbacks) {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let started = std::time::Instant::now();
        let candidates: Vec<&dyn Candidate> = fallbacks.iter().map(|f| f as &dyn Candidate).collect();
        let mut read = false;
        let late: Vec<String> = fallbacks.iter().filter_map(crate::theme::LazyFallback::font_name).collect();
        let late: Vec<&str> = late.iter().map(String::as_str).collect();
        for (c, family) in chars {
            // the fonts this pass was laid out with (new ones apply from the next pass)
            let drawn = ctx.fonts_mut(|f| {
                if !f.definitions().families.contains_key(&family) {
                    return Drawn { early: true, any: true }; // (painted text always has a family)
                }
                let has_glyph = f.has_glyph(&FontId::new(12.0, family.clone()), c);
                classify(f.definitions(), &family, c, has_glyph, &late)
            });
            read |= plan(c, drawn, &candidates);
            if unresolved(c, drawn, &candidates) {
                self.retry_at.get_or_insert(now + RETRY_AFTER);
            }
            // (settled even when unresolved: `start_over` looks again, not every pass)
            self.settled.insert(family, c);
        }
        let install = read || not_installed(ctx, fallbacks);
        if !install && !more {
            return;
        }
        if install {
            crate::theme::set_fonts(ctx, &self.lang);
            #[cfg(not(target_arch = "wasm32"))]
            {
                let names: Vec<&str> = fallbacks.iter().filter(|f| f.is_read()).map(|f| f.script()).collect();
                log::info!("fonts: read installed fallback faces for {names:?} in {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
                self.started = Some(started);
            }
        }
        // Redo the pass, with the new face or for the characters left over, before anything is
        // shown. egui allows a limited number of passes per frame, and takes that number before the
        // frame's first pass (the frame that adds this plugin still has the old one): when the pass
        // can't be redone, the next frame shows the glyphs, so always ask for one.
        if output.platform_output.num_completed_passes < ctx.options(|o| o.max_passes.get()) {
            output.platform_output.request_discard_reasons.push(egui::RepaintCause::new_reason("installed fallback faces for the text painted"));
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::ops::RangeInclusive;

    /// A fallback for [`plan`]: its script, what it covers, whether it is installed, and how often
    /// it was read.
    struct Fake {
        script: RangeInclusive<char>,
        covers: &'static str,
        installed: bool,
        unreadable: bool,
        read: Cell<bool>,
        reads: Cell<u32>,
    }

    impl Fake {
        fn new(script: RangeInclusive<char>, covers: &'static str) -> Self {
            Self { script, covers, installed: true, unreadable: false, read: Cell::new(false), reads: Cell::new(0) }
        }
        fn read_already(self) -> Self {
            self.read.set(true);
            self
        }
    }

    impl Candidate for Fake {
        fn in_script(&self, c: char) -> bool {
            self.script.contains(&c)
        }
        fn is_read(&self) -> bool {
            self.read.get()
        }
        fn covers(&self, c: char) -> bool {
            self.read.get() && self.covers.contains(c)
        }
        fn read(&self) -> bool {
            if !self.installed {
                return false;
            }
            if !self.read.get() {
                self.reads.set(self.reads.get() + 1);
            }
            self.read.set(true);
            true
        }
        fn might_cover(&self, c: char) -> bool {
            self.installed && self.covers.contains(c)
        }
        fn unresolved(&self) -> bool {
            self.unreadable
        }
    }

    const HANGUL: RangeInclusive<char> = '\u{ac00}'..='\u{d7a3}';
    const HAN: RangeInclusive<char> = '\u{4e00}'..='\u{9fff}';
    const TAMIL: RangeInclusive<char> = '\u{b80}'..='\u{bff}';
    const DEVANAGARI: RangeInclusive<char> = '\u{900}'..='\u{97f}';

    /// Drawn by a face ahead of the fallbacks; by a fallback (or a face after them) only; by none.
    const EARLY: Drawn = Drawn { early: true, any: true };
    const LATE: Drawn = Drawn { early: false, any: true };
    const NONE: Drawn = Drawn { early: false, any: false };

    #[test]
    fn text_the_fonts_draw_reads_nothing() {
        let korean = Fake::new(HANGUL, "한국");
        assert!(!plan('Ж', EARLY, &[&korean]));
        // Hangul the craft-fonts' Chinese face already draws, ahead of the Korean fallback
        assert!(!plan('한', EARLY, &[&korean]));
        assert_eq!(korean.reads.get(), 0);
    }

    #[test]
    fn text_nothing_draws_reads_its_scripts_face() {
        let hant = Fake::new(HAN, "中文");
        let korean = Fake::new(HANGUL, "한국");
        assert!(plan('한', NONE, &[&hant, &korean]));
        assert_eq!((hant.reads.get(), korean.reads.get()), (0, 1), "only the Korean face");
        assert!(!plan('국', NONE, &[&hant, &korean]), "the face read draws the rest of its script");
    }

    /// One face for several scripts (Nirmala UI): read for Tamil, it draws Devanagari too, so the
    /// Devanagari face isn't read.
    #[test]
    fn a_face_read_for_one_script_serves_the_next() {
        let tamil = Fake::new(TAMIL, "தக");
        let devanagari = Fake::new(DEVANAGARI, "क");
        assert!(plan('த', NONE, &[&tamil, &devanagari]));
        let tamil = Fake { covers: "தகक", ..tamil };
        assert!(!plan('क', LATE, &[&tamil, &devanagari]));
        assert_eq!(devanagari.reads.get(), 0);
    }

    #[test]
    fn faces_for_a_script_are_read_in_order_until_one_covers_the_character() {
        let sparse = Fake::new(HAN, "中");
        let full = Fake::new(HAN, "中文");
        let after = Fake::new(HAN, "中文");
        assert!(plan('文', NONE, &[&sparse, &full, &after]));
        assert_eq!((sparse.reads.get(), full.reads.get(), after.reads.get()), (1, 1, 0));
    }

    /// The fallback order decides which face draws a character: when only a face that comes later
    /// draws it, the earlier one is read so it draws it, as it did when every face was read at
    /// start-up.
    #[test]
    fn an_earlier_face_is_read_when_a_later_one_draws_its_script() {
        let hant = Fake::new(HAN, "中文");
        let korean = Fake::new(HANGUL, "한국中").read_already();
        assert!(plan('中', LATE, &[&hant, &korean]));
        assert_eq!(hant.reads.get(), 1);
        let hant = Fake::new(HAN, "中文").read_already();
        let korean = Fake::new(HANGUL, "한국中");
        assert!(!plan('中', LATE, &[&hant, &korean]));
        assert_eq!(korean.reads.get(), 0);
    }

    /// A character in no fallback's script that nothing draws reads the face whose character map
    /// has it (a symbol only an installed face has), and nothing when no face has it (a newer
    /// emoji, Ethiopic, a math sign nobody has).
    #[test]
    fn a_character_in_no_script_reads_only_the_face_that_has_it() {
        let hant = Fake::new(HAN, "中");
        let korean = Fake::new(HANGUL, "한⇢");
        let tamil = Fake::new(TAMIL, "த");
        assert!(plan('⇢', NONE, &[&hant, &korean, &tamil]));
        assert_eq!((hant.reads.get(), korean.reads.get(), tamil.reads.get()), (0, 1, 0), "only the face that has it");
        for c in ['\u{1fae0}', '\u{1200}', '\u{2a00}', '\u{f8ff}'] {
            assert!(!plan(c, NONE, &[&hant, &korean, &tamil]), "{c:?}: no face has it");
        }
        assert_eq!((hant.reads.get(), korean.reads.get(), tamil.reads.get()), (0, 1, 0));
    }

    /// A symbol in no script that a face read for another script draws is still drawn by the
    /// earlier fallback that has it, as when every face was read at start-up (the Korean face comes
    /// before the Tamil one, however the scripts appeared).
    #[test]
    fn an_earlier_unread_face_with_the_symbol_draws_it_before_a_face_read() {
        let korean = Fake::new(HANGUL, "한⇢");
        let tamil = Fake::new(TAMIL, "த⇢").read_already();
        assert!(plan('⇢', LATE, &[&korean, &tamil]));
        assert_eq!(korean.reads.get(), 1);
        // no earlier face has it: the face read draws it, nothing is read
        let korean = Fake::new(HANGUL, "한");
        assert!(!plan('⇢', LATE, &[&korean, &tamil]));
        assert_eq!(korean.reads.get(), 0);
        // an earlier face that isn't installed doesn't keep the face read from drawing it
        let mut missing = Fake::new(HANGUL, "한⇢");
        missing.installed = false;
        assert!(!plan('⇢', LATE, &[&missing, &tamil]));
    }

    #[test]
    fn a_face_that_is_not_installed_is_skipped() {
        let mut missing = Fake::new(HANGUL, "한");
        missing.installed = false;
        let other = Fake::new(HAN, "中");
        assert!(!plan('한', NONE, &[&missing]));
        assert!(plan('中', NONE, &[&missing, &other]));
        assert_eq!(other.reads.get(), 1);
    }

    /// Characters are settled per font family: one drawn in a family whose faces have it may still
    /// need a fallback in another (a ★ Noto Emoji draws in the proportional family, but not in a
    /// named family without Noto Emoji).
    #[test]
    fn characters_are_settled_per_family() {
        let semibold = FontFamily::Name("semibold".into());
        let mut settled = Settled::default();
        settled.insert(FontFamily::Proportional, '★');
        settled.insert(FontFamily::Proportional, '\u{1fae0}');
        assert!(settled.contains(&FontFamily::Proportional, '★'));
        assert!(settled.contains(&FontFamily::Proportional, '\u{1fae0}'));
        assert!(!settled.contains(&semibold, '★'));
        assert!(!settled.contains(&FontFamily::Proportional, '☆'));
    }

    #[test]
    fn only_new_characters_are_collected() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let font = FontId::proportional(12.0);
        let galley = ctx.fonts_mut(|f| f.layout_no_wrap("Hello Ǆ ɕ 한국 한 ñ".into(), font.clone(), egui::Color32::WHITE));
        let text = Shape::galley(egui::Pos2::ZERO, galley, egui::Color32::WHITE);
        let shapes = vec![ClippedShape { clip_rect: egui::Rect::EVERYTHING, shape: Shape::Vec(vec![text]) }];
        let chars: Vec<char> = new_characters(&shapes, &Settled::default()).0.into_iter().map(|(c, _)| c).collect();
        assert_eq!(chars, ['Ǆ', 'ɕ', '한', '국'], "each new character once; ASCII, Latin-1 and spaces skipped");
        let mut settled = Settled::default();
        settled.insert(FontFamily::Proportional, '한');
        let chars: Vec<char> = new_characters(&shapes, &settled).0.into_iter().map(|(c, _)| c).collect();
        assert_eq!(chars, ['Ǆ', 'ɕ', '국']);
    }

    /// A symbol that the face the map pointed to doesn't draw goes on to the next face that might;
    /// a face already read for another script adds nothing.
    #[test]
    fn a_symbol_goes_on_to_the_next_face_that_might_cover_it() {
        struct Wrong(Fake);
        impl Candidate for Wrong {
            fn in_script(&self, c: char) -> bool {
                self.0.in_script(c)
            }
            fn is_read(&self) -> bool {
                self.0.is_read()
            }
            fn covers(&self, _: char) -> bool {
                false
            }
            fn read(&self) -> bool {
                self.0.read()
            }
            fn might_cover(&self, c: char) -> bool {
                self.0.might_cover(c)
            }
            fn unresolved(&self) -> bool {
                self.0.unresolved()
            }
        }
        let wrong = Wrong(Fake::new(HANGUL, "⇢"));
        let right = Fake::new(TAMIL, "⇢");
        assert!(plan('⇢', NONE, &[&wrong, &right]));
        assert_eq!((wrong.0.reads.get(), right.reads.get()), (1, 1));
    }

    #[test]
    fn a_character_is_left_open_only_while_it_is_undrawn_and_a_face_cant_be_read() {
        let mut broken = Fake::new(HANGUL, "한⇢");
        broken.installed = false;
        broken.unreadable = true;
        let other = Fake::new(TAMIL, "⇢");
        assert!(!plan('★', NONE, &[&broken, &other]));
        assert!(unresolved('★', NONE, &[&broken, &other]), "the unread file may have it");
        assert!(!unresolved('★', LATE, &[&broken, &other]), "drawn");
        assert!(plan('⇢', NONE, &[&broken, &other]));
        assert!(!unresolved('⇢', NONE, &[&broken, &other]), "a face read draws it");
        assert!(!unresolved('★', NONE, &[&other]), "every file read: no face has it");
    }

    /// Characters past the cap are looked at before the frame is shown, so text after them has its
    /// glyphs on the first frame too.
    #[test]
    fn a_pass_with_characters_left_over_is_redone() {
        // (the watch waits for the font scan: listing the families makes it)
        let _ = designcraft_fonts::FontDb::global().families();
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "en");
        // (private use: no face is read for most of them)
        let text: String = ('\u{100000}'..).take(4200).collect();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label(&text);
        });
        out.textures_delta.clear();
        assert!(out.platform_output.num_completed_passes > 1);
    }

    #[test]
    fn spaces_other_than_the_thin_ones_need_a_face() {
        assert!(plain(' ') && plain('\t') && plain('\u{a0}') && plain('\u{2009}') && plain('\u{202f}') && plain('\n'));
        assert!(!plain('\u{3000}') && !plain('\u{2003}'));
    }

    #[test]
    fn characters_past_the_cap_are_reported() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let text: String = ('\u{4e00}'..).take(4200).collect();
        let galley = ctx.fonts_mut(|f| f.layout_no_wrap(text, FontId::proportional(12.0), egui::Color32::WHITE));
        let shapes = vec![ClippedShape { clip_rect: egui::Rect::EVERYTHING, shape: Shape::galley(egui::Pos2::ZERO, galley, egui::Color32::WHITE) }];
        let mut settled = Settled::default();
        let (first, more) = new_characters(&shapes, &settled);
        assert!(more && first.len() < 4200);
        for (c, family) in first {
            settled.insert(family, c);
        }
        let (rest, more) = new_characters(&shapes, &settled);
        assert!(!more && !rest.is_empty());
    }

    /// egui's `has_glyph` answers no for what Noto Emoji (the face of its replacement glyph)
    /// draws: an emoji counts as drawn anyway, by a face ahead of the fallbacks unless only
    /// fallbacks draw it.
    #[test]
    fn classify_finds_the_face_that_draws_a_character() {
        let fonts = FontDefinitions::default();
        let p = FontFamily::Proportional;
        assert_eq!(classify(&fonts, &p, '\u{1f3ac}', false, &[]), Drawn { early: true, any: true }, "🎬 is in Noto Emoji");
        let all_late = ["Ubuntu-Light", "NotoEmoji-Regular", "emoji-icon-font"];
        assert_eq!(classify(&fonts, &p, '\u{1f3ac}', false, &all_late), Drawn { early: false, any: true }, "drawn, but only by late faces");
        assert_eq!(classify(&fonts, &p, '한', false, &[]), Drawn { early: false, any: false });
        assert_eq!(classify(&fonts, &p, '\u{200d}', true, &[]), Drawn { early: true, any: true }, "egui draws nothing for a joiner");
        assert_eq!(classify(&fonts, &FontFamily::Name("none".into()), 'A', false, &[]), Drawn { early: true, any: true });
    }
}
