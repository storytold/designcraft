//! Tables of contents in exported PDFs: their entries are links, and their bookmarks an outline.
use std::sync::Arc;

use craft_pdf::cos::{Dict, Document as Pdf, ObjRef, Object};
use designcraft_doc::{Document, ItemId};
use designcraft_engine::Session;
use serde_json::{Value, json};

/// The headings of the test document (text, level), in page order.
const HEADINGS: [(&str, usize); 4] = [("Alpha", 1), ("Beta", 2), ("Gamma", 3), ("Delta", 1)];

/// A document with its table of contents on the first page and [`HEADINGS`] on the pages after it,
/// Alpha and Beta sharing one, and the frames of the headings.
fn with_toc(title: &str) -> (Session, Vec<ItemId>) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
    for level in 1..=3 {
        s.execute("style.paragraph.create", &json!({"name": format!("Head {level}")})).unwrap();
    }
    let mut frames = Vec::new();
    for ((text, level), (spread, y)) in HEADINGS.into_iter().zip([(1, 72), (1, 200), (2, 72), (3, 72)]) {
        let r = s.execute("frame.create", &json!({"spread": spread, "rect": [72, y, 300, y + 60], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": format!("Head {level}")})).unwrap();
        frames.push(ItemId(r["id"].as_u64().unwrap()));
    }
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let styles = ["Head 1", "Head 2", "Head 3"];
    s.execute("toc.generate", &json!({"page": 1, "title": title, "styles": styles, "createBookmarks": true})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    (s, frames)
}

fn doc(s: &Session) -> &Document {
    &s.doc().unwrap().doc
}

/// The pages the headings are on now.
fn heading_pages(s: &Session, frames: &[ItemId]) -> Vec<usize> {
    frames.iter().map(|id| doc(s).page_of_item(*id).unwrap()).collect()
}

/// An exported PDF, its pages in page-tree order, and the export's warnings.
struct Exported {
    file: Pdf,
    pages: Vec<ObjRef>,
    warnings: String,
}

fn export(s: &mut Session, mut params: Value) -> Exported {
    params["compress"] = json!(false);
    let r = s.execute("file.exportPdf", &params).unwrap();
    let bytes = designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap());
    let file = Pdf::open(Arc::new(bytes)).unwrap();
    let mut pages = Vec::new();
    let mut nodes = vec![catalog(&file).reference(b"Pages").unwrap()];
    while let Some(node) = nodes.pop() {
        match file.dict(&Object::Ref(node)).unwrap().get(b"Kids") {
            Some(kids) => nodes.extend(file.resolve(kids).as_array().unwrap().iter().rev().map(|k| k.as_ref().unwrap())),
            None => pages.push(node),
        }
    }
    Exported { file, pages, warnings: r["warnings"].to_string() }
}

fn catalog(file: &Pdf) -> Dict {
    file.dict(&Object::Ref(file.root().unwrap())).unwrap()
}

impl Exported {
    /// The page a link or an outline item goes to.
    fn target(&self, d: &Dict) -> Option<usize> {
        let action = d.get(b"A").and_then(|a| self.file.dict(a));
        let dest = d.get(b"Dest").or_else(|| action.as_ref()?.get(b"D"))?;
        let page = self.file.resolve(dest).as_array()?.first()?.as_ref()?;
        self.pages.iter().position(|p| *p == page)
    }

    /// Where the links on `page` that go to a page go, from the top of the page down.
    fn links(&self, page: usize) -> Vec<usize> {
        self.placed_links(page).into_iter().map(|(_, page)| page).collect()
    }

    /// The links on `page` that go to a page, from the top of the page down: the rectangle of each
    /// (left, bottom, right, top; up from the bottom of the page) and where it goes.
    fn placed_links(&self, page: usize) -> Vec<([f64; 4], usize)> {
        let page = self.file.dict(&Object::Ref(self.pages[page])).unwrap();
        let annotations = page.get(b"Annots").and_then(|a| self.file.resolve(a).as_array().cloned()).unwrap_or_default();
        let mut links: Vec<([f64; 4], usize)> = annotations
            .iter()
            .filter_map(|a| {
                let a = self.file.dict(a)?;
                let rect: Vec<f64> = self.file.resolve(a.get(b"Rect")?).as_array()?.iter().filter_map(Object::as_f64).collect();
                Some((rect.try_into().ok()?, self.target(&a)?))
            })
            .collect();
        links.sort_by(|(a, _), (b, _)| b[3].total_cmp(&a[3]));
        links
    }

    /// The outline as (depth from 1, page), in reading order.
    fn outline(&self) -> Vec<(usize, usize)> {
        let root = catalog(&self.file).get(b"Outlines").and_then(|o| self.file.dict(o)).unwrap();
        let mut open: Vec<(usize, ObjRef)> = root.reference(b"First").map(|r| (1, r)).into_iter().collect();
        let mut out = Vec::new();
        while let Some((depth, at)) = open.pop() {
            let item = self.file.dict(&Object::Ref(at)).unwrap();
            out.push((depth, self.target(&item).unwrap()));
            open.extend(item.reference(b"Next").map(|r| (depth, r)));
            open.extend(item.reference(b"First").map(|r| (depth + 1, r)));
        }
        out
    }
}

/// Each entry of a table of contents is a link to the page its heading is on, with and without a
/// title above the entries, and in a tagged PDF too.
#[test]
fn every_toc_entry_links_to_the_page_of_its_heading() {
    for (title, tagged) in [("Contents", false), ("Contents", true), ("", false)] {
        let (mut s, frames) = with_toc(title);
        let pdf = export(&mut s, json!({"tagged": tagged}));
        assert_eq!(pdf.links(0), heading_pages(&s, &frames), "title {title:?}, tagged {tagged}");
    }
}

/// An entry whose heading is on a page that isn't exported has no link, and the others go to
/// their pages' places in the file.
#[test]
fn toc_entries_to_pages_left_out_of_the_export_have_no_link() {
    let (mut s, frames) = with_toc("Contents");
    let exported = [0, 2, 3];
    let pdf = export(&mut s, json!({"pages": [1, 3, 4]}));
    let want: Vec<usize> = heading_pages(&s, &frames).iter().filter_map(|p| exported.iter().position(|e| e == p)).collect();
    assert!(!want.is_empty() && want.len() < HEADINGS.len());
    assert_eq!(pdf.links(0), want);
}

/// The links say what the printed page numbers say: where the headings were at the last update.
/// Updating the table moves them, and undoing the update moves them back.
#[test]
fn toc_links_follow_moved_headings_when_the_table_is_updated() {
    let (mut s, frames) = with_toc("Contents");
    let before = heading_pages(&s, &frames);
    s.execute("layout.pages.insert", &json!({"count": 1, "after": 1})).unwrap();
    let after = heading_pages(&s, &frames);
    assert_ne!(after, before);
    assert_eq!(export(&mut s, json!({})).links(0), before, "as of the last update");
    s.execute("toc.update", &json!({})).unwrap();
    assert_eq!(export(&mut s, json!({})).links(0), after);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(export(&mut s, json!({})).links(0), before);
}

/// A table whose lines no longer pair with its entries gets no links rather than wrong ones, and
/// the export says so until the table is updated.
#[test]
fn a_toc_edited_by_hand_exports_without_links_and_with_a_warning() {
    let (mut s, frames) = with_toc("Contents");
    let warning = "table of contents";
    assert!(!export(&mut s, json!({})).warnings.contains(warning));
    let story = doc(&s).tocs[0].story;
    let at = doc(&s).story(story).unwrap().text.find("Beta").unwrap();
    s.execute("text.select", &json!({"story": story.0, "anchor": at, "focus": at})).unwrap();
    s.execute("text.insert", &json!({"text": "Added by hand\n"})).unwrap();
    let pdf = export(&mut s, json!({}));
    assert!(pdf.links(0).is_empty());
    assert!(pdf.warnings.contains(warning), "{}", pdf.warnings);
    let elsewhere = export(&mut s, json!({"pages": [2]}));
    assert!(!elsewhere.warnings.contains(warning), "the table is not on that page: {}", elsewhere.warnings);

    s.execute("toc.update", &json!({})).unwrap();
    let pdf = export(&mut s, json!({}));
    assert_eq!(pdf.links(0), heading_pages(&s, &frames));
    assert!(!pdf.warnings.contains(warning), "{}", pdf.warnings);
}

/// The paragraphs of the first table of contents.
fn toc_lines(s: &Session) -> Vec<String> {
    doc(s).story(doc(s).tocs[0].story).unwrap().text.split('\n').map(str::to_string).collect()
}

/// Type `text` over the table of contents from the line starting with `from` up to the line
/// starting with `to`.
fn type_over(s: &mut Session, from: &str, to: &str, text: &str) {
    let story = doc(s).story(doc(s).tocs[0].story).unwrap();
    let line = |start: &str| story.text.find(&format!("\n{start}")).unwrap() + 1;
    let select = json!({"story": story.id.0, "anchor": line(from), "focus": line(to)});
    s.execute("text.select", &select).unwrap();
    s.execute("text.insert", &json!({"text": text})).unwrap();
}

/// The export links none of the table's lines and says why; updating the table links them again.
fn assert_unlinked_until_updated(s: &mut Session, frames: &[ItemId]) {
    let warning = "table of contents was edited";
    let pdf = export(s, json!({}));
    assert_eq!(pdf.links(0), Vec::<usize>::new(), "the lines no longer pair with the entries");
    assert!(pdf.warnings.contains(warning), "{}", pdf.warnings);
    s.execute("toc.update", &json!({})).unwrap();
    let pdf = export(s, json!({}));
    assert_eq!(pdf.links(0), heading_pages(s, frames));
    assert!(!pdf.warnings.contains(warning), "{}", pdf.warnings);
}

/// Two lines that changed places would link to each other's pages, though there are as many lines
/// as entries.
#[test]
fn a_toc_with_two_lines_swapped_by_hand_exports_without_links_and_with_a_warning() {
    let (mut s, frames) = with_toc("Contents");
    let before = toc_lines(&s);
    let (beta, gamma) = (&before[2], &before[3]);
    let pages = heading_pages(&s, &frames);
    assert_ne!(pages[1], pages[2], "the two lines point at different pages");
    type_over(&mut s, "Beta", "Delta", &format!("{gamma}\n{beta}\n"));
    let after = toc_lines(&s);
    assert_eq!((&after[2], &after[3], after.len()), (gamma, beta, before.len()));
    assert_unlinked_until_updated(&mut s, &frames);
}

/// One line deleted and another added below it: the lines between them moved up to the places of
/// other entries, and there are still as many lines as entries.
#[test]
fn a_toc_with_a_line_deleted_and_one_added_exports_without_links_and_with_a_warning() {
    let (mut s, frames) = with_toc("Contents");
    let before = toc_lines(&s);
    type_over(&mut s, "Beta", "Gamma", "");
    let story = doc(&s).story(doc(&s).tocs[0].story).unwrap();
    let (id, end) = (story.id.0, story.len());
    s.execute("text.select", &json!({"story": id, "anchor": end, "focus": end})).unwrap();
    s.execute("text.insert", &json!({"text": "\nAdded by hand"})).unwrap();
    let after = toc_lines(&s);
    assert_eq!((&after[2], after[4].as_str(), after.len()), (&before[3], "Added by hand", before.len()));
    assert_unlinked_until_updated(&mut s, &frames);
}

/// A table from a file with no fingerprint of its text can't be seen to be edited, but is linked
/// as long as it has a line for each entry.
#[test]
fn a_toc_saved_without_a_fingerprint_keeps_its_links() {
    let (mut s, frames) = with_toc("Contents");
    Arc::make_mut(&mut s.doc_mut().unwrap().doc).tocs[0].entry_text = None;
    let pdf = export(&mut s, json!({}));
    assert_eq!(pdf.links(0), heading_pages(&s, &frames));
    assert!(!pdf.warnings.contains("table of contents"), "{}", pdf.warnings);
}

/// Formatting an entry does not edit its text, so the table keeps its links.
#[test]
fn formatting_a_toc_entry_keeps_the_links() {
    let (mut s, frames) = with_toc("Contents");
    let before = doc(&s).story(doc(&s).tocs[0].story).unwrap().clone();
    let at = before.text.find("Beta").unwrap();
    s.execute("text.select", &json!({"story": before.id.0, "anchor": at, "focus": at + 2})).unwrap();
    s.execute("type.char", &json!({"size": 9})).unwrap();
    s.execute("type.para", &json!({"spaceBefore": 6})).unwrap();
    let after = doc(&s).story(before.id).unwrap();
    assert_eq!(after.text, before.text);
    assert!(after.chars != before.chars && after.paras != before.paras, "both were formatted");
    let pdf = export(&mut s, json!({}));
    assert_eq!(pdf.links(0), heading_pages(&s, &frames));
    assert!(!pdf.warnings.contains("table of contents"), "{}", pdf.warnings);
}

/// An effect the export draws as an image of the whole frame takes no links away: the entries
/// link to the same pages, where the frame is and not over the glow around it.
#[test]
fn a_toc_in_a_frame_exported_as_an_image_keeps_its_links() {
    for tagged in [false, true] {
        let (mut s, frames) = with_toc("Contents");
        let want = heading_pages(&s, &frames);
        assert_eq!(export(&mut s, json!({"tagged": tagged})).links(0), want, "without the effect, tagged {tagged}");

        let toc = doc(&s).story(doc(&s).tocs[0].story).unwrap().frames[0];
        s.execute("object.outerGlow", &json!({"ids": [toc.0], "on": true, "size": 12})).unwrap();
        let pdf = export(&mut s, json!({"tagged": tagged}));
        assert!(pdf.warnings.contains("exported as images"), "the frame is an image: {}", pdf.warnings);
        assert_eq!(pdf.links(0), want, "with the effect, tagged {tagged}");

        let (page, frame) = (doc(&s).spreads[0].pages[0].bounds(), doc(&s).item(toc).unwrap().bounds());
        // PDF numbers are rounded.
        let slack = 0.01;
        for ([left, bottom, right, top], _) in pdf.placed_links(0) {
            assert!(left >= frame.x0 - page.x0 - slack && right <= frame.x1 - page.x0 + slack, "{left} to {right} across {frame:?}");
            assert!(top <= page.y1 - frame.y0 + slack && bottom >= page.y1 - frame.y1 - slack, "{bottom} to {top} up {frame:?}");
        }
    }
}

/// The bookmarks of every level reach the file's outline, nested as the entries are, and each goes
/// where the link of its entry goes.
#[test]
fn toc_bookmarks_of_every_level_are_in_the_outline_beside_the_links() {
    let (mut s, frames) = with_toc("Contents");
    let pdf = export(&mut s, json!({}));
    let outline = pdf.outline();
    assert_eq!(outline.iter().map(|(depth, _)| *depth).collect::<Vec<_>>(), HEADINGS.map(|(_, level)| level));
    let pages: Vec<usize> = outline.into_iter().map(|(_, page)| page).collect();
    assert_eq!(pages, heading_pages(&s, &frames));
    assert_eq!(pages, pdf.links(0));
}
