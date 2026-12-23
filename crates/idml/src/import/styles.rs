use std::collections::HashMap;

use designcraft_geom::corners::CornerOptions;

use super::object_style::{corners, corners_in};
use super::table::uniform_cell_stroke;
use super::values::tint;
use super::{
    CHAR_BUILTINS, CharacterStyle, El, Fill, Importer, OBJECT_BUILTINS, ObjectStyle, PARA_BUILTINS, ParagraphStyle, Rule, TopKind, TopLevelNode,
    names, st, swatch, top_el, unescape_id,
};

type StyleElements =
    (Vec<(String, El)>, Vec<(String, El)>, Vec<(String, El)>, Vec<(String, El)>, Vec<(String, El)>, Vec<(designcraft_doc::StyleKind, String)>);

/// Our kind for craft-idml's.
fn doc_kind(kind: craft_idml::model::StyleKind) -> designcraft_doc::StyleKind {
    match kind {
        craft_idml::model::StyleKind::Paragraph => designcraft_doc::StyleKind::Paragraph,
        craft_idml::model::StyleKind::Character => designcraft_doc::StyleKind::Character,
        craft_idml::model::StyleKind::Object => designcraft_doc::StyleKind::Object,
        craft_idml::model::StyleKind::Cell => designcraft_doc::StyleKind::Cell,
        craft_idml::model::StyleKind::Table => designcraft_doc::StyleKind::Table,
    }
}

/// Adds to `out` the path (`A/B`) of each group in the root group `root` that holds no style of its own (it is empty
/// or holds only groups), so such a group survives the import as a stored group, as it was stored when exported.
/// Groups nested deeper than [`designcraft_doc::MAX_GROUP_DEPTH`] and names that are no group name are left out.
fn empty_groups(root: &craft_idml::model::StyleGroup, out: &mut Vec<(designcraft_doc::StyleKind, String)>) {
    use craft_idml::model::StyleNode;
    let kind = doc_kind(root.kind);
    let mut stack: Vec<(String, usize, &craft_idml::model::StyleGroup)> = vec![(String::new(), 0, root)];
    while let Some((path, depth, group)) = stack.pop() {
        let mut holds = false;
        for child in &group.children {
            match child {
                StyleNode::Style(_) => holds = true,
                StyleNode::Group(g) => {
                    let Some(name) = g.values.name() else { continue };
                    if depth < designcraft_doc::MAX_GROUP_DEPTH {
                        let inner = if path.is_empty() { name.to_string() } else { format!("{path}/{name}") };
                        stack.push((inner, depth + 1, g));
                    }
                }
                StyleNode::Other(_) => {}
            }
        }
        if !holds && !path.is_empty() && designcraft_doc::check_group_path(&path).is_ok() && !out.iter().any(|(k, p)| *k == kind && *p == path) {
            out.push((kind, path));
        }
    }
}

fn style_elements(top: &[TopLevelNode]) -> StyleElements {
    let mut paras = Vec::new();
    let mut chars = Vec::new();
    let mut objects = Vec::new();
    let mut cell_styles = Vec::new();
    let mut table_styles = Vec::new();
    let mut empty = Vec::new();
    let model_top: Vec<_> = top.iter().map(TopLevelNode::to_el).collect();
    for group in model_top.iter().filter_map(craft_idml::model::StyleGroup::from_el) {
        empty_groups(&group, &mut empty);
        for (_, style) in group.styles() {
            let id = style.values.self_id().unwrap_or("").to_string();
            let el = crate::xml::from_craft(style.to_el());
            match style.kind {
                craft_idml::model::StyleKind::Paragraph => paras.push((id, el)),
                craft_idml::model::StyleKind::Character => chars.push((id, el)),
                craft_idml::model::StyleKind::Object => objects.push((id, el)),
                craft_idml::model::StyleKind::Cell => cell_styles.push((id, el)),
                craft_idml::model::StyleKind::Table => table_styles.push((id, el)),
            }
        }
    }
    (paras, chars, objects, cell_styles, table_styles, empty)
}

impl<'r> Importer<'r> {
    // ---------- styles ----------

