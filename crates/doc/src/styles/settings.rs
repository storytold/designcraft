//! A style's settings as a flat list of keys and values, to compare two definitions of a style.

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use super::{StyleKind, Styles};

/// Every attribute style `name` of `kind` sets, as [`style_settings_of`] lists them. Empty when
/// there is no such style.
pub fn style_settings(kind: StyleKind, styles: &Styles, name: &str) -> Vec<(String, Value)> {
    match kind {
        StyleKind::Paragraph => styles.paragraph.iter().find(|s| s.name == name).map(style_settings_of),
        StyleKind::Character => styles.character.iter().find(|s| s.name == name).map(style_settings_of),
        StyleKind::Object => styles.object.iter().find(|s| s.name == name).map(style_settings_of),
        StyleKind::Cell => styles.cell.iter().find(|s| s.name == name).map(style_settings_of),
        StyleKind::Table => styles.table.iter().find(|s| s.name == name).map(style_settings_of),
    }
    .unwrap_or_default()
}

/// Every attribute a style value sets, as `(key, value)`, for a style that need not be in any
/// document (an importer's style): the style serialised with serde, nested objects flattened to
/// dotted camelCase keys (`para.spaceBefore`), in serialisation order. `name`, `shortcut` and
/// empty values (null, "", {}) are left out; an empty list is kept, as a set attribute
/// serialises one only when the style clears the list it would inherit (`tabs: []`); `basedOn`
/// is kept.
pub fn style_settings_of<S: serde::Serialize>(style: &S) -> Vec<(String, Value)> {
    // `serde_json::Value` keeps object keys sorted; reading the text back as `Node` keeps them in
    // the order the struct writes its fields.
    let Ok(Node::Map(fields)) = serde_json::to_string(style).and_then(|t| serde_json::from_str::<Node>(&t)) else { return Vec::new() };
    let mut out = Vec::new();
    for (key, node) in fields {
        if key != "name" && key != "shortcut" {
            flatten(key, node, &mut out);
        }
    }
    out
}

fn flatten(key: String, node: Node, out: &mut Vec<(String, Value)>) {
    match node {
        Node::Map(fields) => {
            for (k, n) in fields {
                flatten(format!("{key}.{k}"), n, out);
            }
        }
        Node::Leaf(v) => {
            let empty = match &v {
                Value::Null => true,
                Value::String(s) => s.is_empty(),
                Value::Object(o) => o.is_empty(),
                _ => false,
            };
            if !empty {
                out.push((key, v));
            }
        }
    }
}

/// A JSON value whose objects keep their key order. Arrays are leaves.
enum Node {
    Map(Vec<(String, Node)>),
    Leaf(Value),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: Error>(self, v: bool) -> Result<Node, E> {
        Ok(Node::Leaf(Value::Bool(v)))
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<Node, E> {
        Ok(Node::Leaf(Value::from(v)))
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<Node, E> {
        Ok(Node::Leaf(Value::from(v)))
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<Node, E> {
        Ok(Node::Leaf(Value::from(v)))
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<Node, E> {
        Ok(Node::Leaf(Value::String(v.to_string())))
    }

    fn visit_string<E: Error>(self, v: String) -> Result<Node, E> {
        Ok(Node::Leaf(Value::String(v)))
    }

    fn visit_unit<E: Error>(self) -> Result<Node, E> {
        Ok(Node::Leaf(Value::Null))
    }

    fn visit_none<E: Error>(self) -> Result<Node, E> {
        Ok(Node::Leaf(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut items = Vec::new();
        while let Some(v) = seq.next_element::<Value>()? {
            items.push(v);
        }
        Ok(Node::Leaf(Value::Array(items)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut fields = Vec::new();
        while let Some((k, v)) = map.next_entry::<String, Node>()? {
            fields.push((k, v));
        }
        Ok(Node::Map(fields))
    }
}
