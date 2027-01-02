use super::frame::{Prefs, text_frame_options, text_wrap};
use super::package::uri_to_path;
use super::values::tint;
use super::{
    Affine, Anchor, Arc, Asset, AssetId, Content, Corner, CornerOptions, El, Fill, Importer, Item, ItemId, OBJECT_BUILTINS, PathData, Point, Shape,
    Story, StoryId, Stroke, SubPath, TextFrame, TextFrameOptions, names, sniff_image, swatch, unescape_id,
};
use designcraft_doc::{DropShadow, Level, Transparency};

/// InDesign's corner size when a corner shape is set without an explicit radius.
const INDESIGN_CORNER_SIZE: f64 = 12.0;

/// Longest image profile name read from a package (ICC descriptions are far shorter); a longer
/// one is dropped as damaged.
const MAX_PROFILE_NAME: usize = 1024;

/// Matches any element name, so `first_start` returns the root's start tag.
#[derive(Clone, Copy)]
struct AnyTag;

impl craft_xml::Pat for AnyTag {
    fn matches(self, _: &str) -> bool {
        true
    }
}

/// The viewBox size of an SVG whose root has a viewBox but no width or height (percentages count
/// as none): such a file is placed at one viewBox unit to the point. A leading UTF-8 byte order
/// mark is skipped. Only the root's start tag is read, and a file over 16 MiB gives no size. A
/// viewBox with a value that is not a number gives no size.
fn svg_viewbox_size(data: &[u8]) -> Option<(f64, f64)> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    if data.len() > 16 << 20 || data.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'<') {
        return None;
    }
    let root = craft_xml::Options::default().first_start(data, AnyTag)?;
    if root.local() != "svg" {
        return None;
    }
    let attr = |name: &str| root.attr(name).map(ToString::to_string);
    let absolute = |name: &str| attr(name).is_some_and(|v| !v.trim().ends_with('%'));
    if absolute("width") || absolute("height") {
        return None;
    }
    let vb: Vec<f64> =
        attr("viewBox")?.split(|c: char| c.is_whitespace() || c == ',').filter(|v| !v.is_empty()).map(|v| v.parse().ok()).collect::<Option<_>>()?;
    match vb[..] {
        [_, _, w, h] if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => Some((w, h)),
        _ => None,
    }
}

