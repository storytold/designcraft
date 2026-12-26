use super::text_attrs::{ace_char, clear_story_drop_cap_styles, inherits_drop_cap_style};
use super::{Arc, BTreeMap, CharAttrs, CharFormat, CharRun, El, HashMap, HashSet, Importer, ItemId, ParaFormat, Story, StoryId, Table, names, st};
impl<'r> Importer<'r> {
    // ---------- stories ----------

    pub(super) fn story(&mut self, id: StoryId, e: &El) -> Story {
        self.story_with_para(id, e, ParaFormat::default())
    }

    pub(super) fn story_with_para(&mut self, id: StoryId, e: &El, default_para: ParaFormat) -> Story {
        let source = craft_idml::model::Story::from_el(&crate::xml::to_craft(e));
        self.story_from_model(id, source, default_para)
    }

    pub(super) fn story_from_model(&mut self, id: StoryId, source: craft_idml::model::Story, default_para: ParaFormat) -> Story {
        let mut b = StoryBuilder {
            text: String::new(),
            paras: vec![default_para.clone()],
            runs: Vec::new(),
            fresh: true,
            last: CharFormat::default(),
            tables: Vec::new(),
            after_table: None,
            notes: Vec::new(),
            anchors: Vec::new(),
            xrefs: Vec::new(),
            link_srcs: Vec::new(),
            index_refs: Vec::new(),
            objects: Vec::new(),
            literal_marks: 0,
        };
        self.walk_story_nodes(&source.children, &mut b, &default_para, &CharAttrs::default(), &CharFormat::default(), None);
        let StoryBuilder { text, mut paras, runs, last, tables: tbls, notes, anchors, xrefs, index_refs, objects, link_srcs, literal_marks, .. } = b;
        if literal_marks > 0 {
            self.warnings.push(format!("{literal_marks} private-use character(s) that DesignCraft uses as text markers were left out of a story"));
        }
        for (me, start, end) in link_srcs {
            // A cell's or a footnote's story is built under the `StoryId(0)` placeholder, so a
            // range recorded against it names no story of the document (noted in review).
            if id.0 == 0 {
                self.nested_link_srcs.insert(me);
            } else {
                self.link_text_srcs.insert(me, (id, start, end));
            }
        }
        let mut chars: Vec<CharRun> = runs.into_iter().filter(|r| r.len > 0).collect();
        if chars.is_empty() {
            chars.push(CharRun { len: 0, format: last });
        }
        let mut tables = BTreeMap::new();
        let mut captions = Vec::new();
        for (pi, t, count) in tbls {
            if let Some(p) = paras.get_mut(pi) {
                p.table = Some(t.id);
                if count > 0 {
                    captions.push((pi, t.id, count, t.options.caption_position));
                }
                tables.insert(t.id, Arc::new(t));
            }
        }
        for (pi, id, count, position) in captions {
            mark_caption_paras(&mut paras, pi, id, count, position);
        }
        let notes = notes.into_iter().enumerate().map(|(i, text)| Arc::new(designcraft_doc::Footnote { id: i as u64 + 1, text })).collect();
        let mut anchor_list = Vec::new();
        for (k, (me, name)) in anchors.into_iter().enumerate() {
            let aid = (id.0 << 24) | (k as u64 + 1);
            // Only a document story's anchors can be reached. A cell's or a footnote's story is
            // built under `StoryId(0)`, so its anchors take ids from the same low range as each
            // other and belong to no story `Document::stories` or the cross-reference index
            // holds -- a link to one resolved to an id nothing owns, and the PDF then left the
            // annotation out without saying so (noted in review).
            if id.0 == 0 {
                self.nested_anchors.insert(me);
            } else {
                self.anchor_ids.insert(me, aid);
            }
            anchor_list.push(Arc::new(designcraft_doc::TextAnchor { id: aid, name }));
        }
        let mut xref_list = Vec::new();
        for (k, x) in xrefs.into_iter().enumerate() {
            self.xref_srcs.insert(x.me, (id, k));
            let format = self.xref_format_names.get(&x.format).cloned().unwrap_or_else(|| "Full Paragraph & Page Number".into());
            // The text as saved: once the destinations are known, text the format generates
            // exactly is dropped to be generated again (`drop_generated_xref_text`), and text
            // typed over it is kept, as InDesign shows it until the cross-reference is updated.
            let saved = !x.text.is_empty();
            xref_list.push(Arc::new(designcraft_doc::CrossRef { target: 0, format, text: saved.then_some(x.text), page: x.page.filter(|_| saved) }));
        }
        let optical_margin = designcraft_doc::OpticalMargin {
            on: source.optical_margin_enabled(),
            size: source
                .optical_margin_size()
                .and_then(designcraft_doc::OpticalMargin::clamp_size)
                .unwrap_or(designcraft_doc::OpticalMargin::DEFAULT_SIZE),
        };
        let mut st = Story {
            id,
            text,
            paras,
            chars,
            frames: vec![],
            direction: if source.right_to_left() { designcraft_doc::TextDirection::RightToLeft } else { designcraft_doc::TextDirection::LeftToRight },
            vertical: source.vertical(),
            optical_margin,
            frame_grid: None,
            rev: 0,
            tables,
            notes,
            endnotes: Vec::new(),
            anchors: anchor_list,
            xrefs: xref_list,
            index_refs: index_refs.into_iter().map(Arc::new).collect(),
            objects: objects.into_iter().map(Arc::new).collect(),
            editorial: Vec::new(),
            link: None,
            file_link: None,
        };
        self.read_frame_grid(&mut st, &source);
        st.fix_points();
        // Drop anything inconsistent (e.g. a table sharing a paragraph with another).
        if st.check().is_err() {
            st.tables.retain(|_, _| false);
            for p in &mut st.paras {
                p.table = None;
                p.caption_of = None;
            }
        }
        st
    }

