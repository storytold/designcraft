//! Story Editor (Edit → Edit in Story Editor, ⌘Y): the story as plain text with each paragraph's
//! style in the left column, the depth ruler beside it and the overset point marked. Edits are
//! applied as minimal range replacements, so formatting around them is kept.
//!
//! The editor is a float-only panel of the dock (`dock::FLOATING_PANELS`): a floating window that takes no other
//! panel.

use std::collections::HashMap;
use std::sync::Arc;

use egui::pos2;
use serde_json::json;

use craft_ui_widgets::contract::{Politeness, announce};
use designcraft_compose::ComposedStory;
use designcraft_doc::{CellAddr, Document, MAX_TABLE_NESTING, Story, StoryId, Table};

use crate::DesignApp;
use crate::theme::Tokens;

/// The editor's panel id in the dock.
pub const PANEL: &str = "storyEditor";
/// Width of the style name column before its bar is dragged, in screen points.
pub const STYLE_COLUMN_WIDTH: f32 = 130.0;
/// Narrowest and widest the style name column can be dragged, in screen points.
const STYLE_COLUMN_RANGE: (f32, f32) = (40.0, 400.0);
/// Width of the bar between the style name column and the text, in screen points.
const STYLE_BAR_WIDTH: f32 = 6.0;
/// Width of the depth ruler, in screen points.
const RULER_WIDTH: f32 = 34.0;
/// Least distance between two of the depth ruler's labels, in screen points.
const RULER_LABEL_GAP: f32 = 10.0;
/// Color of the overset line and label.
const OVERSET_RED: egui::Color32 = egui::Color32::from_rgb(230, 40, 40);
/// Size of a style name in the column, and its row's height, in screen points.
const LABEL_SIZE: f32 = 11.0;
const LABEL_HEIGHT: f32 = 14.0;
/// Size of the depth ruler's labels, in screen points.
const RULER_LABEL_SIZE: f32 = 9.0;
/// The mark after each paragraph that a paragraph break ends, while View › Story Editor › Show Paragraph Break Marks
/// is on, as Type › Show Hidden Characters marks paragraph ends on the canvas.
const PARAGRAPH_MARK: &str = "¶";

/// Rows the text of a story without tables shows at least.
const TEXT_ROWS: usize = 20;
/// How far a table's cells are indented from its header, in screen points.
const INDENT: f32 = 16.0;
/// The most owning cells a table has for its block to start expanded: a larger one starts collapsed, so that opening
/// the editor on a long price list stays fast.
const EXPANDED_CELLS: usize = 400;
/// Passes a focus move waits for its stop to show and take the focus before it is given up.
const FOCUS_PASSES: u8 = 60;
/// The cells of a table that run, or keep their height out of view, as one: a pass makes one call per run of cells, so
/// a long table costs a pass what its view shows plus one call per run.
const CHUNK_CELLS: usize = 64;

mod blocks;

/// The order a table block lists its cells in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arrange {
    /// Row by row.
    #[default]
    Rows,
    /// Column by column.
    Columns,
}

impl Arrange {
    /// Its name in `app.storyEditorTable`: `rows` or `columns`.
    pub fn name(self) -> &'static str {
        match self {
            Arrange::Rows => "rows",
            Arrange::Columns => "columns",
        }
    }

    /// The order named `name` in `app.storyEditorTable`.
    pub fn parse(name: &str) -> Option<Arrange> {
        match name {
            "rows" => Some(Arrange::Rows),
            "columns" => Some(Arrange::Columns),
            _ => None,
        }
    }
}

/// How a table block shows its table. It is kept in memory per document, story and table while the app runs, and is
/// not saved in the document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableView {
    /// The block lists its cells.
    pub expanded: bool,
    pub arrange: Arrange,
}

impl TableView {
    /// `table`'s view until the person changes it: arranged by rows, and expanded unless it has more than 400 owning
    /// cells.
    pub fn of(table: &Table) -> TableView {
        TableView { expanded: blocks::shown_cells(table).len() <= EXPANDED_CELLS, arrange: Arrange::Rows }
    }
}

/// The owning cells of `table` in the order `arrange` lists them: row-major or column-major, a merged cell at its
/// top-left position, columns in logical order whatever the table's direction.
fn arranged(table: &Table, arrange: Arrange) -> Vec<(usize, usize)> {
    let mut cells = blocks::shown_cells(table);
    if arrange == Arrange::Columns {
        cells.sort_by_key(|&(row, col)| (col, row));
    }
    cells
}

/// A focus stop of the editor's body. The stops follow the blocks: a text block, a table's header row, its cells' text
/// blocks (and the stops of the tables nested in them) while it is expanded, the next text block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// The text block counted from 0.
    Text(usize),
    /// The header row of a table.
    Header(u64),
    /// A text block of a table cell's text, counted from 0: one for a cell without nested tables.
    Cell(CellAddr, usize),
}

/// Where the caret goes in the field a focus move lands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaretAt {
    Start,
    End,
    /// A byte of the field's text, moved back to a character boundary inside it.
    At(usize),
}

/// A focus move the body makes over the next passes: the stop it asks for focus until the stop takes it, which can
/// take more than one pass when the stop has to scroll into view first.
#[derive(Clone, Copy, Debug)]
struct PendingFocus {
    target: Target,
    stop: Stop,
    /// Where the caret goes; `None` for a header row.
    caret: Option<CaretAt>,
    reveal: Reveal,
    passes: u8,
    /// The stop took the focus once. The move asks one pass more: a window that first appears in the pass the stop
    /// took the focus moves it to its first control after the body asked.
    settled: bool,
}

/// How a focus move brings a stop inside a table cell into view. The places it glides the scroll container to are
/// counted from the outermost: for the cells from the story down to the stop's own (its path), the run of cells that
/// holds the first cell is place 1, that cell place 2, the run that holds the second cell place 3, and so on. Each
/// place is asked for at most once, so that a wheel or drag scroll while the move waits is not undone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reveal {
    /// Not asked: the pass after one that did not show a run of cells on the stop's path asks.
    Unasked,
    /// Places up to this one were asked for: a pass asks for the deepest place on the path it shows past it.
    To(usize),
    /// The glide reached the stop's own cell, or the move needs none.
    Done,
}

/// Where the focus goes when the table of a focused header row or cell is gone: the text block before the table (the
/// story's, or a text block of the cell that held it) at the end of the text it had; and the story's text block before
/// the outermost table, with its length, for when that cell is gone too.
#[derive(Clone, Copy, Debug)]
struct Fallback {
    before: Stop,
    at: usize,
    root: (usize, usize),
}

impl Default for Fallback {
    fn default() -> Self {
        Fallback { before: Stop::Text(0), at: 0, root: (0, 0) }
    }
}

/// The stop that held the focus in the last pass, and where the focus goes when its table is gone.
#[derive(Clone, Copy, Debug)]
struct FocusedStop {
    target: Target,
    stop: Stop,
    fallback: Fallback,
}

/// The Story Editor's view state on the app.
#[derive(Default)]
pub struct EditorView {
    /// Each table block's view, by document uid, story and table id.
    pub tables: HashMap<(u64, StoryId, u64), TableView>,
    focus: Option<PendingFocus>,
    focused: Option<FocusedStop>,
    /// The cell orders of the editor's tables, kept while their document does not change.
    orders: Option<CellOrders>,
    /// The uid and revision of each open document when `tables` was last pruned.
    pruned: Vec<(u64, u64)>,
}

/// The owning cells of the editor's tables in the order each lists them, worked out at one revision of the document.
struct CellOrders {
    target: Target,
    revision: u64,
    tables: HashMap<u64, (Arrange, Arc<[CellSpot]>)>,
}

/// What a pass works out that the next passes reuse: the views of tables the editor had no entry for (their defaults),
/// and the cell orders of tables the snapshot's cell orders did not have.
#[derive(Default)]
struct Memo {
    views: HashMap<u64, TableView>,
    orders: HashMap<u64, (Arrange, Arc<[CellSpot]>)>,
}

/// Sets the view of table `table` (a table of the editor's story or of one of its cells): whether its block is expanded
/// and the order it lists its cells in, each when given. Returns the view, also when neither is given. A table nested
/// deeper than the editor shows the cells of stays collapsed.
pub fn set_table_view(app: &mut DesignApp, table: u64, expanded: Option<bool>, arrange: Option<Arrange>) -> Result<TableView, String> {
    let target = app.story_editor.filter(|_| visible(app)).ok_or("the Story Editor is not open")?;
    let missing = || format!("no table {table} in the story in the Story Editor");
    let story = app.session.active().and_then(|st| st.doc.story(target.story)).ok_or_else(missing)?;
    let found = story.find_table(table).ok_or_else(missing)?;
    let depth = blocks::table_path(story, table).ok_or_else(missing)?.len() + 1;
    let view = app.story_editor_view.tables.entry((target.doc, target.story, table)).or_insert_with(|| TableView::of(found));
    if let Some(expanded) = expanded {
        view.expanded = expanded;
    }
    if let Some(arrange) = arrange {
        view.arrange = arrange;
    }
    if depth > MAX_TABLE_NESTING {
        view.expanded = false;
    }
    Ok(*view)
}

/// `app.storyEditorTable {table, expanded?, arrange?}`: sets how the Story Editor shows table `table` (a table of its
/// story or of one of its cells) and returns `{table, expanded, arrange}`; with neither field it only reports. Not
/// undoable: it changes the editor's view, not the document. A new arrangement is announced, and so is a new expanded
/// state unless the table's header row has the focus, whose own state reports it.
pub fn table_command(app: &mut DesignApp, p: &serde_json::Value) -> Result<serde_json::Value, String> {
    let table = p.get("table").and_then(serde_json::Value::as_u64).ok_or("missing table")?;
    let expanded = match p.get("expanded").filter(|v| !v.is_null()) {
        Some(v) => Some(v.as_bool().ok_or("expanded must be true or false")?),
        None => None,
    };
    let arrange = match p.get("arrange").filter(|v| !v.is_null()) {
        Some(v) => Some(v.as_str().and_then(Arrange::parse).ok_or("arrange must be rows or columns")?),
        None => None,
    };
    let before = set_table_view(app, table, None, None)?;
    let after = set_table_view(app, table, expanded, arrange)?;
    let on_header = app.story_editor_view.focused.is_some_and(|f| Some(f.target) == app.story_editor && f.stop == Stop::Header(table));
    let mut news = Vec::new();
    if after.arrange != before.arrange {
        news.push(match after.arrange {
            Arrange::Rows => "Cells arranged by rows",
            Arrange::Columns => "Cells arranged by columns",
        });
    }
    if after.expanded != before.expanded && !on_header {
        news.push(if after.expanded { "Table expanded" } else { "Table collapsed" });
    }
    if let Some(ctx) = &app.egui_ctx {
        for text in news {
            announce(ctx, crate::i18n::tr(&app.ui.language, text), Politeness::Polite);
        }
    }
    Ok(json!({"table": table, "expanded": after.expanded, "arrange": after.arrange.name()}))
}

/// Opens table cell `cell` of the editor's story (in its text or nested in a cell) in the editor: the blocks of its
/// table and of the tables around it expand, the editor scrolls to the cell, and the cell's text block that holds byte
/// `caret` of the cell's text takes the focus with the caret there. A position a merged cell covers names that cell.
pub fn reveal_cell(app: &mut DesignApp, cell: CellAddr, caret: usize) {
    let Some(target) = app.story_editor else { return };
    let Some(st) = app.session.active().filter(|st| st.uid == target.doc) else { return };
    let Some(story) = st.doc.story(target.story) else { return };
    // The editor shows the cells of tables nested down to MAX_TABLE_NESTING levels.
    let Some(path) = blocks::table_path(story, cell.table).filter(|path| path.len() < MAX_TABLE_NESTING) else { return };
    let Some(table) = story.find_table(cell.table) else { return };
    if cell.col >= table.ncols() {
        return;
    }
    let Some(&(row, col)) = table.owners().get(cell.row * table.ncols() + cell.col) else { return };
    let Some(text) = table.cell(row, col).map(|c| &c.text) else { return };
    // The last text block that starts at or before the caret.
    let mut place = (0, 0);
    for (block, range) in blocks::text_ranges(text).enumerate() {
        if range.start <= caret {
            place = (block, caret - range.start);
        }
    }
    // Each table on the way expands, so only the default arrangement is taken from a new entry.
    for id in path.iter().map(|c| c.table).chain([cell.table]) {
        app.story_editor_view.tables.entry((target.doc, target.story, id)).or_default().expanded = true;
    }
    let stop = Stop::Cell(CellAddr { table: cell.table, row, col }, place.0);
    app.story_editor_view.focus =
        Some(PendingFocus { target, stop, caret: Some(CaretAt::At(place.1)), reveal: Reveal::To(0), passes: FOCUS_PASSES, settled: false });
}

/// The story open in the Story Editor. Story ids are counted per document, so the editor is bound
/// to the document the story belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    /// [`designcraft_engine::DocState::uid`] of the story's document.
    pub doc: u64,
    pub story: StoryId,
}

/// The editor is open and its document is the active one.
pub fn visible(app: &DesignApp) -> bool {
    app.story_editor.is_some_and(|t| app.session.active().is_some_and(|st| st.uid == t.doc))
}

/// The editor's title while it shows a story: its name and the story's word count.
pub fn title(app: &DesignApp) -> Option<String> {
    let target = app.story_editor?;
    let story = app.session.active().filter(|st| st.uid == target.doc)?.doc.story(target.story)?;
    let words = story.text.split_whitespace().count().to_string();
    Some(crate::i18n::tr(&app.ui.language, "Story Editor — {count} words").replace("{count}", &words))
}

/// How the editor shows every field this frame: the View menu's settings.
struct View {
    unit: designcraft_geom::Unit,
    /// The style name column's width, while it shows.
    style_width: Option<f32>,
    /// The depth ruler shows beside the story's text.
    ruler: bool,
    /// The text size, in points.
    size: f32,
    /// View › Story Editor › Show Paragraph Break Marks: a ¶ after each paragraph's last row, as Type › Show Hidden
    /// Characters marks paragraph ends on the canvas.
    marks: bool,
}

/// One text field of the editor: a text block of the story, or of the text of a table cell.
struct Field {
    /// The cell whose text it shows; `None` for the story's own text.
    cell: Option<CellAddr>,
    /// The bytes of the story's (or the cell's) text it shows.
    range: std::ops::Range<usize>,
    text: String,
    /// The style name of each paragraph it lays out, in the interface language.
    styles: Vec<String>,
    /// The first byte of `text` that does not fit.
    overset: Option<usize>,
    /// The depth ruler's values, as bytes of `text`, while the ruler shows beside it.
    depths: Option<Vec<(usize, f64)>>,
    /// Its accessible name: `Story Editor` for the story's text, a cell's label line for a cell's, followed by
    /// `, after table {number}` in a text block after a table.
    name: String,
    /// The line above the text that names it (a cell's row and column, above the cell's first text block).
    caption: Option<String>,
    /// How far it is indented from the editor's text column, in screen points.
    indent: f32,
    /// It refuses edits: a nested cell that `Document::text_story` does not resolve.
    read_only: bool,
}

/// A cell of a table block.
enum CellItem {
    /// A cell of text: its blocks, the first text block captioned with its name.
    Text(Vec<Item>),
    /// A graphic cell: its name.
    Graphic(String),
}

/// A cell a table block lists: its grid position.
#[derive(Clone, Copy, Debug)]
struct CellSpot {
    row: usize,
    col: usize,
}

/// A table of the story or of a cell's text, as the editor lists it. Its cells' fields are built while they show
/// ([`cell_item`]), so a long table costs what the view shows.
struct TableItem {
    id: u64,
    table: Option<Arc<Table>>,
    /// `Table: {rows} rows, {columns} columns`, with ` (nested too deep to show)` past the deepest level shown.
    header: String,
    /// The style name of the anchor's paragraph.
    style: String,
    /// The text it is anchored in stops fitting at the table.
    overset: bool,
    view: TableView,
    /// The owning cells it lists while expanded, in the order it lists them; none while collapsed.
    cells: Arc<[CellSpot]>,
    /// For each placed cell, the composition of its first placement that is not a repeat.
    placements: HashMap<(usize, usize), Arc<ComposedStory>>,
    /// The table does not fit its frames: a cell with no placement is overset from its start.
    clipped: bool,
    /// How deep it is nested: 1 for a table of the story's own text.
    depth: usize,
    /// Nested deeper than the editor shows the cells of: it shows only its header row and cannot be expanded.
    deep: bool,
    /// `Document::text_story` resolves its cells, so they can be edited.
    editable: bool,
    fallback: Fallback,
}

impl TableItem {
    /// How far its header row is indented from the editor's text column, in screen points.
    fn indent(&self) -> f32 {
        INDENT * self.depth.saturating_sub(1) as f32
    }

    /// How far its cells are indented: one step more than its header row.
    fn cell_indent(&self) -> f32 {
        INDENT * self.depth as f32
    }
}

/// A block of the editor's body, or of a cell's text.
enum Item {
    Text(Field),
    Table(TableItem),
}

/// What building the editor's blocks reads: the interface language, the document and story, the table views and cell
/// orders of the editor's story, and what the pass worked out so far.
struct Lister<'a> {
    lang: &'a str,
    doc: &'a Document,
    sid: StoryId,
    views: &'a HashMap<u64, TableView>,
    orders: &'a HashMap<u64, (Arrange, Arc<[CellSpot]>)>,
    memo: &'a std::cell::Cell<Memo>,
}

impl Lister<'_> {
    /// How the block of `table`, nested `depth` levels deep, shows it: collapsed past the deepest level shown. A table
    /// with no view yet takes its default, worked out once.
    fn view(&self, table: &Table, depth: usize) -> TableView {
        let mut view = match self.views.get(&table.id) {
            Some(&view) => view,
            None => {
                let mut memo = self.memo.take();
                let view = *memo.views.entry(table.id).or_insert_with(|| TableView::of(table));
                self.memo.set(memo);
                view
            }
        };
        view.expanded &= depth <= MAX_TABLE_NESTING;
        view
    }

    /// The owning cells of `table` in the order `arrange` lists them, worked out once per revision of the document.
    fn cells(&self, table: &Table, arrange: Arrange) -> Arc<[CellSpot]> {
        if let Some((_, cells)) = self.orders.get(&table.id).filter(|(at, _)| *at == arrange) {
            return cells.clone();
        }
        let mut memo = self.memo.take();
        let cells = match memo.orders.get(&table.id).filter(|(at, _)| *at == arrange) {
            Some((_, cells)) => cells.clone(),
            None => {
                let cells: Arc<[CellSpot]> = arranged(table, arrange).into_iter().map(|(row, col)| CellSpot { row, col }).collect();
                memo.orders.insert(table.id, (arrange, cells.clone()));
                cells
            }
        };
        self.memo.set(memo);
        cells
    }
}

