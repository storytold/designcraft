//! A preflight report as a text or PDF file. [`Report`] holds what it says and [`Report::text`]
//! and [`Report::pdf`] lay the same lines out, so a book's report reads like a document's.

use std::collections::BTreeSet;

use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Align, CharAttrs, Document, Leading, ParaAttrs, ParaFormat, ParagraphStyle, SpreadRef, is_story_marker, page::Margins};
use designcraft_fonts::FontDb;
use serde_json::json;

use super::info::{self, Category};
use super::{Issue, Layers, Resolved, Scope};
use crate::presets::Source;
use crate::{EngineError, Result};

/// The most pages a PDF report has.
const MAX_PAGES: usize = 2000;
/// A4, in points.
const PAGE: (f64, f64) = (595.276, 841.89);
const MARGIN: f64 = 56.0;
/// The bundled sans serif family the PDF is set in.
const FAMILY: &str = "Source Sans 3";

/// The files a report is written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Pdf,
}

impl Format {
    /// The file extension, which is also the format's name in parameters.
    pub fn id(self) -> &'static str {
        match self {
            Format::Text => "txt",
            Format::Pdf => "pdf",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [Format::Text, Format::Pdf].into_iter().find(|f| f.id() == id)
    }
}

/// What a report says, in English.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub title: String,
    /// What was checked, and how: a name and its value.
    pub facts: Vec<(String, String)>,
    pub statistics: Vec<(String, String)>,
    pub parts: Vec<Part>,
}

/// One document of a report.
#[derive(Clone, Debug, Default)]
pub struct Part {
    /// The document's name, in a report about several.
    pub heading: Option<String>,
    /// More about it, such as its own profile, or why it was not checked.
    pub facts: Vec<(String, String)>,
    /// Its issues, `None` when it was not checked.
    pub found: Option<Found>,
}

/// The issues of a document and where each one is.
#[derive(Clone, Debug, Default)]
pub struct Found {
    groups: Vec<Category>,
    issues: Vec<Issue>,
    /// By issue; `None` for one that has no place.
    places: Vec<Option<String>>,
    /// The document belongs to the open book, whose style source has the shared styles.
    in_book: bool,
}

impl Found {
    /// The issues of `d`; `page_name` names its pages.
    pub fn new(d: &Document, issues: Vec<Issue>, in_book: bool, page_name: impl Fn(usize) -> String) -> Self {
        let places = super::Places::new(d, &issues);
        let place = |issue: &Issue| {
            let name = places.name(issue, &page_name)?;
            Some(if issue.page.is_some() { format!("page {name}") } else { name })
        };
        Found { groups: info::grouped(&issues), places: issues.iter().map(place).collect(), issues, in_book }
    }

    /// The errors and the warnings.
    pub fn counts(&self) -> (usize, usize) {
        super::counts(&self.issues)
    }

    /// How many issues each category has, by its label: every category, those without any too.
    pub fn by_category(&self) -> Vec<(&'static str, usize)> {
        let count = |label: &str| self.groups.iter().find(|c| c.label == label).map_or(0, Category::count);
        crate::preflight_profile::GROUPS.iter().map(|(label, _)| (*label, count(label))).collect()
    }
}

