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
        if let Some(p) = paras.first_mut() {
            number_lead(&mut p.children, &self.d.footnote_options.separator);
        }
        for p in paras {
            el.push(p);
        }
        el
    }

    /// The character range of endnote `k`'s reference in story `s` (format `f`): an `Endnote` pointing at its
    /// `EndnoteRange` in the endnote story (#2753), raised as DesignCraft draws it. InDesign shows an endnote reference
    /// with its own range's position, not `EndnoteOption`'s marker position, so the range says superscript (import takes
    /// it off the reference again). A document without an endnote story has nowhere to put the endnotes' text, and a
    /// table cell or a footnote has no endnotes the endnote story lists, so there the reference keeps its number as
    /// superscript text, and the endnote's place isn't lost.
    fn endnote_ref_el(&mut self, s: &Story, k: usize, f: &CharFormat) -> El {
        let mut c = self.csr_el(f);
        // Only where the endnote story lists the endnote: elsewhere (a table cell's or a footnote's text, no endnote
        // story) a reference would point at a range that isn't written, so it keeps its number as text.
        match s.endnotes.get(k).filter(|_| crate::endnotes_written(self.d, s)) {
            Some(note) => {
                let (en, rg) = endnote_ids(s.id.0, note.id);
                c.set("Position", names::position_out(designcraft_doc::Position::Superscript));
                c.push(El::new("Endnote").attr("Self", en).attr("EndnoteTextRange", rg));
            }
            None => {
                let n = self.d.endnote_start(s.id).saturating_add(u32::try_from(k).unwrap_or(u32::MAX));
                c.set("Position", names::position_out(designcraft_doc::Position::Superscript));
                let mut content = El::new("Content");
                content.children.push(Node::Text(self.d.endnote_options.label(n)));
                c.push(content);
            }
        }
        c
    }

    /// The document's endnote options as IDML's `EndnoteOption` (in `designmap.xml`). DesignCraft numbers endnotes
    /// through the document and draws their references superscript.
    pub(super) fn endnote_option_el(&self) -> El {
        let o = &self.d.endnote_options;
        let prop = |name: &str, value: &str| {
            let mut e = El::new(name).attr("type", "enumeration");
            e.children.push(Node::Text(value.to_string()));
            Node::El(e)
        };
        let mut props = El::new("Properties");
        props.children = vec![
            prop("EndnoteNumberingStyle", names::number_style_out(o.style)),
            prop("RestartEndnoteNumbering", "Continuous"),
            prop("EndnoteMarkerPositioning", names::note_marker_out(designcraft_doc::Position::Superscript)),
            prop("ScopeValue", "EndnoteDocumentScope"),
            // DesignCraft's prefix and suffix are on the references and the numbers in the frame alike.
            prop("ShowEndnotePrefixSuffix", if o.prefix.is_empty() && o.suffix.is_empty() { "NoPrefixSuffix" } else { "PrefixSuffixBoth" }),
        ];
        let mut el = El::new("EndnoteOption")
            .attr("EndnoteTitle", &o.heading)
            .attr("EndnoteTitleStyle", names::style_self("ParagraphStyle", PARA_BUILTINS, &o.heading_style))
            .attr("StartEndnoteNumberAt", o.start_at.clamp(1, crate::MAX_ENDNOTE_START).to_string())
            .attr("EndnoteTextStyle", names::style_self("ParagraphStyle", PARA_BUILTINS, &o.para_style))
            .attr("EndnoteSeparatorText", &o.separator)
            .attr("EndnotePrefix", &o.prefix)
            .attr("EndnoteSuffix", &o.suffix);
        el.push(props);
        el
    }

    /// The endnote story, marked `IsEndnoteStory`: the heading, then a paragraph per endnote (in the order the frame
    /// lists them) holding its `EndnoteRange`, whose text starts with the number marker and separator as a footnote's
    /// does. The frame's own text is generated from the endnotes, so it is not written.
    fn endnote_story_el(&mut self, mut el: El) -> El {
        el.set("IsEndnoteStory", "true");
        let d = self.d;
        let o = &d.endnote_options;
        let entries: Vec<(designcraft_doc::StoryId, std::sync::Arc<designcraft_doc::Footnote>)> = d
            .stories_in_page_order()
            .into_iter()
            .filter(|st| crate::endnotes_written(d, st))
            .flat_map(|st| st.endnotes.iter().map(move |n| (st.id, n.clone())))
            .collect();
        let br = |this: &mut Self| {
            let mut c = this.csr_el(&CharFormat::default());
            c.push(El::new("Br"));
            c
        };
        if !o.heading.is_empty() {
            let mut psr = self.psr_el(&ParaFormat { style: o.heading_style.clone(), ..Default::default() });
            let mut c = self.csr_el(&CharFormat::default());
            let mut content = El::new("Content");
            content.children.push(Node::Text(o.heading.clone()));
            c.push(content);
            psr.push(c);
            if !entries.is_empty() {
                psr.push(br(self));
            }
            el.push(psr);
        }
        let n = entries.len();
        // Links made on the endnote frame's text go with the endnote text they cover.
        let (frame_links, _) = crate::endnote_frame_links(d);
        for (k, (sid, note)) in entries.into_iter().enumerate() {
            let (en, rg) = endnote_ids(sid.0, note.id);
            let mut range = El::new("EndnoteRange").attr("Self", rg).attr("SourceEndnote", en);
            self.note_links = frame_links.get(&(sid, note.id)).map(|links| (std::ptr::from_ref(&note.text), links.clone()));
            // The endnote's paragraphs, as character ranges with their returns, inside the one range.
            let paras = self.story_paras(&note.text);
            self.note_links = None;
            let mut inner: Vec<Node> =
                paras.into_iter().flat_map(|p| p.children.into_iter().filter(|c| !matches!(c, Node::El(e) if e.name == "Properties"))).collect();
            number_lead(&mut inner, &o.separator);
            range.children = inner;
            // The endnote's own paragraph format (one read from a file), else Endnote Options' paragraph style. The
            // range sits in one paragraph range, so a note of several paragraphs goes out in its first one's format.
            let own = note.text.paras.first().filter(|p| **p != ParaFormat::default()).cloned();
            let mut psr = self.psr_el(&own.unwrap_or_else(|| ParaFormat { style: o.para_style.clone(), ..Default::default() }));
            psr.push(range);
            if k + 1 < n {
                psr.push(br(self));
            }
            el.push(psr);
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
        if self.d.endnote_story == Some(s.id) {
            return self.endnote_story_el(el);
        }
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
        let marks = Marks::of(s);
        ranges.into_iter().enumerate().map(|(pi, r)| self.story_para(s, pi, r, pi + 1 == n, &runs, &marks)).collect()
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
        let nseg = segs.len();
        // Each segment's ranges, with the link they belong to; wrapped once the paragraph is
        // built so that consecutive ranges of one link share a single source element.
        let mut psr_csrs: Vec<(Option<usize>, El)> = Vec::new();
        for (k, (rr, f)) in segs.into_iter().enumerate() {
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
                        let mut c = self.csr_el(&f);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    let k = marks.xref.partition_point(|&at| at < seg_start + ci);
                    if let Some(x) = s.xrefs.get(k) {
                        let me = self.fresh();
                        let fmt = self.d.xref_formats.iter().position(|ff| ff.name == x.format).map_or("n".to_string(), xref_format_self);
                        let mut c = self.csr_el(&f);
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
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    csrs.push(self.endnote_ref_el(s, s.endnotes_before(seg_start + ci), &f));
                } else if ch == designcraft_doc::FOOTNOTE_REF {
                    // The reference: its own range carrying the reference position.
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    if let Some(n) = s.notes.get(s.notes_before(seg_start + ci)) {
                        let mut c = self.csr_el(&f);
                        let pos = self.d.footnote_options.ref_position;
                        if pos != designcraft_doc::Position::Normal {
                            c.set("Position", names::position_out(pos));
                        }
                        c.push(self.footnote_el(&n.text));
                        csrs.push(c);
                    }
                } else if let Some(bt) = brk {
                    flush_text(&mut cur, &mut pending);
                    flush_content(&mut pending, &mut out);
                    if !out.is_empty() {
                        let mut c = self.csr_el(&f);
                        c.children.append(&mut out);
                        csrs.push(c);
                    }
                    let mut c = self.csr_el(&f);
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
                let mut c = self.csr_el(&f);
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
        let within = |i: usize, l: &std::ops::Range<usize>| {
            let (a, b) = (l.start.max(r.start), l.end.min(r.end));
            (a < b).then_some((i, a..b))
        };
        let links: Vec<(usize, std::ops::Range<usize>)> = match &self.note_links {
            // An endnote's text, written into the endnote story: the endnote frame's links on it.
            Some((text, mapped)) if std::ptr::eq(*text, s) => mapped.iter().filter_map(|(i, l)| within(*i, l)).collect(),
            _ => self
                .d
                .hyperlinks
                .iter()
                .enumerate()
                .filter_map(|(i, h)| match &h.source {
                    designcraft_doc::HyperlinkSource::Text { story, start, end } if *story == s.id => within(i, &(*start..*end)),
                    _ => None,
                })
                .collect(),
        };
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
        self.char_attrs(&mut el, &mut props, &pf.chars);
        with_props(el, props)
    }

    pub(super) fn csr_el(&mut self, f: &CharFormat) -> El {
        let id = if f.style.is_empty() || f.style == st::NO_CHAR_STYLE {
            NO_CHAR_ID.to_string()
        } else {
            names::style_self("CharacterStyle", CHAR_BUILTINS, &f.style)
        };
        let mut el = El::new("CharacterStyleRange").attr("AppliedCharacterStyle", id);
        let mut props = Vec::new();
        self.char_attrs(&mut el, &mut props, &f.over);
        with_props(el, props)
    }
}

/// The `Self` of endnote `id` of story `sid` (its `Endnote` in the text) and of its `EndnoteRange`.
pub(super) fn endnote_ids(sid: u64, id: u64) -> (String, String) {
    (format!("uen{sid:x}n{id:x}"), format!("urg{sid:x}n{id:x}"))
}

/// A note's text starts with the number marker and the separator, as InDesign stores them: put them first among `nodes`.
/// Into the first character range's content when the note starts with text; before a leading inline object as a
/// `Content` of their own; and before a leading cross-reference or hyperlink source (a container around ranges) as a
/// character range of their own, formatted as the note's first range.
fn number_lead(nodes: &mut Vec<Node>, separator: &str) {
    let lead = vec![Node::Pi("ACE".into(), "4".into()), Node::Text(separator.to_string())];
    let is_range = |n: &Node| matches!(n, Node::El(e) if e.name == "CharacterStyleRange");
    let is_props = |n: &Node| matches!(n, Node::El(e) if e.name == "Properties");
    // A range's `Properties` stay its first children, the paragraph range's and the character range's.
    let at = nodes.iter().position(|n| !is_props(n)).unwrap_or(nodes.len());
    if !nodes.get(at).is_some_and(is_range) {
        // The first range of the container the number goes before (a cross-reference's, a hyperlink's), else the first
        // range after it.
        fn inside(n: &Node) -> Option<&Node> {
            match n {
                Node::El(e) => e.children.iter().find(|c| matches!(c, Node::El(r) if r.name == "CharacterStyleRange")),
                _ => None,
            }
        }
        let Some(Node::El(first)) =
            nodes.get(at).and_then(inside).or_else(|| nodes.iter().find(|n| is_range(n))).or_else(|| nodes.iter().find_map(inside))
        else {
            return;
        };
        // The new range has the formatting of the one it comes before, `Properties` (a font, the leading) and all.
        let mut csr = El { children: first.children.iter().filter(|n| is_props(n)).cloned().collect(), ..first.clone() };
        let mut c = El::new("Content");
        c.children = lead;
        csr.children.push(Node::El(c));
        nodes.insert(at, Node::El(csr));
        return;
    }
    let Some(Node::El(csr)) = nodes.get_mut(at) else { return };
    let first = csr.children.iter().position(|n| !is_props(n)).unwrap_or(csr.children.len());
    match csr.children.get_mut(first) {
        Some(Node::El(c)) if c.name == "Content" => {
            c.children.splice(0..0, lead);
        }
        _ => {
            let mut c = El::new("Content");
            c.children = lead;
            csr.children.insert(first, Node::El(c));
        }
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

/// Byte offsets of a story's anchor, object, index and cross-reference markers, in text order.
pub(super) struct Marks {
    anchor: Vec<usize>,
    object: Vec<usize>,
    index: Vec<usize>,
    xref: Vec<usize>,
}

impl Marks {
    fn of(s: &Story) -> Self {
        let at = |c: char| s.text.match_indices(c).map(|(i, _)| i).collect::<Vec<_>>();
        Marks {
            anchor: at(designcraft_doc::ANCHOR_MARK),
            object: at(designcraft_doc::OBJECT_MARK),
            index: at(designcraft_doc::INDEX_MARK),
            xref: at(designcraft_doc::XREF_MARK),
        }
    }
}
