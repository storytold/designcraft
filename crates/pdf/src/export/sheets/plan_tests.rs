//! [`plan_sheets`] against a model that knows only points: where a point of a page must come out on paper, and which of
//! them must show.

use super::*;

const NEAR: f64 = 1e-6;

/// A page of `size` whose trim has `edge` points around it.
fn page(size: [f64; 2], edge: f64) -> PageBox {
    let trim = Rect::new(edge, edge * 1.5, size[0] - edge * 2.0, size[1] - edge);
    PageBox { size, trim, printed: Rect::new(0.0, 0.0, size[0], size[1]), flip: [false; 2], zero: [0.0; 2] }
}

fn percent(width: f64, height: f64) -> ScaleMode {
    ScaleMode::Percent { width, height }
}

/// Numbers from 0 to `n`, each seed's own sequence.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.roll(of.len())].clone()
    }
}

/// Points all over a page: its corners, its edges and inside.
fn points(size: [f64; 2]) -> impl Iterator<Item = Point> {
    const STEPS: usize = 9;
    (0..=STEPS).flat_map(move |x| (0..=STEPS).map(move |y| Point::new(size[0] * x as f64 / STEPS as f64, size[1] * y as f64 / STEPS as f64)))
}

fn covers(r: Rect, p: Point, slack: f64) -> bool {
    p.x >= r.x0 - slack && p.x <= r.x1 + slack && p.y >= r.y0 - slack && p.y <= r.y1 + slack
}

fn inside(inner: Rect, outer: Rect) -> bool {
    covers(outer, Point::new(inner.x0, inner.y0), NEAR) && covers(outer, Point::new(inner.x1, inner.y1), NEAR)
}

/// Where the point `p` of a sheet is when the sheet is read the right way up: `quarter` for one turned a quarter clockwise,
/// `half` for one that is upside down. `sheet` is its size.
fn read(p: Point, sheet: [f64; 2], half: bool, quarter: bool) -> Point {
    let (p, [w, h]) = if quarter { (Point::new(p.y, sheet[0] - p.x), [sheet[1], sheet[0]]) } else { (p, sheet) };
    if half { Point::new(w - p.x, h - p.y) } else { p }
}

/// The fewest tiles of `tile` that share `overlap` and cover `length`, counted one by one.
fn count(length: f64, tile: f64, overlap: f64) -> usize {
    let mut n = 1;
    while tile + (n - 1) as f64 * (tile - overlap) < length - 0.01 {
        n += 1;
    }
    n
}

/// A job made up at random, and what the model needs of it.
struct Case {
    pages: Vec<PageBox>,
    setup: SheetSetup,
    scale: [f64; 2],
}

/// A paper of each kind: one the printer names, a custom size with every combination of its settings, the pages' own.
fn paper(dice: &mut Dice) -> Paper {
    match dice.roll(4) {
        0 => Paper::Page,
        1 => Paper::Size(dice.pick(&[[612.0, 792.0], [595.28, 841.89], [612.0, 1008.0], [1224.0, 792.0], [144.0, 252.0]])),
        _ => Paper::Custom(CustomPaper {
            width: dice.pick(&[None, None, Some(300.0), Some(612.0), Some(1000.0)]),
            height: dice.pick(&[None, None, Some(250.0), Some(792.0)]),
            offset: dice.pick(&[0.0, 40.0, 299.0]),
            gap: dice.pick(&[0.0, 12.0, 60.0]),
            transverse: dice.roll(2) == 0,
        }),
    }
}

fn case(dice: &mut Dice) -> Case {
    let sizes = [[612.0, 792.0], [841.89, 1190.55], [792.0, 612.0], [300.0, 300.0], [2000.0, 144.0], [595.276, 841.89]];
    let mut pages: Vec<PageBox> = (0..1 + dice.roll(7))
        .map(|_| {
            let edge = dice.pick(&[0.0, 9.0, 24.0]);
            let size = dice.pick(&sizes);
            PageBox { flip: [dice.roll(3) == 0, dice.roll(3) == 0], ..page(size, edge) }
        })
        .collect();
    let zero = dice.pick(&[[0.0, 0.0], [200.0, 300.0], [-30.0, 40.5], [5000.0, 0.0]]);
    pages.iter_mut().for_each(|page| page.zero = zero);
    let scale = dice.pick(&[[100.0, 100.0], [50.0, 50.0], [150.0, 100.0], [33.3, 210.0], [1.0, 1000.0]]);
    let overlap = dice.pick(&[0.0, 12.0, 36.0]);
    let tile = dice.pick(&[Tile::Off, Tile::Auto { overlap }, Tile::Justified { overlap }, Tile::Manual]);
    let fit = dice.roll(3) == 0;
    let thumbnails = (dice.roll(3) == 0).then(|| dice.pick(&THUMBNAIL_COUNTS));
    let paper = paper(dice);
    // Of paper nobody named nothing is known, and there would be nothing to tile on it.
    let (tile, known) = if paper == Paper::Page { (Tile::Off, 1) } else { (tile, 2) };
    let setup = SheetSetup {
        paper,
        orientation: dice.pick(&[Orient::Auto, Orient::Portrait, Orient::Landscape, Orient::ReversePortrait, Orient::ReverseLandscape]),
        position: dice.pick(&[Position::Center, Position::TopLeft, Position::CenterHorizontally, Position::CenterVertically]),
        scale: if fit { ScaleMode::Fit } else { percent(scale[0], scale[1]) },
        tile: if fit { Tile::Off } else { tile },
        thumbnails,
        margins: [[0.0; 4], [12.0, 18.0, 15.0, 40.0]][dice.roll(known)],
        tight: dice.roll(3) == 0,
        right_to_left: dice.roll(2) == 0,
    };
    let actual = fit || setup.thumbnails.is_some();
    Case { pages, setup, scale: if actual { [1.0; 2] } else { scale.map(|percent| percent / 100.0) } }
}

