//! Tool cursors drawn in code: black glyphs with a white halo, so they read on any page colour.
//! The Selection tool's filled arrow, Direct Selection's hollow arrow, the pen nib with a badge for
//! what a click does (add, delete, close, convert, continue), a curved double arrow for rotating,
//! and eight directional solid arrows for table row, column, and table selection.
//! Cursors without a glyph stay system cursors.
//!
//! Linux (X11) and Windows show the glyphs as OS cursors ([`Images`]): the system moves them itself,
//! so they never trail the pointer. macOS sizes a cursor bitmap in points (a Retina one would show
//! twice as big, or blurred) and a native Wayland window has the compositor scale it by its own
//! rules, so on those two the canvas paints the glyph at the pointer. The web build keeps the system
//! cursors.
//!
//! A painted glyph needs a live pointer position. macOS sends a window no pointer-left event when
//! the pointer moves onto another of the app's windows lying over it (a panel floating in its own
//! OS window), so the window's egui pointer stays where it was last seen; [`pointer_elsewhere`]
//! tells the canvas to paint nothing there.

use egui::epaint::{Mesh, TessellationOptions, Tessellator, Vertex};
use egui::{Color32, CustomCursorImage, Pos2, Shape, Stroke, Vec2, pos2, vec2};

use designcraft_tools::Cursor;

const INK: Color32 = Color32::BLACK;
const HALO: Color32 = Color32::WHITE;

/// How the window shows a cursor glyph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// As an OS cursor bitmap ([`Images`]).
    Os,
    /// Painted into the window at the pointer, the OS cursor hidden.
    Painted,
    /// Not at all: the system cursor stands in.
    System,
}

/// The mode for a platform: `wayland` is true on a Linux Wayland session, `x11` when the window is
/// an X11 one (on a Wayland session, through XWayland).
fn mode_for(wasm: bool, macos: bool, wayland: bool, x11: bool) -> Mode {
    if wasm {
        Mode::System
    } else if macos || (wayland && !x11) {
        Mode::Painted
    } else {
        Mode::Os
    }
}

/// Whether the environment describes a Wayland session: a Wayland display, unless the session says X11.
fn is_wayland(wayland_display: Option<&str>, session_type: Option<&str>) -> bool {
    wayland_display.is_some_and(|d| !d.is_empty()) && !session_type.is_some_and(|t| t.eq_ignore_ascii_case("x11"))
}

/// How cursor glyphs are shown on this system. A native Wayland window lets the compositor size a
/// cursor bitmap by its own scale, so the OS glyph came out far too big; there the canvas paints it,
/// as on macOS. An X11 window keeps the OS cursors even in a Wayland session, where it runs through
/// XWayland: a painted glyph moves only when a frame is presented, so it trails the pointer.
pub fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let wayland = cfg!(target_os = "linux")
            && is_wayland(std::env::var("WAYLAND_DISPLAY").ok().as_deref(), std::env::var("XDG_SESSION_TYPE").ok().as_deref());
        mode_for(cfg!(target_arch = "wasm32"), cfg!(target_os = "macos"), wayland, crate::windowing::x11())
    })
}

/// Does the window hide the pointer only while it is the key window? macOS does: winit hides it with
/// a cursor rect holding a transparent cursor, and macOS applies the rect only in the key window.
/// Over a window behind another app or under a sheet, the system pointer shows.
pub const HIDES_ONLY_WHEN_KEY: bool = cfg!(target_os = "macos");

/// Does a [`Mode::Painted`] window paint the glyph over a hidden pointer, `focused` or not? Not where
/// the system shows its pointer over a window without the focus ([`HIDES_ONLY_WHEN_KEY`]): the system
/// pointer shows alone there, instead of next to the painted glyph.
pub fn paint_glyphs(hides_only_when_key: bool, focused: bool) -> bool {
    focused || !hides_only_when_key
}

/// The shapes of one glyph: every halo goes under all the ink, so one part's halo never cuts
/// through another part's ink.
#[derive(Default)]
struct Ink {
    halo: Vec<Shape>,
    ink: Vec<Shape>,
}

impl Ink {
    fn halo(&mut self, s: Shape) {
        self.halo.push(s);
    }

    fn add(&mut self, s: Shape) {
        self.ink.push(s);
    }

    /// A filled outline with a halo around it.
    fn poly(&mut self, pts: Vec<Pos2>, fill: Color32) {
        self.halo(Shape::closed_line(pts.clone(), Stroke::new(3.0, HALO)));
        self.add(Shape::convex_polygon(pts.clone(), fill, Stroke::NONE));
        self.add(Shape::closed_line(pts, Stroke::new(1.0, INK)));
    }

