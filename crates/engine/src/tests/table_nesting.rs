//! Hostile input for nested tables: files can nest tables far deeper than commands allow.

use serde_json::json;

use super::{Session, doc};

/// A table of `depth` single-cell tables, each in the cell of the one before.
fn chain(depth: u64) -> doc::Table {
    let mut inner = doc::Table::new(depth, 1, 1, 0, 0, 40.0);
    for id in (1..depth).rev() {
        let mut outer = doc::Table::new(id, 1, 1, 0, 0, 40.0);
        outer.cells[0].text.insert_table(0, inner);
        inner = outer;
    }
    inner
}

#[test]
fn a_file_nesting_tables_200_deep_opens_without_overflow() {
    // Runs on the test harness's own thread stack, smaller than the app's main thread.
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = doc::StoryId(r["story"].as_u64().unwrap());
    s.edit(|d, _| {
        d.story_mut(sid).unwrap().insert_table(0, chain(200));
        Ok(())
    })
    .unwrap();
    let render = |s: &Session| {
        let st = s.doc().unwrap();
        let cs = designcraft_compose::compose_story(&st.doc, sid, &Default::default());
        // Composition stops at the lookup depth: the table at that depth is laid out, the next is not.
        let limit = doc::TABLE_LOOKUP_DEPTH as u64;
        assert!(designcraft_compose::find_cell(&cs, limit, 0, 0).is_some());
        assert!(designcraft_compose::find_cell(&cs, limit + 1, 0, 0).is_none());
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        rr.render_page(&st.doc, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
    };
    render(&s);
    // The saved file is read back or refused with an error, never a crash; what it reads composes
    // and renders the same way.
    let bytes = designcraft_format::save(&s.doc().unwrap().doc).unwrap();
    if let Ok(back) = designcraft_format::load(&bytes) {
        let mut again = Session::new();
        again.execute("file.new", &json!({"pages": 1})).unwrap();
        again
            .edit(|d, _| {
                *d = back;
                Ok(())
            })
            .unwrap();
        render(&again);
    }
}
