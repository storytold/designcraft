use super::{Result, SpreadId, Value, bad, json};

/// A parent spread named by prefix, label (`A-Parent`) or index.
pub(super) fn parent_spread_index(d: &designcraft_doc::Document, v: &Value) -> Option<usize> {
    match v {
        Value::Number(n) => n.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < d.parents.len()),
        Value::String(s) => d.parents.iter().position(|p| p.parent.as_ref().is_some_and(|i| i.prefix == *s || i.label() == *s)),
        _ => None,
    }
}

/// A parent named by a command parameter: its id (a number), its full label (`"A-Parent"`), or
/// its prefix (`"A"`) when only one parent has it. `null` or `"[None]"` → `Some(None)` (no parent);
/// missing → `None` (the command's default). Unknown or ambiguous names are errors, so a typo never
/// clears a page's parent.
pub(super) fn parent_ref(cmd: &str, d: &designcraft_doc::Document, v: Option<&Value>) -> Result<Option<Option<SpreadId>>> {
    let Some(v) = v else { return Ok(None) };
    match v {
        Value::Null => Ok(Some(None)),
        Value::String(s) if s == "[None]" => Ok(Some(None)),
        Value::Number(n) => {
            let id = n.as_u64().ok_or_else(|| bad(cmd, format!("no parent with id {n}")))?;
            d.parents.iter().find(|p| p.id.0 == id).map(|p| Some(Some(p.id))).ok_or_else(|| bad(cmd, format!("no parent with id {id}")))
        }
        Value::String(s) => {
            let by = |f: &dyn Fn(&designcraft_doc::ParentInfo) -> bool| -> Vec<SpreadId> {
                d.parents.iter().filter(|p| p.parent.as_ref().is_some_and(f)).map(|p| p.id).collect()
            };
            let mut hits = by(&|i| i.label() == *s);
            if hits.is_empty() {
                hits = by(&|i| i.prefix == *s);
            }
            match hits.as_slice() {
                [id] => Ok(Some(Some(*id))),
                [] => Err(bad(cmd, format!("no parent named `{s}`"))),
                _ => Err(bad(cmd, format!("more than one parent is named `{s}`: give its id"))),
            }
        }
        _ => Err(bad(cmd, "`parent` is a parent id, a parent name or null")),
    }
}

/// Whether a parent other than index `except` is labelled `label` (`A-Parent`). Parents may share
/// a prefix, but a label names one parent.
pub(super) fn parent_label_taken(d: &designcraft_doc::Document, label: &str, except: Option<usize>) -> bool {
    d.parents.iter().enumerate().any(|(i, x)| Some(i) != except && x.parent.as_ref().is_some_and(|o| o.label() == label))
}

/// A parent prefix parameter: trimmed, 1–4 characters, no `-` (it separates prefix and name).
pub(super) fn parent_prefix_param(cmd: &str, p: &Value) -> Result<Option<String>> {
    let Some(v) = p.get("prefix") else { return Ok(None) };
    let s = v.as_str().ok_or_else(|| bad(cmd, "`prefix` is text"))?.trim();
    if s.is_empty() || s.chars().count() > 4 || s.contains('-') {
        return Err(bad(cmd, "a parent prefix has 1 to 4 characters and no `-`"));
    }
    Ok(Some(s.to_string()))
}

/// A parent name parameter: trimmed, not empty, at most 100 characters.
pub(super) fn parent_name_param(cmd: &str, p: &Value) -> Result<Option<String>> {
    let Some(v) = p.get("name") else { return Ok(None) };
    let s = v.as_str().ok_or_else(|| bad(cmd, "`name` is text"))?.trim();
    if s.is_empty() || s.chars().count() > 100 {
        return Err(bad(cmd, "a parent name has 1 to 100 characters"));
    }
    Ok(Some(s.to_string()))
}

/// A parent spread page count parameter: a whole number from 1 to `MAX_SPREAD_PAGES`.
pub(super) fn parent_pages_param(cmd: &str, p: &Value) -> Result<Option<usize>> {
    let Some(v) = p.get("pages").filter(|v| !v.is_null()) else { return Ok(None) };
    let max = designcraft_doc::build::MAX_SPREAD_PAGES;
    let n = v
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| bad(cmd, format!("`pages` must be a whole number from 1 to {max}")))?;
    Ok(Some(n))
}

/// A page dimension parameter (`width` or `height`) in points: finite, `0 < size ≤ 216 in`.
fn parent_dim_param(cmd: &str, p: &Value, key: &str) -> Result<Option<f64>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let x = v
        .as_f64()
        .filter(|x| x.is_finite() && *x > 0.0 && *x <= 15552.0)
        .ok_or_else(|| bad(cmd, format!("{key}: page size out of range (0 < size ≤ 216 in)")))?;
    Ok(Some(x))
}

/// A named page-size preset from `PRESETS` (case-insensitive).
fn parent_preset_param(cmd: &str, p: &Value) -> Result<Option<(f64, f64)>> {
    let Some(v) = p.get("preset").filter(|v| !v.is_null()) else { return Ok(None) };
    let name = v.as_str().ok_or_else(|| bad(cmd, "`preset` is text"))?.trim();
    let pr = designcraft_doc::build::PRESETS
        .iter()
        .find(|pr| pr.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| bad(cmd, format!("unknown preset `{name}`")))?;
    Ok(Some((pr.width, pr.height)))
}

/// An orientation parameter (`"portrait"` or `"landscape"`). Returns `Some(true)` for landscape.
fn parent_orientation_param(cmd: &str, p: &Value) -> Result<Option<bool>> {
    let Some(v) = p.get("orientation").filter(|v| !v.is_null()) else { return Ok(None) };
    let s = v.as_str().ok_or_else(|| bad(cmd, "`orientation` must be \"portrait\" or \"landscape\""))?;
    if s.eq_ignore_ascii_case("portrait") {
        Ok(Some(false))
    } else if s.eq_ignore_ascii_case("landscape") {
        Ok(Some(true))
    } else {
        Err(bad(cmd, "`orientation` must be \"portrait\" or \"landscape\""))
    }
}

/// Layout › Pages › New Parent: prefix, name, Based on Parent, Number of Pages, Page Size and Orientation.
pub(super) fn new_parent(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layout.parents.new";
    let name = parent_name_param(CMD, p)?.unwrap_or_else(|| "Parent".into());
    let prefix = parent_prefix_param(CMD, p)?;
    let pages = parent_pages_param(CMD, p)?;
    let preset = parent_preset_param(CMD, p)?;
    let width = parent_dim_param(CMD, p, "width")?;
    let height = parent_dim_param(CMD, p, "height")?;
    let orientation = parent_orientation_param(CMD, p)?;
    let base = parent_ref(CMD, &s.doc()?.doc, p.get("basedOn"))?.flatten();
    s.edit(|d, _| {
        let prefix = prefix.unwrap_or_else(|| d.next_parent_prefix());
        let label = designcraft_doc::ParentInfo { prefix: prefix.clone(), name: name.clone(), based_on: None }.label();
        if parent_label_taken(d, &label, None) {
            return Err(bad(CMD, format!("a parent named {label} exists")));
        }
        let (mut w, mut h) = preset.unwrap_or((d.settings.page_width, d.settings.page_height));
        if let Some(x) = width {
            w = x;
        }
        if let Some(y) = height {
            h = y;
        }
        if let Some(landscape) = orientation {
            (w, h) = if landscape { (w.max(h), w.min(h)) } else { (w.min(h), w.max(h)) };
        }
        let count = pages.unwrap_or(if d.settings.facing_pages { 2 } else { 1 });
        let base_spread = base.and_then(|b| d.parent_index(b)).and_then(|i| d.parents.get(i)).cloned();
        let default_margins = d.default_margins().fitted_to(d.settings.page_width, d.settings.page_height, w, h);
        let default_columns = d.default_columns();
        let id = d.add_parent_with_pages(&prefix, &name, count, (w, h), default_columns.clone(), default_margins);
        if let Some(sp) = d.parents.iter_mut().find(|x| x.id == id) {
            let sp = std::sync::Arc::make_mut(sp);
            for (qi, pg) in sp.pages.iter_mut().enumerate() {
                if let Some(src) = base_spread.as_ref().and_then(|bsp| bsp.parent_page_at(pg.side, qi).and_then(|bi| bsp.pages.get(bi))) {
                    pg.margins = src.margins;
                    let mut columns = pg.columns_from(src);
                    if columns.valid_positions(pg.margin_rect().width()).is_none() {
                        columns.positions = None;
                    }
                    pg.columns = columns;
                } else if default_columns.positions.is_some() {
                    // Document default columns are right/single-oriented; mirror on left pages.
                    let mw = pg.margin_rect().width();
                    let columns = if pg.side == designcraft_doc::PageSide::Left { default_columns.mirrored(mw) } else { default_columns.clone() };
                    if columns.valid_positions(mw).is_some() {
                        pg.columns.positions = columns.positions;
                    }
                }
            }
            if let Some(info) = sp.parent.as_mut() {
                info.based_on = base;
            }
        }
        Ok(json!({"id": id.0, "prefix": prefix}))
    })
}

/// Target `(width, height)` for parent page `pg` given optional preset/width/height/orientation.
fn resolved_parent_page_size(
    pg: &designcraft_doc::Page,
    preset: Option<(f64, f64)>,
    width: Option<f64>,
    height: Option<f64>,
    orientation: Option<bool>,
) -> (Option<f64>, Option<f64>) {
    let mut w = width.or(preset.map(|p| p.0));
    let mut h = height.or(preset.map(|p| p.1));
    if let Some(landscape) = orientation {
        let ew = w.unwrap_or(pg.width);
        let eh = h.unwrap_or(pg.height);
        (w, h) = if landscape { (Some(ew.max(eh)), Some(ew.min(eh))) } else { (Some(ew.min(eh)), Some(ew.max(eh))) };
    }
    (w, h)
}

