//! Paragraph, character and object styles with based-on inheritance.

use std::collections::BTreeMap;

use designcraft_geom::corners::CornerOptions;
use serde::{Deserialize, Serialize};

use crate::attrs::{CharAttrs, CharProps, ParaAttrs, ParaProps};
use crate::item::{Effects, Fill, Item, Stroke, TextFrameOptions};
use crate::story::{BASIC_PARAGRAPH, CharFormat, NO_CHAR_STYLE, ParaFormat, Story};

mod groups;
mod settings;
mod table_attrs;
mod table_landing;
mod table_levels;
pub use groups::{MAX_GROUP_DEPTH, StyleGroupNode, StyleGroups, StyleKind, check_group_path, group_of, leaf_of, path_under};
pub use settings::{style_settings, style_settings_of};
pub use table_attrs::{CellAttr, TableAttr};
pub use table_landing::CopiedTables;
pub use table_levels::{CellChain, clear_edge_copies, restyle_cell, restyle_table, restyle_table_cells, table_overrides};

pub const NO_PARA_STYLE: &str = "[No Paragraph Style]";
pub const BASIC_GRAPHICS_FRAME: &str = "[Basic Graphics Frame]";
pub const BASIC_TEXT_FRAME: &str = "[Basic Text Frame]";
pub const NO_OBJECT_STYLE: &str = "[None]";

/// Whether `name` is one of the object styles every document starts with. Other names in
/// brackets are custom styles.
pub fn is_builtin_object_style(name: &str) -> bool {
    matches!(name, NO_OBJECT_STYLE | BASIC_GRAPHICS_FRAME | BASIC_TEXT_FRAME)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphStyle {
    /// Unique name; groups are expressed as `Group/Name`.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_style: Option<String>,
    #[serde(default)]
    pub para: ParaAttrs,
    #[serde(default)]
    pub chars: CharAttrs,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterStyle {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(default)]
    pub chars: CharAttrs,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

/// Anchored-object options kept on an object style. Attribute strings preserve the settings that
/// DesignCraft does not interpret for layout, while `enabled` retains the category's inheritance
/// boundary (`None` means the flag was absent).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnchoredObjectStyleOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// `None` means the XML child was absent; `Some(empty)` preserves an explicit empty child.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, String>>,
}

/// Object style: each attribute group is optional ("not included in style" when `None`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ObjectStyle {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_style: Option<String>,
    /// Paragraph Styles › Apply Next Style: the paragraph style goes on a text frame's first
    /// paragraph, and each paragraph after it takes the Next Style of the one before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub apply_next_style: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_frame: Option<TextFrameOptions>,
    /// Anchored-object category settings. These remain editable and are written back to IDML.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchored_options: Option<AnchoredObjectStyleOptions>,
    /// Effects (drop shadow, feather, glows…). An item using the style follows them until its own
    /// effects differ from the style's (a local override).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<Effects>,
    /// Corner Options (Stroke & Corner Options): each corner's shape and size, by name (top left,
    /// top right, bottom right, bottom left), as InDesign's; an item takes them at the anchors at
    /// those corners ([`CornerOptions::named_to_path`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corners: Option<CornerOptions>,
}

impl ObjectStyle {
    /// Gives `it` the fill, stroke, corners, effects and text frame General options this style
    /// sets. A text frame keeps its baseline, auto-size, column rule and Type on a Path settings.
    pub fn apply_to(&self, it: &mut Item) {
        if let Some(c) = self.corners {
            it.corners = c.named_to_path(&it.path);
        }
        if let Some(f) = &self.fill {
            it.fill = f.clone();
        }
        if let Some(st) = &self.stroke {
            it.stroke = st.clone();
        }
        if let Some(e) = &self.effects {
            it.effects = e.clone();
        }
        if let (Some(tf), Some(o)) = (it.text_frame_mut(), &self.text_frame) {
            tf.options.set_general(o);
        }
    }

    /// The paragraph style of each of a text frame's `n` paragraphs under this style: its
    /// paragraph style for all of them, or with Apply Next Style that one first and then each
    /// one's Next Style. `None` when the style sets no paragraph style.
    pub fn paragraph_styles(&self, styles: &Styles, n: usize) -> Option<Vec<String>> {
        let mut cur = self.paragraph_style.clone()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(cur.clone());
            if self.apply_next_style
                && let Some(next) = styles.para(&cur).and_then(|s| s.next_style.clone())
            {
                cur = next;
            }
        }
        Some(out)
    }

    /// Whether a story's paragraphs are in the paragraph styles this style gives them (they
    /// always are when it sets none).
    pub fn story_follows(&self, styles: &Styles, st: &Story) -> bool {
        self.paragraph_styles(styles, st.paras.len()).is_none_or(|want| st.paras.iter().zip(&want).all(|(f, w)| f.style == *w))
    }

    /// After an edit from `old`: the paragraphs of `st` still in the paragraph style `old` gives
    /// them (every paragraph, when `old` set none) with the one this style gives each, where that
    /// differs. A paragraph in another style is left out. `old` resolves its chain in `old_styles`
    /// (the catalog before the change), this style in `styles`.
    pub fn restyle_from(&self, old: &ObjectStyle, old_styles: &Styles, styles: &Styles, st: &Story) -> Vec<(usize, String)> {
        let n = st.paras.len();
        let Some(want) = self.paragraph_styles(styles, n) else { return Vec::new() };
        let was = old.paragraph_styles(old_styles, n);
        st.paras
            .iter()
            .zip(want)
            .enumerate()
            .filter(|(i, (f, w))| was.as_ref().is_none_or(|was| f.style == was[*i]) && f.style != *w)
            .map(|(i, (_, w))| (i, w))
            .collect()
    }

    /// Put a story's paragraphs in the paragraph styles this style gives them; `false` when it
    /// sets none or they already are.
    pub fn restyle(&self, styles: &Styles, st: &mut Story) -> bool {
        if self.story_follows(styles, st) {
            return false;
        }
        let Some(want) = self.paragraph_styles(styles, st.paras.len()) else { return false };
        for (f, w) in st.paras.iter_mut().zip(want) {
            f.style = w;
        }
        st.rev = st.rev.wrapping_add(1);
        true
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Styles {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composite_fonts: Vec<crate::cjk::CompositeFont>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mojikumi_tables: Vec<crate::cjk::MojikumiTable>,
    /// Export Tagging per style (`p:Name` or `c:Name`): the HTML tag and class for EPUB/HTML.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub export_tags: std::collections::BTreeMap<String, ExportTag>,
    /// Per paragraph style, the character styles that stand in for those its rules name (IDML
    /// import: a rule's character style would pick the wrong face there). Rules keep their
    /// authored names; [`Self::resolve_para`] maps them through the nearest entry in the Based On chain.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rule_names: std::collections::BTreeMap<String, RuleNames>,
    /// Character styles made as stand-ins ([`Self::rule_names`], IDML import). Each resolves one
    /// style further up its Based On chain, so a source style at the limit keeps its whole chain.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub stand_ins: std::collections::BTreeSet<String>,
    pub paragraph: Vec<ParagraphStyle>,
    pub character: Vec<CharacterStyle>,
    pub object: Vec<ObjectStyle>,
    /// Cell and table styles (Table › Cell Styles / Table Styles).
    #[serde(default)]
    pub cell: Vec<CellStyle>,
    #[serde(default)]
    pub table: Vec<TableStyle>,
    /// Style groups kept even with no style in them, per kind. Other groups come from style names
    /// (`Group/Name`); [`Styles::groups_of`] gives both.
    #[serde(default, skip_serializing_if = "StyleGroups::is_empty")]
    pub groups: StyleGroups,
    /// Default styles for new text/frames (the style selected with nothing selected).
    pub default_paragraph: String,
    pub default_character: String,
    pub default_text_frame: String,
    pub default_graphic_frame: String,
    /// The table style new tables take; "" = [Basic Table].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_table: String,
    /// Whether the [Basic Graphics Frame] stroke has the current built-in value or one set in the
    /// document. False in documents saved by versions whose built-in stroke was 1 pt [Black]
    /// ([`crate::Document::drop_legacy_graphic_frame_stroke`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub graphic_frame_stroke_current: bool,
}

/// One paragraph style's stand-ins: character style named by a rule to the one applied.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuleNames {
    /// For drop cap, nested, line, GREP and numbering rules.
    pub chars: std::collections::BTreeMap<String, String>,
    /// For the bullet's character style: the bullet font can need another stand-in.
    pub bullet: std::collections::BTreeMap<String, String>,
}

