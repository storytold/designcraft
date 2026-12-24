use super::common::{change_type, color_percent, uid, with_props, xref_format_self};
use super::{CHAR_BUILTINS, CharFormat, El, Ex, ListType, NO_CHAR_ID, Node, PARA_BUILTINS, ParaAttrs, ParaFormat, Story, names, st};

impl<'a> Ex<'a> {
    /// `<GraphicLayerOption>` of a placed graphic: its layer attributes and nested layer tree.
    pub(super) fn layer_option_el(&mut self, options: &designcraft_doc::GraphicLayerOptions) -> El {
        let model = craft_idml::model::GraphicLayerOptions {
            attributes: options.attributes.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
            layers: options.layers.iter().map(|layer| layer.iter().map(|(key, value)| (key.clone(), value.clone())).collect()).collect(),
            parents: options.parents.clone(),
        };
        let self_id = self.fresh();
        crate::xml::from_craft(model.to_el(&self_id, || self.fresh()))
    }

    /// `<Index>`: nested topics with their See / See also cross-references.
    pub(super) fn index_el(&mut self) -> El {
        let model = craft_idml::model::IndexValues {
            topics: self.index_topics.clone(),
            cross_references: self
                .index_xrefs
                .iter()
                .map(|(from, reference_type, target)| craft_idml::model::IndexCrossReferenceValues {
                    from: from.clone(),
                    reference_type: (*reference_type).into(),
                    target: target.clone(),
                })
                .collect(),
        };
        crate::xml::from_craft(model.to_el(|| self.fresh()))
    }

    /// The document's footnote options as IDML's `FootnoteOption` (custom marks written as Symbols,
    /// InDesign's nearest style).
    pub(super) fn footnote_option_el(&self) -> El {
        let o = &self.d.footnote_options;
        let marker = if o.ref_char_style == st::NO_CHAR_STYLE {
            NO_CHAR_ID.to_string()
        } else {
            names::style_self("CharacterStyle", CHAR_BUILTINS, &o.ref_char_style)
        };
        let restart = names::NOTE_RESTART.iter().find(|r| r.0 == o.restart).map_or("DontRestart", |r| r.1);
        let affix = names::NOTE_AFFIX.iter().find(|r| r.0 == o.affix_in).map_or("NoPrefixSuffix", |r| r.1);
        // Custom marks: InDesign's nearest style is Symbols; the marks themselves go in a document
        // label (`FOOTNOTE_MARKS_LABEL`) for DesignCraft to read back.
        let style = if o.custom().is_some() { designcraft_doc::NumberStyle::Symbols } else { o.style };
        let values = craft_idml::model::FootnotePreferences {
            start_at: Some(f64::from(o.start_at)),
            prefix: Some(o.prefix.clone()),
            suffix: Some(o.suffix.clone()),
            paragraph_style: Some(names::style_self("ParagraphStyle", PARA_BUILTINS, &o.para_style)),
            marker_style: Some(marker),
            separator: Some(o.separator.clone()),
            space_between: Some(o.space_between),
            space_before: Some(o.space_before),
            first_baseline: Some(names::first_baseline_out(o.first_baseline).into()),
            first_baseline_minimum: Some(o.first_baseline_min),
            span_columns: Some(o.span_columns),
            rule_on: Some(o.rule.on),
            rule_weight: Some(o.rule.weight),
            rule_tint: Some(color_percent(o.rule.tint)),
            rule_left_indent: Some(o.rule.left_indent),
            rule_width: Some(o.rule.width),
            rule_offset: Some(o.rule.offset),
            rule_color: Some(self.sw(&o.rule.color)),
            numbering_style: Some(names::number_style_out(style).into()),
            restart_numbering: Some(restart.into()),
            show_prefix_suffix: Some(affix.into()),
            marker_positioning: Some(names::note_marker_out(o.ref_position).into()),
        };
        crate::xml::from_craft(values.to_el())
    }

    /// `<Footnote>`: the footnote's paragraphs, the first starting with the footnote number marker
    /// and the separator (as InDesign stores them).
    fn footnote_el(&mut self, note: &Story) -> El {
        let mut el = El::new("Footnote");
        let mut paras = self.story_paras(note);
        let lead = vec![Node::Pi("ACE".into(), "4".into()), Node::Text(self.d.footnote_options.separator.clone())];
        if let Some(Node::El(csr)) =
            paras.first_mut().and_then(|p| p.children.iter_mut().find(|n| matches!(n, Node::El(e) if e.name == "CharacterStyleRange")))
        {
            match csr.children.iter_mut().find_map(|n| match n {
                Node::El(c) if c.name == "Content" => Some(c),
                _ => None,
            }) {
                Some(c) => {
                    c.children.splice(0..0, lead);
                }
                None => {
                    let mut c = El::new("Content");
                    c.children = lead;
                    csr.children.insert(0, Node::El(c));
                }
            }
        }
        for p in paras {
            el.push(p);
        }
        el
    }

