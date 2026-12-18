//! DesignCraft's icons: the SVG set of `icon_data.rs`, registered with the framework by [`register`] and named by
//! [`id`], and the code drawings [`paint`] draws.
//!
//! The code drawings are designed on a 20×20 grid and scaled to the target rect.

use std::collections::HashMap;
use std::sync::{Once, OnceLock};

use craft_behavior::IconId;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::icon_data::{DESIGNCRAFT_ICONS, ICONS, PREFIX};

/// Registers the app's icon set with the framework, once per process; every window and test may call it.
pub fn register() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| craft_ui::primitives::register_app_icons(&DESIGNCRAFT_ICONS));
}

/// The framework id of the set's icon `name`. A name the set lacks gets an id no icon has.
pub fn id(name: &str) -> IconId {
    static IDS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let ids = IDS.get_or_init(|| ICONS.iter().filter_map(|(id, _)| Some((id.strip_prefix(PREFIX)?, *id))).collect());
    match ids.get(name) {
        Some(id) => IconId::new(id),
        None => IconId::from(std::borrow::Cow::Owned(format!("{PREFIX}{name}"))),
    }
}

struct Pen<'a> {
    p: &'a Painter,
    r: Rect,
    c: Color32,
    w: f32,
}

impl Pen<'_> {
    fn pt(&self, x: f32, y: f32) -> Pos2 {
        let s = self.r.width().min(self.r.height()) / 20.0;
        let o = self.r.center() - vec2(10.0 * s, 10.0 * s);
        pos2(o.x + x * s, o.y + y * s)
    }
    fn s(&self) -> f32 {
        self.r.width().min(self.r.height()) / 20.0
    }
    fn line(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.p.add(Shape::line(v, Stroke::new(self.w * self.s(), self.c)));
    }
    fn closed(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.p.add(Shape::closed_line(v, Stroke::new(self.w * self.s(), self.c)));
    }
    fn fill(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.p.add(Shape::convex_polygon(v, self.c, Stroke::NONE));
    }
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.p.rect_stroke(
            Rect::from_min_max(self.pt(x0, y0), self.pt(x1, y1)),
            0.0,
            Stroke::new(self.w * self.s(), self.c),
            egui::StrokeKind::Middle,
        );
    }
    fn frect(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.p.rect_filled(Rect::from_min_max(self.pt(x0, y0), self.pt(x1, y1)), 0.0, self.c);
    }
    fn circle(&self, x: f32, y: f32, r: f32) {
        self.p.circle_stroke(self.pt(x, y), r * self.s(), Stroke::new(self.w * self.s(), self.c));
    }
    /// A circle of radius `r` (to the middle of its band) drawn as a band `width` thick.
    fn ring(&self, x: f32, y: f32, r: f32, width: f32) {
        self.p.circle_stroke(self.pt(x, y), r * self.s(), Stroke::new(width * self.s(), self.c));
    }
    fn fcircle(&self, x: f32, y: f32, r: f32) {
        self.p.circle_filled(self.pt(x, y), r * self.s(), self.c);
    }
    fn ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let n = 32;
        let pts: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                (cx + rx * a.cos(), cy + ry * a.sin())
            })
            .collect();
        self.closed(&pts);
    }
    fn text(&self, x: f32, y: f32, t: &str, size: f32) {
        self.p.text(self.pt(x, y), egui::Align2::CENTER_CENTER, t, crate::theme::semibold(size * self.s()), self.c);
    }
}

/// A chain link's outline: the points `r` from the segment `a`–`b` (a stadium), for `Pen::closed`.
fn chain_link(a: (f32, f32), b: (f32, f32), r: f32) -> Vec<(f32, f32)> {
    let along = (b.1 - a.1).atan2(b.0 - a.0);
    let half = |(cx, cy): (f32, f32), from: f32| {
        (0..=8).map(move |i| {
            let t = from + i as f32 / 8.0 * std::f32::consts::PI;
            (cx + r * t.cos(), cy + r * t.sin())
        })
    };
    half(b, along - std::f32::consts::FRAC_PI_2).chain(half(a, along + std::f32::consts::FRAC_PI_2)).collect()
}

fn arrow(pen: &Pen, hollow: bool) {
    let pts = [(5.0, 2.5), (5.0, 16.0), (8.4, 12.8), (10.8, 18.0), (13.0, 17.0), (10.6, 11.9), (15.0, 11.6)];
    if hollow {
        pen.closed(&pts);
    } else {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| pen.pt(x, y)).collect();
        pen.p.add(Shape::Path(egui::epaint::PathShape { points: v, closed: true, fill: pen.c, stroke: egui::epaint::PathStroke::NONE }));
    }
}

