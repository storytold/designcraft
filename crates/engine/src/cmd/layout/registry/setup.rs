//! Margins and columns, column guides, Document Setup and Adjust Layout.

use super::super::adjust::{FontBasis, LayoutSnapshot, adjust_layout, adjust_options, adjusts_layout, parse_bool_param, with_report};
use super::super::margins::{column_guides_unlocked, move_column_guide, scale_columns, set_margins_columns};
use super::super::pages::{document_setup, resize_spread_pages};
use super::super::parents::parent_spread_index;
use super::super::sections::start_number;
use super::super::{CommandSpec, Margins, Result, Value, bad, cmd, has_doc};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "layout.marginsAndColumns",
            "Margins and Columns…",
            ["Layout"],
            None,
            "{pages?: [index] (default all), margins?: number|{top,bottom,inside,outside}, columns?, gutter?, adjustLayout?: bool (objects and ruler guides follow the margins and columns; default false), adjustFontSize?: bool (text follows the margin box), fontSizeLimits?: bool, minFontSize?: pt, maxFontSize?: pt, adjustLockedContent?: bool (as for layout.adjust), parent? (a parent's prefix, label or index)} → {adjusted? (as for layout.adjust)} — document pages take these as their own margins; with `parent` the parent's pages change instead (`pages` then indexes them), and so do the document pages without their own",
            has_doc,
            |s, p| {
                const ID: &str = "layout.marginsAndColumns";
                let pages: Option<Vec<usize>> =
                    p.get("pages").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(|v| v as usize).collect());
                let parent = match p.get("parent") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(parent_spread_index(&s.doc()?.doc, v).ok_or_else(|| bad(ID, "no such parent"))?),
                };
                let p = p.clone();
                let adjusts = adjusts_layout(ID, &p)?;
                let opts = adjust_options(ID, &p, FontBasis::MarginBox)?;
                s.edit(|d, _| {
                    let before = adjusts.then(|| LayoutSnapshot::take(d));
                    if let Some(pi) = parent {
                        let n = d.parents.get(pi).map_or(0, |sp| sp.pages.len());
                        let sp = d.parents.get_mut(pi).map(std::sync::Arc::make_mut);
                        if let Some(sp) = sp {
                            for qi in pages.clone().unwrap_or_else(|| (0..n).collect()) {
                                if let Some(pg) = sp.pages.get_mut(qi) {
                                    set_margins_columns(pg, &p);
                                }
                            }
                        }
                        d.sync_parent_margins();
                    } else {
                        let all: Vec<usize> = pages.clone().unwrap_or_else(|| (0..d.page_count()).collect());
                        for abs in all {
                            let Some((si, pi)) = d.page_loc(abs) else { continue };
                            let Some(pg) = d.spreads.get_mut(si).map(std::sync::Arc::make_mut).and_then(|sp| sp.pages.get_mut(pi)) else { continue };
                            set_margins_columns(pg, &p);
                            pg.local_margins = true;
                        }
                    }
                    let adjusted = before.map(|b| adjust_layout(ID, d, &b, &opts)).transpose()?;
                    Ok(with_report(Value::Null, adjusted))
                })
            }
        ),
        cmd!(
            "layout.moveColumnGuide",
            "Move Column Guide",
            [],
            None,
            "{spread?, parent? (a parent's prefix, label or index: its spread instead of `spread`), page (index in the spread), gutter (0 = between the first two columns), position (the gutter's new left edge, spread x)} → {positions (each column's left and right edge from the margin box's left edge), left (where the gutter's left edge went, spread x)} — both guides of the gutter move, keeping its width, and stop at the neighbouring guides and the margins; a document page takes the result as its own columns, a parent page passes it to the pages that follow it; refused while column guides are locked",
            column_guides_unlocked,
            move_column_guide
        ),
        cmd!(
            "layout.documentSetup",
            "Document Setup…",
            ["File"],
            Some("Cmd+Alt+P"),
            "{width?, height?, pages?: count, startPage?: n, facingPages?, binding?: leftToRight|rightToLeft, intent?: print|web|mobile, margins?: n | {top, bottom, inside, outside} (every page and parent page), bleed?, slug?: n | [top, bottom, inside, outside], adjustLayout?: bool (objects and ruler guides follow the new page size, margins and bleed; default false: they keep their distance from their page's edge), adjustFontSize?, fontSizeLimits?, minFontSize?, maxFontSize?, adjustLockedContent? (as for layout.adjust)} → the document setup (margins: the first page's), and adjusted? (as for layout.adjust)",
            has_doc,
            |s, p| {
                const ID: &str = "layout.documentSetup";
                let p = p.clone();
                if p.as_object().is_none_or(|o| o.is_empty()) {
                    return Ok(document_setup(&s.doc()?.doc));
                }
                let bleed = parse_edges_param(ID, &p, "bleed")?;
                let slug = parse_edges_param(ID, &p, "slug")?;
                let w = parse_page_dim(ID, &p, "width")?;
                let h = parse_page_dim(ID, &p, "height")?;
                let margins = parse_margins_param(ID, &p)?;
                let intent: Option<designcraft_doc::Intent> = p.get("intent").and_then(|v| serde_json::from_value(v.clone()).ok());
                let pages = p.get("pages").and_then(Value::as_u64).map(|n| n.clamp(1, 9999) as usize);
                let adjusts = adjusts_layout(ID, &p)?;
                let opts = adjust_options(ID, &p, FontBasis::PageSize)?;
                s.edit(|d, _| {
                    let before = adjusts.then(|| LayoutSnapshot::take(d));
                    let owners = d.page_owners();
                    // The pages that shuffle: turning facing pages on or off regroups lone pages, and
                    // in a document whose pages don't shuffle no other page starts to.
                    let shuffled: Option<std::collections::HashSet<designcraft_doc::PageId>> = (p.get("facingPages").is_some()
                        && !d.settings.shuffle_pages)
                        .then(|| d.spreads.iter().filter(|sp| sp.allow_shuffle).flat_map(|sp| sp.pages.iter().map(|pg| pg.id)).collect());
                    if let Some(f) = p.get("facingPages").and_then(Value::as_bool) {
                        d.settings.facing_pages = f;
                        unlock_single_pages(d, f);
                    }
                    if let Some(b) = p.get("binding").and_then(Value::as_str) {
                        d.settings.right_to_left_binding = b == "rightToLeft";
                        d.order_parent_pages();
                    }
                    if let Some(b) = bleed {
                        d.settings.bleed = b;
                    }
                    if let Some(b) = slug {
                        d.settings.slug = b;
                    }
                    if let Some(i) = intent {
                        d.settings.intent = i;
                    }
                    if let Some(n) = p.get("startPage").map(|v| start_number(ID, "startPage", v)).transpose()? {
                        if !d.sections.iter().any(|x| x.start == 0) {
                            d.sections.insert(
                                0,
                                designcraft_doc::Section {
                                    start: 0,
                                    start_number: None,
                                    style: Default::default(),
                                    prefix: String::new(),
                                    marker: String::new(),
                                    include_prefix: false,
                                    layout: None,
                                },
                            );
                        }
                        if let Some(first) = d.sections.iter_mut().find(|x| x.start == 0) {
                            first.start_number = Some(n);
                        }
                    }
                    // Number of Pages: add at the end (with the last page's parent) or remove from the end.
                    if let Some(n) = pages {
                        let have = d.page_count();
                        if n > have {
                            let parent = d.page_loc(have - 1).and_then(|(si, pi)| d.spreads[si].pages[pi].parent);
                            d.insert_pages_owned(&owners, Some(have - 1), n - have, parent)?;
                        } else if n < have {
                            d.delete_pages_owned(&owners, &(n..have).collect::<Vec<_>>())?;
                        }
                    }
                    // A spread that lost pages to the new count may be single now.
                    if p.get("facingPages").and_then(Value::as_bool) == Some(false) {
                        unlock_single_pages(d, false);
                    }
                    // Pages find their spreads at the size their objects were placed at: a page
                    // made narrower first would lose the objects past its new edge to the next one.
                    d.repaginate_owned(&owners);
                    if w.is_some() || h.is_some() {
                        d.settings.page_width = w.unwrap_or(d.settings.page_width);
                        d.settings.page_height = h.unwrap_or(d.settings.page_height);
                        let spreads: Vec<_> = d.spread_refs().collect();
                        for sr in spreads {
                            resize_spread_pages(d, sr, w, h, &owners, before.as_ref());
                        }
                        d.sync_parent_margins();
                    }
                    if let Some(m) = margins {
                        for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                            for pg in &mut std::sync::Arc::make_mut(sp).pages {
                                pg.margins = m;
                            }
                        }
                        // Pages that now match their parent page follow its later changes; local
                        // columns stay local.
                        d.unmark_matching_local_margins();
                        d.sync_parent_margins();
                    }
                    let adjusted = before.map(|b| adjust_layout(ID, d, &b, &opts)).transpose()?;
                    if let Some(shuffled) = shuffled {
                        for sp in d.spreads.iter_mut().filter(|sp| sp.allow_shuffle && !sp.pages.iter().any(|pg| shuffled.contains(&pg.id))) {
                            std::sync::Arc::make_mut(sp).allow_shuffle = false;
                        }
                    }
                    Ok(with_report(document_setup(d), adjusted))
                })
            }
        ),
        cmd!(
            "layout.adjust",
            "Adjust Layout…",
            ["File"],
            Some("Alt+Shift+P"),
            "{width?: pt, height?: pt, autoAdjustMargins?: bool, margins?: n | {top, bottom, inside, outside}, bleed?: n | [top, bottom, inside, outside] (each edge 0–720 pt), adjustFontSize?: bool, fontSizeLimits?: bool (default: on when minFontSize or maxFontSize is sent), minFontSize?: pt (default 6 when limits are on), maxFontSize?: pt (default 324 when limits are on), adjustLockedContent?: bool (locked objects and guides follow too; default false)} — the flags take true or false; objects and ruler guides follow the change: within 3 pt of a page edge, the bleed, a margin, a column or a ruler guide they stay with it, elsewhere they keep their proportional place → the document setup, and adjusted: {pages, moved, resized (objects), scaledText (stories), guidesMoved, keptLocked, keptHidden (objects left alone), pasteboardCleared (moved off a page that reached them)}",
            has_doc,
            |s, p| {
                const ID: &str = "layout.adjust";
                let p = p.clone();
                if p.as_object().is_none_or(|o| o.is_empty()) {
                    return Ok(document_setup(&s.doc()?.doc));
                }
                let w = parse_page_dim(ID, &p, "width")?;
                let h = parse_page_dim(ID, &p, "height")?;
                let bleed = parse_bleed_param(ID, &p)?;
                let margins = parse_margins_param(ID, &p)?;
                let auto_margins = parse_bool_param(ID, &p, "autoAdjustMargins")?.unwrap_or(false);
                let opts = adjust_options(ID, &p, FontBasis::PageSize)?;
                s.edit(|d, _| {
                    let before = LayoutSnapshot::take(d);
                    const PAGE_DIM_TOLERANCE: f64 = 1e-4;
                    let (old_w, old_h) = (d.settings.page_width, d.settings.page_height);
                    let new_w = w.unwrap_or(old_w);
                    let new_h = h.unwrap_or(old_h);
                    let width_changed = w.is_some() && (new_w - old_w).abs() > PAGE_DIM_TOLERANCE;
                    let height_changed = h.is_some() && (new_h - old_h).abs() > PAGE_DIM_TOLERANCE;
                    let size_changed = width_changed || height_changed;
                    let scale_margins = auto_margins && margins.is_none() && size_changed;
                    // Scale each page's margins by its own resize ratio and preserve valid
                    // asymmetric margins (overall fit is validated below).
                    let scaled_margins = |cur: Margins, old_pw: f64, old_ph: f64, pw: f64, ph: f64| {
                        let sx = if old_pw > 1e-6 { pw / old_pw } else { 1.0 };
                        let sy = if old_ph > 1e-6 { ph / old_ph } else { 1.0 };
                        Margins {
                            top: (cur.top * sy).max(0.0),
                            bottom: (cur.bottom * sy).max(0.0),
                            inside: (cur.inside * sx).max(0.0),
                            outside: (cur.outside * sx).max(0.0),
                        }
                    };
                    // Validate every affected page's resulting margin box before mutating the document.
                    if size_changed || margins.is_some() {
                        for pg in d.spreads.iter().chain(d.parents.iter()).flat_map(|sp| &sp.pages) {
                            let pw = if width_changed { new_w } else { pg.width };
                            let ph = if height_changed { new_h } else { pg.height };
                            let m = if let Some(m) = margins {
                                m
                            } else if scale_margins {
                                scaled_margins(pg.margins, pg.width, pg.height, pw, ph)
                            } else {
                                pg.margins
                            };
                            if !m.top.is_finite()
                                || !m.bottom.is_finite()
                                || !m.inside.is_finite()
                                || !m.outside.is_finite()
                                || m.top + m.bottom >= ph - 1e-6
                                || m.inside + m.outside >= pw - 1e-6
                            {
                                return Err(bad(ID, "margins must fit within the page size"));
                            }
                        }
                    }
                    if let Some(b) = bleed {
                        d.settings.bleed = b;
                    }
                    if width_changed {
                        d.settings.page_width = new_w;
                    }
                    if height_changed {
                        d.settings.page_height = new_h;
                    }
                    if size_changed || scale_margins || margins.is_some() {
                        for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
                            let sp = std::sync::Arc::make_mut(sp);
                            for pg in &mut sp.pages {
                                let pw = if width_changed { new_w } else { pg.width };
                                let ph = if height_changed { new_h } else { pg.height };
                                let width_before = pg.margin_rect().width();
                                if let Some(m) = margins {
                                    pg.margins = m;
                                } else if scale_margins {
                                    pg.margins = scaled_margins(pg.margins, pg.width, pg.height, pw, ph);
                                }
                                if width_changed {
                                    pg.width = new_w;
                                }
                                if height_changed {
                                    pg.height = new_h;
                                }
                                scale_columns(pg, width_before);
                            }
                            if size_changed {
                                sp.relayout();
                            }
                        }
                    }
                    if margins.is_some() {
                        d.unmark_matching_local_margins();
                    }
                    if size_changed || margins.is_some() {
                        d.mark_differing_margins_local();
                    }
                    let adjusted = adjust_layout(ID, d, &before, &opts)?;
                    Ok(with_report(document_setup(d), Some(adjusted)))
                })
            }
        ),
    ]
}