/// A text whose blocks the editor lists: its story, or the text of a table cell.
struct HostText<'a> {
    story: &'a Story,
    /// The cell and its label line; `None` for the editor's story.
    cell: Option<(CellAddr, &'a str)>,
    /// Its text blocks refuse edits.
    read_only: bool,
    /// How deep the tables anchored in it are nested: 1 in the editor's story.
    depth: usize,
    /// Its composition: the story's, or the cell's first placement that is not a repeat.
    cs: Option<&'a ComposedStory>,
    /// The first byte of it that does not fit.
    overset: Option<usize>,
    /// The depth ruler's values, beside the story's own text while the ruler shows.
    depths: Option<&'a [(usize, f64)]>,
    /// The story's text block before the outermost table, and its length; `None` in the story itself.
    root: Option<(usize, usize)>,
}

/// The blocks of `h`, in text order: one text block for a text without tables.
fn list_blocks(l: &Lister, h: &HostText) -> Vec<Item> {
    let split = blocks::blocks(h.story);
    let last = split.len().saturating_sub(1);
    let mut items = Vec::with_capacity(split.len());
    let (mut texts, mut tables, mut before_len) = (0usize, 0usize, 0usize);
    for (i, block) in split.iter().enumerate() {
        match block {
            blocks::Block::Text(range) => {
                let mut field = text_block(l.lang, h.story, range, h.overset, h.depths, i == last);
                if let Some((addr, name)) = h.cell {
                    field.cell = Some(addr);
                    field.name = name.to_owned();
                    field.caption = (texts == 0).then(|| name.to_owned());
                    field.indent = INDENT * h.depth.saturating_sub(1) as f32;
                    field.read_only = h.read_only;
                }
                // A text block after a table is told apart from the ones before it by the tables it follows.
                if tables > 0 {
                    field.name = crate::i18n::tr(l.lang, "{name}, after table {number}")
                        .replace("{number}", &tables.to_string())
                        .replace("{name}", &field.name);
                }
                items.push(Item::Text(field));
                texts += 1;
                before_len = range.len();
            }
            blocks::Block::Table { range, table, para } => {
                let block = texts.saturating_sub(1);
                let before = match h.cell {
                    Some((addr, _)) => Stop::Cell(addr, block),
                    None => Stop::Text(block),
                };
                let fallback = Fallback { before, at: before_len, root: h.root.unwrap_or((block, before_len)) };
                items.push(Item::Table(table_item(l, h, range, (*table, *para), fallback)));
                tables += 1;
            }
        }
    }
    items
}

/// What the editor shows of its story this frame.
struct Snapshot {
    target: Target,
    sid: StoryId,
    doc: Arc<Document>,
    lang: String,
    /// The table views of the editor's story, by table id.
    views: HashMap<u64, TableView>,
    /// The cell orders of the editor's tables kept at the document's revision, by table id.
    orders: HashMap<u64, (Arrange, Arc<[CellSpot]>)>,
    /// What the pass works out beyond `views` and `orders`, kept for the next passes after it.
    memo: std::cell::Cell<Memo>,
    /// The document's revision.
    revision: u64,
    /// The story's own text.
    text: String,
    /// The first byte of the story's text that does not fit its frames.
    overset: Option<usize>,
    view: View,
    /// The story's blocks, in text order: one text block for a story without tables.
    items: Vec<Item>,
}

impl Snapshot {
    /// The story the editor is open on, while its document is the active one.
    fn of(app: &DesignApp) -> Option<Snapshot> {
        let target = app.story_editor?;
        let st = app.session.active().filter(|st| st.uid == target.doc)?;
        let sid = target.story;
        let story = st.doc.story(sid)?;
        let cs = app.session.cache.get(&st.doc, sid, None);
        let lang = app.ui.language.as_str();
        let view = View {
            unit: st.doc.settings.vertical_units,
            style_width: app.ui.story_editor_style_column.then(|| style_column_width(app.ui.story_editor_style_width)),
            ruler: app.ui.story_editor_depth_ruler,
            size: app.ui.story_editor_size.clamp(8.0, 36.0),
            marks: app.ui.story_editor_paragraph_marks,
        };
        let views: HashMap<u64, TableView> = app
            .story_editor_view
            .tables
            .iter()
            .filter(|((doc, s, _), _)| *doc == target.doc && *s == sid)
            .map(|(&(_, _, table), &v)| (table, v))
            .collect();
        let orders = match &app.story_editor_view.orders {
            Some(kept) if kept.target == target && kept.revision == st.revision => kept.tables.clone(),
            _ => HashMap::new(),
        };
        let memo = std::cell::Cell::new(Memo::default());
        let depths = view.ruler.then(|| line_depths(&cs));
        let l = Lister { lang, doc: &st.doc, sid, views: &views, orders: &orders, memo: &memo };
        let host =
            HostText { story, cell: None, read_only: false, depth: 1, cs: Some(&*cs), overset: cs.overset_at, depths: depths.as_deref(), root: None };
        let items = list_blocks(&l, &host);
        Some(Snapshot {
            target,
            sid,
            doc: st.doc.clone(),
            lang: lang.to_owned(),
            views,
            orders,
            memo,
            revision: st.revision,
            text: story.text.clone(),
            overset: cs.overset_at,
            view,
            items,
        })
    }

    fn lister(&self) -> Lister<'_> {
        Lister { lang: &self.lang, doc: &self.doc, sid: self.sid, views: &self.views, orders: &self.orders, memo: &self.memo }
    }

    /// The characters of the text after the overset point.
    fn overset_chars(&self, overset: usize) -> usize {
        self.text[overset.min(self.text.len())..].chars().count()
    }

    /// The story has tables, so its blocks are listed in a scroll container rather than as one text filling the panel.
    fn has_tables(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::Table(_)))
    }
}

/// The style names of `story`'s paragraphs `paras`, in the interface language.
fn style_names(lang: &str, story: &Story, paras: std::ops::Range<usize>) -> Vec<String> {
    story.paras.get(paras).unwrap_or_default().iter().map(|para| crate::i18n::style_name(lang, &para.style).to_owned()).collect()
}

/// The field of the text block over `range` of `story`: the overset point and the depth ruler's values that fall in it
/// (in the last block, also those at the end of the story).
fn text_block(
    lang: &str,
    story: &Story,
    range: &std::ops::Range<usize>,
    overset: Option<usize>,
    depths: Option<&[(usize, f64)]>,
    last: bool,
) -> Field {
    let inside = |at: usize| range.contains(&at) || (last && at == range.end);
    Field {
        cell: None,
        range: range.clone(),
        text: story.text[range.clone()].to_owned(),
        styles: style_names(lang, story, blocks::label_paras(story, range)),
        overset: overset.filter(|&at| inside(at)).map(|at| at - range.start),
        depths: depths.map(|depths| depths.iter().filter(|(at, _)| inside(*at)).map(|&(at, depth)| (at - range.start, depth)).collect()),
        name: crate::i18n::tr(lang, "Story Editor").to_owned(),
        caption: None,
        indent: 0.0,
        read_only: false,
    }
}

/// The table block of table `id`, anchored in paragraph `para` of `h`, covering `range` of it, shown as its view says.
/// While expanded it lists the owning cells in its arrangement, with the composition of each placed cell.
fn table_item(l: &Lister, h: &HostText, range: &std::ops::Range<usize>, (id, para): (u64, usize), fallback: Fallback) -> TableItem {
    let tr = |text: &str| crate::i18n::tr(l.lang, text).to_owned();
    let style = style_names(l.lang, h.story, para..para + 1).pop().unwrap_or_default();
    let overset = h.overset.is_some_and(|at| range.contains(&at));
    let deep = h.depth > MAX_TABLE_NESTING;
    let mut item = TableItem {
        id,
        table: None,
        header: String::new(),
        style,
        overset,
        view: TableView::default(),
        cells: Arc::from(Vec::new()),
        placements: HashMap::new(),
        clipped: false,
        depth: h.depth,
        deep,
        editable: true,
        fallback,
    };
    let Some(table) = h.story.tables.get(&id) else { return item };
    item.table = Some(table.clone());
    item.header =
        tr("Table: {rows} rows, {columns} columns").replace("{rows}", &table.nrows().to_string()).replace("{columns}", &table.ncols().to_string());
    if deep {
        item.header.push_str(&tr(" (nested too deep to show)"));
    }
    item.view = l.view(table, h.depth);
    // The story's own tables always resolve; only a nested one is looked up.
    item.editable = h.depth == 1 || l.doc.text_story(l.sid, Some(CellAddr { table: id, row: 0, col: 0 })).is_some();
    if !item.view.expanded {
        return item;
    }
    let frags: Vec<_> =
        h.cs.map(|cs| cs.frames.iter().flat_map(|frame| frame.tables.iter()).filter(|frag| frag.table == id).collect::<Vec<_>>()).unwrap_or_default();
    item.clipped = !frags.iter().any(|frag| frag.last);
    for placed in frags.iter().flat_map(|frag| frag.cells.iter()).filter(|placed| !placed.repeated) {
        item.placements.entry((placed.row, placed.col)).or_insert_with(|| placed.text.clone());
    }
    item.cells = l.cells(table, item.view.arrange);
    item
}

/// The cell `spot` of the table block `item`, named by its row and column: its text's blocks (its nested tables listed
/// as table blocks one level deeper), or the line of a graphic cell.
fn cell_item(l: &Lister, item: &TableItem, spot: CellSpot) -> Option<CellItem> {
    let table = item.table.as_ref()?;
    let cell = table.cell(spot.row, spot.col)?;
    let placed = item.placements.get(&(spot.row, spot.col));
    let overset = match placed {
        Some(cs) => cs.overset_at,
        None => item.clipped.then_some(0),
    };
    let name = cell_label(l.lang, blocks::cell_name(table, spot.row, spot.col), overset.is_some());
    if cell.graphic.is_some() {
        return Some(CellItem::Graphic(name));
    }
    let host = HostText {
        story: &cell.text,
        cell: Some((CellAddr { table: item.id, row: spot.row, col: spot.col }, name.as_str())),
        read_only: !item.editable,
        depth: item.depth + 1,
        cs: placed.map(|cs| &**cs),
        overset,
        depths: None,
        root: Some(item.fallback.root),
    };
    Some(CellItem::Text(list_blocks(l, &host)))
}

/// The body's focus stops in focus order, nested tables included: graphic cells take no focus.
fn stops(l: &Lister, story: &Story) -> Vec<Stop> {
    let mut out = Vec::new();
    text_stops(l, story, None, 1, &mut out);
    out
}

/// The stops of `story` (the editor's story, or the text of cell `cell`), whose tables are nested `depth` levels deep.
fn text_stops(l: &Lister, story: &Story, cell: Option<CellAddr>, depth: usize, out: &mut Vec<Stop>) {
    let mut texts = 0;
    for block in blocks::blocks(story) {
        match block {
            blocks::Block::Text(_) => {
                out.push(match cell {
                    Some(addr) => Stop::Cell(addr, texts),
                    None => Stop::Text(texts),
                });
                texts += 1;
            }
            blocks::Block::Table { table: id, .. } => {
                out.push(Stop::Header(id));
                let Some(table) = story.tables.get(&id) else { continue };
                let view = l.view(table, depth);
                if !view.expanded {
                    continue;
                }
                for &CellSpot { row, col } in l.cells(table, view.arrange).iter() {
                    let Some(cell) = table.cell(row, col).filter(|cell| cell.graphic.is_none()) else { continue };
                    text_stops(l, &cell.text, Some(CellAddr { table: id, row, col }), depth + 1, out);
                }
            }
        }
    }
}

/// A cell's label line and accessible name: `Row {row}, Column {column}`, a merged cell's rows and columns, ` (header)`
/// or ` (footer)` in those rows, and ` (overset)` while its text does not fit.
fn cell_label(lang: &str, name: blocks::CellName, overset: bool) -> String {
    let tr = |text: &str| crate::i18n::tr(lang, text).to_owned();
    let n = |v: usize| v.to_string();
    let ((r0, r1), (c0, c1)) = (name.rows, name.cols);
    let mut label = match (r0 == r1, c0 == c1) {
        (true, true) => tr("Row {row}, Column {column}").replace("{row}", &n(r0)).replace("{column}", &n(c0)),
        (false, true) => tr("Rows {first}–{last}, Column {column}").replace("{first}", &n(r0)).replace("{last}", &n(r1)).replace("{column}", &n(c0)),
        (true, false) => tr("Row {row}, Columns {first}–{last}").replace("{row}", &n(r0)).replace("{first}", &n(c0)).replace("{last}", &n(c1)),
        (false, false) => tr("Rows {firstRow}–{lastRow}, Columns {firstColumn}–{lastColumn}")
            .replace("{firstRow}", &n(r0))
            .replace("{lastRow}", &n(r1))
            .replace("{firstColumn}", &n(c0))
            .replace("{lastColumn}", &n(c1)),
    };
    if name.header {
        label.push_str(&tr(" (header)"));
    } else if name.footer {
        label.push_str(&tr(" (footer)"));
    }
    if overset {
        label.push_str(&tr(" (overset)"));
    }
    label
}

/// An edit in one field: the field's cell and range, and the edit as bytes of the field's text.
struct FieldEdit {
    cell: Option<CellAddr>,
    range: std::ops::Range<usize>,
    edit: (usize, usize, String),
}

/// What the person did in the editor this frame.
#[derive(Default)]
struct Changes {
    /// The text edit of one field, as a range replacement of its text.
    edit: Option<FieldEdit>,
    /// The style name column's width the bar was dragged to.
    width: Option<f32>,
    /// The table whose header row asked to expand (`true`) or collapse.
    expand: Option<(u64, bool)>,
    /// The table whose context menu chose an arrangement.
    arrange: Option<(u64, Arrange)>,
    /// The stop that Up or Down left at its first or last row, and whether it was Down.
    cross: Option<(Stop, bool)>,
    /// The header row the focus goes back to: its context menu closed with a choice.
    refocus: Option<Stop>,
    /// The stop that holds the focus, and where the focus goes when its table is gone.
    focused: Option<(Stop, Fallback)>,
    /// The pending focus move's stop took the focus, with its caret where the move put it.
    arrived: bool,
    /// The pending focus move's stop is in a cell the scroll container did not show.
    unshown: bool,
    /// The deepest place on the pending focus move's path ([`Reveal`]) the pass asked the scroll container to glide to.
    revealed: usize,
    /// The pass asked for a glide to the pending focus move's own cell.
    reached: bool,
}

/// Applies `changes` to the editor's story: the column width, the table views and the focus moves, then the text edit.
/// A text block's edit is shifted to its story's (or cell's) text, with the returns that keep tables in paragraphs of
/// their own.
fn apply(app: &mut DesignApp, s: &Snapshot, changes: Changes) {
    let Changes { edit, width, expand, arrange, cross, refocus, focused, arrived, unshown, revealed, reached } = changes;
    // The focus first: `app.storyEditorTable` announces a change made away from the table's header row.
    app.story_editor_view.focused = focused.map(|(stop, fallback)| FocusedStop { target: s.target, stop, fallback });
    if let Some(w) = width {
        let _ = app.run("view.storyEditorStyleColumn", json!({"width": w}));
    }
    if let Some((table, expanded)) = expand {
        let _ = app.run("app.storyEditorTable", json!({"table": table, "expanded": expanded}));
    }
    if let Some((table, arrange)) = arrange {
        let _ = app.run("app.storyEditorTable", json!({"table": table, "arrange": arrange.name()}));
    }
    move_focus(&mut app.story_editor_view, s, cross, (arrived, unshown), (revealed, reached));
    if let Some(stop) = refocus {
        app.story_editor_view.focus =
            Some(PendingFocus { target: s.target, stop, caret: None, reveal: Reveal::Unasked, passes: FOCUS_PASSES, settled: false });
    }
    let Some(FieldEdit { cell, range, edit }) = edit else { return };
    let sid = s.sid;
    let Some(text) = app.session.active().and_then(|st| st.doc.text_story(sid, cell)) else { return };
    let (a, b, text) = blocks::story_edit(text, &range, edit);
    let mut params = json!({"story": sid.0, "start": a, "end": b, "text": text});
    if let Some(c) = cell {
        params["cell"] = json!({"table": c.table, "row": c.row, "col": c.col});
    }
    let _ = app.run("story.replaceRange", params);
}

/// Moves the pending focus move on by one pass: it ends one pass after its stop took the focus
/// ([`PendingFocus::settled`]), when its editor shows another story, when the body no longer shows its stop, or when its
/// passes run out. A stop in a cell the scroll container did not show asks once to be scrolled into view ([`Reveal`]).
/// Then Up or Down out of stop `cross.0` asks for the next stop down (caret at its start) or the one before (caret at
/// its end).
fn move_focus(
    view: &mut EditorView,
    s: &Snapshot,
    cross: Option<(Stop, bool)>,
    (arrived, unshown): (bool, bool),
    (revealed, reached): (usize, bool),
) {
    if let Some(pending) = view.focus.as_mut() {
        if (arrived && pending.settled) || pending.target != s.target || pending.passes == 0 || !shows_stop(&s.lister(), s, pending.stop) {
            view.focus = None;
        } else {
            pending.settled |= arrived;
            pending.passes -= 1;
            pending.reveal = match pending.reveal {
                Reveal::Unasked if unshown => Reveal::To(0),
                Reveal::To(_) if reached => Reveal::Done,
                Reveal::To(asked) => Reveal::To(asked.max(revealed)),
                other => other,
            };
        }
    }
    let Some((from, down)) = cross else { return };
    let Some(story) = s.doc.story(s.sid) else { return };
    let stops = stops(&s.lister(), story);
    let Some(at) = stops.iter().position(|&stop| stop == from) else { return };
    let next = if down { stops.get(at + 1) } else { at.checked_sub(1).and_then(|before| stops.get(before)) };
    let Some(&stop) = next else { return };
    let caret = match stop {
        Stop::Header(_) => None,
        Stop::Text(_) | Stop::Cell(..) => Some(if down { CaretAt::Start } else { CaretAt::End }),
    };
    view.focus = Some(PendingFocus { target: s.target, stop, caret, reveal: Reveal::Unasked, passes: FOCUS_PASSES, settled: false });
}

/// The body shows stop `stop`: it is one of [`stops`], found without listing them all.
fn shows_stop(l: &Lister, s: &Snapshot, stop: Stop) -> bool {
    let Some(story) = s.doc.story(s.sid) else { return false };
    match stop {
        Stop::Text(block) => block < s.items.iter().filter(|item| matches!(item, Item::Text(_))).count(),
        Stop::Header(id) => blocks::table_path(story, id).is_some_and(|path| folded(l, story, &path).is_none()),
        Stop::Cell(addr, block) => {
            let Some(mut path) = blocks::table_path(story, addr.table) else { return false };
            let Some(table) = story.find_table(addr.table) else { return false };
            let depth = path.len() + 1;
            path.push(addr);
            folded(l, story, &path).is_none()
                && l.cells(table, l.view(table, depth).arrange).iter().any(|spot| spot.row == addr.row && spot.col == addr.col)
                && table.cell(addr.row, addr.col).is_some_and(|cell| cell.graphic.is_none() && block < blocks::text_ranges(&cell.text).count())
        }
    }
}