/// Icons of one family: paints `name` and says whether it is one of them.
fn paint_tools(pen: &mut Pen, name: &str) -> bool {
    match name {
        "tool-selection" => arrow(pen, false),
        "tool-direct" => arrow(pen, true),
        "tool-page" => {
            pen.closed(&[(5.0, 3.0), (12.0, 3.0), (15.0, 6.0), (15.0, 17.0), (5.0, 17.0)]);
            pen.line(&[(12.0, 3.0), (12.0, 6.0), (15.0, 6.0)]);
            pen.line(&[(2.0, 17.0), (2.0, 3.0)]);
        }
        "tool-gap" => {
            pen.rect(2.0, 4.0, 7.0, 16.0);
            pen.rect(13.0, 4.0, 18.0, 16.0);
            pen.line(&[(8.5, 10.0), (11.5, 10.0)]);
            pen.line(&[(9.5, 8.5), (8.0, 10.0), (9.5, 11.5)]);
            pen.line(&[(10.5, 8.5), (12.0, 10.0), (10.5, 11.5)]);
        }
        "tool-collector" | "tool-placer" => {
            pen.rect(3.0, 6.0, 17.0, 16.0);
            pen.line(&[(10.0, 2.0), (10.0, 11.0)]);
            pen.line(&[(7.0, 8.0), (10.0, 11.0), (13.0, 8.0)]);
        }
        "tool-type" => {
            pen.line(&[(4.0, 4.0), (16.0, 4.0)]);
            pen.line(&[(10.0, 4.0), (10.0, 17.0)]);
            pen.line(&[(7.5, 17.0), (12.5, 17.0)]);
            pen.line(&[(4.0, 4.0), (4.0, 6.0)]);
            pen.line(&[(16.0, 4.0), (16.0, 6.0)]);
        }
        "tool-type-path" | "tool-type-vertical" => {
            pen.line(&[(3.0, 15.0), (7.0, 11.0), (13.0, 14.0), (17.0, 9.0)]);
            pen.line(&[(6.0, 3.0), (14.0, 3.0)]);
            pen.line(&[(10.0, 3.0), (10.0, 10.0)]);
        }
        "tool-line" => pen.line(&[(4.0, 16.0), (16.0, 4.0)]),
        "tool-pen" | "tool-pen-add" | "tool-pen-delete" | "tool-anchor" => {
            pen.closed(&[(10.0, 2.5), (14.5, 11.0), (12.0, 15.0), (8.0, 15.0), (5.5, 11.0)]);
            pen.line(&[(10.0, 2.5), (10.0, 9.5)]);
            pen.fcircle(10.0, 10.5, 1.1);
            pen.line(&[(8.0, 15.0), (8.0, 18.0), (12.0, 18.0), (12.0, 15.0)]);
            if name == "tool-pen-add" {
                pen.line(&[(15.0, 3.0), (19.0, 3.0)]);
                pen.line(&[(17.0, 1.0), (17.0, 5.0)]);
            } else if name == "tool-pen-delete" {
                pen.line(&[(15.0, 3.0), (19.0, 3.0)]);
            }
        }
        "tool-pencil" | "tool-smooth" | "tool-erase" => {
            pen.closed(&[(4.0, 16.0), (5.0, 12.0), (14.0, 3.0), (17.0, 6.0), (8.0, 15.0)]);
            pen.line(&[(12.0, 5.0), (15.0, 8.0)]);
        }
        "tool-rect-frame" | "tool-ellipse-frame" | "tool-polygon-frame" => {
            if name == "tool-ellipse-frame" {
                pen.ellipse(10.0, 10.0, 7.0, 6.0);
            } else if name == "tool-polygon-frame" {
                pen.closed(&[(10.0, 3.0), (17.0, 8.0), (14.5, 16.5), (5.5, 16.5), (3.0, 8.0)]);
            } else {
                pen.rect(3.0, 4.0, 17.0, 16.0);
            }
            pen.w = 1.0;
            pen.line(&[(5.0, 6.0), (15.0, 14.0)]);
            pen.line(&[(15.0, 6.0), (5.0, 14.0)]);
        }
        "tool-rect" => pen.rect(3.0, 4.0, 17.0, 16.0),
        "tool-ellipse" => pen.ellipse(10.0, 10.0, 7.0, 6.0),
        "tool-polygon" => pen.closed(&[(10.0, 3.0), (17.0, 8.0), (14.5, 16.5), (5.5, 16.5), (3.0, 8.0)]),
        "tool-scissors" => {
            pen.circle(6.0, 14.5, 2.5);
            pen.circle(14.0, 14.5, 2.5);
            pen.line(&[(7.5, 12.5), (14.0, 3.0)]);
            pen.line(&[(12.5, 12.5), (6.0, 3.0)]);
        }
        "tool-free-transform" => {
            pen.rect(4.0, 4.0, 13.0, 13.0);
            pen.frect(2.8, 2.8, 5.2, 5.2);
            pen.frect(11.8, 11.8, 14.2, 14.2);
            pen.line(&[(14.0, 14.0), (18.0, 18.0)]);
            pen.line(&[(15.0, 18.0), (18.0, 18.0), (18.0, 15.0)]);
        }
        "tool-scale" => {
            // A small square grown into a larger one from their shared corner.
            Pen { p: pen.p, r: pen.r, c: pen.c.gamma_multiply(0.45), w: 1.0 }.rect(3.0, 3.0, 17.0, 17.0);
            pen.rect(3.0, 10.0, 10.0, 17.0);
            pen.line(&[(10.0, 10.0), (15.0, 5.0)]);
            pen.line(&[(11.5, 5.0), (15.0, 5.0), (15.0, 8.5)]);
        }
        "tool-shear" => {
            // A rectangle slanted into a parallelogram along its base.
            Pen { p: pen.p, r: pen.r, c: pen.c.gamma_multiply(0.45), w: 1.0 }.rect(3.0, 8.0, 13.0, 17.0);
            pen.closed(&[(7.0, 8.0), (17.0, 8.0), (13.0, 17.0), (3.0, 17.0)]);
            pen.line(&[(7.0, 4.0), (16.0, 4.0)]);
            pen.line(&[(13.5, 2.0), (16.0, 4.0), (13.5, 6.0)]);
        }
        "tool-rotate" | "rotate-clockwise" => {
            let direction = if name == "rotate-clockwise" { -1.0 } else { 1.0 };
            let pts: Vec<(f32, f32)> = (0..24)
                .map(|i| {
                    let a = (i as f32 / 23.0) * 4.6 - 0.6;
                    (10.0 + direction * 6.5 * a.cos(), 10.0 - 6.5 * a.sin())
                })
                .collect();
            pen.line(&pts);
            pen.line(&[(10.0 + direction * 3.0, 4.0), (10.0 + direction * 5.5, 6.0), (10.0 + direction * 6.5, 2.8)]);
        }
        "flip-horizontal" => {
            pen.line(&[(10.0, 2.0), (10.0, 18.0)]);
            pen.fill(&[(3.0, 4.0), (8.0, 10.0), (3.0, 16.0)]);
            pen.closed(&[(17.0, 4.0), (12.0, 10.0), (17.0, 16.0)]);
        }
        "flip-vertical" => {
            pen.line(&[(2.0, 10.0), (18.0, 10.0)]);
            pen.fill(&[(4.0, 3.0), (10.0, 8.0), (16.0, 3.0)]);
            pen.closed(&[(4.0, 17.0), (10.0, 12.0), (16.0, 17.0)]);
        }
        "tool-gradient" | "tool-gradient-feather" => {
            for i in 0..6 {
                let a = 30 + i * 35;
                let pc = Pen { p: pen.p, r: pen.r, c: pen.c.gamma_multiply(a as f32 / 255.0 * 1.2), w: 1.0 };
                pc.frect(3.0 + i as f32 * 2.33, 4.0, 3.0 + (i + 1) as f32 * 2.33, 16.0);
            }
            pen.rect(3.0, 4.0, 17.0, 16.0);
        }
        "tool-note" => {
            pen.closed(&[(4.0, 3.0), (16.0, 3.0), (16.0, 13.0), (11.0, 17.0), (4.0, 17.0)]);
            pen.line(&[(7.0, 7.0), (13.0, 7.0)]);
            pen.line(&[(7.0, 10.0), (13.0, 10.0)]);
        }
        "tool-color-theme" | "tool-eyedropper" => {
            pen.closed(&[(3.0, 17.0), (3.5, 14.5), (11.0, 7.0), (13.0, 9.0), (5.5, 16.5)]);
            pen.line(&[(11.0, 5.0), (15.0, 9.0)]);
            pen.closed(&[(12.5, 6.5), (15.0, 3.0), (17.0, 5.0), (13.5, 7.5)]);
        }
        "tool-measure" => {
            pen.closed(&[(2.0, 13.0), (13.0, 2.0), (18.0, 7.0), (7.0, 18.0)]);
            for k in 0..4 {
                let t = 4.0 + k as f32 * 2.5;
                pen.line(&[(t, 13.0 - (t - 2.0)), (t + 1.5, 13.0 - (t - 2.0) + 1.5)]);
            }
        }
        "tool-hand" => {
            pen.line(&[(6.0, 11.0), (6.0, 5.0)]);
            pen.line(&[(8.5, 10.0), (8.5, 3.5)]);
            pen.line(&[(11.0, 10.0), (11.0, 4.0)]);
            pen.line(&[(13.5, 10.5), (13.5, 6.0)]);
            pen.line(&[(6.0, 11.0), (4.0, 9.0), (3.0, 10.0), (6.5, 16.5), (13.5, 17.5), (15.0, 13.0), (13.5, 10.5)]);
        }
        "tool-zoom" => {
            pen.circle(8.5, 8.5, 5.5);
            pen.w = 2.0;
            pen.line(&[(12.5, 12.5), (17.5, 17.5)]);
        }
        // ---- panel icons
        "panel-properties" => {
            pen.line(&[(3.0, 5.0), (17.0, 5.0)]);
            pen.line(&[(3.0, 10.0), (17.0, 10.0)]);
            pen.line(&[(3.0, 15.0), (17.0, 15.0)]);
            pen.fcircle(7.0, 5.0, 1.6);
            pen.fcircle(13.0, 10.0, 1.6);
            pen.fcircle(9.0, 15.0, 1.6);
        }
        "panel-pages" => {
            pen.rect(3.0, 3.0, 9.0, 11.0);
            pen.rect(11.0, 3.0, 17.0, 11.0);
            pen.rect(7.0, 13.0, 13.0, 18.0);
        }
        "panel-separations" => {
            // Three plates fanned like cards (12°, 6°, 0° about the shared bottom-left
            // corner); a color-patch circle on the front plate ties it to printing.
            pen.closed(&[(4.5, 16.0), (13.3, 17.87), (15.17, 9.07), (6.37, 7.2)]);
            pen.closed(&[(4.5, 16.0), (13.45, 16.94), (14.39, 7.99), (5.44, 7.05)]);
            pen.rect(4.5, 7.0, 13.5, 16.0);
            pen.circle(9.0, 11.5, 2.0);
        }
        "panel-flattener" => {
            // An object over another, the overlap filled in pixel steps: the area flattening
            // turns into an image.
            pen.rect(3.0, 3.0, 12.0, 12.0);
            pen.rect(8.0, 8.0, 17.0, 17.0);
            pen.frect(8.0, 8.0, 10.0, 10.0);
            pen.frect(10.0, 10.0, 12.0, 12.0);
        }
        "panel-layers" => {
            pen.closed(&[(10.0, 3.0), (18.0, 7.0), (10.0, 11.0), (2.0, 7.0)]);
            pen.line(&[(2.0, 10.5), (10.0, 14.5), (18.0, 10.5)]);
            pen.line(&[(2.0, 14.0), (10.0, 18.0), (18.0, 14.0)]);
        }
        "panel-links" => {
            // Two chain links on the diagonal, each one's end through the other's opening.
            pen.closed(&chain_link((5.75, 14.25), (9.25, 10.75), 2.4));
            pen.closed(&chain_link((10.75, 9.25), (14.25, 5.75), 2.4));
        }
        "panel-stroke" => {
            pen.w = 0.8;
            pen.line(&[(3.0, 5.0), (17.0, 5.0)]);
            pen.w = 1.6;
            pen.line(&[(3.0, 9.5), (17.0, 9.5)]);
            pen.w = 2.8;
            pen.line(&[(3.0, 15.0), (17.0, 15.0)]);
        }
        "panel-swatches" => {
            pen.frect(3.0, 3.0, 9.0, 9.0);
            pen.rect(11.0, 3.0, 17.0, 9.0);
            pen.rect(3.0, 11.0, 9.0, 17.0);
            pen.frect(11.0, 11.0, 17.0, 17.0);
        }
        "panel-color" => {
            pen.circle(7.5, 8.0, 4.5);
            pen.circle(12.5, 8.0, 4.5);
            pen.circle(10.0, 12.5, 4.5);
        }
        "panel-gradient" => {
            for i in 0..7 {
                let pc = Pen { p: pen.p, r: pen.r, c: pen.c.gamma_multiply(0.15 + i as f32 * 0.14), w: 1.0 };
                pc.frect(3.0 + i as f32 * 2.0, 5.0, 5.0 + i as f32 * 2.0, 15.0);
            }
        }
        "panel-effects" => pen.text(10.0, 10.0, "fx", 11.0),
        "panel-character" => pen.text(10.0, 10.5, "A", 15.0),
        "panel-special-characters" => {
            // A pilcrow over a baseline with a middle dot and a tab chevron: the marks the panel lists.
            pen.text(7.0, 8.0, "\u{b6}", 13.0);
            pen.fcircle(14.5, 7.0, 1.1);
            pen.line(&[(3.5, 14.0), (6.5, 16.5), (3.5, 19.0)]);
            pen.line(&[(9.0, 16.5), (17.0, 16.5)]);
        }
        "panel-glyphs" => {
            // A 2×2 grid of cells with the top-left cell open, and a bold "A" in that corner.
            for (x0, y0, x1, y1) in [
                (9.54, 3.75, 16.88, 5.05),
                (9.54, 4.71, 10.84, 17.12),
                (15.58, 4.71, 16.88, 17.12),
                (3.51, 9.79, 9.88, 11.09),
                (10.5, 9.79, 15.92, 11.09),
                (3.51, 10.75, 4.81, 17.12),
                (4.47, 15.82, 9.88, 17.12),
                (10.5, 15.82, 15.92, 17.12),
            ] {
                pen.frect(x0, y0, x1, y1);
            }
            // The "A": two legs and a crossbar (the counter stays open), a small cap over their seam.
            pen.fill(&[(4.34, 1.53), (4.94, 1.53), (4.94, 3.44), (3.91, 5.83), (3.35, 7.13), (2.76, 8.50), (1.16, 8.49)]);
            pen.fill(&[(5.54, 1.53), (4.94, 1.53), (4.94, 3.44), (5.97, 5.83), (6.53, 7.13), (7.12, 8.50), (8.73, 8.49)]);
            pen.fill(&[(4.50, 1.53), (5.38, 1.53), (4.94, 3.44)]);
            pen.fill(&[(3.75, 5.83), (6.13, 5.83), (6.70, 7.13), (3.18, 7.13)]);
        }
        "panel-typography" => pen.text(10.0, 10.5, "OT", 11.5),
        "panel-paragraph" => pen.text(10.0, 10.5, "¶", 15.0),
        "panel-pstyles" => {
            pen.text(8.0, 10.0, "¶", 13.0);
            pen.line(&[(13.0, 6.0), (18.0, 6.0)]);
            pen.line(&[(13.0, 10.0), (18.0, 10.0)]);
            pen.line(&[(13.0, 14.0), (18.0, 14.0)]);
        }
        "panel-cstyles" => {
            pen.text(8.0, 10.0, "A", 13.0);
            pen.line(&[(13.0, 6.0), (18.0, 6.0)]);
            pen.line(&[(13.0, 10.0), (18.0, 10.0)]);
            pen.line(&[(13.0, 14.0), (18.0, 14.0)]);
        }
        "panel-wrap" => {
            pen.frect(7.0, 7.0, 13.0, 13.0);
            for y in [3.0, 17.0] {
                pen.line(&[(3.0, y), (17.0, y)]);
            }
            pen.line(&[(3.0, 10.0), (5.0, 10.0)]);
            pen.line(&[(15.0, 10.0), (17.0, 10.0)]);
        }
        "panel-table" => {
            pen.frect(3.0, 3.0, 17.0, 7.5);
            pen.rect(3.0, 3.0, 17.0, 17.0);
            pen.line(&[(3.0, 12.0), (17.0, 12.0)]);
            pen.line(&[(10.0, 3.0), (10.0, 17.0)]);
        }
        "panel-align" => {
            pen.line(&[(3.0, 3.0), (3.0, 17.0)]);
            pen.frect(5.0, 5.0, 15.0, 9.0);
            pen.frect(5.0, 11.0, 11.0, 15.0);
        }
        // Distribute Objects by an edge or centre: two objects, a line through each at that edge.
        "dist-top" | "dist-vcenter" | "dist-bottom" => {
            let (a, b) = ((4.0, 8.0), (12.0, 16.0));
            pen.frect(5.0, a.0, 15.0, a.1);
            pen.frect(7.0, b.0, 13.0, b.1);
            let at = |r: (f32, f32)| match name {
                "dist-top" => r.0 - 1.5,
                "dist-vcenter" => (r.0 + r.1) / 2.0,
                _ => r.1 + 1.5,
            };
            for r in [a, b] {
                pen.line(&[(2.0, at(r)), (18.0, at(r))]);
            }
        }
        "dist-left" | "dist-hcenter" | "dist-right" => {
            let (a, b) = ((4.0, 8.0), (12.0, 16.0));
            pen.frect(a.0, 5.0, a.1, 15.0);
            pen.frect(b.0, 7.0, b.1, 13.0);
            let at = |r: (f32, f32)| match name {
                "dist-left" => r.0 - 1.5,
                "dist-hcenter" => (r.0 + r.1) / 2.0,
                _ => r.1 + 1.5,
            };
            for r in [a, b] {
                pen.line(&[(at(r), 2.0), (at(r), 18.0)]);
            }
        }
        "objdistribute-h" => {
            pen.frect(2.5, 5.0, 6.0, 15.0);
            pen.frect(14.0, 5.0, 17.5, 15.0);
            pen.line(&[(7.5, 10.0), (12.5, 10.0)]);
            pen.line(&[(7.5, 10.0), (9.0, 8.5)]);
            pen.line(&[(7.5, 10.0), (9.0, 11.5)]);
            pen.line(&[(12.5, 10.0), (11.0, 8.5)]);
            pen.line(&[(12.5, 10.0), (11.0, 11.5)]);
        }
        _ => return false,
    }
    true
}

