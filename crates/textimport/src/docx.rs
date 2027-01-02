//! DOCX to DesignCraft story adapter. Package, XML, styles and numbering are read by craft-docx;
//! this module maps the neutral Word model into the app's story and style model.

use std::collections::{HashMap, HashSet};

use craft_wordmodel::Block;
use craft_wordmodel::numbering::LevelSuffix;
use craft_wordmodel::para::{InlineObject, NoteKind, Paragraph};
use craft_wordmodel::props::{Align as WordAlign, CharProps as WordCharProps, NumRef, ParaProps as WordParaProps, Underline, VMerge, VertAlign};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::styles::{PartSet, StyleKind, StyleSheet};
use designcraft_doc::story::{BASIC_PARAGRAPH, CharRun, NO_CHAR_STYLE};
use designcraft_doc::table::{MAX_TABLE_COLS, clamped_size};
use designcraft_doc::{CharAttrs, CharFormat, ListCounter, ListType, NumberStyle, ParaAttrs, ParaFormat, ParaProps, Story, StoryId, Table};

use crate::{ImportError, Imported, ImportedStyle};

const MAX_NAME_CHARS: usize = 256;
const MAX_NOTE_BYTES: usize = 8 << 20;
const MAX_WARNINGS: usize = 100;

fn capped_name(name: &str) -> String {
    name.chars().take(MAX_NAME_CHARS).collect()
}

fn style_names(styles: &StyleSheet) -> HashMap<String, String> {
    let name = |s: &craft_wordmodel::styles::Style| match (s.kind, s.name.as_str()) {
        // Word's default paragraph font is "no character style": our [None].
        (StyleKind::Character, "Default Paragraph Font") => NO_CHAR_STYLE.to_string(),
        _ => capped_name(&s.name),
    };
    styles.styles.iter().map(|s| (s.id.clone(), name(s))).collect()
}

fn char_attrs(p: &WordCharProps) -> CharAttrs {
    CharAttrs {
        font_family: p.font.as_ref().map(|s| capped_name(s)),
        font_style: match (p.bold, p.italic) {
            (Some(true), Some(true)) => Some("Bold Italic".into()),
            (Some(true), _) => Some("Bold".into()),
            (_, Some(true)) => Some("Italic".into()),
            (Some(false), Some(false)) | (Some(false), None) | (None, Some(false)) => Some("Regular".into()),
            _ => None,
        },
        size: p.size.map(f64::from).and_then(designcraft_doc::attrs::imported_type_size),
        underline: p.underline.map(|u| u != Underline::None),
        strikethrough: p.strike.or(p.double_strike),
        capitalization: p.caps.filter(|&on| on).map(|_| designcraft_doc::Capitalization::AllCaps),
        position: p.vert_align.map(|v| match v {
            VertAlign::Superscript => designcraft_doc::Position::Superscript,
            VertAlign::Subscript => designcraft_doc::Position::Subscript,
            VertAlign::Baseline => designcraft_doc::Position::Normal,
        }),
        ..Default::default()
    }
}

fn number_style(fmt: NumFormat) -> Option<NumberStyle> {
    match fmt {
        NumFormat::UpperRoman => Some(NumberStyle::UpperRoman),
        NumFormat::LowerRoman => Some(NumberStyle::LowerRoman),
        NumFormat::UpperLetter => Some(NumberStyle::UpperLetters),
        NumFormat::LowerLetter => Some(NumberStyle::LowerLetters),
        NumFormat::DecimalZero => Some(NumberStyle::ArabicLeadingZero),
        NumFormat::Chicago => Some(NumberStyle::Symbols),
        NumFormat::Bullet | NumFormat::None => None,
        _ => Some(NumberStyle::Arabic),
    }
}

fn bullet_char(text: &str, font: Option<&str>) -> String {
    let font = font.unwrap_or_default().to_ascii_lowercase();
    let symbol = font.contains("symbol");
    let wingdings = font.contains("wingdings");
    text.chars()
        .map(|c| {
            let code = u32::from(c);
            let low = if (0xF000..=0xF0FF).contains(&code) { code - 0xF000 } else { code };
            if wingdings {
                return match low {
                    0x6C => '●',
                    0x6E => '■',
                    0x71 => '❑',
                    0x76 => '❖',
                    0xA7 => '▪',
                    0xD8 => '➢',
                    0xFC => '✓',
                    _ => '•',
                };
            }
            if symbol {
                return match low {
                    0x2D => '–',
                    0x6F => '◦',
                    _ => '•',
                };
            }
            match c {
                'o' => '◦',
                '\u{E000}'..='\u{F8FF}' => '•',
                c => c,
            }
        })
        .filter(|c| *c != '\n' && *c != '\r')
        .collect()
}

fn style_numbering(style_id: &str, doc: &craft_wordmodel::Document) -> Option<NumRef> {
    let mut cur = Some(style_id);
    for _ in 0..32 {
        let id = cur?;
        let s = doc.styles.styles.iter().find(|s| s.id == id)?;
        if let Some(num) = s.para.numbering {
            return Some(num);
        }
        cur = s.based_on.as_deref();
    }
    None
}

#[derive(Clone, Default)]
struct NumberingState {
    /// Per abstract list: all its instances count together.
    counters: HashMap<u32, [LevelCount; 9]>,
    /// The (instance, level) pairs used so far: a start override applies on first use only.
    used: HashSet<(u32, usize)>,
    model_counter: ListCounter,
}

#[derive(Clone, Copy, Default)]
struct LevelCount {
    value: Option<u32>,
    /// The number the level takes next, when a start override sets it.
    next: Option<u32>,
}

