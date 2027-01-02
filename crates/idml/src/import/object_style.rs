use designcraft_geom::corners::Corner;

use super::values::{finite, tint};
use designcraft_doc::{Bevel, GlowTechnique, InnerGlow, InnerShadow, OuterGlow, Satin};

use super::{DirectionalFeather, DropShadow, Effects, El, GradientFeather, Importer, Stroke, names};

/// The four corners of a paragraph border or shading (`prefix` `ParagraphBorder` /
/// `ParagraphShading`), or an object style (no prefix): top left, top right, bottom right,
/// bottom left. Unset when none is given.
pub(super) fn corners(e: &El, prefix: &str) -> Option<[Corner; 4]> {
    corners_in(&[e], prefix)
}

/// [`corners`] over `levels` (an object style, then the styles it is based on): each corner's
/// shape and size from the first level that gives it.
pub(super) fn corners_in(levels: &[&El], prefix: &str) -> Option<[Corner; 4]> {
    let keys = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"];
    // An object style (no prefix) may give all four with the legacy `CornerOption` /
    // `CornerRadius`; at each level a per-corner attribute wins over it, as for page items.
    let legacy = |e: &El, what: &str| if prefix.is_empty() { e.prop(&format!("Corner{what}")) } else { None };
    let shapes = keys.map(|n| levels.iter().find_map(|e| e.prop(&format!("{prefix}{n}CornerOption")).or_else(|| legacy(e, "Option"))));
    let sizes = keys.map(|n| {
        levels
            .iter()
            .find_map(|e| e.num(&format!("{prefix}{n}CornerRadius")).or_else(|| legacy(e, "Radius").and_then(|v| v.trim().parse::<f64>().ok())))
    });
    if shapes.iter().all(Option::is_none) && sizes.iter().all(Option::is_none) {
        return None;
    }
    let mut out = [Corner::default(); 4];
    for (c, (shape, size)) in out.iter_mut().zip(shapes.iter().zip(sizes)) {
        c.shape = shape.as_deref().map_or(designcraft_geom::corners::CornerShape::None, |s| names::corner_in(s.trim()));
        c.size = size.filter(|v| v.is_finite()).map_or(12.0, |v| v.max(0.0));
    }
    Some(out)
}

impl<'r> Importer<'r> {
    /// An item's object style chain: its applied style, the styles that one is based on, then
    /// `[None]` (cycle-safe).
    pub(super) fn object_style_chain(&self, e: &El) -> Vec<El> {
        let model = crate::xml::to_craft(e);
        let styles: Vec<_> = self.object_els.values().map(crate::xml::to_craft).collect();
        let values = craft_idml::model::Values::of(&model);
        let reference = values.get("AppliedObjectStyle");
        craft_idml::model::ObjectStyleStack::from_styles(&styles, reference, true).styles().iter().cloned().map(crate::xml::from_craft).collect()
    }

    /// Object style `id` and the styles it is based on, nearest first (cycle-safe, at most 16).
    /// The item's child element `name` laid over the same element of each style in its object style
    /// chain: attributes and nested elements merge one by one, nearer levels winning. IDML writes on an
    /// item only the values that differ from its style. Effects whose category the applied style turns
    /// off (`ObjectStyle*EffectsCategorySettings`) come from the item alone.
    pub(super) fn with_style(&self, e: &El, name: &str) -> Option<El> {
        let model = crate::xml::to_craft(e);
        let styles: Vec<_> = self.object_els.values().map(crate::xml::to_craft).collect();
        let values = craft_idml::model::Values::of(&model);
        let reference = values.get("AppliedObjectStyle");
        craft_idml::model::ObjectStyleStack::from_styles(&styles, reference, true).merged_child(&model, name).map(crate::xml::from_craft)
    }

    /// Reads the drop shadow, feather, gradient feather and directional feather of a
    /// `TransparencySetting` into `fx`.
    pub(super) fn effects_in(&mut self, t: &El, fx: &mut Effects) {
        let settings = craft_idml::model::TransparencySetting::from_el(&crate::xml::to_craft(t));
        self.effects_from_model(&settings, t, fx);
    }

