//! Glyphs panel: every character of a font in a grid; click to insert it at the text cursor. The
//! grid also picks a list's bullet character.

use egui::{Sense, vec2};
use serde_json::json;

use crate::DesignApp;
use crate::theme::Tokens;

const CELL: f32 = 30.0;
/// Characters shown at most (the rest via the search field).
const MAX: usize = 1200;

/// The command that switches the Glyphs panel's sort order: `{sort: "unicode" | "gid" | "cid" | "name"}`.
pub const SORT_COMMAND: &str = "window.glyphsSort";

/// Order of the Glyphs panel's grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GlyphSort {
    /// By Unicode code point (the default).
    #[default]
    Unicode,
    /// By Glyph ID (font glyph order).
    Gid,
    /// By Character ID for CID-keyed fonts (falls back to GID order on non-CID fonts).
    Cid,
    /// Alphabetically by glyph name (PostScript name from `post`/CFF, else Unicode character name).
    Name,
}

impl GlyphSort {
    pub const ALL: [GlyphSort; 4] = [GlyphSort::Unicode, GlyphSort::Gid, GlyphSort::Cid, GlyphSort::Name];

    pub const fn as_str(self) -> &'static str {
        match self {
            GlyphSort::Unicode => "unicode",
            GlyphSort::Gid => "gid",
            GlyphSort::Cid => "cid",
            GlyphSort::Name => "name",
        }
    }

    pub fn from_params(params: &serde_json::Value) -> Option<Self> {
        match params.get("sort").and_then(serde_json::Value::as_str)? {
            "unicode" => Some(GlyphSort::Unicode),
            "gid" => Some(GlyphSort::Gid),
            "cid" => Some(GlyphSort::Cid),
            "name" => Some(GlyphSort::Name),
            _ => None,
        }
    }

    const fn menu_label(self) -> &'static str {
        match self {
            GlyphSort::Unicode => "By Unicode",
            GlyphSort::Gid => "By GID",
            GlyphSort::Cid => "By CID",
            GlyphSort::Name => "By Glyph Name",
        }
    }
}

/// The panel menu's rows: a Sort Glyphs submenu with radio rows for each [`GlyphSort`].
pub fn menu_rows(lang: &str) -> Vec<craft_ui_widgets::menu::PanelRow> {
    use craft_keymap::CommandRef;
    use craft_ui_widgets::menu::PanelRow;
    let items: Vec<PanelRow> =
        GlyphSort::ALL.into_iter().map(|sort| PanelRow::Command(CommandRef::with_params(SORT_COMMAND, json!({ "sort": sort.as_str() })))).collect();
    vec![PanelRow::Submenu(crate::i18n::tr(lang, "Sort Glyphs").into(), items)]
}

/// The command definitions for the framework board, labelled in `lang`.
pub fn sort_defs(lang: &str) -> Vec<craft_keymap::CommandDef> {
    use craft_keymap::{CommandDef, CommandKind, CommandRef, Dispatch, Scope};
    GlyphSort::ALL
        .into_iter()
        .map(|sort| {
            CommandDef::new(
                CommandRef::with_params(SORT_COMMAND, json!({ "sort": sort.as_str() })),
                crate::i18n::tr(lang, sort.menu_label()),
                Scope::app(),
            )
            .with_kind(CommandKind::Radio { group: Some("glyphsSort".into()) })
            .with_dispatch(Dispatch::App)
        })
        .collect()
}

#[derive(Clone, Default)]
struct State {
    family: String,
    style: String,
    query: String,
    recent: Vec<char>,
    /// The character last clicked: the info line shows its name, code point, and GID/CID.
    selected: Option<char>,
}

/// Words of a character name that stay in capitals: acronyms.
const ACRONYMS: [&str; 2] = ["CJK", "APL"];

/// The name of `c` in the Unicode character database, in words ("Latin Small Letter A"); empty when it has none. A word
/// is capitalised after a space or a hyphen; acronyms and code points in a name ("CJK Unified Ideograph-4E00") stay as
/// the database has them.
pub(crate) fn glyph_name(c: char) -> String {
    let Some(name) = unicode_names2::name(c) else { return String::new() };
    let name = name.to_string();
    let mut out = String::with_capacity(name.len());
    for word in name.split_inclusive(['-', ' ']) {
        let (text, sep) = word.split_at(word.trim_end_matches(['-', ' ']).len());
        let keep = ACRONYMS.contains(&text) || text.chars().any(|ch| ch.is_ascii_digit());
        if keep {
            out.push_str(text);
        } else {
            let mut cs = text.chars();
            out.extend(cs.next());
            out.push_str(&cs.as_str().to_lowercase());
        }
        out.push_str(sep);
    }
    out
}

/// "Name — U+0041 · GID 36 [· CID 34] [· ps_name]" for tooltips and the info line. Uses the font's
/// PostScript glyph name as the title when the character has no Unicode name (e.g. PUA).
fn glyph_label(language: &str, c: char, gid: Option<u32>, cid: Option<u16>, ps_name: Option<&str>) -> String {
    let unicode_name = glyph_name(c);
    let ps = ps_name.filter(|s| !s.is_empty());
    let (title, extra_ps) = if !unicode_name.is_empty() {
        (unicode_name, ps)
    } else if let Some(ps) = ps {
        (ps.to_owned(), None)
    } else {
        (String::new(), None)
    };
    let mut out = if title.is_empty() {
        format!("U+{:04X}", u32::from(c))
    } else {
        crate::i18n::tr(language, "{name} — U+{code}").replace("{name}", &title).replace("{code}", &format!("{:04X}", u32::from(c)))
    };
    if let Some(gid) = gid {
        out.push_str(" · ");
        out.push_str(&crate::i18n::tr(language, "GID {gid}").replace("{gid}", &gid.to_string()));
    }
    if let Some(cid) = cid {
        out.push_str(" · ");
        out.push_str(&crate::i18n::tr(language, "CID {cid}").replace("{cid}", &cid.to_string()));
    }
    if let Some(ps) = extra_ps {
        out.push_str(" · ");
        out.push_str(ps);
    }
    out
}

fn glyph_label_for_face(language: &str, face: &designcraft_fonts::FontFace, c: char) -> String {
    let gid = face.covers(c).then(|| face.glyph_for(c));
    let cid = gid.and_then(|g| face.glyph_cid(g));
    let ps = gid.and_then(|g| face.glyph_name(g));
    glyph_label(language, c, gid, cid, ps.as_deref())
}

// Only this panel's style, query and recent action faces. The exported grid and shared family
// chooser remain unchanged and retain their own future SDK migration boundary.
fn panel_style(ui: &mut egui::Ui, language: &str, family: &str, current: &mut String, styles: Vec<String>) {
    use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _};
    use craft_ui_widgets::pickers::Select;

    let label = crate::i18n::tr(language, "Font Style");
    let entries: Vec<_> = styles.into_iter().map(|style| Entry::new(style.clone(), style)).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(80.0, 24.0), Sense::hover());
    let placeholder = current.clone();
    Select::new(label, Bind::bound(current), &entries).id_salt(("glyph_style", family)).placeholder(placeholder).tooltip(label).show_at(ui, rect);
}

fn panel_query(ui: &mut egui::Ui, language: &str, query: &mut String) {
    use craft_theme::ControlSize;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
    use craft_ui_widgets::text::TextField;

    let label = crate::i18n::tr(language, "Search: character or U+code");
    TextField::new(label, Bind::bound(query))
        .keeps_on_escape()
        .limit(None)
        .id_salt("glyph_query")
        .placeholder(label)
        .tooltip(label)
        .size(ControlSize::Sm)
        .sizing(craft_ui_widgets::contract::Sizing::FillWidth)
        .show(ui);
}

fn recent_name(language: &str, c: char) -> String {
    format!("{}: {c} (U+{:04X})", crate::i18n::tr(language, "Insert"), u32::from(c))
}

fn panel_recent(ui: &mut egui::Ui, language: &str, face: &designcraft_fonts::FontFace, target: &Option<String>, c: char) -> bool {
    use craft_theme::ControlSize;
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::contract::{Props as _, Show as _};

    Button::new(recent_name(language, c))
        .painted(c.to_string())
        .tooltip(glyph_label_for_face(language, face, c))
        .id_salt(("glyph_recent", target, c))
        .size(ControlSize::Sm)
        .show(ui)
        .clicked()
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::runtime::env::{Direction, with_env};

    let direction = if crate::i18n::is_rtl(&app.ui.language) { Direction::Rtl } else { Direction::Ltr };
    with_env(ui, |scope| scope.direction = Some(direction), |ui| show_contents(app, ui));
}

