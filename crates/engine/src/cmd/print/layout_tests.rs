//! `file.printLayout` against the PDFs `file.print` sends.

use designcraft_geom::{Affine, Point, Rect};
use hayro_syntax::content::ops::TypedInstruction;
use hayro_syntax::object::Rect as PdfRect;
use serde_json::{Value, json};

use super::run::print_with;
use crate::Session;

/// A session with `pages` pages of `size`, each a little taller than the one before, so a sheet out of order shows.
fn session(size: (f64, f64), pages: usize, facing: bool) -> Session {
    bound(size, pages, facing, "leftToRight")
}

/// [`session`] with the document bound as `binding` says.
fn bound(size: (f64, f64), pages: usize, facing: bool, binding: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": size.0, "height": size.1, "pages": pages, "facingPages": facing, "binding": binding})).unwrap();
    s.edit(|d, _| {
        d.settings.bleed = [9.0, 6.0, 0.0, 12.0];
        d.settings.slug = [4.0, 40.0, 14.0, 3.0];
        let mut taller = 0.0;
        for spread in &mut d.spreads {
            for page in &mut std::sync::Arc::make_mut(spread).pages {
                page.height += taller;
                taller += 7.0;
            }
        }
        Ok(Value::Null)
    })
    .unwrap();
    s
}

/// The (media, bleed, trim) boxes of every page the job `p` sends, y down from the top left corner of the media box.
fn sent_boxes(s: &mut Session, p: &Value) -> Vec<[Rect; 3]> {
    let mut out = Vec::new();
    print_with(s, p, |pdf, _| {
        let parsed = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        for page in parsed.pages().iter() {
            let media = page.raw().get::<PdfRect>(b"MediaBox".as_slice()).unwrap();
            let down = |key: &[u8]| {
                let r = page.raw().get::<PdfRect>(key).unwrap();
                Rect::new(r.x0 - media.x0, media.y1 - r.y1, r.x1 - media.x0, media.y1 - r.y0)
            };
            out.push([down(b"MediaBox"), down(b"BleedBox"), down(b"TrimBox")]);
        }
        Ok(String::new())
    })
    .unwrap();
    out
}

fn rect(v: &Value) -> Rect {
    let n: Vec<f64> = v.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
    Rect::new(n[0], n[1], n[0] + n[2], n[1] + n[3])
}

fn rects(v: &Value) -> Vec<Rect> {
    v.as_array().unwrap().iter().map(rect).collect()
}

fn near(a: Rect, b: Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|d| d.abs() < 0.01)
}

fn within(inner: Rect, outer: Rect) -> bool {
    near(inner.union(outer), outer)
}

/// Where a printer that fits (`shrink`) or keeps the size puts `media`: the scale and the top left corner. Written apart
/// from the code under test: the fitted sheet's middle is the printable area's, the unscaled one's is the paper's.
fn printer_puts(media: Rect, paper: Rect, printable: Rect, shrink: bool) -> (f64, f64, f64) {
    let (room, scale) = if shrink {
        let mut scale = 1.0_f64;
        for (have, need) in [(printable.x1 - printable.x0, media.x1), (printable.y1 - printable.y0, media.y1)] {
            if need * scale > have {
                scale = have / need;
            }
        }
        (printable, scale)
    } else {
        (paper, 1.0)
    };
    (scale, room.x0 + (room.x1 - room.x0 - media.x1 * scale) / 2.0, room.y0 + (room.y1 - room.y0 - media.y1 * scale) / 2.0)
}

/// The paper of a case and how the sheet goes on it.
#[derive(Clone, Copy)]
struct OnPaper {
    size: [f64; 2],
    /// Left, top, right, bottom.
    edges: Option<[f64; 4]>,
    shrink: bool,
}

impl OnPaper {
    fn paper(self) -> Rect {
        Rect::new(0.0, 0.0, self.size[0], self.size[1])
    }

    fn printable(self) -> Rect {
        let [left, top, right, bottom] = self.edges.unwrap_or_default();
        Rect::new(left, top, self.size[0] - right, self.size[1] - bottom)
    }