/// Parses a 4-edge parameter (`bleed` or `slug`) as a uniform number or `[top, bottom, inside, outside]`.
fn parse_edges_param(id: &str, p: &Value, key: &str) -> Result<Option<[f64; 4]>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 4 => {
            let v: Vec<f64> = a.iter().filter_map(Value::as_f64).filter(|v| v.is_finite()).map(|v| v.max(0.0)).collect();
            if v.len() == 4 { Ok(Some([v[0], v[1], v[2], v[3]])) } else { Err(bad(id, format!("{key}: expected four finite numbers"))) }
        }
        Some(v) => v
            .as_f64()
            .filter(|b| b.is_finite())
            .map(|b| Some([b.max(0.0); 4]))
            .ok_or_else(|| bad(id, format!("{key}: a number or [top, bottom, inside, outside]"))),
    }
}

/// Largest bleed edge `layout.adjust` accepts, in points (the Adjust Layout dialog's limit).
const MAX_ADJUST_BLEED: f64 = 720.0;

/// Parses the `bleed` parameter of `layout.adjust`: each edge must lie within `0..=720` pt rather
/// than being clamped.
fn parse_bleed_param(id: &str, p: &Value) -> Result<Option<[f64; 4]>> {
    let edges = parse_edges_param(id, p, "bleed")?;
    let in_range = |v: &Value| v.as_f64().is_some_and(|x| (0.0..=MAX_ADJUST_BLEED).contains(&x));
    let ok = match p.get("bleed") {
        Some(Value::Array(a)) => a.iter().all(in_range),
        Some(Value::Null) | None => true,
        Some(v) => in_range(v),
    };
    if ok { Ok(edges) } else { Err(bad(id, format!("bleed: each edge 0 to {MAX_ADJUST_BLEED} pt"))) }
}