/// What the model knows of a sheet: how it is read, what of it the printer reaches, and where the pages may stand.
struct Stand {
    /// The part of the sheet that is no gap, from the sheet's corner.
    size: [f64; 2],
    half: bool,
    quarter: bool,
    /// What the printer reaches of it, on the sheet.
    area: Rect,
    /// The same as it is read, right of the offset.
    room: Rect,
}

impl Stand {
    /// `sheet` with the page `page` on it.
    fn of(case: &Case, page: &PageBox, sheet: &PaperSheet) -> Self {
        let half = matches!(case.setup.orientation, Orient::ReversePortrait | Orient::ReverseLandscape);
        let [left, top, right, bottom] = case.setup.margins;
        let (size, quarter, offset, area) = match &case.setup.paper {
            // The printer measures the sheet it is sent; the gap is the end of it, at the right or at the bottom.
            Paper::Custom(custom) => {
                let [w, h] = sheet.size;
                let size = if custom.transverse { [w - custom.gap, h] } else { [w, h - custom.gap] };
                let whole = Rect::new(0.0, 0.0, size[0], size[1]);
                let reached = usable(Rect::new(left, top, (w - right).min(size[0]), (h - bottom).min(size[1])), whole);
                (size, custom.transverse, custom.offset, reached)
            }
            Paper::Size(paper) => (sheet.size, false, 0.0, on_paper(*paper, case.setup.margins, sheet.size[0] > sheet.size[1])),
            Paper::Page => {
                let paper = [0, 1].map(|axis| page.size[axis] * case.scale[axis]);
                (sheet.size, false, 0.0, on_paper(paper, case.setup.margins, sheet.size[0] > sheet.size[1]))
            }
        };
        let read = |p: Point| read(p, size, half, quarter);
        let mut room = Rect::from_points(read(area.origin()), read(Point::new(area.x1, area.y1)));
        room.x0 += offset;
        Self { size, half, quarter, area, room }
    }

    fn read(&self, p: Point) -> Point {
        read(p, self.size, self.half, self.quarter)
    }

    fn read_rect(&self, r: Rect) -> Rect {
        Rect::from_points(self.read(r.origin()), self.read(Point::new(r.x1, r.y1)))
    }
}

/// `reached`, or the `whole` sheet when the margins leave nothing of it.
fn usable(reached: Rect, whole: Rect) -> Rect {
    if reached.x1 > reached.x0 && reached.y1 > reached.y0 { reached } else { whole }
}

/// What the printer reaches of its own paper `paper` with the `margins`, as it lies under a sheet that is `landscape` or not.
/// The margins stay on the edges they are on however the sheet lies on it.
fn on_paper(paper: [f64; 2], margins: [f64; 4], landscape: bool) -> Rect {
    let ([w, h], [left, top, right, bottom]) = (paper, margins);
    let reached = usable(Rect::new(left, top, w - right, h - bottom), Rect::new(0.0, 0.0, w, h));
    if w == h || landscape == (w > h) {
        return reached;
    }
    // A landscape sheet lies anticlockwise on portrait paper, so the paper turns clockwise under it, and the other way round.
    let turn = |p: Point| if landscape { Point::new(h - p.y, p.x) } else { Point::new(p.y, w - p.x) };
    Rect::from_points(turn(Point::new(reached.x0, reached.y0)), turn(Point::new(reached.x1, reached.y1)))
}

