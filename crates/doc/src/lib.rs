//! The DesignCraft document model (pure data + serde).
//!
//! A [`Document`] holds spreads of pages, parent ("master") spreads, layers, stories, styles,
//! swatches, sections and embedded assets. Spreads, items and stories are `Arc`-shared so an
//! edit clones only what it touches and undo snapshots are O(1).
//!
//! Coordinates are points, y down. Each spread has its own space: pages sit side by side from
//! x = 0 with their tops at y = 0. Items live in spread space via `Item::xf`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod anchored;
pub mod arabic;
pub mod arrow;
pub mod asset_data;
pub mod assets;
pub mod attrs;
pub mod build;
pub mod cjk;
pub mod cjk_settings;
pub mod datamerge;
mod edit;
pub mod endnotes;
pub mod file_info;
pub mod flattener_settings;
pub mod flex;
pub mod framegrid;
pub mod generated;
pub mod ids;
pub mod index;
pub mod item;
pub mod items;
pub mod marks;
pub mod mojikumi;
pub mod notes;
pub mod numbering;
pub mod otf;
pub mod output;
mod owners;
pub mod page;
pub mod page_label;
mod page_moves;
pub mod page_range;
pub mod preflight;
pub mod presets;
mod printed_parents;
pub mod ruby;
pub mod selection;
mod slice;
pub mod stories;
pub mod story;
pub mod structure;
pub mod styles;
mod swatch_refs;
pub mod table;
pub mod time;
pub mod vars;
mod visibility;
pub mod xref;

use std::collections::BTreeMap;
use std::sync::Arc;

pub use anchored::{AnchorPosition, AnchoredObject, OBJECT_MARK};
pub use asset_data::{AssetData, LinkedSource, SourceKey, Unavailable, WeakAssetData};
pub use assets::{AssetIndex, PLACEHOLDER_WEIGHT, crossbar, find_same_asset, insert_asset, remap_story_assets, story_asset_refs};
pub use attrs::*;
pub use datamerge::{
    DataField, DataFieldKind, DataMerge, DataSource, Delimiter, DelimiterOrigin, Fingerprint, MergeOptions, Placeholder, PlaceholderAnchor,
    PlaceholderRole, SourceStatus,
};
pub use designcraft_color as color;
pub use designcraft_geom as geom;
pub use edit::{Gap, ItemLoc, ItemPath, SpreadRef, hit_descendant, item_hit as edit_hit, item_pick as edit_pick};
pub use endnotes::{ENDNOTE_REF, EditorialNote, EndnoteOptions, NOTE_MARK};
pub use file_info::FileInfo;
pub use flattener_settings::FlattenerSettings;
pub use flex::{FlexAlign, FlexDirection, FlexJustify, FlexLayout, FlexSize};
pub use framegrid::FrameGrid;
pub use ids::*;
pub use index::{INDEX_MARK, IndexRef};
pub use item::*;
pub use items::{ItemFlags, ItemList};
pub use marks::{
    AttrSpan, POINT_MARKS, PointAt, PointKind, PointPath, TextMove, is_bound_marker, is_standalone_marker, is_story_marker, without_markers,
};
pub use notes::{
    CustomMarks, FOOTNOTE_REF, FOOTNOTE_TABLE, Footnote, FootnoteOptions, MAX_CUSTOM_MARKS, MAX_MARK_CHARS, MAX_MARK_STYLE_CHARS, MarksAfter,
    NoteMark,
};
pub use output::{DocOutput, OutputKind, OutputParams, PdfExportOutput, PrintOutput};
pub use owners::PageOwners;
pub use page::*;
pub use page_label::{LabelSource, PageLabel};
pub use selection::*;
pub use stories::StoryMap;
pub use story::*;
pub use structure::{
    MAX_STRUCTURE_DEPTH, PRESET_TAGS, ParaRole, PresetTag, StructNode, StructRole, XmlContent, XmlElement, pdf_para_role, preset, struct_role,
};
pub use styles::*;
pub use swatch_refs::AdoptedStyles;
pub use table::*;
pub use xref::{ANCHOR_MARK, CrossRef, TextAnchor, XREF_MARK, XrefFormat};

