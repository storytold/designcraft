//! Successors, on the framework Contributors table, of the three native credits table tests the wave 4 cleanup removed: every
//! column can be dragged at its right edge and stays there, a changed fit replaces the dragged widths, and scrolling sideways keeps
//! them. They draw `credits::contributors_framework` in the Table layout over an installed framework (`table_layout_kit`).
//! The last tests cover the column widths and the resizing in the About dialog itself.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::Queryable as _;

use crate::dialogs::table_layout_kit as kit;

/// The first row’s unclipped cell rectangles, requested only by this test harness.
#[derive(Clone, Default)]
pub(super) struct LayoutSample(pub(super) Vec<egui::Rect>);

pub(super) fn layout_sample_id() -> egui::Id {
    egui::Id::unique("credits_test_layout_sample")
}

fn view(_app: &mut crate::DesignApp, ui: &mut egui::Ui) {
    ui.data_mut(|d| d.insert_temp(layout_sample_id(), LayoutSample::default()));
    let _ = super::contributors_framework(ui, "en");
}

/// The Contributors table open in a window of `width`, the Table layout chosen.
fn table(width: f32) -> egui_kittest::Harness<'static, crate::DesignApp> {
    let app = kit::app(1, false);
    let mut h = kit::panel_harness(app, vec2(width, 500.0), view);
    kit::click(&mut h, &[Role::Button], "Table", 0);
    kit::steps(&mut h, 4);
    h
}

/// The header cells of the table, left to right.
fn headers(h: &egui_kittest::Harness<'static, crate::DesignApp>) -> Vec<egui::Rect> {
    let mut cells: Vec<egui::Rect> = h.query_all_by_role(Role::ColumnHeader).map(|n| n.rect()).collect();
    cells.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    cells
}

/// Layout widths and displayed header bounds answer different questions: off-screen header bounds are clipped.
fn layout_cells(h: &egui_kittest::Harness<'static, crate::DesignApp>) -> Vec<egui::Rect> {
    let LayoutSample(cells) = h.ctx.data(|d| d.get_temp(layout_sample_id())).expect("the test view captures the laid-out row");
    assert_eq!(cells.len(), super::SortKey::ALL.len(), "the probe captured every column");
    assert!(cells.iter().all(|r| r.width().is_finite() && r.width() > 0.0), "invalid layout: {cells:?}");
    cells
}

/// Drags a column's right edge by `by`.
fn drag_edge(h: &mut egui_kittest::Harness<'static, crate::DesignApp>, cell: egui::Rect, by: f32) {
    let start = egui::pos2(cell.right() - 1.0, cell.center().y);
    kit::drag(h, start, start + vec2(by, 0.0));
}

/// Successor of `every_column_can_be_dragged_at_its_right_edge_and_stays_there`: dragging a column's right edge 30 points makes that
/// column 30 wider and the width stays after more frames. The framework table keeps the other fixed columns as they were and lets
/// its one fill column (Contributor, the first, in a window this wide) take what is left, so it is 30 narrower when another column
/// grows. (The drag is outward: the table's number columns open at or near the least width the framework lets a column be dragged
/// to, two control heights, so a drag 30 points inward stops there.)
#[test]
fn every_framework_column_can_be_dragged_at_its_right_edge_and_stays_there() {
    let columns = headers(&table(1100.0)).len();
    assert!(columns >= 3, "the table has its columns: {columns}");
    for dragged in 0..columns {
        let mut h = table(1100.0);
        let opened = layout_cells(&h);
        let shown = headers(&h);
        assert_eq!(shown.len(), opened.len());
        // Press the same actual right-edge handle; require its initial position is visible.
        assert!((shown[dragged].right() - opened[dragged].right()).abs() < 1.0, "resize handle for {dragged} is clipped");
        drag_edge(&mut h, shown[dragged], 30.0);
        kit::steps(&mut h, 4);
        let after = layout_cells(&h);
        let after_shown = headers(&h);
        assert_eq!(after_shown.len(), shown.len());
        assert!(after_shown[dragged].width() > 0.0, "resized column is still visible");
        if dragged == 0 {
            let last = columns - 1;
            assert!(after_shown[last].right() < after[last].right() - 2.0, "the rightmost header is now clipped");
        }
        kit::steps(&mut h, 5);
        assert_eq!(after, layout_cells(&h), "released widths and positions persist");
        let width = |cells: &[egui::Rect], at: usize| cells[at].width();
        assert!(
            (width(&after, dragged) - (width(&opened, dragged) + 30.0)).abs() < 2.0,
            "dragging column {dragged}: {:?} was {:?}",
            after[dragged],
            opened[dragged]
        );
        // The fixed columns stay; the fill column (the first) takes the room the drag made.
        for column in (1..columns).filter(|c| *c != dragged) {
            assert!(
                (width(&after, column) - width(&opened, column)).abs() < 2.0,
                "dragging column {dragged}: column {column} is {:?}, was {:?}",
                after[column],
                opened[column]
            );
        }
        if dragged != 0 {
            assert!((width(&after, 0) - (width(&opened, 0) - 30.0)).abs() < 2.0, "the fill column gives way: {:?} was {:?}", after[0], opened[0]);
        }
    }
}