    /// The paragraph attributes of paragraph style `name`. `[No paragraph style]` without a composer
    /// has InDesign's default, the Paragraph Composer, which isn't World-Ready.
    fn para_style_attrs(&mut self, e: &El, name: &str) -> designcraft_doc::ParaAttrs {
        let mut para = self.para_attrs(e);
        if name == designcraft_doc::NO_PARA_STYLE {
            para.world_ready.get_or_insert(false);
        }
        para
    }

    pub(super) fn styles(&mut self, top: &[TopLevelNode]) {
        for e in top.iter().filter(|node| node.kind == TopKind::Condition).map(top_el) {
            let values = craft_idml::model::ConditionValues::from_el(&crate::xml::to_craft(&e));
            let (Some(id), Some(name)) = (values.self_id, values.name) else { continue };
            // Keep the app's UI default for unrecognized/named IDML indicator colors.
            let color = values.indicator_rgb.unwrap_or([79, 153, 255]);
            self.condition_names.insert(id, name.clone());
            self.conditions.push(designcraft_doc::Condition { name, color, visible: values.visible });
        }
        for e in top.iter().filter(|node| node.kind == TopKind::NumberingList).map(top_el) {
            let values = craft_idml::model::NumberingListValues::from_el(&crate::xml::to_craft(&e));
            let name = values.name;
            if !name.is_empty() && !name.starts_with("$ID/") && !self.lists.iter().any(|l| l.name == name) {
                self.lists.push(designcraft_doc::NumberedList { name, continue_across_stories: values.continue_across_stories });
            }
        }
        let (paras, chars, objects, cell_styles, table_styles, empty) = style_elements(top);
        for (id, e) in &paras {
            let n = names::style_name_in(PARA_BUILTINS, e.get("Name").unwrap_or(""));
            self.para_names.insert(id.clone(), n);
        }
        for (id, e) in &chars {
            let n = names::style_name_in(CHAR_BUILTINS, e.get("Name").unwrap_or(""));
            self.char_names.insert(id.clone(), n);
        }
        for (id, e) in &objects {
            let values = craft_idml::model::ObjectStyleValues::from_el(&crate::xml::to_craft(e));
            let n = names::style_name_in(OBJECT_BUILTINS, values.name.as_deref().unwrap_or(""));
            self.object_names.insert(id.clone(), n);
            self.object_els.insert(id.clone(), e.clone());
        }
        for (id, e) in &paras {
            self.para_els.insert(id.clone(), e.clone());
        }
        for (_, e) in &paras {
            let name = names::style_name_in(PARA_BUILTINS, e.get("Name").unwrap_or(""));
            let based_on = if name == designcraft_doc::NO_PARA_STYLE { None } else { self.based_on(e, true) };
            let next_style = e.get("NextStyle").map(|n| self.para_style_ref(n)).filter(|n| *n != name);
            self.bullet_warning = None;
            let para = self.para_style_attrs(e, &name);
            // A later definition of the same name replaces the style, and so its warnings.
            match self.bullet_warning.take() {
                Some(w) => self.style_warnings.insert(name.clone(), vec![w]),
                None => self.style_warnings.remove(&name),
            };
            let chars = self.char_attrs(e);
            let s = ParagraphStyle { name: name.clone(), based_on, next_style, para, chars, shortcut: String::new() };
            match self.styles.para_mut(&name) {
                Some(slot) => *slot = s,
                None => self.styles.paragraph.push(s),
            }
            // Split Document (EPUB only): on the style, and on its EPUB export tag map. Files write
            // `false` on every style, so either place saying `true` turns it on.
            let split = e.get("SplitDocument") == Some("true")
                || e.elements().filter_map(|m| craft_idml::model::EpubExportTagMap::from_el(&crate::xml::to_craft(m))).any(|tag| tag.split_document);
            self.export_tag(e, &format!("p:{name}"));
            if split {
                self.styles.export_tags.entry(format!("p:{name}")).or_default().split = true;
            }
        }
        for (_, e) in &chars {
            let name = names::style_name_in(CHAR_BUILTINS, e.get("Name").unwrap_or(""));
            let based_on = if name == st::NO_CHAR_STYLE { None } else { self.based_on(e, false) };
            let chars = self.char_attrs(e);
            let s = CharacterStyle { name: name.clone(), based_on, chars, shortcut: String::new() };
            match self.styles.char_style_mut(&name) {
                Some(slot) => *slot = s,
                None => self.styles.character.push(s),
            }
            self.export_tag(e, &format!("c:{name}"));
        }
        // Keep built-ins as well: [Basic Table] is editable, and [No table style]
        // supplies the defaults used by named styles in ordinary IDML files.
        for (id, e) in &cell_styles {
            let values = craft_idml::model::CellStyleValues::from_el(&crate::xml::to_craft(e));
            self.cell_names.insert(id.clone(), names::style_name_in(names::CELL_BUILTINS, values.name.as_deref().unwrap_or("")));
        }
        for (id, e) in &table_styles {
            self.table_names.insert(id.clone(), names::style_name_in(names::TABLE_BUILTINS, e.get("Name").unwrap_or("")));
        }
        for (_, e) in &cell_styles {
            let values = craft_idml::model::CellStyleValues::from_el(&crate::xml::to_craft(e));
            let name = names::style_name_in(names::CELL_BUILTINS, values.name.as_deref().unwrap_or(""));
            let mut cs = designcraft_doc::CellStyle { name: name.clone(), ..Default::default() };
            cs.based_on =
                values.based_on.map(|r| self.cell_style_ref(&r)).or_else(|| Some(designcraft_doc::NO_CELL_STYLE.into())).filter(|n| *n != name);
            cs.fill = values.fill.as_deref().map(|c| self.swatch_ref(c));
            cs.fill_tint = tint(values.fill_tint);
            cs.inset_overrides = values.insets;
            if let [Some(top), Some(left), Some(bottom), Some(right)] = cs.inset_overrides {
                cs.insets = Some([top, left, bottom, right]);
                cs.inset_overrides = [None; 4];
            }
            cs.vj = values.vertical_justification.as_deref().map(names::vj_in);
            cs.first_baseline = values.first_baseline.as_deref().map(names::first_baseline_in);
            cs.first_baseline_min = values.first_baseline_min;
            cs.strokes = values.edge_strokes.map(|stroke| self.map_stroke_values(stroke));
            read_side_overprints(&mut cs.strokes, e, "Edge");
            if let Some(stroke) = uniform_cell_stroke(&cs.strokes) {
                cs.stroke = Some(stroke);
                cs.strokes = Default::default();
            }
            cs.paragraph_style = values.paragraph_style.as_deref().map(|r| self.para_style_ref(r)).filter(|n| n != designcraft_doc::NO_PARA_STYLE);
            match self.styles.cell.iter_mut().find(|c| c.name == name) {
                Some(slot) => *slot = cs,
                None => self.styles.cell.push(cs),
            }
        }
        for (_, e) in &table_styles {
            let values = craft_idml::model::TableStyleValues::from_el(&crate::xml::to_craft(e));
            let name = names::style_name_in(names::TABLE_BUILTINS, values.name.as_deref().unwrap_or(""));
            let mut ts = designcraft_doc::TableStyle { name: name.clone(), ..Default::default() };
            ts.based_on =
                values.based_on.map(|r| self.table_style_ref(&r)).or_else(|| Some(designcraft_doc::NO_TABLE_STYLE.into())).filter(|n| *n != name);
            let cell_ref = |r: Option<String>, importer: &Self| {
                r.map(|r| if r == "n" { designcraft_doc::NO_CELL_STYLE.into() } else { importer.cell_style_ref(&r) })
            };
            ts.header = cell_ref(values.header_cell_style, self);
            ts.body = cell_ref(values.body_cell_style, self);
            ts.footer = cell_ref(values.footer_cell_style, self);
            ts.left_column = cell_ref(values.left_column_cell_style, self);
            ts.right_column = cell_ref(values.right_column_cell_style, self);
            ts.header_same_as_body = values.header_same_as_body;
            ts.footer_same_as_body = values.footer_same_as_body;
            ts.left_column_same_as_body = values.left_column_same_as_body;
            ts.right_column_same_as_body = values.right_column_same_as_body;
            ts.borders = values.border_strokes.map(|stroke| self.map_stroke_values(stroke));
            read_side_overprints(&mut ts.borders, e, "Border");
            if let Some(border) = uniform_cell_stroke(&ts.borders) {
                ts.border = Some(border);
                ts.borders = Default::default();
            }
            ts.row_fills = self.map_alt_fill_values(values.row_fills);
            ts.column_fills = self.map_alt_fill_values(values.column_fills);
            ts.row_strokes = self.map_alt_stroke_values(values.row_strokes);
            ts.column_strokes = self.map_alt_stroke_values(values.column_strokes);
            read_alt_overprints(&mut ts, e);
            ts.space_before = values.space_before;
            ts.space_after = values.space_after;
            match self.styles.table.iter_mut().find(|c| c.name == name) {
                Some(slot) => *slot = ts,
                None => self.styles.table.push(ts),
            }
        }
        let objects_by_self: HashMap<&str, &El> = objects.iter().filter_map(|(_, e)| Some((e.get("Self")?, e))).collect();
        for (_, e) in &objects {
            let values = craft_idml::model::ObjectStyleValues::from_el(&crate::xml::to_craft(e));
            let name = names::style_name_in(OBJECT_BUILTINS, values.name.as_deref().unwrap_or(""));
            let based_on = values.based_on.map(|b| {
                self.object_names
                    .get(&b)
                    .cloned()
                    .unwrap_or_else(|| names::style_name_in(OBJECT_BUILTINS, &unescape_id(b.trim_start_matches("ObjectStyle/"))))
            });
            let based_on = based_on.filter(|b| *b != designcraft_doc::NO_OBJECT_STYLE && *b != name);
            let levels = based_on_levels(e, &objects_by_self);
            // Fill, stroke and paragraph style: each category as the nearest style that gives its
            // flag (or, without one, its value) sets it, and each value from the nearest style that
            // gives it, up to the first style that turns the category off.
            let fill = category_on(&levels, "EnableFill", |l| l.get("FillColor").is_some()).then(|| {
                let on = category_levels(&levels, "EnableFill");
                let sw = on.iter().find_map(|l| l.get("FillColor")).map(|r| self.swatch_ref(r)).unwrap_or_else(|| swatch::NONE.into());
                Fill { swatch: sw, tint: tint(on.iter().find_map(|l| l.num("FillTint"))).unwrap_or(1.0), ..Fill::none() }
            });
            let stroke = category_on(&levels, "EnableStroke", |l| l.get("StrokeColor").is_some())
                .then(|| self.stroke_in(&category_levels(&levels, "EnableStroke")));
            let para_levels = category_levels(&levels, "EnableParagraphStyle");
            let paragraph_style = category_on(&levels, "EnableParagraphStyle", |l| l.get("AppliedParagraphStyle").is_some())
                .then(|| para_levels.iter().find_map(|l| l.get("AppliedParagraphStyle")).map(|r| self.para_style_ref(r)))
                .flatten();
            let text_frame = if category_on(&levels, "EnableTextFrameGeneralOptions", |_| false) {
                let prefs: Vec<&El> =
                    category_levels(&levels, "EnableTextFrameGeneralOptions").into_iter().filter_map(|l| l.find("TextFramePreference")).collect();
                (!prefs.is_empty()).then(|| self.frame_options(&prefs))
            } else {
                None
            };
            let anchored_options = {
                let enabled = e.get("EnableAnchoredObjectOptions").map(|value| value == "true");
                let settings = e.find("AnchoredObjectSetting").map(|settings| settings.attrs.iter().cloned().collect());
                (enabled.is_some() || settings.is_some()).then_some(designcraft_doc::AnchoredObjectStyleOptions { enabled, settings })
            };
            let effects = self.style_effects(e);
            let corners = style_corners(&levels);
            let apply_next_style = paragraph_style.is_some() && para_levels.iter().find_map(|l| l.get("ApplyNextParagraphStyle")) == Some("true");
            let s = ObjectStyle {
                name: name.clone(),
                based_on,
                fill,
                stroke,
                paragraph_style,
                apply_next_style,
                text_frame,
                anchored_options,
                effects,
                corners,
            };
            match self.styles.object.iter_mut().find(|o| o.name == name) {
                Some(slot) => *slot = s,
                None => self.styles.object.push(s),
            }
        }
        for (kind, path) in empty {
            let stored = self.styles.groups.of_mut(kind);
            if !stored.contains(&path) {
                stored.push(path);
            }
        }
    }

