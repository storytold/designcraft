//! Layers.

use std::ops::Range;
use std::sync::Arc;

use designcraft_doc::{Document, Item, OBJECT_MARK, Story, StoryId};

use super::super::layers::{duplicate_layer, set_layer};
use super::super::{CommandSpec, LAYER_COLORS, Layer, LayerId, Result, Value, bad, cmd, has_doc, json, ok, str_param};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("layer.move", "Move Layer", [], None, "{id, to: index (0 = top/frontmost)}", has_doc, |s, p| {
            let id = LayerId(p.get("id").and_then(Value::as_u64).ok_or_else(|| bad("layer.move", "missing id"))?);
            let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad("layer.move", "missing to"))?;
            s.edit(|d, _| {
                let i = d.layers.iter().position(|l| l.id == id).ok_or_else(|| bad("layer.move", "no such layer"))?;
                let to = usize::try_from(to).ok().filter(|t| *t < d.layers.len()).ok_or_else(|| bad("layer.move", "to out of range"))?;
                let l = d.layers.remove(i);
                d.layers.insert(to, l);
                ok()
            })
        }),
        cmd!(noundo "layer.selectItems", "Select All on Layer", [], None, "{id} — in a window, not the objects on hidden spreads it doesn't show", has_doc, |s, p| {
            let id = LayerId(p.get("id").and_then(Value::as_u64).unwrap_or(0));
            let hidden = s.lays_out_hidden();
            let st = s.doc_mut()?;
            let spreads = st.doc.spreads.iter().filter(|sp| hidden || !sp.hidden);
            let ids: Vec<_> = spreads.flat_map(|sp| sp.items.iter().filter(|i| i.layer == id && !i.locked).map(|i| i.id)).collect();
            st.selection = designcraft_doc::Selection::items(ids);
            st.bump_revision();
            ok()
        }),
        cmd!("layer.new", "New Layer…", [], None, "{name?}", has_doc, |s, p| {
            let name = str_param(p, "name").map(str::to_string);
            let r = s.edit(|d, _| {
                let id = LayerId(d.alloc());
                let n = d.layers.len();
                let name = name.clone().unwrap_or_else(|| format!("Layer {}", n + 1));
                d.layers.insert(
                    0,
                    Layer {
                        id,
                        name,
                        color: LAYER_COLORS[n % LAYER_COLORS.len()].1,
                        visible: true,
                        locked: false,
                        printable: true,
                        show_guides: true,
                        lock_guides: false,
                        suppress_wrap_when_hidden: false,
                    },
                );
                Ok(id)
            })?;
            s.doc_mut()?.active_layer = r;
            Ok(json!({"id": r.0}))
        }),
        cmd!(
            "layer.duplicate",
            "Duplicate Layer",
            [],
            None,
            "{id} → {id}. Adds a copy of the layer's settings and objects (document and parent spreads) above it, named \"<name> copy\"",
            has_doc,
            duplicate_layer
        ),
        cmd!(
            "layer.set",
            "Layer Options…",
            [],
            None,
            "{id, name?, color?: [r,g,b] | layer colour name (\"Light Blue\", \"Red\", …), visible?, locked?, printable?, showGuides?, lockGuides?, suppressWrapWhenHidden?} — names are unique and not empty",
            has_doc,
            set_layer
        ),
        cmd!(
            "layer.delete",
            "Delete Layer",
            [],
            None,
            "{id?: layer id, ids?: [layer ids]} — exactly one of them → {deleted}; their objects go too, those anchored in text included, and a document keeps at least one layer",
            has_doc,
            |s, p| {
                let ids = layer_ids_param(p)?;
                s.edit(|d, sel| {
                    if ids.iter().any(|id| d.layer(*id).is_none()) {
                        return Err(bad("layer.delete", "no such layer"));
                    }
                    if d.layers.len() <= ids.len() {
                        return Err(bad("layer.delete", "a document needs at least one layer"));
                    }
                    // Group members on a deleted layer go too; one inside a group that already went is gone with it.
                    let mut doomed = Vec::new();
                    for sp in d.spreads.iter().chain(d.parents.iter()) {
                        for it in &sp.items {
                            it.walk(&mut |i| {
                                if ids.contains(&i.layer) {
                                    doomed.push(i.id);
                                }
                            });
                        }
                    }
                    for i in doomed {
                        let _ = d.remove_item(i);
                    }
                    remove_anchored_objects(d, &ids);
                    d.layers.retain(|l| !ids.contains(&l.id));
                    *sel = Default::default();
                    Ok(json!({"deleted": ids.len()}))
                })
            }
        ),
        cmd!(
            "layer.merge",
            "Merge Layers",
            [],
            None,
            "{ids: [layer ids], into?: layer id (default: the first)} — their objects move to `into`, the other layers are deleted",
            has_doc,
            |s, p| {
                let ids: Vec<LayerId> =
                    p.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(LayerId).collect()).unwrap_or_default();
                let into = p
                    .get("into")
                    .and_then(Value::as_u64)
                    .map(LayerId)
                    .or_else(|| ids.first().copied())
                    .ok_or_else(|| bad("layer.merge", "no layers"))?;
                let gone: Vec<LayerId> = ids.iter().copied().filter(|l| *l != into).collect();
                let r = s.edit(|d, _| {
                    if d.layer(into).is_none() || ids.iter().any(|l| d.layer(*l).is_none()) {
                        return Err(bad("layer.merge", "no such layer"));
                    }
                    for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                        if !sp.items.iter().any(|i| item_uses_layers(i, &gone)) {
                            continue;
                        }
                        for it in &mut Arc::make_mut(sp).items {
                            if item_uses_layers(it, &gone) {
                                merge_item_layers(Arc::make_mut(it), &gone, into);
                            }
                        }
                    }
                    for story in d.stories.values_mut() {
                        if story_uses_layers(story, &gone) {
                            merge_story_layers(Arc::make_mut(story), &gone, into);
                        }
                    }
                    d.layers.retain(|l| !gone.contains(&l.id));
                    Ok(json!({"merged": gone.len()}))
                })?;
                // Drawing continues on the layer that now holds the active layer's objects.
                let st = s.doc_mut()?;
                if gone.contains(&st.active_layer) {
                    st.active_layer = into;
                }
                Ok(r)
            }
        ),
        cmd!("layer.deleteUnused", "Delete Unused Layers", [], None, "{} — layers without objects (one layer always stays)", has_doc, |s, _| {
            s.edit(|d, _| {
                // Objects inside groups and objects anchored in text (cells and notes included) use their layers too.
                let in_use = |id: LayerId| {
                    let layer = [id];
                    d.spreads.iter().chain(d.parents.iter()).any(|sp| sp.items.iter().any(|i| item_uses_layers(i, &layer)))
                        || d.stories.values().any(|st| story_uses_layers(st, &layer))
                };
                let used: std::collections::HashSet<LayerId> = d.layers.iter().map(|l| l.id).filter(|id| in_use(*id)).collect();
                let before = d.layers.len();
                if used.is_empty() {
                    // No layer has objects: keep the first layer.
                    d.layers.truncate(1);
                } else {
                    d.layers.retain(|l| used.contains(&l.id));
                }
                Ok(json!({"deleted": before - d.layers.len()}))
            })
        }),
        cmd!(
            "layer.others",
            "Hide/Lock Others",
            [],
            None,
            "{id, hide?: bool, lock?: bool, show?: true (Show All Layers), unlock?: true (Unlock All Layers)} — Hide Others / Lock Others act on every layer but `id`",
            has_doc,
            |s, p| {
                let id = LayerId(p.get("id").and_then(Value::as_u64).unwrap_or(0));
                let f = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
                let (hide, lock, show, unlock) = (f("hide"), f("lock"), f("show"), f("unlock"));
                s.edit(|d, _| {
                    for l in &mut d.layers {
                        if show {
                            l.visible = true;
                        }
                        if unlock {
                            l.locked = false;
                        }
                        if l.id != id {
                            if hide {
                                l.visible = false;
                            }
                            if lock {
                                l.locked = true;
                            }
                        }
                    }
                    ok()
                })
            }
        ),
        cmd!(noundo "layer.activate", "Set Active Layer", [], None, "{id}", has_doc, |s, p| {
            let id = LayerId(p.get("id").and_then(Value::as_u64).unwrap_or(0));
            let st = s.doc_mut()?;
            if st.doc.layer(id).is_none() {
                return Err(bad("layer.activate", "no such layer"));
            }
            st.active_layer = id;
            st.bump_revision();
            ok()
        }),
    ]
}

