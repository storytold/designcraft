//! Which pages `file.print` prints, and what of the document is on them.

use std::sync::Arc;

use designcraft_doc::{Columns, Document, Fill, Item, ItemId, Margins, Shape, Spread, SpreadRef};
use designcraft_geom::{Rect, shapes};
use serde_json::{Value, json};

use super::paper::SheetKeys;
use super::run::print_with;
use super::selection::{params, printed_document, visible_jobs};
use super::separation::Film;
use super::{PageOrder, groups};
use crate::Session;
use crate::cmd::export;
use crate::tests::pdf_text;

/// The PDFs a job with `p` sends, their titles, and the command's result.
fn printed(s: &mut Session, p: &Value) -> (Vec<Vec<u8>>, Vec<String>, Value) {
    let (mut sent, mut titles) = (Vec::new(), Vec::new());
    let result = print_with(s, p, |pdf, job| {
        sent.push(pdf.to_vec());
        titles.push(job.title.clone());
        Ok(String::new())
    })
    .unwrap_or_else(|e| panic!("{p}: {e}"));
    (sent, titles, result)
}

fn refusal(s: &mut Session, p: &Value) -> String {
    print_with(s, p, |_, _| panic!("{p} must not spool")).unwrap_err().to_string()
}

/// How much red the first page of `pdf` shows on white paper, as a square of `side` pixels a side, top row first. The
/// renderer leaves bare paper transparent.
fn red_on_paper(pdf: &[u8], side: u32) -> Vec<u8> {
    let page = designcraft_render::render_pdf_page_checked(pdf, 0, side).unwrap();
    assert_eq!((u32::from(page.width()), u32::from(page.height())), (side, side));
    page.data().iter().map(|p| p.r.saturating_add(255 - p.a)).collect()
}

fn text_frame(s: &mut Session, spread: Value, text: &str) -> Value {
    s.execute("frame.create", &json!({"spread": spread, "rect": [40, 40, 300, 100], "content": "text", "text": text})).unwrap()["id"].clone()
}

/// A repeatable source of choices.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % sides
    }

    fn one_in(&mut self, sides: usize) -> bool {
        self.roll(sides) == 0
    }
}

/// What the model knows of a page.
struct ModelPage {
    spread: usize,
    hidden: bool,
    inked: bool,
    size: (i64, i64),
}

/// The choices of a print job, as the model reads them.
#[derive(Debug)]
struct Case {
    /// The pages of each layout job, or the one range; `None`: every page.
    asked: Vec<Option<Vec<usize>>>,
    spreads: bool,
    keep_blank: bool,
    /// 0: all, 1: odd, 2: even.
    sequence: usize,
    reverse: bool,
    by_size: bool,
    per_job: Option<usize>,
}

#[derive(Debug, PartialEq)]
struct Outcome {
    /// Each job's pages; with spreads its spreads.
    jobs: Vec<Vec<usize>>,
    hidden: usize,
    blank: Vec<usize>,
}

