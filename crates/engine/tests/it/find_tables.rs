//! Find/Change next to tables: a table keeps a paragraph of its own, its caption and its place, the
//! links after it stay on their text, and a match that is only a table is passed over.
use designcraft_doc::{CellAddr, HyperlinkSource, Selection, Story, StoryId, TextSel};
use designcraft_engine::Session;
use serde_json::{Value, json};

/// How the tests write a table anchor, a footnote reference and a cross-reference mark.
const SHOWN: [(char, char); 3] = [(designcraft_doc::TABLE_ANCHOR, '▦'), (designcraft_doc::FOOTNOTE_REF, '†'), (designcraft_doc::XREF_MARK, '§')];

fn shown(text: &str) -> String {
    text.chars().map(|c| SHOWN.iter().find(|(m, _)| *m == c).map_or(c, |(_, s)| *s)).collect()
}

fn story(s: &Session, sid: StoryId) -> &Story {
    s.doc().unwrap().doc.story(sid).unwrap()
}

fn run(s: &mut Session, cmd: &str, p: &Value) -> Value {
    s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn frame(s: &mut Session, y: i32, text: &str) -> StoryId {
    StoryId(run(s, "frame.create", &json!({"rect": [36, y, 400, y + 320], "content": "text", "text": text}))["story"].as_u64().unwrap())
}

fn select(s: &mut Session, sid: StoryId, a: usize, b: usize) {
    run(s, "text.select", &json!({"story": sid.0, "anchor": a, "focus": b}));
}

/// A one-cell table at byte `at` of the story. Returns its id.
fn table(s: &mut Session, sid: StoryId, at: usize) -> u64 {
    select(s, sid, at, at);
    run(s, "table.insert", &json!({"rows": 1, "cols": 1}))["table"].as_u64().unwrap()
}

/// The caret at byte `at` of the table's cell.
fn caret_in_cell(s: &mut Session, sid: StoryId, table: u64, at: usize) {
    let t = TextSel { cell: Some(CellAddr { table, row: 0, col: 0 }), ..TextSel::caret(sid, at) };
    s.doc_mut().unwrap().selection = Selection { text: Some(t), ..Default::default() };
}

/// One document's fixture: its story, and the table whose cell or caption the rows look at.
struct Fixture {
    sid: StoryId,
    table: u64,
}

/// Build fixture `name` in the active document: a hyperlink on "link", and a cross-reference in
/// front of "Blink" where text follows the last table.
fn build(s: &mut Session, name: &str) -> Fixture {
    let text = match name {
        "two" | "one" | "nested" => "A\nBlink",
        "start" | "end" | "last" => "Blink",
        "caption" => "A\nBlink",
        "between" => "A\nCap\nBlink",
        _ => unreachable!("{name}"),
    };
    let sid = frame(s, 36, text);
    let t = match name {
        "start" => table(s, sid, 0),
        "end" | "last" => table(s, sid, 5),
        "between" => {
            table(s, sid, 5);
            table(s, sid, 1)
        }
        "two" => {
            table(s, sid, 1);
            table(s, sid, 1)
        }
        _ => table(s, sid, 1),
    };
    if name == "end" {
        // Without the empty paragraph a table at the end of the text gets after it ("last").
        let len = story(s, sid).len();
        run(s, "story.replaceRange", &json!({"story": sid.0, "start": len - 1, "end": len, "text": ""}));
    }
    if name == "caption" {
        select(s, sid, 2, 2);
        run(s, "table.options", &json!({"story": sid.0, "table": t, "caption": {"paragraphs": 1, "position": "after"}}));
        let at = story(s, sid).para_ranges()[2].start;
        select(s, sid, at, at);
        run(s, "text.insert", &json!({"text": "Cap"}));
    }
    if name == "nested" {
        caret_in_cell(s, sid, t, 0);
        run(s, "text.insert", &json!({"text": "CD"}));
        caret_in_cell(s, sid, t, 1);
        run(s, "table.insert", &json!({"rows": 1, "cols": 1}));
        let end = story(s, sid).len();
        select(s, sid, end, end);
        run(s, "footnote.insert", &json!({"text": "foot"}));
    }
    if !matches!(name, "end" | "last") {
        // The destination is in a story of its own, away from what the rows change.
        let to = frame(s, 380, "Go");
        select(s, to, 0, 0);
        let anchor = run(s, "anchor.create", &json!({"name": "there"}))["id"].clone();
        let at = story(s, sid).text.find("Blink").unwrap();
        select(s, sid, at + 1, at + 1);
        run(s, "xref.insert", &json!({"anchor": anchor, "format": "Page Number"}));
    }
    let at = story(s, sid).text.find("link").unwrap();
    select(s, sid, at, at + 4);
    run(s, "hyperlink.create", &json!({"url": "https://a.example"}));
    select(s, sid, 0, 0);
    Fixture { sid, table: t }
}

/// Put a formatted copy on the clipboard: 0 a table alone, 1 "x" and the table, 2 the table with
/// "x" before and "y" after it, 3 the table with its returns, 4 the table and the return after it.
fn copy_a_table(s: &mut Session, copy: usize) {
    let sid = frame(s, 380, "x\ny");
    let t = table(s, sid, 1);
    caret_in_cell(s, sid, t, 0);
    run(s, "text.insert", &json!({"text": "k"}));
    let len = story(s, sid).len();
    let (a, b) = [(2, len - 2), (0, len - 2), (0, len), (1, len - 1), (2, len - 1)][copy];
    select(s, sid, a, b);
    run(s, "edit.copy", &json!({}));
    let f = story(s, sid).frames[0];
    run(s, "edit.clear", &json!({"ids": [f.0]}));
}

/// The fixture's texts: its story, and in "nested" the table's cell.
fn texts(s: &Session, f: &Fixture) -> (String, Option<String>) {
    let st = story(s, f.sid);
    let cell = st.tables.get(&f.table).map(|t| shown(&t.cells[0].text.text)).filter(|t| !t.is_empty());
    (shown(&st.text), cell)
}

/// What the hyperlink covers, and whether the cross-reference still stands before "link" and
/// finds its destination.
fn links(s: &Session, sid: StoryId) -> (Vec<String>, bool) {
    let d = &s.doc().unwrap().doc;
    let st = d.story(sid).unwrap();
    let on = d
        .hyperlinks
        .iter()
        .filter_map(|h| match &h.source {
            HyperlinkSource::Text { story, start, end } if *story == sid => Some(st.text.get(*start..*end).unwrap_or("?").to_string()),
            _ => None,
        })
        .collect();
    (on, st.xrefs.iter().all(|x| d.generated_xref_text(x.target, &x.format).is_some()))
}

/// The story is consistent and all of it is drawn: every table anchor has a paragraph and a
/// table of its own, and nothing is overset.
fn sound(s: &mut Session, sid: StoryId) -> Result<(), String> {
    let st = story(s, sid);
    let anchors = st.text.matches(designcraft_doc::TABLE_ANCHOR).count();
    if st.tables.len() != anchors || st.paras.iter().filter(|p| p.table.is_some()).count() != anchors {
        return Err(format!("{anchors} anchors, {} tables", st.tables.len()));
    }
    let got = s.execute("story.get", &json!({"story": sid.0})).map_err(|e| e.to_string())?;
    if !got["overset"].is_null() || got["lines"].as_u64().unwrap_or(0) == 0 {
        return Err(format!("not all set: overset {} lines {}", got["overset"], got["lines"]));
    }
    s.doc().unwrap().doc.check().map_err(|e| format!("check: {e}"))
}

/// The counts a Change reports: made, passed over as tables, and returns kept beside a table.
type Counts = (u64, u64, u64);

fn counts(r: &Value) -> Counts {
    let n = |k: &str| r[k].as_u64().unwrap_or(0);
    (n("count"), n("tablesSkipped"), n("returnsKept"))
}

/// One pattern over one fixture, with what it must leave, written by hand. `▦` is a table.
struct Row {
    find: &'static str,
    change: &'static str,
    fixture: &'static str,
    /// The story's text afterwards.
    text: &'static str,
    /// What Change All reports for the story alone.
    counts: Counts,
    /// What Document scope adds from cells and footnotes.
    rest: Counts,
    /// The cell's text afterwards in Document scope ("nested" only).
    cell: Option<&'static str>,
    /// The caption's text afterwards ("caption" only).
    caption: Option<&'static str>,
    /// What the hyperlink covers afterwards ("": a match that covers all of it drops it).
    link: &'static str,
    /// A second run changes nothing.
    settles: bool,
    /// Whether the pattern has matches of some length only, which Change can take one by one.
    steps: bool,
}

const ROW: Row = Row {
    find: "",
    change: "",
    fixture: "",
    text: "",
    counts: (0, 0, 0),
    rest: (0, 0, 0),
    cell: None,
    caption: None,
    link: "link",
    settles: false,
    steps: true,
};

/// The fixtures' own texts, for rows that change nothing.
const TWO: &str = "A\n▦\n▦\nB§link";
const START: &str = "▦\nB§link";
const END: &str = "Blink\n▦";
const CAPTION: &str = "A\n▦\nCap\nB§link";
const BETWEEN: &str = "A\n▦\nCap\n▦\nB§link";
const NESTED: &str = "A\n▦\nB§link†";
const CELL: &str = "C\n▦\nD";

#[rustfmt::skip]
fn rows() -> Vec<Row> {
    let row = |find, change, fixture, text, counts| Row { find, change, fixture, text, counts, ..ROW };
    let cap = |find, change, text, counts, caption| Row { caption: Some(caption), ..row(find, change, "caption", text, counts) };
    let nest = |find, change, text, counts, cell, rest| Row { cell: Some(cell), rest, ..row(find, change, "nested", text, counts) };
    let mut out = vec![
        // Joining paragraphs keeps the returns that give a table its paragraph.
        Row { settles: true, ..row(r"\r", "", "two", TWO, (0, 0, 3)) },
        Row { settles: true, ..row(r"\r", "", "start", START, (0, 0, 1)) },
        Row { settles: true, ..row(r"\r", "", "end", END, (0, 0, 1)) },
        Row { settles: true, ..cap(r"\r", "", "A\n▦\nCapB§link", (1, 0, 2), "CapB§link") },
        Row { settles: true, ..row(r"\r", "", "between", BETWEEN, (0, 0, 4)) },
        Row { settles: true, ..nest(r"\r", "", NESTED, (0, 0, 2), CELL, (0, 0, 2)) },
        row(r"\r", " ", "two", "A \n▦\n \n▦\n B§link", (3, 0, 0)),
        row(r"\r", " ", "start", "▦\n B§link", (1, 0, 0)),
        row(r"\r", " ", "end", "Blink \n▦", (1, 0, 0)),
        cap(r"\r", " ", "A \n▦\n Cap B§link", (3, 0, 0), " Cap B§link"),
        row(r"\r", " ", "between", "A \n▦\n Cap \n▦\n B§link", (4, 0, 0)),
        nest(r"\r", " ", "A \n▦\n B§link†", (2, 0, 0), "C \n▦\n D", (2, 0, 0)),
        Row { settles: true, ..row(r"\r", "", "last", "Blink\n▦", (1, 0, 1)) },
        // A return matched through what is beside it.
        row(r"(?<=\x{E009})\r", "X", "two", "A\n▦\nX\n▦\nXB§link", (2, 0, 0)),
        row(r"(?<=\x{E009})\r", "X", "start", "▦\nXB§link", (1, 0, 0)),
        row(r"(?<=\x{E009})\r", "X", "end", END, (0, 0, 0)),
        row(r"(?<=\x{E009})\r", "X", "last", "Blink\n▦\nX", (1, 0, 0)),
        cap(r"(?<=\x{E009})\r", "X", "A\n▦\nXCap\nB§link", (1, 0, 0), "XCap"),
        row(r"(?<=\x{E009})\r", "X", "between", "A\n▦\nXCap\n▦\nXB§link", (2, 0, 0)),
        nest(r"(?<=\x{E009})\r", "X", "A\n▦\nXB§link†", (1, 0, 0), "C\n▦\nXD", (1, 0, 0)),
        row(r"\r(?=\x{E009})", "Z", "two", "AZ\n▦\nZ\n▦\nB§link", (2, 0, 0)),
        row(r"\r(?=\x{E009})", "Z", "start", START, (0, 0, 0)),
        row(r"\r(?=\x{E009})", "Z", "end", "BlinkZ\n▦", (1, 0, 0)),
        cap(r"\r(?=\x{E009})", "Z", "AZ\n▦\nCap\nB§link", (1, 0, 0), "Cap"),
        row(r"\r(?=\x{E009})", "Z", "between", "AZ\n▦\nCapZ\n▦\nB§link", (2, 0, 0)),
        nest(r"\r(?=\x{E009})", "Z", "AZ\n▦\nB§link†", (1, 0, 0), "CZ\n▦\nD", (1, 0, 0)),
        // A match that deletes a table with the return before it, beside one that deletes returns.
        row(r"\r\x{E009}|\r", "", "two", "AB§link", (3, 0, 0)),
        Row { settles: true, ..row(r"\r\x{E009}|\r", "", "start", START, (0, 0, 1)) },
        row(r"\r\x{E009}|\r", "", "end", "Blink", (1, 0, 0)),
        row(r"\r\x{E009}|\r", "", "caption", "ACapB§link", (3, 0, 0)),
        row(r"\r\x{E009}|\r", "", "between", "ACapB§link", (4, 0, 0)),
        row(r"\r\x{E009}|\r", "", "nested", "AB§link†", (2, 0, 0)),
        // The same with the table matched alone: it stays, and so do its returns.
        Row { settles: true, ..row(r"\x{E009}|\r", "", "two", TWO, (0, 2, 3)) },
        Row { settles: true, ..row(r"\x{E009}|\r", "", "start", START, (0, 1, 1)) },
        Row { settles: true, ..row(r"\x{E009}|\r", "", "end", END, (0, 1, 1)) },
        Row { settles: true, ..cap(r"\x{E009}|\r", "", "A\n▦\nCapB§link", (1, 1, 2), "CapB§link") },
        Row { settles: true, ..row(r"\x{E009}|\r", "", "between", BETWEEN, (0, 2, 4)) },
        Row { settles: true, ..nest(r"\x{E009}|\r", "", NESTED, (0, 1, 2), CELL, (0, 1, 2)) },
        // Adjacent matches at an anchor, where one edit sees what the other leaves.
        row(r"\r|Cap", "", "caption", "A\n▦\nB§link", (2, 0, 2)),
        row(r"\r|Cap", "", "between", "A\n▦\n▦\nB§link", (2, 0, 3)),
        cap(r"\r|Cap", "X", "AX\n▦\nXXXB§link", (4, 0, 0), "XXXB§link"),
        row(r"\r|Cap", "X", "between", "AX\n▦\nXXX\n▦\nXB§link", (5, 0, 0)),
        cap(r"\r|C", "", "A\n▦\napB§link", (2, 0, 2), "apB§link"),
        row(r"\r|C", "", "between", "A\n▦\nap\n▦\nB§link", (1, 0, 4)),
        // A formatted copy that ends in a table ("x", a table).
        row(r"\r", "~c", "two", "Ax\n▦\n▦\nx\n▦\n▦\nx\n▦\nB§link", (3, 0, 0)),
        row(r"\r", "~c", "start", "▦\nx\n▦\nB§link", (1, 0, 0)),
        row(r"\r", "~c", "end", "Blinkx\n▦\n▦", (1, 0, 0)),
        cap(r"\r", "~c", "Ax\n▦\n▦\nCapx\n▦\nB§link", (2, 0, 1), "Capx"),
        row(r"\r", "~c", "between", "Ax\n▦\n▦\nx\n▦\nCapx\n▦\n▦\nx\n▦\nB§link", (4, 0, 0)),
        nest(r"\r", "~c", "Ax\n▦\n▦\nx\n▦\nB§link†", (2, 0, 0), "Cx\n▦\n▦\nx\n▦\nD", (2, 0, 0)),
    ];
    // Matches that are only a table, or the edges of its paragraph: every fixture stays as it is.
    let all = [("two", TWO, 2), ("start", START, 1), ("end", END, 1), ("caption", CAPTION, 1), ("between", BETWEEN, 2), ("nested", NESTED, 1)];
    let alone = [(r"\x{E009}", "", true), (r"\x{E009}", "TABLE", true), (r"(\x{E009})", "<$1>", true), (r"\x{E009}", "~c", true), (r"(?<=\x{E009})", "x", false), (r"(?=\x{E009})", "x", false)];
    for (find, change, steps) in alone {
        for (fixture, text, tables) in all {
            let nested = fixture == "nested";
            out.push(Row { settles: true, steps, cell: nested.then_some(CELL), rest: (0, u64::from(nested), 0),
                caption: (fixture == "caption").then_some("Cap"), ..row(find, change, fixture, text, (0, tables, 0)) });
        }
    }
    // "Each paragraph" patterns pass over a table's paragraph, so a second run changes nothing.
    // Document scope also puts a bullet in each empty cell, and changes the footnote and the
    // cross-reference's destination ("Go").
    for (find, change) in [(r"^(?!• )", "• "), (r"^(?!• )(.*)$", "• $1")] {
        let link = if change == "• " { "link" } else { "" };
        let edge = |fixture, text, counts, rest| Row { link, settles: true, steps: false, rest, ..row(find, change, fixture, text, counts) };
        out.extend([
            edge("two", "• A\n▦\n▦\n• B§link", (2, 2, 0), (3, 0, 0)),
            edge("start", "▦\n• B§link", (1, 1, 0), (2, 0, 0)),
            edge("end", "• Blink\n▦", (1, 1, 0), (1, 0, 0)),
            edge("last", "• Blink\n▦\n• ", (2, 1, 0), (1, 0, 0)),
            Row { caption: Some("• Cap"), ..edge("caption", "• A\n▦\n• Cap\n• B§link", (3, 1, 0), (2, 0, 0)) },
            edge("between", "• A\n▦\n• Cap\n▦\n• B§link", (3, 2, 0), (3, 0, 0)),
            Row { cell: Some("• C\n▦\n• D"), ..edge("nested", "• A\n▦\n• B§link†", (2, 1, 0), (5, 1, 0)) },
        ]);
    }
    let edge = |fixture, text, counts| Row { link: "link.", settles: true, rest: (u64::from(fixture != "end"), 0, 0), ..row(r"([^.\r])$", "$1.", fixture, text, counts) };
    out.extend([
        edge("two", "A.\n▦\n▦\nB§link.", (2, 2, 0)),
        edge("start", "▦\nB§link.", (1, 1, 0)),
        edge("end", "Blink.\n▦", (1, 1, 0)),
        Row { caption: Some("Cap."), ..edge("caption", "A.\n▦\nCap.\nB§link.", (3, 1, 0)) },
        edge("between", "A.\n▦\nCap.\n▦\nB§link.", (3, 2, 0)),
    ]);
    out
}

fn add(a: Counts, b: Counts) -> Counts {
    (a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

/// Run one row through `entry`; what is wrong with the result, if anything.
fn check(row: &Row, entry: &str) -> Result<(), String> {
    let mut s = Session::new();
    run(&mut s, "file.new", &json!({}));
    let mut docs = vec![build(&mut s, row.fixture)];
    if entry == "allDocuments" {
        run(&mut s, "file.new", &json!({}));
        docs.push(build(&mut s, row.fixture));
    }
    if row.change == "~c" {
        copy_a_table(&mut s, 1);
        select(&mut s, docs[docs.len() - 1].sid, 0, 0);
    }
    let sid = docs[docs.len() - 1].sid;
    let before = (s.doc().unwrap().doc.clone(), links(&s, sid));
    let whole = matches!(entry, "document" | "allDocuments");
    let stepped = matches!(entry, "change" | "changeStory");
    let mut p = json!({"find": row.find, "grep": true, "change": row.change, "scope": if entry == "change" { "document" } else { entry }});
    if entry == "changeStory" {
        p["scope"] = json!("story");
    }
    if entry == "selection" {
        let len = story(&s, sid).len();
        select(&mut s, sid, 0, len);
    }
    let mut got = (0, 0, 0);
    if stepped {
        let mut found = p.clone();
        found["found"] = json!(true);
        let mut left = 40;
        while !run(&mut s, "find.next", &p).is_null() {
            got = add(got, counts(&run(&mut s, "find.change", &found)));
            left -= 1;
            if left == 0 {
                return Err(format!("Change/Find doesn't end: {:?}", texts(&s, &docs[0]).0));
            }
        }
    } else {
        got = counts(&run(&mut s, "find.change", &p));
    }
    let want = match entry {
        "allDocuments" => add(add(row.counts, row.rest), add(row.counts, row.rest)),
        "document" | "change" => add(row.counts, row.rest),
        _ => row.counts,
    };
    let mut wrong = Vec::new();
    for (i, f) in docs.iter().enumerate() {
        run(&mut s, "file.activate", &json!({"index": i}));
        let (text, cell) = texts(&s, f);
        if text != row.text {
            wrong.push(format!("text {text:?}, not {:?}", row.text));
        }
        if let Some(c) = row.cell
            && cell.as_deref() != Some(if whole || entry == "change" { c } else { CELL })
        {
            wrong.push(format!("cell {cell:?}, not {c:?}"));
        }
        if let Some(c) = row.caption {
            let st = story(&s, f.sid);
            let ranges = st.para_ranges();
            let caption: Vec<String> = st.caption_paras(f.table).into_iter().map(|i| shown(&st.text[ranges[i].clone()])).collect();
            if caption != [c] {
                wrong.push(format!("caption {caption:?}, not {c:?}"));
            }
        }
        let on = links(&s, f.sid);
        if (on.0.concat().as_str(), on.1) != (row.link, true) {
            wrong.push(format!("links {on:?}"));
        }
        if let Err(e) = sound(&mut s, f.sid) {
            wrong.push(e);
        }
    }
    if got != want {
        wrong.push(format!("reported {got:?}, not {want:?}"));
    }
    if row.settles && !stepped && entry != "selection" {
        let again = counts(&run(&mut s, "find.change", &p));
        let text = texts(&s, &docs[docs.len() - 1]).0;
        if again.0 != 0 || text != row.text {
            wrong.push(format!("a second run made {again:?}: {text:?}"));
        }
    }
    // One undo takes back a Change All that changed something; one that changed nothing left no step.
    if !stepped && !row.settles && got.0 > 0 {
        run(&mut s, "edit.undo", &json!({}));
        if Some(story(&s, sid)) != before.0.story(sid) || links(&s, sid) != before.1 {
            wrong.push(format!("undo left {:?}", texts(&s, &docs[docs.len() - 1]).0));
        }
    }
    if got.0 == 0 && !stepped && !std::sync::Arc::ptr_eq(&s.doc().unwrap().doc, &before.0) {
        wrong.push("a Change that made nothing left an undo step".into());
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("; ")) }
}

/// Changes that touch a table, its returns, its caption or its paragraph's edges, through every
/// entry point and scope: the paragraphs, captions and links are the ones written in the row, and
/// the result says how many matches were passed over because of a table.
#[test]
fn a_change_next_to_tables_keeps_paragraphs_captions_and_links() {
    let (mut ran, mut failed) = (0, Vec::new());
    for row in rows() {
        let mut entries = vec!["document", "story", "selection", "allDocuments"];
        if row.steps {
            entries.extend(["change", "changeStory"]);
        }
        for entry in entries {
            ran += 1;
            if let Err(e) = check(&row, entry) {
                failed.push(format!("{} {} → {:?} {entry}: {e}", row.fixture, row.find, row.change));
            }
        }
    }
    assert!(failed.is_empty(), "{} of {ran} rows failed:\n{}", failed.len(), failed.join("\n"));
}

/// Change All with `first` passes over a table and changes the first match that is text, in the
/// next document when this one has only tables to find.
#[test]
fn change_first_passes_over_tables() {
    let mut s = Session::new();
    run(&mut s, "file.new", &json!({}));
    let f = build(&mut s, "start");
    let p = json!({"find": r"^(?!• )", "grep": true, "change": "• ", "first": true, "scope": "story"});
    assert_eq!(counts(&run(&mut s, "find.change", &p)), (1, 1, 0));
    assert_eq!(texts(&s, &f).0, "▦\n• B§link");

    run(&mut s, "file.new", &json!({}));
    let g = build(&mut s, "one");
    run(&mut s, "file.activate", &json!({"index": 0}));
    let p = json!({"find": r"\x{E009}|^A", "grep": true, "change": "Q", "first": true, "scope": "allDocuments"});
    assert_eq!(counts(&run(&mut s, "find.change", &p)), (1, 1, 0));
    assert_eq!(texts(&s, &f).0, "▦\n• B§link");
    run(&mut s, "file.activate", &json!({"index": 1}));
    assert_eq!(texts(&s, &g).0, "Q\n▦\nB§link");
}

/// Change on a table Find Next found changes nothing and says so, leaves no undo step, and Find
/// Next goes on to the next match in each scope.
#[test]
fn change_on_a_found_table_says_so_and_find_next_goes_on() {
    for scope in ["document", "story", "selection"] {
        let mut s = Session::new();
        run(&mut s, "file.new", &json!({}));
        let f = build(&mut s, "one");
        if scope == "selection" {
            let len = story(&s, f.sid).len();
            select(&mut s, f.sid, 0, len);
        }
        let p = json!({"find": r"\x{E009}|k", "grep": true, "change": "Q", "scope": scope});
        let mut found = p.clone();
        found["found"] = json!(true);
        assert_eq!(run(&mut s, "find.next", &p)["start"], 2, "{scope}: Find Next still finds the table");
        let doc = s.doc().unwrap().doc.clone();
        for _ in 0..2 {
            assert_eq!(run(&mut s, "find.change", &found), json!({"count": 0, "tablesSkipped": 1}), "{scope}");
        }
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc().unwrap().doc), "{scope}: no edit was made");
        run(&mut s, "find.next", &p);
        assert_eq!(counts(&run(&mut s, "find.change", &found)), (1, 0, 0), "{scope}: the next match is text");
        assert_eq!(texts(&s, &f).0, "A\n▦\nB§linQ", "{scope}");
        assert!(run(&mut s, "find.next", &p).is_null(), "{scope}");
    }
}