    // ---------- stories ----------

    pub(super) fn story_el(&mut self, s: &Story) -> El {
        let toc = self.toc_styles.iter().find(|t| t.stories.contains(&s.id)).map_or("n", |t| t.self_id.as_str());
        let mut el = El::new("Story").attr("Self", uid(s.id.0)).attr("AppliedTOCStyle", toc).attr("TrackChanges", "false").attr("StoryTitle", "$ID/");
        el.push(crate::xml::from_craft(
            craft_idml::model::StoryPreference {
                optical_margin_alignment: s.optical_margin.on,
                optical_margin_size: designcraft_doc::OpticalMargin::clamp_size(s.optical_margin.size)
                    .unwrap_or(designcraft_doc::OpticalMargin::DEFAULT_SIZE),
                vertical: s.vertical,
                right_to_left: s.direction == designcraft_doc::TextDirection::RightToLeft,
            }
            .to_el(),
        ));
        for psr in self.story_paras(s) {
            el.push(psr);
        }
        el
    }

    /// Write an index reference and record any cross-reference it declares.
    fn index_reference(&mut self, s: &Story, k: usize) -> Option<El> {
        if let Some(r) = s.index_refs.get(k).filter(|r| !r.topics.is_empty()) {
            use designcraft_doc::index::IndexRange as R;
            for n in 1..=r.topics.len() {
                // A shared topic has one key: keep the first reference's
                // value (even empty), rather than inventing a merged key.
                self.index_topics.entry(r.topics[..n].to_vec()).or_insert_with(|| r.sort.get(n - 1).cloned().unwrap_or_default());
            }
            let (kind, limit) = match &r.range {
                R::CurrentPage => (Some("CurrentPage"), None),
                R::ToEndOfStory => (Some("ToEndOfStory"), None),
                R::NextParagraphs(n) => (Some("ForNextNParagraphs"), Some(*n)),
                R::SuppressPageRange => (Some("SuppressPageNumbers"), None),
                R::See(t) => {
                    self.index_xrefs.push((r.topics.clone(), "See", t.clone()));
                    (None, None)
                }
                R::SeeAlso(t) => {
                    self.index_xrefs.push((r.topics.clone(), "SeeAlso", t.clone()));
                    (Some("CurrentPage"), None)
                }
            };
            if let Some(kind) = kind {
                let model = craft_idml::model::PageReference::to_el(
                    &self.fresh(),
                    kind,
                    &craft_idml::model::IndexValues::topic_self(&r.topics),
                    k + 1,
                    limit,
                );
                return Some(crate::xml::from_craft(model));
            }
        }
        None
    }

    fn anchored_object(&mut self, s: &Story, k: usize) -> Option<El> {
        if let Some(o) = s.objects.get(k) {
            let mut e = self.item_el(&o.item, o.item.xf);
            use designcraft_doc::anchored::AnchorAlign as A;
            let setting = match &o.position {
                designcraft_doc::AnchorPosition::Inline { y_offset } => craft_idml::model::AnchoredObjectSetting::inline_position(*y_offset).to_el(),
                designcraft_doc::AnchorPosition::AboveLine { align, space_before, space_after } => {
                    craft_idml::model::AnchoredObjectSetting::above_line(
                        match align {
                            A::Left => "LeftAlign",
                            A::Center => "CenterAlign",
                            A::Right => "RightAlign",
                        },
                        *space_before,
                        *space_after,
                    )
                    .to_el()
                }
                designcraft_doc::AnchorPosition::Custom {
                    x_relative,
                    y_relative,
                    x_offset,
                    y_offset,
                    object_point,
                    ref_point,
                    keep_within_column,
                    spine_relative,
                } => craft_idml::model::AnchoredObjectSetting::anchored(
                    names::anchor_out(*object_point),
                    names::anchor_rel_out(*x_relative, false),
                    names::anchor_rel_out(*y_relative, true),
                    ["LeftAlign", "CenterAlign", "RightAlign"][(*ref_point % 3) as usize],
                    ["TopAlign", "CenterAlign", "BottomAlign"][(*ref_point / 3).min(2) as usize],
                    // IDML measures a left-aligned object's X offset leftwards.
                    if *ref_point % 3 == 0 { 0.0 - *x_offset } else { *x_offset },
                    *y_offset,
                    *keep_within_column,
                    *spine_relative,
                )
                .to_el(),
            };
            e.push(crate::xml::from_craft(setting));
            return Some(e);
        }
        None
    }