    /// A haloed stroke.
    fn line(&mut self, a: Pos2, b: Pos2) {
        self.halo(Shape::line_segment([a, b], Stroke::new(3.0, HALO)));
        self.add(Shape::line_segment([a, b], Stroke::new(1.2, INK)));
    }

    fn into_shapes(self) -> Vec<Shape> {
        let mut out = self.halo;
        out.extend(self.ink);
        out
    }
}

fn at(o: Pos2, pts: &[(f32, f32)]) -> Vec<Pos2> {
    pts.iter().map(|&(x, y)| o + vec2(x, y)).collect()
}

/// The pointer arrow, tip at `o`: ink-filled (Selection) or hollow (Direct Selection).
fn arrow(ink: &mut Ink, o: Pos2, hollow: bool) {
    let pts = at(o, &[(0.0, 0.0), (0.0, 15.0), (3.8, 11.4), (6.4, 17.0), (8.6, 16.0), (6.1, 10.6), (11.0, 10.6)]);
    ink.halo(Shape::closed_line(pts.clone(), Stroke::new(3.0, HALO)));
    // The arrow is concave: fill it as two convex parts, then outline it.
    let fill = if hollow { HALO } else { INK };
    let part = |idx: &[usize]| idx.iter().filter_map(|&i| pts.get(i).copied()).collect::<Vec<_>>();
    ink.add(Shape::convex_polygon(part(&[0, 1, 2, 5, 6]), fill, Stroke::NONE));
    ink.add(Shape::convex_polygon(part(&[2, 3, 4, 5]), fill, Stroke::NONE));
    ink.add(Shape::closed_line(pts, Stroke::new(1.0, INK)));
}

/// What the pen badge says a click does.
#[derive(Clone, Copy)]
enum Badge {
    None,
    Add,
    Delete,
    Close,
    Convert,
    Continue,
}

/// The pen nib, tip at `o` (top left), with a badge below right.
fn pen(ink: &mut Ink, o: Pos2, badge: Badge) {
    ink.poly(at(o, &[(0.0, 0.0), (4.0, 12.0), (8.0, 16.0), (16.0, 8.0), (12.0, 4.0)]), INK);
    // The nib's slit and breather hole.
    ink.add(Shape::line_segment([o + vec2(1.0, 1.0), o + vec2(5.5, 5.5)], Stroke::new(1.0, HALO)));
    ink.add(Shape::circle_filled(o + vec2(6.5, 6.5), 1.4, HALO));
    ink.line(o + vec2(10.0, 14.0), o + vec2(14.0, 18.0));
    let b = o + vec2(16.0, 14.0);
    match badge {
        Badge::None => {}
        Badge::Add => {
            ink.line(b + vec2(0.0, 3.0), b + vec2(6.0, 3.0));
            ink.line(b + vec2(3.0, 0.0), b + vec2(3.0, 6.0));
        }
        Badge::Delete => ink.line(b + vec2(0.0, 3.0), b + vec2(6.0, 3.0)),
        Badge::Close => {
            ink.halo(Shape::circle_stroke(b + vec2(3.0, 3.0), 3.0, Stroke::new(3.0, HALO)));
            ink.add(Shape::circle_stroke(b + vec2(3.0, 3.0), 3.0, Stroke::new(1.2, INK)));
        }
        Badge::Convert => {
            ink.line(b + vec2(0.0, 6.0), b + vec2(3.0, 0.0));
            ink.line(b + vec2(3.0, 0.0), b + vec2(6.0, 6.0));
        }
        Badge::Continue => ink.line(b + vec2(1.0, 6.0), b + vec2(5.0, 0.0)),
    }
}

/// A curved double arrow over the hotspot: an arc bowing up, an arrowhead at each end pointing on
/// along the arc.
fn rotate(ink: &mut Ink, o: Pos2) {
    const R: f32 = 8.0;
    let (a0, a1) = (std::f32::consts::PI * 0.12, std::f32::consts::PI * 0.88);
    let on = |a: f32| o + vec2(a.cos() * R, -a.sin() * R);
    let pts: Vec<Pos2> = (0..=12).map(|i| on(a0 + (a1 - a0) * i as f32 / 12.0)).collect();
    ink.halo(Shape::line(pts.clone(), Stroke::new(3.2, HALO)));
    ink.add(Shape::line(pts, Stroke::new(1.3, INK)));
    for (a, away) in [(a0, -1.0f32), (a1, 1.0)] {
        let t = vec2(-a.sin(), -a.cos()) * away;
        let n = vec2(-t.y, t.x);
        let (end, tip) = (on(a) - t * 1.5, on(a) + t * 4.5);
        ink.poly(vec![tip, end + n * 1.8, end - n * 1.8], INK);
    }
}