/// `scope` and `pages` (a page range, `None` for every page) as the lines of a report that say
/// what was checked.
pub fn scope_facts(scope: Scope, pages: Option<&str>) -> Vec<(String, String)> {
    let layers = match scope.layers {
        Layers::All => "all",
        Layers::Visible => "visible",
        Layers::VisibleAndPrintable => "visible and printable",
    };
    let checked = |on: bool| if on { "checked" } else { "not checked" };
    [
        ("Layers", layers),
        ("Nonprinting objects", checked(scope.non_printing)),
        ("Objects on the pasteboard", checked(scope.pasteboard)),
        ("Pages", pages.unwrap_or("all")),
        ("Row limit", "not applied"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .to_vec()
}

/// A profile's name and where it comes from.
pub fn profile_fact(used: &Resolved) -> String {
    let source = match used.source {
        Source::BuiltIn => "built-in",
        Source::User => "user profile",
        Source::Document => "kept in the document",
    };
    if let Some(unreadable) = &used.unreadable {
        return format!("{} ({source}; the document's own profile {unreadable} can't be read, it may come from a newer DesignCraft)", used.name);
    }
    match &used.missing {
        Some(missing) => format!("{} ({source}; the profile {missing} chosen for the document was not found)", used.name),
        None => format!("{} ({source})", used.name),
    }
}

/// `secs` after 1970 as ISO 8601 in UTC; `None` for 0, what a platform without a clock says.
pub fn utc(secs: i64) -> Option<String> {
    let (year, t) = designcraft_doc::time::utc_parts(secs, 0);
    (secs != 0).then(|| format!("{year:04}-{}", t.format("%m-%dT%H:%M:%SZ")))
}

/// How a line is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Title,
    Section,
    Document,
    Category,
    Kind,
    Fact,
    Row,
    Help,
    Note,
}

impl Style {
    const ALL: [Style; 9] =
        [Style::Title, Style::Section, Style::Document, Style::Category, Style::Kind, Style::Fact, Style::Row, Style::Help, Style::Note];

    /// The spaces before the line in the text file, and whether an empty line goes before it.
    fn in_text(self) -> (&'static str, bool) {
        match self {
            Style::Title => ("", false),
            Style::Section | Style::Document | Style::Category | Style::Note => ("", true),
            Style::Fact => ("", false),
            Style::Kind => ("  ", false),
            Style::Row | Style::Help => ("    ", false),
        }
    }

    /// The paragraph style's name in the PDF's document.
    fn name(self) -> &'static str {
        match self {
            Style::Title => "Title",
            Style::Section => "Section",
            Style::Document => "Document",
            Style::Category => "Category",
            Style::Kind => "Kind",
            Style::Fact => "Fact",
            Style::Row => "Row",
            Style::Help => "Help",
            Style::Note => "Note",
        }
    }

    fn paragraph(self) -> ParagraphStyle {
        // Font style, size, space before, indent.
        let (font, size, before, indent) = match self {
            Style::Title => ("Bold", 20.0, 0.0, 0.0),
            Style::Section => ("Bold", 13.0, 14.0, 0.0),
            Style::Document => ("Bold", 15.0, 20.0, 0.0),
            Style::Category => ("Bold", 13.0, 14.0, 0.0),
            Style::Kind => ("Semibold", 10.5, 7.0, 0.0),
            Style::Fact => ("Regular", 10.0, 0.0, 0.0),
            Style::Row => ("Regular", 10.0, 1.0, 12.0),
            Style::Help => ("Italic", 9.0, 2.0, 12.0),
            Style::Note => ("Italic", 9.0, 18.0, 0.0),
        };
        let heading = matches!(self, Style::Section | Style::Document | Style::Category | Style::Kind);
        ParagraphStyle {
            name: self.name().into(),
            based_on: None,
            next_style: None,
            para: ParaAttrs {
                align: Some(Align::Left),
                hyphenate: Some(false),
                space_before: Some(before),
                space_after: Some(if self == Style::Title { 8.0 } else { 0.0 }),
                left_indent: Some(indent),
                keep_with_next: heading.then_some(1),
                ..Default::default()
            },
            chars: CharAttrs {
                font_family: Some(FAMILY.into()),
                font_style: Some(font.into()),
                size: Some(size),
                leading: Some(Leading::Points((size * 1.3_f64).round())),
                ..Default::default()
            },
            shortcut: String::new(),
        }
    }
}

/// `text` on one line: messages quote names, which can hold line breaks.
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect()
}

