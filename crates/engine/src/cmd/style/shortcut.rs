//! Keyboard shortcuts of paragraph, character, cell and table styles: the chord text a style keeps, and the rule that
//! in one document a chord belongs to at most one style of any kind.
//!
//! A style keeps the keymap's canonical chord text (`Cmd+Alt+1`; `Cmd` is Ctrl off macOS), read by craft-keymap's
//! `Chord::parse`, so modifier and key aliases (`ctrl+opt+esc`) are stored as the app's keymap writes them and a key
//! it doesn't know is refused. Cmd and Ctrl count as one modifier when chords are compared: off macOS they are the
//! same key. The keymap does not tell numeric keypad keys from main keys, so a keypad digit is the same chord as the
//! main digit.

use craft_keymap::{Chord, Key, Mods, Platform, text_editing_chords};
use designcraft_doc::Styles;
use serde_json::Value;

use super::{Result, bad};

/// The kinds of style that take a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StyleKind {
    Paragraph,
    Character,
    Cell,
    Table,
}

impl StyleKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            StyleKind::Paragraph => "paragraph",
            StyleKind::Character => "character",
            StyleKind::Cell => "cell",
            StyleKind::Table => "table",
        }
    }
}

/// `p.shortcut`: `None` when absent, `Some("")` to clear, else the chord in canonical text.
pub(crate) fn param(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("shortcut") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(String::new())),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(Some(String::new())),
        Some(Value::String(s)) => checked(s).map(|c| Some(c.to_string())).map_err(|e| bad(cmd, e)),
        Some(_) => Err(bad(cmd, "`shortcut` is chord text such as \"Cmd+Alt+1\", or \"\" for none")),
    }
}

/// `text` as a chord a style may hold. A style shortcut holds Cmd or Ctrl, or is a function key: the keys typing keeps
/// (plain and Alt chords type characters) never apply a style.
fn checked(text: &str) -> std::result::Result<Chord, String> {
    let chord = Chord::parse(text).map_err(|e| format!("can't read shortcut `{}`: {e}", text.trim()))?;
    if !(chord.has_command() || chord.is_function_key()) {
        return Err(format!("shortcut `{chord}` needs Cmd or Ctrl, or a function key, so typing doesn't run it"));
    }
    // A document travels between systems: a chord that edits text on any of them (Ctrl+K on macOS, Cmd+Left
    // elsewhere) would not apply the style there.
    if [Platform::Mac, Platform::Windows, Platform::Linux].into_iter().any(|p| text_editing_chords(p).contains(&chord.effective(p))) {
        return Err(format!("shortcut `{chord}` edits text, so it can't apply a style"));
    }
    // Windows turns Shift+Delete and Shift+Insert into cut and paste events, with or without Ctrl, and sends no key
    // press for them, so a style could never fire from them.
    if chord.mods.shift && matches!(chord.key, Key::Delete | Key::Insert) {
        return Err(format!("shortcut `{chord}` cuts or pastes text on Windows, so it can't apply a style"));
    }
    Ok(chord)
}

/// `chord` with Ctrl folded into Cmd, for comparing.
fn fold(c: Chord) -> Chord {
    Chord::new(Mods { cmd: c.mods.cmd || c.mods.ctrl, ctrl: false, ..c.mods }, c.key)
}

/// `text`'s chord with Ctrl folded into Cmd, for comparing; `None` for text the keymap can't read.
fn folded(text: &str) -> Option<Chord> {
    Chord::parse(text).ok().map(fold)
}

/// Every style of the four kinds as `(kind, name, shortcut)`.
fn shortcuts(styles: &Styles) -> impl Iterator<Item = (StyleKind, &str, &str)> {
    let paragraphs = styles.paragraph.iter().map(|s| (StyleKind::Paragraph, s.name.as_str(), s.shortcut.as_str()));
    let characters = styles.character.iter().map(|s| (StyleKind::Character, s.name.as_str(), s.shortcut.as_str()));
    let cells = styles.cell.iter().map(|s| (StyleKind::Cell, s.name.as_str(), s.shortcut.as_str()));
    let tables = styles.table.iter().map(|s| (StyleKind::Table, s.name.as_str(), s.shortcut.as_str()));
    paragraphs.chain(characters).chain(cells).chain(tables)
}

/// The style other than `own` whose shortcut is `chord`.
fn holder<'a>(styles: &'a Styles, chord: Chord, own: (StyleKind, &str)) -> Option<(StyleKind, &'a str)> {
    shortcuts(styles).find(|&(kind, name, sc)| (kind, name) != own && folded(sc) == Some(chord)).map(|(kind, name, _)| (kind, name))
}

/// Refuses `chord` (canonical text) when another style holds it, naming that style.
pub(crate) fn check_free(cmd: &str, styles: &Styles, chord: &str, own: (StyleKind, &str)) -> Result<()> {
    let Some(wanted) = folded(chord) else { return Ok(()) };
    match holder(styles, wanted, own) {
        Some((kind, name)) => Err(bad(cmd, format!("{chord} is already the shortcut of {} style `{name}`", kind.label()))),
        None => Ok(()),
    }
}