/// A solid black arrow pointing in direction `angle` (0 = +x, +pi/2 = +y), hotspot at tip `o`.
fn table_select_arrow(ink: &mut Ink, o: Pos2, angle: f32) {
    let (sin, cos) = angle.sin_cos();
    let rot = |pts: &[(f32, f32)]| -> Vec<Pos2> { pts.iter().map(|&(x, y)| o + vec2(x * cos - y * sin, x * sin + y * cos)).collect() };
    let outline = rot(&[(0.0, 0.0), (-5.5, -4.5), (-5.5, -1.8), (-13.0, -1.8), (-13.0, 1.8), (-5.5, 1.8), (-5.5, 4.5)]);
    let head = rot(&[(0.0, 0.0), (-5.5, -4.5), (-5.5, 4.5)]);
    let shaft = rot(&[(-5.0, -1.8), (-13.0, -1.8), (-13.0, 1.8), (-5.0, 1.8)]);
    ink.halo(Shape::closed_line(outline.clone(), Stroke::new(3.0, HALO)));
    ink.add(Shape::convex_polygon(head, INK, Stroke::NONE));
    ink.add(Shape::convex_polygon(shaft, INK, Stroke::NONE));
    ink.add(Shape::closed_line(outline, Stroke::new(1.0, INK)));
}

/// The shapes of cursor `c` with its hotspot at `p`, in points; `None` for system cursors.
fn glyph(c: Cursor, p: Pos2) -> Option<Vec<Shape>> {
    use std::f32::consts::FRAC_PI_4;
    let mut ink = Ink::default();
    match c {
        Cursor::Arrow => arrow(&mut ink, p, false),
        Cursor::ArrowHollow => arrow(&mut ink, p, true),
        Cursor::Pen => pen(&mut ink, p, Badge::None),
        Cursor::PenAdd => pen(&mut ink, p, Badge::Add),
        Cursor::PenDelete => pen(&mut ink, p, Badge::Delete),
        Cursor::PenClose => pen(&mut ink, p, Badge::Close),
        Cursor::PenConvert => pen(&mut ink, p, Badge::Convert),
        Cursor::PenContinue => pen(&mut ink, p, Badge::Continue),
        Cursor::Rotate => rotate(&mut ink, p),
        Cursor::TableSelectE => table_select_arrow(&mut ink, p, 0.0),
        Cursor::TableSelectSe => table_select_arrow(&mut ink, p, FRAC_PI_4),
        Cursor::TableSelectS => table_select_arrow(&mut ink, p, 2.0 * FRAC_PI_4),
        Cursor::TableSelectSw => table_select_arrow(&mut ink, p, 3.0 * FRAC_PI_4),
        Cursor::TableSelectW => table_select_arrow(&mut ink, p, 4.0 * FRAC_PI_4),
        Cursor::TableSelectNw => table_select_arrow(&mut ink, p, 5.0 * FRAC_PI_4),
        Cursor::TableSelectN => table_select_arrow(&mut ink, p, 6.0 * FRAC_PI_4),
        Cursor::TableSelectNe => table_select_arrow(&mut ink, p, 7.0 * FRAC_PI_4),
        _ => return None,
    }
    Some(ink.into_shapes())
}

/// The cursor bitmaps handed to the OS, by (cursor, pixels per point). Each glyph is rasterized
/// once; handing the same `Arc` every frame lets the integration keep its OS cursor.
#[derive(Default)]
pub struct Images(Vec<(Cursor, f32, CustomCursorImage)>);

impl Images {
    /// Cursor `c` for `ppp` physical pixels per point; `None` for cursors without a glyph.
    pub fn get(&mut self, c: Cursor, ppp: f32) -> Option<CustomCursorImage> {
        if let Some((.., image)) = self.0.iter().find(|(k, s, _)| *k == c && *s == ppp) {
            return Some(image.clone());
        }
        let image = rasterize(c, ppp)?;
        // A few glyphs at the scales of the displays the window visited.
        if self.0.len() >= 128 {
            self.0.clear();
        }
        self.0.push((c, ppp, image.clone()));
        Some(image)
    }
}

/// The largest side of a cursor bitmap, in pixels (the glyphs span under 30 points).
const MAX_SIDE: f32 = 256.0;

