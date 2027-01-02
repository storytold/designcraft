//! Numbers typed out of their row's range. A row replaces such a number by the nearest one it takes, so without more the job
//! would go out with a number nobody chose. Each stands in the draft as a [`Clamped`] and has the next Print or Done refused.
//!
//! It outlasts the pass because a click on Print leaves the field at its press and answers at its release, and it stands in the
//! draft because the user can go through another dialog in between.

use craft_ui::text::RangeAlert;
use serde_json::Value;

use super::{Dialog, PRINT_SECTIONS, SectionSpec, host};
use crate::DesignApp;
use crate::i18n::tr;

/// A row that holds another number than the one typed in it. It is settled once the user went back to the row, the row's value
/// changed, whatever changed it, an answer was refused for it, or the row was hidden or off at an answer.
#[derive(Clone, Debug)]
pub(in crate::dialogs) struct Clamped {
    /// The id of the row's section.
    section: &'static str,
    pub(super) key: String,
    least: f64,
    most: f64,
    /// The number the row holds instead.
    kept: Option<f64>,
    /// The row lost the keyboard since.
    left: bool,
}

/// Notes that the row `key` of `section` raised `alert` and holds what the draft has for it now.
pub(super) fn note(d: &mut Dialog, section: &'static str, key: String, alert: &RangeAlert) {
    d.print_clamped.retain(|row| row.key != key);
    let kept = value(d, &key);
    d.print_clamped.push(Clamped { section, key, least: *alert.range.start(), most: *alert.range.end(), kept, left: false });
}

/// Drops the rows that are settled after a pass in which the rows `entered` have the keyboard.
pub(super) fn settle(d: &mut Dialog, entered: &[String]) {
    let mut rows = std::mem::take(&mut d.print_clamped);
    rows.retain_mut(|row| {
        let there = entered.contains(&row.key);
        let back = there && row.left;
        row.left |= !there;
        !back && value(d, &row.key) == row.kept
    });
    d.print_clamped = rows;
}

/// Why an answer is refused for the first row left, which settles it. A row that is hidden or off has no say in the job. The
/// row's key stands in backquotes for its name, as in the commands' refusals.
pub(super) fn refusal(app: &mut DesignApp, d: &mut Dialog) -> Option<(&'static SectionSpec, String)> {
    if d.print_clamped.is_empty() {
        return None;
    }
    let shown = host::settle_rows(app, d)?;
    let has_a_say = |key: &str| {
        let mut rows = shown.sections.iter().flat_map(|(_, rows)| rows);
        rows.any(|row| row.key == key && row.visible(&shown.fields) && row.enabled(&shown.fields))
    };
    let mut rows = std::mem::take(&mut d.print_clamped);
    rows.retain(|row| value(d, &row.key) == row.kept && has_a_say(&row.key));
    let row = (!rows.is_empty()).then(|| rows.remove(0));
    d.print_clamped = rows;
    let Clamped { section, key, least, most, kept, .. } = row?;
    let spec = PRINT_SECTIONS.iter().find(|spec| spec.id == section)?;
    let why = tr(&app.ui.language, "{name} must be from {least} to {most}. It is {kept} now.")
        .replace("{name}", &format!("`{key}`"))
        .replace("{least}", &least.to_string())
        .replace("{most}", &most.to_string())
        .replace("{kept}", &kept.unwrap_or_default().to_string());
    Some((spec, why))
}

/// The number the draft has for the row `key`.
fn value(d: &Dialog, key: &str) -> Option<f64> {
    d.fields.get(key).and_then(Value::as_f64)
}