impl<'r> Importer<'r> {
    pub(super) fn item(&mut self, e: &El, parent: Affine) -> Option<Item> {
        let model_item = craft_idml::model::PageItem::from_el(&crate::xml::to_craft(e))?;
        let tag = model_item.kind.name();
        let shape = match &model_item.kind {
            craft_idml::model::ItemKind::Rectangle | craft_idml::model::ItemKind::TextFrame => Shape::Rectangle,
            craft_idml::model::ItemKind::Oval => Shape::Oval,
            craft_idml::model::ItemKind::Polygon => Shape::Polygon,
            craft_idml::model::ItemKind::GraphicLine => Shape::GraphicLine,
            craft_idml::model::ItemKind::Group => Shape::Group,
            _ => {
                if let Some(s) = model_item.self_id() {
                    self.unread_item_ids.insert(s.to_string());
                }
                return None;
            }
        };
        let id = ItemId(self.alloc());
        if let Some(s) = model_item.self_id() {
            self.item_ids.insert(s.to_string(), id);
        }
        let layer = model_item.item_layer().and_then(|l| self.layer_ids.get(l)).copied().or(self.parent_layer).unwrap_or_else(|| self.layers[0].id);
        let path = path_from_model(model_item.geometry());
        let mut it = Item::new(id, layer, shape, path);
        it.xf = parent * Affine::new(model_item.item_transform());
        it.name = model_item.name().filter(|n| *n != "$ID/").unwrap_or("").to_string();
        it.locked = model_item.locked();
        it.hidden = model_item.hidden();
        it.overrides = model_item.overridden_page_item().and_then(|s| self.item_ids.get(s)).copied().filter(|i| self.is_parent_item(*i));
        it.nonprinting = model_item.nonprinting();
        it.graphic_type = tag != "Group" && e.get("ContentType") == Some("GraphicType");
        it.object_style = model_item
            .applied_object_style()
            .map(|r| {
                self.object_names
                    .get(r)
                    .cloned()
                    .unwrap_or_else(|| names::style_name_in(OBJECT_BUILTINS, &unescape_id(r.trim_start_matches("ObjectStyle/"))))
            })
            .unwrap_or_else(|| designcraft_doc::NO_OBJECT_STYLE.into());
        // Fill and stroke.
        if tag != "Group" {
            let style_chain = self.object_style_chain(e);
            let fill_elements = std::iter::once(e).chain(style_chain.iter()).map(crate::xml::to_craft).collect::<Vec<_>>();
            let fill_refs: Vec<_> = fill_elements.iter().collect();
            let fill_values = craft_idml::model::FillValues::from_elements(&fill_refs);
            if let Some(f) = fill_values.color.as_deref() {
                it.fill.swatch = self.swatch_ref(f);
            }
            if let Some(t) = fill_values.tint {
                it.fill.tint = tint(Some(t)).unwrap_or(1.0);
            }
            it.fill.overprint = fill_values.overprint == Some(true);
            if let Some(a) = model_item.gradient_fill_angle()
                && a != 0.0
            {
                it.fill.gradient_angle = Some(a);
            }
            if let (Some([x, y]), Some(len)) = (model_item.gradient_fill_start(), model_item.gradient_fill_length())
                && len > 0.0
            {
                let a = model_item.gradient_fill_angle().unwrap_or(0.0).to_radians();
                it.fill.gradient_vector = Some([x, y, x + len * a.cos(), y - len * a.sin()]);
            }
            it.stroke = self.stroke_from(e, Some(e));
            if it.stroke.weight <= 0.0 {
                it.stroke.swatch = swatch::NONE.into();
                it.stroke.weight = 1.0;
            }
            // A gradient on the stroke: its angle, or the Gradient Swatch tool's vector.
            if let Some(a) = model_item.gradient_stroke_angle()
                && a != 0.0
            {
                it.stroke.gradient_angle = Some(a);
            }
            if let (Some([x, y]), Some(len)) = (model_item.gradient_stroke_start(), model_item.gradient_stroke_length())
                && len > 0.0
            {
                let a = model_item.gradient_stroke_angle().unwrap_or(0.0).to_radians();
                it.stroke.gradient_vector = Some([x, y, x + len * a.cos(), y - len * a.sin()]);
            }
        }
        // Corners: each corner's shape and radius come from the item, then its object style chain;
        // at each level a per-corner attribute wins over the legacy all-corners one.
        if tag != "Group" {
            let style_chain = self.object_style_chain(e);
            let levels: Vec<&El> = std::iter::once(e).chain(style_chain.iter()).collect();
            let corner_option = |n: &str| levels.iter().find_map(|s| craft_idml::model::Values::of(&crate::xml::to_craft(s)).corner_values(n).option);
            let corner_radius = |n: &str| levels.iter().find_map(|s| craft_idml::model::Values::of(&crate::xml::to_craft(s)).corner_values(n).radius);
            let mut corners = CornerOptions::default();
            for (i, n) in crate::export::corner_names(&it.path).iter().enumerate() {
                let shape = corner_option(n).as_deref().map(names::corner_in).unwrap_or_default();
                let size = corner_radius(n).unwrap_or(INDESIGN_CORNER_SIZE);
                corners.corners[i] = Corner { shape, size };
            }
            if !corners.is_none() {
                it.corners = corners;
            }
        }
        // Transparency: the object level, and a group's Isolate Blending and Knockout Group.
        if let Some(t) = self.with_style(e, "TransparencySetting") {
            self.read_object_transparency(e, &t, tag == "Group", &mut it);
        }
        // Text wrap.
        if let Some(w) = self.with_style(e, "TextWrapPreference") {
            let mut tw = text_wrap(&w);
            if let Some(pg) = w.prop_el("PathGeometry") {
                match wrap_path_of(pg) {
                    Ok(p) => tw.path = Some(Box::new(p)),
                    Err(why) => log::warn!("IDML: custom text wrap boundary of {} dropped: {why}", model_item.self_id().unwrap_or("an item")),
                }
            }
            // A user-modified path without a stored boundary is not a user-modified path.
            tw.user_modified &= tw.path.is_some();
            it.wrap = tw;
        }
        // Object Export Options: alt text, and whether the item is decorative (from the item, then
        // its object style).
        if let Some(x) = self.with_style(e, "ObjectExportOption") {
            self.object_export_option(&x, &mut it, model_item.self_id().unwrap_or("an item"));
        }
        // Type on a path: a TextPath child holds the story. It may sit on a plain
        // path (Polygon/GraphicLine) or on an item the converter wrote as a TextFrame, whose
        // own ParentStory is then an empty story (#3522). The TextPath's story and path options
        // are set as the item's content here; for a TextFrame, read_content then replaces them
        // when the frame's own ParentStory has text.
        if let Some(tp) = model_item.text_path() {
            let story_self = tp.parent_story().unwrap_or("n").to_string();
            if let Some(story) = self.story_ids.get(&story_self).copied() {
                let align = self.path_align(tp.alignment(), model_item.self_id().unwrap_or("an item"));
                let options = TextFrameOptions {
                    path: Some(designcraft_doc::PathType {
                        start: tp.start_bracket().unwrap_or(0.0).max(0.0),
                        // At (or past) the path's length it is the path's end: no end bracket.
                        end: tp
                            .end_bracket()
                            .filter(|e| e.is_finite() && *e >= 0.0)
                            .filter(|e| *e < designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), false).length() - 0.01),
                        flip: tp.flipped(),
                        align,
                    }),
                    ..Default::default()
                };
                it.content = Content::Text(TextFrame { story, options });
                // A plain path (Polygon/GraphicLine) never reaches the TextFrame arm of
                // read_content, so its thread is pushed here. A TextFrame is threaded there,
                // once it is known which story it keeps.
                if tag != "TextFrame" {
                    self.ctx.threads.push((
                        id,
                        story_self,
                        model_item.previous_text_frame().unwrap_or("n").to_string(),
                        model_item.next_text_frame().unwrap_or("n").to_string(),
                    ));
                }
            }
        }
        self.read_content(e, &model_item, tag, id, &mut it);
        self.read_levels(e, &model_item, &mut it);
        // A text frame drawn as a slightly slanted rectangle carries the slant in its transform:
        // its text is set in the rectangle and slants with the frame, instead of being cut by
        // the sloped edges as in a shaped frame (#2615).
        // Skip unslanting for path-text frames (TextPath): their glyphs follow the path, not a
        // sheared rectangle.
        if tag == "TextFrame"
            && let Some(tf) = it.text_frame_mut()
            && tf.options.path.is_none()
            && let Some((rect, slant)) = unslant_text_frame_path(&it.path)
        {
            let back = slant.inverse();
            it.path = rect;
            it.xf *= slant;
            if let Some(p) = &mut it.wrap.path {
                p.transform(back);
            }
            // Explicit gradient vectors are in the inner space too, so they move with the path. A
            // linear gradient's colour is its parameter along the axis, which the slant changes
            // for points off the axis, so its axis is compensated; a radial vector is a centre
            // and a radius point, so both just move back.
            let linear = |name: &str| {
                designcraft_color::swatch::resolve_gradient(&self.swatches, name).is_some_and(|g| g.kind == designcraft_color::GradientKind::Linear)
            };
            if let Some(v) = it.fill.gradient_vector {
                it.fill.gradient_vector = Some(unslant_gradient_vector(v, back, linear(&it.fill.swatch)));
            }
            if let Some(v) = it.stroke.gradient_vector {
                it.stroke.gradient_vector = Some(unslant_gradient_vector(v, back, linear(&it.stroke.swatch)));
            }
        }
        Some(it)
    }

    /// The stroke, fill and text levels of `it`, whose content is read: `StrokeTransparencySetting`,
    /// `FillTransparencySetting` and `ContentTransparencySetting`, each over the item's object style
    /// chain. A graphic frame's `ContentTransparencySetting` is its graphic's level when the
    /// graphic element has no `TransparencySetting` of its own.
    // Kept out of the item reader: its settings are large, and nested items recurse through it.
    #[inline(never)]
    fn read_object_transparency(&mut self, e: &El, t: &El, group: bool, it: &mut Item) {
        let current = it.transparency(Level::Object).unwrap_or_default();
        let before = current.effects.drop_shadow.clone();
        let mut object = self.transparency_in(t, current);
        self.settle_drop_shadow(e, t, before, &mut object.effects.drop_shadow);
        it.set_transparency(Level::Object, object);
        if group {
            let flags = craft_idml::model::BlendingGroup::from_el(&crate::xml::to_craft(t));
            it.isolate = flags.isolate_blending.unwrap_or(false);
            it.knockout = flags.knockout_group.unwrap_or(false);
        }
    }

    /// Object-level drop shadow fix-ups: a dormant shadow that only `[None]` supplies is not the
    /// item's own, so `before` stays; a shadow whose offsets can't carry its local angle takes it
    /// from the label.
    #[inline(never)]
    fn settle_drop_shadow(&self, e: &El, t: &El, before: DropShadow, ds: &mut DropShadow) {
        let style_chain = self.object_style_chain(e);
        if !ds.on {
            let has_own = e.find("TransparencySetting").and_then(|ts| ts.find("DropShadowSetting")).is_some();
            let has_non_none_style = style_chain.iter().any(|s| {
                s.get("Self") != Some("ObjectStyle/$ID/[None]")
                    && s.find("ObjectStyleObjectEffectsCategorySettings").and_then(|c| c.boolean("EnableDropShadow")) != Some(false)
                    && s.find("TransparencySetting").and_then(|ts| ts.find("DropShadowSetting")).is_some()
            });
            if !has_own && !has_non_none_style {
                *ds = before;
            }
        }
        if ds.global_light || ds.distance.abs() <= 1e-6 {
            let inherit_style_shadow = style_chain
                .iter()
                .find_map(|s| s.find("ObjectStyleObjectEffectsCategorySettings").and_then(|c| c.boolean("EnableDropShadow")))
                .unwrap_or(true);
            let levels: Vec<&El> = if inherit_style_shadow { std::iter::once(e).chain(style_chain.iter()).collect() } else { vec![e] };
            if let Some(angle) = super::object_style::drop_shadow_local_angle_in(&levels) {
                ds.angle = angle;
            } else {
                self.keep_offset_angle(t, ds);
            }
        }
    }

    /// A package with no `GlobalLightAngle` can't say where global light comes from, so a shadow
    /// whose offsets point elsewhere than the document default keeps their angle as its own.
    fn keep_offset_angle(&self, t: &El, ds: &mut DropShadow) {
        if ds.global_light
            && !self.has_global_light_angle
            && t.find("DropShadowSetting").is_some_and(|d| d.get("XOffset").is_some() || d.get("YOffset").is_some())
            && (ds.angle - self.settings.global_light).abs() > 1e-3
        {
            ds.global_light = false;
        }
    }

    #[inline(never)]
    fn read_levels(&mut self, e: &El, model_item: &craft_idml::model::PageItem, it: &mut Item) {
        let levels =
            [("StrokeTransparencySetting", Level::Stroke), ("FillTransparencySetting", Level::Fill), ("ContentTransparencySetting", Level::Text)];
        for (name, level) in levels {
            // Most files set none of them: skip merging the style chain for nothing.
            if e.find(name).is_none() && !self.object_els.values().any(|s| s.find(name).is_some()) {
                continue;
            }
            let Some(t) = self.with_style(e, name) else { continue };
            let (level, unread) = match (level, &it.content) {
                (Level::Text, Content::Graphic(_)) => {
                    let own = model_item.graphics().next().is_some_and(|g| crate::xml::from_craft(g.to_el()).find("TransparencySetting").is_some());
                    (Level::Graphic, own.then_some("the graphic in the frame has its own TransparencySetting"))
                }
                (level, _) => (level, None),
            };
            let current = it.transparency(level).filter(|_| unread.is_none());
            let mut read = self.transparency_in(&t, current.clone().unwrap_or_default());
            self.keep_offset_angle(&t, &mut read.effects.drop_shadow);
            if current.is_none() {
                if !read.is_default() {
                    let why = unread.unwrap_or("the object has no such part");
                    let w = format!("{name} of {} is not read: {why}", model_item.self_id().unwrap_or("an item"));
                    self.warnings.push(w);
                }
                continue;
            }
            it.set_transparency(level, read);
        }
    }

    /// One level's opacity, blend mode and effects from its IDML element (`TransparencySetting`,
    /// `FillTransparencySetting`, ...) over `t`. An opacity outside 0–100 % is clamped; one that
    /// isn't a finite number is left out.
    fn transparency_in(&mut self, el: &El, mut t: Transparency) -> Transparency {
        let settings = craft_idml::model::TransparencySetting::from_el(&crate::xml::to_craft(el));
        if let Some(o) = settings.opacity.filter(|o| o.is_finite()) {
            t.opacity = (o / 100.0).clamp(0.0, 1.0) as f32;
        }
        if let Some(m) = settings.blend_mode.as_deref() {
            t.blend = names::blend_in(m);
        }
        self.effects_from_model(&settings, el, &mut t.effects);
        t
    }

    /// The alignment of type on a path from a `TextPath`'s `TextAlignment`. A missing value is the
    /// baseline; an unknown one is the baseline too, with a warning naming the item.
    fn path_align(&mut self, value: Option<&str>, who: &str) -> designcraft_doc::PathAlign {
        let Some(v) = value else {
            return designcraft_doc::PathAlign::Baseline;
        };
        names::path_align_in(v).unwrap_or_else(|| {
            self.warnings.push(format!("{who}: type on a path has an unknown alignment ({v}); it is set to the baseline"));
            designcraft_doc::PathAlign::Baseline
        })
    }

    /// Alt text and decoration from an `ObjectExportOption`, as InDesign writes them. Typed-in
    /// alt text (`SourceCustom`) is read; a decorative image (`SourceDecorativeImage`, or an
    /// artifact in tagged PDF) is an artifact with none. InDesign works out alt text from an image's
    /// XMP metadata when it exports, which DesignCraft doesn't: such an item gets none, and a
    /// warning says so. `SourceXMLStructure`, InDesign's default, is no alt text of its own.
    fn object_export_option(&mut self, x: &El, it: &mut Item, who: &str) {
        let source = x.get("AltTextSourceType").unwrap_or_default();
        let decorative = source == "SourceDecorativeImage" || x.get("ApplyTagType") == Some("TagArtifact");
        if decorative {
            it.export_options.artifact = true;
        }
        match source {
            "SourceCustom" => {
                if let Some(text) = idml_string(x.get("CustomAltText")) {
                    it.alt_text = text.to_string();
                }
            }
            "SourceXMPTitle" | "SourceXMPDescription" | "SourceXMPHeadline" | "SourceXMPOther" if !decorative => {
                self.warnings.push(format!(
                    "{who}: alt text from the image's metadata ({source}) is not read; it has none (Object › Object Export Options… sets it)"
                ));
            }
            _ => {}
        }
    }

    fn read_content(&mut self, e: &El, model_item: &craft_idml::model::PageItem, tag: &str, id: ItemId, item: &mut Item) {
        match tag {
            "TextFrame" => {
                // Options the frame doesn't set come from its object style chain.
                let style_chain = self.object_style_chain(e);
                let prefs: Vec<&El> = std::iter::once(e).chain(style_chain.iter()).filter_map(|s| s.find("TextFramePreference")).collect();
                let mut options = text_frame_options(&prefs);
                // `prefs` borrows the object styles, so the rule colour's swatch is resolved after it.
                if let Some(r) = Prefs(&prefs).prop("ColumnRuleStrokeColor") {
                    options.column_rule_color = self.swatch_ref(&r);
                }
                if let Some(g) = self.with_style(e, "BaselineFrameGridOption") {
                    let grid = craft_idml::model::BaselineFrameGridOption::from_el(&crate::xml::to_craft(&g));
                    if grid.use_custom {
                        options.baseline_grid = Some(designcraft_doc::FrameBaselineGrid {
                            start: grid.start,
                            increment: grid.increment,
                            relative_to: match grid.relative_to {
                                craft_idml::model::BaselineFrameGridRelative::TopMargin => designcraft_doc::FrameGridRelative::TopMargin,
                                craft_idml::model::BaselineFrameGridRelative::TopOfFrame => designcraft_doc::FrameGridRelative::TopOfFrame,
                                craft_idml::model::BaselineFrameGridRelative::TopInset => designcraft_doc::FrameGridRelative::TopInset,
                                craft_idml::model::BaselineFrameGridRelative::TopOfPage => designcraft_doc::FrameGridRelative::TopOfPage,
                            },
                        });
                    }
                }
                // Type on a path: the TextPath child (read above) set the story and path
                // options. Use them only if the frame's own ParentStory is empty; if both have
                // text, keep the body story (and its thread) and warn about the path text.
                let mut use_path_story = false;
                let mut path_from_textpath = None;
                let mut story_self = model_item.parent_story().unwrap_or("n").to_string();
                let textpath_story_self = model_item.text_path().map(|tp| tp.parent_story().unwrap_or("n").to_string());
                if let Content::Text(tf) = &mut item.content
                    && tf.options.path.is_some()
                {
                    // Whether the frame's own story has text comes from the story nodes read
                    // before any story is parsed, so it doesn't depend on parse order (an anchored
                    // frame is read while its host story is parsed, before a later story is).
                    let frame_story_has_text = self.story_ids.get(&story_self).is_some_and(|sid| self.stories_with_text.contains(sid));
                    let different_stories = textpath_story_self.as_ref().is_some_and(|tps| tps != &story_self);
                    if !frame_story_has_text {
                        use_path_story = true;
                    } else if different_stories {
                        self.warnings.push(format!(
                            "IDML: TextFrame {} has both body text and type on path; keeping body text and dropping path text",
                            model_item.self_id().unwrap_or("an item")
                        ));
                    }
                    path_from_textpath = tf.options.path.take();
                }
                if use_path_story {
                    // The frame takes the TextPath's story: its own empty story is left without a
                    // frame, and dropped after threading.
                    if let Some(&own) = self.story_ids.get(&story_self) {
                        self.superseded_stories.push(own);
                    }
                    let path_story_self = textpath_story_self.clone().unwrap_or(story_self);
                    if let Some(tf) = item.text_frame_mut() {
                        tf.options = TextFrameOptions { path: path_from_textpath, ..options };
                    }
                    self.ctx.threads.push((
                        id,
                        path_story_self,
                        model_item.previous_text_frame().unwrap_or("n").to_string(),
                        model_item.next_text_frame().unwrap_or("n").to_string(),
                    ));
                    return;
                }
                let story = match self.story_ids.get(&story_self) {
                    Some(s) => *s,
                    None => {
                        let sid = StoryId(self.alloc());
                        self.stories.insert(sid, Story::new(sid));
                        // Threaded by this key (an anchored frame isn't on a spread to find it by).
                        story_self = format!("#orphan{}", sid.0);
                        self.story_ids.insert(story_self.clone(), sid);
                        sid
                    }
                };
                // When body text wins over a DIFFERENT path story, path options should NOT be kept.
                // If it's the SAME story (text on path), keep the path options.
                let same_story = textpath_story_self.as_ref().map(|tps| tps == &story_self).unwrap_or(false);
                let path = if same_story { path_from_textpath } else { None };
                item.content = Content::Text(TextFrame { story, options: TextFrameOptions { path, ..options } });
                self.ctx.threads.push((
                    id,
                    story_self,
                    model_item.previous_text_frame().unwrap_or("n").to_string(),
                    model_item.next_text_frame().unwrap_or("n").to_string(),
                ));
            }
            "Group" => {
                let mut kids = Vec::new();
                let outer = self.parent_layer.replace(item.layer);
                for child in model_item.items() {
                    let child = crate::xml::from_craft(child.to_el());
                    if let Some(k) = self.item(&child, Affine::IDENTITY) {
                        kids.push(Arc::new(k));
                    }
                }
                self.parent_layer = outer;
                item.content = Content::Group { items: kids };
                item.fill = Fill::none();
                item.stroke = Stroke::none();
            }
            _ => {
                if let Some(graphic) = model_item.graphics().next() {
                    let graphic_xml = crate::xml::from_craft(graphic.to_el());
                    item.content = self.graphic(&graphic_xml, graphic);
                    let fill = self.image_fill(graphic);
                    if let Content::Graphic(gr) = &mut item.content {
                        gr.fill = fill;
                    }
                    if let (Some(ff), Content::Graphic(gr)) = (self.with_style(e, "FrameFittingOption"), &mut item.content) {
                        let fitting = craft_idml::model::FrameFittingOption::from_el(&crate::xml::to_craft(&ff));
                        gr.crop = fitting.crop.map(|v| v.unwrap_or(0.0));
                        gr.fit_align = fitting.alignment.as_deref().map_or(4, names::anchor_in);
                        if fitting.auto_fit {
                            gr.auto_fit =
                                fitting.fitting_on_empty_frame.as_deref().map_or(designcraft_doc::Fitting::FillProportionally, names::fitting_in);
                            if gr.auto_fit == designcraft_doc::Fitting::None {
                                gr.auto_fit = designcraft_doc::Fitting::FillProportionally;
                            }
                        }
                    }
                } else {
                    // Page items pasted into this frame (Paste Into).
                    let outer = self.parent_layer.replace(item.layer);
                    // A plain loop: this recurses, and iterator adapters cost a debug build
                    // several frames, each holding an `Item`, per level.
                    let mut kids = Vec::new();
                    for c in e.elements().filter(|c| matches!(c.local(), "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "Group" | "TextFrame")) {
                        if let Some(k) = self.item(c, Affine::IDENTITY) {
                            kids.push(Arc::new(k));
                        }
                    }
                    self.parent_layer = outer;
                    if !kids.is_empty() {
                        item.content = Content::Group { items: kids };
                    }
                }
            }
        }
    }

    /// The swatch applied to a placed image (`FillColor`, `FillTint`): it colours a greyscale or
    /// bitmap image. Black at 100% is how InDesign writes an image nobody coloured: no swatch.
    fn image_fill(&mut self, graphic: &craft_idml::model::Graphic) -> Fill {
        let Some(r) = graphic.fill_color() else { return Fill::none() };
        let swatch = self.swatch_ref(r);
        let tint = tint(graphic.fill_tint()).unwrap_or(1.0);
        if swatch == swatch::BLACK && tint >= 1.0 {
            return Fill::none();
        }
        Fill { swatch, tint, ..Fill::none() }
    }

    /// Object › Image Color Settings of a placed raster image: its `ImageRenderingIntent` and
    /// its `<Properties><Profile>`. `UseColorSettings` is the document's image intent; `$ID/None`,
    /// an empty or no profile is no profile setting, `$ID/Embedded` the file's own profile and any
    /// other value a profile by name. `None` when the image sets neither, or only `$ID/Embedded`
    /// (which is what no setting reads).
    fn image_color(&mut self, g: &El) -> Option<designcraft_doc::ImageColor> {
        use designcraft_color::cms::Intent;
        use designcraft_doc::{ImageColor, ImageProfile};
        let id = g.get("Self").unwrap_or("(unnamed)");
        let intent = match g.get("ImageRenderingIntent").map(str::trim) {
            None | Some("UseColorSettings") => None,
            Some("Perceptual") => Some(Intent::Perceptual),
            Some("Saturation") => Some(Intent::Saturation),
            Some("RelativeColorimetric") => Some(Intent::RelativeColorimetric),
            Some("AbsoluteColorimetric") => Some(Intent::AbsoluteColorimetric),
            Some(_) => {
                self.warnings.push(format!("graphic {id}: unknown ImageRenderingIntent; the document's image intent applies"));
                None
            }
        };
        let name = g.prop_el("Profile").map(El::text_content);
        let profile = match name.as_deref().map(str::trim) {
            None | Some("" | "$ID/None") => None,
            Some("$ID/Embedded") => Some(ImageProfile::Embedded),
            Some(n) if n.chars().count() > MAX_PROFILE_NAME || n.chars().any(char::is_control) => {
                self.warnings.push(format!("graphic {id}: image profile name is too long or has control characters; it is dropped"));
                None
            }
            Some(n) => Some(ImageProfile::Named(n.to_string())),
        };
        // With an intent but no profile setting the profile is `Embedded`: like no setting, it
        // reads the file's own profile when it has a usable one and the document's otherwise.
        // `Embedded` without an intent of its own is no setting.
        match (profile, intent) {
            (None | Some(ImageProfile::Embedded), None) => None,
            (profile, intent) => Some(ImageColor { profile: profile.unwrap_or(ImageProfile::Embedded), intent }),
        }
    }

    fn graphic(&mut self, g: &El, model: &craft_idml::model::Graphic) -> Content {
        let layer_options = model.layer_options().map(|options| {
            Box::new(designcraft_doc::GraphicLayerOptions {
                attributes: options.attributes.into_iter().collect(),
                layers: options.layers.into_iter().map(IntoIterator::into_iter).map(Iterator::collect).collect(),
                parents: options.parents,
            })
        });
        if layer_options.as_deref().is_some_and(designcraft_doc::GraphicLayerOptions::has_visibility_overrides) {
            self.warnings.push(format!("graphic {}: {}", model.self_id().unwrap_or("(unnamed)"), designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING));
        }
        let gxf = Affine::new(model.item_transform());
        let [l, t, r, b] = model.bounds();
        let size = ((r - l).abs(), (b - t).abs());
        let wrap_el =
            if model.applied_object_style().is_some() { self.with_style(g, "TextWrapPreference") } else { g.find("TextWrapPreference").cloned() };
        let mut wrap = wrap_el.as_ref().map(text_wrap).unwrap_or_default();
        // The boundary InDesign stored (a contour it traced from the graphic's pixels or clipping
        // path, which a missing link leaves nothing to trace) is in the graphic's own space, and
        // stays there: the graphic's transform is applied where the wrap is composed, so whatever
        // moves or scales the graphic moves the boundary with it.
        if let Some(pg) = wrap_el.as_ref().and_then(|w| w.prop_el("PathGeometry")) {
            match wrap_path_of(pg) {
                Ok(p) => wrap.path = Some(Box::new(p.transformed(Affine::translate((-l, -t))))),
                Err(why) => log::warn!("IDML: custom text wrap boundary of {} dropped: {why}", model.self_id().unwrap_or("a graphic")),
            }
        }
        wrap.user_modified &= wrap.path.is_some();
        let clip = clipping_path(g, Affine::translate((-l, -t)));
        // The graphic level, set on the placed graphic (Direct Selection), over the graphic's own
        // object style when it names one.
        let transparency_el =
            if model.applied_object_style().is_some() { self.with_style(g, "TransparencySetting") } else { g.find("TransparencySetting").cloned() };
        let transparency = transparency_el
            .map(|el| {
                let mut transparency = self.transparency_in(&el, Transparency::default());
                self.keep_offset_angle(&el, &mut transparency.effects.drop_shadow);
                transparency
            })
            .unwrap_or_default();
        let uri = model.link().and_then(|link| link.uri()).map(uri_to_path);
        let color = if g.local() == "Image" { self.image_color(g) } else { None };
        let graphic = |asset, size| {
            Content::Graphic(designcraft_doc::Graphic {
                transparency: Box::new(transparency.clone()),
                layer_options: layer_options.clone(),
                asset,
                size,
                xf: gxf * Affine::translate((l, t)),
                clip: clip.clone(),
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                // A wrap set on the placed graphic (Direct Selection) is stored on the graphic element,
                // over the graphic's own object style when it names one.
                wrap,
                fill: Default::default(),
                color: color.clone(),
            })
        };
        let mut data = model.contents().unwrap_or_default();
        // An embedded WMF (a screenshot pasted from the Windows clipboard) is drawn as the bitmap
        // it holds: nothing else reads WMF.
        if designcraft_images::is_wmf(&data) {
            let id = model.self_id().unwrap_or("(unnamed)");
            match designcraft_images::wmf_bitmap(&data) {
                Some(bitmap) => {
                    if bitmap.partial {
                        self.warnings.push(format!("graphic {id}: only one bitmap of the embedded WMF is shown; the rest of its drawing is dropped"));
                    }
                    data = bitmap.file;
                }
                None => self.warnings.push(format!("graphic {id}: embedded WMF draws no bitmap that can be shown")),
            }
        }
        let pdf_attribute = model.pdf_attribute();
        let page = pdf_attribute.as_ref().map(craft_idml::model::PdfAttribute::page_index).unwrap_or(0);
        // Where the box sits on the page needs the PDF parsed: the engine finds it after import.
        let pdf_crop =
            pdf_attribute.as_ref().and_then(craft_idml::model::PdfAttribute::crop).map_or(designcraft_doc::PdfCrop::Crop, names::pdf_crop_in);
        // A Bounding Box crop's `GraphicBounds` are the box InDesign measured, in the page's user
        // space: drawing takes them for the box when they still fit the file.
        let content_crop = matches!(pdf_crop, designcraft_doc::PdfCrop::ContentVisible | designcraft_doc::PdfCrop::ContentAll);
        let pdf_recorded_box = Some([l, t, r, b]).filter(|v| content_crop && v.iter().all(|x| x.is_finite()) && r > l && b > t);
        let mut read_from = None;
        if data.is_empty()
            && let Some(p) = &uri
        {
            // Every placement of a linked file with one page and crop (and recorded box) shares
            // one asset; read the file once.
            let key = (p.clone(), page, pdf_crop, pdf_recorded_box.map(|b| b.map(f64::to_bits)));
            if let Some(&(id, svg_size)) = self.linked_assets.get(&key) {
                return graphic(id, svg_size.unwrap_or(size));
            }
            if let Some(d) = (self.read_link)(p) {
                data = d;
                read_from = Some(key);
            }
        }
        // A linked file that can't be read shows the document's preview of it, if it has one. The
        // preview only stands in for the file: format and pixel size still describe the link.
        let stored_preview = model.self_id().and_then(|s| self.previews.get(s));
        let preview = if data.is_empty() { stored_preview } else { None };
        // A file that was read keeps the document's preview of it as the proxy drawn while the
        // file can't be read; the engine makes one from the bytes when there is none.
        let proxy = read_from.as_ref().and(stored_preview).and_then(|p| {
            let (mime, px) = sniff_image(p);
            Some(designcraft_doc::Proxy { mime: mime?.to_string(), pixels: px?, data: designcraft_doc::AssetData::embedded(Arc::clone(p)) })
        });
        // InDesign draws a viewBox-only SVG at one unit to the point: its GraphicBounds are the
        // art's bounds, which can overhang the viewBox, so they must not size the viewBox.
        let svg_size = svg_viewbox_size(&data);
        let size = svg_size.unwrap_or(size);
        let (mime, px) = if preview.is_some() { (None, None) } else { sniff_image(&data) };
        let mime = mime.map(str::to_string).unwrap_or_else(|| model.fallback_mime().to_owned());
        let pixels = px.or_else(|| {
            let ppi = model.actual_ppi()?;
            (size.0 > 0.0).then(|| ((size.0 * ppi[0] / 72.0).round() as u32, (size.1 * ppi[1] / 72.0).round() as u32))
        });
        let name =
            uri.as_deref().and_then(|p| p.rsplit(['/', '\\']).next()).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| "image".into());
        let fresh = AssetId(self.alloc());
        let link_path = uri.filter(|p| p.contains('/') || p.contains('\\'));
        let mut asset = Asset {
            page,
            id: fresh,
            name,
            mime,
            link: link_path,
            data: designcraft_doc::AssetData::embedded(preview.cloned().unwrap_or_else(|| Arc::new(data))),
            pixels,
            pdf_crop,
            pdf_recorded_box,
            proxy,
            ..Default::default()
        };
        if let Some((link, _, _, _)) = &read_from {
            (self.link_asset)(link, &mut asset);
        }
        let id = self.asset_index.insert_asset(&mut self.assets, asset);
        if let Some(key) = read_from {
            self.linked_assets.insert(key, (id, svg_size));
        }
        graphic(id, size)
    }
}

