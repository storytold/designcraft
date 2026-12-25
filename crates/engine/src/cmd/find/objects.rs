//! Find/Change › Object: the criteria an object must meet (attribute paths, effect switches, object
//! style) and the changes Change (Object) and Change All (Object) make.
//!
//! An `attrs` path names a field of the item as the document serializes it, below one of
//! [`ROOTS`]. A criterion holds when setting the path on a copy of the item's field leaves the
//! field as it was; a change sets the path and clamps the result as the field's own commands do.

use designcraft_doc::color::BlendMode;
use designcraft_doc::geom::corners::CornerOptions;
use designcraft_doc::{Content, Document, Effects, Fill, Item, ItemId, LayerId, Shape, Stroke, StrokeType, TextWrap};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::same_value;
use crate::Result;
use crate::cmd::bad;
use crate::cmd::object::{MAX_STROKE_WEIGHT, check_stroke_kind, known_swatch};

/// Item fields an `attrs` path may start with.
const ROOTS: [(&str, Root); 8] = [
    ("fill", Root::Fill),
    ("stroke", Root::Stroke),
    ("corners", Root::Corners),
    ("opacity", Root::Opacity),
    ("blend", Root::Blend),
    ("effects", Root::Effects),
    ("wrap", Root::Wrap),
    ("nonprinting", Root::Nonprinting),
];

/// Short forms of serialized paths: the stroke type's kind, and a setting of all four corners.
const ALIASES: [(&str, &str); 3] =
    [("stroke.kind", "stroke.type.kind"), ("corners.shape", "corners.corners.shape"), ("corners.size", "corners.corners.size")];

/// The effects `effectsOn` switches. Basic Feather is on while its width is above 0.
const EFFECTS: [&str; 9] =
    ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "bevel", "satin", "basicFeather", "directionalFeather", "gradientFeather"];

/// Last path segments that name a swatch: a change to one must name a swatch of the document.
const SWATCH_FIELDS: [&str; 5] = ["swatch", "gapSwatch", "color", "highlight", "shadow"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    Fill,
    Stroke,
    Corners,
    Opacity,
    Blend,
    Effects,
    Wrap,
    Nonprinting,
}

fn to_json<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn decode<T: DeserializeOwned>(v: Value) -> std::result::Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

