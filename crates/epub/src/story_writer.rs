use std::collections::BTreeSet;
use std::sync::Arc;

use designcraft_doc::generated::{ListLabels, MAX_GENERATED_BYTES, StoryXrefs, XrefTargets, within};
use designcraft_doc::numbering::ListCounters;
use designcraft_doc::{ANCHOR_MARK, AssetId, ListType, XREF_MARK};

use super::chapters::{CHAPTER_MARK, heading_level, starts_chapter};
use super::css::{char_classes, export_mapping, override_css, para_classes};
use super::html::asset_path;
use super::markup::{safe_mime, story_markup, xml_attr, xml_text};
use super::*;

/// Closes the open list, if any.
fn close_list(list: &mut Option<&str>, out: &mut String) {
    if let Some(l) = list.take() {
        let _ = writeln!(out, "</{}>", l.split(' ').next().unwrap_or(l));
    }
}

/// Closes the open preformatted block and list, if any.
fn close_blocks(list: &mut Option<&str>, pre: &mut Option<(String, bool)>, out: &mut String) {
    if pre.take().is_some() {
        out.push_str("</pre>\n");
    }
    close_list(list, out);
}

/// Nesting limit for stories inside stories (table cells, footnotes, tables in cells), so a deeply
/// nested or cyclic document can't recurse without bound.
const MAX_DEPTH: usize = 8;

/// The table anchored in `pf` if its anchor run is visible (neither hidden nor deleted).
fn visible_table<'a>(
    doc: &Document,
    st: &'a Story,
    pf: &story::ParaFormat,
    base: &CharProps,
    r: &std::ops::Range<usize>,
    text: &str,
) -> Option<&'a Table> {
    pf.table
        .and_then(|id| st.tables.get(&id).map(std::sync::Arc::as_ref))
        .filter(|_| text.find(story::TABLE_ANCHOR).is_some_and(|at| !doc.hides_run(base, st.char_format_of(r.start + at))))
}

/// For each paragraph of `st`, the table it is a caption of when that table is written here: the
/// paragraph is in the run flagged `caption_of` beside the table's visible anchor, on the side the
/// table's options name. Also the last caption paragraph of each table with a caption after it.
fn caption_runs(doc: &Document, st: &Story, ranges: &[std::ops::Range<usize>]) -> (Vec<Option<u64>>, BTreeMap<u64, usize>) {
    let mut of = vec![None; st.paras.len()];
    let mut last_after = BTreeMap::new();
    for (r, pf) in ranges.iter().zip(&st.paras) {
        let Some(text) = st.text.get(r.clone()) else { continue };
        let base = doc.styles.resolve_para(pf).1;
        let Some(t) = visible_table(doc, st, pf, &base, r, text) else { continue };
        let run = st.caption_paras(t.id);
        if t.options.caption_position == designcraft_doc::CaptionPosition::After
            && let Some(&last) = run.iter().max()
        {
            last_after.insert(t.id, last);
        }
        for i in run {
            if let Some(slot) = of.get_mut(i) {
                *slot = Some(t.id);
            }
        }
    }
    (of, last_after)
}

/// How a paragraph with export tag `tag` writes its list `label`: the `ol`/`ul` it belongs to, the
/// label as text when a browser wouldn't draw it by itself, and its number when it reads as a
/// browser's own "1." ("01." is not one: a browser would write "1.").
fn list_form<'l>(tag: &str, list_type: ListType, label: Option<&'l str>) -> (Option<&'static str>, Option<&'l str>, Option<u32>) {
    let number = label.and_then(|l| {
        let digits = l.trim_end().strip_suffix('.')?;
        digits.parse::<u32>().ok().filter(|n| n.to_string() == digits)
    });
    let drawn = tag == "li"
        && match list_type {
            ListType::Numbers => number.is_some(),
            ListType::Bullets => label.is_some_and(|l| l.trim_end() == "\u{2022}"),
            ListType::None => false,
        };
    let as_text = label.filter(|_| !drawn);
    let list_tag = (tag == "li").then_some(match list_type {
        ListType::Numbers if as_text.is_none() => "ol",
        ListType::Numbers => "ol style=\"list-style:none\"",
        ListType::Bullets if as_text.is_none() => "ul",
        ListType::Bullets | ListType::None => "ul style=\"list-style:none\"",
    });
    (list_tag, as_text, number)
}

