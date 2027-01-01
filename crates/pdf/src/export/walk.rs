use super::common::{TagEntry, blend, device, norm, rects_overlap, solid_fill, tf, to_path};
use super::graphics::draw_coverage;
use super::pipeline::{drawn_children, item_exported, layer_exported, shown_parent_items};
use super::*;
use designcraft_doc::{ItemId, ParaRole, StoryId, StructNode, StructRole, XmlContent, pdf_para_role};

impl Exporter<'_> {
    /// Story `sid` composed for `page` ([`Cache::get`]), asked of the cache once per export.
    fn composed(&mut self, sid: designcraft_doc::StoryId, page: Option<usize>) -> Arc<designcraft_compose::ComposedStory> {
        let (doc, cache) = (self.doc, self.cache);
        self.composed.entry((sid, page)).or_insert_with(|| cache.get(doc, sid, page)).clone()
    }

    pub(super) fn spread(&mut self, s: &mut Surface, si: usize) {
        for (xf, it, page) in spread_items(self.doc, si) {
            self.top_item(s, it, xf, page, page.is_some());
        }
    }

    /// Push blend/opacity for an item drawn as a group. Returns the number of pushes.
    fn push_group(s: &mut Surface, opacity: f32, mode: DcBlend) -> usize {
        let mut n = 0;
        if mode != DcBlend::Normal {
            s.push_blend_mode(blend(mode));
            n += 1;
        }
        if opacity < 0.999 {
            s.push_opacity(norm(opacity));
            n += 1;
        } else if mode != DcBlend::Normal {
            s.push_isolated();
            n += 1;
        }
        n
    }

    /// Isolate Blending / Knockout Group: a transparency group with `/I` and `/K` as set.
    fn push_isolation(s: &mut Surface, it: &Item) -> usize {
        if it.isolate || it.knockout {
            s.push_group(krilla::blend::GroupOptions { isolated: it.isolate, knockout: it.knockout });
            1
        } else {
            0
        }
    }

    /// A level's blend and opacity around the part of the object it covers (nothing for a level
    /// at Normal 100 %). Returns the number of pushes.
    fn push_level(s: &mut Surface, t: &designcraft_doc::Transparency) -> usize {
        Self::push_group(s, t.opacity, t.blend)
    }

    fn pop_n(s: &mut Surface, n: usize) {
        for _ in 0..n {
            s.pop();
        }
    }

    /// A spread or parent item, or a child of a plain group, inside its structure tag when tagging.
    fn top_item(&mut self, s: &mut Surface, it: &Item, parent: Affine, page: Option<usize>, on_parent: bool) {
        if !self.opts.tagged || !item_exported(it) {
            return self.item(s, it, parent, page);
        }
        let story = it.text_frame().map(|t| t.story);
        // A group or shape tagged Figure is a Figure too.
        let figure = !it.alt_text.is_empty()
            || matches!(it.content, Content::Graphic(_))
            || it.has_nested_items()
            || designcraft_doc::struct_role(&it.xml_tag) == designcraft_doc::StructRole::Figure;
        if !on_parent && !figure && !it.is_artifact() && it.is_group() && !it.children().is_empty() {
            // A plain group only gathers objects: its text stays readable and its graphics stay
            // figures, each tagged as if it stood on the spread.
            let outer = std::mem::replace(&mut self.tag_through, true);
            self.item(s, it, parent, page);
            self.tag_through = outer;
            return;
        }
        if on_parent || it.is_artifact() || (story.is_none() && !figure) {
            // Page furniture and decoration.
            let kind = if on_parent { ArtifactType::Page } else { ArtifactType::Other };
            s.start_tagged(ContentTag::Artifact(Artifact::new(kind, None)));
            self.item(s, it, parent, page);
            s.end_tagged();
            return;
        }
        if let Some(sid) = story {
            // Text runs tag themselves by paragraph; the rest of the frame is an artifact.
            if let std::collections::hash_map::Entry::Vacant(e) = self.story_tags.entry(sid) {
                e.insert(Vec::new());
                self.tags.push(TagEntry::Story(sid));
            }
            self.tag_story = Some(sid);
            self.item(s, it, parent, page);
            self.tag_story = None;
            return;
        }
        let id = s.start_tagged(ContentTag::Other);
        self.item(s, it, parent, page);
        s.end_tagged();
        let alt = (!it.alt_text.is_empty()).then(|| it.alt_text.clone());
        let mut g = TagGroup::new(Tag::Figure(alt));
        g.push(id);
        self.tags.push(TagEntry::Figure(it.id, g));
    }

    /// The structure tree. The document structure (`Document::structure`) comes first, in its
    /// order: Article elements become `Art`, Story-role wrappers `Sect`, other wrappers `Div`
    /// (empty ones left out); a story gives its paragraphs (and grouped lists), inside `Sect` when
    /// tagged Story and `Figure` when tagged Figure; an item gives its Figure group. Then every
    /// story and figure the structure doesn't reach, in the order they first appear. The story of
    /// an anchored text frame is read where it is anchored, inside the paragraph that holds its
    /// anchor. `links` are the link annotations of each paragraph.
    pub(super) fn tag_tree(&mut self, mut links: HashMap<(StoryId, usize), Vec<Identifier>>) -> TagTree {
        let structure = self.doc.structure();
        let mut pending = Pending::new(std::mem::take(&mut self.tags), &structure);
        let mut tree = TagTree::new();
        let mut out = Vec::new();
        self.structure_elements(&structure, 0, &mut pending, &mut links, &mut out);
        for g in out {
            tree.push(g);
        }
        for e in std::mem::take(&mut pending.entries).into_iter().flatten() {
            match e {
                TagEntry::Story(sid) => {
                    for g in self.story_elements(sid, 0, &mut links, &pending.roles) {
                        tree.push(g);
                    }
                }
                TagEntry::Figure(_, g) => tree.push(g),
            }
        }
        // Anchored stories nested too deeply (or anchored in a story that isn't read): at the
        // end, so that all marked content has a parent.
        while let Some((_, nested)) = self.anchored_tags.pop_first() {
            for (_, sid) in nested {
                for g in self.story_elements(sid, 0, &mut links, &pending.roles) {
                    tree.push(g);
                }
            }
        }
        tree
    }

    /// The structure elements of `nodes` (`depth`: how deeply they are nested), taking the entries
    /// they emit out of `pending`.
    fn structure_elements(
        &mut self,
        nodes: &[StructNode],
        depth: usize,
        pending: &mut Pending,
        links: &mut HashMap<(StoryId, usize), Vec<Identifier>>,
        out: &mut Vec<TagGroup>,
    ) {
        // Deeper wrappers are left out; what they hold stays in its place. The doc resolver
        // bounds how deep this recurses.
        const NESTING: usize = 64;
        let wrap = depth < NESTING;
        for node in nodes {
            match node.content {
                XmlContent::None | XmlContent::Unknown => {
                    let mut inner = Vec::new();
                    self.structure_elements(&node.children, depth + 1, pending, links, &mut inner);
                    if inner.is_empty() {
                        continue;
                    }
                    let kind: Option<krilla::tagging::TagKind> = match (node.content, node.role) {
                        _ if !wrap => None,
                        // A kind from a newer version: its content is read, the element is not written.
                        (XmlContent::Unknown, _) => None,
                        (_, StructRole::Article) => Some(Tag::Article.into()),
                        (_, StructRole::Story) => Some(Tag::Section.into()),
                        _ => Some(Tag::Div.into()),
                    };
                    match kind {
                        Some(kind) => out.push(TagGroup::with_children(kind, inner.into_iter().map(Into::into).collect())),
                        None => out.extend(inner),
                    }
                }
                XmlContent::Story { story } => {
                    let Some(TagEntry::Story(sid)) = pending.stories.get(&story).and_then(|&i| pending.entries[i].take()) else {
                        continue;
                    };
                    let groups = self.story_elements(sid, 0, links, &pending.roles);
                    if groups.is_empty() {
                        continue;
                    }
                    let kind: Option<krilla::tagging::TagKind> = match node.role {
                        _ if !wrap => None,
                        StructRole::Story => Some(Tag::Section.into()),
                        StructRole::Figure => {
                            let alt = node.frame.and_then(|f| self.doc.item(f)).map(|it| it.alt_text.clone()).filter(|a| !a.is_empty());
                            Some(Tag::Figure(alt).into())
                        }
                        _ => None,
                    };
                    match kind {
                        Some(kind) => out.push(TagGroup::with_children(kind, groups.into_iter().map(Into::into).collect())),
                        None => out.extend(groups),
                    }
                }
                XmlContent::Item { item } => {
                    // Artifact-tagged items registered no entry: they are marked as artifacts.
                    for i in pending.items.get(&item).cloned().unwrap_or_default() {
                        if let Some(TagEntry::Figure(_, g)) = pending.entries[i].take() {
                            out.push(g);
                        }
                    }
                }
            }
        }
    }

    /// One structure element per paragraph of story `sid` (consecutive bulleted, numbered or `li`
    /// list paragraphs grouped into `L`/`LI`/`Lbl`/`LBody` with nested levels inside the parent
    /// `LBody`; other paragraphs a heading, quote or `P` by `pdf_para_role`, with the story's role
    /// from `roles`), holding its marked content and, at their anchors, the stories of the text
    /// frames anchored in it (`depth`: how deeply this story is anchored).
    fn story_elements(
        &mut self,
        sid: StoryId,
        depth: usize,
        links: &mut HashMap<(StoryId, usize), Vec<Identifier>>,
        roles: &HashMap<StoryId, StructRole>,
    ) -> Vec<TagGroup> {
        // As deep as drawing nests items.
        const NESTING: usize = 64;
        let doc = self.doc;
        let story = doc.story(sid);
        let role = roles.get(&sid).copied().unwrap_or(StructRole::Custom);
        let para = |at: usize| story.map_or(0, |st| st.para_at(at.min(st.len())));
        let mut anchored = if depth < NESTING { self.anchored_tags.remove(&sid).unwrap_or_default() } else { Vec::new() };
        anchored.sort_by_key(|&(at, _)| at);
        let mut paras: Vec<usize> = self
            .para_tags
            .keys()
            .chain(links.keys())
            .filter(|(s, _)| *s == sid)
            .map(|(_, p)| *p)
            .chain(anchored.iter().map(|&(at, _)| para(at)))
            .collect();
        paras.sort_unstable();
        paras.dedup();
        let mut out = Vec::with_capacity(paras.len());
        let mut lists: Vec<OpenList> = Vec::new();
        let mut prev_pi: Option<usize> = None;
        let mut para_ranges: Option<Vec<std::ops::Range<usize>>> = None;
        let mut deleted_paras: Option<Vec<bool>> = None;
        for pi in paras {
            if !lists.is_empty()
                && let (Some(prev), Some(st)) = (prev_pi, story)
                && pi > prev + 1
            {
                let ranges = para_ranges.get_or_insert_with(|| st.para_ranges());
                let deleted = deleted_paras.get_or_insert_with(|| designcraft_compose::deleted_paras(st, ranges));
                let split = (prev + 1..pi).any(|k| {
                    if deleted.get(k).copied().unwrap_or(false) {
                        return false;
                    }
                    st.paras.get(k).is_some_and(|pf| {
                        let tag = doc.styles.export_tag(&pf.style, false).map(|e| e.tag.as_str()).unwrap_or("");
                        para_list_spec(doc, pf, tag).is_none()
                    })
                });
                if split {
                    flush_lists(&mut lists, &mut out);
                }
            }
            prev_pi = Some(pi);
            let runs = self.para_tags.remove(&(sid, pi)).unwrap_or_default();
            let pf = story.and_then(|st| st.paras.get(pi));
            let tag = pf.and_then(|p| doc.styles.export_tag(&p.style, false)).map(|e| e.tag.as_str()).unwrap_or("");
            let list_spec = pf.and_then(|p| para_list_spec(doc, p, tag));
            let (mut lbl_runs, body_runs): (Vec<_>, Vec<_>) = runs.into_iter().partition(|r| r.list_label);
            let kind: krilla::tagging::TagKind = if list_spec.is_some() {
                Tag::LBody.into()
            } else {
                match pf.map_or(ParaRole::P, |p| pdf_para_role(doc, &p.style, role)) {
                    ParaRole::Heading(n) => {
                        let title = story.and_then(|st| {
                            let ranges = para_ranges.get_or_insert_with(|| st.para_ranges());
                            ranges.get(pi).and_then(|r| st.text.get(r.clone())).map(|s| s.trim().to_string())
                        });
                        let n = u16::from(n.clamp(1, 6));
                        Tag::Hn(std::num::NonZeroU16::new(n).unwrap_or(std::num::NonZeroU16::MIN), title).into()
                    }
                    ParaRole::BlockQuote => Tag::BlockQuote.into(),
                    ParaRole::P => Tag::P.into(),
                }
            };
            let mut g = TagGroup::new(kind);
            if list_spec.is_none() {
                for r in lbl_runs.drain(..) {
                    g.push(r.id);
                }
            }
            // Lines hold their glyphs in text order: an anchored story goes before the first run
            // after its anchor.
            let mut here = anchored.iter().filter(|&&(at, _)| para(at) == pi).peekable();
            for r in body_runs {
                while let Some(&(_, nested)) = here.next_if(|&&(at, _)| at < r.first) {
                    for c in self.story_elements(nested, depth + 1, links, roles) {
                        g.push(c);
                    }
                }
                g.push(r.id);
            }
            for &(_, nested) in here {
                for c in self.story_elements(nested, depth + 1, links, roles) {
                    g.push(c);
                }
            }
            for id in links.remove(&(sid, pi)).unwrap_or_default() {
                let mut link = TagGroup::new(Tag::Link);
                link.push(id);
                g.push(link);
            }
            if let Some(spec) = list_spec {
                let mut li = TagGroup::new(Tag::LI);
                if !lbl_runs.is_empty() {
                    let mut lbl = TagGroup::new(Tag::Lbl);
                    for r in lbl_runs {
                        lbl.push(r.id);
                    }
                    li.push(lbl);
                }
                if !g.children.is_empty() {
                    li.push(g);
                }
                while lists.last().is_some_and(|top| top.level > spec.level) {
                    close_top_list(&mut lists, &mut out);
                }
                if lists.last().is_some_and(|top| top.level == spec.level && (spec.restart || top.key != spec.key)) {
                    close_top_list(&mut lists, &mut out);
                }
                if let Some(top) = lists.last_mut().filter(|top| top.level == spec.level) {
                    top.group.push(li);
                } else {
                    let mut list = TagGroup::new(Tag::L(spec.key.numbering));
                    list.push(li);
                    lists.push(OpenList { level: spec.level, key: spec.key, group: list });
                }
            } else {
                flush_lists(&mut lists, &mut out);
                out.push(g);
            }
        }
        flush_lists(&mut lists, &mut out);
        out
    }

    fn item(&mut self, s: &mut Surface, it: &Item, parent: Affine, page: Option<usize>) {
        if self.drawing_items.len() >= 64 || self.drawing_items.contains(&it.id) {
            self.warnings.push(format!("Cyclic or excessively nested item {} was not rendered", it.id));
            return;
        }
        self.drawing_items.push(it.id);
        // An item a button shows or hides is drawn inside its optional content group, which the
        // button's action turns on and off.
        match self.show_groups.get(&it.id).copied() {
            Some(group) if s.start_optional_content(group).is_ok() => {
                self.item_guarded(s, it, parent, page);
                if s.end_optional_content().is_err() {
                    self.warnings.push(format!("item {} could not be shown or hidden by its buttons", it.id));
                }
            }
            _ => self.item_guarded(s, it, parent, page),
        }
        self.drawing_items.pop();
    }

    fn item_guarded(&mut self, s: &mut Surface, it: &Item, parent: Affine, page: Option<usize>) {
        let gf = &it.effects.gradient_feather;
        if !gf.on || !item_exported(it) {
            return self.item_inner(s, it, parent, page);
        }
        // Gradient feather: a luminosity mask (white = opaque) over the object.
        let xf = parent * it.xf;
        let (p0, p1) = gf.points(it.feather_bounds());
        let gray = |a: f32| -> krilla::color::Color { luma::Color::new((a.clamp(0.0, 1.0) * 255.0).round() as u8).into() };
        let stops = vec![
            Stop { offset: NormalizedF32::ZERO, color: gray(gf.start), opacity: NormalizedF32::ONE },
            Stop { offset: NormalizedF32::ONE, color: gray(gf.end), opacity: NormalizedF32::ONE },
        ];
        let paint: krilla::paint::Paint = if gf.radial {
            let r = (p1 - p0).hypot().max(1e-3) as f32;
            RadialGradient {
                fx: p0.x as f32,
                fy: p0.y as f32,
                fr: 0.0,
                cx: p0.x as f32,
                cy: p0.y as f32,
                cr: r,
                transform: tf(xf),
                spread_method: SpreadMethod::Pad,
                stops,
                anti_alias: false,
            }
            .into()
        } else {
            LinearGradient {
                x1: p0.x as f32,
                y1: p0.y as f32,
                x2: p1.x as f32,
                y2: p1.y as f32,
                transform: tf(xf),
                spread_method: SpreadMethod::Pad,
                stops,
                anti_alias: false,
            }
            .into()
        };
        // The gradient keeps its item-space geometry, but its mask covers the complete exported
        // area (including bleed), so distant child shadows and thick strokes are never cut off.
        let mut sb = s.stream_builder();
        let mut ms = sb.surface();
        if let Some(p) = to_path(&self.clip.to_path(0.1)) {
            ms.set_fill(Some(Fill { paint, opacity: NormalizedF32::ONE, rule: FillRule::NonZero }));
            ms.draw_path(&p);
        }
        ms.finish();
        let stream = sb.finish();
        s.push_mask(krilla::mask::Mask::new(stream, krilla::mask::MaskType::Luminosity));
        self.item_inner(s, it, parent, page);
        s.pop();
    }

    fn item_inner(&mut self, s: &mut Surface, it: &Item, parent: Affine, page: Option<usize>) {
        if !item_exported(it) {
            return;
        }
        if !reaches(it, parent, self.clip) {
            return;
        }
        let xf = parent * it.xf;
        if it.has_nested_items() {
            self.draw_nested_item(s, it, xf, page);
            return;
        }
        if !it.children().is_empty() {
            self.draw_group_children(s, it, xf, page);
            return;
        }
        let bp = if it.corners.is_none() { it.path.to_bezpath() } else { corners::apply(&it.path, &it.corners) };
        let path = to_path(&bp);
        self.draw_leaf_item(s, it, parent, page, &bp, path.as_ref());
    }

    fn draw_nested_item(&mut self, s: &mut Surface, it: &Item, xf: Affine, page: Option<usize>) {
        // A frame with items pasted into it: fill, the items clipped to the frame, stroke.
        let bp = if it.corners.is_none() { it.path.to_bezpath() } else { corners::apply(&it.path, &it.corners) };
        let path = to_path(&bp);
        let pushes = Self::push_group(s, it.opacity, it.blend);
        s.push_transform(&tf(xf));
        if !it.fill.is_none()
            && let Some(p) = &path
            && let Some(paint) = self.fill_paint(&it.fill, bp.bounding_box())
        {
            let n = Self::push_level(s, &it.levels.fill);
            self.fill_item_path(s, &it.fill, paint, p);
            Self::pop_n(s, n);
        }
        s.pop();
        // The clip in page space, so the children keep their absolute transforms.
        let mut page_bp = bp.clone();
        page_bp.apply_affine(xf);
        let clip = to_path(&page_bp);
        if let Some(c) = &clip {
            s.push_clip_path(c, &FillRule::NonZero);
        }
        for child in drawn_children(it) {
            self.item(s, child, xf, page);
        }
        if clip.is_some() {
            s.pop();
        }
        self.draw_mark(s, it, Some(xf), false);
        if !it.stroke.is_none()
            && let Some(p) = &path
        {
            s.push_transform(&tf(xf));
            let n = Self::push_level(s, &it.levels.stroke);
            self.stroke(s, it, &bp, p);
            Self::pop_n(s, n);
            s.pop();
        }
        for _ in 0..pushes {
            s.pop();
        }
    }

    fn draw_group_children(&mut self, s: &mut Surface, it: &Item, xf: Affine, page: Option<usize>) {
        let pushes = Self::push_group(s, it.opacity, it.blend) + Self::push_isolation(s, it);
        let through = std::mem::take(&mut self.tag_through);
        for child in drawn_children(it) {
            if through {
                self.top_item(s, child, xf, page, false);
            } else {
                self.item(s, child, xf, page);
            }
        }
        self.tag_through = through;
        self.draw_mark(s, it, Some(xf), through);
        for _ in 0..pushes {
            s.pop();
        }
    }

    fn draw_leaf_item(&mut self, s: &mut Surface, it: &Item, parent: Affine, page: Option<usize>, bp: &BezPath, path: Option<&Path>) {
        let xf = parent * it.xf;
        if let Content::Graphic(g) = &it.content
            && self.doc.is_placeholder(g)
        {
            return self.placeholder_item(s, it, g, xf, bp, path);
        }
        let pushes = Self::push_group(s, it.opacity, it.blend);
        let frame_art = self.tag_story.is_some();
        if frame_art {
            s.start_tagged(ContentTag::Artifact(Artifact::new(ArtifactType::Other, None)));
        }
        self.draw_drop_shadow(s, it, parent, xf, path);
        s.push_transform(&tf(xf));
        if !it.fill.is_none()
            && let Some(p) = path
            && let Some(paint) = self.fill_paint(&it.fill, bp.bounding_box())
        {
            let n = Self::push_level(s, &it.levels.fill);
            self.fill_item_path(s, &it.fill, paint, p);
            Self::pop_n(s, n);
        }
        if frame_art {
            s.end_tagged();
        }
        // A text frame's anchored objects are drawn under its text when they can be.
        let drawn = self.draw_leaf_content(s, it, xf, bp, path, page);
        let mut objects_later = it.is_text_frame() && !drawn;
        // A mark lies over them and belongs to the object, whose opacity applies to all of it at once.
        if objects_later && it.mark.is_some() && xf.determinant().abs() > 1e-12 {
            s.push_transform(&tf(xf.inverse()));
            self.later_objects(s, it, xf, page);
            s.pop();
            objects_later = false;
        }
        self.draw_mark(s, it, None, frame_art);
        self.draw_leaf_stroke(s, it, bp, path, frame_art);
        s.pop();
        for _ in 0..pushes {
            s.pop();
        }
        if objects_later {
            self.later_objects(s, it, xf, page);
        }
    }

    /// The objects anchored in the text frame `it` that weren't drawn with its text, on a surface in the page's space.
    fn later_objects(&mut self, s: &mut Surface, it: &Item, xf: Affine, page: Option<usize>) {
        let Some(tfr) = it.text_frame() else { return };
        let cs = self.composed(tfr.story, page);
        if let Some(ft) = cs.frame(it.id) {
            let n = Self::push_level(s, &it.levels.text);
            self.frame_objects(s, ft, tfr.story, xf * self.doc.text_local(it), page);
            Self::pop_n(s, n);
        }
    }

    /// The object drawn over `it` in a copy made for output ([`Item::mark`]): a stroked path. `xf`: from `it`'s space
    /// to the page, `None` when the surface is in that space. `artifact`: what is around the mark is tagged part by part.
    fn draw_mark(&mut self, s: &mut Surface, it: &Item, xf: Option<Affine>, artifact: bool) {
        let Some(mark) = &it.mark else { return };
        if let Some(xf) = xf {
            s.push_transform(&tf(xf));
        }
        let bp = mark.path.to_bezpath();
        self.draw_leaf_stroke(s, mark, &bp, to_path(&bp).as_ref(), artifact);
        if xf.is_some() {
            s.pop();
        }
    }

    /// A frame whose graphic is a placeholder: its fill and the crossed frame. Its own stroke and
    /// drop shadow are left out.
    fn placeholder_item(&mut self, s: &mut Surface, it: &Item, g: &designcraft_doc::Graphic, xf: Affine, bp: &BezPath, path: Option<&Path>) {
        let frame_art = self.tag_story.is_some();
        if frame_art {
            s.start_tagged(ContentTag::Artifact(Artifact::new(ArtifactType::Other, None)));
        }
        if !it.fill.is_none()
            && let Some(p) = path
            && let Some(paint) = self.fill_paint(&it.fill, bp.bounding_box())
        {
            s.push_transform(&tf(xf));
            self.fill_item_path(s, &it.fill, paint, p);
            s.pop();
        }
        self.crossed_frame(s, xf, bp, g.clip_region());
        self.draw_mark(s, it, Some(xf), false);
        if frame_art {
            s.end_tagged();
        }
    }

    /// What stands in for a graphic left out: the outline of `frame` and the diagonals of its box,
    /// which show inside the frame and inside `clip` (with its even-odd rule), the graphic's
    /// clipping path. `xf` maps both to the page, where the lines have their weight.
    pub(crate) fn crossed_frame(&mut self, s: &mut Surface, xf: Affine, frame: &BezPath, clip: Option<(BezPath, bool)>) {
        let Some(outline) = to_path(&(xf * frame.clone())) else { return };
        let color =
            self.swatch_color(designcraft_color::swatch::BLACK, 1.0).unwrap_or_else(|| device(&Color::cmyk(0.0, 0.0, 0.0, 1.0), self.color_out()));
        let clip = clip.map(|(region, even_odd)| (to_path(&(xf * region)), even_odd));
        // A degenerate clipping path shows nothing, or everything when inverted.
        let crossed = !matches!(clip, Some((None, false)));
        let clip = clip.and_then(|(region, even_odd)| Some((region?, even_odd)));
        s.set_fill(None);
        s.set_stroke(Some(Stroke { paint: color.into(), width: designcraft_doc::PLACEHOLDER_WEIGHT as f32, ..Default::default() }));
        if crossed && let Some(diagonals) = to_path(&(xf * designcraft_doc::crossbar(frame.bounding_box()))) {
            s.push_clip_path(&outline, &FillRule::NonZero);
            if let Some((region, even_odd)) = &clip {
                s.push_clip_path(region, if *even_odd { &FillRule::EvenOdd } else { &FillRule::NonZero });
            }
            s.draw_path(&diagonals);
            if clip.is_some() {
                s.pop();
            }
            s.pop();
        }
        s.draw_path(&outline);
        s.set_stroke(None);
    }

    /// Draw a cached coverage mask or the offset item silhouette as the drop shadow.
    fn draw_drop_shadow(&mut self, s: &mut Surface, it: &Item, parent: Affine, xf: Affine, path: Option<&Path>) {
        let ds = &it.effects.drop_shadow;
        if ds.on
            && let Some(mask) = self.opts.shadows.get(&it.id)
            && let Some(c) = self.swatch_color(&ds.color, 1.0)
        {
            s.push_transform(&tf(parent));
            draw_coverage(s, mask, c);
            s.pop();
        } else if ds.on
            && let Some(p) = path
            && let Some(c) = self.swatch_color(&ds.color, 1.0)
        {
            let a = self.doc.light_angle(ds.angle, ds.global_light).to_radians();
            let off = Vec2::new(-a.cos() * ds.distance, a.sin() * ds.distance);
            s.push_transform(&tf(Affine::translate(off) * xf));
            s.set_stroke(None);
            s.set_fill(Some(solid_fill(c, ds.opacity)));
            s.draw_path(p);
            s.set_fill(None);
            s.pop();
        }
    }

    /// The item's content; returns whether a text frame's anchored objects were drawn with it.
    fn draw_leaf_content(&mut self, s: &mut Surface, it: &Item, xf: Affine, bp: &BezPath, path: Option<&Path>, page: Option<usize>) -> bool {
        let doc = self.doc;
        let mut drawn = false;
        match &it.content {
            Content::Graphic(g) => {
                let level = &*g.transparency;
                let g = &drawn_graphic(it, g, self.doc);
                if let Some(p) = path {
                    s.push_clip_path(p, &FillRule::NonZero);
                    let n = Self::push_level(s, level);
                    // An explicit all-on choice is `Some(&[])`, not the file's defaults: passing
                    // `None` would embed the source's default-hidden layers and skip the rewrite
                    // error that a stale choice must raise.
                    self.graphic(s, g, it.has_pdf_layer_override().then_some(it.pdf_hidden_layers.as_slice()));
                    Self::pop_n(s, n);
                    s.pop();
                }
            }
            // A form field's widget is drawn over it in an opaque box: its frame's text would be
            // hidden in the page yet still in the file for anyone to extract (#2810). Only the
            // frames that get a widget leave their text out.
            Content::Text(_) if self.field_items.contains(&it.id) => {}
            Content::Text(tfr) => {
                let cs = self.composed(tfr.story, page);
                let level = Self::push_level(s, &it.levels.text);
                if let (Some(ft), Some(pt)) = (cs.frame(it.id), &tfr.options.path) {
                    // Type on a path: the glyphs as outlines along the path.
                    for (si, gp) in designcraft_compose::path_glyphs(&cs, ft, bp, pt) {
                        let st = &cs.styles[si as usize];
                        // A gradient spans the path's box.
                        let fill = designcraft_doc::Fill {
                            swatch: st.fill.clone(),
                            tint: st.fill_tint,
                            overprint: st.overprint_fill,
                            ..designcraft_doc::Fill::none()
                        };
                        if let (Some(paint), Some(p)) = (self.fill_paint(&fill, bp.bounding_box()), to_path(&gp)) {
                            let op = self.overprints(&st.fill, st.fill_tint, st.overprint_fill);
                            let op = self.push_overprint(s, op, false);
                            s.set_fill(Some(Fill { paint, opacity: NormalizedF32::ONE, rule: FillRule::NonZero }));
                            s.draw_path(&p);
                            s.set_fill(None);
                            if op {
                                s.pop();
                            }
                        }
                    }
                } else if let Some(ft) = cs.frame(it.id) {
                    let text = doc.story(tfr.story).map(|st| st.text.as_str()).unwrap_or("");
                    let local = doc.text_local(it);
                    if local != Affine::IDENTITY {
                        s.push_transform(&tf(local));
                    }
                    // Anchored text frames now draw inside `frame_text`: restore the host's area
                    // after, so an object drawn there doesn't clear it for the host's glyphs.
                    let area = (local.determinant().abs() > 1e-12).then(|| local.inverse().transform_rect_bbox(it.inner_bounds()));
                    let outer_area = std::mem::replace(&mut self.text_area, area);
                    // An anchored text frame's story is tagged as a story of its own, read where
                    // it is anchored (after its host when that is in a footnote or a cell).
                    let outer = self.tag_story;
                    if outer.is_some_and(|o| o != tfr.story) {
                        if let std::collections::hash_map::Entry::Vacant(e) = self.story_tags.entry(tfr.story) {
                            e.insert(Vec::new());
                            match self.tag_anchor {
                                Some((host, at)) => self.anchored_tags.entry(host).or_default().push((at, tfr.story)),
                                None => self.tags.push(TagEntry::Story(tfr.story)),
                            }
                        }
                        self.tag_story = Some(tfr.story);
                    }
                    drawn = self.frame_text(s, &cs, ft, text, xf * local, Some((page, tfr.story)));
                    self.tag_story = outer;
                    self.text_area = outer_area;
                    if local != Affine::IDENTITY {
                        s.pop();
                    }
                }
                Self::pop_n(s, level);
            }
            _ => {}
        }
        drawn
    }

    fn draw_leaf_stroke(&mut self, s: &mut Surface, it: &Item, bp: &BezPath, path: Option<&Path>, frame_art: bool) {
        if !it.stroke.is_none()
            && let Some(p) = path
        {
            if frame_art {
                s.start_tagged(ContentTag::Artifact(Artifact::new(ArtifactType::Other, None)));
            }
            let n = Self::push_level(s, &it.levels.stroke);
            self.stroke(s, it, bp, p);
            Self::pop_n(s, n);
            if frame_art {
                s.end_tagged();
            }
        }
    }

    /// Draw embedded page items after restoring the surface, retaining spread-space
    /// transforms for page culling (also for anonymous note and cell stories). `ft` is a frame of
    /// `story`.
    pub(crate) fn frame_objects(
        &mut self,
        s: &mut Surface,
        ft: &designcraft_compose::FrameText,
        story: designcraft_doc::StoryId,
        xf: Affine,
        page: Option<usize>,
    ) {
        // While tagging: the byte of each object's mark in `story` (a text frame anchored there is
        // read there).
        let marks: Vec<usize> = match self.doc.story(story) {
            Some(st) if self.tag_story.is_some() && !ft.objects.is_empty() => {
                st.text.match_indices(designcraft_doc::OBJECT_MARK).map(|(i, _)| i).collect()
            }
            _ => Vec::new(),
        };
        for (object, transform, index, clips) in anchored_objects(ft, xf) {
            // An object its clipping cells hide entirely (a nested table's object outside its
            // container cell) is left out.
            if hidden_by_cells(&clips) {
                continue;
            }
            // Objects in footnotes and cells have no anchor in `story`.
            let at = index.and_then(|i| marks.get(i)).map(|&b| (story, b));
            let outer = std::mem::replace(&mut self.tag_anchor, at);
            // The clips of every clipping cell around it, outermost first: together they keep it inside each.
            let clips: Vec<_> = clips.iter().filter_map(to_path).collect();
            for clip in &clips {
                s.push_clip_path(clip, &krilla::paint::FillRule::NonZero);
            }
            self.item(s, object, transform, page);
            for _ in &clips {
                s.pop();
            }
            self.tag_anchor = outer;
        }
    }

    /// The widest width (points) at which the export draws each asset on `views` (each a spread
    /// and the area of it a sheet shows): the items [`Exporter::visit_drawn`] visits, with a media
    /// frame as its poster. The width is the length of the image's transformed x axis, so a
    /// graphic scaled unevenly counts its horizontal scale.
    pub(super) fn drawn_widths(&mut self, views: &[(usize, Rect)]) -> HashMap<AssetId, f64> {
        let doc = self.doc;
        let mut out = HashMap::new();
        self.visit_drawn(views, &mut |drawn| match drawn {
            Drawn::Item(it, xf, _) => {
                if let Content::Graphic(g) = &it.content {
                    record_width(&drawn_graphic(it, g, doc), xf, &mut out);
                }
            }
            // A table cell's own graphic is not an item (#4331). One that doesn't show is measured too: the file holds
            // whatever is drawn, and an image without a width goes in whole.
            Drawn::Cell(g, xf, _) => record_width(g, xf, &mut out),
        });
        out
    }

    /// Calls `f` for each item the export draws on `views` (each a spread and the area of it a
    /// sheet shows), as [`Exporter::spread`] draws them: through the same layer, visibility,
    /// state, parent-page and culling rules, with the objects anchored in a drawn text frame's
    /// composed text under the frame's transform, and for each graphic cell of its tables.
    pub(super) fn visit_drawn(&mut self, views: &[(usize, Rect)], f: &mut dyn FnMut(Drawn<'_>)) {
        let doc = self.doc;
        visit_drawn(doc, &mut |sid, page| self.composed(sid, page), views, f);
    }
}