/// A match that is only a table is passed over by Change as by Change All, also when the match
/// begins in text before the table (`\K`).
#[test]
fn change_passes_over_a_table_whose_match_begins_before_it() {
    let start = |find: &str| {
        let mut s = Session::new();
        run(&mut s, "file.new", &json!({}));
        let f = build(&mut s, "one");
        (s, f, json!({"find": find, "grep": true, "change": "Q", "scope": "story"}))
    };
    for find in [r"\r\K\x{E009}", r"A\r\K\x{E009}"] {
        let (mut s, f, p) = start(find);
        let before = texts(&s, &f).0;
        let all = run(&mut s, "find.change", &p);
        assert_eq!((counts(&all), texts(&s, &f).0), ((0, 1, 0), before.clone()), "{find}: Change All");

        let (mut s, f, p) = start(find);
        assert!(!run(&mut s, "find.next", &p).is_null(), "{find}: Find Next finds the table");
        let mut found = p.clone();
        found["found"] = json!(true);
        let one = run(&mut s, "find.change", &found);
        assert_eq!((counts(&one), texts(&s, &f).0), (counts(&all), before), "{find}: Change");
    }
}

/// A Change that only formats still reaches a table's paragraph.
#[test]
fn a_format_only_change_takes_a_tables_paragraph() {
    let mut s = Session::new();
    run(&mut s, "file.new", &json!({}));
    let f = build(&mut s, "one");
    run(&mut s, "style.paragraph.create", &json!({"name": "Body"}));
    let r = run(&mut s, "find.change", &json!({"find": "^", "grep": true, "paraStyle": "Body", "scope": "story"}));
    assert_eq!(r, json!({"count": 3}));
    assert!(story(&s, f.sid).paras.iter().all(|p| p.style == "Body"), "{:?}", story(&s, f.sid).paras);
    let r = run(&mut s, "find.change", &json!({"find": r"\x{E009}", "grep": true, "attrs": {"size": 30}, "scope": "story"}));
    assert_eq!(r, json!({"count": 1}));
    assert_eq!(texts(&s, &f).0, "A\n▦\nB§link");
}

