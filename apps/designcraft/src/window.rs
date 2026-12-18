//! The main window's size and position between launches. The first launch keeps the default size
//! where the system puts it; later launches restore the size, position, maximized and full-screen
//! state saved in the settings directory (`window.json`, portable installs included), moved onto a
//! monitor that is still connected. Ported from EffectCraft's `window.rs` (storytold/effectcraft#829).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, Position};

const FILE: &str = "window.json";
const MAX_BYTES: u64 = 4096;
/// Seconds a window opened maximized or full screen gets to say so before its size is tracked.
const SETTLE_WAIT: f64 = 2.0;
/// The least seconds between writes of a changing window.
const WRITE_INTERVAL: f64 = 1.0;
/// The least seconds before a write that failed is tried again.
const RETRY_INTERVAL: f64 = 30.0;

/// The first window's size, in points.
pub const DEFAULT_SIZE: [f32; 2] = [1440.0, 900.0];
/// The smallest window, in points.
pub const MIN_SIZE: [f32; 2] = [900.0, 560.0];
/// Room a restored window leaves around itself for a taskbar, Dock or menu bar when it no longer
/// fits its monitor (the system doesn't say how much of the screen they take).
const SCREEN_ROOM: [f32; 2] = [64.0, 128.0];
/// The height, in points, a title bar adds above a window's inner size (the system doesn't say):
/// none on Windows (no decorations) and macOS (the content fills the window).
const TITLE_BAR: f32 = if cfg!(any(target_os = "windows", target_os = "macos")) { 0.0 } else { 32.0 };

/// The window's geometry between launches.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    /// The outer top-left corner in physical pixels; `None` where the system doesn't say (Wayland).
    pub pos: Option<[i32; 2]>,
    /// The inner size in points; while maximized or full screen, the size to return to.
    pub size: [f32; 2],
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
}

/// A monitor: its top-left corner and size in physical pixels, and its scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pos: [i64; 2],
    size: [i64; 2],
    scale: f32,
}

impl Monitor {
    pub fn new(pos: PhysicalPosition<i32>, size: PhysicalSize<u32>, scale: f64) -> Self {
        let scale = scale as f32;
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        Self { pos: [pos.x.into(), pos.y.into()], size: [size.width.into(), size.height.into()], scale }
    }

    /// Its size in points.
    fn points(&self) -> [f32; 2] {
        self.size.map(|s| s as f32 / self.scale)
    }

    /// Its size in points less room for a taskbar, Dock or menu bar.
    fn usable(&self) -> [f32; 2] {
        let points = self.points();
        std::array::from_fn(|i| points[i] - SCREEN_ROOM[i])
    }

    /// A window of `size` points on this monitor, in physical pixels.
    fn pixels(&self, size: [f32; 2]) -> [i64; 2] {
        size.map(|s| (s * self.scale) as i64)
    }

    /// How much of a window at `pos` of `size` points this monitor shows, in square pixels.
    fn overlap(&self, pos: [i32; 2], size: [f32; 2]) -> i64 {
        let px = self.pixels(size);
        let span = |i: usize| {
            let start = i64::from(pos[i]).max(self.pos[i]);
            let end = i64::from(pos[i]).saturating_add(px[i]).min(self.pos[i].saturating_add(self.size[i]));
            end.saturating_sub(start).max(0)
        };
        span(0).saturating_mul(span(1))
    }

    /// The outer top-left corner for a window of inner `size` points on this monitor: `pos` itself
    /// when the window is wholly on the monitor there and wasn't `fitted`; else the corner nearest
    /// to `pos` (centred when none) that keeps the window, its title bar counted, on the monitor
    /// with half of the room a taskbar or Dock may take left free at the right and bottom edges.
    fn keep_on(&self, pos: Option<[i32; 2]>, size: [f32; 2], fitted: bool) -> [i32; 2] {
        let px = self.pixels([size[0], size[1] + TITLE_BAR]);
        if let Some(p) = pos.filter(|_| !fitted) {
            let wholly =
                (0..2).all(|i| i64::from(p[i]) >= self.pos[i] && i64::from(p[i]).saturating_add(px[i]) <= self.pos[i].saturating_add(self.size[i]));
            if wholly {
                return p;
            }
        }
        let edge = self.pixels(SCREEN_ROOM.map(|r| r / 2.0));
        std::array::from_fn(|i| {
            let lo = self.pos[i];
            let hi = lo.saturating_add(self.size[i].saturating_sub(px[i]).saturating_sub(edge[i]).max(0));
            let want = pos.map_or(lo + (hi - lo) / 2, |p| i64::from(p[i]));
            i32::try_from(want.clamp(lo, hi)).unwrap_or_default()
        })
    }
}