    pub(super) fn effects_from_model(&mut self, settings: &craft_idml::model::TransparencySetting, raw: &El, fx: &mut Effects) {
        if let Some(ds) = settings.drop_shadow.as_ref() {
            fx.drop_shadow = self.drop_shadow_from_model(ds, raw.find("DropShadowSetting"));
        }
        if let Some(f) = settings.feather.as_ref().filter(|f| f.mode.as_deref().is_some_and(|m| m != "None")) {
            fx.feather = f.width.unwrap_or(9.0);
            fx.feather_options.choke = finite(f.choke_amount).unwrap_or(0.0).clamp(0.0, 100.0);
            fx.feather_options.corners = match f.corner_type.as_deref() {
                Some("Sharp") => designcraft_doc::FeatherCorners::Sharp,
                Some("Rounded") => designcraft_doc::FeatherCorners::Rounded,
                _ => designcraft_doc::FeatherCorners::Diffused,
            };
        }
        if let Some(g) = settings.gradient_feather.as_ref().filter(|g| g.applied) {
            fx.gradient_feather = gradient_feather_in(g);
        }
        if let Some(df) = settings.directional_feather.as_ref().filter(|df| df.applied) {
            let w = |value| finite(value).unwrap_or(0.0).max(0.0);
            fx.directional_feather = DirectionalFeather { on: true, widths: df.widths.map(w) };
        }
        // Missing attributes take InDesign's defaults, which the model's defaults follow.
        let opacity = |o: Option<f64>, def: f32| finite(o).map_or(def, |o| (o / 100.0).clamp(0.0, 1.0) as f32);
        let len = |v: Option<f64>, def: f64| finite(v).map_or(def, |v| v.max(0.0));
        let percent = |v: Option<f64>, def: f64| finite(v).map_or(def, |v| v.clamp(0.0, 100.0));
        let mode = |m: Option<&str>, def| m.map_or(def, names::blend_in);
        let technique = |t: Option<&str>| match t {
            Some("Precise") => GlowTechnique::Precise,
            _ => GlowTechnique::Softer,
        };
        if let Some(s) = settings.inner_shadow.as_ref().filter(|s| s.applied) {
            let def = InnerShadow::default();
            // Resolve global light into the effect's angle before clearing the flag.
            let angle =
                if s.use_global_light.unwrap_or(def.global_light) { self.settings.global_light } else { finite(s.angle).unwrap_or(def.angle) };
            fx.inner_shadow = InnerShadow {
                on: true,
                color: s.color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.color, |c| self.swatch_ref(c)),
                opacity: opacity(s.opacity, def.opacity),
                angle,
                global_light: false,
                distance: len(s.distance, def.distance),
                size: len(s.size, def.size),
                choke: percent(s.choke_amount, def.choke),
                mode: mode(s.blend_mode.as_deref(), def.mode),
            };
        }
        if let Some(g) = settings.outer_glow.as_ref().filter(|g| g.applied) {
            let def = OuterGlow::default();
            // The outer glow is always Softer, InDesign's default.
            if let Some(t) = g.technique.as_deref().filter(|t| *t != "Softer") {
                self.warn_once(format!("Outer Glow technique `{t}` is not available; read as Softer"));
            }
            fx.outer_glow = OuterGlow {
                on: true,
                color: g.color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.color, |c| self.swatch_ref(c)),
                opacity: opacity(g.opacity, def.opacity),
                size: len(g.size, def.size),
                spread: percent(g.spread, def.spread),
                mode: mode(g.blend_mode.as_deref(), def.mode),
            };
        }
        if let Some(g) = settings.inner_glow.as_ref().filter(|g| g.applied) {
            let def = InnerGlow::default();
            fx.inner_glow = InnerGlow {
                on: true,
                color: g.color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.color, |c| self.swatch_ref(c)),
                opacity: opacity(g.opacity, def.opacity),
                size: len(g.size, def.size),
                choke: percent(g.spread, def.choke),
                center: g.source.as_deref() == Some("CenterSourced"),
                mode: mode(g.blend_mode.as_deref(), def.mode),
                technique: technique(g.technique.as_deref()),
            };
        }
        if let Some(b) = settings.bevel_and_emboss.as_ref().filter(|b| b.applied) {
            let def = Bevel::default();
            if let Some(style) = b.style.as_deref().filter(|s| *s != "InnerBevel") {
                self.warn_once(format!("Bevel and Emboss style `{style}` is not available; read as Inner Bevel"));
            }
            // The renderer always screens highlights and multiplies shadows without softening; warn when the file asks otherwise.
            if let Some(bevel_el) = raw.find("BevelAndEmbossSetting") {
                for (attr, kind, default) in [("HighlightBlendMode", "highlight", "Screen"), ("ShadowBlendMode", "shadow", "Multiply")] {
                    if let Some(m) = bevel_el.prop(attr) {
                        let m = m.trim();
                        if !m.is_empty() && m != default {
                            self.warn_once(format!("Bevel and Emboss {kind} blend mode `{m}` is not available; read as {default}"));
                        }
                    }
                }
                if bevel_el.num("Soften").is_some_and(|s| s > 0.0) {
                    self.warn_once("Bevel and Emboss softening is not available; read as 0".into());
                }
            }
            let angle =
                if b.use_global_light.unwrap_or(def.global_light) { self.settings.global_light } else { finite(b.angle).unwrap_or(def.angle) };
            fx.bevel = Bevel {
                on: true,
                size: len(b.size, def.size),
                depth: len(b.depth, def.depth),
                angle,
                global_light: false,
                highlight: b.highlight_color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.highlight, |c| self.swatch_ref(c)),
                highlight_opacity: opacity(b.highlight_opacity, def.highlight_opacity),
                shadow: b.shadow_color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.shadow, |c| self.swatch_ref(c)),
                shadow_opacity: opacity(b.shadow_opacity, def.shadow_opacity),
            };
        }
        if let Some(s) = settings.satin.as_ref().filter(|s| s.applied) {
            let def = Satin::default();
            // The satin is always multiplied, InDesign's default.
            if let Some(m) = s.blend_mode.as_deref().filter(|m| *m != "Multiply") {
                self.warn_once(format!("Satin blend mode `{m}` is not available; read as Multiply"));
            }
            fx.satin = Satin {
                on: true,
                color: s.color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.color, |c| self.swatch_ref(c)),
                opacity: opacity(s.opacity, def.opacity),
                angle: finite(s.angle).unwrap_or(def.angle),
                distance: len(s.distance, def.distance),
                size: len(s.size, def.size),
                invert: s.invert_effect.unwrap_or(def.invert),
            };
        }
    }

    /// Adds `w` to the import warnings unless it is there already.
    fn warn_once(&mut self, w: String) {
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// An object style's drop shadow and feather. Each is read when the effects category turns it
    /// on (without category settings: when its setting is on), from the nearest style in the
    /// BasedOn chain that has the setting. `None` when the style sets neither.
    pub(super) fn style_effects(&mut self, e: &El) -> Option<Effects> {
        let model = crate::xml::to_craft(e);
        let mut styles: Vec<_> = self.object_els.values().map(crate::xml::to_craft).collect();
        let reference = craft_idml::model::Values::of(&model).self_id().map(str::to_owned);
        if !styles.iter().any(|style| craft_idml::model::Values::of(style).self_id() == reference.as_deref()) {
            styles.push(model.clone());
        }
        let stack = craft_idml::model::ObjectStyleStack::from_styles(&styles, reference.as_deref(), false);
        // Frames take these effects from the style's settings; the style itself keeps only its
        // drop shadow and feather.
        let merged = stack.merged_child(&craft_idml::El::new("ObjectStyle"), "TransparencySetting");
        if let Some(t) = &merged {
            let s = craft_idml::model::TransparencySetting::from_el(t);
            let applied = [
                ("Inner Shadow", s.inner_shadow.is_some_and(|v| v.applied)),
                ("Outer Glow", s.outer_glow.is_some_and(|v| v.applied)),
                ("Inner Glow", s.inner_glow.is_some_and(|v| v.applied)),
                ("Bevel and Emboss", s.bevel_and_emboss.is_some_and(|v| v.applied)),
                ("Satin", s.satin.is_some_and(|v| v.applied)),
            ];
            let lost: Vec<&str> = applied.iter().filter(|(_, on)| *on).map(|(n, _)| *n).collect();
            if !lost.is_empty() {
                let name = craft_idml::model::Values::of(&model).get("Name").or(reference.as_deref()).unwrap_or("(unnamed)").to_owned();
                self.warnings.push(format!("object style {name}: {} are kept on its frames but not in the style", lost.join(", ")));
            }
        }
        let cat = stack.merged_child(&craft_idml::El::new("ObjectStyle"), "ObjectStyleObjectEffectsCategorySettings").map(crate::xml::from_craft);
        let cat_enabled = |attr: &str| cat.as_ref().and_then(|c| c.boolean(attr)).unwrap_or(true);
        let merged_el = merged.map(crate::xml::from_craft);
        let enabled_sf = stack.enabled_shadow_feather().map(crate::xml::from_craft);
        let had_enabled_sf = enabled_sf.is_some();
        let mut t = enabled_sf.unwrap_or_else(|| El::new("TransparencySetting"));
        let has_non_none_ds = stack.styles().iter().any(|s| {
            craft_idml::model::Values::of(s).self_id() != Some("ObjectStyle/$ID/[None]")
                && s.find("TransparencySetting").and_then(|ts| ts.find("DropShadowSetting")).is_some()
        });
        if let Some(merged) = merged_el.as_ref() {
            for (name, enabled) in [("DropShadowSetting", cat_enabled("EnableDropShadow")), ("FeatherSetting", cat_enabled("EnableFeather"))] {
                if let Some(src) = merged.find(name) {
                    if let Some(dst) = t.find_mut(name) {
                        *dst = src.clone();
                    } else if enabled {
                        let is_on = if name == "DropShadowSetting" {
                            src.prop("Mode").is_some_and(|m| m.trim() == "Drop") || (has_non_none_ds && self.has_non_default_dormant_drop_shadow(src))
                        } else {
                            src.prop("Mode").is_some_and(|m| !matches!(m.trim(), "" | "None"))
                        };
                        if is_on {
                            t.push(src.clone());
                        }
                    }
                }
            }
        }
        if !had_enabled_sf && t.children.is_empty() {
            return None;
        }
        let mut fx = Effects::default();
        self.effects_in(&t, &mut fx);
        if fx.drop_shadow.global_light || fx.drop_shadow.distance.abs() <= 1e-6 {
            let levels: Vec<El> = stack.styles().iter().cloned().map(crate::xml::from_craft).collect();
            let level_refs: Vec<&El> = std::iter::once(e).chain(levels.iter()).collect();
            if let Some(angle) = drop_shadow_local_angle_in(&level_refs) {
                fx.drop_shadow.angle = angle;
            } else if fx.drop_shadow.global_light
                && !self.has_global_light_angle
                && t.find("DropShadowSetting").is_some_and(|d| d.get("XOffset").is_some() || d.get("YOffset").is_some())
                && (fx.drop_shadow.angle - self.settings.global_light).abs() > 1e-3
            {
                fx.drop_shadow.global_light = false;
            }
        }
        Some(fx)
    }

    pub(super) fn stroke_from(&mut self, e: &El, item: Option<&El>) -> Stroke {
        if item.is_some() {
            let chain = self.object_style_chain(e);
            let levels: Vec<&El> = std::iter::once(e).chain(chain.iter()).collect();
            self.stroke_in(&levels)
        } else {
            self.stroke_in(&[e])
        }
    }

    /// The stroke that `levels` give, nearest first: each setting from the first level that has it.
    pub(super) fn stroke_in(&mut self, levels: &[&El]) -> Stroke {
        let model_elements: Vec<_> = levels.iter().map(|l| crate::xml::to_craft(l)).collect();
        let model_refs: Vec<_> = model_elements.iter().collect();
        let model = craft_idml::model::StrokeValues::from_elements(&model_refs);
        let mut s = Stroke::none();
        if let Some(c) = model.color.as_deref() {
            s.swatch = self.swatch_ref(c);
        }
        if let Some(w) = model.weight {
            s.weight = w;
        }
        if let Some(t) = model.tint {
            s.tint = tint(Some(t)).unwrap_or(1.0);
        }
        if let Some(t) = model.kind.as_deref() {
            s.kind = names::stroke_type_in(t);
        }
        if let Some(v) = model.alignment.as_deref() {
            s.align = names::stroke_align_in(v);
        }
        if let Some(v) = model.cap.as_deref() {
            s.cap = names::cap_in(v);
        }
        if let Some(v) = model.join.as_deref() {
            s.join = names::join_in(v);
        }
        if let Some(v) = model.miter_limit {
            s.miter_limit = v;
        }
        if let Some(v) = model.start.as_deref() {
            s.start = names::arrow_in(v);
        }
        if let Some(v) = model.end.as_deref() {
            s.end = names::arrow_in(v);
        }
        if let Some(v) = model.gap_color.as_deref() {
            s.gap_swatch = self.swatch_ref(v);
        }
        if let Some(t) = model.gap_tint {
            s.gap_tint = tint(Some(t)).unwrap_or(1.0);
        }
        s.overprint = model.overprint == Some(true);
        s.gap_overprint = model.gap_overprint == Some(true);
        s
    }

    fn drop_shadow_from_model(&mut self, ds: &craft_idml::model::DropShadowValues, ds_el: Option<&El>) -> DropShadow {
        let on = ds.mode.as_deref() == Some("Drop");
        let default_mode = if on && !self.indesign_creator { designcraft_color::BlendMode::Normal } else { DropShadow::default().mode };
        let def = DropShadow::default();
        let color = ds.color.as_deref().filter(|c| !c.is_empty() && *c != "n").map_or(def.color.clone(), |c| self.swatch_ref(c));
        drop_shadow_from_parts(ds, ds_el, color, default_mode)
    }

    fn has_non_default_dormant_drop_shadow(&self, ds_el: &El) -> bool {
        let wrapper = crate::xml::to_craft(&El::new("TransparencySetting").child(ds_el.clone()));
        let settings = craft_idml::model::TransparencySetting::from_el(&wrapper);
        let Some(ds_val) = settings.drop_shadow.as_ref() else {
            return false;
        };
        let def = DropShadow::default();
        let color = ds_val
            .color
            .as_deref()
            .filter(|c| !c.is_empty() && *c != "n")
            .map_or_else(|| def.color.clone(), |c| self.swatch_names.get(c).cloned().unwrap_or_default());
        let ds = drop_shadow_from_parts(ds_val, Some(ds_el), color, def.mode);
        ds.color != def.color
            || ds.opacity != def.opacity
            || ds.angle != def.angle
            || ds.distance != def.distance
            || ds.size != def.size
            || ds.spread != def.spread
            || ds.mode != def.mode
            || ds.global_light != def.global_light
            || ds.noise != def.noise
            || ds.knocked_out != def.knocked_out
            || ds.honor_other_effects != def.honor_other_effects
    }
}