/// The Text tab, and a Find Format with nothing to find, pass over a table as GREP does.
#[test]
fn text_and_format_searches_pass_over_a_table() {
    let anchor = designcraft_doc::TABLE_ANCHOR.to_string();
    let style = json!({"paraStyle": "Body"});
    for (p, want, counted) in [
        (json!({"find": anchor, "change": "Q"}), "A\n▦\nB§link", (0, 1, 0)),
        (json!({"find": format!("{anchor}^p"), "change": "Q"}), "A\nQB§link", (1, 0, 0)),
        (json!({"find": "^p", "change": ""}), "A\n▦\nB§link", (0, 0, 2)),
        (json!({"find": "", "change": "Q", "findFormat": style}), "Q\n▦\nB§link", (1, 1, 0)),
    ] {
        let mut s = Session::new();
        run(&mut s, "file.new", &json!({}));
        let f = build(&mut s, "one");
        run(&mut s, "style.paragraph.create", &json!({"name": "Body"}));
        // The first paragraph and the table's have the style.
        run(&mut s, "find.change", &json!({"find": r"^(?=[A\x{E009}])", "grep": true, "paraStyle": "Body", "story": f.sid.0}));
        let mut p = p;
        p["story"] = json!(f.sid.0);
        assert_eq!(counts(&run(&mut s, "find.change", &p)), counted, "{p}");
        assert_eq!(texts(&s, &f).0, want, "{p}");
    }
}