/// Parses and validates a document `width` or `height` parameter in points.
fn parse_page_dim(id: &str, p: &Value, key: &str) -> Result<Option<f64>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    let x = v.as_f64().filter(|x| *x > 0.0 && *x <= 15552.0).ok_or_else(|| bad(id, format!("{key}: page size out of range (0 < size ≤ 216 in)")))?;
    Ok(Some(x))
}

/// Parses and validates a `margins` parameter (uniform number or `{top, bottom, inside, outside}`).
fn parse_margins_param(id: &str, p: &Value) -> Result<Option<Margins>> {
    let margins: Option<Margins> = match p.get("margins") {
        None => None,
        Some(Value::Number(n)) => n.as_f64().map(Margins::uniform),
        Some(v) => serde_json::from_value(v.clone()).ok(),
    };
    if margins.is_some_and(|m| ![m.top, m.bottom, m.inside, m.outside].iter().all(|v| v.is_finite() && (0.0..=15552.0).contains(v))) {
        return Err(bad(id, "margins: 0 to 216 in"));
    }
    if p.get("margins").is_some() && margins.is_none() {
        return Err(bad(id, "margins: a number or {top, bottom, inside, outside}"));
    }
    Ok(margins)
}

/// Facing pages were turned on or off (`facing`): single-page spreads that don't shuffle do again. Split pages only mean
/// something with facing pages. With them, a page that has its side stays split; one locked without them has none.
fn unlock_single_pages(d: &mut designcraft_doc::Document, facing: bool) {
    let sideless = |sp: &designcraft_doc::Spread| sp.pages.iter().all(|pg| pg.side == designcraft_doc::PageSide::Single);
    for sp in d.spreads.iter_mut().filter(|sp| !sp.allow_shuffle && sp.pages.len() == 1 && (!facing || sideless(sp))) {
        std::sync::Arc::make_mut(sp).allow_shuffle = true;
    }
}