/// The sheet has the size its paper says: the named one either way round, the page's own, or the custom one, whose automatic
/// sides hold the largest page, with the edges the printer doesn't reach unless the setup is tight.
fn check_size(case: &Case, page: &PageBox, sheet: &PaperSheet, stand: &Stand, context: &str) {
    let same = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < NEAR && (a[1] - b[1]).abs() < NEAR;
    let read = if stand.quarter { [stand.size[1], stand.size[0]] } else { stand.size };
    match case.setup.orientation {
        Orient::Portrait | Orient::ReversePortrait => assert!(read[0] <= read[1], "{context}"),
        Orient::Landscape | Orient::ReverseLandscape => assert!(read[0] >= read[1], "{context}"),
        Orient::Auto if case.setup.thumbnails.is_none() && matches!(case.setup.paper, Paper::Size(_)) => {
            assert_eq!(read[0] > read[1], case.pages[0].size[0] > case.pages[0].size[1], "{context}");
        }
        Orient::Auto => {}
    }
    let custom = match &case.setup.paper {
        Paper::Size(paper) => return assert!(same(sheet.size, *paper) || same(sheet.size, [paper[1], paper[0]]), "{context}"),
        Paper::Page => {
            let own = [0, 1].map(|axis| page.size[axis] * case.scale[axis]);
            return assert!(same(sheet.size, own) || same(sheet.size, [own[1], own[0]]), "{context}");
        }
        Paper::Custom(custom) => custom,
    };
    let largest = [0, 1].map(|axis| case.pages.iter().map(|page| page.size[axis] * case.scale[axis]).fold(0.0, f64::max));
    // What holds a page on an automatic side: the room for it, or the whole side but the offset when the setup is tight.
    let held = if case.setup.tight { [read[0] - custom.offset, read[1]] } else { [stand.room.width(), stand.room.height()] };
    let upright = [(custom.width, 0), (custom.height, 1)]
        .into_iter()
        .all(|(side, axis)| side.map_or((held[axis] - largest[axis]).abs() < 0.01, |side| (side - read[axis]).abs() < NEAR));
    // Turned by the orientation: the sides that are given have changed places, and an automatic one holds nothing in particular.
    let turned = case.setup.orientation != Orient::Auto
        && [(custom.width, 1), (custom.height, 0)].into_iter().all(|(side, axis)| side.is_none_or(|side| (side - read[axis]).abs() < NEAR));
    assert!(upright || turned, "{read:?}: {context}");
}

/// What holds for every sheet: it is the paper, standing as asked; nothing shows outside the area that prints; nothing is
/// larger than its scale; a page stands upright on the sheet as it is read; and what leaves the area is warned of.
fn check_sheets(case: &Case, plan: &SheetPlan, context: &str) {
    let small = case.setup.scale == ScaleMode::Fit || case.setup.thumbnails.is_some();
    let mut cut = false;
    for sheet in &plan.sheets {
        let first = &case.pages[if case.setup.thumbnails.is_some() { 0 } else { sheet.cells[0].page }];
        let stand = Stand::of(case, first, sheet);
        check_size(case, first, sheet, &stand, context);
        let area = stand.area;
        assert!(inside(sheet.area, area) && inside(area, sheet.area), "{:?} is not {area:?}: {context}", sheet.area);
        for cell in &sheet.cells {
            assert!(inside(cell.clip, sheet.area), "{context}");
            assert!(cell.matrix.as_coeffs().iter().all(|n| n.is_finite()), "{context}");
            let [w, h] = case.pages[cell.page].size;
            let [corner, across, far] = [(0.0, 0.0), (w, 0.0), (w, h)].map(|p| stand.read(cell.matrix * Point::from(p)));
            assert!((across.y - corner.y).abs() < NEAR && (far.x - across.x).abs() < NEAR, "{context}");
            assert!(across.x > corner.x && far.y > across.y, "{context}");
            let grown = across.x - corner.x > w * case.scale[0] + NEAR || far.y - across.y > h * case.scale[1] + NEAR;
            assert!(!grown, "enlarged: {context}");
            let shown = Rect::from_points(corner, far);
            if small {
                assert!(covers(stand.room, corner, 0.02) && covers(stand.room, far, 0.02), "{shown:?} leaves {:?}: {context}", stand.room);
            } else if cell.tile.is_none() {
                let reached = stand.read_rect(area);
                cut |= !(covers(reached, corner, 0.009) && covers(reached, far, 0.009));
            }
        }
    }
    assert!(!cut || plan.warnings.iter().any(|warning| warning.contains("cut off")), "cut without a warning: {context}");
}

/// The sheets of page `index`, with the cell that shows it.
fn sheets_of(plan: &SheetPlan, index: usize) -> Vec<(&PaperSheet, &Cell)> {
    plan.sheets.iter().flat_map(|sheet| sheet.cells.iter().map(move |cell| (sheet, cell))).filter(|(_, cell)| cell.page == index).collect()
}

