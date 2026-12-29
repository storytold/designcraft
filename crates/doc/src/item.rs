//! Page items: frames (text / graphic / unassigned), paths, lines and groups.

use std::sync::Arc;

use designcraft_color::BlendMode;
use designcraft_geom::corners::CornerOptions;
use designcraft_geom::{Affine, PathData, Point, Rect};
use serde::{Deserialize, Serialize};

use crate::ids::{AssetId, ItemId, LayerId, StoryId};

mod button;
mod content;
mod effects;
mod graphic;
mod paint;
mod text_frame;
mod transparency;

pub use button::{
    ActionEntry, Button, ButtonAction, ButtonEvent, ButtonIssue, EventActions, ExportTarget, IssueReason, LegacyButtonAction, ViewZoom,
    VisibilityTarget, Zoom, button_issues,
};
pub use content::{Content, Shape};
pub use effects::{
    Bevel, DirectionalFeather, DropShadow, Effects, FeatherCorners, FeatherOptions, GlowTechnique, GradientFeather, InnerGlow, InnerShadow,
    OuterGlow, Satin,
};
pub use graphic::{
    ClippingKind, ClippingPath, ExportOptions, FieldKind, Fitting, FormField, GRAPHIC_LAYER_RENDERING_WARNING, Graphic, GraphicLayerOptions,
    ImageColor, ImageProfile, LiveCaption, MAX_CLIP_ANCHORS, MediaOptions, ObjectLiquid, media_kind, media_mime,
};
pub use paint::{
    Arrowhead, Cap, Fill, Join, MAX_DASH, MAX_DASH_ENTRIES, MAX_DASH_PERIODS, MIN_DASH, Stroke, StrokeAlign, StrokeStyleDef, StrokeType,
    path_length_bound,
};
pub use text_frame::{
    AutoSize, ColumnsKind, ContourType, DEFAULT_ALPHA_THRESHOLD, FirstBaseline, FrameBaselineGrid, FrameGridRelative, PathAlign, PathType, TextFrame,
    TextFrameOptions, TextWrap, VerticalJustification, WrapMode, WrapSide, vertical_text_xf,
};
pub use transparency::{Level, Levels, Transparency};

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: ItemId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub layer: LayerId,
    #[serde(default)]
    pub shape: Shape,
    /// Geometry in the item's inner coordinate space.
    pub path: PathData,
    /// Inner space → spread space.
    #[serde(default = "identity")]
    pub xf: Affine,
    #[serde(default)]
    pub fill: Fill,
    #[serde(default = "Stroke::none")]
    pub stroke: Stroke,
    #[serde(default)]
    pub corners: CornerOptions,
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(default)]
    pub blend: BlendMode,
    #[serde(default)]
    pub effects: Effects,
    /// The fill, stroke and text levels' own transparency, inside the object level above. Boxed
    /// to keep `Item` small: code that recurses through nested items holds one per level.
    #[serde(default, skip_serializing_if = "is_default")]
    pub levels: Box<Levels>,
    #[serde(default)]
    pub wrap: TextWrap,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub nonprinting: bool,
    #[serde(default)]
    pub object_style: String,
    #[serde(default)]
    pub content: Content,
    /// For items on a document page that override a parent-page item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<ItemId>,
    /// Script Label (for scripts and agents).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Alternative text (Object Export Options) for tagged PDF and EPUB.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt_text: String,
    /// Liquid Layout (object-based pages): pins and resize permissions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquid: Option<ObjectLiquid>,
    /// Object Export Options (beyond alt text).
    #[serde(default, skip_serializing_if = "ExportOptions::is_default")]
    pub export_options: ExportOptions,
    /// Buttons and Forms: an interactive PDF form field drawn in this frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_field: Option<FormField>,
    /// Live caption: this text frame shows `template` filled from the source object's metadata,
    /// kept current as the source changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_caption: Option<LiveCaption>,
    /// Object › Object Layer Options: layers of a placed PDF that are hidden.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pdf_hidden_layers: Vec<String>,
    /// Explicit placed-PDF visibility, including an all-on override with no hidden names.
    /// False with an empty hidden list retains the file's own settings (legacy behavior).
    #[serde(default, skip_serializing_if = "is_false")]
    pub pdf_layer_override: bool,
    /// Window › Interactive › Media: options of a placed video or sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaOptions>,
    /// Buttons and Forms: the actions of this button, or of this form field's events. `None`: not
    /// a button. An item is a button when this is set and `form_field` is not.
    #[serde(default, rename = "buttonEvents", skip_serializing_if = "Option::is_none")]
    pub button: Option<Button>,
    /// The single action files stored before events and action lists, under `"button"`. Set only
    /// on load before [`Document::migrate_legacy_buttons`](crate::Document::migrate_legacy_buttons)
    /// and on the copy the writer saves ([`Document::write_legacy_buttons`](crate::Document::write_legacy_buttons)).
    #[serde(default, rename = "button", skip_serializing_if = "Option::is_none")]
    pub legacy_button: Option<Box<LegacyButtonAction>>,
    /// Buttons, form fields and multi-state objects: hidden in interactive PDF and preview until a
    /// Show/Hide action shows it. The layout, print and non-interactive PDF still draw it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden_until_triggered: bool,
    /// Object States: a group whose children are states (named here); only `active_state` shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub active_state: usize,
    /// XML tag (Tags panel); its content is the element's content in XML export/import.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub xml_tag: String,
    /// Groups: Isolate Blending (blend modes only within the group) and Knockout Group (the
    /// group's objects don't show through each other).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub isolate: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knockout: bool,
    /// Flex Layout: this frame lays out the objects nested in it (see [`crate::flex`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flex: Option<crate::flex::FlexLayout>,
    /// The file gave this frame the content type Graphic (IDML `ContentType="GraphicType"`), whatever
    /// its object style: while it holds nothing it is a placeholder, picked by its whole area. Content ›
    /// Unassigned clears it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub graphic_type: bool,
}

