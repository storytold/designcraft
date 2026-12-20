//! The special-character codes both Find/Change tabs share: the same letter follows `^` on the
//! Text tab and `~` on the GREP tab (`^e` and `~e` are both an ellipsis).
//!
//! Text-tab-only codes (`^p`, `^t`, `^^`, the `^9 ^$ ^? ^w` wildcards) and GREP escapes
//! (`\r`, `\d`…) are not here: each tab reads its own form of those.

use designcraft_doc::vars::{VarKind, var_char};
use designcraft_doc::{Document, FOOTNOTE_REF, INDEX_MARK, OBJECT_MARK, story};

/// What a code stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meaning {
    /// One character.
    Char(char),
    /// Any of these characters; a replacement inserts the first.
    AnyOf(&'static [char]),
    /// Class members in `fancy_regex` syntax (as they appear inside `[...]`).
    Class(&'static str),
    /// A text variable instance of a kind (see [`GrepEnv`]).
    Variable(VarCode),
    /// The clipboard's contents, with or without their formatting (Change to only).
    Clipboard { formatted: bool },
    /// A code whose story character doesn't exist yet: Find what refuses it with this message.
    Refused(&'static str),
}

/// The text variable kinds a code can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarCode {
    /// Any variable instance, whatever its kind (including imported kinds no other code names).
    Any,
    RunningHeaderPara,
    RunningHeaderChar,
    Custom,
    LastPageNumber,
    ChapterNumber,
    FileName,
    CreationDate,
    ModificationDate,
    OutputDate,
}

impl VarCode {
    /// The code of a variable kind; kinds no letter names (imported ones) are [`VarCode::Any`].
    pub fn of(kind: &VarKind) -> VarCode {
        match kind {
            VarKind::Custom { .. } => VarCode::Custom,
            VarKind::LastPageNumber { .. } => VarCode::LastPageNumber,
            VarKind::ChapterNumber => VarCode::ChapterNumber,
            VarKind::FileName { .. } => VarCode::FileName,
            VarKind::CreationDate { .. } => VarCode::CreationDate,
            VarKind::ModificationDate { .. } => VarCode::ModificationDate,
            VarKind::OutputDate { .. } => VarCode::OutputDate,
            VarKind::RunningHeader { character: true, .. } => VarCode::RunningHeaderChar,
            VarKind::RunningHeader { character: false, .. } => VarCode::RunningHeaderPara,
            VarKind::Imported { .. } => VarCode::Any,
        }
    }
}

/// One code of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code {
    /// The letter after `^` (Text tab) or `~` (GREP tab).
    pub letter: char,
    pub meaning: Meaning,
    /// Only Find what takes it (a class, a marker or a variable: nothing to insert).
    pub find_only: bool,
    /// The English name the pickers show before the code.
    pub name: &'static str,
}

const fn ch(letter: char, c: char, name: &'static str) -> Code {
    Code { letter, meaning: Meaning::Char(c), find_only: false, name }
}

const fn find_only(letter: char, meaning: Meaning, name: &'static str) -> Code {
    Code { letter, meaning, find_only: true, name }
}

const fn var(letter: char, v: VarCode, name: &'static str) -> Code {
    find_only(letter, Meaning::Variable(v), name)
}