/// A page alone on its sheet: its middle and its edges are where the position puts them.
fn check_single(case: &Case, page: &PageBox, (sheet, cell): (&PaperSheet, &Cell), context: &str) {
    let stand = Stand::of(case, page, sheet);
    let room = stand.room;
    let first = stand.read(cell.matrix * Point::ZERO);
    let last = stand.read(cell.matrix * Point::new(page.size[0], page.size[1]));
    let middle = first.midpoint(last);
    let is = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 0.01, "{what}: {a}, not {b}: {context}");
    if case.setup.scale == ScaleMode::Fit {
        is(middle.x, room.center().x, "the middle");
        is(middle.y, room.center().y, "the middle");
        let shrunk = last.x - first.x < page.size[0] - 0.01;
        let touches = (last.x - first.x - room.width()).abs() < 0.01 || (last.y - first.y - room.height()).abs() < 0.01;
        assert!(!shrunk || touches, "a page is shrunk no further than needed: {context}");
        return;
    }
    is(last.x - first.x, page.size[0] * case.scale[0], "the width");
    is(last.y - first.y, page.size[1] * case.scale[1], "the height");
    let position = if case.setup.tile == Tile::Off { case.setup.position } else { Position::Center };
    // A printer centres on its paper; a size of the user's own, and a sheet beside tiled ones, is used as far as it prints.
    let of_room = case.setup.tile != Tile::Off || matches!(case.setup.paper, Paper::Custom(_));
    let centre = if of_room { room.center() } else { Point::new(sheet.size[0] / 2.0, sheet.size[1] / 2.0) };
    match position {
        Position::Center | Position::CenterHorizontally => is(middle.x, centre.x, "between the sides"),
        Position::TopLeft | Position::CenterVertically => is(first.x, room.x0, "at the left"),
    }
    match position {
        Position::Center | Position::CenterVertically => is(middle.y, centre.y, "between top and bottom"),
        Position::TopLeft | Position::CenterHorizontally => is(first.y, room.y0, "at the top"),
    }
}

/// A tiled page: every point of it shows on some sheet, at the same place of the page on each, and the sheets are as few and
/// share as much as asked.
fn check_tiles(case: &Case, page: &PageBox, sheets: &[(&PaperSheet, &Cell)], context: &str) {
    let stand = Stand::of(case, page, sheets[0].0);
    let room = stand.room;
    let tile = [room.width(), room.height()];
    let content = [0, 1].map(|axis| page.size[axis] * case.scale[axis]);
    let shown = |p: Point| sheets.iter().filter(|(_, cell)| covers(cell.clip, cell.matrix * p, 0.011)).count();
    for (_, cell) in sheets {
        let clip = stand.read_rect(cell.clip);
        assert!(inside(clip, room) && inside(room, clip), "a tile fills its room: {context}");
    }
    if case.setup.tile == Tile::Manual {
        assert_eq!(sheets.len(), 1, "{context}");
        // The zero point on the page as laid out, turned over with it, is the corner of the room: the top left one, or the one
        // it became.
        let zero = Point::new(page.trim.x0 + page.zero[0], page.trim.y0 + page.zero[1]);
        let turned = Point::new(if page.flip[0] { page.size[0] - zero.x } else { zero.x }, if page.flip[1] { page.size[1] - zero.y } else { zero.y });
        let at = stand.read(sheets[0].1.matrix * turned);
        let corner = Point::new(if page.flip[0] { room.x1 } else { room.x0 }, if page.flip[1] { room.y1 } else { room.y0 });
        assert!((at - corner).hypot() < 0.01, "the tile starts at {at:?}, not {corner:?}: {context}");
        return;
    }
    let (Tile::Auto { overlap } | Tile::Justified { overlap }) = case.setup.tile else { panic!("{context}") };
    let expected = [0, 1].map(|axis| count(content[axis], tile[axis], overlap));
    assert_eq!(sheets.len(), expected[0] * expected[1], "{context}");
    for p in points(page.size) {
        assert!(shown(p) > 0, "{p:?} is on no sheet: {context}");
    }
    // The part of the page each sheet shows, in the page's scaled points.
    let windows: Vec<Rect> = sheets
        .iter()
        .map(|(_, cell)| {
            let r = cell.matrix.inverse().transform_rect_bbox(cell.clip);
            Rect::new(r.x0 * case.scale[0], r.y0 * case.scale[1], r.x1 * case.scale[0], r.y1 * case.scale[1])
        })
        .collect();
    for (at, window) in windows.iter().enumerate() {
        assert_eq!(sheets[at].1.tile, Some((at % expected[0], at / expected[0])), "along each row, then down: {context}");
        if (at + 1) % expected[0] != 0 {
            assert!(window.x1 - windows[at + 1].x0 >= overlap - 0.011, "{context}");
        }
        if let Some(below) = windows.get(at + expected[0]) {
            assert!(window.y1 - below.y0 >= overlap - 0.011, "{context}");
        }
    }
    let last = windows[windows.len() - 1];
    if matches!(case.setup.tile, Tile::Justified { .. }) {
        for (end, length, count) in [(last.x1, content[0], expected[0]), (last.y1, content[1], expected[1])] {
            assert!(count == 1 || (end - length).abs() < 0.01, "the last sheet ends at {end}, the page at {length}: {context}");
        }
    }
}

