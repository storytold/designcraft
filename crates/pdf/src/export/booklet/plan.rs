//! Print Booklet's plan: which page goes where on which printer spread, the sheets' geometry, and
//! what is in the way, all worked out before anything is drawn. The writer draws this plan.

use craft_pages::imposition::Binding;

use super::super::blank::BlankCheck;
use super::super::impose::{self, Face, Params, Style, creep_shift, drop_blank_sheets, impose};
use super::super::pipeline::{bleed_lr, used_bleed};
use super::super::sheets::{Placement, TOLERANCE, cut, place_on_paper};
use super::*;

/// The most impositions one booklet holds.
pub const MAX_BOOKLET_PARTS: usize = 100;
/// The widest Space Between Pages (points).
const MAX_SPACE: f64 = 14_400.0;
/// The longest side of a PDF page (points).
const MAX_SHEET_SIDE: f64 = 14_400.0;
/// The largest creep, either way, and the largest margin (points).
const MAX_CREEP: f64 = 1440.0;
const MAX_MARGIN: f64 = 1440.0;
const DEFAULT_SIGNATURE: usize = 16;

/// How pages are arranged on printer spreads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BookletKind {
    /// Folded and stapled: pages padded to a multiple of 4, outer pages together.
    #[default]
    SaddleStitch,
    /// Folded in signatures that are bound one after another.
    PerfectBound,
    /// Two pages side by side in reading order.
    TwoUpConsecutive,
    /// Three pages side by side in reading order.
    ThreeUpConsecutive,
    /// Four pages side by side in reading order.
    FourUpConsecutive,
}

impl BookletKind {
    pub const ALL: [Self; 5] = [Self::SaddleStitch, Self::PerfectBound, Self::TwoUpConsecutive, Self::ThreeUpConsecutive, Self::FourUpConsecutive];

    /// The `type` of `file.printBooklet`.
    pub fn id(self) -> &'static str {
        match self {
            Self::SaddleStitch => "saddleStitch",
            Self::PerfectBound => "perfectBound",
            Self::TwoUpConsecutive => "twoUpConsecutive",
            Self::ThreeUpConsecutive => "threeUpConsecutive",
            Self::FourUpConsecutive => "fourUpConsecutive",
        }
    }

    /// The kind with this [`Self::id`]; `twoUp` is `twoUpConsecutive`.
    pub fn parse(id: &str) -> Option<Self> {
        if id == "twoUp" { Some(Self::TwoUpConsecutive) } else { Self::ALL.into_iter().find(|k| k.id() == id) }
    }

    /// Whether the sheets are folded, so they have two faces and creep.
    fn folds(self) -> bool {
        matches!(self, Self::SaddleStitch | Self::PerfectBound)
    }

    fn style(self) -> Style {
        match self {
            Self::SaddleStitch => Style::SaddleStitch,
            Self::PerfectBound => Style::PerfectBound,
            Self::TwoUpConsecutive => Style::TwoUpConsecutive,
            Self::ThreeUpConsecutive => Style::ThreeUpConsecutive,
            Self::FourUpConsecutive => Style::FourUpConsecutive,
        }
    }
}

/// Print Booklet's options. Lengths are in points.
#[derive(Clone, Debug)]
pub struct BookletOptions {
    pub kind: BookletKind,
    /// The 0-based pages of each imposition, in order; the impositions follow each other in the
    /// output. Pages on hidden spreads are left out, and an imposition left without pages is skipped.
    /// `None`: one imposition of the whole document.
    pub parts: Option<Vec<Vec<usize>>>,
    /// The edge the booklet opens at. `None`: the document's binding.
    pub binding: Option<Binding>,
    /// Pages per signature, for [`BookletKind::PerfectBound`] only. `None`: 16.
    pub signature_size: Option<usize>,
    /// Gap between the pages of a printer spread, not used in [`BookletKind::SaddleStitch`]; a negative gap is none.
    pub space_between: f64,
    /// How far each page's objects reach past its edge into the gap, for
    /// [`BookletKind::PerfectBound`] only: up to half the gap.
    pub bleed_between: f64,
    /// What the folds of nested sheets add up to, for the folded kinds: negative moves the inner
    /// pages toward the spine, positive the outer pages away from it.
    pub creep: f64,
    /// Whether sheets with no page on either face are kept.
    pub print_blank_spreads: bool,
    /// Whether pages that print nothing ([`BlankCheck`]) are imposed.
    pub print_blank_pages: bool,
    /// Margins around the trimmed spread (top, bottom, left, right). `None`: what the marks, the
    /// bleed and creep need.
    pub margins: Option<[f64; 4]>,
    /// Paper size, turned as `landscape` says. `None`: each sheet is the spread with its margins.
    pub paper: Option<(f64, f64)>,
    /// Whether the paper lies on its long side. `None`: as each imposition's spreads do.
    pub landscape: Option<bool>,
    /// Whether spreads larger than the paper are scaled down to fit it, rather than cut off.
    pub scale_to_fit: bool,
    /// The bleed, marks, output conversion, compression, title, scope and guides of the PDF; the rest is not read.
    pub pdf: PdfOptions,
}

