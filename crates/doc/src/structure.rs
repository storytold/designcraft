//! Document structure: preset tags and their roles, the stored structure tree
//! (`XmlSettings::elements`), and its resolution against the layout.
//!
//! The stored model follows the shape of storytold/designcraft#2595 (r31lin), so the two
//! share one model.

use serde::{Deserialize, Serialize};

use crate::{Document, Item, ItemId, StoryId};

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
    /// A kind written by a newer version: kept, shown, not exported.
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

impl Document {
    /// Tagged items in layout order (pages, then top to bottom, left to right), nested ones
    /// included.
    pub fn tagged_items(&self) -> Vec<ItemId> {
        // Part A: moved here from `designcraft_engine::cmd::xml::tagged`.
        Vec::new()
    }

    /// The resolved structure: stored elements in their order (dead ones skipped), then tagged
    /// items no element covers, in `tagged_items` order. Story nodes carry their
    /// paragraph-mapped and inline-tagged text as derived children.
    pub fn structure(&self) -> Vec<StructNode> {
        // Part A.
        Vec::new()
    }

    /// The `frame` of every Story and Item node of `structure()`, in pre-order (a story once).
    pub fn structure_items(&self) -> Vec<ItemId> {
        // Part A.
        Vec::new()
    }

    /// Rewrites the stored tree from `structure()`: dead elements dropped, implicit nodes given
    /// new ids, Story and Item element tags set to the resolved tag. Every structure-editing
    /// command calls it first.
    pub fn materialize_structure(&mut self) {
        // Part A.
    }
}