/// Thumbnails: every page once, in order, whole, inside the sheet and apart from the others.
fn check_thumbnails(case: &Case, per_sheet: usize, plan: &SheetPlan, context: &str) {
    assert_eq!(plan.sheets.len(), case.pages.len().div_ceil(per_sheet), "{context}");
    let order: Vec<usize> = plan.sheets.iter().flat_map(|sheet| sheet.cells.iter().map(|cell| cell.page)).collect();
    assert_eq!(order, (0..case.pages.len()).collect::<Vec<_>>(), "{context}");
    for sheet in &plan.sheets {
        let stand = Stand::of(case, &case.pages[0], sheet);
        let boxes: Vec<Rect> = sheet
            .cells
            .iter()
            .map(|cell| {
                let [w, h] = case.pages[cell.page].size;
                let placed = cell.matrix.transform_rect_bbox(Rect::new(0.0, 0.0, w, h));
                assert!(inside(placed, cell.clip), "a thumbnail is whole: {context}");
                stand.read_rect(placed)
            })
            .collect();
        for (at, one) in boxes.iter().enumerate() {
            for other in &boxes[at + 1..] {
                let both = one.intersect(*other);
                assert!(both.width() <= NEAR || both.height() <= NEAR, "{one:?} and {other:?}: {context}");
                // The next page is beside this one in reading direction, or in a row below.
                let beside = if case.setup.right_to_left { other.x1 <= one.x0 } else { other.x0 >= one.x1 };
                assert!(beside || other.y0 >= one.y1 - NEAR, "{one:?} then {other:?}: {context}");
            }
        }
    }
}

/// Why a job has no sheets, as far as the case shows it: only a custom size can be too small for what goes on it here.
fn check_refusal(case: &Case, why: &SheetError, context: &str) {
    let Paper::Custom(custom) = &case.setup.paper else { panic!("{why}: {context}") };
    match (why, case.setup.tile) {
        (SheetError::Offset, _) => {
            assert!(custom.offset > 0.0, "{context}");
            // An automatic width holds the offset, unless the orientation makes a height of it or the edges are taken from it.
            if case.setup.orientation == Orient::Auto && !case.setup.tight {
                let [left, top, right, bottom] = case.setup.margins;
                let edges = if custom.transverse { top + bottom } else { left + right };
                assert!(custom.width.is_some_and(|width| width - edges - custom.offset <= 0.01), "{context}");
            }
        }
        (SheetError::Overlap, Tile::Auto { overlap } | Tile::Justified { overlap }) => assert!(overlap > 0.0, "{context}"),
        (SheetError::Thumbnails(count), _) => assert!(*count > 2, "{context}"),
        (SheetError::Tiles(count), Tile::Auto { .. } | Tile::Justified { .. }) => assert!(*count > MAX_TILES as f64, "{context}"),
        _ => panic!("{why}: {context}"),
    }
}

#[test]
fn sheets_agree_with_the_model() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut fitted, mut placed, mut tiled, mut thumbnails, mut refused) = (0, 0, 0, 0, 0);
    for _ in 0..12_000 {
        let case = case(&mut dice);
        let context = format!("{:?} of {:?}", case.setup, case.pages);
        let plan = match plan_sheets(&case.pages, &case.setup) {
            Ok(plan) => plan,
            Err(why) => {
                check_refusal(&case, &why, &context);
                refused += 1;
                continue;
            }
        };
        check_sheets(&case, &plan, &context);
        if let Some(per_sheet) = case.setup.thumbnails {
            check_thumbnails(&case, usize::from(per_sheet), &plan, &context);
            thumbnails += 1;
            continue;
        }
        for (index, page) in case.pages.iter().enumerate() {
            let sheets = sheets_of(&plan, index);
            let room = Stand::of(&case, page, sheets[0].0).room;
            let fits = page.size[0] * case.scale[0] <= room.width() + 0.01 && page.size[1] * case.scale[1] <= room.height() + 0.01;
            if case.setup.tile == Tile::Off || fits {
                assert_eq!(sheets.len(), 1, "{context}");
                check_single(&case, page, sheets[0], &context);
                if case.setup.scale == ScaleMode::Fit { fitted += 1 } else { placed += 1 }
            } else {
                check_tiles(&case, page, &sheets, &context);
                tiled += 1;
            }
        }
    }
    assert!([fitted, placed, tiled, thumbnails, refused].iter().all(|n| *n > 50), "{fitted} {placed} {tiled} {thumbnails} {refused}");
    assert!(refused < 1500, "{refused}");
}