    /// Export Tagging (tag and class) of style `e` from its EPUB export tag map, under `key`.
    fn export_tag(&mut self, e: &El, key: &str) {
        let Some(tag) = e.elements().find_map(|m| craft_idml::model::EpubExportTagMap::from_el(&crate::xml::to_craft(m))) else { return };
        if tag.tag.is_empty() && tag.class.is_empty() {
            return;
        }
        let t = self.styles.export_tags.entry(key.to_string()).or_default();
        t.tag = tag.tag;
        t.class = tag.class;
    }

    fn based_on(&self, e: &El, para: bool) -> Option<String> {
        let raw = e.prop("BasedOn")?;
        // Style names may end in a space: use the reference as written, or without the line
        // breaks and indentation an indented file puts around it, when that names a style; only
        // otherwise trim it.
        let names = if para { &self.para_names } else { &self.char_names };
        let b = [raw.as_str(), unindented(&raw)].into_iter().find(|r| names.contains_key(*r)).unwrap_or_else(|| raw.trim());
        if para {
            if let Some(n) = self.para_names.get(b) {
                return Some(n.clone());
            }
            let n = names::style_name_in(PARA_BUILTINS, &unescape_id(b.trim_start_matches("ParagraphStyle/")));
            Some(n)
        } else {
            if let Some(n) = self.char_names.get(b) {
                return Some(n.clone()).filter(|n| n != st::NO_CHAR_STYLE);
            }
            let n = names::style_name_in(CHAR_BUILTINS, &unescape_id(b.trim_start_matches("CharacterStyle/")));
            Some(n).filter(|n| n != st::NO_CHAR_STYLE)
        }
    }

