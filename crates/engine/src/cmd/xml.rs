//! Structure and XML: tags on frames (Tags panel), paragraph styles mapped to tags, the structure
//! tree, XML export and import (content flows into the frames with matching tags).

use std::collections::{HashMap, HashSet};

use designcraft_doc::{
    Content, Document, Item, ItemId, PRESET_TAGS, Story, StoryId, StructNode, StructRole, XmlContent, XmlElement, XmlSettings, XmlTag, preset,
    struct_role,
};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, ids_param, ok, str_param};
use crate::{Result, Session};

const COLORS: [[u8; 3]; 6] = [[230, 120, 40], [60, 140, 220], [70, 170, 90], [200, 70, 160], [150, 110, 220], [200, 170, 40]];

fn root_name(d: &Document) -> String {
    safe_name(&d.xml.root, "Root")
}

/// A name from the document written into exported markup: names a file brought along are not trusted,
/// so one that is not a valid XML name (`a><evil x="1`) is replaced by `fallback`.
fn safe_name(n: &str, fallback: &str) -> String {
    if valid_name(n) { n.to_string() } else { fallback.to_string() }
}

/// The name the XML export writes for a structure node.
fn written_tag(n: &StructNode) -> String {
    match n.content {
        XmlContent::Story { .. } | XmlContent::Item { .. } => safe_name(&n.tag, "Object"),
        XmlContent::None | XmlContent::Unknown => safe_name(&n.tag, "Element"),
    }
}

/// The XML 1.0 (5th ed.) `Name` production, without `:` (no namespaces).
fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(name_start_char) && c.all(name_char)
}

