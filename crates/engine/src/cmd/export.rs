//! File › Export PDF (Print).

use designcraft_pdf::{PdfOptions, Standard};
use serde_json::{Value, json};
use std::{borrow::Cow, sync::Arc};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{EngineError, Result, Session};

mod booklet;
mod flatten;
mod formats;
mod hidden;
mod hyperlinks;
pub use hidden::image_page;
pub(crate) use hidden::{ONLY_HIDDEN, visible_options, with_skipped};
mod images;
pub use images::file_name as image_file_name;
pub use images::image_labels;
mod marks_bleed;
mod pdf;
mod presets;
mod registry;
mod settings;

pub use booklet::booklet_spread_is_landscape;
#[cfg(test)]
use flatten::{rasterize_effects, shadow_coverage};
pub(crate) use formats::write_file;
pub use marks_bleed::{DEFAULT_MARK_OFFSET, DEFAULT_MARK_WEIGHT, MAX_MARK_OFFSET, MAX_MARK_WEIGHT, MAX_OWN_EDGE};
pub use pdf::check_export_pdf;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) use pdf::pdf_export;
pub(crate) use pdf::{X1A_FLATTEN_PPI, flatten_settings, options, options_for, output_param, print_pdf};
pub(crate) use pdf::{check_pdf_options, pages_param, pdf_of_own, pdf_report, with_their_spreads};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use pdf::{content_warnings, pdf_report_with};
pub use presets::{pdf_preset, pdf_presets};
pub use registry::specs;
pub(crate) use settings::{Stored, book_page_numbering, book_params, effective_params, effective_params_with, numbering, page_numbering};
pub use settings::{Unknown, from_params, print_stored_keys};

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod blank_tests;
#[cfg(test)]
mod text_tests;

#[cfg(test)]
mod linked_tests;

#[cfg(test)]
mod hyperlink_tests;
