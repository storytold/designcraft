use super::{Affine, Color, El, num};

pub(crate) fn uid(n: u64) -> String {
    format!("u{n:x}")
}

/// The `Self` id of the condition `name`, as its `Condition` element and every `AppliedConditions`
/// list write it. The list is split at whitespace, so whitespace in the name is percent-escaped
/// too (after `%` itself, so two names never share an id).
pub(super) fn condition_self(name: &str) -> String {
    let mut id = String::from("Condition/");
    for c in super::escape_id(name).chars() {
        if c.is_whitespace() {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                id.push_str(&format!("%{b:02x}"));
            }
        } else {
            id.push(c);
        }
    }
    id
}

pub(super) fn p(name: &str, ty: &str, val: impl Into<String>) -> El {
    crate::xml::from_craft(craft_idml::prop(name, ty, val))
}

/// Insert a `<Properties>` element as the first child when there are any.
pub(super) fn with_props(el: El, props: Vec<El>) -> El {
    crate::xml::from_craft_for_write(craft_idml::with_props(crate::xml::to_craft(&el), props.into_iter().map(|p| crate::xml::to_craft(&p)).collect()))
}

/// A `<Label><KeyValuePair Key=... Value=.../></Label>` property element for DesignCraft metadata.
pub(super) fn label_pair(key: &str, value: impl Into<String>) -> El {
    let mut label = El::new("Label");
    label.push(El::new("KeyValuePair").attr("Key", key).attr("Value", value.into()));
    label
}

/// Property label preserving `ds.angle` when `ds.global_light` is true or a shadow has
/// zero/near-zero distance (where `XOffset`/`YOffset` are both zero and cannot encode the angle).
pub(super) fn drop_shadow_local_angle_label(ds: &designcraft_doc::DropShadow) -> Option<El> {
    let needs_label = ds.global_light || ds.distance.abs() <= 1e-6;
    (needs_label && ds.angle.is_finite()).then(|| label_pair(super::names::DROP_SHADOW_LOCAL_ANGLE_LABEL, super::num(ds.angle)))
}

pub(super) fn pkg_root(kind: &str) -> El {
    crate::xml::from_craft(craft_idml::part_root(kind))
}

pub(super) fn bool_s(b: bool) -> &'static str {
    if b { "true" } else { "false" }
}

pub(super) fn pct(v: f64) -> String {
    num(v * 100.0)
}

/// Use the coarsest decimal that still imports as the original normalized channel.
fn color_units(value: f32, scale: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return 0.0;
    }
    let scaled = f64::from(value) * scale;
    let mut factor = 1.0;
    for _ in 0..=9 {
        let rounded = (scaled * factor).round() / factor;
        if (rounded / scale) as f32 == value {
            return rounded;
        }
        factor *= 10.0;
    }
    scaled
}

pub(super) fn color_percent(value: f32) -> f64 {
    color_units(value, 100.0)
}

pub(crate) fn tint_value(value: f32) -> String {
    color_percent(value).to_string()
}

/// (space, value) for a colour.
pub(super) fn color_value(c: &Color) -> (&'static str, String) {
    match *c {
        Color::Cmyk { c, m, y, k } => {
            let [c, m, y, k] = [c, m, y, k].map(color_percent);
            ("CMYK", format!("{c} {m} {y} {k}"))
        }
        Color::Rgb { r, g, b } => {
            let [r, g, b] = [r, g, b].map(|v| color_units(v, 255.0));
            ("RGB", format!("{r} {g} {b}"))
        }
        Color::Gray { k } => ("CMYK", format!("0 0 0 {}", color_percent(k))),
    }
}

pub(super) fn affine_s(a: Affine) -> String {
    a.as_coeffs().iter().map(|v| num(*v)).collect::<Vec<_>>().join(" ")
}

pub(super) fn xref_format_self(i: usize) -> String {
    format!("CrossReferenceFormat/f{i}")
}

/// The IDML `ChangeType` of a tracked change.
pub(super) fn change_type(mark: Option<designcraft_doc::ChangeMark>) -> Option<&'static str> {
    match mark {
        Some(designcraft_doc::ChangeMark::Deleted) => Some("DeletedText"),
        Some(designcraft_doc::ChangeMark::Inserted) => Some("InsertedText"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_and_tint_serialize_special_values_as_zero() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0] {
            assert_eq!(color_value(&Color::Rgb { r: value, g: 127.125 / 255.0, b: value }), ("RGB", "0 127.125 0".to_owned()));
            assert_eq!(color_value(&Color::Cmyk { c: value, m: 0.85, y: 0.9, k: value }), ("CMYK", "0 85 90 0".to_owned()));
            assert_eq!(color_value(&Color::Gray { k: value }), ("CMYK", "0 0 0 0".to_owned()));
            assert_eq!(tint_value(value), "0");
        }
        assert_eq!(tint_value(0.4), "40");
    }

    #[test]
    fn tiny_tints_keep_their_round_trip_precision() {
        let tint = 1e-12_f32;
        let exported = tint_value(tint).parse::<f64>().unwrap();
        assert_eq!((exported / 100.0) as f32, tint);
    }
}
