//! A job's pages on its sheets: the same plan for `file.print`, which draws it, and `file.printLayout`, which lists it.

use designcraft_doc::{Document, RulerOrigin, SpreadRef};
use designcraft_geom::Rect;
use designcraft_pdf::sheets::{PageBox, Paper, SheetPlan, TOLERANCE, plan_sheets};
use designcraft_pdf::{PageSheet, PdfOptions, page_sheets};
use serde_json::{Value, json};

use super::super::layout::extent;
use super::super::separation::Film;
use super::stock::{Answer, Printer, Stock, printer};
use super::{Ask, PaperKey, SheetKeys};
use crate::Result;
use crate::cmd::bad;

/// Said of a job that keeps its size on paper whose margins nobody knows. A fitted one is left to the printer to fit.
pub const MARGINS_UNKNOWN: &str = "The printer's margins are not known: what of the page lies on them will be missing";
/// Said of a job that keeps its size when nobody knows the paper either.
pub(in crate::cmd::print) const SHEETS_AS_PAGES: &str =
    "The paper size is not known: the sheets have the size of the pages, and what the printer's paper doesn't hold will be missing";
const TILES_ON_BOTH_SIDES: &str = "Tiles are printed on both sides of the paper: turn two-sided printing off to join them";

/// How often a custom size with automatic sides is made larger for the margins the printer has on it.
const GROWTHS: usize = 4;

/// The sheets a job's pages go on, before its pages are known.
pub(in crate::cmd::print) struct Sheets<'a> {
    id: &'a str,
    keys: &'a SheetKeys,
    stock: Stock,
    /// Who says whether there is paper of a custom size, and which margins it has; `None`: nobody may be asked.
    printer: Option<Printer>,
}

/// One job laid out: its pages, what of each goes into the plan, and the plan.
pub(in crate::cmd::print) struct Laid {
    pub(in crate::cmd::print) pages: Vec<PageSheet>,
    pub(in crate::cmd::print) boxes: Vec<PageBox>,
    pub(in crate::cmd::print) plan: SheetPlan,
    /// The paper as the printer has it, where it was asked.
    stock: Stock,
}

impl Laid {
    /// Whether the edges the printer can't print on are known.
    pub(in crate::cmd::print) fn margins_known(&self) -> bool {
        self.stock.margins.is_some()
    }
}

impl<'a> Sheets<'a> {
    /// The sheets command `id` puts the job `p` on. `None`: the job is the PDF of its pages, or its sheets depend on a printer
    /// nobody may ask.
    pub(in crate::cmd::print) fn find(
        id: &'a str,
        p: &Value,
        keys: &'a SheetKeys,
        ask: Ask,
        backend: Option<craft_print::Backend>,
    ) -> Result<Option<Self>> {
        if !keys.active() {
            return Ok(None);
        }
        Self::of_printer(id, p, keys, (ask == Ask::Printer).then(|| printer(id, p, backend)))
    }

    /// The sheets of the job `p` whose paper `printer` is asked about.
    pub(super) fn of_printer(id: &'a str, p: &Value, keys: &'a SheetKeys, printer: Option<Printer>) -> Result<Option<Self>> {
        Ok(Stock::find(id, p, keys, printer.as_ref())?.map(|stock| Self { id, keys, stock, printer }))
    }

    /// The pages `opts` exports of `doc`, turned over as `film` says, on their sheets, with what to know of them.
    /// `printed` are the pages the PDF has, by their place among the exported ones, when it isn't one each: a page has as many
    /// plates as inks.
    pub(in crate::cmd::print) fn lay_out(&self, doc: &Document, opts: &PdfOptions, film: Film, printed: Option<&[usize]>) -> Result<Laid> {
        let mut pages = page_sheets(doc, opts).map_err(|e| bad(self.id, e.to_string()))?;
        if let Some(printed) = printed {
            pages = printed.iter().filter_map(|&page| pages.get(page).cloned()).collect();
        }
        let boxes: Vec<PageBox> = pages.iter().map(|page| self.page_box(doc, page, film)).collect();
        let (stock, mut plan) = self.on_paper(&|stock: &Stock| {
            let mut setup = self.keys.setup(doc.settings.right_to_left_binding);
            setup.paper = stock.paper.clone();
            setup.margins = stock.margins.unwrap_or_default();
            setup.tight = stock.tight;
            plan_sheets(&boxes, &setup).map_err(|e| bad(self.id, e.to_string()))
        })?;
        if !self.keys.fitted() && stock.margins.is_none() {
            let unknown = if stock.paper == Paper::Page { SHEETS_AS_PAGES } else { MARGINS_UNKNOWN };
            plan.warnings.push(unknown.to_owned());
        }
        if self.keys.two_sided && plan.sheets.iter().any(|sheet| sheet.grid.is_some()) {
            plan.warnings.push(TILES_ON_BOTH_SIDES.to_owned());
        }
        Ok(Laid { pages, boxes, plan, stock })
    }

