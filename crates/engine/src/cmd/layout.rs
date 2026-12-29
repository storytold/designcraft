//! Layout menu and Pages/Layers panels: pages, spreads, parents, margins & columns, layers.

use designcraft_doc::{LAYER_COLORS, Layer, LayerId, Margins, SpreadId};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, ok, str_param};
use crate::{Result, Session};

pub(crate) mod adjust;
mod layers;
mod margins;
mod other_document;
mod pages;
mod parents;
mod registry;
mod sections;

pub(crate) use pages::{resize_pages, resize_pages_owned};
pub(super) use registry::page_indices;
pub use sections::chapter_numbering;

pub fn specs() -> Vec<CommandSpec> {
    let mut v = registry::specs();
    v.extend(other_document::specs());
    v
}

#[cfg(test)]
#[path = "parent_delete_tests.rs"]
mod parent_delete_tests;

#[cfg(test)]
#[path = "parent_resize_tests.rs"]
mod parent_resize_tests;