/// Layout › Pages › Parent Options: prefix, name, Based on Parent, Number of Pages, Page Size and Orientation.
/// A base that would make a cycle is refused.
pub(super) fn parent_options(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layout.parents.options";
    let prefix = parent_prefix_param(CMD, p)?;
    let name = parent_name_param(CMD, p)?;
    let pages = parent_pages_param(CMD, p)?;
    let preset = parent_preset_param(CMD, p)?;
    let width = parent_dim_param(CMD, p, "width")?;
    let height = parent_dim_param(CMD, p, "height")?;
    let orientation = parent_orientation_param(CMD, p)?;
    let d = &s.doc()?.doc;
    let Some(Some(id)) = parent_ref(CMD, d, p.get("parent"))? else { return Err(bad(CMD, "`parent` names the parent to change")) };
    let pi = d.parent_index(id).ok_or_else(|| bad(CMD, format!("no parent with id {}", id.0)))?;
    let sp = d.parents.get(pi).ok_or_else(|| bad(CMD, "no such parent"))?;
    let info = sp.parent.clone().ok_or_else(|| bad(CMD, "no such parent"))?;
    let base = match parent_ref(CMD, d, p.get("basedOn"))? {
        Some(b) => b,
        None => info.based_on,
    };
    if base == Some(id) {
        return Err(bad(CMD, format!("{} cannot be based on itself", info.label())));
    }
    let label = |d: &designcraft_doc::Document, i: usize| d.parents.get(i).and_then(|x| x.parent.as_ref()).map(|i| i.label());
    if let Some(b) = base
        && d.parent_base_cycles(pi, b)
    {
        let (name, b) = (info.label(), d.parent_index(b).and_then(|i| label(d, i)).unwrap_or_default());
        return Err(bad(CMD, format!("{name} cannot be based on {b}: that would make a cycle")));
    }
    let new = designcraft_doc::ParentInfo {
        prefix: prefix.unwrap_or_else(|| info.prefix.clone()),
        name: name.unwrap_or_else(|| info.name.clone()),
        based_on: base,
    };
    let out = json!({
        "parent": new.label(),
        "prefix": new.prefix,
        "name": new.name,
        "basedOn": base.and_then(|b| d.parent_index(b)).and_then(|i| label(d, i)),
    });
    let pages_changed = pages.is_some_and(|n| n != sp.pages.len());
    let has_size_param = preset.is_some() || width.is_some() || height.is_some() || orientation.is_some();
    let size_changed = has_size_param
        && sp.pages.iter().any(|pg| {
            let (tw, th) = resolved_parent_page_size(pg, preset, width, height, orientation);
            tw.is_some_and(|w| (pg.width - w).abs() > 1e-6) || th.is_some_and(|h| (pg.height - h).abs() > 1e-6)
        });
    if new == info && !pages_changed && !size_changed {
        return Ok(out);
    }
    if new != info && parent_label_taken(d, &new.label(), Some(pi)) {
        return Err(bad(CMD, format!("a parent named {} exists", new.label())));
    }
    s.edit(|d, sel| {
        if let Some(cur) = d.parents.get_mut(pi).map(std::sync::Arc::make_mut).and_then(|x| x.parent.as_mut()) {
            *cur = new;
        } else {
            return Err(bad(CMD, "no such parent"));
        }
        if let Some(count) = pages {
            d.set_parent_page_count(id, count)?;
            sel.items.retain(|i| d.item(*i).is_some());
            if sel.items.is_empty() {
                sel.content = false;
            }
            sel.anchors.retain(|(i, _, _)| d.item(*i).is_some());
            sel.key = sel.key.filter(|i| d.item(*i).is_some());
            sel.text = sel.text.filter(|t| d.story(t.story).is_some()).map(|mut t| {
                if t.frame.is_some_and(|f| d.item(f).is_none()) {
                    t.frame = None;
                }
                t
            });
            sel.cells = sel.cells.filter(|c| d.story(c.story).is_some());
            sel.anchored = sel.anchored.filter(|a| d.story(a.story).is_some());
            sel.guides.retain(|g| g.spread != designcraft_doc::SpreadRef::Parent(pi) || g.page < count);
            if sel.parent_page.is_some_and(|(sid, qi)| sid == id && qi >= count) {
                sel.parent_page = Some((id, count - 1));
            }
        }
        if has_size_param {
            let mut resized = false;
            let sr = designcraft_doc::SpreadRef::Parent(pi);
            let item_pages = super::pages::spread_item_pages(d, sr);
            let n = d.parents.get(pi).map_or(0, |x| x.pages.len());
            for qi in 0..n {
                let Some(pg) = d.parents.get(pi).and_then(|x| x.pages.get(qi)) else { continue };
                let (tw, th) = resolved_parent_page_size(pg, preset, width, height, orientation);
                let rw = tw.filter(|w| (pg.width - *w).abs() > 1e-6);
                let rh = th.filter(|h| (pg.height - *h).abs() > 1e-6);
                if rw.is_some() || rh.is_some() {
                    super::pages::resize_spread_page_with_owners(d, sr, qi, (rw, rh), 0, &item_pages);
                    resized = true;
                }
            }
            if resized {
                d.sync_parent_margins();
            }
        }
        Ok(out)
    })
}

pub(super) fn parent_page_target(d: &designcraft_doc::Document, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    let parent = p.get("parent").and_then(Value::as_u64).map(SpreadId).ok_or_else(|| bad(cmd, "give a parent spread id"))?;
    let si = d.parent_index(parent).ok_or_else(|| bad(cmd, "no such parent"))?;
    let pi = p
        .get("page")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|i| *i < d.parents[si].pages.len())
        .ok_or_else(|| bad(cmd, "no such parent page"))?;
    Ok((si, pi))
}

pub(super) fn parent_page_size(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const ID: &str = "layout.parentPageSize";
    let (si, pi) = parent_page_target(&s.doc()?.doc, p, ID)?;
    let size = |key| {
        p.get(key)
            .map(|v| {
                v.as_f64().filter(|v| v.is_finite() && *v > 0.0 && *v <= 15552.0).ok_or_else(|| bad(ID, "page size out of range (0 < size ≤ 216 in)"))
            })
            .transpose()
    };
    let (w, h) = (size("width")?, size("height")?);
    if w.is_none() && h.is_none() {
        return Err(bad(ID, "give width or height"));
    }
    let anchor = match p.get("anchor") {
        None => 0,
        Some(v) => v.as_u64().filter(|n| *n <= 8).ok_or_else(|| bad(ID, "anchor: 0–8"))? as usize,
    };
    s.edit(|d, _| {
        super::pages::resize_spread_page(d, designcraft_doc::SpreadRef::Parent(si), pi, w, h, anchor);
        d.sync_parent_margins();
        Ok(json!({"parent": d.parents[si].id.0, "page": pi}))
    })
}

#[cfg(test)]
mod parent_margin_tests {
    use designcraft_doc::{Document, Margins};
    use serde_json::json;

    use crate::Session;

    fn margins(d: &Document) -> Vec<(Margins, u32, bool)> {
        (0..d.page_count()).filter_map(|i| d.page(i)).map(|p| (p.margins, p.columns.count, p.local_margins)).collect()
    }