    pub(super) fn para_style_ref(&self, r: &str) -> String {
        self.para_names.get(r).cloned().unwrap_or_else(|| names::style_name_in(PARA_BUILTINS, &unescape_id(r.trim_start_matches("ParagraphStyle/"))))
    }

    /// A paragraph style reference written as an element's text: as written when it names a
    /// style, otherwise without surrounding whitespace (see [`Self::listed_char_style_ref`]).
    pub(super) fn listed_para_style_ref(&self, r: &str) -> String {
        if self.para_names.contains_key(r) { self.para_style_ref(r) } else { self.para_style_ref(r.trim()) }
    }
    /// A character style reference written as an element's text (nested, line and GREP styles).
    /// A style name may end in a space, so the reference is used as written when it names a
    /// style; only otherwise is surrounding whitespace dropped.
    pub(super) fn listed_char_style_ref(&self, r: &str) -> String {
        if self.char_names.contains_key(r) { self.char_style_ref(r) } else { self.char_style_ref(r.trim()) }
    }

    pub(super) fn char_style_ref(&self, r: &str) -> String {
        self.char_names.get(r).cloned().unwrap_or_else(|| names::style_name_in(CHAR_BUILTINS, &unescape_id(r.trim_start_matches("CharacterStyle/"))))
    }