/// Writes stories with their tables and notes, numbering notes across the stories of one export.
pub(crate) struct StoryWriter<'a, 'f> {
    doc: &'a Document,
    pc: BTreeMap<&'a str, String>,
    cc: BTreeMap<&'a str, String>,
    /// EPUB structural semantics (`epub:type`); plain HTML doesn't declare the namespace.
    epub: bool,
    /// Notes written so far, for unique element ids.
    footnote_ids: u32,
    endnote_ids: u32,
    /// Number shown on the next footnote and endnote of the current story.
    next_footnote: u32,
    next_endnote: u32,
    /// Where footnote and endnote numbering starts in each story, built once per export.
    starts: designcraft_doc::numbering::NumberStarts,
    /// Endnotes met so far: (number, list item markup).
    endnotes: Vec<(u32, String)>,
    /// Names each packaged file (a package path, or a data URI for single-file HTML). Without
    /// it, anchored objects are left out.
    img_src: Option<&'f dyn Fn(&str, &str, &[u8]) -> String>,
    /// Images, video and sound met so far, by package name.
    pub(crate) images: BTreeMap<String, (&'a str, &'a [u8])>,
    /// Asset names of the images written without alt text (decorative).
    pub(crate) no_alt: Vec<String>,
    /// Prefix of the `id`s the current story's headings get (`{prefix}-p{paragraph index}`, the
    /// targets of the table of contents); only top-level paragraphs get one.
    heading_ids: Option<String>,
    /// Where EPUB content files start (see [`starts_chapter`]).
    pub(crate) split: EpubSplit,
    /// Per story (by address): the byte offsets of its footnote and endnote references, so a note's
    /// index is a search, not a count over the text before it.
    note_refs: std::collections::HashMap<usize, (Vec<usize>, Vec<usize>)>,
    /// Bytes of variable values, list labels and cross-references still allowed into the output
    /// (see [`MAX_GENERATED_BYTES`]).
    generated_bytes: usize,
    /// The cross-reference destinations read so far.
    targets: XrefTargets<'a>,
    /// Where the named lists of the table cell written next start (its host story's counters).
    cell_lists: Option<Arc<ListCounters>>,
    /// Whether the markup written next inherits a right-to-left direction (it is inside a
    /// right-to-left table), so left-to-right content must say so.
    rtl_context: bool,
    /// The hyperlinks on the stories' text.
    pub(crate) links: super::text_links::Links,
}

impl<'a, 'f> StoryWriter<'a, 'f> {
    pub(crate) fn new(doc: &'a Document, epub: bool, img_src: Option<&'f dyn Fn(&str, &str, &[u8]) -> String>) -> Self {
        StoryWriter {
            doc,
            pc: para_classes(&doc.styles),
            cc: char_classes(&doc.styles),
            epub,
            footnote_ids: 0,
            endnote_ids: 0,
            next_footnote: 1,
            next_endnote: 1,
            starts: doc.number_starts(),
            endnotes: Vec::new(),
            img_src,
            images: BTreeMap::new(),
            no_alt: Vec::new(),
            heading_ids: None,
            split: doc.settings.epub_split.clone(),
            note_refs: std::collections::HashMap::new(),
            generated_bytes: MAX_GENERATED_BYTES,
            targets: XrefTargets::new(doc),
            cell_lists: None,
            rtl_context: false,
            links: Default::default(),
        }
    }

    /// Index of the footnote (or endnote) whose reference is at byte `pos` of `st`
    /// (`Story::notes_before` / `endnotes_before`, from offsets found once per story).
    fn note_index(&mut self, st: &Story, pos: usize, endnote: bool) -> usize {
        let (foot, end) = self.note_refs.entry(std::ptr::from_ref(st) as usize).or_insert_with(|| {
            let at = |c: char| st.text.match_indices(c).map(|(i, _)| i).collect::<Vec<_>>();
            (at(FOOTNOTE_REF), at(ENDNOTE_REF))
        });
        let list = if endnote { end } else { foot };
        list.partition_point(|&p| p < pos)
    }

    fn epub_type(&self, t: &str) -> String {
        if self.epub { format!(" epub:type=\"{t}\"") } else { String::new() }
    }

    /// One document story: paragraphs, tables, and each footnote after the paragraph that refers
    /// to it.
    pub(crate) fn story(&mut self, sid: StoryId, heading_ids: Option<&str>) -> String {
        let Some(st) = self.doc.story(sid) else { return String::new() };
        self.heading_ids = heading_ids.map(str::to_string);
        self.next_footnote = self.starts.footnote(sid);
        self.next_endnote = self.starts.endnote(sid);
        let mut out = String::new();
        self.paragraphs(st, 0, "", &mut out);
        out
    }