    fn apply_tracked_changes(
        &mut self,
        f: &CharFormat,
        csrs: &mut [El],
        para_br: bool,
        runs: &[(std::ops::Range<usize>, &CharFormat)],
        para_end: usize,
    ) {
        // Tracked changes wrap the text they mark.
        if let Some(kind) = change_type(f.over.change) {
            for c in csrs.iter_mut().filter(|c| c.name == "CharacterStyleRange" && !c.children.is_empty()) {
                let mut ch = crate::xml::from_craft(craft_idml::model::tracked_change_el(&self.fresh(), kind, Vec::new()));
                ch.children = std::mem::take(&mut c.children);
                c.push(ch);
            }
        }
        if para_br && let Some(c) = csrs.last_mut() {
            let nl = runs
                .get(runs.partition_point(|(rr, _)| rr.end <= para_end))
                .filter(|(rr, _)| rr.start <= para_end)
                .and_then(|(_, nf)| change_type(nf.over.change));
            match nl {
                None => c.push(El::new("Br")),
                Some(kind) => match c.children.last_mut() {
                    Some(Node::El(ch)) if ch.name == "Change" && ch.get("ChangeType") == Some(kind) => ch.push(El::new("Br")),
                    _ => {
                        let mut ch = crate::xml::from_craft(craft_idml::model::tracked_change_el(&self.fresh(), kind, Vec::new()));
                        ch.push(El::new("Br"));
                        c.push(ch);
                    }
                },
            }
        }
    }

    /// `ParagraphStyleRange`s of a story (or a table cell's story).
    pub(super) fn story_paras(&mut self, s: &Story) -> Vec<El> {
        let ranges = s.para_ranges();
        let n = ranges.len();
        // The runs and the marker offsets, once: each paragraph (and each marker) searched them from the start.
        let runs: Vec<(std::ops::Range<usize>, &CharFormat)> = s.runs().collect();
        let mut marks = Marks::of(s);
        marks.line_styles = self.line_style_overlays(s);
        marks.note_ruby = self.note_mark_ruby(s);
        ranges.into_iter().enumerate().map(|(pi, r)| self.story_para(s, pi, r, pi + 1 == n, &runs, &marks)).collect()
    }

    /// The ranges of `s`'s nested line styles that supply ruby or conditions, by paragraph (empty
    /// when none has such a style). IDML keeps neither on a character style, and the lines are
    /// only known to composition, so the story is composed when one of its paragraphs has such a
    /// style.
    fn line_style_overlays(&mut self, s: &Story) -> Vec<Vec<(std::ops::Range<usize>, String)>> {
        let styles = &self.d.styles;
        let paras = s.para_ranges();
        let wanted: Vec<usize> = paras
            .iter()
            .zip(&s.paras)
            .enumerate()
            .filter(|(_, (r, pf))| {
                !r.is_empty()
                    && styles.resolve_para(pf).0.nested_line_styles.iter().any(|n| {
                        let a = styles.char_style_attrs(&n.style);
                        n.lines > 0 && (a.ruby.is_some() || a.conditions.is_some())
                    })
            })
            .map(|(pi, _)| pi)
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        let composed = self.compose_top_level(s);
        let mut by_para = vec![Vec::new(); paras.len()];
        for range in composed.line_style_ranges {
            if let Some(para) = by_para.get_mut(paras.partition_point(|p| p.end <= range.0.start)) {
                para.push(range);
            }
        }
        // A laid out paragraph may have no range: its first lines take no style, and it ends there.
        let mut laid = vec![false; paras.len()];
        for line in composed.frames.iter().flat_map(|f| &f.lines) {
            if let Some(slot) = laid.get_mut(line.para) {
                *slot = true;
            }
        }
        if wanted.iter().any(|&pi| by_para.get(pi).is_none_or(Vec::is_empty) && laid.get(pi) != Some(&true)) {
            self.warnings.push("nested line styles: ruby text and conditions are not written for text that isn't laid out here".into());
        }
        by_para
    }

    /// `s` composed; nothing for a table cell's or a note's story, which can't be composed by id.
    fn compose_top_level(&self, s: &Story) -> designcraft_compose::ComposedStory {
        if self.d.story(s.id).is_some_and(|top| std::ptr::eq(top, s)) {
            designcraft_compose::compose_story(self.d, s.id, &Default::default())
        } else {
            Default::default()
        }
    }

    fn paragraph_runs(
        s: &Story,
        r: &std::ops::Range<usize>,
        runs: &[(std::ops::Range<usize>, &CharFormat)],
    ) -> Vec<(std::ops::Range<usize>, CharFormat)> {
        // Character runs intersecting the paragraph (they ascend: the first is a search away).
        let mut segs: Vec<(std::ops::Range<usize>, CharFormat)> = Vec::new();
        for (rr, f) in &runs[runs.partition_point(|(rr, _)| rr.end <= r.start)..] {
            if rr.start >= r.end {
                break;
            }
            let a = rr.start.max(r.start);
            let b = rr.end.min(r.end);
            if a < b {
                segs.push((a..b, (*f).clone()));
            }
        }
        if segs.is_empty() {
            let f = s.char_format_at(r.start).clone();
            segs.push((r.start..r.start, f));
        }
        segs
    }