use designcraft_color::Swatch;
use designcraft_geom::Unit;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum DocError {
    #[error("no such item {0}")]
    NoItem(ItemId),
    #[error("no such story {0}")]
    NoStory(StoryId),
    #[error("no such page {0}")]
    NoPage(usize),
    #[error("no such layer {0}")]
    NoLayer(LayerId),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, DocError>;

/// Largest `next_id` a valid document has (ids count up from it; 2^53 also stays exact in JSON
/// readers that use doubles).
pub const MAX_NEXT_ID: u64 = 1 << 53;

/// The highest id a replaced state of a document handed out: undo, redo or a rollback put back an
/// earlier state, whose `next_id` is below ids that copies, button actions or cross-references may
/// still name. Allocation counts up from above it ([`Document::id_base`]), so no id is handed out
/// twice in a session.
///
/// Clones share one floor, so every snapshot of a document (its undo history, a rollback copy)
/// sees it rise without being changed. Not part of the document's value: equality ignores it,
/// files don't store it, and a document read from a file starts with its own.
#[derive(Clone, Debug, Default)]
pub struct IdFloor(Arc<std::sync::atomic::AtomicU64>);

impl IdFloor {
    pub fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Raise the floor to `id` (never lowers it).
    pub fn raise(&self, id: u64) {
        self.0.fetch_max(id, std::sync::atomic::Ordering::Relaxed);
    }
}

impl PartialEq for IdFloor {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Edit › Transparency Blend Space: the colour space transparency is flattened in (CMYK for
/// print documents, RGB for screen ones, as InDesign defaults).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BlendSpace {
    #[default]
    Cmyk,
    Rgb,
}

/// Preferences › Units & Increments › Origin: what the rulers and X/Y fields measure from
/// (before the zero point moves it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RulerOrigin {
    /// The top-left corner of the spread's pages.
    #[default]
    Spread,
    /// The top-left corner of each page.
    Page,
    /// The spine, at the top of the spread.
    Spine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Intent {
    #[default]
    Print,
    Web,
    Mobile,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GridRelative {
    #[default]
    TopOfPage,
    TopMargin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BaselineGrid {
    pub start: f64,
    pub increment: f64,
    pub relative_to: GridRelative,
    pub color: [u8; 3],
    /// Hidden below this zoom (1.0 = 100%).
    pub view_threshold: f64,
}

impl Default for BaselineGrid {
    fn default() -> Self {
        BaselineGrid { start: 36.0, increment: 12.0, relative_to: GridRelative::TopOfPage, color: [140, 205, 230], view_threshold: 0.75 }
    }
}

/// The most baseline grid lines drawn on a page: one per point of the tallest page (216 in).
pub const MAX_BASELINES: usize = 216 * 72;

/// Baseline grid lines inside a page, measured from its top: `start + n * increment` for n >= 0 (the bottom
/// edge is not a line), `start` from [`BaselineGrid::origin`]. Lines above the page are skipped without
/// walking them, however far up the start is.
pub fn baseline_grid_lines(start: f64, increment: f64, height: f64) -> impl Iterator<Item = f64> {
    let step = increment.max(1.0);
    let first = if start < 0.0 { start.rem_euclid(step) } else { start };
    (0..MAX_BASELINES).map(move |n| first + n as f64 * step).take_while(move |y| *y < height)
}

impl BaselineGrid {
    /// The grid's lines on `page`, measured down from the page top.
    pub fn lines(&self, page: &page::Page) -> impl Iterator<Item = f64> + use<> {
        baseline_grid_lines(self.origin(page), self.increment, page.height)
    }

    /// The first grid line on `page`, measured down from the page top: `start` from the top of
    /// the page or from its top margin. The other lines follow every `increment` below it.
    pub fn origin(&self, page: &page::Page) -> f64 {
        match self.relative_to {
            GridRelative::TopOfPage => self.start,
            GridRelative::TopMargin => self.start + page.margins.top,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DocumentGrid {
    pub horizontal: f64,
    pub vertical: f64,
    pub subdivisions: u32,
    pub color: [u8; 3],
    pub in_back: bool,
}

impl Default for DocumentGrid {
    fn default() -> Self {
        DocumentGrid { horizontal: 72.0, vertical: 72.0, subdivisions: 8, color: [200, 200, 200], in_back: true }
    }
}

/// A named numbered list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NumberedList {
    pub name: String,
    /// Numbering continues from story to story (in page order).
    pub continue_across_stories: bool,
}

/// A conditional-text condition: its indicator colour (screen only) and whether text with it shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    pub name: String,
    pub color: [u8; 3],
    pub visible: bool,
}

/// One layout of the document: absolute pages `start..end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutRange {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// Reads one hyphenation exception entry: the lowercase word and its breaks, each a char
/// position in that word with a rank from 1 (best) to 3 (poorest).
///
/// A run of k tildes inside the word is a break of rank `min(k, 3)`; `\~` is a tilde that belongs
/// to the word. A tilde before the first letter means never hyphenate (`Some(vec![])`), and
/// tildes after the last letter are ignored. An entry with no tilde at all means never hyphenate
/// when `no_tilde_never` is set (the document's exception list), else `None`: a plain word that
/// hyphenates by the usual rules (a user dictionary's added words).
///
/// One pass over the entry, so a long entry full of breaks reads in time linear in its length.
pub fn parse_hyphenation_exception(entry: &str, no_tilde_never: bool) -> (String, Option<Vec<(usize, u8)>>) {
    let mut word = String::new();
    // The word's length in chars, kept as it grows.
    let mut len = 0;
    let mut breaks = Vec::new();
    let mut tildes = 0u8;
    let (mut any_tilde, mut never) = (false, false);
    let mut chars = entry.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c == '~' {
            tildes = tildes.saturating_add(1);
            any_tilde = true;
            continue;
        }
        let c = if c == '\\' && chars.peek() == Some(&'~') {
            chars.next();
            '~'
        } else {
            c
        };
        if tildes > 0 {
            if len == 0 {
                never = true;
            } else {
                breaks.push((len, tildes.min(3)));
            }
            tildes = 0;
        }
        for l in c.to_lowercase() {
            word.push(l);
            len += 1;
        }
    }
    let breaks = if never || (!any_tilde && no_tilde_never) {
        Some(Vec::new())
    } else if any_tilde {
        Some(breaks)
    } else {
        None
    };
    (word, breaks)
}

/// A hyphenation exception map: each lowercase word with its breaks (see
/// [`parse_hyphenation_exception`]). An empty list means never hyphenate.
pub type ExceptionMap = std::collections::HashMap<String, Vec<(usize, u8)>>;

/// The key of a per-language word list for a run's language (a document language name, a BCP-47
/// tag, or `*`): the lower-case tag that `spelling.status` reports, `en-us` for English with no
/// tag, `*` for All Languages. None for No Language and languages without a tag.
pub fn language_key(language: &str) -> Option<String> {
    let name = language.trim();
    if name == "*" {
        return Some("*".to_owned());
    }
    match language_tag(name) {
        Some(tag) => Some(tag.to_lowercase()),
        None if name.starts_with("English") => Some("en-us".to_owned()),
        None => None,
    }
}

/// The keys whose lists apply to a run with language key `key`, most specific first: `fr-ca`,
/// then its primary subtag `fr`, then `*`.
pub fn key_chain(key: &str) -> Vec<String> {
    let mut chain = vec![key.to_owned()];
    if let Some((primary, _)) = key.split_once('-') {
        chain.push(primary.to_owned());
    }
    if key != "*" {
        chain.push("*".to_owned());
    }
    chain
}

/// Which hyphenation exception lists compose a document (Preferences › Dictionary › Compose
/// Using). See [`Document::hyphenation_exceptions_for`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComposeUsing {
    /// The user dictionaries' exceptions only.
    UserDictionary,
    /// The document's exceptions only.
    Document,
    /// The document's entry for a word, else the user dictionaries'.
    #[default]
    Both,
}

impl ComposeUsing {
    pub fn is_both(&self) -> bool {
        *self == ComposeUsing::Both
    }
}

/// One user dictionary's words, as the session read them from its file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DictionaryWords {
    /// The language key the dictionary applies to ([`language_key`]); `*` for every language.
    pub language: String,
    /// Added words, as written.
    pub added: Vec<String>,
    /// Removed words: misspelled even when a language's dictionary knows them.
    pub removed: Vec<String>,
    /// Hyphenation exceptions: added entries with tildes (`ex~am~ple`). Their words also count as
    /// added words. An entry without a tilde is a plain word that hyphenates by the usual rules.
    pub exceptions: Vec<String>,
}

/// The user dictionaries every open document uses beside its own word lists, and the session's
/// ignored words. The engine gives every open document the session's value
/// ([`Document::dictionaries`]); it is never saved with a document.
#[derive(Clone, Debug, Default)]
pub struct UserDictionaries {
    /// In check order: within a language key, the order of the user's list.
    pub dictionaries: Vec<DictionaryWords>,
    /// Ignored words per language key, for this session only.
    pub ignored: BTreeMap<String, Vec<String>>,
    /// Changes whenever anything above changes; 0 for none. Composition caches and equality
    /// compare it instead of the lists.
    pub generation: u64,
}

impl PartialEq for UserDictionaries {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
    }
}

impl UserDictionaries {
    /// Whether any user dictionary holds a hyphenation exception.
    pub fn has_exceptions(&self) -> bool {
        self.dictionaries.iter().any(|d| !d.exceptions.is_empty())
    }

    /// The user dictionaries' exceptions for text with language key `key`: the dictionaries of
    /// each key of its [`key_chain`] in turn, each key's in list order. The first that has a word
    /// decides its breaks.
    pub fn exceptions_for(&self, key: &str) -> ExceptionMap {
        let mut map = ExceptionMap::new();
        for k in key_chain(key) {
            for entry in self.dictionaries.iter().filter(|d| d.language == k).flat_map(|d| &d.exceptions) {
                if let (word, Some(breaks)) = parse_hyphenation_exception(entry, false) {
                    map.entry(word).or_insert(breaks);
                }
            }
        }
        map
    }
}

impl Document {
    /// A stroke type with named styles resolved (unknown names draw solid).
    pub fn stroke_kind(&self, t: &StrokeType) -> StrokeType {
        match t {
            StrokeType::Style { name } => self
                .stroke_styles
                .iter()
                .find(|s| s.name == *name)
                .map(|s| s.kind.clone())
                .filter(|k| !matches!(k, StrokeType::Style { .. }))
                .unwrap_or(StrokeType::Solid),
            t => t.clone(),
        }
    }

    /// Hyphenation exceptions by lowercase word: each break position (a char index) with its rank,
    /// 1 best to 3 poorest. Empty = never hyphenate. See [`parse_hyphenation_exception`].
    pub fn hyphenation_exception_map(&self) -> ExceptionMap {
        self.hyphenation_exceptions
            .iter()
            .filter_map(|e| {
                let (word, breaks) = parse_hyphenation_exception(e, true);
                breaks.map(|b| (word, b))
            })
            .collect()
    }

    /// The hyphenation exceptions that compose text with language key `key` ([`language_key`];
    /// `*` for a language without one), by [`DocSettings::compose_using`]: the document's list,
    /// the user dictionaries' for the key's chain ([`UserDictionaries::exceptions_for`]), or both,
    /// where the document's entry for a word wins, so the file breaks the same wherever it opens.
    pub fn hyphenation_exceptions_for(&self, key: &str) -> ExceptionMap {
        match self.settings.compose_using {
            ComposeUsing::Document => self.hyphenation_exception_map(),
            ComposeUsing::UserDictionary => self.dictionaries.exceptions_for(key),
            ComposeUsing::Both => {
                let mut map = self.dictionaries.exceptions_for(key);
                map.extend(self.hyphenation_exception_map());
                map
            }
        }
    }

    /// Is text with these conditions hidden? (Conditioned text shows while any of its conditions
    /// is visible.)
    pub fn conditions_hide(&self, conds: &[String]) -> bool {
        !conds.is_empty() && conds.iter().all(|c| self.conditions.iter().any(|x| x.name == *c && !x.visible))
    }

    /// Is text with character format `f`, in a paragraph whose base character attributes are
    /// `base` (`Styles::resolve_para`), left off the page: hidden by its effective conditions
    /// (the paragraph's and character style's included) or marked deleted? Exports leave it out
    /// as composition does.
    pub fn hides_run(&self, base: &CharProps, f: &CharFormat) -> bool {
        let props = self.styles.resolve_char(base, f);
        props.change == ChangeMark::Deleted || self.conditions_hide(&props.conditions)
    }

    /// The byte ranges of `st` that show, in order: the runs [`Self::hides_run`] hides left out.
    /// Paragraphs and runs are walked together, once; take it once per story.
    pub fn visible_spans(&self, st: &Story) -> Vec<std::ops::Range<usize>> {
        let mut out: Vec<std::ops::Range<usize>> = Vec::new();
        let runs: Vec<(std::ops::Range<usize>, &CharFormat)> = st.runs().collect();
        let mut k = 0;
        for (pi, pr) in st.para_ranges().iter().enumerate() {
            let base = st.paras.get(pi).map(|pf| self.styles.resolve_para(pf).1).unwrap_or_default();
            while runs.get(k).is_some_and(|(rr, _)| rr.end <= pr.start) {
                k += 1;
            }
            for (rr, f) in runs.iter().skip(k).take_while(|(rr, _)| rr.start < pr.end) {
                let (a, b) = (rr.start.max(pr.start), rr.end.min(pr.end));
                if a >= b || self.hides_run(&base, f) {
                    continue;
                }
                match out.last_mut() {
                    Some(last) if last.end == a => last.end = b,
                    _ => out.push(a..b),
                }
            }
        }
        out
    }

    /// The text of `st` within `range` that lies in `spans` ([`Self::visible_spans`] of `st`).
    pub fn visible_text(st: &Story, spans: &[std::ops::Range<usize>], range: std::ops::Range<usize>) -> String {
        let first = spans.partition_point(|s| s.end <= range.start);
        let mut out = String::new();
        for s in spans.iter().skip(first).take_while(|s| s.start < range.end) {
            if let Some(t) = st.text.get(s.start.max(range.start)..s.end.min(range.end)) {
                out.push_str(t);
            }
        }
        out
    }
}

/// Ink Manager settings for output, by swatch name. Output applies them through a
/// `craft_prepress::InkSet` built from the document (`designcraft_pdf::inks`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InkManager {
    /// All Spots to Process.
    pub all_to_process: bool,
    /// Spot inks converted to process one by one.
    pub to_process: Vec<String>,
    /// Ink Alias: (spot ink, the ink it prints on).
    pub aliases: Vec<(String, String)>,
    /// Per-ink settings that differ from the defaults, in the order they were first set.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inks: Vec<InkSettings>,
}

/// One ink's output and trapping settings. Entries equal to the defaults are not kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InkSettings {
    /// The ink: `Cyan`, `Magenta`, `Yellow`, `Black`, or a spot ink's name as its swatch (or a
    /// placed graphic) names it.
    pub name: String,
    /// Output makes a plate for this ink.
    pub print: bool,
    /// Neutral density typed by the user; `None` uses the ink's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neutral_density: Option<f32>,
}

impl Default for InkSettings {
    fn default() -> Self {
        InkSettings { name: String::new(), print: true, neutral_density: None }
    }
}

impl InkSettings {
    fn is_default(&self) -> bool {
        self.print && self.neutral_density.is_none()
    }
}

/// The four process ink names, in plate order.
pub const PROCESS_INKS: [&str; 4] = ["Cyan", "Magenta", "Yellow", "Black"];

/// `name` as a process ink name in title case, when it is one in any ASCII case. Commands
/// accept process names in any case; the document stores and matches them in title case only,
/// as output does: a spot ink named `cyan` has a plate of its own.
pub fn process_ink_name(name: &str) -> Option<&'static str> {
    PROCESS_INKS.into_iter().find(|p| p.eq_ignore_ascii_case(name))
}

/// Whether `name` is one of the four process ink names, exactly.
pub fn is_process_ink(name: &str) -> bool {
    PROCESS_INKS.contains(&name)
}

impl InkManager {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.inks.iter().position(|s| s.name == name)
    }

    /// The settings stored for ink `name`, matched exactly.
    pub fn settings(&self, name: &str) -> Option<&InkSettings> {
        self.position(name).map(|i| &self.inks[i])
    }

    /// Changes `name`'s settings with `f`, adding an entry when there is none. An entry left equal to the defaults is removed, so a document whose
    /// inks were changed back saves as one that never changed them.
    pub fn set(&mut self, name: &str, f: impl FnOnce(&mut InkSettings)) {
        let i = match self.position(name) {
            Some(i) => i,
            None => {
                self.inks.push(InkSettings { name: name.to_string(), ..InkSettings::default() });
                self.inks.len() - 1
            }
        };
        f(&mut self.inks[i]);
        if self.inks[i].is_default() {
            self.inks.remove(i);
        }
    }

    /// Whether output makes a plate for `name`.
    pub fn prints(&self, name: &str) -> bool {
        self.settings(name).is_none_or(|s| s.print)
    }

    /// Whether `self` and `other` print the same colours: they differ at most in per-ink print
    /// and density settings, which change neither rendering nor composite output.
    pub fn same_output_colors(&self, other: &InkManager) -> bool {
        self.all_to_process == other.all_to_process && self.to_process == other.to_process && self.aliases == other.aliases
    }
}

/// XML tags and mappings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct XmlSettings {
    pub root: String,
    pub tags: Vec<XmlTag>,
    /// Paragraph style → tag: tagged frames' paragraphs become elements of that name.
    pub style_map: Vec<(String, String)>,
    /// The loaded Document Type Definition (its text), for validation.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub dtd: String,
    /// Structure elements by id (ids start at 1; 0 means the root).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub elements: BTreeMap<u64, XmlElement>,
    /// The root element's children, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub root_children: Vec<u64>,
}