impl Default for BookletOptions {
    fn default() -> Self {
        Self {
            kind: BookletKind::default(),
            parts: None,
            binding: None,
            signature_size: None,
            space_between: 0.0,
            bleed_between: 0.0,
            creep: 0.0,
            print_blank_spreads: true,
            print_blank_pages: true,
            margins: None,
            paper: None,
            landscape: None,
            scale_to_fit: true,
            pdf: PdfOptions::default(),
        }
    }
}

impl BookletOptions {
    /// The gap between the pages as the kind uses it.
    fn gap(&self) -> f64 {
        if self.kind == BookletKind::SaddleStitch { 0.0 } else { self.space_between.max(0.0) }
    }

    /// Refuses values out of range and options the kind doesn't take, whatever the document.
    fn check(&self) -> std::result::Result<(), String> {
        let not_for_kind = |key: &str| Err(format!("`{key}` doesn't apply to {}", self.kind.id()));
        let bound = self.kind == BookletKind::PerfectBound;
        if self.space_between.is_nan() {
            return Err("`spaceBetween` must be a number".into());
        }
        if self.space_between > MAX_SPACE {
            return Err(format!("`spaceBetween` is at most {MAX_SPACE} pt"));
        }
        if self.creep != 0.0 && !self.kind.folds() {
            return not_for_kind("creep");
        }
        if !(-MAX_CREEP..=MAX_CREEP).contains(&self.creep) {
            return Err(format!("`creep` is between -{MAX_CREEP} and {MAX_CREEP} pt"));
        }
        if let Some(size) = self.signature_size {
            if !bound {
                return not_for_kind("signatureSize");
            }
            if !(4..=impose::MAX_SIGNATURE_SIZE).contains(&size) || !size.is_multiple_of(4) {
                return Err(format!("`signatureSize` must be a multiple of 4 from 4 to {}", impose::MAX_SIGNATURE_SIZE));
            }
        }
        if self.bleed_between != 0.0 && !bound {
            return not_for_kind("bleedBetween");
        }
        if self.bleed_between.is_nan() || self.bleed_between < 0.0 {
            return Err("`bleedBetween` must be 0 or more".into());
        }
        if self.bleed_between > self.gap() / 2.0 {
            return Err(format!("`bleedBetween` is at most half of `spaceBetween` ({} pt)", points(self.gap() / 2.0)));
        }
        if self.margins.is_some_and(|m| m.iter().any(|v| !(0.0..=MAX_MARGIN).contains(v))) {
            return Err(format!("`margins` are from 0 to {MAX_MARGIN} pt"));
        }
        if self.paper.is_some_and(|(w, h)| [w, h].iter().any(|v| !v.is_finite() || *v <= 0.0)) {
            return Err("`paper` must have a width and a height above 0".into());
        }
        if self.parts.as_ref().is_some_and(|p| p.len() > MAX_BOOKLET_PARTS) {
            return Err(format!("too many impositions (at most {MAX_BOOKLET_PARTS})"));
        }
        if self.parts.iter().flatten().map(Vec::len).sum::<usize>() > impose::MAX_IMPOSED_PAGES {
            return Err(format!("at most {} pages can be imposed at once", impose::MAX_IMPOSED_PAGES));
        }
        crate::check_output(&self.pdf.output).map_err(|e| e.to_string())
    }
}