fn name_start_char(c: char) -> bool {
    matches!(c,
        '_' | 'A'..='Z' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn name_char(c: char) -> bool {
    name_start_char(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// The colour a tag gets when it is added: a preset's own, else the next of the cycle.
fn tag_color(d: &Document, name: &str) -> [u8; 3] {
    preset(name).map_or(COLORS[d.xml.tags.len() % COLORS.len()], |p| p.color)
}

/// Adds tag `name` to the document's tags unless it is there.
fn ensure_tag(d: &mut Document, name: &str) {
    if !d.xml.tags.iter().any(|t| t.name == name) {
        let color = tag_color(d, name);
        d.xml.tags.push(XmlTag { name: name.to_string(), color });
    }
}

/// Why a structure element can't take the Artifact tag: tagged PDF marks frames as decoration,
/// not the elements that group them.
const ARTIFACT_ON_ELEMENT: &str = "Artifact applies to frames, not structure elements";

/// Attribute values longer than this (in characters) are refused.
const MAX_ATTR_VALUE: usize = 65_536;

/// Escapes markup characters and drops characters XML 1.0 cannot hold.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// `esc` for an attribute value: tabs and line breaks as character references, which a parser's
/// attribute-value normalization keeps (a literal one would come back as a space).
fn esc_attr(s: &str) -> String {
    esc(s).replace('\t', "&#9;").replace('\n', "&#10;").replace('\r', "&#13;")
}

/// Plain text of a story (markers dropped, forced breaks as newlines).
fn plain(t: &str) -> String {
    designcraft_doc::without_markers(t).map(|c| if c == '\u{2028}' { '\n' } else { c }).collect()
}

/// A paragraph's text with inline-tagged runs as elements.
/// `runs` are the story's runs in order (collected once per story): only those reaching the
/// paragraph are visited, found by binary search.
fn para_xml(st: &designcraft_doc::Story, runs: &[(std::ops::Range<usize>, &designcraft_doc::CharFormat)], r: std::ops::Range<usize>) -> String {
    let mut out = String::new();
    let mut open: Option<String> = None;
    let first = runs.partition_point(|(rr, _)| rr.end <= r.start);
    for (rr, f) in runs.iter().skip(first).take_while(|(rr, _)| rr.start < r.end) {
        let (a, b) = (rr.start.max(r.start), rr.end.min(r.end));
        if a >= b {
            continue;
        }
        let tag = f.over.xml_tag.as_deref().filter(|t| !t.is_empty()).map(|t| safe_name(t, "Span"));
        if tag != open {
            if let Some(t) = open.take() {
                out.push_str(&format!("</{t}>"));
            }
            if let Some(t) = &tag {
                out.push_str(&format!("<{t}>"));
            }
            open = tag;
        }
        out.push_str(&esc(&plain(&st.text[a..b])));
    }
    if let Some(t) = open {
        out.push_str(&format!("</{t}>"));
    }
    out
}

/// The document's tagged content as XML, in structure order: structural elements nest their
/// children, a story is written once however many tagged frames it runs through.
pub fn export_xml(d: &Document) -> String {
    let mut out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<{}>\n", root_name(d));
    for n in d.structure() {
        write_node(d, &n, 1, &mut out);
    }
    out.push_str(&format!("</{}>\n", root_name(d)));
    out
}

/// Attributes for a start tag: `generated` first, then the element's own. Names are checked as
/// tag names are, values escaped; a name already written is skipped, so the markup stays
/// well-formed.
fn attrs_xml(generated: &[(&str, String)], own: &[(String, String)]) -> String {
    let mut seen = HashSet::new();
    let mut out = String::new();
    for (name, value) in
        generated.iter().map(|(n, v)| (n.to_string(), v.as_str())).chain(own.iter().map(|(n, v)| (safe_name(n, "attribute"), v.as_str())))
    {
        if seen.insert(name.clone()) {
            out.push_str(&format!(" {name}=\"{}\"", esc_attr(value)));
        }
    }
    out
}

/// One structure node and what it holds. Derived nodes are written by their story.
fn write_node(d: &Document, n: &StructNode, depth: usize, out: &mut String) {
    if n.derived {
        return;
    }
    let pad = "  ".repeat(depth);
    match n.content {
        XmlContent::Story { story } => {
            let Some(st) = d.story(story) else { return };
            let tag = written_tag(n);
            let attrs = attrs_xml(&[], &n.attrs);
            let mapped = |style: &str| d.xml.style_map.iter().find(|(s, _)| s == style).map(|(_, t)| safe_name(t, "Paragraph"));
            // Paragraph text with inline tags already escaped.
            let paras: Vec<(Option<String>, String)> = {
                let runs: Vec<_> = st.runs().collect();
                st.para_ranges()
                    .into_iter()
                    .enumerate()
                    .map(|(i, r)| (st.paras.get(i).and_then(|pf| mapped(&pf.style)), para_xml(st, &runs, r)))
                    .collect()
            };
            if paras.iter().any(|(m, _)| m.is_some()) {
                out.push_str(&format!("{pad}<{tag}{attrs}>\n"));
                for (m, text) in paras {
                    match m {
                        Some(t) => out.push_str(&format!("{pad}  <{t}>{text}</{t}>\n")),
                        None => out.push_str(&format!("{pad}  {text}\n")),
                    }
                }
                out.push_str(&format!("{pad}</{tag}>\n"));
            } else {
                out.push_str(&format!("{pad}<{tag}{attrs}>{}</{tag}>\n", paras.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n")));
            }
        }
        XmlContent::Item { item } => {
            let Some(it) = d.item(item) else { return };
            let tag = written_tag(n);
            let generated = match &it.content {
                Content::Graphic(g) => {
                    let name = d.assets.get(&g.asset).map(|a| a.link.clone().unwrap_or_else(|| a.name.clone())).unwrap_or_default();
                    vec![("href", format!("file://{name}"))]
                }
                _ => Vec::new(),
            };
            out.push_str(&format!("{pad}<{tag}{}/>\n", attrs_xml(&generated, &n.attrs)));
        }
        XmlContent::None | XmlContent::Unknown => {
            let tag = written_tag(n);
            let attrs = attrs_xml(&[], &n.attrs);
            if n.children.iter().all(|c| c.derived) {
                out.push_str(&format!("{pad}<{tag}{attrs}/>\n"));
                return;
            }
            out.push_str(&format!("{pad}<{tag}{attrs}>\n"));
            for c in &n.children {
                write_node(d, c, depth + 1, out);
            }
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
    }
}

/// The Story and Item nodes of `nodes`, in pre-order: the order `Document::structure_items` gives.
fn leaves(nodes: &[StructNode]) -> Vec<&StructNode> {
    fn visit<'a>(nodes: &'a [StructNode], out: &mut Vec<&'a StructNode>) {
        for n in nodes {
            if matches!(n.content, XmlContent::Story { .. } | XmlContent::Item { .. }) {
                out.push(n);
            }
            visit(&n.children, out);
        }
    }
    let mut out = Vec::new();
    visit(nodes, &mut out);
    out
}

/// A role as the queries report it (`"story"`, `{"heading": 2}`, …).
fn role_json(r: StructRole) -> Value {
    serde_json::to_value(r).unwrap_or(Value::Null)
}

/// The first 40 characters of `t`, markers dropped.
fn snippet(t: &str) -> String {
    plain(t).chars().take(40).collect()
}

/// `xml.structure`'s `tree` rows for `nodes` at `depth`, pre-order. Derived nodes take their
/// snippets from `text`, their story's text, at the next of `ranges`.
fn tree_rows(
    d: &Document,
    nodes: &[StructNode],
    depth: usize,
    text: &str,
    ranges: &mut std::vec::IntoIter<std::ops::Range<usize>>,
    out: &mut Vec<Value>,
) {
    for n in nodes {
        let (kind, snip) = match n.content {
            XmlContent::Story { story } => ("story", d.story(story).map(|st| snippet(&st.text))),
            XmlContent::Item { .. } => ("item", None),
            _ if n.derived => ("text", ranges.next().and_then(|r| text.get(r)).map(snippet)),
            _ => ("element", None),
        };
        out.push(json!({
            "element": n.element,
            "tag": n.tag,
            "role": role_json(n.role),
            "depth": depth,
            "kind": kind,
            "text": snip,
            "frame": n.frame.map(|f| f.0),
            "attrs": n.attrs,
        }));
        match n.content {
            XmlContent::Story { story } => {
                let st = d.story(story).map_or("", |st| st.text.as_str());
                tree_rows(d, &n.children, depth + 1, st, &mut d.derived_ranges(story).into_iter(), out);
            }
            _ => tree_rows(d, &n.children, depth + 1, text, ranges, out),
        }
    }
}

// ---------- the stored tree (after `Document::materialize_structure`) ----------

/// The children of `parent` (0: the root).
fn kids_mut(x: &mut XmlSettings, parent: u64) -> Option<&mut Vec<u64>> {
    if parent == 0 { Some(&mut x.root_children) } else { x.elements.get_mut(&parent).map(|e| &mut e.children) }
}

/// Takes element `id` out of its parent's children → (parent, index it had).
fn detach(x: &mut XmlSettings, id: u64) -> Option<(u64, usize)> {
    let parent = x.elements.get(&id)?.parent;
    let list = kids_mut(x, parent)?;
    let i = list.iter().position(|c| *c == id)?;
    list.remove(i);
    Some((parent, i))
}

/// Puts element `id` into `parent`'s children at `index` (clamped).
fn attach(x: &mut XmlSettings, id: u64, parent: u64, index: usize) {
    if let Some(list) = kids_mut(x, parent) {
        let i = index.min(list.len());
        list.insert(i, id);
    }
    if let Some(e) = x.elements.get_mut(&id) {
        e.parent = parent;
    }
}

/// The root, or an element that holds others (not a story or a frame).
fn is_container(x: &XmlSettings, id: u64) -> bool {
    id == 0 || x.elements.get(&id).is_some_and(|e| e.content == XmlContent::None)
}

/// Whether element `a` is `b` or one of `b`'s ancestors.
fn holds(x: &XmlSettings, a: u64, b: u64) -> bool {
    let mut cur = b;
    for _ in 0..=x.elements.len() {
        if cur == a {
            return true;
        }
        match x.elements.get(&cur) {
            Some(e) if cur != 0 => cur = e.parent,
            _ => return false,
        }
    }
    false
}

/// The depth `Document::structure` gives element `id`: 0 for a root child (and for the root).
fn depth_of(x: &XmlSettings, id: u64) -> usize {
    let mut depth = 0;
    let mut cur = x.elements.get(&id).map_or(0, |e| e.parent);
    while cur != 0 && depth <= x.elements.len() {
        depth += 1;
        cur = x.elements.get(&cur).map_or(0, |e| e.parent);
    }
    depth
}

/// How many levels lie below element `id` (0: it holds none). The tree is materialized, so it
/// is no deeper than the resolver keeps.
fn height_of(x: &XmlSettings, id: u64) -> usize {
    x.elements.get(&id).and_then(|e| e.children.iter().map(|c| height_of(x, *c) + 1).max()).unwrap_or(0)
}

/// Refuses an edit after which an element would sit at `depth`, deeper than the resolver keeps.
fn check_depth(depth: usize, cmd: &str) -> crate::Result<()> {
    if depth > designcraft_doc::MAX_STRUCTURE_DEPTH {
        return Err(bad(cmd, format!("the structure would nest deeper than {} levels", designcraft_doc::MAX_STRUCTURE_DEPTH)));
    }
    Ok(())
}

/// Removes element `id`; the children of a structural element take its place.
fn remove_element(x: &mut XmlSettings, id: u64) {
    let place = detach(x, id);
    let Some(el) = x.elements.remove(&id) else { return };
    let (parent, at) = place.unwrap_or((0, x.root_children.len()));
    for (k, c) in el.children.into_iter().enumerate() {
        attach(x, c, parent, at + k);
    }
}

/// An id above every stored one.
fn next_id(x: &XmlSettings) -> u64 {
    x.next_element_id()
}

/// Stored element ids in pre-order.
fn preorder(x: &XmlSettings) -> Vec<u64> {
    let mut out = Vec::new();
    let mut stack: Vec<u64> = x.root_children.iter().rev().copied().collect();
    let mut seen = HashSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        out.push(id);
        if let Some(e) = x.elements.get(&id) {
            stack.extend(e.children.iter().rev());
        }
    }
    out
}

/// The element a node reference names: `{"element": id}`, or `{"item": id}` for the node whose
/// frame is that item or, for a text frame, whose story it shows. The structure must be
/// materialized.
fn resolve_ref(d: &Document, r: &Value, cmd: &str) -> crate::Result<u64> {
    let missing = || bad(cmd, format!("no structure element {r}"));
    if let Some(e) = r.get("element").and_then(Value::as_u64) {
        return if e != 0 && d.xml.elements.contains_key(&e) { Ok(e) } else { Err(missing()) };
    }
    let item = r.get("item").and_then(Value::as_u64).map(ItemId).ok_or_else(missing)?;
    let story = d.item(item).and_then(Item::text_frame).map(|t| t.story);
    d.xml
        .elements
        .iter()
        .find(|(_, e)| match e.content {
            XmlContent::Story { story: s } => story == Some(s),
            XmlContent::Item { item: i } => i == item,
            _ => false,
        })
        .map(|(id, _)| *id)
        .ok_or_else(missing)
}

/// The node reference in param `key`.
fn node_param(d: &Document, p: &Value, key: &str, cmd: &str) -> crate::Result<u64> {
    let r = p.get(key).ok_or_else(|| bad(cmd, format!("`{key}` required: {{element}} or {{item}}")))?;
    resolve_ref(d, r, cmd)
}

/// An optional element id param (absent or null: `None`).
fn element_param(p: &Value, key: &str, cmd: &str) -> crate::Result<Option<u64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a structure element id"))),
    }
}

/// Checks that `parent` can hold elements.
fn check_parent(d: &Document, parent: u64, cmd: &str) -> crate::Result<()> {
    if parent != 0 && !d.xml.elements.contains_key(&parent) {
        return Err(bad(cmd, format!("no structure element {{\"element\":{parent}}}")));
    }
    if !is_container(&d.xml, parent) {
        return Err(bad(cmd, format!("structure element {parent} holds a story or a frame, not other elements")));
    }
    Ok(())
}

/// Clears the tag of the frames `content` stands for: a story's frames, or the item.
fn untag_content(d: &mut Document, content: XmlContent) {
    let frames: Vec<ItemId> = match content {
        XmlContent::Story { story } => d.story(story).map(|st| st.frames.clone()).unwrap_or_default(),
        XmlContent::Item { item } => vec![item],
        _ => Vec::new(),
    };
    for f in frames {
        if let Some(it) = d.item_mut(f) {
            it.xml_tag.clear();
        }
    }
}

/// What Add Untagged Items tags.
enum Untagged {
    Story(StoryId, Vec<ItemId>),
    Figure(ItemId),
}

/// The top-level items Add Untagged Items tags, in layout order.
fn untagged(d: &Document) -> Vec<Untagged> {
    let tagged: HashSet<ItemId> = d.tagged_items().into_iter().collect();
    let mut keyed: Vec<((usize, i64, i64), &Item)> = Vec::new();
    for (si, sp) in d.spreads.iter().enumerate() {
        let first = d.first_page_of_spread(si);
        for top in &sp.items {
            let b = top.bounds();
            let c = b.center();
            // Pasteboard-only items are left alone.
            if !sp.pages.iter().any(|pg| pg.bounds().contains(c)) {
                continue;
            }
            let page = first + sp.page_at_x(c.x).unwrap_or(0);
            keyed.push(((page, (b.y0 * 10.0) as i64, (b.x0 * 10.0) as i64), &**top));
        }
    }
    keyed.sort_by_key(|(k, _)| *k);
    let mut stories: HashSet<StoryId> = HashSet::new();
    let mut out = Vec::new();
    for (_, it) in keyed {
        let layer_off = d.layer(it.layer).is_some_and(|l| !l.visible || !l.printable);
        if it.hidden || it.nonprinting || layer_off || it.export_options.artifact || !it.xml_tag.is_empty() {
            continue;
        }
        if let Some(tf) = it.text_frame() {
            let Some(st) = d.story(tf.story) else { continue };
            if st.frames.iter().any(|f| tagged.contains(f)) || !stories.insert(tf.story) {
                continue;
            }
            out.push(Untagged::Story(tf.story, st.frames.clone()));
        } else if matches!(it.content, Content::Graphic(_)) || it.is_group() || it.has_nested_items() || !it.alt_text.is_empty() {
            out.push(Untagged::Figure(it.id));
        }
    }
    out
}

/// One element under the root: its name and either text or (child name, text) paragraphs.
struct Element {
    name: String,
    text: String,
    children: Vec<(String, String)>,
}

fn parse(xml: &str) -> std::result::Result<Vec<Element>, String> {
    fn descendant_text(element: &craft_xml::El, into: &mut String) {
        for node in &element.children {
            match node {
                craft_xml::Node::Text(text) | craft_xml::Node::CData(text) => into.push_str(text),
                craft_xml::Node::El(child) => descendant_text(child, into),
                craft_xml::Node::Pi { .. } | craft_xml::Node::Comment(_) => {}
            }
        }
    }

    let mut options = craft_xml::Options::local();
    options.strict = true;
    let root = options.parse(xml.as_bytes()).map_err(|e| e.to_string())?;
    root.elements()
        .map(|element| {
            let mut children = Vec::new();
            for child in element.elements() {
                let mut text = String::new();
                descendant_text(child, &mut text);
                children.push((child.name.clone(), text));
            }
            let mut text = String::new();
            for node in &element.children {
                match node {
                    craft_xml::Node::Text(value) | craft_xml::Node::CData(value) => text.push_str(value),
                    craft_xml::Node::Pi { .. } | craft_xml::Node::Comment(_) => {}
                    craft_xml::Node::El(_) => {}
                }
            }
            Ok(Element { name: element.name.clone(), text, children })
        })
        .collect()
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "xml.tags",
            "Tags",
            [],
            None,
            "{} → {root, tags: [{name, color}], presets: [{name, color, role, used}], styleMap: [[style, tag]], dtd: bool} — `used`: the preset is one of the document's tags",
            has_doc,
            |s, _| {
                let d = &s.doc()?.doc;
                let presets: Vec<Value> = PRESET_TAGS
                    .iter()
                    .map(|p| {
                        let stored = d.xml.tags.iter().find(|t| t.name == p.name);
                        json!({"name": p.name, "color": stored.map_or(p.color, |t| t.color), "role": role_json(struct_role(p.name)), "used": stored.is_some()})
                    })
                    .collect();
                Ok(json!({"root": root_name(d), "tags": d.xml.tags, "presets": presets, "styleMap": d.xml.style_map, "dtd": !d.xml.dtd.is_empty()}))
            }
        ),
        cmd!("xml.newTag", "New Tag", ["Window", "Utilities", "Tags"], None, "{name, color?: [r, g, b]}", has_doc, |s, p| {
            let name = str_param(p, "name").unwrap_or("").trim().to_string();
            if !valid_name(&name) {
                return Err(bad("xml.newTag", format!("`{name}` isn't a valid XML name")));
            }
            s.edit(|d, _| {
                ensure_tag(d, &name);
                Ok(json!({"name": name}))
            })
        }),
        cmd!(
            "xml.deleteTag",
            "Delete Tag",
            [],
            None,
            "{name} — tagged objects are untagged; structure elements with the tag go, the children of one that holds others taking its place",
            has_doc,
            |s, p| {
                let name = str_param(p, "name").unwrap_or("").to_string();
                s.edit(|d, _| {
                    let ids: Vec<ItemId> = d.tagged_items().into_iter().filter(|i| d.item(*i).is_some_and(|it| it.xml_tag == name)).collect();
                    if !d.xml.elements.is_empty() {
                        d.materialize_structure();
                        let hit: Vec<u64> = d.xml.elements.iter().filter(|(_, e)| e.tag == name).map(|(id, _)| *id).collect();
                        for id in hit {
                            remove_element(&mut d.xml, id);
                        }
                    }
                    d.xml.tags.retain(|t| t.name != name);
                    d.xml.style_map.retain(|(_, t)| *t != name);
                    for id in &ids {
                        if let Some(it) = d.item_mut(*id) {
                            it.xml_tag.clear();
                        }
                    }
                    ok()
                })
            }
        ),
        cmd!("xml.tagText", "Tag Text", [], None, "{tag | null (untag)} — the selected text becomes an inline element", super::has_doc, |s, p| {
            let tag = str_param(p, "tag").map(str::to_string);
            if let Some(t) = &tag
                && !valid_name(t)
            {
                return Err(bad("xml.tagText", format!("`{t}` isn't a valid XML name")));
            }
            if s.doc()?.selection.text.is_none_or(|t| t.range().is_empty()) {
                return Err(bad("xml.tagText", "select some text"));
            }
            if let Some(t) = &tag {
                s.edit(|d, _| {
                    ensure_tag(d, t);
                    ok()
                })?;
            }
            s.execute("type.char", &json!({"xmlTag": tag.unwrap_or_default()}))
        }),
        cmd!(
            "xml.tag",
            "Tag Frame",
            [],
            None,
            "{tag (made if new; null untags), ids? (default: the selection), element?: structure element id (retag an element that holds others)} — a text frame's tag goes to every frame of its story",
            has_doc,
            tag_frames
        ),
        cmd!(
            "xml.mapStyle",
            "Map Styles to Tags",
            [],
            None,
            "{style: paragraph style, tag | null} — that style's paragraphs export as `<tag>` elements and import back with it",
            has_doc,
            |s, p| {
                let style = str_param(p, "style").unwrap_or("").to_string();
                let tag = str_param(p, "tag").map(str::to_string);
                if let Some(t) = &tag
                    && !valid_name(t)
                {
                    return Err(bad("xml.mapStyle", format!("`{t}` isn't a valid XML name")));
                }
                if s.doc()?.doc.styles.para(&style).is_none() {
                    return Err(bad("xml.mapStyle", format!("no paragraph style `{style}`")));
                }
                s.edit(|d, _| {
                    d.xml.style_map.retain(|(st, _)| *st != style);
                    if let Some(t) = tag {
                        ensure_tag(d, &t);
                        d.xml.style_map.push((style.clone(), t));
                    }
                    ok()
                })
            }
        ),
        cmd!(
            query "xml.structure",
            "Structure",
            [],
            None,
            "{} → {root, elements: [{tag, id, kind, text?}] (tagged frames in structure order, a story once), tree: [{element, tag, role, depth, kind: story|item|element|text, text, frame, attrs: [[name, value]]}] (pre-order)}",
            has_doc,
            |s, _| {
                let d = &s.doc()?.doc;
                let nodes = d.structure();
                let elements: Vec<Value> = leaves(&nodes)
                    .into_iter()
                    .filter_map(|n| d.item(n.frame?).map(|it| (n, it)))
                    .map(|(n, it)| {
                        let (kind, text) = match (&it.content, n.content) {
                            (_, XmlContent::Story { story }) => ("text", d.story(story).map(|st| plain(&st.text))),
                            (Content::Graphic(_), _) => ("graphic", None),
                            _ => ("object", None),
                        };
                        json!({"tag": n.tag, "id": it.id.0, "kind": kind, "text": text})
                    })
                    .collect();
                let mut tree = Vec::new();
                tree_rows(d, &nodes, 0, "", &mut Vec::new().into_iter(), &mut tree);
                Ok(json!({"root": root_name(d), "elements": elements, "tree": tree}))
            }
        ),
        cmd!(noundo "file.exportXml", "Export XML…", ["File"], None, "{path?} — the tagged content in reading order → {path, bytes} (no path: {text})", has_doc, |s, p| {
            let text = export_xml(&s.doc()?.doc);
            match str_param(p, "path") {
                Some(path) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::io::write_file(path, text.as_bytes()).map_err(crate::EngineError::Other)?;
                    Ok(json!({"path": path, "bytes": text.len()}))
                }
                None => Ok(json!({"text": text, "bytes": text.len()})),
            }
        }),
        cmd!(
            "xml.loadDtd",
            "Load DTD…",
            ["Window", "Utilities", "Tags"],
            None,
            "{path | text} — keep the DTD for validation and add a tag for each declared element; the root takes the first element's name unless already named → {elements}",
            has_doc,
            |s, p| {
                let text = text_or_path(p, "xml.loadDtd")?;
                let dtd = crate::dtd::parse(&text).map_err(|e| bad("xml.loadDtd", e))?;
                let names: Vec<String> = dtd.element_names().map(str::to_string).collect();
                s.edit(|d, _| {
                    // The tags there are, then those added: one set, not a search per element.
                    let mut known: std::collections::HashSet<String> = d.xml.tags.iter().map(|t| t.name.clone()).collect();
                    for n in &names {
                        if valid_name(n) && known.insert(n.clone()) {
                            let color = tag_color(d, n);
                            d.xml.tags.push(XmlTag { name: n.clone(), color });
                        }
                    }
                    if d.xml.root.is_empty()
                        && let Some(first) = names.first()
                    {
                        d.xml.root = first.clone();
                    }
                    d.xml.dtd = text.clone();
                    Ok(json!({"elements": names.len()}))
                })
            }
        ),
        cmd!(
            "xml.deleteDtd",
            "Delete DTD",
            [],
            None,
            "{}",
            |s: &Session| { if s.doc().is_ok_and(|d| !d.doc.xml.dtd.is_empty()) { Ok(()) } else { Err("no DTD loaded".into()) } },
            |s, _| s.edit(|d, _| {
                d.xml.dtd.clear();
                ok()
            })
        ),
        cmd!(
            query "xml.validate",
            "Validate from Root Element",
            [],
            None,
            "{} — check the structure (as exported) against the loaded DTD → {valid, problems: [{path, message}]}",
            |s: &Session| {
                if s.doc().is_ok_and(|d| !d.doc.xml.dtd.is_empty()) { Ok(()) } else { Err("load a DTD first".into()) }
            },
            |s, _| {
                let d = &s.doc()?.doc;
                let dtd = crate::dtd::parse(&d.xml.dtd).map_err(|e| bad("xml.validate", e))?;
                let problems = crate::dtd::validate(&dtd, &export_xml(d));
                Ok(json!({"valid": problems.is_empty(), "problems": problems}))
            }
        ),
        cmd!(
            "file.importXml",
            "Import XML…",
            ["File"],
            None,
            "{path | text} — each element's content goes into the next text frame with that tag (child elements of mapped tags become paragraphs in their style) → {placed, unmatched}",
            has_doc,
            import_xml
        ),
        cmd!(
            "xml.newElement",
            "New Element",
            ["Window", "Utilities", "Tags"],
            None,
            "{tag?: string (default Article), parent?: structure element id (default: the root), index?: position among the parent's children (default: the end), wrap?: [{element} | {item}] (these move into it, and it takes the place of the first)} → {element}",
            has_doc,
            new_element
        ),
        cmd!(
            "xml.moveElement",
            "Move Element",
            [],
            None,
            "{node: {element} | {item}, parent?: structure element id | null (the root), index: position among the parent's children once the node is out}",
            has_doc,
            move_element
        ),
        cmd!(
            "xml.deleteElement",
            "Delete Element",
            [],
            None,
            "{node: {element} | {item}} — an element that holds others goes and its children take its place; a story or frame is untagged",
            has_doc,
            delete_element
        ),
        cmd!(
            "xml.setAttribute",
            "Set Attribute",
            [],
            None,
            "{node: {element} | {item}, name, value: string | null (removes it)}",
            has_doc,
            set_attribute
        ),
        cmd!(
            "xml.addUntagged",
            "Add Untagged Items",
            ["Window", "Utilities", "Tags"],
            None,
            "{} — tags untagged text frames Story (a story once) and graphics, groups and objects with alt text Figure, in layout order, after the existing structure → {stories, figures}",
            has_doc,
            add_untagged
        ),
    ]
}