    /// The paper as a page of the size of `media` lies on it: a landscape page on portrait paper, or the other way round,
    /// makes the printer turn it a quarter.
    fn under(self, media: Rect) -> Self {
        let ([w, h], [left, top, right, bottom]) = (self.size, self.edges.unwrap_or_default());
        if (media.x1 > media.y1) == (w > h) {
            return self;
        }
        // The top of a landscape page lies at the left edge of portrait paper, the top of a portrait page at the right edge of
        // landscape paper.
        let edges = if h > w { [bottom, left, top, right] } else { [top, right, bottom, left] };
        Self { size: [h, w], edges: self.edges.map(|_| edges), ..self }
    }

    fn all() -> Vec<Self> {
        let mut out = Vec::new();
        for size in [[612.0, 792.0], [1191.0, 842.0], [200.0, 300.0]] {
            for edges in [None, Some([12.0, 18.0, 15.0, 40.0])] {
                out.extend([true, false].map(|shrink| Self { size, edges, shrink }));
            }
        }
        out
    }
}

/// The boxes of `sheet` are the (media, bleed, trim) boxes `sent`, scaled and moved as the printer does.
fn check_boxes(sheet: &Value, [media, bleed, trim]: [Rect; 3], on: OnPaper, context: &str) {
    let (scale, x, y) = printer_puts(media, on.paper(), on.printable(), on.shrink);
    let placed = |r: Rect| Rect::new(x + r.x0 * scale, y + r.y0 * scale, x + r.x1 * scale, y + r.y1 * scale);
    assert!((sheet["scale"].as_f64().unwrap() - scale).abs() < 1e-4, "{context}: {sheet}");
    for (key, sent) in [("content", media), ("bleed", bleed), ("trim", trim)] {
        assert!(near(rect(&sheet[key]), placed(sent)), "{key} of {context}: {sheet}, sent {:?}", placed(sent));
    }
    // The pages stand side by side in the trim and fill its width.
    let (pages, trim) = (rects(&sheet["pageBoxes"]), rect(&sheet["trim"]));
    assert!(near(pages.iter().copied().reduce(|a, b| a.union(b)).unwrap(), trim), "{context}: {sheet}");
    assert!((pages.iter().map(|page| page.width()).sum::<f64>() - trim.width()).abs() < 0.01, "{context}: {sheet}");
}

/// The overflow of `sheet` is what of its bleed, slug and marks misses the printable area; the three together are the
/// page that is sent.
fn check_overflow(sheet: &Value, on: OnPaper, context: &str) {
    let bleed = rect(&sheet["bleed"]);
    let extents: Vec<Rect> = ["marks", "slug"].iter().filter(|key| !sheet[**key].is_null()).map(|key| rect(&sheet[*key])).collect();
    assert!(extents.iter().all(|extent| within(bleed, *extent)), "{context}: {sheet}");
    let printed = extents.into_iter().fold(bleed, |all, extent| all.union(extent));
    assert!(near(printed, rect(&sheet["content"])), "{context}: {sheet}");
    let overflow = rects(&sheet["overflow"]);
    let shown = printed.intersect(on.printable());
    let shown = if shown.width() > 0.0 && shown.height() > 0.0 { shown.area() } else { 0.0 };
    // The overflow and what prints make up the whole, without overlap.
    let missed: f64 = overflow.iter().map(Rect::area).sum();
    assert!((missed + shown - printed.area()).abs() < 0.05 * (printed.width() + printed.height()), "{context}: {sheet}");
    assert!(overflow.iter().all(|part| within(*part, printed)), "{context}: {sheet}");
    assert!(!on.shrink || overflow.is_empty(), "a sheet shrunk to fit fits: {context}: {sheet}");
}