/// A graphic's `ClippingPathSettings` with its saved geometry, moved into graphic space by
/// `to_graphic`. `None` for type None, an unknown type, or no geometry (the outline is never
/// traced here).
fn clipping_path(g: &El, to_graphic: Affine) -> Option<Arc<designcraft_doc::ClippingPath>> {
    let settings = craft_idml::model::ClippingPathValues::from_graphic(&crate::xml::to_craft(g), designcraft_doc::MAX_CLIP_ANCHORS)?;
    let kind = names::clipping_kind_in(settings.clipping_type.as_deref().unwrap_or("None"))?;
    let mut path = path_from_model(settings.geometry);
    path.subpaths.retain(|sp| sp.anchors.len() > 1 && sp.anchors.iter().all(|a| a.p.is_finite() && a.h_in.is_finite() && a.h_out.is_finite()));
    if path.is_empty() {
        return None;
    }
    path.transform(to_graphic);
    let mut c = designcraft_doc::ClippingPath::new(kind, path);
    c.invert = settings.invert.unwrap_or(false);
    c.include_inside_edges = settings.include_inside_edges.unwrap_or(false);
    c.restrict_to_frame = settings.restrict_to_frame.unwrap_or(false);
    c.use_high_resolution = settings.use_high_resolution.unwrap_or(true);
    c.threshold = settings.threshold.unwrap_or(c.threshold).clamp(0.0, 255.0);
    c.tolerance = settings.tolerance.unwrap_or(c.tolerance).clamp(0.0, 10.0);
    c.inset = settings.inset.unwrap_or(0.0);
    c.source_name = settings.source_name.filter(|name| name != "$ID/").unwrap_or_default();
    c.source_index = settings.index.map_or(-1, |value| value.clamp(-1.0, i32::MAX as f64) as i32);
    Some(Arc::new(c))
}

