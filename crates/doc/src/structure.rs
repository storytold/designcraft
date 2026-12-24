//! Document structure: preset tags and their roles, the stored structure tree
//! (`XmlSettings::elements`), and its resolution against the layout.
//!
//! The stored model follows the shape of storytold/designcraft#2595 (r31lin), so the two
//! share one model.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::geom::Affine;
use crate::{Document, Item, ItemId, Story, StoryId};

/// A tag with a fixed meaning. Presets are not stored in a new document; applying one adds it
/// to `XmlSettings::tags` with this colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetTag {
    pub name: &'static str,
    pub color: [u8; 3],
}

/// The preset tags, in Tags panel order. Neighbours have clearly different colours.
pub const PRESET_TAGS: &[PresetTag] = &[
    PresetTag { name: "Story", color: [0x4c, 0x7e, 0xd9] },
    PresetTag { name: "Figure", color: [0xd9, 0x8a, 0x2b] },
    PresetTag { name: "Artifact", color: [0x8c, 0x8c, 0x8c] },
    PresetTag { name: "Article", color: [0x3f, 0xa3, 0x5b] },
    PresetTag { name: "Cell", color: [0xb5, 0x4f, 0xc4] },
    PresetTag { name: "P", color: [0x2e, 0xa8, 0xb0] },
    PresetTag { name: "H", color: [0xd6, 0x45, 0x45] },
    PresetTag { name: "H1", color: [0x9e, 0x6b, 0x2f] },
    PresetTag { name: "H2", color: [0x5a, 0x5f, 0xd6] },
    PresetTag { name: "H3", color: [0xc9, 0xa2, 0x27] },
    PresetTag { name: "H4", color: [0x2f, 0x8f, 0x86] },
    PresetTag { name: "H5", color: [0xc2, 0x4f, 0x8a] },
    PresetTag { name: "H6", color: [0x6f, 0x9a, 0x3a] },
];

/// The preset named `name` (case-sensitive: `story` is a user tag).
pub fn preset(name: &str) -> Option<&'static PresetTag> {
    PRESET_TAGS.iter().find(|p| p.name == name)
}

/// What a tag means for tagged PDF and other structure consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StructRole {
    Story,
    Figure,
    Artifact,
    Article,
    Cell,
    Paragraph,
    /// `H` is level 0, `H1`…`H6` are 1…6.
    Heading(u8),
    Custom,
}

/// The role of tag `tag`: a preset's meaning, `Custom` for every other name.
pub fn struct_role(tag: &str) -> StructRole {
    match tag {
        "Story" => StructRole::Story,
        "Figure" => StructRole::Figure,
        "Artifact" => StructRole::Artifact,
        "Article" => StructRole::Article,
        "Cell" => StructRole::Cell,
        "P" => StructRole::Paragraph,
        "H" => StructRole::Heading(0),
        "H1" => StructRole::Heading(1),
        "H2" => StructRole::Heading(2),
        "H3" => StructRole::Heading(3),
        "H4" => StructRole::Heading(4),
        "H5" => StructRole::Heading(5),
        "H6" => StructRole::Heading(6),
        _ => StructRole::Custom,
    }
}

/// A stored structure element. Ids start at 1; 0 means the root.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlElement {
    pub tag: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(String, String)>,
    /// 0: the root.
    #[serde(default)]
    pub parent: u64,
    #[serde(default)]
    pub content: XmlContent,
    /// Only `None` and `Unknown` elements have children.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<u64>,
}