    #[test]
    fn document_setup_margins_let_pages_follow_their_parent_page_again() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [1], "margins": 100})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [2], "margins": 100, "columns": 3})).unwrap();
        s.execute("layout.documentSetup", &json!({"margins": 20})).unwrap();
        let m = margins(&s.doc().unwrap().doc);
        let twenty = Margins::uniform(20.0);
        assert_eq!(m, vec![(twenty, 1, false), (twenty, 1, false), (twenty, 3, true)], "own columns stay local");
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 50})).unwrap();
        let m = margins(&s.doc().unwrap().doc);
        assert_eq!(m[1], (Margins::uniform(50.0), 1, false), "page 2 follows the parent page again");
        assert_eq!(m[2], (twenty, 3, true));
    }

    #[test]
    fn pages_follow_their_parent_pages_margins_unless_set_locally() {
        let mut s = Session::new();
        // Facing: [1] [2 3]; page 3 gets its own margins.
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [2], "margins": 100})).unwrap();
        // A's left page: only the left document page follows.
        let left = json!({"top": 10, "bottom": 20, "inside": 30, "outside": 40});
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "pages": [0], "margins": left, "columns": 2})).unwrap();
        let l = Margins { top: 10.0, bottom: 20.0, inside: 30.0, outside: 40.0 };
        let m = margins(&s.doc().unwrap().doc);
        assert_eq!(m, vec![(Margins::uniform(36.0), 1, false), (l, 2, false), (Margins::uniform(100.0), 1, true)]);
        // A's right page: page 1 follows, page 3 keeps its own.
        s.execute("layout.marginsAndColumns", &json!({"parent": "A-Parent", "pages": [1], "margins": 50})).unwrap();
        let m = margins(&s.doc().unwrap().doc);
        assert_eq!(m, vec![(Margins::uniform(50.0), 1, false), (l, 2, false), (Margins::uniform(100.0), 1, true)]);
        // A page inserted after page 1 pushes page 2 to the right: it takes the right parent page's.
        s.execute("layout.pages.insert", &json!({"after": 0, "count": 1, "parent": "A"})).unwrap();
        let m = margins(&s.doc().unwrap().doc);
        assert_eq!(m[1], (l, 2, false), "the new left page");
        assert_eq!(m[2], (Margins::uniform(50.0), 1, false), "old page 2, now a right page");
        assert_eq!(m[3], (Margins::uniform(100.0), 1, true));
        assert!(s.execute("layout.marginsAndColumns", &json!({"parent": "Z", "margins": 10})).is_err());
    }

    /// Insert Pages before a page, or at the start of the document (`before: 0`), as InDesign's
    /// dialog offers; `after` and `before` together are refused without an undo step.
    #[test]
    fn pages_go_in_before_a_page_or_at_the_start() {
        let mut s = Session::new();
        // Facing: [1] [2 3].
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        let b = s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap();
        let ids = |s: &Session| -> Vec<u64> {
            let d = &s.doc().unwrap().doc;
            (0..d.page_count()).map(|i| d.page(i).unwrap().id.0).collect()
        };
        let parent = |s: &Session, i: usize| s.doc().unwrap().doc.page(i).unwrap().parent.map(|p| p.0);
        let old = ids(&s);
        s.execute("layout.pages.insert", &json!({"before": 0, "parent": "B"})).unwrap();
        let now = ids(&s);
        assert_eq!(now.len(), 4);
        assert_eq!(now[1..], old[..], "the old pages follow the new first page");
        assert_eq!(parent(&s, 0), Some(b));
        // Before page 4 (index 3, the old page 3): two pages without a parent.
        s.execute("layout.pages.insert", &json!({"before": 3, "count": 2, "parent": null})).unwrap();
        let then = ids(&s);
        assert_eq!(then.len(), 6);
        assert_eq!(then[..3], now[..3]);
        assert_eq!(then[5], old[2]);
        assert_eq!((parent(&s, 3), parent(&s, 4)), (None, None));
        // Refused without a change or an undo step: both placements, even one of them null, and a
        // placement that isn't a page index.
        let undo = s.doc().unwrap().history.undo.len();
        for bad in [
            json!({"after": 0, "before": 1}),
            json!({"after": 0, "before": null}),
            json!({"after": null, "before": 1}),
            json!({"before": -1}),
            json!({"before": "0"}),
            json!({"before": null}),
            json!({"after": 1.5}),
            json!({"before": 6}),
            json!({"before": 99}),
        ] {
            assert!(s.execute("layout.pages.insert", &bad).is_err(), "{bad}");
            assert_eq!(s.doc().unwrap().history.undo.len(), undo, "{bad}");
            assert_eq!(ids(&s), then, "{bad}");
        }
    }

    #[test]
    fn applying_a_parent_gives_its_margins_and_local_margins_stay_local() {
        let mut s = Session::new();
        // Facing: [1] [2 3].
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"parent": "B", "margins": 70, "columns": 3})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        let m = margins(&s.doc().unwrap().doc);
        assert_eq!(m[1], (Margins::uniform(70.0), 3, false), "the page takes B's margins");
        // Page 3 is given margins equal to A's: they are its own all the same.
        s.execute("layout.marginsAndColumns", &json!({"pages": [2], "margins": 36})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 20})).unwrap();
        let m = margins(&s.doc().unwrap().doc);
        assert_eq!(m[0], (Margins::uniform(20.0), 1, false));
        assert_eq!(m[1], (Margins::uniform(70.0), 3, false), "B's page is not A's");
        assert_eq!(m[2], (Margins::uniform(36.0), 1, true));
        // Back to A: page 2 follows A again.
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "A"})).unwrap();
        assert_eq!(margins(&s.doc().unwrap().doc)[1], (Margins::uniform(20.0), 1, false));
    }

    #[test]
    fn parent_guides_show_on_pages_but_stay_on_the_parent() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        // A vertical guide 100 pt into A's right page (x = 612 in the parent spread).
        s.execute("guide.add", &json!({"spread": {"kind": "parent", "index": 0}, "page": 1, "orientation": "vertical", "position": 712})).unwrap();
        let d = &s.doc().unwrap().doc;
        let right = d.page(0).unwrap();
        let shown: Vec<f64> = d.parent_guides(right).map(|g| g.position).collect();
        assert_eq!(shown, vec![100.0], "moved to the document page's place");
        assert_eq!(d.parent_guides(d.page(1).unwrap()).count(), 0, "the left page shows A's left page's guides");
        // Not the document page's own: not listed, moved or deleted from there.
        assert_eq!(s.execute("guide.list", &json!({"spread": 0})).unwrap(), json!([]));
        assert!(s.execute("guide.move", &json!({"spread": 0, "page": 0, "index": 0, "position": 50})).is_err());
        assert!(s.execute("guide.delete", &json!({"spread": 0, "page": 0, "index": 0})).is_err());
    }
}

#[cfg(test)]
mod parent_tests {
    use serde_json::json;

    fn parent_of(s: &crate::Session, page: usize) -> Option<u64> {
        s.doc().unwrap().doc.page(page).unwrap().parent.map(|p| p.0)
    }