/// Largest slope (1 in 20, about 3°) of a slanted rectangle's edges that [`unslant_text_frame_path`]
/// moves into the transform; a frame slanted more stays a shaped frame.
const MAX_FRAME_SLANT: f64 = 0.05;

/// For a text frame path that is one closed parallelogram of four corner points, each edge within
/// [`MAX_FRAME_SLANT`] of horizontal or vertical but not all axis-aligned: the axis-aligned
/// rectangle with the same centre, width and height (anchors in the same order), and the slant
/// that maps it onto the path. None for any other path.
fn unslant_text_frame_path(path: &PathData) -> Option<(PathData, Affine)> {
    let [sp] = path.subpaths.as_slice() else { return None };
    let [p0, p1, p2, p3] = sp.anchors.as_slice() else { return None };
    let pts = [p0, p1, p2, p3];
    if !sp.closed || pts.iter().any(|a| a.h_in != a.p || a.h_out != a.p || !(a.p.x.is_finite() && a.p.y.is_finite())) {
        return None;
    }
    let (e1, e2) = (p1.p - p0.p, p3.p - p0.p);
    // A parallelogram: the fourth corner is where the two edges from the first one lead.
    let size = e1.hypot().max(e2.hypot());
    if !size.is_finite() || ((p0.p + e1 + e2) - p2.p).hypot() > size * 1e-9 {
        return None;
    }
    let (h, v) = if e1.x.abs() >= e1.y.abs() { (e1, e2) } else { (e2, e1) };
    // Edge directions with positive width and height.
    let h = if h.x < 0.0 { -h } else { h };
    let v = if v.y < 0.0 { -v } else { v };
    let (w, ht) = (h.x, v.y);
    let (sy, sx) = (h.y / w, v.x / ht);
    if !(w > 0.0 && ht > 0.0 && sy.abs() <= MAX_FRAME_SLANT && sx.abs() <= MAX_FRAME_SLANT) || (sy == 0.0 && sx == 0.0) {
        return None;
    }
    let c = p0.p.midpoint(p2.p).to_vec2();
    let slant = Affine::translate(c) * Affine::new([1.0, sy, sx, 1.0, 0.0, 0.0]) * Affine::translate(-c);
    // Unslanted corners, snapped to the rectangle's edges so it is exactly axis-aligned.
    let mut rect = path.transformed(slant.inverse());
    for sp in &mut rect.subpaths {
        for a in &mut sp.anchors {
            let x = if a.p.x < c.x { c.x - w / 2.0 } else { c.x + w / 2.0 };
            let y = if a.p.y < c.y { c.y - ht / 2.0 } else { c.y + ht / 2.0 };
            a.p = Point::new(x, y);
            (a.h_in, a.h_out) = (a.p, a.p);
        }
    }
    Some((rect, slant))
}