/// How much a [`BookletConflict`] matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictLevel {
    /// The booklet can't be written.
    Error,
    /// The output loses something that was asked for.
    Warning,
    /// Something worth knowing.
    Info,
}

impl ConflictLevel {
    pub fn id(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// What a [`BookletConflict`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictCode {
    MixedPageSizes,
    NoPages,
    SpaceBelowCreep,
    BlankPagesAdded,
    BlankPagesDropped,
    CreepNeedsSheets,
    CreepClipped,
    MarksClipped,
    SpreadScaled,
    SpreadOverflow,
    OptionIgnored,
    PrinterPaper,
    /// What converting the colours means for the printer.
    Colors,
    PrintingUnavailable,
    MixedSheets,
    SheetTooLarge,
}

impl ConflictCode {
    pub fn id(self) -> &'static str {
        match self {
            Self::MixedPageSizes => "mixedPageSizes",
            Self::NoPages => "noPages",
            Self::SpaceBelowCreep => "spaceBelowCreep",
            Self::BlankPagesAdded => "blankPagesAdded",
            Self::BlankPagesDropped => "blankPagesDropped",
            Self::CreepNeedsSheets => "creepNeedsSheets",
            Self::CreepClipped => "creepClipped",
            Self::MarksClipped => "marksClipped",
            Self::SpreadScaled => "spreadScaled",
            Self::SpreadOverflow => "spreadOverflow",
            Self::OptionIgnored => "optionIgnored",
            Self::PrinterPaper => "printerPaper",
            Self::Colors => "colors",
            Self::PrintingUnavailable => "printingUnavailable",
            Self::MixedSheets => "mixedSheets",
            Self::SheetTooLarge => "sheetTooLarge",
        }
    }
}

/// Something about the plan the user should know, or that stops it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookletConflict {
    pub level: ConflictLevel,
    pub code: ConflictCode,
    pub message: String,
}

impl BookletConflict {
    pub fn error(code: ConflictCode, message: impl Into<String>) -> Self {
        Self { level: ConflictLevel::Error, code, message: message.into() }
    }
    pub fn warning(code: ConflictCode, message: impl Into<String>) -> Self {
        Self { level: ConflictLevel::Warning, code, message: message.into() }
    }
    pub fn info(code: ConflictCode, message: impl Into<String>) -> Self {
        Self { level: ConflictLevel::Info, code, message: message.into() }
    }
}

/// One imposition. Its pages have one size, and so do its sheets.
#[derive(Clone, Debug)]
pub struct BookletPart {
    /// Which of the impositions asked for it is, from 1, as messages name it.
    pub number: usize,
    /// The 0-based pages imposed, in order.
    pub pages: Vec<usize>,
    /// Folded signatures; 0 for the consecutive kinds.
    pub signatures: usize,
    /// Folded sheets, without the blank ones left out; `None` for the consecutive kinds.
    pub sheets: Option<usize>,
    pub page_size: (f64, f64),
    /// The trimmed spread, before scaling to the paper.
    pub trim: (f64, f64),
    /// Margins around the trimmed spread (top, bottom, left, right), before scaling.
    pub margins: [f64; 4],
    pub sheet_size: (f64, f64),
    /// What the spread and its margins are scaled by to fit the paper.
    pub scale: f64,
    /// The parts of the spread and its margins beyond the paper, in sheet points: outside the sheet.
    pub overflow: Vec<Rect>,
    /// From the top left corner of the trimmed spread to the sheet.
    pub(super) placement: Placement,
    /// The document bleed at the spread's outer edges (top, bottom, left, right).
    pub(super) bleed: [f64; 4],
    /// Whether the margins are too small for what is drawn in them, so it is clipped to them.
    pub(super) clipped: bool,
    /// The gap between pages, as the kind uses it.
    gap: f64,
}

impl BookletPart {
    /// The left edge of cell `cell` moved by `shift`, from the trimmed spread's left edge.
    pub(super) fn cell_x(&self, cell: usize, shift: f64) -> f64 {
        cell as f64 * (self.page_size.0 + self.gap) + shift
    }
}

