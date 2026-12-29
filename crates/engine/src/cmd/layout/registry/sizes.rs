//! Page sizes, page options and page selection.

use super::super::pages::{page_options, page_size};
use super::super::parents::{parent_page_size, parent_page_target};
use super::super::{CommandSpec, Value, bad, cmd, has_doc, json, ok};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.pageSize",
            "Page Size",
            [],
            None,
            "{pages: [1-based page numbers], width?, height?, preset?: \"A4\"|\"Letter\"|…, anchor?: 0–8 (reference point that stays put, row-major from the top-left; default 0), adjustLayout?: bool (objects and ruler guides follow the page's lines, whatever the anchor and the page's liquid rule; default false)} → {pages: how many, adjusted? (as for layout.adjust)} — pages of their own size (Page tool); without an adjustment objects keep their place relative to the anchor, or follow the page's liquid rule",
            has_doc,
            page_size
        ),
        cmd!(
            "layout.parentPageSize",
            "Parent Page Size",
            [],
            None,
            "{parent: spread id, page: 0-based parent page index, width?, height?, anchor?: 0–8, adjustLayout?: bool (as for layout.pageSize)} → {parent, page, adjusted? (as for layout.adjust)} — resize only this parent page, keeping document page sizes independent",
            has_doc,
            parent_page_size
        ),
        cmd!(
            noundo "layout.selectParentPage", "Select Parent Page", [], None,
            "{parent: spread id|null, page?: 0-based parent page index} — select a parent page with the Page tool; null clears the selection",
            has_doc, |s, p| {
                let target = match p.get("parent") {
                    Some(Value::Null) => None,
                    _ => Some(parent_page_target(&s.doc()?.doc, p, "layout.selectParentPage")?),
                };
                let st = s.doc_mut()?;
                st.selection = Default::default();
                st.selection.parent_page = target.map(|(si, pi)| (st.doc.parents[si].id, pi));
                st.bump_revision();
                ok()
            }
        ),
        cmd!(
            "layout.pageOptions",
            "Page Options",
            [],
            None,
            "{pages: [1-based], showParentOverlay?: bool} — Page tool options (Show Parent Page Overlay: the parent page's size drawn over the page)",
            has_doc,
            page_options
        ),
        cmd!(
            noundo "layout.selectPage",
            "Select Page",
            [],
            None,
            "{page: 1-based | null, ids?: [item ids] (objects selected with it: the Page tool on an object-based page)} — the page the Page tool selects (its handles, the Control panel)",
            has_doc,
            |s, p| {
            let n = s.doc()?.doc.page_count();
            let page = match p.get("page") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_u64().filter(|v| *v >= 1 && *v as usize <= n).ok_or_else(|| bad("layout.selectPage", format!("`page`: 1–{n}")))? as usize - 1),
            };
            let ids: Vec<designcraft_doc::ItemId> = {
                let d = &s.doc()?.doc;
                p.get("ids")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_u64).map(designcraft_doc::ItemId).filter(|id| d.item(*id).is_some()).collect())
                    .unwrap_or_default()
            };
            let st = s.doc_mut()?;
            if page.is_some() {
                st.selection = designcraft_doc::Selection::items(ids);
            }
            st.selection.page = page;
            st.selection.parent_page = None;
            st.bump_revision();
            Ok(json!({"page": page.map(|p| p + 1)}))
        }
        ),
    ]
}
