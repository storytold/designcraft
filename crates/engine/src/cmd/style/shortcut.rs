//! Keyboard shortcuts of paragraph and character styles: the chord text a style keeps, and the rule that in one
//! document a chord belongs to at most one of them.
//!
//! The text is the keymap's canonical chord text, `Cmd+Ctrl+Alt+Shift+Key` with the modifiers held (`Cmd` is Ctrl off
//! macOS). The engine reads modifier aliases in any order and case (`ctrl+alt+1`, `Option+Command+K`) and writes them
//! back in that order; the app's keymap reads the key name.

use designcraft_doc::Styles;
use serde_json::Value;

use super::{Result, bad};

/// Modifier names and aliases, by the canonical name each stands for, in canonical order.
const MODIFIERS: [(&str, &[&str]); 4] = [
    ("Cmd", &["cmd", "command", "meta", "super", "mod", "⌘"]),
    ("Ctrl", &["ctrl", "control", "ctl", "⌃"]),
    ("Alt", &["alt", "opt", "option", "⌥"]),
    ("Shift", &["shift", "⇧"]),
];

/// `p.shortcut`: `None` when absent, `Some("")` to clear, else the chord in canonical text.
pub(super) fn param(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("shortcut") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(String::new())),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(Some(String::new())),
        Some(Value::String(s)) => canonical(s).map(Some).map_err(|e| bad(cmd, e)),
        Some(_) => Err(bad(cmd, "`shortcut` is chord text such as \"Cmd+Alt+1\", or \"\" for none")),
    }
}

/// `text` as canonical chord text. A style shortcut holds Cmd, Ctrl or Alt, or is a function key, so typing never
/// runs it.
fn canonical(text: &str) -> std::result::Result<String, String> {
    let text = text.trim();
    // A trailing `++` is the Plus key after the modifiers.
    let (mods, key) = match text.strip_suffix("++") {
        Some(mods) => (mods, "+"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let key = key.trim();
    if key.is_empty() {
        return Err(format!("shortcut `{text}` has no key"));
    }
    let mut held = [false; 4];
    for word in mods.split('+').map(str::trim).filter(|w| !w.is_empty()) {
        let Some(i) = MODIFIERS.iter().position(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(word))) else {
            return Err(format!("shortcut `{text}`: unknown modifier `{word}`"));
        };
        if std::mem::replace(&mut held[i], true) {
            return Err(format!("shortcut `{text}`: modifier `{word}` given twice"));
        }
    }
    let key = if key.chars().count() == 1 || is_function_key(key) { key.to_uppercase() } else { key.to_string() };
    if !(held[0] || held[1] || held[2] || is_function_key(&key)) {
        return Err(format!("shortcut `{text}` needs Cmd, Ctrl or Alt, or a function key, so typing doesn't run it"));
    }
    let mut out: String = MODIFIERS.iter().zip(held).filter(|(_, on)| *on).map(|((name, _), _)| format!("{name}+")).collect();
    out.push_str(&key);
    Ok(out)
}

/// `F1` to `F35`, in any case.
fn is_function_key(key: &str) -> bool {
    key.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=35).contains(&n))
}

/// The style other than `own` (paragraph when its flag is true) whose shortcut is `chord`, as `(paragraph, name)`.
/// Key names compare without case.
fn holder<'a>(styles: &'a Styles, chord: &str, own: (bool, &str)) -> Option<(bool, &'a str)> {
    let paragraphs = styles.paragraph.iter().map(|s| (true, s.name.as_str(), s.shortcut.as_str()));
    let characters = styles.character.iter().map(|s| (false, s.name.as_str(), s.shortcut.as_str()));
    paragraphs.chain(characters).find(|&(para, name, sc)| (para, name) != own && sc.eq_ignore_ascii_case(chord)).map(|(para, name, _)| (para, name))
}

/// Refuses `chord` when another style holds it, naming that style.
pub(super) fn check_free(cmd: &str, styles: &Styles, chord: &str, own: (bool, &str)) -> Result<()> {
    if chord.is_empty() {
        return Ok(());
    }
    match holder(styles, chord, own) {
        Some((para, name)) => {
            let kind = if para { "paragraph" } else { "character" };
            Err(bad(cmd, format!("{chord} is already the shortcut of {kind} style `{name}`")))
        }
        None => Ok(()),
    }
}

/// Clears the shortcut of each style in `loaded` whose chord another style already holds: styles the document had
/// keep theirs, and among loaded styles the first keeps it.
pub(crate) fn drop_taken(styles: &mut Styles, loaded: &[(bool, String)]) {
    let is_loaded = |para: bool, name: &str| loaded.iter().any(|(p, n)| *p == para && n == name);
    let mut held: Vec<String> = styles
        .paragraph
        .iter()
        .filter(|s| !is_loaded(true, &s.name))
        .map(|s| &s.shortcut)
        .chain(styles.character.iter().filter(|s| !is_loaded(false, &s.name)).map(|s| &s.shortcut))
        .filter(|sc| !sc.is_empty())
        .map(|sc| sc.to_ascii_lowercase())
        .collect();
    let mut claim = |sc: &mut String| {
        if sc.is_empty() {
            return;
        }
        let key = sc.to_ascii_lowercase();
        if held.contains(&key) {
            sc.clear();
        } else {
            held.push(key);
        }
    };
    for s in styles.paragraph.iter_mut().filter(|s| is_loaded(true, &s.name)) {
        claim(&mut s.shortcut);
    }
    for s in styles.character.iter_mut().filter(|s| is_loaded(false, &s.name)) {
        claim(&mut s.shortcut);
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

        // A plain key would fire while typing; an empty shortcut clears.
        assert!(s.execute("style.character.edit", &json!({"name": "Emphasis", "shortcut": "Shift+K"})).is_err());
        s.execute("style.character.edit", &json!({"name": "Emphasis", "shortcut": ""})).unwrap();
        assert!(s.execute("style.list", &json!({})).unwrap()["shortcuts"]["character"].get("Emphasis").is_none());
    }
}