/// Clears the shortcut of each style in `loaded` that a style may not hold: one the keymap can't read or that
/// `checked` refuses, or one another style of any kind already holds. Styles the document had keep theirs, and loaded
/// styles claim chords in load order, the first keeping it. Returns a sentence for each shortcut cleared.
pub(crate) fn drop_taken(styles: &mut Styles, loaded: &[(StyleKind, String)]) -> Vec<String> {
    let is_loaded = |kind: StyleKind, name: &str| loaded.iter().any(|(k, n)| *k == kind && n == name);
    let mut held: Vec<(Chord, StyleKind, String)> = shortcuts(styles)
        .filter(|&(kind, name, _)| !is_loaded(kind, name))
        .filter_map(|(kind, name, sc)| folded(sc).map(|c| (c, kind, name.to_string())))
        .collect();
    let mut dropped = Vec::new();
    for (kind, name) in loaded {
        let kind = *kind;
        let shortcut = match kind {
            StyleKind::Paragraph => styles.paragraph.iter_mut().find(|s| s.name == *name).map(|s| &mut s.shortcut),
            StyleKind::Character => styles.character.iter_mut().find(|s| s.name == *name).map(|s| &mut s.shortcut),
            StyleKind::Cell => styles.cell.iter_mut().find(|s| s.name == *name).map(|s| &mut s.shortcut),
            StyleKind::Table => styles.table.iter_mut().find(|s| s.name == *name).map(|s| &mut s.shortcut),
        };
        let Some(sc) = shortcut else { continue };
        if sc.trim().is_empty() {
            continue;
        }
        let chord = match checked(sc) {
            Ok(c) => fold(c),
            Err(e) => {
                dropped.push(format!("{} style `{name}`: {e}; its shortcut was not loaded", kind.label()));
                sc.clear();
                continue;
            }
        };
        if let Some((_, other_kind, other)) = held.iter().find(|(c, ..)| *c == chord) {
            dropped.push(format!(
                "{} style `{name}`: shortcut `{chord}` is already the shortcut of {} style `{other}`; its shortcut was not loaded",
                kind.label(),
                other_kind.label()
            ));
            sc.clear();
        } else {
            held.push((chord, kind, name.clone()));
        }
    }
    dropped
}

/// [`drop_taken`] for the paragraph and character styles a paste or a copy of objects brought in from another
/// document, in the document's list order.
pub(crate) fn drop_adopted_taken(d: &mut designcraft_doc::Document, adopted: &designcraft_doc::AdoptedStyles) {
    let st = &d.styles;
    let claiming: Vec<(StyleKind, String)> = st
        .paragraph
        .iter()
        .filter(|p| !p.shortcut.trim().is_empty() && adopted.paragraph.contains(&p.name))
        .map(|p| (StyleKind::Paragraph, p.name.clone()))
        .chain(
            st.character
                .iter()
                .filter(|c| !c.shortcut.trim().is_empty() && adopted.character.contains(&c.name))
                .map(|c| (StyleKind::Character, c.name.clone())),
        )
        .collect();
    if !claiming.is_empty() {
        drop_taken(d.styles_mut(), &claiming);
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    #[test]
    fn a_style_shortcut_is_listed_and_a_second_style_cannot_take_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Body Text", "shortcut": "alt+ctrl+1"})).unwrap();
        // Off macOS Ctrl is Cmd: one chord, so a second style can't have it either way.
        let err = s.execute("style.character.create", &json!({"name": "Lead", "shortcut": "Cmd+Alt+1"})).unwrap_err().to_string();
        assert!(err.contains("Body Text"), "{err}");
        s.execute("style.character.create", &json!({"name": "Emphasis"})).unwrap();
        s.execute("style.character.edit", &json!({"name": "Emphasis", "shortcut": "Cmd+Alt+2"})).unwrap();
        let list = s.execute("style.list", &json!({})).unwrap();
        assert_eq!(list["shortcuts"]["paragraph"]["Body Text"], "Ctrl+Alt+1");
        assert_eq!(list["shortcuts"]["character"]["Emphasis"], "Cmd+Alt+2");

        // Another style asking for a held chord is refused, naming the holder, and keeps what it had.
        let err = s.execute("style.paragraph.create", &json!({"name": "Caption", "shortcut": "Ctrl+Alt+1"})).unwrap_err().to_string();
        assert!(err.contains("Body Text"), "{err}");
        assert!(s.execute("style.list", &json!({})).unwrap()["paragraph"].as_array().unwrap().iter().all(|n| n != "Caption"));
        let err = s.execute("style.paragraph.edit", &json!({"name": "Body Text", "shortcut": "Cmd+Alt+2"})).unwrap_err().to_string();
        assert!(err.contains("Emphasis"), "{err}");
        assert_eq!(s.execute("style.list", &json!({})).unwrap()["shortcuts"]["paragraph"]["Body Text"], "Ctrl+Alt+1");

        // Keys typing keeps and keys the keymap doesn't know are refused; an empty shortcut clears.
        for refused in ["Shift+K", "Alt+K", "Cmd+Alt+Banana", "Ctrl+K", "Cmd+Left"] {
            assert!(s.execute("style.character.edit", &json!({"name": "Emphasis", "shortcut": refused})).is_err(), "{refused}");
        }
        s.execute("style.character.edit", &json!({"name": "Emphasis", "shortcut": ""})).unwrap();
        assert!(s.execute("style.list", &json!({})).unwrap()["shortcuts"]["character"].get("Emphasis").is_none());
    }
}
