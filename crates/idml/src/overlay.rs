//! Surgical text edits to a story part of an IDML package: only the `Content` and `Br` elements an
//! edit touches are rewritten, every other byte of the part stays as it was. Some other elements
//! may stand in the story; each is passed through whole, with the characters import gives it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use craft_idml::model::Ace;
use craft_xml::Event;
use designcraft_doc as doc;

const MAX_INPUT: usize = 16 << 20;
const MAX_PARAGRAPHS: usize = 100_000;
const MAX_EDITS: usize = 10_000;
const MAX_NEW_TEXT: usize = 1 << 20;
/// Import walks what an element holds again at every level above it, and recurses on the stack,
/// most deeply into footnotes and tables.
const MAX_NESTING: usize = 40;
const MAX_NESTED_STORIES: usize = 4;
const BOM: &[u8] = b"\xef\xbb\xbf";

/// Replaces the characters in `range` with `text`. The range counts characters (not bytes) of the
/// story text as [`crate::import_idml`] builds it from the part; `\n` in `text` ends a paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

/// Why a story part was left alone.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the story part exceeds a patching limit: {0}")]
    TooLarge(&'static str),
    #[error("the story part is not well-formed UTF-8 XML: {0}")]
    Xml(String),
    #[error("the story holds content that cannot be patched: {0}")]
    Unsupported(String),
    #[error("the story's XML does not map onto its imported text")]
    Mapping,
    #[error("edit refused: {0}")]
    Edit(&'static str),
    #[error("the patched story would not read back as intended: {0}")]
    Verify(&'static str),
}

/// The bytes of the story part `xml` with `edits` applied, or why that cannot be done safely.
/// Edits are given in order, with at least one untouched character between two of them. New text
/// takes the format of the first character it replaces; inserted text that of the character before
/// it, or of the one after it at the start of a paragraph. No range is added and no attribute
/// changes, so an edit that would need either is refused. So is one that removes, splits or
/// reaches across an element that is passed through whole.
/// Positions past a text variable that the document may define are not known from the part alone,
/// so an edit that reaches past one is refused too. Where an element passed through whole leaves
/// no place for text after the character before, inserted text goes before the one after it.
pub fn patch_story(xml: &[u8], edits: &[TextEdit]) -> Result<Vec<u8>, Refusal> {
    if xml.len() > MAX_INPUT {
        return Err(Refusal::TooLarge("input bytes"));
    }
    if edits.len() > MAX_EDITS || edits.iter().fold(0usize, |n, e| n.saturating_add(e.text.len())) > MAX_NEW_TEXT {
        return Err(Refusal::TooLarge("edits"));
    }
    let (bom, body) = match xml.strip_prefix(BOM) {
        Some(body) => (BOM, body),
        None => (&[][..], xml),
    };
    let (old, was) = load(body)?;
    let plan = plan(&old, body, edits)?;
    let patched = splice(body, plan.splices)?;
    // The result is read back the way import reads it, so a wrong patch is never handed out.
    let (new, now) = load(&patched).map_err(|_| Refusal::Verify("it no longer maps onto its imported text"))?;
    // No range is added or changed, so from here on ranges can be compared by number: comparing
    // what each one holds for every character would not be bounded by the size of the input.
    let same_ranges = new.paragraph_ranges == old.paragraph_ranges && new.ranges.iter().map(|r| &r.format).eq(old.ranges.iter().map(|r| &r.format));
    let same_text =
        new.tokens.len() == plan.expected.len()
            && new.tokens.iter().zip(&plan.expected).all(|(t, want)| {
                t.ch == want.ch && new.nodes.get(t.node).is_some_and(|n| (n.range, n.kind == Kind::Whole) == (want.range, want.whole))
            });
    if !same_ranges || !same_text {
        return Err(Refusal::Verify("the text or its character formats would differ"));
    }
    let alike = old.alike_paragraph_ranges();
    let format = |s: &Scan, paragraph: usize| s.paragraphs.get(paragraph).copied().flatten().and_then(|r| alike.get(r).copied());
    let paragraphs = expected_paragraphs(&old, &plan.expected);
    if new.paragraphs.len() != paragraphs.len() || !paragraphs.iter().enumerate().all(|(i, &from)| format(&new, i) == format(&old, from)) {
        return Err(Refusal::Verify("a paragraph's format would change"));
    }
    same_import(&old, &was, &now, &plan.expected, &paragraphs)?;
    if joins_unlike_paragraphs(&old, &plan.expected) {
        return Err(Refusal::Edit("it would leave one paragraph made of differently formatted paragraph ranges"));
    }
    Ok([bom, &patched].concat())
}

/// The text import builds from the story part `xml` alone, without what the rest of the package
/// adds to a story.
pub(crate) fn part_text(xml: &[u8]) -> Result<String, Refusal> {
    Ok(load(xml.strip_prefix(BOM).unwrap_or(xml))?.1.text)
}

/// Compares the two imports: every paragraph and character has the format it should, and what
/// the story holds besides its text is unchanged.
fn same_import(old: &Scan, was: &doc::Story, now: &doc::Story, expected: &[Wanted], paragraphs: &[usize]) -> Result<(), Refusal> {
    // Every field is named, so a new one can't go uncompared.
    let doc::Story {
        id,
        // The text and the formats are compared character by character below.
        text: _,
        paras: _,
        chars: _,
        // Counts edits: no part of the content.
        rev: _,
        frames,
        direction,
        vertical,
        optical_margin,
        frame_grid,
        tables,
        notes,
        endnotes,
        anchors,
        xrefs,
        index_refs,
        objects,
        editorial,
        link,
        file_link,
    } = was;
    if *id != now.id
        || *frames != now.frames
        || *direction != now.direction
        || *vertical != now.vertical
        || *optical_margin != now.optical_margin
        || *frame_grid != now.frame_grid
        || *tables != now.tables
        || *notes != now.notes
        || *endnotes != now.endnotes
        || *anchors != now.anchors
        || *xrefs != now.xrefs
        || *index_refs != now.index_refs
        || *objects != now.objects
        || *editorial != now.editorial
        || *link != now.link
        || *file_link != now.file_link
    {
        return Err(Refusal::Verify("something besides the text would change"));
    }
    let same_paragraph = |(got, &from): (&doc::ParaFormat, &usize)| {
        was.paras.get(from).is_some_and(|want| (&got.style, &got.para, &got.chars) == (&want.style, &want.para, &want.chars))
    };
    if now.paras.len() != paragraphs.len() || !now.paras.iter().zip(paragraphs).all(same_paragraph) {
        return Err(Refusal::Verify("a paragraph's imported format would change"));
    }
    let runs = |s: &doc::Story| {
        let mut out = Vec::new();
        let mut at = 0;
        for (i, run) in s.chars.iter().enumerate() {
            let text = s.text.get(at..at + run.len).unwrap_or_default();
            out.extend(text.chars().map(|_| i));
            at += run.len;
        }
        out
    };
    let (before, after) = (runs(was), runs(now));
    if after.len() != expected.len() {
        return Err(Refusal::Verify("the imported text would differ"));
    }
    // New text is compared with a character the same range already held.
    let mut like = vec![None; old.ranges.len()];
    for (i, t) in old.tokens.iter().enumerate() {
        if let Some(n) = old.nodes.get(t.node)
            && n.kind != Kind::Whole
            && let Some(slot) = n.range.and_then(|r| like.get_mut(r))
        {
            slot.get_or_insert(i);
        }
    }
    // Each pair of runs is compared once, so this stays within what the two imports hold.
    let mut seen = HashSet::new();
    for (want, &new_run) in expected.iter().zip(&after) {
        let Some(i) = want.from.or_else(|| want.range.and_then(|r| like.get(r).copied().flatten())) else { continue };
        let Some(&old_run) = before.get(i) else { return Err(Refusal::Verify("the imported text would differ")) };
        if seen.insert((old_run, new_run)) && was.chars.get(old_run).map(|r| &r.format) != now.chars.get(new_run).map(|r| &r.format) {
            return Err(Refusal::Verify("a character's imported format would change"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Content,
    Break,
    Instruction,
    /// An element passed through byte for byte, or a paragraph end import adds by itself.
    Whole,
}

/// An element or instruction that holds characters of the story.
struct Node {
    kind: Kind,
    span: Range<usize>,
    /// The bytes between a `Content` element's tags.
    inner: Range<usize>,
    /// The character range it is in; for a [`Kind::Whole`] element, the one it is a child of,
    /// where text can go next to it.
    range: Option<usize>,
}

struct Token {
    ch: char,
    node: usize,
    bytes: Range<usize>,
}

struct CharRange {
    paragraph: usize,
    /// The start tag and `<Properties>` as written.
    format: Vec<u8>,
    /// The character each `Br` of this range puts before its paragraph end.
    break_char: Option<char>,
    /// Where the end tag starts.
    close: Option<usize>,
    /// Inside an element that is passed through whole.
    held: bool,
}

struct Scan {
    tokens: Vec<Token>,
    nodes: Vec<Node>,
    ranges: Vec<CharRange>,
    /// Each paragraph range's start tag and `<Properties>` as written.
    paragraph_ranges: Vec<Vec<u8>>,
    /// The paragraph range that formats each paragraph.
    paragraphs: Vec<Option<usize>>,
    /// Positions where an element without characters stands; no removal may reach across one.
    barriers: Vec<usize>,
    /// From this position on, where a character is depends on the document: a text variable the
    /// document may define stands there, and import would then give it one character.
    unsure: Option<usize>,
}

impl Scan {
    /// For each paragraph range, the first one written the same way.
    fn alike_paragraph_ranges(&self) -> Vec<usize> {
        let mut first = HashMap::new();
        self.paragraph_ranges.iter().enumerate().map(|(i, format)| *first.entry(format.as_slice()).or_insert(i)).collect()
    }

    /// Whether character position `at` falls between the two characters of one break.
    fn splits_a_break(&self, at: usize) -> bool {
        let Some(before) = at.checked_sub(1).and_then(|i| self.tokens.get(i)) else { return false };
        self.tokens.get(at).is_some_and(|t| t.node == before.node && self.nodes.get(t.node).is_some_and(|n| n.kind == Kind::Break))
    }
}

/// Reads a part and checks that its tokens are the text import builds from it.
fn load(body: &[u8]) -> Result<(Scan, doc::Story), Refusal> {
    let root = craft_idml::parse_part(body).map_err(|e| Refusal::Xml(e.to_string()))?;
    let text = std::str::from_utf8(body).map_err(|e| Refusal::Xml(e.to_string()))?;
    let scan = scan(text)?;
    let story = root.children.iter().find_map(|n| match n {
        craft_idml::Node::El(e) if e.name == "Story" => Some(e),
        _ => None,
    });
    let Some(story) = story else { return Err(Refusal::Unsupported("a part without a story".into())) };
    let imported = crate::import::story_of(craft_idml::model::Story::from_el(story));
    if imported.paras.len() != scan.paragraphs.len() || !imported.text.chars().eq(scan.tokens.iter().map(|t| t.ch)) {
        return Err(Refusal::Mapping);
    }
    Ok((scan, imported))
}

/// Where the elements of a story's text can stand.
#[derive(Clone, Copy)]
enum Within {
    Story,
    Paragraph(usize),
    Characters(usize),
}

#[derive(Clone, Copy)]
enum Level {
    Part,
    Story,
    Paragraph(usize),
    Characters(usize),
    Content(usize),
    Break(usize, usize),
    /// Settings that hold no story text, from this offset.
    Settings(usize),
    /// An element passed through whole. With `within`, what it holds is read as if it stood
    /// there; without, it is not read. `outer` is set on one that is not inside another.
    Whole {
        within: Option<Within>,
        outer: bool,
    },
}

impl Level {
    /// The level whose rules the children of an element at this level follow.
    fn context(self) -> Level {
        match self {
            Level::Whole { within: Some(Within::Story), .. } => Level::Story,
            Level::Whole { within: Some(Within::Paragraph(p)), .. } => Level::Paragraph(p),
            Level::Whole { within: Some(Within::Characters(r)), .. } => Level::Characters(r),
            level => level,
        }
    }

    fn within(self) -> Option<Within> {
        match self {
            Level::Story => Some(Within::Story),
            Level::Paragraph(p) => Some(Within::Paragraph(p)),
            Level::Characters(r) => Some(Within::Characters(r)),
            _ => None,
        }
    }
}

struct Scanner {
    scan: Scan,
    /// The current paragraph has no characters yet, so a new paragraph range formats it.
    fresh: bool,
    /// A table has just ended; the paragraph range it stands in formats what follows.
    after_table: Option<usize>,
    /// The level the element being started is a child of.
    parent: Option<Level>,
    /// The outermost element being passed through, and the characters read before it.
    held: Option<(usize, usize)>,
}

impl Scanner {
    fn node(&mut self, kind: Kind, span: Range<usize>, range: Option<usize>) -> usize {
        let inner = span.end..span.end;
        self.scan.nodes.push(Node { kind, span, inner, range });
        self.scan.nodes.len() - 1
    }

    /// A character; inside an element passed through whole, it belongs to that element.
    fn token(&mut self, ch: char, node: usize, bytes: Range<usize>) {
        // Whatever follows a table, but a paragraph end, starts a paragraph of its own.
        if let Some(paragraph) = self.after_table.take()
            && ch != '\n'
        {
            self.added_end(paragraph);
        }
        let node = self.held.map_or(node, |(held, _)| held);
        self.scan.tokens.push(Token { ch, node, bytes });
        self.fresh = false;
    }

    /// A paragraph end import adds by itself: no element holds it, so no edit can remove it.
    fn added_end(&mut self, paragraph: usize) {
        let node = self.node(Kind::Whole, 0..0, None);
        self.scan.tokens.push(Token { ch: '\n', node, bytes: 0..0 });
        self.scan.paragraphs.push(Some(paragraph));
    }

    /// A table stands as one anchor in a paragraph of its own.
    fn table(&mut self, paragraph: usize, span: Range<usize>) -> Result<Level, Refusal> {
        self.after_table = None;
        if self.scan.tokens.last().is_some_and(|t| t.ch != '\n') {
            self.added_end(paragraph);
        }
        let level = self.stands_for([doc::TABLE_ANCHOR], span);
        self.after_table = Some(paragraph);
        if self.scan.paragraphs.len() > MAX_PARAGRAPHS {
            return Err(Refusal::TooLarge("paragraphs"));
        }
        Ok(level)
    }

    /// The paragraph that follows is formatted by paragraph range `range`.
    fn paragraph(&mut self, range: usize) -> Result<(), Refusal> {
        self.scan.paragraphs.push(Some(range));
        if self.scan.paragraphs.len() > MAX_PARAGRAPHS {
            return Err(Refusal::TooLarge("paragraphs"));
        }
        Ok(())
    }

    /// Enters an element that is passed through whole.
    fn whole(&mut self, within: Option<Within>, span: Range<usize>) -> Level {
        let outer = self.held.is_none();
        if outer {
            let range = match self.parent {
                Some(Level::Characters(r)) => Some(r),
                _ => None,
            };
            let node = self.node(Kind::Whole, span, range);
            self.held = Some((node, self.scan.tokens.len()));
        }
        Level::Whole { within, outer }
    }

    /// The characters of one stretch of text read from `raw`, which starts at `at`.
    fn text(&mut self, node: usize, raw: &str, text: &str, at: usize) -> Result<(), Refusal> {
        let mut decoded = text.chars();
        if raw.starts_with('&') {
            let (Some(c), None) = (decoded.next(), decoded.next()) else { return Err(Refusal::Mapping) };
            self.character(c, node, at..at + raw.len());
            return Ok(());
        }
        let mut chars = raw.char_indices().peekable();
        while let Some((i, mut c)) = chars.next() {
            let mut len = c.len_utf8();
            // XML reads a literal CR LF or CR as LF.
            if c == '\r' {
                c = '\n';
                len += usize::from(chars.next_if(|&(_, next)| next == '\n').is_some());
            }
            if decoded.next() != Some(c) {
                return Err(Refusal::Mapping);
            }
            self.character(c, node, at + i..at + i + len);
        }
        if decoded.next().is_some() {
            return Err(Refusal::Mapping);
        }
        Ok(())
    }

    /// A character of a `Content` element, as import takes it.
    fn character(&mut self, c: char, node: usize, bytes: Range<usize>) {
        match c {
            // Import leaves out a marker written literally, as it does the byte order mark.
            c if c == '\u{FEFF}' || crate::import::is_payload_mark(c) => {}
            '\n' | '\r' | '\u{2029}' => self.token(doc::FORCED_LINE_BREAK, node, bytes),
            c => self.token(c, node, bytes),
        }
    }

    /// Enters an element that is passed through whole and stands for `chars`, whatever it holds.
    fn stands_for(&mut self, chars: impl IntoIterator<Item = char>, span: Range<usize>) -> Level {
        let level = self.whole(None, span.clone());
        for c in chars {
            self.token(c, 0, span.clone());
        }
        level
    }

    /// A `TextVariableInstance` shows its recorded result, unless the document defines the
    /// variable.
    fn variable(&mut self, attrs: &[(String, String)], span: Range<usize>) -> Result<Level, Refusal> {
        let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let result = get("ResultText").unwrap_or_default();
        if result.contains('\n') {
            return Err(Refusal::Unsupported("a text variable whose result holds a paragraph end".into()));
        }
        if get("AssociatedTextVariable").is_some() && result.chars().count() != 1 {
            self.scan.unsure.get_or_insert(self.scan.tokens.len());
        }
        Ok(self.stands_for(result.chars(), span))
    }

    /// The paragraph range whose format a paragraph ended at `level` has.
    fn formats(&self, level: Level) -> Option<usize> {
        match level {
            Level::Paragraph(p) => Some(p),
            Level::Characters(r) => self.scan.ranges.get(r).map(|r| r.paragraph),
            _ => None,
        }
    }

    fn start(&mut self, top: Option<Level>, name: &str, attrs: &[(String, String)], raw: &str, span: Range<usize>) -> Result<Level, Refusal> {
        self.parent = top;
        let context = top.map(Level::context);
        // A property list formats the range it is a child of, not one an element stands in.
        let held = matches!(top, Some(Level::Whole { .. }));
        Ok(match (context, name) {
            (Some(Level::Whole { .. }), _) => Level::Whole { within: None, outer: false },
            (None, "idPkg:Story") => Level::Part,
            (Some(Level::Part), "Story") => Level::Story,
            // Inside an element passed through whole, ranges can nest as import reads them.
            (Some(c), "ParagraphStyleRange") if matches!(c, Level::Story) || (self.held.is_some() && c.within().is_some()) => {
                let range = self.scan.paragraph_ranges.len();
                // The format key: the order attributes are written in doesn't change it.
                let mut format: Vec<_> = attrs.iter().collect();
                format.sort();
                self.scan.paragraph_ranges.push(format!("{format:?}").into_bytes());
                if self.fresh
                    && let Some(last) = self.scan.paragraphs.last_mut()
                {
                    *last = Some(range);
                }
                Level::Paragraph(range)
            }
            (Some(c @ (Level::Paragraph(_) | Level::Characters(_))), "CharacterStyleRange")
                if matches!(c, Level::Paragraph(_)) || self.held.is_some() =>
            {
                let Some(paragraph) = self.formats(c) else { return Err(Refusal::Mapping) };
                let kind = attrs.iter().find(|(k, v)| k == "ParagraphBreakType" && v != "Anywhere");
                let break_char = kind.map(|(_, v)| match v.as_str() {
                    "NextColumn" => doc::COLUMN_BREAK,
                    "NextFrame" => doc::FRAME_BREAK,
                    "NextOddPage" => doc::ODD_PAGE_BREAK,
                    "NextEvenPage" => doc::EVEN_PAGE_BREAK,
                    _ => doc::PAGE_BREAK,
                });
                self.scan.ranges.push(CharRange { paragraph, format: raw.as_bytes().to_vec(), break_char, close: None, held: self.held.is_some() });
                Level::Characters(self.scan.ranges.len() - 1)
            }
            (Some(Level::Characters(range)), "Content") if attrs.is_empty() => Level::Content(self.node(Kind::Content, span, Some(range))),
            (Some(Level::Characters(range)), "Br") if attrs.is_empty() => Level::Break(self.node(Kind::Break, span, Some(range)), range),
            (Some(Level::Story), "StoryPreference" | "InCopyExportOption" | "Link")
            | (Some(Level::Story | Level::Paragraph(_) | Level::Characters(_)), "Properties")
            | (Some(Level::Settings(_)), _)
                if !held || name == "Properties" =>
            {
                Level::Settings(span.start)
            }
            (Some(c @ (Level::Paragraph(_) | Level::Characters(_))), "HyperlinkTextSource") => self.whole(c.within(), span),
            // An anchored page item.
            (Some(Level::Paragraph(_) | Level::Characters(_)), "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "Group" | "TextFrame") => {
                self.stands_for([doc::OBJECT_MARK], span)
            }
            (Some(Level::Paragraph(_) | Level::Characters(_)), "HyperlinkTextDestination") => self.stands_for([doc::ANCHOR_MARK], span),
            // A tracked change, around text or around whole paragraph ranges.
            (Some(c @ (Level::Story | Level::Paragraph(_) | Level::Characters(_))), "Change") => self.whole(c.within(), span),
            // A footnote's text is a story of its own; here stands its reference.
            (Some(Level::Paragraph(_) | Level::Characters(_)), "Footnote") => self.stands_for([doc::FOOTNOTE_REF], span),
            (Some(c @ (Level::Paragraph(_) | Level::Characters(_))), "Table") => {
                let Some(paragraph) = self.formats(c) else { return Err(Refusal::Mapping) };
                self.table(paragraph, span)?
            }
            // An editor's note is no part of the text.
            (Some(Level::Paragraph(_) | Level::Characters(_)), "Note") => self.stands_for([], span),
            (Some(Level::Paragraph(_) | Level::Characters(_)), "TextVariableInstance") => self.variable(attrs, span)?,
            _ => return Err(Refusal::Unsupported(format!("element <{}>", name.chars().take(64).collect::<String>()))),
        })
    }

    fn end(&mut self, level: Level, parent: Option<Level>, name: &str, xml: &str, span: Range<usize>) -> Result<(), Refusal> {
        // An empty element's end is its start tag over again.
        let end_tag = xml.get(span.clone()).is_some_and(|t| t.starts_with("</"));
        match level {
            Level::Content(node) if end_tag => {
                if let Some(n) = self.scan.nodes.get_mut(node) {
                    n.inner.end = span.start;
                    n.span.end = span.end;
                }
            }
            Level::Characters(range) if end_tag => {
                if let Some(r) = self.scan.ranges.get_mut(range) {
                    r.close = Some(span.start);
                }
            }
            Level::Break(node, range) => {
                let Some(n) = self.scan.nodes.get_mut(node) else { return Err(Refusal::Mapping) };
                n.span.end = span.end;
                let bytes = n.span.clone();
                let Some(range) = self.scan.ranges.get(range) else { return Err(Refusal::Mapping) };
                let (paragraph, break_char) = (range.paragraph, range.break_char);
                if let Some(c) = break_char {
                    self.token(c, node, bytes.clone());
                }
                self.token('\n', node, bytes);
                self.paragraph(paragraph)?;
                self.fresh = true;
            }
            Level::Whole { outer: true, .. } => {
                let Some((node, before)) = self.held.take() else { return Err(Refusal::Mapping) };
                let Some(n) = self.scan.nodes.get_mut(node) else { return Err(Refusal::Mapping) };
                n.span.end = n.span.end.max(span.end);
                if self.scan.tokens.len() == before {
                    self.scan.barriers.push(before);
                }
            }
            Level::Settings(start) if name == "Properties" => {
                let written = xml.as_bytes().get(start..span.end).unwrap_or_default();
                let format = match parent {
                    Some(Level::Paragraph(p)) => self.scan.paragraph_ranges.get_mut(p),
                    Some(Level::Characters(r)) => self.scan.ranges.get_mut(r).map(|r| &mut r.format),
                    _ => None,
                };
                if let Some(format) = format {
                    format.extend_from_slice(written);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// An element whose text is a story of its own.
fn holds_a_story(name: &str) -> bool {
    matches!(name, "Footnote" | "Table")
}

fn scan(xml: &str) -> Result<Scan, Refusal> {
    let options = craft_xml::Options { pis: true, ..craft_xml::Options::default() }.strict().with_limits(craft_idml::xml_limits());
    let mut events = options.events(xml.as_bytes());
    let mut s = Scanner {
        scan: Scan {
            tokens: Vec::new(),
            nodes: Vec::new(),
            ranges: Vec::new(),
            paragraph_ranges: Vec::new(),
            paragraphs: vec![None],
            barriers: Vec::new(),
            unsure: None,
        },
        fresh: true,
        held: None,
        after_table: None,
        parent: None,
    };
    let mut open: Vec<Level> = Vec::new();
    let mut stories = 0;
    let mut nested_stories = 0usize;
    while let Some(event) = events.next().map_err(|e| Refusal::Xml(e.to_string()))? {
        let span = events.span();
        let Some(raw) = xml.get(span.clone()) else { return Err(Refusal::Mapping) };
        let top = open.last().copied();
        let unsupported = |what: &str| Err(Refusal::Unsupported(what.into()));
        match event {
            Event::Start { name, attrs } => {
                nested_stories += usize::from(holds_a_story(&name));
                if open.len() >= MAX_NESTING || nested_stories > MAX_NESTED_STORIES {
                    return Err(Refusal::TooLarge("nesting"));
                }
                let level = s.start(top, &name, &attrs, raw, span)?;
                stories += usize::from(matches!(level, Level::Story));
                if stories > 1 {
                    return unsupported("more than one story in the part");
                }
                open.push(level);
            }
            Event::End { name } => {
                nested_stories = nested_stories.saturating_sub(usize::from(holds_a_story(&name)));
                if let Some(level) = open.pop() {
                    s.end(level, open.last().copied(), &name, xml, span)?;
                }
            }
            Event::Text(text) => match top.map(Level::context) {
                Some(Level::Content(node)) => s.text(node, raw, &text, span.start)?,
                None | Some(Level::Settings(_) | Level::Whole { .. }) => {}
                Some(Level::Break(..)) => return unsupported("a <Br> with content"),
                Some(_) if text.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) => {}
                Some(_) => return unsupported("text outside <Content>"),
            },
            Event::Pi { target, data } => {
                let ace = || (target == "ACE").then(|| crate::import::ace_char(data.trim())).flatten();
                match top.map(Level::context) {
                    None | Some(Level::Part | Level::Settings(_) | Level::Whole { .. }) => {}
                    Some(Level::Content(node)) => match ace() {
                        Some(c) => s.token(c, node, span),
                        None => return unsupported("an instruction that is not a special character"),
                    },
                    Some(Level::Characters(range)) => match ace() {
                        Some(c) => {
                            let node = s.node(Kind::Instruction, span.clone(), Some(range));
                            s.token(c, node, span);
                        }
                        None => return unsupported("an instruction that is not a special character"),
                    },
                    Some(_) => return unsupported("an instruction outside a character range"),
                }
            }
            Event::CData(_) | Event::Comment(_) => match top.map(Level::context) {
                None | Some(Level::Part | Level::Settings(_) | Level::Whole { .. }) => {}
                Some(_) => return unsupported("a comment or CDATA section in the story"),
            },
        }
    }
    Ok(s.scan)
}

/// A character the patched story should hold.
struct Wanted {
    ch: char,
    /// The original character range whose format it has.
    range: Option<usize>,
    /// Belongs to an element that is passed through whole.
    whole: bool,
    /// The original paragraph it comes from, or was typed into.
    paragraph: usize,
    /// The original character it is, if it was kept.
    from: Option<usize>,
}

struct Plan {
    splices: Vec<(Range<usize>, Vec<u8>)>,
    expected: Vec<Wanted>,
}

/// A change inside one `Content` element: `bytes` gives way to `lines`.
struct Change {
    bytes: Range<usize>,
    lines: Vec<String>,
}

/// Where new text goes.
enum Site {
    Inside(usize, usize),
    Between(usize),
}

fn plan(old: &Scan, body: &[u8], edits: &[TextEdit]) -> Result<Plan, Refusal> {
    let mut splices = Vec::new();
    let mut inside: BTreeMap<usize, Vec<Change>> = BTreeMap::new();
    let mut expected = Vec::new();
    let (mut done, mut paragraph) = (0, 0);
    let mut previous_end = None;
    let keep = |expected: &mut Vec<Wanted>, paragraph: &mut usize, from: usize, tokens: &[Token]| {
        for (i, t) in tokens.iter().enumerate() {
            let Some(n) = old.nodes.get(t.node) else { return Err(Refusal::Mapping) };
            expected.push(Wanted { ch: t.ch, range: n.range, whole: n.kind == Kind::Whole, paragraph: *paragraph, from: Some(from + i) });
            *paragraph += usize::from(t.ch == '\n');
        }
        Ok(())
    };
    for TextEdit { range: Range { start, end }, text } in edits {
        let (start, end) = (*start, *end);
        if start > end || end > old.tokens.len() {
            return Err(Refusal::Edit("a range is outside the story"));
        }
        if previous_end.is_some_and(|p| start <= p) {
            return Err(Refusal::Edit("edits must be in order, with untouched text between them"));
        }
        previous_end = Some(end);
        if old.splits_a_break(start) || old.splits_a_break(end) {
            return Err(Refusal::Edit("a page, column or frame break can only be removed whole"));
        }
        if old.unsure.is_some_and(|at| end > at) {
            return Err(Refusal::Edit("it is past a text variable, where positions depend on the document"));
        }
        let barrier = old.barriers.get(old.barriers.partition_point(|&at| at <= start));
        let removed = old.tokens.get(start..end).unwrap_or_default();
        if barrier.is_some_and(|&at| at < end) || removed.iter().any(|t| old.nodes.get(t.node).is_some_and(|n| n.kind == Kind::Whole)) {
            return Err(Refusal::Edit("it would remove or reach across an element that is passed through whole"));
        }
        keep(&mut expected, &mut paragraph, done, old.tokens.get(done..start).unwrap_or_default())?;
        done = end;
        if !text.is_empty() {
            let (site, range) = site(old, start, end)?;
            let lines = encode(text)?;
            if lines.len() > 1 && old.ranges.get(range).is_some_and(|r| r.break_char.is_some()) {
                return Err(Refusal::Edit("a new paragraph here would also be a page, column or frame break"));
            }
            expected.extend(text.chars().map(|ch| Wanted { ch, range: Some(range), whole: false, paragraph, from: None }));
            match site {
                Site::Inside(node, at) => inside.entry(node).or_default().push(Change { bytes: at..at, lines }),
                Site::Between(at) => splices.push((at..at, render(&lines, "<Content>", "</Content>"))),
            }
        }
        let mut last_removed = None;
        for t in removed {
            let Some(n) = old.nodes.get(t.node) else { return Err(Refusal::Mapping) };
            if n.kind == Kind::Content {
                inside.entry(t.node).or_default().push(Change { bytes: t.bytes.clone(), lines: Vec::new() });
            } else if last_removed != Some(t.node) {
                splices.push((n.span.clone(), Vec::new()));
            }
            last_removed = Some(t.node);
            paragraph += usize::from(t.ch == '\n');
        }
    }
    keep(&mut expected, &mut paragraph, done, old.tokens.get(done..).unwrap_or_default())?;
    for (node, changes) in inside {
        let Some(n) = old.nodes.get(node) else { return Err(Refusal::Mapping) };
        splices.push((n.span.clone(), rewrite(body, n, changes)?));
    }
    Ok(Plan { splices, expected })
}

/// Whether a paragraph of the patched story would hold text of paragraph ranges that differ: kept
/// characters count by the range that formats their paragraph, new ones by the range they go into.
fn joins_unlike_paragraphs(old: &Scan, expected: &[Wanted]) -> bool {
    let alike = old.alike_paragraph_ranges();
    let format = |w: &Wanted| {
        let range = match w.from {
            Some(_) => old.paragraphs.get(w.paragraph).copied().flatten(),
            None => w.range.and_then(|r| old.ranges.get(r)).map(|r| r.paragraph),
        };
        range.and_then(|r| alike.get(r).copied())
    };
    expected.split_inclusive(|w| w.ch == '\n').any(|p| {
        let mut formats = p.iter().map(format);
        let first = formats.next();
        formats.any(|f| Some(f) != first)
    })
}

/// Where the text of an edit of `start..end` goes, and the character range it lands in.
fn site(old: &Scan, start: usize, end: usize) -> Result<(Site, usize), Refusal> {
    let previous = start.checked_sub(1).and_then(|i| old.tokens.get(i));
    let next = old.tokens.get(start);
    // Next to a character: inside its `Content`, or between elements of its character range.
    let beside = |token: &Token, after: bool| {
        let n = old.nodes.get(token.node)?;
        let site = match (n.kind, after) {
            (Kind::Content, false) => Site::Inside(token.node, token.bytes.start),
            (Kind::Content, true) => Site::Inside(token.node, token.bytes.end),
            (_, false) => Site::Between(n.span.start),
            (_, true) => Site::Between(n.span.end),
        };
        Some((site, n.range?))
    };
    let site = if start < end {
        next.and_then(|t| beside(t, false))
    } else if let (Some(p), Some(t)) = (previous, next)
        && p.node == t.node
        && old.nodes.get(p.node).is_some_and(|n| n.kind == Kind::Whole)
    {
        None
    } else if previous.is_none() && next.is_none() {
        let last = old.ranges.iter().enumerate().rev().find_map(|(i, r)| Some((i, r.close.filter(|_| !r.held)?)));
        let Some((range, at)) = last else { return Err(Refusal::Edit("the empty story has no character range to type into")) };
        Some((Site::Between(at), range))
    } else {
        // A last paragraph with no text takes it in its own character range, if it has one.
        let ends = next.is_none() && previous.is_some_and(|p| p.ch == '\n');
        let own = old.paragraphs.last().copied().flatten().filter(|_| ends).and_then(|paragraph| {
            let ranges = old.ranges.iter().enumerate().rev();
            ranges.filter(|(_, r)| !r.held && r.paragraph == paragraph).find_map(|(i, r)| Some((Site::Between(r.close?), i)))
        });
        // Else after the previous character, unless a paragraph begins here.
        let after = previous.filter(|p| p.ch != '\n').and_then(|p| beside(p, true));
        own.or(after).or_else(|| match next {
            Some(t) => beside(t, false),
            None => previous.and_then(|p| beside(p, true)),
        })
    };
    site.ok_or(Refusal::Edit("there is no place for text next to an element that is passed through whole"))
}

/// `text` as XML, one string per paragraph.
/// Whether `c` is one of the private-use characters that stand for something in a story (a page
/// number or break, a table, note, object, anchor or index mark, a text variable): none is text to
/// be written out as it is.
fn is_marker(c: char) -> bool {
    matches!(c, doc::PAGE_NUMBER..=doc::EVEN_PAGE_BREAK) || doc::vars::var_index(c).is_some()
}

fn encode(text: &str) -> Result<Vec<String>, Refusal> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for c in paragraph.chars() {
            let ace = match c {
                doc::PAGE_NUMBER => Some(Ace::PageNumber),
                doc::SECTION_MARKER => Some(Ace::SectionMarker),
                doc::INDENT_HERE => Some(Ace::IndentToHere),
                doc::RIGHT_INDENT_TAB => Some(Ace::RightIndentTab),
                _ => None,
            };
            match c {
                _ if let Some(ace) = ace => line.push_str(&format!("<?ACE {}?>", ace.code())),
                '&' => line.push_str("&amp;"),
                '<' => line.push_str("&lt;"),
                '>' => line.push_str("&gt;"),
                '\r' | '\u{2029}' | '\u{FEFF}' => return Err(Refusal::Edit("new text holds a character import would change")),
                c if is_marker(c) => return Err(Refusal::Edit("new text holds a marker that is more than a character")),
                c if !craft_xml::is_xml_char(c) => return Err(Refusal::Edit("new text holds a character XML cannot")),
                c => line.push(c),
            }
        }
        lines.push(line);
    }
    Ok(lines)
}

/// `lines` as `Content` elements with a `Br` between paragraphs; no element is left empty.
fn render(lines: &[impl AsRef<[u8]>], open: &str, close: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().map(AsRef::as_ref).enumerate() {
        if i > 0 {
            out.extend_from_slice(b"<Br />");
        }
        if !line.is_empty() {
            out.extend_from_slice(open.as_bytes());
            out.extend_from_slice(line);
            out.extend_from_slice(close.as_bytes());
        }
    }
    out
}

/// A `Content` element with `changes`, which are in order, made to it.
fn rewrite(body: &[u8], node: &Node, changes: Vec<Change>) -> Result<Vec<u8>, Refusal> {
    let part = |r: Range<usize>| body.get(r).ok_or(Refusal::Mapping);
    let tag = |r: Range<usize>| std::str::from_utf8(part(r)?).map_err(|_| Refusal::Mapping);
    let mut lines = vec![Vec::new()];
    let mut at = node.inner.start;
    for change in changes {
        let before = part(at..change.bytes.start)?;
        if let Some(line) = lines.last_mut() {
            line.extend_from_slice(before);
        }
        for (i, new) in change.lines.into_iter().enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut() {
                line.extend_from_slice(new.as_bytes());
            }
        }
        at = change.bytes.end;
    }
    let rest = part(at..node.inner.end)?;
    if let Some(line) = lines.last_mut() {
        line.extend_from_slice(rest);
    }
    Ok(render(&lines, tag(node.span.start..node.inner.start)?, tag(node.inner.end..node.span.end)?))
}

fn splice(body: &[u8], mut splices: Vec<(Range<usize>, Vec<u8>)>) -> Result<Vec<u8>, Refusal> {
    splices.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = Vec::with_capacity(body.len());
    let mut at = 0;
    for (range, new) in splices {
        out.extend_from_slice(body.get(at..range.start).ok_or(Refusal::Mapping)?);
        out.extend_from_slice(&new);
        at = range.end;
    }
    out.extend_from_slice(body.get(at..).ok_or(Refusal::Mapping)?);
    Ok(out)
}

/// For each paragraph of the patched story, the original paragraph whose format it should have: the
/// one its first kept character came from, else the one its new text was typed into.
fn expected_paragraphs(old: &Scan, expected: &[Wanted]) -> Vec<usize> {
    let from = |p: &[Wanted]| p.iter().find(|w| w.from.is_some()).or(p.first()).map(|w| w.paragraph);
    let mut out: Vec<usize> = expected.split_inclusive(|w| w.ch == '\n').filter_map(from).collect();
    if expected.last().is_none_or(|w| w.ch == '\n') {
        out.push(old.paragraphs.len().saturating_sub(1));
    }
    out
}

#[cfg(test)]
mod tests;
