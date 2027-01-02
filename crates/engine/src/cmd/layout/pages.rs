use super::adjust::{AdjustOptions, LayoutSnapshot, adjust_layout, adjusts_layout, with_report};
use super::margins::set_page_width;
use super::{Result, Value, bad, json, str_param};

#[allow(dead_code)]
fn _r(_: Result<()>) {}

/// Layout › Page Size (the Page tool): resize pages one by one. Left pages grow to the left
/// (the spine stays put); objects move with their page.
pub(super) fn page_size(s: &mut crate::Session, p: &Value) -> Result<Value> {
    const ID: &str = "layout.pageSize";
    let pages: Vec<usize> =
        p.get("pages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(|n| n as usize).collect()).unwrap_or_default();
    let n = s.doc()?.doc.page_count();
    if pages.is_empty() || pages.iter().any(|x| *x == 0 || *x > n) {
        return Err(bad(ID, "give `pages` (1-based)"));
    }
    let (mut w, mut h) = (p.get("width").and_then(Value::as_f64), p.get("height").and_then(Value::as_f64));
    if let Some(name) = str_param(p, "preset") {
        let pr = designcraft_doc::build::PRESETS
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| bad(ID, format!("no preset `{name}`")))?;
        w = Some(pr.width);
        h = Some(pr.height);
    }
    let anchor = match p.get("anchor") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().filter(|a| *a <= 8).ok_or_else(|| bad(ID, "`anchor`: 0–8"))? as usize,
    };
    let adjusts = adjusts_layout(ID, p)?;
    s.edit(|d, _| {
        let before = adjusts.then(|| LayoutSnapshot::take(d));
        let owners = d.page_owners();
        resize_pages_from(d, &owners, &pages, (w, h), anchor, before.as_ref());
        let adjusted = before.map(|b| adjust_layout(ID, d, &b, &AdjustOptions::default())).transpose()?;
        Ok(with_report(json!({"pages": pages.len()}), adjusted))
    })
}

pub(super) fn page_options(s: &mut crate::Session, p: &Value) -> Result<Value> {
    let pages: Vec<usize> =
        p.get("pages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(|n| n as usize).collect()).unwrap_or_default();
    let n = s.doc()?.doc.page_count();
    if pages.is_empty() || pages.iter().any(|x| *x == 0 || *x > n) {
        return Err(bad("layout.pageOptions", "give `pages` (1-based)"));
    }
    let overlay = p.get("showParentOverlay").and_then(Value::as_bool);
    s.edit(|d, _| {
        for page in &pages {
            let Some((si, pi)) = d.page_loc(page - 1) else { continue };
            let pg = &mut std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi];
            if let Some(v) = overlay {
                pg.show_parent_overlay = v;
            }
        }
        Ok(json!({"pages": pages.len()}))
    })
}

/// Give `pages` (1-based) their own size. Objects stay on their page; pages with a liquid rule
/// re-flow their objects by it.
pub(crate) fn resize_pages(d: &mut designcraft_doc::Document, pages: &[usize], w: Option<f64>, h: Option<f64>) {
    let owners = d.page_owners();
    resize_pages_owned(d, &owners, pages, w, h);
}

/// [`resize_pages`] as a step of a command, with the objects' pages before it.
pub(crate) fn resize_pages_owned(
    d: &mut designcraft_doc::Document,
    owners: &designcraft_doc::PageOwners,
    pages: &[usize],
    w: Option<f64>,
    h: Option<f64>,
) {
    resize_pages_from(d, owners, pages, (w, h), 0, None);
}

/// [`resize_pages`] keeping reference point `anchor` (0–8, row-major from the top-left) in place:
/// the page grows away from it, so objects keep their place relative to it. The pages `before`
/// adjusts are only resized: [`adjust_layout`] then moves their objects.
fn resize_pages_from(
    d: &mut designcraft_doc::Document,
    owners: &designcraft_doc::PageOwners,
    pages: &[usize],
    (w, h): NewSize,
    anchor: usize,
    before: Option<&LayoutSnapshot>,
) {
    let size = (w.map(|v| v.max(1.0)), h.map(|v| v.max(1.0)));
    let locs: Vec<(usize, usize)> = pages.iter().filter_map(|page| page.checked_sub(1).and_then(|i| d.page_loc(i))).collect();
    let mut by_spread: std::collections::HashMap<usize, ItemPages> = std::collections::HashMap::new();
    for &(si, pi) in &locs {
        let sr = designcraft_doc::SpreadRef::Doc(si);
        let item_pages = by_spread.entry(si).or_insert_with(|| {
            let to = |k: usize, _: &designcraft_doc::Page| if locs.contains(&(si, k)) { size } else { (None, None) };
            ItemPages::new(d, sr, owners, anchor, &to, before)
        });
        resize_spread_page_of(d, sr, pi, size, anchor, item_pages, before);
    }
}

/// A width and height to give a page; none keeps the page's.
type NewSize = (Option<f64>, Option<f64>);

/// The pages the top-level objects of a spread go by while pages of it change size, decided before
/// any does and listed in the objects' order. None for the pasteboard objects an adjustment leaves
/// where they are.
#[derive(Default)]
pub(super) struct ItemPages {
    /// The page each object is on: its page rule and its anchor place the object.
    on: Vec<Option<usize>>,
    /// The page whose left edge carries the object sideways. It is the page the object is on, but in
    /// a gap between pages the next page to its right, so that a page that grows doesn't cover
    /// the object, unless its own page's rule or anchor places it.
    carried_by: Vec<Option<usize>>,
}

impl ItemPages {
    /// `to` is the size each page of spread `sr` gets.
    pub(super) fn new(
        d: &designcraft_doc::Document,
        sr: designcraft_doc::SpreadRef,
        owners: &designcraft_doc::PageOwners,
        anchor: usize,
        to: &dyn Fn(usize, &designcraft_doc::Page) -> NewSize,
        before: Option<&LayoutSnapshot>,
    ) -> ItemPages {
        let Some(sp) = d.spread(sr) else { return ItemPages::default() };
        let places = |(k, pg): (usize, &designcraft_doc::Page)| {
            let (w, h) = to(k, pg);
            let wider = w.is_some_and(|w| w != pg.width);
            let resized = wider || h.is_some_and(|h| h != pg.height);
            (wider && !anchor.is_multiple_of(3)) || (resized && crate::cmd::liquid::effective_rule(d, sr, k) != designcraft_doc::LiquidRule::Off)
        };
        let places: Vec<bool> = sp.pages.iter().enumerate().map(places).collect();
        let pages = |it: &designcraft_doc::Item| {
            if before.is_some_and(|b| b.leaves_on_pasteboard(it.id)) {
                return (None, None);
            }
            let (on, x) = (owners.page_on(sp, it), it.bounds().center().x);
            // An object recorded on another page than the one it lies over goes with that page.
            let own = on != sp.page_at_x(x) || on.and_then(|k| places.get(k)) == Some(&true);
            (on, if own { on } else { sp.owning_page_at_x(x) })
        };
        let (on, carried_by) = sp.items.iter().map(|it| pages(it)).unzip();
        ItemPages { on, carried_by }
    }
}

pub(super) fn resize_spread_page(
    d: &mut designcraft_doc::Document,
    sr: designcraft_doc::SpreadRef,
    pi: usize,
    size: NewSize,
    anchor: usize,
    owners: &designcraft_doc::PageOwners,
    before: Option<&LayoutSnapshot>,
) {
    let to = |k: usize, _: &designcraft_doc::Page| if k == pi { size } else { (None, None) };
    let item_pages = ItemPages::new(d, sr, owners, anchor, &to, before);
    resize_spread_page_of(d, sr, pi, size, anchor, &item_pages, before);
}

/// Give every page of a spread the size `w` × `h`, laid out from x = 0. Objects and guides keep
/// their distance from their page's left edge, except those `before` adjusts or a page rule moves.
pub(super) fn resize_spread_pages(
    d: &mut designcraft_doc::Document,
    sr: designcraft_doc::SpreadRef,
    w: Option<f64>,
    h: Option<f64>,
    owners: &designcraft_doc::PageOwners,
    before: Option<&LayoutSnapshot>,
) {
    let item_pages = ItemPages::new(d, sr, owners, 0, &|_, _| (w, h), before);
    let Some(sp) = d.spread_mut(sr) else { return };
    let old: Vec<(designcraft_doc::PageId, designcraft_geom::Rect)> = sp.pages.iter().map(|pg| (pg.id, pg.bounds())).collect();
    for pg in &mut sp.pages {
        if let Some(w) = w {
            set_page_width(pg, w);
        }
        if let Some(h) = h {
            pg.height = h;
        }
    }
    sp.relayout();
    let shifts: Vec<designcraft_geom::Vec2> =
        sp.pages.iter().zip(&old).map(|(pg, (_, old))| designcraft_geom::Vec2::new(pg.x - old.x0, 0.0)).collect();
    for (it, owner) in sp.items.iter_mut().zip(&item_pages.carried_by) {
        if let Some(by) = owner.and_then(|k| shifts.get(k)).filter(|by| by.x != 0.0) {
            let it = std::sync::Arc::make_mut(it);
            it.xf = designcraft_geom::Affine::translate(*by) * it.xf;
        }
    }
    for (pi, ((id, old), by)) in old.into_iter().zip(shifts).enumerate() {
        if !before.is_some_and(|b| b.adjusts(id)) {
            crate::cmd::liquid::apply_with_owners(d, sr, pi, old + by, &item_pages.on);
        }
    }
}