/// A caption above its table keeps its place there when the return between them is matched.
#[test]
fn a_caption_before_its_table_stays_a_caption() {
    for (find, change, want, caption) in [
        (r"\r", "", "ACap\n▦\nB§link", None),
        (r"\r(?=\x{E009})", "", "A\nCap\n▦\nB§link", Some("Cap")),
        (r"\r(?=\x{E009})", "Z", "A\nCapZ\n▦\nB§link", Some("CapZ")),
        (r"p\r", "Z", "A\nCaZ\n▦\nB§link", Some("CaZ")),
    ] {
        let mut s = Session::new();
        run(&mut s, "file.new", &json!({}));
        let f = build(&mut s, "one");
        select(&mut s, f.sid, 2, 2);
        run(&mut s, "table.options", &json!({"story": f.sid.0, "table": f.table, "caption": {"paragraphs": 1, "position": "before"}}));
        select(&mut s, f.sid, 2, 2);
        run(&mut s, "text.insert", &json!({"text": "Cap"}));
        run(&mut s, "find.change", &json!({"find": find, "grep": true, "change": change, "story": f.sid.0}));
        assert_eq!(texts(&s, &f).0, want, "{find} {change}");
        let st = story(&s, f.sid);
        let ranges = st.para_ranges();
        let got: Vec<String> = st.caption_paras(f.table).into_iter().map(|i| shown(&st.text[ranges[i].clone()])).collect();
        assert_eq!(got, caption.map(str::to_string).into_iter().collect::<Vec<_>>(), "{find} {change}");
        sound(&mut s, f.sid).unwrap_or_else(|e| panic!("{find} {change}: {e}"));
        assert_eq!(links(&s, f.sid).0, ["link"], "{find} {change}");
    }
}

/// Away from tables, the new text takes the format of the match's first character, the
/// characters it shares with the match too.
#[test]
fn a_change_away_from_tables_takes_the_format_of_the_first_character() {
    let mut s = Session::new();
    run(&mut s, "file.new", &json!({}));
    let sid = frame(&mut s, 36, "A\nthe cat sat");
    table(&mut s, sid, 1);
    let at = story(&s, sid).text.find("cat").unwrap();
    for (k, size) in [(0, 20.0), (1, 14.0), (2, 30.0)] {
        select(&mut s, sid, at + k, at + k + 1);
        run(&mut s, "type.char", &json!({"size": size}));
    }
    assert_eq!(counts(&run(&mut s, "find.change", &json!({"find": "cat", "change": "cut"}))), (1, 0, 0));
    let st = story(&s, sid);
    let sizes: Vec<_> = (0..3).map(|k| st.format_after(at + k).over.size).collect();
    assert_eq!(sizes, [Some(20.0); 3]);
}