/// The jobs of `case` by going through the pages one at a time; `None` when nothing is left to print.
fn model(pages: &[ModelPage], case: &Case) -> Option<Outcome> {
    let on_spread = |spread: usize| pages.iter().filter(move |page| page.spread == spread);
    let sheet_size = |at: usize| {
        let page = &pages[at];
        let mut sizes: Vec<(i64, i64)> = on_spread(page.spread).map(|p| p.size).collect();
        let (width, height) = (sizes.iter().map(|s| s.0).sum(), sizes.iter().map(|s| s.1).max().unwrap());
        sizes.dedup();
        if !case.spreads || sizes.len() == 1 { page.size } else { (width, height) }
    };
    let mut out = Outcome { jobs: Vec::new(), hidden: 0, blank: Vec::new() };
    for asked in &case.asked {
        let mut left = Vec::new();
        for at in asked.clone().unwrap_or_else(|| (0..pages.len()).collect()) {
            let page = &pages[at];
            let inked = if case.spreads { on_spread(page.spread).any(|p| p.inked) } else { page.inked };
            if page.hidden {
                out.hidden += 1;
            } else if !case.keep_blank && !inked {
                out.blank.push(at);
            } else {
                left.push(at);
            }
        }
        // The number a reader would count to, going through the pages that show.
        let number = |at: usize| pages[..=at].iter().filter(|p| !p.hidden).count();
        left.retain(|&at| case.sequence == 0 || number(at) % 2 == case.sequence % 2);
        if case.reverse {
            left.reverse();
        }
        let mut by_size: Vec<((i64, i64), Vec<usize>)> = Vec::new();
        for at in left {
            let size = if case.by_size { sheet_size(at) } else { (0, 0) };
            match by_size.iter_mut().find(|(have, _)| *have == size) {
                Some((_, pages)) => pages.push(at),
                None => by_size.push((size, vec![at])),
            }
        }
        for (_, job) in by_size {
            let sheets: Vec<(usize, usize)> = if case.spreads {
                let mut order: Vec<usize> = Vec::new();
                for at in &job {
                    if !order.contains(&pages[*at].spread) {
                        order.push(pages[*at].spread);
                    }
                }
                order.into_iter().map(|spread| (spread, job.iter().filter(|at| pages[**at].spread == spread).count())).collect()
            } else {
                job.iter().map(|&at| (at, 1)).collect()
            };
            let mut room = 0;
            for (n, (sheet, weight)) in sheets.into_iter().enumerate() {
                if n == 0 || case.per_job.is_some() && weight > room {
                    out.jobs.push(Vec::new());
                    room = case.per_job.unwrap_or(0);
                }
                room = room.saturating_sub(weight);
                out.jobs.last_mut().unwrap().push(sheet);
            }
        }
    }
    (!out.jobs.is_empty()).then_some(out)
}

/// Makes some pages of the spread `sr` taller and puts something that prints on some.
fn vary(d: &mut Document, sr: SpreadRef, dice: &mut Dice) {
    let layer = d.default_layer();
    let spread = Arc::make_mut(match sr {
        SpreadRef::Doc(at) => &mut d.spreads[at],
        SpreadRef::Parent(at) => &mut d.parents[at],
    });
    for page in &mut spread.pages {
        page.height += [0.0, 0.0, 50.0][dice.roll(3)];
    }
    let ink: Vec<f64> = spread.pages.iter().map(|page| page.x).filter(|_| !dice.one_in(3)).collect();
    for x in ink {
        let path = shapes::rectangle(Rect::new(x + 10.0, 10.0, x + 40.0, 40.0));
        let mut item = Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, path);
        item.fill = Fill::swatch("[Black]");
        d.insert_item(sr, item, None).unwrap();
    }
}

/// A document of up to 12 pages (and an alternate layout now and then) with hidden spreads, blank pages and three sizes, and
/// up to three parents no page uses, some based on another.
fn random_document(dice: &mut Dice) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 300, "pages": 1 + dice.roll(8), "facingPages": dice.one_in(2)})).unwrap();
    if dice.one_in(3) {
        s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 300, "height": 200})).unwrap();
    }
    s.edit(|d, _| {
        for si in 0..d.spreads.len() {
            Arc::make_mut(&mut d.spreads[si]).hidden = dice.one_in(5);
            vary(d, SpreadRef::Doc(si), dice);
        }
        let mut base = None;
        for n in 0..dice.roll(4) {
            let count = d.parents[0].pages.len();
            let id = d.add_parent_with_pages(&format!("P{n}"), "Extra", count, (200.0, 300.0), Columns::default(), Margins::uniform(20.0));
            let at = d.parent_index(id).unwrap();
            Arc::make_mut(&mut d.parents[at]).parent.as_mut().unwrap().based_on = base.filter(|_| dice.one_in(2));
            vary(d, SpreadRef::Parent(at), dice);
            base = Some(id);
        }
        Ok(Value::Null)
    })
    .unwrap();
    s
}

