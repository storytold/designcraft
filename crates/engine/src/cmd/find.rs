//! Edit → Find/Change: plain text and GREP (regular expressions) with InDesign's metacharacters,
//! a Find Format and a Change Format, scoped to the document, a story or the selection.

use std::ops::Range;
use std::sync::{Arc, Weak};

use designcraft_compose::grep::{ClipText, Expanded, Grep, GrepError, GrepOptions, Kept, Replacement};
use designcraft_doc::story::floor_char_boundary;
use designcraft_doc::{CellAddr, Document, Selection, Story, StoryId, Styles, TextSel};
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, cmd, has_doc, str_param};
use crate::{DocState, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "find.objects", "Find Object", [], None,
        "{fill?, stroke?: swatch, strokeWeight?, opacity? (0–1), kind?: text|graphic|shape|line|group, layer?, label?, objectStyle?: object style name, attrs?: {path: value} (dotted paths into the object's saved fields under fill, stroke, corners, opacity, blend, effects, wrap or nonprinting, such as stroke.type.kind, stroke.tint, corners.corners.0.shape, wrap.mode, effects.dropShadow.distance; short forms stroke.kind, corners.shape and corners.size; a path holds when the object already has that value; an unknown root or path, or a value its field can't take, is an error), effectsOn?: {dropShadow|innerShadow|outerGlow|innerGlow|bevel|satin|basicFeather|directionalFeather|gradientFeather: bool} (on or off; an absent or null effect is ignored; basicFeather is on while effects.feather is above 0), select?: bool (default true)} → {ids} — Find/Change › Object, through the document (spreads, then parent spreads, nested objects included)",
        has_doc, |s, p| {
            s.reset_find_scope();
            let select = objects::bool_param(p, "select", "find.objects")?.unwrap_or(true);
            let ids = objects::Criteria::parse(&s.doc()?.doc, p, "find.objects")?.find(&s.doc()?.doc);
            if select && !ids.is_empty() {
                let st = s.doc_mut()?;
                st.selection = designcraft_doc::Selection::items(ids.clone());
                st.bump_revision();
            }
            Ok(json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
        }),
        cmd!(
            "find.changeObjects",
            "Change All (Object)",
            [],
            None,
            "{…the criteria of find.objects, selected?: bool (Change: only the selected objects that meet the criteria), change: {fill?, stroke?, strokeWeight?, opacity?, attrs?: {path: value} (the paths of find.objects' attrs, set in key order and clamped to what the field's own commands take: opacities and tints 0–1, stroke weights 0–1000 pt (strokeWeight too), sizes and distances 0 or more; a swatch path must name a swatch of the document), effectsOn?: {effect: bool} (the effects of find.objects' effectsOn, switched after attrs; basicFeather false sets effects.feather to 0, basicFeather true needs effects.feather above 0 in the same attrs)}} → {changed} — all changes are one undo step; an error changes nothing",
            has_doc,
            |s, p| {
                const ID: &str = "find.changeObjects";
                s.reset_find_scope();
                let st = s.doc()?;
                let d = &st.doc;
                let crit = objects::Criteria::parse(d, p, ID)?;
                let change = objects::Change::parse(d, p.get("change").unwrap_or(&Value::Null), ID)?;
                let selected = objects::bool_param(p, "selected", ID).map(|v| v.unwrap_or(false))?;
                let mut changed = Vec::new();
                for sp in d.spreads.iter().chain(d.parents.iter()) {
                    for top in &sp.items {
                        let mut err = None;
                        top.walk(&mut |it| {
                            if err.is_none() && crit.matches(it) && (!selected || st.selection.items.contains(&it.id)) {
                                match change.apply(d, it, ID) {
                                    Ok(new) => changed.push(new),
                                    Err(e) => err = Some(e),
                                }
                            }
                        });
                        if let Some(e) = err {
                            return Err(e);
                        }
                    }
                }
                if changed.is_empty() {
                    return Ok(json!({"changed": 0}));
                }
                let n = changed.len();
                s.edit(move |d, _| {
                    for new in &changed {
                        if let Some(it) = d.item_mut(new.id) {
                            objects::copy_changed(new, it);
                        }
                    }
                    Ok(json!({"changed": n}))
                })
            }
        ),
        cmd!(noundo "find.nextObject", "Find Next (Object)", [], None,
        "{…the criteria of find.objects} → {id} or null — selects the first object that meets the criteria after the selected object, in find.objects' order; with no selection, or one that isn't a single object of that order, from the beginning; null after the last (no wrap)",
        has_doc, |s, p| {
            s.reset_find_scope();
            let st = s.doc()?;
            let order = objects::Criteria::parse(&st.doc, p, "find.nextObject")?.walk(&st.doc);
            let start = match st.selection.items.as_slice() {
                [one] => order.iter().position(|(id, _)| id == one).map_or(0, |k| k + 1),
                _ => 0,
            };
            let Some(id) = order.get(start..).unwrap_or_default().iter().find_map(|(id, ok)| ok.then_some(*id)) else {
                return Ok(Value::Null);
            };
            let st = s.doc_mut()?;
            st.selection = designcraft_doc::Selection::items(vec![id]);
            st.bump_revision();
            Ok(json!({"id": id.0}))
        }),
        cmd!(query "find.find", "Find", ["Edit", "Find/Change"], None,
            "{find (Text tab: ^p paragraph return, ^b standard return, ^n forced line break, ^t tab, ^^ literal caret, ^9 any digit, ^$ any letter, ^? any character but a paragraph end, ^w one space or tab, `\"` and `'` any double or single quote, `^\"` and `^'` only the straight one, ^s nonbreaking space, ^S fixed-width nonbreaking space, `^(` ideographic space, ^5 Japanese bullet, ^K any kanji, ^F footnote reference, ^I index marker, ^a anchored object, ^# any page number, ^v any text variable, ^Y ^Z running headers, ^u custom text, ^T last page number, ^H chapter number, ^l file name, ^O ^o ^D creation, modification and output date, ^ before another character is literal; GREP: regular expressions with \\r, \\n, \\t, the same letters after ~ (`~\"` and `~'` only the straight mark), POSIX classes including [[:control:]] and [[:unicode:]], and glyph sets [[=e=]]), grep?: bool, caseSensitive?: bool (default: true with grep, else false), wholeWord?: bool, scope?: document|story|selection|allDocuments (every open document), story?, findFormat?: {charStyle?, paraStyle?, chars?: resolved character attributes} (Find Format: only text with it all through; with an empty find, each stretch of text with it), glyph?: {family, style, char?|unicode? (\"U+20AC\", \"20AC\" or a number)|gid?} (Find/Change › Glyph: that one character, case-sensitive, set in that font family and style; find, grep, caseSensitive, wholeWord and findFormat are then ignored), change?|first?|found?|attrs?|charStyle?|paraStyle?|changeGlyph?|clipboard?: ignored (find.change takes them; one request serves all three Find/Change commands)} → matches [{story, start, end, text, cell?: {table, row, col}, document?: index of the open document (allDocuments)}] (document scope also searches table cells and footnotes; start/end then index the cell's or footnote's text; a footnote match has cell {table: 18446744073709551615, row: footnote id, col: 0})",
            has_doc, find),
        cmd!(
            "find.change",
            "Change All",
            ["Edit", "Find/Change"],
            None,
            "{find (Text tab: ^p paragraph return, ^b standard return, ^n forced line break, ^t tab, ^^ literal caret, ^9 any digit, ^$ any letter, ^? any character but a paragraph end, ^w one space or tab, `\"` and `'` any double or single quote, `^\"` and `^'` only the straight one, ^s nonbreaking space, ^S fixed-width nonbreaking space, `^(` ideographic space, ^5 Japanese bullet, ^K any kanji, ^F footnote reference, ^I index marker, ^a anchored object, ^# any page number, ^v any text variable, ^Y ^Z running headers, ^u custom text, ^T last page number, ^H chapter number, ^l file name, ^O ^o ^D creation, modification and output date, ^ before another character is literal; GREP: regular expressions with \\r, \\n, \\t, the same letters after ~ (`~\"` and `~'` only the straight mark), POSIX classes including [[:control:]] and [[:unicode:]], and glyph sets [[=e=]]), change (Text-tab ^ codes, or GREP \\r, \\n, \\t, ~ codes, $0–$9 and case modifiers \\u next character uppercase, \\l lowercase, \\U … \\E and \\L … \\E; ^c or ~c the clipboard with its formatting, ^C or ~C without; a code only Find what takes, such as ^9, ^v or ~F, is an error; a footnote reference, anchored object, note, table anchor or variable marker goes in only kept from the match through a group, once and in order, and stays where it is with what it carries (a table anchor in a paragraph of its own: text next to it starts a new one, and a return that gives it its paragraph stays); a match that is only a table (its anchor, or an edge of its paragraph such as ^ or $) is skipped unless the Change only formats; one in change's own text or from a group outside the match is an error, and the clipboard text leaves markers out), grep?, caseSensitive?, wholeWord?, scope?: document|story|selection|allDocuments (Change All in every open document with a match, one undo step each; the active document stays active; first stops after the first document with a change; with found, the active document's selection), story?, findFormat?: {charStyle?, paraStyle?, chars?: resolved character attributes} (Find Format: only text with it all through; with an empty find, each stretch of text with it), first?: bool (change only the first match), found?: bool (Change: only the text Find Next found, while it is selected and still a match; it stays selected, and Find Next goes on after it in the same domain), attrs?: {character attributes applied to changed text}, charStyle?: a character style applied to it, paraStyle?: a paragraph style applied to its paragraphs, glyph?: {family, style, char?|unicode? (\"U+20AC\", \"20AC\" or a number)|gid?} (Find/Change › Glyph: that one character, case-sensitive, set in that font family and style; find, grep, caseSensitive, wholeWord and findFormat are then ignored), changeGlyph?: {family, style, char?|unicode?|gid?} (required with glyph: each match becomes this character set in this family and style; change, attrs, charStyle and paraStyle are then ignored; a story marker character in glyph or changeGlyph is an error), clipboard?: string (the system clipboard's text, empty when it holds none, as for edit.paste: ^c inserts the formatted copy made here while this is still its text, else this text; ^C inserts this text, else the copy's plain text)} → {count, tablesSkipped?: n (matches skipped because they are only a table), returnsKept?: n (matches left as they were because their return gives a table its own paragraph, or because a copied table would part a table from its caption; neither is in count), clipboardObjectsLeftOut?: true (anchored objects, notes, tables or text anchors in the copy were left out), tablesAsText?: n and warnings (the copy went into type on a path with n tables as their text)} — attrs, charStyle and paraStyle are the Change Format: with one and an empty change, the found text stays and is only formatted; with no find, change is literal text",
            has_doc,
            change
        ),
        cmd!(noundo "find.next", "Find Next", ["Edit"], Some("Cmd+Alt+F"), "{find (Text tab: ^p paragraph return, ^b standard return, ^n forced line break, ^t tab, ^^ literal caret, ^9 any digit, ^$ any letter, ^? any character but a paragraph end, ^w one space or tab, `\"` and `'` any double or single quote, `^\"` and `^'` only the straight one, ^s nonbreaking space, ^S fixed-width nonbreaking space, `^(` ideographic space, ^5 Japanese bullet, ^K any kanji, ^F footnote reference, ^I index marker, ^a anchored object, ^# any page number, ^v any text variable, ^Y ^Z running headers, ^u custom text, ^T last page number, ^H chapter number, ^l file name, ^O ^o ^D creation, modification and output date, ^ before another character is literal; GREP: regular expressions with \\r, \\n, \\t, the same letters after ~ (`~\"` and `~'` only the straight mark), POSIX classes including [[:control:]] and [[:unicode:]], and glyph sets [[=e=]]), grep?, caseSensitive?, wholeWord?, scope?: document|story|selection|allDocuments (every open document), story?, findFormat?: {charStyle?, paraStyle?, chars?: resolved character attributes} (Find Format: only text with it all through; with an empty find, each stretch of text with it), glyph?: {family, style, char?|unicode? (\"U+20AC\", \"20AC\" or a number)|gid?} (Find/Change › Glyph: that one character, case-sensitive, set in that font family and style; find, grep, caseSensitive, wholeWord and findFormat are then ignored), change?|first?|found?|attrs?|charStyle?|paraStyle?|changeGlyph?|clipboard?: ignored (find.change takes them; one request serves all three Find/Change commands)} — Selection starts at its original beginning; later calls advance within the scope; with allDocuments, when the active document is searched through, the next open document with a match becomes active and is searched from its start, and the result gains document; null after the last", has_doc, find_next),
    ]
}

