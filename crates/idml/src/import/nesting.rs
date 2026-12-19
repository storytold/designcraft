//! Nesting limits, applied to the parsed parts before anything walks them.
//!
//! Reading the model and importing it recurse once per level, and a table, a footnote or a page
//! item costs a debug build tens of kilobytes of stack each. A package nested as deeply as the XML
//! parser allows ran a thread's stack out, which aborts the process. What goes past a limit is left
//! out, with everything inside it, and the import says so.

use std::collections::BTreeMap;

use craft_idml::model::{GraphicKind, ItemKind};
use craft_xml::{El, Node};

/// Tables, footnotes and endnote texts inside one another.
const MAX_TABLES: usize = 8;
/// Page items inside one another: group members, anchored objects, content pasted into a frame.
const MAX_ITEMS: usize = 32;
/// Elements inside one another, from a part's own contents down; InDesign's packages stay under a
/// few dozen. The layer tree of a placed graphic is not counted: it may be as deep as the XML parser
/// allows (the exporter writes up to 239 levels), is read without recursion, and its conversion
/// costs little stack.
const MAX_ELEMENTS: usize = 96;
/// A file chooses its element names, so a warning lists only so many, each only so long.
const MAX_NAMES: usize = 8;
const MAX_NAME_CHARS: usize = 40;

#[derive(Clone, Copy, Default)]
struct Depth {
    elements: usize,
    tables: usize,
    items: usize,
    place: Place,
}

/// Where an element is, as far as a graphic's layer tree goes.
#[derive(Clone, Copy, Default, PartialEq)]
enum Place {
    #[default]
    Other,
    Item,
    Graphic,
    /// `GraphicLayerOption` of a graphic in a page item, or a `GraphicLayer` of its tree.
    Layers,
}

impl Depth {
    /// The depth inside a child element `name`; `None` when that passes a limit.
    fn enter(mut self, name: &str) -> Option<Depth> {
        let layer = self.place == Place::Layers && name == "GraphicLayer";
        self.elements += usize::from(!layer);
        self.place = match self.place {
            _ if layer => Place::Layers,
            _ if ItemKind::of(name).is_some() => Place::Item,
            Place::Item if GraphicKind::of(name).is_some() => Place::Graphic,
            Place::Graphic if name == "GraphicLayerOption" => Place::Layers,
            _ => Place::Other,
        };
        if matches!(name, "Table" | "Footnote" | "EndnoteRange") {
            self.tables += 1;
        } else if self.place == Place::Item {
            self.items += 1;
        }
        (self.elements <= MAX_ELEMENTS && self.tables <= MAX_TABLES && self.items <= MAX_ITEMS).then_some(self)
    }
}

/// Removes from `parts` what is nested past a limit; the warning that names it, when anything was.
pub(super) fn limit(parts: &mut [El]) -> Option<String> {
    let mut dropped = BTreeMap::new();
    for part in parts {
        prune(part, Depth::default(), &mut dropped);
    }
    if dropped.is_empty() {
        return None;
    }
    let mut names: Vec<String> = dropped.iter().take(MAX_NAMES).map(|(name, count)| format!("{name} ({count})")).collect();
    if dropped.len() > MAX_NAMES {
        names.push(format!("{} other kinds", dropped.len() - MAX_NAMES));
    }
    Some(format!(
        "content nested too deeply was left out, with everything inside it: {} (at most {MAX_TABLES} tables, footnotes and endnote texts, {MAX_ITEMS} page items and {MAX_ELEMENTS} elements can be inside one another)",
        names.join(", ")
    ))
}

fn prune(el: &mut El, depth: Depth, dropped: &mut BTreeMap<String, usize>) {
    el.children.retain_mut(|node| {
        let Node::El(child) = node else { return true };
        match depth.enter(child.local()) {
            Some(inside) => {
                prune(child, inside, dropped);
                true
            }
            None => {
                *dropped.entry(child.local().chars().take(MAX_NAME_CHARS).collect::<String>()).or_insert(0usize) += 1;
                false
            }
        }
    });
}