/// A `GradientFeatherSetting`. The model holds two opacity stops at the ends of the gradient: the
/// first and last `OpacityGradientStop` give them; with a linear vector, their `Location`s move its
/// ends.
fn gradient_feather_in(g: &craft_idml::model::GradientFeatherValues) -> GradientFeather {
    let def = GradientFeather::default();
    let angle = finite(g.angle).unwrap_or(0.0);
    let mut stops: Vec<(f64, f64)> =
        g.stops.iter().filter_map(|s| Some((finite(s.location)?.clamp(0.0, 100.0) / 100.0, finite(s.opacity)?.clamp(0.0, 100.0) / 100.0))).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (first, last) = match (stops.first(), stops.last()) {
        (Some(&a), Some(&b)) => (a, b),
        _ => ((0.0, def.start as f64), (1.0, def.end as f64)),
    };
    let vector = match (g.start, finite(g.length)) {
        (Some([x, y]), Some(len)) if len > 0.0 => {
            let a = angle.to_radians();
            let (dx, dy) = (len * a.cos(), -len * a.sin());
            let (l0, l1) = if !g.radial && last.0 > first.0 { (first.0, last.0) } else { (0.0, 1.0) };
            Some([x + dx * l0, y + dy * l0, x + dx * l1, y + dy * l1])
        }
        _ => None,
    };
    GradientFeather { on: true, radial: g.radial, angle, start: first.1 as f32, end: last.1 as f32, vector }
}