/// The scopes of a Text, GREP or Glyph search.
const SCOPES: [&str; 4] = ["document", "story", "selection", "allDocuments"];

/// Refuses a Text, GREP or Glyph request whose params have the wrong type, before the readers
/// below fall back to a default: a dropped `scope`, `story`, `wholeWord` or `caseSensitive` widens
/// a Change, and a `change` that isn't text deletes what it finds. Null is absent. Run first by
/// `find.find`, `find.next` and `find.change` (`change`: also the keys only a Change reads); the
/// keys a glyph search ignores are not checked.
fn check_params(p: &Value, cmd: &str, change: bool) -> Result<()> {
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let glyph = glyph::requested(p);
    if !glyph {
        for key in ["grep", "caseSensitive", "wholeWord"] {
            objects::bool_param(p, key, cmd)?;
        }
    }
    let texts: &[&str] = match (glyph, change) {
        (false, false) => &["find"],
        (false, true) => &["find", "change", "charStyle", "paraStyle", "clipboard"],
        (true, false) => &[],
        (true, true) => &["clipboard"],
    };
    for &key in texts {
        if let Some(v) = given(key).filter(|v| !v.is_string()) {
            return Err(bad(cmd, format!("`{key}` is text (a string), not {v}")));
        }
    }
    if change
        && !glyph
        && let Some(v) = given("attrs").filter(|v| !v.is_object())
    {
        return Err(bad(cmd, format!("`attrs` is an object of character attributes, not {v}")));
    }
    if let Some(v) = given("scope").filter(|v| !v.as_str().is_some_and(|s| SCOPES.contains(&s))) {
        return Err(bad(cmd, format!("`scope` is one of {}, not {v}", SCOPES.join(", "))));
    }
    if let Some(v) = given("story").filter(|v| v.as_u64().is_none()) {
        return Err(bad(cmd, format!("`story` is a story id (a whole number), not {v}")));
    }
    Ok(())
}

/// `caseSensitive` as asked; unsaid, a GREP search minds case and a text search does not.
fn case_sensitive(p: &Value) -> bool {
    bool_or(p, "caseSensitive", bool_or(p, "grep", false))
}

/// The search pattern in `doc`: GREP (in the documents' dialect, see `designcraft_compose::grep`)
/// or Text-tab text with `^` codes. Variable codes find `doc`'s variables.
fn build(p: &Value, doc: &Document) -> Result<Grep> {
    let f = str_param(p, "find").ok_or_else(|| bad("find", "missing `find`"))?;
    if f.is_empty() {
        return Err(bad("find", "empty search"));
    }
    let opts = GrepOptions { case_insensitive: !case_sensitive(p), multi_line: true, whole_word: bool_or(p, "wholeWord", false) };
    let env = designcraft_compose::grep::GrepEnv::for_document(doc);
    let re = if bool_or(p, "grep", false) { Grep::with_env(f, opts, &env) } else { Grep::text(f, opts, &env) };
    re.map_err(|e| bad("find", e))
}

/// Find/Change's Find Format: the text a search finds must have it all through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FindFormat {
    char_style: Option<String>,
    para_style: Option<String>,
    /// Resolved character attributes, as `type.selectionAttrs` reports them.
    chars: serde_json::Map<String, Value>,
}

impl FindFormat {
    fn from_params(p: &Value) -> Result<Option<Self>> {
        let Some(f) = p.get("findFormat").filter(|f| !f.is_null()) else { return Ok(None) };
        let o = f.as_object().ok_or_else(|| bad("find", "`findFormat` is an object"))?;
        // A style is named; a null asks for none. Any other value is refused rather than
        // searched without.
        let name = |k: &str| match o.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(n)) => Ok(Some(n.clone())),
            Some(v) => Err(bad("find", format!("findFormat: `{k}` is a style name, not {v}"))),
        };
        let chars = match o.get("chars") {
            None | Some(Value::Null) => None,
            Some(Value::Object(m)) => Some(m),
            Some(v) => return Err(bad("find", format!("findFormat: `chars` is an object of character attributes, not {v}"))),
        };
        // Only attributes text has, kept as the document writes them: `font_style` and
        // `fontStyle`, or 12 and 12.0, then find the same text. A null asks for nothing.
        let mut known = designcraft_doc::CharAttrs::default();
        for (k, v) in chars.into_iter().flatten() {
            known.set_json(k, v).map_err(|e| bad("find", format!("findFormat: {e}")))?;
        }
        let chars = match serde_json::to_value(&known) {
            Ok(Value::Object(m)) => m,
            _ => serde_json::Map::new(),
        };
        let f = Self { char_style: name("charStyle")?, para_style: name("paraStyle")?, chars };
        Ok((f != Self::default()).then_some(f))
    }

    /// Styles the document doesn't have are refused, as `find.change` refuses them.
    fn check(&self, styles: &Styles) -> Result<()> {
        if let Some(n) = self.char_style.as_ref().filter(|n| styles.char_style(n).is_none()) {
            return Err(bad("find", format!("no character style `{n}`")));
        }
        if let Some(n) = self.para_style.as_ref().filter(|n| styles.para(n).is_none()) {
            return Err(bad("find", format!("no paragraph style `{n}`")));
        }
        Ok(())
    }

    /// The text in `r` of `story` that has the format, relative to `r.start`: the longest
    /// stretches, each paragraph's apart (a paragraph's `\n` isn't in one).
    fn spans(&self, styles: &Styles, story: &Story, r: &Range<usize>) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        // Paragraphs and runs both go in text order: the runs before a paragraph are passed once.
        let runs: Vec<_> = story.runs().collect();
        let mut first = 0;
        for (pi, pr) in story.para_ranges().into_iter().enumerate() {
            let (a, b) = (pr.start.max(r.start), pr.end.min(r.end));
            let Some(pf) = story.paras.get(pi) else { continue };
            if a >= b || self.para_style.as_ref().is_some_and(|n| *n != pf.style) {
                continue;
            }
            while runs.get(first).is_some_and(|(run, _)| run.end <= a) {
                first += 1;
            }
            let base = (!self.chars.is_empty()).then(|| styles.resolve_para(pf).1);
            for (run, cf) in runs[first..].iter().take_while(|(run, _)| run.start < b) {
                let (x, y) = (run.start.max(a), run.end.min(b));
                if x >= y || self.char_style.as_ref().is_some_and(|n| *n != cf.style) {
                    continue;
                }
                if let Some(base) = &base {
                    let cp = serde_json::to_value(styles.resolve_char(base, cf)).unwrap_or_default();
                    if !self.chars.iter().all(|(k, v)| cp.get(k).is_some_and(|c| same_value(c, v))) {
                        continue;
                    }
                }
                match out.last_mut() {
                    Some(last) if last.end == x - r.start => last.end = y - r.start,
                    _ => out.push(x - r.start..y - r.start),
                }
            }
        }
        out
    }
}

/// Attribute values alike: numbers to within rounding (inside objects and lists too), the rest
/// exactly.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(_), Value::Number(_)) => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-6,
            _ => a == b,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_value(a, b)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w))),
        _ => a == b,
    }
}

/// Whether match `m` lies in one of `spans`.
fn within(spans: &[Range<usize>], m: &Range<usize>) -> bool {
    spans.iter().any(|s| s.start <= m.start && m.end <= s.end)
}

/// What a search finds: the pattern's matches (with a Find Format, those whose text has it all
/// through), or, with no pattern, the stretches of text with the Find Format.
struct Search {
    re: Option<Grep>,
    format: Option<FindFormat>,
}

/// The search of a Find/Change request in `doc`: an empty `find` needs a Find Format.
fn search(p: &Value, doc: &Document) -> Result<Search> {
    let format = FindFormat::from_params(p)?;
    // A glyph search (params from `glyph::params`) finds its one character as it is.
    if glyph::requested(p) {
        let opts = GrepOptions { multi_line: true, ..GrepOptions::default() };
        let re = Grep::literal(str_param(p, "find").unwrap_or(""), opts).map_err(|e| bad("find", e))?;
        return Ok(Search { re: Some(re), format });
    }
    if format.is_some() && str_param(p, "find") == Some("") {
        return Ok(Search { re: None, format });
    }
    Ok(Search { re: Some(build(p, doc)?), format })
}

impl Search {
    fn check(&self, styles: &Styles) -> Result<()> {
        self.format.as_ref().map_or(Ok(()), |f| f.check(styles))
    }

    /// Where the Find Format holds in target `r` of story `sid` (of its table cell `cell`, if any;
    /// `None`: no Find Format).
    fn spans(&self, d: &Document, sid: StoryId, cell: Option<CellAddr>, r: &Range<usize>) -> Option<Vec<Range<usize>>> {
        let f = self.format.as_ref()?;
        Some(d.text_story(sid, cell).map(|story| f.spans(&d.styles, story, r)).unwrap_or_default())
    }

    /// Up to `limit` matches in `text`, target `r` of story `sid` (offsets in `text`).
    fn find_all(&self, d: &Document, sid: StoryId, cell: Option<CellAddr>, r: &Range<usize>, text: &str, limit: usize) -> Result<Vec<Range<usize>>> {
        let spans = self.spans(d, sid, cell, r);
        let Some(re) = &self.re else { return Ok(spans.unwrap_or_default().into_iter().take(limit).collect()) };
        let Some(spans) = spans else { return re.find_all(text, limit).map_err(|e| bad("find", e)) };
        Ok(re.find_all(text, usize::MAX).map_err(|e| bad("find", e))?.into_iter().filter(|m| within(&spans, m)).take(limit).collect())
    }

    /// The first match in `text` (target `r` of story `sid`) at or after byte `from`.
    fn find_at(&self, d: &Document, sid: StoryId, cell: Option<CellAddr>, r: &Range<usize>, text: &str, from: usize) -> Result<Option<Range<usize>>> {
        let spans = self.spans(d, sid, cell, r);
        let Some(re) = &self.re else {
            // From inside a stretch, the rest of it.
            return Ok(spans.unwrap_or_default().into_iter().find(|s| s.end > from).map(|s| s.start.max(from)..s.end));
        };
        let mut at = from;
        loop {
            let Some(m) = re.find_at(text, at).map_err(|e| bad("find.next", e))? else { return Ok(None) };
            if spans.as_ref().is_none_or(|s| within(s, &m)) {
                return Ok(Some(m));
            }
            // On past it: its end, or a character on from an empty match.
            at = if m.is_empty() { text.get(m.end..).and_then(|t| t.chars().next()).map_or(text.len() + 1, |c| m.end + c.len_utf8()) } else { m.end };
            if at > text.len() {
                return Ok(None);
            }
        }
    }