/// The panel on the framework: the font and style choosers in a row, the search field, the recently used characters,
/// and the glyph grid in a framework scroll area.
fn show_contents(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::display::{Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::style::TypeRole;

    let target = app.session.active().map(|st| format!("{:?}", (st.uid, st.identity_epoch, &st.selection.text, &st.selection.cells)));
    let id = egui::Id::unique("glyphs_panel");
    let mut st: State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    default_font(app, &mut st);
    let lang = app.ui.language.clone();
    let sort = app.ui.glyphs_sort;
    let (db, scope) = (super::fonts(app), super::font_scope(app));
    let mut insert: Option<char> = None;
    let mut count = 0;
    Stack::new().id_salt("glyphs").fill_width().show(ui, |ui, _| {
        Row::new().id_salt("glyph_font").show(ui, |ui, _| {
            if let Some(f) = super::font_combo(app, ui, "glyph_family", &st.family, egui::vec2(140.0, 24.0)) {
                st.style = f.style.clone().or_else(|| db.styles(&f.family).into_iter().next()).unwrap_or_else(|| "Regular".into());
                st.family = f.family;
            }
            panel_style(ui, &lang, &st.family, &mut st.style, db.styles(&st.family));
        });
        panel_query(ui, &lang, &mut st.query);
        let q = st.query.trim().to_string();
        let face_ref = db.face(&st.family, &st.style);
        if !st.recent.is_empty() {
            Row::new().id_salt("glyph_recent").wrap(true).show(ui, |ui, _| {
                Text::new(crate::i18n::tr(&lang, "Recently Used").to_owned()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                for c in st.recent.clone() {
                    if panel_recent(ui, &lang, &face_ref, &target, c) {
                        insert = Some(c);
                        st.selected = Some(c);
                    }
                }
            });
        }
        let face = FaceQuery { family: &st.family, style: &st.style, query: &q, sort };
        let (picked, shown) = framework_grid(ui, &lang, &db, scope, face, 320.0);
        insert = insert.or(picked);
        count = shown;
        if picked.is_some() {
            st.selected = picked;
        }
        let info = st.selected.map_or_else(
            || crate::i18n::tr(&lang, "Click a glyph to see its name, code point, and GID/CID").to_owned(),
            |c| glyph_label_for_face(&lang, &face_ref, c),
        );
        let info = Text::new(info).role(TypeRole::Caption).sizing(Sizing::FillWidth).show(ui);
        // A change of the selected glyph is announced.
        ui.ctx().accesskit_node_builder(info.id, |b| b.set_live(egui::accesskit::Live::Polite));
        if sort == GlyphSort::Cid && !face_ref.is_cid_keyed() {
            Text::new(crate::i18n::tr(&lang, "Not a CID-keyed font — showing GID order").to_owned())
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .sizing(Sizing::FillWidth)
                .show(ui);
        }
        Text::new(crate::i18n::tr(&lang, "{count} glyphs — click to insert at the text cursor").replace("{count}", &shown.to_string()))
            .role(TypeRole::Caption)
            .shade(Shade::Muted)
            .sizing(Sizing::FillWidth)
            .show(ui);
    });
    let _ = count;
    // Room under the footer line, so the panel does not end at the window's edge.
    ui.add_space(8.0);
    if let Some(c) = insert {
        match app.run("text.insert", json!({"text": c.to_string(), "raw": true})) {
            Ok(_) => {
                st.recent.retain(|x| *x != c);
                st.recent.insert(0, c);
                st.recent.truncate(12);
            }
            Err(e) => app.status_error("Glyphs", e),
        }
    }
    ui.data_mut(|d| d.insert_temp(id, st));
}

/// The font at the text cursor, until the user chooses another.
fn default_font(app: &mut DesignApp, st: &mut State) {
    if st.family.is_empty() {
        let a = super::text_attrs(app);
        st.family = a
            .as_ref()
            .and_then(|a| a["chars"]["fontFamily"].as_str().map(str::to_string))
            .unwrap_or_else(|| designcraft_fonts::DEFAULT_FAMILY.into());
        st.style = a.as_ref().and_then(|a| a["chars"]["fontStyle"].as_str().map(str::to_string)).unwrap_or_else(|| "Regular".into());
    }
}

/// Compare glyph names by `(is_empty, ascii_lowercase, exact)` without allocating.
fn cmp_glyph_name(a: &str, b: &str) -> std::cmp::Ordering {
    if std::ptr::eq(a.as_ptr(), b.as_ptr()) && a.len() == b.len() {
        return std::cmp::Ordering::Equal;
    }
    a.is_empty()
        .cmp(&b.is_empty())
        .then_with(|| a.bytes().map(|x| x.to_ascii_lowercase()).cmp(b.bytes().map(|x| x.to_ascii_lowercase())))
        .then_with(|| a.cmp(b))
}

/// Characters of `face` matching `query`, ordered by `sort` and capped at [`MAX`].
pub(crate) fn sorted_chars(face: &designcraft_fonts::FontFace, query: &str, sort: GlyphSort) -> Vec<char> {
    let q = query.trim();
    let code = q.strip_prefix("U+").or_else(|| q.strip_prefix("u+")).and_then(|h| u32::from_str_radix(h, 16).ok());
    let q_upper = (!q.is_empty()).then(|| q.to_ascii_uppercase());
    let mut entries: Vec<(char, u32)> = face
        .chars()
        .into_iter()
        .filter(|&(c, _)| {
            !c.is_control() && q_upper.as_ref().is_none_or(|qu| Some(c as u32) == code || q.contains(c) || format!("{:04X}", c as u32).contains(qu))
        })
        .collect();
    match sort {
        GlyphSort::Unicode => {}
        GlyphSort::Gid => entries.sort_unstable_by_key(|&(c, gid)| (gid, c)),
        GlyphSort::Cid => {
            if let Some(cids) = face.glyph_cids() {
                entries.sort_unstable_by_key(|&(c, gid)| {
                    let cid = cids.get(gid as usize).copied().flatten();
                    (cid.is_none(), cid.unwrap_or(u16::MAX), gid, c)
                });
            } else {
                entries.sort_unstable_by_key(|&(c, gid)| (gid, c));
            }
        }
        GlyphSort::Name => {
            use std::borrow::Cow;
            use std::collections::BinaryHeap;

            struct NameKey<'a> {
                name: Cow<'a, str>,
                gid: u32,
                ch: char,
            }
            impl PartialEq for NameKey<'_> {
                fn eq(&self, other: &Self) -> bool {
                    self.cmp(other) == std::cmp::Ordering::Equal
                }
            }
            impl Eq for NameKey<'_> {}
            impl PartialOrd for NameKey<'_> {
                fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
                    Some(self.cmp(other))
                }
            }
            impl Ord for NameKey<'_> {
                fn cmp(&self, other: &Self) -> std::cmp::Ordering {
                    cmp_glyph_name(&self.name, &other.name).then_with(|| (self.gid, self.ch).cmp(&(other.gid, other.ch)))
                }
            }

            let ps_names = face.glyph_names();
            // Keep only the smallest MAX keys in memory so large fonts never retain a full name table.
            let mut heap: BinaryHeap<NameKey<'_>> = BinaryHeap::with_capacity(MAX.min(entries.len()));
            for (ch, gid) in entries {
                let name = match ps_names.get(gid) {
                    Some(ps) => Cow::Borrowed(ps),
                    None => {
                        // Once the heap holds MAX named entries, unnamed characters cannot displace them.
                        if heap.len() == MAX && heap.peek().is_some_and(|top| !top.name.is_empty()) && unicode_names2::name(ch).is_none() {
                            continue;
                        }
                        Cow::Owned(glyph_name(ch))
                    }
                };
                let key = NameKey { name, gid, ch };
                if heap.len() < MAX {
                    heap.push(key);
                } else if let Some(mut top) = heap.peek_mut()
                    && key < *top
                {
                    *top = key;
                }
            }
            return heap.into_sorted_vec().into_iter().map(|k| k.ch).collect();
        }
    }
    entries.truncate(MAX);
    entries.into_iter().map(|(c, _)| c).collect()
}

/// What a grid shows: the characters, their columns, and the one texture they are drawn into.
struct GridModel {
    chars: Vec<char>,
    cols: u32,
    tex: egui::TextureHandle,
}

/// The characters of font `family` `style` matching `query`, ordered by `sort`, in as many columns as fit `ui`, and their texture.
fn grid_model(
    ui: &mut egui::Ui,
    db: &designcraft_fonts::ScopedFonts<'_>,
    scope: u32,
    family: &str,
    style: &str,
    query: &str,
    sort: GlyphSort,
) -> GridModel {
    let t = Tokens::get(ui.ctx());
    let face = db.face(family, style);
    let q = query.trim();
    let chars_key = egui::Id::unique(("glyph_chars", face.id(), scope, sort, q));
    let mut chars: Vec<char> = match ui.data(|d| d.get_temp::<std::sync::Arc<Vec<char>>>(chars_key)) {
        Some(cached) => (*cached).clone(),
        None => {
            let computed = sorted_chars(&face, q, sort);
            ui.data_mut(|d| d.insert_temp(chars_key, std::sync::Arc::new(computed.clone())));
            computed
        }
    };
    // The scroll bar floats over the grid's right edge: leave it room.
    let scroll = &ui.spacing().scroll;
    let bar = scroll.bar_inner_margin + scroll.bar_width + scroll.bar_outer_margin;
    let cols = (((ui.available_width() - bar) / CELL).floor() as u32).max(1);
    let ppp = ui.ctx().pixels_per_point();
    let cell_px = (CELL * ppp).round().max(1.0) as u32;
    // The grid is one texture: no more rows than the GPU's largest texture holds (a narrow
    // panel of a large CJK font ran past it).
    let max_rows = (ui.ctx().input(|i| i.max_texture_side) as u32 / cell_px).max(1);
    chars.truncate((max_rows * cols) as usize);
    let ink = t.text_strong;
    let key = egui::Id::unique(("glyph_grid", face.id(), scope, sort, q, cols, cell_px, ink.to_array()));
    let tex: egui::TextureHandle = match ui.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        Some(t) => t,
        None => {
            let img = designcraft_render::glyphs::glyph_grid(db, family, style, &chars, cols, cell_px, ink.to_array());
            let ci = egui::ColorImage::from_rgba_premultiplied([img.width as usize, img.height as usize], &img.pixels);
            let h = crate::widgets::load_texture(ui.ctx(), "glyph_grid", ci, egui::TextureOptions::LINEAR);
            ui.data_mut(|d| d.insert_temp(key, h.clone()));
            h
        }
    };
    GridModel { chars, cols, tex }
}