    /// A cross-reference source's text: what its format generates, or the text typed over it, its
    /// page numbers as InDesign's live cross-reference page number (as InDesign writes them, so
    /// generated text reads back as generated).
    fn xref_content(&mut self, c: &mut El, x: &designcraft_doc::CrossRef) {
        let t = match &x.text {
            Some(t) => t.clone(),
            None => self.d.generated_xref_text(x.target, &x.format).unwrap_or_else(|| "??".into()),
        };
        let page = x.page.clone().unwrap_or_else(|| "?".into());
        for (n, part) in t.split(designcraft_doc::xref::PAGE_NUM_BLOCK).enumerate() {
            if n > 0 {
                c.push(crate::xml::from_craft(craft_idml::model::text_variable_instance_el(
                    &self.fresh(),
                    "<?AID 001b?>TV XRefPageNumber",
                    &page,
                    "dTextVariablen<?AID 001b?>TV XRefPageNumber",
                )));
            }
            if !part.is_empty() {
                let mut content = El::new("Content");
                content.children.push(Node::Text(part.to_string()));
                c.push(content);
            }
        }
    }

    /// [`Marks::note_ruby`] for `s`. Which mark a footnote takes depends on its number, which can
    /// depend on layout, so the story is composed when a mark style sets ruby. A footnote that
    /// composition didn't number (overset text, a table cell's or a note's story) gets none.
    fn note_mark_ruby(&self, s: &Story) -> Vec<Option<String>> {
        let o = &self.d.footnote_options;
        let ruby = |style: &str| self.d.styles.char_style_attrs(style).ruby;
        if s.notes.is_empty() || !o.custom().is_some_and(|c| c.marks.iter().any(|m| ruby(&m.char_style).is_some())) {
            return Vec::new();
        }
        let composed = self.compose_top_level(s);
        composed.note_numbers.iter().map(|&n| n.and_then(|n| o.mark_style(n)).and_then(|style| ruby(&style))).collect()
    }

    /// The range a footnote reference is written in. Composition sets the reference in the
    /// custom mark's character style over the run's local formatting over the reference
    /// character style, so ruby is resolved in that order; conditions still hide it by the run's.
    fn footnote_ref_csr(&mut self, f: &CharFormat, overlays: &[String], mark_ruby: Option<&String>) -> El {
        let mut f = f.clone();
        if let Some(ruby) = mark_ruby {
            f.over.ruby = Some(ruby.clone());
        }
        let d = self.d;
        let ref_style = &d.footnote_options.ref_char_style;
        let ruby_style = if ref_style == st::NO_CHAR_STYLE { &f.style } else { ref_style };
        let mut c = self.csr_el_with_ruby_style(&f, overlays, ruby_style);
        let pos = d.footnote_options.ref_position;
        if pos != designcraft_doc::Position::Normal {
            c.set("Position", names::position_out(pos));
        }
        c
    }

