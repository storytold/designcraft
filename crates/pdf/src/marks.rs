//! Printer's marks drawn in the slug area: crop marks at the trim corners, bleed marks at the bleed
//! corners, registration targets beside each edge, colour bars above the page and a
//! page-information line. The marks use `[Registration]` (every plate); the colour bars are
//! process inks.

use craft_pdf::write::backend as krilla;
use designcraft_geom::kurbo::Shape as _;
use designcraft_geom::{BezPath, Point};
use krilla::num::NormalizedF32;
use krilla::paint::{LineCap, LineJoin, Stroke};
use krilla::surface::Surface;

use crate::export::{Exporter, MARK_LEN, Sheet, bleed_values, civil, device, mark_start, registration, solid_fill, to_path};

impl Exporter<'_> {
    pub(crate) fn marks(&mut self, s: &mut Surface, sh: &Sheet, title: &str, created: Option<i64>) {
        let m = self.opts.marks;
        if !m.any() {
            return;
        }
        let bleed = bleed_values(self.doc, self.opts);
        let start = mark_start(self.opts, bleed);
        let t = sh.trim;
        let mut bp = BezPath::new();
        let mut circles = BezPath::new();
        let info = m.page_info.then(|| page_info(title, &sh.label, created));
        let info_at = (t.x0 + start + 6.0, t.y1 + start + 10.0);
        let (bottom, info) = match info {
            Some(info) if m.registration => beside_the_page_info(t, info_at.0, info),
            info => ((t.x0 + t.x1) / 2.0, info.map(|(title, rest)| title + &rest)),
        };
        let mut seg = |a: (f64, f64), b: (f64, f64)| {
            bp.move_to(Point::new(a.0, a.1));
            bp.line_to(Point::new(b.0, b.1));
        };
        if m.crop {
            // Each trim corner: a horizontal mark beside it and a vertical one above/below it.
            for (x, sx) in [(t.x0, -1.0), (t.x1, 1.0)] {
                for (y, sy) in [(t.y0, -1.0), (t.y1, 1.0)] {
                    seg((x + sx * start, y), (x + sx * (start + MARK_LEN), y));
                    seg((x, y + sy * start), (x, y + sy * (start + MARK_LEN)));
                }
            }
        }
        let b = sh.bleed;
        if m.bleed && (b.x0 < t.x0 || b.y0 < t.y0 || b.x1 > t.x1 || b.y1 > t.y1) {
            // Shorter marks on the bleed lines, outside the crop-mark start.
            let len = MARK_LEN / 2.0;
            for (x, bx, sx) in [(t.x0, b.x0, -1.0), (t.x1, b.x1, 1.0)] {
                for (y, by, sy) in [(t.y0, b.y0, -1.0), (t.y1, b.y1, 1.0)] {
                    seg((x + sx * start, by), (x + sx * (start + len), by));
                    seg((bx, y + sy * start), (bx, y + sy * (start + len)));
                }
            }
        }
        if m.registration {
            // A target (circle and cross) centred outside the middle of each trim edge.
            let r = TARGET_ARM - 2.0;
            let d = start + MARK_LEN / 2.0;
            let (cx, cy) = ((t.x0 + t.x1) / 2.0, (t.y0 + t.y1) / 2.0);
            for (x, y) in [(cx, t.y0 - d), (bottom, t.y1 + d), (t.x0 - d, cy), (t.x1 + d, cy)] {
                seg((x - r - 2.0, y), (x + r + 2.0, y));
                seg((x, y - r - 2.0), (x, y + r + 2.0));
                circles.extend(designcraft_geom::kurbo::Circle::new((x, y), r).path_elements(0.05));
                circles.extend(designcraft_geom::kurbo::Circle::new((x, y), r / 2.0).path_elements(0.05));
            }
        }
        bp.extend(circles);
        if m.color_bars {
            self.color_bars(s, sh, start);
        }
        if let Some(p) = to_path(&bp) {
            s.set_fill(None);
            s.set_stroke(Some(Stroke {
                paint: registration(1.0, self.color_out()).into(),
                width: m.weight.max(0.05) as f32,
                miter_limit: 4.0,
                line_cap: LineCap::Butt,
                line_join: LineJoin::Miter,
                opacity: NormalizedF32::ONE,
                dash: None,
            }));
            s.draw_path(&p);
            s.set_stroke(None);
        }
        if let Some(info) = info {
            self.plain_text(s, &info, info_at, INFO_SIZE, registration(1.0, self.color_out()));
        }
    }

    /// Colour bars above the page: solid process inks and their overprints, then black tints.
    fn color_bars(&mut self, s: &mut Surface, sh: &Sheet, start: f64) {
        use designcraft_color::Color;
        let size = (MARK_LEN - 4.0).max(6.0);
        let t = sh.trim;
        let y = t.y0 - start - size - 2.0;
        let solids = [
            Color::cmyk(1.0, 0.0, 0.0, 0.0),
            Color::cmyk(0.0, 1.0, 0.0, 0.0),
            Color::cmyk(0.0, 0.0, 1.0, 0.0),
            Color::cmyk(0.0, 0.0, 0.0, 1.0),
            Color::cmyk(1.0, 1.0, 0.0, 0.0),
            Color::cmyk(1.0, 0.0, 1.0, 0.0),
            Color::cmyk(0.0, 1.0, 1.0, 0.0),
        ];
        let tints = (1..=10).map(|i| Color::cmyk(0.0, 0.0, 0.0, i as f32 / 10.0));
        let patches: Vec<Color> = solids.into_iter().chain(tints).collect();
        // Printed at the values named, as they measure the press: the Output destination converts nothing here.
        let out = crate::color_out::ColorOut { to_cmyk: None, ..self.color_out() };
        s.set_stroke(None);
        for (c, x) in patches.iter().zip(bar_xs(t, size, patches.len(), self.opts.marks.registration)) {
            if let Some(p) = to_path(&designcraft_geom::Rect::new(x, y, x + size, y + size).to_path(0.1)) {
                s.set_fill(Some(solid_fill(device(c, out), 1.0)));
                s.draw_path(&p);
            }
        }
        s.set_fill(None);
    }
}