impl Root {
    fn name(self) -> &'static str {
        ROOTS.iter().find(|(_, r)| *r == self).map_or("", |(n, _)| n)
    }

    fn read(self, it: &Item) -> Value {
        match self {
            Root::Fill => to_json(&it.fill),
            Root::Stroke => to_json(&it.stroke),
            Root::Corners => to_json(&it.corners),
            Root::Opacity => to_json(&it.opacity),
            Root::Blend => to_json(&it.blend),
            Root::Effects => to_json(&it.effects),
            Root::Wrap => to_json(&it.wrap),
            Root::Nonprinting => to_json(&it.nonprinting),
        }
    }

    /// [`Self::probe`], and for a stroke one more per stroke type with fields of its own (a dashed
    /// stroke's pattern), so a path into those fields can be checked too.
    fn probes(self) -> Vec<Value> {
        let mut out = vec![self.probe()];
        if self == Root::Stroke {
            let kinds = [
                StrokeType::Dashed { pattern: vec![3.0, 2.0] },
                StrokeType::Stripes { bands: vec![(0.0, 1.0)] },
                StrokeType::Style { name: "Style".into() },
            ];
            for kind in kinds {
                let mut v = self.probe();
                v["type"] = to_json(&kind);
                out.push(v);
            }
        }
        out
    }

    /// The field with every key its type serializes present (the defaults leave optional ones
    /// out), so a path can be checked against it.
    fn probe(self) -> Value {
        match self {
            Root::Fill => to_json(&Fill { gradient_angle: Some(0.0), gradient_vector: Some([0.0; 4]), ..Fill::default() }),
            Root::Stroke => to_json(&Stroke { gap_overprint: true, gradient_angle: Some(0.0), gradient_vector: Some([0.0; 4]), ..Stroke::default() }),
            Root::Corners => to_json(&CornerOptions::default()),
            Root::Opacity => to_json(&1.0f32),
            Root::Blend => to_json(&BlendMode::Normal),
            Root::Effects => {
                let mut fx = Effects::default();
                fx.drop_shadow.global_light = true;
                fx.feather_options.choke = 1.0;
                fx.inner_shadow.on = true;
                fx.inner_shadow.global_light = true;
                fx.outer_glow.on = true;
                fx.gradient_feather.on = true;
                fx.gradient_feather.vector = Some([0.0; 4]);
                fx.inner_glow.on = true;
                fx.bevel.on = true;
                fx.bevel.global_light = true;
                fx.satin.on = true;
                fx.directional_feather.on = true;
                to_json(&fx)
            }
            Root::Wrap => to_json(&TextWrap {
                user_modified: true,
                inside_edges: true,
                alpha_threshold: 0,
                contour_path: "probe".into(),
                ..TextWrap::default()
            }),
            Root::Nonprinting => to_json(&true),
        }
    }

    /// The field's typed default with every sub-object the serializer leaves out at its default
    /// present, so a path below one starts from its default. An optional vector is zeros only for
    /// a `path` into it: Gradient Feather draws from its vector instead of its angle when it has one.
    fn template(self, path: &[String]) -> Value {
        match self {
            Root::Fill => to_json(&Fill { gradient_vector: Some([0.0; 4]), ..Fill::default() }),
            Root::Stroke => to_json(&Stroke { gradient_vector: Some([0.0; 4]), ..Stroke::default() }),
            Root::Corners => to_json(&CornerOptions::default()),
            Root::Effects => {
                let mut fx = Effects::default();
                if path.starts_with(&["gradientFeather".to_string(), "vector".to_string()]) {
                    fx.gradient_feather.vector = Some([0.0; 4]);
                }
                let mut v = to_json(&fx);
                if let Some(m) = v.as_object_mut() {
                    for (k, sub) in [
                        ("featherOptions", to_json(&fx.feather_options)),
                        ("innerShadow", to_json(&fx.inner_shadow)),
                        ("outerGlow", to_json(&fx.outer_glow)),
                        ("innerGlow", to_json(&fx.inner_glow)),
                        ("bevel", to_json(&fx.bevel)),
                        ("satin", to_json(&fx.satin)),
                        ("directionalFeather", to_json(&fx.directional_feather)),
                    ] {
                        m.entry(k).or_insert(sub);
                    }
                }
                v
            }
            Root::Wrap => to_json(&TextWrap::default()),
            Root::Opacity | Root::Blend | Root::Nonprinting => Value::Null,
        }
    }

    /// `v` read as this field and written back: the form [`Root::read`] gives.
    fn normalize(self, v: Value) -> std::result::Result<Value, String> {
        Ok(match self {
            Root::Fill => to_json(&decode::<Fill>(v)?),
            Root::Stroke => to_json(&decode::<Stroke>(v)?),
            Root::Corners => to_json(&decode::<CornerOptions>(v)?),
            Root::Opacity => to_json(&decode::<f32>(v)?),
            Root::Blend => to_json(&decode::<BlendMode>(v)?),
            Root::Effects => to_json(&decode::<Effects>(v)?),
            Root::Wrap => to_json(&decode::<TextWrap>(v)?),
            Root::Nonprinting => to_json(&decode::<bool>(v)?),
        })
    }

    /// Sets the field from `v`, clamped to what the field's own commands take: opacities and tints
    /// to 0–1, a stroke weight to 0–[`MAX_STROKE_WEIGHT`], sizes and distances to 0 or more.
    fn store(self, it: &mut Item, v: Value) -> std::result::Result<(), String> {
        match self {
            Root::Fill => {
                let mut f: Fill = decode(v)?;
                f.tint = f.tint.clamp(0.0, 1.0);
                it.fill = f;
            }
            Root::Stroke => {
                let mut s: Stroke = decode(v)?;
                s.tint = s.tint.clamp(0.0, 1.0);
                s.gap_tint = s.gap_tint.clamp(0.0, 1.0);
                s.weight = s.weight.clamp(0.0, MAX_STROKE_WEIGHT);
                s.miter_limit = s.miter_limit.clamp(1.0, 500.0);
                it.stroke = s;
            }
            Root::Corners => {
                let mut c: CornerOptions = decode(v)?;
                for corner in &mut c.corners {
                    corner.size = corner.size.max(0.0);
                }
                it.corners = c;
            }
            Root::Opacity => it.opacity = decode::<f32>(v)?.clamp(0.0, 1.0),
            Root::Blend => it.blend = decode(v)?,
            Root::Effects => it.effects = decode::<Effects>(v)?.sanitized()?,
            Root::Wrap => it.wrap = decode(v)?,
            Root::Nonprinting => it.nonprinting = decode(v)?,
        }
        Ok(())
    }
}

