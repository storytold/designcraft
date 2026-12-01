//! Successor, on the installed framework, of the native Story Editor depth marks test: the same steps and checks with the framework flag
//! on, so the editor draws its framework body.

use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::DesignApp;

fn story_text(app: &DesignApp, doc: usize) -> String {
    let st = &app.session.documents()[doc];
    st.doc.stories.values().next().unwrap().text.clone()
}

/// Successor of `depth_marks_wait_for_composition_after_editing` on the installed framework: the same steps and checks, in a window whose context has the craft UI runtime.
#[test]
fn depth_marks_wait_for_composition_after_editing() {
    fn marks(shape: &egui::epaint::Shape, tick: egui::Color32) -> usize {
        match shape {
            egui::epaint::Shape::Vec(shapes) => shapes.iter().map(|s| marks(s, tick)).sum(),
            egui::epaint::Shape::LineSegment { points, stroke }
                if stroke.color == super::OVERSET_RED || (stroke.color == tick && (points[1].x - points[0].x - 8.0).abs() < 0.01) =>
            {
                1
            }
            _ => 0,
        }
    }
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({})).unwrap();
    let text = "First line\nSecond line\nThird line\n".repeat(4);
    let r = app.run("frame.create", json!({"rect": [72, 72, 372, 172], "content": "text", "text": text, "caret": false})).unwrap();
    app.run("app.storyEditor", json!({"story": r["story"].as_u64().unwrap()})).unwrap();
    // `show` only keeps the editor's panel with its story; the dock draws the editor's body in that panel. The body is
    // drawn here as the dock draws it, after the first pass installed the fonts and the theme as the shipping window does.
    let mut ready = false;
    let mut h = crate::test_window::builder::<DesignApp>().with_size(egui::vec2(900.0, 700.0)).with_accessibility_check(false).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(Default::default()));
                ready = true;
                return;
            }
            super::body(app, ui);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    h.run_steps(4);
    let tick = crate::theme::Tokens::get(&h.ctx).ruler_tick;
    let count = |h: &egui_kittest::Harness<'_, DesignApp>| h.output().shapes.iter().map(|s| marks(&s.shape, tick)).sum::<usize>();
    assert!(count(&h) >= 2, "the fixture paints ruler ticks and an overset line");
    h.get_by(|n| n.role() == egui::accesskit::Role::MultilineTextInput && !n.is_hidden()).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Home);
    h.run_steps(2);
    h.event(egui::Event::Text("Inserted line\n".into()));
    h.step();
    assert_eq!(story_text(h.state(), 0), format!("Inserted line\n{text}"));
    assert_eq!(count(&h), 0, "the edit frame must not map old composition offsets to new text");
    h.step();
    assert!(count(&h) >= 2, "the next frame paints the updated composition");
}

/// #1801 on the installed framework: View › Story Editor › Show Paragraph Break Marks paints a ¶ after each
/// paragraph's last row, and hiding them takes every mark away.
#[test]
fn paragraph_break_marks_show_and_hide_from_the_view_menu() {
    fn marks(shape: &egui::epaint::Shape, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| marks(s, out)),
            egui::epaint::Shape::Text(t) if t.galley.text() == super::PARAGRAPH_MARK => out.push(t.visual_bounding_rect()),
            _ => {}
        }
    }
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({})).unwrap();
    let text = "First\nSecond paragraph\nLast";
    let r = app.run("frame.create", json!({"rect": [72, 72, 372, 172], "content": "text", "text": text, "caret": false})).unwrap();
    app.run("app.storyEditor", json!({"story": r["story"].as_u64().unwrap()})).unwrap();
    let mut ready = false;
    let mut h = crate::test_window::builder::<DesignApp>().with_size(egui::vec2(900.0, 700.0)).with_accessibility_check(false).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(Default::default()));
                ready = true;
                return;
            }
            super::body(app, ui);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    h.run_steps(4);
    let count = |h: &egui_kittest::Harness<'_, DesignApp>| {
        let mut out = Vec::new();
        for c in &h.output().shapes {
            marks(&c.shape, &mut out);
        }
        out
    };
    assert!(count(&h).is_empty(), "hidden by default");
    h.state_mut().run("view.storyEditorParagraphMarks", json!({})).unwrap();
    h.run_steps(2);
    let found = count(&h);
    assert_eq!(found.len(), 2, "one mark after each of the two paragraphs that a break ends: {found:?}");
    assert!(found[1].min.y > found[0].min.y + 2.0, "the second mark is below the first: {found:?}");
    assert_eq!(crate::menus::checked(h.state(), "view.storyEditorParagraphMarks", &json!({})), Some(true));
    h.state_mut().run("view.storyEditorParagraphMarks", json!({})).unwrap();
    h.run_steps(2);
    assert!(count(&h).is_empty(), "hiding them takes the marks away");
}