    /// `st`'s paragraphs. `lead` (a note's number) starts the first paragraph.
    ///
    /// Consecutive `li` paragraphs share one list (`ol` for a numbered style, `ul` for a bulleted
    /// one, an unmarked `ul` when the style has no list type of its own, e.g. typed bullets), and
    /// a list paragraph without an export tag is an `li` too. A number or bullet a browser
    /// wouldn't draw by itself is written as text. Consecutive `pre` paragraphs of one style one block, their lines separated by newlines.
    fn paragraphs(&mut self, st: &Story, depth: usize, lead: &str, out: &mut String) {
        let doc = self.doc;
        let mut lead = lead;
        let mut list: Option<&str> = None;
        let mut pre: Option<(String, bool)> = None;
        let runs: Vec<(std::ops::Range<usize>, &story::CharFormat)> = st.runs().collect();
        let ranges = st.para_ranges();
        let mut labels = ListLabels::new(doc, st, &ranges);
        if let Some(counters) = self.cell_lists.take() {
            labels = labels.starting_from(&counters);
        }
        let xrefs = StoryXrefs::new(st);
        // Caption paragraphs are written inside their table's `caption`, not at their story place.
        // Past the nesting limit tables are left out, so their captions stay ordinary paragraphs.
        let (caption_of, last_after) = if depth < MAX_DEPTH { caption_runs(doc, st, &ranges) } else { (vec![None; st.paras.len()], BTreeMap::new()) };
        let mut caption = String::new();
        let mut in_caption = false;
        // A table with a caption after it waits for its caption paragraphs, its rows already
        // written so notes in its cells number before the caption's.
        let mut waiting: Option<(&Table, Option<String>)> = None;
        // The number the browser gives the next item of the open `ol`.
        let mut next_value = 1u32;
        for (pi, (r, pf)) in ranges.iter().cloned().zip(&st.paras).enumerate() {
            // Counted for every paragraph, written or not.
            let starts = &self.starts;
            let label = labels.next(pi, &r, true, &move || starts);
            let Some(text) = st.text.get(r.clone()) else { continue };
            let base = doc.styles.resolve_para(pf).1;
            // A table whose anchor is hidden or deleted is off the page, so it stays out.
            let table = visible_table(doc, st, pf, &base, &r, text);
            let only_table = table.is_some() && text.chars().all(|c| c == story::TABLE_ANCHOR || c.is_whitespace());
            let cap_table = caption_of.get(pi).copied().flatten();
            // Lists and preformatted blocks stay inside or outside the caption they started in.
            if cap_table.is_some() != in_caption {
                close_blocks(&mut list, &mut pre, if in_caption { &mut caption } else { &mut *out });
                in_caption = cap_table.is_some();
            }
            if !only_table || !lead.is_empty() {
                let out: &mut String = if in_caption { &mut caption } else { &mut *out };
                // Export Tagging: the style's element and class.
                let (tag, class) = export_mapping(&doc.styles, &pf.style, false, &self.pc);
                let label = label.map(|l| within(l, &mut self.generated_bytes)).filter(|l| !l.is_empty());
                let untagged = doc.styles.export_tag(&pf.style, false).is_none_or(|e| e.tag.is_empty());
                let tag = if untagged && label.is_some() { "li" } else { tag };
                let props = doc.styles.resolve_para(pf).0;
                let rtl = props.direction == designcraft_doc::TextDirection::RightToLeft;
                // Chapter files start only at top-level paragraphs, after any open list or
                // preformatted block is closed, so each file stays balanced.
                if depth == 0 && !in_caption && self.heading_ids.is_some() && starts_chapter(&self.split, &doc.styles, &pf.style) {
                    close_blocks(&mut list, &mut pre, out);
                    out.push_str(CHAPTER_MARK);
                }
                let continues_pre = tag == "pre" && pre.as_ref() == Some(&(class.clone(), rtl));
                if !continues_pre && pre.take().is_some() {
                    out.push_str("</pre>\n");
                }
                let (list_tag, as_text, number) = list_form(tag, props.list_type, label.as_deref());
                if list != list_tag {
                    close_list(&mut list, out);
                    if let Some(l) = list_tag {
                        let _ = writeln!(out, "<{l}>");
                    }
                    list = list_tag;
                    next_value = 1;
                }
                if continues_pre {
                    out.push('\n');
                } else {
                    let id = match &self.heading_ids {
                        Some(prefix) if depth == 0 && heading_level(tag).is_some() => format!(" id=\"{prefix}-p{pi}\""),
                        _ => String::new(),
                    };
                    let mut value = String::new();
                    if list_tag == Some("ol") {
                        let n = number.unwrap_or(next_value);
                        if n != next_value {
                            value = format!(" value=\"{n}\"");
                        }
                        next_value = n.saturating_add(1);
                    }
                    // A caption is inside its table's element and inherits its direction.
                    let inherited = match cap_table {
                        Some(tid) => st.tables.get(&tid).is_some_and(|t| t.options.direction == designcraft_doc::TextDirection::RightToLeft),
                        None => self.rtl_context,
                    };
                    let _ = write!(out, "<{tag}{id} class=\"{}\"{}{value}>", xml_attr(&class), dir_attr(rtl, inherited));
                }
                out.push_str(lead);
                if let Some(l) = as_text {
                    out.push_str(&xml_text(l));
                }
                if lead.is_empty() && text.trim().is_empty() {
                    out.push_str("&#160;");
                }
                lead = "";
                let mut after = String::new();
                if !only_table {
                    self.runs(st, &runs, &xrefs, r, &base, depth, out, &mut after);
                }
                if tag == "pre" {
                    // Closed when the next paragraph isn't a line of the same block.
                    pre = Some((class, rtl));
                } else {
                    let _ = writeln!(out, "</{tag}>");
                }
                // Footnotes follow the paragraph outside any list or preformatted block.
                if !after.is_empty() {
                    close_blocks(&mut list, &mut pre, out);
                    out.push_str(&after);
                }
            }
            if let Some(t) = table
                && depth < MAX_DEPTH
            {
                close_blocks(&mut list, &mut pre, out);
                let rows = self.table_rows(t, labels.cell_starts(t.id), depth + 1);
                if last_after.contains_key(&t.id) {
                    waiting = Some((t, rows));
                } else {
                    write_table(t, &std::mem::take(&mut caption), rows.as_deref(), self.rtl_context, out);
                }
            }
            if waiting.as_ref().is_some_and(|(t, _)| cap_table == Some(t.id) && last_after.get(&t.id) == Some(&pi))
                && let Some((t, rows)) = waiting.take()
            {
                close_blocks(&mut list, &mut pre, &mut caption);
                in_caption = false;
                write_table(t, &std::mem::take(&mut caption), rows.as_deref(), self.rtl_context, out);
            }
        }
        close_blocks(&mut list, &mut pre, if in_caption { &mut caption } else { &mut *out });
        if let Some((t, rows)) = waiting {
            write_table(t, &std::mem::take(&mut caption), rows.as_deref(), self.rtl_context, out);
        }
    }