/// Whether `v` has the path `segs`. A number indexes a list; another name applies to every entry.
fn has_path(v: &Value, segs: &[String]) -> bool {
    let Some((first, rest)) = segs.split_first() else { return true };
    match v {
        Value::Object(m) => m.get(first).is_some_and(|c| has_path(c, rest)),
        Value::Array(a) => match first.parse::<usize>() {
            Ok(i) => a.get(i).is_some_and(|c| has_path(c, rest)),
            Err(_) => !a.is_empty() && a.iter().all(|c| has_path(c, segs)),
        },
        _ => false,
    }
}

/// The value at the path `segs` of `v`.
fn value_at<'a>(v: &'a Value, segs: &[String]) -> Option<&'a Value> {
    segs.iter().try_fold(v, |v, seg| match v {
        Value::Object(m) => m.get(seg),
        Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

/// The lists whose length varies per object (a dash pattern, a stripe stroke's bands); every
/// other array of the probes has a fixed length (four offsets, four corners, a vector).
const VARIABLE_LISTS: [&str; 2] = ["pattern", "bands"];

/// `segs` with each index past the end of a variable-length list of the probe `v` as its first
/// element, so a path into one (a dash pattern's third length) is checked against the list's
/// element type; whether the index exists is checked on each object. An index past a fixed-length
/// array stays, so the path is refused.
fn element_path(v: &Value, segs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(segs.len());
    let mut at = Some(v);
    for seg in segs {
        let variable = out.last().is_some_and(|key| VARIABLE_LISTS.contains(&key.as_str()));
        let seg = match (at, seg.parse::<usize>()) {
            (Some(Value::Array(a)), Ok(i)) if variable && i >= a.len() => "0".to_string(),
            _ => seg.clone(),
        };
        at = at.and_then(|v| value_at(v, std::slice::from_ref(&seg)));
        out.push(seg);
    }
    out
}

/// Adds the keys along `segs` that `v` lacks from `template` (see [`Root::template`]), so a patch
/// below a sub-object the serializer left out finds that sub-object's lists and fields.
fn fill_missing(v: &mut Value, template: &Value, segs: &[String]) {
    let Some((first, rest)) = segs.split_first() else { return };
    match (v, template) {
        (Value::Object(m), Value::Object(t)) => {
            if let Some(tc) = t.get(first) {
                fill_missing(m.entry(first.clone()).or_insert_with(|| tc.clone()), tc, rest);
            }
        }
        (Value::Array(a), Value::Array(t)) => match first.parse::<usize>() {
            Ok(i) => {
                if let (Some(c), Some(tc)) = (a.get_mut(i), t.get(i)) {
                    fill_missing(c, tc, rest);
                }
            }
            Err(_) => a.iter_mut().zip(t).for_each(|(c, tc)| fill_missing(c, tc, segs)),
        },
        _ => {}
    }
}

/// Sets the path `segs` of `v` to `val`; false when `v` doesn't have it. A key the serializer
/// left out (a default) is added. A `kind` that changes replaces its object, since the fields
/// of an internally tagged enum belong to the kind (a stroke type's dash pattern).
fn set_path(v: &mut Value, segs: &[String], val: &Value) -> bool {
    let Some((first, rest)) = segs.split_first() else {
        *v = val.clone();
        return true;
    };
    if v.is_null() {
        *v = Value::Object(Map::new());
    }
    match v {
        Value::Object(m) => {
            if rest.is_empty() && first == "kind" && m.get("kind") != Some(val) {
                m.clear();
                m.insert("kind".into(), val.clone());
                return true;
            }
            let child = m.entry(first.clone()).or_insert_with(|| Value::Object(Map::new()));
            set_path(child, rest, val)
        }
        Value::Array(a) => match first.parse::<usize>() {
            Ok(i) => a.get_mut(i).is_some_and(|c| set_path(c, rest, val)),
            Err(_) => a.iter_mut().all(|c| set_path(c, segs, val)),
        },
        _ => false,
    }
}

/// The swatch names in `v`, the value of key `key`: a string under one of [`SWATCH_FIELDS`], at
/// any depth of an object or list.
fn swatch_names<'a>(key: Option<&str>, v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(name) if key.is_some_and(|k| SWATCH_FIELDS.contains(&k)) => out.push(name.as_str()),
        Value::Object(m) => m.iter().for_each(|(k, c)| swatch_names(Some(k.as_str()), c, out)),
        Value::Array(a) => a.iter().for_each(|c| swatch_names(key, c, out)),
        _ => {}
    }
}

