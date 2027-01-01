//! Which paper a job's sheets are, what of it the printer can print on, and how the printer is told.

use designcraft_pdf::sheets::{Paper, Tile};
use serde_json::Value;

use super::super::layout::{self, PrintPaper};
use super::{PaperKey, SheetKeys};
use crate::Result;
use crate::cmd::{bad, str_param};

/// Unprintable edges in points: left, top, right, bottom.
type Margins = [f64; 4];

/// Whether the job's printer may be asked about its papers, which may take a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::cmd::print) enum Ask {
    Printer,
    Nobody,
}

/// Asks a job's printer what it makes of a paper: what to call the paper when it is refused, and the size of the sheets.
pub(super) type Printer = Box<dyn Fn(&str, [f64; 2]) -> Result<Answer>>;

/// The paper of a job.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Stock {
    pub(super) paper: Paper,
    /// What to call it.
    pub(super) name: Option<String>,
    /// Those of the paper as it is named; of a custom size, those of the sheet. `None`: not known.
    pub(super) margins: Option<Margins>,
    /// The automatic sides of a custom size hold the pages alone: the printer has no paper that holds its margins as well.
    pub(super) tight: bool,
    /// The printer's key for it, to send with the job.
    pub(super) media: Option<String>,
    /// The printer prints on this paper, by its key or by the size of the sheets; else on its own, whatever that is.
    pub(super) told: bool,
    /// See [`Answer::unlisted`].
    pub(super) unlisted: bool,
}

/// What the printer of a job makes of a paper size.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Answer {
    /// It prints on that paper. It doesn't when it can't be told: the queue has no name, or doesn't say what it has.
    pub(super) told: bool,
    /// Its key for the paper; none when it takes the paper from the size of the sheets.
    pub(super) key: Option<String>,
    /// The edges of the paper it can't print on, when it says.
    pub(super) margins: Option<Margins>,
    /// The paper isn't among those the printer lists. A job that keeps its size is refused when the printer really lacks it;
    /// one that is fitted would go on another paper.
    pub(super) unlisted: bool,
}

impl Stock {
    /// The paper `keys` name for the job `p`, `None` when it is the printer's own and there is no `printer` to ask for
    /// its size. The answer about a custom paper comes from [`tell`](Self::tell), once its size is known.
    pub(super) fn find(id: &str, p: &Value, keys: &SheetKeys, printer: Option<&Printer>) -> Result<Option<Self>> {
        match &keys.paper {
            PaperKey::Printer => Self::of_printer(id, p, keys, printer.is_some()),
            PaperKey::Named(size) => {
                let area = [size.width, size.height];
                let mut stock = Stock { paper: Paper::Size(area), name: Some(size.name.to_owned()), told: true, ..Stock::default() };
                if let Some(printer) = printer {
                    stock.tell(printer(size.name, area)?);
                }
                if let Some(given) = given_margins(id, p, area)? {
                    stock.margins = Some(given);
                }
                Ok(Some(stock))
            }
            PaperKey::Custom(custom) => {
                let margins = layout::given_margins(id, p)?;
                Ok(Some(Stock { paper: Paper::Custom(custom.clone()), name: Some("Custom".to_owned()), margins, told: true, ..Stock::default() }))
            }
        }
    }

    fn of_printer(id: &str, p: &Value, keys: &SheetKeys, may_ask: bool) -> Result<Option<Self>> {
        let named = str_param(p, "printer").is_some_and(|name| !name.trim().is_empty());
        if !may_ask && named && p.get("paperSize").is_none_or(Value::is_null) {
            return Ok(None);
        }
        if let Some(paper) = layout::paper(id, p)? {
            let margins = paper.margins.filter(|_| paper.printable().is_some());
            return Ok(Some(Stock { paper: Paper::Size([paper.width, paper.height]), name: paper.label, margins, told: true, ..Stock::default() }));
        }
        // On paper of the page's own size there would be nothing to tile.
        if keys.tile != Tile::Off {
            return Err(bad(id, "`tile` needs a paper size: name one in `paper`, or a printer that says which paper it has"));
        }
        // The size of the sheets is a guess, so the printer still fits them on its paper.
        Ok(Some(Stock::default()))
    }

    /// Takes the printer's answer about the paper.
    pub(super) fn tell(&mut self, answer: Answer) {
        self.told = answer.told;
        self.media = answer.key;
        self.unlisted = answer.unlisted;
        self.margins = self.margins.or(answer.margins);
    }
}

/// The margins `p` gives for a paper of `size`, refused when they leave nothing of it.
fn given_margins(id: &str, p: &Value, [width, height]: [f64; 2]) -> Result<Option<Margins>> {
    let margins = layout::given_margins(id, p)?;
    if margins.is_some() && (PrintPaper { width, height, label: None, margins }).printable().is_none() {
        return Err(bad(id, layout::NO_PRINTABLE));
    }
    Ok(margins)
}