impl NumberingState {
    fn next_para(&mut self, num_ref: NumRef, doc: &craft_wordmodel::Document) -> Option<ParaAttrs> {
        let lv = usize::from(num_ref.level);
        if lv > 8 {
            return None;
        }
        let num = doc.numbering.num(num_ref.num)?;
        let abs = doc.numbering.abstract_of(num_ref.num)?;
        let level = |k: usize| doc.numbering.level(num_ref.num, k as u8);
        let def = level(lv)?;
        if def.text.is_empty() && def.format != NumFormat::Bullet && def.format != NumFormat::None {
            return None;
        }
        let start_override = |k: usize| num.start_overrides.iter().find(|(l, _)| *l as usize == k).map(|(_, s)| *s);
        let level_start = |k: usize| level(k).map_or(1, |l| l.start);
        let counters = self.counters.entry(abs.id).or_default();
        let first_use = self.used.insert((num.id, lv));
        let mut count = counters.get(lv).copied().unwrap_or_default();
        if first_use && let Some(s) = start_override(lv) {
            count = LevelCount { value: None, next: Some(s) };
        }
        let n = count.value.map_or_else(|| count.next.unwrap_or_else(|| level_start(lv)), |v| v.saturating_add(1));
        if let Some(c) = counters.get_mut(lv) {
            *c = LevelCount { value: Some(n), next: None };
        }
        for (m, c) in counters.iter_mut().enumerate().skip(lv + 1) {
            let restart = match level(m) {
                None => true,
                Some(l) => {
                    if !l.restart {
                        false
                    } else {
                        match l.restart_after {
                            None => true,
                            Some(r) => lv < r as usize,
                        }
                    }
                }
            };
            if restart {
                // The level restarts at this instance's override, else at the start of its own
                // definition of the level, whichever instance counts it next.
                *c = LevelCount { value: None, next: Some(start_override(m).unwrap_or_else(|| level_start(m))) };
            }
        }
        // A level above that has not counted yet counts its first number here, so its next item
        // goes on from it: this instance's pending override, else the level's restart value or start.
        for (k, c) in counters.iter_mut().enumerate().take(lv) {
            if c.value.is_none() {
                let first_use = self.used.insert((num.id, k));
                let pending = start_override(k).filter(|_| first_use);
                *c = LevelCount { value: Some(pending.or(c.next).unwrap_or_else(|| level_start(k))), next: None };
            }
        }

        let used = &self.used;
        let parent = |k: usize| -> String {
            // Only a level below this one is still uncounted here.
            let count = counters.get(k).copied().unwrap_or_default();
            let pending = || start_override(k).filter(|_| !used.contains(&(num.id, k)));
            let v = count.value.or_else(pending).or(count.next).unwrap_or_else(|| level_start(k));
            match level(k).map(|l| l.format) {
                Some(fmt) if !def.legal => number_style(fmt).map_or_else(String::new, |s| s.format(v)),
                Some(_) => v.to_string(),
                _ => String::new(),
            }
        };

        let mut parents = Vec::new();
        let mut label = |own_level: &str, escape: bool, refs: bool| -> String {
            let mut out = String::new();
            let mut it = def.text.chars().peekable();
            while let Some(c) = it.next() {
                if c == '%'
                    && let Some(k) = it.peek().and_then(|d| d.to_digit(10)).filter(|d| (1..=9).contains(d))
                {
                    it.next();
                    let k = k as usize - 1;
                    let is_number = matches!(level(k).map(|l| l.format), Some(f) if f != NumFormat::Bullet && f != NumFormat::None);
                    if k == lv {
                        out.push_str(own_level);
                    } else if refs && is_number && !def.legal {
                        out.push('^');
                        out.push_str(&(k + 1).to_string());
                        parents.push((k as u32 + 1, parent(k)));
                    } else {
                        let p = parent(k);
                        out.push_str(&if escape { p.replace('^', "^^") } else { p });
                    }
                } else if escape && c == '^' {
                    out.push_str("^^");
                } else if c != '\n' && c != '\r' {
                    out.push(c);
                }
            }
            out
        };

        let (number_sep, bullet_sep) = match def.suffix {
            LevelSuffix::Tab => ("^t", "\t"),
            LevelSuffix::Space => (" ", " "),
            LevelSuffix::Nothing => ("", ""),
        };
        let mut a = ParaAttrs::default();
        let mut fixed_expression = None;
        if def.format == NumFormat::Bullet {
            a.list_type = Some(ListType::Bullets);
            a.bullet_char = Some(bullet_char(&def.text, def.chr.font.as_deref()));
            a.list_separator = Some(bullet_sep.into());
        } else if def.format == NumFormat::None {
            a.list_type = Some(ListType::Bullets);
            a.bullet_char = Some(label("", false, false));
            a.list_separator = Some(bullet_sep.into());
        } else {
            a.list_type = Some(ListType::Numbers);
            a.number_style = number_style(def.format);
            a.number_expression = Some(format!("{}{number_sep}", label("^#", true, true)));
            fixed_expression = Some(format!("{}{number_sep}", label("^#", true, false)));
        }
        a.left_indent = designcraft_doc::attrs::imported_measure(f64::from(def.indent));
        a.first_line_indent = designcraft_doc::attrs::imported_measure(-f64::from(def.hanging));
        a.list_level = Some(u32::from(num_ref.level) + 1);
        if !def.restart {
            a.restart_numbers = Some(false);
        } else if let Some(r) = def.restart_after {
            a.restart_after_level = Some(u32::from(r));
        }

        if a.list_type == Some(ListType::Numbers) {
            let want = n.max(1);
            let mut pp = ParaProps::default();
            pp.apply(&a);
            let mut model = self.model_counter.clone();
            let start = (model.advance(&pp) != want).then_some(want);
            if start.is_some() {
                model = self.model_counter.clone();
                pp.start_at = start;
                model.advance(&pp);
            }
            let level_text = |k: u32| ParaProps { number_expression: format!("^{k}"), ..ParaProps::default() }.number_label_in(&model);
            let expression = parents.iter().any(|(k, text)| level_text(*k) != *text).then(|| fixed_expression.clone()).flatten();
            self.model_counter = model;
            if let Some(s) = start {
                a.start_at = Some(Some(s));
            }
            if let Some(e) = expression {
                a.number_expression = Some(e);
            }
        }

        Some(a)
    }
}