/// One printed side.
#[derive(Clone, Debug)]
pub struct BookletSpread {
    /// The index of its [`BookletPart`] in [`BookletPlan::parts`].
    pub part: usize,
    /// The signature within the part, and the sheet within the signature, from 0 at the outermost.
    pub signature: usize,
    pub sheet: usize,
    /// `None` for the consecutive kinds, which have no folded sheets.
    pub face: Option<Face>,
    /// The 0-based document pages from left to right; `None` is a blank cell.
    pub cells: Vec<Option<usize>>,
    /// How far creep moves each cell to the right, before scaling.
    pub shifts: Vec<f64>,
    /// Each cell's page area on the sheet, in points.
    pub rects: Vec<Rect>,
    /// What is drawn of each page within its rectangle in `rects`: all of it, unless creep moves it
    /// past the fold or past margins that are too small, where it is cut. Without the bleed, and
    /// also where it lies beyond the paper. `None` for a blank cell.
    pub visible: Vec<Option<Rect>>,
}

/// The printer spreads of a booklet in printing order.
#[derive(Clone, Debug, Default)]
pub struct BookletPlan {
    pub parts: Vec<BookletPart>,
    pub spreads: Vec<BookletSpread>,
    pub conflicts: Vec<BookletConflict>,
    /// How many pages asked for are on hidden spreads and so left out, over all parts.
    pub skipped_hidden: usize,
}

impl BookletPlan {
    /// Why the booklet can't be written, if it can't.
    pub fn refusal(&self) -> Option<&BookletConflict> {
        self.conflicts.iter().find(|c| c.level == ConflictLevel::Error)
    }
}

/// Plans the booklet `opts` asks for. An option out of range or a page that doesn't exist is an
/// error; what the document itself stands in the way of is a [`ConflictLevel::Error`] conflict of
/// the plan, which then lacks that part. A part whose pages are all hidden, or blank and not printed,
/// is skipped; only a booklet left without parts is refused for that.
pub fn plan_booklet(doc: &Document, cache: &Cache, opts: &BookletOptions) -> Result<BookletPlan> {
    opts.check().map_err(PdfError::Unsupported)?;
    let mut plan = BookletPlan::default();
    if opts.kind == BookletKind::SaddleStitch && opts.space_between > 0.0 {
        plan.conflicts.push(BookletConflict::warning(ConflictCode::OptionIgnored, "`spaceBetween` has no effect on saddleStitch"));
    }
    let doc = &*opts.pdf.scope.document(doc);
    let mut doc_pages = Pages::new(doc);
    let visible: Vec<(Vec<usize>, usize)> = match &opts.parts {
        Some(parts) => parts.iter().map(|pages| doc.visible_pages(Some(pages))).collect(),
        None => vec![doc.visible_pages(None)],
    };
    plan.skipped_hidden = visible.iter().map(|(_, hidden)| hidden).sum();
    let parts: Vec<Vec<usize>> = visible.into_iter().map(|(pages, _)| pages).collect();
    if !opts.print_blank_pages {
        doc_pages.find_blank(cache, opts, parts.iter().flatten().copied());
    }
    for (i, pages) in parts.iter().enumerate().filter(|(_, pages)| !pages.is_empty()) {
        let mut found = Vec::new();
        if let Some((part, spreads)) = plan_part(&doc_pages, opts, pages, (i + 1, plan.parts.len()), &mut found)? {
            plan.parts.push(part);
            plan.spreads.extend(spreads);
        }
        for mut conflict in found {
            if parts.len() > 1 {
                conflict.message = format!("part {}: {}", i + 1, conflict.message);
            }
            plan.conflicts.push(conflict);
        }
    }
    if plan.parts.is_empty() && plan.refusal().is_none() {
        let blank = plan.conflicts.iter().any(|c| c.code == ConflictCode::BlankPagesDropped);
        let why = match (blank, plan.skipped_hidden > 0) {
            (false, false) => "no pages to impose",
            (false, true) => "every page of the range is on a hidden spread",
            (true, false) => "every page of the range is blank",
            (true, true) => "every page of the range is blank or on a hidden spread",
        };
        plan.conflicts.push(BookletConflict::error(ConflictCode::NoPages, why));
    }
    Ok(plan)
}