    /// The markup for one run's text `raw` (starting at byte `a` of the story): anchored objects
    /// and notes where their marks are.
    fn run_markup(&mut self, st: &Story, xrefs: &StoryXrefs, raw: &str, a: usize, depth: usize, after: &mut String) -> String {
        let doc = self.doc;
        let mut t = String::new();
        let mut seg_start = 0;
        // Index of the next anchored object: marks count from the story start, as
        // `Story::object_at` counts them (counted once, at the run's first mark).
        let mut mark: Option<usize> = None;
        for (i, c) in raw.char_indices() {
            // Links lead to anchors in a story's own text, not to those of its cells and notes.
            if c == ANCHOR_MARK
                && depth == 0
                && let Some(target) = self.links.anchor_target(st.id, a + i)
            {
                t.push_str(&run_text(doc, raw.get(seg_start..i).unwrap_or_default(), &mut self.generated_bytes));
                seg_start = i + c.len_utf8();
                t.push_str(&target);
                continue;
            }
            if c != FOOTNOTE_REF && c != ENDNOTE_REF && c != OBJECT_MARK && c != XREF_MARK {
                continue;
            }
            t.push_str(&run_text(doc, raw.get(seg_start..i).unwrap_or_default(), &mut self.generated_bytes));
            seg_start = i + c.len_utf8();
            if c == OBJECT_MARK {
                let k = mark.unwrap_or_else(|| st.text.get(..a).map_or(0, |t| t.matches(OBJECT_MARK).count()));
                mark = Some(k.saturating_add(1));
                if let Some(o) = st.objects.get(k) {
                    t.push_str(&self.object(o));
                }
            } else if c == XREF_MARK {
                let starts = &self.starts;
                t.push_str(&story_markup(&xrefs.shown(&self.targets, a + i, &move || starts, &mut self.generated_bytes)));
            } else if depth < MAX_DEPTH {
                if c == FOOTNOTE_REF {
                    self.footnote(st, a + i, depth, &mut t, after);
                } else {
                    self.endnote(st, a + i, depth, &mut t);
                }
            }
        }
        t.push_str(&run_text(doc, raw.get(seg_start..).unwrap_or_default(), &mut self.generated_bytes));
        t
    }