/// One `attrs` entry.
struct Attr {
    /// As given, for messages.
    key: String,
    root: Root,
    path: Vec<String>,
    value: Value,
}

impl Attr {
    /// Whether `it`'s field already has this value.
    fn holds(&self, it: &Item) -> bool {
        let orig = self.root.read(it);
        let mut patched = orig.clone();
        self.set(&mut patched) && self.root.normalize(patched).is_ok_and(|p| same_value(&p, &orig))
    }

    /// Sets this value's path in `v`, the field as serialized.
    fn set(&self, v: &mut Value) -> bool {
        fill_missing(v, &self.root.template(&self.path), &self.path);
        // A field of a tagged type (a dashed stroke's pattern) belongs only to the kinds that have it,
        // wherever it lies along the path.
        let foreign = (0..self.path.len()).any(|i| {
            let seg = &self.path[i];
            seg != "kind" && value_at(v, &self.path[..i]).is_some_and(|p| p.get("kind").is_some() && p.get(seg).is_none())
        });
        !foreign && set_path(v, &self.path, &self.value)
    }

    /// Sets this value on `it`.
    fn apply(&self, it: &mut Item, cmd: &str, what: &str) -> Result<()> {
        let mut v = self.root.read(it);
        if !self.set(&mut v) {
            return Err(bad(cmd, format!("{what} `{}`: the object's {} has no such field", self.key, self.root.name())));
        }
        self.root.store(it, v).map_err(|e| bad(cmd, format!("{what} `{}`: {e}", self.key)))
    }
}