    pub(super) fn rule(&mut self, e: &El, k: &str) -> Option<Rule> {
        // A style or range can set some of a rule's settings (such as only its colour); the others
        // come from its paragraph style chain, so the rule is whole.
        let fields = ["", "LineWeight", "Color", "Tint", "Width", "Offset", "LeftIndent", "RightIndent"];
        // Any of them, or of the type, gap and Keep In Frame settings, makes it an override (the
        // rest then come from the style chain, or the defaults: off, 1 pt).
        let more = ["Type", "GapColor", "GapTint"];
        let own = fields.iter().chain(&more).any(|f| e.prop(&format!("{k}{f}")).is_some())
            || (k == "RuleAbove" && e.prop("KeepRuleAboveInFrame").is_some());
        if !own {
            return None;
        }
        let v: Vec<Option<String>> = fields.iter().map(|f| self.para_setting(e, &format!("{k}{f}"))).collect();
        let get = |i: usize| v.get(i).cloned().flatten();
        let num = |i: usize| get(i).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
        let on = get(0).map(|v| v.trim() == "true");
        let weight = num(1);
        let mut r = Rule { on: on.unwrap_or(false), ..Rule::default() };
        if let Some(w) = weight {
            r.weight = w;
        }
        if let Some(t) = tint(num(3)) {
            r.tint = t;
        }
        r.column_width = get(4).is_none_or(|w| w.trim() != "TextWidth");
        r.offset = num(5).unwrap_or(0.0);
        r.left_indent = num(6).unwrap_or(0.0);
        r.right_indent = num(7).unwrap_or(0.0);
        // Type, gap colour and tint, Keep In Frame (rule above).
        if let Some(t) = self.para_setting(e, &format!("{k}Type")) {
            r.kind = names::stroke_type_in(t.trim());
        }
        if let Some(c) = self.para_setting(e, &format!("{k}GapColor"))
            && let Some(c) = self.rule_color_ref(&c)
        {
            r.gap_color = c;
        }
        if let Some(t) = tint(self.para_setting(e, &format!("{k}GapTint")).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite())) {
            r.gap_tint = t;
        }
        if k == "RuleAbove" {
            r.keep_in_frame = self.para_setting(e, "KeepRuleAboveInFrame").is_some_and(|v| v.trim() == "true");
        }
        if let Some(c) = get(2).and_then(|c| self.rule_color_ref(&c)) {
            r.color = c;
        }
        Some(r)
    }

    /// A rule's colour or gap colour: Text Color (written `Text Color` or `$ID/Text Color`), or
    /// a swatch reference; anything else leaves the default.
    fn rule_color_ref(&mut self, c: &str) -> Option<String> {
        let c = c.trim();
        if c == designcraft_doc::TEXT_COLOR || c.strip_prefix("$ID/") == Some(designcraft_doc::TEXT_COLOR) {
            Some(designcraft_doc::TEXT_COLOR.to_string())
        } else {
            c.contains('/').then(|| self.swatch_ref(c))
        }
    }

    /// Paragraph setting `k` of `e` (a paragraph style or a range): its own, else from its
    /// paragraph style chain (`BasedOn` of a style, the applied style of a range).
    pub(super) fn para_setting(&self, e: &El, k: &str) -> Option<String> {
        if let Some(v) = e.prop(k) {
            return Some(v);
        }
        self.para_chain(e).into_iter().find_map(|s| s.prop(k))
    }

    /// The paragraph styles `e` (a paragraph style or a range) inherits from: the `BasedOn` chain
    /// of a style, the applied style of a range and its own `BasedOn` chain, nearest first (at
    /// most 16, a style whose `BasedOn` names no style ends the chain).
    fn para_chain<'a>(&'a self, e: &'a El) -> Vec<&'a El> {
        // As `based_on` reads it: the reference as written, or without the line breaks and
        // indentation an indented file puts around it, when that names a style; else trimmed.
        let id = |r: &str| if r.starts_with("ParagraphStyle/") { r.to_string() } else { format!("ParagraphStyle/{}", names::escape_id(r)) };
        let style_ref =
            |r: String| [r.as_str(), unindented(&r)].into_iter().map(id).find(|i| self.para_els.contains_key(i)).unwrap_or_else(|| id(r.trim()));
        let mut next =
            if e.local() == "ParagraphStyle" { e.prop("BasedOn") } else { e.get("AppliedParagraphStyle").map(str::to_string) }.map(style_ref);
        let mut chain = Vec::new();
        for _ in 0..16 {
            let Some(id) = next.take() else { break };
            let Some(s) = self.para_els.get(&id) else { break };
            chain.push(s);
            next = s.prop("BasedOn").map(style_ref);
        }
        chain
    }

    /// The glyph of the `GlyphWithFont` bullet `e` inherits, when that is what it inherits: the
    /// nearest `BulletChar` of its paragraph style chain. A style that names a bullet font but no
    /// bullet character keeps the character it inherits, and InDesign keeps a glyph one as the
    /// glyph id it was stored as, drawn in the font the inheriting style names (#2620).
    pub(super) fn inherited_bullet_glyph(&self, e: &El) -> Option<u32> {
        for s in self.para_chain(e) {
            let Some(bullet) = s.prop_el("BulletChar") else { continue };
            if bullet.get("BulletCharacterType") != Some("GlyphWithFont") {
                return None;
            }
            return bullet.get("BulletCharacterValue").and_then(|value| value.trim().parse::<u32>().ok());
        }
        None
    }

    pub(super) fn cell_style_ref(&self, reference: &str) -> String {
        let reference = reference.trim();
        self.cell_names
            .get(reference)
            .cloned()
            .unwrap_or_else(|| names::style_name_in(names::CELL_BUILTINS, &unescape_id(reference.trim_start_matches("CellStyle/"))))
    }

    pub(super) fn table_style_ref(&self, reference: &str) -> String {
        let reference = reference.trim();
        self.table_names
            .get(reference)
            .cloned()
            .unwrap_or_else(|| names::style_name_in(names::TABLE_BUILTINS, &unescape_id(reference.trim_start_matches("TableStyle/"))))
    }

    pub(super) fn map_stroke_values(&mut self, values: craft_idml::model::StrokeValues) -> designcraft_doc::CellStrokeAttrs {
        designcraft_doc::CellStrokeAttrs {
            weight: values.weight,
            color: values.color.map(|v| self.swatch_ref(&v)),
            tint: tint(values.tint),
            kind: values.kind.map(|v| names::stroke_type_in(&v)),
            gap_color: values.gap_color.map(|v| self.swatch_ref(&v)),
            gap_tint: tint(values.gap_tint),
            overprint: None,
            gap_overprint: None,
        }
    }

    pub(super) fn alt_fill_attrs(&mut self, el: &El, kind: &str) -> designcraft_doc::AltFillsAttrs {
        let values = craft_idml::model::Values::of(&crate::xml::to_craft(el)).alternating_fill_values(kind);
        self.map_alt_fill_values(values)
    }

    fn map_alt_fill_values(&mut self, values: craft_idml::model::AlternatingFillValues) -> designcraft_doc::AltFillsAttrs {
        designcraft_doc::AltFillsAttrs {
            first: values.first_count.map(|v| v as u32),
            first_color: values.first_color.map(|v| self.swatch_ref(&v)),
            first_tint: tint(values.first_tint),
            next: values.next_count.map(|v| v as u32),
            next_color: values.next_color.map(|v| self.swatch_ref(&v)),
            next_tint: tint(values.next_tint),
            skip_first: values.skip_first.map(|v| v as u32),
            skip_last: values.skip_last.map(|v| v as u32),
        }
    }

    pub(super) fn alt_stroke_attrs(&mut self, el: &El, kind: &str) -> designcraft_doc::AltStrokesAttrs {
        let values = craft_idml::model::Values::of(&crate::xml::to_craft(el));
        let mut attrs = self.map_alt_stroke_values(values.alternating_stroke_values(kind));
        for (stroke, prefix) in [(&mut attrs.first_stroke, "Start"), (&mut attrs.next_stroke, "End")] {
            stroke.overprint = values.boolean(&format!("{prefix}{kind}StrokeOverprint"));
            stroke.gap_overprint = values.boolean(&format!("{prefix}{kind}StrokeGapOverprint"));
        }
        attrs
    }

    fn map_alt_stroke_values(&mut self, values: craft_idml::model::AlternatingStrokeValues) -> designcraft_doc::AltStrokesAttrs {
        let first_stroke = self.map_stroke_values(values.first);
        let next_stroke = self.map_stroke_values(values.next);
        designcraft_doc::AltStrokesAttrs {
            first: values.first_count.map(|v| v as u32),
            next: values.next_count.map(|v| v as u32),
            first_stroke,
            next_stroke,
            skip_first: values.skip_first.map(|v| v as u32),
            skip_last: values.skip_last.map(|v| v as u32),
        }
    }
}