impl XmlSettings {
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.style_map.is_empty() && self.root.is_empty() && self.dtd.is_empty() && self.elements.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlTag {
    pub name: String,
    pub color: [u8; 3],
}

/// An article: objects in reading order; `export` includes it when exporting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Article {
    pub name: String,
    pub items: Vec<ItemId>,
    #[serde(default = "yes")]
    pub export: bool,
}

/// A Swatches panel colour group: a named folder of swatches (by name).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorGroup {
    pub name: String,
    pub swatches: Vec<String>,
}

/// Preferences › Advanced Type (stored with the document, like InDesign).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdvancedType {
    pub superscript_size: f64,
    pub superscript_position: f64,
    pub subscript_size: f64,
    pub subscript_position: f64,
}

impl Default for AdvancedType {
    fn default() -> Self {
        AdvancedType { superscript_size: 58.3, superscript_position: 33.3, subscript_size: 58.3, subscript_position: 33.3 }
    }
}

/// File → Document Setup + the guide/grid/unit preferences stored with the document.
/// Where a document's chapter number comes from (Numbering & Section Options › Document Chapter
/// Numbering). A book's Update Numbering resolves it in book order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChapterSource {
    /// Automatic Chapter Numbering: one more than the previous document in the book (1 first).
    #[default]
    Automatic,
    /// Start Chapter Numbering at `chapter_number`.
    UserDefined,
    /// Same as Previous Document in the Book: the document continues its chapter.
    SameAsPrevious,
}

/// EPUB Export Options › Split Document: where a reflowable EPUB starts a new content file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EpubSplit {
    /// One content file.
    #[default]
    Off,
    /// Single Paragraph Style: a file starts before each paragraph of the named style.
    Style(String),
    /// Based on Paragraph Style Export Tags: a file starts before each paragraph of a style whose
    /// Export Tagging has Split Document on.
    ExportTags,
}

impl EpubSplit {
    pub fn is_off(&self) -> bool {
        *self == EpubSplit::Off
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DocSettings {
    pub intent: Intent,
    pub page_width: f64,
    pub page_height: f64,
    pub facing_pages: bool,
    /// Binding: Right to Left — page 1 is a left page and spreads read from right to left.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub right_to_left_binding: bool,
    pub primary_text_frame: bool,
    /// Bleed: top, bottom, inside, outside.
    pub bleed: [f64; 4],
    pub slug: [f64; 4],
    pub horizontal_units: Unit,
    pub vertical_units: Unit,
    pub baseline_grid: BaselineGrid,
    pub grid: DocumentGrid,
    /// Pasteboard extent around spreads (horizontal, vertical).
    pub pasteboard: (f64, f64),
    pub margin_color: [u8; 3],
    pub column_color: [u8; 3],
    pub bleed_color: [u8; 3],
    pub slug_color: [u8; 3],
    pub keyboard_increment: f64,
    /// Kerning/Tracking increment (Alt+Left/Right in text), in 1/1000 em.
    pub kerning_increment: f64,
    /// Named lists (Type › Bulleted & Numbered Lists › Define Lists).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<NumberedList>,
    /// The story in the primary text frames (Smart Text Reflow adds and removes pages for it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_story: Option<StoryId>,
    /// Chapter number (Numbering & Section Options › Document Chapter Numbering): the one set by
    /// Start Chapter Numbering at, or the one a book last gave the document.
    pub chapter_number: u32,
    /// The chapter number's style (Chapter Number variables, cross-references).
    pub chapter_style: NumberStyle,
    /// Where the chapter number comes from.
    pub chapter_source: ChapterSource,
    /// Object › Effects › Global Light: the angle (degrees) shadows that use it share.
    pub global_light: f64,
    /// Preferences › Advanced Type: superscript and subscript size and position (percent of the
    /// font size).
    pub advanced_type: AdvancedType,
    /// Edit › Transparency Blend Space.
    pub blend_space: BlendSpace,
    /// Preferences › Appearance of Black: [Black] at 100% overprints (Overprint Preview, output).
    pub overprint_black: bool,
    /// Type › Track Changes: edits are recorded as inserted / deleted text.
    pub track_changes: bool,
    /// Preferences › Composition › Draw Missing Glyphs from Fallback Fonts: characters the
    /// applied font lacks are drawn from other fonts. Off (InDesign's behaviour, and new
    /// documents'), they are drawn as the font's missing-glyph box and Preflight lists them.
    /// Documents saved before the setting existed read as on, the way they were drawn.
    #[serde(default = "yes")]
    pub glyph_fallback: bool,
    /// What the rulers measure from before the zero point moves it.
    pub ruler_origin: RulerOrigin,
    /// The rulers' zero point: points right of and below the ruler origin (`ruler_origin`).
    /// One per document, at the same place on every spread (and page, for a page origin). X/Y
    /// fields measure from it.
    #[serde(skip_serializing_if = "is_origin")]
    pub zero_point: [f64; 2],
    /// Lock Zero Point: dragging from the ruler corner leaves it where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub zero_point_locked: bool,
    /// View › Grids & Guides › Lock Column Guides (IDML `ColumnGuideLocked`): column guides can't
    /// be dragged. On in new documents, as in InDesign.
    #[serde(skip_serializing_if = "is_true")]
    pub column_guides_locked: bool,
    /// Pages panel › Allow Document Pages to Shuffle: whether the spreads this document gets from
    /// now on shuffle. Each spread's own flag decides how it behaves.
    #[serde(skip_serializing_if = "is_true")]
    pub shuffle_pages: bool,
    /// The fill and stroke new shapes are drawn with: what the Tools panel's proxy shows and sets
    /// with nothing selected (InDesign's document defaults).
    pub new_object: NewObjectColors,
    /// EPUB Export Options › Split Document.
    #[serde(skip_serializing_if = "EpubSplit::is_off")]
    pub epub_split: EpubSplit,
    /// Output settings kept with the document (`document.outputSettings`); empty in documents that never set them.
    #[serde(skip_serializing_if = "DocOutput::is_empty")]
    pub output: DocOutput,
    /// Preferences › Dictionary › Compose Using: which hyphenation exception lists compose the
    /// document.
    #[serde(skip_serializing_if = "ComposeUsing::is_both")]
    pub compose_using: ComposeUsing,
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_origin(p: &[f64; 2]) -> bool {
    p[0] == 0.0 && p[1] == 0.0
}

/// The colours and stroke defaults of new shapes (see [`DocSettings::new_object`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewObjectColors {
    pub fill: String,
    pub fill_tint: f32,
    pub stroke: String,
    pub stroke_tint: f32,
    #[serde(skip_serializing_if = "is_default_stroke_weight")]
    pub stroke_weight: f64,
    #[serde(rename = "strokeType", skip_serializing_if = "is_default_stroke_type")]
    pub stroke_type: StrokeType,
    #[serde(skip_serializing_if = "is_default_stroke_align")]
    pub stroke_align: StrokeAlign,
    #[serde(skip_serializing_if = "is_default_cap")]
    pub stroke_cap: Cap,
    #[serde(skip_serializing_if = "is_default_join")]
    pub stroke_join: Join,
    #[serde(skip_serializing_if = "is_default_miter_limit")]
    pub stroke_miter_limit: f64,
    #[serde(skip_serializing_if = "is_default_arrowhead")]
    pub stroke_start: Arrowhead,
    #[serde(skip_serializing_if = "is_default_arrowhead")]
    pub stroke_end: Arrowhead,
    #[serde(skip_serializing_if = "is_default_gap_swatch")]
    pub gap_swatch: String,
    #[serde(skip_serializing_if = "is_one_f32")]
    pub gap_tint: f32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gap_overprint: bool,
}

fn is_default_stroke_weight(w: &f64) -> bool {
    *w == 1.0
}

fn is_default_stroke_type(t: &StrokeType) -> bool {
    matches!(t, StrokeType::Solid)
}

fn is_default_stroke_align(a: &StrokeAlign) -> bool {
    *a == StrokeAlign::Center
}

fn is_default_cap(c: &Cap) -> bool {
    *c == Cap::Butt
}

fn is_default_join(j: &Join) -> bool {
    *j == Join::Miter
}

fn is_default_miter_limit(m: &f64) -> bool {
    *m == 4.0
}

fn is_default_arrowhead(a: &Arrowhead) -> bool {
    *a == Arrowhead::None
}

fn is_default_gap_swatch(s: &str) -> bool {
    s == designcraft_color::swatch::NONE
}

fn is_one_f32(v: &f32) -> bool {
    *v == 1.0
}

impl Default for NewObjectColors {
    /// No fill and a 1 pt black stroke, as new documents have.
    fn default() -> Self {
        let s = Stroke::default();
        NewObjectColors {
            fill: "[None]".into(),
            fill_tint: 1.0,
            stroke: s.swatch,
            stroke_tint: s.tint,
            stroke_weight: s.weight,
            stroke_type: s.kind,
            stroke_align: s.align,
            stroke_cap: s.cap,
            stroke_join: s.join,
            stroke_miter_limit: s.miter_limit,
            stroke_start: s.start,
            stroke_end: s.end,
            gap_swatch: s.gap_swatch,
            gap_tint: s.gap_tint,
            gap_overprint: s.gap_overprint,
        }
    }
}

impl NewObjectColors {
    /// The default stroke applied to newly drawn shapes and paths.
    pub fn to_stroke(&self) -> Stroke {
        Stroke {
            swatch: self.stroke.clone(),
            tint: self.stroke_tint,
            weight: self.stroke_weight,
            kind: self.stroke_type.clone(),
            align: self.stroke_align,
            cap: self.stroke_cap,
            join: self.stroke_join,
            miter_limit: self.stroke_miter_limit,
            start: self.stroke_start,
            end: self.stroke_end,
            gap_swatch: self.gap_swatch.clone(),
            gap_tint: self.gap_tint,
            gap_overprint: self.gap_overprint,
            ..Stroke::default()
        }
    }

    /// Copy `s` into the stroke defaults for new shapes.
    pub fn set_stroke(&mut self, s: &Stroke) {
        self.stroke = s.swatch.clone();
        self.stroke_tint = s.tint;
        self.stroke_weight = s.weight;
        self.stroke_type = s.kind.clone();
        self.stroke_align = s.align;
        self.stroke_cap = s.cap;
        self.stroke_join = s.join;
        self.stroke_miter_limit = s.miter_limit;
        self.stroke_start = s.start;
        self.stroke_end = s.end;
        self.gap_swatch = s.gap_swatch.clone();
        self.gap_tint = s.gap_tint;
        self.gap_overprint = s.gap_overprint;
    }
}

impl Default for DocSettings {
    fn default() -> Self {
        DocSettings {
            intent: Intent::Print,
            page_width: 612.0,
            page_height: 792.0,
            facing_pages: true,
            right_to_left_binding: false,
            primary_text_frame: false,
            bleed: [0.0; 4],
            slug: [0.0; 4],
            horizontal_units: Unit::Picas,
            vertical_units: Unit::Picas,
            baseline_grid: BaselineGrid::default(),
            grid: DocumentGrid::default(),
            pasteboard: (72.0, 72.0),
            margin_color: [255, 56, 255],
            column_color: [166, 40, 255],
            bleed_color: [255, 72, 103],
            slug_color: [100, 188, 221],
            keyboard_increment: 1.0,
            kerning_increment: 20.0,
            primary_story: None,
            lists: Vec::new(),
            chapter_number: 1,
            chapter_style: NumberStyle::Arabic,
            chapter_source: ChapterSource::Automatic,
            global_light: 120.0,
            advanced_type: AdvancedType::default(),
            blend_space: BlendSpace::Cmyk,
            overprint_black: true,
            track_changes: false,
            glyph_fallback: false,
            ruler_origin: RulerOrigin::Spread,
            zero_point: [0.0, 0.0],
            zero_point_locked: false,
            column_guides_locked: true,
            shuffle_pages: true,
            new_object: NewObjectColors::default(),
            epub_split: EpubSplit::Off,
            output: DocOutput::default(),
            compose_using: ComposeUsing::Both,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    /// Selection / frame-edge colour.
    pub color: [u8; 3],
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "yes")]
    pub printable: bool,
    #[serde(default = "yes")]
    pub show_guides: bool,
    /// Lock Guides: the layer's ruler guides can't be moved or deleted.
    #[serde(default)]
    pub lock_guides: bool,
    #[serde(default)]
    pub suppress_wrap_when_hidden: bool,
}

impl Layer {
    /// Do the objects on this layer wrap text? Those on a hidden layer too, unless the layer
    /// suppresses their wrap (Layer Options › Suppress Text Wrap When Layer Is Hidden), as in
    /// InDesign.
    pub fn wraps_text(&self) -> bool {
        self.visible || !self.suppress_wrap_when_hidden
    }
}

fn yes() -> bool {
    true
}

/// InDesign's layer colour sequence (names are the conventional colour names).
pub const LAYER_COLORS: &[(&str, [u8; 3])] = &[
    ("Light Blue", [43, 155, 255]),
    ("Red", [255, 0, 0]),
    ("Green", [79, 255, 79]),
    ("Blue", [0, 0, 255]),
    ("Yellow", [255, 255, 79]),
    ("Magenta", [255, 79, 255]),
    ("Cyan", [0, 255, 255]),
    ("Gray", [128, 128, 128]),
    ("Black", [0, 0, 0]),
    ("Orange", [255, 102, 0]),
    ("Dark Green", [0, 84, 0]),
    ("Teal", [0, 153, 153]),
    ("Tan", [204, 153, 102]),
    ("Brown", [153, 51, 0]),
    ("Violet", [153, 51, 255]),
    ("Gold", [255, 153, 0]),
];

/// What an output's working copy of a document makes of an asset. [`AssetRole::File`] in every
/// document that isn't such a copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AssetRole {
    /// A placed file, drawn as it is.
    #[default]
    File,
    /// A placed file whose graphics are drawn as crossed frames
    /// ([`Document::with_placeholder_graphics`]).
    Placeholder,
    /// A picture the output itself made of the page's objects (flattened transparency, soft
    /// effects), at the resolution chosen for that.
    Rendered,
}

/// An embedded file (placed image / PDF). Bytes are stored next to the JSON in the native format.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: AssetId,
    pub name: String,
    pub mime: String,
    /// Original location on disk (Links panel), if linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The size and modification time the linked file had when `data` was read from it, or when
    /// it was last found to hold `data`: link status compares these first instead of reading a
    /// large file from a network share again. They are the file's only together with `link` and
    /// `data`: a new link goes through [`Asset::set_link`], and whoever replaces `data` sets or
    /// clears them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_fingerprint: Option<Fingerprint>,
    /// `link` relative to the document's folder, for finding the file after both moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_relative: Option<String>,
    /// The linked file's content hash (`sha256:` and hex digits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_hash: Option<String>,
    /// Whether a save writes the bytes into the document or only the link to them.
    #[serde(default, skip_serializing_if = "Storage::is_embedded")]
    pub storage: Storage,
    /// A small bitmap placed from a file that the document keeps a copy of ([`Storage::Embedded`])
    /// while still following its file: the link record stays, its status is the file's (OK,
    /// Modified, Missing), and Update reads the file again. Drawing and output use the copy.
    /// Readers that don't know the field see a plain embedded graphic.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_embedded: bool,
    /// A small preview drawn while the full file can't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    #[serde(skip)]
    pub data: AssetData,
    /// Set only in an output's working copy of the document.
    #[serde(skip)]
    pub role: AssetRole,
    /// Pixel size for raster images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<(u32, u32)>,
    /// The page shown from a multi-page PDF (0-based; Image Import Options).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub page: u32,
    /// Image Import Options › Crop to: the page box a placed PDF shows.
    #[serde(default, skip_serializing_if = "PdfCrop::is_crop")]
    pub pdf_crop: PdfCrop,
    /// Where the `pdf_crop` box sits on the page as rendered (its visible crop box, rotated as it
    /// displays): left, top, right, bottom as fractions of the page's width and height. Graphic
    /// space (0,0)-(w,h) spans this box. `None`: the whole page, or a Bounding Box crop not
    /// measured yet (`designcraft_render::shown_box` measures it when the graphic is drawn).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_box: Option<[f64; 4]>,
    /// A Bounding Box crop's box as recorded when the PDF was placed: x0, y0, x1, y1 in the page's
    /// user space (points, y up), which IDML writes as the graphic's `GraphicBounds` Left, Top,
    /// Right and Bottom. A package read in gives the box its document recorded; placing or
    /// relinking a file records the box measured on it, and updating a changed file keeps the box
    /// while the new drawing fits in it. The placement's size and position were set against it, so
    /// drawing takes it for the crop when it lies on the page and holds all the page draws
    /// (`designcraft_render::shown_box`); a file that changed since is measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_recorded_box: Option<[f64; 4]>,
}