impl XmlElement {
    /// The first value of attribute `name`.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// What a structure element stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum XmlContent {
    /// A structural element (Article, custom wrappers).
    #[default]
    None,
    /// A tagged text frame's story, all its frames.
    Story { story: StoryId },
    /// A tagged frame that is not a text frame (graphic, group, shape).
    Item { item: ItemId },
    /// A table, by its id (unique in the document). Read from IDML.
    Table {
        table: u64,
        /// The paragraph breaks before and after the table's anchor paragraph that the import
        /// added (a table has a paragraph of its own here, not in InDesign): left out on export.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        added_break_before: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        added_break_after: bool,
    },
    /// A table cell: its table and its index in the table's row-major cells. Read from IDML.
    Cell { table: u64, cell: usize },
    /// Text inside a story or cell: the runs whose `CharAttrs::xml_element` is this element.
    /// Read from IDML.
    Text,
    /// A kind written by a newer version: kept, shown and written to XML as stored; no element
    /// of its own in tagged PDF.
    #[serde(other)]
    Unknown,
}

/// One node of the resolved structure (`Document::structure`).
#[derive(Clone, Debug, PartialEq)]
pub struct StructNode {
    /// The stored element; `None` for implicit and derived nodes.
    pub element: Option<u64>,
    pub tag: String,
    pub role: StructRole,
    pub content: XmlContent,
    /// The Item element's item, or the Story's thread-head frame.
    pub frame: Option<ItemId>,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<StructNode>,
    /// Paragraph-mapped and inline-tagged text of a story: shown, not stored or editable.
    pub derived: bool,
}

/// The tagged-PDF role of one paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParaRole {
    P,
    /// Level 1…6 (`H` writes level 1).
    Heading(u8),
    BlockQuote,
}

/// The tagged-PDF role of a paragraph with style `para_style` in a story node of role
/// `story_role`. First match wins: the style's `style_map` tag when it is a preset P/H/Hn, the
/// style's Export Tagging, the story's role when it is P or a heading, else `P`.
pub fn pdf_para_role(doc: &Document, para_style: &str, story_role: StructRole) -> ParaRole {
    let from_role = |r: StructRole| match r {
        StructRole::Paragraph => Some(ParaRole::P),
        StructRole::Heading(n) => Some(ParaRole::Heading(n.clamp(1, 6))),
        _ => None,
    };
    if let Some(r) = doc.xml.style_map.iter().find(|(s, _)| s == para_style).and_then(|(_, t)| from_role(struct_role(t))) {
        return r;
    }
    match doc.styles.export_tag(para_style, false).map(|e| e.tag.as_str()).unwrap_or("") {
        h if h.len() == 2 && h.starts_with('h') => {
            return ParaRole::Heading(h[1..].parse::<u8>().unwrap_or(1).clamp(1, 6));
        }
        "p" => return ParaRole::P,
        "blockquote" => return ParaRole::BlockQuote,
        _ => {}
    }
    from_role(story_role).unwrap_or(ParaRole::P)
}

impl Item {
    /// Tagged PDF: decoration, not content (Object Export Options or the Artifact tag).
    pub fn is_artifact(&self) -> bool {
        self.export_options.artifact || self.xml_tag == "Artifact"
    }
}

impl crate::XmlSettings {
    /// A fresh element id: above every stored one, or the first free one when a file holds the
    /// largest id.
    pub fn next_element_id(&self) -> u64 {
        crate::ids::next_local_id(self.elements.keys().copied().chain([0]))
    }
}

impl Document {
    /// Tagged items in layout order (pages, then top to bottom, left to right), nested ones
    /// included.
    pub fn tagged_items(&self) -> Vec<ItemId> {
        let mut keyed: Vec<((usize, i64, i64), ItemId)> = Vec::new();
        for (si, sp) in self.spreads.iter().enumerate() {
            let first = self.first_page_of_spread(si);
            // Pre-order, each item with the transform of the groups around it.
            let mut stack: Vec<(&Item, Affine)> = sp.items.iter().rev().map(|it| (it.as_ref(), Affine::IDENTITY)).collect();
            while let Some((it, outer)) = stack.pop() {
                if !it.xml_tag.is_empty() {
                    let b = it.bounds_under(outer).unwrap_or_default();
                    let page = first + sp.page_at_x(b.center().x).unwrap_or(0);
                    keyed.push(((page, (b.y0 * 10.0) as i64, (b.x0 * 10.0) as i64), it.id));
                }
                let xf = outer * it.xf;
                stack.extend(it.children().iter().rev().map(|c| (c.as_ref(), xf)));
            }
        }
        keyed.sort_by_key(|(k, _)| *k);
        keyed.into_iter().map(|(_, i)| i).collect()
    }