fn tag_frames(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "xml.tag";
    let tag = str_param(p, "tag").map(str::to_string);
    if let Some(t) = &tag
        && !valid_name(t)
    {
        return Err(bad(ID, format!("`{t}` isn't a valid XML name")));
    }
    if let Some(el) = element_param(p, "element", ID)? {
        let Some(tag) = tag else { return Err(bad(ID, "structure elements need a tag")) };
        if struct_role(&tag) == StructRole::Artifact {
            return Err(bad(ID, ARTIFACT_ON_ELEMENT));
        }
        return s.edit(|d, _| {
            d.materialize_structure();
            match d.xml.elements.get_mut(&el) {
                Some(e) if e.content == XmlContent::None => e.tag = tag.clone(),
                Some(_) => return Err(bad(ID, format!("structure element {el} stands for a story or a frame: tag the frame"))),
                None => return Err(bad(ID, format!("no structure element {{\"element\":{el}}}"))),
            }
            ensure_tag(d, &tag);
            ok()
        });
    }
    let ids = ids_param(p, "ids").unwrap_or_else(|| s.active().map(|d| d.selection.items.clone()).unwrap_or_default());
    if ids.is_empty() {
        return Err(bad(ID, "select objects to tag"));
    }
    s.edit(|d, _| {
        if let Some(t) = &tag {
            ensure_tag(d, t);
        }
        // Only a document that stores its structure keeps elements up to date; otherwise the
        // structure follows the tags.
        let stored = !d.xml.elements.is_empty();
        if stored {
            d.materialize_structure();
        }
        let mut frames: Vec<ItemId> = Vec::new();
        let mut stories: Vec<StoryId> = Vec::new();
        for id in &ids {
            match d.item(*id).and_then(Item::text_frame).map(|t| t.story) {
                Some(sid) => {
                    frames.extend(d.story(sid).map_or_else(|| vec![*id], |st| st.frames.clone()));
                    stories.push(sid);
                }
                None => frames.push(*id),
            }
        }
        for f in &frames {
            if let Some(it) = d.item_mut(*f) {
                it.xml_tag = tag.clone().unwrap_or_default();
            }
        }
        if stored {
            if tag.is_none() {
                let gone: Vec<u64> = d
                    .xml
                    .elements
                    .iter()
                    .filter(|(_, e)| match e.content {
                        XmlContent::Story { story } => stories.contains(&story),
                        XmlContent::Item { item } => ids.contains(&item),
                        _ => false,
                    })
                    .map(|(id, _)| *id)
                    .collect();
                for id in gone {
                    remove_element(&mut d.xml, id);
                }
            }
            // New elements at the end of the root, retagged ones with their tag.
            d.materialize_structure();
        }
        ok()
    })
}