/// An asset's bytes for output ([`Asset::output_bytes`]) and what to tell the user about them.
pub struct OutputBytes {
    pub bytes: std::sync::Arc<Vec<u8>>,
    /// A warning to report: the file on disk replaced a changed original, or the proxy stands in
    /// for a missing one.
    pub warning: Option<String>,
    /// The bytes are the asset's preview, not the original (a missing or unreadable link).
    pub proxied: bool,
}

impl Asset {
    /// The bytes an export uses: the original (a changed linked file's current bytes, with a
    /// warning), or for a missing or unreadable one its proxy, with a warning. `Err` when
    /// there is neither.
    pub fn output_bytes(&self) -> std::result::Result<OutputBytes, Unavailable> {
        match self.data.load_for_output() {
            Ok((bytes, false)) => Ok(OutputBytes { bytes, warning: None, proxied: false }),
            Ok((bytes, true)) => Ok(OutputBytes {
                bytes,
                warning: Some(format!("the linked file `{}` has changed; the file on disk is used", self.name)),
                proxied: false,
            }),
            Err(e) => {
                let proxy = self.proxy.as_ref().and_then(|p| p.data.load().ok());
                match proxy {
                    Some(bytes) => Ok(OutputBytes {
                        bytes,
                        warning: Some(format!("the linked file `{}` is unavailable ({e}); its preview is used", self.name)),
                        proxied: true,
                    }),
                    None => Err(e),
                }
            }
        }
    }

    /// The part of the page a placed PDF shows, when [`Asset::pdf_box`] holds a usable box.
    pub fn shown_box(&self) -> Option<[f64; 4]> {
        self.shown(self.pdf_box?)
    }

    /// `b` as the part of the page this asset shows: a usable box of a placed PDF.
    pub fn shown(&self, b: [f64; 4]) -> Option<[f64; 4]> {
        // A box under 1/10000 of the page, or far outside it, would blow the page up to sizes
        // nothing can draw.
        let usable = b.iter().all(|v| v.is_finite() && v.abs() <= 1e3) && b[2] - b[0] >= 1e-4 && b[3] - b[1] >= 1e-4;
        (usable && self.mime == "application/pdf").then_some(b)
    }

    /// A Bounding Box crop ([`PdfCrop::ContentVisible`], [`PdfCrop::ContentAll`]) whose box isn't
    /// stored yet: finding it needs the page's drawing interpreted.
    pub fn content_box_pending(&self) -> bool {
        self.pdf_box.is_none() && matches!(self.pdf_crop, PdfCrop::ContentVisible | PdfCrop::ContentAll) && self.mime == "application/pdf"
    }
}

/// Where a save keeps an asset's bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Storage {
    /// In the document.
    #[default]
    Embedded,
    /// In the linked file only.
    Linked,
}

impl Storage {
    fn is_embedded(&self) -> bool {
        *self == Storage::Embedded
    }
}

/// A linked asset's preview image. Its bytes are stored next to the JSON, like asset bytes.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proxy {
    pub mime: String,
    pub pixels: (u32, u32),
    /// The preview's encoded bytes, under a key of their own (decoded images are cached by it).
    #[serde(skip)]
    pub data: AssetData,
}

impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Proxy").field("mime", &self.mime).field("pixels", &self.pixels).field("len", &self.data.len()).finish()
    }
}

/// Image Import Options › Crop to: which box of a PDF page a placed PDF shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PdfCrop {
    /// The crop box: the page as PDF readers show it.
    #[default]
    Crop,
    Art,
    Trim,
    Bleed,
    Media,
    /// The bounds of what the page draws, with the layers the PDF shows by default.
    ContentVisible,
    /// The bounds of what the page draws, with every layer on.
    ContentAll,
}

impl PdfCrop {
    pub const ALL: [PdfCrop; 7] =
        [PdfCrop::ContentVisible, PdfCrop::ContentAll, PdfCrop::Crop, PdfCrop::Art, PdfCrop::Trim, PdfCrop::Bleed, PdfCrop::Media];

    /// The name commands and files use (`crop`, `trim`, `contentVisible`…).
    pub fn name(self) -> &'static str {
        match self {
            PdfCrop::Crop => "crop",
            PdfCrop::Art => "art",
            PdfCrop::Trim => "trim",
            PdfCrop::Bleed => "bleed",
            PdfCrop::Media => "media",
            PdfCrop::ContentVisible => "contentVisible",
            PdfCrop::ContentAll => "contentAll",
        }
    }

    pub fn from_name(name: &str) -> Option<PdfCrop> {
        PdfCrop::ALL.into_iter().find(|c| c.name() == name)
    }

    fn is_crop(&self) -> bool {
        *self == PdfCrop::Crop
    }
}

/// What an [`AlphaOutline`] follows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OutlineKind {
    /// The pixels more opaque than the threshold (Alpha Channel).
    Alpha,
    /// The pixels darker than 255 minus the threshold over white (Detect Edges).
    Edges,
    /// A path saved in the image (Image Path), by name: empty for the image's clipping path, or
    /// its first path when it has none.
    Path(String),
}