    /// The resolved structure: stored elements in their order (dead ones skipped), then tagged
    /// items no element covers, in `tagged_items` order. Story nodes carry their
    /// paragraph-mapped and inline-tagged text as derived children.
    pub fn structure(&self) -> Vec<StructNode> {
        let mut r = Resolver::new(self);
        let mut out: Vec<StructNode> = self.xml.root_children.iter().filter_map(|id| r.element(*id, 0)).collect();
        for id in self.tagged_items() {
            let Some(it) = r.on_doc.get(&id).copied() else { continue };
            match it.text_frame() {
                Some(tf) => {
                    if !r.stories.insert(tf.story) {
                        continue;
                    }
                    if let Some(st) = self.story(tf.story) {
                        out.push(r.story_node(None, st, &it.xml_tag, Vec::new()));
                    }
                }
                None => {
                    if r.items.insert(id) {
                        out.push(item_node(None, it.xml_tag.clone(), id, Vec::new()));
                    }
                }
            }
        }
        out
    }

    /// The `frame` of every Story and Item node of `structure()`, in pre-order (a story once).
    pub fn structure_items(&self) -> Vec<ItemId> {
        fn visit(nodes: &[StructNode], out: &mut Vec<ItemId>) {
            for n in nodes {
                if matches!(n.content, XmlContent::Story { .. } | XmlContent::Item { .. })
                    && let Some(f) = n.frame
                {
                    out.push(f);
                }
                visit(&n.children, out);
            }
        }
        let mut out = Vec::new();
        visit(&self.structure(), &mut out);
        out
    }

    /// The text range of each derived child of story `story`'s node, in the pre-order
    /// `structure()` gives them (mapped paragraphs, then the inline-tagged runs inside each).
    pub fn derived_ranges(&self, story: StoryId) -> Vec<Range<usize>> {
        fn visit(parts: &[Derived], out: &mut Vec<Range<usize>>) {
            for p in parts {
                out.push(p.range.clone());
                visit(&p.children, out);
            }
        }
        let mut out = Vec::new();
        if let Some(st) = self.story(story) {
            visit(&derived(self, st), &mut out);
        }
        out
    }

    /// Turns the stored element of `story` into an Item element of `frame`, for a frame that
    /// keeps its tag when its story goes, so the element keeps its place and attributes.
    pub fn story_element_to_item(&mut self, story: StoryId, frame: ItemId) {
        if self.item(frame).is_none_or(|it| it.xml_tag.is_empty()) {
            return;
        }
        for el in self.xml.elements.values_mut() {
            if el.content == (XmlContent::Story { story }) {
                el.content = XmlContent::Item { item: frame };
            }
        }
    }