/// The pages of `spreads`: the document's own, whose parents show nothing, or some of its parents, which also show what
/// they are based on.
fn model_pages(d: &Document, spreads: &[Arc<Spread>]) -> Vec<ModelPage> {
    let inks = |spread: &Spread, at: usize| {
        let page = &spread.pages[at];
        spread.items.iter().any(|it| it.bounds().x0 >= page.x && it.bounds().x1 <= page.x + page.width)
    };
    let mut out = Vec::new();
    for (si, spread) in spreads.iter().enumerate() {
        for (at, page) in spread.pages.iter().enumerate() {
            let (mut inked, mut shown) = (inks(spread, at), spread);
            while let Some(base) = shown.parent.as_ref().and_then(|info| info.based_on) {
                shown = d.parents.iter().find(|parent| parent.id == base).unwrap();
                inked |= inks(shown, at);
            }
            out.push(ModelPage { spread: si, hidden: spread.hidden, inked, size: (page.width.round() as i64, page.height.round() as i64) });
        }
    }
    out
}

/// A range as a user types it, and the pages it names.
fn random_range(dice: &mut Dice, count: usize) -> (String, Vec<usize>) {
    let (mut parts, mut pages) = (Vec::new(), Vec::new());
    for _ in 0..=dice.roll(3) {
        let first = dice.roll(count);
        let last = first + dice.roll(count - first);
        parts.push(match dice.roll(3) {
            0 if first == last => format!("+{}", first + 1),
            1 if last + 1 == count => format!("{}-", first + 1),
            _ => format!("{}-{}", first + 1, last + 1),
        });
        for page in first..=last {
            if !pages.contains(&page) {
                pages.push(page);
            }
        }
    }
    (parts.join(", "), pages)
}