/// Image Path: why a contour follows the frame instead of a path saved in the image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathFallback {
    /// The image's paths can't be read; the reason, in English.
    Unreadable(String),
    /// The image is a linked file whose bytes aren't in memory (missing, or too large to keep),
    /// so its paths haven't been read.
    NotLoaded,
    /// The image has no saved paths.
    NoPaths,
    /// No saved path has this name.
    NoPathNamed(String),
    /// The path of this name has no closed shape to wrap around.
    NotClosed(String),
    /// The path of this name has more elements than a contour can follow.
    TooComplex(String),
}

impl PathFallback {
    /// What the user is told, in English: the key the interface translates. `{name}` stands for
    /// the path's name and `{reason}` for why the paths can't be read ([`PathFallback::fill`]).
    pub fn message(&self) -> &'static str {
        match self {
            PathFallback::Unreadable(_) => "The image's paths can't be read ({reason}). Text wraps around the frame.",
            PathFallback::NotLoaded => "The linked image isn't loaded, so its paths can't be read. Text wraps around the frame.",
            PathFallback::NoPaths => "The image has no saved paths. Text wraps around the frame.",
            PathFallback::NoPathNamed(_) => "The image has no path named “{name}”. Text wraps around the frame.",
            PathFallback::NotClosed(_) => "The path “{name}” has no closed shape. Text wraps around the frame.",
            PathFallback::TooComplex(_) => "The path “{name}” is too complex to follow. Text wraps around the frame.",
        }
    }

    /// `text`, [`PathFallback::message`] or its translation, with its placeholders filled in.
    pub fn fill(&self, text: &str) -> String {
        match self {
            PathFallback::Unreadable(reason) => text.replace("{reason}", reason),
            PathFallback::NotLoaded | PathFallback::NoPaths => text.to_owned(),
            PathFallback::NoPathNamed(name) | PathFallback::NotClosed(name) | PathFallback::TooComplex(name) => text.replace("{name}", name),
        }
    }
}

/// The outline a contour text wrap follows around a raster image, in the image's pixel space
/// (0..width, 0..height): the outline of its visible pixels (Text Wrap › Contour › Alpha
/// Channel), of its detected edges (Detect Edges), or a path saved in it (Image Path). Derived
/// from the image, so not saved: the engine traces it again when a document opens.
#[derive(Clone, Debug)]
pub struct AlphaOutline {
    pub asset: AssetId,
    pub kind: OutlineKind,
    /// The threshold it was traced at; 0 for an Image Path outline.
    pub threshold: u8,
    pub width: u32,
    pub height: u32,
    /// The outer boundaries of the visible areas.
    pub outer: designcraft_geom::PathData,
    /// The boundaries of transparent holes those areas enclose (wound the other way).
    pub holes: designcraft_geom::PathData,
    /// The image data it was traced from: a relink or link update replaces the asset's data
    /// under the same id, and the outline is traced again.
    pub source: SourceKey,
    /// Detect Edges: the colour settings generation (`designcraft_color::cms::generation`) it was
    /// traced under, since a CMYK image's colours over white depend on them; 0 for Alpha Channel.
    pub colour: u64,
    /// Image Path: the names of the paths saved in the image, in file order (empty for the
    /// other kinds).
    pub paths: Vec<String>,
    /// Image Path: the index in `paths` of the image's clipping path.
    pub clipping: Option<usize>,
    /// Image Path: why the outline is empty and the contour follows the frame.
    pub fallback: Option<PathFallback>,
    /// A number no other outline traced in this process has ([`AlphaOutline::next_serial`]):
    /// composition caches compare it to tell a new outline from the one they used.
    pub serial: u64,
}

impl AlphaOutline {
    /// A serial number for a new outline, unique within the process.
    pub fn next_serial() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    /// Traced from `data`, the asset's current image data.
    pub fn traced_from(&self, data: &AssetData) -> bool {
        self.source == data.key()
    }
}

impl PartialEq for AlphaOutline {
    fn eq(&self, other: &Self) -> bool {
        (self.asset, &self.kind, self.threshold, self.width, self.height) == (other.asset, &other.kind, other.threshold, other.width, other.height)
            && self.outer == other.outer
            && self.holes == other.holes
            && self.source == other.source
            && self.paths == other.paths
            && self.clipping == other.clipping
            && self.fallback == other.fallback
    }
}

/// MIME type of an asset holding the ICC bytes of a document profile
/// ([`Document::color_profiles`]): kept with the document, never a link.
pub const ICC_PROFILE_MIME: &str = "application/vnd.iccprofile";

impl Asset {
    /// The ICC bytes of a document profile, which the Links panel, link checks and Package leave out.
    pub fn is_icc_profile(&self) -> bool {
        self.mime == ICC_PROFILE_MIME
    }

    /// An embedded asset holding the ICC bytes of the document profile `name`.
    pub fn icc_profile(id: AssetId, name: &str, bytes: Vec<u8>) -> Asset {
        Asset { id, name: name.into(), mime: ICC_PROFILE_MIME.into(), data: AssetData::embedded(bytes), ..Default::default() }
    }

    /// Forget the file the asset's bytes came from: its path, size and time, and content hash.
    /// The caller makes the bytes the document's own.
    pub fn clear_link(&mut self) {
        self.set_link(None, None);
        self.link_relative = None;
        self.link_hash = None;
        self.auto_embedded = false;
    }

    /// A raster image (PNG, JPEG, GIF, WebP, TIFF, BMP, PSD), as opposed to a PDF, EPS or SVG.
    pub fn is_raster(&self) -> bool {
        matches!(
            self.mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/tiff" | "image/bmp" | "image/vnd.adobe.photoshop"
        )
    }
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub title: String,
    /// File › File Info.
    #[serde(default, skip_serializing_if = "FileInfo::is_empty")]
    pub file_info: FileInfo,
    pub settings: DocSettings,
    pub spreads: Vec<Arc<Spread>>,
    pub parents: Vec<Arc<Spread>>,
    /// Top of the list = frontmost layer (Layers panel order).
    pub layers: Vec<Layer>,
    pub stories: StoryMap,
    pub styles: Arc<Styles>,
    pub swatches: Vec<Swatch>,
    /// Swatches panel colour groups (folders), in panel order; swatches not in a group sit at
    /// the top level.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub color_groups: Vec<ColorGroup>,
    /// XML: the tags (Tags panel) and the paragraph style → tag map (Map Styles to Tags).
    #[serde(default, skip_serializing_if = "XmlSettings::is_empty")]
    pub xml: XmlSettings,
    /// Articles panel: named reading-order lists of objects (EPUB / HTML export order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub articles: Vec<Article>,
    /// Custom stroke styles (Object › Stroke Styles).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stroke_styles: Vec<StrokeStyleDef>,
    /// Named presets kept with the document, by preset kind (kinds that travel).
    #[serde(default, skip_serializing_if = "presets::DocPresets::is_empty")]
    pub presets: presets::DocPresets,
    /// The preflight switch and profile chosen for the document, as last saved. An open document's
    /// live choice is the session's (`designcraft_engine::cmd::preflight::DocPreflight`).
    #[serde(default, skip_serializing_if = "preflight::PreflightState::is_empty", deserialize_with = "preflight::readable")]
    pub preflight_state: preflight::PreflightState,
    /// Ink Manager: spot inks printed as process, and spot inks aliased to others.
    #[serde(default, skip_serializing_if = "InkManager::is_default")]
    pub inks: InkManager,
    /// Edit › Assign Profiles: the document's own RGB and CMYK profiles and intents. Empty: the
    /// working settings apply.
    #[serde(default, skip_serializing_if = "designcraft_color::cms::DocProfiles::is_empty")]
    pub color_profiles: designcraft_color::cms::DocProfiles,
    /// Document Endnote Options, and the story shown in the endnote frame (generated).
    #[serde(default)]
    pub endnote_options: EndnoteOptions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endnote_story: Option<StoryId>,
    /// Conditional text conditions; text whose conditions are all hidden isn't composed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Condition>,
    pub sections: Vec<Section>,
    #[serde(default)]
    pub assets: BTreeMap<AssetId, Arc<Asset>>,
    /// Contour outlines of placed images (see [`AlphaOutline`]), sorted by asset, kind and
    /// threshold, at most one for each. Not saved.
    #[serde(skip)]
    pub alpha_outlines: Vec<Arc<AlphaOutline>>,
    /// How many of the last `spreads` are parent spreads laid out to print ([`Self::with_parent_pages`]). Not saved, so no
    /// file can have any.
    #[serde(skip)]
    pub laid_parents: usize,
    /// Hyperlinks (Window → Interactive → Hyperlinks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hyperlinks: Vec<Hyperlink>,
    /// Data merge: the linked table, placeholders, and the last merge options.
    #[serde(default, skip_serializing_if = "DataMerge::is_empty")]
    pub data_merge: DataMerge,
    /// PDF bookmarks (Window → Interactive → Bookmarks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<Bookmark>,
    /// Words added to the document's user dictionary (spelling).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_words: Vec<String>,
    /// Words removed from the document's dictionary: flagged as misspelled even when a language's
    /// dictionary knows them, and never suggested. Lower-case; a word is never in both this list
    /// and `user_words`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_words: Vec<String>,
    /// Hyphenation exceptions: `ex~am~ple` breaks only at its tildes, `~` best, `~~` second
    /// choice, `~~~` poor but acceptable. A leading `~` or no `~` at all means never hyphenate.
    /// `\~` is a literal tilde in the word. See [`parse_hyphenation_exception`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hyphenation_exceptions: Vec<String>,
    /// The session's user dictionaries and ignored words (spelling and, by
    /// [`DocSettings::compose_using`], hyphenation). Not saved: the engine sets it on every open
    /// document, outside the undo history.
    #[serde(skip)]
    pub dictionaries: Arc<UserDictionaries>,
    /// The generated tables of contents (Layout → Table of Contents), kept for Update. Files
    /// written before a document could hold several have one `toc` object.
    #[serde(default, alias = "toc", deserialize_with = "one_or_many_tocs", skip_serializing_if = "Vec::is_empty")]
    pub tocs: Vec<Toc>,
    /// Saved TOC styles: named table of contents settings to generate from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toc_styles: Vec<TocStyle>,
    /// Text variable definitions (instances in stories are `vars::var_char(index)`).
    #[serde(default = "vars::defaults")]
    pub text_variables: Vec<vars::TextVariable>,
    /// Type › Document Footnote Options.
    #[serde(default)]
    pub footnote_options: FootnoteOptions,
    /// Cross-reference formats (Type › Hyperlinks & Cross-References › Cross-Reference Formats).
    #[serde(default = "xref::default_formats")]
    pub xref_formats: Vec<XrefFormat>,
    /// The generated index (kept for Update Index).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<index::IndexSpec>,
    /// Creation / last save time (Unix seconds, UTC).
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub modified: i64,
    pub next_id: u64,
    /// Ids an undone or rolled-back state of this document handed out; see [`IdFloor`]. Not saved.
    #[serde(skip)]
    pub id_floor: IdFloor,
    /// Every cell says in [`Cell::style_direct`] whether its style is direct. False only in a
    /// document deserialized from a file written before cells did, until
    /// [`Document::settle_read_cell_styles`] infers it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cell_style_direct: bool,
    /// While the document is open, the font scope of the fonts it brought (its `Document Fonts`
    /// folder): composition, export and the font menus look its fonts up there. 0: none. Not
    /// saved.
    #[serde(skip)]
    pub font_scope: u32,
}