    /// The edit Change makes when the selection `range` (offsets in `text`, target `r` of story
    /// `sid`) is what Find Next found there, so the two commands agree on what a match is. With
    /// no pattern: a selection inside one stretch with the Find Format (Find Next selects the rest
    /// of a stretch from inside it). With a pattern: the match it makes from the selection's start
    /// must be the selection, overlapping matches Find Next can select included.
    #[allow(clippy::too_many_arguments)]
    fn found_edit(
        &self,
        d: &Document,
        sid: StoryId,
        cell: Option<CellAddr>,
        r: &Range<usize>,
        text: &str,
        range: &Range<usize>,
        rep: &Replacement,
        clip: ClipText<'_>,
        grep: bool,
    ) -> Result<Option<(Range<usize>, Expanded)>> {
        let spans = self.spans(d, sid, cell, r);
        let fixed = || rep.expand(None, clip, MAX_CHANGE_BYTES);
        let Some(re) = &self.re else {
            let inside = !range.is_empty() && spans.unwrap_or_default().iter().any(|s| s.start <= range.start && range.end <= s.end);
            return if inside { fixed().map(|e| Some((range.clone(), e))).map_err(|e| grep_change_err(e, MAX_CHANGE_BYTES)) } else { Ok(None) };
        };
        let found = if grep {
            re.replacement_at(text, range.start, rep, clip, MAX_CHANGE_BYTES)
        } else {
            re.find_at(text, range.start).and_then(|m| m.map(|m| fixed().map(|e| (m, e))).transpose())
        };
        let found = found.map_err(|e| grep_change_err(e, MAX_CHANGE_BYTES))?;
        Ok(found.filter(|(m, _)| m == range && spans.as_ref().is_none_or(|s| within(s, m))))
    }

    /// The edits Change All makes in `text` (target `r` of story `sid`): `rep` expanded for each
    /// GREP match, else the one expansion of `rep` for every match. A match `skip` takes (offsets
    /// in `text`) is passed over; with `first_only` the first other match is the one edit, and
    /// `skip` sees no match after it.
    #[allow(clippy::too_many_arguments)]
    fn replacements(
        &self,
        d: &Document,
        sid: StoryId,
        cell: Option<CellAddr>,
        r: &Range<usize>,
        text: &str,
        rep: &Replacement,
        clip: ClipText<'_>,
        grep: bool,
        first_only: bool,
        max_bytes: usize,
        skip: &dyn Fn(&Range<usize>) -> bool,
    ) -> Result<Vec<(Range<usize>, Expanded)>> {
        match (&self.re, self.spans(d, sid, cell, r)) {
            (Some(re), spans) if grep => re
                .replacements(text, rep, clip, first_only, max_bytes, |m| spans.as_ref().is_none_or(|s| within(s, m)) && !skip(m))
                .map_err(|e| grep_change_err(e, max_bytes)),
            _ => {
                let most = if first_only { 1 } else { usize::MAX };
                // Without tables nothing is skipped, so the first match is the one.
                let limit = if d.text_story(sid, cell).is_some_and(|st| st.tables.is_empty()) { most } else { usize::MAX };
                let found: Vec<_> = self.find_all(d, sid, cell, r, text, limit)?.into_iter().filter(|m| !skip(m)).take(most).collect();
                if found.is_empty() {
                    return Ok(Vec::new());
                }
                let one = rep.expand(None, clip, max_bytes).map_err(|e| grep_change_err(e, max_bytes))?;
                // Every match gets its own copy of the change: bounded before any is made.
                let text_len =
                    if one.text.contains(designcraft_doc::is_break_char) { normalized_break_len(&one.text, Some('\n')) } else { one.text.len() };
                let per_match = text_len.saturating_add(one.clip_at.len().saturating_mul(clip.formatted_len.unwrap_or(0)));
                if found.len().saturating_mul(per_match) > max_bytes {
                    return Err(over_budget(&format!("changing {} matches to {} bytes each", found.len(), per_match), max_bytes));
                }
                Ok(found.into_iter().map(|m| (m, one.clone())).collect())
            }
        }
    }
}

/// Whether a match (a byte range of `st`) is only a table to a Change: it lies in a table's
/// paragraph and covers no character but the table's anchor, as `^`, `$` and the anchor itself do.
/// That paragraph holds no text, so a Change passes such a match over unless it only formats.
fn only_a_table(st: &Story) -> impl Fn(&Range<usize>) -> bool {
    use designcraft_doc::TABLE_ANCHOR;
    let mut paras = if st.tables.is_empty() { Vec::new() } else { st.para_ranges() };
    let mut table = st.paras.iter().map(|p| p.table.is_some());
    paras.retain(|_| table.next() == Some(true));
    move |m| {
        paras.get(paras.partition_point(|p| p.end < m.start)).is_some_and(|p| p.start <= m.start && m.end <= p.end)
            && st.text.get(m.clone()).is_some_and(|t| t.chars().all(|c| c == TABLE_ANCHOR))
    }
}

/// The most text one Change All may put into a document across all its stories and cells.
const MAX_CHANGE_BYTES: usize = 64 << 20;

/// The error for replacements (`what`) that would pass the Change All limit when `left` bytes of
/// it remain: the limit is named, and what earlier stories or cells used of it when they did.
fn over_budget(what: &str, left: usize) -> crate::EngineError {
    let msg = if left >= MAX_CHANGE_BYTES {
        format!("{what} would put more than {MAX_CHANGE_BYTES} bytes in, the most one Change All may add")
    } else {
        format!(
            "{what} would put more than {MAX_CHANGE_BYTES} bytes in, the most one Change All may add across all stories and cells (earlier ones used all but {left})"
        )
    };
    bad("find.change", msg)
}

/// A GREP replacement error as a Change error: a passed budget (`left` bytes) as [`over_budget`].
fn grep_change_err(e: GrepError, left: usize) -> crate::EngineError {
    if e.is_over_budget() { over_budget("the replacements", left) } else { bad("find.change", e) }
}

/// Byte length of `text` after [`designcraft_doc::end_paragraphs_at_breaks`] with following char `next`.
fn normalized_break_len(text: &str, next: Option<char>) -> usize {
    let mut extra = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if designcraft_doc::is_break_char(c) && chars.peek().copied().or(next) != Some('\n') {
            extra += 1;
        }
    }
    text.len().saturating_add(extra)
}

/// Refuse a sorted, non-overlapping batch of replacements for `story_text` whose post-normalization
/// byte count would exceed `max_bytes`, before mutating the story. Returns the total byte count.
/// It counts the returns that end a paragraph after each break, and the most returns
/// [`isolate_table_anchors`] can add: one on each side of every table anchor in the new text or
/// right beside the replaced range.
fn check_normalized_budget(story_text: &str, edits: &[(Range<usize>, String)], max_bytes: usize) -> Result<usize> {
    use designcraft_doc::TABLE_ANCHOR;
    let mut total = 0usize;
    let mut tail_start = story_text.len();
    let mut tail_first = None;
    for (range, new) in edits.iter().rev() {
        let next = if range.end < tail_start { story_text.get(range.end..tail_start).and_then(|t| t.chars().next()) } else { tail_first };
        let prev = story_text.get(..range.start).and_then(|t| t.chars().next_back());
        let beside = usize::from(prev == Some(TABLE_ANCHOR)) + usize::from(next == Some(TABLE_ANCHOR));
        let returns = new.matches(TABLE_ANCHOR).count().saturating_mul(2).saturating_add(beside);
        let len = if new.contains(designcraft_doc::is_break_char) { normalized_break_len(new, next) } else { new.len() };
        total = total.saturating_add(len).saturating_add(returns);
        if total > max_bytes {
            return Err(over_budget("the replacements", max_bytes));
        }
        tail_first = new.chars().next().or(next);
        tail_start = range.start;
    }
    Ok(total)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Domain {
    Document,
    Story,
    Selection,
    Explicit(StoryId),
    /// Every open document, each searched as `Document` searches one.
    AllDocuments,
}

impl Domain {
    fn from_params(p: &Value) -> Self {
        if let Some(id) = p.get("story").and_then(Value::as_u64) {
            return Self::Explicit(StoryId(id));
        }
        // `check_params` lets only the four scopes through.
        match str_param(p, "scope").unwrap_or("document") {
            "story" => Self::Story,
            "selection" => Self::Selection,
            "allDocuments" => Self::AllDocuments,
            _ => Self::Document,
        }
    }
}

/// Whether two requests use the same search domain, including explicit-story precedence.
pub fn same_find_domain(a: &Value, b: &Value) -> bool {
    Domain::from_params(a) == Domain::from_params(b)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Matcher {
    find: String,
    grep: bool,
    case_sensitive: bool,
    whole_word: bool,
    format: Option<FindFormat>,
    glyph: bool,
}

impl Matcher {
    fn from_params(p: &Value) -> Self {
        Self {
            find: str_param(p, "find").unwrap_or("").to_string(),
            grep: bool_or(p, "grep", false),
            case_sensitive: case_sensitive(p),
            whole_word: bool_or(p, "wholeWord", false),
            format: FindFormat::from_params(p).ok().flatten(),
            glyph: glyph::requested(p),
        }
    }
}

/// A searched text: a story, or one table cell of it, and the byte range inside.
type Target = (StoryId, Option<CellAddr>, Range<usize>);

/// A search owns its original domain, not the selection used to paint the latest hit.
/// Weak identity avoids retaining an old document merely for this transient cache.
#[derive(Clone)]
pub(crate) struct FindContext {
    document: Weak<Document>,
    uid: u64,
    revision: u64,
    selection: Selection,
    domain: Domain,
    matcher: Matcher,
    targets: Vec<Target>,
    order: Vec<usize>,
    target: usize,
    offset: usize,
    last_match_end: Option<usize>,
    /// All Documents: the uids of the documents Find Next has still to search after this one.
    docs_left: Vec<u64>,
}

impl FindContext {
    pub(crate) fn is_current(&self, st: &DocState) -> bool {
        self.uid == st.uid && Weak::ptr_eq(&self.document, &Arc::downgrade(&st.doc)) && self.revision == st.revision && self.selection == st.selection
    }

    fn acknowledge(&mut self, st: &DocState) {
        self.revision = st.revision;
        self.selection = st.selection.clone();
    }

    /// After Change put `new_len` bytes in place of `old` in story `sid`: the domain keeps the
    /// changed text and the search goes on after it. Every target is taken from the document as
    /// it now is ([`Self::refresh`]).
    fn after_change(&mut self, st: &DocState, sid: StoryId, cell: Option<CellAddr>, old: &Range<usize>, new_len: usize, removed: &Removed) {
        let moved = |x: usize| if x >= old.end { x - old.len() + new_len } else { x };
        for (tid, tcell, r) in &mut self.targets {
            if *tid == sid && *tcell == cell {
                *r = moved(r.start)..moved(r.end);
            }
        }
        self.refresh(&st.doc, removed);
        self.offset = old.start + new_len;
        self.last_match_end = Some(self.offset);
        let at = self.offset;
        if let Some(i) = self
            .order
            .iter()
            .position(|i| self.targets.get(*i).is_some_and(|(tid, tcell, r)| *tid == sid && *tcell == cell && r.start <= at && at <= r.end))
        {
            self.target = i;
        }
        self.document = Arc::downgrade(&st.doc);
        self.acknowledge(st);
    }

    /// The targets as `d` now holds them: a target whose story, note or table an edit removed is
    /// dropped (`removed`), and a whole text (every domain but Selection) is its whole text now.
    /// A Selection target keeps its range, moved by the caller, within its text.
    fn refresh(&mut self, d: &Document, removed: &Removed) {
        let whole = self.domain != Domain::Selection;
        let mut index = vec![None; self.targets.len()];
        let mut live = Vec::with_capacity(self.targets.len());
        for (i, (sid, cell, r)) in std::mem::take(&mut self.targets).into_iter().enumerate() {
            let Some(r) = removed.live_range(d, sid, cell, r, whole) else { continue };
            index[i] = Some(live.len());
            live.push((sid, cell, r));
        }
        self.targets = live;
        self.order = self.order.iter().filter_map(|i| index.get(*i).copied().flatten()).collect();
    }

    fn restart(&mut self, st: &DocState) -> Result<()> {
        self.target = 0;
        self.last_match_end = None;
        self.order = (0..self.targets.len()).collect();
        let caret = st.selection.text.filter(|_| st.selection.cells.is_none());
        // A caret in a searched cell or footnote starts there.
        let start = st.selection.text.and_then(|t| {
            let at = |want: Option<CellAddr>| self.targets.iter().position(|(sid, cell, _)| *sid == t.story && *cell == want);
            at(t.cell).or_else(|| at(None))
        });
        if let Some(i) = start.filter(|_| matches!(self.domain, Domain::Document | Domain::AllDocuments)) {
            self.order.rotate_left(i);
        }
        let first = self.order.first().and_then(|i| self.targets.get(*i));
        self.offset = match first {
            Some((sid, cell, r)) if self.domain != Domain::Selection => {
                caret.filter(|t| t.story == *sid && t.cell == *cell).map_or(r.start, |t| t.range().end.min(r.end))
            }
            Some((_, _, r)) => r.start,
            None => 0,
        };
        if let Some((sid, cell, r)) = first {
            let text = target_text(&st.doc, *sid, *cell, r)?;
            if text.get(self.offset.saturating_sub(r.start)..).is_none() {
                return Err(bad("find", "invalid UTF-8 search cursor"));
            }
        }
        Ok(())
    }

    fn advance_target(&mut self) {
        self.target = self.target.saturating_add(1);
        self.last_match_end = None;
        self.offset = self.order.get(self.target).and_then(|i| self.targets.get(*i)).map_or(0, |(_, _, r)| r.start);
    }

    /// Search the domain from its start, not from the caret (All Documents, in a document Find
    /// Next has moved to).
    fn rewind(&mut self) {
        self.order = (0..self.targets.len()).collect();
        self.target = 0;
        self.last_match_end = None;
        self.offset = self.targets.first().map_or(0, |(_, _, r)| r.start);
    }

    fn advance_empty(&mut self, text: &str, relative_end: usize, end: usize) {
        // Move one Unicode scalar, not one byte; an endpoint is returned at most once.
        if let Some(ch) = text.get(relative_end..).and_then(|rest| rest.chars().next()) {
            self.offset = end + ch.len_utf8();
        } else {
            self.advance_target();
        }
    }
}

fn target_text<'a>(d: &'a Document, sid: StoryId, cell: Option<CellAddr>, r: &Range<usize>) -> Result<&'a str> {
    d.text_story(sid, cell)
        .ok_or_else(|| bad("find", "no such story"))?
        .text
        .get(r.clone())
        .ok_or_else(|| bad("find", "invalid selection bounds or UTF-8 boundary"))
}