    /// On how many sides of paper each page `opts` exports of `doc` goes; `None` when they can't go on paper.
    pub(in crate::cmd::print) fn sides(&self, doc: &Document, opts: &PdfOptions, film: Film) -> Option<Vec<usize>> {
        let laid = self.lay_out(doc, opts, film, None).ok()?;
        let mut sides = vec![0; laid.pages.len()];
        for cell in laid.plan.sheets.iter().flat_map(|sheet| &sheet.cells) {
            if let Some(sides) = sides.get_mut(cell.page) {
                *sides += 1;
            }
        }
        Some(sides)
    }

    /// The sheets `plan` makes of the job's paper, and that paper with the printer's answer about it. The printer can be asked
    /// about a custom size only once the sheets are planned, so they are planned again with the margins it has on that size.
    /// Automatic sides then grow by them, which is another size: the margins only ever widen, and after [`GROWTHS`] sizes, or
    /// when the printer lacks the larger one, the sides hold the pages alone.
    fn on_paper(&self, plan: &dyn Fn(&Stock) -> Result<SheetPlan>) -> Result<(Stock, SheetPlan)> {
        let mut stock = self.stock.clone();
        let sheets = plan(&stock)?;
        let (Some(printer), Paper::Custom(custom)) = (&self.printer, &self.stock.paper) else { return Ok((stock, sheets)) };
        let ask = |sheets: &SheetPlan| {
            let [width, height] = sheets.sheets.first().map(|sheet| sheet.size).unwrap_or_default();
            printer(&format!("a custom paper of {width:.1} × {height:.1} pt"), [width, height])
        };
        stock.tell(ask(&sheets)?);
        // Margins the job gives were there from the start.
        if self.stock.margins.is_some() || stock.margins.is_none() {
            return Ok((stock, sheets));
        }
        if custom.width.is_none() || custom.height.is_none() {
            let mut grown = stock.clone();
            for _ in 0..GROWTHS {
                let Ok(sheets) = plan(&grown) else { break };
                let Some(answer) = ask(&sheets).ok().filter(|answer| !answer.unlisted) else { break };
                let held = grown.margins.unwrap_or_default();
                let widest = |edges: [f64; 4]| -> [f64; 4] { std::array::from_fn(|edge| edges[edge].max(held[edge])) };
                match answer.margins.map(widest) {
                    Some(wider) if (0..4).any(|edge| wider[edge] > held[edge] + TOLERANCE) => grown.margins = Some(wider),
                    margins => {
                        grown.margins = None;
                        grown.tell(Answer { margins: margins.map(|_| held), ..answer });
                        return Ok((grown, sheets));
                    }
                }
            }
            stock.tight = true;
        }
        let sheets = plan(&stock)?;
        Ok((stock, sheets))
    }

    /// Whether the number of sheets is known: over how many a page is tiled depends on what the printer reaches of each.
    pub(in crate::cmd::print) fn count_known(&self) -> bool {
        !self.keys.tiled() || self.stock.margins.is_some()
    }

    fn page_box(&self, doc: &Document, page: &PageSheet, film: Film) -> PageBox {
        let corner = page.media.origin().to_vec2();
        PageBox {
            size: [page.media.width(), page.media.height()],
            trim: page.trim - corner,
            printed: extent(page) - corner,
            flip: [film.horizontal, film.vertical],
            zero: self.keys.zero.unwrap_or_else(|| tile_zero_point(doc, page.spread, page.trim)),
        }
    }

    /// What to call the paper.
    pub(in crate::cmd::print) fn paper_name(&self) -> Option<&str> {
        self.stock.name.as_deref()
    }