/// Where the window opens: `saved` (the last session's geometry) kept on a connected monitor, else
/// on `home` (the monitor the system opens it on). `None` leaves the window as the system opens it:
/// on the first launch, and without monitors to check a saved geometry against.
pub fn place(saved: Option<WindowGeometry>, monitors: &[Monitor], home: Option<usize>) -> Option<WindowGeometry> {
    let saved = saved?;
    let home = home.and_then(|i| monitors.get(i)).or(monitors.first())?;
    // The monitor showing most of the window; none when it was on a monitor that is gone.
    let shown = saved.pos.and_then(|p| {
        let (area, m) = monitors.iter().map(|m| (m.overlap(p, saved.size), m)).max_by_key(|(area, _)| *area)?;
        (area > 0).then_some(m)
    });
    let m = shown.unwrap_or(home);
    // Bigger than its monitor's usable area (a smaller screen than last time, or one that would
    // put the window's edge under the taskbar or Dock): it fits, and opens maximized.
    let room = m.usable();
    let too_big = (0..2).any(|i| saved.size[i] > room[i]);
    let size = fit(saved.size, room);
    let fitted = too_big || size != saved.size;
    Some(WindowGeometry {
        // Kept where it was when wholly on its monitor; else moved fully onto it, or centred on the
        // home monitor.
        pos: saved.pos.map(|p| m.keep_on(shown.map(|_| p), size, fitted)),
        size,
        maximized: saved.maximized || too_big,
        fullscreen: saved.fullscreen,
    })
}

/// `size` no bigger than `room`, and no smaller than the smallest window unless `room` is.
fn fit(size: [f32; 2], room: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| size[i].min(room[i]).max(MIN_SIZE[i].min(room[i])).max(1.0))
}

/// The position to hand to `set_outer_position` for `pos` (in the monitors' coordinates) on `target`.
/// With `logical` (macOS) positions are points times each monitor's own scale, while winit turns a
/// physical one back with the window's current scale, which may be another monitor's: so it is
/// given in points, using the scale of the monitor it is on.
fn outer_position(pos: [i32; 2], target: Option<&Monitor>, logical: bool) -> Position {
    match target {
        Some(m) if logical => {
            let scale = f64::from(m.scale);
            LogicalPosition::new(f64::from(pos[0]) / scale, f64::from(pos[1]) / scale).into()
        }
        _ => PhysicalPosition::new(pos[0], pos[1]).into(),
    }
}

/// Size and place the new window (eframe shows it after drawing the first frame) and return the
/// geometry it opens with; `None` when it keeps the default.
pub fn restore(window: &winit::window::Window, saved: Option<WindowGeometry>) -> Option<WindowGeometry> {
    let handles: Vec<_> = window.available_monitors().collect();
    let monitors: Vec<Monitor> = handles.iter().map(|m| Monitor::new(m.position(), m.size(), m.scale_factor())).collect();
    let home = window.current_monitor().or_else(|| window.primary_monitor()).and_then(|c| handles.iter().position(|m| *m == c));
    let g = place(saved, &monitors, home)?;
    if let Some(pos) = g.pos {
        // The monitor the window was placed on: it shows the most of the window.
        let target = monitors.iter().max_by_key(|m| m.overlap(pos, g.size));
        window.set_outer_position(outer_position(pos, target, cfg!(target_os = "macos")));
    }
    // Returns the new size when it applies at once; either way the window gets it.
    let _ = window.request_inner_size(LogicalSize::new(g.size[0], g.size[1]));
    if g.maximized {
        window.set_maximized(true);
    }
    if g.fullscreen {
        // On the monitor it was just moved to; on macOS its own Space, as the green button does.
        window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
    }
    Some(g)
}

/// A window observation in physical screen coordinates and logical client points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Observation {
    pos: Option<[i32; 2]>,
    size: [f32; 2],
    minimized: bool,
    maximized: bool,
    fullscreen: bool,
}

impl Observation {
    fn native(window: &winit::window::Window) -> Self {
        Self::native_parts(
            window.inner_size(),
            window.scale_factor(),
            window.outer_position().ok(),
            window.is_minimized().unwrap_or(false),
            window.is_maximized(),
            window.fullscreen().is_some(),
        )
    }