fn para_attrs(p: &WordParaProps) -> ParaAttrs {
    ParaAttrs {
        align: p.align.map(|a| match a {
            WordAlign::Center => designcraft_doc::Align::Center,
            WordAlign::Right => designcraft_doc::Align::Right,
            WordAlign::Justify | WordAlign::Distribute => designcraft_doc::Align::LeftJustified,
            WordAlign::Left => designcraft_doc::Align::Left,
        }),
        left_indent: p.indent_left.map(f64::from).and_then(designcraft_doc::attrs::imported_measure),
        right_indent: p.indent_right.map(f64::from).and_then(designcraft_doc::attrs::imported_measure),
        first_line_indent: p.indent_first.map(f64::from).and_then(designcraft_doc::attrs::imported_measure),
        space_before: p.space_before.map(f64::from).and_then(designcraft_doc::attrs::imported_measure),
        space_after: p.space_after.map(f64::from).and_then(designcraft_doc::attrs::imported_measure),
        ..Default::default()
    }
}

/// Turn `a`, with its sides as Word gives them, to the page's sides. Word measures alignment and
/// indents from the side lines start at: in a right-to-left paragraph its left is our right.
/// `base` is what the paragraph or style is based on, resolved. Where its direction is the other
/// one, the sides `a` takes from it change too, so they are written out.
fn turn_sides(a: &mut ParaAttrs, rtl: bool, base: &WordParaProps) {
    use designcraft_doc::{Align, TextDirection};
    if rtl != (base.bidi == Some(true)) {
        a.direction = Some(if rtl { TextDirection::RightToLeft } else { TextDirection::LeftToRight });
        let base = para_attrs(base);
        a.align = a.align.or(base.align).or(Some(Align::Left));
        a.left_indent = a.left_indent.or(base.left_indent).or(base.right_indent.map(|_| 0.0));
        a.right_indent = a.right_indent.or(base.right_indent).or(base.left_indent.map(|_| 0.0));
    }
    if rtl {
        std::mem::swap(&mut a.left_indent, &mut a.right_indent);
        a.align = a.align.map(|align| match align {
            Align::Left => Align::Right,
            Align::Right => Align::Left,
            Align::LeftJustified => Align::RightJustified,
            align => align,
        });
    }
}

fn char_format(p: &WordCharProps, names: &HashMap<String, String>) -> CharFormat {
    let style = p.style.as_ref().and_then(|id| names.get(id)).cloned().unwrap_or_else(|| NO_CHAR_STYLE.into());
    CharFormat { style, over: char_attrs(p) }
}

/// Each style's direction, alignment and side indents, its own or those it is based on, by style id.
type ResolvedStyles = HashMap<String, WordParaProps>;

/// [`StyleSheet::para_style_props`] searches the whole sheet for each style of a chain; a file can
/// hold thousands of styles, so they are looked up by id here.
fn resolved_styles(styles: &StyleSheet) -> ResolvedStyles {
    let by_id: HashMap<&str, &craft_wordmodel::styles::Style> = styles.styles.iter().map(|s| (s.id.as_str(), s)).collect();
    let resolve = |style| {
        let chain = std::iter::successors(Some(style), |s: &&craft_wordmodel::styles::Style| by_id.get(s.based_on.as_deref()?).copied());
        let mut all = WordParaProps::default();
        for p in chain.take(32).map(|s| &s.para).chain([&styles.default_para]) {
            all.bidi = all.bidi.or(p.bidi);
            all.align = all.align.or(p.align);
            all.indent_left = all.indent_left.or(p.indent_left);
            all.indent_right = all.indent_right.or(p.indent_right);
        }
        all
    };
    styles.styles.iter().map(|s| (s.id.clone(), resolve(s))).collect()
}

fn style_records(styles: &StyleSheet) -> (Vec<ImportedStyle>, Vec<ImportedStyle>, HashMap<String, String>, ResolvedStyles) {
    let names = style_names(styles);
    let resolved = resolved_styles(styles);
    let unstyled = WordParaProps::default();
    let mut paras = Vec::new();
    let mut chars = Vec::new();
    for style in &styles.styles {
        let name = names.get(&style.id).cloned().unwrap_or_else(|| capped_name(&style.name));
        let based_on = style.based_on.as_ref().and_then(|id| names.get(id)).cloned();
        let mut para = para_attrs(&style.para);
        let mut char_values = char_attrs(&style.chr);
        // The document defaults sit under the paragraph style; a character style carries only its own run properties (#3272).
        if based_on.is_none() && style.kind == StyleKind::Paragraph {
            let mut defaults = para_attrs(&styles.default_para);
            defaults.merge(&para);
            para = defaults;
            let mut defaults = char_attrs(&styles.default_chr);
            defaults.merge(&char_values);
            char_values = defaults;
        }
        let base = style.based_on.as_ref().and_then(|id| resolved.get(id)).unwrap_or(&unstyled);
        let rtl = resolved.get(&style.id).is_some_and(|p| p.bidi == Some(true));
        turn_sides(&mut para, rtl, base);
        let record = ImportedStyle { name: name.clone(), based_on, para, chars: char_values };
        match style.kind {
            StyleKind::Paragraph => paras.push(record),
            StyleKind::Character if name != NO_CHAR_STYLE => chars.push(record),
            _ => {}
        }
    }
    (paras, chars, names, resolved)
}

