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
    // Composition recurses once per nesting level: give the test the stack the app's main thread has.
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(|| {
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
                assert!(!cs.frames.is_empty());
                let mut rr = designcraft_render::Renderer::new();
                rr.threads = 0;
                rr.render_page(&st.doc, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
            };
            render(&s);
            // The saved file reads back (or is refused); what it holds composes and renders.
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
        })
        .unwrap()
        .join()
        .unwrap();
}