fn drop_shadow_from_parts(
    ds: &craft_idml::model::DropShadowValues,
    ds_el: Option<&El>,
    color: String,
    default_mode: designcraft_color::BlendMode,
) -> DropShadow {
    let def = DropShadow::default();
    let on = ds.mode.as_deref() == Some("Drop");
    let (angle, distance) = match (ds.x_offset, ds.y_offset) {
        (None, None) if !on => (def.angle, def.distance),
        _ => {
            let x = ds.x_offset.unwrap_or(4.95);
            let y = ds.y_offset.unwrap_or(4.95);
            let mut angle = names_angle(x, y);
            let mut distance = x.hypot(y);
            if !on {
                if (angle - def.angle).abs() < 1e-6 {
                    angle = def.angle;
                }
                if (distance - def.distance).abs() < 1e-6 {
                    distance = def.distance;
                }
            }
            (angle, distance)
        }
    };
    let mut out = DropShadow {
        on,
        color,
        opacity: ds.opacity.map(|o| (o / 100.0) as f32).unwrap_or(def.opacity),
        angle,
        distance,
        size: ds.size.unwrap_or(def.size),
        spread: ds.spread.unwrap_or(def.spread),
        // InDesign leaves out its default, Multiply; earlier DesignCraft exports omit the
        // attribute (and write no xmp:CreatorTool) for shadows that rendered as Normal.
        mode: ds.blend_mode.as_deref().map_or(default_mode, names::blend_in),
        ..def
    };
    read_drop_shadow_extra(ds_el, &mut out);
    out
}