/// The number of text blocks of cell `addr`'s text, in the tree of `story`.
fn cell_text_blocks(story: &Story, addr: CellAddr) -> Option<usize> {
    let cell = story.find_table(addr.table)?.cell(addr.row, addr.col)?;
    Some(blocks::text_ranges(&cell.text).count())
}

/// The header row of the outermost collapsed table along `path` (cells from `story` down, outermost first): the stops
/// of the cells below it are not shown.
fn folded(l: &Lister, story: &Story, path: &[CellAddr]) -> Option<Stop> {
    let mut host = story;
    for (at, addr) in path.iter().enumerate() {
        let table = host.tables.get(&addr.table)?;
        if !l.view(table, at + 1).expanded {
            return Some(Stop::Header(addr.table));
        }
        host = &table.cell(addr.row, addr.col)?.text;
    }
    None
}

/// The focus of a stop that is gone: the header row or a cell's text block of a table that was deleted goes to the text
/// block that took the table's place, at the end of the text the block before the table had (the story's, or the text
/// block of the cell that held the table, while that cell is there); a stop under a table that collapsed goes to that
/// table's header row; a text block of a cell that lost a nested table goes to the cell's last text block.
fn refocus_lost_stop(view: &mut EditorView, s: &Snapshot) {
    let Some(held) = view.focused.filter(|held| held.target == s.target) else { return };
    if view.focus.is_some() {
        return;
    }
    let Some(story) = s.doc.story(s.sid) else { return };
    let l = s.lister();
    let (table, cell) = match held.stop {
        Stop::Text(_) => return,
        Stop::Header(id) => (id, None),
        Stop::Cell(addr, block) => (addr.table, Some((addr, block))),
    };
    let (stop, caret) = match blocks::table_path(story, table) {
        Some(mut path) => {
            path.extend(cell.map(|(addr, _)| addr));
            if let Some(header) = folded(&l, story, &path) {
                (header, None)
            } else if let Some((addr, _)) = cell
                && !story.find_table(addr.table).is_some_and(|table| {
                    let arrange = l.view(table, path.len()).arrange;
                    l.cells(table, arrange).iter().any(|spot| spot.row == addr.row && spot.col == addr.col)
                        && table.cell(addr.row, addr.col).is_some_and(|c| c.graphic.is_none())
                })
            {
                // The cell's row or column was deleted, a merge covers it, or a graphic took its text's place.
                (Stop::Header(addr.table), None)
            } else if let Some((addr, block)) = cell
                && let Some(count) = cell_text_blocks(story, addr)
                && count > 0
                && block >= count
            {
                (Stop::Cell(addr, count - 1), Some(CaretAt::End))
            } else {
                return;
            }
        }
        None => {
            let fb = held.fallback;
            let in_cell = match fb.before {
                Stop::Cell(addr, block) => blocks::table_path(story, addr.table)
                    .filter(|path| {
                        let mut path = path.clone();
                        path.push(addr);
                        folded(&l, story, &path).is_none()
                    })
                    .and_then(|_| cell_text_blocks(story, addr))
                    .filter(|&count| count > 0)
                    .map(|count| (Stop::Cell(addr, block.min(count - 1)), Some(CaretAt::At(fb.at)))),
                Stop::Text(_) | Stop::Header(_) => None,
            };
            in_cell.unwrap_or_else(|| {
                let texts = s.items.iter().filter(|item| matches!(item, Item::Text(_))).count();
                let (block, at) = match fb.before {
                    Stop::Text(block) => (block, fb.at),
                    Stop::Cell(..) | Stop::Header(_) => fb.root,
                };
                (Stop::Text(block.min(texts.saturating_sub(1))), Some(CaretAt::At(at)))
            })
        }
    };
    view.focus = Some(PendingFocus { target: s.target, stop, caret, reveal: Reveal::Unasked, passes: FOCUS_PASSES, settled: false });
}

/// Drops the table views of documents that closed, of stories gone from their document and of tables gone from their
/// story, and cell orders of a document revision that is gone. It looks only when a document opened, closed or changed,
/// and then only at the entries of the documents that changed.
fn prune_table_views(app: &mut DesignApp) {
    let docs = app.session.documents();
    let now: Vec<(u64, u64)> = docs.iter().map(|d| (d.uid, d.revision)).collect();
    let view = &mut app.story_editor_view;
    if now == view.pruned {
        return;
    }
    let before = std::mem::take(&mut view.pruned);
    let mut ids: HashMap<(u64, StoryId), std::collections::HashSet<u64>> = HashMap::new();
    view.tables.retain(|&(doc, sid, table), _| {
        let Some(st) = docs.iter().find(|d| d.uid == doc) else { return false };
        if before.contains(&(doc, st.revision)) {
            return true;
        }
        ids.entry((doc, sid))
            .or_insert_with(|| {
                let mut out = std::collections::HashSet::new();
                if let Some(story) = st.doc.story(sid) {
                    blocks::table_ids(story, &mut out);
                }
                out
            })
            .contains(&table)
    });
    view.orders = view.orders.take().filter(|kept| now.contains(&(kept.target.doc, kept.revision)));
    view.pruned = now;
}

/// Keeps what the pass `s` worked out for the next passes: the default views of the tables it saw first (a view set in
/// the meantime stays), and its cell orders at the document's revision.
fn keep_memo(app: &mut DesignApp, s: &Snapshot) {
    let Memo { views, orders } = s.memo.take();
    let target = s.target;
    for (table, view) in views {
        app.story_editor_view.tables.entry((target.doc, target.story, table)).or_insert(view);
    }
    if orders.is_empty() {
        return;
    }
    match &mut app.story_editor_view.orders {
        Some(kept) if kept.target == target && kept.revision == s.revision => kept.tables.extend(orders),
        kept => *kept = Some(CellOrders { target, revision: s.revision, tables: orders }),
    }
}

/// Floats the editor's panel while it has a story, and closes it while it has none: `app.storyEditor` calls it after
/// it picked the story.
pub fn follow_target(app: &mut DesignApp) {
    let open = crate::panel_docking::floating_panels(app).iter().any(|p| p == PANEL);
    if app.story_editor.is_some() {
        if open {
            let _ = crate::panel_docking::command(app, "window.panel", &json!({"panel": PANEL}));
        } else {
            let _ = crate::panel_docking::command(app, "window.panel.float", &opening_place(app));
        }
    } else if open {
        let _ = crate::panel_docking::command(app, "window.panel.dock", &json!({"panel": PANEL}));
    }
}

/// Where the editor's window opens: at the lower left of the canvas, clear of the frame the story is in, and inside the
/// canvas where its size lets it.
fn opening_place(app: &DesignApp) -> serde_json::Value {
    const SIZE: (f32, f32) = (560.0, 520.0);
    const MARGIN: f32 = 16.0;
    match app.main_canvas_rect() {
        Some(canvas) => {
            let x = canvas.min.x + MARGIN;
            let y = (canvas.max.y - SIZE.1 - MARGIN).max(canvas.min.y + MARGIN);
            json!({"panel": PANEL, "x": x, "y": y})
        }
        None => json!({"panel": PANEL}),
    }
}

/// Where the editor's window was when its document stopped being the active one, kept to open it there again.
#[derive(Clone, Copy)]
struct Parked {
    target: Target,
    at: Option<egui::Pos2>,
}

fn parked_id() -> egui::Id {
    egui::Id::unique("story_editor_parked")
}

/// Keeps the editor with its story: it closes with its document or story, and hides while another document is active.
/// The dock draws its panel.
pub fn show(app: &mut DesignApp, ctx: &egui::Context) {
    if let Some(target) = app.story_editor {
        let doc = app.session.documents().iter().find(|d| d.uid == target.doc);
        let active = app.session.active().is_some_and(|st| st.uid == target.doc);
        if doc.is_none() || (active && doc.is_some_and(|d| d.doc.story(target.story).is_none())) {
            app.story_editor = None;
        }
    }
    prune_table_views(app);
    sync_panel(app, ctx);
}

/// The editor's panel follows its story: it closes while another document is active and opens again where it was
/// when that document is back; a panel the person closed closes the editor.
fn sync_panel(app: &mut DesignApp, ctx: &egui::Context) {
    let open = crate::panel_docking::floating_panels(app).iter().any(|p| p == PANEL);
    let parked = ctx.data(|d| d.get_temp::<Parked>(parked_id()));
    let target = app.story_editor;
    if !visible(app) {
        // The body, which moves and follows the focus, does not run while the editor is closed or hidden.
        app.story_editor_view.focus = None;
        app.story_editor_view.focused = None;
    }
    match target {
        None => {
            ctx.data_mut(|d| d.remove::<Parked>(parked_id()));
            if open {
                let _ = crate::panel_docking::command(app, "window.panel.dock", &json!({"panel": PANEL}));
            }
        }
        Some(target) if visible(app) => {
            if open {
                return;
            }
            match parked.filter(|p| p.target == target) {
                Some(p) => {
                    ctx.data_mut(|d| d.remove::<Parked>(parked_id()));
                    let params = match p.at {
                        Some(at) => json!({"panel": PANEL, "x": at.x, "y": at.y}),
                        None => json!({"panel": PANEL}),
                    };
                    let _ = crate::panel_docking::command(app, "window.panel.float", &params);
                }
                // The person closed the window.
                None => app.story_editor = None,
            }
        }
        Some(target) => {
            if open {
                let at = crate::panel_docking::floating_rect(app, PANEL).map(|r| r.min);
                ctx.data_mut(|d| d.insert_temp(parked_id(), Parked { target, at }));
                let _ = crate::panel_docking::command(app, "window.panel.dock", &json!({"panel": PANEL}));
            }
        }
    }
}

/// The editor's contents in its panel.
pub fn body(app: &mut DesignApp, ui: &mut egui::Ui) {
    let Some(s) = Snapshot::of(app) else { return };
    refocus_lost_stop(&mut app.story_editor_view, &s);
    let changes = framework::body(app, ui, &s);
    apply(app, &s, changes);
    keep_memo(app, &s);
}

/// The byte of `text` that `at` puts the caret at, on a character boundary.
fn caret_byte(text: &str, at: CaretAt) -> usize {
    let at = match at {
        CaretAt::Start => 0,
        CaretAt::End => text.len(),
        CaretAt::At(at) => at.min(text.len()),
    };
    (0..=at).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0)
}

/// Whether the rows of `galley` (laid out from `text`) that hold the caret at byte `caret` are its first and its last.
/// A caret at a soft wrap is at the start of the row after it.
fn caret_edges(galley: &egui::Galley, text: &str, caret: usize) -> (bool, bool) {
    let at = char_offsets(text, std::iter::once(caret)).first().copied().unwrap_or(0);
    let rows = galley.rows.len();
    let mut start = 0;
    let mut row = rows.saturating_sub(1);
    for (i, r) in galley.rows.iter().enumerate() {
        let end = start + r.char_count_including_newline().0;
        if at < end {
            row = i;
            break;
        }
        start = end;
    }
    (row == 0, row + 1 >= rows)
}

/// The edit that turns `old` into `new` as one range replacement: the bytes of `old` between their common prefix and
/// suffix, and what replaces them. `None` when they are equal.
///
/// A return typed before a return, or a letter beside the same one, gives the same text at each of these places. The
/// caret (in bytes, `before` the edit and `after` it) tells which one it was, and with it which paragraph or format the
/// story copies. `moved` says that the caret went elsewhere between the two, before the edit. For an undo or redo of the
/// field's last change, `before` is where that change left off and there is no `after`.
fn minimal_edit(old: &str, new: &str, before: Option<usize>, after: Option<usize>, moved: bool) -> Option<(usize, usize, String)> {
    if old == new {
        return None;
    }
    let shorter = old.len().min(new.len());
    let pre = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let suf = old.bytes().rev().zip(new.bytes().rev()).take_while(|(a, b)| a == b).count();
    if pre + suf > shorter {
        let by = old.len().abs_diff(new.len());
        let behind = if new.len() > old.len() { after.and_then(|c| c.checked_sub(by)) } else { after };
        // An edit leaves the caret right after what it put in, or where it took text out. Undo puts back one that can be
        // from an earlier place, so where the caret was comes first unless it moved.
        let starts = if moved {
            [behind, before, after]
        } else if new.len() > old.len() {
            [before, behind, after]
        } else {
            // A forward delete leaves the caret where it was; a backspace, or an undone insert, had it at the end.
            [before.filter(|_| before == after), before.and_then(|c| c.checked_sub(by)), after]
        };
        let fits = |at: &usize| (shorter - suf..=pre).contains(at) && old.is_char_boundary(*at) && new.is_char_boundary(*at);
        if let Some(at) = starts.into_iter().flatten().find(fits) {
            return Some(if new.len() > old.len() { (at, at, new[at..at + by].to_owned()) } else { (at, at + by, String::new()) });
        }
    }
    let pre = (0..=pre).rev().find(|&i| old.is_char_boundary(i) && new.is_char_boundary(i)).unwrap_or(0);
    let suf = suf.min(shorter - pre);
    let suf = (0..=suf).rev().find(|&k| old.is_char_boundary(old.len() - k) && new.is_char_boundary(new.len() - k)).unwrap_or(0);
    Some((pre, old.len() - suf, new[pre..new.len() - suf].to_string()))
}

/// The depth ruler of the field over `text` in `bar`, beside the text laid out as `galley` from screen y `top`: its
/// strip, and a tick and a label at the row each mark's line starts on.
fn paint_ruler(
    painter: &egui::Painter,
    unit: designcraft_geom::Unit,
    text: &str,
    depths: &[(usize, f64)],
    bar: egui::Rect,
    galley: &egui::Galley,
    top: f32,
) {
    let t = Tokens::get(painter.ctx());
    painter.rect_filled(bar, 0.0, t.ruler);
    let ticks = depth_ticks(depths, unit.ruler_ticks(1.0).0);
    let rows = start_rows(galley, &char_offsets(text, ticks.iter().map(|tick| tick.0)));
    let marks = ticks.iter().zip(rows).map(|(&(_, depth), row)| (top + row.1, depth));
    for (y, depth) in spaced_marks(marks, RULER_LABEL_GAP) {
        painter.line_segment([pos2(bar.max.x - 8.0, y), pos2(bar.max.x, y)], egui::Stroke::new(1.0, t.ruler_tick));
        painter.text(
            pos2(bar.min.x + 2.0, y - 1.0),
            egui::Align2::LEFT_BOTTOM,
            crate::canvas::fmt_tick(unit.from_pt(depth)),
            egui::FontId::proportional(RULER_LABEL_SIZE),
            t.ruler_text,
        );
    }
}

/// The style name column's width for a saved or dragged `width`: kept between the narrowest and
/// widest the bar allows, and the starting width when `width` is not a number.
pub(crate) fn style_column_width(width: f32) -> f32 {
    if width.is_finite() { width.clamp(STYLE_COLUMN_RANGE.0, STYLE_COLUMN_RANGE.1) } else { STYLE_COLUMN_WIDTH }
}

/// Where the paragraph break marks go, in galley coordinates, with the corner of the mark at that
/// point: just after the last row of every paragraph that a paragraph break ends, past any spaces at
/// its end. A right-to-left paragraph ends on the left, so its mark goes left of the row.
fn paragraph_mark_spots(galley: &egui::Galley) -> Vec<(egui::Pos2, egui::Align2)> {
    galley
        .rows
        .iter()
        .filter(|row| row.ends_with_newline)
        .map(|row| {
            let rect = row.rect();
            if row.rtl_paragraph {
                (pos2(rect.min.x - 1.0, rect.min.y), egui::Align2::RIGHT_TOP)
            } else {
                (pos2(rect.max.x + 1.0, rect.min.y), egui::Align2::LEFT_TOP)
            }
        })
        .collect()
}

/// The depth ruler's values: for each composed line that fits, its first byte and how deep the
/// story's text fills its frames at that line (points). Each line covers the band of its column
/// from one leading above its bottom (its ascent and descent when larger) to its bottom; the depth
/// is the height of the bands covered so far, added up over the story's columns and threaded
/// frames. A line set below the line before it in the same column also covers the space between
/// them (paragraph spacing, or the room a wrap object takes). Lines set side by side in one column
/// (the sub-columns of a split paragraph, or text on both sides of a wrap object) cover one band,
/// so they count once.
fn line_depths(cs: &ComposedStory) -> Vec<(usize, f64)> {
    let mut out = Vec::new();
    let mut depth = 0.0;
    for ft in &cs.frames {
        let mut covered: std::collections::BTreeMap<u32, Vec<(f64, f64)>> = std::collections::BTreeMap::new();
        let mut before: Option<(u32, f64)> = None;
        for line in &ft.lines {
            let bottom = line.baseline + line.descent;
            let mut top = bottom - line.leading.max(line.ascent + line.descent);
            if let Some((column, above)) = before
                && column == line.column
                && above < top
            {
                top = above;
            }
            before = Some((line.column, bottom));
            if top.is_finite() && bottom > top {
                depth += cover(covered.entry(line.column).or_default(), top, bottom);
            }
            out.push((line.range.start, depth));
        }
    }
    out
}

/// Adds the band `top..bottom` to `bands` (sorted, apart from one another) and returns the height
/// it covers that `bands` did not.
fn cover(bands: &mut Vec<(f64, f64)>, top: f64, bottom: f64) -> f64 {
    let overlap: f64 = bands.iter().map(|&(a, b)| (b.min(bottom) - a.max(top)).max(0.0)).sum();
    let (mut a, mut b) = (top, bottom);
    bands.retain(|&(s, e)| {
        let touches = s <= b + 1e-6 && e >= a - 1e-6;
        if touches {
            (a, b) = (a.min(s), b.max(e));
        }
        !touches
    });
    let at = bands.partition_point(|&(s, _)| s < a);
    bands.insert(at, (a, b));
    (bottom - top - overlap).max(0.0)
}

/// The depth ruler's marks, one at the first line whose depth reaches each multiple of `step`
/// (points): `(line's first byte, the multiple)`. A line that passes several multiples takes the
/// deepest.
fn depth_ticks(depths: &[(usize, f64)], step: f64) -> Vec<(usize, f64)> {
    if !(step.is_finite() && step > 0.0) {
        return Vec::new();
    }
    let mut out: Vec<(usize, f64)> = Vec::new();
    let mut reached = 0.0;
    for &(at, depth) in depths {
        if !depth.is_finite() {
            continue;
        }
        let n = (depth / step).floor();
        if n > reached {
            reached = n;
            out.push((at, n * step));
        }
    }
    out
}

/// The depth ruler's marks `(y, depth)` (y ascending) that are drawn: of the marks on one editor
/// row only the deepest, and a mark on a later row only when it is at least `gap` below the one
/// drawn before it.
fn spaced_marks(marks: impl Iterator<Item = (f32, f64)>, gap: f32) -> Vec<(f32, f64)> {
    let mut out: Vec<(f32, f64)> = Vec::new();
    for mark in marks {
        match out.last_mut() {
            Some(last) if (mark.0 - last.0).abs() < 0.5 => *last = mark,
            Some(last) if mark.0 - last.0 < gap => {}
            _ => out.push(mark),
        }
    }
    out
}