/// Cursor `c` as a straight-alpha RGBA bitmap at `ppp` pixels per point, tessellated
/// (anti-aliased) as egui would paint it, the hotspot on a pixel corner.
pub(crate) fn rasterize(c: Cursor, ppp: f32) -> Option<CustomCursorImage> {
    if !(ppp.is_finite() && ppp > 0.0) {
        return None;
    }
    let shapes = glyph(c, Pos2::ZERO)?;
    let mut tessellator = Tessellator::new(ppp, TessellationOptions::default(), [1, 1], vec![]);
    let mut mesh = Mesh::default();
    for shape in shapes {
        tessellator.tessellate_shape(shape, &mut mesh);
    }
    let bounds = mesh.calc_bounds();
    // The hotspot must lie inside the bitmap.
    let min = (bounds.min.to_vec2() * ppp).floor().min(Vec2::ZERO);
    let max = (bounds.max.to_vec2() * ppp).ceil().max(Vec2::splat(1.0));
    let size = max - min;
    if !(size.x <= MAX_SIDE && size.y <= MAX_SIDE) {
        return None;
    }
    let (w, h) = (size.x as usize, size.y as usize);
    let mut px = vec![[0.0; 4]; w * h];
    let corner = |v: &Vertex| (v.pos.to_vec2() * ppp - min, v.color);
    for &[i, j, k] in mesh.indices.as_chunks::<3>().0 {
        if let (Some(a), Some(b), Some(c)) = (mesh.vertices.get(i as usize), mesh.vertices.get(j as usize), mesh.vertices.get(k as usize)) {
            fill_triangle(&mut px, w, [corner(a), corner(b), corner(c)]);
        }
    }
    let rgba: Vec<u8> = px
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let k = if a > 0.0 { 1.0 / a } else { 0.0 };
            [r * k, g * k, b * k, a].map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8)
        })
        .collect();
    Some(CustomCursorImage { rgba: rgba.into(), size: [w as u16, h as u16], hotspot: [-min.x as u16, -min.y as u16] })
}

/// Blend triangle `t` (pixel positions and premultiplied colours, interpolated across it) over `px`
/// (premultiplied RGBA, `w` pixels a row) at the pixel centres it covers, as the GPU blends egui's
/// meshes. A centre on an edge goes to one of the two triangles sharing it, so seams aren't doubled.
fn fill_triangle(px: &mut [[f32; 4]], w: usize, t: [(Vec2, Color32); 3]) {
    let edge = |a: Vec2, b: Vec2, p: Vec2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let [a, mut b, mut c] = t;
    let mut area = edge(a.0, b.0, c.0);
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        area = -area;
    }
    if area.is_nan() || area <= 1e-6 || w == 0 {
        return;
    }
    // Of the two triangles sharing an edge (walking it in opposite directions), one owns it.
    let owns = |u: Vec2, v: Vec2| v.y > u.y || (v.y == u.y && v.x > u.x);
    let h = px.len() / w;
    let lo = a.0.min(b.0).min(c.0).max(Vec2::ZERO);
    let hi = a.0.max(b.0).max(c.0).min(vec2(w as f32, h as f32));
    for y in lo.y.floor() as usize..hi.y.ceil() as usize {
        for x in lo.x.floor() as usize..hi.x.ceil() as usize {
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5).to_vec2();
            let weights = [(b.0, c.0), (c.0, a.0), (a.0, b.0)].map(|(u, v)| (edge(u, v, p), owns(u, v)));
            if !weights.iter().all(|&(e, own)| e > 0.0 || (e == 0.0 && own)) {
                continue;
            }
            let Some(dst) = px.get_mut(y * w + x) else { continue };
            let [wa, wb, wc] = weights.map(|(e, _)| e / area);
            let src: [f32; 4] = std::array::from_fn(|i| {
                let channel = |col: Color32| f32::from(col.to_array()[i]);
                (wa * channel(a.1) + wb * channel(b.1) + wc * channel(c.1)) / 255.0
            });
            let keep = 1.0 - src[3];
            *dst = std::array::from_fn(|i| src[i] + dst[i] * keep);
        }
    }
}

