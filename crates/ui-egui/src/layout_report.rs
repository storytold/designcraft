//! What a command that adjusted the layout did, as one sentence: the `adjusted` counts of its result on the status line
//! and in the polite live region.

use crate::DesignApp;
use crate::i18n::tr;
use serde_json::Value;

/// `one` for a single object and `many` for any other number, with `{n}` filled in.
fn counted(lang: &str, n: u64, one: &str, many: &str) -> String {
    tr(lang, if n == 1 { one } else { many }).replace("{n}", &n.to_string())
}

/// The sentence for the `adjusted` counts of a command's result: what changed, leaving out what did not, then the objects
/// left alone when there are any.
pub(crate) fn sentence(lang: &str, adjusted: &Value) -> String {
    let count = |key: &str| adjusted.get(key).and_then(Value::as_u64).unwrap_or(0);
    let (moved, resized) = (count("moved"), count("resized"));
    let mut changes = Vec::new();
    if moved > 0 {
        changes.push(counted(lang, moved, "{n} object moved", "{n} objects moved"));
    }
    if resized > 0 {
        // After the moved objects the number alone is enough.
        changes.push(if moved > 0 {
            tr(lang, "{n} resized").replace("{n}", &resized.to_string())
        } else {
            counted(lang, resized, "{n} object resized", "{n} objects resized")
        });
    }
    for (key, one, many) in [
        ("scaledText", "text scaled in {n} story", "text scaled in {n} stories"),
        ("guidesMoved", "{n} guide moved", "{n} guides moved"),
        ("pasteboardCleared", "{n} pasteboard object moved clear of the pages", "{n} pasteboard objects moved clear of the pages"),
    ] {
        let n = count(key);
        if n > 0 {
            changes.push(counted(lang, n, one, many));
        }
    }
    let done = if changes.is_empty() {
        tr(lang, "No objects needed adjusting.").to_owned()
    } else {
        tr(lang, "Layout adjusted: {changes}.").replace("{changes}", &changes.join(", "))
    };
    let kept = match (count("keptLocked"), count("keptHidden")) {
        (0, 0) => return done,
        (locked, 0) => counted(lang, locked, "{n} locked object left alone.", "{n} locked objects left alone."),
        (0, hidden) => counted(lang, hidden, "{n} hidden object left alone.", "{n} hidden objects left alone."),
        (locked, hidden) => tr(lang, "{locked} locked and {hidden} hidden objects left alone.")
            .replace("{locked}", &locked.to_string())
            .replace("{hidden}", &hidden.to_string()),
    };
    format!("{done} {kept}")
}

impl DesignApp {
    /// Says what the command whose result is `result` adjusted, if it adjusted the layout.
    pub(crate) fn layout_adjusted_notice(&mut self, result: &Value) {
        if let Some(adjusted) = result.get("adjusted").filter(|adjusted| adjusted.is_object()) {
            let said = sentence(&self.ui.language, adjusted);
            self.status_announced(said);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::table_layout_kit as kit;
    use serde_json::json;

    #[test]
    fn the_sentence_names_what_changed_and_what_was_left_alone() {
        for (adjusted, want) in [
            (
                json!({"pages": 2, "moved": 12, "resized": 3, "guidesMoved": 2, "keptLocked": 4, "keptHidden": 1}),
                "Layout adjusted: 12 objects moved, 3 resized, 2 guides moved. 4 locked and 1 hidden objects left alone.",
            ),
            (
                json!({"pages": 1, "moved": 1, "guidesMoved": 1, "keptHidden": 1}),
                "Layout adjusted: 1 object moved, 1 guide moved. 1 hidden object left alone.",
            ),
            (json!({"pages": 1, "moved": 0, "resized": 1}), "Layout adjusted: 1 object resized."),
            (json!({"pages": 1, "moved": 0, "resized": 0, "keptLocked": 2}), "No objects needed adjusting. 2 locked objects left alone."),
            (json!({"pages": 3}), "No objects needed adjusting."),
        ] {
            assert_eq!(sentence("en", &adjusted), want, "{adjusted}");
        }
    }

    /// Guards where the sentence is said: a command that adjusted the layout says it on the status line and aloud, and a
    /// live preview of the same command stays quiet.
    #[test]
    fn a_command_that_adjusts_says_so_and_its_preview_does_not() {
        let mut app = kit::app(1, false);
        app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap();
        let margins = json!({"pages": [0], "margins": 72, "adjustLayout": true});
        app.run("edit.preview", json!({"label": "Margins", "command": "layout.marginsAndColumns", "params": margins})).unwrap();
        assert_eq!(app.ui.status_announce, None);
        app.run("edit.cancelPreview", json!({})).unwrap();
        app.run("layout.marginsAndColumns", margins).unwrap();
        assert!(!app.ui.status.is_empty());
        assert_eq!(app.ui.status_announce.as_ref(), Some(&app.ui.status));
    }
}