/// [`resize_spread_page`] as one of several of the spread, which share `item_pages`.
pub(super) fn resize_spread_page_of(
    d: &mut designcraft_doc::Document,
    sr: designcraft_doc::SpreadRef,
    pi: usize,
    (w, h): NewSize,
    anchor: usize,
    item_pages: &ItemPages,
    before: Option<&LayoutSnapshot>,
) {
    let page = d.spread(sr).and_then(|sp| sp.pages.get(pi)).map(|pg| pg.id);
    let adjusted = before.zip(page).is_some_and(|(b, id)| b.adjusts(id));
    // An adjustment places the objects by the page's lines, whichever point stays put.
    let anchor = if adjusted { 0 } else { anchor };
    let (fx, fy) = ((anchor % 3) as f64 / 2.0, (anchor / 3).min(2) as f64 / 2.0);
    let Some(sp) = d.spread_mut(sr) else { return };
    let origin = sp.bounds().x0;
    let old: Vec<f64> = sp.pages.iter().map(|x| x.x).collect();
    let Some(old_bounds) = sp.pages.get(pi).map(designcraft_doc::Page::bounds) else { return };
    let Some(pg) = sp.pages.get_mut(pi) else { return };
    let dw = w.map_or(0.0, |w| w - pg.width);
    let dh = h.map_or(0.0, |h| h - pg.height);
    if let Some(w) = w {
        set_page_width(pg, w);
    }
    if let Some(h) = h {
        pg.height = h;
    }
    let left = pg.side == designcraft_doc::PageSide::Left;
    sp.relayout();
    // Relayout resets the origin; retain prior edits and grow left pages away from the spine.
    let offset = origin - if left { dw } else { 0.0 };
    for q in &mut sp.pages {
        q.move_to(q.x + offset);
        // `move_to` leaves spread guides to `relayout`, which has already placed them; they take
        // the same offset as every page.
        for g in q.guides.iter_mut().filter(|g| g.spread && g.orientation == designcraft_doc::Orientation::Vertical) {
            g.position += offset;
        }
    }
    let new: Vec<f64> = sp.pages.iter().map(|x| x.x).collect();
    for (it, &by) in sp.items.iter_mut().zip(&item_pages.carried_by) {
        if let Some(dx) = by.and_then(|k| Some(*new.get(k)? - *old.get(k)?))
            && dx != 0.0
        {
            let it = std::sync::Arc::make_mut(it);
            it.xf = designcraft_geom::Affine::translate((dx, 0.0)) * it.xf;
        }
    }
    // Growing away from the anchor: the page's objects and guides keep their place
    // relative to it.
    let shift = designcraft_geom::Vec2::new(fx * dw, fy * dh);
    if shift != designcraft_geom::Vec2::ZERO {
        for (it, &on) in sp.items.iter_mut().zip(&item_pages.on) {
            if on == Some(pi) {
                let it = std::sync::Arc::make_mut(it);
                it.xf = designcraft_geom::Affine::translate(shift) * it.xf;
            }
        }
        if let Some(pg) = sp.pages.get_mut(pi) {
            for g in &mut pg.guides {
                g.position += if g.orientation == designcraft_doc::Orientation::Vertical { shift.x } else { shift.y };
            }
        }
    }
    if adjusted {
        return;
    }
    // Liquid rules: objects were carried along with the page's left edge (and the anchor).
    let moved = old_bounds + designcraft_geom::Vec2::new(new.get(pi).copied().unwrap_or(0.0) - old.get(pi).copied().unwrap_or(0.0), 0.0) + shift;
    crate::cmd::liquid::apply_with_owners(d, sr, pi, moved, &item_pages.on);
}

/// File › Document Setup values.
pub(super) fn document_setup(d: &designcraft_doc::Document) -> Value {
    let st = &d.settings;
    let start = d.sections.iter().find(|x| x.start == 0).and_then(|x| x.start_number).unwrap_or(1);
    json!({"width": st.page_width, "height": st.page_height, "pages": d.page_count(), "startPage": start, "facingPages": st.facing_pages,
        "binding": if st.right_to_left_binding { "rightToLeft" } else { "leftToRight" }, "intent": st.intent, "bleed": st.bleed, "slug": st.slug,
        "margins": d.page(0).map(|p| p.margins), "primaryTextFrame": st.primary_text_frame})
}

#[cfg(test)]
mod setup_tests {
    use serde_json::json;

