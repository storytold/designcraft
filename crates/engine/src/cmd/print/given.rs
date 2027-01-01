//! The types of the parameters a print is given. Most are refused where they are read; the ones here are read as left out when
//! they are of another type, as the settings a document has stored still are.

use serde_json::Value;

use super::{bool_opt, layout};
use crate::Result;
use crate::cmd::bad;

const FLAGS: [&str; 7] = ["dryRun", "spreads", "separateJobs", "compressImages", "tagged", "fullScreen", "bookmarksPanel"];
const TEXTS: [&str; 6] = ["printer", "standard", "title", "author", "pageLayout", "view"];

/// Refuses a parameter of the wrong type in `p`, the job's own parameters of `file.print`. Null is a parameter left out.
pub fn check_print_types(p: &Value) -> Result<()> {
    const ID: &str = "file.print";
    for key in FLAGS {
        bool_opt(ID, p, key, false)?;
    }
    let wrong = |key: &str, fits: fn(&Value) -> bool| p.get(key).is_some_and(|v| !v.is_null() && !fits(v));
    if let Some(key) = TEXTS.into_iter().find(|key| wrong(key, Value::is_string)) {
        return Err(bad(ID, format!("`{key}` must be a string")));
    }
    if wrong("advanceSeconds", Value::is_number) {
        return Err(bad(ID, "`advanceSeconds` must be a number"));
    }
    layout::check_paper_types(ID, p)
}