    fn native_parts(
        size: PhysicalSize<u32>,
        scale: f64,
        pos: Option<PhysicalPosition<i32>>,
        minimized: bool,
        maximized: bool,
        fullscreen: bool,
    ) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        Self {
            pos: pos.map(|p| [p.x, p.y]),
            size: [(f64::from(size.width) / scale) as f32, (f64::from(size.height) / scale) as f32],
            minimized,
            maximized,
            fullscreen,
        }
    }

    fn egui(ctx: &egui::Context) -> Self {
        let zoom = ctx.zoom_factor();
        ctx.input(|i| {
            let v = i.viewport();
            let inner = v.inner_rect.unwrap_or_else(|| i.viewport_rect());
            Self {
                pos: v.outer_rect.map(|r| [r.min.x, r.min.y].map(|c| (c * i.pixels_per_point).round() as i32)),
                size: [inner.width() * zoom, inner.height() * zoom],
                minimized: v.minimized == Some(true),
                maximized: v.maximized == Some(true),
                fullscreen: v.fullscreen == Some(true),
            }
        })
    }

    fn apply(self, geometry: &mut Option<WindowGeometry>) {
        if self.minimized {
            return;
        }
        if geometry.is_none() && (self.maximized || self.fullscreen) {
            *geometry = Some(WindowGeometry { pos: None, size: DEFAULT_SIZE, maximized: false, fullscreen: false });
        }
        if self.fullscreen {
            if let Some(g) = geometry {
                g.fullscreen = true;
            }
        } else if self.maximized {
            if let Some(g) = geometry {
                g.maximized = true;
                g.fullscreen = false;
            }
        } else if self.size.iter().all(|v| v.is_finite() && *v > 0.0) {
            *geometry = Some(WindowGeometry { pos: self.pos, size: self.size, maximized: false, fullscreen: false });
        }
    }
}

#[cfg(test)]
fn track(ctx: &egui::Context, geometry: &mut Option<WindowGeometry>) {
    Observation::egui(ctx).apply(geometry);
}

/// The geometry saved by the last session in `dir`; `None` when there is none or it can't be read.
pub fn load(dir: &Path) -> Option<WindowGeometry> {
    use std::io::Read;
    let mut text = String::new();
    let file = std::fs::File::open(dir.join(FILE)).ok()?;
    file.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    serde_json::from_str(&text).ok()
}

/// Follows the window and saves its geometry for the next launch: when it has changed (at most
/// once a second, so a session that ends badly still has it) and on exit.
pub struct Tracker {
    geometry: Option<WindowGeometry>,
    saved: Option<WindowGeometry>,
    last_attempt: f64,
    /// The last write failed: it is tried again after a longer wait, and the failure is logged once.
    failing: bool,
    /// Opened maximized or full screen, and the system hasn't reported it so yet (when the wait
    /// ends): the window's first frames report that size as an ordinary one, which would replace
    /// the size to return to.
    settling: Option<f64>,
    /// A saved placement could not be applied: the first observed window is the baseline, and the
    /// saved placement stays until a later frame differs from it.
    unapplied: bool,
    initial: Option<WindowGeometry>,
    /// The settings directory; `None` reads and writes nothing (`DESIGNCRAFT_NO_PREFS`).
    dir: Option<PathBuf>,
}

impl Tracker {
    /// `geometry`: what the window opened with; `saved`: what `dir` holds.
    pub fn new(geometry: Option<WindowGeometry>, saved: Option<WindowGeometry>, dir: Option<PathBuf>) -> Self {
        let settling = geometry.is_some_and(|g| g.maximized || g.fullscreen).then_some(f64::INFINITY);
        let unapplied = geometry.is_none() && saved.is_some();
        Self { geometry: geometry.or(saved), saved, last_attempt: f64::NEG_INFINITY, failing: false, settling, unapplied, initial: None, dir }
    }