/// What a hyperlink is attached to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum HyperlinkSource {
    Item { id: ItemId },
    Text { story: StoryId, start: usize, end: usize },
}

/// Where a hyperlink goes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum HyperlinkDest {
    Url(String),
    Email(String),
    /// Absolute page index.
    Page(usize),
    /// A text anchor ([`TextAnchor::id`]), as a cross-reference targets one. The page is
    /// whichever page the anchor's text has landed on when the document is exported, so the link
    /// follows its destination as the text reflows (#1446).
    Anchor(u64),
}

/// Whether a URL may be used as an external link. Only web and mail schemes are allowed: a
/// `file:`, `javascript:` or UNC link can make a recipient's PDF viewer contact an attacker.
pub fn is_safe_link_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    !rest.is_empty()
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "mailto")
}

/// Whether a file path a button action stores (Open File, a destination in another document) may
/// be kept: a relative path with no root, a drive-absolute one (`C:\a`, `C:/a`), or a
/// root-absolute one (`/a`, `\a`), local on the system that wrote it. Everything else could make
/// a recipient's viewer, or the app, reach another host or a system device, as
/// [`is_safe_link_url`] guards against for links: a URL scheme (anything before `:` but a single
/// drive letter), a network share (`\\host`, `//host`), a device or namespace prefix (`?` or `.`
/// as the first component after a root: `\\?\`, `\\.\`, `\??\`, `\.\` and their `/` forms) and a
/// drive letter without a root (`C:a`, relative to a folder the path doesn't name). Leading or
/// trailing whitespace is refused too: a viewer may trim it and then read a scheme
/// (" javascript:x").
pub fn is_safe_file_path(path: &str) -> bool {
    let separator = |c: char| c == '/' || c == '\\';
    let mut chars = path.chars();
    let (first, second, third) = (chars.next(), chars.next(), chars.next());
    let rooted = first.is_some_and(separator);
    let share = rooted && second.is_some_and(separator);
    let device = rooted && path.get(1..).and_then(|rest| rest.split(separator).next()).is_some_and(|c| c == "." || c.contains('?'));
    let drive = first.is_some_and(|c| c.is_ascii_alphabetic()) && second == Some(':');
    let drive_relative = drive && !third.is_some_and(separator);
    let scheme = path.split_once(':').is_some_and(|(head, _)| {
        let mut h = head.chars();
        let looks_like_scheme =
            h.next().is_some_and(|c| c.is_ascii_alphabetic()) && h.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        looks_like_scheme && head.len() != 1
    });
    let padded = path.trim() != path;
    !path.is_empty() && !padded && !path.chars().any(char::is_control) && !share && !device && !drive_relative && !scheme
}

/// `path` as a PDF file specification string (ISO 32000-1 7.11.2): `/` separators, and a drive
/// letter as the first component (`C:\a.pdf` is `/C/a.pdf`). `None` when [`is_safe_file_path`]
/// refuses it, or when it has a root but no drive letter: in a file specification the first
/// component of `/a/b` names a volume, which a viewer may read as a network host, and the PDF
/// has no form for "the root of this system".
pub fn pdf_file_path(path: &str) -> Option<String> {
    if !is_safe_file_path(path) {
        return None;
    }
    let p = path.replace('\\', "/");
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return Some(format!("/{}/{}", &p[..1], p[2..].trim_start_matches('/')));
    }
    (!p.starts_with('/')).then_some(p)
}

impl HyperlinkDest {
    /// The name a hyperlink is given when none is supplied.
    pub fn label(&self) -> String {
        match self {
            HyperlinkDest::Url(u) | HyperlinkDest::Email(u) => u.clone(),
            HyperlinkDest::Page(p) => format!("Page {}", p + 1),
            HyperlinkDest::Anchor(a) => format!("Anchor {a}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hyperlink {
    pub id: u64,
    pub name: String,
    pub source: HyperlinkSource,
    pub dest: HyperlinkDest,
    /// IDML `Visible`: InDesign draws a box round the link. Kept for IDML only.
    #[serde(default = "visible_when_unsaved")]
    pub visible: bool,
}

/// A file saved before `visible` existed does not say what an imported link looked like, and
/// IDML export wrote every link of it as visible, so it still does.
fn visible_when_unsaved() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TocEntry {
    /// Paragraph style whose paragraphs are listed.
    pub style: String,
    /// 1-based nesting level.
    #[serde(default = "one")]
    pub level: u8,
    /// Paragraph style of this style's entries; `None` is the generated "TOC Level n" style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_style: Option<String>,
    #[serde(default)]
    pub page_number: TocPageNumber,
    /// Text between the entry and its page number; `None` is a tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator: Option<String>,
    /// Character style of the page number; `None` is [None].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number_style: Option<String>,
    /// Character style of the separator; `None` is [None].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator_style: Option<String>,
    /// Sort Entries in Alphabetical Order: this style's entries are listed alphabetically among
    /// their siblings instead of in page order.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sort: bool,
}

impl TocEntry {
    pub fn new(style: impl Into<String>, level: u8) -> Self {
        Self {
            style: style.into(),
            level,
            entry_style: None,
            page_number: TocPageNumber::After,
            separator: None,
            page_number_style: None,
            separator_style: None,
            sort: false,
        }
    }
}

/// Where an entry's page number goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TocPageNumber {
    #[default]
    After,
    Before,
    None,
}

fn one() -> u8 {
    1
}

/// `tocs` as a list, or as the single object (or null) of older files.
fn one_or_many_tocs<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<Toc>, D::Error> {
    struct Tocs;
    impl<'de> serde::de::Visitor<'de> for Tocs {
        type Value = Vec<Toc>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a table of contents, a list of them, or null")
        }
        fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Vec<Toc>, E> {
            Ok(Vec::new())
        }
        fn visit_none<E: serde::de::Error>(self) -> std::result::Result<Vec<Toc>, E> {
            Ok(Vec::new())
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> std::result::Result<Vec<Toc>, A::Error> {
            Ok(vec![Toc::deserialize(serde::de::value::MapAccessDeserializer::new(map))?])
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> std::result::Result<Vec<Toc>, A::Error> {
            Vec::<Toc>::deserialize(serde::de::value::SeqAccessDeserializer::new(seq))
        }
    }
    d.deserialize_any(Tocs)
}

/// At most this many saved TOC styles, and entries in a TOC or TOC style.
pub const MAX_TOC_STYLES: usize = 64;
pub const MAX_TOC_ENTRIES: usize = 64;

/// Names a saved TOC style can't have: the default TOC style's, as interchange files write it.
pub fn reserved_toc_style_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("[Default]") || name.eq_ignore_ascii_case("$ID/DefaultTOCStyleName")
}

/// A saved TOC style: the settings a table of contents is generated from, under a name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TocStyle {
    pub name: String,
    pub title: String,
    /// Paragraph style of the title; `None` is the generated "TOC Title" style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_style: Option<String>,
    pub entries: Vec<TocEntry>,
    #[serde(default)]
    pub page_numbers: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub create_bookmarks: bool,
    /// The scope of the tables made from it.
    #[serde(default, skip_serializing_if = "TocScope::is_current_document")]
    pub scope: TocScope,
    /// Imported IDML `IncludeBookDocuments` preference, as on [`Toc`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idml_include_book_documents: Option<bool>,
}

/// Sources included when regenerating a table of contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TocScope {
    #[default]
    CurrentDocument,
    EntireBook,
}

impl TocScope {
    pub fn is_current_document(&self) -> bool {
        *self == TocScope::CurrentDocument
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Toc {
    #[serde(default)]
    pub scope: TocScope,
    /// Imported IDML `IncludeBookDocuments` preference, independent of execution scope.
    /// Entire Book execution exports true; otherwise this value is retained (absent defaults
    /// to false). This interchange preference alone does not require a newer native reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idml_include_book_documents: Option<bool>,
    pub story: StoryId,
    /// The saved TOC style it was made from; `None` when it was made from the dialog's or
    /// command's own settings, or its style was deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    pub title: String,
    pub entries: Vec<TocEntry>,
    #[serde(default)]
    pub page_numbers: bool,
    /// Paragraph style of the title; `None` is the generated "TOC Title" style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_style: Option<String>,
    /// Generate a nested PDF outline from the included paragraphs when the TOC is updated.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub create_bookmarks: bool,
    /// The absolute page index each entry of the table points at, in the order of the story: one per
    /// entry paragraph, so the title's paragraph has none. Generating and updating the table write it
    /// with the page numbers it prints, and like them (and [`Bookmark::page`]) it says where the
    /// headings were at that time. An exported PDF links the entries to these pages.
    ///
    /// Empty for an Entire Book table, whose entries lie in other documents, and for a table from a
    /// file saved before this was stored or from an interchange file, until it is next updated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entry_pages: Vec<usize>,
    /// A fingerprint of the text of the entry paragraphs as of the last update
    /// ([`Toc::entries_fingerprint`]), written with `entry_pages`. An exported PDF links the entries
    /// only while the story still has it: lines swapped or retyped by hand would otherwise link to
    /// other entries' pages.
    ///
    /// `None` for a table with no `entry_pages`, and for one from a file saved before this was
    /// stored, until it is next updated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_text: Option<u64>,
}

/// The offset basis and prime of 64-bit FNV-1a ([`fnv1a_64`]).
const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0000_0100_0000_01b3;

/// 64-bit FNV-1a of `bytes`. Written out here because [`Toc::entry_text`] saves it in files: it has
/// to be the same on every platform and in every build, which the standard library's hashers don't
/// promise.
fn fnv1a_64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(FNV1A_64_OFFSET_BASIS, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(FNV1A_64_PRIME))
}

impl Toc {
    /// A fingerprint of the text of the table's entries in `story`, the table's story: everything
    /// after the title's paragraph, so each heading's text, the separator and the page number.
    /// Neither the title nor any formatting is part of it. Updating the table stores it in
    /// `entry_text`, and the PDF export compares it with that.
    pub fn entries_fingerprint(&self, story: &Story) -> u64 {
        let entries = if self.title.is_empty() { story.text.as_str() } else { story.text.split_once('\n').map_or("", |(_, entries)| entries) };
        fnv1a_64(entries.as_bytes())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub name: String,
    /// Absolute page index.
    pub page: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Bookmark>,
    /// Owned by the generated TOCs, so updating them preserves manual bookmarks.
    ///
    /// Stored only in native files. Bookmarks (and so this flag) are not written to or read
    /// from IDML yet, so after an IDML round trip the next TOC update builds the outline fresh.
    /// If IDML bookmark import is added, imported bookmarks arrive with this flag false and the
    /// next update would keep them as manual and add a second, duplicate outline. That import
    /// must set this flag on the bookmarks the TOC generated (for example by matching them to
    /// the TOC entries) when the TOC has `create_bookmarks` on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated_by_toc: bool,
}

impl Document {
    /// The table of contents whose text is `story`.
    pub fn toc_of_story(&self, story: StoryId) -> Option<&Toc> {
        self.tocs.iter().find(|t| t.story == story)
    }