/// Every code, in picker order within each group.
pub const CODES: &[Code] = &[
    // Breaks and markers.
    ch('b', '\n', "Standard Carriage Return"),
    ch('n', story::FORCED_LINE_BREAK, "Forced Line Break"),
    ch('M', story::COLUMN_BREAK, "Column Break"),
    ch('R', story::FRAME_BREAK, "Frame Break"),
    ch('P', story::PAGE_BREAK, "Page Break"),
    ch('L', story::ODD_PAGE_BREAK, "Odd Page Break"),
    ch('E', story::EVEN_PAGE_BREAK, "Even Page Break"),
    ch('k', '\u{200B}', "Discretionary Line Break"),
    ch('i', story::INDENT_HERE, "Indent to Here"),
    ch('y', story::RIGHT_INDENT_TAB, "Right Indent Tab"),
    Code {
        letter: '#',
        meaning: Meaning::AnyOf(&[story::PAGE_NUMBER, story::NEXT_PAGE_NUMBER, story::PREV_PAGE_NUMBER]),
        find_only: false,
        name: "Any Page Number",
    },
    ch('N', story::PAGE_NUMBER, "Current Page Number"),
    ch('X', story::NEXT_PAGE_NUMBER, "Next Page Number"),
    ch('V', story::PREV_PAGE_NUMBER, "Previous Page Number"),
    ch('x', story::SECTION_MARKER, "Section Marker"),
    find_only('F', Meaning::Char(FOOTNOTE_REF), "Footnote Reference Marker"),
    find_only('I', Meaning::Char(INDEX_MARK), "Index Marker"),
    find_only('a', Meaning::Char(OBJECT_MARK), "Anchored Object Marker"),
    find_only('h', Meaning::Refused("End Nested Style Here markers aren't supported yet"), "End Nested Style Here"),
    // Hyphens and dashes.
    ch('_', '\u{2014}', "Em Dash"),
    ch('=', '\u{2013}', "En Dash"),
    ch('-', '\u{AD}', "Discretionary Hyphen"),
    ch('~', '\u{2011}', "Nonbreaking Hyphen"),
    // White space.
    ch('m', '\u{2003}', "Em Space"),
    ch('>', '\u{2002}', "En Space"),
    ch('(', '\u{3000}', "Ideographic Space"),
    ch('f', '\u{2001}', "Flush Space"),
    ch('|', '\u{200A}', "Hair Space"),
    ch('s', '\u{A0}', "Nonbreaking Space"),
    ch('S', '\u{202F}', "Nonbreaking Space (Fixed Width)"),
    ch('<', '\u{2009}', "Thin Space"),
    ch('/', '\u{2007}', "Figure Space"),
    ch('.', '\u{2008}', "Punctuation Space"),
    ch('3', '\u{2004}', "Third Space"),
    ch('4', '\u{2005}', "Quarter Space"),
    ch('%', '\u{2006}', "Sixth Space"),
    ch('j', '\u{200C}', "Non-joiner"),
    // Symbols.
    ch('8', '\u{2022}', "Bullet Character"),
    ch('5', '\u{30FB}', "Japanese Bullet"),
    ch('e', '\u{2026}', "Ellipsis"),
    ch('2', '\u{A9}', "Copyright Symbol"),
    ch('r', '\u{AE}', "Registered Trademark Symbol"),
    ch('d', '\u{2122}', "Trademark Symbol"),
    ch('6', '\u{A7}', "Section Symbol"),
    ch('7', '\u{B6}', "Paragraph Symbol"),
    // Quotation marks.
    ch('{', '\u{201C}', "Double Left Quotation Mark"),
    ch('}', '\u{201D}', "Double Right Quotation Mark"),
    ch('[', '\u{2018}', "Single Left Quotation Mark"),
    ch(']', '\u{2019}', "Single Right Quotation Mark"),
    ch('"', '"', "Straight Double Quotation Mark"),
    ch('\'', '\'', "Straight Single Quotation Mark"),
    // Wildcards both tabs share.
    find_only('K', Meaning::Class(r"\p{Han}"), "Any Kanji"),
    // Variables.
    var('v', VarCode::Any, "Any Variable"),
    var('Y', VarCode::RunningHeaderPara, "Running Header (Paragraph Style)"),
    var('Z', VarCode::RunningHeaderChar, "Running Header (Character Style)"),
    var('u', VarCode::Custom, "Custom Text"),
    var('T', VarCode::LastPageNumber, "Last Page Number"),
    var('H', VarCode::ChapterNumber, "Chapter Number"),
    var('O', VarCode::CreationDate, "Creation Date"),
    var('o', VarCode::ModificationDate, "Modification Date"),
    var('D', VarCode::OutputDate, "Output Date"),
    var('l', VarCode::FileName, "File Name"),
    // Change to only.
    Code { letter: 'c', meaning: Meaning::Clipboard { formatted: true }, find_only: false, name: "Clipboard Contents, Formatted" },
    Code { letter: 'C', meaning: Meaning::Clipboard { formatted: false }, find_only: false, name: "Clipboard Contents, Unformatted" },
];

/// The code for `letter`, if there is one.
pub fn code(letter: char) -> Option<&'static Code> {
    CODES.iter().find(|c| c.letter == letter)
}

/// What a search needs to know about the document it runs in: the story characters of its text
/// variables, by kind, so `~u` (`^u`) can find custom-text instances.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrepEnv {
    pub variables: Vec<(VarCode, char)>,
}

impl GrepEnv {
    pub fn for_document(doc: &Document) -> GrepEnv {
        let variables = doc.text_variables.iter().enumerate().filter_map(|(i, v)| Some((VarCode::of(&v.kind), var_char(i)?))).collect();
        GrepEnv { variables }
    }

    /// The story characters a variable code finds. [`VarCode::Any`] is the whole instance range,
    /// whether or not the document lists a variable there.
    pub(super) fn members(&self, code: VarCode) -> String {
        if code == VarCode::Any {
            let first = var_char(0).map_or(0, u32::from);
            let last = var_char(designcraft_doc::vars::VAR_MAX - 1).map_or(0, u32::from);
            return format!(r"\x{{{first:X}}}-\x{{{last:X}}}");
        }
        let mut out = String::new();
        for &(_, c) in self.variables.iter().filter(|(k, _)| *k == code) {
            super::push_char(&mut out, c);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use designcraft_doc::build::NewDocument;
    use designcraft_doc::vars::TextVariable;

    use super::*;
    use crate::grep::{Grep, GrepOptions, MAX_PATTERN};

    const O: GrepOptions = GrepOptions { case_insensitive: false, multi_line: false, whole_word: false };

    fn hits<'a>(g: Grep, text: &'a str) -> Vec<&'a str> {
        g.find_all(text, usize::MAX).unwrap().into_iter().map(|r| &text[r]).collect()
    }