    fn story_para(
        &mut self,
        s: &Story,
        pi: usize,
        r: std::ops::Range<usize>,
        last: bool,
        runs: &[(std::ops::Range<usize>, &CharFormat)],
        marks: &Marks,
    ) -> El {
        let pf = s.paras.get(pi).cloned().unwrap_or_default();
        let mut psr = self.psr_el(&pf);
        let ends_with_break = s.text.get(r.clone()).and_then(|t| t.chars().next_back()).is_some_and(st::is_break_char);
        let segs = Self::paragraph_runs(s, &r, runs);
        // A hyperlink on a run of text is written as a `HyperlinkTextSource` around the
        // ranges it covers, so the runs are cut at its edges first (#1446).
        let (links, segs) = self.cut_runs_at_links(s, &r, segs);
        let (pp, _) = self.d.styles.resolve_para(&pf);
        // Nested line styles first: composition lays the others over them.
        let overlays: Vec<(std::ops::Range<usize>, String)> = marks
            .line_styles
            .get(pi)
            .into_iter()
            .flatten()
            .cloned()
            .chain(designcraft_compose::paragraph_style_overlays(&s.text, r.clone(), &pp, s.vertical))
            .filter(|(rr, st)| {
                rr.start < rr.end && {
                    let a = self.d.styles.char_style_attrs(st);
                    a.ruby.is_some() || a.conditions.is_some()
                }
            })
            .collect();
        let segs = Self::cut_runs_at_overlays(segs, &overlays);
        let nseg = segs.len();
        // Each segment's ranges, with the link they belong to; wrapped once the paragraph is
        // built so that consecutive ranges of one link share a single source element.
        let mut psr_csrs: Vec<(Option<usize>, El)> = Vec::new();
        for (k, (rr, f, covering)) in segs.into_iter().enumerate() {
            let seg_start = rr.start;
            let text = &s.text[rr];
            // Split at break characters.
            let mut cur = String::new();
            let mut pending: Vec<Node> = Vec::new();
            let mut csrs: Vec<El> = Vec::new();
            let flush_text = |cur: &mut String, pending: &mut Vec<Node>| {
                if !cur.is_empty() {
                    pending.push(Node::Text(std::mem::take(cur)));
                }
            };
            let flush_content = |pending: &mut Vec<Node>, out: &mut Vec<Node>| {
                if !pending.is_empty() {
                    let mut c = El::new("Content");
                    c.children = std::mem::take(pending);
                    out.push(Node::El(c));
                }
            };
            let mut out: Vec<Node> = Vec::new();
            self.retyped_page_markers += count_retyped_page_markers(text);
            for (ci, ch) in text.char_indices() {
                let ace = match ch {
                    st::PAGE_NUMBER | st::NEXT_PAGE_NUMBER | st::PREV_PAGE_NUMBER => Some("18"),
                    st::SECTION_MARKER => Some("19"),
                    st::INDENT_HERE => Some("7"),
                    st::RIGHT_INDENT_TAB => Some("8"),
                    _ => None,
                };
                let brk = match ch {
                    st::COLUMN_BREAK => Some("NextColumn"),
                    st::FRAME_BREAK => Some("NextFrame"),
                    st::PAGE_BREAK => Some("NextPage"),
                    st::ODD_PAGE_BREAK => Some("NextOddPage"),
                    st::EVEN_PAGE_BREAK => Some("NextEvenPage"),
                    _ => None,
                };
                if let Some(code) = ace {
                    flush_text(&mut cur, &mut pending);
                    pending.push(Node::Pi("ACE".into(), code.into()));
                } else if ch == st::TABLE_ANCHOR {
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if let Some(t) = s.para_table(pi) {
                        let mut el = self.table_el(t);
                        Self::caption_attrs(&mut el, s, t);
                        out.push(Node::El(el));
                    }
                } else if ch == designcraft_doc::ANCHOR_MARK {
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    let k = marks.anchor.partition_point(|&at| at < seg_start + ci);
                    if let Some(a) = s.anchors.get(k) {
                        out.push(Node::El(crate::xml::from_craft(craft_idml::model::StoryAnchor::destination_el(a.id, &a.name))));
                    }
                } else if ch == designcraft_doc::OBJECT_MARK {
                    // An anchored object: the item inside the range with its anchoring settings.
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    let k = marks.object.partition_point(|&at| at < seg_start + ci);
                    if let Some(el) = self.anchored_object(s, k) {
                        out.push(Node::El(el));
                    }
                } else if ch == designcraft_doc::INDEX_MARK {
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    let k = marks.index.partition_point(|&at| at < seg_start + ci);
                    if let Some(el) = self.index_reference(s, k) {
                        out.push(Node::El(el));
                    }
                } else if ch == designcraft_doc::XREF_MARK {
                    // A source wrapping its current text (InDesign regenerates it on update).
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f, &covering);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    let k = marks.xref.partition_point(|&at| at < seg_start + ci);
                    if let Some(x) = s.xrefs.get(k) {
                        let me = self.fresh();
                        let fmt = self.d.xref_formats.iter().position(|ff| ff.name == x.format).map_or("n".to_string(), xref_format_self);
                        let mut c = self.csr_el(&f, &covering);
                        self.xref_content(&mut c, x);
                        let src = crate::xml::from_craft(craft_idml::model::CrossReferenceSource::to_el(
                            &me,
                            &fmt,
                            &format!("Cross-Reference {}", self.xref_sources.len() + 1),
                            crate::xml::to_craft(&c),
                        ));
                        csrs.push(src);
                        self.xref_sources.push((me, x.target));
                    }
                } else if let Some(vi) = designcraft_doc::vars::var_index(ch) {
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if let Some(v) = self.d.text_variables.get(vi) {
                        let result = self.d.variable_value(vi, None).unwrap_or_else(|| format!("{}{}", v.before, v.after));
                        out.push(Node::El(crate::xml::from_craft(craft_idml::model::text_variable_instance_el(
                            &self.fresh(),
                            &v.name,
                            &result,
                            &format!("dTextVariablen{}", v.name),
                        ))));
                    }
                } else if ch == designcraft_doc::NOTE_MARK {
                    // Editorial notes aren't written to IDML yet.
                } else if ch == designcraft_doc::ENDNOTE_REF {
                    // Endnote structures aren't written to IDML yet: the endnote frame keeps their
                    // text (numbers included), and the reference keeps its number as superscript
                    // text, so the endnote's place isn't lost (#2753).
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f, &covering);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    let k = u32::try_from(s.endnotes_before(seg_start + ci)).unwrap_or(u32::MAX);
                    let n = self.d.endnote_start(s.id).saturating_add(k);
                    let mut c = self.csr_el(&f, &covering);
                    c.set("Position", names::position_out(designcraft_doc::Position::Superscript));
                    let mut content = El::new("Content");
                    content.children.push(Node::Text(self.d.endnote_options.label(n)));
                    c.push(content);
                    csrs.push(c);
                } else if ch == designcraft_doc::FOOTNOTE_REF {
                    // The reference: its own range carrying the reference position.
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f, &covering);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    let k = s.notes_before(seg_start + ci);
                    if let Some(n) = s.notes.get(k) {
                        let mut c = self.footnote_ref_csr(&f, &covering, marks.note_ruby.get(k).and_then(Option::as_ref));
                        c.push(self.footnote_el(&n.text));
                        csrs.push(c);
                    }
                } else if let Some(bt) = brk {
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f, &covering);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    let mut c = self.csr_el(&f, &covering);
                    c.set("ParagraphBreakType", bt);
                    c.push(El::new("Br"));
                    csrs.push(c);
                } else {
                    cur.push(ch);
                }
            }
            flush_text(&mut cur, &mut pending);
            flush_content(&mut pending, &mut out);
            let is_last_seg = k + 1 == nseg;
            // A break character that ends the paragraph was written as its `Br`.
            let para_br = is_last_seg && !last && !ends_with_break;
            if !out.is_empty() || csrs.is_empty() || para_br {
                let mut c = self.csr_el(&f, &covering);
                c.children.extend(out);
                csrs.push(c);
            }
            self.apply_tracked_changes(&f, &mut csrs, para_br, runs, r.end);
            let link = links.iter().find(|(_, l)| l.contains(&seg_start) || (l.start == seg_start && l.start == l.end)).map(|(i, _)| *i);
            for c in csrs {
                psr_csrs.push((link, c));
            }
        }
        self.wrap_link_sources(&mut psr, psr_csrs);
        psr
    }

    /// The hyperlinks on story text that fall in the paragraph `r` (each link's index and its
    /// range clipped to `r`), and the paragraph's runs `segs` cut at their edges, so a link's
    /// ranges can be wrapped on their own (#1446).
    fn cut_runs_at_links(
        &self,
        s: &Story,
        r: &std::ops::Range<usize>,
        segs: Vec<(std::ops::Range<usize>, CharFormat)>,
    ) -> (Vec<(usize, std::ops::Range<usize>)>, Vec<(std::ops::Range<usize>, CharFormat)>) {
        let links: Vec<(usize, std::ops::Range<usize>)> = self
            .d
            .hyperlinks
            .iter()
            .enumerate()
            .filter_map(|(i, h)| match &h.source {
                designcraft_doc::HyperlinkSource::Text { story, start, end } if *story == s.id => {
                    let (a, b) = ((*start).max(r.start), (*end).min(r.end));
                    (a < b).then_some((i, a..b))
                }
                _ => None,
            })
            .collect();
        let mut cuts: Vec<usize> = links.iter().flat_map(|(_, l)| [l.start, l.end]).collect();
        cuts.sort_unstable();
        cuts.dedup();
        let segs = segs.into_iter().fold(Vec::new(), |mut out: Vec<(std::ops::Range<usize>, CharFormat)>, (rr, f)| {
            let mut at = rr.start;
            for c in cuts.iter().copied().filter(|c| rr.start < *c && *c < rr.end) {
                out.push((at..c, f.clone()));
                at = c;
            }
            out.push((at..rr.end, f));
            out
        });
        (links, segs)
    }

    /// Push the paragraph's character ranges into `psr`, with each run of consecutive ranges of
    /// one link inside a single `HyperlinkTextSource` (#1446).
    fn wrap_link_sources(&mut self, psr: &mut El, psr_csrs: Vec<(Option<usize>, El)>) {
        let mut groups: Vec<(Option<usize>, Vec<El>)> = Vec::new();
        for (link, c) in psr_csrs {
            match groups.last_mut() {
                Some((l, v)) if *l == link => v.push(c),
                _ => groups.push((link, vec![c])),
            }
        }
        for (link, cs) in groups {
            match link.and_then(|i| self.d.hyperlinks.get(i).map(|h| (i, h.name.clone()))) {
                None => {
                    for c in cs {
                        psr.push(c);
                    }
                }
                Some((i, name)) => {
                    let me = self.fresh();
                    let mut src = El::new("HyperlinkTextSource").attr("Self", &me).attr("Name", name).attr("Hidden", "false");
                    for c in cs {
                        src.push(c);
                    }
                    psr.push(src);
                    self.link_text_sources.push((me, i));
                }
            }
        }
    }

    pub(super) fn psr_el(&mut self, pf: &ParaFormat) -> El {
        let mut el = El::new("ParagraphStyleRange").attr("AppliedParagraphStyle", names::style_self("ParagraphStyle", PARA_BUILTINS, &pf.style));
        let mut props = Vec::new();
        let styles = &self.d.styles;
        let pa = with_list_tab(pf.para.clone(), || (styles.resolve_para(pf).0, styles.resolve_para_style(&pf.style).0));
        self.para_attrs(&mut el, &mut props, &pa, Some(&pf.style));
        // `RubyFlag`/`RubyString` and `AppliedConditions` are invalid on `<ParagraphStyle>`, so
        // materialize any non-empty style values onto the range when not locally overridden.
        let mut ca = pf.chars.clone();
        if ca.ruby.is_none() || ca.conditions.is_none() {
            let style_chars = styles.resolve_para_style(&pf.style).1;
            if ca.ruby.is_none() && !style_chars.ruby.is_empty() {
                ca.ruby = Some(style_chars.ruby);
            }
            if ca.conditions.is_none() && !style_chars.conditions.is_empty() {
                ca.conditions = Some(style_chars.conditions);
            }
        }
        self.char_attrs(&mut el, &mut props, &ca, false);
        with_props(el, props)
    }

    fn cut_runs_at_overlays(
        segs: Vec<(std::ops::Range<usize>, CharFormat)>,
        overlays: &[(std::ops::Range<usize>, String)],
    ) -> Vec<(std::ops::Range<usize>, CharFormat, Vec<String>)> {
        if overlays.is_empty() {
            return segs.into_iter().map(|(rr, f)| (rr, f, Vec::new())).collect();
        }
        // One sweep over the overlay boundaries: scanning every overlay for every piece was
        // quadratic when a GREP style matched every character.
        let mut starts: Vec<(usize, usize)> = Vec::new();
        let mut ends: Vec<(usize, usize)> = Vec::new();
        for (i, (or, _)) in overlays.iter().enumerate().filter(|(_, (or, _))| or.start < or.end) {
            starts.push((or.start, i));
            ends.push((or.end, i));
        }
        starts.sort_unstable();
        ends.sort_unstable();
        let mut cuts: Vec<usize> = starts.iter().chain(&ends).map(|x| x.0).collect();
        cuts.sort_unstable();
        cuts.dedup();
        // For each boundary, the overlays covering the text from it to the next one, in
        // application order, so a later overlay still wins.
        let mut active = std::collections::BTreeSet::new();
        let (mut starts, mut ends) = (starts.into_iter().peekable(), ends.into_iter().peekable());
        let bands: Vec<(usize, Vec<usize>)> = cuts
            .iter()
            .map(|&at| {
                while let Some((_, i)) = ends.next_if(|e| e.0 <= at) {
                    active.remove(&i);
                }
                while let Some((_, i)) = starts.next_if(|s| s.0 <= at) {
                    active.insert(i);
                }
                (at, active.iter().copied().collect())
            })
            .collect();
        let covering = |at: usize| -> Vec<String> {
            let band = bands.partition_point(|b| b.0 <= at).checked_sub(1).and_then(|i| bands.get(i));
            band.map_or_else(Vec::new, |(_, ids)| ids.iter().filter_map(|&i| overlays.get(i)).map(|(_, st)| st.clone()).collect())
        };
        let mut out = Vec::with_capacity(segs.len());
        for (rr, f) in segs {
            let mut at = rr.start;
            let inside = cuts.get(cuts.partition_point(|&c| c <= rr.start)..).unwrap_or_default();
            for &c in inside.iter().take_while(|&&c| c < rr.end) {
                out.push((at..c, f.clone(), covering(at)));
                at = c;
            }
            out.push((at..rr.end, f, covering(at)));
        }
        out
    }

    pub(super) fn csr_el(&mut self, f: &CharFormat, overlays: &[String]) -> El {
        self.csr_el_with_ruby_style(f, overlays, &f.style)
    }

    /// [`Self::csr_el`] for a range whose style-supplied ruby comes from `ruby_style`.
    fn csr_el_with_ruby_style(&mut self, f: &CharFormat, overlays: &[String], ruby_style: &str) -> El {
        let id = if f.style.is_empty() || f.style == st::NO_CHAR_STYLE {
            NO_CHAR_ID.to_string()
        } else {
            names::style_self("CharacterStyle", CHAR_BUILTINS, &f.style)
        };
        let mut el = El::new("CharacterStyleRange").attr("AppliedCharacterStyle", id);
        let mut props = Vec::new();
        // `RubyFlag`/`RubyString` and `AppliedConditions` are invalid on `<CharacterStyle>`, so
        // materialize any style-supplied values onto the range when not locally overridden.
        let mut over = f.over.clone();
        if over.ruby.is_none() || over.conditions.is_none() {
            let style_attrs = self.d.styles.char_style_attrs(&f.style);
            let (mut overlay_ruby, mut overlay_conditions) = (None, None);
            for st in overlays {
                let a = self.d.styles.char_style_attrs(st);
                if a.ruby.is_some() {
                    overlay_ruby = a.ruby;
                }
                if a.conditions.is_some() {
                    overlay_conditions = a.conditions;
                }
            }
            if over.ruby.is_none() {
                over.ruby = self.d.styles.char_style_attrs(ruby_style).ruby.or(overlay_ruby);
            }
            if over.conditions.is_none() {
                over.conditions = style_attrs.conditions.or(overlay_conditions);
            }
        }
        self.char_attrs(&mut el, &mut props, &over, false);
        with_props(el, props)
    }
}