/// Half the width of a registration target, its cross included.
const TARGET_ARM: f64 = MARK_LEN / 2.0;
/// The size of the page-information line in points.
const INFO_SIZE: f64 = 6.0;

/// The page-information line: the title, and the page and date after it.
fn page_info(title: &str, page: &str, created: Option<i64>) -> (String, String) {
    let mut rest = format!("    Page {page}");
    if let Some(c) = created.map(civil) {
        rest.push_str(&format!("    {:04}-{:02}-{:02} {:02}:{:02} UTC", c.0, c.1, c.2, c.3, c.4));
    }
    (title.to_owned(), rest)
}

/// Where the bottom registration target stands when page information `(title, rest)` runs along the same edge from `x`, and
/// the line drawn: in the middle when the line ends before it, else after the line, the title shortened when there is no
/// room for both inside the trim `t`.
fn beside_the_page_info(t: designcraft_geom::Rect, x: f64, (title, rest): (String, String)) -> (f64, Option<String>) {
    let (middle, last) = ((t.x0 + t.x1) / 2.0, (t.x1 - TARGET_ARM).max(t.x0 + TARGET_ARM));
    let after = |line: &str| (x + crate::text::plain_text_width(line, INFO_SIZE) + TARGET_ARM + 4.0).max(middle);
    let whole = format!("{title}{rest}");
    if after(&whole) <= last {
        return (after(&whole), Some(whole));
    }
    // The longest start of the title that leaves the room (none: the page and the date alone).
    let ends: Vec<usize> = title.char_indices().map(|(i, _)| i).collect();
    let short = |end: usize| format!("{}\u{2026}{rest}", title.get(..end).unwrap_or_default().trim_end());
    let fits = ends.partition_point(|end| after(&short(*end)) <= last);
    let line = short(fits.checked_sub(1).and_then(|i| ends.get(i)).copied().unwrap_or(0));
    (after(&line).min(last), Some(line))
}

/// Where the colour-bar patches (`size` wide, at most `n`) start along the top: from the left of
/// the trim `t`, stopping short of the top registration target in the middle when there is one,
/// fewer when the page is narrow.
fn bar_xs(t: designcraft_geom::Rect, size: f64, n: usize, registration: bool) -> Vec<f64> {
    let x0 = t.x0 + 6.0;
    let room = if registration { (t.x0 + t.x1) / 2.0 - MARK_LEN / 2.0 - 4.0 } else { t.x1 - 6.0 };
    let fit = if size > 0.0 { ((room - x0) / size).floor().max(0.0) as usize } else { 0 };
    (0..fit.min(n)).map(|i| x0 + size * i as f64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bottom target stands clear of the page information on any page that has room for the page and the date, and
    /// inside the trim; only a title too long for both is shortened.
    #[test]
    fn the_bottom_target_stays_clear_of_the_page_information() {
        let long = "A very long catalogue title that runs on and on ".repeat(20);
        for (width, title) in [(612.0, "Report"), (612.0, long.as_str()), (260.0, "Report"), (200.0, long.as_str())] {
            let t = designcraft_geom::Rect::new(0.0, 0.0, width, 400.0);
            let (target, line) = beside_the_page_info(t, 12.0, page_info(title, "12", Some(1_700_000_000)));
            let line = line.unwrap();
            let end = 12.0 + crate::text::plain_text_width(&line, INFO_SIZE);
            assert!(end < target - TARGET_ARM && target + TARGET_ARM <= width, "{width}: {line} ends at {end}, target at {target}");
            assert!(line.contains("Page 12") && line.ends_with("UTC"), "{line}");
            assert_eq!(line.starts_with(title), title == "Report", "{line}");
        }
    }

    /// The patches end before the top registration target (centred, `MARK_LEN` / 2 − 2 in
    /// radius plus its cross arms) and never pass the trim.
    #[test]
    fn colour_bars_stay_clear_of_the_registration_target() {
        let t = designcraft_geom::Rect::new(0.0, 0.0, 612.0, 792.0);
        let target_left = 306.0 - (MARK_LEN / 2.0 - 2.0) - 2.0;
        let xs = bar_xs(t, 14.0, 17, true);
        assert_eq!(xs.len(), 17, "a Letter page has room for all");
        assert!(xs.iter().all(|x| x + 14.0 <= target_left), "{xs:?}");
        // A narrow page takes fewer, still clear of the target.
        let narrow = designcraft_geom::Rect::new(0.0, 0.0, 144.0, 200.0);
        let xs = bar_xs(narrow, 14.0, 17, true);
        assert!(!xs.is_empty() && xs.len() < 17);
        assert!(xs.iter().all(|x| x + 14.0 <= 72.0 - (MARK_LEN / 2.0 - 2.0) - 2.0), "{xs:?}");
        // Without registration marks they may run across the page, inside the trim.
        let xs = bar_xs(narrow, 14.0, 17, false);
        assert!(xs.iter().all(|x| x + 14.0 <= 144.0));
        assert!(bar_xs(narrow, 0.0, 17, true).is_empty());
    }
}