fn scope(s: &Session, p: &Value) -> Result<FindContext> {
    let st = s.doc()?;
    let domain = Domain::from_params(p);
    let matcher = Matcher::from_params(p);
    let docs_left = if domain == Domain::AllDocuments { all_documents::others(s) } else { Vec::new() };
    if let Some(previous) = s.find_context.as_ref().filter(|c| c.is_current(st) && c.domain == domain) {
        let mut context = previous.clone();
        if context.matcher != matcher {
            context.matcher = matcher;
            context.docs_left = docs_left;
            context.restart(st)?;
        }
        return Ok(context);
    }
    let d = &st.doc;
    let targets = match domain {
        Domain::Explicit(sid) => {
            let len = d.story(sid).ok_or_else(|| bad("find", "no such story"))?.len();
            vec![(sid, None, 0..len)]
        }
        Domain::Story | Domain::Selection => {
            if st.selection.cells.is_some() || st.selection.text.is_some_and(|t| t.cell.is_some()) {
                return Err(bad("find", "Story/Selection search in table cells or notes is not supported"));
            }
            let t = st.selection.text.ok_or_else(|| bad("find", "no text selected"))?;
            let story = d.story(t.story).ok_or_else(|| bad("find", "no such story"))?;
            let r = if domain == Domain::Selection { t.range() } else { 0..story.len() };
            target_text(d, t.story, None, &r)?;
            vec![(t.story, None, r)]
        }
        Domain::Document | Domain::AllDocuments => document_targets(d),
    };
    let mut context = FindContext {
        document: Arc::downgrade(d),
        uid: st.uid,
        revision: st.revision,
        selection: st.selection.clone(),
        domain,
        matcher,
        targets,
        order: Vec::new(),
        target: 0,
        offset: 0,
        last_match_end: None,
        docs_left,
    };
    context.restart(st)?;
    Ok(context)
}

/// What Document scope searches in `d`: each story, then its table cells (the cells of a table
/// nested in a cell right after that cell) and footnotes, which hold their own text outside
/// `stories`.
fn document_targets(d: &Document) -> Vec<Target> {
    let mut targets = Vec::new();
    for x in d.stories.values() {
        targets.push((x.id, None, 0..x.len()));
        cell_targets(x.id, x, 1, &mut targets);
        targets.extend(x.notes.iter().map(|n| (x.id, Some(CellAddr::footnote(n.id)), 0..n.text.len())));
    }
    targets
}

/// A target per cell of the tables in `st` (a story of `sid`'s tree whose tables are `depth`
/// deep), each table's cells row-major, with the cells of the tables nested in a cell right after
/// it. Below the story's own text only anchored tables count: [`Document::text_story`] finds no
/// other.
fn cell_targets(sid: StoryId, st: &Story, depth: usize, out: &mut Vec<Target>) {
    for (id, t) in &st.tables {
        if depth > 1 && !st.paras.iter().any(|p| p.table == Some(*id)) {
            continue;
        }
        let cols = t.ncols().max(1);
        for (i, c) in t.cells.iter().enumerate() {
            out.push((sid, Some(CellAddr { table: *id, row: i / cols, col: i % cols }), 0..c.text.len()));
            if depth < designcraft_doc::TABLE_LOOKUP_DEPTH {
                cell_targets(sid, &c.text, depth + 1, out);
            }
        }
    }
}

/// Most matches `find.find` returns.
const MAX_MATCHES: usize = 10_000;

fn find(s: &mut Session, original: &Value) -> Result<Value> {
    check_params(original, "find.find", false)?;
    let rewritten = glyph::params(&s.doc()?.doc, original, false)?;
    let p = rewritten.as_ref().unwrap_or(original);
    let re = search(p, &s.doc()?.doc)?;
    let all = all_documents::requested(p);
    if all {
        all_documents::check(s, &re)?;
    } else {
        re.check(&s.doc()?.doc.styles)?;
    }
    let context = scope(s, p)?;
    let mut out = Vec::new();
    if all {
        // Each document's matches carry its index; the match limit is shared. The search is
        // built for each document (its fonts, and what its patterns refer to).
        for (i, st) in s.documents().iter().enumerate() {
            // A glyph is resolved in each document's own fonts; a document whose fonts lack it
            // has no match (the active document's error was returned above).
            let Ok(own) = glyph::params(&st.doc, original, false) else { continue };
            let re = search(own.as_ref().unwrap_or(original), &st.doc)?;
            if re.check(&st.doc.styles).is_ok() {
                find_in(&re, &st.doc, &document_targets(&st.doc), Some(i), &mut out)?;
            }
        }
    } else {
        find_in(&re, &s.doc()?.doc, &context.targets, None, &mut out)?;
    }
    s.find_context = Some(context);
    Ok(Value::Array(out))
}

/// Add the matches of `re` in `targets` of `d` to `out`, up to [`MAX_MATCHES`] in all; with
/// `document`, each names that document index.
fn find_in(re: &Search, d: &Document, targets: &[Target], document: Option<usize>, out: &mut Vec<Value>) -> Result<()> {
    for (sid, cell, r) in targets {
        let text = target_text(d, *sid, *cell, r)?;
        for m in re.find_all(d, *sid, *cell, r, text, MAX_MATCHES.saturating_sub(out.len()))? {
            let mut hit = json!({"story": sid.0, "start": r.start + m.start, "end": r.start + m.end, "text": text.get(m)});
            if let Some(c) = cell {
                hit["cell"] = json!({"table": c.table, "row": c.row, "col": c.col});
            }
            if let Some(i) = document {
                hit["document"] = json!(i);
            }
            out.push(hit);
        }
    }
    Ok(())
}

/// The change string: a GREP template (`$1`, case modifiers…) for GREP with a pattern, the
/// GREP form without found text for GREP with a Find Format alone, else Text-tab `^` codes.
fn replacement(p: &Value, has_pattern: bool) -> Result<Replacement> {
    let c = str_param(p, "change").unwrap_or("");
    let r = match (bool_or(p, "grep", false), has_pattern) {
        (true, true) => Replacement::grep(c),
        (true, false) => Replacement::grep_literal(c),
        (false, _) => Replacement::text(c),
    };
    r.map_err(|e| bad("find.change", e))
}

/// The clipboard a Change inserts for `^c`/`^C` (`~c`/`~C`).
#[derive(Default)]
struct ChangeClip {
    /// The unformatted text, when the replacement needs it.
    plain: String,
    /// The formatted copy for `^c` (objects left out) and the document it was copied from.
    slice: Option<(Story, Arc<Document>)>,
    /// Anchored objects, notes, tables or text anchors were left out of `slice`.
    left_out: bool,
}

impl ChangeClip {
    fn text(&self) -> ClipText<'_> {
        ClipText { plain: &self.plain, formatted_len: self.slice.as_ref().map(|(sl, _)| sl.text.len()) }
    }

    /// The most bytes one formatted copy puts in: its text, and when it holds tables the return
    /// [`isolate_table_anchors`] can add on each side of it.
    fn formatted_cost(&self) -> usize {
        self.slice.as_ref().map_or(0, |(sl, _)| sl.text.len() + if sl.tables.is_empty() { 0 } else { 2 })
    }
}

/// What a Change did, as its result reports it.
#[derive(Default)]
struct Outcome {
    /// Matches changed.
    count: usize,
    /// Matches passed over because they are only a table ([`only_a_table`]).
    tables_skipped: usize,
    /// Matches left as they were because their return gives a table its own paragraph, or because
    /// a copied table would part a table from its caption.
    returns_kept: usize,
    /// A formatted clipboard copy went in without the objects it held.
    left_out: bool,
    /// Tables the clipboard copies brought into type on a path as their text.
    tables_as_text: usize,
}

impl Outcome {
    fn json(&self) -> Value {
        let mut out = json!({"count": self.count});
        for (key, n) in [("tablesSkipped", self.tables_skipped), ("returnsKept", self.returns_kept)] {
            if n > 0 {
                out[key] = json!(n);
            }
        }
        if self.left_out {
            out["clipboardObjectsLeftOut"] = json!(true);
        }
        super::edit::report_tables_as_text(&mut out, self.tables_as_text);
        out
    }