/// Next and previous page number markers in `text`; IDML has only the current page number
/// instruction, so the export writes them as that and warns.
fn count_retyped_page_markers(text: &str) -> usize {
    text.chars().filter(|&c| matches!(c, st::NEXT_PAGE_NUMBER | st::PREV_PAGE_NUMBER)).count()
}

/// The left stop the composer adds for a list's Tab Position, if it adds one.
fn list_tab_stop(pp: &designcraft_doc::ParaProps) -> Option<f64> {
    if !matches!(pp.list_type, ListType::Bullets | ListType::Numbers) {
        return None;
    }
    pp.list_tab.filter(|t| t.is_finite() && *t >= 0.0 && !pp.tabs.iter().any(|s| (s.position - t).abs() < 1e-6))
}

/// IDML has no attribute for the bullets-and-numbering Tab Position, so it is written as the left
/// stop the composer adds for it, in the TabList of each level (style or paragraph) that sets the
/// list type, the tab position or the tabs. `resolved` gives this level's resolved attributes and
/// those it inherits; the stop comes back on import as an ordinary tab stop.
pub(super) fn with_list_tab(mut a: ParaAttrs, resolved: impl FnOnce() -> (designcraft_doc::ParaProps, designcraft_doc::ParaProps)) -> ParaAttrs {
    if a.list_tab.is_none() && a.tabs.is_none() && a.list_type.is_none() {
        return a;
    }
    let (here, parent) = resolved();
    let stop = list_tab_stop(&here);
    // An inherited TabList holds the parent's stop; a level that ends the list writes its tabs without it.
    if stop.is_none() && list_tab_stop(&parent).is_none() {
        return a;
    }
    let mut tabs = here.tabs;
    if let Some(t) = stop {
        tabs.push(designcraft_doc::TabStop { position: t, align: designcraft_doc::TabAlign::Left, leader: String::new(), align_on: String::new() });
        tabs.sort_by(|a, b| a.position.total_cmp(&b.position));
    }
    a.tabs = Some(tabs);
    a
}