/// Icons of one family: paints `name` and says whether it is one of them.
fn paint_panels(pen: &mut Pen, name: &str) -> bool {
    match name {
        "objdistribute-v" => {
            pen.frect(5.0, 2.5, 15.0, 6.0);
            pen.frect(5.0, 14.0, 15.0, 17.5);
            pen.line(&[(10.0, 7.5), (10.0, 12.5)]);
            pen.line(&[(10.0, 7.5), (8.5, 9.0)]);
            pen.line(&[(10.0, 7.5), (11.5, 9.0)]);
            pen.line(&[(10.0, 12.5), (8.5, 11.0)]);
            pen.line(&[(10.0, 12.5), (11.5, 11.0)]);
        }
        "panel-transform" => {
            pen.rect(4.0, 4.0, 16.0, 16.0);
            for (x, y) in [(4.0, 4.0), (16.0, 4.0), (4.0, 16.0), (16.0, 16.0), (10.0, 10.0)] {
                pen.fcircle(x, y, 1.4);
            }
        }
        "panel-info" => {
            pen.circle(10.0, 10.0, 7.0);
            pen.text(10.0, 10.5, "i", 11.0);
        }
        "panel-preflight" => {
            pen.circle(10.0, 10.0, 7.0);
            pen.line(&[(6.5, 10.0), (9.0, 12.5), (13.5, 7.5)]);
        }
        "panel-hyperlinks" => {
            // Two chain links.
            pen.closed(&[(3.0, 10.0), (7.0, 6.0), (10.0, 6.0), (7.0, 9.0), (6.0, 11.0), (7.0, 13.0), (5.0, 14.0)]);
            pen.closed(&[(17.0, 10.0), (13.0, 14.0), (10.0, 14.0), (13.0, 11.0), (14.0, 9.0), (13.0, 7.0), (15.0, 6.0)]);
            pen.line(&[(8.0, 12.0), (12.0, 8.0)]);
        }
        "panel-tags" => {
            // Angle brackets.
            pen.line(&[(7.0, 5.0), (3.0, 10.0), (7.0, 15.0)]);
            pen.line(&[(13.0, 5.0), (17.0, 10.0), (13.0, 15.0)]);
            pen.line(&[(11.0, 4.0), (9.0, 16.0)]);
        }
        "panel-articles" => {
            // Three overlapping page frames stacked diagonally; three text bars on the front
            // (bottom-left) page. Each page hides the ones behind it.
            for (x0, y0, x1, y1) in [
                (7.52, 1.06, 17.47, 2.36),
                (7.52, 2.02, 8.82, 4.69),
                (16.17, 2.02, 17.47, 14.33),
                (8.48, 3.39, 15.06, 4.69),
                (13.76, 4.35, 15.06, 14.67),
                (14.72, 13.03, 16.51, 14.33),
                (5.12, 3.39, 15.06, 4.69),
                (5.12, 4.35, 6.42, 6.98),
                (13.76, 4.35, 15.06, 16.65),
                (6.08, 5.68, 12.48, 6.98),
                (11.18, 6.64, 12.48, 16.99),
                (12.14, 15.35, 14.1, 16.65),
                (2.53, 5.68, 12.48, 6.98),
                (2.53, 6.64, 3.83, 18.94),
                (11.18, 6.64, 12.48, 18.94),
                (3.49, 17.64, 11.52, 18.94),
                (4.86, 7.68, 9.47, 8.98),
                (4.86, 9.46, 9.47, 10.76),
                (4.86, 11.22, 9.47, 12.52),
            ] {
                pen.frect(x0, y0, x1, y1);
            }
        }
        "panel-states" => {
            // A document frame with a gap on its right edge, a ring over its bottom-left
            // corner, and three bars across the gap.
            for (x0, y0, x1, y1) in [
                (4.77, 0.8, 15.89, 2.1),
                (4.77, 1.76, 6.08, 15.65),
                (14.59, 1.76, 15.89, 3.3),
                (14.59, 10.64, 15.89, 15.65),
                (5.74, 14.35, 14.93, 15.65),
                (10.84, 4.46, 18.84, 5.76),
                (10.84, 6.45, 18.84, 7.76),
                (10.84, 8.45, 18.84, 9.76),
            ] {
                pen.frect(x0, y0, x1, y1);
            }
            pen.ring(6.35, 14.01, 4.53, 1.32);
        }
        "panel-buttons" => {
            // A push button.
            pen.ellipse(10.0, 10.0, 8.0, 5.5);
            pen.fcircle(10.0, 10.0, 1.8);
        }
        "panel-media" => {
            // A picture in a frame.
            pen.rect(3.0, 4.0, 17.0, 16.0);
            pen.fcircle(7.5, 8.0, 1.7);
            pen.line(&[(3.5, 15.0), (8.5, 10.5), (12.0, 13.5), (14.5, 11.0), (16.5, 13.0)]);
        }
        "panel-liquid" => {
            // A droplet inside a bounding rectangle (liquid layout frame).
            pen.rect(4.2, 2.6, 15.8, 17.0);
            pen.closed(&[(10.0, 3.9), (12.6, 8.2), (13.2, 10.8), (12.1, 13.8), (10.0, 15.1), (7.9, 13.8), (6.8, 10.8), (7.4, 8.2)]);
        }
        "panel-transitions" => {
            // Opposing flow arrows.
            pen.line(&[(3.0, 7.0), (14.0, 7.0)]);
            pen.line(&[(11.5, 4.5), (14.5, 7.0), (11.5, 9.5)]);
            pen.line(&[(17.0, 13.0), (6.0, 13.0)]);
            pen.line(&[(8.5, 10.5), (5.5, 13.0), (8.5, 15.5)]);
        }
        "panel-track" => {
            // A pencil marking tracked changes.
            pen.fill(&[(3.6, 16.4), (5.5, 14.5), (7.0, 16.0)]);
            pen.line(&[(5.5, 14.5), (13.5, 6.5)]);
            pen.line(&[(7.0, 16.0), (15.0, 8.0)]);
            pen.line(&[(13.5, 6.5), (15.0, 8.0)]);
        }
        "panel-bookmarks" => {
            pen.closed(&[(6.0, 3.0), (14.0, 3.0), (14.0, 17.0), (10.0, 13.0), (6.0, 17.0)]);
        }
        "panel-library" => {
            // Books on a shelf.
            pen.rect(3.0, 4.0, 7.0, 16.0);
            pen.rect(8.0, 6.0, 12.0, 16.0);
            pen.line(&[(13.0, 6.5), (17.0, 5.0), (17.5, 15.5), (13.5, 16.5)]);
        }
        "panel-book" => {
            // An open book: two pages meeting at the spine (flipped vertically,
            // pages droop down away from the spine).
            pen.closed(&[(10.0, 15.5), (3.0, 13.5), (3.0, 4.5), (10.0, 6.5)]);
            pen.closed(&[(10.0, 15.5), (17.0, 13.5), (17.0, 4.5), (10.0, 6.5)]);
            pen.line(&[(10.0, 15.5), (10.0, 6.5)]);
        }
        "panel-scripts" => {
            // A pair of faceted curly braces — the classic script/code glyph, clearly
            // distinct from the angle brackets used by Tags.
            pen.line(&[(8.5, 4.0), (6.5, 4.0), (6.5, 7.5), (4.5, 10.0), (6.5, 12.5), (6.5, 16.0), (8.5, 16.0)]);
            pen.line(&[(11.5, 4.0), (13.5, 4.0), (13.5, 7.5), (15.5, 10.0), (13.5, 12.5), (13.5, 16.0), (11.5, 16.0)]);
        }
        "panel-notes" => {
            // A note with a folded corner.
            pen.closed(&[(4.0, 3.0), (16.0, 3.0), (16.0, 13.0), (12.0, 17.0), (4.0, 17.0)]);
            pen.line(&[(16.0, 13.0), (12.0, 13.0), (12.0, 17.0)]);
        }
        "panel-conditions" => {
            // Text lines, one marked.
            pen.line(&[(3.0, 6.0), (17.0, 6.0)]);
            pen.line(&[(3.0, 10.0), (17.0, 10.0)]);
            pen.line(&[(3.0, 14.0), (11.0, 14.0)]);
            pen.line(&[(3.0, 16.5), (11.0, 16.5)]);
        }
        "panel-attributes" => {
            // Two overlapping inks: overprint.
            pen.rect(3.0, 3.0, 13.0, 13.0);
            pen.rect(7.0, 7.0, 17.0, 17.0);
        }
        "panel-text-frame" => {
            pen.rect(3.0, 4.0, 17.0, 16.0);
            pen.text(10.0, 10.0, "T", 9.0);
        }
        // ---- small UI glyphs
        "chevron-down" => pen.line(&[(6.0, 8.0), (10.0, 12.0), (14.0, 8.0)]),
        "chevron-right" => pen.line(&[(8.0, 6.0), (12.0, 10.0), (8.0, 14.0)]),
        "chevron-left" => pen.line(&[(12.0, 6.0), (8.0, 10.0), (12.0, 14.0)]),
        "double-chevron-left" => {
            pen.line(&[(10.0, 6.0), (6.0, 10.0), (10.0, 14.0)]);
            pen.line(&[(15.0, 6.0), (11.0, 10.0), (15.0, 14.0)]);
        }
        "double-chevron-right" => {
            pen.line(&[(5.0, 6.0), (9.0, 10.0), (5.0, 14.0)]);
            pen.line(&[(10.0, 6.0), (14.0, 10.0), (10.0, 14.0)]);
        }
        "first" => {
            pen.line(&[(5.0, 5.0), (5.0, 15.0)]);
            pen.fill(&[(15.0, 5.0), (15.0, 15.0), (7.0, 10.0)]);
        }
        "prev" => pen.fill(&[(13.0, 5.0), (13.0, 15.0), (6.0, 10.0)]),
        "next" => pen.fill(&[(7.0, 5.0), (7.0, 15.0), (14.0, 10.0)]),
        "last" => {
            pen.line(&[(15.0, 5.0), (15.0, 15.0)]);
            pen.fill(&[(5.0, 5.0), (5.0, 15.0), (13.0, 10.0)]);
        }
        "eye" => {
            pen.closed(&[(2.0, 10.0), (6.0, 6.0), (10.0, 5.0), (14.0, 6.0), (18.0, 10.0), (14.0, 14.0), (10.0, 15.0), (6.0, 14.0)]);
            pen.fcircle(10.0, 10.0, 2.5);
        }
        "lock" => {
            pen.frect(5.0, 9.0, 15.0, 17.0);
            pen.line(&[(7.0, 9.0), (7.0, 6.0), (8.5, 4.0), (11.5, 4.0), (13.0, 6.0), (13.0, 9.0)]);
        }
        "plus" => {
            pen.line(&[(10.0, 4.0), (10.0, 16.0)]);
            pen.line(&[(4.0, 10.0), (16.0, 10.0)]);
        }
        "trash" => {
            pen.line(&[(4.0, 5.0), (16.0, 5.0)]);
            pen.closed(&[(5.5, 5.0), (6.5, 17.0), (13.5, 17.0), (14.5, 5.0)]);
            pen.line(&[(8.0, 5.0), (8.5, 3.0), (11.5, 3.0), (12.0, 5.0)]);
        }
        "menu" => {
            for y in [6.0, 10.0, 14.0] {
                pen.line(&[(4.0, y), (16.0, y)]);
            }
        }
        "home" => {
            pen.closed(&[(3.0, 9.0), (10.0, 3.0), (17.0, 9.0), (17.0, 17.0), (3.0, 17.0)]);
            pen.rect(8.0, 11.0, 12.0, 17.0);
        }
        "search" => {
            pen.circle(8.5, 8.5, 5.0);
            pen.line(&[(12.5, 12.5), (17.0, 17.0)]);
        }
        "share" => {
            pen.line(&[(10.0, 3.0), (10.0, 13.0)]);
            pen.line(&[(6.5, 6.5), (10.0, 3.0), (13.5, 6.5)]);
            pen.line(&[(5.0, 10.0), (4.0, 10.0), (4.0, 17.0), (16.0, 17.0), (16.0, 10.0), (15.0, 10.0)]);
        }
        "screen-normal" => pen.rect(3.0, 4.0, 17.0, 16.0),
        // View Options: a frame's dashed edges with a ruler's ticks above.
        "view-options" => {
            pen.w = 1.1;
            for (x0, x1) in [(4.0, 6.5), (8.5, 11.5), (13.5, 16.0)] {
                pen.line(&[(x0, 9.0), (x1, 9.0)]);
                pen.line(&[(x0, 17.0), (x1, 17.0)]);
            }
            pen.line(&[(4.0, 9.0), (4.0, 17.0)]);
            pen.line(&[(16.0, 9.0), (16.0, 17.0)]);
            for x in [5.0, 8.0, 11.0, 14.0] {
                pen.line(&[(x, 4.0), (x, 6.0)]);
            }
        }
        "screen-preview" => {
            pen.rect(3.0, 4.0, 17.0, 16.0);
            pen.frect(6.0, 7.0, 14.0, 13.0);
        }
        "align-left" | "align-center" | "align-right" | "align-justify" | "align-justify-all" => {
            let rows = [(3.0, 14.0), (3.0, 17.0), (3.0, 12.0), (3.0, 16.0)];
            for (i, (a, b)) in rows.iter().enumerate() {
                let y = 4.5 + i as f32 * 3.7;
                let w = b - a;
                let (x0, x1) = match name {
                    "align-center" => (10.0 - w / 2.0, 10.0 + w / 2.0),
                    "align-right" => (17.0 - w, 17.0),
                    "align-justify" if i < 3 => (3.0, 17.0),
                    "align-justify-all" => (3.0, 17.0),
                    _ => (*a, *b),
                };
                pen.line(&[(x0, y), (x1, y)]);
            }
        }
        // Story direction: two text columns with a bottom arrow showing column progression.
        "story-dir-ltr" | "story-dir-rtl" => {
            pen.rect(2.5, 3.0, 8.8, 12.0);
            pen.rect(11.2, 3.0, 17.5, 12.0);
            pen.line(&[(3.0, 16.0), (17.0, 16.0)]);
            if name == "story-dir-rtl" {
                pen.line(&[(6.0, 13.5), (3.0, 16.0), (6.0, 18.5)]);
            } else {
                pen.line(&[(14.0, 13.5), (17.0, 16.0), (14.0, 18.5)]);
            }
        }
        // Tab stops: a stem standing on a foot that runs the way the text runs from the stop.
        "tab-left" | "tab-center" | "tab-right" | "tab-char" => {
            pen.w = 1.8;
            pen.line(&[(10.0, 4.0), (10.0, 15.0)]);
            let (x0, x1) = match name {
                "tab-left" => (10.0, 16.0),
                "tab-right" => (4.0, 10.0),
                _ => (5.0, 15.0),
            };
            pen.line(&[(x0, 15.0), (x1, 15.0)]);
            if name == "tab-char" {
                pen.fcircle(14.0, 10.0, 1.4);
            }
        }
        // Position the panel above the text frame: a horseshoe magnet.
        "tab-snap" => {
            pen.w = 1.6;
            let arc: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let a = i as f32 / 12.0 * std::f32::consts::PI;
                    (10.0 + 5.5 * a.cos(), 10.0 + 5.5 * a.sin())
                })
                .collect();
            let mut pts = vec![(15.5, 3.5)];
            pts.extend(arc);
            pts.push((4.5, 3.5));
            pen.line(&pts);
            pen.line(&[(3.0, 5.5), (6.0, 5.5)]);
            pen.line(&[(14.0, 5.5), (17.0, 5.5)]);
        }
        "ref-point" => {
            for i in 0..9 {
                let (x, y) = (4.0 + (i % 3) as f32 * 6.0, 4.0 + (i / 3) as f32 * 6.0);
                pen.rect(x - 1.2, y - 1.2, x + 1.2, y + 1.2);
            }
        }
        "fill-proxy" => pen.frect(3.0, 3.0, 13.0, 13.0),
        "swap" => {
            pen.line(&[(5.0, 15.0), (5.0, 8.0), (8.0, 5.0), (15.0, 5.0)]);
            pen.line(&[(12.5, 2.5), (15.0, 5.0), (12.5, 7.5)]);
            pen.line(&[(2.5, 12.5), (5.0, 15.0), (7.5, 12.5)]);
        }
        "none" => {
            pen.rect(3.0, 3.0, 17.0, 17.0);
            pen.p.line_segment([pen.pt(3.0, 17.0), pen.pt(17.0, 3.0)], Stroke::new(1.6 * pen.s(), Color32::from_rgb(230, 40, 40)));
        }
        "fit-fill" | "fit-content" | "fit-frame" | "fit-center" | "fit-prop" => {
            pen.rect(3.0, 5.0, 17.0, 15.0);
            match name {
                "fit-fill" => pen.frect(5.0, 3.0, 15.0, 17.0),
                "fit-prop" => pen.frect(7.0, 6.5, 13.0, 13.5),
                "fit-content" => pen.frect(4.5, 6.5, 15.5, 13.5),
                "fit-center" => pen.fcircle(10.0, 10.0, 2.0),
                _ => pen.rect(5.0, 7.0, 15.0, 13.0),
            }
        }
        "wrap-none" | "wrap-bbox" | "wrap-contour" | "wrap-jump" | "wrap-next" => {
            match name {
                "wrap-contour" => {
                    pen.ellipse(10.0, 10.0, 4.0, 4.0);
                }
                _ => pen.frect(7.5, 7.5, 12.5, 12.5),
            }
            for y in [3.0, 5.5, 14.5, 17.0] {
                pen.line(&[(3.0, y), (17.0, y)]);
            }
            match name {
                "wrap-none" => pen.line(&[(3.0, 10.0), (17.0, 10.0)]),
                "wrap-bbox" | "wrap-contour" => {
                    pen.line(&[(3.0, 10.0), (5.5, 10.0)]);
                    pen.line(&[(14.5, 10.0), (17.0, 10.0)]);
                }
                _ => {}
            }
        }
        // Pathfinder: a back square (top left) and a front one (bottom right), the result filled.
        "pf-add" | "pf-subtract" | "pf-intersect" | "pf-exclude" | "pf-minus-back" => {
            let (back, front) = ((3.0, 3.0, 13.0, 13.0), (7.0, 7.0, 17.0, 17.0));
            match name {
                "pf-add" => {
                    pen.frect(back.0, back.1, back.2, back.3);
                    pen.frect(front.0, front.1, front.2, front.3);
                }
                "pf-subtract" => {
                    pen.frect(3.0, 3.0, 13.0, 7.0);
                    pen.frect(3.0, 7.0, 7.0, 13.0);
                    pen.rect(front.0, front.1, front.2, front.3);
                }
                "pf-intersect" => {
                    pen.rect(back.0, back.1, back.2, back.3);
                    pen.rect(front.0, front.1, front.2, front.3);
                    pen.frect(7.0, 7.0, 13.0, 13.0);
                }
                "pf-exclude" => {
                    pen.frect(3.0, 3.0, 13.0, 7.0);
                    pen.frect(3.0, 7.0, 7.0, 13.0);
                    pen.frect(13.0, 7.0, 17.0, 17.0);
                    pen.frect(7.0, 13.0, 13.0, 17.0);
                    pen.rect(7.0, 7.0, 13.0, 13.0);
                }
                _ => {
                    pen.rect(back.0, back.1, back.2, back.3);
                    pen.frect(13.0, 7.0, 17.0, 17.0);
                    pen.frect(7.0, 13.0, 13.0, 17.0);
                }
            }
        }
        _ => return false,
    }
    true
}