/// The page, the tiles and the thumbnails stand right of the offset, on the paper: also where an orientation turns the
/// automatic width that was made to hold it.
#[test]
fn nothing_is_moved_off_the_paper_by_the_offset() {
    let pages = vec![page([612.0, 792.0], 0.0); 4];
    let letter = CustomPaper { width: Some(612.0), height: Some(792.0), offset: 40.0, ..Default::default() };
    let turned = CustomPaper { offset: 40.0, ..Default::default() };
    for (custom, orientation) in [(letter, Orient::Auto), (turned, Orient::Landscape)] {
        for thumbnails in [None, Some(4)] {
            let setup = SheetSetup { paper: Paper::Custom(custom.clone()), orientation, thumbnails, ..Default::default() };
            let plan = plan_sheets(&pages, &setup).unwrap();
            for sheet in &plan.sheets {
                let room = Rect { x0: 40.0, ..sheet.area };
                for cell in &sheet.cells {
                    let shown = cell.matrix.transform_rect_bbox(Rect::new(0.0, 0.0, 612.0, 792.0));
                    assert!(inside(shown, room), "{shown:?} on {:?}", sheet.size);
                }
            }
        }
    }
}

/// The strip stays blank under a page too large for the room beside it, wherever the page stands and whichever way the sheet
/// is sent, and a page that reaches into the strip is said to be cut there.
#[test]
fn a_page_too_large_for_the_paper_leaves_the_offset_blank() {
    let wide = page([612.0, 792.0], 0.0);
    for position in [Position::Center, Position::TopLeft, Position::CenterHorizontally, Position::CenterVertically] {
        for orientation in [Orient::Auto, Orient::ReversePortrait] {
            for (transverse, margins) in [(false, [0.0; 4]), (true, [0.0; 4]), (false, [9.0; 4]), (true, [9.0; 4])] {
                let custom = CustomPaper { width: Some(300.0), height: Some(400.0), offset: 40.0, gap: 12.0, transverse };
                let scale = percent(100.0, 100.0);
                let setup = SheetSetup { paper: Paper::Custom(custom), orientation, position, scale, margins, ..Default::default() };
                let case = Case { pages: vec![wide.clone()], setup, scale: [1.0; 2] };
                let plan = plan_sheets(&case.pages, &case.setup).unwrap();
                let (sheet, context) = (&plan.sheets[0], format!("{:?}", case.setup));
                let stand = Stand::of(&case, &wide, sheet);
                let shown = stand.read_rect(sheet.cells[0].clip);
                assert!(inside(shown, stand.room) && inside(stand.room, shown), "{shown:?}, not {:?}: {context}", stand.room);
            }
        }
    }
    // A little too wide for the room, which centring takes from the strip and from the right side alike.
    let custom = CustomPaper { width: Some(300.0), height: Some(400.0), offset: 40.0, ..Default::default() };
    let setup = SheetSetup { paper: Paper::Custom(custom), scale: percent(100.0, 100.0), ..Default::default() };
    let warnings = plan_sheets(&[page([270.0, 300.0], 0.0)], &setup).unwrap().warnings;
    assert!(warnings.iter().any(|warning| warning.contains("wider than the sheet; the left and right sides")), "{warnings:?}");
}

/// An offset that takes the whole width is refused by its own name, also when the edges the printer can't reach or a turned
/// sheet make it so.
#[test]
fn an_offset_without_room_is_refused() {
    let plan = |custom: CustomPaper, orientation: Orient, margins: [f64; 4], tile: Tile| {
        let setup = SheetSetup { paper: Paper::Custom(custom), orientation, margins, scale: percent(100.0, 100.0), tile, ..Default::default() };
        plan_sheets(&[page([612.0, 792.0], 0.0)], &setup).map(|plan| plan.sheets.len())
    };
    let custom = |offset: f64| CustomPaper { width: Some(500.0), height: Some(300.0), offset, ..Default::default() };
    for tile in [Tile::Off, Tile::Auto { overlap: 0.0 }, Tile::Manual] {
        assert_eq!(plan(custom(500.0), Orient::Auto, [0.0; 4], tile), Err(SheetError::Offset));
        assert_eq!(plan(custom(490.0), Orient::Auto, [0.0, 0.0, 12.0, 0.0], tile), Err(SheetError::Offset));
        assert_eq!(plan(custom(350.0), Orient::Portrait, [0.0; 4], tile), Err(SheetError::Offset));
        assert!(plan(custom(350.0), Orient::Auto, [0.0; 4], tile).is_ok());
    }
}

/// Without a known paper a page has a sheet of the size it prints at.
#[test]
fn a_scaled_page_has_a_sheet_of_its_scaled_size() {
    for (scale, size) in [(percent(50.0, 200.0), [306.0, 1584.0]), (ScaleMode::Fit, [612.0, 792.0])] {
        let plan = plan_sheets(&[page([612.0, 792.0], 0.0)], &SheetSetup { scale, ..Default::default() }).unwrap();
        assert_eq!(plan.sheets[0].size, size);
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    }
}

