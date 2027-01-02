//! Parent spreads.

use super::super::parents::{new_parent, parent_options, parent_ref};
use super::super::{CommandSpec, SpreadId, Value, bad, cmd, has_doc, json, ok};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.parents.new",
            "New Parent…",
            ["Layout", "Pages"],
            None,
            "{prefix?: 1–4 characters without `-` (default: the next free letter), name?: \"Parent\", basedOn?: id|\"A-Parent\"|\"A\"|null, pages?: 1–10, preset?: page size name, width?: points, height?: points, orientation?: portrait|landscape (applied after width/height: it puts the shorter side as width for portrait, as height for landscape, so it can swap them)} → {id, prefix}",
            has_doc,
            new_parent
        ),
        cmd!(
            "layout.parents.duplicate",
            "Duplicate Parent Spread",
            ["Layout", "Pages"],
            None,
            "{parent: id|\"A-Parent\"|\"A\"} — a copy with the next free prefix, its pages and items → {id, prefix}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.parents.duplicate";
                let Some(Some(id)) = parent_ref(ID, &s.doc()?.doc, p.get("parent"))? else {
                    return Err(bad(ID, "`parent` names the parent to duplicate"));
                };
                s.edit(|d, _| {
                    let prefix = d.next_parent_prefix();
                    let src = d.clone();
                    let ids: Vec<_> =
                        src.parent_index(id).and_then(|i| src.parents.get(i)).map(|sp| sp.items.iter().map(|i| i.id).collect()).unwrap_or_default();
                    let (new, at) = d.duplicate_parent_shell(id, &prefix)?;
                    crate::cmd::object::duplicate_from(d, &src, &ids, designcraft_doc::SpreadRef::Parent(at), designcraft_geom::Vec2::ZERO)?;
                    Ok(json!({"id": new.0, "prefix": prefix}))
                })
            }
        ),
        cmd!(
            "layout.parents.delete",
            "Delete Parent",
            [],
            None,
            "{id: parent spread id} — unapply the parent and keep local overrides as ordinary items",
            has_doc,
            |s, p| {
                let id = p.get("id").and_then(Value::as_u64).map(SpreadId).ok_or_else(|| bad("layout.parents.delete", "missing parent id"))?;
                s.edit(|d, sel| {
                    d.delete_parent(id)?;
                    *sel = Default::default();
                    ok()
                })?;
                let st = s.doc_mut()?;
                if st.doc.parents.is_empty() && st.editing_parents {
                    // Back on the document's pages: the local overrides kept as items there may
                    // reach past a page's stored pasteboard, as on any other view switch.
                    st.editing_parents = false;
                    st.refresh_pasteboards();
                }
                ok()
            }
        ),
        cmd!(
            noundo "layout.parents.edit",
            "Edit Parents",
            [],
            None,
            "{on?: bool, parent?: id|\"A-Parent\"|\"A\"} — show parent spreads on the canvas; `parent` shows that parent (and implies on). Turning on without `parent` shows the first parent",
            has_doc,
            |s, p| {
                const ID: &str = "layout.parents.edit";
                let doc = s.doc()?.doc.clone();
                let parent = match p.get("parent") {
                    None | Some(Value::Null) => None,
                    v => match parent_ref(ID, &doc, v)? {
                        Some(Some(id)) => Some(id),
                        _ => return Err(bad(ID, "`parent` names a parent to show")),
                    },
                };
                let st = s.doc_mut()?;
                let was = st.editing_parents;
                let on = p.get("on").and_then(Value::as_bool).unwrap_or(parent.is_some() || !was);
                st.editing_parents = on;
                st.selection = Default::default();
                st.refresh_pasteboards();
                st.bump_revision();
                // The parent to show: the one asked for, or the first when editing starts.
                let index = match parent {
                    Some(id) => doc.parent_index(id),
                    None if !was && !doc.parents.is_empty() => Some(0),
                    None => None,
                };
                let shown = index.filter(|_| on);
                if let Some(i) = shown {
                    s.ui_requests.push(crate::UiRequest::View { params: json!({"showSpread": designcraft_doc::SpreadRef::Parent(i)}) });
                }
                Ok(json!({"on": on, "parent": shown.and_then(|i| doc.parents.get(i)).map(|x| x.id.0)}))
            }
        ),
        cmd!(
            "layout.parents.options",
            "Parent Options…",
            [],
            None,
            "{parent: id|\"B-Parent\"|\"B\", prefix?: 1–4 characters without `-`, name?, basedOn?: id|\"A-Parent\"|\"A\"|null (= [None]), pages?: 1–10, preset?: page size name, width?: points, height?: points, orientation?: portrait|landscape (applied after width/height: it puts the shorter side as width for portrait, as height for landscape, so it can swap them), adjustLayout?: bool (a new size adjusts as in layout.pageSize)} — edit a parent spread's name, base, page count, size and orientation → {parent, prefix, name, basedOn, adjusted? (as for layout.adjust)}",
            has_doc,
            parent_options
        ),
    ]
}