    #[test]
    fn chapter_numbering_sets_style_and_start() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("layout.chapterNumbering", &json!({})).unwrap();
        assert_eq!(r, json!({"chapterNumber": 1, "label": "1", "style": "arabic", "source": "automatic", "book": null}));
        let r = s.execute("layout.chapterNumbering", &json!({"start": 4, "style": "upperRoman"})).unwrap();
        assert_eq!((&r["label"], &r["source"]), (&json!("IV"), &json!("userDefined")), "a start number means Start Chapter Numbering at");
        s.execute("variables.define", &json!({"name": "Chapter", "type": "chapterNumber"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let chapter = d.variable("Chapter").unwrap();
        assert_eq!(d.variable_value(chapter, Some(0)).as_deref(), Some("IV"), "the Chapter Number variable uses the style");
        for bad in [json!({"style": "symbols"}), json!({"start": 0}), json!({"start": 100_000}), json!({"source": "nextBook"})] {
            assert!(s.execute("layout.chapterNumbering", &bad).is_err(), "{bad}");
        }
        s.execute("layout.chapterNumbering", &json!({"source": "sameAsPrevious"})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.execute("layout.chapterNumbering", &json!({})).unwrap()["source"], "userDefined", "undoable");
    }

    #[test]
    fn document_setup_sets_every_pages_margins_in_one_step() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 3, "margins": 36})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text"})).unwrap();
        let r = s.execute("layout.documentSetup", &json!({})).unwrap();
        assert_eq!(r["margins"], json!({"top": 36.0, "bottom": 36.0, "inside": 36.0, "outside": 36.0}));
        let m = json!({"top": 72, "bottom": 54, "inside": 72, "outside": 72});
        let r = s.execute("layout.documentSetup", &json!({"margins": m, "bleed": 9, "adjustLayout": true})).unwrap();
        assert_eq!(r["margins"]["bottom"], 54.0);
        let d = &s.doc().unwrap().doc;
        assert!(
            d.spreads.iter().chain(&d.parents).flat_map(|sp| &sp.pages).all(|pg| pg.margins.top == 72.0 && pg.margins.bottom == 54.0),
            "every page and parent page"
        );
        let b = d.item(designcraft_doc::ItemId(f["id"].as_u64().unwrap())).unwrap().bounds();
        assert!((b.y0 - 72.0).abs() < 1e-6, "Adjust Layout: the frame follows the margins ({b:?})");
        // One step: undo brings back the margins and the bleed.
        s.execute("edit.undo", &json!({})).unwrap();
        let r = s.execute("layout.documentSetup", &json!({})).unwrap();
        assert_eq!((r["margins"]["top"].clone(), r["bleed"][0].clone()), (json!(36.0), json!(0.0)));
        for bad in [
            json!({"width": 0}),
            json!({"height": -5}),
            json!({"width": 1e9}),
            json!({"width": "wide"}),
            json!({"margins": -1}),
            json!({"margins": {"top": 1}}),
        ] {
            assert!(s.execute("layout.documentSetup", &bad).is_err(), "{bad}");
        }
        assert_eq!(s.execute("layout.documentSetup", &json!({})).unwrap()["width"], 612.0, "refused values change nothing");
    }

    #[test]
    fn document_setup_pages_start_bleed_slug() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        let r = s.execute("layout.documentSetup", &json!({})).unwrap();
        assert_eq!(r["pages"], 2);
        assert_eq!(r["startPage"], 1);
        let r = s.execute("layout.documentSetup", &json!({"pages": 5, "startPage": 2, "bleed": 9, "slug": [0, 18, 0, 0], "intent": "web"})).unwrap();
        assert_eq!(r["pages"], 5);
        assert_eq!(r["startPage"], 2);
        assert_eq!(r["bleed"], json!([9.0, 9.0, 9.0, 9.0]));
        assert_eq!(r["slug"], json!([0.0, 18.0, 0.0, 0.0]));
        assert_eq!(r["intent"], "web");
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page_name(0), "2");
        assert_eq!(d.page(0).unwrap().side, designcraft_doc::PageSide::Left);
        assert_eq!(d.spreads[0].pages.len(), 2, "pages 2–3 form the first spread");
        let r = s.execute("layout.documentSetup", &json!({"pages": 3})).unwrap();
        assert_eq!(r["pages"], 3);
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn right_to_left_binding_reverses_spreads() {
        use designcraft_doc::PageSide::{Left, Right};
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        // A frame on page 2 stays on page 2.
        let w = s.doc().unwrap().doc.settings.page_width;
        let f = s.execute("frame.create", &json!({"rect": [w + 72.0, 72, w + 200.0, 200], "content": "text", "text": "two"})).unwrap();
        let r = s.execute("layout.documentSetup", &json!({"binding": "rightToLeft"})).unwrap();
        assert_eq!(r["binding"], "rightToLeft");
        let d = &s.doc().unwrap().doc;
        let shape: Vec<Vec<(designcraft_doc::PageSide, f64)>> = d.spreads.iter().map(|sp| sp.pages.iter().map(|p| (p.side, p.x)).collect()).collect();
        // Page 1 alone on the left; pages 2–3 with 2 on the right; page 4 alone on the right.
        assert_eq!(shape, vec![vec![(Left, 0.0)], vec![(Right, w), (Left, 0.0)], vec![(Right, 0.0)]]);
        let (si, _) = d.page_loc(1).unwrap();
        assert_eq!(si, 1);
        let it = d.item(designcraft_doc::ItemId(f["id"].as_u64().unwrap())).unwrap();
        assert_eq!(d.spreads[si].page_at_x(it.bounds().center().x), Some(0), "the frame is still on page 2");
        assert!(it.bounds().x0 >= w, "page 2 is the right page now");
        d.check().unwrap();
        // And back.
        s.execute("layout.documentSetup", &json!({"binding": "leftToRight"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.spreads[1].pages.iter().map(|p| (p.side, p.x)).collect::<Vec<_>>(), vec![(Left, 0.0), (Right, w)]);
    }

    /// #4940: a spread that doesn't shuffle turns with the binding too, and each page takes its
    /// objects, guides and columns with it, whatever else Document Setup changes.
    #[test]
    fn a_new_binding_turns_the_spreads_that_do_not_shuffle() {
        use designcraft_doc::PageSide::{Left, Right};
        // What page `abs` has: its side, its place in the spread, its frame, where that and its guide
        // are on it, and whether the column beside the spine is the wider one.
        let on_page = |s: &crate::Session, abs: usize| {
            let d = &s.doc().unwrap().doc;
            let (si, pi) = d.page_loc(abs).unwrap();
            let (sp, p) = (&d.spreads[si], &d.spreads[si].pages[pi]);
            let frame = sp.items.iter().find(|it| sp.page_at_x(it.bounds().center().x) == Some(pi)).unwrap();
            let guide = sp.pages.iter().flat_map(|p| &p.guides).map(|g| g.position).find(|x| (p.x..p.x + p.width).contains(x)).unwrap();
            let columns = p.column_rects();
            let (inner, outer) = if p.side == Right { (columns[0], columns[1]) } else { (columns[1], columns[0]) };
            (p.side, p.x, (frame.id, frame.bounds().x0 - p.x, guide - p.x), inner.width() > outer.width())
        };
        for (pages, kept, extra) in
            [(5, 1, json!({})), (5, 1, json!({"pages": 7})), (5, 1, json!({"margins": 36, "adjustLayout": false})), (4, 0, json!({}))]
        {
            let mut s = crate::Session::new();
            s.execute("file.new", &json!({"pages": pages, "facingPages": true, "width": 400, "height": 600, "columns": 2})).unwrap();
            s.execute("layout.spreadShuffle", &json!({"spread": kept, "allow": false})).unwrap();
            s.execute("view.lockColumnGuides", &json!({"on": false})).unwrap();
            let count = s.doc().unwrap().doc.spreads[kept].pages.len();
            for page in 0..count {
                let x = s.doc().unwrap().doc.spreads[kept].pages[page].x;
                s.execute("frame.create", &json!({"spread": kept, "rect": [x + 50.0, 100, x + 150.0, 200]})).unwrap();
                // Each page's guide has a place of its own, to be told from the other's.
                let guide = x + 70.0 + 10.0 * page as f64;
                s.execute("guide.add", &json!({"spread": kept, "page": page, "orientation": "vertical", "position": guide})).unwrap();
                // The gutter moves outwards.
                let left = s.doc().unwrap().doc.spreads[kept].pages[page].side == Left;
                s.execute(
                    "layout.moveColumnGuide",
                    &json!({"spread": kept, "page": page, "gutter": 0, "position": x + if left { 120.0 } else { 260.0 }}),
                )
                .unwrap();
            }
            let first = s.doc().unwrap().doc.first_page_of_spread(kept);
            let before: Vec<_> = (first..first + count).map(|abs| on_page(&s, abs)).collect();
            let mut params = extra.clone();
            params["binding"] = json!("rightToLeft");
            s.execute("layout.documentSetup", &params).unwrap();
            let turned: Vec<_> = (first..first + count).map(|abs| on_page(&s, abs)).collect();
            for (b, t) in before.iter().zip(&turned) {
                assert_ne!(b.0, t.0, "{extra}: the page changes sides");
                assert_eq!(b.2, t.2, "{extra}: its own frame and guide stay on it");
                assert!(b.3 && t.3, "{extra}: its wide column stays beside the spine");
            }
            assert!(turned.iter().all(|t| (t.1 > 0.0) == (count == 2 && t.0 == Right)), "{extra}: the right page of a pair is on the right");
            assert_eq!(turned[0].0, if count == 2 { Right } else { Left }, "{extra}");
            assert!(!s.doc().unwrap().doc.spreads[kept].allow_shuffle, "{extra}: it still doesn't shuffle");
            s.doc().unwrap().doc.check().unwrap();

            s.execute("layout.documentSetup", &json!({"binding": "leftToRight"})).unwrap();
            let back: Vec<_> = (first..first + count).map(|abs| on_page(&s, abs)).collect();
            assert_eq!(back, before, "{extra}: back as it was");
        }
    }

    /// Bound right to left, a parent spread lists its right page first; each document page still
    /// shows the parent page on its own side, at its own position, also after an IDML round trip.
    #[test]
    fn right_to_left_binding_shows_the_parent_page_of_the_same_side() {
        use designcraft_doc::PageSide::{Left, Right};
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("layout.documentSetup", &json!({"binding": "rightToLeft"})).unwrap();
        let w = s.doc().unwrap().doc.settings.page_width;
        let parent = json!({"kind": "parent", "index": 0});
        for (rect, text) in [(json!([72, 36, 200, 60]), "left head"), (json!([w + 72.0, 36, w + 200.0, 60]), "right head")] {
            s.execute("frame.create", &json!({"spread": parent, "rect": rect, "content": "text", "text": text})).unwrap();
        }
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.parents[0].pages.iter().map(|p| (p.side, p.x)).collect::<Vec<_>>(), vec![(Right, w), (Left, 0.0)]);
        let docs = [(*d).clone(), designcraft_idml::import_idml(&designcraft_idml::export_idml(&d)).unwrap()];
        for d in docs {
            let mut s = crate::Session::new();
            s.add_document(crate::DocState::new(d, None));
            for (page, side, text) in [(0, Left, "left head"), (1, Right, "right head"), (2, Left, "left head"), (3, Right, "right head")] {
                let r = s.execute("layout.overrideParentItems", &json!({"page": page})).unwrap();
                let d = &s.doc().unwrap().doc;
                let ids = r["ids"].as_array().unwrap();
                assert_eq!(ids.len(), 1, "page {}", page + 1);
                let it = d.item(designcraft_doc::ItemId(ids[0].as_u64().unwrap())).unwrap();
                let story = d.story(it.text_frame().unwrap().story).unwrap();
                assert_eq!((d.page(page).unwrap().side, story.text.trim_end()), (side, text), "page {}", page + 1);
                assert_eq!(d.page_of_item(it.id), Some(page), "page {}", page + 1);
            }
        }
    }

    /// Multi-column frames filled the left column first in a right-to-left document (#100):
    /// stories made in a right-to-left-bound document start their columns on the right.
    #[test]
    fn new_stories_follow_the_binding_direction() {
        use designcraft_doc::TextDirection::{LeftToRight, RightToLeft};
        let text = (1..=12).map(|i| format!("الفقرة {i}")).collect::<Vec<_>>().join("\n");
        for (binding, expected) in [("rightToLeft", RightToLeft), ("leftToRight", LeftToRight)] {
            let mut s = crate::Session::new();
            s.execute("file.new", &json!({"preset": "A4", "pages": 1})).unwrap();
            s.execute("layout.documentSetup", &json!({"binding": binding})).unwrap();
            let f = s.execute("frame.create", &json!({"rect": [40, 170, 555, 260], "content": "text", "text": text})).unwrap();
            s.execute("object.textFrameOptions", &json!({"ids": [f["id"]], "columns": 2, "gutter": 20})).unwrap();
            let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
            let st = s.doc().unwrap();
            assert_eq!(st.doc.story(sid).unwrap().direction, expected, "{binding}");
            let cs = s.cache.get(&st.doc, sid, None);
            let fr = &cs.frames[0];
            let (first, last) = (fr.lines.first().unwrap(), fr.lines.last().unwrap());
            assert!(fr.columns.len() == 2 && first.x0 != last.x0, "the text fills both columns: {:?}", fr.columns);
            assert_eq!(first.x0 > last.x0, expected == RightToLeft, "{binding}: the first line is in the first column");
            // An empty frame given text content starts a story too.
            let g = s.execute("frame.create", &json!({"rect": [40, 400, 555, 500]})).unwrap();
            s.execute("object.content", &json!({"ids": [g["id"]], "type": "text"})).unwrap();
            let d = &s.doc().unwrap().doc;
            let tf = d.item(designcraft_doc::ItemId(g["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
            assert_eq!(d.story(tf).unwrap().direction, expected, "{binding}: object.content");
        }
    }
}

#[cfg(test)]
mod page_size_tests {
    use serde_json::json;

    #[test]
    fn document_page_resize_preserves_shifted_spread_objects_and_guides() {
        for binding in ["leftToRight", "rightToLeft"] {
            let mut s = crate::Session::new();
            s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 400, "height": 400})).unwrap();
            s.execute("layout.documentSetup", &json!({"binding": binding})).unwrap();
            let before = s.doc().unwrap().doc.clone();
            let (si, _) = before.page_loc(1).unwrap();
            let (left, right) = before.spreads[si].outer_page_indices().unwrap();
            let mut items = Vec::new();
            for pi in [left, right] {
                let x = before.spreads[si].pages[pi].x;
                let id = s.execute("frame.create", &json!({"spread": si, "rect": [x + 80.0, 80, x + 180.0, 180]})).unwrap()["id"].as_u64().unwrap();
                items.push(designcraft_doc::ItemId(id));
                s.execute("guide.add", &json!({"spread": si, "page": pi, "orientation": "vertical", "position": x + 120.0})).unwrap();
            }
            let first = before.first_page_of_spread(si) + 1;
            s.execute("layout.pageSize", &json!({"pages": [first + left], "width": 300})).unwrap();
            let shifted = s.doc().unwrap().doc.clone();
            let sp = &shifted.spreads[si];
            assert_eq!(sp.bounds().x0, 100.0);
            assert_eq!(sp.pages[right].x, 400.0);
            assert_eq!(sp.pages[left].guides[0].position, 220.0);
            assert_eq!(sp.pages[right].guides[0].position, 520.0);
            assert_eq!(shifted.item(items[0]).unwrap().bounds().x0, 180.0);
            assert_eq!(shifted.item(items[1]).unwrap().bounds().x0, 480.0);
            for width in [500, 450, 520] {
                s.execute("layout.pageSize", &json!({"pages": [first + right], "width": width})).unwrap();
                let d = &s.doc().unwrap().doc;
                let sp = &d.spreads[si];
                assert_eq!(sp.bounds().x0, 100.0, "{binding}, width {width}");
                assert_eq!(sp.pages[right].x, 400.0);
                for pi in [left, right] {
                    assert_eq!(sp.pages[pi].guides, shifted.spreads[si].pages[pi].guides);
                }
                for id in &items {
                    assert_eq!(d.item(*id).unwrap().bounds(), shifted.item(*id).unwrap().bounds());
                }
                assert_eq!(d.parents, before.parents);
                assert_eq!(d.settings, before.settings);
                d.check().unwrap();
            }
        }
    }

    #[test]
    fn document_setup_without_adjust_layout_keeps_parent_guides_aligned_with_their_frame() {
        for binding in ["leftToRight", "rightToLeft"] {
            let mut s = crate::Session::new();
            s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 612, "height": 792})).unwrap();
            s.execute("layout.documentSetup", &json!({"binding": binding})).unwrap();
            let right = s.doc().unwrap().doc.parents[0].pages.iter().position(|page| page.x > 0.0).unwrap();
            let frame = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [800, 80, 850, 100]})).unwrap();
            let id = designcraft_doc::ItemId(frame["id"].as_u64().unwrap());
            for spread in [false, true] {
                s.execute("guide.add", &json!({"spread": {"kind": "parent", "index": 0}, "page": right, "orientation": "vertical", "position": 800, "spreadGuide": spread}))
                    .unwrap();
            }

            s.execute("layout.documentSetup", &json!({"width": 700})).unwrap();
            let d = &s.doc().unwrap().doc;
            let frame = d.item(id).unwrap().bounds();
            let parent = &d.parents[0];
            assert_eq!(parent.pages[right].guides.len(), 2);
            for guide in &parent.pages[right].guides {
                assert!((guide.position - frame.x0).abs() < 1e-6, "{binding}, spread guide: {}", guide.spread);
            }
        }
    }

    #[test]
    fn inserting_pages_keeps_a_spread_guide_over_the_original_page() {
        let mut session = crate::Session::new();
        session.execute("file.new", &json!({"pages":7,"width":612,"height":792,"facingPages":true})).unwrap();
        let page = &session.doc().unwrap().doc.spreads[2].pages[0];
        let id = page.id;
        let offset = page.width - 76.0;
        session.execute("guide.add", &json!({"spread":2,"page":1,"orientation":"vertical","position":page.x + offset,"spreadGuide":true})).unwrap();

        session.execute("layout.pages.insert", &json!({"count":2,"after":2})).unwrap();

        let document = &session.doc().unwrap().doc;
        let (spread, page) =
            document.spreads.iter().find_map(|spread| spread.pages.iter().find(|page| page.id == id).map(|page| (spread, page))).unwrap();
        let guide =
            spread.pages.iter().flat_map(|page| &page.guides).find(|guide| guide.spread).expect("the guide stays in the original page's spread");
        assert!((guide.position - page.x - offset).abs() < 1e-6);
    }

    #[test]
    fn resizing_a_left_page_keeps_spread_guides_with_their_page() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "orientation": "vertical", "position": 100, "spreadGuide": true})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "orientation": "vertical", "position": 700, "spreadGuide": true})).unwrap();
        s.execute("guide.add", &json!({"spread": 1, "page": 1, "orientation": "vertical", "position": 700})).unwrap();
        let positions = |s: &crate::Session, spread_guides: bool| -> Vec<f64> {
            let mut v: Vec<f64> = s.doc().unwrap().doc.spreads[1]
                .pages
                .iter()
                .flat_map(|p| p.guides.iter())
                .filter(|g| g.spread == spread_guides)
                .map(|g| g.position)
                .collect();
            v.sort_by(f64::total_cmp);
            v
        };
        assert_eq!(positions(&s, true), vec![100.0, 700.0]);
        s.execute("layout.pageSize", &json!({"pages": [2], "width": 700})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!((d.spreads[1].pages[0].x, d.spreads[1].pages[1].x), (-88.0, 612.0));
        // The left guide keeps its offset into the growing page; the right one stays with its page.
        assert_eq!(positions(&s, true), vec![12.0, 700.0]);
        assert_eq!(positions(&s, false), vec![700.0]);
    }

    #[test]
    fn page_size_per_page_keeps_objects_on_their_page() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        // Page 3 is the right page of spread 2 (pages 2–3); an object on it.
        let d = s.doc().unwrap().doc.clone();
        let (si, pi) = d.page_loc(2).unwrap();
        let x0 = d.spreads[si].pages[pi].x;
        let id = s.execute("frame.create", &json!({"spread": si, "rect": [x0 + 100.0, 100, x0 + 200.0, 200]})).unwrap()["id"].as_u64().unwrap();
        s.execute("layout.pageSize", &json!({"pages": [2], "width": 300, "height": 500})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let left = &d.spreads[si].pages[0];
        assert_eq!((left.width, left.height), (300.0, 500.0));
        assert_eq!(d.spreads[si].pages[1].x, x0, "the spine stays");
        let it = d.item(designcraft_doc::ItemId(id)).unwrap();
        assert_eq!(it.bounds().x0, x0 + 100.0);
        assert_eq!(d.page_of_item(it.id), Some(2));
        s.execute("layout.pageSize", &json!({"pages": [3], "preset": "A4"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!((d.spreads[si].pages[1].width - 595.276).abs() < 0.01);
        // A Japanese preset resizes the page to its millimetre size, like the other presets.
        s.execute("layout.pageSize", &json!({"pages": [3], "preset": "japanese postcard (100 × 148 mm)"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let postcard = &d.spreads[si].pages[1];
        let mm = designcraft_geom::units::PT_PER_MM;
        assert!((postcard.width - 100.0 * mm).abs() < 0.01 * mm, "{} pt", postcard.width);
        assert!((postcard.height - 148.0 * mm).abs() < 0.01 * mm, "{} pt", postcard.height);
        assert!(s.execute("layout.pageSize", &json!({"pages": [9], "width": 100})).is_err());
        assert!(s.execute("layout.pageSize", &json!({"pages": [3], "preset": "No Such Size"})).is_err());
    }

    #[test]
    fn page_size_bulk_resize_preserves_item_ownership_across_pages() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        s.execute("layout.pages.toSpread", &json!({"page": 2, "spread": 0})).unwrap();
        s.execute("layout.pages.toSpread", &json!({"page": 3, "spread": 0})).unwrap();
        s.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.spreads[0]);
            for (pg, w) in sp.pages.iter_mut().zip([300.0, 50.0, 50.0]) {
                pg.width = w;
                pg.liquid = designcraft_doc::LiquidRule::Off;
            }
            sp.relayout();
            Ok(())
        })
        .unwrap();
        let on_p0 = s.execute("frame.create", &json!({"spread": 0, "rect": [265.0, 40.0, 285.0, 100.0]})).unwrap()["id"].as_u64().unwrap();

        s.execute("layout.pageSize", &json!({"pages": [1, 2, 3], "width": 150.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        let xs: Vec<f64> = d.spreads[0].pages.iter().map(|pg| pg.x).collect();
        assert_eq!(xs, vec![0.0, 150.0, 300.0]);
        let p0_cx = d.item(designcraft_doc::ItemId(on_p0)).unwrap().bounds().center().x;
        assert!((p0_cx - 275.0).abs() < 1e-6, "page 0 item must stay at 275: {p0_cx}");
    }
}

#[cfg(test)]
mod spread_tests {
    use serde_json::json;

    #[test]
    fn three_page_spread_survives_page_inserts() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 5})).unwrap();
        // [1] [2 3] [4 5]: page 4 joins spread 1 → [1] [2 3 4] [5].
        let d = s.doc().unwrap().doc.clone();
        let (si, pi) = d.page_loc(3).unwrap();
        let x = d.spreads[si].pages[pi].x;
        let id = s.execute("frame.create", &json!({"spread": si, "rect": [x + 50.0, 50, x + 150.0, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("layout.pages.toSpread", &json!({"page": 4, "spread": 1})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.spreads[1].pages.len(), 3);
        assert!(!d.spreads[1].allow_shuffle);
        assert_eq!(d.page_of_item(designcraft_doc::ItemId(id)), Some(3), "the object went with its page");
        // Adding a page at the start reshuffles the others but keeps the 3-page spread.
        s.execute("layout.pages.insert", &json!({"after": 0, "count": 1})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert!(d.spreads.iter().any(|sp| sp.pages.len() == 3 && !sp.allow_shuffle));
        assert_eq!(d.page_count(), 6);
        d.check().unwrap();
    }

    /// Splitting a facing spread gives each page a spread of its own with its side, margins and
    /// objects kept, so a print shop's single-page PDF has bleed on all four sides, the spine
    /// edge included; the split survives page inserts.
    #[test]
    fn split_spread_keeps_sides_margins_and_objects() {
        use designcraft_doc::PageSide::{Left, Right};
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("layout.documentSetup", &json!({"margins": {"top": 36, "bottom": 36, "inside": 54, "outside": 27}, "bleed": [0, 0, 9, 3]}))
            .unwrap();
        let before = s.doc().unwrap().doc.clone();
        let w = before.settings.page_width;
        let on_page = |x: f64| json!({"spread": 1, "rect": [x + 60.0, 60, x + 160.0, 160]});
        let left = s.execute("frame.create", &on_page(0.0)).unwrap()["id"].as_u64().unwrap();
        let right = s.execute("frame.create", &on_page(w)).unwrap()["id"].as_u64().unwrap();
        let margin_boxes = |d: &designcraft_doc::Document| {
            (0..d.page_count())
                .map(|i| {
                    let pg = d.page(i).unwrap();
                    (pg.margin_rect().x0 - pg.x, pg.margin_rect().x1 - pg.x)
                })
                .collect::<Vec<_>>()
        };
        let boxes = margin_boxes(&s.doc().unwrap().doc);

        let r = s.execute("layout.pages.splitSpread", &json!({"page": 3})).unwrap();
        assert_eq!(r["spreads"], 4);
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert!(d.settings.facing_pages, "facing pages stay on");
        assert_eq!(d.spreads.iter().map(|sp| sp.pages.len()).collect::<Vec<_>>(), [1, 1, 1, 1]);
        assert_eq!((d.page(1).unwrap().side, d.page(2).unwrap().side), (Left, Right));
        assert_eq!(margin_boxes(d), boxes, "each page keeps its margins on the same side");
        assert_eq!((d.page_of_item(designcraft_doc::ItemId(left)), d.page_of_item(designcraft_doc::ItemId(right))), (Some(1), Some(2)));
        let (l, r) = (&d.spreads[1], &d.spreads[2]);
        assert_eq!((l.pages[0].x, r.pages[0].x), (0.0, 0.0));
        assert!(d.item(designcraft_doc::ItemId(right)).unwrap().bounds().x0 < w, "the object moved with its page");
        // The spine edge has the inside bleed, the outer edge the outside bleed.
        let bleed = d.settings.bleed;
        let (bl, br) = (l.bleed_rect(bleed).unwrap(), r.bleed_rect(bleed).unwrap());
        assert!(bl.x1 - w > -bl.x0, "left page: more bleed at the spine than outside");
        assert!(-br.x0 > br.x1 - w, "right page: more bleed at the spine than outside");

        // Adding a page before them reshuffles the others but leaves the split pages as they are.
        let page_ids = |d: &designcraft_doc::Document| (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>();
        let old_ids = page_ids(&s.doc().unwrap().doc);
        s.execute("layout.pages.insert", &json!({"after": 0, "count": 1})).unwrap();
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert_eq!(d.page_count(), 5);
        let still: Vec<_> = page_ids(d).into_iter().filter(|id| old_ids.contains(id)).collect();
        assert_eq!(still, old_ids, "the pages after the split pages stay after them");
        let ids: Vec<_> = d.spreads.iter().filter(|sp| !sp.allow_shuffle).map(|sp| (sp.pages.len(), sp.pages[0].side)).collect();
        assert_eq!(ids, [(1, Left), (1, Right)]);
        let split_ids: Vec<_> = d.spreads.iter().filter(|sp| !sp.allow_shuffle).map(|sp| (sp.pages[0].id, sp.pages[0].side)).collect();
        assert!(s.execute("layout.pages.splitSpread", &json!({"spread": 99})).is_err());
        assert!(s.execute("layout.pages.splitSpread", &json!({"spread": 4_294_967_297u64})).is_err(), "no wrapping to another spread");
        assert!(s.execute("layout.pages.splitSpread", &json!({"page": 1})).is_err(), "a single page has nothing to split");
        assert!(s.execute("layout.pages.splitSpread", &json!({"page": 0, "spread": 1})).is_err(), "page 0 is refused, not ignored");
        // Moving a page leaves the split pages as they are.
        s.execute("layout.pages.move", &json!({"from": 4, "to": 0})).unwrap();
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        let after: Vec<_> = d.spreads.iter().filter(|sp| !sp.allow_shuffle).map(|sp| (sp.pages[0].id, sp.pages[0].side)).collect();
        assert_eq!(after, split_ids, "a page move keeps the split pages and their sides");
        s.execute("edit.undo", &json!({})).unwrap();
        // Pages without facing pages can't be split: their parent page depends on their place in a spread.
        let mut plain = crate::Session::new();
        plain.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
        plain.execute("layout.pages.toSpread", &json!({"page": 3, "spread": 1})).unwrap();
        assert!(plain.execute("layout.pages.splitSpread", &json!({"spread": 1})).is_err());
        // Facing pages off: every page shuffles again.
        s.execute("layout.documentSetup", &json!({"facingPages": false})).unwrap();
        assert!(s.doc().unwrap().doc.spreads.iter().all(|sp| sp.allow_shuffle), "no split pages without facing pages");
        s.execute("edit.undo", &json!({})).unwrap();
        // Undo brings the pair back.
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.spreads[1].pages.len(), 2);
    }

    /// A spread guide is stored on the spread's first page; after the split a vertical one is on the page it was
    /// over, and a horizontal one crosses every page.
    #[test]
    fn split_spread_puts_spread_guides_on_the_pages_they_cross() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let w = s.doc().unwrap().doc.settings.page_width;
        let add = |s: &mut crate::Session, v: serde_json::Value| s.execute("guide.add", &v).unwrap();
        add(&mut s, json!({"spread": 1, "orientation": "vertical", "position": w + 100.0, "spreadGuide": true}));
        add(&mut s, json!({"spread": 1, "orientation": "horizontal", "position": 200.0, "spreadGuide": true}));
        s.execute("layout.pages.splitSpread", &json!({"spread": 1})).unwrap();
        let d = &s.doc().unwrap().doc;
        let guides = |si: usize| d.spreads[si].pages[0].guides.iter().map(|g| (g.orientation, g.position)).collect::<Vec<_>>();
        use designcraft_doc::Orientation::{Horizontal, Vertical};
        assert_eq!(guides(1), [(Horizontal, 200.0)], "the vertical guide left the first page");
        assert_eq!(guides(2), [(Vertical, 100.0), (Horizontal, 200.0)], "it is over the second page, in that page's own coordinates");
    }

    /// Facing pages off with fewer pages in one call: a spread left with one page shuffles again.
    #[test]
    fn facing_pages_off_unlocks_a_spread_the_page_count_leaves_single() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("layout.spreadShuffle", &json!({"spread": 1, "allow": false})).unwrap();
        assert_eq!(s.doc().unwrap().doc.spreads[1].pages.len(), 2);
        s.execute("layout.documentSetup", &json!({"facingPages": false, "pages": 2})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.spreads.iter().all(|sp| sp.allow_shuffle), "no single page stays locked");
    }

    /// Every page of a split spread keeps the spread's transition and view rotation, which are stored on its first page.
    #[test]
    fn split_spread_gives_every_page_the_spreads_transition_and_rotation() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("page.transition", &json!({"spread": 1, "kind": "wipe"})).unwrap();
        s.execute("layout.rotateSpreadView", &json!({"spread": 1, "angle": 90})).unwrap();
        s.execute("layout.pages.splitSpread", &json!({"spread": 1})).unwrap();
        let d = &s.doc().unwrap().doc;
        for si in [1, 2] {
            let pg = &d.spreads[si].pages[0];
            assert!(pg.transition.is_some(), "spread {si} keeps the transition");
            assert_eq!(pg.view_rotation, 1, "spread {si} keeps the rotation");
        }
    }

    /// An object in the gap between two pages goes with the nearer page.
    #[test]
    fn split_spread_puts_an_object_in_a_gap_on_the_nearest_page() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let w = s.doc().unwrap().doc.settings.page_width;
        let id = s.execute("frame.create", &json!({"spread": 1, "rect": [w + 20.0, 60, w + 60.0, 160]})).unwrap()["id"].as_u64().unwrap();
        s.edit(|d, _| {
            let sp = std::sync::Arc::make_mut(&mut d.spreads[1]);
            sp.pages[1].x += 200.0;
            Ok(())
        })
        .unwrap();
        s.execute("layout.pages.splitSpread", &json!({"spread": 1})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.page_of_item(designcraft_doc::ItemId(id)), Some(1), "20 pt from the left page, 180 from the right");
    }

    /// Facing pages on: a lone single-sided page that was locked takes its side from its number and shuffles again.
    #[test]
    fn facing_pages_on_lets_a_locked_single_sided_page_shuffle() {
        use designcraft_doc::PageSide::Single;
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
        s.execute("layout.spreadShuffle", &json!({"spread": 1, "allow": false})).unwrap();
        s.execute("layout.documentSetup", &json!({"facingPages": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert!((0..4).all(|i| d.page(i).unwrap().side != Single), "every page has a side");
        assert!(d.spreads.iter().all(|sp| sp.allow_shuffle), "the lone page shuffles again");
    }

    /// A selector that is present but not a whole number is refused rather than ignored in favour of the other.
    #[test]
    fn split_spread_refuses_a_malformed_selector() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let before = s.doc().unwrap().doc.spreads.len();
        for bad in [json!({"page": -1, "spread": 1}), json!({"page": "3"}), json!({"spread": 1.5}), json!({"page": 2.5, "spread": 1})] {
            assert!(s.execute("layout.pages.splitSpread", &bad).is_err(), "{bad}");
        }
        assert_eq!(s.doc().unwrap().doc.spreads.len(), before, "nothing was split");
        // Null is as good as absent.
        s.execute("layout.pages.splitSpread", &json!({"page": null, "spread": 1})).unwrap();
        assert_eq!(s.doc().unwrap().doc.spreads.len(), before + 1);
    }
}

#[cfg(test)]
mod page_numbering_view_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn section_and_absolute_page_numbering_view() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("layout.section", &json!({"page": 1, "startNumber": 1, "style": "lowerRoman"})).unwrap();
        s.execute("layout.section", &json!({"page": 3, "startNumber": 1})).unwrap();
        assert_eq!((0..4).map(|i| s.page_label(i)).collect::<Vec<_>>(), ["i", "ii", "1", "2"]);
        assert_eq!(s.resolve_page("ii"), Some(1));
        assert_eq!(s.resolve_page("1"), Some(2), "section name first");
        assert_eq!(s.resolve_page("+1"), Some(0), "+n is a position");
        s.execute("prefs.set", &json!({"absolutePageNumbers": true})).unwrap();
        assert_eq!((0..4).map(|i| s.page_label(i)).collect::<Vec<_>>(), ["1", "2", "3", "4"]);
        assert_eq!(s.resolve_page("1"), Some(0));
        assert_eq!(s.resolve_page("9"), None);
    }

    #[test]
    fn section_start_numbers_are_bounded() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        for n in [json!(0), json!(100_000), json!(u32::MAX), json!(u64::from(u32::MAX) + 2), json!(-1), json!(2.5), json!("7")] {
            let e = s.execute("layout.section", &json!({"page": 1, "startNumber": n})).unwrap_err().to_string();
            assert!(e.contains("startNumber"), "{n}: {e}");
            assert!(s.execute("layout.documentSetup", &json!({"startPage": n})).is_err(), "{n}");
        }
        assert_eq!((0..2).map(|i| s.page_label(i)).collect::<Vec<_>>(), ["1", "2"]);
        let r = s.execute("layout.section", &json!({"page": 1, "startNumber": 99_999})).unwrap();
        assert_eq!(r["names"], json!(["99999", "100000"]));
    }

    #[test]
    fn numbering_options_apply_in_one_undo_step_or_not_at_all() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        let names = |s: &crate::Session| (0..4).map(|i| s.doc().unwrap().doc.page_name(i)).collect::<Vec<_>>();
        let r = s
            .execute(
                "layout.numberingOptions",
                &json!({"page": 3, "startNumber": 5, "style": "lowerRoman", "prefix": "A-", "includePrefix": true, "chapter": {"start": 4, "style": "upperRoman"}}),
            )
            .unwrap();
        assert_eq!((r["names"].clone(), r["chapter"].clone()), (json!(["1", "2", "A-v", "A-vi"]), json!("IV")));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(names(&s), ["1", "2", "3", "4"], "one undo reverts the section…");
        assert_eq!(s.doc().unwrap().doc.chapter_label(), "1", "…and the chapter numbering");
        // A refused part leaves the other undone too.
        for bad in [
            json!({"page": 3, "startNumber": 5, "chapter": {"start": 100_000}}),
            json!({"page": 3, "startNumber": 4_294_967_295u64, "chapter": {"start": 2}}),
            json!({"page": 3, "prefix": "A+B", "chapter": {"start": 2}}),
            json!({"page": 9, "chapter": {"start": 2}}),
        ] {
            assert!(s.execute("layout.numberingOptions", &bad).is_err(), "{bad}");
            assert_eq!(names(&s), ["1", "2", "3", "4"], "{bad}");
            assert_eq!(s.doc().unwrap().doc.settings.chapter_source, designcraft_doc::ChapterSource::Automatic, "{bad}");
        }
        // Removing a section keeps the chapter part.
        s.execute("layout.section", &json!({"page": 3, "startNumber": 1})).unwrap();
        s.execute("layout.numberingOptions", &json!({"page": 3, "remove": true, "chapter": {"source": "userDefined", "start": 2}})).unwrap();
        assert_eq!(names(&s), ["1", "2", "3", "4"]);
        assert_eq!(s.doc().unwrap().doc.chapter_label(), "2");
    }

    #[test]
    fn section_prefixes_are_short_and_avoid_plus_and_comma() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({"pages": 2})).unwrap();
        for prefix in ["A-", "Appendix", "§ 1"] {
            s.execute("layout.section", &json!({"page": 2, "prefix": prefix})).unwrap();
        }
        for prefix in ["Appendix1", "A+", "1,2"] {
            assert!(s.execute("layout.section", &json!({"page": 2, "prefix": prefix})).is_err(), "{prefix}");
        }
        assert!(s.execute("layout.section", &json!({"page": 2, "style": "symbols"})).is_err());
        assert_eq!(s.doc().unwrap().doc.sections.iter().find(|x| x.start == 1).unwrap().prefix, "§ 1", "a refused prefix changes nothing");
    }

    /// `layout.section` edits one named setting; the others stay as the section was (#717).
    #[test]
    fn updating_a_section_keeps_settings_the_command_does_not_name() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute(
            "layout.section",
            &json!({"page": 2, "startNumber": 1, "style": "lowerRoman", "prefix": "A-", "includePrefix": true, "marker": "First"}),
        )
        .unwrap();
        assert_eq!(s.page_label(1), "A-i");
        s.execute("layout.section", &json!({"page": 2, "marker": "Second"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let sec = d.sections.iter().find(|x| x.start == 1).expect("the page-2 section is still the only one there");
        assert_eq!(sec.marker, "Second");
        assert_eq!(sec.start_number, Some(1), "startNumber is kept");
        assert_eq!(sec.style, designcraft_doc::NumberStyle::LowerRoman, "style is kept");
        assert_eq!(sec.prefix, "A-", "prefix is kept");
        assert!(sec.include_prefix, "includePrefix is kept");
        assert_eq!(s.page_label(1), "A-i");
    }
}

#[cfg(test)]
mod spread_rotation_input_tests {
    use serde_json::json;

    #[test]
    fn quarter_turns_work_and_other_angles_are_rejected_without_mutation() {
        let mut s = crate::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let rotation = |s: &crate::Session| s.doc().unwrap().doc.spreads[0].pages[0].view_rotation;
        for bad in [json!(45), json!(-45), json!(91), json!("90"), json!(0.5)] {
            assert!(s.execute("layout.rotateSpreadView", &json!({"angle": bad})).is_err(), "{bad}");
            assert_eq!(rotation(&s), 0, "invalid input must not change the view");
        }
        s.execute("layout.rotateSpreadView", &json!({"angle": 90})).unwrap();
        assert_eq!(rotation(&s), 1);
        s.execute("layout.rotateSpreadView", &json!({"angle": -90})).unwrap();
        assert_eq!(rotation(&s), 0);
        s.execute("layout.rotateSpreadView", &json!({"angle": 180})).unwrap();
        assert_eq!(rotation(&s), 2);
        s.execute("layout.rotateSpreadView", &json!({"angle": 0})).unwrap();
        assert_eq!(rotation(&s), 0, "zero resets the spread view");
    }
}

#[cfg(test)]
mod insert_count_tests {
    use serde_json::json;

    use crate::Session;

    /// A count that is given but is not a number of pages used to insert one page anyway:
    /// `{"count": 0}` added a page, `-1` and `1.5` added one each, and `10000` was quietly capped
    /// to 9999. A position past the last page appends, which is deliberate.
    #[test]
    fn a_page_count_insert_pages_cannot_mean_is_refused() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let total = |s: &mut Session| s.execute("layout.pages.insert", &json!({"count": 1})).unwrap()["total"].as_u64().unwrap();
        assert_eq!(total(&mut s), 3, "one page added");

        for params in [json!({"count": 0}), json!({"count": -1}), json!({"count": 1.5}), json!({"count": 10000}), json!({"count": "two"})] {
            let e = s.execute("layout.pages.insert", &params).expect_err("refused").to_string();
            assert!(e.contains("1 to 9999 pages"), "{params}: {e}");
        }
        // Nothing was inserted by any of those.
        assert_eq!(s.doc().unwrap().doc.page_count(), 3);
        // A position past the last page still appends, which `insert_pages_bounds.rs` pins.
        let r = s.execute("layout.pages.insert", &json!({"after": 99})).unwrap();
        assert_eq!((r["pages"].as_u64(), r["total"].as_u64()), (Some(1), Some(4)));
        // The positions it does have still work: after the first page of three.
        let r = s.execute("layout.pages.insert", &json!({"count": 2, "after": 0})).unwrap();
        assert_eq!((r["pages"].as_u64(), r["total"].as_u64()), (Some(2), Some(6)));
    }
}