/// The margins of a custom size are those of the sheet as it is sent, and the gap takes what they leave of its end.
#[test]
fn the_margins_of_a_custom_size_are_the_sheets() {
    let area = |transverse: bool, gap: f64, tight: bool| {
        let custom = CustomPaper { gap, transverse, ..Default::default() };
        let setup = SheetSetup { paper: Paper::Custom(custom), margins: [10.0, 20.0, 30.0, 40.0], tight, ..Default::default() };
        let sheet = plan_sheets(&[page([612.0, 792.0], 0.0)], &setup).unwrap().sheets.remove(0);
        (sheet.size, sheet.area)
    };
    assert_eq!(area(false, 0.0, false), ([652.0, 852.0], Rect::new(10.0, 20.0, 622.0, 812.0)));
    assert_eq!(area(false, 25.0, false), ([652.0, 852.0], Rect::new(10.0, 20.0, 622.0, 812.0)));
    assert_eq!(area(false, 60.0, false), ([652.0, 872.0], Rect::new(10.0, 20.0, 622.0, 812.0)));
    assert_eq!(area(true, 0.0, false), ([832.0, 672.0], Rect::new(10.0, 20.0, 802.0, 632.0)));
    assert_eq!(area(true, 60.0, false), ([862.0, 672.0], Rect::new(10.0, 20.0, 802.0, 632.0)));
    assert_eq!(area(false, 0.0, true), ([612.0, 792.0], Rect::new(10.0, 20.0, 582.0, 752.0)));
}

/// The numbers of an A3 poster on Letter paper that share 36 points.
#[test]
fn a_poster_takes_four_sheets() {
    let mut setup =
        SheetSetup { paper: Paper::Size([612.0, 792.0]), scale: percent(100.0, 100.0), tile: Tile::Auto { overlap: 36.0 }, ..Default::default() };
    let poster = [page([841.89, 1190.55], 0.0)];
    let plan = plan_sheets(&poster, &setup).unwrap();
    let starts: Vec<Point> = plan.sheets.iter().map(|sheet| sheet.cells[0].matrix.inverse() * Point::ZERO).collect();
    assert_eq!(starts, [(0.0, 0.0), (576.0, 0.0), (0.0, 756.0), (576.0, 756.0)].map(Point::from));
    // Half the shorter side of the tile is too much, also for a page that fits.
    setup.tile = Tile::Auto { overlap: 306.0 };
    assert_eq!(plan_sheets(&poster, &setup), Err(SheetError::Overlap));
    assert_eq!(plan_sheets(&[page([100.0, 100.0], 0.0)], &setup), Err(SheetError::Overlap));
    setup.tile = Tile::Auto { overlap: 0.0 };
    setup.scale = percent(1000.0, 1000.0);
    setup.paper = Paper::Size([144.0, 252.0]);
    let Err(SheetError::Tiles(sheets)) = plan_sheets(&poster, &setup) else { panic!("a poster of thousands of sheets is refused") };
    assert_eq!(sheets, (8418.9_f64 / 144.0).ceil() * (11905.5_f64 / 252.0).ceil());
}

/// Many posters stop at the job's limit, before their sheets are made.
#[test]
fn a_job_has_a_limit_of_sheets() {
    let setup =
        SheetSetup { paper: Paper::Size([144.0, 252.0]), scale: percent(400.0, 400.0), tile: Tile::Auto { overlap: 0.0 }, ..Default::default() };
    let one = plan_sheets(&[page([612.0, 792.0], 0.0)], &setup).unwrap().sheets.len();
    let many = vec![page([612.0, 792.0], 0.0); MAX_SHEETS / one + 1];
    assert_eq!(plan_sheets(&many, &setup), Err(SheetError::Sheets));
    assert!(plan_sheets(&many[1..], &setup).is_ok());
}

