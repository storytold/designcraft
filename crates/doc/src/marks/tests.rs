use super::*;

// ---------------------------------------------------------------------------------------------
// Editing and moving markers (Parts A and B).
// ---------------------------------------------------------------------------------------------

mod editing {
    use super::*;
    use crate::ids::{ItemId, LayerId};
    use crate::item::{Item, Shape};
    use crate::story::{CharRun, ParaFormat, floor_char_boundary};
    use proptest::prelude::*;

    fn object(id: u64, caption: Option<u64>) -> AnchoredObject {
        let path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(0.0, 0.0, 30.0, 20.0));
        let mut obj = AnchoredObject::new(Item::new(ItemId(id), LayerId(0), Shape::Rectangle, path), Default::default());
        obj.caption_id = caption.map(ItemId);
        obj
    }

    /// One marker of each kind with distinct payloads, an image whose caption is another anchored
    /// object, and a table.
    fn seeded() -> Story {
        let mut st = Story::with_text(StoryId(3), "Alpha beta\ngamma delta\nepsilon zeta", ParaFormat::default());
        st.insert_note(2, "A footnote.", ParaFormat::default());
        st.insert_endnote(8, "An endnote.", ParaFormat::default());
        st.insert_point::<EditorialKind>(14, EditorialNote { id: 40, author: "Ed".into(), text: "Check.".into() });
        let anchor = st.insert_anchor(18, "Target");
        st.insert_xref(24, CrossRef { target: anchor, format: "Page".into(), ..Default::default() });
        st.insert_index_ref(30, IndexRef { topics: vec!["Topic".into()], ..Default::default() });
        st.insert_object(5, object(100, Some(101)));
        let end = st.len();
        st.insert_object(end, object(101, None));
        let end = st.len();
        st.insert_table(end, crate::Table::new(9, 1, 1, 0, 0, 10.0));
        st.check().unwrap();
        st
    }

    /// Payload ids (cross-references: their target), sorted, so two stories compare as multisets.
    fn ids(st: &Story) -> Vec<(char, u64)> {
        let mut v: Vec<(char, u64)> = Vec::new();
        v.extend(st.notes.iter().map(|n| (FOOTNOTE_REF, n.id)));
        v.extend(st.endnotes.iter().map(|n| (ENDNOTE_REF, n.id)));
        v.extend(st.editorial.iter().map(|n| (NOTE_MARK, n.id)));
        v.extend(st.anchors.iter().map(|a| (ANCHOR_MARK, a.id)));
        v.extend(st.xrefs.iter().map(|x| (XREF_MARK, x.target)));
        v.extend(st.objects.iter().map(|o| (OBJECT_MARK, o.item.id.0)));
        v.sort_unstable();
        v
    }

    /// `all` without one of each entry of `some`; `None` when `some` holds an entry `all` lacks.
    fn minus(mut all: Vec<(char, u64)>, some: &[(char, u64)]) -> Option<Vec<(char, u64)>> {
        for e in some {
            let i = all.iter().position(|x| x == e)?;
            all.remove(i);
        }
        Some(all)
    }

    /// Whether each kind's payload list in `a` is a reordering of the one in `b`.
    fn same_payloads(a: &Story, b: &Story) -> bool {
        struct V<'a>(&'a Story, &'a Story, bool);
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                let mut left: Vec<&Arc<K::Payload>> = K::list(self.1).iter().collect();
                for p in K::list(self.0) {
                    match left.iter().position(|q| ***q == **p) {
                        Some(i) => {
                            left.swap_remove(i);
                        }
                        None => self.2 = false,
                    }
                }
                self.2 &= left.is_empty();
            }
        }
        let mut v = V(a, b, true);
        crate::for_each_point_kind!(v);
        v.2
    }

    /// Story-local ids (footnotes, endnotes, editorial notes) are unique in their story.
    fn local_ids_unique(st: &Story) -> bool {
        let unique = |ids: Vec<u64>| ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len();
        unique(st.notes.iter().map(|n| n.id).collect())
            && unique(st.endnotes.iter().map(|n| n.id).collect())
            && unique(st.editorial.iter().map(|n| n.id).collect())
    }

    #[derive(Clone, Debug)]
    enum Op {
        Text(usize, &'static str),
        Mark(usize, char),
        Delete(usize, usize),
        Replace(usize, usize, &'static str),
        Paste(usize, usize, usize),
        Move(usize, usize, usize),
        Append(usize, usize),
        Wholesale(usize, usize),
    }

    fn pos() -> impl Strategy<Value = usize> {
        prop_oneof![4 => 0usize..120, 1 => any::<usize>()]
    }

    fn op() -> impl Strategy<Value = Op> {
        let text = || prop::sample::select(vec!["x", "ab ", "\n", "é", "q\nr"]);
        let mark = prop::sample::select(POINT_MARKS.to_vec());
        prop_oneof![
            (pos(), text()).prop_map(|(p, t)| Op::Text(p, t)),
            (pos(), mark).prop_map(|(p, m)| Op::Mark(p, m)),
            (pos(), pos()).prop_map(|(a, b)| Op::Delete(a, b)),
            (pos(), pos(), text()).prop_map(|(a, b, t)| Op::Replace(a, b, t)),
            (pos(), pos(), pos()).prop_map(|(a, b, to)| Op::Paste(a, b, to)),
            (pos(), pos(), pos()).prop_map(|(a, b, to)| Op::Move(a, b, to)),
            (pos(), pos()).prop_map(|(a, b)| Op::Append(a, b)),
            (pos(), pos()).prop_map(|(a, b)| Op::Wholesale(a, b)),
        ]
    }

    /// What `Document::set_story_text` does to a story: new text, one format, no tables, payload
    /// lists rebuilt from the markers.
    fn replace_wholesale(st: &mut Story, text: &str) {
        struct Clear<'a>(&'a mut Story);
        impl PointVisitor for Clear<'_> {
            fn visit<K: PointKind>(&mut self) {
                K::list_mut(self.0).clear();
            }
        }
        let para = ParaFormat { table: None, ..st.paras[0].clone() };
        let format = st.chars[0].format.clone();
        st.text = text.to_string();
        st.paras = vec![para; text.matches('\n').count() + 1];
        st.chars = vec![CharRun { len: text.len(), format }];
        st.tables.clear();
        crate::for_each_point_kind!(Clear(&mut *st));
        st.fix_points();
    }

    proptest! {
        /// Any sequence of edits keeps one payload per marker, and payload ids change only for the
        /// markers an edit deletes or adds; a move changes no payload at all.
        #[test]
        fn edits_keep_payloads_in_step_with_markers(ops in proptest::collection::vec(op(), 1..30)) {
            let mut st = seeded();
            for op in ops {
                let before = st.clone();
                let span = |a: usize, b: usize| a.min(b)..a.max(b);
                match op {
                    Op::Text(p, t) => {
                        st.insert(p, t);
                        prop_assert_eq!(ids(&st), ids(&before));
                    }
                    Op::Mark(p, m) => {
                        st.insert(p, m.encode_utf8(&mut [0; 4]));
                        prop_assert!(minus(ids(&st), &ids(&before)).is_some(), "an insert lost a payload");
                    }
                    Op::Delete(a, b) => {
                        let gone = ids(&st.extract(span(a, b)));
                        st.delete(span(a, b));
                        prop_assert_eq!(Some(ids(&st)), minus(ids(&before), &gone));
                    }
                    Op::Replace(a, b, t) => {
                        let gone = ids(&st.extract(span(a, b)));
                        st.replace(span(a, b), t);
                        prop_assert_eq!(Some(ids(&st)), minus(ids(&before), &gone));
                    }
                    Op::Paste(a, b, to) => {
                        let piece = st.extract(span(a, b));
                        st.insert_story(to, &piece);
                        let added = minus(ids(&st), &ids(&before));
                        prop_assert_eq!(added.map(|v| v.len()), Some(ids(&piece).len()));
                    }
                    Op::Move(a, b, to) => {
                        st.move_text(span(a, b), to);
                        prop_assert!(same_payloads(&st, &before), "a move changed a payload");
                    }
                    Op::Append(a, b) => {
                        let piece = st.extract(span(a, b));
                        let n = ids(&piece).len();
                        st.append_story(piece);
                        let added = minus(ids(&st), &ids(&before));
                        prop_assert_eq!(added.map(|v| v.len()), Some(n));
                    }
                    Op::Wholesale(a, b) => {
                        let mut text = st.text.clone();
                        let r = span(floor_char_boundary(&text, a), floor_char_boundary(&text, b));
                        text.replace_range(r, "");
                        replace_wholesale(&mut st, &text);
                    }
                }
                prop_assert!(st.check().is_ok(), "{:?}", st.check());
                prop_assert!(local_ids_unique(&st), "a story-local id is used twice");
            }
        }
    }

    /// A cross-reference and a caption link survive moving the anchor's and the image's text either
    /// way; pasting that text gives the copy's anchor an id of its own.
    #[test]
    fn moves_keep_references_and_pastes_get_fresh_anchors() {
        for forward in [true, false] {
            let mut st = Story::new(StoryId(2));
            let put_moved = |st: &mut Story| {
                let start = st.len();
                st.insert(start, "two ");
                let anchor = st.insert_anchor(start, "Two");
                let at = st.len();
                st.insert_object(at, object(100, Some(101)));
                let end = st.len();
                st.insert(end, " ");
                (anchor, start..st.len())
            };
            let put_rest = |st: &mut Story| {
                let at = st.len();
                st.insert(at, "rest ");
                let at = st.len();
                st.insert_object(at, object(101, None));
                let at = st.len();
                st.insert_xref(at, CrossRef::default());
            };
            let (anchor, range) = if forward {
                let moved = put_moved(&mut st);
                put_rest(&mut st);
                moved
            } else {
                put_rest(&mut st);
                put_moved(&mut st)
            };
            Arc::make_mut(&mut st.xrefs[0]).target = anchor;
            let to = if forward { st.len() } else { 0 };

            let new = st.move_text(range.clone(), to);
            st.check().unwrap();
            assert_ne!(new, range, "the text moved");
            let target = st.anchor_pos(st.xrefs[0].target);
            assert!(target.is_some_and(|p| new.contains(&p)), "the cross-reference follows its anchor");
            let image = st.objects.iter().find(|o| o.item.id == ItemId(100)).unwrap();
            assert_eq!(image.caption_id, Some(ItemId(101)));

            let copy = st.extract(new.clone());
            st.insert_story(0, &copy);
            st.check().unwrap();
            assert!(st.anchor_pos(anchor).is_some_and(|p| p >= copy.len()), "the original keeps its id");
            assert_eq!(st.anchors.len(), 2);
            assert_ne!(st.anchors[0].id, st.anchors[1].id, "the copy gets an id of its own");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Reading markers (Part C).
// ---------------------------------------------------------------------------------------------

// (Part C tests go here.)