/// Page sizes, spreads, order, marks, bleed, slug, scaling, papers and margins: every rectangle is the box of the page the
/// job sends, placed as a printer places it.
#[test]
fn the_layout_is_the_sent_pdf_on_its_paper() {
    let marks = [
        json!(false),
        json!({"crop": true, "offset": 20}),
        json!({"pageInfo": true, "offset": 2}),
        json!({"crop": true, "bleed": true, "pageInfo": true}),
    ];
    let mut jobs = Vec::new();
    let areas = [
        (json!(false), json!(false)),
        (json!(true), json!(false)),
        (json!(false), json!(true)),
        (json!([1, 2, 30, 4]), json!(true)),
        (json!(true), json!([0, 50, 5, 0])),
    ];
    for marks in &marks {
        for (at, (bleed, slug)) in areas.iter().enumerate() {
            for spreads in [false, true] {
                jobs.push(json!({"marks": marks, "spreads": spreads, "bleed": bleed, "slug": slug, "reverseOrder": at % 2 == 1}));
            }
        }
    }
    let (mut fitted, mut cut_off, mut right_first) = (0, 0, 0);
    let documents = [
        ((612.0, 792.0), true, "leftToRight"),
        ((400.0, 300.0), false, "leftToRight"),
        ((900.0, 250.0), true, "leftToRight"),
        ((420.0, 300.0), true, "rightToLeft"),
    ];
    for (size, facing, binding) in documents {
        let mut s = bound(size, 4, facing, binding);
        for job in &jobs {
            let sent = sent_boxes(&mut s, job);
            for (case, on) in OnPaper::all().into_iter().enumerate() {
                // Another sheet for each paper, so every sheet has its turn.
                let shown = case % sent.len();
                let mut p = job.clone();
                p["paperSize"] = json!(on.size);
                p["imageable"] = json!(on.edges);
                p["scaling"] = json!(if on.shrink { "shrinkToFit" } else { "exact" });
                p["previewSheet"] = json!(shown + 1);
                let context = format!("{size:?} {binding} {p}");
                let layout = s.execute("file.printLayout", &p).unwrap();
                assert_eq!(layout["sheetCount"], sent.len(), "{context}");
                let sheet = &layout["sheets"][0];
                let on = on.under(sent[shown][0]);
                for key in ["marks", "slug"] {
                    assert_eq!(sheet[key].is_null(), job[key] == json!(false), "{key} of {context}");
                }
                check_boxes(sheet, sent[shown], on, &context);
                check_overflow(sheet, on, &context);
                if let [first, second] = rects(&sheet["pageBoxes"])[..] {
                    let numbers = sheet["positions"].as_array().unwrap();
                    let lower_at_left = (numbers[0].as_u64() < numbers[1].as_u64()) == (first.x0 < second.x0);
                    assert_eq!(lower_at_left, binding == "leftToRight", "{context}: {sheet}");
                    right_first += usize::from(!lower_at_left);
                }
                let overflows = !rects(&sheet["overflow"]).is_empty();
                assert_eq!(overflows, !layout["warnings"].as_array().unwrap().is_empty(), "{context}: {layout}");
                fitted += usize::from(sheet["scale"].as_f64().unwrap() < 1.0);
                cut_off += usize::from(overflows);
            }
        }
    }
    assert!(fitted > 0 && cut_off > 0 && right_first > 0, "{fitted} {cut_off} {right_first}");
}

/// Flip turns the whole output page over: every rectangle changes sides within the page's box, which stays.
#[test]
fn a_flipped_sheet_changes_sides() {
    let mut s = session((400.0, 300.0), 3, true);
    let mut boxes = |flip: &str| {
        let p = json!({"colorMode": "gray", "flip": flip, "spreads": true, "bleed": true, "previewSheet": 2, "paperSize": [612, 792]});
        let sheet = s.execute("file.printLayout", &p).unwrap()["sheets"][0].clone();
        let pages = rects(&sheet["pageBoxes"]);
        (rect(&sheet["content"]), [rect(&sheet["trim"]), rect(&sheet["bleed"]), pages[0], pages[1]])
    };
    let (content, straight) = boxes("none");
    for (flip, x, y) in [("horizontal", true, false), ("vertical", false, true), ("both", true, true)] {
        let (same, flipped) = boxes(flip);
        assert!(near(same, content), "{flip}");
        for (r, was) in flipped.into_iter().zip(straight) {
            let (x0, x1) = if x { (content.x0 + content.x1 - was.x1, content.x0 + content.x1 - was.x0) } else { (was.x0, was.x1) };
            let (y0, y1) = if y { (content.y0 + content.y1 - was.y1, content.y0 + content.y1 - was.y0) } else { (was.y0, was.y1) };
            assert!(near(r, Rect::new(x0, y0, x1, y1)), "{flip}: {r:?} was {was:?}");
        }
    }
}