impl Report {
    fn lines(&self) -> Vec<(Style, String)> {
        let mut out = Vec::new();
        let mut line = |style, text: String| out.push((style, one_line(&text)));
        line(Style::Title, self.title.clone());
        for (name, value) in &self.facts {
            line(Style::Fact, format!("{name}: {value}"));
        }
        line(Style::Section, "Statistics".into());
        for (name, value) in &self.statistics {
            line(Style::Fact, format!("{name}: {value}"));
        }
        // The help for a kind goes with its first issues only.
        let mut explained = BTreeSet::new();
        for part in &self.parts {
            if let Some(heading) = &part.heading {
                line(Style::Document, heading.clone());
            }
            for (name, value) in &part.facts {
                line(Style::Fact, format!("{name}: {value}"));
            }
            let Some(found) = &part.found else { continue };
            if found.groups.is_empty() {
                line(Style::Section, "No errors found.".into());
            }
            for category in &found.groups {
                line(Style::Category, format!("{} ({})", category.label, category.count()));
                for kind in &category.kinds {
                    line(Style::Kind, format!("{} ({})", info::label_of(kind.kind), kind.rows.len()));
                    for (issue, place) in kind.rows.iter().filter_map(|i| found.issues.get(*i).zip(found.places.get(*i))) {
                        let severity = if issue.is_error() { "Error" } else { "Warning" };
                        let at = place.as_ref().map(|p| format!(", {p}")).unwrap_or_default();
                        line(Style::Row, format!("{severity}{at}: {}", issue.message));
                    }
                    if let Some(info) = info::info_of(kind.kind).filter(|i| explained.insert(i.kind)) {
                        line(Style::Help, format!("Why this is reported: {}", info.why));
                        line(Style::Help, format!("How to fix it: {}", info.steps(found.in_book).join(" ")));
                    }
                }
            }
        }
        line(Style::Note, "This report lists preflight errors only. Use Package for a full inventory of fonts, links and inks.".into());
        out
    }

    /// The report as UTF-8 text with LF line ends.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (style, text) in self.lines() {
            let (indent, apart) = style.in_text();
            if apart {
                out.push('\n');
            }
            out.push_str(indent);
            out.push_str(&text);
            out.push('\n');
            if style == Style::Title {
                out.push('\n');
            }
        }
        out
    }

    /// The report as an A4 PDF, set by DesignCraft itself. A character the font lacks is a "?".
    pub fn pdf(&self) -> Result<Vec<u8>> {
        let lines = self.lines();
        let face = FontDb::global().face(FAMILY, "Regular");
        let drawn = |c: char| if !is_story_marker(c) && face.covers(c) { c } else { '?' };
        let text: Vec<String> = lines.iter().map(|(_, text)| text.chars().map(drawn).collect()).collect();

        let mut d = Document::new(&NewDocument {
            title: self.title.clone(),
            width: PAGE.0,
            height: PAGE.1,
            pages: 1,
            facing_pages: false,
            margins: Margins::uniform(MARGIN),
            ..NewDocument::default()
        });
        d.styles_mut().paragraph.extend(Style::ALL.map(Style::paragraph));
        let column = d.page(0).map(|p| p.margin_rect()).unwrap_or_default();
        let layer = d.default_layer();
        let (_, story) = d.add_text_frame(SpreadRef::Doc(0), column, layer, &text.join("\n"), ParaFormat::default())?;
        if let Some(story) = d.story_mut(story) {
            for (para, (style, _)) in story.paras.iter_mut().zip(&lines) {
                para.style = style.name().into();
            }
        }
        let too_long = |why: String| EngineError::Other(format!("the PDF report can't be laid out ({why}); save it as text"));
        crate::cmd::place_text_autoflow(&mut d, story, MAX_PAGES, "preflight.report", false).map_err(|e| too_long(e.to_string()))?;
        let cache = Cache::new();
        if cache.get(&d, story, None).is_overset() {
            return Err(too_long("it does not fit its pages".into()));
        }
        Ok(crate::cmd::export::pdf_report(&d, &cache, &json!({"title": self.title}))?.bytes)
    }

    pub fn bytes(&self, format: Format) -> Result<Vec<u8>> {
        match format {
            Format::Text => Ok(self.text().into_bytes()),
            Format::Pdf => self.pdf(),
        }
    }
}