impl RuleNames {
    /// Pass every name, rule names and stand-ins, through `follow` (styles renamed).
    pub fn follow(&mut self, follow: impl Fn(&mut String)) {
        for map in [&mut self.chars, &mut self.bullet] {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(mut name, mut to)| {
                    follow(&mut name);
                    follow(&mut to);
                    (name, to)
                })
                .collect();
        }
    }

    /// For entries copied to another document: a mapping to a stand-in of the copy's source
    /// (`theirs`) that the document doesn't hold as one (`ours`), the name being an ordinary style
    /// there or no style, gives the authored name instead. The entry stays, so that no parent's
    /// mapping shows through; [`Styles::prune_rule_names`] then drops the ones with no parent's.
    pub fn retain_held(&mut self, theirs: &std::collections::BTreeSet<String>, ours: &std::collections::BTreeSet<String>) {
        for map in [&mut self.chars, &mut self.bullet] {
            for (name, to) in map.iter_mut() {
                if theirs.contains(to) && !ours.contains(to) {
                    to.clone_from(name);
                }
            }
        }
    }

    /// Character style `name` is deleted: its own entries go, and a stand-in of that name gives
    /// way to `replacement`.
    pub fn forget(&mut self, name: &str, replacement: &str) {
        for map in [&mut self.chars, &mut self.bullet] {
            map.retain(|k, _| k != name);
            for to in map.values_mut().filter(|to| *to == name) {
                *to = replacement.to_string();
            }
        }
    }
}

/// A style's Export Tagging.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportTag {
    /// HTML element (`p`, `h1`…`h6`, `blockquote`, `pre`, `li` for paragraphs; `span`, `em`,
    /// `strong`, `code`, `sup`, `sub` for characters). Empty = automatic.
    pub tag: String,
    /// CSS class (empty = from the style name).
    pub class: String,
    /// Split Document (EPUB only): an EPUB content file starts before each paragraph of the
    /// style, when the document's EPUB split is based on export tags (`EpubSplit::ExportTags`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub split: bool,
}

impl Styles {
    /// Resolve either a display name or a normalized IDML composite-font reference.
    pub fn composite_font(&self, family: &str) -> Option<&crate::cjk::CompositeFont> {
        let name = family.strip_prefix("CompositeFont/").unwrap_or(family);
        self.composite_fonts.iter().find(|f| f.name == name)
    }

    /// Export tagging of a paragraph (`character` false) or character style.
    pub fn export_tag(&self, name: &str, character: bool) -> Option<&ExportTag> {
        self.export_tags.get(&format!("{}:{name}", if character { "c" } else { "p" }))
    }
}

impl Default for Styles {
    fn default() -> Self {
        Styles {
            composite_fonts: Vec::new(),
            mojikumi_tables: Vec::new(),
            export_tags: Default::default(),
            rule_names: Default::default(),
            stand_ins: Default::default(),
            paragraph: vec![
                ParagraphStyle {
                    name: NO_PARA_STYLE.into(),
                    based_on: None,
                    next_style: None,
                    para: ParaAttrs::default(),
                    chars: CharAttrs::default(),
                    shortcut: String::new(),
                },
                ParagraphStyle {
                    name: BASIC_PARAGRAPH.into(),
                    based_on: None,
                    next_style: Some(BASIC_PARAGRAPH.into()),
                    para: ParaAttrs::default(),
                    chars: CharAttrs::default(),
                    shortcut: String::new(),
                },
            ],
            character: vec![CharacterStyle { name: NO_CHAR_STYLE.into(), based_on: None, chars: CharAttrs::default(), shortcut: String::new() }],
            object: vec![
                ObjectStyle { name: NO_OBJECT_STYLE.into(), ..Default::default() },
                ObjectStyle { name: BASIC_GRAPHICS_FRAME.into(), stroke: Some(Stroke::none()), ..Default::default() },
                ObjectStyle {
                    name: BASIC_TEXT_FRAME.into(),
                    fill: Some(Fill::none()),
                    stroke: Some(Stroke::none()),
                    paragraph_style: Some(BASIC_PARAGRAPH.into()),
                    ..Default::default()
                },
            ],
            cell: vec![CellStyle { name: NO_CELL_STYLE.into(), ..Default::default() }],
            table: vec![TableStyle { name: BASIC_TABLE.into(), ..Default::default() }],
            groups: StyleGroups::default(),
            default_paragraph: BASIC_PARAGRAPH.into(),
            default_character: NO_CHAR_STYLE.into(),
            default_text_frame: BASIC_TEXT_FRAME.into(),
            default_graphic_frame: BASIC_GRAPHICS_FRAME.into(),
            default_table: String::new(),
            graphic_frame_stroke_current: true,
        }
    }
}

pub const NO_CELL_STYLE: &str = "[None]";
pub const BASIC_TABLE: &str = "[Basic Table]";
pub const NO_TABLE_STYLE: &str = "[No table style]";

/// Partial edge formatting. Missing attributes inherit; zero weight and the None swatch
/// are explicit values, rather than a request to use the parent/default edge.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CellStrokeAttrs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::item::StrokeType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_tint: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overprint: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_overprint: Option<bool>,
}