/// The layout counts the sheets the job has, for each choice of pages, and what one refuses the other refuses.
#[test]
fn the_layout_counts_the_sheets_of_the_job() {
    let mut s = session((300.0, 200.0), 7, true);
    s.execute("layout.createAlternate", &json!({"name": "Wide", "width": 400, "height": 200})).unwrap();
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.spreads[1]).hidden = true;
        Ok(Value::Null)
    })
    .unwrap();
    let choices = [
        json!({}),
        json!({"pages": "2-6"}),
        json!({"pages": [5, 1, 5]}),
        json!({"layouts": ["Wide"]}),
        json!({"layouts": [], "separateJobs": true}),
        json!({"pages": "99"}),
        json!({"pages": "2-3"}),
        json!({"scaling": "huge"}),
        json!({"colorMode": "cmyk", "asBitmap": true}),
        json!({"paper": {"size": "a5"}, "scaling": "exact", "tile": {"mode": "auto", "overlap": 9}, "scale": {"width": 300}}),
        json!({"paper": {"size": "a5"}, "scaling": "exact", "tile": {"mode": "auto", "overlap": 300}}),
        json!({"paper": {"size": "foolscap"}}),
        json!({"scaling": "exact", "tile": {"mode": "auto"}}),
        json!({"thumbnails": {"perSheet": 4}}),
        json!({"thumbnails": {"perSheet": 3}}),
    ];
    let mut refused = 0;
    for choice in &choices {
        for order in [
            json!({}),
            json!({"sequence": "odd"}),
            json!({"sequence": "even", "reverseOrder": true}),
            json!({"spreads": true, "reverseOrder": true}),
            json!({"spreads": true, "sequence": "odd"}),
            json!({"pagesPerJob": 2}),
        ] {
            let mut p = choice.clone();
            p.as_object_mut().unwrap().extend(order.as_object().unwrap().clone());
            let layout = s.execute("file.printLayout", &p);
            p["dryRun"] = json!(true);
            match (layout, s.execute("file.print", &p)) {
                (Ok(layout), Ok(job)) => {
                    assert_eq!(layout["sheetCount"], job["sheets"], "{p}");
                    assert_eq!(layout["skippedHidden"], job["skippedHidden"], "{p}");
                }
                (Err(layout), Err(job)) => {
                    refused += 1;
                    let reason = |e: crate::EngineError| match e {
                        crate::EngineError::BadParams { msg, .. } => msg,
                        e => e.to_string(),
                    };
                    assert_eq!(reason(layout), reason(job), "{p}");
                }
                (layout, job) => panic!("{p}: the layout says {layout:?}, the job {job:?}"),
            }
        }
    }
    assert!(refused > 0);
}

/// What `file.print` refuses of any one parameter, and of any two together, the layout refuses for the same reason: it makes
/// the same checks in the same order. The Summary refuses it too, and for the same reason when only one is wrong.
#[test]
fn the_layout_refuses_what_the_job_refuses() {
    let wrong = [
        json!({"colorMode": "sepia"}),
        json!({"textAsBlack": "yes"}),
        json!({"colorManagement": {"handling": "nobody"}}),
        json!({"paper": {"size": "foolscap"}}),
        json!({"orientation": "up"}),
        json!({"position": "left"}),
        json!({"scale": {"width": 0}}),
        json!({"tile": {"mode": "some"}}),
        json!({"tileZeroPoint": "corner"}),
        json!({"thumbnails": {"perSheet": 3}}),
        json!({"parentPages": []}),
        json!({"pages": "99"}),
        json!({"layouts": ["None"]}),
        json!({"bleed": "much"}),
        json!({"marks": {"weight": "bold", "crop": true}}),
        json!({"sequence": "third"}),
        json!({"separateSizes": "yes"}),
        json!({"printBlankPages": "no"}),
        json!({"copies": "two"}),
        json!({"collate": "yes"}),
        json!({"duplex": "up"}),
        json!({"scaling": "huge"}),
        json!({"driverOptions": 5}),
        json!({"sendData": "some"}),
        json!({"outputResolution": 5}),
        json!({"fonts": "all"}),
        json!({"asBitmap": "yes"}),
        json!({"bitmapResolution": 5}),
        json!({"pagesPerJob": 0}),
        json!({"inks": 5}),
        // Two names of one ink, which only the document's list of inks shows.
        json!({"inks": [{"ink": "Cyan"}, {"ink": "CYAN"}]}),
        json!({"flip": "sideways"}),
        json!({"plateResolution": 1}),
        json!({"separationsOutput": "film"}),
        json!({"preflight": "strict"}),
    ];
    // Read where the ones above are, so in no order of their own.
    let others = [
        json!({"preset": "None of these"}),
        json!({"useDocumentSettings": "yes"}),
        json!({"media": "A4", "paper": {"size": "a5", "width": 5}}),
        json!({"pageNumbering": "roman"}),
        json!({"reverseOrder": "yes"}),
        json!({"layers": "some"}),
        json!({"nonPrinting": "yes"}),
        json!({"guides": {"margins": true}}),
        json!({"grayscale": "yes"}),
        json!({"allSpotsToProcess": "yes"}),
        json!({"negative": "yes"}),
        json!({"simulateOverprint": "yes"}),
        json!({"compression": {"color": "best"}}),
        json!({"output": {"conversion": "some"}}),
        json!({"standard": "x9"}),
        json!({"slug": "much"}),
        json!({"paper": {"size": "a4"}, "imageable": [1, 2]}),
    ];
    let mut s = session((300.0, 200.0), 3, false);
    let reason = |result: crate::Result<Value>| match result {
        Ok(_) => None,
        Err(crate::EngineError::BadParams { msg, .. }) => Some(msg),
        Err(e) => Some(e.to_string()),
    };
    let mut refused = 0;
    let pairs = wrong.iter().enumerate().flat_map(|(at, one)| wrong[at..].iter().map(move |other| (one, other)));
    for (one, other) in pairs.chain(others.iter().map(|one| (one, one))) {
        let mut p = json!({"dryRun": true});
        p.as_object_mut().unwrap().extend(one.as_object().unwrap().clone());
        p.as_object_mut().unwrap().extend(other.as_object().unwrap().clone());
        let job = reason(s.execute("file.print", &p));
        assert_eq!(reason(s.execute("file.printLayout", &p)), job, "{p}");
        refused += usize::from(job.is_some());
        let summary = reason(s.execute("file.printSummary", &p));
        assert_eq!(summary.is_some(), job.is_some(), "the Summary of {p}: {summary:?}");
        assert!(one != other || (job.is_some() && summary == job), "the Summary of {p}: {summary:?}, the job {job:?}");
    }
    assert!(refused > wrong.len() * wrong.len() / 3, "{refused}");
}