fn plain_blocks(blocks: &[std::sync::Arc<Block>]) -> String {
    let mut out = String::new();
    let mut first = true;
    for block in blocks {
        match block.as_ref() {
            Block::Para(p) => {
                if !first {
                    out.push('\n');
                }
                first = false;
                // The importer accepts tracked changes: deletions are left out, inline objects expanded.
                let text = p.final_text();
                let is_break = |c: char| matches!(c, designcraft_doc::PAGE_BREAK | designcraft_doc::COLUMN_BREAK);
                out.push_str(&text.chars().map(|c| if is_break(c) { '\n' } else { c }).collect::<String>());
            }
            Block::Table(t) => {
                for row in &t.rows {
                    if !first {
                        out.push('\n');
                    }
                    first = false;
                    out.push_str(&row.cells.iter().map(|c| plain_blocks(&c.blocks)).collect::<Vec<_>>().join("\t"));
                }
            }
        }
    }
    out
}

/// A table cell's text in pieces, each with the character format of its run.
type CellPieces = Vec<(String, CharFormat)>;

fn push_piece(out: &mut CellPieces, text: &str, format: &CharFormat) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some((s, f)) if f == format => s.push_str(text),
        _ => out.push((text.to_string(), format.clone())),
    }
}

/// A separator between a cell's paragraphs or rows: it takes the format of the piece before it.
fn push_separator(out: &mut CellPieces, text: &str) {
    let format = out.last().map_or_else(CharFormat::default, |(_, f)| f.clone());
    push_piece(out, text, &format);
}

/// [`plain_blocks`], with the character format of each run kept.
fn plain_pieces(blocks: &[std::sync::Arc<Block>], names: &HashMap<String, String>, out: &mut CellPieces) {
    let mut first = true;
    for block in blocks {
        match block.as_ref() {
            Block::Para(p) => {
                if !first {
                    push_separator(out, "\n");
                }
                first = false;
                para_pieces(p, names, out);
            }
            Block::Table(t) => {
                for row in &t.rows {
                    if !first {
                        push_separator(out, "\n");
                    }
                    first = false;
                    for (i, cell) in row.cells.iter().enumerate() {
                        if i > 0 {
                            push_separator(out, "\t");
                        }
                        plain_pieces(&cell.blocks, names, out);
                    }
                }
            }
        }
    }
}

/// The text of `p` as [`Paragraph::final_text`] reads it (deletions left out, inline objects
/// expanded, page and column breaks ending the line), in pieces of one character format each.
fn para_pieces(p: &Paragraph, names: &HashMap<String, String>, out: &mut CellPieces) {
    let runs: Vec<(std::ops::Range<usize>, &WordCharProps)> = p.run_ranges().collect();
    let formats: Vec<CharFormat> = runs.iter().map(|(_, props)| char_format(props, names)).collect();
    let is_break = |c: char| matches!(c, designcraft_doc::PAGE_BREAK | designcraft_doc::COLUMN_BREAK);
    let mut run = 0usize;
    let mut object_i = 0usize;
    let mut buf = [0u8; 4];
    for (at, c) in p.text.char_indices() {
        while run < runs.len() && runs[run].0.end <= at {
            run += 1;
        }
        let current = runs.get(run).filter(|(range, _)| range.start <= at).map(|(_, props)| (props, &formats[run]));
        let deleted = current.is_some_and(|(props, _)| props.del.is_some());
        let default = CharFormat::default();
        let format = current.map_or(&default, |(_, f)| f);
        if c == craft_wordmodel::para::OBJ {
            if !deleted && let Some(object) = p.objects.get(object_i) {
                push_piece(out, &object.plain_text().chars().map(|c| if is_break(c) { '\n' } else { c }).collect::<String>(), format);
            }
            object_i = object_i.saturating_add(1);
        } else if !deleted {
            push_piece(out, if is_break(c) { "\n" } else { c.encode_utf8(&mut buf) }, format);
        }
    }
}

/// Put the runs' character formats on a cell whose text was built from plain strings, from the
/// same text in pieces. Only a layout that covers the text exactly is used.
fn format_cell(text: &mut Story, pieces: &CellPieces) {
    let mut runs: Vec<CharRun> = Vec::new();
    for (s, format) in pieces {
        match runs.last_mut() {
            Some(last) if last.format == *format => last.len += s.len(),
            _ => runs.push(CharRun { len: s.len(), format: format.clone() }),
        }
    }
    if !runs.is_empty() && runs.iter().map(|r| r.len).sum::<usize>() == text.text.len() {
        text.chars = runs;
    }
}

fn word_text(c: char) -> char {
    use craft_wordmodel::para::{COLUMN_BREAK, LINE_BREAK, PAGE_BREAK};
    match c {
        LINE_BREAK => designcraft_doc::FORCED_LINE_BREAK,
        PAGE_BREAK => designcraft_doc::PAGE_BREAK,
        COLUMN_BREAK => designcraft_doc::COLUMN_BREAK,
        c => c,
    }
}

/// What the document was read from: it names the file in the warnings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Word,
    Markdown,
    Html,
}

struct ImportContext<'a> {
    doc: &'a craft_wordmodel::Document,
    names: &'a HashMap<String, String>,
    resolved: &'a ResolvedStyles,
    default_para: String,
    warned_objects: bool,
    /// A link's address was left out.
    lost_links: bool,
    source: Source,
    notes_done: HashSet<u32>,
    note_bytes: usize,
    warnings: Vec<String>,
    numbering: NumberingState,
    /// The footnote whose text is being imported: its own `w:footnoteRef` mark reads as a
    /// reference to itself, and the footnote's number is drawn by the footnote options instead.
    note: Option<u32>,
    /// List numbering in footnote text, kept apart from the body's so a list in a footnote
    /// doesn't move the body's numbers.
    note_numbering: NumberingState,
    /// Character styles of the footnotes' own number marks: imported, though the marks
    /// themselves aren't (the footnote options draw the number). No footnote option applies a
    /// style to the footnote's number yet, so the style is only made available.
    note_mark_styles: HashSet<String>,
}