/// `r` without the whitespace an indented file puts around an element's text: all of it before
/// (a style reference never starts with a space), and after it from the first line break on (a
/// name's own trailing spaces come before that).
fn unindented(r: &str) -> &str {
    let r = r.trim_start();
    let text = r.trim_end().len();
    match r.get(text..).and_then(|tail| tail.find(['\n', '\r'])) {
        Some(i) => r.get(..text + i).unwrap_or(r),
        None => r,
    }
}

/// The corner options (Stroke & Corner Options) of the object style that starts `levels` (the
/// style, then the styles it is based on), by name, when it sets them. A style that sets some
/// corners, or turns the category on (itself or through the style it is based on), takes the
/// others from the styles in `levels` before the first one that turns the category off.
fn style_corners(levels: &[&El]) -> Option<CornerOptions> {
    if !category_on(levels, "EnableStrokeAndCornerOptions", |l| corners(l, "").is_some()) {
        return None;
    }
    corners_in(&category_levels(levels, "EnableStrokeAndCornerOptions"), "").map(|c| CornerOptions { corners: c })
}

/// Whether the style chain `levels` (a style, then the styles it is based on) turns the category
/// whose flag is `flag` on. The nearest style that gives the flag decides; a style without it
/// turns the category on when `own` finds settings of its own. A `[None]` after the first style
/// ends the chain ([`chain`]).
fn category_on(levels: &[&El], flag: &str, own: impl Fn(&El) -> bool) -> bool {
    for l in chain(levels) {
        match l.get(flag) {
            Some(v) => return v == "true",
            None if own(l) => return true,
            None => {}
        }
    }
    false
}