    /// Rewrites the stored tree from `structure()`: dead elements dropped, implicit nodes given
    /// new ids, Story and Item element tags set to the resolved tag. Every structure-editing
    /// command calls it first.
    pub fn materialize_structure(&mut self) {
        fn store(n: &StructNode, parent: u64, used: &mut BTreeSet<u64>, out: &mut BTreeMap<u64, XmlElement>) -> Option<u64> {
            if n.derived {
                return None;
            }
            let id = n.element.unwrap_or_else(|| {
                let id = crate::ids::next_local_id(used.iter().copied());
                used.insert(id);
                id
            });
            let children = n.children.iter().filter_map(|c| store(c, id, used, out)).collect();
            out.insert(id, XmlElement { tag: n.tag.clone(), attrs: n.attrs.clone(), parent, content: n.content, children });
            Some(id)
        }
        let nodes = self.structure();
        // New ids go above every id the document has held so far, the dead ones included (or
        // into a gap when a file holds the largest id).
        let mut used: BTreeSet<u64> = self.xml.elements.keys().copied().chain([0]).collect();
        let mut elements = BTreeMap::new();
        let root_children = nodes.iter().filter_map(|n| store(n, 0, &mut used, &mut elements)).collect();
        // The elements inside a story (its tables, their cells, tagged text) are not nodes of the
        // resolved structure: they stay under the story element that held them.
        fn inner(c: XmlContent) -> bool {
            matches!(c, XmlContent::Table { .. } | XmlContent::Cell { .. } | XmlContent::Text)
        }
        fn keep(id: u64, old: &BTreeMap<u64, XmlElement>, out: &mut BTreeMap<u64, XmlElement>, depth: usize) {
            if depth > MAX_STRUCTURE_DEPTH || out.contains_key(&id) {
                return;
            }
            if let Some(el) = old.get(&id) {
                out.insert(id, el.clone());
                for c in &el.children {
                    keep(*c, old, out, depth + 1);
                }
            }
        }
        let old = &self.xml.elements;
        let holders: Vec<u64> = elements.iter().filter(|(_, el)| !inner(el.content)).map(|(id, _)| *id).collect();
        for id in holders {
            let Some(was) = old.get(&id) else { continue };
            let lost: Vec<u64> =
                was.children.iter().copied().filter(|c| !elements.contains_key(c) && old.get(c).is_some_and(|e| inner(e.content))).collect();
            for c in &lost {
                keep(*c, old, &mut elements, 0);
            }
            if let Some(el) = elements.get_mut(&id) {
                el.children.extend(lost);
            }
        }
        self.xml.elements = elements;
        self.xml.root_children = root_children;
    }
}

/// Stored elements nested deeper than this are not resolved: a file can't make resolution (or
/// what walks its result) recurse without bound. A root child is at depth 0, its children at 1.
pub const MAX_STRUCTURE_DEPTH: usize = 256;

fn item_node(element: Option<u64>, tag: String, item: ItemId, attrs: Vec<(String, String)>) -> StructNode {
    StructNode {
        element,
        role: struct_role(&tag),
        tag,
        content: XmlContent::Item { item },
        frame: Some(item),
        attrs,
        children: Vec::new(),
        derived: false,
    }
}

/// Walks the stored tree once, remembering what is already placed.
struct Resolver<'a> {
    doc: &'a Document,
    /// Every item on a document spread, nested ones included.
    on_doc: HashMap<ItemId, &'a Item>,
    seen: HashSet<u64>,
    stories: HashSet<StoryId>,
    items: HashSet<ItemId>,
}