    /// The format of the text in a `CharacterStyleRange`: its style, and its local attributes over
    /// the enclosing paragraph range's, inside a tracked change if `outer` (the enclosing format) is.
    fn range_format(&mut self, style_ref: Option<&str>, c: &El, pchars: &CharAttrs, outer: &CharFormat) -> CharFormat {
        let style = style_ref.map(|r| self.char_style_ref(r)).unwrap_or_else(|| st::NO_CHAR_STYLE.into());
        let mut over = pchars.clone();
        over.merge(&self.char_attrs(c));
        over.change = over.change.or(outer.over.change);
        CharFormat { style, over }
    }

    // `walk_story_nodes` recurses, and a debug build reserves stack for every arm's locals in a
    // function's frame, so each arm that needs more than a few is a method of its own.
    fn walk_story_nodes(
        &mut self,
        nodes: &[craft_idml::model::TextNode],
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        pchars: &CharAttrs,
        cf: &CharFormat,
        brk: Option<&str>,
    ) {
        use craft_idml::model::TextNode as Node;
        for node in nodes {
            match node {
                Node::ProcessingInstruction { target, data } => {
                    if target == "ACE"
                        && let Some(ch) = ace_char(data)
                    {
                        b.push(&ch.to_string(), cf);
                    }
                }
                Node::Paragraph(range) => self.paragraph_node(node, range, b, pf, cf),
                Node::Character(range) => self.character_node(node, range, b, pf, pchars, cf),
                Node::Content(parts) => content_node(parts, b, cf),
                Node::Break => break_node(b, pf, cf, brk),
                Node::Table(_) => self.table_node(node, b, pf, cf),
                Node::Container(container) => self.container_node(container, b, pf, pchars, cf, brk),
                Node::Anchor(anchor) => {
                    b.anchors.push((anchor.self_id().unwrap_or("").to_string(), anchor.label().unwrap_or("Anchor").to_string()));
                    b.push(&designcraft_doc::ANCHOR_MARK.to_string(), cf);
                }
                Node::PageReference(reference) => self.page_reference_node(reference, b, cf),
                Node::TextVariable(values) => {
                    let text = self.text_variable_instance(values);
                    b.push_literal(&text, cf);
                }
                Node::Item(_) | Node::Other(_) => self.object_node(node, b, pf, pchars, cf, brk),
            }
        }
    }