/// Papers, margins and sheet numbers out of range: refused with the reason, or taken to the nearest sheet; never a panic
/// or a rectangle that isn't a number.
#[test]
fn the_layout_survives_hostile_numbers() {
    let mut s = session((300.0, 200.0), 3, false);
    for bad in [
        json!({"paperSize": [0, 100]}),
        json!({"paperSize": [-5, 100]}),
        json!({"paperSize": [100]}),
        json!({"paperSize": [100, null]}),
        json!({"paperSize": "A4"}),
        json!({"paperSize": [100, 100], "imageable": [-1, 0, 0, 0]}),
        json!({"paperSize": [100, 100], "imageable": [50, 0, 50, 0]}),
        json!({"imageable": [1, 2, 3]}),
        json!({"previewSheet": 1.5}),
        json!({"previewSheet": "2"}),
    ] {
        let refused = s.execute("file.printLayout", &bad).unwrap_err();
        let key = if bad.get("imageable").is_some() { "imageable" } else { bad.as_object().unwrap().keys().next().unwrap() };
        assert!(refused.to_string().contains(&format!("`{key}`")), "{bad}: {refused}");
    }
    for (asked, shown) in [(json!(0), 1), (json!(-3), 1), (json!(2), 2), (json!(4), 3), (json!(1e300), 3)] {
        let layout = s.execute("file.printLayout", &json!({"previewSheet": asked, "paperSize": [612, 792]})).unwrap();
        assert_eq!(layout["sheets"][0]["number"], shown, "{asked}");
    }
    for size in [[1e-9, 1e-9], [1e300, 1e300], [1e-9, 1e300]] {
        for scaling in ["exact", "shrinkToFit"] {
            let layout = s.execute("file.printLayout", &json!({"paperSize": size, "scaling": scaling, "marks": true})).unwrap();
            assert!(rect(&layout["sheets"][0]["content"]).is_finite(), "{layout}");
        }
    }
    // A long range that names each page many times prints it once; one longer than any command reads is refused.
    let mut every = |count: usize| {
        let range = (0..count).map(|n| (n % 3 + 1).to_string()).collect::<Vec<_>>().join(",");
        s.execute("file.printLayout", &json!({"pages": range}))
    };
    assert_eq!(every(4_000).unwrap()["sheetCount"], 3);
    assert!(every(10_000).unwrap_err().to_string().contains("page range"));
}