    /// One table serves both tabs: `^x` and `~x` find the same text for every code Change to can
    /// also insert.
    #[test]
    fn text_and_grep_codes_find_the_same_text() {
        let env = GrepEnv::default();
        let chars = |k: &Code| match k.meaning {
            Meaning::Char(c) => vec![c],
            Meaning::AnyOf(set) => set.to_vec(),
            _ => vec![],
        };
        let sample: String = CODES.iter().filter(|k| !k.find_only).flat_map(chars).flat_map(|c| [c, 'x']).collect();
        for k in CODES.iter().filter(|k| !k.find_only && !chars(k).is_empty()) {
            let text = hits(Grep::text(&format!("^{}", k.letter), O, &env).unwrap(), &sample);
            let grep = hits(Grep::with_env(&format!("~{}", k.letter), O, &env).unwrap(), &sample);
            assert!(!text.is_empty(), "^{} finds nothing", k.letter);
            assert_eq!(text, grep, "^{0} and ~{0} differ", k.letter);
        }
    }

    /// A typed quotation mark finds every mark of its kind on both tabs; the code and the GREP
    /// escape find only the straight one.
    #[test]
    fn a_typed_quote_finds_every_kind_and_its_code_only_the_straight_one() {
        let env = GrepEnv::default();
        let sample = "a\"b\u{201C}c\u{201D}d'e\u{2018}f\u{2019}g";
        for (q, left, right) in [('"', "\u{201C}", "\u{201D}"), ('\'', "\u{2018}", "\u{2019}")] {
            let straight = q.to_string();
            let every = [straight.as_str(), left, right];
            assert_eq!(hits(Grep::text(&straight, O, &env).unwrap(), sample), every);
            assert_eq!(hits(Grep::with_env(&straight, O, &env).unwrap(), sample), every);
            assert_eq!(hits(Grep::with_env(&format!("[{q}]"), O, &env).unwrap(), sample), every, "inside a set");
            for only in [format!("^{q}"), format!("~{q}"), format!("\\{q}")] {
                let g = if only.starts_with('^') { Grep::text(&only, O, &env) } else { Grep::with_env(&only, O, &env) };
                assert_eq!(hits(g.unwrap(), sample), [straight.as_str()], "{only}");
            }
        }
    }

    #[test]
    fn posix_equivalence_unicode_and_control_classes() {
        let sample = "\u{E9} E e f \u{151} \u{1}";
        let e = hits(Grep::new("[[=e=]]", O).unwrap(), sample);
        assert!(e.contains(&"\u{E9}") && e.contains(&"E") && e.contains(&"e") && !e.contains(&"f"), "{e:?}");
        assert_eq!(hits(Grep::new("[[:unicode:]]", O).unwrap(), sample), ["\u{151}"], "above 255 only");
        assert_eq!(hits(Grep::new("[[:control:]]", O).unwrap(), sample), ["\u{1}"]);
    }

    /// Variable codes find the document's variables of their kind; `v` finds every one.
    #[test]
    fn variable_codes_find_their_kind_in_the_document() {
        let mut d = Document::new(&NewDocument::default());
        d.text_variables = vec![
            TextVariable::new("Custom", VarKind::Custom { text: "x".into() }),
            TextVariable::new("File", VarKind::FileName { extension: false }),
        ];
        let env = GrepEnv::for_document(&d);
        let (custom, file) = (var_char(0).unwrap().to_string(), var_char(1).unwrap().to_string());
        let text = format!("a{custom}b{file}c");
        for lead in ['^', '~'] {
            let find = |code: char| {
                let p = format!("{lead}{code}");
                let g = if lead == '^' { Grep::text(&p, O, &env) } else { Grep::with_env(&p, O, &env) };
                hits(g.unwrap(), &text)
            };
            assert_eq!(find('u'), [custom.as_str()]);
            assert_eq!(find('v'), [custom.as_str(), file.as_str()]);
            assert!(find('O').is_empty(), "{lead}O: a kind the document lacks finds nothing");
        }
        assert_eq!(hits(Grep::with_env("[~O~u]", O, &env).unwrap(), &text), [custom.as_str()], "inside a set");
    }

    /// Malformed or oversized patterns give a result or an error, never a panic.
    #[test]
    fn hostile_patterns_return_a_result_or_an_error() {
        let env = GrepEnv::default();
        let wild = "^?".repeat(MAX_PATTERN / 2);
        for p in ["[[=", "[[==]]", "[[=ab=]]", "[[=e", "[[=e=", "a~", "~", "[~", "[~v]", "[^~u]", "~h", "~c", r#"[\"-']"#] {
            let _ = Grep::with_env(p, O, &env).map(|g| g.find_all("ab\u{E100}\"'", usize::MAX));
        }
        for p in ["a^", "^", "^h", "^c", "^zz", wild.as_str()] {
            let _ = Grep::text(p, O, &env).map(|g| g.find_all("ab\nc", usize::MAX));
        }
        assert!(Grep::new("[[=ab=]]", O).is_err() && Grep::new("[[==]]", O).is_err() && Grep::new("[[=", O).is_err());
    }
}