    fn paragraph_node(
        &mut self,
        node: &craft_idml::model::TextNode,
        range: &craft_idml::model::Range,
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        cf: &CharFormat,
    ) {
        let c = crate::xml::from_craft(node.to_el());
        let style = range.paragraph_style().map(|r| self.para_style_ref(r)).unwrap_or_else(|| pf.style.clone());
        let para = self.para_attrs(&c);
        let mut chars = self.char_attrs(&c);
        // A paragraph range inside a tracked change is part of that change.
        chars.change = chars.change.or(cf.over.change);
        let npf = ParaFormat { style, para, chars: CharAttrs::default(), table: None, caption_of: None };
        if b.fresh
            && let Some(last) = b.paras.last_mut()
        {
            *last = npf.clone();
        }
        // Text and markers outside any character range (a destination or a
        // cross-reference source at paragraph level) take the paragraph's format.
        let pcf = CharFormat { style: st::NO_CHAR_STYLE.into(), over: chars.clone() };
        self.walk_story_nodes(&range.children, b, &npf, &chars, &pcf, None);
    }

    fn character_node(
        &mut self,
        node: &craft_idml::model::TextNode,
        range: &craft_idml::model::Range,
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        pchars: &CharAttrs,
        cf: &CharFormat,
    ) {
        let c = crate::xml::from_craft(node.to_el());
        let ncf = self.range_format(range.character_style(), &c, pchars, cf);
        let bt = range.paragraph_break_type();
        b.last = ncf.clone();
        self.walk_story_nodes(&range.children, b, pf, pchars, &ncf, bt);
    }

    fn table_node(&mut self, node: &craft_idml::model::TextNode, b: &mut StoryBuilder, pf: &ParaFormat, cf: &CharFormat) {
        // `None` once the file-wide cell budget is spent: the table is not read at all rather
        // than kept as a 1 x 1 (noted in review).
        let e = crate::xml::from_craft(node.to_el());
        let captions = super::table::caption_paragraph_count(&e);
        if let Some(t) = self.table(&e) {
            b.push_table(t, captions, pf, cf);
        }
    }

    fn container_node(
        &mut self,
        container: &craft_idml::model::Container,
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        pchars: &CharAttrs,
        cf: &CharFormat,
        brk: Option<&str>,
    ) {
        match container.kind() {
            craft_idml::model::ContainerKind::HyperlinkTextSource => {
                let start = b.text.len();
                self.walk_story_nodes(&container.children, b, pf, pchars, cf, brk);
                if b.text.len() > start {
                    b.link_srcs.push((container.self_id().unwrap_or("").to_string(), start, b.text.len()));
                }
            }
            craft_idml::model::ContainerKind::Footnote => self.footnote_node(container, b, cf),
            craft_idml::model::ContainerKind::Change => self.change_node(container, b, pf, pchars, cf, brk),
            craft_idml::model::ContainerKind::XMLElement => self.walk_story_nodes(&container.children, b, pf, pchars, cf, brk),
            craft_idml::model::ContainerKind::CrossReferenceSource => self.cross_reference_node(container, b, pchars, cf),
            craft_idml::model::ContainerKind::Note | craft_idml::model::ContainerKind::EndnoteRange => {}
        }
    }

    fn footnote_node(&mut self, container: &craft_idml::model::Container, b: &mut StoryBuilder, cf: &CharFormat) {
        let container_el = crate::xml::from_craft(container.to_el());
        let mut note = self.story(StoryId(0), &container_el);
        let sep = self.footnote_options.separator.clone();
        if !sep.is_empty() && note.text.starts_with(&sep) {
            note.delete(0..sep.len());
        }
        b.notes.push(note);
        let mut rcf = cf.clone();
        rcf.over.position = None;
        b.push(&designcraft_doc::FOOTNOTE_REF.to_string(), &rcf);
    }

    fn change_node(
        &mut self,
        container: &craft_idml::model::Container,
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        pchars: &CharAttrs,
        cf: &CharFormat,
        brk: Option<&str>,
    ) {
        let mut ncf = cf.clone();
        match container.change_kind() {
            Some(craft_idml::model::TrackedChangeKind::Deleted) => ncf.over.change = Some(designcraft_doc::ChangeMark::Deleted),
            Some(craft_idml::model::TrackedChangeKind::Inserted) => ncf.over.change = Some(designcraft_doc::ChangeMark::Inserted),
            _ => {}
        }
        self.walk_story_nodes(&container.children, b, pf, pchars, &ncf, brk);
    }