/// The styles in `levels` (a style, then the styles it is based on) that give the values of the
/// category whose flag is `flag`, nearest first: those before the first one that turns it off, and
/// before a `[None]` after the first style.
fn category_levels<'e>(levels: &[&'e El], flag: &str) -> Vec<&'e El> {
    chain(levels).take_while(|l| l.get(flag) != Some("false")).collect()
}

/// `levels` up to a `[None]` after the first style, as a `BasedOn` of `[None]` names no style.
fn chain<'a, 'e>(levels: &'a [&'e El]) -> impl Iterator<Item = &'e El> + 'a {
    let more = levels.iter().skip(1).take_while(|l| l.get("Self") != Some("ObjectStyle/$ID/[None]"));
    levels.iter().take(1).chain(more).copied()
}

/// Object style `e`, then the styles it is based on, nearest first (cycle-safe, at most 16). A
/// `BasedOn` may name a style by its `Self` id or by its bare name.
fn based_on_levels<'e>(e: &'e El, objects_by_self: &HashMap<&str, &'e El>) -> Vec<&'e El> {
    let id = |b: String| {
        let b = b.trim();
        if b.starts_with("ObjectStyle/") { b.to_string() } else { format!("ObjectStyle/{}", names::escape_id(b)) }
    };
    let mut levels = vec![e];
    let mut next = e.prop("BasedOn").map(id);
    while let Some(b) = next.take()
        && levels.len() < 16
        && let Some(s) = objects_by_self.get(b.as_str()).copied()
        && !levels.iter().any(|l| std::ptr::eq(*l, s))
    {
        levels.push(s);
        next = s.prop("BasedOn").map(id);
    }
    levels
}