/// Reads `attrs` (`what` names it in messages): every path must lie under one of [`ROOTS`], exist
/// in its field's type and take the value given.
fn parse_attrs(v: Option<&Value>, cmd: &str, what: &str) -> Result<Vec<Attr>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(vec![]) };
    let Some(map) = v.as_object() else { return Err(bad(cmd, format!("{what} must be an object of path: value"))) };
    let roots = ROOTS.map(|(n, _)| n).join(", ");
    let mut out = Vec::new();
    for (key, value) in map {
        let full = ALIASES.iter().find(|(a, _)| a == key).map_or(key.as_str(), |(_, to)| to);
        let mut segs = full.split('.').map(str::to_string);
        let head = segs.next().unwrap_or_default();
        let Some(root) = ROOTS.iter().find(|(n, _)| *n == head).map(|(_, r)| *r) else {
            return Err(bad(cmd, format!("{what} `{key}`: `{head}` isn't an object attribute; paths start with {roots}")));
        };
        let path: Vec<String> = segs.collect();
        let probes: Vec<(Value, Vec<String>)> = root
            .probes()
            .into_iter()
            .map(|p| {
                let at = element_path(&p, &path);
                (p, at)
            })
            .filter(|(p, at)| has_path(p, at))
            .collect();
        if path.iter().any(String::is_empty) || probes.is_empty() {
            return Err(bad(cmd, format!("{what} `{key}`: the object's {head} has no such field")));
        }
        // A kind's own fields (a dash pattern) aren't known here, so a kind is only checked for
        // being a name; an unknown one matches nothing and can't be set.
        let checked = if path.last().is_some_and(|l| l == "kind") {
            value.is_string().then_some(()).ok_or_else(|| "a kind is a name".to_string())
        } else {
            // The value fits if one of the field's shapes that has the path takes it.
            probes
                .into_iter()
                .map(
                    |(mut patched, ep)| {
                        if set_path(&mut patched, &ep, value) { root.normalize(patched).map(drop) } else { Err("no such field".into()) }
                    },
                )
                .reduce(|a, b| a.or(b))
                .unwrap_or_else(|| Err("no such field".into()))
        };
        if let Err(e) = checked {
            return Err(bad(cmd, format!("{what} `{key}` can't be {value}: {e}")));
        }
        out.push(Attr { key: key.clone(), root, path, value: value.clone() });
    }
    Ok(out)
}

/// Reads `effectsOn`: effect name → on. A null value is left out, as an absent key.
fn parse_effects_on(v: Option<&Value>, cmd: &str, what: &str) -> Result<Vec<(&'static str, bool)>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(vec![]) };
    let Some(map) = v.as_object() else { return Err(bad(cmd, format!("{what} must be an object of effect: true or false"))) };
    let mut out = Vec::new();
    for (key, value) in map {
        let Some(name) = EFFECTS.iter().find(|e| *e == key) else {
            return Err(bad(cmd, format!("{what}: unknown effect `{key}`; the effects are {}", EFFECTS.join(", "))));
        };
        match value {
            Value::Null => {}
            Value::Bool(on) => out.push((*name, *on)),
            _ => return Err(bad(cmd, format!("{what}.{key} must be true or false, not {value}"))),
        }
    }
    Ok(out)
}

fn effect_on(fx: &Effects, name: &str) -> bool {
    match name {
        "dropShadow" => fx.drop_shadow.on,
        "innerShadow" => fx.inner_shadow.on,
        "outerGlow" => fx.outer_glow.on,
        "innerGlow" => fx.inner_glow.on,
        "bevel" => fx.bevel.on,
        "satin" => fx.satin.on,
        "basicFeather" => fx.feather > 0.0,
        "directionalFeather" => fx.directional_feather.on,
        "gradientFeather" => fx.gradient_feather.on,
        _ => false,
    }
}

/// Turns an effect on or off. Basic Feather is turned on by its width, which the change's
/// `attrs` must give.
fn set_effect_on(fx: &mut Effects, name: &str, on: bool) {
    match name {
        "dropShadow" => fx.drop_shadow.on = on,
        "innerShadow" => fx.inner_shadow.on = on,
        "outerGlow" => fx.outer_glow.on = on,
        "innerGlow" => fx.inner_glow.on = on,
        "bevel" => fx.bevel.on = on,
        "satin" => fx.satin.on = on,
        "basicFeather" if !on => fx.feather = 0.0,
        "directionalFeather" => fx.directional_feather.on = on,
        "gradientFeather" => fx.gradient_feather.on = on,
        _ => {}
    }
}

/// The string `p[key]`, absent or null as `None`. Any other value is refused: dropped, it would
/// leave the criterion out and match every object.
fn text_param<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(v) => Err(bad(cmd, format!("`{key}` is a name (a string), not {v}"))),
    }
}