/// Byte offsets of a story's anchor, object, index and cross-reference markers, in text order,
/// and its nested line style ranges by paragraph.
pub(super) struct Marks {
    anchor: Vec<usize>,
    object: Vec<usize>,
    index: Vec<usize>,
    xref: Vec<usize>,
    line_styles: Vec<Vec<(std::ops::Range<usize>, String)>>,
    /// Ruby each footnote's custom mark style sets on its reference, in reference order.
    note_ruby: Vec<Option<String>>,
}

impl Marks {
    fn of(s: &Story) -> Self {
        let at = |c: char| s.text.match_indices(c).map(|(i, _)| i).collect::<Vec<_>>();
        Marks {
            anchor: at(designcraft_doc::ANCHOR_MARK),
            object: at(designcraft_doc::OBJECT_MARK),
            index: at(designcraft_doc::INDEX_MARK),
            xref: at(designcraft_doc::XREF_MARK),
            line_styles: Vec::new(),
            note_ruby: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CharFormat, Ex};

    type Overlay = (std::ops::Range<usize>, String);

    fn covering(run: std::ops::Range<usize>, overlays: &[Overlay]) -> Vec<(std::ops::Range<usize>, Vec<String>)> {
        Ex::cut_runs_at_overlays(vec![(run, CharFormat::default())], overlays).into_iter().map(|(r, _, st)| (r, st)).collect()
    }

    /// Each piece of a run lists the overlays covering it, in application order.
    #[test]
    fn overlay_cuts_keep_application_order() {
        let overlays: Vec<Overlay> = [(4..8, "a"), (0..6, "b"), (6..6, "empty"), (2..5, "c")].map(|(r, s)| (r, s.to_string())).into();
        let got = covering(1..9, &overlays);
        let want: [(_, &[&str]); 6] =
            [(1..2, &["b"]), (2..4, &["b", "c"]), (4..5, &["a", "b", "c"]), (5..6, &["a", "b"]), (6..8, &["a"]), (8..9, &[])];
        assert_eq!(got, want.map(|(r, st)| (r, st.iter().map(|s| s.to_string()).collect::<Vec<_>>())));
        assert_eq!(covering(3..3, &overlays), [(3..3, vec!["b".to_string(), "c".to_string()])]);
    }

    /// A GREP style matching every character makes one overlay per character. Checking every
    /// overlay for every piece takes many seconds at this size; one sweep takes milliseconds.
    #[test]
    fn overlay_cuts_do_not_scan_every_overlay_per_piece() {
        const N: usize = 30_000;
        let overlays: Vec<Overlay> = (0..N).map(|i| (i..i + 1, "s".to_string())).collect();
        let started = std::time::Instant::now();
        let got = covering(0..N, &overlays);
        let took = started.elapsed();
        assert_eq!(got.len(), N);
        assert!(got.iter().all(|(_, st)| st.len() == 1));
        assert!(took < std::time::Duration::from_secs(3), "took {took:?}");
    }
}