/// The document's pages by position.
struct Pages<'a> {
    doc: &'a Document,
    /// Spread and page within it, of every page.
    locations: Vec<(usize, usize)>,
    /// The pages to leave out because they print nothing.
    blank: std::collections::HashSet<usize>,
}

impl<'a> Pages<'a> {
    fn new(doc: &'a Document) -> Self {
        let locations = doc.spreads.iter().enumerate().flat_map(|(si, sp)| (0..sp.pages.len()).map(move |pi| (si, pi))).collect();
        Self { doc, locations, blank: Default::default() }
    }

    fn get(&self, abs: usize) -> Option<&'a designcraft_doc::Page> {
        let &(si, pi) = self.locations.get(abs)?;
        self.doc.spreads.get(si)?.pages.get(pi)
    }

    /// Fills in [`Self::blank`] for the pages `asked`. A page's cell isn't known before the blank
    /// pages are out, so each is tried with an area that holds what any cell would draw of it
    /// ([`cell_area`]): its bleed and the bleed between pages on both sides.
    fn find_blank(&mut self, cache: &Cache, opts: &BookletOptions, asked: impl Iterator<Item = usize>) {
        let mut check = BlankCheck::new(self.doc, cache);
        let [top, bottom, inside, outside] = used_bleed(self.doc, &opts.pdf);
        let side = inside.max(outside).max(opts.bleed_between);
        let asked: std::collections::BTreeSet<usize> = asked.collect();
        for abs in asked {
            let (Some(page), Some(&(si, _))) = (self.get(abs), self.locations.get(abs)) else { continue };
            let trim = page.bounds();
            let widest = Rect::new(trim.x0 - side, trim.y0 - top, trim.x1 + side, trim.y1 + bottom);
            if check.is_blank(si, widest, &[trim]) {
                self.blank.insert(abs);
            }
        }
    }
}

/// The imposition of `asked`, the part asked for as `number`, at `index` in the plan; `None` when no
/// page of it is left or `found` says why it can't be planned.
fn plan_part(
    doc_pages: &Pages<'_>,
    opts: &BookletOptions,
    asked: &[usize],
    (number, index): (usize, usize),
    found: &mut Vec<BookletConflict>,
) -> Result<Option<(BookletPart, Vec<BookletSpread>)>> {
    if let Some(bad) = asked.iter().find(|abs| doc_pages.get(**abs).is_none()) {
        return Err(PdfError::BadPage(bad.saturating_add(1)));
    }
    let Some((pages, page_size)) = pages_of_one_size(doc_pages, asked, found) else { return Ok(None) };
    let doc = doc_pages.doc;
    let binding = opts.binding.unwrap_or(if doc.settings.right_to_left_binding { Binding::Right } else { Binding::Left });
    let signature_size = opts.signature_size.unwrap_or(DEFAULT_SIGNATURE);
    let params = Params::new(opts.kind.style()).binding(binding).signature_size(signature_size);
    let imposed = impose(pages.len(), &params).map_err(|e| PdfError::Unsupported(e.to_string()))?;
    // Signatures, and the sheets in each, blank ones included.
    let (signatures, nested) = match opts.kind {
        BookletKind::SaddleStitch => (1, pages.len().div_ceil(4)),
        BookletKind::PerfectBound => (pages.len().div_ceil(signature_size), signature_size / 4),
        _ => (0, 0),
    };
    let gap = opts.gap();
    let Some(creep) = creep_of(opts, nested, gap, page_size.0, found) else { return Ok(None) };
    if opts.kind == BookletKind::PerfectBound {
        match signatures * signature_size - pages.len() {
            0 => {}
            1 => found.push(BookletConflict::info(ConflictCode::BlankPagesAdded, "1 blank page completes the last signature")),
            n => found.push(BookletConflict::info(ConflictCode::BlankPagesAdded, format!("{n} blank pages complete the last signature"))),
        }
    }
    let imposed = if opts.print_blank_spreads { imposed } else { drop_blank_sheets(imposed) };

    let across = opts.kind.style().pages_per_spread() as f64;
    let trim = (across * page_size.0 + (across - 1.0) * gap, page_size.1);
    let bleed = outer_bleed(doc_pages, opts, &pages, &imposed);
    let (margins, clipped) = margins_of(opts, bleed, creep, found)?;
    let content = (trim.0 + margins[2] + margins[3], trim.1 + margins[0] + margins[1]);
    let (on_paper, overflow) = lay_on_paper(opts, trim, content, found);
    if on_paper.sheet.0.max(on_paper.sheet.1) > MAX_SHEET_SIDE {
        let message = "the sheet with its bleed and marks is larger than 200 in";
        found.push(BookletConflict::error(ConflictCode::SheetTooLarge, message));
        return Ok(None);
    }
    let scale = on_paper.scale;
    let part = BookletPart {
        number,
        signatures,
        sheets: opts.kind.folds().then_some(imposed.len() / 2),
        page_size,
        trim,
        margins,
        sheet_size: on_paper.sheet,
        scale,
        overflow,
        placement: Placement { at: on_paper.at + Vec2::new(margins[2] * scale, margins[0] * scale), ..on_paper },
        bleed,
        clipped,
        gap,
        pages,
    };
    let spreads = imposed.into_iter().map(|spread| place_spread(opts, &part, index, spread, creep, nested)).collect::<Result<_>>()?;
    Ok(Some((part, spreads)))
}

