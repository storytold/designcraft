//! Print › Marks and Bleed: the rows of [`crate::dialogs::marks_bleed`], which Export PDF shows too.

use super::{SectionSpec, claim};
use crate::dialogs::{Dialog, marks_bleed as shared};
use serde_json::json;

pub(super) const SECTION: SectionSpec = SectionSpec {
    keys: &["bleed", "marks", "slug"],
    seed: shared::seed,
    params: shared::params,
    check: shared::check,
    announcement: shared::announcement,
    ..SectionSpec::new("marksAndBleed", "Marks and Bleed", |app, d| shared::rows(&app.ui.language, d))
};

/// Takes away each mark that is on only because the document stores it. All of them are the client's from then on, also once
/// [`shared::settle`] has written its `marks` into them.
pub(super) fn drop_stored(d: &mut Dialog) {
    for (field, _) in shared::MARKS {
        if claim(d, field) {
            d.fields.insert(field.into(), json!(false));
        }
    }
}