/// A formatted copy with a table in it goes into text with the table in a paragraph of its own:
/// inside a paragraph, twice in a row, and between two tables, where a return the copy ends with
/// is the one that keeps them apart.
#[test]
fn a_clipboard_table_changed_into_text_keeps_a_paragraph_of_its_own() {
    let mut failed = Vec::new();
    for (fixture, find, copy, change, want) in [
        ("end", "i", 0, "~c", "Bl\n▦\nnk\n▦"),
        ("end", "i", 1, "~c", "Blx\n▦\nnk\n▦"),
        ("end", "i", 2, "~c", "Blx\n▦\nynk\n▦"),
        ("end", "i", 3, "~c", "Bl\n▦\nnk\n▦"),
        ("end", "i", 0, "~c~c", "Bl\n▦\n▦\nnk\n▦"),
        ("end", "i", 1, "~c~c", "Blx\n▦\nx\n▦\nnk\n▦"),
        ("end", "i", 0, "<~c>", "Bl<\n▦\n>nk\n▦"),
        ("two", r"(?<=\x{E009})\r(?=\x{E009})", 3, "~c", "A\n▦\n▦\n▦\nB§link"),
        ("two", r"(?<=\x{E009})\r(?=\x{E009})", 4, "~c", "A\n▦\n▦\n▦\nB§link"),
        ("two", r"(?<=\x{E009})\r(?=\x{E009})", 3, "~cz", "A\n▦\n▦\nz\n▦\nB§link"),
        ("two", r"(?<=\x{E009})\r(?=\x{E009})", 3, "~cz~c", "A\n▦\n▦\nz\n▦\n▦\nB§link"),
        ("two", r"(\x{E009})\r(\x{E009})", 3, "$1~c$2", "A\n▦\n▦\n▦\nB§link"),
        ("two", r"(\x{E009})\r(\x{E009})", 3, "q~c$2", "A\nq\n▦\n▦\nB§link"),
        ("two", r"\rB", 3, "~cB~cB", "A\n▦\n▦\n▦\nB\n▦\nB§link"),
        ("start", r"\r", 3, "~c", "▦\n▦\nB§link"),
    ] {
        let mut s = Session::new();
        run(&mut s, "file.new", &json!({}));
        let sid = build(&mut s, fixture).sid;
        copy_a_table(&mut s, copy);
        let r = counts(&run(&mut s, "find.change", &json!({"find": find, "grep": true, "change": change, "story": sid.0})));
        let text = shown(&story(&s, sid).text);
        let sound = sound(&mut s, sid);
        // Every copy brings its table's text along, and no two tables share an id.
        let copied = story(&s, sid).tables.values().filter(|t| t.cells[0].text.text == "k").count();
        let links = links(&s, sid).0.concat();
        if r != (1, 0, 0) || text != want || sound.is_err() || copied != change.matches("~c").count() || (find != "i" && links != "link") {
            failed.push(format!("{fixture} {find} {copy} {change}: {r:?} {text:?}, not {want:?}; {sound:?}, {copied} copies, link {links:?}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Caption text a Change keeps stays the table's caption, whatever goes in between: plain text and
/// a copy without a table become part of it, on both sides of the table. A copy that holds a
/// table would part them, so that match is left as it was, unless no caption text stays behind it.
#[test]
fn caption_text_a_change_keeps_stays_the_caption() {
    // Copies: "0" a table alone, "pq" two paragraphs, "w" one, "t" text and a table, "T" a table between two texts.
    let below = "A\n▦\nCap\nB§link";
    let above = "A\nCap\n▦\nB§link";
    let (made, left) = ((1, 0, 0), (0, 0, 1));
    #[rustfmt::skip]
    let rows: &[(&str, &str, &str, &str, &str, Counts, &[&str])] = &[
        // Between the table and a caption below it.
        ("after", r"(?<=\x{E009})\r", "X\\rY", "", "A\n▦\nX\nYCap\nB§link", made, &["X", "YCap"]),
        ("after", r"(?<=\x{E009})\r", "~c", "pq", "A\n▦\np\nqCap\nB§link", made, &["p", "qCap"]),
        ("after", r"(?<=\x{E009})\r", "~c", "w", "A\n▦\nwCap\nB§link", made, &["wCap"]),
        ("after", r"(?<=\x{E009})\r", "~c", "t", below, left, &["Cap"]),
        ("after", r"(?<=\x{E009})\r", "~c", "T", below, left, &["Cap"]),
        ("after", r"(\x{E009})\r", "$1~c", "pq", "A\n▦\np\nqCap\nB§link", made, &["p", "qCap"]),
        ("after", r"(\x{E009})\r", "$1~c", "T", below, left, &["Cap"]),
        ("after", r"\r(\x{E009})", "\\r$1X", "", "A\n▦\nX\nCap\nB§link", made, &["X", "Cap"]),
        ("after", r"\r(\x{E009})", "\\r$1~c", "T", below, left, &["Cap"]),
        ("after", r"\r(\x{E009})", "~c$1", "T", "Ax\n▦\ny\n▦\nCap\nB§link", made, &["Cap"]),
        ("after", r"(?<=\x{E009})\r", "~c", "0", below, left, &["Cap"]),
        ("after", r"\r(\x{E009})", "\\r$1\\rNote", "", "A\n▦\nNote\nCap\nB§link", made, &["Note", "Cap"]),
        ("after", r"\r(\x{E009})", "$1X", "", "A\n▦\nX\nCap\nB§link", made, &["X", "Cap"]),
        ("after", r"(\x{E009})\r", "$1\\rNote\\r", "", "A\n▦\nNote\nCap\nB§link", made, &["Note", "Cap"]),
        // In the caption: what is left of it beside the table stays the caption.
        ("after", "a", "X\\rY", "", "A\n▦\nCX\nYp\nB§link", made, &["CX", "Yp"]),
        ("after", "a", "~c", "pq", "A\n▦\nCp\nqp\nB§link", made, &["Cp", "qp"]),
        ("after", "a", "~c", "T", below, left, &["Cap"]),
        ("after", "p", "~c", "pq", "A\n▦\nCap\nq\nB§link", made, &["Cap", "q"]),
        ("after", "p", "~c", "T", "A\n▦\nCax\n▦\ny\nB§link", made, &["Cax"]),
        // Part of the caption goes with the match, and all of it.
        ("after", r"\rC", "~c", "pq", "A\n▦\np\nqap\nB§link", made, &["p", "qap"]),
        ("after", r"\rC", "~c", "T", below, left, &["Cap"]),
        ("after", r"\rCap", "~c", "T", "A\n▦\nx\n▦\ny\nB§link", made, &["x"]),
        ("after", r"\r|Cap", "~c", "t", "Ax\n▦\n▦\nx\n▦\nx\n▦\nB§link", (3, 0, 1), &["x"]),
        // The same with the caption above the table.
        ("before", r"\r(?=\x{E009})", "X\\rY", "", "A\nCapX\nY\n▦\nB§link", made, &["CapX", "Y"]),
        ("before", r"\r(?=\x{E009})", "~c", "pq", "A\nCapp\nq\n▦\nB§link", made, &["Capp", "q"]),
        ("before", r"\r(?=\x{E009})", "~c", "w", "A\nCapw\n▦\nB§link", made, &["Capw"]),
        ("before", r"\r(?=\x{E009})", "~c", "t", above, left, &["Cap"]),
        ("before", r"\r(?=\x{E009})", "~c", "T", above, left, &["Cap"]),
        ("before", r"\r(\x{E009})", "~c$1", "pq", "A\nCapp\nq\n▦\nB§link", made, &["Capp", "q"]),
        ("before", r"\r(\x{E009})", "~c$1", "T", above, left, &["Cap"]),
        ("before", r"(\x{E009})\r", "$1~c", "T", "A\nCap\n▦\nx\n▦\nyB§link", made, &["Cap"]),
        ("before", r"Cap\r", "Cap\\rNote\\r", "", "A\nCap\nNote\n▦\nB§link", made, &["Cap", "Note"]),
        ("before", r"\r(?=\x{E009})", "\\rNote", "", "A\nCap\nNote\n▦\nB§link", made, &["Cap", "Note"]),
        ("before", r"(\x{E009})\r", "X$1\\r", "", "A\nCap\nX\n▦\nB§link", made, &["Cap", "X"]),
        ("before", r"(\x{E009})\r", "X\\r$1\\r", "", "A\nCap\nX\n▦\nB§link", made, &["Cap", "X"]),
        ("before", r"(\x{E009})\r", "~c$1\\r", "pq", "A\nCap\np\nq\n▦\nB§link", made, &["Cap", "p", "q"]),
        ("before", r"(\x{E009})\r", "~c$1\\r", "T", above, left, &["Cap"]),
        ("before", "a", "X\\rY", "", "A\nCX\nYp\n▦\nB§link", made, &["CX", "Yp"]),
        ("before", "a", "~c", "pq", "A\nCp\nqp\n▦\nB§link", made, &["Cp", "qp"]),
        ("before", "a", "~c", "T", above, left, &["Cap"]),
        ("before", "C", "~c", "pq", "A\np\nqap\n▦\nB§link", made, &["p", "qap"]),
        ("before", "C", "~c", "T", "A\nx\n▦\nyap\n▦\nB§link", made, &["yap"]),
        ("before", r"p\r", "~c", "pq", "A\nCap\nq\n▦\nB§link", made, &["Cap", "q"]),
        ("before", r"p\r", "~c", "T", above, left, &["Cap"]),
        ("before", r"Cap\r", "~c", "T", "A\nx\n▦\ny\n▦\nB§link", made, &["y"]),
        // In front of a caption above the table: the copy goes in, and only the caption's own
        // text (with what is joined to it) is the caption.
        ("before", r"\rC", "~c", "pq", "Ap\nqap\n▦\nB§link", made, &["qap"]),
        ("before", "^(?=Cap)", "~c", "pq", "A\np\nqCap\n▦\nB§link", made, &["qCap"]),
        ("before", "^(?=Cap)", "~c", "T", "A\nx\n▦\nyCap\n▦\nB§link", made, &["yCap"]),
        ("before", "(?<=A)\\r", "~c", "pq", "Ap\nqCap\n▦\nB§link", made, &["qCap"]),
        ("before", "(?<=A)\\r", "X\\rY", "", "AX\nYCap\n▦\nB§link", made, &["YCap"]),
    ];
    let (mut ran, mut failed) = (0, Vec::new());
    for &(side, find, change, copy, want, counted, caption) in rows {
        for stepped in [false, true] {
            if stepped && find.starts_with('^') {
                continue;
            }
            ran += 1;
            let mut s = Session::new();
            run(&mut s, "file.new", &json!({}));
            let f = build(&mut s, "one");
            let at = if side == "after" { story(&s, f.sid).para_ranges()[1].end + 1 } else { 2 };
            select(&mut s, f.sid, 2, 2);
            run(&mut s, "table.options", &json!({"story": f.sid.0, "table": f.table, "caption": {"paragraphs": 1, "position": side}}));
            select(&mut s, f.sid, at, at);
            run(&mut s, "text.insert", &json!({"text": "Cap"}));
            match copy {
                "0" => copy_a_table(&mut s, 0),
                "t" => copy_a_table(&mut s, 1),
                "T" => copy_a_table(&mut s, 2),
                "" => {}
                _ => {
                    let from = frame(&mut s, 380, if copy == "pq" { "p\nq" } else { copy });
                    let len = story(&s, from).len();
                    select(&mut s, from, 0, len);
                    run(&mut s, "edit.copy", &json!({}));
                }
            }
            let before = s.doc().unwrap().doc.clone();
            let mut p = json!({"find": find, "grep": true, "change": change, "story": f.sid.0});
            let mut got = (0, 0, 0);
            if stepped {
                select(&mut s, f.sid, 0, 0);
                for _ in 0..12 {
                    if run(&mut s, "find.next", &p).is_null() {
                        break;
                    }
                    p["found"] = json!(true);
                    got = add(got, counts(&run(&mut s, "find.change", &p)));
                    p["found"] = json!(false);
                }
            } else {
                got = counts(&run(&mut s, "find.change", &p));
            }
            let st = story(&s, f.sid);
            let ranges = st.para_ranges();
            let paras: Vec<String> = st.caption_paras(f.table).into_iter().map(|i| shown(&st.text[ranges[i].clone()])).collect();
            let (text, on) = (texts(&s, &f).0, links(&s, f.sid).0.concat());
            let sound = sound(&mut s, f.sid);
            if text != want || got != counted || paras != caption || on != "link" || sound.is_err() {
                failed.push(format!("{side} {find} → {change} {copy} stepped {stepped}: {text:?} {got:?} caption {paras:?} link {on:?} {sound:?}"));
            }
            if !stepped && got.0 > 0 {
                run(&mut s, "edit.undo", &json!({}));
            }
            if (!stepped || got.0 == 0) && s.doc().unwrap().doc.story(f.sid) != before.story(f.sid) {
                failed.push(format!("{side} {find} → {change} {copy} stepped {stepped}: the story isn't as it was"));
            }
        }
    }
    assert!(failed.is_empty(), "{} failed of {ran}:\n{}", failed.len(), failed.join("\n"));
}

/// Build a story from its paragraphs, written "A | ▦ | Cap†* | Blink" (`▦` a table, `*` a paragraph
/// of its caption, `†` a footnote), with a paragraph style of its own on each ("P0", "P1"…) and a
/// link on "link".
fn styled(s: &mut Session, paras: &str) -> StoryId {
    let paras: Vec<&str> = paras.split('|').map(|p| p.strip_prefix(' ').unwrap_or(p)).map(|p| p.strip_suffix(' ').unwrap_or(p)).collect();
    let given = paras;
    let without_notes: Vec<String> = given.iter().map(|p| p.replace('†', "")).collect();
    let paras: Vec<&str> = without_notes.iter().map(String::as_str).collect();
    let mut t = 0;
    // A table goes in at the end of the paragraph above it, but takes the place of an empty one:
    // that gets another one first.
    let body = |i: usize| match paras[i] {
        "▦" if i > 0 && paras[i - 1].is_empty() => Some(""),
        p if p == "▦" || p.ends_with('*') => None,
        p => Some(p),
    };
    let sid = frame(s, 36, &(0..paras.len()).filter_map(body).collect::<Vec<_>>().join("\n"));
    for i in (0..paras.len()).filter(|&i| paras[i] == "▦").rev() {
        let above = (0..i).filter_map(body).map(|p| p.len() + 1).sum::<usize>();
        t = table(s, sid, if body(i).is_some() { above } else { above.saturating_sub(1) });
    }
    let caption: Vec<&str> = paras.iter().filter_map(|p| p.strip_suffix('*')).collect();
    if !caption.is_empty() {
        let first = paras.iter().position(|p| p.ends_with('*')).unwrap();
        let position = if paras[first - 1] == "▦" { "after" } else { "before" };
        run(s, "table.options", &json!({"story": sid.0, "table": t, "caption": {"paragraphs": caption.len(), "position": position}}));
        for (i, text) in caption.iter().enumerate() {
            let at = story(s, sid).para_ranges()[first + i].start;
            select(s, sid, at, at);
            run(s, "text.insert", &json!({"text": text}));
        }
    }
    for (i, p) in given.iter().enumerate().rev() {
        if let Some(at) = p.find('†') {
            let at = story(s, sid).para_ranges()[i].start + at;
            select(s, sid, at, at);
            run(s, "footnote.insert", &json!({"text": "foot"}));
        }
    }
    for (i, r) in story(s, sid).para_ranges().into_iter().enumerate() {
        run(s, "style.paragraph.create", &json!({"name": format!("P{i}")}));
        select(s, sid, r.start, r.start);
        run(s, "style.paragraph.apply", &json!({"name": format!("P{i}")}));
    }
    if let Some(link) = story(s, sid).text.find("link") {
        select(s, sid, link, link + 4);
        run(s, "hyperlink.create", &json!({"url": "https://a.example"}));
    }
    select(s, sid, 0, 0);
    assert_eq!(written(s, sid, ""), given.iter().enumerate().map(|(i, p)| numbered(p, i)).collect::<Vec<_>>(), "the fixture");
    sid
}

fn numbered(para: &str, style: usize) -> String {
    para.strip_suffix('*').map_or_else(|| format!("{para}.{style}"), |p| format!("{p}.{style}*"))
}

/// Each paragraph as its text, its style's number and `*` in a caption: "Cap.2*". Where `want`
/// has a `?` for the style (one a copied table's paragraph brings), so has this.
fn written(s: &Session, sid: StoryId, want: &str) -> Vec<String> {
    let st = story(s, sid);
    let free: Vec<bool> = want.split(" | ").map(|p| p.trim_end_matches('*').ends_with(".?")).collect();
    let para = |(i, (p, r)): (usize, (&designcraft_doc::ParaFormat, std::ops::Range<usize>))| {
        let style = if free.get(i) == Some(&true) { "?" } else { p.style.strip_prefix('P').unwrap_or(&p.style) };
        format!("{}.{style}{}", shown(&st.text[r]), if p.caption_of.is_some() { "*" } else { "" })
    };
    st.paras.iter().zip(st.para_ranges()).enumerate().map(para).collect()
}

/// Put a formatted copy of a table and the caption below it, "c", on the clipboard.
fn copy_a_table_and_its_caption(s: &mut Session) {
    let from = frame(s, 380, "x\ny");
    let t = table(s, from, 1);
    run(s, "table.options", &json!({"story": from.0, "table": t, "caption": {"paragraphs": 1, "position": "after"}}));
    let at = story(s, from).para_ranges()[2].start;
    select(s, from, at, at);
    run(s, "text.insert", &json!({"text": "c"}));
    assert_eq!(written(s, from, "")[1..3].iter().map(|p| p.ends_with('*')).collect::<Vec<_>>(), [false, true], "the copy");
    let start = story(s, from).para_ranges()[1].start;
    select(s, from, start, at + 1);
    run(s, "edit.copy", &json!({}));
}

/// Put the text of a story of its own on the clipboard, "p" and "q" with a paragraph style each.
fn copy_two_paragraphs(s: &mut Session) {
    let from = frame(s, 380, "p\nq");
    for (at, name) in [(0, "Pp"), (2, "Pq")] {
        run(s, "style.paragraph.create", &json!({"name": name}));
        select(s, from, at, at);
        run(s, "style.paragraph.apply", &json!({"name": name}));
    }
    select(s, from, 0, 3);
    run(s, "edit.copy", &json!({}));
}

/// Change each match of `p` in turn with Find Next and Change, from the start of the story.
fn one_at_a_time(s: &mut Session, sid: StoryId, p: &Value) -> Counts {
    let mut found = p.clone();
    found["found"] = json!(true);
    let mut got = (0, 0, 0);
    select(s, sid, 0, 0);
    for _ in 0..24 {
        if run(s, "find.next", p).is_null() {
            break;
        }
        got = add(got, counts(&run(s, "find.change", &found)));
    }
    got
}

/// Which old paragraph each paragraph takes its style and its place in a caption from, all at once
/// and one at a time: joined paragraphs take the first one's style, the text after a match with a
/// return in its replacement keeps its own, and only text that was a caption, or that stands
/// between a table and its caption, is one.
#[test]
fn a_change_keeps_the_style_and_caption_of_the_paragraphs_around_it() {
    let after = "A | ▦ | Cap* | Blink";
    let before = "A | Cap* | ▦ | Blink";
    let after2 = "A | ▦ | Cap* | Note* | Blink";
    let before2 = "A | Cap* | Note* | ▦ | Blink";
    let (after_end, one, two, three) = ("A | ▦ | Cap* | Blink | End", "A | ▦ | Blink", "A | ▦ | ▦ | Blink", "A | ▦ | ▦ | ▦ | Blink");
    // Copies: "0" a table alone, "3" a table with its returns, "c" a table and its caption, "pq" two
    // paragraphs, styles "p" and "q".
    #[rustfmt::skip]
    let rows: &[(&str, &str, &str, &str, &str, u64)] = &[
        // Away from tables.
        ("Head  | Body | Blink", r" *\r", "\\r", "", "Head.0 | Body.1 | Blink.2", 2),
        ("Head |  | Body | Blink", r"\r\r+", "\\r", "", "Head.0 | Body.2 | Blink.3", 1),
        ("Head |  |  | Body", r"\r\r+", "\\r", "", "Head.0 | Body.3", 1),
        ("Head | Body | Blink", r"Head\r", "Title\\r", "", "Title.0 | Body.1 | Blink.2", 1),
        ("Head | Body | Blink", r"d\rB", "D\\rb", "", "HeaD.0 | body.1 | Blink.2", 1),
        ("Head | Body | Blink", r"(d)\r", "$1\\r\\r", "", "Head.0 | .0 | Body.1 | Blink.2", 1),
        ("Head | Body", r"d\r", "d\\r\\r", "", "Head.0 | .0 | Body.1", 1),
        ("Head | Body | Note | End", r"(.+)\r", "$1\\r\\r", "", "Head.0 | .0 | Body.1 | .1 | Note.2 | .2 | End.3", 3),
        ("Head  | Body", r" +\r", "\\r", "", "Head.0 | Body.1", 1),
        ("Head | Body", r"\r", " ", "", "Head Body.0", 1),
        ("Head | Note | Body", r"Note\r", "", "", "Head.0 | Body.1", 1),
        ("Head | Body | Blink", r"d\r", "", "", "HeaBody.0 | Blink.2", 1),
        // The match and the replacement begin with a return, and "Note: " was the second paragraph's.
        ("Intro | Note: text", r"\r(Note: )", "\\r$1\\r", "", "Intro.0 | Note: .1 | text.1", 1),
        // A return that moves to the other side of a footnote.
        ("Word† | Body", r"(~F)\r", "\\r$1", "", "Word.0 | †Body.1", 1),
        ("Word | † | Body", r"\r(~F)\r", "\\r$1", "", "Word.0 | †Body.2", 1),
        ("Word | †Body", r"\r(~F)", "\\r$1\\r", "", "Word.0 | †.1 | Body.1", 1),
        ("A | ▦ | Cap†* | Blink", r"(~F)\r", "\\r$1", "", "A.0 | ▦.1 | Cap.2* | †Blink.3", 1),
        ("A | ▦ | Blink† | End", r"(~F)\r", "\\r$1", "", "A.0 | ▦.1 | Blink.2 | †End.3", 1),
        // A caption's outer return, put back.
        (after, r"\r", "\\r", "", "A.0 | ▦.1 | Cap.2* | Blink.3", 3),
        ("A | ▦ | Cap * | Blink", r" +\r", "\\r", "", "A.0 | ▦.1 | Cap.2* | Blink.3", 1),
        ("A | ▦ | Cap * | Blink", r" *\r", "\\r", "", "A.0 | ▦.1 | Cap.2* | Blink.3", 3),
        (after, r"\r+", "\\r", "", "A.0 | ▦.1 | Cap.2* | Blink.3", 3),
        (after, r"Cap\r", "Caption\\r", "", "A.0 | ▦.1 | Caption.2* | Blink.3", 1),
        (after, r"Cap\r", "$0", "", "A.0 | ▦.1 | Cap.2* | Blink.3", 1),
        (after2, r"Note\r", "X\\r", "", "A.0 | ▦.1 | Cap.2* | X.3* | Blink.4", 1),
        (before, r"\r", "\\r", "", "A.0 | Cap.1* | ▦.2 | Blink.3", 3),
        ("A  | Cap* | ▦ | Blink", r"A *\r", "A\\r", "", "A.0 | Cap.1* | ▦.2 | Blink.3", 1),
        (before, r"\rCap", "\\rCaption", "", "A.0 | Caption.1* | ▦.2 | Blink.3", 1),
        (before2, r"A\rCap\r", "B\\rX\\r", "", "B.0 | X.1* | Note.2* | ▦.3 | Blink.4", 1),
        // More returns than before: the paragraph after the match is still what it was.
        (after_end, r"(\w+)\r", "$1\\r\\r", "", "A.0 | .0 | ▦.1 | Cap.2* | .2 | Blink.3 | .3 | End.4", 3),
        (after_end, r"(Cap)\r(Blink)\r", "$1\\r$2\\r\\r", "", "A.0 | ▦.1 | Cap.2* | Blink.3 | .3 | End.4", 1),
        (before, r"A\r", "A\\r\\r", "", "A.0 | .0 | Cap.1* | ▦.2 | Blink.3", 1),
        (before, r"^(?=Cap)", "X\\r", "", "A.0 | X.1 | Cap.1* | ▦.2 | Blink.3", 1),
        (after, r"(?=B)", "\\r", "", "A.0 | ▦.1 | Cap.2* | .3 | Blink.3", 1),
        // A caption's text replaced, split, swapped.
        (after, r"a", "X\\rY", "", "A.0 | ▦.1 | CX.2* | Yp.2* | Blink.3", 1),
        ("A | ▦ | Cap Note* | Blink", r"(p) (Note)", "$1\\r$2", "", "A.0 | ▦.1 | Cap.2* | Note.2* | Blink.3", 1),
        (after, r"Cap", "New\\rMore", "", "A.0 | ▦.1 | New.2* | More.2* | Blink.3", 1),
        (after, r"Cap\r", "New\\rMore\\r", "", "A.0 | ▦.1 | New.2* | More.2 | Blink.3", 1),
        (after, r"\r(Cap)", "\\r$1\\r", "", "A.0 | ▦.1 | Cap.2* | .2* | Blink.3", 1),
        (before, r"\r(Cap)", "\\r$1\\rNote", "", "A.0 | Cap.1* | Note.1* | ▦.2 | Blink.3", 1),
        (after, r"(Cap)\r(Blink)", "$2\\r$1", "", "A.0 | ▦.1 | Blink.2* | Cap.3", 1),
        (after, r"(Cap)\r", "x\\r$1\\r", "", "A.0 | ▦.1 | x.2* | Cap.2 | Blink.3", 1),
        // The caption goes with that return.
        (after, r"Cap\r", "", "", "A.0 | ▦.1 | Blink.2", 1),
        (after, r"Cap\r", "X", "", "A.0 | ▦.1 | XBlink.2", 1),
        (after, r"Cap\rB", "", "", "A.0 | ▦.1 | link.2", 1),
        (after, r"Cap\rB", "X", "", "A.0 | ▦.1 | Xlink.2", 1),
        (after, r"Cap\rBlink", "", "", "A.0 | ▦.1 | .2", 1),
        (after, r"\rCap", "", "", "A.0 | ▦.1 | Blink.3", 1),
        (after, r"\rCap\r", "", "", "A.0 | ▦.1 | Blink.3", 1),
        (after, r"\rCap\r", "X", "", "A.0 | ▦.1 | XBlink.3", 1),
        (after, r"Cap\r", "~c", "pq", "A.0 | ▦.1 | p.2 | qBlink.q", 1),
        (after2, r"Note\r", "", "", "A.0 | ▦.1 | Cap.2* | Blink.3", 1),
        (after2, r"Note\rB", "X", "", "A.0 | ▦.1 | Cap.2* | Xlink.3", 1),
        (after2, r"Cap\rNote\r", "", "", "A.0 | ▦.1 | Blink.2", 1),
        (after2, r"Cap\rNote\r", "X", "", "A.0 | ▦.1 | XBlink.2", 1),
        (after2, r"\rCap\rNote\r", "\\r", "", "A.0 | ▦.1 | Blink.4", 1),
        (before, r"\rCap", "", "", "A.0 | ▦.2 | Blink.3", 1),
        (before, r"\rCap", "X", "", "AX.0 | ▦.2 | Blink.3", 1),
        (before, r"Cap\r", "", "", "A.0 | ▦.2 | Blink.3", 1),
        (before, r"A\rCap", "", "", ".0 | ▦.2 | Blink.3", 1),
        (before, r"A\rCap", "X", "", "X.0 | ▦.2 | Blink.3", 1),
        (before2, r"\rCap\rNote", "", "", "A.0 | ▦.3 | Blink.4", 1),
        (before2, r"\rCap\rNote", "X", "", "AX.0 | ▦.3 | Blink.4", 1),
        (before2, r"Cap\rNote\r", "", "", "A.0 | ▦.3 | Blink.4", 1),
        (before2, r"A\rCap\r", "", "", "Note.0* | ▦.3 | Blink.4", 1),
        // Part of the caption stays and is joined to what follows: one paragraph, one flag. Text
        // that stays above the caption makes it body text; a copy's return keeps the two apart.
        (after, r"p\r", "", "", "A.0 | ▦.1 | CaBlink.2*", 1),
        (after, r"p\r", "~c", "pq", "A.0 | ▦.1 | Cap.2* | qBlink.q", 1),
        (before, r"(?<=A)\r", "", "", "ACap.0 | ▦.2 | Blink.3", 1),
        (before, r"(?<=A)\r", "~c", "pq", "Ap.0 | qCap.q* | ▦.2 | Blink.3", 1),
        (before, r"A\r", "", "", "Cap.0* | ▦.2 | Blink.3", 1),
        (before, r"^(.*)\r", "$1", "", "ACap.0* | ▦.2 | Blink.3", 1),
        (before2, r"(A)\r(Cap)\r(Note)", "$1$2$3", "", "ACapNote.0 | ▦.3 | Blink.4", 1),
        // Beside a table's own return. The table keeps its style, whatever is joined with it.
        ("A | ▦ |  | Blink", r"\r\r+", "\\r", "", "A.0 | ▦.1 | Blink.3", 1),
        ("A | ▦ |  | Blink", r"\r", "", "", "A.0 | ▦.1 | Blink.3", 1),
        ("A |  | ▦ | Blink", r"^\r", "", "", "A.0 | ▦.2 | Blink.3", 1),
        ("A | ▦ |  | Blink", r"(\x{E009})\r", "\\r$1", "", "A.0 | .1 | ▦.1 | Blink.3", 1),
        (after, r"(?<=\x{E009})\r", "X\\rY", "", "A.0 | ▦.1 | X.2* | YCap.2* | Blink.3", 1),
        (before, r"\r(?=\x{E009})", "X\\rY", "", "A.0 | CapX.1* | Y.1* | ▦.2 | Blink.3", 1),
        (one, r"(?<=\x{E009})\r", "X\\rY\\r", "", "A.0 | ▦.1 | X.2 | Y.2 | Blink.2", 1),
        // The same below the paragraph of a table that goes.
        (one, r"\x{E009}\r", "\\r\\r", "", "A.0 | .1 | .2 | Blink.2", 1),
        // Touching matches. The return a table needs between two belongs to the one that adds it
        // when they are changed one at a time.
        (after, r"\r|Cap", "X", "", "AX.0 | ▦.1 | XXXBlink.2*", 4),
        (one, r"\r(\x{E009})", "$1\\r", "", "A.0 | ▦.1 | .1 | Blink.2", 1),
        (one, r"\r(\x{E009})|\r", "X$1", "", "AX.0 | ▦.1 | XBlink.2", 2),
        (two, r"\r(\x{E009})", "X$1", "", "AX.0 | ▦.1 | X.2 | ▦.2 | Blink.3", 2),
        (two, r"\r(\x{E009})", "$1\\r", "", "A.0 | ▦.1 | ▦.2 | .2 | Blink.3", 2),
        (three, r"\r(\x{E009})", "$1\\r", "", "A.0 | ▦.1 | ▦.2 | ▦.3 | .3 | Blink.4", 3),
        (two, r"\r(\x{E009})", "$1\\rX", "", "A.0 | ▦.1 | X.1 | ▦.2 | X.2 | Blink.3", 2),
        (three, r"\r(\x{E009})", "$1\\r\\r", "", "A.0 | ▦.1 | .1 | ▦.2 | .2 | ▦.3 | .3 | .3 | Blink.4", 3),
        // Where the next match's text begins with the return a table needs, both matches still get
        // the paragraphs they get one at a time, without the empty one between the two returns.
        (two, r"(\x{E009})\r", "\\r$1", "", "A.0 | .1 | ▦.1 | ▦.2 | Blink.3 // A.0 | .1 | ▦.1 | .2 | ▦.2 | Blink.3", 2),
        (two, r"(.+)\r", "\\r\\r$1", "", ".0 | .0 | A.0 | .1 | ▦.1 | .2 | ▦.2 | Blink.3 // .0 | .0 | A.0 | .1 | .1 | ▦.1 | .2 | .2 | ▦.2 | Blink.3", 3),
        (one, r"(.+)\r", "\\r$1", "", ".0 | A.0 | ▦.1 | Blink.2 // .0 | A.0 | .1 | ▦.1 | Blink.2", 2),
        (before, r"(.+)\r", "\\r$1", "", ".0 | A.1* | Cap.1* | ▦.2 | Blink.3 // .0 | A.1* | Cap.1* | .2* | ▦.2 | Blink.3", 3),
        // A copied table brings its style; one that stays keeps its own after the copy.
        (two, r"\r\x{E009}", "~c\\r", "0", "A.0 | ▦.? | ▦.? | .? | Blink.3", 2),
        (three, r"\r\x{E009}", "~c\\r", "0", "A.0 | ▦.? | ▦.? | ▦.? | .? | Blink.4", 3),
        (two, r"\r(\x{E009})", "$1~c", "3", "A.0 | ▦.1 | ▦.? | ▦.2 | ▦.? | .? | Blink.3", 2),
        (three, r"\r(\x{E009})", "$1~c", "3", "A.0 | ▦.1 | ▦.? | ▦.2 | ▦.? | ▦.3 | ▦.? | .? | Blink.4", 3),
        // A copied table's caption stays its caption where another table's caption was.
        (after, "Cap", "~c", "c", "A.0 | ▦.1 | ▦.? | c.?* | Blink.3", 1),
        (after, r"Cap\r", "~c\\r", "c", "A.0 | ▦.1 | ▦.? | c.?* | Blink.3", 1),
        (after, "p", "X~c", "c", "A.0 | ▦.1 | CaX.2* | ▦.? | c.?* | Blink.3", 1),
    ];
    let (mut ran, mut failed) = (0, Vec::new());
    for &(paras, find, change, copy, want, count) in rows {
        // A match without text can't be selected, so Change can't take it by itself.
        let empty = find.ends_with("(?=B)") || find.ends_with("(?=Cap)");
        for stepped in [false, true] {
            if stepped && empty {
                continue;
            }
            ran += 1;
            let mut s = Session::new();
            run(&mut s, "file.new", &json!({}));
            let sid = styled(&mut s, paras);
            match copy {
                "0" => copy_a_table(&mut s, 0),
                "3" => copy_a_table(&mut s, 3),
                "c" => copy_a_table_and_its_caption(&mut s),
                "pq" => copy_two_paragraphs(&mut s),
                _ => {}
            }
            select(&mut s, sid, 0, 0);
            let before = s.doc().unwrap().doc.clone();
            let p = json!({"find": find, "grep": true, "change": change, "story": sid.0});
            let got = if stepped { one_at_a_time(&mut s, sid, &p) } else { counts(&run(&mut s, "find.change", &p)) };
            // "Change All // one at a time" where one at a time adds more returns for a table.
            let (all, single) = want.split_once(" // ").unwrap_or((want, want));
            let want = if stepped { single } else { all };
            let (paras_now, on) = (written(&s, sid, want).join(" | "), links(&s, sid).0.concat());
            let sound = sound(&mut s, sid);
            // A match over all of the link and the text before it drops it.
            let link = if want.contains("link") && paras != after_end && !find.contains("Blink") { "link" } else { "" };
            if paras_now != want || got.0 != count || on != link || sound.is_err() {
                failed.push(format!("{paras}: {find} → {change} {copy} stepped {stepped}: {paras_now}, not {want}; {got:?} link {on:?} {sound:?}"));
            }
            if !stepped {
                run(&mut s, "edit.undo", &json!({}));
                if s.doc().unwrap().doc.story(sid) != before.story(sid) {
                    failed.push(format!("{paras}: {find} → {change} {copy}: undo leaves something"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} failed of {ran}:\n{}", failed.len(), failed.join("\n"));
}

/// With `^`, one at a time doesn't change "Cap": the Change before it joins it to "A", so it doesn't
/// start a paragraph any more. A match whose return a table needs comes out as it was, and is
/// reported as kept.
#[test]
fn a_paragraph_start_an_earlier_change_takes_away_is_no_match() {
    let rows = [
        ("$1", "ACap.0* | ▦.2 | Blink.3", (1, 0, 2), "ACap.0* | ▦.2 | Blink.3", (1, 0, 1)),
        ("\\r$1", ".0 | A.1* | Cap.1* | ▦.2 | Blink.3", (3, 0, 0), ".0 | ACap.1* | .2* | ▦.2 | Blink.3", (2, 0, 0)),
    ];
    for (change, all, all_counts, single, single_counts) in rows {
        for (stepped, want) in [(false, (all, all_counts)), (true, (single, single_counts))] {
            let mut s = Session::new();
            run(&mut s, "file.new", &json!({}));
            let sid = styled(&mut s, "A | Cap* | ▦ | Blink");
            let p = json!({"find": r"^(.+)\r", "grep": true, "change": change, "story": sid.0});
            let got = if stepped { one_at_a_time(&mut s, sid, &p) } else { counts(&run(&mut s, "find.change", &p)) };
            assert_eq!((written(&s, sid, "").join(" | ").as_str(), got), want, "{change} stepped {stepped}");
        }
    }
}

/// Two tables whose paragraphs hold text too, joined by a Change: the second one gets a paragraph of
/// its own, in its own style, and what follows stays where it is.
#[test]
fn joining_the_paragraphs_of_two_tables_with_text_beside_them_parts_the_tables() {
    let rows = [
        (r"\r", "", "A.0 | ▦xy.1 | ▦.2 | Blink.3", (1, 0, 2)),
        (r"x\ry", "", "A.0 | ▦.1 | ▦.2 | Blink.3", (1, 0, 0)),
        (r"\r(?=y)", " ", "A.0 | ▦x y.1 | ▦.2 | Blink.3", (1, 0, 0)),
        (r"x|\r", "", "A.0 | ▦.1 | y▦.2 | Blink.3", (1, 0, 3)),
    ];
    for (find, change, want, counted) in rows {
        let mut s = Session::new();
        run(&mut s, "file.new", &json!({}));
        let sid = styled(&mut s, "A | ▦ | ▦ | Blink");
        let second = story(&s, sid).para_ranges()[2].start;
        run(&mut s, "story.replaceRange", &json!({"story": sid.0, "start": second, "end": second, "text": "y"}));
        run(&mut s, "story.replaceRange", &json!({"story": sid.0, "start": second - 1, "end": second - 1, "text": "x"}));
        let got = counts(&run(&mut s, "find.change", &json!({"find": find, "grep": true, "change": change, "story": sid.0})));
        assert_eq!((written(&s, sid, "").join(" | ").as_str(), got), (want, counted), "{find}");
        assert_eq!((links(&s, sid).0.concat().as_str(), sound(&mut s, sid)), ("link", Ok(())), "{find}");
    }
}

/// A copy with a return that takes the place of a caption's end leaves the text after it out of the
/// caption, so deleting the table leaves that text.
#[test]
fn deleting_a_table_leaves_the_text_after_a_copy_in_its_caption() {
    let mut s = Session::new();
    run(&mut s, "file.new", &json!({}));
    let sid = styled(&mut s, "A | ▦ | Cap* | Blink");
    copy_two_paragraphs(&mut s);
    run(&mut s, "find.change", &json!({"find": r"p\r", "grep": true, "change": "~c", "story": sid.0}));
    let table = *story(&s, sid).tables.keys().next().unwrap();
    run(&mut s, "table.delete", &json!({"story": sid.0, "table": table}));
    assert_eq!(shown(&story(&s, sid).text), "A\nqBlink");
}

/// Change All makes the paragraphs one Change after another makes, those of new text included, where
/// matches touch, whatever returns and footnotes the replacement keeps, adds or drops. The exception
/// is a return that a table needs only for text a later match deletes: Change All doesn't keep it.
#[test]
fn change_all_makes_the_paragraphs_single_changes_make() {
    let fixtures = [
        "Head | Body | Note | End",
        "Head† | Body† | Note† | End",
        "A | ▦ | Cap* | Blink | End",
        "A† | ▦ | Cap†* | Blink† | End",
        "A | Cap* | ▦ | Blink | End",
        "A† | Cap†* | ▦ | Blink† | End",
        "A | ▦ | Cap* | ▦ | Blink | End",
        "A† | ▦ | Cap†* | ▦ | Blink† | End",
    ];
    let finds = [r"(\w+~F?)\r", r"(\w+~F?\r\w+~F?)\r", r"(\w+)(~F?)\r", r"\r|(\w+~F?)", r"(\w+~F?\r)", r"\r(\x{E009})|\r"];
    let changes = ["", "X", "$1", "$1\\r", "\\r$1", "X$1", "\\r$1\\r", "$1\\r\\r", "\\r\\r$1", "X\\r$1\\rY\\r"];
    let (mut ran, mut failed) = (0, Vec::new());
    for paras in fixtures {
        for find in finds {
            for change in changes {
                ran += 1;
                let results = [false, true].map(|stepped| {
                    let mut s = Session::new();
                    run(&mut s, "file.new", &json!({}));
                    let sid = styled(&mut s, paras);
                    let p = json!({"find": find, "grep": true, "change": change, "story": sid.0});
                    let got = if stepped { one_at_a_time(&mut s, sid, &p) } else { counts(&run(&mut s, "find.change", &p)) };
                    (written(&s, sid, "").join(" | "), got)
                });
                let all_goes = find == r"\r|(\w+~F?)" && change.is_empty() && paras.contains('▦');
                if (results[0] != results[1]) != all_goes {
                    failed.push(format!("{paras}: {find} → {change}: all {:?}, one at a time {:?}", results[0], results[1]));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} failed of {ran}:\n{}", failed.len(), failed.join("\n"));
}