/// Every combination of range, layouts, parent pages, hidden and blank pages, spreads, odd and even, order, page sizes and
/// page groups gives the jobs a page-by-page reading of the rules gives.
#[test]
fn jobs_hold_the_pages_a_model_picks() {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let (mut jobs, mut refused, mut skipped, mut parents) = (0, 0, 0, 0);
    for _ in 0..60 {
        let s = random_document(&mut dice);
        let d = &s.doc().unwrap().doc;
        for _ in 0..60 {
            let spreads = dice.one_in(3);
            let mut case = Case {
                asked: vec![None],
                spreads,
                keep_blank: dice.one_in(3),
                sequence: if spreads { 0 } else { dice.roll(3) },
                reverse: dice.one_in(2),
                by_size: dice.one_in(2),
                per_job: dice.one_in(3).then(|| 1 + dice.roll(4)),
            };
            let sequence = ["all", "odd", "even"][case.sequence];
            let mut p = json!({
                "spreads": spreads, "printBlankPages": case.keep_blank, "sequence": sequence,
                "reverseOrder": case.reverse, "separateSizes": case.by_size,
            });
            if let Some(n) = case.per_job {
                p["pagesPerJob"] = json!(n);
            }
            let mut spreads_printed = d.spreads.clone();
            match dice.roll(4) {
                0 => {
                    let (text, asked) = random_range(&mut dice, d.page_count());
                    p["pages"] = json!(text);
                    case.asked = vec![Some(asked)];
                }
                1 => {
                    let layouts: Vec<Vec<usize>> = d.layouts().iter().map(|l| (l.start..l.end).collect()).collect();
                    p["layouts"] = json!([]);
                    let separate = dice.one_in(2);
                    p["separateJobs"] = json!(separate);
                    case.asked = if separate { layouts.into_iter().map(Some).collect() } else { vec![Some(layouts.concat())] };
                }
                2 => {
                    let label = |spread: &Spread| spread.parent.as_ref().unwrap().label();
                    let mut names: Vec<String> = d.parents.iter().map(|spread| label(spread)).filter(|_| dice.one_in(2)).collect();
                    // In the document's order, whatever order the names come in.
                    names.reverse();
                    p["parentPages"] = if names.is_empty() { json!(true) } else { json!(names) };
                    spreads_printed = d.parents.iter().filter(|spread| names.is_empty() || names.contains(&label(spread))).cloned().collect();
                    parents += 1;
                }
                _ => {}
            }
            let pages = model_pages(d, &spreads_printed);
            let p = params(&s, &p).unwrap();
            let d = &printed_document(d, &p).unwrap();
            // Parent pages stand after the document's own.
            let first = d.page_count() - pages.len();
            let opts = export::options(&p, d.page_count()).unwrap();
            let order = PageOrder::parse("file.print", &p, spreads).unwrap();
            let keys = SheetKeys::parse("file.print", &p).unwrap();
            let sharing = groups::Sharing { keys: &keys, sheets: None, opts: &opts, film: Film::default() };
            let got = visible_jobs(d, &s.cache, &p, &opts, &order).ok().map(|made| {
                let parts = made.list.into_iter().flat_map(|(title, pages)| sharing.split(d, title, pages, case.per_job));
                let jobs = parts
                    .map(|(_, printed)| {
                        let printed: Vec<usize> = match printed {
                            Some(printed) => printed.into_iter().map(|at| at - first).collect(),
                            None => (0..pages.len()).collect(),
                        };
                        if !spreads {
                            return printed;
                        }
                        let mut sheets: Vec<usize> = Vec::new();
                        for at in printed {
                            if !sheets.contains(&pages[at].spread) {
                                sheets.push(pages[at].spread);
                            }
                        }
                        sheets
                    })
                    .collect();
                Outcome { jobs, hidden: made.skipped_hidden, blank: made.skipped_blank.into_iter().map(|at| at - first).collect() }
            });
            let want = model(&pages, &case);
            assert_eq!(got, want, "{p}\n{case:?}");
            match want {
                Some(want) => {
                    jobs += want.jobs.len();
                    skipped += want.blank.len();
                }
                None => refused += 1,
            }
        }
    }
    let ran = format!("{jobs} jobs, {refused} refusals, {skipped} blank pages, {parents} of parent pages");
    assert!(jobs > 1000 && refused > 10 && skipped > 100 && parents > 100, "{ran}");
}

/// Printing blank pages is off: pages with nothing that prints leave, odd and even stay as the document has them, and a
/// page whose parent shows something isn't blank until it hides its parent items.
#[test]
fn blank_pages_leave_the_job_without_renumbering() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 6, "facingPages": false})).unwrap();
    for page in [0, 2] {
        text_frame(&mut s, json!(page), "Text");
    }
    text_frame(&mut s, json!(3), "");
    let note = text_frame(&mut s, json!(5), "Note");
    s.execute("object.attributes", &json!({"ids": [note], "nonprinting": true})).unwrap();
    let mut dry = |p: Value| {
        let mut p = p;
        p["dryRun"] = json!(true);
        let r = s.execute("file.print", &p).unwrap();
        (r["pages"].as_u64().unwrap(), r["skippedBlank"].clone())
    };
    assert_eq!(dry(json!({})), (6, json!([])));
    assert_eq!(dry(json!({"printBlankPages": false})), (2, json!([2, 4, 5, 6])));
    assert_eq!(dry(json!({"printBlankPages": false, "nonPrinting": true})), (3, json!([2, 4, 5])));
    assert_eq!(dry(json!({"printBlankPages": false, "sequence": "odd"})).0, 2, "pages 1 and 3 are still the odd ones");
    let why = refusal(&mut s, &json!({"pages": "4-6", "printBlankPages": false}));
    assert!(why.contains("every page in the range is blank"), "{why}");

    text_frame(&mut s, json!({"kind": "parent", "index": 0}), "Folio");
    let (_, _, r) = printed(&mut s, &json!({"printBlankPages": false}));
    assert_eq!(r["skippedBlank"], json!([]), "every page shows the folio");
    s.edit(|d, _| {
        Arc::make_mut(&mut d.spreads[1]).pages[0].show_parent_items = false;
        Ok(Value::Null)
    })
    .unwrap();
    assert_eq!(printed(&mut s, &json!({"printBlankPages": false})).2["skippedBlank"], json!([2]));
}