    fn cross_reference_node(&mut self, container: &craft_idml::model::Container, b: &mut StoryBuilder, pchars: &CharAttrs, cf: &CharFormat) {
        let page_variables: Vec<_> = self.xref_page_vars.iter().cloned().collect();
        let saved = craft_idml::model::SavedCrossReference::from_container(container, &page_variables);
        let mut text = String::new();
        let mut page = None;
        for part in saved.parts {
            match part {
                craft_idml::model::SavedCrossReferencePart::Text(value) => text.push_str(&value),
                craft_idml::model::SavedCrossReferencePart::PageNumber { result_text } => {
                    text.push_str(designcraft_doc::xref::PAGE_NUM_BLOCK);
                    if page.is_none() {
                        page = result_text;
                    }
                }
            }
        }
        b.xrefs.push(XrefSource { me: saved.self_id.unwrap_or_default(), format: saved.applied_format.unwrap_or_default(), text, page });
        let f = saved.character_range.map_or_else(
            || cf.clone(),
            |range| {
                let style = range.character_style().map(str::to_owned);
                let el = crate::xml::from_craft(craft_idml::model::TextNode::Character(range).to_el());
                self.range_format(style.as_deref(), &el, pchars, cf)
            },
        );
        b.push(&designcraft_doc::XREF_MARK.to_string(), &f);
    }

    fn page_reference_node(&mut self, reference: &craft_idml::model::PageReference, b: &mut StoryBuilder, cf: &CharFormat) {
        use designcraft_doc::index::IndexRange as R;
        let topic = reference.referenced_topic().and_then(|r| self.index_topics.get(r)).cloned().unwrap_or_default();
        let range = match reference.reference_type() {
            Some("ToEndOfStory" | "ToEndOfDocument" | "ToEndOfSection") => R::ToEndOfStory,
            Some("ForNextNParagraphs") => R::NextParagraphs(reference.limit().unwrap_or(1.0).max(1.0) as u32),
            Some("SuppressPageNumbers") => R::SuppressPageRange,
            _ => R::CurrentPage,
        };
        b.index_refs.push(designcraft_doc::IndexRef { topics: topic.path, sort: topic.sort, range });
        b.push(&designcraft_doc::INDEX_MARK.to_string(), cf);
    }