fn new_element(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "xml.newElement";
    let tag = str_param(p, "tag").unwrap_or("Article").trim().to_string();
    if !valid_name(&tag) {
        return Err(bad(ID, format!("`{tag}` isn't a valid XML name")));
    }
    if struct_role(&tag) == StructRole::Artifact {
        return Err(bad(ID, ARTIFACT_ON_ELEMENT));
    }
    let parent = element_param(p, "parent", ID)?;
    let index = p.get("index").and_then(Value::as_u64).map_or(usize::MAX, |i| usize::try_from(i).unwrap_or(usize::MAX));
    let wrap: Vec<Value> = match p.get("wrap") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(bad(ID, "`wrap` must be a list of {element} or {item}")),
    };
    s.edit(|d, _| {
        d.materialize_structure();
        if let Some(pid) = parent {
            check_parent(d, pid, ID)?;
        }
        let mut wrapped = Vec::new();
        for r in &wrap {
            wrapped.push(resolve_ref(d, r, ID)?);
        }
        // In pre-order, each once; one inside another wrapped node moves with it.
        let order: HashMap<u64, usize> = preorder(&d.xml).into_iter().enumerate().map(|(i, id)| (id, i)).collect();
        wrapped.sort_by_key(|w| order.get(w).copied().unwrap_or(usize::MAX));
        wrapped.dedup();
        let outer: Vec<u64> = wrapped.iter().copied().filter(|w| !wrapped.iter().any(|a| a != w && holds(&d.xml, *a, *w))).collect();
        if let Some(pid) = parent
            && outer.iter().any(|w| holds(&d.xml, *w, pid))
        {
            return Err(bad(ID, "a wrapped element can't hold the new element"));
        }
        // Where the new element sits: in the first wrapped node's place, or under `parent`.
        let depth = match (parent, outer.first()) {
            (None, Some(&first)) => depth_of(&d.xml, first),
            (Some(pid), _) if pid != 0 => depth_of(&d.xml, pid) + 1,
            _ => 0,
        };
        check_depth(depth, ID)?;
        for w in &outer {
            check_depth(depth + 1 + height_of(&d.xml, *w), ID)?;
        }
        let id = next_id(&d.xml);
        d.xml.elements.insert(id, XmlElement { tag: tag.clone(), ..Default::default() });
        match (parent, outer.first()) {
            (None, Some(&first)) => {
                let (pp, at) = detach(&mut d.xml, first).unwrap_or((0, usize::MAX));
                attach(&mut d.xml, id, pp, at);
            }
            _ => {
                for w in &outer {
                    detach(&mut d.xml, *w);
                }
                attach(&mut d.xml, id, parent.unwrap_or(0), index);
            }
        }
        for w in &outer {
            detach(&mut d.xml, *w);
            attach(&mut d.xml, *w, id, usize::MAX);
        }
        ensure_tag(d, &tag);
        Ok(json!({"element": id}))
    })
}

