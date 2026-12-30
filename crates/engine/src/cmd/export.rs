//! File › Export PDF (Print).

use designcraft_pdf::{Marks, PdfOptions, Standard};
use serde_json::{Value, json};
use std::{borrow::Cow, sync::Arc};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{EngineError, Result, Session};

mod flatten;
mod font_warnings;
mod formats;
mod hidden;
pub use hidden::image_page;
pub(crate) use hidden::{ONLY_HIDDEN, visible_options, with_skipped, without_hidden};
mod images;
pub use images::file_name as image_file_name;
pub use images::image_labels;
mod pdf;
mod presets;
mod registry;
mod settings;

#[cfg(test)]
mod font_warning_tests;

#[cfg(test)]
use flatten::{rasterize_effects, shadow_coverage};
pub use formats::booklet_spread_is_landscape;
pub use pdf::check_export_pdf;
pub(crate) use pdf::{check_pdf_options, pages_param, pdf_report, with_their_spreads};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use pdf::{content_warnings, pdf_export};
pub(crate) use pdf::{flatten_ppi, options, print_pdf};
pub use presets::{pdf_preset, pdf_presets};
pub use registry::specs;
pub(crate) use settings::{Stored, book_page_numbering, book_params, effective_params, effective_params_with};
pub use settings::{Unknown, from_params};

#[cfg(test)]
mod text_tests;

#[cfg(test)]
mod linked_tests;