/// The system cursor for `c`: shown where the window has no glyph for it, or no bitmap cursors.
pub fn system(c: Cursor) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    match c {
        Cursor::Arrow | Cursor::ArrowHollow => C::Default,
        Cursor::Move => C::Move,
        Cursor::Copy => C::Copy,
        Cursor::Crosshair => C::Crosshair,
        Cursor::ResizeH => C::ResizeHorizontal,
        Cursor::ResizeV => C::ResizeVertical,
        Cursor::ResizeNwSe => C::ResizeNwSe,
        Cursor::ResizeNeSw => C::ResizeNeSw,
        Cursor::Rotate => C::Alias,
        Cursor::Pen | Cursor::PenAdd | Cursor::PenDelete | Cursor::PenClose | Cursor::PenContinue | Cursor::PenConvert => C::Crosshair,
        Cursor::PathBracket => C::ResizeColumn,
        Cursor::Text => C::Text,
        Cursor::Hand => C::Grab,
        Cursor::HandGrab => C::Grabbing,
        Cursor::ZoomIn => C::ZoomIn,
        Cursor::ZoomOut => C::ZoomOut,
        Cursor::Eyedropper => C::Crosshair,
        Cursor::LoadedText | Cursor::LoadedGraphic => C::Copy,
        Cursor::ThreadLink => C::Alias,
        Cursor::Unthread => C::NoDrop,
        Cursor::NotAllowed => C::NotAllowed,
        Cursor::TableSelectE => C::ResizeEast,
        Cursor::TableSelectSe => C::ResizeSouthEast,
        Cursor::TableSelectS => C::ResizeSouth,
        Cursor::TableSelectSw => C::ResizeSouthWest,
        Cursor::TableSelectW => C::ResizeWest,
        Cursor::TableSelectNw => C::ResizeNorthWest,
        Cursor::TableSelectN => C::ResizeNorth,
        Cursor::TableSelectNe => C::ResizeNorthEast,
    }
}

/// The tool cursor the canvas showed in this frame's pass, for [`CursorImagePlugin`].
#[derive(Clone, Default)]
struct Shown {
    image: Option<CustomCursorImage>,
    icon: egui::CursorIcon,
}

fn shown_id() -> egui::Id {
    egui::Id::unique("designcraft-tool-cursor-shown")
}

/// Hands the window the canvas's tool cursor image ([`Mode::Os`]) once the frame's passes are done. The craft UI
/// runtime settles the window's cursor at the end of each pass from the requests its components made, and clears the
/// image the window had, so an image the canvas set during the pass would never reach the window. The image goes out
/// only where no framework component asked for a cursor of its own in that pass.
struct CursorImagePlugin {
    /// The main window's pass count at the last hook that belonged to it.
    root_passes: u64,
}

impl egui::Plugin for CursorImagePlugin {
    fn debug_name(&self) -> &'static str {
        "designcraft.tool_cursor_image"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // The hook runs after the viewport's pass is popped, so `ctx.viewport_id()` can't say whose pass ended. An
        // immediate viewport's pass (a second window, a floating panel's window) ends inside the main window's, after the
        // canvas stored its image, and leaves the main window's pass count as it was: the image is the main window's, and
        // the hook of its own pass comes later.
        let passes = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        if std::mem::replace(&mut self.root_passes, passes) == passes {
            return;
        }
        let Some(shown) = ctx.data_mut(|data| data.remove_temp::<Shown>(shown_id())) else { return };
        if craft_ui_widgets::runtime::cursor::current(ctx).is_some() {
            return;
        }
        output.platform_output.cursor_image = shown.image;
        output.platform_output.cursor_icon = shown.icon;
    }
}

/// Puts the tool cursor's hand-over on `ctx`, once: with the craft UI runtime, after it is installed.
pub(crate) fn install(ctx: &egui::Context) {
    if ctx.plugin_opt::<CursorImagePlugin>().is_none() {
        ctx.add_plugin(CursorImagePlugin { root_passes: 0 });
    }
}

/// Show cursor `c` with the pointer at `hover` (screen points): set the OS cursor bitmap or paint
/// the glyph per [`mode`], and return the cursor icon to set. A painted glyph needs the focus where
/// [`HIDES_ONLY_WHEN_KEY`]; without it the system cursor stands in.
pub fn show(ctx: &egui::Context, images: &mut Images, c: Cursor, hover: Pos2) -> egui::CursorIcon {
    // A second window is drawn as an immediate viewport, whose output the integration hands to the window
    // without an event loop: the window can't register a cursor bitmap from it and would show the system
    // cursor. There the canvas paints the glyph instead.
    let mode = match mode() {
        Mode::Os if ctx.viewport_id() != egui::ViewportId::ROOT => Mode::Painted,
        m => m,
    };
    show_in(mode, ctx, images, c, hover)
}