fn move_element(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "xml.moveElement";
    let parent = element_param(p, "parent", ID)?.unwrap_or(0);
    let index = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad(ID, "`index` required"))?;
    let index = usize::try_from(index).unwrap_or(usize::MAX);
    s.edit(|d, _| {
        d.materialize_structure();
        let node = node_param(d, p, "node", ID)?;
        check_parent(d, parent, ID)?;
        if holds(&d.xml, node, parent) {
            return Err(bad(ID, "a structure element can't move into itself"));
        }
        let depth = if parent == 0 { 0 } else { depth_of(&d.xml, parent) + 1 };
        check_depth(depth + height_of(&d.xml, node), ID)?;
        detach(&mut d.xml, node);
        attach(&mut d.xml, node, parent, index);
        Ok(json!({"element": node}))
    })
}

fn delete_element(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "xml.deleteElement";
    s.edit(|d, _| {
        d.materialize_structure();
        let node = node_param(d, p, "node", ID)?;
        if let Some(content) = d.xml.elements.get(&node).map(|e| e.content) {
            untag_content(d, content);
        }
        remove_element(&mut d.xml, node);
        ok()
    })
}

fn set_attribute(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "xml.setAttribute";
    let name = str_param(p, "name").unwrap_or("").to_string();
    if !valid_name(&name) {
        return Err(bad(ID, format!("`{name}` isn't a valid XML name")));
    }
    let value = match p.get("value") {
        Some(Value::Null) => None,
        Some(Value::String(v)) => Some(v.clone()),
        _ => return Err(bad(ID, "`value` must be a string, or null to remove the attribute")),
    };
    if value.as_ref().is_some_and(|v| v.chars().count() > MAX_ATTR_VALUE) {
        return Err(bad(ID, "attribute value is too long"));
    }
    s.edit(|d, _| {
        d.materialize_structure();
        let node = node_param(d, p, "node", ID)?;
        let Some(el) = d.xml.elements.get_mut(&node) else { return Err(bad(ID, format!("no structure element {{\"element\":{node}}}"))) };
        match value {
            Some(v) => match el.attrs.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = v,
                None => el.attrs.push((name.clone(), v)),
            },
            None => el.attrs.retain(|(n, _)| *n != name),
        }
        ok()
    })
}

fn add_untagged(s: &mut Session, _: &Value) -> Result<Value> {
    let plan = untagged(&s.doc()?.doc);
    if plan.is_empty() {
        return Ok(json!({"stories": 0, "figures": 0, "status": "No untagged items"}));
    }
    s.edit(|d, _| {
        d.materialize_structure();
        let (mut stories, mut figures) = (0, 0);
        for u in &plan {
            let (tag, frames, content) = match u {
                Untagged::Story(sid, frames) => {
                    stories += 1;
                    ("Story", frames.clone(), XmlContent::Story { story: *sid })
                }
                Untagged::Figure(item) => {
                    figures += 1;
                    ("Figure", vec![*item], XmlContent::Item { item: *item })
                }
            };
            for f in frames {
                if let Some(it) = d.item_mut(f) {
                    it.xml_tag = tag.to_string();
                }
            }
            let id = next_id(&d.xml);
            d.xml.elements.insert(id, XmlElement { tag: tag.to_string(), content, ..Default::default() });
            d.xml.root_children.push(id);
        }
        if stories > 0 {
            ensure_tag(d, "Story");
        }
        if figures > 0 {
            ensure_tag(d, "Figure");
        }
        Ok(json!({"stories": stories, "figures": figures}))
    })
}

/// The `text` parameter, or the file at `path`.
fn text_or_path(p: &Value, id: &str) -> Result<String> {
    Ok(match (str_param(p, "text"), str_param(p, "path")) {
        (Some(t), _) => t.to_string(),
        (None, Some(path)) => {
            #[cfg(not(target_arch = "wasm32"))]
            let t = crate::io::read_to_string(path).map_err(crate::EngineError::Other)?;
            #[cfg(target_arch = "wasm32")]
            let t = {
                let _ = path;
                String::new()
            };
            t
        }
        _ => return Err(bad(id, "`path` or `text` required")),
    })
}

