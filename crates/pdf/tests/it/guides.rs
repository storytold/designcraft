//! The guides an export draws over a page.

use std::sync::Arc;

use designcraft_doc::{Document, Guide, Layer, LayerId, Orientation, build::NewDocument};
use designcraft_geom::Rect;
use designcraft_pdf::{ExportScope, GuideLine, LayerSet, PrintedGuides, page_guide_lines};

fn guide(orientation: Orientation, position: f64, spread: bool, layer: Option<LayerId>) -> Guide {
    Guide { orientation, position, spread, locked: false, layer, liquid: false }
}

fn inside(line: &GuideLine, page: Rect) -> bool {
    [line.from, line.to].iter().all(|p| p.x >= page.x0 && p.x <= page.x1 && p.y >= page.y0 && p.y <= page.y1)
}

/// Each page has its own guides and the spread guides that cross it, no line leaves the page, and a guide on a hidden layer
/// stays hidden when the layer's objects print. The grid is there only when asked for.
#[test]
fn guides_stay_on_the_pages_they_cross() {
    let mut doc = Document::new(&NewDocument { width: 200.0, height: 300.0, pages: 3, facing_pages: true, ..Default::default() });
    let hidden = LayerId(doc.alloc());
    let layer = Layer { id: hidden, name: "Hidden".into(), visible: false, ..doc.layers[0].clone() };
    doc.layers.push(layer);
    let spread = Arc::make_mut(&mut doc.spreads[1]);
    let bounds: Vec<Rect> = spread.pages.iter().map(|page| page.bounds()).collect();
    let far = bounds[1].x0 + 77.0;
    spread.pages[0].guides = vec![
        guide(Orientation::Horizontal, 111.0, true, None),
        guide(Orientation::Horizontal, 122.0, false, None),
        guide(Orientation::Vertical, far, true, None),
        guide(Orientation::Horizontal, 133.0, true, Some(hidden)),
        guide(Orientation::Horizontal, f64::NAN, true, None),
        guide(Orientation::Horizontal, -20.0, true, None),
    ];
    let rulers = PrintedGuides { rulers: true, baseline_grid: false };
    let scoped = ExportScope { layers: LayerSet::All, non_printing: false }.document(&doc).into_owned();
    assert!(scoped.layers.iter().all(designcraft_pdf::layer_exported));
    for doc in [&doc, &scoped] {
        let [left, right] = [0, 1].map(|page| page_guide_lines(doc, 1, page, rulers));
        let across = |lines: &[GuideLine], y: f64| lines.iter().any(|l| l.from.y == y && l.to.y == y);
        assert!(across(&left, 111.0) && across(&right, 111.0), "a spread guide crosses both pages");
        assert!(across(&left, 122.0) && !across(&right, 122.0), "a page guide keeps to its page");
        assert!(!across(&left, 133.0) && !across(&right, 133.0), "its layer is hidden");
        let down = |lines: &[GuideLine]| lines.iter().any(|l| l.from.x == far && l.to.x == far);
        assert!(!down(&left) && down(&right));
        for (lines, page) in [(&left, bounds[0]), (&right, bounds[1])] {
            assert!(lines.iter().all(|line| inside(line, page)), "{lines:?}");
        }
    }
    let grid = page_guide_lines(&doc, 1, 1, PrintedGuides { rulers: false, baseline_grid: true });
    assert!(grid.len() > 2 && grid.iter().all(|line| inside(line, bounds[1])));
    assert!(grid.windows(2).all(|w| (w[1].from.y - w[0].from.y - doc.settings.baseline_grid.increment).abs() < 1e-9));
    assert!(page_guide_lines(&doc, 1, 1, PrintedGuides::default()).is_empty());
}