/// A custom size: automatic sides hold the largest page, the offset moves it, the gap follows it, and transverse turns the
/// sheet and what is on it clockwise.
#[test]
fn a_custom_paper_is_cut_from_the_roll() {
    let pages = [page([612.0, 792.0], 0.0), page([700.0, 300.0], 0.0)];
    let plan = |custom: CustomPaper, scale: ScaleMode| {
        plan_sheets(&pages, &SheetSetup { paper: Paper::Custom(custom), scale, position: Position::TopLeft, ..Default::default() }).unwrap()
    };
    let full = percent(100.0, 100.0);
    let auto = plan(CustomPaper::default(), full);
    assert_eq!(auto.sheets[0].size, [700.0, 792.0]);
    assert!(auto.warnings.is_empty(), "{:?}", auto.warnings);
    assert_eq!(plan(CustomPaper::default(), percent(200.0, 50.0)).sheets[0].size, [1400.0, 396.0], "the size printed counts");
    let moved = plan(CustomPaper { offset: 20.0, gap: 12.0, ..Default::default() }, full);
    assert_eq!(moved.sheets[0].size, [720.0, 804.0]);
    assert!(moved.warnings.is_empty(), "an automatic width holds the offset: {:?}", moved.warnings);
    // Wherever the page stands, and fitted as well, the offset is its distance from the left.
    for scale in [full, ScaleMode::Fit] {
        let custom = CustomPaper { offset: 20.0, ..Default::default() };
        let centred = plan_sheets(&pages[1..], &SheetSetup { paper: Paper::Custom(custom), scale, ..Default::default() }).unwrap();
        assert_eq!(centred.sheets[0].cells[0].matrix * Point::ZERO, Point::new(20.0, 0.0));
        assert!(centred.warnings.is_empty(), "{:?}", centred.warnings);
    }

    let narrow = CustomPaper { width: Some(300.0), offset: 20.0, gap: 12.0, ..Default::default() };
    let cut = plan(narrow.clone(), full);
    assert_eq!(cut.sheets[0].size, [300.0, 804.0]);
    assert_eq!(cut.sheets[0].cells[0].matrix * Point::ZERO, Point::new(20.0, 0.0));
    assert!(cut.warnings[0].contains("the right side is cut off"), "{:?}", cut.warnings);

    let turned = plan(CustomPaper { transverse: true, ..narrow }, full);
    assert_eq!(turned.sheets[0].size, [804.0, 300.0]);
    let on = |p: (f64, f64)| turned.sheets[0].cells[0].matrix * Point::from(p);
    // Clockwise: the top of the page is at the right, its left side at the top.
    assert_eq!((on((0.0, 0.0)), on((0.0, 792.0)), on((100.0, 0.0))), (Point::new(792.0, 20.0), Point::new(0.0, 20.0), Point::new(792.0, 120.0)));

    let huge = SheetSetup { paper: Paper::Custom(CustomPaper::default()), scale: percent(1000.0, 1000.0), ..Default::default() };
    assert!(matches!(plan_sheets(&[page([612.0, 1500.0], 0.0)], &huge), Err(SheetError::Size(..))));
}

/// Paper of each page's own size, turned as asked: the page stays upright, or hangs, and is fitted.
#[test]
fn a_page_on_its_own_paper_is_turned_as_asked() {
    let pages = [page([612.0, 792.0], 0.0), page([400.0, 300.0], 0.0)];
    let plan = |orientation| plan_sheets(&pages, &SheetSetup { orientation, ..Default::default() }).unwrap();
    let auto = plan(Orient::Auto);
    assert_eq!([auto.sheets[0].size, auto.sheets[1].size], [[612.0, 792.0], [400.0, 300.0]]);
    assert_eq!(auto.fit, Some((1.0, 1.0)));
    let hanging = plan(Orient::ReversePortrait);
    assert_eq!(hanging.sheets[0].cells[0].matrix * Point::ZERO, Point::new(612.0, 792.0));
    let landscape = plan(Orient::Landscape);
    assert_eq!(landscape.sheets[0].size, [792.0, 612.0]);
    assert_eq!(landscape.fit, Some((612.0 / 792.0, 1.0)));
    assert!(landscape.warnings.iter().any(|w| w.contains("taller than the landscape sheet")), "{:?}", landscape.warnings);
}

/// Numbers that make no sense are refused or left out, and never put a page nowhere.
#[test]
fn hostile_numbers_are_refused() {
    for size in [[f64::NAN, 10.0], [0.0, 10.0], [f64::INFINITY, 10.0], [-5.0, 10.0]] {
        assert_eq!(plan_sheets(&[page(size, 0.0)], &SheetSetup::default()), Err(SheetError::Page));
    }
    let letter = SheetSetup { paper: Paper::Size([612.0, 792.0]), ..Default::default() };
    for overlap in [f64::NAN, -1.0, f64::INFINITY] {
        let setup = SheetSetup { scale: percent(100.0, 100.0), tile: Tile::Justified { overlap }, ..letter.clone() };
        assert_eq!(plan_sheets(&[page([5000.0; 2], 0.0)], &setup), Err(SheetError::Overlap));
    }
    for margins in [[f64::NAN; 4], [400.0, 0.0, 400.0, 0.0], [-10.0; 4]] {
        let plan = plan_sheets(&[page([612.0, 792.0], 0.0)], &SheetSetup { margins, ..letter.clone() }).unwrap();
        assert_eq!(plan.sheets[0].area, Rect::new(0.0, 0.0, 612.0, 792.0), "{margins:?}");
    }
    let stamp = SheetSetup { paper: Paper::Size([40.0, 40.0]), thumbnails: Some(25), ..Default::default() };
    assert_eq!(plan_sheets(&[page([612.0, 792.0], 0.0)], &stamp), Err(SheetError::Thumbnails(25)), "the gaps alone are wider");
    assert_eq!(plan_sheets(&[], &letter), Ok(SheetPlan::default()));
}