fn identity() -> Affine {
    Affine::IDENTITY
}
fn one() -> f32 {
    1.0
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Item {
    pub fn has_pdf_layer_override(&self) -> bool {
        self.pdf_layer_override || !self.pdf_hidden_layers.is_empty()
    }

    pub fn new(id: ItemId, layer: LayerId, shape: Shape, path: PathData) -> Self {
        Item {
            id,
            name: String::new(),
            layer,
            shape,
            path,
            xf: Affine::IDENTITY,
            fill: Fill::none(),
            stroke: Stroke::none(),
            corners: CornerOptions::default(),
            opacity: 1.0,
            blend: BlendMode::default(),
            effects: Effects::default(),
            levels: Box::default(),
            wrap: TextWrap::default(),
            locked: false,
            hidden: false,
            nonprinting: false,
            object_style: crate::styles::NO_OBJECT_STYLE.into(),
            content: Content::Unassigned,
            overrides: None,
            label: String::new(),
            alt_text: String::new(),
            xml_tag: String::new(),
            button: None,
            legacy_button: None,
            hidden_until_triggered: false,
            pdf_hidden_layers: Vec::new(),
            pdf_layer_override: false,
            live_caption: None,
            form_field: None,
            export_options: ExportOptions::default(),
            media: None,
            liquid: None,
            states: Vec::new(),
            active_state: 0,
            isolate: false,
            knockout: false,
            flex: None,
            graphic_type: false,
        }
    }

    pub fn is_text_frame(&self) -> bool {
        matches!(self.content, Content::Text(_))
    }
    pub fn text_frame(&self) -> Option<&TextFrame> {
        match &self.content {
            Content::Text(t) => Some(t),
            _ => None,
        }
    }
    pub fn text_frame_mut(&mut self) -> Option<&mut TextFrame> {
        match &mut self.content {
            Content::Text(t) => Some(t),
            _ => None,
        }
    }
    /// Does this item, or the graphic it holds, wrap text?
    pub fn has_wrap(&self) -> bool {
        self.wrap.mode != WrapMode::None || self.graphic().is_some_and(|g| g.wrap.mode != WrapMode::None)
    }
    /// The text wrap whose outline Direct Selection, the Pen tool and automation edit: the placed
    /// graphic's when `content` prefers it and it wraps, else the item's own when it wraps (a
    /// group's own wrap is never chosen), else the graphic's. `Some(true)` names the graphic's
    /// wrap; None when neither wraps.
    pub fn wrap_edit_target(&self, content: bool) -> Option<bool> {
        let graphic = self.graphic().is_some_and(|g| g.wrap.mode != WrapMode::None);
        let own = self.wrap.mode != WrapMode::None && !self.is_group();
        if content && graphic {
            Some(true)
        } else if own {
            Some(false)
        } else {
            graphic.then_some(true)
        }
    }
    /// The wrap [`Item::wrap_edit_target`] names: the item's own or its graphic's.
    pub fn wrap_of(&self, content: bool) -> &TextWrap {
        match &self.content {
            Content::Graphic(g) if content => &g.wrap,
            _ => &self.wrap,
        }
    }
    /// Mutable [`Item::wrap_of`].
    pub fn wrap_of_mut(&mut self, content: bool) -> &mut TextWrap {
        match &mut self.content {
            Content::Graphic(g) if content => &mut g.wrap,
            _ => &mut self.wrap,
        }
    }
    pub fn graphic(&self) -> Option<&Graphic> {
        match &self.content {
            Content::Graphic(g) => Some(g),
            _ => None,
        }
    }
    pub fn children(&self) -> &[Arc<Item>] {
        match &self.content {
            Content::Group { items } => items,
            _ => &[],
        }
    }
    /// The children that show: all of them, or just the active state of a multi-state object.
    pub fn shown_children(&self) -> impl Iterator<Item = &Arc<Item>> {
        let only = (!self.states.is_empty()).then_some(self.active_state);
        self.children().iter().enumerate().filter(move |(i, _)| only.is_none_or(|a| a == *i)).map(|(_, c)| c)
    }

    pub fn children_mut(&mut self) -> Option<&mut Vec<Arc<Item>>> {
        match &mut self.content {
            Content::Group { items } => Some(items),
            _ => None,
        }
    }

    /// Inner-space bounds of the path (the frame's "geometric bounds" before transform).
    pub fn inner_bounds(&self) -> Rect {
        self.path.bounds().unwrap_or(Rect::ZERO)
    }

    /// The box a gradient feather spans, in item space: the path's bounds, or a group's visible
    /// objects' (a group has no path of its own). Only the active states contribute, including in
    /// nested groups. Walk iteratively so deeply nested documents don't exhaust the call stack.
    pub fn feather_bounds(&self) -> Rect {
        if !self.is_group() {
            return self.inner_bounds();
        }
        let mut stack: Vec<_> = self.shown_children().map(|c| (c.as_ref(), c.xf)).collect();
        let mut bounds: Option<Rect> = None;
        while let Some((it, xf)) = stack.pop() {
            if it.hidden {
                continue;
            }
            if it.is_group() {
                stack.extend(it.shown_children().map(|c| (c.as_ref(), xf * c.xf)));
            } else {
                let b = xf.transform_rect_bbox(it.inner_bounds());
                bounds = Some(bounds.map_or(b, |have| have.union(b)));
            }
        }
        bounds.unwrap_or(Rect::ZERO)
    }

    /// Spread-space geometric bounds (axis-aligned box of the transformed path; groups: union).
    /// A group (its bounds are its children's). A frame holding pasted-into items is not.
    pub fn is_group(&self) -> bool {
        self.shape == Shape::Group && matches!(self.content, Content::Group { .. })
    }

    /// Does this object (or anything in it) involve transparency (opacity, a blend mode, effects,
    /// knockout)?
    pub fn involves_transparency(&self) -> bool {
        self.is_transparent_itself() || self.children().iter().any(|c| c.involves_transparency())
    }

    /// [`Self::involves_transparency`], leaving out what is in it.
    pub fn is_transparent_itself(&self) -> bool {
        self.opacity < 1.0
            || self.blend != Default::default()
            || self.effects.any()
            || self.knockout
            || self.levels.fill.any()
            || self.levels.stroke.any()
            || self.text_level().is_some_and(Transparency::any)
            || self.graphic().is_some_and(|g| g.transparency.any())
    }

    /// The levels this item takes transparency on, in Effects panel order. `content` is a Direct
    /// Selection of the placed graphic.
    pub fn levels_available(&self, content: bool) -> &'static [Level] {
        if self.is_group() {
            &[Level::Object]
        } else if content && self.graphic().is_some() {
            &[Level::Graphic]
        } else if self.is_text_frame() {
            &[Level::Object, Level::Stroke, Level::Fill, Level::Text]
        } else {
            &[Level::Object, Level::Stroke, Level::Fill]
        }
    }

    /// The transparency of one level, or None where this item has no such level (Text on a
    /// non-text item, Graphic without a placed graphic, anything but Object on a group).
    pub fn transparency(&self, level: Level) -> Option<Transparency> {
        let group = self.is_group();
        match level {
            Level::Object => Some(Transparency { opacity: self.opacity, blend: self.blend, effects: self.effects.clone() }),
            Level::Fill if !group => Some(self.levels.fill.clone()),
            Level::Stroke if !group => Some(self.levels.stroke.clone()),
            Level::Text if self.is_text_frame() => Some(self.levels.text.clone()),
            Level::Graphic => self.graphic().map(|g| (*g.transparency).clone()),
            _ => None,
        }
    }

    /// Writes one level's transparency back; false when this item has no such level.
    pub fn set_transparency(&mut self, level: Level, t: Transparency) -> bool {
        let group = self.is_group();
        match level {
            Level::Object => {
                self.opacity = t.opacity;
                self.blend = t.blend;
                self.effects = t.effects;
            }
            Level::Fill if !group => self.levels.fill = t,
            Level::Stroke if !group => self.levels.stroke = t,
            Level::Text if self.is_text_frame() => self.levels.text = t,
            Level::Graphic => match &mut self.content {
                Content::Graphic(g) => *g.transparency = t,
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Effects on the object level or on any of its fill, stroke, text or graphic levels?
    pub fn any_effects(&self) -> bool {
        self.effects.any()
            || self.levels.fill.effects.any()
            || self.levels.stroke.effects.any()
            || self.text_level().is_some_and(|t| t.effects.any())
            || self.graphic().is_some_and(|g| g.transparency.effects.any())
    }

    /// The text level, on a text frame only: a frame whose text has left keeps none that applies.
    pub fn text_level(&self) -> Option<&Transparency> {
        self.is_text_frame().then_some(&self.levels.text)
    }

    /// A frame with items pasted into it (Edit › Paste Into): drawn clipped to its path.
    pub fn has_nested_items(&self) -> bool {
        self.shape != Shape::Group && matches!(&self.content, Content::Group { items } if !items.is_empty())
    }

    /// An empty graphic frame: a placeholder for a graphic, drawn with an X across it and picked
    /// by its whole area.
    pub fn is_empty_graphic_frame(&self) -> bool {
        self.object_style == crate::styles::BASIC_GRAPHICS_FRAME && matches!(self.content, Content::Unassigned)
    }

    /// A frame a placed or dropped graphic fills: an empty one, one holding a graphic, or one
    /// holding one graphic pasted into it (as a document from InDesign keeps a frame's image). One
    /// holding several isn't: a single graphic would replace them all.
    pub fn takes_graphic(&self) -> bool {
        match &self.content {
            Content::Unassigned | Content::Graphic(_) => true,
            Content::Group { items } => self.has_nested_items() && matches!(items.as_slice(), [c] if matches!(c.content, Content::Graphic(_))),
            _ => false,
        }
    }

    pub fn bounds(&self) -> Rect {
        self.bounds_under(Affine::IDENTITY).unwrap_or(Rect::ZERO)
    }

    /// Inner-space bounds of the item before its own transform `self.xf`: the path's bounds, or a
    /// group's children's bounds in the group's inner space.
    pub fn local_bounds(&self) -> Rect {
        if !self.is_group() {
            return self.inner_bounds();
        }
        self.children().iter().filter_map(|c| c.bounds_under(Affine::IDENTITY)).reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO)
    }

    /// Axis-aligned bounding box of [`Self::local_bounds`] under `outer * self.xf`.
    /// Its centre is `(outer * self.xf) * self.local_bounds().center()`, which stays fixed under
    /// rotation even for uneven geometry.
    pub fn transform_bounds_under(&self, outer: Affine) -> Rect {
        (outer * self.xf).transform_rect_bbox(self.local_bounds())
    }

    /// Bounds of the outline under `outer` (then this item's own transform). A group's are its
    /// children's outlines transformed by the full transform, which a rotated group's box of its
    /// children's boxes would overstate.
    pub fn bounds_under(&self, outer: Affine) -> Option<Rect> {
        let xf = outer * self.xf;
        if !self.is_group() {
            return self.path.transformed(xf).bounds();
        }
        let mut stack: Vec<(&Item, Affine)> = self.children().iter().map(|c| (c.as_ref(), xf)).collect();
        let mut acc: Option<Rect> = None;
        while let Some((it, parent)) = stack.pop() {
            let xf = parent * it.xf;
            if it.is_group() {
                stack.extend(it.children().iter().map(|c| (c.as_ref(), xf)));
            } else if let Some(b) = it.path.transformed(xf).bounds() {
                acc = Some(acc.map_or(b, |have| have.union(b)));
            }
        }
        acc
    }

    /// Visible bounds including stroke weight (approximate for inside/outside alignment).
    pub fn visible_bounds(&self) -> Rect {
        self.visible_bounds_under(Affine::IDENTITY)
    }

    /// [`Self::visible_bounds`] with the item's container transform `outer` applied, to the
    /// stroke too: a scaled group draws its members' strokes scaled.
    ///
    /// The stroke is padded by a circle-like offset (the weight times the row norms of the
    /// transform), not measured from the drawn outline, whatever the join. This is approximate
    /// where a mitre extends beyond the padding or a bevel falls short of it. For a 10 pt centred
    /// stroke on a square turned 45 degrees in a group scaled 2x, each edge gets 10 pt of padding.
    /// A mitre projects about 14.14 pt and a bevel about 7.07 pt.
    pub fn visible_bounds_under(&self, outer: Affine) -> Rect {
        let b = self.bounds_under(outer).unwrap_or(Rect::ZERO);
        if self.stroke.is_none() {
            return b;
        }
        let mut w = self.stroke_outset();
        // Arrowheads on open paths.
        if !self.path.is_closed() {
            w = w.max(self.stroke.extent() - self.stroke.weight);
        }
        // The renderer strokes in item space, so a member's own scale (undoing its group's) counts too.
        // Not under an unscaled, unturned container, where items keep the plain weight.
        let m = if outer.as_coeffs()[..4] == [1.0, 0.0, 0.0, 1.0] { outer } else { outer * self.xf };
        let [xx, yx, xy, yy, _, _] = m.as_coeffs();
        b.inflate(w * xx.hypot(xy), w * yx.hypot(yy))
    }

    /// How far a visible stroke's line reaches outside the path: half its weight centred, all of
    /// it outside, none inside or when the stroke is none. Arrowheads are not counted.
    pub fn stroke_outset(&self) -> f64 {
        if self.stroke.is_none() {
            return 0.0;
        }
        match self.stroke.align {
            StrokeAlign::Center => self.stroke.weight / 2.0,
            StrokeAlign::Inside => 0.0,
            StrokeAlign::Outside => self.stroke.weight,
        }
    }

    /// The text frame's text area (inner space): inside the part of a visible stroke that lies
    /// within the frame, then the inset, on each edge.
    pub fn text_area(&self) -> Rect {
        let r = self.inner_bounds();
        let s = self.stroke_inside();
        let inset = self.text_frame().map(|t| t.options.inset).unwrap_or([0.0; 4]).map(|v| v + s);
        Rect::new(r.x0 + inset[1], r.y0 + inset[0], (r.x1 - inset[3]).max(r.x0 + inset[1]), (r.y1 - inset[2]).max(r.y0 + inset[0]))
    }

    /// How far a visible stroke reaches inside the path: half its weight centred, all of it inside,
    /// none outside.
    pub fn stroke_inside(&self) -> f64 {
        let w = self.stroke.weight;
        if self.stroke.is_none() || !w.is_finite() {
            return 0.0;
        }
        match self.stroke.align {
            StrokeAlign::Center => w / 2.0,
            StrokeAlign::Inside => w,
            StrokeAlign::Outside => 0.0,
        }
    }

    /// Spread-space centre.
    pub fn center(&self) -> Point {
        self.bounds().center()
    }

    /// The Layers-panel label: `<rectangle>`, the first words of a text frame, the placed file name…
    pub fn default_label(&self) -> &'static str {
        match (&self.content, self.shape) {
            // A frame with items pasted into it is named by its shape, as in InDesign.
            (Content::Group { .. }, Shape::Group) => "<group>",
            (Content::Text(_), _) => "<text frame>",
            (Content::Graphic(_), _) => "<image>",
            (_, Shape::Rectangle) => "<rectangle>",
            (_, Shape::Oval) => "<ellipse>",
            (_, Shape::Polygon) => "<polygon>",
            (_, Shape::GraphicLine) => "<line>",
            (_, Shape::Path) | (_, Shape::Group) => "<path>",
        }
    }

    /// Whether the item's own geometry (path, transform, a placed graphic's size and transform)
    /// is finite. JSON has no infinity or NaN, so a document holding one can't be saved.
    pub fn geometry_is_finite(&self) -> bool {
        let pt = |p: Point| p.x.is_finite() && p.y.is_finite();
        let affine = |a: &Affine| a.as_coeffs().iter().all(|c| c.is_finite());
        let path = self.path.subpaths.iter().flat_map(|s| &s.anchors).all(|a| pt(a.p) && pt(a.h_in) && pt(a.h_out));
        let graphic = match &self.content {
            Content::Graphic(g) => g.size.0.is_finite() && g.size.1.is_finite() && affine(&g.xf),
            _ => true,
        };
        path && affine(&self.xf) && graphic
    }

    /// Visit this item and descendants (pre-order).
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Item)) {
        f(self);
        for c in self.children() {
            c.walk(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_geom::shapes;

    /// Shadows and glows saved before they had a blend mode read Normal, as they were drawn;
    /// new ones start as InDesign's: Multiply for shadows, Screen for the outer glow.
    #[test]
    fn effect_blend_modes_default_as_indesign_and_keep_old_documents() {
        let old: DropShadow =
            serde_json::from_str(r#"{"on": true, "color": "[Black]", "opacity": 0.75, "angle": 120, "distance": 7, "size": 5, "spread": 0}"#)
                .unwrap();
        assert_eq!(old.mode, BlendMode::Normal);
        let old: OuterGlow = serde_json::from_str(r#"{"on": true, "color": "[Black]", "opacity": 0.75, "size": 7, "spread": 0}"#).unwrap();
        assert_eq!(old.mode, BlendMode::Normal);
        assert_eq!(DropShadow::default().mode, BlendMode::Multiply);
        assert_eq!(InnerShadow::default().mode, BlendMode::Multiply);
        assert_eq!(OuterGlow::default().mode, BlendMode::Screen);
        let saved = serde_json::to_value(DropShadow { mode: BlendMode::Screen, ..Default::default() }).unwrap();
        assert_eq!(serde_json::from_value::<DropShadow>(saved).unwrap().mode, BlendMode::Screen, "round trip");
    }

    #[test]
    fn graphics_without_a_clipping_path_load_and_save_as_before() {
        let g = Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(3),
            size: (40.0, 30.0),
            xf: Affine::translate((5.0, 5.0)),
            clip: None,
            auto_fit: Fitting::None,
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        };
        let v = serde_json::to_value(&g).unwrap();
        assert!(v.get("layerOptions").is_none(), "legacy graphics keep their existing representation");
        assert!(v.get("clip").is_none(), "{v}");
        assert_eq!(serde_json::from_value::<Graphic>(v.clone()).unwrap(), g);
        // A clip written with only its type and path gets the default options.
        let mut v = v;
        v["clip"] = serde_json::json!({"kind": "alphaChannel", "path": {"subpaths": []}});
        let c = serde_json::from_value::<Graphic>(v).unwrap().clip.unwrap();
        assert_eq!(*c, ClippingPath::new(ClippingKind::AlphaChannel, PathData::default()));
    }

    #[test]
    fn frame_baseline_grid_saves_as_start_then_increment() {
        // A file saved before Relative To existed: the grid starts from the top of the page and
        // saves back unchanged.
        let v = serde_json::json!({"baselineGrid": [6.0, 14.0]});
        let o = serde_json::from_value::<TextFrameOptions>(v).unwrap();
        assert_eq!(o.baseline_grid, Some(FrameBaselineGrid { start: 6.0, increment: 14.0, relative_to: FrameGridRelative::TopOfPage }));
        assert_eq!(serde_json::to_value(&o).unwrap()["baselineGrid"], serde_json::json!([6.0, 14.0]));
        for r in [FrameGridRelative::TopMargin, FrameGridRelative::TopOfFrame, FrameGridRelative::TopInset] {
            let o = TextFrameOptions {
                baseline_grid: Some(FrameBaselineGrid { relative_to: r, ..FrameBaselineGrid::new(6.0, 14.0) }),
                ..Default::default()
            };
            let v = serde_json::to_value(&o).unwrap();
            assert_eq!(v["baselineGrid"], serde_json::json!([6.0, 14.0, r.name()]));
            assert_eq!(serde_json::from_value::<TextFrameOptions>(v).unwrap().baseline_grid, o.baseline_grid);
        }
        for bad in [serde_json::json!([6.0]), serde_json::json!([6.0, 14.0, "frame", 1]), serde_json::json!([6.0, 14.0, "spine"])] {
            assert!(serde_json::from_value::<TextFrameOptions>(serde_json::json!({"baselineGrid": bad})).is_err());
        }
    }

    #[test]
    fn bounds_and_text_area() {
        let mut it = Item::new(ItemId(1), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 50.0)));
        it.xf = Affine::translate((10.0, 20.0));
        assert_eq!(it.bounds(), Rect::new(10.0, 20.0, 110.0, 70.0));
        it.content = Content::Text(TextFrame { story: StoryId(2), options: TextFrameOptions { inset: [5.0, 6.0, 7.0, 8.0], ..Default::default() } });
        assert_eq!(it.text_area(), Rect::new(6.0, 5.0, 92.0, 43.0));
        it.stroke = Stroke { weight: 4.0, ..Stroke::default() };
        assert_eq!(it.visible_bounds(), Rect::new(8.0, 18.0, 112.0, 72.0));
    }

    #[test]
    fn text_area_starts_inside_the_stroke() {
        let mut it = Item::new(ItemId(1), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 50.0)));
        it.content = Content::Text(TextFrame { story: StoryId(2), options: TextFrameOptions { inset: [5.0, 6.0, 7.0, 8.0], ..Default::default() } });
        let unstroked = Rect::new(6.0, 5.0, 92.0, 43.0);
        let stroked = |align: StrokeAlign, swatch: &str| {
            let mut it = it.clone();
            it.stroke = Stroke { weight: 4.0, align, swatch: swatch.into(), ..Stroke::default() };
            it.text_area()
        };
        let black = designcraft_color::swatch::BLACK;
        // The part of the stroke inside the frame, on every edge, then the inset.
        assert_eq!(stroked(StrokeAlign::Center, black), Rect::new(8.0, 7.0, 90.0, 41.0));
        assert_eq!(stroked(StrokeAlign::Inside, black), Rect::new(10.0, 9.0, 88.0, 39.0));
        assert_eq!(stroked(StrokeAlign::Outside, black), unstroked);
        // A stroke without a colour doesn't count.
        assert_eq!(stroked(StrokeAlign::Inside, designcraft_color::swatch::NONE), unstroked);
        // Nor does a weight that isn't a number.
        it.stroke = Stroke { weight: f64::NAN, ..Stroke::default() };
        assert_eq!(it.text_area(), unstroked);
        // A stroke wider than the frame leaves no room for text.
        it.stroke = Stroke { weight: 200.0, align: StrokeAlign::Inside, ..Stroke::default() };
        let a = it.text_area();
        assert!(a.width() == 0.0 && a.height() == 0.0, "{a:?}");
    }

    #[test]
    fn group_bounds_union_children() {
        let a = Item::new(ItemId(1), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        let b = Item::new(ItemId(2), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(20.0, 20.0, 30.0, 40.0)));
        let mut g = Item::new(ItemId(3), LayerId(1), Shape::Group, PathData::default());
        g.content = Content::Group { items: vec![Arc::new(a), Arc::new(b)] };
        assert_eq!(g.bounds(), Rect::new(0.0, 0.0, 30.0, 40.0));
        let mut n = 0;
        g.walk(&mut |_| n += 1);
        assert_eq!(n, 3);
    }

    #[test]
    fn rotated_group_bounds_follow_the_children_outlines() {
        let rects = [Rect::new(0.0, 0.0, 120.0, 20.0), Rect::new(10.0, 40.0, 200.0, 70.0)];
        let child_xf = Affine::rotate(-20f64.to_radians());
        let items = rects
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mut c = Item::new(ItemId(i as u64 + 1), LayerId(1), Shape::Rectangle, shapes::rectangle(*r));
                c.xf = child_xf;
                Arc::new(c)
            })
            .collect();
        let mut g = Item::new(ItemId(9), LayerId(1), Shape::Group, PathData::default());
        g.content = Content::Group { items };
        g.xf = Affine::translate((50.0, 60.0)) * Affine::rotate(30f64.to_radians());
        let full = g.xf * child_xf;
        let corners = rects.iter().flat_map(|r| [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]).map(|(x, y)| full * Point::new(x, y));
        let want = corners.fold(None::<Rect>, |acc, p| Some(acc.map_or(Rect::from_points(p, p), |r| r.union_pt(p)))).unwrap();
        let got = g.bounds();
        for (a, b) in [(got.x0, want.x0), (got.y0, want.y0), (got.x1, want.x1), (got.y1, want.y1)] {
            assert!((a - b).abs() < 1e-9, "{got:?} != {want:?}");
        }
        // The box of the children's rotated boxes is larger.
        let boxes = rects.iter().map(|r| g.xf.transform_rect_bbox(child_xf.transform_rect_bbox(*r))).reduce(|a, b| a.union(b)).unwrap();
        assert!(boxes.height() > got.height() + 1.0);
    }

    #[test]
    fn feather_bounds_follow_visible_states_in_nested_groups() {
        let a = Item::new(ItemId(1), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(10.0, 20.0, 30.0, 40.0)));
        let mut b = a.clone();
        b.id = ItemId(2);
        b.xf = Affine::translate((500.0, 500.0));
        let mut state = Item::new(ItemId(3), LayerId(1), Shape::Group, PathData::default());
        state.content = Content::Group { items: vec![Arc::new(a), Arc::new(b)] };
        state.states = vec!["Visible".into(), "Inactive".into()];
        assert_eq!(state.feather_bounds(), Rect::new(10.0, 20.0, 30.0, 40.0));
        state.active_state = 1;
        assert_eq!(state.feather_bounds(), Rect::new(510.0, 520.0, 530.0, 540.0));
        state.active_state = 0;
        state.xf = Affine::translate((5.0, 10.0)) * Affine::scale(2.0);
        let mut hidden = state.clone();
        hidden.id = ItemId(4);
        hidden.hidden = true;
        hidden.xf = Affine::translate((-1000.0, -1000.0));
        let mut outer = Item::new(ItemId(5), LayerId(1), Shape::Group, PathData::default());
        outer.content = Content::Group { items: vec![Arc::new(state), Arc::new(hidden)] };
        assert_eq!(outer.feather_bounds(), Rect::new(25.0, 50.0, 65.0, 90.0));
    }

    #[test]
    fn transform_bounds_center_stays_fixed_on_uneven_shapes_and_groups() {
        let tri =
            PathData::single(designcraft_geom::SubPath::polyline(&[Point::new(50.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)], true));
        let mut it = Item::new(ItemId(1), LayerId(1), Shape::Path, tri);
        let c0 = it.local_bounds().center();
        assert_eq!(c0, Point::new(50.0, 50.0));
        it.xf = Affine::rotate_about(30f64.to_radians(), c0);
        // The rotated AABB centre shifts away from c0, while transform_bounds_under keeps c0.
        assert!((it.bounds().center() - c0).hypot() > 10.0);
        assert!((it.transform_bounds_under(Affine::IDENTITY).center() - c0).hypot() < 1e-9);

        let big = Item::new(ItemId(2), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 100.0, 200.0, 200.0)));
        let small = Item::new(ItemId(3), LayerId(1), Shape::Rectangle, shapes::rectangle(Rect::new(200.0, 100.0, 220.0, 120.0)));
        let mut g = Item::new(ItemId(4), LayerId(1), Shape::Group, PathData::default());
        g.content = Content::Group { items: vec![Arc::new(big), Arc::new(small)] };
        let gc0 = g.local_bounds().center();
        assert_eq!(g.local_bounds(), Rect::new(100.0, 100.0, 220.0, 200.0));
        g.xf = Affine::rotate_about(45f64.to_radians(), gc0);
        assert!((g.bounds().center() - gc0).hypot() > 5.0);
        assert!((g.transform_bounds_under(Affine::IDENTITY).center() - gc0).hypot() < 1e-9);
    }

    #[test]
    fn serde_roundtrip() {
        let mut it = Item::new(ItemId(1), LayerId(1), Shape::Oval, shapes::ellipse(Rect::new(0.0, 0.0, 10.0, 10.0)));
        it.fill = Fill::swatch("[Black]");
        it.content = Content::Text(TextFrame { story: StoryId(9), options: TextFrameOptions::default() });
        let s = serde_json::to_string(&it).unwrap();
        let back: Item = serde_json::from_str(&s).unwrap();
        assert_eq!(it, back);
    }
}
