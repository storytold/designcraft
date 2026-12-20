//! The special-character menus of Find/Change's Find what and Change to fields, for the Text and GREP tabs. The codes
//! both tabs share come from `designcraft_compose::grep::CODES`, which gives their names and letters: `^x` on the Text
//! tab, `~x` on the GREP tab. The GREP style editor uses the same menus.

use craft_ui_widgets::contract::{Props as _, Show as _};
use craft_ui_widgets::display::Divider;
use craft_ui_widgets::menu::{Menu, MenuItem};
use designcraft_compose::grep::code;
use egui::Ui;

/// Which field a menu serves.
#[derive(Clone, Copy)]
pub(crate) enum SpecialPickerMode {
    Text { find: bool },
    GrepFind,
    /// `allow_found`: Find what has a pattern, so Change to can name found text.
    GrepChange { allow_found: bool },
}

impl SpecialPickerMode {
    fn find(self) -> bool {
        matches!(self, SpecialPickerMode::Text { find: true } | SpecialPickerMode::GrepFind)
    }

    pub(crate) fn grep(self) -> bool {
        !matches!(self, SpecialPickerMode::Text { .. })
    }
}

/// One menu entry.
#[derive(Clone, Copy)]
pub(crate) enum Entry {
    /// A code of the shared table, under the table's name.
    Code(char),
    /// A code of the shared table, under the name the Type menu gives the character.
    Named(&'static str, char),
    /// A token of one tab: name, token, whether only Find what takes it.
    Token(&'static str, &'static str, bool),
    /// GREP syntax in two halves, inserted around the caret: name, opening half, closing half. Find what only.
    Pair(&'static str, &'static str, &'static str),
    /// GREP syntax shown as its own label. Find what only.
    Raw(&'static str),
}

use Entry::{Code, Named, Pair, Raw, Token};

impl Entry {
    /// True when only Find what offers the entry. Any Page Number is left out of Change to although it inserts the
    /// current page number there.
    pub(crate) fn find_only(self) -> bool {
        match self {
            Code(l) | Named(_, l) => l == '#' || code(l).is_none_or(|k| k.find_only),
            Token(_, _, find_only) => find_only,
            Pair(..) | Raw(_) => true,
        }
    }

    /// The text the entry inserts before and after the caret, with `lead` (`^` or `~`) before a table code.
    pub(crate) fn pick(self, lead: char) -> Pick {
        match self {
            Code(l) | Named(_, l) => Pick { open: format!("{lead}{l}"), close: "" },
            Token(_, t, _) | Raw(t) => Pick { open: t.to_owned(), close: "" },
            Pair(_, open, close) => Pick { open: open.to_owned(), close },
        }
    }

    /// The menu label: the translated name, then the code as typed.
    fn label(self, tr: &impl Fn(&str) -> String, lead: char) -> String {
        let name = match self {
            Code(l) => code(l).map_or("", |k| k.name),
            Named(name, _) | Token(name, _, _) | Pair(name, _, _) => name,
            Raw(t) => return t.to_owned(),
        };
        let p = self.pick(lead);
        format!("{} ({}{})", tr(name), p.open, p.close)
    }
}

/// What a picked entry inserts: `open` before the caret and `close` after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) open: String,
    pub(crate) close: &'static str,
}

pub(crate) type SpecialGroup = (&'static str, &'static [Entry]);

/// Submenus as a field shows them: name and entries.
pub(crate) type Submenus = Vec<(&'static str, Vec<Entry>)>;

const TEXT_TOP: &[Entry] = &[
    Token("Paragraph Return", "^p", false),
    Code('n'),
    Code('b'),
    Token("Tab", "^t", false),
    Code('y'),
    Code('i'),
    Token("Caret Character", "^^", false),
];

const GREP_TOP: &[Entry] =
    &[Token("Paragraph Return", r"\r", false), Token("Forced Line Break", r"\n", false), Token("Tab", r"\t", false), Code('y'), Code('i')];

const SYMBOLS: &[Entry] = &[Code('8'), Code('2'), Code('e'), Code('5'), Code('7'), Code('r'), Code('6'), Code('d')];

const MARKERS: &[Entry] = &[Code('#'), Code('N'), Code('X'), Code('V'), Code('x'), Code('F'), Code('I'), Code('a'), Code('v')];

const DASHES: &[Entry] = &[Code('_'), Code('='), Code('-'), Code('~')];

const SPACES: &[Entry] =
    &[Code('m'), Code('>'), Code('f'), Code('|'), Code('s'), Code('S'), Code('<'), Code('/'), Code('.'), Code('3'), Code('4'), Code('%'), Code('(')];

const TEXT_BREAKS: &[Entry] = &[Code('M'), Code('R'), Code('P'), Code('L'), Code('E'), Code('k')];

const GREP_BREAKS: &[Entry] = &[Code('b'), Code('M'), Code('R'), Code('P'), Code('L'), Code('E'), Code('k')];

/// A typed quotation mark finds every mark of its kind on both tabs.
const QUOTES: &[Entry] = &[
    Token("Any Double Quotation Mark", "\"", true),
    Token("Any Single Quotation Mark", "'", true),
    Code('"'),
    Code('\''),
    Named("Double Left Quotation Marks", '{'),
    Named("Double Right Quotation Marks", '}'),
    Code('['),
    Code(']'),
];

const VARIABLES: &[Entry] = &[Code('Y'), Code('Z'), Code('u'), Code('T'), Code('H'), Code('O'), Code('o'), Code('D'), Code('l')];

const OTHER: &[Entry] = &[Code('j'), Code('c'), Code('C')];

const TEXT_WILDCARDS: &[Entry] = &[
    Token("Any Digit", "^9", true),
    Token("Any Letter", "^$", true),
    Token("Any Character", "^?", true),
    Token("White Space", "^w", true),
    Code('K'),
];

const GREP_WILDCARDS: &[Entry] = &[
    Token("Any Digit", r"\d", true),
    Token("Any Letter", r"\p{L}", true),
    Token("Any Character", ".", true),
    Token("Any White Space", r"\s", true),
    Token("Any Horizontal White Space", r"\h", true),
    Token("Any Vertical White Space", r"\v", true),
    Token("Any Uppercase Letter", r"\u", true),
    Token("Any Lowercase Letter", r"\l", true),
    Token("Any Word Character", r"\w", true),
    Code('K'),
    Token("Any Non-Digit", r"\D", true),
    Token("Any Non-White Space", r"\S", true),
    Token("Any Non-Word Character", r"\W", true),
    Token("Any Non-Uppercase Letter", r"\U", true),
    Token("Any Non-Lowercase Letter", r"\L", true),
];

const GREP_LOCATIONS: &[Entry] = &[
    Token("Beginning of Paragraph", "^", true),
    Token("End of Paragraph", "$", true),
    Token("Word Boundary", r"\b", true),
    Token("Not a Word Boundary", r"\B", true),
    Token("Beginning of Word", r"\<", true),
    Token("End of Word", r"\>", true),
];

const GREP_REPEAT: &[Entry] = &[
    Token("Zero or One Time", "?", true),
    Token("Zero or More Times", "*", true),
    Token("One or More Times", "+", true),
    Token("Zero or One Time, Shortest Match", "??", true),
    Token("Zero or More Times, Shortest Match", "*?", true),
    Token("One or More Times, Shortest Match", "+?", true),
];

const GREP_MATCH: &[Entry] = &[
    Pair("Marking Subexpression", "(", ")"),
    Pair("Non-Marking Subexpression", "(?:", ")"),
    Pair("Character Set", "[", "]"),
    Token("Or", "|", true),
    Pair("Positive Lookbehind", "(?<=", ")"),
    Pair("Negative Lookbehind", "(?<!", ")"),
    Pair("Positive Lookahead", "(?=", ")"),
    Pair("Negative Lookahead", "(?!", ")"),
];

const GREP_MODIFIERS: &[Entry] = &[
    Token("Case-Insensitive On", "(?i)", true),
    Token("Case-Insensitive Off", "(?-i)", true),
    Token("Multiline On", "(?m)", true),
    Token("Multiline Off", "(?-m)", true),
    Token("Single-Line On", "(?s)", true),
    Token("Single-Line Off", "(?-s)", true),
];

const GREP_POSIX: &[Entry] = &[
    Raw("[[:alnum:]]"),
    Raw("[[:alpha:]]"),
    Raw("[[:digit:]]"),
    Raw("[[:lower:]]"),
    Raw("[[:punct:]]"),
    Raw("[[:space:]]"),
    Raw("[[:upper:]]"),
    Raw("[[:word:]]"),
    Raw("[[:xdigit:]]"),
    Raw("[[:blank:]]"),
    Raw("[[:control:]]"),
    Raw("[[:graph:]]"),
    Raw("[[:print:]]"),
    Raw("[[:unicode:]]"),
    Pair("Glyph Set", "[[=", "=]]"),
];

const GREP_FOUND: &[Entry] = &[
    Token("Found Text", "$0", false),
    Token("Found 1", "$1", false),
    Token("Found 2", "$2", false),
    Token("Found 3", "$3", false),
    Token("Found 4", "$4", false),
    Token("Found 5", "$5", false),
    Token("Found 6", "$6", false),
    Token("Found 7", "$7", false),
    Token("Found 8", "$8", false),
    Token("Found 9", "$9", false),
];

const GREP_CASE: &[Entry] = &[
    Token("Uppercase Next Character", r"\u", false),
    Token("Lowercase Next Character", r"\l", false),
    Token("Uppercase Following Text", r"\U", false),
    Token("Lowercase Following Text", r"\L", false),
    Token("End Case Change", r"\E", false),
];

/// The entries above the divider, unfiltered.
fn top(mode: SpecialPickerMode) -> &'static [Entry] {
    if mode.grep() { GREP_TOP } else { TEXT_TOP }
}

/// The character submenus, unfiltered.
fn groups(mode: SpecialPickerMode) -> [SpecialGroup; 8] {
    [
        ("Symbols", SYMBOLS),
        ("Markers", MARKERS),
        ("Hyphens and Dashes", DASHES),
        ("White Space", SPACES),
        ("Break Character", if mode.grep() { GREP_BREAKS } else { TEXT_BREAKS }),
        ("Quotation Marks", QUOTES),
        ("Variable", VARIABLES),
        ("Other", OTHER),
    ]
}

/// The submenus below the second divider, unfiltered: search syntax for Find what, found text and case for Change to.
fn tail(mode: SpecialPickerMode) -> &'static [SpecialGroup] {
    match mode {
        SpecialPickerMode::Text { find: true } => &[("Wildcards", TEXT_WILDCARDS)],
        SpecialPickerMode::GrepFind => &[
            ("Wildcards", GREP_WILDCARDS),
            ("Locations", GREP_LOCATIONS),
            ("Repeat", GREP_REPEAT),
            ("Match", GREP_MATCH),
            ("Modifiers", GREP_MODIFIERS),
            ("POSIX", GREP_POSIX),
        ],
        SpecialPickerMode::GrepChange { allow_found: true } => &[("Found", GREP_FOUND), ("Case Modifiers", GREP_CASE)],
        SpecialPickerMode::GrepChange { allow_found: false } => &[("Case Modifiers", GREP_CASE)],
        SpecialPickerMode::Text { find: false } => &[],
    }
}

/// The entries of `items` the field takes: Change to leaves out find-only entries, Find what the clipboard.
fn offered(mode: SpecialPickerMode, items: &[Entry]) -> Vec<Entry> {
    let find = mode.find();
    items
        .iter()
        .copied()
        .filter(|e| if find { !matches!(e, Code('c' | 'C')) } else { !e.find_only() })
        .collect()
}

/// The menu as the field shows it: the top entries, then each non-empty submenu with its entries. Used by the menu
/// body and by tests.
pub(crate) fn menu_entries(mode: SpecialPickerMode) -> (Vec<Entry>, Submenus, Submenus) {
    let submenus = |gs: &[SpecialGroup]| -> Submenus {
        gs.iter().map(|&(name, items)| (name, offered(mode, items))).filter(|(_, items)| !items.is_empty()).collect()
    };
    (offered(mode, top(mode)), submenus(&groups(mode)), submenus(tail(mode)))
}

/// The leading character of table codes on the field's tab.
pub(crate) fn lead(mode: SpecialPickerMode) -> char {
    if mode.grep() { '~' } else { '^' }
}

fn special_items(ui: &mut Ui, tr: &impl Fn(&str) -> String, lead: char, items: &[Entry], picked: &mut Option<Pick>) {
    for &entry in items {
        let pick = entry.pick(lead);
        let salt = format!("{}{}", pick.open, pick.close);
        if MenuItem::new(entry.label(tr, lead)).id_salt(salt.as_str()).show(ui).ran {
            *picked = Some(pick);
        }
    }
}

/// The body of a field's special-character menu; sets `picked` to what the chosen entry inserts.
pub(crate) fn special_menu_body(ui: &mut Ui, lang: &str, mode: SpecialPickerMode, picked: &mut Option<Pick>) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let lead = lead(mode);
    let (top, groups, tail) = menu_entries(mode);
    special_items(ui, &tr, lead, &top, picked);
    for section in [groups, tail].iter().filter(|s| !s.is_empty()) {
        Divider::horizontal().show(ui);
        for &(group, ref items) in section {
            let _ = Menu::submenu_row(ui, tr(group), |ui, _| {
                special_items(ui, &tr, lead, items, picked);
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GrepTail {
    None,
    Backslash,
    Tilde,
}

/// Whether `head` ends in an unescaped GREP prefix (`\` or unpaired `~`) that would consume the
/// start of a token inserted immediately after it.
fn grep_tail(head: &str) -> GrepTail {
    let mut state = GrepTail::None;
    for c in head.chars() {
        state = match (state, c) {
            (GrepTail::Backslash, _) => GrepTail::None,
            (GrepTail::Tilde, '\\') => GrepTail::Backslash,
            (GrepTail::Tilde, _) => GrepTail::None,
            (GrepTail::None, '\\') => GrepTail::Backslash,
            (GrepTail::None, '~') => GrepTail::Tilde,
            (GrepTail::None, _) => GrepTail::None,
        };
    }
    state
}

/// Inserts a picked entry into `text` at byte `caret` (clamped to a char boundary): `open` before the caret and
/// `close` after it. Returns the byte offset right after `open`, where the caret goes. Escapes a trailing dangling
/// prefix (`^` in Text mode; `\` or unpaired `~` in GREP mode) so existing literal characters do not swallow the
/// inserted token.
pub(crate) fn insert_special_token(text: &mut String, caret: usize, open: &str, close: &str, grep: bool) -> usize {
    let mut at = designcraft_doc::story::floor_char_boundary(text, caret.min(text.len()));
    if grep {
        match text.get(..at).map_or(GrepTail::None, grep_tail) {
            GrepTail::Backslash => {
                text.insert(at, '\\');
                at += 1;
            }
            GrepTail::Tilde => {
                if let Some(tilde_pos) = at.checked_sub(1).filter(|&i| text.is_char_boundary(i)) {
                    text.insert(tilde_pos, '\\');
                    at += 1;
                }
            }
            GrepTail::None => {}
        }
    } else if text.get(..at).is_some_and(|head| head.chars().rev().take_while(|&c| c == '^').count() % 2 == 1) {
        text.insert(at, '^');
        at += 1;
    }
    text.insert_str(at, open);
    at += open.len();
    text.insert_str(at, close);
    at
}