fn import_xml(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "file.importXml";
    let text = text_or_path(p, ID)?;
    let elements = parse(&text).map_err(|e| bad(ID, format!("not well-formed XML: {e}")))?;
    let d = &s.doc()?.doc;
    // Each element under the root takes the next free slot with its name, in structure order:
    // a story at any depth, or an element at the root. An element at the root takes the stories
    // inside it with it (`parse` reads only the root's children), so a later element never fills
    // them. It is matched only by an element holding one of its direct children's tags, or by
    // an empty element when it has no children, so flat text still fills a story inside a
    // same-named wrapper. (While the wrapper is untaken, an element whose paragraphs or inline
    // runs carry those tags reads as it.) Tags are compared as the export writes them.
    struct Slot {
        tag: String,
        story: Option<StoryId>,
        root: usize,
        used: bool,
        inner: Vec<String>,
    }
    let structure = d.structure();
    let mut slots = Vec::new();
    for (root, n) in structure.iter().enumerate() {
        if matches!(n.content, XmlContent::None | XmlContent::Unknown) {
            let inner = n.children.iter().filter(|c| !c.derived).map(written_tag).collect();
            slots.push(Slot { tag: written_tag(n), story: None, root, used: false, inner });
        }
        for leaf in leaves(std::slice::from_ref(n)) {
            if let XmlContent::Story { story } = leaf.content {
                slots.push(Slot { tag: written_tag(leaf), story: Some(story), root, used: false, inner: Vec::new() });
            }
        }
    }
    let reverse: Vec<(String, String)> = d.xml.style_map.iter().map(|(st, t)| (t.clone(), st.clone())).collect();
    let mut fills: Vec<(StoryId, Vec<(Option<String>, String)>)> = Vec::new();
    let mut unmatched = 0;
    for el in elements {
        let takes = |s: &Slot| match s.story {
            Some(_) => true,
            None if s.inner.is_empty() => el.children.is_empty() && el.text.trim().is_empty(),
            None => el.children.iter().any(|(t, _)| s.inner.contains(t)),
        };
        let Some(i) = slots.iter().position(|s| s.tag == el.name && !s.used && takes(s)) else {
            unmatched += 1;
            continue;
        };
        slots[i].used = true;
        let Some(story) = slots[i].story else {
            let root = slots[i].root;
            slots.iter_mut().filter(|s| s.root == root).for_each(|s| s.used = true);
            unmatched += 1;
            continue;
        };
        let paras: Vec<(Option<String>, String)> = if el.children.is_empty() {
            el.text.trim().split('\n').map(|l| (None, l.trim().to_string())).collect()
        } else {
            el.children
                .into_iter()
                .flat_map(|(t, txt)| {
                    let style = reverse.iter().find(|(tag, _)| *tag == t).map(|(_, st)| st.clone());
                    txt.trim().split('\n').map(|l| (style.clone(), l.trim().to_string())).collect::<Vec<_>>()
                })
                .collect()
        };
        fills.push((story, paras));
    }
    let placed = fills.len();
    s.edit(|d, _| {
        for (sid, paras) in fills {
            if let Some(st) = d.story_mut(sid) {
                fill_story(st, &paras);
            }
        }
        Ok(json!({"placed": placed, "unmatched": unmatched}))
    })
}

/// Byte lengths of the longest common start of `a` and `b`, and of the longest common end of
/// what is left, on character boundaries.
fn common_ends(a: &str, b: &str) -> (usize, usize) {
    let pre: usize = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum();
    let suf: usize = a[pre..].chars().rev().zip(b[pre..].chars().rev()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum();
    (pre, suf)
}

/// `s` as tokens (byte ranges): runs of letters and digits, every other character on its own.
fn tokens(s: &str) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    // Whether the last token is a run of letters and digits: no scan over the growing token.
    let mut prev_alnum = false;
    for (i, c) in s.char_indices() {
        let end = i + c.len_utf8();
        let alnum = c.is_alphanumeric();
        match out.last_mut() {
            Some(last) if alnum && prev_alnum => last.end = end,
            _ => out.push(i..end),
        }
        prev_alnum = alnum;
    }
    out
}

/// Most token pairs [`hunks`] compares; longer paragraphs are one hunk between their common ends.
const MAX_DIFF_CELLS: usize = 250_000;