/// The editor rows `(top, bottom)` (galley coordinates) that the characters `cis` (ascending) start
/// lines on, in one pass over the rows: at a soft wrap, the row a character starts rather than the
/// end of the row before.
fn start_rows(galley: &egui::Galley, cis: &[usize]) -> Vec<(f32, f32)> {
    let mut rows = galley.rows.iter().peekable();
    let mut start = 0;
    let mut out = Vec::with_capacity(cis.len());
    for &ci in cis {
        while let Some(row) = rows.peek() {
            let end = start + row.char_count_including_newline().0;
            if ci < end || rows.len() == 1 {
                break;
            }
            start = end;
            rows.next();
        }
        out.push(rows.peek().map_or((0.0, 0.0), |row| (row.min_y(), row.max_y())));
    }
    out
}

/// Character indices of the byte offsets `bytes` (ascending) in `text`, for the editor's cursors.
fn char_offsets(text: &str, bytes: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut chars = text.char_indices().peekable();
    let mut count = 0;
    let mut out = Vec::new();
    for byte in bytes {
        while chars.next_if(|&(i, _)| i < byte).is_some() {
            count += 1;
        }
        out.push(count);
    }
    out
}

/// Vertical offset of the first laid-out row of each paragraph, from `(row y, row ends with a newline)` in layout
/// order. A paragraph that wraps spans several rows, so counting characters per line drifts from what the editor
/// draws; the rows themselves are the truth.
fn paragraph_start_offsets(rows: impl Iterator<Item = (f32, bool)>) -> Vec<f32> {
    let mut starts = Vec::new();
    let mut at_start = true;
    for (y, ends_with_newline) in rows {
        if at_start {
            starts.push(y);
        }
        at_start = ends_with_newline;
    }
    starts
}

/// The editor's body on the craft UI framework, while it is installed. Each text field is one app-defined component that
/// holds its text part and paints the style name column, its bar, the depth ruler and the overset line beside the rows
/// the text part laid out. A story without tables is one such field filling the panel; a story with tables lists its
/// blocks in a scroll container: text blocks, and for each table its header line, its cell fields and a closing rule.
/// The OVERSET line under them is framework text.
mod framework {
    use super::{
        Arrange, CHUNK_CELLS, CellAddr, CellItem, CellSpot, Changes, Fallback, Field, FieldEdit, Item, LABEL_HEIGHT, LABEL_SIZE, Lister, OVERSET_RED,
        PendingFocus, RULER_WIDTH, Reveal, STYLE_BAR_WIDTH, Snapshot, Stop, TEXT_ROWS, TableItem, View, blocks, caret_byte, caret_edges, cell_item,
        char_offsets, minimal_edit, paint_ruler, paragraph_start_offsets, start_rows, style_column_width,
    };
    use crate::DesignApp;
    use crate::theme::Tokens;
    use craft_behavior::{CursorIcon, Metrics, MoveMods, NavMove, PartKey, PlainText, PressPhase, Proposal, Sense};
    use craft_theme::variant::Tone;
    use craft_ui_widgets::contract::{
        Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, Focus as _, Input, Lazy, MeasureCx, Name, NoValue, Outcome,
        PaintUi, PartsCx, Pointer as _, Props as _, Remember as _, Role, Scroll, Show as _, ShowContainer as _, Sizing,
    };
    use craft_ui_widgets::controls::disclosure::DisclosureGlyph;
    use craft_ui_widgets::display::{Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::menu::Menu;
    use craft_ui_widgets::primitives::{TextKey, TextLayout, TextOptions, TextRun, Wrap};
    use craft_ui_widgets::runtime::commands::EditCommand;
    use craft_ui_widgets::runtime::focus::{FocusRequest, KeepKeys, KeyUse};
    use craft_ui_widgets::runtime::keys::intents_of;
    use craft_ui_widgets::style::{ComponentStyle, StyleCx, TypeRole};
    use egui::{FontId, Pos2, Rect, Response, Stroke, Vec2, pos2, vec2};

    const TEXT: PartKey = PartKey::new("text");
    const BAR: PartKey = PartKey::new("bar");
    const STYLE: PartKey = PartKey::new("style");
    /// The least room the text takes beside the columns, in screen points.
    const LEAST_TEXT: Vec2 = Vec2::new(120.0, 60.0);
    /// Room a text field takes beyond its laid-out rows: the text part's one-point margin above and below.
    const TEXT_SLACK: f32 = 2.0;
    /// Height of a table block's header line and of a graphic cell's line, in screen points.
    const LINE_HEIGHT: f32 = 22.0;
    /// Size of the text on those lines, in points.
    const LINE_TEXT_SIZE: f32 = 13.0;
    /// Side of the table icon on a header line, in screen points.
    const ICON: f32 = 16.0;
    /// Height of the rule that closes a table block, the rule centred in it, in screen points.
    const RULE_ROOM: f32 = 7.0;

    fn text_key() -> TextKey<String> {
        TextKey::new(TEXT)
    }

    /// The look of the editor's fields and lines: no surface of their own; the text parts and the columns are the body.
    #[derive(Clone, Debug, PartialEq)]
    pub(super) struct StoryTextStyle;

    impl ComponentStyle for StoryTextStyle {
        fn metrics(&self) -> Metrics {
            Metrics::new()
        }
    }

    /// A drag of the bar: the column's width and the pointer's x where it started.
    #[derive(Clone, Default)]
    struct Held {
        drag: Option<(f32, f32)>,
    }

    /// Whether the caret was on the text's first row and on its last, as the last pass laid the text out: an Up or
    /// Down there leaves the field. And the byte the caret was at, from which the next pass's edit starts.
    #[derive(Clone, Default)]
    struct Edges {
        first: bool,
        last: bool,
        caret: Option<usize>,
    }

    /// The last change a field made to its text, kept for the undo or redo that reverses it.
    #[derive(Clone, Copy)]
    struct LastChange {
        /// The byte the change left off at: after what it put in, or where it took text out.
        end: usize,
        /// The caret after the pass that made it.
        caret: Option<usize>,
        /// It was an undo, so a redo reverses it; an undo reverses any other change.
        undone: bool,
    }

    /// Whether the event moves the caret: a key or a press of the pointer.
    fn moves_caret(event: &egui::Event) -> bool {
        use egui::{Event, Key};
        matches!(
            event,
            Event::PointerButton { pressed: true, .. }
                | Event::Key {
                    key: Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown,
                    pressed: true,
                    ..
                }
        )
    }

    /// Whether the event types or deletes. A paste, a cut and an input method's commit don't count: the field does those
    /// before it reads any key, so the caret has not moved for them.
    fn types(event: &egui::Event) -> bool {
        use egui::{Event, Key};
        matches!(event, Event::Text(_) | Event::Key { key: Key::Enter | Key::Backspace | Key::Delete, pressed: true, .. })
    }

    /// The caret `at` in `text` taken through the moves among `events`, or with `back` to where it was before them.
    /// `None` when they don't tell: a move other than a plain Left or Right, or right-to-left text, where those go by
    /// sight.
    fn step_caret(text: &str, mut at: usize, events: &[egui::Event], back: bool) -> Option<usize> {
        use egui::{Event, Key};
        use unicode_bidi::BidiClass;
        if text.chars().any(|c| matches!(unicode_bidi::bidi_class(c), BidiClass::R | BidiClass::AL)) {
            return None;
        }
        let mut moves: Vec<_> = events.iter().filter(|event| moves_caret(event)).collect();
        if back {
            moves.reverse();
        }
        for event in moves {
            let Event::Key { key: key @ (Key::ArrowLeft | Key::ArrowRight), modifiers, .. } = event else { return None };
            if !modifiers.is_none() {
                return None;
            }
            at = if (*key == Key::ArrowRight) != back {
                at + text.get(at..)?.chars().next().map_or(0, char::len_utf8)
            } else {
                at - text.get(..at)?.chars().next_back().map_or(0, char::len_utf8)
            };
        }
        Some(at)
    }

    /// What `minimal_edit` reads this pass's change of `old` into `new` by: the caret the edit started from, the caret it
    /// left, and whether the caret went elsewhere between the two, before the edit. `before` and `after` are the field's
    /// caret before and after the pass, `events` its raw input, since a field takes the keys it acts on out of the
    /// events, `history` whether it undid or redid, and `last` the field's last change.
    fn edit_carets(
        events: &[egui::Event],
        (old, new): (&str, &str),
        before: Option<usize>,
        after: Option<usize>,
        (history, last): (Option<bool>, Option<LastChange>),
    ) -> (Option<usize>, Option<usize>, bool) {
        if let Some(undo) = history {
            return match last {
                // It reverses the last change, which was where that change left off, wherever the caret is now and
                // whichever caret the field puts back.
                Some(last) if last.undone != undo => (Some(last.end), None, false),
                // It goes further back. The caret tells nothing about that once it has moved.
                _ => (before.filter(|&at| last.is_none_or(|last| last.caret == Some(at))), after, false),
            };
        }
        let Some(first) = events.iter().position(types) else { return (before, after, false) };
        let (lead, rest) = events.split_at(first);
        let moved = lead.iter().any(moves_caret);
        // A move after the typing takes the caret away from where the edit left it.
        if rest.iter().any(moves_caret) {
            let start = if moved { before.and_then(|at| step_caret(old, at, lead, false)) } else { before };
            if let Some(start) = start {
                let forward = matches!(rest.first(), Some(egui::Event::Key { key: egui::Key::Delete, .. }));
                return (Some(start), forward.then_some(start), false);
            }
            if let Some(end) = after.and_then(|at| step_caret(new, at, rest, true)) {
                return (before, Some(end), true);
            }
        }
        (before, after, moved)
    }

    /// What a field reports: the text's edit, the column width the bar was dragged to in this pass, whether Up (`false`)
    /// or Down (`true`) left the field at its first or last row, and whether it holds the focus.
    #[derive(Debug)]
    pub(super) struct StoryTextOutput {
        pub(super) edit: EditResponse<String>,
        /// Where the caret was before this pass, in bytes.
        pub(super) caret_before: Option<usize>,
        /// `Some(true)` when this pass undid in the field, `Some(false)` when it redid.
        pub(super) history: Option<bool>,
        pub(super) width: Option<f32>,
        pub(super) cross: Option<bool>,
        pub(super) focused: bool,
    }

    impl Outcome for StoryTextOutput {
        type Value = String;

        fn response(&self) -> &Response {
            &self.edit.response
        }
    }

    /// Where a field's or line's columns are: the style names and their bar while the column shows, the depth ruler
    /// while it shows, and the text in the rest, left to right, `indent` in from the ruler.
    struct Geometry {
        column: Option<Rect>,
        bar: Option<Rect>,
        ruler: Option<Rect>,
        text: Rect,
    }

    fn geometry(view: &View, rect: Rect, indent: f32) -> Geometry {
        let mut x = rect.min.x;
        let mut take = |width: Option<f32>| {
            width.map(|width| {
                let taken = Rect::from_x_y_ranges(x..=(x + width).min(rect.max.x), rect.y_range());
                x = taken.max.x;
                taken
            })
        };
        let column = take(view.style_width);
        let bar = take(view.style_width.map(|_| STYLE_BAR_WIDTH));
        let ruler = take(view.ruler.then_some(RULER_WIDTH));
        let x = (x + indent).min(rect.max.x);
        let text = Rect::from_x_y_ranges(x..=rect.max.x, rect.y_range());
        Geometry { column, bar, ruler, text }
    }

    /// The height of a field's label line: a cell's name above its text.
    fn caption_height(field: &Field) -> f32 {
        if field.caption.is_some() { LABEL_HEIGHT } else { 0.0 }
    }

    /// Where the text part goes in the text column `column` of a field showing `value`: under the label line, and, while
    /// paragraph marks show, clear of the gutter they are drawn in.
    fn text_rect(view: &View, field: &Field, value: &str, column: Rect) -> Rect {
        let mut text_rect = column;
        text_rect.min.y = (text_rect.min.y + caption_height(field)).min(text_rect.max.y);
        if view.marks {
            let gutter = view.size.round();
            // Keep the right gutter. Reserve space on the left only if a paragraph with a break can end there.
            // The laid-out rows still decide where each mark goes, including neutral rows that follow RTL text.
            let rtl_break = value.rsplit_once('\n').is_some_and(|(marked, _)| {
                !marked.is_ascii() && marked.split('\n').any(|para| unicode_bidi::get_base_direction(para) == unicode_bidi::Direction::Rtl)
            });
            text_rect.max.x = (text_rect.max.x - gutter).max(text_rect.min.x);
            if rtl_break {
                // Leave a font-size worth of editing room when possible. In a narrower column,
                // let the clip trim the optional mark rather than taking space from the text.
                let left_gutter = (text_rect.width() - gutter).clamp(0.0, gutter);
                text_rect.min.x += left_gutter;
            }
        }
        text_rect
    }

    /// Each paragraph's style name and the screen y of the first row it is laid out on.
    fn labels<'s>(field: &'s Field, layout: &TextLayout, origin: Pos2) -> impl Iterator<Item = (&'s String, f32)> {
        let starts = paragraph_start_offsets(layout.galley.rows.iter().map(|row| (row.pos.y, row.ends_with_newline)));
        field.styles.iter().zip(starts).map(move |(name, y)| (name, origin.y + y))
    }

    /// The overset line across the text, and the ruler when it shows, at screen y `y`.
    fn paint_overset(painter: &egui::Painter, g: &Geometry, y: f32) {
        let x0 = g.ruler.map_or(g.text.min.x, |ruler| ruler.min.x);
        painter.line_segment([pos2(x0, y), pos2(g.text.max.x, y)], Stroke::new(1.5, OVERSET_RED));
    }