/// The number `p[key]`, absent or null as `None`; any other value is refused.
fn number_param(p: &Value, key: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` is a number, not {v}"))),
    }
}

/// The flag `p[key]`, absent or null as `None`; any other value is refused (a dropped `selected`,
/// `found` or `first` would widen a Change to every match).
pub(super) fn bool_param(p: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` is true or false, not {v}"))),
    }
}

/// The kinds [`Criteria::kind_of`] tells apart.
const KINDS: [&str; 5] = ["text", "graphic", "shape", "line", "group"];

/// The criteria of `find.objects`, `find.nextObject` and `find.changeObjects`.
pub(super) struct Criteria {
    fill: Option<String>,
    stroke: Option<String>,
    weight: Option<f64>,
    opacity: Option<f64>,
    kind: Option<String>,
    /// `Some(None)`: a layer was named that the document doesn't have, so nothing matches.
    layer: Option<Option<LayerId>>,
    label: Option<String>,
    attrs: Vec<Attr>,
    effects_on: Vec<(&'static str, bool)>,
    object_style: Option<String>,
}

impl Criteria {
    pub(super) fn parse(d: &Document, p: &Value, cmd: &str) -> Result<Criteria> {
        let text = |k: &str| text_param(p, k, cmd);
        let owned = |k: &str| text(k).map(|v| v.map(str::to_string));
        // Kinds are a fixed list, so an unknown one is a mistake; a layer or object style the
        // document lacks just matches nothing.
        if let Some(kind) = text("kind")?
            && !KINDS.contains(&kind)
        {
            return Err(bad(cmd, format!("kind `{kind}` isn't an object kind; use {}", KINDS.join(", "))));
        }
        Ok(Criteria {
            fill: owned("fill")?,
            stroke: owned("stroke")?,
            weight: number_param(p, "strokeWeight", cmd)?,
            opacity: number_param(p, "opacity", cmd)?,
            kind: owned("kind")?,
            layer: text("layer")?.map(|n| d.layers.iter().find(|l| l.name == n).map(|l| l.id)),
            label: owned("label")?,
            attrs: parse_attrs(p.get("attrs"), cmd, "attrs")?,
            effects_on: parse_effects_on(p.get("effectsOn"), cmd, "effectsOn")?,
            object_style: owned("objectStyle")?,
        })
    }

    fn kind_of(it: &Item) -> &'static str {
        match (&it.content, it.shape) {
            (_, Shape::Group) => "group",
            (Content::Text(_), _) => "text",
            (Content::Graphic(_), _) => "graphic",
            (_, Shape::GraphicLine) => "line",
            _ => "shape",
        }
    }

    pub(super) fn matches(&self, it: &Item) -> bool {
        self.fill.as_ref().is_none_or(|f| it.fill.swatch == *f)
            && self.stroke.as_ref().is_none_or(|c| it.stroke.swatch == *c && it.stroke.weight > 0.0)
            && self.weight.is_none_or(|w| (it.stroke.weight - w).abs() < 1e-6)
            && self.opacity.is_none_or(|o| (it.opacity as f64 - o).abs() < 1e-3)
            && self.kind.as_ref().is_none_or(|k| k == Self::kind_of(it))
            && self.layer.is_none_or(|l| l == Some(it.layer))
            && self.label.as_ref().is_none_or(|lb| it.label == *lb)
            && self.object_style.as_ref().is_none_or(|s| it.object_style == *s)
            && self.effects_on.iter().all(|(e, on)| effect_on(&it.effects, e) == *on)
            && self.attrs.iter().all(|a| a.holds(it))
    }

    /// Every object in document order (spreads, then parent spreads, nested ones included) with
    /// whether it meets the criteria.
    pub(super) fn walk(&self, d: &Document) -> Vec<(ItemId, bool)> {
        let mut out = Vec::new();
        for sp in d.spreads.iter().chain(d.parents.iter()) {
            for top in &sp.items {
                top.walk(&mut |it| out.push((it.id, self.matches(it))));
            }
        }
        out
    }

    /// The objects that meet the criteria, in document order.
    pub(super) fn find(&self, d: &Document) -> Vec<ItemId> {
        self.walk(d).into_iter().filter_map(|(id, ok)| ok.then_some(id)).collect()
    }
}