/// The size of each sheet of `pdf`, and the pages drawn on it: where the whole page would be, and the part of the sheet it
/// shows in. Y down from the sheet's top left corner.
fn placements(pdf: &[u8]) -> Vec<([f64; 2], Vec<(Rect, Rect)>)> {
    let parsed = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
    let mut out = Vec::new();
    for page in parsed.pages().iter() {
        let media = page.raw().get::<PdfRect>(b"MediaBox".as_slice()).unwrap();
        let (width, height) = (media.x1 - media.x0, media.y1 - media.y0);
        let turn_over = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, height]);
        let xobjects = page.resources().x_objects.clone();
        let (mut at, mut clip) = (Affine::IDENTITY, Rect::new(0.0, 0.0, width, height));
        let (mut kept, mut path, mut drawn) = (Vec::new(), Vec::<Point>::new(), Vec::new());
        let mut ops = page.typed_operations();
        while let Some(op) = ops.next() {
            match op {
                TypedInstruction::SaveState(_) => kept.push((at, clip)),
                TypedInstruction::RestoreState(_) => (at, clip) = kept.pop().unwrap(),
                TypedInstruction::Transform(m) => at *= Affine::new([m.0, m.1, m.2, m.3, m.4, m.5].map(|n| n.as_f64())),
                TypedInstruction::MoveTo(p) => path.push(at * Point::new(p.0.as_f64(), p.1.as_f64())),
                TypedInstruction::LineTo(p) => path.push(at * Point::new(p.0.as_f64(), p.1.as_f64())),
                TypedInstruction::RectPath(r) => {
                    let [x, y, w, h] = [r.0, r.1, r.2, r.3].map(|n| n.as_f64());
                    path.extend([at * Point::new(x, y), at * Point::new(x + w, y + h)]);
                }
                TypedInstruction::ClipNonZero(_) => {
                    let first = Rect::from_points(path[0], path[0]);
                    clip = clip.intersect(path.iter().fold(first, |all, p| all.union_pt(*p)));
                }
                TypedInstruction::EndPath(_) | TypedInstruction::StrokePath(_) | TypedInstruction::CloseAndStrokePath(_) => path.clear(),
                TypedInstruction::XObject(name) => {
                    let form = xobjects.get::<hayro_syntax::object::Stream>(name.0).unwrap();
                    let shown = form.dict().get::<PdfRect>(b"BBox".as_slice()).unwrap();
                    let whole = (turn_over * at).transform_rect_bbox(Rect::new(shown.x0, shown.y0, shown.x1, shown.y1));
                    drawn.push((whole, turn_over.transform_rect_bbox(clip)));
                }
                _ => {}
            }
        }
        out.push(([width, height], drawn));
    }
    out
}

/// The PDFs of the jobs `p` prints, one after another.
fn sent(s: &mut Session, p: &Value) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    print_with(s, p, |pdf, _| {
        out.push(pdf.to_vec());
        Ok(String::new())
    })
    .unwrap();
    out
}