/// The characters of font `family` `style` in a grid (those matching `query`, a character or
/// U+code, when it isn't empty), at most `max_height` tall and scrolling: the character clicked,
/// and how many are shown.
pub fn grid(
    ui: &mut egui::Ui,
    language: &str,
    db: &designcraft_fonts::ScopedFonts<'_>,
    scope: u32,
    face: FaceQuery<'_>,
    max_height: f32,
) -> (Option<char>, usize) {
    let FaceQuery { family, style, query, sort } = face;
    let t = Tokens::get(ui.ctx());
    let font_face = db.face(family, style);
    let GridModel { chars, cols, tex } = grid_model(ui, db, scope, family, style, query, sort);
    let rows = (chars.len() as u32).div_ceil(cols);
    let mut picked = None;
    egui::ScrollArea::vertical().id_salt(("glyph_scroll", family, style)).max_height(max_height).show(ui, |ui| {
        let size = vec2(cols as f32 * CELL, rows as f32 * CELL);
        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
        ui.painter().rect_filled(r, 0.0, t.input);
        ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        for c in 1..cols {
            let x = r.min.x + c as f32 * CELL;
            ui.painter().line_segment([egui::pos2(x, r.min.y), egui::pos2(x, r.max.y)], egui::Stroke::new(1.0, t.border));
        }
        for row in 1..rows {
            let y = r.min.y + row as f32 * CELL;
            ui.painter().line_segment([egui::pos2(r.min.x, y), egui::pos2(r.max.x, y)], egui::Stroke::new(1.0, t.border));
        }
        let cell_at = |p: egui::Pos2| {
            let (cx, cy) = (((p.x - r.min.x) / CELL) as u32, ((p.y - r.min.y) / CELL) as u32);
            chars.get((cy * cols + cx.min(cols - 1)) as usize).copied()
        };
        if let Some(p) = resp.hover_pos()
            && let Some(c) = cell_at(p)
        {
            let (cx, cy) = (((p.x - r.min.x) / CELL).floor(), ((p.y - r.min.y) / CELL).floor());
            let cr = egui::Rect::from_min_size(r.min + vec2(cx * CELL, cy * CELL), vec2(CELL, CELL));
            ui.painter().rect_stroke(cr, 0.0, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            resp.clone().on_hover_text(glyph_label_for_face(language, &font_face, c));
        }
        if resp.clicked()
            && let Some(c) = resp.interact_pointer_pos().and_then(cell_at)
        {
            picked = Some(c);
        }
    });
    (picked, chars.len())
}

/// The face a glyph grid shows, the characters it keeps, and their sort order.
#[derive(Clone, Copy)]
pub struct FaceQuery<'a> {
    family: &'a str,
    style: &'a str,
    query: &'a str,
    sort: GlyphSort,
}

/// The same grid as a framework component in a framework scroll area, for the panels that show the framework: the
/// character clicked, and how many are shown. The Bullets page of the paragraph style dialog uses it too.
pub(crate) fn framework_grid(
    ui: &mut egui::Ui,
    language: &str,
    db: &designcraft_fonts::ScopedFonts<'_>,
    scope: u32,
    face: FaceQuery<'_>,
    max_height: f32,
) -> (Option<char>, usize) {
    use craft_ui_widgets::contract::{Props as _, Scroll, Show as _, ShowContainer as _};
    use craft_ui_widgets::layout_components::Stack;

    let FaceQuery { family, style, query, sort } = face;
    let font_face = db.face(family, style);
    let GridModel { chars, cols, tex } = grid_model(ui, db, scope, family, style, query, sort);
    let count = chars.len();
    let height = ((count as u32).div_ceil(cols) as f32 * CELL).min(max_height);
    let mut picked = None;
    Stack::new().id_salt(("glyph_scroll", family, style)).fill_width().scroll(Scroll::vertical()).room_height(height).show(ui, |ui, _| {
        let out = glyph_grid::GlyphGrid::new(crate::i18n::tr(language, "Glyphs").to_owned(), chars.clone(), cols, tex.clone())
            .id_salt(("glyph_grid", sort))
            .show(ui);
        if let Some(c) = out.hovered {
            out.response.clone().on_hover_text(glyph_label_for_face(language, &font_face, c));
        }
        picked = picked.or(out.picked);
    });
    (picked, count)
}

/// The glyph grid as a framework component: the characters of a face in one texture with cell borders, a hovered cell
/// outlined, and the character of the cell clicked as its output. It has no keyboard handling, as the native grid
/// has none.
pub(crate) mod glyph_grid {
    use super::CELL;
    use craft_behavior::{Metrics, PressPhase, Sense};
    use craft_ui_widgets::contract::{Common, Component, Cx, Input, MeasureCx, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role};
    use craft_ui_widgets::runtime::env::Label;
    use craft_ui_widgets::runtime::focus::KeyUse;
    use craft_ui_widgets::style::{ComponentStyle, StyleCx};
    use egui::{Rect, Vec2, pos2, vec2};

    const AREA: craft_behavior::PartKey = craft_behavior::PartKey::new("glyphs");

    /// The look of the grid: no surface of its own, the painting is the grid's.
    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct GlyphGridStyle;

    impl ComponentStyle for GlyphGridStyle {
        fn metrics(&self) -> Metrics {
            Metrics::new()
        }
    }

    /// What the grid reports: its response and the character clicked in this pass.
    #[derive(Debug)]
    pub(crate) struct GlyphGridOutput {
        pub(crate) response: egui::Response,
        pub(crate) picked: Option<char>,
        /// The character under the pointer.
        pub(crate) hovered: Option<char>,
    }

    impl Outcome for GlyphGridOutput {
        type Value = NoValue;

        fn response(&self) -> &egui::Response {
            &self.response
        }
    }

    /// The characters of a face in a grid of `cols` columns, drawn from `texture`.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(content_painter)]
    pub(crate) struct GlyphGrid {
        #[common]
        common: Common,
        chars: Vec<char>,
        cols: u32,
        texture: egui::TextureHandle,
        picked: Option<char>,
    }

    impl GlyphGrid {
        /// A grid named `label` over `chars` in `cols` columns.
        pub(crate) fn new(label: impl Into<Label>, chars: Vec<char>, cols: u32, texture: egui::TextureHandle) -> Self {
            GlyphGrid { common: Common::new(), chars, cols: cols.max(1), texture, picked: None }.label(label)
        }

        fn rows(&self) -> u32 {
            (self.chars.len() as u32).div_ceil(self.cols)
        }

        /// The character at the point `p` of a grid at `rect`.
        fn cell_at(&self, rect: Rect, p: egui::Pos2) -> Option<char> {
            if !rect.contains(p) {
                return None;
            }
            let (cx, cy) = (((p.x - rect.min.x) / CELL) as u32, ((p.y - rect.min.y) / CELL) as u32);
            self.chars.get((cy * self.cols + cx.min(self.cols - 1)) as usize).copied()
        }
    }

    impl Component for GlyphGrid {
        const ROLE: Role = Role::GROUP;
        const OVERLAYS: bool = false;
        const KEYS: KeyUse = KeyUse::of(Input::Pointer);
        type Style = GlyphGridStyle;
        type Output = GlyphGridOutput;

        fn style(_: &StyleCx<'_>, _: GlyphGridStyleKey) -> GlyphGridStyle {
            GlyphGridStyle
        }

        fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
            vec2(self.cols as f32 * CELL, self.rows() as f32 * CELL)
        }

        fn sense(&self) -> Sense {
            Sense::HOVER
        }

        fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
            cx.part(AREA, rect).sense(Sense::CLICK);
        }

        /// A click on a cell picks its character.
        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            if let PressPhase::Release { start, click: true, .. } = cx.part(AREA).press.phase {
                self.picked = self.cell_at(cx.rect, start.origin);
            }
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let t = crate::theme::Tokens::get(&cx.ctx);
            let content = ui.content_painter(cx);
            let p = &content.painter;
            let r = cx.rect;
            p.rect_filled(r, 0.0, t.input);
            p.image(self.texture.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
            let stroke = egui::Stroke::new(1.0, t.border);
            for c in 1..self.cols {
                let x = r.min.x + c as f32 * CELL;
                p.line_segment([pos2(x, r.min.y), pos2(x, r.max.y)], stroke);
            }
            for row in 1..self.rows() {
                let y = r.min.y + row as f32 * CELL;
                p.line_segment([pos2(r.min.x, y), pos2(r.max.x, y)], stroke);
            }
            if let Some(pos) = cx.ctx.input(|i| i.pointer.hover_pos())
                && self.cell_at(r, pos).is_some()
            {
                let (cx_, cy_) = (((pos.x - r.min.x) / CELL).floor(), ((pos.y - r.min.y) / CELL).floor());
                let cell = Rect::from_min_size(r.min + vec2(cx_ * CELL, cy_ * CELL), vec2(CELL, CELL));
                p.rect_stroke(cell, 0.0, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            }
        }

        fn finish(self, cx: Cx<'_, Self>) -> GlyphGridOutput {
            let hovered = cx.ctx.input(|i| i.pointer.hover_pos()).and_then(|p| self.cell_at(cx.rect, p));
            GlyphGridOutput { response: cx.response.clone(), picked: self.picked, hovered }
        }
    }
}