/// The pages of `asked` to impose, without the blank ones when they aren't printed, and their size;
/// `None` when none is left or they differ in size.
fn pages_of_one_size(doc_pages: &Pages<'_>, asked: &[usize], found: &mut Vec<BookletConflict>) -> Option<(Vec<usize>, (f64, f64))> {
    let pages: Vec<usize> = asked.iter().copied().filter(|abs| !doc_pages.blank.contains(abs)).collect();
    match asked.len() - pages.len() {
        0 => {}
        1 => found.push(BookletConflict::info(ConflictCode::BlankPagesDropped, "1 blank page was left out")),
        n => found.push(BookletConflict::info(ConflictCode::BlankPagesDropped, format!("{n} blank pages were left out"))),
    }
    let mut sizes = pages.iter().filter_map(|&abs| doc_pages.get(abs).map(|p| (abs, (p.width, p.height))));
    let (first, size) = sizes.next()?;
    let same = |a: f64, b: f64| (a - b).abs() <= TOLERANCE;
    let Some((abs, other)) = sizes.find(|(_, s)| !same(s.0, size.0) || !same(s.1, size.1)) else { return Some((pages, size)) };
    let whole = |v: f64| format!("{v:.0}");
    // Sizes that differ by less than a point are told apart by their fractions.
    let alike = whole(size.0) == whole(other.0) && whole(size.1) == whole(other.1);
    let named = |abs: usize, (w, h): (f64, f64)| {
        let (w, h) = if alike { (points(w), points(h)) } else { (whole(w), whole(h)) };
        format!("page {} is {w} x {h} pt", doc_pages.doc.page_name(abs))
    };
    let message = format!("pages must be one size; {} and {}", named(first, size), named(abs, other));
    found.push(BookletConflict::error(ConflictCode::MixedPageSizes, message));
    None
}

/// The creep that takes effect in signatures of `nested` sheets: none in a single sheet. `None`
/// when perfect-bound pages would meet across the gap, or saddle-stitched ones move past the fold
/// altogether.
fn creep_of(opts: &BookletOptions, nested: usize, gap: f64, page_width: f64, found: &mut Vec<BookletConflict>) -> Option<f64> {
    if opts.creep == 0.0 {
        return Some(0.0);
    }
    if nested < 2 {
        found.push(BookletConflict::info(ConflictCode::CreepNeedsSheets, "creep needs two or more sheets"));
        return Some(0.0);
    }
    if opts.kind == BookletKind::PerfectBound && gap < -opts.creep {
        let least = points(-opts.creep);
        let message = format!("with negative `creep` on perfectBound, `spaceBetween` must be at least {least} pt");
        found.push(BookletConflict::error(ConflictCode::SpaceBelowCreep, message));
        return None;
    }
    if opts.kind == BookletKind::SaddleStitch && -opts.creep / 2.0 >= page_width {
        let most = points(2.0 * page_width);
        let message = format!("negative `creep` must be less than {most} pt, or the innermost pages move past the fold");
        found.push(BookletConflict::error(ConflictCode::SpaceBelowCreep, message));
        return None;
    }
    Some(opts.creep)
}