    /// The runs of paragraph `para` of `st` (`runs`: the story's, collected once; `base`: the
    /// paragraph's base character attributes); footnotes go to `after`.
    #[allow(clippy::too_many_arguments)]
    fn runs(
        &mut self,
        st: &Story,
        runs: &[(std::ops::Range<usize>, &story::CharFormat)],
        xrefs: &StoryXrefs,
        para: std::ops::Range<usize>,
        base: &designcraft_doc::CharProps,
        depth: usize,
        out: &mut String,
        after: &mut String,
    ) {
        let doc = self.doc;
        // The hyperlink whose `<a>` is open: it goes around the runs, and ends with the paragraph.
        let mut open = None;
        let first = runs.partition_point(|(rr, _)| rr.end <= para.start);
        for (rr, f) in runs.iter().skip(first).take_while(|(rr, _)| rr.start < para.end).map(|(rr, f)| (rr.clone(), *f)) {
            let a = rr.start.max(para.start);
            let b = rr.end.min(para.end);
            if a >= b {
                continue;
            }
            // Hidden conditional text (the styles' conditions included) and deletions aren't exported.
            if doc.hides_run(base, f) {
                continue;
            }
            let (ctag, cls) = if f.style != story::NO_CHAR_STYLE {
                let (tag, class) = export_mapping(&doc.styles, &f.style, true, &self.cc);
                (tag, format!(" class=\"{}\"", xml_attr(&class)))
            } else {
                ("span", String::new())
            };
            let style = override_css(doc, &f.style, &f.over);
            let style_attr = if style.is_empty() { String::new() } else { format!(" style=\"{}\"", xml_attr(&style)) };
            // Hyperlinks are on a story's own text, not on that of its cells and notes.
            let pieces = if depth == 0 { self.links.pieces(st, a..b) } else { vec![(a..b, None)] };
            for (piece, link) in pieces {
                let Some(raw) = st.text.get(piece.clone()) else { continue };
                let t = self.run_markup(st, xrefs, raw, piece.start, depth, after);
                self.links.switch(st.id, &mut open, link, &t, out);
                if cls.is_empty() && style_attr.is_empty() {
                    out.push_str(&t);
                } else {
                    let _ = write!(out, "<{ctag}{cls}{style_attr}>{t}</{ctag}>");
                }
            }
        }
        self.links.switch(st.id, &mut open, None, "", out);
    }

    /// An anchored object where it is anchored: its graphics in the text, an above-line object as
    /// a block of its own. Anchored text frames are left out.
    fn object(&mut self, o: &AnchoredObject) -> String {
        let mut out = String::new();
        o.item.walk(&mut |it| {
            if let Some((markup, _)) = self.graphic(it) {
                out.push_str(&markup);
            }
        });
        match &o.position {
            AnchorPosition::AboveLine { align, .. } if !out.is_empty() => {
                let align = match align {
                    designcraft_doc::anchored::AnchorAlign::Left => "left",
                    designcraft_doc::anchored::AnchorAlign::Center => "center",
                    designcraft_doc::anchored::AnchorAlign::Right => "right",
                };
                format!("<span class=\"anchored\" style=\"display:block;text-align:{align}\">{out}</span>")
            }
            _ => out,
        }
    }

    /// The markup for one graphic item: an `<img>`, or an HTML5 player for video and sound (with
    /// `true`), its file registered in `images`. `None` for an item that isn't a graphic, whose
    /// asset has no data, or when the writer names no files.
    pub(crate) fn graphic(&mut self, it: &Item) -> Option<(String, bool)> {
        let img_src = self.img_src?;
        let doc = self.doc;
        let Content::Graphic(g) = &it.content else { return None };
        let a = doc.assets.get(&g.asset)?;
        // Linked bytes aren't read here: the graphic is left out like one without data.
        let data = a.data.embedded_bytes()?.as_slice();
        if data.is_empty() {
            return None;
        }
        let mime = safe_mime(&a.mime);
        // Video and sound: an HTML5 player (with the poster, when there is one).
        if let Some(kind) = designcraft_doc::media_kind(mime) {
            let name = asset_path("media", a, mime);
            self.images.insert(name.clone(), (mime, data));
            let m = it.media.clone().unwrap_or_default();
            let mut attrs = String::new();
            for (on, attr) in [(m.controls, " controls=\"controls\""), (m.play_on_page_load, " autoplay=\"autoplay\""), (m.looping, " loop=\"loop\"")]
            {
                if on {
                    attrs.push_str(attr);
                }
            }
            if let Some(pa) = m.poster.and_then(|p| doc.assets.get(&p))
                && let Some(poster) = pa.data.embedded_bytes()
            {
                let poster_mime = safe_mime(&pa.mime);
                let pn = asset_path("images", pa, poster_mime);
                self.images.insert(pn.clone(), (poster_mime, poster.as_slice()));
                if kind == "video" {
                    attrs.push_str(&format!(" poster=\"{}\"", xml_attr(&img_src(&pn, poster_mime, poster))));
                }
            }
            let markup = format!("<{kind} src=\"{}\"{attrs}>{}</{kind}>", xml_attr(&img_src(&name, mime, data)), xml_text(&a.name));
            return Some((markup, true));
        }
        let name = asset_path("images", a, mime);
        self.images.insert(name.clone(), (mime, data));
        // Alt text from Object Export Options; without one the image counts as decorative
        // (`alt=""`): a file name read aloud helps nobody.
        if it.alt_text.trim().is_empty() {
            self.no_alt.push(a.name.clone());
        }
        Some((format!("<img src=\"{}\" alt=\"{}\"/>", xml_attr(&img_src(&name, mime, data)), xml_attr(&it.alt_text)), false))
    }