/// Whether `id` is the glyph grid's texture. Icons and other images are textured meshes too.
#[cfg(test)]
fn is_glyph_grid(ctx: &egui::Context, id: egui::TextureId) -> bool {
    ctx.tex_manager().read().meta(id).is_some_and(|m| m.name == "glyph_grid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_leaves_room_for_the_scroll_bar() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let ctx = crate::test_window::context();
        crate::theme::install_fonts(&ctx, "");
        crate::theme::apply(&ctx, &Tokens::for_brightness(crate::theme::Brightness::MediumDark));
        let scroll = ctx.global_style().spacing.scroll;
        let bar = scroll.bar_inner_margin + scroll.bar_width + scroll.bar_outer_margin;
        for width in [236.0, 256.0, 300.0, 333.0] {
            let mut panel = egui::Rect::NOTHING;
            let mut grid = None;
            for _ in 0..2 {
                // The app raises the texture limit for the grid (see `test_window`).
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 700.0))),
                    max_texture_side: Some(8192),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    ui.allocate_ui(vec2(width, 650.0), |ui| {
                        ui.set_width(width);
                        panel = ui.max_rect();
                        show(&mut app, ui);
                    });
                });
                out.textures_delta.clear();
                grid = out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Mesh(m) if super::is_glyph_grid(&ctx, m.texture_id) => Some(m.calc_bounds()),
                    _ => None,
                });
            }
            let grid = grid.expect("the glyph grid is drawn");
            assert!(grid.right() <= panel.right() - bar + 0.5, "{width}: the grid {grid:?} runs under the scroll bar of {panel:?}");
            assert!(grid.right() > panel.right() - bar - CELL, "{width}: no column is left out ({grid:?})");
        }
    }

    #[test]
    fn sorted_chars_distinguishes_unicode_gid_cid_and_glyph_name_orders() {
        use designcraft_fonts::testing::{font_mapping, with_cid_cff, with_name_cff};

        // Pick three source glyphs whose GIDs in the font_mapping base (Source Sans 3) are
        // strictly increasing, then map characters in a different Unicode order so Unicode != GID
        // != CID != Glyph Name.
        let probe_db = designcraft_fonts::FontDb::with_font_dirs(vec![]);
        probe_db.add_font(font_mapping("SortProbe", &[('A', 'A'), ('B', 'B'), ('C', 'C')]).unwrap());
        let ss3 = probe_db.face("SortProbe", "Regular");
        let (g_low, g_mid, g_high) = (ss3.glyph_for('A'), ss3.glyph_for('B'), ss3.glyph_for('C'));
        assert!(g_low < g_mid && g_mid < g_high, "synthetic base GIDs are increasing");

        // Unicode order: 'a' < 'b' < 'c'
        // GID order:     'c' (g_low) < 'a' (g_mid) < 'b' (g_high)
        let mapping = [('a', 'B'), ('b', 'C'), ('c', 'A')];
        let name_bytes = with_name_cff(
            &font_mapping("SortNameTest", &mapping).unwrap(),
            // Name order: 'b' ("alpha") < 'c' ("middle") < 'a' ("zeta")
            &[(g_low as u16, "middle"), (g_mid as u16, "zeta"), (g_high as u16, "alpha")],
        )
        .unwrap();
        let db = designcraft_fonts::FontDb::with_font_dirs(vec![]);
        db.add_font(name_bytes);
        let name_face = db.face("SortNameTest", "Regular");
        assert_eq!(sorted_chars(&name_face, "", GlyphSort::Unicode), vec!['a', 'b', 'c']);
        assert_eq!(sorted_chars(&name_face, "", GlyphSort::Gid), vec!['c', 'a', 'b']);
        assert_eq!(sorted_chars(&name_face, "", GlyphSort::Name), vec!['b', 'c', 'a']);
        // Non-CID font falls back to GID order when CID sort is requested.
        assert_eq!(sorted_chars(&name_face, "", GlyphSort::Cid), vec!['c', 'a', 'b']);

        // CID-keyed font: CID order 'a' (100) < 'b' (200) < 'c' (300) differs from GID ('c', 'a', 'b').
        let cid_bytes =
            with_cid_cff(&font_mapping("SortCidTest", &mapping).unwrap(), &[(g_low as u16, 300), (g_mid as u16, 100), (g_high as u16, 200)]).unwrap();
        db.add_font(cid_bytes);
        let cid_face = db.face("SortCidTest", "Regular");
        assert!(cid_face.is_cid_keyed());
        assert_eq!(sorted_chars(&cid_face, "", GlyphSort::Unicode), vec!['a', 'b', 'c']);
        assert_eq!(sorted_chars(&cid_face, "", GlyphSort::Gid), vec!['c', 'a', 'b']);
        assert_eq!(sorted_chars(&cid_face, "", GlyphSort::Cid), vec!['a', 'b', 'c']);

        // GID and CID appear in glyph_label_for_face; PostScript names appear on named fonts.
        let named_label = glyph_label_for_face("", &name_face, 'b');
        assert!(named_label.contains(&format!("GID {g_high}")), "missing GID in {named_label}");
        assert!(named_label.contains("alpha"), "missing glyph name in {named_label}");
        assert!(!named_label.contains("CID"), "non-CID font must not show CID: {named_label}");

        let cid_label = glyph_label_for_face("", &cid_face, 'c');
        assert!(cid_label.contains(&format!("GID {g_low}")), "missing GID in {cid_label}");
        assert!(cid_label.contains("CID 300"), "missing CID in {cid_label}");
    }

    #[test]
    fn bounded_name_sort_matches_full_sort_above_max() {
        use designcraft_fonts::testing::font_mapping;

        // Build > MAX chars sharing two GIDs ("Z" for early code points, "A" for late code points)
        // so the heap must evict early entries and place late-code-point "A" glyphs first.
        let mut mapping: Vec<(char, char)> = Vec::with_capacity(MAX + 20);
        for i in 0..(MAX + 10) {
            let c = char::from_u32(0xE000 + i as u32).unwrap();
            mapping.push((c, 'Z'));
        }
        let early_names: Vec<char> = (0..10).map(|i| char::from_u32(0xF000 + i as u32).unwrap()).collect();
        for &c in &early_names {
            mapping.push((c, 'A'));
        }
        let db = designcraft_fonts::FontDb::with_font_dirs(vec![]);
        db.add_font(font_mapping("BoundedNameTest", &mapping).unwrap());
        let face = db.face("BoundedNameTest", "Regular");
        let got = sorted_chars(&face, "", GlyphSort::Name);
        assert_eq!(got.len(), MAX);
        assert_eq!(&got[..early_names.len()], early_names.as_slice(), "late code points with earlier glyph names must sort first");

        // Verify the bounded heap agrees exactly with a reference full sort on the bundled face.
        let bundled = designcraft_fonts::FontDb::global().face(designcraft_fonts::DEFAULT_FAMILY, "Regular");
        let mut reference: Vec<(bool, String, String, u32, char)> = bundled
            .chars()
            .into_iter()
            .filter(|&(c, _)| !c.is_control())
            .map(|(c, gid)| {
                let name = bundled.glyph_name(gid).unwrap_or_else(|| glyph_name(c));
                let lower = name.to_ascii_lowercase();
                (name.is_empty(), lower, name, gid, c)
            })
            .collect();
        reference.sort_unstable();
        let expected: Vec<char> = reference.into_iter().take(MAX).map(|(_, _, _, _, c)| c).collect();
        assert_eq!(sorted_chars(&bundled, "", GlyphSort::Name), expected);
    }

    #[test]
    fn glyphs_sort_command_updates_state_and_rejects_unknown_value() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert_eq!(app.ui.glyphs_sort, GlyphSort::Unicode);
        for (raw, expected) in [("gid", GlyphSort::Gid), ("cid", GlyphSort::Cid), ("name", GlyphSort::Name), ("unicode", GlyphSort::Unicode)] {
            crate::menus::run_ui(&mut app, SORT_COMMAND, &json!({"sort": raw})).unwrap().unwrap();
            assert_eq!(app.ui.glyphs_sort, expected);
        }
        let err = crate::menus::run_ui(&mut app, SORT_COMMAND, &json!({"sort": "bogus"})).unwrap();
        assert!(err.is_err(), "unknown sort mode must be rejected");
        assert_eq!(app.ui.glyphs_sort, GlyphSort::Unicode);
    }
}