/// The document bleed at the outer edges (top, bottom, left, right) of a part's spreads: the widest
/// of them all, so that its sheets have one size.
fn outer_bleed(doc_pages: &Pages<'_>, opts: &BookletOptions, pages: &[usize], imposed: &[impose::Spread]) -> [f64; 4] {
    let bleed = used_bleed(doc_pages.doc, &opts.pdf);
    let sides = |cell: Option<&Option<usize>>| {
        let page = cell.copied().flatten().and_then(|p| pages.get(p)).and_then(|&abs| doc_pages.get(abs));
        page.map_or((0.0, 0.0), |page| bleed_lr(page.side, bleed))
    };
    let (mut left, mut right) = (0.0f64, 0.0f64);
    for spread in imposed {
        left = left.max(sides(spread.cells.first()).0);
        right = right.max(sides(spread.cells.last()).1);
    }
    [bleed[0], bleed[1], left, right]
}

/// The margins around the trimmed spread, given or automatic, and whether they cut off some of the
/// marks, the bleed or the pages creep moves outward.
fn margins_of(opts: &BookletOptions, bleed: [f64; 4], creep: f64, found: &mut Vec<BookletConflict>) -> Result<([f64; 4], bool)> {
    let extent = crate::marks::print_margins(&opts.pdf.marks, bleed, None);
    if extent.iter().any(|v| !(0.0..=MAX_MARGIN).contains(v)) {
        return Err(PdfError::Unsupported(format!("the marks and bleed need margins of more than {MAX_MARGIN} pt")));
    }
    // Positive creep moves the outermost sheet's pages, with their bleed, this far out of the trimmed
    // spread. The marks stay where they are, so those pages may lie under them.
    let outward = creep.max(0.0) / 2.0;
    let pages = [bleed[0], bleed[1], bleed[2] + outward, bleed[3] + outward];
    let Some(margins) = opts.margins else {
        return Ok((std::array::from_fn(|side| extent[side].max(pages[side])), false));
    };
    let mut clipped = false;
    let edges = [("at the top", false), ("at the bottom", false), ("on the left", true), ("on the right", true)];
    for (((side, moves), margin), (extent, pages)) in edges.into_iter().zip(margins).zip(extent.into_iter().zip(pages)) {
        let mut cut_off = |code, what: &str, by: f64| {
            clipped = true;
            found.push(BookletConflict::warning(code, format!("{what} are clipped {side} by {} pt", points(by))));
        };
        if margin + TOLERANCE < extent {
            cut_off(ConflictCode::MarksClipped, "marks and bleed", extent - margin);
        }
        if moves && outward > 0.0 && margin + TOLERANCE < pages {
            cut_off(ConflictCode::CreepClipped, "pages moved outward by creep", pages - margin);
        }
    }
    Ok((margins, clipped))
}

/// Where `content`, a spread trimmed to `trim` with its margins, goes on the paper, and what of it
/// lies beyond the paper.
fn lay_on_paper(opts: &BookletOptions, trim: (f64, f64), content: (f64, f64), found: &mut Vec<BookletConflict>) -> (Placement, Vec<Rect>) {
    let paper = opts.paper.map(|(w, h)| {
        let (short, long) = (w.min(h), w.max(h));
        if opts.landscape.unwrap_or(trim.0 > trim.1) { (long, short) } else { (short, long) }
    });
    let placed = place_on_paper(content, paper, opts.scale_to_fit);
    if placed.scale < 1.0 {
        let percent = (placed.scale * 1000.0).floor() / 10.0;
        found.push(BookletConflict::info(ConflictCode::SpreadScaled, format!("printer spreads are scaled to {percent}% to fit the paper")));
    }
    let area = placed.matrix().transform_rect_bbox(Rect::new(0.0, 0.0, content.0, content.1));
    let overflow = cut(&[area], Rect::new(0.0, 0.0, placed.sheet.0, placed.sheet.1));
    if !overflow.is_empty() {
        let message = "printer spreads are larger than the paper: what is beyond it is cut off";
        found.push(BookletConflict::warning(ConflictCode::SpreadOverflow, message));
    }
    (placed, overflow)
}