    /// An anchored page item, or an element the model doesn't type, whose text is still read.
    fn object_node(
        &mut self,
        node: &craft_idml::model::TextNode,
        b: &mut StoryBuilder,
        pf: &ParaFormat,
        pchars: &CharAttrs,
        cf: &CharFormat,
        brk: Option<&str>,
    ) {
        let c = crate::xml::from_craft(node.to_el());
        match c.local() {
            // Anchored page items, including groups containing text frames.
            "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "Group" | "TextFrame" => {
                if let Some(item) = self.item(&c, designcraft_geom::Affine::IDENTITY) {
                    use designcraft_doc::anchored::AnchorAlign as A;
                    // Each setting the item leaves unset comes from its object style chain,
                    // then from the IDML defaults.
                    let style_chain = self.object_style_chain(&c);
                    let levels: Vec<&El> = std::iter::once(&c).chain(style_chain.iter()).collect();
                    let model_levels: Vec<_> = levels.iter().map(|level| crate::xml::to_craft(level)).collect();
                    let model_refs: Vec<_> = model_levels.iter().collect();
                    let anchored = craft_idml::model::AnchoredObjectValues::from_elements(&model_refs);
                    let position = match anchored.position.as_str() {
                        "AboveLine" => designcraft_doc::AnchorPosition::AboveLine {
                            align: match anchored.horizontal_alignment.as_str() {
                                "CenterAlign" => A::Center,
                                "RightAlign" => A::Right,
                                _ => A::Left,
                            },
                            space_before: anchored.space_above,
                            space_after: anchored.y_offset,
                        },
                        "Anchored" => {
                            let col = match anchored.horizontal_alignment.as_str() {
                                "CenterAlign" => 1,
                                "RightAlign" => 2,
                                _ => 0,
                            };
                            let row = match anchored.vertical_alignment.as_str() {
                                "CenterAlign" => 1,
                                "BottomAlign" => 2,
                                _ => 0,
                            };
                            designcraft_doc::AnchorPosition::Custom {
                                x_relative: names::anchor_rel_in(&anchored.horizontal_reference),
                                y_relative: names::anchor_rel_in(&anchored.vertical_reference),
                                // IDML measures a left-aligned object's X offset leftwards.
                                x_offset: if col == 0 { 0.0 - anchored.x_offset } else { anchored.x_offset },
                                y_offset: anchored.y_offset,
                                object_point: names::anchor_in(&anchored.anchor_point),
                                ref_point: row * 3 + col,
                                keep_within_column: anchored.pin_position,
                                spine_relative: anchored.spine_relative,
                            }
                        }
                        _ => designcraft_doc::AnchorPosition::Inline { y_offset: anchored.y_offset },
                    };
                    b.objects.push(designcraft_doc::AnchoredObject::new(item, position));
                    b.push(&designcraft_doc::OBJECT_MARK.to_string(), cf);
                }
            }
            "Properties" | "Note" | "StoryPreference" | "InCopyExportOption" => {}
            _ => {
                if let craft_idml::model::TextNode::Other(other) = node {
                    let nested = craft_idml::model::Story::from_el(other);
                    self.walk_story_nodes(&nested.children, b, pf, pchars, cf, brk);
                }
            }
        }
    }

    pub(super) fn link_threads(&mut self) {
        let threads = std::mem::take(&mut self.ctx.threads);
        let by_self: HashMap<String, ItemId> = self.item_ids.clone();
        let mut per_story: BTreeMap<StoryId, Vec<usize>> = BTreeMap::new();
        for (i, (id, story, _, _)) in threads.iter().enumerate() {
            let sid = self.story_ids.get(story).copied().or_else(|| self.frame_story(*id));
            if let Some(sid) = sid {
                per_story.entry(sid).or_default().push(i);
            }
        }
        for (sid, idx) in per_story {
            let members: HashSet<ItemId> = idx.iter().map(|i| threads[*i].0).collect();
            let next_of: HashMap<ItemId, ItemId> =
                idx.iter().filter_map(|i| by_self.get(&threads[*i].3).filter(|n| members.contains(n)).map(|n| (threads[*i].0, *n))).collect();
            let has_prev: HashSet<ItemId> = next_of.values().copied().collect();
            let mut order = Vec::new();
            let mut seen = HashSet::new();
            for i in &idx {
                let head = threads[*i].0;
                if has_prev.contains(&head) || seen.contains(&head) {
                    continue;
                }
                let mut cur = Some(head);
                while let Some(c) = cur {
                    if !seen.insert(c) {
                        break;
                    }
                    order.push(c);
                    cur = next_of.get(&c).copied();
                }
            }
            for i in &idx {
                let f = threads[*i].0;
                if seen.insert(f) {
                    order.push(f);
                }
            }
            if let Some(s) = self.stories.get_mut(&sid) {
                s.frames = order;
            }
        }
        // With every frame in its story, the stories set along a path are known.
        self.path_tables_to_text();
    }

    /// Type on a path sets one line along the path and can't hold a table: a story whose frames
    /// are all on paths gets its tables as text, cells separated by tabs and rows by returns, with
    /// a warning. In a story that also has another frame, the tables are set there.
    fn path_tables_to_text(&mut self) {
        // Each story with a frame → whether one of its frames can hold a table.
        let mut holds_tables: std::collections::BTreeMap<StoryId, bool> = Default::default();
        let mut mark = |i: &designcraft_doc::Item| {
            if let Some(tf) = i.text_frame() {
                *holds_tables.entry(tf.story).or_default() |= tf.options.holds_tables();
            }
        };
        for sp in self.spreads.iter().chain(self.parents.iter()) {
            for it in &sp.items {
                it.walk(&mut mark);
            }
        }
        // Anchored frames are kept in their story's objects, a cell's or a note's included.
        let mut texts: Vec<&Story> = self.stories.values().collect();
        while let Some(st) = texts.pop() {
            texts.extend(st.notes.iter().chain(&st.endnotes).map(|n| &n.text));
            texts.extend(st.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)));
            for o in &st.objects {
                o.item.walk(&mut mark);
            }
        }
        let anchor = designcraft_doc::TABLE_ANCHOR.len_utf8();
        for sid in holds_tables.into_iter().filter(|(_, holds)| !holds).map(|(sid, _)| sid) {
            let Some(st) = self.stories.get_mut(&sid) else { continue };
            let done = st.tables_to_text();
            if done.is_empty() {
                continue;
            }
            // Hyperlink sources were recorded as byte ranges of the story with its tables.
            for (at, len) in done.iter().copied() {
                let moved = |x: usize| if x >= at + anchor { x - anchor + len } else { x };
                for (story, start, end) in self.link_text_srcs.values_mut() {
                    if *story == sid {
                        (*start, *end) = (moved(*start), moved(*end));
                    }
                }
            }
            let name = self.story_ids.iter().find(|(_, v)| **v == sid).map_or("?", |(k, _)| k.as_str());
            let warning = format!("IDML: story {name} is text on a path; {} table(s) converted to text", done.len());
            self.warnings.push(warning.clone());
            self.story_warnings.entry(sid).or_default().push(warning);
        }
    }

    fn frame_story(&self, id: ItemId) -> Option<StoryId> {
        fn find(items: &designcraft_doc::ItemList, id: ItemId) -> Option<StoryId> {
            for it in items {
                let mut r = None;
                it.walk(&mut |i| {
                    if i.id == id {
                        r = i.text_frame().map(|t| t.story);
                    }
                });
                if r.is_some() {
                    return r;
                }
            }
            None
        }
        self.spreads.iter().chain(self.parents.iter()).find_map(|s| find(&s.items, id))
    }

    /// A nested style list replaces the one a style or paragraph inherits, and with it the drop
    /// cap style (the list's leading "through 1 Dropcap" entry, read into the drop cap style). A
    /// list of its own without that entry clears an inherited drop cap style.
    pub(super) fn clear_inherited_drop_cap_styles(&mut self) {
        let clears = |a: &designcraft_doc::ParaAttrs| a.drop_cap_style.is_none() && a.nested_styles.is_some();
        let cleared: Vec<String> = self
            .styles
            .paragraph
            .iter()
            .filter(|s| clears(&s.para) && inherits_drop_cap_style(&self.styles, s.based_on.as_deref()))
            .map(|s| s.name.clone())
            .collect();
        for name in cleared {
            if let Some(s) = self.styles.para_mut(&name) {
                s.para.drop_cap_style = Some(st::NO_CHAR_STYLE.into());
            }
        }
        for story in self.stories.values_mut() {
            clear_story_drop_cap_styles(&self.styles, story, 0);
        }
    }
}