impl CellStrokeAttrs {
    pub fn is_empty(&self) -> bool {
        self.weight.is_none()
            && self.color.is_none()
            && self.tint.is_none()
            && self.kind.is_none()
            && self.gap_color.is_none()
            && self.gap_tint.is_none()
            && self.overprint.is_none()
            && self.gap_overprint.is_none()
    }

    pub fn apply_to(&self, stroke: &mut crate::table::CellStroke) {
        if let Some(v) = self.weight {
            stroke.weight = v;
        }
        if let Some(v) = &self.color {
            stroke.color = v.clone();
        }
        if let Some(v) = self.tint {
            stroke.tint = v;
        }
        if let Some(v) = &self.kind {
            stroke.kind = v.clone();
        }
        if let Some(v) = &self.gap_color {
            stroke.gap_color = v.clone();
        }
        if let Some(v) = self.gap_tint {
            stroke.gap_tint = v;
        }
        if let Some(v) = self.overprint {
            stroke.overprint = v;
        }
        if let Some(v) = self.gap_overprint {
            stroke.gap_overprint = v;
        }
    }

    fn merge(&mut self, other: &Self) {
        if other.weight.is_some() {
            self.weight = other.weight;
        }
        if other.color.is_some() {
            self.color = other.color.clone();
        }
        if other.tint.is_some() {
            self.tint = other.tint;
        }
        if other.kind.is_some() {
            self.kind = other.kind.clone();
        }
        if other.gap_color.is_some() {
            self.gap_color = other.gap_color.clone();
        }
        if other.gap_tint.is_some() {
            self.gap_tint = other.gap_tint;
        }
        if other.overprint.is_some() {
            self.overprint = other.overprint;
        }
        if other.gap_overprint.is_some() {
            self.gap_overprint = other.gap_overprint;
        }
    }

    pub fn from_stroke(stroke: &crate::table::CellStroke) -> Self {
        Self {
            weight: Some(stroke.weight),
            color: Some(stroke.color.clone()),
            tint: Some(stroke.tint),
            kind: Some(stroke.kind.clone()),
            gap_color: Some(stroke.gap_color.clone()),
            gap_tint: Some(stroke.gap_tint),
            overprint: Some(stroke.overprint),
            gap_overprint: Some(stroke.gap_overprint),
        }
    }
}

fn no_edge_attrs(edges: &[CellStrokeAttrs; 4]) -> bool {
    edges.iter().all(CellStrokeAttrs::is_empty)
}

fn no_inset_attrs(insets: &[Option<f64>; 4]) -> bool {
    insets.iter().all(Option::is_none)
}

/// Partial alternating-fill settings, retained separately from the legacy complete value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AltFillsAttrs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_tint: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_tint: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_first: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_last: Option<u32>,
}

impl AltFillsAttrs {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// Overlay supplied attributes, retaining explicit zero counts and None swatches.
    pub fn merge(&mut self, other: &Self) {
        if other.first.is_some() {
            self.first = other.first;
        }
        if other.first_color.is_some() {
            self.first_color = other.first_color.clone();
        }
        if other.first_tint.is_some() {
            self.first_tint = other.first_tint;
        }
        if other.next.is_some() {
            self.next = other.next;
        }
        if other.next_color.is_some() {
            self.next_color = other.next_color.clone();
        }
        if other.next_tint.is_some() {
            self.next_tint = other.next_tint;
        }
        if other.skip_first.is_some() {
            self.skip_first = other.skip_first;
        }
        if other.skip_last.is_some() {
            self.skip_last = other.skip_last;
        }
    }

    /// Every attribute of `fills`, as a style that sets the whole pattern holds it.
    /// The pattern a style takes from a table's own fills. A table's pattern with a first count of 0 and a second run
    /// paints every row in the second run's colour, while a style reads a first count of 0 as no fills (as IDML does),
    /// so the style takes it as the same look with the first run set.
    pub fn from_table_fills(fills: &crate::table::AltFills) -> Self {
        if fills.first == 0 && fills.next > 0 {
            let same =
                crate::table::AltFills { first: fills.next, first_color: fills.next_color.clone(), first_tint: fills.next_tint, ..fills.clone() };
            return Self::from_fills(&same);
        }
        Self::from_fills(fills)
    }

    pub fn from_fills(fills: &crate::table::AltFills) -> Self {
        Self {
            first: Some(fills.first),
            first_color: Some(fills.first_color.clone()),
            first_tint: Some(fills.first_tint),
            next: Some(fills.next),
            next_color: Some(fills.next_color.clone()),
            next_tint: Some(fills.next_tint),
            skip_first: Some(fills.skip_first),
            skip_last: Some(fills.skip_last),
        }
    }

    pub fn apply_to(&self, fills: &mut Option<crate::table::AltFills>) {
        if self.is_empty() {
            return;
        }
        let mut value = fills.clone().unwrap_or_default();
        self.set_on(&mut value);
        // A first count of 0 turns the pattern off, as IDML's StartRowFillCount="0" does.
        *fills = (value.first > 0).then_some(value);
    }

    /// Writes the attributes set here into `value`, which stays a pattern whatever its counts.
    pub(crate) fn set_on(&self, value: &mut crate::table::AltFills) {
        if let Some(v) = self.first {
            value.first = v;
        }
        if let Some(v) = &self.first_color {
            value.first_color = v.clone();
        }
        if let Some(v) = self.first_tint {
            value.first_tint = v;
        }
        if let Some(v) = self.next {
            value.next = v;
        }
        if let Some(v) = &self.next_color {
            value.next_color = v.clone();
        }
        if let Some(v) = self.next_tint {
            value.next_tint = v;
        }
        if let Some(v) = self.skip_first {
            value.skip_first = v;
        }
        if let Some(v) = self.skip_last {
            value.skip_last = v;
        }
    }
}

/// Partial table alternating strokes; missing attributes inherit independently.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AltStrokesAttrs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<u32>,
    #[serde(skip_serializing_if = "CellStrokeAttrs::is_empty")]
    pub first_stroke: CellStrokeAttrs,
    #[serde(skip_serializing_if = "CellStrokeAttrs::is_empty")]
    pub next_stroke: CellStrokeAttrs,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_first: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_last: Option<u32>,
}

impl AltStrokesAttrs {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn merge(&mut self, other: &Self) {
        if other.first.is_some() {
            self.first = other.first;
        }
        if other.next.is_some() {
            self.next = other.next;
        }
        self.first_stroke.merge(&other.first_stroke);
        self.next_stroke.merge(&other.next_stroke);
        if other.skip_first.is_some() {
            self.skip_first = other.skip_first;
        }
        if other.skip_last.is_some() {
            self.skip_last = other.skip_last;
        }
    }

    /// Every attribute of `strokes`, as a style that sets the whole pattern holds it.
    pub fn from_strokes(strokes: &crate::table::AltStrokes) -> Self {
        Self {
            first: Some(strokes.first),
            next: Some(strokes.next),
            first_stroke: CellStrokeAttrs::from_stroke(&strokes.first_stroke),
            next_stroke: CellStrokeAttrs::from_stroke(&strokes.next_stroke),
            skip_first: Some(strokes.skip_first),
            skip_last: Some(strokes.skip_last),
        }
    }