    /// Add the result `r` of a Change in another document.
    fn add(&mut self, r: &Value) {
        let n = |key: &str| r.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        self.count = self.count.saturating_add(n("count"));
        self.tables_skipped = self.tables_skipped.saturating_add(n("tablesSkipped"));
        self.returns_kept = self.returns_kept.saturating_add(n("returnsKept"));
        self.left_out |= r.get("clipboardObjectsLeftOut").and_then(Value::as_bool).unwrap_or(false);
        self.tables_as_text = self.tables_as_text.saturating_add(n("tablesAsText"));
    }
}

/// The clipboard `rep` inserts: the copy made here (`Session::text_clipboard`) while the system
/// clipboard text the UI passes as `clipboard` is still that copy's text (the rule of
/// `edit.paste`), else that text. A formatted copy leaves out the objects that can't be
/// inserted more than once.
fn change_clipboard(s: &Session, p: &Value, rep: &Replacement) -> Result<ChangeClip> {
    let (formatted, unformatted) = (rep.uses_clipboard(true), rep.uses_clipboard(false));
    if !formatted && !unformatted {
        return Ok(ChangeClip::default());
    }
    let given = str_param(p, "clipboard");
    let copy = s.text_clipboard.as_ref();
    let mut out = ChangeClip::default();
    if formatted && let Some((slice, _, source)) = copy.filter(|(_, plain, _)| given.is_none_or(|g| g.replace("\r\n", "\n") == *plain)) {
        let mut sl = super::edit::strip_objects(slice, false);
        while let Some(i) = sl.text.find([designcraft_doc::OBJECT_MARK, designcraft_doc::ANCHOR_MARK]) {
            let n = sl.text[i..].chars().next().map_or(1, char::len_utf8);
            sl.delete(i..i + n);
        }
        out.left_out = sl.text.len() < slice.text.len();
        out.slice = Some((sl, source.clone()));
    }
    if unformatted || out.slice.is_none() {
        // An empty `clipboard` is a clipboard without text: the copy made here was replaced.
        let text = match given {
            Some(g) => Some(g.to_string()).filter(|g| !g.is_empty()),
            None => copy.map(|(_, plain, _)| plain.clone()),
        };
        let no_text = || bad("find.change", "the clipboard holds no text");
        out.plain = super::edit::outside_text(&text.ok_or_else(no_text)?).map_err(|_| no_text())?;
    }
    Ok(out)
}

/// `new` with each column, frame or page break ending its paragraph (story.rs contract), and the
/// clipboard offsets `clip_at` and kept markers `kept` moved with the text after them. A
/// formatted clipboard copy goes in at each offset, so a break just before one is not directly
/// before the `\n` after it.
fn end_paragraphs(new: &str, next: Option<char>, clip_at: &mut [usize], kept: &mut [Kept]) -> String {
    let mut out = String::with_capacity(new.len() + 1);
    let mut added = Vec::new();
    let mut chars = new.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        out.push(c);
        let after = i + c.len_utf8();
        if designcraft_doc::is_break_char(c) && (clip_at.contains(&after) || chars.peek().map(|&(_, n)| n).or(next) != Some('\n')) {
            out.push('\n');
            added.push(after);
        }
    }
    for o in clip_at.iter_mut().chain(kept.iter_mut().map(|k| &mut k.at)) {
        *o += added.iter().filter(|&&a| a <= *o).count();
    }
    out
}

/// `new`, replacing a range between the story characters `prev` and `next`, with a paragraph
/// return between each table anchor and anything the replacement puts next to it: its own text,
/// a formatted clipboard copy (`clip`, going in at each of `clip_at`) or story text it brings up
/// against the anchor. That covers the anchors it keeps (`kept`), the ones just outside the range
/// and the ones at the ends of a copy. A table anchor is alone in its paragraph, and typing next
/// to one starts a paragraph the same way. The offsets in `clip_at` and `kept` move with the text
/// after them; a return between a copy and the text before it goes before the copy.
fn isolate_table_anchors(new: &str, prev: Option<char>, next: Option<char>, clip: Option<&str>, clip_at: &mut [usize], kept: &mut [Kept]) -> String {
    use designcraft_doc::TABLE_ANCHOR;
    let apart =
        |a: Option<char>, b: Option<char>| a.zip(b).is_some_and(|(a, b)| (a == TABLE_ANCHOR && b != '\n') || (b == TABLE_ANCHOR && a != '\n'));
    let (clip_first, clip_last) = clip.map_or((None, None), |c| (c.chars().next(), c.chars().next_back()));
    let mut clips = clip_at.iter_mut().peekable();
    let mut kept = kept.iter_mut().peekable();
    let mut out = String::with_capacity(new.len() + 2);
    let mut last = prev;
    // Each character of `new` with its offset, then its end, where a copy may go too.
    for (i, c) in new.char_indices().map(|(i, c)| (i, Some(c))).chain([(new.len(), None)]) {
        while let Some(at) = clips.next_if(|at| **at == i) {
            if apart(last, clip_first) {
                out.push('\n');
            }
            *at = out.len();
            last = clip_last.or(last);
        }
        let Some(c) = c else { break };
        if apart(last, Some(c)) {
            out.push('\n');
        }
        if let Some(k) = kept.next_if(|k| k.at == i) {
            k.at = out.len();
        }
        out.push(c);
        last = Some(c);
    }
    if apart(last, next) {
        out.push('\n');
    }
    out
}

/// For each of the sorted, non-overlapping `edits` of `text`, the character just before its
/// range once all of them are made. Edits are made back to front, so the story still holds the
/// old character there; an edit that ends where this one starts decides it instead: its last
/// character, the end of a formatted clipboard copy (`clip`) at its end, or, when it puts in
/// nothing, the character before it.
fn chars_before(text: &str, edits: &[(Range<usize>, String)], clips: &[Vec<usize>], clip: Option<&str>) -> Vec<Option<char>> {
    let mut out = Vec::with_capacity(edits.len());
    let mut last: Option<(usize, Option<char>)> = None;
    for (k, (range, new)) in edits.iter().enumerate() {
        let before = match last {
            Some((end, c)) if end == range.start => c,
            _ => text.get(..range.start).and_then(|t| t.chars().next_back()),
        };
        out.push(before);
        let clip_end = clip.and_then(|c| c.chars().next_back()).filter(|_| clips.get(k).is_some_and(|at| at.contains(&new.len())));
        last = Some((range.end, clip_end.or_else(|| new.chars().next_back()).or(before)));
    }
    out
}

/// `e` with its kept markers' offsets moved from its target's text (which starts at byte `start`
/// of the story) to the story's.
fn in_story(mut e: Expanded, start: usize) -> Expanded {
    for k in &mut e.kept {
        k.from += start;
    }
    e
}

/// A formatted clipboard copy going into a story, and the ids of the tables its copies got there.
struct ClipIn<'a> {
    copy: &'a Story,
    tables: std::collections::HashSet<u64>,
}

/// Replace `range` of `st` with `new` and a copy of `clip` at each of `clip_at` (increasing offsets
/// in `new`), leaving each kept marker (`kept`: offsets in `new` and in `st`, both increasing,
/// inside `range`) where it is. Only the text between kept markers is replaced, back to front, so a
/// kept marker keeps its object, note, table or variable; a marker in `range` that isn't kept goes
/// with what it carries, as [`Story::replace`] removes it. `trim`: see [`replace_gap`].
fn replace_keeping(
    st: &mut Story,
    range: Range<usize>,
    new: &str,
    kept: &[Kept],
    trim: bool,
    clip_at: &[usize],
    mut clip: Option<&mut ClipIn<'_>>,
) -> Result<()> {
    let moved = || bad("find.change", "a marker the change keeps is no longer where it was found");
    let (mut old_end, mut new_end) = (range.end, new.len());
    let mut clips = clip_at;
    for k in kept.iter().rev() {
        let n = st.text.get(k.from..).and_then(|t| t.chars().next()).map_or(0, char::len_utf8);
        let (old_at, new_at) = (k.from..k.from + n, k.at..k.at + n);
        let inside = n > 0 && range.start <= old_at.start && old_at.end <= old_end && new_at.end <= new_end;
        if !inside || st.text.get(old_at.clone()) != new.get(new_at.clone()) {
            return Err(moved());
        }
        let here;
        (clips, here) = clips.split_at(clips.partition_point(|&at| at < new_at.end));
        let here: Vec<usize> = here.iter().map(|at| at - new_at.end).collect();
        replace_gap(st, old_at.end..old_end, new.get(new_at.end..new_end).ok_or_else(moved)?, true, &here, clip.as_deref_mut());
        (old_end, new_end) = (old_at.start, new_at.start);
    }
    replace_gap(st, range.start..old_end, new.get(..new_end).ok_or_else(moved)?, trim, clips, clip);
    Ok(())
}

/// Replace `old` of `st` with `new` and a copy of `clip` at each of `clip_at` (offsets in `new`).
/// With `trim` only what differs is replaced: a return that stays next to a table anchor is not
/// deleted and put back, which would join the paragraphs beside it for a moment, so that the
/// story's table fix-up adds a return of its own or a caption is lost. For the same reason the
/// copies go in before the old text goes when one of them brings that return.
fn replace_gap(st: &mut Story, old: Range<usize>, new: &str, trim: bool, clip_at: &[usize], clip: Option<&mut ClipIn<'_>>) {
    use designcraft_doc::TABLE_ANCHOR;
    let start = old.start;
    let (mut old, mut text, mut same_before) = (old, new, 0);
    if trim && let Some(was) = st.text.get(old.clone()) {
        let same = |pairs: &mut dyn Iterator<Item = (char, char)>| pairs.take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum::<usize>();
        let pre = same(&mut was.chars().zip(new.chars()));
        let (was, rest) = (was.get(pre..).unwrap_or_default(), new.get(pre..).unwrap_or_default());
        let suf = same(&mut was.chars().rev().zip(rest.chars().rev()));
        old = old.start + pre..old.end - suf;
        same_before = pre;
        text = rest.get(..rest.len() - suf).unwrap_or_default();
    }
    let clip = clip.filter(|_| !clip_at.is_empty());
    let beside_table =
        st.text.get(..old.start).is_some_and(|t| t.ends_with(TABLE_ANCHOR)) || st.text.get(old.end..).is_some_and(|t| t.starts_with(TABLE_ANCHOR));
    let delete_last = clip.is_some() && trim && beside_table && !old.is_empty();
    if delete_last {
        let format = st.format_after(old.start).clone();
        st.insert_with(old.start, text, format);
    } else if !old.is_empty() || !text.is_empty() {
        st.replace(old.clone(), text);
    }
    // What goes in before the old text still there: a copy inside the unchanged end goes after it.
    let mut put_in = text.len();
    if let Some(clip) = clip {
        // Taken after the replace, which may free the id of a table it deletes.
        let before = super::edit::anchored_table_ids(st);
        for &at in clip_at.iter().rev() {
            let after_old = at > same_before + text.len();
            let len = st.len();
            st.insert_story(start + at + if delete_last && after_old { old.len() } else { 0 }, clip.copy);
            if !after_old {
                put_in += st.len() - len;
            }
        }
        clip.tables.extend(super::edit::anchored_table_ids(st).difference(&before).copied());
    }
    if delete_last {
        st.delete(old.start + put_in..old.end + put_in);
    }
}

/// A table's caption before a Change: the byte range of its text, and its table's anchor.
struct Caption {
    table: u64,
    anchor: usize,
    text: Range<usize>,
}