    /// The footnote whose reference is at byte `pos` of `st`: a note reference in `out`, the note
    /// itself in `after`.
    fn footnote(&mut self, st: &Story, pos: usize, depth: usize, out: &mut String, after: &mut String) {
        let k = self.note_index(st, pos, false);
        let Some(note) = st.notes.get(k) else { return };
        let doc = self.doc;
        let o = &doc.footnote_options;
        let n = self.next_footnote;
        self.next_footnote = n.saturating_add(1);
        self.footnote_ids = self.footnote_ids.saturating_add(1);
        let id = self.footnote_ids;
        let _ = write!(
            out,
            "<sup><a{} role=\"doc-noteref\" id=\"fnref-{id}\" href=\"#fn-{id}\">{}</a></sup>",
            self.epub_type("noteref"),
            xml_text(&o.label(n, false))
        );
        let lead = format!("<a href=\"#fnref-{id}\">{}</a> ", xml_text(&o.label(n, true)));
        let mut body = String::new();
        self.paragraphs(&note.text, depth + 1, &lead, &mut body);
        let _ = write!(after, "<aside{} role=\"doc-footnote\" id=\"fn-{id}\">\n{body}</aside>\n", self.epub_type("footnote"));
    }

    /// The endnote whose reference is at byte `pos` of `st`: a note reference in `out`; the note
    /// joins the endnotes section.
    fn endnote(&mut self, st: &Story, pos: usize, depth: usize, out: &mut String) {
        let k = self.note_index(st, pos, true);
        let Some(note) = st.endnotes.get(k) else { return };
        let n = self.next_endnote;
        self.next_endnote = n.saturating_add(1);
        self.endnote_ids = self.endnote_ids.saturating_add(1);
        let id = self.endnote_ids;
        let label = xml_text(&self.doc.endnote_options.label(n));
        let _ = write!(out, "<sup><a{} role=\"doc-noteref\" id=\"enref-{id}\" href=\"#en-{id}\">{label}</a></sup>", self.epub_type("noteref"));
        let mut body = String::new();
        self.paragraphs(&note.text, depth + 1, &format!("<a href=\"#enref-{id}\">{label}</a> "), &mut body);
        let item = format!("<li{} id=\"en-{id}\">\n{body}</li>\n", self.epub_type("endnote"));
        self.endnotes.push((n, item));
    }

    /// The endnotes met so far, in number order, as one section (empty when there are none).
    pub(crate) fn endnotes_section(&mut self) -> String {
        if self.endnotes.is_empty() {
            return String::new();
        }
        self.endnotes.sort_by_key(|(n, _)| *n);
        let doc = self.doc;
        let o = &doc.endnote_options;
        let mut out = format!("<section{} role=\"doc-endnotes\" id=\"endnotes\">\n", self.epub_type("endnotes"));
        if !o.heading.trim().is_empty() {
            let (tag, class) = export_mapping(&doc.styles, &o.heading_style, false, &self.pc);
            let _ = writeln!(out, "<{tag} class=\"{}\">{}</{tag}>", xml_attr(&class), xml_text(&o.heading));
        }
        out.push_str("<ol style=\"list-style: none; padding-left: 0\">\n");
        for (_, item) in &self.endnotes {
            out.push_str(item);
        }
        out.push_str("</ol>\n</section>\n");
        out
    }

    /// One table cell with its row and column spans, as `th` (with its `scope`) or `td`.
    fn table_cell(&mut self, text: &Story, (cell_tag, scope): (&str, Option<&str>), (rs, cs): (usize, usize), depth: usize, out: &mut String) {
        let _ = write!(out, "<{cell_tag}");
        if let Some(scope) = scope {
            let _ = write!(out, " scope=\"{scope}\"");
        }
        if rs > 1 {
            let _ = write!(out, " rowspan=\"{rs}\"");
        }
        if cs > 1 {
            let _ = write!(out, " colspan=\"{cs}\"");
        }
        out.push('>');
        self.paragraphs(text, depth, "", out);
        let _ = writeln!(out, "</{cell_tag}>");
    }