fn read_drop_shadow_extra(ds_el: Option<&El>, ds: &mut DropShadow) {
    let def = DropShadow::default();
    ds.global_light = ds_el.and_then(|e| e.boolean("UseGlobalLight")).unwrap_or(def.global_light);
    ds.noise = finite(ds_el.and_then(|e| e.num("Noise"))).map_or(def.noise, |n| n.clamp(0.0, 100.0));
    ds.knocked_out = ds_el.and_then(|e| e.boolean("KnockedOut")).unwrap_or(def.knocked_out);
    ds.honor_other_effects = ds_el.and_then(|e| e.boolean("HonorOtherEffects")).unwrap_or(def.honor_other_effects);
}

pub(super) fn drop_shadow_local_angle_in(levels: &[&El]) -> Option<f64> {
    levels.iter().find_map(|e| {
        e.find_all("Properties")
            .flat_map(|p| p.find_all("Label"))
            .flat_map(|l| l.find_all("KeyValuePair"))
            .find(|kv| kv.get("Key") == Some(names::DROP_SHADOW_LOCAL_ANGLE_LABEL))
            .and_then(|kv| kv.get("Value"))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|a| a.is_finite())
    })
}

fn names_angle(x: f64, y: f64) -> f64 {
    if x == 0.0 && y == 0.0 {
        return 135.0;
    }
    let a = y.atan2(-x).to_degrees();
    if a < 0.0 { a + 360.0 } else { a }
}