/// The captions of `st`'s tables.
fn captions(st: &Story) -> Vec<Caption> {
    if st.paras.iter().all(|p| p.caption_of.is_none()) {
        return Vec::new();
    }
    let ranges = st.para_ranges();
    let caption = |(p, r): (&designcraft_doc::ParaFormat, &Range<usize>)| {
        let table = p.table?;
        let run = st.caption_paras(table);
        let text = ranges.get(*run.first()?)?.start..ranges.get(*run.last()?)?.end;
        Some(Caption { table, anchor: r.start, text })
    };
    st.paras.iter().zip(&ranges).filter_map(caption).collect()
}

impl Caption {
    /// The caption is below its table.
    fn below(&self) -> bool {
        self.text.start > self.anchor
    }

    /// Whether replacing `range` with `e` puts a clipboard copy between the table and caption text
    /// that stays. A caption is the paragraphs next to its table, so a copy that holds a table
    /// can't go there.
    fn parted_by(&self, range: &Range<usize>, e: &Expanded) -> bool {
        let keeps = e.kept.iter().find(|k| k.from == self.anchor).map(|k| k.at);
        if self.below() {
            let past = if range.start > self.anchor { !e.clip_at.is_empty() } else { keeps.is_some_and(|k| e.clip_at.iter().any(|&at| at > k)) };
            past && range.end < self.text.end
        } else {
            let short = if range.end <= self.anchor { !e.clip_at.is_empty() } else { keeps.is_some_and(|k| e.clip_at.iter().any(|&at| at <= k)) };
            short && self.text.start < range.start && range.start <= self.anchor
        }
    }

    /// Once `edits` (sorted; each with its new length, `None` left as it was) are made in `st`,
    /// make every paragraph from the table to the caption text that stays its caption, as text
    /// typed there is: a clipboard copy's paragraphs bring formats of their own, which would cut
    /// the text after them off. A copied table ends the caption (see [`Self::parted_by`]). Text
    /// joined to the paragraph above a caption is that paragraph's.
    fn keep(&self, st: &mut Story, edits: &[(Range<usize>, String)], new_lens: &[Option<usize>]) {
        let edge = if self.below() { self.text.end } else { self.text.start };
        let done = edits.partition_point(|(r, _)| r.end <= edge);
        let moved = |n: usize, x: usize| {
            let (cut, put) = edits.iter().zip(new_lens).take(n).fold((0, 0), |(c, p), ((r, _), len)| (c + r.len(), p + len.unwrap_or(r.len())));
            (x + put).saturating_sub(cut)
        };
        let over = edits.get(done).map(|(r, _)| r.start).filter(|&start| start < edge);
        let ranges = st.para_ranges();
        let Some(table) = st.paras.iter().position(|p| p.table == Some(self.table)) else { return };
        let caption = if self.below() {
            // To the paragraph the caption's text ends in, or what is left of it before an edit over that end.
            let end = moved(done, over.unwrap_or(edge));
            table + 1..ranges.partition_point(|r| r.start <= end)
        } else {
            // From the paragraph the caption's text starts in, unless text above the caption was joined to it.
            let touching =
                if over.is_some() { Some(done) } else { done.checked_sub(1).filter(|&k| edits.get(k).is_some_and(|(r, _)| r.end == edge)) };
            let (start, joined_from) = match touching.and_then(|k| Some((k, &edits.get(k)?.0))) {
                Some((k, r)) => (moved(k + 1, r.end), moved(k, r.start)),
                None => (moved(done, edge), 0),
            };
            let first = ranges.partition_point(|r| r.end < start);
            first + usize::from(ranges.get(first).is_some_and(|r| r.start < joined_from))..table
        };
        let Some(caption) = st.paras.get_mut(caption) else { return };
        let is_table = |p: &designcraft_doc::ParaFormat| p.table.is_some();
        let next_to_table = if self.below() {
            0..caption.iter().position(is_table).unwrap_or(caption.len())
        } else {
            caption.iter().rposition(is_table).map_or(0, |i| i + 1)..caption.len()
        };
        for p in caption.get_mut(next_to_table).into_iter().flatten() {
            p.caption_of = Some(self.table);
        }
    }
}

/// The formatted clipboard copy `sl` as target `cell` of story `sid` takes it, as a paste does:
/// footnote text takes no notes or tables, type on a path takes the tables as their text
/// ([`super::edit::slice_for_story`]), and a cell takes them only up to the nesting limit.
/// Returns the copy when it differs from `sl`, and how many tables became text.
fn fit_clip(d: &Document, sid: StoryId, cell: Option<CellAddr>, sl: &Story) -> Result<(Option<Story>, usize)> {
    if cell.is_some_and(|c| c.footnote_id().is_some()) {
        return Ok((Some(super::edit::strip_objects(sl, true)), 0));
    }
    let mut copy = sl.clone();
    let as_text = super::edit::slice_for_story(d, sid, &mut copy);
    if as_text > 0 {
        return Ok((Some(copy), as_text));
    }
    super::edit::check_paste_depth(d, sid, cell, sl, "find.change")?;
    Ok((None, 0))
}

/// What a target's text lives in besides its story (a footnote or a table), or an anchored item
/// in it, which may show a story of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Holder {
    Note(u64),
    Table(u64),
    Item(designcraft_doc::ItemId),
}

impl Holder {
    fn of(cell: CellAddr) -> Holder {
        cell.footnote_id().map_or(Holder::Table(cell.table), Holder::Note)
    }
}

/// The footnotes, tables and anchored items of `st`'s tree: its notes, its tables and those
/// nested in their cells (as deep as [`Document::text_story`] finds them), and the items
/// anchored in all of that text.
fn holders(st: &Story, depth: usize, out: &mut std::collections::HashSet<Holder>) {
    out.extend(st.notes.iter().map(|n| Holder::Note(n.id)));
    for o in &st.objects {
        o.item.walk(&mut |i| {
            out.insert(Holder::Item(i.id));
        });
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        holders(&n.text, depth, out);
    }
    for (id, t) in &st.tables {
        out.insert(Holder::Table(*id));
        if depth < designcraft_doc::TABLE_LOOKUP_DEPTH {
            for c in &t.cells {
                holders(&c.text, depth + 1, out);
            }
        }
    }
}

/// What the edits of one Change removed: footnotes and tables (by the story that held them),
/// anchored items, and the stories shown only in removed anchored frames. A stored target in
/// any of them is gone.
#[derive(Default)]
struct Removed {
    holders: std::collections::HashSet<(StoryId, Holder)>,
    items: std::collections::HashSet<designcraft_doc::ItemId>,
    stories: std::collections::HashSet<StoryId>,
}

impl Removed {
    /// What target (`sid`, `cell`) of `d` holds, taken before an edit of it for [`Self::record`].
    fn held(d: &Document, sid: StoryId, cell: Option<CellAddr>) -> std::collections::HashSet<Holder> {
        let mut held = std::collections::HashSet::new();
        if let Some(st) = d.text_story(sid, cell) {
            holders(st, 1, &mut held);
        }
        held
    }

    /// Record what an edit of target (`sid`, `cell`) removed: what it `held` before and no
    /// longer holds, and every story whose frames are all removed items (on into the stories
    /// that those stories' anchored frames show).
    fn record(&mut self, d: &Document, sid: StoryId, cell: Option<CellAddr>, held: &std::collections::HashSet<Holder>) {
        let left = Removed::held(d, sid, cell);
        let mut more = self.add(sid, held.difference(&left).copied());
        while more {
            more = false;
            for (id, st) in &d.stories {
                if self.stories.contains(id) || st.frames.is_empty() || !st.frames.iter().all(|f| self.items.contains(f)) {
                    continue;
                }
                self.stories.insert(*id);
                let mut inside = std::collections::HashSet::new();
                holders(st, 1, &mut inside);
                more |= self.add(*id, inside.into_iter());
            }
        }
    }

    /// Add what story `sid`'s tree no longer holds. True when that includes anchored items.
    fn add(&mut self, sid: StoryId, gone: impl Iterator<Item = Holder>) -> bool {
        let mut items = false;
        for h in gone {
            if let Holder::Item(id) = h {
                items |= self.items.insert(id);
            }
            self.holders.insert((sid, h));
        }
        items
    }

    /// Target (`sid`, `cell`) with range `r`, as `d` now holds it: `None` when its story, note or
    /// table is gone; else its whole text now (`whole`) or `r` within its text.
    fn live_range(&self, d: &Document, sid: StoryId, cell: Option<CellAddr>, r: Range<usize>, whole: bool) -> Option<Range<usize>> {
        if self.stories.contains(&sid) || cell.is_some_and(|c| self.holders.contains(&(sid, Holder::of(c)))) {
            return None;
        }
        let len = d.text_story(sid, cell)?.len();
        Some(if whole { 0..len } else { r.start.min(len)..r.end.min(len) })
    }
}

/// Repair byte validity of a text selection once against the final story, without remapping valid offsets.
fn repair_selection(t: &mut designcraft_doc::TextSel, st: &designcraft_doc::Story) {
    let range = t.range();
    let start = floor_char_boundary(&st.text, range.start);
    let mut end = range.end.min(st.len());
    if t.is_caret() {
        end = start;
    } else if !st.text.is_char_boundary(end) {
        let floor = floor_char_boundary(&st.text, end);
        end = st.text.get(floor..).and_then(|rest| rest.chars().next()).map_or(floor, |ch| floor + ch.len_utf8());
    }
    (t.anchor, t.focus) = if t.anchor <= t.focus { (start, end) } else { (end, start) };
}

/// The character overrides a Change applies to every replacement, from its `attrs` object.
fn char_overrides(attrs: Option<&Value>) -> Result<designcraft_doc::CharAttrs> {
    let mut over = designcraft_doc::CharAttrs::default();
    if let Some(o) = attrs.and_then(Value::as_object) {
        for (k, v) in o {
            over.set_json(k, v).map_err(|e| bad("find.change", e))?;
        }
    }
    Ok(over)
}

/// What a Change refuses in document `d` before it edits anything: a glyph Change whose
/// `changeGlyph` doesn't resolve in `d`'s fonts, and a Change Format naming a style or fill `d`
/// lacks. Returns the params with the glyph search rewritten (see [`glyph::params`]).
fn change_request(d: &Document, p: &Value) -> Result<Option<Value>> {
    let rewritten = glyph::params(d, p, true)?;
    let p = rewritten.as_ref().unwrap_or(p);
    super::text::validate_char_fill(d, &char_overrides(p.get("attrs"))?, "find.change")?;
    if let Some(n) = str_param(p, "charStyle").filter(|n| d.styles.char_style(n).is_none()) {
        return Err(bad("find.change", format!("no character style `{n}`")));
    }
    if let Some(n) = str_param(p, "paraStyle").filter(|n| d.styles.para(n).is_none()) {
        return Err(bad("find.change", format!("no paragraph style `{n}`")));
    }
    Ok(rewritten)
}