    /// A table's rows (see [`write_table`]): header rows as `thead` of column headers, footer rows
    /// as `tfoot`, cells of header columns in the body and footer as row headers, merged cells as
    /// row and column spans (kept within their row group). `None` for a malformed table.
    fn table_rows(&mut self, t: &Table, cell_lists: &[Option<Arc<ListCounters>>], depth: usize) -> Option<String> {
        let (nr, nc) = (t.nrows(), t.ncols());
        if nr.checked_mul(nc) != Some(t.cells.len()) {
            return None;
        }
        let mut out = String::new();
        let out = &mut out;
        let (h, f) = (t.header_rows(), t.footer_rows());
        let body_end = nr.saturating_sub(f).max(h);
        let mut covered = vec![false; t.cells.len()];
        // Header columns are the physically leftmost or rightmost ones; in a right-to-left table the
        // physical left holds the last logical columns.
        let header_cols = (t.options.header_cols as usize).min(nc);
        let rtl = t.options.direction == designcraft_doc::TextDirection::RightToLeft;
        // The cells inherit the table element's direction.
        let outer = std::mem::replace(&mut self.rtl_context, rtl);
        let at_start = (t.options.header_cols_side == designcraft_doc::HeaderSide::Left) != rtl;
        let row_header = |c: usize| if at_start { c < header_cols } else { c >= nc - header_cols };
        for (rows, group, head) in [(0..h, "thead", true), (h..body_end, "tbody", false), (body_end..nr, "tfoot", false)] {
            if rows.is_empty() {
                continue;
            }
            let _ = writeln!(out, "<{group}>");
            for r in rows.clone() {
                out.push_str("<tr>");
                for c in 0..nc {
                    let i = r * nc + c;
                    if covered.get(i).copied().unwrap_or(true) {
                        continue;
                    }
                    let Some(cell) = t.cells.get(i) else { continue };
                    let rs = (cell.row_span.max(1) as usize).min(rows.end - r);
                    let cs = (cell.col_span.max(1) as usize).min(nc - c);
                    for rr in r..r + rs {
                        for cc in c..c + cs {
                            if let Some(slot) = covered.get_mut(rr * nc + cc) {
                                *slot = true;
                            }
                        }
                    }
                    let tag = if head {
                        ("th", Some("col"))
                    } else if row_header(c) {
                        ("th", Some("row"))
                    } else {
                        ("td", None)
                    };
                    // The cell's named lists number on from the host story's.
                    self.cell_lists = cell_lists.get(i).cloned().flatten();
                    self.table_cell(&cell.text, tag, (rs, cs), depth, out);
                }
                out.push_str("</tr>\n");
            }
            let _ = writeln!(out, "</{group}>");
        }
        self.rtl_context = outer;
        Some(std::mem::take(out))
    }
}

/// Table `t` with its `rows` ([`StoryWriter::table_rows`]; nothing for `None`) and `caption` (its
/// caption paragraphs' markup), on the side its options name. A right-to-left table says so, so
/// its first logical column is drawn on the right, where its header columns expect it; so does a
/// left-to-right one inside a right-to-left table (`rtl_context`), which would inherit that.
fn write_table(t: &Table, caption: &str, rows: Option<&str>, rtl_context: bool, out: &mut String) {
    let Some(rows) = rows else { return };
    let dir = dir_attr(t.options.direction == designcraft_doc::TextDirection::RightToLeft, rtl_context);
    let _ = writeln!(out, "<table{dir}>");
    if !caption.is_empty() {
        let side = if t.options.caption_position == designcraft_doc::CaptionPosition::After { " style=\"caption-side:bottom\"" } else { "" };
        let _ = writeln!(out, "<caption{side}>{caption}</caption>");
    }
    out.push_str(rows);
    out.push_str("</table>\n");
}

/// The `dir` attribute of an element whose direction is right to left (`rtl`) or not, inside one
/// that is (`inherited`) or not. Right to left is always written, so markup moved out of its
/// context (an endnote written at the end) keeps it.
fn dir_attr(rtl: bool, inherited: bool) -> &'static str {
    match (rtl, inherited) {
        (true, _) => " dir=\"rtl\"",
        (false, true) => " dir=\"ltr\"",
        (false, false) => "",
    }
}

/// Run text with variables replaced by their values; `left` is what the export may still write
/// of them (a value that doesn't fit is left out).
fn run_text(doc: &Document, raw: &str, left: &mut usize) -> String {
    if raw.chars().any(|c| designcraft_doc::vars::var_index(c).is_some()) {
        let sub: String = raw
            .chars()
            .map(|c| match designcraft_doc::vars::var_index(c) {
                Some(i) => {
                    let v = doc.variable_value(i, None).unwrap_or_default();
                    if v.len() > *left {
                        return String::new();
                    }
                    *left -= v.len();
                    v
                }
                None => c.to_string(),
            })
            .collect();
        story_markup(&sub)
    } else {
        story_markup(raw)
    }
}

/// One story as XHTML: paragraphs, tables, and each footnote after the paragraph that refers to
/// it. Endnote references link to the endnotes section that the full export ends with.
pub fn story_html(doc: &Document, sid: StoryId) -> String {
    let mut writer = StoryWriter::new(doc, true, None);
    writer.links = super::text_links::Links::new(doc, &[Block::Story(sid)], false);
    writer.story(sid, None)
}