    /// Where the size of the sheets comes from: `paper`, the printer, or the pages.
    pub(in crate::cmd::print) fn source(&self) -> &'static str {
        match (&self.keys.paper, &self.stock.paper) {
            (PaperKey::Named(_) | PaperKey::Custom(_), _) => "paper",
            (PaperKey::Printer, Paper::Page) => "document",
            (PaperKey::Printer, _) => "printer",
        }
    }

    /// The custom size's settings, `None` for another paper.
    pub(in crate::cmd::print) fn custom(&self) -> Value {
        match &self.stock.paper {
            Paper::Custom(custom) => json!({
                "maxWidth": designcraft_pdf::sheets::MAX_SHEET_SIDE,
                "maxHeight": designcraft_pdf::sheets::MAX_SHEET_SIDE,
                "offset": custom.offset,
                "gap": custom.gap,
                "transverse": custom.transverse,
            }),
            Paper::Page | Paper::Size(_) => Value::Null,
        }
    }
}

/// Where the tile of Tile › Manual starts when the job doesn't say: the zero point of the rulers over spread `spread`, from
/// the corner of `trim`, the page or the whole spread that prints. Beside a page printed by itself, a zero point on another
/// page of the spread counts from that page's corner, so every page shows the same part.
pub fn tile_zero_point(doc: &Document, spread: usize, trim: Rect) -> [f64; 2] {
    let at = SpreadRef::Doc(spread);
    // Just inside, as two pages share an edge.
    let Some(zero) = doc.ruler_origin(at, trim.x0 + 0.01) else { return [0.0; 2] };
    let holds = |r: &Rect| r.x0 <= zero.x && zero.x < r.x1;
    let mut left = trim.x0;
    if doc.settings.ruler_origin != RulerOrigin::Page && !holds(&trim) {
        let pages = doc.spreads.get(spread).into_iter().flat_map(|spread| &spread.pages);
        left = pages.map(|page| page.bounds()).find(holds).map_or(left, |page| page.x0);
    }
    [zero.x - left, zero.y - trim.y0]
}

/// What a job's sheets were made of, for `file.print`'s result.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::cmd::print) struct Made {
    pub(in crate::cmd::print) sheets: usize,
    /// `{name, width, height, orientation}` of the first sheet.
    pub(in crate::cmd::print) paper: Value,
}

#[cfg(not(target_arch = "wasm32"))]
impl Sheets<'_> {
    /// Puts the pages of `pdf`, exported with `opts`, on their sheets, and asks for the paper in `job`, whose scaling keeps the
    /// size of the sheets unless they are for the printer to fit. `printed` as in [`lay_out`](Self::lay_out).
    pub(in crate::cmd::print) fn make(
        &self,
        (doc, opts, film): (&Document, &PdfOptions, Film),
        printed: Option<&[usize]>,
        pdf: &mut designcraft_pdf::ExportReport,
        job: &mut craft_print::Job,
    ) -> Result<Made> {
        let laid = self.lay_out(doc, opts, film, printed)?;
        let stock = laid.stock;
        let [width, height] = laid.plan.sheets.first().map(|sheet| sheet.size).unwrap_or_default();
        let bytes = std::mem::take(&mut pdf.bytes);
        pdf.bytes = designcraft_pdf::sheets::export_sheets(bytes, &laid.boxes, &laid.plan, &job.title).map_err(|e| bad(self.id, e.to_string()))?;
        if laid.plan.warnings.iter().any(|warning| warning == TILES_ON_BOTH_SIDES) {
            pdf.of_settings.push(TILES_ON_BOTH_SIDES.to_owned());
        }
        pdf.warnings.extend(laid.plan.warnings);
        if !stock.told
            && let Some(name) = &stock.name
        {
            pdf.warnings.push(format!("this printer queue can't be told the paper per job; the sheet is {name} and the queue's own paper is used"));
        }
        // Fitted pages leave the margins blank once these are known, and shrinking the sheet as well would leave a second margin.
        // While they aren't, the printer fits the sheet, but not on whatever paper it has when it may lack this one.
        let fitted_here = stock.told && (stock.margins.is_some() || stock.unlisted);
        if stock.unlisted && stock.margins.is_none() && self.keys.fitted() {
            pdf.warnings.push(MARGINS_UNKNOWN.to_owned());
        }
        job.scaling = if self.keys.fitted() && !fitted_here { craft_print::Scaling::ShrinkToFit } else { craft_print::Scaling::Exact };
        if let Some(media) = stock.media
            && !job.options.iter().any(|(key, _)| key == "media")
        {
            job.options.push(("media".into(), media));
        }
        let paper = json!({
            "name": self.stock.name,
            "width": width,
            "height": height,
            "orientation": if width > height { "landscape" } else { "portrait" },
        });
        Ok(Made { sheets: laid.plan.sheets.len(), paper })
    }
}