    pub fn apply_to(&self, strokes: &mut Option<crate::table::AltStrokes>) {
        if self.is_empty() {
            return;
        }
        let mut value = strokes.clone().unwrap_or_default();
        if let Some(v) = self.first {
            value.first = v;
        }
        if let Some(v) = self.next {
            value.next = v;
        }
        self.first_stroke.apply_to(&mut value.first_stroke);
        self.next_stroke.apply_to(&mut value.next_stroke);
        if let Some(v) = self.skip_first {
            value.skip_first = v;
        }
        if let Some(v) = self.skip_last {
            value.skip_last = v;
        }
        // Zero counts disable rendering, but the remaining settings still belong to
        // the document (and are reused if the pattern is enabled later).
        *strokes = Some(value);
    }
}

/// A cell style: the cell attributes it sets (unset = left as is) and a paragraph style for the
/// cell's text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CellStyle {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_tint: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insets: Option<[f64; 4]>,
    /// Per-side values override `insets`; top, left, bottom, right.
    #[serde(skip_serializing_if = "no_inset_attrs")]
    pub inset_overrides: [Option<f64>; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vj: Option<crate::item::VerticalJustification>,
    /// Cell Options › Text › First Baseline, and its minimum.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_baseline: Option<crate::item::FirstBaseline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_baseline_min: Option<f64>,
    /// All four edges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<crate::table::CellStroke>,
    /// Per-edge attributes override the legacy uniform `stroke`.
    #[serde(skip_serializing_if = "no_edge_attrs")]
    pub strokes: [CellStrokeAttrs; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_style: Option<String>,
    /// Keyboard shortcut chord; one chord belongs to at most one style of any kind.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

/// A table style: cell styles per region, the border, alternating row fills and spacing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TableStyle {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_same_as_body: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footer_same_as_body: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_column_same_as_body: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_column_same_as_body: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<crate::table::CellStroke>,
    #[serde(skip_serializing_if = "no_edge_attrs")]
    pub borders: [CellStrokeAttrs; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_rows: Option<crate::table::AltFills>,
    #[serde(skip_serializing_if = "AltFillsAttrs::is_empty")]
    pub row_fills: AltFillsAttrs,
    #[serde(skip_serializing_if = "AltFillsAttrs::is_empty")]
    pub column_fills: AltFillsAttrs,
    #[serde(skip_serializing_if = "AltStrokesAttrs::is_empty")]
    pub row_strokes: AltStrokesAttrs,
    #[serde(skip_serializing_if = "AltStrokesAttrs::is_empty")]
    pub column_strokes: AltStrokesAttrs,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_before: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_after: Option<f64>,
    /// Keyboard shortcut chord; one chord belongs to at most one style of any kind.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

impl CellStyle {
    /// Write this style's attributes into `cell` and apply the style to the cell itself (direct).
    /// A caller giving the cell its region's style clears `style_direct` afterwards.
    pub fn apply_to(&self, cell: &mut crate::table::Cell) {
        self.apply_only(cell, &CellAttr::ALL);
        cell.set_style(&self.name, true);
    }
}

impl TableStyle {
    /// A style holding the look of a table with options `o`, as a new table style takes it from a table: the four
    /// border edges, the row and column fills and strokes, and the space before and after, every attribute set.
    pub fn from_table(o: &crate::table::TableOptions) -> Self {
        // A table without a fill pattern gives the style a pattern whose runs both count zero, which applies as none.
        let fills = |f: &Option<crate::table::AltFills>| match f {
            Some(f) => AltFillsAttrs::from_table_fills(f),
            None => AltFillsAttrs { first: Some(0), next: Some(0), ..Default::default() },
        };
        // A table without a stroke pattern has the default one, whose counts of zero draw nothing.
        let strokes = |s: &Option<crate::table::AltStrokes>| AltStrokesAttrs::from_strokes(&s.clone().unwrap_or_default());
        Self {
            borders: std::array::from_fn(|i| CellStrokeAttrs::from_stroke(o.border_for(i))),
            row_fills: fills(&o.alt_rows),
            column_fills: fills(&o.alt_cols),
            row_strokes: strokes(&o.row_strokes),
            column_strokes: strokes(&o.column_strokes),
            space_before: Some(o.space_before),
            space_after: Some(o.space_after),
            ..Default::default()
        }
    }

    /// Write the resolved table options, then region cell styles in precedence order:
    /// body, left/right columns, header/footer. Explicit cell formatting is applied later.
    pub fn apply_to(&self, t: &mut crate::table::Table, cells: &[CellStyle]) {
        if let Some(b) = &self.border {
            t.options.border = b.clone();
            t.options.borders = Default::default();
        }
        for (i, attrs) in self.borders.iter().enumerate() {
            if !attrs.is_empty() {
                let mut edge = t.options.border_for(i).clone();
                attrs.apply_to(&mut edge);
                t.options.borders[i] = Some(edge);
            }
        }
        if self.borders.iter().any(|edge| !edge.is_empty()) {
            // Keep the legacy uniform accessor representative without changing absent sides.
            let borders = std::array::from_fn::<_, 4, _>(|i| t.options.border_for(i).clone());
            t.options.border = borders[0].clone();
            t.options.borders = borders.map(Some);
        }
        // The complete legacy pattern with the partial settings over it, written as `apply_only` writes it (a pattern
        // whose runs both count zero is none), so `differs` finds nothing right after.
        self.row_fill_attrs().apply_to(&mut t.options.alt_rows);
        self.column_fills.apply_to(&mut t.options.alt_cols);
        self.row_strokes.apply_to(&mut t.options.row_strokes);
        self.column_strokes.apply_to(&mut t.options.column_strokes);
        if let Some(v) = self.space_before {
            t.options.space_before = v;
        }
        if let Some(v) = self.space_after {
            t.options.space_after = v;
        }
        let (nr, nc) = (t.rows.len(), t.columns.len());
        for r in 0..nr {
            for c in 0..nc {
                let names = self.region_styles(t, r, c);
                if let Some(cell) = t.cells.get_mut(r * nc + c) {
                    // A region naming no style in the catalog is skipped, as `CellChain::build`
                    // skips it, so `cell.style` never names a missing style.
                    for name in names.iter().filter(|name| cells.iter().any(|s| s.name == **name)) {
                        resolve_cell_style(cells, name).apply_to(cell);
                        cell.style_direct = false;
                    }
                }
            }
        }
        t.style = if self.name == BASIC_TABLE { String::new() } else { self.name.clone() };
    }

    /// The region cell styles this style gives the cell at row `r`, column `c` of `t`, lowest
    /// precedence first: body, left/right column, header/footer row. [None] is left out.
    pub fn region_styles(&self, t: &crate::table::Table, r: usize, c: usize) -> Vec<String> {
        let nc = t.columns.len();
        let Some(row) = t.rows.get(r) else { return Vec::new() };
        if c >= nc {
            return Vec::new();
        }
        let visual_column = if t.options.direction == crate::TextDirection::RightToLeft { nc - 1 - c } else { c };
        let same_or_region = |same, region: &Option<String>| {
            if same == Some(true) { self.body.clone() } else { region.clone() }
        };
        let left = same_or_region(self.left_column_same_as_body, &self.left_column);
        let column = if visual_column == 0 && left.is_some() {
            left
        } else if visual_column + 1 == nc {
            same_or_region(self.right_column_same_as_body, &self.right_column)
        } else {
            None
        };
        let row = match row.kind {
            crate::table::RowKind::Header => same_or_region(self.header_same_as_body, &self.header),
            crate::table::RowKind::Footer => same_or_region(self.footer_same_as_body, &self.footer),
            crate::table::RowKind::Body => None,
        };
        [self.body.clone(), column, row].into_iter().flatten().filter(|name| name != NO_CELL_STYLE).collect()
    }

    fn merge(&mut self, other: &Self) {
        if other.header.is_some() {
            self.header = other.header.clone();
        }
        if other.body.is_some() {
            self.body = other.body.clone();
        }
        if other.footer.is_some() {
            self.footer = other.footer.clone();
        }
        if other.left_column.is_some() {
            self.left_column = other.left_column.clone();
        }
        if other.right_column.is_some() {
            self.right_column = other.right_column.clone();
        }
        if other.header_same_as_body.is_some() {
            self.header_same_as_body = other.header_same_as_body;
        }
        if other.footer_same_as_body.is_some() {
            self.footer_same_as_body = other.footer_same_as_body;
        }
        if other.left_column_same_as_body.is_some() {
            self.left_column_same_as_body = other.left_column_same_as_body;
        }
        if other.right_column_same_as_body.is_some() {
            self.right_column_same_as_body = other.right_column_same_as_body;
        }
        if let Some(border) = &other.border {
            self.borders = std::array::from_fn(|_| CellStrokeAttrs::from_stroke(border));
        }
        for (edge, value) in self.borders.iter_mut().zip(&other.borders) {
            edge.merge(value);
        }
        if let Some(fills) = &other.alt_rows {
            self.row_fills = AltFillsAttrs::from_fills(fills);
        }
        self.row_fills.merge(&other.row_fills);
        self.column_fills.merge(&other.column_fills);
        self.row_strokes.merge(&other.row_strokes);
        self.column_strokes.merge(&other.column_strokes);
        if other.space_before.is_some() {
            self.space_before = other.space_before;
        }
        if other.space_after.is_some() {
            self.space_after = other.space_after;
        }
    }
}

impl CellStyle {
    /// Overlay the attributes `style` sets, as a style based on this one or a later region
    /// style applied over it would: stroke edges field by field. Name and based-on stay.
    pub fn merge(&mut self, style: &CellStyle) {
        if style.fill.is_some() {
            self.fill = style.fill.clone();
        }
        if style.fill_tint.is_some() {
            self.fill_tint = style.fill_tint;
        }
        if let Some(insets) = style.insets {
            self.inset_overrides = insets.map(Some);
        }
        for (slot, value) in self.inset_overrides.iter_mut().zip(style.inset_overrides) {
            if value.is_some() {
                *slot = value;
            }
        }
        if style.vj.is_some() {
            self.vj = style.vj;
        }
        if style.first_baseline.is_some() {
            self.first_baseline = style.first_baseline;
        }
        if style.first_baseline_min.is_some() {
            self.first_baseline_min = style.first_baseline_min;
        }
        if let Some(stroke) = &style.stroke {
            self.strokes = std::array::from_fn(|_| CellStrokeAttrs::from_stroke(stroke));
        }
        for (slot, attrs) in self.strokes.iter_mut().zip(&style.strokes) {
            slot.merge(attrs);
        }
        if style.paragraph_style.is_some() {
            self.paragraph_style = style.paragraph_style.clone();
        }
    }
}

/// Resolve a cell style with the same 32-level/cycle limit as paragraph styles.
pub fn resolve_cell_style(cells: &[CellStyle], name: &str) -> CellStyle {
    let mut chain = Vec::new();
    let mut cur = cells.iter().find(|s| s.name == name);
    while let Some(style) = cur {
        if chain.len() >= MAX_DEPTH || chain.iter().any(|s: &&CellStyle| s.name == style.name) {
            break;
        }
        chain.push(style);
        cur = style.based_on.as_deref().and_then(|base| cells.iter().find(|s| s.name == base));
    }
    let mut out = CellStyle { name: name.into(), ..Default::default() };
    for style in chain.into_iter().rev() {
        out.merge(style);
    }
    out
}

const MAX_DEPTH: usize = 32;

impl Styles {
    /// Resolve table style inheritance without recursion; repeated/missing bases stop the chain.
    pub fn resolve_table_style(&self, name: &str) -> TableStyle {
        let mut chain = Vec::new();
        let mut cur = self.table.iter().find(|s| s.name == name);
        while let Some(style) = cur {
            if chain.len() >= MAX_DEPTH || chain.iter().any(|s: &&TableStyle| s.name == style.name) {
                break;
            }
            chain.push(style);
            cur = style.based_on.as_deref().and_then(|base| self.table.iter().find(|s| s.name == base));
        }
        let mut out = TableStyle { name: name.into(), ..Default::default() };
        for style in chain.into_iter().rev() {
            out.merge(style);
        }
        out
    }

    pub fn para(&self, name: &str) -> Option<&ParagraphStyle> {
        self.paragraph.iter().find(|s| s.name == name)
    }
    pub fn para_mut(&mut self, name: &str) -> Option<&mut ParagraphStyle> {
        self.paragraph.iter_mut().find(|s| s.name == name)
    }
    pub fn char_style(&self, name: &str) -> Option<&CharacterStyle> {
        self.character.iter().find(|s| s.name == name)
    }
    pub fn char_style_mut(&mut self, name: &str) -> Option<&mut CharacterStyle> {
        self.character.iter_mut().find(|s| s.name == name)
    }
    pub fn object_style(&self, name: &str) -> Option<&ObjectStyle> {
        self.object.iter().find(|s| s.name == name)
    }
    /// The effects object style `name` sets, if any.
    pub fn object_effects(&self, name: &str) -> Option<&Effects> {
        self.object_style(name)?.effects.as_ref()
    }

    /// The paragraph style chain from root to `name` (cycle-safe): resolution starts at its first.
    pub fn para_chain(&self, name: &str) -> Vec<&ParagraphStyle> {
        Self::para_chain_by(name, |n| self.para(n))
    }

    /// The stand-in for character style `name` in a rule of the style ending `chain`
    /// ([`Self::para_chain`] order): the nearest entry wins.
    fn stand_in<'a>(&'a self, chain: &[&ParagraphStyle], name: &str, bullet: bool) -> Option<&'a String> {
        chain.iter().rev().find_map(|s| {
            let names = self.rule_names.get(&s.name)?;
            if bullet { &names.bullet } else { &names.chars }.get(name)
        })
    }

    /// Map the character styles `p`'s rules name through [`Self::rule_names`].
    fn map_rule_names(&self, chain: &[&ParagraphStyle], p: &mut ParaProps) {
        if self.rule_names.is_empty() {
            return;
        }
        let map = |name: &mut String, bullet: bool| {
            if let Some(to) = self.stand_in(chain, name, bullet) {
                name.clone_from(to);
            }
        };
        map(&mut p.drop_cap_style, false);
        p.nested_styles.iter_mut().for_each(|r| map(&mut r.style, false));
        p.grep_styles.iter_mut().for_each(|r| map(&mut r.style, false));
        p.nested_line_styles.iter_mut().for_each(|r| map(&mut r.style, false));
        map(&mut p.number_char_style, false);
        map(&mut p.bullet_char_style, true);
    }

    /// An edit of paragraph style `name` may send back a stand-in the style shows: put the
    /// authored name back in `set`, and, where a map entry showed it, leave out a rule that then
    /// only echoes what is inherited.
    pub fn authored_rules(&self, name: &str, set: &mut ParaAttrs) {
        let chain = self.para_chain(name);
        let Some(own) = chain.last() else { return };
        let mut inherited = ParaAttrs::default();
        chain.iter().for_each(|s| inherited.merge(&s.para));
        // True when `to` is what an entry shows (itself included); it then names the authored style.
        let back = |to: &mut String, bullet: bool| {
            let authored = chain.iter().rev().find_map(|s| {
                let names = self.rule_names.get(&s.name)?;
                let map = if bullet { &names.bullet } else { &names.chars };
                map.iter().find(|(k, v)| *v == to && self.stand_in(&chain, k, bullet) == Some(&*to))
            });
            authored.map(|(k, _)| to.clone_from(k)).is_some()
        };
        macro_rules! restore {
            ($field:ident, $bullet:expr, $value:ident => $names:expr) => {
                if let Some($value) = &mut set.$field {
                    let mut was_stand_in = false;
                    for n in $names {
                        was_stand_in |= back(n, $bullet);
                    }
                    if was_stand_in && own.para.$field.is_none() && set.$field == inherited.$field {
                        set.$field = None;
                    }
                }
            };
        }
        restore!(drop_cap_style, false, v => [v]);
        restore!(number_char_style, false, v => [v]);
        restore!(bullet_char_style, true, v => [v]);
        restore!(nested_styles, false, v => v.iter_mut().map(|r| &mut r.style));
        restore!(grep_styles, false, v => v.iter_mut().map(|r| &mut r.style));
        restore!(nested_line_styles, false, v => v.iter_mut().map(|r| &mut r.style));
    }

    /// After styles were replaced: an entry showing a stand-in of `before` that is one no longer
    /// gives the authored name. Run it before entries from another document are installed, which
    /// may name an ordinary style that was a stand-in here; then [`Self::prune_rule_names`].
    pub fn drop_lost_stand_ins(&mut self, before: &std::collections::BTreeSet<String>) {
        for names in self.rule_names.values_mut() {
            names.retain_held(before, &self.stand_ins);
        }
    }

    /// Drop the [`Self::rule_names`] entries that change nothing: a name mapped to itself where
    /// no style further up the chain maps it elsewhere.
    pub fn prune_rule_names(&mut self) {
        let styles: Vec<String> = self.rule_names.keys().cloned().collect();
        for style in styles {
            let chain = self.para_chain(&style);
            let above = chain.split_last().map_or(&[][..], |(_, above)| above);
            let Some(names) = self.rule_names.get(&style) else { continue };
            let useful = |k: &String, v: &String, bullet: bool| {
                k != v
                    || above.iter().any(|s| {
                        let names = self.rule_names.get(&s.name);
                        names.and_then(|n| if bullet { &n.bullet } else { &n.chars }.get(k)).is_some_and(|to| to != k)
                    })
            };
            let mut kept = names.clone();
            kept.chars.retain(|k, v| useful(k, v, false));
            kept.bullet.retain(|k, v| useful(k, v, true));
            if kept == RuleNames::default() {
                self.rule_names.remove(&style);
            } else {
                self.rule_names.insert(style, kept);
            }
        }
    }

    /// The paragraph styles by name, the first of each name (as [`Self::para`] finds it), for
    /// callers that look up every style: one map instead of a search per style.
    pub fn para_index(&self) -> std::collections::HashMap<&str, &ParagraphStyle> {
        let mut index = std::collections::HashMap::new();
        for s in &self.paragraph {
            index.entry(s.name.as_str()).or_insert(s);
        }
        index
    }

    /// [`Self::para_chain`] with styles found through `find` (a [`Self::para_index`]).
    pub fn para_chain_by<'a>(name: &str, find: impl Fn(&str) -> Option<&'a ParagraphStyle>) -> Vec<&'a ParagraphStyle> {
        let mut chain = Vec::new();
        let mut cur = find(name);
        while let Some(s) = cur {
            if chain.len() >= MAX_DEPTH || chain.iter().any(|c: &&ParagraphStyle| c.name == s.name) {
                break;
            }
            chain.push(s);
            cur = s.based_on.as_deref().and_then(&find);
        }
        chain.reverse();
        chain
    }

    fn char_chain(&self, name: &str) -> Vec<&CharacterStyle> {
        let mut chain = Vec::new();
        let max = MAX_DEPTH + usize::from(self.stand_ins.contains(name));
        let mut cur = self.char_style(name);
        while let Some(s) = cur {
            if chain.len() >= max || chain.iter().any(|c: &&CharacterStyle| c.name == s.name) {
                break;
            }
            chain.push(s);
            cur = s.based_on.as_deref().and_then(|b| self.char_style(b));
        }
        chain.reverse();
        chain
    }

    /// What the styles of `chain` ([`Self::para_chain`] order) resolve to.
    fn resolve_chain(&self, chain: &[&ParagraphStyle]) -> (ParaProps, CharProps) {
        let (mut pp, mut cp) = (ParaProps::default(), CharProps::default());
        for s in chain {
            pp.apply(&s.para);
            cp.apply(&s.chars);
        }
        self.map_rule_names(chain, &mut pp);
        (pp, cp)
    }

    /// Resolved paragraph attributes and the paragraph's base character attributes.
    pub fn resolve_para(&self, p: &ParaFormat) -> (ParaProps, CharProps) {
        let (mut pp, mut cp) = self.resolve_chain(&self.para_chain(&p.style));
        pp.apply(&p.para);
        cp.apply(&p.chars);
        (pp, cp)
    }

    /// What paragraph style `style` resolves to when based on `based`, which may not be its own
    /// Based On yet.
    pub fn resolve_para_over(&self, based: &str, style: &ParagraphStyle) -> (ParaProps, CharProps) {
        let mut chain = self.para_chain(based);
        chain.retain(|s| s.name != style.name);
        chain.drain(..chain.len().saturating_sub(MAX_DEPTH - 1));
        chain.push(style);
        self.resolve_chain(&chain)
    }

    /// Paragraph-style-only resolution (no local overrides).
    pub fn resolve_para_style(&self, name: &str) -> (ParaProps, CharProps) {
        self.resolve_para(&ParaFormat { style: name.into(), ..Default::default() })
    }

    /// Character attributes for a run: paragraph base ← character style chain ← local overrides.
    pub fn resolve_char(&self, para_chars: &CharProps, f: &CharFormat) -> CharProps {
        let mut cp = para_chars.clone();
        for s in self.char_chain(&f.style) {
            cp.apply(&s.chars);
        }
        cp.apply(&f.over);
        cp
    }

    /// The attributes character style `name` sets, with those of its Based On chain beneath them.
    pub fn char_style_attrs(&self, name: &str) -> CharAttrs {
        let mut a = CharAttrs::default();
        for s in self.char_chain(name) {
            a.merge(&s.chars);
        }
        a
    }

    /// Would making `name` based on `parent` create a cycle?
    pub fn para_based_on_cycles(&self, name: &str, parent: &str) -> bool {
        name == parent || self.para_chain(parent).iter().any(|s| s.name == name)
    }
    pub fn char_based_on_cycles(&self, name: &str, parent: &str) -> bool {
        name == parent || self.char_chain(parent).iter().any(|s| s.name == name)
    }

    /// A free name `base`, `base 2`, `base 3`…
    pub fn unique_name(existing: impl Fn(&str) -> bool, base: &str) -> String {
        if !existing(base) {
            return base.to_string();
        }
        (2..=usize::MAX).map(|i| format!("{base} {i}")).find(|n| !existing(n)).unwrap_or_else(|| format!("{base} copy"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn based_on_chain_resolves_in_order() {
        let mut st = Styles::default();
        st.paragraph.push(ParagraphStyle {
            name: "Body".into(),
            based_on: Some(BASIC_PARAGRAPH.into()),
            next_style: None,
            para: ParaAttrs { space_after: Some(6.0), ..Default::default() },
            chars: CharAttrs { size: Some(10.0), ..Default::default() },
            shortcut: String::new(),
        });
        st.paragraph.push(ParagraphStyle {
            name: "Body First".into(),
            based_on: Some("Body".into()),
            next_style: Some("Body".into()),
            para: ParaAttrs { first_line_indent: Some(0.0), ..Default::default() },
            chars: CharAttrs { size: Some(11.0), ..Default::default() },
            shortcut: String::new(),
        });
        let (pp, cp) = st.resolve_para_style("Body First");
        assert_eq!(pp.space_after, 6.0);
        assert_eq!(cp.size, 11.0);
        let f = CharFormat { style: NO_CHAR_STYLE.into(), over: CharAttrs { tracking: Some(10.0), ..Default::default() } };
        let r = st.resolve_char(&cp, &f);
        assert_eq!((r.size, r.tracking), (11.0, 10.0));
    }

    #[test]
    fn cycles_are_detected_and_safe() {
        let mut st = Styles::default();
        for (n, b) in [("A", "B"), ("B", "A")] {
            st.paragraph.push(ParagraphStyle {
                name: n.into(),
                based_on: Some(b.into()),
                next_style: None,
                para: ParaAttrs::default(),
                chars: CharAttrs::default(),
                shortcut: String::new(),
            });
        }
        let _ = st.resolve_para_style("A"); // terminates
        assert!(st.para_based_on_cycles("A", "B"));
        assert!(!st.para_based_on_cycles(BASIC_PARAGRAPH, NO_PARA_STYLE));
    }

    #[test]
    fn character_style_attrs_include_its_based_on_chain_only() {
        let mut st = Styles::default();
        let cs = |name: &str, based_on: Option<&str>, chars| CharacterStyle {
            name: name.into(),
            based_on: based_on.map(Into::into),
            chars,
            shortcut: String::new(),
        };
        st.character.push(cs("Base", None, CharAttrs { font_style: Some("Bold".into()), size: Some(9.0), ..Default::default() }));
        st.character.push(cs("Strong", Some("Base"), CharAttrs { size: Some(14.0), ..Default::default() }));
        st.character.push(cs("Loop", Some("Loop"), CharAttrs { tracking: Some(5.0), ..Default::default() }));
        assert_eq!(st.char_style_attrs("Strong"), CharAttrs { font_style: Some("Bold".into()), size: Some(14.0), ..Default::default() });
        assert_eq!(st.char_style_attrs("Loop"), CharAttrs { tracking: Some(5.0), ..Default::default() });
        assert!(st.char_style_attrs(NO_CHAR_STYLE).is_empty());
        assert!(st.char_style_attrs("Missing").is_empty());
    }

    #[test]
    fn legacy_cell_and_table_style_json_keep_uniform_values() {
        let cell: CellStyle =
            serde_json::from_str(r#"{"name":"Legacy","insets":[1,2,3,4],"stroke":{"weight":2,"color":"Brand","tint":0.5,"kind":{"kind":"solid"}}}"#)
                .unwrap();
        assert!(cell.based_on.is_none());
        assert!(no_edge_attrs(&cell.strokes));
        assert!(no_inset_attrs(&cell.inset_overrides));
        let resolved = resolve_cell_style(std::slice::from_ref(&cell), "Legacy");
        let mut target = crate::table::Cell::default();
        resolved.apply_to(&mut target);
        assert_eq!(target.insets, [1.0, 2.0, 3.0, 4.0]);
        assert!(target.strokes.iter().all(|s| s.weight == 2.0 && s.color == "Brand" && s.tint == 0.5));
        let json = serde_json::to_value(&cell).unwrap();
        assert!(json.get("strokes").is_none());
        assert_eq!(serde_json::from_value::<CellStyle>(json).unwrap(), cell);

        let table: TableStyle =
            serde_json::from_str(r#"{"name":"Legacy","body":"Legacy","border":{"weight":3},"altRows":{"first":2,"firstColor":"Brand"}}"#).unwrap();
        let styles = Styles { cell: vec![cell], table: vec![table.clone()], ..Styles::default() };
        let mut target = crate::table::Table::new(1, 1, 2, 0, 0, 100.0);
        styles.resolve_table_style("Legacy").apply_to(&mut target, &styles.cell);
        assert_eq!(target.options.border_for(3).weight, 3.0);
        assert_eq!(target.options.alt_rows.as_ref().unwrap().first, 2);
        assert_eq!(target.cell(0, 0).unwrap().strokes[0].weight, 2.0);
        assert_eq!(serde_json::from_str::<TableStyle>(&serde_json::to_string(&table).unwrap()).unwrap(), table);
    }

    #[test]
    fn table_region_flags_cover_footer_right_column_and_rtl() {
        let cells = [
            CellStyle { name: "Body".into(), fill: Some("Body".into()), ..Default::default() },
            CellStyle { name: "Footer".into(), fill: Some("Footer".into()), ..Default::default() },
            CellStyle { name: "Right".into(), fill: Some("Right".into()), ..Default::default() },
        ];
        let mut style = TableStyle {
            body: Some("Body".into()),
            footer: Some("Footer".into()),
            right_column: Some("Right".into()),
            footer_same_as_body: Some(false),
            right_column_same_as_body: Some(false),
            ..Default::default()
        };
        for direction in [crate::TextDirection::LeftToRight, crate::TextDirection::RightToLeft] {
            let mut table = crate::table::Table::new(1, 1, 3, 0, 1, 100.0);
            table.options.direction = direction;
            let right = if direction == crate::TextDirection::LeftToRight { 2 } else { 0 };
            style.apply_to(&mut table, &cells);
            assert_eq!(table.cell(0, right).unwrap().fill, "Right");
            assert_eq!(table.cell(1, right).unwrap().fill, "Footer");
        }
        style.footer_same_as_body = Some(true);
        style.right_column_same_as_body = Some(true);
        let mut table = crate::table::Table::new(1, 1, 3, 0, 1, 100.0);
        style.apply_to(&mut table, &cells);
        assert!(table.cells.iter().all(|c| c.fill == "Body"));
    }

    #[test]
    fn single_column_tables_use_a_configured_right_region_when_left_is_absent() {
        let cells = [CellStyle { name: "Right".into(), fill: Some("Right".into()), ..Default::default() }];
        let style = TableStyle { right_column: Some("Right".into()), ..Default::default() };
        let mut table = crate::table::Table::new(1, 1, 1, 0, 0, 100.0);
        style.apply_to(&mut table, &cells);
        assert_eq!(table.cell(0, 0).unwrap().fill, "Right");
    }

    #[test]
    fn cell_and_table_style_resolution_stop_at_the_depth_limit() {
        let cells: Vec<_> = (0..40)
            .map(|i| CellStyle {
                name: i.to_string(),
                based_on: Some((i + 1).to_string()),
                fill: (i == 32).then(|| "Too deep".into()),
                fill_tint: (i == 31).then_some(0.5),
                ..Default::default()
            })
            .collect();
        let resolved = resolve_cell_style(&cells, "0");
        assert!(resolved.fill.is_none());
        assert_eq!(resolved.fill_tint, Some(0.5));
        let styles = Styles {
            table: (0..40)
                .map(|i| TableStyle {
                    name: i.to_string(),
                    based_on: Some((i + 1).to_string()),
                    space_before: (i == 32).then_some(123.0),
                    space_after: (i == 31).then_some(15.0),
                    ..Default::default()
                })
                .collect(),
            ..Styles::default()
        };
        let resolved = styles.resolve_table_style("0");
        assert!(resolved.space_before.is_none());
        assert_eq!(resolved.space_after, Some(15.0));
    }

    #[test]
    fn differs_names_only_attributes_the_style_defines_and_the_cell_changed() {
        let mut style = CellStyle { name: "Shaded".into(), fill: Some("Brand".into()), insets: Some([6.0; 4]), ..Default::default() };
        style.strokes[0].weight = Some(2.0);
        let mut cell = crate::table::Cell::default();
        style.apply_to(&mut cell);
        assert!(style.differs(&cell).is_empty());
        cell.fill = "Other".into();
        cell.vj = crate::item::VerticalJustification::Bottom;
        cell.strokes[0].color = "Other".into();
        assert_eq!(style.differs(&cell), [CellAttr::Fill]);
    }

    #[test]
    fn unique_names() {
        let names = ["Body", "Body 2"];
        assert_eq!(Styles::unique_name(|n| names.contains(&n), "Body"), "Body 3");
        assert_eq!(Styles::unique_name(|n| names.contains(&n), "Head"), "Head");
    }

    #[test]
    fn prune_keeps_an_identity_entry_under_any_ancestor_that_maps_the_name() {
        let mut st = Styles::default();
        for (name, based_on) in [("G", None), ("M", Some("G")), ("Q", Some("M"))] {
            st.paragraph.push(ParagraphStyle {
                name: name.into(),
                based_on: based_on.map(str::to_string),
                next_style: None,
                para: ParaAttrs::default(),
                chars: CharAttrs::default(),
                shortcut: String::new(),
            });
        }
        for (style, to) in [("G", "C"), ("M", "B"), ("Q", "B")] {
            let chars = [("B".to_string(), to.to_string())].into();
            st.rule_names.insert(style.into(), RuleNames { chars, ..Default::default() });
        }
        st.prune_rule_names();
        assert_eq!(st.rule_names.keys().collect::<Vec<_>>(), ["G", "M", "Q"]);
    }

    #[test]
    fn a_style_over_a_chosen_based_on_shows_its_own_stand_ins() {
        let mut st = Styles::default();
        let style = |name: &str, based_on: Option<&str>| ParagraphStyle {
            name: name.into(),
            based_on: based_on.map(str::to_string),
            next_style: None,
            para: ParaAttrs::default(),
            chars: CharAttrs::default(),
            shortcut: String::new(),
        };
        let mut parent = style("P", None);
        parent.para.grep_styles = Some(vec![crate::GrepStyle { style: "Bold".into(), pattern: "b".into() }]);
        let child = style("Q", Some("P"));
        st.paragraph.extend([parent, child.clone()]);
        let chars = [("Bold".to_string(), "Bold (Q)".to_string())].into();
        st.rule_names.insert("Q".into(), RuleNames { chars, ..Default::default() });
        assert_eq!(st.resolve_para_over("P", &child).0.grep_styles[0].style, "Bold (Q)");
    }

    #[test]
    fn clearing_overrides_under_a_style_that_sets_only_a_fill_colour_keeps_the_tables_own_counts() {
        let own = crate::table::AltFills { first: 2, first_color: "[Paper]".into(), next: 2, next_color: "[Black]".into(), ..Default::default() };
        let mut t = crate::table::Table::new(1, 4, 4, 0, 0, 100.0);
        t.options.alt_rows = Some(own.clone());
        t.options.alt_cols = Some(own.clone());
        let colour = AltFillsAttrs { first_color: Some("[Black]".into()), ..Default::default() };
        let ts = TableStyle { name: "Tinted".into(), row_fills: colour.clone(), column_fills: colour, ..Default::default() };
        restyle_table(&mut t, &ts, &ts, false);
        for fills in [&t.options.alt_rows, &t.options.alt_cols] {
            let fills = fills.as_ref().expect("the pattern stays");
            assert_eq!((fills.first, fills.next), (own.first, own.next), "the style sets no counts");
            assert_ne!(fills.first_color, own.first_color, "the style's colour replaces the table's own");
        }
    }
}