/// Icons of one family: paints `name` and says whether it is one of them.
fn paint_shapes(pen: &mut Pen, name: &str) -> bool {
    match name {
        // Flex Layout panel (original drawings): direction arrows, wrap, justification, spacing.
        "flex-right" | "flex-left" | "flex-down" | "flex-up" => {
            let pts: [(f32, f32); 5] = match name {
                "flex-right" => [(3.0, 10.0), (16.0, 10.0), (11.5, 6.0), (16.0, 10.0), (11.5, 14.0)],
                "flex-left" => [(17.0, 10.0), (4.0, 10.0), (8.5, 6.0), (4.0, 10.0), (8.5, 14.0)],
                "flex-down" => [(10.0, 3.0), (10.0, 16.0), (6.0, 11.5), (10.0, 16.0), (14.0, 11.5)],
                _ => [(10.0, 17.0), (10.0, 4.0), (6.0, 8.5), (10.0, 4.0), (14.0, 8.5)],
            };
            pen.line(&pts[..2]);
            pen.line(&pts[2..]);
        }
        "flex-wrap" => {
            pen.line(&[(16.0, 4.0), (16.0, 12.0), (5.0, 12.0)]);
            pen.line(&[(8.5, 8.5), (5.0, 12.0), (8.5, 15.5)]);
        }
        "flex-start" | "flex-center" | "flex-end" | "flex-between" | "flex-around" | "flex-evenly" => {
            // Three bars in a box, where the justification puts them.
            pen.rect(1.5, 6.0, 18.5, 14.0);
            let xs: [f32; 3] = match name {
                "flex-start" => [3.0, 6.0, 9.0],
                "flex-center" => [6.5, 9.5, 12.5],
                "flex-end" => [10.0, 13.0, 16.0],
                "flex-between" => [3.0, 9.5, 16.0],
                "flex-around" => [4.5, 9.5, 14.5],
                _ => [5.0, 9.5, 14.0],
            };
            for x in xs {
                pen.frect(x, 7.5, x + 1.8, 12.5);
            }
        }
        "gap-h" => {
            pen.line(&[(3.0, 4.0), (3.0, 16.0)]);
            pen.line(&[(17.0, 4.0), (17.0, 16.0)]);
            pen.line(&[(5.5, 10.0), (14.5, 10.0)]);
            pen.line(&[(8.0, 7.5), (5.5, 10.0), (8.0, 12.5)]);
            pen.line(&[(12.0, 7.5), (14.5, 10.0), (12.0, 12.5)]);
        }
        "gap-v" => {
            pen.line(&[(4.0, 3.0), (16.0, 3.0)]);
            pen.line(&[(4.0, 17.0), (16.0, 17.0)]);
            pen.line(&[(10.0, 5.5), (10.0, 14.5)]);
            pen.line(&[(7.5, 8.0), (10.0, 5.5), (12.5, 8.0)]);
            pen.line(&[(7.5, 12.0), (10.0, 14.5), (12.5, 12.0)]);
        }
        "panel-flex" => {
            pen.rect(2.5, 3.5, 17.5, 16.5);
            pen.frect(5.0, 6.0, 8.5, 14.0);
            pen.frect(11.5, 6.0, 15.0, 14.0);
            pen.line(&[(8.5, 10.0), (11.5, 10.0)]);
        }
        // Pathfinder panel › Paths: a join point, a path opened and one closed, two opposed arrows.
        "path-join" => {
            pen.line(&[(3.0, 16.0), (5.0, 12.0), (10.0, 10.0)]);
            pen.line(&[(10.0, 10.0), (15.0, 8.0), (17.0, 4.0)]);
            pen.fcircle(10.0, 10.0, 2.2);
        }
        "path-open" | "path-close" => {
            let gap = if name == "path-open" { 0.9 } else { 0.0 };
            let n = 28;
            let pts: Vec<(f32, f32)> = (0..=n)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + gap / 2.0 + (std::f32::consts::TAU - gap) * i as f32 / n as f32;
                    (10.0 + 6.5 * a.cos(), 10.5 + 6.5 * a.sin())
                })
                .collect();
            pen.line(&pts);
            if name == "path-open" {
                pen.frect(11.0, 2.5, 14.0, 5.5);
                pen.frect(6.0, 2.5, 9.0, 5.5);
            } else {
                pen.fcircle(10.0, 4.0, 1.8);
            }
        }
        "path-reverse" => {
            pen.line(&[(3.0, 7.0), (16.0, 7.0)]);
            pen.line(&[(13.0, 4.0), (16.5, 7.0), (13.0, 10.0)]);
            pen.line(&[(17.0, 13.0), (4.0, 13.0)]);
            pen.line(&[(7.0, 10.0), (3.5, 13.0), (7.0, 16.0)]);
        }
        // Pathfinder panel › Convert Shape: the shape outlined.
        "shape-rect" => pen.rect(3.0, 5.0, 17.0, 15.0),
        "shape-rounded" | "shape-beveled" | "shape-inverse" => {
            let (x0, y0, x1, y1, r): (f32, f32, f32, f32, f32) = (3.0, 5.0, 17.0, 15.0, 3.5);
            // Clockwise from the top left: each corner's two ends, and the centre of its arc
            // (inside for a rounded corner, the corner itself for an inverse rounded one).
            let corners = [
                ((x0, y0), (x0, y0 + r), (x0 + r, y0), (x0 + r, y0 + r)),
                ((x1, y0), (x1 - r, y0), (x1, y0 + r), (x1 - r, y0 + r)),
                ((x1, y1), (x1, y1 - r), (x1 - r, y1), (x1 - r, y1 - r)),
                ((x0, y1), (x0 + r, y1), (x0, y1 - r), (x0 + r, y1 - r)),
            ];
            let mut pts = Vec::new();
            for (corner, a, b, inner) in corners {
                if name == "shape-beveled" {
                    pts.extend([a, b]);
                    continue;
                }
                let c = if name == "shape-inverse" { corner } else { inner };
                let a0 = (a.1 - c.1).atan2(a.0 - c.0);
                let mut d = (b.1 - c.1).atan2(b.0 - c.0) - a0;
                if d > std::f32::consts::PI {
                    d -= std::f32::consts::TAU;
                } else if d < -std::f32::consts::PI {
                    d += std::f32::consts::TAU;
                }
                pts.extend((0..=6).map(|k| {
                    let t = a0 + d * k as f32 / 6.0;
                    (c.0 + r * t.cos(), c.1 + r * t.sin())
                }));
            }
            pen.closed(&pts);
        }
        "shape-ellipse" => pen.ellipse(10.0, 10.0, 7.5, 5.0),
        "shape-triangle" => pen.closed(&[(10.0, 3.5), (17.0, 16.0), (3.0, 16.0)]),
        "shape-polygon" => pen.closed(&[(6.5, 4.0), (13.5, 4.0), (17.0, 10.0), (13.5, 16.0), (6.5, 16.0), (3.0, 10.0)]),
        "shape-line" => pen.line(&[(4.0, 16.0), (16.0, 4.0)]),
        "shape-orthogonal" => {
            pen.line(&[(10.0, 3.0), (10.0, 17.0)]);
            pen.line(&[(3.0, 10.0), (17.0, 10.0)]);
        }
        // Convert Point (Pathfinder panel, Properties › Convert Points): the anchor square on its
        // path. Plain and Corner sit on a corner, Corner with a knob on each arm; Smooth and
        // Symmetrical sit on a curve with a straight handle through them, its arms equal for
        // Symmetrical.
        "point-plain" | "point-corner" => {
            pen.line(&[(17.0, 6.0), (6.0, 6.0), (6.0, 17.0)]);
            if name == "point-corner" {
                pen.fcircle(13.0, 6.0, 1.8);
                pen.fcircle(6.0, 13.0, 1.8);
            }
            pen.frect(4.0, 4.0, 8.0, 8.0);
        }
        "point-smooth" | "point-symmetrical" => {
            // A curve through the anchor (a quadratic sampled as a polyline), and the handle.
            let ((p0, p2), (h0, h1)) = if name == "point-smooth" {
                (((3.0, 6.5), (12.5, 18.0)), ((5.0, 4.0), (15.5, 15.5)))
            } else {
                (((7.0, 18.0), (17.5, 6.0)), ((5.0, 15.0), (15.0, 5.0)))
            };
            let m = (10.0f32, 10.0f32);
            let c = (2.0 * m.0 - (p0.0 + p2.0) / 2.0, 2.0 * m.1 - (p0.1 + p2.1) / 2.0);
            let curve: Vec<(f32, f32)> = (0..=12)
                .map(|k| {
                    let t = k as f32 / 12.0;
                    let u = 1.0 - t;
                    (u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p2.0, u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p2.1)
                })
                .collect();
            pen.line(&curve);
            pen.line(&[h0, h1]);
            for (x, y) in [h0, h1] {
                pen.frect(x - 1.4, y - 1.4, x + 1.4, y + 1.4);
            }
            pen.frect(8.2, 8.2, 11.8, 11.8);
        }
        // ---- Properties panel glyphs (original drawings)
        "clock" => {
            pen.circle(10.0, 10.0, 7.5);
            pen.line(&[(10.0, 5.5), (10.0, 10.0), (13.5, 12.5)]);
        }
        "preset-save" => {
            pen.line(&[(3.0, 11.0), (3.0, 17.0), (17.0, 17.0), (17.0, 11.0)]);
            pen.line(&[(10.0, 3.0), (10.0, 13.0)]);
            pen.line(&[(6.5, 9.5), (10.0, 13.0), (13.5, 9.5)]);
        }
        _ => return false,
    }
    true
}