    #[test]
    fn parents_with_one_prefix_stay_distinct() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let a = s.execute("layout.parents.new", &json!({"prefix": "IMG", "name": "Parent"})).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("layout.parents.new", &json!({"prefix": "IMG", "name": "Half"})).unwrap()["id"].as_u64().unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [0], "parent": b})).unwrap();
        assert_eq!(parent_of(&s, 0), Some(b));
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "IMG-Half"})).unwrap();
        assert_eq!(parent_of(&s, 1), Some(b));
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "IMG-Parent"})).unwrap();
        assert_eq!(parent_of(&s, 1), Some(a));
        // A prefix two parents share, or a name no parent has, is an error and changes nothing.
        assert!(s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "IMG"})).is_err());
        assert!(s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "Nope"})).is_err());
        assert!(s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": 999_999})).is_err());
        assert_eq!(parent_of(&s, 1), Some(a));
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "[None]"})).unwrap();
        assert_eq!(parent_of(&s, 1), None);
    }

    #[test]
    fn new_parents_take_the_next_letters_and_options_rename_them() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let b = s.execute("layout.parents.new", &json!({})).unwrap();
        assert_eq!(b["prefix"], "B");
        let c = s.execute("layout.parents.new", &json!({"basedOn": "A"})).unwrap();
        assert_eq!(c["prefix"], "C");
        let (b, c) = (b["id"].as_u64().unwrap(), c["id"].as_u64().unwrap());
        let info = |s: &crate::Session, id: u64| {
            let d = &s.doc().unwrap().doc;
            d.parents.iter().find(|p| p.id.0 == id).and_then(|p| p.parent.clone()).unwrap()
        };
        assert!(info(&s, c).based_on.is_some());
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": b})).unwrap();
        let r = s.execute("layout.parents.options", &json!({"parent": "B", "prefix": " Z ", "name": "Cover"})).unwrap();
        assert_eq!(r["parent"], "Z-Cover");
        assert_eq!(info(&s, b).label(), "Z-Cover");
        // The page keeps its parent, now called Z-Cover; Based On is untouched when not given.
        assert_eq!(parent_of(&s, 1), Some(b));
        assert!(info(&s, c).based_on.is_some());
        s.execute("layout.parents.options", &json!({"parent": "C", "name": "Back"})).unwrap();
        assert_eq!(info(&s, c).label(), "C-Back");
        assert!(info(&s, c).based_on.is_some(), "a rename keeps the base");
        // Bad prefixes and names change nothing and add no history.
        let undo = s.doc().unwrap().history.undo.len();
        for bad in [json!({"prefix": ""}), json!({"prefix": "ABCDE"}), json!({"prefix": "A-B"}), json!({"name": "  "}), json!({"prefix": 3})] {
            let mut p = bad.clone();
            p["parent"] = json!(b);
            assert!(s.execute("layout.parents.options", &p).is_err(), "{bad}");
            assert!(s.execute("layout.parents.new", &bad).is_err(), "{bad}");
        }
        assert!(s.execute("layout.parents.options", &json!({"parent": "C", "basedOn": "C-Back"})).is_err());
        // A label names one parent: taking another parent's label is refused, a prefix may be shared.
        assert!(s.execute("layout.parents.options", &json!({"parent": "C-Back", "prefix": "Z", "name": "Cover"})).is_err());
        assert!(s.execute("layout.parents.new", &json!({"prefix": "Z", "name": "Cover"})).is_err());
        assert!(s.execute("layout.parents.options", &json!({"parent": "C-Back", "prefix": "Z"})).is_ok());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        assert_eq!(info(&s, b).label(), "Z-Cover");
        // Four characters, including non-Latin ones, are fine.
        s.execute("layout.parents.options", &json!({"parent": b, "prefix": "表紙ページ".chars().take(4).collect::<String>()})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(info(&s, b).label(), "Z-Cover");
    }

    #[test]
    fn duplicate_parent_copies_pages_and_items_with_a_new_prefix() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let a = json!({"kind": "parent", "index": 0});
        s.execute("frame.create", &json!({"spread": a, "rect": [40, 40, 200, 100], "content": "text"})).unwrap();
        s.execute("frame.create", &json!({"spread": a, "rect": [60, 200, 160, 300]})).unwrap();
        let n = s.doc().unwrap().doc.parents.len();
        let r = s.execute("layout.parents.duplicate", &json!({"parent": "A-Parent"})).unwrap();
        assert_eq!(r["prefix"], "B");
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.parents.len(), n + 1);
        let (src, copy) = (&d.parents[0], &d.parents[n]);
        assert_eq!(copy.id.0, r["id"].as_u64().unwrap());
        assert_eq!(copy.parent.as_ref().unwrap().label(), "B-Parent");
        assert_eq!(copy.pages.len(), src.pages.len());
        assert_eq!(copy.items.len(), 2);
        assert!(copy.pages.iter().all(|p| src.pages.iter().all(|q| q.id != p.id)));
        assert!(copy.items.iter().all(|i| src.items.iter().all(|j| j.id != i.id)));
        // The copied text frame has its own story.
        let story = |it: &designcraft_doc::Item| it.text_frame().map(|t| t.story);
        let (s0, s1) = (src.items.iter().find_map(|i| story(i)), copy.items.iter().find_map(|i| story(i)));
        assert!(s0.is_some() && s1.is_some() && s0 != s1);
        assert!(s.execute("layout.parents.duplicate", &json!({"parent": "Nope"})).is_err());
        assert!(s.execute("layout.parents.duplicate", &json!({})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.parents.len(), n);
    }

    #[test]
    fn edit_parents_shows_the_named_parent() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let ids: Vec<u64> =
            ["B", "C", "D"].iter().map(|p| s.execute("layout.parents.new", &json!({"prefix": p})).unwrap()["id"].as_u64().unwrap()).collect();
        s.ui_requests.clear();
        let r = s.execute("layout.parents.edit", &json!({"parent": ids[2]})).unwrap();
        assert_eq!(r, json!({"on": true, "parent": ids[2]}));
        assert!(s.doc().unwrap().editing_parents);
        let n = s.doc().unwrap().doc.parent_index(designcraft_doc::SpreadId(ids[2])).unwrap();
        let shown: Vec<_> = s
            .ui_requests
            .iter()
            .filter_map(|r| match r {
                crate::UiRequest::View { params } => params.get("showSpread").cloned(),
                _ => None,
            })
            .collect();
        assert_eq!(shown, vec![json!({"kind": "parent", "index": n})]);
        let r = s.execute("layout.parents.edit", &json!({"on": true, "parent": "C-Parent"})).unwrap();
        assert_eq!(r["parent"], ids[1]);
        assert!(s.execute("layout.parents.edit", &json!({"parent": "Z-Parent"})).is_err());
        let r = s.execute("layout.parents.edit", &json!({"on": false})).unwrap();
        assert_eq!(r, json!({"on": false, "parent": null}));
        assert!(!s.doc().unwrap().editing_parents);
    }

    /// A new parent takes the document's default columns, dragged column guides included: the right
    /// parent page as the right/single orientation has them, the left one mirrored across the spine.
    /// `document.inspect` reports where those columns are.
    #[test]
    fn a_new_parent_keeps_dragged_columns() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let dragged = designcraft_doc::Columns { count: 2, gutter: 12.0, positions: Some(vec![0.0, 100.0, 130.0, 540.0]) };
        // Set what an IDML import with custom MarginPreference column positions leaves.
        s.edit(|d, _| {
            d.settings.columns = Some(dragged.clone());
            let pg = &mut std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0];
            (pg.columns, pg.local_margins) = (dragged.clone(), true);
            Ok(())
        })
        .unwrap();
        let id = s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        let parent = d.parents.iter().find(|p| p.id.0 == id).unwrap();
        assert_eq!(parent.pages.len(), 2);
        let side = |s: designcraft_doc::PageSide| parent.pages.iter().find(|p| p.side == s).unwrap();
        let (left, right) = (side(designcraft_doc::PageSide::Left), side(designcraft_doc::PageSide::Right));
        assert_eq!(right.columns, dragged);
        assert_eq!(right.column_rects().iter().map(|r| r.width()).collect::<Vec<_>>(), vec![100.0, 410.0]);
        assert_eq!(left.columns.positions, Some(vec![0.0, 410.0, 440.0, 540.0]));
        assert_eq!(left.column_rects().iter().map(|r| r.width()).collect::<Vec<_>>(), vec![410.0, 100.0]);

        let inspect = s.execute("document.inspect", &json!({})).unwrap();
        let page = &inspect["spreads"][0]["pages"][0];
        assert_eq!((page["columns"].clone(), page["customColumns"].clone()), (json!(2), json!(true)), "{page}");
        assert_eq!(page["columnRects"][0], json!([36.0, 36.0, 136.0, 756.0]), "{page}");
    }

    fn columns_of(s: &crate::Session, abs: usize) -> (Option<Vec<f64>>, bool) {
        let pg = s.doc().unwrap().doc.page(abs).unwrap().clone();
        (pg.columns.positions, pg.local_margins)
    }

    /// Three columns across a 540 pt margin box (36 pt margins), column guides unlocked.
    fn three_columns(pages: u64) -> crate::Session {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": pages})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "columns": 3, "gutter": 12})).unwrap();
        s.execute("view.lockColumnGuides", &json!({"on": false})).unwrap();
        s
    }

    /// Dragging a column guide moves its gutter's two guides together, stops at the neighbouring
    /// gutter and the margin, makes a following page's columns its own, and undoes in one step.
    #[test]
    fn move_column_guide_moves_the_gutter_pair_within_its_neighbours() {
        let mut s = three_columns(1);
        assert_eq!(columns_of(&s, 0), (None, false), "the page follows A");
        let mv =
            |s: &mut crate::Session, gutter: u64, x: f64| s.execute("layout.moveColumnGuide", &json!({"page": 0, "gutter": gutter, "position": x}));
        let r = mv(&mut s, 0, 236.0).unwrap();
        assert_eq!(r, json!({"positions": [0.0, 200.0, 212.0, 356.0, 368.0, 540.0], "left": 236.0}));
        assert_eq!(columns_of(&s, 0), (Some(vec![0.0, 200.0, 212.0, 356.0, 368.0, 540.0]), true));
        let inspect = s.execute("document.inspect", &json!({})).unwrap();
        assert_eq!(inspect["spreads"][0]["pages"][0]["columnRects"][0], json!([36.0, 36.0, 236.0, 756.0]));
        // Past the next gutter: it stops there, and the middle column has no width.
        assert_eq!(mv(&mut s, 0, 1000.0).unwrap()["left"], json!(36.0 + 344.0));
        // Past the right margin: the last gutter stops 12 pt (its width) inside it.
        assert_eq!(mv(&mut s, 1, 1e12).unwrap()["positions"], json!([0.0, 344.0, 356.0, 528.0, 540.0, 540.0]));
        // Past the left margin.
        assert_eq!(mv(&mut s, 0, -1e12).unwrap()["positions"], json!([0.0, 0.0, 12.0, 528.0, 540.0, 540.0]));
        for _ in 0..3 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(columns_of(&s, 0), (Some(vec![0.0, 200.0, 212.0, 356.0, 368.0, 540.0]), true));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(columns_of(&s, 0), (None, false), "one undo step per drag");
    }

    /// On a parent page the drag changes the parent, and the document pages that follow it get
    /// the new columns; a page with columns of its own keeps them.
    #[test]
    fn move_column_guide_on_a_parent_reaches_the_pages_that_follow_it() {
        let mut s = three_columns(3);
        // Page 1, the left page of spread 1, gets columns of its own.
        let x = s.doc().unwrap().doc.spreads[1].pages[0].margin_rect().x0 + 300.0;
        s.execute("layout.moveColumnGuide", &json!({"spread": 1, "page": 0, "gutter": 1, "position": x})).unwrap();
        let own = columns_of(&s, 1);
        assert!(own.1 && own.0.is_some());
        let d = &s.doc().unwrap().doc;
        // A's right page: the one page 0 (a right page) and page 2 follow.
        let x0 = d.parents[0].pages[1].margin_rect().x0;
        s.execute("layout.moveColumnGuide", &json!({"parent": "A", "page": 1, "gutter": 0, "position": x0 + 100.0})).unwrap();
        let moved = vec![0.0, 100.0, 112.0, 356.0, 368.0, 540.0];
        assert_eq!(s.doc().unwrap().doc.parents[0].pages[1].columns.positions, Some(moved.clone()));
        assert_eq!(columns_of(&s, 0), (Some(moved.clone()), false));
        assert_eq!(columns_of(&s, 2), (Some(moved), false));
        assert_eq!(columns_of(&s, 1), own, "page 1's columns are its own");
        // The same parent page by spread reference.
        let spread = json!({"kind": "parent", "index": 0});
        s.execute("layout.moveColumnGuide", &json!({"spread": spread, "page": 1, "gutter": 0, "position": x0 + 50.0})).unwrap();
        assert_eq!(columns_of(&s, 0).0.unwrap()[1], 50.0);
    }

    /// A drag's preview in one document is put back there when another document became active.
    #[test]
    fn a_column_guide_preview_is_cancelled_in_its_own_document() {
        let mut s = three_columns(1);
        let uid = s.doc().unwrap().uid;
        s.begin_interaction("Move Column Guide").unwrap();
        s.preview("layout.moveColumnGuide", json!({"page": 0, "gutter": 0, "position": 236})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        s.cancel_interaction_of(uid);
        s.set_active(0);
        assert!(s.doc().unwrap().interaction.is_none());
        assert_eq!(columns_of(&s, 0), (None, false));
    }

    #[test]
    fn move_column_guide_refuses_while_locked_and_hostile_params() {
        let mut s = three_columns(1);
        s.execute("view.lockColumnGuides", &json!({"on": true})).unwrap();
        assert!(s.execute("layout.moveColumnGuide", &json!({"page": 0, "gutter": 0, "position": 200})).is_err());
        assert_eq!(columns_of(&s, 0), (None, false));
        s.execute("view.lockColumnGuides", &json!({"on": false})).unwrap();
        for p in [
            json!({"page": 0, "gutter": 0}),
            json!({"page": 0, "gutter": 0, "position": f64::NAN}),
            json!({"page": 0, "gutter": 0, "position": "200"}),
            json!({"page": 0, "gutter": 2, "position": 200}),
            json!({"page": 0, "gutter": u64::MAX, "position": 200}),
            json!({"page": 0, "gutter": -1, "position": 200}),
            json!({"page": 0, "gutter": 0.5, "position": 200}),
            json!({"page": 9, "gutter": 0, "position": 200}),
            json!({"page": u64::MAX, "gutter": 0, "position": 200}),
            json!({"gutter": 0, "position": 200}),
            json!({"spread": 99, "page": 0, "gutter": 0, "position": 200}),
            json!({"parent": "Z", "page": 0, "gutter": 0, "position": 200}),
            json!({"page": 0, "gutter": 0, "position": f64::MAX}),
        ] {
            let r = s.execute("layout.moveColumnGuide", &p);
            // A huge but finite position is clamped to the margin; everything else is refused.
            assert!(r.is_err() || p["position"] == json!(f64::MAX), "{p}: {r:?}");
        }
    }
}