    /// Per frame. On macOS the native window is read (its calls are cheap there, and egui doesn't
    /// refresh the maximized state at runtime); elsewhere egui's viewport info, which the frame
    /// already read from the window: reading it again costs blocking server round trips on X11.
    pub fn frame(&mut self, ctx: &egui::Context, native: Option<&winit::window::Window>) {
        let now = ctx.input(|i| i.time);
        let observed = match native {
            Some(window) if cfg!(target_os = "macos") => Observation::native(window),
            _ => Observation::egui(ctx),
        };
        self.observe(now, observed);
        // A change the write interval holds back is written by a frame of its own, though nothing
        // else asks for one.
        if let Some(wait) = self.write_wait(now) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    fn observe(&mut self, now: f64, observed: Observation) {
        let settled = observed.maximized || observed.fullscreen;
        if let Some(until) = self.settling {
            let until = until.min(now + SETTLE_WAIT);
            self.settling = (!settled && now < until).then_some(until);
        }
        if self.settling.is_none() {
            if self.unapplied {
                let mut current = self.initial;
                observed.apply(&mut current);
                match (self.initial, current) {
                    (None, Some(current)) => self.initial = Some(current),
                    (Some(initial), Some(current)) if initial != current => {
                        self.geometry = Some(current);
                        self.unapplied = false;
                    }
                    _ => {}
                }
            } else {
                observed.apply(&mut self.geometry);
            }
        }
        if now >= self.next_attempt() {
            self.last_attempt = now;
            self.save();
        }
    }

    /// The time of the next write attempt at the earliest.
    fn next_attempt(&self) -> f64 {
        self.last_attempt + if self.failing { RETRY_INTERVAL } else { WRITE_INTERVAL }
    }

    /// Seconds until a change that is not written yet is; `None` when there is none.
    fn write_wait(&self, now: f64) -> Option<f64> {
        (self.dir.is_some() && self.geometry.is_some() && self.geometry != self.saved).then(|| (self.next_attempt() - now).max(0.0))
    }

    /// Write the geometry when it differs from the saved one.
    pub fn save(&mut self) {
        let (Some(dir), Some(g)) = (&self.dir, self.geometry) else { return };
        if self.saved == Some(g) {
            return;
        }
        let written = serde_json::to_vec(&g).map_err(|e| e.to_string()).and_then(|bytes| {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            designcraft_engine::atomic::write_atomic(&dir.join(FILE), &bytes).map_err(|e| e.to_string())
        });
        match written {
            Ok(()) => {
                self.saved = Some(g);
                self.failing = false;
            }
            Err(e) => {
                if !self.failing {
                    log::warn!("could not save the window geometry: {e}");
                }
                self.failing = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, w: u32, h: u32, scale: f64) -> Monitor {
        Monitor::new(PhysicalPosition::new(x, y), PhysicalSize::new(w, h), scale)
    }

    fn geometry(pos: Option<[i32; 2]>, size: [f32; 2], maximized: bool) -> WindowGeometry {
        WindowGeometry { pos, size, maximized, fullscreen: false }
    }

    /// A settings directory of its own, removed afterwards.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("designcraft-window-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_first_window_keeps_the_default() {
        let big = [monitor(0, 0, 2560, 1440, 1.0)];
        assert_eq!(place(None, &big, Some(0)), None);
        assert_eq!(place(None, &[monitor(0, 0, 1366, 768, 1.0)], Some(0)), None);
        // No monitor information: nothing to check a saved geometry against.
        assert_eq!(place(Some(geometry(Some([9000, 9000]), [1e9, 1e9], true)), &[], None), None);
    }

    #[test]
    fn the_saved_window_comes_back_where_it_was() {
        let two = [monitor(0, 0, 2560, 1440, 1.0), monitor(2560, 0, 1920, 1080, 1.0)];
        for g in [
            geometry(Some([100, 80]), [1200.0, 800.0], false),
            geometry(Some([2700, 50]), [1000.0, 700.0], true),
            geometry(None, [1000.0, 700.0], false),
            WindowGeometry { fullscreen: true, ..geometry(Some([2700, 50]), [1000.0, 700.0], false) },
        ] {
            assert_eq!(place(Some(g), &two, Some(0)), Some(g));
        }
    }

    /// The window is wholly on the monitor, and leaves its taskbar room when it was fitted.
    fn inside(g: &WindowGeometry, m: &Monitor) -> bool {
        let Some(pos) = g.pos else { return false };
        m.overlap(pos, g.size) == m.pixels(g.size).iter().product::<i64>()
    }

    fn fits_usable(g: &WindowGeometry, m: &Monitor) -> bool {
        (0..2).all(|i| g.size[i] <= m.usable()[i])
    }

    #[test]
    fn a_saved_window_stays_on_a_connected_monitor() {
        let laptop = monitor(0, 0, 1600, 900, 1.0);
        // Last time on a second monitor that is gone: moved onto the remaining one, size kept.
        let saved = geometry(Some([2700, 50]), [1000.0, 700.0], false);
        let g = place(Some(saved), &[laptop], Some(0)).unwrap();
        assert!(inside(&g, &laptop));
        assert_eq!(g.size, saved.size);
        assert!(!g.maximized);
        // Full screen there: full screen here.
        let g = place(Some(WindowGeometry { fullscreen: true, ..saved }), &[laptop], Some(0)).unwrap();
        assert!(inside(&g, &laptop) && g.fullscreen);
        // Half off the monitor's right and bottom edges: moved fully onto it.
        let g = place(Some(geometry(Some([1200, 600]), [1000.0, 700.0], false)), &[laptop], Some(0)).unwrap();
        assert!(inside(&g, &laptop));
        // Bigger than the screen now (it was on a larger one): it fits, and opens maximized.
        let g = place(Some(geometry(Some([0, 0]), [2400.0, 1300.0], false)), &[laptop], Some(0)).unwrap();
        assert!(inside(&g, &laptop) && fits_usable(&g, &laptop) && g.maximized);
        // A monitor left of the primary one (negative coordinates) still counts.
        let left = [monitor(0, 0, 1920, 1080, 1.0), monitor(-1920, 0, 1920, 1080, 1.0)];
        let saved = geometry(Some([-1800, 40]), [1000.0, 700.0], false);
        assert_eq!(place(Some(saved), &left, Some(0)), Some(saved));
        // Nonsense from a damaged settings file is kept within the screen.
        for bad in [geometry(Some([i32::MAX, i32::MIN]), [-5.0, f32::MAX], false), geometry(Some([5, 5]), [f32::NEG_INFINITY, f32::INFINITY], false)]
        {
            let g = place(Some(bad), &[laptop], Some(0)).unwrap();
            assert!(inside(&g, &laptop) && fits_usable(&g, &laptop) && g.maximized);
            assert!((0..2).all(|i| g.size[i] >= MIN_SIZE[i].min(laptop.usable()[i])));
        }
    }

    /// A window that fits its monitor but not what the taskbar or Dock leave of it is fitted too.
    #[test]
    fn a_saved_window_is_fitted_to_the_usable_area() {
        let laptop = monitor(0, 0, 1600, 900, 1.0);
        let g = place(Some(geometry(Some([10, 10]), [1580.0, 880.0], false)), &[laptop], Some(0)).unwrap();
        assert!(inside(&g, &laptop) && fits_usable(&g, &laptop) && g.maximized);
        // One that fits the usable area is left as it is.
        let saved = geometry(Some([10, 10]), [1000.0, 700.0], false);
        assert_eq!(place(Some(saved), &[laptop], Some(0)), Some(saved));
        // Saved half off the bottom: moved up until its title bar and frame clear the taskbar room.
        let g = place(Some(geometry(Some([10, 600]), [1000.0, 700.0], false)), &[laptop], Some(0)).unwrap();
        let bottom = g.pos.unwrap()[1] as f32 + g.size[1] + TITLE_BAR;
        assert!(bottom <= laptop.points()[1] - SCREEN_ROOM[1] / 2.0 && !g.maximized);
    }

    /// A window wholly on its monitor, even flush with an edge, comes back where it was.
    #[test]
    fn a_window_wholly_on_its_monitor_is_not_moved() {
        let full_hd = monitor(0, 0, 1920, 1080, 1.0);
        for saved in [
            geometry(Some([920, 100]), [1000.0, 700.0], false),
            geometry(Some([960, 0]), [960.0, 900.0], false),
            geometry(Some([100, 300]), [1000.0, 740.0], false),
        ] {
            assert_eq!(place(Some(saved), &[full_hd], Some(0)), Some(saved));
        }
        // Flush with the bottom edge, title bar and all.
        let saved = geometry(Some([100, 1080 - 700 - TITLE_BAR as i32]), [1000.0, 700.0 - TITLE_BAR], false);
        assert_eq!(place(Some(saved), &[full_hd], Some(0)), Some(saved));
    }

    /// On macOS the position goes to winit in points: whatever scale the new window has, it lands on
    /// the monitor it was placed on.
    #[test]
    fn the_position_is_handed_over_in_the_scale_of_its_monitor() {
        let external = monitor(1440, 0, 1920, 1080, 1.0);
        let laptop = monitor(0, 0, 2880, 1800, 2.0);
        let Position::Logical(p) = outer_position([1540, 50], Some(&external), true) else { panic!("not logical") };
        // The window's own scale (the laptop's) turns it back into the position on the external monitor.
        assert_eq!(p.x * f64::from(laptop.scale), 2.0 * 1540.0);
        assert_eq!(p.x * f64::from(external.scale), 1540.0);
        assert!(matches!(outer_position([1540, 50], Some(&external), false), Position::Physical(_)));
    }

    #[test]
    fn the_window_geometry_is_tracked_for_the_next_launch() {
        let ctx = egui::Context::default();
        let mut tracked = None;
        let mut frame = |info: egui::ViewportInfo| {
            let mut input = egui::RawInput::default();
            input.viewports.insert(egui::ViewportId::ROOT, info);
            ctx.run_ui(input, |ui| track(ui.ctx(), &mut tracked)).textures_delta.clear();
            tracked
        };
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(1000.0, 600.0));
        let normal = egui::ViewportInfo {
            native_pixels_per_point: Some(1.5),
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            maximized: Some(false),
            fullscreen: Some(false),
            ..Default::default()
        };
        // Position in physical pixels, size in points.
        let g = geometry(Some([30, 45]), [1000.0, 600.0], false);
        assert_eq!(frame(normal.clone()), Some(g));
        // Maximized, full screen or minimized: the size to restore stays.
        let big = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 700.0));
        let maximized = egui::ViewportInfo { inner_rect: Some(big), outer_rect: Some(big), maximized: Some(true), ..normal.clone() };
        assert_eq!(frame(maximized.clone()), Some(WindowGeometry { maximized: true, ..g }));
        let fullscreen = egui::ViewportInfo { fullscreen: Some(true), ..maximized };
        assert_eq!(frame(fullscreen), Some(WindowGeometry { maximized: true, fullscreen: true, ..g }));
        let minimized = egui::ViewportInfo { inner_rect: None, outer_rect: None, minimized: Some(true), ..normal.clone() };
        assert_eq!(frame(minimized), Some(WindowGeometry { maximized: true, fullscreen: true, ..g }));
        assert_eq!(frame(normal), Some(g));
    }

    /// A window restored maximized or full screen keeps the size it returns to, though its first
    /// frames report that size as an ordinary one.
    #[test]
    fn opening_maximized_or_full_screen_keeps_the_size_to_return_to() {
        let ctx = egui::Context::default();
        let big = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1728.0, 1052.0));
        let small = egui::Rect::from_min_size(egui::pos2(40.0, 30.0), egui::vec2(900.0, 500.0));
        let frame = |tracker: &mut Tracker, time: f64, rect: egui::Rect, maximized: bool, fullscreen: bool| {
            let info = egui::ViewportInfo {
                inner_rect: Some(rect),
                outer_rect: Some(rect),
                maximized: Some(maximized),
                fullscreen: Some(fullscreen),
                ..Default::default()
            };
            let mut input = egui::RawInput { time: Some(time), ..Default::default() };
            input.viewports.insert(egui::ViewportId::ROOT, info);
            ctx.run_ui(input, |ui| tracker.frame(ui.ctx(), None)).textures_delta.clear();
            tracker.geometry
        };
        let restored = geometry(Some([40, 30]), [900.0, 500.0], false);
        for g in
            [geometry(Some([40, 30]), [1000.0, 600.0], true), WindowGeometry { fullscreen: true, ..geometry(Some([40, 30]), [1000.0, 600.0], false) }]
        {
            let mut tracker = Tracker::new(Some(g), Some(g), None);
            assert_eq!(frame(&mut tracker, 0.0, big, false, false), Some(g));
            assert_eq!(frame(&mut tracker, 0.5, big, g.maximized, g.fullscreen), Some(g));
            // Left by the user afterwards: tracked as usual.
            assert_eq!(frame(&mut tracker, 0.6, small, false, false), Some(restored));
            // A system that doesn't maximize: the window's real size is tracked after the wait.
            let mut tracker = Tracker::new(Some(g), Some(g), None);
            assert_eq!(frame(&mut tracker, 10.0, small, false, false), Some(g));
            let tracked = (1..100).find_map(|i| frame(&mut tracker, 10.0 + f64::from(i) * 0.5, small, false, false).filter(|t| *t == restored));
            assert_eq!(tracked, Some(restored));
        }
    }

    #[test]
    fn tracks_size_without_a_reported_window_position() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 700.0));
        let mut input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        input.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo::default());
        let mut tracked = None;
        ctx.run_ui(input, |ui| track(ui.ctx(), &mut tracked)).textures_delta.clear();
        assert_eq!(tracked, Some(geometry(None, [1100.0, 700.0], false)));
    }

    #[test]
    fn unapplied_saved_placement_survives_until_the_window_changes() {
        let ctx = egui::Context::default();
        let saved = geometry(Some([30, 45]), [1100.0, 700.0], false);
        let mut tracker = Tracker::new(None, Some(saved), None);
        let frame = |tracker: &mut Tracker, time: f64, size: [f32; 2]| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]));
            let mut input = egui::RawInput { time: Some(time), screen_rect: Some(rect), ..Default::default() };
            input.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { inner_rect: Some(rect), ..Default::default() });
            ctx.run_ui(input, |ui| tracker.frame(ui.ctx(), None)).textures_delta.clear();
        };
        frame(&mut tracker, 0.0, DEFAULT_SIZE);
        frame(&mut tracker, 1.0, DEFAULT_SIZE);
        frame(&mut tracker, 60.0, DEFAULT_SIZE);
        assert_eq!(tracker.geometry, Some(saved));
        frame(&mut tracker, 61.0, [1200.0, 800.0]);
        assert_eq!(tracker.geometry, Some(geometry(None, [1200.0, 800.0], false)));
    }

    /// A move or resize soon after the start is the user's as much as a later one.
    #[test]
    fn unapplied_restore_keeps_a_change_made_soon_after_the_start() {
        let saved = geometry(Some([30, 45]), [1100.0, 700.0], false);
        let mut tracker = Tracker::new(None, Some(saved), None);
        let first = Observation { pos: None, size: DEFAULT_SIZE, minimized: false, maximized: false, fullscreen: false };
        let changed = Observation { size: [1200.0, 800.0], ..first };
        for (time, observed) in [(0.0, first), (0.1, changed), (0.2, changed), (5.0, changed), (60.0, changed)] {
            tracker.observe(time, observed);
        }
        assert_eq!(tracker.geometry, Some(geometry(None, changed.size, false)));
    }

    #[test]
    fn native_observation_uses_client_size_without_position() {
        let observation = Observation::native_parts(PhysicalSize::new(2200, 1400), 2.0, None, false, false, false);
        let mut tracked = None;
        observation.apply(&mut tracked);
        assert_eq!(tracked, Some(geometry(None, [1100.0, 700.0], false)));
        Observation { maximized: true, size: [1800.0, 1000.0], ..observation }.apply(&mut tracked);
        assert_eq!(tracked, Some(geometry(None, [1100.0, 700.0], true)));
    }

    #[test]
    fn unapplied_restore_keeps_observed_size_on_later_state_change() {
        for fullscreen in [false, true] {
            let saved = geometry(Some([30, 45]), [1100.0, 700.0], false);
            let mut tracker = Tracker::new(None, Some(saved), None);
            let normal = Observation { pos: None, size: [1300.0, 800.0], minimized: false, maximized: false, fullscreen: false };
            tracker.observe(0.0, normal);
            tracker.observe(1.0, normal);
            tracker.observe(3.0, Observation { maximized: !fullscreen, fullscreen, size: [1800.0, 1000.0], ..normal });
            assert_eq!(tracker.geometry, Some(WindowGeometry { pos: None, size: normal.size, maximized: !fullscreen, fullscreen }));
        }
    }

    #[test]
    fn unapplied_restore_detects_first_change_after_a_quiet_deadline() {
        let saved = geometry(Some([30, 45]), [1100.0, 700.0], false);
        let mut tracker = Tracker::new(None, Some(saved), None);
        let initial = Observation { pos: None, size: DEFAULT_SIZE, minimized: false, maximized: false, fullscreen: false };
        tracker.observe(0.0, initial);
        let changed = Observation { size: [1200.0, 800.0], ..initial };
        tracker.observe(3.0, changed);
        assert_eq!(tracker.geometry, Some(geometry(None, changed.size, false)));
    }

    #[test]
    fn first_frame_maximized_or_fullscreen_has_a_windowed_fallback() {
        for fullscreen in [false, true] {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo { maximized: Some(!fullscreen), fullscreen: Some(fullscreen), ..Default::default() },
            );
            let mut tracked = None;
            ctx.run_ui(input, |ui| track(ui.ctx(), &mut tracked)).textures_delta.clear();
            assert_eq!(tracked, Some(WindowGeometry { pos: None, size: DEFAULT_SIZE, maximized: !fullscreen, fullscreen }));
        }
    }

    /// The reported bug (#786): the window opened at 1440 × 900 in the middle of the screen on
    /// every launch, whatever its size and place when the app quit.
    #[test]
    fn the_window_geometry_is_saved_and_loaded() {
        let dir = Dir::new("saved");
        assert_eq!(load(&dir.0), None);
        let g = WindowGeometry { pos: Some([30, 45]), size: [1000.0, 600.0], maximized: true, fullscreen: true };
        let mut tracker = Tracker::new(Some(g), None, Some(dir.0.clone()));
        tracker.save();
        assert_eq!(load(&dir.0), Some(g));
        // Positions the system doesn't report (Wayland) round-trip too.
        tracker.geometry = Some(WindowGeometry { pos: None, ..g });
        tracker.save();
        assert_eq!(load(&dir.0), Some(WindowGeometry { pos: None, ..g }));
        // `DESIGNCRAFT_NO_PREFS` (no directory) writes nothing.
        let other = Dir::new("none");
        Tracker::new(Some(g), None, None).save();
        assert!(!other.0.exists());
        // A file written before full screen was remembered still loads.
        std::fs::write(dir.0.join(FILE), r#"{"pos":[1,2],"size":[1000.0,600.0],"maximized":false}"#).unwrap();
        assert_eq!(load(&dir.0), Some(geometry(Some([1, 2]), [1000.0, 600.0], false)));
        // A damaged or oversized file is ignored: the window opens at its default.
        for text in ["{", "null", "{\"pos\":[1],\"size\":[1,2],\"maximized\":false}", &" ".repeat(MAX_BYTES as usize + 1)] {
            std::fs::write(dir.0.join(FILE), text).unwrap();
            assert_eq!(load(&dir.0), None, "{text:.20}");
        }
    }

    /// Frames don't each write the file: an unchanged window is not written again, and a moving
    /// one at most once in a while, with the last change written by a later frame.
    #[test]
    fn the_geometry_is_not_written_every_frame() {
        let dir = Dir::new("throttle");
        let ctx = egui::Context::default();
        let mut tracker = Tracker::new(None, None, Some(dir.0.clone()));
        let mut frame = |time: f64, x: f32| {
            let rect = egui::Rect::from_min_size(egui::pos2(x, 30.0), egui::vec2(1000.0, 600.0));
            let info = egui::ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), ..Default::default() };
            let mut input = egui::RawInput { time: Some(time), ..Default::default() };
            input.viewports.insert(egui::ViewportId::ROOT, info);
            ctx.run_ui(input, |ui| tracker.frame(ui.ctx(), None)).textures_delta.clear();
            (load(&dir.0).and_then(|g| g.pos).map(|p| p[0]), tracker.write_wait(time))
        };
        assert_eq!(frame(0.0, 10.0), (Some(10), None));
        // Dragged right after: not written yet, and a frame is asked for to write it.
        let mut wait = None;
        for i in 1..=5_i16 {
            let (written, w) = frame(f64::from(i) * 0.01, 10.0 + f32::from(i) * 10.0);
            assert_eq!(written, Some(10));
            wait = w;
        }
        let wait = wait.expect("the change is waiting to be written");
        assert!(wait > 0.0);
        // That frame writes it, though the window has not moved again.
        let (written, w) = frame(0.05 + wait + 1e-6, 60.0);
        assert_eq!((written, w), (Some(60), None));
        // Unchanged: the file is left alone (removed here, so a write would bring it back).
        std::fs::remove_file(dir.0.join(FILE)).unwrap();
        assert_eq!(frame(600.0, 60.0).0, None);
    }

    /// A write that keeps failing is not tried (and logged) with every frame.
    #[test]
    fn a_failing_write_is_retried_after_a_longer_wait() {
        let dir = Dir::new("failing");
        // A file where the directory should be: nothing can be written there.
        std::fs::write(&dir.0, "").unwrap();
        let g = geometry(Some([1, 2]), [1000.0, 600.0], false);
        let moved = Observation { pos: Some([5, 6]), size: g.size, minimized: false, maximized: false, fullscreen: false };
        let mut tracker = Tracker::new(Some(g), Some(g), Some(dir.0.clone()));
        tracker.observe(0.0, moved);
        assert!(tracker.failing);
        // The folder works again: a frame at the usual interval leaves it be, a much later one writes.
        std::fs::remove_file(&dir.0).unwrap();
        tracker.observe(WRITE_INTERVAL, moved);
        assert!(!dir.0.join(FILE).exists());
        assert!(tracker.write_wait(WRITE_INTERVAL).is_some_and(|w| w > 0.0));
        tracker.observe(WRITE_INTERVAL + RETRY_INTERVAL, moved);
        assert_eq!(load(&dir.0), tracker.geometry);
        assert!(!tracker.failing);
    }
}