/// Parent pages print in place of the document's, with their own text, page numbers shown as the parent's prefix and the
/// document's last page number, and what the parent they are based on shows.
#[test]
fn parent_pages_print_as_they_show() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 5, "facingPages": false})).unwrap();
    let base = s.doc().unwrap().doc.parents[0].id;
    s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
    s.edit(|d, _| {
        Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(base);
        Ok(Value::Null)
    })
    .unwrap();
    let folio = designcraft_doc::story::PAGE_NUMBER;
    text_frame(&mut s, json!({"kind": "parent", "index": 0}), &format!("Alpha{folio}"));
    text_frame(&mut s, json!({"kind": "parent", "index": 1}), &format!("Beta{folio}"));
    text_frame(&mut s, json!(0), "Body");
    let mut texts = |p: &Value| -> Vec<String> { printed(&mut s, p).0.iter().flat_map(|pdf| pdf_text(pdf)).collect() };
    let all = texts(&json!({"parentPages": true}));
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all[0].contains("AlphaA") && !all[0].contains("Beta"), "{all:?}");
    assert!(all[1].contains("AlphaB") && all[1].contains("BetaB"), "B shows the parent it is based on: {all:?}");
    assert!(all.iter().all(|page| !page.contains("Body")));
    assert_eq!(texts(&json!({"parentPages": ["b-parent"]})), all[1..]);
    assert_eq!(texts(&json!({"parentPages": true, "sequence": "odd"})), all[..1], "counted among the parent pages");
    assert_eq!(texts(&json!({"parentPages": true, "reverseOrder": true})), [all[1].clone(), all[0].clone()]);

    let before = s.doc().unwrap().doc.clone();
    for (p, says) in [
        (json!({"parentPages": true, "pages": "1-2"}), "`pages` doesn't apply when printing parent pages"),
        (json!({"parentPages": true, "layouts": []}), "`layouts` doesn't apply"),
        (json!({"parentPages": ["Z-Parent"]}), "no parent page `Z-Parent`"),
        (json!({"parentPages": []}), "`parentPages` is empty"),
        (json!({"parentPages": vec!["A-Parent"; 100_000]}), "too many `parentPages`"),
        (json!({"parentPages": [1]}), "`parentPages` must be"),
    ] {
        let why = refusal(&mut s, &p);
        assert!(why.contains(says), "{why}");
    }
    assert_eq!(s.doc().unwrap().doc, before);
    s.edit(|d, _| {
        d.parents.clear();
        d.spreads.iter_mut().flat_map(|sp| &mut Arc::make_mut(sp).pages).for_each(|page| page.parent = None);
        Ok(Value::Null)
    })
    .unwrap();
    assert!(refusal(&mut s, &json!({"parentPages": true})).contains("no parent pages"));
}