    /// The index in `tocs` of the table of contents the selection is in: text in its story, or
    /// one of its frames. Tables whose story was deleted are never found.
    pub fn toc_at(&self, sel: &Selection) -> Option<usize> {
        let frames = sel.items.iter().filter_map(|id| self.item(*id).and_then(|i| i.text_frame()).map(|t| t.story));
        let anchored = sel.anchored.and_then(|a| a.object(self)).and_then(|o| o.item.text_frame()).map(|t| t.story);
        let mut stories = sel.text.as_ref().map(|t| t.story).into_iter().chain(frames).chain(anchored);
        stories.find_map(|sid| self.tocs.iter().position(|t| t.story == sid && self.story(sid).is_some()))
    }

    /// Allocate a fresh id.
    pub fn alloc(&mut self) -> u64 {
        self.next_id = self.id_base() + 1;
        self.next_id
    }

    /// Where allocation counts up from: `next_id`, or the [`IdFloor`] when that is higher.
    pub fn id_base(&self) -> u64 {
        self.next_id.max(self.id_floor.get())
    }

    /// Before another state of this document replaces this one: the ids it handed out stay taken
    /// in every state that shares its [`IdFloor`].
    pub fn keep_ids_taken(&self) {
        self.id_floor.raise(self.next_id);
    }

    pub fn page_count(&self) -> usize {
        self.spreads.iter().map(|s| s.pages.len()).sum()
    }

    /// (spread index, page index within spread) for an absolute page index.
    pub fn page_loc(&self, abs: usize) -> Option<(usize, usize)> {
        let mut n = 0;
        for (si, s) in self.spreads.iter().enumerate() {
            if abs < n + s.pages.len() {
                return Some((si, abs - n));
            }
            n += s.pages.len();
        }
        None
    }

    /// Absolute index of the first page of spread `si`.
    pub fn first_page_of_spread(&self, si: usize) -> usize {
        self.spreads[..si.min(self.spreads.len())].iter().map(|s| s.pages.len()).sum()
    }

    pub fn page(&self, abs: usize) -> Option<&Page> {
        let (s, p) = self.page_loc(abs)?;
        self.spreads[s].pages.get(p)
    }

    /// Iterate all pages with their absolute index and spread index.
    pub fn pages(&self) -> impl Iterator<Item = (usize, usize, &Page)> {
        self.spreads.iter().enumerate().flat_map(|(si, s)| s.pages.iter().map(move |p| (si, p))).enumerate().map(|(i, (si, p))| (i, si, p))
    }

    /// The document's layouts (Layout › Create Alternate Layout), in page order: the pages up to
    /// the first section that starts a layout are the first layout. Always at least one; a layout
    /// whose pages are gone is skipped.
    pub fn layouts(&self) -> Vec<LayoutRange> {
        let n = self.page_count();
        let mut starts: Vec<(usize, Option<&str>)> =
            self.sections.iter().filter_map(|s| s.layout.as_deref().map(|l| (s.start, Some(l)))).filter(|(st, _)| *st < n).collect();
        starts.sort_by_key(|(st, _)| *st);
        starts.dedup_by_key(|(st, _)| *st);
        if starts.first().is_none_or(|(st, _)| *st != 0) {
            starts.insert(0, (0, None));
        }
        let mut out: Vec<LayoutRange> = Vec::with_capacity(starts.len());
        for (k, (start, name)) in starts.iter().enumerate() {
            let end = starts.get(k + 1).map_or(n, |(e, _)| *e);
            let name = name.map_or_else(|| format!("Layout {}", k + 1), str::to_string);
            out.push(LayoutRange { name, start: *start, end });
        }
        out
    }

    /// The layout holding absolute page `abs` (an index into [`Document::layouts`]).
    pub fn layout_of(&self, abs: usize) -> usize {
        self.layouts().iter().rposition(|l| l.start <= abs).unwrap_or(0)
    }

    /// The section containing absolute page `abs`.
    pub fn section_of(&self, abs: usize) -> Option<&Section> {
        self.sections.iter().filter(|s| s.start <= abs).max_by_key(|s| s.start)
    }

    /// The page number (before formatting) of absolute page `abs`, per sections. A section without
    /// a start number continues from the previous section.
    /// Saturates at `u32::MAX`, so start numbers loaded from a file can't overflow it.
    pub fn page_number(&self, abs: usize) -> u32 {
        // Walks back through continuing sections iteratively: one section per step, never recursing.
        let (mut abs, mut offset) = (abs, 0u32);
        loop {
            let Some(sec) = self.section_of(abs) else {
                return u32::try_from(abs).unwrap_or(u32::MAX).saturating_add(1).saturating_add(offset);
            };
            let into = u32::try_from(abs - sec.start).unwrap_or(u32::MAX).saturating_add(offset);
            match sec.start_number {
                Some(n) => return n.saturating_add(into),
                None if sec.start == 0 => return into.saturating_add(1),
                None => {
                    offset = into.saturating_add(1);
                    abs = sec.start - 1;
                }
            }
        }
    }

    /// [`Self::page_number`] of pages `0..count` in one pass (a document of continuing sections
    /// would otherwise walk back through every earlier section for every page).
    pub fn page_numbers(&self, count: usize) -> Vec<u32> {
        let mut secs: Vec<&Section> = self.sections.iter().collect();
        secs.sort_by_key(|s| s.start); // stable: of equal starts the last wins, as in `section_of`
        let (mut nums, mut next): (Vec<u32>, usize) = (Vec::with_capacity(count.min(1 << 20)), 0);
        for abs in 0..count {
            while secs.get(next).is_some_and(|s| s.start <= abs) {
                next += 1;
            }
            let n = match next.checked_sub(1).and_then(|i| secs.get(i)) {
                None => u32::try_from(abs).unwrap_or(u32::MAX).saturating_add(1),
                Some(sec) => {
                    let into = u32::try_from(abs - sec.start).unwrap_or(u32::MAX);
                    match sec.start_number {
                        Some(n) => n.saturating_add(into),
                        None => match sec.start.checked_sub(1).and_then(|p| nums.get(p)) {
                            Some(prev) => prev.saturating_add(into).saturating_add(1),
                            None => into.saturating_add(1),
                        },
                    }
                }
            };
            nums.push(n);
        }
        nums
    }

    /// The chapter number in its style (`3`, `III`, `c`, `03`).
    pub fn chapter_label(&self) -> String {
        self.settings.chapter_style.format(self.settings.chapter_number.max(1))
    }

    /// The displayed page name ("1", "iv", "A-3"…) for an absolute page index, per sections. A parent page laid out for
    /// print ([`Self::with_parent_pages`]) has its parent's name ("A-Parent").
    pub fn page_name(&self, abs: usize) -> String {
        if let Some(parent) = self.laid_parent(abs) {
            return parent.label();
        }
        let Some(sec) = self.section_of(abs) else { return (abs + 1).to_string() };
        let num = sec.style.format(self.page_number(abs));
        if sec.include_prefix { format!("{}{}", sec.prefix, num) } else { num }
    }

    /// The outline of `asset` of `kind` traced at `threshold`, once the engine has traced it.
    pub fn alpha_outline(&self, asset: AssetId, kind: &OutlineKind, threshold: u8) -> Option<&AlphaOutline> {
        let i = self.alpha_outlines.binary_search_by(|o| (o.asset, &o.kind, o.threshold).cmp(&(asset, kind, threshold))).ok()?;
        self.alpha_outlines.get(i).map(|o| &**o)
    }

    /// The outline a contour `wrap` around a placed `asset` follows (Alpha Channel, Detect
    /// Edges, Image Path), once the engine has traced it.
    pub fn wrap_outline(&self, asset: AssetId, wrap: &TextWrap) -> Option<&AlphaOutline> {
        wrap.traced().and_then(|(kind, threshold)| self.alpha_outline(asset, &kind, threshold))
    }

    /// An Image Path contour `wrap` around a placed `asset`: why it follows the frame instead of
    /// a path saved in the image, when it does. None for other wraps and for a wrap with a custom
    /// boundary (it follows that). A linked raster image whose bytes aren't in memory is
    /// [`PathFallback::NotLoaded`]: its paths are read once the bytes are loaded.
    pub fn image_path_fallback(&self, asset: AssetId, wrap: &TextWrap) -> Option<PathFallback> {
        if wrap.path.is_some() || !matches!(wrap.traced(), Some((OutlineKind::Path(_), _))) {
            return None;
        }
        match self.wrap_outline(asset, wrap) {
            Some(o) => o.fallback.clone(),
            None => match self.assets.get(&asset) {
                // Only raster images are read for paths.
                Some(a) if a.is_raster() => (a.data.is_linked() && a.data.resident().is_none()).then_some(PathFallback::NotLoaded),
                _ => Some(PathFallback::NoPaths),
            },
        }
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }
    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }
    /// Stacking rank of a layer: 0 = backmost.
    pub fn layer_rank(&self, id: LayerId) -> usize {
        self.layers.iter().position(|l| l.id == id).map(|i| self.layers.len() - 1 - i).unwrap_or(0)
    }
    pub fn default_layer(&self) -> LayerId {
        self.layers.first().map(|l| l.id).unwrap_or_default()
    }
    /// The layer new objects go to when a document opens: the topmost one shown and unlocked, so
    /// a document whose top layer is a hidden, locked dieline doesn't put what is placed or drawn
    /// where it can't be seen or selected. The top layer when every layer is hidden or locked.
    pub fn working_layer(&self) -> LayerId {
        self.layers.iter().find(|l| l.visible && !l.locked).map_or_else(|| self.default_layer(), |l| l.id)
    }

    pub fn story(&self, id: StoryId) -> Option<&Story> {
        self.stories.get(&id).map(|s| &**s)
    }
    pub fn story_mut(&mut self, id: StoryId) -> Option<&mut Story> {
        self.stories.get_mut(&id).map(Arc::make_mut)
    }

    pub fn swatch(&self, name: &str) -> Option<&Swatch> {
        self.swatches.iter().find(|s| s.name == name)
    }

    /// Resolve a swatch reference to a display colour.
    /// A shadow's light angle: its own, or the document's Global Light.
    pub fn light_angle(&self, angle: f64, global: bool) -> f64 {
        if global { self.settings.global_light } else { angle }
    }

    pub fn resolve_color(&self, swatch: &str, tint: f32) -> Option<designcraft_color::Color> {
        designcraft_color::swatch::resolve(&self.swatches, swatch, tint)
    }