/// [`show`] in `mode`, so tests can take the painted path on any platform: a painted glyph
/// over a window without the focus where [`HIDES_ONLY_WHEN_KEY`] gives way to the system cursor.
fn show_in(mode: Mode, ctx: &egui::Context, images: &mut Images, c: Cursor, hover: Pos2) -> egui::CursorIcon {
    match mode {
        Mode::Painted if !paint_glyphs(HIDES_ONLY_WHEN_KEY, ctx.input(|i| i.focused)) => system(c),
        Mode::Os => {
            // The glyphs keep the system cursors' size whatever the interface scale.
            let ppp = ctx.pixels_per_point() / ctx.zoom_factor().max(0.01);
            let image = images.get(c, ppp);
            ctx.set_cursor_image(image.clone());
            // The craft UI runtime's cursor stage clears the window's image at the end of every pass, after the canvas
            // set it: the window takes it from the frame's output instead ([`install`]).
            ctx.data_mut(|data| data.insert_temp(shown_id(), Shown { image, icon: system(c) }));
            system(c)
        }
        Mode::Painted => {
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tool-cursor"));
            // Divide by the zoom factor so the glyph keeps its size in physical pixels.
            let scale = 1.0 / ctx.zoom_factor().max(0.01);
            let painter = ctx.layer_painter(layer);
            match glyph(c, Pos2::ZERO) {
                Some(shapes) => {
                    let place = egui::emath::TSTransform::new(hover.to_vec2(), scale);
                    painter.extend(shapes.into_iter().map(|mut s| {
                        s.transform(place);
                        s
                    }));
                    egui::CursorIcon::None
                }
                None => system(c),
            }
        }
        Mode::System => system(c),
    }
}

/// Whether the pointer this viewport last saw has moved on to another of the app's windows,
/// `others` (the current viewport among them is skipped): from the frame one of them reports the
/// pointer until this viewport gets a pointer event again. That covers the pointer moving on from
/// the other window to the desktop too, where this one still hears nothing. Always false where
/// egui embeds viewports, so all of them share one window's pointer.
pub(crate) fn pointer_elsewhere(ctx: &egui::Context, others: &[egui::ViewportId]) -> bool {
    let own = ctx.viewport_id();
    let key = egui::Id::unique(("pointer-elsewhere", own));
    let before = ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let here = ctx
        .input(|i| i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } | egui::Event::PointerGone)));
    // A pointer that arrived: moving or pressing there. A pointer that only stayed (a hidden
    // window keeps its last one) does not count, so it never takes the pointer from this window.
    let arrived = |i: &egui::InputState| {
        i.pointer.has_pointer() && i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }))
    };
    let separate = !ctx.embed_viewports() && others.iter().any(|&v| v != own);
    // Where this window has pointer events of its own too, another window's report counts only
    // if this window's pointer lies inside that window: one just outside it (its edge, where
    // both may hear the pointer) keeps belonging here, frame after frame.
    let at = ctx.input(|i| i.viewport().inner_rect.zip(i.pointer.latest_pos()).map(|(r, p)| r.min + p.to_vec2()));
    let there = separate && others.iter().any(|&v| v != own && ctx.input_for(v, |i| arrived(i) && (!here || covers(i.viewport().inner_rect, at))));
    let now = separate && elsewhere(before, here, there);
    if now != before {
        ctx.data_mut(|d| d.insert_temp(key, now));
    }
    now
}

/// Whether a window at `rect` (desktop points) lies over the desktop point `at`; unknown when
/// either is, which counts as covering.
fn covers(rect: Option<egui::Rect>, at: Option<egui::Pos2>) -> bool {
    rect.zip(at).is_none_or(|(r, p)| r.contains(p))
}