/// Footnote `id`'s text with its paragraph styles and character formats, as the body is
/// imported. A footnote holding a table keeps the plain text it had before (tables in footnotes
/// are not composed).
fn note_story(ctx: &mut ImportContext<'_>, id: u32) -> Story {
    let Some(part) = ctx.doc.parts.get(&id) else { return Story::with_text(StoryId(0), "", ParaFormat::default()) };
    if part.blocks.iter().any(|b| matches!(b.as_ref(), Block::Table(_))) {
        note_cell_links(ctx, &part.blocks);
        return Story::with_text(StoryId(0), &plain_blocks(&part.blocks), ParaFormat::default());
    }
    let mut note = Story::new(StoryId(0));
    let outer = ctx.note.replace(id);
    std::mem::swap(&mut ctx.numbering, &mut ctx.note_numbering);
    // Word's numbers go on from one footnote to the next, but each footnote is composed on its
    // own, with its list counters from the start: a list that goes on gets its Start At.
    ctx.numbering.model_counter = ListCounter::default();
    append_blocks(ctx, &part.blocks, &mut note);
    std::mem::swap(&mut ctx.numbering, &mut ctx.note_numbering);
    ctx.note = outer;
    note
}

/// Note the link targets in `p`: its text comes in, but stories have no place for them yet. A
/// link inside a Word file itself (a table of contents) is not one to report; in copied HTML a
/// `#` link points into the page it came from, which the paste does not bring, so it is.
fn note_links(ctx: &mut ImportContext<'_>, p: &Paragraph) {
    let html = ctx.source == Source::Html;
    ctx.lost_links |= p
        .runs
        .iter()
        .any(|r| r.len > 0 && r.props.del.is_none() && r.props.link.as_deref().is_some_and(|l| !l.is_empty() && (html || !l.starts_with('#'))));
}

/// [`note_links`] for every paragraph of `blocks`, which come in as plain text.
fn note_cell_links(ctx: &mut ImportContext<'_>, blocks: &[std::sync::Arc<Block>]) {
    for block in blocks {
        match block.as_ref() {
            Block::Para(p) => note_links(ctx, p),
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| note_cell_links(ctx, &c.blocks)),
        }
    }
}