/// A gradient vector in a text frame's inner space, moved into the unslanted space that `back`
/// maps the path back to. A radial vector is a centre and a radius point, so both move back. A
/// linear gradient's colour is its parameter along the axis, and the slant changes that parameter
/// for points off the axis, so its axis takes the shear's inverse transpose, scaled to span the
/// same parameter range: every point then keeps the colour it had in the original space.
fn unslant_gradient_vector([x0, y0, x1, y1]: [f64; 4], back: Affine, linear: bool) -> [f64; 4] {
    let (a, b) = (back * Point::new(x0, y0), back * Point::new(x1, y1));
    let [m11, m12, m21, m22, _, _] = back.as_coeffs();
    let det = m11 * m22 - m12 * m21;
    let (dx, dy) = (x1 - x0, y1 - y0);
    // The axis's image under the shear's inverse transpose, and the factor that keeps the
    // parameter the one it had in the original space.
    let (ex, ey) = ((m22 * dx - m12 * dy) / det, (m11 * dy - m21 * dx) / det);
    let k = (dx * dx + dy * dy) / (ex * ex + ey * ey);
    if !linear || !(k.is_finite() && k > 0.0) {
        return [a.x, a.y, b.x, b.y];
    }
    [a.x, a.y, a.x + k * ex, a.y + k * ey]
}