/// What [`Exporter::visit_drawn`] finds.
pub(super) enum Drawn<'a> {
    /// An item, its transform (item → spread) and the ids of the items it is drawn inside, outermost first.
    Item(&'a Item, Affine, &'a [ItemId]),
    /// The graphic of a table cell, the transform of the box it is placed in (box → spread) and the box (spread space) of
    /// what the sheet shows of it, without area when that is nothing: it is written all the same.
    Cell(&'a designcraft_doc::Graphic, Affine, Rect),
}

/// A story composed for the page it is shown on.
type Composer<'a> = dyn FnMut(StoryId, Option<usize>) -> Arc<designcraft_compose::ComposedStory> + 'a;

/// [`Exporter::visit_drawn`], with `composed` giving the stories' compositions.
fn visit_drawn(doc: &Document, composed: &mut Composer<'_>, views: &[(usize, Rect)], f: &mut dyn FnMut(Drawn<'_>)) {
    let mut stack = Vec::new();
    for &(si, clip) in views {
        for (xf, it, page) in spread_items(doc, si) {
            visit_item(doc, composed, it, xf, page, clip, &mut stack, f);
        }
    }
}

/// [`visit_drawn`] for `it` under `parent`, as [`Exporter::item`] draws it.
#[allow(clippy::too_many_arguments)]
fn visit_item(
    doc: &Document,
    composed: &mut Composer<'_>,
    it: &Item,
    parent: Affine,
    page: Option<usize>,
    clip: Rect,
    stack: &mut Vec<ItemId>,
    f: &mut dyn FnMut(Drawn<'_>),
) {
    if stack.len() >= 64 || stack.contains(&it.id) || !item_exported(it) || !reaches(it, parent, clip) {
        return;
    }
    let xf = parent * it.xf;
    f(Drawn::Item(it, xf, stack));
    stack.push(it.id);
    if !it.children().is_empty() {
        for child in drawn_children(it) {
            visit_item(doc, composed, child, xf, page, clip, stack, f);
        }
    } else if let Content::Text(tfr) = &it.content {
        let cs = composed(tfr.story, page);
        if let Some(ft) = cs.frame(it.id) {
            let text_xf = xf * doc.text_local(it);
            for (object, transform, _, clips) in anchored_objects(ft, text_xf) {
                if !hidden_by_cells(&clips) {
                    visit_item(doc, composed, object, transform, page, clip, stack, f);
                }
            }
            for (g, transform, shown) in cell_graphics(ft, text_xf) {
                f(Drawn::Cell(g, transform, shown.intersect(clip)));
            }
        }
    }
    stack.pop();
}

/// How many placed graphics an export with `opts` draws, each counted on every sheet it shows on:
/// the graphics [`visit_drawn`] finds, on items and in table cells.
pub fn drawn_graphics(doc: &Document, cache: &Cache, opts: &PdfOptions) -> Result<usize> {
    let doc = &*opts.scope.document(doc);
    let views: Vec<(usize, Rect)> = super::pipeline::page_sheets(doc, opts)?.iter().map(|sh| (sh.spread, sh.shown())).collect();
    let mut n = 0;
    visit_drawn(doc, &mut |sid, page| cache.get(doc, sid, page), &views, &mut |drawn| {
        n += usize::from(match drawn {
            Drawn::Item(it, ..) => matches!(it.content, Content::Graphic(_)),
            Drawn::Cell(_, _, shown) => shown.area() > 0.0,
        });
    });
    Ok(n)
}

/// Whether the cells that clip an anchored object (`clips`, from [`anchored_objects`]) hide it
/// entirely, as they hide a nested table's object outside its container cell: the export leaves
/// it out.
pub(super) fn hidden_by_cells(clips: &[BezPath]) -> bool {
    common_box(clips).is_some_and(|r| r.area() <= 0.0)
}

/// The box all of `clips` have in common.
pub(super) fn common_box(clips: &[BezPath]) -> Option<Rect> {
    clips.iter().map(|p| p.bounding_box()).reduce(|a, b| a.intersect(b))
}

/// The top-level items the export draws on spread `si`, back to front, each with its parent's
/// transform and, for a parent page's item, the page it shows on: for each exported layer, the
/// parent pages' items of each page, then the spread's own items.
pub(super) fn spread_items(doc: &Document, si: usize) -> Vec<(Affine, &Item, Option<usize>)> {
    let Some(sp) = doc.spreads.get(si) else { return Vec::new() };
    let first = doc.first_page_of_spread(si);
    let parents: Vec<_> = (0..sp.pages.len()).map(|pi| shown_parent_items(doc, si, pi)).collect();
    let mut out = Vec::new();
    for layer in doc.layers.iter().rev().filter(|l| layer_exported(l)) {
        for (pi, items) in parents.iter().enumerate() {
            for &(xf, it) in items {
                if it.layer == layer.id {
                    out.push((xf, &**it, Some(first + pi)));
                }
            }
        }
        out.extend(sp.items.iter().filter(|it| it.layer == layer.id).map(|it| (Affine::IDENTITY, &**it, None)));
    }
    out
}

/// Whether `it` under `parent`, with its stroke and drop shadow, reaches into `clip`: the export
/// leaves out an item that doesn't.
pub(super) fn reaches(it: &Item, parent: Affine, clip: Rect) -> bool {
    let ds = &it.effects.drop_shadow;
    let grow = it.stroke.extent() + 2.0 + if ds.on { ds.distance.abs() + ds.size.abs() } else { 0.0 };
    rects_overlap(parent.transform_rect_bbox(it.bounds()).inflate(grow, grow), clip)
}

/// The graphic the export draws for `it`'s graphic `g`: a media frame's poster, else `g`.
fn drawn_graphic(it: &Item, g: &designcraft_doc::Graphic, doc: &Document) -> designcraft_doc::Graphic {
    if it.media.is_some() { it.drawn_graphic(&doc.assets).unwrap_or_else(|| g.clone()) } else { g.clone() }
}

/// The widest width (points) `g` is drawn at under `xf`, recorded for its asset: the length of
/// the image's transformed x axis.
fn record_width(g: &designcraft_doc::Graphic, xf: Affine, out: &mut HashMap<AssetId, f64>) {
    let [a, b, ..] = (xf * g.xf).as_coeffs();
    let w = g.size.0 * a.hypot(b);
    if w.is_finite() && w > 0.0 {
        out.entry(g.asset).and_modify(|v: &mut f64| *v = v.max(w)).or_insert(w);
    }
}

/// The graphic cells of `ft` and of its footnotes' and cells' text, each with its transform (`xf`:
/// `ft`'s text space → spread; translated to the cell's inset box as `table_cell` draws it)
/// and the box (spread space) of the part the cells around it let show, without area when they hide
/// it. A graphic cell doesn't draw its text, so nothing in that is listed.
fn cell_graphics(ft: &designcraft_compose::FrameText, xf: Affine) -> Vec<(&designcraft_doc::Graphic, Affine, Rect)> {
    let mut out = Vec::new();
    let mut pending: Vec<(&designcraft_compose::FrameText, Affine, Vec<BezPath>)> = vec![(ft, xf, Vec::new())];
    while let Some((frame, transform, clips)) = pending.pop() {
        for cell in frame.tables.iter().flat_map(|t| &t.cells) {
            let mut clips = clips.clone();
            let outline = transform * cell.rect.to_path(0.1);
            if let Some(g) = &cell.graphic {
                let placed = transform * Affine::translate((cell.clip.x0, cell.clip.y0));
                if cell.clip_contents {
                    clips.push(outline);
                }
                clips.push(placed * g.xf * Rect::new(0.0, 0.0, g.size.0, g.size.1).to_path(0.1));
                out.push((g, placed, common_box(&clips).unwrap_or_default()));
            } else if let Some(frame) = cell.text.frames.first() {
                // The tables nested in the cell show only inside it.
                clips.push(outline);
                pending.push((frame, transform * cell.text_xf(), clips));
            }
        }
        for note in &frame.notes {
            if let Some(frame) = note.text.frames.first() {
                pending.push((frame, transform * Affine::translate(note.origin.to_vec2()), clips.clone()));
            }
        }
    }
    out
}

/// The objects anchored in `ft` and in its footnotes' and table cells' text, each with its
/// parent's transform (`xf`: `ft`'s text space → spread), for one anchored in `ft`'s own story its
/// index among the story's objects, and the outlines (spread space, outermost first) of the
/// cells that clip it: the cells around it with Clip Contents to Cell, and the container cells of
/// the nested tables it sits in, which clip those tables' text.
pub(super) fn anchored_objects(ft: &designcraft_compose::FrameText, xf: Affine) -> Vec<(&Item, Affine, Option<usize>, Vec<BezPath>)> {
    let mut out = Vec::new();
    // Each frame carries the outline of the cell it is the text of (`container`): the tables
    // nested in it, with what is anchored in their cells, show only inside that cell, as the
    // screen draws them.
    let mut pending: Vec<(&designcraft_compose::FrameText, Affine, bool, Vec<BezPath>, Option<BezPath>)> = vec![(ft, xf, true, Vec::new(), None)];
    while let Some((frame, transform, own, clips, container)) = pending.pop() {
        for object in &frame.objects {
            out.push((&object.object.item, transform * Affine::translate(object.origin.to_vec2()), own.then_some(object.index), clips.clone()));
        }
        for note in &frame.notes {
            if let Some(frame) = note.text.frames.first() {
                pending.push((frame, transform * Affine::translate(note.origin.to_vec2()), false, clips.clone(), None));
            }
        }
        let mut table_clips = clips.clone();
        table_clips.extend(container);
        for cell in frame.tables.iter().flat_map(|t| &t.cells) {
            if let Some(frame) = cell.text.frames.first() {
                // Clip Contents to Cell clips the cell's anchored objects as it clips its text,
                // inside the clips of the cells around it.
                let outline = transform * cell.rect.to_path(0.1);
                let mut clips = table_clips.clone();
                if cell.clip_contents {
                    clips.push(outline.clone());
                }
                pending.push((frame, transform * cell.text_xf(), false, clips, Some(outline)));
            }
        }
    }
    out
}

#[derive(PartialEq, Eq)]
struct ListKey {
    list_type: designcraft_doc::ListType,
    list_name: String,
    numbering: krilla::tagging::ListNumbering,
}

struct ListSpec {
    level: u32,
    key: ListKey,
    restart: bool,
}

struct OpenList {
    level: u32,
    key: ListKey,
    group: TagGroup,
}

fn list_numbering(pp: &designcraft_doc::ParaProps) -> krilla::tagging::ListNumbering {
    use designcraft_doc::{ListType, NumberStyle};
    use krilla::tagging::ListNumbering as L;
    match pp.list_type {
        ListType::None => L::None,
        ListType::Bullets => match pp.bullet_char.trim() {
            "\u{2022}" | "\u{25CF}" | "\u{2219}" => L::Disc,
            "\u{25E6}" | "\u{25CB}" | "\u{25EF}" => L::Circle,
            "\u{25A0}" | "\u{25AA}" | "\u{25FC}" | "\u{25FE}" => L::Square,
            _ => L::None,
        },
        ListType::Numbers => match pp.number_style {
            NumberStyle::Arabic | NumberStyle::ArabicLeadingZero | NumberStyle::ArabicThreeDigits | NumberStyle::ArabicFourDigits => L::Decimal,
            NumberStyle::UpperRoman => L::UpperRoman,
            NumberStyle::LowerRoman => L::LowerRoman,
            NumberStyle::UpperLetters => L::UpperAlpha,
            NumberStyle::LowerLetters => L::LowerAlpha,
            NumberStyle::Symbols | NumberStyle::Kanji => L::None,
        },
    }
}

fn para_list_spec(doc: &Document, pf: &designcraft_doc::ParaFormat, tag: &str) -> Option<ListSpec> {
    if pf.table.is_some() || (tag.len() == 2 && tag.starts_with('h')) || tag == "blockquote" {
        return None;
    }
    // A style mapped to a heading tag is a heading whatever its numbering: the map is
    // `pdf_para_role`'s first rule.
    if doc.xml.style_map.iter().any(|(s, t)| *s == pf.style && matches!(designcraft_doc::struct_role(t), StructRole::Heading(_))) {
        return None;
    }
    let (pp, _) = doc.styles.resolve_para(pf);
    if pp.list_type == designcraft_doc::ListType::None && tag != "li" {
        return None;
    }
    let level = pp.list_level.clamp(1, designcraft_doc::LIST_LEVELS as u32);
    let list_name = if pp.list_type == designcraft_doc::ListType::Numbers { pp.list_name.clone() } else { String::new() };
    let restart = pp.list_type == designcraft_doc::ListType::Numbers && pp.start_at.is_some();
    Some(ListSpec { level, key: ListKey { list_type: pp.list_type, list_name, numbering: list_numbering(&pp) }, restart })
}

fn close_top_list(stack: &mut Vec<OpenList>, out: &mut Vec<TagGroup>) {
    let Some(finished) = stack.pop() else { return };
    if let Some(parent) = stack.last_mut()
        && let Some(krilla::tagging::Node::Group(li)) = parent.group.children.last_mut()
    {
        if let Some(krilla::tagging::Node::Group(body)) = li.children.last_mut()
            && matches!(body.tag, krilla::tagging::TagKind::LBody(_))
        {
            body.push(finished.group);
        } else {
            let mut body = TagGroup::new(Tag::LBody);
            body.push(finished.group);
            li.push(body);
        }
    } else {
        out.push(finished.group);
    }
}

fn flush_lists(stack: &mut Vec<OpenList>, out: &mut Vec<TagGroup>) {
    while !stack.is_empty() {
        close_top_list(stack, out);
    }
}

/// The entries registered while drawing, not yet placed in the structure tree.
struct Pending {
    entries: Vec<Option<TagEntry>>,
    /// Index of each story's entry.
    stories: HashMap<StoryId, usize>,
    /// Indices of each item's Figure entries.
    items: HashMap<ItemId, Vec<usize>>,
    /// The role of each story in the document structure (its tag's meaning).
    roles: HashMap<StoryId, StructRole>,
}

impl Pending {
    fn new(entries: Vec<TagEntry>, structure: &[StructNode]) -> Self {
        let mut stories = HashMap::new();
        let mut items: HashMap<ItemId, Vec<usize>> = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            match e {
                TagEntry::Story(sid) => {
                    stories.entry(*sid).or_insert(i);
                }
                TagEntry::Figure(id, _) => items.entry(*id).or_default().push(i),
            }
        }
        let mut roles = HashMap::new();
        let mut stack: Vec<&StructNode> = structure.iter().collect();
        while let Some(node) = stack.pop() {
            if let XmlContent::Story { story } = node.content {
                roles.entry(story).or_insert(node.role);
            }
            stack.extend(&node.children);
        }
        Self { entries: entries.into_iter().map(Some).collect(), stories, items, roles }
    }
}