/// Paper, orientation, scale, position, tiles and thumbnails: each sheet the layout lists is the sheet the job sends, with
/// the page's boxes where the PDF draws them, and the page seen through the same window.
#[test]
fn the_layout_is_the_sheets_the_job_sends() {
    let papers = [
        json!({"size": "a4"}),
        json!({"size": "custom", "width": 300, "offset": 20, "gap": 12, "transverse": true}),
        json!({"size": "custom"}),
        Value::Null,
    ];
    let ways = [
        json!({"scaling": "shrinkToFit"}),
        json!({"scaling": "exact", "position": "topLeft"}),
        json!({"scale": {"width": 150, "height": 60}, "position": "centerHorizontally"}),
        json!({"scaling": "exact", "tile": {"mode": "auto", "overlap": 20}}),
        json!({"scale": {"width": 200, "height": 200}, "tile": {"mode": "autoJustified", "overlap": 10}}),
        json!({"scaling": "exact", "tile": {"mode": "manual"}, "tileZeroPoint": [40, -10]}),
        json!({"thumbnails": {"perSheet": 4}, "pagesPerJob": 3, "copies": 1}),
    ];
    let looks = [
        json!({"bleed": true}),
        json!({"marks": {"crop": true}, "spreads": true, "orientation": "reverseLandscape"}),
        json!({"bleed": true, "colorMode": "gray", "flip": "horizontal", "orientation": "portrait", "pages": "2-3"}),
    ];
    let mut s = session((420.0, 595.0), 5, true);
    let (mut tiles, mut thumbnails) = (0, 0);
    let mut cases = Vec::new();
    for (at, paper) in papers.iter().enumerate() {
        for way in &ways {
            // Grey pages are drawn, which takes long: one paper is enough for them.
            let drawn = looks.iter().filter(|look| at == 0 || look["colorMode"].is_null());
            // With nothing of Setup chosen the job sends the pages alone, and the printer fits them on its paper.
            let on_sheets = drawn.filter(|look| !(paper.is_null() && way["scaling"] == "shrinkToFit" && look["orientation"].is_null()));
            cases.extend(on_sheets.map(|look| (paper, way, look)));
        }
    }
    for (paper, way, look) in cases {
        let mut p = json!({"paper": paper, "paperSize": [400, 500], "imageable": [12, 18, 15, 40]});
        for (key, v) in way.as_object().unwrap().iter().chain(look.as_object().unwrap()) {
            p[key] = v.clone();
        }
        if paper.is_object() {
            // The printer's own paper is not the job's.
            p["paperSize"] = Value::Null;
        }
        let sheets: Vec<_> = sent(&mut s, &p).iter().flat_map(|pdf| placements(pdf)).collect();
        for (index, (size, drawn)) in sheets.iter().enumerate() {
            p["previewSheet"] = json!(index + 1);
            let layout = s.execute("file.printLayout", &p).unwrap();
            let context = format!("sheet {index} of {p}: {layout}");
            assert_eq!(layout["sheetCount"], sheets.len(), "{context}");
            let listed = &layout["paper"];
            assert!(
                (listed["width"].as_f64().unwrap() - size[0]).abs() < 0.01 && (listed["height"].as_f64().unwrap() - size[1]).abs() < 0.01,
                "{context}"
            );
            let entry = &layout["sheets"][0];
            if let Some(cells) = entry["thumbnails"].as_array() {
                assert_eq!(cells.len(), drawn.len(), "{context}");
                for (cell, (_, clip)) in cells.iter().zip(drawn) {
                    assert!(near(rect(cell), *clip), "{context}");
                }
                thumbnails += 1;
                continue;
            }
            assert_eq!(drawn.len(), 1, "{context}");
            let content = rect(&entry["content"]);
            assert!(near(drawn[0].0, content), "drawn at {:?}: {context}", drawn[0].0);
            assert!(within(rect(&entry["trim"]), content), "{context}");
            if let Some(tile) = entry["tile"].as_object() {
                let number = |key: &str| tile[key].as_u64().unwrap() as usize;
                let windows = rects(&entry["tiles"]);
                assert_eq!(windows.len(), number("columns") * number("rows"), "{context}");
                let this = windows[(number("row") - 1) * number("columns") + number("column") - 1];
                assert!(near(this, drawn[0].1), "{this:?} is not {:?}: {context}", drawn[0].1);
                tiles += 1;
            }
        }
    }
    assert!(tiles > 50 && thumbnails > 10, "{tiles} {thumbnails}");
}

/// What lies on the strip that a custom paper keeps blank is listed as cut off, as it doesn't print.
#[test]
fn the_offset_strip_is_listed_as_cut_off() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 612, "height": 400, "pages": 1, "facingPages": false})).unwrap();
    let paper = json!({"size": "custom", "width": 300, "offset": 40});
    let p = json!({"paper": paper, "scaling": "exact", "position": "center"});
    let (pdfs, layout) = (sent(&mut s, &p), s.execute("file.printLayout", &p).unwrap());
    let (_, drawn) = &placements(&pdfs[0])[0];
    let (whole, shown) = (drawn[0].0, drawn[0].1);
    assert!(whole.x0 < 0.0 && shown.x0 > 39.9, "{drawn:?}");
    let overflow = rects(&layout["sheets"][0]["overflow"]);
    for x in [-5.0, 20.0, 39.0, 41.0, 200.0, 301.0] {
        let at = Point::new(x, whole.center().y);
        assert_eq!(overflow.iter().any(|r| r.contains(at)), !shown.contains(at), "at {x}: {layout}");
    }
}