/// Icons of one family: paints `name` and says whether it is one of them.
fn paint_page(pen: &mut Pen, name: &str) -> bool {
    match name {
        "orient-portrait" => {
            pen.rect(5.5, 3.0, 14.5, 17.0);
            pen.fcircle(10.0, 8.0, 1.8);
            pen.frect(7.5, 11.0, 12.5, 15.0);
        }
        "orient-landscape" => {
            pen.rect(3.0, 5.5, 17.0, 14.5);
            pen.fcircle(13.0, 10.0, 1.8);
            pen.frect(5.0, 8.0, 9.0, 12.0);
        }
        // Binding: a folded leaf leaning the way the pages turn, its back page showing behind the
        // spine, and an arrow on it slanted with its top edge.
        "bind-ltr" | "bind-rtl" => {
            let rtl = name == "bind-rtl";
            let m = |x: f32| if rtl { 20.0 - x } else { x };
            pen.w = 1.3;
            pen.closed(&[(m(5.6), 4.7), (m(14.7), 6.0), (m(14.7), 18.0), (m(5.6), 16.3)]);
            pen.line(&[(m(5.6), 4.7), (m(12.5), 2.3), (m(12.5), 5.7)]);
            pen.w = 1.8;
            if rtl {
                pen.line(&[(12.6, 11.29), (8.28, 11.85)]);
                pen.line(&[(9.89, 8.8), (8.0, 11.86), (10.21, 14.3)]);
            } else {
                pen.line(&[(11.82, 11.85), (7.5, 11.29)]);
                pen.line(&[(9.89, 14.3), (12.1, 11.86), (10.21, 8.8)]);
            }
        }
        "page-count" => {
            pen.closed(&[(10.0, 5.0), (3.0, 3.0), (3.0, 15.0), (10.0, 17.0)]);
            pen.closed(&[(10.0, 5.0), (17.0, 3.0), (17.0, 15.0), (10.0, 17.0)]);
            pen.line(&[(10.0, 2.0), (10.0, 18.0)]);
        }
        "margin-top" => {
            pen.frect(2.0, 3.0, 18.0, 7.0);
            pen.rect(2.5, 9.0, 17.5, 17.0);
        }
        "margin-bottom" => {
            pen.rect(2.5, 3.0, 17.5, 11.0);
            pen.frect(2.0, 13.0, 18.0, 17.0);
        }
        "margin-inside" => {
            pen.frect(2.0, 3.0, 6.0, 17.0);
            pen.rect(8.0, 3.5, 17.5, 16.5);
        }
        "margin-outside" => {
            pen.rect(2.5, 3.5, 12.0, 16.5);
            pen.frect(14.0, 3.0, 18.0, 17.0);
        }
        "link" | "link-broken" => {
            let broken = name == "link-broken";
            let (a, b) = if broken { (7.5, 12.5) } else { (9.0, 11.0) };
            pen.closed(&[(8.0, 3.0), (12.0, 3.0), (12.0, a), (8.0, a)]);
            pen.closed(&[(8.0, b), (12.0, b), (12.0, 17.0), (8.0, 17.0)]);
            if broken {
                pen.line(&[(4.0, 4.0), (16.0, 16.0)]);
            } else {
                pen.line(&[(10.0, 6.0), (10.0, 14.0)]);
            }
        }
        "rulers" => {
            pen.closed(&[(3.0, 3.0), (17.0, 3.0), (17.0, 7.0), (7.0, 7.0), (7.0, 17.0), (3.0, 17.0)]);
            for k in 0..4 {
                let v = 9.0 + k as f32 * 2.2;
                pen.line(&[(v, 3.0), (v, 5.0)]);
                pen.line(&[(3.0, v), (5.0, v)]);
            }
        }
        // Do Not Align to Baseline Grid: ragged lines of text, free of any grid.
        "grid-none" => {
            for (y, x1) in [(5.0, 17.0), (8.5, 12.0), (12.0, 17.0), (15.5, 14.0)] {
                pen.line(&[(3.0, y), (x1, y)]);
            }
        }
        "grid-baseline" => {
            pen.rect(3.0, 3.0, 17.0, 17.0);
            for y in [6.5, 10.0, 13.5] {
                pen.line(&[(3.0, y), (17.0, y)]);
            }
        }
        "grid-document" => {
            pen.rect(3.0, 3.0, 17.0, 17.0);
            for v in [7.7, 12.3] {
                pen.line(&[(3.0, v), (17.0, v)]);
                pen.line(&[(v, 3.0), (v, 17.0)]);
            }
        }
        "guides-show" | "guides-lock" | "guides-smart" => {
            pen.line(&[(6.0, 2.0), (6.0, 18.0)]);
            pen.line(&[(10.0, 2.0), (10.0, 18.0)]);
            pen.line(&[(2.0, 7.0), (14.0, 7.0)]);
            pen.line(&[(2.0, 12.0), (14.0, 12.0)]);
            match name {
                "guides-lock" => {
                    pen.frect(12.5, 13.5, 18.0, 18.0);
                    pen.line(&[(13.5, 13.5), (13.5, 11.5), (17.0, 11.5), (17.0, 13.5)]);
                }
                "guides-smart" => {
                    pen.fill(&[(16.5, 9.0), (13.0, 14.0), (16.5, 14.0)]);
                    pen.fill(&[(15.0, 14.0), (18.0, 14.0), (14.5, 19.0)]);
                }
                _ => {}
            }
        }
        // Properties › Align To, one glyph per target, with the drop-down mark: a page with its
        // margins, a page, a spread of two pages, a key object drawn bold.
        "align-to-margins" | "align-to-page" | "align-to-spread" | "align-to-key" => {
            match name {
                "align-to-margins" => {
                    pen.closed(&[(4.0, 2.5), (11.5, 2.5), (14.5, 5.5), (14.5, 16.0), (4.0, 16.0)]);
                    pen.w = 1.0;
                    pen.rect(6.5, 6.0, 12.0, 13.5);
                }
                "align-to-page" => {
                    pen.closed(&[(4.0, 2.5), (11.5, 2.5), (14.5, 5.5), (14.5, 16.0), (4.0, 16.0)]);
                    pen.line(&[(11.5, 2.5), (11.5, 5.5), (14.5, 5.5)]);
                }
                "align-to-spread" => {
                    pen.rect(1.5, 4.0, 8.5, 15.0);
                    pen.rect(8.5, 4.0, 15.5, 15.0);
                }
                _ => {
                    pen.rect(3.0, 4.0, 15.0, 14.0);
                    pen.frect(3.0, 4.0, 15.0, 6.0);
                    pen.frect(3.0, 12.0, 15.0, 14.0);
                    pen.frect(3.0, 4.0, 5.0, 14.0);
                    pen.frect(13.0, 4.0, 15.0, 14.0);
                }
            }
            pen.fill(&[(16.0, 17.0), (19.5, 17.0), (17.75, 19.0)]);
        }
        "align-to" | "frame-dashed" => {
            pen.w = 1.0;
            for (a, b) in [((3.0, 3.0), (15.0, 3.0)), ((15.0, 3.0), (15.0, 15.0)), ((15.0, 15.0), (3.0, 15.0)), ((3.0, 15.0), (3.0, 3.0))] {
                let n = 4;
                for k in 0..n {
                    let f0 = k as f32 / n as f32;
                    let f1 = f0 + 0.6 / n as f32;
                    pen.line(&[(a.0 + (b.0 - a.0) * f0, a.1 + (b.1 - a.1) * f0), (a.0 + (b.0 - a.0) * f1, a.1 + (b.1 - a.1) * f1)]);
                }
            }
            pen.fill(&[(16.0, 17.0), (19.5, 17.0), (17.75, 19.0)]);
        }
        "objalign-left" | "objalign-hcenter" | "objalign-right" => {
            let x = match name {
                "objalign-left" => 4.0,
                "objalign-hcenter" => 10.0,
                _ => 16.0,
            };
            pen.line(&[(x, 2.0), (x, 18.0)]);
            let (a0, a1, b0, b1) = match name {
                "objalign-left" => (4.0, 15.0, 4.0, 11.0),
                "objalign-hcenter" => (4.5, 15.5, 6.5, 13.5),
                _ => (5.0, 16.0, 9.0, 16.0),
            };
            pen.frect(a0, 4.5, a1, 8.5);
            pen.frect(b0, 11.5, b1, 15.5);
        }
        "objalign-top" | "objalign-vcenter" | "objalign-bottom" => {
            let y = match name {
                "objalign-top" => 4.0,
                "objalign-vcenter" => 10.0,
                _ => 16.0,
            };
            pen.line(&[(2.0, y), (18.0, y)]);
            let (a0, a1, b0, b1) = match name {
                "objalign-top" => (4.0, 15.0, 4.0, 11.0),
                "objalign-vcenter" => (4.5, 15.5, 6.5, 13.5),
                _ => (5.0, 16.0, 9.0, 16.0),
            };
            pen.frect(4.5, a0, 8.5, a1);
            pen.frect(11.5, b0, 15.5, b1);
        }
        "palign-left"
        | "palign-center"
        | "palign-right"
        | "palign-justify-left"
        | "palign-justify-center"
        | "palign-justify-right"
        | "palign-justify-all"
        | "palign-spine-towards"
        | "palign-spine-away" => {
            pen.w = 1.1;
            let rows = 5;
            for i in 0..rows {
                let y = 4.0 + i as f32 * 3.0;
                let last = i == rows - 1;
                let short = [14.0, 11.0, 13.0, 10.0, 12.0][i];
                let (x0, x1) = match name {
                    "palign-left" => (3.0, 3.0 + short),
                    "palign-center" => (10.0 - short / 2.0, 10.0 + short / 2.0),
                    "palign-right" => (17.0 - short, 17.0),
                    "palign-justify-left" if last => (3.0, 11.0),
                    "palign-justify-center" if last => (6.0, 14.0),
                    "palign-justify-right" if last => (9.0, 17.0),
                    "palign-spine-towards" => (if i % 2 == 0 { 3.0 } else { 6.0 }, 14.0),
                    "palign-spine-away" => (3.0, if i % 2 == 0 { 14.0 } else { 11.0 }),
                    _ => (3.0, 17.0),
                };
                pen.line(&[(x0, y), (x1, y)]);
            }
            if name == "palign-spine-towards" || name == "palign-spine-away" {
                pen.line(&[(17.0, 2.0), (17.0, 18.0)]);
            }
            if name == "palign-spine-away" {
                pen.line(&[(15.5, 2.0), (15.5, 18.0)]);
            }
        }
        // Paragraph Direction: the pilcrow, with an arrow beside it at its middle pointing the way
        // its lines run (on its right for left to right, on its left for right to left).
        "pdir-ltr" | "pdir-rtl" => {
            let rtl = name == "pdir-rtl";
            // The pilcrow, drawn as text like the other ¶ icons; moved right for right to left.
            pen.text(if rtl { 14.4 } else { 6.29 }, 9.25, "¶", 14.0);
            pen.w = 1.5;
            let m = |x: f32| if rtl { 20.0 - x } else { x };
            pen.line(&[(m(11.1), 10.0), (m(16.6), 10.0)]);
            pen.line(&[(m(14.4), 7.9), (m(16.6), 10.0), (m(14.4), 12.1)]);
        }
        _ => return false,
    }
    true
}