fn content_node(parts: &[craft_idml::model::ContentPart], b: &mut StoryBuilder, cf: &CharFormat) {
    for part in parts {
        match part {
            craft_idml::model::ContentPart::Text(text) => {
                let text: String = text
                    .chars()
                    .filter(|c| *c != '\u{FEFF}')
                    .map(|c| if c == '\n' || c == '\r' || c == '\u{2029}' { st::FORCED_LINE_BREAK } else { c })
                    .collect();
                b.push_literal(&text, cf);
            }
            craft_idml::model::ContentPart::Ace(ace) => {
                if let Some(ch) = ace_char(&ace.code().to_string()) {
                    b.push(&ch.to_string(), cf);
                }
            }
            craft_idml::model::ContentPart::Pi { .. } => {}
        }
    }
}

/// A character that stands for something held outside the story text (a note, a table, an index
/// reference...). Only the element that carries the payload may add it: written literally in
/// `Content`, it would take the entry of the next real one.
fn is_payload_mark(c: char) -> bool {
    use designcraft_doc as doc;
    [st::TABLE_ANCHOR, doc::FOOTNOTE_REF, doc::ENDNOTE_REF, doc::NOTE_MARK, doc::ANCHOR_MARK, doc::XREF_MARK, doc::INDEX_MARK, doc::OBJECT_MARK]
        .contains(&c)
}

fn break_node(b: &mut StoryBuilder, pf: &ParaFormat, cf: &CharFormat, brk: Option<&str>) {
    // A column, frame or page break ends its paragraph like a return does.
    if let Some(t) = brk {
        let ch = match t {
            "NextColumn" => st::COLUMN_BREAK,
            "NextFrame" => st::FRAME_BREAK,
            "NextOddPage" => st::ODD_PAGE_BREAK,
            "NextEvenPage" => st::EVEN_PAGE_BREAK,
            _ => st::PAGE_BREAK,
        };
        b.push(&ch.to_string(), cf);
    }
    b.push("\n", cf);
    b.paras.push(pf.clone());
    b.fresh = true;
}

