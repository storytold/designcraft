//! The spelling section a text context menu opens with: suggestions for the misspelled word under
//! the caret, Ignore All and Add to Dictionary, or a note that the text's language isn't checked.
//! Add to Dictionary writes the run language's user dictionary where there is one (a settings
//! folder), else the document's word list.

use serde_json::{Value, json};

use super::bar::{Pick, row_label};
use crate::DesignApp;
use crate::i18n::tr;

/// What a right-click in text found to say about spelling, worked out once at the click.
#[derive(Clone, Debug, PartialEq)]
pub enum SpellingContext {
    /// A misspelled word (story byte offsets) and its suggestions, best first, in the document
    /// `document` names ([`document_of`]). `tag` is the language key of the word's run, and
    /// `dictionaries` whether user dictionaries can take the word.
    Word {
        document: (u64, u64),
        story: u64,
        start: usize,
        end: usize,
        word: String,
        suggestions: Vec<String>,
        tag: Option<String>,
        dictionaries: bool,
    },
    /// The text is in a language with no dictionary: its name as the document stores it.
    Unchecked(String),
}

/// The disabled row shown in text whose language has no dictionary.
pub(crate) const UNCHECKED: &str = "Spelling not checked: no dictionary for {}";
/// The disabled row shown for a misspelled word nothing close to is known.
pub(crate) const NO_SUGGESTIONS: &str = "No Suggestions";

/// A document state's identity: its uid, and the epoch that changes when File › Revert replaces it.
fn document_of(st: &designcraft_engine::DocState) -> (u64, u64) {
    (st.uid, st.identity_epoch)
}

/// On a right-click in text: the spelling section for the caret, or for a selection that is
/// exactly one misspelled word. A cell's offsets are into its own story, which isn't checked.
pub(crate) fn prepare_context(app: &mut DesignApp) {
    app.spelling_context = None;
    let Some((document, text)) = app.session.active().and_then(|st| Some((document_of(st), st.selection.text?))) else { return };
    if text.cell.is_some() {
        return;
    }
    let Ok(found) = app.run("spelling.at", json!({"story": text.story.0, "at": text.focus})) else { return };
    let dictionaries = app.session.execute("dictionary.list", &json!({})).is_ok_and(|list| list["available"] == json!(true));
    let word = |issue: &Value| {
        Some(SpellingContext::Word {
            document,
            story: issue["story"].as_u64()?,
            start: usize::try_from(issue["start"].as_u64()?).ok()?,
            end: usize::try_from(issue["end"].as_u64()?).ok()?,
            word: issue["word"].as_str()?.to_owned(),
            suggestions: issue["suggestions"].as_array()?.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            tag: issue["tag"].as_str().map(str::to_lowercase),
            dictionaries,
        })
    };
    app.spelling_context = match word(&found["issue"]) {
        // A longer selection isn't about the word at its end.
        Some(SpellingContext::Word { start, end, .. }) if !text.is_caret() && text.range() != (start..end) => None,
        Some(issue) => Some(issue),
        None if found["checked"] == json!(false) && !found["tag"].is_null() => {
            found["language"].as_str().map(|name| SpellingContext::Unchecked(name.to_owned()))
        }
        None => None,
    };
}

/// The spelling section for the text menu, and whether its word is in the active document. A
/// context whose document has closed is dropped.
pub(super) fn current(app: &mut DesignApp) -> Option<(SpellingContext, bool)> {
    let context = app.spelling_context.clone()?;
    let SpellingContext::Word { document, .. } = &context else { return Some((context, true)) };
    if !app.session.documents().iter().any(|st| document_of(st) == *document) {
        app.spelling_context = None;
        return None;
    }
    let active = app.session.active().is_some_and(|st| document_of(st) == *document);
    Some((context, active))
}

/// The section's rows, then a divider before the menu's own rows; the row picked, if any. Away
/// from the word's document (`active` false) only Ignore All, which is session-wide, is offered.
pub(super) fn context_section(ui: &mut egui::Ui, context: &SpellingContext, active: bool, lang: &str) -> Option<Pick> {
    use craft_ui::contract::{Props as _, Show as _};
    use craft_ui::display::Divider;
    use craft_ui::menu::MenuItem;
    let mut pick = None;
    match context {
        SpellingContext::Word { story, start, end, word, suggestions, tag, dictionaries, .. } => {
            let suggestions = if active { suggestions.as_slice() } else { &[] };
            for to in suggestions {
                if MenuItem::new(row_label(to)).show(ui).ran {
                    pick = Some(Pick::Run("spelling.change".into(), json!({"story": story, "start": start, "end": end, "to": to, "word": word})));
                }
            }
            if active && suggestions.is_empty() {
                let _ = MenuItem::new(row_label(tr(lang, NO_SUGGESTIONS))).enabled(false).show(ui);
            }
            let ids: &[&str] = if active { &["spelling.ignoreWord", "spelling.addWord"] } else { &["spelling.ignoreWord"] };
            for &id in ids {
                let label = designcraft_engine::find_command(id).map_or(id, |c| c.label);
                if MenuItem::new(row_label(tr(lang, label))).show(ui).ran {
                    pick = Some(match (id, tag) {
                        ("spelling.addWord", Some(tag)) if *dictionaries => {
                            Pick::Run("dictionary.addWord".into(), json!({"word": word, "language": tag}))
                        }
                        ("spelling.ignoreWord", Some(tag)) => Pick::Run(id.into(), json!({"word": word, "language": tag})),
                        _ => Pick::Run(id.into(), json!({"word": word})),
                    });
                }
            }
        }
        SpellingContext::Unchecked(language) => {
            // IDML names a language `$ID/French`; the catalogs know `French`.
            let name = language.strip_prefix("$ID/").unwrap_or(language);
            let label = tr(lang, UNCHECKED).replace("{}", tr(lang, name));
            let _ = MenuItem::new(row_label(&label)).enabled(false).show(ui);
        }
    }
    Divider::horizontal().show(ui);
    pick
}

#[cfg(test)]
mod tests;