    /// A text field of the editor: a text block of the story, or a table cell's text, beside its paragraphs' style names
    /// and, for the story's text, its depth ruler. The text part is the framework's multi-line text at the editor's text
    /// size; the columns are painted at the rows it laid out this pass. The bar between the names and the text resizes
    /// the column with the pointer; the column's width is also a View menu command, so the bar takes no keys, as the
    /// native bar takes none.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(content_painter)]
    pub(super) struct StoryText<'a> {
        #[common]
        common: Common,
        value: Bind<'a, String>,
        view: &'a View,
        field: &'a Field,
        /// The bar's accessible name: the first field's bar is a node of its own; the others' bars only drag.
        divider: Option<String>,
        /// The field fills the room it is given, as the one text of a story without tables does; otherwise it is as
        /// tall as its text, at least one row.
        fill: bool,
        /// The byte the caret is put at in this pass, when a focus move lands here.
        caret: Option<usize>,
        caret_before: Option<usize>,
        history: Option<bool>,
        width: Option<f32>,
        cross: Option<bool>,
    }

    impl Component for StoryText<'_> {
        const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
        const INPUT: Input = Input::Text;
        const OVERLAYS: bool = false;
        type Style = StoryTextStyle;
        type Output = StoryTextOutput;

        fn style(_: &StyleCx<'_>, _: StoryTextStyleKey) -> StoryTextStyle {
            StoryTextStyle
        }

        fn sense(&self) -> Sense {
            Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
        }

        /// A filling field takes the room it is given; at least the columns and a little text. Any other field is the
        /// height of its text wrapped at the width it is offered.
        fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
            let ruler = if self.view.ruler { RULER_WIDTH } else { 0.0 };
            let columns = self.view.style_width.map_or(0.0, |w| w + STYLE_BAR_WIDTH) + ruler + self.field.indent;
            if self.fill {
                if let Proposal::Size(room) = cx.proposal
                    && room.x.is_finite()
                    && room.y.is_finite()
                {
                    return room;
                }
                return vec2(columns + LEAST_TEXT.x, LEAST_TEXT.y);
            }
            let offered = cx.room.filter(|width| width.is_finite()).or(match cx.proposal {
                Proposal::Width(width) if width.is_finite() => Some(width),
                Proposal::Size(room) if room.x.is_finite() => Some(room.x),
                _ => None,
            });
            let width = offered.unwrap_or(columns + LEAST_TEXT.x);
            let value = cx.value().map_or("", String::as_str);
            let g = geometry(self.view, Rect::from_min_size(Pos2::ZERO, vec2(width, 0.0)), self.field.indent);
            let wrap_at = text_rect(self.view, self.field, value, g.text).width().max(1.0);
            // The text part sets the text in the body role's face at the editor's size.
            let base = cx.tokens.typography.get(TypeRole::Body).size;
            let scale = if base > 0.0 { self.view.size / base } else { 1.0 };
            let line = cx.layout_at(&TextRun::new("M").role(TypeRole::Body).size_scale(scale), f32::INFINITY).size().y;
            let tall = cx.layout_at(&TextRun::new(value).role(TypeRole::Body).size_scale(scale).wrap(Wrap::Wrap), wrap_at).size().y;
            vec2(width, caption_height(self.field) + tall.max(line) + TEXT_SLACK)
        }

        fn height_follows_width(&self) -> bool {
            !self.fill
        }

        fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
            // Looked at here, before the text part takes its commands. The keys and the menu bar both end up as these,
            // and the pass that runs one has no input that tells.
            let mut intents = intents_of(cx.ui.ctx(), Some(cx.id), false);
            while let Some(command) = intents.take_edit() {
                match command {
                    EditCommand::Undo => self.history = Some(true),
                    EditCommand::Redo => self.history = Some(false),
                    _ => {}
                }
            }
            let g = geometry(self.view, cx.content_rect, self.field.indent);
            if let Some(bar) = g.bar {
                let _ = cx.part(BAR, bar).sense(Sense::DRAG).cursor(CursorIcon::ResizeHorizontal).drag_cursor(CursorIcon::ResizeHorizontal);
            }
            let mut options = TextOptions::new();
            if self.fill {
                options.lines = Some(TEXT_ROWS);
            } else {
                options.lines = Some(1);
                options.wraps = true;
            }
            options.size = Some(self.view.size);
            // The text starts at the top of the field, beside the style names and the ruler that follow its rows.
            options.top = true;
            // The editor has no edit menu of its own, as the native editor has none.
            options.own_menu = true;
            options.caret = self.caret;
            if let Some(value) = cx.value() {
                let rect = text_rect(self.view, self.field, value, g.text);
                cx.text(text_key(), rect, &PlainText, value, &options);
            }
        }

        fn bind(&mut self) -> Option<BindMut<'_, String>> {
            Some(self.value.reborrow())
        }

        /// A plain Up with the caret on the first row, or Down on the last, as the last pass laid the text out, leaves the
        /// field: the body moves the focus to the stop before or after it. A drag of the bar sets the column's width:
        /// the width it had when the drag started plus how far the pointer has moved since, so the bar comes back with the
        /// pointer after the drag passes the narrowest or widest width.
        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            let edges = cx.memory::<Edges>().clone();
            self.caret_before = edges.caret;
            if cx.is_focused() {
                let leaves = |mv: NavMove, mods: MoveMods| {
                    mods == MoveMods::PLAIN && ((mv == NavMove::Up && edges.first) || (mv == NavMove::Down && edges.last))
                };
                self.cross = cx.intents().take_move_where(leaves).map(|(mv, _)| mv == NavMove::Down);
            }
            let caret = cx.edit_response().caret;
            let now = match (caret, cx.text(&text_key()).and_then(|outcome| outcome.layout.as_ref())) {
                (Some(caret), Some(layout)) => {
                    let (first, last) = caret_edges(&layout.galley, layout.full(), caret);
                    Edges { first, last, caret: Some(caret) }
                }
                _ => Edges { caret, ..Edges::default() },
            };
            *cx.memory::<Edges>() = now;
            let Some(width) = self.view.style_width else { return };
            let mut held = cx.memory::<Held>().clone();
            let to = |held: &Held, x: f32| held.drag.map(|(width, origin)| style_column_width(width + x - origin));
            match cx.part(BAR).press.phase {
                PressPhase::DragStart { start, pos, .. } => {
                    held.drag = Some((width, start.origin.x));
                    self.width = to(&held, pos.x);
                }
                PressPhase::Drag { pos, .. } => self.width = to(&held, pos.x),
                PressPhase::Release { .. } => held.drag = None,
                _ => {}
            }
            *cx.memory::<Held>() = held;
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let content = ui.content_painter(cx);
            let painter = &content.painter;
            let t = Tokens::get(painter.ctx());
            let g = geometry(self.view, cx.content_rect, self.field.indent);
            if let Some(bar) = g.bar {
                let part = cx.part(BAR);
                let lit = part.hovered || part.press.phase.is_drag();
                let line = Rect::from_center_size(bar.center(), vec2(1.0, bar.height()));
                painter.rect_filled(line, 0.0, if lit { t.text_dim } else { t.section_divider });
            }
            if let Some(caption) = &self.field.caption {
                let galley = crate::rtl::truncated(painter.ctx(), caption, FontId::proportional(LABEL_SIZE), t.text_dim, g.text.width());
                painter.galley(pos2(g.text.min.x, cx.content_rect.min.y), galley, t.text_dim);
            }
            let Some(outcome) = cx.text(&text_key()) else { return };
            let Some(layout) = outcome.layout.as_ref() else { return };
            let origin = outcome.origin;
            if let Some(column) = g.column {
                for (name, y) in labels(self.field, layout, origin) {
                    let galley = crate::rtl::truncated(painter.ctx(), name, FontId::proportional(LABEL_SIZE), t.text_dim, column.width());
                    painter.galley(pos2(column.min.x, y), galley, t.text_dim);
                }
            }
            // The ruler and the overset line place the composed story's offsets on the rows: not in a pass whose typing
            // the story does not hold yet, whose rows show other text.
            if layout.full() != self.field.text {
                return;
            }
            let overset_y = self.field.overset.map(|o| {
                let at = char_offsets(&self.field.text, std::iter::once(o));
                origin.y + start_rows(&layout.galley, &at).first().map_or(0.0, |row| row.0)
            });
            if let (Some(ruler), Some(depths)) = (g.ruler, self.field.depths.as_ref()) {
                let bottom = overset_y.unwrap_or(origin.y + layout.galley.size().y);
                let bar = Rect::from_min_max(pos2(ruler.min.x, origin.y), pos2(ruler.max.x, bottom));
                paint_ruler(painter, self.view.unit, &self.field.text, depths, bar, &layout.galley, origin.y);
            }
            // A ¶ past each paragraph's last row, in the faint text, while the View menu shows them.
            if self.view.marks {
                let font = FontId::proportional(self.view.size);
                let marks = painter.with_clip_rect(g.text);
                for (at, align) in super::paragraph_mark_spots(&layout.galley) {
                    marks.text(origin + at.to_vec2(), align, super::PARAGRAPH_MARK, font.clone(), t.text_dim);
                }
            }
            // The overset line: across the text, and the ruler when it shows, above the first character that doesn't fit.
            if let Some(y) = overset_y {
                paint_overset(painter, &g, y);
            }
        }

        /// The first field's bar, and each style name the column shows, as nodes of their own.
        fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
            let g = geometry(self.view, cx.content_rect, self.field.indent);
            if let (Some(bar), Some(divider)) = (g.bar, self.divider.as_ref()) {
                let node = access.node(BAR, Role::SPLITTER);
                node.name = Name::Text(divider.clone());
                node.bounds(bar);
            }
            let (Some(column), Some(outcome)) = (g.column, cx.text(&text_key())) else { return };
            let Some(layout) = outcome.layout.as_ref() else { return };
            for (at, (name, y)) in labels(self.field, layout, outcome.origin).enumerate() {
                let rect = Rect::from_min_size(pos2(column.min.x, y), vec2(column.width(), LABEL_HEIGHT));
                if !rect.intersects(cx.rect) {
                    continue;
                }
                let node = access.node(STYLE.at(at as u64), Role::LABEL);
                node.name = Name::Text(name.clone());
                node.bounds(rect.intersect(cx.rect));
            }
        }

        fn finish(self, cx: Cx<'_, Self>) -> StoryTextOutput {
            StoryTextOutput {
                edit: cx.edit_response(),
                caret_before: self.caret_before,
                history: self.history,
                width: self.width,
                cross: self.cross,
                focused: cx.is_focused(),
            }
        }
    }

    /// A line laid out on the editor's columns, in the faint text: a graphic cell's name above `Graphic cell`, or a
    /// nested table's reason line with no label line.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(content_painter)]
    pub(super) struct BlockLine<'a> {
        #[common]
        common: Common,
        view: &'a View,
        /// The label line above the text, at the label size; none when empty.
        caption: &'a str,
        text: &'a str,
        indent: f32,
    }

    impl BlockLine<'_> {
        fn caption_height(&self) -> f32 {
            if self.caption.is_empty() { 0.0 } else { LABEL_HEIGHT }
        }
    }

    impl Component for BlockLine<'_> {
        const ROLE: Role = Role::LABEL;
        const PARTS: bool = false;
        const STOPS: bool = false;
        const INPUT: Input = Input::Display;
        const OVERLAYS: bool = false;
        type Style = StoryTextStyle;
        type Output = Response;

        fn style(_: &StyleCx<'_>, _: BlockLineStyleKey) -> StoryTextStyle {
            StoryTextStyle
        }

        fn sense(&self) -> Sense {
            Sense::empty()
        }

        fn fills(&self) -> Option<craft_behavior::Axis> {
            Some(craft_behavior::Axis::X)
        }

        fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
            vec2(LEAST_TEXT.x, self.caption_height() + LINE_HEIGHT)
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let content = ui.content_painter(cx);
            let painter = &content.painter;
            let t = Tokens::get(painter.ctx());
            let rect = cx.content_rect;
            let g = geometry(self.view, rect, self.indent);
            if !self.caption.is_empty() {
                let caption = crate::rtl::truncated(painter.ctx(), self.caption, FontId::proportional(LABEL_SIZE), t.text_dim, g.text.width());
                painter.galley(pos2(g.text.min.x, rect.min.y), caption, t.text_dim);
            }
            let top = rect.min.y + self.caption_height();
            let row = Rect::from_x_y_ranges(g.text.x_range(), top..=rect.max.y.max(top));
            let galley = crate::rtl::truncated(painter.ctx(), self.text, FontId::proportional(LINE_TEXT_SIZE), t.text_dim, row.width());
            painter.galley(pos2(row.min.x, row.center().y - galley.size().y / 2.0), galley, t.text_dim);
        }

        fn finish(self, cx: Cx<'_, Self>) -> Response {
            cx.response.clone()
        }
    }

    /// Where the pieces of a table's header row go in its text column `row`: the disclosure triangle, the table icon
    /// and the label after them, mirrored in a right-to-left interface; and the span from the triangle to the label's
    /// end, which a primary click toggles.
    struct HeaderPlaces {
        triangle: Rect,
        icon: Rect,
        label: Pos2,
        galley: std::sync::Arc<egui::Galley>,
        span: Rect,
    }

    fn header_places(ctx: &egui::Context, row: Rect, label: &str, ink: egui::Color32, rtl: bool) -> HeaderPlaces {
        const GAP: f32 = 4.0;
        let square = |x: f32| Rect::from_min_size(pos2(x, row.center().y - ICON / 2.0), Vec2::splat(ICON));
        let room = (row.width() - 2.0 * (ICON + GAP)).max(0.0);
        let galley = crate::rtl::truncated(ctx, label, FontId::proportional(LINE_TEXT_SIZE), ink, room);
        let y = row.center().y - galley.size().y / 2.0;
        let (triangle, icon, label) = if rtl {
            let triangle = square(row.max.x - ICON);
            let icon = square(triangle.min.x - GAP - ICON);
            (triangle, icon, pos2(icon.min.x - GAP - galley.size().x, y))
        } else {
            let triangle = square(row.min.x);
            let icon = square(triangle.max.x + GAP);
            (triangle, icon, pos2(icon.max.x + GAP, y))
        };
        let span = triangle.union(Rect::from_min_size(label, galley.size())).union(Rect::from_x_y_ranges(triangle.x_range(), row.y_range()));
        HeaderPlaces { triangle, icon, label, galley, span }
    }

    /// What a table's header row reports: the expanded state a key or a click asked for, whether Up (`false`) or Down
    /// (`true`) left it, and whether it holds the focus. Its response is the opener of the table's context menu.
    #[derive(Debug)]
    pub(super) struct HeaderOutput {
        pub(super) response: Response,
        pub(super) set: Option<bool>,
        pub(super) cross: Option<bool>,
        pub(super) focused: bool,
    }

    impl Outcome for HeaderOutput {
        type Value = NoValue;

        fn response(&self) -> &Response {
            &self.response
        }
    }

    /// A table block's header row: the disclosure triangle, the table icon and the table's size, with its anchor
    /// paragraph's style in the column and the overset line above it while the story's text stops fitting at the table.
    /// It is one focus stop, a tree item with the expanded state. A primary click on the triangle or the label, Enter
    /// and Space toggle the block; Right Arrow expands it and Left Arrow collapses it (swapped in a right-to-left
    /// interface); Up and Down leave it for the stop before or after it. A table nested too deep to show has no
    /// triangle and does not expand. A secondary click on the row, Shift+F10 and the Menu key open its context menu,
    /// which hangs from the row's response.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(content_painter)]
    pub(super) struct TableHeader<'a> {
        #[common]
        common: Common,
        view: &'a View,
        table: &'a TableItem,
        set: Option<bool>,
        cross: Option<bool>,
    }

    impl TableHeader<'_> {
        fn places(&self, cx: &Cx<'_, Self>) -> (Geometry, HeaderPlaces) {
            let g = geometry(self.view, cx.content_rect, self.table.indent());
            let ink = Tokens::get(&cx.ctx).text;
            let places = header_places(&cx.ctx, g.text, &self.table.header, ink, cx.env.direction().is_rtl());
            (g, places)
        }
    }

    impl Component for TableHeader<'_> {
        const ROLE: Role = Role::TREE_ITEM;
        const PARTS: bool = false;
        const OVERLAYS: bool = false;
        const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_moves();
        type Style = StoryTextStyle;
        type Output = HeaderOutput;

        fn style(_: &StyleCx<'_>, _: TableHeaderStyleKey) -> StoryTextStyle {
            StoryTextStyle
        }

        fn sense(&self) -> Sense {
            Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
        }

        fn fills(&self) -> Option<craft_behavior::Axis> {
            Some(craft_behavior::Axis::X)
        }

        fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
            vec2(LEAST_TEXT.x, LINE_HEIGHT)
        }

        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            let mut expanded = self.table.view.expanded;
            let start = expanded;
            if let Some(activation) = cx.activation() {
                let released = match cx.press().phase {
                    PressPhase::Release { pos, .. } => Some(pos),
                    _ => None,
                };
                if activation.by_key || released.is_none_or(|pos| self.places(cx).1.span.contains(pos)) {
                    expanded = !expanded;
                }
            }
            let ours =
                |mv: NavMove, mods: MoveMods| mods == MoveMods::PLAIN && matches!(mv, NavMove::Up | NavMove::Down | NavMove::Back | NavMove::Forward);
            while let Some((mv, _)) = cx.intents().take_move_where(ours) {
                match mv {
                    NavMove::Forward => expanded = true,
                    NavMove::Back => expanded = false,
                    _ => self.cross = Some(mv == NavMove::Down),
                }
            }
            if expanded != start && !self.table.deep {
                self.set = Some(expanded);
            }
        }

        fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
            if !self.table.deep {
                access.expanded(self.set.unwrap_or(self.table.view.expanded));
            }
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let (g, places) = self.places(cx);
            let content = ui.content_painter(cx);
            let painter = &content.painter;
            let t = Tokens::get(painter.ctx());
            let rect = cx.content_rect;
            if let Some(column) = g.column {
                let galley = crate::rtl::truncated(painter.ctx(), &self.table.style, FontId::proportional(LABEL_SIZE), t.text_dim, column.width());
                painter.galley(pos2(column.min.x, rect.center().y - galley.size().y / 2.0), galley, t.text_dim);
            }
            if !self.table.deep {
                let open = if self.set.unwrap_or(self.table.view.expanded) { 1.0 } else { 0.0 };
                let points = DisclosureGlyph::new(open).path(places.triangle, cx.env.direction());
                painter.add(egui::Shape::convex_polygon(points, t.text_dim, Stroke::NONE));
            }
            crate::icons::paint_with(&content, places.icon, "panel-table", t.text_dim);
            painter.galley(places.label, places.galley, t.text);
            if self.table.overset {
                paint_overset(painter, &g, rect.min.y + 1.0);
            }
        }

        fn finish(self, cx: Cx<'_, Self>) -> HeaderOutput {
            HeaderOutput { response: cx.response.clone(), set: self.set, cross: self.cross, focused: cx.is_focused() }
        }
    }

    /// The rule that closes a table block, across the text column from the block's indent.
    #[derive(craft_ui_widgets::contract::Component, craft_ui_widgets::contract::Props)]
    #[component(content_painter)]
    pub(super) struct BlockRule<'a> {
        #[common]
        common: Common,
        view: &'a View,
        indent: f32,
    }

    impl Component for BlockRule<'_> {
        const ROLE: Role = Role::None;
        const PARTS: bool = false;
        const STOPS: bool = false;
        const INPUT: Input = Input::Display;
        const SHOWS_LABEL: bool = false;
        const OVERLAYS: bool = false;
        type Style = StoryTextStyle;
        type Output = Response;

        fn style(_: &StyleCx<'_>, _: BlockRuleStyleKey) -> StoryTextStyle {
            StoryTextStyle
        }

        fn sense(&self) -> Sense {
            Sense::empty()
        }

        fn fills(&self) -> Option<craft_behavior::Axis> {
            Some(craft_behavior::Axis::X)
        }

        fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
            vec2(LEAST_TEXT.x, RULE_ROOM)
        }

        fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
            let content = ui.content_painter(cx);
            let t = Tokens::get(content.painter.ctx());
            let g = geometry(self.view, cx.content_rect, self.indent);
            let y = cx.content_rect.center().y;
            content.painter.line_segment([pos2(g.text.min.x, y), pos2(g.text.max.x, y)], Stroke::new(1.0, t.section_divider));
        }

        fn finish(self, cx: Cx<'_, Self>) -> Response {
            cx.response.clone()
        }
    }

    /// Where a field shows: its id salt and focus stop, its bar's name, whether it fills the panel, and where the focus
    /// goes when the table it is in is gone.
    struct FieldSlot<S> {
        salt: S,
        stop: Stop,
        divider: Option<String>,
        fill: bool,
        fallback: Fallback,
    }

    /// Shows `field` at `slot` and records in `changes` its edit, its bar drag, its focus and an Up or Down that left it.
    /// While the pending focus move `pending` names its stop, it asks for the focus and puts its caret where the move
    /// says. A read-only field takes the focus and refuses edits.
    fn show_field<S: egui::AsIdSalt>(
        ui: &mut egui::Ui,
        view: &View,
        field: &Field,
        slot: FieldSlot<S>,
        pending: Option<&PendingFocus>,
        changes: &mut Changes,
    ) {
        let FieldSlot { salt, stop, divider, fill, fallback } = slot;
        let asked = pending.filter(|p| p.stop == stop).map(|p| p.caret);
        let caret = asked.flatten().map(|at| caret_byte(&field.text, at));
        let mut text = StoryText {
            common: Common::new(),
            value: Bind::given(field.text.clone()),
            view,
            field,
            divider,
            fill,
            caret,
            caret_before: None,
            history: None,
            width: None,
            cross: None,
        }
        .label(field.name.clone())
        .id_salt(salt)
        .sizing(if fill { Sizing::Fill } else { Sizing::FillWidth });
        if field.read_only {
            text = text.read_only(true);
        }
        if asked.is_some() {
            text = text.request_focus(FocusRequest::Take);
        }
        let output = text.show(ui);
        if output.width.is_some() {
            changes.width = output.width;
        }
        if output.focused {
            changes.focused = Some((stop, fallback));
            changes.arrived |= asked.is_some() && (caret.is_none() || output.edit.caret == caret);
        }
        if let Some(down) = output.cross {
            changes.cross = Some((stop, down));
        }
        if changes.edit.is_none()
            && !field.read_only
            && let Some(text) = output.edit.value()
        {
            let id = output.edit.response.id.with("story_editor_last_change");
            let last = ui.data(|data| data.get_temp::<LastChange>(id));
            let (before, after, moved) = ui.input(|input| {
                let history = (output.history, last);
                edit_carets(&input.raw.events, (&field.text, text), output.caret_before, output.edit.caret, history)
            });
            if let Some(edit) = minimal_edit(&field.text, text, before, after, moved) {
                let change = LastChange { end: edit.0 + edit.2.len(), caret: output.edit.caret, undone: output.history == Some(true) };
                ui.data_mut(|data| data.insert_temp(id, change));
                changes.edit = Some(FieldEdit { cell: field.cell, range: field.range.clone(), edit });
            }
        }
    }

    /// The height a cell's field is taken to have before it first shows: its label line and one row of text, a row being
    /// about 1.25 times the text size.
    fn cell_estimate(view: &View) -> f32 {
        LABEL_HEIGHT + view.size * 1.25 + TEXT_SLACK
    }

    /// A table block's header row, asking for the focus while `asked`.
    fn table_header(ui: &mut egui::Ui, view: &View, table: &TableItem, asked: bool) -> HeaderOutput {
        let mut header = TableHeader { common: Common::new(), view, table, set: None, cross: None }
            .label(table.header.clone())
            .id_salt(("story_editor_table_header", table.id));
        if asked {
            header = header.request_focus(FocusRequest::Take);
        }
        header.show(ui)
    }

    /// What every block of a pass reads: the pending focus move, the cells from the story down to its stop's (which
    /// the scroll container runs and brings into view), and the translator.
    struct ShowCx<'a> {
        pending: Option<&'a PendingFocus>,
        pending_path: Vec<CellAddr>,
        tr: &'a dyn Fn(&str) -> String,
    }

    /// The context menu of a table block's header row: Arrange By Rows and Arrange By Columns, the table's arrangement
    /// checked and holding the focus when the menu opens. A choice gives the focus back to the header row.
    fn arrange_menu(ui: &mut egui::Ui, table: &TableItem, opener: &Response, tr: &dyn Fn(&str) -> String, changes: &mut Changes) {
        let entries = [
            Entry::new(Arrange::Rows, tr("Arrange By Rows")).checked(table.view.arrange == Arrange::Rows),
            Entry::new(Arrange::Columns, tr("Arrange By Columns")).checked(table.view.arrange == Arrange::Columns),
        ];
        let menu = Menu::context(tr("Table"), opener).values().id_salt(("story_editor_table_menu", table.id)).pick(ui, &entries);
        if let Some(arrange) = menu.picked {
            changes.arrange = Some((table.id, arrange));
            changes.refocus = Some(Stop::Header(table.id));
        }
    }

    /// A table block: a group named like its header, holding the header row, its context menu, the reason line of a
    /// table whose cells cannot be edited, the cells while it is expanded and the closing rule. Its cells run in runs
    /// ([`cell_runs`]), each only while it is in view; out of view a run keeps the height it last had.
    fn table_block(ui: &mut egui::Ui, s: &Snapshot, table: &TableItem, cx: &ShowCx<'_>, changes: &mut Changes) {
        let view = &s.view;
        let l = s.lister();
        Stack::new().id_salt(("story_editor_table", table.id)).label(table.header.clone()).fill_width().show(ui, |ui, _| {
            let stop = Stop::Header(table.id);
            let asked = cx.pending.is_some_and(|p| p.stop == stop);
            let header = table_header(ui, view, table, asked);
            if header.focused {
                changes.focused = Some((stop, table.fallback));
                changes.arrived |= asked;
            }
            if let Some(expanded) = header.set {
                changes.expand = Some((table.id, expanded));
            }
            if let Some(down) = header.cross {
                changes.cross = Some((stop, down));
            }
            if !table.deep {
                arrange_menu(ui, table, &header.response, cx.tr, changes);
            }
            if !table.editable {
                let reason = (cx.tr)("Edit nested tables in Layout view");
                BlockLine { common: Common::new(), view, caption: "", text: &reason, indent: table.cell_indent() }
                    .label(reason.clone())
                    .id_salt(("story_editor_table_reason", table.id))
                    .show(ui);
            }
            cell_runs(ui, s, &l, table, cx, changes);
            BlockRule { common: Common::new(), view, indent: table.indent() }.id_salt(("story_editor_table_rule", table.id)).show(ui);
        });
    }

    /// The cells of the expanded `table` in runs of [`CHUNK_CELLS`], keyed by the table's id (unique in the story's
    /// tree). While a focus move waits, the run and the cell on its stop's path glide into view, each place once
    /// ([`Reveal`]); the cell's own glide matters because a long run can hold it out of view.
    fn cell_runs(ui: &mut egui::Ui, s: &Snapshot, l: &Lister, table: &TableItem, cx: &ShowCx<'_>, changes: &mut Changes) {
        let estimate = cell_estimate(&s.view);
        let depth = table.depth.max(1);
        let held = cx.pending_path.get(depth - 1).copied().filter(|addr| addr.table == table.id);
        let own = held.is_some() && cx.pending_path.len() == depth;
        let asked = match cx.pending.map(|p| p.reveal) {
            Some(Reveal::To(asked)) => Some(asked),
            _ => None,
        };
        let (run_place, cell_place) = (2 * depth - 1, 2 * depth);
        let is_held = |spot: &CellSpot| held.is_some_and(|addr| addr.row == spot.row && addr.col == spot.col);
        for (at, run) in table.cells.chunks(CHUNK_CELLS).enumerate() {
            let holds = run.iter().any(is_held);
            let reveal = holds && asked.is_some_and(|asked| run_place > asked);
            if reveal {
                changes.revealed = changes.revealed.max(run_place);
            }
            let ran = Lazy::new(("story_editor_cells", table.id, table.view.arrange.name(), at), estimate * run.len() as f32).reveal(reveal).show(
                ui,
                |ui| {
                    for &spot in run {
                        if is_held(&spot) && asked.is_some_and(|asked| cell_place > asked) {
                            Lazy::new(("story_editor_cell_mark", table.id, spot.row, spot.col), 0.0).reveal(true).mark(ui);
                            changes.revealed = changes.revealed.max(cell_place);
                            changes.reached |= own;
                        }
                        cell_block(ui, s, l, table, spot, cx, changes);
                    }
                },
            );
            changes.unshown |= ran.is_none() && holds;
        }
    }

    /// The cell `spot` of `table`: a field for each text block of its text, captioned with the cell's name above the
    /// first, and a table block for each table nested in it; or a graphic cell's line.
    fn cell_block(ui: &mut egui::Ui, s: &Snapshot, l: &Lister, table: &TableItem, spot: CellSpot, cx: &ShowCx<'_>, changes: &mut Changes) {
        match cell_item(l, table, spot) {
            Some(CellItem::Text(items)) => {
                let addr = CellAddr { table: table.id, row: spot.row, col: spot.col };
                let mut texts = 0usize;
                for item in &items {
                    match item {
                        Item::Text(field) => {
                            let salt = ("story_editor_cell_text", table.id, spot.row, spot.col, texts);
                            let slot = FieldSlot { salt, stop: Stop::Cell(addr, texts), divider: None, fill: false, fallback: table.fallback };
                            show_field(ui, &s.view, field, slot, cx.pending, changes);
                            texts += 1;
                        }
                        Item::Table(nested) => table_block(ui, s, nested, cx, changes),
                    }
                }
            }
            Some(CellItem::Graphic(name)) => {
                let line = (cx.tr)("Graphic cell");
                BlockLine { common: Common::new(), view: &s.view, caption: &name, text: &line, indent: table.cell_indent() }
                    .label(format!("{name}: {line}"))
                    .id_salt(("story_editor_graphic_cell", table.id, spot.row, spot.col))
                    .show(ui);
            }
            None => {}
        }
    }

    /// The cells from the story down to the pending focus move's stop: to its own cell, or to the cell that holds the
    /// table of its header row. Empty for a stop outside every cell.
    fn pending_path(s: &Snapshot, pending: Option<&PendingFocus>) -> Vec<CellAddr> {
        let Some(story) = s.doc.story(s.sid) else { return Vec::new() };
        let (table, cell) = match pending.map(|p| p.stop) {
            None | Some(Stop::Text(_)) => return Vec::new(),
            Some(Stop::Header(id)) => (id, None),
            Some(Stop::Cell(addr, _)) => (addr.table, Some(addr)),
        };
        let mut path = blocks::table_path(story, table).unwrap_or_default();
        path.extend(cell);
        path
    }

    /// The editor's body: the story's text with its columns, filling the panel, or, for a story with tables, its blocks
    /// in a scroll container; the OVERSET line under it while text does not fit.
    pub(super) fn body(app: &DesignApp, ui: &mut egui::Ui, s: &Snapshot) -> Changes {
        let lang = app.ui.language.as_str();
        let tr = |text: &str| crate::i18n::tr(lang, text).to_owned();
        let pending = app.story_editor_view.focus.as_ref().filter(|p| p.target == s.target);
        let mut changes = Changes::default();
        let room = ui.available_rect_before_wrap();
        let tables = s.has_tables();
        Stack::new().id_salt("story_editor_body").fill().show_at(ui, room, |ui, _| {
            if tables {
                let cx = ShowCx { pending, pending_path: pending_path(s, pending), tr: &tr };
                Stack::new().id_salt("story_editor_blocks").fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                    let mut divider = Some(tr("Style name column divider"));
                    let mut texts = 0usize;
                    for item in &s.items {
                        match item {
                            Item::Text(field) => {
                                let stop = Stop::Text(texts);
                                let fallback = Fallback::default();
                                // Text blocks take their salts by position, so each keeps its id while the blocks before
                                // it stay; the field's id also follows the container it is in, so adding the story's
                                // first table or deleting its last gives the text a new id.
                                if texts == 0 {
                                    let slot = FieldSlot { salt: "story_editor_text", stop, divider: divider.take(), fill: false, fallback };
                                    show_field(ui, &s.view, field, slot, pending, &mut changes);
                                } else {
                                    let slot = FieldSlot { salt: ("story_editor_text", texts), stop, divider: divider.take(), fill: false, fallback };
                                    show_field(ui, &s.view, field, slot, pending, &mut changes);
                                }
                                texts += 1;
                            }
                            Item::Table(table) => table_block(ui, s, table, &cx, &mut changes),
                        }
                    }
                });
            } else if let Some(Item::Text(field)) = s.items.first() {
                // The text has a fixed id, so it keeps its focus and caret when the columns before it show or hide.
                let slot = FieldSlot {
                    salt: "story_editor_text",
                    stop: Stop::Text(0),
                    divider: Some(tr("Style name column divider")),
                    fill: true,
                    fallback: Fallback::default(),
                };
                show_field(ui, &s.view, field, slot, pending, &mut changes);
            }
            if let Some(o) = s.overset {
                Row::new().id_salt("story_editor_overset").show(ui, |ui, _| {
                    Text::new(tr("OVERSET")).role(TypeRole::BodyStrong).tone(Tone::Bad).show(ui);
                    Text::new(tr("{count} characters don't fit").replace("{count}", &s.overset_chars(o).to_string())).shade(Shade::Muted).show(ui);
                });
            }
        });
        changes
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    use crate::DesignApp;

    fn story_text(app: &DesignApp, doc: usize) -> String {
        let st = &app.session.documents()[doc];
        st.doc.stories.values().next().unwrap().text.clone()
    }

    #[test]
    fn an_edit_that_fits_several_places_is_the_one_at_the_caret() {
        let edit =
            |moved: bool, old: &str, new: &str, before: usize, after: usize| super::minimal_edit(old, new, Some(before), Some(after), moved).unwrap();
        // A return at the end of the first line, and one at the start of the second.
        assert_eq!(edit(false, "One\nTwo", "One\n\nTwo", 3, 4), (3, 3, "\n".into()));
        assert_eq!(edit(false, "One\nTwo", "One\n\nTwo", 4, 5), (4, 4, "\n".into()));
        // The second again, and then the caret moved left.
        assert_eq!(edit(false, "One\nTwo", "One\n\nTwo", 4, 4), (4, 4, "\n".into()));
        // The first and the second l: backspace, then forward delete.
        assert_eq!(edit(false, "all", "al", 2, 1), (1, 2, String::new()));
        assert_eq!(edit(false, "all", "al", 3, 2), (2, 3, String::new()));
        assert_eq!(edit(false, "all", "al", 1, 1), (1, 2, String::new()));
        assert_eq!(edit(false, "all", "al", 2, 2), (2, 3, String::new()));
        // After a move, wherever the caret was a pass ago.
        for before in [0, 3, 4, 7] {
            assert_eq!(edit(true, "One\nTwo", "One\n\nTwo", before, 4), (3, 3, "\n".into()), "from {before}");
            assert_eq!(edit(true, "One\nTwo", "One\n\nTwo", before, 5), (4, 4, "\n".into()), "from {before}");
            assert_eq!(edit(true, "all", "al", before, 1), (1, 2, String::new()), "from {before}");
            assert_eq!(edit(true, "all", "al", before, 2), (2, 3, String::new()), "from {before}");
        }
        // Undone, also when the caret goes back to an earlier place.
        for after in [3, 0, 7] {
            assert_eq!(edit(false, "One\n\nTwo", "One\nTwo", 4, after), (3, 4, String::new()), "caret {after}");
        }
        // The forward delete undone.
        assert_eq!(edit(false, "al", "all", 2, 2), (2, 2, "l".into()));
        for moved in [true, false] {
            // é and è share their first byte.
            assert_eq!(edit(moved, "né", "nè", 3, 3), (1, 3, "è".into()));
            // A caret away from the change, or none, does not widen the edit.
            assert_eq!(edit(moved, "one two", "One two", 7, 7), (0, 1, "O".into()));
            assert_eq!(edit(moved, "é", "é©", 0, 2), (2, 2, "©".into()));
            assert_eq!(super::minimal_edit("One\nTwo", "One\n\nTwo", None, None, moved), Some((4, 4, "\n".into())));
            assert_eq!(super::minimal_edit("same", "same", Some(1), Some(1), moved), None);
        }
    }

    /// A wrapped paragraph takes several rows; the next paragraph's label goes to the row after them.
    #[test]
    fn labels_follow_wrapped_rows() {
        let rows = [(0.0, false), (20.0, false), (40.0, true), (60.0, true), (80.0, false)];
        assert_eq!(super::paragraph_start_offsets(rows.into_iter()), vec![0.0, 60.0, 80.0]);
    }

    /// The depth runs on through the columns: it never goes back, and the first line of the second
    /// column is deeper than the last line of the first.
    #[test]
    fn depths_run_through_columns() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let text = "Depth ruler line of words. ".repeat(80);
        let r = app.run("frame.create", json!({"rect": [72, 72, 372, 272], "content": "text", "text": text, "caret": false})).unwrap();
        let (id, sid) = (r["id"].as_u64().unwrap(), designcraft_doc::StoryId(r["story"].as_u64().unwrap()));
        app.run("object.textFrameOptions", json!({"ids": [id], "columns": 2, "gutter": 12})).unwrap();
        let st = app.session.active().unwrap();
        let cs = app.session.cache.get(&st.doc, sid, None);
        assert!(cs.overset_at.is_some(), "the fixture overflows its frame");
        let depths = super::line_depths(&cs);
        let lines: Vec<_> = cs.frames[0].lines.iter().collect();
        let second = lines.iter().position(|l| l.column == 1).expect("text reaches the second column");
        assert!(second > 0 && depths.len() == lines.len(), "{} lines, {} depths", lines.len(), depths.len());
        assert!(depths.windows(2).all(|w| w[1].1 >= w[0].1), "depth never goes back: {depths:?}");
        assert!(depths[second].1 > depths[second - 1].1, "the second column adds to the first: {depths:?}");
    }

    /// A split paragraph's sub-columns sit side by side: a line beside one already counted adds
    /// nothing, whether the sub-columns hold several lines or one each, and the text after the
    /// split paragraphs goes on from the deeper sub-column.
    #[test]
    fn split_paragraph_sub_columns_count_once() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let text =
            format!("Opening line.\n{}\nMiddle line.\nTwo short lines set side by side.\nClosing line.", "Split column words go here. ".repeat(12));
        let r = app.run("frame.create", json!({"rect": [72, 72, 372, 672], "content": "text", "text": text, "caret": false})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let mut doc = (*app.session.active().unwrap().doc).clone();
        for i in [1, 3] {
            doc.story_mut(sid).unwrap().paras[i].para.span_columns = Some(designcraft_doc::SpanColumns::Split(2));
        }
        let cs = designcraft_compose::compose_story(&doc, sid, &designcraft_compose::ComposeOptions::default());
        let lines = &cs.frames[0].lines;
        let depths = super::line_depths(&cs);
        assert!(lines.windows(2).any(|w| w[0].para == 1 && w[1].para == 1 && w[1].baseline < w[0].baseline), "para 1 restarts higher");
        let side =
            (1..lines.len()).find(|&i| lines[i].para == 3 && lines[i - 1].para == 3 && (lines[i].baseline - lines[i - 1].baseline).abs() < 1e-6);
        let para3: Vec<_> = lines.iter().filter(|l| l.para == 3).map(|l| (l.baseline, l.x0)).collect();
        let side = side.unwrap_or_else(|| panic!("para 3 sets one line in each sub-column: {para3:?}"));
        assert_eq!(depths[side].1, depths[side - 1].1, "the second sub-column's line adds nothing: {depths:?}");
        for (i, l) in lines.iter().enumerate().filter(|(_, l)| l.para == 1).skip(1) {
            let beside = lines[..i].iter().any(|o| o.para == 1 && o.baseline >= l.baseline - 1e-6);
            if beside {
                assert_eq!(depths[i].1, depths[i - 1].1, "line {i} sits beside one counted: {depths:?}");
            }
        }
        let last = lines.len() - 1;
        let col_top = cs.frames[0].columns[0].y0;
        let closing = lines[last].baseline + lines[last].descent - col_top;
        assert!(depths[last].1 <= closing + 1e-6, "no deeper than the frame holds it: {} > {closing}", depths[last].1);
        assert!(depths.windows(2).all(|w| w[1].1 >= w[0].1), "{depths:?}");
    }

    /// Text wrapping on both sides of an object sets one line as two segments on one baseline: the
    /// second segment adds nothing to the depth.
    #[test]
    fn segments_beside_a_wrap_object_share_their_line_depth() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let text = "Words that wrap on both sides of the box in the middle. ".repeat(20);
        let r = app.run("frame.create", json!({"rect": [72, 72, 432, 472], "content": "text", "text": text, "caret": false})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let b = app.run("frame.create", json!({"rect": [232, 150, 272, 300], "content": "graphic"})).unwrap();
        app.run("object.textWrap", json!({"ids": [b["id"].as_u64().unwrap()], "mode": "boundingBox", "side": "bothSides"})).unwrap();
        let st = app.session.active().unwrap();
        let cs = app.session.cache.get(&st.doc, sid, None);
        let lines = &cs.frames[0].lines;
        let depths = super::line_depths(&cs);
        let pairs: Vec<usize> = (1..lines.len()).filter(|&i| (lines[i].baseline - lines[i - 1].baseline).abs() < 1e-6).collect();
        assert!(!pairs.is_empty(), "the fixture sets lines in two segments");
        for i in pairs {
            assert_eq!(depths[i].1, depths[i - 1].1, "segment {i} adds no depth: {depths:?}");
        }
        assert!(depths.windows(2).all(|w| w[1].1 >= w[0].1), "{depths:?}");
    }

    /// Space after a paragraph moves the next one down the frame, and the depth goes down with it.
    #[test]
    fn paragraph_spacing_adds_to_the_depth() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 372, 672], "content": "text", "text": "First.\nSecond.", "caret": false})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let mut doc = (*app.session.active().unwrap().doc).clone();
        doc.story_mut(sid).unwrap().paras[0].para.space_after = Some(72.0);
        let cs = designcraft_compose::compose_story(&doc, sid, &designcraft_compose::ComposeOptions::default());
        let lines = &cs.frames[0].lines;
        let depths = super::line_depths(&cs);
        assert_eq!(lines.len(), 2);
        let moved = (lines[1].baseline + lines[1].descent) - (lines[0].baseline + lines[0].descent);
        assert!(moved > 72.0, "the space after moves the second paragraph down: {moved}");
        assert!((depths[1].1 - depths[0].1 - moved).abs() < 1e-6, "the depth goes down as far: {depths:?}, {moved}");
    }

    /// A mark goes at the first line that reaches a multiple; a line that passes several takes only
    /// the deepest.
    #[test]
    fn ticks_go_at_the_first_line_that_reaches_a_multiple() {
        let depths = [(0, 10.0), (5, 30.0), (9, 70.0), (12, 100.0), (20, 200.0), (25, f64::NAN)];
        assert_eq!(super::depth_ticks(&depths, 60.0), vec![(9, 60.0), (20, 180.0)]);
        assert!(super::depth_ticks(&depths, 0.0).is_empty());
        assert_eq!(super::char_offsets("aé b", [0, 1, 3, 5].into_iter()), vec![0, 1, 2, 4]);
    }

    /// Several lines can start on one editor row (narrow columns, large text): only the deepest of
    /// their marks is drawn there, and marks on rows closer than a label skip, so labels never
    /// overlap and the ones kept stay spread down the ruler.
    #[test]
    fn marks_on_one_row_show_only_the_deepest_and_keep_their_spacing() {
        let marks = [(20.0, 60.0), (20.0, 120.0), (25.0, 180.0), (40.0, 240.0), (60.0, 300.0)];
        assert_eq!(super::spaced_marks(marks.into_iter(), 10.0), vec![(20.0, 120.0), (40.0, 240.0), (60.0, 300.0)]);
        let close = [(0.0, 60.0), (8.0, 120.0), (16.0, 180.0), (24.0, 240.0)];
        assert_eq!(super::spaced_marks(close.into_iter(), 10.0), vec![(0.0, 60.0), (16.0, 180.0)]);
    }

    /// A line that starts at a soft wrap in the editor is on the wrapped row, not at the end of the
    /// row before it, so the overset line and the marks sit beside the text they belong to.
    #[test]
    fn a_line_starting_at_a_soft_wrap_is_on_the_wrapped_row() {
        let ctx = egui::Context::default();
        let mut galley = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            galley = Some(ui.fonts_mut(|f| f.layout("aaaa bbbb".into(), egui::FontId::proportional(14.0), egui::Color32::WHITE, 40.0)));
        });
        output.textures_delta.clear();
        let galley = galley.expect("laid out");
        assert!(galley.rows.len() >= 2, "the fixture wraps: {} rows", galley.rows.len());
        let rows = super::start_rows(&galley, &[0, 4, 5, 9, 50]);
        let (first, second) = ((galley.rows[0].min_y(), galley.rows[0].max_y()), (galley.rows[1].min_y(), galley.rows[1].max_y()));
        assert_eq!(rows, vec![first, first, second, second, (galley.rows.last().unwrap().min_y(), galley.rows.last().unwrap().max_y())]);
    }

    /// View › Story Editor › Show/Hide Depth Ruler: the ruler sits between the style column and the
    /// text, which moves right by the ruler's width; the setting is remembered.
    #[test]
    fn depth_ruler_shows_and_hides_from_the_view_menu() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Ruler story", "caret": false})).unwrap();
        app.run("app.storyEditor", json!({"story": r["story"].as_u64().unwrap()})).unwrap();
        assert!(app.ui.story_editor_depth_ruler, "shown by default");
        let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
        h.run_steps(2);
        let text_x = |h: &egui_kittest::Harness<'_, crate::test_window::Window>| {
            h.get_by(|n| n.role() == egui::accesskit::Role::TextRun && !n.is_hidden() && n.value().as_deref() == Some("Ruler story")).rect().min.x
        };
        let with = text_x(&h);
        h.state_mut().app.run("view.storyEditorDepthRuler", json!({})).unwrap();
        h.run_steps(2);
        let without = text_x(&h);
        assert!((with - without - super::RULER_WIDTH).abs() < 10.0, "the text moves by the ruler: {with} vs {without}");
        let app = &h.state().app;
        assert_eq!(crate::menus::checked(app, "view.storyEditorDepthRuler", &json!({})), Some(false));
        let saved = serde_json::to_vec(&app.ui).unwrap();
        assert!(!crate::UiState::from_preferences_json(&saved).unwrap().story_editor_depth_ruler);
    }

    fn story_editor_harness(text: &str) -> egui_kittest::Harness<'static, crate::test_window::Window> {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": text, "caret": false})).unwrap();
        app.run("app.storyEditor", json!({"story": r["story"].as_u64().unwrap()})).unwrap();
        let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
        h.run_steps(2);
        h
    }

    /// Where the story's text starts: its text run, which sits after the style column and the ruler. (The editor's own node
    /// spans the columns and the text, so its edge does not move with them.)
    fn text_left(h: &egui_kittest::Harness<'_, crate::test_window::Window>, text: &str) -> f32 {
        h.get_by(|n| n.role() == egui::accesskit::Role::TextRun && !n.is_hidden() && n.value().as_deref() == Some(text)).rect().min.x
    }

    /// View › Story Editor › Show/Hide Style Name Column: hiding the column takes away the style
    /// names and the bar beside them, and the text moves left by their width; the setting is
    /// remembered.
    #[test]
    fn style_name_column_shows_and_hides_from_the_view_menu() {
        let mut h = story_editor_harness("Column story");
        assert!(h.state().app.ui.story_editor_style_column, "shown by default");
        let app = &h.state().app;
        let para_style = &app.session.active().unwrap().doc.stories.values().next().unwrap().paras[0].style;
        let style = crate::i18n::style_name(&app.ui.language, para_style).to_string();
        assert!(h.query_by_label(&style).is_some(), "the column names the paragraph's style {style:?}");
        assert!(h.query_by_label("Style name column divider").is_some());
        let with = text_left(&h, "Column story");
        h.state_mut().app.run("view.storyEditorStyleColumn", json!({})).unwrap();
        h.run_steps(2);
        let without = text_left(&h, "Column story");
        assert!(h.query_by_label(&style).is_none(), "no style names while the column is hidden");
        assert!(h.query_by_label("Style name column divider").is_none());
        assert!(
            (with - without - super::STYLE_COLUMN_WIDTH - super::STYLE_BAR_WIDTH).abs() < 20.0,
            "the text moves by the column: {with} vs {without}"
        );
        let app = &h.state().app;
        assert_eq!(crate::menus::checked(app, "view.storyEditorStyleColumn", &json!({})), Some(false));
        let saved = serde_json::to_vec(&app.ui).unwrap();
        assert!(!crate::UiState::from_preferences_json(&saved).unwrap().story_editor_style_column);
    }

    /// A style name wider than the column is cut short at the column's edge, so it does not run
    /// into the story text.
    #[test]
    fn a_long_style_name_stays_in_the_column() {
        let mut h = story_editor_harness("Narrow story");
        h.state_mut().app.run("view.storyEditorStyleColumn", json!({"width": 40})).unwrap();
        h.run_steps(2);
        let app = &h.state().app;
        let para_style = &app.session.active().unwrap().doc.stories.values().next().unwrap().paras[0].style;
        let style = crate::i18n::style_name(&app.ui.language, para_style).to_string();
        let name = h.get_by_label(&style).rect();
        let text = text_left(&h, "Narrow story");
        assert!(name.width() <= 40.5, "the name {style:?} is cut to the column: {name:?}");
        assert!(name.max.x <= text, "the name ends before the text: {name:?}, text at {text}");
    }

    /// Dragging the bar between the style names and the text resizes the column; the text moves
    /// with the bar, and the width is remembered for the next time the editor opens.
    #[test]
    fn dragging_the_style_column_bar_resizes_the_column() {
        use egui::{Event, Modifiers, PointerButton};
        let mut h = story_editor_harness("Resize story");
        let before = text_left(&h, "Resize story");
        let a = h.get_by_label("Style name column divider").rect().center();
        let b = a + egui::vec2(60.0, 0.0);
        h.input_mut().events.push(Event::PointerMoved(a));
        h.input_mut().events.push(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        for k in 1..=4 {
            h.input_mut().events.push(Event::PointerMoved(a + (b - a) * (k as f32 / 4.0)));
            h.step();
        }
        h.input_mut().events.push(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(3);
        let width = h.state().app.ui.story_editor_style_width;
        assert!((width - super::STYLE_COLUMN_WIDTH - 60.0).abs() < 1.0, "the column is 60 points wider: {width}");
        let after = text_left(&h, "Resize story");
        assert!((after - before - 60.0).abs() < 1.0, "the text moves with the bar: {before} → {after}");
        let saved = serde_json::to_vec(&h.state().app.ui).unwrap();
        assert_eq!(crate::UiState::from_preferences_json(&saved).unwrap().story_editor_style_width, width);
    }

    /// After a drag passes the widest width, moving the pointer back brings the bar back with it:
    /// the width is the starting width plus how far the pointer moved, kept in range.
    #[test]
    fn the_style_column_bar_follows_the_pointer_back_from_a_limit() {
        use egui::{Event, Modifiers, PointerButton};
        let mut h = story_editor_harness("Limit story");
        let a = h.get_by_label("Style name column divider").rect().center();
        h.input_mut().events.push(Event::PointerMoved(a));
        h.input_mut().events.push(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        for dx in [100.0, 200.0, 300.0, 400.0, 300.0, 200.0] {
            h.input_mut().events.push(Event::PointerMoved(a + egui::vec2(dx, 0.0)));
            h.step();
        }
        let b = a + egui::vec2(200.0, 0.0);
        h.input_mut().events.push(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(3);
        let width = h.state().app.ui.story_editor_style_width;
        assert!((width - super::STYLE_COLUMN_WIDTH - 200.0).abs() < 1.0, "the column is 200 points wider: {width}");
    }

    /// A saved width out of range, or not a number, gives a column the bar can still be dragged in.
    #[test]
    fn style_column_width_stays_in_range() {
        assert_eq!(super::style_column_width(200.0), 200.0);
        assert_eq!(super::style_column_width(-50.0), super::STYLE_COLUMN_RANGE.0);
        assert_eq!(super::style_column_width(1e9), super::STYLE_COLUMN_RANGE.1);
        assert_eq!(super::style_column_width(f32::NAN), super::STYLE_COLUMN_WIDTH);
        assert_eq!(super::style_column_width(f32::INFINITY), super::STYLE_COLUMN_WIDTH);
    }

    /// Showing or hiding the style name column or the depth ruler keeps the text's focus and caret:
    /// typing goes on into the story.
    #[test]
    fn typing_goes_on_after_the_columns_show_or_hide() {
        let mut h = story_editor_harness("Focus story");
        h.get_by(|n| n.role() == egui::accesskit::Role::MultilineTextInput && !n.is_hidden() && n.value().as_deref() == Some("Focus story")).focus();
        h.run_steps(2);
        h.event(egui::Event::Text("1".into()));
        h.run_steps(2);
        for (i, id) in ["view.storyEditorStyleColumn", "view.storyEditorDepthRuler", "view.storyEditorStyleColumn"].into_iter().enumerate() {
            h.state_mut().app.run(id, json!({})).unwrap();
            h.run_steps(2);
            h.event(egui::Event::Text((i + 2).to_string()));
            h.run_steps(2);
        }
        let text = story_text(&h.state().app, 0);
        assert!(text.contains("1234"), "every key reaches the story at the caret: {text:?}");
    }

    /// `view.storyEditorStyleColumn` sets the column's width and whether it shows, as the bar and
    /// the menu item do, and toggles it without either.
    #[test]
    fn the_style_column_command_takes_a_width() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        assert_eq!(app.run("view.storyEditorStyleColumn", json!({"width": 250})).unwrap(), json!({"on": true, "width": 250.0}));
        assert_eq!(app.run("view.storyEditorStyleColumn", json!({"width": 1000})).unwrap()["width"], json!(400.0));
        assert_eq!(app.run("view.storyEditorStyleColumn", json!({"width": -1e40})).unwrap()["width"], json!(40.0));
        assert_eq!(app.run("view.storyEditorStyleColumn", json!({"width": 1e40})).unwrap()["width"], json!(400.0));
        assert_eq!(app.run("view.storyEditorStyleColumn", json!({"on": false})).unwrap(), json!({"on": false, "width": 400.0}));
        assert_eq!(app.run("view.storyEditorStyleColumn", json!({})).unwrap()["on"], json!(true));
        assert!(app.run("view.storyEditorStyleColumn", json!({"width": "wide"})).is_err());
        assert!(app.run("view.storyEditorStyleColumn", json!({"on": 1})).is_err());
        assert_eq!((app.ui.story_editor_style_column, app.ui.story_editor_style_width), (true, 400.0));
    }

    /// Showing or hiding the depth ruler keeps the text's focus and caret: typing after the toggle
    /// still reaches the story.
    #[test]
    fn depth_ruler_toggle_keeps_the_text_focused() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Ruler story", "caret": false})).unwrap();
        app.run("app.storyEditor", json!({"story": r["story"].as_u64().unwrap()})).unwrap();
        let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
        h.get_by(|n| n.role() == egui::accesskit::Role::MultilineTextInput && !n.is_hidden() && n.value().as_deref() == Some("Ruler story")).focus();
        h.run_steps(2);
        for (toggle, typed) in [("!", "Ruler story!"), ("?", "Ruler story!?")] {
            h.state_mut().app.run("view.storyEditorDepthRuler", json!({})).unwrap();
            h.run_steps(2);
            h.event(egui::Event::Text(toggle.into()));
            h.run_steps(2);
            assert_eq!(story_text(&h.state().app, 0), typed);
        }
    }

    /// Story ids are counted per document: typing in the editor after switching documents edited
    /// the other document's story with the same id.
    #[test]
    fn editor_stays_with_its_document() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        let mut stories = Vec::new();
        for text in ["Alpha story", "Bravo story"] {
            app.run("file.new", json!({})).unwrap();
            let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": text, "caret": false})).unwrap();
            stories.push(r["story"].as_u64().unwrap());
        }
        assert_eq!(stories[0], stories[1], "the fixture needs the same story id in both documents");
        app.run("file.activate", json!({"index": 0})).unwrap();
        app.run("app.storyEditor", json!({"story": stories[0]})).unwrap();
        let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
        h.get_by(|n| n.role() == egui::accesskit::Role::MultilineTextInput && !n.is_hidden() && n.value().as_deref() == Some("Alpha story")).focus();
        h.run_steps(2);
        h.event(egui::Event::Text("!".into()));
        h.run_steps(2);
        let a = story_text(&h.state().app, 0);
        assert!(a.contains('!'), "typing reaches the open story: {a:?}");

        h.state_mut().app.run("file.activate", json!({"index": 1})).unwrap();
        h.run_steps(2);
        h.event(egui::Event::Text("?".into()));
        h.run_steps(2);
        assert_eq!(story_text(&h.state().app, 1), "Bravo story");
        assert_eq!(story_text(&h.state().app, 0), a);
        assert!(h.state().app.story_editor.is_some(), "the editor waits for its document");

        h.state_mut().app.run("file.close", json!({"index": 0})).unwrap();
        h.run_steps(2);
        assert_eq!(h.state().app.story_editor, None);
    }

    /// The editor's panel follows its document: it closes while another document is active and opens again with it;
    /// closing the panel's window closes the editor.
    #[test]
    fn the_editor_panel_follows_its_document_and_its_window() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        let mut stories = Vec::new();
        for text in ["Alpha story", "Bravo story"] {
            app.run("file.new", json!({})).unwrap();
            let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": text, "caret": false})).unwrap();
            stories.push(r["story"].as_u64().unwrap());
        }
        app.run("file.activate", json!({"index": 0})).unwrap();
        app.run("app.storyEditor", json!({"story": stories[0]})).unwrap();
        let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
        let open = |h: &egui_kittest::Harness<'_, crate::test_window::Window>| {
            crate::panel_docking::floating_panels(&h.state().app).iter().any(|p| p == super::PANEL)
        };
        assert!(open(&h), "the editor opens as a floating panel");
        h.state_mut().app.run("file.activate", json!({"index": 1})).unwrap();
        h.run_steps(2);
        assert!(!open(&h), "the panel closes while another document is active");
        assert!(h.state().app.story_editor.is_some(), "the editor waits for its document");
        h.state_mut().app.run("file.activate", json!({"index": 0})).unwrap();
        h.run_steps(2);
        assert!(open(&h), "the panel opens again with its document");
        h.state_mut().app.run("window.panel.close", json!({"panel": super::PANEL})).unwrap();
        h.run_steps(2);
        assert_eq!(h.state().app.story_editor, None, "closing the panel's window closes the editor");
    }

    /// Cmd+Y with the caret in a table cell opens the editor's window with that cell's field focused and the caret where
    /// it was.
    #[test]
    fn cmd_y_with_the_caret_in_a_cell_focuses_its_field() {
        use egui::accesskit::Role;
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 372, 672], "content": "text", "text": "Before\nAfter", "caret": false})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        app.run("text.select", json!({"story": sid, "anchor": 7, "focus": 7})).unwrap();
        let table = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        app.run("story.replaceRange", json!({"story": sid, "cell": {"table": table, "row": 1, "col": 1}, "start": 0, "text": "5"})).unwrap();
        let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
        let cell = designcraft_doc::CellAddr { table, row: 1, col: 1 };
        let caret = designcraft_doc::TextSel { cell: Some(cell), ..designcraft_doc::TextSel::caret(designcraft_doc::StoryId(sid), 1) };
        h.state_mut().app.session.doc_mut().unwrap().selection = designcraft_doc::Selection { text: Some(caret), ..Default::default() };
        h.run_steps(2);
        h.event(egui::Event::Key { key: egui::Key::Y, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
        h.event(egui::Event::Key { key: egui::Key::Y, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::COMMAND });
        h.run_steps(6);
        assert!(h.state().app.story_editor.is_some(), "Cmd+Y opens the editor");
        let field = h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().is_some_and(|label| label.starts_with("Row 2, Column 2")));
        assert!(field.is_focused(), "the cell's field takes the focus");
        h.event(egui::Event::Text("Z".into()));
        h.run_steps(2);
        let text = h.state().app.session.active().unwrap().doc.text_story(designcraft_doc::StoryId(sid), Some(cell)).unwrap().text.clone();
        assert_eq!(text, "5Z", "the letter goes where the caret was");
    }
}