#[cfg(test)]
mod parent_base_tests {
    use serde_json::{Value, json};

    fn rect(s: &mut crate::Session, spread: Value, r: [f64; 4], swatch: &str) -> u64 {
        let id = s.execute("frame.create", &json!({"spread": spread, "rect": r, "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [id], "swatch": swatch})).unwrap();
        id
    }

    fn page(s: &crate::Session, abs: usize) -> designcraft_render::Rendered {
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        rr.render_page(&s.doc().unwrap().doc, &s.cache, abs, 1.0, false, &Default::default()).unwrap()
    }

    /// Parent A (black), parent B based on A (cyan, half over A's square), and a page item (paper)
    /// over B's: the page draws A, then B, then its own items.
    #[test]
    fn based_on_parent_draws_base_items_under_parent_items() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 400, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B", "name": "Opening"})).unwrap();
        rect(&mut s, json!({"kind": "parent", "index": 0}), [0.0, 0.0, 200.0, 200.0], "[Black]");
        rect(&mut s, json!({"kind": "parent", "index": 1}), [100.0, 0.0, 300.0, 200.0], "C=100 M=0 Y=0 K=0");
        rect(&mut s, json!(1), [150.0, 0.0, 190.0, 40.0], "[Paper]");
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        let black = |p: [u8; 4]| p[0] < 80 && p[1] < 80 && p[2] < 80;
        let cyan = |p: [u8; 4]| p[0] < 80 && p[1] > 120 && p[2] > 180;
        let paper = |p: [u8; 4]| p[0] > 240 && p[1] > 240 && p[2] > 240;
        assert!(paper(page(&s, 1).pixel(50, 100)), "B alone does not show A's items");

        let r = s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
        assert_eq!(r, json!({"parent": "B-Opening", "prefix": "B", "name": "Opening", "basedOn": "A-Parent"}));
        let img = page(&s, 1);
        assert!(black(img.pixel(50, 100)), "A's item: {:?}", img.pixel(50, 100));
        assert!(cyan(img.pixel(150, 150)), "B's item over A's: {:?}", img.pixel(150, 150));
        assert!(paper(img.pixel(170, 20)), "the page's item over B's: {:?}", img.pixel(170, 20));
        assert!(black(page(&s, 0).pixel(50, 100)) && !cyan(page(&s, 0).pixel(250, 100)), "page 1 uses A only");
        // Parent B itself shows A's items under its own.
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let placed = [designcraft_render::Placed { spread: designcraft_doc::SpreadRef::Parent(1), xf: designcraft_geom::Affine::IDENTITY }];
        let opts = designcraft_render::RenderOptions { background: Some([255, 255, 255, 255]), ..Default::default() };
        let img = rr.render(&s.doc().unwrap().doc, &s.cache, &placed, (400, 400), designcraft_geom::Affine::IDENTITY, &opts);
        assert!(black(img.pixel(50, 100)) && cyan(img.pixel(150, 150)), "{:?} {:?}", img.pixel(50, 100), img.pixel(150, 150));
        let inspect = s.execute("document.inspect", &json!({})).unwrap();
        assert_eq!(inspect["parents"][1]["basedOn"], "A-Parent");
        assert_eq!(inspect["parents"][0]["basedOn"], Value::Null);

        // Cycles are refused.
        assert!(s.execute("layout.parents.options", &json!({"parent": "A", "basedOn": "B"})).is_err());
        assert!(s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "B-Opening"})).is_err());
        assert!(s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "Z"})).is_err());

        s.execute("edit.undo", &json!({})).unwrap();
        assert!(paper(page(&s, 1).pixel(50, 100)), "undo clears Based on Parent");
        s.execute("edit.redo", &json!({})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": null})).unwrap();
        assert_eq!(s.execute("document.inspect", &json!({})).unwrap()["parents"][1]["basedOn"], Value::Null);
    }

    /// Parent B based on A: an A item that B's page overrides, or all of A when B's page hides
    /// its parent's items, is gone from the pages using B and from B itself; B's own items stay.
    #[test]
    fn a_parent_page_hides_the_base_items_it_overrides_or_hides() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"width": 400, "height": 400, "pages": 2, "facingPages": false, "margins": 0})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let a_item = rect(&mut s, json!({"kind": "parent", "index": 0}), [0.0, 0.0, 200.0, 200.0], "[Black]");
        rect(&mut s, json!({"kind": "parent", "index": 1}), [200.0, 0.0, 400.0, 200.0], "C=100 M=0 Y=0 K=0");
        s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        let black = |p: [u8; 4]| p[0] < 80 && p[1] < 80 && p[2] < 80;
        let cyan = |p: [u8; 4]| p[0] < 80 && p[1] > 120 && p[2] > 180;
        let parent_b = |s: &crate::Session| {
            let mut rr = designcraft_render::Renderer::new();
            rr.threads = 0;
            let placed = [designcraft_render::Placed { spread: designcraft_doc::SpreadRef::Parent(1), xf: designcraft_geom::Affine::IDENTITY }];
            let opts = designcraft_render::RenderOptions { background: Some([255, 255, 255, 255]), ..Default::default() };
            rr.render(&s.doc().unwrap().doc, &s.cache, &placed, (400, 400), designcraft_geom::Affine::IDENTITY, &opts)
        };
        assert!(black(page(&s, 1).pixel(50, 100)) && cyan(page(&s, 1).pixel(300, 100)));
        let set_b_page = |s: &mut crate::Session, f: &dyn Fn(&mut designcraft_doc::Page)| {
            s.edit(|d, _| {
                f(&mut std::sync::Arc::make_mut(&mut d.parents[1]).pages[0]);
                Ok(())
            })
            .unwrap();
        };
        // B's page overrides A's square.
        set_b_page(&mut s, &|p| p.overridden = vec![designcraft_doc::ItemId(a_item)]);
        let img = page(&s, 1);
        assert!(!black(img.pixel(50, 100)) && cyan(img.pixel(300, 100)), "{:?} {:?}", img.pixel(50, 100), img.pixel(300, 100));
        assert!(!black(parent_b(&s).pixel(50, 100)) && cyan(parent_b(&s).pixel(300, 100)));
        assert!(black(page(&s, 0).pixel(50, 100)), "a page using A still shows it");
        // B's page hides its parent's items.
        set_b_page(&mut s, &|p| {
            p.overridden.clear();
            p.show_parent_items = false;
        });
        let img = page(&s, 1);
        assert!(!black(img.pixel(50, 100)) && cyan(img.pixel(300, 100)), "{:?} {:?}", img.pixel(50, 100), img.pixel(300, 100));
        assert!(!black(parent_b(&s).pixel(50, 100)) && cyan(parent_b(&s).pixel(300, 100)));
    }

    /// A's page-number marker shown on parent XYZ (based on A) reads XYZ, as markers on XYZ's own items do.
    #[test]
    fn base_parent_markers_read_the_showing_parent() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "XYZ"})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": "XYZ", "basedOn": "A"})).unwrap();
        let marker = designcraft_doc::story::PAGE_NUMBER.to_string();
        let r = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 30, 500, 60], "content": "text", "text": marker}))
            .unwrap();
        let d = s.doc().unwrap().doc.clone();
        let sid = d.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        let glyphs = |on| -> usize {
            let cs = s.cache.get_on(&d, sid, on);
            cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
        };
        assert_eq!(glyphs(designcraft_compose::ShownOn::Own), 1, "A");
        assert_eq!(glyphs(designcraft_compose::ShownOn::Parent(1)), 3, "XYZ");
    }

    /// A file whose parents are based on each other opens, with the cycle broken and reported.
    #[test]
    fn opening_a_parent_cycle_breaks_it_with_a_warning() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        let mut d = s.doc().unwrap().doc.as_ref().clone();
        let (a, b) = (d.parents[0].id, d.parents[1].id);
        std::sync::Arc::make_mut(&mut d.parents[0]).parent.as_mut().unwrap().based_on = Some(b);
        std::sync::Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(a);
        let b64 = crate::cmd::base64_encode(&crate::cmd::to_bytes(&d).unwrap());
        let r = s.execute("file.openBytes", &json!({"name": "cycle", "base64": b64})).unwrap();
        assert!(r["warnings"].to_string().contains("cycle"), "{r}");
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.parents[0].parent.as_ref().unwrap().based_on, None);
        assert_eq!(d.parents[1].parent.as_ref().unwrap().based_on, Some(a));
    }

    #[test]
    fn new_parent_accepts_page_count_preset_custom_size_and_orientation() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();

        let cover = s
            .execute("layout.parents.new", &json!({"prefix": "C", "name": "Cover", "pages": 3, "preset": "A4", "orientation": "landscape"}))
            .unwrap();
        let cover_id = designcraft_doc::SpreadId(cover["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let sp = &d.parents[d.parent_index(cover_id).unwrap()];
        assert_eq!(sp.pages.len(), 3);
        assert_eq!(
            sp.pages.iter().map(|p| p.side).collect::<Vec<_>>(),
            vec![designcraft_doc::PageSide::Left, designcraft_doc::PageSide::Right, designcraft_doc::PageSide::Right]
        );
        let a4 = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A4").unwrap();
        for (i, pg) in sp.pages.iter().enumerate() {
            assert!(pg.width > pg.height, "landscape page {i}");
            assert!((pg.width - a4.height).abs() < 1e-6 && (pg.height - a4.width).abs() < 1e-6);
        }
        assert!((sp.pages[1].x - sp.pages[0].width).abs() < 1e-6);
        assert!((sp.pages[2].x - (sp.pages[0].width + sp.pages[1].width)).abs() < 1e-6);

        let spine = s.execute("layout.parents.new", &json!({"prefix": "S", "name": "Spine", "pages": 1, "width": 36.0, "height": 792.0})).unwrap();
        let spine_id = designcraft_doc::SpreadId(spine["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let sp = &d.parents[d.parent_index(spine_id).unwrap()];
        assert_eq!(sp.pages.len(), 1);
        assert_eq!(sp.pages[0].side, designcraft_doc::PageSide::Single);
        assert_eq!((sp.pages[0].width, sp.pages[0].height), (36.0, 792.0));

        let undo = s.doc().unwrap().history.undo.len();
        let parent_count = s.doc().unwrap().doc.parents.len();
        for bad in [
            json!({"pages": 0}),
            json!({"pages": 11}),
            json!({"pages": 1.5}),
            json!({"pages": "2"}),
            json!({"preset": "NoSuchPreset"}),
            json!({"width": 0}),
            json!({"width": -10}),
            json!({"height": 20000}),
            json!({"width": "wide"}),
            json!({"orientation": "diagonal"}),
        ] {
            assert!(s.execute("layout.parents.new", &bad).is_err(), "{bad}");
            assert_eq!(s.doc().unwrap().history.undo.len(), undo, "{bad}");
            assert_eq!(s.doc().unwrap().doc.parents.len(), parent_count, "{bad}");
        }
    }

    #[test]
    fn parent_options_changes_page_count_size_and_orientation_in_one_undo_step() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let b_id = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let left_item = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 1}, "rect": [40, 40, 200, 120]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let right_item = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 1}, "rect": [660, 40, 820, 120]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("layout.selectParentPage", &json!({"parent": b_id.0, "page": 1})).unwrap();

        let undo_before = s.doc().unwrap().history.undo.len();
        s.execute("layout.parents.options", &json!({"parent": b_id.0, "pages": 1, "preset": "A5", "orientation": "landscape"})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 1);
        assert_eq!(s.doc().unwrap().selection.parent_page, Some((b_id, 0)), "selection clamped to surviving page");

        let a5 = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A5").unwrap();
        let d = &s.doc().unwrap().doc;
        let sp = &d.parents[1];
        assert_eq!(sp.pages.len(), 1);
        assert_eq!(sp.pages[0].side, designcraft_doc::PageSide::Single);
        assert!((sp.pages[0].width - a5.height).abs() < 1e-6 && (sp.pages[0].height - a5.width).abs() < 1e-6);
        assert!(d.item(designcraft_doc::ItemId(left_item)).is_some(), "surviving page keeps its item");
        assert!(d.item(designcraft_doc::ItemId(right_item)).is_none(), "removed page item is deleted");

        // No-op with identical values adds no undo entry.
        let undo_after = s.doc().unwrap().history.undo.len();
        s.execute("layout.parents.options", &json!({"parent": b_id.0, "pages": 1, "orientation": "landscape"})).unwrap();
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_after);

        // One undo step restores both pages, their items and original size.
        s.execute("edit.undo", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.parents[1].pages.len(), 2);
        assert!(d.item(designcraft_doc::ItemId(left_item)).is_some());
        assert!(d.item(designcraft_doc::ItemId(right_item)).is_some());

        // Growing to 3 pages and flipping orientation per-page on mixed sizes keeps distinct sizes.
        s.execute("layout.parents.options", &json!({"parent": b_id.0, "pages": 3})).unwrap();
        assert_eq!(s.doc().unwrap().doc.parents[1].pages.len(), 3);
        s.execute("layout.parentPageSize", &json!({"parent": b_id.0, "page": 0, "width": 200.0, "height": 500.0})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": b_id.0, "orientation": "landscape"})).unwrap();
        let sp = &s.doc().unwrap().doc.parents[1];
        assert_eq!((sp.pages[0].width, sp.pages[0].height), (500.0, 200.0));
        assert!(sp.pages[1].width > sp.pages[1].height && sp.pages[1].width > sp.pages[0].width);
    }

    #[test]
    fn parent_options_shrink_reconciles_deleted_object_and_text_selections() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;
        let keep_id = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [40, 40, 200, 120]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let drop_id = s
            .execute(
                "frame.create",
                &json!({"spread": {"kind": "parent", "index": 0}, "rect": [660, 40, 820, 120], "content": "text", "text": "hello"}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let drop_story = s.doc().unwrap().doc.item(designcraft_doc::ItemId(drop_id)).unwrap().text_frame().unwrap().story;

        // Selecting both a surviving and a dropped item keeps only the live one so transform.move succeeds.
        s.execute("selection.set", &json!({"ids": [keep_id, drop_id]})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": a_id, "pages": 1})).unwrap();
        assert_eq!(s.doc().unwrap().selection.items, vec![designcraft_doc::ItemId(keep_id)]);
        s.execute("transform.move", &json!({"dx": 10.0, "dy": 5.0})).unwrap();

        // A text caret in a deleted page's last-frame story is cleared when shrinking.
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.doc_mut().unwrap().selection.text =
            Some(designcraft_doc::TextSel { story: drop_story, anchor: 0, focus: 0, frame: Some(designcraft_doc::ItemId(drop_id)), cell: None });
        s.execute("layout.parents.options", &json!({"parent": a_id, "pages": 1})).unwrap();
        assert!(s.doc().unwrap().selection.text.is_none(), "deleted story text selection must be cleared");
    }

    #[test]
    fn parent_options_bulk_resize_keeps_pasteboard_items_aligned() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true, "width": 612.0, "height": 792.0})).unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;
        let on_page = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20.0, 40.0, 80.0, 100.0]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let pasteboard = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [-80.0, 40.0, -20.0, 100.0]})).unwrap()
            ["id"]
            .as_u64()
            .unwrap();
        let before_page_x = s.doc().unwrap().doc.parents[0].pages[0].x;
        let before_pb_offset = s.doc().unwrap().doc.item(designcraft_doc::ItemId(pasteboard)).unwrap().bounds().center().x - before_page_x;
        let before_on_offset = s.doc().unwrap().doc.item(designcraft_doc::ItemId(on_page)).unwrap().bounds().center().x - before_page_x;

        s.execute("layout.parents.options", &json!({"parent": a_id, "width": 300.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let after_page_x = d.parents[0].pages[0].x;
        assert!((after_page_x - 312.0).abs() < 1e-6, "left page shifts to keep spine: {after_page_x}");
        let after_pb_offset = d.item(designcraft_doc::ItemId(pasteboard)).unwrap().bounds().center().x - after_page_x;
        let after_on_offset = d.item(designcraft_doc::ItemId(on_page)).unwrap().bounds().center().x - after_page_x;
        assert!((after_on_offset - before_on_offset).abs() < 1e-6, "on-page item keeps offset");
        assert!((after_pb_offset - before_pb_offset).abs() < 1e-6, "pasteboard item keeps offset: {after_pb_offset} vs {before_pb_offset}");
    }

    #[test]
    fn parent_resize_overlapping_pages_prefers_finite_page_over_outer_fallback() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;
        // Overlapping imported-style pages: page 0 at [100, 200] listed before page 1 at [0, 300].
        s.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.parents[0]);
            sp.pages[0].x = 100.0;
            sp.pages[0].width = 100.0;
            sp.pages[0].side = designcraft_doc::PageSide::Single;
            sp.pages[1].x = 0.0;
            sp.pages[1].width = 300.0;
            sp.pages[1].side = designcraft_doc::PageSide::Single;
            Ok(())
        })
        .unwrap();
        let on_b = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [230.0, 40.0, 270.0, 100.0]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let before_b_offset =
            s.doc().unwrap().doc.item(designcraft_doc::ItemId(on_b)).unwrap().bounds().center().x - s.doc().unwrap().doc.parents[0].pages[1].x;

        s.execute("layout.parentPageSize", &json!({"parent": a_id, "page": 0, "width": 150.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let after_b_offset = d.item(designcraft_doc::ItemId(on_b)).unwrap().bounds().center().x - d.parents[0].pages[1].x;
        assert!((after_b_offset - before_b_offset).abs() < 1e-6, "item on B follows B, not A: {after_b_offset} vs {before_b_offset}");
    }

    #[test]
    fn parent_options_bulk_resize_moves_pasteboard_item_in_page_gap() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;
        // Imported non-facing parent pages with a gap: page 0 at [0, 100], page 1 at [200, 300].
        s.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.parents[0]);
            sp.pages[0].x = 0.0;
            sp.pages[0].width = 100.0;
            sp.pages[0].side = designcraft_doc::PageSide::Single;
            sp.pages[0].liquid = designcraft_doc::LiquidRule::Off;
            sp.pages[1].x = 200.0;
            sp.pages[1].width = 100.0;
            sp.pages[1].side = designcraft_doc::PageSide::Single;
            sp.pages[1].liquid = designcraft_doc::LiquidRule::Off;
            Ok(())
        })
        .unwrap();
        let in_gap =
            s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [130.0, 40.0, 170.0, 100.0]})).unwrap()["id"]
                .as_u64()
                .unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.parents[0].page_at_x(150.0), Some(1));
        let before_offset = d.item(designcraft_doc::ItemId(in_gap)).unwrap().bounds().center().x - d.parents[0].pages[1].x;

        s.execute("layout.parents.options", &json!({"parent": a_id, "width": 150.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!((d.parents[0].pages[0].x - 0.0).abs() < 1e-6);
        assert!((d.parents[0].pages[1].x - 150.0).abs() < 1e-6);
        let after_cx = d.item(designcraft_doc::ItemId(in_gap)).unwrap().bounds().center().x;
        let after_offset = after_cx - d.parents[0].pages[1].x;
        assert!((after_cx - 100.0).abs() < 1e-6, "gap item moves with page 1: {after_cx}");
        assert!((after_offset - before_offset).abs() < 1e-6, "gap item keeps offset to page 1: {after_offset} vs {before_offset}");
    }

    #[test]
    fn parent_options_bulk_resize_preserves_item_ownership_across_pages() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;
        s.execute("layout.parents.options", &json!({"parent": a_id, "pages": 3})).unwrap();
        s.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.parents[0]);
            for (pg, (x, w)) in sp.pages.iter_mut().zip([(0.0, 300.0), (300.0, 50.0), (350.0, 50.0)]) {
                pg.x = x;
                pg.width = w;
                pg.side = designcraft_doc::PageSide::Single;
                pg.liquid = designcraft_doc::LiquidRule::Off;
            }
            Ok(())
        })
        .unwrap();
        let on_p0 = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [265.0, 40.0, 285.0, 100.0]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let right_pb =
            s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [440.0, 40.0, 460.0, 100.0]})).unwrap()["id"]
                .as_u64()
                .unwrap();

        s.execute("layout.parents.options", &json!({"parent": a_id, "width": 150.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let xs: Vec<f64> = d.parents[0].pages.iter().map(|pg| pg.x).collect();
        assert_eq!(xs, vec![0.0, 150.0, 300.0]);
        let p0_cx = d.item(designcraft_doc::ItemId(on_p0)).unwrap().bounds().center().x;
        let pb_cx = d.item(designcraft_doc::ItemId(right_pb)).unwrap().bounds().center().x;
        assert!((p0_cx - 275.0).abs() < 1e-6, "page 0 item must stay at 275: {p0_cx}");
        assert!((pb_cx - 400.0).abs() < 1e-6, "right pasteboard item must keep offset to page 2: {pb_cx}");

        // Liquid rules on later pages must not capture items owned by earlier pages after earlier pages shrink.
        let mut s2 = crate::Session::new();
        s2.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let b_id = s2.doc().unwrap().doc.parents[0].id.0;
        s2.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.parents[0]);
            sp.pages[0].x = 0.0;
            sp.pages[0].width = 300.0;
            sp.pages[0].side = designcraft_doc::PageSide::Single;
            sp.pages[0].liquid = designcraft_doc::LiquidRule::Off;
            sp.pages[1].x = 300.0;
            sp.pages[1].width = 300.0;
            sp.pages[1].side = designcraft_doc::PageSide::Single;
            sp.pages[1].liquid = designcraft_doc::LiquidRule::ReCenter;
            Ok(())
        })
        .unwrap();
        let on_first =
            s2.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [240.0, 40.0, 260.0, 100.0]})).unwrap()["id"]
                .as_u64()
                .unwrap();
        let on_second = s2.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [440.0, 40.0, 460.0, 100.0]})).unwrap()
            ["id"]
            .as_u64()
            .unwrap();

        s2.execute("layout.parents.options", &json!({"parent": b_id, "width": 150.0})).unwrap();
        let d2 = &s2.doc().unwrap().doc;
        let first_cx = d2.item(designcraft_doc::ItemId(on_first)).unwrap().bounds().center().x;
        let second_cx = d2.item(designcraft_doc::ItemId(on_second)).unwrap().bounds().center().x;
        assert!((first_cx - 250.0).abs() < 1e-6, "page 0 item must not reflow under page 1 liquid rule: {first_cx}");
        assert!((second_cx - 225.0).abs() < 1e-6, "page 1 item should re-center at 225: {second_cx}");
    }

    #[test]
    fn parent_options_bulk_resize_gap_item_between_interior_pages_follows_the_next_page() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": true})).unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;
        s.execute("layout.parents.options", &json!({"parent": a_id, "pages": 3})).unwrap();
        // Three non-facing pages of 100 at 0, 200 and 400, with an item in the gap before page 1.
        s.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.parents[0]);
            for (pg, x) in sp.pages.iter_mut().zip([0.0, 200.0, 400.0]) {
                pg.x = x;
                pg.width = 100.0;
                pg.side = designcraft_doc::PageSide::Single;
                pg.liquid = designcraft_doc::LiquidRule::Off;
            }
            Ok(())
        })
        .unwrap();
        let in_gap =
            s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [140.0, 40.0, 160.0, 100.0]})).unwrap()["id"]
                .as_u64()
                .unwrap();
        let before = s.doc().unwrap().doc.item(designcraft_doc::ItemId(in_gap)).unwrap().bounds().center().x - 200.0;

        s.execute("layout.parentPageSize", &json!({"parent": a_id, "page": 0, "width": 150.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let after = d.item(designcraft_doc::ItemId(in_gap)).unwrap().bounds().center().x - d.parents[0].pages[1].x;
        assert!((after - before).abs() < 1e-6, "the gap item keeps its offset to the page after it: {after} vs {before}");
    }

    #[test]
    fn modifying_a_parent_keeps_document_setup_and_new_parent_defaults() {
        let mut s = crate::Session::new();
        let initial_margins = json!({"top": 20.0, "bottom": 30.0, "inside": 40.0, "outside": 50.0});
        s.execute(
            "file.new",
            &json!({"width": 500.0, "height": 700.0, "pages": 2, "facingPages": true, "margins": initial_margins, "columns": 2, "gutter": 18.0, "bleed": 9.0}),
        )
        .unwrap();
        let a_id = s.doc().unwrap().doc.parents[0].id.0;

        // Modify A-Parent's margins, columns, and page size.
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 90.0, "columns": 4, "gutter": 6.0})).unwrap();
        s.execute("layout.parents.options", &json!({"parent": a_id, "width": 300.0, "height": 400.0})).unwrap();

        // Page 0 follows A-Parent's margins and columns, while Document Setup keeps the document's defaults.
        assert_eq!(s.doc().unwrap().doc.page(0).unwrap().margins, designcraft_doc::Margins::uniform(90.0));
        let setup = s.execute("layout.documentSetup", &json!({})).unwrap();
        assert_eq!(setup["margins"], initial_margins, "A-Parent edits must not change Document Setup margins");
        assert_eq!((&setup["width"], &setup["height"], &setup["bleed"]), (&json!(500.0), &json!(700.0), &json!([9.0, 9.0, 9.0, 9.0])));

        // A new parent based on [None] gets the document's defaults, not A-Parent's edits.
        let b_id = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let b_sp = &d.parents[d.parent_index(b_id).unwrap()];
        for pg in &b_sp.pages {
            assert_eq!((pg.width, pg.height), (500.0, 700.0));
            assert_eq!(pg.margins, designcraft_doc::Margins { top: 20.0, bottom: 30.0, inside: 40.0, outside: 50.0 });
            assert_eq!((pg.columns.count, pg.columns.gutter), (2, 18.0));
        }

        // A new parent explicitly based on A-Parent inherits A-Parent's margins and columns.
        let c_id =
            designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "C", "basedOn": "A"})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let c_sp = &d.parents[d.parent_index(c_id).unwrap()];
        for pg in &c_sp.pages {
            assert_eq!(pg.margins, designcraft_doc::Margins::uniform(90.0));
            assert_eq!((pg.columns.count, pg.columns.gutter), (4, 6.0));
        }

        // Editing Document Setup margins updates document defaults for subsequent new parents and undoes cleanly.
        s.execute("layout.documentSetup", &json!({"margins": 15.0})).unwrap();
        assert_eq!(
            s.execute("layout.documentSetup", &json!({})).unwrap()["margins"],
            json!({"top": 15.0, "bottom": 15.0, "inside": 15.0, "outside": 15.0})
        );
        let d_id = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "D"})).unwrap()["id"].as_u64().unwrap());
        assert_eq!(
            s.doc().unwrap().doc.parents[s.doc().unwrap().doc.parent_index(d_id).unwrap()].pages[0].margins,
            designcraft_doc::Margins::uniform(15.0)
        );
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.execute("layout.documentSetup", &json!({})).unwrap()["margins"], initial_margins);

        // Legacy saved documents without DocSettings.margins/columns lock in their defaults on load.
        let mut legacy = s.doc().unwrap().doc.as_ref().clone();
        legacy.settings.margins = None;
        legacy.settings.columns = None;
        let saved = designcraft_format::save(&legacy).unwrap();
        let loaded = designcraft_format::load(&saved).unwrap();
        assert_eq!(loaded.settings.margins, Some(designcraft_doc::Margins::uniform(90.0)));
        assert_eq!(loaded.settings.columns.as_ref().map(|c| c.count), Some(4));
    }

    #[test]
    fn adjust_layout_keeps_default_margins_usable_and_legacy_left_columns_mirror_correctly() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"width": 500.0, "height": 700.0, "pages": 1, "facingPages": true, "margins": 100.0})).unwrap();
        // Shrink A-Parent's margins so existing pages fit a small resize while document defaults are 100 pt.
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 10.0})).unwrap();

        // Resizing to 150 x 150 without autoAdjustMargins must still keep document default margins usable.
        s.execute("layout.adjust", &json!({"width": 150.0, "height": 150.0})).unwrap();
        let dm = s.doc().unwrap().doc.default_margins();
        assert!(dm.inside + dm.outside < 150.0, "horizontal default margins must fit new document width: {dm:?}");
        assert!(dm.top + dm.bottom < 150.0, "vertical default margins must fit new document height: {dm:?}");

        let b_id = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let b_sp = &d.parents[d.parent_index(b_id).unwrap()];
        for pg in &b_sp.pages {
            assert!(pg.margin_rect().width() > 0.0, "new parent margin box must have positive width");
            assert!(pg.margin_rect().height() > 0.0, "new parent margin box must have positive height");
        }
        // Narrow custom parents (such as book spines) remain allowed and do not block height-only adjust.
        assert!(s.execute("layout.parents.new", &json!({"prefix": "S", "pages": 1, "width": 24.0, "height": 150.0})).is_ok());
        assert!(s.execute("layout.adjust", &json!({"height": 200.0})).is_ok());

        // Document Setup resizing below stored document defaults also reconciles them to fit.
        let mut s_setup = crate::Session::new();
        s_setup.execute("file.new", &json!({"width": 500.0, "height": 700.0, "pages": 1, "margins": 100.0})).unwrap();
        s_setup.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 10.0})).unwrap();
        s_setup.execute("layout.documentSetup", &json!({"width": 150.0, "height": 150.0})).unwrap();
        let setup_dm = s_setup.doc().unwrap().doc.default_margins();
        assert!(setup_dm.inside + setup_dm.outside < 150.0 && setup_dm.top + setup_dm.bottom < 150.0);

        // Legacy left-first-page dragged columns normalize so a new facing parent keeps Left orientation
        // on its Left page and mirrors onto its Right page.
        let mut s2 = crate::Session::new();
        s2.execute(
            "file.new",
            &json!({"width": 500.0, "height": 700.0, "pages": 1, "startPage": 2, "facingPages": true, "margins": 36.0, "columns": 2, "gutter": 12.0}),
        )
        .unwrap();
        let mw = s2.doc().unwrap().doc.page(0).unwrap().margin_rect().width();
        let left_positions = vec![0.0, 120.0, 132.0, mw];
        s2.edit(|d, _| {
            std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0].columns.positions = Some(left_positions.clone());
            d.settings.columns = None;
            d.init_default_margins();
            Ok(())
        })
        .unwrap();
        let p_id = designcraft_doc::SpreadId(s2.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let d2 = &s2.doc().unwrap().doc;
        let p_sp = &d2.parents[d2.parent_index(p_id).unwrap()];
        let left_pg = p_sp.pages.iter().find(|p| p.side == designcraft_doc::PageSide::Left).unwrap();
        let right_pg = p_sp.pages.iter().find(|p| p.side == designcraft_doc::PageSide::Right).unwrap();
        assert_eq!(left_pg.columns.positions.as_deref(), Some(left_positions.as_slice()));
        assert_eq!(
            right_pg.columns.positions,
            designcraft_doc::Columns { count: 2, gutter: 12.0, positions: Some(left_positions) }.mirrored(mw).positions
        );
    }

    #[test]
    fn default_dragged_columns_scale_on_document_setup_and_adjust_layout() {
        let mut s = crate::Session::new();
        s.execute(
            "file.new",
            &json!({"width": 500.0, "height": 700.0, "pages": 1, "facingPages": true, "margins": 50.0, "columns": 2, "gutter": 12.0}),
        )
        .unwrap();
        // Margin width is 400 pt; give document defaults asymmetric dragged positions.
        let initial_positions = vec![0.0, 100.0, 112.0, 400.0];
        s.edit(|d, _| {
            if let Some(c) = d.settings.columns.as_mut() {
                c.positions = Some(initial_positions.clone());
            }
            Ok(())
        })
        .unwrap();

        // Doubling the margin box width via layout.documentSetup scales default positions proportionally.
        s.execute("layout.documentSetup", &json!({"width": 900.0})).unwrap();
        let expected_after_setup = vec![0.0, 200.0, 224.0, 800.0];
        let b_id = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let b_right = d.parents[d.parent_index(b_id).unwrap()].pages.iter().find(|p| p.side == designcraft_doc::PageSide::Right).unwrap();
        assert_eq!(b_right.columns.positions.as_deref(), Some(expected_after_setup.as_slice()));

        // Resizing again via layout.adjust scales default positions to the new margin box width (600 pt).
        s.execute("layout.adjust", &json!({"width": 700.0, "margins": 50.0})).unwrap();
        let expected_after_adjust = vec![0.0, 150.0, 168.0, 600.0];
        let c_id = designcraft_doc::SpreadId(s.execute("layout.parents.new", &json!({"prefix": "C"})).unwrap()["id"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        let c_right = d.parents[d.parent_index(c_id).unwrap()].pages.iter().find(|p| p.side == designcraft_doc::PageSide::Right).unwrap();
        assert_eq!(c_right.columns.positions.as_deref(), Some(expected_after_adjust.as_slice()));

        // Explicit margins via layout.documentSetup scale dragged column positions on existing pages too.
        let mut s_m = crate::Session::new();
        s_m.execute(
            "file.new",
            &json!({"width": 500.0, "height": 700.0, "pages": 1, "facingPages": false, "margins": 50.0, "columns": 2, "gutter": 12.0}),
        )
        .unwrap();
        s_m.edit(|d, _| {
            if let Some(c) = d.settings.columns.as_mut() {
                c.positions = Some(initial_positions.clone());
            }
            for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                for pg in &mut std::sync::Arc::make_mut(sp).pages {
                    pg.columns.positions = Some(initial_positions.clone());
                }
            }
            Ok(())
        })
        .unwrap();
        // Margin width changes from 400 pt to 200 pt (margins 50 -> 150).
        s_m.execute("layout.documentSetup", &json!({"margins": 150.0})).unwrap();
        let expected_half = vec![0.0, 50.0, 56.0, 200.0];
        let dm = &s_m.doc().unwrap().doc;
        assert_eq!(dm.page(0).unwrap().columns.positions.as_deref(), Some(expected_half.as_slice()));
        assert_eq!(dm.parents[0].pages[0].columns.positions.as_deref(), Some(expected_half.as_slice()));
        assert_eq!(dm.default_columns().positions.as_deref(), Some(expected_half.as_slice()));
    }

    #[test]
    fn document_setup_appended_pages_reconcile_margins_against_final_width() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"width": 500.0, "height": 700.0, "pages": 1, "facingPages": false, "margins": 100.0})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 10.0})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [0], "parent": null})).unwrap();

        // Increase page count and shrink width in one command: appended page must get usable margins.
        s.execute("layout.documentSetup", &json!({"pages": 2, "width": 150.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let appended = d.page(1).unwrap();
        assert!(appended.margin_rect().width() > 0.0, "appended page must have positive margin box width: {:?}", appended.margins);
        assert_eq!(appended.margins, d.default_margins());
    }

    #[test]
    fn legacy_different_width_page_preserves_default_column_guides_on_parent_and_resize() {
        let mut s = crate::Session::new();
        s.execute(
            "file.new",
            &json!({"width": 612.0, "height": 792.0, "pages": 1, "facingPages": false, "margins": 50.0, "columns": 2, "gutter": 12.0}),
        )
        .unwrap();
        s.edit(|d, _| {
            let pg0 = &mut std::sync::Arc::make_mut(&mut d.spreads[0]).pages[0];
            pg0.width = 500.0;
            pg0.columns.positions = Some(vec![0.0, 100.0, 112.0, 400.0]);
            d.settings.margins = None;
            d.settings.columns = None;
            d.mark_differing_margins_local();
            d.init_default_margins();
            Ok(())
        })
        .unwrap();

        let created = s.execute("layout.parents.new", &json!({"prefix": "B", "name": "Unbased"})).unwrap();
        let pid = created["id"].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        let b_parent = d.parents.iter().find(|p| p.id.0 == pid).unwrap();
        let expected_parent = [0.0, 128.0, 143.36, 512.0];
        let parent_pos = b_parent.pages[0].columns.positions.as_deref().expect("new parent keeps normalized custom column positions");
        for (got, want) in parent_pos.iter().zip(expected_parent) {
            assert!((got - want).abs() < 1e-6, "got {parent_pos:?}, want {expected_parent:?}");
        }

        s.execute("layout.documentSetup", &json!({"width": 900.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let expected_resized = [0.0, 200.0, 224.0, 800.0];
        let def_pos = d.default_columns().positions.expect("default positions kept after resize");
        let pg0_pos = d.page(0).unwrap().columns.positions.clone().expect("page 0 positions kept after resize");
        for (label, got_pos) in [("default", def_pos), ("page 0", pg0_pos)] {
            for (got, want) in got_pos.iter().zip(expected_resized) {
                assert!((got - want).abs() < 1e-6, "{label}: got {got_pos:?}, want {expected_resized:?}");
            }
        }
    }

    #[test]
    fn new_unbased_narrow_custom_parent_fits_default_margins() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"width": 612.0, "height": 792.0, "pages": 1, "facingPages": false, "margins": 36.0})).unwrap();
        let created = s.execute("layout.parents.new", &json!({"prefix": "B", "name": "Spine", "width": 50.0, "height": 792.0})).unwrap();
        let pid = created["id"].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        let b_parent = d.parents.iter().find(|p| p.id.0 == pid).unwrap();
        let pg = &b_parent.pages[0];
        assert!(pg.margins.fits(50.0, 792.0), "narrow parent margins must fit: {:?}", pg.margins);
        assert!(pg.margin_rect().width() > 0.0);
        assert_eq!((pg.margins.top, pg.margins.bottom), (36.0, 36.0));
    }

    #[test]
    fn document_setup_refuses_explicit_margins_exceeding_page_size() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"width": 612.0, "height": 792.0, "pages": 1, "facingPages": false, "margins": 36.0})).unwrap();
        assert!(
            s.execute("layout.documentSetup", &json!({"margins": {"top": 36.0, "bottom": 36.0, "inside": 400.0, "outside": 400.0}})).is_err(),
            "oversized explicit margins must be rejected"
        );
        assert!(
            s.execute("layout.documentSetup", &json!({"width": 100.0, "margins": 60.0})).is_err(),
            "margins exceeding new width must be rejected"
        );
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.default_margins(), designcraft_doc::Margins::uniform(36.0));
    }
}