// A group can hold children on other layers, including in inactive states or pasted-into frames.
// Only references to removed layers change; surviving layers keep their assignments. Containers
// without such a reference stay shared with the undo history (copy-on-write only where one is).
fn item_uses_layers(it: &Item, gone: &[LayerId]) -> bool {
    let mut found = false;
    it.walk(&mut |i| found |= gone.contains(&i.layer));
    found
}

fn story_uses_layers(st: &Story, gone: &[LayerId]) -> bool {
    st.objects.iter().any(|o| item_uses_layers(&o.item, gone))
        || st.tables.values().any(|t| t.cells.iter().any(|c| story_uses_layers(&c.text, gone)))
        || st.notes.iter().chain(&st.endnotes).any(|n| story_uses_layers(&n.text, gone))
}

fn merge_item_layers(it: &mut Item, gone: &[LayerId], into: LayerId) {
    if gone.contains(&it.layer) {
        it.layer = into;
    }
    for child in it.children_mut().into_iter().flatten() {
        if item_uses_layers(child, gone) {
            merge_item_layers(Arc::make_mut(child), gone, into);
        }
    }
}

fn merge_story_layers(st: &mut Story, gone: &[LayerId], into: LayerId) {
    for object in &mut st.objects {
        if item_uses_layers(&object.item, gone) {
            merge_item_layers(&mut Arc::make_mut(object).item, gone, into);
        }
    }
    for table in st.tables.values_mut() {
        if table.cells.iter().any(|c| story_uses_layers(&c.text, gone)) {
            for cell in &mut Arc::make_mut(table).cells {
                merge_story_layers(&mut cell.text, gone, into);
            }
        }
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_uses_layers(&note.text, gone) {
            merge_story_layers(&mut Arc::make_mut(note).text, gone, into);
        }
    }
}