/// What turns `old` into `new`: (byte range of `old`, its replacement), in order, apart from each
/// other, so text the two share between changes stays as it is (with its format).
/// Above [`MAX_DIFF_CELLS`] everything between the common ends is one replacement, so text shared
/// between two changes of such a paragraph takes the format of the first character replaced.
fn hunks<'a>(old: &str, new: &'a str) -> Vec<(std::ops::Range<usize>, &'a str)> {
    let (mut pre, mut suf) = common_ends(old, new);
    // Whole words: the common ends stop where a word does.
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    while pre > 0 && alnum(old[..pre].chars().next_back()) && (alnum(old[pre..].chars().next()) || alnum(new[pre..].chars().next())) {
        pre -= old[..pre].chars().next_back().map_or(1, char::len_utf8);
    }
    while suf > 0
        && alnum(old[old.len() - suf..].chars().next())
        && (alnum(old[..old.len() - suf].chars().next_back()) || alnum(new[..new.len() - suf].chars().next_back()))
    {
        suf -= old[old.len() - suf..].chars().next().map_or(1, char::len_utf8);
    }
    let (o, n) = (&old[pre..old.len() - suf], &new[pre..new.len() - suf]);
    if o == n {
        return Vec::new();
    }
    let (ot, nt) = (tokens(o), tokens(n));
    if ot.len().saturating_mul(nt.len()) > MAX_DIFF_CELLS {
        return vec![(pre..old.len() - suf, n)];
    }
    // Longest common token subsequence, from the end: `l[i][j]` for `ot[i..]` and `nt[j..]`.
    let w = nt.len() + 1;
    let mut l = vec![0u32; (ot.len() + 1) * w];
    for i in (0..ot.len()).rev() {
        for j in (0..nt.len()).rev() {
            l[i * w + j] = if o[ot[i].clone()] == n[nt[j].clone()] { l[(i + 1) * w + j + 1] + 1 } else { l[(i + 1) * w + j].max(l[i * w + j + 1]) };
        }
    }
    let (mut out, mut i, mut j) = (Vec::new(), 0, 0);
    // The start (old, new byte offsets) of the hunk being gathered.
    let mut open: Option<(usize, usize)> = None;
    let at = |t: &[std::ops::Range<usize>], k: usize, len: usize| t.get(k).map_or(len, |r| r.start);
    while i < ot.len() || j < nt.len() {
        if i < ot.len() && j < nt.len() && o[ot[i].clone()] == n[nt[j].clone()] {
            if let Some((os, ns)) = open.take() {
                out.push((pre + os..pre + at(&ot, i, o.len()), &n[ns..at(&nt, j, n.len())]));
            }
            i += 1;
            j += 1;
            continue;
        }
        open.get_or_insert((at(&ot, i, o.len()), at(&nt, j, n.len())));
        if j < nt.len() && (i == ot.len() || l[i * w + j + 1] >= l[(i + 1) * w + j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
    if let Some((os, ns)) = open {
        out.push((pre + os..pre + o.len(), &n[ns..]));
    }
    out
}

/// Puts the paragraphs into the story in place, so the template's formatting stays: paragraph
/// `i` replaces old paragraph `i` (only the parts that differ, each taking the format of the
/// first character it replaces), extra paragraphs copy the last one's formats, surplus old
/// paragraphs are removed. A trailing empty paragraph (the story ending in a return) stays, and an
/// empty last paragraph in the XML is that one.
fn fill_story(st: &mut Story, paras: &[(Option<String>, String)]) {
    let ranges = st.para_ranges();
    let keep_last = ranges.len() > 1 && ranges.last().is_some_and(|r| r.is_empty());
    let old_n = ranges.len() - usize::from(keep_last);
    let texts = match paras.split_last() {
        Some((last, rest)) if keep_last && paras.len() > old_n && last.1.is_empty() => rest,
        _ => paras,
    };
    // Edits inside paragraph `i` move only what follows it: from the last paragraph back, the
    // ranges read once stay right.
    for (i, (_, new)) in texts.iter().enumerate().take(old_n).rev() {
        let r = ranges[i].clone();
        let old = st.text[r.clone()].to_string();
        for (h, repl) in hunks(&old, new).into_iter().rev() {
            let (a, b) = (r.start + h.start, r.start + h.end);
            if a < b {
                st.replace(a..b, repl);
            } else if !repl.is_empty() {
                let fmt = if h.start > 0 { st.char_format_at(a).clone() } else { st.format_after(a).clone() };
                st.insert_with(a, repl, fmt);
            }
        }
    }
    if texts.len() > old_n {
        if let Some(prev) = st.para_ranges().get(old_n.wrapping_sub(1)).cloned() {
            let extra: String = texts[old_n..].iter().map(|(_, t)| format!("\n{t}")).collect();
            st.insert(prev.end, &extra);
        }
    } else if old_n > texts.len() {
        let ranges = st.para_ranges();
        if let (Some(keep), Some(last)) = (texts.len().checked_sub(1).and_then(|k| ranges.get(k)), ranges.get(old_n - 1)) {
            st.delete(keep.end..last.end);
        }
    }
    for (i, (style, _)) in paras.iter().enumerate() {
        if let (Some(sty), Some(pf)) = (style, st.paras.get_mut(i))
            && pf.style != *sty
        {
            pf.style = sty.clone();
            st.rev = st.rev.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn dtd_loads_tags_and_validates_the_structure() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert!(s.execute("xml.validate", &json!({})).is_err(), "no DTD yet");
        let dtd = "<!ELEMENT article (headline, story+)><!ELEMENT headline (#PCDATA)><!ELEMENT story (#PCDATA | term)*><!ELEMENT term (#PCDATA)>";
        let r = s.execute("xml.loadDtd", &json!({"text": dtd})).unwrap();
        assert_eq!(r["elements"], 4);
        let tags = s.execute("xml.tags", &json!({})).unwrap();
        assert_eq!(tags["root"], "article");
        assert_eq!(tags["tags"].as_array().unwrap().len(), 4);
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 150], "content": "text", "text": "Body", "caret": false})).unwrap();
        s.execute("xml.tag", &json!({"tag": "story", "ids": [a["id"]]})).unwrap();
        let v = s.execute("xml.validate", &json!({})).unwrap();
        assert_eq!(v["valid"], false);
        assert!(v["problems"][0]["message"].as_str().unwrap().contains("the DTD asks for (headline, story+)"), "{v}");
        let h = s.execute("frame.create", &json!({"rect": [72, 20, 400, 60], "content": "text", "text": "Head", "caret": false})).unwrap();
        s.execute("xml.tag", &json!({"tag": "headline", "ids": [h["id"]]})).unwrap();
        assert_eq!(s.execute("xml.validate", &json!({})).unwrap()["valid"], true);
        assert!(s.execute("xml.loadDtd", &json!({"text": "<!ELEMENT a (b,|c)>"})).is_err());
        s.execute("xml.deleteDtd", &json!({})).unwrap();
        assert!(s.execute("xml.validate", &json!({})).is_err());
    }

    #[test]
    fn export_xml_drops_forbidden_control_chars() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let a = s
            .execute("frame.create", &json!({"rect": [72, 72, 400, 150], "content": "text", "text": "A\u{1}B\u{8}C\u{FFFE}\u{FFFF}", "caret": false}))
            .unwrap();
        s.execute("xml.tag", &json!({"tag": "story", "ids": [a["id"]]})).unwrap();
        let x = s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(x.contains("<story>ABC</story>"), "{x:?}");
    }

    #[test]
    fn export_xml_replaces_invalid_names_from_the_document() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 150], "content": "text", "text": "Hello", "caret": false})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Head"})).unwrap();
        s.execute("xml.tag", &json!({"tag": "story", "ids": [a["id"]]})).unwrap();
        let evil = "a><evil x=\"1";
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"xmlTag": evil})).unwrap();
        let id = designcraft_doc::ItemId(a["id"].as_u64().unwrap());
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        d.xml.root = evil.into();
        d.xml.style_map.push(("Head".into(), evil.into()));
        d.item_mut(id).unwrap().xml_tag = evil.into();
        let x = s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(!x.contains("<evil"), "{x}");
        assert!(x.contains("<Root>") && x.contains("<Object>") && x.contains("<Paragraph><Span>Hello</Span></Paragraph>"), "{x}");
    }

    #[test]
    fn map_style_rejects_invalid_tag_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
        assert!(s.execute("xml.mapStyle", &json!({"style": "Head", "tag": "a b><x"})).is_err());
        let d = &s.doc().unwrap().doc;
        assert!(d.xml.style_map.is_empty());
        assert!(d.xml.tags.iter().all(|t| t.name != "a b><x"));
        s.execute("xml.mapStyle", &json!({"style": "Head", "tag": "title"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.xml.style_map.len(), 1);
    }

    #[test]
    fn import_xml_keeps_text_of_inline_tags_in_mapped_paragraphs() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
        let a = s
            .execute("frame.create", &json!({"rect": [72, 72, 400, 150], "content": "text", "text": "See the glossary entry", "caret": false}))
            .unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Head"})).unwrap();
        s.execute("xml.tag", &json!({"tag": "story", "ids": [a["id"]]})).unwrap();
        s.execute("xml.mapStyle", &json!({"style": "Head", "tag": "title"})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 8, "focus": 16})).unwrap();
        s.execute("xml.tagText", &json!({"tag": "term"})).unwrap();
        let x = s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(x.contains("<title>See the <term>glossary</term> entry</title>"), "{x}");
        s.execute("file.importXml", &json!({"text": x})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.stories[&designcraft_doc::StoryId(a["story"].as_u64().unwrap())].text, "See the glossary entry");
    }

    #[test]
    fn import_xml_keeps_the_frames_character_formatting() {
        use designcraft_doc::StoryId;
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s
            .execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Contains: 300 g/L\nSecond\n", "caret": false}))
            .unwrap();
        let sid = StoryId(f["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 25})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": 20.0}})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 9})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fontStyle": "Bold"}})).unwrap();
        s.execute("xml.tag", &json!({"tag": "c", "ids": [f["id"]]})).unwrap();
        let before = s.doc().unwrap().doc.stories[&sid].clone();
        let story = |s: &Session| s.doc().unwrap().doc.stories[&sid].clone();
        let size = |st: &designcraft_doc::Story, at: usize| st.format_after(at).over.size;
        let style = |st: &designcraft_doc::Story, at: usize| st.format_after(at).over.font_style.clone();

        // The same text changes nothing.
        s.execute("file.importXml", &json!({"text": "<Root><c>Contains: 300 g/L\nSecond</c></Root>"})).unwrap();
        assert_eq!(story(&s).text, before.text);
        assert_eq!(story(&s).chars, before.chars, "runs unchanged");

        // A changed number keeps the bold label and the size; a new paragraph copies the last.
        s.execute("file.importXml", &json!({"text": "<Root><c>Contains: 400 g/L\nSecond\nThird</c></Root>"})).unwrap();
        let st = story(&s);
        assert_eq!(st.text, "Contains: 400 g/L\nSecond\nThird\n", "the trailing return stays");
        assert_eq!(style(&st, 0), before.format_after(0).over.font_style, "label stays bold");
        assert_ne!(style(&st, 10), style(&st, 0), "the number stays regular");
        assert_eq!(size(&st, 10), Some(20.0));
        assert_eq!(size(&st, st.text.find("Third").unwrap()), Some(20.0), "a new paragraph takes the last one's format");

        // Fewer paragraphs: the surplus goes, formatting stays.
        s.execute("file.importXml", &json!({"text": "<Root><c>Enthält: 300 g/L</c></Root>"})).unwrap();
        let st = story(&s);
        assert_eq!(st.text, "Enthält: 300 g/L\n");
        assert_eq!(size(&st, 0), Some(20.0));
        assert_eq!(st.paras.len(), 2);
    }

    /// Two changes in one paragraph are two edits: the label between them keeps its format.
    #[test]
    fn import_xml_keeps_unchanged_text_between_two_changes() {
        use designcraft_doc::StoryId;
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "A: 300; B: 400", "caret": false})).unwrap();
        let sid = StoryId(f["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 8, "focus": 11})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fontStyle": "Bold"}})).unwrap();
        s.execute("xml.tag", &json!({"tag": "c", "ids": [f["id"]]})).unwrap();
        let bold = |s: &Session, at: usize| s.doc().unwrap().doc.stories[&sid].format_after(at).over.font_style.clone();
        let label = bold(&s, 8);
        assert!(label.is_some());
        s.execute("file.importXml", &json!({"text": "<Root><c>A: 310; B: 410</c></Root>"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, "A: 310; B: 410");
        assert_eq!((bold(&s, 8), bold(&s, 10)), (label.clone(), label), "`B: ` stays bold");
        assert_ne!(bold(&s, 11), bold(&s, 8), "the new number stays regular");
    }

    /// A story ending in a return exports its empty last paragraph; importing that back keeps
    /// one return, not two.
    #[test]
    fn import_xml_of_mapped_paragraphs_keeps_one_trailing_return() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 150], "content": "text", "text": "a\n", "caret": false})).unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 2})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Body"})).unwrap();
        s.execute("xml.tag", &json!({"tag": "story", "ids": [a["id"]]})).unwrap();
        s.execute("xml.mapStyle", &json!({"style": "Body", "tag": "p"})).unwrap();
        let x = s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        s.execute("file.importXml", &json!({"text": x.clone()})).unwrap();
        let text = s.doc().unwrap().doc.stories[&designcraft_doc::StoryId(a["story"].as_u64().unwrap())].text.clone();
        assert_eq!(text, "a\n", "{x}");
    }

    #[test]
    fn hunks_keep_shared_text_between_changes() {
        fn h(a: &str, b: &str) -> Vec<(String, String)> {
            super::hunks(a, b).into_iter().map(|(r, t)| (a[r].to_string(), t.to_string())).collect()
        }
        assert_eq!(h("A: 300; B: 400", "A: 310; B: 410"), [("300".to_string(), "310".to_string()), ("400".to_string(), "410".to_string())]);
        assert!(h("same", "same").is_empty());
        assert_eq!(h("Enthält: 300", "Contains: 300"), [("Enthält".to_string(), "Contains".to_string())]);
        assert_eq!(h("ab", "ab cd"), [(String::new(), " cd".to_string())]);
    }

    /// A long run of letters is one token, found in one pass: scanning the growing token for
    /// every character took quadratic time, minutes for a run this long.
    #[test]
    fn tokens_of_a_long_word_take_linear_time() {
        let word = "a".repeat(400_000);
        let s = format!("{word} é1-{word}");
        let t = super::tokens(&s);
        let texts: Vec<&str> = t.iter().map(|r| &s[r.clone()]).collect();
        assert_eq!(texts, [word.as_str(), " ", "é1", "-", word.as_str()]);
        assert_eq!(super::hunks(&format!("{word}b"), &format!("{word}c")).len(), 1);
    }

    #[test]
    fn import_xml_splits_lines_inside_a_child_element() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "x\ny", "caret": false})).unwrap();
        s.execute("xml.tag", &json!({"tag": "c", "ids": [f["id"]]})).unwrap();
        s.execute("file.importXml", &json!({"text": "<Root><c><p>a\nb</p><p>c</p></c></Root>"})).unwrap();
        let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, "a\nb\nc");
    }

    #[test]
    fn parse_keeps_text_nested_below_a_child_element() {
        let els = super::parse("<root><story><note>See the <term>x</term> y</note></story></root>").unwrap();
        assert_eq!(els.len(), 1);
        assert_eq!(els[0].children, vec![("note".to_string(), "See the x y".to_string())]);
    }

    #[test]
    fn tag_export_and_import_xml() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
        let a = s
            .execute("frame.create", &json!({"rect": [72, 72, 400, 150], "content": "text", "text": "Title A\nBody & more", "caret": false}))
            .unwrap();
        s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Head"})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [72, 300, 400, 350], "content": "text", "text": "Caption", "caret": false})).unwrap();
        s.execute("xml.tag", &json!({"tag": "story", "ids": [a["id"]]})).unwrap();
        s.execute("xml.tag", &json!({"tag": "caption", "ids": [b["id"]]})).unwrap();
        s.execute("xml.mapStyle", &json!({"style": "Head", "tag": "title"})).unwrap();
        let x = s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(
            x.contains("<story>")
                && x.contains("<title>Title A</title>")
                && x.contains("Body &amp; more")
                && x.contains("<caption>Caption</caption>"),
            "{x}"
        );
        assert!(x.find("<story>").unwrap() < x.find("<caption>").unwrap(), "reading order");
        let st = s.execute("xml.structure", &json!({})).unwrap();
        assert_eq!(st["elements"].as_array().unwrap().len(), 2);
        // Import new content into the same structure.
        let r = s
            .execute(
                "file.importXml",
                &json!({"text": "<Root><story><title>New title</title><p>New body</p></story><caption>New caption</caption><extra/></Root>"}),
            )
            .unwrap();
        assert_eq!((r["placed"].as_u64(), r["unmatched"].as_u64()), (Some(2), Some(1)));
        let d = &s.doc().unwrap().doc;
        let sa = d.stories[&designcraft_doc::StoryId(a["story"].as_u64().unwrap())].clone();
        assert_eq!(sa.text, "New title\nNew body");
        assert_eq!(sa.paras[0].style, "Head", "mapped tag → paragraph style");
        assert_eq!(d.stories[&designcraft_doc::StoryId(b["story"].as_u64().unwrap())].text, "New caption");
        assert!(s.execute("xml.tag", &json!({"tag": "1bad", "ids": [b["id"]]})).is_err());
        // Inline tagging: part of a paragraph becomes an element.
        let f = s
            .execute("frame.create", &json!({"rect": [72, 500, 400, 560], "content": "text", "text": "See the glossary entry", "caret": false}))
            .unwrap();
        s.execute("xml.tag", &json!({"tag": "note", "ids": [f["id"]]})).unwrap();
        s.execute("text.select", &json!({"story": f["story"], "anchor": 8, "focus": 16})).unwrap();
        s.execute("xml.tagText", &json!({"tag": "term"})).unwrap();
        let x = s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(x.contains("<note>See the <term>glossary</term> entry</note>"), "{x}");
        // Tag markers draw in the tag's colour (screen view only).
        let d = s.doc().unwrap().doc.clone();
        let col = d.xml.tags.iter().find(|t| t.name == "term").unwrap().color;
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let count = |opts: &designcraft_render::RenderOptions, rr: &mut designcraft_render::Renderer| {
            let img = rr.render_page(&d, &s.cache, 0, 2.0, false, opts).unwrap();
            img.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| {
                    (p[0] as i32 - col[0] as i32).abs() < 30 && (p[1] as i32 - col[1] as i32).abs() < 30 && (p[2] as i32 - col[2] as i32).abs() < 30
                })
                .count()
        };
        let plain = count(&Default::default(), &mut rr);
        let marked = count(&designcraft_render::RenderOptions { tag_markers: true, ..Default::default() }, &mut rr);
        assert!(marked > plain + 10, "{plain} {marked}");
    }
}