/// Icons of one family: paints `name` and says whether it is one of them.
fn paint_text(pen: &mut Pen, name: &str) -> bool {
    match name {
        "text-columns" => {
            pen.rect(2.5, 3.5, 17.5, 16.5);
            pen.line(&[(7.5, 3.5), (7.5, 16.5)]);
            pen.line(&[(12.5, 3.5), (12.5, 16.5)]);
        }
        "text-gutter" => {
            pen.rect(2.5, 3.5, 17.5, 16.5);
            pen.line(&[(8.0, 3.5), (8.0, 16.5)]);
            pen.line(&[(12.0, 3.5), (12.0, 16.5)]);
            pen.line(&[(9.0, 10.0), (11.0, 10.0)]);
        }
        "text-inset" => {
            // A frame with the text area set in from each of its sides.
            pen.rect(2.5, 2.5, 17.5, 17.5);
            pen.rect(6.5, 6.5, 13.5, 13.5);
            pen.line(&[(10.0, 2.5), (10.0, 6.5)]);
            pen.line(&[(10.0, 13.5), (10.0, 17.5)]);
            pen.line(&[(2.5, 10.0), (6.5, 10.0)]);
            pen.line(&[(13.5, 10.0), (17.5, 10.0)]);
        }
        "text-autosize" => {
            // A frame of two text lines whose bottom edge grows down with the text.
            pen.line(&[(2.5, 11.5), (2.5, 2.5), (17.5, 2.5), (17.5, 11.5)]);
            pen.line(&[(5.5, 5.5), (14.5, 5.5)]);
            pen.line(&[(5.5, 8.5), (14.5, 8.5)]);
            pen.line(&[(10.0, 10.5), (10.0, 15.0)]);
            pen.fill(&[(7.0, 14.5), (13.0, 14.5), (10.0, 18.0)]);
        }
        "vjust-top" | "vjust-center" | "vjust-bottom" | "vjust-justify" => {
            // A frame with three lines of text at its top, middle or bottom, or spread over it.
            pen.rect(2.5, 2.5, 17.5, 17.5);
            let ys = match name {
                "vjust-top" => [5.5, 8.0, 10.5],
                "vjust-center" => [7.5, 10.0, 12.5],
                "vjust-bottom" => [9.5, 12.0, 14.5],
                _ => [5.5, 10.0, 14.5],
            };
            for y in ys {
                pen.line(&[(5.0, y), (15.0, y)]);
            }
        }
        "small-caps" => {
            // Two original T shapes share a baseline; no phonetic small-cap glyph is required.
            pen.line(&[(3.0, 5.0), (10.0, 5.0)]);
            pen.line(&[(6.5, 5.0), (6.5, 15.0)]);
            pen.line(&[(12.0, 8.0), (17.0, 8.0)]);
            pen.line(&[(14.5, 8.0), (14.5, 15.0)]);
        }
        "font-size" => {
            pen.text(6.0, 12.5, "T", 10.0);
            pen.text(13.0, 10.5, "T", 17.0);
        }
        "leading" => {
            pen.text(13.0, 6.0, "A", 9.0);
            pen.text(13.0, 14.5, "A", 9.0);
            pen.line(&[(4.0, 3.0), (4.0, 17.0)]);
            pen.line(&[(2.5, 5.0), (4.0, 3.0), (5.5, 5.0)]);
            pen.line(&[(2.5, 15.0), (4.0, 17.0), (5.5, 15.0)]);
        }
        "kerning" | "tracking" => {
            pen.text(10.0, 8.0, "VA", 10.0);
            if name == "kerning" {
                pen.line(&[(10.0, 13.0), (10.0, 18.0)]);
                pen.line(&[(4.0, 15.5), (16.0, 15.5)]);
            } else {
                pen.line(&[(3.0, 15.5), (17.0, 15.5)]);
                pen.line(&[(5.0, 13.5), (3.0, 15.5), (5.0, 17.5)]);
                pen.line(&[(15.0, 13.5), (17.0, 15.5), (15.0, 17.5)]);
            }
        }
        // A box with one corner marked (Top Left, Top Right, Bottom Left, Bottom Right Corner).
        "corner-tl" | "corner-tr" | "corner-bl" | "corner-br" => {
            pen.w = 1.0;
            pen.rect(4.0, 4.0, 16.0, 16.0);
            let (x, y) = match name {
                "corner-tl" => (2.5, 2.5),
                "corner-tr" => (13.5, 2.5),
                "corner-bl" => (2.5, 13.5),
                _ => (13.5, 13.5),
            };
            pen.frect(x, y, x + 4.0, y + 4.0);
        }
        "vscale" => {
            pen.text(13.0, 10.5, "T", 15.0);
            pen.line(&[(4.0, 3.0), (4.0, 17.0)]);
            pen.line(&[(2.5, 5.0), (4.0, 3.0), (5.5, 5.0)]);
            pen.line(&[(2.5, 15.0), (4.0, 17.0), (5.5, 15.0)]);
        }
        "hscale" => {
            pen.text(10.0, 8.0, "T", 13.0);
            pen.line(&[(3.0, 16.5), (17.0, 16.5)]);
            pen.line(&[(5.0, 14.5), (3.0, 16.5), (5.0, 18.5)]);
            pen.line(&[(15.0, 14.5), (17.0, 16.5), (15.0, 18.5)]);
        }
        "baseline-shift" => {
            pen.text(7.0, 11.0, "A", 13.0);
            pen.text(15.5, 5.5, "a", 8.0);
            pen.line(&[(15.5, 17.5), (15.5, 10.0)]);
            pen.line(&[(13.5, 12.0), (15.5, 10.0), (17.5, 12.0)]);
        }
        "skew" => {
            pen.w = 1.8;
            pen.line(&[(7.0, 4.0), (17.0, 4.0)]);
            pen.line(&[(12.0, 4.0), (8.0, 17.0)]);
        }
        "indent-left" | "indent-right" | "indent-first" | "indent-last" => {
            // Text lines, and an arrow at the side (or line) indented.
            let (x0, x1) = match name {
                "indent-left" => (9.0, 18.0),
                "indent-right" => (2.0, 11.0),
                _ => (2.0, 18.0),
            };
            for (k, y) in [4.0, 8.0, 12.0, 16.0].into_iter().enumerate() {
                let (a, z) = match (name, k) {
                    ("indent-first", 0) => (9.0, x1),
                    ("indent-last", 3) => (x0, 11.0),
                    _ => (x0, x1),
                };
                pen.line(&[(a, y), (z, y)]);
            }
            let (y, from, to) = match name {
                "indent-left" => (10.0, 2.0, 7.0),
                "indent-right" => (10.0, 18.0, 13.0),
                "indent-first" => (4.0, 2.0, 7.0),
                _ => (16.0, 18.0, 13.0),
            };
            pen.line(&[(from, y), (to, y)]);
            let d = if to > from { -2.0 } else { 2.0 };
            pen.line(&[(to + d, y - 2.0), (to, y), (to + d, y + 2.0)]);
        }
        "space-before" | "space-after" => {
            let before = name == "space-before";
            let (bar, lines) = if before { (3.0, [11.0, 14.5, 18.0]) } else { (17.0, [2.0, 5.5, 9.0]) };
            pen.line(&[(2.0, bar), (18.0, bar)]);
            for y in lines {
                pen.line(&[(8.0, y), (18.0, y)]);
            }
            let (a, z) = if before { (5.0, 10.0) } else { (10.0, 15.0) };
            pen.line(&[(4.0, a), (4.0, z)]);
            pen.line(&[(2.5, a + 1.5), (4.0, a), (5.5, a + 1.5)]);
            pen.line(&[(2.5, z - 1.5), (4.0, z), (5.5, z - 1.5)]);
        }
        // Space Between Paragraphs Using Same Style: two paragraphs and the space between them.
        "space-same" => {
            for y in [2.0, 5.0, 15.0, 18.0] {
                pen.line(&[(8.0, y), (18.0, y)]);
            }
            pen.line(&[(4.0, 6.5), (4.0, 13.5)]);
            pen.line(&[(2.5, 8.0), (4.0, 6.5), (5.5, 8.0)]);
            pen.line(&[(2.5, 12.0), (4.0, 13.5), (5.5, 12.0)]);
        }
        "drop-lines" | "drop-chars" => {
            pen.text(5.5, 8.0, "A", 14.0);
            if name == "drop-chars" {
                pen.text(13.5, 4.5, "a", 8.0);
            }
            for (y, x) in [(if name == "drop-chars" { 8.5 } else { 3.5 }, 11.0), (8.5, 11.0), (13.5, 11.0), (17.5, 2.0)] {
                if name == "drop-lines" || y > 5.0 {
                    pen.line(&[(x, y), (18.0, y)]);
                }
            }
        }
        "corner" => {
            pen.w = 1.0;
            for (x, y) in [(3.0, 3.0), (14.0, 3.0), (3.0, 14.0), (14.0, 14.0)] {
                pen.frect(x, y, x + 3.0, y + 3.0);
            }
            pen.line(&[(7.0, 4.5), (13.0, 4.5)]);
            pen.line(&[(7.0, 15.5), (13.0, 15.5)]);
            pen.line(&[(4.5, 7.0), (4.5, 13.0)]);
            pen.line(&[(15.5, 7.0), (15.5, 13.0)]);
        }
        "opacity" => {
            for i in 0..4 {
                for j in 0..4 {
                    if (i + j) % 2 == 0 {
                        pen.frect(3.0 + i as f32 * 3.5, 3.0 + j as f32 * 3.5, 6.5 + i as f32 * 3.5, 6.5 + j as f32 * 3.5);
                    }
                }
            }
            pen.w = 0.8;
            pen.rect(3.0, 3.0, 17.0, 17.0);
        }
        "fx" => {
            pen.text(9.0, 10.0, "fx", 11.0);
            pen.fill(&[(16.0, 15.0), (19.0, 15.0), (17.5, 17.0)]);
        }
        "bullets" => {
            for (k, y) in [5.0, 10.0, 15.0].iter().enumerate() {
                pen.fcircle(4.0, *y, 1.5);
                pen.line(&[(7.5, *y), (if k == 1 { 14.0 } else { 17.0 }, *y)]);
            }
        }
        "numbering" => {
            for (k, y) in [5.0, 10.0, 15.0].iter().enumerate() {
                pen.text(4.0, *y, ["1", "2", "3"][k], 6.0);
                pen.line(&[(7.5, *y), (if k == 1 { 14.0 } else { 17.0 }, *y)]);
            }
        }
        // Paragraph shading: a square with a checked fill (the Control panel's Shading).
        "para-shading" => {
            pen.w = 1.0;
            pen.rect(4.0, 4.0, 16.0, 16.0);
            pen.frect(4.0, 4.0, 10.0, 10.0);
            pen.frect(10.0, 10.0, 16.0, 16.0);
        }
        // Paragraph border: a box with its corner drawn heavy (the Control panel's Border).
        "para-border" => {
            pen.w = 1.0;
            pen.rect(4.0, 4.0, 16.0, 16.0);
            pen.w = 2.5;
            pen.line(&[(5.0, 12.0), (5.0, 5.0), (12.0, 5.0)]);
        }
        "pilcrow-menu" => {
            pen.text(9.0, 10.0, "¶", 14.0);
            pen.fill(&[(14.0, 15.0), (17.0, 15.0), (15.5, 17.0)]);
        }
        "style-new" => {
            pen.rect(4.0, 4.0, 16.0, 16.0);
            pen.line(&[(10.0, 7.0), (10.0, 13.0)]);
            pen.line(&[(7.0, 10.0), (13.0, 10.0)]);
        }
        "style-clear" => {
            pen.text(8.0, 10.0, "¶", 13.0);
            pen.line(&[(13.0, 5.0), (17.0, 9.0)]);
            pen.line(&[(17.0, 5.0), (13.0, 9.0)]);
        }
        "style-load" => {
            pen.line(&[(2.0, 8.0), (9.0, 8.0)]);
            pen.line(&[(6.5, 5.5), (9.0, 8.0), (6.5, 10.5)]);
            pen.closed(&[(11.0, 3.0), (17.0, 3.0), (17.0, 17.0), (8.0, 17.0), (8.0, 12.0)]);
        }
        "grip" => {
            for i in 0..3 {
                for j in 0..2 {
                    pen.fcircle(8.0 + j as f32 * 4.0, 5.0 + i as f32 * 5.0, 1.1);
                }
            }
        }
        "fit-text" => {
            pen.line(&[(10.0, 2.0), (10.0, 18.0)]);
            pen.line(&[(7.0, 5.0), (10.0, 2.0), (13.0, 5.0)]);
            pen.line(&[(7.0, 15.0), (10.0, 18.0), (13.0, 15.0)]);
            pen.line(&[(3.0, 8.0), (7.0, 8.0)]);
            pen.line(&[(3.0, 12.0), (7.0, 12.0)]);
            pen.line(&[(13.0, 8.0), (17.0, 8.0)]);
            pen.line(&[(13.0, 12.0), (17.0, 12.0)]);
        }
        "frame-options" | "content-collector-frame" => {
            pen.w = 1.1;
            pen.rect(3.0, 3.0, 17.0, 17.0);
            pen.line(&[(6.0, 7.0), (14.0, 7.0)]);
            pen.line(&[(6.0, 10.0), (14.0, 10.0)]);
            pen.line(&[(6.0, 13.0), (11.0, 13.0)]);
        }
        "default-colors" => {
            pen.w = 1.2;
            pen.p.rect_filled(Rect::from_min_max(pen.pt(8.0, 8.0), pen.pt(19.0, 19.0)), 0.0, Color32::BLACK);
            pen.p.rect_filled(Rect::from_min_max(pen.pt(11.0, 11.0), pen.pt(16.0, 16.0)), 0.0, Color32::from_gray(0x53));
            pen.rect(8.0, 8.0, 19.0, 19.0);
            pen.p.rect_filled(Rect::from_min_max(pen.pt(1.0, 1.0), pen.pt(12.0, 12.0)), 0.0, Color32::WHITE);
            pen.p.line_segment([pen.pt(1.0, 12.0), pen.pt(12.0, 1.0)], Stroke::new(1.2 * pen.s(), Color32::from_rgb(230, 30, 30)));
            pen.rect(1.0, 1.0, 12.0, 12.0);
        }
        "format-container" => pen.rect(4.0, 4.0, 16.0, 16.0),
        "format-text" => pen.text(10.0, 10.5, "T", 15.0),
        "panel-datamerge" => {
            pen.w = 1.2;
            pen.rect(3.0, 2.0, 17.0, 18.0);
            pen.line(&[(3.0, 6.0), (17.0, 6.0)]);
            pen.line(&[(6.5, 10.0), (8.5, 13.5), (6.5, 13.5)]);
            pen.line(&[(13.5, 10.0), (11.5, 13.5), (13.5, 13.5)]);
            pen.line(&[(9.2, 15.0), (11.0, 9.0)]);
        }
        "screen-mode" => {
            pen.rect(3.0, 4.0, 17.0, 16.0);
            pen.line(&[(3.0, 7.0), (17.0, 7.0)]);
        }
        // Find/Change's Specify Attributes: a letter under a magnifier.
        "find-format" => {
            pen.text(7.5, 8.5, "A", 12.0);
            pen.circle(13.0, 13.0, 3.2);
            pen.line(&[(15.3, 15.3), (18.0, 18.0)]);
        }
        "info" => {
            pen.circle(10.0, 10.0, 7.0);
            pen.fcircle(10.0, 6.6, 1.0);
            pen.line(&[(10.0, 9.0), (10.0, 14.2)]);
        }
        _ => return false,
    }
    true
}