/// Remove the objects anchored in text on the layers `gone`, each with its mark in the text.
fn remove_anchored_objects(d: &mut Document, gone: &[LayerId]) {
    let hosts: Vec<StoryId> = d.stories.iter().filter(|(_, st)| story_uses_layers(st, gone)).map(|(id, _)| *id).collect();
    for sid in hosts {
        let Some(story) = d.stories.get_mut(&sid) else { continue };
        for mark in remove_story_objects(Arc::make_mut(story), gone) {
            d.adjust_text_ranges(sid, mark, 0);
        }
    }
}

/// Remove `st`'s objects on the layers `gone`, and those in its cells and notes. Returns the marks
/// deleted from its own text, last to first.
fn remove_story_objects(st: &mut Story, gone: &[LayerId]) -> Vec<Range<usize>> {
    for table in st.tables.values_mut() {
        if table.cells.iter().any(|c| story_uses_layers(&c.text, gone)) {
            for cell in &mut Arc::make_mut(table).cells {
                remove_story_objects(&mut cell.text, gone);
            }
        }
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_uses_layers(&note.text, gone) {
            remove_story_objects(&mut Arc::make_mut(note).text, gone);
        }
    }
    for object in &mut st.objects {
        if !gone.contains(&object.item.layer) && item_uses_layers(&object.item, gone) {
            let object = Arc::make_mut(object);
            remove_children(&mut object.item, gone);
            object.move_to_origin();
        }
    }
    let marks = st.text.match_indices(OBJECT_MARK).zip(&st.objects);
    let mut doomed: Vec<Range<usize>> = marks.filter(|(_, o)| gone.contains(&o.item.layer)).map(|((at, mark), _)| at..at + mark.len()).collect();
    doomed.reverse();
    for mark in &doomed {
        st.delete(mark.clone());
    }
    st.rev = st.rev.wrapping_add(1);
    doomed
}

/// Remove what `it` holds on the layers `gone`, at any depth.
fn remove_children(it: &mut Item, gone: &[LayerId]) {
    for i in (0..it.children().len()).rev() {
        let child = &it.children()[i];
        if gone.contains(&child.layer) {
            it.take_child(i);
        } else if item_uses_layers(child, gone)
            && let Some(child) = it.children_mut().and_then(|c| c.get_mut(i))
        {
            remove_children(Arc::make_mut(child), gone);
        }
    }
}

/// `layer.delete`'s targets: `id` or `ids`, exactly one of them, each a layer id (duplicates count once).
fn layer_ids_param(p: &Value) -> Result<Vec<LayerId>> {
    let give = || bad("layer.delete", "give id or ids");
    let entries: Vec<&Value> = match (p.get("id"), p.get("ids")) {
        (Some(id), None) => vec![id],
        (None, Some(ids)) => ids.as_array().filter(|a| !a.is_empty()).ok_or_else(give)?.iter().collect(),
        _ => return Err(give()),
    };
    let mut ids: Vec<LayerId> = Vec::with_capacity(entries.len());
    for entry in entries {
        let id = entry.as_u64().map(LayerId).ok_or_else(|| bad("layer.delete", "no such layer"))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}