/// The printer of the job `p`, asked for its papers at the first question. A paper it doesn't have, and a `media` of another
/// size, are refused.
#[cfg(unix)]
pub(super) fn printer(id: &str, p: &Value, backend: Option<craft_print::Backend>) -> Printer {
    let text = |key: &str| str_param(p, key).filter(|text| !text.trim().is_empty()).map(str::to_owned);
    let (id, queue, media) = (id.to_owned(), text("printer"), str_param(p, "media").map(str::to_owned));
    let catalog = std::cell::OnceCell::new();
    Box::new(move |name, size| {
        let (Some(queue), Some(craft_print::Backend::Cups)) = (&queue, backend) else { return Ok(Answer::default()) };
        let catalog = catalog.get_or_init(|| craft_print::cups::media_catalog(queue));
        let Some(key) = offered(&id, catalog, name, size, media.as_deref())? else { return Ok(Answer::default()) };
        let listed = catalog.sizes.iter().find(|listed| listed.key == key);
        let margins = listed.and_then(|listed| {
            let [left, bottom, right, top] = craft_print::cups::paper_margins(queue, &key, listed.width, listed.height)?;
            let paper = PrintPaper { width: listed.width, height: listed.height, label: None, margins: Some([left, top, right, bottom]) };
            paper.margins_on(size)
        });
        Ok(Answer { told: true, key: Some(key), margins, unlisted: false })
    })
}

/// The printer of the job `p`, or the system's default one, asked for its papers at the first question. craft-print picks its
/// paper of the size the first sheet has.
#[cfg(windows)]
pub(super) fn printer(_: &str, p: &Value, backend: Option<craft_print::Backend>) -> Printer {
    let named = str_param(p, "printer").filter(|name| !name.trim().is_empty()).map(str::to_owned);
    let catalog = std::cell::OnceCell::new();
    Box::new(move |_, size| {
        if backend.is_none() {
            return Ok(Answer::default());
        }
        let catalog = catalog.get_or_init(|| {
            let default = || craft_print::printer_queues().into_iter().find(|queue| queue.default).map(|queue| queue.name);
            craft_print::windows_paper_catalog(&named.clone().or_else(default)?)
        });
        Ok(answer_of(catalog.as_ref(), size))
    })
}

#[cfg(not(any(unix, windows)))]
pub(super) fn printer(_: &str, _: &Value, backend: Option<craft_print::Backend>) -> Printer {
    Box::new(move |_, _| Ok(Answer { told: backend.is_some(), ..Answer::default() }))
}

/// What a Windows printer with the papers `catalog`, `None` when its driver doesn't list them, makes of a sheet of `size`
/// points.
#[cfg(any(windows, test))]
pub(super) fn answer_of(catalog: Option<&craft_print::WindowsPaperCatalog>, size: [f64; 2]) -> Answer {
    let listed = catalog.and_then(|catalog| layout::windows_margins(catalog, size));
    Answer { told: true, key: None, margins: listed.flatten(), unlisted: listed.is_none() }
}

/// The key under which the queue with `catalog` has the paper `name` of `size` points, or `media` when the job gives it;
/// `None` when the queue lists nothing.
#[cfg(unix)]
pub(super) fn offered(
    id: &str,
    catalog: &craft_print::cups::MediaCatalog,
    name: &str,
    size: [f64; 2],
    media: Option<&str>,
) -> Result<Option<String>> {
    let same = |paper: &&craft_print::cups::MediaSize| {
        let near = |a: f64, b: f64| (a - b).abs() <= layout::SAME_PAPER;
        (near(paper.width, size[0]) && near(paper.height, size[1])) || (near(paper.width, size[1]) && near(paper.height, size[0]))
    };
    if let Some(media) = media {
        let paper = catalog.sizes.iter().find(|paper| paper.key == media);
        let paper = paper.ok_or_else(|| bad(id, "`media`: the selected printer does not advertise this paper"))?;
        return if same(&paper) { Ok(Some(media.to_owned())) } else { Err(bad(id, "`media` and `paper` name different sizes")) };
    }
    // A queue that lists nothing has been unreachable or keeps it to itself.
    if catalog.sizes.is_empty() && catalog.custom_ranges.is_empty() {
        return Ok(None);
    }
    // Several forms may share a size (borderless, small, envelope feed): the one with the paper's own name is the plain one.
    let plain = |text: &str| text.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    let named = catalog.sizes.iter().filter(same).find(|paper| [&paper.key, &paper.label].iter().any(|text| plain(text) == plain(name)));
    let key = named.or_else(|| catalog.sizes.iter().find(same)).map(|paper| paper.key.clone());
    let [width, height] = size;
    let custom = || catalog.custom_media(width, height).or_else(|| catalog.custom_media(height, width));
    key.or_else(custom).map(Some).ok_or_else(|| bad(id, format!("`paper`: the printer does not offer {name}")))
}