/// With both editor side columns visible, an RTL paragraph break must not paint into the depth ruler,
/// including when the terminal row fills the editor's wrap width.
#[test]
fn rtl_paragraph_break_marks_stay_inside_the_story_text_column() {
    fn collect<'a>(shape: &'a egui::Shape, clip: egui::Rect, out: &mut Vec<(&'a egui::epaint::TextShape, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, clip, out)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|s| collect(&s.shape, clip.intersect(s.clip_rect), out)),
            egui::Shape::Text(t) => out.push((t, clip)),
            _ => {}
        }
    }

    fn painted_text<'a>(h: &'a egui_kittest::Harness<'_, DesignApp>) -> Vec<(&'a egui::epaint::TextShape, egui::Rect)> {
        let mut out = Vec::new();
        for shape in &h.output().shapes {
            collect(&shape.shape, shape.clip_rect, &mut out);
        }
        out
    }
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({})).unwrap();
    let rtl = "אבגדהוזחטיכלמנסעפצקרשת".repeat(2);
    let text = format!("{rtl}\nEnglish paragraph\nLast");
    let story = app.run("frame.create", json!({"rect": [72, 72, 372, 620], "content": "text", "text": text})).unwrap()["story"].clone();
    app.run("app.storyEditor", json!({"story": story})).unwrap();
    app.ui.story_editor_style_column = true;
    app.ui.story_editor_depth_ruler = true;
    app.ui.story_editor_paragraph_marks = true;
    let mut ready = false;
    let mut h = crate::test_window::builder::<DesignApp>().with_size(egui::vec2(440.0, 700.0)).with_accessibility_check(false).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(Default::default()));
                ready = true;
                return;
            }
            super::body(app, ui);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    h.run_steps(4);
    let check_marks = |h: &egui_kittest::Harness<'_, DesignApp>| {
        let divider = h.get_by_role_and_label(egui::accesskit::Role::Splitter, "Style name column divider").rect();
        let left = divider.right() + super::RULER_WIDTH;
        let marks: Vec<_> = painted_text(h)
            .into_iter()
            .filter(|(t, _)| t.galley.text() == super::PARAGRAPH_MARK)
            .map(|(t, clip)| (t.visual_bounding_rect(), clip))
            .collect();
        assert_eq!(marks.len(), 2, "both newline-terminated paragraphs paint their mark");
        assert!(marks[0].0.top() < marks[1].0.top(), "RTL paragraph mark is first");
        for &(rect, clip) in &marks {
            assert!(rect.left() >= left - 0.5, "mark at {rect:?} overlaps the side columns ending at {left}");
            assert!(clip.contains_rect(rect), "mark at {rect:?} is clipped by {clip:?}");
        }
        (marks[0].0, marks[1].0)
    };
    check_marks(&h);

    // Read the mounted editor's own wrap width and glyph metrics. Resize until the Hebrew paragraph fits on
    // one row with only a few points to spare, regardless of the installed fonts or the space taken by gutters.
    let wide = egui::vec2(900.0, 700.0);
    let story_shape = |h: &egui_kittest::Harness<'_, DesignApp>| {
        let (t, _) = painted_text(h).into_iter().find(|(t, _)| t.galley.text() == text).expect("painted story text");
        (t.pos, t.galley.clone())
    };
    h.set_size(wide);
    h.run_steps(2);
    let (_, galley) = story_shape(&h);
    let row = &galley.rows[0];
    assert!(row.rtl_paragraph && row.ends_with_newline, "the wide probe lays out the Hebrew paragraph on one RTL row");
    h.set_size(wide - egui::vec2(galley.job.wrap.max_width - row.rect().width() - 2.0, 0.0));
    h.run_steps(2);
    let (origin, galley) = story_shape(&h);
    let row = &galley.rows[0];
    let slack = galley.job.wrap.max_width - row.rect().width();
    assert!(row.rtl_paragraph && row.ends_with_newline, "the full-width row must be RTL and end at the paragraph break");
    assert!((0.0..=4.0).contains(&slack), "the RTL terminal row leaves {slack} points of unused wrap width");

    let (rtl_mark, ltr_mark) = check_marks(&h);
    let rtl_row = row.rect().translate(origin.to_vec2());
    let ltr_row = galley.rows[1].rect().translate(origin.to_vec2());
    assert!(rtl_mark.right() <= rtl_row.left(), "RTL mark {rtl_mark:?} must sit to the left of row {rtl_row:?}");
    assert!(ltr_mark.left() >= ltr_row.right(), "LTR mark {ltr_mark:?} must sit to the right of row {ltr_row:?}");
}

#[test]
fn narrow_rtl_story_editor_keeps_painting_text_when_marks_show() {
    fn visible_story(shape: &egui::Shape, clip: egui::Rect, story: &str) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| visible_story(s, clip, story)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().any(|s| visible_story(&s.shape, clip.intersect(s.clip_rect), story)),
            egui::Shape::Text(t) if t.galley.text() == story => t.visual_bounding_rect().intersect(clip).is_positive(),
            _ => false,
        }
    }
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
    let story_text = "א\nx";
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 372, 400], "content": "text", "text": story_text})).unwrap();
    app.run("app.storyEditor", json!({"story": r["story"]})).unwrap();
    app.ui.story_editor_style_column = true;
    app.ui.story_editor_style_width = 400.0;
    app.ui.story_editor_depth_ruler = true;
    app.ui.story_editor_size = 36.0;
    let mut ready = false;
    let mut h = crate::test_window::builder::<DesignApp>().with_size(egui::vec2(515.0, 700.0)).with_accessibility_check(false).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(Default::default()));
                ready = true;
                return;
            }
            super::body(app, ui);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    h.run_steps(4);
    let visible = |h: &egui_kittest::Harness<'_, DesignApp>| h.output().shapes.iter().any(|s| visible_story(&s.shape, s.clip_rect, story_text));
    assert!(visible(&h), "the narrow editor starts with visible story text");
    h.state_mut().run("view.storyEditorParagraphMarks", json!({})).unwrap();
    h.run_steps(4);
    assert!(visible(&h), "enabling paragraph marks must not make all editable story text disappear");
}