/// The marks a layout lists stand around the page inside the room it gives them, at the scale the page prints at; a sheet
/// without marks and thumbnails list none.
#[test]
fn the_marks_are_listed_where_they_print() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 400, "height": 300, "pages": 2, "facingPages": false})).unwrap();
    let mut shapes = |more: Value| {
        let mut p = json!({"paperSize": [900, 900], "scaling": "exact"});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        s.execute("file.printLayout", &p).unwrap()["sheets"][0].clone()
    };
    let numbers = |v: &Value| v.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect::<Vec<_>>();
    let mut widths = Vec::new();
    for percent in [100, 50] {
        let every = json!({"crop": true, "bleed": true, "registration": true, "colorBars": true, "pageInfo": true});
        let sheet = shapes(json!({"marks": every, "scale": {"width": percent, "height": percent}}));
        let marks = &sheet["markShapes"];
        let boxes = marks["bars"].as_array().unwrap().iter().map(|bar| numbers(&bar["rect"])).chain([numbers(&marks["info"])]);
        let circles = marks["circles"].as_array().unwrap().iter().map(numbers).map(|c| vec![c[0] - c[2], c[1] - c[2], c[2] * 2.0, c[2] * 2.0]);
        let lines = marks["lines"].as_array().unwrap().iter().map(numbers);
        let lines = lines.map(|l| vec![l[0].min(l[2]), l[1].min(l[3]), (l[0] - l[2]).abs(), (l[1] - l[3]).abs()]);
        let all: Vec<Vec<f64>> = boxes.chain(circles).chain(lines).collect();
        assert!(all.len() > 30, "{marks}");
        let (room, trim) = (numbers(&sheet["marks"]), numbers(&sheet["trim"]));
        let inside =
            |b: &[f64], r: &[f64]| b[0] > r[0] - 0.5 && b[1] > r[1] - 0.5 && b[0] + b[2] < r[0] + r[2] + 0.5 && b[1] + b[3] < r[1] + r[3] + 0.5;
        let apart = |b: &[f64], r: &[f64]| {
            b[0] + b[2] <= r[0] + 0.01 || b[0] >= r[0] + r[2] - 0.01 || b[1] + b[3] <= r[1] + 0.01 || b[1] >= r[1] + r[3] - 0.01
        };
        for shape in &all {
            assert!(inside(shape, &room) && apart(shape, &trim), "{shape:?} in {room:?} around {trim:?}");
        }
        widths.push((marks["weight"].as_f64().unwrap(), marks["bars"][0]["rect"][2].as_f64().unwrap()));
    }
    assert!((widths[0].0 - widths[1].0 * 2.0).abs() < 0.001 && (widths[0].1 - widths[1].1 * 2.0).abs() < 0.001, "{widths:?}");
    assert!(shapes(json!({}))["markShapes"].is_null());
    assert!(shapes(json!({"marks": true, "scaling": null, "thumbnails": {"perSheet": 2}}))["markShapes"].is_null());
}

/// The preview draws a [Paper] with a color of its own as the print has it: white on the page, in objects and in gradients of a
/// print document, and of any written to a PDF/X standard. A web document keeps the color in its objects.
#[test]
fn the_preview_draws_paper_as_the_print_does() {
    let preview = |intent: &str, cream: bool, params: &Value| {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 90, "height": 40, "pages": 1, "facingPages": false, "intent": intent})).unwrap();
        let stops = json!([{"swatch": "[Black]", "location": 0}, {"swatch": "[Paper]", "location": 100}]);
        s.execute("swatch.create", &json!({"name": "Fade", "gradient": {"stops": stops}})).unwrap();
        for (x, swatch) in [(5, "[Paper]"), (50, "Fade")] {
            let id = s.execute("frame.create", &json!({"rect": [x, 5, x + 35, 35]})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"ids": [id], "swatch": swatch})).unwrap();
        }
        if cream {
            s.execute("swatch.options", &json!({"name": "[Paper]", "color": "#ffd999"})).unwrap();
        }
        let doc = super::layout::drawn_document(&s.doc().unwrap().doc, params).unwrap();
        let options = designcraft_render::RenderOptions { printing_only: true, proxies: true, ..Default::default() };
        designcraft_render::Renderer::new().render_page(&doc, &designcraft_compose::Cache::new(), 0, 1.0, false, &options).unwrap().pixels
    };
    for (intent, params, white) in [
        ("print", json!({}), true),
        ("print", json!({"colorMode": "rgb"}), true),
        ("web", json!({"standard": "x4"}), true),
        ("web", json!({}), false),
    ] {
        assert_eq!(preview(intent, true, &params) == preview(intent, false, &params), white, "{intent}, {params}");
    }
}