struct StoryBuilder {
    text: String,
    paras: Vec<ParaFormat>,
    runs: Vec<CharRun>,
    /// The current paragraph has no content yet (its format can still be set by a range).
    fresh: bool,
    last: CharFormat,
    /// Tables by anchor paragraph index, with the caption paragraph count each claims.
    tables: Vec<(usize, Table, usize)>,
    /// Content after a table anchor starts a new paragraph (with this format).
    after_table: Option<ParaFormat>,
    /// Footnote texts in reference order.
    notes: Vec<Story>,
    /// Text destinations (Self, name) and cross-reference sources (Self, format Self) in order.
    anchors: Vec<(String, String)>,
    index_refs: Vec<designcraft_doc::IndexRef>,
    /// Marker characters found written in `Content` and left out.
    literal_marks: usize,
    xrefs: Vec<XrefSource>,
    /// `HyperlinkTextSource` Self and the byte range of the text it wrapped (#1446).
    link_srcs: Vec<(String, usize, usize)>,
    objects: Vec<designcraft_doc::AnchoredObject>,
}

/// A cross-reference source as saved: its id, its format's id, and its text with each page number
/// as `<pageNum />` (and the page it last showed).
struct XrefSource {
    me: String,
    format: String,
    text: String,
    page: Option<String>,
}

impl StoryBuilder {
    /// [`Self::push`] for text read from the file, which may hold our marker characters literally.
    fn push_literal(&mut self, s: &str, f: &CharFormat) {
        let kept: String = s.chars().filter(|&c| !is_payload_mark(c)).collect();
        self.literal_marks += s.chars().count() - kept.chars().count();
        self.push(&kept, f);
    }

    /// A table gets an anchor paragraph of its own.
    fn push_table(&mut self, t: Table, captions: usize, pf: &ParaFormat, cf: &CharFormat) {
        let para_empty = self.text.rsplit('\n').next().is_none_or(str::is_empty);
        if !para_empty {
            self.after_table = None;
            self.push("\n", cf);
            self.paras.push(pf.clone());
        }
        self.after_table = None;
        self.push(&st::TABLE_ANCHOR.to_string(), cf);
        self.tables.push((self.paras.len() - 1, t, captions));
        self.after_table = Some(pf.clone());
        self.fresh = false;
    }

    fn push(&mut self, s: &str, f: &CharFormat) {
        if s.is_empty() {
            return;
        }
        if let Some(pf) = self.after_table.take()
            && !s.starts_with('\n')
        {
            self.push("\n", f);
            self.paras.push(pf);
        }
        self.text.push_str(s);
        if !s.contains('\n') || s.len() > 1 {
            self.fresh = false;
        }
        match self.runs.last_mut() {
            Some(r) if r.format == *f => r.len += s.len(),
            _ => self.runs.push(CharRun { len: s.len(), format: f.clone() }),
        }
    }
}

/// Flags up to `count` paragraphs beside table `id`'s anchor paragraph `anchor` as its caption: the
/// ones before it for a `Before` caption, after it otherwise. The run stops at another table's
/// anchor or another table's caption, and at the story's edge.
fn mark_caption_paras(paras: &mut [ParaFormat], anchor: usize, id: u64, count: usize, position: designcraft_doc::CaptionPosition) {
    let step = |i: usize| match position {
        designcraft_doc::CaptionPosition::Before => i.checked_sub(1),
        designcraft_doc::CaptionPosition::After => i.checked_add(1),
    };
    let mut at = anchor;
    for _ in 0..count {
        let Some(next) = step(at) else { break };
        let Some(p) = paras.get_mut(next).filter(|p| p.table.is_none() && p.caption_of.is_none()) else { break };
        p.caption_of = Some(id);
        at = next;
    }
}

/// Deepest table-in-cell or note nesting the drop cap pass walks into.
pub(super) const MAX_STORY_NESTING: usize = 32;

/// Most bytes of composite font names the grids of one file may hold between them: room for a
/// name of a few dozen bytes in every story a package can have.
pub(crate) const MAX_GRID_FONT_BYTES: usize = 4 << 20;