/// `spread` of part `index`, its cells moved by creep and placed on the sheet.
fn place_spread(opts: &BookletOptions, part: &BookletPart, index: usize, spread: impose::Spread, creep: f64, nested: usize) -> Result<BookletSpread> {
    let shifts = if spread.face.is_some() {
        let toward = creep_shift(creep, nested, spread.sheet).map_err(|e| PdfError::Unsupported(e.to_string()))?;
        vec![toward, 0.0 - toward]
    } else {
        vec![0.0; spread.cells.len()]
    };
    let matrix = part.placement.matrix();
    let (width, height) = part.page_size;
    let rect = |(cell, &shift): (usize, &f64)| {
        let x = part.cell_x(cell, shift);
        matrix.transform_rect_bbox(Rect::new(x, 0.0, x + width, height))
    };
    let cut = spine_reach(opts, part, &shifts).min(0.0);
    let visible = |(cell, page): (usize, &Option<usize>)| {
        page.as_ref()?;
        let x = part.cell_x(cell, shifts.get(cell).copied().unwrap_or(0.0));
        let left = if cell == 0 { x } else { x - cut };
        let right = if cell + 1 == spread.cells.len() { x + width } else { x + width + cut };
        // The writer clips to margins that are too small for what lies in them.
        let (least, most) = if part.clipped { (-part.margins[2], part.trim.0 + part.margins[3]) } else { (f64::NEG_INFINITY, f64::INFINITY) };
        let (left, right) = (left.max(least).min(most), right.max(least).min(most));
        Some(matrix.transform_rect_bbox(Rect::new(left, 0.0, right, height)))
    };
    Ok(BookletSpread {
        part: index,
        signature: spread.signature,
        sheet: spread.sheet,
        face: spread.face,
        cells: spread.cells.iter().map(|cell| cell.and_then(|p| part.pages.get(p).copied())).collect(),
        rects: shifts.iter().enumerate().map(rect).collect(),
        visible: spread.cells.iter().enumerate().map(visible).collect(),
        shifts,
    })
}

/// How far past its edge at the spine a page moved by `shifts` is drawn: the bleed between pages, but
/// at most to the middle of the gap. Negative when the page itself is cut there.
fn spine_reach(opts: &BookletOptions, part: &BookletPart, shifts: &[f64]) -> f64 {
    // The left cell of a folded sheet moves right toward the spine.
    let toward = shifts.first().copied().unwrap_or(0.0);
    opts.bleed_between.min(part.gap / 2.0 - toward)
}

/// `v` with at most two decimals, for messages.
fn points(v: f64) -> String {
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// What cell `cell` of `spread` draws of its page at `(si, pi)`, in the coordinates of the page's
/// document spread: the page; the document bleed above, below and at the printer spread's outer
/// edges; and at the spine as far as the bleed between pages, with whatever the document spread has
/// there (the facing page's edge too), but never past the middle of the gap. So pages that creep
/// moves toward each other each stop at the fold.
pub(super) fn cell_area(
    doc: &Document,
    opts: &BookletOptions,
    part: &BookletPart,
    spread: &BookletSpread,
    cell: usize,
    (si, pi): (usize, usize),
) -> Option<Rect> {
    let page = doc.spreads.get(si)?.pages.get(pi)?;
    let bleed = used_bleed(doc, &opts.pdf);
    let (outer_left, outer_right) = bleed_lr(page.side, bleed);
    let spine = spine_reach(opts, part, &spread.shifts);
    let left = if cell == 0 { outer_left } else { spine };
    let right = if cell + 1 == spread.cells.len() { outer_right } else { spine };
    let trim = page.bounds();
    Some(Rect::new(trim.x0 - left, trim.y0 - bleed[0], trim.x1 + right, trim.y1 + bleed[1]))
}