/// `find.changeObjects`' `change`.
pub(super) struct Change {
    fill: Option<String>,
    stroke: Option<String>,
    weight: Option<f64>,
    opacity: Option<f64>,
    attrs: Vec<Attr>,
    effects_on: Vec<(&'static str, bool)>,
}

impl Change {
    pub(super) fn parse(d: &Document, ch: &Value, cmd: &str) -> Result<Change> {
        if !ch.is_object() {
            return Err(bad(cmd, "`change` required"));
        }
        let attrs = parse_attrs(ch.get("attrs"), cmd, "change.attrs")?;
        let effects_on = parse_effects_on(ch.get("effectsOn"), cmd, "change.effectsOn")?;
        let fill = text_param(ch, "fill", cmd)?;
        let stroke = text_param(ch, "stroke", cmd)?;
        for (key, name) in [("fill", fill), ("stroke", stroke)] {
            if let Some(name) = name {
                known_swatch(d, name, cmd, &format!("change.{key}"))?;
            }
        }
        for a in &attrs {
            let mut names = Vec::new();
            swatch_names(a.path.last().map(String::as_str), &a.value, &mut names);
            for name in names {
                known_swatch(d, name, cmd, &format!("change.attrs `{}`", a.key))?;
            }
        }
        if effects_on.contains(&("basicFeather", true)) {
            let width = attrs.iter().find(|a| a.root == Root::Effects && a.path == ["feather"]).and_then(|a| a.value.as_f64());
            if !width.is_some_and(|w| w > 0.0) {
                return Err(bad(cmd, "give a feather width to turn Basic Feather on"));
            }
        }
        Ok(Change {
            fill: fill.map(str::to_string),
            stroke: stroke.map(str::to_string),
            weight: number_param(ch, "strokeWeight", cmd)?,
            opacity: number_param(ch, "opacity", cmd)?,
            attrs,
            effects_on,
        })
    }

    /// `it` with the change made: the named fields, then the `attrs` patches in key order, then
    /// the effect switches.
    pub(super) fn apply(&self, d: &Document, it: &Item, cmd: &str) -> Result<Item> {
        let mut out = it.clone();
        if let Some(f) = &self.fill {
            out.fill = Fill::swatch(f);
        }
        if let Some(c) = &self.stroke {
            out.stroke.swatch = c.clone();
        }
        if let Some(w) = self.weight {
            out.stroke.weight = w.clamp(0.0, MAX_STROKE_WEIGHT);
        }
        if let Some(o) = self.opacity {
            out.opacity = o.clamp(0.0, 1.0) as f32;
        }
        for a in &self.attrs {
            a.apply(&mut out, cmd, "change.attrs")?;
        }
        // As Text Wrap sets them: a custom boundary has the offsets built in, and an outline
        // edited on the canvas belongs to the mode it was made in.
        let wrap_edit = |field: &str| self.attrs.iter().any(|a| a.root == Root::Wrap && a.path.first().is_some_and(|f| f == field));
        if wrap_edit("offsets") || (wrap_edit("mode") && out.wrap.mode != it.wrap.mode && it.wrap.user_modified) {
            out.wrap.clear_path();
        }
        for (e, on) in &self.effects_on {
            set_effect_on(&mut out.effects, e, *on);
        }
        if out.stroke.kind != it.stroke.kind {
            check_stroke_kind(d, &out.stroke.kind, cmd)?;
        }
        Ok(out)
    }
}

/// Copies the fields Change (Object) can set from `from` to `to`, leaving its content and nested
/// objects alone.
pub(super) fn copy_changed(from: &Item, to: &mut Item) {
    to.fill = from.fill.clone();
    to.stroke = from.stroke.clone();
    to.corners = from.corners;
    to.opacity = from.opacity;
    to.blend = from.blend;
    to.effects = from.effects.clone();
    to.wrap = from.wrap.clone();
    to.nonprinting = from.nonprinting;
}