/// Paint icon `name` into `r`.
pub fn paint(p: &Painter, r: Rect, name: &str, c: Color32) {
    let mut pen = Pen { p, r, c, w: 1.3 };
    if !(paint_tools(&mut pen, name)
        || paint_panels(&mut pen, name)
        || paint_shapes(&mut pen, name)
        || paint_page(&mut pen, name)
        || paint_text(&mut pen, name))
    {
        pen.rect(4.0, 4.0, 16.0, 16.0);
    }
}

/// An icon-sized clickable button. Returns the response.
pub fn button(ui: &mut egui::Ui, name: &str, size: f32, selected: bool, tip: &str) -> egui::Response {
    let t = crate::theme::Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(r, 3.0, t.tool_active);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hover);
    }
    let pad = size * 0.16;
    paint(ui.painter(), r.shrink(pad), name, if selected { t.text_strong } else { t.icon });
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, tip));
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_ui(|ui| {
            crate::rtl::label(ui, tip);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ui::primitives::has_icon;

    /// The icon names of the app's name tables: the panels, the tools and the value-to-icon maps.
    fn tabled_names() -> Vec<&'static str> {
        use crate::panels::properties::{FITTINGS, WRAP_MODES, align_to_icon, direction_icon};
        let mut names: Vec<&'static str> = crate::dock::all_panels().map(|p| p.2).collect();
        names.extend(designcraft_tools::TOOL_GROUPS.iter().flat_map(|g| g.iter()).map(|t| t.icon));
        names.extend(crate::panels::tabs::ALIGNS.iter().map(|(a, _)| crate::panels::tabs::tab_icon(*a)));
        names.extend(["leftToRight", "rightToLeft"].map(|d| direction_icon(d).0));
        names.extend(["selection", "keyObject", "margins", "page", "spread"].map(align_to_icon));
        names.extend(FITTINGS.iter().map(|f| f.0));
        names.extend(WRAP_MODES.iter().map(|m| m.0));
        names
    }

    /// Every icon name of the app's tables is in the registered set; a name without a document would draw nothing.
    #[test]
    fn every_tabled_icon_is_registered() {
        register();
        register();
        let missing: Vec<&str> = tabled_names().into_iter().filter(|n| !has_icon(&id(n))).collect();
        assert!(missing.is_empty(), "icons not in the registered set: {missing:?}");
        assert!(!has_icon(&id("no-such-icon")), "an unknown name resolves");
    }

    /// Each panel and each tool shows its own drawing: no two distinct names among them share a document.
    #[test]
    fn panel_and_tool_icons_are_pairwise_different_documents() {
        let mut names: Vec<&str> = crate::dock::all_panels().map(|p| p.2).collect();
        names.extend(designcraft_tools::TOOL_GROUPS.iter().flat_map(|g| g.iter()).map(|t| t.icon));
        names.sort_unstable();
        names.dedup();
        let document = |name: &str| -> Vec<u8> {
            let wanted = id(name);
            let (_, svg) = ICONS.iter().find(|(n, _)| *n == wanted.name()).unwrap_or_else(|| panic!("{name} is not in the set"));
            svg.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect()
        };
        let docs: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (*n, document(n))).collect();
        for (i, (a, da)) in docs.iter().enumerate() {
            for (b, db) in &docs[i + 1..] {
                assert_ne!(da, db, "{a} and {b} are the same drawing");
            }
        }
    }

    /// What icon `name` paints into a 20×20 rect, as the painter's shape list.
    fn drawing(name: &str) -> String {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "en");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), Rect::from_min_size(pos2(0.0, 0.0), vec2(20.0, 20.0)), name, Color32::WHITE);
        });
        out.textures_delta.clear();
        format!("{:?}", out.shapes.iter().map(|s| &s.shape).collect::<Vec<_>>())
    }

    /// The Pathfinder panel's icons are all drawn, and all differ.
    #[test]
    fn pathfinder_panel_icons_are_drawn() {
        let names = [
            "path-join",
            "path-open",
            "path-close",
            "path-reverse",
            "shape-rect",
            "shape-rounded",
            "shape-beveled",
            "shape-inverse",
            "shape-ellipse",
            "shape-triangle",
            "shape-polygon",
            "shape-line",
            "shape-orthogonal",
            "point-plain",
            "point-corner",
            "point-smooth",
            "point-symmetrical",
        ];
        let unknown = drawing("no-such-icon");
        let drawn: Vec<String> = names.iter().map(|n| drawing(n)).collect();
        for (i, (n, d)) in names.iter().zip(&drawn).enumerate() {
            assert_ne!(*d, unknown, "{n} falls back to the placeholder");
            for (m, e) in names.iter().zip(&drawn).skip(i + 1) {
                assert_ne!(d, e, "{n} draws like {m}");
            }
        }
    }

    #[test]
    fn transform_tools_have_their_own_icons() {
        let names = ["tool-free-transform", "tool-scale", "tool-shear"];
        let unknown = drawing("no-such-icon");
        let drawn: Vec<String> = names.iter().map(|n| drawing(n)).collect();
        for (n, d) in names.iter().zip(&drawn) {
            assert_ne!(*d, unknown, "{n} falls back to the placeholder");
        }
        assert_ne!(drawn[0], drawn[1], "Scale draws like Free Transform");
        assert_ne!(drawn[0], drawn[2], "Shear draws like Free Transform");
        assert_ne!(drawn[1], drawn[2], "Scale and Shear draw alike");
    }

    #[test]
    fn typography_panel_has_its_own_icon() {
        let unknown = drawing("no-such-icon");
        let typography = drawing("panel-typography");
        assert_ne!(typography, unknown, "panel-typography falls back to the placeholder");
        assert_ne!(typography, drawing("panel-character"), "Typography draws the Character icon");
    }

    /// Whether the arrow icon `name` paints is filled, from the fill of its one path shape.
    fn arrow_filled(name: &str) -> bool {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), Rect::from_min_size(pos2(0.0, 0.0), vec2(20.0, 20.0)), name, Color32::WHITE);
        });
        out.textures_delta.clear();
        out.shapes.iter().any(|s| matches!(&s.shape, Shape::Path(p) if p.fill != Color32::TRANSPARENT))
    }

    #[test]
    fn selection_arrow_is_filled_and_direct_selection_hollow() {
        assert!(arrow_filled("tool-selection"), "Selection draws a hollow arrow");
        assert!(!arrow_filled("tool-direct"), "Direct Selection draws a filled arrow");
    }

    /// Each Align To target has its own glyph, none the placeholder.
    #[test]
    fn align_to_glyphs_are_distinct() {
        let names = ["align-to", "align-to-key", "align-to-margins", "align-to-page", "align-to-spread"];
        let unknown = drawing("no-such-icon");
        let glyphs: Vec<String> = names.iter().map(|n| drawing(n)).collect();
        for (k, g) in glyphs.iter().enumerate() {
            assert_ne!(*g, unknown, "{} falls back to the placeholder", names[k]);
            for (j, other) in glyphs.iter().enumerate().skip(k + 1) {
                assert_ne!(g, other, "{} and {} draw alike", names[k], names[j]);
            }
        }
    }

    /// The six Distribute Objects glyphs (the Align panel and Properties › Align) are real drawings, each its own and
    /// none an align glyph.
    #[test]
    fn distribute_edge_icons_are_distinct() {
        let names = ["dist-top", "dist-vcenter", "dist-bottom", "dist-left", "dist-hcenter", "dist-right"];
        let unknown = drawing("no-such-icon");
        let glyphs: Vec<String> = names.iter().map(|n| drawing(n)).collect();
        for (k, g) in glyphs.iter().enumerate() {
            assert_ne!(*g, unknown, "{} falls back to the placeholder", names[k]);
            for (j, other) in glyphs.iter().enumerate().skip(k + 1) {
                assert_ne!(g, other, "{} and {} draw alike", names[k], names[j]);
            }
            for an in ["objalign-left", "objalign-hcenter", "objalign-right", "objalign-top", "objalign-vcenter", "objalign-bottom"] {
                assert_ne!(*g, drawing(an), "{} draws like {an}", names[k]);
            }
        }
    }

    /// Each text frame option in Properties › Text Frame and the object Control panel has its own glyph.
    #[test]
    fn text_frame_option_glyphs_are_distinct() {
        let names = ["vjust-top", "vjust-center", "vjust-bottom", "vjust-justify", "text-columns", "text-gutter", "text-inset", "text-autosize"];
        let unknown = drawing("no-such-icon");
        let glyphs: Vec<String> = names.iter().map(|n| drawing(n)).collect();
        for (k, g) in glyphs.iter().enumerate() {
            assert_ne!(*g, unknown, "{} falls back to the placeholder", names[k]);
            for (j, other) in glyphs.iter().enumerate().skip(k + 1) {
                assert_ne!(g, other, "{} and {} draw alike", names[k], names[j]);
            }
        }
    }

    #[test]
    fn distribute_icons_are_distinct_from_align_and_each_other() {
        // `objalign-*` ship upstream and back the Properties Align row; only the
        // two `objdistribute-*` icons are new here, so they must be real glyphs and
        // must not collide with any `objalign-*` (one glyph per command).
        let distribute = ["objdistribute-h", "objdistribute-v"];
        let align = ["objalign-left", "objalign-hcenter", "objalign-right", "objalign-top", "objalign-vcenter", "objalign-bottom"];
        let unknown = drawing("no-such-icon");
        let d: Vec<String> = distribute.iter().map(|n| drawing(n)).collect();
        for (n, g) in distribute.iter().zip(&d) {
            assert_ne!(*g, unknown, "{n} falls back to the placeholder");
        }
        assert_ne!(d[0], d[1], "objdistribute-h and objdistribute-v draw alike");
        for dn in &d {
            for an in &align {
                let ag = drawing(an);
                assert_ne!(*dn, ag, "distribute icon draws like {an}");
            }
        }
    }

    /// `name` rendered to a 40×40 bitmap (2× supersample of the 20×20 drawing space).
    ///
    /// The shapes are run through the tessellator — with the theme fonts installed, so
    /// text glyphs are real triangle geometry — and a pixel counts as covered when its
    /// center lands inside an output triangle that is opaque there: glyph triangles
    /// are sampled through the font atlas, so letter counters (the hole in “A”) stay
    /// uncovered, matching what the user sees.
    fn pixels(name: &str) -> Vec<bool> {
        const N: usize = 40;
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "en");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), Rect::from_min_size(pos2(0.0, 0.0), vec2(20.0, 20.0)), name, Color32::WHITE);
        });
        out.textures_delta.clear();
        // The font atlas is the texture every glyph triangle samples from.
        let atlas = ctx.fonts(|f| f.image());
        let (aw, ah) = (atlas.size[0] as f32, atlas.size[1] as f32);

        // Triangles as (x, y, u, v) per corner; u and v are normalized atlas coords.
        let mut tris: Vec<[[f32; 4]; 3]> = Vec::new();
        for prim in ctx.tessellate(out.shapes, 2.0) {
            if let egui::epaint::Primitive::Mesh(mesh) = prim.primitive {
                for c in mesh.indices.as_chunks::<3>().0 {
                    let (a, b, d) = (&mesh.vertices[c[0] as usize], &mesh.vertices[c[1] as usize], &mesh.vertices[c[2] as usize]);
                    tris.push([[a.pos.x, a.pos.y, a.uv.x, a.uv.y], [b.pos.x, b.pos.y, b.uv.x, b.uv.y], [d.pos.x, d.pos.y, d.uv.x, d.uv.y]]);
                }
            }
        }

        let mut bmp = vec![false; N * N];
        for j in 0..N {
            for i in 0..N {
                let (px, py) = ((i as f32 + 0.5) / 2.0, (j as f32 + 0.5) / 2.0);
                if tris.iter().any(|t| tri_covers(px, py, t, &atlas, aw, ah)) {
                    bmp[j * N + i] = true;
                }
            }
        }
        bmp
    }

    /// Whether pixel `(px, py)` lies inside triangle `t` and is opaque there.
    ///
    /// `t` holds (x, y, u, v) per corner. Solid (untextured) triangles carry a
    /// constant uv and cover everything inside them. Glyph triangles carry uv
    /// corners into the font atlas: the uv at the point is interpolated from its
    /// barycentric coordinates, and the sampled texel's alpha decides coverage —
    /// so the counters of letters stay uncovered.
    fn tri_covers(px: f32, py: f32, t: &[[f32; 4]; 3], atlas: &egui::ColorImage, aw: f32, ah: f32) -> bool {
        let ([ax, ay, au, av], [bx, by, bu, bv], [cx, cy, cu, cv]) = (t[0], t[1], t[2]);
        let d1 = (px - bx) * (ay - by) - (ax - bx) * (py - by);
        let d2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy);
        let d3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay);
        if !((d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0)) {
            return false;
        }
        let area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
        let w_a = ((bx - px) * (cy - py) - (cx - px) * (by - py)) / area;
        let w_b = ((cx - px) * (ay - py) - (ax - px) * (cy - py)) / area;
        let w_c = 1.0 - w_a - w_b;
        let u = w_a * au + w_b * bu + w_c * cu;
        let v = w_a * av + w_b * bv + w_c * cv;
        // Constant uv (`Vertex::untextured`): solid fill, covered wherever inside.
        if (au - bu).abs() <= 1e-6 && (au - cu).abs() <= 1e-6 && (av - bv).abs() <= 1e-6 && (av - cv).abs() <= 1e-6 {
            return true;
        }
        // Glyph triangle: covered where the font atlas is opaque.
        let tx = (u * aw).clamp(0.0, aw - 1.0) as usize;
        let ty = (v * ah).clamp(0.0, ah - 1.0) as usize;
        atlas.pixels[ty * atlas.size[0] + tx].a() > 127
    }

    /// The icon names of every registered panel: the dock tabs and the collapsed icon
    /// column. One entry per panel — duplicates stay in, so
    /// `sidebar_panel_icons_are_pairwise_distinct` catches a reused shape.
    fn registered_panel_icons() -> Vec<&'static str> {
        let mut names: Vec<&'static str> = crate::dock::DOCK_TABS.iter().map(|p| p.2).collect();
        names.extend(crate::dock::ICON_PANELS.iter().map(|p| p.2));
        names
    }

    /// Minimum number of pixels (on the 40×40 supersampled grid) by which two
    /// registered panel icons may differ. The closest current pair is
    /// `panel-info` vs `panel-preflight` at 89 px, so the threshold catches copied
    /// or near-copied icons while leaving room for deliberate family resemblance.
    const MIN_ICON_DISTANCE: usize = 25;

    /// Every registered panel icon — the dock tabs and the collapsed icon column —
    /// must render, must not fall back to the placeholder, and must be pairwise
    /// distinct: neither pixel-identical nor closer than `MIN_ICON_DISTANCE`.
    /// This keeps a future panel from quietly reusing another panel's shape.
    #[test]
    fn sidebar_panel_icons_are_pairwise_distinct() {
        let names = registered_panel_icons();
        let unknown = pixels("no-such-icon");
        let unknown_shapes = drawing("no-such-icon");
        let drawn: Vec<(String, Vec<bool>)> = names.iter().map(|n| (n.to_string(), pixels(n))).collect();

        for (name, bmp) in &drawn {
            assert!(bmp.iter().any(|&p| p), "{name} paints no pixels");
            assert_ne!(*bmp, unknown, "{name} falls back to the placeholder");
            assert_ne!(drawing(name), unknown_shapes, "{name} falls back to the placeholder");
        }

        for i in 0..drawn.len() {
            for j in i + 1..drawn.len() {
                let (a, aa) = (&drawn[i].0, &drawn[i].1);
                let (b, bb) = (&drawn[j].0, &drawn[j].1);
                let diff = aa.iter().zip(bb).filter(|(x, y)| x != y).count();
                assert!(*aa != *bb, "{a} and {b} paint identical pixels");
                assert!(diff >= MIN_ICON_DISTANCE, "{a} and {b} differ by only {diff} px (< {MIN_ICON_DISTANCE}); is one a copy of the other?");
            }
        }
    }
}