/// The layer choice and Non-printing Objects decide what is drawn, in the print and in Export PDF alike, also inside a group
/// and in what the flattener draws as an image; an object hidden by itself never prints.
#[test]
fn layers_and_non_printing_objects_print_as_asked() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 400, "pages": 1})).unwrap();
    text_frame(&mut s, json!(0), "Shown");
    let hidden = text_frame(&mut s, json!(0), "Never");
    s.execute("object.hide", &json!({"ids": [hidden]})).unwrap();
    let marked = text_frame(&mut s, json!(0), "Marked");
    let member = text_frame(&mut s, json!(0), "Member");
    s.execute("object.attributes", &json!({"ids": [marked], "nonprinting": true})).unwrap();
    s.execute("object.group", &json!({"ids": [marked, member]})).unwrap();
    let mut layer = |name: &str, change: Value| {
        let id = s.execute("layer.new", &json!({"name": name})).unwrap()["id"].clone();
        s.execute("layer.activate", &json!({"id": id})).unwrap();
        text_frame(&mut s, json!(0), name);
        if name == "Draft" {
            let glass = s.execute("frame.create", &json!({"rect": [100, 200, 300, 350]})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"ids": [glass], "swatch": "[Black]"})).unwrap();
            s.execute("object.opacity", &json!({"ids": [glass], "opacity": 0.5})).unwrap();
        }
        let mut p = change;
        p["id"] = id;
        s.execute("layer.set", &p).unwrap();
    };
    layer("Notes", json!({"printable": false}));
    layer("Draft", json!({"visible": false}));
    for (p, shown) in [
        (json!({}), &["Shown", "Member"][..]),
        (json!({"layers": "visible"}), &["Shown", "Member", "Notes"]),
        (json!({"layers": "all"}), &["Shown", "Member", "Notes", "Draft"]),
        (json!({"nonPrinting": true}), &["Shown", "Member", "Marked"]),
    ] {
        let text = pdf_text(&printed(&mut s, &p).0[0]).concat();
        for word in ["Shown", "Never", "Member", "Marked", "Notes", "Draft"] {
            assert_eq!(text.contains(word), shown.contains(&word), "{word} with {p}: {text}");
        }
        let exported = s.execute("file.exportPdf", &p).unwrap();
        let exported = crate::cmd::base64_decode(exported["base64"].as_str().unwrap());
        assert_eq!(pdf_text(&exported).concat(), text, "Export PDF with {p}");
    }
    let mut glass = |p: Value| {
        let pdf = printed(&mut s, &p).0.remove(0);
        red_on_paper(&pdf, 400)[275 * 400 + 200]
    };
    assert!(glass(json!({"flatten": "low"})) > 250);
    let flattened = glass(json!({"flatten": "low", "layers": "all"}));
    assert!((60..200).contains(&flattened), "the flattener draws the hidden layer's object too: {flattened}");
}

/// Print Visible Guides puts the lines on the page and only there; a page with nothing else stays blank.
#[test]
fn guides_print_when_asked() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 400, "pages": 1})).unwrap();
    s.execute("guide.add", &json!({"orientation": "vertical", "position": 100})).unwrap();
    let mut dark = |p: Value| {
        let pdf = printed(&mut s, &p).0.remove(0);
        let row = 200 * 4 * 1600;
        red_on_paper(&pdf, 1600)[row..row + 1600].iter().enumerate().filter(|(_, red)| **red < 250).map(|(x, _)| x / 4).collect::<Vec<_>>()
    };
    assert!(dark(json!({})).is_empty());
    assert!(dark(json!({"guides": {"rulers": true}})).iter().any(|x| (99..=101).contains(x)));
    assert!(!dark(json!({"guides": {"baselineGrid": true}})).contains(&100), "the grid is the other kind");
    assert!(refusal(&mut s, &json!({"guides": true, "printBlankPages": false})).contains("blank"));
}