/// Assets [`StoryWriter::graphic`] reads for `it`: its graphic asset and a media frame's poster.
pub(crate) fn collect_graphic_assets(doc: &Document, it: &Item, out: &mut BTreeSet<AssetId>) {
    let Content::Graphic(g) = &it.content else { return };
    let Some(a) = doc.assets.get(&g.asset) else { return };
    out.insert(g.asset);
    if designcraft_doc::media_kind(safe_mime(&a.mime)).is_some()
        && let Some(poster) = it.media.as_ref().and_then(|m| m.poster)
        && doc.assets.contains_key(&poster)
    {
        out.insert(poster);
    }
}

/// Assets a story's exported content reads: visible anchored objects, and recursively its visible
/// tables, footnotes and endnotes up to [`MAX_DEPTH`].
pub(crate) fn collect_story_assets(doc: &Document, st: &Story, depth: usize, out: &mut BTreeSet<AssetId>) {
    if st.objects.is_empty() && st.tables.is_empty() && st.notes.is_empty() && st.endnotes.is_empty() {
        return;
    }
    let marks = |c: char| -> Vec<usize> { st.text.match_indices(c).map(|(i, _)| i).collect() };
    let obj_marks = if st.objects.is_empty() { Vec::new() } else { marks(OBJECT_MARK) };
    let foot_refs = if depth < MAX_DEPTH && !st.notes.is_empty() { marks(FOOTNOTE_REF) } else { Vec::new() };
    let end_refs = if depth < MAX_DEPTH && !st.endnotes.is_empty() { marks(ENDNOTE_REF) } else { Vec::new() };
    let runs: Vec<(std::ops::Range<usize>, &story::CharFormat)> =
        if !obj_marks.is_empty() || !foot_refs.is_empty() || !end_refs.is_empty() { st.runs().collect() } else { Vec::new() };
    for (r, pf) in st.para_ranges().into_iter().zip(&st.paras) {
        let Some(text) = st.text.get(r.clone()) else { continue };
        let base = doc.styles.resolve_para(pf).1;
        let table = visible_table(doc, st, pf, &base, &r, text);
        let only_table = table.is_some() && text.chars().all(|c| c == story::TABLE_ANCHOR || c.is_whitespace());
        if !only_table && !runs.is_empty() {
            let first = runs.partition_point(|(rr, _)| rr.end <= r.start);
            for (rr, f) in runs.iter().skip(first).take_while(|(rr, _)| rr.start < r.end) {
                let a = rr.start.max(r.start);
                let b = rr.end.min(r.end);
                if a >= b || doc.hides_run(&base, f) {
                    continue;
                }
                let Some(raw) = st.text.get(a..b) else { continue };
                for (i, c) in raw.char_indices() {
                    if c == OBJECT_MARK {
                        let k = obj_marks.partition_point(|&p| p < a + i);
                        if let Some(o) = st.objects.get(k) {
                            o.item.walk(&mut |it| collect_graphic_assets(doc, it, out));
                        }
                    } else if depth < MAX_DEPTH && c == FOOTNOTE_REF {
                        let k = foot_refs.partition_point(|&p| p < a + i);
                        if let Some(note) = st.notes.get(k) {
                            collect_story_assets(doc, &note.text, depth + 1, out);
                        }
                    } else if depth < MAX_DEPTH && c == ENDNOTE_REF {
                        let k = end_refs.partition_point(|&p| p < a + i);
                        if let Some(note) = st.endnotes.get(k) {
                            collect_story_assets(doc, &note.text, depth + 1, out);
                        }
                    }
                }
            }
        }
        if let Some(t) = table
            && depth < MAX_DEPTH
        {
            collect_table_assets(doc, t, depth + 1, out);
        }
    }
}

fn collect_table_assets(doc: &Document, t: &Table, depth: usize, out: &mut BTreeSet<AssetId>) {
    let (nr, nc) = (t.nrows(), t.ncols());
    if nr.checked_mul(nc) != Some(t.cells.len()) {
        return;
    }
    let (h, f) = (t.header_rows(), t.footer_rows());
    let body_end = nr.saturating_sub(f).max(h);
    let mut covered = vec![false; t.cells.len()];
    for rows in [0..h, h..body_end, body_end..nr] {
        for r in rows.clone() {
            for c in 0..nc {
                let i = r * nc + c;
                if covered.get(i).copied().unwrap_or(true) {
                    continue;
                }
                let Some(cell) = t.cells.get(i) else { continue };
                let rs = (cell.row_span.max(1) as usize).min(rows.end.saturating_sub(r));
                let cs = (cell.col_span.max(1) as usize).min(nc.saturating_sub(c));
                for rr in r..r.saturating_add(rs) {
                    for cc in c..c.saturating_add(cs) {
                        if let Some(slot) = covered.get_mut(rr * nc + cc) {
                            *slot = true;
                        }
                    }
                }
                collect_story_assets(doc, &cell.text, depth, out);
            }
        }
    }
}