/// [`pointer_elsewhere`] for one frame: whether the pointer belonged to another window `before`,
/// whether this window got a pointer event (`here`) and whether another window reports the
/// pointer arriving (`there`). Both in one frame mean the pointer just crossed into the other
/// window: this window's last events come from before the crossing.
fn elsewhere(before: bool, here: bool, there: bool) -> bool {
    there || (before && !here)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_belongs_elsewhere_from_another_windows_report_until_this_one_hears_it_again() {
        // Main window, then a floating panel's window over it, then the desktop, then back.
        let mut state = false;
        let mut frame = |here, there| {
            state = elsewhere(state, here, there);
            state
        };
        assert!(!frame(true, false), "over the main window");
        assert!(frame(true, true), "crossing into the floating window");
        assert!(frame(false, true), "moving in the floating window");
        assert!(frame(false, false), "on the desktop: the main window still heard nothing");
        assert!(frame(false, false), "the next frame too");
        assert!(!frame(true, false), "back over the main window");
        assert!(!frame(false, false), "and resting there");
    }

    #[test]
    fn macos_windows_paint_the_glyphs_only_with_the_focus() {
        assert!(paint_glyphs(true, true), "macOS with the focus");
        assert!(!paint_glyphs(true, false), "macOS without the focus: the system pointer shows");
        assert!(paint_glyphs(false, true) && paint_glyphs(false, false), "Wayland: painted with the focus or without");
    }

    /// A painted window over which the pointer passes without the focus (another app is active)
    /// sets the system cursor on macOS instead of painting the glyph next to the system pointer.
    #[test]
    fn a_painted_window_without_the_focus_shows_the_system_cursor_alone_on_macos() {
        let icon = |focused: bool| {
            let ctx = egui::Context::default();
            let mut icon = egui::CursorIcon::Default;
            let mut out = ctx.run_ui(egui::RawInput { focused, ..Default::default() }, |ui| {
                icon = show_in(Mode::Painted, ui.ctx(), &mut Images::default(), Cursor::Pen, egui::pos2(50.0, 50.0));
            });
            out.textures_delta.clear();
            icon
        };
        assert_eq!(icon(true), egui::CursorIcon::None, "with the focus: the glyph alone");
        let away = if HIDES_ONLY_WHEN_KEY { system(Cursor::Pen) } else { egui::CursorIcon::None };
        assert_eq!(icon(false), away, "without the focus");
    }

    #[test]
    fn a_pointer_just_outside_another_window_stays_this_windows() {
        let float = Some(egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(200.0, 300.0)));
        assert!(covers(float, Some(egui::pos2(150.0, 150.0))), "over the floating window");
        assert!(!covers(float, Some(egui::pos2(98.0, 150.0))), "beside its left edge");
        assert!(covers(None, Some(egui::pos2(98.0, 150.0))) && covers(float, None), "unknown places count as covered");
    }

    /// Every cursor with a glyph.
    const GLYPHS: [Cursor; 17] = [
        Cursor::Arrow,
        Cursor::ArrowHollow,
        Cursor::Pen,
        Cursor::PenAdd,
        Cursor::PenDelete,
        Cursor::PenClose,
        Cursor::PenConvert,
        Cursor::PenContinue,
        Cursor::Rotate,
        Cursor::TableSelectE,
        Cursor::TableSelectSe,
        Cursor::TableSelectS,
        Cursor::TableSelectSw,
        Cursor::TableSelectW,
        Cursor::TableSelectNw,
        Cursor::TableSelectN,
        Cursor::TableSelectNe,
    ];

    fn alpha(img: &CustomCursorImage, x: usize, y: usize) -> u8 {
        img.rgba.get((y * img.size[0] as usize + x) * 4 + 3).copied().unwrap_or(0)
    }

    #[test]
    fn every_glyph_rasterizes_with_its_hotspot_inside() {
        for c in GLYPHS {
            for ppp in [1.0, 2.0] {
                let img = rasterize(c, ppp).unwrap_or_else(|| panic!("{c:?} has no bitmap"));
                let [w, h] = img.size.map(usize::from);
                assert_eq!(img.rgba.len(), w * h * 4, "{c:?}");
                let [hx, hy] = img.hotspot.map(usize::from);
                assert!(hx < w && hy < h, "{c:?} hotspot {:?} outside {:?}", img.hotspot, img.size);
                let inked = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| alpha(&img, x, y) > 128).count();
                assert!(inked > 20, "{c:?} at {ppp}× is nearly empty ({inked} pixels)");
            }
        }
        for c in [Cursor::Text, Cursor::Hand, Cursor::ZoomIn, Cursor::Crosshair] {
            assert!(rasterize(c, 1.0).is_none(), "{c:?} stays a system cursor");
        }
        assert!(rasterize(Cursor::Pen, f32::NAN).is_none() && rasterize(Cursor::Pen, 0.0).is_none());
    }

    #[test]
    fn wayland_paints_the_glyphs_and_x11_keeps_os_cursors() {
        assert_eq!(mode_for(false, false, true, false), Mode::Painted);
        assert_eq!(mode_for(false, false, false, true), Mode::Os);
        assert_eq!(mode_for(false, true, false, false), Mode::Painted);
        assert_eq!(mode_for(true, false, true, false), Mode::System);
        assert!(is_wayland(Some("wayland-0"), Some("wayland")));
        assert!(is_wayland(Some("wayland-0"), None));
        assert!(!is_wayland(Some("wayland-0"), Some("x11")));
        assert!(!is_wayland(Some(""), Some("wayland")));
        assert!(!is_wayland(None, Some("wayland")));
    }

    #[test]
    fn a_wayland_session_whose_window_is_x11_keeps_the_os_cursor() {
        // A Wayland desktop with an X display (XWayland) and no request for native Wayland: the X11 server owns
        // the pointer and a painted glyph would trail it.
        assert_eq!(mode_for(false, false, true, true), Mode::Os);
        // Native Wayland (`DESIGNCRAFT_WAYLAND=1`) still paints.
        assert_eq!(mode_for(false, false, true, false), Mode::Painted);
    }

    #[test]
    fn a_second_window_paints_the_glyph_where_the_main_window_sets_a_bitmap() {
        if mode() == Mode::System {
            return;
        }
        let icon_in = |viewport: egui::ViewportId| {
            let ctx = egui::Context::default();
            let mut icon = None;
            let mut raw = egui::RawInput { viewport_id: viewport, ..Default::default() };
            raw.viewports.entry(viewport).or_default();
            let mut out = ctx.run_ui(raw, |ui| icon = Some(show(ui.ctx(), &mut Images::default(), Cursor::Pen, pos2(10.0, 10.0))));
            out.textures_delta.clear();
            icon
        };
        assert_eq!(icon_in(crate::state::second_window_viewport()), Some(egui::CursorIcon::None), "painted: its output can't carry a bitmap");
        let root = icon_in(egui::ViewportId::ROOT);
        assert_eq!(root, Some(if mode() == Mode::Os { egui::CursorIcon::Crosshair } else { egui::CursorIcon::None }));
    }

    #[test]
    fn a_second_windows_pass_end_leaves_the_main_windows_cursor_image() {
        if mode() != Mode::Os {
            return;
        }
        let ctx = egui::Context::default();
        install(&ctx);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let mut raw = egui::RawInput { viewport_id: viewport.ids.this, ..Default::default() };
            raw.viewports.entry(viewport.ids.this).or_default();
            let mut cb = viewport.viewport_ui_cb;
            let mut out = ctx.run_ui(raw, |ui| cb(ui));
            out.textures_delta.clear();
        });
        // Two frames: the hand-over holds on every one, the second window's pass ending inside each.
        for _ in 0..2 {
            let mut raw = egui::RawInput::default();
            raw.viewports.entry(egui::ViewportId::ROOT).or_default();
            let mut out = ctx.run_ui(raw, |ui| {
                show(ui.ctx(), &mut Images::default(), Cursor::Pen, pos2(10.0, 10.0));
                let second = egui::ViewportId::from_hash_of("second");
                ui.ctx().show_viewport_immediate(second, egui::ViewportBuilder::default(), |_, class| {
                    assert!(class == egui::ViewportClass::Immediate);
                });
            });
            out.textures_delta.clear();
            // The hook's hand-over, not the canvas's own `set_cursor_image` (the runtime's cursor stage clears that one).
            assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::Crosshair, "the main window keeps its tool cursor");
            assert!(out.platform_output.cursor_image.is_some());
        }
    }

    #[test]
    fn the_selection_arrows_differ_in_fill() {
        // A pixel inside the arrow's body, below the tip: ink for Selection, halo for Direct.
        let centre = |c| {
            let img = rasterize(c, 2.0).unwrap_or_else(|| panic!("{c:?}"));
            let [hx, hy] = img.hotspot.map(usize::from);
            let i = ((hy + 16) * img.size[0] as usize + hx + 4) * 4;
            img.rgba.get(i..i + 4).map(|p| p.to_vec()).unwrap_or_default()
        };
        assert_eq!(centre(Cursor::Arrow), vec![0, 0, 0, 255], "Selection is filled");
        assert_eq!(centre(Cursor::ArrowHollow), vec![255, 255, 255, 255], "Direct Selection is hollow");
    }

    #[test]
    fn images_are_cached_by_cursor_and_scale() {
        let mut images = Images::default();
        let a = images.get(Cursor::Pen, 2.0).unwrap_or_else(|| panic!("pen"));
        let b = images.get(Cursor::Pen, 2.0).unwrap_or_else(|| panic!("pen"));
        assert!(std::sync::Arc::ptr_eq(&a.rgba, &b.rgba), "the same bitmap every frame");
        assert_ne!(images.get(Cursor::Pen, 1.0).map(|i| i.size), Some(a.size));
        assert!(images.get(Cursor::Text, 2.0).is_none());
    }
}