/// A wrong value is refused by name before anything is sent, in a job and in stored settings; the right ones are stored,
/// and the per-job ones are not.
#[test]
fn wrong_values_are_refused_and_the_options_are_stored() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    for (p, says) in [
        (json!({"layers": "some"}), "`layers` must be visiblePrintable, visible or all"),
        (json!({"nonPrinting": "yes"}), "`nonPrinting` must be a boolean"),
        (json!({"printBlankPages": 2}), "`printBlankPages` must be a boolean"),
        (json!({"guides": {"rulers": 3}}), "`guides.rulers` must be a boolean"),
        (json!({"guides": {"smart": true}}), "unknown `guides.smart`"),
    ] {
        assert!(refusal(&mut s, &p).contains(says), "{p}");
        let why = s.execute("document.outputSettings", &json!({"kind": "print", "settings": p})).unwrap_err().to_string();
        assert!(why.contains(says), "{why}");
    }
    assert!(refusal(&mut s, &json!({"separateSizes": 1})).contains("`separateSizes` must be a boolean"));
    for p in [json!({"pages": "1;2"}), json!({"pages": "1;2", "pageNumbering": "section"})] {
        assert!(refusal(&mut s, &p).contains("only file.printBooklet takes it"));
    }
    for p in [json!({"pages": ","}), json!({"pages": []}), json!({"pages": " , ,", "pageNumbering": "section"})] {
        assert!(refusal(&mut s, &p).contains("`pages` names no page"), "{p}");
        for command in ["file.printSummary", "file.pageSizes"] {
            let why = s.execute(command, &p).unwrap_err().to_string();
            assert!(why.contains("`pages` names no page"), "{command} {p}: {why}");
        }
    }
    let kept = json!({"layers": "all", "nonPrinting": true, "printBlankPages": false, "guides": {"rulers": true, "baselineGrid": false}});
    s.execute("document.outputSettings", &json!({"kind": "print", "settings": kept})).unwrap();
    assert_eq!(s.execute("document.outputSettings", &json!({"kind": "print"})).unwrap()["settings"], kept);
    for key in ["parentPages", "separateSizes"] {
        assert!(s.execute("document.outputSettings", &json!({"kind": "print", "settings": {key: true}})).is_err(), "{key}");
    }
}

/// The Summary counts what prints: spreads when they print whole, else pages.
#[test]
fn the_summary_counts_spreads_as_spreads() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
    for (p, says) in [
        (json!({}), "4"),
        (json!({"pages": "2-3"}), "2 (2-3)"),
        (json!({"spreads": true}), "3 spreads"),
        (json!({"spreads": true, "pages": "2-3"}), "1 spread (2-3)"),
    ] {
        let summary = s.execute("file.printSummary", &p).unwrap();
        let general = summary["groups"].as_array().unwrap().iter().find(|group| group["id"] == "general").unwrap();
        let pages = general["lines"].as_array().unwrap().iter().find(|line| line["key"] == "pages").unwrap();
        assert_eq!(pages["value"], says, "{p}");
    }
}

/// A job for each page size says its size in its title; without that, one job warns that its pages differ.
#[test]
fn page_sizes_print_together_or_as_a_job_each() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 612, "height": 792, "pages": 6, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        for (at, size) in [(2, (792.0, 1224.0)), (3, (792.0, 1224.0)), (5, (792.0, 612.0))] {
            let page = &mut Arc::make_mut(&mut d.spreads[at]).pages[0];
            (page.width, page.height) = size;
        }
        Ok(Value::Null)
    })
    .unwrap();
    let sizes = s.execute("file.pageSizes", &json!({})).unwrap()["sizes"].clone();
    let pages: Vec<&Value> = sizes.as_array().unwrap().iter().map(|size| &size["pages"]).collect();
    assert_eq!(pages, [&json!([1, 2, 5]), &json!([3, 4]), &json!([6])]);
    let differ = |r: &Value| r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("differ in size"));
    let (sent, _, r) = printed(&mut s, &json!({}));
    assert_eq!((sent.len(), &r["sizes"], differ(&r)), (1, &json!(3), true));
    let (sent, titles, r) = printed(&mut s, &json!({"separateSizes": true}));
    assert_eq!((sent.len(), &r["pages"], differ(&r)), (3, &json!(6), false));
    assert!(titles.iter().all(|title| title.contains(" x ")), "{titles:?}");
    assert_eq!(titles.iter().collect::<std::collections::HashSet<_>>().len(), 3);
}