#[cfg(test)]
mod move_pages_tests {
    use std::sync::Arc;

    use designcraft_doc::{Document, SpreadRef};
    use designcraft_geom::Rect;
    use serde_json::json;

    use crate::Session;

    #[test]
    fn move_pages_supports_before_after_and_to_with_single_undo_and_rejects_invalid_params() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 6, "facingPages": true})).unwrap();
        let initial_ids: Vec<_> = (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().id).collect();
        let ids = |s: &Session| (0..6).map(|i| s.doc().unwrap().doc.page(i).unwrap().id).collect::<Vec<_>>();

        // `before`: move [1, 3] before 5 -> [0, 2, 4, 1, 3, 5]
        s.execute("layout.pages.move", &json!({"pages": [1, 3], "before": 5})).unwrap();
        assert_eq!(ids(&s), [initial_ids[0], initial_ids[2], initial_ids[4], initial_ids[1], initial_ids[3], initial_ids[5]]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(ids(&s), initial_ids);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(ids(&s), [initial_ids[0], initial_ids[2], initial_ids[4], initial_ids[1], initial_ids[3], initial_ids[5]]);

        // `after`: move [4, 5] after 0 -> [0, 3, 5, 2, 4, 1]
        s.execute("layout.pages.move", &json!({"pages": [4, 5], "after": 0})).unwrap();
        assert_eq!(ids(&s), [initial_ids[0], initial_ids[3], initial_ids[5], initial_ids[2], initial_ids[4], initial_ids[1]]);

        // `to`: move [0, 2] to final start index 3 -> [3, 2, 4, 0, 5, 1]
        s.execute("layout.pages.move", &json!({"pages": [0, 2], "to": 3})).unwrap();
        assert_eq!(ids(&s), [initial_ids[3], initial_ids[2], initial_ids[4], initial_ids[0], initial_ids[5], initial_ids[1]]);

        // Invalid invocations must error cleanly without mutating document or history.
        let snap = ids(&s);
        let undo_len = s.doc().unwrap().history.undo.len();
        for bad in [
            json!({"pages": [0], "from": 0, "before": 1}),
            json!({"pages": [], "before": 0}),
            json!({"pages": [0]}),
            json!({"pages": [0], "before": 1, "after": 1}),
            json!({"pages": [0], "before": 7}),
            json!({"pages": [0], "after": 6}),
            json!({"pages": [0, 2], "to": 5}),
            json!({"pages": [0], "before": -1}),
            json!({"from": 0, "to": 2, "before": 1}),
            json!({"from": 0, "to": 2, "after": 5}),
        ] {
            assert!(s.execute("layout.pages.move", &bad).is_err(), "{bad}");
            assert_eq!(ids(&s), snap, "{bad}");
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_len, "{bad}");
        }
        assert!(crate::check_params("layout.pages.move", &json!({"pages": [0, 2], "before": 4})).is_ok());
        assert!(crate::check_params("layout.pages.move", &json!({"from": 0, "to": 2})).is_ok());
    }

    #[test]
    fn duplicate_spreads_snapshots_sources_before_repagination_in_one_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 8, "facingPages": true})).unwrap();
        s.execute("frame.create", &json!({"spread": 0, "rect": [100, 100, 200, 200]})).unwrap();
        s.execute("frame.create", &json!({"spread": 4, "rect": [100, 100, 200, 200]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.spreads.len(), 5);

        // Duplicating spreads [0, 4] (Page 1 and Page 8) repaginates after the first spread, yet must only add
        // 2 pages (10 total, not 11) in one undo step.
        s.execute("layout.pages.duplicateSpread", &json!({"spreads": [0, 4], "atEnd": true})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.page_count(), 10);
        let (s8, _) = d.page_loc(8).unwrap();
        let (s9, _) = d.page_loc(9).unwrap();
        // Page 9 shares facing Spread 4 with original Page 8; Page 10 lands on Spread 5 with only Page 8's item.
        assert_eq!(d.spreads[s8].items.len(), 2);
        assert_eq!(d.spreads[s9].items.len(), 1);

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 8);

        let undo_len = s.doc().unwrap().history.undo.len();
        for bad in [
            json!({"spread": 0, "spreads": [0]}),
            json!({"spreads": []}),
            json!({"spreads": [0], "to": 0}),
            json!({"spreads": [0], "to": -1}),
            json!({"spreads": [0], "to": 1.5}),
            json!({"spreads": [0], "to": "2"}),
            json!({"spreads": [99]}),
        ] {
            assert!(s.execute("layout.pages.duplicateSpread", &bad).is_err(), "{bad}");
            assert_eq!(s.doc().unwrap().doc.page_count(), 8, "{bad}");
            assert_eq!(s.doc().unwrap().history.undo.len(), undo_len, "{bad}");
        }
        assert!(crate::check_params("layout.pages.duplicateSpread", &json!({"spreads": [0, 4], "atEnd": true})).is_ok());
        assert!(crate::check_params("layout.pages.duplicateSpread", &json!({"spread": 0, "atEnd": true})).is_ok());
    }

    #[test]
    fn duplicate_spreads_places_items_on_corresponding_copied_pages_when_spread_splits() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "width": 400, "height": 600, "facingPages": true})).unwrap();
        let f0 = s.execute("frame.create", &json!({"spread": 0, "rect": [50, 50, 150, 100], "content": "text", "text": "S0"})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let f1 =
            s.execute("frame.create", &json!({"spread": 1, "rect": [80, 100, 180, 150], "content": "text", "text": "Split thread"})).unwrap()["id"]
                .as_u64()
                .unwrap();
        let f2 = s.execute("frame.create", &json!({"spread": 1, "rect": [520, 100, 620, 150], "content": "text"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap();
        let orig_story = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f1)).unwrap().text_frame().unwrap().story;
        let orig_ids = [designcraft_doc::ItemId(f0), designcraft_doc::ItemId(f1), designcraft_doc::ItemId(f2)];

        // Duplicating spreads [0, 1] shifts spread 1's copy so its left and right pages land on two different spreads.
        s.execute("layout.pages.duplicateSpread", &json!({"spreads": [0, 1]})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.page_count(), 7);

        let items_on =
            |abs: usize| d.spreads.iter().flat_map(|sp| sp.items.iter()).filter(|it| d.page_of_item(it.id) == Some(abs)).cloned().collect::<Vec<_>>();
        assert_eq!(items_on(0).len(), 1);
        assert_eq!(items_on(1).len(), 1, "spread 0 copy on page 1");
        assert_eq!(items_on(2).len(), 1, "original left page shifted to page 2");
        assert_eq!(items_on(3).len(), 1, "original right page shifted to page 3");
        assert_eq!(items_on(4).len(), 1, "copied left page landed on right slot of spread 2");
        assert_eq!(items_on(5).len(), 1, "copied right page landed on left slot of spread 3");
        assert!(items_on(6).is_empty());

        let c_p1 = &items_on(4)[0];
        let c_p2 = &items_on(5)[0];
        assert!(!orig_ids.contains(&c_p1.id) && !orig_ids.contains(&c_p2.id));
        let (s_p1, i_p1) = d.page_loc(4).unwrap();
        let (s_p2, i_p2) = d.page_loc(5).unwrap();
        assert_ne!(s_p1, s_p2, "the two copied pages split across spreads");
        assert!((c_p1.bounds().center().x - d.spreads[s_p1].pages[i_p1].x - 130.0).abs() < 1e-6);
        assert!((c_p2.bounds().center().x - d.spreads[s_p2].pages[i_p2].x - 170.0).abs() < 1e-6);
        let copied_story = c_p1.text_frame().unwrap().story;
        assert_ne!(copied_story, orig_story);
        assert_eq!(d.next_frame(c_p1.id), Some(c_p2.id), "threaded story continues across the split spreads");
    }

    #[test]
    fn duplicate_spreads_returns_shifted_first_copy_index_for_descending_spreads() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 8, "facingPages": true})).unwrap();
        let orig_p7_id = s.doc().unwrap().doc.page(7).unwrap().id;
        s.execute("frame.create", &json!({"spread": 4, "rect": [50, 50, 150, 150]})).unwrap();

        let r = s.execute("layout.pages.duplicateSpread", &json!({"spreads": [4, 0], "atEnd": false})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.page_count(), 10);
        // Duplicating spread 4 inserts at index 8, then duplicating spread 0 inserts at index 1 and shifts spread 4's copy to 9.
        assert_eq!(d.page(8).unwrap().id, orig_p7_id);
        assert_eq!(r["page"], 9);
    }

    #[test]
    fn duplicate_spreads_keeps_threaded_story_linked_across_multiple_spreads() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 8, "width": 400, "height": 600, "facingPages": true})).unwrap();
        let f0 =
            s.execute("frame.create", &json!({"spread": 0, "rect": [50, 50, 150, 100], "content": "text", "text": "Across spreads"})).unwrap()["id"]
                .as_u64()
                .unwrap();
        let f4 = s.execute("frame.create", &json!({"spread": 4, "rect": [80, 100, 180, 150], "content": "text"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": f0, "to": f4})).unwrap();
        let orig_story = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f0)).unwrap().text_frame().unwrap().story;

        let r = s.execute("layout.pages.duplicateSpread", &json!({"spreads": [4, 0], "atEnd": false})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.page_count(), 10);
        assert_eq!(r["page"], 9);

        let items_on =
            |abs: usize| d.spreads.iter().flat_map(|sp| sp.items.iter()).filter(|it| d.page_of_item(it.id) == Some(abs)).cloned().collect::<Vec<_>>();
        let copy_0_items = items_on(1);
        let copy_4_items = items_on(9);
        assert_eq!(copy_0_items.len(), 1);
        assert_eq!(copy_4_items.len(), 1);
        let copy_f0 = &copy_0_items[0];
        let copy_f4 = &copy_4_items[0];
        let (s0, p0) = d.page_loc(1).unwrap();
        let (s4, p4) = d.page_loc(9).unwrap();
        assert!((copy_f0.bounds().center().x - d.spreads[s0].pages[p0].x - 100.0).abs() < 1e-6);
        assert!((copy_f4.bounds().center().x - d.spreads[s4].pages[p4].x - 130.0).abs() < 1e-6);

        let story_0 = copy_f0.text_frame().unwrap().story;
        let story_4 = copy_f4.text_frame().unwrap().story;
        assert_ne!(story_0, orig_story);
        assert_eq!(story_0, story_4, "copied frames across duplicated spreads share one threaded story");
        assert_eq!(d.next_frame(copy_f0.id), Some(copy_f4.id), "source thread order stays linked across spreads");
    }

    #[test]
    fn duplicate_spreads_offsets_vertical_guides_after_copied_widths_settle() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 4, "width": 400, "height": 600, "facingPages": true, "binding": "rightToLeft"})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [4], "width": 600})).unwrap();
        let right_pi = s.doc().unwrap().doc.spreads[1].pages.iter().position(|p| p.x > 0.0).unwrap();
        let orig_x = s.doc().unwrap().doc.spreads[1].pages[right_pi].x;
        s.execute("guide.add", &json!({"spread": 1, "page": right_pi, "orientation": "vertical", "position": orig_x + 50.0})).unwrap();

        s.execute("layout.pages.duplicateSpread", &json!({"spreads": [0, 1], "atEnd": true})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.page_count(), 7);
        let copied_pg = d.page(5).unwrap();
        assert_eq!(copied_pg.width, 400.0);
        assert_eq!(copied_pg.guides.len(), 1);
        assert!(
            (copied_pg.guides[0].position - (copied_pg.x + 50.0)).abs() < 1e-6,
            "expected guide 50pt into copied page (x={}, got {})",
            copied_pg.x,
            copied_pg.guides[0].position
        );
    }

    #[test]
    fn duplicate_spread_gives_each_copy_the_parent_of_the_page_it_copies() {
        let mut s = Session::new();
        // Facing: [1] [2 3]. Page 2 shows B, page 3 no parent; page 1 keeps A.
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
        s.execute("layout.pages.applyParent", &json!({"pages": [2], "parent": null})).unwrap();
        let parents = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            (0..d.page_count()).map(|i| d.page(i).unwrap().parent).collect::<Vec<_>>()
        };
        let before = parents(&s);
        assert!(before[1].is_some() && before[2].is_none() && before[0] != before[1]);

        s.execute("layout.pages.duplicateSpread", &json!({"spread": 1, "atEnd": true})).unwrap();
        assert_eq!(parents(&s)[3..], before[1..], "copies at the end of the document");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(parents(&s), before, "undo removes the copies and leaves the pages' parents");

        s.execute("layout.pages.duplicateSpread", &json!({"spread": 1})).unwrap();
        assert_eq!(parents(&s)[3..], before[1..], "copies after the spread");
    }

    #[test]
    fn duplicate_spread_keeps_a_pages_own_margins_after_the_next_page_edit() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3})).unwrap();
        s.execute("layout.marginsAndColumns", &json!({"pages": [1], "margins": 90})).unwrap();
        let top = |s: &Session, abs: usize| s.doc().unwrap().doc.page(abs).unwrap().margins.top;
        let parent_top = top(&s, 2);
        assert_ne!(top(&s, 1), parent_top);
        s.execute("layout.pages.duplicateSpread", &json!({"spread": 1, "atEnd": true})).unwrap();
        // Any later page edit syncs pages that follow their parent: here a page added at the end.
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        assert_eq!(top(&s, 3), top(&s, 1), "the copy keeps the margins of the page it copies");
        assert_eq!(top(&s, 4), parent_top, "the copy of a page that follows its parent still follows it");
        // A change to the parent's margins reaches only the copy that follows it.
        s.execute("layout.marginsAndColumns", &json!({"parent": "A", "margins": 50})).unwrap();
        assert_ne!(top(&s, 4), parent_top, "the copy that follows its parent takes the parent's new margins");
        assert_eq!(top(&s, 4), top(&s, 2), "it matches the page it copies");
        assert_eq!(top(&s, 3), top(&s, 1), "the copy with margins of its own keeps them");
    }

    #[test]
    fn duplicate_spread_split_across_spreads_keeps_the_spreads_transition_and_rotation() {
        let mut s = Session::new();
        // Facing: [1] [2 3] [4]. Copies of [2 3] at the end land as [4 5'] [6'].
        s.execute("file.new", &json!({"pages": 4})).unwrap();
        s.execute("page.transition", &json!({"spread": 1, "kind": "wipe"})).unwrap();
        s.execute("layout.rotateSpreadView", &json!({"spread": 1, "angle": 90})).unwrap();
        s.execute("layout.pages.duplicateSpread", &json!({"spread": 1, "atEnd": true})).unwrap();
        let d = &s.doc().unwrap().doc;
        let source = &d.spreads[1].pages[0];
        let (si, pi) = d.page_loc(5).unwrap();
        assert_eq!(pi, 0, "the copy of the spread's last page starts a spread");
        let first = &d.spreads[si].pages[0];
        assert_eq!((first.transition, first.view_rotation), (source.transition, source.view_rotation));
        let (si, pi) = d.page_loc(4).unwrap();
        assert!(pi > 0, "the copy of the spread's first page joins a spread");
        let joined = &d.spreads[si].pages[pi];
        assert_eq!((joined.transition, joined.view_rotation), (None, 0), "a page that does not start its spread holds none");
    }

    #[test]
    fn duplicate_spread_gives_the_transition_and_rotation_to_the_copy_that_starts_a_spread_after_every_move() {
        // Every facing document of 3 to 6 pages, every spread, at the end or after it, with or
        // without a move to each page: the copy that starts its spread once every page has moved
        // holds the source spread's transition and rotation, and no other copy holds any.
        for pages in 3..=6usize {
            let spreads = pages / 2 + 1;
            for spread in 0..spreads {
                for at_end in [false, true] {
                    for to in std::iter::once(None).chain((0..=pages).map(Some)) {
                        let mut s = Session::new();
                        s.execute("file.new", &json!({"pages": pages})).unwrap();
                        s.execute("page.transition", &json!({"spread": spread, "kind": "wipe"})).unwrap();
                        s.execute("layout.rotateSpreadView", &json!({"spread": spread, "angle": 90})).unwrap();
                        let d = &s.doc().unwrap().doc;
                        let source = &d.spreads[spread].pages[0];
                        let want = (source.transition, source.view_rotation);
                        let before: Vec<_> = d.pages().map(|(_, _, pg)| pg.id).collect();
                        let mut p = json!({"spread": spread, "atEnd": at_end});
                        if let Some(to) = to {
                            p["to"] = json!(to);
                        }
                        let case = format!("{pages} pages, spread {spread}, atEnd {at_end}, to {to:?}");
                        let done = s.execute("layout.pages.duplicateSpread", &p);
                        assert!(done.is_ok(), "{case}: {done:?}");
                        let d = &s.doc().unwrap().doc;
                        for sp in &d.spreads {
                            for (pi, pg) in sp.pages.iter().enumerate().filter(|(_, pg)| !before.contains(&pg.id)) {
                                let got = (pg.transition, pg.view_rotation);
                                if pi == 0 {
                                    assert_eq!(got, want, "{case}: a copy that starts its spread");
                                } else {
                                    assert_eq!(got, (None, 0), "{case}: a copy that does not start its spread");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_copy_of_a_hidden_spread_is_hidden_and_keeps_its_objects() {
        // Facing: [1] [2 3] [4] or [1] [2 3] [4 5]: the copies follow the spread, start at or join the last one, or move
        // before a page, also into the middle of a visible spread.
        for pages in [4, 5] {
            for hidden in 0..3 {
                for p in [
                    json!({"spread": hidden}),
                    json!({"spread": hidden, "atEnd": true}),
                    json!({"spread": hidden, "to": 0}),
                    json!({"spread": hidden, "to": 2}),
                    json!({"spread": hidden, "to": pages}),
                    json!({"spreads": [hidden, (hidden + 1) % 3]}),
                    json!({"spreads": [(hidden + 1) % 3, hidden], "atEnd": true}),
                ] {
                    let case = format!("{pages} pages, {p}");
                    let mut s = Session::new();
                    s.execute("file.new", &json!({"pages": pages, "facingPages": true})).unwrap();
                    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
                    let layer = d.default_layer();
                    let at = d.spreads[hidden].pages[0].bounds();
                    let rect = Rect::new(at.x0 + 72.0, 72.0, at.x0 + 172.0, 172.0);
                    d.add_text_frame(SpreadRef::Doc(hidden), rect, layer, "Birch", designcraft_doc::ParaFormat::default()).unwrap();
                    Arc::make_mut(&mut d.spreads[hidden]).hidden = true;
                    let ids = |d: &Document| d.pages().map(|(_, _, pg)| pg.id).collect::<Vec<_>>();
                    let (before, was_hidden) = (ids(d), d.hidden_pages().len());
                    let hidden_ids: Vec<_> = d.hidden_pages().into_iter().map(|i| before[i]).collect();

                    s.execute("layout.pages.duplicateSpread", &p).unwrap();
                    let d = &s.doc().unwrap().doc;
                    let after = ids(d);
                    let now_hidden: Vec<_> = d.hidden_pages().into_iter().map(|i| after[i]).collect();
                    assert!(hidden_ids.iter().all(|id| now_hidden.contains(id)), "{case}: the spread itself stays hidden");
                    assert_eq!(now_hidden.len(), 2 * was_hidden, "{case}: its copies are hidden, and nothing else");
                    let on: Vec<_> = d
                        .spreads
                        .iter()
                        .flat_map(|sp| sp.items.iter().map(|it| sp.pages[sp.page_at_x(it.bounds().center().x).unwrap()].id))
                        .collect();
                    assert_eq!(on.len(), 2, "{case}");
                    assert!(on.iter().all(|id| now_hidden.contains(id)), "{case}: the copied object is on a hidden copy");
                    assert_eq!(on.iter().filter(|id| before.contains(id)).count(), 1, "{case}: one object on the page, one on its copy");
                }
            }
        }
    }

    #[test]
    fn doc_state_shares_and_bounds_removed_page_tracking() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
        let mut doc_a = (*s.doc().unwrap().doc).clone();
        doc_a.insert_pages(Some(0), 600, None).unwrap();
        let mut doc_b = doc_a.clone();
        doc_b.insert_pages(Some(600), 600, None).unwrap();
        doc_b.delete_pages(&(1..=600).collect::<Vec<_>>()).unwrap();

        let st = s.doc_mut().unwrap();
        st.record_removed_pages(&doc_a);
        assert_eq!(st.page_removed_at.len(), 600);
        assert_eq!(st.page_removed_floor, 0);
        let snap = st.clone_without_history();
        assert!(std::sync::Arc::ptr_eq(&st.page_removed_at, &snap.page_removed_at));

        st.record_removed_pages(&doc_b);
        assert!(st.page_removed_at.len() <= 1024);
        assert_eq!(st.page_removed_at.len(), 600);
        assert_eq!(st.page_removed_floor, 1);

        let mut huge = (*st.doc).clone();
        huge.insert_pages(Some(0), 1100, None).unwrap();
        st.record_removed_pages(&huge);
        assert!(st.page_removed_at.is_empty());
        assert_eq!(st.page_removed_floor, 3);
    }
}
