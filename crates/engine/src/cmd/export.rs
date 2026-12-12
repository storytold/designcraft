//! File › Export PDF (Print).

use designcraft_pdf::{Marks, PdfOptions, Standard};
use serde_json::{Value, json};
use std::{borrow::Cow, sync::Arc};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{EngineError, Result, Session};

mod flatten;
mod formats;
mod pdf;
mod registry;

#[cfg(test)]
use flatten::{rasterize_effects, shadow_coverage};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use pdf::pdf_export;
pub(crate) use pdf::{capped, check_pdf_options, content_warnings, pdf_report, with_their_spreads};
pub(crate) use pdf::{flatten_ppi, options, print_pdf};
pub use registry::specs;

#[cfg(test)]
mod text_tests;

#[cfg(test)]
mod linked_tests;