impl<'r> Importer<'r> {
    /// Gives `st` the frame grid of a story whose `StoryPreference` has `FrameType="FrameGridType"`:
    /// its `GridDataInformation` (the cell size, scales in percent and aki, and the format Apply Grid
    /// Format copies), with our defaults for what it leaves out. Other stories have none.
    ///
    /// Its own call, so the grid's locals stay out of `story_from_model`, which runs once for each
    /// level of nested tables and notes.
    #[inline(never)]
    fn read_frame_grid(&mut self, st: &mut Story, source: &craft_idml::model::Story) {
        // A cell's or a note's text (built under the `StoryId(0)` placeholder) is in its story's grid.
        if st.id.0 == 0 {
            return;
        }
        if source.preference().and_then(|p| p.get("FrameType").map(str::to_string)).as_deref() != Some("FrameGridType") {
            return;
        }
        let data = source.children.iter().find_map(|c| match c {
            craft_idml::model::TextNode::Other(e) if e.local() == "GridDataInformation" => Some(crate::xml::from_craft(e.clone())),
            _ => None,
        });
        st.frame_grid = Some(self.grid_data_in(data.as_ref()));
    }

    /// The name of composite font `id` for a grid that refers to it, or `None` once the grids of
    /// this file hold [`MAX_GRID_FONT_BYTES`] of such names: that grid is read without a font of
    /// its own, and the file is told once.
    fn grid_composite_font(&mut self, id: &str) -> Option<String> {
        let name = self.composite_names.get(id)?;
        let held = self.grid_font_bytes.saturating_add(name.len());
        if held > MAX_GRID_FONT_BYTES {
            // Spent for good, so the warning is said once and no later grid is read differently
            // from the one before it.
            if self.grid_font_bytes != usize::MAX {
                self.grid_font_bytes = usize::MAX;
                self.warnings.push(format!(
                    "the frame grids in this file name composite fonts in more than {MAX_GRID_FONT_BYTES} bytes between them: the rest were read without a composite font of their own"
                ));
            }
            return None;
        }
        self.grid_font_bytes = held;
        Some(name.clone())
    }

    /// A `GridDataInformation` (a story's) or `StoryGridDataInformation` (the document's default for new
    /// frame grids), with our defaults for what it leaves out. Its font is read as the text's is: a
    /// composite font by its reference.
    pub(super) fn grid_data_in(&mut self, gd: Option<&El>) -> designcraft_doc::FrameGrid {
        let mut g = designcraft_doc::FrameGrid::default();
        if let Some(gd) = gd {
            let set = |v: &mut f64, k: &str, scale: f64| {
                if let Some(n) = gd.num(k) {
                    *v = n / scale;
                }
            };
            set(&mut g.size, "PointSize", 1.0);
            set(&mut g.h_scale, "HorizontalScale", 100.0);
            set(&mut g.v_scale, "VerticalScale", 100.0);
            set(&mut g.char_aki, "CharacterAki", 1.0);
            set(&mut g.line_aki, "LineAki", 1.0);
            g.format.font = gd.prop("AppliedFont").and_then(|f| {
                let family = f.split('\t').next().unwrap_or(&f).trim_matches(['\n', '\r']);
                if self.composite_names.contains_key(family.trim()) { self.grid_composite_font(family.trim()) } else { names::font_family_in(family) }
            });
            // "Nothing" is no style, as on text.
            g.format.font_style = gd.prop("FontStyle").filter(|s| !matches!(s.trim(), "" | "Nothing" | "$ID/Nothing"));
            if let Some(v) = gd.get("LineAlignment").and_then(crate::cjk::grid_line_alignment_in) {
                g.format.line_alignment = v;
            }
            // `None` is no alignment; a value we don't know keeps the default, as the other two do.
            match gd.get("GridAlignment").map(str::trim) {
                Some("None") => g.format.grid_alignment = None,
                Some(v) => {
                    if let Some(r) = crate::cjk::grid_character_alignment_in(v) {
                        g.format.grid_alignment = Some(r);
                    }
                }
                None => {}
            }
            if let Some(v) = gd.get("CharacterAlignment").and_then(crate::cjk::grid_character_alignment_in) {
                g.format.character_alignment = v;
            }
        }
        g.sanitized()
    }
}