#[cfg(test)]
mod framework_actions_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded};
    use egui::{Event, Key, Modifiers, PointerButton, Rect};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use serde_json::Value;
    use std::sync::Arc;

    struct Rig {
        app: DesignApp,
        recorded: Option<Arc<Recorded>>,
        parent: Rect,
    }

    fn text_app() -> (DesignApp, Value, Value) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false})).unwrap();
        let first = app.run("frame.create", json!({"rect": [72,72,372,300], "content": "text", "text": "first row\nsecond row"})).unwrap();
        let other = app.run("frame.create", json!({"rect": [390,72,590,300], "content": "text", "text": "other story"})).unwrap();
        app.run("text.select", json!({"story": first["story"], "anchor": 0, "focus": 0})).unwrap();
        app.run("type.char", json!({"attrs": {"fontFamily": designcraft_fonts::DEFAULT_FAMILY, "fontStyle": "Regular"}})).unwrap();
        let db = designcraft_fonts::FontDb::global();
        let face = db.face(designcraft_fonts::DEFAULT_FAMILY, "Regular");
        assert_eq!(face.family, designcraft_fonts::DEFAULT_FAMILY);
        assert!(!face.is_placeholder());
        for c in ['A', 'B', 'é', '\'', '"', ' '] {
            assert!(face.covers(c), "real fixture requires U+{:04X}", u32::from(c));
        }
        (app, first["story"].clone(), other["story"].clone())
    }

    fn install_arabic_fixture(ctx: &egui::Context, language: &str) {
        #[cfg(target_os = "macos")]
        let family = "Geeza Pro";
        #[cfg(target_os = "windows")]
        let family = "Segoe UI";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let family = "DejaVu Sans";
        let db = designcraft_fonts::FontDb::global();
        assert!(db.has_family(family), "requires already-installed {family}, no install/tofu/locale skip");
        let face = db.face(family, "Regular");
        assert!(face.family.eq_ignore_ascii_case(family) && !face.is_placeholder());
        let keys = [
            "Glyphs",
            "Font Family",
            "Font Style",
            "Recently Used",
            "Insert",
            "Search: character or U+code",
            "{count} glyphs — click to insert at the text cursor",
        ];
        let mut covered = std::collections::BTreeSet::new();
        for key in keys {
            for c in crate::i18n::tr(language, key).chars().filter(|c| designcraft_fonts::is_rtl(*c) || ('\u{0600}'..='\u{06ff}').contains(c)) {
                assert!(face.covers(c), "{family} lacks Glyphs U+{:04X} from {key}", u32::from(c));
                covered.insert(c);
            }
        }
        assert!(!covered.is_empty());
        let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
        let fallback = crate::theme::SystemFont::new("Arab", face.family.clone(), face.data().to_vec(), face.index());
        crate::theme::add_system_fallbacks(&mut definitions, &[fallback], language);
        ctx.set_fonts(definitions);
        eprintln!(
            "Glyphs Arabic fixture: {} {}, face {}, {} bytes, {} actual translated glyphs",
            face.family,
            face.style,
            face.index(),
            face.data().len(),
            covered.len()
        );
    }

    fn harness(mut app: DesignApp) -> Harness<'static, Rig> {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut locale_fonts_ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(900.0, 600.0)).build_ui_state(
            move |ui, rig: &mut Rig| {
                if !locale_fonts_ready {
                    locale_fonts_ready = true;
                    if rig.app.ui.language == "ar" {
                        install_arabic_fixture(ui.ctx(), &rig.app.ui.language);
                        return;
                    }
                }
                let region = ui.scope_id();
                let (_, recorded) = craft_ui_widgets::runtime::inspect::record(ui, region, |ui| show(&mut rig.app, ui));
                rig.parent = ui.min_rect();
                if recorded.is_some() {
                    rig.recorded = recorded;
                }
            },
            Rig { app, recorded: None, parent: Rect::NOTHING },
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 3);
        h
    }

    fn steps(h: &mut Harness<'_, Rig>, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().app.raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }
    fn event(h: &mut Harness<'_, Rig>, event: Event) {
        h.input_mut().events.push(event);
        steps(h, 1);
    }
    fn key_mod(h: &mut Harness<'_, Rig>, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
        steps(h, 2);
    }
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        key_mod(h, key, Modifiers::NONE);
    }
    fn pointer(h: &mut Harness<'_, Rig>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    fn click_at(h: &mut Harness<'_, Rig>, pos: egui::Pos2) {
        pointer(h, pos, true);
        pointer(h, pos, false);
        steps(h, 2);
    }
    fn label(h: &Harness<'_, Rig>, english: &str) -> String {
        crate::i18n::tr(&h.state().app.ui.language, english).to_owned()
    }
    fn panel_state(h: &Harness<'_, Rig>) -> super::State {
        // Observe the actual production state key, never install or alter a fixture state.
        h.ctx.data(|d| d.get_temp(egui::Id::unique("glyphs_panel"))).expect("production show persisted its state")
    }
    fn component(h: &Harness<'_, Rig>, kind: &str, name: &str) -> Element {
        let got: Vec<_> = h
            .state()
            .recorded
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.component == kind && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(name)))
            .cloned()
            .collect();
        if got.len() != 1 {
            eprintln!("complete actual SDK record BEFORE accessibility traversal: {:#?}", h.state().recorded);
        }
        assert_eq!(
            got.len(),
            1,
            "one actual {kind} named {name}: {got:?}; complete actual SDK record: {:#?}; actual accessibility nodes (role, name, focus, optional AccessKit bounds in physical coordinates): {:?}",
            h.state().recorded,
            h.query_all_by(|_| true)
                .map(|node| (node.accesskit_node().role(), node.accesskit_node().label(), node.is_focused(), node.accesskit_node().bounding_box()))
                .collect::<Vec<_>>()
        );
        got[0].clone()
    }
    fn tab_to(h: &mut Harness<'_, Rig>, role: egui::accesskit::Role, name: Option<&str>) {
        let bound = h.query_all_by(|_| true).count();
        for _ in 0..=bound {
            if h.query_by(|n| n.role() == role && name.is_none_or(|name| n.label().as_deref() == Some(name))).is_some_and(|n| n.is_focused()) {
                return;
            }
            key(h, Key::Tab);
        }
        panic!("natural Tab could not reach actual {role:?} {name:?}");
    }
    fn query(h: &mut Harness<'_, Rig>, text: &str) {
        let name = label(h, "Search: character or U+code");
        tab_to(h, egui::accesskit::Role::TextInput, Some(&name));
        key_mod(h, Key::A, Modifiers::COMMAND);
        event(h, Event::Text(text.to_owned()));
        steps(h, 2);
        assert_eq!(panel_state(h).query, text, "query filters live before Enter/blur");
    }
    fn recent_label(h: &Harness<'_, Rig>, c: char) -> String {
        recent_name(&h.state().app.ui.language, c)
    }
    fn recent_at(h: &Harness<'_, Rig>, c: char) -> egui::Pos2 {
        let name = recent_label(h, c);
        let _ = component(h, "Button", &name);
        h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(name.as_str())).rect().center()
    }
    fn recent_click(h: &mut Harness<'_, Rig>, c: char) {
        let pos = recent_at(h, c);
        click_at(h, pos);
    }
    fn recent_key(h: &mut Harness<'_, Rig>, c: char, activation: Key) {
        let name = recent_label(h, c);
        tab_to(h, egui::accesskit::Role::Button, Some(&name));
        key(h, activation);
    }
    fn grid_chars(h: &Harness<'_, Rig>, cols: usize) -> Vec<char> {
        let st = panel_state(h);
        let fonts = super::super::fonts(&h.state().app);
        let face = fonts.face(&st.family, &st.style);
        let q = st.query.trim();
        let code = q.strip_prefix("U+").or_else(|| q.strip_prefix("u+")).and_then(|s| u32::from_str_radix(s, 16).ok());
        // The unchanged renderer's actual FontDb ordering, including its literal/hex union.
        let mut chars: Vec<_> = face.chars().into_iter().map(|(c, _)| c).filter(|c| !c.is_control()).collect();
        chars.sort();
        chars.dedup();
        if !q.is_empty() {
            chars.retain(|c| Some(u32::from(*c)) == code || q.contains(*c) || format!("{:04X}", u32::from(*c)).contains(&q.to_ascii_uppercase()));
        }
        chars.truncate(MAX);
        let cell_px = (CELL * h.ctx.pixels_per_point()).round().max(1.0) as usize;
        let rows = (h.ctx.input(|i| i.max_texture_side) / cell_px).max(1);
        chars.truncate(rows * cols);
        chars
    }
    fn grid_mesh(h: &Harness<'_, Rig>) -> (Rect, Rect) {
        let found: Vec<_> = h
            .output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if super::is_glyph_grid(&h.ctx, mesh.texture_id) => {
                    Some((mesh.calc_bounds(), shape.clip_rect.intersect(h.state().parent)))
                }
                _ => None,
            })
            .collect();
        assert_eq!(found.len(), 1, "actual parent must paint its one glyph atlas, not a test-created surface");
        found[0]
    }
    fn grid_pick_current(h: &mut Harness<'_, Rig>, c: char) {
        let (rect, clip) = grid_mesh(h);
        let cols = (rect.width() / CELL).round() as usize;
        assert!(cols > 0);
        let chars = grid_chars(h, cols);
        assert_eq!((rect.height() / CELL).round() as usize, chars.len().div_ceil(cols));
        let at = chars.iter().position(|&value| value == c).expect("real selected face/query contains the requested glyph");
        let pos = rect.min + vec2((at % cols) as f32 * CELL + CELL * 0.5, (at / cols) as f32 * CELL + CELL * 0.5);
        assert!(clip.contains(pos), "stimulus must hit a visible cell of the real texture: {pos:?}, {rect:?}, {clip:?}");
        click_at(h, pos);
    }
    fn grid_pick(h: &mut Harness<'_, Rig>, c: char) {
        query(h, &format!("U+{:04X}", u32::from(c)));
        grid_pick_current(h, c);
    }
    fn count(h: &Harness<'_, Rig>, expected: usize) {
        let text = label(h, "{count} glyphs — click to insert at the text cursor").replace("{count}", &expected.to_string());
        assert!(
            h.query_by(|n| n.role() == egui::accesskit::Role::Label && n.value().as_deref() == Some(text.as_str())).is_some(),
            "expected complete count footer: {text}"
        );
    }
    fn calls(h: &Harness<'_, Rig>, start: usize) -> Vec<(String, Value)> {
        h.state().app.session.journal[start..].iter().filter(|(id, _)| id == "text.insert").cloned().collect()
    }
    fn raw(c: char) -> (String, Value) {
        ("text.insert".to_owned(), json!({"text":c.to_string(),"raw":true}))
    }
    fn undo_len(h: &Harness<'_, Rig>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }
    fn story(h: &mut Harness<'_, Rig>, sid: &Value) -> String {
        h.state_mut().app.session.execute("story.get", &json!({"story":sid})).unwrap()["text"].as_str().unwrap().to_owned()
    }
    fn select(h: &mut Harness<'_, Rig>, sid: &Value, anchor: usize, focus: usize) {
        h.state_mut().app.run("text.select", json!({"story":sid,"anchor":anchor,"focus":focus})).unwrap();
        steps(h, 2);
    }
    fn undo(h: &mut Harness<'_, Rig>) {
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        steps(h, 2);
    }

    #[test]
    fn installed_default_and_cursor_font_style_pick_cancel_keep_document_and_natural_focus() {
        let (app, _, _) = text_app();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo_len(&h);
        let start = h.state().app.session.journal.len();
        assert_eq!(panel_state(&h).family, designcraft_fonts::DEFAULT_FAMILY);
        assert_eq!(panel_state(&h).style, "Regular");
        let name = label(&h, "Font Style");
        assert!(!component(&h, "Select", &name).facts.unwrap().disabled);
        assert!(
            h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some(name.as_str()))
                .accesskit_node()
                .has_popup()
                .is_some()
        );
        let styles = super::super::fonts(&h.state().app).styles(designcraft_fonts::DEFAULT_FAMILY);
        for desired in ["Bold", "Italic"] {
            let at = styles.iter().position(|s| s == desired).expect("real bundled family supplies the fixture style");
            tab_to(&mut h, egui::accesskit::Role::ComboBox, Some(&name));
            key(&mut h, Key::Space);
            assert!(h.query_by(|n| n.role() == egui::accesskit::Role::ListBox).is_some());
            key(&mut h, Key::Home);
            for _ in 0..at {
                key(&mut h, Key::ArrowDown);
            }
            key(&mut h, Key::Enter);
            assert_eq!(panel_state(&h).style, desired);
            assert!(h.query_by(|n| n.role() == egui::accesskit::Role::ListBox).is_none());
            assert!(
                h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some(name.as_str())).is_focused(),
                "ordinary style edits must not replace the focus identity"
            );
            key(&mut h, Key::Enter);
            key(&mut h, Key::Home);
            key(&mut h, Key::Escape);
            assert_eq!(panel_state(&h).style, desired, "cancel restores the actual picked style");
        }
        assert!(calls(&h, start).is_empty());
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
    }

    #[test]
    fn installed_real_family_pick_preserves_query_and_family_style_fallback_without_document_edits() {
        let (app, _, _) = text_app();
        let mut h = harness(app);
        query(&mut h, "é");
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo_len(&h);
        let start = h.state().app.session.journal.len();
        let family_name = label(&h, "Font Family");
        // The framework family field is a button that opens the Font menu popover; it reports itself as a combo box
        // named "Font Family" with the current family as its value.
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some(family_name.as_str())).rect().center();
        click_at(&mut h, pos);
        // The family menu naturally puts typing in its real search field.
        event(&mut h, Event::Text("Source Sans 3".to_owned()));
        steps(&mut h, 2);
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some("Source Sans 3")).rect().center();
        click_at(&mut h, pos);
        let st = panel_state(&h);
        assert_eq!(st.family, "Source Sans 3");
        assert_eq!(st.style, super::super::fonts(&h.state().app).styles(&st.family).into_iter().next().unwrap_or_else(|| "Regular".into()));
        assert_eq!(st.query, "é");
        assert!(calls(&h, start).is_empty());
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
    }

    #[test]
    fn installed_missing_saved_family_has_real_empty_style_list_without_invented_edit_or_disabled_state() {
        let (mut app, _, _) = text_app();
        let family = "Glyphs Missing Saved Family";
        assert!(super::super::fonts(&app).styles(family).is_empty());
        app.run("type.char", json!({"attrs":{"fontFamily":family,"fontStyle":"Regular"}})).unwrap();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo_len(&h);
        let name = label(&h, "Font Style");
        assert_eq!(panel_state(&h).family, family);
        assert!(!component(&h, "Select", &name).facts.unwrap().disabled, "legacy empty chooser is not a document-edit refusal gate");
        tab_to(&mut h, egui::accesskit::Role::ComboBox, Some(&name));
        key(&mut h, Key::Space);
        key(&mut h, Key::ArrowDown);
        key(&mut h, Key::Enter);
        key(&mut h, Key::Escape);
        assert_eq!(panel_state(&h).style, "Regular");
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
    }

    #[test]
    fn installed_live_literal_unicode_code_and_no_match_queries_preserve_plain_escape_and_history() {
        let (app, sid, other) = text_app();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let first = story(&mut h, &sid);
        let second = story(&mut h, &other);
        let history = undo_len(&h);
        let start = h.state().app.session.journal.len();
        for q in ["é", " U+0041 ", "u+00E9", "0041", "'"] {
            query(&mut h, q);
            let (rect, _) = grid_mesh(&h);
            let chars = grid_chars(&h, (rect.width() / CELL).round() as usize);
            assert!(!chars.is_empty());
            count(&h, chars.len());
            if q.trim() == "U+0041" {
                assert!(
                    chars.contains(&'A') && chars.contains(&'U') && chars.contains(&'+'),
                    "preserve the existing code/literal union, not an exact-code-only rewrite"
                );
            }
            if q == "é" {
                assert_eq!(chars, ['é']);
            }
            if q == "'" {
                assert_eq!(chars, ['\'']);
            }
            let value = panel_state(&h).query;
            key(&mut h, Key::Escape);
            assert_eq!(panel_state(&h).query, value, "plain legacy Escape keeps typed query, never clears/restores it");
            let name = label(&h, "Search: character or U+code");
            assert!(
                !h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some(name.as_str())).is_focused(),
                "plain Escape surrenders the actual field focus"
            );
        }
        let fonts = super::super::fonts(&h.state().app);
        let ui_face = fonts.face("Source Sans 3", "Regular");
        let grid_face = fonts.face(designcraft_fonts::DEFAULT_FAMILY, "Regular");
        assert_eq!(ui_face.family, "Source Sans 3");
        assert!(!ui_face.is_placeholder());
        let absent = ui_face
            .chars()
            .into_iter()
            .map(|(c, _)| c)
            .find(|c| !c.is_ascii() && !c.is_control() && !c.is_whitespace() && !grid_face.covers(*c))
            .expect("real bundled GUI face must supply a character the selected serif face lacks");
        assert!(ui_face.covers(absent) && !grid_face.covers(absent));
        query(&mut h, &absent.to_string());
        count(&h, 0);
        steps(&mut h, 3);
        assert!(calls(&h, start).is_empty());
        assert_eq!(story(&mut h, &sid), first);
        assert_eq!(story(&mut h, &other), second);
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
    }

    #[test]
    fn installed_query_is_unbounded_and_browsing_never_inserts_into_the_editor() {
        let (app, _, _) = text_app();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo_len(&h);
        let start = h.state().app.session.journal.len();
        let long = "A".repeat(1100);
        query(&mut h, &long);
        assert_eq!(panel_state(&h).query.chars().count(), 1100);
        count(&h, 1);
        assert_eq!(grid_chars(&h, 1), ['A']);
        key(&mut h, Key::Escape);
        assert_eq!(panel_state(&h).query, long);
        assert!(calls(&h, start).is_empty());
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
    }

    #[test]
    fn installed_real_atlas_hit_and_recent_pointer_keyboard_keep_exact_raw_replacement_and_undo() {
        let (app, sid, other) = text_app();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo_len(&h);
        let start = h.state().app.session.journal.len();
        grid_pick(&mut h, 'é');
        assert_eq!(calls(&h, start), [raw('é')]);
        assert_eq!(panel_state(&h).recent, ['é']);
        assert_eq!(story(&mut h, &sid), "éfirst row\nsecond row");
        assert_eq!(undo_len(&h), history + 1);
        undo(&mut h);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        assert_eq!(panel_state(&h).recent, ['é'], "document Undo must not pretend to undo the panel MRU");
        for activation in [None, Some(Key::Space), Some(Key::Enter)] {
            select(&mut h, &sid, 0, 5);
            let before = h.state().app.session.active().unwrap().doc.clone();
            let history = undo_len(&h);
            let other_before = story(&mut h, &other);
            let start = h.state().app.session.journal.len();
            if let Some(key) = activation {
                recent_key(&mut h, 'é', key);
            } else {
                recent_click(&mut h, 'é');
            }
            assert_eq!(calls(&h, start), [raw('é')]);
            assert_eq!(story(&mut h, &sid), "é row\nsecond row");
            let text = h.state().app.session.active().unwrap().selection.text.unwrap();
            assert_eq!((text.anchor, text.focus), (2, 2));
            assert_eq!(story(&mut h, &other), other_before);
            assert_eq!(undo_len(&h), history + 1);
            steps(&mut h, 3);
            assert_eq!(calls(&h, start).len(), 1);
            undo(&mut h);
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        }
    }

    #[test]
    fn installed_literal_quote_and_space_actions_bypass_smart_quotes_and_autocorrect() {
        for c in ['\'', '"', ' '] {
            let (mut app, sid, other) = text_app();
            app.run("prefs.set", json!({"typographersQuotes":true,"autocorrect":true,"autocorrectList":[["first","corrected"]]})).unwrap();
            if c == ' ' {
                app.run("text.select", json!({"story":sid,"anchor":5,"focus":5})).unwrap();
            }
            let mut h = harness(app);
            let before = h.state().app.session.active().unwrap().doc.clone();
            let history = undo_len(&h);
            let start = h.state().app.session.journal.len();
            grid_pick(&mut h, c);
            assert_eq!(calls(&h, start), [raw(c)]);
            let expected = if c == ' ' { "first  row\nsecond row".to_owned() } else { format!("{c}first row\nsecond row") };
            assert_eq!(story(&mut h, &sid), expected);
            assert_eq!(story(&mut h, &other), "other story");
            assert_eq!(undo_len(&h), history + 1);
            undo(&mut h);
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
            let start = h.state().app.session.journal.len();
            recent_click(&mut h, c);
            assert_eq!(calls(&h, start), [raw(c)]);
            assert_eq!(story(&mut h, &sid), expected);
        }
    }

    #[test]
    fn installed_success_only_recent_dedup_order_cap_and_real_refusal_preserve_history() {
        let (app, sid, _) = text_app();
        let mut h = harness(app);
        let start = h.state().app.session.journal.len();
        for c in 'A'..='M' {
            grid_pick(&mut h, c);
        }
        assert_eq!(calls(&h, start), ('A'..='M').map(raw).collect::<Vec<_>>());
        let expected: Vec<_> = ('B'..='M').rev().collect();
        assert_eq!(panel_state(&h).recent, expected);
        recent_key(&mut h, 'D', Key::Space);
        let mut reordered = expected.clone();
        reordered.retain(|&c| c != 'D');
        reordered.insert(0, 'D');
        assert_eq!(panel_state(&h).recent, reordered);
        assert_eq!(calls(&h, start).len(), 14);
        h.state_mut().app.run("selection.set", json!({"ids":[]})).unwrap();
        steps(&mut h, 2);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let history = undo_len(&h);
        let text = story(&mut h, &sid);
        let start = h.state().app.session.journal.len();
        recent_click(&mut h, 'B');
        assert!(calls(&h, start).is_empty(), "real refusal is not a successful journal insertion");
        assert!(h.state().app.ui.status.contains("insertion point"));
        assert_eq!(panel_state(&h).recent, reordered);
        assert_eq!(story(&mut h, &sid), text);
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        select(&mut h, &sid, 0, 0);
        recent_click(&mut h, 'B');
        assert_eq!(calls(&h, start), [raw('B')]);
        assert_eq!(panel_state(&h).recent[0], 'B');
    }

    #[test]
    fn installed_held_recent_cancels_other_story_range_cell_document_and_absence_with_fresh_recovery() {
        for transition in ["range", "story", "cell", "document", "absent"] {
            let (mut app, sid, other) = text_app();
            let table = if transition == "cell" { Some(app.run("table.insert", json!({"rows":1,"cols":2})).unwrap()["table"].clone()) } else { None };
            let mut h = harness(app);
            grid_pick(&mut h, 'A');
            assert_eq!(panel_state(&h).recent, ['A']);
            let pos = recent_at(&h, 'A');
            pointer(&mut h, pos, true);
            match transition {
                "range" => {
                    h.state_mut().app.run("text.select", json!({"story":sid,"anchor":2,"focus":5})).unwrap();
                }
                "story" => {
                    h.state_mut().app.run("text.select", json!({"story":other,"anchor":1,"focus":3})).unwrap();
                }
                "cell" => {
                    h.state_mut().app.run("table.select", json!({"story":sid,"table":table,"row":0,"col":1,"what":"cell"})).unwrap();
                    assert_eq!(h.state().app.session.active().unwrap().selection.text.unwrap().cell.unwrap().col, 1);
                }
                "document" => {
                    h.state_mut().app.run("file.new", json!({"pages":1})).unwrap();
                    let frame = h.state_mut().app.run("frame.create", json!({"rect":[72,72,372,300],"content":"text","text":"new story"})).unwrap();
                    h.state_mut().app.run("text.select", json!({"story":frame["story"],"anchor":0,"focus":0})).unwrap();
                }
                "absent" => {
                    h.state_mut().app.run("selection.set", json!({"ids":[]})).unwrap();
                }
                _ => panic!("unknown case {transition:?}"),
            }
            steps(&mut h, 2);
            let before = h.state().app.session.active().unwrap().doc.clone();
            let original = h.state().app.session.documents()[0].doc.clone();
            let history = undo_len(&h);
            let start = h.state().app.session.journal.len();
            let saved_query = panel_state(&h).query;
            pointer(&mut h, pos, false);
            steps(&mut h, 3);
            assert!(calls(&h, start).is_empty(), "held action cancelled across {transition}");
            assert_eq!(undo_len(&h), history);
            assert_eq!(panel_state(&h).recent, ['A']);
            assert_eq!(panel_state(&h).query, saved_query, "target fencing must not reset persistent browser state");
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
            assert!(Arc::ptr_eq(&h.state().app.session.documents()[0].doc, &original));
            if transition == "absent" {
                select(&mut h, &sid, 0, 0);
            }
            let text = h.state().app.session.active().unwrap().selection.text.unwrap();
            let mut expected = before.text_story(text.story, text.cell).unwrap().text.clone();
            expected.replace_range(text.range(), "A");
            recent_click(&mut h, 'A');
            assert_eq!(calls(&h, start), [raw('A')]);
            let active = h.state().app.session.active().unwrap();
            assert_eq!(active.doc.text_story(text.story, text.cell).unwrap().text, expected, "fresh real action reaches the exact new text target");
            assert_eq!(undo_len(&h), history + 1);
            undo(&mut h);
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
            assert!(Arc::ptr_eq(&h.state().app.session.documents()[0].doc, &original));
        }
    }

    #[test]
    fn installed_held_recent_slot_cannot_follow_real_keyboard_mru_reassignment() {
        let (app, sid, _) = text_app();
        let mut h = harness(app);
        grid_pick(&mut h, 'A');
        grid_pick(&mut h, 'B');
        assert_eq!(panel_state(&h).recent, ['B', 'A']);
        let old_name = recent_label(&h, 'B');
        let old_owner = component(&h, "Button", &old_name).id;
        let pos = recent_at(&h, 'B');
        pointer(&mut h, pos, true);
        let start = h.state().app.session.journal.len();
        // A real independent keyboard activation updates the real MRU while the pointer is held.
        // No fixture writes its recent vector or forges a second primary-pointer press.
        recent_key(&mut h, 'A', Key::Space);
        assert_eq!(calls(&h, start), [raw('A')], "establish the real reassignment stimulus before testing the held release");
        assert_eq!(panel_state(&h).recent, ['A', 'B']);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let text = story(&mut h, &sid);
        let history = undo_len(&h);
        assert_ne!(component(&h, "Button", &old_name).id, old_owner, "normal insertion changed the complete text target");
        pointer(&mut h, pos, false);
        steps(&mut h, 3);
        assert_eq!(calls(&h, start), [raw('A')], "release cannot activate the character now occupying the old recent slot");
        assert_eq!(story(&mut h, &sid), text);
        assert_eq!(undo_len(&h), history);
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        recent_click(&mut h, 'B');
        assert_eq!(calls(&h, start), [raw('A'), raw('B')]);
    }

    #[test]
    fn installed_complete_translated_names_and_rtl_keep_real_style_query_and_recent_keyboard_input() {
        for language in ["de", "ar"] {
            let (mut app, sid, _) = text_app();
            app.ui.language = language.to_owned();
            let mut h = harness(app);
            let name = label(&h, "Font Style");
            assert_ne!(name, "Font Style");
            let style = component(&h, "Select", &name);
            assert_eq!(style.facts.as_ref().unwrap().name.as_deref(), Some(name.as_str()));
            assert!(style.stop.is_some());
            let before = h.state().app.session.active().unwrap().doc.clone();
            let history = undo_len(&h);
            let start = h.state().app.session.journal.len();
            tab_to(&mut h, egui::accesskit::Role::ComboBox, Some(&name));
            key(&mut h, Key::Enter);
            key(&mut h, Key::End);
            key(&mut h, Key::Escape);
            assert_eq!(panel_state(&h).style, "Regular");
            query(&mut h, "u+0041");
            assert_eq!(panel_state(&h).query, "u+0041", "RTL must retain logical code order");
            assert!(calls(&h, start).is_empty());
            assert_eq!(undo_len(&h), history);
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
            grid_pick_current(&mut h, 'A');
            assert_eq!(calls(&h, start), [raw('A')]);
            let insert = label(&h, "Insert");
            assert_ne!(insert, "Insert");
            let expected = format!("{insert}: A (U+0041)");
            assert_eq!(component(&h, "Button", &expected).facts.as_ref().unwrap().name.as_deref(), Some(expected.as_str()));
            assert!(!component(&h, "Button", &expected).facts.unwrap().disabled);
            recent_key(&mut h, 'A', Key::Space);
            assert_eq!(calls(&h, start), [raw('A'), raw('A')]);
            assert_eq!(story(&mut h, &sid), "AAfirst row\nsecond row");
        }
    }

    #[test]
    fn installed_default_without_text_and_real_nondefault_cursor_font_initialize_without_edits() {
        for text_cursor in [false, true] {
            let (mut app, _, _) = text_app();
            if text_cursor {
                app.run("type.char", json!({"attrs": {"fontFamily": "Source Sans 3", "fontStyle": "Italic"}})).unwrap();
            } else {
                app.run("selection.set", json!({"ids": []})).unwrap();
            }
            let before = app.session.active().unwrap().doc.clone();
            let history = app.session.active().unwrap().history.undo.len();
            let h = harness(app);
            let st = panel_state(&h);
            assert_eq!(st.family, if text_cursor { "Source Sans 3" } else { designcraft_fonts::DEFAULT_FAMILY });
            assert_eq!(st.style, if text_cursor { "Italic" } else { "Regular" });
            assert_eq!(undo_len(&h), history);
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        }
    }
    // The public plain-field opt-in is an isolated caller trial, not native-parent or visual parity.
    fn sdk_query(h: &Harness<'_, Rig>, expected: &str, focused: bool) -> Element {
        let name = label(h, "Search: character or U+code");
        assert_eq!(panel_state(h).query, expected, "existing persisted query updates live before Enter/blur");
        let field = component(h, "TextField", &name);
        assert!(field.part.is_none(), "inspect the actual field root, never a different part");
        let facts = field.facts.as_ref().unwrap();
        assert_eq!(facts.role, format!("{:?}", egui::accesskit::Role::TextInput));
        assert!(!facts.disabled && facts.interactive);
        assert_eq!(facts.value.as_deref(), Some(expected), "complete SDK literal value");
        let node = h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some(name.as_str()));
        assert_eq!(node.value().as_deref(), Some(expected), "complete actual AccessKit value");
        assert_eq!(node.is_focused(), focused, "actual named field focus at this input boundary");
        let bounds = node.rect();
        assert!(bounds.width() > 0.0 && bounds.height() > 0.0, "real named field bounds remain required");
        assert!(field.rect.contains(bounds.center()), "recorded field must contain its actual AX hit target");
        field
    }
    fn query_target(h: &Harness<'_, Rig>) -> String {
        let st = h.state().app.session.active().unwrap();
        format!("{:?}", (st.uid, st.identity_epoch, &st.selection.text, &st.selection.cells))
    }

    #[test]
    fn installed_plain_sdk_query_keeps_each_live_edit_and_actual_focus_until_escape_then_fresh_refocus() {
        let (mut app, sid, other) = text_app();
        app.run("text.select", json!({"story":sid,"anchor":2,"focus":7})).unwrap();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let target = query_target(&h);
        let history = undo_len(&h);
        let first = story(&mut h, &sid);
        let second = story(&mut h, &other);
        let start = h.state().app.session.journal.len();
        let unchanged = |h: &mut Harness<'_, Rig>| {
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
            assert_eq!(query_target(h), target, "typing a query must not move the actual document/range/cell target");
            assert_eq!(undo_len(h), history);
            assert!(calls(h, start).is_empty());
            assert_eq!(story(h, &sid), first);
            assert_eq!(story(h, &other), second);
        };
        let name = label(&h, "Search: character or U+code");
        let id = sdk_query(&h, "", false).id;
        tab_to(&mut h, egui::accesskit::Role::TextInput, Some(&name));
        assert_eq!(sdk_query(&h, "", true).id, id);
        event(&mut h, Event::Text("al".to_owned()));
        assert_eq!(sdk_query(&h, "al", true).id, id);
        unchanged(&mut h);
        key_mod(&mut h, Key::A, Modifiers::COMMAND);
        assert_eq!(sdk_query(&h, "al", true).id, id);
        unchanged(&mut h);
        key(&mut h, Key::Backspace);
        assert_eq!(sdk_query(&h, "", true).id, id);
        unchanged(&mut h);
        event(&mut h, Event::Text("zz".to_owned()));
        assert_eq!(sdk_query(&h, "zz", true).id, id);
        unchanged(&mut h);
        key(&mut h, Key::Escape);
        assert_eq!(sdk_query(&h, "zz", false).id, id);
        assert_eq!(panel_state(&h).query, "zz", "first Escape keeps the last live query, not the run start");
        unchanged(&mut h);
        tab_to(&mut h, egui::accesskit::Role::TextInput, Some(&name));
        assert_eq!(sdk_query(&h, "zz", true).id, id);
        key_mod(&mut h, Key::A, Modifiers::COMMAND);
        event(&mut h, Event::Text("é".to_owned()));
        assert_eq!(sdk_query(&h, "é", true).id, id);
        unchanged(&mut h);
        key(&mut h, Key::Escape);
        assert_eq!(sdk_query(&h, "é", false).id, id);
        assert_eq!(panel_state(&h).query, "é");
        unchanged(&mut h);
    }

    #[test]
    fn installed_plain_sdk_query_real_pointer_clean_escape_and_enter_preserve_document_and_other_story() {
        let (mut app, sid, other) = text_app();
        app.run("text.select", json!({"story":other,"anchor":1,"focus":4})).unwrap();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let target = query_target(&h);
        let history = undo_len(&h);
        let first = story(&mut h, &sid);
        let second = story(&mut h, &other);
        let start = h.state().app.session.journal.len();
        let unchanged = |h: &mut Harness<'_, Rig>| {
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
            assert_eq!(query_target(h), target);
            assert_eq!(undo_len(h), history);
            assert!(calls(h, start).is_empty(), "query typing/Enter/Escape must not insert into the editor");
            assert_eq!(story(h, &sid), first);
            assert_eq!(story(h, &other), second);
        };
        let name = label(&h, "Search: character or U+code");
        let id = sdk_query(&h, "", false).id;
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some(name.as_str())).rect().center();
        click_at(&mut h, pos);
        assert_eq!(sdk_query(&h, "", true).id, id);
        key(&mut h, Key::Escape);
        assert_eq!(sdk_query(&h, "", false).id, id);
        unchanged(&mut h);
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some(name.as_str())).rect().center();
        click_at(&mut h, pos);
        assert_eq!(sdk_query(&h, "", true).id, id);
        event(&mut h, Event::Text("u+0041".to_owned()));
        assert_eq!(sdk_query(&h, "u+0041", true).id, id);
        unchanged(&mut h);
        key(&mut h, Key::Enter);
        assert_eq!(panel_state(&h).query, "u+0041", "Enter never inserts or rewrites the live query");
        unchanged(&mut h);
        key(&mut h, Key::Escape);
        assert_eq!(sdk_query(&h, "u+0041", false).id, id);
        unchanged(&mut h);
    }

    #[test]
    fn installed_plain_sdk_query_has_complete_translated_semantics_and_real_logical_unicode_code_input() {
        for language in ["", "de", "ar"] {
            let (mut app, _, _) = text_app();
            app.ui.language = language.to_owned();
            let mut h = harness(app);
            let before = h.state().app.session.active().unwrap().doc.clone();
            let target = query_target(&h);
            let history = undo_len(&h);
            let start = h.state().app.session.journal.len();
            let name = label(&h, "Search: character or U+code");
            let id = sdk_query(&h, "", false).id;
            tab_to(&mut h, egui::accesskit::Role::TextInput, Some(&name));
            event(&mut h, Event::Text("é".to_owned()));
            assert_eq!(sdk_query(&h, "é", true).id, id);
            key_mod(&mut h, Key::A, Modifiers::COMMAND);
            event(&mut h, Event::Text("u+0041".to_owned()));
            assert_eq!(sdk_query(&h, "u+0041", true).id, id);
            assert_eq!(panel_state(&h).query, "u+0041", "RTL preserves the actual logical query");
            key(&mut h, Key::Escape);
            assert_eq!(sdk_query(&h, "u+0041", false).id, id);
            assert_eq!(query_target(&h), target);
            assert_eq!(undo_len(&h), history);
            assert!(calls(&h, start).is_empty());
            assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        }
    }

    #[test]
    fn installed_info_line_shows_gid_and_cid_sort_notes_non_cid_font() {
        let (app, _, _) = text_app();
        let mut h = harness(app);
        let face = super::super::fonts(&h.state().app).face(designcraft_fonts::DEFAULT_FAMILY, "Regular");
        let gid = face.glyph_for('A');
        grid_pick(&mut h, 'A');
        let expected_gid = format!("GID {gid}");
        assert!(
            h.query_by(|n| n.role() == egui::accesskit::Role::Label && n.value().is_some_and(|v| v.contains(&expected_gid))).is_some(),
            "info line must display {expected_gid} after clicking A"
        );
        let fallback_note = label(&h, "Not a CID-keyed font — showing GID order");
        assert!(
            h.query_by(|n| n.role() == egui::accesskit::Role::Label && n.value().as_deref() == Some(fallback_note.as_str())).is_none(),
            "Unicode sort must not show the non-CID fallback note"
        );
        crate::menus::run_ui(&mut h.state_mut().app, SORT_COMMAND, &json!({"sort": "cid"})).unwrap().unwrap();
        steps(&mut h, 2);
        assert!(
            h.query_by(|n| n.role() == egui::accesskit::Role::Label && n.value().as_deref() == Some(fallback_note.as_str())).is_some(),
            "CID sort on a non-CID font must tell the user it is showing GID order"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