fn append_paragraph(ctx: &mut ImportContext<'_>, p: &Paragraph, st: &mut Story) {
    let para_at = st.len();
    note_links(ctx, p);
    let style = p.props.style.as_ref().and_then(|id| ctx.names.get(id)).cloned().unwrap_or_else(|| ctx.default_para.clone());

    let mut attrs = para_attrs(&p.props);
    let num_ref = match p.props.numbering {
        Some(n) if n.num == 0 => None,
        Some(n) => Some(n),
        None => p.props.style.as_deref().and_then(|id| style_numbering(id, ctx.doc)),
    };
    let model = ctx.numbering.model_counter.clone();
    let list_attrs = num_ref.and_then(|nr| ctx.numbering.next_para(nr, ctx.doc));
    let listed = list_attrs.is_some();
    // A paragraph outside a list leaves the model's count, as composition carries a list on past it.
    if let Some(la) = list_attrs {
        let direct = attrs;
        attrs = la;
        attrs.merge(&direct);
    }
    // craft-docx calls the default paragraph style Normal. [Basic Paragraph] has none of its properties.
    let id = p.props.style.as_deref().filter(|id| ctx.names.contains_key(*id)).unwrap_or("Normal");
    let unstyled = WordParaProps::default();
    let word = ctx.resolved.get(id).unwrap_or(&unstyled);
    let rtl = p.props.bidi.or(word.bidi) == Some(true);
    turn_sides(&mut attrs, rtl, if style == BASIC_PARAGRAPH { &unstyled } else { word });

    st.format_paras(para_at..para_at, |fmt| *fmt = ParaFormat { style: style.clone(), para: attrs.clone(), ..Default::default() });

    let mut object_i = 0usize;
    let mut last_format: Option<CharFormat> = None;
    let mut chunk = String::new();
    let flush = |st: &mut Story, fmt: &mut Option<CharFormat>, text: &mut String| {
        if !text.is_empty() {
            st.insert_with(st.len(), text, fmt.clone().unwrap_or_default());
            text.clear();
        }
    };
    // One cursor over the runs, as characters come in order: a lookup from the first run for each
    // character makes a paragraph that changes format every few characters quadratic to import.
    let mut run_i = 0usize;
    let mut run_start = 0usize;
    for (at, c) in p.text.char_indices() {
        while let Some(r) = p.runs.get(run_i)
            && at >= run_start.saturating_add(r.len)
        {
            run_start = run_start.saturating_add(r.len);
            run_i = run_i.saturating_add(1);
        }
        let run = p.runs.get(run_i);

        if run.is_some_and(|r| r.props.del.is_some()) {
            if c == craft_wordmodel::para::OBJ {
                object_i = object_i.saturating_add(1);
            }
            continue;
        }

        let fmt = run.map(|r| char_format(&r.props, ctx.names)).unwrap_or_default();
        if last_format.as_ref().is_some_and(|prev| prev != &fmt) {
            flush(st, &mut last_format, &mut chunk);
        }
        last_format = Some(fmt);
        if c == craft_wordmodel::para::OBJ {
            flush(st, &mut last_format, &mut chunk);
            if let Some(object) = p.objects.get(object_i) {
                match object {
                    // The footnote's own number mark, in its text: the footnote options number it.
                    InlineObject::NoteRef { kind: NoteKind::Footnote, id, .. } if ctx.note == Some(*id) => {
                        if let Some(f) = &last_format {
                            ctx.note_mark_styles.insert(f.style.clone());
                        }
                    }
                    InlineObject::NoteRef { kind: NoteKind::Footnote, id, .. } => {
                        let mut text = None;
                        if ctx.note.is_some() {
                            // A reference inside a footnote is left out, as before: Word doesn't
                            // make them, and our footnotes don't nest.
                        } else if ctx.notes_done.contains(id) {
                            add_warning(
                                &mut ctx.warnings,
                                format!("Footnote {id} is referenced more than once in the Word file: the text is kept at its first reference."),
                            );
                        } else {
                            // Importing the footnote moves its lists on and notes its number
                            // mark's style; a footnote past the budget is left empty, so it
                            // must leave none of that behind.
                            let before = (
                                ctx.note_numbering.clone(),
                                ctx.note_mark_styles.clone(),
                                (ctx.warned_objects, ctx.lost_links),
                                ctx.warnings.clone(),
                            );
                            let note = note_story(ctx, *id);
                            if ctx.note_bytes.saturating_add(note.text.len()) > MAX_NOTE_BYTES {
                                (ctx.note_numbering, ctx.note_mark_styles, (ctx.warned_objects, ctx.lost_links), ctx.warnings) = before;
                                add_warning(
                                    &mut ctx.warnings,
                                    format!(
                                        "The Word file's footnotes are longer than {} MB: the rest were imported empty.",
                                        MAX_NOTE_BYTES / (1 << 20)
                                    ),
                                );
                            } else {
                                ctx.notes_done.insert(*id);
                                ctx.note_bytes = ctx.note_bytes.saturating_add(note.text.len());
                                text = Some(note);
                            }
                        }
                        if ctx.note.is_none() {
                            let at = st.len();
                            if let Some(nid) = st.insert_note(at, "", ParaFormat::default())
                                && let Some(text) = text
                                && let Some(note) = st.notes.iter_mut().find(|n| n.id == nid)
                            {
                                std::sync::Arc::make_mut(note).text = text;
                            }
                            // The reference keeps its own run's formatting (Word's Footnote
                            // Reference style), not the text's before it.
                            let fmt = last_format.clone().unwrap_or_default();
                            st.format_chars(at..st.len(), |f| *f = fmt.clone());
                        }
                    }
                    InlineObject::NoteRef { .. } => {
                        ctx.warned_objects = true;
                        // In a footnote's text it is left out: our footnotes don't nest.
                        if ctx.note.is_none() {
                            let _ = st.insert_note(st.len(), "", ParaFormat::default());
                        }
                    }
                    other => {
                        let text = other.plain_text();
                        if text.is_empty() {
                            // Bookmarks and other zero-width markers lose nothing.
                            if !other.is_marker() {
                                ctx.warned_objects = true;
                            }
                        } else {
                            st.insert_with(st.len(), text, last_format.clone().unwrap_or_default());
                        }
                    }
                }
            } else {
                ctx.warned_objects = true;
            }
            object_i = object_i.saturating_add(1);
        } else if ctx.note.is_some() && matches!(c, craft_wordmodel::para::PAGE_BREAK | craft_wordmodel::para::COLUMN_BREAK) {
            // A footnote is set in one frame: a page or column break there becomes a forced line
            // break, so the text after it stays in the same paragraph (and the same numbered item,
            // as in Word).
            chunk.push(designcraft_doc::FORCED_LINE_BREAK);
        } else {
            chunk.push(word_text(c));
        }
    }
    flush(st, &mut last_format, &mut chunk);
    if listed {
        // Word gives a list item one number past the breaks inside it. The story ends the paragraph
        // at each break, so the parts after one carry on the item's text without a label.
        let ends: Vec<usize> = st.text[para_at..]
            .char_indices()
            .map(|(i, c)| (para_at + i + c.len_utf8(), c))
            .filter(|&(end, c)| designcraft_doc::is_break_char(c) && end < st.len())
            .map(|(end, _)| end)
            .collect();
        for &end in ends.iter().rev() {
            st.insert(end, "\n");
            st.format_paras(end + 1..end + 1, |fmt| {
                fmt.para.list_type = Some(ListType::None);
                fmt.para.first_line_indent = Some(0.0);
            });
        }
    }
    if st.len() == para_at {
        // Composition never numbers an empty paragraph, whether it stays empty or the next
        // paragraph or a table takes its place: the model takes its number back.
        ctx.numbering.model_counter = model;
    }
}

/// Whether a paragraph in `blocks` (or in a table nested in them) holds an object that has no text
/// and is not a zero-width marker.
fn blocks_lose_objects(blocks: &[std::sync::Arc<Block>]) -> bool {
    blocks.iter().any(|b| match b.as_ref() {
        Block::Para(p) => p.objects.iter().any(|o| !o.is_marker() && o.plain_text().is_empty()),
        Block::Table(t) => t.rows.iter().any(|r| r.cells.iter().any(|c| blocks_lose_objects(&c.blocks))),
    })
}

fn append_blocks(ctx: &mut ImportContext<'_>, blocks: &[std::sync::Arc<Block>], st: &mut Story) {
    let mut first = st.is_empty();
    // Whether the last paragraph added no text. In a footnote an empty paragraph still gets its
    // own line, as the plain-text import gave it (the body still loses it: #3778).
    let mut was_empty = false;
    for block in blocks {
        match block.as_ref() {
            Block::Para(p) => {
                if !first && (!st.text.ends_with('\n') || (was_empty && ctx.note.is_some())) {
                    st.insert(st.len(), "\n");
                }
                first = false;
                let before = st.len();
                append_paragraph(ctx, p, st);
                was_empty = st.len() == before;
            }
            Block::Table(table) => {
                // A cell's pictures and other objects have no text: they are lost like the body's.
                if table.rows.iter().any(|r| r.cells.iter().any(|c| blocks_lose_objects(&c.blocks))) {
                    ctx.warned_objects = true;
                }
                if !table.rows.is_empty() {
                    let id = st.tables.keys().next_back().copied().unwrap_or(0).saturating_add(1);
                    // The cells' text comes in, but not their link addresses.
                    table.rows.iter().flat_map(|r| &r.cells).for_each(|c| note_cell_links(ctx, &c.blocks));
                    let t = doc_table(ctx, table, id);
                    st.insert_table(st.len(), t);
                    first = st.text.ends_with('\n');
                    was_empty = false;
                }
            }
        }
    }
}