fn path_from_model(geometry: craft_idml::model::PathGeometry) -> PathData {
    let subpaths = geometry
        .paths
        .into_iter()
        .filter_map(|path| {
            let anchors: Vec<_> = path
                .points
                .into_iter()
                .map(|point| {
                    Anchor::with_handles(
                        Point::new(point.anchor[0], point.anchor[1]),
                        Point::new(point.left[0], point.left[1]),
                        Point::new(point.right[0], point.right[1]),
                    )
                })
                .collect();
            (!anchors.is_empty()).then(|| SubPath::new(anchors, !path.open))
        })
        .collect();
    PathData::new(subpaths)
}

/// Anchors a custom text wrap boundary may have.
const MAX_WRAP_PATH_ANCHORS: usize = 4096;

/// A custom text wrap boundary (`TextWrapPreference/Properties/PathGeometry`), in the item's inner
/// space like its own path. Hostile input is an error: too many anchors, a malformed or non-finite
/// point, or no points at all.
fn wrap_path_of(pg: &El) -> std::result::Result<PathData, &'static str> {
    let geometry =
        craft_idml::model::PathGeometry::try_from_el_capped(&crate::xml::to_craft(pg), MAX_WRAP_PATH_ANCHORS).map_err(|error| match error {
            craft_idml::model::PathGeometryError::TooManyPoints => "too many points",
            craft_idml::model::PathGeometryError::MissingAnchor => "point without an anchor",
            craft_idml::model::PathGeometryError::MalformedPoint => "malformed or non-finite point",
            craft_idml::model::PathGeometryError::NonFinitePoint => "malformed or non-finite point",
        })?;
    let path = path_from_model(geometry);
    if path.subpaths.is_empty() {
        return Err("no points");
    }
    Ok(path)
}

/// An IDML string attribute's value, with `$ID/` (InDesign's empty string) and "" as none.
fn idml_string(v: Option<&str>) -> Option<&str> {
    v.filter(|s| !s.is_empty() && *s != "$ID/")
}