/// Refuses a Change All in `d` that [`change`] would refuse partway, before `d` is edited: one
/// whose replacements pass the Change All limit, put in a marker they don't keep from the match
/// (see [`Replacement::expand`]), or whose formatted clipboard copy would nest tables too deep in
/// a target it goes into. Returns whether `d` has a match the Change doesn't pass over. Run for
/// every document of an All Documents Change before the first one
/// changes, with the same accounting as [`change`]. A target that an earlier edit removes (a
/// footnote or anchored table whose marker a replacement deletes) is still checked, so this may
/// refuse what [`change`] alone would make: near the limit, or for a match in that target.
fn check_document_change(d: &Document, p: &Value, clip: &ChangeClip) -> Result<bool> {
    let rewritten = glyph::params(d, p, true)?;
    let p = rewritten.as_ref().unwrap_or(p);
    let re = search(p, d)?;
    let grep = bool_or(p, "grep", false) && re.re.is_some();
    let rep = replacement(p, re.re.is_some())?;
    let first_only = objects::bool_param(p, "first", "find.change")?.unwrap_or(false);
    let format_only = format_only(p)?;
    let deep = clip.slice.as_ref().map(|(sl, _)| sl).filter(|sl| sl.table_tree_depth() > 0);
    let clip_cost = clip.formatted_cost();
    let mut built = 0usize;
    let mut any = false;
    for (sid, cell, r) in document_targets(d) {
        let text = target_text(d, sid, cell, &r)?;
        let budget = MAX_CHANGE_BYTES.saturating_sub(built);
        let Some(story) = d.text_story(sid, cell) else { continue };
        let table = only_a_table(story);
        let skip = |m: &Range<usize>| !format_only && table(&(r.start + m.start..r.start + m.end));
        let edits = re.replacements(d, sid, cell, &r, text, &rep, clip.text(), grep, first_only, budget, &skip)?;
        let clips = edits.iter().map(|(_, e)| e.clip_at.len()).sum::<usize>();
        let matched = !edits.is_empty();
        any |= matched;
        if let Some(slice) = deep
            && clips > 0
        {
            super::edit::check_paste_depth(d, sid, cell, slice, "find.change")?;
        }
        if !format_only && !edits.is_empty() {
            let mut shifted: Vec<(Range<usize>, String)> = edits.into_iter().map(|(m, e)| (r.start + m.start..r.start + m.end, e.text)).collect();
            shifted.sort_by_key(|(range, _)| range.start);
            let clip_bytes = clips.saturating_mul(clip_cost);
            let room = budget.checked_sub(clip_bytes).ok_or_else(|| over_budget("the replacements", budget))?;
            built = built.saturating_add(check_normalized_budget(&story.text, &shifted, room)?).saturating_add(clip_bytes);
        }
        // As in `change`: `first` stops at the first target with a match.
        if first_only && matched {
            break;
        }
    }
    Ok(any)
}

/// Whether a Change only formats the found text: a Change Format with nothing in Change to, as
/// InDesign does.
fn format_only(p: &Value) -> Result<bool> {
    let attrs = p.get("attrs");
    let formats = !char_overrides(attrs)?.is_empty()
        || attrs.and_then(Value::as_object).is_some_and(|o| o.values().any(Value::is_null))
        || str_param(p, "charStyle").is_some()
        || str_param(p, "paraStyle").is_some();
    Ok(str_param(p, "change").unwrap_or("").is_empty() && formats)
}