    /// Drop from each story's thread the frames that aren't a text frame of that story: a frame
    /// deleted while its story kept its id, or one another story owns. A file holding such a
    /// thread opens again (#2364). The story keeps its text; with no frame left it is unplaced,
    /// as Preflight reports it, rather than lost.
    pub fn drop_dangling_story_frames(&mut self) {
        // Every item's text-frame story by id, built once so each threaded frame is a lookup, not
        // a search of the document (a hostile file can thread very many ids): spread and parent
        // items first, then anchored ones for ids not found there, the first of an id winning.
        let mut frame_story: std::collections::HashMap<ItemId, Option<StoryId>> = std::collections::HashMap::new();
        for sp in self.spreads.iter().chain(self.parents.iter()) {
            for it in &sp.items {
                it.walk(&mut |i| {
                    frame_story.entry(i.id).or_insert_with(|| i.text_frame().map(|t| t.story));
                });
            }
        }
        let mut anchored: std::collections::HashMap<ItemId, Option<StoryId>> = std::collections::HashMap::new();
        for (_, item) in self.anchored_items() {
            anchored.entry(item.id).or_insert_with(|| item.text_frame().map(|t| t.story));
        }
        let owned_by = |frame: ItemId, story: StoryId| frame_story.get(&frame).or_else(|| anchored.get(&frame)).is_some_and(|s| *s == Some(story));
        let kept: Vec<(StoryId, Vec<ItemId>)> = self
            .stories
            .iter()
            .filter_map(|(sid, st)| {
                let kept: Vec<ItemId> = st.frames.iter().copied().filter(|f| owned_by(*f, *sid)).collect();
                (kept.len() < st.frames.len()).then_some((*sid, kept))
            })
            .collect();
        for (sid, frames) in kept {
            if let Some(st) = self.story_mut(sid) {
                st.frames = frames;
            }
        }
    }

    /// Give items that reuse an earlier item's id (spreads, then parents, then items anchored in
    /// stories) fresh ids, so a file holding such duplicates opens. The first item keeps the id and
    /// what refers to it by id; a renumbered text frame takes its place in its story's thread.
    pub fn renumber_duplicate_items(&mut self) {
        fn walk_mut(it: &mut Item, f: &mut impl FnMut(&mut Item)) {
            f(it);
            for c in it.children_mut().into_iter().flatten() {
                walk_mut(Arc::make_mut(c), f);
            }
        }
        fn story_items(st: &mut Story, f: &mut impl FnMut(&mut Item)) {
            for o in &mut st.objects {
                walk_mut(&mut Arc::make_mut(o).item, f);
            }
            for t in st.tables.values_mut() {
                for c in &mut Arc::make_mut(t).cells {
                    story_items(&mut c.text, f);
                }
            }
            for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
                story_items(&mut Arc::make_mut(n).text, f);
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut dups = std::collections::HashSet::new();
        let mut next = self.id_base();
        let mut note = |id: ItemId| {
            next = next.max(id.0);
            if !seen.insert(id) {
                dups.insert(id);
            }
        };
        for sp in self.spreads.iter().chain(self.parents.iter()) {
            for it in &sp.items {
                it.walk(&mut |i| note(i.id));
            }
        }
        for (_, i) in self.anchored_items() {
            note(i.id);
        }
        if dups.is_empty() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        // (story, id in the file) → the ids its frames carry now, in walk order.
        let mut threads: std::collections::HashMap<(StoryId, ItemId), Vec<ItemId>> = std::collections::HashMap::new();
        let mut fix = |it: &mut Item| {
            let old = it.id;
            if !dups.contains(&old) {
                return;
            }
            if !seen.insert(old) {
                // An id at the top of the range has no successor: leave the duplicate for
                // `check()` to refuse rather than overflow.
                let Some(n) = next.checked_add(1) else { return };
                next = n;
                it.id = ItemId(next);
            }
            if let Some(t) = it.text_frame() {
                threads.entry((t.story, old)).or_default().push(it.id);
            }
        };
        for sp in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            for it in &mut Arc::make_mut(sp).items {
                walk_mut(Arc::make_mut(it), &mut fix);
            }
        }
        for st in self.stories.values_mut() {
            story_items(Arc::make_mut(st), &mut fix);
        }
        self.next_id = next;
        for ((sid, old), ids) in threads {
            let Some(st) = self.stories.get_mut(&sid) else { continue };
            let st = Arc::make_mut(st);
            let mut ids = ids.into_iter();
            for f in st.frames.iter_mut().filter(|f| **f == old) {
                match ids.next() {
                    Some(id) => *f = id,
                    None => break,
                }
            }
            st.frames.extend(ids);
        }
    }

    /// Validate structural invariants (ids unique, threads consistent, stories well-formed).
    pub fn check(&self) -> Result<()> {
        for f in &self.styles.composite_fonts {
            if f.entries.iter().any(|e| {
                ![e.relative_size, e.horizontal_scale, e.vertical_scale].iter().all(|v| v.is_finite() && *v > 0.0) || !e.baseline_shift.is_finite()
            }) {
                return Err(DocError::Invalid(format!("invalid composite font metrics: {}", f.name)));
            }
        }
        for t in &self.styles.mojikumi_tables {
            if t.overrides.iter().any(|r| ![r.minimum, r.desired, r.maximum].iter().all(|v| v.is_finite())) {
                return Err(DocError::Invalid(format!("non-finite mojikumi spacing: {}", t.name)));
            }
        }
        let mut ids = std::collections::HashSet::new();
        // Every item's story (text frames), by id, and every (story, frame) of the threads: built
        // once, so checking each reference both ways is a lookup, not a search of the document.
        let mut frame_story: std::collections::HashMap<ItemId, Option<StoryId>> = std::collections::HashMap::new();
        let threads: std::collections::HashSet<(StoryId, ItemId)> =
            self.stories.iter().flat_map(|(sid, st)| st.frames.iter().map(move |f| (*sid, *f))).collect();
        for sp in self.spreads.iter().chain(self.parents.iter()) {
            for it in &sp.items {
                let mut dup = None;
                it.walk(&mut |i| {
                    if !ids.insert(i.id.0) {
                        dup = Some(i.id);
                    }
                    frame_story.insert(i.id, i.text_frame().map(|t| t.story));
                });
                if let Some(d) = dup {
                    return Err(DocError::Invalid(format!("duplicate item id {d}")));
                }
            }
        }
        let embedded = self.anchored_items();
        // An anchored item's story, by id (the first of an id, as a search would find it).
        let mut anchored: std::collections::HashMap<ItemId, Option<StoryId>> = std::collections::HashMap::new();
        for (_, item) in &embedded {
            anchored.entry(item.id).or_insert_with(|| item.text_frame().map(|t| t.story));
        }
        for (sid, st) in &self.stories {
            st.check().map_err(DocError::Invalid)?;
            if st.id != *sid {
                return Err(DocError::Invalid(format!("story key {sid} != id {}", st.id)));
            }
            // Caption references must be local, one-to-one, and target anchored text,
            // including table cells, footnotes, and endnotes.
            /// Validate one-to-one caption links within one text scope and its nested scopes.
            fn check_captions(st: &Story, sid: StoryId) -> Result<()> {
                let mut claimed_captions = std::collections::HashSet::new();
                for obj in &st.objects {
                    if let Some(caption) = obj.caption_id {
                        if caption == obj.item.id || !matches!(obj.item.content, crate::Content::Graphic(_)) {
                            return Err(DocError::Invalid(format!("invalid caption source {}", obj.item.id)));
                        }
                        let target = st
                            .objects
                            .iter()
                            .find(|candidate| candidate.item.id == caption)
                            .ok_or_else(|| DocError::Invalid(format!("caption {caption} not in story {sid}")))?;
                        if !matches!(target.item.content, crate::Content::Text(_)) {
                            return Err(DocError::Invalid(format!("caption {caption} is not anchored text")));
                        }
                        if !claimed_captions.insert(caption) {
                            return Err(DocError::Invalid(format!("caption {caption} is claimed by more than one object")));
                        }
                    }
                }
                for table in st.tables.values() {
                    for cell in &table.cells {
                        check_captions(&cell.text, sid)?;
                    }
                }
                for note in st.notes.iter().chain(st.endnotes.iter()) {
                    check_captions(&note.text, sid)?;
                }
                Ok(())
            }
            check_captions(st, *sid)?;
            for f in &st.frames {
                let story = match frame_story.get(f) {
                    Some(story) => *story,
                    None => anchored.get(f).copied().ok_or(DocError::NoItem(*f))?,
                };
                match story {
                    Some(s) if s == *sid => {}
                    other => return Err(DocError::Invalid(format!("frame {f} in story {sid} points at {other:?}"))),
                }
            }
        }
        // Every text frame is in its story's thread.
        for sp in self.spreads.iter().chain(self.parents.iter()) {
            for it in &sp.items {
                let mut bad = None;
                it.walk(&mut |i| {
                    if let Some(t) = i.text_frame()
                        && !threads.contains(&(t.story, i.id))
                    {
                        bad = Some(i.id);
                    }
                });
                if let Some(b) = bad {
                    return Err(DocError::Invalid(format!("text frame {b} not in its story's thread")));
                }
            }
        }
        let mut edges: std::collections::HashMap<StoryId, Vec<StoryId>> = std::collections::HashMap::new();
        for (owner, item) in embedded {
            if !ids.insert(item.id.0) {
                return Err(DocError::Invalid(format!("duplicate item id {}", item.id)));
            }
            if let Some(tf) = item.text_frame() {
                if !threads.contains(&(tf.story, item.id)) {
                    return Err(DocError::Invalid(format!("embedded text frame {} not in its story's thread", item.id)));
                }
                edges.entry(owner).or_default().push(tf.story);
            }
        }
        // Reject cycles and excessive nesting before renderers follow embedded frames.
        fn visit(
            id: StoryId,
            edges: &std::collections::HashMap<StoryId, Vec<StoryId>>,
            path: &mut Vec<StoryId>,
            done: &mut std::collections::HashMap<StoryId, usize>,
        ) -> Result<usize> {
            if path.contains(&id) || path.len() >= 64 {
                return Err(DocError::Invalid("cyclic or excessively nested anchored text frames".into()));
            }
            if let Some(&height) = done.get(&id) {
                return Ok(height);
            }
            path.push(id);
            let mut height = 1;
            if let Some(children) = edges.get(&id) {
                for &child in children {
                    height = height.max(1 + visit(child, edges, path, done)?);
                }
            }
            path.pop();
            if height > 64 {
                return Err(DocError::Invalid("excessively nested anchored text frames".into()));
            }
            done.insert(id, height);
            Ok(height)
        }
        let mut done = std::collections::HashMap::new();
        for &id in edges.keys() {
            visit(id, &edges, &mut Vec::new(), &mut done)?;
        }
        if self.next_id < ids.iter().copied().max().unwrap_or(0) {
            return Err(DocError::Invalid("next_id behind existing ids".into()));
        }
        // Ids are allocated by counting up from `next_id`: leave room so that can't overflow.
        if self.next_id > MAX_NEXT_ID {
            return Err(DocError::Invalid(format!("next_id {} out of range", self.next_id)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

impl Document {
    /// Mutable styles (copy-on-write).
    pub fn styles_mut(&mut self) -> &mut Styles {
        Arc::make_mut(&mut self.styles)
    }
}