impl<'a> Resolver<'a> {
    fn new(doc: &'a Document) -> Self {
        let mut on_doc = HashMap::new();
        for sp in &doc.spreads {
            for top in &sp.items {
                top.walk(&mut |it: &'a Item| {
                    on_doc.insert(it.id, it);
                });
            }
        }
        Resolver { doc, on_doc, seen: HashSet::new(), stories: HashSet::new(), items: HashSet::new() }
    }

    /// The node of stored element `id`, or `None` when it is dead, unknown or already placed.
    fn element(&mut self, id: u64, depth: usize) -> Option<StructNode> {
        if id == 0 || depth > MAX_STRUCTURE_DEPTH || !self.seen.insert(id) {
            return None;
        }
        let doc = self.doc;
        let el = doc.xml.elements.get(&id)?;
        match el.content {
            XmlContent::Story { story } => {
                let st = doc.story(story)?;
                if self.stories.contains(&story) || !st.frames.iter().any(|f| self.on_doc.contains_key(f)) {
                    return None;
                }
                self.stories.insert(story);
                Some(self.story_node(Some(id), st, &el.tag, el.attrs.clone()))
            }
            XmlContent::Item { item } => {
                let it = self.on_doc.get(&item).copied()?;
                // A frame converted to a text frame since (it keeps its id and tag): its story's
                // node, in the element's place.
                if let Some(tf) = it.text_frame() {
                    let st = doc.story(tf.story)?;
                    if !self.stories.insert(tf.story) {
                        return None;
                    }
                    return Some(self.story_node(Some(id), st, &el.tag, el.attrs.clone()));
                }
                if !self.items.insert(item) {
                    return None;
                }
                let tag = if it.xml_tag.is_empty() { el.tag.clone() } else { it.xml_tag.clone() };
                Some(item_node(Some(id), tag, item, el.attrs.clone()))
            }
            XmlContent::None | XmlContent::Unknown | XmlContent::Table { .. } | XmlContent::Cell { .. } | XmlContent::Text => {
                let children = el.children.iter().filter_map(|c| self.element(*c, depth + 1)).collect();
                Some(StructNode {
                    element: Some(id),
                    tag: el.tag.clone(),
                    role: struct_role(&el.tag),
                    content: el.content,
                    frame: None,
                    attrs: el.attrs.clone(),
                    children,
                    derived: false,
                })
            }
        }
    }

    /// A story's node: tagged as its thread head when that frame has a tag, else `fallback`.
    fn story_node(&self, element: Option<u64>, st: &Story, fallback: &str, attrs: Vec<(String, String)>) -> StructNode {
        let head = st.frames.first().copied();
        let head_tag =
            head.and_then(|h| self.on_doc.get(&h).copied().or_else(|| self.doc.item(h))).map(|it| it.xml_tag.as_str()).filter(|t| !t.is_empty());
        // Artifact marks a frame as decoration; a story an untagged frame heads is not one when
        // no stored element says so.
        let fallback = if element.is_none() && struct_role(fallback) == StructRole::Artifact { "Story" } else { fallback };
        let tag = head_tag.unwrap_or(fallback).to_string();
        StructNode {
            element,
            role: struct_role(&tag),
            tag,
            content: XmlContent::Story { story: st.id },
            frame: head,
            attrs,
            children: derived(self.doc, st).into_iter().map(Derived::node).collect(),
            derived: false,
        }
    }
}

/// A derived child of a story: a mapped paragraph or an inline-tagged run.
struct Derived {
    tag: String,
    range: Range<usize>,
    children: Vec<Derived>,
}

impl Derived {
    fn node(self) -> StructNode {
        StructNode {
            element: None,
            role: struct_role(&self.tag),
            tag: self.tag,
            content: XmlContent::None,
            frame: None,
            attrs: Vec::new(),
            children: self.children.into_iter().map(Derived::node).collect(),
            derived: true,
        }
    }
}

/// One part per paragraph whose style is mapped to a tag (holding its inline-tagged runs), and
/// the inline-tagged runs of unmapped paragraphs: the shape XML export writes.
fn derived(doc: &Document, st: &Story) -> Vec<Derived> {
    let runs: Vec<_> = st.runs().collect();
    let mut out = Vec::new();
    for (i, r) in st.para_ranges().into_iter().enumerate() {
        let mapped = st.paras.get(i).and_then(|pf| doc.xml.style_map.iter().find(|(s, _)| *s == pf.style)).map(|(_, t)| t.clone());
        let inline = inline_runs(&runs, r.clone());
        match mapped {
            Some(tag) => out.push(Derived { tag, range: r, children: inline }),
            None => out.extend(inline),
        }
    }
    out
}

/// The inline-tagged runs of paragraph range `r`, neighbours with the same tag joined.
fn inline_runs(runs: &[(Range<usize>, &crate::CharFormat)], r: Range<usize>) -> Vec<Derived> {
    let mut out: Vec<Derived> = Vec::new();
    let first = runs.partition_point(|(rr, _)| rr.end <= r.start);
    for (rr, f) in runs.iter().skip(first).take_while(|(rr, _)| rr.start < r.end) {
        let (a, b) = (rr.start.max(r.start), rr.end.min(r.end));
        let Some(tag) = f.over.xml_tag.as_deref().filter(|t| !t.is_empty()) else { continue };
        if a >= b {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.tag == tag && last.range.end == a => last.range.end = b,
            _ => out.push(Derived { tag: tag.to_string(), range: a..b, children: Vec::new() }),
        }
    }
    out
}