/// A span is the file's claim: capped so one row can't ask for more columns than a table has.
fn span(c: &craft_wordmodel::Cell) -> usize {
    (c.props.span.max(1) as usize).min(MAX_TABLE_COLS)
}

/// The rows and columns [`doc_table`] gives a Word-model table, clamped as [`Table::new`] clamps them.
fn table_size(table: &craft_wordmodel::Table) -> (usize, usize) {
    let width = table.rows.iter().map(|r| r.cells.iter().map(span).fold(0, usize::saturating_add)).max().unwrap_or(1);
    clamped_size(table.rows.len(), width)
}

/// The cells the tables in `body` become, counted before any is built: only the body's own tables
/// are built ([`append_blocks`]); a table in a cell or a note comes in as its text.
pub(crate) fn body_table_cells(body: &[std::sync::Arc<Block>]) -> usize {
    body.iter()
        .filter_map(|b| match b.as_ref() {
            Block::Table(t) if !t.rows.is_empty() => {
                let (r, c) = table_size(t);
                Some(r.saturating_mul(c))
            }
            _ => None,
        })
        .fold(0, usize::saturating_add)
}

/// Set the right-to-left paragraphs of a cell holding `blocks` right to left, with the alignment
/// that goes with it. `table` is the table style's paragraph formatting. Cells take no other
/// paragraph formatting yet. The text of a nested table is left as it is.
fn direct_cell(text: &mut Story, blocks: &[std::sync::Arc<Block>], styles: &StyleSheet, table: Option<&WordParaProps>) {
    let mut paras = text.paras.iter_mut();
    for block in blocks {
        // The lines the block became in the cell's text.
        let lines = 1 + plain_blocks(std::slice::from_ref(block)).matches('\n').count();
        let p = match block.as_ref() {
            Block::Para(p) => p,
            Block::Table(t) => {
                paras.by_ref().take(if t.rows.is_empty() { 0 } else { lines }).for_each(drop);
                continue;
            }
        };
        let word = styles.resolve_para_in(&p.props, table);
        let mut attrs = para_attrs(&WordParaProps { align: Some(word.align), ..Default::default() });
        turn_sides(&mut attrs, word.bidi, &WordParaProps::default());
        for format in paras.by_ref().take(lines).filter(|_| word.bidi) {
            format.para = attrs.clone();
        }
    }
}

/// A Word-model table as a document table: each cell sits at its grid column (after the columns
/// the cells before it in its row span), and horizontal spans and vertical merges become merged
/// cells. The size is clamped as [`Table::new`] clamps it.
fn doc_table(ctx: &ImportContext<'_>, table: &craft_wordmodel::Table, id: u64) -> Table {
    let (nrows, ncols) = table_size(table);
    // For each kept row and grid column, the source cell that starts there.
    let starts: Vec<Vec<Option<&craft_wordmodel::Cell>>> = table
        .rows
        .iter()
        .take(nrows)
        .map(|row| {
            let mut at = vec![None; ncols];
            let mut g = 0usize;
            for cell in &row.cells {
                if let Some(slot) = at.get_mut(g) {
                    *slot = Some(cell);
                }
                g = g.saturating_add(span(cell));
            }
            at
        })
        .collect();
    // The cell a vertical merge continues holds no text of its own.
    let owns = |c: &craft_wordmodel::Cell| c.props.vmerge != VMerge::Continue;
    let grid: Vec<Vec<String>> =
        starts.iter().map(|row| row.iter().map(|c| c.filter(|&c| owns(c)).map(|c| plain_blocks(&c.blocks)).unwrap_or_default()).collect()).collect();
    let mut t = Table::from_strings(id, &grid, 300.0, &ParaFormat::default(), &CharFormat::default());
    if table.props.bidi_visual {
        t.options.direction = designcraft_doc::TextDirection::RightToLeft;
    }
    let table_style = table.props.style.as_deref().and_then(|id| ctx.doc.styles.table_style(id));
    let word_cols = table.cols();
    // The same cells' runs, to put their character formats back.
    for (r, row) in starts.iter().enumerate() {
        for (g, cell) in row.iter().enumerate() {
            let Some(cell) = cell.filter(|&c| owns(c)) else { continue };
            let mut pieces = CellPieces::new();
            plain_pieces(&cell.blocks, ctx.names, &mut pieces);
            if let Some(target) = t.cell_mut(r, g) {
                format_cell(&mut target.text, &pieces);
                // The style's regions the cell is in (first row, last column), the strongest last.
                let para = table_style.as_ref().map(|style| {
                    let bands = (style.parts.band_size.unwrap_or(0), style.parts.col_band_size.unwrap_or(0));
                    let at = (table.rows[r].first_grid() + g, span(cell), word_cols);
                    let regions = PartSet::of_cell(&table.props.look, bands, (r, table.rows.len()), at);
                    let align = regions.iter().filter_map(|part| style.parts.regions.get(&part)?.align).last();
                    WordParaProps { align: align.or(style.para.align), ..style.para.clone() }
                });
                direct_cell(&mut target.text, &cell.blocks, &ctx.doc.styles, para.as_ref());
            }
        }
    }
    // Merged cells, set in one pass (one `Table::merge` per region rescans the whole grid). A
    // region stops at a position an earlier one took, so merges from a malformed file can't overlap.
    let (nrows, ncols) = (starts.len().min(t.nrows()), ncols.min(t.ncols()));
    let mut taken = vec![false; nrows * ncols];
    for r in 0..nrows {
        for g in 0..ncols {
            let Some(cell) = starts[r][g].filter(|&c| owns(c)) else { continue };
            if taken[r * ncols + g] {
                continue;
            }
            let free = |rr: usize, cc: usize| !taken[rr * ncols + cc];
            let cols = (g..(g + span(cell)).min(ncols)).take_while(|&cc| free(r, cc)).count().max(1);
            let mut rows = 1;
            if cell.props.vmerge == VMerge::Restart {
                while r + rows < nrows && starts[r + rows][g].is_some_and(|c| !owns(c)) && (g..g + cols).all(|cc| free(r + rows, cc)) {
                    rows += 1;
                }
            }
            for rr in r..r + rows {
                for cc in g..g + cols {
                    taken[rr * ncols + cc] = true;
                }
            }
            if (rows, cols) != (1, 1)
                && let Some(owner) = t.cell_mut(r, g)
            {
                (owner.row_span, owner.col_span) = (rows as u32, cols as u32);
            }
        }
    }
    t
}

pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    let doc = craft_docx::read(bytes).map_err(|e| ImportError::Corrupt(e.to_string()))?;
    Ok(import_document(&doc))
}

/// A craft-wordmodel document (read from Word, or from Markdown by craft-markdown) as a story with
/// its styles.
pub(crate) fn import_document(doc: &craft_wordmodel::Document) -> Imported {
    import_document_from(doc, Source::Word)
}

/// [`import_document`] for a document read from `source`.
pub(crate) fn import_document_from(doc: &craft_wordmodel::Document, source: Source) -> Imported {
    let (mut para_styles, mut char_styles, names, resolved) = style_records(&doc.styles);
    let builtin_styles = craft_wordmodel::styles::StyleSheet::builtin();
    let is_default_stylesheet = doc.styles.as_ref() == &builtin_styles;
    let is_explicit = |s: &craft_wordmodel::styles::Style| {
        if is_default_stylesheet {
            return false;
        }
        if s.id == "Normal" && builtin_styles.get("Normal") == Some(s) {
            return doc.styles.styles.first().is_some_and(|first| first.id == "Normal");
        }
        builtin_styles.get(&s.id).is_none_or(|b| b != s)
    };
    let default_para = doc
        .styles
        .styles
        .iter()
        .filter(|s| is_explicit(s))
        .find(|s| s.kind == StyleKind::Paragraph && s.default)
        .or_else(|| doc.styles.styles.iter().filter(|s| is_explicit(s)).find(|s| s.kind == StyleKind::Paragraph && s.id == "Normal"))
        .and_then(|s| names.get(&s.id))
        .cloned()
        .unwrap_or_else(|| BASIC_PARAGRAPH.into());
    let mut story = Story::new(StoryId(0));
    let mut ctx = ImportContext {
        doc,
        names: &names,
        resolved: &resolved,
        default_para,
        warned_objects: false,
        lost_links: false,
        source,
        notes_done: HashSet::new(),
        note_bytes: 0,
        warnings: Vec::new(),
        numbering: NumberingState::default(),
        note: None,
        note_numbering: NumberingState::default(),
        note_mark_styles: HashSet::new(),
    };
    append_blocks(&mut ctx, &doc.body, &mut story);
    story.end_paragraphs_at_breaks();
    if ctx.warned_objects {
        let message = match ctx.source {
            Source::Word => "Images, drawings and endnotes in the Word file were not imported (place them separately).",
            Source::Markdown => "Embedded images in the Markdown file were not imported (place them separately).",
            Source::Html => "Images in the copied HTML were not imported (place them separately).",
        };
        add_warning(&mut ctx.warnings, message.into());
    }
    // Markdown reports its links itself (`markdown::import`).
    if ctx.lost_links && ctx.source != Source::Markdown {
        add_warning(&mut ctx.warnings, "Links came in as their text: their addresses were not imported.".into());
    }
    // Styles used in the body and in its footnotes, and on the footnotes' number marks.
    let stories = || std::iter::once(&story).chain(story.notes.iter().map(|n| &n.text));
    let used_p: HashSet<String> = stories().flat_map(|s| s.paras.iter().map(|p| p.style.clone())).collect();
    let mut used_c: HashSet<String> = HashSet::new();
    // Every story's runs, the cells of its tables (and of tables in notes) too.
    story.for_each_text_mut(&mut |s| used_c.extend(s.runs().map(|(_, f)| f.style.clone())));
    used_c.extend(std::mem::take(&mut ctx.note_mark_styles));
    let keep = |list: &mut Vec<ImportedStyle>, used: &HashSet<String>| {
        let mut want = used.clone();
        let mut todo: Vec<String> = used.iter().cloned().collect();
        while let Some(name) = todo.pop() {
            for base in list.iter().filter(|s| s.name == name).filter_map(|s| s.based_on.as_ref()) {
                if want.insert(base.clone()) {
                    todo.push(base.clone());
                }
            }
        }
        list.retain(|s| want.contains(&s.name));
    };
    keep(&mut para_styles, &used_p);
    keep(&mut char_styles, &used_c);
    let default_para = (ctx.default_para != BASIC_PARAGRAPH).then(|| ctx.default_para.clone());
    Imported { story, para_styles, char_styles, default_para, warnings: ctx.warnings, pictures: vec![], colors: vec![] }
}

fn add_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.contains(&message) || warnings.len() > MAX_WARNINGS {
        return;
    }
    if warnings.len() == MAX_WARNINGS {
        warnings.push(format!("The Word file has more than {MAX_WARNINGS} kinds of problem: the rest are not listed."));
    } else {
        warnings.push(message);
    }
}

#[cfg(test)]
mod tests;