/// The overprint flags of a style element's four `Top{kind}`, `Left{kind}`, `Bottom{kind}` and `Right{kind}` strokes.
fn read_side_overprints(strokes: &mut [designcraft_doc::CellStrokeAttrs; 4], e: &El, kind: &str) {
    let raw = craft_idml::model::Values::of(&crate::xml::to_craft(e));
    for (attrs, side) in strokes.iter_mut().zip(["Top", "Left", "Bottom", "Right"]) {
        read_stroke_overprints(attrs, &raw, &format!("{side}{kind}"));
    }
}

/// The overprint flags of a table style element's alternating row and column strokes.
fn read_alt_overprints(ts: &mut designcraft_doc::TableStyle, e: &El) {
    let raw = craft_idml::model::Values::of(&crate::xml::to_craft(e));
    for (strokes, kind) in [(&mut ts.row_strokes, "Row"), (&mut ts.column_strokes, "Column")] {
        read_stroke_overprints(&mut strokes.first_stroke, &raw, &format!("Start{kind}"));
        read_stroke_overprints(&mut strokes.next_stroke, &raw, &format!("End{kind}"));
    }
}

/// `{prefix}StrokeOverprint` and `{prefix}StrokeGapOverprint` of a style element, into `attrs`; an attribute left out
/// keeps the value the style inherits.
fn read_stroke_overprints(attrs: &mut designcraft_doc::CellStrokeAttrs, raw: &craft_idml::model::Values, prefix: &str) {
    attrs.overprint = raw.boolean(&format!("{prefix}StrokeOverprint"));
    attrs.gap_overprint = raw.boolean(&format!("{prefix}StrokeGapOverprint"));
}