/// The editor's body on the framework, alone on a context with the framework's runtime, driven by real pointer and
/// key events.
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod framework_tests {
    use egui::{Event, Key, Modifiers, PointerButton, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::{Value, json};

    use crate::DesignApp;

    type Window = Harness<'static, DesignApp>;

    /// The editor open on a story of `text` set in a frame at `frame`, its body alone in a panel of `size`.
    fn open(text: &str, frame: [f64; 4], size: egui::Vec2) -> Window {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": frame, "content": "text", "text": text, "caret": false})).unwrap();
        app.run("app.storyEditor", json!({"story": r["story"].as_u64().unwrap()})).unwrap();
        harness(app, size)
    }

    /// The editor open on the story `Before`, a 2×2 table, `After`, and the table's id.
    fn open_with_table() -> (Window, u64) {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 372, 672], "content": "text", "text": "Before\nAfter", "caret": false})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        app.run("text.select", json!({"story": sid, "anchor": 7, "focus": 7})).unwrap();
        let table = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        app.run("app.storyEditor", json!({"story": sid})).unwrap();
        (harness(app, vec2(560.0, 520.0)), table)
    }

    /// `app`'s editor body alone in a panel of `size`.
    fn harness(mut app: DesignApp, size: egui::Vec2) -> Window {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(size).with_step_dt(0.05).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                super::body(app, ui);
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 4);
        h
    }

    fn steps(h: &mut Window, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn event(h: &mut Window, event: Event) {
        h.input_mut().events.push(event);
        steps(h, 1);
    }

    fn key(h: &mut Window, key: Key) {
        event(h, Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        event(h, Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    }

    /// Presses at `from`, moves to `to` in steps and releases there.
    fn drag(h: &mut Window, from: egui::Pos2, to: egui::Pos2) {
        event(h, Event::PointerMoved(from));
        event(h, Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        for k in 1..=6 {
            event(h, Event::PointerMoved(from.lerp(to, k as f32 / 6.0)));
        }
        event(h, Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        steps(h, 3);
    }

    fn story_text(h: &Window) -> String {
        h.state().session.active().unwrap().doc.stories.values().next().unwrap().text.clone()
    }

    /// The paragraph style name the column shows for the story's first paragraph.
    fn style_name(h: &Window) -> String {
        let app = h.state();
        let style = &app.session.active().unwrap().doc.stories.values().next().unwrap().paras[0].style;
        crate::i18n::style_name(&app.ui.language, style).to_owned()
    }

    /// The parameters of every `story.replaceRange` the session ran.
    fn replacements(h: &Window) -> Vec<Value> {
        h.state().session.journal.iter().filter(|(id, _)| id == "story.replaceRange").map(|(_, params)| params.clone()).collect()
    }

    /// The overset lines painted this frame.
    fn overset_lines(h: &Window) -> usize {
        fn count(shape: &egui::epaint::Shape) -> usize {
            match shape {
                egui::epaint::Shape::Vec(shapes) => shapes.iter().map(count).sum(),
                egui::epaint::Shape::LineSegment { stroke, .. } if stroke.color == super::OVERSET_RED => 1,
                _ => 0,
            }
        }
        h.output().shapes.iter().map(|clipped| count(&clipped.shape)).sum()
    }

    /// A key typed in the text reaches the story as one range replacement of what changed: an insert at the caret,
    /// the rest of the story kept.
    #[test]
    fn typing_applies_one_minimal_range_replacement() {
        let mut h = open("Typed story", [72.0, 72.0, 300.0, 200.0], vec2(560.0, 420.0));
        // Focus goes to the text, its caret at the end.
        key(&mut h, Key::Tab);
        steps(&mut h, 2);
        let before = replacements(&h);
        event(&mut h, Event::Text("!".into()));
        steps(&mut h, 3);
        assert_eq!(story_text(&h), "Typed story!");
        let after = replacements(&h);
        assert_eq!(after.len(), before.len() + 1, "one key, one replacement: {after:?}");
        let last = after.last().unwrap();
        assert_eq!((&last["start"], &last["end"], &last["text"]), (&json!(11), &json!(11), &json!("!")), "only the insert: {last}");
    }

    /// The editor open on `Call`, whose first l is bold, in the style Heading, and `last` in the style Body. The caret is
    /// at the start of the first line.
    fn open_two_styles() -> Window {
        let mut h = open("Call\nlast", [72.0, 72.0, 300.0, 200.0], vec2(560.0, 420.0));
        let app = h.state_mut();
        let sid = app.session.active().unwrap().doc.stories.keys().next().unwrap().0;
        for (name, at) in [("Heading", 0), ("Body", 5)] {
            app.run("style.paragraph.create", json!({"name": name})).unwrap();
            app.run("text.select", json!({"story": sid, "anchor": at, "focus": at})).unwrap();
            app.run("style.paragraph.apply", json!({"name": name})).unwrap();
        }
        app.run("text.select", json!({"story": sid, "anchor": 2, "focus": 3})).unwrap();
        app.run("type.char", json!({"fontStyle": "Bold"})).unwrap();
        for k in [Key::Tab, Key::ArrowUp, Key::Home] {
            key(&mut h, k);
            steps(&mut h, 2);
        }
        h
    }

    /// A return at the end of a paragraph copies that paragraph, not the one below, though the text is the same as with
    /// a return at the start of the one below.
    #[test]
    fn a_return_at_the_end_of_a_paragraph_copies_that_paragraph() {
        let mut h = open_two_styles();
        key(&mut h, Key::End);
        steps(&mut h, 2);
        key(&mut h, Key::Enter);
        steps(&mut h, 3);
        let st = h.state().session.active().unwrap().doc.stories.values().next().unwrap();
        assert_eq!(st.text, "Call\n\nlast");
        assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Heading", "Heading", "Body"]);
    }

    /// Undo of that return takes out the same one, so the paragraph below keeps its style. The caret rests on the first
    /// line before it, and undo puts it back there.
    #[test]
    fn an_undone_return_leaves_the_paragraph_below_as_it_was() {
        let mut h = open_two_styles();
        steps(&mut h, 40);
        key(&mut h, Key::End);
        key(&mut h, Key::Enter);
        assert_eq!(story_text(&h), "Call\n\nlast");
        for pressed in [true, false] {
            event(&mut h, Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND });
        }
        steps(&mut h, 3);
        let st = h.state().session.active().unwrap().doc.stories.values().next().unwrap();
        assert_eq!(st.text, "Call\nlast");
        assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Heading", "Body"]);
    }

    /// The caret moved and a return typed, pasted or committed by an input method in one pass, in both orders: the return
    /// is a copy of the paragraph it went into. A paste or a commit goes in before the caret moves, whichever came first.
    #[test]
    fn a_return_and_a_caret_move_in_one_pass_copy_the_right_paragraph() {
        let press = |key: Key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let paste = || Event::Paste("\n".into());
        let commit = || Event::Ime(egui::ImeEvent::Commit("\n".into()));
        for (first, then, styles) in [
            (press(Key::ArrowLeft), press(Key::Enter), ["Heading", "Heading", "Body"]),
            (press(Key::Enter), press(Key::ArrowLeft), ["Heading", "Body", "Body"]),
            (press(Key::ArrowLeft), paste(), ["Heading", "Body", "Body"]),
            (paste(), press(Key::ArrowLeft), ["Heading", "Body", "Body"]),
            (press(Key::ArrowLeft), commit(), ["Heading", "Body", "Body"]),
            (commit(), press(Key::ArrowLeft), ["Heading", "Body", "Body"]),
        ] {
            let mut h = open_two_styles();
            key(&mut h, Key::ArrowDown);
            steps(&mut h, 2);
            h.input_mut().events.push(first);
            event(&mut h, then.clone());
            steps(&mut h, 3);
            let st = h.state().session.active().unwrap().doc.stories.values().next().unwrap();
            assert_eq!(st.text, "Call\n\nlast", "{then:?}");
            assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), styles, "{then:?}");
        }
    }

    /// A letter typed between two of the same letter looks like the one before the caret.
    #[test]
    fn a_doubled_letter_looks_like_the_one_before_the_caret() {
        // Also when the last move of the caret and the letter come in one pass.
        for together in [false, true] {
            let mut h = open_two_styles();
            for _ in 0..2 {
                key(&mut h, Key::ArrowRight);
            }
            steps(&mut h, 2);
            let press = |key: Key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            if together {
                h.input_mut().events.push(press(Key::ArrowRight));
            } else {
                key(&mut h, Key::ArrowRight);
                steps(&mut h, 2);
            }
            // A text belongs to the press before it, so the letter's own comes first, as from a keyboard.
            h.input_mut().events.push(press(Key::L));
            event(&mut h, Event::Text("l".into()));
            steps(&mut h, 3);
            let st = h.state().session.active().unwrap().doc.stories.values().next().unwrap();
            assert_eq!(st.text, "Calll\nlast");
            let bold: Vec<bool> = (0..5).map(|i| st.format_after(i).over.font_style.as_deref() == Some("Bold")).collect();
            assert_eq!(bold, [false, false, true, true, false], "in one pass: {together}");
        }
    }

    /// Which of the first `count` characters of the story are bold.
    fn bold(h: &Window, count: usize) -> Vec<bool> {
        let st = h.state().session.active().unwrap().doc.stories.values().next().unwrap();
        (0..count).map(|i| st.format_after(i).over.font_style.as_deref() == Some("Bold")).collect()
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// Undo and redo take out and put back the letter that was typed or deleted, not the same letter beside it, also
    /// after the caret has moved and when the field puts back a caret from further back.
    #[test]
    fn undo_and_redo_after_a_caret_move_change_the_right_letter() {
        let redo = Modifiers::COMMAND | Modifiers::SHIFT;
        // The caret rests at `rest`, goes on to `at` and types an l or deletes there, then moves left and undoes.
        for (rest, at, edit, typed) in
            [(4, 4, None, "Calll"), (2, 4, None, "Calll"), (4, 4, Some(Key::Backspace), "Cal"), (3, 3, Some(Key::Delete), "Cal")]
        {
            let mut h = open_two_styles();
            for _ in 0..rest {
                key(&mut h, Key::ArrowRight);
            }
            steps(&mut h, 40);
            for _ in rest..at {
                key(&mut h, Key::ArrowRight);
            }
            match edit {
                Some(edit) => key(&mut h, edit),
                None => {
                    h.input_mut().events.push(press(Key::L, Modifiers::NONE));
                    event(&mut h, Event::Text("l".into()));
                }
            }
            steps(&mut h, 2);
            assert_eq!(story_text(&h), format!("{typed}\nlast"));
            let changed = bold(&h, typed.len());
            for _ in 0..2 {
                key(&mut h, Key::ArrowLeft);
            }
            steps(&mut h, 2);
            event(&mut h, press(Key::Z, Modifiers::COMMAND));
            steps(&mut h, 3);
            assert_eq!(story_text(&h), "Call\nlast", "{edit:?} from {rest}");
            // A deleted letter comes back looking like the one before it, the bold l.
            assert_eq!(bold(&h, 4), [false, false, true, edit.is_some()], "undo of {edit:?} from {rest}");
            event(&mut h, press(Key::Z, redo));
            steps(&mut h, 3);
            assert_eq!(story_text(&h), format!("{typed}\nlast"), "{edit:?} from {rest}");
            assert_eq!(bold(&h, typed.len()), changed, "redo of {edit:?} from {rest}");
        }
    }

    /// The caret moved, a letter typed or deleted, and the caret moved on, all in one pass: the story changes where the
    /// caret was at the time.
    #[test]
    fn a_caret_move_after_the_edit_in_the_same_pass_keeps_its_place() {
        let key_press = |key: Key| press(key, Modifiers::NONE);
        let (left, right) = (key_press(Key::ArrowLeft), key_press(Key::ArrowRight));
        let letter = [key_press(Key::L), Event::Text("l".into())];
        // From byte 2, before the bold l.
        for (events, text, expected) in [
            (vec![right.clone(), letter[0].clone(), letter[1].clone(), left.clone(), left.clone()], "Calll", vec![false, false, true, true, false]),
            (vec![key_press(Key::End), letter[0].clone(), letter[1].clone(), left.clone()], "Calll", vec![false, false, true, false, false]),
            (vec![right.clone(), key_press(Key::Backspace), right.clone()], "Cal", vec![false, false, false]),
            (vec![key_press(Key::Delete), left.clone()], "Cal", vec![false, false, false]),
        ] {
            let mut h = open_two_styles();
            for _ in 0..2 {
                key(&mut h, Key::ArrowRight);
            }
            steps(&mut h, 2);
            h.input_mut().events.extend(events.clone());
            steps(&mut h, 3);
            assert_eq!(story_text(&h), format!("{text}\nlast"), "{events:?}");
            assert_eq!(bold(&h, text.len()), expected, "{events:?}");
        }
    }

    /// Each style name sits at the row its paragraph starts on: a paragraph that wraps over several rows puts the next
    /// paragraph's name that many rows further down, while a one-row paragraph puts it one row down.
    #[test]
    fn style_names_sit_at_the_rows_their_paragraphs_start_on() {
        let long = "Words that wrap over several rows of the editor. ".repeat(8);
        let mut h = open(&format!("First\n{long}\nThird"), [72.0, 72.0, 372.0, 672.0], vec2(560.0, 600.0));
        steps(&mut h, 2);
        let style = style_name(&h);
        let mut tops: Vec<f32> = h.query_all_by_label(&style).map(|node| node.rect().min.y).collect();
        tops.sort_by(f32::total_cmp);
        assert_eq!(tops.len(), 3, "a name for each paragraph: {tops:?}");
        let (one_row, wrapped) = (tops[1] - tops[0], tops[2] - tops[1]);
        assert!(one_row > 0.0, "the second paragraph starts below the first: {tops:?}");
        assert!(wrapped > 2.0 * one_row, "the wrapped paragraph's rows come before the third name: {tops:?}");
    }

    /// Dragging the bar between the style names and the text runs the column width command with the width the
    /// pointer moved it to, and the names take the wider column.
    #[test]
    fn dragging_the_bar_resizes_the_style_column() {
        let mut h = open("Resize story", [72.0, 72.0, 300.0, 200.0], vec2(560.0, 420.0));
        let style = style_name(&h);
        let name_before = h.get_by_label(&style).rect();
        let a = h.get_by_label("Style name column divider").rect().center();
        drag(&mut h, a, a + vec2(60.0, 0.0));
        let width = h.state().ui.story_editor_style_width;
        assert!((width - super::STYLE_COLUMN_WIDTH - 60.0).abs() < 1.0, "the column is 60 points wider: {width}");
        let name_after = h.get_by_label(&style).rect();
        assert!(name_after.width() > name_before.width() + 50.0, "the name's column widened: {name_before:?} → {name_after:?}");
        let bar = h.get_by_label("Style name column divider").rect().center();
        assert!((bar.x - a.x - 60.0).abs() < 1.0, "the bar moved with the pointer: {a:?} → {bar:?}");
    }

    /// The open story, with its tables.
    fn story(h: &Window) -> &designcraft_doc::Story {
        h.state().session.active().unwrap().doc.stories.values().next().unwrap()
    }

    /// Typing in the field of a cell edits that cell's text, and the story keeps the table.
    #[test]
    fn typing_in_a_cell_field_edits_that_cell() {
        let (mut h, table) = open_with_table();
        h.get_by(|n| n.role() == egui::accesskit::Role::MultilineTextInput && n.label().is_some_and(|label| label.starts_with("Row 1, Column 1")))
            .focus();
        steps(&mut h, 2);
        event(&mut h, Event::Text("x".into()));
        steps(&mut h, 3);
        let st = story(&h);
        assert_eq!(st.find_table(table).and_then(|t| t.cell(0, 0)).map(|c| c.text.text.as_str()), Some("x"), "the cell holds the typing");
        assert!(st.text.contains(designcraft_doc::TABLE_ANCHOR), "the story keeps the table's anchor: {:?}", st.text);
    }

    /// Select All and Delete in the text before a table deletes that text only: the table stays.
    #[test]
    fn select_all_and_delete_before_a_table_keeps_the_table() {
        let (mut h, table) = open_with_table();
        h.get_by(|n| n.role() == egui::accesskit::Role::MultilineTextInput && !n.is_hidden() && n.value().as_deref() == Some("Before")).focus();
        steps(&mut h, 2);
        for pressed in [true, false] {
            event(&mut h, Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND });
        }
        key(&mut h, Key::Delete);
        steps(&mut h, 3);
        let st = story(&h);
        assert!(!st.text.contains("Before"), "the text before the table is deleted: {:?}", st.text);
        assert!(st.find_table(table).is_some() && st.text.contains(designcraft_doc::TABLE_ANCHOR), "the table stays: {:?}", st.text);
        assert!(st.text.contains("After"), "the text after the table stays: {:?}", st.text);
    }

    /// Typing in a cell after a table nested in that cell adds the text to the cell and keeps the nested table: the
    /// cell's fields hold its text around the nested table, never the nested table's anchor.
    #[test]
    fn typing_after_a_nested_table_keeps_it() {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 372, 672], "content": "text", "text": "Before\nAfter", "caret": false})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        app.run("text.select", json!({"story": sid, "anchor": 7, "focus": 7})).unwrap();
        let outer = app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        // The caret is in the new table's first cell, so this table nests there.
        let inner = app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        app.run("app.storyEditor", json!({"story": sid})).unwrap();
        let mut h = harness(app, vec2(560.0, 520.0));
        // In tree order: the outer cell's text before the nested table, the nested cell, the outer cell's text after.
        h.query_all_by(|n| {
            n.role() == egui::accesskit::Role::MultilineTextInput && n.label().is_some_and(|label| label.starts_with("Row 1, Column 1"))
        })
        .last()
        .expect("the outer cell has a field after the nested table")
        .focus();
        steps(&mut h, 2);
        event(&mut h, Event::Text("x".into()));
        steps(&mut h, 3);
        let st = story(&h);
        let cell = &st.find_table(outer).and_then(|t| t.cell(0, 0)).expect("the outer table stays").text;
        assert!(cell.text.contains('x'), "the outer cell holds the typing: {:?}", cell.text);
        assert!(st.find_table(inner).is_some() && cell.text.contains(designcraft_doc::TABLE_ANCHOR), "the nested table stays: {:?}", cell.text);
    }

    /// Down Arrow on the last row of the text before a table moves the focus to the table's header row, and Down Arrow
    /// again to the field of its first cell.
    #[test]
    fn down_arrow_crosses_from_text_to_the_table_header_and_into_its_cells() {
        use egui::accesskit::Role;
        let (mut h, _) = open_with_table();
        h.get_by(|n| n.role() == Role::MultilineTextInput && !n.is_hidden() && n.value().as_deref() == Some("Before")).focus();
        steps(&mut h, 2);
        key(&mut h, Key::ArrowDown);
        steps(&mut h, 3);
        let header = h.get_by(|n| n.role() == Role::TreeItem && n.label().is_some_and(|label| label.starts_with("Table:")));
        assert!(header.is_focused(), "Down on the text's last row focuses the table's header row");
        key(&mut h, Key::ArrowDown);
        steps(&mut h, 3);
        let cell = h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().is_some_and(|label| label.starts_with("Row 1, Column 1")));
        assert!(cell.is_focused(), "Down on the header row focuses the first cell's field");
    }

    /// Text that does not fit its frames shows the overset line and the OVERSET label; a story that fits shows
    /// neither.
    #[test]
    fn overset_text_shows_the_overset_line_and_label() {
        let mut h = open(&"First line\nSecond line\nThird line\n".repeat(4), [72.0, 72.0, 372.0, 172.0], vec2(560.0, 520.0));
        steps(&mut h, 2);
        assert!(h.query_by_label("OVERSET").is_some(), "the OVERSET label shows");
        assert_eq!(overset_lines(&h), 1, "one overset line");
        let mut fits = open("Fits", [72.0, 72.0, 372.0, 672.0], vec2(560.0, 520.0));
        steps(&mut fits, 2);
        assert!(fits.query_by_label("OVERSET").is_none());
        assert_eq!(overset_lines(&fits), 0);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