fn change(s: &mut Session, p: &Value) -> Result<Value> {
    check_params(p, "find.change", true)?;
    // Change All in every document; Change (`found`) acts on the active one's selection.
    let found_only = objects::bool_param(p, "found", "find.change")?.unwrap_or(false);
    if all_documents::requested(p) && !found_only {
        return all_documents::change(s, p);
    }
    let rewritten = change_request(&s.doc()?.doc, p)?;
    let p = rewritten.as_ref().unwrap_or(p);
    let re = search(p, &s.doc()?.doc)?;
    re.check(&s.doc()?.doc.styles)?;
    // With no pattern (a Find Format alone), there are no regex captures, so Change stays literal.
    let grep = bool_or(p, "grep", false) && re.re.is_some();
    let rep = replacement(p, re.re.is_some())?;
    let clip = change_clipboard(s, p, &rep)?;
    let first_only = objects::bool_param(p, "first", "find.change")?.unwrap_or(false);
    let attrs = p.get("attrs").cloned();
    let over = char_overrides(attrs.as_ref())?;
    // A null attribute clears that override on the found text.
    let cleared: Vec<String> = attrs
        .as_ref()
        .and_then(Value::as_object)
        .map(|o| o.iter().filter(|(_, v)| v.is_null()).map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();
    let char_style = str_param(p, "charStyle").map(str::to_string);
    let para_style = str_param(p, "paraStyle").map(str::to_string);
    let format_only = format_only(p)?;
    // Whether the new text gets a format, so that putting back the same text is still a change.
    let formats = !over.is_empty() || !cleared.is_empty() || char_style.is_some() || para_style.is_some();
    let context = scope(s, p)?;
    let targets = context.targets.clone();
    // Change: only the text Find Next found, the selection, while it is still a match (as Find
    // Next defines one), with its replacement.
    let (found, found_out) = if found_only {
        let st = s.doc()?;
        let selected = st.selection.text.filter(|t| st.selection.cells.is_none() && !t.is_caret()).map(|t| (t.story, t.cell, t.range()));
        // A selection that is no longer a match changes nothing; a replacement that can't be made
        // (over the Change All limit, a failed search) is an error, not "no match".
        let mut hit = None;
        let mut table = None;
        if let Some((sid, cell, range)) = selected {
            for (tid, tcell, r) in &targets {
                if *tid != sid || *tcell != cell || range.start < r.start || r.end < range.end {
                    continue;
                }
                let Ok(text) = target_text(&st.doc, *tid, cell, r) else { continue };
                let local = range.start - r.start..range.end - r.start;
                if !format_only
                    && st.doc.text_story(sid, cell).is_some_and(|story| only_a_table(story)(&range))
                    && re.find_at(&st.doc, sid, cell, r, text, local.start)?.as_ref() == Some(&local)
                {
                    table = Some((sid, cell, range));
                    break;
                }
                if let Some((m, out)) = re.found_edit(&st.doc, *tid, cell, r, text, &local, &rep, clip.text(), grep)? {
                    hit = Some(((sid, cell, r.start + m.start..r.start + m.end), in_story(out, r.start)));
                    break;
                }
            }
        }
        if let Some((sid, cell, range)) = table {
            // Nothing is edited, and Find Next goes on after the table.
            let mut context = context;
            context.after_change(s.doc()?, sid, cell, &range, range.len(), &Removed::default());
            s.find_context = Some(context);
            return Ok(Outcome { tables_skipped: 1, ..Outcome::default() }.json());
        }
        match hit {
            Some((hit, out)) => (Some(hit), Some(out)),
            None => return Ok(json!({"count": 0})),
        }
    } else {
        (None, None)
    };
    let clip_cost = clip.formatted_cost();
    let ChangeClip { plain, slice, mut left_out } = clip;
    let clip_text = ClipText { plain: &plain, formatted_len: slice.as_ref().map(|(sl, _)| sl.text.len()) };
    let whole = context.domain != Domain::Selection;
    let unedited = s.doc()?.doc.clone();
    let (done, changed, removed) = s.edit(|d, sel| {
        let styles = d.styles.clone();
        let mut done = Outcome::default();
        let mut built = 0usize;
        let mut changed = None;
        // The formatted clipboard copy, adopted into this document before its first insert.
        let mut slice = slice.map(|(sl, source)| (sl, Some(source)));
        let mut clipped = false;
        // What the edits of this Change removed: each target is taken from the document as it
        // now is, and one in a removed story, note or table is gone.
        let mut removed = Removed::default();
        for (sid, cell, r) in targets {
            if found.as_ref().is_some_and(|(at, in_cell, _)| *at != sid || *in_cell != cell) {
                continue;
            }
            let Some(r) = removed.live_range(d, sid, cell, r, whole) else { continue };
            let Some(story) = d.text_story(sid, cell) else { continue };
            // Collect matches first (positions refer to the original text), apply back to front.
            let text = story.text.get(r.clone()).ok_or_else(|| bad("find", "invalid selection bounds or UTF-8 boundary"))?;
            let budget = MAX_CHANGE_BYTES.saturating_sub(built);
            let skipped = std::cell::Cell::new(0usize);
            let mut found_edits: Vec<(Range<usize>, Expanded)> = {
                let table = only_a_table(story);
                let skip = |m: &Range<usize>| {
                    let skip = !format_only && table(&(r.start + m.start..r.start + m.end));
                    skipped.set(skipped.get() + usize::from(skip));
                    skip
                };
                match (&found, &found_out) {
                    // Change: the found text alone, in the target it lies in.
                    (Some((_, _, range)), Some(out)) => {
                        if r.start <= range.start && range.end <= r.end {
                            vec![(range.clone(), out.clone())]
                        } else {
                            Vec::new()
                        }
                    }
                    _ => re
                        .replacements(d, sid, cell, &r, text, &rep, clip_text, grep, first_only, budget, &skip)?
                        .into_iter()
                        .map(|(m, out)| (r.start + m.start..r.start + m.end, in_story(out, r.start)))
                        .collect(),
                }
            };
            done.tables_skipped += skipped.get();
            found_edits.sort_by_key(|(range, _)| range.start);
            let captions = if format_only { Vec::new() } else { captions(story) };
            let matches = found_edits.len();
            let clips_here = found_edits.iter().any(|(_, e)| !e.clip_at.is_empty());
            if clips_here
                && let Some((sl, source)) = slice.as_mut()
                && let Some(source) = source.take()
            {
                super::edit::adopt_text(d, sl, &source);
            }
            let in_note = cell.is_some_and(|c| c.footnote_id().is_some());
            let (fitted, as_text) = match slice.as_ref().filter(|_| clips_here) {
                Some((sl, _)) => fit_clip(d, sid, cell, sl)?,
                None => (None, 0),
            };
            let copy = fitted.as_ref().or(slice.as_ref().map(|(sl, _)| sl)).filter(|_| clips_here);
            if copy.is_some_and(|copy| !copy.tables.is_empty()) {
                found_edits.retain(|(range, e)| !captions.iter().any(|c| c.parted_by(range, e)));
                done.returns_kept += matches - found_edits.len();
            }
            let mut edits: Vec<(Range<usize>, String)> = Vec::with_capacity(found_edits.len());
            let (mut clips, mut keeps) = (Vec::with_capacity(found_edits.len()), Vec::with_capacity(found_edits.len()));
            for (range, e) in found_edits {
                edits.push((range, e.text));
                clips.push(e.clip_at);
                keeps.push(e.kept);
            }
            // What the edits may remove, so the targets in it are passed over.
            let held = (!format_only && !edits.is_empty()).then(|| Removed::held(d, sid, cell));
            let clip_text = copy.map(|sl| sl.text.as_str());
            let Some(st) = d.text_story_mut(sid, cell) else { continue };
            // The copy as it goes in here; its tables are renumbered once the edits are made.
            let mut clip_in = copy.map(|copy| ClipIn { copy, tables: Default::default() });
            if !format_only {
                let clip_bytes = clips.iter().map(Vec::len).sum::<usize>().saturating_mul(clip_cost);
                let room = budget.checked_sub(clip_bytes).ok_or_else(|| over_budget("the replacements", budget))?;
                built = built.saturating_add(check_normalized_budget(&st.text, &edits, room)?).saturating_add(clip_bytes);
            }
            // The length each edit's new text ends up with, clipboard copies included; `None` for a
            // match left as it was.
            let mut new_lens: Vec<Option<usize>> = vec![None; edits.len()];
            let prevs = chars_before(&st.text, &edits, &clips, clip_text);
            for (k, (((range, new), clip_at), kept)) in edits.iter_mut().zip(clips.iter_mut()).zip(keeps.iter_mut()).enumerate().rev() {
                let changed = if format_only {
                    range.clone()
                } else {
                    let next = st.text.get(range.end..).and_then(|t| t.chars().next());
                    if new.contains(designcraft_doc::is_break_char) {
                        *new = end_paragraphs(new, next, clip_at, kept);
                    }
                    let prev = prevs.get(k).copied().flatten();
                    let isolated = isolate_table_anchors(new, prev, next, clip_text, clip_at, kept);
                    let returns = isolated.len() > new.len();
                    *new = isolated;
                    let old = st.text.get(range.clone()).unwrap_or_default();
                    if returns && !formats && clip_at.is_empty() && old == new {
                        // All it would take away is a return that gives a table its paragraph.
                        done.returns_kept += 1;
                        continue;
                    }
                    // Beside a table (now, or once every edit is made) or over one, only what
                    // differs is replaced; elsewhere the new text takes one format throughout.
                    let table = |c: Option<char>| c == Some(designcraft_doc::TABLE_ANCHOR);
                    let trim = !kept.is_empty()
                        || table(prev)
                        || table(next)
                        || table(st.text.get(..range.start).and_then(|t| t.chars().next_back()))
                        || old.contains(designcraft_doc::TABLE_ANCHOR);
                    let len = st.len();
                    // Over a footnote reference or an anchored object the change doesn't keep,
                    // the note or object goes too.
                    replace_keeping(st, range.clone(), new, kept, trim, clip_at, clip_in.as_mut())?;
                    if !clip_at.is_empty() {
                        clipped = true;
                        left_out |= in_note && fitted.as_ref().zip(slice.as_ref()).is_some_and(|(f, (sl, _))| f.text.len() < sl.text.len());
                        done.tables_as_text = done.tables_as_text.saturating_add(as_text.saturating_mul(clip_at.len()));
                    }
                    // From the story, which knows every return that went in.
                    range.start..(range.end + st.len()).saturating_sub(len)
                };
                new_lens[k] = Some(changed.len());
                // A paragraph style goes to the match's paragraphs, an empty match's (`^`) too;
                // character formatting needs characters.
                if let Some(n) = &para_style {
                    super::style::apply_para_style(st, &styles, n, &changed, false);
                }
                if !changed.is_empty() {
                    if let Some(n) = &char_style {
                        super::style::apply_char_style(st, &styles, n, &changed, false);
                    }
                    if !over.is_empty() || !cleared.is_empty() {
                        st.format_chars(changed, |f| {
                            f.over.merge(&over);
                            for k in &cleared {
                                let _ = f.over.set_json(k, &Value::Null);
                            }
                        });
                    }
                }
                done.count += 1;
            }
            let inserted = clip_in.map(|c| c.tables).unwrap_or_default();
            if let Some(t) = sel.text.as_mut().filter(|t| t.story == sid && t.cell == cell) {
                repair_selection(t, st);
            }
            for caption in &captions {
                caption.keep(st, &edits, &new_lens);
            }
            if !inserted.is_empty() {
                let kept = super::edit::anchored_table_ids(st).difference(&inserted).copied().collect();
                super::edit::fresh_pasted_tables(d, sid, cell, &kept)?;
            }
            if let Some(held) = &held {
                removed.record(d, sid, cell, held);
            }
            if cell.is_none() && !format_only {
                for ((range, _), len) in edits.iter().zip(&new_lens).rev() {
                    if let Some(len) = *len {
                        d.adjust_text_ranges(sid, range.clone(), len);
                    }
                }
            }
            // Change leaves the changed text selected.
            if let Some((_, _, range)) = &found
                && matches > 0
                && let Some(t) = sel.text.as_mut()
            {
                let len = new_lens.first().copied().flatten().unwrap_or(range.len());
                (t.anchor, t.focus) = (range.start, range.start + len);
                changed = Some(len);
            }
            // `first` is the first match of the whole search, not of each story.
            if first_only && matches > 0 {
                break;
            }
        }
        done.left_out = clipped && left_out;
        Ok((done, changed, removed))
    })?;
    if done.count == 0 {
        // Nothing was edited: no undo step.
        s.doc_mut()?.doc = unedited;
    }
    // Change: Find Next goes on after the changed text, in the search's domain.
    if let (Some((sid, cell, old)), Some(len)) = (&found, changed) {
        let mut context = context;
        context.after_change(s.doc()?, *sid, *cell, old, len, &removed);
        s.find_context = Some(context);
    }
    Ok(done.json())
}

fn find_next(s: &mut Session, p: &Value) -> Result<Value> {
    check_params(p, "find.next", false)?;
    let rewritten = glyph::params(&s.doc()?.doc, p, false)?;
    let p = rewritten.as_ref().unwrap_or(p);
    let re = search(p, &s.doc()?.doc)?;
    if all_documents::requested(p) {
        all_documents::check(s, &re)?;
    } else {
        re.check(&s.doc()?.doc.styles)?;
    }
    let mut context = scope(s, p)?;
    let st = s.doc()?;
    let mut hit = None;
    while let Some((sid, cell, r)) = context.order.get(context.target).and_then(|i| context.targets.get(*i)).cloned() {
        let text = target_text(&st.doc, sid, cell, &r)?;
        let from = context.offset.checked_sub(r.start).ok_or_else(|| bad("find", "invalid search cursor"))?;
        if text.get(from..).is_none() {
            return Err(bad("find", "invalid UTF-8 search cursor"));
        }
        if let Some(m) = re.find_at(&st.doc, sid, cell, &r, text, from)? {
            let (a, b) = (r.start + m.start, r.start + m.end);
            // Match find_iter/captures_iter: suppress an empty match adjacent to the
            // previous match's end, but keep adjacent nonempty matches.
            if m.is_empty() && context.last_match_end == Some(b) {
                context.advance_empty(text, m.end, b);
                continue;
            }
            hit = Some((sid, cell, a, b));
            context.last_match_end = Some(b);
            if m.is_empty() {
                context.advance_empty(text, m.end, b);
            } else {
                context.offset = b;
            }
            break;
        }
        context.advance_target();
    }
    let Some((sid, cell, a, b)) = hit else {
        // All Documents: on in the next document with a match, from its start.
        let mut docs_left = std::mem::take(&mut context.docs_left);
        if all_documents::next_document(s, p, &mut docs_left)? {
            return find_next(s, p);
        }
        s.find_context = Some(context);
        return Ok(Value::Null);
    };
    let frame = st.doc.story(sid).and_then(|x| x.frames.first().copied());
    let cell_json = cell.map(|c| json!({"table": c.table, "row": c.row, "col": c.col}));
    let stm = s.doc_mut()?;
    stm.selection = Selection::text(TextSel { story: sid, anchor: a, focus: b, frame, cell });
    stm.bump_revision();
    context.acknowledge(stm);
    s.find_context = Some(context);
    let mut out = json!({"story": sid.0, "start": a, "end": b});
    if let Some(c) = cell_json {
        out["cell"] = c;
    }
    if all_documents::requested(p) {
        out["document"] = json!(s.active_index().unwrap_or(0));
    }
    Ok(out)
}

mod all_documents;
mod glyph;
#[cfg(test)]
mod tests;

mod objects;

#[cfg(test)]
mod object_find_tests {
    use serde_json::json;

    use crate::Session;

    /// The Change All budget is shared across every story and table cell in one command, not reset
    /// per target.
    #[test]
    fn change_all_budget_is_shared_across_stories() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = designcraft_doc::StoryId(
            s.execute("frame.create", &json!({"rect": [36, 36, 200, 200], "content": "text", "text": "x"})).unwrap()["story"].as_u64().unwrap(),
        );
        let b = designcraft_doc::StoryId(
            s.execute("frame.create", &json!({"rect": [260, 36, 420, 200], "content": "text", "text": "x"})).unwrap()["story"].as_u64().unwrap(),
        );
        // Each story alone puts 33 MiB (under 64 MiB), together 66 MiB (over).
        let big = "y".repeat(33 << 20);
        for grep in [false, true] {
            let e = s.execute("find.change", &json!({"find": "x", "change": big, "grep": grep})).unwrap_err().to_string();
            // The message names the limit, and what the first story left of it.
            let remaining = super::MAX_CHANGE_BYTES - big.len();
            assert!(e.contains(&format!("would put more than {} bytes", super::MAX_CHANGE_BYTES)), "grep={grep}: {e}");
            assert!(e.contains(&format!("all but {remaining}")), "grep={grep}: {e}");
            let doc = &s.doc().unwrap().doc;
            assert_eq!(doc.story(a).unwrap().text, "x");
            assert_eq!(doc.story(b).unwrap().text, "x");
        }
        let r = s.execute("find.change", &json!({"find": "x", "change": "yy"})).unwrap();
        assert_eq!(r["count"], 2);
        let doc = &s.doc().unwrap().doc;
        assert_eq!(doc.story(a).unwrap().text, "yy");
        assert_eq!(doc.story(b).unwrap().text, "yy");
    }

    /// A GREP match that is empty (`^`, the start of each paragraph) gets the paragraph style:
    /// only character formatting needs characters.
    #[test]
    fn change_format_styles_paragraphs_of_empty_matches() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s
            .execute(
                "frame.create",
                &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "One
Two
Three"}),
            )
            .unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("style.paragraph.create", &json!({"name": "Method"})).unwrap();
        let r = s.execute("find.change", &json!({"find": "^", "change": "", "grep": true, "paraStyle": "Method"})).unwrap();
        assert_eq!(r["count"], 3);
        let story = s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert!(story.paras.iter().all(|p| p.style == "Method"), "{:?}", story.paras.iter().map(|p| &p.style).collect::<Vec<_>>());
        assert_eq!(
            story.text,
            "One
Two
Three"
        );
    }

    #[test]
    fn grep_minds_case_unless_told_not_to_and_text_does_not() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [50, 50, 500, 200], "content": "text", "text": "und Haus"})).unwrap();
        let mut count = |p: serde_json::Value| s.execute("find.find", &p).unwrap().as_array().unwrap().len();
        assert_eq!(count(json!({"find": "[[:upper:]]\\w+", "grep": true})), 1);
        assert_eq!(count(json!({"find": "haus", "grep": true})), 0);
        assert_eq!(count(json!({"find": "haus", "grep": true, "caseSensitive": false})), 1);
        assert_eq!(count(json!({"find": "(?i)haus", "grep": true})), 1);
        assert_eq!(count(json!({"find": "haus"})), 1);
        assert_eq!(count(json!({"find": "haus", "caseSensitive": true})), 0);
    }

    #[test]
    fn find_and_change_objects_by_attributes() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [10, 10, 50, 50], "content": "unassigned"})).unwrap()["id"].clone();
        let _b = s.execute("frame.create", &json!({"rect": [60, 10, 90, 50], "content": "unassigned"})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a]})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 60, 90, 90], "content": "text", "text": "t"})).unwrap();
        let r = s.execute("find.objects", &json!({"fill": "[Black]"})).unwrap();
        assert_eq!(r["ids"], json!([a]));
        assert_eq!(s.doc().unwrap().selection.items.len(), 1, "found objects are selected");
        assert_eq!(s.execute("find.objects", &json!({"kind": "text", "select": false})).unwrap()["ids"].as_array().unwrap().len(), 1);
        let c = s.execute("find.changeObjects", &json!({"kind": "shape", "change": {"opacity": 0.5}})).unwrap();
        assert_eq!(c["changed"], 2);
        assert_eq!(s.execute("find.objects", &json!({"opacity": 0.5, "select": false})).unwrap()["ids"].as_array().unwrap().len(), 2);
    }
}