/// Successor of `a_changed_fit_replaces_the_column_widths`: the framework table keeps a dragged width (it does not drop it when the
/// fit changes, as the native table did): in a narrower window the dragged column is as wide as the drag left it, and a changed
/// sort keeps it too, with every column still in the table.
#[test]
fn the_framework_table_keeps_a_dragged_width_in_a_narrower_window() {
    let mut h = table(1100.0);
    let opened = headers(&h);
    drag_edge(&mut h, opened[0], -30.0);
    kit::steps(&mut h, 3);
    let dragged = headers(&h)[0].width();
    assert!((dragged - (opened[0].width() - 30.0)).abs() < 2.0, "the drag took: {dragged} was {}", opened[0].width());
    kit::resize(&mut h, vec2(700.0, 500.0));
    let narrower = headers(&h);
    assert_eq!(narrower.len(), opened.len(), "every column is still in the table");
    assert!((narrower[0].width() - dragged).abs() < 2.0, "a narrower window keeps the dragged width: {narrower:?}");
    kit::click(&mut h, &[Role::Button], "Reverse the order", 0);
    let after = headers(&h);
    assert_eq!(after.len(), opened.len());
    assert!((after[0].width() - dragged).abs() < 2.0, "so does a changed sort: {after:?}");
}

/// Successor of `scrolling_sideways_keeps_dragged_widths`: a column dragged 100 points wider keeps its width while the table is
/// scrolled sideways.
#[test]
fn scrolling_the_framework_table_sideways_keeps_dragged_widths() {
    let mut h = table(700.0);
    let opened = layout_cells(&h);
    let opened_shown = headers(&h);
    drag_edge(&mut h, opened_shown[0], 100.0);
    kit::steps(&mut h, 3);
    let dragged = layout_cells(&h);
    let dragged_shown = headers(&h);
    assert!((dragged[0].width() - opened[0].width() - 100.0).abs() < 3.0, "the drag took: {dragged:?}");
    let mut previous_left = dragged[0].left();
    for (step, delta) in [-13.3, -27.77, 41.1, 0.6].into_iter().enumerate() {
        kit::event(&mut h, egui::Event::PointerMoved(dragged_shown[0].center()));
        kit::event(
            &mut h,
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(delta, 0.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            },
        );
        kit::steps(&mut h, 3);
        let scrolled = layout_cells(&h);
        let shown = headers(&h);
        assert_eq!(shown.len(), scrolled.len());
        for (now, before) in scrolled.iter().zip(&dragged) {
            assert!((now.width() - before.width()).abs() < 2.0, "layout width changed on wheel {delta}: {now:?} vs {before:?}");
        }
        assert!(shown[0].width() > 0.0, "first column is still visible");
        if step == 0 {
            assert!(scrolled[0].left() < previous_left - 1.0, "first wheel input did not scroll the cells");
            assert!(shown[0].width() < dragged_shown[0].width() - 2.0, "expected viewport clipping");
        } else if step == 2 {
            assert!(scrolled[0].left() > previous_left + 1.0, "reverse wheel input did not scroll cells back");
        }
        previous_left = scrolled[0].left();
    }
}

/// The About dialog open on `tab` in a window with room to widen it.
fn about(tab: u8) -> egui_kittest::Harness<'static, crate::DesignApp> {
    let mut app = kit::app(1, false);
    app.ui.about = true;
    app.ui.about_tab = tab;
    kit::panel_harness(app, vec2(1500.0, 900.0), |app, ui| crate::about::show(app, ui.ctx()))
}

fn dialog(h: &egui_kittest::Harness<'static, crate::DesignApp>) -> egui::Rect {
    h.get_by_role(Role::Dialog).rect()
}

/// Drags the dialog's right edge 150 points outward.
fn widen(h: &mut egui_kittest::Harness<'static, crate::DesignApp>) {
    let opened = dialog(h);
    let start = egui::pos2(opened.right() - 1.0, opened.center().y);
    kit::drag(h, start, start + vec2(150.0, 0.0));
    kit::steps(h, 4);
}

#[test]
fn a_wider_about_dialog_widens_the_name_column() {
    let mut h = about(1);
    kit::click(&mut h, &[Role::Button], "Table", 0);
    kit::steps(&mut h, 4);
    let (opened, name) = (dialog(&h), headers(&h)[0].width());
    widen(&mut h);
    assert!(dialog(&h).width() > opened.width(), "the drag widened the dialog: {:?} was {opened:?}", dialog(&h));
    assert!(headers(&h)[0].width() > name, "the name column takes the new room: {} was {name}", headers(&h)[0].width());
}

#[test]
fn the_name_column_is_not_squeezed_in_a_narrow_window() {
    let cells = headers(&table(500.0));
    assert!(cells[0].width() > cells[1].width(), "the names keep their own width: {cells:?}");
}

#[test]
fn dragging_the_about_tab_leaves_the_credit_tabs_their_width() {
    let usual = dialog(&about(1)).width();
    let mut h = about(0);
    widen(&mut h);
    h.state_mut().ui.about_tab = 1;
    kit::steps(&mut h, 4);
    assert!(dialog(&h).width() >= usual, "Contributors opens at its own width: {:?}, usual {usual}", dialog(&h));
}
